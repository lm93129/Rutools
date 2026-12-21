//! 计时器：开始 / 暂停 / 继续 / 重置 / 分段，百分秒精度。
//!
//! 计时核心只用 [`std::time::Instant`] 累加，界面每 10ms 请求一次重绘；
//! 分段记录保存的是“按下那一刻的总耗时”，差值由相邻两段相减得出。

use std::time::{Duration, Instant};

use cpui::{Key, Ui};

use crate::plugins::Page;
use crate::plugins::kit::{note, section, stat};
use crate::theme::{Tokens, font_px};

/// 一次分段：序号、按下时的总耗时、与上一段的差值。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Lap {
    /// 从 1 开始的分段序号。
    pub index: usize,
    /// 按下分段键时的总耗时。
    pub total: Duration,
    /// 与上一段（或起点）之间的差值。
    pub delta: Duration,
}

/// 计时器状态机：空闲 / 运行中 / 暂停。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Phase {
    Idle,
    Running,
    Paused,
}

/// 计时核心：与界面无关，可单测。
#[derive(Clone, Debug)]
pub struct Chronometer {
    phase: Phase,
    /// 已经累计的时长（不含当前这一段运行时间）。
    accumulated: Duration,
    /// 当前这段运行的起点；暂停或空闲时为 `None`。
    started_at: Option<Instant>,
    laps: Vec<Lap>,
    /// 上一段结束时的总耗时，用来算差值。
    last_split: Duration,
}

impl Default for Chronometer {
    fn default() -> Self {
        Self::new()
    }
}

impl Chronometer {
    pub fn new() -> Self {
        Self {
            phase: Phase::Idle,
            accumulated: Duration::ZERO,
            started_at: None,
            laps: Vec::new(),
            last_split: Duration::ZERO,
        }
    }

    pub fn phase(&self) -> Phase {
        self.phase
    }

    pub fn laps(&self) -> &[Lap] {
        &self.laps
    }

    /// 当前总耗时；运行中按“累计 + 本段已跑”实时计算。
    pub fn elapsed(&self) -> Duration {
        match self.started_at {
            Some(start) => self.accumulated + start.elapsed(),
            None => self.accumulated,
        }
    }

    /// 开始或继续：空闲时从零起算，暂停时接着上次的累计值。
    pub fn start(&mut self) {
        if self.phase == Phase::Running {
            return;
        }
        if self.phase == Phase::Idle {
            self.accumulated = Duration::ZERO;
            self.laps.clear();
            self.last_split = Duration::ZERO;
        }
        self.started_at = Some(Instant::now());
        self.phase = Phase::Running;
    }

    /// 暂停：把本段已跑的时间并入累计值。
    pub fn pause(&mut self) {
        if self.phase != Phase::Running {
            return;
        }
        if let Some(start) = self.started_at.take() {
            self.accumulated += start.elapsed();
        }
        self.phase = Phase::Paused;
    }

    /// 暂停 / 继续的开关。
    pub fn toggle(&mut self) {
        match self.phase {
            Phase::Running => self.pause(),
            Phase::Idle | Phase::Paused => self.start(),
        }
    }

    /// 重置：清空累计值与全部分段，回到空闲。
    pub fn reset(&mut self) {
        self.phase = Phase::Idle;
        self.accumulated = Duration::ZERO;
        self.started_at = None;
        self.laps.clear();
        self.last_split = Duration::ZERO;
    }

    /// 记一次分段；空闲状态下不记录，返回是否成功。
    pub fn lap(&mut self) -> bool {
        if self.phase == Phase::Idle {
            return false;
        }
        let total = self.elapsed();
        let delta = total.saturating_sub(self.last_split);
        self.last_split = total;
        self.laps.push(Lap {
            index: self.laps.len() + 1,
            total,
            delta,
        });
        true
    }
}

/// 把时长格式化成 `mm:ss.cc`；超过一小时自动补上 `hh:`。
pub fn format_elapsed(duration: Duration) -> String {
    let centis = duration.as_millis() / 10;
    let hundredths = centis % 100;
    let total_seconds = centis / 100;
    let seconds = total_seconds % 60;
    let minutes = (total_seconds / 60) % 60;
    let hours = total_seconds / 3600;
    if hours > 0 {
        format!("{hours:02}:{minutes:02}:{seconds:02}.{hundredths:02}")
    } else {
        format!("{minutes:02}:{seconds:02}.{hundredths:02}")
    }
}

/// 分段表的一行文本，复制时用。
pub fn lap_text(lap: &Lap) -> String {
    format!(
        "分段 {:02}  总计 {}  差值 {}",
        lap.index,
        format_elapsed(lap.total),
        format_elapsed(lap.delta)
    )
}

/// 计时器页面。
pub struct ChronometerPage {
    timer: Chronometer,
    copied: bool,
}

impl ChronometerPage {
    pub fn new() -> Self {
        Self {
            timer: Chronometer::new(),
            copied: false,
        }
    }

    /// 分段清单的纯文本，复制按钮用。
    fn export(&self) -> String {
        let mut out = format!("总计 {}", format_elapsed(self.timer.elapsed()));
        for lap in self.timer.laps() {
            out.push('\n');
            out.push_str(&lap_text(lap));
        }
        out
    }
}

impl Page for ChronometerPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        let text = t.text;
        let muted = t.muted;
        let line = t.line;
        let accent = t.primary;

        // 空格键控制开始 / 暂停；运行中每 10ms 刷一帧，让百分秒真的在走。
        if ui.take_key(Key::Space) {
            self.timer.toggle();
            ui.request_repaint();
        }
        if self.timer.phase() == Phase::Running {
            ui.request_repaint_after(Duration::from_millis(10));
        }

        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            let display = format_elapsed(self.timer.elapsed());
            let status = match self.timer.phase() {
                Phase::Idle => "空闲 · 按空格或“开始”计时",
                Phase::Running => "运行中 · 空格暂停",
                Phase::Paused => "已暂停 · 空格继续",
            };
            t.card(
                ui.column().w_fill().items_center().gap(4).py(18),
                t.radius,
            )
            .children(|ui| {
                ui.text(&display)
                    .text_size(56.0)
                    .font_weight(t.title_weight())
                    .letter_spacing(t.title_tracking())
                    .tabular_nums(true)
                    .text_color(text);
                ui.text(status).text_size(font_px(10.0)).text_color(muted);
            });

            ui.row().w_fill().items_center().gap(8).children(|ui| {
                let primary_label = match self.timer.phase() {
                    Phase::Running => "暂停",
                    Phase::Paused => "继续",
                    Phase::Idle => "开始",
                };
                if ui.button(primary_label).primary().clicked() {
                    self.timer.toggle();
                    self.copied = false;
                    ui.request_repaint();
                }
                if ui.button("分段").clicked() {
                    self.timer.lap();
                    self.copied = false;
                    ui.request_repaint();
                }
                if ui.button("重置").ghost().clicked() {
                    self.timer.reset();
                    self.copied = false;
                    ui.request_repaint();
                }
                ui.spacer();
                if ui.button("复制分段").small().clicked() {
                    ui.copy_text(self.export());
                    self.copied = true;
                }
                if self.copied {
                    ui.text("已复制")
                        .text_size(font_px(9.0))
                        .text_color(t.link);
                }
            });

            ui.separator();
            ui.row().w_fill().items_center().children(|ui| {
                section(ui, t, "分段记录");
                ui.spacer();
                stat(
                    ui,
                    t,
                    &format!("共 {} 段", self.timer.laps().len()),
                );
            });

            if self.timer.laps().is_empty() {
                note(
                    ui,
                    t,
                    "按空格开始或暂停；计时过程中按“分段”记录一圈，列表会显示每圈用时与相对上一圈的差值。",
                );
            } else {
                let laps = self.timer.laps().to_vec();
                let last = laps.len();
                let fastest = fastest_lap(&self.timer);
                ui.scroll().w_fill().h_fill().children(|ui| {
                    ui.column().w_fill().gap(3).children(|ui| {
                        for lap in laps {
                            let is_fastest = lap.delta == fastest;
                            ui.row()
                                .w_fill()
                                .items_center()
                                .gap(12)
                                .px(10)
                                .py(5)
                                .rounded(t.radius_sm)
                                .border(1, line)
                                .children(|ui| {
                                    ui.text(format!("{:02}", lap.index))
                                        .text_size(font_px(10.0))
                                        .text_color(muted)
                                        .w(24);
                                    ui.text(format_elapsed(lap.total))
                                        .text_size(font_px(12.0))
                                        .tabular_nums(true)
                                        .font_weight(t.title_weight())
                                        .letter_spacing(t.title_tracking())
                                        .text_color(text)
                                        .w(96);
                                    ui.text(format!("+{}", format_elapsed(lap.delta)))
                                        .text_size(font_px(10.0))
                                        .tabular_nums(true)
                                        .text_color(if is_fastest { accent } else { muted });
                                    ui.spacer();
                                    if lap.index == last {
                                        ui.text("最新")
                                            .text_size(font_px(9.0))
                                            .text_color(accent);
                                    }
                                });
                        }
                    });
                });
            }
        });
    }
}

/// 最快的一段；少于两段或全部相同时返回第一段，用于高亮。
fn fastest_lap(timer: &Chronometer) -> Duration {
    timer
        .laps()
        .iter()
        .map(|lap| lap.delta)
        .min()
        .unwrap_or(Duration::ZERO)
}

pub fn page() -> Box<dyn Page> {
    Box::new(ChronometerPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formatting_covers_minutes_and_hours() {
        assert_eq!(format_elapsed(Duration::ZERO), "00:00.00");
        assert_eq!(format_elapsed(Duration::from_millis(1234)), "00:01.23");
        assert_eq!(format_elapsed(Duration::from_secs(61)), "01:01.00");
        assert_eq!(format_elapsed(Duration::from_secs(3661)), "01:01:01.00");
        assert_eq!(format_elapsed(Duration::from_millis(9)), "00:00.00");
    }

    #[test]
    fn state_machine_pause_resume_reset() {
        let mut timer = Chronometer::new();
        assert_eq!(timer.phase(), Phase::Idle);
        assert!(!timer.lap(), "空闲时不能分段");
        timer.start();
        assert_eq!(timer.phase(), Phase::Running);
        timer.pause();
        assert_eq!(timer.phase(), Phase::Paused);
        let frozen = timer.elapsed();
        std::thread::sleep(Duration::from_millis(5));
        assert_eq!(timer.elapsed(), frozen, "暂停后总时长不应继续增长");
        timer.start();
        assert_eq!(timer.phase(), Phase::Running);
        timer.reset();
        assert_eq!(timer.phase(), Phase::Idle);
        assert_eq!(timer.elapsed(), Duration::ZERO);
        assert!(timer.laps().is_empty());
    }

    #[test]
    fn laps_accumulate_deltas() {
        let mut timer = Chronometer::new();
        timer.start();
        assert!(timer.lap());
        assert!(timer.lap());
        let laps = timer.laps();
        assert_eq!(laps.len(), 2);
        assert_eq!(laps[0].index, 1);
        assert_eq!(laps[1].index, 2);
        assert!(laps[1].total >= laps[0].total);
        assert!(laps[1].delta <= laps[1].total);
        // 第二段差值 = 第二段总计 - 第一段总计。
        assert_eq!(laps[1].delta, laps[1].total - laps[0].total);
    }

    #[test]
    fn restart_after_reset_clears_laps() {
        let mut timer = Chronometer::new();
        timer.start();
        timer.lap();
        timer.reset();
        timer.start();
        assert!(timer.laps().is_empty());
        assert_eq!(timer.phase(), Phase::Running);
    }

    #[test]
    fn lap_text_is_copy_ready() {
        let lap = Lap {
            index: 3,
            total: Duration::from_millis(90_000),
            delta: Duration::from_millis(1_500),
        };
        assert_eq!(lap_text(&lap), "分段 03  总计 01:30.00  差值 00:01.50");
    }
}
