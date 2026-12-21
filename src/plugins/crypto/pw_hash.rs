//! bcrypt 密码哈希：按 cost 生成 `$2b$` 哈希，或校验密码与哈希是否匹配。

use cpui::Ui;

use crate::plugins::Page;
use crate::plugins::crypto::shared::{heading, label};
use crate::theme::{Tokens, font_px};

/// bcrypt 允许的 cost 范围（2 的指数）。
pub const MIN_COST: u32 = 4;
pub const MAX_COST: u32 = 12;

/// 生成哈希；cost 越界或密码为空返回中文错误。
pub fn hash(secret: &str, cost: u32) -> Result<String, String> {
    if secret.is_empty() {
        return Err("密码不能为空".to_string());
    }
    if !(MIN_COST..=MAX_COST).contains(&cost) {
        return Err(format!(
            "cost 需在 {MIN_COST}–{MAX_COST} 之间，当前是 {cost}"
        ));
    }
    bcrypt::hash(secret, cost).map_err(|error| format!("生成哈希失败：{error}"))
}

/// 校验密码与哈希；哈希格式不合法时返回中文错误。
pub fn verify(secret: &str, hash_text: &str) -> Result<bool, String> {
    let hash_text = hash_text.trim();
    if hash_text.is_empty() {
        return Err("请填入要校验的 bcrypt 哈希".to_string());
    }
    if !hash_text.starts_with("$2") {
        return Err("这不是 bcrypt 哈希：应以 $2a$、$2b$ 或 $2y$ 开头".to_string());
    }
    bcrypt::verify(secret, hash_text).map_err(|error| format!("校验失败：{error}"))
}

/// bcrypt 只取密码的前 72 字节，超出部分会被忽略，这里给出提醒。
pub fn length_warning(secret: &str) -> Option<String> {
    if secret.len() > 72 {
        Some("密码超过 72 字节，bcrypt 只会用前 72 字节".to_string())
    } else {
        None
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Tab {
    Generate,
    Verify,
}

pub struct PasswordHashPage {
    tab: Tab,
    secret: String,
    cost: u32,
    hash: String,
    check_hash: String,
    check_secret: String,
    verdict: String,
    error: String,
    copied: bool,
}

impl PasswordHashPage {
    pub fn new() -> Self {
        Self {
            tab: Tab::Generate,
            secret: String::new(),
            cost: 10,
            hash: String::new(),
            check_hash: String::new(),
            check_secret: String::new(),
            verdict: String::new(),
            error: String::new(),
            copied: false,
        }
    }

    pub fn generate(&mut self) {
        self.copied = false;
        self.verdict.clear();
        match hash(&self.secret, self.cost) {
            Ok(value) => {
                self.hash = value;
                self.error.clear();
            }
            Err(message) => {
                self.hash.clear();
                self.error = message;
            }
        }
    }

    pub fn check(&mut self) {
        self.verdict.clear();
        match verify(&self.check_secret, &self.check_hash) {
            Ok(true) => {
                self.verdict = "匹配：这个哈希就是这个密码生成的".to_string();
                self.error.clear();
            }
            Ok(false) => {
                self.verdict = "不匹配：密码与哈希不是一对".to_string();
                self.error.clear();
            }
            Err(message) => {
                self.error = message;
            }
        }
    }
}

impl Page for PasswordHashPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        let mut run = false;
        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            ui.row().items_center().gap(6).children(|ui| {
                for (tab, name) in [(Tab::Generate, "生成哈希"), (Tab::Verify, "校验密码")] {
                    if crate::plugins::kit::chip(ui, t, name, self.tab == tab) {
                        self.tab = tab;
                        self.error.clear();
                        self.verdict.clear();
                        ui.request_repaint();
                    }
                }
            });

            match self.tab {
                Tab::Generate => {
                    ui.row().w_fill().items_end().gap(12).children(|ui| {
                        ui.column().w_fill().gap(4).children(|ui| {
                            label(ui, t, "密码");
                            ui.text_input(&mut self.secret)
                                .w_fill()
                                .placeholder("要哈希的密码")
                                .revealable();
                        });
                        ui.column().gap(4).children(|ui| {
                            label(ui, t, "cost");
                            ui.number_input(&mut self.cost, MIN_COST..=MAX_COST).w(90);
                        });
                        if ui.button("生成").primary().small().clicked() {
                            run = true;
                        }
                    });
                    if let Some(warning) = length_warning(&self.secret) {
                        ui.text(warning).text_size(font_px(9.0)).text_color(t.danger);
                    }
                    label(ui, t, "哈希结果");
                    ui.text_input(&mut self.hash)
                        .multiline(3)
                        .mono()
                        .read_only()
                        .w_fill()
                        .placeholder("点「生成」得到 $2b$ 开头的哈希");
                    ui.row().items_center().gap(10).children(|ui| {
                        if ui.button("复制哈希").small().clicked() {
                            ui.copy_text(self.hash.clone());
                            self.copied = true;
                            ui.request_repaint();
                        }
                        if self.copied {
                            ui.text("已复制到剪贴板")
                                .text_size(font_px(9.0))
                                .text_color(t.link);
                        }
                        ui.spacer();
                        ui.text(format!("cost {} · 每加 1，耗时约翻倍", self.cost))
                            .text_size(font_px(9.0))
                            .text_color(t.muted);
                    });
                }
                Tab::Verify => {
                    ui.column().w_fill().gap(4).children(|ui| {
                        label(ui, t, "bcrypt 哈希");
                        ui.text_input(&mut self.check_hash)
                            .multiline(2)
                            .mono()
                            .w_fill()
                            .placeholder("$2b$10$...");
                    });
                    ui.row().w_fill().items_end().gap(12).children(|ui| {
                        ui.column().w_fill().gap(4).children(|ui| {
                            label(ui, t, "待校验密码");
                            ui.text_input(&mut self.check_secret)
                                .w_fill()
                                .placeholder("输入要验证的密码")
                                .revealable();
                        });
                        if ui.button("校验").primary().small().clicked() {
                            run = true;
                        }
                    });
                    if !self.verdict.is_empty() {
                        let ok = self.verdict.starts_with("匹配");
                        ui.text(&self.verdict)
                            .text_size(font_px(11.0))
                            .text_color(if ok { t.ok } else { t.danger });
                    }
                }
            }

            if !self.error.is_empty() {
                ui.text(&self.error).text_size(font_px(10.0)).text_color(t.danger);
            }
            ui.spacer();
            heading(ui, t, "说明");
            ui.text("bcrypt 自带随机盐，同一个密码每次生成的哈希都不同；cost 越大越慢，也越难被暴力破解。")
                .text_size(font_px(9.0))
                .text_color(t.muted);
            ui.text("哈希与校验都在本机完成，密码不会离开这台电脑。")
                .text_size(font_px(9.0))
                .text_color(t.muted);
        });
        if run {
            match self.tab {
                Tab::Generate => self.generate(),
                Tab::Verify => self.check(),
            }
            ui.request_repaint();
        }
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(PasswordHashPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_then_verify_round_trip() {
        // cost 4 是允许的最低档，测试里跑得快。
        let value = hash("hunter2", 4).expect("应当生成哈希");
        assert!(value.starts_with("$2b$04$") || value.starts_with("$2a$04$"));
        assert!(verify("hunter2", &value).expect("校验应当成功"));
        assert!(!verify("hunter3", &value).expect("校验应当成功但不匹配"));
    }

    #[test]
    fn rejects_bad_cost_and_empty_secret() {
        let message = hash("x", 3).expect_err("cost 过小要报错");
        assert!(message.contains("cost 需在 4–12"));
        let message = hash("x", 13).expect_err("cost 过大要报错");
        assert!(message.contains("cost 需在 4–12"));
        let message = hash("", 10).expect_err("空密码要报错");
        assert!(message.contains("密码不能为空"));
    }

    #[test]
    fn rejects_malformed_hash_text() {
        let message = verify("pw", "").expect_err("空哈希要报错");
        assert!(message.contains("请填入"));
        let message = verify("pw", "not-a-hash").expect_err("非 bcrypt 要报错");
        assert!(message.contains("这不是 bcrypt 哈希"));
    }

    #[test]
    fn warns_about_72_byte_limit() {
        assert!(length_warning(&"a".repeat(72)).is_none());
        assert!(length_warning(&"a".repeat(73)).is_some());
    }
}
