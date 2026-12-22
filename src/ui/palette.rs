//! 悬浮搜索条（Palette）：查询栏、上下文条、文件筛选控件、结果列表与动作执行。

use cpui::{Align, CursorIcon, DragOut, Key, Shortcut, Side, Ui};

use super::{
    FILE_FILTER_LABELS, OPTION_ROW_GAP, PALETTE_COMPACT_H, PALETTE_EXPANDED_H, PALETTE_TOP,
    PALETTE_W, ResultRow, State, View, apply_option_row_bg, calc_paper_plugin_index,
    file_filter_glyph, file_kind_at, hint, hit_context_menu, hit_file_path, hit_row, logo_marks,
    option_hover_bg, palette_window, place_window_at, result_count_label, row_index_of_hit,
};
use crate::platform;
use crate::plugins::PLUGINS;
use crate::search::launcher::{ActionKind, Hit};
use crate::search::{self, filequery, finder, launcher};
use crate::store;
use crate::theme::{Tokens, font_px};

struct PaletteHeaderOutcome {
    enter_workbench: bool,
    capture_text: bool,
}

/// 悬浮条顶部搜索栏：点击左侧品牌标进入工作台，拖拽空白区移动窗口（不响应双击放大）。
fn palette_header_ui(
    ui: &mut Ui<'_>,
    query: &mut String,
    reset: bool,
    tokens: &Tokens,
) -> PaletteHeaderOutcome {
    let ((child_pressed, open_workbench, capture_text), bar_resp) = ui
        .row()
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
                    logo_marks(ui, 6.0, tokens.primary);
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
            if reset {
                ui.focus(&resp);
            }
            let capture_btn = ui.button("取选中").ghost().small().response();
            let child_pressed = logo_btn.pressed() || resp.pressed() || capture_btn.pressed();
            (child_pressed, logo_btn.clicked(), capture_btn.clicked())
        });
    // 悬浮条固定尺寸，不能通过 Container::drag_window() 触发系统的双击最大化。
    if bar_resp.pressed() && !child_pressed {
        ui.drag_window();
    }
    PaletteHeaderOutcome {
        enter_workbench: open_workbench,
        capture_text,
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
            ui.request_repaint();
        }
    }

    pub(super) fn file_sort_controls_ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        if render_file_sort_controls(&mut self.file_sort, ui, t) {
            self.selected = 0;
            self.file_view_selected = 0;
            self.file_selection.clear();
            self.file_anchor = 0;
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
        } else if empty {
            self.action_panel = false;
            self.context_menu_open = false;
            if ui.take_key(Key::Escape) {
                self.hide_palette(ui);
            }
        } else if menu_open_before {
            // 右键菜单打开期间保留 Escape / 方向键 / Enter 给菜单处理。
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
                self.hide_palette(ui);
            }
            if ui.take_key(Key::Down) && n > 0 {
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
        if !menu_open_before
            && parsed.mode == search::Mode::Files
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
        let mut enter_workbench = false;
        panel
            .rounded(tokens.radius)
            .bg(tokens.card)
            .border(1.0, border)
            .children(|ui| {
                let header = palette_header_ui(ui, &mut self.query, reset, &tokens);
                enter_workbench = header.enter_workbench;
                capture_text = header.capture_text;
                if empty {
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
                                                    if row.clicked() {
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
                                                            activate = Some((
                                                                hit.clone(),
                                                                ActionKind::Open,
                                                            ));
                                                        }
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
                    let (list_resp, _) = ui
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
                                            launcher::Target::Clip(hash) => self.clip_thumb(*hash),
                                            _ => None,
                                        };
                                        let thumb = hit.icon.as_ref().or(clip.as_ref());
                                        let selected_multi = hit_file_path(hit)
                                            .is_some_and(|path| self.file_selection.contains(path));
                                        ui.column().w_fill().pb(OPTION_ROW_GAP).children(|ui| {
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
                                                let _ = ui.drag_out(&row, || DragOut::files(paths));
                                            }
                                            if row.secondary_clicked() {
                                                self.selected = pos;
                                                self.action_panel = false;
                                                if parsed.mode == search::Mode::Files
                                                    && !selected_multi
                                                {
                                                    self.file_selection.clear();
                                                    self.file_anchor = pos;
                                                }
                                            }
                                            let multi_count = if parsed.mode == search::Mode::Files
                                                && selected_multi
                                                && self.file_selection.len() > 1
                                            {
                                                self.file_selection.len()
                                            } else {
                                                0
                                            };
                                            let actions = self.actions_for_hit(hit);
                                            let menu =
                                                hit_context_menu(ui, &row, &actions, multi_count);
                                            menu_open_now |= menu.open;
                                            if menu.copy_multi_files {
                                                copy_multi = true;
                                            }
                                            if let Some(kind) = menu.action {
                                                activate = Some((hit.clone(), kind));
                                            }
                                            if row.clicked() {
                                                if parsed.mode == search::Mode::Files
                                                    && ui.input().shift
                                                {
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
                                                    activate =
                                                        Some((hit.clone(), ActionKind::Open));
                                                }
                                            }
                                        });
                                    }
                                    ResultRow::Footer(text) => {
                                        ui.row().w_fill().justify_center().py(8).children(|ui| {
                                            ui.text(text.as_str())
                                                .text_size(font_px(9.0))
                                                .text_color(muted);
                                        });
                                    }
                                })
                        });
                    if std::mem::take(&mut self.reset_list_scroll[1]) {
                        ui.set_scroll_offset(&list_resp, 0.0);
                    } else if std::mem::take(&mut self.scroll_selected_into_view[1]) {
                        ui.scroll_to_row(&list_resp, row_index_of_hit(&rows, self.selected));
                    }
                    self.maybe_load_more_files(1, ui, &list_resp, selected_near_end);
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
                                hint(ui, "预览", "Ctrl Shift Y", &tokens);
                            } else {
                                hint(ui, "动作", "Tab", &tokens);
                            }
                            hint(ui, "打开", "Enter", &tokens);
                            hint(ui, "关闭", "Esc", &tokens);
                        });
                    });
            });

        self.context_menu_open = menu_open_now;
        if enter_workbench {
            self.enter_workbench(ui);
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

    use cpui::{App, Context, FrameOutput, Offscreen, Ui};

    use super::{PALETTE_COMPACT_H, PALETTE_W, palette_header_ui};
    use crate::theme::{DEFAULT_THEME, at};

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
}
