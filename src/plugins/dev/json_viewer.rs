//! JSON 查看器：把 JSON 解析成可折叠的树，显示节点数与每个节点的类型。

use std::collections::BTreeSet;

use cpui::Ui;

use crate::plugins::Page;
use crate::plugins::dev::jsonx::{JsonNode, NodeKind, build, parse};
use crate::plugins::kit::{error, note, stat};
use crate::theme::{Tokens, font_px};

/// 树上展开后的一行：缩进层级 + 键名 + 类型 + 预览值。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Row {
    /// 相对根节点的层级，根是 0。
    pub depth: usize,
    /// 节点路径，同时用作折叠状态的键。
    pub path: String,
    pub label: String,
    pub type_name: &'static str,
    pub preview: String,
    pub expandable: bool,
    pub collapsed: bool,
}

/// 把树摊平成当前可见的行；`collapsed` 里的路径其子节点不展开。
pub fn flatten(root: &JsonNode, collapsed: &BTreeSet<String>) -> Vec<Row> {
    let mut rows = Vec::new();
    walk(root, "$", 0, collapsed, &mut rows);
    rows
}

fn walk(
    node: &JsonNode,
    path: &str,
    depth: usize,
    collapsed: &BTreeSet<String>,
    rows: &mut Vec<Row>,
) {
    let is_collapsed = collapsed.contains(path);
    rows.push(Row {
        depth,
        path: path.to_string(),
        label: node.key.clone().unwrap_or_else(|| "根".to_string()),
        type_name: node.type_name(),
        preview: node.preview(),
        expandable: node.is_container(),
        collapsed: is_collapsed,
    });
    if node.is_container() && !is_collapsed {
        for child in node.children.iter() {
            let child_path = format!("{path}/{}", child.key.clone().unwrap_or_default());
            walk(child, &child_path, depth + 1, collapsed, rows);
        }
    }
}

/// 统计各类型的节点数，返回「对象 2 · 数组 1 · 字符串 3 …」。
pub fn type_summary(root: &JsonNode) -> String {
    let mut objects = 0;
    let mut arrays = 0;
    let mut scalars = 0;
    fn walk(node: &JsonNode, objects: &mut usize, arrays: &mut usize, scalars: &mut usize) {
        match node.kind {
            NodeKind::Object => *objects += 1,
            NodeKind::Array => *arrays += 1,
            _ => *scalars += 1,
        }
        for child in node.children.iter() {
            walk(child, objects, arrays, scalars);
        }
    }
    walk(root, &mut objects, &mut arrays, &mut scalars);
    format!("对象 {objects} · 数组 {arrays} · 标量 {scalars}")
}

/// 收集所有容器路径，供「全部折叠 / 全部展开」使用。
pub fn container_paths(root: &JsonNode) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    fn walk(node: &JsonNode, path: &str, out: &mut BTreeSet<String>) {
        if node.is_container() {
            out.insert(path.to_string());
        }
        for child in node.children.iter() {
            let child_path = format!("{path}/{}", child.key.clone().unwrap_or_default());
            walk(child, &child_path, out);
        }
    }
    walk(root, "$", &mut out);
    out
}

/// 页面状态。
pub struct JsonViewerPage {
    input: String,
    tree: Option<JsonNode>,
    rows: Vec<Row>,
    collapsed: BTreeSet<String>,
    error: String,
    copied: bool,
}

impl JsonViewerPage {
    pub fn new() -> Self {
        Self {
            input: String::new(),
            tree: None,
            rows: Vec::new(),
            collapsed: BTreeSet::new(),
            error: String::new(),
            copied: false,
        }
    }

    /// 重新解析输入并刷新可见行。
    pub fn rebuild(&mut self) {
        self.copied = false;
        if self.input.trim().is_empty() {
            self.tree = None;
            self.rows.clear();
            self.error.clear();
            return;
        }
        match parse(&self.input) {
            Ok(value) => {
                let node = build(&value, None);
                self.rows = flatten(&node, &self.collapsed);
                self.tree = Some(node);
                self.error.clear();
            }
            Err(message) => {
                self.tree = None;
                self.rows.clear();
                self.error = message;
            }
        }
    }

    /// 折叠或展开一个路径，并重算可见行。
    pub fn toggle(&mut self, path: &str) {
        if !self.collapsed.remove(path) {
            self.collapsed.insert(path.to_string());
        }
        if let Some(tree) = &self.tree {
            self.rows = flatten(tree, &self.collapsed);
        }
    }

    /// 全部折叠：只保留根节点下的第一层。
    pub fn collapse_all(&mut self) {
        if let Some(tree) = &self.tree {
            self.collapsed = container_paths(tree);
            self.rows = flatten(tree, &self.collapsed);
        }
    }

    /// 全部展开。
    pub fn expand_all(&mut self) {
        self.collapsed.clear();
        if let Some(tree) = &self.tree {
            self.rows = flatten(tree, &self.collapsed);
        }
    }

    fn ui_impl(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        ui.column().w_fill().h_fill().gap(8).children(|ui| {
            ui.row().w_fill().items_center().gap(6).children(|ui| {
                if ui.button("示例").ghost().small().clicked() {
                    self.input = SAMPLE.to_string();
                    self.rebuild();
                    ui.request_repaint();
                }
                if ui.button("清空").ghost().small().clicked() {
                    self.input.clear();
                    self.rebuild();
                    ui.request_repaint();
                }
                ui.separator();
                if ui.button("全部展开").ghost().small().clicked() {
                    self.expand_all();
                    ui.request_repaint();
                }
                if ui.button("全部折叠").ghost().small().clicked() {
                    self.collapse_all();
                    ui.request_repaint();
                }
                ui.spacer();
                if let Some(tree) = &self.tree {
                    stat(
                        ui,
                        t,
                        &format!(
                            "共 {} 个节点 · 深度 {} · {}",
                            tree.count(),
                            tree.depth(),
                            type_summary(tree)
                        ),
                    );
                }
            });

            ui.row().w_fill().h_fill().gap(10).children(|ui| {
                ui.column().w_fill().h_fill().gap(4).children(|ui| {
                    ui.text("JSON 输入")
                        .text_size(font_px(10.0))
                        .text_color(t.muted);
                    if ui
                        .text_input(&mut self.input)
                        .multiline(10)
                        .mono()
                        .w_fill()
                        .h_fill()
                        .placeholder("粘贴 JSON，右侧会生成可折叠的树")
                        .response()
                        .changed()
                    {
                        self.rebuild();
                    }
                });

                ui.column().w_fill().h_fill().gap(4).children(|ui| {
                    ui.text("结构").text_size(font_px(10.0)).text_color(t.muted);
                    let mut clicked: Option<String> = None;
                    ui.scroll().w_fill().h_fill().children(|ui| {
                        ui.column().w_fill().gap(1).children(|ui| {
                            if self.rows.is_empty() {
                                note(ui, t, "解析成功后会在这里显示可折叠的树。");
                            }
                            for row in self.rows.iter() {
                                let indent = 10.0 * row.depth as f32;
                                ui.row()
                                    .w_fill()
                                    .items_center()
                                    .gap(5)
                                    .px(4)
                                    .py(2)
                                    .rounded(t.radius_sm)
                                    .hover(|s| s.bg(t.hover))
                                    .children(|ui| {
                                        ui.row().w(indent).children(|_| {});
                                        if row.expandable {
                                            let label = if row.collapsed { "+" } else { "-" };
                                            if ui
                                                .button(label)
                                                .ghost()
                                                .small()
                                                .tooltip(if row.collapsed {
                                                    "展开"
                                                } else {
                                                    "折叠"
                                                })
                                                .clicked()
                                            {
                                                clicked = Some(row.path.clone());
                                            }
                                        } else {
                                            ui.text("·")
                                                .text_size(font_px(10.0))
                                                .text_color(t.muted);
                                        }
                                        ui.text(row.label.clone())
                                            .text_size(font_px(11.0))
                                            .mono()
                                            .text_color(t.text);
                                        ui.text(row.type_name)
                                            .text_size(font_px(9.0))
                                            .text_color(t.link);
                                        ui.text(row.preview.clone())
                                            .text_size(font_px(10.0))
                                            .mono()
                                            .text_color(t.muted)
                                            .truncate();
                                    });
                            }
                        });
                    });
                    if let Some(path) = clicked {
                        self.toggle(&path);
                        ui.request_repaint();
                    }
                });
            });

            error(ui, t, &self.error);
            note(
                ui,
                t,
                "点 + 展开、点 - 折叠；预览里的长字符串会截断，完整内容仍在输入框里。",
            );
        });
    }
}

const SAMPLE: &str = r#"{
  "name": "rutools",
  "tags": ["启动器", "本地"],
  "meta": {
    "version": 1,
    "stable": true,
    "note": null
  }
}"#;

impl Default for JsonViewerPage {
    fn default() -> Self {
        Self::new()
    }
}

impl Page for JsonViewerPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        self.ui_impl(ui, t);
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(JsonViewerPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_tree() -> JsonNode {
        build(&parse(SAMPLE).unwrap(), None)
    }

    #[test]
    fn flatten_lists_every_node_when_expanded() {
        let tree = sample_tree();
        let rows = flatten(&tree, &BTreeSet::new());
        assert_eq!(rows.len(), tree.count());
        assert_eq!(rows[0].depth, 0);
        assert_eq!(rows[0].label, "根");
        assert!(rows.iter().any(|r| r.type_name == "空值"));
    }

    #[test]
    fn collapsing_hides_descendants() {
        let tree = sample_tree();
        let mut collapsed = BTreeSet::new();
        collapsed.insert("$/meta".to_string());
        let rows = flatten(&tree, &collapsed);
        assert!(rows.iter().any(|r| r.path == "$/meta"));
        assert!(!rows.iter().any(|r| r.path.starts_with("$/meta/")));
        assert!(rows.len() < tree.count());
    }

    #[test]
    fn summary_counts_types() {
        let tree = sample_tree();
        // 标量：name、tags 的两项、version、stable、note。
        assert_eq!(type_summary(&tree), "对象 2 · 数组 1 · 标量 6");
    }

    #[test]
    fn invalid_input_clears_rows_and_keeps_error() {
        let mut page = JsonViewerPage::new();
        page.input = "{ oops }".to_string();
        page.rebuild();
        assert!(page.rows.is_empty());
        assert!(page.error.contains("第 1 行"));
        page.input = SAMPLE.to_string();
        page.rebuild();
        assert!(page.error.is_empty());
        assert!(!page.rows.is_empty());
    }

    #[test]
    fn toggle_round_trips() {
        let mut page = JsonViewerPage::new();
        page.input = SAMPLE.to_string();
        page.rebuild();
        let before = page.rows.len();
        page.toggle("$/meta");
        assert!(page.rows.len() < before);
        page.toggle("$/meta");
        assert_eq!(page.rows.len(), before);
    }
}
