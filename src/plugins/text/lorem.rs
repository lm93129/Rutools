//! Lorem ipsum 占位文本生成：段落、每段句子、每句单词数三级可控。
//!
//! 随机词序由一个自带的小型伪随机数发生器驱动，同一个种子永远得到同一段文本，
//! 所以生成器本身是纯函数，可以直接单测。

use cpui::Ui;

use crate::plugins::Page;
use crate::plugins::kit::{copy_button, error, note, stat};
use crate::theme::{Tokens, font_px};

/// 经典开场句（拉丁文占位文本的传统首句，公版内容）。
pub const CLASSIC_OPENING: &str = "Lorem ipsum dolor sit amet, consectetur adipiscing elit.";

/// 经典拉丁词表：占位文本常用词，去掉重音后均为小写形式。
pub const VOCABULARY: &[&str] = &[
    "adipiscing",
    "aliqua",
    "aliquip",
    "amet",
    "anim",
    "aute",
    "cillum",
    "commodo",
    "consectetur",
    "consequat",
    "culpa",
    "cupidatat",
    "deserunt",
    "dolor",
    "dolore",
    "duis",
    "eiusmod",
    "elit",
    "enim",
    "esse",
    "est",
    "exercitation",
    "fugiat",
    "incididunt",
    "ipsum",
    "irure",
    "labore",
    "laboris",
    "laborum",
    "lorem",
    "magna",
    "minim",
    "mollit",
    "nisi",
    "nostrud",
    "nulla",
    "occaecat",
    "officia",
    "pariatur",
    "proident",
    "reprehenderit",
    "sint",
    "tempor",
    "ullamco",
    "veniam",
    "voluptate",
];

/// 段落数上限：再多页面也放不下，同时避免误输入拖慢界面。
pub const MAX_PARAGRAPHS: u32 = 12;
/// 每段句子数上限。
pub const MAX_SENTENCES: u32 = 12;
/// 每句单词数上限。
pub const MAX_WORDS: u32 = 40;

/// 生成参数。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct LoremOptions {
    /// 段落数。
    pub paragraphs: u32,
    /// 每段句子数。
    pub sentences: u32,
    /// 每句单词数。
    pub words: u32,
    /// 是否用经典首句作为第一段第一句。
    pub classic_opening: bool,
}

impl Default for LoremOptions {
    fn default() -> Self {
        Self {
            paragraphs: 3,
            sentences: 4,
            words: 12,
            classic_opening: true,
        }
    }
}

impl LoremOptions {
    /// 校验取值范围，越界时返回中文原因。
    pub fn validate(&self) -> Result<(), String> {
        if !(1..=MAX_PARAGRAPHS).contains(&self.paragraphs) {
            return Err(format!("段落数需要在 1–{MAX_PARAGRAPHS} 之间"));
        }
        if !(1..=MAX_SENTENCES).contains(&self.sentences) {
            return Err(format!("每段句子数需要在 1–{MAX_SENTENCES} 之间"));
        }
        if !(3..=MAX_WORDS).contains(&self.words) {
            return Err(format!("每句单词数需要在 3–{MAX_WORDS} 之间"));
        }
        Ok(())
    }
}

/// splitmix64：小巧、无依赖、同种子可复现的伪随机数发生器。
pub struct Rng {
    state: u64,
}

impl Rng {
    /// 用种子构造；种子为 0 时换一个非零常数，避免退化。
    pub fn new(seed: u64) -> Self {
        Self {
            state: seed ^ 0x9E37_79B9_7F4A_7C15,
        }
    }

    /// 下一个 64 位随机数。
    pub fn next_u64(&mut self) -> u64 {
        self.state = self.state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// `0..bound` 之间的随机下标；`bound` 为 0 时返回 0。
    pub fn below(&mut self, bound: usize) -> usize {
        if bound == 0 {
            return 0;
        }
        (self.next_u64() % bound as u64) as usize
    }

    /// 从词表里随机取一个词。
    pub fn word(&mut self) -> &'static str {
        VOCABULARY[self.below(VOCABULARY.len())]
    }
}

/// 首字母大写。
fn capitalize(text: &str) -> String {
    let mut chars = text.chars();
    match chars.next() {
        Some(first) => first.to_uppercase().collect::<String>() + chars.as_str(),
        None => String::new(),
    }
}

/// 生成一句随机拉丁文；`words` 为总词数。
fn sentence(rng: &mut Rng, words: u32) -> String {
    let mut parts: Vec<&str> = Vec::with_capacity(words as usize);
    for _ in 0..words {
        parts.push(rng.word());
    }
    let mut text = capitalize(&parts.join(" "));
    text.push('.');
    text
}

/// 首句：固定以 Lorem ipsum 开头，后续词随机补齐。
fn opening_sentence(rng: &mut Rng, words: u32) -> String {
    let mut parts: Vec<&str> = Vec::with_capacity(words as usize);
    parts.push("Lorem");
    parts.push("ipsum");
    for _ in 2..words.max(2) {
        parts.push(rng.word());
    }
    let mut text = parts.join(" ");
    text.push('.');
    text
}

/// 按参数生成整段占位文本；段落之间空一行。
pub fn generate(options: LoremOptions, seed: u64) -> Result<String, String> {
    options.validate()?;
    let mut rng = Rng::new(seed);
    let mut paragraphs: Vec<String> = Vec::with_capacity(options.paragraphs as usize);
    for p in 0..options.paragraphs {
        let mut sentences: Vec<String> = Vec::with_capacity(options.sentences as usize);
        for s in 0..options.sentences {
            let text = if p == 0 && s == 0 {
                if options.classic_opening {
                    CLASSIC_OPENING.to_string()
                } else {
                    opening_sentence(&mut rng, options.words)
                }
            } else {
                sentence(&mut rng, options.words)
            };
            sentences.push(text);
        }
        paragraphs.push(sentences.join(" "));
    }
    Ok(paragraphs.join("\n\n"))
}

/// 页面状态：参数、种子、输出与复制提示。
pub struct LoremPage {
    options: LoremOptions,
    seed: u64,
    output: String,
    error_text: String,
    copied: bool,
}

impl LoremPage {
    /// 新建页面，并立即生成一份默认文本。
    pub fn new() -> Self {
        let mut page = Self {
            options: LoremOptions::default(),
            seed: 0x5EED_1234_ABCD_0001,
            output: String::new(),
            error_text: String::new(),
            copied: false,
        };
        page.regenerate();
        page
    }

    /// 重新生成：先校验参数，失败时清空输出并保留中文错误。
    fn regenerate(&mut self) {
        self.copied = false;
        match generate(self.options, self.seed) {
            Ok(text) => {
                self.output = text;
                self.error_text.clear();
            }
            Err(message) => {
                self.output.clear();
                self.error_text = message;
            }
        }
    }

    /// 点击「换一批」时推进种子。
    fn shuffle(&mut self) {
        self.seed = self.seed.wrapping_add(1);
        self.regenerate();
    }

    /// 统计当前输出的段落、句子与单词数。
    fn summary(&self) -> String {
        if self.output.is_empty() {
            return String::new();
        }
        let paragraphs = self.output.split("\n\n").count();
        let words = self.output.split_whitespace().count();
        format!(
            "{paragraphs} 段 · {words} 词 · {} 字符",
            self.output.chars().count()
        )
    }

    fn ui_impl(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        let mut paragraphs = self.options.paragraphs;
        let mut sentences = self.options.sentences;
        let mut words = self.options.words;
        let mut classic = self.options.classic_opening;
        let mut changed = false;
        let mut shuffle = false;

        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            ui.row().w_fill().items_center().gap(16).children(|ui| {
                ui.text("段落").text_size(font_px(10.0)).text_color(t.muted);
                if ui
                    .number_input(&mut paragraphs, 1..=MAX_PARAGRAPHS)
                    .w(78.0)
                    .changed()
                {
                    changed = true;
                }
                ui.text("每段句子")
                    .text_size(font_px(10.0))
                    .text_color(t.muted);
                if ui
                    .number_input(&mut sentences, 1..=MAX_SENTENCES)
                    .w(78.0)
                    .changed()
                {
                    changed = true;
                }
                ui.text("每句单词")
                    .text_size(font_px(10.0))
                    .text_color(t.muted);
                if ui.number_input(&mut words, 3..=MAX_WORDS).w(78.0).changed() {
                    changed = true;
                }
                if ui.checkbox(&mut classic, "以经典句开头").changed() {
                    changed = true;
                }
            });

            ui.row().w_fill().items_center().gap(8).children(|ui| {
                if ui.button("生成").primary().small().clicked() {
                    changed = true;
                }
                if ui.button("换一批").small().clicked() {
                    shuffle = true;
                }
                copy_button(ui, t, &self.output, &mut self.copied);
                ui.spacer();
                stat(ui, t, &self.summary());
            });

            error(ui, t, &self.error_text);

            ui.column().w_fill().h_fill().gap(5).children(|ui| {
                ui.text("占位文本")
                    .text_size(font_px(10.0))
                    .text_color(t.muted);
                ui.text_input(&mut self.output)
                    .multiline(14)
                    .read_only()
                    .w_fill()
                    .h_fill()
                    .placeholder("参数变化后自动生成");
            });

            note(
                ui,
                t,
                "文本由本地随机数生成，固定以 Lorem ipsum 开头；用于排版草稿，不构成任何实际语义。",
            );
        });

        if changed || shuffle {
            self.options.paragraphs = paragraphs;
            self.options.sentences = sentences;
            self.options.words = words;
            self.options.classic_opening = classic;
            if shuffle {
                self.shuffle();
            } else {
                self.regenerate();
            }
            ui.request_repaint();
        }
    }
}

impl Page for LoremPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        self.ui_impl(ui, t);
    }
}

/// 页面工厂。
pub fn page() -> Box<dyn Page> {
    Box::new(LoremPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn starts_with_lorem_ipsum_by_default() {
        let text = generate(LoremOptions::default(), 7).expect("default options are valid");
        assert!(text.starts_with("Lorem ipsum "), "实际输出：{text}");
        assert_eq!(text.split("\n\n").count(), 3);
    }

    #[test]
    fn classical_opening_is_used_verbatim() {
        let options = LoremOptions {
            paragraphs: 1,
            sentences: 1,
            words: 3,
            classic_opening: true,
        };
        assert_eq!(generate(options, 11).unwrap(), CLASSIC_OPENING);
    }

    #[test]
    fn random_opening_keeps_two_word_prefix() {
        let options = LoremOptions {
            paragraphs: 1,
            sentences: 2,
            words: 5,
            classic_opening: false,
        };
        let text = generate(options, 99).unwrap();
        assert!(text.starts_with("Lorem ipsum "), "实际输出：{text}");
        // 两句句号，说明句子数生效。
        assert_eq!(text.matches('.').count(), 2);
    }

    #[test]
    fn same_seed_repeats_same_text() {
        let options = LoremOptions {
            paragraphs: 2,
            sentences: 3,
            words: 6,
            classic_opening: false,
        };
        assert_eq!(
            generate(options, 42).unwrap(),
            generate(options, 42).unwrap()
        );
        assert_ne!(
            generate(options, 42).unwrap(),
            generate(options, 43).unwrap()
        );
    }

    #[test]
    fn out_of_range_options_are_rejected() {
        let mut options = LoremOptions {
            paragraphs: 0,
            ..LoremOptions::default()
        };
        assert!(options.validate().is_err());
        options.paragraphs = 3;
        options.words = 1;
        assert!(options.validate().is_err());
        options.words = 12;
        options.sentences = 0;
        assert!(options.validate().is_err());
    }
}
