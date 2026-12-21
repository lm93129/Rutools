//! JSON 解析结果与树形结构的公共部分：查看器、压缩、转 CSV 共用。

use serde_json::Value;

/// 树上一个节点的取值类型。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NodeKind {
    Object,
    Array,
    Str(String),
    Number(String),
    Bool(bool),
    Null,
}

/// 一个 JSON 节点：键名（数组里是下标）、类型、子节点。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct JsonNode {
    pub key: Option<String>,
    pub kind: NodeKind,
    pub children: Vec<JsonNode>,
}

impl JsonNode {
    /// 节点类型的中文名。
    pub fn type_name(&self) -> &'static str {
        match self.kind {
            NodeKind::Object => "对象",
            NodeKind::Array => "数组",
            NodeKind::Str(_) => "字符串",
            NodeKind::Number(_) => "数字",
            NodeKind::Bool(_) => "布尔",
            NodeKind::Null => "空值",
        }
    }

    /// 该节点是否还能展开。
    pub fn is_container(&self) -> bool {
        matches!(self.kind, NodeKind::Object | NodeKind::Array)
    }

    /// 单行预览：容器显示条目数，标量显示截断后的值。
    pub fn preview(&self) -> String {
        match &self.kind {
            NodeKind::Object => format!("{{}} {} 个键", self.children.len()),
            NodeKind::Array => format!("[] {} 项", self.children.len()),
            NodeKind::Str(text) => format!("\"{}\"", truncate(text, 80)),
            NodeKind::Number(text) => text.clone(),
            NodeKind::Bool(value) => value.to_string(),
            NodeKind::Null => "null".to_string(),
        }
    }

    /// 含自身在内的节点总数。
    pub fn count(&self) -> usize {
        1 + self.children.iter().map(JsonNode::count).sum::<usize>()
    }

    /// 子树最大深度，标量为 1。
    pub fn depth(&self) -> usize {
        1 + self.children.iter().map(JsonNode::depth).max().unwrap_or(0)
    }
}

/// 超过 `max` 个字符就截断并补省略号（按字符而非字节）。
pub fn truncate(text: &str, max: usize) -> String {
    let mut out: String = text.chars().take(max).collect();
    if text.chars().count() > max {
        out.push('…');
    }
    out
}

/// 把 serde_json 的值转成树；`key` 是它在父节点里的名字或下标。
pub fn build(value: &Value, key: Option<String>) -> JsonNode {
    let (kind, children) = match value {
        Value::Object(map) => (
            NodeKind::Object,
            map.iter()
                .map(|(k, v)| build(v, Some(k.clone())))
                .collect::<Vec<_>>(),
        ),
        Value::Array(items) => (
            NodeKind::Array,
            items
                .iter()
                .enumerate()
                .map(|(i, v)| build(v, Some(format!("[{i}]"))))
                .collect::<Vec<_>>(),
        ),
        Value::String(text) => (NodeKind::Str(text.clone()), Vec::new()),
        Value::Number(number) => (NodeKind::Number(number.to_string()), Vec::new()),
        Value::Bool(value) => (NodeKind::Bool(*value), Vec::new()),
        Value::Null => (NodeKind::Null, Vec::new()),
    };
    JsonNode {
        key,
        kind,
        children,
    }
}

/// 解析 JSON 文本；失败时把行号列号翻译成中文提示。
pub fn parse(text: &str) -> Result<Value, String> {
    if text.trim().is_empty() {
        return Err("还没有内容，先粘贴一段 JSON".to_string());
    }
    serde_json::from_str::<Value>(text).map_err(|error| {
        format!(
            "JSON 解析失败：第 {} 行第 {} 列，{}",
            error.line(),
            error.column(),
            error
        )
    })
}

/// 把标量值渲染成 CSV 单元格文本；容器再序列化回紧凑 JSON。
pub fn cell_text(value: &Value) -> String {
    match value {
        Value::Null => String::new(),
        Value::Bool(v) => v.to_string(),
        Value::Number(v) => v.to_string(),
        Value::String(v) => v.clone(),
        other => other.to_string(),
    }
}

/// 压缩后的 JSON 文本与原始文本的对比。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MinifyReport {
    pub output: String,
    pub original_bytes: usize,
    pub output_bytes: usize,
}

impl MinifyReport {
    /// 省下的比例（0–1）；原文为空时按 0 处理。
    pub fn saved_ratio(&self) -> f32 {
        if self.original_bytes == 0 {
            return 0.0;
        }
        let saved = self.original_bytes.saturating_sub(self.output_bytes);
        saved as f32 / self.original_bytes as f32
    }

    /// 给界面用的一行统计。
    pub fn summary(&self) -> String {
        format!(
            "原始 {} 字节 → 压缩后 {} 字节，节省 {:.1}%",
            self.original_bytes,
            self.output_bytes,
            self.saved_ratio() * 100.0
        )
    }
}

/// 解析并压缩 JSON；非法输入返回带位置的错误。
pub fn minify(text: &str) -> Result<MinifyReport, String> {
    let value = parse(text)?;
    let output = serde_json::to_string(&value).map_err(|error| format!("压缩失败：{error}"))?;
    Ok(MinifyReport {
        original_bytes: text.len(),
        output_bytes: output.len(),
        output,
    })
}

/// 解析并美化 JSON（两空格缩进）；非法输入返回带位置的错误。
pub fn prettify(text: &str) -> Result<String, String> {
    let value = parse(text)?;
    serde_json::to_string_pretty(&value).map_err(|error| format!("格式化失败：{error}"))
}

/// CSV 分隔符。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Delimiter {
    Comma,
    Semicolon,
    Tab,
}

impl Delimiter {
    pub fn char(self) -> char {
        match self {
            Delimiter::Comma => ',',
            Delimiter::Semicolon => ';',
            Delimiter::Tab => '\t',
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Delimiter::Comma => "逗号",
            Delimiter::Semicolon => "分号",
            Delimiter::Tab => "制表符",
        }
    }
}

/// 按 RFC 4180 转义一个单元格：含分隔符、引号或换行时整体加引号，内部引号翻倍。
pub fn escape_cell(text: &str, delimiter: char) -> String {
    let needs_quote = text.contains(delimiter)
        || text.contains('"')
        || text.contains('\n')
        || text.contains('\r');
    if needs_quote {
        format!("\"{}\"", text.replace('"', "\"\""))
    } else {
        text.to_string()
    }
}

/// 把 JSON 对象数组转成 CSV。
pub fn to_csv(value: &Value, delimiter: char) -> Result<String, String> {
    let Value::Array(items) = value else {
        return Err(match value {
            Value::Object(_) => {
                "顶层是对象而不是数组：请传入 [{...}, {...}] 形式的对象数组".to_string()
            }
            _ => "顶层必须是对象数组，例如 [{\"a\":1}]；单个值无法转成表格".to_string(),
        });
    };
    if items.is_empty() {
        return Err("数组是空的，没有可以转成表格的行".to_string());
    }
    let mut headers: Vec<String> = Vec::new();
    for item in items {
        let Value::Object(map) = item else {
            return Err("数组里有非对象的元素，无法确定列；请先保证每一项都是 {...}".to_string());
        };
        for key in map.keys() {
            if !headers.iter().any(|h| h == key) {
                headers.push(key.clone());
            }
        }
    }
    let mut out = String::new();
    out.push_str(
        &headers
            .iter()
            .map(|h| escape_cell(h, delimiter))
            .collect::<Vec<_>>()
            .join(&delimiter.to_string()),
    );
    out.push('\n');
    for item in items {
        let Value::Object(map) = item else {
            continue;
        };
        let row: Vec<String> = headers
            .iter()
            .map(|h| {
                let text = map.get(h).map(cell_text).unwrap_or_default();
                escape_cell(&text, delimiter)
            })
            .collect();
        out.push_str(&row.join(&delimiter.to_string()));
        out.push('\n');
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn builds_tree_with_keys_and_counts() {
        let value = parse(r#"{"a":1,"b":[true,null]}"#).unwrap();
        let node = build(&value, None);
        assert_eq!(node.kind, NodeKind::Object);
        assert_eq!(node.children.len(), 2);
        assert_eq!(node.count(), 5);
        assert_eq!(node.depth(), 3);
        assert_eq!(node.children[1].children[0].key.as_deref(), Some("[0]"));
    }

    #[test]
    fn reports_position_for_bad_input() {
        let err = parse("{\n  \"a\": 1,\n}").unwrap_err();
        assert!(err.contains("第 3 行"), "实际提示：{err}");
        assert!(parse("   ").unwrap_err().contains("还没有内容"));
        assert!(parse("nope").is_err());
    }

    #[test]
    fn truncates_by_characters() {
        assert_eq!(truncate("abcdef", 3), "abc…");
        assert_eq!(truncate("abc", 3), "abc");
        assert_eq!(truncate("中文内容", 2), "中文…");
    }

    #[test]
    fn cell_text_encodes_containers() {
        let value = parse(r#"{"x":[1,2]}"#).unwrap();
        assert_eq!(cell_text(&value["x"]), "[1,2]");
        assert_eq!(cell_text(&Value::Null), "");
        assert_eq!(cell_text(&Value::Bool(true)), "true");
    }

    #[test]
    fn minify_reports_byte_savings() {
        let report = minify("{\n  \"a\": 1,\n  \"b\": 2\n}").unwrap();
        assert_eq!(report.output, r#"{"a":1,"b":2}"#);
        assert!(report.output_bytes < report.original_bytes);
        // 22 字节压到 13 字节，约省 40%。
        assert!(report.saved_ratio() > 0.3);
        assert!(report.summary().contains("节省"));
    }

    #[test]
    fn minify_rejects_invalid_json() {
        assert!(minify("{").is_err());
        assert_eq!(
            MinifyReport {
                output: String::new(),
                original_bytes: 0,
                output_bytes: 0,
            }
            .saved_ratio(),
            0.0
        );
    }

    #[test]
    fn csv_uses_union_of_keys() {
        let value = parse(r#"[{"a":1,"b":2},{"b":3,"c":4}]"#).unwrap();
        let csv = to_csv(&value, ',').unwrap();
        let lines: Vec<&str> = csv.lines().collect();
        assert_eq!(lines[0], "a,b,c");
        assert_eq!(lines[1], "1,2,");
        assert_eq!(lines[2], ",3,4");
    }

    #[test]
    fn csv_escapes_quotes_and_delimiters() {
        let value = parse(r#"[{"t":"a,b","q":"he said \"hi\""}]"#).unwrap();
        let csv = to_csv(&value, ',').unwrap();
        assert!(csv.contains("\"a,b\""));
        assert!(csv.contains("\"he said \"\"hi\"\"\""));
        let semi = to_csv(&parse(r#"[{"t":"a;b"}]"#).unwrap(), ';').unwrap();
        assert!(semi.contains("\"a;b\""));
    }

    #[test]
    fn csv_rejects_non_object_arrays() {
        assert!(to_csv(&parse(r#"{"a":1}"#).unwrap(), ',').is_err());
        assert!(to_csv(&parse("[]").unwrap(), ',').is_err());
        assert!(to_csv(&parse("[1,2]").unwrap(), ',').is_err());
    }
}
