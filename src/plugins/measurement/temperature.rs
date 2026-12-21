//! 温度转换：摄氏、华氏、开尔文等八种温标实时互转。
//!
//! 统一以开尔文为中间量：任意标度先换算到开尔文，再换算到其余标度。
//! 低于绝对零度的读数物理上不存在，换算时直接报错。

use cpui::Ui;

use crate::plugins::Page;
use crate::plugins::kit::{chip, error as error_text, note, section, stat};
use crate::theme::{Tokens, font_px};

/// 一种温标。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Scale {
    Celsius,
    Fahrenheit,
    Kelvin,
    Rankine,
    Delisle,
    Newton,
    Reaumur,
    Romer,
}

impl Scale {
    /// 界面展示顺序：国际通用标度在前，历史标度在后。
    pub const ALL: [Scale; 8] = [
        Scale::Celsius,
        Scale::Fahrenheit,
        Scale::Kelvin,
        Scale::Rankine,
        Scale::Delisle,
        Scale::Newton,
        Scale::Reaumur,
        Scale::Romer,
    ];

    /// 中文名称。
    pub fn name(self) -> &'static str {
        match self {
            Scale::Celsius => "摄氏",
            Scale::Fahrenheit => "华氏",
            Scale::Kelvin => "开尔文",
            Scale::Rankine => "兰氏",
            Scale::Delisle => "德莱尔",
            Scale::Newton => "牛顿",
            Scale::Reaumur => "列氏",
            Scale::Romer => "罗氏",
        }
    }

    /// 单位符号。
    pub fn symbol(self) -> &'static str {
        match self {
            Scale::Celsius => "°C",
            Scale::Fahrenheit => "°F",
            Scale::Kelvin => "K",
            Scale::Rankine => "°R",
            Scale::Delisle => "°De",
            Scale::Newton => "°N",
            Scale::Reaumur => "°Ré",
            Scale::Romer => "°Rø",
        }
    }

    /// 该标度下绝对零度的读数。
    pub fn absolute_zero(self) -> f64 {
        match self {
            Scale::Celsius => -273.15,
            Scale::Fahrenheit => -459.67,
            Scale::Kelvin => 0.0,
            Scale::Rankine => 0.0,
            // 开尔文 0 K 对应 373.15 - 0，即 (373.15 - 0) × 3/2。
            Scale::Delisle => 559.725,
            // 0 K 时牛顿温标为 (0 - 273.15) × 33/100。
            Scale::Newton => -90.1395,
            // 0 K 时列氏温标为 (0 - 273.15) × 4/5。
            Scale::Reaumur => -218.52,
            // 0 K 时罗氏温标为 (0 - 273.15) × 21/40 + 7.5。
            Scale::Romer => -135.90375,
        }
    }

    /// 该标度读数换算成开尔文；低于绝对零度时报错。
    pub fn to_kelvin(self, value: f64) -> Result<f64, String> {
        if !value.is_finite() {
            return Err("数值超出可表示范围".to_string());
        }
        let kelvin = match self {
            Scale::Celsius => value + 273.15,
            Scale::Fahrenheit => (value + 459.67) * 5.0 / 9.0,
            Scale::Kelvin => value,
            Scale::Rankine => value * 5.0 / 9.0,
            Scale::Delisle => 373.15 - value * 2.0 / 3.0,
            Scale::Newton => value * 100.0 / 33.0 + 273.15,
            Scale::Reaumur => value * 5.0 / 4.0 + 273.15,
            Scale::Romer => (value - 7.5) * 40.0 / 21.0 + 273.15,
        };
        // 各温标的零点方向不同（德莱尔越大越冷），统一换算后再判断更可靠；
        // 留一点容差，避免绝对零度附近的浮点误差被误判。
        if kelvin < -1e-9 {
            return Err(format!(
                "{} {} 低于绝对零度（{} {}），物理上不存在",
                format_value(value),
                self.symbol(),
                format_value(self.absolute_zero()),
                self.symbol()
            ));
        }
        Ok(kelvin.max(0.0))
    }

    /// 开尔文换算成该标度读数。
    pub fn kelvin_to(self, kelvin: f64) -> f64 {
        match self {
            Scale::Celsius => kelvin - 273.15,
            Scale::Fahrenheit => kelvin * 9.0 / 5.0 - 459.67,
            Scale::Kelvin => kelvin,
            Scale::Rankine => kelvin * 9.0 / 5.0,
            Scale::Delisle => (373.15 - kelvin) * 3.0 / 2.0,
            Scale::Newton => (kelvin - 273.15) * 33.0 / 100.0,
            Scale::Reaumur => (kelvin - 273.15) * 4.0 / 5.0,
            Scale::Romer => (kelvin - 273.15) * 21.0 / 40.0 + 7.5,
        }
    }
}

/// 解析用户输入的数值；空串、非法字符、无穷大都给出中文原因。
pub fn parse_input(raw: &str) -> Result<f64, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("请输入数值".to_string());
    }
    let legal = trimmed
        .chars()
        .all(|c| c.is_ascii_digit() || matches!(c, '.' | '-' | '+' | 'e' | 'E'));
    if !legal {
        return Err(format!(
            "`{trimmed}` 含非法字符，只能输入数字、小数点、正负号或科学计数法"
        ));
    }
    let value: f64 = trimmed
        .parse()
        .map_err(|_| format!("`{trimmed}` 不是有效数字"))?;
    if !value.is_finite() {
        return Err("数值超出可表示范围".to_string());
    }
    Ok(value)
}

/// 保留最多四位小数并去掉末尾的零，避免 `0.0000000000000001` 这类噪声。
pub fn format_value(value: f64) -> String {
    if !value.is_finite() {
        return "—".to_string();
    }
    let rounded = (value * 10_000.0).round() / 10_000.0;
    let mut text = format!("{rounded:.4}");
    while text.ends_with('0') {
        text.pop();
    }
    if text.ends_with('.') {
        text.pop();
    }
    if text == "-0" {
        text = "0".to_string();
    }
    text
}

/// 温度转换页：八个标度各一个输入框，改动任意一个，其余实时刷新。
pub struct TemperaturePage {
    values: [String; 8],
    error: String,
    copied: bool,
}

impl TemperaturePage {
    pub fn new() -> Self {
        let mut page = Self {
            values: Default::default(),
            error: String::new(),
            copied: false,
        };
        page.set_all(0.0);
        page
    }

    /// 以某个标度的读数为准，刷新其余七个。
    fn set_from(&mut self, index: usize, value: f64) -> Result<(), String> {
        let Some(scale) = Scale::ALL.get(index) else {
            return Ok(());
        };
        let kelvin = scale.to_kelvin(value)?;
        for (i, other) in Scale::ALL.iter().enumerate() {
            if i != index {
                self.values[i] = format_value(other.kelvin_to(kelvin));
            }
        }
        Ok(())
    }

    fn set_all(&mut self, celsius: f64) {
        self.values[0] = format_value(celsius);
        if let Err(message) = self.set_from(0, celsius) {
            self.error = message;
        }
    }

    /// 当前结果的一行摘要，供复制。
    fn summary(&self) -> String {
        Scale::ALL
            .iter()
            .enumerate()
            .map(|(i, scale)| format!("{} {}", self.values[i], scale.symbol()))
            .collect::<Vec<_>>()
            .join(" = ")
    }

    fn apply(&mut self, index: usize) {
        self.copied = false;
        let parsed = parse_input(&self.values[index]);
        match parsed {
            Ok(value) => match self.set_from(index, value) {
                Ok(()) => self.error.clear(),
                Err(message) => self.error = message,
            },
            Err(message) => self.error = message,
        }
    }
}

impl Page for TemperaturePage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        let text = t.text;
        let muted = t.muted;
        let link = t.link;

        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                for (label, celsius) in [
                    ("绝对零度", -273.15),
                    ("冰点", 0.0),
                    ("室温", 22.0),
                    ("体温", 36.6),
                    ("沸点", 100.0),
                ] {
                    if chip(ui, t, label, false) {
                        self.set_all(celsius);
                        self.error.clear();
                        self.copied = false;
                        ui.request_repaint();
                    }
                }
                ui.spacer();
                if ui.button("复制结果").small().clicked() {
                    ui.copy_text(self.summary());
                    self.copied = true;
                }
                if self.copied {
                    ui.text("已复制").text_size(font_px(9.0)).text_color(link);
                }
            });

            section(ui, t, "温度读数");

            ui.row().w_fill().gap(18).children(|ui| {
                for range in [0usize..4, 4..8] {
                    ui.column().w_fill().gap(8).children(|ui| {
                        for index in range {
                            let scale = Scale::ALL[index];
                            ui.row().w_fill().items_center().gap(10).children(|ui| {
                                ui.column().w(104).gap(1).children(|ui| {
                                    ui.text(scale.name())
                                        .text_size(font_px(11.0))
                                        .text_color(text);
                                    ui.text(scale.symbol())
                                        .text_size(font_px(9.0))
                                        .text_color(muted);
                                });
                                let response = ui
                                    .text_input(&mut self.values[index])
                                    .w_fill()
                                    .placeholder("输入数值")
                                    .response();
                                if response.changed() {
                                    self.apply(index);
                                }
                            });
                        }
                    });
                }
            });

            error_text(ui, t, &self.error);
            ui.spacer();
            stat(
                ui,
                t,
                "以开尔文为中间量换算 · 支持科学计数法（如 1.5e3）· 低于绝对零度的读数会被拒绝",
            );
            note(
                ui,
                t,
                "换算依据：0 °C = 273.15 K = 32 °F = 491.67 °R；德莱尔与罗氏按各自历史定义换算。",
            );
        });
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(TemperaturePage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn freezing_and_boiling_points_match_reference() {
        let kelvin = Scale::Celsius.to_kelvin(0.0).unwrap();
        assert!(close(kelvin, 273.15));
        assert!(close(Scale::Fahrenheit.kelvin_to(kelvin), 32.0));
        assert!(close(Scale::Rankine.kelvin_to(kelvin), 491.67));
        assert!(close(Scale::Delisle.kelvin_to(kelvin), 150.0));
        assert!(close(Scale::Newton.kelvin_to(kelvin), 0.0));
        assert!(close(Scale::Reaumur.kelvin_to(kelvin), 0.0));
        assert!(close(Scale::Romer.kelvin_to(kelvin), 7.5));

        let boiling = Scale::Celsius.to_kelvin(100.0).unwrap();
        assert!(close(Scale::Fahrenheit.kelvin_to(boiling), 212.0));
        assert!(close(Scale::Newton.kelvin_to(boiling), 33.0));
        assert!(close(Scale::Reaumur.kelvin_to(boiling), 80.0));
        assert!(close(Scale::Romer.kelvin_to(boiling), 60.0));
        assert!(close(Scale::Delisle.kelvin_to(boiling), 0.0));
    }

    #[test]
    fn every_scale_round_trips_through_kelvin() {
        for scale in Scale::ALL {
            let kelvin = scale.to_kelvin(scale.kelvin_to(300.0)).unwrap();
            assert!(close(kelvin, 300.0), "{scale:?} 往返误差过大");
            let back = scale.kelvin_to(scale.to_kelvin(12.5).unwrap());
            assert!(close(back, 12.5), "{scale:?} 往返误差过大");
        }
    }

    #[test]
    fn below_absolute_zero_is_rejected() {
        assert!(Scale::Celsius.to_kelvin(-273.16).is_err());
        assert!(Scale::Kelvin.to_kelvin(-1.0).is_err());
        assert!(Scale::Fahrenheit.to_kelvin(-460.0).is_err());
        assert!(Scale::Celsius.to_kelvin(-273.15).is_ok());
        assert!(Scale::Kelvin.to_kelvin(0.0).is_ok());
    }

    #[test]
    fn input_parser_reports_reasons() {
        assert_eq!(parse_input(" 12.5 ").unwrap(), 12.5);
        assert_eq!(parse_input("-0.5").unwrap(), -0.5);
        assert_eq!(parse_input("1.5e3").unwrap(), 1500.0);
        assert!(parse_input("").unwrap_err().contains("请输入"));
        assert!(parse_input("abc").unwrap_err().contains("非法字符"));
        assert!(parse_input("1e999").unwrap_err().contains("超出"));
    }

    #[test]
    fn value_formatting_trims_noise() {
        assert_eq!(format_value(32.0), "32");
        assert_eq!(format_value(-0.0), "0");
        assert_eq!(format_value(1.0 / 3.0), "0.3333");
        assert_eq!(format_value(273.15), "273.15");
    }

    #[test]
    fn editing_one_scale_refreshes_the_rest() {
        let mut page = TemperaturePage::new();
        page.values[1] = "212".to_string();
        page.apply(1);
        assert!(page.error.is_empty());
        assert_eq!(page.values[0], "100");
        assert_eq!(page.values[2], "373.15");
        page.values[0] = "-300".to_string();
        page.apply(0);
        assert!(page.error.contains("绝对零度"));
    }
}
