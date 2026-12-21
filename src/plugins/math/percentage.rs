//! 百分比计算器：三种常用算法，输入即出结果。

use cpui::Ui;

use crate::plugins::Page;
use crate::plugins::kit::{note, section};
use crate::plugins::math::calc::format_number;
use crate::theme::{Tokens, font_px};

/// 解析数字输入。
pub fn parse_number(input: &str, label: &str) -> Result<f64, String> {
    let text = input.trim();
    if text.is_empty() {
        return Err(format!("请输入{label}"));
    }
    let value: f64 = text
        .parse()
        .map_err(|_| format!("{label}「{text}」不是有效数字"))?;
    if !value.is_finite() {
        return Err(format!("{label}超出可计算范围"));
    }
    Ok(value)
}

/// X% of Y。
pub fn percent_of(percent: f64, value: f64) -> f64 {
    value * percent / 100.0
}

/// X 是 Y 的百分之几；Y 为 0 时无意义。
pub fn what_percent(part: f64, whole: f64) -> Result<f64, String> {
    if whole == 0.0 {
        return Err("Y 为 0，无法计算 X 是 Y 的百分之几".to_string());
    }
    Ok(part / whole * 100.0)
}

/// 从 from 变化到 to 的增减百分比；from 为 0 时无意义。
pub fn change_percent(from: f64, to: f64) -> Result<f64, String> {
    if from == 0.0 {
        return Err("起始值 X 为 0，无法计算增减百分比".to_string());
    }
    Ok((to - from) / from * 100.0)
}

/// 格式化百分比结果：保留最多 6 位小数，去掉多余的 0。
pub fn format_percent(value: f64) -> String {
    if !value.is_finite() {
        return "—".to_string();
    }
    let mut text = format_number(value);
    if text.contains('.') {
        text = text.trim_end_matches('0').trim_end_matches('.').to_string();
    }
    if text == "-0" {
        text = "0".to_string();
    }
    format!("{text}%")
}

fn percent_of_text(percent: &str, value: &str) -> Option<Result<String, String>> {
    if percent.trim().is_empty() || value.trim().is_empty() {
        return None;
    }
    Some((|| {
        let p = parse_number(percent, "百分比")?;
        let v = parse_number(value, "数值")?;
        Ok(format_percent(percent_of(p, v)))
    })())
}

fn what_percent_text(part: &str, whole: &str) -> Option<Result<String, String>> {
    if part.trim().is_empty() || whole.trim().is_empty() {
        return None;
    }
    Some((|| {
        let x = parse_number(part, "X")?;
        let y = parse_number(whole, "Y")?;
        Ok(format_percent(what_percent(x, y)?))
    })())
}

fn change_percent_text(from: &str, to: &str) -> Option<Result<String, String>> {
    if from.trim().is_empty() || to.trim().is_empty() {
        return None;
    }
    Some((|| {
        let x = parse_number(from, "起始值 X")?;
        let y = parse_number(to, "结束值 Y")?;
        let value = change_percent(x, y)?;
        let word = if value > 0.0 {
            "增加"
        } else if value < 0.0 {
            "减少"
        } else {
            "不变"
        };
        Ok(format!("{}（{word}）", format_percent(value.abs())))
    })())
}

/// 百分比页面。
pub struct PercentagePage {
    percent: String,
    value: String,
    part: String,
    whole: String,
    from: String,
    to: String,
    copied: usize,
}

impl PercentagePage {
    pub fn new() -> Self {
        Self {
            percent: "15".to_string(),
            value: "200".to_string(),
            part: "50".to_string(),
            whole: "200".to_string(),
            from: "100".to_string(),
            to: "120".to_string(),
            copied: 0,
        }
    }
}

/// 绘制一张模式卡片：标题、说明、两个输入与右侧结果。
#[allow(clippy::too_many_arguments)]
fn mode_card(
    ui: &mut Ui<'_>,
    t: &Tokens,
    title: &str,
    formula: &str,
    a: &mut String,
    a_hint: &str,
    middle: &str,
    b: &mut String,
    b_hint: &str,
    result: Option<Result<String, String>>,
    copied: &mut bool,
) {
    t.card(ui.column().w_fill().p(12).gap(6), t.radius)
        .children(|ui| {
            ui.text(title)
                .text_size(font_px(12.0))
                .font_weight(t.title_weight())
                .letter_spacing(t.title_tracking())
                .text_color(t.text);
            ui.text(formula)
                .text_size(font_px(10.0))
                .text_color(t.muted);
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                let resp = ui.text_input(a).w_fill().placeholder(a_hint).response();
                if resp.changed() {
                    *copied = false;
                }
                ui.text(middle).text_size(font_px(11.0)).text_color(t.muted);
                let resp = ui.text_input(b).w_fill().placeholder(b_hint).response();
                if resp.changed() {
                    *copied = false;
                }
                ui.text("=").text_size(font_px(12.0)).text_color(t.muted);
                match &result {
                    Some(Ok(value)) => {
                        ui.text(value)
                            .mono()
                            .text_size(font_px(15.0))
                            .font_weight(t.title_weight())
                            .text_color(t.text);
                        if ui.button("复制").ghost().small().clicked() {
                            ui.copy_text(value.clone());
                            *copied = true;
                        }
                        if *copied {
                            ui.text("已复制").text_size(font_px(9.0)).text_color(t.link);
                        }
                    }
                    Some(Err(message)) => {
                        ui.text(message)
                            .text_size(font_px(10.0))
                            .text_color(t.danger);
                    }
                    None => {
                        ui.text("—").text_size(font_px(13.0)).text_color(t.muted);
                    }
                }
            });
        });
}

impl Page for PercentagePage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        let first = percent_of_text(&self.percent, &self.value);
        let second = what_percent_text(&self.part, &self.whole);
        let third = change_percent_text(&self.from, &self.to);
        ui.column().w_fill().h_fill().gap(8).children(|ui| {
            section(ui, t, "百分比计算");
            let mut copied1 = self.copied == 1;
            mode_card(
                ui,
                t,
                "X% 的 Y 是多少",
                "X ÷ 100 × Y",
                &mut self.percent,
                "百分比 X",
                "% 的",
                &mut self.value,
                "数值 Y",
                first,
                &mut copied1,
            );
            if copied1 && self.copied != 1 {
                self.copied = 1;
            }
            let mut copied2 = self.copied == 2;
            mode_card(
                ui,
                t,
                "X 是 Y 的百分之几",
                "X ÷ Y × 100",
                &mut self.part,
                "X",
                "是",
                &mut self.whole,
                "Y",
                second,
                &mut copied2,
            );
            if copied2 && self.copied != 2 {
                self.copied = 2;
            }
            let mut copied3 = self.copied == 3;
            mode_card(
                ui,
                t,
                "从 X 变化到 Y 的增减百分比",
                "(Y − X) ÷ X × 100",
                &mut self.from,
                "起始值 X",
                "变为",
                &mut self.to,
                "结束值 Y",
                third,
                &mut copied3,
            );
            if copied3 && self.copied != 3 {
                self.copied = 3;
            }
            note(
                ui,
                t,
                "三个卡片各自独立、实时计算；除数为 0 时会给出中文提示。",
            );
        });
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(PercentagePage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-9, "{a} != {b}");
    }

    #[test]
    fn percent_of_value() {
        close(percent_of(15.0, 200.0), 30.0);
        close(percent_of(50.0, 0.0), 0.0);
        assert_eq!(format_percent(30.0), "30%");
        assert_eq!(format_percent(12.5), "12.5%");
    }

    #[test]
    fn ratio_and_change() {
        close(what_percent(50.0, 200.0).unwrap(), 25.0);
        close(change_percent(100.0, 120.0).unwrap(), 20.0);
        close(change_percent(100.0, 80.0).unwrap(), -20.0);
        close(change_percent(50.0, 50.0).unwrap(), 0.0);
    }

    #[test]
    fn zero_divisor_is_rejected() {
        assert!(what_percent(1.0, 0.0).is_err());
        assert!(change_percent(0.0, 1.0).is_err());
        assert!(parse_number("abc", "X").is_err());
        assert!(parse_number("", "X").is_err());
        assert!(parse_number("inf", "X").is_err());
    }

    #[test]
    fn text_helpers_handle_empty_and_error() {
        assert!(percent_of_text("", "100").is_none());
        assert!(what_percent_text("1", "").is_none());
        let bad = what_percent_text("1", "0").unwrap();
        assert!(bad.is_err());
        let good = percent_of_text("25", "80").unwrap().unwrap();
        assert_eq!(good, "20%");
        let changed = change_percent_text("100", "120").unwrap().unwrap();
        assert!(changed.contains("增加"));
    }
}
