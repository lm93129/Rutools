//! Markdown 转 HTML：开启表格、删除线、任务列表与脚注，输出可直接嵌入的 HTML 片段。

use pulldown_cmark::{Options, Parser, html};

use crate::plugins::Page;
use crate::plugins::kit::{TransformMode, TransformPage, TransformSpec};

/// 转换用到的扩展选项。
pub fn options() -> Options {
    let mut options = Options::empty();
    options.insert(Options::ENABLE_TABLES);
    options.insert(Options::ENABLE_STRIKETHROUGH);
    options.insert(Options::ENABLE_TASKLISTS);
    options.insert(Options::ENABLE_FOOTNOTES);
    options.insert(Options::ENABLE_SMART_PUNCTUATION);
    options.insert(Options::ENABLE_HEADING_ATTRIBUTES);
    options
}

/// Markdown 转 HTML 片段（不包 `<html>` 外壳，不消毒原始 HTML）。
pub fn to_html(input: &str) -> String {
    let parser = Parser::new_ext(input, options());
    let mut out = String::new();
    html::push_html(&mut out, parser);
    out
}

/// 包一层完整文档，方便直接保存成 .html 打开。
pub fn to_document(input: &str) -> String {
    let body = to_html(input);
    format!(
        "<!DOCTYPE html>\n<html lang=\"zh-CN\">\n<head>\n<meta charset=\"utf-8\">\n<meta name=\"viewport\" content=\"width=device-width, initial-scale=1\">\n<title>Markdown 预览</title>\n</head>\n<body>\n{body}</body>\n</html>\n"
    )
}

fn fragment(input: &str) -> Result<String, String> {
    Ok(to_html(input))
}

fn document(input: &str) -> Result<String, String> {
    Ok(to_document(input))
}

static MODES: [TransformMode; 2] = [
    TransformMode {
        label: "HTML 片段",
        apply: fragment,
    },
    TransformMode {
        label: "完整 HTML 文档",
        apply: document,
    },
];

pub static SPEC: TransformSpec = TransformSpec {
    input_label: "Markdown 输入",
    output_label: "HTML 输出",
    input_hint: "粘贴 Markdown 文本",
    output_hint: "HTML 会显示在这里",
    rows: 12,
    sample: "# 标题\n\n| 名称 | 说明 |\n| --- | --- |\n| a | 第一行 |\n\n- [x] 已完成\n- [ ] 待办\n\n~~删除线~~ 与脚注[^1]\n\n[^1]: 脚注内容",
    modes: &MODES,
    note: "支持表格、删除线、任务列表、脚注与标题属性；不消毒原始 HTML，粘贴不可信内容时请自行过滤。",
};

pub fn page() -> Box<dyn Page> {
    Box::new(TransformPage::new(&SPEC))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_basic_blocks() {
        assert_eq!(to_html("# 标题"), "<h1>标题</h1>\n");
        assert_eq!(to_html("**粗体**"), "<p><strong>粗体</strong></p>\n");
        assert!(to_html("- a\n- b").contains("<li>a</li>"));
    }

    #[test]
    fn enables_extensions() {
        let table = to_html("| a | b |\n| --- | --- |\n| 1 | 2 |");
        assert!(table.contains("<table>"), "{table}");
        assert!(to_html("~~x~~").contains("<del>x</del>"));
        let task = to_html("- [x] 完成");
        assert!(task.contains("type=\"checkbox\""), "{task}");
        let footnote = to_html("文字[^1]\n\n[^1]: 注");
        assert!(footnote.contains("footnote"), "{footnote}");
    }

    #[test]
    fn document_has_shell() {
        let doc = to_document("# 标题");
        assert!(doc.starts_with("<!DOCTYPE html>"));
        assert!(doc.contains("<h1>标题</h1>"));
        assert!(doc.trim_end().ends_with("</html>"));
    }

    #[test]
    fn passes_raw_html_through() {
        // 明确不消毒：原始 HTML 会原样进入输出，页脚有提示。
        assert!(to_html("<span onclick=\"x()\">hi</span>").contains("onclick"));
    }
}
