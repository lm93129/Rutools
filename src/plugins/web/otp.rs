//! OTP 生成与校验：按 RFC 4226（HOTP）与 RFC 6238（TOTP）自实现 Base32 与 HMAC 摘要。

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use cpui::Ui;
use hmac::{Hmac, Mac};
use sha1::Sha1;
use sha2::{Sha256, Sha512};

use crate::plugins::Page;
use crate::plugins::web::common::field_row;
use crate::theme::{Tokens, font_px};

/// 摘要算法。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Algorithm {
    Sha1,
    Sha256,
    Sha512,
}

impl Algorithm {
    pub fn label(self) -> &'static str {
        match self {
            Algorithm::Sha1 => "SHA-1",
            Algorithm::Sha256 => "SHA-256",
            Algorithm::Sha512 => "SHA-512",
        }
    }

    pub const ALL: [Algorithm; 3] = [Algorithm::Sha1, Algorithm::Sha256, Algorithm::Sha512];
}

const BASE32_ALPHABET: &[u8; 32] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

/// 解码 Base32（RFC 4648）；忽略空格、连字符与末尾 `=`，小写按大写处理。
pub fn base32_decode(input: &str) -> Result<Vec<u8>, String> {
    let mut buffer: u32 = 0;
    let mut bits = 0u32;
    let mut out = Vec::new();
    let mut count = 0usize;
    for ch in input.chars() {
        if ch.is_whitespace() || ch == '-' {
            continue;
        }
        if ch == '=' {
            break;
        }
        let upper = ch.to_ascii_uppercase();
        let value = BASE32_ALPHABET
            .iter()
            .position(|&c| c as char == upper)
            .ok_or_else(|| format!("不是合法的 Base32 字符：{ch}"))?;
        buffer = (buffer << 5) | value as u32;
        bits += 5;
        count += 1;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
            buffer &= (1 << bits) - 1;
        }
    }
    if count == 0 {
        return Err("Base32 密钥为空".to_string());
    }
    Ok(out)
}

/// 编码 Base32（不带填充），用于展示随机密钥。
#[allow(dead_code)]
pub fn base32_encode(bytes: &[u8]) -> String {
    let mut out = String::new();
    let mut buffer: u32 = 0;
    let mut bits = 0u32;
    for &byte in bytes {
        buffer = (buffer << 8) | byte as u32;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(BASE32_ALPHABET[((buffer >> bits) & 0x1F) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(BASE32_ALPHABET[((buffer << (5 - bits)) & 0x1F) as usize] as char);
    }
    out
}

/// 计算 HMAC 摘要。
fn hmac_digest(algorithm: Algorithm, key: &[u8], message: &[u8]) -> Vec<u8> {
    match algorithm {
        Algorithm::Sha1 => {
            let mut mac = <Hmac<Sha1> as Mac>::new_from_slice(key).expect("HMAC 接受任意长度密钥");
            mac.update(message);
            mac.finalize().into_bytes().to_vec()
        }
        Algorithm::Sha256 => {
            let mut mac =
                <Hmac<Sha256> as Mac>::new_from_slice(key).expect("HMAC 接受任意长度密钥");
            mac.update(message);
            mac.finalize().into_bytes().to_vec()
        }
        Algorithm::Sha512 => {
            let mut mac =
                <Hmac<Sha512> as Mac>::new_from_slice(key).expect("HMAC 接受任意长度密钥");
            mac.update(message);
            mac.finalize().into_bytes().to_vec()
        }
    }
}

/// 按 RFC 4226 的动态截断取出 31 位整数。
pub fn truncate(digest: &[u8]) -> u32 {
    let offset = (digest[digest.len() - 1] & 0x0F) as usize;
    let bytes = &digest[offset..offset + 4];
    u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) & 0x7FFF_FFFF
}

/// 生成 HOTP 码；`digits` 只接受 6 或 8。
pub fn hotp(
    secret: &[u8],
    counter: u64,
    digits: u32,
    algorithm: Algorithm,
) -> Result<String, String> {
    if secret.is_empty() {
        return Err("密钥不能为空".to_string());
    }
    if digits != 6 && digits != 8 {
        return Err("位数只能是 6 或 8".to_string());
    }
    let digest = hmac_digest(algorithm, secret, &counter.to_be_bytes());
    let value = truncate(&digest) % 10u32.pow(digits);
    Ok(format!("{value:0width$}", width = digits as usize))
}

/// 当前 Unix 时间对应的 TOTP 计数。
pub fn time_counter(now: u64, period: u64) -> Result<u64, String> {
    if period == 0 {
        return Err("时间周期必须大于 0".to_string());
    }
    Ok(now / period)
}

/// 生成 TOTP 码。
pub fn totp(
    secret: &[u8],
    now: u64,
    period: u64,
    digits: u32,
    algorithm: Algorithm,
) -> Result<String, String> {
    hotp(secret, time_counter(now, period)?, digits, algorithm)
}

/// 距离下一个码还有多少秒（1–period）。
pub fn seconds_left(now: u64, period: u64) -> u64 {
    if period == 0 {
        return 0;
    }
    period - (now % period)
}

/// 校验用户输入的码；允许两侧空格。
pub fn verify(expected: &str, input: &str) -> bool {
    let input = input.trim();
    !input.is_empty() && expected.eq_ignore_ascii_case(input)
}

/// 校验时允许前后各偏移几个周期（时钟漂移容错）。
pub fn verify_with_drift(
    secret: &[u8],
    code: &str,
    now: u64,
    period: u64,
    digits: u32,
    algorithm: Algorithm,
    window: u64,
) -> Result<bool, String> {
    let counter = time_counter(now, period)?;
    for offset in 0..=window {
        for candidate in [counter.saturating_sub(offset), counter + offset] {
            let expected = hotp(secret, candidate, digits, algorithm)?;
            if verify(&expected, code) {
                return Ok(true);
            }
        }
    }
    Ok(false)
}

fn now_seconds() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// OTP 页面状态。
pub struct OtpPage {
    secret_text: String,
    digits: u32,
    period: u64,
    algorithm: Algorithm,
    counter: String,
    check_input: String,
    check_result: String,
    check_ok: bool,
    code: String,
    error: String,
    copied: bool,
}

impl OtpPage {
    pub fn new() -> Self {
        let mut page = Self {
            secret_text: "JBSWY3DPEHPK3PXP".to_string(),
            digits: 6,
            period: 30,
            algorithm: Algorithm::Sha1,
            counter: "0".to_string(),
            check_input: String::new(),
            check_result: String::new(),
            check_ok: false,
            code: String::new(),
            error: String::new(),
            copied: false,
        };
        page.run();
        page
    }

    fn secret_bytes(&self) -> Result<Vec<u8>, String> {
        base32_decode(&self.secret_text)
    }

    fn run(&mut self) {
        self.copied = false;
        let secret = match self.secret_bytes() {
            Ok(bytes) => bytes,
            Err(message) => {
                self.code.clear();
                self.error = message;
                return;
            }
        };
        match totp(
            &secret,
            now_seconds(),
            self.period,
            self.digits,
            self.algorithm,
        ) {
            Ok(code) => {
                self.code = code;
                self.error.clear();
            }
            Err(message) => {
                self.code.clear();
                self.error = message;
            }
        }
    }

    fn run_check(&mut self) {
        self.check_ok = false;
        self.check_result.clear();
        let secret = match self.secret_bytes() {
            Ok(bytes) => bytes,
            Err(message) => {
                self.check_result = message;
                return;
            }
        };
        match verify_with_drift(
            &secret,
            &self.check_input,
            now_seconds(),
            self.period,
            self.digits,
            self.algorithm,
            1,
        ) {
            Ok(true) => {
                self.check_ok = true;
                self.check_result = "校验通过：这个码当前有效".to_string();
            }
            Ok(false) => {
                self.check_result =
                    "校验失败：码不匹配，或已超出前后各 1 个周期的容错窗口".to_string();
            }
            Err(message) => self.check_result = message,
        }
    }
}

impl Default for OtpPage {
    fn default() -> Self {
        Self::new()
    }
}

impl Page for OtpPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        let now = now_seconds();
        let left = seconds_left(now, self.period);
        // 每秒刷新一次，让剩余秒数与验证码保持同步。
        ui.request_repaint_after(Duration::from_millis(500));

        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                ui.text("密钥（Base32）")
                    .text_size(font_px(10.0))
                    .text_color(t.muted);
                if ui
                    .text_input(&mut self.secret_text)
                    .placeholder("例如 JBSWY3DPEHPK3PXP")
                    .clearable()
                    .response()
                    .changed()
                {
                    self.run();
                }
            });

            ui.row().w_fill().items_center().gap(8).children(|ui| {
                ui.text("算法")
                    .text_size(font_px(10.0))
                    .text_color(t.muted);
                for algorithm in Algorithm::ALL {
                    if crate::plugins::kit::chip(ui, t, algorithm.label(), self.algorithm == algorithm) {
                        self.algorithm = algorithm;
                        self.run();
                        ui.request_repaint();
                    }
                }
                ui.separator();
                ui.text("位数")
                    .text_size(font_px(10.0))
                    .text_color(t.muted);
                for digits in [6u32, 8] {
                    let label = format!("{digits} 位");
                    if crate::plugins::kit::chip(ui, t, &label, self.digits == digits) {
                        self.digits = digits;
                        self.run();
                        ui.request_repaint();
                    }
                }
                ui.separator();
                ui.text("周期（秒）")
                    .text_size(font_px(10.0))
                    .text_color(t.muted);
                for period in [30u64, 60] {
                    let label = format!("{period}");
                    if crate::plugins::kit::chip(ui, t, &label, self.period == period) {
                        self.period = period;
                        self.run();
                        ui.request_repaint();
                    }
                }
            });

            ui.separator();

            ui.row().w_fill().items_center().gap(14).children(|ui| {
                ui.text(if self.code.is_empty() { "------" } else { &self.code })
                    .text_size(font_px(28.0))
                    .font_weight(t.title_weight())
                    .text_color(t.primary)
                    .selectable();
                ui.column().gap(2).children(|ui| {
                    ui.text(format!("{left} 秒后刷新"))
                        .text_size(font_px(10.0))
                        .text_color(t.muted);
                    ui.text(format!("当前计数 {}", now / self.period.max(1)))
                        .text_size(font_px(9.0))
                        .text_color(t.muted);
                });
                ui.spacer();
                if ui.button("复制验证码").small().clicked() {
                    ui.copy_text(self.code.clone());
                    self.copied = true;
                }
                if self.copied {
                    ui.text("已复制")
                        .text_size(font_px(9.0))
                        .text_color(t.link);
                }
            });

            if !self.error.is_empty() {
                ui.text(&self.error)
                    .text_size(font_px(10.0))
                    .text_color(t.danger);
            }

            ui.separator();

            ui.scroll().w_fill().h_fill().children(|ui| {
                ui.column().w_fill().gap(8).children(|ui| {
                    ui.text("校验输入的验证码")
                        .text_size(font_px(11.0))
                        .font_weight(t.title_weight())
                        .text_color(t.text);
                    ui.row().w_fill().items_center().gap(8).children(|ui| {
                        if ui
                            .text_input(&mut self.check_input)
                            .placeholder("输入 6 位或 8 位验证码")
                            .clearable()
                            .response()
                            .changed()
                        {
                            self.check_result.clear();
                        }
                        if ui.button("校验").small().clicked() {
                            self.run_check();
                        }
                    });
                    if !self.check_result.is_empty() {
                        ui.text(&self.check_result)
                            .text_size(font_px(10.0))
                            .text_color(if self.check_ok { t.ok } else { t.danger });
                    }

                    ui.separator();
                    ui.text("HOTP 计数器（用于计数器模式，逐次递增）")
                        .text_size(font_px(11.0))
                        .font_weight(t.title_weight())
                        .text_color(t.text);
                    ui.row().w_fill().items_center().gap(8).children(|ui| {
                        if ui
                            .text_input(&mut self.counter)
                            .placeholder("0")
                            .w(cpui::Sizing::Fixed(140.0))
                            .response()
                            .changed()
                        {
                            ui.request_repaint();
                        }
                        if ui.button("+1").ghost().small().clicked() {
                            let next = self.counter.trim().parse::<u64>().unwrap_or(0) + 1;
                            self.counter = next.to_string();
                        }
                    });
                    let hotp_text = self
                        .counter
                        .trim()
                        .parse::<u64>()
                        .map_err(|_| "计数器需要是 0 或正整数".to_string())
                        .and_then(|counter| {
                            let secret = base32_decode(&self.secret_text)?;
                            hotp(&secret, counter, self.digits, self.algorithm)
                        })
                        .unwrap_or_else(|message| format!("无法生成：{message}"));
                    field_row(ui, t, "HOTP 结果", &hotp_text);

                    ui.separator();
                    crate::plugins::kit::note(
                        ui,
                        t,
                        "TOTP 用当前 Unix 时间除以周期得到计数，HOTP 用你填的计数器；校验允许前后各 1 个周期的时钟漂移。密钥只在本机参与计算。",
                    );
                });
            });
        });
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(OtpPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base32_decodes_rfc4648_vectors() {
        assert_eq!(
            base32_decode("JBSWY3DPEHPK3PXP").unwrap(),
            b"Hello!\xDE\xAD\xBE\xEF"
        );
        assert_eq!(base32_decode("MZXW6===").unwrap(), b"foo");
        assert_eq!(base32_decode("mzxw 6===").unwrap(), b"foo");
        assert_eq!(base32_encode(b"foo"), "MZXW6");
        assert_eq!(base32_encode(b"Hello!\xDE\xAD\xBE\xEF"), "JBSWY3DPEHPK3PXP");
    }

    #[test]
    fn base32_rejects_empty_and_invalid() {
        assert!(base32_decode("").unwrap_err().contains("为空"));
        assert!(base32_decode("ABC1").unwrap_err().contains("Base32"));
    }

    #[test]
    fn hotp_matches_rfc4226_vectors() {
        let secret = b"12345678901234567890";
        let expected = [
            "755224", "287082", "359152", "969429", "338314", "254676", "287922", "162583",
            "399871", "520489",
        ];
        for (counter, code) in expected.iter().enumerate() {
            assert_eq!(
                hotp(secret, counter as u64, 6, Algorithm::Sha1).unwrap(),
                *code
            );
        }
    }

    #[test]
    fn totp_matches_rfc6238_vectors() {
        // RFC 6238 的 8 位示例：密钥 12345678901234567890。
        let secret = b"12345678901234567890";
        assert_eq!(
            totp(secret, 59, 30, 8, Algorithm::Sha1).unwrap(),
            "94287082"
        );
        assert_eq!(
            totp(secret, 1111111109, 30, 8, Algorithm::Sha1).unwrap(),
            "07081804"
        );
        assert_eq!(
            totp(secret, 1234567890, 30, 8, Algorithm::Sha1).unwrap(),
            "89005924"
        );
    }

    #[test]
    fn digits_and_period_are_validated() {
        assert!(
            hotp(b"k", 0, 7, Algorithm::Sha1)
                .unwrap_err()
                .contains("6 或 8")
        );
        assert!(
            hotp(b"", 0, 6, Algorithm::Sha1)
                .unwrap_err()
                .contains("不能为空")
        );
        assert!(time_counter(59, 0).unwrap_err().contains("必须大于 0"));
        assert_eq!(seconds_left(59, 30), 1);
        assert_eq!(seconds_left(30, 30), 30);
    }

    #[test]
    fn verify_accepts_trim_and_drift() {
        assert!(verify("123456", " 123456 "));
        assert!(!verify("123456", "654321"));
        assert!(!verify("123456", ""));
        let secret = b"12345678901234567890";
        let code = totp(secret, 59, 30, 6, Algorithm::Sha1).unwrap();
        assert!(verify_with_drift(secret, &code, 59, 30, 6, Algorithm::Sha1, 1).unwrap());
        assert!(verify_with_drift(secret, &code, 89, 30, 6, Algorithm::Sha1, 1).unwrap());
        assert!(!verify_with_drift(secret, "000000", 59, 30, 6, Algorithm::Sha1, 0).unwrap());
    }
}
