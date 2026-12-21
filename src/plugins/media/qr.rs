//! 二维码生成插件：用 qrcode crate 编码，Canvas 直接绘制模块。

use cpui::{Color, Rect, Sizing, Ui};
use qrcode::QrCode;
use qrcode::types::Color as ModuleColor;

use crate::theme::{Tokens, font_px};

pub struct QrState {
    pub text: String,
    pub error: String,
    pub copied: bool,
    code: Option<QrCode>,
}

impl QrState {
    pub fn new() -> Self {
        Self {
            text: String::new(),
            error: String::new(),
            copied: false,
            code: None,
        }
    }

    fn refresh(&mut self) {
        self.copied = false;
        if self.text.trim().is_empty() {
            self.code = None;
            self.error.clear();
            return;
        }
        match QrCode::new(self.text.as_bytes()) {
            Ok(code) => {
                self.code = Some(code);
                self.error.clear();
            }
            Err(e) => {
                self.code = None;
                self.error = format!("无法生成：{e}");
            }
        }
    }

    pub fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        let text = t.text;
        let muted = t.muted;
        let border = t.line;
        let error = t.danger;
        let accent = t.link;

        ui.row().w_fill().h_fill().gap(18).children(|ui| {
            ui.column().w(300).h_fill().gap(8).children(|ui| {
                ui.text("内容")
                    .text_size(font_px(12.0))
                    .font_weight(t.title_weight())
                    .letter_spacing(t.title_tracking())
                    .text_color(text);
                let input = ui
                    .text_input(&mut self.text)
                    .multiline(3)
                    .placeholder("输入网址、文本或任意内容")
                    .w_fill()
                    .response();
                if input.changed() {
                    self.refresh();
                }
                ui.row()
                    .w_fill()
                    .items_center()
                    .justify_between()
                    .children(|ui| {
                        ui.text(format!("{} 字符", self.text.chars().count()))
                            .text_size(font_px(10.0))
                            .text_color(muted);
                        if !self.text.is_empty() && ui.button("清空").ghost().small().clicked() {
                            self.text.clear();
                            self.refresh();
                            ui.request_repaint();
                        }
                    });
                if !self.error.is_empty() {
                    ui.text(&self.error)
                        .text_size(font_px(11.0))
                        .text_color(error);
                } else if self.code.is_some() {
                    let width = self.code.as_ref().map(|c| c.width()).unwrap_or(0);
                    ui.text(format!("{width}×{width} 模块 · 中等纠错 · 实时更新"))
                        .text_size(font_px(10.0))
                        .text_color(muted);
                } else {
                    ui.text("输入内容后自动生成二维码")
                        .text_size(font_px(11.0))
                        .text_color(muted);
                }
                ui.spacer();
                if ui.button("复制内容").w_fill().clicked() {
                    ui.copy_text(self.text.clone());
                    self.copied = true;
                    ui.request_repaint();
                }
                if self.copied {
                    ui.text("已复制到剪贴板")
                        .text_size(font_px(10.0))
                        .text_color(accent);
                }
                ui.text("二维码为本地生成，不上传内容")
                    .text_size(font_px(9.0))
                    .text_color(muted);
            });

            ui.column()
                .w_fill()
                .h_fill()
                .items_center()
                .justify_center()
                .children(|ui| {
                    ui.column()
                        .p(10)
                        .rounded(t.radius)
                        .bg(Color::hex(0xFFFFFF))
                        .border(1, border)
                        .shadow(t.shadow_blur, t.shadow_offset, t.shadow)
                        .children(|ui| {
                            ui.canvas(Sizing::Fixed(300.0), Sizing::Fixed(300.0))
                                .paint(|p| {
                                    let (w, h) = p.size();
                                    p.rect(Rect::new(0.0, 0.0, w, h), Color::hex(0xFFFFFF));
                                    let Some(code) = self.code.as_ref() else {
                                        return;
                                    };
                                    let n = code.width();
                                    let total = (n + 8) as f32;
                                    let cell = w / total;
                                    let colors = code.to_colors();
                                    for y in 0..n {
                                        for x in 0..n {
                                            if colors[y * n + x] == ModuleColor::Dark {
                                                p.rect(
                                                    Rect::new(
                                                        (x as f32 + 4.0) * cell,
                                                        (y as f32 + 4.0) * cell,
                                                        cell + 0.25,
                                                        cell + 0.25,
                                                    ),
                                                    Color::hex(0x111111),
                                                );
                                            }
                                        }
                                    }
                                });
                        });
                    let label = if self.code.is_some() {
                        "扫描预览"
                    } else {
                        "等待输入"
                    };
                    ui.text(label).text_size(font_px(10.0)).text_color(muted);
                });
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_input_has_no_code() {
        let mut s = QrState::new();
        s.refresh();
        assert!(s.code.is_none());
        assert!(s.error.is_empty());
    }

    #[test]
    fn url_generates_code() {
        let mut s = QrState::new();
        s.text = "https://example.com/hello".to_string();
        s.refresh();
        let code = s.code.as_ref().expect("qr code");
        assert!(code.width() >= 21);
        assert!(s.error.is_empty());
    }

    #[test]
    fn too_long_input_reports_error() {
        let mut s = QrState::new();
        s.text = "a".repeat(5000);
        s.refresh();
        assert!(s.code.is_none());
        assert!(s.error.starts_with("无法生成"));
    }
}
