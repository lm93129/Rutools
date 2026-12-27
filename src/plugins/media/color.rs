//! 屏幕取色插件：跟随光标的放大镜浮窗 + Win32 像素采样。

use cpui::{Color, Key, Options, Rect, Sizing, Ui, Window};

use crate::plugins::Page;
use crate::plugins::kit::chip;
use crate::theme::{Tokens, font_px};

pub fn loupe_window() -> Window {
    Window::named("loupe")
}

pub fn loupe_options() -> Options {
    // 位置必须在创建时给定：先显示再 SetWindowPos 会让 CPUI 停止重绘，浮窗只剩白底。
    let (x, y) = corner_position();
    crate::theme::ui_font(
        Options::new("rutools 取色")
            .size(176, 196)
            .position(x as f32, y as f32)
            .decorations(false)
            .always_on_top(true)
            .skip_taskbar(true)
            .resizable(false)
            .visible(true)
            // 常驻但不抢焦点：只在开始取色时 focus。
            .focused(false),
    )
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub fn hex(&self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }

    pub fn rgb(&self) -> String {
        format!("rgb({}, {}, {})", self.r, self.g, self.b)
    }

    pub fn hsl(&self) -> (u32, u32, u32) {
        let r = self.r as f32 / 255.0;
        let g = self.g as f32 / 255.0;
        let b = self.b as f32 / 255.0;
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let l = (max + min) / 2.0;
        let d = max - min;
        if d == 0.0 {
            return (0, 0, (l * 100.0).round() as u32);
        }
        let s = d / (1.0 - (2.0 * l - 1.0).abs());
        let h = if max == r {
            ((g - b) / d).rem_euclid(6.0)
        } else if max == g {
            (b - r) / d + 2.0
        } else {
            (r - g) / d + 4.0
        };
        (
            (h * 60.0).round() as u32 % 360,
            (s * 100.0).round() as u32,
            (l * 100.0).round() as u32,
        )
    }

    pub fn hsl_text(&self) -> String {
        let (h, s, l) = self.hsl();
        format!("hsl({h}, {s}%, {l}%)")
    }

    pub fn color(&self) -> Color {
        Color {
            r: self.r as f32 / 255.0,
            g: self.g as f32 / 255.0,
            b: self.b as f32 / 255.0,
            a: 1.0,
        }
    }
}

pub struct ColorState {
    pub picking: bool,
    pub current: Option<Rgb>,
    pub history: Vec<Rgb>,
    pub message: String,
    pub just_started: bool,
    pub show_loupe: bool,
    pub close_loupe: bool,
    /// 页签：0 屏幕取色，1 颜色格式转换。
    pub tab: usize,
    converter: Option<Box<dyn Page>>,
}

impl ColorState {
    pub fn new() -> Self {
        Self {
            picking: false,
            current: None,
            history: Vec::new(),
            message: String::new(),
            just_started: false,
            show_loupe: false,
            close_loupe: false,
            tab: 0,
            converter: None,
        }
    }

    pub fn start(&mut self) {
        self.picking = true;
        self.show_loupe = true;
        self.just_started = true;
        self.message = "移动鼠标选色，Enter 复制，Esc 取消".to_string();
    }

    pub fn finish(&mut self, ui: &mut Ui<'_>, keep: bool) {
        if keep && let Some(rgb) = self.current {
            ui.copy_text(rgb.hex());
            self.history.retain(|c| *c != rgb);
            self.history.insert(0, rgb);
            self.history.truncate(12);
            self.message = format!("已复制 {}", rgb.hex());
        } else {
            self.message = "已取消取色".to_string();
        }
        self.picking = false;
        self.close_loupe = true;
        // 浮窗里的操作要交给 App::update 去换窗，先唤醒一帧。
        ui.waker().wake();
    }

    /// 取色浮窗：跟随光标、绘制 9×9 放大镜，Enter 复制、Esc 取消。
    pub fn loupe_ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        // 常驻低频重绘：取色开始时能在几十毫秒内跟上光标。
        ui.request_repaint_after(std::time::Duration::from_millis(24));
        if !self.picking {
            return;
        }
        if ui.take_key(Key::Escape) {
            self.finish(ui, false);
            return;
        }
        if ui.take_key(Key::Enter) || ui.take_key(Key::Space) {
            self.finish(ui, true);
            return;
        }

        let cursor = cursor_position();
        if let Some((x, y)) = cursor {
            self.current = sample_pixel(x, y);
        }
        ui.request_repaint_after(std::time::Duration::from_millis(16));

        let text = t.text;
        let muted = t.muted;
        let border = t.line;
        let center = self.current;

        ui.stack().fill().children(|ui| {
            crate::ui::paint_backdrop(ui, t);
            t.panel(ui.column().fill().p(8).gap(5), t.radius)
                .children(|ui| {
                    ui.canvas(Sizing::Fixed(164.0), Sizing::Fixed(112.0))
                        .paint(|p| {
                            let (w, h) = p.size();
                            p.rect(Rect::new(0.0, 0.0, w, h), Color::hex(0x111111));
                            let Some((cx, cy)) = cursor else { return };
                            let cell = w / 9.0;
                            for gy in 0..9i32 {
                                for gx in 0..9i32 {
                                    let sx = cx + gx - 4;
                                    let sy = cy + gy - 4;
                                    if let Some(rgb) = sample_pixel(sx, sy) {
                                        p.rect(
                                            Rect::new(
                                                gx as f32 * cell,
                                                gy as f32 * cell,
                                                cell + 0.4,
                                                cell + 0.4,
                                            ),
                                            rgb.color(),
                                        );
                                    }
                                }
                            }
                            let mid = 4.0 * cell;
                            p.rect(
                                Rect::new(mid - 1.0, mid - 1.0, cell + 2.0, cell + 2.0),
                                Color::hex(0xFFFFFF),
                            );
                            p.rect(
                                Rect::new(mid, mid, cell, cell),
                                center.map(|c| c.color()).unwrap_or(Color::hex(0x000000)),
                            );
                            let _ = h;
                        });
                    if let Some(rgb) = center {
                        ui.row().items_center().gap(6).children(|ui| {
                            ui.row()
                                .size(18, 18)
                                .rounded(4)
                                .bg(rgb.color())
                                .border(1, border);
                            ui.text(rgb.hex())
                                .text_size(font_px(13.0))
                                .font_weight(t.title_weight())
                                .letter_spacing(t.title_tracking())
                                .text_color(text);
                        });
                        ui.text(rgb.rgb()).text_size(font_px(9.0)).text_color(muted);
                        ui.text(rgb.hsl_text())
                            .text_size(font_px(9.0))
                            .text_color(muted);
                    } else {
                        ui.text("读取屏幕失败")
                            .text_size(font_px(10.0))
                            .text_color(muted);
                    }
                    ui.text("Enter 复制 · Esc 取消")
                        .text_size(font_px(8.0))
                        .text_color(muted);
                });
        });
    }

    /// 插件页：屏幕取色 + 颜色格式转换两个页签。
    pub fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        let mut switch = None;
        ui.row().w_fill().items_center().gap(6).children(|ui| {
            if chip(ui, t, "屏幕取色", self.tab == 0) {
                switch = Some(0);
            }
            if chip(ui, t, "颜色格式转换", self.tab == 1) {
                switch = Some(1);
            }
        });
        if let Some(tab) = switch {
            self.tab = tab;
            ui.request_repaint();
        }
        if self.tab == 1 {
            let page = self
                .converter
                .get_or_insert_with(|| crate::plugins::converter::color::page());
            page.ui(ui, t);
            return;
        }

        let text = t.text;
        let muted = t.muted;
        let border = t.line;
        let accent = t.link;

        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            ui.row().w_fill().items_center().gap(10).children(|ui| {
                if ui.button("开始取色").primary().clicked() {
                    self.start();
                    ui.request_repaint();
                    ui.waker().wake();
                }
                ui.text("开始后屏幕右下角出现放大镜，移动鼠标对准颜色，按 Enter 复制、Esc 取消")
                    .text_size(font_px(11.0))
                    .text_color(muted);
            });
            if !self.message.is_empty() {
                ui.text(&self.message)
                    .text_size(font_px(11.0))
                    .text_color(accent);
            }
            ui.text("最近取色")
                .text_size(font_px(12.0))
                .font_weight(t.title_weight())
                .letter_spacing(t.title_tracking())
                .text_color(text);
            if self.history.is_empty() {
                ui.text("还没有取过颜色")
                    .text_size(font_px(11.0))
                    .text_color(muted);
            } else {
                let history = self.history.clone();
                ui.scroll().w_fill().h_fill().children(|ui| {
                    ui.column().w_fill().gap(4).children(|ui| {
                        for rgb in history {
                            let (_, resp) = t
                                .card(
                                    ui.row().w_fill().items_center().gap(10).px(10).py(7),
                                    t.radius_md,
                                )
                                .children_with_response(|ui| {
                                    ui.row()
                                        .size(24, 24)
                                        .rounded(6)
                                        .bg(rgb.color())
                                        .border(1, border);
                                    ui.text(rgb.hex())
                                        .text_size(font_px(12.0))
                                        .font_weight(t.title_weight())
                                        .letter_spacing(t.title_tracking())
                                        .text_color(text);
                                    ui.text(rgb.rgb())
                                        .text_size(font_px(11.0))
                                        .text_color(muted);
                                    ui.text(rgb.hsl_text())
                                        .text_size(font_px(11.0))
                                        .text_color(muted);
                                    ui.spacer();
                                    ui.text("点击复制")
                                        .text_size(font_px(9.0))
                                        .text_color(muted);
                                });
                            if resp.clicked() {
                                ui.copy_text(rgb.hex());
                                self.message = format!("已复制 {}", rgb.hex());
                                ui.request_repaint();
                            }
                        }
                    });
                });
            }
        });
    }
}

/// 读取光标位置（屏幕物理像素）。
pub fn cursor_position() -> Option<(i32, i32)> {
    #[cfg(windows)]
    {
        #[repr(C)]
        struct Point {
            x: i32,
            y: i32,
        }
        #[link(name = "user32")]
        unsafe extern "system" {
            fn GetCursorPos(point: *mut Point) -> i32;
        }
        let mut point = Point { x: 0, y: 0 };
        // SAFETY: point 为本地栈上可写 Point 缓冲，GetCursorPos 在调用期间仅写入该结构体。
        let ok = unsafe { GetCursorPos(&mut point) };
        if ok != 0 {
            Some((point.x, point.y))
        } else {
            None
        }
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// 把浮窗坐标限制在屏幕内，避免贴边时整块移出可见区域。
pub fn corner_position() -> (i32, i32) {
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn GetSystemMetrics(index: i32) -> i32;
        }
        // SAFETY: GetSystemMetrics 为无指针纯查询接口，参数为合法屏幕尺寸索引（0/1）。
        let width = unsafe { GetSystemMetrics(0) };
        // SAFETY: GetSystemMetrics 为无指针纯查询接口，参数为合法屏幕尺寸索引（0/1）。
        let height = unsafe { GetSystemMetrics(1) };
        if width <= 0 || height <= 0 {
            return (600, 400);
        }
        ((width - 196).max(0), (height - 236).max(0))
    }
    #[cfg(not(windows))]
    {
        (600, 400)
    }
}

/// 读取屏幕上某个像素的颜色。
pub fn sample_pixel(x: i32, y: i32) -> Option<Rgb> {
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        unsafe extern "system" {
            fn GetDC(hwnd: isize) -> isize;
            fn ReleaseDC(hwnd: isize, hdc: isize) -> i32;
        }
        #[link(name = "gdi32")]
        unsafe extern "system" {
            fn GetPixel(hdc: isize, x: i32, y: i32) -> u32;
        }
        // SAFETY: 传入 0 获取主屏幕 DC，非零返回后在下面读取像素并立即经由 ReleaseDC 释放。
        let hdc = unsafe { GetDC(0) };
        if hdc == 0 {
            return None;
        }
        // SAFETY: hdc 经 GetDC(0) 取得且已校验非零。
        let value = unsafe { GetPixel(hdc, x, y) };
        // SAFETY: 释放上面由 GetDC(0) 取得的屏幕 DC。
        unsafe {
            ReleaseDC(0, hdc);
        }
        if value == 0xFFFF_FFFF {
            return None;
        }
        Some(Rgb {
            r: (value & 0xFF) as u8,
            g: ((value >> 8) & 0xFF) as u8,
            b: ((value >> 16) & 0xFF) as u8,
        })
    }
    #[cfg(not(windows))]
    {
        let _ = (x, y);
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_and_rgb_formatting() {
        let c = Rgb {
            r: 0xCC,
            g: 0x45,
            b: 0x20,
        };
        assert_eq!(c.hex(), "#CC4520");
        assert_eq!(c.rgb(), "rgb(204, 69, 32)");
    }

    #[test]
    fn hsl_matches_known_values() {
        assert_eq!(Rgb { r: 255, g: 0, b: 0 }.hsl(), (0, 100, 50));
        assert_eq!(Rgb { r: 0, g: 255, b: 0 }.hsl(), (120, 100, 50));
        assert_eq!(Rgb { r: 0, g: 0, b: 255 }.hsl(), (240, 100, 50));
        assert_eq!(
            Rgb {
                r: 255,
                g: 255,
                b: 255
            }
            .hsl(),
            (0, 0, 100)
        );
        assert_eq!(Rgb { r: 0, g: 0, b: 0 }.hsl(), (0, 0, 0));
        assert_eq!(
            Rgb {
                r: 128,
                g: 128,
                b: 128
            }
            .hsl(),
            (0, 0, 50)
        );
    }

    #[test]
    fn history_keeps_latest_twelve() {
        let mut state = ColorState::new();
        state.current = Some(Rgb { r: 1, g: 2, b: 3 });
        for i in 0..14u8 {
            state.current = Some(Rgb { r: i, g: i, b: i });
            state.history.retain(|c| *c != Rgb { r: i, g: i, b: i });
            state.history.insert(0, Rgb { r: i, g: i, b: i });
            state.history.truncate(12);
        }
        assert_eq!(state.history.len(), 12);
        assert_eq!(
            state.history[0],
            Rgb {
                r: 13,
                g: 13,
                b: 13
            }
        );
    }
}
