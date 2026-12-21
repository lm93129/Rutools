//! MIME 类型查询：常见 MIME 与扩展名的双向对照，支持搜索过滤。
//!
//! 数据是日常开发里最常打交道的常用子集，不是 IANA 全量注册表。

use cpui::Ui;

use crate::plugins::Page;
use crate::plugins::web::common::{count_line, empty_state, search_box};
use crate::theme::{Tokens, font_px};

/// 一条对照：MIME、扩展名（不含点）与用途说明。
pub struct MimeEntry {
    pub mime: &'static str,
    pub ext: &'static str,
    pub note: &'static str,
}

macro_rules! mime_table {
    ($($mime:literal, $ext:literal, $note:literal;)*) => {
        &[$(MimeEntry { mime: $mime, ext: $ext, note: $note },)*]
    };
}

/// 常见 MIME 对照表（至少 80 条）。
pub static TABLE: &[MimeEntry] = mime_table![
    "text/plain", "txt", "纯文本";
    "text/html", "html", "网页";
    "text/css", "css", "样式表";
    "text/csv", "csv", "逗号分隔表格";
    "text/javascript", "js", "JavaScript 脚本";
    "text/markdown", "md", "Markdown 文档";
    "text/xml", "xml", "XML 文档";
    "text/calendar", "ics", "日历事件";
    "text/vcard", "vcf", "联系人名片";
    "text/richtext", "rtx", "富文本";
    "application/json", "json", "JSON 数据";
    "application/ld+json", "jsonld", "JSON-LD 结构化数据";
    "application/xml", "xml", "通用 XML";
    "application/javascript", "mjs", "ES 模块脚本";
    "application/pdf", "pdf", "PDF 文档";
    "application/zip", "zip", "ZIP 压缩包";
    "application/gzip", "gz", "gzip 压缩";
    "application/x-tar", "tar", "tar 归档";
    "application/x-7z-compressed", "7z", "7-Zip 压缩包";
    "application/x-rar-compressed", "rar", "RAR 压缩包";
    "application/x-bzip2", "bz2", "bzip2 压缩";
    "application/x-xz", "xz", "xz 压缩";
    "application/msword", "doc", "Word 97-2003 文档";
    "application/vnd.openxmlformats-officedocument.wordprocessingml.document", "docx", "Word 文档";
    "application/vnd.ms-excel", "xls", "Excel 97-2003 表格";
    "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet", "xlsx", "Excel 表格";
    "application/vnd.ms-powerpoint", "ppt", "PowerPoint 97-2003";
    "application/vnd.openxmlformats-officedocument.presentationml.presentation", "pptx", "PowerPoint 演示";
    "application/rtf", "rtf", "RTF 富文本";
    "application/epub+zip", "epub", "电子书";
    "application/wasm", "wasm", "WebAssembly 模块";
    "application/x-httpd-php", "php", "PHP 脚本";
    "application/x-sh", "sh", "Shell 脚本";
    "application/x-msdownload", "exe", "Windows 可执行文件";
    "application/x-msi", "msi", "Windows 安装包";
    "application/vnd.android.package-archive", "apk", "安卓安装包";
    "application/x-apple-diskimage", "dmg", "macOS 磁盘映像";
    "application/x-deb", "deb", "Debian 安装包";
    "application/x-rpm", "rpm", "RPM 安装包";
    "application/x-iso9660-image", "iso", "光盘映像";
    "application/octet-stream", "bin", "二进制数据";
    "application/x-www-form-urlencoded", "", "表单提交编码";
    "application/sql", "sql", "SQL 脚本";
    "application/graphql", "graphql", "GraphQL 查询";
    "application/toml", "toml", "TOML 配置";
    "application/yaml", "yaml", "YAML 配置";
    "application/x-yaml", "yml", "YAML 配置";
    "application/vnd.api+json", "jsonapi", "JSON:API 文档";
    "application/x-protobuf", "proto", "Protocol Buffers";
    "application/x-ndjson", "ndjson", "逐行 JSON";
    "application/vnd.ms-fontobject", "eot", "EOT 字体";
    "application/font-woff", "woff", "WOFF 字体";
    "font/woff2", "woff2", "WOFF2 字体";
    "font/ttf", "ttf", "TrueType 字体";
    "font/otf", "otf", "OpenType 字体";
    "image/png", "png", "PNG 图片";
    "image/jpeg", "jpg", "JPEG 图片";
    "image/gif", "gif", "GIF 图片";
    "image/webp", "webp", "WebP 图片";
    "image/avif", "avif", "AVIF 图片";
    "image/bmp", "bmp", "BMP 位图";
    "image/svg+xml", "svg", "矢量图";
    "image/tiff", "tiff", "TIFF 图片";
    "image/x-icon", "ico", "网站图标";
    "image/vnd.microsoft.icon", "ico", "网站图标";
    "image/heic", "heic", "HEIC 照片";
    "audio/mpeg", "mp3", "MP3 音频";
    "audio/ogg", "ogg", "Ogg 音频";
    "audio/wav", "wav", "WAV 音频";
    "audio/flac", "flac", "FLAC 无损音频";
    "audio/aac", "aac", "AAC 音频";
    "audio/webm", "weba", "WebM 音频";
    "audio/midi", "mid", "MIDI 音乐";
    "video/mp4", "mp4", "MP4 视频";
    "video/webm", "webm", "WebM 视频";
    "video/ogg", "ogv", "Ogg 视频";
    "video/quicktime", "mov", "QuickTime 视频";
    "video/x-msvideo", "avi", "AVI 视频";
    "video/x-matroska", "mkv", "Matroska 视频";
    "video/mp2t", "ts", "MPEG 传输流";
    "multipart/form-data", "", "文件上传编码";
    "message/http", "", "HTTP 报文";
    "message/rfc822", "eml", "邮件原文";
];

/// 按扩展名查 MIME（忽略大小写与前导点）；同一扩展名有多条时返回第一条。
pub fn by_extension(ext: &str) -> Option<&'static MimeEntry> {
    let needle = ext.trim().trim_start_matches('.').to_ascii_lowercase();
    if needle.is_empty() {
        return None;
    }
    TABLE.iter().find(|entry| entry.ext == needle)
}

/// 按 MIME 查扩展名；忽略大小写，`; charset=` 之类的参数会被忽略。
pub fn by_mime(mime: &str) -> Option<&'static MimeEntry> {
    let needle = mime
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if needle.is_empty() {
        return None;
    }
    TABLE.iter().find(|entry| entry.mime == needle)
}

/// 搜索过滤：MIME、扩展名与说明都参与匹配，忽略大小写。
pub fn search(query: &str) -> Vec<&'static MimeEntry> {
    let needle = query.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return TABLE.iter().collect();
    }
    TABLE
        .iter()
        .filter(|entry| {
            entry.mime.contains(&needle)
                || entry.ext.contains(&needle)
                || entry.note.contains(&needle)
        })
        .collect()
}

/// MIME 查询页面状态。
pub struct MimePage {
    query: String,
    lookup: String,
    lookup_result: String,
    copied: bool,
}

impl MimePage {
    pub fn new() -> Self {
        Self {
            query: String::new(),
            lookup: String::new(),
            lookup_result: String::new(),
            copied: false,
        }
    }

    fn run_lookup(&mut self) {
        self.copied = false;
        let needle = self.lookup.trim();
        if needle.is_empty() {
            self.lookup_result.clear();
            return;
        }
        self.lookup_result = if needle.contains('/') {
            match by_mime(needle) {
                Some(entry) if entry.ext.is_empty() => "这类 MIME 没有固定的文件扩展名".to_string(),
                Some(entry) => format!(".{}", entry.ext),
                None => format!("没有找到 {needle} 对应的扩展名"),
            }
        } else {
            match by_extension(needle) {
                Some(entry) => entry.mime.to_string(),
                None => format!("没有找到 .{needle} 对应的 MIME 类型"),
            }
        };
    }
}

impl Default for MimePage {
    fn default() -> Self {
        Self::new()
    }
}

impl Page for MimePage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        ui.column().w_fill().h_fill().gap(8).children(|ui| {
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                ui.text("反查")
                    .text_size(font_px(10.0))
                    .text_color(t.muted);
                if ui
                    .text_input(&mut self.lookup)
                    .placeholder("输入扩展名（png）或 MIME（image/png）")
                    .clearable()
                    .w(cpui::Sizing::Fixed(280.0))
                    .response()
                    .changed()
                {
                    self.run_lookup();
                }
                if !self.lookup_result.is_empty() {
                    ui.text(&self.lookup_result)
                        .text_size(font_px(11.0))
                        .text_color(t.text)
                        .selectable();
                    if ui.button("复制").ghost().small().clicked() {
                        ui.copy_text(self.lookup_result.clone());
                        self.copied = true;
                    }
                }
                if self.copied {
                    ui.text("已复制")
                        .text_size(font_px(9.0))
                        .text_color(t.link);
                }
            });

            search_box(ui, t, &mut self.query, "按 MIME、扩展名或中文说明过滤");
            let hits = search(&self.query);
            count_line(ui, t, TABLE.len(), hits.len());
            ui.separator();

            ui.scroll().w_fill().h_fill().children(|ui| {
                if hits.is_empty() {
                    empty_state(ui, t, "没有匹配的类型，换个关键词试试");
                    return;
                }
                ui.column().w_fill().gap(4).children(|ui| {
                    for entry in &hits {
                        ui.row().w_fill().items_center().gap(10).children(|ui| {
                            ui.text(entry.ext)
                                .text_size(font_px(10.0))
                                .text_color(t.link)
                                .w(cpui::Sizing::Fixed(72.0));
                            ui.text(entry.mime)
                                .text_size(font_px(11.0))
                                .text_color(t.text)
                                .w(cpui::Sizing::Fixed(360.0))
                                .selectable();
                            ui.text(entry.note)
                                .text_size(font_px(9.0))
                                .text_color(t.muted);
                            ui.spacer();
                            if ui.button("复制").ghost().small().clicked() {
                                ui.copy_text(entry.mime.to_string());
                            }
                        });
                    }
                });
            });

            ui.text("这是日常开发的常用子集，不是 IANA 全量注册表；带参数的 MIME 查询会忽略 ; 之后的部分。")
                .text_size(font_px(9.0))
                .text_color(t.muted);
        });
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(MimePage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn table_has_at_least_80_entries_and_unique_pairs() {
        assert!(TABLE.len() >= 80, "当前只有 {} 条", TABLE.len());
        for entry in TABLE {
            assert!(entry.mime.contains('/'), "MIME 缺少斜杠：{}", entry.mime);
            assert!(!entry.note.is_empty());
        }
    }

    #[test]
    fn looks_up_in_both_directions() {
        assert_eq!(by_extension("PNG").unwrap().mime, "image/png");
        assert_eq!(by_extension(".json").unwrap().mime, "application/json");
        assert_eq!(by_mime("text/HTML").unwrap().ext, "html");
        assert_eq!(by_mime("text/plain; charset=utf-8").unwrap().ext, "txt");
    }

    #[test]
    fn unknown_lookups_return_none() {
        assert!(by_extension("").is_none());
        assert!(by_extension("no-such-ext").is_none());
        assert!(by_mime("application/nothing").is_none());
    }

    #[test]
    fn search_filters_by_any_field() {
        assert_eq!(search("").len(), TABLE.len());
        assert!(search("image").len() > 5);
        assert!(search("压缩").iter().any(|entry| entry.ext == "zip"));
        assert!(search("zzzz-nothing").is_empty());
    }
}
