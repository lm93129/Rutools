//! 随机端口生成器：在 1024–65535 之间挑选不重复的端口号，方便填配置。

use std::collections::BTreeSet;

use cpui::Ui;
use rand::Rng;

use crate::plugins::Page;
use crate::plugins::kit::{chip, copy_button, error, note, stat};
use crate::theme::{Tokens, font_px};

/// 端口下限：1024 以下属于系统保留段，普通服务不该占用。
pub const MIN_PORT: u32 = 1024;
/// 端口上限。
pub const MAX_PORT: u32 = 65535;
/// 一次最多生成多少个。
pub const MAX_COUNT: u32 = 50;

/// 解析用户输入的数量：只接受 1–50 的整数。
pub fn parse_count(input: &str) -> Result<u32, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("请填写生成数量".to_string());
    }
    let value: u32 = trimmed
        .parse()
        .map_err(|_| format!("「{trimmed}」不是整数，请填 1–50"))?;
    if value == 0 {
        return Err("数量至少为 1".to_string());
    }
    if value > MAX_COUNT {
        return Err(format!("数量最多 {MAX_COUNT} 个"));
    }
    Ok(value)
}

/// 从可用区间里挑 `count` 个互不相同的端口，升序返回。
///
/// 数量超过区间容量时按容量截断，不会无限循环。
pub fn pick_unique<R: Rng>(rng: &mut R, count: usize) -> Vec<u32> {
    let capacity = (MAX_PORT - MIN_PORT + 1) as usize;
    let want = count.min(capacity);
    let mut picked = BTreeSet::new();
    while picked.len() < want {
        picked.insert(rng.gen_range(MIN_PORT..=MAX_PORT));
    }
    picked.into_iter().collect()
}

/// 结果按一行一个输出。
pub fn format_lines(ports: &[u32]) -> String {
    ports
        .iter()
        .map(|p| p.to_string())
        .collect::<Vec<_>>()
        .join("\n")
}

/// 结果按逗号列表输出，方便直接粘进配置。
pub fn format_csv(ports: &[u32]) -> String {
    ports
        .iter()
        .map(|p| p.to_string())
        .collect::<Vec<_>>()
        .join(", ")
}

/// 页面状态。
pub struct RandomPortPage {
    count_text: String,
    ports: Vec<u32>,
    csv: bool,
    error: String,
    copied: bool,
}

impl RandomPortPage {
    pub fn new() -> Self {
        Self {
            count_text: "10".to_string(),
            ports: Vec::new(),
            csv: false,
            error: String::new(),
            copied: false,
        }
    }

    /// 按当前数量重新生成；数量非法时把原因写进 `error`。
    pub fn generate(&mut self) {
        self.copied = false;
        match parse_count(&self.count_text) {
            Ok(count) => {
                self.ports = pick_unique(&mut rand::thread_rng(), count as usize);
                self.error.clear();
            }
            Err(message) => {
                self.ports.clear();
                self.error = message;
            }
        }
    }

    fn output(&self) -> String {
        if self.csv {
            format_csv(&self.ports)
        } else {
            format_lines(&self.ports)
        }
    }

    fn ui_impl(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        ui.column().w_fill().h_fill().gap(9).children(|ui| {
            ui.row().w_fill().items_center().gap(6).children(|ui| {
                ui.text("数量").text_size(font_px(10.0)).text_color(t.muted);
                if ui.text_input(&mut self.count_text).small().w(72).changed() {
                    self.generate();
                }
                for preset in [5u32, 10, 20, 50] {
                    let active = self.count_text.trim() == preset.to_string();
                    if chip(ui, t, &preset.to_string(), active) {
                        self.count_text = preset.to_string();
                        self.generate();
                        ui.request_repaint();
                    }
                }
                ui.spacer();
                if ui.button("生成").primary().small().clicked() {
                    self.generate();
                    ui.request_repaint();
                }
                if ui.button("清空").ghost().small().clicked() {
                    self.ports.clear();
                    self.error.clear();
                    self.copied = false;
                    ui.request_repaint();
                }
            });

            ui.row().w_fill().items_center().gap(6).children(|ui| {
                if chip(ui, t, "一行一个", !self.csv) {
                    self.csv = false;
                }
                if chip(ui, t, "逗号分隔", self.csv) {
                    self.csv = true;
                }
                ui.spacer();
                stat(
                    ui,
                    t,
                    &format!("取值范围 {MIN_PORT}–{MAX_PORT}，最多 {MAX_COUNT} 个，结果已去重排序"),
                );
            });

            ui.text("端口列表")
                .text_size(font_px(10.0))
                .text_color(t.muted);
            let mut output = self.output();
            ui.text_input(&mut output)
                .multiline(16)
                .read_only()
                .mono()
                .w_fill()
                .h_fill()
                .placeholder("点「生成」后这里会出现端口");

            let text = self.output();
            ui.row().w_fill().items_center().gap(10).children(|ui| {
                copy_button(ui, t, &text, &mut self.copied);
                ui.spacer();
                if !self.ports.is_empty() {
                    stat(ui, t, &format!("共 {} 个端口", self.ports.len()));
                }
            });
            error(ui, t, &self.error);
            note(
                ui,
                t,
                "这些只是随机挑出的号码，不代表本机真的空闲；起服务前请确认端口未被占用。",
            );
        });
    }
}

impl Default for RandomPortPage {
    fn default() -> Self {
        Self::new()
    }
}

impl Page for RandomPortPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        self.ui_impl(ui, t);
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(RandomPortPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;
    use rand::rngs::StdRng;

    #[test]
    fn picks_sorted_unique_ports_in_range() {
        let mut rng = StdRng::seed_from_u64(7);
        let ports = pick_unique(&mut rng, 50);
        assert_eq!(ports.len(), 50);
        assert!(ports.windows(2).all(|w| w[0] < w[1]), "结果未去重排序");
        assert!(ports.iter().all(|p| (MIN_PORT..=MAX_PORT).contains(p)));
    }

    #[test]
    fn count_bounds_are_enforced() {
        assert_eq!(parse_count("1").unwrap(), 1);
        assert_eq!(parse_count(" 50 ").unwrap(), 50);
        assert!(parse_count("0").is_err());
        assert!(parse_count("51").is_err());
        assert!(parse_count("abc").is_err());
        assert!(parse_count("").is_err());
        assert!(parse_count("1.5").is_err());
    }

    #[test]
    fn formats_both_ways() {
        assert_eq!(format_lines(&[8080, 9001]), "8080\n9001");
        assert_eq!(format_csv(&[8080, 9001]), "8080, 9001");
        assert_eq!(format_lines(&[]), "");
    }

    #[test]
    fn invalid_count_clears_ports_and_sets_error() {
        let mut page = RandomPortPage::new();
        page.count_text = "99".to_string();
        page.generate();
        assert!(page.ports.is_empty());
        assert!(!page.error.is_empty());
        page.count_text = "3".to_string();
        page.generate();
        assert_eq!(page.ports.len(), 3);
        assert!(page.error.is_empty());
    }
}
