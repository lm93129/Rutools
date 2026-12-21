//! 文件预览：文本前 64KB、常见图片解码为位图。
//! 只做 P0 的轻量文本 / 图片预览；docx / pdf / xlsx 等重格式留到 P2。

use std::io::Read;
use std::path::Path;

use cpui::Bitmap;

use crate::search::finder::FileKind;

pub const TEXT_LIMIT: u64 = 64 * 1024;
const MAX_IMAGE_BYTES: u64 = 20 * 1024 * 1024;
const MAX_IMAGE_SIDE: u32 = 12_000;
const MAX_IMAGE_PIXELS: u64 = 48_000_000;

pub enum PreviewBody {
    Text {
        text: String,
        truncated: bool,
    },
    Image {
        bitmap: Bitmap,
        width: u32,
        height: u32,
    },
    Message(String),
}

pub struct PreviewState {
    pub title: String,
    pub subtitle: String,
    pub body: PreviewBody,
}

pub fn load(path: &Path) -> PreviewState {
    let meta = std::fs::metadata(path).ok();
    let is_dir = meta.as_ref().is_some_and(|m| m.is_dir());
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string_lossy().to_string());
    let kind = FileKind::of(&name, is_dir);
    let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
    let size_text = if meta.is_some() {
        crate::search::launcher::format_file_size(size)
    } else {
        "未知大小".to_string()
    };
    let subtitle = format!(
        "{} · {}",
        kind.map_or("文件", FileKind::label),
        path.to_string_lossy()
    );
    let body = if is_dir {
        PreviewBody::Message("文件夹不支持预览；按 Enter 打开文件夹。".to_string())
    } else if is_supported_raster_image(&name) {
        load_image(path, size)
    } else if is_text_like(&name) {
        load_text(path)
    } else if kind == Some(FileKind::Image) {
        PreviewBody::Message(
            "暂不支持该图片格式的内置预览（支持 PNG / JPG / GIF / BMP / ICO）；按 Enter 用默认应用打开。"
                .to_string(),
        )
    } else {
        PreviewBody::Message(format!(
            "暂不支持「{}」的预览。P0 支持文本与图片；docx/pdf/xlsx 等留到 P2。",
            kind.map_or("该格式", FileKind::label)
        ))
    };
    PreviewState {
        title: name,
        subtitle: format!("{size_text} · {subtitle}"),
        body,
    }
}

fn is_supported_raster_image(name: &str) -> bool {
    let ext = Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "bmp" | "ico")
}

fn is_text_like(name: &str) -> bool {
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
    let ext = Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    matches!(
        ext.as_str(),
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

fn load_text(path: &Path) -> PreviewBody {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) => return PreviewBody::Message(format!("读取失败：{error}")),
    };
    let mut bytes = Vec::new();
    if let Err(error) = file.take(TEXT_LIMIT + 1).read_to_end(&mut bytes) {
        return PreviewBody::Message(format!("读取失败：{error}"));
    }
    let truncated = bytes.len() as u64 > TEXT_LIMIT;
    if truncated {
        bytes.truncate(TEXT_LIMIT as usize);
        trim_incomplete_utf8_tail(&mut bytes);
    }
    if bytes.contains(&0) {
        return PreviewBody::Message("看起来是二进制文件，无法按文本预览。".to_string());
    }
    let text = String::from_utf8_lossy(&bytes).into_owned();
    if text.is_empty() {
        return PreviewBody::Message("（空文件）".to_string());
    }
    PreviewBody::Text { text, truncated }
}

fn load_image(path: &Path, size_bytes: u64) -> PreviewBody {
    use image::GenericImageView;
    if size_bytes > MAX_IMAGE_BYTES {
        return PreviewBody::Message(
            "图片文件超过 20 MB，已跳过解码以防卡顿；请按 Enter 用系统看图打开。".to_string(),
        );
    }
    let reader = match image::ImageReader::open(path) {
        Ok(r) => match r.with_guessed_format() {
            Ok(r) => r,
            Err(error) => return PreviewBody::Message(format!("无法识别图片格式：{error}")),
        },
        Err(error) => return PreviewBody::Message(format!("无法打开图片：{error}")),
    };
    let (width, height) = match reader.into_dimensions() {
        Ok(dims) => dims,
        Err(error) => return PreviewBody::Message(format!("图片头解析失败：{error}")),
    };
    let pixels = (width as u64).saturating_mul(height as u64);
    if width == 0
        || height == 0
        || width > MAX_IMAGE_SIDE
        || height > MAX_IMAGE_SIDE
        || pixels > MAX_IMAGE_PIXELS
    {
        return PreviewBody::Message(format!(
            "图片分辨率过大（{width} × {height}），已跳过解码以防内存溢出；请按 Enter 用系统看图打开。"
        ));
    }
    let img = match image::ImageReader::open(path)
        .and_then(|r| r.with_guessed_format())
        .map_err(image::ImageError::IoError)
        .and_then(|r| r.decode())
    {
        Ok(img) => img,
        Err(error) => return PreviewBody::Message(format!("图片解码失败：{error}")),
    };
    let (width, height) = img.dimensions();
    let scaled = if width > 760 || height > 440 {
        img.thumbnail(760, 440)
    } else {
        img
    };
    let rgba = scaled.to_rgba8();
    let (w, h) = rgba.dimensions();
    match Bitmap::from_rgba(w, h, rgba.into_raw()) {
        Some(bitmap) => PreviewBody::Image {
            bitmap,
            width,
            height,
        },
        None => PreviewBody::Message("图片解码结果为空".to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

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
    fn unknown_format_is_message() {
        let state = load(Path::new("C:\\tmp\\archive.zip"));
        assert!(matches!(state.body, PreviewBody::Message(_)));
    }

    #[test]
    fn png_preview_decodes_to_bitmap() {
        let dir = std::env::temp_dir().join(format!("rt-preview-png-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("pixel.png");
        image::RgbaImage::from_pixel(2, 3, image::Rgba([255, 0, 0, 255]))
            .save(&path)
            .unwrap();
        let state = load(&path);
        assert!(matches!(
            state.body,
            PreviewBody::Image {
                width: 2,
                height: 3,
                ..
            }
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dotfiles_svg_and_utf8_truncation_boundary() {
        let dir = std::env::temp_dir().join(format!("rt-preview-dot-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let gitignore = dir.join(".gitignore");
        std::fs::write(&gitignore, "target/\n").unwrap();
        assert!(matches!(load(&gitignore).body, PreviewBody::Text { .. }));

        let env_local = dir.join(".env.local");
        std::fs::write(&env_local, "KEY=1\n").unwrap();
        assert!(matches!(load(&env_local).body, PreviewBody::Text { .. }));

        let svg = dir.join("icon.svg");
        std::fs::write(&svg, "<svg></svg>").unwrap();
        assert!(matches!(load(&svg).body, PreviewBody::Text { .. }));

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
