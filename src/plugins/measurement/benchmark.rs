//! 基准测试：跑内置微基准，统计总耗时、单次耗时与每秒操作数。
//!
//! 计时只用 [`std::time::Instant`]；运算结果交给 [`std::hint::black_box`]
//! 防止优化器把整段循环删掉。基准在后台线程里跑，界面只轮询结果，
//! 因此不会出现“每帧重算一遍”的问题。

use std::collections::HashMap;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use cpui::Ui;

use crate::plugins::Page;
use crate::plugins::kit::{chip, error as error_text, note, section, stat};
use crate::theme::{Tokens, font_px};

/// 内置微基准。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Bench {
    IntLoop,
    StringBuild,
    Sort,
    HashWalk,
    VecPush,
}

impl Bench {
    pub const ALL: [Bench; 5] = [
        Bench::IntLoop,
        Bench::StringBuild,
        Bench::Sort,
        Bench::HashWalk,
        Bench::VecPush,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Bench::IntLoop => "整数循环",
            Bench::StringBuild => "字符串拼接",
            Bench::Sort => "排序",
            Bench::HashWalk => "哈希遍历",
            Bench::VecPush => "向量追加",
        }
    }

    /// 一句话说明每次操作到底做了什么。
    pub fn detail(self) -> &'static str {
        match self {
            Bench::IntLoop => "累加 0..n 的平方，每次操作一次乘加",
            Bench::StringBuild => "每次操作向缓冲区追加 16 个字符",
            Bench::Sort => "每次操作对 256 个伪随机整数排序",
            Bench::HashWalk => "每次操作插入并遍历 128 个键值对",
            Bench::VecPush => "每次操作压入 64 个元素再清空",
        }
    }
}

/// 一次运行的结果。
#[derive(Clone, Copy, Debug)]
pub struct Report {
    pub bench: Bench,
    pub iterations: u64,
    pub total: Duration,
    /// 结果校验值，用来确认循环真的跑了。
    pub checksum: u64,
}

impl Report {
    /// 单次操作耗时。
    pub fn per_op(&self) -> Duration {
        if self.iterations == 0 {
            return Duration::ZERO;
        }
        self.total / self.iterations as u32
    }

    /// 每秒操作数；总耗时为 0 时返回 0，避免除零。
    pub fn ops_per_sec(&self) -> f64 {
        let seconds = self.total.as_secs_f64();
        if seconds <= 0.0 {
            return 0.0;
        }
        self.iterations as f64 / seconds
    }

    /// 结果的一行摘要，复制用。
    pub fn summary(&self) -> String {
        format!(
            "{} · {} 次 · 总耗时 {} · 单次 {} · {}/s · 校验 {:x}",
            self.bench.name(),
            self.iterations,
            format_duration(self.total),
            format_duration(self.per_op()),
            format_ops(self.ops_per_sec()),
            self.checksum
        )
    }
}

/// 整数循环：每次操作算一次平方累加。
pub fn bench_int_loop(iterations: u64) -> u64 {
    let mut acc: u64 = 0;
    for i in 0..iterations {
        let v = std::hint::black_box(i);
        acc = acc.wrapping_add(v.wrapping_mul(v));
    }
    std::hint::black_box(acc)
}

/// 字符串拼接：每次操作追加 16 个字符。
pub fn bench_string_build(iterations: u64) -> u64 {
    let mut buffer = String::with_capacity(64);
    for i in 0..iterations {
        for k in 0..16u64 {
            buffer.push(char::from(b'a' + ((i + k) % 26) as u8));
        }
        if buffer.len() > 4096 {
            buffer.clear();
        }
    }
    std::hint::black_box(buffer.len() as u64)
}

/// 排序：每次操作对 256 个伪随机整数排序。
pub fn bench_sort(iterations: u64) -> u64 {
    let mut data: Vec<u32> = (0..256u32).map(|i| i.wrapping_mul(2654435761)).collect();
    let mut acc = 0u64;
    for _ in 0..iterations {
        data.sort_unstable();
        acc = acc.wrapping_add(data[0] as u64);
        // 打散一次，保证下一轮排序不是已经排好的序列。
        data.reverse();
    }
    std::hint::black_box(acc)
}

/// 哈希遍历：每次操作插入并遍历 128 个键值对。
pub fn bench_hash_walk(iterations: u64) -> u64 {
    let mut acc = 0u64;
    for round in 0..iterations {
        let mut map: HashMap<u64, u64> = HashMap::with_capacity(128);
        for k in 0..128u64 {
            map.insert(k, k.wrapping_add(round));
        }
        acc = acc.wrapping_add(map.values().fold(0u64, |s, v| s.wrapping_add(*v)));
    }
    std::hint::black_box(acc)
}

/// 向量追加：每次操作压入 64 个元素后清空。
pub fn bench_vec_push(iterations: u64) -> u64 {
    let mut buffer: Vec<u64> = Vec::with_capacity(128);
    let mut acc = 0u64;
    for i in 0..iterations {
        for k in 0..64u64 {
            buffer.push(i.wrapping_add(k));
        }
        acc = acc.wrapping_add(buffer.len() as u64);
        buffer.clear();
    }
    std::hint::black_box(acc)
}

/// 解析迭代次数：只接受 1..=5000 万的整数。
pub fn parse_iterations(raw: &str) -> Result<u64, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("请填写迭代次数".to_string());
    }
    let digits = trimmed.replace('_', "");
    if !digits.chars().all(|c| c.is_ascii_digit()) {
        return Err(format!("`{trimmed}` 不是非负整数"));
    }
    let value: u64 = digits
        .parse()
        .map_err(|_| format!("`{trimmed}` 超出可表示范围"))?;
    if value == 0 {
        return Err("迭代次数至少为 1".to_string());
    }
    if value > MAX_ITERATIONS {
        return Err(format!(
            "迭代次数最多 {MAX_ITERATIONS}，再多会长时间占用界面"
        ));
    }
    Ok(value)
}

/// 迭代次数上限：五千万次足以拉开量级，又不至于让工具卡死。
pub const MAX_ITERATIONS: u64 = 50_000_000;

/// 把时长格式化成人能读的形式。
pub fn format_duration(duration: Duration) -> String {
    let nanos = duration.as_nanos();
    if nanos < 1_000 {
        format!("{nanos} ns")
    } else if nanos < 1_000_000 {
        format!("{:.2} µs", nanos as f64 / 1_000.0)
    } else if nanos < 1_000_000_000 {
        format!("{:.2} ms", nanos as f64 / 1_000_000.0)
    } else {
        format!("{:.3} s", nanos as f64 / 1_000_000_000.0)
    }
}

/// 每秒操作数按量级带单位，避免出现一长串数字。
pub fn format_ops(ops: f64) -> String {
    if !ops.is_finite() || ops <= 0.0 {
        return "0 ops".to_string();
    }
    if ops >= 1_000_000_000.0 {
        format!("{:.2} G ops", ops / 1_000_000_000.0)
    } else if ops >= 1_000_000.0 {
        format!("{:.2} M ops", ops / 1_000_000.0)
    } else if ops >= 1_000.0 {
        format!("{:.2} K ops", ops / 1_000.0)
    } else {
        format!("{ops:.0} ops")
    }
}

/// 同步跑一次基准（后台线程与单测共用）。
pub fn run_once(bench: Bench, iterations: u64) -> Report {
    let started = Instant::now();
    let checksum = match bench {
        Bench::IntLoop => bench_int_loop(iterations),
        Bench::StringBuild => bench_string_build(iterations),
        Bench::Sort => bench_sort(iterations),
        Bench::HashWalk => bench_hash_walk(iterations),
        Bench::VecPush => bench_vec_push(iterations),
    };
    Report {
        bench,
        iterations,
        total: started.elapsed(),
        checksum,
    }
}

/// 基准测试页。
pub struct BenchmarkPage {
    bench: Bench,
    iterations: String,
    error: String,
    running: Option<Receiver<Report>>,
    history: Vec<Report>,
    copied: bool,
}

impl BenchmarkPage {
    pub fn new() -> Self {
        Self {
            bench: Bench::IntLoop,
            iterations: "1000000".to_string(),
            error: String::new(),
            running: None,
            history: Vec::new(),
            copied: false,
        }
    }

    /// 启动一次后台运行；已在运行时直接忽略。
    fn start(&mut self) {
        if self.running.is_some() {
            return;
        }
        let iterations = match parse_iterations(&self.iterations) {
            Ok(value) => value,
            Err(message) => {
                self.error = message;
                return;
            }
        };
        self.error.clear();
        self.copied = false;
        let (sender, receiver) = channel();
        let bench = self.bench;
        std::thread::spawn(move || {
            let report = run_once(bench, iterations);
            let _ = sender.send(report);
        });
        self.running = Some(receiver);
    }

    /// 收一次后台结果；返回是否还在运行。
    fn poll(&mut self) -> bool {
        let Some(receiver) = &self.running else {
            return false;
        };
        match receiver.try_recv() {
            Ok(report) => {
                self.history.insert(0, report);
                self.history.truncate(10);
                self.running = None;
                false
            }
            Err(TryRecvError::Empty) => true,
            Err(TryRecvError::Disconnected) => {
                self.error = "基准线程意外结束，请重试".to_string();
                self.running = None;
                false
            }
        }
    }
}

impl Page for BenchmarkPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        let text = t.text;
        let muted = t.muted;
        let line = t.line;
        let accent = t.primary;

        let busy = self.poll();
        if busy {
            ui.request_repaint_after(Duration::from_millis(50));
        }

        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            ui.row().w_fill().items_center().gap(6).children(|ui| {
                for bench in Bench::ALL {
                    if chip(ui, t, bench.name(), self.bench == bench) {
                        if !busy {
                            self.bench = bench;
                            self.copied = false;
                        }
                        ui.request_repaint();
                    }
                }
            });
            note(ui, t, self.bench.detail());

            ui.row().w_fill().items_center().gap(8).children(|ui| {
                ui.text("迭代次数")
                    .text_size(font_px(10.0))
                    .text_color(muted);
                ui.text_input(&mut self.iterations)
                    .w(130)
                    .placeholder("1 - 50000000");
                for (label, value) in [
                    ("1 千", "1000"),
                    ("1 万", "10000"),
                    ("10 万", "100000"),
                    ("100 万", "1000000"),
                    ("1000 万", "10000000"),
                ] {
                    if chip(ui, t, label, self.iterations == value) {
                        self.iterations = value.to_string();
                        ui.request_repaint();
                    }
                }
            });
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                if ui.button("开始测试").primary().clicked() && !busy {
                    self.start();
                    ui.request_repaint();
                }
                if busy {
                    ui.text("运行中…")
                        .text_size(font_px(10.0))
                        .text_color(accent);
                } else {
                    note(
                        ui,
                        t,
                        "结果取一次运行的墙钟时间；机器负载会影响数值，建议多跑几次对比。",
                    );
                }
                ui.spacer();
            });

            error_text(ui, t, &self.error);

            if let Some(latest) = self.history.first() {
                t.card(ui.row().w_fill().items_center().gap(18).p(12), t.radius_md)
                    .children(|ui| {
                        for (label, value) in [
                            ("总耗时", format_duration(latest.total)),
                            ("单次操作", format_duration(latest.per_op())),
                            ("吞吐", format_ops(latest.ops_per_sec())),
                            ("校验值", format!("{:x}", latest.checksum)),
                        ] {
                            ui.column().gap(2).children(|ui| {
                                ui.text(label).text_size(font_px(9.0)).text_color(muted);
                                ui.text(value)
                                    .text_size(font_px(14.0))
                                    .font_weight(t.title_weight())
                                    .letter_spacing(t.title_tracking())
                                    .tabular_nums(true)
                                    .text_color(text);
                            });
                        }
                        ui.spacer();
                        if ui.button("复制结果").small().clicked() {
                            ui.copy_text(latest.summary());
                            self.copied = true;
                        }
                        if self.copied {
                            ui.text("已复制").text_size(font_px(9.0)).text_color(t.link);
                        }
                    });
            }

            ui.row().w_fill().items_center().children(|ui| {
                section(ui, t, "历史记录");
                ui.spacer();
                stat(ui, t, &format!("最多保留 {} 条", 10));
            });

            if self.history.is_empty() {
                note(
                    ui,
                    t,
                    "选择基准与迭代次数后点“开始测试”。测试在后台线程运行，界面不会卡住。",
                );
            } else {
                let history = self.history.clone();
                ui.scroll().w_fill().h_fill().children(|ui| {
                    ui.column().w_fill().gap(3).children(|ui| {
                        for report in history {
                            ui.row()
                                .w_fill()
                                .items_center()
                                .gap(12)
                                .px(10)
                                .py(5)
                                .rounded(t.radius_sm)
                                .border(1, line)
                                .children(|ui| {
                                    ui.text(report.bench.name())
                                        .text_size(font_px(11.0))
                                        .text_color(text)
                                        .w(80);
                                    ui.text(format!("{} 次", report.iterations))
                                        .text_size(font_px(10.0))
                                        .tabular_nums(true)
                                        .text_color(muted)
                                        .w(110);
                                    ui.text(format_duration(report.total))
                                        .text_size(font_px(10.0))
                                        .tabular_nums(true)
                                        .text_color(muted)
                                        .w(80);
                                    ui.text(format_duration(report.per_op()))
                                        .text_size(font_px(10.0))
                                        .tabular_nums(true)
                                        .text_color(muted)
                                        .w(80);
                                    ui.text(format_ops(report.ops_per_sec()))
                                        .text_size(font_px(10.0))
                                        .tabular_nums(true)
                                        .text_color(accent);
                                });
                        }
                    });
                });
            }
        });
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(BenchmarkPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn iteration_parser_accepts_plain_and_grouped_numbers() {
        assert_eq!(parse_iterations("1000").unwrap(), 1000);
        assert_eq!(parse_iterations(" 1_000_000 ").unwrap(), 1_000_000);
        assert!(parse_iterations("").unwrap_err().contains("请填写"));
        assert!(parse_iterations("0").unwrap_err().contains("至少"));
        assert!(
            parse_iterations("abc")
                .unwrap_err()
                .contains("不是非负整数")
        );
        assert!(parse_iterations("-5").unwrap_err().contains("不是非负整数"));
        assert!(
            parse_iterations(&(MAX_ITERATIONS + 1).to_string())
                .unwrap_err()
                .contains("最多")
        );
    }

    #[test]
    fn duration_and_rate_formatting() {
        assert_eq!(format_duration(Duration::from_nanos(500)), "500 ns");
        assert_eq!(format_duration(Duration::from_micros(1)), "1.00 µs");
        assert_eq!(format_duration(Duration::from_nanos(1_500)), "1.50 µs");
        assert_eq!(format_duration(Duration::from_millis(12)), "12.00 ms");
        assert_eq!(format_duration(Duration::from_millis(2500)), "2.500 s");
        assert_eq!(format_ops(0.0), "0 ops");
        assert_eq!(format_ops(12.0), "12 ops");
        assert_eq!(format_ops(1_500.0), "1.50 K ops");
        assert_eq!(format_ops(2_000_000.0), "2.00 M ops");
    }

    #[test]
    fn every_benchmark_produces_deterministic_checksums() {
        for bench in Bench::ALL {
            let first = run_once(bench, 16);
            let second = run_once(bench, 16);
            assert_eq!(first.checksum, second.checksum, "{bench:?} 校验值不稳定");
            assert_eq!(first.iterations, 16);
            assert!(first.total > Duration::ZERO);
        }
        // 整数循环的校验值可以手工复算：sum(i²) for i in 0..4。
        assert_eq!(bench_int_loop(4), 1 + 4 + 9);
        assert_eq!(bench_int_loop(0), 0);
    }

    #[test]
    fn report_rates_handle_zero_iterations() {
        let report = Report {
            bench: Bench::IntLoop,
            iterations: 0,
            total: Duration::from_millis(10),
            checksum: 0,
        };
        assert_eq!(report.per_op(), Duration::ZERO);
        assert_eq!(report.ops_per_sec(), 0.0);

        let report = Report {
            bench: Bench::IntLoop,
            iterations: 100,
            total: Duration::from_millis(50),
            checksum: 0xABC,
        };
        assert!((report.ops_per_sec() - 2000.0).abs() < 1.0);
        assert!(report.summary().contains("整数循环"));
    }
}
