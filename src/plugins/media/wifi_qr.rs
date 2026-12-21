//! WiFi 二维码：按 WIFI:T:...;S:...;P:...;; 规范编码，扫码即可加入网络。

use cpui::Ui;
use qrcode::QrCode;

use crate::plugins::Page;
use crate::plugins::kit::{error, note, section, stat};
use crate::plugins::media::qr_canvas;
use crate::theme::{Tokens, font_px};

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Security {
    Wpa,
    Wep,
    None,
}

impl Security {
    pub fn code(self) -> &'static str {
        match self {
            Security::Wpa => "WPA",
            Security::Wep => "WEP",
            Security::None => "nopass",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Security::Wpa => "WPA/WPA2",
            Security::Wep => "WEP",
            Security::None => "开放网络",
        }
    }
}

/// 转义 WiFi 规范里的特殊字符：`\` `;` `,` `:` `"`。
fn escape(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        if matches!(ch, '\\' | ';' | ',' | ':' | '"') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

/// 生成 WiFi 二维码内容；隐藏网络会附加 `H:true`。
pub fn payload(
    ssid: &str,
    password: &str,
    security: Security,
    hidden: bool,
) -> Result<String, String> {
    if ssid.trim().is_empty() {
        return Err("请输入网络名称（SSID）".to_string());
    }
    if security != Security::None && password.is_empty() {
        return Err("加密网络需要填写密码".to_string());
    }
    let mut out = format!("WIFI:T:{};S:{};", security.code(), escape(ssid));
    if security != Security::None {
        out.push_str(&format!("P:{};", escape(password)));
    }
    if hidden {
        out.push_str("H:true;");
    }
    out.push(';');
    Ok(out)
}

pub struct WifiQrPage {
    ssid: String,
    password: String,
    security: Security,
    hidden: bool,
    code: Option<QrCode>,
    payload: String,
    error: String,
}

impl WifiQrPage {
    pub fn new() -> Self {
        Self {
            ssid: String::new(),
            password: String::new(),
            security: Security::Wpa,
            hidden: false,
            code: None,
            payload: String::new(),
            error: String::new(),
        }
    }

    fn refresh(&mut self) {
        match payload(&self.ssid, &self.password, self.security, self.hidden) {
            Ok(text) => {
                self.payload = text.clone();
                match QrCode::new(text.as_bytes()) {
                    Ok(code) => {
                        self.code = Some(code);
                        self.error.clear();
                    }
                    Err(e) => {
                        self.code = None;
                        self.error = format!("内容过长，无法生成二维码：{e}");
                    }
                }
            }
            Err(message) => {
                self.payload.clear();
                self.code = None;
                self.error = message;
            }
        }
    }
}

impl Page for WifiQrPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        ui.row().w_fill().h_fill().gap(18).children(|ui| {
            ui.column().w(300).h_fill().gap(8).children(|ui| {
                section(ui, t, "网络信息");
                let mut changed = false;
                ui.column().w_fill().gap(4).children(|ui| {
                    ui.text("网络名称（SSID）")
                        .text_size(font_px(10.0))
                        .text_color(t.muted);
                    if ui
                        .text_input(&mut self.ssid)
                        .w_fill()
                        .placeholder("例如 rutools-5G")
                        .response()
                        .changed()
                    {
                        changed = true;
                    }
                });
                ui.column().w_fill().gap(4).children(|ui| {
                    ui.text("密码").text_size(font_px(10.0)).text_color(t.muted);
                    let mut input = ui.text_input(&mut self.password).w_fill();
                    input = if self.security == Security::None {
                        input
                    } else {
                        input.password()
                    };
                    if input.placeholder("开放网络可留空").response().changed() {
                        changed = true;
                    }
                });
                ui.text("加密方式")
                    .text_size(font_px(10.0))
                    .text_color(t.muted);
                ui.row().w_fill().gap(6).children(|ui| {
                    for option in [Security::Wpa, Security::Wep, Security::None] {
                        if crate::plugins::kit::chip(ui, t, option.label(), self.security == option)
                        {
                            self.security = option;
                            changed = true;
                        }
                    }
                });
                ui.row().items_center().gap(8).children(|ui| {
                    if ui
                        .checkbox(&mut self.hidden, "隐藏网络")
                        .response()
                        .changed()
                    {
                        changed = true;
                    }
                });
                if changed {
                    self.refresh();
                }
                error(ui, t, &self.error);
                ui.spacer();
                if !self.payload.is_empty() && ui.button("复制二维码内容").w_fill().clicked()
                {
                    ui.copy_text(self.payload.clone());
                }
                note(
                    ui,
                    t,
                    "扫码即加入网络；内容完全在本机生成，不上传 SSID 与密码。",
                );
            });
            ui.column()
                .w_fill()
                .h_fill()
                .items_center()
                .justify_center()
                .gap(8)
                .children(|ui| {
                    ui.column()
                        .p(10)
                        .rounded(t.radius)
                        .bg(cpui::Color::hex(0xFFFFFF))
                        .border(1, t.line)
                        .shadow(t.shadow_blur, t.shadow_offset, t.shadow)
                        .children(|ui| match &self.code {
                            Some(code) => qr_canvas::draw(ui, code, 280.0, 4),
                            None => {
                                ui.canvas(cpui::Sizing::Fixed(280.0), cpui::Sizing::Fixed(280.0))
                                    .paint(|p| {
                                        let (w, h) = p.size();
                                        p.rect(
                                            cpui::Rect::new(0.0, 0.0, w, h),
                                            cpui::Color::hex(0xFFFFFF),
                                        );
                                    });
                            }
                        });
                    stat(
                        ui,
                        t,
                        if self.code.is_some() {
                            "扫描预览"
                        } else {
                            "填写信息后生成"
                        },
                    );
                });
        });
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(WifiQrPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_payload() {
        assert_eq!(
            payload("home", "secret", Security::Wpa, false).unwrap(),
            "WIFI:T:WPA;S:home;P:secret;;"
        );
        assert_eq!(
            payload("home", "", Security::None, true).unwrap(),
            "WIFI:T:nopass;S:home;H:true;;"
        );
    }

    #[test]
    fn escapes_specials() {
        assert_eq!(escape("a;b,c:d\\e\"f"), "a\\;b\\,c\\:d\\\\e\\\"f");
    }

    #[test]
    fn validates_input() {
        assert!(payload("  ", "x", Security::Wpa, false).is_err());
        assert!(payload("home", "", Security::Wpa, false).is_err());
    }
}
