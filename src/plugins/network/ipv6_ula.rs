//! IPv6 ULA 生成：按 RFC 4193 组合 fd + 40 位 Global ID + 16 位子网 + 64 位接口标识。

use std::net::Ipv6Addr;

use cpui::Ui;
use rand::Rng;

use crate::plugins::Page;
use crate::plugins::kit::{error, note, section};
use crate::theme::{Tokens, font_px};

/// RFC 4193 规定的 ULA 前缀 fd00::/8。
pub const ULA_PREFIX: u8 = 0xFD;

/// 40 位 Global ID 的上限。
pub const MAX_GLOBAL_ID: u64 = (1 << 40) - 1;

/// 由各字段拼出 128 位地址。
pub fn compose(global_id: u64, subnet: u16, interface_id: u64) -> Result<Ipv6Addr, String> {
    if global_id > MAX_GLOBAL_ID {
        return Err(format!(
            "Global ID 是 40 位，最大 {MAX_GLOBAL_ID}，当前 {global_id} 超范围"
        ));
    }
    let mut segments = [0u16; 8];
    segments[0] = ((ULA_PREFIX as u16) << 8) | ((global_id >> 32) as u16 & 0xFF);
    segments[1] = (global_id >> 16) as u16;
    segments[2] = global_id as u16;
    segments[3] = subnet;
    segments[4] = (interface_id >> 48) as u16;
    segments[5] = (interface_id >> 32) as u16;
    segments[6] = (interface_id >> 16) as u16;
    segments[7] = interface_id as u16;
    Ok(Ipv6Addr::new(
        segments[0],
        segments[1],
        segments[2],
        segments[3],
        segments[4],
        segments[5],
        segments[6],
        segments[7],
    ))
}

/// 完整 8 组、每组 4 位小写十六进制，不带压缩。
pub fn full_form(address: &Ipv6Addr) -> String {
    address
        .segments()
        .iter()
        .map(|segment| format!("{segment:04x}"))
        .collect::<Vec<_>>()
        .join(":")
}

/// RFC 5952 压缩形式（省略最长的一段连续 0）。
pub fn compressed_form(address: &Ipv6Addr) -> String {
    address.to_string()
}

/// 随机生成：40 位 Global ID、16 位子网、64 位接口标识。
pub fn random_ula<R: Rng>(rng: &mut R) -> Ipv6Addr {
    let global_id = rng.r#gen::<u64>() & MAX_GLOBAL_ID;
    let subnet = rng.r#gen::<u16>();
    let interface_id = rng.r#gen::<u64>();
    compose(global_id, subnet, interface_id).unwrap_or(Ipv6Addr::LOCALHOST)
}

/// 解析用户输入的十六进制字段，容忍冒号与空格。
pub fn parse_hex_field(input: &str, bits: u32, label: &str) -> Result<u64, String> {
    let text: String = input
        .chars()
        .filter(|c| *c != ':' && *c != '-' && *c != '.' && !c.is_whitespace())
        .collect();
    if text.is_empty() {
        return Err(format!("请输入 {label}"));
    }
    if !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("{label} 含非十六进制字符：{text}"));
    }
    let max_digits = bits.div_ceil(4) as usize;
    if text.len() > max_digits {
        return Err(format!(
            "{label} 只有 {bits} 位（最多 {max_digits} 个十六进制字符），当前 {} 位",
            text.len()
        ));
    }
    u64::from_str_radix(&text, 16).map_err(|_| format!("{label}「{text}」无法解析"))
}

/// 一次生成的结果集合。
#[derive(Clone, Debug)]
pub struct UlaResult {
    pub address: Ipv6Addr,
    pub global_id: u64,
    pub subnet: u16,
    pub interface_id: u64,
}

impl UlaResult {
    pub fn prefix48(&self) -> String {
        let full = full_form(&self.address);
        let groups: Vec<&str> = full.split(':').collect();
        format!("{}::/48", groups[..3].join(":"))
    }

    pub fn first_routable(&self) -> String {
        format!("{}:0::/64", self.prefix48().trim_end_matches("::/48"))
    }

    pub fn last_routable(&self) -> String {
        format!("{}:ffff::/64", self.prefix48().trim_end_matches("::/48"))
    }

    pub fn rows(&self) -> Vec<(&'static str, String)> {
        vec![
            ("ULA 前缀（/48）", self.prefix48()),
            ("压缩形式", compressed_form(&self.address)),
            ("完整形式", full_form(&self.address)),
            ("Global ID（40 位）", format!("{:010x}", self.global_id)),
            ("子网（16 位）", format!("{:04x}", self.subnet)),
            ("接口标识（64 位）", format!("{:016x}", self.interface_id)),
            ("首个可路由 /64", self.first_routable()),
            ("末个可路由 /64", self.last_routable()),
        ]
    }
}

/// ULA 页面。
pub struct UlaPage {
    global_id: String,
    subnet: String,
    interface_id: String,
    result: Option<UlaResult>,
    error: String,
    copied: bool,
}

impl UlaPage {
    pub fn new() -> Self {
        let mut page = Self {
            global_id: String::new(),
            subnet: String::new(),
            interface_id: String::new(),
            result: None,
            error: String::new(),
            copied: false,
        };
        page.randomize();
        page
    }

    fn apply(&mut self, global_id: u64, subnet: u16, interface_id: u64) {
        self.global_id = format!("{global_id:010x}");
        self.subnet = format!("{subnet:04x}");
        self.interface_id = format!("{interface_id:016x}");
        self.refresh();
    }

    fn randomize(&mut self) {
        let mut rng = rand::thread_rng();
        let address = random_ula(&mut rng);
        let s = address.segments();
        let global_id = ((s[0] as u64 & 0xff) << 32) | ((s[1] as u64) << 16) | s[2] as u64;
        let subnet = s[3];
        let interface_id =
            ((s[4] as u64) << 48) | ((s[5] as u64) << 32) | ((s[6] as u64) << 16) | s[7] as u64;
        self.apply(global_id, subnet, interface_id);
    }

    fn refresh(&mut self) {
        self.copied = false;
        let global_id = match parse_hex_field(&self.global_id, 40, "Global ID") {
            Ok(value) => value,
            Err(message) => {
                self.result = None;
                self.error = message;
                return;
            }
        };
        let subnet = match parse_hex_field(&self.subnet, 16, "子网") {
            Ok(value) => value as u16,
            Err(message) => {
                self.result = None;
                self.error = message;
                return;
            }
        };
        let interface_id = match parse_hex_field(&self.interface_id, 64, "接口标识") {
            Ok(value) => value,
            Err(message) => {
                self.result = None;
                self.error = message;
                return;
            }
        };
        match compose(global_id, subnet, interface_id) {
            Ok(address) => {
                self.result = Some(UlaResult {
                    address,
                    global_id,
                    subnet,
                    interface_id,
                });
                self.error.clear();
            }
            Err(message) => {
                self.result = None;
                self.error = message;
            }
        }
    }
}

impl Page for UlaPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            let mut changed = false;
            ui.row().w_fill().gap(10).children(|ui| {
                ui.column().w(190.0).gap(4).children(|ui| {
                    ui.text("Global ID（40 位十六进制）")
                        .text_size(font_px(10.0))
                        .text_color(t.muted);
                    let resp = ui
                        .text_input(&mut self.global_id)
                        .w_fill()
                        .placeholder("10 位十六进制")
                        .response();
                    changed |= resp.changed();
                });
                ui.column().w(110.0).gap(4).children(|ui| {
                    ui.text("子网（16 位）")
                        .text_size(font_px(10.0))
                        .text_color(t.muted);
                    let resp = ui
                        .text_input(&mut self.subnet)
                        .w_fill()
                        .placeholder("0000–ffff")
                        .response();
                    changed |= resp.changed();
                });
                ui.column().w_fill().gap(4).children(|ui| {
                    ui.text("接口标识（64 位）")
                        .text_size(font_px(10.0))
                        .text_color(t.muted);
                    let resp = ui
                        .text_input(&mut self.interface_id)
                        .w_fill()
                        .placeholder("最多 16 位十六进制")
                        .response();
                    changed |= resp.changed();
                });
            });
            if changed {
                self.refresh();
            }
            ui.row().w_fill().items_center().gap(6).children(|ui| {
                if ui.button("随机生成").primary().small().clicked() {
                    self.randomize();
                    ui.request_repaint();
                }
                if ui.button("重置为随机").ghost().small().clicked() {
                    self.randomize();
                    ui.request_repaint();
                }
                ui.spacer();
                if let Some(result) = &self.result {
                    if ui.button("复制完整形式").small().clicked() {
                        ui.copy_text(full_form(&result.address));
                        self.copied = true;
                    }
                    if self.copied {
                        ui.text("已复制").text_size(font_px(9.0)).text_color(t.link);
                    }
                }
            });
            error(ui, t, &self.error);

            let Some(result) = self.result.clone() else {
                note(
                    ui,
                    t,
                    "输入三段十六进制值，或点击「随机生成」取得新的 ULA。",
                );
                return;
            };
            section(ui, t, "地址构成");
            t.card(ui.column().w_fill().p(12).gap(3), t.radius)
                .children(|ui| {
                    for (label, value) in result.rows() {
                        ui.row().w_fill().items_center().gap(10).children(|ui| {
                            ui.column().w(160.0).children(|ui| {
                                ui.text(label).text_size(font_px(10.0)).text_color(t.muted);
                            });
                            ui.text(value)
                                .mono()
                                .text_size(font_px(12.0))
                                .text_color(t.text)
                                .truncate();
                        });
                    }
                });
            note(
                ui,
                t,
                "RFC 4193：fd00::/8 中的本地唯一地址；Global ID 应随机取得，避免与其他站点冲突。",
            );
        });
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(UlaPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;
    use rand::rngs::StdRng;

    #[test]
    fn compose_places_fields() {
        let address = compose(0x0123456789, 0xABCD, 0x1122334455667788).unwrap();
        assert_eq!(
            full_form(&address),
            "fd01:2345:6789:abcd:1122:3344:5566:7788"
        );
        assert_eq!(
            compressed_form(&address),
            "fd01:2345:6789:abcd:1122:3344:5566:7788"
        );
        assert_eq!(address.segments()[0] >> 8, ULA_PREFIX as u16);
    }

    #[test]
    fn zero_segments_are_compressed() {
        let address = compose(0, 0, 0).unwrap();
        assert_eq!(compressed_form(&address), "fd00::");
        assert_eq!(
            full_form(&address),
            "fd00:0000:0000:0000:0000:0000:0000:0000"
        );
        let result = UlaResult {
            address,
            global_id: 0,
            subnet: 0,
            interface_id: 0,
        };
        assert_eq!(result.prefix48(), "fd00:0000:0000::/48");
        assert_eq!(result.first_routable(), "fd00:0000:0000:0::/64");
        assert_eq!(result.last_routable(), "fd00:0000:0000:ffff::/64");
    }

    #[test]
    fn global_id_bounds_are_checked() {
        assert!(compose(MAX_GLOBAL_ID, 0, 0).is_ok());
        assert!(compose(MAX_GLOBAL_ID + 1, 0, 0).is_err());
        assert!(parse_hex_field("ffffffffff", 40, "Global ID").is_ok());
        assert!(parse_hex_field("10000000000", 40, "Global ID").is_err());
        assert!(parse_hex_field("zz", 40, "Global ID").is_err());
        assert!(parse_hex_field("", 40, "Global ID").is_err());
    }

    #[test]
    fn random_output_stays_in_ula_space() {
        let mut rng = StdRng::seed_from_u64(7);
        let mut seen = Vec::new();
        for _ in 0..16 {
            let address = random_ula(&mut rng);
            assert_eq!(address.segments()[0] >> 8, 0xFD);
            let text = compressed_form(&address);
            assert!(text.starts_with("fd"));
            seen.push(text);
        }
        seen.sort();
        seen.dedup();
        assert!(seen.len() > 1, "随机生成不应总是相同结果");
    }
}
