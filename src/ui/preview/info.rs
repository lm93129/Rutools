//! 信息卡：非文件结果、文件夹与暂不支持内容预览的格式，只展示类型、路径和打开提示。

use std::path::Path;

use cpui::Ui;

use super::state::{PreviewBody, PreviewState};
use crate::search::finder::FileKind;
use crate::search::launcher::{Hit, Target};
use crate::theme::{Tokens, font_px};

/// 非文件结果的信息卡：只使用已经构建好的 Hit 字段，不做磁盘 I/O。
pub(super) fn for_hit(hit: &Hit) -> PreviewState {
    let mut rows = vec![
        (
            "类型".to_string(),
            hit.tag.as_deref().unwrap_or(hit.group.label()).to_string(),
        ),
        ("来源".to_string(), hit.group.label().to_string()),
    ];
    match &hit.target {
        Target::Bookmark { url, .. } => rows.push(("链接".to_string(), url.clone())),
        Target::File { path, .. } => {
            rows.push(("路径".to_string(), path.to_string_lossy().into_owned()))
        }
        Target::Window { title, .. } => rows.push(("窗口".to_string(), title.clone())),
        Target::Calc { value } => rows.push(("结果".to_string(), value.clone())),
        _ => {}
    }
    rows.push((
        "说明".to_string(),
        "该结果没有文件内容预览；按 Enter 或双击打开。".to_string(),
    ));
    PreviewState {
        title: hit.title.clone(),
        subtitle: hit.subtitle.clone(),
        body: PreviewBody::Info { rows },
    }
}

/// 文件夹的信息卡。
pub(super) fn directory(path: &Path) -> PreviewBody {
    PreviewBody::Info {
        rows: vec![
            ("类型".to_string(), "文件夹".to_string()),
            ("路径".to_string(), path.to_string_lossy().into_owned()),
            (
                "说明".to_string(),
                "文件夹没有内容预览；按 Enter 或双击打开。".to_string(),
            ),
        ],
    }
}

/// 属于图片类型但内置解码器不支持的格式（如 webp / tif / psd）。
pub(super) fn unsupported_image(path: &Path) -> PreviewBody {
    PreviewBody::Info {
        rows: vec![
            ("类型".to_string(), "图片".to_string()),
            ("路径".to_string(), path.to_string_lossy().into_owned()),
            (
                "说明".to_string(),
                "暂不支持该图片格式的内置预览（支持 PNG / JPG / GIF / BMP / ICO）；按 Enter 用默认应用打开。"
                    .to_string(),
            ),
        ],
    }
}

/// 其他不支持内容预览的格式。
pub(super) fn unsupported(kind: Option<FileKind>, path: &Path) -> PreviewBody {
    PreviewBody::Info {
        rows: vec![
            (
                "类型".to_string(),
                kind.map_or("文件", FileKind::label).to_string(),
            ),
            ("路径".to_string(), path.to_string_lossy().into_owned()),
            (
                "说明".to_string(),
                format!(
                    "暂不支持「{}」的内容预览；按 Enter 用默认应用打开。",
                    kind.map_or("该格式", FileKind::label)
                ),
            ),
        ],
    }
}

pub(super) fn render(ui: &mut Ui<'_>, rows: &[(String, String)], t: &Tokens) {
    ui.scroll().w_fill().h_fill().children(|ui| {
        ui.column().w_fill().gap(5).children(|ui| {
            for (key, value) in rows {
                ui.row().w_fill().items_start().gap(6).children(|ui| {
                    ui.text(key.as_str())
                        .w(42.0)
                        .text_size(font_px(9.0))
                        .text_color(t.muted);
                    ui.text(value.as_str())
                        .w_fill()
                        .text_size(font_px(10.0))
                        .text_color(t.text);
                });
            }
        });
    });
}
