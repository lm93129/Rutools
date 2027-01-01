//! 邮件（.eml）预览：解析邮件头、正文纯文本与附件清单。

use std::io::Read;
use std::path::Path;

use cpui::Ui;
use mail_parser::{AddressList, MessageParser};

use super::state::PreviewBody;
use crate::search::launcher::format_file_size;
use crate::theme::{Tokens, font_px};

/// 单个邮件最多读取的字节数；正文最多显示 512 KiB 字符。
const READ_MAX: u64 = 32 * 1024 * 1024;
const BODY_MAX_CHARS: usize = 512 * 1024;
const ATTACHMENT_MAX: usize = 100;

pub(super) fn is_email(name: &str) -> bool {
    super::extension_lower(name) == "eml"
}

fn addresses(list: Option<AddressList<'_>>) -> String {
    let Some(list) = list else {
        return String::new();
    };
    list.mailboxes()
        .map(|mailbox| {
            let name = mailbox.name().unwrap_or("");
            let address = mailbox.address().unwrap_or("");
            match (name.is_empty(), address.is_empty()) {
                (false, false) => format!("{name} <{address}>"),
                (true, false) => address.to_string(),
                (false, true) => name.to_string(),
                (true, true) => String::new(),
            }
        })
        .filter(|text| !text.is_empty())
        .collect::<Vec<_>>()
        .join(", ")
}

fn truncate_chars(text: &mut String, max_chars: usize) -> bool {
    if text.chars().count() <= max_chars {
        return false;
    }
    let end = text
        .char_indices()
        .nth(max_chars)
        .map_or(text.len(), |(index, _)| index);
    text.truncate(end);
    true
}

pub(super) fn load(path: &Path, size_bytes: u64) -> PreviewBody {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) => return PreviewBody::Message(format!("读取失败：{error}")),
    };
    let mut bytes = Vec::new();
    if let Err(error) = file.take(READ_MAX).read_to_end(&mut bytes) {
        return PreviewBody::Message(format!("读取失败：{error}"));
    }
    if bytes.is_empty() {
        return PreviewBody::Message("（空文件）".to_string());
    }
    let mut truncated = size_bytes > READ_MAX;
    let Some(message) = MessageParser::default().parse(&bytes) else {
        return PreviewBody::Message("无法解析这封邮件（不是有效的 EML 文件）。".to_string());
    };
    let mut headers: Vec<(String, String)> = Vec::new();
    let push = |rows: &mut Vec<(String, String)>, key: &str, value: String| {
        if !value.trim().is_empty() {
            rows.push((key.to_string(), value.trim().to_string()));
        }
    };
    push(
        &mut headers,
        "主题",
        message.subject().unwrap_or_default().to_string(),
    );
    push(&mut headers, "发件人", addresses(message.from()));
    push(&mut headers, "收件人", addresses(message.to()));
    push(&mut headers, "抄送", addresses(message.cc()));
    if let Some(date) = message.date() {
        let timestamp = date.to_timestamp();
        if let Some(utc) = chrono::DateTime::from_timestamp(timestamp, 0) {
            let local = utc.with_timezone(&chrono::Local);
            push(
                &mut headers,
                "日期",
                local.format("%Y-%m-%d %H:%M").to_string(),
            );
        }
    }
    let text = message
        .text_bodies()
        .map(|body| body.trim().to_string())
        .filter(|body| !body.is_empty())
        .collect::<Vec<_>>()
        .join("\n\n");
    let mut body = if text.is_empty() {
        let html = message
            .html_bodies()
            .map(|body| body.into_owned())
            .collect::<Vec<_>>()
            .join("\n");
        if html.trim().is_empty() {
            "（邮件没有可显示的正文）".to_string()
        } else {
            super::html::plain_text(&html)
        }
    } else {
        text
    };
    if truncate_chars(&mut body, BODY_MAX_CHARS) {
        truncated = true;
    }
    let mut attachments = Vec::new();
    let all: Vec<String> = message
        .attachments()
        .map(|part| {
            let name = part.attachment_name().unwrap_or("未命名附件");
            format!("{name}（{}）", format_file_size(part.decoded_len() as u64))
        })
        .collect();
    let attachment_total = all.len();
    for item in all.iter().take(ATTACHMENT_MAX) {
        attachments.push(item.clone());
    }
    if attachment_total > ATTACHMENT_MAX {
        attachments.push(format!(
            "…… 另有 {} 个附件",
            attachment_total - ATTACHMENT_MAX
        ));
    }
    PreviewBody::Email {
        headers,
        body,
        attachments,
        attachment_total,
        truncated,
    }
}

pub(super) fn render(
    ui: &mut Ui<'_>,
    headers: &[(String, String)],
    body: &str,
    attachments: &[String],
    attachment_total: usize,
    truncated: bool,
    t: &Tokens,
) {
    if truncated {
        ui.text("内容较长，仅显示部分正文")
            .text_size(font_px(9.0))
            .text_color(t.muted);
    }
    ui.scroll().w_fill().h_fill().children(|ui| {
        ui.column().w_fill().gap(6.0).children(|ui| {
            if !headers.is_empty() {
                ui.column().w_fill().gap(5.0).children(|ui| {
                    for (key, value) in headers {
                        ui.row().w_fill().items_start().gap(6.0).children(|ui| {
                            ui.text(key.as_str())
                                .w(56.0)
                                .text_size(font_px(9.0))
                                .text_color(t.muted);
                            ui.text(value.as_str())
                                .w_fill()
                                .text_size(font_px(10.0))
                                .text_color(t.text);
                        });
                    }
                });
                ui.separator();
            }
            ui.text(body)
                .text_size(font_px(10.0))
                .text_color(t.text)
                .selectable();
            if !attachments.is_empty() {
                ui.separator();
                ui.text(format!("附件（{attachment_total}）"))
                    .text_size(font_px(9.0))
                    .text_color(t.muted);
                for item in attachments {
                    ui.text(item.as_str())
                        .text_size(font_px(9.5))
                        .text_color(t.text)
                        .selectable();
                }
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::preview::state::load as load_state;

    fn sample_eml(to: &std::path::Path) {
        let content = concat!(
            "From: Alice <alice@example.com>\r\n",
            "To: Bob <bob@example.com>\r\n",
            "Subject: 测试邮件\r\n",
            "Date: Wed, 01 Jan 2026 10:00:00 +0800\r\n",
            "MIME-Version: 1.0\r\n",
            "Content-Type: multipart/mixed; boundary=\"b\"\r\n",
            "\r\n",
            "--b\r\n",
            "Content-Type: text/plain; charset=utf-8\r\n",
            "\r\n",
            "你好，邮件正文。\r\n",
            "--b\r\n",
            "Content-Type: application/octet-stream; name=\"a.bin\"\r\n",
            "Content-Disposition: attachment; filename=\"a.bin\"\r\n",
            "Content-Transfer-Encoding: base64\r\n",
            "\r\n",
            "AQID\r\n",
            "--b--\r\n"
        );
        std::fs::write(to, content).unwrap();
    }

    #[test]
    fn eml_preview_shows_headers_body_and_attachments() {
        let dir = std::env::temp_dir().join(format!("rt-preview-eml-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("mail.eml");
        sample_eml(&path);
        match load_state(&path).body {
            PreviewBody::Email {
                headers,
                body,
                attachments,
                attachment_total,
                truncated,
            } => {
                assert!(!truncated);
                assert_eq!(attachment_total, 1);
                assert!(
                    headers
                        .iter()
                        .any(|(key, value)| key == "主题" && value == "测试邮件")
                );
                assert!(
                    headers
                        .iter()
                        .any(|(key, value)| key == "发件人" && value.contains("alice@example.com"))
                );
                assert!(body.contains("你好，邮件正文"));
                assert!(attachments.iter().any(|item| item.contains("a.bin")));
            }
            _ => panic!("应为邮件预览"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn html_only_mail_falls_back_to_cleaned_text() {
        let dir = std::env::temp_dir().join(format!("rt-preview-eml-html-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("html.eml");
        let content = concat!(
            "From: a@example.com\r\n",
            "Subject: HTML mail\r\n",
            "MIME-Version: 1.0\r\n",
            "Content-Type: text/html; charset=utf-8\r\n",
            "\r\n",
            "<html><body><h1>标题</h1><p>正文<script>evil()</script></p></body></html>"
        );
        std::fs::write(&path, content).unwrap();
        match load_state(&path).body {
            PreviewBody::Email { body, .. } => {
                assert!(body.contains("标题") && body.contains("正文"));
                assert!(!body.contains("evil"));
            }
            _ => panic!("应为邮件预览"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn email_attachment_total_excludes_overflow_notice_line() {
        let dir = std::env::temp_dir().join(format!("rt-preview-eml-many-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("many.eml");
        let mut content = String::from(
            "From: a@example.com\r\nSubject: Many\r\nMIME-Version: 1.0\r\nContent-Type: multipart/mixed; boundary=\"b\"\r\n\r\n--b\r\nContent-Type: text/plain; charset=utf-8\r\n\r\nhi\r\n",
        );
        for i in 0..105 {
            content.push_str(&format!(
                "--b\r\nContent-Type: application/octet-stream; name=\"f{i}.bin\"\r\nContent-Disposition: attachment; filename=\"f{i}.bin\"\r\nContent-Transfer-Encoding: base64\r\n\r\nAA==\r\n"
            ));
        }
        content.push_str("--b--\r\n");
        std::fs::write(&path, content).unwrap();
        match load_state(&path).body {
            PreviewBody::Email {
                attachments,
                attachment_total,
                ..
            } => {
                assert_eq!(attachment_total, 105);
                assert_eq!(attachments.len(), ATTACHMENT_MAX + 1);
            }
            _ => panic!("应为邮件预览"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
