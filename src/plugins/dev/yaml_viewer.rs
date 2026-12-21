//! YAML 查看器：serde_yaml 解析成可折叠的树，解析错误带行列号。

use std::collections::BTreeSet;

use cpui::Ui;

use crate::plugins::Page;
use crate::plugins::dev::json_viewer::{Row, container_paths, flatten, type_summary};
use crate::plugins::dev::jsonx::{JsonNode, NodeKind};
use crate::plugins::kit::{error, note, stat};
use crate::theme::{Tokens, font_px};

/// 把 serde_yaml 的值转成查看器共用的树节点。
pub fn to_node(value: &serde_yaml::Value, key: Option<String>) -> JsonNode {
    let (kind, children) = match value {
        serde_yaml::Value::Null => (NodeKind::Null, Vec::new()),
        serde_yaml::Value::Bool(flag) => (NodeKind::Bool(*flag), Vec::new()),
        serde_yaml::Value::Number(number) => (NodeKind::Number(number.to_string()), Vec::new()),
        serde_yaml::Value::String(text) => (NodeKind::Str(text.clone()), Vec::new()),
        serde_yaml::Value::Sequence(items) => (
            NodeKind::Array,
            items
                .iter()
                .enumerate()
                .map(|(i, item)| to_node(item, Some(format!("[{i}]"))))
                .collect(),
        ),
        serde_yaml::Value::Mapping(map) => {
            let mut children = Vec::new();
            for (k, v) in map {
                children.push(to_node(v, Some(key_text(k))));
            }
            (NodeKind::Object, children)
        }
        serde_yaml::Value::Tagged(tagged) => {
            let node = to_node(&tagged.value, key);
            return node_apply_tag(node, &tagged.tag.to_string());
        }
    };
    JsonNode {
        key,
        kind,
        children,
    }
}

/// 给 Tagged 节点补一个可见的提示：把值转成字符串节点时原样保留标签。
fn node_apply_tag(node: JsonNode, tag: &str) -> JsonNode {
    if let NodeKind::Str(text) = &node.kind {
        return JsonNode {
            key: node.key,
            kind: NodeKind::Str(format!("{tag} {text}")),
            children: node.children,
        };
    }
    node
}

/// YAML 的键可能是数字或布尔，统一显示成文本。
pub fn key_text(key: &serde_yaml::Value) -> String {
    match key {
        serde_yaml::Value::String(text) => text.clone(),
        other => serde_yaml::to_string(other)
            .unwrap_or_default()
            .trim()
            .to_string(),
    }
}

/// 解析 YAML 文本并转成树；错误带行列号。
pub fn parse_yaml(input: &str) -> Result<JsonNode, String> {
    if input.trim().is_empty() {
        return Err("还没有内容，先粘贴一段 YAML".to_string());
    }
    let value: serde_yaml::Value =
        serde_yaml::from_str(input).map_err(|error| match error.location() {
            Some(location) => format!(
                "YAML 解析失败：第 {} 行第 {} 列，{error}",
                location.line(),
                location.column()
            ),
            None => format!("YAML 解析失败：{error}"),
        })?;
    Ok(to_node(&value, None))
}

const SAMPLE: &str =
    "name: rutools\nversion: 2\ntags:\n  - 启动器\n  - 本地\nmeta:\n  stable: true\n  note: ~\n";

/// 页面状态。
pub struct YamlViewerPage {
    input: String,
    tree: Option<JsonNode>,
    rows: Vec<Row>,
    collapsed: BTreeSet<String>,
    error: String,
}

impl YamlViewerPage {
    pub fn new() -> Self {
        Self {
            input: String::new(),
            tree: None,
            rows: Vec::new(),
            collapsed: BTreeSet::new(),
            error: String::new(),
        }
    }

    /// 重新解析并刷新可见行。
    pub fn rebuild(&mut self) {
        if self.input.trim().is_empty() {
            self.tree = None;
            self.rows.clear();
            self.error.clear();
            return;
        }
        match parse_yaml(&self.input) {
            Ok(node) => {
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

    /// 折叠或展开一个路径。
    pub fn toggle(&mut self, path: &str) {
        if !self.collapsed.remove(path) {
            self.collapsed.insert(path.to_string());
        }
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
                if ui.button("全部展开").ghost().small().clicked() {
                    self.collapsed.clear();
                    self.rebuild();
                    ui.request_repaint();
                }
                if ui.button("全部折叠").ghost().small().clicked() {
                    if let Some(tree) = &self.tree {
                        self.collapsed = container_paths(tree);
                        self.rows = flatten(tree, &self.collapsed);
                    }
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
                    ui.text("YAML 输入")
                        .text_size(font_px(10.0))
                        .text_color(t.muted);
                    if ui
                        .text_input(&mut self.input)
                        .multiline(10)
                        .mono()
                        .w_fill()
                        .h_fill()
                        .placeholder("粘贴 YAML，右侧会生成可折叠的树")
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
                                            if ui.button(label).ghost().small().clicked() {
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
                "锚点与别名会按展开后的实际内容显示；多个 YAML 文档只取第一个。",
            );
        });
    }
}

impl Default for YamlViewerPage {
    fn default() -> Self {
        Self::new()
    }
}

impl Page for YamlViewerPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        self.ui_impl(ui, t);
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(YamlViewerPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_nested_yaml_into_tree() {
        let node = parse_yaml(SAMPLE).unwrap();
        assert_eq!(node.kind, NodeKind::Object);
        assert_eq!(node.children.len(), 4);
        let tags = node
            .children
            .iter()
            .find(|c| c.key.as_deref() == Some("tags"));
        assert!(tags.is_some());
        assert_eq!(tags.unwrap().kind, NodeKind::Array);
    }

    #[test]
    fn error_carries_line_and_column() {
        let err = parse_yaml("a: 1\nb: [1, 2\nc: 3").unwrap_err();
        assert!(err.contains("第 "), "{err}");
        assert!(err.contains("行") && err.contains("列"), "{err}");
        assert!(parse_yaml("  ").unwrap_err().contains("还没有内容"));
    }

    #[test]
    fn flatten_and_toggle_work_on_yaml_tree() {
        let mut page = YamlViewerPage::new();
        page.input = SAMPLE.to_string();
        page.rebuild();
        assert!(page.error.is_empty());
        let before = page.rows.len();
        page.toggle("$/meta");
        assert!(page.rows.len() < before);
        page.toggle("$/meta");
        assert_eq!(page.rows.len(), before);
    }

    #[test]
    fn non_string_keys_are_shown_as_text() {
        let node = parse_yaml("1: one\ntrue: yes").unwrap();
        let keys: Vec<&str> = node
            .children
            .iter()
            .filter_map(|c| c.key.as_deref())
            .collect();
        assert_eq!(keys, vec!["1", "true"]);
    }
}
