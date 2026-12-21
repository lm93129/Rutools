//! 加密安全类共用的小组件：字段标签、等宽结果、逐行复制与结果列表。

use cpui::Ui;

use crate::theme::{Tokens, font_px};

/// 小号字段标签。
pub fn label(ui: &mut Ui<'_>, t: &Tokens, text: &str) {
    ui.text(text).text_size(font_px(10.0)).text_color(t.muted);
}

/// 主标题行（小节标题）。
pub fn heading(ui: &mut Ui<'_>, t: &Tokens, text: &str) {
    ui.text(text)
        .text_size(font_px(12.0))
        .font_weight(t.title_weight())
        .letter_spacing(t.title_tracking())
        .text_color(t.text);
}

/// 一行「名称 + 等宽结果 + 复制」；返回本帧是否点了复制。
pub fn copy_row(ui: &mut Ui<'_>, t: &Tokens, name: &str, value: &str) -> bool {
    let mut clicked = false;
    ui.row().w_fill().items_center().gap(10).children(|ui| {
        ui.text(name)
            .text_size(font_px(10.0))
            .text_color(t.muted)
            .w(96.0);
        ui.text(value)
            .text_size(font_px(11.0))
            .mono()
            .selectable()
            .truncate()
            .text_color(t.text)
            .w_fill();
        if ui.button("复制").ghost().small().clicked() {
            ui.copy_text(value.to_string());
            clicked = true;
        }
    });
    clicked
}

/// 「已复制」小提示；`text` 为空时不占位。
pub fn copied_hint(ui: &mut Ui<'_>, t: &Tokens, text: &str) {
    if text.is_empty() {
        return;
    }
    ui.text(text).text_size(font_px(9.0)).text_color(t.link);
}

/// 把字节数组转成小写十六进制。
pub fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push(char::from_digit((byte >> 4) as u32, 16).unwrap_or('0'));
        out.push(char::from_digit((byte & 0x0F) as u32, 16).unwrap_or('0'));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hex_encodes_bytes() {
        assert_eq!(hex(&[]), "");
        assert_eq!(hex(&[0x00, 0x0f, 0xff, 0xa5]), "000fffa5");
    }
}
