//! CSV / TSV / PSV 表格预览：检测分隔符，解析引号字段，显示表头并支持双轴滚动。

use std::io::Read;
use std::path::Path;

use cpui::Ui;

use super::state::PreviewBody;
use crate::theme::{Tokens, font_px};

const READ_LIMIT: u64 = 8 * 1024 * 1024;
const ROW_LIMIT: usize = 2000;
const COL_LIMIT: usize = 64;
const COL_MIN: f32 = 84.0;
const COL_MAX: f32 = 260.0;

pub(super) fn is_table(name: &str) -> bool {
    matches!(
        super::extension_lower(name).as_str(),
        "csv" | "tsv" | "tab" | "psv"
    )
}

/// 以扩展名为先，其次在首行（引号外）统计逗号、分号、制表符与竖线。
fn pick_delimiter(ext: &str, text: &str) -> char {
    match ext {
        "tsv" | "tab" => return '\t',
        "psv" => return '|',
        _ => {}
    }
    let first_line = text
        .lines()
        .find(|line| !line.trim().is_empty())
        .unwrap_or("");
    let mut best = (',', 0usize);
    for candidate in [',', ';', '\t', '|'] {
        let count = count_outside_quotes(first_line, candidate);
        if count > best.1 {
            best = (candidate, count);
        }
    }
    best.0
}

fn count_outside_quotes(line: &str, delimiter: char) -> usize {
    let mut count = 0;
    let mut in_quotes = false;
    let mut chars = line.chars().peekable();
    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if matches!(chars.peek(), Some('"')) {
                    chars.next();
                } else {
                    in_quotes = false;
                }
            }
        } else if ch == '"' {
            in_quotes = true;
        } else if ch == delimiter {
            count += 1;
        }
    }
    count
}

struct Parsed {
    rows: Vec<Vec<String>>,
    rows_truncated: bool,
    cols_truncated: bool,
}

fn parse_delimited(text: &str, delimiter: char) -> Parsed {
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut row: Vec<String> = Vec::new();
    let mut field = String::new();
    let mut in_quotes = false;
    let mut at_field_start = true;
    let mut rows_truncated = false;
    let mut cols_truncated = false;
    let mut chars = text.chars().peekable();

    fn finish_row(
        row: &mut Vec<String>,
        field: &mut String,
        rows: &mut Vec<Vec<String>>,
        rows_truncated: &mut bool,
        cols_truncated: &mut bool,
    ) -> bool {
        row.push(std::mem::take(field));
        if row.iter().any(|cell| !cell.is_empty()) {
            if rows.len() > ROW_LIMIT {
                *rows_truncated = true;
                row.clear();
                return false;
            }
            if row.len() > COL_LIMIT {
                row.truncate(COL_LIMIT);
                *cols_truncated = true;
            }
            rows.push(std::mem::take(row));
        } else {
            row.clear();
        }
        true
    }

    while let Some(ch) = chars.next() {
        if in_quotes {
            if ch == '"' {
                if matches!(chars.peek(), Some('"')) {
                    chars.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(ch);
            }
        } else if ch == '"' && at_field_start {
            in_quotes = true;
            at_field_start = false;
        } else if ch == delimiter {
            row.push(std::mem::take(&mut field));
            at_field_start = true;
        } else if ch == '\r' || ch == '\n' {
            if ch == '\r' && matches!(chars.peek(), Some('\n')) {
                chars.next();
            }
            if !finish_row(
                &mut row,
                &mut field,
                &mut rows,
                &mut rows_truncated,
                &mut cols_truncated,
            ) {
                break;
            }
            at_field_start = true;
        } else {
            field.push(ch);
            at_field_start = false;
        }
    }
    if !field.is_empty() || !row.is_empty() {
        let _ = finish_row(
            &mut row,
            &mut field,
            &mut rows,
            &mut rows_truncated,
            &mut cols_truncated,
        );
    }
    Parsed {
        rows,
        rows_truncated,
        cols_truncated,
    }
}

fn display_width(text: &str) -> f32 {
    text.chars()
        .map(|ch| if ch.is_ascii() { 1.0 } else { 2.0 })
        .sum()
}

fn column_widths(headers: &[String], rows: &[Vec<String>]) -> Vec<f32> {
    let column_count = headers
        .len()
        .max(rows.iter().map(Vec::len).max().unwrap_or(0))
        .clamp(1, COL_LIMIT);
    (0..column_count)
        .map(|column| {
            let mut widest = headers.get(column).map_or(0.0, |cell| display_width(cell));
            for row in rows {
                if let Some(cell) = row.get(column) {
                    widest = widest.max(display_width(cell));
                }
            }
            (widest * 6.8 + 16.0).clamp(COL_MIN, COL_MAX)
        })
        .collect()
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
    if bytes.contains(&0) {
        return PreviewBody::Message("看起来是二进制文件，无法按表格预览。".to_string());
    }
    let truncated_file = bytes.len() as u64 > READ_LIMIT;
    if truncated_file {
        bytes.truncate(READ_LIMIT as usize);
    }
    if bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
        bytes.drain(..3);
    }
    let text = String::from_utf8_lossy(&bytes).into_owned();
    if text.trim().is_empty() {
        return PreviewBody::Message("（空文件）".to_string());
    }
    let ext = super::extension_lower(
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
            .as_str(),
    );
    let delimiter = pick_delimiter(ext.as_str(), &text);
    let Parsed {
        mut rows,
        rows_truncated,
        cols_truncated,
    } = parse_delimited(&text, delimiter);
    if rows.is_empty() {
        return PreviewBody::Message("（没有可显示的表格内容）".to_string());
    }
    let headers = rows.remove(0);
    let column_count = headers
        .len()
        .max(rows.iter().map(Vec::len).max().unwrap_or(0));
    let widths = column_widths(&headers, &rows);
    let delimiter_name = match delimiter {
        ',' => "逗号",
        ';' => "分号",
        '\t' => "制表符",
        '|' => "竖线",
        _ => "分隔符",
    };
    let mut caption = format!(
        "{delimiter_name}分隔 · {column_count} 列 × {} 行",
        rows.len()
    );
    if rows_truncated {
        caption.push_str(&format!(" · 仅显示前 {ROW_LIMIT} 行"));
    }
    if cols_truncated {
        caption.push_str(&format!(" · 仅显示前 {COL_LIMIT} 列"));
    }
    if truncated_file || size_bytes > READ_LIMIT {
        caption.push_str(" · 文件较大，仅读取前 8 MB");
    }
    PreviewBody::Table {
        headers,
        rows,
        widths,
        caption,
    }
}

fn render_row(ui: &mut Ui<'_>, cells: &[String], widths: &[f32], header: bool, t: &Tokens) {
    ui.row().w_fill().items_center().children(|ui| {
        for (column, width) in widths.iter().enumerate() {
            if column > 0 {
                ui.vertical_separator();
            }
            let text = cells
                .get(column)
                .map(|cell| cell.replace(['\r', '\n'], " "))
                .unwrap_or_default();
            let mut area = ui.column().w(*width).px(7.0).py(4.0);
            if header {
                area = area.bg(t.hover);
            }
            area.children(|ui| {
                let mut label = ui
                    .text(text)
                    .truncate()
                    .text_size(font_px(9.0))
                    .text_color(t.text);
                if header {
                    label = label.font_semibold();
                }
                let _ = label;
            });
        }
    });
}

pub(super) fn render(
    ui: &mut Ui<'_>,
    headers: &[String],
    rows: &[Vec<String>],
    widths: &[f32],
    caption: &str,
    t: &Tokens,
) {
    ui.text(caption).text_size(font_px(9.0)).text_color(t.muted);
    let total_width: f32 = widths.iter().sum::<f32>() + widths.len().saturating_sub(1) as f32;
    ui.scroll().both_axes().w_fill().h_fill().children(|ui| {
        ui.column()
            .w(total_width.max(1.0))
            .border(1.0, t.line)
            .rounded(t.radius_sm)
            .children(|ui| {
                render_row(ui, headers, widths, true, t);
                for row in rows {
                    ui.separator();
                    render_row(ui, row, widths, false, t);
                }
            });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::preview::state::load as load_state;

    #[test]
    fn parses_quotes_delimiters_and_newlines() {
        let parsed = parse_delimited(
            "name,note\n\"a,b\",\"line1\nline2\"\n\"he said \"\"hi\"\"\",plain",
            ',',
        );
        assert_eq!(parsed.rows.len(), 3);
        assert_eq!(parsed.rows[1][0], "a,b");
        assert_eq!(parsed.rows[1][1], "line1\nline2");
        assert_eq!(parsed.rows[2][0], "he said \"hi\"");
        assert!(!parsed.rows_truncated);
    }

    #[test]
    fn csv_file_preview_has_headers_and_rows() {
        let dir = std::env::temp_dir().join(format!("rt-preview-csv-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("data.csv");
        std::fs::write(&path, "名称,数量\n苹果,3\n\"梨, 甜\",5\n").unwrap();
        match load_state(&path).body {
            PreviewBody::Table {
                headers,
                rows,
                widths,
                caption,
            } => {
                assert_eq!(headers, vec!["名称", "数量"]);
                assert_eq!(rows.len(), 2);
                assert_eq!(rows[1][0], "梨, 甜");
                assert_eq!(widths.len(), 2);
                assert!(caption.contains("2 列 × 2 行"));
            }
            _ => panic!("应为表格预览"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tsv_forces_tab_delimiter() {
        let dir = std::env::temp_dir().join(format!("rt-preview-tsv-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("data.tsv");
        std::fs::write(&path, "a\tb\n1\t2\n").unwrap();
        match load_state(&path).body {
            PreviewBody::Table { headers, rows, .. } => {
                assert_eq!(headers, vec!["a", "b"]);
                assert_eq!(rows[0], vec!["1", "2"]);
            }
            _ => panic!("应为表格预览"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn large_csv_truncates_rows_and_columns() {
        let dir = std::env::temp_dir().join(format!("rt-preview-csv-big-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("big.csv");
        let mut text = String::new();
        let mut columns = vec!["c"; COL_LIMIT + 2].join(",");
        columns.push('\n');
        text.push_str(&columns);
        for row in 0..ROW_LIMIT + 5 {
            text.push_str(&format!("r{row}\n"));
        }
        std::fs::write(&path, &text).unwrap();
        match load_state(&path).body {
            PreviewBody::Table { rows, caption, .. } => {
                assert_eq!(rows.len(), ROW_LIMIT);
                assert!(caption.contains("仅显示前 2000 行"));
                assert!(caption.contains("仅显示前 64 列"));
            }
            _ => panic!("应为表格预览"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
