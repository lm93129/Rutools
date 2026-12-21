//! Basic Auth 生成器：用户名与密码拼成 `Authorization: Basic <base64>` 请求头。

use cpui::Ui;

use crate::plugins::Page;
use crate::plugins::converter::base64::encode_bytes;
use crate::plugins::kit::{copy_button, error, note, stat, text_area};
use crate::theme::{Tokens, font_px};

/// 按 RFC 7617 拼出「用户名:密码」的 Base64 凭据。
///
/// 用户名里出现冒号时拒绝：冒号是用户名与密码的分隔符，无法表达。
pub fn encode_credentials(user: &str, pass: &str) -> Result<String, String> {
    if user.is_empty() {
        return Err("用户名不能为空".to_string());
    }
    if user.contains(':') {
        return Err("用户名里不能出现冒号：冒号是用户名与密码的分隔符".to_string());
    }
    let plain = format!("{user}:{pass}");
    Ok(encode_bytes(plain.as_bytes(), false))
}

/// 完整的请求头行。
pub fn authorization_header(user: &str, pass: &str) -> Result<String, String> {
    let token = encode_credentials(user, pass)?;
    Ok(format!("Authorization: Basic {token}"))
}

/// curl 用法示例。
pub fn curl_example(user: &str, pass: &str) -> Result<String, String> {
    let token = encode_credentials(user, pass)?;
    Ok(format!(
        "curl -H \"Authorization: Basic {token}\" https://example.com"
    ))
}

/// Basic Auth 页面状态。
pub struct BasicAuthPage {
    user: String,
    pass: String,
    header: String,
    error: String,
    copied: bool,
}

impl BasicAuthPage {
    pub fn new() -> Self {
        Self {
            user: String::new(),
            pass: String::new(),
            header: String::new(),
            error: String::new(),
            copied: false,
        }
    }

    fn run(&mut self) {
        self.copied = false;
        if self.user.is_empty() && self.pass.is_empty() {
            self.header.clear();
            self.error.clear();
            return;
        }
        match authorization_header(&self.user, &self.pass) {
            Ok(value) => {
                self.header = value;
                self.error.clear();
            }
            Err(message) => {
                self.header.clear();
                self.error = message;
            }
        }
    }
}

impl Default for BasicAuthPage {
    fn default() -> Self {
        Self::new()
    }
}

impl Page for BasicAuthPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                if ui.button("示例").ghost().small().clicked() {
                    self.user = "api-user".to_string();
                    self.pass = "p@ss w0rd".to_string();
                    self.run();
                    ui.request_repaint();
                }
                if ui.button("清空").ghost().small().clicked() {
                    self.user.clear();
                    self.pass.clear();
                    self.header.clear();
                    self.error.clear();
                    self.copied = false;
                    ui.request_repaint();
                }
                ui.spacer();
                stat(ui, t, "凭据只在本机编码，不会发送到任何服务器");
            });

            ui.row().w_fill().gap(12).children(|ui| {
                ui.column().w_fill().gap(8).children(|ui| {
                    if text_area(ui, t, "用户名", &mut self.user, 1, "例如 api-user") {
                        self.run();
                    }
                    if text_area(ui, t, "密码", &mut self.pass, 1, "可留空") {
                        self.run();
                    }
                    let mut curl = match curl_example(&self.user, &self.pass) {
                        Ok(text) if !self.header.is_empty() => text,
                        _ => String::new(),
                    };
                    ui.column().w_fill().gap(5).children(|ui| {
                        ui.text("curl 用法")
                            .text_size(font_px(10.0))
                            .text_color(t.muted);
                        ui.text_input(&mut curl)
                            .multiline(3)
                            .read_only()
                            .w_fill()
                            .placeholder("填好用户名后显示");
                    });
                });

                ui.column().w_fill().gap(8).children(|ui| {
                    let mut header = self.header.clone();
                    ui.column().w_fill().gap(5).children(|ui| {
                        ui.text("请求头")
                            .text_size(font_px(10.0))
                            .text_color(t.muted);
                        ui.text_input(&mut header)
                            .multiline(3)
                            .read_only()
                            .w_fill()
                            .placeholder("Authorization: Basic ...");
                    });
                    let mut token = encode_credentials(&self.user, &self.pass).unwrap_or_default();
                    if self.header.is_empty() {
                        token.clear();
                    }
                    ui.column().w_fill().gap(5).children(|ui| {
                        ui.text("Base64 凭据（用于手写请求头）")
                            .text_size(font_px(10.0))
                            .text_color(t.muted);
                        ui.text_input(&mut token)
                            .read_only()
                            .w_fill()
                            .placeholder("base64(用户名:密码)");
                    });
                    copy_button(ui, t, &self.header, &mut self.copied);
                });
            });

            error(ui, t, &self.error);
            note(
                ui,
                t,
                "Basic 认证只是 Base64 编码，不是加密；必须配合 HTTPS 使用，否则凭据等同于明文传输。",
            );
        });
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(BasicAuthPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_rfc7617_credentials() {
        // RFC 7617 的示例：Aladdin / open sesame。
        assert_eq!(
            authorization_header("Aladdin", "open sesame").unwrap(),
            "Authorization: Basic QWxhZGRpbjpvcGVuIHNlc2FtZQ=="
        );
        assert_eq!(encode_credentials("user", "pass").unwrap(), "dXNlcjpwYXNz");
    }

    #[test]
    fn supports_empty_pass_and_utf8_user() {
        assert_eq!(encode_credentials("user", "").unwrap(), "dXNlcjo=");
        let token = encode_credentials("张三", "密码").unwrap();
        assert_eq!(token, encode_bytes("张三:密码".as_bytes(), false));
    }

    #[test]
    fn rejects_empty_user_and_colon_in_user() {
        assert!(
            encode_credentials("", "x")
                .unwrap_err()
                .contains("用户名不能为空")
        );
        assert!(encode_credentials("a:b", "x").unwrap_err().contains("冒号"));
        assert!(authorization_header("a:b", "x").is_err());
    }

    #[test]
    fn page_recomputes_and_clears_error() {
        let mut page = BasicAuthPage::new();
        page.user = "a:b".to_string();
        page.run();
        assert!(page.header.is_empty());
        assert!(!page.error.is_empty());
        page.user = "bob".to_string();
        page.pass = "pw".to_string();
        page.run();
        assert!(page.error.is_empty());
        assert!(page.header.starts_with("Authorization: Basic "));
    }
}
