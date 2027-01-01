//! 预览弹窗：同窗口遮罩 + 居中面板的模态层，按 `PreviewBody` 分派到各类型的渲染函数。

use cpui::{Key, Place, Ui};

use super::state::{InlinePreview, PreviewBody, PreviewState};
use super::{archive, document, email, font, hex, image, info, markdown, media, pdf, table, text};
use crate::theme::{Tokens, font_px};

/// 预览弹窗：同窗口内遮罩 + 居中面板的模态层。
///
/// CPUI 的 Dialog 宽度固定为 512 且没有设置入口；预览需要更宽的 Markdown / PDF
/// 内容，所以这里用全屏 overlay 自绘面板。点击遮罩（面板之外）或 Esc 时返回 true。
fn preview_panel_width(window_w: f32) -> f32 {
    (window_w - 96.0)
        .clamp(520.0, 760.0)
        .min((window_w - 24.0).max(0.0))
}

fn preview_content_height(window_h: f32) -> f32 {
    (window_h - 150.0).clamp(220.0, 560.0)
}

pub fn render_preview_dialog(ui: &mut Ui<'_>, preview: &mut InlinePreview, t: &Tokens) -> bool {
    if !preview.open {
        return false;
    }
    if ui.take_key(Key::Escape) {
        return true;
    }
    let (window_w, window_h) = ui.window_size();
    // 拆分字段借用：`state` 只读用于绘制，`pdf` 可变用于按可见页请求渲染与淘汰缓存。
    let InlinePreview {
        state,
        loading,
        pdf,
        media,
        ..
    } = preview;
    let state = state.as_ref();
    let title = state
        .map(|state| state.title.clone())
        .unwrap_or_else(|| "文件预览".to_string());
    let kind_label = preview_kind_label(state);
    let panel_w = preview_panel_width(window_w);
    let content_h = preview_content_height(window_h);
    let scrim = t.cpui().scrim;
    let ((), backdrop) = ui
        .overlay(Place::Fill)
        .bg(scrim)
        .children_with_response(|ui| {
            ui.column()
                .w_fill()
                .h_fill()
                .justify_center()
                .items_center()
                .children(|ui| {
                    let border = if t.dark { t.glass_border } else { t.line };
                    let panel = ui
                        .column()
                        .w(panel_w)
                        .p(22.0)
                        .gap(10.0)
                        .bg(t.card)
                        .border(1.0, border)
                        .rounded(t.radius_md);
                    let panel = if t.shadow_enabled {
                        panel.shadow(t.shadow_blur, t.shadow_offset, t.shadow)
                    } else {
                        panel
                    };
                    let _ = panel.children_with_response(|ui| {
                        ui.row().w_fill().items_center().gap(8.0).children(|ui| {
                            ui.text(title.as_str())
                                .w_fill()
                                .text_size(font_px(13.0))
                                .font_semibold()
                                .text_color(t.text)
                                .truncate();
                            ui.text(kind_label)
                                .text_size(font_px(8.5))
                                .text_color(t.muted);
                        });
                        let Some(state) = state else {
                            ui.column()
                                .w_fill()
                                .h(content_h)
                                .justify_center()
                                .items_center()
                                .children(|ui| {
                                    ui.text("没有可预览的内容")
                                        .text_size(font_px(10.0))
                                        .text_color(t.muted);
                                });
                            return;
                        };
                        ui.column().w_fill().h(content_h).gap(6).children(|ui| {
                            ui.text(state.subtitle.as_str())
                                .text_size(font_px(9.0))
                                .text_color(t.muted)
                                .truncate();
                            ui.separator();
                            if *loading {
                                ui.column()
                                    .w_fill()
                                    .h_fill()
                                    .justify_center()
                                    .items_center()
                                    .children(|ui| {
                                        ui.text("正在加载预览…")
                                            .text_size(font_px(10.0))
                                            .text_color(t.muted);
                                    });
                            } else {
                                match &state.body {
                                    PreviewBody::Text { text, truncated } => {
                                        text::render(ui, text, *truncated, t);
                                    }
                                    PreviewBody::Markdown { blocks, truncated } => {
                                        markdown::render(ui, blocks, *truncated, t);
                                    }
                                    PreviewBody::Pdf { pages, page_count } => {
                                        pdf::render(
                                            ui,
                                            pdf,
                                            state.title.as_str(),
                                            pages,
                                            *page_count,
                                            panel_w,
                                            t,
                                        );
                                    }
                                    PreviewBody::Image {
                                        bitmap,
                                        width: original_width,
                                        height: original_height,
                                    } => {
                                        image::render(
                                            ui,
                                            bitmap,
                                            *original_width,
                                            *original_height,
                                            state.title.as_str(),
                                            t,
                                        );
                                    }
                                    PreviewBody::Table {
                                        headers,
                                        rows,
                                        widths,
                                        caption,
                                    } => {
                                        table::render(ui, headers, rows, widths, caption, t);
                                    }
                                    PreviewBody::Email {
                                        headers,
                                        body,
                                        attachments,
                                        attachment_total,
                                        truncated,
                                    } => {
                                        email::render(
                                            ui,
                                            headers,
                                            body,
                                            attachments,
                                            *attachment_total,
                                            *truncated,
                                            t,
                                        );
                                    }
                                    PreviewBody::Font { info, samples } => {
                                        font::render(ui, info, samples, t);
                                    }
                                    PreviewBody::Document {
                                        blocks,
                                        truncated,
                                        notice,
                                    } => {
                                        document::render(ui, blocks, *truncated, notice, t);
                                    }
                                    PreviewBody::Archive {
                                        summary,
                                        rows,
                                        notes,
                                    } => {
                                        archive::render(ui, summary, rows, notes, t);
                                    }
                                    PreviewBody::Hex {
                                        text,
                                        total_size,
                                        shown,
                                    } => {
                                        hex::render(ui, text, *total_size, *shown, t);
                                    }
                                    PreviewBody::Info { rows } => {
                                        info::render(ui, rows, t);
                                    }
                                    PreviewBody::Media { card: _ } => {
                                        media::render(ui, media, state.title.as_str(), panel_w, t);
                                    }
                                    PreviewBody::Message(message) => {
                                        ui.column()
                                            .w_fill()
                                            .h_fill()
                                            .justify_center()
                                            .items_center()
                                            .children(|ui| {
                                                ui.text(message.as_str())
                                                    .text_size(font_px(10.0))
                                                    .text_color(t.text);
                                            });
                                    }
                                }
                            }
                            ui.separator();
                            ui.text("Space 关闭 · ↑↓ 切换 · Enter / 双击打开 · 点击外部关闭")
                                .text_size(font_px(8.5))
                                .text_color(t.muted)
                                .truncate();
                        });
                    });
                });
        });
    backdrop.clicked()
}

fn preview_kind_label(state: Option<&PreviewState>) -> &'static str {
    match state.map(|state| &state.body) {
        Some(PreviewBody::Markdown { .. }) => "Markdown 预览",
        Some(PreviewBody::Pdf { .. }) => "PDF 预览",
        Some(PreviewBody::Text { .. }) => "文本预览",
        Some(PreviewBody::Image { .. }) => "图片预览",
        Some(PreviewBody::Table { .. }) => "表格预览",
        Some(PreviewBody::Email { .. }) => "邮件预览",
        Some(PreviewBody::Font { .. }) => "字体预览",
        Some(PreviewBody::Document { .. }) => "文档预览",
        Some(PreviewBody::Archive { .. }) => "压缩包预览",
        Some(PreviewBody::Hex { .. }) => "十六进制预览",
        Some(PreviewBody::Media { card }) => match card.engine {
            media::Engine::Unsupported => "信息卡",
            _ if card.meta.has_video => "视频预览",
            _ => "音频预览",
        },
        Some(PreviewBody::Info { .. }) => "信息卡",
        _ => "",
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use cpui::{Context, Key, Offscreen, Waker};

    use super::*;
    use crate::search::launcher::{Group, Hit, Target};
    use crate::theme::DEFAULT_THEME;
    use crate::ui::preview::InlinePreview;
    use crate::ui::preview::test_util::{PreviewDialogHarness, sample_file_hit, wait_for_preview};

    #[test]
    fn preview_dialog_opens_and_escape_dismisses_it() {
        let hit = Hit {
            id: "bookmark:dialog".to_string(),
            group: Group::Bookmark,
            glyph: "书".to_string(),
            icon: None,
            title: "Example".to_string(),
            subtitle: "https://example.com".to_string(),
            tag: None,
            target: Target::Bookmark {
                url: "https://example.com".to_string(),
                title: "Example".to_string(),
            },
        };
        let mut preview = InlinePreview::new();
        preview.toggle_hit(&hit, Waker::new(|| {}));
        let mut app = PreviewDialogHarness {
            preview,
            dismissed: false,
        };
        let mut target = Offscreen::new(760.0, 560.0, 1.0).unwrap();
        let mut ctx = Context::new(crate::theme::at(DEFAULT_THEME).tokens.cpui());
        ctx.input.time = Some(Instant::now());
        let _ = ctx.frame(&mut target, &mut app);
        assert!(!app.dismissed);
        ctx.input.push_key(Key::Escape);
        ctx.input.time = Some(Instant::now() + Duration::from_millis(16));
        let _ = ctx.frame(&mut target, &mut app);
        assert!(app.dismissed);
        assert!(!app.preview.is_open());
    }

    #[test]
    fn preview_dialog_click_outside_dismisses_it() {
        let hit = Hit {
            id: "bookmark:outside".to_string(),
            group: Group::Bookmark,
            glyph: "书".to_string(),
            icon: None,
            title: "Example".to_string(),
            subtitle: "https://example.com".to_string(),
            tag: None,
            target: Target::Bookmark {
                url: "https://example.com".to_string(),
                title: "Example".to_string(),
            },
        };
        let mut preview = InlinePreview::new();
        preview.toggle_hit(&hit, Waker::new(|| {}));
        let mut app = PreviewDialogHarness {
            preview,
            dismissed: false,
        };
        let mut target = Offscreen::new(760.0, 560.0, 1.0).unwrap();
        let mut ctx = Context::new(crate::theme::at(DEFAULT_THEME).tokens.cpui());
        ctx.input.time = Some(Instant::now());
        let _ = ctx.frame(&mut target, &mut app);
        ctx.input.pointer = Some((380.0, 280.0));
        ctx.input.pressed = true;
        let _ = ctx.frame(&mut target, &mut app);
        ctx.input.released = true;
        ctx.input.time = Some(Instant::now() + Duration::from_millis(16));
        let _ = ctx.frame(&mut target, &mut app);
        assert!(!app.dismissed, "点击面板内部不应关闭预览");
        ctx.input.pointer = Some((4.0, 4.0));
        ctx.input.pressed = true;
        let _ = ctx.frame(&mut target, &mut app);
        ctx.input.released = true;
        ctx.input.time = Some(Instant::now() + Duration::from_millis(32));
        let _ = ctx.frame(&mut target, &mut app);
        assert!(app.dismissed);
        assert!(!app.preview.is_open());
    }

    #[test]
    fn preview_panel_is_wider_than_old_cpui_dialog() {
        assert_eq!(preview_panel_width(900.0), 760.0);
        assert!(preview_panel_width(760.0) > 512.0);
        assert!(preview_panel_width(400.0) <= 400.0);
        assert!(preview_content_height(600.0) > 420.0);
    }

    #[test]
    fn preview_dialog_renders_hex_and_info_cards() {
        let dir = std::env::temp_dir().join(format!("rt-preview-render-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("folder")).unwrap();
        let binary = dir.join("data.bin");
        std::fs::write(&binary, [0u8, 1, 2, 3, 0xff, 0x41, 0x42]).unwrap();
        for path in [binary, dir.join("folder")] {
            let mut preview = InlinePreview::new();
            preview.toggle_hit(&sample_file_hit(&path), Waker::new(|| {}));
            wait_for_preview(&mut preview);
            let state = preview.state().expect("preview state");
            assert!(matches!(
                state.body,
                PreviewBody::Hex { .. } | PreviewBody::Info { .. }
            ));
            let mut app = PreviewDialogHarness {
                preview,
                dismissed: false,
            };
            let mut target = Offscreen::new(760.0, 560.0, 1.0).unwrap();
            let mut ctx = Context::new(crate::theme::at(DEFAULT_THEME).tokens.cpui());
            ctx.input.time = Some(Instant::now());
            let _ = ctx.frame(&mut target, &mut app);
            assert!(!app.dismissed);
            assert!(app.preview.is_open());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn preview_dialog_renders_new_file_types() {
        use crate::ui::preview::test_util::stored_zip;

        let dir =
            std::env::temp_dir().join(format!("rt-preview-render-new-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut files = Vec::new();
        let csv = dir.join("data.csv");
        std::fs::write(&csv, "名称,数量\n苹果,3\n").unwrap();
        files.push(csv);
        let eml = dir.join("mail.eml");
        std::fs::write(
            &eml,
            "From: a@example.com\r\nSubject: 测试\r\nMIME-Version: 1.0\r\nContent-Type: text/plain; charset=utf-8\r\n\r\n正文\r\n",
        )
        .unwrap();
        files.push(eml);
        let html = dir.join("page.html");
        std::fs::write(&html, "<html><body><h1>标题</h1><p>正文</p></body></html>").unwrap();
        files.push(html);
        let rtf = dir.join("doc.rtf");
        std::fs::write(&rtf, b"{\\rtf1\\ansi Hello \\b world\\b0\\par}").unwrap();
        files.push(rtf);
        let odt = dir.join("doc.odt");
        let xml = r#"<office:document-content xmlns:office="urn:oasis" xmlns:text="urn:text"><office:body><office:text><text:h text:outline-level="1">标题</text:h><text:p>正文</text:p></office:text></office:body></office:document-content>"#;
        stored_zip(
            &odt,
            &[
                ("mimetype", b"application/vnd.oasis.opendocument.text"),
                ("content.xml", xml.as_bytes()),
            ],
        );
        files.push(odt);
        let zip = dir.join("sample.zip");
        stored_zip(
            &zip,
            &[("docs/readme.txt", b"hello"), ("root.txt", b"root")],
        );
        files.push(zip);
        if let Some(windir) = std::env::var_os("WINDIR") {
            let fonts = std::path::Path::new(&windir).join("Fonts");
            if let Some(font) = ["arial.ttf", "segoeui.ttf", "msyh.ttc"]
                .into_iter()
                .map(|name| fonts.join(name))
                .find(|path| path.is_file())
            {
                files.push(font);
            }
        }
        for path in files {
            let mut preview = InlinePreview::new();
            preview.toggle_hit(&sample_file_hit(&path), Waker::new(|| {}));
            wait_for_preview(&mut preview);
            let state = preview.state().expect("preview state");
            assert!(
                matches!(
                    state.body,
                    PreviewBody::Table { .. }
                        | PreviewBody::Email { .. }
                        | PreviewBody::Document { .. }
                        | PreviewBody::Archive { .. }
                        | PreviewBody::Font { .. }
                ),
                "{} 应命中新预览类型",
                path.display()
            );
            let mut app = PreviewDialogHarness {
                preview,
                dismissed: false,
            };
            let mut target = Offscreen::new(760.0, 560.0, 1.0).unwrap();
            let mut ctx = Context::new(crate::theme::at(DEFAULT_THEME).tokens.cpui());
            ctx.input.time = Some(Instant::now());
            let _ = ctx.frame(&mut target, &mut app);
            assert!(!app.dismissed);
            assert!(app.preview.is_open());
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn preview_dialog_renders_media_card() {
        use crate::ui::preview::test_util::write_tone_wav;

        let dir = std::env::temp_dir().join(format!("rt-preview-media-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let wav = dir.join("tone.wav");
        write_tone_wav(&wav, 1);
        let mut preview = InlinePreview::new();
        preview.toggle_hit(&sample_file_hit(&wav), Waker::new(|| {}));
        wait_for_preview(&mut preview);
        let state = preview.state().expect("preview state");
        match &state.body {
            PreviewBody::Media { card } => {
                assert_eq!(card.engine, media::Engine::FilmCraft);
                assert!(!card.meta.has_video);
                assert!(card.meta.duration > 0.8 && card.meta.duration < 1.2);
            }
            _ => panic!("WAV 应走媒体预览"),
        }
        let mut app = PreviewDialogHarness {
            preview,
            dismissed: false,
        };
        let mut target = Offscreen::new(760.0, 560.0, 1.0).unwrap();
        let mut ctx = Context::new(crate::theme::at(DEFAULT_THEME).tokens.cpui());
        ctx.input.time = Some(Instant::now());
        let _ = ctx.frame(&mut target, &mut app);
        let _ = ctx.frame(&mut target, &mut app);
        assert!(!app.dismissed, "媒体预览不应被意外关闭");
        assert!(app.preview.is_open());
        app.preview.close();
        let _ = std::fs::remove_dir_all(&dir);
    }
}
