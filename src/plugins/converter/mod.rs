//! 格式转换类工具。

pub mod base;
pub mod base64;
pub mod base64_file;
pub mod binary;
pub mod case;
pub mod color;
pub mod date_time;
pub mod formats;
pub mod json_to_toml;
pub mod json_to_xml;
pub mod json_to_yaml;
pub mod list;
pub mod markdown;
pub mod nato;
pub mod roman;
pub mod text_to_unicode;
pub mod toml_to_json;
pub mod toml_to_yaml;
pub mod xml_to_json;
pub mod yaml_to_json;
pub mod yaml_to_toml;

use crate::plugins::{Plugin, PluginKind, category, plugin};

pub fn plugins() -> Vec<Plugin> {
    vec![
        plugin(
            "base64-string-converter",
            "B",
            "Base64 编解码",
            "文本与 Base64 互转，支持 URL 安全字符集与缺省填充解码。",
            category::CONVERTER,
            "base64 b64 编码 解码 字符串 url",
            PluginKind::Custom(base64::page),
        ),
        plugin(
            "case-converter",
            "A",
            "大小写转换",
            "在 camelCase、snake_case、kebab-case 等命名风格之间转换。",
            category::CONVERTER,
            "case 大小写 驼峰 下划线 中划线 命名 转换",
            PluginKind::Custom(case::page),
        ),
        plugin(
            "date-time-converter",
            "◷",
            "日期时间转换",
            "识别时间戳与常见时间写法，输出 ISO、RFC 2822 与相对时间。",
            category::CONVERTER,
            "date time converter 日期 时间 时间戳 unix timestamp iso 8601 rfc 3339 相对时间",
            PluginKind::Custom(date_time::page),
        ),
        plugin(
            "integer-base-converter",
            "#",
            "进制转换",
            "2–36 进制互转，支持负数与 0x/0b/0o 前缀。",
            category::CONVERTER,
            "base converter 进制 二进制 八进制 十进制 十六进制 36 进制 转换 integer",
            PluginKind::Custom(base::page),
        ),
        plugin(
            "roman-numeral-converter",
            "Ⅻ",
            "罗马数字转换",
            "1–3999 的整数与罗马数字双向转换，只接受标准减法写法。",
            category::CONVERTER,
            "roman numeral converter 罗马数字 转换 减法 写法 数字",
            PluginKind::Custom(roman::page),
        ),
        plugin(
            "base64-file-converter",
            "▤",
            "Base64 文件转换",
            "把本地文件编码成 Base64（含 data URI），或把 Base64 还原成文件。",
            category::CONVERTER,
            "base64 file converter 文件 编码 解码 data uri 附件 图片",
            PluginKind::Custom(base64_file::page),
        ),
        plugin(
            "text-to-nato-alphabet",
            "✈",
            "文本转北约字母表",
            "按 Alfa…Zulu 逐字读出文本，数字用 Zero…Niner，可反向还原。",
            category::CONVERTER,
            "nato alphabet text 北约 字母表 拼读 alfa zulu 呼号 通讯 文本",
            PluginKind::Custom(nato::page),
        ),
        plugin(
            "text-to-binary",
            "01",
            "文本↔二进制",
            "按 UTF-8 字节在文本与 8 位二进制之间互转，可带空格分隔。",
            category::CONVERTER,
            "text to binary 二进制 文本 编码 解码 ascii 位 转换",
            PluginKind::Custom(binary::page),
        ),
        plugin(
            "text-to-unicode",
            "\\u",
            "文本↔Unicode",
            "在文本与 \\uXXXX 转义、HTML 数字实体、UTF-8 十六进制之间互转。",
            category::CONVERTER,
            "text to unicode 转义 编码 html 实体 utf-8 十六进制 码点 代理对",
            PluginKind::Custom(text_to_unicode::page),
        ),
        plugin(
            "list-converter",
            "☰",
            "列表转换",
            "按行或分隔符拆分列表，去重、排序、反转、编号并加前后缀。",
            category::CONVERTER,
            "list converter 列表 拆分 去重 排序 反转 编号 前缀 后缀",
            PluginKind::Custom(list::page),
        ),
        plugin(
            "yaml-to-json-converter",
            "{}",
            "YAML 转 JSON",
            "把 YAML 文档转换成 JSON，出错时给出行列位置。",
            category::CONVERTER,
            "yaml to json converter yaml 转 json 转换 配置文件",
            PluginKind::Custom(yaml_to_json::page),
        ),
        plugin(
            "json-to-yaml-converter",
            "Y ",
            "JSON 转 YAML",
            "把 JSON 文本转换成 YAML，便于阅读与手写配置。",
            category::CONVERTER,
            "json to yaml converter json 转 yaml 转换 配置",
            PluginKind::Custom(json_to_yaml::page),
        ),
        plugin(
            "yaml-to-toml",
            "YT",
            "YAML 转 TOML",
            "把 YAML 转换成 TOML，顶层不是表时给出明确提示。",
            category::CONVERTER,
            "yaml to toml converter yaml 转 toml 转换 配置",
            PluginKind::Custom(yaml_to_toml::page),
        ),
        plugin(
            "toml-to-yaml",
            "TY",
            "TOML 转 YAML",
            "把 TOML 文档转换成 YAML，日期时间写成 RFC 3339 字符串。",
            category::CONVERTER,
            "toml to yaml converter toml 转 yaml 转换 配置",
            PluginKind::Custom(toml_to_yaml::page),
        ),
        plugin(
            "json-to-toml",
            "JT",
            "JSON 转 TOML",
            "把 JSON 对象转换成 TOML，null 与标量顶层会报错说明原因。",
            category::CONVERTER,
            "json to toml converter json 转 toml 转换 配置",
            PluginKind::Custom(json_to_toml::page),
        ),
        plugin(
            "toml-to-json",
            "TJ",
            "TOML 转 JSON",
            "把 TOML 文档转换成 JSON，日期时间保留为字符串。",
            category::CONVERTER,
            "toml to json converter toml 转 json 转换 配置",
            PluginKind::Custom(toml_to_json::page),
        ),
        plugin(
            "xml-to-json",
            "XJ",
            "XML 转 JSON",
            "按 @属性、#text 与重复子元素的约定把 XML 转成 JSON。",
            category::CONVERTER,
            "xml to json converter xml 转 json 转换 属性 文本",
            PluginKind::Custom(xml_to_json::page),
        ),
        plugin(
            "json-to-xml",
            "JX",
            "JSON 转 XML",
            "按 @属性、#text 与数组重复元素的约定把 JSON 写成 XML。",
            category::CONVERTER,
            "json to xml converter json 转 xml 转换 属性 元素",
            PluginKind::Custom(json_to_xml::page),
        ),
        plugin(
            "markdown-to-html",
            "M↓",
            "Markdown 转 HTML",
            "把 Markdown 转成 HTML，支持表格、删除线、任务列表与脚注。",
            category::CONVERTER,
            "markdown to html converter markdown 转 html 渲染 表格 脚注",
            PluginKind::Custom(markdown::page),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 本批次新增的 17 个工具 id（color-converter 已并入「屏幕取色与配色」页签）。
    const NEW_IDS: [&str; 17] = [
        "date-time-converter",
        "integer-base-converter",
        "roman-numeral-converter",
        "base64-file-converter",
        "text-to-nato-alphabet",
        "text-to-binary",
        "text-to-unicode",
        "list-converter",
        "yaml-to-json-converter",
        "json-to-yaml-converter",
        "yaml-to-toml",
        "toml-to-yaml",
        "json-to-toml",
        "toml-to-json",
        "xml-to-json",
        "json-to-xml",
        "markdown-to-html",
    ];

    #[test]
    fn registers_every_new_tool() {
        let plugins = plugins();
        assert_eq!(plugins.len(), 19, "两条原有条目加 17 条新条目");
        for id in NEW_IDS {
            assert!(
                plugins.iter().any(|plugin| plugin.id == id),
                "缺少注册条目：{id}"
            );
        }
    }

    #[test]
    fn metadata_is_complete() {
        for plugin in plugins() {
            assert!(!plugin.title.is_empty(), "{} 缺少标题", plugin.id);
            assert!(!plugin.desc.is_empty(), "{} 缺少描述", plugin.id);
            // 规范要求卡片描述在 30 个汉字左右：只统计汉字，英文与符号不算。
            let han = plugin
                .desc
                .chars()
                .filter(|ch| matches!(ch, '\u{4E00}'..='\u{9FFF}'))
                .count();
            assert!(
                (1..=30).contains(&han),
                "{} 的描述汉字数 {han} 不在 1–30 之间：{}",
                plugin.id,
                plugin.desc
            );
            assert!(
                (1..=2).contains(&plugin.glyph.chars().count()),
                "{} 的图标应为 1–2 个字形",
                plugin.id
            );
            if NEW_IDS.contains(&plugin.id) {
                let keywords = plugin.keywords.to_ascii_lowercase();
                for word in plugin.id.split('-') {
                    assert!(
                        keywords.contains(word),
                        "{} 的关键词缺少 id 片段「{word}」",
                        plugin.id
                    );
                }
            }
            assert_eq!(plugin.category, category::CONVERTER);
        }
    }

    #[test]
    fn every_page_constructs() {
        for plugin in plugins() {
            let PluginKind::Custom(make) = plugin.kind else {
                panic!("{} 不是自定义页面", plugin.id);
            };
            let page = make();
            assert!(!plugin.title.is_empty());
            drop(page);
        }
    }
}
