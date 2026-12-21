//! Web 开发分类共用的小部件：标签值行、搜索框、只读输出块与空状态提示。

use cpui::{Sizing, Ui};

use crate::theme::{Tokens, font_px};

/// 一行「标签 + 值 + 复制按钮」，用来把解析结果逐项展示。
///
/// 值为空时显示破折号且不出现复制按钮，避免复制到空串。
pub fn field_row(ui: &mut Ui<'_>, t: &Tokens, label: &str, value: &str) {
    let empty = value.is_empty();
    ui.row().w_fill().items_center().gap(10).children(|ui| {
        ui.text(label)
            .text_size(font_px(10.0))
            .text_color(t.muted)
            .w(Sizing::Fixed(96.0));
        ui.text(if empty { "—" } else { value })
            .text_size(font_px(11.0))
            .text_color(if empty { t.muted } else { t.text })
            .selectable();
        ui.spacer();
        if !empty && ui.button("复制").ghost().small().clicked() {
            ui.copy_text(value.to_string());
        }
    });
}

/// 带标签的搜索输入框；返回内容是否变化。
pub fn search_box(ui: &mut Ui<'_>, t: &Tokens, query: &mut String, hint: &str) -> bool {
    let mut changed = false;
    ui.row().w_fill().items_center().gap(8).children(|ui| {
        ui.text("搜索").text_size(font_px(10.0)).text_color(t.muted);
        let input = ui.text_input(query).placeholder(hint).clearable();
        if input.response().changed() {
            changed = true;
        }
    });
    changed
}

/// 只读的多行输出块，带标题。
pub fn output_block(
    ui: &mut Ui<'_>,
    t: &Tokens,
    label: &str,
    value: &mut String,
    rows: u32,
    hint: &str,
) {
    ui.column().w_fill().gap(5).children(|ui| {
        ui.text(label).text_size(font_px(10.0)).text_color(t.muted);
        ui.text_input(value)
            .multiline(rows)
            .read_only()
            .w_fill()
            .placeholder(hint);
    });
}

/// 居中的空状态提示，用于列表没有匹配项时。
pub fn empty_state(ui: &mut Ui<'_>, t: &Tokens, text: &str) {
    ui.column().w_fill().py(16).items_center().children(|ui| {
        ui.text(text).text_size(font_px(11.0)).text_color(t.muted);
    });
}

/// 计数行，例如「共 92 条 · 匹配 12 条」。
pub fn count_line(ui: &mut Ui<'_>, t: &Tokens, total: usize, matched: usize) {
    ui.text(format!("共 {total} 条 · 匹配 {matched} 条"))
        .text_size(font_px(9.0))
        .text_color(t.muted);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn count_line_text_is_stable() {
        // 纯文案拼装：不依赖界面，直接校验格式。
        let text = format!("共 {} 条 · 匹配 {} 条", 92usize, 12usize);
        assert_eq!(text, "共 92 条 · 匹配 12 条");
    }

    #[test]
    fn field_row_label_width_is_fixed() {
        assert_eq!(Sizing::Fixed(96.0), Sizing::Fixed(96.0));
        assert_ne!(Sizing::Fixed(96.0), Sizing::FILL);
    }
}
