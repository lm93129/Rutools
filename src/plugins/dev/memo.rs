//! 可搜索速查表：Git 备忘录与正则备忘录共用这一套数据模型与页面。

use cpui::Ui;

use crate::plugins::Page;
use crate::plugins::kit::{note, stat};
use crate::theme::{Tokens, font_px};

/// 一条速查条目：名称、可直接复制的正文、补充说明。
pub struct MemoEntry {
    pub title: &'static str,
    pub body: &'static str,
    pub hint: &'static str,
}

/// 一组速查条目。
pub struct MemoGroup {
    pub name: &'static str,
    pub entries: &'static [MemoEntry],
}

/// 一份速查表：分组数据 + 搜索框提示 + 底部说明。
pub struct MemoSpec {
    pub groups: &'static [MemoGroup],
    pub search_hint: &'static str,
    pub note: &'static str,
}

/// 条目是否命中关键词。`needle` 必须已经小写化；空关键词视为全部命中。
pub fn hit(entry: &MemoEntry, needle: &str) -> bool {
    if needle.is_empty() {
        return true;
    }
    [entry.title, entry.body, entry.hint]
        .iter()
        .any(|field| field.to_lowercase().contains(needle))
}

/// 按关键词筛选分组；整组都没有命中时该分组不出现。
pub fn filter<'a>(
    groups: &'a [MemoGroup],
    query: &str,
) -> Vec<(&'a MemoGroup, Vec<&'a MemoEntry>)> {
    let needle = query.trim().to_lowercase();
    let mut out = Vec::new();
    for group in groups {
        let hits: Vec<&MemoEntry> = group
            .entries
            .iter()
            .filter(|entry| hit(entry, &needle))
            .collect();
        if !hits.is_empty() {
            out.push((group, hits));
        }
    }
    out
}

/// 速查表页面状态。
pub struct MemoPage {
    spec: &'static MemoSpec,
    query: String,
    /// 刚复制过的条目正文，用于就地显示「已复制」。
    copied: String,
}

impl MemoPage {
    pub fn new(spec: &'static MemoSpec) -> Self {
        Self {
            spec,
            query: String::new(),
            copied: String::new(),
        }
    }

    fn ui_impl(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        let spec = self.spec;
        ui.column().w_fill().h_fill().gap(8).children(|ui| {
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                ui.text_input(&mut self.query)
                    .placeholder(spec.search_hint)
                    .small()
                    .clearable()
                    .w(280);
                if ui.button("清空").ghost().small().clicked() {
                    self.query.clear();
                    self.copied.clear();
                    ui.request_repaint();
                }
                ui.spacer();
            });

            let list = filter(spec.groups, &self.query);
            let total: usize = list.iter().map(|(_, entries)| entries.len()).sum();
            stat(
                ui,
                t,
                &format!("共 {total} 条，点击「复制」把内容放进剪贴板"),
            );

            ui.scroll().w_fill().h_fill().children(|ui| {
                ui.column().w_fill().gap(10).children(|ui| {
                    if list.is_empty() {
                        note(ui, t, "没有匹配的条目，换个关键词试试。");
                    }
                    for (group, entries) in list.iter() {
                        ui.column().w_fill().gap(4).children(|ui| {
                            ui.text(group.name)
                                .text_size(font_px(11.0))
                                .font_weight(t.title_weight())
                                .letter_spacing(t.title_tracking())
                                .text_color(t.link);
                            for entry in entries.iter() {
                                let body = entry.body;
                                let is_copied = self.copied == body;
                                t.card(ui.column().w_fill().p(8).gap(3), t.radius_md)
                                    .children(|ui| {
                                        ui.row().w_fill().items_center().gap(8).children(|ui| {
                                            ui.text(entry.title)
                                                .text_size(font_px(10.0))
                                                .text_color(t.muted);
                                            ui.spacer();
                                            if ui.button("复制").ghost().small().clicked() {
                                                ui.copy_text(body.to_string());
                                                self.copied = body.to_string();
                                                ui.request_repaint();
                                            }
                                            if is_copied {
                                                ui.text("已复制")
                                                    .text_size(font_px(9.0))
                                                    .text_color(t.ok);
                                            }
                                        });
                                        ui.text(body)
                                            .text_size(font_px(11.0))
                                            .mono()
                                            .selectable()
                                            .text_color(t.text);
                                        if !entry.hint.is_empty() {
                                            note(ui, t, entry.hint);
                                        }
                                    });
                            }
                        });
                    }
                });
            });

            if !spec.note.is_empty() {
                note(ui, t, spec.note);
            }
        });
    }

    /// 仅供测试：当前筛选结果条数。
    #[cfg(test)]
    fn visible_count(&self) -> usize {
        filter(self.spec.groups, &self.query)
            .iter()
            .map(|(_, entries)| entries.len())
            .sum()
    }
}

impl Page for MemoPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        self.ui_impl(ui, t);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    static ENTRIES: [MemoEntry; 2] = [
        MemoEntry {
            title: "查看状态",
            body: "git status",
            hint: "工作区改动一览",
        },
        MemoEntry {
            title: "提交",
            body: "git commit -m \"说明\"",
            hint: "把暂存区写入历史",
        },
    ];

    static GROUPS: [MemoGroup; 1] = [MemoGroup {
        name: "基础",
        entries: &ENTRIES,
    }];

    static SPEC: MemoSpec = MemoSpec {
        groups: &GROUPS,
        search_hint: "搜索",
        note: "",
    };

    #[test]
    fn empty_query_keeps_every_entry() {
        let list = filter(&GROUPS, "");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].1.len(), 2);
        assert_eq!(filter(&GROUPS, "   ")[0].1.len(), 2);
    }

    #[test]
    fn query_matches_body_and_is_case_insensitive() {
        let list = filter(&GROUPS, "COMMIT");
        assert_eq!(list.len(), 1);
        assert_eq!(list[0].1.len(), 1);
        assert_eq!(list[0].1[0].body, "git commit -m \"说明\"");
        assert_eq!(filter(&GROUPS, "不存在").len(), 0);
    }

    #[test]
    fn page_filters_live() {
        let mut page = MemoPage::new(&SPEC);
        assert_eq!(page.visible_count(), 2);
        page.query = "status".to_string();
        assert_eq!(page.visible_count(), 1);
        page.query = "zzz".to_string();
        assert_eq!(page.visible_count(), 0);
    }
}
