//! 安全链接解码：还原 Outlook SafeLinks 等邮件安全网关包装过的真实地址。
//!
//! 常见包装形如 `https://xxx.safelinks.protection.outlook.com/?url=<编码后的真实地址>`，
//! 真实地址可能被编码多次，这里逐层解码到稳定为止。

use cpui::Ui;
use url::Url;

use crate::plugins::Page;
use crate::plugins::web::common::{field_row, output_block};
use crate::theme::{Tokens, font_px};

/// 最多解几层编码，防止构造出来的输入让循环停不下来。
const MAX_ROUNDS: usize = 6;

/// 解码结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Decoded {
    /// 是否是包装链接。
    pub wrapped: bool,
    /// 还原出的真实地址；非包装链接就是原文。
    pub target: String,
    /// 包装域名（非包装时为空）。
    pub wrapper: String,
    /// 解了几层编码。
    pub rounds: usize,
    /// 说明文本。
    pub note: String,
}

/// 把 `%XX` 与 `+` 都还原（邮件网关常用 `+` 表示空格）。
fn decode_once(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte == b'+' {
            out.push(b' ');
            index += 1;
            continue;
        }
        if byte == b'%' && index + 2 < bytes.len() {
            let hex = &input[index + 1..index + 3];
            if let Ok(value) = u8::from_str_radix(hex, 16) {
                out.push(value);
                index += 3;
                continue;
            }
        }
        out.push(byte);
        index += 1;
    }
    String::from_utf8(out).unwrap_or_else(|_| input.to_string())
}

/// 反复解码直到内容不再变化或达到上限。
pub fn decode_layers(input: &str) -> (String, usize) {
    let mut current = input.trim().to_string();
    let mut rounds = 0;
    while rounds < MAX_ROUNDS {
        let next = decode_once(&current);
        if next == current {
            break;
        }
        current = next;
        rounds += 1;
    }
    (current, rounds)
}

/// 从原始查询串里取出 `url`、`u`、`target` 等常见参数。
///
/// 这里刻意不用 `query_pairs`：它会自动解码一次，那样就数不清原始链接到底编了几层。
fn wrapper_target(url: &Url) -> Option<String> {
    const KEYS: [&str; 4] = ["url", "u", "target", "redirect"];
    let query = url.query()?;
    for pair in query.split('&') {
        let Some((key, value)) = pair.split_once('=') else {
            continue;
        };
        if KEYS.contains(&key.to_ascii_lowercase().as_str()) && !value.is_empty() {
            return Some(value.to_string());
        }
    }
    None
}

/// 判断主机名是否像邮件安全网关。
pub fn looks_like_wrapper(host: &str) -> bool {
    const NEEDLES: [&str; 6] = [
        "safelinks",
        "protection.outlook",
        "urldefense",
        "proofpoint",
        "linkprotect",
        "mimecast",
    ];
    let host = host.to_ascii_lowercase();
    NEEDLES.iter().any(|needle| host.contains(needle))
}

/// 解析输入链接。
pub fn decode(input: &str) -> Result<Decoded, String> {
    let text = input.trim();
    if text.is_empty() {
        return Err("请先粘贴要还原的链接".to_string());
    }
    let url = Url::parse(text).map_err(|err| match err {
        url::ParseError::RelativeUrlWithoutBase => {
            "缺少协议头：请粘贴完整的 http(s) 链接".to_string()
        }
        other => format!("链接格式不正确：{other}"),
    })?;
    let host = url.host_str().unwrap_or("").to_string();
    let Some(raw) = wrapper_target(&url) else {
        return Ok(Decoded {
            wrapped: false,
            target: text.to_string(),
            wrapper: String::new(),
            rounds: 0,
            note: "这看起来不是包装链接：没有找到 url / u / target 之类的跳转参数。".to_string(),
        });
    };
    let (target, rounds) = decode_layers(&raw);
    let wrapped = looks_like_wrapper(&host)
        || target.starts_with("http://")
        || target.starts_with("https://");
    let note = if target.starts_with("http://") || target.starts_with("https://") {
        format!("已还原真实链接，共解开 {rounds} 层编码。打开前请确认域名可信。")
    } else {
        format!("解出的内容不是完整 URL（共 {rounds} 层编码），请检查原始链接是否被截断。")
    };
    Ok(Decoded {
        wrapped,
        target,
        wrapper: host,
        rounds,
        note,
    })
}

/// 示例包装链接（Outlook SafeLinks 的典型结构）。
pub static SAMPLE: &str = "https://nam12.safelinks.protection.outlook.com/?url=https%3A%2F%2Fexample.com%2Fdocs%3Fid%3D42&data=05%7C01%7C&reserved=0";

/// 安全链接解码页面状态。
pub struct SafelinkPage {
    input: String,
    result: Option<Decoded>,
    error: String,
    copied: bool,
}

impl SafelinkPage {
    pub fn new() -> Self {
        Self {
            input: String::new(),
            result: None,
            error: String::new(),
            copied: false,
        }
    }

    fn run(&mut self) {
        self.copied = false;
        if self.input.trim().is_empty() {
            self.result = None;
            self.error.clear();
            return;
        }
        match decode(&self.input) {
            Ok(decoded) => {
                self.result = Some(decoded);
                self.error.clear();
            }
            Err(message) => {
                self.result = None;
                self.error = message;
            }
        }
    }
}

impl Default for SafelinkPage {
    fn default() -> Self {
        Self::new()
    }
}

impl Page for SafelinkPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                if ui.button("示例").ghost().small().clicked() {
                    self.input = SAMPLE.to_string();
                    self.run();
                    ui.request_repaint();
                }
                if ui.button("清空").ghost().small().clicked() {
                    self.input.clear();
                    self.result = None;
                    self.error.clear();
                    self.copied = false;
                    ui.request_repaint();
                }
                ui.spacer();
                ui.text("只做本地解码，不会访问链接")
                    .text_size(font_px(9.0))
                    .text_color(t.muted);
            });

            ui.column().w_fill().gap(5).children(|ui| {
                ui.text("包装后的链接")
                    .text_size(font_px(10.0))
                    .text_color(t.muted);
                if ui
                    .text_input(&mut self.input)
                    .multiline(3)
                    .placeholder("粘贴邮件里带 safelinks / urldefense 的链接")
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

            ui.scroll().w_fill().h_fill().children(|ui| {
                ui.column().w_fill().gap(6).children(|ui| {
                    let Some(result) = self.result.clone() else {
                        ui.text("粘贴链接后，这里会显示还原出的真实地址。")
                            .text_size(font_px(11.0))
                            .text_color(t.muted);
                        return;
                    };
                    field_row(ui, t, "是否包装", if result.wrapped { "是" } else { "否" });
                    field_row(ui, t, "包装域名", &result.wrapper);
                    field_row(ui, t, "解码层数", &result.rounds.to_string());
                    let mut target = result.target.clone();
                    output_block(ui, t, "真实链接", &mut target, 4, "还原结果");
                    ui.row().items_center().gap(8).children(|ui| {
                        if ui.button("复制真实链接").small().clicked() {
                            ui.copy_text(result.target.clone());
                            self.copied = true;
                        }
                        if self.copied {
                            ui.text("已复制到剪贴板")
                                .text_size(font_px(9.0))
                                .text_color(t.link);
                        }
                    });
                    ui.text(&result.note)
                        .text_size(font_px(10.0))
                        .text_color(t.muted);
                });
            });

            crate::plugins::kit::note(
                ui,
                t,
                "支持 safelinks.protection.outlook.com、urldefense（Proofpoint）、linkprotect 等常见网关；真实地址可能被编码多层，这里会逐层解开。",
            );
        });
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(SafelinkPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_outlook_safelink() {
        let decoded = decode(SAMPLE).unwrap();
        assert!(decoded.wrapped);
        assert_eq!(decoded.target, "https://example.com/docs?id=42");
        assert!(decoded.wrapper.contains("safelinks"));
        assert!(decoded.rounds >= 1);
    }

    #[test]
    fn decodes_multiple_layers() {
        let twice =
            "https://urldefense.proofpoint.com/v2/url?u=https%253A%252F%252Fexample.com%252Fa";
        let decoded = decode(twice).unwrap();
        assert_eq!(decoded.target, "https://example.com/a");
        assert_eq!(decoded.rounds, 2);
        let (plain, rounds) = decode_layers("abc");
        assert_eq!((plain.as_str(), rounds), ("abc", 0));
    }

    #[test]
    fn plain_links_are_reported_as_not_wrapped() {
        let decoded = decode("https://example.com/plain").unwrap();
        assert!(!decoded.wrapped);
        assert_eq!(decoded.target, "https://example.com/plain");
        assert!(decoded.note.contains("不是包装链接"));
        assert!(looks_like_wrapper("nam12.safelinks.protection.outlook.com"));
        assert!(!looks_like_wrapper("example.com"));
    }

    #[test]
    fn rejects_empty_and_relative_links() {
        assert!(decode("").unwrap_err().contains("请先粘贴"));
        assert!(decode("example.com/a").unwrap_err().contains("缺少协议头"));
    }
}
