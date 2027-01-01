//! RTF 预览：自研解析器提取纯文本与基础格式（粗体 / 斜体 / 删除线），跳过图片、字体表等目标。

use std::io::Read;
use std::path::Path;

use super::markdown::{MdBlock, MdSpan, MdStyle};
use super::state::PreviewBody;

const READ_LIMIT: u64 = 16 * 1024 * 1024;
const OUTPUT_LIMIT: usize = 512 * 1024;
const BLOCKS_MAX: usize = 4000;
const MAX_DEPTH: usize = 256;
const PENDING_FLUSH_THRESHOLD: usize = 4096;
const PENDING_HARD_LIMIT: usize = 64 * 1024;
const SKIP_WORDS: &[&str] = &[
    "fonttbl",
    "colortbl",
    "stylesheet",
    "info",
    "pict",
    "object",
    "shppict",
    "nonshppict",
    "header",
    "headerl",
    "headerr",
    "headerf",
    "footer",
    "footerl",
    "footerr",
    "footerf",
    "footnote",
    "annotation",
    "fldinst",
    "listtable",
    "listoverridetable",
    "rsidtbl",
    "generator",
    "themedata",
    "colorschememapping",
    "datastore",
    "latentstyles",
    "xmlnstbl",
    "filetbl",
    "revtbl",
    "bkmkstart",
    "bkmkend",
    "pntext",
    "listtext",
    "pnseclvl",
];

pub(super) fn is_rtf(name: &str) -> bool {
    super::extension_lower(name) == "rtf"
}

#[derive(Clone, Copy)]
struct State {
    skip: bool,
    uc: usize,
    bold: bool,
    italic: bool,
    strike: bool,
    codepage: u32,
}

impl Default for State {
    fn default() -> Self {
        Self {
            skip: false,
            uc: 1,
            bold: false,
            italic: false,
            strike: false,
            codepage: 1252,
        }
    }
}

impl State {
    fn style(self) -> MdStyle {
        MdStyle {
            bold: self.bold,
            italic: self.italic,
            strike: self.strike,
            ..MdStyle::default()
        }
    }
}

fn encoding_for_codepage(codepage: u32) -> &'static encoding_rs::Encoding {
    let label = match codepage {
        936 => "gbk",
        932 => "shift_jis",
        949 => "euc-kr",
        950 => "big5",
        1250 => "windows-1250",
        1251 => "windows-1251",
        1252 => "windows-1252",
        1253 => "windows-1253",
        1254 => "windows-1254",
        1255 => "windows-1255",
        1256 => "windows-1256",
        1257 => "windows-1257",
        1258 => "windows-1258",
        65001 => "utf-8",
        _ => return encoding_rs::WINDOWS_1252,
    };
    encoding_rs::Encoding::for_label(label.as_bytes()).unwrap_or(encoding_rs::WINDOWS_1252)
}

fn push_span(
    spans: &mut Vec<MdSpan>,
    style: MdStyle,
    text: &str,
    budget: &mut usize,
    truncated: &mut bool,
) {
    if text.is_empty() {
        return;
    }
    if *budget == 0 {
        *truncated = true;
        return;
    }
    let (text, clipped) = if text.chars().count() > *budget {
        let end = text
            .char_indices()
            .nth(*budget)
            .map_or(text.len(), |(index, _)| index);
        (&text[..end], true)
    } else {
        (text, false)
    };
    *budget -= text.chars().count();
    if clipped {
        *truncated = true;
    }
    if let Some(last) = spans.last_mut()
        && last.style == style
    {
        last.text.push_str(text);
    } else {
        spans.push(MdSpan {
            text: text.to_string(),
            style,
        });
    }
}

fn flush_pending(
    pending: &mut Vec<u8>,
    state: State,
    spans: &mut Vec<MdSpan>,
    budget: &mut usize,
    truncated: &mut bool,
) {
    if pending.is_empty() {
        return;
    }
    let bytes = std::mem::take(pending);
    let encoding = encoding_for_codepage(state.codepage);
    let (text, _, _) = encoding.decode(&bytes);
    push_span(spans, state.style(), &text, budget, truncated);
}

fn emit_char(
    ch: char,
    pending: &mut Vec<u8>,
    state: State,
    spans: &mut Vec<MdSpan>,
    budget: &mut usize,
    truncated: &mut bool,
) {
    flush_pending(pending, state, spans, budget, truncated);
    let mut buffer = [0u8; 4];
    let text = ch.encode_utf8(&mut buffer);
    push_span(spans, state.style(), text, budget, truncated);
}

fn trim_spans(mut spans: Vec<MdSpan>) -> Vec<MdSpan> {
    while let Some(first) = spans.first_mut() {
        let trimmed = first.text.trim_start();
        if trimmed.len() == first.text.len() {
            break;
        }
        if trimmed.is_empty() {
            spans.remove(0);
        } else {
            first.text = trimmed.to_string();
            break;
        }
    }
    while let Some(last) = spans.last_mut() {
        let trimmed = last.text.trim_end();
        if trimmed.len() == last.text.len() {
            break;
        }
        if trimmed.is_empty() {
            spans.pop();
        } else {
            last.text = trimmed.to_string();
            break;
        }
    }
    spans
}

fn push_pending_byte(
    byte: u8,
    pending: &mut Vec<u8>,
    state: State,
    spans: &mut Vec<MdSpan>,
    budget: &mut usize,
    truncated: &mut bool,
) {
    pending.push(byte);
    if pending.len() >= PENDING_HARD_LIMIT
        || (pending.len() >= PENDING_FLUSH_THRESHOLD && byte < 0x80)
    {
        flush_pending(pending, state, spans, budget, truncated);
    }
}

fn paragraph_spans(spans: &mut Vec<MdSpan>, blocks: &mut Vec<MdBlock>, truncated: &mut bool) {
    let spans = trim_spans(std::mem::take(spans));
    if !spans.is_empty() {
        if blocks.len() >= BLOCKS_MAX {
            *truncated = true;
        } else {
            blocks.push(MdBlock::Paragraph(spans));
        }
    }
}

fn parse_rtf(bytes: &[u8], mut truncated: bool) -> (Vec<MdBlock>, bool) {
    let mut blocks = Vec::new();
    let mut spans: Vec<MdSpan> = Vec::new();
    let mut stack = vec![State::default()];
    let mut overflow_depth = 0usize;
    let mut pending: Vec<u8> = Vec::new();
    let mut skip_fallback = 0usize;
    let mut high_surrogate: Option<u32> = None;
    let mut budget = OUTPUT_LIMIT;
    let n = bytes.len();
    let mut i = 0usize;

    while i < n {
        if budget == 0 || blocks.len() >= BLOCKS_MAX {
            truncated = true;
            break;
        }
        match bytes[i] {
            b'{' => {
                let state = *stack.last().unwrap();
                flush_pending(&mut pending, state, &mut spans, &mut budget, &mut truncated);
                if stack.len() < MAX_DEPTH {
                    stack.push(state);
                } else {
                    overflow_depth += 1;
                }
                i += 1;
            }
            b'}' => {
                let state = *stack.last().unwrap();
                flush_pending(&mut pending, state, &mut spans, &mut budget, &mut truncated);
                if overflow_depth > 0 {
                    overflow_depth -= 1;
                } else if stack.len() > 1 {
                    stack.pop();
                }
                i += 1;
            }
            b'\\' => {
                i += 1;
                if i >= n {
                    break;
                }
                let control = bytes[i];
                if control.is_ascii_alphabetic() {
                    let start = i;
                    while i < n && bytes[i].is_ascii_alphabetic() {
                        i += 1;
                    }
                    let word = String::from_utf8_lossy(&bytes[start..i]).to_ascii_lowercase();
                    let mut param = None;
                    let mut negative = false;
                    if i < n && bytes[i] == b'-' {
                        negative = true;
                        i += 1;
                    }
                    let digit_start = i;
                    while i < n && bytes[i].is_ascii_digit() {
                        i += 1;
                    }
                    if i > digit_start {
                        param = std::str::from_utf8(&bytes[digit_start..i])
                            .ok()
                            .and_then(|text| text.parse::<i32>().ok())
                            .map(|value| if negative { -value } else { value });
                    }
                    if i < n && bytes[i] == b' ' {
                        i += 1;
                    }
                    let state = *stack.last_mut().unwrap();
                    if state.skip {
                        if word == "bin" {
                            i = i.saturating_add(param.unwrap_or(0).max(0) as usize).min(n);
                        }
                        continue;
                    }
                    if SKIP_WORDS.contains(&word.as_str()) {
                        flush_pending(&mut pending, state, &mut spans, &mut budget, &mut truncated);
                        stack.last_mut().unwrap().skip = true;
                        continue;
                    }
                    match word.as_str() {
                        "ansicpg" => {
                            flush_pending(
                                &mut pending,
                                state,
                                &mut spans,
                                &mut budget,
                                &mut truncated,
                            );
                            stack.last_mut().unwrap().codepage =
                                param.unwrap_or(1252).max(0) as u32;
                        }
                        "mac" => {
                            flush_pending(
                                &mut pending,
                                state,
                                &mut spans,
                                &mut budget,
                                &mut truncated,
                            );
                            stack.last_mut().unwrap().codepage = 10000;
                        }
                        "pc" => {
                            flush_pending(
                                &mut pending,
                                state,
                                &mut spans,
                                &mut budget,
                                &mut truncated,
                            );
                            stack.last_mut().unwrap().codepage = 437;
                        }
                        "pca" => {
                            flush_pending(
                                &mut pending,
                                state,
                                &mut spans,
                                &mut budget,
                                &mut truncated,
                            );
                            stack.last_mut().unwrap().codepage = 850;
                        }
                        "uc" => {
                            stack.last_mut().unwrap().uc = param.unwrap_or(1).clamp(0, 10) as usize;
                        }
                        "u" => {
                            flush_pending(
                                &mut pending,
                                state,
                                &mut spans,
                                &mut budget,
                                &mut truncated,
                            );
                            if let Some(value) = param {
                                let code = if value < 0 {
                                    (value + 65536) as u32
                                } else {
                                    value as u32
                                };
                                let combined = match (high_surrogate.take(), code) {
                                    (_, 0xD800..=0xDBFF) => {
                                        high_surrogate = Some(code);
                                        None
                                    }
                                    (Some(high), 0xDC00..=0xDFFF) => {
                                        Some(0x10000 + ((high - 0xD800) << 10) + (code - 0xDC00))
                                    }
                                    _ => Some(code),
                                };
                                if let Some(code) = combined
                                    && let Some(ch) = char::from_u32(code)
                                {
                                    let mut buffer = [0u8; 4];
                                    let text = ch.encode_utf8(&mut buffer);
                                    push_span(
                                        &mut spans,
                                        state.style(),
                                        text,
                                        &mut budget,
                                        &mut truncated,
                                    );
                                }
                                skip_fallback = state.uc;
                            }
                        }
                        "par" | "sect" | "page" | "row" => {
                            flush_pending(
                                &mut pending,
                                state,
                                &mut spans,
                                &mut budget,
                                &mut truncated,
                            );
                            paragraph_spans(&mut spans, &mut blocks, &mut truncated);
                        }
                        "line" => emit_char(
                            '\n',
                            &mut pending,
                            state,
                            &mut spans,
                            &mut budget,
                            &mut truncated,
                        ),
                        "tab" => emit_char(
                            '\t',
                            &mut pending,
                            state,
                            &mut spans,
                            &mut budget,
                            &mut truncated,
                        ),
                        "cell" => emit_char(
                            '\t',
                            &mut pending,
                            state,
                            &mut spans,
                            &mut budget,
                            &mut truncated,
                        ),
                        "emdash" => emit_char(
                            '\u{2014}',
                            &mut pending,
                            state,
                            &mut spans,
                            &mut budget,
                            &mut truncated,
                        ),
                        "endash" => emit_char(
                            '\u{2013}',
                            &mut pending,
                            state,
                            &mut spans,
                            &mut budget,
                            &mut truncated,
                        ),
                        "bullet" => emit_char(
                            '\u{2022}',
                            &mut pending,
                            state,
                            &mut spans,
                            &mut budget,
                            &mut truncated,
                        ),
                        "lquote" => emit_char(
                            '\u{2018}',
                            &mut pending,
                            state,
                            &mut spans,
                            &mut budget,
                            &mut truncated,
                        ),
                        "rquote" => emit_char(
                            '\u{2019}',
                            &mut pending,
                            state,
                            &mut spans,
                            &mut budget,
                            &mut truncated,
                        ),
                        "ldblquote" => emit_char(
                            '\u{201C}',
                            &mut pending,
                            state,
                            &mut spans,
                            &mut budget,
                            &mut truncated,
                        ),
                        "rdblquote" => emit_char(
                            '\u{201D}',
                            &mut pending,
                            state,
                            &mut spans,
                            &mut budget,
                            &mut truncated,
                        ),
                        "b" => {
                            flush_pending(
                                &mut pending,
                                state,
                                &mut spans,
                                &mut budget,
                                &mut truncated,
                            );
                            stack.last_mut().unwrap().bold = param.unwrap_or(1) != 0;
                        }
                        "i" => {
                            flush_pending(
                                &mut pending,
                                state,
                                &mut spans,
                                &mut budget,
                                &mut truncated,
                            );
                            stack.last_mut().unwrap().italic = param.unwrap_or(1) != 0;
                        }
                        "strike" => {
                            flush_pending(
                                &mut pending,
                                state,
                                &mut spans,
                                &mut budget,
                                &mut truncated,
                            );
                            stack.last_mut().unwrap().strike = param.unwrap_or(1) != 0;
                        }
                        "plain" => {
                            flush_pending(
                                &mut pending,
                                state,
                                &mut spans,
                                &mut budget,
                                &mut truncated,
                            );
                            let current = stack.last_mut().unwrap();
                            current.bold = false;
                            current.italic = false;
                            current.strike = false;
                        }
                        "bin" => {
                            flush_pending(
                                &mut pending,
                                state,
                                &mut spans,
                                &mut budget,
                                &mut truncated,
                            );
                            i = i.saturating_add(param.unwrap_or(0).max(0) as usize).min(n);
                        }
                        _ => {}
                    }
                } else {
                    i += 1;
                    let state = *stack.last().unwrap();
                    if state.skip {
                        continue;
                    }
                    match control {
                        b'\'' => {
                            if i + 2 <= n {
                                let hex = std::str::from_utf8(&bytes[i..i + 2])
                                    .ok()
                                    .and_then(|hex| u8::from_str_radix(hex, 16).ok());
                                i += 2;
                                if let Some(byte) = hex {
                                    if skip_fallback > 0 {
                                        skip_fallback -= 1;
                                    } else {
                                        push_pending_byte(
                                            byte,
                                            &mut pending,
                                            state,
                                            &mut spans,
                                            &mut budget,
                                            &mut truncated,
                                        );
                                    }
                                }
                            } else {
                                break;
                            }
                        }
                        b'*' => stack.last_mut().unwrap().skip = true,
                        b'~' => emit_char(
                            '\u{00A0}',
                            &mut pending,
                            state,
                            &mut spans,
                            &mut budget,
                            &mut truncated,
                        ),
                        b'_' => emit_char(
                            '-',
                            &mut pending,
                            state,
                            &mut spans,
                            &mut budget,
                            &mut truncated,
                        ),
                        b'\\' | b'{' | b'}' => {
                            if skip_fallback > 0 {
                                skip_fallback -= 1;
                            } else {
                                push_pending_byte(
                                    control,
                                    &mut pending,
                                    state,
                                    &mut spans,
                                    &mut budget,
                                    &mut truncated,
                                );
                            }
                        }
                        _ => {}
                    }
                }
            }
            b'\r' | b'\n' => i += 1,
            _ => {
                let start = i;
                while i < n && !matches!(bytes[i], b'{' | b'}' | b'\\' | b'\r' | b'\n') {
                    i += 1;
                }
                let state = *stack.last().unwrap();
                for &byte in &bytes[start..i] {
                    if state.skip {
                        continue;
                    }
                    if skip_fallback > 0 {
                        skip_fallback -= 1;
                    } else {
                        push_pending_byte(
                            byte,
                            &mut pending,
                            state,
                            &mut spans,
                            &mut budget,
                            &mut truncated,
                        );
                        if budget == 0 {
                            truncated = true;
                            break;
                        }
                    }
                }
            }
        }
    }
    let state = *stack.last().unwrap();
    flush_pending(&mut pending, state, &mut spans, &mut budget, &mut truncated);
    paragraph_spans(&mut spans, &mut blocks, &mut truncated);
    (blocks, truncated)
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
    let truncated = bytes.len() as u64 > READ_LIMIT || size_bytes > READ_LIMIT;
    if bytes.len() as u64 > READ_LIMIT {
        bytes.truncate(READ_LIMIT as usize);
    }
    if !bytes.starts_with(b"{\\rtf") {
        return PreviewBody::Message("不是有效的 RTF 文档。".to_string());
    }
    let (blocks, out_truncated) = parse_rtf(&bytes, truncated);
    PreviewBody::Document {
        blocks,
        truncated: truncated || out_truncated,
        notice: "RTF 纯文本与基础格式，不含图片与版式。",
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::preview::state::load as load_state;

    #[test]
    fn parses_paragraphs_styles_and_skipped_destinations() {
        let rtf = br"{\rtf1\ansi\ansicpg1252\deff0{\fonttbl{\f0 Arial;}}\pard\b Bold\b0  normal\par Second{\pict ABC}\line line2";
        let (blocks, truncated) = parse_rtf(rtf, false);
        assert!(!truncated);
        let text = format!("{blocks:?}");
        assert!(text.contains("Bold"));
        assert!(text.contains("normal"));
        assert!(text.contains("Second"));
        assert!(text.contains("line2"));
        assert!(!text.contains("Arial"));
        assert!(!text.contains("ABC"));
        assert!(blocks.iter().any(|block| matches!(block, MdBlock::Paragraph(spans) if spans.iter().any(|span| span.style.bold && span.text.contains("Bold")))));
    }

    #[test]
    fn decodes_unicode_and_codepage_bytes() {
        let unicode = br"{\rtf1\ansi\u20320?\u22909?}";
        let (blocks, _) = parse_rtf(unicode, false);
        assert!(format!("{blocks:?}").contains("你好"));
        let gbk = b"{\\rtf1\\ansi\\ansicpg936 \\'c4\\'e3}";
        let (blocks, _) = parse_rtf(gbk, false);
        assert!(format!("{blocks:?}").contains("你"));
    }

    #[test]
    fn rtf_file_preview_loads_document() {
        let dir = std::env::temp_dir().join(format!("rt-preview-rtf-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("doc.rtf");
        let content = b"{\\rtf1\\ansi Hello \\b world\\b0\\par}";
        std::fs::write(&path, content).unwrap();
        match load_state(&path).body {
            PreviewBody::Document {
                blocks, truncated, ..
            } => {
                assert!(!truncated);
                assert!(format!("{blocks:?}").contains("Hello"));
            }
            _ => panic!("应为文档预览"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn deep_nesting_codepage_flush_and_large_plain_text_are_safe() {
        let mut deep = b"{\\rtf1\\ansi ".to_vec();
        deep.extend(std::iter::repeat_n(b'{', 500));
        deep.extend_from_slice(b"inner");
        deep.extend(std::iter::repeat_n(b'}', 500));
        deep.push(b'}');
        let (blocks, _) = parse_rtf(&deep, false);
        assert!(format!("{blocks:?}").contains("inner"));

        // 切换 \mac 前应先用 GBK（936）刷新前一段字节
        let cp = b"{\\rtf1\\ansi\\ansicpg936 \\'c4\\'e3\\mac \\'61}";
        let (blocks, _) = parse_rtf(cp, false);
        let rendered = format!("{blocks:?}");
        assert!(
            rendered.contains("你") && rendered.contains('a'),
            "{rendered}"
        );

        let mut big = b"{\\rtf1\\ansi ".to_vec();
        big.extend(std::iter::repeat_n(b'A', 1024 * 1024 + 1024));
        big.push(b'}');
        let (blocks, truncated) = parse_rtf(&big, false);
        assert!(truncated);
        let total_chars: usize = blocks
            .iter()
            .map(|block| match block {
                MdBlock::Paragraph(spans) => {
                    spans.iter().map(|span| span.text.chars().count()).sum()
                }
                _ => 0,
            })
            .sum();
        assert!(total_chars <= OUTPUT_LIMIT, "输出字符数超限：{total_chars}");
    }

    #[test]
    fn many_paragraphs_and_hex_escapes_are_bounded() {
        let mut many = b"{\\rtf1\\ansi ".to_vec();
        for _ in 0..BLOCKS_MAX + 1000 {
            many.extend_from_slice(br"a\par ");
        }
        many.push(b'}');
        let (blocks, truncated) = parse_rtf(&many, false);
        assert!(truncated);
        assert_eq!(blocks.len(), BLOCKS_MAX);

        let mut hex = b"{\\rtf1\\ansi ".to_vec();
        hex.extend(std::iter::repeat_n(b"\\'41", 600_000).flatten().copied());
        hex.push(b'}');
        let (blocks, truncated) = parse_rtf(&hex, false);
        assert!(truncated);
        let total_chars: usize = blocks
            .iter()
            .map(|block| match block {
                MdBlock::Paragraph(spans) => {
                    spans.iter().map(|span| span.text.chars().count()).sum()
                }
                _ => 0,
            })
            .sum();
        assert!(
            total_chars <= OUTPUT_LIMIT,
            "十六进制转义输出超限：{total_chars}"
        );
    }
}
