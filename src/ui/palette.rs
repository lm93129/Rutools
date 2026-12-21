//! 悬浮搜索条（Palette）：查询栏、上下文条、文件筛选控件、结果列表与动作执行。

use cpui::{Color, DragOut, Key, Shortcut, Ui};

use super::{
    FILE_FILTER_LABELS, PALETTE_COMPACT_H, PALETTE_EXPANDED_H, PALETTE_TOP, PALETTE_W, State, View,
    calc_paper_plugin_index, file_kind_at, hint, hit_file_path, hit_row, logo_marks,
    palette_window, place_window_at,
};
use crate::platform;
use crate::plugins::PLUGINS;
use crate::search::launcher::{ActionKind, Hit};
use crate::search::{self, filequery, finder, launcher};
use crate::store;
use crate::theme::{Tokens, font_px};

impl State {
    pub(super) fn file_controls_ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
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
        if let launcher::Target::CalcPaper { seed } = &hit.target {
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
        if let launcher::Target::Translate { text } = &hit.target {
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
        if let launcher::Target::Plugin(index) = &hit.target {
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
        let (hits, file_pending) = if empty {
            self.query_ms = 0.0;
            (std::sync::Arc::new(Vec::new()), false)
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
        let composing = !ui.input().preedit.is_empty();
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

        if composing {
            // IME 组合期间保留 Escape / 方向键 / Tab / Enter 给输入法处理，避免选词或取消被吞。
        } else if empty {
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
                && !(parsed.mode == search::Mode::Files && file_pending)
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
            if enter && n > 0 && !(parsed.mode == search::Mode::Files && file_pending) {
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
                            let empty_title = if parsed.mode == search::Mode::Files && file_pending {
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
                        let searching = if file_pending { " · 搜索中…" } else { "" };
                        ui.text(format!(
                            "{} 个结果{mode} · {:.1} ms · 唤起 {:.0} ms{note}{searching}",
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
