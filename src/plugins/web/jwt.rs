//! JWT 解析器：Base64URL 解开 header 与 payload，格式化 JSON 并解释时间字段。
//!
//! 只解析不验签：签名段仅原样展示，是否可信要由调用方用密钥自行验证。

use chrono::{Local, TimeZone};
use cpui::Ui;
use serde_json::Value;

use crate::plugins::Page;
use crate::plugins::web::common::{field_row, output_block};
use crate::theme::{Tokens, font_px};

/// 解析结果。
#[derive(Debug, Clone, PartialEq)]
pub struct Jwt {
    pub header: Value,
    pub payload: Value,
    pub signature: String,
}

/// Base64URL 解码；缺省填充自动补齐，拒绝非法字符。
pub fn base64url_decode(input: &str) -> Result<Vec<u8>, String> {
    let mut bits: u32 = 0;
    let mut count = 0u32;
    let mut out = Vec::new();
    for ch in input.chars() {
        if ch == '=' || ch.is_whitespace() {
            continue;
        }
        let value = match ch {
            'A'..='Z' => ch as u32 - 'A' as u32,
            'a'..='z' => ch as u32 - 'a' as u32 + 26,
            '0'..='9' => ch as u32 - '0' as u32 + 52,
            '-' => 62,
            '_' => 63,
            _ => return Err(format!("不是合法的 Base64URL 字符：{ch}")),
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
        2 => out.push((bits >> 4) as u8),
        3 => {
            out.push((bits >> 10) as u8);
            out.push(((bits >> 2) & 0xFF) as u8);
        }
        _ => return Err("Base64URL 段长度不合法".to_string()),
    }
    Ok(out)
}

/// 把一段 Base64URL 解成 JSON 值。
fn decode_json(segment: &str, label: &str) -> Result<Value, String> {
    let bytes = base64url_decode(segment).map_err(|err| format!("{label} 段解码失败：{err}"))?;
    let text = String::from_utf8(bytes).map_err(|_| format!("{label} 段不是合法的 UTF-8 文本"))?;
    serde_json::from_str(&text).map_err(|err| format!("{label} 段不是合法 JSON：{err}"))
}

/// 解析 JWT；必须正好 3 段。
pub fn parse(token: &str) -> Result<Jwt, String> {
    let trimmed = token.trim();
    if trimmed.is_empty() {
        return Err("请先粘贴 JWT".to_string());
    }
    let parts: Vec<&str> = trimmed.split('.').collect();
    if parts.len() != 3 {
        return Err(format!(
            "JWT 应该由 3 段组成（header.payload.signature），当前是 {} 段",
            parts.len()
        ));
    }
    Ok(Jwt {
        header: decode_json(parts[0], "header")?,
        payload: decode_json(parts[1], "payload")?,
        signature: parts[2].to_string(),
    })
}

/// 时间字段的解释：字段名、Unix 秒、本地时间与相对状态。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TimeClaim {
    pub name: &'static str,
    pub seconds: i64,
    pub local: String,
    pub status: String,
}

/// 从 payload 里取出 exp / iat / nbf 三个时间字段。
pub fn time_claims(payload: &Value, now: i64) -> Vec<TimeClaim> {
    let mut out = Vec::new();
    for (name, key) in [
        ("签发时间", "iat"),
        ("生效时间", "nbf"),
        ("过期时间", "exp"),
    ] {
        let Some(seconds) = payload.get(key).and_then(Value::as_i64) else {
            continue;
        };
        let local = match Local.timestamp_opt(seconds, 0).single() {
            Some(time) => time.format("%Y-%m-%d %H:%M:%S").to_string(),
            None => "超出可表示范围".to_string(),
        };
        let status = match key {
            "exp" => {
                if seconds <= now {
                    format!("已过期 {} ", humanize(now - seconds))
                } else {
                    format!("还有 {} 后过期", humanize(seconds - now))
                }
            }
            "nbf" => {
                if seconds > now {
                    format!("还要 {} 才生效", humanize(seconds - now))
                } else {
                    "已生效".to_string()
                }
            }
            _ => format!("距今 {} 前", humanize(now.saturating_sub(seconds))),
        };
        out.push(TimeClaim {
            name,
            seconds,
            local,
            status,
        });
    }
    out
}

/// 把秒数转成「x 天 y 小时」这类可读文本。
pub fn humanize(seconds: i64) -> String {
    let seconds = seconds.max(0);
    if seconds < 60 {
        return format!("{seconds} 秒");
    }
    let minutes = seconds / 60;
    if minutes < 60 {
        return format!("{minutes} 分钟");
    }
    let hours = minutes / 60;
    if hours < 24 {
        return format!("{hours} 小时 {} 分钟", minutes % 60);
    }
    let days = hours / 24;
    format!("{days} 天 {} 小时", hours % 24)
}

/// 签名算法名（header.alg）；缺失时给出提示。
pub fn algorithm(jwt: &Jwt) -> String {
    match jwt.header.get("alg").and_then(Value::as_str) {
        Some(alg) => alg.to_string(),
        None => "未声明（header 里没有 alg）".to_string(),
    }
}

/// JWT 页面状态。
pub struct JwtPage {
    algorithm: String,
    token: String,
    header_text: String,
    payload_text: String,
    signature: String,
    claims: Vec<TimeClaim>,
    error: String,
    copied: bool,
}

impl JwtPage {
    pub fn new() -> Self {
        Self {
            algorithm: String::new(),
            token: String::new(),
            header_text: String::new(),
            payload_text: String::new(),
            signature: String::new(),
            claims: Vec::new(),
            error: String::new(),
            copied: false,
        }
    }

    fn run(&mut self) {
        self.copied = false;
        if self.token.trim().is_empty() {
            self.header_text.clear();
            self.payload_text.clear();
            self.signature.clear();
            self.claims.clear();
            self.algorithm.clear();
            self.error.clear();
            return;
        }
        match parse(&self.token) {
            Ok(jwt) => {
                self.header_text =
                    serde_json::to_string_pretty(&jwt.header).unwrap_or_else(|_| String::new());
                self.payload_text =
                    serde_json::to_string_pretty(&jwt.payload).unwrap_or_else(|_| String::new());
                self.signature = jwt.signature.clone();
                self.claims = time_claims(&jwt.payload, Local::now().timestamp());
                self.algorithm = algorithm(&jwt);
                self.error.clear();
            }
            Err(message) => {
                self.header_text.clear();
                self.payload_text.clear();
                self.signature.clear();
                self.claims.clear();
                self.error = message;
            }
        }
    }
}

impl Default for JwtPage {
    fn default() -> Self {
        Self::new()
    }
}

impl Page for JwtPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        ui.column().w_fill().h_fill().gap(8).children(|ui| {
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                if ui.button("粘贴示例").ghost().small().clicked() {
                    self.token = SAMPLE.to_string();
                    self.run();
                    ui.request_repaint();
                }
                if ui.button("清空").ghost().small().clicked() {
                    self.token.clear();
                    self.run();
                    ui.request_repaint();
                }
                ui.spacer();
                ui.text("只解析结构，不校验签名")
                    .text_size(font_px(9.0))
                    .text_color(t.muted);
            });

            ui.column().w_fill().gap(5).children(|ui| {
                ui.text("JWT").text_size(font_px(10.0)).text_color(t.muted);
                if ui
                    .text_input(&mut self.token)
                    .multiline(3)
                    .placeholder("粘贴 header.payload.signature")
                    .clearable()
                    .response()
                    .changed()
                {
                    self.run();
                }
            });

            if !self.error.is_empty() {
                ui.text(&self.error)
                    .text_size(font_px(10.0))
                    .text_color(t.danger);
            }

            ui.separator();
            field_row(ui, t, "签名算法", &self.algorithm);

            ui.scroll().w_fill().h_fill().children(|ui| {
                ui.row().w_fill().gap(12).children(|ui| {
                    let mut header = self.header_text.clone();
                    output_block(ui, t, "Header", &mut header, 8, "header 段解析结果");
                    let mut payload = self.payload_text.clone();
                    output_block(ui, t, "Payload", &mut payload, 12, "payload 段解析结果");
                });

                if !self.claims.is_empty() {
                    ui.separator();
                    ui.text("时间字段")
                        .text_size(font_px(10.0))
                        .text_color(t.muted);
                    for claim in &self.claims {
                        ui.row().w_fill().items_center().gap(10).children(|ui| {
                            ui.text(claim.name)
                                .text_size(font_px(10.0))
                                .text_color(t.muted)
                                .w(cpui::Sizing::Fixed(72.0));
                            ui.text(&claim.local)
                                .text_size(font_px(11.0))
                                .text_color(t.text)
                                .w(cpui::Sizing::Fixed(180.0))
                                .selectable();
                            ui.text(&claim.status).text_size(font_px(10.0)).text_color(
                                if claim.status.contains("过期") {
                                    t.danger
                                } else {
                                    t.muted
                                },
                            );
                        });
                    }
                }

                if !self.signature.is_empty() {
                    ui.separator();
                    ui.row().w_fill().items_center().gap(8).children(|ui| {
                        ui.text("签名段")
                            .text_size(font_px(10.0))
                            .text_color(t.muted);
                        ui.text(&self.signature)
                            .text_size(font_px(10.0))
                            .text_color(t.muted)
                            .selectable();
                        ui.spacer();
                        if ui.button("复制签名").ghost().small().clicked() {
                            ui.copy_text(self.signature.clone());
                            self.copied = true;
                        }
                    });
                    if self.copied {
                        ui.text("已复制").text_size(font_px(9.0)).text_color(t.link);
                    }
                }
            });
        });
    }
}

/// 示例 JWT：header 与 payload 都是普通 JSON，签名段只是占位。
const SAMPLE: &str = concat!(
    "eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.",
    "eyJzdWIiOiIxMjM0NTY3ODkwIiwibmFtZSI6IkpvaG4gRG9lIiwiaWF0IjoxNTE2MjM5MDIyfQ.",
    "SflKxwRJSMeKKF2QT4fwpMeJf36POk6yJV_adQssw5c"
);

pub fn page() -> Box<dyn Page> {
    Box::new(JwtPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn base64url_decodes_without_padding() {
        assert_eq!(base64url_decode("eyJhIjoxfQ").unwrap(), b"{\"a\":1}");
        assert_eq!(base64url_decode("eyJhIjoxfQ==").unwrap(), b"{\"a\":1}");
        assert_eq!(base64url_decode("a-b_").unwrap().len(), 3);
    }

    #[test]
    fn base64url_rejects_bad_input() {
        assert!(base64url_decode("a$b").unwrap_err().contains("Base64URL"));
        assert!(base64url_decode("abcde").is_err());
    }

    #[test]
    fn parses_sample_token() {
        let jwt = parse(SAMPLE).unwrap();
        assert_eq!(algorithm(&jwt), "HS256");
        assert_eq!(
            jwt.payload.get("name").and_then(Value::as_str),
            Some("John Doe")
        );
        assert!(!jwt.signature.is_empty());
    }

    #[test]
    fn rejects_wrong_segment_count_and_bad_json() {
        assert!(parse("").unwrap_err().contains("请先粘贴"));
        assert!(parse("a.b").unwrap_err().contains("3 段"));
        assert!(parse("a.b.c.d").unwrap_err().contains("4 段"));
        assert!(parse("@@@.@@@.@@@").unwrap_err().contains("header 段"));
        // 能解出字节但不是 JSON。
        assert!(parse("YWJj.YWJj.c2ln").unwrap_err().contains("合法 JSON"));
    }

    #[test]
    fn explains_time_claims() {
        let payload = serde_json::json!({
            "iat": 1_600_000_000i64,
            "nbf": 1_600_000_100i64,
            "exp": 1_600_003_600i64
        });
        let claims = time_claims(&payload, 1_600_001_800);
        assert_eq!(claims.len(), 3);
        assert!(claims[0].status.contains("距今"));
        assert!(claims[1].status.contains("已生效"));
        assert!(claims[2].status.contains("还有"));
        let expired = time_claims(&serde_json::json!({ "exp": 1000 }), 2000);
        assert!(expired[0].status.contains("已过期"));
        assert!(time_claims(&serde_json::json!({}), 0).is_empty());
    }

    #[test]
    fn humanize_covers_each_scale() {
        assert_eq!(humanize(30), "30 秒");
        assert_eq!(humanize(120), "2 分钟");
        assert_eq!(humanize(3_600), "1 小时 0 分钟");
        assert_eq!(humanize(90_000), "1 天 1 小时");
        assert_eq!(humanize(-5), "0 秒");
    }
}
