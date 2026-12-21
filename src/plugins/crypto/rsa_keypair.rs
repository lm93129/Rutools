//! RSA 密钥对：在后台线程生成 1024/2048/4096 位的 PKCS#8 私钥与 SPKI 公钥 PEM。

use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::Duration;

use cpui::Ui;
use rand::rngs::OsRng;
use rsa::RsaPrivateKey;
use rsa::pkcs8::{EncodePrivateKey, EncodePublicKey, LineEnding};

use crate::plugins::Page;
use crate::plugins::crypto::shared::{heading, label};
use crate::theme::{Tokens, font_px};

/// 允许的位数。
pub const BITS: [u32; 3] = [1024, 2048, 4096];

/// 生成的密钥对 PEM。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KeyPair {
    pub private_pem: String,
    pub public_pem: String,
}

/// 校验位数；只接受 1024 / 2048 / 4096。
pub fn validate_bits(bits: u32) -> Result<(), String> {
    if BITS.contains(&bits) {
        Ok(())
    } else {
        Err(format!("只支持 1024、2048、4096 位，当前是 {bits}"))
    }
}

/// 同步生成密钥对（页面在后台线程里调用它）。
pub fn generate_pem(bits: u32) -> Result<KeyPair, String> {
    validate_bits(bits)?;
    let mut rng = OsRng;
    let private = RsaPrivateKey::new(&mut rng, bits as usize)
        .map_err(|error| format!("生成 RSA 密钥失败：{error}"))?;
    let private_pem = private
        .to_pkcs8_pem(LineEnding::LF)
        .map_err(|error| format!("私钥转 PEM 失败：{error}"))?
        .to_string();
    let public_pem = private
        .to_public_key()
        .to_public_key_pem(LineEnding::LF)
        .map_err(|error| format!("公钥转 PEM 失败：{error}"))?;
    Ok(KeyPair {
        private_pem,
        public_pem,
    })
}

pub struct RsaPage {
    bits: u32,
    receiver: Option<Receiver<Result<KeyPair, String>>>,
    pair: Option<KeyPair>,
    error: String,
    copied: u8,
}

impl RsaPage {
    pub fn new() -> Self {
        Self {
            bits: 2048,
            receiver: None,
            pair: None,
            error: String::new(),
            copied: 0,
        }
    }

    /// 启动后台线程生成；不阻塞当前帧。
    pub fn start(&mut self) {
        if self.receiver.is_some() {
            return;
        }
        self.error.clear();
        self.pair = None;
        self.copied = 0;
        let bits = self.bits;
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(generate_pem(bits));
        });
        self.receiver = Some(rx);
    }

    /// 每帧查看一次结果。
    fn poll(&mut self, ui: &mut Ui<'_>) {
        let mut done: Option<Result<KeyPair, String>> = None;
        if let Some(rx) = &self.receiver {
            match rx.try_recv() {
                Ok(result) => done = Some(result),
                Err(TryRecvError::Empty) => {
                    ui.request_repaint_after(Duration::from_millis(80));
                }
                Err(TryRecvError::Disconnected) => {
                    done = Some(Err("生成线程意外退出，请重试".to_string()));
                }
            }
        }
        if let Some(result) = done {
            self.receiver = None;
            match result {
                Ok(pair) => {
                    self.pair = Some(pair);
                    self.error.clear();
                }
                Err(message) => self.error = message,
            }
        }
    }
}

impl Page for RsaPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        self.poll(ui);
        let busy = self.receiver.is_some();
        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            ui.row().w_fill().items_center().gap(10).children(|ui| {
                label(ui, t, "位数");
                for bits in BITS {
                    let name = format!("{bits} 位");
                    if crate::plugins::kit::chip(ui, t, &name, self.bits == bits) {
                        self.bits = bits;
                        ui.request_repaint();
                    }
                }
                ui.spacer();
                if ui
                    .button(if busy {
                        "生成中…"
                    } else {
                        "生成密钥对"
                    })
                    .primary()
                    .small()
                    .disabled(busy)
                    .clicked()
                {
                    self.start();
                    ui.request_repaint();
                }
            });
            if busy {
                ui.text(format!(
                    "正在生成 {} 位密钥，请稍候（2048 位约 1 秒，4096 位可能数秒）…",
                    self.bits
                ))
                .text_size(font_px(10.0))
                .text_color(t.link);
            }

            if let Some(pair) = &self.pair {
                ui.row().w_fill().items_center().gap(10).children(|ui| {
                    heading(ui, t, "私钥（PKCS#8 PEM，请妥善保管）");
                    ui.spacer();
                    if ui.button("复制私钥").small().clicked() {
                        ui.copy_text(pair.private_pem.clone());
                        self.copied = 1;
                        ui.request_repaint();
                    }
                    if self.copied == 1 {
                        ui.text("已复制私钥")
                            .text_size(font_px(9.0))
                            .text_color(t.link);
                    }
                });
                let mut private = pair.private_pem.clone();
                ui.text_input(&mut private)
                    .multiline(8)
                    .mono()
                    .read_only()
                    .w_fill();
                ui.row().w_fill().items_center().gap(10).children(|ui| {
                    heading(ui, t, "公钥（SPKI PEM，可以公开）");
                    ui.spacer();
                    if ui.button("复制公钥").small().clicked() {
                        ui.copy_text(pair.public_pem.clone());
                        self.copied = 2;
                        ui.request_repaint();
                    }
                    if self.copied == 2 {
                        ui.text("已复制公钥")
                            .text_size(font_px(9.0))
                            .text_color(t.link);
                    }
                });
                let mut public = pair.public_pem.clone();
                ui.text_input(&mut public)
                    .multiline(5)
                    .mono()
                    .read_only()
                    .w_fill();
            } else if !busy {
                ui.text("选择位数后点「生成密钥对」。密钥只在这台电脑上生成，不上传。")
                    .text_size(font_px(11.0))
                    .text_color(t.muted);
            }

            if !self.error.is_empty() {
                ui.text(&self.error)
                    .text_size(font_px(10.0))
                    .text_color(t.danger);
            }
            ui.text("位数越大越安全，但生成越慢：4096 位可能需要数秒，期间界面仍在响应。")
                .text_size(font_px(9.0))
                .text_color(t.muted);
            ui.text("私钥用 PKCS#8、公钥用 SPKI 的 PEM 封装，可被常见工具直接读取。")
                .text_size(font_px(9.0))
                .text_color(t.muted);
        });
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(RsaPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validate_bits_accepts_only_standard_sizes() {
        for bits in BITS {
            assert!(validate_bits(bits).is_ok(), "{bits} 应当允许");
        }
        let message = validate_bits(512).expect_err("512 位不允许");
        assert!(message.contains("1024、2048、4096"));
        assert!(validate_bits(0).is_err());
    }

    #[test]
    fn generates_expected_pem_headers() {
        // 1024 位是最快的可选档位，测试里只跑这一档。
        let pair = generate_pem(1024).expect("应当生成成功");
        assert!(pair.private_pem.starts_with("-----BEGIN PRIVATE KEY-----"));
        assert!(
            pair.private_pem
                .trim_end()
                .ends_with("-----END PRIVATE KEY-----")
        );
        assert!(pair.public_pem.starts_with("-----BEGIN PUBLIC KEY-----"));
        assert!(
            pair.public_pem
                .trim_end()
                .ends_with("-----END PUBLIC KEY-----")
        );
        assert!(pair.private_pem.len() > 500);
        assert!(pair.public_pem.len() > 200);
    }

    #[test]
    fn rejects_unsupported_bits_before_generating() {
        let message = generate_pem(777).expect_err("非法位数要报错");
        assert!(message.contains("1024、2048、4096"));
    }
}
