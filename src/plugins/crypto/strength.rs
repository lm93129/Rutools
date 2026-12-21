//! 密码强度分析：按字符集与长度估算熵，再对常见弱口令、重复和连续序列扣分。
//!
//! 这是本地启发式估算，不是 zxcvbn 那种带词典的概率模型，页面里也写明。

use cpui::Ui;

use crate::plugins::Page;
use crate::plugins::crypto::shared::{heading, label};
use crate::theme::{Tokens, font_px};

/// 常见弱口令（小写比较）。列表不大，只为说明「就算是长口令，常见也是弱口令」。
const COMMON: [&str; 24] = [
    "123456",
    "12345678",
    "123456789",
    "12345",
    "qwerty",
    "abc123",
    "admin",
    "letmein",
    "welcome",
    "monkey",
    "111111",
    "000000",
    "iloveyou",
    "dragon",
    "sunshine",
    "princess",
    "football",
    "master",
    "hunter2",
    "qwerty123",
    "admin123",
    "1q2w3e4r",
    "888888",
    "666666",
];

/// 分析结果。
#[derive(Clone, Debug, PartialEq)]
pub struct Analysis {
    /// 估算的熵（位）。
    pub bits: f64,
    /// 评级：很弱 / 弱 / 中等 / 强 / 很强。
    pub rating: &'static str,
    /// 字符集大小。
    pub charset: usize,
    pub length: usize,
    /// 扣分与提示。
    pub notes: Vec<String>,
    /// 粗略的在线、离线破解时间。
    pub online: String,
    pub offline: String,
}

/// 估算字符集大小：出现的每一类字符都算进池子。
pub fn charset_size(pw: &str) -> usize {
    let mut lower = false;
    let mut upper = false;
    let mut digit = false;
    let mut symbol = false;
    let mut other = false;
    for ch in pw.chars() {
        if ch.is_ascii_lowercase() {
            lower = true;
        } else if ch.is_ascii_uppercase() {
            upper = true;
        } else if ch.is_ascii_digit() {
            digit = true;
        } else if ch.is_ascii() {
            symbol = true;
        } else {
            other = true;
        }
    }
    let mut size = 0;
    if lower {
        size += 26;
    }
    if upper {
        size += 26;
    }
    if digit {
        size += 10;
    }
    if symbol {
        size += 33;
    }
    if other {
        size += 100;
    }
    size
}

/// 最长连续序列长度（升序或降序，按 ASCII 码差 ±1）。
fn sequential_run(pw: &str) -> usize {
    let bytes: Vec<u8> = pw.bytes().collect();
    let mut best = 0;
    let mut run = 1;
    for window in bytes.windows(2) {
        let diff = window[1] as i32 - window[0] as i32;
        if diff == 1 || diff == -1 {
            run += 1;
            best = best.max(run);
        } else {
            run = 1;
        }
    }
    best
}

/// 是否由短块重复拼成（如 abcabcabc）。
fn repeated_block(pw: &str) -> bool {
    let chars: Vec<char> = pw.chars().collect();
    if chars.len() < 4 {
        return false;
    }
    for size in 1..=chars.len() / 2 {
        if !chars.len().is_multiple_of(size) {
            continue;
        }
        if chars.chunks(size).all(|chunk| chunk == &chars[..size]) {
            return true;
        }
    }
    false
}

/// 把秒数写成中文的可读时间。
pub fn human_time(seconds: f64) -> String {
    if !seconds.is_finite() {
        return "几乎永远".to_string();
    }
    if seconds < 1.0 {
        return "瞬间".to_string();
    }
    let minute = 60.0;
    let hour = minute * 60.0;
    let day = hour * 24.0;
    let year = day * 365.25;
    if seconds < minute {
        format!("{:.0} 秒", seconds)
    } else if seconds < hour {
        format!("{:.0} 分钟", seconds / minute)
    } else if seconds < day {
        format!("{:.0} 小时", seconds / hour)
    } else if seconds < year {
        format!("{:.0} 天", seconds / day)
    } else if seconds < year * 1e6 {
        format!("{:.0} 年", seconds / year)
    } else {
        "超过一百万年".to_string()
    }
}

/// 分析一个口令。
pub fn analyse(pw: &str) -> Analysis {
    let length = pw.chars().count();
    let charset = charset_size(pw);
    let mut bits = if length == 0 || charset == 0 {
        0.0
    } else {
        length as f64 * (charset as f64).log2()
    };
    let mut notes: Vec<String> = Vec::new();

    if length == 0 {
        notes.push("还没有输入口令".to_string());
    }
    let lower = pw.to_lowercase();
    if COMMON.contains(&lower.as_str()) {
        bits = bits.min(8.0);
        notes.push("命中常见弱口令列表，几乎立刻会被猜中".to_string());
    }
    if length > 0 {
        let unique = {
            let mut chars: Vec<char> = pw.chars().collect();
            chars.sort_unstable();
            chars.dedup();
            chars.len()
        };
        if unique * 2 <= length && length >= 4 {
            bits *= 0.5;
            notes.push("字符重复很多，实际变化比看上去少".to_string());
        }
        if repeated_block(pw) {
            bits *= 0.5;
            notes.push("整串像是某个短块重复拼出来的".to_string());
        }
        let run = sequential_run(pw);
        if run >= 3 {
            bits -= (run as f64 - 2.0) * 3.0;
            notes.push(format!("有 {run} 个字符是连续的序列（如 abc、123）"));
        }
        if pw.len() < 8 {
            notes.push("长度不足 8 位".to_string());
        }
    }
    if bits < 0.0 {
        bits = 0.0;
    }

    let rating = if length == 0 || bits < 28.0 {
        "很弱"
    } else if bits < 36.0 {
        "弱"
    } else if bits < 60.0 {
        "中等"
    } else if bits < 80.0 {
        "强"
    } else {
        "很强"
    };

    // 在线：限速 10 次/秒；离线：GPU 每秒 100 亿次。
    let guesses = 2f64.powf(bits.min(1024.0));
    let online = human_time(guesses / 10.0);
    let offline = human_time(guesses / 1e10);

    Analysis {
        bits,
        rating,
        charset,
        length,
        notes,
        online,
        offline,
    }
}

pub struct StrengthPage {
    pw: String,
    analysis: Option<Analysis>,
}

impl StrengthPage {
    pub fn new() -> Self {
        Self {
            pw: String::new(),
            analysis: None,
        }
    }

    fn refresh(&mut self) {
        self.analysis = if self.pw.is_empty() {
            None
        } else {
            Some(analyse(&self.pw))
        };
    }
}

impl Page for StrengthPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            heading(ui, t, "输入口令");
            if ui
                .text_input(&mut self.pw)
                .w_fill()
                .revealable()
                .placeholder("输入要分析的密码，不会离开本机")
                .response()
                .changed()
            {
                self.refresh();
            }

            if let Some(analysis) = &self.analysis {
                ui.row().w_fill().items_center().gap(16).children(|ui| {
                    ui.text(format!("{:.1} bits", analysis.bits))
                        .text_size(font_px(20.0))
                        .font_weight(t.title_weight())
                        .text_color(match analysis.rating {
                            "很弱" | "弱" => t.danger,
                            "中等" => t.accent,
                            _ => t.ok,
                        });
                    ui.text(analysis.rating)
                        .text_size(font_px(14.0))
                        .text_color(t.text);
                    ui.spacer();
                    ui.text(format!(
                        "{} 位 · 字符集 {} 种",
                        analysis.length, analysis.charset
                    ))
                    .text_size(font_px(10.0))
                    .text_color(t.muted);
                });

                ui.row().w_fill().gap(16).children(|ui| {
                    ui.column().gap(2).children(|ui| {
                        label(ui, t, "在线破解（每秒 10 次）");
                        ui.text(&analysis.online)
                            .text_size(font_px(11.0))
                            .text_color(t.text);
                    });
                    ui.column().gap(2).children(|ui| {
                        label(ui, t, "离线破解（每秒 100 亿次）");
                        ui.text(&analysis.offline)
                            .text_size(font_px(11.0))
                            .text_color(t.text);
                    });
                });

                if !analysis.notes.is_empty() {
                    heading(ui, t, "扣分与提示");
                    ui.scroll().w_fill().h_fill().children(|ui| {
                        ui.column().w_fill().gap(3).children(|ui| {
                            for note in &analysis.notes {
                                ui.text(format!("· {note}"))
                                    .text_size(font_px(10.0))
                                    .text_color(t.danger);
                            }
                        });
                    });
                }
            } else {
                ui.text("输入口令后显示熵值、评级和粗略的破解耗时。")
                    .text_size(font_px(11.0))
                    .text_color(t.muted);
            }

            ui.spacer();
            ui.text("这是本地启发式估算：按字符集 × 长度算熵，再惩罚常见弱口令、重复与连续序列。")
                .text_size(font_px(9.0))
                .text_color(t.muted);
            ui.text("它不是 zxcvbn 的概率模型，也不懂真实泄露词典，仅供参考。")
                .text_size(font_px(9.0))
                .text_color(t.muted);
        });
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(StrengthPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn empty_and_common_passwords_are_weak() {
        let empty = analyse("");
        assert_eq!(empty.bits, 0.0);
        assert_eq!(empty.rating, "很弱");

        let common = analyse("123456");
        assert!(common.bits <= 8.0);
        assert_eq!(common.rating, "很弱");
        assert!(common.notes.iter().any(|n| n.contains("常见弱口令")));
    }

    #[test]
    fn long_mixed_pw_is_strong() {
        let analysis = analyse("Tr0ub4dor&3xQ!");
        assert!(analysis.bits > 60.0, "bits = {}", analysis.bits);
        assert!(analysis.rating == "强" || analysis.rating == "很强");
        assert_eq!(analysis.charset, 26 + 26 + 10 + 33);
        assert!(analysis.notes.is_empty(), "{:?}", analysis.notes);
    }

    #[test]
    fn repeats_and_sequences_are_penalised() {
        let plain = analyse("abcdefgh");
        assert!(plain.notes.iter().any(|n| n.contains("连续")));
        assert!(plain.bits < 8.0 * 26f64.log2());

        let repeated = analyse("abcabcabc");
        assert!(repeated.notes.iter().any(|n| n.contains("重复")));
        let single = analyse("aaaaaaaaaaaaaaaa");
        assert!(single.bits < 20.0);
    }

    #[test]
    fn charset_counts_each_class() {
        assert_eq!(charset_size("abc"), 26);
        assert_eq!(charset_size("a1"), 36);
        assert_eq!(charset_size("aA1!"), 95);
        assert_eq!(charset_size("中文"), 100);
        assert_eq!(charset_size(""), 0);
    }

    #[test]
    fn human_time_has_chinese_units() {
        assert_eq!(human_time(0.5), "瞬间");
        assert_eq!(human_time(30.0), "30 秒");
        assert_eq!(human_time(3600.0), "1 小时");
        assert!(human_time(1e12).ends_with('年'));
        assert_eq!(human_time(f64::INFINITY), "几乎永远");
    }
}
