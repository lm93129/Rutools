//! ETA 计算器：由任务总量、已完成量与已用时间估算剩余耗时与完成时刻。

use chrono::TimeZone;
use cpui::Ui;

use crate::plugins::Page;
use crate::plugins::kit::{chip, error, note, section};
use crate::theme::{Tokens, font_px};

/// 估算结果。
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EtaEstimate {
    /// 预计还要多少秒。
    pub remaining_secs: f64,
    /// 按当前速度完成全部任务所需的总秒数。
    pub total_secs: f64,
    /// 每秒完成量。
    pub rate: f64,
    /// 已完成比例（0–100）。
    pub percent: f64,
}

/// 核心估算：剩余时间 = 剩余量 ÷（已完成量 ÷ 已用时间）。
pub fn estimate(total: f64, done: f64, elapsed_secs: f64) -> Result<EtaEstimate, String> {
    if !total.is_finite() || total <= 0.0 {
        return Err("总任务量必须是大于 0 的数字".to_string());
    }
    if !done.is_finite() || done < 0.0 {
        return Err("已完成量不能为负数".to_string());
    }
    if done > total {
        return Err(format!("已完成量 {done} 超过总任务量 {total}，请检查输入"));
    }
    if !elapsed_secs.is_finite() || elapsed_secs <= 0.0 {
        return Err("已用时间必须大于 0".to_string());
    }
    if done == 0.0 {
        return Err("已完成量为 0，无法推算速度；请先完成一部分任务再计算".to_string());
    }
    let rate = done / elapsed_secs;
    let remaining_secs = (total - done) / rate;
    let total_secs = total / rate;
    if !remaining_secs.is_finite() || !total_secs.is_finite() {
        return Err("数值过大，无法估算".to_string());
    }
    Ok(EtaEstimate {
        remaining_secs,
        total_secs,
        rate,
        percent: done / total * 100.0,
    })
}

/// 把秒数格式化为「X 天 X 小时 X 分 X 秒」，只保留非零单位。
pub fn format_duration(seconds: f64) -> String {
    if !seconds.is_finite() || seconds < 0.0 {
        return "—".to_string();
    }
    let total = seconds.round() as u64;
    if total == 0 {
        return "0 秒".to_string();
    }
    let days = total / 86_400;
    let hours = total % 86_400 / 3_600;
    let minutes = total % 3_600 / 60;
    let secs = total % 60;
    let mut parts = Vec::new();
    if days > 0 {
        parts.push(format!("{days} 天"));
    }
    if hours > 0 {
        parts.push(format!("{hours} 小时"));
    }
    if minutes > 0 {
        parts.push(format!("{minutes} 分"));
    }
    if secs > 0 || parts.is_empty() {
        parts.push(format!("{secs} 秒"));
    }
    parts.join(" ")
}

/// 由起始时间戳与剩余秒数算出完成时刻（本地时区）。
pub fn finish_text(now_epoch_secs: i64, remaining_secs: f64) -> String {
    let add = if remaining_secs.is_finite() && remaining_secs > 0.0 {
        remaining_secs.ceil() as i64
    } else {
        0
    };
    let Some(timestamp) = now_epoch_secs.checked_add(add) else {
        return "超出可表示的时间范围".to_string();
    };
    match chrono::Local.timestamp_opt(timestamp, 0).single() {
        Some(moment) => moment.format("%Y-%m-%d %H:%M:%S").to_string(),
        None => "超出可表示的时间范围".to_string(),
    }
}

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

/// ETA 页面。
pub struct EtaPage {
    total: String,
    done: String,
    elapsed: String,
    /// true 表示已用时间以小时计，false 表示分钟。
    hours: bool,
    result: Option<EtaEstimate>,
    error: String,
    copied: bool,
}

impl EtaPage {
    pub fn new() -> Self {
        let mut page = Self {
            total: "500".to_string(),
            done: "25".to_string(),
            elapsed: "10".to_string(),
            hours: false,
            result: None,
            error: String::new(),
            copied: false,
        };
        page.refresh();
        page
    }

    fn refresh(&mut self) {
        self.copied = false;
        if self.total.trim().is_empty()
            || self.done.trim().is_empty()
            || self.elapsed.trim().is_empty()
        {
            self.result = None;
            self.error.clear();
            return;
        }
        let total = match parse_number(&self.total, "总任务量") {
            Ok(v) => v,
            Err(e) => {
                self.result = None;
                self.error = e;
                return;
            }
        };
        let done = match parse_number(&self.done, "已完成量") {
            Ok(v) => v,
            Err(e) => {
                self.result = None;
                self.error = e;
                return;
            }
        };
        let elapsed = match parse_number(&self.elapsed, "已用时间") {
            Ok(v) => v,
            Err(e) => {
                self.result = None;
                self.error = e;
                return;
            }
        };
        let elapsed_secs = if self.hours {
            elapsed * 3600.0
        } else {
            elapsed * 60.0
        };
        match estimate(total, done, elapsed_secs) {
            Ok(value) => {
                self.result = Some(value);
                self.error.clear();
            }
            Err(message) => {
                self.result = None;
                self.error = message;
            }
        }
    }

    fn summary(&self) -> String {
        let Some(value) = self.result else {
            return String::new();
        };
        let now = chrono::Local::now().timestamp();
        format!(
            "进度：{:.1}%\n预计剩余：{}\n完成时刻：{}\n总耗时：{}\n平均速度：{:.2} 个/分钟",
            value.percent,
            format_duration(value.remaining_secs),
            finish_text(now, value.remaining_secs),
            format_duration(value.total_secs),
            value.rate * 60.0
        )
    }
}

impl Page for EtaPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            ui.row().w_fill().gap(10).children(|ui| {
                ui.column().w_fill().gap(4).children(|ui| {
                    ui.text("总任务量")
                        .text_size(font_px(10.0))
                        .text_color(t.muted);
                    let resp = ui
                        .text_input(&mut self.total)
                        .w_fill()
                        .placeholder("500")
                        .response();
                    if resp.changed() {
                        self.refresh();
                    }
                });
                ui.column().w_fill().gap(4).children(|ui| {
                    ui.text("已完成量")
                        .text_size(font_px(10.0))
                        .text_color(t.muted);
                    let resp = ui
                        .text_input(&mut self.done)
                        .w_fill()
                        .placeholder("25")
                        .response();
                    if resp.changed() {
                        self.refresh();
                    }
                });
                ui.column().w_fill().gap(4).children(|ui| {
                    ui.text("已用时间")
                        .text_size(font_px(10.0))
                        .text_color(t.muted);
                    let resp = ui
                        .text_input(&mut self.elapsed)
                        .w_fill()
                        .placeholder("10")
                        .response();
                    if resp.changed() {
                        self.refresh();
                    }
                });
            });
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                ui.text("已用时间单位")
                    .text_size(font_px(10.0))
                    .text_color(t.muted);
                if chip(ui, t, "分钟", !self.hours) {
                    self.hours = false;
                    self.refresh();
                    ui.request_repaint();
                }
                if chip(ui, t, "小时", self.hours) {
                    self.hours = true;
                    self.refresh();
                    ui.request_repaint();
                }
                ui.spacer();
                if ui.button("示例").ghost().small().clicked() {
                    self.total = "500".to_string();
                    self.done = "25".to_string();
                    self.elapsed = "10".to_string();
                    self.hours = false;
                    self.refresh();
                    ui.request_repaint();
                }
                if ui.button("清空").ghost().small().clicked() {
                    self.total.clear();
                    self.done.clear();
                    self.elapsed.clear();
                    self.refresh();
                    ui.request_repaint();
                }
            });
            error(ui, t, &self.error);
            match &self.result {
                Some(_) => {
                    section(ui, t, "估算结果");
                    let summary = self.summary();
                    t.card(ui.column().w_fill().p(12).gap(4), t.radius)
                        .children(|ui| {
                            for line in summary.lines() {
                                ui.text(line).text_size(font_px(12.0)).text_color(t.text);
                            }
                        });
                    ui.row().w_fill().items_center().gap(6).children(|ui| {
                        if ui.button("复制结果").small().clicked() {
                            ui.copy_text(summary.clone());
                            self.copied = true;
                        }
                        if self.copied {
                            ui.text("已复制").text_size(font_px(9.0)).text_color(t.link);
                        }
                    });
                }
                None => note(ui, t, "填写总量、已完成量与已用时间后即时估算。"),
            }
            note(
                ui,
                t,
                "假设之后保持相同速度；完成时刻按当前本地时间加上预计剩余时间计算。",
            );
        });
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(EtaPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-6, "{a} != {b}");
    }

    #[test]
    fn estimate_from_progress() {
        let value = estimate(500.0, 25.0, 600.0).unwrap();
        close(value.rate, 25.0 / 600.0);
        close(value.remaining_secs, 19.0 * 600.0);
        close(value.total_secs, 20.0 * 600.0);
        close(value.percent, 5.0);
    }

    #[test]
    fn completed_task_has_zero_remaining() {
        let value = estimate(100.0, 100.0, 30.0).unwrap();
        close(value.remaining_secs, 0.0);
        close(value.percent, 100.0);
    }

    #[test]
    fn zero_progress_and_invalid_input_are_rejected() {
        assert!(estimate(100.0, 0.0, 60.0).is_err());
        assert!(estimate(0.0, 0.0, 60.0).is_err());
        assert!(estimate(100.0, 120.0, 60.0).is_err());
        assert!(estimate(100.0, 10.0, 0.0).is_err());
        assert!(estimate(100.0, -1.0, 60.0).is_err());
        assert!(parse_number("abc", "总任务量").is_err());
        assert!(parse_number("", "总任务量").is_err());
        assert!(parse_number("NaN", "总任务量").is_err());
    }

    #[test]
    fn durations_are_human_readable() {
        assert_eq!(format_duration(0.0), "0 秒");
        assert_eq!(format_duration(59.4), "59 秒");
        assert_eq!(format_duration(3661.0), "1 小时 1 分 1 秒");
        assert_eq!(format_duration(86_400.0), "1 天");
        assert_eq!(format_duration(90.0), "1 分 30 秒");
        assert_eq!(format_duration(-1.0), "—");
    }

    #[test]
    fn finish_time_advances_by_remaining() {
        let text = finish_text(0, 60.0);
        assert_eq!(text.len(), 19, "格式应为 YYYY-MM-DD HH:MM:SS：{text}");
        assert_eq!(finish_text(0, 0.0), finish_text(0, -5.0));
    }
}
