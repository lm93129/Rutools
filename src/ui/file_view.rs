//! 文件大视图与轻量预览窗口：多选、筛选切换、详情面板、文本/图片预览。

use cpui::{DragOut, Key, Shortcut, Ui};

use super::preview;
use super::{
    FILE_FILTER_LABELS, OPTION_ROW_GAP, PREVIEW_SIZE, State, View, current_monitor, file_kind_at,
    hit_file_path, hit_row, palette_window, window_shell,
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
        let (hits, file_pending) = self.cached_search(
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
        if !composing {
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
                && !file_pending
                && let Some(hit) = hits.get(self.file_view_selected).cloned()
            {
                activate = Some((hit, ActionKind::Open));
            }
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
                let searching = if file_pending { " · 搜索中…" } else { "" };
                ui.text(format!("{n} 个文件 · {:.1} ms{searching}", self.query_ms))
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
            ui.row().w_fill().h_fill().gap(10).children(|ui| {
                ui.scroll().w(400).h_fill().children(|ui| {
                    ui.column().w_fill().gap(OPTION_ROW_GAP).children(|ui| {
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
    use std::time::{Duration, Instant};

    use cpui::{App, Context, FrameOutput, Offscreen, Ui};

    use super::preview_header_ui;
    use crate::theme::{DEFAULT_THEME, at};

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
}
