//! 通用文档预览渲染：复用 Markdown 排版器显示 HTML / RTF / ODF 提取出的文本与结构。

use cpui::Ui;

use super::markdown::{MdBlock, render_blocks};
use crate::theme::{Tokens, font_px};

pub(super) fn render(
    ui: &mut Ui<'_>,
    blocks: &[MdBlock],
    truncated: bool,
    notice: &str,
    t: &Tokens,
) {
    if !notice.is_empty() {
        ui.text(notice).text_size(font_px(9.0)).text_color(t.muted);
    }
    if truncated {
        ui.text("仅显示部分内容")
            .text_size(font_px(9.0))
            .text_color(t.muted);
    }
    ui.scroll().w_fill().h_fill().children(|ui| {
        if blocks.is_empty() {
            ui.text("（没有可显示的文字内容）")
                .text_size(font_px(10.0))
                .text_color(t.muted);
        } else {
            ui.column().w_fill().gap(8.0).children(|ui| {
                render_blocks(ui, blocks, t);
            });
        }
    });
}
