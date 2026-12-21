//! 文件索引：优先用 Everything SDK 查询；未安装时用后台目录索引兜底。
//!
//! 目录索引只存「父目录 id + 文件名 + 是否文件夹」，路径在命中时再拼，100 万条大约几十 MB；
//! 首次扫描在后台跑，结果与索引写盘，之后启动直接读缓存，搜索在内存里并行完成。

mod everything;
mod index;
mod scan;
mod watcher;

use std::collections::{BTreeSet, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use crate::search::{self, Pinyin};
use crate::store::FileSettings;

use everything::{Everything, everything_search, load_everything};
pub use index::FileIndex;
pub use scan::drive_roots;
use scan::{
    CACHE_MAX_AGE_SECS, build_index, index_cache_path, is_skipped_for_settings, now_secs,
    scan_common_dirs, scan_roots,
};
pub(crate) use scan::{glob_match, is_always_excluded_path};
use watcher::{WatcherGuard, spawn_directory_watcher};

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
    pub(super) fn new(path: PathBuf, is_dir: bool) -> Option<Self> {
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

/// 一次建索引的汇总数据。
#[derive(Clone, Copy, Debug, Default)]
pub struct BuildStats {
    pub entries: usize,
    pub skipped: usize,
    pub denied: usize,
}

/// 建索引过程中发给界面的消息。
pub(super) enum IndexEvent {
    Loaded(FileIndex),
    Progress(BuildStats),
    Built(FileIndex, BuildStats),
    Done,
    Failed(String),
}

/// 发送索引事件并在已绑定 waker 时唤醒 UI 事件循环。
fn send_and_wake(tx: &Sender<IndexEvent>, waker: &OnceLock<cpui::Waker>, event: IndexEvent) {
    let _ = tx.send(event);
    if let Some(w) = waker.get() {
        w.wake();
    }
}

/// 零拷贝文件检索快照：仅持有 `Arc` 引用，可廉价送入后台搜索线程。
#[derive(Clone)]
pub struct FinderSnapshot {
    index: Option<Arc<FileIndex>>,
    files: Arc<Vec<FileEntry>>,
    everything: Option<Arc<Mutex<Everything>>>,
}

impl FinderSnapshot {
    /// 搜索文件：Everything 可用且返回足量结果时直接返回，否则合并兜底索引。
    pub fn search(&self, query: &str, limit: usize) -> Vec<(FileEntry, i32)> {
        let mut out: Vec<(FileEntry, i32)> = Vec::new();
        if let Some(entry) = everything_search(&self.everything, query, limit) {
            out.extend(entry);
        }
        if out.len() < limit {
            if let Some(index) = &self.index {
                out.extend(FileIndex::search_arc(index, query, limit));
            } else {
                for file in self.files.iter() {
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

pub struct Finder {
    files: Arc<Vec<FileEntry>>,
    pending: Option<Receiver<Vec<FileEntry>>>,
    index: Option<Arc<FileIndex>>,
    index_events: Option<Receiver<IndexEvent>>,
    watch_events: Option<Receiver<PathBuf>>,
    pending_watch: BTreeSet<PathBuf>,
    last_watch_apply: Instant,
    watchers: Vec<WatcherGuard>,
    save_done: Option<Receiver<bool>>,
    everything: Option<Arc<Mutex<Everything>>>,
    status: String,
    building: bool,
    scan: FileSettings,
    scan_changed: bool,
    dirty: bool,
    last_save: Instant,
    build_stats: Option<BuildStats>,
    build_expected: Option<usize>,
    build_started: Option<Instant>,
    build_elapsed_ms: Option<u64>,
    waker: Arc<OnceLock<cpui::Waker>>,
}

impl Finder {
    /// 带扫描设置构建：启动时传入 state.tsv 中的文件搜索设置。
    pub fn build_with(scan: FileSettings) -> Self {
        let mut finder = Self {
            files: Arc::new(Vec::new()),
            pending: None,
            index: None,
            index_events: None,
            watch_events: None,
            pending_watch: BTreeSet::new(),
            last_watch_apply: Instant::now(),
            watchers: Vec::new(),
            save_done: None,
            everything: load_everything().map(|e| Arc::new(Mutex::new(e))),
            status: String::new(),
            building: false,
            scan,
            scan_changed: false,
            dirty: false,
            last_save: Instant::now(),
            build_stats: None,
            build_expected: None,
            build_started: None,
            build_elapsed_ms: None,
            waker: Arc::new(OnceLock::new()),
        };
        // 有缓存时先不扫常用目录：索引加载通常几十毫秒，兜底列表只是浪费内存。
        if !index_cache_path().exists() {
            finder.spawn_scan();
        }
        finder.spawn_index();
        finder.restart_watchers();
        finder
    }

    /// 绑定 UI waker（仅首次生效），让后台建索引线程在进度更新与完成时主动唤醒事件循环。
    pub fn set_waker(&self, waker: cpui::Waker) {
        if self.waker.get().is_none() {
            let _ = self.waker.set(waker);
        }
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
        self.scan_changed = true;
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
        let (tx, rx) = mpsc::channel();
        self.index_events = Some(rx);
        self.building = true;
        self.build_stats = None;
        self.build_expected = None;
        self.build_started = Some(Instant::now());
        self.build_elapsed_ms = None;
        let path = index_cache_path();
        let scan = self.scan.clone();
        let waker = Arc::clone(&self.waker);
        std::thread::spawn(move || {
            let existing = FileIndex::load(&path);
            let fresh = existing.as_ref().is_some_and(|index| {
                now_secs().saturating_sub(index.built_at) < CACHE_MAX_AGE_SECS
                    || std::env::var_os("RUTOOLS_NO_REBUILD").is_some()
            });
            if let Some(index) = existing {
                index.warm_pinyin();
                send_and_wake(&tx, &waker, IndexEvent::Loaded(index));
                if fresh {
                    send_and_wake(&tx, &waker, IndexEvent::Done);
                    return;
                }
            }
            match build_index(&scan, |stats| {
                send_and_wake(&tx, &waker, IndexEvent::Progress(stats));
            }) {
                Some((index, stats)) => {
                    index.warm_pinyin();
                    let _ = index.save(&path);
                    send_and_wake(&tx, &waker, IndexEvent::Built(index, stats));
                }
                None => {
                    send_and_wake(
                        &tx,
                        &waker,
                        IndexEvent::Failed("无法读取磁盘目录；文件搜索暂用常用目录".to_string()),
                    );
                }
            }
        });
    }

    /// 手动重建索引：保留当前索引继续可搜，新索引建好后热替换并同步重建目录监听器。
    pub fn rebuild(&mut self) {
        self.rebuild_to(index_cache_path());
    }

    fn rebuild_to(&mut self, path: PathBuf) {
        if self.building {
            return;
        }
        self.restart_watchers();
        let (tx, rx) = mpsc::channel();
        self.index_events = Some(rx);
        self.building = true;
        self.build_stats = None;
        self.build_expected = if self.scan_changed {
            None
        } else {
            self.index.as_deref().map(FileIndex::len).filter(|&n| n > 0)
        };
        self.build_started = Some(Instant::now());
        self.build_elapsed_ms = None;
        self.status = "正在建立文件索引".to_string();
        let scan = self.scan.clone();
        let waker = Arc::clone(&self.waker);
        std::thread::spawn(move || {
            match build_index(&scan, |stats| {
                send_and_wake(&tx, &waker, IndexEvent::Progress(stats));
            }) {
                Some((index, stats)) => {
                    index.warm_pinyin();
                    let _ = index.save(&path);
                    send_and_wake(&tx, &waker, IndexEvent::Built(index, stats));
                }
                None => {
                    send_and_wake(
                        &tx,
                        &waker,
                        IndexEvent::Failed("无法读取磁盘目录；文件搜索暂用常用目录".to_string()),
                    );
                }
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
            self.files = Arc::new(files);
            changed = true;
        }
        let mut need_fallback = false;
        if let Some(rx) = &self.index_events {
            loop {
                match rx.try_recv() {
                    Ok(IndexEvent::Loaded(index)) => {
                        self.status = format!("文件索引 {} 项", index.len());
                        if self.building && !self.scan_changed && self.build_expected.is_none() {
                            self.build_expected = Some(index.len()).filter(|&n| n > 0);
                        }
                        self.index = Some(Arc::new(index));
                        self.dirty = false;
                        self.last_save = Instant::now();
                        // 索引就绪后不再需要常用目录兜底列表，释放那几 MB。
                        self.files = Arc::new(Vec::new());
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
                        self.build_expected = None;
                        self.scan_changed = false;
                        if let Some(started) = self.build_started.take() {
                            self.build_elapsed_ms = Some(started.elapsed().as_millis() as u64);
                        }
                        self.index = Some(Arc::new(index));
                        self.dirty = false;
                        self.last_save = Instant::now();
                        self.files = Arc::new(Vec::new());
                        self.building = false;
                        changed = true;
                    }
                    Ok(IndexEvent::Done) => {
                        if let Some(started) = self.build_started.take() {
                            self.build_elapsed_ms = Some(started.elapsed().as_millis() as u64);
                        }
                        self.build_expected = None;
                        self.building = false;
                        changed = true;
                    }
                    Ok(IndexEvent::Failed(message)) => {
                        self.status = message;
                        self.building = false;
                        self.build_expected = None;
                        self.build_started = None;
                        need_fallback = self.files.is_empty();
                        changed = true;
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        self.index_events = None;
                        self.build_expected = None;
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
        // 先将监听事件排入缓冲队列（上限 256）；仅在冷却 1s 且索引独占无后台读取时原地合并。
        if let Some(rx) = &self.watch_events {
            while self.pending_watch.len() < 256 {
                match rx.try_recv() {
                    Ok(path) => {
                        self.pending_watch.insert(path);
                    }
                    Err(mpsc::TryRecvError::Empty) => break,
                    Err(mpsc::TryRecvError::Disconnected) => {
                        self.watch_events = None;
                        break;
                    }
                }
            }
        }
        let can_apply_watch = !self.pending_watch.is_empty()
            && self.last_watch_apply.elapsed() >= Duration::from_secs(1)
            && self
                .index
                .as_ref()
                .is_none_or(|i| Arc::strong_count(i) == 1);
        if can_apply_watch {
            self.last_watch_apply = Instant::now();
            let mut batch = Vec::with_capacity(8);
            while batch.len() < 8
                && let Some(path) = self.pending_watch.pop_first()
            {
                batch.push(path);
            }
            let mut watched_changed = false;
            for path in batch {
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
            let index = Arc::clone(index);
            let path = index_cache_path();
            let (tx, rx) = mpsc::channel();
            std::thread::spawn(move || {
                let ok = index.save(&path).is_ok();
                let _ = tx.send(ok);
            });
            self.save_done = Some(rx);
            self.dirty = false;
            self.last_save = Instant::now();
        }
        changed
    }

    /// 把一次文件系统事件落到内存索引：仅在独占 `Arc` 时原地更新，绝不触发 30MB 深拷贝。
    fn apply_watch_path(&mut self, path: &Path) -> bool {
        let scan = self.scan.clone();
        if is_skipped_for_settings(path, &scan) {
            return false;
        }
        let Some(index) = self.index.as_mut().and_then(Arc::get_mut) else {
            return false;
        };
        let mut changed = false;
        if !path.exists() {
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
            changed |= index.refresh_directory(&dir, &scan);
        }
        changed
    }

    pub fn snapshot(&self) -> FinderSnapshot {
        FinderSnapshot {
            index: self.index.as_ref().map(Arc::clone),
            files: Arc::clone(&self.files),
            everything: self.everything.as_ref().map(Arc::clone),
        }
    }

    pub fn len(&self) -> usize {
        self.index
            .as_deref()
            .map_or(self.files.len(), FileIndex::len)
    }

    pub fn status(&self) -> &str {
        &self.status
    }

    pub fn index_stats(&self) -> Option<(usize, usize, usize, usize)> {
        self.index.as_deref().map(FileIndex::stats)
    }

    pub fn building(&self) -> bool {
        self.building
    }

    pub fn build_stats(&self) -> Option<BuildStats> {
        self.build_stats
    }

    pub fn build_progress(&self) -> Option<f32> {
        if !self.building {
            return None;
        }
        let expected = self.build_expected.filter(|&n| n > 0)?;
        let entries = self.build_stats?.entries;
        if entries == 0 {
            return None;
        }
        Some((entries as f32 / expected as f32).clamp(0.01, 0.99))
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
        self.snapshot().search(query, limit)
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

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    fn test_finder(scan: FileSettings) -> Finder {
        Finder {
            files: Arc::new(Vec::new()),
            pending: None,
            index: None,
            index_events: None,
            watch_events: None,
            pending_watch: BTreeSet::new(),
            last_watch_apply: Instant::now(),
            watchers: Vec::new(),
            save_done: None,
            everything: None,
            status: String::new(),
            building: false,
            scan,
            scan_changed: false,
            dirty: false,
            last_save: Instant::now(),
            build_stats: None,
            build_expected: None,
            build_started: None,
            build_elapsed_ms: None,
            waker: Arc::new(OnceLock::new()),
        }
    }

    #[test]
    fn entry_skips_hidden() {
        assert!(FileEntry::new(PathBuf::from("C:\\tmp\\.git"), true).is_none());
        let entry = FileEntry::new(PathBuf::from("C:\\tmp\\预算.xlsx"), false).unwrap();
        assert_eq!(entry.name, "预算.xlsx");
        assert!(entry.pinyin.is_some());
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
    fn build_progress_reflects_known_and_unknown_totals() {
        let mut finder = test_finder(FileSettings::default());
        assert_eq!(finder.build_progress(), None);

        finder.building = true;
        assert_eq!(finder.build_progress(), None);

        finder.build_stats = Some(BuildStats {
            entries: 50,
            skipped: 0,
            denied: 0,
        });
        assert_eq!(finder.build_progress(), None);

        finder.build_expected = Some(100);
        assert_eq!(finder.build_progress(), Some(0.5));

        finder.build_stats = Some(BuildStats {
            entries: 0,
            skipped: 0,
            denied: 0,
        });
        assert_eq!(finder.build_progress(), None);

        finder.build_stats = Some(BuildStats {
            entries: 1,
            skipped: 0,
            denied: 0,
        });
        finder.build_expected = Some(10_000);
        assert_eq!(finder.build_progress(), Some(0.01));

        finder.build_stats = Some(BuildStats {
            entries: 20_000,
            skipped: 0,
            denied: 0,
        });
        assert_eq!(finder.build_progress(), Some(0.99));
    }

    #[test]
    fn rebuild_wakes_ui_and_updates_stats_without_touching_appdata() {
        let base = std::env::temp_dir().join(format!("rt-rebuild-wake-{}", std::process::id()));
        let scan_dir = base.join("scan");
        let cache_path = base.join("file-index.bin");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&scan_dir).unwrap();
        for i in 0..8 {
            std::fs::write(scan_dir.join(format!("doc_{i}.txt")), "ok").unwrap();
        }

        let woke = Arc::new(AtomicUsize::new(0));
        let woke_counter = Arc::clone(&woke);
        let mut finder = test_finder(FileSettings {
            scopes: vec![scan_dir.to_string_lossy().to_string()],
            excludes: Vec::new(),
            include_hidden: false,
        });
        finder.set_waker(cpui::Waker::new(move || {
            woke_counter.fetch_add(1, Ordering::SeqCst);
        }));

        finder.rebuild_to(cache_path.clone());
        let deadline = Instant::now() + Duration::from_secs(10);
        while finder.building() && Instant::now() < deadline {
            finder.poll();
            if finder.building() {
                std::thread::sleep(Duration::from_millis(10));
            }
        }

        assert!(!finder.building(), "重建应在超时前完成");
        assert!(
            woke.load(Ordering::SeqCst) > 0,
            "后台建索引期间及完成时应调用 waker"
        );
        assert!(
            finder.build_stats().is_some_and(|s| s.entries >= 8),
            "重建完成后 build_stats 应记录条目数"
        );
        assert!(cache_path.exists(), "应写入指定的临时缓存路径");

        // 再次触发重建时应立即清零旧的 build_stats，避免残留上次计数。
        finder.rebuild_to(cache_path);
        assert!(finder.build_stats().is_none());
        let deadline = Instant::now() + Duration::from_secs(10);
        while finder.building() && Instant::now() < deadline {
            finder.poll();
            if finder.building() {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        assert!(!finder.building());
        finder.watchers.clear();
        let _ = std::fs::remove_dir_all(&base);
    }
}
