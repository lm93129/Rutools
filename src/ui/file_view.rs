//! 文件大视图与轻量预览窗口：多选、筛选切换、详情面板、文本/图片预览。

use cpui::{CursorIcon, DragOut, Key, Shortcut, Sizing, Ui};

use super::preview;
use super::{
    FILE_FILTER_LABELS, OPTION_ROW_GAP, PREVIEW_SIZE, ResultRow, State, View, current_monitor,
    file_kind_at, hit_context_menu, hit_file_path, hit_row, option_hover_bg, palette_window,
    result_count_label, row_index_of_hit, window_shell,
};
use crate::platform;
use crate::search::launcher;
use crate::search::launcher::{ActionKind, Hit};
use crate::theme::{Tokens, font_px};

/// 预览浮窗顶栏：仅支持空白处拖动，不响应双击最大化以免透明分层窗触发 `SW_MAXIMIZE`。
fn preview_header_ui(ui: &mut Ui<'_>, t: &Tokens) -> bool {
    let ((close_pressed, close_clicked), bar_resp) = ui
        .row()
        .w_fill()
        .items_center()
        .gap(10)
        .children_with_response(|ui| {
            ui.text("文件预览")
                .text_size(font_px(10.0))
                .text_color(t.muted);
            ui.spacer();
            let close_btn = ui.button("关闭 Esc").ghost().small().response();
            (close_btn.pressed(), close_btn.clicked())
        });
    if bar_resp.pressed() && !close_pressed {
        ui.drag_window();
    }
    close_clicked
}

impl State {
    pub(super) fn cycle_file_kind(&mut self, backwards: bool) {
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

    pub(super) fn select_file_range(&mut self, hits: &[Hit], from: usize, to: usize) {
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

    pub(super) fn copy_file_selection(&mut self, ui: &mut Ui<'_>) -> bool {
        if self.file_selection.is_empty() {
            return false;
        }
        let paths: Vec<std::path::PathBuf> = self.file_selection.iter().cloned().collect();
        if platform::set_clipboard_files(&paths) {
            ui.toast(format!("已复制 {} 个文件", paths.len()))
                .key("file-selection");
            true
        } else {
            ui.toast("复制文件失败").key("file-selection");
            false
        }
    }

    pub(super) fn open_file_search_view(&mut self, ui: &mut Ui<'_>) {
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
        self.set_view(View::FileSearch);
        if ui.window() == palette_window() {
            self.want_main = true;
            self.want_palette = false;
            ui.waker().wake();
        }
        ui.request_repaint();
    }

    pub(super) fn file_search_view(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        let mut back = false;
        ui.row().w_fill().items_center().gap(10).children(|ui| {
            if ui.button("← 返回").ghost().small().clicked() {
                back = true;
            }
            ui.column().w_fill().gap(1).children(|ui| {
                ui.text("Search Files")
                    .text_size(font_px(14.0))
                    .font_weight(t.title_weight())
                    .letter_spacing(t.title_tracking())
                    .text_color(t.text)
                    .truncate();
                ui.text("宽列表 + 详情 · Tab 类型 · Shift 多选 · Ctrl+Shift+C 复制文件 · Ctrl+Shift+Y 预览")
                    .text_size(font_px(9.0))
                    .text_color(t.muted)
                    .truncate();
            });
            ui.text("*.pdf · size:>10M · modified:today · in:下载")
                .text_size(font_px(9.0))
                .text_color(t.link)
                .truncate();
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
            self.set_view(View::Home);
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
        let composing = !ui.input().preedit.is_empty();
        let page_limit = self.prepare_file_limit(2, &raw, launcher::FILE_VIEW_PAGE_INITIAL);
        let (hits, rows, file_pending) = self.cached_search(
            2,
            &raw,
            launcher::SearchOptions::PALETTE
                .with_files(file_kind_at(self.file_kind), self.file_sort)
                .with_file_limit(page_limit),
        );
        let n = hits.len();
        if n == 0 {
            self.file_view_selected = 0;
        } else if self.file_view_selected >= n {
            self.file_view_selected = n - 1;
        }
        let has_more = self.file_meta[2].has_more;
        let blocking_pending = file_pending && !self.file_loading_more[2];
        if !self.file_selection.is_empty() {
            let valid: std::collections::HashSet<&std::path::Path> = hits
                .iter()
                .filter_map(|h| hit_file_path(h).map(|p| p.as_path()))
                .collect();
            self.file_selection
                .retain(|path| valid.contains(path.as_path()));
        }
        if self.file_selection.is_empty() || self.file_anchor >= n {
            self.file_anchor = self.file_view_selected;
        }

        let mut activate: Option<(Hit, ActionKind)> = None;
        let menu_open_before = self.context_menu_open;
        let mut menu_open_now = false;
        let mut copy_multi_from_menu = false;
        let extend = ui.input().shift;
        if !composing && !menu_open_before {
            if ui.take_key(Key::Down) && n > 0 {
                let before = self.file_view_selected;
                self.file_view_selected = if extend || has_more {
                    (before + 1).min(n - 1)
                } else {
                    (before + 1) % n
                };
                if self.file_view_selected != before {
                    self.scroll_selected_into_view[2] = true;
                }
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
                if self.file_view_selected != before {
                    self.scroll_selected_into_view[2] = true;
                }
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
                && !blocking_pending
                && let Some(hit) = hits.get(self.file_view_selected).cloned()
            {
                activate = Some((hit, ActionKind::Open));
            }
        }
        let copy_files_shortcut = Shortcut::parse("ctrl-shift-c")
            .is_some_and(|s| ui.shortcut_pressed(s))
            || (self.file_selection.len() > 1
                && Shortcut::parse("ctrl-c").is_some_and(|s| ui.input().shortcuts.contains(&s)));
        if !menu_open_before && !self.file_selection.is_empty() && copy_files_shortcut {
            self.copy_file_selection(ui);
        }
        if !menu_open_before
            && n > 0
            && let Some(shortcut) = Shortcut::parse("ctrl-shift-y")
            && ui.shortcut_pressed(shortcut)
            && let Some(path) = hits.get(self.file_view_selected).and_then(hit_file_path)
        {
            self.open_file_preview(ui, path);
        }

        self.context_bar_ui(ui, t);
        ui.row().w_fill().items_center().gap(8).children(|ui| {
            self.file_sort_controls_ui(ui, t);
            let searching = if file_pending && !self.file_loading_more[2] {
                " · 搜索中…"
            } else {
                ""
            };
            let count = result_count_label(n, self.file_meta[2], self.file_loading_more[2]);
            ui.text(format!("{count} · {:.1} ms{searching}", self.query_ms))
                .text_size(font_px(10.0))
                .text_color(t.muted)
                .w_fill()
                .text_align(cpui::Align::End)
                .truncate();
            ui.text(format!("已选 {} 个", self.file_selection.len()))
                .text_size(font_px(9.0))
                .text_color(if self.file_selection.is_empty() {
                    t.muted
                } else {
                    t.accent
                })
                .truncate();
        });
        self.invalid_file_syntax_bar(ui, &syntax_text, t);

        let selected_near_end = n > 0 && has_more && self.file_view_selected + 6 >= n;
        ui.row().w_fill().h_fill().gap(10).children(|ui| {
            self.file_kind_sidebar_ui(ui, t, false);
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
                    if file_pending {
                        ui.text("正在搜索文件…")
                            .text_size(font_px(12.0))
                            .text_color(t.text);
                        ui.text("正在检索本地文件索引…")
                            .text_size(font_px(9.0))
                            .text_color(t.muted);
                    } else {
                        ui.text("没有找到匹配的文件")
                            .text_size(font_px(12.0))
                            .text_color(t.text);
                        ui.text("试试更短的关键词，或检查搜索语法：*.pdf / size:>10M / modified:today / in:下载")
                            .text_size(font_px(9.0))
                            .text_color(t.muted);
                    }
                });
            } else {
                let list_resp = ui
                    .list(rows.len())
                    .estimated_row_height(48.0)
                    .fill()
                    .show(|ui, row_idx| match &rows[row_idx] {
                        ResultRow::Header(title) => {
                            ui.text(title.as_str())
                                .text_size(font_px(9.0))
                                .text_color(t.muted)
                                .my(3.0);
                        }
                        ResultRow::Hit(index) => {
                            let index = *index;
                            let hit = &hits[index];
                            let active = index == self.file_view_selected;
                            let selected_multi = hit_file_path(hit)
                                .is_some_and(|path| self.file_selection.contains(path));
                            ui.column().w_fill().pb(OPTION_ROW_GAP).children(|ui| {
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
                                if resp.secondary_clicked() {
                                    self.file_view_selected = index;
                                    if !selected_multi {
                                        self.file_selection.clear();
                                        self.file_anchor = index;
                                    }
                                }
                                let multi_count = if selected_multi && self.file_selection.len() > 1
                                {
                                    self.file_selection.len()
                                } else {
                                    0
                                };
                                let actions = self.actions_for_hit(hit);
                                let menu = hit_context_menu(ui, &resp, &actions, multi_count);
                                menu_open_now |= menu.open;
                                if menu.copy_multi_files {
                                    copy_multi_from_menu = true;
                                }
                                if let Some(kind) = menu.action {
                                    activate = Some((hit.clone(), kind));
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
                            });
                        }
                        ResultRow::Footer(text) => {
                            ui.row().w_fill().justify_center().py(8).children(|ui| {
                                ui.text(text.as_str())
                                    .text_size(font_px(9.0))
                                    .text_color(t.muted);
                            });
                        }
                    });
                if std::mem::take(&mut self.reset_list_scroll[2]) {
                    ui.set_scroll_offset(&list_resp, 0.0);
                } else if std::mem::take(&mut self.scroll_selected_into_view[2]) {
                    ui.scroll_to_row(&list_resp, row_index_of_hit(&rows, self.file_view_selected));
                }
                self.maybe_load_more_files(2, ui, &list_resp, selected_near_end);
                let mut action_click: Option<(Hit, ActionKind)> = None;
                let mut copy_multi = false;
                if let Some(hit) = hits.get(self.file_view_selected) {
                    t.panel(
                        ui.scroll()
                            .w(Sizing::Grow(0.55))
                            .min_w(232)
                            .max_w(340)
                            .h_fill(),
                        t.radius_md,
                    )
                    .children(|ui| {
                        ui.column().w_fill().p(12).gap(6).children(|ui| {
                            ui.text(hit.title.as_str())
                                .text_size(font_px(13.0))
                                .font_weight(t.title_weight())
                                .text_color(t.text)
                                .line_clamp(2);
                            ui.text(hit.subtitle.as_str())
                                .text_size(font_px(9.0))
                                .text_color(t.muted)
                                .truncate();
                            if let Some(path) = hit_file_path(hit) {
                                ui.text(format!("路径：{}", path.to_string_lossy()))
                                    .text_size(font_px(9.0))
                                    .text_color(t.text)
                                    .line_clamp(3);
                            }
                            ui.text(format!(
                                "类型：{}",
                                hit.tag.as_deref().unwrap_or(hit.group.label())
                            ))
                            .text_size(font_px(9.0))
                            .text_color(t.muted)
                            .truncate();
                            ui.text(format!("已选 {} 个文件", self.file_selection.len()))
                                .text_size(font_px(9.0))
                                .text_color(t.muted)
                                .truncate();
                            if !self.file_selection.is_empty()
                                && ui.button("复制已选文件").outline().small().clicked()
                            {
                                copy_multi = true;
                            }
                            ui.separator();
                            ui.text("动作")
                                .text_size(font_px(9.0))
                                .text_color(t.muted)
                                .truncate();
                            for action in self.actions_for_hit(hit) {
                                let (_, resp) = ui
                                    .row()
                                    .w_fill()
                                    .items_center()
                                    .px(8)
                                    .py(5)
                                    .rounded(t.radius_sm)
                                    .hover(|s| s.bg(option_hover_bg(t)))
                                    .children_with_response(|ui| {
                                        ui.text(action.label)
                                            .text_size(font_px(10.0))
                                            .text_color(t.text)
                                            .truncate();
                                    });
                                if resp.hovered() {
                                    ui.set_cursor(CursorIcon::Pointer);
                                }
                                if resp.clicked() {
                                    action_click = Some((hit.clone(), action.kind));
                                }
                            }
                        });
                    });
                }
                if copy_multi || copy_multi_from_menu {
                    self.copy_file_selection(ui);
                }
                if let Some((hit, kind)) = action_click {
                    activate = Some((hit, kind));
                }
            }
        });

        self.context_menu_open = menu_open_now;
        if let Some((hit, kind)) = activate {
            self.open_hit(ui, &hit, kind);
        }
    }

    pub(super) fn open_file_preview(&mut self, ui: &mut Ui<'_>, path: &std::path::Path) {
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

    pub(super) fn preview_ui(&mut self, ui: &mut Ui<'_>) {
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
                if preview_header_ui(ui, &t) {
                    close = true;
                }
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
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;
    use std::time::{Duration, Instant};

    use cpui::{Align, App, Context, FrameOutput, Offscreen, Rect, Sizing, Ui};

    use super::super::palette::{render_file_kind_sidebar, render_file_sort_controls};
    use super::super::{FILE_FILTER_LABELS, OPTION_ROW_GAP, hit_row, option_hover_bg};
    use super::preview_header_ui;
    use crate::search::finder::FileSort;
    use crate::search::launcher::{Group, Hit, Target};
    use crate::theme::{DEFAULT_THEME, at, font_px};

    struct PreviewHeaderHarness;

    impl App for PreviewHeaderHarness {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            let tokens = at(DEFAULT_THEME).tokens;
            let _ = preview_header_ui(ui, &tokens);
        }
    }

    fn step(
        ctx: &mut Context,
        target: &mut Offscreen,
        app: &mut PreviewHeaderHarness,
        now: Instant,
    ) -> FrameOutput {
        ctx.input.time = Some(now);
        ctx.frame(target, app)
    }

    #[test]
    fn preview_header_drags_without_double_click_maximize() {
        let tokens = at(DEFAULT_THEME).tokens;
        let mut target = Offscreen::new(600.0, 200.0, 1.0).unwrap();
        let mut ctx = Context::new(tokens.cpui());
        let mut app = PreviewHeaderHarness;
        let t0 = Instant::now();
        let _ = step(&mut ctx, &mut target, &mut app, t0);

        for dt in [50, 120] {
            let at = t0 + Duration::from_millis(dt);
            ctx.input.pointer = Some((40.0, 12.0));
            ctx.input.pressed = true;
            ctx.input.down = true;
            let _ = step(&mut ctx, &mut target, &mut app, at);
            ctx.input.released = true;
            ctx.input.down = false;
            let out = step(
                &mut ctx,
                &mut target,
                &mut app,
                at + Duration::from_millis(16),
            );
            assert!(!out.title_bar_double_click);
            assert_eq!(out.window_maximized, None);
        }

        let t_drag = t0 + Duration::from_millis(400);
        ctx.input.pointer = Some((40.0, 12.0));
        ctx.input.pressed = true;
        ctx.input.down = true;
        let _ = step(&mut ctx, &mut target, &mut app, t_drag);
        ctx.input.pointer = Some((60.0, 12.0));
        let drag_out = step(
            &mut ctx,
            &mut target,
            &mut app,
            t_drag + Duration::from_millis(16),
        );
        assert!(drag_out.drag_window);
    }

    fn sample_file_hits() -> Vec<Hit> {
        (0..4)
            .map(|i| Hit {
                id: format!("file:{i}"),
                group: Group::File,
                glyph: "夹".to_string(),
                icon: None,
                title: format!("pdf_project_folder_{i}"),
                subtitle: "文件夹 · 2025-12-31 00:33 · D:\\workspase\\very\\long\\nested\\path\\for\\testing"
                    .to_string(),
                tag: Some("文件夹".to_string()),
                target: Target::File {
                    path: PathBuf::from(format!(
                        "D:\\workspase\\very\\long\\nested\\path\\pdf_project_folder_{i}"
                    )),
                    is_dir: true,
                },
            })
            .collect()
    }

    struct FileLayoutHarness {
        compact: bool,
        show_detail: bool,
        file_kind: usize,
        file_sort: FileSort,
        hits: Vec<Hit>,
        content_rect: Rect,
        sort_bar_rect: Rect,
        sort_btn_right: f32,
        cat_rect: Rect,
        list_rect: Rect,
        detail_rect: Rect,
        first_row_rect: Rect,
    }

    impl FileLayoutHarness {
        fn new(compact: bool, show_detail: bool) -> Self {
            Self {
                compact,
                show_detail,
                file_kind: 0,
                file_sort: FileSort::Relevance,
                hits: sample_file_hits(),
                content_rect: Rect::default(),
                sort_bar_rect: Rect::default(),
                sort_btn_right: 0.0,
                cat_rect: Rect::default(),
                list_rect: Rect::default(),
                detail_rect: Rect::default(),
                first_row_rect: Rect::default(),
            }
        }
    }

    impl App for FileLayoutHarness {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            let t = at(DEFAULT_THEME).tokens;
            let (_, content_resp) = ui
                .column()
                .fill()
                .p(14)
                .gap(8)
                .bg(t.bg)
                .children_with_response(|ui| {
                    let (_, bar_resp) = ui
                        .row()
                        .w_fill()
                        .items_center()
                        .gap(8)
                        .children_with_response(|ui| {
                            let _ = render_file_sort_controls(&mut self.file_sort, ui, &t);
                            if self.show_detail {
                                ui.text("已加载 80 / 共 3940 个文件 · 22.6 ms")
                                    .text_size(font_px(10.0))
                                    .text_color(t.muted)
                                    .w_fill()
                                    .text_align(Align::End)
                                    .truncate();
                                let sel = ui
                                    .text("已选 0 个")
                                    .text_size(font_px(9.0))
                                    .text_color(t.muted)
                                    .truncate()
                                    .response();
                                self.sort_btn_right = sel.rect().right();
                            } else {
                                ui.spacer();
                                let open_btn =
                                    ui.button("Search Files").outline().small().response();
                                self.sort_btn_right = open_btn.rect().right();
                            }
                        });
                    self.sort_bar_rect = bar_resp.rect();

                    ui.row().w_fill().h_fill().gap(10).children(|ui| {
                        let (_, cat_wrap) = ui
                            .row()
                            .h_fill()
                            .children_with_response(|ui| {
                                let _ = render_file_kind_sidebar(
                                    &mut self.file_kind,
                                    ui,
                                    &t,
                                    self.compact,
                                );
                            });
                        self.cat_rect = cat_wrap.rect();

                        let list_resp = ui
                            .list(self.hits.len())
                            .estimated_row_height(48.0)
                            .fill()
                            .show(|ui, idx| {
                                let hit = &self.hits[idx];
                                ui.column().w_fill().pb(OPTION_ROW_GAP).children(|ui| {
                                    let row_resp =
                                        hit_row(ui, hit, idx == 0, false, &t, hit.icon.as_ref());
                                    if idx == 0 {
                                        self.first_row_rect = row_resp.rect();
                                    }
                                });
                            });
                        self.list_rect = list_resp.rect();

                        if self.show_detail {
                            let hit = &self.hits[0];
                            let (_, detail_resp) = t
                                .panel(
                                    ui.scroll()
                                        .w(Sizing::Grow(0.55))
                                        .min_w(232)
                                        .max_w(340)
                                        .h_fill(),
                                    t.radius_md,
                                )
                                .children_with_response(|ui| {
                                    ui.column().w_fill().p(12).gap(6).children(|ui| {
                                        ui.text(hit.title.as_str())
                                            .text_size(font_px(13.0))
                                            .text_color(t.text)
                                            .line_clamp(2);
                                        ui.text(hit.subtitle.as_str())
                                            .text_size(font_px(9.0))
                                            .text_color(t.muted)
                                            .truncate();
                                        let (_, act) = ui
                                            .row()
                                            .w_fill()
                                            .px(8)
                                            .py(5)
                                            .rounded(t.radius_sm)
                                            .hover(|s| s.bg(option_hover_bg(&t)))
                                            .children_with_response(|ui| {
                                                ui.text("打开")
                                                    .text_size(font_px(10.0))
                                                    .text_color(t.text)
                                                    .truncate();
                                            });
                                        let _ = act;
                                    });
                                });
                            self.detail_rect = detail_resp.rect();
                        }
                    });
                });
            self.content_rect = content_resp.rect();
        }
    }

    fn run_layout_case(
        w: f32,
        h: f32,
        text_scale: f32,
        compact: bool,
        show_detail: bool,
    ) -> FileLayoutHarness {
        let mut theme = at(DEFAULT_THEME).tokens.cpui();
        theme.text_scale = text_scale;
        let mut target = Offscreen::new(w, h, 1.0).unwrap();
        let mut ctx = Context::new(theme);
        let mut app = FileLayoutHarness::new(compact, show_detail);
        let t0 = Instant::now();
        ctx.input.time = Some(t0);
        let _ = ctx.frame(&mut target, &mut app);
        ctx.input.time = Some(t0 + Duration::from_millis(16));
        let _ = ctx.frame(&mut target, &mut app);
        app
    }

    #[test]
    fn search_files_three_column_layout_fills_width_without_blank_gap_or_wrap() {
        for &(w, h, text_scale) in &[
            (900.0, 600.0, 1.0),
            (900.0, 600.0, 1.25),
            (721.0, 600.0, 1.0), // 模拟主侧栏手动展开后剩余内容区（含 28px padding）
            (1440.0, 900.0, 1.0),
        ] {
            let app = run_layout_case(w, h, text_scale, false, true);
            let inner_right = app.content_rect.right() - 14.0;
            assert!(
                app.sort_bar_rect.h <= 42.0 * text_scale,
                "w={w} scale={text_scale} 排序栏应保持单行，实际高={}",
                app.sort_bar_rect.h
            );
            assert!(
                app.sort_btn_right <= inner_right + 1.0,
                "w={w} scale={text_scale} 排序栏右侧不应溢出: right={} > inner_right={inner_right}",
                app.sort_btn_right
            );
            assert!(
                app.cat_rect.right() <= app.list_rect.x + 0.5,
                "左分类栏应位于结果列表左侧: cat={:?}, list={:?}",
                app.cat_rect,
                app.list_rect
            );
            assert!(
                app.list_rect.right() <= app.detail_rect.x + 0.5,
                "结果列表应位于详情面板左侧: list={:?}, detail={:?}",
                app.list_rect,
                app.detail_rect
            );
            assert!(
                (inner_right - app.detail_rect.right()).abs() <= 2.0,
                "w={w} scale={text_scale} 详情面板右侧不应留白: detail_right={}, inner_right={inner_right}",
                app.detail_rect.right()
            );
            assert!(
                app.first_row_rect.right() <= app.list_rect.right() + 1.0,
                "结果行右边界不应超出列表容器: row={:?}, list={:?}",
                app.first_row_rect,
                app.list_rect
            );
            if w >= 1400.0 {
                assert!(
                    app.list_rect.w > 800.0 && app.detail_rect.w <= 341.0,
                    "宽屏下列表应弹性撑满且详情栏受最大宽度约束: list_w={}, detail_w={}",
                    app.list_rect.w,
                    app.detail_rect.w
                );
            }
        }
    }

    #[test]
    fn inline_and_palette_file_layout_never_wraps_or_clips_controls() {
        for &(w, h, compact, text_scale) in &[
            (900.0, 600.0, false, 1.0),
            (721.0, 600.0, false, 1.25),
            (726.0, 456.0, true, 1.0),
            (726.0, 456.0, true, 1.2),
        ] {
            let app = run_layout_case(w, h, text_scale, compact, false);
            let inner_right = app.content_rect.right() - 14.0;
            assert!(
                app.sort_bar_rect.h <= 42.0 * text_scale,
                "w={w} compact={compact} scale={text_scale} 排序条不应折行，实际高={}",
                app.sort_bar_rect.h
            );
            assert!(
                app.sort_btn_right <= inner_right + 1.0,
                "w={w} compact={compact} Search Files 按钮不应被右边界裁切: right={} > {inner_right}",
                app.sort_btn_right
            );
            assert!(
                app.cat_rect.w >= 100.0 && app.cat_rect.right() <= app.list_rect.x + 0.5,
                "w={w} compact={compact} 左侧分类栏应完整位于列表左侧: cat={:?}, list={:?}",
                app.cat_rect,
                app.list_rect
            );
            assert!(
                (inner_right - app.list_rect.right()).abs() <= 2.0,
                "w={w} compact={compact} 列表应占满分类栏右侧全部宽度: list_right={}, inner_right={inner_right}",
                app.list_rect.right()
            );
            assert!(
                app.first_row_rect.right() <= app.list_rect.right() + 1.0,
                "结果行不应向右溢出: row={:?}, list={:?}",
                app.first_row_rect,
                app.list_rect
            );
            assert_eq!(FILE_FILTER_LABELS.len(), 8);
        }
    }
}
