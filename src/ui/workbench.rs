//! 主工作台界面：顶栏、侧栏、主页、快捷启动、分类页、工作台搜索、插件宿主与弹窗。

use cpui::{Bitmap, Color, CursorIcon, DragOut, Key, KeyCode, Mods, Response, Shortcut, Ui};

use super::items::{self, Item};
use super::{
    Capture, MAIN_TOP, NAV, OPTION_ROW_GAP, State, View, about, apply_option_row_bg, brand_logo,
    file_kind_at, footer_row, hint, hit_context_menu, hit_file_path, hit_row, item_icon,
    place_window, settings, sidebar_toggle, update_dialog, window_controls, window_shell,
};
use crate::platform;
use crate::plugins::{PLUGINS, PluginKind};
use crate::search;
use crate::search::launcher::{self, ActionKind, Hit};
use crate::store;
use crate::theme::{Tokens, font_px};
use crate::updater::{self, state::UpdatePhase};

struct TopbarOutcome {
    submitted: bool,
    toggle_sidebar: bool,
    open_palette: bool,
    toggle_maximize: bool,
    query_changed: bool,
    search_clicked: bool,
}

/// 工作台顶栏：未最大化时空白区可拖动；双击顶栏空白/品牌标区走无边框工作区模拟最大化，
/// 避免 `Container::drag_window` 触发 Win32 原生 `SW_MAXIMIZE` 导致透明分层窗口白屏。
fn workbench_topbar_ui(
    ui: &mut Ui<'_>,
    search_text: &mut String,
    sidebar_open: bool,
    maximized: bool,
    focus_search: Option<Shortcut>,
    tokens: &Tokens,
) -> TopbarOutcome {
    let text = tokens.text;
    let muted = tokens.muted;
    let accent = tokens.accent;
    let (
        (
            child_pressed,
            submitted,
            toggle_sidebar,
            open_palette,
            toggle_maximize,
            query_changed,
            search_clicked,
        ),
        topbar_resp,
    ) = ui
        .row()
        .w_fill()
        .items_center()
        .gap(10)
        .px(14)
        .py(9)
        .children_with_response(|ui| {
            brand_logo(ui, 22.0);
            ui.text("RUTOOLS")
                .text_size(font_px(15.0))
                .font_bold()
                .letter_spacing(tokens.title_tracking())
                .text_color(text);
            let sidebar_resp = sidebar_toggle(ui, tokens, sidebar_open);
            let search = ui
                .text_input(search_text)
                .placeholder("搜索文件、书签、应用与插件 · > @ # ~文件 ?内容 = · 本地搜索 / find")
                .w_fill()
                .response();
            let query_changed = search.changed();
            let search_clicked = search.clicked();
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
            let controls = window_controls(ui, tokens, maximized);
            let child_pressed =
                sidebar_resp.pressed() || search.pressed() || chip.pressed() || controls.pressed;
            (
                child_pressed,
                search.submitted(),
                sidebar_resp.clicked(),
                chip.clicked(),
                controls.toggle_maximize,
                query_changed,
                search_clicked,
            )
        });
    if !maximized && topbar_resp.pressed() && !child_pressed {
        ui.drag_window();
    }
    TopbarOutcome {
        submitted,
        toggle_sidebar,
        open_palette,
        toggle_maximize: toggle_maximize || topbar_resp.double_clicked(),
        query_changed,
        search_clicked,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PluginMenuAction {
    Open,
    ToggleFavorite,
    AddToQuickLaunch,
    RemoveFromQuickLaunch,
}

struct PluginMenuOutcome {
    open: bool,
    action: Option<PluginMenuAction>,
}

/// 工作台内置应用卡片/列表行的右键菜单。
fn plugin_item_context_menu(
    ui: &mut Ui<'_>,
    target: &Response,
    is_favorite: bool,
    in_quick_launch: bool,
) -> PluginMenuOutcome {
    let mut action = None;
    let shown = ui.context_menu(target).children(|ui| {
        if ui.menu_item("打开").clicked() {
            action = Some(PluginMenuAction::Open);
        }
        let fav_label = if is_favorite {
            "取消收藏"
        } else {
            "收藏"
        };
        if ui.menu_item(fav_label).clicked() {
            action = Some(PluginMenuAction::ToggleFavorite);
        }
        if in_quick_launch {
            if ui.menu_item("从快捷启动移除").clicked() {
                action = Some(PluginMenuAction::RemoveFromQuickLaunch);
            }
        } else if ui.menu_item("添加到快捷启动").clicked() {
            action = Some(PluginMenuAction::AddToQuickLaunch);
        }
    });
    PluginMenuOutcome {
        open: shown.is_some(),
        action,
    }
}

impl State {
    /// 录制快捷键覆盖层：只绘制它，不画主界面，避免输入被搜索框等控件吃掉。
    pub(super) fn capture_ui(&mut self, ui: &mut Ui<'_>) {
        let tokens = self.tokens();
        let Some(target) = self.capture else { return };
        ui.clear_focus();
        let alt_space = platform::take_captured_alt_space();
        let captured = ui
            .input()
            .shortcuts
            .first()
            .copied()
            .or_else(|| alt_space.then(|| Shortcut::new(Key::Space).alt()));
        if let Some(shortcut) = captured {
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

    /// 剪贴板图片的缩略图（按 hash 缓存，避免每帧读盘解码 `.dib`）。
    pub(super) fn clip_thumb(&mut self, hash: u64) -> Option<Bitmap> {
        if let Some(cached) = self.clip_thumbs.get(&hash) {
            return cached.clone();
        }
        let thumb = self
            .launcher
            .clips
            .entries()
            .iter()
            .position(|entry| entry.hash == hash)
            .and_then(|index| self.launcher.clips.thumbnail(index, 28))
            .and_then(|(width, height, rgba)| Bitmap::from_rgba(width, height, rgba));
        self.clip_thumbs.insert(hash, thumb.clone());
        thumb
    }

    pub(super) fn open_item(&mut self, ui: &mut Ui<'_>, item: &Item) {
        self.set_view(View::Plugin(item.plugin));
        self.search.clear();
        self.store.record(item.id, store::now_secs());
        self.last_launch = Some(format!("已打开 {}", item.title));
        ui.request_repaint();
    }

    pub(super) fn main_ui(&mut self, ui: &mut Ui<'_>) {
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
        // 拖到窗口上的文件：快捷启动页直接收录，其余页面给出打开/定位/复制路径。
        let dropped = ui.dropped_files().to_vec();
        if !dropped.is_empty() {
            if self.view == View::QuickLaunch && self.search.trim().is_empty() {
                self.add_quick_launch_paths(&dropped, ui);
            } else {
                self.dropped = dropped;
                self.search.clear();
            }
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
            self.set_view(View::Settings);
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
        let composing = !ui.input().preedit.is_empty();
        if !composing
            && !self.context_menu_open
            && !self.quit_ask
            && !self.clear_ask
            && self.update_dialog.is_none()
            && !page_blocks_escape
            && ui.take_key(Key::Escape)
        {
            if self.inline_preview.is_open() {
                self.inline_preview.close();
            } else if !self.dropped.is_empty() {
                self.dropped.clear();
            } else if self.action_panel {
                self.action_panel = false;
            } else if !self.search.is_empty() {
                self.search.clear();
                self.reset_search_preview();
            } else if self.view != View::Home {
                self.set_view(View::Home);
            } else {
                self.hide_main = true;
            }
            ui.request_repaint();
        }
        let preview_space =
            if !self.search.trim().is_empty() || matches!(self.view, View::FileSearch) {
                self.take_preview_space(ui)
            } else {
                false
            };
        let tokens = self.tokens();
        let muted = tokens.muted;
        let accent = tokens.accent;

        let maximized = self.main_maximized;
        let mut toggle_max = false;
        self.sidebar
            .on_search_change(!self.search.trim().is_empty(), self.view);
        window_shell(ui, &tokens, maximized).children(|ui| {
            // ── 顶栏：贴合窗口边缘，未最大化时空白区可拖动，双击走安全模拟最大化 ──
            let mut search_view = self.search.clone();
            let topbar = workbench_topbar_ui(
                ui,
                &mut search_view,
                self.sidebar.open,
                maximized,
                focus_search,
                &tokens,
            );
            if !preview_space {
                self.search = search_view;
            }
            let prev_sidebar_open = self.sidebar.open;
            self.sidebar
                .on_search_change(!self.search.trim().is_empty(), self.view);
            if self.sidebar.open != prev_sidebar_open {
                ui.request_repaint();
            }
            if topbar.toggle_sidebar {
                self.toggle_sidebar();
                ui.request_repaint();
            }
            if topbar.open_palette {
                self.open_palette(ui);
            }
            if topbar.toggle_maximize {
                toggle_max = true;
            }
            let topbar_query_changed = topbar.query_changed && !preview_space;
            let topbar_search_clicked = topbar.search_clicked && !preview_space;
            if topbar_query_changed || topbar_search_clicked {
                self.reset_search_preview();
            }
            let submitted = topbar.submitted && !preview_space;
            ui.separator();

            // ── 主体：侧栏 + 正文，细分隔线衔接 ──
            ui.row()
                .w_fill()
                .h_fill()
                .gap(0)
                .items_start()
                .children(|ui| {
                    if self.sidebar.open {
                        self.sidebar(ui, &tokens);
                        ui.vertical_separator();
                    }
                    ui.column()
                        .w_fill()
                        .h_fill()
                        .p(14)
                        .gap(8)
                        .children(|ui| {
                            if !self.search.trim().is_empty() {
                                self.search_ui(ui, submitted, &tokens, preview_space);
                            } else {
                                if !matches!(self.view, View::FileSearch) {
                                    self.context_menu_open = false;
                                }
                                match self.view {
                                    View::Home => self.home_ui(ui, &tokens),
                                    View::QuickLaunch => self.quick_launch_ui(ui, &tokens),
                                    View::Category(cat) => self.category_ui(ui, cat, &tokens),
                                    View::Plugin(i) => self.plugin_ui(ui, i, &tokens),
                                    View::FileSearch => {
                                        self.file_search_view(ui, &tokens, preview_space)
                                    }
                                    View::Settings => settings::ui(self, ui, &tokens),
                                    View::About => about::ui(self, ui, &tokens),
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
                .gap(10)
                .px(14)
                .py(7)
                .children(|ui| {
                    let update_status = self.updater.status();
                    let ready_update = self.ready_update_version();
                    if let Some(ver) = ready_update {
                        let (_, chip) = ui
                            .row()
                            .items_center()
                            .gap(4)
                            .px(8)
                            .py(2)
                            .rounded(10.0)
                            .bg(tokens.primary.alpha(0.14))
                            .hover(|s| s.bg(tokens.primary.alpha(0.22)))
                            .children_with_response(|ui| {
                                ui.text(format!("↑ 更新 v{ver}"))
                                    .text_size(font_px(10.0))
                                    .font_weight(tokens.title_weight())
                                    .text_color(tokens.primary);
                            });
                        if chip.hovered() {
                            ui.set_cursor(CursorIcon::Pointer);
                        }
                        if chip.clicked() {
                            self.update_dialog = Some(update_dialog::DialogMode::Available);
                            ui.request_repaint();
                        }
                    } else if update_status.state == UpdatePhase::Downloading {
                        let progress = match update_status.total {
                            Some(total) if total > 0 => {
                                format!(
                                    "正在下载更新 {:.0}%",
                                    (update_status.received as f32 / total as f32)
                                        .clamp(0.0, 1.0)
                                        * 100.0
                                )
                            }
                            _ => format!(
                                "正在下载更新 {}",
                                updater::format_bytes(update_status.received)
                            ),
                        };
                        ui.text(progress)
                            .text_size(font_px(10.0))
                            .text_color(accent);
                    }
                    let status = match &self.last_launch {
                        Some(message) => message.clone(),
                        None => {
                            let total = items::all().len();
                            let note = self
                                .launcher
                                .files
                                .note()
                                .map(|note| format!(" · {note}"))
                                .unwrap_or_default();
                            format!(
                                "rutools · {} 个应用 · {total} 个插件 · 搜索 {:.1} ms · 内存 {:.0} MB{note}",
                                self.launcher.apps.apps.len(),
                                self.query_ms,
                                platform::working_set_mb()
                            )
                        }
                    };
                    ui.text(status)
                        .text_size(font_px(10.0))
                        .text_color(if self.last_launch.is_some() {
                            accent
                        } else {
                            muted
                        })
                        .w_fill()
                        .truncate();
                    ui.row().items_center().gap(10).children(|ui| {
                        hint(ui, "打开", "Enter / 双击", &tokens);
                        let file_mode = !self.search.trim().is_empty()
                            && search::parse(&self.search).mode == search::Mode::Files;
                        if file_mode {
                            hint(ui, "类型", "Tab", &tokens);
                            hint(ui, "动作", "Ctrl →", &tokens);
                        } else {
                            hint(ui, "动作", "Tab", &tokens);
                        }
                        if self.result_focus || self.inline_preview.is_open() {
                            hint(ui, "预览", "Space", &tokens);
                        } else if file_mode {
                            hint(ui, "预览", "Ctrl Shift Y", &tokens);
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
    pub(super) fn dropped_ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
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
                                    if ui.button("快捷启动").ghost().small().clicked() {
                                        action = Some((path.clone(), 3));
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
            && platform::open_path(first.as_os_str())
        {
            self.dropped.clear();
        }
        if let Some((path, kind)) = action {
            if kind == 3 {
                self.add_quick_launch_paths(std::slice::from_ref(&path), ui);
                self.dropped.clear();
            } else {
                let ok = match kind {
                    0 => platform::open_path(path.as_os_str()),
                    1 => platform::reveal_path(path.as_os_str()),
                    _ => platform::set_clipboard_text(&path.to_string_lossy()),
                };
                if ok {
                    self.dropped.clear();
                    ui.toast("已处理");
                } else {
                    ui.toast("操作失败");
                }
            }
            ui.request_repaint();
        }
    }

    pub(super) fn sidebar(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        let text = t.text;
        let muted = t.muted;
        let primary = t.primary;

        ui.column().w(178).h_fill().p(8).gap(2).children(|ui| {
            for (i, (glyph, label, cat)) in NAV.iter().enumerate() {
                let active = match (self.view, cat) {
                    (View::Home, None) => i == 0,
                    (View::QuickLaunch, None) => i == 1,
                    (View::Category(c), Some(n)) => c == *n && i >= 2,
                    _ => false,
                };
                let base = ui
                    .row()
                    .w_fill()
                    .items_center()
                    .gap(6)
                    .px(10)
                    .py(6)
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
                    // 图标列固定窄宽并居中，避免不同宽度单字符图标把标题推歪。
                    ui.row().w(16).justify_center().children(|ui| {
                        ui.text(*glyph)
                            .text_size(font_px(13.0))
                            .text_color(if active { primary } else { muted });
                    });
                    ui.text(*label)
                        .text_size(font_px(14.0))
                        .text_color(if active { text } else { muted });
                });
                if resp.clicked() {
                    let next = match (i, cat) {
                        (0, _) => View::Home,
                        (1, _) => View::QuickLaunch,
                        (_, Some(c)) => View::Category(c),
                        _ => View::Home,
                    };
                    self.set_view(next);
                    self.search.clear();
                    self.tab = 0;
                    ui.request_repaint();
                }
            }
            ui.spacer();
            ui.separator();
            let settings_hint = if self.ready_update_version().is_some() {
                "●"
            } else {
                "Ctrl ,"
            };
            if footer_row(
                ui,
                t,
                "⚙",
                "设置",
                settings_hint,
                matches!(self.view, View::Settings),
            ) {
                self.set_view(View::Settings);
                self.search.clear();
                ui.request_repaint();
            }
            if footer_row(ui, t, "ⓘ", "关于", "", matches!(self.view, View::About)) {
                self.set_view(View::About);
                self.search.clear();
                ui.request_repaint();
            }
        });
    }

    pub(super) fn home_ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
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
                            .filter(|id| items::resolve(id).is_some())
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
                .filter(|i| self.store.is_favorite(i.id))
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

        // 最近使用：工作台仅展示 `src/plugins/` 内的插件。
        let now = store::now_secs();
        let recent: Vec<Item> = self
            .store
            .recent_ids(now, 8)
            .into_iter()
            .filter_map(|id| items::resolve(&id))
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
                    self.item_row(ui, &item, "打开", t);
                }
            });
        });
    }

    /// 统一挂载并处理工作台内置应用卡片/列表行的右键菜单。
    fn handle_plugin_context_menu(&mut self, ui: &mut Ui<'_>, resp: &Response, item: &items::Item) {
        let is_favorite = self.store.is_favorite(item.id);
        let quick_path = store::quick_plugin_path(item.id);
        let in_quick = self.store.has_quick_launch(&quick_path);
        let menu = plugin_item_context_menu(ui, resp, is_favorite, in_quick);
        self.context_menu_open |= menu.open;
        if let Some(action) = menu.action {
            match action {
                PluginMenuAction::Open => {
                    let item = *item;
                    self.open_item(ui, &item);
                }
                PluginMenuAction::ToggleFavorite => {
                    self.store.toggle_favorite(item.id);
                    let notice = if self.store.is_favorite(item.id) {
                        format!("已收藏 {}", item.title)
                    } else {
                        format!("已取消收藏 {}", item.title)
                    };
                    self.invalidate_search_cache();
                    self.last_launch = Some(notice.clone());
                    ui.toast(notice);
                    ui.request_repaint();
                }
                PluginMenuAction::AddToQuickLaunch => {
                    self.add_quick_launch_plugin(item.plugin, ui);
                }
                PluginMenuAction::RemoveFromQuickLaunch => {
                    if self.store.remove_quick_launch(&quick_path) {
                        let notice = format!("已从快捷启动移除「{}」", item.title);
                        self.last_launch = Some(notice.clone());
                        ui.toast(notice);
                        ui.request_repaint();
                    }
                }
            }
        }
    }

    /// 通用条目行：图标 + 标题/描述 + 分类 + 右侧动作文字。
    pub(super) fn item_row(
        &mut self,
        ui: &mut Ui<'_>,
        item: &items::Item,
        action: &str,
        t: &Tokens,
    ) {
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
        self.handle_plugin_context_menu(ui, &resp, item);
    }

    pub(super) fn plugin_card(&mut self, ui: &mut Ui<'_>, i: usize, t: &Tokens) {
        let item = items::plugin_item(i);
        let favorite = self.store.is_favorite(item.id);

        let (star, card) = t
            .card(ui.row().w_fill().items_center().gap(10).p(10), t.radius)
            .hover(|s| s.border(1, t.primary.alpha(0.45)))
            .children_with_response(|ui| -> Response {
                ui.row()
                    .size(36, 36)
                    .rounded(t.radius_sm)
                    .bg(t.icon_plugin_bg)
                    .justify_center()
                    .items_center()
                    .children(|ui| {
                        ui.text(item.glyph)
                            .text_size(font_px(15.0))
                            .font_weight(t.title_weight())
                            .letter_spacing(t.title_tracking())
                            .text_color(t.icon_plugin_fg);
                    });
                ui.column().w_fill().gap(2).children(|ui| {
                    ui.text(item.title)
                        .text_size(font_px(13.0))
                        .font_weight(t.title_weight())
                        .letter_spacing(t.title_tracking())
                        .text_color(t.text);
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
                        ui.text(if favorite { "★" } else { "☆" })
                            .text_size(font_px(14.0))
                            .text_color(if favorite { t.primary } else { t.muted });
                    });
                star
            });
        if card.hovered() || star.hovered() {
            ui.set_cursor(CursorIcon::Pointer);
        }
        if star.clicked() {
            self.store.toggle_favorite(item.id);
            ui.request_repaint();
        } else if card.clicked() {
            self.open_item(ui, &item);
        }
        self.handle_plugin_context_menu(ui, &card, &item);
    }

    pub(super) fn category_ui(&mut self, ui: &mut Ui<'_>, cat: &'static str, t: &Tokens) {
        let list = items::in_category(cat);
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

    pub(super) fn search_ui(
        &mut self,
        ui: &mut Ui<'_>,
        submitted: bool,
        t: &Tokens,
        preview_space: bool,
    ) {
        let raw = self.search.clone();
        let parsed = search::parse(&raw);
        let composing = !ui.input().preedit.is_empty();
        let page_limit = self.prepare_file_limit(0, &raw, launcher::FILE_PAGE_INITIAL);
        let (hits, rows, file_pending) = self.cached_search(
            0,
            &raw,
            launcher::SearchOptions::WORKBENCH
                .with_files(file_kind_at(self.file_kind), self.file_sort)
                .with_file_limit(page_limit),
        );
        let n = hits.len();
        if n == 0 {
            self.selected = 0;
        } else if self.selected >= n {
            self.selected = n - 1;
        }
        let has_more = self.file_meta[0].has_more;
        let blocking_pending = file_pending && !self.file_loading_more[0];
        if parsed.mode == search::Mode::Files {
            if !self.file_selection.is_empty() {
                let valid: std::collections::HashSet<&std::path::Path> = hits
                    .iter()
                    .filter_map(|h| hit_file_path(h).map(|p| p.as_path()))
                    .collect();
                self.file_selection
                    .retain(|path| valid.contains(path.as_path()));
            }
            if self.file_selection.is_empty() || self.file_anchor >= n {
                self.file_anchor = self.selected;
            }
        } else {
            self.file_selection.clear();
        }
        let mut activate: Option<(Hit, ActionKind)> = None;
        let mut action_click: Option<ActionKind> = None;
        let mut close_actions = false;
        let menu_open_before = self.context_menu_open;
        let mut menu_open_now = false;
        let mut copy_multi = false;

        if composing || menu_open_before {
            // IME 组合期间或右键菜单展开期间不抢占方向键 / Tab / Enter / Escape。
        } else if self.action_panel {
            let actions = hits
                .get(self.selected)
                .map(|hit| self.actions_for_hit(hit))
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
                && !(parsed.mode == search::Mode::Files && blocking_pending)
                && let Some(hit) = hits.get(self.selected).cloned()
                && let Some(action) = actions.get(self.action_index)
            {
                activate = Some((hit, action.kind));
                close_actions = true;
            }
        } else {
            let extend = parsed.mode == search::Mode::Files && ui.input().shift;
            if ui.take_key(Key::Down) && n > 0 {
                self.result_focus = true;
                let before = self.selected;
                self.selected = if extend || has_more {
                    (before + 1).min(n - 1)
                } else {
                    (before + 1) % n
                };
                if self.selected != before {
                    self.scroll_selected_into_view[0] = true;
                }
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
                self.result_focus = true;
                let before = self.selected;
                self.selected = if extend {
                    before.saturating_sub(1)
                } else {
                    (before + n - 1) % n
                };
                if self.selected != before {
                    self.scroll_selected_into_view[0] = true;
                }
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
            if enter && n > 0 && !(parsed.mode == search::Mode::Files && blocking_pending) {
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
            && !menu_open_before
            && parsed.mode == search::Mode::Files
            && n > 0
            && let Some(shortcut) = Shortcut::parse("ctrl-shift-y")
            && ui.shortcut_pressed(shortcut)
            && let Some(hit) = hits.get(self.selected)
        {
            self.toggle_inline_preview(hit, ui.waker().clone());
            ui.request_repaint();
        }
        let copy_files_shortcut = Shortcut::parse("ctrl-shift-c")
            .is_some_and(|s| ui.shortcut_pressed(s))
            || (self.file_selection.len() > 1
                && Shortcut::parse("ctrl-c").is_some_and(|s| ui.input().shortcuts.contains(&s)));
        if !menu_open_before
            && parsed.mode == search::Mode::Files
            && !self.file_selection.is_empty()
            && copy_files_shortcut
        {
            self.copy_file_selection(ui);
        }
        if preview_space && self.result_focus && !self.action_panel && !self.context_menu_open {
            if let Some(hit) = hits.get(self.selected) {
                self.inline_preview.toggle_hit(hit, ui.waker().clone());
            } else {
                ui.toast("没有可预览的结果");
            }
        }
        self.sync_inline_preview(&hits, self.selected, ui.waker().clone());
        let content_pending =
            parsed.mode == search::Mode::Content && self.launcher.content_pending(&parsed.text);
        if content_pending {
            ui.request_repaint_after(std::time::Duration::from_millis(120));
        }

        ui.row()
            .w_fill()
            .items_center()
            .justify_between()
            .gap(10)
            .children(|ui| {
                let heading = match parsed.mode {
                    search::Mode::All => "文件、书签、应用、剪贴板与插件",
                    search::Mode::Commands => "内置插件",
                    mode => mode.hint(),
                };
                ui.text(heading)
                    .text_size(font_px(12.0))
                    .font_weight(t.title_weight())
                    .letter_spacing(t.title_tracking())
                    .text_color(t.text)
                    .truncate();
                let note = self
                    .launcher
                    .files
                    .note()
                    .map(|note| format!(" · {note}"))
                    .unwrap_or_default();
                let pending = if content_pending {
                    " · 内容搜索中…"
                } else if file_pending && !self.file_loading_more[0] {
                    " · 文件搜索中…"
                } else {
                    ""
                };
                let count =
                    super::result_count_label(n, self.file_meta[0], self.file_loading_more[0]);
                ui.text(format!("{count} · {:.1} ms{note}{pending}", self.query_ms))
                    .text_size(font_px(10.0))
                    .text_color(t.muted)
                    .w_fill()
                    .text_align(cpui::Align::End)
                    .truncate();
            });

        if parsed.mode == search::Mode::Files {
            self.context_bar_ui(ui, t);
            self.file_sort_bar_ui(ui, t, true);
            self.invalid_file_syntax_bar(ui, &parsed.text, t);
        }

        let is_files_mode = parsed.mode == search::Mode::Files;
        let render_empty = |state: &Self, ui: &mut Ui<'_>| {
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
                let empty_title = if is_files_mode && file_pending {
                    "正在搜索文件…"
                } else {
                    "没有找到匹配的结果"
                };
                ui.text(empty_title)
                    .text_size(font_px(12.0))
                    .text_color(t.text);
                let empty_hint = if parsed.mode == search::Mode::Content {
                    if !state.store.content_search {
                        "内容搜索未开启：设置 → 隐私与权限 → 文件内容搜索".to_string()
                    } else if content_pending {
                        "正在查询 Windows Search 系统索引…".to_string()
                    } else if let Some(err) = state.launcher.content_error(&parsed.text) {
                        err
                    } else {
                        "Windows Search 索引中没有匹配的文件内容".to_string()
                    }
                } else if is_files_mode && file_pending {
                    "正在检索本地文件索引…".to_string()
                } else if is_files_mode && state.file_kind != 0 {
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
        };

        let render_results = |state: &mut Self,
                              ui: &mut Ui<'_>,
                              activate: &mut Option<(Hit, ActionKind)>,
                              action_click: &mut Option<ActionKind>,
                              menu_open_now: &mut bool,
                              copy_multi: &mut bool| {
            let selected_near_end = n > 0 && has_more && state.selected + 6 >= n;
            ui.row().w_fill().h_fill().gap(8).children(|ui| {
                let list_resp =
                    ui.list(rows.len())
                        .estimated_row_height(48.0)
                        .fill()
                        .show(|ui, row_idx| match &rows[row_idx] {
                            super::ResultRow::Header(title) => {
                                ui.text(title.as_str())
                                    .text_size(font_px(9.0))
                                    .text_color(t.muted)
                                    .my(4.0);
                            }
                            super::ResultRow::Hit(index) => {
                                let index = *index;
                                let hit = &hits[index];
                                let active = index == state.selected;
                                let clip = match &hit.target {
                                    launcher::Target::Clip(hash) => state.clip_thumb(*hash),
                                    _ => None,
                                };
                                let thumb = hit.icon.as_ref().or(clip.as_ref());
                                let selected_multi = hit_file_path(hit)
                                    .is_some_and(|path| state.file_selection.contains(path));
                                ui.column().w_fill().pb(OPTION_ROW_GAP).children(|ui| {
                                    let resp = hit_row(ui, hit, active, selected_multi, t, thumb);
                                    if let Some(path) = hit_file_path(hit) {
                                        let paths: Vec<std::path::PathBuf> =
                                            if selected_multi && !state.file_selection.is_empty() {
                                                state.file_selection.iter().cloned().collect()
                                            } else {
                                                vec![path.clone()]
                                            };
                                        let _ = ui.drag_out(&resp, || DragOut::files(paths));
                                    }
                                    if resp.secondary_clicked() {
                                        state.selected = index;
                                        state.result_focus = true;
                                        state.action_panel = false;
                                        if is_files_mode && !selected_multi {
                                            state.file_selection.clear();
                                            state.file_anchor = index;
                                        }
                                    }
                                    let multi_count = if is_files_mode
                                        && selected_multi
                                        && state.file_selection.len() > 1
                                    {
                                        state.file_selection.len()
                                    } else {
                                        0
                                    };
                                    let actions = state.actions_for_hit(hit);
                                    let menu = hit_context_menu(ui, &resp, &actions, multi_count);
                                    *menu_open_now |= menu.open;
                                    if menu.copy_multi_files {
                                        *copy_multi = true;
                                    }
                                    if let Some(kind) = menu.action {
                                        *activate = Some((hit.clone(), kind));
                                    }
                                    if resp.double_clicked() {
                                        state.selected = index;
                                        state.file_selection.clear();
                                        state.file_anchor = index;
                                        state.result_focus = true;
                                        *activate = Some((hit.clone(), ActionKind::Open));
                                    } else if resp.clicked() {
                                        if is_files_mode && ui.input().shift {
                                            let anchor = if state.file_selection.is_empty() {
                                                state.selected
                                            } else {
                                                state.file_anchor
                                            };
                                            state.select_file_range(&hits, anchor, index);
                                            state.selected = index;
                                        } else {
                                            state.file_selection.clear();
                                            state.file_anchor = index;
                                            state.selected = index;
                                        }
                                        state.result_focus = true;
                                    }
                                });
                            }
                            super::ResultRow::Footer(text) => {
                                ui.row().w_fill().justify_center().py(8).children(|ui| {
                                    ui.text(text.as_str())
                                        .text_size(font_px(9.0))
                                        .text_color(t.muted);
                                });
                            }
                        });
                if std::mem::take(&mut state.reset_list_scroll[0]) {
                    ui.set_scroll_offset(&list_resp, 0.0);
                } else if std::mem::take(&mut state.scroll_selected_into_view[0]) {
                    ui.scroll_to_row(&list_resp, super::row_index_of_hit(&rows, state.selected));
                }
                state.maybe_load_more_files(0, ui, &list_resp, selected_near_end);
                if state.action_panel {
                    let actions = hits
                        .get(state.selected)
                        .map(|hit| state.actions_for_hit(hit))
                        .unwrap_or_default();
                    t.panel(
                        ui.column().w(168).h_fill().p(6).gap(OPTION_ROW_GAP),
                        t.radius_md,
                    )
                    .children(|ui| {
                        ui.text("动作 · Tab 收起")
                            .text_size(font_px(9.0))
                            .text_color(t.muted)
                            .my(3.0)
                            .truncate();
                        for (index, action) in actions.iter().enumerate() {
                            let active = index == state.action_index;
                            let (_, resp) = apply_option_row_bg(
                                ui.row().w_fill().px(8).py(5).rounded(t.radius_md),
                                active,
                                false,
                                t,
                            )
                            .children_with_response(|ui| {
                                ui.text(action.label)
                                    .text_size(font_px(10.0))
                                    .text_color(if active { t.text } else { t.muted })
                                    .truncate();
                            });
                            if resp.clicked() {
                                state.action_index = index;
                                *action_click = Some(action.kind);
                            }
                        }
                    });
                }
            });
        };

        if is_files_mode {
            ui.row().w_fill().h_fill().gap(10).children(|ui| {
                self.file_kind_sidebar_ui(ui, t, false);
                if n == 0 {
                    render_empty(self, ui);
                } else {
                    render_results(
                        self,
                        ui,
                        &mut activate,
                        &mut action_click,
                        &mut menu_open_now,
                        &mut copy_multi,
                    );
                }
            });
        } else if n == 0 {
            render_empty(self, ui);
        } else {
            render_results(
                self,
                ui,
                &mut activate,
                &mut action_click,
                &mut menu_open_now,
                &mut copy_multi,
            );
        }

        self.context_menu_open = menu_open_now;
        if copy_multi {
            self.copy_file_selection(ui);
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

    pub(super) fn plugin_ui(&mut self, ui: &mut Ui<'_>, index: usize, t: &Tokens) {
        let plugin = &PLUGINS[index];
        ui.row().w_fill().items_center().gap(10).children(|ui| {
            if ui.button("← 返回").ghost().small().clicked() {
                self.set_view(View::Home);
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
    pub(super) fn dialogs(&mut self, ui: &mut Ui<'_>) {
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
                .description("收藏与最近使用会被清空；主题和开关设置保留。")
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
                if platform::recycle_path(path.as_os_str()) {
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
        if let Some(mode) = self.update_dialog.clone() {
            let tokens = self.tokens();
            let status = self.updater.status();
            if let Some(action) = update_dialog::render(ui, &mode, &status, &tokens) {
                match action {
                    update_dialog::DialogAction::Close => {
                        self.update_dialog = None;
                    }
                    update_dialog::DialogAction::Install => {
                        self.request_install_update(ui);
                    }
                    update_dialog::DialogAction::DismissVersion => {
                        if let Some(ver) = status.version.as_deref() {
                            self.store.set_update_dismissed(ver);
                            self.updater.apply_settings(self.store.update.clone());
                            ui.toast(format!("不再提醒 v{ver}")).key("settings-toast");
                        }
                        self.update_dialog = None;
                    }
                    update_dialog::DialogAction::OpenReleasePage => {
                        if let Some(ver) = status.version.as_deref()
                            && let Err(e) = updater::open_release_page(ver)
                        {
                            ui.toast(format!("打开网页失败：{e}")).key("settings-toast");
                        }
                    }
                    update_dialog::DialogAction::OpenAllReleases => {
                        if let Err(e) = updater::open_releases_page() {
                            ui.toast(format!("打开网页失败：{e}")).key("settings-toast");
                        }
                    }
                }
                ui.request_repaint();
            }
        }
    }
}

/// 首页四张固定卡片：保留最早的内置入口，新增工具从分类页进入。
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

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use cpui::{App, Context, FrameOutput, Offscreen, Ui};

    use super::super::MAIN_SIZE;
    use super::workbench_topbar_ui;
    use crate::theme::{DEFAULT_THEME, at};

    struct TopbarHarness {
        search: String,
        sidebar_open: bool,
        maximized: bool,
        toggle_maximize_hits: usize,
    }

    impl App for TopbarHarness {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            let tokens = at(DEFAULT_THEME).tokens;
            let outcome = workbench_topbar_ui(
                ui,
                &mut self.search,
                self.sidebar_open,
                self.maximized,
                None,
                &tokens,
            );
            if outcome.toggle_maximize {
                self.toggle_maximize_hits += 1;
                self.maximized = !self.maximized;
            }
        }
    }

    fn step(
        ctx: &mut Context,
        target: &mut Offscreen,
        app: &mut TopbarHarness,
        now: Instant,
    ) -> FrameOutput {
        ctx.input.time = Some(now);
        ctx.frame(target, app)
    }

    fn click_at(
        ctx: &mut Context,
        target: &mut Offscreen,
        app: &mut TopbarHarness,
        pos: (f32, f32),
        now: Instant,
    ) -> FrameOutput {
        ctx.input.pointer = Some(pos);
        ctx.input.pressed = true;
        ctx.input.down = true;
        let _ = step(ctx, target, app, now);
        ctx.input.released = true;
        ctx.input.down = false;
        step(ctx, target, app, now + Duration::from_millis(16))
    }

    #[test]
    fn double_clicking_logo_area_uses_simulated_maximize_and_allows_drag() {
        let tokens = at(DEFAULT_THEME).tokens;
        let mut target = Offscreen::new(MAIN_SIZE.0, MAIN_SIZE.1, 1.0).unwrap();
        let mut ctx = Context::new(tokens.cpui());
        let mut app = TopbarHarness {
            search: String::new(),
            sidebar_open: true,
            maximized: false,
            toggle_maximize_hits: 0,
        };
        let t0 = Instant::now();
        let _ = step(&mut ctx, &mut target, &mut app, t0);

        // 双击左侧品牌图标/标题区，应走 toggle_maximize，绝不触发 CPUI 原生 title_bar_double_click。
        let t1 = t0 + Duration::from_millis(50);
        let out1 = click_at(&mut ctx, &mut target, &mut app, (22.0, 24.0), t1);
        assert_eq!(app.toggle_maximize_hits, 0);
        assert!(!out1.title_bar_double_click);

        let t2 = t1 + Duration::from_millis(80);
        let out2 = click_at(&mut ctx, &mut target, &mut app, (22.0, 24.0), t2);
        assert_eq!(app.toggle_maximize_hits, 1);
        assert!(app.maximized);
        assert!(!out2.title_bar_double_click);
        assert_eq!(out2.window_maximized, None);

        // 最大化后再次双击品牌区应安全还原，且不可拖动。
        let t3 = t2 + Duration::from_millis(600);
        let _ = click_at(&mut ctx, &mut target, &mut app, (22.0, 24.0), t3);
        let t4 = t3 + Duration::from_millis(80);
        let out4 = click_at(&mut ctx, &mut target, &mut app, (22.0, 24.0), t4);
        assert_eq!(app.toggle_maximize_hits, 2);
        assert!(!app.maximized);
        assert!(!out4.title_bar_double_click);

        // 未最大化时在品牌区按下并拖动应触发窗口拖动。
        let t5 = t4 + Duration::from_millis(600);
        ctx.input.pointer = Some((22.0, 24.0));
        ctx.input.pressed = true;
        ctx.input.down = true;
        let _ = step(&mut ctx, &mut target, &mut app, t5);
        ctx.input.pointer = Some((36.0, 24.0));
        let drag_out = step(
            &mut ctx,
            &mut target,
            &mut app,
            t5 + Duration::from_millis(16),
        );
        assert!(drag_out.drag_window);
        ctx.input.released = true;
        ctx.input.down = false;
        let _ = step(
            &mut ctx,
            &mut target,
            &mut app,
            t5 + Duration::from_millis(32),
        );

        // 在顶栏搜索框内按住拖动划选文本，不应触发窗口拖动。
        let t6 = t5 + Duration::from_millis(100);
        ctx.input.pointer = Some((350.0, 24.0));
        ctx.input.pressed = true;
        ctx.input.down = true;
        let _ = step(&mut ctx, &mut target, &mut app, t6);
        ctx.input.pointer = Some((410.0, 24.0));
        let input_drag = step(
            &mut ctx,
            &mut target,
            &mut app,
            t6 + Duration::from_millis(16),
        );
        assert!(!input_drag.drag_window);
    }

    #[test]
    fn plugin_item_context_menu_supports_add_and_remove_quick_launch() {
        use super::{PluginMenuAction, plugin_item_context_menu};
        use cpui::Key;

        struct MenuHarness {
            is_favorite: bool,
            in_quick_launch: bool,
            menu_open: bool,
            action: Option<PluginMenuAction>,
        }

        impl App for MenuHarness {
            fn ui(&mut self, ui: &mut Ui<'_>) {
                let tokens = at(DEFAULT_THEME).tokens;
                ui.column().fill().p(12).children(|ui| {
                    let (_, card) = tokens
                        .card(ui.row().w(240).h(56).items_center().px(12), tokens.radius)
                        .children_with_response(|ui| {
                            ui.text("Hosts 管理").text_color(tokens.text);
                        });
                    let menu =
                        plugin_item_context_menu(ui, &card, self.is_favorite, self.in_quick_launch);
                    self.menu_open = menu.open;
                    if menu.action.is_some() {
                        self.action = menu.action;
                    }
                });
            }
        }

        let tokens = at(DEFAULT_THEME).tokens;
        let mut target = Offscreen::new(360.0, 240.0, 1.0).unwrap();
        let mut ctx = Context::new(tokens.cpui());
        let mut app = MenuHarness {
            is_favorite: false,
            in_quick_launch: false,
            menu_open: false,
            action: None,
        };
        let mut now = Instant::now();
        ctx.input.time = Some(now);
        let _ = ctx.frame(&mut target, &mut app);
        assert!(!app.menu_open);

        // 右键卡片弹出菜单，Down×3 到「添加到快捷启动」，Enter 触发。
        now += Duration::from_millis(40);
        ctx.input.time = Some(now);
        ctx.input.pointer = Some((100.0, 36.0));
        ctx.input.secondary = true;
        let _ = ctx.frame(&mut target, &mut app);
        assert!(app.menu_open, "右键内置应用卡片后应展开菜单");

        for _ in 0..3 {
            now += Duration::from_millis(24);
            ctx.input.time = Some(now);
            ctx.input.keys.push(Key::Down);
            let _ = ctx.frame(&mut target, &mut app);
        }
        now += Duration::from_millis(24);
        ctx.input.time = Some(now);
        ctx.input.keys.push(Key::Enter);
        let _ = ctx.frame(&mut target, &mut app);
        assert_eq!(app.action, Some(PluginMenuAction::AddToQuickLaunch));
        assert!(!app.menu_open);

        // 已加入快捷启动后再右键：第 3 项变为「从快捷启动移除」。
        app.in_quick_launch = true;
        app.action = None;
        now += Duration::from_millis(40);
        ctx.input.time = Some(now);
        ctx.input.pointer = Some((100.0, 36.0));
        ctx.input.secondary = true;
        let _ = ctx.frame(&mut target, &mut app);
        assert!(app.menu_open);

        for _ in 0..3 {
            now += Duration::from_millis(24);
            ctx.input.time = Some(now);
            ctx.input.keys.push(Key::Down);
            let _ = ctx.frame(&mut target, &mut app);
        }
        now += Duration::from_millis(24);
        ctx.input.time = Some(now);
        ctx.input.keys.push(Key::Enter);
        let _ = ctx.frame(&mut target, &mut app);
        assert_eq!(app.action, Some(PluginMenuAction::RemoveFromQuickLaunch));
        assert!(!app.menu_open);
    }
}
