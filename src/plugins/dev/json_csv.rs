//! JSON 转 CSV：对象数组转表格，表头取所有键的并集，支持分隔符与引号转义。

use cpui::Ui;

use crate::plugins::Page;
use crate::plugins::dev::jsonx::{Delimiter, parse, to_csv};
use crate::plugins::kit::{chip, copy_button, error, note, stat};
use crate::theme::{Tokens, font_px};

/// 页面状态。
pub struct JsonCsvPage {
    input: String,
    delimiter: Delimiter,
    output: String,
    rows: usize,
    columns: usize,
    error: String,
    copied: bool,
}

impl JsonCsvPage {
    pub fn new() -> Self {
        Self {
            input: String::new(),
            delimiter: Delimiter::Comma,
            output: String::new(),
            rows: 0,
            columns: 0,
            error: String::new(),
            copied: false,
        }
    }

    /// 按当前输入与分隔符重算 CSV。
    pub fn rebuild(&mut self) {
        self.copied = false;
        self.output.clear();
        self.rows = 0;
        self.columns = 0;
        if self.input.trim().is_empty() {
            self.error.clear();
            return;
        }
        let value = match parse(&self.input) {
            Ok(value) => value,
            Err(message) => {
                self.error = message;
                return;
            }
        };
        match to_csv(&value, self.delimiter.char()) {
            Ok(csv) => {
                self.rows = csv.lines().count().saturating_sub(1);
                self.columns = csv
                    .lines()
                    .next()
                    .map(|h| h.matches(self.delimiter.char()).count() + 1)
                    .unwrap_or(0);
                self.output = csv;
                self.error.clear();
            }
            Err(message) => self.error = message,
        }
    }

    fn ui_impl(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        ui.column().w_fill().h_fill().gap(8).children(|ui| {
            ui.row().w_fill().items_center().gap(6).children(|ui| {
                ui.text("分隔符")
                    .text_size(font_px(10.0))
                    .text_color(t.muted);
                for delimiter in [Delimiter::Comma, Delimiter::Semicolon, Delimiter::Tab] {
                    if chip(ui, t, delimiter.label(), self.delimiter == delimiter) {
                        self.delimiter = delimiter;
                        self.rebuild();
                        ui.request_repaint();
                    }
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
                    ui.text("对象数组")
                        .text_size(font_px(10.0))
                        .text_color(t.muted);
                    if ui
                        .text_input(&mut self.input)
                        .multiline(16)
                        .mono()
                        .w_fill()
                        .h_fill()
                        .placeholder("[{\"name\":\"a\",\"size\":1}]")
                        .response()
                        .changed()
                    {
                        self.rebuild();
                    }
                });

                ui.column().w_fill().h_fill().gap(4).children(|ui| {
                    ui.text("CSV").text_size(font_px(10.0)).text_color(t.muted);
                    ui.text_input(&mut self.output)
                        .multiline(16)
                        .mono()
                        .read_only()
                        .w_fill()
                        .h_fill()
                        .placeholder("表格会显示在这里");
                });
            });

            ui.row().w_fill().items_center().gap(10).children(|ui| {
                copy_button(ui, t, &self.output, &mut self.copied);
                ui.spacer();
                if self.rows > 0 {
                    stat(ui, t, &format!("{} 行 × {} 列", self.rows, self.columns));
                }
            });
            error(ui, t, &self.error);
            note(
                ui,
                t,
                "表头取所有对象键的并集；缺失的键留空，嵌套对象与数组按紧凑 JSON 写进单元格。",
            );
        });
    }
}

const SAMPLE: &str = r#"[
  { "name": "alpha", "size": 12, "tags": ["x", "y"] },
  { "name": "beta", "owner": "团队, 甲", "note": "含 \"引号\"" }
]"#;

impl Default for JsonCsvPage {
    fn default() -> Self {
        Self::new()
    }
}

impl Page for JsonCsvPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        self.ui_impl(ui, t);
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(JsonCsvPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_object_array_with_union_headers() {
        let mut page = JsonCsvPage::new();
        page.input = SAMPLE.to_string();
        page.rebuild();
        assert!(page.error.is_empty(), "{} ", page.error);
        assert_eq!(page.rows, 2);
        // 表头是所有对象键的并集，顺序按各对象内部键序首次出现排列。
        let header = page.output.lines().next().unwrap();
        for key in ["name", "size", "tags", "owner", "note"] {
            assert!(
                header.split(',').any(|h| h == key),
                "表头缺少 {key}：{header}"
            );
        }
        assert!(page.output.contains("\"团队, 甲\""));
    }

    #[test]
    fn rejects_non_array_input() {
        let mut page = JsonCsvPage::new();
        page.input = "{\"a\":1}".to_string();
        page.rebuild();
        assert!(page.output.is_empty());
        assert!(page.error.contains("对象数组"));
    }

    #[test]
    fn switches_delimiter() {
        let mut page = JsonCsvPage::new();
        page.input = r#"[{"a":1,"b":2}]"#.to_string();
        page.delimiter = Delimiter::Semicolon;
        page.rebuild();
        assert!(page.output.contains("a;b"));
    }
}
