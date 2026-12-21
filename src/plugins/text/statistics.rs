//! 文本统计：字符、单词、行、段落、句子、字节与词频，全部按实时输入重算。

use cpui::Ui;

use crate::plugins::Page;
use crate::plugins::kit::{note, section, stat};
use crate::theme::{Tokens, font_px};

/// 一份文本的全部统计结果。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TextStats {
    /// 字符数（含空格与换行）。
    pub chars_with_spaces: usize,
    /// 字符数（不含任何空白字符）。
    pub chars_without_spaces: usize,
    /// 单词数：按空白与标点切分。
    pub words: usize,
    /// 行数：按换行符切分。
    pub lines: usize,
    /// 段落数：被空行隔开的非空文本块。
    pub paragraphs: usize,
    /// 句子数：按句末标点切分。
    pub sentences: usize,
    /// UTF-8 编码后的字节数。
    pub utf8_bytes: usize,
    /// UTF-16 编码后的字节数（代理对按 2 个码元计）。
    pub utf16_bytes: usize,
    /// 中日韩字符数量，用于估算阅读速度。
    pub cjk_chars: usize,
}

impl TextStats {
    /// 估算阅读时间（分钟）；空文本为 0。
    ///
    /// 中文按每分钟 300 字、西文按每分钟 200 词折算，两者相加后向上取整。
    pub fn reading_minutes(&self) -> u32 {
        if self.chars_with_spaces == 0 {
            return 0;
        }
        let latin_words = self.words.saturating_sub(self.cjk_chars);
        let minutes = self.cjk_chars as f64 / 300.0 + latin_words as f64 / 200.0;
        let rounded = minutes.ceil() as u32;
        rounded.max(1)
    }

    /// 阅读时间的可读文案。
    pub fn reading_label(&self) -> String {
        match self.reading_minutes() {
            0 => "—".to_string(),
            m if m < 60 => format!("{m} 分钟"),
            m => format!("{} 小时 {} 分钟", m / 60, m % 60),
        }
    }
}

/// 判断字符是否属于中日韩文字范围（含扩展 A 与全角标点）。
pub fn is_cjk(c: char) -> bool {
    matches!(c as u32,
        0x3400..=0x4DBF | 0x4E00..=0x9FFF | 0xF900..=0xFAFF | 0x3040..=0x30FF | 0xAC00..=0xD7AF)
}

/// 句末标点：中西文都算。
fn is_sentence_end(c: char) -> bool {
    matches!(c, '.' | '!' | '?' | '。' | '！' | '？' | '…')
}

/// 统计一段文本。
pub fn analyze(text: &str) -> TextStats {
    let mut stats = TextStats {
        chars_with_spaces: text.chars().count(),
        chars_without_spaces: text.chars().filter(|c| !c.is_whitespace()).count(),
        words: text.split_whitespace().count(),
        lines: text.lines().count(),
        utf8_bytes: text.len(),
        utf16_bytes: text.encode_utf16().count() * 2,
        cjk_chars: text.chars().filter(|c| is_cjk(*c)).count(),
        ..TextStats::default()
    };
    // 空串的 lines() 为 0，界面上按 0 行显示更符合直觉。
    stats.paragraphs = text
        .split("\n\n")
        .filter(|block| !block.trim().is_empty())
        .count();
    if stats.paragraphs == 0 && !text.trim().is_empty() {
        stats.paragraphs = 1;
    }
    stats.sentences = count_sentences(text);
    stats
}

/// 句子数：按句末标点切分，忽略空片段。
pub fn count_sentences(text: &str) -> usize {
    let mut count = 0;
    let mut has_content = false;
    for c in text.chars() {
        if is_sentence_end(c) {
            if has_content {
                count += 1;
                has_content = false;
            }
        } else if !c.is_whitespace() {
            has_content = true;
        }
    }
    if has_content {
        count += 1;
    }
    count
}

/// 词频条目。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WordCount {
    pub word: String,
    pub count: usize,
}

/// 词频前 `limit` 名：按出现次数降序，次数相同按字典序。
pub fn top_words(text: &str, limit: usize) -> Vec<WordCount> {
    let mut map: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    let mut current = String::new();
    for c in text.chars() {
        if c.is_alphanumeric() {
            for lower in c.to_lowercase() {
                current.push(lower);
            }
        } else if !current.is_empty() {
            *map.entry(std::mem::take(&mut current)).or_insert(0) += 1;
        }
    }
    if !current.is_empty() {
        *map.entry(current).or_insert(0) += 1;
    }
    let mut items: Vec<WordCount> = map
        .into_iter()
        .map(|(word, count)| WordCount { word, count })
        .collect();
    items.sort_by(|a, b| b.count.cmp(&a.count).then_with(|| a.word.cmp(&b.word)));
    items.truncate(limit);
    items
}

/// 页面状态。
pub struct StatisticsPage {
    input: String,
    stats: TextStats,
    words: Vec<WordCount>,
}

impl StatisticsPage {
    /// 新建空页面。
    pub fn new() -> Self {
        Self {
            input: String::new(),
            stats: TextStats::default(),
            words: Vec::new(),
        }
    }

    /// 重算统计与词频。
    fn refresh(&mut self) {
        self.stats = analyze(&self.input);
        self.words = top_words(&self.input, 10);
    }

    fn ui_impl(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        ui.row().w_fill().h_fill().gap(14).children(|ui| {
            ui.column().w_fill().h_fill().gap(5).children(|ui| {
                ui.row().w_fill().items_center().gap(8).children(|ui| {
                    ui.text("输入文本")
                        .text_size(font_px(10.0))
                        .text_color(t.muted);
                    ui.spacer();
                    if !self.input.is_empty() && ui.button("清空").ghost().small().clicked() {
                        self.input.clear();
                        self.refresh();
                        ui.request_repaint();
                    }
                    if ui.button("示例").ghost().small().clicked() {
                        self.input = "好的文本工具应当即时反馈。\nGood tools answer instantly.\n\n试试粘贴一段你自己的文字，看看下面的统计如何变化。"
                            .to_string();
                        self.refresh();
                        ui.request_repaint();
                    }
                });
                if ui
                    .text_input(&mut self.input)
                    .multiline(16)
                    .w_fill()
                    .h_fill()
                    .placeholder("在这里输入或粘贴文本，统计结果实时更新")
                    .response()
                    .changed()
                {
                    self.refresh();
                }
            });

            ui.column().w(300).h_fill().gap(8).children(|ui| {
                section(ui, t, "文本统计");
                ui.grid_cols(2).w_fill().gap(6).children(|ui| {
                    for (label, value) in [
                        ("字符数（含空格）", self.stats.chars_with_spaces.to_string()),
                        ("字符数（不含空格）", self.stats.chars_without_spaces.to_string()),
                        ("单词数", self.stats.words.to_string()),
                        ("行数", self.stats.lines.to_string()),
                        ("段落数", self.stats.paragraphs.to_string()),
                        ("句子数", self.stats.sentences.to_string()),
                        ("字节数（UTF-8）", self.stats.utf8_bytes.to_string()),
                        ("字节数（UTF-16）", self.stats.utf16_bytes.to_string()),
                        ("预计阅读时间", self.stats.reading_label()),
                    ] {
                        let (_, _resp) = t
                            .card(ui.column().w_fill().gap(1).px(8).py(6), t.radius_md)
                            .children_with_response(|ui| {
                                ui.text(label)
                                    .text_size(font_px(9.0))
                                    .text_color(t.muted);
                                ui.text(value)
                                    .text_size(font_px(14.0))
                                    .font_weight(t.title_weight())
                                    .text_color(t.text);
                            });
                    }
                });

                section(ui, t, "词频 Top 10");
                if self.words.is_empty() {
                    note(ui, t, "输入文本后这里会列出出现最多的词");
                } else {
                    let top = self.words.first().map(|w| w.count).unwrap_or(1).max(1) as f32;
                    for item in &self.words {
                        ui.row().w_fill().items_center().gap(6).children(|ui| {
                            ui.text(&item.word)
                                .text_size(font_px(10.0))
                                .text_color(t.text)
                                .w(96.0)
                                .truncate();
                            ui.row()
                                .h(5)
                                .w(120.0)
                                .rounded(3)
                                .bg(t.hover)
                                .children(|ui| {
                                    let ratio = item.count as f32 / top;
                                    ui.row()
                                        .h(5)
                                        .w((120.0 * ratio).max(4.0))
                                        .rounded(3)
                                        .bg(t.primary)
                                        .children(|_| {});
                                });
                            ui.text(format!("{} 次", item.count))
                                .text_size(font_px(9.0))
                                .text_color(t.muted);
                        });
                    }
                }
                ui.spacer();
                stat(
                    ui,
                    t,
                    "字节数即 UTF-8 编码后的长度：中文 3 字节/字，ASCII 1 字节/字符。",
                );
            });
        });
    }
}

impl Page for StatisticsPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        self.ui_impl(ui, t);
    }
}

/// 页面工厂。
pub fn page() -> Box<dyn Page> {
    Box::new(StatisticsPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn counts_chinese_and_latin_text() {
        let stats = analyze("你好 world\n第二行");
        assert_eq!(stats.chars_with_spaces, 12);
        assert_eq!(stats.chars_without_spaces, 10);
        assert_eq!(stats.words, 3);
        assert_eq!(stats.lines, 2);
        assert_eq!(stats.utf8_bytes, "你好 world\n第二行".len());
        assert_eq!(
            stats.utf16_bytes,
            "你好 world\n第二行".encode_utf16().count() * 2
        );
        assert_eq!(stats.cjk_chars, 5);
    }

    #[test]
    fn empty_text_has_zero_stats() {
        let stats = analyze("");
        assert_eq!(stats, TextStats::default());
        assert_eq!(stats.reading_minutes(), 0);
        assert_eq!(stats.reading_label(), "—");
        assert!(top_words("", 10).is_empty());
    }

    #[test]
    fn sentences_follow_terminators() {
        assert_eq!(count_sentences("One. Two! Three?"), 3);
        assert_eq!(count_sentences("没有句号的句子"), 1);
        assert_eq!(count_sentences("第一句。第二句！"), 2);
        assert_eq!(count_sentences("   "), 0);
    }

    #[test]
    fn paragraphs_skip_blank_blocks() {
        let stats = analyze("a\n\nb\n\n\n\nc");
        assert_eq!(stats.paragraphs, 3);
        assert_eq!(analyze("   \n\n  ").paragraphs, 0);
    }

    #[test]
    fn top_words_are_ranked_and_limited() {
        let items = top_words("aa bb aa cc bb aa", 2);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].word, "aa");
        assert_eq!(items[0].count, 3);
        assert_eq!(items[1].word, "bb");
    }

    #[test]
    fn reading_time_grows_with_length() {
        let short = analyze("一句话。");
        let long = analyze(&"一句话。".repeat(600));
        assert_eq!(short.reading_minutes(), 1);
        assert!(long.reading_minutes() >= 2);
    }
}
