//! PDF 签名检查：扫描 PDF 里的签名域，列出字段并核对 ByteRange 是否覆盖全文。
//!
//! 只看 PDF 的字节结构（/Type /Sig、/ByteRange、/SubFilter 等），不做证书链验证，
//! 也不做密码学校验，页面里会写明这一点。

use cpui::{FileDialog, Ui};

use crate::plugins::Page;
use crate::plugins::crypto::shared::{heading, label};
use crate::theme::{Tokens, font_px};

/// ByteRange 覆盖情况。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Coverage {
    /// 从文件头覆盖到文件尾，只剩签名占位那一段。
    Complete,
    /// 只覆盖了一部分。
    Partial { covered: u64, total: u64 },
    /// 不合法的 ByteRange。
    Invalid(String),
    /// 没有 ByteRange。
    Missing,
}

impl Coverage {
    pub fn label(&self) -> String {
        match self {
            Coverage::Complete => "覆盖全文（签名占位除外）".to_string(),
            Coverage::Partial { covered, total } => {
                format!("未覆盖全文：只覆盖 {covered} / {total} 字节")
            }
            Coverage::Invalid(why) => format!("ByteRange 不合法：{why}"),
            Coverage::Missing => "缺少 /ByteRange".to_string(),
        }
    }

    pub fn is_complete(&self) -> bool {
        matches!(self, Coverage::Complete)
    }
}

/// 一条签名域的信息。字段为空串表示 PDF 里没写。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SignatureInfo {
    pub sub_filter: String,
    pub name: String,
    pub date: String,
    pub reason: String,
    pub location: String,
    pub byte_range: Option<[u64; 4]>,
    pub coverage: Coverage,
}

/// 整份 PDF 的检查结果。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PdfReport {
    pub version: String,
    pub signatures: Vec<SignatureInfo>,
    pub notes: Vec<String>,
}

/// 从 PDF 开头读出版本号（%PDF-1.7 → 1.7）。
fn read_version(bytes: &[u8]) -> Option<String> {
    let head = &bytes[..bytes.len().min(1024)];
    let text = String::from_utf8_lossy(head);
    let start = text.find("%PDF-")?;
    let rest = &text[start + 5..];
    let version: String = rest
        .chars()
        .take_while(|c| c.is_ascii_digit() || *c == '.')
        .collect();
    if version.is_empty() {
        None
    } else {
        Some(version)
    }
}

/// 找出所有 `<< ... >>` 的字节区间（按 <<、>> 配对）。
fn dict_ranges(bytes: &[u8]) -> Vec<(usize, usize)> {
    let mut stack: Vec<usize> = Vec::new();
    let mut out = Vec::new();
    let mut i = 0;
    while i + 1 < bytes.len() {
        if bytes[i] == b'<' && bytes[i + 1] == b'<' {
            stack.push(i);
            i += 2;
            continue;
        }
        if bytes[i] == b'>' && bytes[i + 1] == b'>' {
            if let Some(start) = stack.pop() {
                out.push((start, i + 2));
            }
            i += 2;
            continue;
        }
        i += 1;
    }
    out
}

/// 这个字典是不是签名域：含 /Type → /Sig。
fn is_signature_dict(text: &str) -> bool {
    let bytes = text.as_bytes();
    let mut from = 0;
    while let Some(pos) = text[from..].find("/Type") {
        let mut i = from + pos + 5;
        while i < bytes.len() && bytes[i].is_ascii_whitespace() {
            i += 1;
        }
        if text[i..].starts_with("/Sig") {
            let after = i + 4;
            let delimiter = after >= bytes.len() || !bytes[after].is_ascii_alphanumeric();
            if delimiter {
                return true;
            }
        }
        from += pos + 5;
        if from >= text.len() {
            break;
        }
    }
    false
}

/// 找 `/Key` 之后的值起点（跳过 key 与空白）。
fn key_value_start(text: &str, key: &str) -> Option<usize> {
    let needle = format!("/{key}");
    let bytes = text.as_bytes();
    let mut from = 0;
    while from < text.len() {
        let pos = text[from..].find(&needle)? + from;
        let after = pos + needle.len();
        let boundary = after >= bytes.len() || !bytes[after].is_ascii_alphanumeric();
        if boundary {
            let mut i = after;
            while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                i += 1;
            }
            return Some(i);
        }
        from = after;
    }
    None
}

/// 把 PDF 的文本串字节解成字符串；UTF-16BE 的 BOM 也认。
fn decode_text(bytes: &[u8]) -> String {
    if bytes.len() >= 2 && bytes[0] == 0xFE && bytes[1] == 0xFF {
        let units: Vec<u16> = bytes[2..]
            .chunks(2)
            .filter(|chunk| chunk.len() == 2)
            .map(|chunk| u16::from_be_bytes([chunk[0], chunk[1]]))
            .collect();
        String::from_utf16_lossy(&units)
    } else {
        String::from_utf8_lossy(bytes).to_string()
    }
}

/// 解析从 '(' 开始的 PDF 字面字符串，返回文本与结束位置。
fn parse_literal(text: &str) -> Option<(String, usize)> {
    let bytes = text.as_bytes();
    if bytes.first() != Some(&b'(') {
        return None;
    }
    let mut depth = 1usize;
    let mut out: Vec<u8> = Vec::new();
    let mut i = 1;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => {
                i += 1;
                if i >= bytes.len() {
                    break;
                }
                match bytes[i] {
                    b'n' => out.push(b'\n'),
                    b'r' => out.push(b'\r'),
                    b't' => out.push(b'\t'),
                    other => out.push(other),
                }
                i += 1;
            }
            b'(' => {
                depth += 1;
                out.push(b'(');
                i += 1;
            }
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some((decode_text(&out), i + 1));
                }
                out.push(b')');
                i += 1;
            }
            byte => {
                out.push(byte);
                i += 1;
            }
        }
    }
    None
}

/// 解析从 '<' 开始的十六进制串（不是 '<<' 字典）。返回文本与结束位置。
fn parse_hex_string(text: &str) -> Option<(String, usize)> {
    if text.starts_with("<<") {
        return None;
    }
    let bytes = text.as_bytes();
    if bytes.first() != Some(&b'<') {
        return None;
    }
    let end = text.find('>')?;
    let hex: Vec<u8> = text.as_bytes()[1..end]
        .iter()
        .filter(|b| b.is_ascii_hexdigit())
        .copied()
        .collect();
    let mut out = Vec::with_capacity(hex.len() / 2);
    let mut i = 0;
    while i + 1 < hex.len() {
        let hi = (hex[i] as char).to_digit(16)? as u8;
        let lo = (hex[i + 1] as char).to_digit(16)? as u8;
        out.push((hi << 4) | lo);
        i += 2;
    }
    Some((decode_text(&out), end + 1))
}

/// 读一个简单字段（名字、字面串或十六进制串）的文本。
fn field_text(text: &str, key: &str) -> String {
    let Some(start) = key_value_start(text, key) else {
        return String::new();
    };
    let rest = &text[start..];
    if rest.starts_with('(') {
        return parse_literal(rest)
            .map(|(value, _)| value)
            .unwrap_or_default();
    }
    if rest.starts_with('<') {
        return parse_hex_string(rest)
            .map(|(value, _)| value)
            .unwrap_or_default();
    }
    if let Some(name) = rest.strip_prefix('/') {
        return name
            .chars()
            .take_while(|c| !c.is_whitespace() && *c != '>' && *c != '/')
            .collect();
    }
    rest.chars()
        .take_while(|c| !c.is_whitespace() && *c != '>' && *c != '/')
        .collect()
}

/// 解析 `/ByteRange [0 123 456 789]` 的四个数字。
pub fn parse_byte_range(text: &str) -> Option<[u64; 4]> {
    let start = text.find('[')?;
    let end = text[start..].find(']')? + start;
    let inner = &text[start + 1..end];
    let numbers: Vec<u64> = inner
        .split_whitespace()
        .filter_map(|part| part.parse::<u64>().ok())
        .collect();
    if numbers.len() == 4 {
        Some([numbers[0], numbers[1], numbers[2], numbers[3]])
    } else {
        None
    }
}

/// 检查 ByteRange 是否覆盖了签名块之外的全部内容。
pub fn check_coverage(total: usize, range: [u64; 4]) -> Coverage {
    let [o1, l1, o2, l2] = range;
    if o1 != 0 {
        return Coverage::Invalid(format!("第一段不是从 0 开始（起点 {o1}）"));
    }
    if l1 == 0 || l2 == 0 {
        return Coverage::Invalid("有区间的长度为 0".to_string());
    }
    if o2 < o1 + l1 {
        return Coverage::Invalid("两段区间有重叠".to_string());
    }
    if o2 + l2 > total as u64 {
        return Coverage::Invalid(format!("区间超出文件长度（{o2} + {l2} > {total}）"));
    }
    let covered = l1 + l2;
    if o2 + l2 == total as u64 {
        Coverage::Complete
    } else {
        Coverage::Partial {
            covered,
            total: total as u64,
        }
    }
}

/// 把 PDF 日期串（D:20240101120000+08'00'）转成可读形式。
pub fn pretty_date(raw: &str) -> String {
    let text = raw.trim();
    let digits: String = text
        .trim_start_matches("D:")
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    if digits.len() >= 14 {
        format!(
            "{}-{}-{} {}:{}:{}",
            &digits[0..4],
            &digits[4..6],
            &digits[6..8],
            &digits[8..10],
            &digits[10..12],
            &digits[12..14]
        )
    } else {
        text.to_string()
    }
}

/// 检查一份 PDF 的字节内容。
pub fn inspect(bytes: &[u8]) -> Result<PdfReport, String> {
    let Some(version) = read_version(bytes) else {
        return Err("不是 PDF 文件：开头缺少 %PDF- 标记".to_string());
    };
    let raw = String::from_utf8_lossy(bytes).to_string();
    if raw.contains("/Encrypt") {
        return Err("这个 PDF 已加密（含 /Encrypt），请先解除加密再检查签名".to_string());
    }
    let mut signatures = Vec::new();
    for (start, end) in dict_ranges(bytes) {
        let text = String::from_utf8_lossy(&bytes[start..end]);
        if !is_signature_dict(&text) {
            continue;
        }
        let byte_range = parse_byte_range(&text);
        let coverage = match byte_range {
            Some(range) => check_coverage(bytes.len(), range),
            None => Coverage::Missing,
        };
        signatures.push(SignatureInfo {
            sub_filter: field_text(&text, "SubFilter"),
            name: field_text(&text, "Name"),
            date: pretty_date(&field_text(&text, "M")),
            reason: field_text(&text, "Reason"),
            location: field_text(&text, "Location"),
            byte_range,
            coverage,
        });
    }
    let mut notes = Vec::new();
    if !raw.contains("%%EOF") {
        notes.push("文件尾部没有 %%EOF，可能被截断或已损坏".to_string());
    }
    if signatures.is_empty() {
        notes.push("没有发现 /Type /Sig 签名域".to_string());
    }
    Ok(PdfReport {
        version,
        signatures,
        notes,
    })
}

/// 从路径读文件并检查。
pub fn inspect_path(path: &str) -> Result<PdfReport, String> {
    let path = path.trim();
    if path.is_empty() {
        return Err("请先选择或填写 PDF 文件路径".to_string());
    }
    let meta = std::fs::metadata(path).map_err(|error| format!("读不到文件：{error}"))?;
    if meta.len() > 256 * 1024 * 1024 {
        return Err("文件超过 256 MB，暂不支持".to_string());
    }
    let bytes = std::fs::read(path).map_err(|error| format!("读取文件失败：{error}"))?;
    inspect(&bytes)
}

pub struct PdfSignaturePage {
    path: String,
    report: Option<PdfReport>,
    error: String,
}

impl PdfSignaturePage {
    pub fn new() -> Self {
        Self {
            path: String::new(),
            report: None,
            error: String::new(),
        }
    }

    pub fn run(&mut self) {
        match inspect_path(&self.path) {
            Ok(report) => {
                self.report = Some(report);
                self.error.clear();
            }
            Err(message) => {
                self.report = None;
                self.error = message;
            }
        }
    }
}

impl Page for PdfSignaturePage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        let mut run = false;
        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            ui.row().w_fill().items_end().gap(10).children(|ui| {
                ui.column().w_fill().gap(4).children(|ui| {
                    label(ui, t, "PDF 路径");
                    if ui
                        .text_input(&mut self.path)
                        .w_fill()
                        .placeholder("C:\\Users\\你\\Documents\\signed.pdf")
                        .response()
                        .changed()
                    {
                        self.error.clear();
                    }
                });
                if ui.button("选择 PDF…").small().clicked() {
                    ui.show_file_dialog(
                        "pdf-signature-checker",
                        FileDialog::open_file()
                            .title("选择要检查的 PDF")
                            .filter("PDF 文档", &["pdf"]),
                    );
                }
                if ui.button("检查").primary().small().clicked() {
                    run = true;
                }
            });

            if let Some(paths) = ui.file_dialog_result("pdf-signature-checker")
                && let Some(path) = paths.first() {
                    self.path = path.to_string_lossy().to_string();
                    run = true;
                }

            if !self.error.is_empty() {
                ui.text(&self.error)
                    .text_size(font_px(10.0))
                    .text_color(t.danger);
            }

            if let Some(report) = &self.report {
                ui.row().w_fill().items_center().gap(10).children(|ui| {
                    heading(ui, t, "检查结果");
                    ui.spacer();
                    ui.text(format!("PDF {}", report.version))
                        .text_size(font_px(10.0))
                        .text_color(t.muted);
                    ui.text(format!("签名 {} 个", report.signatures.len()))
                        .text_size(font_px(10.0))
                        .text_color(if report.signatures.is_empty() {
                            t.danger
                        } else {
                            t.ok
                        });
                });
                for note in &report.notes {
                    ui.text(format!("· {note}"))
                        .text_size(font_px(10.0))
                        .text_color(t.muted);
                }
                ui.scroll().w_fill().h_fill().children(|ui| {
                    ui.column().w_fill().gap(8).children(|ui| {
                        for (i, signature) in report.signatures.iter().enumerate() {
                            t.card(ui.column().w_fill().gap(4).p(10), t.radius_md)
                                .children(|ui| {
                                    ui.text(format!("签名 #{}", i + 1))
                                        .text_size(font_px(11.0))
                                        .font_weight(t.title_weight())
                                        .text_color(t.text);
                                    ui.text(format!(
                                        "SubFilter：{}",
                                        if signature.sub_filter.is_empty() {
                                            "（未写）"
                                        } else {
                                            &signature.sub_filter
                                        }
                                    ))
                                    .text_size(font_px(10.0))
                                    .text_color(t.text);
                                    if !signature.name.is_empty() {
                                        ui.text(format!("签名人：{}", signature.name))
                                            .text_size(font_px(10.0))
                                            .text_color(t.text);
                                    }
                                    if !signature.date.is_empty() {
                                        ui.text(format!("时间：{}", signature.date))
                                            .text_size(font_px(10.0))
                                            .text_color(t.text);
                                    }
                                    if !signature.reason.is_empty() {
                                        ui.text(format!("原因：{}", signature.reason))
                                            .text_size(font_px(10.0))
                                            .text_color(t.text);
                                    }
                                    if !signature.location.is_empty() {
                                        ui.text(format!("地点：{}", signature.location))
                                            .text_size(font_px(10.0))
                                            .text_color(t.text);
                                    }
                                    if let Some(range) = signature.byte_range {
                                        ui.text(format!(
                                            "ByteRange：[{} {} {} {}]",
                                            range[0], range[1], range[2], range[3]
                                        ))
                                        .text_size(font_px(10.0))
                                        .mono()
                                        .text_color(t.text);
                                    }
                                    ui.text(signature.coverage.label())
                                        .text_size(font_px(10.0))
                                        .text_color(if signature.coverage.is_complete() {
                                            t.ok
                                        } else {
                                            t.danger
                                        });
                                });
                        }
                    });
                });
            }

            ui.spacer();
            ui.text("只检查 PDF 的字节结构：签名域、SubFilter、ByteRange 覆盖。不做证书链验证，也不做密码学校验。")
                .text_size(font_px(9.0))
                .text_color(t.muted);
            ui.text("若文件已加密或签名被压缩，检查结果可能不可靠；出现「未覆盖全文」请警惕。")
                .text_size(font_px(9.0))
                .text_color(t.muted);
        });
        if run {
            self.run();
            ui.request_repaint();
        }
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(PdfSignaturePage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 造一份最小 PDF：有 /Type /Sig 字典，ByteRange 覆盖到文件尾。
    fn sample_signed_pdf() -> Vec<u8> {
        let mut text = String::from(
            "%PDF-1.7\n1 0 obj\n<< /Type /Sig /Filter /Adobe.PPKLite /SubFilter /adbe.pkcs7.detached /Name (Zhang San) /M (D:20240101120000+08'00') /Reason (Approve) /Location (Beijing) /ByteRange [0 0 0 0] /Contents <3082010a06092a864886f70d0101> >>\nendobj\n%%EOF\n",
        );
        // 先找到 /Contents 十六进制串的位置，用它把 ByteRange 填成覆盖全文。
        for _ in 0..8 {
            let contents_start = text.find("<3082").expect("有 Contents 串");
            let contents_end = contents_start + text[contents_start..].find('>').unwrap() + 1;
            let total = text.len();
            let new_range = format!(
                "[0 {} {} {}]",
                contents_start,
                contents_end,
                total - contents_end
            );
            let open = text.find("/ByteRange").unwrap() + "/ByteRange ".len();
            let close = text[open..].find(']').unwrap() + open + 1;
            text.replace_range(open..close, &new_range);
        }
        text.into_bytes()
    }

    #[test]
    fn finds_signature_and_checks_byte_range() {
        let bytes = sample_signed_pdf();
        let report = inspect(&bytes).expect("应当能检查");
        assert_eq!(report.version, "1.7");
        assert_eq!(report.signatures.len(), 1);
        let signature = &report.signatures[0];
        assert_eq!(signature.sub_filter, "adbe.pkcs7.detached");
        assert_eq!(signature.name, "Zhang San");
        assert_eq!(signature.reason, "Approve");
        assert_eq!(signature.location, "Beijing");
        assert_eq!(signature.date, "2024-01-01 12:00:00");
        assert!(signature.coverage.is_complete(), "{:?}", signature.coverage);
    }

    #[test]
    fn rejects_non_pdf_and_encrypted() {
        let message = inspect(b"hello world").expect_err("非 PDF 要报错");
        assert!(message.contains("不是 PDF 文件"));
        let mut text = sample_signed_pdf();
        text.extend_from_slice(b"/Encrypt 1 0 R\n");
        let message = inspect(&text).expect_err("加密 PDF 要报错");
        assert!(message.contains("已加密"));
    }

    #[test]
    fn no_signature_reports_empty_list() {
        let bytes = b"%PDF-1.4\n1 0 obj\n<< /Type /Catalog >>\nendobj\n%%EOF\n";
        let report = inspect(bytes).expect("普通 PDF 也能检查");
        assert!(report.signatures.is_empty());
        assert!(report.notes.iter().any(|note| note.contains("没有发现")));
    }

    #[test]
    fn coverage_rules_and_byte_range_parse() {
        assert_eq!(
            parse_byte_range("[0 100 200 300]"),
            Some([0, 100, 200, 300])
        );
        assert_eq!(parse_byte_range("[1 2 3]"), None);
        assert_eq!(parse_byte_range("none"), None);

        assert_eq!(check_coverage(300, [0, 100, 200, 100]), Coverage::Complete);
        assert_eq!(
            check_coverage(400, [0, 100, 200, 100]),
            Coverage::Partial {
                covered: 200,
                total: 400
            }
        );
        assert!(matches!(
            check_coverage(300, [10, 100, 200, 100]),
            Coverage::Invalid(_)
        ));
        assert!(matches!(
            check_coverage(300, [0, 100, 50, 100]),
            Coverage::Invalid(_)
        ));
        assert!(matches!(
            check_coverage(300, [0, 100, 500, 100]),
            Coverage::Invalid(_)
        ));
    }

    #[test]
    fn pretty_date_falls_back_on_garbage() {
        assert_eq!(
            pretty_date("D:20240101120000+08'00'"),
            "2024-01-01 12:00:00"
        );
        assert_eq!(pretty_date("not a date"), "not a date");
    }
}
