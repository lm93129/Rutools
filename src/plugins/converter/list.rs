//! 列表转换：按行或分隔符拆分，再套用去空行、去重、排序、大小写、编号等处理。

use cpui::Ui;

use crate::plugins::Page;
use crate::plugins::kit::{chip, copy_button, error, note, stat, text_area};
use crate::theme::{Tokens, font_px};

/// 拆分方式。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SplitMode {
    /// 一行一项。
    Lines,
    /// 按自定义分隔符切。
    Delimiter,
}

/// 大小写处理。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaseMode {
    Keep,
    Lower,
    Upper,
    Title,
}

impl CaseMode {
    pub fn label(self) -> &'static str {
        match self {
            CaseMode::Keep => "保持原样",
            CaseMode::Lower => "全小写",
            CaseMode::Upper => "全大写",
            CaseMode::Title => "首字母大写",
        }
    }

    fn apply(self, text: &str) -> String {
        match self {
            CaseMode::Keep => text.to_string(),
            CaseMode::Lower => text.to_lowercase(),
            CaseMode::Upper => text.to_uppercase(),
            CaseMode::Title => {
                let mut chars = text.chars();
                match chars.next() {
                    Some(first) => {
                        let mut out: String = first.to_uppercase().collect();
                        out.extend(chars.flat_map(|ch| ch.to_lowercase()));
                        out
                    }
                    None => String::new(),
                }
            }
        }
    }
}

/// 一组列表处理选项。
#[derive(Debug, Clone)]
pub struct ListOptions {
    pub split: SplitMode,
    pub delimiter: String,
    pub prefix: String,
    pub suffix: String,
    pub trim: bool,
    pub drop_empty: bool,
    pub dedupe: bool,
    pub sort: bool,
    pub reverse: bool,
    pub case: CaseMode,
    pub numbered: bool,
}

impl Default for ListOptions {
    fn default() -> Self {
        Self {
            split: SplitMode::Lines,
            delimiter: ",".to_string(),
            prefix: String::new(),
            suffix: String::new(),
            trim: true,
            drop_empty: true,
            dedupe: false,
            sort: false,
            reverse: false,
            case: CaseMode::Keep,
            numbered: false,
        }
    }
}

/// 按选项把输入拆成条目并逐项加工。
pub fn convert(input: &str, options: &ListOptions) -> Result<Vec<String>, String> {
    if input.trim().is_empty() {
        return Ok(Vec::new());
    }
    let raw: Vec<&str> = match options.split {
        SplitMode::Lines => input.lines().collect(),
        SplitMode::Delimiter => {
            if options.delimiter.is_empty() {
                return Err("请填写分隔符；想按行拆分请切换到「按行」".to_string());
            }
            input.split(options.delimiter.as_str()).collect()
        }
    };

    let mut items: Vec<String> = raw
        .into_iter()
        .map(|item| if options.trim { item.trim() } else { item })
        .map(|item| options.case.apply(item))
        .filter(|item| !(options.drop_empty && item.is_empty()))
        .collect();

    if options.dedupe {
        let mut seen = Vec::new();
        items.retain(|item| {
            if seen.contains(item) {
                false
            } else {
                seen.push(item.clone());
                true
            }
        });
    }
    if options.sort {
        items.sort();
    }
    if options.reverse {
        items.reverse();
    }

    if options.numbered {
        let width = items.len().to_string().len();
        items = items
            .into_iter()
            .enumerate()
            .map(|(index, item)| format!("{:>width$}. {item}", index + 1, width = width))
            .collect();
    }

    Ok(items
        .into_iter()
        .map(|item| format!("{}{item}{}", options.prefix, options.suffix))
        .collect())
}

/// 列表转换页的状态。
pub struct ListPage {
    input: String,
    options: ListOptions,
    output: String,
    error: String,
    copied: bool,
}

impl ListPage {
    pub fn new() -> Self {
        Self {
            input: String::new(),
            options: ListOptions::default(),
            output: String::new(),
            error: String::new(),
            copied: false,
        }
    }

    /// 重新生成输出。
    pub fn run(&mut self) {
        self.copied = false;
        self.error.clear();
        match convert(&self.input, &self.options) {
            Ok(items) => self.output = items.join("\n"),
            Err(message) => {
                self.output.clear();
                self.error = message;
            }
        }
    }
}

impl Page for ListPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        let mut dirty = false;
        ui.column().w_fill().h_fill().gap(6).children(|ui| {
            ui.row().w_fill().items_center().gap(6).children(|ui| {
                if chip(ui, t, "按行", self.options.split == SplitMode::Lines) {
                    self.options.split = SplitMode::Lines;
                    dirty = true;
                }
                if chip(
                    ui,
                    t,
                    "按分隔符",
                    self.options.split == SplitMode::Delimiter,
                ) {
                    self.options.split = SplitMode::Delimiter;
                    dirty = true;
                }
                if self.options.split == SplitMode::Delimiter
                    && ui
                        .text_input(&mut self.options.delimiter)
                        .w(90)
                        .placeholder("分隔符")
                        .response()
                        .changed()
                {
                    dirty = true;
                }
                ui.spacer();
                if ui.button("示例").ghost().small().clicked() {
                    self.input = "banana\nApple\ncherry\nbanana\n".to_string();
                    dirty = true;
                }
                if ui.button("清空").ghost().small().clicked() {
                    self.input.clear();
                    self.output.clear();
                    self.error.clear();
                    dirty = true;
                }
            });

            ui.row().w_fill().items_center().gap(10).children(|ui| {
                if ui.checkbox(&mut self.options.trim, "去首尾空白").changed() {
                    dirty = true;
                }
                if ui
                    .checkbox(&mut self.options.drop_empty, "去空行")
                    .changed()
                {
                    dirty = true;
                }
                if ui.checkbox(&mut self.options.dedupe, "去重").changed() {
                    dirty = true;
                }
                if ui.checkbox(&mut self.options.sort, "排序").changed() {
                    dirty = true;
                }
                if ui.checkbox(&mut self.options.reverse, "反转").changed() {
                    dirty = true;
                }
                if ui.checkbox(&mut self.options.numbered, "编号").changed() {
                    dirty = true;
                }
            });

            ui.row().w_fill().items_center().gap(6).children(|ui| {
                ui.text("大小写")
                    .text_size(font_px(10.0))
                    .text_color(t.muted);
                for mode in [
                    CaseMode::Keep,
                    CaseMode::Lower,
                    CaseMode::Upper,
                    CaseMode::Title,
                ] {
                    if chip(ui, t, mode.label(), self.options.case == mode) {
                        self.options.case = mode;
                        dirty = true;
                    }
                }
                ui.text("前缀").text_size(font_px(10.0)).text_color(t.muted);
                if ui
                    .text_input(&mut self.options.prefix)
                    .w(90)
                    .placeholder("每项前面加")
                    .response()
                    .changed()
                {
                    dirty = true;
                }
                ui.text("后缀").text_size(font_px(10.0)).text_color(t.muted);
                if ui
                    .text_input(&mut self.options.suffix)
                    .w(90)
                    .placeholder("每项后面加")
                    .response()
                    .changed()
                {
                    dirty = true;
                }
            });

            ui.row().w_fill().gap(12).children(|ui| {
                if text_area(
                    ui,
                    t,
                    "原始列表",
                    &mut self.input,
                    7,
                    "每行一项，或用分隔符连接",
                ) {
                    dirty = true;
                }
                ui.column().w_fill().gap(5).children(|ui| {
                    ui.text("处理结果")
                        .text_size(font_px(10.0))
                        .text_color(t.muted);
                    ui.text_input(&mut self.output)
                        .multiline(7)
                        .read_only()
                        .w_fill()
                        .placeholder("结果会显示在这里");
                });
            });

            ui.row().w_fill().items_center().gap(10).children(|ui| {
                copy_button(ui, t, &self.output, &mut self.copied);
                ui.spacer();
                stat(
                    ui,
                    t,
                    &format!(
                        "{} 项 · {} 字符",
                        self.output.lines().count(),
                        self.output.chars().count()
                    ),
                );
            });
            error(ui, t, &self.error);
            note(
                ui,
                t,
                "处理顺序：拆分 → 去空白 → 大小写 → 去空 → 去重 → 排序 → 反转 → 编号 → 前后缀。",
            );
        });
        if dirty {
            self.run();
        }
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(ListPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_and_cleans_lines() {
        let items = convert("  a \n\nb\n a ", &ListOptions::default()).unwrap();
        assert_eq!(items, vec!["a", "b", "a"]);
    }

    #[test]
    fn dedupes_sorts_and_reverses() {
        let options = ListOptions {
            dedupe: true,
            sort: true,
            ..ListOptions::default()
        };
        let items = convert("b\na\nb", &options).unwrap();
        assert_eq!(items, vec!["a", "b"]);
        let reversed = ListOptions {
            reverse: true,
            ..options
        };
        assert_eq!(convert("b\na\nb", &reversed).unwrap(), vec!["b", "a"]);
    }

    #[test]
    fn supports_delimiter_affixes_and_numbering() {
        let options = ListOptions {
            split: SplitMode::Delimiter,
            delimiter: ";".to_string(),
            prefix: "- ".to_string(),
            suffix: ";".to_string(),
            ..ListOptions::default()
        };
        assert_eq!(
            convert("x;y;z", &options).unwrap(),
            vec!["- x;", "- y;", "- z;"]
        );
        let numbered = ListOptions {
            numbered: true,
            ..ListOptions::default()
        };
        assert_eq!(convert("a\nb", &numbered).unwrap(), vec!["1. a", "2. b"]);
    }

    #[test]
    fn applies_case_modes() {
        let options = ListOptions {
            case: CaseMode::Upper,
            ..ListOptions::default()
        };
        assert_eq!(convert("ab\nCd", &options).unwrap(), vec!["AB", "CD"]);
        assert_eq!(CaseMode::Title.apply("hello WORLD"), "Hello world");
    }

    #[test]
    fn rejects_empty_delimiter() {
        let options = ListOptions {
            split: SplitMode::Delimiter,
            delimiter: String::new(),
            ..ListOptions::default()
        };
        assert!(convert("a,b", &options).is_err());
        assert!(convert("", &ListOptions::default()).unwrap().is_empty());
    }
}
