//! 把内置命令、应用、窗口、剪贴板、文件与计算合成统一结果，并负责执行。

use std::ffi::OsStr;
use std::path::PathBuf;

use crate::apps::AppIndex;
use crate::bookmarks::BookmarkIndex;
use crate::clipboard::Clipboard;
use crate::filequery::FileQuery;
use crate::finder::{FileKind, FileSort, FileStat, Finder, stat_file};
use crate::plugins::PLUGINS;
use crate::search::{self, Mode};
use crate::store::Store;
use crate::syssettings::SettingsIndex;
use crate::tools::TOOLS;
use crate::winsearch::ContentSearch;
use crate::winx;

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
    /// 文件模式最多返回多少条；Search Files 大视图会放宽。
    pub file_limit: usize,
}

impl SearchOptions {
    pub const WORKBENCH: Self = Self {
        include_settings: false,
        include_tools: false,
        tools_in_all: false,
        file_kind: None,
        file_sort: FileSort::Relevance,
        file_limit: 12,
    };

    pub const PALETTE: Self = Self {
        include_settings: true,
        include_tools: true,
        tools_in_all: false,
        file_kind: None,
        file_sort: FileSort::Relevance,
        file_limit: 12,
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

/// 结果分组，顺序即展示顺序。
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
            Group::App => 1,
            Group::Setting => 2,
            Group::Command => 3,
            Group::Bookmark => 4,
            Group::Window => 5,
            Group::Clip => 6,
            Group::File => 7,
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
}

/// 动作面板里的一项。
pub struct Action {
    pub label: &'static str,
    pub kind: ActionKind,
}

/// 某个结果可执行的动作（第一项是主动作）。
pub fn actions(hit: &Hit) -> Vec<Action> {
    let mut out = vec![Action {
        label: "打开",
        kind: ActionKind::Open,
    }];
    match &hit.target {
        Target::App(_) => {
            out.push(Action {
                label: "以管理员身份运行",
                kind: ActionKind::RunAsAdmin,
            });
            out.push(Action {
                label: "复制名字",
                kind: ActionKind::Copy,
            });
        }
        Target::File { is_dir, .. } => {
            out.push(Action {
                label: "预览",
                kind: ActionKind::Preview,
            });
            out.push(Action {
                label: "打开所在位置",
                kind: ActionKind::Reveal,
            });
            out.push(Action {
                label: "复制完整路径",
                kind: ActionKind::CopyPath,
            });
            out.push(Action {
                label: "复制文件名",
                kind: ActionKind::CopyName,
            });
            out.push(Action {
                label: "复制文件本身",
                kind: ActionKind::CopyFile,
            });
            if !*is_dir {
                out.push(Action {
                    label: "计算 SHA-256",
                    kind: ActionKind::HashFile,
                });
            }
            if *is_dir {
                out[0].label = "打开文件夹";
                out.push(Action {
                    label: "在终端中打开",
                    kind: ActionKind::OpenTerminal,
                });
            }
            if !*is_dir {
                out.push(Action {
                    label: "移到回收站",
                    kind: ActionKind::Recycle,
                });
            }
        }
        Target::FileSearch { .. } => {
            out[0].label = "进入本地搜索";
        }
        Target::FileSearchView { .. } => {
            out[0].label = "打开 Search Files";
        }
        Target::Setting { .. } => {
            out[0].label = "打开设置";
            out.push(Action {
                label: "复制设置链接",
                kind: ActionKind::Copy,
            });
        }
        Target::Bookmark { .. } => {
            out[0].label = "打开书签";
            out.push(Action {
                label: "复制链接",
                kind: ActionKind::Copy,
            });
        }
        Target::Window { .. } => {
            out[0].label = "切换到此窗口";
            out.push(Action {
                label: "结束进程",
                kind: ActionKind::KillProcess,
            });
            out.push(Action {
                label: "复制标题",
                kind: ActionKind::Copy,
            });
        }
        Target::Clip(_) => {
            out[0].label = "复制到剪贴板";
        }
        Target::Calc { .. } => {
            out[0].label = "复制结果";
        }
        Target::CalcPaper { .. } => {
            out[0].label = "在计算稿纸中打开";
        }
        Target::Translate { .. } => {
            out[0].label = "翻译";
        }
        Target::Tool(_) | Target::Plugin(_) => {}
    }
    out
}

/// 启动器运行时状态：各来源的索引与最近一次窗口快照。
pub struct Launcher {
    pub apps: AppIndex,
    pub bookmarks: BookmarkIndex,
    pub settings: SettingsIndex,
    pub clips: Clipboard,
    pub files: Finder,
    content: ContentSearch,
    pub windows: Vec<winx::WindowInfo>,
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
        let next = winx::list_windows();
        if next != self.windows {
            self.windows = next;
            true
        } else {
            false
        }
    }

    /// 生成结果列表。
    pub fn search(&self, raw: &str, store: &Store, now: u64, opts: SearchOptions) -> Vec<Hit> {
        let parsed = search::parse(raw);
        let query = parsed.text.as_str();
        if parsed.mode == Mode::Content {
            if !store.content_search || query.is_empty() {
                return Vec::new();
            }
            return self.content_hits(query, store, now);
        }
        let mut hits: Vec<(i32, Hit)> = Vec::new();
        let calc_hits = if matches!(parsed.mode, Mode::All | Mode::Calc) {
            calc_candidate_hits(query, parsed.mode, store)
        } else {
            Vec::new()
        };
        if parsed.mode == Mode::Calc {
            return calc_hits;
        }
        let translate_hit = if parsed.mode == Mode::All && !query.is_empty() {
            translate_hint_for(raw, store)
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
        let file_limit = if parsed.mode == Mode::Files {
            opts.file_limit.max(1)
        } else {
            12
        };

        if query.is_empty() {
            if want(Group::App) {
                hits.extend(self.empty_apps(store, now));
            }
            if want(Group::Command) {
                hits.extend(command_hits("", store, now, want_tools));
            }
            if want(Group::Window) {
                hits.extend(self.window_hits("", store, now));
            }
            if want(Group::Clip) {
                hits.extend(self.clip_hits("", store, now));
            }
            if want(Group::File) && parsed.mode == Mode::Files {
                hits.extend(Self::recent_file_hits(
                    store, now, file_kind, file_sort, file_limit,
                ));
            }
        } else {
            if want(Group::App) {
                hits.extend(self.app_hits(query, store, now));
            }
            if want(Group::Command) {
                hits.extend(command_hits(query, store, now, want_tools));
            }
            if want_settings {
                hits.extend(self.setting_hits(query, store, now));
            }
            if want(Group::Bookmark) {
                hits.extend(self.bookmark_hits(query, store, now));
            }
            if want(Group::Window) {
                hits.extend(self.window_hits(query, store, now));
            }
            if want(Group::Clip) {
                hits.extend(self.clip_hits(query, store, now));
            }
            if want(Group::File) {
                hits.extend(self.file_hits(query, store, now, file_kind, file_sort, file_limit));
            }
        }

        hits.sort_by(|a, b| {
            a.1.group
                .rank()
                .cmp(&b.1.group.rank())
                .then_with(|| b.0.cmp(&a.0))
        });
        let result_cap = if parsed.mode == Mode::Files {
            file_limit
        } else {
            search::MAX_RESULTS
        };
        let mut out = Vec::with_capacity(hits.len().min(result_cap));
        let mut per_group: [usize; Group::COUNT] = [0; Group::COUNT];
        for hit in calc_hits {
            if out.len() >= result_cap {
                break;
            }
            let slot = hit.group as usize;
            if parsed.mode == Mode::All && per_group[slot] >= hit.group.limit() {
                continue;
            }
            per_group[slot] += 1;
            out.push(hit);
        }
        for (_, hit) in hits {
            if out.len() >= result_cap {
                break;
            }
            let slot = hit.group as usize;
            if parsed.mode == Mode::All && per_group[slot] >= hit.group.limit() {
                continue;
            }
            per_group[slot] += 1;
            out.push(hit);
        }
        if let Some(hit) = translate_hit {
            out.push(hit);
        }
        out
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
                (app.name.as_str(), app.pinyin.as_ref(), 100),
                (app.source, None, 35),
            ];
            let Some(raw) = search::best_score(query, &fields) else {
                continue;
            };
            if from_path && raw < 700 {
                continue;
            }
            // 应用不做纯子序列匹配：否则搜 calc 会冒出 Epic Games Launcher 这类结果。
            // 前缀、子串、拼音全拼/首字母的分数都远高于 60，不受影响。
            if !from_path && raw < 60 && !app.name.to_lowercase().contains(query) {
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
        for window in &self.windows {
            let pin = search::pinyin_of(&window.title);
            let fields = [(window.title.as_str(), pin.as_ref(), 100)];
            let hit = Hit {
                id: format!("window:{}", window.hwnd),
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
            if let Some(base) = search::best_score(query, &fields) {
                let (count, last) = store.usage_of(&hit.id);
                out.push((base + search::frecency_bonus(count, last, now), hit));
            }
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
            let text = entry.search_text();
            let hit = Hit {
                id: format!("clip:{:x}", entry.hash),
                group: Group::Clip,
                icon: None,
                glyph: entry.glyph().to_string(),
                title: entry.preview(),
                subtitle: format!("剪贴板 · {}", entry.kind_label()),
                tag: None,
                target: Target::Clip(entry.hash),
            };
            if let Some(base) = search::best_score(query, &[(text.as_str(), None, 100)]) {
                let (count, last) = store.usage_of(&hit.id);
                out.push((base + search::frecency_bonus(count, last, now), hit));
            }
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

    fn file_hits(
        &self,
        query: &str,
        store: &Store,
        now: u64,
        kind: Option<FileKind>,
        sort: FileSort,
        limit: usize,
    ) -> Vec<(i32, Hit)> {
        let fq = FileQuery::parse(query, now);
        if fq.keywords.is_empty() && !fq.has_filters() {
            return Vec::new();
        }
        // 筛选、语法或排序会丢弃按相关度取的前 12 条，先把候选池放宽。
        let fetch = if kind.is_some() || fq.has_filters() {
            FILE_FILTER_CANDIDATE_LIMIT.max(limit * 2)
        } else if sort != FileSort::Relevance {
            FILE_CANDIDATE_LIMIT.max(limit * 2)
        } else {
            limit
        };
        let candidates = match fq.candidate_text() {
            Some(text) => self.files.search(&text, fetch),
            None => self.files.browse(FILE_BROWSE_LIMIT),
        };
        let mut cards: Vec<FileCard> = candidates
            .into_iter()
            .filter_map(|(file, base)| file_card(file, base, store, now, kind, &fq))
            .collect();
        // 先按相关度粗排；大小/修改时间排序只对前 80 个候选读 metadata 再精排，
        // 其余情况只在最后 12 条上读 metadata（≤1ms）。绝不全量 stat。
        sort_file_cards(&mut cards, FileSort::Relevance);
        let needs_meta_filter = fq.needs_metadata();
        let needs_stat_sort =
            matches!(sort, FileSort::Size | FileSort::Modified) || needs_meta_filter;
        if needs_stat_sort {
            let cap = if needs_meta_filter {
                FILE_SYNTAX_CANDIDATE_LIMIT
            } else {
                FILE_STAT_CANDIDATE_LIMIT.max(limit * 2)
            };
            cards.truncate(cap);
            for card in &mut cards {
                enrich_file_card(card);
            }
            if needs_meta_filter {
                cards.retain(|card| {
                    card.stat.is_some_and(|stat| {
                        fq.matches_metadata(stat.size, stat.modified, stat.is_dir)
                    })
                });
            }
            if matches!(sort, FileSort::Size | FileSort::Modified) {
                sort_file_cards(&mut cards, sort);
            }
        } else if sort == FileSort::Name {
            sort_file_cards(&mut cards, sort);
        }
        cards.truncate(limit);
        if !needs_stat_sort {
            for card in &mut cards {
                enrich_file_card(card);
            }
        }
        cards.into_iter().map(FileCard::into_pair).collect()
    }

    /// 空查询的「最近文件」：直接读 Store.recent 里 file: 前缀的 id。
    fn recent_file_hits(
        store: &Store,
        now: u64,
        kind: Option<FileKind>,
        sort: FileSort,
        limit: usize,
    ) -> Vec<(i32, Hit)> {
        let mut cards: Vec<FileCard> = Vec::new();
        for (index, (id, _)) in store.recent.iter().enumerate() {
            let Some(path_text) = id.strip_prefix("file:") else {
                continue;
            };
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
            let (count, last) = store.usage_of(&id);
            cards.push(FileCard {
                score: base + search::frecency_bonus(count, last, now),
                path,
                name,
                is_dir: stat.is_dir,
                kind: file_kind,
                stat: Some(stat),
            });
        }
        sort_file_cards(&mut cards, sort);
        cards.truncate(limit);
        cards.into_iter().map(FileCard::into_pair).collect()
    }

    /// 执行一个动作；返回给用户看的结果说明。
    pub fn run(&mut self, hit: &Hit, action: ActionKind) -> Result<String, String> {
        match (&hit.target, action) {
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
            (Target::Tool(index), _) => {
                let tool = TOOLS.get(*index).ok_or_else(|| "工具不存在".to_string())?;
                if crate::tools::launch(tool) {
                    Ok(format!("已打开 {}", tool.title))
                } else {
                    Err(format!("启动失败：{}", tool.title))
                }
            }
            (Target::Setting { uri, title }, ActionKind::Open) => {
                if winx::shell_execute(OsStr::new(uri), None, false) {
                    Ok(format!("已打开设置：{title}"))
                } else {
                    Err(format!("打不开设置页：{title}"))
                }
            }
            (Target::Setting { uri, .. }, _) => {
                if winx::set_clipboard_text(uri) {
                    Ok("已复制设置链接".to_string())
                } else {
                    Err("复制失败".to_string())
                }
            }
            (Target::Bookmark { url, title }, ActionKind::Open) => {
                if winx::shell_execute(OsStr::new(url), None, false) {
                    Ok(format!("已打开书签：{title}"))
                } else {
                    Err(format!("打不开书签：{title}"))
                }
            }
            (Target::Bookmark { url, .. }, _) => {
                if winx::set_clipboard_text(url) {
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
                if winx::kill_process(*pid) {
                    Ok(format!("已结束 {title}"))
                } else {
                    Err(format!("没有权限结束 {title}"))
                }
            }
            (Target::Window { hwnd, .. }, _) => {
                winx::activate_window(*hwnd);
                Ok(format!("已切换到 {}", hit.title))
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
                if winx::reveal_path(path.as_os_str()) {
                    Ok("已在资源管理器中打开".to_string())
                } else {
                    Err("打开失败".to_string())
                }
            }
            (Target::File { path, .. }, ActionKind::CopyPath) => {
                if winx::set_clipboard_text(&path.to_string_lossy()) {
                    Ok("已复制路径".to_string())
                } else {
                    Err("复制失败".to_string())
                }
            }
            (Target::File { path, .. }, ActionKind::CopyName) => {
                let name = path
                    .file_name()
                    .map(|name| name.to_string_lossy().to_string())
                    .unwrap_or_else(|| hit.title.clone());
                if winx::set_clipboard_text(&name) {
                    Ok(format!("已复制文件名：{name}"))
                } else {
                    Err("复制失败".to_string())
                }
            }
            (Target::File { path, .. }, ActionKind::CopyFile) => {
                if winx::set_clipboard_files(std::slice::from_ref(path)) {
                    Ok("已复制文件本身".to_string())
                } else {
                    Err("复制文件失败".to_string())
                }
            }
            (Target::File { path, .. }, ActionKind::HashFile) => match sha256_file(path) {
                Ok(hash) => {
                    if winx::set_clipboard_text(&hash) {
                        Ok(format!("已复制 SHA-256：{hash}"))
                    } else {
                        Err("摘要已算出，但复制失败".to_string())
                    }
                }
                Err(message) => Err(message),
            },
            (Target::File { path, .. }, ActionKind::OpenTerminal) => {
                match winx::open_terminal(path.as_os_str()) {
                    Ok(()) => Ok(format!("已在终端中打开 {}", path.to_string_lossy())),
                    Err(message) => Err(message),
                }
            }
            (Target::File { path, .. }, ActionKind::Recycle) => {
                if winx::recycle_path(path.as_os_str()) {
                    Ok(format!("已移到回收站：{}", path.to_string_lossy()))
                } else {
                    Err("移到回收站失败".to_string())
                }
            }
            (Target::File { .. }, ActionKind::Preview) => Err("预览由界面打开".to_string()),
            (Target::File { path, .. }, _) => {
                if winx::open_path(path.as_os_str()) {
                    Ok(format!("已打开 {}", path.to_string_lossy()))
                } else {
                    Err("打开失败".to_string())
                }
            }
            (Target::Calc { value }, _) => {
                if winx::set_clipboard_text(value) {
                    Ok(format!("已复制 {value}"))
                } else {
                    Err("复制失败".to_string())
                }
            }
            (Target::FileSearch { .. }, _) => Err("由主界面进入文件搜索".to_string()),
            (Target::FileSearchView { .. }, _) => Err("由主界面打开大视图".to_string()),
            (Target::Plugin(_), _) => Err("插件页由主界面打开".to_string()),
            (Target::CalcPaper { .. }, _) => Err("由主界面打开计算稿纸".to_string()),
            (Target::Translate { .. }, _) => Err("由主界面打开翻译页".to_string()),
        }
    }
}

const FILE_CANDIDATE_LIMIT: usize = 240;
/// 按类型筛选时会丢掉大部分候选，放宽到 1000 条再过滤，避免前 240 条全是文件夹导致「没结果」。
const FILE_FILTER_CANDIDATE_LIMIT: usize = 1000;
/// 大小/修改时间排序时，只对相关度前 40 个候选读 metadata 再精排。
const FILE_STAT_CANDIDATE_LIMIT: usize = 40;
/// 语法带 size:/modified: 时先给相关度前 300 条补 metadata 再过滤。
const FILE_SYNTAX_CANDIDATE_LIMIT: usize = 300;
/// 只有元数据条件、没有关键词时，均匀抽样索引的候选数。
const FILE_BROWSE_LIMIT: usize = 12_000;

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

fn file_card(
    file: crate::finder::FileEntry,
    base: i32,
    store: &Store,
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
    let id = format!("file:{}", file.path.to_string_lossy());
    let (count, last) = store.usage_of(&id);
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
        icon: None,
        glyph: kind.map_or("件", FileKind::glyph).to_string(),
        title: name.clone(),
        subtitle: parts.join(" · "),
        tag: Some(kind.map_or("文件", FileKind::label).to_string()),
        target: Target::File { path, is_dir },
    }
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

fn command_hits(query: &str, store: &Store, now: u64, include_tools: bool) -> Vec<(i32, Hit)> {
    let mut out = Vec::new();
    out.extend(file_search_alias_hits(query, store, now));
    out.extend(file_view_alias_hits(query, store, now));
    let plugin_pins = plugin_pinyin();
    if include_tools {
        let tool_pins = tool_pinyin();
        for (index, tool) in TOOLS.iter().enumerate() {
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
            if let Some(base) = score_tool(query, tool, tool_pins[index].as_ref()) {
                let (count, last) = store.usage_of(&hit.id);
                out.push((base + search::frecency_bonus(count, last, now), hit));
            }
        }
    }
    for (index, plugin) in PLUGINS.iter().enumerate() {
        if !store.plugin_enabled(plugin.id) {
            continue;
        }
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
        let fields = [
            (plugin.title, plugin_pins[index].as_ref(), 100),
            (plugin.desc, None, 70),
            (plugin.keywords, None, 60),
            (plugin.category, None, 50),
        ];
        if let Some(base) = search::best_score(query, &fields) {
            let (count, last) = store.usage_of(&hit.id);
            out.push((base + search::frecency_bonus(count, last, now), hit));
        }
    }
    out.sort_by_key(|a| std::cmp::Reverse(a.0));
    out
}

/// 「本地搜索」/「find」命令：按回车进入文件搜索模式（也可直接输入 ~）。
fn file_search_alias_hits(query: &str, store: &Store, now: u64) -> Vec<(i32, Hit)> {
    if query.is_empty() {
        return Vec::new();
    }
    let pin = search::pinyin_of("本地搜索");
    let fields = [
        ("本地搜索", pin.as_ref(), 100),
        ("文件搜索", None, 95),
        ("find", None, 100),
        ("local search", None, 85),
    ];
    let Some(base) = search::best_score(query, &fields) else {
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
    let pin = search::pinyin_of("文件大视图");
    let fields = [
        ("Search Files", None, 100),
        ("文件大视图", pin.as_ref(), 100),
        ("搜索文件", None, 95),
        ("文件列表", None, 90),
    ];
    let Some(base) = search::best_score(query, &fields) else {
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

fn app_hit(index: usize, app: &crate::apps::App) -> Hit {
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

/// 内置工具的拼音索引（按需生成一次）。
fn tool_pinyin() -> &'static [Option<search::Pinyin>] {
    static CACHE: std::sync::OnceLock<Vec<Option<search::Pinyin>>> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| {
        TOOLS
            .iter()
            .map(|tool| search::pinyin_of(tool.title))
            .collect()
    })
}

/// 内置插件的拼音索引（按需生成一次）。
fn plugin_pinyin() -> &'static [Option<search::Pinyin>] {
    static CACHE: std::sync::OnceLock<Vec<Option<search::Pinyin>>> = std::sync::OnceLock::new();
    CACHE.get_or_init(|| {
        PLUGINS
            .iter()
            .map(|plugin| search::pinyin_of(plugin.title))
            .collect()
    })
}

fn score_tool(query: &str, tool: &crate::tools::Tool, pin: Option<&search::Pinyin>) -> Option<i32> {
    let fields = [
        (tool.title, pin, 100),
        (tool.desc, None, 70),
        (tool.keywords, None, 60),
        (tool.category, None, 50),
    ];
    search::best_score(query, &fields)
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
pub(crate) fn calc_candidate_hits(query: &str, mode: Mode, store: &Store) -> Vec<Hit> {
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
        if !store.plugin_enabled("math-evaluator") {
            return Vec::new();
        }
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
fn translate_hint_for(query: &str, store: &Store) -> Option<Hit> {
    if !store.plugin_enabled("translate") {
        return None;
    }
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
    fn empty_file_query_uses_recent_file_ids() {
        let dir = std::env::temp_dir().join(format!("rt-recent-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("最近报告.txt");
        std::fs::write(&path, "x").unwrap();
        let mut store = Store::empty();
        store.record(&format!("file:{}", path.to_string_lossy()), 1_800_000_000);
        let hits = Launcher::recent_file_hits(&store, 1_800_000_000, None, FileSort::Relevance, 12);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].1.title, "最近报告.txt");
        assert_eq!(hits[0].1.tag.as_deref(), Some("文档"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn translate_hint_respects_rules_and_aliases() {
        let mut store = Store::empty();
        let hit = translate_hint_for("Good Morning", &store).expect("mixed case hit");
        assert_eq!(hit.title, "翻译「Good Morning」");
        assert!(matches!(
            hit.target,
            Target::Translate { ref text } if text == "Good Morning"
        ));
        assert!(translate_hint_for("你好", &store).is_some());
        assert!(translate_hint_for("Привет", &store).is_none());
        assert!(translate_hint_for("1234 !?", &store).is_none());
        assert!(translate_hint_for("translate", &store).is_none());
        assert!(translate_hint_for("fanyi", &store).is_none());
        assert!(translate_hint_for("翻译", &store).is_none());

        let long = "a".repeat(30);
        let hit = translate_hint_for(&long, &store).expect("long hit");
        assert!(hit.title.starts_with("翻译「") && hit.title.ends_with("…」"));
        assert!(matches!(hit.target, Target::Translate { .. }));
        assert_eq!(actions(&hit)[0].label, "翻译");

        store.set_plugin_enabled("translate", false);
        assert!(translate_hint_for("Hello world", &store).is_none());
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
        let mut store = Store::empty();
        assert_eq!(Group::Calc.limit(), 3);

        // 数字列表 → sum + average
        let list = calc_candidate_hits("1 2 3", Mode::All, &store);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].id, "calc:sum");
        assert_eq!(list[0].glyph, "Σ");
        assert_eq!(list[0].title, "6");
        assert!(list[0].subtitle.contains("和 · 3 个数"));
        assert_eq!(list[1].id, "calc:average");
        assert_eq!(list[1].glyph, "x̄");
        assert_eq!(list[1].title, "2");
        assert!(list[1].subtitle.contains("平均数 · 3 个数"));

        let grouped = calc_candidate_hits("1,000 2,000", Mode::All, &store);
        assert_eq!(grouped.len(), 2);
        assert_eq!(grouped[0].title, "3000");
        assert_eq!(grouped[1].title, "1500");

        // 含非法 token → 不产 list
        assert!(calc_candidate_hits("1 2abc", Mode::All, &store).is_empty());

        // 单个数字 → CalcPaper seed
        let seed_hits = calc_candidate_hits("1,234", Mode::All, &store);
        assert_eq!(seed_hits.len(), 1);
        assert_eq!(seed_hits[0].id, "calc-paper:number");
        assert_eq!(seed_hits[0].glyph, "稿");
        assert!(matches!(
            seed_hits[0].target,
            Target::CalcPaper { ref seed } if seed == "1234"
        ));
        assert_eq!(actions(&seed_hits[0])[0].label, "在计算稿纸中打开");

        // 禁用 math-evaluator 后不产 seed
        store.set_plugin_enabled("math-evaluator", false);
        assert!(calc_candidate_hits("1234", Mode::All, &store).is_empty());
        store.set_plugin_enabled("math-evaluator", true);

        // 表达式走原 calc
        let expr = calc_candidate_hits("1+2", Mode::All, &store);
        assert_eq!(expr.len(), 1);
        assert_eq!(expr[0].id, "calc");
        assert_eq!(expr[0].title, "3");

        // Mode::Calc（= 前缀）：=1 2 不产 list；=123 直接出结果
        assert!(calc_candidate_hits("1 2", Mode::Calc, &store).is_empty());
        let eq_num = calc_candidate_hits("123", Mode::Calc, &store);
        assert_eq!(eq_num.len(), 1);
        assert_eq!(eq_num[0].id, "calc");
        assert_eq!(eq_num[0].title, "123");
    }
}
