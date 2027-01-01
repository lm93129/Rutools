//! OpenDocument（ODT / ODS / ODP）预览：从压缩包读取 content.xml，提取文字、标题与表格。

use std::io::Read;
use std::path::Path;

use quick_xml::Reader;
use quick_xml::events::{BytesStart, Event};

use super::markdown::{MdBlock, MdSpan, MdStyle};
use super::state::PreviewBody;

const CONTENT_LIMIT: usize = 16 * 1024 * 1024;
const OUTPUT_LIMIT: usize = 512 * 1024;
const BLOCKS_MAX: usize = 4000;
const TABLES_MAX: usize = 16;
const ROWS_MAX: usize = 500;
const COLS_MAX: usize = 40;

pub(super) fn is_odf(name: &str) -> bool {
    matches!(
        super::extension_lower(name).as_str(),
        "odt" | "ods" | "odp" | "ott" | "ots" | "otp"
    )
}

fn is_spreadsheet(name: &str) -> bool {
    matches!(super::extension_lower(name).as_str(), "ods" | "ots")
}

fn local_name(name: &[u8]) -> &str {
    let full = std::str::from_utf8(name).unwrap_or("");
    full.rsplit(':').next().unwrap_or(full)
}

fn attr(start: &BytesStart<'_>, name: &str) -> Option<String> {
    for attribute in start.attributes().flatten() {
        let key = std::str::from_utf8(attribute.key.as_ref()).ok()?;
        if key.rsplit(':').next() == Some(name) {
            return attribute
                .unescape_value()
                .ok()
                .map(|value| value.into_owned());
        }
    }
    None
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

struct TableBuild {
    name: Option<String>,
    rows: Vec<Vec<String>>,
    row: Vec<String>,
}

struct OdfBuilder {
    blocks: Vec<MdBlock>,
    spans: Vec<MdSpan>,
    para_level: Option<u8>,
    table: Option<TableBuild>,
    table_depth: usize,
    tables_kept: usize,
    cell: Option<String>,
    cell_repeat: usize,
    row_over_limit: bool,
    drop_cell: bool,
    skip_depth: usize,
    budget: usize,
    truncated: bool,
    spreadsheet: bool,
}

impl OdfBuilder {
    fn new(input_truncated: bool, spreadsheet: bool) -> Self {
        Self {
            blocks: Vec::new(),
            spans: Vec::new(),
            para_level: None,
            table: None,
            table_depth: 0,
            tables_kept: 0,
            cell: None,
            cell_repeat: 1,
            row_over_limit: false,
            drop_cell: false,
            skip_depth: 0,
            budget: OUTPUT_LIMIT,
            truncated: input_truncated,
            spreadsheet,
        }
    }

    fn push_block(&mut self, block: MdBlock) {
        if self.blocks.len() >= BLOCKS_MAX {
            self.truncated = true;
        } else {
            self.blocks.push(block);
        }
    }

    fn append_text(&mut self, text: &str) {
        if text.is_empty() {
            return;
        }
        if self.drop_cell || self.row_over_limit || (self.table_depth > 0 && self.table.is_none()) {
            if !text.trim().is_empty() {
                self.truncated = true;
            }
            return;
        }
        if self.budget == 0 {
            self.truncated = true;
            return;
        }
        let (text, clipped) = if text.chars().count() > self.budget {
            let end = text
                .char_indices()
                .nth(self.budget)
                .map_or(text.len(), |(index, _)| index);
            (&text[..end], true)
        } else {
            (text, false)
        };
        self.budget -= text.chars().count();
        if clipped {
            self.truncated = true;
        }
        if let Some(cell) = &mut self.cell {
            cell.push_str(text);
        } else if let Some(last) = self.spans.last_mut()
            && last.style == MdStyle::default()
        {
            last.text.push_str(text);
        } else {
            self.spans.push(MdSpan {
                text: text.to_string(),
                style: MdStyle::default(),
            });
        }
    }

    fn flush_para(&mut self) {
        let spans = trim_spans(std::mem::take(&mut self.spans));
        if spans.is_empty() {
            return;
        }
        if let Some(level) = self.para_level.take() {
            self.push_block(MdBlock::Heading {
                level: level.clamp(1, 6),
                spans,
            });
        } else {
            self.push_block(MdBlock::Paragraph(spans));
        }
    }

    fn start_cell_para(&mut self) {
        if let Some(cell) = &mut self.cell
            && !cell.is_empty()
            && !cell.ends_with(char::is_whitespace)
        {
            cell.push(' ');
        }
    }

    fn open(&mut self, name: &str, start: &BytesStart<'_>) {
        if name == "annotation" || name == "tracked-changes" {
            self.skip_depth += 1;
            return;
        }
        if self.skip_depth > 0 {
            return;
        }
        match name {
            "p" => {
                if self.cell.is_some() {
                    self.start_cell_para();
                } else {
                    self.flush_para();
                    self.para_level = None;
                }
            }
            "h" => {
                if self.cell.is_some() {
                    self.start_cell_para();
                } else {
                    self.flush_para();
                    let level = attr(start, "outline-level")
                        .and_then(|value| value.parse::<u8>().ok())
                        .unwrap_or(1);
                    self.para_level = Some(level.clamp(1, 6));
                }
            }
            "table" => {
                self.table_depth += 1;
                if self.table_depth == 1 {
                    self.flush_para();
                    if self.tables_kept < TABLES_MAX {
                        self.table = Some(TableBuild {
                            name: attr(start, "name"),
                            rows: Vec::new(),
                            row: Vec::new(),
                        });
                    } else {
                        self.truncated = true;
                    }
                }
            }
            "table-row" if self.table_depth == 1 && self.table.is_some() => {
                if let Some(table) = &mut self.table {
                    if table.rows.len() >= ROWS_MAX {
                        self.row_over_limit = true;
                        self.truncated = true;
                    } else {
                        self.row_over_limit = false;
                        table.row.clear();
                    }
                }
            }
            "table-cell" | "covered-table-cell"
                if self.table_depth == 1 && self.table.is_some() =>
            {
                let col_over = self
                    .table
                    .as_ref()
                    .is_some_and(|table| table.row.len() >= COLS_MAX);
                if self.row_over_limit || col_over {
                    self.drop_cell = true;
                    self.cell = None;
                    self.cell_repeat = 1;
                } else {
                    self.drop_cell = false;
                    self.cell = Some(String::new());
                    self.cell_repeat = attr(start, "number-columns-repeated")
                        .and_then(|value| value.parse::<usize>().ok())
                        .unwrap_or(1)
                        .clamp(1, COLS_MAX);
                }
            }
            "s" => {
                let count = attr(start, "c")
                    .and_then(|value| value.parse::<usize>().ok())
                    .unwrap_or(1)
                    .clamp(1, 200);
                let spaces = " ".repeat(count);
                self.append_text(&spaces);
            }
            "tab" => self.append_text("\t"),
            "line-break" => self.append_text("\n"),
            _ => {}
        }
    }

    fn close(&mut self, name: &str) {
        if name == "annotation" || name == "tracked-changes" {
            self.skip_depth = self.skip_depth.saturating_sub(1);
            return;
        }
        if self.skip_depth > 0 {
            return;
        }
        match name {
            "p" | "h" => {
                if self.cell.is_none() {
                    self.flush_para();
                    self.para_level = None;
                }
            }
            "table-cell" | "covered-table-cell" if self.table_depth == 1 => {
                if self.drop_cell {
                    self.drop_cell = false;
                    self.cell = None;
                    self.cell_repeat = 1;
                    return;
                }
                if let Some(table) = &mut self.table {
                    let text = self.cell.take().unwrap_or_default().trim().to_string();
                    for _ in 0..self.cell_repeat.max(1) {
                        if table.row.len() < COLS_MAX {
                            table.row.push(text.clone());
                        } else {
                            if !text.is_empty() {
                                self.truncated = true;
                            }
                            break;
                        }
                    }
                } else {
                    self.cell = None;
                }
                self.cell_repeat = 1;
            }
            "table-row" if self.table_depth == 1 => {
                if self.row_over_limit {
                    self.row_over_limit = false;
                    self.drop_cell = false;
                    return;
                }
                if let Some(table) = &mut self.table
                    && !table.row.is_empty()
                {
                    let mut row = std::mem::take(&mut table.row);
                    while row.last().is_some_and(|cell| cell.is_empty()) {
                        row.pop();
                    }
                    if !row.is_empty() {
                        if table.rows.len() < ROWS_MAX {
                            table.rows.push(row);
                        } else {
                            self.truncated = true;
                        }
                    }
                }
            }
            "table" => {
                if self.table_depth == 0 {
                    return;
                }
                self.table_depth -= 1;
                if self.table_depth == 0 {
                    self.row_over_limit = false;
                    self.drop_cell = false;
                    if let Some(table) = self.table.take() {
                        self.finish_table(table);
                    }
                }
            }
            _ => {}
        }
    }

    fn finish_table(&mut self, table: TableBuild) {
        if table.rows.is_empty() {
            return;
        }
        self.tables_kept += 1;
        if self.spreadsheet
            && let Some(name) = table.name.as_deref().map(str::trim)
            && !name.is_empty()
        {
            self.push_block(MdBlock::Heading {
                level: 3,
                spans: vec![MdSpan {
                    text: name.to_string(),
                    style: MdStyle::default(),
                }],
            });
        }
        let cell_spans = |text: String| -> Vec<MdSpan> {
            if text.is_empty() {
                Vec::new()
            } else {
                vec![MdSpan {
                    text,
                    style: MdStyle::default(),
                }]
            }
        };
        let mut rows = table.rows.into_iter();
        let Some(first) = rows.next() else {
            return;
        };
        let headers: Vec<Vec<MdSpan>> = first.into_iter().map(cell_spans).collect();
        let rest: Vec<Vec<Vec<MdSpan>>> = rows
            .map(|row| row.into_iter().map(cell_spans).collect())
            .collect();
        self.push_block(MdBlock::Table {
            headers,
            rows: rest,
        });
    }
}

fn parse_content_xml(
    xml: &str,
    input_truncated: bool,
    spreadsheet: bool,
) -> Result<(Vec<MdBlock>, bool), String> {
    let mut builder = OdfBuilder::new(input_truncated, spreadsheet);
    let mut reader = Reader::from_str(xml);
    reader.config_mut().trim_text(false);
    loop {
        if builder.budget == 0 {
            builder.truncated = true;
            break;
        }
        match reader.read_event() {
            Ok(Event::Eof) => break,
            Ok(Event::Start(start)) => {
                let name = local_name(start.name().as_ref()).to_string();
                builder.open(&name, &start);
            }
            Ok(Event::Empty(start)) => {
                let name = local_name(start.name().as_ref()).to_string();
                builder.open(&name, &start);
                builder.close(&name);
            }
            Ok(Event::End(end)) => {
                let name = local_name(end.name().as_ref()).to_string();
                builder.close(&name);
            }
            Ok(Event::Text(text)) => {
                if builder.skip_depth == 0
                    && let Ok(value) = text.unescape()
                {
                    builder.append_text(&value);
                }
            }
            Ok(Event::CData(data)) => {
                if builder.skip_depth == 0 {
                    builder.append_text(&String::from_utf8_lossy(&data));
                }
            }
            Ok(_) => {}
            Err(error) => return Err(format!("文档内容解析失败：{error}")),
        }
    }
    builder.flush_para();
    builder.para_level = None;
    if builder.table_depth > 0
        && let Some(table) = builder.table.take()
    {
        builder.finish_table(table);
    }
    Ok((builder.blocks, builder.truncated))
}

fn zip_error(error: zip::result::ZipError) -> String {
    match error {
        zip::result::ZipError::UnsupportedArchive(message)
            if message == zip::result::ZipError::PASSWORD_REQUIRED =>
        {
            "文档已加密，暂不支持预览；请按 Enter 用办公软件打开。".to_string()
        }
        zip::result::ZipError::FileNotFound => "文档缺少 content.xml，无法预览。".to_string(),
        zip::result::ZipError::InvalidArchive(_) | zip::result::ZipError::Io(_) => {
            "无法解析该 OpenDocument 文档（文件可能损坏或不是有效的 ODF）。".to_string()
        }
        zip::result::ZipError::CompressionMethodNotSupported(_) => {
            "文档使用了暂不支持的压缩方式。".to_string()
        }
        other => format!("无法读取文档：{other}"),
    }
}

pub(super) fn load(path: &Path, _size_bytes: u64) -> PreviewBody {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) => return PreviewBody::Message(format!("无法打开文档：{error}")),
    };
    let mut archive = match zip::ZipArchive::new(file) {
        Ok(archive) => archive,
        Err(error) => return PreviewBody::Message(zip_error(error)),
    };
    let entry = match archive.by_name("content.xml") {
        Ok(entry) => entry,
        Err(error) => return PreviewBody::Message(zip_error(error)),
    };
    if entry.encrypted() {
        return PreviewBody::Message(
            "文档已加密，暂不支持预览；请按 Enter 用办公软件打开。".to_string(),
        );
    }
    if entry.size() > CONTENT_LIMIT as u64 {
        return PreviewBody::Message("文档内容过大，无法预览。".to_string());
    }
    let mut data = Vec::new();
    if let Err(error) = entry.take(CONTENT_LIMIT as u64 + 1).read_to_end(&mut data) {
        return PreviewBody::Message(format!("无法读取文档：{error}"));
    }
    if data.len() > CONTENT_LIMIT {
        return PreviewBody::Message("文档内容过大，无法预览。".to_string());
    }
    if data.is_empty() {
        return PreviewBody::Message("文档缺少可读的 content.xml，无法预览。".to_string());
    }
    let xml = String::from_utf8_lossy(&data);
    let filename = path
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default();
    match parse_content_xml(&xml, false, is_spreadsheet(&filename)) {
        Ok((blocks, truncated)) => PreviewBody::Document {
            blocks,
            truncated,
            notice: "仅提取 OpenDocument 的文字与表格，不含图片和版式。",
        },
        Err(message) => PreviewBody::Message(message),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::preview::state::load as load_state;
    use crate::ui::preview::test_util::stored_zip;

    #[test]
    fn extracts_text_headings_and_tables_from_odt_xml() {
        let xml = r#"<?xml version="1.0"?><office:document-content xmlns:office="urn:oasis" xmlns:text="urn:text" xmlns:table="urn:table">
<office:body><office:text><text:h text:outline-level="1">标题</text:h>
<text:p>第一段<text:s text:c="2"/>结尾</text:p>
<table:table><table:table-row><table:table-cell><text:p>单元格甲</text:p></table:table-cell><table:table-cell><text:p>单元格乙</text:p></table:table-cell></table:table-row>
<table:table-row><table:table-cell><text:p>1</text:p></table:table-cell><table:table-cell><text:p>2</text:p></table:table-cell></table:table-row></table:table>
</office:text></office:body></office:document-content>"#;
        let (blocks, truncated) = parse_content_xml(xml, false, false).unwrap();
        assert!(!truncated);
        let text = format!("{blocks:?}");
        assert!(text.contains("标题") && text.contains("第一段") && text.contains("结尾"));
        assert!(
            blocks
                .iter()
                .any(|block| matches!(block, MdBlock::Heading { level: 1, .. }))
        );
        assert!(blocks.iter().any(|block| matches!(block, MdBlock::Table { headers, rows } if headers.len() == 2 && rows.len() == 1)));
    }

    #[test]
    fn spreadsheet_tables_use_sheet_name_headings() {
        let xml = r#"<office:document-content xmlns:office="urn:oasis" xmlns:text="urn:text" xmlns:table="urn:table"><office:body><office:spreadsheet>
<table:table table:name="工作表1"><table:table-row><table:table-cell><text:p>名称</text:p></table:table-cell><table:table-cell><text:p>数量</text:p></table:table-cell><table:table-cell table:number-columns-repeated="2"/></table:table-row>
<table:table-row><table:table-cell><text:p>苹果</text:p></table:table-cell><table:table-cell><text:p>3</text:p></table:table-cell></table:table-row></table:table>
</office:spreadsheet></office:body></office:document-content>"#;
        let (blocks, _) = parse_content_xml(xml, false, true).unwrap();
        assert!(
            matches!(&blocks[0], MdBlock::Heading { level: 3, spans } if spans[0].text == "工作表1")
        );
        assert!(
            matches!(&blocks[1], MdBlock::Table { headers, rows } if headers.len() == 2 && rows.len() == 1)
        );
    }

    #[test]
    fn encrypted_or_invalid_odf_shows_message() {
        let dir = std::env::temp_dir().join(format!("rt-preview-odf-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("broken.odt");
        std::fs::write(&path, b"not a zip").unwrap();
        assert!(matches!(load_state(&path).body, PreviewBody::Message(_)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn odt_zip_preview_extracts_content_xml() {
        let dir = std::env::temp_dir().join(format!("rt-preview-odt-zip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("doc.odt");
        let xml = r#"<office:document-content xmlns:office="urn:oasis" xmlns:text="urn:text"><office:body><office:text><text:h text:outline-level="2">项目</text:h><text:p>内容段落</text:p></office:text></office:body></office:document-content>"#;
        stored_zip(
            &path,
            &[
                ("mimetype", b"application/vnd.oasis.opendocument.text"),
                ("content.xml", xml.as_bytes()),
            ],
        );
        match load_state(&path).body {
            PreviewBody::Document {
                blocks, truncated, ..
            } => {
                assert!(!truncated);
                let text = format!("{blocks:?}");
                assert!(text.contains("项目") && text.contains("内容段落"));
                assert!(
                    blocks
                        .iter()
                        .any(|block| matches!(block, MdBlock::Heading { level: 2, .. }))
                );
            }
            _ => panic!("应为文档预览"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn discarded_rows_do_not_exhaust_budget_for_later_sheets() {
        let mut xml = String::from(
            r#"<office:document-content xmlns:office="urn:oasis" xmlns:text="urn:text" xmlns:table="urn:table"><office:body><office:spreadsheet>"#,
        );
        xml.push_str(r#"<table:table table:name="表1">"#);
        for i in 0..500 {
            xml.push_str(&format!(
                r#"<table:table-row><table:table-cell><text:p>r{i}</text:p></table:table-cell></table:table-row>"#
            ));
        }
        let filler = "x".repeat(2000);
        for _ in 0..300 {
            xml.push_str(&format!(
                r#"<table:table-row><table:table-cell><text:p>{filler}</text:p></table:table-cell></table:table-row>"#
            ));
        }
        xml.push_str("</table:table>");
        xml.push_str(
            r#"<table:table table:name="表2"><table:table-row><table:table-cell><text:p>第二表内容</text:p></table:table-cell></table:table-row></table:table>"#,
        );
        xml.push_str("</office:spreadsheet></office:body></office:document-content>");
        let (blocks, truncated) = parse_content_xml(&xml, false, true).unwrap();
        assert!(truncated);
        let debug = format!("{blocks:?}");
        assert!(
            debug.contains("表2") && debug.contains("第二表内容"),
            "{debug}"
        );
    }
}
