//! Numeronym（数字缩写）生成器：国际化的 i18n 式缩写。
//!
//! 规则：单词长度超过 3 时，取首字母 + 中间字母个数 + 末字母；短词保持原样。
//! 多词与标点按原样保留，只改每个由字母或数字组成的词。

use cpui::Ui;

use crate::plugins::Page;
use crate::plugins::kit::{copy_button, note, stat};
use crate::theme::{Tokens, font_px};

/// 单个词的 numeronym：长度 ≤ 3 时不变，否则首字母 + 中间字符数 + 末字母。
pub fn numeronym(word: &str) -> String {
    let chars: Vec<char> = word.chars().collect();
    if chars.len() <= 3 {
        return word.to_string();
    }
    format!("{}{}{}", chars[0], chars.len() - 2, chars[chars.len() - 1])
}

/// 把整段文字里的每个词都换成 numeronym，标点与空白原样保留。
pub fn numeronymize(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut word = String::new();
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            word.push(ch);
        } else {
            if !word.is_empty() {
                out.push_str(&numeronym(&word));
                word.clear();
            }
            out.push(ch);
        }
    }
    if !word.is_empty() {
        out.push_str(&numeronym(&word));
    }
    out
}

/// 拆出所有被转换过的词，用于界面上的逐词对照：原词 → numeronym。
pub fn pairs(text: &str) -> Vec<(String, String)> {
    let mut result = Vec::new();
    let mut word = String::new();
    for ch in text.chars() {
        if ch.is_alphanumeric() {
            word.push(ch);
        } else if !word.is_empty() {
            if word.chars().count() > 3 {
                result.push((word.clone(), numeronym(&word)));
            }
            word.clear();
        }
    }
    if !word.is_empty() && word.chars().count() > 3 {
        result.push((word.clone(), numeronym(&word)));
    }
    result
}

/// 页面状态。
pub struct NumeronymPage {
    input: String,
    output: String,
    copied: bool,
}

impl NumeronymPage {
    /// 新建空页面。
    pub fn new() -> Self {
        Self {
            input: String::new(),
            output: String::new(),
            copied: false,
        }
    }

    fn refresh(&mut self) {
        self.output = numeronymize(&self.input);
        self.copied = false;
    }

    fn ui_impl(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        let mut changed = false;
        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            ui.column().w_fill().gap(4).children(|ui| {
                ui.text("输入单词或句子")
                    .text_size(font_px(10.0))
                    .text_color(t.muted);
                if ui
                    .text_input(&mut self.input)
                    .multiline(3)
                    .w_fill()
                    .placeholder("例如 internationalization 或 World Wide Web")
                    .response()
                    .changed()
                {
                    changed = true;
                }
            });

            ui.column().w_fill().gap(4).children(|ui| {
                ui.text("numeronym 结果")
                    .text_size(font_px(10.0))
                    .text_color(t.muted);
                ui.text_input(&mut self.output)
                    .multiline(3)
                    .read_only()
                    .w_fill()
                    .placeholder("结果会显示在这里");
            });

            ui.row().w_fill().items_center().gap(10).children(|ui| {
                copy_button(ui, t, &self.output, &mut self.copied);
                ui.spacer();
                stat(
                    ui,
                    t,
                    &format!("{} 个词已缩写", pairs(&self.input).len()),
                );
            });

            if !self.input.is_empty() {
                let rows = pairs(&self.input);
                if rows.is_empty() {
                    note(ui, t, "输入里的词都不超过 3 个字符，没有可以缩写的内容。");
                } else {
                    ui.scroll().w_fill().h_fill().children(|ui| {
                        ui.column().w_fill().gap(3).children(|ui| {
                            for (word, short) in rows {
                                ui.row().items_center().gap(8).children(|ui| {
                                    ui.text(word)
                                        .text_size(font_px(10.0))
                                        .text_color(t.muted)
                                        .w(240.0)
                                        .truncate();
                                    ui.text("→")
                                        .text_size(font_px(10.0))
                                        .text_color(t.muted);
                                    ui.text(short)
                                        .text_size(font_px(11.0))
                                        .text_color(t.text)
                                        .font_weight(t.title_weight());
                                });
                            }
                        });
                    });
                }
            }

            note(
                ui,
                t,
                "规则：首字母 + 中间字母个数 + 末字母（internationalization → i18n）。反向还原需要词典，本工具不做。",
            );
        });

        if changed {
            self.refresh();
            ui.request_repaint();
        }
    }
}

impl Page for NumeronymPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        self.ui_impl(ui, t);
    }
}

/// 页面工厂。
pub fn page() -> Box<dyn Page> {
    Box::new(NumeronymPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn turns_long_words_into_numeronyms() {
        assert_eq!(numeronym("internationalization"), "i18n");
        assert_eq!(numeronym("kubernetes"), "k8s");
        assert_eq!(numeronym("accessibility"), "a11y");
    }

    #[test]
    fn short_words_stay_unchanged() {
        assert_eq!(numeronym("cat"), "cat");
        assert_eq!(numeronym("abc"), "abc");
        assert_eq!(numeronym("abcd"), "a2d");
        assert_eq!(numeronym(""), "");
    }

    #[test]
    fn keeps_punctuation_and_multiword_layout() {
        assert_eq!(numeronymize("Hello, world!"), "H3o, w3d!");
        assert_eq!(
            numeronymize("localization, internationalization & accessibility."),
            "l10n, i18n & a11y."
        );
        assert_eq!(numeronymize(""), "");
    }

    #[test]
    fn pairs_only_lists_abbreviated_words() {
        let rows = pairs("hello world cat");
        assert_eq!(
            rows,
            vec![
                ("hello".to_string(), "h3o".to_string()),
                ("world".to_string(), "w3d".to_string()),
            ]
        );
        assert!(pairs("a bb ccc").is_empty());
    }

    #[test]
    fn handles_cjk_and_mixed_scripts() {
        assert_eq!(numeronym("国际化传播"), "国3播");
        assert_eq!(numeronymize("visit 国际化"), "v3t 国际化");
        assert_eq!(numeronym("国际化传播"), "国3播");
    }
}
