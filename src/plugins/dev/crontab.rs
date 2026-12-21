//! Crontab 表达式生成器：五段（分/时/日/月/周）或六段（带秒），校验并给出中文解释。

use std::collections::BTreeSet;

use cpui::Ui;

use crate::plugins::Page;
use crate::plugins::kit::{chip, copy_button, error, note, stat};
use crate::theme::{Tokens, font_px};

/// 一个字段的取值范围与中文名。
pub struct FieldDef {
    pub name: &'static str,
    pub min: u32,
    pub max: u32,
}

pub const SECOND: FieldDef = FieldDef {
    name: "秒",
    min: 0,
    max: 59,
};
pub const MINUTE: FieldDef = FieldDef {
    name: "分",
    min: 0,
    max: 59,
};
pub const HOUR: FieldDef = FieldDef {
    name: "时",
    min: 0,
    max: 23,
};
pub const DAY: FieldDef = FieldDef {
    name: "日",
    min: 1,
    max: 31,
};
pub const MONTH: FieldDef = FieldDef {
    name: "月",
    min: 1,
    max: 12,
};
pub const WEEK: FieldDef = FieldDef {
    name: "周",
    min: 0,
    max: 7,
};

const MONTH_NAMES: [&str; 12] = [
    "JAN", "FEB", "MAR", "APR", "MAY", "JUN", "JUL", "AUG", "SEP", "OCT", "NOV", "DEC",
];
const WEEK_NAMES: [&str; 7] = ["SUN", "MON", "TUE", "WED", "THU", "FRI", "SAT"];
const WEEK_CN: [&str; 7] = ["日", "一", "二", "三", "四", "五", "六"];

/// 字段的书写形状，只用于生成中文解释。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldShape {
    /// 星号：全部取值。
    Any,
    /// `*/n`：按步长均匀分布。
    EveryStep(u32),
    /// `a-b` 或 `a-b/n`。
    Range(u32, u32, Option<u32>),
    /// 单个值或逗号列表。
    Values,
}

/// 解析后的字段：命中的全部取值 + 书写形状。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Field {
    pub shape: FieldShape,
    pub values: Vec<u32>,
}

/// 把月份/星期的三字母缩写换算成数字；不是缩写就按十进制解析。
fn token_value(token: &str, def: &FieldDef) -> Result<u32, String> {
    let upper = token.trim().to_ascii_uppercase();
    if upper.is_empty() {
        return Err(format!("{}段缺少取值", def.name));
    }
    if def.name == "月"
        && let Some(i) = MONTH_NAMES.iter().position(|n| *n == upper)
    {
        return Ok(i as u32 + 1);
    }
    if def.name == "周"
        && let Some(i) = WEEK_NAMES.iter().position(|n| *n == upper)
    {
        return Ok(i as u32);
    }
    upper
        .parse::<u32>()
        .map_err(|_| format!("{}段的「{token}」不是数字", def.name))
}

/// 解析一个字段：支持 `*`、`a`、`a-b`、`a,b`、`*/n`、`a-b/n`、`a/n`。
pub fn parse_field(spec: &str, def: &FieldDef) -> Result<Field, String> {
    let spec = spec.trim();
    if spec.is_empty() {
        return Err(format!("{}段不能为空", def.name));
    }
    let parts: Vec<&str> = spec.split(',').map(|p| p.trim()).collect();
    let mut values = BTreeSet::new();
    let mut shape = FieldShape::Values;
    for part in parts.iter() {
        if part.is_empty() {
            return Err(format!("{}段有空的列表项", def.name));
        }
        let (base, step) = match part.split_once('/') {
            Some((base, step_text)) => {
                let step: u32 = step_text
                    .trim()
                    .parse()
                    .map_err(|_| format!("{}段的步长「{}」不是整数", def.name, step_text.trim()))?;
                if step == 0 {
                    return Err(format!("{}段的步长不能为 0", def.name));
                }
                (base.trim(), Some(step))
            }
            None => (*part, None),
        };
        let (start, end) = if base == "*" {
            (def.min, def.max)
        } else if let Some((a, b)) = base.split_once('-') {
            (token_value(a, def)?, token_value(b, def)?)
        } else {
            let value = token_value(base, def)?;
            if step.is_some() {
                (value, def.max)
            } else {
                (value, value)
            }
        };
        for value in [start, end] {
            if value < def.min || value > def.max {
                return Err(format!(
                    "{}段的「{value}」超出范围 {}–{}",
                    def.name, def.min, def.max
                ));
            }
        }
        if start > end {
            return Err(format!("{}段的区间「{part}」起点大于终点", def.name));
        }
        let step = step.unwrap_or(1);
        let mut value = start;
        while value <= end {
            values.insert(value);
            value += step;
        }
        if parts.len() == 1 {
            shape = if base == "*" {
                match step_opt(part) {
                    Some(n) => FieldShape::EveryStep(n),
                    None => FieldShape::Any,
                }
            } else if base.contains('-') {
                FieldShape::Range(start, end, step_opt(part))
            } else if step_opt(part).is_some() {
                FieldShape::Range(start, def.max, step_opt(part))
            } else {
                FieldShape::Values
            };
        }
    }
    Ok(Field {
        shape,
        values: values.into_iter().collect(),
    })
}

/// 取字段写法里的步长。
fn step_opt(part: &str) -> Option<u32> {
    part.split_once('/')
        .and_then(|(_, step)| step.trim().parse().ok())
}

/// 把若干取值拼成「1、2、3」。
fn join_numbers(values: &[u32]) -> String {
    values
        .iter()
        .map(|v| v.to_string())
        .collect::<Vec<_>>()
        .join("、")
}

/// 一条完整的定时规则。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Schedule {
    pub second: Option<Field>,
    pub minute: Field,
    pub hour: Field,
    pub day: Field,
    pub month: Field,
    pub week: Field,
}

/// 解析整条表达式；`second` 为真时要求六段。
pub fn parse_expression(input: &str, second: bool) -> Result<Schedule, String> {
    let tokens: Vec<&str> = input.split_whitespace().collect();
    let expected = if second { 6 } else { 5 };
    if tokens.len() != expected {
        return Err(format!(
            "表达式应为 {expected} 段，当前是 {} 段",
            tokens.len()
        ));
    }
    let (second_field, rest) = if second {
        (Some(parse_field(tokens[0], &SECOND)?), &tokens[1..])
    } else {
        (None, &tokens[..])
    };
    Ok(Schedule {
        second: second_field,
        minute: parse_field(rest[0], &MINUTE)?,
        hour: parse_field(rest[1], &HOUR)?,
        day: parse_field(rest[2], &DAY)?,
        month: parse_field(rest[3], &MONTH)?,
        week: parse_field(rest[4], &WEEK)?,
    })
}

impl Schedule {
    /// 中文解释：先给日期范围，再给时间点。
    pub fn describe(&self) -> String {
        let date = self.describe_date();
        let time = self.describe_time();
        format!("{date}{time}")
    }

    fn describe_date(&self) -> String {
        let mut out = String::new();
        match self.month.shape {
            FieldShape::Any => {}
            FieldShape::EveryStep(n) => out.push_str(&format!("每隔 {n} 个月")),
            _ => {
                let names: Vec<String> = self
                    .month
                    .values
                    .iter()
                    .map(|m| format!("{m} 月"))
                    .collect();
                out.push_str(&names.join("、"));
            }
        }
        match self.day.shape {
            FieldShape::Any => {}
            FieldShape::EveryStep(n) => {
                if !out.is_empty() {
                    out.push(' ');
                }
                out.push_str(&format!("每隔 {n} 天"));
            }
            _ => {
                if !out.is_empty() {
                    out.push(' ');
                }
                let days: Vec<String> = self.day.values.iter().map(|d| format!("{d} 日")).collect();
                out.push_str(&days.join("、"));
            }
        }
        match self.week.shape {
            FieldShape::Any => {}
            _ => {
                if !out.is_empty() {
                    out.push(' ');
                }
                let days: Vec<String> = self
                    .week
                    .values
                    .iter()
                    .map(|w| format!("周{}", WEEK_CN[(*w % 7) as usize]))
                    .collect();
                out.push_str(&days.join("、"));
            }
        }
        if out.is_empty() {
            out.push_str("每天");
        }
        out
    }

    fn describe_time(&self) -> String {
        let single_time = matches!(self.hour.shape, FieldShape::Values)
            && self.hour.values.len() == 1
            && matches!(self.minute.shape, FieldShape::Values)
            && self.minute.values.len() == 1;
        if single_time {
            let h = self.hour.values[0];
            let m = self.minute.values[0];
            let s = self
                .second
                .as_ref()
                .filter(|f| f.values.len() == 1)
                .map(|f| format!(":{:02}", f.values[0]))
                .unwrap_or_default();
            return format!(" {h:02}:{m:02}{s} 触发");
        }
        let mut parts: Vec<String> = Vec::new();
        if let Some(second) = &self.second {
            parts.push(match second.shape {
                FieldShape::Any => "每秒".to_string(),
                FieldShape::EveryStep(n) => format!("每 {n} 秒"),
                _ => format!("第 {} 秒", join_numbers(&second.values)),
            });
        }
        parts.push(match self.minute.shape {
            FieldShape::Any => "每分钟".to_string(),
            FieldShape::EveryStep(n) => format!("每 {n} 分钟"),
            _ => format!("第 {} 分", join_numbers(&self.minute.values)),
        });
        parts.push(match self.hour.shape {
            FieldShape::Any => "每小时".to_string(),
            FieldShape::EveryStep(n) => format!("每 {n} 小时"),
            _ => format!("{} 点", join_numbers(&self.hour.values)),
        });
        format!(" {} 触发", parts.join("、"))
    }
}

/// 常用预设：标签 + 表达式。
pub const PRESETS: [(&str, &str); 8] = [
    ("每分钟", "* * * * *"),
    ("每 5 分钟", "*/5 * * * *"),
    ("每小时整点", "0 * * * *"),
    ("每天 09:00", "0 9 * * *"),
    ("每天零点", "0 0 * * *"),
    ("每周一 09:00", "0 9 * * 1"),
    ("每月 1 日零点", "0 0 1 * *"),
    ("每年元旦零点", "0 0 1 1 *"),
];

/// 生成表达式用的六个输入框状态。
pub struct CrontabPage {
    pub second: String,
    pub minute: String,
    pub hour: String,
    pub day: String,
    pub month: String,
    pub week: String,
    with_seconds: bool,
    expression: String,
    explain: String,
    error: String,
    copied: bool,
}

impl CrontabPage {
    pub fn new() -> Self {
        let mut page = Self {
            second: "0".to_string(),
            minute: "0".to_string(),
            hour: "9".to_string(),
            day: "*".to_string(),
            month: "*".to_string(),
            week: "*".to_string(),
            with_seconds: false,
            expression: String::new(),
            explain: String::new(),
            error: String::new(),
            copied: false,
        };
        page.rebuild();
        page
    }

    /// 按当前六段输入重算表达式与解释。
    pub fn rebuild(&mut self) {
        self.copied = false;
        let input = self.joined();
        match parse_expression(&input, self.with_seconds) {
            Ok(schedule) => {
                self.expression = input.trim().to_string();
                self.explain = schedule.describe();
                self.error.clear();
            }
            Err(message) => {
                self.expression.clear();
                self.explain.clear();
                self.error = message;
            }
        }
    }

    fn joined(&self) -> String {
        if self.with_seconds {
            format!(
                "{} {} {} {} {} {}",
                self.second.trim(),
                self.minute.trim(),
                self.hour.trim(),
                self.day.trim(),
                self.month.trim(),
                self.week.trim()
            )
        } else {
            format!(
                "{} {} {} {} {}",
                self.minute.trim(),
                self.hour.trim(),
                self.day.trim(),
                self.month.trim(),
                self.week.trim()
            )
        }
    }

    /// 套用一个预设表达式。
    pub fn apply_preset(&mut self, expression: &str) {
        let tokens: Vec<&str> = expression.split_whitespace().collect();
        if tokens.len() == 5 {
            self.with_seconds = false;
            self.minute = tokens[0].to_string();
            self.hour = tokens[1].to_string();
            self.day = tokens[2].to_string();
            self.month = tokens[3].to_string();
            self.week = tokens[4].to_string();
        } else if tokens.len() == 6 {
            self.with_seconds = true;
            self.second = tokens[0].to_string();
            self.minute = tokens[1].to_string();
            self.hour = tokens[2].to_string();
            self.day = tokens[3].to_string();
            self.month = tokens[4].to_string();
            self.week = tokens[5].to_string();
        }
        self.rebuild();
    }

    fn ui_impl(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        ui.column().w_fill().h_fill().gap(8).children(|ui| {
            ui.row().w_fill().items_center().gap(6).children(|ui| {
                if chip(ui, t, "五段（分 时 日 月 周）", !self.with_seconds) {
                    self.with_seconds = false;
                    self.rebuild();
                    ui.request_repaint();
                }
                if chip(ui, t, "六段（含秒）", self.with_seconds) {
                    self.with_seconds = true;
                    self.rebuild();
                    ui.request_repaint();
                }
                ui.spacer();
                if ui.button("清空").ghost().small().clicked() {
                    self.minute = "*".to_string();
                    self.hour = "*".to_string();
                    self.day = "*".to_string();
                    self.month = "*".to_string();
                    self.week = "*".to_string();
                    self.second = "0".to_string();
                    self.rebuild();
                    ui.request_repaint();
                }
            });

            ui.row().w_fill().items_end().gap(8).children(|ui| {
                if self.with_seconds {
                    field_box(ui, t, "秒", &mut self.second);
                }
                field_box(ui, t, "分", &mut self.minute);
                field_box(ui, t, "时", &mut self.hour);
                field_box(ui, t, "日", &mut self.day);
                field_box(ui, t, "月", &mut self.month);
                field_box(ui, t, "周", &mut self.week);
            });

            ui.column().w_fill().gap(4).children(|ui| {
                ui.text("常用预设")
                    .text_size(font_px(10.0))
                    .text_color(t.muted);
                ui.row().w_fill().gap(6).children(|ui| {
                    for (label, expression) in PRESETS.iter() {
                        let active = self.expression == *expression;
                        if chip(ui, t, label, active) {
                            self.apply_preset(expression);
                            ui.request_repaint();
                        }
                    }
                });
            });

            ui.text("表达式")
                .text_size(font_px(10.0))
                .text_color(t.muted);
            let mut expression = self.expression.clone();
            ui.text_input(&mut expression)
                .mono()
                .read_only()
                .w_fill()
                .placeholder("表达式会随上方输入实时生成");

            ui.text("解释")
                .text_size(font_px(10.0))
                .text_color(t.muted);
            ui.text(if self.explain.is_empty() {
                "—"
            } else {
                &self.explain
            })
            .text_size(font_px(12.0))
            .text_color(t.text);

            ui.row().w_fill().items_center().gap(10).children(|ui| {
                copy_button(ui, t, &self.expression, &mut self.copied);
                ui.spacer();
                stat(ui, t, "支持 * a a-b a,b */n a-b/n 与月份、星期缩写");
            });
            error(ui, t, &self.error);
            note(
                ui,
                t,
                "日与周同时限定时，多数 cron 实现取两者的并集；标准 cron 不支持秒段，秒段只在部分实现（如 Quartz 风格的六段）里有效。",
            );
        });
    }
}

/// 一个字段输入框。
fn field_box(ui: &mut Ui<'_>, t: &Tokens, label: &str, value: &mut String) {
    ui.column().w_fill().gap(3).children(|ui| {
        ui.text(label).text_size(font_px(9.0)).text_color(t.muted);
        ui.text_input(value).mono().small().w_fill();
    });
}

impl Default for CrontabPage {
    fn default() -> Self {
        Self::new()
    }
}

impl Page for CrontabPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        self.ui_impl(ui, t);
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(CrontabPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_common_shapes() {
        let any = parse_field("*", &MINUTE).unwrap();
        assert_eq!(any.shape, FieldShape::Any);
        assert_eq!(any.values.len(), 60);

        let step = parse_field("*/15", &MINUTE).unwrap();
        assert_eq!(step.shape, FieldShape::EveryStep(15));
        assert_eq!(step.values, vec![0, 15, 30, 45]);

        let range = parse_field("1-5", &DAY).unwrap();
        assert_eq!(range.shape, FieldShape::Range(1, 5, None));
        assert_eq!(range.values, vec![1, 2, 3, 4, 5]);

        let list = parse_field("1,3,5", &DAY).unwrap();
        assert_eq!(list.values, vec![1, 3, 5]);
    }

    #[test]
    fn parses_names_and_stepped_range() {
        let month = parse_field("jan-mar", &MONTH).unwrap();
        assert_eq!(month.values, vec![1, 2, 3]);
        let week = parse_field("MON-FRI", &WEEK).unwrap();
        assert_eq!(week.values, vec![1, 2, 3, 4, 5]);
        let stepped = parse_field("0-30/10", &MINUTE).unwrap();
        assert_eq!(stepped.values, vec![0, 10, 20, 30]);
    }

    #[test]
    fn rejects_bad_input() {
        assert!(parse_field("", &MINUTE).is_err());
        assert!(parse_field("60", &MINUTE).is_err());
        assert!(parse_field("0", &DAY).is_err());
        assert!(parse_field("*/0", &MINUTE).is_err());
        assert!(parse_field("9-3", &MINUTE).is_err());
        assert!(parse_field("a,b", &MINUTE).is_err());
        assert!(parse_expression("* * * *", false).is_err());
        assert!(parse_expression("* * * * * *", false).is_err());
        assert!(parse_expression("0 0 9 * * *", true).is_ok());
    }

    #[test]
    fn describes_daily_and_every_minute() {
        let daily = parse_expression("0 9 * * *", false).unwrap();
        assert_eq!(daily.describe(), "每天 09:00 触发");
        let every = parse_expression("* * * * *", false).unwrap();
        assert!(every.describe().contains("每分钟"));
        let weekly = parse_expression("0 9 * * 1", false).unwrap();
        assert_eq!(weekly.describe(), "周一 09:00 触发");
        let yearly = parse_expression("0 0 1 1 *", false).unwrap();
        assert_eq!(yearly.describe(), "1 月 1 日 00:00 触发");
    }

    #[test]
    fn page_rebuild_reports_errors() {
        let mut page = CrontabPage::new();
        assert!(page.error.is_empty(), "默认输入应合法");
        assert_eq!(page.explain, "每天 09:00 触发");
        page.minute = "99".to_string();
        page.rebuild();
        assert!(!page.error.is_empty());
        assert!(page.expression.is_empty());
        page.apply_preset("*/5 * * * *");
        assert_eq!(page.minute, "*/5");
        assert!(page.error.is_empty());
        assert_eq!(page.expression, "*/5 * * * *");
    }
}
