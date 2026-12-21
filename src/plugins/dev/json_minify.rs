//! JSON 压缩：解析后输出紧凑文本，并对比原始/压缩字节数与节省比例。

use cpui::Ui;

use crate::plugins::Page;
use crate::plugins::dev::jsonx::{MinifyReport, minify, prettify};
use crate::plugins::kit::{chip, copy_button, error, note, stat};
use crate::theme::{Tokens, font_px};

/// 页面状态。
pub struct JsonMinifyPage {
    input: String,
    report: Option<MinifyReport>,
    pretty: bool,
    error: String,
    copied: bool,
}

impl JsonMinifyPage {
    pub fn new() -> Self {
        Self {
            input: String::new(),
            report: None,
            pretty: false,
            error: String::new(),
            copied: false,
        }
    }

    /// 按当前输入重算；空输入清空结果，非法输入留下中文错误。
    pub fn rebuild(&mut self) {
        self.copied = false;
        if self.input.trim().is_empty() {
            self.report = None;
            self.error.clear();
            return;
        }
        match minify(&self.input) {
            Ok(report) => {
                self.report = Some(report);
                self.error.clear();
            }
            Err(message) => {
                self.report = None;
                self.error = message;
            }
        }
    }

    /// 当前应该输出的文本：压缩或美化。
    pub fn output(&self) -> String {
        if self.pretty {
            prettify(&self.input).unwrap_or_default()
        } else {
            self.report
                .as_ref()
                .map(|r| r.output.clone())
                .unwrap_or_default()
        }
    }

    fn ui_impl(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        ui.column().w_fill().h_fill().gap(8).children(|ui| {
            ui.row().w_fill().items_center().gap(6).children(|ui| {
                if chip(ui, t, "压缩", !self.pretty) {
                    self.pretty = false;
                    ui.request_repaint();
                }
                if chip(ui, t, "两空格美化", self.pretty) {
                    self.pretty = true;
                    ui.request_repaint();
                }
                ui.spacer();
                if ui.button("示例").ghost().small().clicked() {
                    self.input = SAMPLE.to_string();
                    self.rebuild();
                    ui.request_repaint();
                }
                if ui.button("清空").ghost().small().clicked() {
                    self.input.clear();
                    self.rebuild();
                    ui.request_repaint();
                }
            });

            ui.row().w_fill().h_fill().gap(12).children(|ui| {
                ui.column().w_fill().h_fill().gap(4).children(|ui| {
                    ui.text("原始 JSON")
                        .text_size(font_px(10.0))
                        .text_color(t.muted);
                    if ui
                        .text_input(&mut self.input)
                        .multiline(16)
                        .mono()
                        .w_fill()
                        .h_fill()
                        .placeholder("粘贴带缩进和空白的 JSON")
                        .response()
                        .changed()
                    {
                        self.rebuild();
                    }
                });

                ui.column().w_fill().h_fill().gap(4).children(|ui| {
                    ui.text(if self.pretty {
                        "美化结果"
                    } else {
                        "压缩结果"
                    })
                    .text_size(font_px(10.0))
                    .text_color(t.muted);
                    let mut output = self.output();
                    ui.text_input(&mut output)
                        .multiline(16)
                        .mono()
                        .read_only()
                        .w_fill()
                        .h_fill()
                        .placeholder("结果会显示在这里");
                });
            });

            let output = self.output();
            ui.row().w_fill().items_center().gap(10).children(|ui| {
                copy_button(ui, t, &output, &mut self.copied);
                ui.spacer();
                if let Some(report) = &self.report {
                    stat(ui, t, &report.summary());
                }
            });
            error(ui, t, &self.error);
            note(
                ui,
                t,
                "压缩只去掉空白，不改变数据；数字精度、键顺序按解析结果保留。",
            );
        });
    }
}

const SAMPLE: &str = r#"{
    "name": "rutools",
    "items": [1, 2, 3],
    "nested": { "ok": true }
}"#;

impl Default for JsonMinifyPage {
    fn default() -> Self {
        Self::new()
    }
}

impl Page for JsonMinifyPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        self.ui_impl(ui, t);
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(JsonMinifyPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minifies_sample_and_reports_savings() {
        let mut page = JsonMinifyPage::new();
        page.input = SAMPLE.to_string();
        page.rebuild();
        assert!(page.error.is_empty());
        let output = page.output();
        assert!(!output.contains('\n'));
        let report = page.report.as_ref().unwrap();
        assert!(report.output_bytes < report.original_bytes);
    }

    #[test]
    fn invalid_json_clears_output_and_sets_error() {
        let mut page = JsonMinifyPage::new();
        page.input = "{ \"a\": }".to_string();
        page.rebuild();
        assert!(page.report.is_none());
        assert!(page.output().is_empty());
        assert!(page.error.contains("JSON 解析失败"));
    }

    #[test]
    fn pretty_mode_indents_but_keeps_data() {
        let mut page = JsonMinifyPage::new();
        page.input = r#"{"a":[1,2]}"#.to_string();
        page.pretty = true;
        page.rebuild();
        let output = page.output();
        assert!(output.contains('\n'));
        assert!(output.contains("\"a\""));
    }

    #[test]
    fn empty_input_stays_quiet() {
        let mut page = JsonMinifyPage::new();
        page.input = "   ".to_string();
        page.rebuild();
        assert!(page.report.is_none());
        assert!(page.error.is_empty());
    }
}
