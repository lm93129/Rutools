//! SVG 占位符生成器：自定义宽高、背景/前景色与文字，输出可复制的 SVG 源码。

use cpui::Ui;

use crate::plugins::Page;
use crate::plugins::kit::{error, note, section, stat};
use crate::theme::{Tokens, font_px};

fn parse_dimension(text: &str) -> Result<u32, String> {
    let value: u32 = text
        .trim()
        .parse()
        .map_err(|_| format!("尺寸必须是正整数：{text}"))?;
    if !(1..=4000).contains(&value) {
        return Err(format!("尺寸超出 1–4000 的范围：{value}"));
    }
    Ok(value)
}

fn parse_color(text: &str) -> Result<String, String> {
    let trimmed = text.trim();
    let hex = trimmed.strip_prefix('#').unwrap_or(trimmed);
    if !(hex.len() == 3 || hex.len() == 6 || hex.len() == 8) {
        return Err(format!("颜色需为 3/6/8 位十六进制：{trimmed}"));
    }
    if !hex.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err(format!("颜色含非十六进制字符：{trimmed}"));
    }
    Ok(format!("#{}", hex.to_ascii_lowercase()))
}

fn escape_xml(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

/// 生成 SVG：文字居中，字号按画布短边推算，避免溢出。
pub fn build(width: u32, height: u32, bg: &str, fg: &str, text: &str) -> String {
    let font = (height.min(width) / 5).max(10);
    let mut svg = String::new();
    svg.push_str("<svg xmlns='http://www.w3.org/2000/svg' width='");
    svg.push_str(&width.to_string());
    svg.push_str("' height='");
    svg.push_str(&height.to_string());
    svg.push_str("' viewBox='0 0 ");
    svg.push_str(&width.to_string());
    svg.push(' ');
    svg.push_str(&height.to_string());
    svg.push_str("'>\n");
    svg.push_str("  <rect width='");
    svg.push_str(&width.to_string());
    svg.push_str("' height='");
    svg.push_str(&height.to_string());
    svg.push_str("' fill='");
    svg.push_str(bg);
    svg.push_str("'/>\n");
    let label = text.trim();
    if !label.is_empty() {
        let cx = width as f32 / 2.0;
        let cy = height as f32 / 2.0;
        svg.push_str("  <text x='");
        svg.push_str(&cx.to_string());
        svg.push_str("' y='");
        svg.push_str(&cy.to_string());
        svg.push_str("' fill='");
        svg.push_str(fg);
        svg.push_str("' font-family='system-ui, sans-serif' font-size='");
        svg.push_str(&font.to_string());
        svg.push_str("' text-anchor='middle' dominant-baseline='middle'>");
        svg.push_str(&escape_xml(label));
        svg.push_str("</text>\n");
    }
    svg.push_str("</svg>\n");
    svg
}

pub struct SvgPlaceholderPage {
    width: String,
    height: String,
    bg: String,
    fg: String,
    text: String,
    svg: String,
    error: String,
    copied: bool,
}

impl SvgPlaceholderPage {
    pub fn new() -> Self {
        Self {
            width: "640".to_string(),
            height: "360".to_string(),
            bg: "#eef2f7".to_string(),
            fg: "#475569".to_string(),
            text: "640 × 360".to_string(),
            svg: String::new(),
            error: String::new(),
            copied: false,
        }
    }

    fn refresh(&mut self) {
        self.copied = false;
        let result = parse_dimension(&self.width)
            .and_then(|w| parse_dimension(&self.height).map(|h| (w, h)))
            .and_then(|(w, h)| {
                let bg = parse_color(&self.bg)?;
                let fg = parse_color(&self.fg)?;
                Ok(build(w, h, &bg, &fg, &self.text))
            });
        match result {
            Ok(svg) => {
                self.svg = svg;
                self.error.clear();
            }
            Err(message) => {
                self.svg.clear();
                self.error = message;
            }
        }
    }
}

impl Page for SvgPlaceholderPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        let mut changed = false;
        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            ui.row().w_fill().gap(10).children(|ui| {
                for (label, value) in [
                    ("宽", &mut self.width),
                    ("高", &mut self.height),
                    ("背景色", &mut self.bg),
                    ("文字色", &mut self.fg),
                ] {
                    ui.column().gap(4).children(|ui| {
                        ui.text(label).text_size(font_px(10.0)).text_color(t.muted);
                        if ui.text_input(value).w(110).response().changed() {
                            changed = true;
                        }
                    });
                }
                ui.column().w_fill().gap(4).children(|ui| {
                    ui.text("占位文字")
                        .text_size(font_px(10.0))
                        .text_color(t.muted);
                    if ui
                        .text_input(&mut self.text)
                        .w_fill()
                        .placeholder("可留空")
                        .response()
                        .changed()
                    {
                        changed = true;
                    }
                });
            });
            if changed {
                self.refresh();
            }
            error(ui, t, &self.error);
            ui.row().w_fill().items_center().gap(10).children(|ui| {
                if ui.button("复制 SVG").small().clicked() && !self.svg.is_empty() {
                    ui.copy_text(self.svg.clone());
                    self.copied = true;
                }
                if self.copied {
                    ui.text("已复制到剪贴板")
                        .text_size(font_px(9.0))
                        .text_color(t.link);
                }
                ui.spacer();
                stat(ui, t, &format!("{} 字节", self.svg.len()));
            });
            section(ui, t, "SVG 源码");
            ui.scroll().w_fill().h_fill().children(|ui| {
                ui.column().w_fill().gap(4).children(|ui| {
                    for line in self.svg.lines() {
                        ui.text(line).text_size(font_px(11.0)).text_color(t.text);
                    }
                });
            });
            note(
                ui,
                t,
                "占位图直接内嵌在页面里即可使用；颜色支持 3/6/8 位十六进制。",
            );
        });
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(SvgPlaceholderPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_svg() {
        let svg = build(200, 100, "#fff", "#000", "hi");
        assert!(svg.starts_with("<svg"));
        assert!(svg.contains("width='200'"));
        assert!(svg.contains(">hi</text>"));
    }

    #[test]
    fn escapes_text() {
        assert_eq!(escape_xml("a<b&c\""), "a&lt;b&amp;c&quot;");
    }

    #[test]
    fn validates_inputs() {
        assert!(parse_dimension("0").is_err());
        assert!(parse_dimension("abc").is_err());
        assert_eq!(parse_dimension("320").unwrap(), 320);
        assert_eq!(parse_color("#ABC").unwrap(), "#abc");
        assert!(parse_color("#12345").is_err());
    }
}
