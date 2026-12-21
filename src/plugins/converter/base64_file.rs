//! Base64 文件转换：把本地文件编码成 Base64（附 data URI），或把 Base64 还原成文件。

use std::path::{Path, PathBuf};

use cpui::{FileDialog, FileDialogOutcome, Ui};

use crate::plugins::Page;
use crate::plugins::converter::base64::{decode_bytes, encode_bytes};
use crate::plugins::kit::{error, note, stat, text_area};
use crate::theme::{Tokens, font_px};

/// 超过这个体积就提示用户 Base64 会明显膨胀。
pub const LARGE_FILE_BYTES: usize = 5 * 1024 * 1024;

/// 按扩展名猜 MIME 类型；猜不到用通用二进制流。
pub fn guess_mime(path: &Path) -> &'static str {
    let ext = path
        .extension()
        .and_then(|value| value.to_str())
        .unwrap_or_default()
        .to_ascii_lowercase();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "svg" => "image/svg+xml",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "pdf" => "application/pdf",
        "json" => "application/json",
        "xml" => "application/xml",
        "html" | "htm" => "text/html",
        "css" => "text/css",
        "js" => "text/javascript",
        "txt" | "md" | "log" => "text/plain",
        "csv" => "text/csv",
        "zip" => "application/zip",
        "gz" => "application/gzip",
        "7z" => "application/x-7z-compressed",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "mp4" => "video/mp4",
        "webm" => "video/webm",
        "woff" => "font/woff",
        "woff2" => "font/woff2",
        "ttf" => "font/ttf",
        _ => "application/octet-stream",
    }
}

/// 编成 data URI；`mime` 为空时用通用二进制流。
pub fn data_uri(mime: &str, payload: &str) -> String {
    let mime = if mime.is_empty() {
        "application/octet-stream"
    } else {
        mime
    };
    format!("data:{mime};base64,{payload}")
}

/// 把字节编码成 Base64（标准字符集，带填充）。
pub fn encode_file_bytes(bytes: &[u8]) -> String {
    encode_bytes(bytes, false)
}

/// 把 Base64 解码成字节，顺带校验非空。
pub fn decode_to_bytes(text: &str) -> Result<Vec<u8>, String> {
    if text.trim().is_empty() {
        return Err("请先粘贴 Base64 内容".to_string());
    }
    decode_bytes(text)
}

/// 读出文件并编码；同时返回原始体积用于提示。
pub fn encode_path(path: &Path) -> Result<(String, usize), String> {
    let bytes =
        std::fs::read(path).map_err(|err| format!("读取「{}」失败：{err}", path.display()))?;
    let size = bytes.len();
    Ok((encode_file_bytes(&bytes), size))
}

/// 把 Base64 解码后写到目标路径，返回写出的字节数。
pub fn decode_to_path(text: &str, path: &Path) -> Result<usize, String> {
    let bytes = decode_to_bytes(text)?;
    std::fs::write(path, &bytes).map_err(|err| format!("写入「{}」失败：{err}", path.display()))?;
    Ok(bytes.len())
}

/// 体积提示；小于阈值返回空串。
pub fn size_hint(size: usize) -> String {
    if size < LARGE_FILE_BYTES {
        return String::new();
    }
    format!(
        "文件 {} MiB，Base64 后约 {} MiB；大文件编码会占用较多内存，请谨慎操作",
        size / (1024 * 1024),
        size.div_ceil(3) * 4 / (1024 * 1024)
    )
}

/// Base64 文件转换页的状态。
pub struct Base64FilePage {
    mode: usize,
    path: Option<PathBuf>,
    payload: String,
    with_data_uri: bool,
    message: String,
    error: String,
    copied: bool,
}

impl Base64FilePage {
    pub fn new() -> Self {
        Self {
            mode: 0,
            path: None,
            payload: String::new(),
            with_data_uri: true,
            message: String::new(),
            error: String::new(),
            copied: false,
        }
    }

    /// 读取指定文件并生成 Base64 文本。
    pub fn load(&mut self, path: PathBuf) {
        self.copied = false;
        self.error.clear();
        self.message.clear();
        match encode_path(&path) {
            Ok((encoded, size)) => {
                let mime = guess_mime(&path);
                self.payload = if self.with_data_uri {
                    data_uri(mime, &encoded)
                } else {
                    encoded
                };
                self.message = format!(
                    "已读取 {} · {} 字节 · {mime}",
                    path.file_name()
                        .and_then(|name| name.to_str())
                        .unwrap_or("文件"),
                    size
                );
                let hint = size_hint(size);
                if !hint.is_empty() {
                    self.message.push('\n');
                    self.message.push_str(&hint);
                }
                self.path = Some(path);
            }
            Err(message) => self.error = message,
        }
    }

    /// 用当前 Base64 内容重建文件；空路径表示还没选目标。
    pub fn save(&mut self, path: PathBuf) {
        self.error.clear();
        match decode_to_path(&self.payload, &path) {
            Ok(bytes) => {
                self.message = format!("已写入 {} · {bytes} 字节", path.display());
                self.path = Some(path);
            }
            Err(message) => self.error = message,
        }
    }
}

impl Page for Base64FilePage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            ui.row().w_fill().items_center().gap(6).children(|ui| {
                if crate::plugins::kit::chip(ui, t, "文件 → Base64", self.mode == 0) {
                    self.mode = 0;
                    self.payload.clear();
                    self.error.clear();
                    self.message.clear();
                    ui.request_repaint();
                }
                if crate::plugins::kit::chip(ui, t, "Base64 → 文件", self.mode == 1) {
                    self.mode = 1;
                    self.payload.clear();
                    self.error.clear();
                    self.message.clear();
                    ui.request_repaint();
                }
                ui.spacer();
                if self.mode == 0
                    && ui
                        .checkbox(&mut self.with_data_uri, "附带 data URI 前缀")
                        .changed()
                    && let Some(path) = self.path.clone()
                {
                    self.load(path);
                }
            });

            if self.mode == 0 {
                ui.row().w_fill().items_center().gap(8).children(|ui| {
                    if ui.button("选择文件…").primary().clicked() {
                        ui.show_file_dialog(
                            "b64-open",
                            FileDialog::open_file().title("选择要编码的文件"),
                        );
                    }
                    if let Some(path) = self.path.clone() {
                        ui.text(path.display().to_string())
                            .text_size(font_px(10.0))
                            .text_color(t.muted)
                            .truncate();
                    } else {
                        ui.text("还没有选择文件")
                            .text_size(font_px(10.0))
                            .text_color(t.muted);
                    }
                });
                match ui.file_dialog_outcome("b64-open") {
                    Some(FileDialogOutcome::Chosen(paths)) => {
                        if let Some(path) = paths.first() {
                            self.load(path.clone());
                        }
                    }
                    Some(FileDialogOutcome::Unavailable) => {
                        self.error = "系统没有可用的文件选择对话框".to_string();
                    }
                    _ => {}
                }
            } else {
                ui.row().w_fill().items_center().gap(8).children(|ui| {
                    if ui.button("保存为文件…").primary().clicked() {
                        ui.show_file_dialog(
                            "b64-save",
                            FileDialog::save_file()
                                .title("保存解码结果")
                                .file_name("decoded.bin"),
                        );
                    }
                    ui.text("粘贴 Base64 后点击保存，内容会原样还原成二进制文件")
                        .text_size(font_px(10.0))
                        .text_color(t.muted);
                });
                match ui.file_dialog_outcome("b64-save") {
                    Some(FileDialogOutcome::Chosen(paths)) => {
                        if let Some(path) = paths.first() {
                            self.save(path.clone());
                        }
                    }
                    Some(FileDialogOutcome::Unavailable) => {
                        self.error = "系统没有可用的保存对话框".to_string();
                    }
                    _ => {}
                }
            }

            text_area(
                ui,
                t,
                if self.mode == 0 {
                    "Base64 结果"
                } else {
                    "Base64 输入"
                },
                &mut self.payload,
                8,
                if self.mode == 0 {
                    "选择文件后这里会显示编码结果"
                } else {
                    "粘贴 data URI 或纯 Base64 文本"
                },
            );

            ui.row().w_fill().items_center().gap(10).children(|ui| {
                if ui.button("复制结果").small().clicked() {
                    ui.copy_text(self.payload.clone());
                    self.copied = true;
                }
                if self.copied {
                    ui.text("已复制到剪贴板")
                        .text_size(font_px(9.0))
                        .text_color(t.link);
                }
                ui.spacer();
                stat(
                    ui,
                    t,
                    &format!("当前内容 {} 字符", self.payload.chars().count()),
                );
            });
            error(ui, t, &self.error);
            if !self.message.is_empty() {
                ui.text(&self.message)
                    .text_size(font_px(10.0))
                    .text_color(t.ok);
            }
            note(
                ui,
                t,
                "全程在本机读写，不会上传；Base64 让体积膨胀约 1/3，超过 5 MiB 的文件会有提示。",
            );
        });
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(Base64FilePage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_and_decodes_round_trip() {
        let bytes = b"rutools\x00\x01\xFF";
        let encoded = encode_file_bytes(bytes);
        assert_eq!(decode_to_bytes(&encoded).unwrap(), bytes);
    }

    #[test]
    fn guesses_mime_by_extension() {
        assert_eq!(guess_mime(Path::new("a/b/photo.PNG")), "image/png");
        assert_eq!(guess_mime(Path::new("report.pdf")), "application/pdf");
        assert_eq!(guess_mime(Path::new("noext")), "application/octet-stream");
    }

    #[test]
    fn builds_data_uri() {
        assert_eq!(
            data_uri("text/plain", "aGk="),
            "data:text/plain;base64,aGk="
        );
        assert_eq!(
            data_uri("", "aGk="),
            "data:application/octet-stream;base64,aGk="
        );
    }

    #[test]
    fn rejects_empty_and_broken_payload() {
        assert!(decode_to_bytes("   ").is_err());
        assert!(decode_to_bytes("a").is_err());
    }

    #[test]
    fn hints_only_for_large_files() {
        assert!(size_hint(1024).is_empty());
        assert!(size_hint(LARGE_FILE_BYTES).contains("MiB"));
    }
}
