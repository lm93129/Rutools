//! 计算器插件：表达式解析、科学函数、历史记录。

use cpui::Ui;

use crate::theme::{Tokens, font_px};

#[derive(Default)]
pub struct CalculatorState {
    pub expr: String,
    pub result: String,
    pub error: String,
    pub degrees: bool,
    pub history: Vec<(String, String)>,
}

impl CalculatorState {
    pub fn new() -> Self {
        Self {
            degrees: true,
            result: "0".to_string(),
            ..Default::default()
        }
    }

    fn refresh(&mut self) {
        if self.expr.trim().is_empty() {
            self.result = "0".to_string();
            self.error.clear();
            return;
        }
        match evaluate(&self.expr, self.degrees) {
            Ok(v) => {
                self.result = format_number(v);
                self.error.clear();
            }
            Err(e) => {
                self.result = "—".to_string();
                self.error = e;
            }
        }
    }

    fn commit(&mut self) {
        self.refresh();
        if self.error.is_empty() && !self.expr.trim().is_empty() && self.result != "0" {
            self.history.retain(|(e, _)| e != &self.expr);
            self.history
                .insert(0, (self.expr.clone(), self.result.clone()));
            self.history.truncate(20);
        }
    }

    fn input(&mut self, text: &str) {
        self.expr.push_str(text);
        self.refresh();
    }

    fn clear(&mut self) {
        self.expr.clear();
        self.result = "0".to_string();
        self.error.clear();
    }

    fn backspace(&mut self) {
        self.expr.pop();
        self.refresh();
    }

    pub fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        let text = t.text;
        let muted = t.muted;
        let border = t.line;
        let accent = t.primary;
        let error = t.danger;
        let hover = t.hover;

        ui.row().w_fill().h_fill().gap(14).children(|ui| {
            ui.column().w(384).h_fill().gap(8).children(|ui| {
                // 结果面板
                t.card(
                    ui.row().w_fill().items_center().justify_between().p(14),
                    t.radius,
                )
                .children(|ui| {
                    ui.column().gap(2).children(|ui| {
                        ui.text(if self.result.is_empty() {
                            "0"
                        } else {
                            &self.result
                        })
                        .text_size(30)
                        .font_weight(t.title_weight())
                        .letter_spacing(t.title_tracking())
                        .text_color(text);
                        if self.error.is_empty() {
                            ui.text(format!(
                                "{} · 输入算式即时计算",
                                if self.degrees { "DEG" } else { "RAD" }
                            ))
                            .text_size(font_px(10.0))
                            .text_color(muted);
                        } else {
                            ui.text(&self.error)
                                .text_size(font_px(10.0))
                                .text_color(error);
                        }
                    });
                    let (_, angle) = ui
                        .row()
                        .px(9)
                        .py(4)
                        .rounded(8)
                        .border(1, border)
                        .children_with_response(|ui| {
                            ui.text(if self.degrees { "DEG" } else { "RAD" })
                                .text_size(font_px(11.0))
                                .font_weight(t.title_weight())
                                .letter_spacing(t.title_tracking())
                                .text_color(accent);
                        });
                    if angle.clicked() {
                        self.degrees = !self.degrees;
                        self.refresh();
                    }
                });

                let input = ui
                    .text_input(&mut self.expr)
                    .placeholder("输入算式，如 (12+3)*4 或 sin(30)")
                    .w_fill()
                    .response();
                if input.changed() {
                    self.refresh();
                }
                if input.submitted() {
                    self.commit();
                }
                if input.hovered() {
                    ui.set_cursor(cpui::CursorIcon::Text);
                }

                // 函数行
                ui.row().w_fill().gap(6).children(|ui| {
                    for (label, insert) in [
                        ("sin", "sin("),
                        ("cos", "cos("),
                        ("tan", "tan("),
                        ("√", "sqrt("),
                        ("^", "^"),
                    ] {
                        if ui.button(label).small().w_fill().clicked() {
                            self.input(insert);
                            ui.request_repaint();
                        }
                    }
                });

                // 数字与运算键
                const KEYS: [[&str; 4]; 5] = [
                    ["C", "⌫", "(", ")"],
                    ["7", "8", "9", "÷"],
                    ["4", "5", "6", "×"],
                    ["1", "2", "3", "−"],
                    ["0", ".", "π", "+"],
                ];
                for row in KEYS {
                    ui.row().w_fill().gap(6).children(|ui| {
                        for label in row {
                            if ui.button(label).w_fill().clicked() {
                                match label {
                                    "C" => self.clear(),
                                    "⌫" => self.backspace(),
                                    "÷" => self.input("/"),
                                    "×" => self.input("*"),
                                    "−" => self.input("-"),
                                    _ => self.input(label),
                                }
                                ui.request_repaint();
                            }
                        }
                    });
                }
                if ui.button("=  计算").primary().w_fill().clicked() {
                    self.commit();
                    ui.request_repaint();
                }
                ui.row()
                    .w_fill()
                    .items_center()
                    .justify_between()
                    .children(|ui| {
                        ui.text("支持 + - * / ^ ! 与 sin cos tan sqrt ln log abs 等")
                            .text_size(font_px(9.0))
                            .text_color(muted);
                        if !self.history.is_empty()
                            && ui.button("清空历史").ghost().small().clicked()
                        {
                            self.history.clear();
                            ui.request_repaint();
                        }
                    });
            });

            ui.column().w_fill().h_fill().gap(6).children(|ui| {
                ui.text("历史记录")
                    .text_size(font_px(12.0))
                    .font_weight(t.title_weight())
                    .letter_spacing(t.title_tracking())
                    .text_color(text);
                if self.history.is_empty() {
                    ui.text("按 = 或 Enter 记录一次计算")
                        .text_size(font_px(11.0))
                        .text_color(muted);
                } else {
                    let history = self.history.clone();
                    ui.scroll().w_fill().h_fill().children(|ui| {
                        ui.column().w_fill().gap(4).children(|ui| {
                            for (expr, result) in history {
                                let (_, resp) = ui
                                    .column()
                                    .w_fill()
                                    .gap(1)
                                    .px(10)
                                    .py(6)
                                    .rounded(t.radius_md)
                                    .bg(t.glass_strong)
                                    .border(1, t.glass_border)
                                    .hover(|s| s.bg(hover))
                                    .children_with_response(|ui| {
                                        ui.text(&expr)
                                            .text_size(font_px(11.0))
                                            .text_color(muted)
                                            .truncate();
                                        ui.text(&result)
                                            .text_size(font_px(14.0))
                                            .font_weight(t.title_weight())
                                            .letter_spacing(t.title_tracking())
                                            .text_color(text);
                                    });
                                if resp.clicked() {
                                    self.expr = expr;
                                    self.refresh();
                                    ui.request_repaint();
                                }
                            }
                        });
                    });
                }
            });
        });
    }
}

pub fn evaluate(input: &str, degrees: bool) -> Result<f64, String> {
    let mut parser = Parser {
        chars: input.chars().collect(),
        pos: 0,
        degrees,
    };
    parser.skip_ws();
    if parser.pos >= parser.chars.len() {
        return Err("请输入算式".to_string());
    }
    let value = parser.expr()?;
    parser.skip_ws();
    if parser.pos != parser.chars.len() {
        return Err(format!("无法解析：{}", parser.rest()));
    }
    if !value.is_finite() {
        return Err("结果超出范围".to_string());
    }
    Ok(value)
}

pub fn format_number(value: f64) -> String {
    if !value.is_finite() {
        return "错误".to_string();
    }
    let abs = value.abs();
    if abs != 0.0 && (abs >= 1e12 || abs < 1e-9) {
        return format!("{value:.6e}");
    }
    let mut s = format!("{value:.10}");
    if s.contains('.') {
        s = s.trim_end_matches('0').trim_end_matches('.').to_string();
    }
    if s == "-0" { "0".to_string() } else { s }
}

struct Parser {
    chars: Vec<char>,
    pos: usize,
    degrees: bool,
}

impl Parser {
    fn skip_ws(&mut self) {
        while self.chars.get(self.pos).is_some_and(|c| c.is_whitespace()) {
            self.pos += 1;
        }
    }

    fn peek(&mut self) -> Option<char> {
        self.skip_ws();
        self.chars.get(self.pos).copied()
    }

    fn rest(&self) -> String {
        self.chars[self.pos..].iter().collect()
    }

    fn expr(&mut self) -> Result<f64, String> {
        let mut value = self.term()?;
        loop {
            match self.peek() {
                Some('+') => {
                    self.pos += 1;
                    value += self.term()?;
                }
                Some('-') => {
                    self.pos += 1;
                    value -= self.term()?;
                }
                _ => break,
            }
        }
        Ok(value)
    }

    fn term(&mut self) -> Result<f64, String> {
        let mut value = self.unary()?;
        loop {
            match self.peek() {
                Some('*') => {
                    self.pos += 1;
                    value *= self.unary()?;
                }
                Some('/') => {
                    self.pos += 1;
                    let rhs = self.unary()?;
                    if rhs == 0.0 {
                        return Err("不能除以 0".to_string());
                    }
                    value /= rhs;
                }
                _ => break,
            }
        }
        Ok(value)
    }

    fn unary(&mut self) -> Result<f64, String> {
        match self.peek() {
            Some('-') => {
                self.pos += 1;
                Ok(-self.unary()?)
            }
            Some('+') => {
                self.pos += 1;
                self.unary()
            }
            _ => self.power(),
        }
    }

    fn power(&mut self) -> Result<f64, String> {
        let base = self.postfix()?;
        if self.peek() == Some('^') {
            self.pos += 1;
            let exponent = self.unary()?;
            Ok(base.powf(exponent))
        } else {
            Ok(base)
        }
    }

    fn postfix(&mut self) -> Result<f64, String> {
        let mut value = self.primary()?;
        while self.peek() == Some('!') {
            self.pos += 1;
            value = factorial(value)?;
        }
        Ok(value)
    }

    fn primary(&mut self) -> Result<f64, String> {
        match self.peek() {
            Some('(') => {
                self.pos += 1;
                let value = self.expr()?;
                if self.peek() != Some(')') {
                    return Err("缺少右括号".to_string());
                }
                self.pos += 1;
                Ok(value)
            }
            Some(c) if c.is_ascii_digit() || c == '.' => self.number(),
            Some(c) if c.is_alphabetic() => self.name(),
            Some(c) => Err(format!("无法识别：{c}")),
            None => Err("算式不完整".to_string()),
        }
    }

    fn number(&mut self) -> Result<f64, String> {
        let start = self.pos;
        let mut seen_dot = false;
        while let Some(c) = self.chars.get(self.pos).copied() {
            if c.is_ascii_digit() {
                self.pos += 1;
            } else if c == '.' && !seen_dot {
                seen_dot = true;
                self.pos += 1;
            } else {
                break;
            }
        }
        let text: String = self.chars[start..self.pos].iter().collect();
        text.parse::<f64>()
            .map_err(|_| format!("数字不合法：{text}"))
    }

    fn name(&mut self) -> Result<f64, String> {
        let start = self.pos;
        while let Some(c) = self.chars.get(self.pos).copied() {
            if c.is_alphabetic() || c == '_' {
                self.pos += 1;
            } else {
                break;
            }
        }
        let name: String = self.chars[start..self.pos]
            .iter()
            .collect::<String>()
            .to_lowercase();
        match name.as_str() {
            "pi" | "π" => return Ok(std::f64::consts::PI),
            "e" => return Ok(std::f64::consts::E),
            _ => {}
        }
        if self.peek() != Some('(') {
            return Err(format!("未知名称：{name}"));
        }
        self.pos += 1;
        let arg = self.expr()?;
        if self.peek() != Some(')') {
            return Err("缺少右括号".to_string());
        }
        self.pos += 1;
        apply_func(&name, arg, self.degrees)
    }
}

fn apply_func(name: &str, x: f64, degrees: bool) -> Result<f64, String> {
    let radians = |v: f64| if degrees { v.to_radians() } else { v };
    let angle = |v: f64| if degrees { v.to_degrees() } else { v };
    let value = match name {
        "sin" => radians(x).sin(),
        "cos" => radians(x).cos(),
        "tan" => radians(x).tan(),
        "asin" => angle(x.asin()),
        "acos" => angle(x.acos()),
        "atan" => angle(x.atan()),
        "sqrt" => {
            if x < 0.0 {
                return Err("负数不能开平方".to_string());
            }
            x.sqrt()
        }
        "ln" => {
            if x <= 0.0 {
                return Err("ln 需要正数".to_string());
            }
            x.ln()
        }
        "log" => {
            if x <= 0.0 {
                return Err("log 需要正数".to_string());
            }
            x.log10()
        }
        "abs" => x.abs(),
        "exp" => x.exp(),
        "floor" => x.floor(),
        "ceil" => x.ceil(),
        "round" => x.round(),
        _ => return Err(format!("未知函数：{name}")),
    };
    if value.is_finite() {
        Ok(value)
    } else {
        Err("结果超出范围".to_string())
    }
}

fn factorial(value: f64) -> Result<f64, String> {
    if value < 0.0 || value.fract() != 0.0 {
        return Err("阶乘需要非负整数".to_string());
    }
    if value > 170.0 {
        return Err("阶乘过大".to_string());
    }
    let mut result = 1.0;
    let mut i = 2.0;
    while i <= value {
        result *= i;
        i += 1.0;
    }
    Ok(result)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-9, "{a} != {b}");
    }

    #[test]
    fn precedence_and_parentheses() {
        close(evaluate("1+2*3", true).unwrap(), 7.0);
        close(evaluate("(1+2)*3", true).unwrap(), 9.0);
        close(evaluate("2^3^2", true).unwrap(), 512.0);
        close(evaluate("-2^2", true).unwrap(), -4.0);
        close(evaluate("2*-3", true).unwrap(), -6.0);
    }

    #[test]
    fn functions_and_constants() {
        close(
            evaluate("sqrt(9)+pi", true).unwrap(),
            3.0 + std::f64::consts::PI,
        );
        close(evaluate("sin(30)", true).unwrap(), 0.5);
        close(evaluate("cos(60)", true).unwrap(), 0.5);
        close(evaluate("sin(pi/2)", false).unwrap(), 1.0);
        close(evaluate("5!", true).unwrap(), 120.0);
        close(evaluate("log(100)", true).unwrap(), 2.0);
    }

    #[test]
    fn errors_are_reported() {
        assert!(evaluate("1/0", true).is_err());
        assert!(evaluate("sqrt(-1)", true).is_err());
        assert!(evaluate("2+", true).is_err());
        assert!(evaluate("foo(1)", true).is_err());
        assert!(evaluate("(1+2", true).is_err());
        assert!(evaluate("-1.5!", true).is_err());
    }

    #[test]
    fn formatting_trims_noise() {
        assert_eq!(format_number(0.1 + 0.2), "0.3");
        assert_eq!(format_number(1.0), "1");
        assert_eq!(format_number(-0.0), "0");
        assert_eq!(format_number(1e13), "1.000000e13");
    }
}
