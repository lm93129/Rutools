//! 文本哈希：一次算八种摘要算法，逐行显示十六进制并单独复制。

use cpui::Ui;
use md5::Md5;
use ripemd::Ripemd160;
use sha1::Sha1;
use sha2::{Digest, Sha224, Sha256, Sha384, Sha512};
use sha3::Sha3_256;

use crate::plugins::Page;
use crate::plugins::crypto::shared::{copy_row, heading, hex, label};
use crate::theme::{Tokens, font_px};

/// 一个算法的名字与摘要函数。
pub struct Algorithm {
    pub name: &'static str,
    pub digest: fn(&[u8]) -> Vec<u8>,
}

fn md5_digest(data: &[u8]) -> Vec<u8> {
    let mut hasher = Md5::new();
    hasher.update(data);
    hasher.finalize().to_vec()
}

fn sha1_digest(data: &[u8]) -> Vec<u8> {
    let mut hasher = Sha1::new();
    hasher.update(data);
    hasher.finalize().to_vec()
}

fn sha224_digest(data: &[u8]) -> Vec<u8> {
    let mut hasher = Sha224::new();
    hasher.update(data);
    hasher.finalize().to_vec()
}

fn sha256_digest(data: &[u8]) -> Vec<u8> {
    let mut hasher = Sha256::new();
    hasher.update(data);
    hasher.finalize().to_vec()
}

fn sha384_digest(data: &[u8]) -> Vec<u8> {
    let mut hasher = Sha384::new();
    hasher.update(data);
    hasher.finalize().to_vec()
}

fn sha512_digest(data: &[u8]) -> Vec<u8> {
    let mut hasher = Sha512::new();
    hasher.update(data);
    hasher.finalize().to_vec()
}

fn sha3_256_digest(data: &[u8]) -> Vec<u8> {
    let mut hasher = Sha3_256::new();
    hasher.update(data);
    hasher.finalize().to_vec()
}

fn ripemd160_digest(data: &[u8]) -> Vec<u8> {
    let mut hasher = Ripemd160::new();
    hasher.update(data);
    hasher.finalize().to_vec()
}

/// 支持的八种算法，顺序即页面展示顺序。
pub static ALGORITHMS: [Algorithm; 8] = [
    Algorithm {
        name: "MD5",
        digest: md5_digest,
    },
    Algorithm {
        name: "SHA-1",
        digest: sha1_digest,
    },
    Algorithm {
        name: "SHA-224",
        digest: sha224_digest,
    },
    Algorithm {
        name: "SHA-256",
        digest: sha256_digest,
    },
    Algorithm {
        name: "SHA-384",
        digest: sha384_digest,
    },
    Algorithm {
        name: "SHA-512",
        digest: sha512_digest,
    },
    Algorithm {
        name: "SHA3-256",
        digest: sha3_256_digest,
    },
    Algorithm {
        name: "RIPEMD-160",
        digest: ripemd160_digest,
    },
];

/// 算出全部算法的十六进制摘要，顺序与 [`ALGORITHMS`] 一致。
pub fn digest_all(input: &str) -> Vec<(&'static str, String)> {
    let bytes = input.as_bytes();
    ALGORITHMS
        .iter()
        .map(|algorithm| (algorithm.name, hex(&(algorithm.digest)(bytes))))
        .collect()
}

/// 按算法名算一条摘要；名字不认识时返回中文错误。
#[allow(dead_code)]
pub fn digest_named(name: &str, input: &str) -> Result<String, String> {
    let wanted = name.trim();
    ALGORITHMS
        .iter()
        .find(|algorithm| algorithm.name.eq_ignore_ascii_case(wanted))
        .map(|algorithm| hex(&(algorithm.digest)(input.as_bytes())))
        .ok_or_else(|| format!("不认识的算法：{name}；可用的是 MD5/SHA-1/SHA-224/SHA-256/SHA-384/SHA-512/SHA3-256/RIPEMD-160"))
}

pub struct HashPage {
    input: String,
    rows: Vec<(&'static str, String)>,
    copied: String,
}

impl HashPage {
    pub fn new() -> Self {
        Self {
            input: String::new(),
            rows: Vec::new(),
            copied: String::new(),
        }
    }

    pub fn run(&mut self) {
        self.rows = digest_all(&self.input);
        self.copied.clear();
    }
}

impl Page for HashPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                heading(ui, t, "输入文本");
                ui.spacer();
                if ui.button("示例").ghost().small().clicked() {
                    self.input = "rutools 本地哈希示例".to_string();
                    self.run();
                    ui.request_repaint();
                }
                if ui.button("清空").ghost().small().clicked() {
                    self.input.clear();
                    self.run();
                    ui.request_repaint();
                }
            });
            if ui
                .text_input(&mut self.input)
                .multiline(4)
                .w_fill()
                .placeholder("输入任意文本，下面实时给出八种摘要")
                .response()
                .changed()
            {
                self.run();
            }

            label(ui, t, "摘要（十六进制）");
            ui.scroll().w_fill().h_fill().children(|ui| {
                ui.column().w_fill().gap(6).children(|ui| {
                    for (name, value) in self.rows.clone() {
                        if copy_row(ui, t, name, &value) {
                            self.copied = name.to_string();
                            ui.request_repaint();
                        }
                    }
                });
            });
            if !self.copied.is_empty() {
                ui.text(format!("已复制 {}", self.copied))
                    .text_size(font_px(9.0))
                    .text_color(t.link);
            }
            ui.text("MD5、SHA-1 已被证明不适合做安全签名，仅用于校验或历史兼容。")
                .text_size(font_px(9.0))
                .text_color(t.muted);
        });
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(HashPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn known_vectors_for_empty_and_abc() {
        let rows = digest_all("abc");
        let get = |name: &str| {
            rows.iter()
                .find(|(n, _)| *n == name)
                .map(|(_, v)| v.clone())
                .expect("算法存在")
        };
        assert_eq!(get("MD5"), "900150983cd24fb0d6963f7d28e17f72");
        assert_eq!(get("SHA-1"), "a9993e364706816aba3e25717850c26c9cd0d89d");
        assert_eq!(
            get("SHA-256"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            get("SHA3-256"),
            "3a985da74fe225b2045c172d6bd390bd855f086e3e9d525b46bfe24511431532"
        );
        assert_eq!(
            get("RIPEMD-160"),
            "8eb208f7e05d987a9b044a8e98c6b087f15a0bfc"
        );
        // 空串也要有确定结果，长度符合各算法。
        let empty = digest_all("");
        assert_eq!(empty.len(), 8);
        let md5 = empty.iter().find(|(n, _)| *n == "MD5").unwrap();
        assert_eq!(md5.1, "d41d8cd98f00b204e9800998ecf8427e");
    }

    #[test]
    fn lengths_match_each_algorithm() {
        let rows = digest_all("长度检查");
        for (name, value) in rows {
            let expected = match name {
                "MD5" => 32,
                "SHA-1" => 40,
                "SHA-224" => 56,
                "SHA-256" | "SHA3-256" => 64,
                "SHA-384" => 96,
                "SHA-512" => 128,
                "RIPEMD-160" => 40,
                other => panic!("未预期的算法 {other}"),
            };
            assert_eq!(value.len(), expected, "{name} 十六进制长度不对");
        }
    }

    #[test]
    fn named_lookup_and_unknown_error() {
        assert_eq!(
            digest_named("sha-256", "abc").unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let message = digest_named("CRC32", "abc").expect_err("未知算法要报错");
        assert!(message.contains("不认识的算法"));
        assert!(message.contains("CRC32"));
    }
}
