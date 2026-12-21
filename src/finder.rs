//! 文件索引：优先用 Everything SDK 查询；未安装时用后台目录索引兜底。
//!
//! 目录索引只存「父目录 id + 文件名 + 是否文件夹」，路径在命中时再拼，100 万条大约几十 MB；
//! 首次扫描在后台跑，结果与索引写盘，之后启动直接读缓存，搜索在内存里并行完成。

use std::cmp::Reverse;
use std::collections::{BTreeSet, BinaryHeap, HashMap, HashSet};
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, SyncSender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::search::{self, Pinyin};
use crate::store::FileSettings;

/// 文件类型分类；只用于结果筛选，不改动紧凑索引。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FileKind {
    Document,
    Image,
    Video,
    Audio,
    Archive,
    Code,
    Folder,
}

impl FileKind {
    pub const ALL: [FileKind; 7] = [
        FileKind::Document,
        FileKind::Image,
        FileKind::Video,
        FileKind::Audio,
        FileKind::Archive,
        FileKind::Code,
        FileKind::Folder,
    ];

    pub fn label(self) -> &'static str {
        match self {
            FileKind::Document => "文档",
            FileKind::Image => "图片",
            FileKind::Video => "视频",
            FileKind::Audio => "音频",
            FileKind::Archive => "压缩包",
            FileKind::Code => "代码",
            FileKind::Folder => "文件夹",
        }
    }

    pub fn glyph(self) -> &'static str {
        match self {
            FileKind::Document => "文",
            FileKind::Image => "图",
            FileKind::Video => "视",
            FileKind::Audio => "音",
            FileKind::Archive => "压",
            FileKind::Code => "码",
            FileKind::Folder => "夹",
        }
    }

    /// 按扩展名与是否目录判断分类；无法归类的文件返回 None（全部视图仍会显示）。
    pub fn of(name: &str, is_dir: bool) -> Option<Self> {
        if is_dir {
            return Some(FileKind::Folder);
        }
        let ext = Path::new(name).extension()?.to_str()?.to_ascii_lowercase();
        Some(match ext.as_str() {
            "doc" | "docx" | "xls" | "xlsx" | "ppt" | "pptx" | "pdf" | "txt" | "md" | "rtf"
            | "odt" | "ods" | "csv" => FileKind::Document,
            "png" | "jpg" | "jpeg" | "bmp" | "gif" | "svg" | "ico" | "webp" | "psd" | "ai"
            | "tif" | "tiff" | "heic" => FileKind::Image,
            "mp4" | "mkv" | "avi" | "mov" | "wmv" | "flv" | "webm" | "m4v" | "mpg" | "mpeg" => {
                FileKind::Video
            }
            "mp3" | "wav" | "flac" | "aac" | "ogg" | "m4a" | "wma" | "opus" | "mid" | "midi" => {
                FileKind::Audio
            }
            "zip" | "rar" | "7z" | "tar" | "gz" | "bz2" | "xz" | "iso" | "cab" | "tgz" => {
                FileKind::Archive
            }
            "rs" | "py" | "js" | "ts" | "jsx" | "tsx" | "c" | "cpp" | "h" | "hpp" | "java"
            | "go" | "json" | "yaml" | "yml" | "toml" | "xml" | "html" | "css" | "scss" | "sh"
            | "bat" | "ps1" | "sql" | "ini" | "cfg" | "vue" | "svelte" | "php" | "rb" | "swift"
            | "kt" => FileKind::Code,
            _ => return None,
        })
    }
}

/// 文件结果的排序方式；默认按相关度（含 frecency）。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum FileSort {
    #[default]
    Relevance,
    Name,
    Size,
    Modified,
}

impl FileSort {
    pub const ALL: [FileSort; 4] = [
        FileSort::Relevance,
        FileSort::Name,
        FileSort::Size,
        FileSort::Modified,
    ];

    pub fn label(self) -> &'static str {
        match self {
            FileSort::Relevance => "相关",
            FileSort::Name => "名称",
            FileSort::Size => "大小",
            FileSort::Modified => "修改时间",
        }
    }
}

/// 单个文件结果的元数据；只对已入选的结果读取，不写进索引。
#[derive(Clone, Copy, Debug, Default)]
pub struct FileStat {
    pub size: u64,
    pub modified: Option<std::time::SystemTime>,
    pub is_dir: bool,
}

pub fn stat_file(path: &Path) -> Option<FileStat> {
    let meta = std::fs::metadata(path).ok()?;
    Some(FileStat {
        size: meta.len(),
        modified: meta.modified().ok(),
        is_dir: meta.is_dir(),
    })
}

/// 一条文件结果。
#[derive(Clone, Debug)]
pub struct FileEntry {
    pub path: PathBuf,
    pub name: String,
    pub pinyin: Option<Pinyin>,
    pub is_dir: bool,
}

impl FileEntry {
    fn new(path: PathBuf, is_dir: bool) -> Option<Self> {
        let name = path.file_name()?.to_string_lossy().to_string();
        if name.starts_with('.') {
            return None;
        }
        let pinyin = search::pinyin_of(&name);
        Some(Self {
            path,
            name,
            pinyin,
            is_dir,
        })
    }

    pub fn parent(&self) -> String {
        self.path
            .parent()
            .map(|p| p.to_string_lossy().to_string())
            .unwrap_or_default()
    }
}

/// Everything SDK 的函数表。
struct Everything {
    set_search: unsafe extern "system" fn(*const u16),
    set_max: unsafe extern "system" fn(u32),
    query: unsafe extern "system" fn(i32) -> i32,
    num_results: unsafe extern "system" fn() -> u32,
    result_path: unsafe extern "system" fn(u32, *mut u16, u32) -> u32,
}

const MAX_FILES: usize = 20_000;
const MAX_DEPTH: usize = 4;
const INDEX_CAP: usize = 1_400_000;
const CACHE_MAX_AGE_SECS: u64 = 21_600;
const INDEX_MAGIC: &[u8; 8] = b"RTFI0002";
const INVALID_HANDLE_VALUE: isize = -1;
const FILE_LIST_DIRECTORY: u32 = 0x0001;
const FILE_SHARE_READ_WRITE_DELETE: u32 = 0x0007;
const OPEN_EXISTING: u32 = 3;
const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
const FILE_NOTIFY_CHANGE: u32 = 0x0000_001B;

#[repr(C)]
struct FileNotifyInformation {
    next_entry_offset: u32,
    action: u32,
    file_name_length: u32,
    file_name: [u16; 1],
}

/// 条目压成 8 字节：名字偏移 25 位（bit16–40）、目录 id 19 位（bit41–59）、
/// 名字长度 15 位（bit0–14）、是否目录 1 位（bit15）。
const ENTRY_LEN_MASK: u64 = 0x7fff;
const ENTRY_DIR_SHIFT: u32 = 41;
const ENTRY_DIR_MASK: u64 = 0x7ffff;
const ENTRY_OFF_SHIFT: u32 = 16;
const ENTRY_OFF_MASK: u64 = 0x1ff_ffff;

fn pack_entry(name_off: u32, name_len: u16, dir_id: u32, is_dir: bool) -> u64 {
    (((name_off as u64) & ENTRY_OFF_MASK) << ENTRY_OFF_SHIFT)
        | (((dir_id as u64) & ENTRY_DIR_MASK) << ENTRY_DIR_SHIFT)
        | ((name_len as u64) & ENTRY_LEN_MASK)
        | ((is_dir as u64) << 15)
}

fn entry_name_off(entry: u64) -> u32 {
    ((entry >> ENTRY_OFF_SHIFT) & ENTRY_OFF_MASK) as u32
}

fn entry_dir_id(entry: u64) -> u32 {
    ((entry >> ENTRY_DIR_SHIFT) & ENTRY_DIR_MASK) as u32
}

fn entry_name_len(entry: u64) -> u16 {
    (entry & ENTRY_LEN_MASK) as u16
}

fn entry_is_dir(entry: u64) -> bool {
    (entry >> 15) & 1 != 0
}

fn dir_key_text(path: &Path) -> String {
    let text = path.to_string_lossy();
    if text.len() > 1 {
        text.trim_end_matches(['\\', '/']).to_string()
    } else {
        text.into_owned()
    }
}

/// 内存文件索引：目录名与文件名各用一个字符串区，条目定长 8 字节。
pub struct FileIndex {
    dir_names: String,
    dir_meta: Vec<(u32, u16)>,
    /// 目录路径到 dir_meta 下标的映射；用于增量刷新时定位目录。
    dir_ids: HashMap<Box<str>, u32>,
    names: String,
    entries: Vec<u64>,
    built_at: u64,
    /// 按需生成的文件名拼音缓存；Vec 内仅存指针，汉字文件名才分配 Pinyin。
    pinyin: OnceLock<Vec<Option<Box<Pinyin>>>>,
}

impl FileIndex {
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// （条目数、目录数、名字区字节数、单条索引大小）——自检用。
    pub fn stats(&self) -> (usize, usize, usize, usize) {
        (self.entries.len(), self.dir_meta.len(), self.names.len(), 8)
    }

    fn name(&self, entry: u64) -> &str {
        let start = entry_name_off(entry) as usize;
        let end = start + entry_name_len(entry) as usize;
        &self.names[start..end]
    }

    fn dir(&self, id: u32) -> &str {
        let (off, len) = self.dir_meta[id as usize];
        &self.dir_names[off as usize..off as usize + len as usize]
    }

    fn path_of(&self, entry: u64) -> PathBuf {
        PathBuf::from(format!(
            "{}\\{}",
            self.dir(entry_dir_id(entry)),
            self.name(entry)
        ))
    }

    /// 在内存里并行扫一遍名字；返回按分数排序的条目。
    pub fn search(&self, query: &str, limit: usize) -> Vec<(FileEntry, i32)> {
        let query = query.trim();
        if query.chars().count() < 2 || self.entries.is_empty() {
            return Vec::new();
        }
        let workers = std::thread::available_parallelism()
            .map(|n| n.get())
            .unwrap_or(4)
            .clamp(1, 8)
            .min(self.entries.len().max(1));
        let chunk = self.entries.len().div_ceil(workers);
        let cap = limit.saturating_mul(3).max(16);
        let mut merged: Vec<(i32, usize)> = Vec::new();
        std::thread::scope(|scope| {
            let mut handles = Vec::new();
            for worker in 0..workers {
                let start = worker * chunk;
                let end = (start + chunk).min(self.entries.len());
                if start >= end {
                    continue;
                }
                handles.push(scope.spawn(move || {
                    let mut heap: BinaryHeap<Reverse<(i32, usize)>> =
                        BinaryHeap::with_capacity(cap + 1);
                    for index in start..end {
                        let entry = self.entries[index];
                        let name = self.name(entry);
                        let score = score_name(query, name, entry_is_dir(entry));
                        if let Some(score) = score {
                            heap.push(Reverse((score, index)));
                            if heap.len() > cap {
                                heap.pop();
                            }
                        }
                    }
                    heap.into_iter()
                        .map(|Reverse(item)| item)
                        .collect::<Vec<_>>()
                }));
            }
            for handle in handles {
                if let Ok(items) = handle.join() {
                    merged.extend(items);
                }
            }
        });
        merged.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        let mut seen = HashSet::new();
        let mut out = Vec::with_capacity(limit);
        for (score, index) in merged {
            let Some(&entry) = self.entries.get(index) else {
                continue;
            };
            let path = self.path_of(entry);
            if !seen.insert(path.clone()) {
                continue;
            }
            out.push((
                FileEntry {
                    name: self.name(entry).to_string(),
                    path,
                    pinyin: None,
                    is_dir: entry_is_dir(entry),
                },
                score,
            ));
            if out.len() >= limit {
                break;
            }
        }
        // 路径匹配只在文件名命中不足 limit 时补扫：使用有界最小堆避免全量收集排序。
        if out.len() < limit {
            let mut path_heap: BinaryHeap<Reverse<(i32, usize)>> =
                BinaryHeap::with_capacity(cap + 1);
            for index in 0..self.entries.len() {
                let entry = self.entries[index];
                let is_dir = entry_is_dir(entry);
                if score_name(query, self.name(entry), is_dir).is_some() {
                    continue;
                }
                if let Some(score) = score_path(query, self.dir(entry_dir_id(entry)), is_dir) {
                    path_heap.push(Reverse((score, index)));
                    if path_heap.len() > cap {
                        path_heap.pop();
                    }
                }
            }
            let mut path_hits: Vec<(i32, usize)> =
                path_heap.into_iter().map(|Reverse(item)| item).collect();
            path_hits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
            for (score, index) in path_hits {
                if out.len() >= limit {
                    break;
                }
                let entry = self.entries[index];
                let path = self.path_of(entry);
                if !seen.insert(path.clone()) {
                    continue;
                }
                out.push((
                    FileEntry {
                        name: self.name(entry).to_string(),
                        path,
                        pinyin: None,
                        is_dir: entry_is_dir(entry),
                    },
                    score,
                ));
            }
        }
        // 拼音同样只在文件名/路径命中不足时补扫；ASCII 查询才需要。
        // 缓存已在后台建索引/加载缓存阶段预热，并随增量刷新同步维护。
        if out.len() < limit
            && query
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || ch == ' ')
        {
            let pinyins = self.pinyin.get_or_init(|| build_pinyin_vec(self));
            let mut pinyin_heap: BinaryHeap<Reverse<(i32, usize)>> =
                BinaryHeap::with_capacity(cap + 1);
            for (index, pin_opt) in pinyins.iter().enumerate() {
                let Some(pin) = pin_opt.as_deref() else {
                    continue;
                };
                let Some(&entry) = self.entries.get(index) else {
                    break;
                };
                let name_lower = self.name(entry).to_lowercase();
                if let Some(score) = search::score_field(query, &name_lower, Some(pin)) {
                    pinyin_heap.push(Reverse((score - 120, index)));
                    if pinyin_heap.len() > cap {
                        pinyin_heap.pop();
                    }
                }
            }
            let mut pinyin_hits: Vec<(i32, usize)> =
                pinyin_heap.into_iter().map(|Reverse(item)| item).collect();
            pinyin_hits.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
            for (score, index) in pinyin_hits {
                if out.len() >= limit {
                    break;
                }
                let entry = self.entries[index];
                let path = self.path_of(entry);
                if !seen.insert(path.clone()) {
                    continue;
                }
                out.push((
                    FileEntry {
                        name: self.name(entry).to_string(),
                        path,
                        pinyin: None,
                        is_dir: entry_is_dir(entry),
                    },
                    score,
                ));
            }
        }
        out
    }

    /// 在后台线程预先构建拼音缓存，避免主线程首次拼音搜索时同步遍历全部条目。
    fn warm_pinyin(&self) {
        let _ = self.pinyin.get_or_init(|| build_pinyin_vec(self));
    }

    fn retain_entries(&mut self, mut keep: impl FnMut(u64) -> bool) -> bool {
        let before = self.entries.len();
        if let Some(pinyins) = self.pinyin.get_mut()
            && pinyins.len() == self.entries.len()
        {
            let mut write = 0usize;
            for read in 0..self.entries.len() {
                if keep(self.entries[read]) {
                    if write != read {
                        self.entries[write] = self.entries[read];
                        pinyins.swap(write, read);
                    }
                    write += 1;
                }
            }
            self.entries.truncate(write);
            pinyins.truncate(write);
        } else {
            self.entries.retain(|entry| keep(*entry));
            self.pinyin.take();
        }
        self.entries.len() != before
    }

    /// 增量刷新持续追加会导致 names/dir_names 膨胀；死空间过大或逼近 33MB 上限时压缩回收。
    fn compact_if_needed(&mut self) {
        let live_name_bytes: usize = self
            .entries
            .iter()
            .map(|entry| entry_name_len(*entry) as usize)
            .sum();
        let need_compact = self.names.len() > 24_000_000
            || (self.names.len() > 4 * 1024 * 1024 && self.names.len() > live_name_bytes * 2);
        if !need_compact {
            return;
        }
        let mut new_dir_names = String::new();
        let mut new_dir_meta: Vec<(u32, u16)> = Vec::new();
        let mut new_dir_ids: HashMap<Box<str>, u32> = HashMap::new();
        let mut dir_remap: HashMap<u32, u32> = HashMap::new();
        let mut new_names = String::with_capacity(live_name_bytes);
        let mut new_entries = Vec::with_capacity(self.entries.len());
        for &entry in &self.entries {
            let old_dir_id = entry_dir_id(entry);
            let new_dir_id = *dir_remap.entry(old_dir_id).or_insert_with(|| {
                let text = self.dir(old_dir_id);
                let id = new_dir_meta.len() as u32;
                let off = new_dir_names.len() as u32;
                new_dir_names.push_str(text);
                new_dir_meta.push((off, text.len().min(u16::MAX as usize) as u16));
                new_dir_ids.insert(text.to_string().into_boxed_str(), id);
                id
            });
            let name = self.name(entry);
            let name_off = new_names.len() as u32;
            new_names.push_str(name);
            new_entries.push(pack_entry(
                name_off,
                name.len() as u16,
                new_dir_id,
                entry_is_dir(entry),
            ));
        }
        self.dir_names = new_dir_names;
        self.dir_meta = new_dir_meta;
        self.dir_ids = new_dir_ids;
        self.names = new_names;
        self.entries = new_entries;
    }

    fn snapshot(&self) -> IndexSnapshot {
        IndexSnapshot {
            dir_names: self.dir_names.clone(),
            dir_meta: self.dir_meta.clone(),
            names: self.names.clone(),
            entries: self.entries.clone(),
            built_at: self.built_at,
        }
    }

    fn intern_dir(&mut self, path: &Path) -> Option<(u32, bool)> {
        let key = dir_key_text(path);
        if let Some(&id) = self.dir_ids.get(key.as_str()) {
            return Some((id, false));
        }
        let id = self.dir_meta.len();
        if id > ENTRY_DIR_MASK as usize
            || key.len() > u16::MAX as usize
            || self.dir_names.len() + key.len() > 33_000_000
        {
            return None;
        }
        let offset = self.dir_names.len() as u32;
        self.dir_names.push_str(&key);
        self.dir_meta.push((offset, key.len() as u16));
        self.dir_ids.insert(key.into_boxed_str(), id as u32);
        Some((id as u32, true))
    }

    fn push_entry(&mut self, path: &Path, is_dir: bool) -> bool {
        let Some(name) = path.file_name().and_then(|name| name.to_str()) else {
            return false;
        };
        if name.is_empty() || name.len() > 32_000 || self.entries.len() >= INDEX_CAP {
            return false;
        }
        if self.names.len() + name.len() > 33_000_000 {
            self.compact_if_needed();
        }
        let Some(parent) = path.parent() else {
            return false;
        };
        let Some((dir_id, _)) = self.intern_dir(parent) else {
            return false;
        };
        let name_off = self.names.len();
        if name_off + name.len() > 33_000_000 {
            return false;
        }
        self.names.push_str(name);
        self.entries.push(pack_entry(
            name_off as u32,
            name.len() as u16,
            dir_id,
            is_dir,
        ));
        if let Some(pinyins) = self.pinyin.get_mut() {
            if pinyins.len() + 1 == self.entries.len() {
                pinyins.push(pinyin_for_name(name));
            } else {
                self.pinyin.take();
            }
        }
        true
    }

    /// 增量刷新一个目录的直接子项；删除旧子项、移除已消失子目录子树并补扫新增子目录子树。
    fn refresh_directory(&mut self, dir: &Path, settings: &FileSettings) -> bool {
        if !dir.is_dir() || is_skipped_for_settings(dir, settings) {
            return false;
        }
        let Some((dir_id, _)) = self.intern_dir(dir) else {
            return false;
        };
        let old_dirs: HashSet<String> = self
            .entries
            .iter()
            .filter(|entry| entry_dir_id(**entry) == dir_id && entry_is_dir(**entry))
            .map(|entry| self.name(*entry).to_lowercase())
            .collect();
        self.retain_entries(|entry| entry_dir_id(entry) != dir_id);
        let Ok(entries) = std::fs::read_dir(dir) else {
            return true;
        };
        let mut new_dirs: HashSet<String> = HashSet::new();
        let mut added_subdirs: Vec<PathBuf> = Vec::new();
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().to_string();
            if name.is_empty() || (!settings.include_hidden && name.starts_with('.')) {
                continue;
            }
            let path = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            let attrs = std::os::windows::fs::MetadataExt::file_attributes(&meta);
            if attrs & 0x400 != 0 {
                continue;
            }
            if !settings.include_hidden && attrs & 0x6 != 0 {
                continue;
            }
            if is_excluded_path(&path, &name, &settings.excludes) {
                continue;
            }
            let is_dir = meta.is_dir();
            if is_dir {
                if is_always_excluded_dir(&name)
                    || is_noise_dir(&name)
                    || is_skipped_for_settings(&path, settings)
                {
                    continue;
                }
                let lower = name.to_lowercase();
                if !old_dirs.contains(&lower) {
                    added_subdirs.push(path.clone());
                }
                new_dirs.insert(lower);
                self.intern_dir(&path);
                self.push_entry(&path, true);
            } else if meta.is_file() {
                self.push_entry(&path, false);
            }
        }
        for old in old_dirs {
            if !new_dirs.contains(&old) {
                self.remove_prefix(&dir.join(old));
            }
        }
        // 移入或新建的目录需要递归补扫其子树（限制单次补扫上限防止卡顿）。
        let mut budget = 4096usize;
        for subdir in added_subdirs {
            if budget == 0 {
                break;
            }
            self.scan_added_subtree(&subdir, settings, 0, &mut budget);
        }
        self.compact_if_needed();
        self.built_at = now_secs();
        true
    }

    fn scan_added_subtree(
        &mut self,
        dir: &Path,
        settings: &FileSettings,
        depth: usize,
        budget: &mut usize,
    ) {
        if depth > 32 || *budget == 0 || is_skipped_for_settings(dir, settings) {
            return;
        }
        let Ok(entries) = std::fs::read_dir(dir) else {
            return;
        };
        let mut subdirs = Vec::new();
        for entry in entries.flatten() {
            if *budget == 0 {
                break;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if name.is_empty() || (!settings.include_hidden && name.starts_with('.')) {
                continue;
            }
            let path = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            let attrs = std::os::windows::fs::MetadataExt::file_attributes(&meta);
            if attrs & 0x400 != 0 || (!settings.include_hidden && attrs & 0x6 != 0) {
                continue;
            }
            if is_excluded_path(&path, &name, &settings.excludes) {
                continue;
            }
            if meta.is_dir() {
                if is_always_excluded_dir(&name)
                    || is_noise_dir(&name)
                    || is_skipped_for_settings(&path, settings)
                {
                    continue;
                }
                self.intern_dir(&path);
                if self.push_entry(&path, true) {
                    *budget = budget.saturating_sub(1);
                }
                subdirs.push(path);
            } else if meta.is_file() && self.push_entry(&path, false) {
                *budget = budget.saturating_sub(1);
            }
        }
        for sub in subdirs {
            if *budget == 0 {
                break;
            }
            self.scan_added_subtree(&sub, settings, depth + 1, budget);
        }
    }

    fn remove_prefix(&mut self, path: &Path) -> bool {
        let prefix = dir_key_text(path).to_lowercase();
        let mut ids: HashSet<u32> = HashSet::new();
        for (key, id) in &self.dir_ids {
            let key = key.to_lowercase();
            if key == prefix || key.starts_with(&(prefix.clone() + "\\")) {
                ids.insert(*id);
            }
        }
        if ids.is_empty() {
            return false;
        }
        if self.retain_entries(|entry| !ids.contains(&entry_dir_id(entry))) {
            self.compact_if_needed();
            self.built_at = now_secs();
            true
        } else {
            false
        }
    }

    /// 无关键词时按固定步长均匀抽样，供只有 size:/modified: 条件时做候选池。
    pub fn browse(&self, limit: usize) -> Vec<(FileEntry, i32)> {
        if limit == 0 || self.entries.is_empty() {
            return Vec::new();
        }
        let step = self.entries.len().div_ceil(limit).max(1);
        let mut out = Vec::new();
        let mut index = 0usize;
        while index < self.entries.len() && out.len() < limit {
            let entry = self.entries[index];
            out.push((
                FileEntry {
                    name: self.name(entry).to_string(),
                    path: self.path_of(entry),
                    pinyin: None,
                    is_dir: entry_is_dir(entry),
                },
                0,
            ));
            index += step;
        }
        out
    }

    /// 流式写出，使用进程+序号唯一临时文件避免并发保存竞态。
    fn save(&self, path: &Path) -> std::io::Result<()> {
        save_index_parts(
            path,
            &self.dir_names,
            &self.dir_meta,
            &self.names,
            &self.entries,
            self.built_at,
        )
    }

    /// 流式读取：不把 20+ MB 的缓存文件整体读进内存，避免启动峰值；校验全部 UTF-8 字符边界。
    fn load(path: &Path) -> Option<Self> {
        use std::io::{BufReader, Read};
        let file = std::fs::File::open(path).ok()?;
        let mut reader = BufReader::new(file);
        let mut magic = [0u8; 8];
        reader.read_exact(&mut magic).ok()?;
        if &magic != INDEX_MAGIC {
            return None;
        }
        let count = read_u32_reader(&mut reader)? as usize;
        let dir_count = read_u32_reader(&mut reader)? as usize;
        let names_len = read_u32_reader(&mut reader)? as usize;
        let dir_names_len = read_u32_reader(&mut reader)? as usize;
        let built_at = read_u64_reader(&mut reader)?;
        if count == 0
            || count > 3_000_000
            || dir_count > 600_000
            || names_len > 64 * 1024 * 1024
            || dir_names_len > 64 * 1024 * 1024
        {
            return None;
        }
        let mut dir_meta = Vec::with_capacity(dir_count);
        for _ in 0..dir_count {
            let off = read_u32_reader(&mut reader)?;
            let len = read_u16_reader(&mut reader)?;
            let end = (off as usize).checked_add(len as usize)?;
            if end > dir_names_len {
                return None;
            }
            dir_meta.push((off, len));
        }
        let mut dir_names_raw = vec![0u8; dir_names_len];
        reader.read_exact(&mut dir_names_raw).ok()?;
        let dir_names = String::from_utf8(dir_names_raw).ok()?;
        let mut names_raw = vec![0u8; names_len];
        reader.read_exact(&mut names_raw).ok()?;
        let names = String::from_utf8(names_raw).ok()?;
        let mut raw = vec![0u8; count.checked_mul(8)?];
        reader.read_exact(&mut raw).ok()?;
        let mut entries = Vec::with_capacity(count);
        for chunk in raw.as_chunks::<8>().0 {
            let entry = u64::from_le_bytes(*chunk);
            let start = entry_name_off(entry) as usize;
            let end = start.checked_add(entry_name_len(entry) as usize)?;
            if entry_dir_id(entry) as usize >= dir_meta.len()
                || end > names.len()
                || !names.is_char_boundary(start)
                || !names.is_char_boundary(end)
            {
                return None;
            }
            entries.push(entry);
        }
        let mut dir_ids = HashMap::with_capacity(dir_meta.len());
        for (id, &(off, len)) in dir_meta.iter().enumerate() {
            let start = off as usize;
            let end = start + len as usize;
            if !dir_names.is_char_boundary(start) || !dir_names.is_char_boundary(end) {
                return None;
            }
            let key = &dir_names[start..end];
            dir_ids.insert(key.to_string().into_boxed_str(), id as u32);
        }
        Some(Self {
            dir_names,
            dir_meta,
            dir_ids,
            names,
            entries,
            built_at,
            pinyin: OnceLock::new(),
        })
    }
}

struct IndexSnapshot {
    dir_names: String,
    dir_meta: Vec<(u32, u16)>,
    names: String,
    entries: Vec<u64>,
    built_at: u64,
}

static SAVE_SEQ: AtomicU64 = AtomicU64::new(0);

fn save_index_parts(
    path: &Path,
    dir_names: &str,
    dir_meta: &[(u32, u16)],
    names: &str,
    entries: &[u64],
    built_at: u64,
) -> std::io::Result<()> {
    use std::io::{BufWriter, Write};
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let seq = SAVE_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = path.with_file_name(format!("file-index.{}.{seq}.tmp", std::process::id()));
    let write_res = (|| -> std::io::Result<()> {
        let file = std::fs::File::create(&tmp)?;
        let mut writer = BufWriter::new(file);
        writer.write_all(INDEX_MAGIC)?;
        writer.write_all(&(entries.len() as u32).to_le_bytes())?;
        writer.write_all(&(dir_meta.len() as u32).to_le_bytes())?;
        writer.write_all(&(names.len() as u32).to_le_bytes())?;
        writer.write_all(&(dir_names.len() as u32).to_le_bytes())?;
        writer.write_all(&built_at.to_le_bytes())?;
        for (off, len) in dir_meta {
            writer.write_all(&off.to_le_bytes())?;
            writer.write_all(&len.to_le_bytes())?;
        }
        writer.write_all(dir_names.as_bytes())?;
        writer.write_all(names.as_bytes())?;
        for entry in entries {
            writer.write_all(&entry.to_le_bytes())?;
        }
        writer.flush()
    })();
    if let Err(err) = write_res {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    if let Err(err) = std::fs::rename(&tmp, path) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

fn pinyin_for_name(name: &str) -> Option<Box<Pinyin>> {
    if name.is_ascii() {
        None
    } else {
        search::pinyin_of(name).map(Box::new)
    }
}

fn build_pinyin_vec(index: &FileIndex) -> Vec<Option<Box<Pinyin>>> {
    index
        .entries
        .iter()
        .map(|entry| pinyin_for_name(index.name(*entry)))
        .collect()
}

fn read_u16_reader<R: std::io::Read>(reader: &mut R) -> Option<u16> {
    let mut raw = [0u8; 2];
    reader.read_exact(&mut raw).ok()?;
    Some(u16::from_le_bytes(raw))
}

fn read_u32_reader<R: std::io::Read>(reader: &mut R) -> Option<u32> {
    let mut raw = [0u8; 4];
    reader.read_exact(&mut raw).ok()?;
    Some(u32::from_le_bytes(raw))
}

fn read_u64_reader<R: std::io::Read>(reader: &mut R) -> Option<u64> {
    let mut raw = [0u8; 8];
    reader.read_exact(&mut raw).ok()?;
    Some(u64::from_le_bytes(raw))
}

/// 一次建索引的汇总数据。
#[derive(Clone, Copy, Debug, Default)]
pub struct BuildStats {
    pub entries: usize,
    pub skipped: usize,
    pub denied: usize,
}

/// 建索引过程中发给界面的消息。
enum IndexEvent {
    Loaded(FileIndex),
    Progress(BuildStats),
    Built(FileIndex, BuildStats),
    Done,
    Failed(String),
}

pub struct Finder {
    files: Vec<FileEntry>,
    pending: Option<Receiver<Vec<FileEntry>>>,
    index: Option<FileIndex>,
    index_events: Option<Receiver<IndexEvent>>,
    watch_events: Option<Receiver<PathBuf>>,
    watchers: Vec<WatcherGuard>,
    save_done: Option<Receiver<bool>>,
    everything: Option<Everything>,
    status: String,
    building: bool,
    scan: FileSettings,
    dirty: bool,
    last_save: Instant,
    build_stats: Option<BuildStats>,
    build_started: Option<Instant>,
    build_elapsed_ms: Option<u64>,
}

impl Finder {
    /// 带扫描设置构建：启动时传入 state.tsv 中的文件搜索设置。
    pub fn build_with(scan: FileSettings) -> Self {
        let mut finder = Self {
            files: Vec::new(),
            pending: None,
            index: None,
            index_events: None,
            watch_events: None,
            watchers: Vec::new(),
            save_done: None,
            everything: load_everything(),
            status: String::new(),
            building: false,
            scan,
            dirty: false,
            last_save: Instant::now(),
            build_stats: None,
            build_started: None,
            build_elapsed_ms: None,
        };
        // 有缓存时先不扫常用目录：索引加载通常几十毫秒，兜底列表只是浪费内存。
        if !index_cache_path().exists() {
            finder.spawn_scan();
        }
        finder.spawn_index();
        finder.restart_watchers();
        finder
    }

    fn restart_watchers(&mut self) {
        self.watchers.clear();
        let (watch_tx, watch_rx) = mpsc::channel();
        for root in scan_roots(&self.scan) {
            self.watchers
                .push(spawn_directory_watcher(root, watch_tx.clone()));
        }
        self.watch_events = Some(watch_rx);
    }

    /// 更新下一次重建使用的扫描设置；已有索引保留到用户点「重建」。
    pub fn set_scan_settings(&mut self, settings: FileSettings) -> bool {
        if self.scan == settings {
            return false;
        }
        self.scan = settings;
        true
    }

    fn spawn_scan(&mut self) {
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(scan_common_dirs());
        });
    }

    fn spawn_index(&mut self) {
        let (tx, rx) = mpsc::sync_channel(16);
        self.index_events = Some(rx);
        self.building = true;
        self.build_started = Some(Instant::now());
        self.build_elapsed_ms = None;
        let path = index_cache_path();
        let scan = self.scan.clone();
        std::thread::spawn(move || {
            let existing = FileIndex::load(&path);
            let fresh = existing.as_ref().is_some_and(|index| {
                now_secs().saturating_sub(index.built_at) < CACHE_MAX_AGE_SECS
                    || std::env::var_os("RUTOOLS_NO_REBUILD").is_some()
            });
            if let Some(index) = existing {
                index.warm_pinyin();
                let _ = tx.send(IndexEvent::Loaded(index));
                if fresh {
                    let _ = tx.send(IndexEvent::Done);
                    return;
                }
            }
            match build_index(&tx, &scan) {
                Some((index, stats)) => {
                    index.warm_pinyin();
                    let _ = index.save(&path);
                    let _ = tx.send(IndexEvent::Built(index, stats));
                }
                None => {
                    let _ = tx.send(IndexEvent::Failed(
                        "无法读取磁盘目录；文件搜索暂用常用目录".to_string(),
                    ));
                }
            }
        });
    }

    /// 手动重建索引：保留当前索引继续可搜，新索引建好后热替换并同步重建目录监听器。
    pub fn rebuild(&mut self) {
        if self.building {
            return;
        }
        self.restart_watchers();
        let (tx, rx) = mpsc::sync_channel(16);
        self.index_events = Some(rx);
        self.building = true;
        self.build_started = Some(Instant::now());
        self.build_elapsed_ms = None;
        self.status = "正在建立文件索引".to_string();
        let path = index_cache_path();
        let scan = self.scan.clone();
        std::thread::spawn(move || match build_index(&tx, &scan) {
            Some((index, stats)) => {
                index.warm_pinyin();
                let _ = index.save(&path);
                let _ = tx.send(IndexEvent::Built(index, stats));
            }
            None => {
                let _ = tx.send(IndexEvent::Failed(
                    "无法读取磁盘目录；文件搜索暂用常用目录".to_string(),
                ));
            }
        });
    }

    /// 每帧调用；后台扫描 / 索引有更新时返回 true。
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        if let Some(rx) = &self.pending
            && let Ok(files) = rx.try_recv()
        {
            self.pending = None;
            self.files = files;
            changed = true;
        }
        let mut need_fallback = false;
        if let Some(rx) = &self.index_events {
            loop {
                match rx.try_recv() {
                    Ok(IndexEvent::Loaded(index)) => {
                        self.status = format!("文件索引 {} 项", index.len());
                        self.index = Some(index);
                        self.dirty = false;
                        self.last_save = Instant::now();
                        // 索引就绪后不再需要常用目录兜底列表，释放那几 MB。
                        self.files.clear();
                        self.files.shrink_to_fit();
                        changed = true;
                    }
                    Ok(IndexEvent::Progress(stats)) => {
                        self.status = format!("正在建立文件索引 {} 项", stats.entries);
                        self.build_stats = Some(stats);
                        changed = true;
                    }
                    Ok(IndexEvent::Built(index, stats)) => {
                        self.status = format!("文件索引 {} 项", index.len());
                        self.build_stats = Some(stats);
                        if let Some(started) = self.build_started.take() {
                            self.build_elapsed_ms = Some(started.elapsed().as_millis() as u64);
                        }
                        self.index = Some(index);
                        self.dirty = false;
                        self.last_save = Instant::now();
                        self.files.clear();
                        self.files.shrink_to_fit();
                        self.building = false;
                        changed = true;
                    }
                    Ok(IndexEvent::Done) => {
                        if let Some(started) = self.build_started.take() {
                            self.build_elapsed_ms = Some(started.elapsed().as_millis() as u64);
                        }
                        self.building = false;
                    }
                    Ok(IndexEvent::Failed(message)) => {
                        self.status = message;
                        self.building = false;
                        self.build_started = None;
                        need_fallback = self.files.is_empty();
                        changed = true;
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        self.index_events = None;
                        self.building = false;
                        break;
                    }
                }
            }
        }
        if need_fallback {
            self.spawn_scan();
        }
        if let Some(rx) = &self.save_done {
            match rx.try_recv() {
                Ok(_) | Err(mpsc::TryRecvError::Disconnected) => {
                    self.save_done = None;
                }
                Err(mpsc::TryRecvError::Empty) => {}
            }
        }
        // 单帧最多处理 32 个监听路径，防止批量文件改动阻塞 UI 主线程。
        let mut watched = BTreeSet::new();
        if let Some(rx) = &self.watch_events {
            while watched.len() < 32 {
                match rx.try_recv() {
                    Ok(path) => {
                        watched.insert(path);
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        self.watch_events = None;
                        break;
                    }
                }
            }
        }
        if !watched.is_empty() {
            let mut watched_changed = false;
            for path in watched {
                watched_changed |= self.apply_watch_path(&path);
            }
            if watched_changed {
                if let Some(index) = &self.index {
                    self.status = format!("文件索引 {} 项 · 已增量更新", index.len());
                }
                self.dirty = true;
                changed = true;
            }
        }
        if self.dirty
            && !self.building
            && self.save_done.is_none()
            && self.last_save.elapsed() >= Duration::from_secs(15)
            && let Some(index) = &self.index
        {
            let snapshot = index.snapshot();
            let path = index_cache_path();
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || {
                let ok = save_index_parts(
                    &path,
                    &snapshot.dir_names,
                    &snapshot.dir_meta,
                    &snapshot.names,
                    &snapshot.entries,
                    snapshot.built_at,
                )
                .is_ok();
                let _ = tx.send(ok);
            });
            self.save_done = Some(rx);
            self.dirty = false;
            self.last_save = Instant::now();
        }
        changed
    }

    /// 把一次文件系统事件落到内存索引：删除先清掉路径前缀，再刷新受影响的目录。
    fn apply_watch_path(&mut self, path: &Path) -> bool {
        let scan = self.scan.clone();
        if is_skipped_for_settings(path, &scan) {
            return false;
        }
        let mut changed = false;
        if !path.exists()
            && let Some(index) = &mut self.index
        {
            changed |= index.remove_prefix(path);
        }
        let mut dirs: Vec<PathBuf> = Vec::new();
        if let Some(parent) = path.parent() {
            dirs.push(parent.to_path_buf());
        }
        if path.is_dir() {
            dirs.push(path.to_path_buf());
        }
        dirs.sort();
        dirs.dedup();
        for dir in dirs {
            if let Some(index) = &mut self.index {
                changed |= index.refresh_directory(&dir, &scan);
            }
        }
        changed
    }

    pub fn len(&self) -> usize {
        self.index.as_ref().map_or(self.files.len(), FileIndex::len)
    }

    pub fn status(&self) -> &str {
        &self.status
    }

    pub fn index_stats(&self) -> Option<(usize, usize, usize, usize)> {
        self.index.as_ref().map(FileIndex::stats)
    }

    pub fn building(&self) -> bool {
        self.building
    }

    pub fn build_stats(&self) -> Option<BuildStats> {
        self.build_stats
    }

    pub fn build_progress(&self) -> Option<f32> {
        self.building.then(|| {
            self.build_stats
                .map_or(0.0, |stats| stats.entries as f32 / INDEX_CAP as f32)
                .clamp(0.0, 0.99)
        })
    }

    pub fn build_elapsed_ms(&self) -> Option<u64> {
        self.build_elapsed_ms
    }

    pub fn updated_at(&self) -> Option<u64> {
        self.index.as_ref().map(|index| index.built_at)
    }

    pub fn cache_size_bytes(&self) -> u64 {
        std::fs::metadata(index_cache_path())
            .map(|meta| meta.len())
            .unwrap_or(0)
    }

    /// 建索引时给界面的一句话；建完返回 None。
    pub fn note(&self) -> Option<String> {
        if !self.building {
            if self.status.contains("无法读取磁盘目录") {
                return Some("仅常用目录".to_string());
            }
            return None;
        }
        if let Some(rest) = self.status.strip_prefix("正在建立文件索引 ") {
            let count = rest.trim_end_matches(" 项");
            if let Ok(value) = count.parse::<usize>() {
                if value >= 10_000 {
                    return Some(format!("建索引 {:.1} 万", value as f32 / 10_000.0));
                }
                return Some(format!("建索引 {value}"));
            }
        }
        Some("建索引中".to_string())
    }

    /// 搜索文件：Everything 可用且返回足量结果时直接返回，否则合并兜底索引。
    pub fn search(&self, query: &str, limit: usize) -> Vec<(FileEntry, i32)> {
        let mut out: Vec<(FileEntry, i32)> = Vec::new();
        if let Some(entry) = everything_search(&self.everything, query, limit) {
            out.extend(entry);
        }
        if out.len() < limit {
            if let Some(index) = &self.index {
                out.extend(index.search(query, limit));
            } else {
                for file in &self.files {
                    if out.len() >= limit * 2 {
                        break;
                    }
                    let parent = file.parent();
                    let fields = [
                        (file.name.as_str(), file.pinyin.as_ref(), 100),
                        (parent.as_str(), None, 45),
                    ];
                    if let Some(score) = search::best_score(query, &fields) {
                        out.push((file.clone(), score));
                    }
                }
            }
        }
        let mut seen = HashSet::new();
        out.retain(|(file, _)| seen.insert(file.path.clone()));
        out.sort_by_key(|a| std::cmp::Reverse(a.1));
        out.truncate(limit);
        out
    }

    /// 没有关键词的语法过滤（如仅 size:>10M）用：均匀抽样索引候选，不排序。
    pub fn browse(&self, limit: usize) -> Vec<(FileEntry, i32)> {
        if let Some(index) = &self.index {
            return index.browse(limit);
        }
        self.files
            .iter()
            .take(limit)
            .cloned()
            .map(|file| (file, 0))
            .collect()
    }
}

impl Drop for Finder {
    fn drop(&mut self) {
        if self.dirty
            && let Some(index) = &self.index
        {
            let _ = index.save(&index_cache_path());
        }
    }
}

fn everything_search(
    everything: &Option<Everything>,
    query: &str,
    limit: usize,
) -> Option<Vec<(FileEntry, i32)>> {
    let everything = everything.as_ref()?;
    if query.trim().chars().count() < 2 {
        return None;
    }
    let wide: Vec<u16> = OsStr::new(query)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: 函数指针来自 Everything64.dll 的导出表；宽字符串以 0 结尾，缓冲区足够大。
    unsafe {
        let raw_limit = (limit.saturating_mul(3)).min(u32::MAX as usize) as u32;
        (everything.set_search)(wide.as_ptr());
        (everything.set_max)(raw_limit);
        if (everything.query)(1) == 0 {
            return None;
        }
        let count = (everything.num_results)().min(raw_limit);
        let mut out = Vec::with_capacity(limit.min(count as usize));
        let mut buf = vec![0u16; 32768];
        for index in 0..count {
            if out.len() >= limit {
                break;
            }
            let copied = (everything.result_path)(index, buf.as_mut_ptr(), buf.len() as u32);
            if copied == 0 {
                continue;
            }
            let path = PathBuf::from(String::from_utf16_lossy(&buf[..copied as usize]));
            if is_always_excluded_path(&path) {
                continue;
            }
            let is_dir = std::fs::metadata(&path)
                .map(|meta| meta.is_dir())
                .unwrap_or(false);
            if let Some(entry) = FileEntry::new(path, is_dir) {
                out.push((entry, 1000 - out.len() as i32));
            }
        }
        Some(out)
    }
}

fn load_everything() -> Option<Everything> {
    let mut candidates = Vec::new();
    for env_key in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(dir) = std::env::var_os(env_key) {
            candidates.push(
                PathBuf::from(dir)
                    .join("Everything")
                    .join("Everything64.dll"),
            );
        }
    }
    for fallback in [
        "C:\\Program Files\\Everything\\Everything64.dll",
        "C:\\Program Files (x86)\\Everything\\Everything64.dll",
    ] {
        let p = PathBuf::from(fallback);
        if !candidates.contains(&p) {
            candidates.push(p);
        }
    }
    for candidate in candidates {
        if !candidate.is_file() {
            continue;
        }
        let wide: Vec<u16> = candidate
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: 仅从绝对系统安装目录加载 Everything64.dll；失败时 FreeLibrary 释放句柄。
        unsafe {
            let module = LoadLibraryW(wide.as_ptr());
            if module == 0 {
                continue;
            }
            let set_search = GetProcAddress(module, c"Everything_SetSearchW".as_ptr() as *const u8);
            let set_max = GetProcAddress(module, c"Everything_SetMax".as_ptr() as *const u8);
            let query = GetProcAddress(module, c"Everything_QueryW".as_ptr() as *const u8);
            let num_results =
                GetProcAddress(module, c"Everything_GetNumResults".as_ptr() as *const u8);
            let result_path = GetProcAddress(
                module,
                c"Everything_GetResultFullPathNameW".as_ptr() as *const u8,
            );
            if let (
                Some(set_search),
                Some(set_max),
                Some(query),
                Some(num_results),
                Some(result_path),
            ) = (set_search, set_max, query, num_results, result_path)
            {
                return Some(Everything {
                    set_search: std::mem::transmute::<
                        unsafe extern "system" fn() -> isize,
                        unsafe extern "system" fn(*const u16),
                    >(set_search),
                    set_max: std::mem::transmute::<
                        unsafe extern "system" fn() -> isize,
                        unsafe extern "system" fn(u32),
                    >(set_max),
                    query: std::mem::transmute::<
                        unsafe extern "system" fn() -> isize,
                        unsafe extern "system" fn(i32) -> i32,
                    >(query),
                    num_results: std::mem::transmute::<
                        unsafe extern "system" fn() -> isize,
                        unsafe extern "system" fn() -> u32,
                    >(num_results),
                    result_path: std::mem::transmute::<
                        unsafe extern "system" fn() -> isize,
                        unsafe extern "system" fn(u32, *mut u16, u32) -> u32,
                    >(result_path),
                });
            }
            FreeLibrary(module);
        }
    }
    None
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryW(name: *const u16) -> isize;
    fn FreeLibrary(module: isize) -> i32;
    fn GetProcAddress(
        module: isize,
        name: *const u8,
    ) -> Option<unsafe extern "system" fn() -> isize>;
    fn CreateFileW(
        name: *const u16,
        access: u32,
        share: u32,
        security: *const core::ffi::c_void,
        creation: u32,
        flags: u32,
        template: isize,
    ) -> isize;
    fn ReadDirectoryChangesW(
        handle: isize,
        buffer: *mut core::ffi::c_void,
        length: u32,
        subtree: i32,
        filter: u32,
        returned: *mut u32,
        overlapped: *mut core::ffi::c_void,
        completion: *mut core::ffi::c_void,
    ) -> i32;
    fn CancelIoEx(handle: isize, overlapped: *const core::ffi::c_void) -> i32;
    fn CloseHandle(handle: isize) -> i32;
}

/// 监听线程生命周期守卫：析构时通过 CancelIoEx 唤醒阻塞的 ReadDirectoryChangesW 并安全回收句柄。
struct WatcherGuard {
    stop: Arc<AtomicBool>,
    handle: Arc<Mutex<isize>>,
}

impl Drop for WatcherGuard {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Ok(guard) = self.handle.lock()
            && *guard != INVALID_HANDLE_VALUE
        {
            // SAFETY: 在持有句柄互斥锁期间调用 CancelIoEx，确保句柄尚未被 CloseHandle。
            unsafe {
                CancelIoEx(*guard, std::ptr::null());
            }
        }
    }
}

/// 为一个扫描根启动 ReadDirectoryChangesW 监听；事件只发路径，索引更新在主线程做。
fn spawn_directory_watcher(root: PathBuf, tx: Sender<PathBuf>) -> WatcherGuard {
    let stop = Arc::new(AtomicBool::new(false));
    let handle_slot = Arc::new(Mutex::new(INVALID_HANDLE_VALUE));
    let worker_stop = Arc::clone(&stop);
    let worker_handle = Arc::clone(&handle_slot);
    std::thread::spawn(move || {
        let wide: Vec<u16> = root
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: wide 以 0 结尾；目录句柄受 worker_handle 保护并在退出时关闭一次。
        let handle = unsafe {
            CreateFileW(
                wide.as_ptr(),
                FILE_LIST_DIRECTORY,
                FILE_SHARE_READ_WRITE_DELETE,
                std::ptr::null(),
                OPEN_EXISTING,
                FILE_FLAG_BACKUP_SEMANTICS,
                0,
            )
        };
        if handle == INVALID_HANDLE_VALUE {
            return;
        }
        if let Ok(mut guard) = worker_handle.lock() {
            if worker_stop.load(Ordering::SeqCst) {
                unsafe { CloseHandle(handle) };
                return;
            }
            *guard = handle;
        }
        let mut buffer = vec![0u64; 8192];
        let buf_bytes = buffer.len() * std::mem::size_of::<u64>();
        let name_field_off = std::mem::offset_of!(FileNotifyInformation, file_name);
        let entry_align = std::mem::align_of::<FileNotifyInformation>();
        while !worker_stop.load(Ordering::SeqCst) {
            let mut returned = 0u32;
            // SAFETY: buffer 为 64KB 的 8 字节对齐缓冲区；同步读取会在事件到达或 CancelIoEx 时返回。
            let ok = unsafe {
                ReadDirectoryChangesW(
                    handle,
                    buffer.as_mut_ptr().cast(),
                    buf_bytes as u32,
                    1,
                    FILE_NOTIFY_CHANGE,
                    &mut returned,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                )
            };
            if ok == 0 || worker_stop.load(Ordering::SeqCst) {
                break;
            }
            // returned == 0 表示内核通知缓冲溢出，触发根目录刷新并继续监听。
            if returned == 0 {
                if tx.send(root.clone()).is_err() {
                    break;
                }
                continue;
            }
            let valid_bytes = (returned as usize).min(buf_bytes);
            let base = buffer.as_ptr() as *const u8;
            let mut offset = 0usize;
            let mut receiver_closed = false;
            loop {
                if !offset.is_multiple_of(entry_align) || offset + name_field_off > valid_bytes {
                    break;
                }
                // SAFETY: offset 按 FileNotifyInformation 对齐且头部字段完整落在 valid_bytes 内。
                let info = unsafe { &*(base.add(offset) as *const FileNotifyInformation) };
                let byte_len = info.file_name_length as usize;
                let Some(name_end) = offset
                    .checked_add(name_field_off)
                    .and_then(|start| start.checked_add(byte_len))
                else {
                    break;
                };
                if name_end > valid_bytes {
                    break;
                }
                let name_len = byte_len / 2;
                if name_len > 0 {
                    // SAFETY: name_end <= valid_bytes，且 file_name 偏移对齐于 u16。
                    let name =
                        unsafe { std::slice::from_raw_parts(info.file_name.as_ptr(), name_len) };
                    if tx.send(root.join(String::from_utf16_lossy(name))).is_err() {
                        receiver_closed = true;
                        break;
                    }
                }
                if info.next_entry_offset == 0 {
                    break;
                }
                let Some(next) = offset.checked_add(info.next_entry_offset as usize) else {
                    break;
                };
                if next <= offset || next >= valid_bytes {
                    break;
                }
                offset = next;
            }
            if receiver_closed {
                break;
            }
        }
        if let Ok(mut guard) = worker_handle.lock() {
            let h = std::mem::replace(&mut *guard, INVALID_HANDLE_VALUE);
            if h != INVALID_HANDLE_VALUE {
                // SAFETY: handle 在锁保护下只关闭一次，Drop 中不会再对其调用 CancelIoEx。
                unsafe {
                    CloseHandle(h);
                }
            }
        }
    });
    WatcherGuard {
        stop,
        handle: handle_slot,
    }
}

fn index_cache_path() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("rutools")
        .join("file-index.bin")
}

fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 建索引：按扫描设置取根目录，跳过系统 / 构建目录，结果写进紧凑结构。
fn build_index(
    progress: &SyncSender<IndexEvent>,
    settings: &FileSettings,
) -> Option<(FileIndex, BuildStats)> {
    let mut builder = IndexBuilder::new();
    let roots = scan_roots(settings);
    if roots.is_empty() {
        return None;
    }
    let root_count = roots.len();
    for (idx, root) in roots.into_iter().enumerate() {
        let remaining_roots = (root_count - idx).max(1);
        let remaining_cap = INDEX_CAP.saturating_sub(builder.len());
        let quota = remaining_cap.div_ceil(remaining_roots);
        let root_limit = (builder.len() + quota).min(INDEX_CAP);
        walk(&root, &mut builder, progress, root_limit, settings);
        if builder.len() >= INDEX_CAP {
            break;
        }
    }
    if builder.len() == 0 {
        return None;
    }
    let stats = builder.stats();
    Some((builder.finish(), stats))
}

pub fn drive_roots() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for letter in b'C'..=b'Z' {
        let root = PathBuf::from(format!("{}:\\", letter as char));
        if root.is_dir() {
            out.push(root);
        }
    }
    out
}

fn scan_roots(settings: &FileSettings) -> Vec<PathBuf> {
    if settings.scopes.is_empty() {
        return drive_roots();
    }
    let mut out: Vec<PathBuf> = Vec::new();
    for scope in &settings.scopes {
        let trimmed = scope.trim();
        if trimmed.is_empty() {
            continue;
        }
        let path = PathBuf::from(trimmed);
        if path.is_dir() && !out.contains(&path) {
            out.push(path);
        }
    }
    out
}

fn walk(
    root: &Path,
    builder: &mut IndexBuilder,
    progress: &SyncSender<IndexEvent>,
    limit: usize,
    settings: &FileSettings,
) {
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        if builder.len() >= INDEX_CAP || builder.len() >= limit {
            return;
        }
        if depth > 64 {
            builder.skipped += 1;
            continue;
        }
        if is_skipped_under_root(root, &dir) {
            builder.skipped += 1;
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            builder.denied += 1;
            continue;
        };
        for entry in entries.flatten() {
            if builder.len() >= INDEX_CAP || builder.len() >= limit {
                return;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if name.is_empty() || (!settings.include_hidden && name.starts_with('.')) {
                continue;
            }
            let path = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            let attrs = std::os::windows::fs::MetadataExt::file_attributes(&meta);
            if attrs & 0x400 != 0 {
                continue;
            }
            if !settings.include_hidden && attrs & 0x6 != 0 {
                continue;
            }
            if is_excluded_path(&path, &name, &settings.excludes) {
                builder.skipped += 1;
                continue;
            }
            let is_dir = meta.is_dir();
            if is_dir {
                if is_always_excluded_dir(&name)
                    || is_noise_dir(&name)
                    || is_skipped_under_root(root, &path)
                {
                    builder.skipped += 1;
                    continue;
                }
                builder.push(&path, true);
                stack.push((path, depth + 1));
            } else if meta.is_file() {
                builder.push(&path, false);
            }
            if builder.len().is_multiple_of(4096) {
                let _ = progress.try_send(IndexEvent::Progress(builder.stats()));
            }
        }
    }
}

/// 排除规则：不含路径分隔符的模式只匹配文件名；含分隔符的匹配完整路径。
/// 规则大小写不敏感，支持 * 与 ?。
fn is_excluded_path(path: &Path, name: &str, patterns: &[String]) -> bool {
    let path_text = path.to_string_lossy().replace('/', "\\").to_lowercase();
    let name_text = name.to_lowercase();
    for raw in patterns {
        let pattern = raw.trim().replace('/', "\\").to_lowercase();
        if pattern.is_empty() {
            continue;
        }
        let hit = if pattern.contains('\\') {
            glob_match(&pattern, &path_text)
        } else {
            glob_match(&pattern, &name_text)
        };
        if hit {
            return true;
        }
    }
    false
}

pub(crate) fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let s: Vec<char> = text.chars().collect();
    let (mut pi, mut si) = (0usize, 0usize);
    let mut star: Option<usize> = None;
    let mut star_si = 0usize;
    while si < s.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == s[si]) {
            pi += 1;
            si += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            star_si = si;
            pi += 1;
        } else if let Some(star_pi) = star {
            pi = star_pi + 1;
            star_si += 1;
            si = star_si;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// 始终排除的系统目录与开发缓存目录（大小写不敏感，不受任何开关影响）。
pub(crate) fn is_always_excluded_dir(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "appdata"
            | "node_modules"
            | ".git"
            | "$recycle.bin"
            | "system volume information"
            | "__pycache__"
            | ".cargo"
            | ".rustup"
            | ".gradle"
            | ".nuget"
            | "windows"
            | "windows.old"
            | "winsxs"
            | "windowsapps"
            | "target"
            | "dist"
            | "build"
            | "obj"
            | "venv"
            | ".venv"
            | ".pytest_cache"
            | ".mypy_cache"
            | ".ruff_cache"
            | ".tox"
            | ".next"
            | ".nuxt"
            | ".parcel-cache"
            | ".turbo"
            | ".svelte-kit"
            | ".pnpm-store"
            | ".npm"
            | ".yarn"
            | ".m2"
            | ".ivy2"
            | ".sbt"
            | ".cache"
            | "recovery"
            | "perflogs"
            | "config.msi"
            | "msocache"
            | "windows defender"
    )
}

fn is_noise_dir(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "cache"
            | "caches"
            | "cachedata"
            | "code cache"
            | "gpucache"
            | "dawncache"
            | "crashpad"
            | "temp"
            | "tmp"
            | "logs"
    )
}

/// 路径是否命中始终排除规则（任一目录段命中或命中已知缓存/系统子路径）。
pub(crate) fn is_always_excluded_path(path: &Path) -> bool {
    for part in path.components() {
        if let Component::Normal(name) = part
            && let Some(name) = name.to_str()
            && (is_always_excluded_dir(name) || is_noise_dir(name))
        {
            return true;
        }
    }
    let normalized = path
        .to_string_lossy()
        .replace('/', "\\")
        .to_ascii_lowercase();
    let wrapped = if normalized.starts_with('\\') {
        normalized
    } else {
        format!("\\{normalized}")
    };
    wrapped.contains("\\go\\pkg\\mod")
        || wrapped.contains("\\site-packages")
        || wrapped.contains("\\package cache")
        || wrapped.contains("\\programdata\\microsoft\\windows defender")
        || wrapped.contains("\\program files\\windowsapps")
}

/// 在给定扫描根下检查 `path` 是否应跳过：
/// - 扫描根是盘符时，`strip_prefix(root)` 等价于整条相对路径，所有祖先与子目录均会受检；
/// - 显式指定子目录作为扫描根时，仅检查该根自身末级目录名及其下子路径，避免误拒位于 `%TEMP%` 下的目录。
fn is_skipped_under_root(root: &Path, path: &Path) -> bool {
    if let Some(root_name) = root.file_name().and_then(|n| n.to_str())
        && is_always_excluded_dir(root_name)
    {
        return true;
    }
    if let Ok(rel) = path.strip_prefix(root) {
        if rel.as_os_str().is_empty() {
            return false;
        }
        return is_always_excluded_path(rel);
    }
    is_always_excluded_path(path)
}

fn is_skipped_for_settings(path: &Path, settings: &FileSettings) -> bool {
    if !settings.scopes.is_empty() {
        for raw in &settings.scopes {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            let root = Path::new(trimmed);
            if path.strip_prefix(root).is_ok() {
                return is_skipped_under_root(root, path);
            }
        }
    }
    is_always_excluded_path(path)
}

struct IndexBuilder {
    dir_names: String,
    dir_meta: Vec<(u32, u16)>,
    dir_ids: HashMap<Box<str>, u32>,
    names: String,
    entries: Vec<u64>,
    skipped: usize,
    denied: usize,
}

impl IndexBuilder {
    fn new() -> Self {
        let mut builder = Self {
            dir_names: String::new(),
            dir_meta: Vec::new(),
            dir_ids: HashMap::new(),
            names: String::new(),
            entries: Vec::new(),
            skipped: 0,
            denied: 0,
        };
        builder.intern_dir(Path::new(""));
        builder
    }

    fn len(&self) -> usize {
        self.entries.len()
    }

    fn stats(&self) -> BuildStats {
        BuildStats {
            entries: self.entries.len(),
            skipped: self.skipped,
            denied: self.denied,
        }
    }

    fn intern_dir(&mut self, path: &Path) -> u32 {
        let text = path.to_string_lossy();
        let mut key = text.as_ref();
        if key.len() > 1 {
            key = key.trim_end_matches(['\\', '/']);
        }
        if let Some(&id) = self.dir_ids.get(key) {
            return id;
        }
        let id = self.dir_meta.len() as u32;
        let offset = self.dir_names.len() as u32;
        self.dir_names.push_str(key);
        self.dir_meta
            .push((offset, key.len().min(u16::MAX as usize) as u16));
        self.dir_ids.insert(key.to_string().into_boxed_str(), id);
        id
    }

    fn push(&mut self, path: &Path, is_dir: bool) {
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            return;
        };
        if name.is_empty() || name.len() > 512 || path.as_os_str().len() > 900 {
            return;
        }
        // 紧凑格式的位宽上限：名字区 32MB、目录 51 万、单个名字 32KB。
        if self.entries.len() >= INDEX_CAP
            || self.names.len() + name.len() > 33_000_000
            || self.dir_meta.len() > 520_000
            || name.len() > 32_000
        {
            return;
        }
        let Some(parent) = path.parent() else {
            return;
        };
        let dir_id = self.intern_dir(parent);
        let name_off = self.names.len() as u32;
        self.names.push_str(name);
        self.entries
            .push(pack_entry(name_off, name.len() as u16, dir_id, is_dir));
    }

    fn finish(self) -> FileIndex {
        FileIndex {
            dir_names: self.dir_names,
            dir_meta: self.dir_meta,
            dir_ids: self.dir_ids,
            names: self.names,
            entries: self.entries,
            built_at: now_secs(),
            pinyin: OnceLock::new(),
        }
    }
}

fn score_name(query: &str, name: &str, is_dir: bool) -> Option<i32> {
    if name.len() < query.len() {
        return None;
    }
    let pos = find_ci(name, query)?;
    let qlen = query.len() as i32;
    let nlen = name.len() as i32;
    let mut score = if pos == 0 {
        if nlen == qlen {
            1200
        } else {
            1000 - (nlen - qlen).clamp(0, 100)
        }
    } else if is_boundary(name, pos) {
        880 - (pos as i32 / 2)
    } else {
        700 - pos as i32
    };
    if is_dir {
        score += 15;
    }
    Some(score.max(1))
}

/// 路径片段匹配：文件名不中时再看所在目录。分值刻意低于文件名命中。
fn score_path(query: &str, dir: &str, is_dir: bool) -> Option<i32> {
    if query.is_empty() || dir.is_empty() {
        return None;
    }
    let pos = find_ci(dir, query)?;
    let mut score = if pos == 0 {
        520 - ((dir.len() as i32 - query.len() as i32).clamp(0, 100))
    } else if is_boundary(dir, pos) {
        450 - (pos as i32 / 4)
    } else {
        320 - (pos as i32 / 8)
    };
    if is_dir {
        score += 5;
    }
    Some(score.max(1))
}

fn is_boundary(text: &str, byte_pos: usize) -> bool {
    if byte_pos == 0 {
        return true;
    }
    let prev = text[..byte_pos].chars().next_back().unwrap_or(' ');
    prev.is_whitespace() || matches!(prev, '-' | '_' | '.' | '/' | '\\' | '(' | '[' | '·')
}

/// 不分大小写的字节查找；非 ASCII 字节按原样比较。
fn find_ci(hay: &str, needle: &str) -> Option<usize> {
    let h = hay.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() || n.len() > h.len() {
        return None;
    }
    'outer: for start in 0..=h.len() - n.len() {
        for (offset, byte) in n.iter().enumerate() {
            if !eq_byte_ci(h[start + offset], *byte) {
                continue 'outer;
            }
        }
        return Some(start);
    }
    None
}

fn eq_byte_ci(a: u8, b: u8) -> bool {
    a == b || (a.is_ascii_alphabetic() && b.is_ascii_alphabetic() && a.eq_ignore_ascii_case(&b))
}

fn scan_common_dirs() -> Vec<FileEntry> {
    let mut roots = Vec::new();
    if let Some(home) = std::env::var_os("USERPROFILE") {
        let home = PathBuf::from(home);
        for name in ["Desktop", "Documents", "Downloads"] {
            let dir = home.join(name);
            if dir.is_dir() {
                roots.push(dir);
            }
        }
    }
    let mut out = Vec::new();
    for root in roots {
        walk_fallback(&root, 0, &mut out);
        if out.len() >= MAX_FILES {
            break;
        }
    }
    out
}

fn walk_fallback(dir: &Path, depth: usize, out: &mut Vec<FileEntry>) {
    if depth > MAX_DEPTH || out.len() >= MAX_FILES {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if out.len() >= MAX_FILES {
            return;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || is_always_excluded_dir(&name) || is_noise_dir(&name) {
            continue;
        }
        let path = entry.path();
        if is_always_excluded_path(&path) {
            continue;
        }
        let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
        if let Some(file) = FileEntry::new(path.clone(), is_dir) {
            out.push(file);
        }
        if is_dir {
            walk_fallback(&path, depth + 1, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn entry_skips_hidden() {
        assert!(FileEntry::new(PathBuf::from("C:\\tmp\\.git"), true).is_none());
        let entry = FileEntry::new(PathBuf::from("C:\\tmp\\预算.xlsx"), false).unwrap();
        assert_eq!(entry.name, "预算.xlsx");
        assert!(entry.pinyin.is_some());
    }

    #[test]
    fn scores_exact_over_prefix_over_inner() {
        let exact = score_name("settings", "settings", false).unwrap();
        let prefix = score_name("set", "settings", false).unwrap();
        let inner = score_name("tings", "settings", false).unwrap();
        assert!(exact > prefix && prefix > inner);
    }

    #[test]
    fn find_is_ascii_case_insensitive() {
        assert_eq!(find_ci("Hello.TXT", "hello"), Some(0));
        assert_eq!(find_ci("预算表.xlsx", "表"), Some(6));
        assert_eq!(find_ci("abc", "abcd"), None);
    }

    #[test]
    fn file_kind_classifies_extensions_and_folders() {
        assert_eq!(FileKind::of("报告.docx", false), Some(FileKind::Document));
        assert_eq!(FileKind::of("photo.JPG", false), Some(FileKind::Image));
        assert_eq!(FileKind::of("main.rs", false), Some(FileKind::Code));
        assert_eq!(FileKind::of("资料", true), Some(FileKind::Folder));
        assert_eq!(FileKind::of("data.bin", false), None);
    }

    #[test]
    fn excludes_match_name_or_full_path_globs() {
        let patterns = vec!["*.tmp".to_string(), "node_modules".to_string()];
        assert!(is_excluded_path(
            Path::new("C:\\x\\a.tmp"),
            "a.tmp",
            &patterns
        ));
        assert!(is_excluded_path(
            Path::new("C:\\x\\node_modules"),
            "node_modules",
            &patterns
        ));
        assert!(!is_excluded_path(
            Path::new("C:\\x\\a.txt"),
            "a.txt",
            &patterns
        ));
        let path_rule = vec!["*\\cache\\*".to_string()];
        assert!(is_excluded_path(
            Path::new("D:\\Cache\\x.dat"),
            "x.dat",
            &path_rule
        ));
        assert!(glob_match("a?c*", "abcdef"));
        assert!(!glob_match("a?c", "abcdef"));
    }

    #[test]
    fn search_matches_directory_path_fragment() {
        let mut builder = IndexBuilder::new();
        builder.push(Path::new("C:\\Users\\me\\Documents\\report.txt"), false);
        let index = builder.finish();
        let hits = index.search("documents", 5);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].0.name, "report.txt");
    }

    #[test]
    fn search_matches_filename_pinyin_initials() {
        let mut builder = IndexBuilder::new();
        builder.push(Path::new("C:\\tmp\\预算报告.xlsx"), false);
        let index = builder.finish();
        assert!(
            index
                .search("ysbg", 5)
                .iter()
                .any(|(f, _)| f.name == "预算报告.xlsx")
        );
        assert!(
            index
                .search("yusuan", 5)
                .iter()
                .any(|(f, _)| f.name == "预算报告.xlsx")
        );
    }

    #[test]
    fn scan_settings_limit_scope_and_excludes() {
        let dir = std::env::temp_dir().join(format!("rt-scan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("a.txt"), "a").unwrap();
        std::fs::write(dir.join("b.tmp"), "b").unwrap();
        std::fs::write(dir.join("sub").join("c.txt"), "c").unwrap();
        std::fs::write(dir.join(".hidden.txt"), "h").unwrap();
        let settings = FileSettings {
            scopes: vec![dir.to_string_lossy().to_string()],
            excludes: vec!["*.tmp".to_string()],
            include_hidden: false,
        };
        let (tx, _rx) = mpsc::sync_channel(16);
        let index = build_index(&tx, &settings).unwrap().0;
        assert!(index.search("c.", 5).iter().any(|(f, _)| f.name == "c.txt"));
        assert!(index.search("b.", 5).is_empty());
        assert!(index.search("hidden", 5).is_empty());
        let mut open = settings.clone();
        open.include_hidden = true;
        let index = build_index(&tx, &open).unwrap().0;
        assert!(
            index
                .search("hidden", 5)
                .iter()
                .any(|(f, _)| f.name == ".hidden.txt")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn refresh_directory_applies_adds_removes_and_subtree_delete() {
        let dir = std::env::temp_dir().join(format!("rt-refresh-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("old.txt"), "old").unwrap();
        std::fs::write(dir.join("sub").join("inner.txt"), "inner").unwrap();
        let settings = FileSettings {
            scopes: vec![dir.to_string_lossy().to_string()],
            ..FileSettings::default()
        };
        let (tx, _rx) = mpsc::sync_channel(16);
        let mut index = build_index(&tx, &settings).unwrap().0;
        assert!(
            index
                .search("old.", 5)
                .iter()
                .any(|(f, _)| f.name == "old.txt")
        );
        assert!(
            index
                .search("inner", 5)
                .iter()
                .any(|(f, _)| f.name == "inner.txt")
        );
        std::fs::remove_file(dir.join("old.txt")).unwrap();
        std::fs::write(dir.join("new.txt"), "new").unwrap();
        std::fs::remove_dir_all(dir.join("sub")).unwrap();
        assert!(index.refresh_directory(&dir, &settings));
        assert!(index.search("old.", 5).is_empty());
        assert!(
            index
                .search("new.", 5)
                .iter()
                .any(|(f, _)| f.name == "new.txt")
        );
        assert!(index.search("inner", 5).is_empty());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn watcher_reports_created_file() {
        let dir = std::env::temp_dir().join(format!("rt-watch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (tx, rx) = mpsc::channel();
        let _guard = spawn_directory_watcher(dir.clone(), tx);
        std::thread::sleep(Duration::from_millis(150));
        let path = dir.join("watched.txt");
        std::fs::write(&path, "watch").unwrap();
        let event = rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert!(event.ends_with("watched.txt"));
        drop(_guard);
        std::thread::sleep(Duration::from_millis(50));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cache_roundtrip() {
        let dir = std::env::temp_dir().join(format!("rtfi-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut builder = IndexBuilder::new();
        builder.push(Path::new("C:\\Users\\me\\Desktop\\报告.docx"), false);
        builder.push(Path::new("C:\\Users\\me\\Desktop\\资料"), true);
        let index = builder.finish();
        let path = dir.join("index.bin");
        index.save(&path).unwrap();
        let loaded = FileIndex::load(&path).unwrap();
        assert_eq!(loaded.len(), 2);
        let hits = loaded.search("报告", 5);
        assert_eq!(
            hits[0].0.path,
            PathBuf::from("C:\\Users\\me\\Desktop\\报告.docx")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn always_excludes_appdata_and_dev_cache_dirs() {
        let dir = std::env::temp_dir().join(format!("rt-always-excl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("docs")).unwrap();
        std::fs::write(dir.join("docs").join("keep_me.txt"), "ok").unwrap();

        let excluded_dirs = [
            "AppData",
            "node_modules",
            ".git",
            "$Recycle.Bin",
            "System Volume Information",
            "__pycache__",
            ".cargo",
            ".rustup",
            ".gradle",
            ".nuget",
        ];
        for (i, folder) in excluded_dirs.iter().enumerate() {
            let sub = dir.join(folder);
            std::fs::create_dir_all(&sub).unwrap();
            std::fs::write(sub.join(format!("secret_{i}.txt")), "skip").unwrap();
        }

        let (tx, _rx) = mpsc::sync_channel(16);
        for include_hidden in [false, true] {
            let settings = FileSettings {
                scopes: vec![dir.to_string_lossy().to_string()],
                excludes: Vec::new(),
                include_hidden,
            };
            let index = build_index(&tx, &settings).unwrap().0;
            assert!(
                index
                    .search("keep_me", 5)
                    .iter()
                    .any(|(f, _)| f.name == "keep_me.txt")
            );
            assert!(
                index.search("secret_", 20).is_empty(),
                "include_hidden={include_hidden} 时不应索引任何始终排除目录中的文件"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn always_excluded_path_catches_nested_and_slash_variants() {
        for blocked in [
            "C:\\Users\\me\\AppData\\Local\\Temp\\a.txt",
            "C:/Users/me/AppData/Roaming/cfg.json",
            "C:\\Users\\me\\AppData",
            "D:\\proj\\node_modules\\pkg\\index.js",
            "D:\\proj\\.git\\HEAD",
            "C:\\$Recycle.Bin\\S-1-5\\deleted.txt",
            "D:\\System Volume Information\\IndexerVolumeGuid",
            "D:\\py\\__pycache__\\mod.pyc",
            "C:\\Users\\me\\.cargo\\registry\\src\\a.rs",
            "C:\\Users\\me\\.rustup\\toolchains\\stable\\bin\\rustc.exe",
            "C:\\Users\\me\\.gradle\\caches\\a.jar",
            "C:\\Users\\me\\.nuget\\packages\\pkg\\a.dll",
        ] {
            assert!(
                is_always_excluded_path(Path::new(blocked)),
                "路径应被始终排除: {blocked}"
            );
        }
        assert!(!is_always_excluded_path(Path::new(
            "D:\\workspase\\rutools\\src\\main.rs"
        )));
    }

    #[test]
    fn refresh_directory_indexes_newly_added_subdir_and_preserves_pinyin() {
        let dir = std::env::temp_dir().join(format!("rt-subtree-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("初始.txt"), "init").unwrap();
        let settings = FileSettings {
            scopes: vec![dir.to_string_lossy().to_string()],
            ..FileSettings::default()
        };
        let (tx, _rx) = mpsc::sync_channel(16);
        let mut index = build_index(&tx, &settings).unwrap().0;
        index.warm_pinyin();
        assert!(
            index
                .search("cs", 5)
                .iter()
                .any(|(f, _)| f.name == "初始.txt")
        );

        std::fs::create_dir_all(dir.join("新目录").join("深层")).unwrap();
        std::fs::write(dir.join("新目录").join("深层").join("财报汇总.xlsx"), "x").unwrap();
        assert!(index.refresh_directory(&dir, &settings));
        assert!(
            index
                .search("cbhz", 5)
                .iter()
                .any(|(f, _)| f.name == "财报汇总.xlsx")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn load_rejects_non_char_boundary_corrupted_cache() {
        let dir = std::env::temp_dir().join(format!("rt-corrupt-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("bad-index.bin");
        // 构造一个包含 3 字节 UTF-8 字符「报」(0xE6 0x8A 0xA5) 的 names 区，并故意从字节偏移 1 切片。
        let bad_entry = pack_entry(1, 2, 0, false);
        save_index_parts(&path, "C:", &[(0, 2)], "报", &[bad_entry], 1).unwrap();
        assert!(FileIndex::load(&path).is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }
}
