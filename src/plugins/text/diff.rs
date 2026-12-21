//! 文本差异：用 similar 做行级对比，统一视图带行号与 +/-，并统计增删行数。

use cpui::Ui;
use similar::{ChangeTag, TextDiff};

use crate::plugins::Page;
use crate::plugins::kit::note;
use crate::theme::{Tokens, font_px};

/// 行的变化类型。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DiffTag {
    /// 两边相同。
    Equal,
    /// 新增行（只在新文本出现）。
    Insert,
    /// 删除行（只在原文本出现）。
    Delete,
}

/// 统一视图中的一行。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DiffRow {
    pub tag: DiffTag,
    /// 原文本行号（从 1 开始）。
    pub old_no: Option<usize>,
    /// 新文本行号（从 1 开始）。
    pub new_no: Option<usize>,
    /// 行内容（不含换行符）。
    pub text: String,
}

/// 一次对比的结果。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct DiffSummary {
    pub rows: Vec<DiffRow>,
    pub added: usize,
    pub removed: usize,
    pub unchanged: usize,
}

/// 把文本补齐成以换行结尾，避免"最后一行有没有换行"被当成差异。
fn normalize_newline(text: &str) -> String {
    if text.is_empty() || text.ends_with('\n') {
        text.to_string()
    } else {
        format!("{text}\n")
    }
}

/// 比较两段文本，返回统一视图的全部行（含相同行）。
pub fn diff(old: &str, new: &str) -> DiffSummary {
    let old_norm = normalize_newline(old);
    let new_norm = normalize_newline(new);
    let diff = TextDiff::from_lines(&old_norm, &new_norm);
    let mut summary = DiffSummary::default();
    for change in diff.iter_all_changes() {
        let tag = match change.tag() {
            ChangeTag::Equal => DiffTag::Equal,
            ChangeTag::Insert => DiffTag::Insert,
            ChangeTag::Delete => DiffTag::Delete,
        };
        let text = change
            .value()
            .trim_end_matches('\n')
            .trim_end_matches('\r')
            .to_string();
        let old_no = change.old_index().map(|index| index + 1);
        let new_no = change.new_index().map(|index| index + 1);
        match tag {
            DiffTag::Equal => summary.unchanged += 1,
            DiffTag::Insert => summary.added += 1,
            DiffTag::Delete => summary.removed += 1,
        }
        summary.rows.push(DiffRow {
            tag,
            old_no,
            new_no,
            text,
        });
    }
    summary
}

/// 生成可直接复制的统一视图文本：行首 `+` / `-` / 空格，后接原文。
pub fn unified_text(summary: &DiffSummary) -> String {
    let mut out = String::new();
    for row in &summary.rows {
        let prefix = match row.tag {
            DiffTag::Equal => ' ',
            DiffTag::Insert => '+',
            DiffTag::Delete => '-',
        };
        out.push(prefix);
        out.push_str(&row.text);
        out.push('\n');
    }
    out
}

/// 过滤掉相同行，只保留差异所在行。
pub fn only_changes(summary: &DiffSummary) -> Vec<&DiffRow> {
    summary
        .rows
        .iter()
        .filter(|row| row.tag != DiffTag::Equal)
        .collect()
}

/// 页面状态。
pub struct DiffPage {
    old_text: String,
    new_text: String,
    summary: DiffSummary,
    only_diff: bool,
    copied: bool,
}

impl DiffPage {
    /// 新建空页面。
    pub fn new() -> Self {
        Self {
            old_text: String::new(),
            new_text: String::new(),
            summary: DiffSummary::default(),
            only_diff: false,
            copied: false,
        }
    }

    fn refresh(&mut self) {
        self.summary = diff(&self.old_text, &self.new_text);
        self.copied = false;
    }

    fn ui_impl(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        let mut changed = false;
        ui.column().w_fill().h_fill().gap(8).children(|ui| {
            ui.row().w_fill().gap(12).children(|ui| {
                ui.column().w_fill().gap(4).children(|ui| {
                    ui.text("原文").text_size(font_px(10.0)).text_color(t.muted);
                    if ui
                        .text_input(&mut self.old_text)
                        .multiline(6)
                        .w_fill()
                        .placeholder("粘贴改动之前的文本")
                        .response()
                        .changed()
                    {
                        changed = true;
                    }
                });
                ui.column().w_fill().gap(4).children(|ui| {
                    ui.text("新文本")
                        .text_size(font_px(10.0))
                        .text_color(t.muted);
                    if ui
                        .text_input(&mut self.new_text)
                        .multiline(6)
                        .w_fill()
                        .placeholder("粘贴改动之后的文本")
                        .response()
                        .changed()
                    {
                        changed = true;
                    }
                });
            });

            ui.row().w_fill().items_center().gap(12).children(|ui| {
                ui.text(format!(
                    "+{} 新增行　-{} 删除行　{} 行未变",
                    self.summary.added, self.summary.removed, self.summary.unchanged
                ))
                .text_size(font_px(10.0))
                .text_color(t.text);
                if ui.checkbox(&mut self.only_diff, "只看差异").changed() {
                    ui.request_repaint();
                }
                ui.spacer();
                if ui.button("复制统一差异").small().clicked() {
                    ui.copy_text(unified_text(&self.summary));
                    self.copied = true;
                }
                if self.copied {
                    ui.text("已复制").text_size(font_px(9.0)).text_color(t.link);
                }
            });

            if self.old_text.is_empty() && self.new_text.is_empty() {
                note(ui, t, "在两侧各输入一段文本，下面会按行显示差异。");
            } else if self.summary.added == 0
                && self.summary.removed == 0
                && !self.old_text.is_empty()
            {
                note(ui, t, "两段文本完全一致，没有差异。");
            }

            ui.scroll().w_fill().h_fill().children(|ui| {
                ui.column().w_fill().gap(1).children(|ui| {
                    let shown = if self.only_diff {
                        only_changes(&self.summary)
                    } else {
                        self.summary.rows.iter().collect::<Vec<_>>()
                    };
                    for row in shown {
                        let color = match row.tag {
                            DiffTag::Equal => t.muted,
                            DiffTag::Insert => t.ok,
                            DiffTag::Delete => t.danger,
                        };
                        let sign = match row.tag {
                            DiffTag::Equal => "  ",
                            DiffTag::Insert => "+ ",
                            DiffTag::Delete => "- ",
                        };
                        let old_no = row
                            .old_no
                            .map(|n| format!("{n:>4}"))
                            .unwrap_or_else(|| "    ".to_string());
                        let new_no = row
                            .new_no
                            .map(|n| format!("{n:>4}"))
                            .unwrap_or_else(|| "    ".to_string());
                        ui.row().w_fill().gap(6).children(|ui| {
                            ui.text(old_no)
                                .text_size(font_px(9.0))
                                .text_color(t.muted)
                                .mono();
                            ui.text(new_no)
                                .text_size(font_px(9.0))
                                .text_color(t.muted)
                                .mono();
                            ui.text(format!("{}{}", sign, row.text))
                                .text_size(font_px(10.0))
                                .text_color(color)
                                .mono();
                        });
                    }
                });
            });
        });

        if changed {
            self.refresh();
            ui.request_repaint();
        }
    }
}

impl Page for DiffPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        self.ui_impl(ui, t);
    }
}

/// 页面工厂。
pub fn page() -> Box<dyn Page> {
    Box::new(DiffPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn identical_texts_have_no_changes() {
        let summary = diff("a\nb\nc", "a\nb\nc");
        assert_eq!(summary.added, 0);
        assert_eq!(summary.removed, 0);
        assert_eq!(summary.unchanged, 3);
        assert!(summary.rows.iter().all(|row| row.tag == DiffTag::Equal));
    }

    #[test]
    fn counts_added_and_removed_lines() {
        let summary = diff("a\nb\nc", "a\nB\nc\nd");
        assert_eq!(summary.removed, 1);
        assert_eq!(summary.added, 2);
        let insert_row = summary
            .rows
            .iter()
            .find(|row| row.tag == DiffTag::Insert && row.text == "B")
            .expect("插入行 B");
        assert_eq!(insert_row.new_no, Some(2));
        assert_eq!(insert_row.old_no, None);
        let delete_row = summary
            .rows
            .iter()
            .find(|row| row.tag == DiffTag::Delete)
            .expect("删除行");
        assert_eq!(delete_row.old_no, Some(2));
        assert_eq!(delete_row.new_no, None);
    }

    #[test]
    fn empty_sides_are_handled() {
        let summary = diff("", "x\ny");
        assert_eq!(summary.added, 2);
        assert_eq!(summary.removed, 0);
        let summary = diff("", "");
        assert!(summary.rows.is_empty());
    }

    #[test]
    fn unified_text_has_prefixes() {
        let summary = diff("a\nb", "a\nc");
        let text = unified_text(&summary);
        assert!(text.contains("-b"), "{text}");
        assert!(text.contains("+c"), "{text}");
        assert!(text.contains(" a"), "{text}");
    }

    #[test]
    fn only_changes_skips_equal_rows() {
        let summary = diff("a\nb\nc", "a\nX\nc");
        let changes = only_changes(&summary);
        assert_eq!(changes.len(), 2);
        assert!(changes.iter().all(|row| row.tag != DiffTag::Equal));
    }

    #[test]
    fn line_numbers_skip_removed_lines() {
        let summary = diff("a\nb\nc", "a\nc");
        let row = summary
            .rows
            .iter()
            .find(|row| row.tag == DiffTag::Delete)
            .unwrap();
        assert_eq!(row.old_no, Some(2));
        let last = summary.rows.last().unwrap();
        assert_eq!(last.tag, DiffTag::Equal);
        assert_eq!(last.new_no, Some(2));
        assert_eq!(last.old_no, Some(3));
    }
}
