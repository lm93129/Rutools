//! 悬浮搜索条（Palette）：查询栏、快捷启动区、上下文条、文件筛选控件、结果列表与动作执行。

use std::path::Path;

use cpui::{Align, Bitmap, CursorIcon, DragOut, Key, Shortcut, Side, Ui};

use super::quick_launch::{quick_glyph, quick_subtitle};
use super::{
    FILE_FILTER_LABELS, OPTION_ROW_GAP, PALETTE_COMPACT_H, PALETTE_EXPANDED_H, PALETTE_TOP,
    PALETTE_W, ResultRow, State, View, apply_option_row_bg, brand_logo, calc_paper_plugin_index,
    file_filter_glyph, file_kind_at, hint, hit_context_menu, hit_file_path, hit_row, items,
    option_hover_bg, palette_window, place_window_at, result_count_label, row_index_of_hit,
};
use crate::platform;
use crate::plugins::PLUGINS;
use crate::search::launcher::{ActionKind, Hit};
use crate::search::{self, filequery, finder, launcher};
use crate::store::{self, QuickLaunchEntry};
use crate::theme::{Tokens, font_px};

/// 悬浮条快捷启动区每行图标列数。
pub(super) const PALETTE_QUICK_COLS: usize = 8;
/// 悬浮条快捷启动区最多展示的行数。
pub(super) const PALETTE_QUICK_MAX_ROWS: usize = 2;
/// 悬浮条快捷启动区最多展示的条目数。
pub(super) const PALETTE_QUICK_MAX: usize = PALETTE_QUICK_COLS * PALETTE_QUICK_MAX_ROWS;
const PALETTE_QUICK_TILE_H: f32 = 72.0;
const PALETTE_QUICK_ROW_GAP: f32 = 6.0;
/// 1 行快捷启动时的悬浮条高度（逻辑像素）。
pub(super) const PALETTE_QUICK_1ROW_H: f32 = 184.0;
/// 2 行快捷启动时的悬浮条高度（逻辑像素）。
pub(super) const PALETTE_QUICK_2ROW_H: f32 = 262.0;

/// 计算悬浮条空查询态下快捷启动区应显示的行数（0..=PALETTE_QUICK_MAX_ROWS）。
pub(super) fn palette_quick_rows(count: usize) -> usize {
    if count == 0 {
        0
    } else {
        count
            .min(PALETTE_QUICK_MAX)
            .div_ceil(PALETTE_QUICK_COLS)
            .min(PALETTE_QUICK_MAX_ROWS)
    }
}

/// 根据快捷启动条目数量计算悬浮条空查询态的窗口逻辑高度。
pub(super) fn palette_idle_height(quick_count: usize) -> f32 {
    match palette_quick_rows(quick_count) {
        0 => PALETTE_COMPACT_H,
        1 => PALETTE_QUICK_1ROW_H,
        _ => PALETTE_QUICK_2ROW_H,
    }
}

#[derive(Default)]
struct PaletteQuickOutcome {
    launch: Option<(String, String, bool)>,
    reveal: Option<String>,
    remove: Option<(String, String)>,
    open_manage: bool,
    menu_open: bool,
}

/// 悬浮条下方的快捷启动图标网格（调用方保证 `entries` 非空且不超过 `PALETTE_QUICK_MAX`）。
fn palette_quick_launch_ui(
    ui: &mut Ui<'_>,
    entries: &[QuickLaunchEntry],
    icons: &[Option<Bitmap>],
    total: usize,
    tokens: &Tokens,
) -> PaletteQuickOutcome {
    let mut outcome = PaletteQuickOutcome::default();
    let rows = palette_quick_rows(entries.len());
    ui.column()
        .w_fill()
        .px(8)
        .pt(8)
        .pb(8)
        .gap(PALETTE_QUICK_ROW_GAP)
        .children(|ui| {
            ui.row()
                .w_fill()
                .h(20.0)
                .items_center()
                .justify_between()
                .px(4)
                .children(|ui| {
                    ui.text("快捷启动")
                        .text_size(font_px(9.0))
                        .text_color(tokens.muted);
                    let manage_label = if total > PALETTE_QUICK_MAX {
                        format!("全部 {total} 项 ›")
                    } else {
                        "管理 ›".to_string()
                    };
                    let (_, manage_resp) = ui
                        .row()
                        .px(6)
                        .py(2)
                        .rounded(tokens.radius_sm)
                        .hover(|s| s.bg(option_hover_bg(tokens)))
                        .children_with_response(|ui| {
                            ui.text(manage_label)
                                .text_size(font_px(9.0))
                                .text_color(tokens.link);
                        });
                    if manage_resp.hovered() {
                        ui.set_cursor(CursorIcon::Pointer);
                    }
                    if manage_resp.clicked() {
                        outcome.open_manage = true;
                    }
                });

            for row_idx in 0..rows {
                let start = row_idx * PALETTE_QUICK_COLS;
                ui.row().w_fill().gap(4).children(|ui| {
                    for col_idx in 0..PALETTE_QUICK_COLS {
                        let idx = start + col_idx;
                        let Some(entry) = entries.get(idx) else {
                            // 末行不足列数时用等宽空槽占位，保证图标左对齐。
                            ui.column().w_fill().h(PALETTE_QUICK_TILE_H);
                            continue;
                        };
                        let icon = icons.get(idx).and_then(|b| b.as_ref());
                        let placeholder = quick_glyph(entry);
                        let subtitle = quick_subtitle(&entry.path);
                        let is_plugin = entry.plugin_id().is_some();
                        let is_store_app = store::quick_app_id(&entry.path).is_some();
                        let (_, tile) = ui
                            .column()
                            .w_fill()
                            .h(PALETTE_QUICK_TILE_H)
                            .justify_center()
                            .items_center()
                            .gap(4)
                            .px(4)
                            .py(6)
                            .rounded(tokens.radius_md)
                            .hover(|s| s.bg(option_hover_bg(tokens)))
                            .children_with_response(|ui| {
                                ui.row()
                                    .size(34, 34)
                                    .rounded(tokens.radius_sm)
                                    .bg(tokens.icon_plugin_bg)
                                    .justify_center()
                                    .items_center()
                                    .children(|ui| {
                                        if let Some(bmp) = icon {
                                            ui.image(bmp).size(26, 26);
                                        } else {
                                            ui.text(placeholder.as_str())
                                                .text_size(font_px(13.0))
                                                .font_weight(tokens.title_weight())
                                                .text_color(tokens.icon_plugin_fg);
                                        }
                                    });
                                ui.text(entry.name.as_str())
                                    .text_size(font_px(10.0))
                                    .text_color(tokens.text)
                                    .w_fill()
                                    .text_align(Align::Center)
                                    .truncate();
                            });
                        if tile.hovered() {
                            ui.set_cursor(CursorIcon::Pointer);
                        }
                        ui.tooltip_with(&tile, format!("{} · {subtitle}", entry.name))
                            .side(Side::Bottom)
                            .align(Align::Center);
                        if tile.clicked() {
                            outcome.launch =
                                Some((entry.name.clone(), entry.path.clone(), ui.input().command));
                        }
                        let shown = ui.context_menu(&tile).children(|ui| {
                            if is_plugin {
                                if ui.menu_item("打开").clicked() {
                                    outcome.launch =
                                        Some((entry.name.clone(), entry.path.clone(), false));
                                }
                            } else {
                                if ui.menu_item("启动").clicked() {
                                    outcome.launch =
                                        Some((entry.name.clone(), entry.path.clone(), false));
                                }
                                if !is_store_app {
                                    if ui.menu_item("以管理员身份运行").clicked() {
                                        outcome.launch =
                                            Some((entry.name.clone(), entry.path.clone(), true));
                                    }
                                    if ui.menu_item("打开所在位置").clicked() {
                                        outcome.reveal = Some(entry.path.clone());
                                    }
                                }
                            }
                            if ui.menu_item("移除").danger().clicked() {
                                outcome.remove = Some((entry.name.clone(), entry.path.clone()));
                            }
                        });
                        outcome.menu_open |= shown.is_some();
                    }
                });
            }
        });
    outcome
}

struct PaletteHeaderOutcome {
    enter_workbench: bool,
    capture_text: bool,
    query_changed: bool,
    search_clicked: bool,
}

/// 悬浮条顶部搜索栏：点击左侧品牌标进入工作台，拖拽空白区移动窗口（不响应双击放大）。
fn palette_header_ui(
    ui: &mut Ui<'_>,
    query: &mut String,
    reset: bool,
    tokens: &Tokens,
) -> PaletteHeaderOutcome {
    let ((child_pressed, open_workbench, capture_text, query_changed, search_clicked), bar_resp) =
        ui.row()
            .w_fill()
            .items_center()
            .gap(8)
            .px(8)
            .py(8)
            .children_with_response(|ui| {
                let (_, logo_btn) = ui
                    .row()
                    .size(28, 28)
                    .rounded(tokens.radius_sm)
                    .items_center()
                    .justify_center()
                    .hover(|s| s.bg(tokens.hover))
                    .children_with_response(|ui| {
                        brand_logo(ui, 22.0);
                    });
                if logo_btn.hovered() {
                    ui.set_cursor(CursorIcon::Pointer);
                }
                ui.tooltip_with(&logo_btn, "进入工作台")
                    .side(Side::Right)
                    .align(Align::Center);
                let input = ui
                    .text_input(query)
                    .placeholder(
                        "搜索文件、书签、应用、设置与插件 · > @ # ~文件 ?内容 = · 本地搜索 / find",
                    )
                    .w_fill()
                    .autofocus();
                let resp = input.response();
                let query_changed = resp.changed();
                let search_clicked = resp.clicked();
                if reset {
                    ui.focus(&resp);
                }
                let capture_btn = ui.button("取选中").ghost().small().response();
                let child_pressed = logo_btn.pressed() || resp.pressed() || capture_btn.pressed();
                (
                    child_pressed,
                    logo_btn.clicked(),
                    capture_btn.clicked(),
                    query_changed,
                    search_clicked,
                )
            });
    // 悬浮条固定尺寸，不能通过 Container::drag_window() 触发系统的双击最大化。
    if bar_resp.pressed() && !child_pressed {
        ui.drag_window();
    }
    PaletteHeaderOutcome {
        enter_workbench: open_workbench,
        capture_text,
        query_changed,
        search_clicked,
    }
}

/// 左侧纵向文件分类栏：在窄窗和悬浮条下均保持文字单行不折行。
pub(super) fn render_file_kind_sidebar(
    file_kind: &mut usize,
    ui: &mut Ui<'_>,
    t: &Tokens,
    compact: bool,
) -> bool {
    let mut changed = false;
    let width = if compact { 108 } else { 118 };
    let pad_y = if compact { 5 } else { 6 };
    t.panel(ui.column().w(width).h_fill().p(6).gap(4), t.radius_md)
        .children(|ui| {
            ui.row().w_fill().items_center().px(6).py(2).children(|ui| {
                ui.text("类型")
                    .text_size(font_px(9.0))
                    .text_color(t.muted)
                    .truncate();
                ui.spacer();
                ui.text("Tab")
                    .text_size(font_px(8.0))
                    .text_color(t.muted)
                    .truncate();
            });
            ui.scroll().w_fill().h_fill().children(|ui| {
                ui.column().w_fill().gap(2).children(|ui| {
                    for (index, label) in FILE_FILTER_LABELS.iter().enumerate() {
                        let selected = *file_kind == index;
                        let base = ui
                            .row()
                            .w_fill()
                            .items_center()
                            .gap(7)
                            .px(8)
                            .py(pad_y)
                            .rounded(t.radius_sm);
                        let row = if selected {
                            base.bg(t.primary)
                        } else {
                            base.hover(|s| s.bg(option_hover_bg(t)))
                        };
                        let (_, resp) = row.children_with_response(|ui| {
                            ui.row().w(16).justify_center().children(|ui| {
                                ui.text(file_filter_glyph(index))
                                    .text_size(font_px(10.0))
                                    .text_color(if selected { t.on_primary } else { t.accent })
                                    .truncate();
                            });
                            ui.text(*label)
                                .text_size(font_px(11.0))
                                .text_color(if selected { t.on_primary } else { t.text })
                                .truncate();
                        });
                        if resp.hovered() {
                            ui.set_cursor(CursorIcon::Pointer);
                        }
                        if resp.clicked() && *file_kind != index {
                            *file_kind = index;
                            changed = true;
                        }
                    }
                });
            });
        });
    changed
}

/// 顶部文件排序控件组：标签与四个排序按钮保持单行。
pub(super) fn render_file_sort_controls(
    file_sort: &mut finder::FileSort,
    ui: &mut Ui<'_>,
    t: &Tokens,
) -> bool {
    let mut changed = false;
    ui.row().items_center().gap(4).children(|ui| {
        ui.text("排序")
            .text_size(font_px(9.0))
            .text_color(t.muted)
            .truncate();
        for sort in finder::FileSort::ALL {
            let selected = *file_sort == sort;
            let clicked = if selected {
                ui.button(sort.label()).primary().small().clicked()
            } else {
                ui.button(sort.label()).ghost().small().clicked()
            };
            if clicked && *file_sort != sort {
                *file_sort = sort;
                changed = true;
            }
        }
    });
    changed
}

impl State {
    pub(super) fn file_kind_sidebar_ui(&mut self, ui: &mut Ui<'_>, t: &Tokens, compact: bool) {
        if render_file_kind_sidebar(&mut self.file_kind, ui, t, compact) {
            self.selected = 0;
            self.file_view_selected = 0;
            self.file_selection.clear();
            self.file_anchor = 0;
            self.reset_search_preview();
            ui.request_repaint();
        }
    }

    pub(super) fn file_sort_controls_ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        if render_file_sort_controls(&mut self.file_sort, ui, t) {
            self.selected = 0;
            self.file_view_selected = 0;
            self.file_selection.clear();
            self.file_anchor = 0;
            self.reset_search_preview();
            ui.request_repaint();
        }
    }

    pub(super) fn file_sort_bar_ui(&mut self, ui: &mut Ui<'_>, t: &Tokens, show_open_view: bool) {
        ui.row().w_fill().items_center().gap(4).children(|ui| {
            self.file_sort_controls_ui(ui, t);
            ui.spacer();
            if show_open_view
                && !matches!(self.view, View::FileSearch)
                && ui.button("Search Files").outline().small().clicked()
            {
                self.open_file_search_view(ui);
            }
        });
    }

    /// 文件模式下显示上下文提示：前台资源管理器目录或剪贴板目录。
    pub(super) fn context_bar_ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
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
                self.search_in_directory(ui, &dir);
            }
        });
    }

    pub(super) fn invalid_file_syntax_bar(&self, ui: &mut Ui<'_>, query: &str, t: &Tokens) {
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

    /// 执行一条结果；插件结果切到插件页，其余交给 launcher。返回是否成功。
    pub(super) fn open_hit(&mut self, ui: &mut Ui<'_>, hit: &Hit, action: ActionKind) -> bool {
        let now = store::now_secs();
        if action == ActionKind::Preview && matches!(hit.target, launcher::Target::File { .. }) {
            self.action_panel = false;
            self.toggle_inline_preview(hit, ui.waker().clone());
            ui.request_repaint();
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
                    if platform::set_clipboard_text(&hash) {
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
        if action == ActionKind::SearchInDir
            && let launcher::Target::File { path, is_dir: true } = &hit.target
        {
            self.search_in_directory(ui, path);
            self.store.record(&hit.id, now);
            self.invalidate_search_cache();
            let notice = format!("正在目录内搜索：{}", path.to_string_lossy());
            self.last_launch = Some(notice.clone());
            ui.toast(notice);
            return true;
        }
        if action == ActionKind::AddToQuickLaunch {
            if let launcher::Target::Plugin(index) = &hit.target {
                self.action_panel = false;
                return self.add_quick_launch_plugin(*index, ui);
            }
            let path = match &hit.target {
                launcher::Target::File { path, .. } => Some(path.clone()),
                launcher::Target::App(name) => self.launcher.app_path(name),
                _ => None,
            };
            self.action_panel = false;
            if let Some(path) = path {
                self.add_quick_launch_paths(&[path], ui);
                return true;
            }
            if let launcher::Target::App(name) = &hit.target
                && let Some(aumid) = self.launcher.app_shell_id(name)
            {
                self.add_quick_launch_entry(
                    QuickLaunchEntry {
                        name: hit.title.clone(),
                        path: store::quick_app_path(&aumid),
                    },
                    ui,
                );
                return true;
            }
            let notice = "该条目没有本地文件路径".to_string();
            self.last_launch = Some(notice.clone());
            ui.toast(notice);
            ui.request_repaint();
            return false;
        }
        if action == ActionKind::ToggleFavorite
            && let launcher::Target::Plugin(_) = &hit.target
        {
            self.store.toggle_favorite(&hit.id);
            let notice = if self.store.is_favorite(&hit.id) {
                format!("已收藏 {}", hit.title)
            } else {
                format!("已取消收藏 {}", hit.title)
            };
            self.invalidate_search_cache();
            self.action_panel = false;
            self.last_launch = Some(notice.clone());
            ui.toast(notice);
            ui.request_repaint();
            return true;
        }
        if action == ActionKind::OpenInCalcPaper
            && let launcher::Target::Calc { value } = &hit.target
        {
            if let Some(index) = calc_paper_plugin_index() {
                self.pending_calc_seed = Some(value.clone());
                self.set_view(View::Plugin(index));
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
        if action == ActionKind::Open
            && let launcher::Target::FileSearch { query } = &hit.target
        {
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
            self.reset_search_preview();
            self.file_kind = 0;
            self.file_sort = finder::FileSort::Relevance;
            self.action_panel = false;
            self.store.record(&hit.id, now);
            self.last_launch = Some("已进入本地搜索".to_string());
            ui.request_repaint();
            return true;
        }
        if action == ActionKind::Open
            && let launcher::Target::FileSearchView { query } = &hit.target
        {
            self.file_view_query = query.clone();
            self.file_view_selected = 0;
            self.file_anchor = 0;
            self.file_selection.clear();
            self.action_panel = false;
            self.search.clear();
            self.query.clear();
            self.set_view(View::FileSearch);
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
        if action == ActionKind::Open
            && let launcher::Target::CalcPaper { seed } = &hit.target
        {
            if let Some(index) = calc_paper_plugin_index() {
                self.pending_calc_seed = Some(seed.clone());
                self.set_view(View::Plugin(index));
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
        if action == ActionKind::Open
            && let launcher::Target::Translate { text } = &hit.target
        {
            if let Some(index) = PLUGINS.iter().position(|p| p.id == "translate") {
                self.pending_translate = Some(text.clone());
                self.set_view(View::Plugin(index));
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
        if action == ActionKind::Open
            && let launcher::Target::Plugin(index) = &hit.target
        {
            self.set_view(View::Plugin(*index));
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

    pub(super) fn palette_ui(&mut self, ui: &mut Ui<'_>) {
        // 首帧按展开高度锚定顶部位置，输入展开时不跳动。
        if std::mem::take(&mut self.place_palette) {
            place_window_at(ui, PALETTE_EXPANDED_H, PALETTE_TOP);
        }
        if let Some(at) = self.summon_at.take() {
            self.summon_ms = at.elapsed().as_secs_f32() * 1000.0;
        }
        let tokens = self.tokens();
        let muted = tokens.muted;

        let reset = std::mem::take(&mut self.palette_reset);
        if reset {
            self.query.clear();
            self.selected = 0;
            self.action_panel = false;
            self.context_menu_open = false;
            self.file_kind = 0;
            self.file_sort = finder::FileSort::Relevance;
            self.file_selection.clear();
            self.file_anchor = 0;
            self.reset_file_page(1, launcher::FILE_PAGE_INITIAL);
            self.reset_search_preview();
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
        let preview_space = if empty {
            false
        } else {
            self.take_preview_space(ui)
        };
        let quick_total = self.store.quick_launch.len();
        let show_quick = empty && quick_total > 0;
        let target_h = if empty {
            palette_idle_height(quick_total)
        } else {
            PALETTE_EXPANDED_H
        };
        if (self.palette_height - target_h).abs() > 0.5 {
            self.palette_height = target_h;
            ui.set_window_size(PALETTE_W, target_h);
        }
        let (quick_entries, quick_icons) = if show_quick {
            let entries: Vec<QuickLaunchEntry> = self
                .store
                .quick_launch
                .iter()
                .take(PALETTE_QUICK_MAX)
                .cloned()
                .collect();
            let icons: Vec<Option<Bitmap>> = entries
                .iter()
                .map(|entry| self.quick_launch_icon(entry))
                .collect();
            (entries, icons)
        } else {
            (Vec::new(), Vec::new())
        };

        let raw_query = self.query.clone();
        let (hits, rows, file_pending) = if empty {
            self.query_ms = 0.0;
            self.file_meta[1] = launcher::FileSearchMeta::default();
            self.file_loading_more[1] = false;
            (
                std::sync::Arc::new(Vec::new()),
                std::sync::Arc::new(Vec::new()),
                false,
            )
        } else {
            let page_limit = self.prepare_file_limit(1, &raw_query, launcher::FILE_PAGE_INITIAL);
            self.cached_search(
                1,
                &raw_query,
                launcher::SearchOptions::PALETTE
                    .with_files(file_kind_at(self.file_kind), self.file_sort)
                    .with_file_limit(page_limit),
            )
        };
        let n = hits.len();
        if n == 0 {
            self.selected = 0;
        } else if self.selected >= n {
            self.selected = n - 1;
        }
        let parsed = search::parse(&self.query);
        let has_more = self.file_meta[1].has_more;
        let blocking_pending = file_pending && !self.file_loading_more[1];
        let composing = !ui.input().preedit.is_empty();
        let content_pending =
            parsed.mode == search::Mode::Content && self.launcher.content_pending(&parsed.text);
        if content_pending {
            ui.request_repaint_after(std::time::Duration::from_millis(120));
        }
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
        let mut capture_text = false;
        let menu_open_before = self.context_menu_open;
        let mut menu_open_now = false;
        let mut copy_multi = false;

        if composing {
            // IME 组合期间保留 Escape / 方向键 / Tab / Enter 给输入法处理，避免选词或取消被吞。
        } else if menu_open_before {
            // 右键菜单打开期间保留 Escape / 方向键 / Enter 给菜单处理。
        } else if empty {
            self.action_panel = false;
            if ui.take_key(Key::Escape) {
                self.hide_palette(ui);
            }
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
                self.action_panel = false;
            }
            if ui.take_key(Key::Tab) {
                self.action_panel = false;
            }
            if ui.take_key(Key::Enter)
                && !(parsed.mode == search::Mode::Files && blocking_pending)
                && let Some(hit) = hits.get(self.selected).cloned()
                && let Some(action) = actions.get(self.action_index)
            {
                activate = Some((hit, action.kind));
            }
        } else {
            let extend = parsed.mode == search::Mode::Files && ui.input().shift;
            if ui.take_key(Key::Escape) {
                if self.inline_preview.is_open() {
                    self.inline_preview.close();
                    ui.request_repaint();
                } else {
                    self.hide_palette(ui);
                }
            }
            if ui.take_key(Key::Down) && n > 0 {
                self.result_focus = true;
                let before = self.selected;
                self.selected = if extend || has_more {
                    (before + 1).min(n - 1)
                } else {
                    (before + 1) % n
                };
                if self.selected != before {
                    self.scroll_selected_into_view[1] = true;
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
                    self.scroll_selected_into_view[1] = true;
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
            let enter = ui.take_key(Key::Enter);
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

        let panel = if empty && !show_quick {
            ui.column().w_fill().p(6).gap(0)
        } else {
            ui.column().fill().p(6).gap(0)
        };
        let border = if tokens.dark {
            tokens.glass_border
        } else {
            tokens.line
        };
        let mut enter_workbench = false;
        let mut quick_outcome = PaletteQuickOutcome::default();
        panel
            .rounded(tokens.radius)
            .bg(tokens.card)
            .border(1.0, border)
            .children(|ui| {
                let query_before = self.query.clone();
                let header = palette_header_ui(ui, &mut self.query, reset, &tokens);
                if preview_space {
                    self.query = query_before;
                }
                enter_workbench = header.enter_workbench;
                capture_text = header.capture_text;
                let header_query_changed = header.query_changed && !preview_space;
                let header_search_clicked = header.search_clicked && !preview_space;
                if header_query_changed || header_search_clicked {
                    self.reset_search_preview();
                }
                if preview_space && !header_query_changed && !header_search_clicked {
                    if let Some(hit) = hits.get(self.selected) {
                        self.inline_preview.toggle_hit(hit, ui.waker().clone());
                    } else {
                        ui.toast("没有可预览的结果");
                    }
                }
                self.sync_inline_preview(&hits, self.selected, ui.waker().clone());
                if empty {
                    if show_quick {
                        ui.separator();
                        quick_outcome = palette_quick_launch_ui(
                            ui,
                            &quick_entries,
                            &quick_icons,
                            quick_total,
                            &tokens,
                        );
                    }
                    return;
                }
                ui.separator();

                let file_mode_body = parsed.mode == search::Mode::Files && !self.action_panel;
                if file_mode_body {
                    ui.column()
                        .w_fill()
                        .px(8)
                        .pt(6)
                        .pb(2)
                        .gap(4)
                        .children(|ui| {
                            self.context_bar_ui(ui, &tokens);
                            self.file_sort_bar_ui(ui, &tokens, true);
                            self.invalid_file_syntax_bar(ui, &parsed.text, &tokens);
                        });
                }

                if self.action_panel {
                    let actions = hits
                        .get(self.selected)
                        .map(|hit| self.actions_for_hit(hit))
                        .unwrap_or_default();
                    ui.scroll().w_fill().h_fill().px(6).py(6).children(|ui| {
                        ui.column().w_fill().gap(OPTION_ROW_GAP).children(|ui| {
                            ui.text("选择动作 · Enter 执行 · Esc 返回")
                                .text_size(font_px(9.0))
                                .text_color(muted)
                                .my(3.0);
                            for (index, action) in actions.iter().enumerate() {
                                let active = index == self.action_index;
                                let (_, row) = apply_option_row_bg(
                                    ui.row()
                                        .w_fill()
                                        .items_center()
                                        .gap(8)
                                        .px(10)
                                        .py(7)
                                        .rounded(tokens.radius_md),
                                    active,
                                    false,
                                    &tokens,
                                )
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
                } else if file_mode_body {
                    let mut list_resp = None;
                    let selected_near_end = n > 0 && has_more && self.selected + 6 >= n;
                    ui.row()
                        .w_fill()
                        .h_fill()
                        .gap(8)
                        .px(6)
                        .py(6)
                        .children(|ui| {
                            self.file_kind_sidebar_ui(ui, &tokens, true);
                            if n == 0 {
                                ui.column()
                                    .w_fill()
                                    .h_fill()
                                    .justify_center()
                                    .items_center()
                                    .gap(4)
                                    .children(|ui| {
                                        let empty_title = if file_pending {
                                            "正在搜索文件…"
                                        } else {
                                            "没有找到匹配的结果"
                                        };
                                        ui.text(empty_title)
                                            .text_size(font_px(12.0))
                                            .text_color(tokens.text);
                                        let empty_hint = if file_pending {
                                            "正在检索本地文件索引…"
                                        } else if self.file_kind != 0 {
                                            "当前类型没有匹配；按 Tab 切换类型"
                                        } else {
                                            parsed.mode.empty_hint()
                                        };
                                        ui.text(empty_hint)
                                            .text_size(font_px(10.0))
                                            .text_color(muted);
                                    });
                            } else {
                                let resp = ui
                                    .list(rows.len())
                                    .estimated_row_height(48.0)
                                    .fill()
                                    .show(|ui, row_idx| match &rows[row_idx] {
                                        ResultRow::Header(title) => {
                                            ui.text(title.as_str())
                                                .text_size(font_px(9.0))
                                                .text_color(muted)
                                                .my(3.0);
                                        }
                                        ResultRow::Hit(pos) => {
                                            let pos = *pos;
                                            let hit = &hits[pos];
                                            let active = self.selected == pos;
                                            let clip = match &hit.target {
                                                launcher::Target::Clip(hash) => {
                                                    self.clip_thumb(*hash)
                                                }
                                                _ => None,
                                            };
                                            let thumb = hit.icon.as_ref().or(clip.as_ref());
                                            let selected_multi =
                                                hit_file_path(hit).is_some_and(|path| {
                                                    self.file_selection.contains(path)
                                                });
                                            ui.column().w_fill().pb(OPTION_ROW_GAP).children(
                                                |ui| {
                                                    let row = hit_row(
                                                        ui,
                                                        hit,
                                                        active,
                                                        selected_multi,
                                                        &tokens,
                                                        thumb,
                                                    );
                                                    if let Some(path) = hit_file_path(hit) {
                                                        let paths: Vec<std::path::PathBuf> =
                                                            if selected_multi
                                                                && !self.file_selection.is_empty()
                                                            {
                                                                self.file_selection
                                                                    .iter()
                                                                    .cloned()
                                                                    .collect()
                                                            } else {
                                                                vec![path.clone()]
                                                            };
                                                        let _ = ui.drag_out(&row, || {
                                                            DragOut::files(paths)
                                                        });
                                                    }
                                                    if row.secondary_clicked() {
                                                        self.selected = pos;
                                                        self.result_focus = true;
                                                        self.action_panel = false;
                                                        if !selected_multi {
                                                            self.file_selection.clear();
                                                            self.file_anchor = pos;
                                                        }
                                                    }
                                                    let multi_count = if selected_multi
                                                        && self.file_selection.len() > 1
                                                    {
                                                        self.file_selection.len()
                                                    } else {
                                                        0
                                                    };
                                                    let actions = self.actions_for_hit(hit);
                                                    let menu = hit_context_menu(
                                                        ui,
                                                        &row,
                                                        &actions,
                                                        multi_count,
                                                    );
                                                    menu_open_now |= menu.open;
                                                    if menu.copy_multi_files {
                                                        copy_multi = true;
                                                    }
                                                    if let Some(kind) = menu.action {
                                                        activate = Some((hit.clone(), kind));
                                                    }
                                                    if row.double_clicked() {
                                                        self.selected = pos;
                                                        self.file_selection.clear();
                                                        self.file_anchor = pos;
                                                        self.result_focus = true;
                                                        activate =
                                                            Some((hit.clone(), ActionKind::Open));
                                                    } else if row.clicked() {
                                                        if ui.input().shift {
                                                            let anchor =
                                                                if self.file_selection.is_empty() {
                                                                    self.selected
                                                                } else {
                                                                    self.file_anchor
                                                                };
                                                            self.select_file_range(
                                                                &hits, anchor, pos,
                                                            );
                                                            self.selected = pos;
                                                        } else {
                                                            self.file_selection.clear();
                                                            self.file_anchor = pos;
                                                            self.selected = pos;
                                                        }
                                                        self.result_focus = true;
                                                    }
                                                },
                                            );
                                        }
                                        ResultRow::Footer(text) => {
                                            ui.row().w_fill().justify_center().py(8).children(
                                                |ui| {
                                                    ui.text(text.as_str())
                                                        .text_size(font_px(9.0))
                                                        .text_color(muted);
                                                },
                                            );
                                        }
                                    });
                                list_resp = Some(resp);
                            }
                        });
                    if let Some(list_resp) = list_resp {
                        if std::mem::take(&mut self.reset_list_scroll[1]) {
                            ui.set_scroll_offset(&list_resp, 0.0);
                        } else if std::mem::take(&mut self.scroll_selected_into_view[1]) {
                            ui.scroll_to_row(&list_resp, row_index_of_hit(&rows, self.selected));
                        }
                        self.maybe_load_more_files(1, ui, &list_resp, selected_near_end);
                    }
                } else if n == 0 {
                    ui.column()
                        .w_fill()
                        .h_fill()
                        .justify_center()
                        .items_center()
                        .gap(4)
                        .children(|ui| {
                            let empty_title = if parsed.mode == search::Mode::Files && file_pending
                            {
                                "正在搜索文件…"
                            } else {
                                "没有找到匹配的结果"
                            };
                            ui.text(empty_title)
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
                            } else if parsed.mode == search::Mode::Files && file_pending {
                                "正在检索本地文件索引…".to_string()
                            } else {
                                parsed.mode.empty_hint().to_string()
                            };
                            ui.text(empty_hint.as_str())
                                .text_size(font_px(10.0))
                                .text_color(muted);
                        });
                } else {
                    let selected_near_end = n > 0 && has_more && self.selected + 6 >= n;
                    let mut list_resp = None;
                    ui.row().w_fill().h_fill().gap(8).children(|ui| {
                        let (resp, _) = ui
                            .column()
                            .w_fill()
                            .h_fill()
                            .px(6)
                            .py(6)
                            .children_with_response(|ui| {
                                ui.list(rows.len())
                                    .estimated_row_height(48.0)
                                    .h_fill()
                                    .show(|ui, row_idx| match &rows[row_idx] {
                                        ResultRow::Header(title) => {
                                            ui.text(title.as_str())
                                                .text_size(font_px(9.0))
                                                .text_color(muted)
                                                .my(3.0);
                                        }
                                        ResultRow::Hit(pos) => {
                                            let pos = *pos;
                                            let hit = &hits[pos];
                                            let active = self.selected == pos;
                                            let clip = match &hit.target {
                                                launcher::Target::Clip(hash) => {
                                                    self.clip_thumb(*hash)
                                                }
                                                _ => None,
                                            };
                                            let thumb = hit.icon.as_ref().or(clip.as_ref());
                                            let selected_multi =
                                                hit_file_path(hit).is_some_and(|path| {
                                                    self.file_selection.contains(path)
                                                });
                                            ui.column().w_fill().pb(OPTION_ROW_GAP).children(
                                                |ui| {
                                                    let row = hit_row(
                                                        ui,
                                                        hit,
                                                        active,
                                                        selected_multi,
                                                        &tokens,
                                                        thumb,
                                                    );
                                                    if let Some(path) = hit_file_path(hit) {
                                                        let paths: Vec<std::path::PathBuf> =
                                                            if selected_multi
                                                                && !self.file_selection.is_empty()
                                                            {
                                                                self.file_selection
                                                                    .iter()
                                                                    .cloned()
                                                                    .collect()
                                                            } else {
                                                                vec![path.clone()]
                                                            };
                                                        let _ = ui.drag_out(&row, || {
                                                            DragOut::files(paths)
                                                        });
                                                    }
                                                    if row.secondary_clicked() {
                                                        self.selected = pos;
                                                        self.result_focus = true;
                                                        self.action_panel = false;
                                                        if parsed.mode == search::Mode::Files
                                                            && !selected_multi
                                                        {
                                                            self.file_selection.clear();
                                                            self.file_anchor = pos;
                                                        }
                                                    }
                                                    let multi_count = if parsed.mode
                                                        == search::Mode::Files
                                                        && selected_multi
                                                        && self.file_selection.len() > 1
                                                    {
                                                        self.file_selection.len()
                                                    } else {
                                                        0
                                                    };
                                                    let actions = self.actions_for_hit(hit);
                                                    let menu = hit_context_menu(
                                                        ui,
                                                        &row,
                                                        &actions,
                                                        multi_count,
                                                    );
                                                    menu_open_now |= menu.open;
                                                    if menu.copy_multi_files {
                                                        copy_multi = true;
                                                    }
                                                    if let Some(kind) = menu.action {
                                                        activate = Some((hit.clone(), kind));
                                                    }
                                                    if row.double_clicked() {
                                                        self.selected = pos;
                                                        self.file_selection.clear();
                                                        self.file_anchor = pos;
                                                        self.result_focus = true;
                                                        activate =
                                                            Some((hit.clone(), ActionKind::Open));
                                                    } else if row.clicked() {
                                                        if parsed.mode == search::Mode::Files
                                                            && ui.input().shift
                                                        {
                                                            let anchor =
                                                                if self.file_selection.is_empty() {
                                                                    self.selected
                                                                } else {
                                                                    self.file_anchor
                                                                };
                                                            self.select_file_range(
                                                                &hits, anchor, pos,
                                                            );
                                                            self.selected = pos;
                                                        } else {
                                                            self.file_selection.clear();
                                                            self.file_anchor = pos;
                                                            self.selected = pos;
                                                        }
                                                        self.result_focus = true;
                                                    }
                                                },
                                            );
                                        }
                                        ResultRow::Footer(text) => {
                                            ui.row().w_fill().justify_center().py(8).children(
                                                |ui| {
                                                    ui.text(text.as_str())
                                                        .text_size(font_px(9.0))
                                                        .text_color(muted);
                                                },
                                            );
                                        }
                                    })
                            });
                        list_resp = Some(resp);
                    });
                    if let Some(list_resp) = list_resp {
                        if std::mem::take(&mut self.reset_list_scroll[1]) {
                            ui.set_scroll_offset(&list_resp, 0.0);
                        } else if std::mem::take(&mut self.scroll_selected_into_view[1]) {
                            ui.scroll_to_row(&list_resp, row_index_of_hit(&rows, self.selected));
                        }
                        self.maybe_load_more_files(1, ui, &list_resp, selected_near_end);
                    }
                }

                ui.separator();
                ui.row()
                    .w_fill()
                    .items_center()
                    .justify_between()
                    .gap(10)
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
                        let searching = if file_pending && !self.file_loading_more[1] {
                            " · 搜索中…"
                        } else {
                            ""
                        };
                        let count =
                            result_count_label(n, self.file_meta[1], self.file_loading_more[1]);
                        ui.text(format!(
                            "{count}{mode} · {:.1} ms · 唤起 {:.0} ms{note}{searching}",
                            self.query_ms, self.summon_ms
                        ))
                        .text_size(font_px(10.0))
                        .text_color(muted)
                        .w_fill()
                        .truncate();
                        ui.row().items_center().gap(10).children(|ui| {
                            hint(ui, "选择", "↑ ↓", &tokens);
                            if parsed.mode == search::Mode::Files {
                                hint(ui, "类型", "Tab", &tokens);
                                hint(ui, "动作", "Ctrl →", &tokens);
                                hint(
                                    ui,
                                    "预览",
                                    if self.result_focus || self.inline_preview.is_open() {
                                        "Space"
                                    } else {
                                        "Ctrl Shift Y"
                                    },
                                    &tokens,
                                );
                            } else {
                                hint(ui, "动作", "Tab", &tokens);
                                if self.result_focus || self.inline_preview.is_open() {
                                    hint(ui, "预览", "Space", &tokens);
                                }
                            }
                            hint(ui, "打开", "Enter / 双击", &tokens);
                            hint(ui, "关闭", "Esc", &tokens);
                        });
                    });
            });

        self.context_menu_open = menu_open_now || quick_outcome.menu_open;
        if enter_workbench {
            self.enter_workbench(ui);
            return;
        }
        if quick_outcome.open_manage {
            self.set_view(View::QuickLaunch);
            self.search.clear();
            self.enter_workbench(ui);
            return;
        }
        if let Some((name, path, as_admin)) = quick_outcome.launch {
            if let Some(plugin_id) = store::quick_plugin_id(&path) {
                if let Some(item) = items::resolve(plugin_id) {
                    self.set_view(View::Plugin(item.plugin));
                    self.search.clear();
                    self.query.clear();
                    self.store.record(item.id, store::now_secs());
                    self.invalidate_search_cache();
                    self.last_launch = Some(format!("已打开 {}", item.title));
                    self.focus_return = None;
                    self.want_main = true;
                    self.want_palette = false;
                    ui.waker().wake();
                    ui.request_repaint();
                } else {
                    ui.toast(format!("内置应用不可用：{name}"));
                    ui.request_repaint();
                }
            } else {
                let ok = if let Some(aumid) = store::quick_app_id(&path) {
                    platform::launch_shell_app(aumid)
                } else {
                    platform::shell_execute(Path::new(&path).as_os_str(), None, as_admin)
                };
                if ok {
                    let msg = format!("已启动 {name}");
                    self.last_launch = Some(msg);
                    self.hide_palette_after_launch(ui);
                } else {
                    ui.toast(format!("启动失败：{name}"));
                    ui.request_repaint();
                }
            }
            return;
        }
        if let Some(path) = quick_outcome.reveal {
            if platform::reveal_path(Path::new(&path).as_os_str()) {
                self.hide_palette_after_launch(ui);
            } else {
                ui.toast("找不到文件位置");
                ui.request_repaint();
            }
            return;
        }
        if let Some((name, path)) = quick_outcome.remove {
            if self.store.remove_quick_launch(&path) {
                self.quick_icons.remove(&path.to_ascii_lowercase());
                ui.toast(format!("已移除 {name}"));
                ui.request_repaint();
            }
            return;
        }
        if copy_multi {
            self.copy_file_selection(ui);
        }
        if capture_text {
            match platform::capture_selected_text() {
                Some(text) => {
                    self.query = text;
                    self.selected = 0;
                    self.reset_search_preview();
                    ui.request_repaint();
                }
                None => {
                    ui.toast("没有取到选中文本");
                }
            }
        }
        if let Some((hit, kind)) = activate {
            let stays_in_palette = matches!(
                kind,
                ActionKind::Preview
                    | ActionKind::SearchInDir
                    | ActionKind::ToggleFavorite
                    | ActionKind::AddToQuickLaunch
            ) || matches!(
                (&hit.target, kind),
                (launcher::Target::FileSearch { .. }, ActionKind::Open)
            );
            let opens_workbench = matches!(
                (&hit.target, kind),
                (
                    launcher::Target::Plugin(_)
                        | launcher::Target::CalcPaper { .. }
                        | launcher::Target::Translate { .. }
                        | launcher::Target::FileSearchView { .. },
                    ActionKind::Open
                ) | (launcher::Target::Calc { .. }, ActionKind::OpenInCalcPaper)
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

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use cpui::{App, Context, FrameOutput, Key, Offscreen, Rect, Ui};

    use super::{
        PALETTE_COMPACT_H, PALETTE_QUICK_1ROW_H, PALETTE_QUICK_2ROW_H, PALETTE_QUICK_MAX,
        PALETTE_W, PaletteQuickOutcome, palette_header_ui, palette_idle_height,
        palette_quick_launch_ui, palette_quick_rows,
    };
    use crate::store::QuickLaunchEntry;
    use crate::theme::{DEFAULT_THEME, FONT_BANDS, at, font_scale, set_font_scale};

    struct PaletteHeaderHarness {
        query: String,
        entered_workbench: usize,
    }

    impl App for PaletteHeaderHarness {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            let tokens = at(DEFAULT_THEME).tokens;
            ui.column()
                .w_fill()
                .p(6)
                .gap(0)
                .rounded(tokens.radius)
                .bg(tokens.card)
                .children(|ui| {
                    let outcome = palette_header_ui(ui, &mut self.query, false, &tokens);
                    if outcome.enter_workbench {
                        self.entered_workbench += 1;
                    }
                });
        }
    }

    fn step(
        ctx: &mut Context,
        target: &mut Offscreen,
        app: &mut PaletteHeaderHarness,
        now: Instant,
    ) -> FrameOutput {
        ctx.input.time = Some(now);
        ctx.frame(target, app)
    }

    fn click_at(
        ctx: &mut Context,
        target: &mut Offscreen,
        app: &mut PaletteHeaderHarness,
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
    fn clicking_logo_enters_workbench_and_double_click_never_maximizes() {
        let tokens = at(DEFAULT_THEME).tokens;
        let mut target = Offscreen::new(PALETTE_W, PALETTE_COMPACT_H, 1.0).unwrap();
        let mut ctx = Context::new(tokens.cpui());
        let mut app = PaletteHeaderHarness {
            query: String::new(),
            entered_workbench: 0,
        };
        let t0 = Instant::now();
        let _ = step(&mut ctx, &mut target, &mut app, t0);

        // 点击左侧品牌图标按钮进入工作台。
        let t1 = t0 + Duration::from_millis(50);
        let click_out = click_at(&mut ctx, &mut target, &mut app, (26.0, 30.0), t1);
        assert_eq!(app.entered_workbench, 1);
        assert!(!click_out.title_bar_double_click);
        assert_eq!(click_out.window_maximized, None);

        // 双击悬浮条空白边栏绝不触发放大。
        let t2 = t1 + Duration::from_millis(600);
        let _ = click_at(&mut ctx, &mut target, &mut app, (100.0, 10.0), t2);
        let t3 = t2 + Duration::from_millis(80);
        let dbl_out = click_at(&mut ctx, &mut target, &mut app, (100.0, 10.0), t3);
        assert!(!dbl_out.title_bar_double_click);
        assert_eq!(dbl_out.window_maximized, None);

        // 拖拽悬浮条顶部空白区可以移动窗口。
        let t4 = t3 + Duration::from_millis(100);
        ctx.input.pointer = Some((100.0, 10.0));
        ctx.input.pressed = true;
        ctx.input.down = true;
        let _ = step(&mut ctx, &mut target, &mut app, t4);
        ctx.input.pointer = Some((120.0, 10.0));
        let drag_out = step(
            &mut ctx,
            &mut target,
            &mut app,
            t4 + Duration::from_millis(16),
        );
        assert!(drag_out.drag_window);
        ctx.input.released = true;
        ctx.input.down = false;
        let _ = step(
            &mut ctx,
            &mut target,
            &mut app,
            t4 + Duration::from_millis(32),
        );

        // 在输入框内拖动划选文字不应误触发窗口拖动。
        let t5 = t4 + Duration::from_millis(100);
        ctx.input.pointer = Some((200.0, 30.0));
        ctx.input.pressed = true;
        ctx.input.down = true;
        let _ = step(&mut ctx, &mut target, &mut app, t5);
        ctx.input.pointer = Some((260.0, 30.0));
        let input_drag = step(
            &mut ctx,
            &mut target,
            &mut app,
            t5 + Duration::from_millis(16),
        );
        assert!(!input_drag.drag_window);
    }

    #[test]
    fn palette_idle_height_scales_by_quick_launch_count() {
        assert_eq!(palette_quick_rows(0), 0);
        assert_eq!(palette_quick_rows(1), 1);
        assert_eq!(palette_quick_rows(8), 1);
        assert_eq!(palette_quick_rows(9), 2);
        assert_eq!(palette_quick_rows(16), 2);
        assert_eq!(palette_quick_rows(20), 2);

        assert_eq!(palette_idle_height(0), PALETTE_COMPACT_H);
        assert_eq!(palette_idle_height(1), PALETTE_QUICK_1ROW_H);
        assert_eq!(palette_idle_height(8), PALETTE_QUICK_1ROW_H);
        assert_eq!(palette_idle_height(9), PALETTE_QUICK_2ROW_H);
        assert_eq!(palette_idle_height(16), PALETTE_QUICK_2ROW_H);
        assert_eq!(palette_idle_height(20), PALETTE_QUICK_2ROW_H);
    }

    #[test]
    fn palette_quick_launch_layout_clicks_and_context_menu() {
        struct QuickHarness {
            query: String,
            entries: Vec<QuickLaunchEntry>,
            total: usize,
            outcome: PaletteQuickOutcome,
            header_rect: Rect,
            quick_rect: Rect,
        }

        impl App for QuickHarness {
            fn ui(&mut self, ui: &mut Ui<'_>) {
                let tokens = at(DEFAULT_THEME).tokens;
                let border = tokens.line;
                let icons = vec![None; self.entries.len()];
                ui.column()
                    .fill()
                    .p(6)
                    .gap(0)
                    .rounded(tokens.radius)
                    .bg(tokens.card)
                    .border(1.0, border)
                    .children(|ui| {
                        let (_, header_resp) = ui.column().w_fill().children_with_response(|ui| {
                            let _ = palette_header_ui(ui, &mut self.query, false, &tokens);
                        });
                        self.header_rect = header_resp.rect();
                        ui.separator();
                        let (outcome, quick_resp) =
                            ui.column().w_fill().children_with_response(|ui| {
                                palette_quick_launch_ui(
                                    ui,
                                    &self.entries,
                                    &icons,
                                    self.total,
                                    &tokens,
                                )
                            });
                        if outcome.launch.is_some() {
                            self.outcome.launch = outcome.launch;
                        }
                        if outcome.reveal.is_some() {
                            self.outcome.reveal = outcome.reveal;
                        }
                        if outcome.remove.is_some() {
                            self.outcome.remove = outcome.remove;
                        }
                        self.outcome.open_manage |= outcome.open_manage;
                        self.outcome.menu_open = outcome.menu_open;
                        self.quick_rect = quick_resp.rect();
                    });
            }
        }

        fn make_entries(count: usize) -> Vec<QuickLaunchEntry> {
            (0..count)
                .map(|i| QuickLaunchEntry {
                    name: format!("应用{i}"),
                    path: format!("C:\\Apps\\app_{i}.exe"),
                })
                .collect()
        }

        fn frame(
            ctx: &mut Context,
            target: &mut Offscreen,
            app: &mut QuickHarness,
            now: Instant,
        ) -> FrameOutput {
            ctx.input.time = Some(now);
            ctx.frame(target, app)
        }

        let prev_scale = font_scale();
        let tokens = at(DEFAULT_THEME).tokens;

        // 1) 在全部 3 档字号下校验 3/10/20 项的底部边界均不溢出窗口。
        for scale in 0..FONT_BANDS.len() {
            set_font_scale(scale);
            for total in [3usize, 10, 20] {
                let h = palette_idle_height(total);
                let visible = total.min(PALETTE_QUICK_MAX);
                let mut target = Offscreen::new(PALETTE_W, h, 1.0).unwrap();
                let mut ctx = Context::new(tokens.cpui());
                let mut app = QuickHarness {
                    query: String::new(),
                    entries: make_entries(visible),
                    total,
                    outcome: PaletteQuickOutcome::default(),
                    header_rect: Rect::new(0.0, 0.0, 0.0, 0.0),
                    quick_rect: Rect::new(0.0, 0.0, 0.0, 0.0),
                };
                let _ = frame(&mut ctx, &mut target, &mut app, Instant::now());
                let bottom = app.quick_rect.bottom();
                assert!(
                    bottom <= h - 6.0 + 0.5,
                    "字号档位 {scale} / {total} 项溢出：content_bottom={bottom:.1}, limit={:.1}",
                    h - 6.0
                );
            }
        }
        set_font_scale(prev_scale);

        // 2) 交互验证：左键启动、command+左键管理员启动、右上角管理跳转、右键菜单移除。
        let h = palette_idle_height(3);
        let mut target = Offscreen::new(PALETTE_W, h, 1.0).unwrap();
        let mut ctx = Context::new(tokens.cpui());
        let mut app = QuickHarness {
            query: String::new(),
            entries: make_entries(3),
            total: 3,
            outcome: PaletteQuickOutcome::default(),
            header_rect: Rect::new(0.0, 0.0, 0.0, 0.0),
            quick_rect: Rect::new(0.0, 0.0, 0.0, 0.0),
        };
        let mut now = Instant::now();
        let _ = frame(&mut ctx, &mut target, &mut app, now);

        // 第 1 个卡片坐标（左内边距 6 + 8 = 14，8 列均分）。
        let tile_x = 14.0 + ((PALETTE_W - 28.0 - 4.0 * 7.0) / 8.0) * 0.5;
        let tile_y = app.quick_rect.y + 8.0 + 20.0 + 6.0 + 36.0;

        // 普通左键点击。
        app.outcome = PaletteQuickOutcome::default();
        now += Duration::from_millis(40);
        ctx.input.pointer = Some((tile_x, tile_y));
        ctx.input.pressed = true;
        ctx.input.down = true;
        let _ = frame(&mut ctx, &mut target, &mut app, now);
        now += Duration::from_millis(16);
        ctx.input.released = true;
        ctx.input.down = false;
        let _ = frame(&mut ctx, &mut target, &mut app, now);
        assert_eq!(
            app.outcome.launch,
            Some((
                "应用0".to_string(),
                "C:\\Apps\\app_0.exe".to_string(),
                false
            ))
        );

        // 按住 command 点击 -> 管理员启动。
        app.outcome = PaletteQuickOutcome::default();
        now += Duration::from_millis(40);
        ctx.input.command = true;
        ctx.input.pointer = Some((tile_x, tile_y));
        ctx.input.pressed = true;
        ctx.input.down = true;
        let _ = frame(&mut ctx, &mut target, &mut app, now);
        now += Duration::from_millis(16);
        ctx.input.released = true;
        ctx.input.down = false;
        let _ = frame(&mut ctx, &mut target, &mut app, now);
        ctx.input.command = false;
        assert_eq!(
            app.outcome.launch,
            Some(("应用0".to_string(), "C:\\Apps\\app_0.exe".to_string(), true))
        );

        // 点击右上角「管理 ›」。
        app.outcome = PaletteQuickOutcome::default();
        let manage_x = PALETTE_W - 36.0;
        let manage_y = app.quick_rect.y + 18.0;
        now += Duration::from_millis(40);
        ctx.input.pointer = Some((manage_x, manage_y));
        ctx.input.pressed = true;
        ctx.input.down = true;
        let _ = frame(&mut ctx, &mut target, &mut app, now);
        now += Duration::from_millis(16);
        ctx.input.released = true;
        ctx.input.down = false;
        let _ = frame(&mut ctx, &mut target, &mut app, now);
        assert!(app.outcome.open_manage, "点击右上角管理链接应触发跳转");

        // 右键展开菜单，连续按 Down 4 次到「移除」，按 Enter 触发。
        app.outcome = PaletteQuickOutcome::default();
        now += Duration::from_millis(40);
        ctx.input.pointer = Some((tile_x, tile_y));
        ctx.input.secondary = true;
        let _ = frame(&mut ctx, &mut target, &mut app, now);
        assert!(app.outcome.menu_open, "右键卡片后应展开上下文菜单");

        for _ in 0..4 {
            now += Duration::from_millis(24);
            ctx.input.keys.push(Key::Down);
            let _ = frame(&mut ctx, &mut target, &mut app, now);
        }
        now += Duration::from_millis(24);
        ctx.input.keys.push(Key::Enter);
        let _ = frame(&mut ctx, &mut target, &mut app, now);
        assert_eq!(
            app.outcome.remove,
            Some(("应用0".to_string(), "C:\\Apps\\app_0.exe".to_string()))
        );
    }

    #[test]
    fn palette_quick_launch_plugin_entry_menu_and_click() {
        struct PluginQuickHarness {
            entries: Vec<QuickLaunchEntry>,
            outcome: PaletteQuickOutcome,
            quick_rect: Rect,
        }

        impl App for PluginQuickHarness {
            fn ui(&mut self, ui: &mut Ui<'_>) {
                let tokens = at(DEFAULT_THEME).tokens;
                let icons = vec![None; self.entries.len()];
                ui.column()
                    .fill()
                    .p(6)
                    .gap(0)
                    .bg(tokens.card)
                    .children(|ui| {
                        let (outcome, quick_resp) =
                            ui.column().w_fill().children_with_response(|ui| {
                                palette_quick_launch_ui(
                                    ui,
                                    &self.entries,
                                    &icons,
                                    self.entries.len(),
                                    &tokens,
                                )
                            });
                        if outcome.launch.is_some() {
                            self.outcome.launch = outcome.launch;
                        }
                        if outcome.reveal.is_some() {
                            self.outcome.reveal = outcome.reveal;
                        }
                        if outcome.remove.is_some() {
                            self.outcome.remove = outcome.remove;
                        }
                        self.outcome.open_manage |= outcome.open_manage;
                        self.outcome.menu_open = outcome.menu_open;
                        self.quick_rect = quick_resp.rect();
                    });
            }
        }

        let hosts_path = crate::store::quick_plugin_path("hosts");
        let calc_path = crate::store::quick_plugin_path("math-evaluator");
        let entries = vec![
            QuickLaunchEntry {
                name: "Hosts 管理".to_string(),
                path: hosts_path.clone(),
            },
            QuickLaunchEntry {
                name: "计算稿纸".to_string(),
                path: calc_path,
            },
        ];
        let tokens = at(DEFAULT_THEME).tokens;
        let mut target = Offscreen::new(PALETTE_W, palette_idle_height(2), 1.0).unwrap();
        let mut ctx = Context::new(tokens.cpui());
        let mut app = PluginQuickHarness {
            entries,
            outcome: PaletteQuickOutcome::default(),
            quick_rect: Rect::new(0.0, 0.0, 0.0, 0.0),
        };
        let mut now = Instant::now();
        ctx.input.time = Some(now);
        let _ = ctx.frame(&mut target, &mut app);

        let tile_x = 14.0 + ((PALETTE_W - 28.0 - 4.0 * 7.0) / 8.0) * 0.5;
        let tile_y = app.quick_rect.y + 8.0 + 20.0 + 6.0 + 36.0;

        // 左键点击触发内置应用启动。
        now += Duration::from_millis(40);
        ctx.input.time = Some(now);
        ctx.input.pointer = Some((tile_x, tile_y));
        ctx.input.pressed = true;
        ctx.input.down = true;
        let _ = ctx.frame(&mut target, &mut app);
        now += Duration::from_millis(16);
        ctx.input.time = Some(now);
        ctx.input.released = true;
        ctx.input.down = false;
        let _ = ctx.frame(&mut target, &mut app);
        assert_eq!(
            app.outcome.launch,
            Some(("Hosts 管理".to_string(), hosts_path.clone(), false))
        );

        // 右键菜单只有 2 项：Down×1 为「打开」，Down×2 为「移除」。
        app.outcome = PaletteQuickOutcome::default();
        now += Duration::from_millis(40);
        ctx.input.time = Some(now);
        ctx.input.pointer = Some((tile_x, tile_y));
        ctx.input.secondary = true;
        let _ = ctx.frame(&mut target, &mut app);
        assert!(app.outcome.menu_open);

        now += Duration::from_millis(24);
        ctx.input.time = Some(now);
        ctx.input.keys.push(Key::Down);
        let _ = ctx.frame(&mut target, &mut app);
        now += Duration::from_millis(24);
        ctx.input.time = Some(now);
        ctx.input.keys.push(Key::Enter);
        let _ = ctx.frame(&mut target, &mut app);
        assert_eq!(
            app.outcome.launch,
            Some(("Hosts 管理".to_string(), hosts_path.clone(), false))
        );

        app.outcome = PaletteQuickOutcome::default();
        now += Duration::from_millis(40);
        ctx.input.time = Some(now);
        ctx.input.pointer = Some((tile_x, tile_y));
        ctx.input.secondary = true;
        let _ = ctx.frame(&mut target, &mut app);
        assert!(app.outcome.menu_open);

        for _ in 0..2 {
            now += Duration::from_millis(24);
            ctx.input.time = Some(now);
            ctx.input.keys.push(Key::Down);
            let _ = ctx.frame(&mut target, &mut app);
        }
        now += Duration::from_millis(24);
        ctx.input.time = Some(now);
        ctx.input.keys.push(Key::Enter);
        let _ = ctx.frame(&mut target, &mut app);
        assert_eq!(
            app.outcome.remove,
            Some(("Hosts 管理".to_string(), hosts_path))
        );
    }
}
