//! 邮箱规范化：小写、去空格、Gmail 去点去 +tag、Outlook/Yahoo 的 +tag 规则。

use cpui::Ui;

use crate::plugins::Page;
use crate::plugins::kit::{copy_button, error, note, stat};
use crate::theme::{Tokens, font_px};

/// 规范化结果与所做改动的中文说明。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Normalized {
    pub address: String,
    pub notes: Vec<String>,
}

/// 按 provider 归类：Gmail 会忽略用户名里的点，其他服务商大多不会。
fn is_gmail(domain: &str) -> bool {
    matches!(domain, "gmail.com" | "googlemail.com")
}

fn is_outlook(domain: &str) -> bool {
    matches!(
        domain,
        "outlook.com" | "hotmail.com" | "live.com" | "msn.com" | "outlook.cn"
    )
}

fn is_yahoo(domain: &str) -> bool {
    domain == "yahoo.com"
        || domain.starts_with("yahoo.")
        || matches!(domain, "ymail.com" | "rocketmail.com")
}

fn is_icloud(domain: &str) -> bool {
    matches!(domain, "icloud.com" | "me.com" | "mac.com")
}

/// 规范化一个邮箱地址。
///
/// 规则：整体去空白并转小写；去掉本地部分里的 `+tag`；Gmail 额外去掉用户名里的点，
/// 并把 googlemail.com 折算成 gmail.com。这里只适合去重，不能当作地址真实性验证。
pub fn normalize_email(input: &str) -> Result<Normalized, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("请输入邮箱地址".to_string());
    }
    if trimmed.chars().any(|c| c.is_whitespace()) {
        return Err("邮箱地址里不能有空格".to_string());
    }
    let lowered = trimmed.to_lowercase();
    let mut notes: Vec<String> = Vec::new();
    if lowered != trimmed {
        notes.push("已转成小写".to_string());
    }
    let (local, domain) = match lowered.split_once('@') {
        Some((local, domain)) if !domain.contains('@') => (local, domain),
        Some(_) => return Err("地址里出现了多个 @".to_string()),
        None => return Err("邮箱地址里缺少 @".to_string()),
    };
    if local.is_empty() {
        return Err("缺少 @ 前面的用户名".to_string());
    }
    if domain.is_empty() {
        return Err("缺少 @ 后面的域名".to_string());
    }
    if !domain.contains('.') {
        return Err("域名里缺少点号，请检查地址是否完整".to_string());
    }
    if domain.starts_with('.') || domain.ends_with('.') || domain.contains("..") {
        return Err("域名格式不对：点号不能出现在开头、结尾或连续出现".to_string());
    }
    // 1) 剥掉 +tag。
    let (base_local, tag) = match local.split_once('+') {
        Some((base, tag)) => (base, Some(tag)),
        None => (local, None),
    };
    if let Some(tag) = tag {
        notes.push(format!("去掉了 +{tag} 子地址标记"));
    }
    // 2) Gmail：用户名里的点也忽略。
    let mut local_out = base_local.to_string();
    let mut domain_out = domain.to_string();
    if is_gmail(domain) {
        let dotted = local_out.contains('.');
        local_out = local_out.replace('.', "");
        if dotted {
            notes.push("Gmail 忽略用户名里的点，已去掉".to_string());
        }
        if domain == "googlemail.com" {
            domain_out = "gmail.com".to_string();
            notes.push("googlemail.com 与 gmail.com 是同一邮箱，已统一成 gmail.com".to_string());
        }
    } else if is_outlook(domain) {
        notes.push("Outlook/Hotmail 只用 +tag 子地址，保留用户名里的点".to_string());
    } else if is_yahoo(domain) {
        notes.push("Yahoo 只用 +tag 子地址".to_string());
    } else if is_icloud(domain) {
        notes.push("iCloud 使用 +tag 子地址".to_string());
    } else {
        notes.push("未知域名：只按通用规则去掉 +tag，没有去点".to_string());
    }
    if local_out.is_empty() {
        return Err("去掉 +tag 后没有剩下用户名".to_string());
    }
    Ok(Normalized {
        address: format!("{local_out}@{domain_out}"),
        notes,
    })
}

/// 页面状态。
pub struct EmailPage {
    input: String,
    result: Option<Normalized>,
    error: String,
    copied: bool,
}

impl EmailPage {
    pub fn new() -> Self {
        Self {
            input: String::new(),
            result: None,
            error: String::new(),
            copied: false,
        }
    }

    /// 重新计算。
    pub fn rebuild(&mut self) {
        self.copied = false;
        if self.input.trim().is_empty() {
            self.result = None;
            self.error.clear();
            return;
        }
        match normalize_email(&self.input) {
            Ok(result) => {
                self.result = Some(result);
                self.error.clear();
            }
            Err(message) => {
                self.result = None;
                self.error = message;
            }
        }
    }

    fn ui_impl(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        ui.column().w_fill().h_fill().gap(9).children(|ui| {
            ui.row().w_fill().items_center().gap(6).children(|ui| {
                if ui.button("示例").ghost().small().clicked() {
                    self.input = "  Zhang.San+work@gmail.com ".to_string();
                    self.rebuild();
                    ui.request_repaint();
                }
                if ui.button("清空").ghost().small().clicked() {
                    self.input.clear();
                    self.rebuild();
                    ui.request_repaint();
                }
                ui.spacer();
                stat(ui, t, "仅用于去重比对，不是认证，也不代表这个邮箱真实存在");
            });

            ui.text("原始邮箱")
                .text_size(font_px(10.0))
                .text_color(t.muted);
            if ui
                .text_input(&mut self.input)
                .mono()
                .w_fill()
                .placeholder("例如 Zhang.San+work@gmail.com")
                .response()
                .changed()
            {
                self.rebuild();
            }

            ui.text("规范化结果")
                .text_size(font_px(10.0))
                .text_color(t.muted);
            let address = self
                .result
                .as_ref()
                .map(|r| r.address.clone())
                .unwrap_or_default();
            ui.text(if address.is_empty() { "—" } else { &address })
                .text_size(font_px(14.0))
                .mono()
                .selectable()
                .text_color(t.text);

            ui.row().w_fill().items_center().gap(10).children(|ui| {
                copy_button(ui, t, &address, &mut self.copied);
                ui.spacer();
            });
            error(ui, t, &self.error);

            if let Some(result) = &self.result {
                ui.column().w_fill().gap(3).children(|ui| {
                    ui.text("做了什么")
                        .text_size(font_px(10.0))
                        .text_color(t.muted);
                    for line in result.notes.iter() {
                        ui.text(format!("· {line}"))
                            .text_size(font_px(10.0))
                            .text_color(t.text);
                    }
                });
            }
            note(
                ui,
                t,
                "Gmail 忽略用户名里的点和 +tag；Outlook、Yahoo、iCloud 忽略 +tag 但保留点；其余域名只做通用去 +tag。",
            );
        });
    }
}

impl Default for EmailPage {
    fn default() -> Self {
        Self::new()
    }
}

impl Page for EmailPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        self.ui_impl(ui, t);
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(EmailPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn gmail_drops_dots_and_tag() {
        let result = normalize_email("  Zhang.San+work@Gmail.com ").unwrap();
        assert_eq!(result.address, "zhangsan@gmail.com");
        assert!(result.notes.iter().any(|n| n.contains("点")));
        assert_eq!(
            normalize_email("a.b.c@gmail.com").unwrap().address,
            "abc@gmail.com"
        );
    }

    #[test]
    fn outlook_keeps_dots_but_drops_tag() {
        assert_eq!(
            normalize_email("First.Last+news@outlook.com")
                .unwrap()
                .address,
            "first.last@outlook.com"
        );
        assert_eq!(
            normalize_email("Foo.Bar+x@yahoo.com").unwrap().address,
            "foo.bar@yahoo.com"
        );
    }

    #[test]
    fn unknown_domain_only_strips_tag() {
        assert_eq!(
            normalize_email("a.b+tag@example.org").unwrap().address,
            "a.b@example.org"
        );
    }

    #[test]
    fn googlemail_becomes_gmail() {
        assert_eq!(
            normalize_email("a.b@googlemail.com").unwrap().address,
            "ab@gmail.com"
        );
    }

    #[test]
    fn invalid_addresses_are_rejected() {
        assert!(normalize_email("").is_err());
        assert!(normalize_email("no-at-sign").is_err());
        assert!(normalize_email("a@@b.com").is_err());
        assert!(normalize_email("@example.com").is_err());
        assert!(normalize_email("a@nodot").is_err());
        assert!(normalize_email("a b@example.com").is_err());
    }

    #[test]
    fn page_reports_error_and_clears_result() {
        let mut page = EmailPage::new();
        page.input = "bad".to_string();
        page.rebuild();
        assert!(page.result.is_none());
        assert!(!page.error.is_empty());
        page.input = "a@gmail.com".to_string();
        page.rebuild();
        assert!(page.error.is_empty());
        assert_eq!(page.result.as_ref().unwrap().address, "a@gmail.com");
    }
}
