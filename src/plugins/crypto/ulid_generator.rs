//! ULID 生成器：26 位 Crockford Base32，前缀是毫秒时间戳，天然可按时间排序。

use cpui::Ui;
use ulid::Ulid;

use crate::plugins::Page;
use crate::plugins::crypto::shared::{copied_hint, heading, label};
use crate::theme::{Tokens, font_px};

/// Crockford Base32 字符表，用来校验编码合法性。
pub const ALPHABET: &[u8; 32] = b"0123456789ABCDEFGHJKMNPQRSTVWXYZ";

/// ULID 文本长度。
pub const LENGTH: usize = 26;

/// 生成 `count` 条 ULID 文本。
pub fn generate(count: usize) -> Result<Vec<String>, String> {
    if !(1..=50).contains(&count) {
        return Err(format!("数量需在 1–50 之间，当前是 {count}"));
    }
    Ok((0..count).map(|_| Ulid::new().to_string()).collect())
}

/// 校验一条文本是不是合法的 ULID，并给出中文原因。
pub fn validate(text: &str) -> Result<Ulid, String> {
    let trimmed = text.trim();
    let count = trimmed.chars().count();
    if count != LENGTH {
        return Err(format!("ULID 应为 {LENGTH} 个字符，当前是 {count} 个"));
    }
    if !trimmed
        .bytes()
        .all(|b| ALPHABET.contains(&b.to_ascii_uppercase()))
    {
        return Err("不是合法的 ULID：只允许 Crockford Base32 字符".to_string());
    }
    Ulid::from_string(&trimmed.to_ascii_uppercase())
        .map_err(|_| "不是合法的 ULID：只允许 Crockford Base32 字符，且首位不能超过 7".to_string())
}

/// 取 ULID 里的毫秒时间戳，用于展示可排序性。
pub fn timestamp_ms(ulid: &Ulid) -> u64 {
    ulid.timestamp_ms()
}

/// 把毫秒时间戳转成 `YYYY-MM-DD HH:MM:SS`（UTC），不依赖时区库。
pub fn format_utc(ms: u64) -> String {
    let seconds = ms / 1000;
    let (days, rem) = (seconds / 86_400, seconds % 86_400);
    let (hour, minute, second) = (rem / 3600, (rem % 3600) / 60, rem % 60);
    let (year, month, day) = civil_from_days(days as i64);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02} UTC")
}

/// 1970-01-01 起的天数换算成年月日（Howard Hinnant 的公历算法）。
fn civil_from_days(days: i64) -> (i64, u32, u32) {
    let z = days + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as u32;
    (if m <= 2 { y + 1 } else { y }, m, d)
}

pub struct UlidPage {
    count: u32,
    results: Vec<String>,
    error: String,
    copied: bool,
}

impl UlidPage {
    pub fn new() -> Self {
        Self {
            count: 5,
            results: Vec::new(),
            error: String::new(),
            copied: false,
        }
    }

    pub fn run(&mut self) {
        self.copied = false;
        match generate(self.count as usize) {
            Ok(values) => {
                self.results = values;
                self.error.clear();
            }
            Err(message) => {
                self.results.clear();
                self.error = message;
            }
        }
    }
}

impl Page for UlidPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        let mut run = false;
        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            ui.row().w_fill().items_end().gap(12).children(|ui| {
                ui.column().gap(4).children(|ui| {
                    label(ui, t, "数量");
                    if ui.number_input(&mut self.count, 1..=50).w(90).changed() {
                        run = true;
                    }
                });
                if ui.button("生成").primary().small().clicked() {
                    run = true;
                }
                ui.spacer();
                if ui.button("复制全部").small().clicked() {
                    ui.copy_text(self.results.join("\n"));
                    self.copied = true;
                    ui.request_repaint();
                }
                copied_hint(ui, t, if self.copied { "已复制到剪贴板" } else { "" });
            });

            heading(ui, t, "结果");
            ui.scroll().w_fill().h_fill().children(|ui| {
                ui.column().w_fill().gap(4).children(|ui| {
                    if self.results.is_empty() && self.error.is_empty() {
                        ui.text("点「生成」产出 ULID；同一毫秒内的多条也保持递增。")
                            .text_size(font_px(11.0))
                            .text_color(t.muted);
                    }
                    for value in self.results.clone() {
                        ui.row().w_fill().items_center().gap(10).children(|ui| {
                            ui.text(&value)
                                .text_size(font_px(12.0))
                                .mono()
                                .selectable()
                                .text_color(t.text)
                                .w_fill();
                            if let Ok(ulid) = validate(&value) {
                                ui.text(format_utc(timestamp_ms(&ulid)))
                                    .text_size(font_px(9.0))
                                    .text_color(t.muted);
                            }
                            if ui.button("复制").ghost().small().clicked() {
                                ui.copy_text(value.clone());
                                self.copied = true;
                                ui.request_repaint();
                            }
                        });
                    }
                });
            });

            if !self.error.is_empty() {
                ui.text(&self.error)
                    .text_size(font_px(10.0))
                    .text_color(t.danger);
            }
            ui.text("26 位 Crockford Base32：前 10 位是毫秒时间戳、后 16 位是随机数，按字符串排序即按时间排序。")
                .text_size(font_px(9.0))
                .text_color(t.muted);
        });
        if run {
            self.run();
            ui.request_repaint();
        }
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(UlidPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_sorted_unique_texts() {
        let values = generate(20).expect("应当生成成功");
        assert_eq!(values.len(), 20);
        for value in &values {
            assert_eq!(value.chars().count(), LENGTH);
            assert!(value.bytes().all(|b| ALPHABET.contains(&b)));
            assert!(validate(value).is_ok());
        }
        // 时间戳非递减：ULID 的排序价值来自前缀时间，同一毫秒内随机位不同。
        let stamps: Vec<u64> = values
            .iter()
            .map(|value| timestamp_ms(&validate(value).unwrap()))
            .collect();
        assert!(stamps.windows(2).all(|pair| pair[0] <= pair[1]));
        // 不重复。
        let mut unique = values.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), values.len());
    }

    #[test]
    fn rejects_bad_count_and_bad_text() {
        assert!(generate(0).is_err());
        assert!(generate(51).is_err());
        let message = generate(51).expect_err("越界要报错");
        assert!(message.contains("1–50"));

        let message = validate("ABC").expect_err("长度不对要报错");
        assert!(message.contains("26 个字符"));
        let message = validate("IIIIIIIIIIIIIIIIIIIIIIIIII").expect_err("非法字符要报错");
        assert!(message.contains("Crockford Base32"));
        // Crockford 排除了 I、L、O、U，避免和 1、0 混淆。
        assert!(validate("01ARZ3NDEKTSV4RRFFQ69G5FAU").is_err());
    }

    #[test]
    fn known_ulid_and_timestamp() {
        let ulid = validate("01ARZ3NDEKTSV4RRFFQ69G5FAV").expect("官方示例应合法");
        assert_eq!(timestamp_ms(&ulid), 1_469_922_850_259);
        assert_eq!(format_utc(timestamp_ms(&ulid)), "2016-07-30 23:54:10 UTC");
        // 小写输入也接受。
        assert!(validate("01arz3ndektsv4rrffq69g5fav").is_ok());
    }

    #[test]
    fn civil_conversion_matches_epoch() {
        assert_eq!(format_utc(0), "1970-01-01 00:00:00 UTC");
        assert_eq!(format_utc(1_700_000_000_000), "2023-11-14 22:13:20 UTC");
    }
}
