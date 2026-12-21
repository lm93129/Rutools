//! 计算稿纸页面：
//! - 顶栏：DEG/RAD、撤销/重做、清空稿纸、保存状态；
//! - 主区：逐行实时求值、Enter 带入下一空行、↑↓ 切行、Ctrl+B 备注、Ctrl+C 无选区复制纯结果、Ctrl+R 确认清空；
//! - 侧栏：稿纸搜索、新建（Ctrl+N）、列表（created_at 降序）、改名、锁定/解锁、删除确认、复制为图片、清空全部、导出 MD/JSON。

use std::path::PathBuf;

use cpui::{FileDialog, FileDialogOutcome, Key, Shortcut, Ui};

use crate::plugins::Page;
use crate::plugins::kit::chip;
use crate::theme::{Tokens, font_px};

use super::engine::{LineEval, evaluate_paper};
use super::export::{default_json_filename, default_md_filename, export_json, export_markdown};
use super::image_export::render_paper_image;
use super::model::{
    CalcStore, EditOrigin, UndoStack, cleanup_blank_line_on_blur, enter_result, now_ms,
};
use super::storage::{default_path, load_from, save_to};

/// 页内二次确认类型（不使用全局 Esc 易退出的弹窗）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ConfirmKind {
    ClearCurrent,
    DeletePaper,
    ClearAll,
}

/// 单帧渲染内收集的交互动作，帧末统一应用以避免可变借用冲突。
enum RowAction {
    ChangedExpr(u64, String),
    Submitted(u64),
    LostFocusExpr(u64),
    CopyResult(String),
    StartEditRemark(u64),
    SaveRemark(u64, String),
    CancelRemark,
}

/// 计算稿纸页面状态（仅 `store` 持久化，其余为瞬态 UI 状态）。
pub struct CalcPaperPage {
    store: CalcStore,
    path: Option<PathBuf>,
    last_saved: Option<Vec<u8>>,
    backup_failed: bool,
    evals: Vec<LineEval>,
    undo: UndoStack,
    focus_key: Option<u64>,
    /// 一次性焦点请求：`(line_key, caret_to_end)`。
    focus_request: Option<(u64, bool)>,
    editing_remark: Option<u64>,
    remark_draft: String,
    focus_remark_request: bool,
    renaming: bool,
    rename_draft: String,
    focus_rename_request: bool,
    confirm: Option<ConfirmKind>,
    search_query: String,
    search_focused: bool,
    pending_seed: Option<String>,
    notice: Option<String>,
    save_error: Option<String>,
    saved_hint: bool,
}

impl CalcPaperPage {
    /// 生产构造：懒加载 `%APPDATA%\rutools\calc-papers.json`（仅调用一次，不在 `ui()` 里读盘）。
    pub fn new() -> Self {
        let now = now_ms();
        let path = default_path();
        if let Some(ref p) = path {
            let outcome = load_from(p, now);
            let mut page = Self {
                store: outcome.store,
                path,
                last_saved: outcome.last_saved,
                backup_failed: outcome.backup_failed,
                evals: Vec::new(),
                undo: UndoStack::new(),
                focus_key: None,
                focus_request: None,
                editing_remark: None,
                remark_draft: String::new(),
                focus_remark_request: false,
                renaming: false,
                rename_draft: String::new(),
                focus_rename_request: false,
                confirm: None,
                search_query: String::new(),
                search_focused: false,
                pending_seed: None,
                notice: outcome.notice,
                save_error: None,
                saved_hint: false,
            };
            page.recompute();
            if let Some(key) = page.first_line_key() {
                page.focus_key = Some(key);
                page.focus_request = Some((key, true));
            }
            page
        } else {
            let store = CalcStore::new_default(now);
            let mut page = Self {
                store,
                path: None,
                last_saved: None,
                backup_failed: false,
                evals: Vec::new(),
                undo: UndoStack::new(),
                focus_key: None,
                focus_request: None,
                editing_remark: None,
                remark_draft: String::new(),
                focus_remark_request: false,
                renaming: false,
                rename_draft: String::new(),
                focus_rename_request: false,
                confirm: None,
                search_query: String::new(),
                search_focused: false,
                pending_seed: None,
                notice: Some("未找到 APPDATA 目录，当前稿纸仅保存在内存中。".to_string()),
                save_error: None,
                saved_hint: false,
            };
            page.recompute();
            if let Some(key) = page.first_line_key() {
                page.focus_key = Some(key);
                page.focus_request = Some((key, true));
            }
            page
        }
    }

    /// 供单元测试与 Offscreen smoke test 使用：注入临时路径，绝不触碰真实 `%APPDATA%`。
    #[cfg(test)]
    pub fn with_path(path: PathBuf) -> Self {
        let now = now_ms();
        let outcome = load_from(&path, now);
        let mut page = Self {
            store: outcome.store,
            path: Some(path),
            last_saved: outcome.last_saved,
            backup_failed: outcome.backup_failed,
            evals: Vec::new(),
            undo: UndoStack::new(),
            focus_key: None,
            focus_request: None,
            editing_remark: None,
            remark_draft: String::new(),
            focus_remark_request: false,
            renaming: false,
            rename_draft: String::new(),
            focus_rename_request: false,
            confirm: None,
            search_query: String::new(),
            search_focused: false,
            pending_seed: None,
            notice: outcome.notice,
            save_error: None,
            saved_hint: false,
        };
        page.recompute();
        if let Some(key) = page.first_line_key() {
            page.focus_key = Some(key);
            page.focus_request = Some((key, false));
        }
        page
    }

    fn first_line_key(&self) -> Option<u64> {
        self.store.current_paper().and_then(|p| p.first_line_key())
    }

    fn current_locked(&self) -> bool {
        self.store.current_paper().is_some_and(|p| p.locked)
    }

    fn recompute(&mut self) {
        if let Some(paper) = self.store.current_paper() {
            self.evals = evaluate_paper(paper, self.store.degrees);
        } else {
            self.evals.clear();
        }
        self.ensure_valid_focus();
    }

    fn ensure_valid_focus(&mut self) {
        let Some(paper) = self.store.current_paper() else {
            self.focus_key = None;
            return;
        };
        if let Some(fk) = self.focus_key
            && !paper.has_line(fk)
        {
            self.focus_key = paper.first_line_key();
        }
        if self.focus_key.is_none() {
            self.focus_key = paper.first_line_key();
        }
    }

    fn persist(&mut self) {
        let Some(ref path) = self.path else {
            return;
        };
        match save_to(path, &self.store, &mut self.last_saved, self.backup_failed) {
            Ok(wrote) => {
                self.save_error = None;
                if wrote {
                    self.saved_hint = true;
                }
            }
            Err(err) => {
                self.save_error = Some(err);
                self.saved_hint = false;
            }
        }
    }

    fn start_edit_remark(&mut self, key: u64) {
        if self.current_locked() {
            return;
        }
        let existing = self
            .store
            .current_paper()
            .and_then(|p| p.lines.iter().find(|l| l.key == key))
            .map(|l| l.remark.clone())
            .unwrap_or_default();
        self.undo.break_merge();
        self.editing_remark = Some(key);
        self.remark_draft = existing;
        self.focus_remark_request = true;
    }

    fn save_remark(&mut self, key: u64, draft: String) {
        if self.current_locked() {
            self.editing_remark = None;
            return;
        }
        let trimmed = draft.trim().to_string();
        let old = self
            .store
            .current_paper()
            .and_then(|p| p.lines.iter().find(|l| l.key == key))
            .map(|l| l.remark.clone());
        let Some(old) = old else {
            self.editing_remark = None;
            return;
        };
        if old != trimmed {
            let now = now_ms();
            self.undo
                .record_before(&self.store, EditOrigin::TypingRemark(key), now);
            if let Some(paper) = self.store.current_paper_mut()
                && let Some(line) = paper.lines.iter_mut().find(|l| l.key == key)
            {
                line.remark = trimmed;
                paper.updated_at = now;
            }
            self.store.normalize_live(now);
            self.recompute();
            self.persist();
        }
        self.undo.break_merge();
        self.editing_remark = None;
        self.focus_key = Some(key);
        self.focus_request = Some((key, true));
    }

    fn apply_undo(&mut self) {
        let now = now_ms();
        if self.undo.undo(&mut self.store, now) {
            self.editing_remark = None;
            self.renaming = false;
            self.confirm = None;
            self.recompute();
            self.persist();
            if let Some(key) = self.focus_key {
                self.focus_request = Some((key, true));
            }
        }
    }

    fn apply_redo(&mut self) {
        let now = now_ms();
        if self.undo.redo(&mut self.store, now) {
            self.editing_remark = None;
            self.renaming = false;
            self.confirm = None;
            self.recompute();
            self.persist();
            if let Some(key) = self.focus_key {
                self.focus_request = Some((key, true));
            }
        }
    }

    fn move_focus_relative(&mut self, delta: isize) {
        let Some(paper) = self.store.current_paper() else {
            return;
        };
        if paper.lines.is_empty() {
            return;
        }
        let cur_idx = self
            .focus_key
            .and_then(|fk| paper.lines.iter().position(|l| l.key == fk))
            .unwrap_or(0);
        let next_idx = (cur_idx as isize + delta)
            .clamp(0, paper.lines.len().saturating_sub(1) as isize) as usize;
        let next_key = paper.lines[next_idx].key;
        if Some(next_key) != self.focus_key {
            self.undo.break_merge();
            self.focus_key = Some(next_key);
            self.focus_request = Some((next_key, true));
        }
    }

    fn new_paper_action(&mut self) {
        let now = now_ms();
        self.undo
            .record_before(&self.store, EditOrigin::Structural, now);
        self.store.new_paper(now);
        self.editing_remark = None;
        self.renaming = false;
        self.confirm = None;
        self.recompute();
        self.persist();
        if let Some(key) = self.first_line_key() {
            self.focus_key = Some(key);
            self.focus_request = Some((key, true));
        }
    }

    fn select_paper_action(&mut self, id: &str) {
        if self.store.current_paper_id.as_deref() == Some(id) {
            return;
        }
        let now = now_ms();
        self.undo
            .record_before(&self.store, EditOrigin::Structural, now);
        let target_key = self.store.select_paper(id, now);
        self.editing_remark = None;
        self.renaming = false;
        self.confirm = None;
        self.recompute();
        self.persist();
        if let Some(key) = target_key {
            self.focus_key = Some(key);
            self.focus_request = Some((key, true));
        }
    }

    fn confirm_action(&mut self, kind: ConfirmKind, ui: &mut Ui<'_>) {
        let now = now_ms();
        match kind {
            ConfirmKind::ClearCurrent => {
                if self.current_locked() {
                    ui.toast("稿纸已锁定，请先解锁后再清空");
                } else {
                    self.undo
                        .record_before(&self.store, EditOrigin::Structural, now);
                    match self.store.clear_current(now) {
                        Ok(key) => {
                            self.editing_remark = None;
                            self.recompute();
                            self.persist();
                            self.focus_key = Some(key);
                            self.focus_request = Some((key, true));
                            ui.toast("当前稿纸已清空");
                        }
                        Err(msg) => {
                            ui.toast(msg);
                        }
                    }
                }
            }
            ConfirmKind::DeletePaper => {
                self.undo
                    .record_before(&self.store, EditOrigin::Structural, now);
                let key = self.store.delete_current(now);
                self.editing_remark = None;
                self.renaming = false;
                self.recompute();
                self.persist();
                self.focus_key = Some(key);
                self.focus_request = Some((key, true));
                ui.toast("已删除稿纸");
            }
            ConfirmKind::ClearAll => {
                self.undo
                    .record_before(&self.store, EditOrigin::Structural, now);
                let key = self.store.clear_all(now);
                self.editing_remark = None;
                self.renaming = false;
                self.recompute();
                self.persist();
                self.focus_key = Some(key);
                self.focus_request = Some((key, true));
                ui.toast("已清空全部稿纸");
            }
        }
        self.confirm = None;
    }

    fn handle_file_dialogs(&mut self, ui: &mut Ui<'_>) {
        if let Some(outcome) = ui.file_dialog_outcome("calc-export-md") {
            match outcome {
                FileDialogOutcome::Chosen(paths) => {
                    if let Some(path) = paths.first()
                        && let Some(paper) = self.store.current_paper()
                    {
                        let content = export_markdown(paper, &self.evals);
                        match std::fs::write(path, content) {
                            Ok(()) => {
                                ui.toast(format!("已导出 Markdown：{}", path.display()));
                            }
                            Err(err) => {
                                ui.toast(format!("导出 Markdown 失败：{err}"));
                            }
                        }
                    }
                }
                FileDialogOutcome::Unavailable => {
                    ui.toast("系统没有可用的保存对话框");
                }
                _ => {}
            }
        }
        if let Some(outcome) = ui.file_dialog_outcome("calc-export-json") {
            match outcome {
                FileDialogOutcome::Chosen(paths) => {
                    if let Some(path) = paths.first() {
                        match export_json(&self.store, now_ms()).and_then(|json| {
                            std::fs::write(path, json).map_err(|e| format!("写入失败：{e}"))
                        }) {
                            Ok(()) => {
                                ui.toast(format!("已导出 JSON：{}", path.display()));
                            }
                            Err(err) => {
                                ui.toast(format!("导出 JSON 失败：{err}"));
                            }
                        }
                    }
                }
                FileDialogOutcome::Unavailable => {
                    ui.toast("系统没有可用的保存对话框");
                }
                _ => {}
            }
        }
    }
}

impl Default for CalcPaperPage {
    fn default() -> Self {
        Self::new()
    }
}

impl Page for CalcPaperPage {
    fn prefill(&mut self, text: &str) {
        let cleaned = text.trim();
        if !cleaned.is_empty() {
            self.pending_seed = Some(cleaned.to_string());
        }
    }

    fn blocks_escape(&self) -> bool {
        self.confirm.is_some() || self.renaming || self.editing_remark.is_some()
    }

    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        // 1. 消费来自主搜索的一次性数字 seed
        if let Some(seed) = self.pending_seed.take() {
            let now = now_ms();
            self.undo
                .record_before(&self.store, EditOrigin::Structural, now);
            if let Some(key) = self.store.apply_prefill(&seed, now) {
                self.recompute();
                self.persist();
                self.focus_key = Some(key);
                self.focus_request = Some((key, true));
                self.editing_remark = None;
                self.renaming = false;
                self.confirm = None;
            }
        }

        // 2. 处理导出文件对话框回调
        self.handle_file_dialogs(ui);

        // 3. 页内 Esc：关闭确认条 / 改名 / 备注编辑
        if self.blocks_escape() && ui.take_key(Key::Escape) {
            if self.confirm.is_some() {
                self.confirm = None;
            } else if self.renaming {
                self.renaming = false;
            } else if let Some(key) = self.editing_remark.take() {
                self.focus_key = Some(key);
                self.focus_request = Some((key, true));
            }
            ui.request_repaint();
        }

        // 4. 页面级快捷键（Ctrl+N / Ctrl+R / Ctrl+B，不在 KeySet::EDITING 中）
        if ui.shortcut_pressed(Shortcut::command('n')) {
            self.new_paper_action();
            ui.request_repaint();
        }
        if ui.shortcut_pressed(Shortcut::command('r'))
            && !self.current_locked()
            && !self.renaming
            && !self.search_focused
        {
            self.confirm = Some(ConfirmKind::ClearCurrent);
            ui.request_repaint();
        }
        if ui.shortcut_pressed(Shortcut::command('b'))
            && !self.current_locked()
            && !self.renaming
            && !self.search_focused
            && self.confirm.is_none()
            && let Some(key) = self.focus_key
        {
            if self.editing_remark == Some(key) {
                let draft = self.remark_draft.clone();
                self.save_remark(key, draft);
            } else {
                self.start_edit_remark(key);
            }
            ui.request_repaint();
        }

        // 5. ↑/↓ 切行：仅在表达式输入态、无 IME 组合时于控件渲染前截取
        let can_nav_lines = self.focus_key.is_some()
            && !self.renaming
            && self.editing_remark.is_none()
            && self.confirm.is_none()
            && !self.search_focused
            && ui.input().preedit.is_empty();
        if can_nav_lines {
            if ui.take_key(Key::Up) {
                self.move_focus_relative(-1);
            }
            if ui.take_key(Key::Down) {
                self.move_focus_relative(1);
            }
        }

        let locked = self.current_locked();
        let side_w = if ui.available_width() < 580.0 {
            164.0
        } else {
            204.0
        };

        let mut row_actions: Vec<RowAction> = Vec::new();
        let mut any_input_changed = false;
        let mut focused_expr_has_selection = false;
        let mut focused_expr_plain: Option<String> = None;
        let mut new_focus_key: Option<u64> = None;
        let mut remark_input_focused = false;
        let mut rename_input_focused = false;
        let mut search_input_focused = false;
        let mut select_paper_id: Option<String> = None;
        let mut do_new_paper = false;
        let mut do_toggle_lock = false;
        let mut do_start_rename = false;
        let mut do_commit_rename = false;
        let mut do_cancel_rename = false;
        let mut do_confirm_exec: Option<ConfirmKind> = None;
        let mut do_confirm_cancel = false;
        let mut do_request_confirm: Option<ConfirmKind> = None;
        let mut do_copy_image = false;
        let mut do_export_md = false;
        let mut do_export_json = false;
        let mut do_toggle_degrees: Option<bool> = None;
        let mut do_undo = false;
        let mut do_redo = false;

        let pending_focus = self.focus_request.take();
        let pending_remark_focus = std::mem::take(&mut self.focus_remark_request);
        let pending_rename_focus = std::mem::take(&mut self.focus_rename_request);

        ui.row().w_fill().h_fill().gap(10).children(|ui| {
            // ── 左侧：顶栏 + 提示/确认条 + 逐行计算区 + 底部快捷键提示 ──
            ui.column().w_fill().h_fill().gap(8).children(|ui| {
                // 顶栏
                ui.row().w_fill().items_center().gap(6).children(|ui| {
                    if chip(ui, t, "DEG", self.store.degrees) && !self.store.degrees {
                        do_toggle_degrees = Some(true);
                    }
                    if chip(ui, t, "RAD", !self.store.degrees) && self.store.degrees {
                        do_toggle_degrees = Some(false);
                    }
                    ui.vertical_separator();
                    if ui
                        .button("撤销")
                        .ghost()
                        .small()
                        .disabled(!self.undo.can_undo())
                        .clicked()
                    {
                        do_undo = true;
                    }
                    if ui
                        .button("重做")
                        .ghost()
                        .small()
                        .disabled(!self.undo.can_redo())
                        .clicked()
                    {
                        do_redo = true;
                    }
                    if ui
                        .button("清空稿纸")
                        .ghost()
                        .small()
                        .disabled(locked)
                        .clicked()
                    {
                        do_request_confirm = Some(ConfirmKind::ClearCurrent);
                    }
                    if locked {
                        ui.text("已锁定")
                            .text_size(font_px(10.0))
                            .font_weight(t.title_weight())
                            .text_color(t.primary);
                    }
                    ui.spacer();
                    if let Some(ref err) = self.save_error {
                        ui.text(format!("保存失败：{err}"))
                            .text_size(font_px(9.0))
                            .text_color(t.danger)
                            .truncate();
                    } else if self.saved_hint {
                        ui.text("已保存")
                            .text_size(font_px(9.0))
                            .text_color(t.muted);
                    }
                });

                // 非阻断损坏备份或只读提示
                if let Some(ref notice) = self.notice {
                    ui.row()
                        .w_fill()
                        .px(10)
                        .py(6)
                        .rounded(t.radius_sm)
                        .bg(t.danger.alpha(0.10))
                        .border(1.0, t.danger.alpha(0.35))
                        .children(|ui| {
                            ui.text(notice.as_str())
                                .text_size(font_px(10.0))
                                .text_color(t.danger)
                                .w_fill();
                        });
                }

                // 页内确认条（不依赖全局 Esc 易退出的 alert_dialog）
                if let Some(kind) = self.confirm {
                    let (title, desc, btn_label) = match kind {
                        ConfirmKind::ClearCurrent => (
                            "清空当前稿纸？",
                            "本张稿纸的算式、结果与备注都会被清除，此操作无法撤销。",
                            "清空",
                        ),
                        ConfirmKind::DeletePaper => (
                            "删除这张稿纸？",
                            "删除后此稿纸的内容将从列表中移除，此操作无法撤销。",
                            "删除",
                        ),
                        ConfirmKind::ClearAll => (
                            "清空全部稿纸？",
                            "包括已锁定的稿纸在内的全部记录都会被清除，此操作无法撤销。",
                            "清空全部",
                        ),
                    };
                    ui.row()
                        .w_fill()
                        .items_center()
                        .gap(10)
                        .px(12)
                        .py(8)
                        .rounded(t.radius_md)
                        .bg(t.danger.alpha(0.09))
                        .border(1.0, t.danger.alpha(0.35))
                        .children(|ui| {
                            ui.column().w_fill().gap(2).children(|ui| {
                                ui.text(title)
                                    .text_size(font_px(11.0))
                                    .font_weight(t.title_weight())
                                    .text_color(t.danger);
                                ui.text(desc)
                                    .text_size(font_px(9.0))
                                    .text_color(t.muted);
                            });
                            if ui.button("取消").ghost().small().clicked() {
                                do_confirm_cancel = true;
                            }
                            if ui.button(btn_label).danger().small().clicked() {
                                do_confirm_exec = Some(kind);
                            }
                        });
                }

                // 逐行计算区
                let line_snapshot: Vec<(u64, String, String, LineEval)> = self
                    .store
                    .current_paper()
                    .map(|p| {
                        p.lines
                            .iter()
                            .enumerate()
                            .map(|(i, l)| {
                                let ev = self.evals.get(i).cloned().unwrap_or(LineEval::Empty);
                                (l.key, l.expression.clone(), l.remark.clone(), ev)
                            })
                            .collect()
                    })
                    .unwrap_or_default();

                ui.scroll().w_fill().h_fill().children(|ui| {
                    ui.column().w_fill().gap(6).children(|ui| {
                        for (key, mut expr_val, remark_val, eval) in line_snapshot {
                            let is_focused_row = self.focus_key == Some(key);
                            let is_editing_remark = self.editing_remark == Some(key);
                            let row_bg = if is_focused_row {
                                t.primary.alpha(0.10)
                            } else {
                                t.glass_strong
                            };
                            let row_border = if is_focused_row {
                                t.primary.alpha(0.45)
                            } else {
                                t.glass_border
                            };

                            ui.key(key, |ui| {
                                ui.column()
                                    .w_fill()
                                    .px(10)
                                    .py(8)
                                    .rounded(t.radius_md)
                                    .bg(row_bg)
                                    .border(1.0, row_border)
                                    .gap(4)
                                    .children(|ui| {
                                        ui.row().w_fill().items_center().gap(10).children(|ui| {
                                            let mut input = ui
                                                .text_input(&mut expr_val)
                                                .mono()
                                                .placeholder("输入算式，如 55+888+999 或 单价 := 55")
                                                .w_fill();
                                            if locked {
                                                input = input.read_only();
                                            }
                                            let resp = input.response();
                                            if pending_focus
                                                .is_some_and(|(req_key, _)| req_key == key)
                                            {
                                                ui.focus(&resp);
                                                ui.scroll_into_view(&resp);
                                                if pending_focus.is_some_and(|(_, to_end)| to_end) {
                                                    let len = expr_val.len();
                                                    ui.select_text(&resp, len..len);
                                                }
                                            }
                                            if resp.focused() {
                                                new_focus_key = Some(key);
                                                focused_expr_has_selection = ui
                                                    .text_selection(&resp)
                                                    .is_some_and(|s| !s.range().is_empty());
                                                focused_expr_plain =
                                                    eval.plain().map(str::to_string);
                                            }
                                            if !locked && resp.changed() {
                                                any_input_changed = true;
                                                row_actions
                                                    .push(RowAction::ChangedExpr(key, expr_val));
                                            }
                                            if !locked && resp.submitted() {
                                                row_actions.push(RowAction::Submitted(key));
                                            }
                                            if !locked && resp.lost_focus() {
                                                row_actions.push(RowAction::LostFocusExpr(key));
                                            }

                                            // 右对齐结果区（点击复制无逗号 plain）
                                            match &eval {
                                                LineEval::Value(v) => {
                                                    let (_, res_resp) = ui
                                                        .row()
                                                        .px(6)
                                                        .py(2)
                                                        .rounded(t.radius_sm)
                                                        .hover(|s| s.bg(t.hover))
                                                        .children_with_response(|ui| {
                                                            ui.text(v.display.as_str())
                                                                .mono()
                                                                .text_size(font_px(15.0))
                                                                .font_weight(t.title_weight())
                                                                .text_color(t.primary)
                                                                .truncate();
                                                        });
                                                    if res_resp.hovered() {
                                                        ui.set_cursor(cpui::CursorIcon::Pointer);
                                                        ui.tooltip(
                                                            &res_resp,
                                                            format!("点击复制：{}", v.display),
                                                        );
                                                    }
                                                    if res_resp.clicked() {
                                                        row_actions.push(RowAction::CopyResult(
                                                            v.plain.clone(),
                                                        ));
                                                    }
                                                }
                                                LineEval::Error(msg) => {
                                                    ui.text(msg.as_str())
                                                        .text_size(font_px(10.0))
                                                        .text_color(t.danger)
                                                        .truncate();
                                                }
                                                LineEval::Empty => {
                                                    ui.text("—")
                                                        .text_size(font_px(12.0))
                                                        .text_color(t.muted);
                                                }
                                            }
                                        });

                                        // 备注显示与编辑态
                                        if is_editing_remark && !locked {
                                            ui.row().w_fill().items_center().gap(6).children(
                                                |ui| {
                                                    ui.text("备注")
                                                        .text_size(font_px(9.0))
                                                        .text_color(t.muted);
                                                    let rem_resp = ui
                                                        .text_input(&mut self.remark_draft)
                                                        .small()
                                                        .placeholder("输入备注，Enter 保存")
                                                        .w_fill()
                                                        .response();
                                                    if pending_remark_focus {
                                                        ui.focus(&rem_resp);
                                                    }
                                                    if rem_resp.focused() {
                                                        remark_input_focused = true;
                                                    }
                                                    if rem_resp.submitted()
                                                        || (rem_resp.lost_focus()
                                                            && !pending_remark_focus)
                                                    {
                                                        row_actions.push(RowAction::SaveRemark(
                                                            key,
                                                            self.remark_draft.clone(),
                                                        ));
                                                    }
                                                    if ui.button("取消").ghost().small().clicked() {
                                                        row_actions.push(RowAction::CancelRemark);
                                                    }
                                                },
                                            );
                                        } else if !remark_val.trim().is_empty() {
                                            ui.row().w_fill().items_center().gap(6).children(
                                                |ui| {
                                                    let (_, r) = ui
                                                        .row()
                                                        .px(6)
                                                        .py(1)
                                                        .rounded(t.radius_sm)
                                                        .bg(t.hover)
                                                        .children_with_response(|ui| {
                                                            ui.text(format!(
                                                                "备注：{}",
                                                                remark_val.trim()
                                                            ))
                                                            .text_size(font_px(9.0))
                                                            .text_color(t.muted)
                                                            .truncate();
                                                        });
                                                    if !locked && r.clicked() {
                                                        row_actions.push(
                                                            RowAction::StartEditRemark(key),
                                                        );
                                                    }
                                                },
                                            );
                                        } else if !locked && is_focused_row {
                                            ui.row().w_fill().children(|ui| {
                                                if ui
                                                    .button("+ 备注")
                                                    .ghost()
                                                    .small()
                                                    .clicked()
                                                {
                                                    row_actions
                                                        .push(RowAction::StartEditRemark(key));
                                                }
                                            });
                                        }
                                    });
                            });
                        }
                    });
                });

                // 底部提示栏
                ui.text("提示：Enter 带入下一行 · ↑↓ 切行 · Ctrl+B 备注 · Ctrl+C 复制结果 · Ctrl+N 新稿纸 · Ctrl+R 清空 · 变量用 := 定义")
                    .text_size(font_px(9.0))
                    .text_color(t.muted)
                    .truncate();
            });

            ui.vertical_separator();

            // ── 右侧：多稿纸侧栏（搜索 / 新建 / 列表 / 操作按钮） ──
            ui.column().w(side_w).h_fill().gap(8).children(|ui| {
                // 搜索框
                let search_resp = ui
                    .text_input(&mut self.search_query)
                    .small()
                    .placeholder("搜索稿纸…")
                    .clearable()
                    .w_fill()
                    .response();
                if search_resp.focused() {
                    search_input_focused = true;
                }

                // 新建按钮
                if ui.button("＋ 新稿纸").primary().small().w_fill().clicked() {
                    do_new_paper = true;
                }

                // 当前稿纸改名页内输入条
                if self.renaming {
                    ui.column()
                        .w_fill()
                        .p(6)
                        .gap(4)
                        .rounded(t.radius_sm)
                        .bg(t.surface)
                        .border(1.0, t.primary.alpha(0.45))
                        .children(|ui| {
                            let rn_resp = ui
                                .text_input(&mut self.rename_draft)
                                .small()
                                .placeholder("输入新名称")
                                .w_fill()
                                .response();
                            if pending_rename_focus {
                                ui.focus(&rn_resp);
                            }
                            if rn_resp.focused() {
                                rename_input_focused = true;
                            }
                            if rn_resp.submitted() {
                                do_commit_rename = true;
                            }
                            ui.row().w_fill().gap(4).children(|ui| {
                                if ui.button("取消").ghost().small().w_fill().clicked() {
                                    do_cancel_rename = true;
                                }
                                if ui.button("保存").primary().small().w_fill().clicked() {
                                    do_commit_rename = true;
                                }
                            });
                        });
                }

                // 稿纸列表
                let indices = self.store.filter_paper_indices(&self.search_query);
                let items: Vec<(String, String, bool, bool)> = indices
                    .into_iter()
                    .map(|idx| {
                        let p = &self.store.papers[idx];
                        let active =
                            self.store.current_paper_id.as_deref() == Some(p.id.as_str());
                        (p.id.clone(), p.label.clone(), p.locked, active)
                    })
                    .collect();

                ui.scroll().w_fill().h_fill().children(|ui| {
                    ui.column().w_fill().gap(4).children(|ui| {
                        if items.is_empty() {
                            ui.text("没有匹配的稿纸")
                                .text_size(font_px(10.0))
                                .text_color(t.muted);
                        } else {
                            for (id, label, is_locked, active) in items {
                                let bg = if active {
                                    t.primary.alpha(0.14)
                                } else {
                                    t.glass_strong
                                };
                                let border = if active {
                                    t.primary.alpha(0.45)
                                } else {
                                    t.glass_border
                                };
                                ui.key(id.as_str(), |ui| {
                                    let (_, row_resp) = ui
                                        .row()
                                        .w_fill()
                                        .items_center()
                                        .gap(4)
                                        .px(8)
                                        .py(6)
                                        .rounded(t.radius_sm)
                                        .bg(bg)
                                        .border(1.0, border)
                                        .hover(|s| s.bg(t.hover))
                                        .children_with_response(|ui| {
                                            ui.text(label)
                                                .text_size(font_px(10.0))
                                                .text_color(if active { t.primary } else { t.text })
                                                .w_fill()
                                                .truncate();
                                            if is_locked {
                                                ui.text("锁")
                                                    .text_size(font_px(9.0))
                                                    .text_color(t.muted);
                                            }
                                        });
                                    if row_resp.clicked() {
                                        select_paper_id = Some(id.clone());
                                    }
                                });
                            }
                        }
                    });
                });

                ui.separator();

                // 操作按钮区（两排，避免拥挤）
                ui.column().w_fill().gap(4).children(|ui| {
                    ui.row().w_fill().gap(4).children(|ui| {
                        if ui.button("改名").outline().small().w_fill().clicked() {
                            do_start_rename = true;
                        }
                        let lock_label = if locked { "解锁" } else { "锁定" };
                        if ui.button(lock_label).outline().small().w_fill().clicked() {
                            do_toggle_lock = true;
                        }
                        if ui.button("删除").outline().small().w_fill().clicked() {
                            do_request_confirm = Some(ConfirmKind::DeletePaper);
                        }
                    });
                    ui.row().w_fill().gap(4).children(|ui| {
                        if ui.button("复制图片").outline().small().w_fill().clicked() {
                            do_copy_image = true;
                        }
                        if ui.button("清空全部").ghost().small().w_fill().clicked() {
                            do_request_confirm = Some(ConfirmKind::ClearAll);
                        }
                    });
                    ui.row().w_fill().gap(4).children(|ui| {
                        if ui.button("导出 MD").ghost().small().w_fill().clicked() {
                            do_export_md = true;
                        }
                        if ui.button("导出 JSON").ghost().small().w_fill().clicked() {
                            do_export_json = true;
                        }
                    });
                });
            });
        });

        // 6. 应用本帧收集的状态更新
        self.search_focused = search_input_focused;
        if let Some(fk) = new_focus_key {
            self.focus_key = Some(fk);
        }

        let opening_remark_for: Option<u64> = row_actions.iter().find_map(|a| match a {
            RowAction::StartEditRemark(k) => Some(*k),
            _ => None,
        });

        for action in row_actions {
            match action {
                RowAction::ChangedExpr(key, text) => {
                    let now = now_ms();
                    self.undo
                        .record_before(&self.store, EditOrigin::TypingLine(key), now);
                    if let Some(paper) = self.store.current_paper_mut()
                        && let Some(line) = paper.lines.iter_mut().find(|l| l.key == key)
                    {
                        line.expression = text;
                        paper.updated_at = now;
                    }
                    self.store.normalize_live(now);
                    self.recompute();
                    self.persist();
                    ui.request_repaint();
                }
                RowAction::Submitted(key) => {
                    let now = now_ms();
                    let plain = self
                        .store
                        .current_paper()
                        .and_then(|p| p.lines.iter().position(|l| l.key == key))
                        .and_then(|idx| self.evals.get(idx))
                        .and_then(LineEval::plain)
                        .map(str::to_string);
                    let snapshot_before = self.store.clone();
                    let mut next_key = self.store.next_line_key;
                    let result = self.store.current_paper_mut().and_then(|paper| {
                        enter_result(paper, key, plain.as_deref(), &mut next_key, now)
                    });
                    self.store.next_line_key = next_key;
                    if let Some((target_key, wrote)) = result {
                        if wrote {
                            self.undo
                                .record_before(&snapshot_before, EditOrigin::Structural, now);
                            self.store.normalize_live(now);
                            self.recompute();
                            self.persist();
                        } else {
                            self.undo.break_merge();
                        }
                        self.focus_key = Some(target_key);
                        self.focus_request = Some((target_key, true));
                        ui.request_repaint();
                    }
                }
                RowAction::LostFocusExpr(key) => {
                    // 切到该行备注编辑时不删空白表达式行。
                    if self.editing_remark == Some(key) || opening_remark_for == Some(key) {
                        continue;
                    }
                    self.undo.break_merge();
                    let now = now_ms();
                    let removed_next = self
                        .store
                        .current_paper_mut()
                        .and_then(|p| cleanup_blank_line_on_blur(p, key, now));
                    if let Some(next_key) = removed_next {
                        self.store.normalize_live(now);
                        self.recompute();
                        self.persist();
                        if self.focus_key == Some(key) {
                            self.focus_key = Some(next_key);
                        }
                        ui.request_repaint();
                    }
                }
                RowAction::CopyResult(plain) => {
                    ui.copy_text(plain);
                    ui.toast("计算结果已复制");
                }
                RowAction::StartEditRemark(key) => {
                    self.start_edit_remark(key);
                    ui.request_repaint();
                }
                RowAction::SaveRemark(key, draft) => {
                    self.save_remark(key, draft);
                    ui.request_repaint();
                }
                RowAction::CancelRemark => {
                    self.editing_remark = None;
                    ui.request_repaint();
                }
            }
        }

        // Ctrl+C：无文本选区且不在备注/改名/搜索输入框中时，复制当前聚焦行的 plain 结果（点击行卡片后同样可用）
        let in_other_input = remark_input_focused || rename_input_focused || search_input_focused;
        let copy_plain = focused_expr_plain.or_else(|| {
            let fk = self.focus_key?;
            let idx = self
                .store
                .current_paper()?
                .lines
                .iter()
                .position(|l| l.key == fk)?;
            self.evals.get(idx)?.plain().map(str::to_string)
        });
        if !in_other_input
            && !focused_expr_has_selection
            && let Some(plain) = copy_plain
            && ui.take_key(Key::Copy)
        {
            ui.copy_text(plain);
            ui.toast("计算结果已复制");
        }

        // Ctrl+Z / Ctrl+Shift+Z / Ctrl+Y：仅在本帧没有输入框自己改动时处理页面级快照撤销
        if !any_input_changed && !in_other_input {
            if ui.take_key(Key::Undo) {
                do_undo = true;
            } else if ui.take_key(Key::Redo) {
                do_redo = true;
            }
        }

        if let Some(deg) = do_toggle_degrees {
            self.store.degrees = deg;
            self.recompute();
            self.persist();
            ui.request_repaint();
        }
        if do_undo {
            self.apply_undo();
            ui.request_repaint();
        }
        if do_redo {
            self.apply_redo();
            ui.request_repaint();
        }
        if do_new_paper {
            self.new_paper_action();
            ui.request_repaint();
        }
        if let Some(id) = select_paper_id {
            self.select_paper_action(&id);
            ui.request_repaint();
        }
        if do_start_rename {
            self.rename_draft = self
                .store
                .current_paper()
                .map(|p| p.label.clone())
                .unwrap_or_default();
            self.renaming = true;
            self.focus_rename_request = true;
            ui.request_repaint();
        }
        if do_cancel_rename {
            self.renaming = false;
            ui.request_repaint();
        }
        if do_commit_rename {
            let now = now_ms();
            let draft = self.rename_draft.clone();
            let snapshot = self.store.clone();
            match self.store.rename_current(&draft, now) {
                Ok(()) => {
                    self.undo
                        .record_before(&snapshot, EditOrigin::Structural, now);
                    self.renaming = false;
                    self.persist();
                    ui.toast("已更新稿纸名称");
                }
                Err(msg) => {
                    ui.toast(msg);
                }
            }
            ui.request_repaint();
        }
        if do_toggle_lock {
            let now = now_ms();
            let snapshot = self.store.clone();
            match self.store.toggle_lock_current(now) {
                Ok(now_locked) => {
                    self.undo
                        .record_before(&snapshot, EditOrigin::Structural, now);
                    self.editing_remark = None;
                    self.recompute();
                    self.persist();
                    ui.toast(if now_locked {
                        "已锁定稿纸"
                    } else {
                        "已解锁稿纸"
                    });
                }
                Err(msg) => {
                    ui.toast(msg);
                }
            }
            ui.request_repaint();
        }
        if let Some(kind) = do_request_confirm {
            self.confirm = Some(kind);
            ui.request_repaint();
        }
        if do_confirm_cancel {
            self.confirm = None;
            ui.request_repaint();
        }
        if let Some(kind) = do_confirm_exec {
            self.confirm_action(kind, ui);
            ui.request_repaint();
        }
        if do_copy_image {
            if let Some(paper) = self.store.current_paper() {
                match render_paper_image(paper, &self.evals, t) {
                    Ok(image) => {
                        ui.copy_image(image);
                        ui.toast("图片已复制");
                    }
                    Err(msg) => {
                        ui.toast(msg);
                    }
                }
            } else {
                ui.toast("当前稿纸没有内容");
            }
        }
        if do_export_md {
            ui.show_file_dialog(
                "calc-export-md",
                FileDialog::save_file()
                    .title("导出当前稿纸为 Markdown")
                    .file_name(default_md_filename(now_ms())),
            );
        }
        if do_export_json {
            ui.show_file_dialog(
                "calc-export-json",
                FileDialog::save_file()
                    .title("导出全部稿纸为 JSON")
                    .file_name(default_json_filename(now_ms())),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cpui::{App, Context, Offscreen};

    struct Host {
        page: CalcPaperPage,
        tokens: Tokens,
    }

    impl App for Host {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            ui.column().w_fill().h_fill().p(14).children(|ui| {
                self.page.ui(ui, &self.tokens);
            });
        }
    }

    #[test]
    fn renders_cleanly_across_all_themes_and_states() {
        let dir =
            std::env::temp_dir().join(format!("rutools-calc-page-smoke-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("calc-papers.json");

        for theme in &crate::theme::THEMES {
            let mut page = CalcPaperPage::with_path(path.clone());
            page.prefill("1234");
            let mut host = Host {
                page,
                tokens: theme.tokens,
            };
            let mut target = Offscreen::new(900.0, 600.0, 1.0).unwrap();
            let mut ctx = Context::new(theme.tokens.cpui());
            ctx.frame(&mut target, &mut host);

            // 再测带有变量、错误、备注、确认条与搜索词的状态。
            let now = now_ms();
            let paper = host.page.store.current_paper_mut().unwrap();
            paper.lines[0].expression = "单价 := 55".to_string();
            paper.lines[0].remark = "含税".to_string();
            paper.lines.push(super::super::model::CalcLine {
                key: 99,
                expression: "1/0".to_string(),
                remark: String::new(),
            });
            host.page.store.normalize_live(now);
            host.page.recompute();
            host.page.confirm = Some(ConfirmKind::ClearCurrent);
            host.page.search_query = "单价".to_string();
            ctx.frame(&mut target, &mut host);
            assert!(host.page.blocks_escape());
        }

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn prefill_is_consumed_only_once_across_frames() {
        let dir =
            std::env::temp_dir().join(format!("rutools-calc-page-prefill-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("calc-papers.json");

        let mut page = CalcPaperPage::with_path(path);
        page.prefill("1234");
        let tokens = crate::theme::THEMES[0].tokens;
        let mut host = Host { page, tokens };
        let mut target = Offscreen::new(900.0, 600.0, 1.0).unwrap();
        let mut ctx = Context::new(tokens.cpui());

        ctx.frame(&mut target, &mut host);
        ctx.frame(&mut target, &mut host);

        let exprs: Vec<&str> = host
            .page
            .store
            .current_paper()
            .unwrap()
            .lines
            .iter()
            .map(|l| l.expression.as_str())
            .collect();
        assert_eq!(exprs, vec!["1234", ""]);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
