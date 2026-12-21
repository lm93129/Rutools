//! IPv4 子网计算器：CIDR 或“地址 + 掩码”推导网络地址、广播、可用主机范围与类别。

use cpui::Ui;

use crate::plugins::Page;
use crate::plugins::kit::{error, note, section};
use crate::plugins::network::ipv4_address::{format_ipv4, parse_ipv4};
use crate::theme::{Tokens, font_px};

/// 子网计算结果。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SubnetInfo {
    pub address: u32,
    pub prefix: u8,
    pub network: u32,
    /// /31 与 /32 没有广播地址。
    pub broadcast: Option<u32>,
    pub mask: u32,
    pub wildcard: u32,
    pub first_host: u32,
    pub last_host: u32,
    pub usable_hosts: u64,
    pub total_addresses: u64,
    pub class: &'static str,
    pub scope: &'static str,
}

/// 前缀长度对应的子网掩码。
pub fn mask_from_prefix(prefix: u8) -> u32 {
    if prefix == 0 {
        0
    } else {
        u32::MAX << (32 - prefix as u32)
    }
}

/// 子网掩码反推前缀长度；掩码必须连续。
pub fn prefix_from_mask(mask: u32) -> Result<u8, String> {
    let ones = mask.count_ones();
    let expected = mask_from_prefix(ones as u8);
    if mask != expected {
        return Err(format!(
            "子网掩码 {} 不连续：必须是左侧连续的 1 后接连续的 0",
            format_ipv4(mask)
        ));
    }
    Ok(ones as u8)
}

/// 解析前缀长度（`/24`、`24`）或点分掩码。
pub fn parse_prefix(mask: &str) -> Result<u8, String> {
    let text = mask.trim().trim_start_matches('/');
    if text.is_empty() {
        return Err("斜杠后缺少前缀长度或掩码".to_string());
    }
    if text.contains('.') {
        return prefix_from_mask(parse_ipv4(text)?);
    }
    let prefix: u8 = text
        .parse()
        .map_err(|_| format!("前缀长度必须是 0–32 的整数：{text}"))?;
    if prefix > 32 {
        return Err(format!("前缀长度 {prefix} 超出 0–32 的范围"));
    }
    Ok(prefix)
}

/// 解析输入：`a.b.c.d/n`、`a.b.c.d/掩码`、`a.b.c.d 掩码`，只给地址时按 /32。
pub fn parse_target(input: &str) -> Result<(u32, u8), String> {
    let text = input.trim();
    if text.is_empty() {
        return Err("请输入 CIDR 或地址与掩码".to_string());
    }
    if let Some((addr, mask)) = text.split_once('/') {
        return Ok((parse_ipv4(addr)?, parse_prefix(mask)?));
    }
    let mut fields = text.split_whitespace();
    let addr = fields.next().unwrap_or_default();
    match fields.next() {
        Some(mask) => {
            if fields.next().is_some() {
                return Err(format!("「{text}」包含多余内容，只接受地址与一个掩码"));
            }
            Ok((parse_ipv4(addr)?, parse_prefix(mask)?))
        }
        None => Ok((parse_ipv4(addr)?, 32)),
    }
}

/// 按首个八位组给出传统 A–E 类别。
pub fn ipv4_class(address: u32) -> &'static str {
    match address >> 24 {
        0 => "保留（0/8 本网络）",
        1..=126 => "A 类",
        127 => "回环（127/8）",
        128..=191 => "B 类",
        192..=223 => "C 类",
        224..=239 => "D 类（组播）",
        _ => "E 类（保留）",
    }
}

/// 按 RFC 1918 / RFC 5735 / RFC 6598 判断地址用途。
pub fn ipv4_scope(address: u32) -> &'static str {
    let inside = |prefix: u8, net: u32| address & mask_from_prefix(prefix) == net;
    if inside(8, 10 << 24)
        || inside(12, (172 << 24) | (16 << 16))
        || inside(16, (192 << 24) | (168 << 16))
    {
        "私有地址（RFC 1918）"
    } else if inside(8, 127 << 24) {
        "回环地址"
    } else if inside(16, (169 << 24) | (254 << 16)) {
        "链路本地（APIPA）"
    } else if inside(10, (100 << 24) | (64 << 16)) {
        "运营商级 NAT（RFC 6598）"
    } else if inside(4, 224 << 24) {
        "组播地址"
    } else if inside(4, 240 << 24) {
        "保留地址"
    } else if inside(8, 0) {
        "保留（0/8 本网络）"
    } else {
        "公网地址"
    }
}

/// 计算子网信息。
pub fn compute(input: &str) -> Result<SubnetInfo, String> {
    let (address, prefix) = parse_target(input)?;
    let mask = mask_from_prefix(prefix);
    let network = address & mask;
    let wildcard = !mask;
    let last = network | wildcard;
    let total_addresses = 1u64 << (32 - prefix as u32);
    let (usable_hosts, first_host, last_host, broadcast) = match prefix {
        32 => (1, network, network, None),
        31 => (2, network, last, None),
        _ => (total_addresses - 2, network + 1, last - 1, Some(last)),
    };
    Ok(SubnetInfo {
        address,
        prefix,
        network,
        broadcast,
        mask,
        wildcard,
        first_host,
        last_host,
        usable_hosts,
        total_addresses,
        class: ipv4_class(address),
        scope: ipv4_scope(address),
    })
}

impl SubnetInfo {
    /// 结果表格的行：标签与值。
    pub fn rows(&self) -> Vec<(&'static str, String)> {
        vec![
            ("输入地址", format_ipv4(self.address)),
            ("网络地址", format_ipv4(self.network)),
            (
                "广播地址",
                match self.broadcast {
                    Some(value) => format_ipv4(value),
                    None => "无（/31 与 /32 没有广播地址）".to_string(),
                },
            ),
            ("子网掩码", format_ipv4(self.mask)),
            ("反掩码（wildcard）", format_ipv4(self.wildcard)),
            ("前缀长度", format!("/{}", self.prefix)),
            ("掩码二进制", binary_mask(self.mask)),
            ("首个可用主机", format_ipv4(self.first_host)),
            ("末个可用主机", format_ipv4(self.last_host)),
            ("可用主机数", self.usable_hosts.to_string()),
            ("地址总数", self.total_addresses.to_string()),
            ("地址类别", self.class.to_string()),
            ("地址用途", self.scope.to_string()),
        ]
    }
}

/// 掩码展开成点分的 8 位二进制。
pub fn binary_mask(mask: u32) -> String {
    let bits = format!("{mask:032b}");
    bits.as_bytes()
        .chunks(8)
        .map(|chunk| String::from_utf8_lossy(chunk).to_string())
        .collect::<Vec<_>>()
        .join(".")
}

/// 子网计算页面状态。
pub struct SubnetPage {
    input: String,
    result: Option<SubnetInfo>,
    error: String,
    copied: bool,
}

impl SubnetPage {
    pub fn new() -> Self {
        let mut page = Self {
            input: "192.168.1.10/24".to_string(),
            result: None,
            error: String::new(),
            copied: false,
        };
        page.refresh();
        page
    }

    fn refresh(&mut self) {
        self.copied = false;
        if self.input.trim().is_empty() {
            self.result = None;
            self.error.clear();
            return;
        }
        match compute(&self.input) {
            Ok(info) => {
                self.result = Some(info);
                self.error.clear();
            }
            Err(message) => {
                self.result = None;
                self.error = message;
            }
        }
    }

    fn load(&mut self, text: &str) {
        self.input = text.to_string();
        self.refresh();
    }

    /// 切换到相邻的等长子网。
    fn step(&mut self, forward: bool) {
        let (prefix, current, total) = match &self.result {
            Some(info) => (info.prefix, info.network as u64, info.total_addresses),
            None => return,
        };
        let next = if forward {
            current + total
        } else {
            match current.checked_sub(total) {
                Some(value) => value,
                None => return,
            }
        };
        if next > u32::MAX as u64 {
            return;
        }
        self.input = format!("{}/{}", format_ipv4(next as u32), prefix);
        self.refresh();
    }
}

fn result_row(ui: &mut Ui<'_>, t: &Tokens, label: &str, value: &str, copied: &mut bool) {
    ui.row().w_fill().items_center().gap(10).children(|ui| {
        ui.column().w(132.0).children(|ui| {
            ui.text(label).text_size(font_px(10.0)).text_color(t.muted);
        });
        ui.column().w_fill().children(|ui| {
            ui.text(value)
                .mono()
                .text_size(font_px(12.0))
                .text_color(t.text)
                .truncate();
        });
        if ui.button("复制").ghost().small().clicked() {
            ui.copy_text(value.to_string());
            *copied = true;
        }
    });
}

impl Page for SubnetPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            ui.text("CIDR 或「地址 + 掩码」")
                .text_size(font_px(10.0))
                .text_color(t.muted);
            let input = ui
                .text_input(&mut self.input)
                .w_fill()
                .placeholder("192.168.1.10/24 或 192.168.1.10 255.255.255.0")
                .response();
            if input.changed() {
                self.refresh();
            }
            if input.hovered() {
                ui.set_cursor(cpui::CursorIcon::Text);
            }
            ui.row().w_fill().items_center().gap(6).children(|ui| {
                if ui.button("示例").ghost().small().clicked() {
                    self.load("192.168.1.10/24");
                    ui.request_repaint();
                }
                if ui.button("清空").ghost().small().clicked() {
                    self.input.clear();
                    self.refresh();
                    ui.request_repaint();
                }
                ui.spacer();
                if self.result.is_some() {
                    if ui.button("上一子网").small().clicked() {
                        self.step(false);
                        ui.request_repaint();
                    }
                    if ui.button("下一子网").small().clicked() {
                        self.step(true);
                        ui.request_repaint();
                    }
                }
            });
            error(ui, t, &self.error);

            let rows = self
                .result
                .as_ref()
                .map(|info| info.rows())
                .unwrap_or_default();
            if rows.is_empty() {
                note(
                    ui,
                    t,
                    "输入后即时给出网络地址、广播、掩码、可用主机范围与地址类别。",
                );
                return;
            }
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                section(ui, t, "计算结果");
                ui.spacer();
                if ui.button("复制全部").small().clicked() {
                    let text = rows
                        .iter()
                        .map(|(label, value)| format!("{label}：{value}"))
                        .collect::<Vec<_>>()
                        .join("\n");
                    ui.copy_text(text);
                    self.copied = true;
                }
                if self.copied {
                    ui.text("已复制").text_size(font_px(9.0)).text_color(t.link);
                }
            });
            ui.scroll().w_fill().h_fill().children(|ui| {
                ui.column().w_fill().gap(3).children(|ui| {
                    for (label, value) in rows {
                        result_row(ui, t, label, &value, &mut self.copied);
                    }
                });
            });
        });
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(SubnetPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn standard_24_subnet() {
        let info = compute("192.168.1.10/24").unwrap();
        assert_eq!(info.network, 0xC0A80100);
        assert_eq!(info.broadcast, Some(0xC0A801FF));
        assert_eq!(format_ipv4(info.mask), "255.255.255.0");
        assert_eq!(format_ipv4(info.wildcard), "0.0.0.255");
        assert_eq!(format_ipv4(info.first_host), "192.168.1.1");
        assert_eq!(format_ipv4(info.last_host), "192.168.1.254");
        assert_eq!(info.usable_hosts, 254);
        assert_eq!(info.total_addresses, 256);
        assert_eq!(info.class, "C 类");
        assert_eq!(info.scope, "私有地址（RFC 1918）");
        assert_eq!(
            binary_mask(info.mask),
            "11111111.11111111.11111111.00000000"
        );
    }

    #[test]
    fn dotted_mask_and_class_a() {
        let info = compute("10.1.2.3 255.0.0.0").unwrap();
        assert_eq!(info.prefix, 8);
        assert_eq!(format_ipv4(info.network), "10.0.0.0");
        assert_eq!(info.usable_hosts, 16_777_214);
        assert_eq!(info.class, "A 类");
        let slash = compute("10.1.2.3/255.0.0.0").unwrap();
        assert_eq!(slash.prefix, 8);
    }

    #[test]
    fn host_and_point_to_point_prefixes() {
        let single = compute("203.0.113.5/32").unwrap();
        assert_eq!(single.broadcast, None);
        assert_eq!(single.usable_hosts, 1);
        assert_eq!(single.first_host, single.address);
        let pair = compute("203.0.113.4/31").unwrap();
        assert_eq!(pair.broadcast, None);
        assert_eq!(pair.usable_hosts, 2);
        assert_eq!(format_ipv4(pair.last_host), "203.0.113.5");
    }

    #[test]
    fn invalid_mask_or_address_is_rejected() {
        assert!(compute("192.168.1.1/33").is_err());
        assert!(compute("192.168.1.256/24").is_err());
        assert!(compute("192.168.1.1/255.0.255.0").is_err());
        assert!(compute("").is_err());
        assert!(compute("10.0.0.1/24 extra").is_err());
    }
}
