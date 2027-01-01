//! Markdown 预览：pulldown-cmark 解析 + CPUI 容器/文本/rich_text 排版。
//!
//! 标题、段落、强调、链接、列表、引用、代码块、表格都会按对应结构展示。
//! 更新弹窗（`ui::update_dialog.rs`）也复用这里的 `parse` / `render_blocks`。

use std::path::Path;

use cpui::Ui;

use super::state::PreviewBody;
use crate::theme::{Tokens, font_px};

#[derive(Clone, Debug, PartialEq, Default)]
pub struct MdStyle {
    pub bold: bool,
    pub italic: bool,
    pub code: bool,
    pub strike: bool,
    pub link: Option<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MdSpan {
    pub text: String,
    pub style: MdStyle,
}

#[derive(Clone, Debug, PartialEq)]
pub enum MdBlock {
    Heading {
        level: u8,
        spans: Vec<MdSpan>,
    },
    Paragraph(Vec<MdSpan>),
    Quote(Vec<MdBlock>),
    List {
        ordered: bool,
        start: u64,
        items: Vec<Vec<MdBlock>>,
    },
    Code {
        language: String,
        text: String,
    },
    Rule,
    Table {
        headers: Vec<Vec<MdSpan>>,
        rows: Vec<Vec<Vec<MdSpan>>>,
    },
}

fn heading_level(level: pulldown_cmark::HeadingLevel) -> u8 {
    use pulldown_cmark::HeadingLevel::*;
    match level {
        H1 => 1,
        H2 => 2,
        H3 => 3,
        H4 => 4,
        H5 => 5,
        H6 => 6,
    }
}

pub(crate) fn parse(source: &str) -> Vec<MdBlock> {
    use pulldown_cmark::Options;
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TASKLISTS);
    options.insert(Options::ENABLE_FOOTNOTES);
    options.insert(Options::ENABLE_GFM);
    let events: Vec<pulldown_cmark::Event<'_>> =
        pulldown_cmark::Parser::new_ext(source, options).collect();
    let mut cursor = 0;
    parse_blocks(&events, &mut cursor)
}

fn is_block_start(tag: &pulldown_cmark::Tag<'_>) -> bool {
    use pulldown_cmark::Tag;
    matches!(
        tag,
        Tag::Paragraph
            | Tag::Heading { .. }
            | Tag::BlockQuote(_)
            | Tag::CodeBlock(_)
            | Tag::List(_)
            | Tag::Table(_)
            | Tag::HtmlBlock
            | Tag::FootnoteDefinition(_)
            | Tag::DefinitionList
            | Tag::DefinitionListTitle
            | Tag::DefinitionListDefinition
    )
}

fn is_inline_event(event: &pulldown_cmark::Event<'_>) -> bool {
    use pulldown_cmark::Event;
    matches!(
        event,
        Event::Text(_)
            | Event::Code(_)
            | Event::InlineMath(_)
            | Event::DisplayMath(_)
            | Event::Html(_)
            | Event::InlineHtml(_)
            | Event::FootnoteReference(_)
            | Event::SoftBreak
            | Event::HardBreak
            | Event::TaskListMarker(_)
    )
}

fn push_span(spans: &mut Vec<MdSpan>, style: &MdStyle, text: &str) {
    if text.is_empty() {
        return;
    }
    if let Some(last) = spans.last_mut()
        && last.style == *style
    {
        last.text.push_str(text);
        return;
    }
    spans.push(MdSpan {
        text: text.to_string(),
        style: style.clone(),
    });
}

/// 从 Event 流里读行内内容，读到与开头对应的 End 就返回（End 会被消费掉）。
fn parse_inlines(events: &[pulldown_cmark::Event<'_>], index: &mut usize) -> Vec<MdSpan> {
    use pulldown_cmark::{Event, Tag};
    let mut spans = Vec::new();
    let mut stack = vec![MdStyle::default()];
    while *index < events.len() {
        let current = stack.last().cloned().unwrap_or_default();
        match &events[*index] {
            Event::Start(tag) => {
                if is_block_start(tag) {
                    break;
                }
                let mut next = current.clone();
                match tag {
                    Tag::Strong => next.bold = true,
                    Tag::Emphasis => next.italic = true,
                    Tag::Strikethrough => next.strike = true,
                    Tag::Link { dest_url, .. } | Tag::Image { dest_url, .. } => {
                        next.link = Some(dest_url.to_string());
                    }
                    _ => {}
                }
                stack.push(next);
                *index += 1;
            }
            Event::End(_) => {
                if stack.len() > 1 {
                    stack.pop();
                    *index += 1;
                } else {
                    // 这个 End 属于外层的段落 / 列表项，由调用方消费。
                    break;
                }
            }
            Event::Text(text) => {
                push_span(&mut spans, &current, text);
                *index += 1;
            }
            Event::Code(code) => {
                let mut style = current.clone();
                style.code = true;
                push_span(&mut spans, &style, code);
                *index += 1;
            }
            Event::InlineMath(math) | Event::DisplayMath(math) => {
                let mut style = current.clone();
                style.code = true;
                push_span(&mut spans, &style, math);
                *index += 1;
            }
            Event::Html(html) | Event::InlineHtml(html) => {
                push_span(&mut spans, &current, html);
                *index += 1;
            }
            Event::FootnoteReference(label) => {
                push_span(&mut spans, &current, &format!("[^{label}]"));
                *index += 1;
            }
            Event::SoftBreak => {
                push_span(&mut spans, &current, " ");
                *index += 1;
            }
            Event::HardBreak => {
                push_span(&mut spans, &current, "\n");
                *index += 1;
            }
            Event::TaskListMarker(checked) => {
                push_span(&mut spans, &current, if *checked { "☑ " } else { "☐ " });
                *index += 1;
            }
            Event::Rule => break,
        }
    }
    spans
}

fn consume_end(events: &[pulldown_cmark::Event<'_>], index: &mut usize) {
    if matches!(events.get(*index), Some(pulldown_cmark::Event::End(_))) {
        *index += 1;
    }
}

fn parse_blocks(events: &[pulldown_cmark::Event<'_>], index: &mut usize) -> Vec<MdBlock> {
    use pulldown_cmark::{CodeBlockKind, Event, Tag, TagEnd};
    let mut blocks = Vec::new();
    while *index < events.len() {
        let event = &events[*index];
        if matches!(event, Event::End(_)) {
            *index += 1;
            break;
        }
        if is_inline_event(event) || matches!(event, Event::Start(tag) if !is_block_start(tag)) {
            let spans = parse_inlines(events, index);
            if !spans.is_empty() {
                blocks.push(MdBlock::Paragraph(spans));
            }
            continue;
        }
        match event {
            Event::Start(Tag::Paragraph) => {
                *index += 1;
                let spans = parse_inlines(events, index);
                consume_end(events, index);
                blocks.push(MdBlock::Paragraph(spans));
            }
            Event::Start(Tag::Heading { level, .. }) => {
                let level = heading_level(*level);
                *index += 1;
                let spans = parse_inlines(events, index);
                consume_end(events, index);
                blocks.push(MdBlock::Heading { level, spans });
            }
            Event::Start(Tag::BlockQuote(_)) => {
                *index += 1;
                let inner = parse_blocks(events, index);
                blocks.push(MdBlock::Quote(inner));
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                let language = match kind {
                    CodeBlockKind::Fenced(language) => language.trim().to_string(),
                    CodeBlockKind::Indented => String::new(),
                };
                *index += 1;
                let mut text = String::new();
                while *index < events.len() {
                    match &events[*index] {
                        Event::End(TagEnd::CodeBlock) => {
                            *index += 1;
                            break;
                        }
                        Event::Text(part) | Event::Code(part) | Event::Html(part) => {
                            text.push_str(part)
                        }
                        _ => {}
                    }
                    *index += 1;
                }
                let text = text.strip_suffix('\n').unwrap_or(&text).to_string();
                blocks.push(MdBlock::Code { language, text });
            }
            Event::Start(Tag::List(start)) => {
                let ordered = start.is_some();
                let start = start.unwrap_or(1);
                *index += 1;
                let mut items = Vec::new();
                while *index < events.len() {
                    match &events[*index] {
                        Event::Start(Tag::Item) => {
                            *index += 1;
                            items.push(parse_blocks(events, index));
                        }
                        Event::End(TagEnd::List(_)) => {
                            *index += 1;
                            break;
                        }
                        _ => *index += 1,
                    }
                }
                blocks.push(MdBlock::List {
                    ordered,
                    start,
                    items,
                });
            }
            Event::Start(Tag::Table(_)) => {
                let (headers, rows) = parse_table(events, index);
                blocks.push(MdBlock::Table { headers, rows });
            }
            Event::Start(Tag::HtmlBlock) => {
                *index += 1;
                let mut text = String::new();
                while *index < events.len() {
                    match &events[*index] {
                        Event::End(TagEnd::HtmlBlock) => {
                            *index += 1;
                            break;
                        }
                        Event::Text(part) | Event::Html(part) => text.push_str(part),
                        _ => {}
                    }
                    *index += 1;
                }
                if !text.trim().is_empty() {
                    blocks.push(MdBlock::Paragraph(vec![MdSpan {
                        text: text.trim().to_string(),
                        style: MdStyle::default(),
                    }]));
                }
            }
            Event::Start(Tag::FootnoteDefinition(label)) => {
                let label = label.to_string();
                *index += 1;
                let mut inner = parse_blocks(events, index);
                inner.insert(
                    0,
                    MdBlock::Paragraph(vec![MdSpan {
                        text: format!("[^{label}]: "),
                        style: MdStyle {
                            bold: true,
                            ..MdStyle::default()
                        },
                    }]),
                );
                blocks.extend(inner);
            }
            Event::Rule => {
                *index += 1;
                blocks.push(MdBlock::Rule);
            }
            _ => *index += 1,
        }
    }
    blocks
}

fn parse_table(
    events: &[pulldown_cmark::Event<'_>],
    index: &mut usize,
) -> (Vec<Vec<MdSpan>>, Vec<Vec<Vec<MdSpan>>>) {
    use pulldown_cmark::{Event, Tag, TagEnd};
    let mut headers: Vec<Vec<MdSpan>> = Vec::new();
    let mut rows: Vec<Vec<Vec<MdSpan>>> = Vec::new();
    let mut current: Vec<Vec<MdSpan>> = Vec::new();
    *index += 1;
    while *index < events.len() {
        match &events[*index] {
            Event::Start(Tag::TableHead) | Event::Start(Tag::TableRow) => {
                current.clear();
                *index += 1;
            }
            Event::Start(Tag::TableCell) => {
                *index += 1;
                current.push(parse_inlines(events, index));
            }
            Event::End(TagEnd::TableHead) => {
                *index += 1;
                headers = std::mem::take(&mut current);
            }
            Event::End(TagEnd::TableRow) => {
                *index += 1;
                rows.push(std::mem::take(&mut current));
            }
            Event::End(TagEnd::Table) => {
                *index += 1;
                break;
            }
            _ => *index += 1,
        }
    }
    (headers, rows)
}

fn open_link(url: &str) {
    if url.starts_with("http://") || url.starts_with("https://") || url.starts_with("mailto:") {
        let _ = crate::platform::open_path(std::ffi::OsStr::new(url));
    }
}

fn render_spans(ui: &mut Ui<'_>, spans: &[MdSpan], size: f32, t: &Tokens, heading: bool) {
    if spans.is_empty() {
        return;
    }
    let clicked = ui
        .rich_text::<String>(|text| {
            for span in spans {
                if span.text.is_empty() {
                    continue;
                }
                let mut run = match &span.style.link {
                    Some(url) => text.link(span.text.as_str(), url.clone()),
                    None if span.style.code => text.code(span.text.as_str()),
                    None => text.text(span.text.as_str()),
                };
                if heading || span.style.bold {
                    run = run.font_bold();
                }
                if span.style.italic {
                    run = run.italic();
                }
                if span.style.strike {
                    run = run.line_through();
                }
                if span.style.link.is_some() {
                    run = run.text_color(t.link);
                }
            }
        })
        .text_size(font_px(size))
        .text_color(t.text)
        .w_fill()
        .selectable()
        .clicked_key();
    if let Some(url) = clicked {
        open_link(&url);
    }
}

pub(crate) fn render_blocks(ui: &mut Ui<'_>, blocks: &[MdBlock], t: &Tokens) {
    for block in blocks {
        render_block(ui, block, t);
    }
}

fn render_block(ui: &mut Ui<'_>, block: &MdBlock, t: &Tokens) {
    match block {
        MdBlock::Heading { level, spans } => {
            let size = match level {
                1 => 18.0,
                2 => 16.0,
                3 => 14.0,
                _ => 12.0,
            };
            render_spans(ui, spans, size, t, true);
        }
        MdBlock::Paragraph(spans) => {
            render_spans(ui, spans, 10.0, t, false);
        }
        MdBlock::Quote(inner) => {
            ui.column()
                .w_fill()
                .p(8.0)
                .gap(6.0)
                .bg(t.hover)
                .rounded(t.radius_sm)
                .children(|ui| render_blocks(ui, inner, t));
        }
        MdBlock::List {
            ordered,
            start,
            items,
        } => {
            ui.column().w_fill().gap(5.0).children(|ui| {
                for (index, item) in items.iter().enumerate() {
                    ui.row().w_fill().items_start().gap(5.0).children(|ui| {
                        let marker = if *ordered {
                            format!("{}.", start + index as u64)
                        } else {
                            "•".to_string()
                        };
                        ui.text(marker)
                            .w(26.0)
                            .text_size(font_px(10.0))
                            .text_color(t.muted)
                            .truncate();
                        ui.column()
                            .w_fill()
                            .gap(5.0)
                            .children(|ui| render_blocks(ui, item, t));
                    });
                }
            });
        }
        MdBlock::Code { language, text } => {
            ui.column().w_fill().gap(4.0).children(|ui| {
                if !language.is_empty() {
                    ui.text(language.as_str())
                        .text_size(font_px(8.5))
                        .text_color(t.muted);
                }
                ui.column()
                    .w_fill()
                    .p(10.0)
                    .bg(t.hover)
                    .border(1.0, t.line)
                    .rounded(t.radius_sm)
                    .children(|ui| {
                        ui.text(text.as_str())
                            .mono()
                            .text_size(font_px(9.0))
                            .text_color(t.text)
                            .selectable();
                    });
            });
        }
        MdBlock::Rule => ui.separator(),
        MdBlock::Table { headers, rows } => {
            ui.column()
                .w_fill()
                .border(1.0, t.line)
                .rounded(t.radius_sm)
                .children(|ui| {
                    for (row_index, row) in std::iter::once(headers).chain(rows.iter()).enumerate()
                    {
                        if row_index > 0 {
                            ui.separator();
                        }
                        let header_row = row_index == 0;
                        ui.row().w_fill().items_start().children(|ui| {
                            for (index, cell) in row.iter().enumerate() {
                                if index > 0 {
                                    ui.vertical_separator();
                                }
                                ui.column().w_fill().p(6.0).children(|ui| {
                                    render_spans(ui, cell, 9.0, t, header_row);
                                });
                            }
                        });
                    }
                });
        }
    }
}

/// Markdown 扩展名（含 mdx / mkdn 等变体）。
pub(super) fn is_markdown(name: &str) -> bool {
    matches!(
        super::extension_lower(name).as_str(),
        "md" | "markdown" | "mdown" | "mkd" | "mkdn" | "mdx"
    )
}

pub(super) fn load(path: &Path) -> PreviewBody {
    match super::text::read_limited(path) {
        Ok((text, truncated)) => PreviewBody::Markdown {
            blocks: parse(&text),
            truncated,
        },
        Err(message) => PreviewBody::Message(message),
    }
}

pub(super) fn render(ui: &mut Ui<'_>, blocks: &[MdBlock], truncated: bool, t: &Tokens) {
    if truncated {
        ui.text("仅显示前 64 KiB（按截断部分渲染）")
            .text_size(font_px(9.0))
            .text_color(t.muted);
    }
    ui.scroll().w_fill().h_fill().children(|ui| {
        if blocks.is_empty() {
            ui.text("（没有可渲染的 Markdown 内容）")
                .text_size(font_px(10.0))
                .text_color(t.muted);
        } else {
            ui.column().w_fill().gap(8.0).children(|ui| {
                render_blocks(ui, blocks, t);
            });
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_headings_emphasis_and_links() {
        let blocks =
            parse("# 标题\n\n正文 **粗体** 和 *斜体* 以及 `code` 和 [链接](https://example.com)。");
        let mut iter = blocks.iter();
        match iter.next() {
            Some(MdBlock::Heading { level, spans }) => {
                assert_eq!(*level, 1);
                assert_eq!(spans[0].text, "标题");
            }
            _ => panic!("应解析出 H1 标题"),
        }
        match iter.next() {
            Some(MdBlock::Paragraph(spans)) => {
                let all = spans.iter().map(|s| s.text.as_str()).collect::<String>();
                assert!(all.contains("粗体") && all.contains("斜体") && all.contains("code"));
                assert!(spans.iter().any(|s| s.style.bold));
                assert!(spans.iter().any(|s| s.style.italic));
                assert!(spans.iter().any(|s| s.style.code));
                assert!(
                    spans
                        .iter()
                        .any(|s| s.style.link.as_deref() == Some("https://example.com"))
                );
            }
            _ => panic!("应解析出段落"),
        }
    }

    #[test]
    fn parses_lists_quotes_and_code_blocks() {
        let blocks =
            parse("> 引用\n\n- 第一项\n- 第二项\n\n1. 一\n2. 二\n\n~~~rust\nfn main() {}\n~~~");
        assert!(
            blocks
                .iter()
                .any(|block| matches!(block, MdBlock::Quote(_)))
        );
        assert!(blocks.iter().any(|block| matches!(block, MdBlock::Code { language, text } if language == "rust" && text == "fn main() {}")), "{blocks:?}");
        let lists: Vec<_> = blocks
            .iter()
            .filter(|block| matches!(block, MdBlock::List { .. }))
            .collect();
        assert_eq!(lists.len(), 2);
    }

    #[test]
    fn parses_tables() {
        let blocks = parse("| 名称 | 值 |\n| --- | --- |\n| a | 1 |\n| b | 2 |");
        match blocks.as_slice() {
            [MdBlock::Table { headers, rows }] => {
                assert_eq!(headers.len(), 2);
                assert_eq!(rows.len(), 2);
                assert_eq!(rows[1][1][0].text, "2");
            }
            _ => panic!("应解析出表格: {blocks:?}"),
        }
    }

    #[test]
    fn markdown_file_preview_uses_structured_blocks() {
        let dir = std::env::temp_dir().join(format!("rt-preview-md-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("doc.md");
        std::fs::write(
            &path,
            "# 标题\n\n正文 **粗体**\n\n- 项一\n- 项二\n\n```rust\nfn main() {}\n```\n",
        )
        .unwrap();
        let state = crate::ui::preview::state::load(&path);
        assert_eq!(state.title, "doc.md");
        match state.body {
            crate::ui::preview::state::PreviewBody::Markdown { blocks, truncated } => {
                assert!(!truncated);
                assert!(matches!(blocks[0], super::MdBlock::Heading { .. }));
                assert!(
                    blocks
                        .iter()
                        .any(|b| matches!(b, super::MdBlock::List { .. }))
                );
                assert!(
                    blocks
                        .iter()
                        .any(|b| matches!(b, super::MdBlock::Code { .. }))
                );
            }
            _ => panic!("应为 Markdown 预览"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
