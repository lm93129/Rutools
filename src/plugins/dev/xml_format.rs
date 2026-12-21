//! XML 格式化：用 quick-xml 解析后缩进输出，保留声明与注释，非法输入带位置报错。

use cpui::Ui;
use quick_xml::Reader;
use quick_xml::events::Event;

use crate::plugins::Page;
use crate::plugins::kit::{chip, copy_button, error, note, stat};
use crate::theme::{Tokens, font_px};

/// 排版参数。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Options {
    /// 每级缩进的空格数。
    pub indent: usize,
    /// 是否把只有文本的元素压成一行。
    pub inline_text: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            indent: 2,
            inline_text: true,
        }
    }
}

/// 格式化 XML 文本；解析失败时返回带行列的中文错误。
pub fn format_xml(input: &str, options: Options) -> Result<String, String> {
    let mut reader = Reader::from_str(input);
    reader.config_mut().trim_text(false);
    let mut out = String::new();
    let mut depth = 0usize;
    let pad = |depth: usize| " ".repeat(depth * options.indent);
    // 刚输出过一个开标签，用来判断能否把纯文本子节点压成一行。
    let mut last_was_open = false;
    // 刚写过文本，此时结束标签不再与开标签同行。
    let mut last_was_text = false;
    loop {
        let position = reader.buffer_position();
        match reader.read_event() {
            Ok(Event::Eof) => break,
            Ok(Event::Decl(decl)) => {
                if !out.is_empty() {
                    out.push('\n');
                }
                let raw = String::from_utf8_lossy(&decl);
                out.push_str("<?");
                out.push_str(raw.trim());
                out.push_str("?>");
                last_was_open = false;
                last_was_text = false;
            }
            Ok(Event::Comment(comment)) => {
                push_line(&mut out, &pad(depth), false);
                out.push_str("<!--");
                out.push_str(&String::from_utf8_lossy(&comment));
                out.push_str("-->");
                last_was_open = false;
            }
            Ok(Event::DocType(doctype)) => {
                push_line(&mut out, &pad(depth), false);
                out.push_str("<!DOCTYPE ");
                out.push_str(&String::from_utf8_lossy(&doctype));
                out.push('>');
                last_was_open = false;
            }
            Ok(Event::PI(pi)) => {
                push_line(&mut out, &pad(depth), false);
                out.push_str("<?");
                out.push_str(&String::from_utf8_lossy(&pi));
                out.push_str("?>");
                last_was_open = false;
            }
            Ok(Event::Start(start)) => {
                push_line(&mut out, &pad(depth), false);
                out.push('<');
                out.push_str(&String::from_utf8_lossy(start.name().as_ref()));
                for attribute in start.attributes() {
                    let attribute = attribute.map_err(|e| format!("属性解析失败：{e}"))?;
                    out.push(' ');
                    out.push_str(&String::from_utf8_lossy(attribute.key.as_ref()));
                    out.push_str("=\"");
                    out.push_str(
                        &attribute
                            .unescape_value()
                            .map_err(|e| format!("属性值转义失败：{e}"))?,
                    );
                    out.push('"');
                }
                out.push('>');
                depth += 1;
                last_was_open = true;
            }
            Ok(Event::End(end)) => {
                depth = depth.saturating_sub(1);
                let name = String::from_utf8_lossy(end.name().as_ref()).to_string();
                if last_was_open && !last_was_text && options.inline_text {
                    // 空元素：<a></a> 压成一行。
                    out.push_str(&format!("</{name}>"));
                } else if last_was_text && options.inline_text {
                    out.push_str(&format!("</{name}>"));
                } else {
                    push_line(&mut out, &pad(depth), false);
                    out.push_str(&format!("</{name}>"));
                }
                last_was_open = false;
                last_was_text = false;
            }
            Ok(Event::Empty(empty)) => {
                push_line(&mut out, &pad(depth), false);
                out.push('<');
                out.push_str(&String::from_utf8_lossy(empty.name().as_ref()));
                for attribute in empty.attributes() {
                    let attribute = attribute.map_err(|e| format!("属性解析失败：{e}"))?;
                    out.push(' ');
                    out.push_str(&String::from_utf8_lossy(attribute.key.as_ref()));
                    out.push_str("=\"");
                    out.push_str(
                        &attribute
                            .unescape_value()
                            .map_err(|e| format!("属性值转义失败：{e}"))?,
                    );
                    out.push('"');
                }
                out.push_str(" />");
                last_was_open = false;
            }
            Ok(Event::Text(text)) => {
                let value = text.unescape().map_err(|e| format!("文本转义失败：{e}"))?;
                if value.trim().is_empty() {
                    continue;
                }
                if last_was_open && options.inline_text {
                    out.push_str(&value);
                } else {
                    push_line(&mut out, &pad(depth), false);
                    out.push_str(&value);
                }
                last_was_open = false;
                // 文本已经写完，之后的结束标签必须自己起一行。
                last_was_text = true;
            }
            Ok(Event::CData(cdata)) => {
                push_line(&mut out, &pad(depth), false);
                out.push_str("<![CDATA[");
                out.push_str(&String::from_utf8_lossy(&cdata));
                out.push_str("]]>");
                last_was_open = false;
            }
            Err(error) => {
                return Err(format!("XML 解析失败（第 {position} 字节附近）：{error}"));
            }
        }
    }
    if depth != 0 {
        return Err(format!("有 {depth} 个标签没有闭合"));
    }
    if out.trim().is_empty() {
        return Err("没有解析到任何元素，请检查输入".to_string());
    }
    Ok(out)
}

/// 输出一行：需要时先补换行。
fn push_line(out: &mut String, padding: &str, same_line: bool) {
    if !same_line && !out.is_empty() {
        out.push('\n');
    }
    if !same_line {
        out.push_str(padding);
    }
}

/// 页面状态。
pub struct XmlFormatPage {
    input: String,
    output: String,
    indent: usize,
    inline_text: bool,
    error: String,
    copied: bool,
}

impl XmlFormatPage {
    pub fn new() -> Self {
        Self {
            input: String::new(),
            output: String::new(),
            indent: 2,
            inline_text: true,
            error: String::new(),
            copied: false,
        }
    }

    /// 重新格式化。
    pub fn run(&mut self) {
        self.copied = false;
        if self.input.trim().is_empty() {
            self.output.clear();
            self.error.clear();
            return;
        }
        let options = Options {
            indent: self.indent,
            inline_text: self.inline_text,
        };
        match format_xml(&self.input, options) {
            Ok(text) => {
                self.output = text;
                self.error.clear();
            }
            Err(message) => {
                self.output.clear();
                self.error = message;
            }
        }
    }

    fn ui_impl(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        ui.column().w_fill().h_fill().gap(8).children(|ui| {
            ui.row().w_fill().items_center().gap(6).children(|ui| {
                ui.text("缩进").text_size(font_px(10.0)).text_color(t.muted);
                for spaces in [2usize, 4] {
                    if chip(ui, t, &format!("{spaces} 空格"), self.indent == spaces) {
                        self.indent = spaces;
                        self.run();
                        ui.request_repaint();
                    }
                }
                if chip(ui, t, "文本与标签同行", self.inline_text) {
                    self.inline_text = !self.inline_text;
                    self.run();
                    ui.request_repaint();
                }
                ui.spacer();
                if ui.button("示例").ghost().small().clicked() {
                    self.input = SAMPLE.to_string();
                    self.run();
                    ui.request_repaint();
                }
                if ui.button("清空").ghost().small().clicked() {
                    self.input.clear();
                    self.output.clear();
                    self.error.clear();
                    ui.request_repaint();
                }
            });

            ui.row().w_fill().h_fill().gap(12).children(|ui| {
                ui.column().w_fill().h_fill().gap(4).children(|ui| {
                    ui.text("原始 XML")
                        .text_size(font_px(10.0))
                        .text_color(t.muted);
                    if ui
                        .text_input(&mut self.input)
                        .multiline(16)
                        .mono()
                        .w_fill()
                        .h_fill()
                        .placeholder("粘贴 XML")
                        .response()
                        .changed()
                    {
                        self.run();
                    }
                });

                ui.column().w_fill().h_fill().gap(4).children(|ui| {
                    ui.text("格式化结果")
                        .text_size(font_px(10.0))
                        .text_color(t.muted);
                    ui.text_input(&mut self.output)
                        .multiline(16)
                        .mono()
                        .read_only()
                        .w_fill()
                        .h_fill()
                        .placeholder("结果会显示在这里");
                });
            });

            ui.row().w_fill().items_center().gap(10).children(|ui| {
                copy_button(ui, t, &self.output, &mut self.copied);
                ui.spacer();
                stat(ui, t, &format!("输出 {} 行", self.output.lines().count()));
            });
            error(ui, t, &self.error);
            note(
                ui,
                t,
                "声明、注释、CDATA 与处理指令原样保留；自闭合标签统一写成 <x />。",
            );
        });
    }
}

const SAMPLE: &str = "<?xml version=\"1.0\" encoding=\"UTF-8\"?><!-- 配置示例 --><root id=\"1\"><item>第一项</item><item>第二项</item><empty/><nested><deep a=\"b\">值</deep></nested></root>";

impl Default for XmlFormatPage {
    fn default() -> Self {
        Self::new()
    }
}

impl Page for XmlFormatPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        self.ui_impl(ui, t);
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(XmlFormatPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn indents_nested_elements() {
        let text = format_xml("<a><b><c>x</c></b></a>", Options::default()).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines[0], "<a>");
        assert_eq!(lines[1], "  <b>");
        assert_eq!(lines[2], "    <c>x</c>");
        assert_eq!(lines[3], "  </b>");
        assert_eq!(lines[4], "</a>");
    }

    #[test]
    fn keeps_declaration_comment_and_self_closing() {
        let text = format_xml(SAMPLE, Options::default()).unwrap();
        assert!(text.starts_with("<?xml version=\"1.0\" encoding=\"UTF-8\"?>"));
        assert!(text.contains("<!-- 配置示例 -->"));
        assert!(text.contains("<empty />"));
        assert!(text.contains("<deep a=\"b\">值</deep>"));
    }

    #[test]
    fn four_space_indent_is_configurable() {
        let options = Options {
            indent: 4,
            inline_text: false,
        };
        let text = format_xml("<a><b>t</b></a>", options).unwrap();
        assert!(text.contains("    <b>"));
        assert!(text.contains("\n        t\n"), "{text}");
    }

    #[test]
    fn reports_errors_for_broken_input() {
        assert!(format_xml("<a><b></a>", Options::default()).is_err());
        assert!(format_xml("   ", Options::default()).is_err());
    }

    #[test]
    fn page_keeps_output_clean_on_error() {
        let mut page = XmlFormatPage::new();
        page.input = "<a>".to_string();
        page.run();
        assert!(page.output.is_empty());
        assert!(!page.error.is_empty());
        page.input = SAMPLE.to_string();
        page.run();
        assert!(page.error.is_empty());
        assert!(!page.output.is_empty());
    }
}
