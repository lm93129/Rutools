//! 紧凑内存文件索引：字符串池 + 8 字节定长条目、拼音缓存、增量刷新与流式持久化。

use std::cmp::Reverse;
use std::collections::{BinaryHeap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Condvar, Mutex, OnceLock};

use crate::search::{self, Pinyin};
use crate::store::FileSettings;

use super::scan::{
    INDEX_CAP, is_always_excluded_dir, is_excluded_path, is_noise_dir, is_skipped_for_settings,
    now_secs,
};
use super::{BuildStats, FileEntry};

const INDEX_MAGIC: &[u8; 8] = b"RTFI0002";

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
    pub(super) built_at: u64,
    /// 紧凑拼音缓存：仅存含汉字的条目 `(entry_index, Pinyin)`，按 `entry_index` 严格升序。
    pinyin: OnceLock<Vec<(u32, Box<Pinyin>)>>,
}

const PARALLEL_THRESHOLD: usize = 32_768;

/// 预编译查询：无 ASCII 字母时直走标准库 `str::find`（Two-Way + SIMD），
/// 含 ASCII 字母时用首尾字节预过滤 + `(b | 0x20)` 大小写不敏感匹配。
struct PreparedQuery {
    raw: String,
    lower_bytes: Vec<u8>,
    has_ascii_alpha: bool,
    first: u8,
    first_is_alpha: bool,
    last: u8,
    last_is_alpha: bool,
}

impl PreparedQuery {
    fn new(query: &str) -> Self {
        let lower = query.to_lowercase();
        let lower_bytes = lower.into_bytes();
        let has_ascii_alpha = lower_bytes.iter().any(u8::is_ascii_lowercase);
        let first = lower_bytes.first().copied().unwrap_or(0);
        let first_is_alpha = first.is_ascii_lowercase();
        let last = lower_bytes.last().copied().unwrap_or(0);
        let last_is_alpha = last.is_ascii_lowercase();
        Self {
            raw: query.to_string(),
            lower_bytes,
            has_ascii_alpha,
            first,
            first_is_alpha,
            last,
            last_is_alpha,
        }
    }

    #[inline]
    fn find_in(&self, hay: &str) -> Option<usize> {
        let n = self.lower_bytes.as_slice();
        if n.is_empty() || n.len() > hay.len() {
            return None;
        }
        if !self.has_ascii_alpha {
            return hay.find(&self.raw);
        }
        let h = hay.as_bytes();
        let nlen = n.len();
        let max_start = h.len() - nlen;
        let last_off = nlen - 1;
        let mut start = 0usize;
        while start <= max_start {
            let hb = h[start];
            let first_ok = if self.first_is_alpha {
                (hb | 0x20) == self.first
            } else {
                hb == self.first
            };
            if first_ok {
                let h_last = h[start + last_off];
                let last_ok = if self.last_is_alpha {
                    (h_last | 0x20) == self.last
                } else {
                    h_last == self.last
                };
                if last_ok {
                    let mut matched = true;
                    for offset in 1..last_off {
                        let nb = n[offset];
                        let mb = h[start + offset];
                        let ok = if nb.is_ascii_lowercase() {
                            (mb | 0x20) == nb
                        } else {
                            mb == nb
                        };
                        if !ok {
                            matched = false;
                            break;
                        }
                    }
                    if matched {
                        return Some(start);
                    }
                }
            }
            start += 1;
        }
        None
    }
}

struct SearchTask {
    index: Arc<FileIndex>,
    query: Arc<PreparedQuery>,
    start: usize,
    end: usize,
    cap: usize,
    tx: Sender<Vec<(i32, usize)>>,
}

struct SearchPool {
    workers: usize,
    /// 串行化并发并行检索请求，防止多方同时抢占队列。
    run_lock: Mutex<()>,
    queue: Arc<(Mutex<Vec<SearchTask>>, Condvar)>,
}

impl SearchPool {
    fn global() -> &'static Self {
        static POOL: OnceLock<SearchPool> = OnceLock::new();
        POOL.get_or_init(|| {
            let workers = std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(4)
                .clamp(1, 8);
            let queue = Arc::new((Mutex::new(Vec::<SearchTask>::new()), Condvar::new()));
            for id in 0..workers {
                let shared = Arc::clone(&queue);
                let _ = std::thread::Builder::new()
                    .name(format!("rutools-search-{id}"))
                    .spawn(move || {
                        loop {
                            let task = {
                                let (lock, cvar) = &*shared;
                                let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                                while guard.is_empty() {
                                    guard = cvar.wait(guard).unwrap_or_else(|e| e.into_inner());
                                }
                                guard.pop()
                            };
                            if let Some(task) = task {
                                let items = scan_name_range(
                                    &task.index,
                                    &task.query,
                                    task.start,
                                    task.end,
                                    task.cap,
                                );
                                let _ = task.tx.send(items);
                            }
                        }
                    });
            }
            SearchPool {
                workers,
                run_lock: Mutex::new(()),
                queue,
            }
        })
    }

    fn search_names(
        &self,
        index: &Arc<FileIndex>,
        query: &Arc<PreparedQuery>,
        cap: usize,
    ) -> Vec<(i32, usize)> {
        let _guard = self.run_lock.lock().unwrap_or_else(|e| e.into_inner());
        let len = index.entries.len();
        let worker_count = self.workers.min(len.max(1));
        let chunk = len.div_ceil(worker_count);
        let (tx, rx) = mpsc::channel();
        let mut dispatched = 0usize;
        {
            let (lock, cvar) = &*self.queue;
            let mut tasks = lock.lock().unwrap_or_else(|e| e.into_inner());
            for worker in 0..worker_count {
                let start = worker * chunk;
                let end = (start + chunk).min(len);
                if start >= end {
                    continue;
                }
                tasks.push(SearchTask {
                    index: Arc::clone(index),
                    query: Arc::clone(query),
                    start,
                    end,
                    cap,
                    tx: tx.clone(),
                });
                dispatched += 1;
            }
            cvar.notify_all();
        }
        drop(tx);
        let mut merged = Vec::with_capacity(dispatched * cap.min(32));
        for _ in 0..dispatched {
            if let Ok(items) = rx.recv() {
                merged.extend(items);
            }
        }
        merged
    }
}

fn scan_name_range(
    index: &FileIndex,
    pq: &PreparedQuery,
    start: usize,
    end: usize,
    cap: usize,
) -> Vec<(i32, usize)> {
    let mut heap: BinaryHeap<Reverse<(i32, usize)>> = BinaryHeap::with_capacity(cap + 1);
    for idx in start..end {
        let entry = index.entries[idx];
        let name = index.name(entry);
        if let Some(score) = score_name_prepared(pq, name, entry_is_dir(entry)) {
            heap.push(Reverse((score, idx)));
            if heap.len() > cap {
                heap.pop();
            }
        }
    }
    heap.into_iter().map(|Reverse(item)| item).collect()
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

    /// 复用常驻线程池搜索（条目数少于阈值时直接单线程扫描，无线程开销）。
    pub fn search_arc(index: &Arc<FileIndex>, query: &str, limit: usize) -> Vec<(FileEntry, i32)> {
        let query = query.trim();
        if query.chars().count() < 2 || index.entries.is_empty() || limit == 0 {
            return Vec::new();
        }
        let pq = Arc::new(PreparedQuery::new(query));
        let cap = limit.saturating_mul(3).max(16);
        let merged = if index.entries.len() >= PARALLEL_THRESHOLD {
            SearchPool::global().search_names(index, &pq, cap)
        } else {
            scan_name_range(index, &pq, 0, index.entries.len(), cap)
        };
        index.finish_search(query, &pq, merged, limit, cap)
    }

    /// 在内存里扫一遍名字（单线程路径，供无 `Arc` 的单测直接调用）。
    #[cfg(test)]
    pub fn search(&self, query: &str, limit: usize) -> Vec<(FileEntry, i32)> {
        let query = query.trim();
        if query.chars().count() < 2 || self.entries.is_empty() || limit == 0 {
            return Vec::new();
        }
        let pq = PreparedQuery::new(query);
        let cap = limit.saturating_mul(3).max(16);
        let merged = scan_name_range(self, &pq, 0, self.entries.len(), cap);
        self.finish_search(query, &pq, merged, limit, cap)
    }

    fn finish_search(
        &self,
        query: &str,
        pq: &PreparedQuery,
        mut merged: Vec<(i32, usize)>,
        limit: usize,
        cap: usize,
    ) -> Vec<(FileEntry, i32)> {
        merged.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
        let mut seen = HashSet::new();
        let mut name_hit_indices = HashSet::with_capacity(merged.len());
        let mut out = Vec::with_capacity(limit);
        for (score, index) in merged {
            name_hit_indices.insert(index);
            if out.len() >= limit {
                continue;
            }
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
        }
        // 路径补扫：先扫唯一目录（远少于总条目数），无匹配目录直接跳过条目遍历。
        if out.len() < limit {
            let mut matched_dirs: Vec<(u32, i32)> = Vec::new();
            for dir_id in 0..self.dir_meta.len() {
                if let Some(base) = score_path_prepared(pq, self.dir(dir_id as u32)) {
                    matched_dirs.push((dir_id as u32, base));
                }
            }
            if !matched_dirs.is_empty() {
                let mut path_heap: BinaryHeap<Reverse<(i32, usize)>> =
                    BinaryHeap::with_capacity(cap + 1);
                if matched_dirs.len() == 1 {
                    let (target_dir, base) = matched_dirs[0];
                    for (index, &entry) in self.entries.iter().enumerate() {
                        if entry_dir_id(entry) != target_dir || name_hit_indices.contains(&index) {
                            continue;
                        }
                        if pq.find_in(self.name(entry)).is_some() {
                            continue;
                        }
                        let score = if entry_is_dir(entry) { base + 5 } else { base };
                        path_heap.push(Reverse((score, index)));
                        if path_heap.len() > cap {
                            path_heap.pop();
                        }
                    }
                } else {
                    let mut dir_scores = vec![0i32; self.dir_meta.len()];
                    for (dir_id, base) in matched_dirs {
                        dir_scores[dir_id as usize] = base;
                    }
                    for (index, &entry) in self.entries.iter().enumerate() {
                        let base = dir_scores[entry_dir_id(entry) as usize];
                        if base == 0 || name_hit_indices.contains(&index) {
                            continue;
                        }
                        if pq.find_in(self.name(entry)).is_some() {
                            continue;
                        }
                        let score = if entry_is_dir(entry) { base + 5 } else { base };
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
        }
        // 拼音补扫：只遍历紧凑拼音切片（仅含汉字的条目），零堆分配直呼 `score_pinyin`。
        if out.len() < limit
            && query
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b' ')
        {
            let pinyins = self.pinyin.get_or_init(|| build_pinyin_vec(self));
            let query_lower = query.to_ascii_lowercase();
            let mut pinyin_heap: BinaryHeap<Reverse<(i32, usize)>> =
                BinaryHeap::with_capacity(cap + 1);
            for (entry_idx, pin) in pinyins {
                let index = *entry_idx as usize;
                if index >= self.entries.len() || name_hit_indices.contains(&index) {
                    continue;
                }
                if let Some(score) = search::score_pinyin(&query_lower, pin) {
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
    pub(super) fn warm_pinyin(&self) {
        let _ = self.pinyin.get_or_init(|| build_pinyin_vec(self));
    }

    fn retain_entries(&mut self, mut keep: impl FnMut(u64) -> bool) -> bool {
        let before = self.entries.len();
        if let Some(pinyins) = self.pinyin.get_mut() {
            let mut old_pins = std::mem::take(pinyins).into_iter().peekable();
            let mut write = 0usize;
            for read in 0..self.entries.len() {
                let matched_pin = if old_pins
                    .peek()
                    .is_some_and(|(idx, _)| *idx as usize == read)
                {
                    old_pins.next().map(|(_, pin)| pin)
                } else {
                    None
                };
                if keep(self.entries[read]) {
                    if write != read {
                        self.entries[write] = self.entries[read];
                    }
                    if let Some(pin) = matched_pin {
                        pinyins.push((write as u32, pin));
                    }
                    write += 1;
                }
            }
            self.entries.truncate(write);
        } else {
            self.entries.retain(|entry| keep(*entry));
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
        let new_index = self.entries.len();
        self.entries.push(pack_entry(
            name_off as u32,
            name.len() as u16,
            dir_id,
            is_dir,
        ));
        if let Some(pinyins) = self.pinyin.get_mut()
            && let Some(pin) = pinyin_for_name(name)
        {
            pinyins.push((new_index as u32, pin));
        }
        true
    }

    /// 增量刷新一个目录的直接子项；删除旧子项、移除已消失子目录子树并补扫新增子目录子树。
    pub(super) fn refresh_directory(&mut self, dir: &Path, settings: &FileSettings) -> bool {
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

    pub(super) fn remove_prefix(&mut self, path: &Path) -> bool {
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
    pub(super) fn save(&self, path: &Path) -> std::io::Result<()> {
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
    pub(super) fn load(path: &Path) -> Option<Self> {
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

static SAVE_SEQ: AtomicU64 = AtomicU64::new(0);

pub(super) fn save_index_parts(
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

fn build_pinyin_vec(index: &FileIndex) -> Vec<(u32, Box<Pinyin>)> {
    let mut out = Vec::new();
    for (idx, &entry) in index.entries.iter().enumerate() {
        if let Some(pin) = pinyin_for_name(index.name(entry)) {
            out.push((idx as u32, pin));
        }
    }
    out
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

pub(super) struct IndexBuilder {
    dir_names: String,
    dir_meta: Vec<(u32, u16)>,
    dir_ids: HashMap<Box<str>, u32>,
    names: String,
    entries: Vec<u64>,
    pub(super) skipped: usize,
    pub(super) denied: usize,
}

impl IndexBuilder {
    pub(super) fn new() -> Self {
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

    pub(super) fn len(&self) -> usize {
        self.entries.len()
    }

    pub(super) fn stats(&self) -> BuildStats {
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

    pub(super) fn push(&mut self, path: &Path, is_dir: bool) {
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

    pub(super) fn finish(self) -> FileIndex {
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

fn score_name_prepared(pq: &PreparedQuery, name: &str, is_dir: bool) -> Option<i32> {
    if name.len() < pq.lower_bytes.len() {
        return None;
    }
    let pos = pq.find_in(name)?;
    let qlen = pq.lower_bytes.len() as i32;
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

#[cfg(test)]
fn score_name(query: &str, name: &str, is_dir: bool) -> Option<i32> {
    score_name_prepared(&PreparedQuery::new(query), name, is_dir)
}

/// 路径片段匹配：文件名不中时再看所在目录。分值刻意低于文件名命中。
fn score_path_prepared(pq: &PreparedQuery, dir: &str) -> Option<i32> {
    if pq.lower_bytes.is_empty() || dir.is_empty() {
        return None;
    }
    let pos = pq.find_in(dir)?;
    let score = if pos == 0 {
        520 - ((dir.len() as i32 - pq.lower_bytes.len() as i32).clamp(0, 100))
    } else if is_boundary(dir, pos) {
        450 - (pos as i32 / 4)
    } else {
        320 - (pos as i32 / 8)
    };
    Some(score.max(1))
}

fn is_boundary(text: &str, byte_pos: usize) -> bool {
    if byte_pos == 0 {
        return true;
    }
    let prev = text[..byte_pos].chars().next_back().unwrap_or(' ');
    prev.is_whitespace() || matches!(prev, '-' | '_' | '.' | '/' | '\\' | '(' | '[' | '·')
}

/// 不分大小写的字节查找（供单测调用）。
#[cfg(test)]
fn find_ci(hay: &str, needle: &str) -> Option<usize> {
    PreparedQuery::new(needle).find_in(hay)
}

#[cfg(test)]
mod tests {
    use super::super::scan::build_index;
    use super::*;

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
        let mut index = build_index(&settings, |_| {}).unwrap().0;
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
    fn refresh_directory_indexes_newly_added_subdir_and_preserves_pinyin() {
        let dir = std::env::temp_dir().join(format!("rt-subtree-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("初始.txt"), "init").unwrap();
        let settings = FileSettings {
            scopes: vec![dir.to_string_lossy().to_string()],
            ..FileSettings::default()
        };
        let mut index = build_index(&settings, |_| {}).unwrap().0;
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

    #[test]
    fn search_arc_and_compact_pinyin_stay_aligned_after_retain() {
        let mut builder = IndexBuilder::new();
        builder.push(Path::new("C:\\Users\\me\\Documents\\alpha.txt"), false);
        builder.push(Path::new("C:\\Users\\me\\Documents\\预算报告.xlsx"), false);
        builder.push(Path::new("C:\\Users\\me\\Documents\\beta.txt"), false);
        builder.push(Path::new("C:\\Users\\me\\ProjectX\\方案汇总.docx"), false);
        let mut index = builder.finish();
        index.warm_pinyin();
        // 删除第 1 条 ASCII 文件（alpha.txt）与第 2 条中文文件（预算报告.xlsx），保留方案汇总.docx。
        let dropped: HashSet<String> = ["alpha.txt", "预算报告.xlsx"]
            .into_iter()
            .map(String::from)
            .collect();
        let names_copy = index.names.clone();
        assert!(index.retain_entries(|entry| {
            let start = entry_name_off(entry) as usize;
            let end = start + entry_name_len(entry) as usize;
            !dropped.contains(&names_copy[start..end])
        }));
        let arc = Arc::new(index);
        let py_hits = FileIndex::search_arc(&arc, "fahz", 5);
        assert!(py_hits.iter().any(|(f, _)| f.name == "方案汇总.docx"));
        assert!(!py_hits.iter().any(|(f, _)| f.name == "预算报告.xlsx"));
        let path_hits = FileIndex::search_arc(&arc, "projectx", 5);
        assert_eq!(path_hits.len(), 1);
        assert_eq!(path_hits[0].0.name, "方案汇总.docx");
    }
}
