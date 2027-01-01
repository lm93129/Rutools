//! 未知二进制的降级预览：读取前 8 KiB，按偏移、十六进制与 ASCII 展示。

use std::io::Read;
use std::path::Path;

use cpui::Ui;

use super::state::PreviewBody;
use crate::search::launcher::format_file_size;
use crate::theme::{Tokens, font_px};

/// 十六进制视图最多读取的字节数，避免大文件拖慢单线程预览 worker。
pub(super) const HEX_LIMIT: u64 = 8 * 1024;
const ROW_BYTES: usize = 16;

/// 读取文件开头并生成十六进制文本；空文件与读取失败返回可显示的提示。
pub(super) fn load(path: &Path, size: u64) -> PreviewBody {
    if size == 0 {
        return PreviewBody::Message("（空文件）".to_string());
    }
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) => return PreviewBody::Message(format!("读取失败：{error}")),
    };
    let mut bytes = Vec::new();
    if let Err(error) = file.take(HEX_LIMIT).read_to_end(&mut bytes) {
        return PreviewBody::Message(format!("读取失败：{error}"));
    }
    if bytes.is_empty() {
        return PreviewBody::Message("（空文件）".to_string());
    }
    PreviewBody::Hex {
        text: format_hex(&bytes),
        total_size: size.max(bytes.len() as u64),
        shown: bytes.len(),
    }
}

/// 每行 16 字节：偏移、两段 8 字节十六进制、可打印 ASCII（其余用 `.` 代替）。
pub(super) fn format_hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 4 + bytes.len() / ROW_BYTES * 12);
    for (row, chunk) in bytes.chunks(ROW_BYTES).enumerate() {
        let offset = row * ROW_BYTES;
        out.push_str(&format!("{offset:08X}  "));
        for index in 0..ROW_BYTES {
            if index == ROW_BYTES / 2 {
                out.push(' ');
            }
            match chunk.get(index) {
                Some(byte) => out.push_str(&format!("{byte:02X} ")),
                None => out.push_str("   "),
            }
        }
        out.push(' ');
        for &byte in chunk {
            out.push(if (0x20..=0x7E).contains(&byte) {
                byte as char
            } else {
                '.'
            });
        }
        out.push('\n');
    }
    if out.ends_with('\n') {
        out.pop();
    }
    out
}

pub(super) fn render(ui: &mut Ui<'_>, text: &str, total_size: u64, shown: usize, t: &Tokens) {
    let caption = if total_size > shown as u64 {
        format!(
            "仅显示前 {} KiB（文件共 {}）",
            HEX_LIMIT / 1024,
            format_file_size(total_size)
        )
    } else {
        format!("二进制内容 · 共 {}", format_file_size(total_size))
    };
    ui.text(caption).text_size(font_px(9.0)).text_color(t.muted);
    ui.scroll().w_fill().h_fill().children(|ui| {
        ui.column()
            .w_fill()
            .p(10.0)
            .bg(t.hover)
            .border(1.0, t.line)
            .rounded(t.radius_sm)
            .children(|ui| {
                ui.text(text)
                    .mono()
                    .text_size(font_px(9.0))
                    .text_color(t.text)
                    .selectable();
            });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::preview::state::load;

    #[test]
    fn formats_offset_hex_and_ascii() {
        let text = format_hex(b"MZ\x90\x00preview!");
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 1);
        assert!(lines[0].starts_with("00000000  4D 5A 90 00 "));
        assert!(lines[0].contains(" 4D 5A 90 00"));
        assert!(lines[0].ends_with("MZ..preview!"));
    }

    #[test]
    fn formats_multiple_rows_and_pads_short_tail() {
        let bytes: Vec<u8> = (0u8..=0x21).collect();
        let text = format_hex(&bytes);
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 3);
        assert!(lines[0].starts_with("00000000  "));
        assert!(lines[1].starts_with("00000010  "));
        assert!(lines[2].starts_with("00000020  "));
        // 0x20 是空格、0x21 是 '!'，其余按不可打印字符显示为 '.'
        assert!(lines[2].ends_with("  !"));
    }

    #[test]
    fn binary_file_loads_as_hex_and_truncates_at_limit() {
        let dir = std::env::temp_dir().join(format!("rt-preview-hex-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("archive.zip");
        let mut bytes = vec![0u8; (HEX_LIMIT + 16) as usize];
        bytes[..4].copy_from_slice(b"PK\x03\x04");
        std::fs::write(&path, &bytes).unwrap();
        let state = load(&path);
        match state.body {
            PreviewBody::Hex {
                text,
                total_size,
                shown,
            } => {
                assert_eq!(shown, HEX_LIMIT as usize);
                assert_eq!(total_size, HEX_LIMIT + 16);
                assert!(text.starts_with("00000000  50 4B 03 04"));
                assert_eq!(text.lines().count(), (HEX_LIMIT as usize) / 16);
            }
            _ => panic!("应为十六进制预览"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn empty_file_shows_message() {
        let dir = std::env::temp_dir().join(format!("rt-preview-hex-empty-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("empty.bin");
        std::fs::write(&path, b"").unwrap();
        assert!(matches!(load(&path).body, PreviewBody::Message(_)));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
