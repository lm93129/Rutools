//! MAC 地址查厂商：校验地址格式，查询内置的常见 OUI 子集。
//!
//! 内置表只覆盖常见厂商（虚拟化、网络设备、手机与单板机等），
//! 不是 IEEE 注册表的完整副本；未收录时明确提示，不猜测。

use cpui::Ui;

use crate::plugins::Page;
use crate::plugins::kit::{error, note, section};
use crate::theme::{Tokens, font_px};

/// 常见厂商 OUI 子集（前 3 字节，大写十六进制）。
pub static OUI_TABLE: [(&str, &str); 137] = [
    ("000C29", "VMware"),
    ("005056", "VMware"),
    ("000569", "VMware"),
    ("001C14", "VMware"),
    ("080027", "VirtualBox（PCS Systemtechnik）"),
    ("0A0027", "VirtualBox 仅主机网卡"),
    ("525400", "QEMU / KVM 虚拟网卡"),
    ("00163E", "XenSource（Xen 虚拟机）"),
    ("00155D", "Microsoft Hyper-V"),
    ("000D3A", "Microsoft Azure"),
    ("0017FA", "Microsoft"),
    ("7C1E52", "Microsoft"),
    ("0050F2", "Microsoft"),
    ("001DD8", "Microsoft"),
    ("001B63", "Apple"),
    ("3C0754", "Apple"),
    ("A4C361", "Apple"),
    ("001124", "Apple"),
    ("001451", "Apple"),
    ("F01898", "Apple"),
    ("685B35", "Apple"),
    ("9C207B", "Apple"),
    ("5C0A5B", "Samsung"),
    ("8C7712", "Samsung"),
    ("34145F", "Samsung"),
    ("00E0FC", "Huawei（华为）"),
    ("002568", "Huawei（华为）"),
    ("4C1FCC", "Huawei（华为）"),
    ("5C7D5E", "Huawei（华为）"),
    ("001882", "Huawei（华为）"),
    ("20F3A3", "Huawei（华为）"),
    ("286C07", "Xiaomi（小米）"),
    ("64B473", "Xiaomi（小米）"),
    ("7811DC", "Xiaomi（小米）"),
    ("F8A45F", "Xiaomi（小米）"),
    ("508F4C", "Xiaomi（小米）"),
    ("9C99A0", "Xiaomi（小米）"),
    ("001D0F", "TP-Link（普联）"),
    ("14CC20", "TP-Link（普联）"),
    ("50C7BF", "TP-Link（普联）"),
    ("A42BB0", "TP-Link（普联）"),
    ("60E327", "TP-Link（普联）"),
    ("001B21", "Intel"),
    ("00AA00", "Intel"),
    ("001E67", "Intel"),
    ("0024D7", "Intel"),
    ("8086F2", "Intel"),
    ("00E04C", "Realtek（瑞昱）"),
    ("001422", "Dell（戴尔）"),
    ("18A99B", "Dell（戴尔）"),
    ("5CF9DD", "Dell（戴尔）"),
    ("14FEB5", "Dell（戴尔）"),
    ("0026B9", "Dell（戴尔）"),
    ("001B78", "HP（惠普）"),
    ("3C4A92", "HP（惠普）"),
    ("9457A5", "HP（惠普）"),
    ("6CC217", "HP（惠普）"),
    ("9CB654", "HP（惠普）"),
    ("001A92", "ASUS（华硕）"),
    ("2C56DC", "ASUS（华硕）"),
    ("1C872C", "ASUS（华硕）"),
    ("04D9F5", "ASUS（华硕）"),
    ("3085A9", "ASUS（华硕）"),
    ("000FB5", "Netgear（网件）"),
    ("20E52A", "Netgear（网件）"),
    ("A00460", "Netgear（网件）"),
    ("C03F0E", "Netgear（网件）"),
    ("000D88", "D-Link（友讯）"),
    ("0015E9", "D-Link（友讯）"),
    ("1CBDB9", "D-Link（友讯）"),
    ("F07D68", "D-Link（友讯）"),
    ("002722", "Ubiquiti（优比快）"),
    ("24A43C", "Ubiquiti（优比快）"),
    ("44D9E7", "Ubiquiti（优比快）"),
    ("788A20", "Ubiquiti（优比快）"),
    ("0418D6", "Ubiquiti（优比快）"),
    ("000C42", "MikroTik（RouterBOARD）"),
    ("4C5E0C", "MikroTik"),
    ("6C3B6B", "MikroTik"),
    ("18FD74", "MikroTik"),
    ("3C5AB4", "Google"),
    ("F4F5D8", "Google"),
    ("94EB2C", "Google"),
    ("A47733", "Google"),
    ("44650D", "Amazon"),
    ("74C246", "Amazon"),
    ("0C47C9", "Amazon"),
    ("F0272D", "Amazon"),
    ("240AC4", "Espressif（乐鑫 ESP32）"),
    ("30AEA4", "Espressif（乐鑫 ESP32）"),
    ("3C71BF", "Espressif（乐鑫 ESP32）"),
    ("84F3EB", "Espressif（乐鑫 ESP32）"),
    ("7C9EBD", "Espressif（乐鑫 ESP32）"),
    ("B827EB", "Raspberry Pi（树莓派）"),
    ("DCA632", "Raspberry Pi（树莓派）"),
    ("E45F01", "Raspberry Pi（树莓派）"),
    ("000E58", "Sonos"),
    ("5CAAFD", "Sonos"),
    ("949F3E", "Sonos"),
    ("B8E937", "Sonos"),
    ("B0A737", "Roku"),
    ("D83134", "Roku"),
    ("CC6DA0", "Roku"),
    ("0009BF", "Nintendo（任天堂）"),
    ("98B6E9", "Nintendo（任天堂）"),
    ("E84ECE", "Nintendo（任天堂）"),
    ("58BDA3", "Nintendo（任天堂）"),
    ("0019C1", "Sony（索尼）"),
    ("FCF152", "Sony（索尼）"),
    ("30F9ED", "Sony（索尼）"),
    ("001FA7", "Sony（索尼）"),
    ("001E75", "LG"),
    ("58A2B5", "LG"),
    ("C4366C", "LG"),
    ("A816B2", "LG"),
    ("001018", "Broadcom（博通）"),
    ("000AF7", "Broadcom（博通）"),
    ("001BE9", "Broadcom（博通）"),
    ("001374", "Atheros（高通）"),
    ("00044B", "NVIDIA（英伟达）"),
    ("001C25", "Hon Hai（富士康）"),
    ("00000C", "Cisco（思科）"),
    ("000163", "Cisco（思科）"),
    ("0030F2", "Cisco（思科）"),
    ("C83A35", "Tenda（腾达）"),
    ("008077", "Brother（兄弟）"),
    ("000085", "Canon（佳能）"),
    ("000048", "Seiko Epson（爱普生）"),
    ("001132", "Synology（群晖）"),
    ("245EBE", "QNAP（威联通）"),
    ("0014EE", "Western Digital（西数）"),
    ("000B86", "Aruba Networks"),
    ("00090F", "Fortinet（飞塔）"),
    ("001788", "Philips Lighting（飞利浦）"),
    ("003048", "Super Micro（超微）"),
    ("0015EB", "ZTE（中兴）"),
    ("18B430", "Nest Labs"),
];

/// 解析 MAC 地址：支持 `:`、`-`、`.` 分隔与无分隔写法，返回 6 个字节。
pub fn parse_mac(input: &str) -> Result<[u8; 6], String> {
    let text = input.trim();
    if text.is_empty() {
        return Err("请输入 MAC 地址，例如 00:1A:2B:3C:4D:5E".to_string());
    }
    let has_colon = text.contains(':');
    let has_dash = text.contains('-');
    let has_dot = text.contains('.');
    if (has_colon as u8 + has_dash as u8 + has_dot as u8) > 1 {
        return Err(format!("「{text}」混用了多种分隔符，请统一使用 : 或 -"));
    }
    let groups: Vec<&str> = if has_colon {
        text.split(':').collect()
    } else if has_dash {
        text.split('-').collect()
    } else if has_dot {
        // 思科风格：aabb.ccdd.eeff，每组 4 位。
        let compact: String = text.chars().filter(|c| *c != '.').collect();
        if compact.len() != 12 {
            return Err(format!(
                "点分写法需要 12 位十六进制（aabb.ccdd.eeff），当前 {} 位",
                compact.len()
            ));
        }
        return bytes_from_hex(&compact);
    } else {
        let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
        if compact.len() != 12 {
            return Err(format!(
                "无分隔写法需要 12 位十六进制，当前 {} 位：{text}",
                compact.len()
            ));
        }
        return bytes_from_hex(&compact);
    };
    if groups.len() != 6 {
        return Err(format!(
            "MAC 地址需要 6 组两位十六进制，当前是 {} 组：{text}",
            groups.len()
        ));
    }
    let mut bytes = [0u8; 6];
    for (i, group) in groups.iter().enumerate() {
        if group.len() != 2 {
            return Err(format!("第 {} 组「{group}」需要两位十六进制", i + 1));
        }
        bytes[i] = u8::from_str_radix(group, 16)
            .map_err(|_| format!("第 {} 组「{group}」含非十六进制字符", i + 1))?;
    }
    Ok(bytes)
}

fn bytes_from_hex(text: &str) -> Result<[u8; 6], String> {
    let mut bytes = [0u8; 6];
    for (i, chunk) in text.as_bytes().chunks(2).enumerate() {
        let pair = std::str::from_utf8(chunk).map_err(|_| "MAC 地址必须是 ASCII".to_string())?;
        bytes[i] =
            u8::from_str_radix(pair, 16).map_err(|_| format!("「{pair}」含非十六进制字符"))?;
    }
    Ok(bytes)
}

/// 按指定分隔符与大写选项格式化。
pub fn format_mac(bytes: [u8; 6], separator: &str, uppercase: bool) -> String {
    let parts: Vec<String> = bytes
        .iter()
        .map(|b| {
            if uppercase {
                format!("{b:02X}")
            } else {
                format!("{b:02x}")
            }
        })
        .collect();
    parts.join(separator)
}

/// 前三字节的 OUI 文本（大写、无分隔）。
pub fn oui_of(bytes: [u8; 6]) -> String {
    format!("{:02X}{:02X}{:02X}", bytes[0], bytes[1], bytes[2])
}

/// 是否为组播地址（首字节最低位为 1）。
pub fn is_multicast(bytes: [u8; 6]) -> bool {
    bytes[0] & 0x01 != 0
}

/// 是否为本地管理地址（首字节次低位为 1），这类地址的 OUI 无注册含义。
pub fn is_locally_administered(bytes: [u8; 6]) -> bool {
    bytes[0] & 0x02 != 0
}

/// 查询厂商；未收录返回 None。
pub fn lookup_vendor(bytes: [u8; 6]) -> Option<&'static str> {
    let oui = oui_of(bytes);
    OUI_TABLE
        .iter()
        .find(|(prefix, _)| *prefix == oui)
        .map(|(_, name)| *name)
}

/// 查询结果的完整文本。
pub fn describe(input: &str) -> Result<String, String> {
    let bytes = parse_mac(input)?;
    let oui = oui_of(bytes);
    let mut lines = vec![
        format!("规范化：{}", format_mac(bytes, ":", true)),
        format!("OUI：{oui}"),
    ];
    if is_multicast(bytes) {
        lines.push("地址类型：组播地址（首字节最低位为 1）".to_string());
    } else {
        lines.push("地址类型：单播地址".to_string());
    }
    if is_locally_administered(bytes) {
        lines.push("管理方式：本地管理地址，OUI 由软件随机生成，厂商查询通常无效".to_string());
    }
    match lookup_vendor(bytes) {
        Some(vendor) => lines.push(format!("厂商：{vendor}（内置常见 OUI 子集）")),
        None => lines.push(format!(
            "厂商：未收录 OUI {oui}。内置表只覆盖常见厂商，不代表该地址没有注册厂商。"
        )),
    }
    Ok(lines.join("\n"))
}

/// 查询页面。
pub struct MacLookupPage {
    input: String,
    vendor: Option<String>,
    error: String,
    copied: bool,
}

impl MacLookupPage {
    pub fn new() -> Self {
        let mut page = Self {
            input: "00:1A:2B:3C:4D:5E".to_string(),
            vendor: None,
            error: String::new(),
            copied: false,
        };
        page.refresh();
        page
    }

    fn refresh(&mut self) {
        self.copied = false;
        if self.input.trim().is_empty() {
            self.vendor = None;
            self.error.clear();
            return;
        }
        match describe(&self.input) {
            Ok(text) => {
                self.vendor = Some(text);
                self.error.clear();
            }
            Err(message) => {
                self.vendor = None;
                self.error = message;
            }
        }
    }
}

impl Page for MacLookupPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            section(ui, t, "MAC 地址");
            let resp = ui
                .text_input(&mut self.input)
                .w_fill()
                .placeholder("00:1A:2B:3C:4D:5E、00-1A-2B-3C-4D-5E 或 001A2B3C4D5E")
                .response();
            if resp.changed() {
                self.refresh();
            }
            if resp.hovered() {
                ui.set_cursor(cpui::CursorIcon::Text);
            }
            ui.row().w_fill().items_center().gap(6).children(|ui| {
                if ui.button("示例").ghost().small().clicked() {
                    self.input = "00:1A:2B:3C:4D:5E".to_string();
                    self.refresh();
                    ui.request_repaint();
                }
                if ui.button("清空").ghost().small().clicked() {
                    self.input.clear();
                    self.refresh();
                    ui.request_repaint();
                }
                ui.spacer();
                if let Some(text) = &self.vendor {
                    if ui.button("复制结果").small().clicked() {
                        ui.copy_text(text.clone());
                        self.copied = true;
                    }
                    if self.copied {
                        ui.text("已复制").text_size(font_px(9.0)).text_color(t.link);
                    }
                }
            });
            error(ui, t, &self.error);
            match &self.vendor {
                Some(text) => {
                    t.card(ui.column().w_fill().p(12).gap(4), t.radius)
                        .children(|ui| {
                            for line in text.lines() {
                                ui.text(line).text_size(font_px(11.0)).text_color(t.text);
                            }
                        });
                }
                None => note(ui, t, "输入地址后显示规范化写法、OUI 与厂商。"),
            }
            note(
                ui,
                t,
                &format!(
                    "内置 {} 条常见厂商 OUI，离线查询；未收录不代表地址无注册厂商。",
                    OUI_TABLE.len()
                ),
            );
        });
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(MacLookupPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_all_separators() {
        let expected = [0x00, 0x1A, 0x2B, 0x3C, 0x4D, 0x5E];
        assert_eq!(parse_mac("00:1A:2B:3C:4D:5E").unwrap(), expected);
        assert_eq!(parse_mac("00-1a-2b-3c-4d-5e").unwrap(), expected);
        assert_eq!(parse_mac("001A2B3C4D5E").unwrap(), expected);
        assert_eq!(parse_mac("001a.2b3c.4d5e").unwrap(), expected);
        assert_eq!(format_mac(expected, ":", false), "00:1a:2b:3c:4d:5e");
        assert_eq!(format_mac(expected, "", true), "001A2B3C4D5E");
    }

    #[test]
    fn known_vendors_are_found() {
        assert_eq!(
            lookup_vendor(parse_mac("00:0C:29:11:22:33").unwrap()),
            Some("VMware")
        );
        assert_eq!(
            lookup_vendor(parse_mac("B8:27:EB:01:02:03").unwrap()),
            Some("Raspberry Pi（树莓派）")
        );
        assert_eq!(lookup_vendor(parse_mac("02:00:00:00:00:01").unwrap()), None);
    }

    #[test]
    fn flags_multicast_and_local_admin() {
        let multicast = parse_mac("01:00:5E:00:00:01").unwrap();
        assert!(is_multicast(multicast));
        assert!(!is_locally_administered(multicast));
        let local = parse_mac("02:11:22:33:44:55").unwrap();
        assert!(is_locally_administered(local));
        assert!(!is_multicast(local));
    }

    #[test]
    fn invalid_input_is_explained() {
        assert!(parse_mac("").is_err());
        assert!(parse_mac("00:1A:2B:3C:4D").is_err());
        assert!(parse_mac("00:1A:2B:3C:4D:5E:6F").is_err());
        assert!(parse_mac("00:1A:2B-3C:4D:5E").is_err());
        assert!(parse_mac("GG:1A:2B:3C:4D:5E").is_err());
        assert!(parse_mac("001A2B3C4D").is_err());
    }
}
