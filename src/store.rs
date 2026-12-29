//! 收藏、最近使用与设置的本地持久化（`%APPDATA%\rutools\state.tsv`，一行一条，未知标签向后兼容忽略）。
//!
//! `item-id` 同时覆盖工具与插件，因此收藏与最近使用不会因条目顺序调整而失效。

use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

/// 内置插件在快捷启动列表中的 URI 前缀（与文件路径共存在 `quick\t<name>\t<path>` 记录中）。
pub const QUICK_PLUGIN_PREFIX: &str = "rutools://plugin/";

/// 商店 / UWP 应用在快捷启动列表中的 URI 前缀（后接 AUMID）。
pub const QUICK_APP_PREFIX: &str = "rutools://app/";

/// 快捷启动条目：用户拖入或添加的快捷方式 / 应用 / 路径 / 内置插件 URI。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct QuickLaunchEntry {
    pub name: String,
    pub path: String,
}

impl QuickLaunchEntry {
    /// 若该条目指向内置插件，返回插件 id；否则返回 `None`。
    pub fn plugin_id(&self) -> Option<&str> {
        quick_plugin_id(&self.path)
    }
}

/// 构造内置插件的快捷启动路径 URI。
pub fn quick_plugin_path(plugin_id: &str) -> String {
    format!("{QUICK_PLUGIN_PREFIX}{}", clean_tsv_field(plugin_id))
}

/// 从快捷启动路径中提取内置插件 id；非内置插件 URI 返回 `None`。
pub fn quick_plugin_id(path: &str) -> Option<&str> {
    path.strip_prefix(QUICK_PLUGIN_PREFIX)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

/// 构造商店 / UWP 应用的快捷启动路径 URI。
pub fn quick_app_path(aumid: &str) -> String {
    format!("{QUICK_APP_PREFIX}{}", clean_tsv_field(aumid))
}

/// 从快捷启动路径中提取商店 / UWP 应用的 AUMID；非应用 URI 返回 `None`。
pub fn quick_app_id(path: &str) -> Option<&str> {
    path.strip_prefix(QUICK_APP_PREFIX)
        .map(str::trim)
        .filter(|s| !s.is_empty())
}

fn clean_tsv_field(value: &str) -> String {
    value.trim().replace(['\t', '\r', '\n'], "")
}

/// 从路径提取默认显示名：文件优先去扩展名，目录取目录名。
pub fn default_quick_name(path: &Path) -> String {
    let raw = if !path.is_dir() {
        path.file_stem()
            .or_else(|| path.file_name())
            .map(|s| s.to_string_lossy().into_owned())
    } else {
        path.file_name().map(|s| s.to_string_lossy().into_owned())
    };
    raw.map(|s| clean_tsv_field(&s))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| clean_tsv_field(&path.to_string_lossy()))
}

/// 最近使用最多保留的条数。
const MAX_RECENT: usize = 8;
/// 使用统计最多保存的条目数。
const MAX_USAGE: usize = 500;

/// 常规设置里的关闭行为。默认保留托盘图标，并在关闭窗口时收进托盘。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Toggles {
    pub tray: bool,
    pub confirm_exit: bool,
    pub minimize_to_tray: bool,
}

impl Default for Toggles {
    fn default() -> Self {
        Self {
            tray: true,
            confirm_exit: false,
            minimize_to_tray: true,
        }
    }
}

/// 文件搜索的扫描设置：范围、排除规则与是否包含隐藏项。
///
/// scopes 为空表示全部固定磁盘；每项可以是盘符或目录。
/// excludes 是大小写不敏感的 glob（文件名或完整路径）。
/// AppData、node_modules、.git、.pnpm-store、.bun、target、dist、build、
/// $Recycle.Bin、System Volume Information、__pycache__、.cargo、.rustup、
/// .gradle、.nuget、site-packages、go\pkg\mod 等系统与开发缓存目录始终排除。
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct FileSettings {
    pub scopes: Vec<String>,
    pub excludes: Vec<String>,
    pub include_hidden: bool,
    pub index_hard_drives: bool,
    pub prefer_everything: bool,
}

/// 默认更新加速代理前缀。
pub const DEFAULT_UPDATE_PROXY: &str = "https://gh-proxy.com/";
pub const UPDATE_CHANNEL_STABLE: &str = "stable";
pub const UPDATE_CHANNEL_BETA: &str = "beta";
pub const UPDATE_ROUTE_AUTO: &str = "auto";
pub const UPDATE_ROUTE_DIRECT: &str = "direct";
pub const UPDATE_ROUTE_PROXY: &str = "proxy";

/// 应用内更新设置：通道、线路、代理与提示偏好。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UpdateSettings {
    pub auto_check: bool,
    pub show_post_update_notes: bool,
    /// `stable` 或 `beta`。
    pub channel: String,
    /// `auto`、`direct` 或 `proxy`。
    pub route: String,
    /// 加在 GitHub Release URL 前的 https 前缀。
    pub proxy: String,
    /// 用户选择「此版本不再提醒」的版本号。
    pub dismissed_version: String,
}

impl Default for UpdateSettings {
    fn default() -> Self {
        Self {
            auto_check: true,
            show_post_update_notes: true,
            channel: UPDATE_CHANNEL_STABLE.to_string(),
            route: UPDATE_ROUTE_AUTO.to_string(),
            proxy: DEFAULT_UPDATE_PROXY.to_string(),
            dismissed_version: String::new(),
        }
    }
}

fn normalize_update_channel(raw: &str) -> String {
    if raw.eq_ignore_ascii_case(UPDATE_CHANNEL_BETA) {
        UPDATE_CHANNEL_BETA.to_string()
    } else {
        UPDATE_CHANNEL_STABLE.to_string()
    }
}

fn normalize_update_route(raw: &str) -> String {
    match raw.trim().to_ascii_lowercase().as_str() {
        UPDATE_ROUTE_DIRECT => UPDATE_ROUTE_DIRECT.to_string(),
        UPDATE_ROUTE_PROXY => UPDATE_ROUTE_PROXY.to_string(),
        _ => UPDATE_ROUTE_AUTO.to_string(),
    }
}

/// 翻译插件设置：优先级覆盖、禁用源、首次提示确认与可选端点/模型。
/// API key 不存这里（由 DPAPI 加密存入独立 `.bin` 文件）。
#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct TranslateSettings {
    pub priorities: Vec<(String, i32)>,
    pub disabled: Vec<String>,
    pub notice_seen: bool,
    pub deepl_url: String,
    pub openai_url: String,
    pub openai_model: String,
}

/// 全局唤醒热键默认组合（Alt+Space）。
pub const DEFAULT_SUMMON: &str = "alt-space";
pub const DEFAULT_FOCUS_SEARCH: &str = "mod-f";
pub const DEFAULT_OPEN_SETTINGS: &str = "mod-,";
pub const DEFAULT_PALETTE: &str = "mod-k";
/// 全局热键呼出悬浮条。
pub const SUMMON_PALETTE: &str = "palette";
/// 全局热键呼出主工作台。
pub const SUMMON_WORKBENCH: &str = "workbench";

/// 可配置快捷键与快捷键相关开关。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Keymap {
    /// 全局唤醒热键；空表示关闭全局唤醒。
    pub summon: String,
    /// `palette` 或 `workbench`。
    pub summon_mode: String,
    pub focus_search: String,
    pub open_settings: String,
    /// 主界面里打开悬浮条的快捷键。
    pub palette: String,
    /// 全屏游戏 / 演示时暂停全局唤醒。
    pub fullscreen_guard: bool,
}

impl Default for Keymap {
    fn default() -> Self {
        Self {
            summon: DEFAULT_SUMMON.to_string(),
            summon_mode: SUMMON_PALETTE.to_string(),
            focus_search: DEFAULT_FOCUS_SEARCH.to_string(),
            open_settings: DEFAULT_OPEN_SETTINGS.to_string(),
            palette: DEFAULT_PALETTE.to_string(),
            fullscreen_guard: true,
        }
    }
}

impl Keymap {
    fn set(&mut self, name: &str, value: &str) {
        match name {
            "summon" => self.summon = value.to_string(),
            "summon_mode" => {
                self.summon_mode = if value == SUMMON_WORKBENCH {
                    SUMMON_WORKBENCH.to_string()
                } else {
                    SUMMON_PALETTE.to_string()
                };
            }
            "focus_search" => self.focus_search = value.to_string(),
            "open_settings" => self.open_settings = value.to_string(),
            "palette" => self.palette = value.to_string(),
            _ => {}
        }
    }

    fn reset_common(&mut self) {
        self.focus_search = DEFAULT_FOCUS_SEARCH.to_string();
        self.open_settings = DEFAULT_OPEN_SETTINGS.to_string();
        self.palette = DEFAULT_PALETTE.to_string();
    }

    fn reset_all(&mut self) {
        *self = Self::default();
    }

    fn render(&self, out: &mut String) {
        out.push_str(&format!(
            "key\tsummon\t{}\nkey\tsummon_mode\t{}\nkey\tfocus_search\t{}\nkey\topen_settings\t{}\nkey\tpalette\t{}\n",
            self.summon, self.summon_mode, self.focus_search, self.open_settings, self.palette
        ));
    }
}

pub struct Store {
    pub favorites: Vec<String>,
    pub recent: Vec<(String, u64)>,
    /// 条目的累计使用次数与最近一次使用时间，用于 frecency 排序。
    pub usage: Vec<(String, u32, u64)>,
    /// 当前主题 id，空表示使用默认主题。
    pub theme: String,
    /// 界面字号档位下标：0 小、1 标准、2 大。
    pub font_scale: usize,
    /// 主工作台上次调整后的逻辑尺寸（宽, 高）；`None` 表示使用默认尺寸。
    pub main_size: Option<(u32, u32)>,
    pub toggles: Toggles,
    pub keys: Keymap,
    /// 文件搜索的扫描范围、排除规则和隐藏项开关。
    pub file: FileSettings,
    /// 是否启用 Windows Search 内容搜索（默认关闭）。
    pub content_search: bool,
    /// 翻译源优先级、启用状态、首次提示与自定义 DeepL 端点。
    pub translate: TranslateSettings,
    /// 应用内更新偏好与线路设置。
    pub update: UpdateSettings,
    /// 用户拖入或添加的快捷启动条目。
    pub quick_launch: Vec<QuickLaunchEntry>,
    path: Option<PathBuf>,
}

impl Store {
    pub fn load() -> Self {
        let path = state_path();
        let mut store = match path.as_ref().and_then(|p| fs::read_to_string(p).ok()) {
            Some(text) => Self::parse(&text),
            None => Self::empty(),
        };
        store.path = path;
        store
    }

    pub(crate) fn empty() -> Self {
        Self {
            favorites: Vec::new(),
            recent: Vec::new(),
            usage: Vec::new(),
            theme: String::new(),
            font_scale: crate::theme::DEFAULT_FONT_SCALE,
            main_size: None,
            toggles: Toggles::default(),
            keys: Keymap::default(),
            file: FileSettings::default(),
            content_search: false,
            translate: TranslateSettings::default(),
            update: UpdateSettings::default(),
            quick_launch: Vec::new(),
            path: None,
        }
    }

    /// 解析状态文件；空行、坏行与重复条目直接跳过，不让旧数据阻断启动。
    fn parse(text: &str) -> Self {
        let mut store = Self::empty();
        for line in text.lines() {
            let mut fields = line.split('\t');
            match fields.next() {
                Some("fav") => {
                    if let Some(id) = fields.next().filter(|s| !s.is_empty())
                        && !store.favorites.iter().any(|x| x == id)
                    {
                        store.favorites.push(id.to_string());
                    }
                }
                Some("recent") => {
                    let id = fields.next().filter(|s| !s.is_empty());
                    let ts = fields.next().and_then(|s| s.parse::<u64>().ok());
                    if let (Some(id), Some(ts)) = (id, ts) {
                        let duplicate = store.recent.iter().any(|(x, _)| x == id);
                        if !duplicate && store.recent.len() < MAX_RECENT {
                            store.recent.push((id.to_string(), ts));
                        }
                    }
                }
                Some("use") => {
                    let id = fields.next().filter(|s| !s.is_empty());
                    let count = fields.next().and_then(|s| s.parse::<u32>().ok());
                    let ts = fields.next().and_then(|s| s.parse::<u64>().ok());
                    if let (Some(id), Some(count), Some(ts)) = (id, count, ts)
                        && !store.usage.iter().any(|(x, _, _)| x == id)
                        && store.usage.len() < MAX_USAGE
                    {
                        store.usage.push((id.to_string(), count, ts));
                    }
                }
                Some("theme") => {
                    if let Some(id) = fields.next().filter(|s| !s.is_empty()) {
                        store.theme = id.to_string();
                    }
                }
                Some("accent") => {}
                Some("font") => {
                    if let Some(index) = fields.next().and_then(|s| s.parse::<usize>().ok()) {
                        store.font_scale = index.min(crate::theme::FONT_BANDS.len() - 1);
                    }
                }
                Some("main_size") => {
                    let w = fields.next().and_then(|s| s.parse::<u32>().ok());
                    let h = fields.next().and_then(|s| s.parse::<u32>().ok());
                    if let (Some(w), Some(h)) = (w, h)
                        && w > 0
                        && h > 0
                    {
                        store.main_size = Some((w, h));
                    }
                }
                Some("pref") => {
                    let key = fields.next();
                    let on = matches!(fields.next(), Some("1" | "on" | "true"));
                    match key {
                        Some("tray") => store.toggles.tray = on,
                        Some("confirm_exit") => store.toggles.confirm_exit = on,
                        Some("minimize_to_tray") => store.toggles.minimize_to_tray = on,
                        Some("fullscreen_guard") => store.keys.fullscreen_guard = on,
                        Some("file_hidden") => store.file.include_hidden = on,
                        Some("file_hdd") => store.file.index_hard_drives = on,
                        Some("file_everything") => store.file.prefer_everything = on,
                        Some("file_appdata") => {}
                        Some("content_search") => store.content_search = on,
                        Some("update_auto") => store.update.auto_check = on,
                        Some("update_post_notes") => store.update.show_post_update_notes = on,
                        _ => {}
                    }
                }
                Some("file_scope") => {
                    if let Some(scope) = fields.next().filter(|s| !s.trim().is_empty())
                        && !store.file.scopes.iter().any(|x| x == scope)
                    {
                        store.file.scopes.push(scope.to_string());
                    }
                }
                Some("file_exclude") => {
                    if let Some(pattern) = fields.next().filter(|s| !s.trim().is_empty())
                        && !store.file.excludes.iter().any(|x| x == pattern)
                    {
                        store.file.excludes.push(pattern.to_string());
                    }
                }
                Some("key") => {
                    if let Some(name) = fields.next() {
                        store.keys.set(name, fields.next().unwrap_or(""));
                    }
                }
                Some("disabled") => {}
                Some("tr_priority") => {
                    let id = fields.next().filter(|s| !s.is_empty());
                    let prio = fields.next().and_then(|s| s.parse::<i32>().ok());
                    if let (Some(id), Some(prio)) = (id, prio) {
                        if let Some((_, existing)) = store
                            .translate
                            .priorities
                            .iter_mut()
                            .find(|(existing_id, _)| existing_id == id)
                        {
                            *existing = prio;
                        } else {
                            store.translate.priorities.push((id.to_string(), prio));
                        }
                    }
                }
                Some("tr_disabled") => {
                    if let Some(id) = fields.next().filter(|s| !s.is_empty())
                        && !store.translate.disabled.iter().any(|x| x == id)
                    {
                        store.translate.disabled.push(id.to_string());
                    }
                }
                Some("tr_notice") => {
                    store.translate.notice_seen =
                        matches!(fields.next(), Some("1" | "on" | "true"));
                }
                Some("tr_deepl_url") => {
                    if let Some(url) = fields.next().map(str::trim).filter(|s| !s.is_empty()) {
                        store.translate.deepl_url = url.to_string();
                    }
                }
                Some("tr_openai_url") => {
                    if let Some(url) = fields.next().map(str::trim).filter(|s| !s.is_empty()) {
                        store.translate.openai_url = url.to_string();
                    }
                }
                Some("tr_openai_model") => {
                    if let Some(model) = fields.next().map(str::trim).filter(|s| !s.is_empty()) {
                        store.translate.openai_model = model.to_string();
                    }
                }
                Some("update_channel") => {
                    if let Some(channel) = fields.next() {
                        store.update.channel = normalize_update_channel(channel.trim());
                    }
                }
                Some("update_route") => {
                    if let Some(route) = fields.next() {
                        store.update.route = normalize_update_route(route);
                    }
                }
                Some("update_proxy") => {
                    let proxy = fields.next().map(clean_tsv_field).unwrap_or_default();
                    if !proxy.is_empty() {
                        store.update.proxy = proxy;
                    }
                }
                Some("update_dismissed") => {
                    store.update.dismissed_version =
                        fields.next().map(clean_tsv_field).unwrap_or_default();
                }
                Some("quick") => {
                    let raw_name = fields.next().map(clean_tsv_field).unwrap_or_default();
                    let raw_path = fields.next().map(clean_tsv_field).unwrap_or_default();
                    if !raw_path.is_empty()
                        && !store
                            .quick_launch
                            .iter()
                            .any(|e| e.path.eq_ignore_ascii_case(&raw_path))
                    {
                        let name = if raw_name.is_empty() {
                            default_quick_name(Path::new(&raw_path))
                        } else {
                            raw_name
                        };
                        store.quick_launch.push(QuickLaunchEntry {
                            name,
                            path: raw_path,
                        });
                    }
                }
                _ => {}
            }
        }
        store
    }

    fn render(&self) -> String {
        let mut out = String::from("# rutools state v1\n");
        for id in &self.favorites {
            out.push_str("fav\t");
            out.push_str(id);
            out.push('\n');
        }
        for (id, ts) in &self.recent {
            out.push_str(&format!("recent\t{id}\t{ts}\n"));
        }
        for (id, count, ts) in &self.usage {
            out.push_str(&format!("use\t{id}\t{count}\t{ts}\n"));
        }
        if !self.theme.is_empty() {
            out.push_str("theme\t");
            out.push_str(&self.theme);
            out.push('\n');
        }
        out.push_str(&format!("font\t{}\n", self.font_scale));
        if let Some((w, h)) = self.main_size
            && w > 0
            && h > 0
        {
            out.push_str(&format!("main_size\t{w}\t{h}\n"));
        }
        self.keys.render(&mut out);
        out.push_str(&format!(
            "pref\ttray\t{}\npref\tconfirm_exit\t{}\npref\tminimize_to_tray\t{}\npref\tfullscreen_guard\t{}\n",
            u8::from(self.toggles.tray),
            u8::from(self.toggles.confirm_exit),
            u8::from(self.toggles.minimize_to_tray),
            u8::from(self.keys.fullscreen_guard),
        ));
        out.push_str(&format!(
            "pref\tfile_hidden\t{}\npref\tfile_hdd\t{}\npref\tfile_everything\t{}\n",
            u8::from(self.file.include_hidden),
            u8::from(self.file.index_hard_drives),
            u8::from(self.file.prefer_everything),
        ));
        out.push_str(&format!(
            "pref\tcontent_search\t{}\n",
            u8::from(self.content_search)
        ));
        for scope in &self.file.scopes {
            let cleaned = scope.trim().replace(['\t', '\r', '\n'], "");
            if !cleaned.is_empty() {
                out.push_str(&format!("file_scope\t{cleaned}\n"));
            }
        }
        for pattern in &self.file.excludes {
            let cleaned = pattern.trim().replace(['\t', '\r', '\n'], "");
            if !cleaned.is_empty() {
                out.push_str(&format!("file_exclude\t{cleaned}\n"));
            }
        }
        for (id, prio) in &self.translate.priorities {
            out.push_str(&format!("tr_priority\t{id}\t{prio}\n"));
        }
        for id in &self.translate.disabled {
            out.push_str(&format!("tr_disabled\t{id}\n"));
        }
        if self.translate.notice_seen {
            out.push_str("tr_notice\t1\n");
        }
        let deepl_url = self
            .translate
            .deepl_url
            .trim()
            .replace(['\t', '\r', '\n'], "");
        if !deepl_url.is_empty() {
            out.push_str(&format!("tr_deepl_url\t{deepl_url}\n"));
        }
        let openai_url = self
            .translate
            .openai_url
            .trim()
            .replace(['\t', '\r', '\n'], "");
        if !openai_url.is_empty() {
            out.push_str(&format!("tr_openai_url\t{openai_url}\n"));
        }
        let openai_model = self
            .translate
            .openai_model
            .trim()
            .replace(['\t', '\r', '\n'], "");
        if !openai_model.is_empty() {
            out.push_str(&format!("tr_openai_model\t{openai_model}\n"));
        }
        out.push_str(&format!(
            "pref\tupdate_auto\t{}\npref\tupdate_post_notes\t{}\n",
            u8::from(self.update.auto_check),
            u8::from(self.update.show_post_update_notes),
        ));
        let update_channel = normalize_update_channel(&self.update.channel);
        let update_route = normalize_update_route(&self.update.route);
        let update_proxy = clean_tsv_field(&self.update.proxy);
        let update_proxy = if update_proxy.is_empty() {
            DEFAULT_UPDATE_PROXY
        } else {
            update_proxy.as_str()
        };
        let update_dismissed = clean_tsv_field(&self.update.dismissed_version);
        out.push_str(&format!(
            "update_channel\t{update_channel}\nupdate_route\t{update_route}\nupdate_proxy\t{update_proxy}\n"
        ));
        if !update_dismissed.is_empty() {
            out.push_str(&format!("update_dismissed\t{update_dismissed}\n"));
        }
        for entry in &self.quick_launch {
            let path = clean_tsv_field(&entry.path);
            if path.is_empty() {
                continue;
            }
            let name = clean_tsv_field(&entry.name);
            let name = if name.is_empty() {
                default_quick_name(Path::new(&path))
            } else {
                name
            };
            out.push_str(&format!("quick\t{name}\t{path}\n"));
        }
        out
    }

    pub fn is_favorite(&self, id: &str) -> bool {
        self.favorites.iter().any(|x| x == id)
    }

    pub fn toggle_favorite(&mut self, id: &str) {
        if let Some(pos) = self.favorites.iter().position(|x| x == id) {
            self.favorites.remove(pos);
        } else {
            self.favorites.push(id.to_string());
        }
        self.save();
    }

    /// 记录一次打开/启动：同一 id 只保留最新一条，新的排最前，最多 8 条。
    pub fn record(&mut self, id: &str, now: u64) {
        self.recent.retain(|(x, _)| x != id);
        self.recent.insert(0, (id.to_string(), now));
        self.recent.truncate(MAX_RECENT);
        self.bump_usage(id, now);
        self.save();
    }

    /// 累加一次使用：次数加一、刷新时间，并按最近使用排序截断。
    pub fn bump_usage(&mut self, id: &str, now: u64) {
        if let Some(entry) = self.usage.iter_mut().find(|(x, _, _)| x == id) {
            entry.1 = entry.1.saturating_add(1).min(9999);
            entry.2 = now;
        } else {
            self.usage.push((id.to_string(), 1, now));
        }
        self.usage.sort_by_key(|a| std::cmp::Reverse(a.2));
        self.usage.truncate(MAX_USAGE);
    }

    /// 查询条目的使用次数与最近使用时间。
    pub fn usage_of(&self, id: &str) -> (u32, u64) {
        self.usage
            .iter()
            .find(|(x, _, _)| x == id)
            .map(|(_, count, ts)| (*count, *ts))
            .unwrap_or((0, 0))
    }

    /// 最近使用的条目 id（按 frecency 权重降序，最多 `limit` 条）。
    pub fn recent_ids(&self, now: u64, limit: usize) -> Vec<String> {
        let mut scored: Vec<(String, f32)> = self
            .usage
            .iter()
            .map(|(id, count, ts)| (id.clone(), crate::search::frecency(*count, *ts, now)))
            .collect();
        scored.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
        scored.into_iter().take(limit).map(|(id, _)| id).collect()
    }

    /// 切换主题并立即写盘；id 不变时不重复写。
    pub fn set_theme(&mut self, id: &str) {
        if self.theme == id {
            return;
        }
        self.theme = id.to_string();
        self.save();
    }

    /// 保存托盘、退出确认与最小化到托盘三个开关。
    pub fn set_toggles(&mut self, toggles: Toggles) {
        if self.toggles == toggles {
            return;
        }
        self.toggles = toggles;
        self.save();
    }

    /// 保存一个可配置快捷键；空值表示停用该项。
    pub fn set_key(&mut self, name: &str, value: &str) {
        let before = self.keys.clone();
        self.keys.set(name, value);
        if self.keys != before {
            self.save();
        }
    }

    /// 切换界面字号档位并立即写盘；越界按最后一档处理。
    pub fn set_font_scale(&mut self, index: usize) {
        let index = index.min(crate::theme::FONT_BANDS.len() - 1);
        if self.font_scale == index {
            return;
        }
        self.font_scale = index;
        self.save();
    }

    /// 记录主工作台上次调整后的逻辑尺寸并写盘；忽略零尺寸或未变化的值。
    pub fn set_main_size(&mut self, size: (u32, u32)) {
        if size.0 == 0 || size.1 == 0 || self.main_size == Some(size) {
            return;
        }
        self.main_size = Some(size);
        self.save();
    }

    pub fn set_fullscreen_guard(&mut self, on: bool) {
        if self.keys.fullscreen_guard == on {
            return;
        }
        self.keys.fullscreen_guard = on;
        self.save();
    }

    /// 常用快捷键恢复默认：聚焦搜索 / 动作面板 / 打开设置。
    pub fn reset_common_keys(&mut self) {
        self.keys.reset_common();
        self.save();
    }

    /// 所有快捷键恢复默认：含全局唤醒、呼出形态与免打扰。
    pub fn reset_all_keys(&mut self) {
        self.keys.reset_all();
        self.save();
    }

    /// 保存文件搜索扫描设置；调用方负责提示用户重建索引。
    pub fn set_file_settings(&mut self, settings: FileSettings) {
        if self.file == settings {
            return;
        }
        self.file = settings;
        self.save();
    }

    pub fn set_content_search(&mut self, enabled: bool) {
        if self.content_search == enabled {
            return;
        }
        self.content_search = enabled;
        self.save();
    }

    /// 保存翻译源设置并立即写盘。
    pub fn set_translate_settings(&mut self, settings: TranslateSettings) {
        if self.translate == settings {
            return;
        }
        self.translate = settings;
        self.save();
    }

    /// 更新首次使用提示已读状态并立即写盘。
    pub fn set_translate_notice_seen(&mut self, seen: bool) {
        if self.translate.notice_seen == seen {
            return;
        }
        self.translate.notice_seen = seen;
        self.save();
    }

    /// 保存应用内更新设置并立即写盘。
    pub fn set_update_settings(&mut self, mut settings: UpdateSettings) {
        settings.channel = normalize_update_channel(&settings.channel);
        settings.route = normalize_update_route(&settings.route);
        settings.proxy = clean_tsv_field(&settings.proxy);
        if settings.proxy.is_empty() {
            settings.proxy = DEFAULT_UPDATE_PROXY.to_string();
        }
        settings.dismissed_version = clean_tsv_field(&settings.dismissed_version);
        if self.update == settings {
            return;
        }
        self.update = settings;
        self.save();
    }

    /// 记录用户选择「此版本不再提醒」的版本号。
    pub fn set_update_dismissed(&mut self, version: &str) {
        let cleaned = clean_tsv_field(version);
        if self.update.dismissed_version == cleaned {
            return;
        }
        self.update.dismissed_version = cleaned;
        self.save();
    }

    /// 添加快捷启动条目（按路径大小写不敏感去重），返回实际新增数量。
    pub fn add_quick_launch(
        &mut self,
        entries: impl IntoIterator<Item = QuickLaunchEntry>,
    ) -> usize {
        let mut added = 0usize;
        for entry in entries {
            let path = clean_tsv_field(&entry.path);
            if path.is_empty()
                || self
                    .quick_launch
                    .iter()
                    .any(|e| e.path.eq_ignore_ascii_case(&path))
            {
                continue;
            }
            let name = clean_tsv_field(&entry.name);
            let name = if name.is_empty() {
                default_quick_name(Path::new(&path))
            } else {
                name
            };
            self.quick_launch.push(QuickLaunchEntry { name, path });
            added += 1;
        }
        if added > 0 {
            self.save();
        }
        added
    }

    /// 判断指定路径或内置插件 URI 是否已在快捷启动中（大小写不敏感）。
    pub fn has_quick_launch(&self, path: &str) -> bool {
        let target = clean_tsv_field(path);
        !target.is_empty()
            && self
                .quick_launch
                .iter()
                .any(|e| e.path.eq_ignore_ascii_case(&target))
    }

    /// 按路径（大小写不敏感）移除一个快捷启动条目。
    pub fn remove_quick_launch(&mut self, path: &str) -> bool {
        let target = clean_tsv_field(path);
        let before = self.quick_launch.len();
        self.quick_launch
            .retain(|e| !e.path.eq_ignore_ascii_case(&target));
        let removed = self.quick_launch.len() != before;
        if removed {
            self.save();
        }
        removed
    }

    /// 清空收藏与最近使用；主题与开关保留。
    pub fn clear_history(&mut self) {
        self.favorites.clear();
        self.recent.clear();
        self.usage.clear();
        self.save();
    }

    fn save(&self) {
        let Some(path) = &self.path else { return };
        if let Some(dir) = path.parent() {
            let _ = fs::create_dir_all(dir);
        }
        if let Err(e) = fs::write(path, self.render()) {
            eprintln!("state save failed: {e}");
        }
    }
}

pub fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn state_path() -> Option<PathBuf> {
    data_dir().map(|dir| dir.join("state.tsv"))
}

/// 本机数据目录：`%APPDATA%\rutools`。
pub fn data_dir() -> Option<PathBuf> {
    let base = std::env::var_os("APPDATA")?;
    Some(PathBuf::from(base).join("rutools"))
}

pub fn state_file() -> Option<PathBuf> {
    state_path()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample() -> Store {
        Store::parse(concat!(
            "# rutools state v1\n",
            "fav\tcalculator\n",
            "fav\tnotepad\n",
            "fav\tcalculator\n",
            "fav\t\n",
            "recent\tcmd\t1700000200\n",
            "recent\tcalculator\t1700000100\n",
            "recent\tcmd\t1700000000\n",
            "theme\tglass\n",
            "accent\tglacier\n",
            "key\tsummon\tmod-shift-space\n",
            "key\tsummon_mode\tworkbench\n",
            "key\tfocus_search\talt-f\n",
            "key\topen_settings\talt-,\n",
            "key\tpalette\talt-p\n",
            "pref\ttray\t0\n",
            "pref\tconfirm_exit\t1\n",
            "pref\tminimize_to_tray\t0\n",
            "pref\tfullscreen_guard\t0\n",
            "disabled\thosts\n",
            "disabled\thosts\n",
            "garbage\n",
        ))
    }

    #[test]
    fn parses_favorites_and_recent() {
        let s = sample();
        assert_eq!(s.favorites, vec!["calculator", "notepad"]);
        assert!(s.is_favorite("calculator"));
        assert!(!s.is_favorite("cmd"));
        assert_eq!(s.theme, "glass");
        assert_eq!(s.keys.summon, "mod-shift-space");
        assert_eq!(s.keys.summon_mode, SUMMON_WORKBENCH);
        assert_eq!(s.keys.focus_search, "alt-f");
        assert_eq!(s.keys.open_settings, "alt-,");
        assert_eq!(s.keys.palette, "alt-p");
        assert!(!s.keys.fullscreen_guard);
        assert_eq!(
            s.toggles,
            Toggles {
                tray: false,
                confirm_exit: true,
                minimize_to_tray: false
            }
        );
        assert_eq!(
            s.recent,
            vec![
                ("cmd".to_string(), 1_700_000_200),
                ("calculator".to_string(), 1_700_000_100)
            ]
        );
    }

    #[test]
    fn render_round_trips() {
        let s = sample();
        let rendered = s.render();
        assert!(!rendered.contains("disabled\t"));
        assert!(!rendered.contains("accent\t"));
        let again = Store::parse(&rendered);
        assert_eq!(again.favorites, s.favorites);
        assert_eq!(again.recent, s.recent);
        assert_eq!(again.theme, s.theme);
        assert_eq!(again.font_scale, s.font_scale);
        assert_eq!(again.toggles, s.toggles);
        assert_eq!(again.keys, s.keys);
    }

    #[test]
    fn keymap_defaults_and_empty_values() {
        let defaults = Store::empty();
        assert_eq!(defaults.keys.summon, DEFAULT_SUMMON);
        assert_eq!(defaults.keys.summon, "alt-space");
        assert_eq!(defaults.keys.summon_mode, SUMMON_PALETTE);
        assert_eq!(defaults.keys.focus_search, DEFAULT_FOCUS_SEARCH);
        assert_eq!(defaults.keys.open_settings, DEFAULT_OPEN_SETTINGS);
        assert_eq!(defaults.keys.palette, DEFAULT_PALETTE);
        assert!(defaults.keys.fullscreen_guard);

        let parsed = Store::parse(concat!(
            "key\tsummon\t\n",
            "key\tsummon_mode\tworkbench\n",
            "key\tfocus_search\talt-f\n",
            "key\topen_settings\t\n",
            "key\tpalette\talt-p\n",
            "pref\tfullscreen_guard\t0\n",
        ));
        assert!(parsed.keys.summon.is_empty());
        assert_eq!(parsed.keys.summon_mode, SUMMON_WORKBENCH);
        assert_eq!(parsed.keys.focus_search, "alt-f");
        assert!(parsed.keys.open_settings.is_empty());
        assert_eq!(parsed.keys.palette, "alt-p");
        assert!(!parsed.keys.fullscreen_guard);
        let text = parsed.render();
        assert!(text.contains("key\tsummon\t\n"));
        assert!(text.contains("key\topen_settings\t\n"));
        assert!(text.contains("pref\tfullscreen_guard\t0\n"));
    }

    #[test]
    fn resetting_common_keys_keeps_global_and_mode() {
        let mut s = Store::parse(concat!(
            "key\tsummon\tmod-shift-space\n",
            "key\tsummon_mode\tworkbench\n",
            "key\tfocus_search\talt-f\n",
            "key\topen_settings\talt-,\n",
            "key\tpalette\talt-p\n",
            "pref\tfullscreen_guard\t0\n",
        ));
        s.reset_common_keys();
        assert_eq!(s.keys.summon, "mod-shift-space");
        assert_eq!(s.keys.summon_mode, SUMMON_WORKBENCH);
        assert_eq!(s.keys.focus_search, DEFAULT_FOCUS_SEARCH);
        assert_eq!(s.keys.open_settings, DEFAULT_OPEN_SETTINGS);
        assert_eq!(s.keys.palette, DEFAULT_PALETTE);
        assert!(!s.keys.fullscreen_guard);

        s.reset_all_keys();
        assert_eq!(s.keys, Keymap::default());
        assert!(s.keys.fullscreen_guard);
    }

    #[test]
    fn theme_is_persisted_when_changed() {
        let mut s = Store::empty();
        assert!(s.theme.is_empty());
        s.set_theme("glass");
        assert_eq!(s.theme, "glass");
        let again = Store::parse(&s.render());
        assert_eq!(again.theme, "glass");
    }

    #[test]
    fn font_scale_defaults_and_persists() {
        let mut s = Store::empty();
        assert_eq!(s.font_scale, crate::theme::DEFAULT_FONT_SCALE);
        assert!(s.render().contains("font\t0\n"));

        s.set_font_scale(2);
        assert_eq!(s.font_scale, 2);
        assert!(s.render().contains("font\t2\n"));

        // 越界按最后一档处理；坏值保持默认。
        s.set_font_scale(9);
        assert_eq!(s.font_scale, 2);
        let parsed = Store::parse("font\t0\n");
        assert_eq!(parsed.font_scale, 0);
        assert_eq!(
            Store::parse("font\tnope\n").font_scale,
            crate::theme::DEFAULT_FONT_SCALE
        );
    }

    #[test]
    fn main_size_parses_round_trips_and_survives_clear_history() {
        let mut s = Store::empty();
        assert_eq!(s.main_size, None);
        assert!(!s.render().contains("main_size\t"));

        // 非法或零尺寸会被忽略。
        assert_eq!(Store::parse("main_size\t0\t600\n").main_size, None);
        assert_eq!(Store::parse("main_size\t900\t0\n").main_size, None);
        assert_eq!(Store::parse("main_size\tabc\t600\n").main_size, None);
        assert_eq!(Store::parse("main_size\t900\n").main_size, None);

        s.set_main_size((0, 600));
        assert_eq!(s.main_size, None);

        s.set_main_size((1180, 760));
        assert_eq!(s.main_size, Some((1180, 760)));
        let rendered = s.render();
        assert!(rendered.contains("main_size\t1180\t760\n"));
        assert_eq!(Store::parse(&rendered).main_size, Some((1180, 760)));

        // 清除使用记录应保留窗口尺寸。
        s.toggle_favorite("hosts");
        s.clear_history();
        assert!(s.favorites.is_empty());
        assert_eq!(s.main_size, Some((1180, 760)));
    }

    #[test]
    fn settings_default_to_tray_and_no_overrides() {
        let s = Store::empty();
        assert_eq!(
            s.toggles,
            Toggles {
                tray: true,
                confirm_exit: false,
                minimize_to_tray: true
            }
        );
    }

    #[test]
    fn toggles_are_persisted() {
        let mut s = Store::empty();
        s.set_toggles(Toggles {
            tray: false,
            confirm_exit: true,
            minimize_to_tray: false,
        });

        let again = Store::parse(&s.render());
        assert!(!again.toggles.tray);
        assert!(again.toggles.confirm_exit);
        assert!(!again.toggles.minimize_to_tray);
    }

    #[test]
    fn clearing_history_keeps_settings() {
        let mut s = sample();
        s.clear_history();
        assert!(s.favorites.is_empty());
        assert!(s.recent.is_empty());
        assert_eq!(s.theme, "glass");
    }

    #[test]
    fn toggle_favorite_is_stable() {
        let mut s = Store::empty();
        s.toggle_favorite("notepad");
        s.toggle_favorite("calculator");
        assert_eq!(s.favorites, vec!["notepad", "calculator"]);
        s.toggle_favorite("notepad");
        assert_eq!(s.favorites, vec!["calculator"]);
        assert!(!s.is_favorite("notepad"));
    }

    #[test]
    fn record_dedupes_and_caps() {
        let mut s = Store::empty();
        for i in 0..10 {
            s.record(&format!("item-{i}"), i as u64);
        }
        assert_eq!(s.recent.len(), MAX_RECENT);
        assert_eq!(s.recent[0], ("item-9".to_string(), 9));
        s.record("item-2", 100);
        assert_eq!(s.recent.len(), MAX_RECENT);
        assert_eq!(s.recent[0], ("item-2".to_string(), 100));
        assert_eq!(s.recent.iter().filter(|(id, _)| id == "item-2").count(), 1);
    }

    #[test]
    fn file_settings_round_trip() {
        let text = concat!(
            "pref\tfile_hidden\t1\n",
            "pref\tfile_hdd\t1\n",
            "pref\tfile_everything\t1\n",
            "pref\tfile_appdata\t1\n",
            "pref\tcontent_search\t1\n",
            "file_scope\tC:\\\\\n",
            "file_scope\tD:\\\\\n",
            "file_scope\tC:\\\\\n",
            "file_exclude\t*.tmp\n",
            "file_exclude\tnode_modules\n",
        );
        let mut s = Store::parse(text);
        assert!(s.file.include_hidden);
        assert!(s.file.index_hard_drives);
        assert!(s.file.prefer_everything);
        assert!(s.content_search);
        assert_eq!(s.file.scopes, vec!["C:\\\\", "D:\\\\"]);
        assert_eq!(s.file.excludes, vec!["*.tmp", "node_modules"]);
        let again = Store::parse(&s.render());
        assert_eq!(again.file, s.file);

        // 序列化必须清洗制表符和换行，防止破坏 state.tsv 结构。
        s.file.scopes.push("D:\\资料\t坏\n行".to_string());
        s.file.excludes.push("*.bak\r\n\t".to_string());
        let rendered = s.render();
        assert!(!rendered.contains("坏\n行"));
        let reparsed = Store::parse(&rendered);
        assert!(reparsed.file.scopes.iter().any(|x| x == "D:\\资料坏行"));
        assert!(reparsed.file.excludes.iter().any(|x| x == "*.bak"));
    }

    #[test]
    fn translate_settings_round_trip() {
        let text = concat!(
            "tr_priority\tedge-web\t80\n",
            "tr_priority\tgoogle-web\t120\n",
            "tr_priority\tedge-web\t95\n",
            "tr_priority\tbad\tnot-a-num\n",
            "tr_disabled\tmymemory\n",
            "tr_disabled\tmymemory\n",
            "tr_notice\t1\n",
            "tr_deepl_url\thttps://api.deepl.com/v2/translate\n",
            "tr_openai_url\thttps://api.deepseek.com/v1\n",
            "tr_openai_model\tdeepseek-chat\n",
        );
        let s = Store::parse(text);
        assert_eq!(
            s.translate.priorities,
            vec![
                ("edge-web".to_string(), 95),
                ("google-web".to_string(), 120)
            ]
        );
        assert_eq!(s.translate.disabled, vec!["mymemory".to_string()]);
        assert!(s.translate.notice_seen);
        assert_eq!(s.translate.deepl_url, "https://api.deepl.com/v2/translate");
        assert_eq!(s.translate.openai_url, "https://api.deepseek.com/v1");
        assert_eq!(s.translate.openai_model, "deepseek-chat");

        let rendered = s.render();
        let again = Store::parse(&rendered);
        assert_eq!(again.translate, s.translate);
        assert!(!rendered.contains("DeepL-Auth-Key"));
        assert!(!rendered.contains("tr_key"));
    }

    #[test]
    fn quick_launch_parses_dedupes_and_round_trips() {
        let text = concat!(
            "fav\tcalculator\n",
            "quick\tVS Code\tC:\\Apps\\VSCode.lnk\n",
            "quick\tvscode-dup\tc:\\apps\\vscode.lnk\n",
            "quick\t\tD:\\Tools\\demo.exe\n",
            "quick\tEmptyPath\t\n",
        );
        let mut s = Store::parse(text);
        assert_eq!(s.quick_launch.len(), 2);
        assert_eq!(s.quick_launch[0].name, "VS Code");
        assert_eq!(s.quick_launch[0].path, "C:\\Apps\\VSCode.lnk");
        assert_eq!(s.quick_launch[1].name, "demo");
        assert_eq!(s.quick_launch[1].path, "D:\\Tools\\demo.exe");

        // add 去重与名称兜底
        let added = s.add_quick_launch([
            QuickLaunchEntry {
                name: "Dup".to_string(),
                path: "c:\\apps\\vscode.lnk".to_string(),
            },
            QuickLaunchEntry {
                name: "记事本\t".to_string(),
                path: "C:\\Windows\\notepad.exe\n".to_string(),
            },
        ]);
        assert_eq!(added, 1);
        assert_eq!(s.quick_launch.len(), 3);
        assert_eq!(s.quick_launch[2].name, "记事本");
        assert_eq!(s.quick_launch[2].path, "C:\\Windows\\notepad.exe");

        // 渲染往返
        let rendered = s.render();
        let again = Store::parse(&rendered);
        assert_eq!(again.quick_launch, s.quick_launch);

        // clear_history 不应清空快捷启动
        s.clear_history();
        assert_eq!(s.quick_launch.len(), 3);

        // 移除支持大小写不敏感
        assert!(s.remove_quick_launch("c:\\apps\\vscode.lnk"));
        assert!(!s.remove_quick_launch("C:\\Apps\\VSCode.lnk"));
        assert_eq!(s.quick_launch.len(), 2);
    }

    #[test]
    fn quick_launch_supports_builtin_plugin_uris() {
        let hosts_uri = quick_plugin_path("hosts");
        let calc_uri = quick_plugin_path(" math-evaluator\t\n");
        assert_eq!(hosts_uri, "rutools://plugin/hosts");
        assert_eq!(calc_uri, "rutools://plugin/math-evaluator");
        assert_eq!(quick_plugin_id(&hosts_uri), Some("hosts"));
        assert_eq!(quick_plugin_id(&calc_uri), Some("math-evaluator"));
        assert_eq!(quick_plugin_id("rutools://plugin/  "), None);
        assert_eq!(quick_plugin_id("C:\\Apps\\demo.exe"), None);

        let mut s = Store::empty();
        assert!(!s.has_quick_launch(&hosts_uri));
        let added = s.add_quick_launch([
            QuickLaunchEntry {
                name: "Hosts 管理".to_string(),
                path: hosts_uri.clone(),
            },
            QuickLaunchEntry {
                name: "Hosts 重复".to_string(),
                path: "RUTOOLS://PLUGIN/HOSTS".to_string(),
            },
            QuickLaunchEntry {
                name: "计算稿纸".to_string(),
                path: calc_uri.clone(),
            },
        ]);
        assert_eq!(added, 2);
        assert!(s.has_quick_launch(&hosts_uri));
        assert!(s.has_quick_launch("rutools://plugin/HOSTS"));
        assert_eq!(s.quick_launch[0].plugin_id(), Some("hosts"));
        assert_eq!(s.quick_launch[1].plugin_id(), Some("math-evaluator"));

        // 渲染与解析往返
        let rendered = s.render();
        assert!(rendered.contains("quick\tHosts 管理\trutools://plugin/hosts\n"));
        let again = Store::parse(&rendered);
        assert_eq!(again.quick_launch, s.quick_launch);

        // 移除
        assert!(s.remove_quick_launch(&hosts_uri));
        assert!(!s.has_quick_launch(&hosts_uri));
        assert!(s.has_quick_launch(&calc_uri));
    }

    #[test]
    fn quick_launch_supports_store_app_uris() {
        let aumid = "Microsoft.WindowsCalculator_8wekyb3d8bbwe!App";
        let uri = quick_app_path(aumid);
        assert_eq!(uri, format!("rutools://app/{aumid}"));
        assert_eq!(quick_app_id(&uri), Some(aumid));
        assert_eq!(quick_app_id("rutools://app/  "), None);
        assert_eq!(quick_app_id("C:\\Apps\\demo.exe"), None);

        let mut s = Store::empty();
        let added = s.add_quick_launch([QuickLaunchEntry {
            name: "计算器".to_string(),
            path: uri.clone(),
        }]);
        assert_eq!(added, 1);
        assert!(s.has_quick_launch(&uri));
        assert_eq!(quick_app_id(&s.quick_launch[0].path), Some(aumid));

        let again = Store::parse(&s.render());
        assert_eq!(again.quick_launch, s.quick_launch);
        assert!(s.remove_quick_launch(&uri));
        assert!(!s.has_quick_launch(&uri));
    }

    #[test]
    fn update_settings_defaults_and_round_trip() {
        let defaults = Store::empty();
        assert_eq!(defaults.update, UpdateSettings::default());
        assert!(defaults.update.auto_check);
        assert!(defaults.update.show_post_update_notes);
        assert_eq!(defaults.update.channel, UPDATE_CHANNEL_STABLE);
        assert_eq!(defaults.update.route, UPDATE_ROUTE_AUTO);
        assert_eq!(defaults.update.proxy, DEFAULT_UPDATE_PROXY);
        assert!(defaults.update.dismissed_version.is_empty());

        let parsed = Store::parse(concat!(
            "pref\tupdate_auto\t0\n",
            "pref\tupdate_post_notes\t0\n",
            "update_channel\tbeta\n",
            "update_route\tproxy\n",
            "update_proxy\thttps://ghfast.top/\n",
            "update_dismissed\t0.2.0-beta.1\n",
        ));
        assert!(!parsed.update.auto_check);
        assert!(!parsed.update.show_post_update_notes);
        assert_eq!(parsed.update.channel, UPDATE_CHANNEL_BETA);
        assert_eq!(parsed.update.route, UPDATE_ROUTE_PROXY);
        assert_eq!(parsed.update.proxy, "https://ghfast.top/");
        assert_eq!(parsed.update.dismissed_version, "0.2.0-beta.1");

        let again = Store::parse(&parsed.render());
        assert_eq!(again.update, parsed.update);

        // 非法枚举值回落默认，避免手改配置阻断启动。
        let fallback = Store::parse("update_channel\tnightly\nupdate_route\tunknown\n");
        assert_eq!(fallback.update.channel, UPDATE_CHANNEL_STABLE);
        assert_eq!(fallback.update.route, UPDATE_ROUTE_AUTO);
    }
}
