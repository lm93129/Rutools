// release 用 Windows GUI 子系统，双击 exe 不再弹控制台黑窗；
// debug 构建保留控制台，方便看 eprintln! 诊断（托盘 / 热键注册失败等）。
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod about;
mod apps;
mod autostart;
mod bookmarks;
mod clipboard;
mod dib;
mod filequery;
mod finder;
mod fullscreen;
mod items;
mod launcher;
mod plugins;
mod preview;
mod search;
mod settings;
mod store;
mod syssettings;
mod theme;
mod tools;
mod winsearch;
mod winx;

use cpui::{
    App, AppControl, Bitmap, Color, ColorStop, CursorIcon, DragOut, GradientShape, Key, KeyCode,
    Mods, Options, Rect, Response, Shortcut, Sizing, Ui, Window,
};
use cpui_desktop::{
    Acquired, Event as DesktopEvent, GlobalShortcuts, SingleInstance, Tray, TrayEvent, TrayItem,
    TrayMenu,
};

use items::Item;
use launcher::{ActionKind, Hit, Launcher};
use plugins::{
    PLUGINS, PluginKind, math::calc::CalculatorState, media::color::ColorState, media::qr::QrState,
    network::hosts::HostsState,
};
use store::Store;
use theme::{Tokens, font_px};

/// 侧栏：图标、名称、对应分类。分类顺序与 plugins::CATEGORIES 保持一致。
const NAV: [(&str, &str, Option<&str>); 12] = [
    ("⌂", "主页", None),
    ("▦", "插件市场", None),
    ("⌘", "加密安全", Some(plugins::category::CRYPTO)),
    ("⇄", "格式转换", Some(plugins::category::CONVERTER)),
    ("◫", "Web 开发", Some(plugins::category::WEB)),
    ("▣", "图像媒体", Some(plugins::category::MEDIA)),
    ("⚒", "开发工具", Some(plugins::category::DEV)),
    ("◉", "网络工具", Some(plugins::category::NETWORK)),
    ("∑", "数学计算", Some(plugins::category::MATH)),
    ("◷", "测量计时", Some(plugins::category::MEASUREMENT)),
    ("¶", "文本处理", Some(plugins::category::TEXT)),
    ("◍", "数据校验", Some(plugins::category::DATA)),
];

const MAIN_SIZE: (f32, f32) = (900.0, 600.0);
/// 主工作台在显示器可用区域里的落点：0.5 就是正中。
const MAIN_TOP: f32 = 0.5;
const PALETTE_W: f32 = 726.0;
/// 空查询时收起为单行紧凑搜索条（面板内边距 12 + 行内边距 16 + 输入框高度）。
const PALETTE_COMPACT_H: f32 = 64.0;
const PALETTE_EXPANDED_H: f32 = 456.0;
/// 悬浮条在显示器可用区域里的落点：按展开高度算顶部位置，输入展开时不跳动。
const PALETTE_TOP: f32 = 0.40;
const PREVIEW_SIZE: (u32, u32) = (820, 560);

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

fn preview_window() -> Window {
    Window::named("file-preview")
}

fn preview_options(position: (f32, f32)) -> Options {
    theme::ui_font(
        Options::new("rutools 文件预览")
            .size(PREVIEW_SIZE.0, PREVIEW_SIZE.1)
            .position(position.0, position.1)
            .decorations(false)
            .transparent(true)
            .always_on_top(true)
            .skip_taskbar(true)
            .resizable(false)
            .visible(true),
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum View {
    Home,
    Market,
    Category(&'static str),
    Plugin(usize),
    FileSearch,
    Settings,
    About,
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
    hits_version: u64,
    content_search: bool,
}

struct CachedSearch {
    key: SearchCacheKey,
    hits: Vec<Hit>,
    query_ms: f32,
    cached_at: std::time::Instant,
}

struct State {
    view: View,
    /// 当前主题在 `theme::THEMES` 中的下标。
    theme: usize,
    /// 设置页当前分页：0 常规与外观、1 快捷键、2 内置插件、3 隐私与权限、4 工具与存储。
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
    instance: SingleInstance,
    tray: Option<Tray>,
    tray_tried: bool,
    /// 已经设过系统圆角的窗口句柄：DWM 属性每个窗口设一次就够。
    rounded: Vec<isize>,
    /// 主窗下一次绘制时重新居中（只在它从隐藏恢复时置位）。
    place_main: bool,
    /// 悬浮条下一次绘制时重新摆到中间偏上（同上）。
    place_palette: bool,
    /// 主窗当前是否可见。CPUI 不提供可见性查询，这里按我们自己的显示 / 隐藏调用记账。
    main_visible: bool,
    /// 透明主窗采用工作区尺寸/位置模拟最大化（避开 Win32 SW_MAXIMIZE 的 8px 外溢导致
    /// cpui-render 的 Layered::present 跳过提交）。
    main_maximized: bool,
    main_restore_pos: Option<(f32, f32)>,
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
    /// 索引版本：应用、剪贴板、文件、设置或使用记录有更新时自增，用来让结果缓存失效。
    hits_version: u64,
    /// 搜索结果缓存：避免鼠标移动或重绘时每帧重跑检索与数百次 metadata 查询。
    search_cache: Option<CachedSearch>,
    /// 动作面板是否展开，以及当前选中的动作。
    action_panel: bool,
    action_index: usize,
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
    /// 文件模式下的类型筛选下标：0=全部，1..7 对应 FileKind::ALL。
    file_kind: usize,
    /// 文件模式下的排序方式。
    file_sort: finder::FileSort,
    /// 文件预览浮窗的内容；Some 表示有可显示的结果。
    preview: Option<preview::PreviewState>,
    /// 后台预览解码接收通道，避免大图/磁盘读取阻塞 UI 主线程。
    preview_rx: Option<std::sync::mpsc::Receiver<preview::PreviewState>>,
    /// 预览浮窗打开时的屏幕位置（在 UI 线程算好，创建窗口时必须给定）。
    preview_pos: (f32, f32),
    /// 下一次 update 创建并聚焦预览浮窗。
    want_preview: bool,
    /// 下一次 update 关闭预览浮窗。
    close_preview: bool,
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

/// 一条统一搜索结果：图标 + 标题/副标题 + 来源标签。
fn hit_row(
    ui: &mut Ui<'_>,
    hit: &Hit,
    active: bool,
    selected_multi: bool,
    t: &Tokens,
    thumb: Option<&Bitmap>,
) -> Response {
    let clear = Color::hex(0x000000).alpha(0.0);
    let (_, resp) = ui
        .row()
        .w_fill()
        .items_center()
        .gap(10)
        .px(10)
        .py(6)
        .rounded(t.radius_md)
        .bg(if active {
            t.selected
        } else if selected_multi {
            t.glass_strong
        } else {
            clear
        })
        .hover(|s| s.bg(t.glass_strong))
        .children_with_response(|ui| {
            if let Some(bitmap) = thumb {
                ui.image(bitmap).size(28, 28);
            } else {
                t.card(ui.row().size(28, 28).justify_center().items_center(), 8.0)
                    .children(|ui| {
                        ui.text(hit.glyph.as_str())
                            .text_size(font_px(11.0))
                            .text_color(t.accent);
                    });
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
                ui.text("✓").text_size(font_px(10.0)).text_color(t.accent);
            }
            ui.text(hit.tag.as_deref().unwrap_or(hit.group.label()))
                .text_size(font_px(9.0))
                .text_color(t.muted);
        });
    resp
}

fn calc_paper_plugin_index() -> Option<usize> {
    PLUGINS.iter().position(|p| p.id == "math-evaluator")
}

fn hit_file_path(hit: &Hit) -> Option<&std::path::PathBuf> {
    match &hit.target {
        launcher::Target::File { path, .. } => Some(path),
        _ => None,
    }
}

impl State {
    fn tokens(&self) -> Tokens {
        theme::at(self.theme)
            .tokens
            .with_accent(theme::accent_color(&self.store.accent))
    }

    /// 呼出主工作台：同时关闭悬浮条，确保屏幕上只保留一个窗口。
    /// 从隐藏恢复时标记重新居中，已经可见的窗口不动，免得把用户自己拖到的位置拽回来。
    fn show_main(&mut self, app: &mut AppControl<'_>) {
        self.dismiss_palette_window(app);
        if !self.main_visible {
            self.remember_focus();
            self.refresh_context(app.waker());
            self.main_visible = true;
            self.place_main = true;
        }
        app.show_window(Window::MAIN);
        app.focus_window(Window::MAIN);
    }

    /// 同 [`State::show_main`]，但带上桌面交给第二次启动的激活令牌。
    fn focus_main(&mut self, app: &mut AppControl<'_>, token: Option<&str>) {
        self.dismiss_palette_window(app);
        if !self.main_visible {
            self.main_visible = true;
            self.place_main = true;
        }
        app.focus_window_with_token(Window::MAIN, token);
    }

    /// 收起主工作台：隐藏窗口并把焦点还给唤起前的窗口。
    fn hide_main_window(&mut self, app: &mut AppControl<'_>) {
        if !self.main_visible {
            return;
        }
        self.main_visible = false;
        self.action_panel = false;
        self.hide_main = false;
        app.hide_window(Window::MAIN);
        self.restore_focus();
    }

    fn dismiss_palette_window(&mut self, app: &mut AppControl<'_>) {
        self.close_palette = false;
        self.palette_restore_focus = false;
        self.palette_visible = false;
        self.action_panel = false;
        if app.windows().contains(&palette_window()) {
            app.close_window(palette_window());
        }
    }

    /// 呼出悬浮条：隐藏主工作台，只显示单个紧凑悬浮条。
    fn show_palette(&mut self, app: &mut AppControl<'_>) {
        if !self.palette_visible && !self.main_visible {
            self.remember_focus();
            self.refresh_context(app.waker());
        }
        if self.main_visible {
            self.main_visible = false;
            self.action_panel = false;
            app.hide_window(Window::MAIN);
        }
        self.close_palette = false;
        self.palette_restore_focus = false;
        self.palette_reset = true;
        self.palette_height = PALETTE_COMPACT_H;
        self.palette_visible = true;
        if !app.windows().contains(&palette_window()) {
            self.place_palette = true;
            app.open_window(palette_window(), palette_options(PALETTE_COMPACT_H));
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

    /// 收起悬浮条：关闭浮窗，并把焦点还给唤起前的窗口。
    fn hide_palette(&mut self, ui: &mut Ui<'_>) {
        self.palette_visible = false;
        self.action_panel = false;
        self.close_palette = true;
        self.palette_restore_focus = true;
        ui.waker().wake();
    }

    /// 启动候选后收起悬浮条：焦点交给目标应用，不还原。
    fn hide_palette_after_launch(&mut self, ui: &mut Ui<'_>) {
        self.palette_visible = false;
        self.action_panel = false;
        self.focus_return = None;
        self.palette_restore_focus = false;
        self.close_palette = true;
        ui.waker().wake();
    }

    /// 记下唤起前的前台窗口；两个窗口都不可见时才记录，避免把自己的窗口记进去。
    fn remember_focus(&mut self) {
        if let Some(hwnd) = winx::foreground_window() {
            self.focus_return = Some(hwnd);
        }
    }

    /// 唤出时采集上下文：先同步读取剪贴板目录，若前台是资源管理器则后台异步查询其目录，不阻塞唤起。
    fn refresh_context(&mut self, waker: cpui::Waker) {
        self.context_dir = None;
        self.context_source = "";
        self.context_rx = None;
        if let Some(dir) = winx::clipboard_directory() {
            self.context_dir = Some(dir);
            self.context_source = "剪贴板";
        }
        if let Some(hwnd) = self.focus_return
            && let Some(class) = winx::window_class_name(hwnd)
            && (class == "CabinetWClass" || class == "ExploreWClass")
        {
            self.context_seq = self.context_seq.wrapping_add(1);
            let seq = self.context_seq;
            let (tx, rx) = std::sync::mpsc::channel();
            std::thread::spawn(move || {
                let dir = winx::explorer_folder_for_window(hwnd);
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
    }

    /// 带短期缓存的统一检索：索引与条件未变时直接复用上一帧结果。
    fn cached_search(&mut self, surface: u8, raw: &str, opts: launcher::SearchOptions) -> Vec<Hit> {
        let parsed = search::parse(raw);
        let bypass =
            parsed.mode == search::Mode::Content && self.launcher.content_pending(&parsed.text);
        let key = SearchCacheKey {
            surface,
            query: raw.to_string(),
            file_kind: self.file_kind,
            file_sort: self.file_sort,
            hits_version: self.hits_version,
            content_search: self.store.content_search,
        };
        if !bypass
            && let Some(cached) = &self.search_cache
            && cached.key == key
            && cached.cached_at.elapsed() < std::time::Duration::from_secs(3)
        {
            self.query_ms = cached.query_ms;
            return cached.hits.clone();
        }
        let started = std::time::Instant::now();
        let now = store::now_secs();
        let hits = self.launcher.search(raw, &self.store, now, opts);
        let ms = started.elapsed().as_secs_f32() * 1000.0;
        self.query_ms = ms;
        if !bypass {
            self.search_cache = Some(CachedSearch {
                key,
                hits: hits.clone(),
                query_ms: ms,
                cached_at: std::time::Instant::now(),
            });
        }
        hits
    }

    /// 把焦点还给唤起前的窗口。
    fn restore_focus(&mut self) {
        if let Some(hwnd) = self.focus_return.take() {
            winx::activate_window(hwnd);
        }
    }

    /// 切换界面字号档位：写入状态、改全局换算，并同步 CPUI 内建控件的字号。
    fn switch_font_scale(&mut self, index: usize, ui: &mut Ui<'_>) {
        self.store.set_font_scale(index);
        theme::set_font_scale(self.store.font_scale);
        self.apply_theme(ui);
        ui.request_repaint();
    }

    /// 把当前主题（含主题色覆盖）同步给 CPUI 内建控件。
    fn apply_theme(&self, ui: &mut Ui<'_>) {
        let tokens = self.tokens();
        ui.set_themes(tokens.cpui(), tokens.cpui());
        ui.request_repaint();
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

    /// 注册一个全局唤醒组合键；失败时打印原因并返回 false。
    fn try_register_summon(&mut self, value: &str) -> bool {
        let Some(shortcut) = Shortcut::parse(value) else {
            self.hotkey_ok = false;
            return false;
        };
        match self.shortcuts.register(shortcut, "唤起 rutools") {
            Ok(()) => {
                self.hotkey_ok = true;
                true
            }
            Err(e) => {
                eprintln!("global shortcut register failed: {e}");
                self.hotkey_ok = false;
                false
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
        ui.clear_focus();
        ui.request_repaint();
    }

    fn cancel_capture(&mut self, ui: &mut Ui<'_>) {
        if self.capture == Some(Capture::Summon) {
            let value = self.store.keys.summon.clone();
            self.try_register_summon(&value);
        }
        self.capture = None;
        self.capture_error = None;
        ui.request_repaint();
    }

    fn clear_shortcut(&mut self, target: Capture, ui: &mut Ui<'_>) {
        if target == Capture::Summon {
            self.unregister_summon();
        }
        self.store.set_key(target.key_name(), "");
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
        match target {
            Capture::Summon => {
                let old = self.store.keys.summon.clone();
                self.unregister_summon();
                if !self.try_register_summon(&text) {
                    // 新组合被系统拒绝时，恢复旧组合，录制框保持打开。
                    self.try_register_summon(&old);
                    return Err("系统拒绝了该组合键，可能已被占用".to_string());
                }
                self.store.set_key("summon", &text);
            }
            _ => self.store.set_key(target.key_name(), &text),
        }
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
        if self.try_register_summon(store::DEFAULT_SUMMON) {
            self.store.set_key("summon", store::DEFAULT_SUMMON);
            ui.toast("全局唤醒已恢复默认").key("settings-toast");
        } else {
            self.try_register_summon(&old);
            ui.toast("默认组合键注册失败，已恢复原设置")
                .key("settings-toast");
        }
        ui.request_repaint();
    }

    fn reset_all_shortcuts(&mut self, ui: &mut Ui<'_>) {
        let old = self.store.keys.summon.clone();
        self.unregister_summon();
        self.store.reset_all_keys();
        let summon = self.store.keys.summon.clone();
        if !self.try_register_summon(&summon) {
            // 默认组合被占用时保留原来的全局热键，其它快捷键仍恢复默认。
            self.store.set_key("summon", &old);
            self.try_register_summon(&old);
            ui.toast("默认全局热键注册失败，已保留原全局热键")
                .key("settings-toast");
        } else {
            ui.toast("快捷键已全部恢复默认").key("settings-toast");
        }
        ui.request_repaint();
    }

    /// 切换主工作台最大化/还原：用显示器可用区域的位置与尺寸实现无边框铺满，
    /// 避免透明分层窗口在 Win32 `SW_MAXIMIZE` 时因 8px 窗口外溢触发 `Layered::present` 跳过绘制。
    fn toggle_main_maximize(&mut self, ui: &mut Ui<'_>) {
        if self.main_maximized {
            self.main_maximized = false;
            ui.set_window_size(MAIN_SIZE.0, MAIN_SIZE.1);
            if let Some((x, y)) = self.main_restore_pos.take() {
                ui.set_window_position(x.round(), y.round());
            } else {
                place_window_at(ui, MAIN_SIZE.1, MAIN_TOP);
            }
        } else if let Some(monitor) = current_monitor(ui) {
            let area = monitor.work_area;
            self.main_restore_pos = ui.window_position();
            self.main_maximized = true;
            ui.set_window_position(area.x.round(), area.y.round());
            ui.set_window_size(area.w.round(), area.h.round());
        }
        ui.request_repaint();
    }

    /// 录制快捷键覆盖层：只绘制它，不画主界面，避免输入被搜索框等控件吃掉。
    fn capture_ui(&mut self, ui: &mut Ui<'_>) {
        let tokens = self.tokens();
        let Some(target) = self.capture else { return };
        ui.clear_focus();
        if let Some(shortcut) = ui.input().shortcuts.first().copied() {
            let plain = shortcut.mods == Mods::default();
            if plain && shortcut.key == KeyCode::Named(Key::Escape) {
                self.cancel_capture(ui);
            } else if plain && matches!(shortcut.key, KeyCode::Named(Key::Backspace | Key::Delete))
            {
                self.clear_capture(ui);
            } else if let Err(e) = self.finish_capture(shortcut, ui) {
                self.capture_error = Some(e);
                ui.request_repaint();
            }
        }
        let display = self.capture_value(target);
        let display = Shortcut::parse(&display)
            .map(|shortcut| shortcut.to_string())
            .unwrap_or_else(|| "未设置".to_string());
        let error = self.capture_error.clone();
        let mut cancel = false;
        let mut clear = false;
        let maximized = self.main_maximized;
        window_shell(ui, &tokens, maximized).children(|ui| {
            let scrim = ui
                .row()
                .fill()
                .justify_center()
                .items_center()
                .bg(Color::hex(0x000000).alpha(0.24));
            let scrim = if maximized {
                scrim
            } else {
                scrim.rounded(tokens.radius)
            };
            scrim.children(|ui| {
                tokens
                    .card(ui.column().w(420).p(24).gap(12), tokens.radius)
                    .children(|ui| {
                        ui.row().items_center().gap(7).children(|ui| {
                            ui.row().size(7, 7).rounded(3.5).bg(tokens.danger);
                            ui.text("录制快捷键")
                                .text_size(font_px(tokens.font_heading))
                                .font_weight(tokens.title_weight())
                                .letter_spacing(tokens.title_tracking())
                                .text_color(tokens.text);
                        });
                        ui.text(format!("正在设置「{}」", target.title()))
                            .text_size(font_px(10.0))
                            .text_color(tokens.muted);
                        ui.row().w_fill().justify_center().children(|ui| {
                            if display == "未设置" {
                                ui.text("未设置")
                                    .text_size(font_px(12.0))
                                    .text_color(tokens.muted);
                            } else {
                                settings::keycap_combo(ui, &tokens, &display);
                            }
                        });
                        ui.text("按下新的组合键 · Esc 取消 · Backspace 清除")
                            .text_size(font_px(9.0))
                            .text_color(tokens.muted);
                        if target == Capture::Summon {
                            ui.text("录制期间旧全局热键已暂停，取消后会恢复")
                                .text_size(font_px(9.0))
                                .text_color(tokens.muted);
                        }
                        if let Some(error) = error {
                            ui.text(error)
                                .text_size(font_px(9.0))
                                .text_color(tokens.danger);
                        }
                        ui.row().w_fill().justify_end().gap(8).children(|ui| {
                            if ui.button("取消").outline().clicked() {
                                cancel = true;
                            }
                            if display != "未设置" && ui.button("清除").danger().outline().clicked()
                            {
                                clear = true;
                            }
                        });
                    });
            });
        });
        if cancel {
            self.cancel_capture(ui);
        } else if clear {
            self.clear_capture(ui);
        }
    }

    /// 剪贴板图片的缩略图（按 hash 查）。
    fn clip_thumb(&self, hash: u64) -> Option<Bitmap> {
        let index = self
            .launcher
            .clips
            .entries()
            .iter()
            .position(|entry| entry.hash == hash)?;
        let (width, height, rgba) = self.launcher.clips.thumbnail(index, 28)?;
        Bitmap::from_rgba(width, height, rgba)
    }

    /// 条目是否可用：工作台条目均来自 `src/plugins/`，可在设置里启停。
    fn item_enabled(&self, item: &Item) -> bool {
        self.store.plugin_enabled(item.id)
    }

    fn open_item(&mut self, ui: &mut Ui<'_>, item: &Item) {
        if !self.item_enabled(item) {
            self.view = View::Settings;
            self.settings_tab = 2;
            self.search.clear();
            self.last_launch = Some(format!("已停用：{}", item.title));
            ui.toast(format!("{} 已停用，先在设置中启用", item.title));
            ui.request_repaint();
            return;
        }
        self.view = View::Plugin(item.plugin);
        self.search.clear();
        self.store.record(item.id, store::now_secs());
        self.last_launch = Some(format!("已打开 {}", item.title));
        ui.request_repaint();
    }

    fn main_ui(&mut self, ui: &mut Ui<'_>) {
        // 从隐藏恢复的第一帧：CPUI 会在窗口真正显示之前应用这次移动。
        if std::mem::take(&mut self.place_main) && !self.main_maximized {
            place_window(ui, MAIN_TOP);
        }
        if self.capture.is_some() {
            self.capture_ui(ui);
            return;
        }
        if std::mem::take(&mut self.hide_main) {
            self.main_visible = false;
            self.action_panel = false;
            ui.hide_window();
            self.restore_focus();
        }
        ui.set_toast_position(cpui::ToastPosition::BottomRight);
        ui.set_toast_insets(cpui::Edges {
            bottom: 54.0,
            right: 14.0,
            ..cpui::Edges::default()
        });
        if let Some(toast) = self.pending_toast.take() {
            ui.toast(toast);
        }
        if !self.hotkey_ok && !self.hotkey_warned {
            self.hotkey_warned = true;
            ui.toast("全局热键未注册，可能已被占用；到设置 → 快捷键换一个");
        }
        // 拖到窗口上的文件：接管这一帧，给出打开/定位/复制路径。
        let dropped = ui.dropped_files().to_vec();
        if !dropped.is_empty() {
            self.dropped = dropped;
            self.search.clear();
        }
        if !self.dropped.is_empty() {
            let tokens = self.tokens();
            self.dropped_ui(ui, &tokens);
            return;
        }
        let open_settings = Shortcut::parse(&self.store.keys.open_settings);
        let focus_search = Shortcut::parse(&self.store.keys.focus_search);
        let open_palette = Shortcut::parse(&self.store.keys.palette);
        if let Some(shortcut) = open_settings
            && ui.shortcut_pressed(shortcut)
        {
            self.view = View::Settings;
            self.search.clear();
            ui.request_repaint();
        }
        if let Some(shortcut) = open_palette
            && ui.shortcut_pressed(shortcut)
        {
            self.open_palette(ui);
        }
        let page_blocks_escape = matches!(self.view, View::Plugin(i)
            if self.pages.get(i).and_then(|p| p.as_deref()).is_some_and(|p| p.blocks_escape()));
        if !self.quit_ask && !self.clear_ask && !page_blocks_escape && ui.take_key(Key::Escape) {
            if !self.dropped.is_empty() {
                self.dropped.clear();
            } else if self.action_panel {
                self.action_panel = false;
            } else if !self.search.is_empty() {
                self.search.clear();
            } else if self.view != View::Home {
                self.view = View::Home;
            } else {
                self.hide_main = true;
            }
            ui.request_repaint();
        }
        let tokens = self.tokens();
        let text = tokens.text;
        let muted = tokens.muted;
        let accent = tokens.accent;

        let maximized = self.main_maximized;
        let mut toggle_max = false;
        window_shell(ui, &tokens, maximized).children(|ui| {
            // ── 顶栏：贴合窗口边缘，未最大化时整条可拖动 ──
            let topbar = ui.row().w_fill().items_center().gap(10).px(14).py(9);
            let topbar = if maximized {
                topbar
            } else {
                topbar.drag_window()
            };
            let submitted = topbar.children(|ui| {
                logo_marks(ui, 6.0, tokens.primary);
                ui.text("RUTOOLS")
                    .text_size(font_px(15.0))
                    .font_bold()
                    .letter_spacing(tokens.title_tracking())
                    .text_color(text);
                let search = ui
                    .text_input(&mut self.search)
                    .placeholder("搜索应用、书签、插件与文件 · > @ # ~文件 ?内容 = · 本地搜索 / find")
                    .w_fill()
                    .response();
                if let Some(shortcut) = focus_search
                    && ui.shortcut_pressed(shortcut)
                {
                    ui.focus(&search);
                }
                let (_, chip) = tokens
                    .card(ui.row().items_center().gap(4).px(10).py(5), 12.0)
                    .children_with_response(|ui| {
                        ui.text("▭").text_size(font_px(10.0)).text_color(accent);
                        ui.text("悬浮条").text_size(font_px(11.0)).text_color(muted);
                    });
                if chip.clicked() {
                    self.open_palette(ui);
                }
                if window_controls(ui, &tokens, maximized) {
                    toggle_max = true;
                }
                search.submitted()
            });
            ui.separator();

            // ── 主体：侧栏 + 正文，细分隔线衔接 ──
            ui.row()
                .w_fill()
                .h_fill()
                .gap(0)
                .items_start()
                .children(|ui| {
                    self.sidebar(ui, &tokens);
                    ui.vertical_separator();
                    ui.column()
                        .w_fill()
                        .h_fill()
                        .p(14)
                        .gap(8)
                        .children(|ui| {
                            if !self.search.trim().is_empty() {
                                self.search_ui(ui, submitted, &tokens);
                            } else {
                                match self.view {
                                    View::Home => self.home_ui(ui, &tokens),
                                    View::Market => self.market_ui(ui, &tokens),
                                    View::Category(cat) => self.category_ui(ui, cat, &tokens),
                                    View::Plugin(i) => self.plugin_ui(ui, i, &tokens),
                                    View::FileSearch => self.file_search_view(ui, &tokens),
                                    View::Settings => settings::ui(self, ui, &tokens),
                                    View::About => about::ui(ui, &tokens),
                                }
                            }
                        });
                });
            ui.separator();

            // ── 页脚 ──
            ui.row()
                .w_fill()
                .items_center()
                .justify_between()
                .px(14)
                .py(7)
                .children(|ui| {
                    let status = match &self.last_launch {
                        Some(message) => message.clone(),
                        None => {
                            let total = items::all().len();
                            let available = items::all()
                                .iter()
                                .filter(|item| self.item_enabled(item))
                                .count();
                            let note = self
                                .launcher
                                .files
                                .note()
                                .map(|note| format!(" · {note}"))
                                .unwrap_or_default();
                            format!(
                                "rutools · {} 个应用 · {available}/{total} 个插件可用 · 搜索 {:.1} ms · 内存 {:.0} MB{note}",
                                self.launcher.apps.apps.len(),
                                self.query_ms,
                                winx::working_set_mb()
                            )
                        }
                    };
                    ui.text(status).text_size(font_px(10.0)).text_color(
                        if self.last_launch.is_some() {
                            accent
                        } else {
                            muted
                        },
                    );
                    ui.row().items_center().gap(10).children(|ui| {
                        hint(ui, "打开", "Enter", &tokens);
                        if !self.search.trim().is_empty()
                            && search::parse(&self.search).mode == search::Mode::Files
                        {
                            hint(ui, "类型", "Tab", &tokens);
                            hint(ui, "动作", "Ctrl →", &tokens);
                            hint(ui, "预览", "Ctrl Shift Y", &tokens);
                        } else {
                            hint(ui, "动作", "Tab", &tokens);
                        }
                        hint(ui, "关闭", "Esc", &tokens);
                        hint(ui, "热键", "Ctrl Shift Space", &tokens);
                    });
                });
        });
        if toggle_max {
            self.toggle_main_maximize(ui);
        }
        self.dialogs(ui);
    }

    /// 拖入文件后的处理页：打开 / 定位 / 复制路径。
    fn dropped_ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        let files = self.dropped.clone();
        let mut action: Option<(std::path::PathBuf, u8)> = None;
        window_shell(ui, t, self.main_maximized)
            .p(14)
            .gap(8)
            .children(|ui| {
                ui.row()
                    .w_fill()
                    .items_center()
                    .justify_between()
                    .children(|ui| {
                        ui.text("拖入的文件")
                            .text_size(font_px(14.0))
                            .font_weight(t.title_weight())
                            .text_color(t.text);
                        ui.text(format!("{} 个 · Esc 关闭", files.len()))
                            .text_size(font_px(10.0))
                            .text_color(t.muted);
                    });
                ui.separator();
                ui.scroll().w_fill().h_fill().children(|ui| {
                    ui.column().w_fill().gap(2).children(|ui| {
                        for path in files.iter() {
                            let name = path
                                .file_name()
                                .map(|n| n.to_string_lossy().to_string())
                                .unwrap_or_default();
                            let full = path.to_string_lossy().to_string();
                            let (_, row) = ui
                                .row()
                                .w_fill()
                                .items_center()
                                .gap(10)
                                .px(10)
                                .py(7)
                                .rounded(t.radius_md)
                                .hover(|s| s.bg(t.glass_strong))
                                .children_with_response(|ui| {
                                    t.card(
                                        ui.row().size(28, 28).justify_center().items_center(),
                                        8.0,
                                    )
                                    .children(|ui| {
                                        ui.text("件").text_size(font_px(11.0)).text_color(t.accent);
                                    });
                                    ui.column().w_fill().gap(1).children(|ui| {
                                        ui.text(name.as_str())
                                            .text_size(font_px(12.0))
                                            .text_color(t.text)
                                            .truncate();
                                        ui.text(full.as_str())
                                            .text_size(font_px(9.0))
                                            .text_color(t.muted)
                                            .truncate();
                                    });
                                    if ui.button("打开").ghost().small().clicked() {
                                        action = Some((path.clone(), 0));
                                    }
                                    if ui.button("位置").ghost().small().clicked() {
                                        action = Some((path.clone(), 1));
                                    }
                                    if ui.button("路径").ghost().small().clicked() {
                                        action = Some((path.clone(), 2));
                                    }
                                });
                            if row.clicked() {
                                action = Some((path.clone(), 0));
                            }
                        }
                    });
                });
            });
        if ui.take_key(Key::Enter)
            && let Some(first) = files.first().cloned()
            && winx::open_path(first.as_os_str())
        {
            self.dropped.clear();
        }
        if let Some((path, kind)) = action {
            let ok = match kind {
                0 => winx::open_path(path.as_os_str()),
                1 => winx::reveal_path(path.as_os_str()),
                _ => winx::set_clipboard_text(&path.to_string_lossy()),
            };
            if ok {
                self.dropped.clear();
                ui.toast("已处理");
            } else {
                ui.toast("操作失败");
            }
            ui.request_repaint();
        }
    }

    fn sidebar(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        let text = t.text;
        let muted = t.muted;
        let primary = t.primary;

        ui.column().w(178).h_fill().p(8).gap(2).children(|ui| {
            for (i, (glyph, label, cat)) in NAV.iter().enumerate() {
                let active = match (self.view, cat) {
                    (View::Home, None) => i == 0,
                    (View::Market, None) => i == 1,
                    (View::Category(c), Some(n)) => c == *n && i >= 2,
                    _ => false,
                };
                let base = ui
                    .row()
                    .w_fill()
                    .items_center()
                    .gap(9)
                    .px(9)
                    .py(7)
                    .rounded(t.radius_md);
                let row = if active {
                    base.bg(t.glass_strong).border(1, t.glass_border).shadow(
                        12.0,
                        4.0,
                        t.shadow_soft,
                    )
                } else {
                    base.hover(|s| s.bg(t.glass))
                };
                let (_, resp) = row.children_with_response(|ui| {
                    // 图标列固定宽度并居中：`</>` 这种多字符图标不会把标题推歪。
                    ui.row().w(24).justify_center().children(|ui| {
                        ui.text(*glyph)
                            .text_size(font_px(11.0))
                            .text_color(if active { primary } else { muted });
                    });
                    ui.text(*label)
                        .text_size(font_px(12.0))
                        .text_color(if active { text } else { muted });
                });
                if resp.clicked() {
                    self.view = match (i, cat) {
                        (0, _) => View::Home,
                        (1, _) => View::Market,
                        (_, Some(c)) => View::Category(c),
                        _ => View::Home,
                    };
                    self.search.clear();
                    self.tab = 0;
                    ui.request_repaint();
                }
            }
            ui.spacer();
            ui.separator();
            if footer_row(
                ui,
                t,
                "⚙",
                "设置",
                "Ctrl ,",
                matches!(self.view, View::Settings),
            ) {
                self.view = View::Settings;
                self.search.clear();
                ui.request_repaint();
            }
            if footer_row(ui, t, "ⓘ", "关于", "", matches!(self.view, View::About)) {
                self.view = View::About;
                self.search.clear();
                ui.request_repaint();
            }
        });
    }

    fn home_ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        let text = t.text;
        let muted = t.muted;
        let primary = t.primary;
        let clear = Color::hex(0xFFFFFF).alpha(0.0);

        // 标签栏：整条毛玻璃，激活项是更实的白色胶囊
        ui.row()
            .w_fill()
            .items_center()
            .justify_between()
            .children(|ui| {
                t.card(ui.row().items_center().gap(2).p(3), 14.0)
                    .children(|ui| {
                        let installed = items::all().len();
                        let favorites = self
                            .store
                            .favorites
                            .iter()
                            .filter(|id| {
                                items::resolve(id).is_some_and(|item| self.item_enabled(&item))
                            })
                            .count();
                        for (i, (label, count)) in [("已安装", installed), ("收藏", favorites)]
                            .iter()
                            .enumerate()
                        {
                            let active = self.tab == i;
                            let tab = ui
                                .row()
                                .items_center()
                                .gap(6)
                                .px(11)
                                .py(6)
                                .rounded(10)
                                .bg(if active { t.glass_strong } else { clear })
                                .border(1, if active { t.glass_highlight } else { clear });
                            let tab = if active {
                                tab
                            } else {
                                tab.hover(|s| s.bg(t.glass))
                            };
                            let (_, resp) = tab.children_with_response(|ui| {
                                ui.text(*label)
                                    .text_size(font_px(12.0))
                                    .font_weight(t.title_weight())
                                    .letter_spacing(t.title_tracking())
                                    .text_color(if active { text } else { muted });
                                ui.row()
                                    .px(6)
                                    .py(1)
                                    .rounded(8)
                                    .bg(if active { t.selected } else { t.hover })
                                    .children(|ui| {
                                        ui.text(count.to_string())
                                            .text_size(font_px(9.0))
                                            .text_color(if active { primary } else { muted });
                                    });
                            });
                            if resp.clicked() {
                                self.tab = i;
                                ui.request_repaint();
                            }
                        }
                    });
                ui.text("查看全部")
                    .text_size(font_px(10.0))
                    .text_color(t.link);
            });

        // 收藏视图只列已收藏的插件，其余视图保持 2×2 插件卡
        if self.tab == 1 {
            let favorites: Vec<items::Item> = (0..PLUGINS.len())
                .map(items::plugin_item)
                .filter(|i| self.store.is_favorite(i.id) && self.item_enabled(i))
                .collect();
            if favorites.is_empty() {
                t.card(
                    ui.column()
                        .w_fill()
                        .h_fill()
                        .justify_center()
                        .items_center()
                        .gap(4),
                    t.radius,
                )
                .children(|ui| {
                    ui.text("还没有收藏")
                        .text_size(font_px(12.0))
                        .text_color(text);
                    ui.text("点卡片右上角的 ☆ 收藏常用插件")
                        .text_size(font_px(10.0))
                        .text_color(muted);
                });
            } else {
                ui.scroll().w_fill().h_fill().children(|ui| {
                    ui.column().w_fill().gap(4).children(|ui| {
                        for item in favorites {
                            self.item_row(ui, &item, "打开", t);
                        }
                    });
                });
            }
            return;
        }

        for pair in [0usize, 2] {
            ui.row().w_fill().gap(12).children(|ui| {
                for i in pair..pair + 2 {
                    self.plugin_card(ui, featured(i), t);
                }
            });
        }

        // 最近使用：工作台仅展示 `src/plugins/` 内的已启用插件。
        let now = store::now_secs();
        let recent: Vec<Item> = self
            .store
            .recent_ids(now, 8)
            .into_iter()
            .filter_map(|id| items::resolve(&id))
            .filter(|item| self.item_enabled(item))
            .take(3)
            .collect();
        ui.text("最近使用")
            .text_size(font_px(11.0))
            .font_weight(t.title_weight())
            .letter_spacing(t.title_tracking())
            .text_color(text);
        if recent.is_empty() {
            ui.text("还没有使用记录，点上面的卡片即可打开插件")
                .text_size(font_px(10.0))
                .text_color(muted);
        } else {
            ui.column().w_fill().gap(1).children(|ui| {
                for item in &recent {
                    self.item_row(ui, item, "打开", t);
                }
            });
        }

        // 热门推荐：按「分类 × 最近使用」挑出推荐条目
        ui.text("热门推荐")
            .text_size(font_px(11.0))
            .font_weight(t.title_weight())
            .letter_spacing(t.title_tracking())
            .text_color(text);
        ui.scroll().w_fill().h_fill().children(|ui| {
            ui.column().w_fill().gap(2).children(|ui| {
                for i in recommended() {
                    let item = items::plugin_item(i);
                    if !self.item_enabled(&item) {
                        continue;
                    }
                    self.item_row(ui, &item, "打开", t);
                }
            });
        });
    }

    /// 通用条目行：图标 + 标题/描述 + 分类 + 右侧动作文字。
    fn item_row(&mut self, ui: &mut Ui<'_>, item: &items::Item, action: &str, t: &Tokens) {
        let (_, resp) = ui
            .row()
            .w_fill()
            .items_center()
            .gap(10)
            .px(9)
            .py(7)
            .rounded(t.radius_md)
            .hover(|s| s.bg(t.glass_strong))
            .children_with_response(|ui| {
                item_icon(ui, item, 28.0, 11.0, t);
                ui.column().w_fill().gap(1).children(|ui| {
                    ui.text(item.title)
                        .text_size(font_px(12.0))
                        .text_color(t.text);
                    ui.text(item.desc)
                        .text_size(font_px(10.0))
                        .text_color(t.muted)
                        .truncate();
                });
                ui.text(item.category)
                    .text_size(font_px(10.0))
                    .text_color(t.muted);
                ui.text(action).text_size(font_px(10.0)).text_color(t.link);
            });
        if resp.hovered() {
            ui.set_cursor(CursorIcon::Pointer);
        }
        if resp.clicked() {
            let item = *item;
            self.open_item(ui, &item);
        }
    }

    fn plugin_card(&mut self, ui: &mut Ui<'_>, i: usize, t: &Tokens) {
        let item = items::plugin_item(i);
        let enabled = self.item_enabled(&item);
        let favorite = self.store.is_favorite(item.id);

        let (star, card) = t
            .card(ui.row().w_fill().items_center().gap(10).p(10), t.radius)
            .hover(|s| s.border(1, t.primary.alpha(0.45)))
            .children_with_response(|ui| -> Response {
                ui.row()
                    .size(36, 36)
                    .rounded(t.radius_sm)
                    .bg(if enabled { t.icon_plugin_bg } else { t.hover })
                    .justify_center()
                    .items_center()
                    .children(|ui| {
                        ui.text(item.glyph)
                            .text_size(font_px(15.0))
                            .font_weight(t.title_weight())
                            .letter_spacing(t.title_tracking())
                            .text_color(if enabled { t.icon_plugin_fg } else { t.muted });
                    });
                ui.column().w_fill().gap(2).children(|ui| {
                    ui.text(item.title)
                        .text_size(font_px(13.0))
                        .font_weight(t.title_weight())
                        .letter_spacing(t.title_tracking())
                        .text_color(if enabled { t.text } else { t.muted });
                    ui.text(item.desc)
                        .text_size(font_px(10.0))
                        .text_color(t.muted)
                        .truncate();
                });
                let (_, star) = ui
                    .row()
                    .size(26, 26)
                    .items_center()
                    .justify_center()
                    .children_with_response(|ui| {
                        if enabled {
                            ui.text(if favorite { "★" } else { "☆" })
                                .text_size(font_px(14.0))
                                .text_color(if favorite { t.primary } else { t.muted });
                        } else {
                            ui.text("停用").text_size(font_px(9.0)).text_color(t.muted);
                        }
                    });
                star
            });
        if enabled && star.clicked() {
            self.store.toggle_favorite(item.id);
            ui.request_repaint();
        } else if card.clicked() {
            if enabled {
                self.open_item(ui, &item);
            } else {
                self.view = View::Settings;
                self.settings_tab = 2;
                self.search.clear();
                ui.toast(format!("{} 已停用，可在设置中重新启用", item.title));
                ui.request_repaint();
            }
        }
    }

    fn market_ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        ui.row()
            .w_fill()
            .items_center()
            .justify_between()
            .children(|ui| {
                ui.text("内置插件")
                    .text_size(font_px(13.0))
                    .font_weight(t.title_weight())
                    .letter_spacing(t.title_tracking())
                    .text_color(t.text);
                ui.text("全部内置，不联网下载")
                    .text_size(font_px(10.0))
                    .text_color(t.muted);
            });
        ui.scroll().w_fill().h_fill().children(|ui| {
            ui.column().w_fill().gap(8).children(|ui| {
                for i in 0..PLUGINS.len() {
                    let item = items::plugin_item(i);
                    let enabled = self.item_enabled(&item);
                    let (_, resp) = t
                        .card(ui.row().w_fill().items_center().gap(12).p(12), t.radius_md)
                        .hover(|s| s.border(1, t.primary.alpha(0.40)))
                        .children_with_response(|ui| {
                            item_icon(ui, &item, 34.0, 13.0, t);
                            ui.column().w_fill().gap(1).children(|ui| {
                                ui.text(item.title)
                                    .text_size(font_px(12.0))
                                    .font_weight(t.title_weight())
                                    .letter_spacing(t.title_tracking())
                                    .text_color(t.text);
                                ui.text(item.desc)
                                    .text_size(font_px(10.0))
                                    .text_color(t.muted)
                                    .truncate();
                            });
                            ui.text(item.category)
                                .text_size(font_px(10.0))
                                .text_color(t.muted);
                            ui.text(if enabled { "打开" } else { "已停用" })
                                .text_size(font_px(10.0))
                                .text_color(if enabled { t.link } else { t.muted });
                        });
                    if resp.clicked() {
                        if enabled {
                            self.open_item(ui, &item);
                        } else {
                            self.view = View::Settings;
                            self.settings_tab = 2;
                            self.search.clear();
                            ui.toast(format!("{} 已停用，可在设置中重新启用", item.title));
                            ui.request_repaint();
                        }
                    }
                }
            });
        });
    }

    fn category_ui(&mut self, ui: &mut Ui<'_>, cat: &'static str, t: &Tokens) {
        let list: Vec<Item> = items::in_category(cat)
            .into_iter()
            .filter(|item| self.item_enabled(item))
            .collect();
        ui.row()
            .w_fill()
            .items_center()
            .justify_between()
            .children(|ui| {
                ui.text(cat)
                    .text_size(font_px(13.0))
                    .font_weight(t.title_weight())
                    .letter_spacing(t.title_tracking())
                    .text_color(t.text);
                ui.text(format!("{} 个条目", list.len()))
                    .text_size(font_px(10.0))
                    .text_color(t.muted);
            });
        if list.is_empty() {
            t.card(
                ui.column()
                    .w_fill()
                    .h_fill()
                    .justify_center()
                    .items_center()
                    .gap(4),
                t.radius,
            )
            .children(|ui| {
                ui.text("这个分类暂时没有条目")
                    .text_size(font_px(12.0))
                    .text_color(t.text);
                ui.text("切回主页看看全部内置插件")
                    .text_size(font_px(10.0))
                    .text_color(t.muted);
            });
            return;
        }
        ui.scroll().w_fill().h_fill().children(|ui| {
            ui.column().w_fill().gap(4).children(|ui| {
                for item in list {
                    self.item_row(ui, &item, "打开", t);
                }
            });
        });
    }

    fn file_controls_ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        ui.row().w_fill().items_center().gap(4).children(|ui| {
            ui.text("类型").text_size(font_px(9.0)).text_color(t.muted);
            for (index, label) in FILE_FILTER_LABELS.iter().enumerate() {
                let selected = self.file_kind == index;
                let clicked = if selected {
                    ui.button(*label).primary().small().clicked()
                } else {
                    ui.button(*label).ghost().small().clicked()
                };
                if clicked {
                    self.file_kind = index;
                    self.selected = 0;
                    self.file_view_selected = 0;
                    self.file_selection.clear();
                    self.file_anchor = 0;
                    ui.request_repaint();
                }
            }
            ui.spacer();
            ui.text("排序").text_size(font_px(9.0)).text_color(t.muted);
            for sort in finder::FileSort::ALL {
                let selected = self.file_sort == sort;
                let clicked = if selected {
                    ui.button(sort.label()).primary().small().clicked()
                } else {
                    ui.button(sort.label()).ghost().small().clicked()
                };
                if clicked {
                    self.file_sort = sort;
                    self.selected = 0;
                    self.file_view_selected = 0;
                    self.file_selection.clear();
                    self.file_anchor = 0;
                    ui.request_repaint();
                }
            }
            ui.spacer();
            if !matches!(self.view, View::FileSearch)
                && ui.button("Search Files").outline().small().clicked()
            {
                self.open_file_search_view(ui);
            }
        });
    }

    /// 文件模式下显示上下文提示：前台资源管理器目录或剪贴板目录。
    fn context_bar_ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        let Some(dir) = self.context_dir.clone() else {
            return;
        };
        let source = self.context_source;
        ui.row().w_fill().items_center().gap(8).children(|ui| {
            ui.text(format!("{source}目录：{}", dir.to_string_lossy()))
                .text_size(font_px(9.0))
                .text_color(t.muted)
                .w_fill()
                .truncate();
            if ui.button("在当前目录内搜索").outline().small().clicked() {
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
                ui.request_repaint();
            }
        });
    }

    fn cycle_file_kind(&mut self, backwards: bool) {
        let count = FILE_FILTER_LABELS.len();
        self.file_kind = if backwards {
            (self.file_kind + count - 1) % count
        } else {
            (self.file_kind + 1) % count
        };
        self.selected = 0;
        self.action_panel = false;
        self.file_selection.clear();
        self.file_anchor = 0;
    }

    fn select_file_range(&mut self, hits: &[Hit], from: usize, to: usize) {
        if hits.is_empty() {
            return;
        }
        self.file_selection.clear();
        let (start, end) = if from <= to { (from, to) } else { (to, from) };
        for hit in hits.iter().take(end + 1).skip(start) {
            if let Some(path) = hit_file_path(hit) {
                self.file_selection.insert(path.clone());
            }
        }
        self.file_anchor = from.min(hits.len() - 1);
    }

    fn invalid_file_syntax_bar(&self, ui: &mut Ui<'_>, query: &str, t: &Tokens) {
        let fq = filequery::FileQuery::parse(query, store::now_secs());
        if fq.invalid.is_empty() {
            return;
        }
        ui.text(format!(
            "无效筛选语法：{}（支持 *.pdf / size:>10M / modified:today / in:下载）",
            fq.invalid.join("、")
        ))
        .text_size(font_px(9.0))
        .text_color(t.danger);
    }

    fn copy_file_selection(&mut self, ui: &mut Ui<'_>) -> bool {
        if self.file_selection.is_empty() {
            return false;
        }
        let paths: Vec<std::path::PathBuf> = self.file_selection.iter().cloned().collect();
        if winx::set_clipboard_files(&paths) {
            ui.toast(format!("已复制 {} 个文件", paths.len()))
                .key("file-selection");
            true
        } else {
            ui.toast("复制文件失败").key("file-selection");
            false
        }
    }

    fn open_file_search_view(&mut self, ui: &mut Ui<'_>) {
        let raw = if ui.window() == palette_window() {
            self.query.clone()
        } else {
            self.search.clone()
        };
        let query = raw
            .strip_prefix('~')
            .unwrap_or(&raw)
            .trim_start()
            .to_string();
        self.file_view_query = query;
        self.file_view_selected = 0;
        self.file_anchor = 0;
        self.file_selection.clear();
        self.action_panel = false;
        self.search.clear();
        self.query.clear();
        self.view = View::FileSearch;
        if ui.window() == palette_window() {
            self.want_main = true;
            self.want_palette = false;
            ui.waker().wake();
        }
        ui.request_repaint();
    }

    fn file_search_view(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        let mut back = false;
        ui.row().w_fill().items_center().gap(10).children(|ui| {
            if ui.button("← 返回").ghost().small().clicked() {
                back = true;
            }
            ui.column().gap(1).children(|ui| {
                ui.text("Search Files")
                    .text_size(font_px(14.0))
                    .font_weight(t.title_weight())
                    .letter_spacing(t.title_tracking())
                    .text_color(t.text);
                ui.text("宽列表 + 详情 · Tab 类型 · Shift 多选 · Ctrl+Shift+C 复制文件 · Ctrl+Shift+Y 预览")
                    .text_size(font_px(9.0))
                    .text_color(t.muted);
            });
            ui.spacer();
            ui.text("*.pdf · size:>10M · modified:today · in:下载")
                .text_size(font_px(9.0))
                .text_color(t.link);
        });
        let input = ui
            .text_input(&mut self.file_view_query)
            .placeholder("文件名或语法：报告、*.pdf、size:>10M、modified:today、in:下载")
            .w_fill()
            .autofocus();
        let input_response = input.response();
        if input_response.changed() {
            self.file_view_selected = 0;
            self.file_anchor = 0;
            self.file_selection.clear();
        }
        let submitted = input_response.submitted();
        if back {
            self.view = View::Home;
            self.file_selection.clear();
            self.action_panel = false;
            ui.request_repaint();
            return;
        }

        let raw_trimmed = self.file_view_query.trim().to_string();
        let syntax_text = raw_trimmed
            .strip_prefix('~')
            .unwrap_or(&raw_trimmed)
            .to_string();
        let raw = if raw_trimmed.is_empty() {
            "~".to_string()
        } else {
            format!("~{syntax_text}")
        };
        let hits = self.cached_search(
            2,
            &raw,
            launcher::SearchOptions::PALETTE
                .with_files(file_kind_at(self.file_kind), self.file_sort)
                .with_file_limit(80),
        );
        let n = hits.len();
        if n == 0 {
            self.file_view_selected = 0;
        } else if self.file_view_selected >= n {
            self.file_view_selected = n - 1;
        }
        let valid: std::collections::BTreeSet<std::path::PathBuf> =
            hits.iter().filter_map(hit_file_path).cloned().collect();
        self.file_selection.retain(|path| valid.contains(path));
        if self.file_selection.is_empty() || self.file_anchor >= n {
            self.file_anchor = self.file_view_selected;
        }

        let mut activate: Option<(Hit, ActionKind)> = None;
        let extend = ui.input().shift;
        if ui.take_key(Key::Down) && n > 0 {
            let before = self.file_view_selected;
            self.file_view_selected = if extend {
                (before + 1).min(n - 1)
            } else {
                (before + 1) % n
            };
            if extend {
                if self.file_selection.is_empty() {
                    self.file_anchor = before;
                }
                let anchor = self.file_anchor;
                self.select_file_range(&hits, anchor, self.file_view_selected);
            } else {
                self.file_selection.clear();
                self.file_anchor = self.file_view_selected;
            }
        }
        if ui.take_key(Key::Up) && n > 0 {
            let before = self.file_view_selected;
            self.file_view_selected = if extend {
                before.saturating_sub(1)
            } else {
                (before + n - 1) % n
            };
            if extend {
                if self.file_selection.is_empty() {
                    self.file_anchor = before;
                }
                let anchor = self.file_anchor;
                self.select_file_range(&hits, anchor, self.file_view_selected);
            } else {
                self.file_selection.clear();
                self.file_anchor = self.file_view_selected;
            }
        }
        if ui.take_key(Key::Tab) {
            let backwards = ui.input().shift;
            self.cycle_file_kind(backwards);
            self.file_view_selected = 0;
            ui.request_repaint();
        }
        if (ui.take_key(Key::Enter) || submitted)
            && n > 0
            && let Some(hit) = hits.get(self.file_view_selected).cloned()
        {
            activate = Some((hit, ActionKind::Open));
        }
        let copy_files_shortcut = Shortcut::parse("ctrl-shift-c")
            .is_some_and(|s| ui.shortcut_pressed(s))
            || (self.file_selection.len() > 1
                && Shortcut::parse("ctrl-c").is_some_and(|s| ui.input().shortcuts.contains(&s)));
        if !self.file_selection.is_empty() && copy_files_shortcut {
            self.copy_file_selection(ui);
        }
        if n > 0
            && let Some(shortcut) = Shortcut::parse("ctrl-shift-y")
            && ui.shortcut_pressed(shortcut)
            && let Some(path) = hits.get(self.file_view_selected).and_then(hit_file_path)
        {
            self.open_file_preview(ui, path);
        }

        ui.row()
            .w_fill()
            .items_center()
            .justify_between()
            .children(|ui| {
                ui.text(format!("{n} 个文件 · {:.1} ms", self.query_ms))
                    .text_size(font_px(10.0))
                    .text_color(t.muted);
                ui.text(format!("已选 {} 个", self.file_selection.len()))
                    .text_size(font_px(9.0))
                    .text_color(if self.file_selection.is_empty() {
                        t.muted
                    } else {
                        t.accent
                    });
            });
        self.context_bar_ui(ui, t);
        self.file_controls_ui(ui, t);
        self.invalid_file_syntax_bar(ui, &syntax_text, t);

        if n == 0 {
            t.card(
                ui.column()
                    .w_fill()
                    .h_fill()
                    .justify_center()
                    .items_center()
                    .gap(4),
                t.radius,
            )
            .children(|ui| {
                ui.text("没有找到匹配的文件")
                    .text_size(font_px(12.0))
                    .text_color(t.text);
                ui.text("试试更短的关键词，或检查搜索语法：*.pdf / size:>10M / modified:today / in:下载")
                    .text_size(font_px(9.0))
                    .text_color(t.muted);
            });
        } else {
            ui.row().w_fill().h_fill().gap(10).children(|ui| {
                ui.scroll().w(400).h_fill().children(|ui| {
                    ui.column().w_fill().gap(1).children(|ui| {
                        for (index, hit) in hits.iter().enumerate() {
                            let active = index == self.file_view_selected;
                            let selected_multi = hit_file_path(hit)
                                .is_some_and(|path| self.file_selection.contains(path));
                            let resp =
                                hit_row(ui, hit, active, selected_multi, t, hit.icon.as_ref());
                            if let Some(path) = hit_file_path(hit) {
                                let paths: Vec<std::path::PathBuf> =
                                    if selected_multi && !self.file_selection.is_empty() {
                                        self.file_selection.iter().cloned().collect()
                                    } else {
                                        vec![path.clone()]
                                    };
                                let _ = ui.drag_out(&resp, || DragOut::files(paths));
                            }
                            if resp.clicked() {
                                if ui.input().shift {
                                    let anchor = if self.file_selection.is_empty() {
                                        self.file_view_selected
                                    } else {
                                        self.file_anchor
                                    };
                                    self.select_file_range(&hits, anchor, index);
                                    self.file_view_selected = index;
                                } else {
                                    self.file_selection.clear();
                                    self.file_anchor = index;
                                    self.file_view_selected = index;
                                }
                            }
                            if resp.double_clicked() {
                                self.file_view_selected = index;
                                activate = Some((hit.clone(), ActionKind::Open));
                            }
                            if active {
                                ui.scroll_into_view(&resp);
                            }
                        }
                    });
                });
                let mut action_click: Option<(Hit, ActionKind)> = None;
                let mut copy_multi = false;
                if let Some(hit) = hits.get(self.file_view_selected) {
                    t.panel(ui.scroll().w(260).h_fill(), t.radius_md)
                        .children(|ui| {
                            ui.column().w_fill().p(12).gap(6).children(|ui| {
                                ui.text(hit.title.as_str())
                                    .text_size(font_px(13.0))
                                    .font_weight(t.title_weight())
                                    .text_color(t.text)
                                    .truncate();
                                ui.text(hit.subtitle.as_str())
                                    .text_size(font_px(9.0))
                                    .text_color(t.muted)
                                    .truncate();
                                if let Some(path) = hit_file_path(hit) {
                                    ui.text(format!("路径：{}", path.to_string_lossy()))
                                        .text_size(font_px(9.0))
                                        .text_color(t.text)
                                        .truncate();
                                }
                                ui.text(format!(
                                    "类型：{}",
                                    hit.tag.as_deref().unwrap_or(hit.group.label())
                                ))
                                .text_size(font_px(9.0))
                                .text_color(t.muted);
                                ui.text(format!("已选 {} 个文件", self.file_selection.len()))
                                    .text_size(font_px(9.0))
                                    .text_color(t.muted);
                                if !self.file_selection.is_empty()
                                    && ui.button("复制已选文件").outline().small().clicked()
                                {
                                    copy_multi = true;
                                }
                                ui.separator();
                                ui.text("动作").text_size(font_px(9.0)).text_color(t.muted);
                                for action in launcher::actions(hit) {
                                    if ui.button(action.label).ghost().small().clicked() {
                                        action_click = Some((hit.clone(), action.kind));
                                    }
                                }
                            });
                        });
                }
                if copy_multi {
                    self.copy_file_selection(ui);
                }
                if let Some((hit, kind)) = action_click {
                    activate = Some((hit, kind));
                }
            });
        }

        if let Some((hit, kind)) = activate {
            self.open_hit(ui, &hit, kind);
        }
    }

    fn open_file_preview(&mut self, ui: &mut Ui<'_>, path: &std::path::Path) {
        let (w, h) = (PREVIEW_SIZE.0 as f32, PREVIEW_SIZE.1 as f32);
        let (x, y) = current_monitor(ui)
            .map(|monitor| {
                let area = monitor.work_area;
                (
                    area.x + ((area.w - w) * 0.5).max(0.0),
                    area.y + ((area.h - h) * 0.5).max(0.0),
                )
            })
            .unwrap_or((80.0, 80.0));
        self.preview_pos = (x.round(), y.round());
        let title = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| path.to_string_lossy().to_string());
        self.preview = Some(preview::PreviewState {
            title,
            subtitle: path.to_string_lossy().to_string(),
            body: preview::PreviewBody::Message("正在加载预览…".to_string()),
        });
        let path_owned = path.to_path_buf();
        let waker = ui.waker().clone();
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let state = preview::load(&path_owned);
            let _ = tx.send(state);
            waker.wake();
        });
        self.preview_rx = Some(rx);
        self.want_preview = true;
        ui.request_repaint();
        ui.waker().wake();
    }

    fn preview_ui(&mut self, ui: &mut Ui<'_>) {
        if let Some(rx) = &self.preview_rx {
            match rx.try_recv() {
                Ok(loaded) => {
                    self.preview = Some(loaded);
                    self.preview_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    ui.request_repaint_after(std::time::Duration::from_millis(50));
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.preview_rx = None;
                }
            }
        }
        let t = self.tokens();
        let mut close = ui.take_key(Key::Escape);
        let preview = self.preview.as_ref();
        window_shell(ui, &t, false).children(|ui| {
            ui.column().w_fill().h_fill().p(14).gap(8).children(|ui| {
                ui.row()
                    .w_fill()
                    .items_center()
                    .gap(10)
                    .drag_window()
                    .children(|ui| {
                        ui.text("文件预览")
                            .text_size(font_px(10.0))
                            .text_color(t.muted);
                        ui.spacer();
                        if ui.button("关闭 Esc").ghost().small().clicked() {
                            close = true;
                        }
                    });
                match preview {
                    Some(state) => {
                        ui.text(state.title.as_str())
                            .text_size(font_px(16.0))
                            .font_weight(t.title_weight())
                            .letter_spacing(t.title_tracking())
                            .text_color(t.text)
                            .truncate();
                        ui.text(state.subtitle.as_str())
                            .text_size(font_px(9.0))
                            .text_color(t.muted)
                            .truncate();
                        ui.separator();
                        match &state.body {
                            preview::PreviewBody::Text { text, truncated } => {
                                if *truncated {
                                    ui.text("仅显示前 64 KB")
                                        .text_size(font_px(9.0))
                                        .text_color(t.muted);
                                }
                                ui.scroll().w_fill().h_fill().children(|ui| {
                                    ui.text(text.as_str())
                                        .text_size(font_px(10.0))
                                        .text_color(t.text);
                                });
                            }
                            preview::PreviewBody::Image {
                                bitmap,
                                width,
                                height,
                            } => {
                                ui.text(format!("原图 {width} × {height} · 已等比缩放"))
                                    .text_size(font_px(9.0))
                                    .text_color(t.muted);
                                ui.scroll().w_fill().h_fill().children(|ui| {
                                    ui.column().w_fill().items_center().children(|ui| {
                                        ui.image(bitmap);
                                    });
                                });
                            }
                            preview::PreviewBody::Message(message) => {
                                ui.column()
                                    .w_fill()
                                    .h_fill()
                                    .justify_center()
                                    .items_center()
                                    .children(|ui| {
                                        ui.text(message.as_str())
                                            .text_size(font_px(11.0))
                                            .text_color(t.text);
                                    });
                            }
                        }
                    }
                    None => {
                        ui.text("没有可预览的内容")
                            .text_size(font_px(11.0))
                            .text_color(t.muted);
                    }
                }
            });
        });
        if close {
            self.close_preview = true;
            ui.waker().wake();
        }
    }

    fn search_ui(&mut self, ui: &mut Ui<'_>, submitted: bool, t: &Tokens) {
        let raw = self.search.clone();
        let parsed = search::parse(&raw);
        let hits = self.cached_search(
            0,
            &raw,
            launcher::SearchOptions::WORKBENCH
                .with_files(file_kind_at(self.file_kind), self.file_sort),
        );
        let n = hits.len();
        if n == 0 {
            self.selected = 0;
        } else if self.selected >= n {
            self.selected = n - 1;
        }
        if parsed.mode == search::Mode::Files {
            let valid: std::collections::BTreeSet<std::path::PathBuf> =
                hits.iter().filter_map(hit_file_path).cloned().collect();
            self.file_selection.retain(|path| valid.contains(path));
            if self.file_selection.is_empty() || self.file_anchor >= n {
                self.file_anchor = self.selected;
            }
        } else {
            self.file_selection.clear();
        }
        let mut activate: Option<(Hit, ActionKind)> = None;
        let mut action_click: Option<ActionKind> = None;
        let mut close_actions = false;

        if self.action_panel {
            let actions = hits
                .get(self.selected)
                .map(launcher::actions)
                .unwrap_or_default();
            if ui.take_key(Key::Down) && !actions.is_empty() {
                self.action_index = (self.action_index + 1) % actions.len();
            }
            if ui.take_key(Key::Up) && !actions.is_empty() {
                self.action_index = (self.action_index + actions.len() - 1) % actions.len();
            }
            if ui.take_key(Key::Escape) {
                close_actions = true;
            }
            if ui.take_key(Key::Tab) {
                close_actions = true;
            }
            if ui.take_key(Key::Enter)
                && let Some(hit) = hits.get(self.selected).cloned()
                && let Some(action) = actions.get(self.action_index)
            {
                activate = Some((hit, action.kind));
                close_actions = true;
            }
        } else {
            let extend = parsed.mode == search::Mode::Files && ui.input().shift;
            if ui.take_key(Key::Down) && n > 0 {
                let before = self.selected;
                self.selected = if extend {
                    (before + 1).min(n - 1)
                } else {
                    (before + 1) % n
                };
                if parsed.mode == search::Mode::Files {
                    if extend {
                        if self.file_selection.is_empty() {
                            self.file_anchor = before;
                        }
                        let anchor = self.file_anchor;
                        self.select_file_range(&hits, anchor, self.selected);
                    } else {
                        self.file_selection.clear();
                        self.file_anchor = self.selected;
                    }
                }
            }
            if ui.take_key(Key::Up) && n > 0 {
                let before = self.selected;
                self.selected = if extend {
                    before.saturating_sub(1)
                } else {
                    (before + n - 1) % n
                };
                if parsed.mode == search::Mode::Files {
                    if extend {
                        if self.file_selection.is_empty() {
                            self.file_anchor = before;
                        }
                        let anchor = self.file_anchor;
                        self.select_file_range(&hits, anchor, self.selected);
                    } else {
                        self.file_selection.clear();
                        self.file_anchor = self.selected;
                    }
                }
            }
            if parsed.mode == search::Mode::Files {
                if ui.take_key(Key::Tab) {
                    let backwards = ui.input().shift;
                    self.cycle_file_kind(backwards);
                    ui.request_repaint();
                }
                if n > 0
                    && let Some(shortcut) = Shortcut::parse("ctrl-right")
                    && ui.shortcut_pressed(shortcut)
                {
                    self.action_panel = true;
                    self.action_index = 0;
                }
            } else if ui.take_key(Key::Tab) && n > 0 {
                self.action_panel = true;
                self.action_index = 0;
            }
            let enter = ui.take_key(Key::Enter) || submitted;
            if enter && n > 0 {
                let ctrl = ui.input().command;
                if let Some(hit) = hits.get(self.selected).cloned() {
                    let kind = if ctrl {
                        ActionKind::RunAsAdmin
                    } else {
                        ActionKind::Open
                    };
                    activate = Some((hit, kind));
                }
            }
        }

        if !self.action_panel
            && parsed.mode == search::Mode::Files
            && n > 0
            && let Some(shortcut) = Shortcut::parse("ctrl-shift-y")
            && ui.shortcut_pressed(shortcut)
        {
            let path = hits.get(self.selected).and_then(|hit| match &hit.target {
                launcher::Target::File { path, .. } => Some(path.clone()),
                _ => None,
            });
            if let Some(path) = path {
                self.open_file_preview(ui, &path);
            }
        }
        let copy_files_shortcut = Shortcut::parse("ctrl-shift-c")
            .is_some_and(|s| ui.shortcut_pressed(s))
            || (self.file_selection.len() > 1
                && Shortcut::parse("ctrl-c").is_some_and(|s| ui.input().shortcuts.contains(&s)));
        if parsed.mode == search::Mode::Files
            && !self.file_selection.is_empty()
            && copy_files_shortcut
        {
            self.copy_file_selection(ui);
        }
        let content_pending =
            parsed.mode == search::Mode::Content && self.launcher.content_pending(&parsed.text);
        if content_pending {
            ui.request_repaint_after(std::time::Duration::from_millis(120));
        }

        ui.row()
            .w_fill()
            .items_center()
            .justify_between()
            .children(|ui| {
                let heading = match parsed.mode {
                    search::Mode::All => "应用、书签、插件、文件与剪贴板",
                    search::Mode::Commands => "内置插件",
                    mode => mode.hint(),
                };
                ui.text(heading)
                    .text_size(font_px(12.0))
                    .font_weight(t.title_weight())
                    .letter_spacing(t.title_tracking())
                    .text_color(t.text);
                let note = self
                    .launcher
                    .files
                    .note()
                    .map(|note| format!(" · {note}"))
                    .unwrap_or_default();
                let pending = if content_pending {
                    " · 内容搜索中…"
                } else {
                    ""
                };
                ui.text(format!(
                    "{n} 个结果 · {:.1} ms{note}{pending}",
                    self.query_ms
                ))
                .text_size(font_px(10.0))
                .text_color(t.muted);
            });

        if parsed.mode == search::Mode::Files {
            self.context_bar_ui(ui, t);
            self.file_controls_ui(ui, t);
            self.invalid_file_syntax_bar(ui, &parsed.text, t);
        }

        if n == 0 {
            t.card(
                ui.column()
                    .w_fill()
                    .h_fill()
                    .justify_center()
                    .items_center()
                    .gap(4),
                t.radius,
            )
            .children(|ui| {
                ui.text("没有找到匹配的结果")
                    .text_size(font_px(12.0))
                    .text_color(t.text);
                let empty_hint = if parsed.mode == search::Mode::Content {
                    if !self.store.content_search {
                        "内容搜索未开启：设置 → 隐私与权限 → 文件内容搜索".to_string()
                    } else if content_pending {
                        "正在查询 Windows Search 系统索引…".to_string()
                    } else if let Some(err) = self.launcher.content_error(&parsed.text) {
                        err
                    } else {
                        "Windows Search 索引中没有匹配的文件内容".to_string()
                    }
                } else if parsed.mode == search::Mode::Files && self.file_kind != 0 {
                    "当前类型没有匹配；按 Tab 切换类型".to_string()
                } else {
                    match parsed.mode {
                        search::Mode::All => "试试「微信」、\"github\"、「hosts」或「=1+2」",
                        search::Mode::Commands => "试试「hosts」「计算器」「取色」",
                        mode => mode.empty_hint(),
                    }
                    .to_string()
                };
                ui.text(empty_hint.as_str())
                    .text_size(font_px(10.0))
                    .text_color(t.muted);
            });
        } else {
            ui.row().w_fill().h_fill().gap(8).children(|ui| {
                ui.scroll().w_fill().h_fill().children(|ui| {
                    ui.column().w_fill().gap(1).children(|ui| {
                        let mut last_group: Option<launcher::Group> = None;
                        for (index, hit) in hits.iter().enumerate() {
                            if last_group != Some(hit.group) {
                                last_group = Some(hit.group);
                                ui.text(hit.group.label())
                                    .text_size(font_px(9.0))
                                    .text_color(t.muted)
                                    .my(4.0);
                            }
                            let active = index == self.selected;
                            let clip = match &hit.target {
                                launcher::Target::Clip(hash) => self.clip_thumb(*hash),
                                _ => None,
                            };
                            let thumb = hit.icon.as_ref().or(clip.as_ref());
                            let selected_multi = hit_file_path(hit)
                                .is_some_and(|path| self.file_selection.contains(path));
                            let resp = hit_row(ui, hit, active, selected_multi, t, thumb);
                            if let Some(path) = hit_file_path(hit) {
                                let paths: Vec<std::path::PathBuf> =
                                    if selected_multi && !self.file_selection.is_empty() {
                                        self.file_selection.iter().cloned().collect()
                                    } else {
                                        vec![path.clone()]
                                    };
                                let _ = ui.drag_out(&resp, || DragOut::files(paths));
                            }
                            if resp.clicked() {
                                if parsed.mode == search::Mode::Files && ui.input().shift {
                                    let anchor = if self.file_selection.is_empty() {
                                        self.selected
                                    } else {
                                        self.file_anchor
                                    };
                                    self.select_file_range(&hits, anchor, index);
                                    self.selected = index;
                                } else {
                                    self.file_selection.clear();
                                    self.file_anchor = index;
                                    self.selected = index;
                                    activate = Some((hit.clone(), ActionKind::Open));
                                }
                            }
                            if active {
                                ui.scroll_into_view(&resp);
                            }
                        }
                    });
                });
                if self.action_panel {
                    let actions = hits
                        .get(self.selected)
                        .map(launcher::actions)
                        .unwrap_or_default();
                    t.panel(ui.column().w(168).h_fill().p(6).gap(1), t.radius_md)
                        .children(|ui| {
                            ui.text("动作 · Tab 收起")
                                .text_size(font_px(9.0))
                                .text_color(t.muted)
                                .my(3.0);
                            for (index, action) in actions.iter().enumerate() {
                                let active = index == self.action_index;
                                let (_, resp) = ui
                                    .row()
                                    .w_fill()
                                    .px(8)
                                    .py(5)
                                    .rounded(t.radius_md)
                                    .bg(if active {
                                        t.selected
                                    } else {
                                        Color::hex(0x000000).alpha(0.0)
                                    })
                                    .children_with_response(|ui| {
                                        ui.text(action.label)
                                            .text_size(font_px(10.0))
                                            .text_color(if active { t.text } else { t.muted });
                                    });
                                if resp.clicked() {
                                    self.action_index = index;
                                    action_click = Some(action.kind);
                                }
                            }
                        });
                }
            });
        }

        if close_actions {
            self.action_panel = false;
        }
        if let Some(kind) = action_click
            && let Some(hit) = hits.get(self.selected).cloned()
        {
            activate = Some((hit, kind));
        }
        if let Some((hit, kind)) = activate {
            self.open_hit(ui, &hit, kind);
        }
    }

    /// 执行一条结果；插件结果切到插件页，其余交给 launcher。返回是否成功。
    fn open_hit(&mut self, ui: &mut Ui<'_>, hit: &Hit, action: ActionKind) -> bool {
        let now = store::now_secs();
        if action == ActionKind::Preview
            && let launcher::Target::File { path, .. } = &hit.target
        {
            self.action_panel = false;
            self.open_file_preview(ui, path);
            return true;
        }
        if action == ActionKind::HashFile
            && let launcher::Target::File {
                path,
                is_dir: false,
            } = &hit.target
        {
            let path_owned = path.clone();
            let name = path
                .file_name()
                .map(|n| n.to_string_lossy().to_string())
                .unwrap_or_else(|| path.to_string_lossy().to_string());
            let (tx, rx) = std::sync::mpsc::channel();
            let worker_name = name.clone();
            let waker = ui.waker().clone();
            std::thread::spawn(move || {
                let result = launcher::sha256_file(&path_owned).and_then(|hash| {
                    if winx::set_clipboard_text(&hash) {
                        Ok(format!("已复制 SHA-256：{hash}"))
                    } else {
                        Err("摘要已算出，但复制失败".to_string())
                    }
                });
                let _ = tx.send((worker_name, result));
                waker.wake();
            });
            self.hash_rx = Some(rx);
            self.action_panel = false;
            self.store.record(&hit.id, now);
            self.invalidate_search_cache();
            let notice = format!("正在后台计算 SHA-256：{name}…");
            self.last_launch = Some(notice.clone());
            ui.toast(notice);
            ui.request_repaint();
            return true;
        }
        if action == ActionKind::Recycle
            && let launcher::Target::File {
                path,
                is_dir: false,
            } = &hit.target
        {
            self.recycle_ask = Some(path.clone());
            self.action_panel = false;
            if ui.window() == palette_window() {
                self.want_main = true;
                ui.waker().wake();
            }
            ui.request_repaint();
            return false;
        }
        if let launcher::Target::FileSearch { query } = &hit.target {
            let text = if query.is_empty() {
                "~".to_string()
            } else {
                format!("~{query}")
            };
            if ui.window() == palette_window() {
                self.query = text;
            } else {
                self.search = text;
            }
            self.selected = 0;
            self.file_kind = 0;
            self.file_sort = finder::FileSort::Relevance;
            self.action_panel = false;
            self.store.record(&hit.id, now);
            self.last_launch = Some("已进入本地搜索".to_string());
            ui.request_repaint();
            return true;
        }
        if let launcher::Target::FileSearchView { query } = &hit.target {
            self.file_view_query = query.clone();
            self.file_view_selected = 0;
            self.file_anchor = 0;
            self.file_selection.clear();
            self.action_panel = false;
            self.search.clear();
            self.query.clear();
            self.view = View::FileSearch;
            self.store.record(&hit.id, now);
            self.last_launch = Some("已打开 Search Files".to_string());
            if ui.window() == palette_window() {
                self.want_main = true;
                self.want_palette = false;
                ui.waker().wake();
            }
            ui.request_repaint();
            return true;
        }
        if let launcher::Target::CalcPaper { seed } = &hit.target {
            if let Some(index) = calc_paper_plugin_index() {
                self.pending_calc_seed = Some(seed.clone());
                self.view = View::Plugin(index);
                self.search.clear();
                self.query.clear();
                self.store.record(&hit.id, now);
                self.last_launch = Some("已打开计算稿纸".to_string());
                self.action_panel = false;
                if ui.window() == palette_window() {
                    self.focus_return = None;
                    self.want_main = true;
                    self.want_palette = false;
                    ui.waker().wake();
                }
                ui.request_repaint();
                return true;
            }
            return false;
        }
        if let launcher::Target::Translate { text } = &hit.target {
            if let Some(index) = PLUGINS.iter().position(|p| p.id == "translate") {
                self.pending_translate = Some(text.clone());
                self.view = View::Plugin(index);
                self.search.clear();
                self.query.clear();
                self.store.record(&hit.id, now);
                self.last_launch = Some("已打开翻译".to_string());
                self.action_panel = false;
                if ui.window() == palette_window() {
                    self.focus_return = None;
                    self.want_main = true;
                    self.want_palette = false;
                    ui.waker().wake();
                }
                ui.request_repaint();
                return true;
            }
            return false;
        }
        if let launcher::Target::Plugin(index) = &hit.target {
            self.view = View::Plugin(*index);
            self.search.clear();
            self.store.record(&hit.id, now);
            self.last_launch = Some(format!("已打开 {}", hit.title));
            self.action_panel = false;
            ui.request_repaint();
            return true;
        }
        let ok = match self.launcher.run(hit, action) {
            Ok(message) => {
                self.store.record(&hit.id, now);
                self.invalidate_search_cache();
                self.last_launch = Some(message.clone());
                ui.toast(message);
                true
            }
            Err(message) => {
                self.last_launch = Some(message.clone());
                ui.toast(message);
                false
            }
        };
        self.action_panel = false;
        ui.request_repaint();
        ok
    }

    fn plugin_ui(&mut self, ui: &mut Ui<'_>, index: usize, t: &Tokens) {
        let plugin = &PLUGINS[index];
        ui.row().w_fill().items_center().gap(10).children(|ui| {
            if ui.button("← 返回").ghost().small().clicked() {
                self.view = View::Home;
                ui.request_repaint();
            }
            ui.column().gap(1).children(|ui| {
                ui.text(plugin.title)
                    .text_size(font_px(14.0))
                    .font_weight(t.title_weight())
                    .letter_spacing(t.title_tracking())
                    .text_color(t.text);
                ui.text(plugin.desc)
                    .text_size(font_px(10.0))
                    .text_color(t.muted)
                    .truncate();
            });
            ui.spacer();
            ui.text(plugin.category)
                .text_size(font_px(10.0))
                .text_color(t.link);
        });
        ui.separator();
        match &plugin.kind {
            PluginKind::Hosts => self.hosts.ui(ui, t),
            PluginKind::Calculator => self.calc.ui(ui, t),
            PluginKind::QrCode => self.qr.ui(ui, t),
            PluginKind::ColorPicker => self.color.ui(ui, t),
            PluginKind::Custom(new_page) => {
                let page = self.pages[index].get_or_insert_with(|| new_page());
                if plugin.id == "translate"
                    && let Some(text) = self.pending_translate.take()
                {
                    page.prefill(&text);
                }
                if plugin.id == "math-evaluator"
                    && let Some(seed) = self.pending_calc_seed.take()
                {
                    page.prefill(&seed);
                }
                page.ui_with_store(ui, t, &mut self.store);
            }
        }
    }

    /// 退出确认与清除记录的模态框。
    fn dialogs(&mut self, ui: &mut Ui<'_>) {
        if self.quit_ask {
            ui.open_dialog("quit");
            let confirmed = ui
                .alert_dialog("quit", "退出 rutools？")
                .description("退出后悬浮条与托盘图标会一起关闭。")
                .cancel("取消")
                .confirm("退出")
                .confirmed();
            let dismissed = ui.dialog_dismissed("quit");
            if confirmed {
                self.quit_ask = false;
                self.quit_requested = true;
            } else if dismissed {
                self.quit_ask = false;
            }
        }
        if self.clear_ask {
            ui.open_dialog("clear-history");
            let confirmed = ui
                .alert_dialog("clear-history", "清除使用记录？")
                .description("收藏与最近使用会被清空；主题、主题色和开关设置保留。")
                .cancel("保留")
                .confirm("清除")
                .danger()
                .confirmed();
            let dismissed = ui.dialog_dismissed("clear-history");
            if confirmed {
                self.store.clear_history();
                self.invalidate_search_cache();
                self.clear_ask = false;
                ui.toast("已清除收藏与最近使用").key("settings-toast");
            } else if dismissed {
                self.clear_ask = false;
            }
        }
        if let Some(path) = self.recycle_ask.clone() {
            ui.open_dialog("recycle");
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().to_string())
                .unwrap_or_else(|| path.to_string_lossy().to_string());
            let confirmed = ui
                .alert_dialog("recycle", "移到回收站？")
                .description(format!("「{name}」会被移到回收站，可从回收站还原。"))
                .cancel("取消")
                .confirm("移到回收站")
                .danger()
                .confirmed();
            let dismissed = ui.dialog_dismissed("recycle");
            if confirmed {
                self.recycle_ask = None;
                if winx::recycle_path(path.as_os_str()) {
                    self.last_launch = Some(format!("已移到回收站：{name}"));
                    ui.toast(format!("已移到回收站：{name}"))
                        .key("settings-toast");
                } else {
                    ui.toast("移到回收站失败").key("settings-toast");
                }
            } else if dismissed {
                self.recycle_ask = None;
            }
        }
    }

    fn palette_ui(&mut self, ui: &mut Ui<'_>) {
        // 首帧按展开高度锚定顶部位置，输入展开时不跳动。
        if std::mem::take(&mut self.place_palette) {
            place_window_at(ui, PALETTE_EXPANDED_H, PALETTE_TOP);
        }
        if let Some(at) = self.summon_at.take() {
            self.summon_ms = at.elapsed().as_secs_f32() * 1000.0;
        }
        let tokens = self.tokens();
        let muted = tokens.muted;
        let clear = Color::hex(0xFFFFFF).alpha(0.0);

        let reset = std::mem::take(&mut self.palette_reset);
        if reset {
            self.query.clear();
            self.selected = 0;
            self.action_panel = false;
            self.file_kind = 0;
            self.file_sort = finder::FileSort::Relevance;
            self.file_selection.clear();
            self.file_anchor = 0;
        }

        // 悬浮条里再按一次「动作面板」快捷键即收起，和全局唤醒热键的开关语义一致。
        if let Some(shortcut) = Shortcut::parse(&self.store.keys.palette)
            && ui.shortcut_pressed(shortcut)
        {
            self.hide_palette(ui);
            return;
        }

        if let Some(toast) = self.pending_toast.take() {
            ui.toast(toast);
        }
        let empty = self.query.trim().is_empty();
        let target_h = if empty {
            PALETTE_COMPACT_H
        } else {
            PALETTE_EXPANDED_H
        };
        if (self.palette_height - target_h).abs() > 0.5 {
            self.palette_height = target_h;
            ui.set_window_size(PALETTE_W, target_h);
        }

        let raw_query = self.query.clone();
        let hits = if empty {
            self.query_ms = 0.0;
            Vec::new()
        } else {
            self.cached_search(
                1,
                &raw_query,
                launcher::SearchOptions::PALETTE
                    .with_files(file_kind_at(self.file_kind), self.file_sort),
            )
        };
        let n = hits.len();
        if n == 0 {
            self.selected = 0;
        } else if self.selected >= n {
            self.selected = n - 1;
        }
        let parsed = search::parse(&self.query);
        let content_pending =
            parsed.mode == search::Mode::Content && self.launcher.content_pending(&parsed.text);
        if content_pending {
            ui.request_repaint_after(std::time::Duration::from_millis(120));
        }
        if parsed.mode == search::Mode::Files {
            let valid: std::collections::BTreeSet<std::path::PathBuf> =
                hits.iter().filter_map(hit_file_path).cloned().collect();
            self.file_selection.retain(|path| valid.contains(path));
            if self.file_selection.is_empty() || self.file_anchor >= n {
                self.file_anchor = self.selected;
            }
        } else {
            self.file_selection.clear();
        }

        let mut activate: Option<(Hit, ActionKind)> = None;
        let mut capture_text = false;

        if empty {
            self.action_panel = false;
            if ui.take_key(Key::Escape) {
                self.hide_palette(ui);
            }
        } else if self.action_panel {
            let actions = hits
                .get(self.selected)
                .map(launcher::actions)
                .unwrap_or_default();
            if ui.take_key(Key::Down) && !actions.is_empty() {
                self.action_index = (self.action_index + 1) % actions.len();
            }
            if ui.take_key(Key::Up) && !actions.is_empty() {
                self.action_index = (self.action_index + actions.len() - 1) % actions.len();
            }
            if ui.take_key(Key::Escape) {
                self.action_panel = false;
            }
            if ui.take_key(Key::Tab) {
                self.action_panel = false;
            }
            if ui.take_key(Key::Enter)
                && let Some(hit) = hits.get(self.selected).cloned()
                && let Some(action) = actions.get(self.action_index)
            {
                activate = Some((hit, action.kind));
            }
        } else {
            let extend = parsed.mode == search::Mode::Files && ui.input().shift;
            if ui.take_key(Key::Escape) {
                self.hide_palette(ui);
            }
            if ui.take_key(Key::Down) && n > 0 {
                let before = self.selected;
                self.selected = if extend {
                    (before + 1).min(n - 1)
                } else {
                    (before + 1) % n
                };
                if parsed.mode == search::Mode::Files {
                    if extend {
                        if self.file_selection.is_empty() {
                            self.file_anchor = before;
                        }
                        let anchor = self.file_anchor;
                        self.select_file_range(&hits, anchor, self.selected);
                    } else {
                        self.file_selection.clear();
                        self.file_anchor = self.selected;
                    }
                }
            }
            if ui.take_key(Key::Up) && n > 0 {
                let before = self.selected;
                self.selected = if extend {
                    before.saturating_sub(1)
                } else {
                    (before + n - 1) % n
                };
                if parsed.mode == search::Mode::Files {
                    if extend {
                        if self.file_selection.is_empty() {
                            self.file_anchor = before;
                        }
                        let anchor = self.file_anchor;
                        self.select_file_range(&hits, anchor, self.selected);
                    } else {
                        self.file_selection.clear();
                        self.file_anchor = self.selected;
                    }
                }
            }
            if parsed.mode == search::Mode::Files {
                if ui.take_key(Key::Tab) {
                    let backwards = ui.input().shift;
                    self.cycle_file_kind(backwards);
                    ui.request_repaint();
                }
                if n > 0
                    && let Some(shortcut) = Shortcut::parse("ctrl-right")
                    && ui.shortcut_pressed(shortcut)
                {
                    self.action_panel = true;
                    self.action_index = 0;
                }
            } else if ui.take_key(Key::Tab) && n > 0 {
                self.action_panel = true;
                self.action_index = 0;
            }
            let enter = ui.take_key(Key::Enter);
            if enter && n > 0 {
                let ctrl = ui.input().command;
                if let Some(hit) = hits.get(self.selected).cloned() {
                    let kind = if ctrl {
                        ActionKind::RunAsAdmin
                    } else {
                        ActionKind::Open
                    };
                    activate = Some((hit, kind));
                }
            }
        }

        if !self.action_panel
            && parsed.mode == search::Mode::Files
            && n > 0
            && let Some(shortcut) = Shortcut::parse("ctrl-shift-y")
            && ui.shortcut_pressed(shortcut)
        {
            let path = hits.get(self.selected).and_then(|hit| match &hit.target {
                launcher::Target::File { path, .. } => Some(path.clone()),
                _ => None,
            });
            if let Some(path) = path {
                self.open_file_preview(ui, &path);
            }
        }
        let copy_files_shortcut = Shortcut::parse("ctrl-shift-c")
            .is_some_and(|s| ui.shortcut_pressed(s))
            || (self.file_selection.len() > 1
                && Shortcut::parse("ctrl-c").is_some_and(|s| ui.input().shortcuts.contains(&s)));
        if parsed.mode == search::Mode::Files
            && !self.file_selection.is_empty()
            && copy_files_shortcut
        {
            self.copy_file_selection(ui);
        }

        let panel = if empty {
            ui.column().w_fill().p(6).gap(0)
        } else {
            ui.column().fill().p(6).gap(0)
        };
        let border = if tokens.dark {
            tokens.glass_border
        } else {
            tokens.line
        };
        panel
            .rounded(tokens.radius)
            .bg(tokens.card)
            .border(1.0, border)
            .children(|ui| {
                ui.row()
                    .w_fill()
                    .items_center()
                    .gap(10)
                    .px(10)
                    .py(8)
                    .drag_window()
                    .children(|ui| {
                        logo_marks(ui, 6.0, tokens.primary);
                        let input = ui
                            .text_input(&mut self.query)
                            .placeholder("搜索应用、设置、书签、插件与文件 · > @ # ~文件 ?内容 = · 本地搜索 / find")
                            .w_fill()
                            .autofocus();
                        let resp = input.response();
                        if reset {
                            ui.focus(&resp);
                        }
                        if ui.button("取选中").ghost().small().clicked() {
                            capture_text = true;
                        }
                    });
                if empty {
                    return;
                }
                ui.separator();

                if parsed.mode == search::Mode::Files && !self.action_panel {
                    self.context_bar_ui(ui, &tokens);
                    self.file_controls_ui(ui, &tokens);
                    self.invalid_file_syntax_bar(ui, &parsed.text, &tokens);
                }

                if self.action_panel {
                    let actions = hits
                        .get(self.selected)
                        .map(launcher::actions)
                        .unwrap_or_default();
                    ui.scroll().w_fill().h_fill().px(6).py(6).children(|ui| {
                        ui.column().w_fill().gap(1).children(|ui| {
                            ui.text("选择动作 · Enter 执行 · Esc 返回")
                                .text_size(font_px(9.0))
                                .text_color(muted)
                                .my(3.0);
                            for (index, action) in actions.iter().enumerate() {
                                let active = index == self.action_index;
                                let (_, row) = ui
                                    .row()
                                    .w_fill()
                                    .items_center()
                                    .gap(8)
                                    .px(10)
                                    .py(7)
                                    .rounded(tokens.radius_md)
                                    .bg(if active { tokens.selected } else { clear })
                                    .hover(|s| s.bg(tokens.glass_strong))
                                    .children_with_response(|ui| {
                                        ui.text(action.label)
                                            .text_size(font_px(11.0))
                                            .text_color(if active { tokens.text } else { muted });
                                    });
                                if row.clicked() {
                                    self.action_index = index;
                                    if let Some(hit) = hits.get(self.selected).cloned() {
                                        activate = Some((hit, action.kind));
                                    }
                                }
                            }
                        });
                    });
                } else if n == 0 {
                    ui.column()
                        .w_fill()
                        .h_fill()
                        .justify_center()
                        .items_center()
                        .gap(4)
                        .children(|ui| {
                            ui.text("没有找到匹配的结果")
                                .text_size(font_px(12.0))
                                .text_color(tokens.text);
                            let empty_hint = if parsed.mode == search::Mode::Content {
                                if !self.store.content_search {
                                    "内容搜索未开启：设置 → 隐私与权限 → 文件内容搜索".to_string()
                                } else if content_pending {
                                    "正在查询 Windows Search 系统索引…".to_string()
                                } else if let Some(err) = self.launcher.content_error(&parsed.text)
                                {
                                    err
                                } else {
                                    "Windows Search 索引中没有匹配内容".to_string()
                                }
                            } else {
                                parsed.mode.empty_hint().to_string()
                            };
                            ui.text(empty_hint.as_str())
                                .text_size(font_px(10.0))
                                .text_color(muted);
                        });
                } else {
                    ui.scroll().w_fill().h_fill().px(6).py(6).children(|ui| {
                        ui.column().w_fill().gap(1).children(|ui| {
                            let mut last_group: Option<launcher::Group> = None;
                            for (pos, hit) in hits.iter().enumerate() {
                                if last_group != Some(hit.group) {
                                    last_group = Some(hit.group);
                                    ui.text(hit.group.label())
                                        .text_size(font_px(9.0))
                                        .text_color(muted)
                                        .my(3.0);
                                }
                                let active = self.selected == pos;
                                let clip = match &hit.target {
                                    launcher::Target::Clip(hash) => self.clip_thumb(*hash),
                                    _ => None,
                                };
                                let thumb = hit.icon.as_ref().or(clip.as_ref());
                                let selected_multi = hit_file_path(hit)
                                    .is_some_and(|path| self.file_selection.contains(path));
                                let row = hit_row(ui, hit, active, selected_multi, &tokens, thumb);
                                if let Some(path) = hit_file_path(hit) {
                                    let paths: Vec<std::path::PathBuf> = if selected_multi
                                        && !self.file_selection.is_empty()
                                    {
                                        self.file_selection.iter().cloned().collect()
                                    } else {
                                        vec![path.clone()]
                                    };
                                    let _ = ui.drag_out(&row, || DragOut::files(paths));
                                }
                                if row.clicked() {
                                    if parsed.mode == search::Mode::Files && ui.input().shift {
                                        let anchor = if self.file_selection.is_empty() {
                                            self.selected
                                        } else {
                                            self.file_anchor
                                        };
                                        self.select_file_range(&hits, anchor, pos);
                                        self.selected = pos;
                                    } else {
                                        self.file_selection.clear();
                                        self.file_anchor = pos;
                                        self.selected = pos;
                                        activate = Some((hit.clone(), ActionKind::Open));
                                    }
                                }
                                if active {
                                    ui.scroll_into_view(&row);
                                }
                            }
                        });
                    });
                }

                ui.separator();
                ui.row()
                    .w_fill()
                    .items_center()
                    .justify_between()
                    .px(14)
                    .py(6)
                    .children(|ui| {
                        let mode = if parsed.mode == search::Mode::All {
                            String::new()
                        } else {
                            format!(" · {}", parsed.mode.hint())
                        };
                        let note = self
                            .launcher
                            .files
                            .note()
                            .map(|note| format!(" · {note}"))
                            .unwrap_or_default();
                        ui.text(format!(
                            "{} 个结果{mode} · {:.1} ms · 唤起 {:.0} ms{note}",
                            n, self.query_ms, self.summon_ms
                        ))
                        .text_size(font_px(10.0))
                        .text_color(muted);
                        ui.row().items_center().gap(10).children(|ui| {
                            hint(ui, "选择", "↑ ↓", &tokens);
                            if parsed.mode == search::Mode::Files {
                                hint(ui, "类型", "Tab", &tokens);
                                hint(ui, "动作", "Ctrl →", &tokens);
                                hint(ui, "预览", "Ctrl Shift Y", &tokens);
                            } else {
                                hint(ui, "动作", "Tab", &tokens);
                            }
                            hint(ui, "打开", "Enter", &tokens);
                            hint(ui, "关闭", "Esc", &tokens);
                        });
                    });
            });

        if capture_text {
            match winx::capture_selected_text() {
                Some(text) => {
                    self.query = text;
                    self.selected = 0;
                    ui.request_repaint();
                }
                None => {
                    ui.toast("没有取到选中文本");
                }
            }
        }
        if let Some((hit, kind)) = activate {
            let stays_in_palette = kind == ActionKind::Preview
                || matches!(hit.target, launcher::Target::FileSearch { .. });
            let opens_workbench = matches!(
                hit.target,
                launcher::Target::Plugin(_)
                    | launcher::Target::CalcPaper { .. }
                    | launcher::Target::Translate { .. }
                    | launcher::Target::FileSearchView { .. }
            );
            if self.open_hit(ui, &hit, kind) {
                if opens_workbench {
                    // 插件页与大视图渲染在主工作台里，关闭悬浮条并切回主窗。
                    self.focus_return = None;
                    self.want_main = true;
                    ui.waker().wake();
                } else if !stays_in_palette {
                    self.hide_palette_after_launch(ui);
                }
            }
        }
    }
}

/// 自绘的窗口按钮：最小化 / 最大化(还原) / 关闭；返回是否点击了最大化/还原按钮。
fn window_controls(ui: &mut Ui<'_>, t: &Tokens, maximized: bool) -> bool {
    let ink = t.text;
    let hover_bg = t.text.alpha(0.07);

    let (_, min_btn) = ui
        .row()
        .size(30, 26)
        .rounded(t.radius_sm)
        .items_center()
        .justify_center()
        .hover(|s| s.bg(hover_bg))
        .children_with_response(|ui| {
            ui.row().size(10, 1.5).bg(ink);
        });
    if min_btn.clicked() {
        ui.minimize_window();
    }

    let (_, max_btn) = ui
        .row()
        .size(30, 26)
        .rounded(t.radius_sm)
        .items_center()
        .justify_center()
        .hover(|s| s.bg(hover_bg))
        .children_with_response(|ui| {
            if maximized {
                ui.stack().size(12, 12).children(|ui| {
                    ui.row()
                        .absolute()
                        .left(0)
                        .top(2)
                        .size(8, 8)
                        .rounded(2)
                        .border(1, ink);
                    ui.row()
                        .absolute()
                        .left(3)
                        .top(0)
                        .size(8, 8)
                        .rounded(2)
                        .border(1, ink);
                });
            } else {
                ui.row().size(9, 9).rounded(2).border(1, ink);
            }
        });
    let toggle_max = max_btn.clicked();

    let (_, close_btn) = ui
        .row()
        .size(30, 26)
        .rounded(t.radius_sm)
        .items_center()
        .justify_center()
        .hover(|s| s.bg(t.primary.alpha(0.14)))
        .children_with_response(|ui| {
            ui.text("×").text_size(font_px(15.0)).text_color(ink);
        });
    if close_btn.clicked() {
        ui.request_close();
    }
    toggle_max
}

// ── 窗口摆位 ───────────────────────────────────────────────────────────────
//
// 工作台与悬浮条都是固定尺寸的无边框窗口，位置由程序决定：工作台每次打开都在屏幕正中，
// 悬浮条每次出现都居中偏上。CPUI 在画一帧时收集 `set_window_position`，并在窗口真正
// 显示之前应用（新建的第一帧、隐藏后重新显示的那一帧都算），所以只在「这一帧要出现」时
// 调一次就够，平时不干预——用户仍然可以把窗口拖到别处。

/// 把窗口摆到显示器可用区域的固定落点。
///
/// `top` 是窗口在「去掉任务栏后多出来的竖向空间」里的位置：`0.5` 是正中，越小越往上。
/// 显示器按窗口当前所在的那块算；窗口还没落到任何显示器上时退回主显示器。
fn place_window(ui: &mut Ui<'_>, top: f32) {
    let (_, h) = ui.window_size();
    place_window_at(ui, h, top);
}

fn current_monitor(ui: &Ui<'_>) -> Option<cpui::Monitor> {
    let cursor = winx::cursor_pos();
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
    let Some(monitor) = current_monitor(ui) else {
        return;
    };
    let area = monitor.work_area;
    let (w, _) = ui.window_size();
    let x = area.x + ((area.w - w) * 0.5).max(0.0);
    let y = area.y + ((area.h - anchor_h) * top).max(0.0);
    ui.set_window_position(x.round(), y.round());
}

// ── 窗口圆角 ───────────────────────────────────────────────────────────────
//
// CPUI 只让「可缩放」的无边框窗口拿到 Windows 11 的系统圆角（见 `Options::decorations`），
// 而主窗、悬浮条、取色浮窗都是固定尺寸（`resizable(false)`），默认被裁成直角。这里直接给
// 窗口句柄设圆角属性：四个角与系统里其它窗口一致地变圆，窗口尺寸和内容坐标都不变，也不加
// 系统边框。Windows 10 及更早没有这个属性，调用失败即保持系统原本的直角。

/// `DWMWA_WINDOW_CORNER_PREFERENCE`：窗口圆角偏好。
const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
/// `DWMWCP_ROUND`：四角都用圆角（窗口最大化时系统自动改回直角）。
const DWMWCP_ROUND: i32 = 2;
/// `DWMWA_BORDER_COLOR`：窗口边框颜色。
const DWMWA_BORDER_COLOR: u32 = 34;
/// `DWMWA_COLOR_NONE`：不画边框。
const DWMWA_COLOR_NONE: u32 = 0xFFFF_FFFE;

#[link(name = "dwmapi")]
unsafe extern "system" {
    /// 设置一个 DWM 窗口属性；系统没有该属性时返回失败码。
    fn DwmSetWindowAttribute(
        hwnd: *mut core::ffi::c_void,
        attribute: u32,
        value: *const core::ffi::c_void,
        size: u32,
    ) -> i32;
}

/// 把正在绘制的窗口裁成四个圆角（Windows 11 起生效）。
///
/// 同一个窗口只设置一次：`done` 记录处理过的窗口句柄；悬浮条隐藏后再显示、取色浮窗
/// 关掉再打开都会拿到新句柄，各自还会再设一次。
fn round_window(ui: &Ui<'_>, done: &mut Vec<isize>) {
    use cpui::raw_window_handle::{HasWindowHandle, RawWindowHandle};

    let Ok(handle) = ui.window_handle() else {
        return;
    };
    let RawWindowHandle::Win32(win32) = handle.as_raw() else {
        return;
    };
    let hwnd = win32.hwnd.get();
    if done.contains(&hwnd) {
        return;
    }
    done.push(hwnd);
    let preference = DWMWCP_ROUND;
    let no_border = DWMWA_COLOR_NONE;
    // SAFETY: `hwnd` 是本线程正在绘制的活窗口；`preference` 是本地 `i32`，在调用期间有效，
    // `size` 就是它的字节数；这次调用只改窗口的 DWM 属性，失败也不影响绘制。
    unsafe {
        DwmSetWindowAttribute(
            hwnd as *mut core::ffi::c_void,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&raw const preference).cast(),
            std::mem::size_of::<i32>() as u32,
        );
        // 同上：系统默认会在圆角外再描一条 1px 灰边，这里关掉，让圆角直接接上窗口自己的底色。
        DwmSetWindowAttribute(
            hwnd as *mut core::ffi::c_void,
            DWMWA_BORDER_COLOR,
            (&raw const no_border).cast(),
            std::mem::size_of::<u32>() as u32,
        );
    }
}

fn hint(ui: &mut Ui<'_>, label: &str, key: &str, t: &Tokens) {
    ui.row().items_center().gap(4).children(|ui| {
        if !label.is_empty() {
            ui.text(label).text_size(font_px(9.0)).text_color(t.muted);
        }
        ui.row()
            .px(5)
            .py(1)
            .rounded(5)
            .border(1, t.line)
            .children(|ui| {
                ui.text(key).text_size(font_px(9.0)).text_color(t.muted);
            });
    });
}

/// 侧栏底部的一行：图标 + 标题 + 可选的快捷键提示；激活时套一层玻璃底。
///
/// 设置与关于共用，保证两行的内边距、图标列与悬停反馈完全一致。
fn footer_row(
    ui: &mut Ui<'_>,
    t: &Tokens,
    glyph: &str,
    label: &str,
    key: &str,
    active: bool,
) -> bool {
    let row = ui
        .row()
        .w_fill()
        .items_center()
        .gap(8)
        .px(8)
        .py(6)
        .rounded(t.radius_sm);
    let row = if active {
        row.bg(t.glass_strong).border(1, t.glass_border)
    } else {
        row.hover(|s| s.bg(t.glass))
    };
    let (_, resp) = row.children_with_response(|ui| {
        ui.text(glyph)
            .text_size(font_px(10.0))
            .text_color(if active { t.primary } else { t.muted });
        ui.text(label)
            .text_size(font_px(11.0))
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

/// 品牌标：实心圆角方块 + 向左下退去的一层淡影（“瞬间唤起”）。
///
/// 比例取自 [`TILES`] / [`BBOX`] / [`RADIUS`]，与窗口图标、托盘图标同源；
/// `sz` 沿用旧调用的基准尺寸，外接框边长是它的 8/3 倍。`color` 是方块颜色：
/// 标题栏、悬浮条用主题主色，关于页把它铺在主色底片上时用主色上的文字色。
pub(crate) fn logo_marks(ui: &mut Ui<'_>, sz: f32, color: Color) {
    let side = sz * 8.0 / 3.0;
    let unit = side / BBOX;
    let radius = RADIUS * unit;
    ui.canvas(side, side).pointer_events_none().paint(|p| {
        for (tx, ty, a) in TILES {
            p.rounded(
                Rect::new((tx - 0.62) * unit, ty * unit, unit, unit),
                radius,
                color.alpha(a),
            );
        }
    });
}

fn item_icon(ui: &mut Ui<'_>, item: &Item, sz: f32, fs: f32, t: &Tokens) {
    ui.row()
        .size(sz, sz)
        .rounded(t.radius_sm)
        .bg(t.icon_plugin_bg)
        .justify_center()
        .items_center()
        .children(|ui| {
            ui.text(item.glyph)
                .text_size(font_px(fs))
                .font_weight(t.title_weight())
                .letter_spacing(t.title_tracking())
                .text_color(t.icon_plugin_fg);
        });
}

/// 工作台一体化外壳：无外层渐变底框与外圈留白，最大化时直角铺满。
fn window_shell<'u, 'a>(
    ui: &'u mut Ui<'a>,
    t: &Tokens,
    maximized: bool,
) -> cpui::Container<'u, 'a> {
    let border = if t.dark { t.glass_border } else { t.line };
    let c = ui.column().fill().gap(0).bg(t.bg);
    if maximized {
        c
    } else {
        c.rounded(t.radius).border(1.0, border)
    }
}

/// 窗口弥散光底：底色 + 主题定义的多团径向光斑。
///
/// 光斑数量、位置、尺寸和强度都由 `Tokens::glows` 决定；CPUI 没有
/// backdrop-filter，靠足够平滑的径向渐变模拟弥散光。
pub(crate) fn paint_backdrop(ui: &mut Ui<'_>, t: &Tokens) {
    ui.canvas(Sizing::FILL, Sizing::FILL).paint(|p| {
        let (w, h) = p.size();
        p.rect(Rect::new(0.0, 0.0, w, h), t.bg);
        if !t.glow_enabled {
            return;
        }
        for glow in t.glows {
            let size = w * glow.size;
            let rect = Rect::new(
                w * glow.center.0 - size * 0.5,
                h * glow.center.1 - size * 0.5,
                size,
                size,
            );
            let fade = glow.fade.clamp(0.05, 1.0);
            let stops = [
                ColorStop::new(glow.color.alpha(glow.strength), 0.0),
                ColorStop::new(glow.color.alpha(glow.strength * 0.45), fade * 0.55),
                ColorStop::new(glow.color.alpha(0.0), fade),
            ];
            p.fill_gradient(rect, 0.0, GradientShape::Radial, &stops);
        }
    });
}

/// 首页四张固定卡片：保留最早的内置入口，新增工具从插件市场与分类页进入。
fn featured(slot: usize) -> usize {
    const IDS: [&str; 4] = ["hosts", "calculator", "qrcode", "color-picker"];
    IDS.get(slot)
        .and_then(|id| items::resolve(id))
        .map(|item| item.plugin)
        .unwrap_or_else(|| slot.min(PLUGINS.len().saturating_sub(1)))
}

/// 首页「热门推荐」：挑几个覆盖不同分类的高频工具，尚未实现时回退到前四个。
fn recommended() -> Vec<usize> {
    const IDS: [&str; 6] = [
        "uuid-generator",
        "json-viewer",
        "crontab-generator",
        "ipv4-subnet-calculator",
        "text-statistics",
        "color-converter",
    ];
    let mut out: Vec<usize> = IDS
        .iter()
        .filter_map(|id| items::resolve(id).map(|item| item.plugin))
        .collect();
    if out.is_empty() {
        out.extend(0..PLUGINS.len().min(4));
    }
    out
}

impl App for State {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        let window = ui.window();
        if window == palette_window() {
            self.palette_ui(ui);
        } else if window == preview_window() {
            self.preview_ui(ui);
        } else if window == plugins::media::color::loupe_window() {
            // 系统圆角：透明主窗与悬浮条自绘圆角，仅对不透明的取色浮窗走 DWM 圆角。
            round_window(ui, &mut self.rounded);
            let tokens = self.tokens();
            self.color.loupe_ui(ui, &tokens);
        } else {
            self.main_ui(ui);
        }
    }

    fn close_requested(&mut self, window: Window) -> bool {
        if window == preview_window() {
            self.preview = None;
            self.preview_rx = None;
            self.close_preview = false;
            return true;
        }
        if window != Window::MAIN {
            if window == palette_window() {
                self.palette_visible = false;
                self.action_panel = false;
            }
            return true;
        }
        if self.store.toggles.tray && self.store.toggles.minimize_to_tray && self.tray.is_some() {
            self.hide_main = true;
            return false;
        }
        if self.store.toggles.confirm_exit && !self.quit_ask {
            self.quit_ask = true;
            return false;
        }
        self.quit_requested = true;
        false
    }

    fn update(&mut self, app: &mut AppControl<'_>) {
        if std::mem::take(&mut self.quit_requested) {
            app.quit();
            return;
        }
        self.instance.wake_with(app.waker());
        if self.launcher.poll() {
            self.invalidate_search_cache();
        }
        if self.launcher.refresh_windows(store::now_secs()) {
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
        if let Some(rx) = &self.preview_rx {
            match rx.try_recv() {
                Ok(loaded) => {
                    self.preview = Some(loaded);
                    self.preview_rx = None;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {}
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    self.preview_rx = None;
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
        let activations: Vec<_> = self.instance.activations().collect();
        for activation in activations {
            self.focus_main(app, activation.activation_token());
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
        if std::mem::take(&mut self.want_preview) {
            if app.windows().contains(&preview_window()) {
                app.focus_window(preview_window());
            } else {
                app.open_window(preview_window(), preview_options(self.preview_pos));
                app.focus_window(preview_window());
            }
        }
        if std::mem::take(&mut self.close_preview) {
            if app.windows().contains(&preview_window()) {
                app.close_window(preview_window());
            }
            self.preview = None;
            self.preview_rx = None;
            if self.palette_visible {
                app.focus_window(palette_window());
            } else if self.main_visible {
                app.focus_window(Window::MAIN);
            }
        }
        let loupe = plugins::media::color::loupe_window();

        if std::mem::take(&mut self.color.show_loupe) {
            // 取色浮窗按需创建：CPUI 里创建时隐藏的窗口再 show_window 不会出现。
            app.open_window(loupe, plugins::media::color::loupe_options());
            app.focus_window(loupe);
        }
        if std::mem::take(&mut self.color.close_loupe) {
            app.close_window(loupe);
            self.show_main(app);
        }
        if self.color.just_started {
            self.color.just_started = false;
            app.focus_window(loupe);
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
                            let tip = Shortcut::parse(&self.store.keys.summon)
                                .map(|shortcut| format!("rutools · {shortcut} 唤起"))
                                .unwrap_or_else(|| "rutools · 全局唤醒未设置".to_string());
                            tray.set_tooltip(&tip);
                            tray.set_menu(
                                &TrayMenu::new()
                                    .item(TrayItem::new("open", "打开 rutools"))
                                    .item(TrayItem::new("palette", "显示悬浮条"))
                                    .separator()
                                    .item(TrayItem::new("quit", "退出 rutools")),
                            );
                            tray.wake_with(app.waker());
                            self.tray = Some(tray);
                        }
                        Err(e) => eprintln!("tray unavailable: {e}"),
                    }
                }
            }
        } else {
            self.tray = None;
            self.tray_tried = false;
        }
        if let Some(tray) = &self.tray {
            tray.wake_with(app.waker());
        }
        let tray_events: Vec<TrayEvent> = self.tray.iter().flat_map(|t| t.events()).collect();
        for event in tray_events {
            match event {
                TrayEvent::Clicked => self.show_main(app),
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
            && !(self.store.keys.fullscreen_guard && fullscreen::active())
        {
            self.toggle_summon(app);
        }

        if !app.windows().contains(&Window::MAIN) && self.tray.is_none() {
            app.quit();
        }
    }
}

/// 托盘图标：64×64 单色叠影方块，透明底。
///
/// 没有 squircle 底，占比比 app 图标更满，16px 任务栏上也认得出。
fn app_icon() -> Option<Bitmap> {
    brand_icon(64, 0.94)
}

/// 生成 `size`×`size` 的品牌标：实块 + 一层淡影，外接框占图标 `extent`。
///
/// 与 logo_marks、导出的 png 是同一套比例。每个像素按 4×4 子采样求覆盖率
/// 再取平均，圆角边缘没有锯齿；单一主色在浅色与深色任务栏上都看得清。
fn brand_icon(size: usize, extent: f32) -> Option<Bitmap> {
    let (s, ss) = (size, 4usize);
    let mut buf = vec![0u8; s * s * 4];
    let unit = s as f32 * extent / BBOX;
    let ox = (s as f32 - BBOX * unit) * 0.5 - 0.62 * unit;
    let oy = (s as f32 - BBOX * unit) * 0.5;
    let samples = (ss * ss) as f32;

    for y in 0..s {
        for x in 0..s {
            let mut coverage = 0.0;
            for sy in 0..ss {
                for sx in 0..ss {
                    let px = x as f32 + (sx as f32 + 0.5) / ss as f32;
                    let py = y as f32 + (sy as f32 + 0.5) / ss as f32;
                    let mut alpha = 0.0f32;
                    for (tx, ty, a) in TILES {
                        if inside_round_rect(
                            px,
                            py,
                            ox + tx * unit,
                            oy + ty * unit,
                            unit,
                            RADIUS * unit,
                        ) {
                            alpha = alpha.max(a);
                        }
                    }
                    coverage += alpha;
                }
            }
            let at = (y * s + x) * 4;
            let a = (coverage / samples * 255.0).round() as u8;
            buf[at..at + 4].copy_from_slice(&[BRAND_RGB[0], BRAND_RGB[1], BRAND_RGB[2], a]);
        }
    }
    Bitmap::from_rgba(s as u32, s as u32, buf)
}

/// 两块叠影方块的比例（以单块边长为 1）：（横、纵、不透明度）。
const TILES: [(f32, f32, f32); 2] = [(1.0, 0.0, 1.0), (0.62, 0.38, 0.55)];
/// 两块外接框边长，单位=单块边长。
const BBOX: f32 = 1.38;
/// app 图标里外接框占画面的比例；留出圆角边距，淡影块不会被 squircle 切到。
const EXTENT: f32 = 0.72;
/// 圆角占单块边长的比例。
const RADIUS: f32 = 0.24;
/// 品牌主色，与 tokens.css 的 --primary 一致。
const BRAND_RGB: [u8; 3] = [0x5A, 0x3B, 0xEB];

/// 点是否落在圆角方块内；`r` 是圆角半径，方块边长等于 `w`。
fn inside_round_rect(px: f32, py: f32, x: f32, y: f32, w: f32, r: f32) -> bool {
    let cx = px.clamp(x + r, x + w - r);
    let cy = py.clamp(y + r, y + w - r);
    (px - cx).powi(2) + (py - cy).powi(2) <= r * r
}

/// --dump：把索引与几条查询的结果打到标准输出，便于脚本化自检。
fn dump_stats() -> Result<(), Box<dyn std::error::Error>> {
    let store = Store::load();
    let mut launcher = Launcher::with_file_settings(store.file.clone());
    let cached_icons = launcher.apps.icon_count();
    let started = std::time::Instant::now();
    while started.elapsed() < std::time::Duration::from_secs(5) {
        launcher.poll();
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    println!("apps={}", launcher.apps.apps.len());
    println!(
        "icons={} (启动即缓存 {cached_icons}) checked={}",
        launcher.apps.icon_count(),
        launcher.apps.icon_checked_count()
    );
    println!("bookmarks={}", launcher.bookmarks.len());
    println!("settings={}", launcher.settings.len());
    println!("files={}", launcher.files.len());
    println!(
        "mem ws={:.1}MB private={:.1}MB",
        winx::working_set_mb(),
        winx::private_mb()
    );
    println!("file-index={}", launcher.files.status());
    if let Some(stats) = launcher.files.index_stats() {
        println!(
            "index-stats entries={} dirs={} names={} entry_size={}",
            stats.0, stats.1, stats.2, stats.3
        );
    }
    println!("clips={}", launcher.clips.entries().len());
    let now = store::now_secs();
    for query in [
        "calc",
        "显示",
        "github",
        "控制面板",
        "kzmb",
        "=12*30",
        "~报告",
        "~chrome",
    ] {
        let started = std::time::Instant::now();
        let hits = launcher.search(query, &store, now, launcher::SearchOptions::PALETTE);
        let ms = started.elapsed().as_secs_f32() * 1000.0;
        println!("query {query:?} -> {} hits in {ms:.2} ms", hits.len());
        for hit in hits.iter().take(3) {
            println!(
                "   [{}:{}] {}{} / {}",
                hit.group.label(),
                hit.tag.as_deref().unwrap_or(""),
                if hit.icon.is_some() { "[图标] " } else { "" },
                hit.title,
                hit.subtitle
            );
        }
    }
    for (label, kind, sort) in [
        (
            "文档+大小",
            Some(finder::FileKind::Document),
            finder::FileSort::Size,
        ),
        (
            "图片+修改时间",
            Some(finder::FileKind::Image),
            finder::FileSort::Modified,
        ),
        ("相关度", None, finder::FileSort::Relevance),
    ] {
        let started = std::time::Instant::now();
        let hits = launcher.search(
            "~报告",
            &store,
            now,
            launcher::SearchOptions::PALETTE.with_files(kind, sort),
        );
        println!(
            "file-controls {label} -> {} hits in {:.2} ms",
            hits.len(),
            started.elapsed().as_secs_f32() * 1000.0
        );
        for hit in hits.iter().take(2) {
            println!(
                "   [{}] {} / {}",
                hit.tag.as_deref().unwrap_or(""),
                hit.title,
                hit.subtitle
            );
        }
    }
    let started = std::time::Instant::now();
    let recent = launcher.search("~", &store, now, launcher::SearchOptions::PALETTE);
    println!(
        "query \"~\" -> {} recent hits in {:.2} ms",
        recent.len(),
        started.elapsed().as_secs_f32() * 1000.0
    );
    for query in [
        "~*.pdf",
        "~报告 size:>20M",
        "~modified:today",
        "~in:下载",
        "~ysbg",
        "~size:>50M",
    ] {
        let started = std::time::Instant::now();
        let hits = launcher.search(query, &store, now, launcher::SearchOptions::PALETTE);
        println!(
            "syntax {query:?} -> {} hits in {:.2} ms",
            hits.len(),
            started.elapsed().as_secs_f32() * 1000.0
        );
        for hit in hits.iter().take(2) {
            println!(
                "   [{}] {} / {}",
                hit.tag.as_deref().unwrap_or(""),
                hit.title,
                hit.subtitle
            );
        }
    }
    Ok(())
}

/// --scan：等文件索引建完，打印条目数、耗时与几条文件查询的延迟。仅供脚本自检。
fn scan_stats() -> Result<(), Box<dyn std::error::Error>> {
    let store = Store::load();
    let mut finder = finder::Finder::build_with(store.file.clone());
    let started = std::time::Instant::now();
    while started.elapsed() < std::time::Duration::from_secs(300) {
        finder.poll();
        if !finder.building() && finder.len() > 0 {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    }
    let mut report = String::new();
    let line = format!(
        "files={} status={:?} elapsed={:.2}s",
        finder.len(),
        finder.status(),
        started.elapsed().as_secs_f32()
    );
    println!("{line}");
    report.push_str(&line);
    report.push('\n');
    for query in ["报告", "chrome", "setup", "项目"] {
        let t = std::time::Instant::now();
        let hits = finder.search(query, 12);
        let line = format!(
            "query {query:?} -> {} hits in {:.2} ms",
            hits.len(),
            t.elapsed().as_secs_f32() * 1000.0
        );
        println!("{line}");
        report.push_str(&line);
        report.push('\n');
        for (file, score) in hits.iter().take(3) {
            let line = format!("   {score}  {}", file.path.to_string_lossy());
            println!("{line}");
            report.push_str(&line);
            report.push('\n');
        }
        let t = std::time::Instant::now();
        let mut stat_count = 0usize;
        for (file, _) in hits.iter().take(12) {
            if finder::stat_file(&file.path).is_some() {
                stat_count += 1;
            }
        }
        let line = format!(
            "   metadata({stat_count}/12) in {:.2} ms",
            t.elapsed().as_secs_f32() * 1000.0
        );
        println!("{line}");
        report.push_str(&line);
        report.push('\n');
    }
    let _ = std::fs::write(std::env::temp_dir().join("rutools-scan.txt"), report);
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if std::env::args().any(|arg| arg == "--dump") {
        return dump_stats();
    }
    if std::env::args().any(|arg| arg == "--scan") {
        return scan_stats();
    }
    let instance = match SingleInstance::acquire("com.rutools.launcher")? {
        Acquired::Held(instance) => instance,
        Acquired::Forwarded => return Ok(()),
    };
    let shortcuts = GlobalShortcuts::new("com.rutools.launcher")?;
    let mut store = Store::load();
    // 字号档位要在建窗之前生效：主题 token 里的字号也走 font_px。
    theme::set_font_scale(store.font_scale);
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
    let theme_index = theme::find(&store.theme).unwrap_or(theme::DEFAULT_THEME);
    let theme_id = theme::at(theme_index).id;
    // 主题被移除后（例如旧的 classic），把状态迁回当前默认主题。
    if !store.theme.is_empty() && store.theme != theme_id {
        store.set_theme(theme_id);
    }
    let tokens = theme::at(theme_index)
        .tokens
        .with_accent(theme::accent_color(&store.accent));
    let autostart_on = autostart::enabled();
    let base = Options::new("rutools")
        .size(MAIN_SIZE.0 as u32, MAIN_SIZE.1 as u32)
        .themes(tokens.cpui(), tokens.cpui());
    let mut options = theme::ui_font(base)
        .decorations(false)
        .transparent(true)
        .resizable(false);
    // 标题栏与任务栏图标：256 版品牌标。
    if let Some(icon) = brand_icon(256, EXTENT) {
        options = options.icon(icon);
    }
    let file_settings = store.file.clone();
    cpui::run(
        options,
        State {
            view: View::Home,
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
            pages: plugins::empty_pages(),
            shortcuts,
            instance,
            tray: None,
            tray_tried: false,
            rounded: Vec::new(),
            // 主窗随 cpui::run 一起显示：第一帧就摆正中。
            place_main: true,
            place_palette: false,
            main_visible: true,
            main_maximized: false,
            main_restore_pos: None,
            palette_visible: false,
            palette_height: PALETTE_COMPACT_H,
            want_palette: false,
            want_main: false,
            close_palette: false,
            palette_restore_focus: false,
            launcher: Launcher::with_file_settings(file_settings),
            hits_version: 0,
            search_cache: None,
            action_panel: false,
            action_index: 0,
            focus_return: None,
            summon_at: None,
            summon_ms: 0.0,
            query_ms: 0.0,
            hotkey_warned: false,
            dropped: Vec::new(),
            file_kind: 0,
            file_sort: finder::FileSort::Relevance,
            preview: None,
            preview_rx: None,
            preview_pos: (100.0, 100.0),
            want_preview: false,
            close_preview: false,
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
mod pitfall_guards {
    use std::path::Path;

    fn collect_rs_files(dir: &Path, out: &mut Vec<std::path::PathBuf>) {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path.is_dir() {
                    collect_rs_files(&path, out);
                } else if path.extension().and_then(|s| s.to_str()) == Some("rs") {
                    out.push(path);
                }
            }
        }
    }

    /// 把消融评估与历史踩坑中反复出现的代码模式固化为自动化防回归检查。
    #[test]
    fn cpui_and_win32_pitfall_guards() {
        let src_dir = Path::new(env!("CARGO_MANIFEST_DIR")).join("src");
        let mut files = Vec::new();
        collect_rs_files(&src_dir, &mut files);
        assert!(!files.is_empty(), "未扫描到 src/**/*.rs");

        for path in files {
            let content = std::fs::read_to_string(&path).expect("读取源码失败");
            let rel = path
                .strip_prefix(env!("CARGO_MANIFEST_DIR"))
                .unwrap_or(&path)
                .to_string_lossy();
            if rel.ends_with("main.rs") {
                // 跳过本测试模块自身，避免关键字自匹配。
                let body = content
                    .split("mod pitfall_guards")
                    .next()
                    .unwrap_or(&content);
                check_lines(&rel, body);
            } else {
                check_lines(&rel, &content);
            }
        }
    }

    fn check_lines(rel: &str, body: &str) {
        for (idx, line) in body.lines().enumerate() {
            let trimmed = line.trim();
            if trimmed.starts_with("//") {
                continue;
            }
            let code = trimmed.split("//").next().unwrap_or(trimmed);
            assert!(
                !code.contains("SetWindowPos"),
                "{rel}:{} 禁止调用 SetWindowPos（CPUI 浮窗应在创建时用 Options::position 定位）",
                idx + 1
            );
            assert!(
                !code.contains("Microsoft/Windows/Start Menu"),
                "{rel}:{} 开始菜单路径必须用 PathBuf::join，避免正斜杠导致 SHGetFileInfoW 返回 0",
                idx + 1
            );
            assert!(
                !(code.contains(".w(1)") || code.contains(".w(1.0)")),
                "{rel}:{} 请使用 ui.vertical_separator()，不要手画 1px 矩形充当竖向分隔线",
                idx + 1
            );
        }
    }

    #[test]
    fn nav_shows_only_plugin_categories() {
        assert!(
            !crate::NAV
                .iter()
                .any(|(_, label, cat)| *label == "系统工具" || *cat == Some("系统工具")),
            "工作台侧栏不应再显示系统工具"
        );
        for category in crate::plugins::CATEGORIES {
            assert!(
                crate::NAV.iter().any(|(_, _, cat)| *cat == Some(category)),
                "分类缺少侧栏入口: {category}"
            );
        }
        for plugin in crate::PLUGINS.iter() {
            assert!(
                crate::NAV
                    .iter()
                    .any(|(_, _, cat)| *cat == Some(plugin.category)),
                "插件分类缺少侧栏入口: {} -> {}",
                plugin.id,
                plugin.category
            );
        }
    }

    #[test]
    fn calc_paper_plugin_index_matches_metadata() {
        let idx = crate::calc_paper_plugin_index().expect("应能找到 math-evaluator 插件");
        let plugin = &crate::PLUGINS[idx];
        assert_eq!(plugin.id, "math-evaluator");
        assert_eq!(plugin.title, "计算稿纸");
        assert_eq!(plugin.glyph, "稿");
    }
}
