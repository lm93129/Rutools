//! 文本加密/解密：口令派生密钥 + 自描述密文格式。
//!
//! 密钥派生用自己实现的 PBKDF2-HMAC-SHA256（RFC 8018）；块算法用 CBC + PKCS#7，
//! 流算法直接异或密钥流。密文统一是 版本:算法:salt:iv:密文，各段 Base64。

use aes::Aes256;
use cbc::cipher::block_padding::Pkcs7;
use cbc::cipher::{BlockDecryptMut, BlockEncryptMut, KeyInit, KeyIvInit, StreamCipher};
use cbc::{Decryptor, Encryptor};
use cpui::Ui;
use des::TdesEde3;
use hmac::{Hmac, Mac};
use rand::RngCore;
use rand::rngs::OsRng;
use rc4::Rc4;
use sha2::Sha256;

use crate::plugins::Page;
use crate::plugins::crypto::shared::{heading, label};
use crate::theme::{Tokens, font_px};

/// 当前密文格式版本。
pub const VERSION: &str = "v1";
/// PBKDF2 迭代次数。
pub const ITERATIONS: u32 = 120_000;
/// salt 长度（字节）。
const SALT_LEN: usize = 16;
/// CBC 的 IV 长度（字节）。
const IV_LEN: usize = 16;

/// 支持的算法。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Algorithm {
    Aes256Cbc,
    TripleDesCbc,
    Rc4,
}

impl Algorithm {
    /// 写进密文里的稳定名字。
    pub fn id(self) -> &'static str {
        match self {
            Algorithm::Aes256Cbc => "aes-256-cbc",
            Algorithm::TripleDesCbc => "3des-cbc",
            Algorithm::Rc4 => "rc4",
        }
    }

    /// 页面下拉里显示的名字。
    pub fn label(self) -> &'static str {
        match self {
            Algorithm::Aes256Cbc => "AES-256-CBC",
            Algorithm::TripleDesCbc => "3DES-CBC（兼容旧系统）",
            Algorithm::Rc4 => "RC4（弱，仅演示）",
        }
    }

    /// 密钥字节数。
    fn key_len(self) -> usize {
        match self {
            Algorithm::Aes256Cbc => 32,
            Algorithm::TripleDesCbc => 24,
            Algorithm::Rc4 => 32,
        }
    }

    /// 从密文里的名字还原算法。
    pub fn from_id(id: &str) -> Result<Self, String> {
        match id {
            "aes-256-cbc" => Ok(Algorithm::Aes256Cbc),
            "3des-cbc" => Ok(Algorithm::TripleDesCbc),
            "rc4" => Ok(Algorithm::Rc4),
            other => Err(format!("密文里的算法不受支持：{other}")),
        }
    }
}

/// 全部算法，顺序即下拉顺序。
pub const ALGORITHMS: [Algorithm; 3] = [
    Algorithm::Aes256Cbc,
    Algorithm::TripleDesCbc,
    Algorithm::Rc4,
];

/// PBKDF2-HMAC-SHA256（RFC 8018），按需实现，避免额外依赖。
pub fn pbkdf2_sha256(phrase: &[u8], salt: &[u8], iterations: u32, out_len: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(out_len);
    let mut block_index: u32 = 1;
    while out.len() < out_len {
        let mut mac = <Hmac<Sha256> as Mac>::new_from_slice(phrase).expect("HMAC 接受任意长度密钥");
        mac.update(salt);
        mac.update(&block_index.to_be_bytes());
        let mut block = mac.finalize().into_bytes().to_vec();
        let mut previous = block.clone();
        for _ in 1..iterations {
            let mut mac =
                <Hmac<Sha256> as Mac>::new_from_slice(phrase).expect("HMAC 接受任意长度密钥");
            mac.update(&previous);
            previous = mac.finalize().into_bytes().to_vec();
            for (target, source) in block.iter_mut().zip(previous.iter()) {
                *target ^= *source;
            }
        }
        out.extend_from_slice(&block);
        block_index += 1;
    }
    out.truncate(out_len);
    out
}

fn b64_encode(bytes: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[((triple >> 18) & 0x3F) as usize] as char);
        out.push(TABLE[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(TABLE[((triple >> 6) & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(TABLE[(triple & 0x3F) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn b64_decode(text: &str) -> Result<Vec<u8>, String> {
    let mut bits: u32 = 0;
    let mut count = 0;
    let mut out = Vec::new();
    let mut padded = false;
    for ch in text.chars() {
        if ch.is_whitespace() {
            continue;
        }
        if ch == '=' {
            padded = true;
            continue;
        }
        if padded {
            return Err("Base64 填充符之后还有内容".to_string());
        }
        let value = match ch {
            'A'..='Z' => ch as u32 - 'A' as u32,
            'a'..='z' => ch as u32 - 'a' as u32 + 26,
            '0'..='9' => ch as u32 - '0' as u32 + 52,
            '+' | '-' => 62,
            '/' | '_' => 63,
            other => return Err(format!("不是合法的 Base64 字符：{other}")),
        };
        bits = (bits << 6) | value;
        count += 1;
        if count == 4 {
            out.push((bits >> 16) as u8);
            out.push(((bits >> 8) & 0xFF) as u8);
            out.push((bits & 0xFF) as u8);
            bits = 0;
            count = 0;
        }
    }
    match count {
        0 => {}
        2 => {
            bits <<= 12;
            out.push((bits >> 16) as u8);
        }
        3 => {
            bits <<= 6;
            out.push((bits >> 16) as u8);
            out.push(((bits >> 8) & 0xFF) as u8);
        }
        _ => return Err("Base64 长度不完整".to_string()),
    }
    Ok(out)
}

/// 密文的分段结构。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Envelope {
    pub version: String,
    pub algorithm: String,
    pub salt: Vec<u8>,
    pub iv: Vec<u8>,
    pub payload: Vec<u8>,
}

impl Envelope {
    /// 拼成 版本:算法:salt:iv:密文 的文本。
    pub fn encode(&self) -> String {
        format!(
            "{}:{}:{}:{}:{}",
            self.version,
            self.algorithm,
            b64_encode(&self.salt),
            b64_encode(&self.iv),
            b64_encode(&self.payload)
        )
    }

    /// 解析密文；段数不对或 Base64 非法都给中文原因。
    pub fn decode(text: &str) -> Result<Self, String> {
        let parts: Vec<&str> = text.trim().split(':').collect();
        if parts.len() != 5 {
            return Err(
                "密文格式不对：应为 版本:算法:salt:iv:密文 五段，请确认复制完整".to_string(),
            );
        }
        if parts[0] != VERSION {
            return Err(format!("密文版本是 {}，本工具只认 {VERSION}", parts[0]));
        }
        Ok(Envelope {
            version: parts[0].to_string(),
            algorithm: parts[1].to_string(),
            salt: b64_decode(parts[2]).map_err(|error| format!("salt 段无法解码：{error}"))?,
            iv: b64_decode(parts[3]).map_err(|error| format!("iv 段无法解码：{error}"))?,
            payload: b64_decode(parts[4]).map_err(|error| format!("密文段无法解码：{error}"))?,
        })
    }
}

/// 用口令加密文本，返回自描述密文。
pub fn encrypt(algorithm: Algorithm, phrase: &str, plaintext: &str) -> Result<String, String> {
    if phrase.is_empty() {
        return Err("口令不能为空".to_string());
    }
    if plaintext.is_empty() {
        return Err("要加密的文本不能为空".to_string());
    }
    let mut salt = [0u8; SALT_LEN];
    OsRng.fill_bytes(&mut salt);
    let key = pbkdf2_sha256(phrase.as_bytes(), &salt, ITERATIONS, algorithm.key_len());
    let mut iv_bytes = [0u8; IV_LEN];
    OsRng.fill_bytes(&mut iv_bytes);
    let iv = &iv_bytes[..algorithm_iv_len(algorithm)];
    let payload = apply(algorithm, &key, iv, plaintext.as_bytes(), true)?;
    Ok(Envelope {
        version: VERSION.to_string(),
        algorithm: algorithm.id().to_string(),
        salt: salt.to_vec(),
        iv: iv.to_vec(),
        payload,
    }
    .encode())
}

/// 解密自描述密文；口令不对或密文被改动都会给出中文原因。
pub fn decrypt(phrase: &str, ciphertext: &str) -> Result<String, String> {
    if phrase.is_empty() {
        return Err("口令不能为空".to_string());
    }
    let envelope = Envelope::decode(ciphertext)?;
    let algorithm = Algorithm::from_id(&envelope.algorithm)?;
    if envelope.salt.len() != SALT_LEN {
        return Err(format!(
            "salt 长度应为 {SALT_LEN} 字节，实际是 {} 字节",
            envelope.salt.len()
        ));
    }
    let expected_iv = algorithm_iv_len(algorithm);
    if envelope.iv.len() != expected_iv {
        return Err(format!(
            "{} 需要 {expected_iv} 字节 IV，实际是 {} 字节",
            algorithm.id(),
            envelope.iv.len()
        ));
    }
    let key = pbkdf2_sha256(
        phrase.as_bytes(),
        &envelope.salt,
        ITERATIONS,
        algorithm.key_len(),
    );
    let bytes = apply(algorithm, &key, &envelope.iv, &envelope.payload, false)?;
    String::from_utf8(bytes)
        .map_err(|_| "解密结果不是 UTF-8 文本：多半是口令不对或密文被改动".to_string())
}

fn algorithm_iv_len(algorithm: Algorithm) -> usize {
    match algorithm {
        Algorithm::TripleDesCbc => 8,
        Algorithm::Rc4 => 0,
        Algorithm::Aes256Cbc => IV_LEN,
    }
}

fn apply(
    algorithm: Algorithm,
    key: &[u8],
    iv: &[u8],
    data: &[u8],
    encrypting: bool,
) -> Result<Vec<u8>, String> {
    match algorithm {
        Algorithm::Aes256Cbc => {
            if encrypting {
                let enc = Encryptor::<Aes256>::new_from_slices(key, iv)
                    .map_err(|_| "AES 密钥或 IV 长度不对".to_string())?;
                let mut buf = data.to_vec();
                buf.resize(data.len() + 16, 0);
                let out = enc
                    .encrypt_padded_mut::<Pkcs7>(&mut buf, data.len())
                    .map_err(|_| "AES 加密失败".to_string())?;
                Ok(out.to_vec())
            } else {
                let dec = Decryptor::<Aes256>::new_from_slices(key, iv)
                    .map_err(|_| "AES 密钥或 IV 长度不对".to_string())?;
                let mut buf = data.to_vec();
                let out = dec
                    .decrypt_padded_mut::<Pkcs7>(&mut buf)
                    .map_err(|_| "AES 解密失败：口令不对，或密文被截断/改动".to_string())?;
                Ok(out.to_vec())
            }
        }
        Algorithm::TripleDesCbc => {
            if encrypting {
                let enc = Encryptor::<TdesEde3>::new_from_slices(key, iv)
                    .map_err(|_| "3DES 密钥或 IV 长度不对".to_string())?;
                let mut buf = data.to_vec();
                buf.resize(data.len() + 8, 0);
                let out = enc
                    .encrypt_padded_mut::<Pkcs7>(&mut buf, data.len())
                    .map_err(|_| "3DES 加密失败".to_string())?;
                Ok(out.to_vec())
            } else {
                let dec = Decryptor::<TdesEde3>::new_from_slices(key, iv)
                    .map_err(|_| "3DES 密钥或 IV 长度不对".to_string())?;
                let mut buf = data.to_vec();
                let out = dec
                    .decrypt_padded_mut::<Pkcs7>(&mut buf)
                    .map_err(|_| "3DES 解密失败：口令不对，或密文被截断/改动".to_string())?;
                Ok(out.to_vec())
            }
        }
        Algorithm::Rc4 => {
            let mut cipher = <Rc4<KeySize32> as KeyInit>::new_from_slice(key)
                .map_err(|_| "RC4 密钥长度不对".to_string())?;
            let mut buffer = data.to_vec();
            cipher.apply_keystream(&mut buffer);
            Ok(buffer)
        }
    }
}

type KeySize32 = cbc::cipher::consts::U32;

pub struct CypherPage {
    tab: usize,
    algorithm: usize,
    phrase: String,
    input: String,
    output: String,
    error: String,
    copied: bool,
}

impl CypherPage {
    pub fn new() -> Self {
        Self {
            tab: 0,
            algorithm: 0,
            phrase: String::new(),
            input: String::new(),
            output: String::new(),
            error: String::new(),
            copied: false,
        }
    }

    pub fn run(&mut self) {
        self.copied = false;
        let algorithm = ALGORITHMS[self.algorithm.min(ALGORITHMS.len() - 1)];
        let result = if self.tab == 0 {
            encrypt(algorithm, &self.phrase, &self.input)
        } else {
            decrypt(&self.phrase, &self.input)
        };
        match result {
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
}

impl Page for CypherPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        let mut run = false;
        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            ui.row().items_center().gap(6).children(|ui| {
                for (index, name) in ["加密", "解密"].iter().enumerate() {
                    if crate::plugins::kit::chip(ui, t, name, self.tab == index) {
                        self.tab = index;
                        std::mem::swap(&mut self.input, &mut self.output);
                        self.output.clear();
                        self.error.clear();
                        ui.request_repaint();
                    }
                }
            });

            ui.row().w_fill().items_end().gap(12).children(|ui| {
                ui.column().gap(4).children(|ui| {
                    label(ui, t, "算法");
                    let mut index = self.algorithm;
                    let options: Vec<(usize, &str)> = ALGORITHMS
                        .iter()
                        .enumerate()
                        .map(|(i, a)| (i, a.label()))
                        .collect();
                    if ui.select(&mut index, &options).w(240).changed() {
                        self.algorithm = index;
                        run = true;
                    }
                });
                ui.column().w_fill().gap(4).children(|ui| {
                    label(ui, t, "口令");
                    if ui
                        .text_input(&mut self.phrase)
                        .w_fill()
                        .revealable()
                        .placeholder("口令只用于派生密钥，不会被保存")
                        .response()
                        .changed()
                    {
                        run = true;
                    }
                });
                if ui.button(if self.tab == 0 { "加密" } else { "解密" })
                    .primary()
                    .small()
                    .clicked()
                {
                    run = true;
                }
            });

            label(ui, t, if self.tab == 0 { "明文" } else { "密文" });
            if ui
                .text_input(&mut self.input)
                .multiline(5)
                .w_fill()
                .placeholder(if self.tab == 0 {
                    "要加密的文本"
                } else {
                    "v1:算法:salt:iv:密文"
                })
                .response()
                .changed()
            {
                run = true;
            }

            ui.row().w_fill().items_center().gap(10).children(|ui| {
                heading(ui, t, if self.tab == 0 { "密文" } else { "明文" });
                ui.spacer();
                if ui.button("复制结果").small().clicked() {
                    ui.copy_text(self.output.clone());
                    self.copied = true;
                    ui.request_repaint();
                }
                if self.copied {
                    ui.text("已复制到剪贴板")
                        .text_size(font_px(9.0))
                        .text_color(t.link);
                }
            });
            ui.text_input(&mut self.output)
                .multiline(5)
                .mono()
                .read_only()
                .w_fill()
                .placeholder("结果会显示在这里");

            if !self.error.is_empty() {
                ui.text(&self.error)
                    .text_size(font_px(10.0))
                    .text_color(t.danger);
            }
            ui.text(format!(
                "格式 {}:算法:salt:iv:密文（各段 Base64），PBKDF2-HMAC-SHA256 {ITERATIONS} 次派生密钥。",
                VERSION
            ))
            .text_size(font_px(9.0))
            .text_color(t.muted);
            ui.text("这是本工具自己的格式，不兼容 crypto-js；RC4 与 3DES 仅为兼容旧系统保留。")
                .text_size(font_px(9.0))
                .text_color(t.muted);
        });
        if run {
            self.run();
            ui.request_repaint();
        }
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(CypherPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pbkdf2_matches_known_vector() {
        // RFC 7914 附带的 PBKDF2-HMAC-SHA256 测试向量。
        let out = pbkdf2_sha256(b"passwd", b"salt", 1, 64);
        assert_eq!(
            to_hex(&out),
            "55ac046e56e3089fec1691c22544b605f94185216dde0465e68b9d57c20dacbc\
49ca9cccf179b645991664b39d77ef317c71b845b1e30bd509112041d3a19783"
        );
        assert_ne!(
            pbkdf2_sha256(b"passwd", b"salt", 2, 32),
            pbkdf2_sha256(b"passwd", b"salt", 1, 32)
        );
        assert_eq!(pbkdf2_sha256(b"p", b"s", 3, 32).len(), 32);
    }

    #[test]
    fn every_algorithm_round_trips() {
        for algorithm in ALGORITHMS {
            let cipher =
                encrypt(algorithm, "口令 with space", "中文明文 🚀 hello").expect("加密应当成功");
            assert!(cipher.starts_with("v1:"), "{cipher}");
            assert!(cipher.contains(algorithm.id()));
            let plain = decrypt("口令 with space", &cipher).expect("解密应当成功");
            assert_eq!(plain, "中文明文 🚀 hello", "{} 往返失败", algorithm.id());
            let again = encrypt(algorithm, "口令 with space", "中文明文 🚀 hello").unwrap();
            assert_ne!(cipher, again);
        }
    }

    #[test]
    fn wrong_phrase_and_tampering_are_reported() {
        let cipher = encrypt(Algorithm::Aes256Cbc, "right", "secret").expect("加密应当成功");
        let message = decrypt("wrong", &cipher).expect_err("口令不对要报错");
        assert!(!message.is_empty());
        let message = decrypt("right", "v1:aes-256-cbc:bad").expect_err("段数不对要报错");
        assert!(message.contains("五段"));
        let message =
            decrypt("right", "v2:aes-256-cbc:AAAA:BBBB:CCCC").expect_err("版本不对要报错");
        assert!(message.contains("只认 v1"));
    }

    #[test]
    fn rejects_empty_inputs_and_bad_algorithm() {
        assert!(encrypt(Algorithm::Rc4, "", "x").is_err());
        assert!(encrypt(Algorithm::Rc4, "pw", "").is_err());
        assert!(decrypt("", "v1:rc4:::").is_err());
        let message = Algorithm::from_id("blowfish").expect_err("未知算法要报错");
        assert!(message.contains("不受支持"));
    }

    #[test]
    fn envelope_round_trips_through_text() {
        let envelope = Envelope {
            version: VERSION.to_string(),
            algorithm: "rc4".to_string(),
            salt: vec![1, 2, 3],
            iv: Vec::new(),
            payload: vec![0xFF, 0x00, 0x10],
        };
        let text = envelope.encode();
        assert_eq!(Envelope::decode(&text).unwrap(), envelope);
        assert!(Envelope::decode("nope").is_err());
    }

    fn to_hex(bytes: &[u8]) -> String {
        let mut out = String::new();
        for byte in bytes {
            out.push(char::from_digit((byte >> 4) as u32, 16).unwrap());
            out.push(char::from_digit((byte & 0x0F) as u32, 16).unwrap());
        }
        out
    }
}
