//! HTML 清洗预览：去掉脚本、样式等不可见内容，保留标题、段落、链接、列表、表格与代码块。

use std::io::Read;
use std::path::Path;

use super::markdown::{MdBlock, MdSpan, MdStyle};
use super::state::PreviewBody;

const READ_LIMIT: u64 = 4 * 1024 * 1024;
const OUTPUT_LIMIT: usize = 512 * 1024;
const BLOCKS_MAX: usize = 4000;
const TABLE_ROWS_MAX: usize = 500;
const TABLE_COLS_MAX: usize = 40;
const SKIP_TAGS: &[&str] = &["script", "style", "noscript", "template", "svg", "iframe"];

pub(super) fn is_html(name: &str) -> bool {
    matches!(
        super::extension_lower(name).as_str(),
        "html" | "htm" | "xhtml"
    )
}

fn find_charset(head: &str) -> Option<String> {
    let index = head.find("charset=")?;
    let rest = head[index + 8..].trim_start_matches([' ', '\t', '\r', '\n', '"', '\'']);
    let label = rest
        .split(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '-' || ch == '_'))
        .next()
        .unwrap_or("");
    (!label.is_empty()).then(|| label.to_string())
}

/// 按 BOM、meta charset 或 UTF-8 解码网页字节。
fn decode_html(bytes: &[u8]) -> String {
    if let Some((encoding, bom_len)) = encoding_rs::Encoding::for_bom(bytes) {
        let (text, _, _) = encoding.decode(&bytes[bom_len..]);
        let text = text.into_owned();
        return text.strip_prefix('\u{feff}').unwrap_or(&text).to_string();
    }
    let head = String::from_utf8_lossy(&bytes[..bytes.len().min(4096)]).to_ascii_lowercase();
    if let Some(encoding) =
        find_charset(&head).and_then(|label| encoding_rs::Encoding::for_label(label.as_bytes()))
    {
        let (text, _, _) = encoding.decode(bytes);
        return text.into_owned();
    }
    let text = String::from_utf8_lossy(bytes);
    text.strip_prefix('\u{feff}').unwrap_or(&text).to_string()
}

enum Token {
    Start {
        name: String,
        attrs: Vec<(String, String)>,
        self_closing: bool,
    },
    End(String),
    Text(String),
}

fn decode_text(raw: &str) -> String {
    crate::plugins::web::html_entities::decode(raw)
}

fn parse_tag(raw: &str, is_end: bool) -> Option<Token> {
    let trimmed = raw.trim();
    let self_closing = trimmed.ends_with('/');
    let raw = trimmed.trim_end_matches('/').trim_end();
    if is_end {
        let name = raw
            .split(|ch: char| ch.is_whitespace())
            .next()
            .unwrap_or("")
            .to_ascii_lowercase();
        return (!name.is_empty()).then_some(Token::End(name));
    }
    let name_start = raw
        .find(|ch: char| !ch.is_whitespace())
        .unwrap_or(raw.len());
    let mut name_end = name_start;
    for (index, ch) in raw[name_start..].char_indices() {
        if ch.is_whitespace() || ch == '/' {
            name_end = name_start + index;
            break;
        }
        name_end = name_start + index + ch.len_utf8();
    }
    let name = raw[name_start..name_end].to_ascii_lowercase();
    if name.is_empty() {
        return None;
    }
    let mut attrs = Vec::new();
    let rest = &raw[name_end..];
    let mut pos = 0usize;
    let bytes = rest.as_bytes();
    while pos < bytes.len() {
        while pos < bytes.len() && (bytes[pos].is_ascii_whitespace() || bytes[pos] == b'/') {
            pos += 1;
        }
        if pos >= bytes.len() {
            break;
        }
        let key_start = pos;
        while pos < bytes.len()
            && !bytes[pos].is_ascii_whitespace()
            && bytes[pos] != b'='
            && bytes[pos] != b'/'
        {
            pos += 1;
        }
        let key = rest[key_start..pos].to_ascii_lowercase();
        while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
            pos += 1;
        }
        let mut value = String::new();
        if pos < bytes.len() && bytes[pos] == b'=' {
            pos += 1;
            while pos < bytes.len() && bytes[pos].is_ascii_whitespace() {
                pos += 1;
            }
            if pos < bytes.len() && (bytes[pos] == b'"' || bytes[pos] == b'\'') {
                let quote = bytes[pos];
                pos += 1;
                let value_start = pos;
                while pos < bytes.len() && bytes[pos] != quote {
                    pos += 1;
                }
                value = rest[value_start..pos].to_string();
                if pos < bytes.len() {
                    pos += 1;
                }
            } else {
                let value_start = pos;
                while pos < bytes.len() && !bytes[pos].is_ascii_whitespace() {
                    pos += 1;
                }
                value = rest[value_start..pos].to_string();
            }
        }
        if !key.is_empty() {
            attrs.push((key, decode_text(&value)));
        }
    }
    Some(Token::Start {
        name,
        attrs,
        self_closing,
    })
}

fn find_raw_text_end(tail: &str, tag: &str) -> usize {
    let bytes = tail.as_bytes();
    let tag_bytes = tag.as_bytes();
    let mut i = 0;
    while i + 2 + tag_bytes.len() <= bytes.len() {
        if bytes[i] == b'<'
            && bytes[i + 1] == b'/'
            && bytes[i + 2..i + 2 + tag_bytes.len()].eq_ignore_ascii_case(tag_bytes)
        {
            let mut j = i + 2 + tag_bytes.len();
            if j < bytes.len()
                && (bytes[j].is_ascii_whitespace() || bytes[j] == b'>' || bytes[j] == b'/')
            {
                while j < bytes.len() && bytes[j] != b'>' {
                    j += 1;
                }
                return if j < bytes.len() { j + 1 } else { bytes.len() };
            }
        }
        i += 1;
    }
    bytes.len()
}

fn tokenize(html: &str) -> Vec<Token> {
    let mut tokens = Vec::new();
    let mut pos = 0usize;
    while pos < html.len() {
        let Some(rel) = html[pos..].find('<') else {
            if pos < html.len() {
                tokens.push(Token::Text(html[pos..].to_string()));
            }
            break;
        };
        let start = pos + rel;
        if start > pos {
            tokens.push(Token::Text(html[pos..start].to_string()));
        }
        let tail = &html[start..];
        if tail.starts_with("<!--") {
            pos = tail
                .find("-->")
                .map_or(html.len(), |index| start + index + 3);
            continue;
        }
        if let Some(body) = tail.strip_prefix("<![CDATA[") {
            let content_start = start + 9;
            let (content_end, next_pos) = match body.find("]]>") {
                Some(rel_end) => (content_start + rel_end, content_start + rel_end + 3),
                None => (html.len(), html.len()),
            };
            tokens.push(Token::Text(html[content_start..content_end].to_string()));
            pos = next_pos;
            continue;
        }
        if tail.starts_with("<!") || tail.starts_with("<?") {
            pos = tail.find('>').map_or(html.len(), |index| start + index + 1);
            continue;
        }
        let mut quote: Option<u8> = None;
        let mut tag_end = None;
        for (index, byte) in html.as_bytes()[start + 1..].iter().enumerate() {
            match *byte {
                b'"' | b'\'' => {
                    if quote == Some(*byte) {
                        quote = None;
                    } else if quote.is_none() {
                        quote = Some(*byte);
                    }
                }
                b'>' if quote.is_none() => {
                    tag_end = Some(start + 1 + index);
                    break;
                }
                _ => {}
            }
        }
        let Some(end) = tag_end else {
            tokens.push(Token::Text(tail.to_string()));
            break;
        };
        let raw = &html[start + 1..end];
        let is_end = raw.starts_with('/');
        let raw = if is_end { &raw[1..] } else { raw };
        if let Some(token) = parse_tag(raw, is_end) {
            if let Token::Start {
                ref name,
                self_closing: false,
                ..
            } = token
                && (name == "script" || name == "style")
            {
                let content_start = end + 1;
                pos = content_start + find_raw_text_end(&html[content_start..], name);
                continue;
            }
            tokens.push(token);
        }
        pos = end + 1;
    }
    tokens
}

fn collapse_whitespace(raw: &str) -> String {
    let decoded = decode_text(raw);
    let mut out = String::with_capacity(decoded.len());
    let mut last_space = false;
    for ch in decoded.chars() {
        if ch.is_whitespace() {
            if !last_space {
                out.push(' ');
                last_space = true;
            }
        } else {
            out.push(ch);
            last_space = false;
        }
    }
    out
}

struct ListState {
    ordered: bool,
    next: u64,
}

#[derive(Default)]
struct TableBuild {
    rows: Vec<Vec<Vec<MdSpan>>>,
    current_row: Vec<Vec<MdSpan>>,
}

struct Builder {
    blocks: Vec<MdBlock>,
    spans: Vec<MdSpan>,
    styles: Vec<(String, MdStyle)>,
    heading: Option<u8>,
    in_pre: bool,
    pre_text: String,
    table: Option<TableBuild>,
    lists: Vec<ListState>,
    budget: usize,
    truncated: bool,
}

impl Builder {
    fn new(truncated: bool) -> Self {
        Self {
            blocks: Vec::new(),
            spans: Vec::new(),
            styles: Vec::new(),
            heading: None,
            in_pre: false,
            pre_text: String::new(),
            table: None,
            lists: Vec::new(),
            budget: OUTPUT_LIMIT,
            truncated,
        }
    }

    fn current_style(&self) -> MdStyle {
        self.styles
            .last()
            .map(|(_, style)| style.clone())
            .unwrap_or_default()
    }

    fn table_over_limit(&self) -> bool {
        self.table
            .as_ref()
            .is_some_and(|t| t.rows.len() >= TABLE_ROWS_MAX || t.current_row.len() >= TABLE_COLS_MAX)
    }

    fn consume_budget<'a>(&mut self, text: &'a str) -> Option<&'a str> {
        if self.budget == 0 {
            self.truncated = true;
            return None;
        }
        let count = text.chars().count();
        if count > self.budget {
            let end = text
                .char_indices()
                .nth(self.budget)
                .map_or(text.len(), |(index, _)| index);
            self.budget = 0;
            self.truncated = true;
            Some(&text[..end])
        } else {
            self.budget -= count;
            Some(text)
        }
    }

    fn push_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if self.table_over_limit() {
            self.truncated = true;
            return;
        }
        let Some(text) = self.consume_budget(text) else {
            return;
        };
        if self.in_pre {
            self.pre_text.push_str(text);
            return;
        }
        let style = self.current_style();
        if let Some(last) = self.spans.last_mut()
            && last.style == style
        {
            last.text.push_str(text);
        } else {
            self.spans.push(MdSpan {
                text: text.to_string(),
                style,
            });
        }
    }

    fn push_text_styled(&mut self, text: &str, style: MdStyle) {
        if text.is_empty() {
            return;
        }
        if self.table_over_limit() {
            self.truncated = true;
            return;
        }
        let Some(text) = self.consume_budget(text) else {
            return;
        };
        if let Some(last) = self.spans.last_mut()
            && last.style == style
        {
            last.text.push_str(text);
        } else {
            self.spans.push(MdSpan {
                text: text.to_string(),
                style,
            });
        }
    }

    fn break_line(&mut self) {
        self.push_text("\n");
    }

    fn push_block(&mut self, block: MdBlock) {
        if self.blocks.len() >= BLOCKS_MAX {
            self.truncated = true;
        } else {
            self.blocks.push(block);
        }
    }

    fn flush(&mut self) {
        if self.table.is_some() {
            return;
        }
        let spans = trim_spans(std::mem::take(&mut self.spans));
        if spans.is_empty() {
            return;
        }
        if let Some(level) = self.heading {
            self.push_block(MdBlock::Heading { level, spans });
        } else {
            self.push_block(MdBlock::Paragraph(spans));
        }
    }

    fn start_heading(&mut self, level: u8) {
        self.flush();
        self.heading = Some(level.clamp(1, 6));
    }

    fn end_heading(&mut self) {
        if self.heading.is_some() {
            self.flush();
            self.heading = None;
        }
    }

    fn push_style(&mut self, tag: &str, style: MdStyle) {
        self.styles.push((tag.to_string(), style));
    }

    fn pop_style(&mut self, tag: &str) {
        if let Some(index) = self.styles.iter().rposition(|(name, _)| name == tag) {
            self.styles.truncate(index);
        }
    }

    fn end_pre(&mut self) {
        self.in_pre = false;
        let text = std::mem::take(&mut self.pre_text);
        let text = text.trim_end_matches(['\r', '\n']).to_string();
        if !text.trim().is_empty() {
            self.push_block(MdBlock::Code {
                language: String::new(),
                text,
            });
        }
    }

    fn end_row(&mut self) {
        if let Some(table) = &mut self.table
            && !table.current_row.is_empty()
        {
            let mut row = std::mem::take(&mut table.current_row);
            if table.rows.len() >= TABLE_ROWS_MAX {
                self.truncated = true;
            } else {
                if row.len() > TABLE_COLS_MAX {
                    row.truncate(TABLE_COLS_MAX);
                    self.truncated = true;
                }
                table.rows.push(row);
            }
        }
    }

    fn start_cell(&mut self) {
        if self.table.is_some() {
            self.spans.clear();
        }
    }

    fn end_cell(&mut self) {
        if let Some(table) = &mut self.table {
            if table.rows.len() >= TABLE_ROWS_MAX || table.current_row.len() >= TABLE_COLS_MAX {
                self.spans.clear();
                self.truncated = true;
            } else {
                let cell = trim_spans(std::mem::take(&mut self.spans));
                table.current_row.push(cell);
            }
        }
    }

    fn end_table(&mut self) {
        let Some(mut table) = self.table.take() else {
            return;
        };
        if !table.current_row.is_empty() {
            let mut row = std::mem::take(&mut table.current_row);
            if table.rows.len() >= TABLE_ROWS_MAX {
                self.truncated = true;
            } else {
                if row.len() > TABLE_COLS_MAX {
                    row.truncate(TABLE_COLS_MAX);
                    self.truncated = true;
                }
                table.rows.push(row);
            }
        }
        if table.rows.len() > 1 || table.rows.first().is_some_and(|row| row.len() > 1) {
            let headers = table.rows.remove(0);
            self.push_block(MdBlock::Table {
                headers,
                rows: table.rows,
            });
        }
    }
}

fn trim_spans(mut spans: Vec<MdSpan>) -> Vec<MdSpan> {
    let mut start = 0usize;
    while start < spans.len() {
        let trimmed = spans[start].text.trim_start();
        if trimmed.len() == spans[start].text.len() {
            break;
        }
        if trimmed.is_empty() {
            start += 1;
        } else {
            spans[start].text = trimmed.to_string();
            break;
        }
    }
    let mut end = spans.len();
    while end > start {
        let trimmed = spans[end - 1].text.trim_end();
        if trimmed.len() == spans[end - 1].text.len() {
            break;
        }
        if trimmed.is_empty() {
            end -= 1;
        } else {
            spans[end - 1].text = trimmed.to_string();
            break;
        }
    }
    let mut out = spans[start..end].to_vec();
    out.retain(|span| !span.text.is_empty());
    out
}

fn heading_level(name: &str) -> Option<u8> {
    match name {
        "h1" => Some(1),
        "h2" => Some(2),
        "h3" => Some(3),
        "h4" => Some(4),
        "h5" => Some(5),
        "h6" => Some(6),
        _ => None,
    }
}

fn is_block_tag(name: &str) -> bool {
    matches!(
        name,
        "p" | "div"
            | "section"
            | "article"
            | "main"
            | "header"
            | "footer"
            | "aside"
            | "nav"
            | "address"
            | "figure"
            | "figcaption"
            | "blockquote"
            | "dl"
            | "dt"
            | "dd"
            | "form"
            | "fieldset"
            | "details"
            | "summary"
            | "center"
    )
}

fn attr_value<'a>(attrs: &'a [(String, String)], name: &str) -> Option<&'a str> {
    attrs
        .iter()
        .find(|(key, _)| key == name)
        .map(|(_, value)| value.as_str())
}

fn parse_html(html: &str, input_truncated: bool) -> (Vec<MdBlock>, bool) {
    let mut b = Builder::new(input_truncated);
    let mut skip: Option<(String, usize)> = None;
    for token in tokenize(html) {
        if b.budget == 0 || b.blocks.len() >= BLOCKS_MAX {
            b.truncated = true;
            break;
        }
        match token {
            Token::Text(raw) => {
                if skip.is_some() {
                    continue;
                }
                if b.in_pre {
                    let text = decode_text(&raw);
                    b.push_text(&text);
                } else {
                    let text = collapse_whitespace(&raw);
                    b.push_text(&text);
                }
            }
            Token::Start {
                name,
                attrs,
                self_closing,
            } => {
                if let Some((skip_name, depth)) = skip.as_mut() {
                    if *skip_name == name && !self_closing {
                        *depth += 1;
                    }
                    continue;
                }
                if SKIP_TAGS.contains(&name.as_str()) {
                    if !self_closing {
                        skip = Some((name, 1));
                    }
                    continue;
                }
                if b.in_pre {
                    if name == "br" {
                        b.push_text("\n");
                    }
                    continue;
                }
                if let Some(level) = heading_level(&name) {
                    b.start_heading(level);
                } else if name == "title" {
                    b.start_heading(1);
                } else if name == "br" {
                    b.break_line();
                } else if name == "hr" {
                    b.flush();
                    if b.table.is_none() {
                        b.push_block(MdBlock::Rule);
                    }
                } else if name == "pre" {
                    b.flush();
                    b.in_pre = true;
                    b.pre_text.clear();
                } else if name == "ul" {
                    b.flush();
                    b.lists.push(ListState {
                        ordered: false,
                        next: 1,
                    });
                } else if name == "ol" {
                    b.flush();
                    let start = attr_value(&attrs, "start")
                        .and_then(|value| value.parse::<u64>().ok())
                        .unwrap_or(1);
                    b.lists.push(ListState {
                        ordered: true,
                        next: start,
                    });
                } else if name == "li" {
                    b.flush();
                    let marker = match b.lists.last_mut() {
                        Some(list) if list.ordered => {
                            let marker = format!("{}. ", list.next);
                            list.next = list.next.saturating_add(1);
                            marker
                        }
                        _ => "• ".to_string(),
                    };
                    b.push_text_styled(&marker, MdStyle::default());
                } else if name == "table" {
                    b.flush();
                    if b.table.is_none() {
                        b.table = Some(TableBuild::default());
                    }
                } else if name == "tr" {
                    b.end_row();
                } else if name == "td" || name == "th" {
                    b.start_cell();
                } else if name == "img" {
                    if let Some(alt) = attr_value(&attrs, "alt")
                        && !alt.trim().is_empty()
                    {
                        b.push_text(&format!("[图片：{alt}]"));
                    }
                } else if matches!(
                    name.as_str(),
                    "b" | "strong" | "i" | "em" | "s" | "strike" | "del" | "code" | "a"
                ) {
                    if !self_closing {
                        let mut style = b.current_style();
                        match name.as_str() {
                            "b" | "strong" => style.bold = true,
                            "i" | "em" => style.italic = true,
                            "s" | "strike" | "del" => style.strike = true,
                            "code" => style.code = true,
                            "a" => {
                                if let Some(href) = attr_value(&attrs, "href")
                                    && !href.is_empty()
                                {
                                    style.link = Some(href.to_string());
                                }
                            }
                            _ => {}
                        }
                        b.push_style(&name, style);
                    }
                } else if is_block_tag(&name) {
                    b.flush();
                }
            }
            Token::End(name) => {
                if let Some((skip_name, depth)) = skip.as_mut() {
                    if *skip_name == name {
                        *depth = depth.saturating_sub(1);
                        if *depth == 0 {
                            skip = None;
                        }
                    }
                    continue;
                }
                if b.in_pre {
                    if name == "pre" {
                        b.end_pre();
                    }
                    continue;
                }
                if heading_level(&name).is_some() || name == "title" {
                    b.end_heading();
                } else if name == "li" {
                    b.flush();
                } else if name == "ul" || name == "ol" {
                    b.flush();
                    b.lists.pop();
                } else if name == "pre" {
                    b.end_pre();
                } else if name == "table" {
                    b.end_table();
                } else if name == "tr" {
                    b.end_row();
                } else if name == "td" || name == "th" {
                    b.end_cell();
                } else if matches!(
                    name.as_str(),
                    "b" | "strong" | "i" | "em" | "s" | "strike" | "del" | "code" | "a"
                ) {
                    b.pop_style(&name);
                } else if is_block_tag(&name) {
                    b.flush();
                }
            }
        }
    }
    if b.in_pre {
        b.end_pre();
    }
    if b.table.is_some() {
        b.end_table();
    }
    b.flush();
    (b.blocks, b.truncated)
}

fn spans_text(spans: &[MdSpan]) -> String {
    spans
        .iter()
        .map(|span| span.text.as_str())
        .collect::<String>()
}

fn flatten(blocks: &[MdBlock], out: &mut String) {
    for block in blocks {
        match block {
            MdBlock::Heading { spans, .. } | MdBlock::Paragraph(spans) => {
                out.push_str(&spans_text(spans));
                out.push_str("\n\n");
            }
            MdBlock::Quote(inner) => flatten(inner, out),
            MdBlock::List { items, .. } => {
                for item in items {
                    flatten(item, out);
                }
            }
            MdBlock::Code { text, .. } => {
                out.push_str(text);
                out.push_str("\n\n");
            }
            MdBlock::Table { headers, rows } => {
                for row in std::iter::once(headers).chain(rows.iter()) {
                    let line: Vec<String> = row.iter().map(|cell| spans_text(cell)).collect();
                    out.push_str(&line.join("\t"));
                    out.push('\n');
                }
                out.push('\n');
            }
            MdBlock::Rule => {}
        }
    }
}

/// 把 HTML 清洗为纯文本（供仅含 HTML 正文的邮件使用）。
pub(super) fn plain_text(html: &str) -> String {
    let (blocks, _) = parse_html(html, false);
    let mut out = String::new();
    flatten(&blocks, &mut out);
    out.trim().to_string()
}

pub(super) fn load(path: &Path, size_bytes: u64) -> PreviewBody {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) => return PreviewBody::Message(format!("读取失败：{error}")),
    };
    let mut bytes = Vec::new();
    if let Err(error) = file.take(READ_LIMIT + 1).read_to_end(&mut bytes) {
        return PreviewBody::Message(format!("读取失败：{error}"));
    }
    if bytes.is_empty() {
        return PreviewBody::Message("（空文件）".to_string());
    }
    let mut truncated = bytes.len() as u64 > READ_LIMIT || size_bytes > READ_LIMIT;
    if bytes.len() as u64 > READ_LIMIT {
        bytes.truncate(READ_LIMIT as usize);
    }
    let html = decode_html(&bytes);
    let (blocks, out_truncated) = parse_html(&html, truncated);
    truncated |= out_truncated;
    PreviewBody::Document {
        blocks,
        truncated,
        notice: "已清除脚本与样式，仅显示文本内容（不含图片与版式）。",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::preview::state::load as load_state;

    #[test]
    fn cleans_scripts_styles_and_keeps_structure() {
        let html = r#"<html><head><title>页面标题</title><style>body{color:red}</style></head>
<body><h2>小节</h2><p>第一段 <b>粗体</b> 和 <a href="https://example.com">链接</a> &amp; 实体。</p>
<script>alert(1)</script><ul><li>甲</li><li>乙</li></ul>
<table><tr><th>名</th><th>值</th></tr><tr><td>a</td><td>1</td></tr></table>
<pre>fn main() {\n    let x = 1;\n}</pre></body></html>"#;
        let (blocks, truncated) = parse_html(html, false);
        assert!(!truncated);
        let text = format!("{blocks:?}");
        assert!(!text.contains("alert") && !text.contains("color:red"));
        assert!(
            blocks
                .iter()
                .any(|block| matches!(block, MdBlock::Heading { level: 1, .. }))
        );
        assert!(
            blocks
                .iter()
                .any(|block| matches!(block, MdBlock::Heading { level: 2, .. }))
        );
        let paragraph = blocks
            .iter()
            .find_map(|block| match block {
                MdBlock::Paragraph(spans) => Some(spans),
                _ => None,
            })
            .unwrap();
        assert!(
            paragraph
                .iter()
                .any(|span| span.style.bold && span.text.contains("粗体"))
        );
        assert!(
            paragraph
                .iter()
                .any(|span| span.style.link.as_deref() == Some("https://example.com"))
        );
        assert!(paragraph.iter().any(|span| span.text.contains("& 实体")));
        assert!(blocks.iter().any(|block| matches!(block, MdBlock::Table { headers, rows } if headers.len() == 2 && rows.len() == 1)));
        assert!(blocks.iter().any(
            |block| matches!(block, MdBlock::Code { text, .. } if text.contains("let x = 1;"))
        ));
        assert!(text.contains("• 甲"));
    }

    #[test]
    fn html_file_loads_as_document_and_decodes_charset() {
        let dir = std::env::temp_dir().join(format!("rt-preview-html-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("page.html");
        let html = "<html><body><h1>你好</h1><p>正文内容</p></body></html>";
        std::fs::write(&path, html).unwrap();
        match load_state(&path).body {
            PreviewBody::Document {
                blocks, truncated, ..
            } => {
                assert!(!truncated);
                assert!(format!("{blocks:?}").contains("你好"));
            }
            _ => panic!("应为文档预览"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn plain_text_flattens_cleaned_html() {
        let text = plain_text("<h1>标题</h1><p>正文<script>x()</script></p><ul><li>项</li></ul>");
        assert!(text.contains("标题") && text.contains("正文") && text.contains("项"));
        assert!(!text.contains("x()"));
    }

    #[test]
    fn unclosed_cdata_with_multibyte_utf8_does_not_panic() {
        let text1 = plain_text("<![CDATA[中a");
        assert_eq!(text1, "中a");
        let text2 = plain_text("<html><![CDATA[中文");
        assert_eq!(text2, "中文");
        let text3 = plain_text("a<![CDATA[内容]]>b");
        assert_eq!(text3, "a内容b");
    }

    #[test]
    fn script_with_stray_quote_and_lt_preserves_following_body() {
        let html = r#"<script type="text/javascript">const s = 'unclosed; if (a < b) { console.log(1); }</script><p>后续正文</p>"#;
        let text = plain_text(html);
        assert!(text.contains("后续正文"), "实际输出：{text}");
        assert!(!text.contains("console.log"), "脚本不应泄漏：{text}");
    }

    #[test]
    fn many_rules_and_max_ol_start_are_bounded() {
        let hrs = "<hr>".repeat(BLOCKS_MAX + 1000);
        let (blocks, truncated) = parse_html(&hrs, false);
        assert!(truncated);
        assert_eq!(blocks.len(), BLOCKS_MAX);

        let ol = r#"<ol start="18446744073709551615"><li>a</li><li>b</li></ol>"#;
        let text = plain_text(ol);
        assert!(text.contains('a') && text.contains('b'));
    }

    #[test]
    fn oversized_table_and_nested_list_items_are_bounded() {
        let row = format!("<tr>{}</tr>", "<td></td>".repeat(60));
        let html = format!("<table>{}</table>", row.repeat(1000));
        let (blocks, truncated) = parse_html(&html, false);
        assert!(truncated);
        let table = blocks.iter().find_map(|block| match block {
            MdBlock::Table { headers, rows } => Some((headers, rows)),
            _ => None,
        });
        let (headers, rows) = table.expect("应生成受限表格");
        assert!(headers.len() <= TABLE_COLS_MAX);
        assert!(rows.len() < TABLE_ROWS_MAX);
        assert!(rows.iter().all(|r| r.len() <= TABLE_COLS_MAX));

        // <table><tr><td> 内大量空 <li>（纯靠 push_text_styled 追加 "• "）必须受 OUTPUT_LIMIT 预算约束。
        let items = "<li></li>".repeat(OUTPUT_LIMIT / 2 + 10);
        let html_list = format!("<table><tr><td><ul>{items}</ul></td><td>b</td></tr></table>");
        let (blocks, truncated) = parse_html(&html_list, false);
        assert!(truncated);
        let mut flat = String::new();
        flatten(&blocks, &mut flat);
        assert!(
            flat.chars().count() <= OUTPUT_LIMIT + 16,
            "输出长度超限：{}",
            flat.chars().count()
        );
    }
}
