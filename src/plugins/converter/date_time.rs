//! 日期时间转换：自动识别常见时间写法，输出多种标准格式与相对时间。

use chrono::{
    DateTime, FixedOffset, Local, NaiveDate, NaiveDateTime, SecondsFormat, TimeZone, Utc,
};
use cpui::Ui;

use crate::plugins::Page;
use crate::plugins::kit::{error, note, stat, text_area};
use crate::theme::{Tokens, font_px};

/// 不带时区的常见写法，按本机时区解释。
const NAIVE_FORMATS: [&str; 7] = [
    "%Y-%m-%d %H:%M:%S",
    "%Y-%m-%d %H:%M",
    "%Y-%m-%dT%H:%M:%S",
    "%Y-%m-%dT%H:%M",
    "%Y/%m/%d %H:%M:%S",
    "%Y-%m-%d",
    "%Y/%m/%d",
];

/// 按位数判断 Unix 时间戳单位：10 秒、13 毫秒、16 微秒、19 纳秒。
fn parse_unix(raw: &str) -> Option<DateTime<FixedOffset>> {
    let digits = raw.strip_prefix('-').unwrap_or(raw);
    if digits.is_empty() || !digits.chars().all(|c| c.is_ascii_digit()) {
        return None;
    }
    let value: i64 = raw.parse().ok()?;
    let (secs, nanos) = match digits.len() {
        10 => (value, 0),
        13 => (
            value.div_euclid(1_000),
            (value.rem_euclid(1_000) * 1_000_000) as u32,
        ),
        16 => (
            value.div_euclid(1_000_000),
            (value.rem_euclid(1_000_000) * 1_000) as u32,
        ),
        19 => (
            value.div_euclid(1_000_000_000),
            value.rem_euclid(1_000_000_000) as u32,
        ),
        _ => return None,
    };
    Utc.timestamp_opt(secs, nanos)
        .single()
        .map(|dt| dt.fixed_offset())
}

/// 解析用户输入：Unix 秒/毫秒、RFC 3339 / ISO 8601、RFC 2822 与常见本地时间写法。
pub fn parse_input(input: &str) -> Result<DateTime<FixedOffset>, String> {
    let raw = input.trim();
    if raw.is_empty() {
        return Err("请先输入一个时间".to_string());
    }
    if let Some(dt) = parse_unix(raw) {
        return Ok(dt);
    }
    if let Ok(dt) = DateTime::parse_from_rfc3339(raw) {
        return Ok(dt);
    }
    if let Ok(dt) = DateTime::parse_from_rfc2822(raw) {
        return Ok(dt);
    }
    for format in NAIVE_FORMATS {
        if let Ok(naive) = NaiveDateTime::parse_from_str(raw, format) {
            return localize(naive);
        }
        if let Ok(date) = NaiveDate::parse_from_str(raw, format) {
            let naive = date.and_hms_opt(0, 0, 0).ok_or("日期换算失败")?;
            return localize(naive);
        }
    }
    Err(format!(
        "无法识别「{raw}」：可输入 Unix 时间戳（10/13 位）、2024-02-29 13:45:00、2024-02-29T13:45:00+08:00 或 RFC 2822"
    ))
}

/// 把不带时区的时间解释成本机时区。
fn localize(naive: NaiveDateTime) -> Result<DateTime<FixedOffset>, String> {
    Local
        .from_local_datetime(&naive)
        .single()
        .map(|dt| dt.fixed_offset())
        .ok_or_else(|| "该时间在本机时区里不存在（夏令时跳变），请换一个时刻".to_string())
}

/// 相对时间描述；`now` 单独传入便于测试。
pub fn relative_label(target: DateTime<FixedOffset>, now: DateTime<FixedOffset>) -> String {
    let delta = target.timestamp() - now.timestamp();
    if delta == 0 {
        return "刚刚".to_string();
    }
    let abs = delta.unsigned_abs();
    let (value, unit) = if abs < 60 {
        (abs, "秒")
    } else if abs < 3_600 {
        (abs / 60, "分钟")
    } else if abs < 86_400 {
        (abs / 3_600, "小时")
    } else if abs < 2_592_000 {
        (abs / 86_400, "天")
    } else if abs < 31_536_000 {
        (abs / 2_592_000, "个月")
    } else {
        (abs / 31_536_000, "年")
    };
    if delta > 0 {
        format!("{value} {unit}后")
    } else {
        format!("{value} {unit}前")
    }
}

/// 把一个时刻展开成可复制的多行结果。
pub fn describe(dt: DateTime<FixedOffset>, now: DateTime<FixedOffset>) -> Vec<(String, String)> {
    let utc = dt.with_timezone(&Utc);
    let local = dt.with_timezone(&Local);
    vec![
        (
            "ISO 8601".to_string(),
            dt.to_rfc3339_opts(SecondsFormat::Secs, false),
        ),
        (
            "UTC".to_string(),
            utc.format("%Y-%m-%d %H:%M:%S UTC").to_string(),
        ),
        (
            "本地时间".to_string(),
            local.format("%Y-%m-%d %H:%M:%S %:z").to_string(),
        ),
        ("RFC 2822".to_string(), dt.to_rfc2822()),
        ("Unix 秒".to_string(), dt.timestamp().to_string()),
        ("Unix 毫秒".to_string(), dt.timestamp_millis().to_string()),
        ("相对时间".to_string(), relative_label(dt, now)),
    ]
}

/// 日期时间转换页的状态。
pub struct DateTimePage {
    input: String,
    rows: Vec<(String, String)>,
    error: String,
    copied: Option<usize>,
}

impl DateTimePage {
    pub fn new() -> Self {
        Self {
            input: String::new(),
            rows: Vec::new(),
            error: String::new(),
            copied: None,
        }
    }

    /// 用当前输入重算全部输出行。
    pub fn run(&mut self) {
        self.copied = None;
        self.rows.clear();
        self.error.clear();
        if self.input.trim().is_empty() {
            return;
        }
        match parse_input(&self.input) {
            Ok(dt) => self.rows = describe(dt, Local::now().fixed_offset()),
            Err(message) => self.error = message,
        }
    }
}

impl Page for DateTimePage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            ui.row().w_fill().items_center().gap(6).children(|ui| {
                if ui.button("示例").ghost().small().clicked() {
                    self.input = "2024-02-29 13:45:00".to_string();
                    self.run();
                    ui.request_repaint();
                }
                if ui.button("当前时间").ghost().small().clicked() {
                    self.input = Utc::now().to_rfc3339();
                    self.run();
                    ui.request_repaint();
                }
                if ui.button("清空").ghost().small().clicked() {
                    self.input.clear();
                    self.rows.clear();
                    self.error.clear();
                    self.copied = None;
                    ui.request_repaint();
                }
                ui.spacer();
                stat(ui, t, "Unix 时间戳 / ISO 8601 / RFC 3339 / 本地时间");
            });

            if text_area(
                ui,
                t,
                "时间输入",
                &mut self.input,
                2,
                "例如 2024-02-29 13:45:00、1709200000 或 2024-02-29T13:45:00+08:00",
            ) {
                self.run();
            }

            ui.scroll().w_fill().h_fill().children(|ui| {
                ui.column().w_fill().gap(4).children(|ui| {
                    let rows = self.rows.clone();
                    for (index, (label, value)) in rows.iter().enumerate() {
                        t.card(
                            ui.row().w_fill().items_center().gap(10).px(10).py(6),
                            t.radius_md,
                        )
                        .children(|ui| {
                            ui.column().w_fill().gap(1).children(|ui| {
                                ui.text(label)
                                    .text_size(font_px(9.0))
                                    .text_color(t.muted);
                                ui.text(value)
                                    .text_size(font_px(12.0))
                                    .mono()
                                    .text_color(t.text);
                            });
                            if ui.button("复制").ghost().small().clicked() {
                                ui.copy_text(value.clone());
                                self.copied = Some(index);
                            }
                            if self.copied == Some(index) {
                                ui.text("已复制")
                                    .text_size(font_px(9.0))
                                    .text_color(t.link);
                            }
                        });
                    }
                });
            });
            error(ui, t, &self.error);
            note(
                ui,
                t,
                "不带时区的时间按本机时区解释；时间戳按位数判断单位（10 秒 / 13 毫秒 / 16 微秒 / 19 纳秒）。",
            );
        });
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(DateTimePage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(secs: i64) -> DateTime<FixedOffset> {
        Utc.timestamp_opt(secs, 0).unwrap().fixed_offset()
    }

    #[test]
    fn parses_unix_units() {
        let seconds = parse_input("1709200000").unwrap();
        assert_eq!(seconds.timestamp(), 1_709_200_000);
        let millis = parse_input("1709200000123").unwrap();
        assert_eq!(millis.timestamp_millis(), 1_709_200_000_123);
        let micros = parse_input("1709200000123456").unwrap();
        assert_eq!(micros.timestamp_micros(), 1_709_200_000_123_456);
    }

    #[test]
    fn parses_iso_and_plain_forms() {
        let iso = parse_input("2024-02-29T13:45:00+08:00").unwrap();
        assert_eq!(iso.timestamp(), 1_709_185_500);
        let plain = parse_input("2024-02-29 13:45:00").unwrap();
        assert_eq!(
            plain.format("%Y-%m-%d %H:%M:%S").to_string(),
            "2024-02-29 13:45:00"
        );
        let date_only = parse_input("2024-02-29").unwrap();
        assert_eq!(date_only.format("%H:%M:%S").to_string(), "00:00:00");
    }

    #[test]
    fn rejects_garbage() {
        assert!(parse_input("").is_err());
        assert!(parse_input("昨天下午").is_err());
        assert!(parse_input("2024-13-45 99:99:99").is_err());
    }

    #[test]
    fn relative_wording() {
        let now = at(1_700_000_000);
        assert_eq!(relative_label(at(1_700_000_000), now), "刚刚");
        assert_eq!(relative_label(at(1_700_000_120), now), "2 分钟后");
        assert_eq!(relative_label(at(1_700_000_000 - 7_200), now), "2 小时前");
        assert_eq!(relative_label(at(1_700_000_000 + 172_800), now), "2 天后");
    }

    #[test]
    fn describe_covers_expected_rows() {
        let rows = describe(at(1_709_200_000), at(1_709_200_000));
        let labels: Vec<&str> = rows.iter().map(|(label, _)| label.as_str()).collect();
        assert_eq!(
            labels,
            vec![
                "ISO 8601",
                "UTC",
                "本地时间",
                "RFC 2822",
                "Unix 秒",
                "Unix 毫秒",
                "相对时间"
            ]
        );
        assert_eq!(rows[4].1, "1709200000");
        assert_eq!(rows[5].1, "1709200000000");
        assert_eq!(rows[6].1, "刚刚");
    }
}
