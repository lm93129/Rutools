//! BIP39 助记词：生成 12–24 个英文单词，按 BIP39 的 PBKDF2 规则派生种子。

use bip39::{Language, Mnemonic};
use cpui::Ui;
use rand::RngCore;
use rand::rngs::OsRng;

use crate::plugins::Page;
use crate::plugins::crypto::shared::{heading, label};
use crate::theme::{Tokens, font_px};

/// 支持的字数。
pub const WORD_COUNTS: [usize; 5] = [12, 15, 18, 21, 24];

/// 字数对应的熵字节数：每 3 个单词取 1 字节。
fn entropy_len(words: usize) -> Option<usize> {
    match words {
        12 => Some(16),
        15 => Some(20),
        18 => Some(24),
        21 => Some(28),
        24 => Some(32),
        _ => None,
    }
}

/// 生成助记词（英文词表）；字数只能是 12/15/18/21/24。
pub fn generate(words: usize) -> Result<String, String> {
    let Some(len) = entropy_len(words) else {
        return Err(format!("字数只能是 12/15/18/21/24，当前是 {words}"));
    };
    let mut entropy = vec![0u8; len];
    OsRng.fill_bytes(&mut entropy);
    let mnemonic =
        Mnemonic::from_entropy(&entropy).map_err(|error| format!("生成助记词失败：{error}"))?;
    Ok(mnemonic.to_string())
}

/// 解析并校验助记词；非法时返回中文原因。
pub fn parse_phrase(phrase: &str) -> Result<Mnemonic, String> {
    let trimmed = phrase.trim();
    if trimmed.is_empty() {
        return Err("助记词不能为空".to_string());
    }
    Mnemonic::parse_in(Language::English, trimmed)
        .map_err(|error| format!("助记词不合法：{error}；请检查单词拼写与顺序"))
}

/// 由助记词 + 可选口令派生 64 字节种子，返回十六进制。
pub fn derive_seed(phrase: &str, passphrase: &str) -> Result<String, String> {
    let mnemonic = parse_phrase(phrase)?;
    let seed = mnemonic.to_seed(passphrase);
    Ok(to_hex(&seed))
}

fn to_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from_digit((byte >> 4) as u32, 16).unwrap_or('0'));
        out.push(char::from_digit((byte & 0x0F) as u32, 16).unwrap_or('0'));
    }
    out
}

pub struct MnemonicPage {
    words: usize,
    passphrase: String,
    phrase: String,
    seed: String,
    error: String,
    copied: bool,
}

impl MnemonicPage {
    pub fn new() -> Self {
        Self {
            words: 12,
            passphrase: String::new(),
            phrase: String::new(),
            seed: String::new(),
            error: String::new(),
            copied: false,
        }
    }

    pub fn generate(&mut self) {
        self.copied = false;
        match generate(self.words) {
            Ok(phrase) => {
                self.phrase = phrase;
                self.seed.clear();
                self.error.clear();
            }
            Err(message) => {
                self.error = message;
            }
        }
    }

    pub fn derive(&mut self) {
        self.copied = false;
        match derive_seed(&self.phrase, &self.passphrase) {
            Ok(seed) => {
                self.seed = seed;
                self.error.clear();
            }
            Err(message) => {
                self.seed.clear();
                self.error = message;
            }
        }
    }
}

impl Page for MnemonicPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        let mut changed = false;
        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            ui.row().items_center().gap(6).children(|ui| {
                label(ui, t, "字数");
                for count in WORD_COUNTS {
                    if crate::plugins::kit::chip(ui, t, &format!("{count} 词"), self.words == count) {
                        self.words = count;
                        ui.request_repaint();
                    }
                }
                ui.spacer();
                if ui.button("生成助记词").primary().small().clicked() {
                    self.generate();
                    ui.request_repaint();
                }
                if ui.button("清空").ghost().small().clicked() {
                    self.phrase.clear();
                    self.seed.clear();
                    self.error.clear();
                    self.passphrase.clear();
                    ui.request_repaint();
                }
            });

            heading(ui, t, "助记词");
            if ui
                .text_input(&mut self.phrase)
                .multiline(3)
                .w_fill()
                .placeholder("12–24 个英文单词，用空格分隔；也可以粘贴自己的助记词校验")
                .response()
                .changed()
            {
                changed = true;
            }

            ui.row().w_fill().items_end().gap(12).children(|ui| {
                ui.column().w_fill().gap(4).children(|ui| {
                    label(ui, t, "可选口令（passphrase）");
                    if ui
                        .text_input(&mut self.passphrase)
                        .w_fill()
                        .placeholder("可选，BIP39 的附加口令")
                        .response()
                        .changed()
                    {
                        changed = true;
                    }
                });
                if ui.button("派生种子").primary().small().clicked() {
                    self.derive();
                    ui.request_repaint();
                }
            });

            ui.row().w_fill().items_center().gap(10).children(|ui| {
                heading(ui, t, "种子（十六进制）");
                ui.spacer();
                if ui.button("复制种子").small().clicked() {
                    ui.copy_text(self.seed.clone());
                    self.copied = true;
                    ui.request_repaint();
                }
                if self.copied {
                    ui.text("已复制到剪贴板")
                        .text_size(font_px(9.0))
                        .text_color(t.link);
                }
            });
            ui.text_input(&mut self.seed)
                .multiline(3)
                .mono()
                .read_only()
                .w_fill()
                .placeholder("点「派生种子」得到 64 字节种子的十六进制");

            if !self.error.is_empty() {
                ui.text(&self.error)
                    .text_size(font_px(10.0))
                    .text_color(t.danger);
            }
            ui.text("词表为 BIP39 英文词表；种子由 PBKDF2-HMAC-SHA512（2048 轮）派生，可用于任何 BIP39 钱包。")
                .text_size(font_px(9.0))
                .text_color(t.muted);
            ui.text("助记词等于钱包私钥，请不要粘贴到不信任的电脑上。")
                .text_size(font_px(9.0))
                .text_color(t.danger);
        });
        if changed && !self.phrase.is_empty() {
            self.derive();
        }
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(MnemonicPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bip39_test_vector_seed() {
        // BIP39 官方测试向量：18 个 zero 熵 → abandon ... about，口令 TREZOR。
        let phrase = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
        let seed = derive_seed(phrase, "TREZOR").expect("应当能派生");
        assert_eq!(
            seed,
            "c55257c360c07c72029aebc1b53c05ed0362ada38ead3e3e9efa3708e53495531f09a6987599d18264c1e1c92f2cf141630c7a3c4ab7c81b2f001698e7463b04"
        );
        assert_eq!(seed.len(), 128);
    }

    #[test]
    fn generate_for_every_word_count() {
        for count in WORD_COUNTS {
            let phrase = generate(count).expect("应当生成成功");
            assert_eq!(phrase.split_whitespace().count(), count);
            assert!(parse_phrase(&phrase).is_ok());
        }
        let message = generate(13).expect_err("字数不合法要报错");
        assert!(message.contains("12/15/18/21/24"));
    }

    #[test]
    fn rejects_invalid_mnemonic() {
        let message = parse_phrase("").expect_err("空助记词要报错");
        assert!(message.contains("不能为空"));
        let message =
            parse_phrase("hello world this is not a mnemonic").expect_err("非法助记词要报错");
        assert!(message.contains("助记词不合法"));
        // 改动最后一个词会破坏校验和。
        let bad = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon";
        assert!(parse_phrase(bad).is_err());
    }

    #[test]
    fn passphrase_changes_the_seed() {
        let phrase = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";
        let a = derive_seed(phrase, "").expect("空口令也可以派生");
        let b = derive_seed(phrase, "x").expect("有口令也可以派生");
        assert_ne!(a, b);
        assert_eq!(a.len(), 128);
    }
}
