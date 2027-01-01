//! 纯文本 / 源码预览：读取前 64 KiB、拒绝二进制内容，按原文显示。

use std::io::Read;
use std::path::Path;

use cpui::Ui;

use super::state::PreviewBody;
use crate::theme::{Tokens, font_px};

pub(super) const TEXT_LIMIT: u64 = 64 * 1024;

/// 扩展名或文件名是否按纯文本预览（Markdown 等专门渲染器会先于它匹配）。
pub(super) fn is_text_like(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        ".gitignore"
            | ".gitattributes"
            | ".editorconfig"
            | ".env"
            | ".npmrc"
            | ".dockerignore"
            | "dockerfile"
            | "makefile"
            | "license"
            | "readme"
    ) || lower.starts_with(".env.")
    {
        return true;
    }
    matches!(
        super::extension_lower(name).as_str(),
        "txt"
            | "md"
            | "rst"
            | "log"
            | "json"
            | "jsonl"
            | "yaml"
            | "yml"
            | "toml"
            | "xml"
            | "svg"
            | "html"
            | "htm"
            | "css"
            | "scss"
            | "js"
            | "mjs"
            | "ts"
            | "tsx"
            | "jsx"
            | "rs"
            | "py"
            | "c"
            | "cpp"
            | "h"
            | "hpp"
            | "java"
            | "go"
            | "php"
            | "rb"
            | "swift"
            | "kt"
            | "sh"
            | "bat"
            | "ps1"
            | "sql"
            | "ini"
            | "cfg"
            | "csv"
            | "tsv"
            | "env"
            | "gitignore"
    )
}

/// 未知扩展名的内容嗅探：没有 NUL 字节且控制字符不超过 5% 时按文本处理。
///
/// 更严格的判断（如 UTF-16 BOM）需要解码支持，目前文本预览器只接受无 NUL 的内容。
pub(super) fn looks_like_text(head: &[u8]) -> bool {
    if head.is_empty() || head.contains(&0) {
        return false;
    }
    let control = head
        .iter()
        .filter(|&&b| b < 0x20 && !matches!(b, b'\t' | b'\n' | b'\r' | 0x0c | 0x1b))
        .count();
    control * 20 <= head.len()
}

/// 截断到 64KB 后避免把尾部多字节 UTF-8 字符切碎成乱码。
fn trim_incomplete_utf8_tail(bytes: &mut Vec<u8>) {
    let len = bytes.len();
    let check_start = len.saturating_sub(4);
    for tail in 1..=len.saturating_sub(check_start) {
        let idx = len - tail;
        let b = bytes[idx];
        if b < 0x80 {
            return;
        }
        if (b & 0xC0) != 0x80 {
            let expected = if (b & 0xE0) == 0xC0 {
                2
            } else if (b & 0xF0) == 0xE0 {
                3
            } else if (b & 0xF8) == 0xF0 {
                4
            } else {
                return;
            };
            if tail < expected {
                bytes.truncate(idx);
            }
            return;
        }
    }
}

/// 读取文本前 64 KiB（截断时保留完整 UTF-8 字符），空文件或二进制返回可显示的错误文案。
pub(super) fn read_limited(path: &Path) -> Result<(String, bool), String> {
    let file = std::fs::File::open(path).map_err(|error| format!("读取失败：{error}"))?;
    let mut bytes = Vec::new();
    file.take(TEXT_LIMIT + 1)
        .read_to_end(&mut bytes)
        .map_err(|error| format!("读取失败：{error}"))?;
    let truncated = bytes.len() as u64 > TEXT_LIMIT;
    if truncated {
        bytes.truncate(TEXT_LIMIT as usize);
        trim_incomplete_utf8_tail(&mut bytes);
    }
    if bytes.contains(&0) {
        return Err("看起来是二进制文件，无法按文本预览。".to_string());
    }
    let text = String::from_utf8_lossy(&bytes).into_owned();
    if text.is_empty() {
        return Err("（空文件）".to_string());
    }
    Ok((text, truncated))
}

pub(super) fn load(path: &Path) -> PreviewBody {
    match read_limited(path) {
        Ok((text, truncated)) => PreviewBody::Text { text, truncated },
        Err(message) => PreviewBody::Message(message),
    }
}

pub(super) fn render(ui: &mut Ui<'_>, text: &str, truncated: bool, t: &Tokens) {
    if truncated {
        ui.text("仅显示前 64 KiB")
            .text_size(font_px(9.0))
            .text_color(t.muted);
    }
    ui.scroll().w_fill().h_fill().children(|ui| {
        ui.text(text).text_size(font_px(10.0)).text_color(t.text);
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::preview::state::{PreviewBody, load};

    #[test]
    fn text_preview_reads_utf8_and_truncates() {
        let dir = std::env::temp_dir().join(format!("rt-preview-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("note.txt");
        std::fs::write(&path, "你好\npreview").unwrap();
        let state = load(&path);
        assert_eq!(state.title, "note.txt");
        match state.body {
            PreviewBody::Text { text, truncated } => {
                assert!(!truncated);
                assert!(text.contains("preview"));
            }
            _ => panic!("应为文本预览"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn big_text_truncation_keeps_utf8_boundary() {
        let dir = std::env::temp_dir().join(format!("rt-preview-big-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        // 构造恰好在 64KB 处切断 3 字节中文字符的文件，确认截断后不出现替换字符 U+FFFD。
        let big = dir.join("big.txt");
        let mut content = String::from("a");
        while content.len() <= TEXT_LIMIT as usize + 12 {
            content.push('中');
        }
        std::fs::write(&big, content).unwrap();
        match load(&big).body {
            PreviewBody::Text { text, truncated } => {
                assert!(truncated);
                assert!(!text.contains('\u{FFFD}'));
            }
            _ => panic!("应为截断后的文本预览"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
