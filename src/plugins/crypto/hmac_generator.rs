//! HMAC 生成器：密钥 + 消息 + 算法，输出十六进制签名。

use cpui::Ui;
use hmac::{Hmac, Mac};
use md5::Md5;
use sha1::Sha1;
use sha2::{Sha256, Sha512};

use crate::plugins::Page;
use crate::plugins::crypto::shared::{copy_row, heading, label};
use crate::theme::{Tokens, font_px};

/// 支持的算法，顺序即页面展示顺序。
pub const ALGORITHMS: [&str; 4] = ["MD5", "SHA-1", "SHA-256", "SHA-512"];

/// 按算法名算 HMAC，返回小写十六进制。
///
/// 算法名不认识、密钥为空或消息为空都返回中文错误。
pub fn compute(algorithm: &str, key: &str, message: &str) -> Result<String, String> {
    if key.is_empty() {
        return Err("密钥不能为空".to_string());
    }
    if message.is_empty() {
        return Err("消息不能为空".to_string());
    }
    let name = algorithm.trim().to_ascii_uppercase();
    let bytes = key.as_bytes();
    let data = message.as_bytes();
    let digest: Vec<u8> = match name.as_str() {
        "MD5" => {
            let mut mac = <Hmac<Md5> as Mac>::new_from_slice(bytes)
                .map_err(|error| format!("密钥长度不合法：{error}"))?;
            mac.update(data);
            mac.finalize().into_bytes().to_vec()
        }
        "SHA-1" | "SHA1" => {
            let mut mac = <Hmac<Sha1> as Mac>::new_from_slice(bytes)
                .map_err(|error| format!("密钥长度不合法：{error}"))?;
            mac.update(data);
            mac.finalize().into_bytes().to_vec()
        }
        "SHA-256" | "SHA256" => {
            let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(bytes)
                .map_err(|error| format!("密钥长度不合法：{error}"))?;
            mac.update(data);
            mac.finalize().into_bytes().to_vec()
        }
        "SHA-512" | "SHA512" => {
            let mut mac = <Hmac<Sha512> as Mac>::new_from_slice(bytes)
                .map_err(|error| format!("密钥长度不合法：{error}"))?;
            mac.update(data);
            mac.finalize().into_bytes().to_vec()
        }
        other => {
            return Err(format!(
                "不支持的算法：{other}；可用的是 MD5、SHA-1、SHA-256、SHA-512"
            ));
        }
    };
    Ok(hex_lower(&digest))
}

/// 一次算全部四种算法。
pub fn compute_all(key: &str, message: &str) -> Result<Vec<(&'static str, String)>, String> {
    let mut rows = Vec::with_capacity(ALGORITHMS.len());
    for algorithm in ALGORITHMS {
        rows.push((algorithm, compute(algorithm, key, message)?));
    }
    Ok(rows)
}

fn hex_lower(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from_digit((byte >> 4) as u32, 16).unwrap_or('0'));
        out.push(char::from_digit((byte & 0x0F) as u32, 16).unwrap_or('0'));
    }
    out
}

pub struct HmacPage {
    key: String,
    message: String,
    rows: Vec<(&'static str, String)>,
    error: String,
    copied: String,
}

impl HmacPage {
    pub fn new() -> Self {
        Self {
            key: String::new(),
            message: String::new(),
            rows: Vec::new(),
            error: String::new(),
            copied: String::new(),
        }
    }

    pub fn run(&mut self) {
        self.copied.clear();
        if self.key.is_empty() && self.message.is_empty() {
            self.rows.clear();
            self.error.clear();
            return;
        }
        match compute_all(&self.key, &self.message) {
            Ok(rows) => {
                self.rows = rows;
                self.error.clear();
            }
            Err(message) => {
                self.rows.clear();
                self.error = message;
            }
        }
    }
}

impl Page for HmacPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        let mut changed = false;
        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            ui.row().w_fill().gap(12).children(|ui| {
                ui.column().w(260).gap(4).children(|ui| {
                    label(ui, t, "密钥");
                    if ui
                        .text_input(&mut self.key)
                        .w_fill()
                        .placeholder("共享密钥")
                        .response()
                        .changed()
                    {
                        changed = true;
                    }
                });
                ui.column().w_fill().gap(4).children(|ui| {
                    label(ui, t, "消息");
                    if ui
                        .text_input(&mut self.message)
                        .multiline(3)
                        .w_fill()
                        .placeholder("要签名的内容")
                        .response()
                        .changed()
                    {
                        changed = true;
                    }
                });
            });

            ui.row().items_center().gap(8).children(|ui| {
                heading(ui, t, "签名（十六进制）");
                ui.spacer();
                if ui.button("示例").ghost().small().clicked() {
                    self.key = "rutools-key".to_string();
                    self.message = "hello hmac".to_string();
                    self.run();
                    ui.request_repaint();
                }
                if ui.button("清空").ghost().small().clicked() {
                    self.key.clear();
                    self.message.clear();
                    self.rows.clear();
                    self.error.clear();
                    self.copied.clear();
                    ui.request_repaint();
                }
            });

            ui.scroll().w_fill().h_fill().children(|ui| {
                ui.column().w_fill().gap(6).children(|ui| {
                    for (name, value) in self.rows.clone() {
                        if copy_row(ui, t, name, &value) {
                            self.copied = name.to_string();
                            ui.request_repaint();
                        }
                    }
                    if self.rows.is_empty() && self.error.is_empty() {
                        ui.text("填好密钥与消息后自动算出四种 HMAC。")
                            .text_size(font_px(11.0))
                            .text_color(t.muted);
                    }
                });
            });

            if !self.copied.is_empty() {
                ui.text(format!("已复制 HMAC-{}", self.copied))
                    .text_size(font_px(9.0))
                    .text_color(t.link);
            }
            if !self.error.is_empty() {
                ui.text(&self.error)
                    .text_size(font_px(10.0))
                    .text_color(t.danger);
            }
            ui.text("HMAC 用密钥把消息和哈希绑在一起；它能防篡改，但不加密消息内容。")
                .text_size(font_px(9.0))
                .text_color(t.muted);
        });
        if changed {
            self.run();
        }
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(HmacPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc2202_and_rfc4231_vectors() {
        // RFC 2202 的 HMAC-MD5 用例 1：key = 0x0b * 16。
        let key = "\u{000b}".repeat(16);
        let message = "Hi There";
        assert_eq!(
            compute("MD5", &key, message).unwrap(),
            "9294727a3638bb1c13f48ef8158bfc9d"
        );
        // RFC 2202 的 HMAC-SHA1 用例 1：key = 0x0b * 20。
        let key = "\u{000b}".repeat(20);
        assert_eq!(
            compute("SHA-1", &key, message).unwrap(),
            "b617318655057264e28bc0b6fb378c8ef146be00"
        );
        assert_eq!(
            compute("SHA-256", &key, message).unwrap(),
            "b0344c61d8db38535ca8afceaf0bf12b881dc200c9833da726e9376c2e32cff7"
        );
        assert_eq!(
            compute("SHA-512", &key, message).unwrap(),
            "87aa7cdea5ef619d4ff0b4241a1d6cb02379f4e2ce4ec2787ad0b30545e17cde\
daa833b7d6b8a702038b274eaea3f4e4be9d914eeb61f1702e696c203a126854"
        );
    }

    #[test]
    fn compute_all_returns_four_rows() {
        let rows = compute_all("key", "message").expect("应当成功");
        assert_eq!(rows.len(), 4);
        assert_eq!(rows[0].0, "MD5");
        assert_eq!(rows[0].1.len(), 32);
        assert_eq!(rows[1].1.len(), 40);
        assert_eq!(rows[2].1.len(), 64);
        assert_eq!(rows[3].1.len(), 128);
        // 同一输入结果稳定。
        assert_eq!(rows, compute_all("key", "message").unwrap());
    }

    #[test]
    fn rejects_empty_inputs_and_unknown_algorithm() {
        let message = compute("SHA-256", "", "data").expect_err("空密钥要报错");
        assert!(message.contains("密钥不能为空"));
        let message = compute("SHA-256", "key", "").expect_err("空消息要报错");
        assert!(message.contains("消息不能为空"));
        let message = compute("SHA3", "key", "data").expect_err("未知算法要报错");
        assert!(message.contains("不支持的算法"));
    }

    #[test]
    fn algorithm_names_are_case_insensitive() {
        assert_eq!(
            compute("sha-256", "key", "msg").unwrap(),
            compute("SHA256", "key", "msg").unwrap()
        );
        assert_eq!(
            compute("md5", "key", "msg").unwrap(),
            compute("MD5", "key", "msg").unwrap()
        );
    }
}
