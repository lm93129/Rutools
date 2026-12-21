//! JSON 差异：递归比较两个 JSON，输出新增、删除与修改的路径及旧值/新值。

use cpui::Ui;
use serde_json::Value;

use crate::plugins::Page;
use crate::plugins::web::common::{count_line, empty_state};
use crate::theme::{Tokens, font_px};

/// 差异类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChangeKind {
    Added,
    Removed,
    Changed,
}

impl ChangeKind {
    pub fn label(self) -> &'static str {
        match self {
            ChangeKind::Added => "新增",
            ChangeKind::Removed => "删除",
            ChangeKind::Changed => "修改",
        }
    }

    /// 排序权重：先列出删除与修改，再列新增。
    fn weight(self) -> u8 {
        match self {
            ChangeKind::Removed => 0,
            ChangeKind::Changed => 1,
            ChangeKind::Added => 2,
        }
    }
}

/// 一条差异。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Diff {
    pub kind: ChangeKind,
    /// JSON 路径，例如 `user.tags[0]`。
    pub path: String,
    pub old: String,
    pub new: String,
}

/// 值的紧凑展示：字符串带引号，其它用 JSON 字面量。
pub fn render(value: &Value) -> String {
    match value {
        Value::Null => "null".to_string(),
        Value::String(text) => format!("\"{text}\""),
        other => other.to_string(),
    }
}

/// 路径拼接：对象用 `.key`，数组用 `[index]`。
pub fn join_path(base: &str, key: &str) -> String {
    if base.is_empty() {
        key.to_string()
    } else {
        format!("{base}.{key}")
    }
}

fn join_index(base: &str, index: usize) -> String {
    format!("{base}[{index}]")
}

/// 递归比较。
pub fn diff_values(old: &Value, new: &Value) -> Vec<Diff> {
    let mut out = Vec::new();
    walk(old, new, "", &mut out);
    out.sort_by(|a, b| {
        a.kind
            .weight()
            .cmp(&b.kind.weight())
            .then(a.path.cmp(&b.path))
    });
    out
}

fn walk(old: &Value, new: &Value, path: &str, out: &mut Vec<Diff>) {
    match (old, new) {
        (Value::Object(left), Value::Object(right)) => {
            for (key, value) in left {
                let child = join_path(path, key);
                match right.get(key) {
                    Some(other) => walk(value, other, &child, out),
                    None => out.push(Diff {
                        kind: ChangeKind::Removed,
                        path: child,
                        old: render(value),
                        new: String::new(),
                    }),
                }
            }
            for (key, value) in right {
                if !left.contains_key(key) {
                    out.push(Diff {
                        kind: ChangeKind::Added,
                        path: join_path(path, key),
                        old: String::new(),
                        new: render(value),
                    });
                }
            }
        }
        (Value::Array(left), Value::Array(right)) => {
            let common = left.len().min(right.len());
            for index in 0..common {
                walk(&left[index], &right[index], &join_index(path, index), out);
            }
            for (offset, value) in left[common..].iter().enumerate() {
                out.push(Diff {
                    kind: ChangeKind::Removed,
                    path: join_index(path, common + offset),
                    old: render(value),
                    new: String::new(),
                });
            }
            for (offset, value) in right[common..].iter().enumerate() {
                out.push(Diff {
                    kind: ChangeKind::Added,
                    path: join_index(path, common + offset),
                    old: String::new(),
                    new: render(value),
                });
            }
        }
        _ => {
            if old != new {
                out.push(Diff {
                    kind: ChangeKind::Changed,
                    path: if path.is_empty() {
                        "（根）".to_string()
                    } else {
                        path.to_string()
                    },
                    old: render(old),
                    new: render(new),
                });
            }
        }
    }
}

/// 解析两侧 JSON 文本并比较。
pub fn diff_text(old: &str, new: &str) -> Result<Vec<Diff>, String> {
    let old_value: Value =
        serde_json::from_str(old.trim()).map_err(|err| format!("左侧不是合法 JSON：{err}"))?;
    let new_value: Value =
        serde_json::from_str(new.trim()).map_err(|err| format!("右侧不是合法 JSON：{err}"))?;
    Ok(diff_values(&old_value, &new_value))
}

/// 差异清单的纯文本形式，用于复制。
pub fn report(diffs: &[Diff]) -> String {
    if diffs.is_empty() {
        return "两侧 JSON 完全相同".to_string();
    }
    diffs
        .iter()
        .map(|diff| match diff.kind {
            ChangeKind::Added => format!("+ {} = {}", diff.path, diff.new),
            ChangeKind::Removed => format!("- {} = {}", diff.path, diff.old),
            ChangeKind::Changed => {
                format!("~ {}: {} → {}", diff.path, diff.old, diff.new)
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// JSON 差异页面状态。
pub struct JsonDiffPage {
    left: String,
    right: String,
    diffs: Vec<Diff>,
    error: String,
    copied: bool,
}

impl JsonDiffPage {
    pub fn new() -> Self {
        Self {
            left: String::new(),
            right: String::new(),
            diffs: Vec::new(),
            error: String::new(),
            copied: false,
        }
    }

    fn run(&mut self) {
        self.copied = false;
        if self.left.trim().is_empty() && self.right.trim().is_empty() {
            self.diffs.clear();
            self.error.clear();
            return;
        }
        match diff_text(&self.left, &self.right) {
            Ok(diffs) => {
                self.diffs = diffs;
                self.error.clear();
            }
            Err(message) => {
                self.diffs.clear();
                self.error = message;
            }
        }
    }
}

impl Default for JsonDiffPage {
    fn default() -> Self {
        Self::new()
    }
}

impl Page for JsonDiffPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        ui.column().w_fill().h_fill().gap(8).children(|ui| {
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                if ui.button("填入示例").ghost().small().clicked() {
                    self.left = SAMPLE_LEFT.to_string();
                    self.right = SAMPLE_RIGHT.to_string();
                    self.run();
                    ui.request_repaint();
                }
                if ui.button("清空").ghost().small().clicked() {
                    self.left.clear();
                    self.right.clear();
                    self.diffs.clear();
                    self.error.clear();
                    self.copied = false;
                    ui.request_repaint();
                }
                ui.spacer();
                if ui.button("复制差异").ghost().small().clicked() {
                    ui.copy_text(report(&self.diffs));
                    self.copied = true;
                }
                if self.copied {
                    ui.text("已复制").text_size(font_px(9.0)).text_color(t.link);
                }
            });

            ui.row().w_fill().gap(10).children(|ui| {
                let mut changed = false;
                for (label, hint) in [
                    ("原始 JSON", "粘贴基准 JSON"),
                    ("对比 JSON", "粘贴改动后的 JSON"),
                ] {
                    ui.column().w_fill().gap(5).children(|ui| {
                        ui.text(label).text_size(font_px(10.0)).text_color(t.muted);
                        let value = if label == "原始 JSON" {
                            &mut self.left
                        } else {
                            &mut self.right
                        };
                        if ui
                            .text_input(value)
                            .multiline(9)
                            .mono()
                            .placeholder(hint)
                            .response()
                            .changed()
                        {
                            changed = true;
                        }
                    });
                }
                if changed {
                    self.run();
                }
            });

            if !self.error.is_empty() {
                ui.text(&self.error)
                    .text_size(font_px(10.0))
                    .text_color(t.danger);
            }

            count_line(ui, t, self.diffs.len(), self.diffs.len());
            ui.separator();

            ui.scroll().w_fill().h_fill().children(|ui| {
                if self.diffs.is_empty() {
                    empty_state(
                        ui,
                        t,
                        if self.error.is_empty() {
                            "没有差异，或还没输入两段 JSON"
                        } else {
                            "修正 JSON 后这里会显示差异"
                        },
                    );
                    return;
                }
                ui.column().w_fill().gap(3).children(|ui| {
                    for diff in &self.diffs {
                        let color = match diff.kind {
                            ChangeKind::Added => t.ok,
                            ChangeKind::Removed => t.danger,
                            ChangeKind::Changed => t.primary,
                        };
                        ui.row().w_fill().items_center().gap(8).children(|ui| {
                            ui.text(diff.kind.label())
                                .text_size(font_px(9.0))
                                .text_color(color)
                                .w(cpui::Sizing::Fixed(40.0));
                            ui.text(&diff.path)
                                .text_size(font_px(10.0))
                                .text_color(t.text)
                                .selectable()
                                .w(cpui::Sizing::Fixed(220.0));
                            match diff.kind {
                                ChangeKind::Added => {
                                    ui.text(&diff.new).text_size(font_px(10.0)).text_color(t.ok);
                                }
                                ChangeKind::Removed => {
                                    ui.text(&diff.old)
                                        .text_size(font_px(10.0))
                                        .text_color(t.danger);
                                }
                                ChangeKind::Changed => {
                                    ui.text(&diff.old)
                                        .text_size(font_px(10.0))
                                        .text_color(t.danger);
                                    ui.text("→").text_size(font_px(10.0)).text_color(t.muted);
                                    ui.text(&diff.new).text_size(font_px(10.0)).text_color(t.ok);
                                }
                            }
                        });
                    }
                });
            });
        });
    }
}

const SAMPLE_LEFT: &str = r#"{
  "name": "rutools",
  "version": 1,
  "tags": ["工具", "本地"],
  "nested": { "keep": true, "drop": 1 }
}"#;

const SAMPLE_RIGHT: &str = r#"{
  "name": "rutools",
  "version": 2,
  "tags": ["工具"],
  "nested": { "keep": true, "added": "new" },
  "extra": null
}"#;

pub fn page() -> Box<dyn Page> {
    Box::new(JsonDiffPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn finds_added_removed_and_changed() {
        let diffs = diff_values(
            &json!({ "a": 1, "b": 2, "c": { "d": true } }),
            &json!({ "a": 1, "b": 3, "c": { "d": true }, "e": "x" }),
        );
        assert_eq!(diffs.len(), 2);
        assert_eq!(diffs[0].kind, ChangeKind::Changed);
        assert_eq!(diffs[0].path, "b");
        assert_eq!((diffs[0].old.as_str(), diffs[0].new.as_str()), ("2", "3"));
        assert_eq!(diffs[1].kind, ChangeKind::Added);
        assert_eq!(diffs[1].path, "e");
        assert_eq!(diffs[1].new, "\"x\"");
    }

    #[test]
    fn walks_arrays_by_index() {
        let diffs = diff_values(&json!([1, 2, 3]), &json!([1, 9]));
        assert!(
            diffs
                .iter()
                .any(|d| d.path == "[1]" && d.kind == ChangeKind::Changed)
        );
        assert!(
            diffs
                .iter()
                .any(|d| d.path == "[2]" && d.kind == ChangeKind::Removed)
        );
        let grown = diff_values(&json!([1]), &json!([1, 2]));
        assert_eq!(grown[0].kind, ChangeKind::Added);
        assert_eq!(grown[0].path, "[1]");
    }

    #[test]
    fn identical_documents_have_no_diff() {
        let diffs = diff_values(&json!({ "a": [1, 2] }), &json!({ "a": [1, 2] }));
        assert!(diffs.is_empty());
        assert_eq!(report(&diffs), "两侧 JSON 完全相同");
    }

    #[test]
    fn reports_invalid_json_with_side() {
        assert!(diff_text("{oops", "{}").unwrap_err().contains("左侧"));
        assert!(diff_text("{}", "[1,").unwrap_err().contains("右侧"));
        assert!(diff_text("1", "2").is_ok());
    }

    #[test]
    fn report_uses_leading_markers() {
        let diffs = diff_values(&json!({ "a": 1, "b": 2 }), &json!({ "b": 5, "c": 3 }));
        let text = report(&diffs);
        assert!(text.contains("- a = 1"));
        assert!(text.contains("~ b: 2 → 5"));
        assert!(text.contains("+ c = 3"));
    }
}
