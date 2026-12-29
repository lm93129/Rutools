//! 工具页面通用组件：标题、说明、输入/输出面板、模式切换与一键复制。
//!
//! 纯文本类工具优先复用 [`TransformPage`]：在工具模块里写一个 `TransformSpec`
//! 和若干纯函数即可，页面布局、复制、示例与错误提示都由这里统一处理。

use cpui::{Color, Ui};

use crate::plugins::Page;
use crate::theme::{Tokens, font_px};

fn clear() -> Color {
    Color::hex(0xFFFFFF).alpha(0.0)
}

/// 顶部小节标题。
pub fn section(ui: &mut Ui<'_>, t: &Tokens, title: &str) {
    ui.text(title)
        .text_size(font_px(12.0))
        .font_weight(t.title_weight())
        .letter_spacing(t.title_tracking())
        .text_color(t.text);
}

/// 说明文字。
pub fn note(ui: &mut Ui<'_>, t: &Tokens, text: &str) {
    ui.text(text).text_size(font_px(10.0)).text_color(t.muted);
}

/// 错误提示；空串不占高度。
pub fn error(ui: &mut Ui<'_>, t: &Tokens, text: &str) {
    if text.is_empty() {
        return;
    }
    ui.text(text).text_size(font_px(10.0)).text_color(t.danger);
}

/// 状态或统计行。
pub fn stat(ui: &mut Ui<'_>, t: &Tokens, text: &str) {
    ui.text(text).text_size(font_px(9.0)).text_color(t.muted);
}

/// 胶囊式模式切换；返回是否被点击。
pub fn chip(ui: &mut Ui<'_>, t: &Tokens, label: &str, active: bool) -> bool {
    let bg = if active { t.primary } else { clear() };
    let border = if active { t.primary } else { t.line };
    let (_, resp) = ui
        .row()
        .px(10)
        .py(4)
        .rounded(999.0)
        .bg(bg)
        .border(1, border)
        .hover(|s| {
            if active {
                s.bg(t.primary_hover)
            } else {
                s.bg(t.hover)
            }
        })
        .children_with_response(|ui| {
            ui.text(label)
                .text_size(font_px(11.0))
                .text_color(if active { t.on_primary } else { t.muted });
        });
    resp.clicked()
}

/// 带标签的文本输入框；返回内容是否变化。
pub fn text_area(
    ui: &mut Ui<'_>,
    t: &Tokens,
    label: &str,
    value: &mut String,
    rows: u32,
    placeholder: &str,
) -> bool {
    let mut changed = false;
    ui.column().w_fill().gap(5).children(|ui| {
        ui.text(label).text_size(font_px(10.0)).text_color(t.muted);
        let mut input = ui.text_input(value).w_fill();
        if rows > 1 {
            input = input.multiline(rows);
        }
        if input.placeholder(placeholder).response().changed() {
            changed = true;
        }
    });
    changed
}

/// 复制按钮 + 已复制提示。
pub fn copy_button(ui: &mut Ui<'_>, t: &Tokens, value: &str, copied: &mut bool) -> bool {
    let mut clicked = false;
    ui.row().items_center().gap(8).children(|ui| {
        if ui.button("复制结果").small().clicked() {
            ui.copy_text(value.to_string());
            *copied = true;
            clicked = true;
        }
        if *copied {
            ui.text("已复制到剪贴板")
                .text_size(font_px(9.0))
                .text_color(t.link);
        }
    });
    clicked
}

/// 一种转换方向：菜单标签与纯函数。
pub struct TransformMode {
    pub label: &'static str,
    pub apply: fn(&str) -> Result<String, String>,
}

/// 通用转换页的静态描述。
pub struct TransformSpec {
    pub input_label: &'static str,
    pub output_label: &'static str,
    pub input_hint: &'static str,
    pub output_hint: &'static str,
    pub rows: u32,
    pub sample: &'static str,
    pub modes: &'static [TransformMode],
    pub note: &'static str,
}

/// 通用转换页：左侧输入、右侧只读输出，顶部切换转换方向。
pub struct TransformPage {
    pub input: String,
    pub output: String,
    pub error: String,
    pub mode: usize,
    pub copied: bool,
    spec: &'static TransformSpec,
}

impl TransformPage {
    pub fn new(spec: &'static TransformSpec) -> Self {
        Self {
            input: String::new(),
            output: String::new(),
            error: String::new(),
            mode: 0,
            copied: false,
            spec,
        }
    }

    /// 用当前输入与模式重算输出；错误写进 `error`。
    pub fn run(&mut self) {
        self.copied = false;
        if self.input.is_empty() {
            self.output.clear();
            self.error.clear();
            return;
        }
        let Some(mode) = self.spec.modes.get(self.mode) else {
            return;
        };
        match (mode.apply)(&self.input) {
            Ok(value) => {
                self.output = value;
                self.error.clear();
            }
            Err(message) => {
                self.output.clear();
                self.error = message;
            }
        }
    }

    fn ui_impl(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            ui.row().w_fill().items_center().gap(6).children(|ui| {
                for (i, mode) in self.spec.modes.iter().enumerate() {
                    if chip(ui, t, mode.label, self.mode == i) {
                        self.mode = i;
                        self.run();
                        ui.request_repaint();
                    }
                }
                ui.spacer();
                if ui.button("示例").ghost().small().clicked() {
                    self.input = self.spec.sample.to_string();
                    self.run();
                    ui.request_repaint();
                }
                if ui.button("清空").ghost().small().clicked() {
                    self.input.clear();
                    self.output.clear();
                    self.error.clear();
                    self.copied = false;
                    ui.request_repaint();
                }
            });

            let fill_height = self.spec.rows > 1;
            let body_row = ui.row().w_fill().gap(12);
            let body_row = if fill_height {
                body_row.h_fill()
            } else {
                body_row
            };
            body_row.children(|ui| {
                let in_col = ui.column().w_fill().gap(5);
                let in_col = if fill_height { in_col.h_fill() } else { in_col };
                in_col.children(|ui| {
                    ui.text(self.spec.input_label)
                        .text_size(font_px(10.0))
                        .text_color(t.muted);
                    let mut in_input = ui.text_input(&mut self.input).w_fill();
                    if fill_height {
                        in_input = in_input.multiline(self.spec.rows).h_fill();
                    }
                    if in_input
                        .placeholder(self.spec.input_hint)
                        .response()
                        .changed()
                    {
                        self.run();
                    }
                });

                let out_col = ui.column().w_fill().gap(5);
                let out_col = if fill_height {
                    out_col.h_fill()
                } else {
                    out_col
                };
                out_col.children(|ui| {
                    ui.text(self.spec.output_label)
                        .text_size(font_px(10.0))
                        .text_color(t.muted);
                    let mut out_input = ui
                        .text_input(&mut self.output)
                        .multiline(self.spec.rows)
                        .read_only()
                        .w_fill();
                    if fill_height {
                        out_input = out_input.h_fill();
                    }
                    out_input.placeholder(self.spec.output_hint);
                });
            });

            ui.row().w_fill().items_center().gap(10).children(|ui| {
                copy_button(ui, t, &self.output, &mut self.copied);
                ui.spacer();
                stat(
                    ui,
                    t,
                    &format!(
                        "输入 {} 字符 · 输出 {} 字符",
                        self.input.chars().count(),
                        self.output.chars().count()
                    ),
                );
            });
            error(ui, t, &self.error);
            if !self.spec.note.is_empty() {
                note(ui, t, self.spec.note);
            }
        });
    }
}

impl Page for TransformPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        self.ui_impl(ui, t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static MODES: [TransformMode; 1] = [TransformMode {
        label: "反转",
        apply: |input| Ok(input.chars().rev().collect()),
    }];

    static SPEC: TransformSpec = TransformSpec {
        input_label: "输入",
        output_label: "输出",
        input_hint: "输入内容",
        output_hint: "等待输入",
        rows: 6,
        sample: "abc",
        modes: &MODES,
        note: "",
    };

    #[test]
    fn transform_runs_on_mode() {
        let mut page = TransformPage::new(&SPEC);
        page.input = "abc".to_string();
        page.run();
        assert_eq!(page.output, "cba");
        assert!(page.error.is_empty());
    }

    #[test]
    fn empty_input_clears_output() {
        let mut page = TransformPage::new(&SPEC);
        page.output = "old".to_string();
        page.run();
        assert!(page.output.is_empty());
    }
}
