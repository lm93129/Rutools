//! Meta 标签生成器：按表单内容拼出 `<head>` 里常用的 title 与 meta 片段。

use cpui::Ui;

use crate::plugins::Page;
use crate::plugins::web::common::output_block;
use crate::theme::{Tokens, font_px};

/// 表单内容。空字段不会生成标签。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MetaForm {
    pub title: String,
    pub description: String,
    pub keywords: String,
    pub author: String,
    pub canonical: String,
    pub og_title: String,
    pub og_description: String,
    pub og_image: String,
    pub twitter_card: String,
    pub twitter_site: String,
}

/// 把值转义进双引号属性，避免引号截断标签。
fn attr(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for ch in value.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '"' => out.push_str("&quot;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            _ => out.push(ch),
        }
    }
    out
}

fn push_line(out: &mut Vec<String>, indent: &str, tag: &str) {
    out.push(format!("{indent}{tag}"));
}

/// 生成 HTML 片段；全空时返回空串。
pub fn generate(form: &MetaForm) -> String {
    let mut head: Vec<String> = Vec::new();
    let title = form.title.trim();
    if !title.is_empty() {
        head.push(format!("  <title>{}</title>", attr(title)));
    }
    if !form.description.trim().is_empty() {
        push_line(
            &mut head,
            "  ",
            &format!(
                "<meta name=\"description\" content=\"{}\" />",
                attr(form.description.trim())
            ),
        );
    }
    if !form.keywords.trim().is_empty() {
        push_line(
            &mut head,
            "  ",
            &format!(
                "<meta name=\"keywords\" content=\"{}\" />",
                attr(form.keywords.trim())
            ),
        );
    }
    if !form.author.trim().is_empty() {
        push_line(
            &mut head,
            "  ",
            &format!(
                "<meta name=\"author\" content=\"{}\" />",
                attr(form.author.trim())
            ),
        );
    }
    if !form.canonical.trim().is_empty() {
        push_line(
            &mut head,
            "  ",
            &format!(
                "<link rel=\"canonical\" href=\"{}\" />",
                attr(form.canonical.trim())
            ),
        );
    }
    if !form.og_title.trim().is_empty() {
        push_line(
            &mut head,
            "  ",
            &format!(
                "<meta property=\"og:title\" content=\"{}\" />",
                attr(form.og_title.trim())
            ),
        );
    }
    if !form.og_description.trim().is_empty() {
        push_line(
            &mut head,
            "  ",
            &format!(
                "<meta property=\"og:description\" content=\"{}\" />",
                attr(form.og_description.trim())
            ),
        );
    }
    if !form.og_image.trim().is_empty() {
        push_line(
            &mut head,
            "  ",
            &format!(
                "<meta property=\"og:image\" content=\"{}\" />",
                attr(form.og_image.trim())
            ),
        );
    }
    if !form.twitter_card.trim().is_empty() {
        push_line(
            &mut head,
            "  ",
            &format!(
                "<meta name=\"twitter:card\" content=\"{}\" />",
                attr(form.twitter_card.trim())
            ),
        );
    }
    if !form.twitter_site.trim().is_empty() {
        push_line(
            &mut head,
            "  ",
            &format!(
                "<meta name=\"twitter:site\" content=\"{}\" />",
                attr(form.twitter_site.trim())
            ),
        );
    }
    head.join("\n")
}

/// 常见限制：标题建议 60 字符以内、描述 160 字符以内；返回提示列表。
pub fn length_hints(form: &MetaForm) -> Vec<String> {
    let mut hints = Vec::new();
    let title_len = form.title.chars().count();
    if title_len > 60 {
        hints.push(format!(
            "标题 {title_len} 字符，搜索结果里通常会被截断（建议 60 以内）"
        ));
    }
    let desc_len = form.description.chars().count();
    if desc_len > 160 {
        hints.push(format!(
            "描述 {desc_len} 字符，搜索结果里通常会被截断（建议 160 以内）"
        ));
    }
    hints
}

/// Meta 标签页面状态。
pub struct MetaTagsPage {
    form: MetaForm,
    output: String,
    hints: Vec<String>,
    copied: bool,
}

impl MetaTagsPage {
    pub fn new() -> Self {
        Self {
            form: MetaForm::default(),
            output: String::new(),
            hints: Vec::new(),
            copied: false,
        }
    }

    fn run(&mut self) {
        self.copied = false;
        self.output = generate(&self.form);
        self.hints = length_hints(&self.form);
    }
}

impl Default for MetaTagsPage {
    fn default() -> Self {
        Self::new()
    }
}

impl Page for MetaTagsPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                if ui.button("填入示例").ghost().small().clicked() {
                    self.form = MetaForm {
                        title: "Rust 本地工具箱".to_string(),
                        description: "一组不联网的桌面小工具，覆盖编码、解析与校验。".to_string(),
                        keywords: "rust, 工具箱, 本地, 效率".to_string(),
                        author: "rutools".to_string(),
                        canonical: "https://example.com/tools".to_string(),
                        og_title: "Rust 本地工具箱".to_string(),
                        og_description: "覆盖编码、解析与校验的桌面小工具".to_string(),
                        og_image: "https://example.com/cover.png".to_string(),
                        twitter_card: "summary_large_image".to_string(),
                        twitter_site: "@rutools".to_string(),
                    };
                    self.run();
                    ui.request_repaint();
                }
                if ui.button("清空").ghost().small().clicked() {
                    self.form = MetaForm::default();
                    self.output.clear();
                    self.hints.clear();
                    self.copied = false;
                    ui.request_repaint();
                }
                ui.spacer();
                ui.text("只生成 <head> 片段，不写整页 HTML")
                    .text_size(font_px(9.0))
                    .text_color(t.muted);
            });

            ui.row().w_fill().gap(12).children(|ui| {
                ui.scroll().w_fill().children(|ui| {
                    ui.column().w_fill().gap(6).children(|ui| {
                        let mut changed = false;
                        for (label, hint, value) in [
                            ("页面标题", "显示在标签页与搜索结果", &mut self.form.title),
                            ("描述", "一两句话概括页面内容", &mut self.form.description),
                            ("关键词", "英文逗号或空格分隔", &mut self.form.keywords),
                            ("作者", "个人或组织名", &mut self.form.author),
                            (
                                "规范链接",
                                "https://example.com/page",
                                &mut self.form.canonical,
                            ),
                        ] {
                            if meta_field(ui, t, label, hint, value) {
                                changed = true;
                            }
                        }
                        ui.separator();
                        for (label, hint, value) in [
                            ("og:title", "社交平台标题", &mut self.form.og_title),
                            (
                                "og:description",
                                "社交平台摘要",
                                &mut self.form.og_description,
                            ),
                            ("og:image", "分享封面图地址", &mut self.form.og_image),
                            (
                                "twitter:card",
                                "例如 summary_large_image",
                                &mut self.form.twitter_card,
                            ),
                            (
                                "twitter:site",
                                "例如 @yourname",
                                &mut self.form.twitter_site,
                            ),
                        ] {
                            if meta_field(ui, t, label, hint, value) {
                                changed = true;
                            }
                        }
                        if changed {
                            self.run();
                        }
                    });
                });

                ui.column().w_fill().gap(6).children(|ui| {
                    output_block(
                        ui,
                        t,
                        "生成的标签",
                        &mut self.output,
                        14,
                        "填写左侧表单后自动生成",
                    );
                    for hint in &self.hints {
                        ui.text(hint).text_size(font_px(9.0)).text_color(t.danger);
                    }
                    ui.row().items_center().gap(8).children(|ui| {
                        if ui.button("复制片段").small().clicked() {
                            ui.copy_text(self.output.clone());
                            self.copied = true;
                        }
                        if self.copied {
                            ui.text("已复制到剪贴板")
                                .text_size(font_px(9.0))
                                .text_color(t.link);
                        }
                    });
                });
            });
        });
    }
}

fn meta_field(ui: &mut Ui<'_>, t: &Tokens, label: &str, hint: &str, value: &mut String) -> bool {
    let mut changed = false;
    ui.row().w_fill().items_center().gap(8).children(|ui| {
        ui.text(label)
            .text_size(font_px(10.0))
            .text_color(t.muted)
            .w(cpui::Sizing::Fixed(110.0));
        if ui.text_input(value).placeholder(hint).response().changed() {
            changed = true;
        }
    });
    changed
}

pub fn page() -> Box<dyn Page> {
    Box::new(MetaTagsPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn generates_tags_in_stable_order() {
        let form = MetaForm {
            title: "标题".to_string(),
            description: "描述".to_string(),
            keywords: "a, b".to_string(),
            author: "me".to_string(),
            canonical: "https://example.com".to_string(),
            og_title: "og".to_string(),
            og_description: String::new(),
            og_image: String::new(),
            twitter_card: "summary".to_string(),
            twitter_site: String::new(),
        };
        let html = generate(&form);
        let lines: Vec<&str> = html.lines().collect();
        assert_eq!(lines[0], "  <title>标题</title>");
        assert!(lines[1].contains("name=\"description\""));
        assert!(lines[2].contains("name=\"keywords\""));
        assert!(html.contains("rel=\"canonical\""));
        assert!(html.contains("property=\"og:title\""));
        assert!(!html.contains("og:description"));
        assert!(html.contains("name=\"twitter:card\""));
        assert!(!html.contains("twitter:site"));
    }

    #[test]
    fn empty_form_generates_nothing() {
        assert!(generate(&MetaForm::default()).is_empty());
        assert!(length_hints(&MetaForm::default()).is_empty());
    }

    #[test]
    fn escapes_quotes_in_attributes() {
        let form = MetaForm {
            title: "a \"b\" & <c>".to_string(),
            ..Default::default()
        };
        assert_eq!(
            generate(&form),
            "  <title>a &quot;b&quot; &amp; &lt;c&gt;</title>"
        );
    }

    #[test]
    fn hints_report_too_long_fields() {
        let form = MetaForm {
            title: "字".repeat(61),
            description: "字".repeat(161),
            ..Default::default()
        };
        let hints = length_hints(&form);
        assert_eq!(hints.len(), 2);
        assert!(hints[0].contains("标题 61 字符"));
        assert!(hints[1].contains("描述 161 字符"));
    }
}
