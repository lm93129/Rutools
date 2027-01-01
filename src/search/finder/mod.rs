//! 文件索引门面：架构与 `rustyfiles` 一致（SoA + 唯一名池 + 免提权 USN Journal + 多卷后台调度）。
//!
//! 索引未就绪时优先使用 Everything 原生 `WM_COPYDATA` IPC 兜底，其次回退常用目录列表；
//! 重建期间保留旧 `Indexer` 继续响应搜索，直到新索引至少有一个卷就绪或全部完成。

mod drives;
mod everything;
mod indexer;
pub(crate) mod matcher;
mod nameindex;
mod scan;
mod usn;
mod watcher;

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, Instant};

use crate::search::{self, Pinyin};
use crate::store::FileSettings;

pub use drives::drive_roots;
use indexer::Indexer;
pub(crate) use matcher::glob_match;
pub(crate) use scan::is_always_excluded_path;
use scan::{ExcludeRules, index_cache_dir, scan_common_dirs};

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

    pub fn extensions(self) -> &'static [&'static str] {
        match self {
            FileKind::Document => &[
                "doc", "docx", "xls", "xlsx", "ppt", "pptx", "pdf", "txt", "md", "rtf", "odt",
                "ods", "csv",
            ],
            FileKind::Image => &[
                "png", "jpg", "jpeg", "bmp", "gif", "svg", "ico", "webp", "psd", "psb", "ai",
                "tif", "tiff", "heic", "heif", "hif", "avif", "tga", "qoi", "pnm", "pbm", "pgm",
                "ppm", "dds", "hdr", "exr",
            ],
            FileKind::Video => &[
                "mp4", "mkv", "avi", "mov", "wmv", "flv", "webm", "m4v", "mpg", "mpeg",
            ],
            FileKind::Audio => &[
                "mp3", "wav", "flac", "aac", "ogg", "m4a", "wma", "opus", "mid", "midi",
            ],
            FileKind::Archive => &[
                "zip", "rar", "7z", "tar", "gz", "bz2", "xz", "iso", "cab", "tgz",
            ],
            FileKind::Code => &[
                "rs", "py", "js", "ts", "jsx", "tsx", "c", "cpp", "h", "hpp", "java", "go", "json",
                "yaml", "yml", "toml", "xml", "html", "css", "scss", "sh", "bat", "ps1", "sql",
                "ini", "cfg", "vue", "svelte", "php", "rb", "swift", "kt",
            ],
            FileKind::Folder => &[],
        }
    }

    /// 按扩展名与是否目录判断分类；无法归类的文件返回 None（全部视图仍会显示）。
    pub fn of(name: &str, is_dir: bool) -> Option<Self> {
        if is_dir {
            return Some(FileKind::Folder);
        }
        let ext = Path::new(name).extension()?.to_str()?.to_ascii_lowercase();
        let ext = ext.as_str();
        FileKind::ALL
            .into_iter()
            .filter(|&k| k != FileKind::Folder)
            .find(|k| k.extensions().contains(&ext))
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
    pub(super) fn new_with_hidden(
        path: PathBuf,
        is_dir: bool,
        include_hidden: bool,
    ) -> Option<Self> {
        let name = path.file_name()?.to_string_lossy().to_string();
        if !include_hidden && name.starts_with('.') {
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

    pub(super) fn new(path: PathBuf, is_dir: bool) -> Option<Self> {
        Self::new_with_hidden(path, is_dir, false)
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

const STATUS_EVERYTHING: &str = "Everything 优先模式（不常驻内置索引）";
const STATUS_EVERYTHING_MISSING: &str = "Everything 未运行（启动后自动恢复，或关闭优先模式）";
const EVERYTHING_POLL_INTERVAL: Duration = Duration::from_secs(5);

/// 检查本机 Everything 是否正在运行（优先 1.5a，兼容 1.4）。
pub fn everything_available() -> bool {
    everything::available()
}

fn scope_paths(raw: &[String]) -> Vec<PathBuf> {
    raw.iter()
        .map(|s| s.trim())
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
        .collect()
}

/// 零拷贝文件检索快照：仅持有 `Arc` 引用，可廉价送入后台搜索线程。
#[derive(Clone)]
pub struct FinderSnapshot {
    indexer: Option<Arc<Indexer>>,
    files: Arc<Vec<FileEntry>>,
    include_hidden: bool,
    prefer_everything: bool,
    rules: Arc<ExcludeRules>,
    scopes: Arc<Vec<PathBuf>>,
}

impl FinderSnapshot {
    #[cfg(test)]
    pub(crate) fn from_entries_for_test(files: Vec<FileEntry>) -> Self {
        Self {
            indexer: None,
            files: Arc::new(files),
            include_hidden: false,
            prefer_everything: false,
            rules: Arc::new(ExcludeRules::default()),
            scopes: Arc::new(Vec::new()),
        }
    }

    /// 优先查 Everything（若开启优先模式且正在运行）或自建多卷索引；否则 Everything IPC 兜底，再回退常用目录列表。
    pub fn search(&self, query: &str, limit: usize) -> Vec<(FileEntry, i32)> {
        if self.prefer_everything
            && let Some(ev_hits) = everything::search_entries(
                query,
                self.include_hidden,
                &self.rules,
                &self.scopes,
                limit,
            )
        {
            return ev_hits;
        }
        if let Some(indexer) = &self.indexer {
            let (hits, ready_roots) = indexer.search_all(query, self.include_hidden, limit);
            if ready_roots > 0 {
                return hits;
            }
        }
        if let Some(ev_hits) =
            everything::search_entries(query, self.include_hidden, &self.rules, &self.scopes, limit)
        {
            return ev_hits;
        }
        let mut out = Vec::new();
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
        let mut seen = HashSet::new();
        out.retain(|(file, _)| seen.insert(file.path.clone()));
        out.sort_by_key(|a| std::cmp::Reverse(a.1));
        out.truncate(limit);
        out
    }

    /// 完整无截断文件检索：优先走 Everything（若开启优先模式且运行中）或自建多卷索引，否则回退 Everything IPC 或常用目录全量扫描。
    pub fn search_complete(
        &self,
        fq: &crate::search::filequery::FileQuery,
        kind: Option<FileKind>,
    ) -> Vec<(FileEntry, i32)> {
        if self.prefer_everything
            && let Some(ev_hits) = everything::search_query(
                fq,
                kind,
                self.include_hidden,
                &self.rules,
                &self.scopes,
                50_000,
            )
        {
            return ev_hits;
        }
        if let Some(indexer) = &self.indexer {
            let (hits, ready_roots) = indexer.search_complete_all(fq, kind, self.include_hidden);
            if ready_roots > 0 {
                return hits;
            }
        }
        if let Some(ev_hits) = everything::search_query(
            fq,
            kind,
            self.include_hidden,
            &self.rules,
            &self.scopes,
            50_000,
        ) {
            return ev_hits;
        }
        let query = fq.candidate_text().unwrap_or_default();
        let mut out = Vec::new();
        for file in self.files.iter() {
            if kind.is_some() && FileKind::of(&file.name, file.is_dir) != kind {
                continue;
            }
            let path_text = file.path.to_string_lossy();
            if !fq.matches_pre(&file.name, &path_text, file.is_dir) {
                continue;
            }
            let score = if query.is_empty() {
                0
            } else {
                let parent = file.parent();
                let fields = [
                    (file.name.as_str(), file.pinyin.as_ref(), 100),
                    (parent.as_str(), None, 45),
                ];
                search::best_score(&query, &fields).unwrap_or(0)
            };
            out.push((file.clone(), score));
        }
        let mut seen = HashSet::new();
        out.retain(|(file, _)| seen.insert(file.path.clone()));
        out
    }

    /// 无关键词的语法过滤（如仅 `size:>10M`）候选采样。
    #[allow(dead_code)]
    pub fn browse(&self, limit: usize) -> Vec<(FileEntry, i32)> {
        if self.prefer_everything
            && let Some(ev_hits) =
                everything::browse_entries(self.include_hidden, &self.rules, &self.scopes, limit)
        {
            return ev_hits;
        }
        if let Some(indexer) = &self.indexer {
            let hits = indexer.browse_all(self.include_hidden, limit);
            if !hits.is_empty() {
                return hits;
            }
        }
        if let Some(ev_hits) =
            everything::browse_entries(self.include_hidden, &self.rules, &self.scopes, limit)
        {
            return ev_hits;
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
    indexer: Option<Arc<Indexer>>,
    /// 重建期间保留旧索引继续响应查询，待新索引至少一个卷就绪或全部结束时释放。
    fallback_indexer: Option<Arc<Indexer>>,
    cache_dir: PathBuf,
    last_seq: u64,
    status: String,
    building: bool,
    scan: FileSettings,
    scan_changed: bool,
    rules: Arc<ExcludeRules>,
    scopes: Arc<Vec<PathBuf>>,
    using_everything: bool,
    last_everything_check: Instant,
    build_stats: Option<BuildStats>,
    build_expected: Option<usize>,
    build_elapsed_ms: Option<u64>,
    updated_at: Option<u64>,
    live_entries: usize,
    dirs: usize,
    names_pool_bytes: usize,
    waker: Arc<OnceLock<cpui::Waker>>,
}

impl Finder {
    /// 正常启动：读取缓存即刻可搜，USN 追赶离线变更，无缓存或机械盘走空闲调度。
    pub fn build_with(scan: FileSettings) -> Self {
        Self::build_internal(scan, index_cache_dir(), false)
    }

    /// `--scan` 诊断模式专用：跳过空闲等待立即完成扫描并落盘。
    pub fn build_for_scan(scan: FileSettings) -> Self {
        Self::build_internal(scan, index_cache_dir(), true)
    }

    fn build_internal(scan: FileSettings, cache_dir: PathBuf, force_immediate: bool) -> Self {
        let rules = Arc::new(ExcludeRules::from_patterns(&scan.excludes));
        let scopes = Arc::new(scope_paths(&scan.scopes));
        let mut finder = Self {
            files: Arc::new(Vec::new()),
            pending: None,
            indexer: None,
            fallback_indexer: None,
            cache_dir: cache_dir.clone(),
            last_seq: 0,
            status: String::new(),
            building: false,
            scan,
            scan_changed: false,
            rules,
            scopes,
            using_everything: false,
            last_everything_check: Instant::now(),
            build_stats: None,
            build_expected: None,
            build_elapsed_ms: None,
            updated_at: None,
            live_entries: 0,
            dirs: 0,
            names_pool_bytes: 0,
            waker: Arc::new(OnceLock::new()),
        };
        if !force_immediate && finder.scan.prefer_everything && everything::available() {
            finder.using_everything = true;
            finder.status = STATUS_EVERYTHING.to_string();
            return finder;
        }
        if !has_cached_rfidx(&cache_dir) {
            finder.spawn_scan();
        }
        finder.start_indexer(cache_dir, force_immediate);
        finder
    }

    /// 释放内置索引并在后台线程收尾（避免阻塞 UI 主线程），切换到纯 Everything 优先模式。
    fn enter_everything_mode(&mut self) {
        if let Some(old) = self.fallback_indexer.take() {
            std::thread::spawn(move || old.stop());
        }
        if let Some(old) = self.indexer.take() {
            std::thread::spawn(move || old.stop());
        }
        self.pending = None;
        self.files = Arc::new(Vec::new());
        self.building = false;
        self.build_stats = None;
        self.build_expected = None;
        self.build_elapsed_ms = None;
        self.live_entries = 0;
        self.dirs = 0;
        self.names_pool_bytes = 0;
        self.using_everything = true;
        self.status = STATUS_EVERYTHING.to_string();
    }

    /// 是否当前正处于纯 Everything 优先模式（未加载本地常驻索引）。
    pub fn using_everything(&self) -> bool {
        self.using_everything
    }

    /// 绑定 UI waker（仅首次生效），让后台索引线程主动唤醒事件循环。
    pub fn set_waker(&self, waker: cpui::Waker) {
        if self.waker.get().is_none() {
            let _ = self.waker.set(waker);
        }
    }

    /// 更新扫描设置：`include_hidden` 与 `prefer_everything` 即时生效；范围/排除/HDD 变更在内置索引模式下需重建后生效。
    pub fn set_scan_settings(&mut self, settings: FileSettings) -> bool {
        if self.scan == settings {
            return false;
        }
        let prev_prefer_ev = self.scan.prefer_everything;
        let structural_change = self.scan.scopes != settings.scopes
            || self.scan.excludes != settings.excludes
            || self.scan.index_hard_drives != settings.index_hard_drives;
        self.rules = Arc::new(ExcludeRules::from_patterns(&settings.excludes));
        self.scopes = Arc::new(scope_paths(&settings.scopes));
        self.scan = settings;
        if self.scan.prefer_everything != prev_prefer_ev {
            self.last_everything_check = Instant::now();
            if self.scan.prefer_everything {
                if everything::available() {
                    self.enter_everything_mode();
                }
            } else {
                self.using_everything = false;
                if self.indexer.is_none() {
                    if !has_cached_rfidx(&self.cache_dir) {
                        self.spawn_scan();
                    }
                    self.start_indexer(self.cache_dir.clone(), false);
                }
            }
            return true;
        }
        if structural_change && !self.using_everything {
            self.scan_changed = true;
        }
        true
    }

    fn spawn_scan(&mut self) {
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(scan_common_dirs());
        });
    }

    fn start_indexer(&mut self, cache_dir: PathBuf, force_immediate: bool) {
        let roots = drives::roots_for_settings(&self.scan);
        if roots.is_empty() {
            self.status = "未发现可索引目录；文件搜索暂用常用目录".to_string();
            self.building = false;
            return;
        }
        let rules = Arc::new(ExcludeRules::from_patterns(&self.scan.excludes));
        self.cache_dir = cache_dir.clone();
        self.building = true;
        self.build_stats = None;
        self.build_elapsed_ms = None;
        self.status = "正在建立文件索引".to_string();
        let indexer = Indexer::start(
            roots,
            cache_dir,
            rules,
            Arc::clone(&self.waker),
            force_immediate,
        );
        self.last_seq = indexer.change_seq();
        self.indexer = Some(indexer);
    }

    /// 手动重建索引：保留旧索引继续可搜，新索引就绪后平滑切换。
    pub fn rebuild(&mut self) {
        self.rebuild_to(self.cache_dir.clone());
    }

    fn rebuild_to(&mut self, cache_dir: PathBuf) {
        if self.building {
            return;
        }
        if self.using_everything && everything::available() {
            return;
        }
        self.using_everything = false;
        let prev_expected = if self.scan_changed {
            None
        } else {
            Some(self.live_entries).filter(|&n| n > 0)
        };
        if let Some(old) = self.indexer.take() {
            if let Some(earlier) = self.fallback_indexer.take() {
                earlier.stop();
            }
            if old.has_ready() {
                self.fallback_indexer = Some(old);
            } else {
                old.stop();
            }
        }
        self.build_expected = prev_expected;
        self.scan_changed = false;
        self.start_indexer(cache_dir, true);
    }

    /// 每次事件循环调用；后台索引状态或兜底列表变化时返回 `true`。
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        if self.scan.prefer_everything
            && self.last_everything_check.elapsed() >= EVERYTHING_POLL_INTERVAL
        {
            self.last_everything_check = Instant::now();
            let avail = everything::available();
            if !self.using_everything && avail {
                self.enter_everything_mode();
                return true;
            }
            if self.using_everything {
                let next_status = if avail {
                    STATUS_EVERYTHING
                } else {
                    STATUS_EVERYTHING_MISSING
                };
                if self.status != next_status {
                    self.status = next_status.to_string();
                    changed = true;
                }
            }
        }
        if let Some(rx) = &self.pending
            && let Ok(files) = rx.try_recv()
        {
            self.pending = None;
            if self.live_entries == 0 {
                self.files = Arc::new(files);
                changed = true;
            }
        }
        let Some(indexer) = self.indexer.as_ref().map(Arc::clone) else {
            return changed;
        };
        let seq = indexer.change_seq();
        if seq == self.last_seq && !self.building {
            return changed;
        }
        if seq != self.last_seq || self.building {
            let summary = indexer.summary();
            let prev_building = self.building;
            let prev_entries = self.live_entries;
            let prev_status = self.status.clone();
            self.last_seq = seq;
            self.building = summary.building;
            self.live_entries = summary.live_entries;
            self.dirs = summary.dirs;
            self.names_pool_bytes = summary.names_pool_bytes;
            self.updated_at = summary.updated_at;
            self.build_stats = Some(summary.build_stats);
            if summary.elapsed_ms.is_some() {
                self.build_elapsed_ms = summary.elapsed_ms;
            }
            if summary.ready_roots > 0 {
                // 新索引已就绪，释放常用目录兜底。
                if !self.files.is_empty() {
                    self.files = Arc::new(Vec::new());
                }
            }
            if !summary.building
                && let Some(old) = self.fallback_indexer.take()
            {
                std::thread::spawn(move || old.stop());
            }
            if summary.failed_all {
                self.status = "无法读取磁盘目录；文件搜索暂用常用目录".to_string();
                if self.files.is_empty() && self.pending.is_none() {
                    self.spawn_scan();
                }
            } else if summary.building {
                let count = summary.build_stats.entries;
                self.status = if count > 0 {
                    format!("正在建立文件索引 {count} 项")
                } else {
                    "正在建立文件索引".to_string()
                };
            } else if summary.incrementally_updated {
                self.status = format!("文件索引 {} 项 · 已增量更新", summary.live_entries);
            } else {
                self.status = format!("文件索引 {} 项", summary.live_entries);
            }
            if !summary.building {
                self.build_expected = None;
            }
            if prev_building != self.building
                || prev_entries != self.live_entries
                || prev_status != self.status
            {
                changed = true;
            }
        }
        changed
    }

    pub fn snapshot(&self) -> FinderSnapshot {
        let active_indexer = match (&self.indexer, &self.fallback_indexer) {
            (Some(new), _) if !self.building && new.has_ready() => Some(Arc::clone(new)),
            (_, Some(old)) if old.has_ready() => Some(Arc::clone(old)),
            (Some(new), _) => Some(Arc::clone(new)),
            (None, Some(old)) => Some(Arc::clone(old)),
            (None, None) => None,
        };
        FinderSnapshot {
            indexer: active_indexer,
            files: Arc::clone(&self.files),
            include_hidden: self.scan.include_hidden,
            prefer_everything: self.scan.prefer_everything,
            rules: Arc::clone(&self.rules),
            scopes: Arc::clone(&self.scopes),
        }
    }

    pub fn len(&self) -> usize {
        if self.live_entries > 0 {
            self.live_entries
        } else if let Some(old) = &self.fallback_indexer {
            old.summary().live_entries
        } else {
            self.files.len()
        }
    }

    pub fn status(&self) -> &str {
        &self.status
    }

    /// 返回 `(条目数, 目录数, 唯一名池字节数, 单条定长字节数=9)`。
    pub fn index_stats(&self) -> Option<(usize, usize, usize, usize)> {
        if self.live_entries > 0 || self.indexer.as_ref().is_some_and(|ix| ix.has_ready()) {
            Some((self.live_entries, self.dirs, self.names_pool_bytes, 9))
        } else {
            None
        }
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
        self.updated_at
    }

    pub fn cache_size_bytes(&self) -> u64 {
        self.indexer.as_deref().map_or(0, Indexer::cache_size_bytes)
    }

    /// 建索引时给界面的一句话；建完返回 None。
    pub fn note(&self) -> Option<String> {
        if self.using_everything {
            return (!everything::available()).then(|| "Everything 未运行".to_string());
        }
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

    pub fn search(&self, query: &str, limit: usize) -> Vec<(FileEntry, i32)> {
        self.snapshot().search(query, limit)
    }
}

impl Drop for Finder {
    fn drop(&mut self) {
        if let Some(old) = self.fallback_indexer.take() {
            old.stop();
        }
        if let Some(ix) = self.indexer.take() {
            ix.stop();
        }
    }
}

fn has_cached_rfidx(dir: &Path) -> bool {
    std::fs::read_dir(dir).is_ok_and(|rd| {
        rd.flatten().any(|entry| {
            entry
                .path()
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("rfidx"))
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    fn test_finder(scan: FileSettings, cache_dir: PathBuf) -> Finder {
        let rules = Arc::new(ExcludeRules::from_patterns(&scan.excludes));
        let scopes = Arc::new(scope_paths(&scan.scopes));
        Finder {
            files: Arc::new(Vec::new()),
            pending: None,
            indexer: None,
            fallback_indexer: None,
            cache_dir,
            last_seq: 0,
            status: String::new(),
            building: false,
            scan,
            scan_changed: false,
            rules,
            scopes,
            using_everything: false,
            last_everything_check: Instant::now(),
            build_stats: None,
            build_expected: None,
            build_elapsed_ms: None,
            updated_at: None,
            live_entries: 0,
            dirs: 0,
            names_pool_bytes: 0,
            waker: Arc::new(OnceLock::new()),
        }
    }

    #[test]
    fn entry_skips_hidden() {
        assert!(FileEntry::new(PathBuf::from(r"C:\tmp\.git"), true).is_none());
        let entry = FileEntry::new(PathBuf::from(r"C:\tmp\预算.xlsx"), false).unwrap();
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
        let mut finder = test_finder(FileSettings::default(), PathBuf::from("."));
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
        let cache_dir = base.join("index");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(&scan_dir).unwrap();
        for i in 0..8 {
            std::fs::write(scan_dir.join(format!("doc_{i}.txt")), "ok").unwrap();
        }

        let woke = Arc::new(AtomicUsize::new(0));
        let woke_counter = Arc::clone(&woke);
        let mut finder = test_finder(
            FileSettings {
                scopes: vec![scan_dir.to_string_lossy().to_string()],
                excludes: Vec::new(),
                include_hidden: false,
                index_hard_drives: false,
                prefer_everything: false,
            },
            cache_dir.clone(),
        );
        finder.set_waker(cpui::Waker::new(move || {
            woke_counter.fetch_add(1, Ordering::SeqCst);
        }));

        finder.rebuild_to(cache_dir.clone());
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
        assert!(has_cached_rfidx(&cache_dir), "应在缓存目录生成 .rfidx 文件");
        assert_eq!(finder.index_stats().map(|s| s.3), Some(9));

        finder.rebuild_to(cache_dir);
        assert!(finder.build_stats().is_none());
        let deadline = Instant::now() + Duration::from_secs(10);
        while finder.building() && Instant::now() < deadline {
            finder.poll();
            if finder.building() {
                std::thread::sleep(Duration::from_millis(10));
            }
        }
        assert!(!finder.building());
        drop(finder);
        let _ = std::fs::remove_dir_all(&base);
    }
}
