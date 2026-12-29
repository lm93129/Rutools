//! 把内置命令、应用、窗口、剪贴板、文件与计算合成统一结果，并负责执行。

use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex, OnceLock};
use std::time::Instant;

use super::apps::{App, AppIndex, Target as AppTarget};
use super::bookmarks::BookmarkIndex;
use super::clipboard::{Clipboard, Payload};
use super::filequery::FileQuery;
use super::finder::{FileKind, FileSort, FileStat, Finder, FinderSnapshot, stat_file};
use super::syssettings::SettingsIndex;
use super::tools::TOOLS;
use super::winsearch::ContentSearch;
use crate::platform;
use crate::plugins::PLUGINS;
use crate::search::{self, Mode, Parsed, Pinyin};
use crate::store::Store;

/// 悬浮条与工作台文件结果的初始页大小（滚轮触底后自动递增加载全部匹配项）。
pub const FILE_PAGE_INITIAL: usize = 60;
/// Search Files 大视图的初始页大小。
pub const FILE_VIEW_PAGE_INITIAL: usize = 80;

/// 搜索来源开关：工作台不显示系统设置与系统工具；悬浮条默认不显示系统工具，仅 `>` 前缀按需搜索。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SearchOptions {
    pub include_settings: bool,
    pub include_tools: bool,
    pub tools_in_all: bool,
    /// 文件模式下的类型筛选；None 表示全部。
    pub file_kind: Option<FileKind>,
    /// 文件模式下的排序方式。
    pub file_sort: FileSort,
    /// 当前页要求返回的文件条数；触底滚动时动态递增。
    pub file_limit: usize,
}

impl SearchOptions {
    pub const WORKBENCH: Self = Self {
        include_settings: false,
        include_tools: false,
        tools_in_all: false,
        file_kind: None,
        file_sort: FileSort::Relevance,
        file_limit: FILE_PAGE_INITIAL,
    };

    pub const PALETTE: Self = Self {
        include_settings: true,
        include_tools: true,
        tools_in_all: false,
        file_kind: None,
        file_sort: FileSort::Relevance,
        file_limit: FILE_PAGE_INITIAL,
    };

    /// 带上文件类型筛选与排序；只由文件模式使用。
    pub fn with_files(mut self, kind: Option<FileKind>, sort: FileSort) -> Self {
        self.file_kind = kind;
        self.file_sort = sort;
        self
    }

    pub fn with_file_limit(mut self, limit: usize) -> Self {
        self.file_limit = limit.max(1);
        self
    }

    fn want_tools(self, mode: Mode) -> bool {
        self.include_tools && (mode == Mode::Commands || (mode == Mode::All && self.tools_in_all))
    }

    fn want_settings(self, mode: Mode) -> bool {
        self.include_settings && mode == Mode::All
    }
}

/// 结果分组；展示顺序由 [`Group::rank`] 决定。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Group {
    App,
    Setting,
    Command,
    Bookmark,
    Window,
    Clip,
    File,
    Calc,
}

impl Group {
    const COUNT: usize = 8;

    pub fn label(self) -> &'static str {
        match self {
            Group::App => "应用",
            Group::Setting => "设置",
            Group::Command => "命令",
            Group::Bookmark => "书签",
            Group::Window => "窗口",
            Group::Clip => "剪贴板",
            Group::File => "文件",
            Group::Calc => "计算",
        }
    }

    fn rank(self) -> u8 {
        match self {
            Group::Calc => 0,
            Group::File => 1,
            Group::Bookmark => 2,
            Group::App => 3,
            Group::Setting => 4,
            Group::Window => 5,
            Group::Clip => 6,
            Group::Command => 7,
        }
    }

    /// 「全部」模式里每一组最多显示几条。
    fn limit(self) -> usize {
        match self {
            Group::App => 8,
            Group::Setting => 4,
            Group::Command => 5,
            Group::Bookmark => 4,
            Group::Window => 4,
            Group::Clip => 3,
            Group::File => 4,
            Group::Calc => 3,
        }
    }
}

/// 一条结果指向的对象。
#[derive(Clone, Debug)]
pub enum Target {
    App(String),
    Tool(usize),
    Plugin(usize),
    Setting {
        uri: &'static str,
        title: String,
    },
    Bookmark {
        url: String,
        title: String,
    },
    Window {
        hwnd: isize,
        pid: u32,
        title: String,
    },
    Clip(u64),
    File {
        path: PathBuf,
        is_dir: bool,
    },
    /// 「本地搜索」命令：进入文件搜索模式。
    FileSearch {
        query: String,
    },
    /// 打开 Search Files 大视图。
    FileSearchView {
        query: String,
    },
    Calc {
        value: String,
    },
    /// 打开「计算稿纸」并把纯数字放入新行。
    CalcPaper {
        seed: String,
    },
    /// 打开内置翻译页并预填文本后自动翻译。
    Translate {
        text: String,
    },
}

/// 可展示、可执行的一条结果。
#[derive(Clone, Debug)]
pub struct Hit {
    /// 稳定的使用统计 id：`app:<名字>`、`tool:<id>`、`clip:<hash>` ……
    pub id: String,
    pub group: Group,
    /// 结果字形标识（保留供测试与纯文本回退使用）。
    #[cfg_attr(not(test), allow(dead_code))]
    pub glyph: String,
    /// 应用图标；没有图标时界面退回字形。
    pub icon: Option<cpui::Bitmap>,
    pub title: String,
    pub subtitle: String,
    /// 文件结果的类型标签（文档 / 图片 …）；None 时回退显示分组名。
    pub tag: Option<String>,
    pub target: Target,
}

/// 次要动作。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ActionKind {
    Open,
    RunAsAdmin,
    Reveal,
    CopyPath,
    Copy,
    KillProcess,
    Preview,
    CopyName,
    CopyFile,
    HashFile,
    Recycle,
    OpenTerminal,
    SearchInDir,
    AddToQuickLaunch,
    ToggleFavorite,
    OpenInCalcPaper,
}

/// 动作面板或右键菜单里的一项。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Action {
    pub label: &'static str,
    pub kind: ActionKind,
    pub separator_before: bool,
    pub danger: bool,
}

impl Action {
    const fn new(label: &'static str, kind: ActionKind) -> Self {
        Self {
            label,
            kind,
            separator_before: false,
            danger: false,
        }
    }

    const fn separated(mut self) -> Self {
        self.separator_before = true;
        self
    }

    const fn danger(mut self) -> Self {
        self.danger = true;
        self
    }
}

/// 生成动作列表所需的轻量运行时上下文。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ActionContext {
    pub app_has_path: bool,
    pub app_has_aumid: bool,
    pub clip_has_file: bool,
    pub is_favorite: bool,
}

/// 按结果类型与运行时上下文构造可执行动作（第一项是主动作）。
pub fn actions_with(hit: &Hit, ctx: ActionContext) -> Vec<Action> {
    let mut out = vec![Action::new("打开", ActionKind::Open)];
    match &hit.target {
        Target::App(_) => {
            out.push(Action::new("以管理员身份运行", ActionKind::RunAsAdmin));
            if ctx.app_has_path {
                out.push(Action::new("定位到所在位置", ActionKind::Reveal));
            }
            out.push(Action::new("复制应用名", ActionKind::Copy).separated());
            if ctx.app_has_path {
                out.push(Action::new("复制路径", ActionKind::CopyPath));
            }
            if ctx.app_has_path || ctx.app_has_aumid {
                out.push(Action::new("添加到快捷启动", ActionKind::AddToQuickLaunch));
            }
        }
        Target::File { is_dir: false, .. } => {
            out.push(Action::new("定位到所在位置", ActionKind::Reveal));
            out.push(Action::new("复制文件", ActionKind::CopyFile));
            out.push(Action::new("复制路径", ActionKind::CopyPath));
            out.push(Action::new("复制文件名", ActionKind::CopyName));
            out.push(Action::new("预览", ActionKind::Preview).separated());
            out.push(Action::new("计算 SHA-256", ActionKind::HashFile));
            out.push(Action::new("添加到快捷启动", ActionKind::AddToQuickLaunch));
            out.push(
                Action::new("移到回收站", ActionKind::Recycle)
                    .separated()
                    .danger(),
            );
        }
        Target::File { is_dir: true, .. } => {
            out[0].label = "打开文件夹";
            out.push(Action::new("定位到所在位置", ActionKind::Reveal));
            out.push(Action::new("复制文件夹", ActionKind::CopyFile));
            out.push(Action::new("复制路径", ActionKind::CopyPath));
            out.push(Action::new("复制文件夹名", ActionKind::CopyName));
            out.push(Action::new("在终端中打开", ActionKind::OpenTerminal).separated());
            out.push(Action::new("在此目录内搜索", ActionKind::SearchInDir));
            out.push(Action::new("添加到快捷启动", ActionKind::AddToQuickLaunch));
        }
        Target::FileSearch { .. } => {
            out[0].label = "进入本地搜索";
        }
        Target::FileSearchView { .. } => {
            out[0].label = "打开 Search Files";
        }
        Target::Setting { .. } => {
            out[0].label = "打开设置";
            out.push(Action::new("复制设置链接", ActionKind::Copy).separated());
            out.push(Action::new("复制名称", ActionKind::CopyName));
        }
        Target::Bookmark { .. } => {
            out[0].label = "打开书签";
            out.push(Action::new("复制链接", ActionKind::Copy).separated());
            out.push(Action::new("复制标题", ActionKind::CopyName));
        }
        Target::Window { .. } => {
            out[0].label = "切换到此窗口";
            out.push(Action::new("复制标题", ActionKind::Copy));
            out.push(
                Action::new("结束进程", ActionKind::KillProcess)
                    .separated()
                    .danger(),
            );
        }
        Target::Clip(_) => {
            out[0].label = "复制到剪贴板";
            if ctx.clip_has_file {
                out.push(Action::new("定位到所在位置", ActionKind::Reveal).separated());
                out.push(Action::new("复制路径", ActionKind::CopyPath));
            }
        }
        Target::Calc { .. } => {
            out[0].label = "复制结果";
            out.push(Action::new("在计算稿纸中打开", ActionKind::OpenInCalcPaper));
        }
        Target::CalcPaper { .. } => {
            out[0].label = "在计算稿纸中打开";
            out.push(Action::new("复制数字", ActionKind::Copy));
        }
        Target::Translate { .. } => {
            out[0].label = "翻译";
            out.push(Action::new("复制原文", ActionKind::Copy));
        }
        Target::Plugin(_) => {
            out[0].label = "打开插件";
            let fav_label = if ctx.is_favorite {
                "取消收藏"
            } else {
                "收藏"
            };
            out.push(Action::new(fav_label, ActionKind::ToggleFavorite));
            out.push(Action::new("添加到快捷启动", ActionKind::AddToQuickLaunch));
            out.push(Action::new("复制名称", ActionKind::Copy).separated());
        }
        Target::Tool(_) => {
            out.push(Action::new("复制命令", ActionKind::Copy));
        }
    }
    out
}

/// 某个结果可执行的动作（无运行时上下文，第一项是主动作）。
#[cfg_attr(not(test), allow(dead_code))]
pub fn actions(hit: &Hit) -> Vec<Action> {
    actions_with(hit, ActionContext::default())
}

/// 从应用列表里提取某个商店 / UWP 应用的 AUMID。
fn shell_app_id(apps: &[App], name: &str) -> Option<String> {
    apps.iter()
        .find(|a| a.name == name)
        .and_then(|a| match &a.target {
            AppTarget::ShellParse(id)
                if !(id.contains(":\\") && id.to_ascii_lowercase().ends_with(".exe")) =>
            {
                Some(id.clone())
            }
            _ => None,
        })
}

/// 瞬时内存检索结果（不含文件索引与磁盘 metadata），可在 UI 线程亚毫秒完成。
pub struct InstantSearch {
    pub parsed: Parsed,
    calc_hits: Vec<Hit>,
    scored_non_file: Vec<(i32, Hit)>,
    translate_hit: Option<Hit>,
    pub wants_files: bool,
    pub recent_files_mode: bool,
    pub file_kind: Option<FileKind>,
    pub file_sort: FileSort,
    pub file_limit: usize,
}

/// 异步文件检索的会话基键（查询、筛选、排序、索引版本不变时翻页可复用全量候选会话）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileSearchBaseKey {
    pub query: String,
    pub recent_mode: bool,
    pub file_kind: Option<FileKind>,
    pub file_sort: FileSort,
    pub index_version: u64,
}

/// 异步文件检索请求键。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct FileSearchKey {
    pub base: FileSearchBaseKey,
    pub file_limit: usize,
}

/// 文件分页结果元信息。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FileSearchMeta {
    pub loaded: usize,
    pub total: Option<usize>,
    pub has_more: bool,
}

/// 异步文件检索的查询状态。
pub enum FileSearchPoll<'a> {
    Ready {
        hits: &'a [(i32, Hit)],
        meta: FileSearchMeta,
        elapsed_ms: f32,
        loading_more: bool,
    },
    Pending,
}

struct FileSearchJob {
    generation: u64,
    key: FileSearchKey,
    snapshot: FinderSnapshot,
    usage: HashMap<String, (u32, u64)>,
    recent_files: Vec<String>,
    now: u64,
    session_reset: bool,
}

struct FileSearchResult {
    generation: u64,
    key: FileSearchKey,
    hits: Vec<(i32, Hit)>,
    meta: FileSearchMeta,
    elapsed_ms: f32,
}

struct SharedFileSearch {
    pending: Option<FileSearchJob>,
    latest: Option<FileSearchResult>,
    closed: bool,
}

/// 后台工作线程持有的全量候选会话：翻页时仅对新增区间补读 `stat_file`，不重扫索引。
struct ActiveSession {
    base: FileSearchBaseKey,
    fq: FileQuery,
    cards: Vec<FileCard>,
    cursor: usize,
    hits: Vec<(i32, Hit)>,
    total_known: bool,
    needs_meta_filter: bool,
    meta_enriched: bool,
}

impl ActiveSession {
    fn build(job: &FileSearchJob, latest_gen: &AtomicU64) -> Option<Self> {
        let fq = FileQuery::parse(&job.key.base.query, job.now);
        if job.key.base.recent_mode {
            let mut cards = build_recent_file_cards(
                &job.recent_files,
                &job.usage,
                job.now,
                job.key.base.file_kind,
                job.key.base.file_sort,
            );
            sort_file_cards(&mut cards, job.key.base.file_sort);
            return Some(Self {
                base: job.key.base.clone(),
                fq,
                cards,
                cursor: 0,
                hits: Vec::new(),
                total_known: true,
                needs_meta_filter: false,
                meta_enriched: true,
            });
        }
        if fq.keywords.is_empty() && !fq.has_filters() && job.key.base.file_kind.is_none() {
            return Some(Self {
                base: job.key.base.clone(),
                fq,
                cards: Vec::new(),
                cursor: 0,
                hits: Vec::new(),
                total_known: true,
                needs_meta_filter: false,
                meta_enriched: true,
            });
        }
        let candidates = job.snapshot.search_complete(&fq, job.key.base.file_kind);
        if latest_gen.load(Ordering::Relaxed) != job.generation {
            return None;
        }
        let mut cards: Vec<FileCard> = candidates
            .into_iter()
            .filter_map(|(file, base)| {
                file_card(file, base, &job.usage, job.now, job.key.base.file_kind, &fq)
            })
            .collect();
        let needs_meta_filter = fq.needs_metadata();
        let needs_full_stat = matches!(job.key.base.file_sort, FileSort::Size | FileSort::Modified);
        if needs_full_stat {
            sort_file_cards(&mut cards, FileSort::Relevance);
            if !enrich_cards_parallel(&mut cards, Some((latest_gen, job.generation))) {
                return None;
            }
            if needs_meta_filter {
                cards.retain(|card| {
                    card.stat.is_some_and(|stat| {
                        fq.matches_metadata(stat.size, stat.modified, stat.is_dir)
                    })
                });
            }
            sort_file_cards(&mut cards, job.key.base.file_sort);
            Some(Self {
                base: job.key.base.clone(),
                fq,
                cards,
                cursor: 0,
                hits: Vec::new(),
                total_known: true,
                needs_meta_filter: false,
                meta_enriched: true,
            })
        } else {
            sort_file_cards(&mut cards, job.key.base.file_sort);
            Some(Self {
                base: job.key.base.clone(),
                fq,
                cards,
                cursor: 0,
                hits: Vec::new(),
                total_known: !needs_meta_filter,
                needs_meta_filter,
                meta_enriched: false,
            })
        }
    }

    fn materialize_until(
        &mut self,
        target_limit: usize,
        latest_gen: &AtomicU64,
        generation: u64,
    ) -> bool {
        let mut checked = 0usize;
        while self.hits.len() < target_limit && self.cursor < self.cards.len() {
            if (self.needs_meta_filter || checked.is_multiple_of(16))
                && latest_gen.load(Ordering::Relaxed) != generation
            {
                return false;
            }
            checked += 1;
            let idx = self.cursor;
            self.cursor += 1;
            if !self.meta_enriched {
                enrich_file_card(&mut self.cards[idx]);
            }
            let card = &self.cards[idx];
            if self.needs_meta_filter
                && !card.stat.is_some_and(|stat| {
                    self.fq
                        .matches_metadata(stat.size, stat.modified, stat.is_dir)
                })
            {
                continue;
            }
            let hit = file_hit(
                card.path.clone(),
                card.name.clone(),
                card.is_dir,
                card.kind,
                card.stat,
            );
            self.hits.push((card.score, hit));
        }
        if self.cursor >= self.cards.len() {
            self.total_known = true;
        }
        true
    }

    fn meta(&self) -> FileSearchMeta {
        let loaded = self.hits.len();
        let total = self.total_known.then_some(if self.needs_meta_filter {
            loaded
        } else {
            self.cards.len()
        });
        let has_more = self.cursor < self.cards.len()
            && if self.total_known {
                loaded < self.cards.len()
            } else {
                true
            };
        FileSearchMeta {
            loaded,
            total,
            has_more,
        }
    }
}

/// 单一常驻后台文件搜索器：最新请求自动覆盖旧请求，翻页复用全量候选会话。
pub struct AsyncFileSearch {
    shared: Arc<(Mutex<SharedFileSearch>, Condvar)>,
    latest_gen: Arc<AtomicU64>,
    waker: Arc<OnceLock<cpui::Waker>>,
    pending_reset: bool,
    submitted_key: Option<FileSearchKey>,
    cache_key: Option<FileSearchKey>,
    cache_hits: Vec<(i32, Hit)>,
    cache_meta: FileSearchMeta,
    cache_ms: f32,
}

impl Default for AsyncFileSearch {
    fn default() -> Self {
        Self::new()
    }
}

impl AsyncFileSearch {
    pub fn new() -> Self {
        let shared = Arc::new((
            Mutex::new(SharedFileSearch {
                pending: None,
                latest: None,
                closed: false,
            }),
            Condvar::new(),
        ));
        let latest_gen = Arc::new(AtomicU64::new(0));
        let waker: Arc<OnceLock<cpui::Waker>> = Arc::new(OnceLock::new());
        let worker_shared = Arc::clone(&shared);
        let worker_gen = Arc::clone(&latest_gen);
        let worker_waker = Arc::clone(&waker);
        let _ = std::thread::Builder::new()
            .name("rutools-file-search".to_string())
            .spawn(move || {
                let mut session: Option<ActiveSession> = None;
                loop {
                    let job = {
                        let (lock, cvar) = &*worker_shared;
                        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                        loop {
                            if guard.closed {
                                return;
                            }
                            if let Some(job) = guard.pending.take() {
                                break job;
                            }
                            guard = cvar.wait(guard).unwrap_or_else(|e| e.into_inner());
                        }
                    };
                    let started = Instant::now();
                    if job.session_reset {
                        session = None;
                    }
                    let reuse = session.as_ref().is_some_and(|s| s.base == job.key.base);
                    if !reuse {
                        session = ActiveSession::build(&job, &worker_gen);
                    }
                    let Some(active) = session.as_mut() else {
                        continue;
                    };
                    if !active.materialize_until(job.key.file_limit, &worker_gen, job.generation) {
                        continue;
                    }
                    let hits = active.hits.clone();
                    let meta = active.meta();
                    let elapsed_ms = started.elapsed().as_secs_f32() * 1000.0;
                    {
                        let (lock, _) = &*worker_shared;
                        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
                        if guard
                            .latest
                            .as_ref()
                            .is_none_or(|old| job.generation >= old.generation)
                        {
                            guard.latest = Some(FileSearchResult {
                                generation: job.generation,
                                key: job.key,
                                hits,
                                meta,
                                elapsed_ms,
                            });
                        }
                    }
                    if let Some(w) = worker_waker.get() {
                        w.wake();
                    }
                }
            });
        Self {
            shared,
            latest_gen,
            waker,
            pending_reset: false,
            submitted_key: None,
            cache_key: None,
            cache_hits: Vec::new(),
            cache_meta: FileSearchMeta::default(),
            cache_ms: 0.0,
        }
    }

    pub fn set_waker(&self, waker: cpui::Waker) {
        if self.waker.get().is_none() {
            let _ = self.waker.set(waker);
        }
    }

    pub fn invalidate(&mut self) {
        self.latest_gen.fetch_add(1, Ordering::AcqRel);
        self.pending_reset = true;
        self.cache_key = None;
        self.submitted_key = None;
        self.cache_hits.clear();
        self.cache_meta = FileSearchMeta::default();
        self.cache_ms = 0.0;
        let (lock, _) = &*self.shared;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        guard.pending = None;
        guard.latest = None;
    }

    /// 非阻塞拉取最新完成的文件搜索结果；仅在结果对应当前提交请求时更新缓存并返回 true。
    pub fn poll(&mut self) -> bool {
        let taken = {
            let (lock, _) = &*self.shared;
            let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            guard.latest.take()
        };
        let Some(result) = taken else {
            return false;
        };
        if self.submitted_key.as_ref() == Some(&result.key) {
            self.cache_key = Some(result.key);
            self.cache_hits = result.hits;
            self.cache_meta = result.meta;
            self.cache_ms = result.elapsed_ms;
            return true;
        }
        false
    }

    /// 查缓存命中则立即返回 `Ready`；同查询翻页时保留旧列表并返回 `loading_more: true`。
    pub fn lookup_or_dispatch(
        &mut self,
        key: FileSearchKey,
        snapshot: FinderSnapshot,
        store: &Store,
        now: u64,
    ) -> FileSearchPoll<'_> {
        if self.cache_key.as_ref() == Some(&key) {
            return FileSearchPoll::Ready {
                hits: &self.cache_hits,
                meta: self.cache_meta,
                elapsed_ms: self.cache_ms,
                loading_more: false,
            };
        }
        if self.submitted_key.as_ref() != Some(&key) {
            let generation = self.latest_gen.fetch_add(1, Ordering::AcqRel) + 1;
            let session_reset = std::mem::take(&mut self.pending_reset);
            self.submitted_key = Some(key.clone());
            let usage = file_usage_map(store);
            let recent_files = if key.base.recent_mode {
                store
                    .recent
                    .iter()
                    .filter_map(|(id, _)| id.strip_prefix("file:").map(str::to_string))
                    .collect()
            } else {
                Vec::new()
            };
            let (lock, cvar) = &*self.shared;
            let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
            guard.pending = Some(FileSearchJob {
                generation,
                key: key.clone(),
                snapshot,
                usage,
                recent_files,
                now,
                session_reset,
            });
            cvar.notify_one();
        }
        if self
            .cache_key
            .as_ref()
            .is_some_and(|cached| cached.base == key.base)
        {
            return FileSearchPoll::Ready {
                hits: &self.cache_hits,
                meta: self.cache_meta,
                elapsed_ms: self.cache_ms,
                loading_more: true,
            };
        }
        FileSearchPoll::Pending
    }
}

impl Drop for AsyncFileSearch {
    fn drop(&mut self) {
        let (lock, cvar) = &*self.shared;
        if let Ok(mut guard) = lock.lock() {
            guard.closed = true;
            cvar.notify_all();
        }
    }
}

/// 启动器运行时状态：各来源的索引与最近一次窗口快照。
pub struct Launcher {
    pub apps: AppIndex,
    pub bookmarks: BookmarkIndex,
    pub settings: SettingsIndex,
    pub clips: Clipboard,
    pub files: Finder,
    content: ContentSearch,
    pub windows: Vec<platform::WindowInfo>,
    window_meta: Vec<(String, Option<Pinyin>)>,
    windows_at: u64,
}

impl Launcher {
    /// 用 state.tsv 里的文件搜索设置启动（启动时建索引遵循范围/排除/隐藏）。
    pub fn with_file_settings(file_settings: crate::store::FileSettings) -> Self {
        Self {
            apps: AppIndex::build(),
            bookmarks: BookmarkIndex::build(),
            settings: SettingsIndex::new(),
            clips: Clipboard::start(),
            files: Finder::build_with(file_settings),
            content: ContentSearch::default(),
            windows: Vec::new(),
            window_meta: Vec::new(),
            windows_at: 0,
        }
    }

    /// 每帧调用：索引有更新时返回 true。
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        changed |= self.apps.poll();
        changed |= self.bookmarks.poll();
        changed |= self.clips.poll();
        changed |= self.files.poll();
        changed
    }

    /// 刷新窗口列表（切到 `@` 模式或每两秒一次）；有变化时返回 true。
    pub fn refresh_windows(&mut self, now: u64) -> bool {
        if now.saturating_sub(self.windows_at) < 2 {
            return false;
        }
        self.windows_at = now;
        let next = platform::list_windows();
        if next != self.windows {
            self.window_meta = next
                .iter()
                .map(|w| (w.title.to_lowercase(), search::pinyin_of(&w.title)))
                .collect();
            self.windows = next;
            true
        } else {
            false
        }
    }

    /// 只查询瞬时内存来源（绝不触碰文件索引、Everything 或磁盘 metadata）。
    pub fn search_instant(
        &self,
        raw: &str,
        store: &Store,
        now: u64,
        opts: SearchOptions,
    ) -> InstantSearch {
        let parsed = search::parse(raw);
        let query = parsed.text.as_str();
        if parsed.mode == Mode::Content {
            return InstantSearch {
                parsed,
                calc_hits: Vec::new(),
                scored_non_file: Vec::new(),
                translate_hit: None,
                wants_files: false,
                recent_files_mode: false,
                file_kind: None,
                file_sort: FileSort::Relevance,
                file_limit: 0,
            };
        }
        let calc_hits = if matches!(parsed.mode, Mode::All | Mode::Calc) {
            calc_candidate_hits(query, parsed.mode)
        } else {
            Vec::new()
        };
        if parsed.mode == Mode::Calc {
            return InstantSearch {
                parsed,
                calc_hits,
                scored_non_file: Vec::new(),
                translate_hit: None,
                wants_files: false,
                recent_files_mode: false,
                file_kind: None,
                file_sort: FileSort::Relevance,
                file_limit: 0,
            };
        }
        let fq = FileQuery::parse(query, now);
        // 直接输入 `*.pdf` / `ext:pdf` / `in:下载` / `size:>10M` 等文件筛选语法且非算式时，
        // 跳过非文件分组与翻译提示，让列表直接完整展示所有匹配文件。
        let file_syntax_only = parsed.mode == Mode::All && calc_hits.is_empty() && fq.has_filters();
        let translate_hit = if parsed.mode == Mode::All && !query.is_empty() && !file_syntax_only {
            translate_hint_for(raw)
        } else {
            None
        };

        let want = |group: Group| match parsed.mode {
            Mode::All => true,
            Mode::Commands => group == Group::Command,
            Mode::Windows => group == Group::Window,
            Mode::Clipboard => group == Group::Clip,
            Mode::Files => group == Group::File,
            Mode::Content => group == Group::File,
            Mode::Calc => group == Group::Calc,
        };
        let want_tools = opts.want_tools(parsed.mode);
        let want_settings = opts.want_settings(parsed.mode);
        let file_kind = if parsed.mode == Mode::Files {
            opts.file_kind
        } else {
            None
        };
        let file_sort = if parsed.mode == Mode::Files {
            opts.file_sort
        } else {
            FileSort::Relevance
        };
        // Mode::Files 与 Mode::All 均遵循分页上限，滚轮触底可加载全部匹配文件。
        let file_limit = if matches!(parsed.mode, Mode::Files | Mode::All) {
            opts.file_limit.max(1)
        } else {
            0
        };

        let mut scored_non_file: Vec<(i32, Hit)> = Vec::new();
        let mut wants_files = false;
        let mut recent_files_mode = false;

        if query.is_empty() {
            if want(Group::App) {
                scored_non_file.extend(self.empty_apps(store, now));
            }
            if want(Group::Command) {
                scored_non_file.extend(command_hits("", store, now, want_tools));
            }
            if want(Group::Window) {
                scored_non_file.extend(self.window_hits("", store, now));
            }
            if want(Group::Clip) {
                scored_non_file.extend(self.clip_hits("", store, now));
            }
            if want(Group::File) && parsed.mode == Mode::Files {
                wants_files = true;
                recent_files_mode = true;
            }
        } else {
            if !file_syntax_only {
                if want(Group::App) {
                    scored_non_file.extend(self.app_hits(query, store, now));
                }
                if want(Group::Command) {
                    scored_non_file.extend(command_hits(query, store, now, want_tools));
                }
                if want_settings {
                    scored_non_file.extend(self.setting_hits(query, store, now));
                }
                if want(Group::Bookmark) {
                    scored_non_file.extend(self.bookmark_hits(query, store, now));
                }
                if want(Group::Window) {
                    scored_non_file.extend(self.window_hits(query, store, now));
                }
                if want(Group::Clip) {
                    scored_non_file.extend(self.clip_hits(query, store, now));
                }
            }
            if want(Group::File) {
                wants_files = true;
            }
        }

        sort_scored_hits(&mut scored_non_file);

        InstantSearch {
            parsed,
            calc_hits,
            scored_non_file,
            translate_hit,
            wants_files,
            recent_files_mode,
            file_kind,
            file_sort,
            file_limit,
        }
    }

    /// 把瞬时结果与文件结果按统一分组、[`Group::rank`] 顺序和限额合成最终列表。
    pub fn merge_with_files(
        instant: &InstantSearch,
        file_hits: &[(i32, Hit)],
        _opts: SearchOptions,
    ) -> Vec<Hit> {
        if instant.parsed.mode == Mode::Calc {
            return instant.calc_hits.clone();
        }
        if instant.parsed.mode == Mode::Files {
            return file_hits
                .iter()
                .take(instant.file_limit)
                .map(|(_, hit)| hit.clone())
                .collect();
        }
        let is_all = instant.parsed.mode == Mode::All;
        let has_non_file = !instant.calc_hits.is_empty()
            || !instant.scored_non_file.is_empty()
            || instant.translate_hit.is_some();
        if is_all && !has_non_file {
            return file_hits
                .iter()
                .take(instant.file_limit)
                .map(|(_, hit)| hit.clone())
                .collect();
        }
        let top_cap = search::MAX_RESULTS;
        let mut out = Vec::with_capacity(
            (instant.calc_hits.len() + instant.scored_non_file.len() + file_hits.len())
                .min(instant.file_limit.max(top_cap)),
        );
        let mut per_group: [usize; Group::COUNT] = [0; Group::COUNT];
        let mut push_hit = |hit: &Hit| -> bool {
            if out.len() >= top_cap {
                return false;
            }
            let slot = hit.group as usize;
            if is_all && per_group[slot] >= hit.group.limit() {
                return true;
            }
            per_group[slot] += 1;
            out.push(hit.clone());
            true
        };

        for hit in &instant.calc_hits {
            if !push_hit(hit) {
                break;
            }
        }
        // `scored_non_file` 已按 Group::rank 升序排列，把前 4 条 `file_hits` 按 Group::File 的 rank 插回对应位置。
        let file_rank = Group::File.rank();
        let split = instant
            .scored_non_file
            .partition_point(|(_, hit)| hit.group.rank() < file_rank);
        for (_, hit) in &instant.scored_non_file[..split] {
            if !push_hit(hit) {
                break;
            }
        }
        let top_files = Group::File.limit().min(instant.file_limit);
        for (_, hit) in file_hits.iter().take(top_files) {
            if !push_hit(hit) {
                break;
            }
        }
        for (_, hit) in &instant.scored_non_file[split..] {
            if !push_hit(hit) {
                break;
            }
        }
        if let Some(hit) = &instant.translate_hit {
            out.push(hit.clone());
        }
        // 混合查询分页放宽超过 4 条时，将剩余文件追加在末尾，既不淹没应用/设置又保证滚动可见全部文件。
        if is_all && instant.file_limit > top_files && file_hits.len() > top_files {
            let extra = file_hits.len().min(instant.file_limit);
            for (_, hit) in &file_hits[top_files..extra] {
                out.push(hit.clone());
            }
        }
        out
    }

    /// 同步生成完整结果列表（供 `--dump` 与单测直接调用）。
    pub fn search(&self, raw: &str, store: &Store, now: u64, opts: SearchOptions) -> Vec<Hit> {
        let instant = self.search_instant(raw, store, now, opts);
        if instant.parsed.mode == Mode::Content {
            let query = instant.parsed.text.as_str();
            if !store.content_search || query.is_empty() {
                return Vec::new();
            }
            return self.content_hits(query, store, now);
        }
        let file_hits = if instant.wants_files {
            let usage = file_usage_map(store);
            if instant.recent_files_mode {
                let recent_files: Vec<String> = store
                    .recent
                    .iter()
                    .filter_map(|(id, _)| id.strip_prefix("file:").map(str::to_string))
                    .collect();
                recent_file_hits_with_data(
                    &recent_files,
                    &usage,
                    now,
                    instant.file_kind,
                    instant.file_sort,
                    instant.file_limit,
                )
            } else {
                file_hits_with_snapshot(
                    &self.files.snapshot(),
                    &instant.parsed.text,
                    &usage,
                    now,
                    instant.file_kind,
                    instant.file_sort,
                    instant.file_limit,
                )
            }
        } else {
            Vec::new()
        };
        Self::merge_with_files(&instant, &file_hits, opts)
    }

    fn empty_apps(&self, store: &Store, now: u64) -> Vec<(i32, Hit)> {
        let mut out = Vec::new();
        for id in store.recent_ids(now, 8) {
            if let Some(name) = id.strip_prefix("app:")
                && let Some((index, app)) = self
                    .apps
                    .apps
                    .iter()
                    .enumerate()
                    .find(|(_, a)| a.name == name)
            {
                out.push((0, app_hit(index, app)));
            }
        }
        out
    }

    fn app_hits(&self, query: &str, store: &Store, now: u64) -> Vec<(i32, Hit)> {
        let mut out = Vec::new();
        for (index, app) in self.apps.apps.iter().enumerate() {
            let from_path = app.source == "PATH";
            // 名字先按 100 分算，PATH 来源只收「精确 / 前缀 / 词首 / 子串」，
            // 再按 60% 计分：否则 mpicalc 这类文件名会在搜 calc 时靠子序列匹配冒出来。
            let fields = [
                (app.name_lower.as_str(), app.pinyin.as_ref(), 100),
                (app.source, None, 35),
            ];
            let Some(raw) = search::best_score_lower(query, &fields) else {
                continue;
            };
            if from_path && raw < 700 {
                continue;
            }
            // 应用不做纯子序列匹配：否则搜 calc 会冒出 Epic Games Launcher 这类结果。
            // 前缀、子串、拼音全拼/首字母的分数都远高于 60，不受影响。
            if !from_path && raw < 60 && !app.name_lower.contains(query) {
                continue;
            }
            let base = if from_path { raw * 60 / 100 } else { raw };
            let hit = app_hit(index, app);
            let (count, last) = store.usage_of(&hit.id);
            out.push((base + search::frecency_bonus(count, last, now), hit));
        }
        out.sort_by_key(|a| std::cmp::Reverse(a.0));
        out.truncate(Group::App.limit());
        out
    }

    fn window_hits(&self, query: &str, store: &Store, now: u64) -> Vec<(i32, Hit)> {
        let mut out = Vec::new();
        for (idx, window) in self.windows.iter().enumerate() {
            let Some((title_lower, pin)) = self.window_meta.get(idx) else {
                continue;
            };
            let fields = [(title_lower.as_str(), pin.as_ref(), 100)];
            let Some(base) = search::best_score_lower(query, &fields) else {
                continue;
            };
            let id = format!("window:{}", window.hwnd);
            let (count, last) = store.usage_of(&id);
            let hit = Hit {
                id,
                group: Group::Window,
                icon: None,
                glyph: "窗".to_string(),
                title: window.title.clone(),
                subtitle: format!("PID {}", window.pid),
                tag: None,
                target: Target::Window {
                    hwnd: window.hwnd,
                    pid: window.pid,
                    title: window.title.clone(),
                },
            };
            out.push((base + search::frecency_bonus(count, last, now), hit));
        }
        out.sort_by_key(|a| std::cmp::Reverse(a.0));
        out
    }

    fn setting_hits(&self, query: &str, store: &Store, now: u64) -> Vec<(i32, Hit)> {
        let mut out = Vec::new();
        for (index, base) in self.settings.search(query, Group::Setting.limit()) {
            let Some(item) = self.settings.item(index) else {
                continue;
            };
            let hit = Hit {
                id: format!("setting:{}", item.uri),
                group: Group::Setting,
                icon: None,
                glyph: "设".to_string(),
                title: item.title.to_string(),
                subtitle: format!("Windows 设置 · {}", item.category),
                tag: None,
                target: Target::Setting {
                    uri: item.uri,
                    title: item.title.to_string(),
                },
            };
            let (count, last) = store.usage_of(&hit.id);
            out.push((base + search::frecency_bonus(count, last, now), hit));
        }
        out
    }

    fn bookmark_hits(&self, query: &str, store: &Store, now: u64) -> Vec<(i32, Hit)> {
        let mut out = Vec::new();
        for (item, base) in self.bookmarks.search(query, Group::Bookmark.limit()) {
            let hit = Hit {
                id: format!("bookmark:{}", item.url),
                group: Group::Bookmark,
                icon: None,
                glyph: "签".to_string(),
                title: item.title.clone(),
                subtitle: format!("书签 · {} · {}", item.source, item.folder),
                tag: None,
                target: Target::Bookmark {
                    url: item.url.clone(),
                    title: item.title,
                },
            };
            let (count, last) = store.usage_of(&hit.id);
            out.push((base + search::frecency_bonus(count, last, now), hit));
        }
        out
    }

    fn clip_hits(&self, query: &str, store: &Store, now: u64) -> Vec<(i32, Hit)> {
        let mut out = Vec::new();
        for entry in self.clips.entries() {
            let Some(base) = search::best_score_lower(query, &[(entry.search_lower(), None, 100)])
            else {
                continue;
            };
            let id = format!("clip:{:x}", entry.hash);
            let (count, last) = store.usage_of(&id);
            let hit = Hit {
                id,
                group: Group::Clip,
                icon: None,
                glyph: entry.glyph().to_string(),
                title: entry.preview(),
                subtitle: format!("剪贴板 · {}", entry.kind_label()),
                tag: None,
                target: Target::Clip(entry.hash),
            };
            out.push((base + search::frecency_bonus(count, last, now), hit));
        }
        out.sort_by_key(|a| std::cmp::Reverse(a.0));
        out.truncate(40);
        out
    }

    fn content_hits(&self, query: &str, store: &Store, now: u64) -> Vec<Hit> {
        let mut out: Vec<(i32, Hit)> = Vec::new();
        for (index, path) in self.content.lookup(query).paths.into_iter().enumerate() {
            let Some(stat) = stat_file(&path) else {
                continue;
            };
            if stat.is_dir {
                continue;
            }
            let Some(name) = path.file_name().map(|n| n.to_string_lossy().to_string()) else {
                continue;
            };
            let kind = FileKind::of(&name, false);
            let mut hit = file_hit(path, name, false, kind, Some(stat));
            hit.tag = Some("内容".to_string());
            let (count, last) = store.usage_of(&hit.id);
            out.push((
                1000 - index as i32 * 4 + search::frecency_bonus(count, last, now),
                hit,
            ));
        }
        out.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| a.1.title.cmp(&b.1.title)));
        out.into_iter().map(|(_, hit)| hit).collect()
    }

    /// 内容搜索后台任务是否仍在跑（UI 用它安排下一次重绘）。
    pub fn content_pending(&self, query: &str) -> bool {
        self.content.pending(query)
    }

    /// 内容搜索最近一次缓存的错误信息（若存在）。
    pub fn content_error(&self, query: &str) -> Option<String> {
        self.content.last_error(query)
    }

    /// 查找应用对应的本地可执行文件或快捷方式路径。
    pub fn app_path(&self, name: &str) -> Option<PathBuf> {
        self.apps
            .apps
            .iter()
            .find(|a| a.name == name)
            .and_then(|a| a.path().map(Path::to_path_buf))
    }

    /// 查找商店 / UWP 应用的 AUMID（无本地路径的 `ShellParse` 目标）。
    pub fn app_shell_id(&self, name: &str) -> Option<String> {
        shell_app_id(&self.apps.apps, name)
    }

    /// 查找剪贴板文件历史条目的首个非空路径。
    pub fn clip_first_file(&self, hash: u64) -> Option<PathBuf> {
        let entry = self
            .clips
            .entries()
            .iter()
            .find(|entry| entry.hash == hash)?;
        match &entry.payload {
            Payload::Files(files) => files
                .iter()
                .find(|path| !path.as_os_str().is_empty())
                .cloned(),
            _ => None,
        }
    }

    /// 结合索引运行时状态，返回某条结果的完整动作列表。
    pub fn hit_actions(&self, hit: &Hit, is_favorite: bool) -> Vec<Action> {
        let ctx = ActionContext {
            app_has_path: matches!(&hit.target, Target::App(name) if self.app_path(name).is_some()),
            app_has_aumid: matches!(&hit.target, Target::App(name) if self.app_shell_id(name).is_some()),
            clip_has_file: matches!(&hit.target, Target::Clip(hash) if self.clip_first_file(*hash).is_some()),
            is_favorite,
        };
        actions_with(hit, ctx)
    }

    /// 执行一个动作；返回给用户看的结果说明。
    pub fn run(&mut self, hit: &Hit, action: ActionKind) -> Result<String, String> {
        match (&hit.target, action) {
            (Target::App(name), ActionKind::Copy) => {
                if platform::set_clipboard_text(name) {
                    Ok(format!("已复制应用名：{name}"))
                } else {
                    Err("复制失败".to_string())
                }
            }
            (Target::App(name), ActionKind::Reveal) => {
                let path = self
                    .app_path(name)
                    .ok_or_else(|| "该应用没有本地文件路径".to_string())?;
                if platform::reveal_path(path.as_os_str()) {
                    Ok("已在资源管理器中定位".to_string())
                } else {
                    Err("打开位置失败".to_string())
                }
            }
            (Target::App(name), ActionKind::CopyPath) => {
                let path = self
                    .app_path(name)
                    .ok_or_else(|| "该应用没有本地文件路径".to_string())?;
                if platform::set_clipboard_text(&path.to_string_lossy()) {
                    Ok("已复制路径".to_string())
                } else {
                    Err("复制失败".to_string())
                }
            }
            (Target::App(_), ActionKind::AddToQuickLaunch) => {
                Err("添加到快捷启动由界面处理".to_string())
            }
            (Target::App(name), kind) => {
                let app = self
                    .apps
                    .apps
                    .iter()
                    .find(|a| &a.name == name)
                    .ok_or_else(|| "应用不在索引里".to_string())?;
                if app.launch(kind == ActionKind::RunAsAdmin) {
                    Ok(format!("已启动 {}", app.name))
                } else {
                    Err(format!("启动失败：{}", app.name))
                }
            }
            (Target::Tool(index), ActionKind::Copy) => {
                let tool = TOOLS.get(*index).ok_or_else(|| "工具不存在".to_string())?;
                if platform::set_clipboard_text(tool.action) {
                    Ok(format!("已复制命令：{}", tool.action))
                } else {
                    Err("复制失败".to_string())
                }
            }
            (Target::Tool(index), _) => {
                let tool = TOOLS.get(*index).ok_or_else(|| "工具不存在".to_string())?;
                if super::tools::launch(tool) {
                    Ok(format!("已打开 {}", tool.title))
                } else {
                    Err(format!("启动失败：{}", tool.title))
                }
            }
            (Target::Setting { uri, title }, ActionKind::Open) => {
                if platform::shell_execute(OsStr::new(uri), None, false) {
                    Ok(format!("已打开设置：{title}"))
                } else {
                    Err(format!("打不开设置页：{title}"))
                }
            }
            (Target::Setting { title, .. }, ActionKind::CopyName) => {
                if platform::set_clipboard_text(title) {
                    Ok(format!("已复制名称：{title}"))
                } else {
                    Err("复制失败".to_string())
                }
            }
            (Target::Setting { uri, .. }, _) => {
                if platform::set_clipboard_text(uri) {
                    Ok("已复制设置链接".to_string())
                } else {
                    Err("复制失败".to_string())
                }
            }
            (Target::Bookmark { url, title }, ActionKind::Open) => {
                if platform::shell_execute(OsStr::new(url), None, false) {
                    Ok(format!("已打开书签：{title}"))
                } else {
                    Err(format!("打不开书签：{title}"))
                }
            }
            (Target::Bookmark { title, .. }, ActionKind::CopyName) => {
                if platform::set_clipboard_text(title) {
                    Ok(format!("已复制标题：{title}"))
                } else {
                    Err("复制失败".to_string())
                }
            }
            (Target::Bookmark { url, .. }, _) => {
                if platform::set_clipboard_text(url) {
                    Ok("已复制链接".to_string())
                } else {
                    Err("复制失败".to_string())
                }
            }
            (
                Target::Window {
                    hwnd: _,
                    pid,
                    title,
                },
                ActionKind::KillProcess,
            ) => {
                if platform::kill_process(*pid) {
                    Ok(format!("已结束 {title}"))
                } else {
                    Err(format!("没有权限结束 {title}"))
                }
            }
            (Target::Window { title, .. }, ActionKind::Copy) => {
                if platform::set_clipboard_text(title) {
                    Ok("已复制窗口标题".to_string())
                } else {
                    Err("复制失败".to_string())
                }
            }
            (Target::Window { hwnd, .. }, _) => {
                platform::activate_window(*hwnd);
                Ok(format!("已切换到 {}", hit.title))
            }
            (Target::Clip(hash), ActionKind::Reveal) => {
                let path = self
                    .clip_first_file(*hash)
                    .ok_or_else(|| "该剪贴板条目没有本地文件".to_string())?;
                if platform::reveal_path(path.as_os_str()) {
                    Ok("已在资源管理器中定位".to_string())
                } else {
                    Err("打开位置失败".to_string())
                }
            }
            (Target::Clip(hash), ActionKind::CopyPath) => {
                let path = self
                    .clip_first_file(*hash)
                    .ok_or_else(|| "该剪贴板条目没有本地文件".to_string())?;
                if platform::set_clipboard_text(&path.to_string_lossy()) {
                    Ok("已复制路径".to_string())
                } else {
                    Err("复制失败".to_string())
                }
            }
            (Target::Clip(hash), _) => {
                let index = self
                    .clips
                    .entries()
                    .iter()
                    .position(|entry| entry.hash == *hash);
                match index.map(|index| self.clips.copy_back(index)) {
                    Some(true) => Ok("已复制到剪贴板".to_string()),
                    _ => Err("复制失败".to_string()),
                }
            }
            (Target::File { path, .. }, ActionKind::Reveal) => {
                if platform::reveal_path(path.as_os_str()) {
                    Ok("已在资源管理器中定位".to_string())
                } else {
                    Err("打开位置失败".to_string())
                }
            }
            (Target::File { path, .. }, ActionKind::CopyPath) => {
                if platform::set_clipboard_text(&path.to_string_lossy()) {
                    Ok("已复制路径".to_string())
                } else {
                    Err("复制失败".to_string())
                }
            }
            (Target::File { path, is_dir }, ActionKind::CopyName) => {
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_else(|| hit.title.clone());
                if platform::set_clipboard_text(&name) {
                    let kind = if *is_dir { "文件夹名" } else { "文件名" };
                    Ok(format!("已复制{kind}：{name}"))
                } else {
                    Err("复制失败".to_string())
                }
            }
            (Target::File { path, is_dir }, ActionKind::CopyFile) => {
                if platform::set_clipboard_files(std::slice::from_ref(path)) {
                    let kind = if *is_dir { "文件夹" } else { "文件" };
                    Ok(format!("已复制{kind}"))
                } else {
                    Err("复制文件失败".to_string())
                }
            }
            (Target::File { path, .. }, ActionKind::HashFile) => match sha256_file(path) {
                Ok(hash) => {
                    if platform::set_clipboard_text(&hash) {
                        Ok(format!("已复制 SHA-256：{hash}"))
                    } else {
                        Err("摘要已算出，但复制失败".to_string())
                    }
                }
                Err(message) => Err(message),
            },
            (Target::File { path, .. }, ActionKind::OpenTerminal) => {
                match platform::open_terminal(path.as_os_str()) {
                    Ok(()) => Ok(format!("已在终端中打开 {}", path.to_string_lossy())),
                    Err(message) => Err(message),
                }
            }
            (Target::File { path, .. }, ActionKind::Recycle) => {
                if platform::recycle_path(path.as_os_str()) {
                    Ok(format!("已移到回收站：{}", path.to_string_lossy()))
                } else {
                    Err("移到回收站失败".to_string())
                }
            }
            (Target::File { .. }, ActionKind::Preview) => Err("预览由界面打开".to_string()),
            (Target::File { .. }, ActionKind::SearchInDir) => {
                Err("目录内搜索由界面处理".to_string())
            }
            (Target::File { .. }, ActionKind::AddToQuickLaunch) => {
                Err("添加到快捷启动由界面处理".to_string())
            }
            (Target::File { path, .. }, _) => {
                if platform::open_path(path.as_os_str()) {
                    Ok(format!("已打开 {}", path.to_string_lossy()))
                } else {
                    Err("打开失败".to_string())
                }
            }
            (Target::Calc { .. }, ActionKind::OpenInCalcPaper) => {
                Err("由主界面打开计算稿纸".to_string())
            }
            (Target::Calc { value }, _) => {
                if platform::set_clipboard_text(value) {
                    Ok(format!("已复制 {value}"))
                } else {
                    Err("复制失败".to_string())
                }
            }
            (Target::CalcPaper { seed }, ActionKind::Copy) => {
                if platform::set_clipboard_text(seed) {
                    Ok(format!("已复制 {seed}"))
                } else {
                    Err("复制失败".to_string())
                }
            }
            (Target::Translate { text }, ActionKind::Copy) => {
                if platform::set_clipboard_text(text) {
                    Ok("已复制原文".to_string())
                } else {
                    Err("复制失败".to_string())
                }
            }
            (Target::Plugin(_), ActionKind::Copy) => {
                if platform::set_clipboard_text(&hit.title) {
                    Ok(format!("已复制名称：{}", hit.title))
                } else {
                    Err("复制失败".to_string())
                }
            }
            (Target::Plugin(_), ActionKind::ToggleFavorite) => {
                Err("收藏切换由界面处理".to_string())
            }
            (Target::Plugin(_), ActionKind::AddToQuickLaunch) => {
                Err("添加到快捷启动由界面处理".to_string())
            }
            (Target::FileSearch { .. }, _) => Err("由主界面进入文件搜索".to_string()),
            (Target::FileSearchView { .. }, _) => Err("由主界面打开大视图".to_string()),
            (Target::Plugin(_), _) => Err("插件页由主界面打开".to_string()),
            (Target::CalcPaper { .. }, _) => Err("由主界面打开计算稿纸".to_string()),
            (Target::Translate { .. }, _) => Err("由主界面打开翻译页".to_string()),
        }
    }
}

fn sort_scored_hits(hits: &mut [(i32, Hit)]) {
    hits.sort_by(|a, b| {
        a.1.group
            .rank()
            .cmp(&b.1.group.rank())
            .then_with(|| b.0.cmp(&a.0))
    });
}

struct FileCard {
    score: i32,
    path: PathBuf,
    name: String,
    is_dir: bool,
    kind: Option<FileKind>,
    stat: Option<FileStat>,
}

impl FileCard {
    fn into_pair(self) -> (i32, Hit) {
        let hit = file_hit(self.path, self.name, self.is_dir, self.kind, self.stat);
        (self.score, hit)
    }
}

fn file_usage_map(store: &Store) -> HashMap<String, (u32, u64)> {
    store
        .usage
        .iter()
        .filter(|(id, _, _)| id.starts_with("file:"))
        .map(|(id, count, last)| (id.clone(), (*count, *last)))
        .collect()
}

/// 并行补读候选卡片的磁盘元数据；支持通过 `latest_gen` 随时取消慢速扫描。
fn enrich_cards_parallel(cards: &mut [FileCard], cancel: Option<(&AtomicU64, u64)>) -> bool {
    if cards.is_empty() {
        return true;
    }
    if cards.len() < 32 {
        for (i, card) in cards.iter_mut().enumerate() {
            if let Some((latest, expected)) = cancel
                && i.is_multiple_of(8)
                && latest.load(Ordering::Relaxed) != expected
            {
                return false;
            }
            enrich_file_card(card);
        }
        return true;
    }
    let threads = std::thread::available_parallelism()
        .map_or(4, |t| t.get())
        .clamp(2, 8);
    let chunk_size = cards.len().div_ceil(threads).max(16);
    let cancelled = std::sync::atomic::AtomicBool::new(false);
    std::thread::scope(|s| {
        for chunk in cards.chunks_mut(chunk_size) {
            let cancelled = &cancelled;
            s.spawn(move || {
                for (i, card) in chunk.iter_mut().enumerate() {
                    if i.is_multiple_of(16) {
                        if cancelled.load(Ordering::Relaxed) {
                            return;
                        }
                        if let Some((latest, expected)) = cancel
                            && latest.load(Ordering::Relaxed) != expected
                        {
                            cancelled.store(true, Ordering::Relaxed);
                            return;
                        }
                    }
                    enrich_file_card(card);
                }
            });
        }
    });
    !cancelled.load(Ordering::Relaxed)
}

fn file_hits_with_snapshot(
    snapshot: &FinderSnapshot,
    query: &str,
    usage: &HashMap<String, (u32, u64)>,
    now: u64,
    kind: Option<FileKind>,
    sort: FileSort,
    limit: usize,
) -> Vec<(i32, Hit)> {
    let fq = FileQuery::parse(query, now);
    if fq.keywords.is_empty() && !fq.has_filters() && kind.is_none() {
        return Vec::new();
    }
    let candidates = snapshot.search_complete(&fq, kind);
    let mut cards: Vec<FileCard> = candidates
        .into_iter()
        .filter_map(|(file, base)| file_card(file, base, usage, now, kind, &fq))
        .collect();
    let needs_meta_filter = fq.needs_metadata();
    let needs_full_stat = matches!(sort, FileSort::Size | FileSort::Modified);
    if needs_full_stat {
        sort_file_cards(&mut cards, FileSort::Relevance);
        enrich_cards_parallel(&mut cards, None);
        if needs_meta_filter {
            cards.retain(|card| {
                card.stat
                    .is_some_and(|stat| fq.matches_metadata(stat.size, stat.modified, stat.is_dir))
            });
        }
        sort_file_cards(&mut cards, sort);
        cards.truncate(limit);
        return cards.into_iter().map(FileCard::into_pair).collect();
    }
    sort_file_cards(&mut cards, sort);
    let mut out = Vec::with_capacity(limit.min(cards.len()));
    for mut card in cards {
        if out.len() >= limit {
            break;
        }
        enrich_file_card(&mut card);
        if needs_meta_filter
            && !card
                .stat
                .is_some_and(|stat| fq.matches_metadata(stat.size, stat.modified, stat.is_dir))
        {
            continue;
        }
        out.push(card.into_pair());
    }
    out
}

fn build_recent_file_cards(
    recent_files: &[String],
    usage: &HashMap<String, (u32, u64)>,
    now: u64,
    kind: Option<FileKind>,
    _sort: FileSort,
) -> Vec<FileCard> {
    let mut cards: Vec<FileCard> = Vec::new();
    for (index, path_text) in recent_files.iter().enumerate() {
        let path = PathBuf::from(path_text);
        let Some(stat) = stat_file(&path) else {
            continue;
        };
        let Some(name) = path.file_name().map(|n| n.to_string_lossy().to_string()) else {
            continue;
        };
        let file_kind = FileKind::of(&name, stat.is_dir);
        if kind.is_some() && file_kind != kind {
            continue;
        }
        let base = 1000 - index as i32 * 10;
        let id = format!("file:{}", path.to_string_lossy());
        let (count, last) = usage.get(&id).copied().unwrap_or((0, 0));
        cards.push(FileCard {
            score: base + search::frecency_bonus(count, last, now),
            path,
            name,
            is_dir: stat.is_dir,
            kind: file_kind,
            stat: Some(stat),
        });
    }
    cards
}

fn recent_file_hits_with_data(
    recent_files: &[String],
    usage: &HashMap<String, (u32, u64)>,
    now: u64,
    kind: Option<FileKind>,
    sort: FileSort,
    limit: usize,
) -> Vec<(i32, Hit)> {
    let mut cards = build_recent_file_cards(recent_files, usage, now, kind, sort);
    sort_file_cards(&mut cards, sort);
    cards.truncate(limit);
    cards.into_iter().map(FileCard::into_pair).collect()
}

fn file_card(
    file: super::finder::FileEntry,
    base: i32,
    usage: &HashMap<String, (u32, u64)>,
    now: u64,
    kind: Option<FileKind>,
    fq: &FileQuery,
) -> Option<FileCard> {
    let file_kind = FileKind::of(&file.name, file.is_dir);
    if kind.is_some() && file_kind != kind {
        return None;
    }
    let path_text = file.path.to_string_lossy();
    if !fq.matches_pre(&file.name, &path_text, file.is_dir) {
        return None;
    }
    let id = format!("file:{}", path_text);
    let (count, last) = usage.get(&id).copied().unwrap_or((0, 0));
    Some(FileCard {
        score: base + search::frecency_bonus(count, last, now),
        path: file.path,
        name: file.name,
        is_dir: file.is_dir,
        kind: file_kind,
        stat: None,
    })
}

/// 只给进入候选的卡片补读大小/修改时间；Hit 只在最终截断后构建。
fn enrich_file_card(card: &mut FileCard) {
    let Some(stat) = stat_file(&card.path) else {
        return;
    };
    card.stat = Some(stat);
}

fn file_hit(
    path: PathBuf,
    name: String,
    is_dir: bool,
    kind: Option<FileKind>,
    stat: Option<FileStat>,
) -> Hit {
    let parent = path
        .parent()
        .map(|p| p.to_string_lossy().to_string())
        .unwrap_or_default();
    let mut parts: Vec<String> = Vec::new();
    if let Some(stat) = stat {
        if !is_dir {
            parts.push(format_file_size(stat.size));
        } else {
            parts.push("文件夹".to_string());
        }
        if let Some(modified) = stat.modified {
            parts.push(format_file_time(modified));
        }
    }
    if !parent.is_empty() {
        parts.push(parent);
    }
    Hit {
        id: format!("file:{}", path.to_string_lossy()),
        group: Group::File,
        icon: file_type_icon_cached(&name, is_dir),
        glyph: kind.map_or("件", FileKind::glyph).to_string(),
        title: name.clone(),
        subtitle: parts.join(" · "),
        tag: Some(kind.map_or("文件", FileKind::label).to_string()),
        target: Target::File { path, is_dir },
    }
}

/// 文件类型图标缓存：扩展名（文件夹用固定 key）→ 图标。
/// `None` 表示 Shell 没有给出图标，界面回退到 FileKind 字形。
static FILE_TYPE_ICONS: OnceLock<Mutex<HashMap<String, Option<cpui::Bitmap>>>> = OnceLock::new();

/// 取文件类型图标：只按扩展名查一次 Windows Shell，后续同一类型的结果复用同一个 Bitmap。
fn file_type_icon_cached(name: &str, is_dir: bool) -> Option<cpui::Bitmap> {
    let key = if is_dir {
        String::from("<folder>")
    } else {
        Path::new(name)
            .extension()?
            .to_string_lossy()
            .to_ascii_lowercase()
    };
    let cache = FILE_TYPE_ICONS.get_or_init(|| Mutex::new(HashMap::new()));
    if let Some(icon) = cache
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .get(&key)
    {
        return icon.clone();
    }
    let icon = platform::file_type_icon(name, is_dir, 28)
        .and_then(|(width, height, rgba)| cpui::Bitmap::from_rgba(width, height, rgba));
    cache
        .lock()
        .unwrap_or_else(|error| error.into_inner())
        .insert(key, icon.clone());
    icon
}

fn sort_file_cards(cards: &mut [FileCard], sort: FileSort) {
    match sort {
        FileSort::Relevance => {
            cards.sort_by(|a, b| b.score.cmp(&a.score).then_with(|| a.name.cmp(&b.name)))
        }
        FileSort::Name => cards.sort_by(|a, b| {
            a.name
                .to_lowercase()
                .cmp(&b.name.to_lowercase())
                .then_with(|| b.score.cmp(&a.score))
        }),
        FileSort::Size => cards.sort_by(|a, b| {
            let sa = a.stat.map_or(0, |s| s.size);
            let sb = b.stat.map_or(0, |s| s.size);
            sb.cmp(&sa)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        }),
        FileSort::Modified => cards.sort_by(|a, b| {
            let ma = a.stat.and_then(|s| s.modified);
            let mb = b.stat.and_then(|s| s.modified);
            mb.cmp(&ma)
                .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
        }),
    }
}

pub(crate) fn format_file_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    const GB: f64 = 1024.0 * 1024.0 * 1024.0;
    let value = bytes as f64;
    if bytes < 1024 {
        format!("{bytes} B")
    } else if value < MB {
        format!("{:.1} KB", value / KB)
    } else if value < GB {
        format!("{:.1} MB", value / MB)
    } else {
        format!("{:.1} GB", value / GB)
    }
}

fn format_file_time(time: std::time::SystemTime) -> String {
    use chrono::Datelike;
    let dt: chrono::DateTime<chrono::Local> = time.into();
    let now = chrono::Local::now();
    let day = dt.date_naive();
    let today = now.date_naive();
    if day == today {
        format!("今天 {}", dt.format("%H:%M"))
    } else if Some(day) == today.pred_opt() {
        format!("昨天 {}", dt.format("%H:%M"))
    } else if dt.year() == now.year() {
        dt.format("%m-%d %H:%M").to_string()
    } else {
        dt.format("%Y-%m-%d %H:%M").to_string()
    }
}

pub(crate) fn sha256_file(path: &std::path::Path) -> Result<String, String> {
    use sha2::{Digest, Sha256};
    use std::io::Read;
    let mut file = std::fs::File::open(path).map_err(|e| format!("打开文件失败：{e}"))?;
    let mut hasher = Sha256::new();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        let read = file
            .read(&mut buffer)
            .map_err(|e| format!("读取文件失败：{e}"))?;
        if read == 0 {
            break;
        }
        hasher.update(&buffer[..read]);
    }
    let digest = hasher.finalize();
    let mut out = String::with_capacity(64);
    for byte in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut out, "{byte:02x}");
    }
    Ok(out)
}

struct IndexedMeta {
    title_lower: String,
    desc_lower: String,
    keywords_lower: String,
    category_lower: String,
    pinyin: Option<search::Pinyin>,
}

fn tool_meta() -> &'static [IndexedMeta] {
    static CACHE: OnceLock<Vec<IndexedMeta>> = OnceLock::new();
    CACHE.get_or_init(|| {
        TOOLS
            .iter()
            .map(|tool| IndexedMeta {
                title_lower: tool.title.to_lowercase(),
                desc_lower: tool.desc.to_lowercase(),
                keywords_lower: tool.keywords.to_lowercase(),
                category_lower: tool.category.to_lowercase(),
                pinyin: search::pinyin_of(tool.title),
            })
            .collect()
    })
}

fn plugin_meta() -> &'static [IndexedMeta] {
    static CACHE: OnceLock<Vec<IndexedMeta>> = OnceLock::new();
    CACHE.get_or_init(|| {
        PLUGINS
            .iter()
            .map(|plugin| IndexedMeta {
                title_lower: plugin.title.to_lowercase(),
                desc_lower: plugin.desc.to_lowercase(),
                keywords_lower: plugin.keywords.to_lowercase(),
                category_lower: plugin.category.to_lowercase(),
                pinyin: search::pinyin_of(plugin.title),
            })
            .collect()
    })
}

fn command_hits(query: &str, store: &Store, now: u64, include_tools: bool) -> Vec<(i32, Hit)> {
    let mut out = Vec::new();
    out.extend(file_search_alias_hits(query, store, now));
    out.extend(file_view_alias_hits(query, store, now));
    let plugins = plugin_meta();
    if include_tools {
        let tools = tool_meta();
        for (index, tool) in TOOLS.iter().enumerate() {
            let meta = &tools[index];
            let fields = [
                (meta.title_lower.as_str(), meta.pinyin.as_ref(), 100),
                (meta.desc_lower.as_str(), None, 70),
                (meta.keywords_lower.as_str(), None, 60),
                (meta.category_lower.as_str(), None, 50),
            ];
            let Some(base) = search::best_score_lower(query, &fields) else {
                continue;
            };
            let hit = Hit {
                id: tool.id.to_string(),
                group: Group::Command,
                icon: None,
                glyph: tool.glyph.to_string(),
                title: tool.title.to_string(),
                subtitle: tool.desc.to_string(),
                tag: None,
                target: Target::Tool(index),
            };
            let (count, last) = store.usage_of(&hit.id);
            out.push((base + search::frecency_bonus(count, last, now), hit));
        }
    }
    for (index, plugin) in PLUGINS.iter().enumerate() {
        let meta = &plugins[index];
        let fields = [
            (meta.title_lower.as_str(), meta.pinyin.as_ref(), 100),
            (meta.desc_lower.as_str(), None, 70),
            (meta.keywords_lower.as_str(), None, 60),
            (meta.category_lower.as_str(), None, 50),
        ];
        let Some(base) = search::best_score_lower(query, &fields) else {
            continue;
        };
        let hit = Hit {
            id: plugin.id.to_string(),
            group: Group::Command,
            icon: None,
            glyph: plugin.glyph.to_string(),
            title: plugin.title.to_string(),
            subtitle: plugin.desc.to_string(),
            tag: None,
            target: Target::Plugin(index),
        };
        let (count, last) = store.usage_of(&hit.id);
        out.push((base + search::frecency_bonus(count, last, now), hit));
    }
    out.sort_by_key(|a| std::cmp::Reverse(a.0));
    out
}

/// 「本地搜索」/「find」命令：按回车进入文件搜索模式（也可直接输入 ~）。
fn file_search_alias_hits(query: &str, store: &Store, now: u64) -> Vec<(i32, Hit)> {
    if query.is_empty() {
        return Vec::new();
    }
    static PIN: OnceLock<Option<search::Pinyin>> = OnceLock::new();
    let pin = PIN.get_or_init(|| search::pinyin_of("本地搜索"));
    let fields = [
        ("本地搜索", pin.as_ref(), 100),
        ("文件搜索", None, 95),
        ("find", None, 100),
        ("local search", None, 85),
    ];
    let Some(base) = search::best_score_lower(query, &fields) else {
        return Vec::new();
    };
    let hit = Hit {
        id: "command:local-search".to_string(),
        group: Group::Command,
        icon: None,
        glyph: "⌕".to_string(),
        title: "本地搜索".to_string(),
        subtitle: "在文件与文件夹中搜索 · 也可输入 ~文件名".to_string(),
        tag: None,
        target: Target::FileSearch {
            query: String::new(),
        },
    };
    let (count, last) = store.usage_of(&hit.id);
    vec![(base + search::frecency_bonus(count, last, now), hit)]
}

fn file_view_alias_hits(query: &str, store: &Store, now: u64) -> Vec<(i32, Hit)> {
    if query.is_empty() {
        return Vec::new();
    }
    static PIN: OnceLock<Option<search::Pinyin>> = OnceLock::new();
    let pin = PIN.get_or_init(|| search::pinyin_of("文件大视图"));
    let fields = [
        ("search files", None, 100),
        ("文件大视图", pin.as_ref(), 100),
        ("搜索文件", None, 95),
        ("文件列表", None, 90),
    ];
    let Some(base) = search::best_score_lower(query, &fields) else {
        return Vec::new();
    };
    let hit = Hit {
        id: "command:file-view".to_string(),
        group: Group::Command,
        icon: None,
        glyph: "▤".to_string(),
        title: "Search Files".to_string(),
        subtitle: "文件搜索大视图 · 宽列表、详情面板与多选".to_string(),
        tag: None,
        target: Target::FileSearchView {
            query: String::new(),
        },
    };
    let (count, last) = store.usage_of(&hit.id);
    vec![(base + search::frecency_bonus(count, last, now), hit)]
}

fn app_hit(index: usize, app: &super::apps::App) -> Hit {
    let _ = index;
    Hit {
        id: format!("app:{}", app.name),
        group: Group::App,
        icon: app.icon.clone(),
        glyph: app.name.chars().next().unwrap_or('?').to_string(),
        title: app.name.clone(),
        subtitle: format!("应用 · {}", app.source),
        tag: None,
        target: Target::App(app.name.clone()),
    }
}

/// 解析单个严格数字 token：可选 `+`/`-`/`−`，整数 1–15 位或千分位分组（首段 1–3 位 + 至少 1 组 `,ddd`），
/// 可选 `.` + 1–15 位小数。不支持 `%`、指数记法与单位。
/// 成功返回 `(f64 数值, 去逗号且规范符号的纯文本)`。
pub(crate) fn parse_number_token(token: &str) -> Option<(f64, String)> {
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return None;
    }
    let (sign, unsigned) = if let Some(rest) = trimmed.strip_prefix('+') {
        ("+", rest)
    } else if let Some(rest) = trimmed
        .strip_prefix('-')
        .or_else(|| trimmed.strip_prefix('−'))
    {
        ("-", rest)
    } else {
        ("", trimmed)
    };
    if unsigned.is_empty() {
        return None;
    }
    let (int_part, frac_part) = match unsigned.split_once('.') {
        Some((i, f)) => {
            if f.is_empty() || f.len() > 15 || !f.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            (i, Some(f))
        }
        None => (unsigned, None),
    };
    let clean_int = if int_part.contains(',') {
        let mut groups = int_part.split(',');
        let first = groups.next()?;
        if first.is_empty() || first.len() > 3 || !first.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        let mut count_digits = first.len();
        let mut rest_groups = 0usize;
        let mut buf = String::with_capacity(int_part.len());
        buf.push_str(first);
        for g in groups {
            if g.len() != 3 || !g.bytes().all(|b| b.is_ascii_digit()) {
                return None;
            }
            rest_groups += 1;
            count_digits += 3;
            buf.push_str(g);
        }
        if rest_groups == 0 || count_digits > 15 {
            return None;
        }
        buf
    } else {
        if int_part.is_empty()
            || int_part.len() > 15
            || !int_part.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        int_part.to_string()
    };

    let plain = match frac_part {
        Some(f) => format!("{sign}{clean_int}.{f}"),
        None => format!("{sign}{clean_int}"),
    };
    let value = plain.parse::<f64>().ok()?;
    if !value.is_finite() {
        return None;
    }
    Some((value, plain))
}

fn truncate_preview(text: &str, max_chars: usize) -> String {
    if text.chars().count() <= max_chars {
        text.to_string()
    } else {
        let mut out: String = text.chars().take(max_chars).collect();
        out.push('…');
        out
    }
}

/// 生成主搜索的计算候选列表（P1 规格 7.3）：
/// - `Mode::Calc`（`=` 前缀）：仅走原表达式求值（允许 `=123`），不产 list/seed；
/// - `Mode::All`：数字列表（≥2 个合法 token）→ sum + average；单数字 → CalcPaper seed；其余 → 原表达式 hit。
pub(crate) fn calc_candidate_hits(query: &str, mode: Mode) -> Vec<Hit> {
    let trimmed = query.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    if mode == Mode::Calc {
        let expr = trimmed.strip_prefix('=').unwrap_or(trimmed).trim();
        if expr.is_empty() {
            return Vec::new();
        }
        let Some(value) = crate::plugins::math::calc::evaluate(expr, true).ok() else {
            return Vec::new();
        };
        let plain = crate::plugins::math::calc::format_number(value);
        return vec![Hit {
            id: "calc".to_string(),
            group: Group::Calc,
            icon: None,
            glyph: "=".to_string(),
            title: plain.clone(),
            subtitle: format!("{expr} · 回车复制结果"),
            tag: None,
            target: Target::Calc { value: plain },
        }];
    }

    // Mode::All：优先检测空白分隔的数字列表。
    let tokens: Vec<&str> = trimmed.split_whitespace().collect();
    if tokens.len() >= 2 {
        let mut values = Vec::with_capacity(tokens.len());
        let mut plains = Vec::with_capacity(tokens.len());
        let mut all_valid = true;
        for token in &tokens {
            if let Some((v, p)) = parse_number_token(token) {
                values.push(v);
                plains.push(p);
            } else {
                all_valid = false;
                break;
            }
        }
        if all_valid {
            let sum: f64 = values.iter().copied().sum();
            let count = values.len();
            let avg = sum / count as f64;
            if sum.is_finite() && avg.is_finite() {
                let sum_plain = crate::plugins::math::calc::format_number(sum);
                let avg_plain = crate::plugins::math::calc::format_number(avg);
                let joined = plains.join(" ");
                let preview = truncate_preview(&joined, 60);
                return vec![
                    Hit {
                        id: "calc:sum".to_string(),
                        group: Group::Calc,
                        icon: None,
                        glyph: "Σ".to_string(),
                        title: sum_plain.clone(),
                        subtitle: format!("和 · {count} 个数 · {preview}"),
                        tag: None,
                        target: Target::Calc { value: sum_plain },
                    },
                    Hit {
                        id: "calc:average".to_string(),
                        group: Group::Calc,
                        icon: None,
                        glyph: "x̄".to_string(),
                        title: avg_plain.clone(),
                        subtitle: format!("平均数 · {count} 个数 · {preview}"),
                        tag: None,
                        target: Target::Calc { value: avg_plain },
                    },
                ];
            }
            return Vec::new();
        }
    }

    // Mode::All：单个合法数字 → 打开计算稿纸并带入该数字。
    if tokens.len() == 1
        && let Some((_, seed)) = parse_number_token(tokens[0])
    {
        return vec![Hit {
            id: "calc-paper:number".to_string(),
            group: Group::Calc,
            icon: None,
            glyph: "稿".to_string(),
            title: format!("在计算稿纸中打开 {seed}"),
            subtitle: "打开计算稿纸并把数字放入新行".to_string(),
            tag: None,
            target: Target::CalcPaper { seed },
        }];
    }

    // 回退：原「数字 + 运算符」表达式直出。
    calc_hit_for(trimmed).into_iter().collect()
}

/// 计算模式：「数字 + 运算符」的输入直接给出结果。
fn calc_hit_for(query: &str) -> Option<Hit> {
    let expr = query.trim();
    let expr = expr.strip_prefix('=').unwrap_or(expr).trim();
    if expr.is_empty() {
        return None;
    }
    let looks_numeric = expr.chars().any(|c| c.is_ascii_digit())
        && expr
            .chars()
            .any(|c| matches!(c, '+' | '-' | '*' | '/' | '^' | '%' | '('));
    if !looks_numeric {
        return None;
    }
    let value = crate::plugins::math::calc::evaluate(expr, true).ok()?;
    let plain = crate::plugins::math::calc::format_number(value);
    Some(Hit {
        id: "calc".to_string(),
        group: Group::Calc,
        icon: None,
        glyph: "=".to_string(),
        title: plain.clone(),
        subtitle: format!("{expr} · 回车复制结果"),
        tag: None,
        target: Target::Calc { value: plain },
    })
}

/// 动态「翻译「…」」快捷命中：不占用 Group::Command 的 5 条限额，也不挤掉正常搜索结果。
fn translate_hint_for(query: &str) -> Option<Hit> {
    let trimmed = query.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > crate::plugins::text::translate::MAX_INPUT_CHARS
    {
        return None;
    }
    crate::plugins::text::translate::detect_lang(trimmed)?;
    if matches!(
        trimmed.to_lowercase().as_str(),
        "translate" | "translator" | "fanyi" | "翻译"
    ) {
        return None;
    }
    let preview: String = if trimmed.chars().count() > 24 {
        let mut s: String = trimmed.chars().take(24).collect();
        s.push('…');
        s
    } else {
        trimmed.to_string()
    };
    Some(Hit {
        id: "translate:hint".to_string(),
        group: Group::Command,
        icon: None,
        glyph: "译".to_string(),
        title: format!("翻译「{preview}」"),
        subtitle: "自动检测语言 · 按优先级选择翻译源".to_string(),
        tag: Some("翻译".to_string()),
        target: Target::Translate {
            text: trimmed.to_string(),
        },
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn search_options_control_tools_and_settings() {
        assert!(!SearchOptions::WORKBENCH.want_settings(Mode::All));
        assert!(!SearchOptions::WORKBENCH.want_tools(Mode::All));
        assert!(!SearchOptions::WORKBENCH.want_tools(Mode::Commands));

        assert!(SearchOptions::PALETTE.want_settings(Mode::All));
        assert!(!SearchOptions::PALETTE.want_tools(Mode::All));
        assert!(SearchOptions::PALETTE.want_tools(Mode::Commands));
    }

    #[test]
    fn command_hits_filter_tools_by_flag() {
        let store = Store::empty();
        let now = 1_800_000_000u64;

        let plugins_only = command_hits("", &store, now, false);
        assert_eq!(plugins_only.len(), PLUGINS.len());
        assert!(
            plugins_only
                .iter()
                .all(|(_, hit)| matches!(hit.target, Target::Plugin(_)))
        );
        assert!(command_hits("控制面板", &store, now, false).is_empty());

        let with_tools = command_hits("控制面板", &store, now, true);
        assert!(
            with_tools
                .iter()
                .any(|(_, hit)| matches!(hit.target, Target::Tool(_)) && hit.id == "control-panel")
        );
    }

    #[test]
    fn find_alias_enters_file_search() {
        let store = Store::empty();
        let hits = command_hits("find", &store, 1_800_000_000, false);
        assert!(
            hits.iter()
                .any(|(_, hit)| matches!(hit.target, Target::FileSearch { .. })
                    && hit.title == "本地搜索")
        );
    }

    #[test]
    fn search_files_alias_opens_large_view() {
        let store = Store::empty();
        let hits = command_hits("search files", &store, 1_800_000_000, false);
        assert!(
            hits.iter()
                .any(|(_, hit)| matches!(hit.target, Target::FileSearchView { .. }))
        );
    }

    #[test]
    fn file_cards_sort_by_size_and_name() {
        fn card(title: &str, score: i32, size: u64) -> FileCard {
            let stat = FileStat {
                size,
                modified: None,
                is_dir: false,
            };
            let path = PathBuf::from(format!("C:\\tmp\\{title}"));
            FileCard {
                score,
                path,
                name: title.to_string(),
                is_dir: false,
                kind: Some(FileKind::Document),
                stat: Some(stat),
            }
        }
        let mut cards = vec![card("b.txt", 10, 2), card("a.txt", 1, 3)];
        sort_file_cards(&mut cards, FileSort::Size);
        assert_eq!(cards[0].name, "a.txt");
        sort_file_cards(&mut cards, FileSort::Name);
        assert_eq!(cards[0].name, "a.txt");
        sort_file_cards(&mut cards, FileSort::Relevance);
        assert_eq!(cards[0].name, "b.txt");
    }

    #[test]
    fn sha256_file_matches_known_vector() {
        let dir = std::env::temp_dir().join(format!("rt-sha-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("abc.txt");
        std::fs::write(&path, "abc").unwrap();
        assert_eq!(
            sha256_file(&path).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn file_size_format_is_readable() {
        assert_eq!(format_file_size(900), "900 B");
        assert_eq!(format_file_size(1536), "1.5 KB");
        assert_eq!(format_file_size(1024 * 1024), "1.0 MB");
    }

    #[test]
    fn file_hits_carry_shell_type_icons() {
        let hit = file_hit(
            PathBuf::from("C:\\tmp\\报告.xlsx"),
            String::from("报告.xlsx"),
            false,
            FileKind::of("报告.xlsx", false),
            None,
        );
        assert!(hit.icon.is_some(), "有扩展名的文件结果应带系统图标");
        let no_ext = file_hit(
            PathBuf::from("C:\\tmp\\README"),
            String::from("README"),
            false,
            None,
            None,
        );
        assert!(no_ext.icon.is_none(), "无扩展名时保留字形回退");
    }

    #[test]
    fn empty_file_query_uses_recent_file_ids() {
        let dir = std::env::temp_dir().join(format!("rt-recent-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("最近报告.txt");
        std::fs::write(&path, "x").unwrap();
        let mut store = Store::empty();
        store.record(&format!("file:{}", path.to_string_lossy()), 1_800_000_000);
        let recent_files: Vec<String> = store
            .recent
            .iter()
            .filter_map(|(id, _)| id.strip_prefix("file:").map(str::to_string))
            .collect();
        let usage = file_usage_map(&store);
        let hits = recent_file_hits_with_data(
            &recent_files,
            &usage,
            1_800_000_000,
            None,
            FileSort::Relevance,
            12,
        );
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].1.title, "最近报告.txt");
        assert_eq!(hits[0].1.tag.as_deref(), Some("文档"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn translate_hint_respects_rules_and_aliases() {
        let hit = translate_hint_for("Good Morning").expect("mixed case hit");
        assert_eq!(hit.title, "翻译「Good Morning」");
        assert!(matches!(
            hit.target,
            Target::Translate { ref text } if text == "Good Morning"
        ));
        assert!(translate_hint_for("你好").is_some());
        assert!(translate_hint_for("Привет").is_none());
        assert!(translate_hint_for("1234 !?").is_none());
        assert!(translate_hint_for("translate").is_none());
        assert!(translate_hint_for("fanyi").is_none());
        assert!(translate_hint_for("翻译").is_none());

        let long = "a".repeat(30);
        let hit = translate_hint_for(&long).expect("long hit");
        assert!(hit.title.starts_with("翻译「") && hit.title.ends_with("…」"));
        assert!(matches!(hit.target, Target::Translate { .. }));
        assert_eq!(actions(&hit)[0].label, "翻译");
    }

    #[test]
    fn translate_plugin_matches_search_keywords() {
        let store = Store::empty();
        for q in ["翻译", "translate", "fanyi"] {
            let hits = command_hits(q, &store, 1_800_000_000, false);
            assert!(
                hits.iter().any(|(_, h)| h.id == "translate"),
                "查询 {q} 应命中 translate 插件"
            );
        }
    }

    #[test]
    fn parse_number_token_table() {
        for (raw, expected) in [
            ("123", Some((123.0, "123"))),
            ("+1", Some((1.0, "+1"))),
            ("-2", Some((-2.0, "-2"))),
            ("−2.5", Some((-2.5, "-2.5"))),
            ("1,234", Some((1234.0, "1234"))),
            ("1,234,567.89", Some((1_234_567.89, "1234567.89"))),
            (
                "123456789012345",
                Some((123456789012345.0, "123456789012345")),
            ),
        ] {
            let got = parse_number_token(raw);
            let want = expected.map(|(v, s)| (v, s.to_string()));
            assert_eq!(got, want, "raw={raw}");
        }
        for bad in [
            "",
            "1,23",
            "1,2",
            "1234,567",
            "2abc",
            "50%",
            "1e5",
            "1234567890123456",
            "1.",
            ".5",
        ] {
            assert!(parse_number_token(bad).is_none(), "应拒绝 {bad}");
        }
    }

    #[test]
    fn calc_candidate_hits_covers_list_seed_expr_and_calc_mode() {
        assert_eq!(Group::Calc.limit(), 3);

        // 数字列表 → sum + average
        let list = calc_candidate_hits("1 2 3", Mode::All);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].id, "calc:sum");
        assert_eq!(list[0].glyph, "Σ");
        assert_eq!(list[0].title, "6");
        assert!(list[0].subtitle.contains("和 · 3 个数"));
        assert_eq!(list[1].id, "calc:average");
        assert_eq!(list[1].glyph, "x̄");
        assert_eq!(list[1].title, "2");
        assert!(list[1].subtitle.contains("平均数 · 3 个数"));

        let grouped = calc_candidate_hits("1,000 2,000", Mode::All);
        assert_eq!(grouped.len(), 2);
        assert_eq!(grouped[0].title, "3000");
        assert_eq!(grouped[1].title, "1500");

        // 含非法 token → 不产 list
        assert!(calc_candidate_hits("1 2abc", Mode::All).is_empty());

        // 单个数字 → CalcPaper seed
        let seed_hits = calc_candidate_hits("1,234", Mode::All);
        assert_eq!(seed_hits.len(), 1);
        assert_eq!(seed_hits[0].id, "calc-paper:number");
        assert_eq!(seed_hits[0].glyph, "稿");
        assert!(matches!(
            seed_hits[0].target,
            Target::CalcPaper { ref seed } if seed == "1234"
        ));
        assert_eq!(actions(&seed_hits[0])[0].label, "在计算稿纸中打开");

        // 表达式走原 calc
        let expr = calc_candidate_hits("1+2", Mode::All);
        assert_eq!(expr.len(), 1);
        assert_eq!(expr[0].id, "calc");
        assert_eq!(expr[0].title, "3");

        // Mode::Calc（= 前缀）：=1 2 不产 list；=123 直接出结果
        assert!(calc_candidate_hits("1 2", Mode::Calc).is_empty());
        let eq_num = calc_candidate_hits("123", Mode::Calc);
        assert_eq!(eq_num.len(), 1);
        assert_eq!(eq_num[0].id, "calc");
        assert_eq!(eq_num[0].title, "123");
    }

    fn dummy_hit(id: &str, group: Group) -> Hit {
        let target = match group {
            Group::App => Target::App(id.to_string()),
            Group::Setting => Target::Setting {
                uri: "ms-settings:display",
                title: id.to_string(),
            },
            Group::Command => Target::Plugin(0),
            Group::Bookmark => Target::Bookmark {
                url: format!("https://example.com/{id}"),
                title: id.to_string(),
            },
            Group::Window => Target::Window {
                hwnd: 1,
                pid: 1,
                title: id.to_string(),
            },
            Group::Clip => Target::Clip(1),
            Group::File => Target::File {
                path: PathBuf::from(format!("C:\\tmp\\{id}")),
                is_dir: false,
            },
            Group::Calc => Target::Calc {
                value: id.to_string(),
            },
        };
        Hit {
            id: id.to_string(),
            group,
            glyph: "测".to_string(),
            icon: None,
            title: id.to_string(),
            subtitle: String::new(),
            tag: None,
            target,
        }
    }

    #[test]
    fn group_rank_prefers_files_bookmarks_apps_before_commands() {
        assert!(Group::Calc.rank() < Group::File.rank());
        assert!(Group::File.rank() < Group::Bookmark.rank());
        assert!(Group::Bookmark.rank() < Group::App.rank());
        assert!(Group::App.rank() < Group::Setting.rank());
        assert!(Group::Setting.rank() < Group::Window.rank());
        assert!(Group::Window.rank() < Group::Clip.rank());
        assert!(Group::Clip.rank() < Group::Command.rank());
    }

    #[test]
    fn merge_with_files_orders_files_bookmarks_apps_then_commands_last() {
        let mut scored_non_file = vec![
            (2000, dummy_hit("cmd-high", Group::Command)),
            (900, dummy_hit("clip-1", Group::Clip)),
            (950, dummy_hit("win-1", Group::Window)),
            (1000, dummy_hit("set-1", Group::Setting)),
            (1100, dummy_hit("app-1", Group::App)),
            (800, dummy_hit("bm-1", Group::Bookmark)),
        ];
        sort_scored_hits(&mut scored_non_file);

        let instant = InstantSearch {
            parsed: Parsed {
                mode: Mode::All,
                text: "test".to_string(),
            },
            calc_hits: vec![dummy_hit("calc-1", Group::Calc)],
            scored_non_file,
            translate_hit: translate_hint_for("test"),
            wants_files: true,
            recent_files_mode: false,
            file_kind: None,
            file_sort: FileSort::Relevance,
            file_limit: Group::File.limit(),
        };
        let file_hits = vec![
            (600, dummy_hit("file-1", Group::File)),
            (500, dummy_hit("file-2", Group::File)),
            (400, dummy_hit("file-3", Group::File)),
            (300, dummy_hit("file-4", Group::File)),
            (200, dummy_hit("file-5", Group::File)),
        ];

        let merged = Launcher::merge_with_files(&instant, &file_hits, SearchOptions::PALETTE);
        let ids: Vec<&str> = merged.iter().map(|h| h.id.as_str()).collect();
        assert_eq!(
            ids,
            vec![
                "calc-1",
                "file-1",
                "file-2",
                "file-3",
                "file-4",
                "bm-1",
                "app-1",
                "set-1",
                "win-1",
                "clip-1",
                "cmd-high",
                "translate:hint",
            ]
        );
    }

    #[test]
    fn merge_with_files_appends_extra_files_and_shows_all_for_pure_file_syntax() {
        let file_hits: Vec<(i32, Hit)> = (0..100)
            .map(|i| (1000 - i, dummy_hit(&format!("file-{i}"), Group::File)))
            .collect();

        // 纯文件查询（如 *.pdf）：无非文件结果，应直接展示全部 file_limit 条。
        let pure = InstantSearch {
            parsed: Parsed {
                mode: Mode::All,
                text: "*.pdf".to_string(),
            },
            calc_hits: Vec::new(),
            scored_non_file: Vec::new(),
            translate_hit: None,
            wants_files: true,
            recent_files_mode: false,
            file_kind: None,
            file_sort: FileSort::Relevance,
            file_limit: 100,
        };
        let pure_merged = Launcher::merge_with_files(&pure, &file_hits, SearchOptions::PALETTE);
        assert_eq!(pure_merged.len(), 100);
        assert_eq!(pure_merged[99].id, "file-99");

        // 混合查询：前 4 条在顶部，其余 96 条追加在末尾，不淹没应用且不丢失任何文件。
        let mixed = InstantSearch {
            parsed: Parsed {
                mode: Mode::All,
                text: "chrome".to_string(),
            },
            calc_hits: Vec::new(),
            scored_non_file: vec![(1100, dummy_hit("app-1", Group::App))],
            translate_hit: translate_hint_for("chrome"),
            wants_files: true,
            recent_files_mode: false,
            file_kind: None,
            file_sort: FileSort::Relevance,
            file_limit: 100,
        };
        let mixed_merged = Launcher::merge_with_files(&mixed, &file_hits, SearchOptions::PALETTE);
        assert_eq!(mixed_merged[0].id, "file-0");
        assert_eq!(mixed_merged[3].id, "file-3");
        assert_eq!(mixed_merged[4].id, "app-1");
        assert_eq!(mixed_merged[5].id, "translate:hint");
        assert_eq!(mixed_merged[6].id, "file-4");
        assert_eq!(mixed_merged.last().unwrap().id, "file-99");
        assert_eq!(mixed_merged.len(), 102);
    }

    #[test]
    fn async_file_search_reuses_session_and_pages_to_completion() {
        let dir = std::env::temp_dir().join(format!("rt-async-page-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut entries = Vec::new();
        for i in 0..150 {
            let path = dir.join(format!("report_{i:03}.pdf"));
            std::fs::write(&path, b"pdf").unwrap();
            entries.push(super::super::finder::FileEntry {
                path,
                name: format!("report_{i:03}.pdf"),
                pinyin: None,
                is_dir: false,
            });
        }
        let snapshot = FinderSnapshot::from_entries_for_test(entries);
        let store = Store::empty();
        let mut async_search = AsyncFileSearch::new();
        let base = FileSearchBaseKey {
            query: "*.pdf".to_string(),
            recent_mode: false,
            file_kind: None,
            file_sort: FileSort::Relevance,
            index_version: 1,
        };

        let key1 = FileSearchKey {
            base: base.clone(),
            file_limit: 60,
        };
        assert!(matches!(
            async_search.lookup_or_dispatch(key1.clone(), snapshot.clone(), &store, 0),
            FileSearchPoll::Pending
        ));
        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        while !async_search.poll() {
            assert!(Instant::now() < deadline, "第一页检索超时");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        match async_search.lookup_or_dispatch(key1, snapshot.clone(), &store, 0) {
            FileSearchPoll::Ready {
                hits,
                meta,
                loading_more,
                ..
            } => {
                assert_eq!(hits.len(), 60);
                assert_eq!(meta.loaded, 60);
                assert_eq!(meta.total, Some(150));
                assert!(meta.has_more);
                assert!(!loading_more);
            }
            FileSearchPoll::Pending => panic!("第一页结果应已就绪"),
        }

        // 翻页递增 limit：应立即保留前 60 条并标记 loading_more = true，随后返回全部 150 条。
        let key2 = FileSearchKey {
            base,
            file_limit: 160,
        };
        match async_search.lookup_or_dispatch(key2.clone(), snapshot.clone(), &store, 0) {
            FileSearchPoll::Ready {
                hits, loading_more, ..
            } => {
                assert_eq!(hits.len(), 60);
                assert!(loading_more);
            }
            FileSearchPoll::Pending => panic!("翻页时应保留旧列表避免闪烁"),
        }
        let deadline = Instant::now() + std::time::Duration::from_secs(5);
        while !async_search.poll() {
            assert!(Instant::now() < deadline, "第二页检索超时");
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        match async_search.lookup_or_dispatch(key2, snapshot, &store, 0) {
            FileSearchPoll::Ready {
                hits,
                meta,
                loading_more,
                ..
            } => {
                assert_eq!(hits.len(), 150);
                assert_eq!(meta.loaded, 150);
                assert_eq!(meta.total, Some(150));
                assert!(!meta.has_more);
                assert!(!loading_more);
            }
            FileSearchPoll::Pending => panic!("第二页结果应已就绪"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn actions_with_covers_files_folders_and_all_other_targets() {
        let file_hit = dummy_hit("report.pdf", Group::File);
        let file_actions = actions_with(&file_hit, ActionContext::default());
        let file_kinds: Vec<ActionKind> = file_actions.iter().map(|a| a.kind).collect();
        assert_eq!(
            file_kinds,
            vec![
                ActionKind::Open,
                ActionKind::Reveal,
                ActionKind::CopyFile,
                ActionKind::CopyPath,
                ActionKind::CopyName,
                ActionKind::Preview,
                ActionKind::HashFile,
                ActionKind::AddToQuickLaunch,
                ActionKind::Recycle,
            ]
        );
        assert_eq!(file_actions[0].label, "打开");
        assert_eq!(file_actions[1].label, "定位到所在位置");
        assert_eq!(file_actions[2].label, "复制文件");
        assert!(file_actions[5].separator_before);
        assert!(file_actions[8].separator_before && file_actions[8].danger);

        let dir_hit = Hit {
            target: Target::File {
                path: PathBuf::from("C:\\tmp\\docs"),
                is_dir: true,
            },
            ..dummy_hit("docs", Group::File)
        };
        let dir_actions = actions_with(&dir_hit, ActionContext::default());
        let dir_kinds: Vec<ActionKind> = dir_actions.iter().map(|a| a.kind).collect();
        assert_eq!(
            dir_kinds,
            vec![
                ActionKind::Open,
                ActionKind::Reveal,
                ActionKind::CopyFile,
                ActionKind::CopyPath,
                ActionKind::CopyName,
                ActionKind::OpenTerminal,
                ActionKind::SearchInDir,
                ActionKind::AddToQuickLaunch,
            ]
        );
        assert_eq!(dir_actions[0].label, "打开文件夹");
        assert_eq!(dir_actions[2].label, "复制文件夹");
        assert!(!dir_kinds.contains(&ActionKind::Recycle));
        assert!(dir_actions[5].separator_before);

        // 应用：无路径（UWP）与有路径
        let app_hit = dummy_hit("记事本", Group::App);
        let app_no_path: Vec<ActionKind> = actions_with(&app_hit, ActionContext::default())
            .into_iter()
            .map(|a| a.kind)
            .collect();
        assert_eq!(
            app_no_path,
            vec![ActionKind::Open, ActionKind::RunAsAdmin, ActionKind::Copy]
        );
        let app_with_path = actions_with(
            &app_hit,
            ActionContext {
                app_has_path: true,
                ..ActionContext::default()
            },
        );
        assert_eq!(
            app_with_path.iter().map(|a| a.kind).collect::<Vec<_>>(),
            vec![
                ActionKind::Open,
                ActionKind::RunAsAdmin,
                ActionKind::Reveal,
                ActionKind::Copy,
                ActionKind::CopyPath,
                ActionKind::AddToQuickLaunch,
            ]
        );
        assert!(app_with_path[3].separator_before);

        // 商店 / UWP 应用没有本地路径，但有 AUMID，仍可添加到快捷启动。
        let app_with_aumid = actions_with(
            &app_hit,
            ActionContext {
                app_has_aumid: true,
                ..ActionContext::default()
            },
        );
        assert_eq!(
            app_with_aumid.iter().map(|a| a.kind).collect::<Vec<_>>(),
            vec![
                ActionKind::Open,
                ActionKind::RunAsAdmin,
                ActionKind::Copy,
                ActionKind::AddToQuickLaunch
            ]
        );

        // 书签 / 设置 / 窗口
        let bm = actions_with(&dummy_hit("bm", Group::Bookmark), ActionContext::default());
        assert_eq!(
            bm.iter().map(|a| a.kind).collect::<Vec<_>>(),
            vec![ActionKind::Open, ActionKind::Copy, ActionKind::CopyName]
        );
        assert!(bm[1].separator_before);

        let setting = actions_with(&dummy_hit("set", Group::Setting), ActionContext::default());
        assert_eq!(
            setting.iter().map(|a| a.kind).collect::<Vec<_>>(),
            vec![ActionKind::Open, ActionKind::Copy, ActionKind::CopyName]
        );
        assert!(setting[1].separator_before);

        let win = actions_with(&dummy_hit("win", Group::Window), ActionContext::default());
        assert_eq!(
            win.iter().map(|a| a.kind).collect::<Vec<_>>(),
            vec![ActionKind::Open, ActionKind::Copy, ActionKind::KillProcess]
        );
        assert!(win[2].separator_before && win[2].danger);

        // 剪贴板：文本与文件
        let clip_hit = dummy_hit("clip", Group::Clip);
        let clip_text = actions_with(&clip_hit, ActionContext::default());
        assert_eq!(clip_text.len(), 1);
        let clip_file = actions_with(
            &clip_hit,
            ActionContext {
                clip_has_file: true,
                ..ActionContext::default()
            },
        );
        assert_eq!(
            clip_file.iter().map(|a| a.kind).collect::<Vec<_>>(),
            vec![ActionKind::Open, ActionKind::Reveal, ActionKind::CopyPath]
        );
        assert!(clip_file[1].separator_before);

        // 计算 / 计算稿纸 / 翻译
        let calc = actions_with(&dummy_hit("42", Group::Calc), ActionContext::default());
        assert_eq!(
            calc.iter().map(|a| a.kind).collect::<Vec<_>>(),
            vec![ActionKind::Open, ActionKind::OpenInCalcPaper]
        );
        let paper = Hit {
            target: Target::CalcPaper {
                seed: "42".to_string(),
            },
            ..dummy_hit("paper", Group::Calc)
        };
        assert_eq!(
            actions(&paper).iter().map(|a| a.kind).collect::<Vec<_>>(),
            vec![ActionKind::Open, ActionKind::Copy]
        );
        let tr = Hit {
            target: Target::Translate {
                text: "hello".to_string(),
            },
            ..dummy_hit("tr", Group::Command)
        };
        assert_eq!(
            actions(&tr).iter().map(|a| a.kind).collect::<Vec<_>>(),
            vec![ActionKind::Open, ActionKind::Copy]
        );

        // 插件：未收藏 / 已收藏
        let plugin = dummy_hit("hosts", Group::Command);
        let p_unfav = actions_with(&plugin, ActionContext::default());
        assert_eq!(p_unfav[1].label, "收藏");
        assert_eq!(p_unfav[2].label, "添加到快捷启动");
        assert_eq!(
            p_unfav.iter().map(|a| a.kind).collect::<Vec<_>>(),
            vec![
                ActionKind::Open,
                ActionKind::ToggleFavorite,
                ActionKind::AddToQuickLaunch,
                ActionKind::Copy
            ]
        );
        assert!(p_unfav[3].separator_before);
        let p_fav = actions_with(
            &plugin,
            ActionContext {
                is_favorite: true,
                ..ActionContext::default()
            },
        );
        assert_eq!(p_fav[1].label, "取消收藏");

        // 工具与本地搜索别名
        let tool = Hit {
            target: Target::Tool(0),
            ..dummy_hit("tool", Group::Command)
        };
        assert_eq!(
            actions(&tool).iter().map(|a| a.kind).collect::<Vec<_>>(),
            vec![ActionKind::Open, ActionKind::Copy]
        );
        let fs_alias = Hit {
            target: Target::FileSearch {
                query: String::new(),
            },
            ..dummy_hit("fs", Group::Command)
        };
        assert_eq!(actions(&fs_alias)[0].label, "进入本地搜索");
        let fv_alias = Hit {
            target: Target::FileSearchView {
                query: String::new(),
            },
            ..dummy_hit("fv", Group::Command)
        };
        assert_eq!(actions(&fv_alias)[0].label, "打开 Search Files");
    }

    #[test]
    fn app_path_extracts_local_targets_only() {
        use super::super::apps::{App, Target as AppTarget};
        let lnk = App {
            name: "WeChat".to_string(),
            name_lower: "wechat".to_string(),
            target: AppTarget::Shortcut(PathBuf::from("C:\\ProgramData\\WeChat.lnk")),
            pinyin: None,
            source: "开始菜单",
            icon: None,
            icon_checked: false,
        };
        assert_eq!(lnk.path(), Some(Path::new("C:\\ProgramData\\WeChat.lnk")));

        let exe = App {
            target: AppTarget::Exe(PathBuf::from("C:\\Windows\\notepad.exe")),
            ..lnk.clone()
        };
        assert_eq!(exe.path(), Some(Path::new("C:\\Windows\\notepad.exe")));

        let shell_exe = App {
            target: AppTarget::ShellParse("D:\\Apps\\Tool.EXE".to_string()),
            ..lnk.clone()
        };
        assert_eq!(shell_exe.path(), Some(Path::new("D:\\Apps\\Tool.EXE")));

        let uwp = App {
            target: AppTarget::ShellParse(
                "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".to_string(),
            ),
            name: "计算器".to_string(),
            name_lower: "计算器".to_string(),
            ..lnk
        };
        assert_eq!(uwp.path(), None);
        assert_eq!(
            shell_app_id(&[exe.clone(), shell_exe.clone(), uwp.clone()], "计算器"),
            Some("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".to_string())
        );
        assert_eq!(shell_app_id(&[exe, shell_exe], "计算器"), None);
    }
}
