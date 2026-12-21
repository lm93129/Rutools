//! Slugify：中文转拼音、去重音、转小写，非字母数字统一变成分隔符。

use cpui::Ui;
use pinyin::ToPinyin;
use unicode_normalization::UnicodeNormalization;

use crate::plugins::Page;
use crate::plugins::kit::{chip, copy_button, note, text_area};
use crate::theme::{Tokens, font_px};

/// 输出模式：保留 Unicode 字母，或只留 ASCII。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mode {
    /// 拉丁字母、数字与中文拼音；其余文字保留原字符。
    Unicode,
    /// 只保留 ASCII 字母与数字，其它字符一律变成分隔符。
    Ascii,
}

impl Mode {
    pub fn label(self) -> &'static str {
        match self {
            Mode::Unicode => "保留 Unicode",
            Mode::Ascii => "仅 ASCII",
        }
    }

    pub const ALL: [Mode; 2] = [Mode::Unicode, Mode::Ascii];
}

/// 可选的几个分隔符。
pub const SEPARATORS: [char; 3] = ['-', '_', '.'];

/// 去掉拉丁字母上的重音：先分解成基字母 + 组合符，再丢掉组合符。
pub fn strip_accents(input: &str) -> String {
    input
        .nfd()
        .filter(|ch| !matches!(ch, '\u{0300}'..='\u{036F}' | '\u{1AB0}'..='\u{1AFF}' | '\u{20D0}'..='\u{20FF}'))
        .collect()
}

/// 汉字转拼音（不带声调）；非汉字原样返回。
pub fn han_to_pinyin(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch.to_pinyin() {
            Some(py) => {
                // 每个音节之间留一个空格，后续步骤会把它压成分隔符。
                if !out.is_empty() && !out.ends_with(' ') {
                    out.push(' ');
                }
                out.push_str(py.plain());
            }
            None => out.push(ch),
        }
    }
    out
}

/// 生成 slug。
///
/// 步骤：中文转拼音 → 去重音 → 小写 → 把连续的非字母数字压成分隔符 → 去掉首尾分隔符。
/// `Ascii` 模式下非 ASCII 字母也算分隔符；`Unicode` 模式保留它们。
pub fn slugify(input: &str, separator: char, mode: Mode) -> String {
    let pinyin = han_to_pinyin(input);
    let plain = strip_accents(&pinyin);
    let mut out = String::with_capacity(plain.len());
    let mut pending_separator = false;
    for ch in plain.chars() {
        let keep = match mode {
            Mode::Unicode => ch.is_alphanumeric(),
            Mode::Ascii => ch.is_ascii_alphanumeric(),
        };
        if keep {
            if pending_separator && !out.is_empty() {
                out.push(separator);
            }
            pending_separator = false;
            for lower in ch.to_lowercase() {
                out.push(lower);
            }
        } else {
            pending_separator = true;
        }
    }
    out
}

/// Slugify 页面状态。
pub struct SlugifyPage {
    input: String,
    separator: char,
    mode: Mode,
    output: String,
    copied: bool,
}

impl SlugifyPage {
    pub fn new() -> Self {
        let mut page = Self {
            input: String::new(),
            separator: '-',
            mode: Mode::Ascii,
            output: String::new(),
            copied: false,
        };
        page.run();
        page
    }

    fn run(&mut self) {
        self.copied = false;
        self.output = slugify(&self.input, self.separator, self.mode);
    }
}

impl Default for SlugifyPage {
    fn default() -> Self {
        Self::new()
    }
}

impl Page for SlugifyPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                ui.text("分隔符")
                    .text_size(font_px(10.0))
                    .text_color(t.muted);
                for separator in SEPARATORS {
                    let label = separator.to_string();
                    if chip(ui, t, &label, self.separator == separator) {
                        self.separator = separator;
                        self.run();
                        ui.request_repaint();
                    }
                }
                ui.separator();
                ui.text("字符集")
                    .text_size(font_px(10.0))
                    .text_color(t.muted);
                for mode in Mode::ALL {
                    if chip(ui, t, mode.label(), self.mode == mode) {
                        self.mode = mode;
                        self.run();
                        ui.request_repaint();
                    }
                }
                ui.spacer();
                if ui.button("示例").ghost().small().clicked() {
                    self.input = "Café 中文标题 · Rust 工具 2024".to_string();
                    self.run();
                    ui.request_repaint();
                }
                if ui.button("清空").ghost().small().clicked() {
                    self.input.clear();
                    self.output.clear();
                    self.copied = false;
                    ui.request_repaint();
                }
            });

            ui.row().w_fill().gap(12).children(|ui| {
                if text_area(ui, t, "原始标题", &mut self.input, 8, "例如 Café 中文标题") {
                    self.run();
                }
                ui.column().w_fill().gap(5).children(|ui| {
                    ui.text("Slug")
                        .text_size(font_px(10.0))
                        .text_color(t.muted);
                    let mut output = self.output.clone();
                    ui.text_input(&mut output)
                        .multiline(8)
                        .read_only()
                        .w_fill()
                        .placeholder("结果会显示在这里");
                    ui.row().items_center().gap(8).children(|ui| {
                        copy_button(ui, t, &self.output, &mut self.copied);
                        ui.spacer();
                        ui.text(format!("{} 字符", self.output.chars().count()))
                            .text_size(font_px(9.0))
                            .text_color(t.muted);
                    });
                });
            });

            note(
                ui,
                t,
                "处理顺序：汉字转拼音（无声调）→ 去掉拉丁字母重音 → 转小写 → 连续的非字母数字压成一个分隔符 → 去掉首尾分隔符。",
            );
        });
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(SlugifyPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugifies_ascii_and_accents() {
        assert_eq!(slugify("Hello World", '-', Mode::Ascii), "hello-world");
        assert_eq!(slugify("Café Déjà vu", '-', Mode::Ascii), "cafe-deja-vu");
        assert_eq!(slugify("  --a__b  ", '_', Mode::Ascii), "a_b");
    }

    #[test]
    fn turns_chinese_into_pinyin() {
        assert_eq!(slugify("中文标题", '-', Mode::Ascii), "zhong-wen-biao-ti");
        assert_eq!(slugify("Rust 工具", '_', Mode::Ascii), "rust_gong_ju");
    }

    #[test]
    fn unicode_mode_keeps_other_letters() {
        assert_eq!(slugify("Привет мир", '-', Mode::Unicode), "привет-мир");
        assert_eq!(slugify("Привет мир", '-', Mode::Ascii), "");
    }

    #[test]
    fn empty_and_symbol_only_inputs_collapse() {
        assert_eq!(slugify("", '-', Mode::Ascii), "");
        assert_eq!(slugify("!!!???", '-', Mode::Ascii), "");
        assert_eq!(strip_accents("áéíóú"), "aeiou");
        assert_eq!(han_to_pinyin("abc"), "abc");
    }
}
