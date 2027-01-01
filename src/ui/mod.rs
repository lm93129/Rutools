//! 桌面 UI 根模块：共享应用状态、窗口与快捷键控制、主循环入口与公共绘制组件。

pub mod about;
mod file_view;
mod icons;
pub mod items;
mod palette;
mod plugin_icons;
pub mod preview;
mod quick_launch;
pub mod settings;
mod update_dialog;
mod workbench;

use std::sync::Arc;

use cpui::{
    App, AppControl, Bitmap, Color, Container, CursorIcon, IconName, Key, KeyCode, Options,
    Response, Shortcut, Side, Ui, Window,
};
use cpui_desktop::{
    Acquired, Error as DesktopError, Event as DesktopEvent, GlobalShortcuts, SingleInstance, Tray,
    TrayEvent, TrayItem, TrayMenu,
};

use crate::plugins::{
    self, PLUGINS, math::calc::CalculatorState, media::color::ColorState, media::qr::QrState,
    network::hosts::HostsState,
};
use crate::search::launcher::{Hit, Launcher};
use crate::search::{finder, launcher};
use crate::store::{self, Store};
use crate::theme::{self, Tokens, font_px};
use crate::updater::state::{JustUpdated, UpdatePhase};
use crate::updater::{self, UpdateManager};
use items::Item;

/// 启动参数标记（由开机自启或更新助手重启时传入）。
#[derive(Clone, Copy, Debug, Default)]
pub struct LaunchFlags {
    pub updated: bool,
    pub start_hidden: bool,
}

/// 侧栏：矢量图标、名称、对应分类。分类顺序与 plugins::CATEGORIES 保持一致。
const NAV: [(IconName, &str, Option<&str>); 12] = [
    (IconName::Home, "主页", None),
    (IconName::Zap, "快捷启动", None),
    (
        icons::category_icon(plugins::category::CRYPTO),
        "加密安全",
        Some(plugins::category::CRYPTO),
    ),
    (
        icons::category_icon(plugins::category::CONVERTER),
        "格式转换",
        Some(plugins::category::CONVERTER),
    ),
    (
        icons::category_icon(plugins::category::WEB),
        "Web 开发",
        Some(plugins::category::WEB),
    ),
    (
        icons::category_icon(plugins::category::MEDIA),
        "图像媒体",
        Some(plugins::category::MEDIA),
    ),
    (
        icons::category_icon(plugins::category::DEV),
        "开发工具",
        Some(plugins::category::DEV),
    ),
    (
        icons::category_icon(plugins::category::NETWORK),
        "网络工具",
        Some(plugins::category::NETWORK),
    ),
    (
        icons::category_icon(plugins::category::MATH),
        "数学计算",
        Some(plugins::category::MATH),
    ),
    (
        icons::category_icon(plugins::category::MEASUREMENT),
        "测量计时",
        Some(plugins::category::MEASUREMENT),
    ),
    (
        icons::category_icon(plugins::category::TEXT),
        "文本处理",
        Some(plugins::category::TEXT),
    ),
    (
        icons::category_icon(plugins::category::DATA),
        "数据校验",
        Some(plugins::category::DATA),
    ),
];

const MAIN_SIZE: (f32, f32) = (900.0, 600.0);
const MAIN_MIN_SIZE: (f32, f32) = (720.0, 480.0);
const MAIN_MAX_STORED_SIZE: (f32, f32) = (7680.0, 4320.0);
/// 主工作台在显示器可用区域里的落点：0.5 就是正中。
const MAIN_TOP: f32 = 0.5;
const PALETTE_W: f32 = 726.0;
/// 空查询时收起为单行紧凑搜索条（面板内边距 12 + 行内边距 16 + 输入框高度）。
const PALETTE_COMPACT_H: f32 = 64.0;
const PALETTE_EXPANDED_H: f32 = 456.0;
/// 悬浮条在显示器可用区域里的落点：按展开高度算顶部位置，输入展开时不跳动。
const PALETTE_TOP: f32 = 0.40;

/// 文件类型筛选的显示顺序；下标 0 是「全部」，1.. 对应 FileKind::ALL。
const FILE_FILTER_LABELS: [&str; 8] = [
    "全部",
    "文档",
    "图片",
    "视频",
    "音频",
    "压缩包",
    "代码",
    "文件夹",
];

fn file_kind_at(index: usize) -> Option<finder::FileKind> {
    if index == 0 {
        None
    } else {
        finder::FileKind::ALL.get(index - 1).copied()
    }
}

fn palette_window() -> Window {
    Window::named("palette")
}

fn palette_options(height: f32) -> Options {
    theme::ui_font(
        Options::new("rutools 悬浮条")
            .size(PALETTE_W as u32, height as u32)
            .decorations(false)
            .transparent(true)
            .always_on_top(true)
            .skip_taskbar(true)
            .resizable(false)
            .visible(true),
    )
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum View {
    Home,
    QuickLaunch,
    Category(&'static str),
    Plugin(usize),
    FileSearch,
    Settings,
    About,
}

impl View {
    fn auto_collapses_sidebar(self) -> bool {
        matches!(self, View::Plugin(_) | View::FileSearch)
    }
}

/// 侧栏展开/收起状态。
///
/// 导航页（主页、快捷启动、分类、设置、关于等）默认展示，并记住用户的手动切换；
/// 搜索时以及打开插件页或 Search Files 视图时默认收起以拓展显示区域，期间仍可手动展开或收起。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SidebarState {
    /// 当前是否展示侧栏。
    open: bool,
    /// 非沉浸、非搜索态下的侧栏偏好状态（默认展开）。
    nav_open: bool,
    /// 当前是否处于工作台搜索态。
    searching: bool,
}

impl SidebarState {
    fn new() -> Self {
        Self {
            open: true,
            nav_open: true,
            searching: false,
        }
    }

    fn toggle(&mut self, view: View) {
        self.open = !self.open;
        if !self.searching && !view.auto_collapses_sidebar() {
            self.nav_open = self.open;
        }
    }

    fn on_view_change(&mut self, from: View, to: View) {
        if to.auto_collapses_sidebar() {
            self.open = false;
        } else if from.auto_collapses_sidebar() {
            if self.searching {
                // 搜索期间不强行展开侧栏，保持当前状态。
            } else if self.open {
                self.nav_open = true;
            } else {
                self.open = self.nav_open;
            }
        }
    }

    fn on_search_change(&mut self, active: bool, view: View) {
        if active == self.searching {
            return;
        }
        self.searching = active;
        if active {
            self.open = false;
        } else if !view.auto_collapses_sidebar() {
            if self.open {
                self.nav_open = true;
            } else {
                self.open = self.nav_open;
            }
        } else {
            self.open = false;
        }
    }
}

/// 设置页正在录制的快捷键目标。
#[derive(Clone, Copy, PartialEq, Eq)]
enum Capture {
    Summon,
    FocusSearch,
    OpenSettings,
    Palette,
}

impl Capture {
    fn title(self) -> &'static str {
        match self {
            Capture::Summon => "全局唤醒快捷键",
            Capture::FocusSearch => "聚焦搜索",
            Capture::OpenSettings => "打开设置",
            Capture::Palette => "动作面板",
        }
    }

    fn key_name(self) -> &'static str {
        match self {
            Capture::Summon => "summon",
            Capture::FocusSearch => "focus_search",
            Capture::OpenSettings => "open_settings",
            Capture::Palette => "palette",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct SearchCacheKey {
    surface: u8,
    query: String,
    file_kind: usize,
    file_sort: finder::FileSort,
    file_limit: usize,
    hits_version: u64,
    content_search: bool,
}

/// 虚拟列表行描述符（仅在结果变更时构建，每帧渲染 O(1)）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ResultRow {
    Header(String),
    Hit(usize),
    Footer(String),
}

fn file_header_label(meta: launcher::FileSearchMeta) -> String {
    if meta.loaded == 0 {
        return "文件".to_string();
    }
    match meta.total {
        Some(total) if total > meta.loaded => {
            format!("文件（已加载 {} / 共 {total} 项）", meta.loaded)
        }
        Some(total) => format!("文件（共 {total} 项）"),
        None if meta.has_more => format!("文件（已加载 {} 项…）", meta.loaded),
        None => format!("文件（共 {} 项）", meta.loaded),
    }
}

pub(super) fn build_result_rows(
    hits: &[Hit],
    show_headers: bool,
    meta: launcher::FileSearchMeta,
    loading_more: bool,
) -> Vec<ResultRow> {
    let mut rows = Vec::with_capacity(hits.len() + 4);
    let mut last_group: Option<launcher::Group> = None;
    let mut seen_file_header = false;
    let has_file_hit = hits.iter().any(|h| h.group == launcher::Group::File);
    for (pos, hit) in hits.iter().enumerate() {
        if show_headers && last_group != Some(hit.group) {
            last_group = Some(hit.group);
            let title = if hit.group == launcher::Group::File {
                if !seen_file_header {
                    seen_file_header = true;
                    file_header_label(meta)
                } else {
                    "更多文件".to_string()
                }
            } else {
                hit.group.label().to_string()
            };
            rows.push(ResultRow::Header(title));
        }
        rows.push(ResultRow::Hit(pos));
    }
    if has_file_hit && (meta.loaded > 0 || loading_more) {
        let footer = if loading_more {
            "正在加载更多文件…".to_string()
        } else if meta.has_more {
            match meta.total {
                Some(total) => format!(
                    "已加载 {} / 共 {total} 个文件 · 继续向下滚动自动加载",
                    meta.loaded
                ),
                None => format!("已加载 {} 个文件 · 继续向下滚动自动加载", meta.loaded),
            }
        } else {
            format!(
                "已展示全部 {} 个匹配文件",
                meta.total.unwrap_or(meta.loaded)
            )
        };
        rows.push(ResultRow::Footer(footer));
    }
    rows
}

pub(super) fn row_index_of_hit(rows: &[ResultRow], hit_pos: usize) -> usize {
    rows.iter()
        .position(|r| matches!(r, ResultRow::Hit(p) if *p == hit_pos))
        .unwrap_or(0)
}

pub(super) fn result_count_label(
    n: usize,
    meta: launcher::FileSearchMeta,
    loading_more: bool,
) -> String {
    if let Some(total) = meta.total
        && total > meta.loaded
    {
        let more = if loading_more {
            " · 加载更多…"
        } else {
            ""
        };
        return format!("已加载 {} / 共 {total} 个文件{more}", meta.loaded);
    }
    if meta.has_more {
        let more = if loading_more {
            " · 加载更多…"
        } else {
            ""
        };
        return format!("已加载 {} 个文件{more}", meta.loaded);
    }
    format!("{n} 个结果")
}

pub(super) fn next_file_limit(current: usize) -> usize {
    let step = if current < 500 {
        100
    } else if current < 2_000 {
        200
    } else {
        500
    };
    current.saturating_add(step)
}

pub(super) fn should_load_more_from_metrics(
    metrics: Option<cpui::ScrollMetrics>,
    selected_near_end: bool,
) -> bool {
    if selected_near_end {
        return true;
    }
    metrics.is_some_and(|m| {
        (m.max_offset() > 0.0 && m.max_offset() - m.offset < 280.0)
            || (m.max_offset() <= 0.0 && m.viewport > 0.0)
    })
}

struct CachedSearch {
    key: SearchCacheKey,
    hits: Arc<Vec<Hit>>,
    rows: Arc<Vec<ResultRow>>,
    file_meta: launcher::FileSearchMeta,
    file_loading_more: bool,
    file_pending: bool,
    query_ms: f32,
    cached_at: std::time::Instant,
}

struct State {
    view: View,
    /// 左侧导航栏的展开/收起状态。
    sidebar: SidebarState,
    /// 当前主题在 `theme::THEMES` 中的下标。
    theme: usize,
    /// 设置页当前分页：0 常规与外观、1 快捷键、2 隐私与权限、3 工具与存储。
    settings_tab: usize,
    /// 开机启动项是否已登记；启动时从注册表读取，切换开关后同步。
    autostart: bool,
    /// 全局热键是否注册成功。
    hotkey_ok: bool,
    /// 正在录制快捷键的目标；录制时只绘制覆盖层。
    capture: Option<Capture>,
    /// 录制失败原因（组合键被占用、缺少修饰键等）。
    capture_error: Option<String>,
    /// 关闭窗口时正在等待退出确认。
    quit_ask: bool,
    /// 隐私页请求清除使用记录。
    clear_ask: bool,
    /// 已经决定退出，等 update 阶段关闭应用。
    quit_requested: bool,
    tab: usize,
    selected: usize,
    search: String,
    query: String,
    palette_reset: bool,
    hide_main: bool,
    last_launch: Option<String>,
    store: Store,
    hosts: HostsState,
    calc: CalculatorState,
    qr: QrState,
    color: ColorState,
    /// 新式工具页面：按插件下标懒加载，只有打开过的工具才创建状态。
    pages: Vec<Option<Box<dyn plugins::Page>>>,
    shortcuts: GlobalShortcuts,
    instance: Option<SingleInstance>,
    tray: Option<Tray>,
    tray_tried: bool,
    /// 应用内更新管理器与相关界面状态。
    updater: UpdateManager,
    update_dialog: Option<update_dialog::DialogMode>,
    post_update_pending: Option<JustUpdated>,
    /// 手动检查更新等待结束的 baseline 计数及是否在结束后自动弹窗。
    manual_check_wait: Option<(u64, bool)>,
    /// 当前已写入托盘菜单/Tooltip 的就绪版本号（避免每帧重复 set_menu）。
    tray_update_version: Option<String>,
    /// 本次运行已向用户提示过的新版本号（防止重复 Toast）。
    announced_update_version: Option<String>,
    /// 用户点击「重启并更新」后，交给 `update` 阶段释放单实例锁并启动助手。
    pending_apply_update: bool,
    /// 以隐藏模式启动后，待首轮托盘初始化完毕检查是否托盘与热键均不可用，若均不可用则兜底显示主窗口。
    start_hidden_fallback_check: bool,
    /// 主窗下一次绘制时重新居中（只在它从隐藏恢复时置位）。
    place_main: bool,
    /// 悬浮条下一次绘制时重新摆到中间偏上（同上）。
    place_palette: bool,
    /// 主窗当前是否可见。CPUI 不提供可见性查询，这里按我们自己的显示 / 隐藏调用记账。
    main_visible: bool,
    /// 透明主窗采用工作区尺寸/位置模拟最大化（避开 Win32 SW_MAXIMIZE 的 8px 外溢导致
    /// cpui-render 的 Layered::present 跳过提交）。
    main_size: (f32, f32),
    main_maximized: bool,
    main_restore_pos: Option<(f32, f32)>,
    main_restore_size: Option<(f32, f32)>,
    main_maximized_size: Option<(f32, f32)>,
    main_maximize_pending: Option<(f32, f32)>,
    main_size_dirty_at: Option<std::time::Instant>,
    /// 悬浮条当前是否可见：按需创建，启动时为 false。
    palette_visible: bool,
    /// 悬浮条当前逻辑高度，用于在紧凑单条与展开列表之间按需 resize。
    palette_height: f32,
    /// 待在 `update` 中处理的窗口切换请求（确保工作台与悬浮条始终互斥）。
    want_palette: bool,
    want_main: bool,
    close_palette: bool,
    palette_restore_focus: bool,
    /// 应用 / 剪贴板 / 文件 / 窗口的统一检索。
    launcher: Launcher,
    /// 后台可覆盖文件搜索器：防止文件扫描与 metadata 阻塞 UI 主线程。
    file_search: launcher::AsyncFileSearch,
    /// 剪贴板图片缩略图缓存（按 hash 缓存，避免每帧读盘解码 `.dib`）。
    clip_thumbs: std::collections::HashMap<u64, Option<Bitmap>>,
    /// 各搜索界面最近一次的文件模式结果，异步搜索中暂留显示避免闪烁为空。
    last_file_hits: [Option<Arc<Vec<Hit>>>; 3],
    last_file_rows: [Option<Arc<Vec<ResultRow>>>; 3],
    /// 各搜索面的分页状态：0=工作台，1=悬浮条，2=Search Files 大视图。
    file_page_key: [Option<(String, usize, finder::FileSort)>; 3],
    file_page_limit: [usize; 3],
    file_meta: [launcher::FileSearchMeta; 3],
    file_loading_more: [bool; 3],
    reset_list_scroll: [bool; 3],
    scroll_selected_into_view: [bool; 3],
    /// 索引版本：应用、剪贴板、文件、设置或使用记录有更新时自增，用来让结果缓存失效。
    hits_version: u64,
    /// 搜索结果缓存：避免鼠标移动或重绘时每帧重跑检索与数百次 metadata 查询。
    search_cache: Option<CachedSearch>,
    /// 动作面板是否展开，以及当前选中的动作。
    action_panel: bool,
    action_index: usize,
    /// 搜索结果右键菜单当前是否展开（用于阻止 `ui.take_key` 抢占菜单按键）。
    context_menu_open: bool,
    /// 唤起前的前台窗口，关闭时还回去。
    focus_return: Option<isize>,
    /// 热键触发到首帧的耗时（毫秒）。
    summon_at: Option<std::time::Instant>,
    summon_ms: f32,
    /// 最近一次搜索耗时（毫秒）。
    query_ms: f32,
    /// 启动时热键注册失败是否已提示过。
    hotkey_warned: bool,
    /// 拖到窗口上的文件。
    dropped: Vec<std::path::PathBuf>,
    /// 快捷启动条目图标缓存（按小写路径索引）。
    quick_icons: std::collections::HashMap<String, Option<Bitmap>>,
    /// 文件模式下的类型筛选下标：0=全部，1..7 对应 FileKind::ALL。
    file_kind: usize,
    /// 文件模式下的排序方式。
    file_sort: finder::FileSort,
    /// 搜索结果是否已进入结果态：↑/↓ 或点击结果行后，Space 才归预览使用。
    result_focus: bool,
    /// 搜索结果在当前窗口内的预览会话（文本、图片、信息卡）。
    inline_preview: preview::InlinePreview,
    /// 等待确认移入回收站的文件路径。
    recycle_ask: Option<std::path::PathBuf>,
    /// 当前可用的上下文目录（前台资源管理器或剪贴板里的文件夹）。
    context_dir: Option<std::path::PathBuf>,
    /// 上下文来源说明：资源管理器 / 剪贴板。
    context_source: &'static str,
    /// 后台采集前台资源管理器目录的序号与接收通道，避免唤起时阻塞。
    context_seq: u64,
    context_rx: Option<std::sync::mpsc::Receiver<(u64, Option<std::path::PathBuf>)>>,
    /// 后台计算文件 SHA-256 的接收通道。
    hash_rx: Option<std::sync::mpsc::Receiver<(String, Result<String, String>)>>,
    /// 后台任务完成后待展示的一条 toast 提示。
    pending_toast: Option<String>,
    /// 文件多选集合（按路径）与 Shift 范围选择的锚点下标。
    file_selection: std::collections::BTreeSet<std::path::PathBuf>,
    file_anchor: usize,
    /// Search Files 大视图的查询与选中项。
    file_view_query: String,
    file_view_selected: usize,
    /// 待预填到翻译页并自动翻译的文本（仅消费一次）。
    pending_translate: Option<String>,
    /// 待预填到计算稿纸的纯数字 seed（仅消费一次）。
    pending_calc_seed: Option<String>,
}

/// 搜索结果与动作列表选项之间的纵向间距（逻辑像素），避免相邻行视觉粘连。
pub(super) const OPTION_ROW_GAP: f32 = 3.0;

/// 选项行悬停底色：亮色使用极淡墨色叠加避免经黑插值发灰，深色使用微透蓝白高光。
fn option_hover_bg(t: &Tokens) -> Color {
    if t.dark {
        Color::hex(0xD2E4FF).alpha(0.08)
    } else {
        t.text.alpha(0.05)
    }
}

/// 为结果行或动作行应用选中/悬停背景：未选中态不设全透明底色，防止 `Color::mix` 过渡发灰。
pub(super) fn apply_option_row_bg<'u, 'a>(
    row: Container<'u, 'a>,
    active: bool,
    selected_multi: bool,
    t: &Tokens,
) -> Container<'u, 'a> {
    if active {
        let base = row.bg(t.selected);
        if t.dark {
            base.border(1.0, t.glass_border)
        } else {
            base
        }
    } else if selected_multi {
        row.bg(t.selected.alpha(t.selected.a * 0.75))
            .hover(|s| s.bg(t.selected))
    } else {
        row.hover(|s| s.bg(option_hover_bg(t)))
    }
}

/// 一条统一搜索结果：矢量图标盒（或缩略图）+ 标题/副标题 + 柔和来源标签。
fn hit_row(
    ui: &mut Ui<'_>,
    hit: &Hit,
    active: bool,
    selected_multi: bool,
    t: &Tokens,
    thumb: Option<&Bitmap>,
) -> Response {
    let row = apply_option_row_bg(
        ui.row()
            .w_fill()
            .items_center()
            .gap(10)
            .px(10)
            .py(6.5)
            .rounded(t.radius_md),
        active,
        selected_multi,
        t,
    );
    let (_, resp) = row.children_with_response(|ui| {
        if let Some(bitmap) = thumb {
            ui.image(bitmap).size(28, 28);
        } else {
            let (bg, fg) = icons::hit_tint(hit, t);
            let border = t.dark.then_some(t.glass_border);
            icons::icon_box(
                ui,
                icons::hit_art(hit),
                28.0,
                16.0,
                8.0,
                bg,
                fg,
                border,
                icons::accent_for(t),
            );
        }
        ui.column().w_fill().gap(1).children(|ui| {
            ui.text(hit.title.as_str())
                .text_size(font_px(12.0))
                .font_weight(t.title_weight())
                .letter_spacing(t.title_tracking())
                .text_color(t.text)
                .truncate();
            ui.text(hit.subtitle.as_str())
                .text_size(font_px(9.0))
                .text_color(t.muted)
                .truncate();
        });
        if selected_multi {
            ui.icon(IconName::Check).size(13).text_color(t.accent);
        }
        ui.row()
            .px(6)
            .py(2)
            .rounded(6.0)
            .bg(if t.dark {
                Color::hex(0xFFFFFF).alpha(0.07)
            } else {
                t.surface
            })
            .children(|ui| {
                ui.text(hit.tag.as_deref().unwrap_or(hit.group.label()))
                    .text_size(font_px(9.0))
                    .text_color(t.muted)
                    .truncate();
            });
    });
    resp
}

fn calc_paper_plugin_index() -> Option<usize> {
    PLUGINS.iter().position(|p| p.id == "math-evaluator")
}

pub(super) struct HitMenuOutcome {
    pub(super) open: bool,
    pub(super) action: Option<launcher::ActionKind>,
    pub(super) copy_multi_files: bool,
}

/// 为搜索结果行挂载右键菜单；支持分组分隔线、危险项高亮与多选文件批量复制文案。
pub(super) fn hit_context_menu(
    ui: &mut Ui<'_>,
    row: &Response,
    actions: &[launcher::Action],
    multi_file_count: usize,
) -> HitMenuOutcome {
    let mut chosen = None;
    let mut copy_multi_files = false;
    let shown = ui.context_menu(row).children(|ui| {
        for (idx, action) in actions.iter().enumerate() {
            if action.separator_before && idx > 0 {
                ui.menu_separator();
            }
            if action.kind == launcher::ActionKind::CopyFile && multi_file_count > 1 {
                if ui
                    .menu_item(format!("复制已选的 {multi_file_count} 个项目"))
                    .clicked()
                {
                    copy_multi_files = true;
                }
                continue;
            }
            let item = ui.menu_item(action.label);
            let item = if action.danger { item.danger() } else { item };
            if item.clicked() {
                chosen = Some(action.kind);
            }
        }
    });
    HitMenuOutcome {
        open: shown.is_some(),
        action: chosen,
        copy_multi_files,
    }
}

fn hit_file_path(hit: &Hit) -> Option<&std::path::PathBuf> {
    match &hit.target {
        launcher::Target::File { path, .. } => Some(path),
        _ => None,
    }
}

impl State {
    pub(super) fn actions_for_hit(&self, hit: &Hit) -> Vec<launcher::Action> {
        self.launcher
            .hit_actions(hit, self.store.is_favorite(&hit.id))
    }

    pub(super) fn reset_search_preview(&mut self) {
        self.result_focus = false;
        self.inline_preview.close();
    }

    /// 当前搜索窗口的预览弹窗。
    fn search_preview_dialog(&mut self, ui: &mut Ui<'_>) {
        let tokens = self.tokens();
        if preview::render_preview_dialog(ui, &mut self.inline_preview, &tokens) {
            self.inline_preview.close();
        }
    }

    /// 在绘制输入框之前消费 Space，避免它先被 text_input 写进查询。
    pub(super) fn take_preview_space(&mut self, ui: &mut Ui<'_>) -> bool {
        if !preview_space_eligible(
            self.result_focus,
            self.action_panel,
            self.context_menu_open,
            !ui.input().preedit.is_empty(),
            ui.input().shift,
            ui.input().command,
            ui.shortcut_pressed(Shortcut::new(Key::Space).alt()),
        ) {
            return false;
        }
        if !ui.take_key(Key::Space) {
            return false;
        }
        if self.file_selection.len() > 1 {
            ui.toast("仅支持单选预览");
            return false;
        }
        true
    }

    pub(super) fn toggle_inline_preview(&mut self, hit: &Hit, waker: cpui::Waker) {
        self.result_focus = true;
        self.inline_preview.toggle_hit(hit, waker);
    }

    pub(super) fn sync_inline_preview(
        &mut self,
        hits: &[Hit],
        selected: usize,
        waker: cpui::Waker,
    ) {
        if !self.inline_preview.is_open() {
            return;
        }
        if self.file_selection.len() > 1 {
            self.inline_preview.close();
            return;
        }
        self.inline_preview.follow_hit(hits.get(selected), waker);
    }

    pub(super) fn search_in_directory(&mut self, ui: &mut Ui<'_>, dir: &std::path::Path) {
        let query = format!("~in:\"{}\" ", dir.to_string_lossy());
        if ui.window() == palette_window() {
            self.query = query;
        } else if matches!(self.view, View::FileSearch) {
            self.file_view_query = query
                .strip_prefix('~')
                .unwrap_or(&query)
                .trim_start()
                .to_string();
            self.file_view_selected = 0;
        } else {
            self.search = query;
        }
        self.selected = 0;
        self.file_kind = 0;
        self.file_sort = finder::FileSort::Relevance;
        self.file_selection.clear();
        self.action_panel = false;
        self.context_menu_open = false;
        self.reset_search_preview();
        ui.request_repaint();
    }

    fn set_view(&mut self, next: View) {
        let prev = self.view;
        self.view = next;
        self.sidebar.on_view_change(prev, next);
        self.reset_search_preview();
    }

    fn toggle_sidebar(&mut self) {
        self.sidebar.toggle(self.view);
    }

    fn tokens(&self) -> Tokens {
        theme::at(self.theme).tokens
    }

    /// 呼出主工作台：同时关闭悬浮条，确保屏幕上只保留一个窗口。
    /// 从隐藏恢复时标记重新居中，已经可见的窗口不动，免得把用户自己拖到的位置拽回来。
    fn show_main(&mut self, app: &mut AppControl<'_>) {
        self.reset_search_preview();
        let from_palette = self.palette_visible;
        self.dismiss_palette_window(app);
        if !self.main_visible {
            // 从悬浮条切入工作台时保留唤起前的焦点窗口与上下文，避免把即将关闭的悬浮条记入 focus_return。
            if !from_palette {
                self.remember_focus();
                self.refresh_context(app.waker());
            }
            self.main_visible = true;
            self.place_main = true;
        }
        app.show_window(Window::MAIN);
        app.focus_window(Window::MAIN);
    }

    /// 同 [`State::show_main`]，但带上桌面交给第二次启动的激活令牌。
    fn focus_main(&mut self, app: &mut AppControl<'_>, token: Option<&str>) {
        self.reset_search_preview();
        self.dismiss_palette_window(app);
        if !self.main_visible {
            self.main_visible = true;
            self.place_main = true;
        }
        app.show_window(Window::MAIN);
        app.focus_window_with_token(Window::MAIN, token);
    }

    /// 收起主工作台：隐藏窗口并把焦点还给唤起前的窗口。
    fn hide_main_window(&mut self, app: &mut AppControl<'_>) {
        if !self.main_visible {
            return;
        }
        self.flush_main_size();
        self.main_visible = false;
        self.action_panel = false;
        self.context_menu_open = false;
        self.hide_main = false;
        self.reset_search_preview();
        app.hide_window(Window::MAIN);
        self.restore_focus();
    }

    fn dismiss_palette_window(&mut self, app: &mut AppControl<'_>) {
        self.close_palette = false;
        self.palette_restore_focus = false;
        self.palette_visible = false;
        self.action_panel = false;
        self.context_menu_open = false;
        self.reset_search_preview();
        if app.windows().contains(&palette_window()) {
            app.close_window(palette_window());
        }
    }

    /// 呼出悬浮条：隐藏主工作台，只显示单个紧凑悬浮条。
    fn show_palette(&mut self, app: &mut AppControl<'_>) {
        self.reset_search_preview();
        if !self.palette_visible && !self.main_visible {
            self.remember_focus();
            self.refresh_context(app.waker());
        }
        if self.main_visible {
            self.main_visible = false;
            self.action_panel = false;
            app.hide_window(Window::MAIN);
        }
        let idle_h = palette::palette_idle_height(self.store.quick_launch.len());
        self.close_palette = false;
        self.palette_restore_focus = false;
        self.palette_reset = true;
        self.palette_height = idle_h;
        self.palette_visible = true;
        if !app.windows().contains(&palette_window()) {
            self.place_palette = true;
            app.open_window(palette_window(), palette_options(idle_h));
        } else {
            app.show_window(palette_window());
        }
        app.focus_window(palette_window());
    }

    /// 收起悬浮条窗口：关闭浮窗并把焦点还给唤起前的窗口。
    fn hide_palette_window(&mut self, app: &mut AppControl<'_>) {
        if !self.palette_visible {
            return;
        }
        self.palette_visible = false;
        self.action_panel = false;
        self.context_menu_open = false;
        self.reset_search_preview();
        self.close_palette = false;
        self.palette_restore_focus = false;
        if app.windows().contains(&palette_window()) {
            app.close_window(palette_window());
        }
        self.restore_focus();
    }

    /// 全局唤醒热键：按一次呼出对应界面，再按一次收起（悬浮条 / 工作台两种形态）。
    fn toggle_summon(&mut self, app: &mut AppControl<'_>) {
        if self.store.keys.summon_mode == store::SUMMON_WORKBENCH {
            if self.main_visible && !app.is_window_minimized(Window::MAIN) {
                self.hide_main_window(app);
            } else {
                self.summon_at = Some(std::time::Instant::now());
                self.show_main(app);
            }
        } else if self.palette_visible && !app.is_window_minimized(palette_window()) {
            self.hide_palette_window(app);
        } else {
            self.summon_at = Some(std::time::Instant::now());
            self.show_palette(app);
        }
    }

    /// 从主窗界面里打开悬浮条：交给 `update` 统一隐藏主窗并按需创建浮窗。
    fn open_palette(&mut self, ui: &mut Ui<'_>) {
        self.want_palette = true;
        ui.waker().wake();
    }

    /// 从悬浮条切回主工作台：交给 `update` 统一关闭悬浮条并展示工作台。
    pub(super) fn enter_workbench(&mut self, ui: &mut Ui<'_>) {
        self.reset_search_preview();
        self.want_main = true;
        self.want_palette = false;
        ui.waker().wake();
    }

    /// 收起悬浮条：关闭浮窗，并把焦点还给唤起前的窗口。
    fn hide_palette(&mut self, ui: &mut Ui<'_>) {
        self.reset_search_preview();
        self.palette_visible = false;
        self.action_panel = false;
        self.context_menu_open = false;
        self.close_palette = true;
        self.palette_restore_focus = true;
        ui.waker().wake();
    }

    /// 启动候选后收起悬浮条：焦点交给目标应用，不还原。
    fn hide_palette_after_launch(&mut self, ui: &mut Ui<'_>) {
        self.reset_search_preview();
        self.palette_visible = false;
        self.action_panel = false;
        self.context_menu_open = false;
        self.focus_return = None;
        self.palette_restore_focus = false;
        self.close_palette = true;
        ui.waker().wake();
    }

    /// 记下唤起前的前台窗口；两个窗口都不可见时才记录，避免把自己的窗口记进去。
    fn remember_focus(&mut self) {
        if let Some(hwnd) = crate::platform::foreground_window() {
            self.focus_return = Some(hwnd);
        }
    }

    /// 唤出时采集上下文：先同步读取剪贴板目录，若前台是资源管理器则后台异步查询其目录，不阻塞唤起。
    fn refresh_context(&mut self, waker: cpui::Waker) {
        self.context_dir = None;
        self.context_source = "";
        self.context_rx = None;
        if let Some(dir) = crate::platform::clipboard_directory() {
            self.context_dir = Some(dir);
            self.context_source = "剪贴板";
        }
        if let Some(hwnd) = self.focus_return
            && let Some(class) = crate::platform::window_class_name(hwnd)
            && (class == "CabinetWClass" || class == "ExploreWClass")
        {
            self.context_seq = self.context_seq.wrapping_add(1);
            let seq = self.context_seq;
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let dir = crate::platform::explorer_folder_for_window(hwnd);
                let _ = tx.send((seq, dir));
                waker.wake();
            });
            self.context_rx = Some(rx);
        }
    }

    /// 让搜索结果缓存失效（设置、插件启停或历史记录变动后调用）。
    pub(crate) fn invalidate_search_cache(&mut self) {
        self.hits_version = self.hits_version.wrapping_add(1);
        self.search_cache = None;
        self.file_search.invalidate();
        self.clip_thumbs.clear();
    }

    /// 复位指定搜索面的分页与滚动位置。
    pub(super) fn reset_file_page(&mut self, surface: u8, initial: usize) {
        let slot = (surface as usize).min(2);
        self.file_page_key[slot] = None;
        self.file_page_limit[slot] = initial;
        self.file_meta[slot] = launcher::FileSearchMeta::default();
        self.file_loading_more[slot] = false;
        self.reset_list_scroll[slot] = true;
        self.scroll_selected_into_view[slot] = false;
    }

    /// 依据当前查询、类型与排序返回分页上限；条件变化时自动重置到首页与顶部。
    pub(super) fn prepare_file_limit(&mut self, surface: u8, raw: &str, initial: usize) -> usize {
        let slot = (surface as usize).min(2);
        let key = (raw.to_string(), self.file_kind, self.file_sort);
        if self.file_page_key[slot].as_ref() != Some(&key) {
            self.file_page_key[slot] = Some(key);
            self.file_page_limit[slot] = initial;
            self.file_meta[slot] = launcher::FileSearchMeta::default();
            self.file_loading_more[slot] = false;
            self.reset_list_scroll[slot] = true;
            self.scroll_selected_into_view[slot] = false;
        }
        self.file_page_limit[slot].max(1)
    }

    /// 触底或选中项接近末尾时自动递增分页上限，触发后台会话增量拉取下一页。
    pub(super) fn maybe_load_more_files(
        &mut self,
        surface: u8,
        ui: &mut Ui<'_>,
        list_resp: &Response,
        selected_near_end: bool,
    ) {
        let slot = (surface as usize).min(2);
        if !self.file_meta[slot].has_more || self.file_loading_more[slot] {
            return;
        }
        if should_load_more_from_metrics(ui.scroll_metrics(list_resp), selected_near_end) {
            self.file_page_limit[slot] = next_file_limit(self.file_page_limit[slot]);
            self.file_loading_more[slot] = true;
            ui.request_repaint();
        }
    }

    /// 瞬时检索 + 可覆盖异步文件搜索：绝不在 UI 主线程执行全盘扫描或磁盘 metadata。
    fn cached_search(
        &mut self,
        surface: u8,
        raw: &str,
        opts: launcher::SearchOptions,
    ) -> (Arc<Vec<Hit>>, Arc<Vec<ResultRow>>, bool) {
        let parsed = crate::search::parse(raw);
        let show_headers = surface != 2;
        let slot = (surface as usize).min(2);
        let content_bypass = parsed.mode == crate::search::Mode::Content
            && self.launcher.content_pending(&parsed.text);
        let key = SearchCacheKey {
            surface,
            query: raw.to_string(),
            file_kind: self.file_kind,
            file_sort: self.file_sort,
            file_limit: opts.file_limit,
            hits_version: self.hits_version,
            content_search: self.store.content_search,
        };
        if !content_bypass
            && let Some(cached) = &self.search_cache
            && cached.key == key
            && !cached.file_pending
            && cached.cached_at.elapsed() < std::time::Duration::from_secs(3)
        {
            self.query_ms = cached.query_ms;
            self.file_meta[slot] = cached.file_meta;
            self.file_loading_more[slot] = cached.file_loading_more;
            return (Arc::clone(&cached.hits), Arc::clone(&cached.rows), false);
        }
        let started = std::time::Instant::now();
        let now = crate::store::now_secs();
        if parsed.mode == crate::search::Mode::Content {
            let hits = Arc::new(self.launcher.search(raw, &self.store, now, opts));
            let meta = launcher::FileSearchMeta::default();
            let rows = Arc::new(build_result_rows(&hits, show_headers, meta, false));
            let ms = started.elapsed().as_secs_f32() * 1000.0;
            self.query_ms = ms;
            self.file_meta[slot] = meta;
            self.file_loading_more[slot] = false;
            if !content_bypass {
                self.search_cache = Some(CachedSearch {
                    key,
                    hits: Arc::clone(&hits),
                    rows: Arc::clone(&rows),
                    file_meta: meta,
                    file_loading_more: false,
                    file_pending: false,
                    query_ms: ms,
                    cached_at: std::time::Instant::now(),
                });
            }
            return (hits, rows, false);
        }

        let instant = self.launcher.search_instant(raw, &self.store, now, opts);
        let instant_ms = started.elapsed().as_secs_f32() * 1000.0;
        if !instant.wants_files {
            let hits = Arc::new(Launcher::merge_with_files(&instant, &[], opts));
            let meta = launcher::FileSearchMeta::default();
            let rows = Arc::new(build_result_rows(&hits, show_headers, meta, false));
            self.query_ms = instant_ms;
            self.file_meta[slot] = meta;
            self.file_loading_more[slot] = false;
            self.search_cache = Some(CachedSearch {
                key,
                hits: Arc::clone(&hits),
                rows: Arc::clone(&rows),
                file_meta: meta,
                file_loading_more: false,
                file_pending: false,
                query_ms: instant_ms,
                cached_at: std::time::Instant::now(),
            });
            return (hits, rows, false);
        }

        let file_key = launcher::FileSearchKey {
            base: launcher::FileSearchBaseKey {
                query: instant.parsed.text.clone(),
                recent_mode: instant.recent_files_mode,
                file_kind: instant.file_kind,
                file_sort: instant.file_sort,
                index_version: self.hits_version,
            },
            file_limit: instant.file_limit,
        };
        let snapshot = self.launcher.files.snapshot();
        match self
            .file_search
            .lookup_or_dispatch(file_key, snapshot, &self.store, now)
        {
            launcher::FileSearchPoll::Ready {
                hits: file_hits,
                meta,
                elapsed_ms: file_ms,
                loading_more,
            } => {
                let hits = Arc::new(Launcher::merge_with_files(&instant, file_hits, opts));
                let rows = Arc::new(build_result_rows(&hits, show_headers, meta, loading_more));
                let ms = instant_ms + file_ms;
                self.query_ms = ms;
                self.file_meta[slot] = meta;
                self.file_loading_more[slot] = loading_more;
                if instant.parsed.mode == crate::search::Mode::Files {
                    self.last_file_hits[slot] = Some(Arc::clone(&hits));
                    self.last_file_rows[slot] = Some(Arc::clone(&rows));
                }
                self.search_cache = Some(CachedSearch {
                    key,
                    hits: Arc::clone(&hits),
                    rows: Arc::clone(&rows),
                    file_meta: meta,
                    file_loading_more: loading_more,
                    file_pending: loading_more,
                    query_ms: ms,
                    cached_at: std::time::Instant::now(),
                });
                (hits, rows, loading_more)
            }
            launcher::FileSearchPoll::Pending => {
                let meta = launcher::FileSearchMeta::default();
                self.query_ms = instant_ms;
                self.file_meta[slot] = meta;
                self.file_loading_more[slot] = false;
                let (hits, rows) = if instant.parsed.mode == crate::search::Mode::Files {
                    let h = self.last_file_hits[slot]
                        .as_ref()
                        .map(Arc::clone)
                        .unwrap_or_else(|| Arc::new(Vec::new()));
                    let r = self.last_file_rows[slot]
                        .as_ref()
                        .map(Arc::clone)
                        .unwrap_or_else(|| Arc::new(Vec::new()));
                    (h, r)
                } else {
                    let h = Arc::new(Launcher::merge_with_files(&instant, &[], opts));
                    let r = Arc::new(build_result_rows(&h, show_headers, meta, false));
                    (h, r)
                };
                self.search_cache = Some(CachedSearch {
                    key,
                    hits: Arc::clone(&hits),
                    rows: Arc::clone(&rows),
                    file_meta: meta,
                    file_loading_more: false,
                    file_pending: true,
                    query_ms: instant_ms,
                    cached_at: std::time::Instant::now(),
                });
                (hits, rows, true)
            }
        }
    }

    /// 把焦点还给唤起前的窗口。
    fn restore_focus(&mut self) {
        if let Some(hwnd) = self.focus_return.take() {
            crate::platform::activate_window(hwnd);
        }
    }

    /// 切换界面字号档位：写入状态、改全局换算，并同步 CPUI 内建控件的字号。
    fn switch_font_scale(&mut self, index: usize, ui: &mut Ui<'_>) {
        self.store.set_font_scale(index);
        theme::set_font_scale(self.store.font_scale);
        self.apply_theme(ui);
        ui.request_repaint();
    }

    /// 把当前主题同步给 CPUI 内建控件。
    fn apply_theme(&self, ui: &mut Ui<'_>) {
        let tokens = self.tokens();
        apply_cpui_theme(ui, &tokens);
    }

    /// 运行时切换主题：写入状态并同步 CPUI 内建控件。
    fn switch_theme(&mut self, index: usize, ui: &mut Ui<'_>) {
        self.theme = index.min(theme::THEMES.len() - 1);
        self.store.set_theme(theme::at(self.theme).id);
        self.apply_theme(ui);
    }

    fn capture_value(&self, target: Capture) -> String {
        match target {
            Capture::Summon => self.store.keys.summon.clone(),
            Capture::FocusSearch => self.store.keys.focus_search.clone(),
            Capture::OpenSettings => self.store.keys.open_settings.clone(),
            Capture::Palette => self.store.keys.palette.clone(),
        }
    }

    fn unregister_summon(&mut self) {
        if let Some(shortcut) = Shortcut::parse(&self.store.keys.summon) {
            self.shortcuts.unregister(shortcut);
        }
        self.hotkey_ok = false;
    }

    /// 在 `update` 中请求释放单实例锁并启动新版更新助手。
    pub(super) fn request_install_update(&mut self, ui: &mut Ui<'_>) {
        self.pending_apply_update = true;
        ui.waker().wake();
    }

    /// 触发一次手动检查；`open_on_found` 为 true 时在发现新版本后自动打开更新弹窗。
    pub(super) fn trigger_manual_update_check(&mut self, open_on_found: bool) {
        let baseline = self.updater.status().checks_ended;
        self.manual_check_wait = Some((baseline, open_on_found));
        self.updater.check_now();
    }

    /// 判断当前是否有尚未被用户忽略的已就绪新版本。
    pub(super) fn ready_update_version(&self) -> Option<String> {
        let status = self.updater.status();
        if status.state != UpdatePhase::Ready {
            return None;
        }
        let ver = status.version?;
        if self.store.update.dismissed_version == ver {
            return None;
        }
        Some(ver)
    }

    /// 同步托盘悬停提示里的全局唤醒快捷键文案（及就绪更新提示）。
    fn sync_tray_tooltip(&self) {
        if let Some(tray) = &self.tray {
            let mut tip = summon_tooltip(&self.store.keys.summon);
            if let Some(ver) = self.tray_update_version.as_deref() {
                tip.push_str(&format!(" · 新版本 v{ver} 已就绪"));
            }
            tray.set_tooltip(&tip);
        }
    }

    fn sync_tray_menu(&self, update_version: Option<&str>) {
        let Some(tray) = &self.tray else { return };
        let mut menu = TrayMenu::new();
        if let Some(ver) = update_version {
            menu = menu
                .item(TrayItem::new("update", format!("更新到 v{ver}")))
                .separator();
        }
        menu = menu
            .item(TrayItem::new("open", "打开 rutools"))
            .item(TrayItem::new("palette", "显示悬浮条"))
            .separator()
            .item(TrayItem::new("quit", "退出 rutools"));
        tray.set_menu(&menu);
    }

    /// 注册一个全局唤醒组合键；失败时打印原因并返回可读的错误提示。
    fn try_register_summon(&mut self, value: &str) -> Result<(), String> {
        let Some(shortcut) = Shortcut::parse(value) else {
            self.hotkey_ok = false;
            return Err("无效的组合键".to_string());
        };
        match self.shortcuts.register(shortcut, "唤起 rutools") {
            Ok(()) => {
                self.hotkey_ok = true;
                Ok(())
            }
            Err(e) => {
                eprintln!("global shortcut register failed: {e}");
                self.hotkey_ok = false;
                Err(summon_register_error(&e).to_string())
            }
        }
    }

    fn begin_capture(&mut self, target: Capture, ui: &mut Ui<'_>) {
        if self.capture.is_some() {
            return;
        }
        if target == Capture::Summon {
            // 录制全局热键时先注销旧组合，否则按键会被系统热键吞掉。
            self.unregister_summon();
        }
        self.capture = Some(target);
        self.capture_error = None;
        if let Some(hwnd) = window_hwnd(ui) {
            let waker = ui.waker();
            crate::platform::begin_alt_space_capture(hwnd, move || waker.wake());
        }
        ui.clear_focus();
        ui.request_repaint();
    }

    fn cancel_capture(&mut self, ui: &mut Ui<'_>) {
        crate::platform::end_alt_space_capture();
        if self.capture == Some(Capture::Summon) {
            let value = self.store.keys.summon.clone();
            if !value.is_empty() {
                let _ = self.try_register_summon(&value);
            }
        }
        self.capture = None;
        self.capture_error = None;
        ui.request_repaint();
    }

    fn clear_shortcut(&mut self, target: Capture, ui: &mut Ui<'_>) {
        crate::platform::end_alt_space_capture();
        if target == Capture::Summon {
            self.unregister_summon();
        }
        self.store.set_key(target.key_name(), "");
        if target == Capture::Summon {
            self.sync_tray_tooltip();
        }
        self.capture = None;
        self.capture_error = None;
        ui.toast(format!("已清除「{}」", target.title()))
            .key("settings-toast");
        ui.request_repaint();
    }

    fn clear_capture(&mut self, ui: &mut Ui<'_>) {
        let Some(target) = self.capture else { return };
        self.clear_shortcut(target, ui);
    }

    fn shortcut_conflict(&self, target: Capture, canonical: &str) -> Option<&'static str> {
        let entries = [
            (Capture::Summon, "全局唤醒快捷键", &self.store.keys.summon),
            (
                Capture::FocusSearch,
                "聚焦搜索",
                &self.store.keys.focus_search,
            ),
            (
                Capture::OpenSettings,
                "打开设置",
                &self.store.keys.open_settings,
            ),
            (Capture::Palette, "动作面板", &self.store.keys.palette),
        ];
        for (other, label, value) in entries {
            if other == target {
                continue;
            }
            if Shortcut::parse(value).and_then(|s| s.to_text()).as_deref() == Some(canonical) {
                return Some(label);
            }
        }
        None
    }

    fn finish_capture(&mut self, shortcut: Shortcut, ui: &mut Ui<'_>) -> Result<(), String> {
        let Some(target) = self.capture else {
            return Ok(());
        };
        if shortcut.key == KeyCode::Named(Key::Escape) {
            return Err("Esc 保留给返回与取消".to_string());
        }
        let has_mod =
            shortcut.mods.ctrl || shortcut.mods.alt || shortcut.mods.shift || shortcut.mods.cmd;
        if !has_mod {
            return Err("请至少按住 Ctrl / Alt / Shift 之一".to_string());
        }
        let Some(text) = shortcut.to_text() else {
            return Err("这个按键不能注册".to_string());
        };
        if let Some(name) = self.shortcut_conflict(target, &text) {
            return Err(format!("与「{name}」冲突"));
        }
        if target != Capture::Summon && is_alt_space(shortcut) {
            return Err("Alt+Space 仅支持设为全局唤醒快捷键".to_string());
        }
        match target {
            Capture::Summon => {
                self.unregister_summon();
                // 失败时不在此恢复旧热键，避免用户随后按取消时重复注册旧热键误报 Taken。
                self.try_register_summon(&text)?;
                self.store.set_key("summon", &text);
                self.sync_tray_tooltip();
            }
            _ => self.store.set_key(target.key_name(), &text),
        }
        crate::platform::end_alt_space_capture();
        self.capture = None;
        self.capture_error = None;
        ui.toast(format!("已设置「{}」：{}", target.title(), shortcut))
            .key("settings-toast");
        ui.request_repaint();
        Ok(())
    }

    fn reset_summon_shortcut(&mut self, ui: &mut Ui<'_>) {
        let old = self.store.keys.summon.clone();
        self.unregister_summon();
        if self.try_register_summon(store::DEFAULT_SUMMON).is_ok() {
            self.store.set_key("summon", store::DEFAULT_SUMMON);
            ui.toast("全局唤醒已恢复默认").key("settings-toast");
        } else {
            if !old.is_empty() {
                let _ = self.try_register_summon(&old);
            }
            ui.toast("默认组合键注册失败，已恢复原设置")
                .key("settings-toast");
        }
        self.sync_tray_tooltip();
        ui.request_repaint();
    }

    fn reset_all_shortcuts(&mut self, ui: &mut Ui<'_>) {
        let old = self.store.keys.summon.clone();
        self.unregister_summon();
        self.store.reset_all_keys();
        let summon = self.store.keys.summon.clone();
        if self.try_register_summon(&summon).is_err() {
            // 默认组合被占用时保留原来的全局热键，其它快捷键仍恢复默认。
            self.store.set_key("summon", &old);
            if !old.is_empty() {
                let _ = self.try_register_summon(&old);
            }
            ui.toast("默认全局热键注册失败，已保留原全局热键")
                .key("settings-toast");
        } else {
            ui.toast("快捷键已全部恢复默认").key("settings-toast");
        }
        self.sync_tray_tooltip();
        ui.request_repaint();
    }

    /// 同步主工作台当前尺寸：防抖落盘，并在模拟最大化态下检测到用户拖动缩放时自动退出最大化。
    pub(super) fn sync_main_window_size(&mut self, ui: &mut Ui<'_>) {
        let current = ui.window_size();
        if current.0 < 1.0 || current.1 < 1.0 {
            return;
        }
        if self.main_maximized {
            if let Some(prev) = self.main_maximize_pending {
                let reached_target = self
                    .main_maximized_size
                    .is_some_and(|target| !size_differs(current, target, 2.0));
                if reached_target || size_differs(current, prev, 2.0) {
                    self.main_maximize_pending = None;
                    self.main_maximized_size = Some(current);
                }
            } else if let Some(max_size) = self.main_maximized_size
                && size_differs(current, max_size, 2.0)
            {
                self.main_maximized = false;
                self.main_restore_pos = None;
                self.main_restore_size = None;
                self.main_maximized_size = None;
                self.record_main_size(current.0, current.1, ui);
            }
            return;
        }
        if size_differs(current, self.main_size, 0.5) {
            self.record_main_size(current.0, current.1, ui);
        }
        if self
            .main_size_dirty_at
            .is_some_and(|t| t.elapsed() >= std::time::Duration::from_millis(400))
        {
            self.flush_main_size();
        }
    }

    fn record_main_size(&mut self, w: f32, h: f32, ui: &mut Ui<'_>) {
        let clamped = (
            w.round().max(MAIN_MIN_SIZE.0),
            h.round().max(MAIN_MIN_SIZE.1),
        );
        self.main_size = clamped;
        self.main_size_dirty_at = Some(std::time::Instant::now());
        ui.request_repaint_after(std::time::Duration::from_millis(450));
    }

    pub(super) fn flush_main_size(&mut self) {
        if self.main_size_dirty_at.take().is_some() {
            self.store.set_main_size((
                self.main_size.0.round() as u32,
                self.main_size.1.round() as u32,
            ));
        }
    }

    /// 首次显示或从隐藏恢复时，按当前屏幕工作区夹紧尺寸并居中主工作台。
    pub(super) fn place_main_window(&mut self, ui: &mut Ui<'_>) {
        let cur = ui.window_size();
        let target = if let Some(monitor) = current_monitor(ui) {
            let clamped = clamp_main_size_to_work_area(cur, monitor.work_area);
            if size_differs(clamped, cur, 1.0) {
                ui.set_window_size(clamped.0, clamped.1);
                self.main_size = clamped;
            }
            clamped
        } else {
            cur
        };
        place_window_with_size(ui, target, MAIN_TOP);
    }

    /// 切换主工作台最大化/还原：用显示器可用区域的位置与尺寸实现无边框铺满，
    /// 避免透明分层窗口在 Win32 `SW_MAXIMIZE` 时因 8px 窗口外溢触发 `Layered::present` 跳过绘制。
    fn toggle_main_maximize(&mut self, ui: &mut Ui<'_>) {
        if self.main_maximized {
            self.main_maximized = false;
            self.main_maximize_pending = None;
            self.main_maximized_size = None;
            let raw_restore = self.main_restore_size.take().unwrap_or(self.main_size);
            let restore = current_monitor(ui)
                .map(|m| clamp_main_size_to_work_area(raw_restore, m.work_area))
                .unwrap_or(raw_restore);
            let (rw, rh) = (restore.0.round(), restore.1.round());
            self.main_size = (rw, rh);
            ui.set_window_size(rw, rh);
            if let Some((x, y)) = self.main_restore_pos.take() {
                ui.set_window_position(x.round(), y.round());
            } else {
                place_window_with_size(ui, (rw, rh), MAIN_TOP);
            }
        } else if let Some(monitor) = current_monitor(ui) {
            let area = monitor.work_area;
            let cur = ui.window_size();
            if cur.0 >= MAIN_MIN_SIZE.0 && cur.1 >= MAIN_MIN_SIZE.1 {
                self.main_size = (cur.0.round(), cur.1.round());
            }
            self.flush_main_size();
            self.main_restore_pos = ui.window_position();
            self.main_restore_size = Some(self.main_size);
            let target = (area.w.round(), area.h.round());
            self.main_maximized = true;
            self.main_maximized_size = Some(target);
            self.main_maximize_pending = Some(cur);
            ui.set_window_position(area.x.round(), area.y.round());
            ui.set_window_size(target.0, target.1);
        }
        ui.request_repaint();
    }
}

/// 侧边栏展开/收起按钮：图标随状态切换，点击不抢占正文输入框焦点。
fn sidebar_toggle(ui: &mut Ui<'_>, t: &Tokens, open: bool) -> Response {
    let icon = if open {
        IconName::Sidebar
    } else {
        IconName::SidebarCollapsed
    };
    let hover_bg = option_hover_bg(t);
    let base = ui
        .row()
        .size(28, 26)
        .rounded(t.radius_sm)
        .items_center()
        .justify_center();
    let btn = if open {
        base.hover(|s| s.bg(hover_bg))
    } else {
        base.bg(t.surface).hover(|s| s.bg(t.hover))
    };
    let (_, resp) = btn.children_with_response(|ui| {
        ui.icon(icon).size(15).text_color(t.muted);
    });
    if resp.hovered() {
        ui.set_cursor(CursorIcon::Pointer);
    }
    ui.tooltip_with(
        &resp,
        if open {
            "收起侧边栏"
        } else {
            "展开侧边栏"
        },
    )
    .side(Side::Bottom);
    resp
}

pub(super) struct WindowControlsState {
    pub(super) toggle_maximize: bool,
    pub(super) pressed: bool,
}

/// 自绘的窗口按钮：使用 CPUI 线框矢量图标。
fn window_controls(ui: &mut Ui<'_>, t: &Tokens, maximized: bool) -> WindowControlsState {
    let ink = t.muted;
    let hover_bg = option_hover_bg(t);

    let (_, min_btn) = ui
        .row()
        .size(28, 26)
        .rounded(t.radius_sm)
        .items_center()
        .justify_center()
        .hover(|s| s.bg(hover_bg))
        .children_with_response(|ui| {
            ui.icon(IconName::Minus).size(12).text_color(ink);
        });
    if min_btn.clicked() {
        ui.minimize_window();
    }

    let (_, max_btn) = ui
        .row()
        .size(28, 26)
        .rounded(t.radius_sm)
        .items_center()
        .justify_center()
        .hover(|s| s.bg(hover_bg))
        .children_with_response(|ui| {
            let icon = if maximized {
                IconName::WindowRestore
            } else {
                IconName::WindowMaximize
            };
            ui.icon(icon).size(11).text_color(ink);
        });
    let toggle_max = max_btn.clicked();

    let (_, close_btn) = ui
        .row()
        .size(28, 26)
        .rounded(t.radius_sm)
        .items_center()
        .justify_center()
        .hover(|s| s.bg(t.danger.alpha(0.14)))
        .children_with_response(|ui| {
            ui.icon(IconName::Close).size(12).text_color(ink);
        });
    if close_btn.clicked() {
        ui.request_close();
    }
    WindowControlsState {
        toggle_maximize: toggle_max,
        pressed: min_btn.pressed() || max_btn.pressed() || close_btn.pressed(),
    }
}

// ── 窗口摆位 ───────────────────────────────────────────────────────────────
//
// 工作台支持拖动边框缩放并记住尺寸，悬浮条是固定尺寸的无边框窗口；每次从隐藏恢复时
// 摆到显示器可用区域的默认落点（工作台正中，悬浮条居中偏上）。CPUI 在画一帧时收集
// `set_window_position`，并在窗口真正显示之前应用（新建的第一帧、隐藏后重新显示的那一帧
// 都算），所以只在「这一帧要出现」时调一次就够，平时不干预——用户仍然可以把窗口拖到别处。

fn sanitize_main_size(saved: Option<(u32, u32)>) -> (f32, f32) {
    let Some((w, h)) = saved else {
        return MAIN_SIZE;
    };
    (
        (w as f32).clamp(MAIN_MIN_SIZE.0, MAIN_MAX_STORED_SIZE.0),
        (h as f32).clamp(MAIN_MIN_SIZE.1, MAIN_MAX_STORED_SIZE.1),
    )
}

fn clamp_main_size_to_work_area(size: (f32, f32), work_area: cpui::Rect) -> (f32, f32) {
    let max_w = work_area.w.max(1.0);
    let max_h = work_area.h.max(1.0);
    let min_w = MAIN_MIN_SIZE.0.min(max_w);
    let min_h = MAIN_MIN_SIZE.1.min(max_h);
    (
        size.0.clamp(min_w, max_w).round(),
        size.1.clamp(min_h, max_h).round(),
    )
}

fn size_differs(a: (f32, f32), b: (f32, f32), tol: f32) -> bool {
    (a.0 - b.0).abs() > tol || (a.1 - b.1).abs() > tol
}

/// 把指定尺寸的窗口摆到显示器可用区域的固定落点。
///
/// `top` 是窗口在「去掉任务栏后多出来的竖向空间」里的位置：`0.5` 是正中，越小越往上。
/// 显示器按窗口当前所在的那块算；窗口还没落到任何显示器上时退回主显示器。
fn place_window_with_size(ui: &mut Ui<'_>, size: (f32, f32), top: f32) {
    let Some(monitor) = current_monitor(ui) else {
        return;
    };
    let area = monitor.work_area;
    let x = area.x + ((area.w - size.0) * 0.5).max(0.0);
    let y = area.y + ((area.h - size.1) * top).max(0.0);
    ui.set_window_position(x.round(), y.round());
}

fn current_monitor(ui: &Ui<'_>) -> Option<cpui::Monitor> {
    let cursor = crate::platform::cursor_pos();
    ui.monitors()
        .iter()
        .copied()
        .find(|m| {
            // 优先落在光标所在屏：Win32 给的是物理像素，按各屏缩放换算成逻辑坐标再比。
            let Some(p) = cursor else { return false };
            let x = p.x as f32 / m.scale.max(0.01);
            let y = p.y as f32 / m.scale.max(0.01);
            x >= m.bounds.x
                && x < m.bounds.x + m.bounds.w
                && y >= m.bounds.y
                && y < m.bounds.y + m.bounds.h
        })
        .or_else(|| ui.window_monitor())
        .or_else(|| {
            let monitors = ui.monitors();
            monitors
                .iter()
                .find(|m| m.primary)
                .or(monitors.first())
                .copied()
        })
}

fn place_window_at(ui: &mut Ui<'_>, anchor_h: f32, top: f32) {
    let (w, _) = ui.window_size();
    place_window_with_size(ui, (w, anchor_h), top);
}

fn summon_tooltip(summon: &str) -> String {
    Shortcut::parse(summon)
        .map(|shortcut| format!("rutools · {shortcut} 唤起"))
        .unwrap_or_else(|| "rutools · 全局唤醒未设置".to_string())
}

fn summon_register_error(err: &DesktopError) -> &'static str {
    match err {
        DesktopError::Taken => "该组合键已被其他程序占用",
        DesktopError::Unsupported => "系统不支持注册该组合键",
        _ => "系统拒绝了该组合键，可能已被占用",
    }
}

fn is_alt_space(shortcut: Shortcut) -> bool {
    shortcut == Shortcut::new(Key::Space).alt()
}

/// Space 只有在结果态、无遮挡层、无输入法组合、无修饰键时才用于预览。
fn preview_space_eligible(
    result_focus: bool,
    action_panel: bool,
    context_menu_open: bool,
    composing: bool,
    shift: bool,
    command: bool,
    alt_space: bool,
) -> bool {
    result_focus
        && !action_panel
        && !context_menu_open
        && !composing
        && !shift
        && !command
        && !alt_space
}

fn window_hwnd(ui: &Ui<'_>) -> Option<isize> {
    use cpui::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let handle = ui.window_handle().ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(win32) => Some(win32.hwnd.get()),
        _ => None,
    }
}

fn hint(ui: &mut Ui<'_>, label: &str, key: &str, t: &Tokens) {
    let cap_bg = if t.dark {
        Color::hex(0xFFFFFF).alpha(0.08)
    } else {
        t.surface
    };
    ui.row().items_center().gap(4).children(|ui| {
        if !label.is_empty() {
            ui.text(label).text_size(font_px(9.0)).text_color(t.muted);
        }
        let cap = ui.row().px(5).py(2).rounded(5.0).bg(cap_bg);
        let cap = if t.dark { cap.border(1.0, t.line) } else { cap };
        cap.children(|ui| {
            ui.text(key).text_size(font_px(8.5)).text_color(t.muted);
        });
    });
}

/// 侧栏底部的一行：无框矢量图标 + 标题 + 可选的快捷键提示；激活时浮起圆角块。
fn footer_row(
    ui: &mut Ui<'_>,
    t: &Tokens,
    icon: IconName,
    label: &str,
    key: &str,
    active: bool,
) -> bool {
    let row = ui
        .row()
        .w_fill()
        .items_center()
        .gap(8)
        .px(10)
        .py(6)
        .rounded(t.radius_sm);
    let row = if active {
        if t.dark {
            row.bg(t.selected).border(1.0, t.glass_border)
        } else {
            row.bg(t.card).shadow(6.0, 2.0, t.shadow_soft)
        }
    } else {
        row.hover(|s| s.bg(option_hover_bg(t)))
    };
    let (_, resp) = row.children_with_response(|ui| {
        ui.icon(icon)
            .size(14)
            .text_color(if active { t.accent } else { t.muted });
        ui.text(label)
            .text_size(font_px(12.5))
            .text_color(if active { t.text } else { t.muted });
        ui.spacer();
        if !key.is_empty() {
            hint(ui, "", key, t);
        }
    });
    if resp.hovered() {
        ui.set_cursor(CursorIcon::Pointer);
    }
    resp.clicked()
}

/// 品牌图标：与 exe 嵌入图标、任务栏、托盘完全同源（`assets/rutools.ico`），各主题保持统一。
pub(crate) fn brand_logo(ui: &mut Ui<'_>, size: f32) {
    if let Some(bitmaps) = brand_bitmaps() {
        let bitmap = if size <= 32.0 {
            &bitmaps.small
        } else {
            &bitmaps.medium
        };
        ui.image(bitmap).size(size, size);
    }
}

fn item_icon(ui: &mut Ui<'_>, item: &Item, sz: f32, icon_sz: f32, t: &Tokens) {
    let border = t.dark.then_some(t.glass_border);
    icons::plugin_box(
        ui,
        item.id,
        item.category,
        sz,
        icon_sz,
        t.radius_sm,
        border,
        t,
    );
}

/// 工作台一体化外壳：亮色用纯净雾瓷底配强边，深色用不透明三段深空蓝靛渐变与镜面高光切边。
///
/// 不设置 `.overflow_hidden()`，避免触发 `paint_rounded_clip` 禁用全窗滚动区的像素搬移与底色优化。
fn window_shell<'u, 'a>(
    ui: &'u mut Ui<'a>,
    t: &Tokens,
    maximized: bool,
) -> cpui::Container<'u, 'a> {
    let base = ui.column().fill().gap(0);
    let (c, border) = match t.shell_gradient() {
        Some(grad) => (base.bg_gradient(grad), t.glass_highlight),
        None => (base.bg(t.bg), t.line_strong),
    };
    if maximized {
        c
    } else {
        c.rounded(t.radius).border(1.0, border)
    }
}

/// 立即切换 CPUI 内建控件配色，绕开 `theme_fade` 的 240ms 全窗重绘循环，同时保留控件微动效。
fn apply_cpui_theme(ui: &mut Ui<'_>, tokens: &Tokens) {
    let normal = tokens.cpui();
    let mut instant = normal;
    instant.motion = 0.0;
    // 先以 motion = 0 立即对齐内建控件配色（跳过 240ms theme_fade 全窗重绘循环），
    // 再恢复正常 motion 保留滚动滑行、开关与悬停微动效。
    ui.set_themes(instant, instant);
    ui.set_themes(normal, normal);
    ui.request_repaint();
}

impl App for State {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        let waker = ui.waker();
        self.launcher.files.set_waker(waker.clone());
        self.file_search.set_waker(waker);
        if self.launcher.poll() {
            self.invalidate_search_cache();
        }
        // 注意：只清 search_cache，绝不递增 hits_version，否则会导致文件搜索死循环重新派发。
        if self.file_search.poll() {
            self.search_cache = None;
        }
        self.inline_preview.poll();
        let window = ui.window();
        if window == palette_window() {
            self.palette_ui(ui);
        } else if window == plugins::media::color::loupe_window() {
            let hwnd = window_hwnd(ui);
            let tokens = self.tokens();
            self.color.loupe_ui(ui, &tokens, hwnd);
        } else {
            self.main_ui(ui);
        }
        if window == palette_window() || window == Window::MAIN {
            self.search_preview_dialog(ui);
        }
    }

    fn close_requested(&mut self, window: Window) -> bool {
        if window != Window::MAIN {
            if window == palette_window() {
                self.palette_visible = false;
                self.action_panel = false;
                self.context_menu_open = false;
                self.reset_search_preview();
            } else if window == plugins::media::color::loupe_window() && self.color.picking {
                self.color.cancel_external();
                self.want_main = true;
            }
            return true;
        }
        if self.store.toggles.tray && self.store.toggles.minimize_to_tray && self.tray.is_some() {
            self.flush_main_size();
            self.reset_search_preview();
            self.hide_main = true;
            return false;
        }
        if self.store.toggles.confirm_exit && !self.quit_ask {
            self.quit_ask = true;
            return false;
        }
        self.flush_main_size();
        self.reset_search_preview();
        self.quit_requested = true;
        false
    }

    fn update(&mut self, app: &mut AppControl<'_>) {
        if std::mem::take(&mut self.quit_requested) {
            self.flush_main_size();
            app.quit();
            return;
        }
        if let Some(ref mut instance) = self.instance {
            instance.wake_with(app.waker());
        }
        let waker = app.waker();
        self.updater.set_waker(waker.clone());
        self.launcher.files.set_waker(waker.clone());
        self.file_search.set_waker(waker);
        if self.launcher.poll() {
            self.invalidate_search_cache();
        }
        if self.file_search.poll() {
            self.search_cache = None;
        }
        self.inline_preview.poll();
        if self.launcher.refresh_windows(crate::store::now_secs()) {
            self.invalidate_search_cache();
        }
        if let Some(rx) = &self.context_rx {
            match rx.try_recv() {
                Ok((seq, dir)) => {
                    self.context_rx = None;
                    if seq == self.context_seq
                        && let Some(dir) = dir
                    {
                        self.context_dir = Some(dir);
                        self.context_source = "资源管理器";
                    }
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.context_rx = None;
                }
            }
        }
        if let Some(rx) = &self.hash_rx {
            match rx.try_recv() {
                Ok((_name, res)) => {
                    self.hash_rx = None;
                    let msg = match res {
                        Ok(ok) => ok,
                        Err(err) => err,
                    };
                    self.last_launch = Some(msg.clone());
                    self.pending_toast = Some(msg);
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.hash_rx = None;
                }
            }
        }
        let activations: Vec<_> = self.instance.iter().flat_map(|i| i.activations()).collect();
        for activation in activations {
            self.focus_main(app, activation.activation_token());
        }

        // 若存在刚更新完成的说明且主窗口当前可见，弹出一次更新说明。
        if self.main_visible
            && self.update_dialog.is_none()
            && let Some(info) = self.post_update_pending.take()
        {
            self.update_dialog = Some(update_dialog::DialogMode::PostUpdate(info));
        }

        // 执行应用内更新原地替换：先释放单实例锁与托盘图标，再拉起新版更新助手。
        if std::mem::take(&mut self.pending_apply_update) {
            let relaunch_hidden = !self.main_visible;
            match self
                .updater
                .begin_install(env!("CARGO_PKG_VERSION"), relaunch_hidden)
            {
                Ok(plan) => {
                    self.tray = None;
                    self.instance.take();
                    match plan.launch() {
                        Ok(()) => {
                            app.quit();
                            return;
                        }
                        Err(updater::apply::ApplyError::Tampered) => {
                            self.updater.install_failed(
                                true,
                                "更新包在本地发生变化或校验未通过，正在重新下载".to_string(),
                            );
                            self.pending_toast =
                                Some("更新包校验未通过，已清理缓存并重新检查".to_string());
                        }
                        Err(updater::apply::ApplyError::Failed(msg)) => {
                            self.updater.install_failed(false, msg.clone());
                            self.pending_toast = Some(msg);
                        }
                    }
                    // 启动失败时尽量恢复单实例锁与托盘图标。
                    if self.instance.is_none()
                        && let Ok(Acquired::Held(inst)) =
                            SingleInstance::acquire("com.rutools.launcher")
                    {
                        self.instance = Some(inst);
                    }
                    if self.store.toggles.tray {
                        self.tray_tried = false;
                    }
                }
                Err(msg) => {
                    self.pending_toast = Some(msg);
                }
            }
        }

        // 检查更新状态变化：驱动手动检查回调、首次就绪提示与托盘菜单动态更新。
        let update_status = self.updater.status();
        if let Some((baseline, open_on_found)) = self.manual_check_wait
            && update_status.checks_ended > baseline
            && !matches!(
                update_status.state,
                UpdatePhase::Checking | UpdatePhase::Downloading
            )
        {
            self.manual_check_wait = None;
            match update_status.state {
                UpdatePhase::UpToDate => {
                    self.pending_toast =
                        Some(format!("当前 v{} 已是最新版本", env!("CARGO_PKG_VERSION")));
                }
                UpdatePhase::Error => {
                    let msg = update_status
                        .error
                        .clone()
                        .unwrap_or_else(|| "检查更新失败".to_string());
                    self.pending_toast = Some(format!("检查更新失败：{msg}"));
                }
                UpdatePhase::Ready
                    if open_on_found && self.main_visible && self.update_dialog.is_none() =>
                {
                    self.update_dialog = Some(update_dialog::DialogMode::Available);
                }
                _ => {}
            }
        }
        let offered_version = (update_status.state == UpdatePhase::Ready)
            .then(|| update_status.version.clone())
            .flatten()
            .filter(|ver| self.store.update.dismissed_version != *ver);
        if offered_version.as_deref() != self.announced_update_version.as_deref()
            && let Some(ver) = offered_version.as_deref()
            && self.main_visible
        {
            self.announced_update_version = Some(ver.to_string());
            self.pending_toast = Some(format!("新版本 v{ver} 已准备就绪，点击左下角即可更新"));
        }
        if offered_version.is_none() {
            self.announced_update_version = None;
        }

        if std::mem::take(&mut self.want_main) {
            self.want_palette = false;
            self.show_main(app);
        }
        if std::mem::take(&mut self.want_palette) {
            self.show_palette(app);
        }
        if std::mem::take(&mut self.close_palette) {
            app.close_window(palette_window());
            if std::mem::take(&mut self.palette_restore_focus) {
                self.restore_focus();
            }
        }
        let loupe = plugins::media::color::loupe_window();
        let _ = self.color.poll_session();

        if std::mem::take(&mut self.color.show_loupe) {
            let _ = self.color.begin_session(app.waker());
            if self.main_visible {
                // 取色期间隐藏主工作台，便于直接吸取主窗后面的屏幕颜色。
                self.main_visible = false;
                self.action_panel = false;
                self.context_menu_open = false;
                self.reset_search_preview();
                app.hide_window(Window::MAIN);
            }
            // 取色浮窗按需创建：CPUI 里创建时隐藏的窗口再 show_window 不会出现。
            app.open_window(loupe, plugins::media::color::loupe_options());
            // 始终聚焦浮窗以置顶并保证可见；全局钩子生效时即使失焦也不影响取色。
            app.focus_window(loupe);
        }
        if std::mem::take(&mut self.color.close_loupe) {
            app.close_window(loupe);
            self.show_main(app);
        }

        if self.hosts.restart_requested() {
            self.hosts.clear_restart_request();
            app.quit();
        }

        if self.store.toggles.tray {
            if !self.tray_tried {
                self.tray_tried = true;
                if let Some(icon) = app_icon() {
                    match Tray::new("com.rutools.launcher", &icon) {
                        Ok(tray) => {
                            tray.wake_with(app.waker());
                            self.tray = Some(tray);
                            self.tray_update_version = offered_version.clone();
                            self.sync_tray_menu(self.tray_update_version.as_deref());
                            self.sync_tray_tooltip();
                        }
                        Err(e) => eprintln!("tray unavailable: {e}"),
                    }
                }
            }
        } else {
            self.tray = None;
            self.tray_tried = false;
            self.tray_update_version = None;
        }
        if std::mem::take(&mut self.start_hidden_fallback_check)
            && !self.main_visible
            && self.tray.is_none()
            && !self.hotkey_ok
        {
            self.show_main(app);
        }
        if self.tray.is_some() && self.tray_update_version != offered_version {
            self.tray_update_version = offered_version.clone();
            self.sync_tray_menu(self.tray_update_version.as_deref());
            self.sync_tray_tooltip();
        }
        if let Some(tray) = &self.tray {
            tray.wake_with(app.waker());
        }
        let tray_events: Vec<TrayEvent> = self.tray.iter().flat_map(|t| t.events()).collect();
        for event in tray_events {
            match event {
                TrayEvent::Clicked => self.show_main(app),
                TrayEvent::Menu(id) if id == "update" => {
                    self.update_dialog = Some(update_dialog::DialogMode::Available);
                    self.show_main(app);
                }
                TrayEvent::Menu(id) if id == "open" => self.show_main(app),
                TrayEvent::Menu(id) if id == "palette" => self.show_palette(app),
                TrayEvent::Menu(id) if id == "quit" => {
                    if self.store.toggles.confirm_exit {
                        self.quit_ask = true;
                        self.show_main(app);
                    } else {
                        app.quit();
                    }
                }
                _ => {}
            }
        }

        self.shortcuts.wake_with(app.waker());
        let summoned = self
            .shortcuts
            .events()
            .any(|event| matches!(event, DesktopEvent::Pressed(_)));
        if summoned
            && self.capture.is_none()
            && !(self.store.keys.fullscreen_guard && crate::platform::fullscreen::active())
        {
            if self.color.picking {
                self.color.cancel_external();
                app.close_window(loupe);
            }
            self.toggle_summon(app);
        }

        if !app.windows().contains(&Window::MAIN) && self.tray.is_none() {
            app.quit();
        }
    }
}

const BRAND_ICO: &[u8] = include_bytes!("../../assets/rutools.ico");

struct BrandBitmaps {
    full: Bitmap,
    medium: Bitmap,
    small: Bitmap,
}

fn brand_bitmaps() -> Option<&'static BrandBitmaps> {
    static CACHE: std::sync::OnceLock<Option<BrandBitmaps>> = std::sync::OnceLock::new();
    CACHE
        .get_or_init(|| {
            let img =
                image::load_from_memory_with_format(BRAND_ICO, image::ImageFormat::Ico).ok()?;
            let rgba = img.into_rgba8();
            let (w, h) = rgba.dimensions();
            let full = Bitmap::from_rgba(w, h, rgba.as_raw().clone())?;
            let med_img =
                image::imageops::resize(&rgba, 128, 128, image::imageops::FilterType::Lanczos3);
            let medium = Bitmap::from_rgba(128, 128, med_img.into_raw())?;
            let small_img =
                image::imageops::resize(&rgba, 48, 48, image::imageops::FilterType::Lanczos3);
            let small = Bitmap::from_rgba(48, 48, small_img.into_raw())?;
            Some(BrandBitmaps {
                full,
                medium,
                small,
            })
        })
        .as_ref()
}

/// 应用与托盘图标：与嵌入 `rutools.exe` 的 `assets/rutools.ico` 同源（256×256）。
fn app_icon() -> Option<Bitmap> {
    brand_bitmaps().map(|b| b.full.clone())
}

pub fn run(flags: LaunchFlags) -> Result<(), Box<dyn std::error::Error>> {
    let instance = match SingleInstance::acquire("com.rutools.launcher")? {
        Acquired::Held(instance) => instance,
        Acquired::Forwarded => return Ok(()),
    };
    let shortcuts = GlobalShortcuts::new("com.rutools.launcher")?;
    let mut store = Store::load();
    let updater = UpdateManager::new(store.update.clone());
    let post_update_pending = if flags.updated && store.update.show_post_update_notes {
        updater::apply::take_just_updated()
    } else {
        let _ = updater::apply::take_just_updated();
        None
    };
    // 字号档位要在建窗之前生效：主题 token 里的字号也走 font_px。
    crate::theme::set_font_scale(store.font_scale);
    let summon = Shortcut::parse(&store.keys.summon);
    let hotkey_ok = match summon {
        Some(shortcut) => match shortcuts.register(shortcut, "唤起 rutools") {
            Ok(()) => true,
            Err(e) => {
                eprintln!("global shortcut register failed: {e}");
                false
            }
        },
        None => false,
    };
    let theme_index = crate::theme::resolve_stored(&store.theme);
    let theme_id = crate::theme::at(theme_index).id;
    // 旧主题迁移后（例如 diffuse / glass / matte），把状态写回新 id。
    if !store.theme.is_empty() && store.theme != theme_id {
        store.set_theme(theme_id);
    }
    let tokens = crate::theme::at(theme_index).tokens;
    crate::platform::autostart::sync_if_enabled();
    let autostart_on = crate::platform::autostart::enabled();
    let start_hidden = flags.start_hidden && (store.toggles.tray || hotkey_ok);
    let initial_size = sanitize_main_size(store.main_size);
    let base = Options::new("rutools")
        .size(initial_size.0 as u32, initial_size.1 as u32)
        .min_size(MAIN_MIN_SIZE.0 as u32, MAIN_MIN_SIZE.1 as u32)
        .themes(tokens.cpui(), tokens.cpui());
    let mut options = crate::theme::ui_font(base)
        .decorations(false)
        .transparent(true)
        .resizable(true)
        .visible(!start_hidden);
    // 标题栏与任务栏图标：与 exe 嵌入图标及托盘同源。
    if let Some(icon) = app_icon() {
        options = options.icon(icon);
    }
    let file_settings = store.file.clone();
    cpui::run(
        options,
        State {
            view: View::Home,
            sidebar: SidebarState::new(),
            theme: theme_index,
            settings_tab: 0,
            autostart: autostart_on,
            hotkey_ok,
            capture: None,
            capture_error: None,
            quit_ask: false,
            clear_ask: false,
            quit_requested: false,
            tab: 0,
            selected: 0,
            search: String::new(),
            query: String::new(),
            palette_reset: false,
            hide_main: false,
            last_launch: None,
            store,
            hosts: HostsState::new(),
            calc: CalculatorState::new(),
            qr: QrState::new(),
            color: ColorState::new(),
            pages: crate::plugins::empty_pages(),
            shortcuts,
            instance: Some(instance),
            tray: None,
            tray_tried: false,
            updater,
            update_dialog: None,
            post_update_pending,
            manual_check_wait: None,
            tray_update_version: None,
            announced_update_version: None,
            pending_apply_update: false,
            start_hidden_fallback_check: start_hidden,
            // 首次显示（无论启动直接显示还是后续从托盘/热键唤出）都摆正中。
            place_main: true,
            place_palette: false,
            main_visible: !start_hidden,
            main_size: initial_size,
            main_maximized: false,
            main_restore_pos: None,
            main_restore_size: None,
            main_maximized_size: None,
            main_maximize_pending: None,
            main_size_dirty_at: None,
            palette_visible: false,
            palette_height: PALETTE_COMPACT_H,
            want_palette: false,
            want_main: false,
            close_palette: false,
            palette_restore_focus: false,
            launcher: Launcher::with_file_settings(file_settings),
            file_search: launcher::AsyncFileSearch::new(),
            clip_thumbs: std::collections::HashMap::new(),
            last_file_hits: [None, None, None],
            last_file_rows: [None, None, None],
            file_page_key: [None, None, None],
            file_page_limit: [
                launcher::FILE_PAGE_INITIAL,
                launcher::FILE_PAGE_INITIAL,
                launcher::FILE_VIEW_PAGE_INITIAL,
            ],
            file_meta: [launcher::FileSearchMeta::default(); 3],
            file_loading_more: [false; 3],
            reset_list_scroll: [false; 3],
            scroll_selected_into_view: [false; 3],
            hits_version: 0,
            search_cache: None,
            action_panel: false,
            action_index: 0,
            context_menu_open: false,
            focus_return: None,
            summon_at: None,
            summon_ms: 0.0,
            query_ms: 0.0,
            hotkey_warned: false,
            dropped: Vec::new(),
            quick_icons: std::collections::HashMap::new(),
            file_kind: 0,
            file_sort: finder::FileSort::Relevance,
            result_focus: false,
            inline_preview: preview::InlinePreview::new(),
            recycle_ask: None,
            context_dir: None,
            context_source: "",
            context_seq: 0,
            context_rx: None,
            hash_rx: None,
            pending_toast: None,
            file_selection: std::collections::BTreeSet::new(),
            file_anchor: 0,
            file_view_query: String::new(),
            file_view_selected: 0,
            pending_translate: None,
            pending_calc_seed: None,
        },
    )?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use cpui::{App, Context, FrameOutput, Offscreen, Rect, Ui};

    use super::{
        DesktopError, Key, NAV, OPTION_ROW_GAP, Shortcut, SidebarState, View,
        calc_paper_plugin_index, hit_row, is_alt_space, preview_space_eligible,
        summon_register_error,
    };
    use crate::search::launcher::{Group, Hit, Target};
    use crate::theme::{DEFAULT_THEME, THEMES, at};

    struct HitListHarness {
        theme: usize,
        hits: Vec<Hit>,
        active: usize,
        rects: Vec<Rect>,
        hovered: Vec<bool>,
    }

    impl HitListHarness {
        fn new(theme: usize) -> Self {
            let hits = (0..3)
                .map(|i| Hit {
                    id: format!("clip:{i}"),
                    group: Group::Clip,
                    glyph: "文".to_string(),
                    icon: None,
                    title: format!("clip-item-{i}"),
                    subtitle: "剪贴板 · 文本".to_string(),
                    tag: None,
                    target: Target::Clip(i as u64),
                })
                .collect();
            Self {
                theme,
                hits,
                active: 0,
                rects: Vec::new(),
                hovered: Vec::new(),
            }
        }
    }

    impl App for HitListHarness {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            let tokens = at(self.theme).tokens;
            self.rects.clear();
            self.hovered.clear();
            ui.column().fill().p(8).bg(tokens.card).children(|ui| {
                ui.column().w_fill().gap(OPTION_ROW_GAP).children(|ui| {
                    for (pos, hit) in self.hits.iter().enumerate() {
                        let resp = hit_row(ui, hit, pos == self.active, false, &tokens, None);
                        self.rects.push(resp.rect());
                        self.hovered.push(resp.hovered());
                    }
                });
            });
        }
    }

    fn step_hit_list(
        ctx: &mut Context,
        target: &mut Offscreen,
        app: &mut HitListHarness,
        now: Instant,
    ) -> FrameOutput {
        ctx.input.time = Some(now);
        ctx.frame(target, app)
    }

    fn rgb_at(target: &Offscreen, x: f32, y: f32) -> (u8, u8, u8) {
        let snap = target.snapshot();
        let px = (x.round() as u32).min(snap.width.saturating_sub(1));
        let py = (y.round() as u32).min(snap.height.saturating_sub(1));
        let argb = snap.pixels[(py * snap.width + px) as usize];
        (
            ((argb >> 16) & 0xff) as u8,
            ((argb >> 8) & 0xff) as u8,
            (argb & 0xff) as u8,
        )
    }

    #[test]
    fn hit_rows_separate_by_gap_and_gap_hovers_neither() {
        let tokens = at(DEFAULT_THEME).tokens;
        let mut target = Offscreen::new(420.0, 220.0, 1.0).unwrap();
        let mut ctx = Context::new(tokens.cpui());
        let mut app = HitListHarness::new(DEFAULT_THEME);
        let t0 = Instant::now();
        let _ = step_hit_list(&mut ctx, &mut target, &mut app, t0);

        assert_eq!(app.rects.len(), 3);
        let gap01 = app.rects[1].y - app.rects[0].bottom();
        let gap12 = app.rects[2].y - app.rects[1].bottom();
        assert!(
            gap01 >= OPTION_ROW_GAP - 0.1 && gap12 >= OPTION_ROW_GAP - 0.1,
            "相邻选项之间应保持至少 {OPTION_ROW_GAP}px 间距，实际为 gap01={gap01}, gap12={gap12}"
        );

        let mid_x = app.rects[1].x + app.rects[1].w * 0.5;
        let gap_y = (app.rects[1].bottom() + app.rects[2].y) * 0.5;
        ctx.input.pointer = Some((mid_x, gap_y));
        let _ = step_hit_list(
            &mut ctx,
            &mut target,
            &mut app,
            t0 + Duration::from_millis(16),
        );
        assert_eq!(
            app.hovered,
            vec![false, false, false],
            "指针停在两行间隙中时不应同时或误命中任何选项"
        );

        ctx.input.pointer = Some((mid_x, app.rects[1].y + app.rects[1].h * 0.5));
        let _ = step_hit_list(
            &mut ctx,
            &mut target,
            &mut app,
            t0 + Duration::from_millis(32),
        );
        assert_eq!(app.hovered, vec![false, true, false]);

        ctx.input.pointer = Some((mid_x, app.rects[2].y + app.rects[2].h * 0.5));
        let _ = step_hit_list(
            &mut ctx,
            &mut target,
            &mut app,
            t0 + Duration::from_millis(48),
        );
        assert_eq!(app.hovered, vec![false, false, true]);
    }

    #[test]
    fn hit_row_hover_never_flashes_dark_gray_and_preserves_active() {
        for (theme_idx, pack) in THEMES.iter().enumerate() {
            let tokens = pack.tokens;
            let mut target = Offscreen::new(420.0, 220.0, 1.0).unwrap();
            let mut ctx = Context::new(tokens.cpui());
            let mut app = HitListHarness::new(theme_idx);
            let mut now = Instant::now();
            let _ = step_hit_list(&mut ctx, &mut target, &mut app, now);

            let sample_pos = |rect: Rect| (rect.x + rect.w - 60.0, rect.y + 4.0);
            let base_active = rgb_at(
                &target,
                sample_pos(app.rects[0]).0,
                sample_pos(app.rects[0]).1,
            );
            let base_card = rgb_at(
                &target,
                sample_pos(app.rects[1]).0,
                sample_pos(app.rects[1]).1,
            );

            // 悬停到第 1 项并完成过渡：亮色主题不得经黑色插值发灰，且悬停态必须与背景可区分。
            let p1 = sample_pos(app.rects[1]);
            ctx.input.pointer = Some((p1.0, p1.1 + 10.0));
            for _ in 0..12 {
                now += Duration::from_millis(16);
                let _ = step_hit_list(&mut ctx, &mut target, &mut app, now);
                if !tokens.dark {
                    let c1 = rgb_at(&target, p1.0, p1.1);
                    assert!(
                        c1.0 >= 230 && c1.1 >= 230 && c1.2 >= 230,
                        "{} 悬停过渡期出现异常灰黑底色: {:?}",
                        pack.id,
                        c1
                    );
                }
            }
            let hovered_1 = rgb_at(&target, p1.0, p1.1);
            assert_ne!(
                hovered_1, base_card,
                "{} 悬停稳定后不应与卡片底色完全相同而消失",
                pack.id
            );

            // 快速从第 1 项移动到第 2 项：交界过渡期间两项都不得闪烁深灰块。
            let p2 = sample_pos(app.rects[2]);
            ctx.input.pointer = Some((p2.0, p2.1 + 10.0));
            for _ in 0..12 {
                now += Duration::from_millis(16);
                let _ = step_hit_list(&mut ctx, &mut target, &mut app, now);
                if !tokens.dark {
                    let c1 = rgb_at(&target, p1.0, p1.1);
                    let c2 = rgb_at(&target, p2.0, p2.1);
                    assert!(
                        c1.0 >= 230
                            && c1.1 >= 230
                            && c1.2 >= 230
                            && c2.0 >= 230
                            && c2.1 >= 230
                            && c2.2 >= 230,
                        "{} 跨行移动过渡期间出现异常灰黑底色: row1={c1:?}, row2={c2:?}",
                        pack.id
                    );
                }
            }

            // 悬停到当前已选中项（第 0 项）时应保留选中高亮，不能被覆写为白色或普通悬停色。
            let p0 = sample_pos(app.rects[0]);
            ctx.input.pointer = Some((p0.0, p0.1 + 10.0));
            for _ in 0..12 {
                now += Duration::from_millis(16);
                let _ = step_hit_list(&mut ctx, &mut target, &mut app, now);
            }
            let active_hovered = rgb_at(&target, p0.0, p0.1);
            assert_eq!(
                active_hovered, base_active,
                "{} 悬停已选中行时应保持 selected 高亮色",
                pack.id
            );
        }
    }

    #[test]
    fn nav_shows_only_plugin_categories() {
        assert!(
            !NAV.iter()
                .any(|(_, label, cat)| *label == "系统工具" || *cat == Some("系统工具")),
            "工作台侧栏不应再显示系统工具"
        );
        for category in crate::plugins::CATEGORIES {
            assert!(
                NAV.iter().any(|(_, _, cat)| *cat == Some(category)),
                "分类缺少侧栏入口: {category}"
            );
        }
        for plugin in crate::plugins::PLUGINS.iter() {
            assert!(
                NAV.iter().any(|(_, _, cat)| *cat == Some(plugin.category)),
                "插件分类缺少侧栏入口: {} -> {}",
                plugin.id,
                plugin.category
            );
        }
    }

    #[test]
    fn calc_paper_plugin_index_matches_metadata() {
        let idx = calc_paper_plugin_index().expect("应能找到 math-evaluator 插件");
        let plugin = &crate::plugins::PLUGINS[idx];
        assert_eq!(plugin.id, "math-evaluator");
        assert_eq!(plugin.title, "计算稿纸");
        assert_eq!(plugin.glyph, "稿");
    }

    #[test]
    fn collapses_when_opening_plugin_and_restores_on_nav() {
        let mut s = SidebarState::new();
        assert!(s.open, "启动进入主页时侧栏应默认展示");

        s.on_view_change(View::Home, View::Plugin(0));
        assert!(!s.open, "打开插件页时侧栏应默认收起");

        s.on_view_change(View::Plugin(0), View::Home);
        assert!(s.open, "返回主页时侧栏应恢复展示");

        s.on_view_change(View::Home, View::Plugin(2));
        assert!(!s.open);
        s.on_view_change(View::Plugin(2), View::Settings);
        assert!(s.open, "从插件页进入设置页时侧栏应恢复展示");
    }

    #[test]
    fn supports_manual_toggle_inside_plugin_and_switches() {
        let mut s = SidebarState::new();
        s.on_view_change(View::Home, View::Plugin(0));
        assert!(!s.open);

        s.toggle(View::Plugin(0));
        assert!(s.open, "插件页内可手动展开侧栏");

        // 在插件页内手动展开后点击侧栏切到分类页，应保持展开。
        s.on_view_change(
            View::Plugin(0),
            View::Category(crate::plugins::category::MATH),
        );
        assert!(s.open);

        // 再从分类页进入另一插件时仍默认收起。
        s.on_view_change(
            View::Category(crate::plugins::category::MATH),
            View::Plugin(1),
        );
        assert!(!s.open);

        // 插件页内手动展开后直接切到另一个插件，新插件页依然默认收起。
        s.toggle(View::Plugin(1));
        assert!(s.open);
        s.on_view_change(View::Plugin(1), View::Plugin(2));
        assert!(!s.open);
    }

    #[test]
    fn respects_manual_collapse_on_navigation_views() {
        let mut s = SidebarState::new();
        s.toggle(View::Home);
        assert!(!s.open, "主页可手动收起侧栏");

        // 导航页之间切换保持用户手动收起的偏好。
        s.on_view_change(View::Home, View::Settings);
        assert!(!s.open);
        s.on_view_change(View::Settings, View::QuickLaunch);
        assert!(!s.open);

        // 进入插件后再返回主页，不强行弹出已手动收起的侧栏。
        s.on_view_change(View::QuickLaunch, View::Plugin(0));
        assert!(!s.open);
        s.on_view_change(View::Plugin(0), View::Home);
        assert!(!s.open);

        // 若用户在插件内手动展开了侧栏并点击侧栏切到导航页，则同步恢复展开。
        s.on_view_change(View::Home, View::Plugin(0));
        s.toggle(View::Plugin(0));
        assert!(s.open);
        s.on_view_change(View::Plugin(0), View::QuickLaunch);
        assert!(s.open);
        assert!(s.nav_open);
    }

    #[test]
    fn collapses_sidebar_while_searching_and_restores_after_clearing() {
        let mut s = SidebarState::new();
        assert!(s.open);

        s.on_search_change(true, View::Home);
        assert!(!s.open, "开始搜索时应自动收起侧栏");
        assert!(s.nav_open, "不应覆盖用户原导航页展开偏好");

        // 持续处于搜索态不会反复变更状态。
        s.on_search_change(true, View::Home);
        assert!(!s.open);

        // 清空搜索回到主页后自动恢复展开。
        s.on_search_change(false, View::Home);
        assert!(s.open, "清空搜索后应恢复导航页原展开状态");
    }

    #[test]
    fn allows_manual_sidebar_toggle_during_search_and_keeps_manual_collapse() {
        let mut s = SidebarState::new();

        // 搜索期间手动展开侧栏后，下一帧持续搜索不应被强制收起。
        s.on_search_change(true, View::Home);
        assert!(!s.open);
        s.toggle(View::Home);
        assert!(s.open, "搜索期间允许手动展开侧栏");
        s.on_search_change(true, View::Home);
        assert!(s.open, "手动展开后下一帧不应被覆盖收起");

        // 点击侧栏切到其他导航页并清空搜索后保持展开。
        s.on_view_change(View::Home, View::Settings);
        s.on_search_change(false, View::Settings);
        assert!(s.open);
        assert!(s.nav_open);

        // 若导航页原本就已手动收起，搜索再清空后仍保持收起。
        s.toggle(View::Settings);
        assert!(!s.open);
        assert!(!s.nav_open);
        s.on_search_change(true, View::Settings);
        assert!(!s.open);
        s.on_search_change(false, View::Settings);
        assert!(!s.open, "原有手动收起偏好在清空搜索后应继续保留");
    }

    #[test]
    fn collapses_sidebar_in_file_search_view_and_restores_on_return() {
        let mut s = SidebarState::new();
        assert!(s.open);

        s.on_view_change(View::Home, View::FileSearch);
        assert!(!s.open, "进入 Search Files 视图时应自动收起主导航侧栏");

        // 从搜索态点击进入 Search Files 并清空顶栏搜索，仍保持收起。
        s.on_search_change(true, View::Home);
        s.on_view_change(View::Home, View::FileSearch);
        s.on_search_change(false, View::FileSearch);
        assert!(!s.open);

        // 返回主页后按 nav_open 恢复展开。
        s.on_view_change(View::FileSearch, View::Home);
        assert!(s.open, "从 Search Files 返回主页后应恢复侧栏");
    }

    #[test]
    fn alt_space_round_trips_and_matches_exact_combo() {
        let alt_space = Shortcut::new(Key::Space).alt();
        assert_eq!(Shortcut::parse("alt-space"), Some(alt_space));
        assert_eq!(
            Shortcut::parse(crate::store::DEFAULT_SUMMON),
            Some(alt_space)
        );
        assert_eq!(alt_space.to_text().as_deref(), Some("alt-space"));
        assert_eq!(alt_space.to_string(), "Alt+Space");
        assert_eq!(
            super::summon_tooltip(crate::store::DEFAULT_SUMMON),
            "rutools · Alt+Space 唤起"
        );
        assert!(is_alt_space(alt_space));
        assert!(!is_alt_space(alt_space.ctrl()));
        assert!(!is_alt_space(alt_space.shift()));
        assert!(!is_alt_space(Shortcut::new(Key::Space)));
    }

    #[test]
    fn preview_space_needs_result_focus_and_no_overlay_or_modifier() {
        assert!(!preview_space_eligible(
            false, false, false, false, false, false, false
        ));
        assert!(preview_space_eligible(
            true, false, false, false, false, false, false
        ));
        assert!(!preview_space_eligible(
            true, true, false, false, false, false, false
        ));
        assert!(!preview_space_eligible(
            true, false, true, false, false, false, false
        ));
        assert!(!preview_space_eligible(
            true, false, false, true, false, false, false
        ));
        assert!(!preview_space_eligible(
            true, false, false, false, true, false, false
        ));
        assert!(!preview_space_eligible(
            true, false, false, false, false, false, true
        ));
    }

    struct PreviewSpaceHarness {
        query: String,
        result_focus: bool,
        previews: usize,
    }

    impl App for PreviewSpaceHarness {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            let take_space = self.result_focus && ui.take_key(Key::Space);
            let query_before = self.query.clone();
            let input = ui.text_input(&mut self.query).autofocus().response();
            if take_space {
                self.query = query_before;
            }
            let query_changed = input.changed() && !take_space;
            if query_changed {
                self.result_focus = false;
            }
            if take_space && !query_changed {
                self.previews += 1;
            }
        }
    }

    #[test]
    fn space_is_typed_only_in_input_mode_and_consumed_space_can_be_removed_before_preview() {
        let tokens = at(DEFAULT_THEME).tokens;
        let mut target = Offscreen::new(420.0, 160.0, 1.0).unwrap();
        let mut ctx = Context::new(tokens.cpui());
        let t0 = Instant::now();

        let mut input_mode = PreviewSpaceHarness {
            query: "abc".to_string(),
            result_focus: false,
            previews: 0,
        };
        ctx.input.time = Some(t0);
        let _ = ctx.frame(&mut target, &mut input_mode);
        ctx.input.push_shortcut(Shortcut::new(Key::Space));
        ctx.input.time = Some(t0 + Duration::from_millis(16));
        let _ = ctx.frame(&mut target, &mut input_mode);
        assert_eq!(input_mode.query, "abc ");
        assert_eq!(input_mode.previews, 0);

        let mut result_mode = PreviewSpaceHarness {
            query: "abc".to_string(),
            result_focus: true,
            previews: 0,
        };
        ctx.input.time = Some(t0 + Duration::from_millis(32));
        let _ = ctx.frame(&mut target, &mut result_mode);
        ctx.input.push_shortcut(Shortcut::new(Key::Space));
        ctx.input.time = Some(t0 + Duration::from_millis(48));
        let _ = ctx.frame(&mut target, &mut result_mode);
        assert_eq!(result_mode.query, "abc");
        assert_eq!(result_mode.previews, 1);
    }

    #[test]
    fn summon_register_error_maps_to_clear_messages() {
        assert_eq!(
            summon_register_error(&DesktopError::Taken),
            "该组合键已被其他程序占用"
        );
        assert_eq!(
            summon_register_error(&DesktopError::Unsupported),
            "系统不支持注册该组合键"
        );
        assert_eq!(
            summon_register_error(&DesktopError::Unavailable("x".into())),
            "系统拒绝了该组合键，可能已被占用"
        );
    }

    #[test]
    fn virtual_list_wheel_scroll_auto_loads_all_pages_without_snapping_back() {
        struct PagedListHarness {
            total: usize,
            limit: usize,
            selected: usize,
            has_more: bool,
            scroll_selected: bool,
            last_offset: f32,
            load_triggers: usize,
        }

        impl App for PagedListHarness {
            fn ui(&mut self, ui: &mut Ui<'_>) {
                let tokens = at(DEFAULT_THEME).tokens;
                let loaded = self.limit.min(self.total);
                self.has_more = loaded < self.total;
                let meta = crate::search::launcher::FileSearchMeta {
                    loaded,
                    total: Some(self.total),
                    has_more: self.has_more,
                };
                let hits: Vec<Hit> = (0..loaded)
                    .map(|i| Hit {
                        id: format!("file:{i}"),
                        group: Group::File,
                        glyph: "文".to_string(),
                        icon: None,
                        title: format!("report_{i:03}.pdf"),
                        subtitle: "1.0 KB · D:\\docs".to_string(),
                        tag: Some("文档".to_string()),
                        target: Target::File {
                            path: std::path::PathBuf::from(format!("D:\\docs\\report_{i:03}.pdf")),
                            is_dir: false,
                        },
                    })
                    .collect();
                let rows = super::build_result_rows(&hits, true, meta, false);
                let list_resp = ui
                    .list(rows.len())
                    .estimated_row_height(48.0)
                    .w(420.0)
                    .h(300.0)
                    .show(|ui, row_idx| match &rows[row_idx] {
                        super::ResultRow::Header(title) => {
                            ui.text(title.as_str()).my(3.0);
                        }
                        super::ResultRow::Hit(pos) => {
                            let h = &hits[*pos];
                            ui.column().w_fill().pb(OPTION_ROW_GAP).children(|ui| {
                                let _ = hit_row(ui, h, *pos == self.selected, false, &tokens, None);
                            });
                        }
                        super::ResultRow::Footer(text) => {
                            ui.text(text.as_str()).my(6.0);
                        }
                    });
                if std::mem::take(&mut self.scroll_selected) {
                    let row = super::row_index_of_hit(&rows, self.selected);
                    ui.scroll_to_row(&list_resp, row);
                }
                let metrics = ui.scroll_metrics(&list_resp);
                self.last_offset = metrics.map_or(0.0, |m| m.offset);
                if self.has_more && super::should_load_more_from_metrics(metrics, false) {
                    self.limit = super::next_file_limit(self.limit);
                    self.load_triggers += 1;
                }
            }
        }

        let tokens = at(DEFAULT_THEME).tokens;
        let mut target = Offscreen::new(420.0, 300.0, 1.0).unwrap();
        let mut ctx = Context::new(tokens.cpui());
        let mut app = PagedListHarness {
            total: 260,
            limit: 60,
            selected: 0,
            has_more: true,
            scroll_selected: false,
            last_offset: 0.0,
            load_triggers: 0,
        };
        let mut now = Instant::now();
        ctx.input.time = Some(now);
        let _ = ctx.frame(&mut target, &mut app);
        assert_eq!(app.limit, 60);

        // 连续向下滚轮：即使 selected 始终为 0，滚动偏移也应持续增大而不会被拉回顶部。
        let mut saw_positive_offset = false;
        for _ in 0..40 {
            now += Duration::from_millis(16);
            ctx.input.time = Some(now);
            ctx.input.pointer = Some((200.0, 150.0));
            ctx.input.scroll = 500.0;
            let _ = ctx.frame(&mut target, &mut app);
            if app.last_offset > 100.0 {
                saw_positive_offset = true;
            }
            if !app.has_more {
                break;
            }
        }
        assert!(
            saw_positive_offset,
            "滚轮向下滚动不应被 selected=0 拉回顶部"
        );
        assert!(!app.has_more, "滚动触底应自动加载全部 260 条结果");
        assert!(app.limit >= 260);
        assert!(app.load_triggers >= 2);
    }

    #[test]
    fn hit_context_menu_opens_selects_with_keyboard_and_guards_escape() {
        use std::time::{Duration, Instant};

        use cpui::{App, Context, Key, Offscreen, Ui};

        use crate::search::launcher::{
            ActionContext, ActionKind, Group, Hit, Target, actions_with,
        };
        use crate::theme::{DEFAULT_THEME, at};

        struct HitContextMenuHarness {
            hit: Hit,
            actions: Vec<crate::search::launcher::Action>,
            menu_open: bool,
            chosen: Option<ActionKind>,
            underlying_escape_hits: usize,
        }

        impl App for HitContextMenuHarness {
            fn ui(&mut self, ui: &mut Ui<'_>) {
                let tokens = at(DEFAULT_THEME).tokens;
                if !self.menu_open && ui.take_key(Key::Escape) {
                    self.underlying_escape_hits += 1;
                }
                ui.column().fill().p(12).children(|ui| {
                    let row = hit_row(ui, &self.hit, true, false, &tokens, None);
                    let menu = super::hit_context_menu(ui, &row, &self.actions, 0);
                    self.menu_open = menu.open;
                    if let Some(kind) = menu.action {
                        self.chosen = Some(kind);
                    }
                });
            }
        }

        let hit = Hit {
            id: "file:D:\\docs\\report.pdf".to_string(),
            group: Group::File,
            glyph: "文".to_string(),
            icon: None,
            title: "report.pdf".to_string(),
            subtitle: "D:\\docs".to_string(),
            tag: Some("文档".to_string()),
            target: Target::File {
                path: std::path::PathBuf::from("D:\\docs\\report.pdf"),
                is_dir: false,
            },
        };
        let actions = actions_with(&hit, ActionContext::default());
        let tokens = at(DEFAULT_THEME).tokens;
        let mut target = Offscreen::new(420.0, 320.0, 1.0).unwrap();
        let mut ctx = Context::new(tokens.cpui());
        let mut app = HitContextMenuHarness {
            hit,
            actions,
            menu_open: false,
            chosen: None,
            underlying_escape_hits: 0,
        };
        let mut now = Instant::now();
        ctx.input.time = Some(now);
        let _ = ctx.frame(&mut target, &mut app);
        assert!(!app.menu_open);

        // 右键点击结果行，菜单应打开。
        now += Duration::from_millis(50);
        ctx.input.time = Some(now);
        ctx.input.pointer = Some((120.0, 30.0));
        ctx.input.secondary = true;
        let _ = ctx.frame(&mut target, &mut app);
        assert!(app.menu_open, "右键点击后应展开上下文菜单");

        // 连续按两次 Down 选中「定位到所在位置」，按 Enter 触发。
        for _ in 0..2 {
            now += Duration::from_millis(30);
            ctx.input.time = Some(now);
            ctx.input.keys.push(Key::Down);
            let _ = ctx.frame(&mut target, &mut app);
        }
        now += Duration::from_millis(30);
        ctx.input.time = Some(now);
        ctx.input.keys.push(Key::Enter);
        let _ = ctx.frame(&mut target, &mut app);
        assert_eq!(app.chosen, Some(ActionKind::Reveal));
        assert!(!app.menu_open, "选择动作后菜单应关闭");

        // 再次右键打开菜单后按 Esc：应关闭菜单而不触发底层 Escape 处理。
        now += Duration::from_millis(50);
        ctx.input.time = Some(now);
        ctx.input.pointer = Some((120.0, 30.0));
        ctx.input.secondary = true;
        let _ = ctx.frame(&mut target, &mut app);
        assert!(app.menu_open);

        now += Duration::from_millis(30);
        ctx.input.time = Some(now);
        ctx.input.keys.push(Key::Escape);
        let _ = ctx.frame(&mut target, &mut app);
        assert!(!app.menu_open, "按 Esc 后菜单应关闭");
        assert_eq!(app.underlying_escape_hits, 0, "Esc 不应穿透到底层");
    }

    #[test]
    fn brand_bitmaps_decode_all_sizes() {
        assert!(
            super::app_icon().is_some(),
            "assets/rutools.ico 应能成功解码为应用图标"
        );
        let bitmaps = super::brand_bitmaps().expect("品牌图标缓存应成功初始化");
        assert_eq!(bitmaps.full.size(), (256, 256));
        assert_eq!(bitmaps.medium.size(), (128, 128));
        assert_eq!(bitmaps.small.size(), (48, 48));
    }

    #[test]
    fn window_backdrop_fills_frame_in_both_themes() {
        struct BackdropHarness {
            theme: usize,
            inner_rect: Rect,
            clicked: bool,
        }

        impl App for BackdropHarness {
            fn ui(&mut self, ui: &mut Ui<'_>) {
                let tokens = at(self.theme).tokens;
                super::window_shell(ui, &tokens, false).children(|ui| {
                    let (_, resp) = ui.row().fill().children_with_response(|ui| {
                        ui.spacer();
                    });
                    self.inner_rect = resp.rect();
                    if resp.clicked() {
                        self.clicked = true;
                    }
                });
            }
        }

        for (theme_idx, pack) in THEMES.iter().enumerate() {
            let tokens = pack.tokens;
            let mut target = Offscreen::new(900.0, 600.0, 1.0).unwrap();
            let mut ctx = Context::new(tokens.cpui());
            let mut app = BackdropHarness {
                theme: theme_idx,
                inner_rect: Rect::default(),
                clicked: false,
            };
            let t0 = Instant::now();
            ctx.input.time = Some(t0);
            let _ = ctx.frame(&mut target, &mut app);
            assert!(
                app.inner_rect.w >= 896.0 && app.inner_rect.h >= 596.0,
                "{} 主题下前景容器未铺满窗口: {:?}",
                pack.id,
                app.inner_rect
            );

            ctx.input.pointer = Some((450.0, 300.0));
            ctx.input.pressed = true;
            ctx.input.down = true;
            ctx.input.time = Some(t0 + Duration::from_millis(16));
            let _ = ctx.frame(&mut target, &mut app);
            ctx.input.released = true;
            ctx.input.down = false;
            ctx.input.time = Some(t0 + Duration::from_millis(32));
            let _ = ctx.frame(&mut target, &mut app);
            assert!(app.clicked, "{} 主题下窗口外壳不应拦截前景点击", pack.id);
        }
    }

    #[test]
    fn sanitize_main_size_respects_defaults_and_bounds() {
        assert_eq!(super::sanitize_main_size(None), super::MAIN_SIZE);
        assert_eq!(
            super::sanitize_main_size(Some((1280, 820))),
            (1280.0, 820.0)
        );
        assert_eq!(
            super::sanitize_main_size(Some((320, 200))),
            super::MAIN_MIN_SIZE
        );
        assert_eq!(
            super::sanitize_main_size(Some((12000, 9000))),
            super::MAIN_MAX_STORED_SIZE
        );
    }

    #[test]
    fn clamp_main_size_to_work_area_handles_smaller_screens() {
        let large = Rect::new(0.0, 0.0, 1920.0, 1040.0);
        assert_eq!(
            super::clamp_main_size_to_work_area((1200.0, 800.0), large),
            (1200.0, 800.0)
        );
        assert_eq!(
            super::clamp_main_size_to_work_area((2400.0, 1400.0), large),
            (1920.0, 1040.0)
        );
        assert_eq!(
            super::clamp_main_size_to_work_area((500.0, 300.0), large),
            super::MAIN_MIN_SIZE
        );
        // 极端小工作区时上限优先，不能超过屏幕可用区域。
        let tiny = Rect::new(0.0, 0.0, 640.0, 420.0);
        assert_eq!(
            super::clamp_main_size_to_work_area((900.0, 600.0), tiny),
            (640.0, 420.0)
        );
    }

    #[test]
    fn simulated_maximize_exits_on_manual_resize_and_restores_saved_size() {
        struct MaximizeHarness {
            step_idx: usize,
            state_size: (f32, f32),
            maximized: bool,
            restore_size: Option<(f32, f32)>,
            maximized_size: Option<(f32, f32)>,
            maximize_pending: Option<(f32, f32)>,
        }

        impl MaximizeHarness {
            fn sync(&mut self, current: (f32, f32)) {
                if self.maximized {
                    if let Some(prev) = self.maximize_pending {
                        let reached_target = self
                            .maximized_size
                            .is_some_and(|target| !super::size_differs(current, target, 2.0));
                        if reached_target || super::size_differs(current, prev, 2.0) {
                            self.maximize_pending = None;
                            self.maximized_size = Some(current);
                        }
                    } else if let Some(max_size) = self.maximized_size
                        && super::size_differs(current, max_size, 2.0)
                    {
                        self.maximized = false;
                        self.restore_size = None;
                        self.maximized_size = None;
                        self.state_size = (
                            current.0.round().max(super::MAIN_MIN_SIZE.0),
                            current.1.round().max(super::MAIN_MIN_SIZE.1),
                        );
                    }
                } else if super::size_differs(current, self.state_size, 0.5) {
                    self.state_size = (
                        current.0.round().max(super::MAIN_MIN_SIZE.0),
                        current.1.round().max(super::MAIN_MIN_SIZE.1),
                    );
                }
                self.step_idx += 1;
            }
        }

        // 先手动缩放到 1120x740，再进入模拟最大化（目标 1920x1040）。
        let mut h = MaximizeHarness {
            step_idx: 0,
            state_size: (1120.0, 740.0),
            maximized: true,
            restore_size: Some((1120.0, 740.0)),
            maximized_size: Some((1920.0, 1040.0)),
            maximize_pending: Some((1120.0, 740.0)),
        };

        // 刚发出最大化请求时，下一帧仍可能读到旧尺寸 1120x740，不应误退出最大化。
        h.sync((1120.0, 740.0));
        assert!(h.maximized);
        assert!(h.maximize_pending.is_some());

        // 到达目标尺寸后清除 pending 并记录最大化尺寸。
        h.sync((1920.0, 1040.0));
        assert!(h.maximized);
        assert!(h.maximize_pending.is_none());
        assert_eq!(h.maximized_size, Some((1920.0, 1040.0)));
        assert_eq!(h.restore_size, Some((1120.0, 740.0)));

        // 用户在最大化态拖边缩放到 1400x860，应自动退出模拟最大化并更新尺寸。
        h.sync((1400.0, 860.0));
        assert!(!h.maximized);
        assert_eq!(h.state_size, (1400.0, 860.0));
        assert_eq!(h.restore_size, None);
    }

    #[test]
    fn switching_theme_to_lumina_applies_immediately_without_fade_loop() {
        struct SwitchHarness {
            dark: bool,
            switch_now: bool,
        }

        impl App for SwitchHarness {
            fn ui(&mut self, ui: &mut Ui<'_>) {
                if self.switch_now {
                    self.switch_now = false;
                    self.dark = true;
                    super::apply_cpui_theme(ui, &crate::theme::LUMINA);
                }
                let tokens = if self.dark {
                    crate::theme::LUMINA
                } else {
                    crate::theme::MONOLITH
                };
                super::window_shell(ui, &tokens, false).children(|ui| {
                    ui.text("主题切换测试");
                });
            }
        }

        let mut target = Offscreen::new(900.0, 600.0, 2.0).unwrap();
        let mut ctx = Context::new(crate::theme::MONOLITH.cpui());
        let mut app = SwitchHarness {
            dark: false,
            switch_now: false,
        };
        let t0 = Instant::now();
        ctx.input.time = Some(t0);
        let _ = ctx.frame(&mut target, &mut app);
        assert!(!ctx.theme().is_dark());

        app.switch_now = true;
        ctx.input.time = Some(t0 + Duration::from_millis(16));
        let _ = ctx.frame(&mut target, &mut app);
        assert!(ctx.theme().is_dark(), "切换后应立即进入深色主题");
        assert_eq!(ctx.theme().background, crate::theme::LUMINA.bg);

        ctx.input.time = Some(t0 + Duration::from_millis(32));
        let _ = ctx.frame(&mut target, &mut app);
        ctx.input.time = Some(t0 + Duration::from_millis(48));
        let idle = ctx.frame(&mut target, &mut app);
        assert!(
            !idle.repaint && idle.damaged == 0.0,
            "切换到深色后不应继续触发 theme_fade 全窗重绘: repaint={}, damaged={}",
            idle.repaint,
            idle.damaged
        );
    }
}
