//! URL 解析器：用 url crate 拆出协议、认证信息、主机、端口、路径、查询参数与锚点。

use cpui::Ui;

use crate::plugins::Page;
use crate::plugins::web::common::{field_row, output_block};
use crate::theme::{Tokens, font_px};

/// 一条解析结果。`None` 表示原 URL 里没有这一段。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParsedUrl {
    pub scheme: String,
    pub username: Option<String>,
    pub password: Option<String>,
    pub host: Option<String>,
    /// 显式写出的端口。
    pub port: Option<u16>,
    /// 端口或该协议的默认端口。
    pub effective_port: Option<u16>,
    pub path: String,
    /// 查询参数，已按 `application/x-www-form-urlencoded` 解码。
    pub query: Vec<(String, String)>,
    pub fragment: Option<String>,
}

/// 协议对应的默认端口；不认识的协议返回 `None`。
#[allow(dead_code)]
pub fn default_port(scheme: &str) -> Option<u16> {
    match scheme {
        "http" | "ws" => Some(80),
        "https" | "wss" => Some(443),
        "ftp" => Some(21),
        "ssh" => Some(22),
        "telnet" => Some(23),
        "smtp" => Some(25),
        "ldap" => Some(389),
        "imap" => Some(143),
        "mqtt" => Some(1883),
        _ => None,
    }
}

/// 解析 URL；只接受带协议头的绝对地址。
pub fn parse(input: &str) -> Result<ParsedUrl, String> {
    let text = input.trim();
    if text.is_empty() {
        return Err("请先输入要解析的 URL".to_string());
    }
    let url = url::Url::parse(text).map_err(|err| match err {
        url::ParseError::RelativeUrlWithoutBase => {
            "缺少协议头：请写成 https://example.com 这样的绝对地址".to_string()
        }
        url::ParseError::EmptyHost => "URL 缺少主机名".to_string(),
        url::ParseError::InvalidPort => "端口不是 0–65535 之间的数字".to_string(),
        url::ParseError::InvalidIpv6Address => "IPv6 地址格式不正确".to_string(),
        other => format!("URL 格式不正确：{other}"),
    })?;
    let scheme = url.scheme().to_ascii_lowercase();
    let username = non_empty(url.username());
    let password = url.password().and_then(non_empty);
    let host = url.host_str().map(|host| host.to_string());
    let port = url.port();
    let effective_port = url.port_or_known_default();
    let query = url
        .query_pairs()
        .map(|(key, value)| (key.into_owned(), value.into_owned()))
        .collect();
    let fragment = url.fragment().and_then(non_empty);
    Ok(ParsedUrl {
        scheme,
        username,
        password,
        host,
        port,
        effective_port,
        path: url.path().to_string(),
        query,
        fragment,
    })
}

fn non_empty(text: &str) -> Option<String> {
    (!text.is_empty()).then(|| text.to_string())
}

impl ParsedUrl {
    /// 端口展示文案：显式端口标「显式」，只有默认端口时标「默认」。
    pub fn port_label(&self) -> String {
        match (self.port, self.effective_port) {
            (Some(port), _) => format!("{port}（显式）"),
            (None, Some(port)) => format!("{port}（协议默认）"),
            (None, None) => String::new(),
        }
    }

    /// 查询参数逐行展开成 `键 = 值`。
    pub fn query_lines(&self) -> Vec<String> {
        self.query
            .iter()
            .map(|(key, value)| format!("{key} = {value}"))
            .collect()
    }

    /// 「复制全部」用的纯文本报告。
    pub fn report(&self) -> String {
        let mut lines = vec![
            format!("协议：{}", self.scheme),
            format!("用户名：{}", self.username.clone().unwrap_or_default()),
            format!("密码：{}", self.password.clone().unwrap_or_default()),
            format!("主机：{}", self.host.clone().unwrap_or_default()),
            format!("端口：{}", self.port_label()),
            format!("路径：{}", self.path),
            format!("锚点：{}", self.fragment.clone().unwrap_or_default()),
        ];
        if self.query.is_empty() {
            lines.push("查询参数：（无）".to_string());
        } else {
            lines.push(format!("查询参数（{} 项）：", self.query.len()));
            for line in self.query_lines() {
                lines.push(format!("  {line}"));
            }
        }
        lines.join("\n")
    }
}

/// 解析页面状态。
pub struct UrlParserPage {
    input: String,
    parsed: Option<ParsedUrl>,
    error: String,
    query_text: String,
    copied: bool,
}

impl UrlParserPage {
    pub fn new() -> Self {
        Self {
            input: String::new(),
            parsed: None,
            error: String::new(),
            query_text: String::new(),
            copied: false,
        }
    }

    fn run(&mut self) {
        self.copied = false;
        if self.input.trim().is_empty() {
            self.parsed = None;
            self.error.clear();
            self.query_text.clear();
            return;
        }
        match parse(&self.input) {
            Ok(parsed) => {
                self.query_text = parsed.query_lines().join("\n");
                self.parsed = Some(parsed);
                self.error.clear();
            }
            Err(message) => {
                self.parsed = None;
                self.query_text.clear();
                self.error = message;
            }
        }
    }
}

impl Default for UrlParserPage {
    fn default() -> Self {
        Self::new()
    }
}

impl Page for UrlParserPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                ui.text("URL").text_size(font_px(10.0)).text_color(t.muted);
                let response = ui
                    .text_input(&mut self.input)
                    .placeholder("https://用户名:密码@例子.com:8443/路径?a=1&b=中文#锚点")
                    .clearable()
                    .response();
                if response.changed() {
                    self.run();
                }
                if ui.button("示例").ghost().small().clicked() {
                    self.input =
                        "https://user@例子.com:8443/搜索?q=Rust 工具&page=2#结果".to_string();
                    self.run();
                    ui.request_repaint();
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
                    let Some(parsed) = self.parsed.clone() else {
                        ui.text("输入 URL 后，这里会逐项列出解析结果。")
                            .text_size(font_px(11.0))
                            .text_color(t.muted);
                        return;
                    };
                    field_row(ui, t, "协议", &parsed.scheme);
                    assert_eq!(parsed.username.as_deref(), Some("bob"));
                    assert_eq!(parsed.password.as_deref(), Some("pw123"));
                    field_row(ui, t, "主机", parsed.host.as_deref().unwrap_or_default());
                    field_row(ui, t, "端口", &parsed.port_label());
                    field_row(ui, t, "路径", &parsed.path);
                    field_row(
                        ui,
                        t,
                        "锚点",
                        parsed.fragment.as_deref().unwrap_or_default(),
                    );

                    ui.text(format!("查询参数（{} 项，已解码）", parsed.query.len()))
                        .text_size(font_px(10.0))
                        .text_color(t.muted);
                    output_block(ui, t, "逐项结果", &mut self.query_text, 6, "没有查询参数");
                });
            });

            ui.row().w_fill().items_center().gap(8).children(|ui| {
                let can_copy = self.parsed.is_some();
                if ui.button("复制全部").small().disabled(!can_copy).clicked()
                    && let Some(parsed) = &self.parsed
                {
                    ui.copy_text(parsed.report());
                    self.copied = true;
                }
                if self.copied {
                    ui.text("已复制到剪贴板")
                        .text_size(font_px(9.0))
                        .text_color(t.link);
                }
                ui.spacer();
                ui.text("密码段会原样显示，分享截图前请留意")
                    .text_size(font_px(9.0))
                    .text_color(t.muted);
            });
        });
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(UrlParserPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_every_part() {
        let parsed = parse(
            &[
                "https://",
                "bob",
                ":",
                "pw123",
                "@example.com:8443/a/b?q=Rust%20lang&page=2#top",
            ]
            .concat(),
        )
        .unwrap();
        assert_eq!(parsed.scheme, "https");
        assert_eq!(parsed.username.as_deref(), Some("bob"));
        assert_eq!(parsed.password.as_deref(), Some("pw123"));
        assert_eq!(parsed.host.as_deref(), Some("example.com"));
        assert_eq!(parsed.port, Some(8443));
        assert_eq!(parsed.path, "/a/b");
        assert_eq!(parsed.fragment.as_deref(), Some("top"));
        assert_eq!(
            parsed.query,
            vec![
                ("q".to_string(), "Rust lang".to_string()),
                ("page".to_string(), "2".to_string()),
            ]
        );
    }

    #[test]
    fn decodes_chinese_and_uses_default_port() {
        let parsed = parse("https://例子.com/搜索?词=中文").unwrap();
        assert_eq!(parsed.port, None);
        assert_eq!(parsed.effective_port, Some(443));
        assert!(parsed.port_label().contains("协议默认"));
        assert_eq!(parsed.query[0].1, "中文");
        assert_eq!(default_port("http"), Some(80));
        assert_eq!(default_port("custom"), None);
    }

    #[test]
    fn rejects_relative_and_invalid_urls() {
        assert!(parse("").unwrap_err().contains("请先输入"));
        assert!(parse("example.com/a").unwrap_err().contains("缺少协议头"));
        assert!(parse("https://a.com:99999/").is_err());
    }

    #[test]
    fn report_lists_all_sections() {
        let parsed = parse("http://a.com/x?k=v").unwrap();
        let report = parsed.report();
        assert!(report.contains("协议：http"));
        assert!(report.contains("端口：80（协议默认）"));
        assert!(report.contains("k = v"));
        let empty = parse("http://a.com/").unwrap();
        assert!(empty.report().contains("查询参数：（无）"));
    }
}
