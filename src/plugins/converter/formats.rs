//! 结构化数据格式互转：YAML / JSON / TOML / XML 两两转换的共享解析器与薄页面。
//!
//! XML 与 JSON 的映射约定写在页脚：属性用 `@name`、文本用 `#text`、同名重复子元素成数组。

use quick_xml::Reader;
use quick_xml::events::Event;
use serde_json::{Map, Value};

use crate::plugins::Page;
use crate::plugins::kit::{TransformMode, TransformPage, TransformSpec};

// ── 通用错误定位 ──

/// 把字节偏移换成 1 起的行列号，越界或落在多字节中间时向前退到合法边界。
pub fn line_col(input: &str, offset: usize) -> (usize, usize) {
    let mut end = offset.min(input.len());
    while end > 0 && !input.is_char_boundary(end) {
        end -= 1;
    }
    let head = &input[..end];
    let line = head.matches('\n').count() + 1;
    let column = match head.rfind('\n') {
        Some(index) => head[index + 1..].chars().count() + 1,
        None => head.chars().count() + 1,
    };
    (line, column)
}

/// 统一的行列提示前缀。
fn at_position(input: &str, offset: usize) -> String {
    let (line, column) = line_col(input, offset);
    format!("第 {line} 行第 {column} 列")
}

// ── YAML ──

/// 解析 YAML 文本。
pub fn parse_yaml(input: &str) -> Result<serde_yaml::Value, String> {
    serde_yaml::from_str(input).map_err(|err| match err.location() {
        Some(location) => format!(
            "YAML 解析失败（第 {} 行第 {} 列）：{}",
            location.line(),
            location.column(),
            trim_reason(&err.to_string())
        ),
        None => format!("YAML 解析失败：{}", trim_reason(&err.to_string())),
    })
}

/// 去掉 serde 错误里重复的位置前缀，只留原因。
fn trim_reason(message: &str) -> String {
    message
        .lines()
        .map(|line| line.trim())
        .filter(|line| !line.is_empty() && !line.starts_with("at line") && !line.starts_with("in "))
        .collect::<Vec<_>>()
        .join("；")
}

/// YAML 值转 JSON 值；映射键必须是字符串，NaN/Infinity 无法表示。
pub fn yaml_to_json_value(value: &serde_yaml::Value) -> Result<Value, String> {
    Ok(match value {
        serde_yaml::Value::Null => Value::Null,
        serde_yaml::Value::Bool(flag) => Value::Bool(*flag),
        serde_yaml::Value::Number(number) => {
            if let Some(int) = number.as_i64() {
                Value::Number(int.into())
            } else if let Some(uint) = number.as_u64() {
                Value::Number(uint.into())
            } else {
                let float = number.as_f64().unwrap_or(0.0);
                Value::Number(
                    serde_json::Number::from_f64(float).ok_or_else(|| {
                        "YAML 里的 NaN / Infinity 在 JSON 中没有对应值".to_string()
                    })?,
                )
            }
        }
        serde_yaml::Value::String(text) => Value::String(text.clone()),
        serde_yaml::Value::Sequence(items) => Value::Array(
            items
                .iter()
                .map(yaml_to_json_value)
                .collect::<Result<Vec<_>, _>>()?,
        ),
        serde_yaml::Value::Mapping(mapping) => {
            let mut object = Map::new();
            for (key, item) in mapping {
                let name = match key {
                    serde_yaml::Value::String(text) => text.clone(),
                    serde_yaml::Value::Bool(flag) => flag.to_string(),
                    serde_yaml::Value::Number(number) => number.to_string(),
                    _ => {
                        return Err("YAML 的映射键只能是字符串、布尔或数字，嵌套键无法转成 JSON"
                            .to_string());
                    }
                };
                object.insert(name, yaml_to_json_value(item)?);
            }
            Value::Object(object)
        }
        serde_yaml::Value::Tagged(tagged) => yaml_to_json_value(&tagged.value)?,
    })
}

// ── TOML ──

/// 解析 TOML 文档。
pub fn parse_toml(input: &str) -> Result<toml::Value, String> {
    toml::from_str::<toml::Value>(input).map_err(|err| match err.span() {
        Some(span) => format!(
            "TOML 解析失败（{}）：{}",
            at_position(input, span.start),
            err.message()
        ),
        None => format!("TOML 解析失败：{}", err.message()),
    })
}

/// TOML 值转 JSON 值；日期时间按 RFC 3339 字符串输出。
pub fn toml_to_json_value(value: &toml::Value) -> Result<Value, String> {
    Ok(match value {
        toml::Value::String(text) => Value::String(text.clone()),
        toml::Value::Integer(int) => Value::Number((*int).into()),
        toml::Value::Float(float) => Value::Number(
            serde_json::Number::from_f64(*float)
                .ok_or_else(|| "TOML 里的 NaN / inf 在 JSON 中没有对应值".to_string())?,
        ),
        toml::Value::Boolean(flag) => Value::Bool(*flag),
        toml::Value::Datetime(stamp) => Value::String(stamp.to_string()),
        toml::Value::Array(items) => Value::Array(
            items
                .iter()
                .map(toml_to_json_value)
                .collect::<Result<Vec<_>, _>>()?,
        ),
        toml::Value::Table(table) => {
            let mut object = Map::new();
            for (key, item) in table {
                object.insert(key.clone(), toml_to_json_value(item)?);
            }
            Value::Object(object)
        }
    })
}

/// JSON 值转 TOML 值；TOML 没有 null，遇到就带上路径报错。
pub fn json_to_toml_value(value: &Value, path: &str) -> Result<toml::Value, String> {
    Ok(match value {
        Value::Null => {
            return Err(format!(
                "TOML 没有 null，路径 {} 需要先删掉或改成空字符串",
                if path.is_empty() { "（根）" } else { path }
            ));
        }
        Value::Bool(flag) => toml::Value::Boolean(*flag),
        Value::Number(number) => {
            if let Some(int) = number.as_i64() {
                toml::Value::Integer(int)
            } else if let Some(uint) = number.as_u64() {
                toml::Value::Integer(uint as i64)
            } else {
                toml::Value::Float(number.as_f64().unwrap_or(0.0))
            }
        }
        Value::String(text) => toml::Value::String(text.clone()),
        Value::Array(items) => toml::Value::Array(
            items
                .iter()
                .enumerate()
                .map(|(index, item)| json_to_toml_value(item, &format!("{path}[{index}]")))
                .collect::<Result<Vec<_>, _>>()?,
        ),
        Value::Object(object) => {
            let mut table = toml::map::Map::new();
            for (key, item) in object {
                let child = if path.is_empty() {
                    key.clone()
                } else {
                    format!("{path}.{key}")
                };
                table.insert(key.clone(), json_to_toml_value(item, &child)?);
            }
            toml::Value::Table(table)
        }
    })
}

/// 顶层必须是对象（TOML 表）；标量与数组给出明确提示。
pub fn ensure_toml_table(value: &Value) -> Result<(), String> {
    match value {
        Value::Object(_) => Ok(()),
        Value::Array(_) => Err(
            "TOML 顶层必须是表（键值对）；当前是数组，请包一层 { \"items\": [...] }".to_string(),
        ),
        Value::Null => Err("TOML 顶层必须是表（键值对）；当前是 null".to_string()),
        Value::Bool(_) => Err("TOML 顶层必须是表（键值对）；当前是布尔值".to_string()),
        Value::Number(_) => Err("TOML 顶层必须是表（键值对）；当前是数字".to_string()),
        Value::String(_) => Err("TOML 顶层必须是表（键值对）；当前是字符串".to_string()),
    }
}

// ── JSON ──

/// 解析 JSON，错误带行列。
pub fn parse_json(input: &str) -> Result<Value, String> {
    serde_json::from_str(input).map_err(|err| {
        format!(
            "JSON 解析失败（第 {} 行第 {} 列）：{}",
            err.line(),
            err.column(),
            err
        )
    })
}

// ── XML ──

/// 解析出来的 XML 元素。
#[derive(Debug, Clone)]
pub struct XmlNode {
    pub name: String,
    pub attrs: Vec<(String, String)>,
    pub children: Vec<XmlNode>,
    pub text: String,
}

/// 解析 XML 文档，返回根元素。
pub fn parse_xml(input: &str) -> Result<XmlNode, String> {
    let mut reader = Reader::from_str(input);
    reader.config_mut().trim_text(true);
    let mut stack: Vec<XmlNode> = Vec::new();
    let mut root: Option<XmlNode> = None;
    loop {
        match reader.read_event() {
            Ok(Event::Start(start)) => {
                stack.push(build_node(&reader, &start)?);
            }
            Ok(Event::Empty(start)) => {
                let node = build_node(&reader, &start)?;
                attach(&mut stack, &mut root, node)?;
            }
            Ok(Event::End(_)) => {
                let Some(node) = stack.pop() else {
                    return Err(format!(
                        "XML 结构错误：{} 处出现了多余的结束标签",
                        at_position(input, reader.error_position() as usize)
                    ));
                };
                attach(&mut stack, &mut root, node)?;
            }
            Ok(Event::Text(text)) => {
                if let Some(top) = stack.last_mut() {
                    let value = text.unescape().map_err(|err| {
                        format!(
                            "XML 文本转义解析失败（{}）：{err}",
                            at_position(input, reader.error_position() as usize)
                        )
                    })?;
                    top.text.push_str(&value);
                }
            }
            Ok(Event::CData(data)) => {
                if let Some(top) = stack.last_mut() {
                    top.text.push_str(&String::from_utf8_lossy(&data));
                }
            }
            Ok(Event::Eof) => break,
            Ok(_) => {}
            Err(err) => {
                return Err(format!(
                    "XML 解析失败（{}）：{err}",
                    at_position(input, reader.error_position() as usize)
                ));
            }
        }
    }
    if !stack.is_empty() {
        return Err(format!(
            "XML 结构错误：元素「{}」没有闭合",
            stack.last().map(|n| n.name.as_str()).unwrap_or("")
        ));
    }
    root.ok_or_else(|| "XML 里没有找到任何元素".to_string())
}

fn build_node(
    reader: &Reader<&[u8]>,
    start: &quick_xml::events::BytesStart<'_>,
) -> Result<XmlNode, String> {
    let mut node = XmlNode {
        name: String::from_utf8_lossy(start.name().as_ref()).to_string(),
        attrs: Vec::new(),
        children: Vec::new(),
        text: String::new(),
    };
    for attr in start.attributes() {
        let attr = attr.map_err(|err| {
            format!(
                "XML 属性解析失败（字节位置 {}）：{err}",
                reader.error_position()
            )
        })?;
        let key = String::from_utf8_lossy(attr.key.as_ref()).to_string();
        let value = attr
            .unescape_value()
            .map_err(|err| format!("XML 属性「{key}」的转义解析失败：{err}"))?
            .to_string();
        node.attrs.push((key, value));
    }
    Ok(node)
}

fn attach(stack: &mut [XmlNode], root: &mut Option<XmlNode>, node: XmlNode) -> Result<(), String> {
    match stack.last_mut() {
        Some(parent) => {
            parent.children.push(node);
            Ok(())
        }
        None => {
            if root.is_some() {
                return Err("XML 只能有一个根元素".to_string());
            }
            *root = Some(node);
            Ok(())
        }
    }
}

/// 元素转 JSON：属性 `@x`、文本 `#text`、同名子元素成数组。
pub fn xml_node_to_json(node: &XmlNode) -> Value {
    let text = node.text.trim();
    if node.attrs.is_empty() && node.children.is_empty() {
        return if text.is_empty() {
            Value::Object(Map::new())
        } else {
            Value::String(text.to_string())
        };
    }
    let mut object = Map::new();
    for (key, value) in &node.attrs {
        object.insert(format!("@{key}"), Value::String(value.clone()));
    }
    if !text.is_empty() {
        object.insert("#text".to_string(), Value::String(text.to_string()));
    }
    let mut order: Vec<String> = Vec::new();
    let mut groups: Vec<(String, Vec<Value>)> = Vec::new();
    for child in &node.children {
        let value = xml_node_to_json(child);
        match groups.iter_mut().find(|(name, _)| *name == child.name) {
            Some((_, items)) => items.push(value),
            None => {
                order.push(child.name.clone());
                groups.push((child.name.clone(), vec![value]));
            }
        }
    }
    for name in order {
        if let Some(index) = groups.iter().position(|(key, _)| *key == name) {
            let (key, mut items) = groups.remove(index);
            let value = if items.len() == 1 {
                items.remove(0)
            } else {
                Value::Array(items)
            };
            object.insert(key, value);
        }
    }
    Value::Object(object)
}

/// XML 转 JSON 文本；顶层包一层根元素名。
pub fn xml_to_json(input: &str) -> Result<String, String> {
    let root = parse_xml(input)?;
    let mut object = Map::new();
    object.insert(root.name.clone(), xml_node_to_json(&root));
    serde_json::to_string_pretty(&Value::Object(object))
        .map_err(|err| format!("生成 JSON 失败：{err}"))
}

/// 校验 XML 元素名。
pub fn is_valid_element_name(name: &str) -> bool {
    let mut chars = name.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !(first.is_alphabetic() || first == '_' || first == ':') {
        return false;
    }
    chars.all(|ch| ch.is_alphanumeric() || matches!(ch, '_' | ':' | '-' | '.'))
}

/// XML 转义文本内容。
pub fn escape_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    for ch in text.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

/// XML 转义属性值。
pub fn escape_attr(text: &str) -> String {
    escape_text(text).replace('"', "&quot;")
}

fn indent(level: usize) -> String {
    "  ".repeat(level)
}

/// 写一个元素；`value` 按约定解释属性、文本与子元素。
fn write_element(out: &mut String, name: &str, value: &Value, level: usize) -> Result<(), String> {
    if !is_valid_element_name(name) {
        return Err(format!(
            "「{name}」不是合法的 XML 元素名（不能以数字开头，也不能含空格或标点）"
        ));
    }
    let pad = indent(level);
    match value {
        Value::Object(object) => {
            let mut attrs = String::new();
            let mut text = String::new();
            let mut children: Vec<(&String, &Value)> = Vec::new();
            for (key, item) in object {
                if let Some(attr) = key.strip_prefix('@') {
                    let rendered = match item {
                        Value::String(text) => text.clone(),
                        Value::Bool(flag) => flag.to_string(),
                        Value::Number(number) => number.to_string(),
                        Value::Null => String::new(),
                        _ => {
                            return Err(format!(
                                "属性 @{attr} 只能是字符串、数字或布尔，不能是对象或数组"
                            ));
                        }
                    };
                    attrs.push_str(&format!(" {attr}=\"{}\"", escape_attr(&rendered)));
                } else if key == "#text" {
                    text = match item {
                        Value::String(value) => value.clone(),
                        Value::Null => String::new(),
                        Value::Bool(flag) => flag.to_string(),
                        Value::Number(number) => number.to_string(),
                        _ => return Err("#text 只能是字符串、数字或布尔".to_string()),
                    };
                } else {
                    children.push((key, item));
                }
            }
            if children.is_empty() && text.is_empty() {
                out.push_str(&format!("{pad}<{name}{attrs}/>\n"));
                return Ok(());
            }
            if children.is_empty() {
                out.push_str(&format!(
                    "{pad}<{name}{attrs}>{}</{name}>\n",
                    escape_text(&text)
                ));
                return Ok(());
            }
            out.push_str(&format!("{pad}<{name}{attrs}>\n"));
            if !text.is_empty() {
                out.push_str(&format!("{}{}\n", indent(level + 1), escape_text(&text)));
            }
            for (child_name, item) in children {
                write_child(out, child_name, item, level + 1)?;
            }
            out.push_str(&format!("{pad}</{name}>\n"));
        }
        Value::Array(_) => {
            return Err(format!("元素「{name}」的值是数组，数组只能出现在父级键上"));
        }
        Value::Null => out.push_str(&format!("{pad}<{name}/>\n")),
        Value::Bool(flag) => out.push_str(&format!("{pad}<{name}>{flag}</{name}>\n")),
        Value::Number(number) => out.push_str(&format!("{pad}<{name}>{number}</{name}>\n")),
        Value::String(text) => {
            out.push_str(&format!("{pad}<{name}>{}</{name}>\n", escape_text(text)))
        }
    }
    Ok(())
}

fn write_child(out: &mut String, name: &str, value: &Value, level: usize) -> Result<(), String> {
    match value {
        Value::Array(items) => {
            for item in items {
                write_element(out, name, item, level)?;
            }
            Ok(())
        }
        other => write_element(out, name, other, level),
    }
}

/// JSON 转 XML 文本；顶层是单键对象时用它当根元素，否则包一层 `<root>`。
pub fn json_to_xml(input: &str) -> Result<String, String> {
    let value = parse_json(input)?;
    let Value::Object(object) = value else {
        return Err("JSON 顶层必须是对象，例如 { \"root\": { \"name\": \"值\" } }".to_string());
    };
    if object.is_empty() {
        return Err("JSON 对象是空的，没有可以写出的元素".to_string());
    }
    let mut out = String::from("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    if object.len() == 1 {
        let (name, item) = object
            .iter()
            .next()
            .map(|(k, v)| (k.clone(), v.clone()))
            .unwrap_or_default();
        write_element(&mut out, &name, &item, 0)?;
    } else {
        out.push_str("<root>\n");
        for (name, item) in &object {
            write_child(&mut out, name, item, 1)?;
        }
        out.push_str("</root>\n");
    }
    Ok(out)
}

// ── 八种组合 ──

pub fn yaml_to_json(input: &str) -> Result<String, String> {
    let value = yaml_to_json_value(&parse_yaml(input)?)?;
    serde_json::to_string_pretty(&value).map_err(|err| format!("生成 JSON 失败：{err}"))
}

pub fn json_to_yaml(input: &str) -> Result<String, String> {
    let value = parse_json(input)?;
    serde_yaml::to_string(&value).map_err(|err| format!("生成 YAML 失败：{err}"))
}

pub fn yaml_to_toml(input: &str) -> Result<String, String> {
    let json = yaml_to_json_value(&parse_yaml(input)?)?;
    ensure_toml_table(&json)?;
    let toml_value = json_to_toml_value(&json, "")?;
    toml::to_string(&toml_value).map_err(|err| format!("生成 TOML 失败：{err}"))
}

pub fn toml_to_yaml(input: &str) -> Result<String, String> {
    let value = toml_to_json_value(&parse_toml(input)?)?;
    serde_yaml::to_string(&value).map_err(|err| format!("生成 YAML 失败：{err}"))
}

pub fn json_to_toml(input: &str) -> Result<String, String> {
    let value = parse_json(input)?;
    ensure_toml_table(&value)?;
    let toml_value = json_to_toml_value(&value, "")?;
    toml::to_string(&toml_value).map_err(|err| format!("生成 TOML 失败：{err}"))
}

pub fn toml_to_json(input: &str) -> Result<String, String> {
    let value = toml_to_json_value(&parse_toml(input)?)?;
    serde_json::to_string_pretty(&value).map_err(|err| format!("生成 JSON 失败：{err}"))
}

// ── 薄页面 ──

/// 生成一个只有单一方向的转换页：一个模式、一段说明。
macro_rules! converter_page {
    ($modes:ident, $spec:ident, $apply:expr, $in_label:expr, $out_label:expr, $in_hint:expr, $sample:expr, $note:expr) => {
        static $modes: [TransformMode; 1] = [TransformMode {
            label: "转换",
            apply: $apply,
        }];

        pub static $spec: TransformSpec = TransformSpec {
            input_label: $in_label,
            output_label: $out_label,
            input_hint: $in_hint,
            output_hint: "转换结果会显示在这里",
            rows: 11,
            sample: $sample,
            modes: &$modes,
            note: $note,
        };
    };
}

converter_page!(
    YAML_TO_JSON_MODES,
    YAML_TO_JSON_SPEC,
    yaml_to_json,
    "YAML 输入",
    "JSON 结果",
    "粘贴 YAML 文档",
    "name: rutools\nversion: 1\nfeatures:\n  - 本地\n  - 离线",
    "映射转对象、序列转数组；NaN 与 Infinity 在 JSON 里没有对应值，会报错。"
);

converter_page!(
    JSON_TO_YAML_MODES,
    JSON_TO_YAML_SPEC,
    json_to_yaml,
    "JSON 输入",
    "YAML 结果",
    "粘贴 JSON 文本",
    "{\"name\": \"rutools\", \"features\": [\"本地\", \"离线\"]}",
    "键按字典序输出；JSON 的 null 在 YAML 里写作 null。"
);

converter_page!(
    YAML_TO_TOML_MODES,
    YAML_TO_TOML_SPEC,
    yaml_to_toml,
    "YAML 输入",
    "TOML 结果",
    "粘贴 YAML 文档",
    "title: 示例\nowner:\n  name: 张三",
    "TOML 顶层必须是表；YAML 里的 null 无法表示，会提示具体路径。"
);

converter_page!(
    TOML_TO_YAML_MODES,
    TOML_TO_YAML_SPEC,
    toml_to_yaml,
    "TOML 输入",
    "YAML 结果",
    "粘贴 TOML 文档",
    "title = \"示例\"\n[owner]\nname = \"张三\"",
    "日期时间会写成 RFC 3339 字符串；表与数组结构保持不变。"
);

converter_page!(
    JSON_TO_TOML_MODES,
    JSON_TO_TOML_SPEC,
    json_to_toml,
    "JSON 输入",
    "TOML 结果",
    "粘贴 JSON 对象",
    "{\"title\": \"示例\", \"owner\": {\"name\": \"张三\"}}",
    "顶层必须是对象；数组里的对象会写成内联表或数组表。"
);

converter_page!(
    TOML_TO_JSON_MODES,
    TOML_TO_JSON_SPEC,
    toml_to_json,
    "TOML 输入",
    "JSON 结果",
    "粘贴 TOML 文档",
    "title = \"示例\"\n[owner]\nname = \"张三\"",
    "TOML 的日期时间转成 RFC 3339 字符串，避免 JSON 丢类型信息。"
);

converter_page!(
    XML_TO_JSON_MODES,
    XML_TO_JSON_SPEC,
    xml_to_json,
    "XML 输入",
    "JSON 结果",
    "粘贴 XML 文档",
    "<book id=\"1\"><title>示例</title><tag>a</tag><tag>b</tag></book>",
    "约定：属性写成 @名称，纯文本写成 #text，同名重复子元素合并成数组；顶层用根元素名包一层。"
);

converter_page!(
    JSON_TO_XML_MODES,
    JSON_TO_XML_SPEC,
    json_to_xml,
    "JSON 输入",
    "XML 结果",
    "粘贴 JSON 对象",
    "{\"book\": {\"@id\": \"1\", \"title\": \"示例\", \"tag\": [\"a\", \"b\"]}}",
    "约定：@名称 变属性，#text 变文本内容，数组变重复元素；顶层单键对象直接当根元素，多键则包一层 root。"
);

pub fn page_yaml_to_json() -> Box<dyn Page> {
    Box::new(TransformPage::new(&YAML_TO_JSON_SPEC))
}

pub fn page_json_to_yaml() -> Box<dyn Page> {
    Box::new(TransformPage::new(&JSON_TO_YAML_SPEC))
}

pub fn page_yaml_to_toml() -> Box<dyn Page> {
    Box::new(TransformPage::new(&YAML_TO_TOML_SPEC))
}

pub fn page_toml_to_yaml() -> Box<dyn Page> {
    Box::new(TransformPage::new(&TOML_TO_YAML_SPEC))
}

pub fn page_json_to_toml() -> Box<dyn Page> {
    Box::new(TransformPage::new(&JSON_TO_TOML_SPEC))
}

pub fn page_toml_to_json() -> Box<dyn Page> {
    Box::new(TransformPage::new(&TOML_TO_JSON_SPEC))
}

pub fn page_xml_to_json() -> Box<dyn Page> {
    Box::new(TransformPage::new(&XML_TO_JSON_SPEC))
}

pub fn page_json_to_xml() -> Box<dyn Page> {
    Box::new(TransformPage::new(&JSON_TO_XML_SPEC))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn yaml_json_round_trip() {
        let yaml = "name: rutools\nversion: 1\nfeatures:\n  - 本地\n  - 离线\n";
        let json = yaml_to_json(yaml).unwrap();
        assert!(json.contains("\"name\": \"rutools\""));
        assert!(json.contains("\"features\""));
        let back = json_to_yaml(&json).unwrap();
        assert!(back.contains("name: rutools"));
    }

    #[test]
    fn yaml_reports_line_and_column() {
        let error = yaml_to_json("a: 1\n b: [\n").unwrap_err();
        assert!(error.contains("第"), "{error}");
        assert!(error.contains("行"), "{error}");
    }

    #[test]
    fn json_to_toml_requires_object() {
        let error = json_to_toml("[1, 2, 3]").unwrap_err();
        assert!(error.contains("顶层必须是表"), "{error}");
        let scalar = json_to_toml("42").unwrap_err();
        assert!(scalar.contains("顶层必须是表"), "{scalar}");
        let ok = json_to_toml("{\"title\": \"示例\", \"count\": 2}").unwrap();
        assert!(ok.contains("title = \"示例\""));
        assert!(ok.contains("count = 2"));
    }

    #[test]
    fn json_to_toml_rejects_null_with_path() {
        let error = json_to_toml("{\"a\": {\"b\": null}}").unwrap_err();
        assert!(error.contains("a.b"), "{error}");
    }

    #[test]
    fn toml_conversions_work() {
        let toml = "title = \"示例\"\n[owner]\nname = \"张三\"\n";
        let json = toml_to_json(toml).unwrap();
        assert!(json.contains("\"name\": \"张三\""));
        let yaml = toml_to_yaml(toml).unwrap();
        assert!(yaml.contains("name: 张三"));
        let back = yaml_to_toml(&yaml).unwrap();
        assert!(back.contains("title = \"示例\""));
    }

    #[test]
    fn toml_error_has_position() {
        let error = toml_to_json("a = \n").unwrap_err();
        assert!(error.contains("TOML 解析失败"), "{error}");
    }

    #[test]
    fn xml_maps_attributes_text_and_repeats() {
        let xml = r#"<book id="1"><title>示例</title><tag>a</tag><tag>b</tag></book>"#;
        let json = xml_to_json(xml).unwrap();
        assert!(json.contains("\"@id\": \"1\""), "{json}");
        assert!(json.contains("\"title\": \"示例\""));
        assert!(json.contains("\"tag\""));
        assert!(json.contains("\"a\""));
    }

    #[test]
    fn xml_with_text_and_attributes_uses_hash_text() {
        let json = xml_to_json("<p class=\"x\">你好</p>").unwrap();
        assert!(json.contains("\"#text\": \"你好\""), "{json}");
        assert!(json.contains("\"@class\": \"x\""));
    }

    #[test]
    fn json_to_xml_round_trips_conventions() {
        let json = r#"{"book": {"@id": "1", "title": "示例", "tag": ["a", "b"]}}"#;
        let xml = json_to_xml(json).unwrap();
        assert!(xml.contains("<book id=\"1\">"), "{xml}");
        assert!(xml.contains("<tag>a</tag>"));
        assert!(xml.contains("<tag>b</tag>"));
        let back = xml_to_json(&xml).unwrap();
        assert!(back.contains("\"@id\": \"1\""));
    }

    #[test]
    fn json_to_xml_escapes_and_validates() {
        let xml = json_to_xml("{\"a\": \"<b> & \\\"c\\\"\"}").unwrap();
        assert!(xml.contains("&lt;b&gt; &amp;"));
        assert!(json_to_xml("{\"1bad\": \"x\"}").is_err());
        assert!(json_to_xml("[1]").is_err());
        assert!(json_to_xml("{}").is_err());
    }

    #[test]
    fn broken_xml_reports_error() {
        assert!(xml_to_json("<a><b></a>").is_err());
        assert!(xml_to_json("").is_err());
    }

    #[test]
    fn line_col_counts_from_one() {
        assert_eq!(line_col("ab\ncd", 0), (1, 1));
        assert_eq!(line_col("ab\ncd", 3), (2, 1));
        assert_eq!(line_col("ab\ncd", 4), (2, 2));
    }

    #[test]
    fn thin_wrapper_error_paths_report_err() {
        assert!(json_to_yaml("{").is_err());
        assert!(yaml_to_toml("- 1\n- 2").is_err());
        assert!(toml_to_yaml("a =").is_err());
        assert!(toml_to_json("a =").is_err());
        assert!(yaml_to_json("a: [").is_err());
        assert!(xml_to_json("<a>").is_err());
        assert!(json_to_toml("[1]").is_err());
        assert!(json_to_xml("[1]").is_err());
        assert!(json_to_xml("{\"a\":\"x\"}").unwrap().contains("<a>x</a>"));
    }
}
