//! HTML 编辑器：源码编辑 + 标签工具条，把片段插到光标处，并给出字符统计。
//!
//! 原生端不内嵌浏览器内核，所以这里是源码模式而不是所见即所得；
//! 这是与浏览器版工具的明确差异，页面上直接写明。

use cpui::Ui;

use crate::plugins::Page;
use crate::plugins::web::common::empty_state;
use crate::theme::{Tokens, font_px};

/// 工具条里的一段插入模板。
///
/// `before` 与 `after` 包住选区：没有选区时把光标放在两者中间。
pub struct Snippet {
    pub label: &'static str,
    pub before: &'static str,
    pub after: &'static str,
    pub placeholder: &'static str,
}

/// 常用标签的插入模板。
pub static SNIPPETS: &[Snippet] = &[
    Snippet {
        label: "粗体",
        before: "<b>",
        after: "</b>",
        placeholder: "粗体文字",
    },
    Snippet {
        label: "斜体",
        before: "<i>",
        after: "</i>",
        placeholder: "斜体文字",
    },
    Snippet {
        label: "链接",
        before: "<a href=\"\">",
        after: "</a>",
        placeholder: "链接文字",
    },
    Snippet {
        label: "图片",
        before: "<img src=\"\" alt=\"\" />",
        after: "",
        placeholder: "",
    },
    Snippet {
        label: "列表",
        before: "<ul>\n  <li>",
        after: "</li>\n</ul>",
        placeholder: "列表项",
    },
    Snippet {
        label: "列表项",
        before: "<li>",
        after: "</li>",
        placeholder: "列表项",
    },
    Snippet {
        label: "段落",
        before: "<p>",
        after: "</p>",
        placeholder: "段落文字",
    },
    Snippet {
        label: "换行",
        before: "<br />",
        after: "",
        placeholder: "",
    },
    Snippet {
        label: "标题",
        before: "<h2>",
        after: "</h2>",
        placeholder: "小节标题",
    },
    Snippet {
        label: "代码",
        before: "<code>",
        after: "</code>",
        placeholder: "code",
    },
];

/// 把片段插进 `source` 的 `range` 处，返回新内容与插入后的光标位置。
///
/// 选区非空时用片段包住选区；否则插入带占位文字的模板，并把光标停在占位文字之前。
pub fn insert(source: &str, range: (usize, usize), snippet: &Snippet) -> (String, usize) {
    let (start, end) = (range.0.min(source.len()), range.1.min(source.len()));
    let (start, end) = (start.min(end), start.max(end));
    let selected = source.get(start..end).unwrap_or("");
    let mut out =
        String::with_capacity(source.len() + snippet.before.len() + snippet.after.len() + 32);
    out.push_str(&source[..start]);
    out.push_str(snippet.before);
    let inner_start = out.len();
    if selected.is_empty() {
        out.push_str(snippet.placeholder);
    } else {
        out.push_str(selected);
    }
    out.push_str(snippet.after);
    out.push_str(&source[end..]);
    (out, inner_start)
}

/// 字符统计：总字符、行数与标签个数。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Stats {
    pub chars: usize,
    pub lines: usize,
    pub tags: usize,
}

/// 统计源码：字符数按 Unicode 字符算，标签数按 `<` 开头的尖括号段计。
pub fn stats(source: &str) -> Stats {
    let chars = source.chars().count();
    let lines = if source.is_empty() {
        0
    } else {
        source.lines().count().max(1)
    };
    let tags = source.match_indices('<').count();
    Stats { chars, lines, tags }
}

/// 简易检查：标签是否成对（只统计常见容器标签，自闭合标签跳过）。
pub fn unclosed_tags(source: &str) -> Vec<String> {
    const SELF_CLOSING: [&str; 8] = ["br", "img", "hr", "input", "meta", "link", "area", "col"];
    let mut stack: Vec<String> = Vec::new();
    let mut rest = source;
    while let Some(open) = rest.find('<') {
        let after = &rest[open + 1..];
        let Some(close) = after.find('>') else {
            break;
        };
        let inner = &after[..close];
        let is_closing = inner.starts_with('/');
        let name: String = inner
            .trim_start_matches('/')
            .chars()
            .take_while(|ch| ch.is_ascii_alphanumeric())
            .collect::<String>()
            .to_ascii_lowercase();
        rest = &after[close + 1..];
        if name.is_empty() || SELF_CLOSING.contains(&name.as_str()) || inner.ends_with('/') {
            continue;
        }
        if is_closing {
            if let Some(position) = stack.iter().rposition(|tag| *tag == name) {
                stack.truncate(position);
            }
        } else {
            stack.push(name);
        }
    }
    stack
}

/// HTML 编辑器页面状态。
pub struct HtmlEditorPage {
    source: String,
    copied: bool,
}

impl HtmlEditorPage {
    pub fn new() -> Self {
        Self {
            source: String::new(),
            copied: false,
        }
    }
}

impl Default for HtmlEditorPage {
    fn default() -> Self {
        Self::new()
    }
}

impl Page for HtmlEditorPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        let mut pending: Option<(usize, usize, usize)> = None;
        ui.column().w_fill().h_fill().gap(8).children(|ui| {
            ui.row().w_fill().items_center().gap(6).children(|ui| {
                for (index, snippet) in SNIPPETS.iter().enumerate() {
                    if ui.button(snippet.label).ghost().small().clicked() {
                        pending = Some((index, 0, 0));
                    }
                }
                ui.spacer();
                if ui.button("清空").ghost().small().clicked() {
                    self.source.clear();
                    self.copied = false;
                }
                if ui.button("复制 HTML").small().clicked() {
                    ui.copy_text(self.source.clone());
                    self.copied = true;
                }
                if self.copied {
                    ui.text("已复制")
                        .text_size(font_px(9.0))
                        .text_color(t.link);
                }
            });

            let response = ui
                .text_input(&mut self.source)
                .multiline(18)
                .mono()
                .placeholder("在这里写 HTML 源码，或用上面的工具条插入标签")
                .response();
            let selection = ui.text_selection(&response);

            if let Some((index, _, _)) = pending
                && let Some(snippet) = SNIPPETS.get(index)
            {
                let range = selection.map(|s| s.range()).unwrap_or(0..0);
                let (next, caret) = insert(&self.source, (range.start, range.end), snippet);
                let caret = caret.min(next.len());
                ui.replace_text(&response, 0..self.source.len(), &next);
                ui.select_text(&response, caret..caret);
            }

            let stats = stats(&self.source);
            ui.row().w_fill().items_center().gap(12).children(|ui| {
                ui.text(format!(
                    "{} 字符 · {} 行 · {} 个 < 标记",
                    stats.chars, stats.lines, stats.tags
                ))
                .text_size(font_px(9.0))
                .text_color(t.muted);
                let unclosed = unclosed_tags(&self.source);
                if !unclosed.is_empty() {
                    ui.text(format!("可能未闭合：{}", unclosed.join(", ")));
                }
            });

            if !self.source.trim().is_empty() && unclosed_tags(&self.source).is_empty() {
                empty_state(ui, t, "标签看起来是成对的");
            }

            crate::plugins::kit::note(
                ui,
                t,
                "这里是源码编辑模式：原生端不内嵌浏览器内核，不提供所见即所得预览（这是与网页版工具的差异）。工具条会把片段插到光标处，选中文字时用标签包住选区。",
            );
        });
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(HtmlEditorPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn insert_wraps_selection() {
        let bold = &SNIPPETS[0];
        let (out, caret) = insert("abc", (1, 2), bold);
        assert_eq!(out, "a<b>b</b>c");
        assert_eq!(caret, 4);
    }

    #[test]
    fn insert_at_empty_selection_uses_placeholder() {
        let paragraph = SNIPPETS.iter().find(|s| s.label == "段落").unwrap();
        let (out, caret) = insert("", (0, 0), paragraph);
        assert_eq!(out, "<p>段落文字</p>");
        assert_eq!(caret, 3);
        let (clamped, _) = insert("ab", (99, 99), paragraph);
        assert_eq!(clamped, "ab<p>段落文字</p>");
    }

    #[test]
    fn stats_count_chars_lines_and_marks() {
        let summary = stats("<p>中文</p>\n<b>x</b>");
        assert_eq!(summary.chars, 18);
        assert_eq!(summary.lines, 2);
        assert_eq!(summary.tags, 4);
        let empty = stats("");
        assert_eq!((empty.chars, empty.lines, empty.tags), (0, 0, 0));
    }

    #[test]
    fn unclosed_tags_finds_missing_close() {
        assert!(unclosed_tags("<p><b>x</b></p>").is_empty());
        assert_eq!(
            unclosed_tags("<ul><li>x"),
            vec!["ul".to_string(), "li".to_string()]
        );
        assert!(unclosed_tags("<br /><img src=\"a\" />").is_empty());
        assert!(unclosed_tags("no tags").is_empty());
    }
}
