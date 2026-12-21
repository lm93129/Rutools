//! 翻译插件页：多无 key 源按优先级自动选源，支持自动检测、⇄ 交换、Ctrl+Enter 与预填自动翻译。

use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;

use cpui::{Key, KeyCode, Ui};

use crate::plugins::Page;
use crate::plugins::kit::{chip, error, note, stat};
use crate::plugins::text::translate::{
    self, Lang, TranslateError, TranslateRequest, TranslateSuccess, detect_lang, first_use_notice,
    resolve_target,
};
use crate::store::{Store, TranslateSettings};
use crate::theme::{Tokens, font_px};

pub fn page() -> Box<dyn Page> {
    Box::new(TranslatePage::new())
}

pub struct TranslatePage {
    input: String,
    output: String,
    from: Lang,
    to: Lang,
    error: String,
    copied: bool,
    last_success: Option<TranslateSuccess>,
    last_to: Option<Lang>,
    seq: u64,
    rx: Option<Receiver<(u64, Result<TranslateSuccess, TranslateError>)>>,
    busy: bool,
    pending_auto: bool,
}

impl TranslatePage {
    pub fn new() -> Self {
        Self {
            input: String::new(),
            output: String::new(),
            from: Lang::Auto,
            to: Lang::Auto,
            error: String::new(),
            copied: false,
            last_success: None,
            last_to: None,
            seq: 0,
            rx: None,
            busy: false,
            pending_auto: false,
        }
    }

    fn clear_result(&mut self) {
        self.output.clear();
        self.error.clear();
        self.copied = false;
        self.last_success = None;
        self.last_to = None;
    }

    fn cancel_inflight(&mut self) {
        self.seq = self.seq.wrapping_add(1);
        self.rx = None;
        self.busy = false;
    }

    fn swap_langs(&mut self) {
        if let (Some(success), Some(prev_to)) = (self.last_success.clone(), self.last_to) {
            self.input = self.output.clone();
            self.from = prev_to;
            self.to = success.detected;
        } else if let Some(detected) = detect_lang(&self.input) {
            let source = if self.from == Lang::Auto {
                detected
            } else {
                self.from
            };
            let current_target = resolve_target(source, self.to);
            self.from = current_target;
            self.to = source;
        } else {
            std::mem::swap(&mut self.from, &mut self.to);
        }
        self.cancel_inflight();
        self.clear_result();
    }

    fn start_translate(&mut self, settings: &TranslateSettings) {
        self.clear_result();
        let req = TranslateRequest {
            text: self.input.clone(),
            from: self.from,
            to: self.to,
        };
        if let Err(err) = translate::validate_request(&req) {
            self.cancel_inflight();
            self.error = err.display_zh();
            return;
        }

        self.seq = self.seq.wrapping_add(1);
        let my_seq = self.seq;
        let snapshot = settings.clone();
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let result = translate::translate(&req, &snapshot);
            let _ = tx.send((my_seq, result));
        });
        self.rx = Some(rx);
        self.busy = true;
    }

    fn poll(&mut self, ui: &mut Ui<'_>) {
        let mut received: Option<(u64, Result<TranslateSuccess, TranslateError>)> = None;
        let mut disconnected = false;
        if let Some(rx) = &self.rx {
            match rx.try_recv() {
                Ok(msg) => received = Some(msg),
                Err(TryRecvError::Empty) => {
                    ui.request_repaint_after(Duration::from_millis(80));
                }
                Err(TryRecvError::Disconnected) => {
                    disconnected = true;
                }
            }
        }
        if disconnected {
            self.rx = None;
            self.busy = false;
            self.error = "翻译线程意外退出，请重试".to_string();
            return;
        }
        if let Some((seq, result)) = received {
            self.rx = None;
            if seq != self.seq {
                // 丢弃过期响应。
                return;
            }
            self.busy = false;
            match result {
                Ok(success) => {
                    let resolved_to = resolve_target(success.detected, self.to);
                    self.output = success.text.clone();
                    self.last_success = Some(success);
                    self.last_to = Some(resolved_to);
                    self.error.clear();
                    self.copied = false;
                }
                Err(err) => {
                    self.output.clear();
                    self.last_success = None;
                    self.last_to = None;
                    self.error = err.display_zh();
                }
            }
        }
    }

    fn ui_impl(&mut self, ui: &mut Ui<'_>, t: &Tokens, mut store: Option<&mut Store>) {
        let default_settings = TranslateSettings::default();
        if self.pending_auto {
            self.pending_auto = false;
            let settings = store
                .as_deref()
                .map(|s| &s.translate)
                .unwrap_or(&default_settings);
            self.start_translate(settings);
            ui.request_repaint_after(Duration::from_millis(80));
        }
        self.poll(ui);

        let ctrl_enter = ui.input().shortcuts.iter().any(|s| {
            s.key == KeyCode::Named(Key::Enter)
                && (s.mods.ctrl || s.mods.cmd)
                && !s.mods.alt
                && !s.mods.shift
        });
        if ctrl_enter {
            ui.take_key(Key::Enter);
        }
        let mut trigger_translate = ctrl_enter && !self.busy;
        let mut dismiss_notice = false;

        let settings_snapshot = store
            .as_deref()
            .map(|s| s.translate.clone())
            .unwrap_or_default();
        // mymemory 为无 key 源，只需检查是否被禁用，避免每帧对硬盘做 secret::has_key I/O。
        let mymemory_active = !settings_snapshot.disabled.iter().any(|id| id == "mymemory");

        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            // 首次使用非阻断提示：不弹窗、不阻止直接翻译。
            if store.as_deref().is_some_and(|s| !s.translate.notice_seen) {
                t.card(
                    ui.row().w_fill().items_center().gap(10).px(12).py(8),
                    t.radius_md,
                )
                .children(|ui| {
                    ui.text(first_use_notice(&settings_snapshot))
                        .text_size(font_px(10.0))
                        .text_color(t.muted);
                    ui.spacer();
                    if ui.button("知道了").ghost().small().clicked() {
                        dismiss_notice = true;
                    }
                });
            }

            // 源语言 / 交换 / 目标语言
            ui.row().w_fill().items_center().gap(6).children(|ui| {
                ui.text("源").text_size(font_px(10.0)).text_color(t.muted);
                for lang in Lang::ALL {
                    if chip(ui, t, lang.label(), self.from == lang) && self.from != lang {
                        self.from = lang;
                        self.cancel_inflight();
                        self.clear_result();
                        ui.request_repaint();
                    }
                }
                ui.spacer();
                if ui.button("⇄").outline().small().clicked() {
                    self.swap_langs();
                    ui.request_repaint();
                }
                ui.spacer();
                ui.text("目标").text_size(font_px(10.0)).text_color(t.muted);
                for lang in Lang::ALL {
                    let label =
                        if lang == Lang::Auto && self.from == Lang::Auto && self.to == Lang::Auto {
                            "自动（反向）"
                        } else {
                            lang.label()
                        };
                    if chip(ui, t, label, self.to == lang) && self.to != lang {
                        self.to = lang;
                        self.cancel_inflight();
                        self.clear_result();
                        ui.request_repaint();
                    }
                }
            });

            // 输入框
            let input_resp = ui
                .text_input(&mut self.input)
                .multiline(5)
                .w_fill()
                .placeholder("输入 / 粘贴要翻译的文本（Ctrl+Enter 翻译）")
                .response();
            if input_resp.changed() && !ctrl_enter {
                self.cancel_inflight();
                self.clear_result();
            }

            // 操作栏
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                if ui
                    .button(if self.busy {
                        "翻译中…"
                    } else {
                        "翻译  Ctrl+Enter"
                    })
                    .primary()
                    .small()
                    .disabled(self.busy)
                    .clicked()
                {
                    trigger_translate = true;
                }
                if ui.button("清空").ghost().small().clicked() {
                    self.input.clear();
                    self.cancel_inflight();
                    self.clear_result();
                    ui.request_repaint();
                }
                ui.spacer();
                if self.busy {
                    ui.text("状态：正在翻译…")
                        .text_size(font_px(10.0))
                        .text_color(t.link);
                } else if self.from == Lang::Auto && self.to == Lang::Auto {
                    stat(ui, t, "自动方向：中文 → English，其他 → 中文");
                }
            });

            // 输出框（只读）
            ui.text_input(&mut self.output)
                .multiline(5)
                .read_only()
                .w_fill()
                .placeholder("译文");

            // 复制与来源耗时行
            ui.row().w_fill().items_center().gap(10).children(|ui| {
                if ui
                    .button("复制译文")
                    .small()
                    .disabled(self.output.is_empty())
                    .clicked()
                {
                    ui.copy_text(self.output.clone());
                    self.copied = true;
                    ui.request_repaint();
                }
                if self.copied {
                    ui.text("已复制").text_size(font_px(9.0)).text_color(t.link);
                }
                ui.spacer();
                if let Some(success) = &self.last_success {
                    stat(
                        ui,
                        t,
                        &format!(
                            "由 {} 翻译 · {} ms",
                            success.provider_name, success.elapsed_ms
                        ),
                    );
                }
            });

            error(ui, t, &self.error);
            if mymemory_active {
                note(
                    ui,
                    t,
                    "MyMemory 的提交内容会进入其翻译记忆，不要发敏感文本。",
                );
            }
        });

        if dismiss_notice && let Some(s) = store.as_deref_mut() {
            s.set_translate_notice_seen(true);
            ui.request_repaint();
        }
        if trigger_translate && !self.busy {
            let settings = store
                .as_deref()
                .map(|s| &s.translate)
                .unwrap_or(&default_settings);
            self.start_translate(settings);
            ui.request_repaint_after(Duration::from_millis(80));
        }
    }
}

impl Page for TranslatePage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        self.ui_impl(ui, t, None);
    }

    fn ui_with_store(&mut self, ui: &mut Ui<'_>, t: &Tokens, store: &mut Store) {
        self.ui_impl(ui, t, Some(store));
    }

    fn prefill(&mut self, text: &str) {
        self.input = text.to_string();
        self.from = Lang::Auto;
        self.to = Lang::Auto;
        self.cancel_inflight();
        self.clear_result();
        self.pending_auto = true;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn swap_uses_last_success_or_detected_lang() {
        let mut page = TranslatePage::new();
        page.input = "Hello".to_string();
        page.output = "你好".to_string();
        page.last_success = Some(TranslateSuccess {
            text: "你好".to_string(),
            provider_id: "edge-web",
            provider_name: "微软 Edge 网页",
            elapsed_ms: 42,
            detected: Lang::En,
        });
        page.last_to = Some(Lang::Zh);

        page.swap_langs();
        assert_eq!(page.input, "你好");
        assert_eq!(page.from, Lang::Zh);
        assert_eq!(page.to, Lang::En);
        assert!(page.output.is_empty());
        assert!(page.last_success.is_none());

        // 无成功结果时，根据输入语言与当前有效目标互换
        page.input = "こんにちは".to_string();
        page.from = Lang::Auto;
        page.to = Lang::Auto;
        page.swap_langs();
        assert_eq!(page.from, Lang::Zh);
        assert_eq!(page.to, Lang::Ja);

        // 用户显式指定源语言时，互换后目标语言应还原为用户所选的 source，而非 detect_lang 结果。
        page.input = "漢字".to_string();
        page.from = Lang::Ja;
        page.to = Lang::En;
        page.swap_langs();
        assert_eq!(page.from, Lang::En);
        assert_eq!(page.to, Lang::Ja);
    }

    #[test]
    fn prefill_resets_state_and_marks_pending_auto() {
        let mut page = TranslatePage::new();
        page.from = Lang::Ja;
        page.to = Lang::Ko;
        page.output = "old".to_string();
        page.error = "err".to_string();
        page.prefill("Selected text");
        assert_eq!(page.input, "Selected text");
        assert_eq!(page.from, Lang::Auto);
        assert_eq!(page.to, Lang::Auto);
        assert!(page.output.is_empty());
        assert!(page.error.is_empty());
        assert!(page.pending_auto);
    }
}
