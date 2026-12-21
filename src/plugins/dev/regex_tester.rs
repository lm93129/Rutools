//! 正则测试：pattern + flags + 测试文本，高亮匹配、列出捕获组、预览替换结果。

use cpui::Ui;
use regex::{Regex, RegexBuilder};

use crate::plugins::Page;
use crate::plugins::kit::{copy_button, error, note, stat};
use crate::theme::{Tokens, font_px};

/// 正则的五个常用开关。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Flags {
    pub ignore_case: bool,
    pub multi_line: bool,
    pub dot_all: bool,
    pub ignore_space: bool,
    pub swap_greed: bool,
}

impl Flags {
    /// 打开着的标志字母，用于提示。
    pub fn letters(&self) -> String {
        let mut out = String::new();
        if self.ignore_case {
            out.push('i');
        }
        if self.multi_line {
            out.push('m');
        }
        if self.dot_all {
            out.push('s');
        }
        if self.ignore_space {
            out.push('x');
        }
        if self.swap_greed {
            out.push('U');
        }
        out
    }
}

/// 一个匹配项及其捕获组。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MatchInfo {
    pub start: usize,
    pub end: usize,
    pub text: String,
    /// 第 1 组开始（不含第 0 组整体）。
    pub groups: Vec<Option<String>>,
}

/// 用给定开关编译正则；错误提示前补上中文。
pub fn build_regex(pattern: &str, flags: Flags) -> Result<Regex, String> {
    if pattern.is_empty() {
        return Err("请先填写正则表达式".to_string());
    }
    RegexBuilder::new(pattern)
        .case_insensitive(flags.ignore_case)
        .multi_line(flags.multi_line)
        .dot_matches_new_line(flags.dot_all)
        .ignore_whitespace(flags.ignore_space)
        .swap_greed(flags.swap_greed)
        .build()
        .map_err(|e| format!("正则表达式无效：{e}"))
}

/// 单个最大返回的匹配条数，防止在超长文本上卡住。
pub const MAX_MATCHES: usize = 300;

/// 找出全部匹配（含捕获组），最多返回 [`MAX_MATCHES`] 条。
pub fn find_matches(regex: &Regex, text: &str) -> Vec<MatchInfo> {
    let mut out = Vec::new();
    for caps in regex.captures_iter(text) {
        let Some(whole) = caps.get(0) else {
            continue;
        };
        let groups = (1..caps.len())
            .map(|index| caps.get(index).map(|m| m.as_str().to_string()))
            .collect();
        out.push(MatchInfo {
            start: whole.start(),
            end: whole.end(),
            text: whole.as_str().to_string(),
            groups,
        });
        if out.len() >= MAX_MATCHES {
            break;
        }
    }
    out
}

/// 把匹配结果换成字节区间，供文本输入框高亮。
pub fn highlight_ranges(matches: &[MatchInfo]) -> Vec<(usize, usize)> {
    matches
        .iter()
        .filter(|m| m.end > m.start)
        .map(|m| (m.start, m.end))
        .collect()
}

/// 用 `$1` 这类语法做替换预览；不存在的组在 regex 里会变成空串。
pub fn replace_preview(regex: &Regex, text: &str, replacement: &str) -> String {
    regex.replace_all(text, replacement).into_owned()
}

/// 页面状态。
pub struct RegexTesterPage {
    pattern: String,
    flags: Flags,
    text: String,
    replacement: String,
    matches: Vec<MatchInfo>,
    replaced: String,
    error: String,
    copied: bool,
}

impl RegexTesterPage {
    pub fn new() -> Self {
        Self {
            pattern: String::new(),
            flags: Flags::default(),
            text: String::new(),
            replacement: String::new(),
            matches: Vec::new(),
            replaced: String::new(),
            error: String::new(),
            copied: false,
        }
    }

    /// 重新编译并计算匹配与替换预览。
    pub fn rebuild(&mut self) {
        self.copied = false;
        self.matches.clear();
        self.replaced.clear();
        if self.pattern.is_empty() {
            self.error.clear();
            return;
        }
        match build_regex(&self.pattern, self.flags) {
            Ok(regex) => {
                self.matches = find_matches(&regex, &self.text);
                self.replaced = replace_preview(&regex, &self.text, &self.replacement);
                self.error.clear();
            }
            Err(message) => self.error = message,
        }
    }

    fn ui_impl(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        ui.column().w_fill().h_fill().gap(8).children(|ui| {
            ui.row().w_fill().items_center().gap(6).children(|ui| {
                ui.text("pattern")
                    .text_size(font_px(10.0))
                    .text_color(t.muted);
                if ui
                    .text_input(&mut self.pattern)
                    .mono()
                    .w_fill()
                    .placeholder("例如 (?<word>\\w+)-(\\d+)")
                    .response()
                    .changed()
                {
                    self.rebuild();
                }
            });

            ui.row().w_fill().items_center().gap(6).children(|ui| {
                ui.text("flags")
                    .text_size(font_px(10.0))
                    .text_color(t.muted);
                let sources: [(&str, &str); 5] = [
                    ("i 忽略大小写", "ignore_case"),
                    ("m 多行", "multi_line"),
                    ("s . 匹配换行", "dot_all"),
                    ("x 忽略空白", "ignore_space"),
                    ("U 交换贪婪", "swap_greed"),
                ];
                for (label, key) in sources {
                    let flag = match key {
                        "ignore_case" => &mut self.flags.ignore_case,
                        "multi_line" => &mut self.flags.multi_line,
                        "dot_all" => &mut self.flags.dot_all,
                        "ignore_space" => &mut self.flags.ignore_space,
                        _ => &mut self.flags.swap_greed,
                    };
                    if ui.checkbox(flag, label).changed() {
                        self.rebuild();
                    }
                }
                ui.spacer();
                if ui.button("示例").ghost().small().clicked() {
                    self.pattern = SAMPLE_PATTERN.to_string();
                    self.text = SAMPLE_TEXT.to_string();
                    self.replacement = SAMPLE_REPLACEMENT.to_string();
                    self.rebuild();
                    ui.request_repaint();
                }
                if ui.button("清空").ghost().small().clicked() {
                    self.pattern.clear();
                    self.text.clear();
                    self.replacement.clear();
                    self.rebuild();
                    ui.request_repaint();
                }
            });

            ui.text(format!("测试文本 · {} 个匹配", self.matches.len()))
                .text_size(font_px(10.0))
                .text_color(t.muted);
            let ranges = highlight_ranges(&self.matches);
            let mut input = ui.text_input(&mut self.text).multiline(7).mono().w_fill();
            for (start, end) in ranges {
                input = input.highlight(start..end, t.primary.alpha(0.25));
            }
            if input.response().changed() {
                self.rebuild();
            }

            ui.row().w_fill().items_center().gap(6).children(|ui| {
                ui.text("替换").text_size(font_px(10.0)).text_color(t.muted);
                if ui
                    .text_input(&mut self.replacement)
                    .mono()
                    .small()
                    .w_fill()
                    .placeholder("例如 $2-$1，留空则只显示原文本")
                    .response()
                    .changed()
                {
                    self.rebuild();
                }
            });

            ui.scroll().w_fill().h_fill().children(|ui| {
                ui.column().w_fill().gap(2).children(|ui| {
                    if self.pattern.is_empty() {
                        note(
                            ui,
                            t,
                            "填好 pattern 与测试文本后，这里会列出每个匹配和捕获组。",
                        );
                    }
                    for (index, m) in self.matches.iter().take(60).enumerate() {
                        ui.row().w_fill().gap(6).children(|ui| {
                            ui.text(format!("#{}", index + 1))
                                .text_size(font_px(9.0))
                                .text_color(t.muted);
                            ui.text(format!("[{}–{}]", m.start, m.end))
                                .text_size(font_px(9.0))
                                .mono()
                                .text_color(t.link);
                            ui.text(self.visible(&m.text))
                                .text_size(font_px(10.0))
                                .mono()
                                .text_color(t.text);
                            for (group, value) in m.groups.iter().enumerate() {
                                let shown = value.clone().unwrap_or_else(|| "—".to_string());
                                ui.text(format!("${} = {}", group + 1, self.visible(&shown)))
                                    .text_size(font_px(9.0))
                                    .mono()
                                    .text_color(t.muted);
                            }
                        });
                    }
                    if self.matches.len() > 60 {
                        note(ui, t, "还有更多匹配，只展示前 60 条。");
                    }

                    if !self.replaced.is_empty() {
                        ui.text("替换预览")
                            .text_size(font_px(10.0))
                            .text_color(t.muted);
                        ui.text(self.visible(&self.replaced))
                            .text_size(font_px(10.0))
                            .mono()
                            .text_color(t.text);
                    }
                });
            });

            ui.row().w_fill().items_center().gap(10).children(|ui| {
                copy_button(ui, t, &self.replaced, &mut self.copied);
                ui.spacer();
                stat(
                    ui,
                    t,
                    &format!(
                        "flags: {}",
                        if self.flags.letters().is_empty() {
                            "无".to_string()
                        } else {
                            self.flags.letters()
                        }
                    ),
                );
            });
            error(ui, t, &self.error);
            note(
                ui,
                t,
                "高亮基于 rust regex 语法：支持命名组 (?<name>…)，不支持反向引用与环视。",
            );
        });
    }

    /// 太长的文本只截前 120 个字符显示，避免一行撑破布局。
    fn visible(&self, text: &str) -> String {
        let mut shown: String = text.chars().take(120).collect();
        if text.chars().count() > 120 {
            shown.push('…');
        }
        shown.replace('\n', "\\n").replace('\r', "\\r")
    }
}

const SAMPLE_PATTERN: &str = "(?<word>[a-z]+)-(\\d+)";
const SAMPLE_TEXT: &str = "order-1024 and user-7 and item-33";
const SAMPLE_REPLACEMENT: &str = "$word#$2";

impl Default for RegexTesterPage {
    fn default() -> Self {
        Self::new()
    }
}

impl Page for RegexTesterPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        self.ui_impl(ui, t);
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(RegexTesterPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_matches_with_groups() {
        let regex = build_regex("(\\w+)-(\\d+)", Flags::default()).unwrap();
        let matches = find_matches(&regex, "a-1 b-22");
        assert_eq!(matches.len(), 2);
        assert_eq!(matches[0].start, 0);
        assert_eq!(matches[0].end, 3);
        assert_eq!(
            matches[0].groups,
            vec![Some("a".to_string()), Some("1".to_string())]
        );
    }

    #[test]
    fn flags_change_matching() {
        let flags = Flags {
            ignore_case: true,
            ..Flags::default()
        };
        let regex = build_regex("abc", flags).unwrap();
        assert_eq!(find_matches(&regex, "ABC abc").len(), 2);
        let plain = build_regex("abc", Flags::default()).unwrap();
        assert_eq!(find_matches(&plain, "ABC abc").len(), 1);
        assert_eq!(flags.letters(), "i");
    }

    #[test]
    fn invalid_pattern_reports_error() {
        let err = build_regex("(", Flags::default()).unwrap_err();
        assert!(err.contains("正则表达式无效"));
        assert!(build_regex("", Flags::default()).is_err());
    }

    #[test]
    fn replace_preview_uses_group_refs() {
        let regex = build_regex("(\\w+)-(\\d+)", Flags::default()).unwrap();
        assert_eq!(replace_preview(&regex, "a-1 b-22", "$2:$1"), "1:a 22:b");
    }

    #[test]
    fn highlight_ranges_skip_empty_matches() {
        let regex = build_regex("a*", Flags::default()).unwrap();
        let matches = find_matches(&regex, "ba");
        let ranges = highlight_ranges(&matches);
        assert!(ranges.iter().all(|(start, end)| end > start));
        assert!(ranges.contains(&(1, 2)));
    }

    #[test]
    fn page_rebuilds_on_input() {
        let mut page = RegexTesterPage::new();
        page.pattern = "(\\d+)".to_string();
        page.text = "a 12 b 345".to_string();
        page.replacement = "[$1]".to_string();
        page.rebuild();
        assert!(page.error.is_empty());
        assert_eq!(page.matches.len(), 2);
        assert_eq!(page.replaced, "a [12] b [345]");
        page.pattern = "(".to_string();
        page.rebuild();
        assert!(page.matches.is_empty());
        assert!(!page.error.is_empty());
    }
}
