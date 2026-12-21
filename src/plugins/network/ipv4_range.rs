//! IPv4 范围展开：把起止地址聚合为最简 CIDR 列表，并统计地址总数。

use cpui::Ui;

use crate::plugins::Page;
use crate::plugins::kit::{error, note, section};
use crate::plugins::network::ipv4_address::{format_ipv4, parse_ipv4};
use crate::theme::{Tokens, font_px};

/// 一个 CIDR 块。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CidrBlock {
    pub network: u32,
    pub prefix: u8,
    pub size: u64,
}

impl CidrBlock {
    pub fn text(&self) -> String {
        format!("{}/{}", format_ipv4(self.network), self.prefix)
    }
}

/// 起止地址的地址总数。
pub fn range_count(start: u32, end: u32) -> Result<u64, String> {
    if end < start {
        return Err(format!(
            "结束地址 {} 小于起始地址 {}；请交换起止地址后再计算",
            format_ipv4(end),
            format_ipv4(start)
        ));
    }
    Ok(end as u64 - start as u64 + 1)
}

/// 聚合算法：每次取当前地址可对齐且不超过剩余长度的最大块。
pub fn range_to_cidrs(start: u32, end: u32) -> Result<Vec<CidrBlock>, String> {
    range_count(start, end)?;
    let end = end as u64;
    let mut current = start as u64;
    let mut blocks = Vec::new();
    while current <= end {
        // 当前地址在二进制下末尾连续 0 的个数，决定块的最大对齐。
        let align = if current == 0 {
            32
        } else {
            current.trailing_zeros().min(32)
        };
        let remaining = end - current + 1;
        let mut bits = 0u32;
        while bits < align && (1u64 << (bits + 1)) <= remaining {
            bits += 1;
        }
        let size = 1u64 << bits;
        blocks.push(CidrBlock {
            network: current as u32,
            prefix: (32 - bits) as u8,
            size,
        });
        current += size;
    }
    Ok(blocks)
}

/// 范围展开的完整结果。
#[derive(Clone, Debug)]
pub struct RangeResult {
    pub start: u32,
    pub end: u32,
    pub count: u64,
    pub blocks: Vec<CidrBlock>,
}

/// 解析两个地址并展开。
pub fn compute(start_text: &str, end_text: &str) -> Result<RangeResult, String> {
    let start = parse_ipv4(start_text)?;
    let end = parse_ipv4(end_text)?;
    let count = range_count(start, end)?;
    let blocks = range_to_cidrs(start, end)?;
    Ok(RangeResult {
        start,
        end,
        count,
        blocks,
    })
}

impl RangeResult {
    /// 每行一个 CIDR。
    pub fn lines(&self) -> Vec<String> {
        self.blocks.iter().map(|block| block.text()).collect()
    }

    pub fn joined(&self) -> String {
        self.lines().join("\n")
    }
}

/// 范围展开页面。
pub struct RangePage {
    start: String,
    end: String,
    result: Option<RangeResult>,
    error: String,
    copied: bool,
}

impl RangePage {
    pub fn new() -> Self {
        let mut page = Self {
            start: "192.168.1.1".to_string(),
            end: "192.168.1.6".to_string(),
            result: None,
            error: String::new(),
            copied: false,
        };
        page.refresh();
        page
    }

    fn refresh(&mut self) {
        self.copied = false;
        if self.start.trim().is_empty() || self.end.trim().is_empty() {
            self.result = None;
            self.error.clear();
            return;
        }
        match compute(&self.start, &self.end) {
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

    fn swap(&mut self) {
        std::mem::swap(&mut self.start, &mut self.end);
        self.refresh();
    }
}

impl Page for RangePage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            ui.row().w_fill().gap(10).children(|ui| {
                ui.column().w_fill().gap(4).children(|ui| {
                    ui.text("起始地址")
                        .text_size(font_px(10.0))
                        .text_color(t.muted);
                    let resp = ui
                        .text_input(&mut self.start)
                        .w_fill()
                        .placeholder("192.168.1.1")
                        .response();
                    if resp.changed() {
                        self.refresh();
                    }
                });
                ui.column().w_fill().gap(4).children(|ui| {
                    ui.text("结束地址")
                        .text_size(font_px(10.0))
                        .text_color(t.muted);
                    let resp = ui
                        .text_input(&mut self.end)
                        .w_fill()
                        .placeholder("192.168.1.6")
                        .response();
                    if resp.changed() {
                        self.refresh();
                    }
                });
            });
            ui.row().w_fill().items_center().gap(6).children(|ui| {
                if ui.button("交换起止").small().clicked() {
                    self.swap();
                    ui.request_repaint();
                }
                if ui.button("示例").ghost().small().clicked() {
                    self.start = "192.168.1.1".to_string();
                    self.end = "192.168.1.6".to_string();
                    self.refresh();
                    ui.request_repaint();
                }
                if ui.button("清空").ghost().small().clicked() {
                    self.start.clear();
                    self.end.clear();
                    self.refresh();
                    ui.request_repaint();
                }
            });
            error(ui, t, &self.error);

            let Some(result) = self.result.clone() else {
                note(ui, t, "输入起止地址后聚合为最少数量的 CIDR 块。");
                return;
            };

            ui.row().w_fill().items_center().gap(8).children(|ui| {
                section(ui, t, "聚合结果");
                ui.spacer();
                if ui.button("复制 CIDR 列表").small().clicked() {
                    ui.copy_text(result.joined());
                    self.copied = true;
                }
                if self.copied {
                    ui.text("已复制").text_size(font_px(9.0)).text_color(t.link);
                }
            });

            ui.row().w_fill().gap(16).children(|ui| {
                ui.text(format!(
                    "范围 {} – {}",
                    format_ipv4(result.start),
                    format_ipv4(result.end)
                ))
                .mono()
                .text_size(font_px(11.0))
                .text_color(t.text);
                ui.text(format!("地址总数 {}", result.count))
                    .text_size(font_px(11.0))
                    .text_color(t.muted);
                ui.text(format!("CIDR {} 块", result.blocks.len()))
                    .text_size(font_px(11.0))
                    .text_color(t.muted);
            });

            let lines = result.lines();
            ui.scroll().w_fill().h_fill().children(|ui| {
                ui.column().w_fill().gap(2).children(|ui| {
                    for line in lines {
                        ui.row().w_fill().items_center().gap(10).children(|ui| {
                            ui.text(line.clone())
                                .mono()
                                .text_size(font_px(12.0))
                                .text_color(t.text);
                            ui.spacer();
                            if ui.button("复制").ghost().small().clicked() {
                                ui.copy_text(line.clone());
                            }
                        });
                    }
                });
            });
        });
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(RangePage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aggregates_small_range() {
        let blocks = range_to_cidrs(0xC0A80101, 0xC0A80106).unwrap();
        let texts: Vec<String> = blocks.iter().map(|b| b.text()).collect();
        assert_eq!(
            texts,
            vec![
                "192.168.1.1/32".to_string(),
                "192.168.1.2/31".to_string(),
                "192.168.1.4/31".to_string(),
                "192.168.1.6/32".to_string(),
            ]
        );
        assert_eq!(range_count(0xC0A80101, 0xC0A80106).unwrap(), 6);
        let covered: u64 = blocks.iter().map(|b| b.size).sum();
        assert_eq!(covered, 6);
    }

    #[test]
    fn aligned_range_becomes_one_block() {
        let blocks = range_to_cidrs(0x0A000000, 0x0A0000FF).unwrap();
        assert_eq!(blocks.len(), 1);
        assert_eq!(blocks[0].text(), "10.0.0.0/24");
        assert_eq!(blocks[0].network as u64 + blocks[0].size - 1, 0x0A0000FF);
        let all = range_to_cidrs(0, u32::MAX).unwrap();
        assert_eq!(all.len(), 1);
        assert_eq!(all[0].text(), "0.0.0.0/0");
    }

    #[test]
    fn reversed_range_is_rejected() {
        let err = range_to_cidrs(0xC0A80106, 0xC0A80101).unwrap_err();
        assert!(err.contains("小于起始地址"));
        assert!(compute("192.168.1.6", "192.168.1.1").is_err());
        assert!(compute("192.168.1.1", "abc").is_err());
    }
}
