//! 字符串混淆（脱敏）：保留前/后 N 个字符，中间用固定或随机字符打码。
//!
//! 适合在截图、日志、工单里分享密钥、IBAN 或卡号时遮掉敏感部分。

use cpui::Ui;

use crate::plugins::Page;
use crate::plugins::kit::{copy_button, error, note, stat, text_area};
use crate::theme::{Tokens, font_px};

/// 随机掩码可选字符：大小写字母与数字，去掉容易看混的 0/O/1/l/I。
pub const RANDOM_ALPHABET: &[u8] = b"ABCDEFGHJKLMNPQRSTUVWXYZabcdefghijkmnpqrstuvwxyz23456789";

/// 混淆参数。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ObfuscateOptions {
    /// 保留开头的字符数。
    pub keep_first: usize,
    /// 保留结尾的字符数。
    pub keep_last: usize,
    /// 掩码字符（取第一个字符）。
    pub mask: String,
    /// 是否用随机字符代替固定掩码字符。
    pub random: bool,
    /// 等长掩码：中间每个字符各换成一个掩码字符；关闭时中间收成一个 3 字符的掩码。
    pub equal_length: bool,
    /// 保留空格，不把空白当作需要打码的字符。
    pub keep_spaces: bool,
}

impl Default for ObfuscateOptions {
    fn default() -> Self {
        Self {
            keep_first: 4,
            keep_last: 2,
            mask: "*".to_string(),
            random: false,
            equal_length: true,
            keep_spaces: true,
        }
    }
}

/// 简单的 64 位线性同余发生器，用来生成可复现的随机掩码。
struct Rand64 {
    state: u64,
}

impl Rand64 {
    fn new(seed: u64) -> Self {
        Self {
            state: seed ^ 0xA5A5_5A5A_1234_5678,
        }
    }

    fn next(&mut self) -> u64 {
        self.state = self
            .state
            .wrapping_mul(6364136223846793005)
            .wrapping_add(1442695040888963407);
        self.state
    }

    /// 从字符表里取一个随机字节。
    fn pick(&mut self) -> char {
        let index = (self.next() >> 33) as usize % RANDOM_ALPHABET.len();
        RANDOM_ALPHABET[index] as char
    }
}

/// 取掩码字符：空串或全空白视为无效。
pub fn mask_char(options: &ObfuscateOptions) -> Result<char, String> {
    match options.mask.chars().next() {
        Some(c) if !c.is_whitespace() => Ok(c),
        Some(_) => Err("掩码字符不能是空白字符，请输入一个可见字符".to_string()),
        None => Err("掩码字符不能为空，请输入一个可见字符".to_string()),
    }
}

/// 执行混淆；失败时返回中文原因。
///
/// `seed` 只在随机掩码时生效，用同一个 seed 可以得到相同的结果。
pub fn obfuscate(input: &str, options: &ObfuscateOptions, seed: u64) -> Result<String, String> {
    let mask = mask_char(options)?;
    let chars: Vec<char> = input.chars().collect();
    let total = chars.len();
    if total == 0 {
        return Ok(String::new());
    }
    if options.keep_first + options.keep_last >= total {
        // 前后保留已经覆盖全文，没有可以打码的部分，原样返回。
        return Ok(input.to_string());
    }
    let end = total - options.keep_last;
    let mut rng = Rand64::new(seed);
    if options.equal_length {
        // 等长：原来每个字符各换成一个掩码字符（随机或固定）。
        let mut out = String::with_capacity(input.len());
        for (index, ch) in chars.iter().enumerate() {
            if index < options.keep_first
                || index >= end
                || (options.keep_spaces && ch.is_whitespace())
            {
                out.push(*ch);
            } else if options.random {
                out.push(rng.pick());
            } else {
                out.push(mask);
            }
        }
        Ok(out)
    } else {
        // 非等长：中间收成一个 3 字符的掩码，不暴露原文长度。
        let prefix: String = chars[..options.keep_first].iter().collect();
        let suffix: String = chars[end..].iter().collect();
        let mut middle = String::new();
        for _ in 0..3 {
            middle.push(if options.random { rng.pick() } else { mask });
        }
        Ok(format!("{prefix}{middle}{suffix}"))
    }
}

/// 页面状态。
pub struct ObfuscatorPage {
    input: String,
    keep_first: u32,
    keep_last: u32,
    mask: String,
    random: bool,
    equal_length: bool,
    keep_spaces: bool,
    output: String,
    error_text: String,
    copied: bool,
    seed: u64,
}

impl ObfuscatorPage {
    /// 新建空页面。
    pub fn new() -> Self {
        let defaults = ObfuscateOptions::default();
        Self {
            input: String::new(),
            keep_first: defaults.keep_first as u32,
            keep_last: defaults.keep_last as u32,
            mask: defaults.mask,
            random: defaults.random,
            equal_length: defaults.equal_length,
            keep_spaces: defaults.keep_spaces,
            output: String::new(),
            error_text: String::new(),
            copied: false,
            seed: 0x1234_5678_9ABC_DEF0,
        }
    }

    /// 当前参数。
    fn options(&self) -> ObfuscateOptions {
        ObfuscateOptions {
            keep_first: self.keep_first as usize,
            keep_last: self.keep_last as usize,
            mask: self.mask.clone(),
            random: self.random,
            equal_length: self.equal_length,
            keep_spaces: self.keep_spaces,
        }
    }

    /// 重算输出。
    fn refresh(&mut self) {
        self.copied = false;
        if self.input.is_empty() {
            self.output.clear();
            self.error_text.clear();
            return;
        }
        match obfuscate(&self.input, &self.options(), self.seed) {
            Ok(text) => {
                self.output = text;
                self.error_text.clear();
            }
            Err(message) => {
                self.output.clear();
                self.error_text = message;
            }
        }
    }

    fn ui_impl(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        let mut changed = false;
        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            if text_area(
                ui,
                t,
                "原文（例如 IBAN 或 API 密钥）",
                &mut self.input,
                4,
                "粘贴需要脱敏的文本",
            ) {
                changed = true;
            }

            ui.row().w_fill().items_center().gap(14).children(|ui| {
                ui.text("保留前").text_size(font_px(10.0)).text_color(t.muted);
                if ui.number_input(&mut self.keep_first, 0..=128).w(78.0).changed() {
                    changed = true;
                }
                ui.text("保留后").text_size(font_px(10.0)).text_color(t.muted);
                if ui.number_input(&mut self.keep_last, 0..=128).w(78.0).changed() {
                    changed = true;
                }
                ui.text("掩码字符").text_size(font_px(10.0)).text_color(t.muted);
                if ui.text_input(&mut self.mask).w(64.0).max_length(4).changed() {
                    changed = true;
                }
                if ui.checkbox(&mut self.equal_length, "等长掩码").changed() {
                    changed = true;
                }
            });

            ui.row().w_fill().items_center().gap(14).children(|ui| {
                if ui.checkbox(&mut self.random, "随机字符").changed() {
                    changed = true;
                }
                if ui.checkbox(&mut self.keep_spaces, "保留空格").changed() {
                    changed = true;
                }
                if self.random && ui.button("换一批随机").small().clicked() {
                    self.seed = self.seed.wrapping_add(0x9E37_79B9_7F4A_7C15);
                    changed = true;
                }
                ui.spacer();
                stat(
                    ui,
                    t,
                    &format!(
                        "原文 {} 字符 → 结果 {} 字符",
                        self.input.chars().count(),
                        self.output.chars().count()
                    ),
                );
            });

            error(ui, t, &self.error_text);

            ui.column().w_fill().h_fill().gap(5).children(|ui| {
                ui.text("脱敏结果")
                    .text_size(font_px(10.0))
                    .text_color(t.muted);
                ui.text_input(&mut self.output)
                    .multiline(4)
                    .read_only()
                    .w_fill()
                    .placeholder("结果会显示在这里");
            });

            ui.row().w_fill().items_center().gap(8).children(|ui| {
                copy_button(ui, t, &self.output, &mut self.copied);
                ui.spacer();
                if !self.output.is_empty() {
                    let same = self.output.chars().count() == self.input.chars().count();
                    stat(ui, t, if same { "长度未变" } else { "长度已压缩" });
                }
            });

            note(
                ui,
                t,
                "关闭「等长掩码」时，中间只留 3 个掩码字符，不暴露原文长度；「保留空格」不会给空白打码。",
            );
        });

        if changed {
            self.refresh();
            ui.request_repaint();
        }
    }
}

impl Page for ObfuscatorPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        self.ui_impl(ui, t);
    }
}

/// 页面工厂。
pub fn page() -> Box<dyn Page> {
    Box::new(ObfuscatorPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixed(keep_first: usize, keep_last: usize) -> ObfuscateOptions {
        ObfuscateOptions {
            keep_first,
            keep_last,
            mask: "*".to_string(),
            random: false,
            equal_length: true,
            keep_spaces: false,
        }
    }

    #[test]
    fn keeps_ends_and_masks_the_middle() {
        let out = obfuscate("DE89370400440532013000", &fixed(4, 4), 0).unwrap();
        assert!(out.starts_with("DE89"));
        assert!(out.ends_with("3000"));
        assert_eq!(out.chars().count(), 22);
        assert_eq!(out.matches('*').count(), 14);
    }

    #[test]
    fn collapse_mode_hides_the_length() {
        let options = ObfuscateOptions {
            equal_length: false,
            ..fixed(4, 4)
        };
        let out = obfuscate("DE89370400440532013000", &options, 0).unwrap();
        assert_eq!(out, "DE89***3000");
    }

    #[test]
    fn invalid_mask_and_oversized_keep_are_handled() {
        let mut options = fixed(2, 2);
        options.mask = String::new();
        assert!(obfuscate("abc", &options, 0).is_err());
        assert!(obfuscate("", &options, 0).is_err());
        let options = fixed(10, 10);
        assert_eq!(obfuscate("short", &options, 0).unwrap(), "short");
    }

    #[test]
    fn empty_input_is_ok() {
        assert_eq!(obfuscate("", &fixed(4, 4), 0).unwrap(), "");
    }

    #[test]
    fn random_mask_is_deterministic_and_keeps_length() {
        let options = ObfuscateOptions {
            random: true,
            ..fixed(3, 2)
        };
        let a = obfuscate("hello world", &options, 7).unwrap();
        let b = obfuscate("hello world", &options, 7).unwrap();
        assert_eq!(a, b);
        assert!(a.starts_with("hel"));
        assert!(a.ends_with("ld"));
        assert_eq!(a.chars().count(), 11);
        for ch in a.chars().skip(3).take(6) {
            assert!(RANDOM_ALPHABET.contains(&(ch as u8)));
        }
    }

    #[test]
    fn chinese_chars_are_counted_by_character() {
        let out = obfuscate("中文密钥测试", &fixed(1, 1), 0).unwrap();
        assert_eq!(out, "中****试");
    }

    #[test]
    fn keep_spaces_leaves_whitespace_alone() {
        let options = ObfuscateOptions {
            keep_spaces: true,
            ..fixed(2, 2)
        };
        let out = obfuscate("ab cd ef", &options, 0).unwrap();
        assert_eq!(out, "ab ** ef");
    }
}
