//! IBAN 校验与解析：按国家表检查长度，再用 mod-97 验证校验位。
//!
//! 规则来自 ISO 13616 与 SWIFT IBAN Registry：把前四位搬到末尾、字母转成
//! 两位数字后对 97 取模，余数为 1 即通过。瑞士与列支敦士登另有 QR-IBAN，
//! 其特征是银行代码段落在 30000–31999 之间。

use cpui::Ui;

use crate::plugins::Page;
use crate::plugins::kit::{error as error_text, note, section, stat, text_area};
use crate::theme::{Tokens, font_px};

/// 一个国家或地区的 IBAN 规格。
#[derive(Clone, Copy, Debug)]
pub struct Country {
    /// 两位国家码。
    pub code: &'static str,
    /// IBAN 总长度（含国家码与校验位）。
    pub length: usize,
    /// 中文名称。
    pub name: &'static str,
}

/// IBAN 国家长度表，按国家码字典序排列，覆盖 104 个已启用 IBAN 的国家与地区。
pub const COUNTRIES: &[Country] = &[
    Country {
        code: "AD",
        length: 24,
        name: "安道尔",
    },
    Country {
        code: "AE",
        length: 23,
        name: "阿联酋",
    },
    Country {
        code: "AL",
        length: 28,
        name: "阿尔巴尼亚",
    },
    Country {
        code: "AO",
        length: 25,
        name: "安哥拉",
    },
    Country {
        code: "AT",
        length: 20,
        name: "奥地利",
    },
    Country {
        code: "AZ",
        length: 28,
        name: "阿塞拜疆",
    },
    Country {
        code: "BA",
        length: 20,
        name: "波黑",
    },
    Country {
        code: "BE",
        length: 16,
        name: "比利时",
    },
    Country {
        code: "BF",
        length: 28,
        name: "布基纳法索",
    },
    Country {
        code: "BG",
        length: 22,
        name: "保加利亚",
    },
    Country {
        code: "BH",
        length: 22,
        name: "巴林",
    },
    Country {
        code: "BJ",
        length: 28,
        name: "贝宁",
    },
    Country {
        code: "BR",
        length: 29,
        name: "巴西",
    },
    Country {
        code: "BY",
        length: 28,
        name: "白俄罗斯",
    },
    Country {
        code: "CF",
        length: 27,
        name: "中非",
    },
    Country {
        code: "CH",
        length: 21,
        name: "瑞士",
    },
    Country {
        code: "CM",
        length: 27,
        name: "喀麦隆",
    },
    Country {
        code: "CR",
        length: 22,
        name: "哥斯达黎加",
    },
    Country {
        code: "CV",
        length: 25,
        name: "佛得角",
    },
    Country {
        code: "CY",
        length: 28,
        name: "塞浦路斯",
    },
    Country {
        code: "CZ",
        length: 24,
        name: "捷克",
    },
    Country {
        code: "DE",
        length: 22,
        name: "德国",
    },
    Country {
        code: "DK",
        length: 18,
        name: "丹麦",
    },
    Country {
        code: "DO",
        length: 28,
        name: "多米尼加",
    },
    Country {
        code: "DZ",
        length: 26,
        name: "阿尔及利亚",
    },
    Country {
        code: "EE",
        length: 20,
        name: "爱沙尼亚",
    },
    Country {
        code: "EG",
        length: 29,
        name: "埃及",
    },
    Country {
        code: "ES",
        length: 24,
        name: "西班牙",
    },
    Country {
        code: "FI",
        length: 18,
        name: "芬兰",
    },
    Country {
        code: "FK",
        length: 18,
        name: "福克兰群岛",
    },
    Country {
        code: "FO",
        length: 18,
        name: "法罗群岛",
    },
    Country {
        code: "FR",
        length: 27,
        name: "法国",
    },
    Country {
        code: "GA",
        length: 27,
        name: "加蓬",
    },
    Country {
        code: "GB",
        length: 22,
        name: "英国",
    },
    Country {
        code: "GE",
        length: 22,
        name: "格鲁吉亚",
    },
    Country {
        code: "GI",
        length: 23,
        name: "直布罗陀",
    },
    Country {
        code: "GL",
        length: 18,
        name: "格陵兰",
    },
    Country {
        code: "GR",
        length: 27,
        name: "希腊",
    },
    Country {
        code: "GT",
        length: 28,
        name: "危地马拉",
    },
    Country {
        code: "GW",
        length: 25,
        name: "几内亚比绍",
    },
    Country {
        code: "HN",
        length: 28,
        name: "洪都拉斯",
    },
    Country {
        code: "HR",
        length: 21,
        name: "克罗地亚",
    },
    Country {
        code: "HU",
        length: 28,
        name: "匈牙利",
    },
    Country {
        code: "IE",
        length: 22,
        name: "爱尔兰",
    },
    Country {
        code: "IL",
        length: 23,
        name: "以色列",
    },
    Country {
        code: "IQ",
        length: 23,
        name: "伊拉克",
    },
    Country {
        code: "IR",
        length: 26,
        name: "伊朗",
    },
    Country {
        code: "IS",
        length: 26,
        name: "冰岛",
    },
    Country {
        code: "IT",
        length: 27,
        name: "意大利",
    },
    Country {
        code: "JO",
        length: 30,
        name: "约旦",
    },
    Country {
        code: "KM",
        length: 27,
        name: "科摩罗",
    },
    Country {
        code: "KW",
        length: 30,
        name: "科威特",
    },
    Country {
        code: "KZ",
        length: 20,
        name: "哈萨克斯坦",
    },
    Country {
        code: "LB",
        length: 28,
        name: "黎巴嫩",
    },
    Country {
        code: "LC",
        length: 32,
        name: "圣卢西亚",
    },
    Country {
        code: "LI",
        length: 21,
        name: "列支敦士登",
    },
    Country {
        code: "LT",
        length: 20,
        name: "立陶宛",
    },
    Country {
        code: "LU",
        length: 20,
        name: "卢森堡",
    },
    Country {
        code: "LV",
        length: 21,
        name: "拉脱维亚",
    },
    Country {
        code: "LY",
        length: 25,
        name: "利比亚",
    },
    Country {
        code: "MA",
        length: 28,
        name: "摩洛哥",
    },
    Country {
        code: "MC",
        length: 27,
        name: "摩纳哥",
    },
    Country {
        code: "MD",
        length: 24,
        name: "摩尔多瓦",
    },
    Country {
        code: "ME",
        length: 22,
        name: "黑山",
    },
    Country {
        code: "MK",
        length: 19,
        name: "北马其顿",
    },
    Country {
        code: "ML",
        length: 28,
        name: "马里",
    },
    Country {
        code: "MN",
        length: 20,
        name: "蒙古",
    },
    Country {
        code: "MR",
        length: 27,
        name: "毛里塔尼亚",
    },
    Country {
        code: "MT",
        length: 31,
        name: "马耳他",
    },
    Country {
        code: "MU",
        length: 30,
        name: "毛里求斯",
    },
    Country {
        code: "MZ",
        length: 25,
        name: "莫桑比克",
    },
    Country {
        code: "NE",
        length: 28,
        name: "尼日尔",
    },
    Country {
        code: "NI",
        length: 28,
        name: "尼加拉瓜",
    },
    Country {
        code: "NL",
        length: 18,
        name: "荷兰",
    },
    Country {
        code: "NO",
        length: 15,
        name: "挪威",
    },
    Country {
        code: "OM",
        length: 23,
        name: "阿曼",
    },
    Country {
        code: "PK",
        length: 24,
        name: "巴基斯坦",
    },
    Country {
        code: "PL",
        length: 28,
        name: "波兰",
    },
    Country {
        code: "PS",
        length: 29,
        name: "巴勒斯坦",
    },
    Country {
        code: "PT",
        length: 25,
        name: "葡萄牙",
    },
    Country {
        code: "QA",
        length: 29,
        name: "卡塔尔",
    },
    Country {
        code: "RO",
        length: 24,
        name: "罗马尼亚",
    },
    Country {
        code: "RS",
        length: 22,
        name: "塞尔维亚",
    },
    Country {
        code: "RU",
        length: 33,
        name: "俄罗斯",
    },
    Country {
        code: "SA",
        length: 24,
        name: "沙特",
    },
    Country {
        code: "SC",
        length: 31,
        name: "塞舌尔",
    },
    Country {
        code: "SD",
        length: 18,
        name: "苏丹",
    },
    Country {
        code: "SE",
        length: 24,
        name: "瑞典",
    },
    Country {
        code: "SI",
        length: 19,
        name: "斯洛文尼亚",
    },
    Country {
        code: "SK",
        length: 24,
        name: "斯洛伐克",
    },
    Country {
        code: "SM",
        length: 27,
        name: "圣马力诺",
    },
    Country {
        code: "SN",
        length: 28,
        name: "塞内加尔",
    },
    Country {
        code: "SO",
        length: 26,
        name: "索马里",
    },
    Country {
        code: "ST",
        length: 25,
        name: "圣多美和普林西比",
    },
    Country {
        code: "SV",
        length: 28,
        name: "萨尔瓦多",
    },
    Country {
        code: "TD",
        length: 27,
        name: "乍得",
    },
    Country {
        code: "TG",
        length: 28,
        name: "多哥",
    },
    Country {
        code: "TL",
        length: 23,
        name: "东帝汶",
    },
    Country {
        code: "TN",
        length: 24,
        name: "突尼斯",
    },
    Country {
        code: "TR",
        length: 26,
        name: "土耳其",
    },
    Country {
        code: "UA",
        length: 29,
        name: "乌克兰",
    },
    Country {
        code: "VA",
        length: 22,
        name: "梵蒂冈",
    },
    Country {
        code: "VG",
        length: 24,
        name: "英属维尔京群岛",
    },
    Country {
        code: "XK",
        length: 20,
        name: "科索沃",
    },
];

/// 按国家码查规格。
pub fn find_country(code: &str) -> Option<&'static Country> {
    COUNTRIES.iter().find(|c| c.code == code)
}

/// 规范化：去掉所有空白与连字符并转成大写。
pub fn normalize(input: &str) -> String {
    input
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '-')
        .flat_map(|c| c.to_uppercase())
        .collect()
}

/// 字母换数字：A=10 … Z=35，其余字符原样返回。
fn expand(ch: char) -> Option<String> {
    match ch {
        '0'..='9' => Some(ch.to_string()),
        'A'..='Z' => Some(((ch as u8 - b'A' + 10) as u32).to_string()),
        _ => None,
    }
}

/// 对 97 取模；输入必须是规范化后的 IBAN。
pub fn mod_97(iban: &str) -> u32 {
    let rearranged: String = iban.chars().skip(4).chain(iban.chars().take(4)).collect();
    let mut remainder = 0u32;
    for ch in rearranged.chars() {
        let Some(digits) = expand(ch) else {
            continue;
        };
        for digit in digits.chars() {
            let value = digit.to_digit(10).unwrap_or(0);
            remainder = (remainder * 10 + value) % 97;
        }
    }
    remainder
}

/// 解析结果：通过校验后的各字段。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParsedIban {
    /// 规范化后的完整 IBAN。
    pub iban: String,
    pub country_code: String,
    pub country_name: String,
    pub check_digits: String,
    /// 基本银行账户号（BBAN）。
    pub bban: String,
    /// 按四位一组的显示形式。
    pub grouped: String,
    /// 是否为瑞士 / 列支敦士登的 QR-IBAN。
    pub qr_iban: bool,
}

impl ParsedIban {
    /// 复制用的一行摘要。
    pub fn summary(&self) -> String {
        format!(
            "{} · {} {} · 校验位 {} · {} · BBAN {}",
            self.grouped,
            self.country_code,
            self.country_name,
            self.check_digits,
            if self.qr_iban {
                "QR-IBAN"
            } else {
                "普通 IBAN"
            },
            self.bban
        )
    }
}

/// 解析并校验 IBAN；失败时返回中文原因。
pub fn parse_iban(input: &str) -> Result<ParsedIban, String> {
    let iban = normalize(input);
    if iban.is_empty() {
        return Err("请输入 IBAN".to_string());
    }
    if iban.len() < 4 {
        return Err(format!(
            "长度只有 {}，至少需要 4 位（国家码 + 校验位）",
            iban.len()
        ));
    }
    // 先确认全是 ASCII：非 ASCII 字符按字节切分可能落在字符中间，会 panic。
    if let Some(bad) = iban.chars().find(|c| !c.is_ascii_alphanumeric()) {
        return Err(format!("含非法字符 `{bad}`，IBAN 只允许字母与数字"));
    }
    let country_code = &iban[0..2];
    if !country_code.chars().all(|c| c.is_ascii_uppercase()) {
        return Err(format!("国家码 `{country_code}` 必须是两位字母"));
    }
    let Some(country) = find_country(country_code) else {
        return Err(format!("`{country_code}` 不是已启用 IBAN 的国家或地区"));
    };
    let check_digits = &iban[2..4];
    if !check_digits.chars().all(|c| c.is_ascii_digit()) {
        return Err(format!("第 3–4 位的校验位 `{check_digits}` 必须是数字"));
    }
    if iban.len() != country.length {
        return Err(format!(
            "{}（{}）的 IBAN 应为 {} 位，当前 {} 位",
            country.name,
            country.code,
            country.length,
            iban.len()
        ));
    }
    let remainder = mod_97(&iban);
    if remainder != 1 {
        return Err(format!(
            "mod-97 校验失败：余数为 {remainder}，应为 1，请检查是否抄错数字"
        ));
    }
    let bban = iban[4..].to_string();
    let qr_iban = matches!(country.code, "CH" | "LI") && is_qr_iid(&bban);
    let grouped = group4(&iban);
    let check_digits = check_digits.to_string();
    Ok(ParsedIban {
        grouped,
        iban,
        country_code: country.code.to_string(),
        country_name: country.name.to_string(),
        check_digits,
        bban,
        qr_iban,
    })
}

/// 瑞士与列支敦士登的 QR-IID 落在 30000–31999；BBAN 前 5 位是银行清算号。
pub fn is_qr_iid(bban: &str) -> bool {
    let head: String = bban.chars().take(5).collect();
    if head.len() < 5 || !head.chars().all(|c| c.is_ascii_digit()) {
        return false;
    }
    matches!(head.parse::<u32>(), Ok(value) if (30_000..=31_999).contains(&value))
}

/// 按四位一组加空格，便于核对与朗读。
pub fn group4(value: &str) -> String {
    let chars: Vec<char> = value.chars().collect();
    let mut out = String::with_capacity(chars.len() + chars.len() / 4);
    for (i, ch) in chars.iter().enumerate() {
        if i > 0 && i % 4 == 0 {
            out.push(' ');
        }
        out.push(*ch);
    }
    out
}

/// IBAN 页面。
pub struct IbanPage {
    input: String,
    parsed: Option<ParsedIban>,
    error: String,
    copied: bool,
}

impl IbanPage {
    pub fn new() -> Self {
        Self {
            input: String::new(),
            parsed: None,
            error: String::new(),
            copied: false,
        }
    }

    fn run(&mut self) {
        self.copied = false;
        if self.input.trim().is_empty() {
            self.parsed = None;
            self.error.clear();
            return;
        }
        match parse_iban(&self.input) {
            Ok(parsed) => {
                self.parsed = Some(parsed);
                self.error.clear();
            }
            Err(message) => {
                self.parsed = None;
                self.error = message;
            }
        }
    }
}

impl Page for IbanPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        let text = t.text;
        let muted = t.muted;
        let ok = t.ok;

        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                if ui.button("示例").ghost().small().clicked() {
                    self.input = "DE89 3704 0044 0532 0130 00".to_string();
                    self.run();
                    ui.request_repaint();
                }
                if ui.button("清空").ghost().small().clicked() {
                    self.input.clear();
                    self.parsed = None;
                    self.error.clear();
                    self.copied = false;
                    ui.request_repaint();
                }
                ui.spacer();
                stat(ui, t, &format!("已收录 {} 个国家与地区", COUNTRIES.len()));
            });

            if text_area(
                ui,
                t,
                "IBAN",
                &mut self.input,
                3,
                "粘贴 IBAN，空格与连字符会被忽略，例如 DE89 3704 0044 0532 0130 00",
            ) {
                self.run();
            }

            error_text(ui, t, &self.error);

            if let Some(parsed) = &self.parsed {
                ui.row().w_fill().items_center().gap(8).children(|ui| {
                    ui.text("校验通过")
                        .text_size(font_px(11.0))
                        .font_weight(t.title_weight())
                        .letter_spacing(t.title_tracking())
                        .text_color(ok);
                    ui.text(if parsed.qr_iban { "QR-IBAN" } else { "普通 IBAN" })
                        .text_size(font_px(10.0))
                        .text_color(muted);
                    ui.spacer();
                    if ui.button("复制分组").small().clicked() {
                        ui.copy_text(parsed.grouped.clone());
                        self.copied = true;
                    }
                    if self.copied {
                        ui.text("已复制")
                            .text_size(font_px(9.0))
                            .text_color(t.link);
                    }
                });

                t.card(
                    ui.column().w_fill().gap(4).p(12),
                    t.radius_md,
                )
                .children(|ui| {
                    ui.text(&parsed.grouped)
                        .text_size(font_px(15.0))
                        .font_weight(t.title_weight())
                        .letter_spacing(t.title_tracking())
                        .tabular_nums(true)
                        .text_color(text);
                    ui.text(parsed.summary())
                        .text_size(font_px(9.0))
                        .text_color(muted);
                });

                section(ui, t, "字段解析");
                let rows = [
                    ("国家码", format!("{}（{}）", parsed.country_code, parsed.country_name)),
                    ("校验位", parsed.check_digits.clone()),
                    ("BBAN", parsed.bban.clone()),
                    ("总长度", format!("{} 位", parsed.iban.len())),
                ];
                ui.column().w_fill().gap(3).children(|ui| {
                    for (label, value) in rows {
                        ui.row().w_fill().items_center().gap(12).children(|ui| {
                            ui.text(label)
                                .text_size(font_px(10.0))
                                .text_color(muted)
                                .w(56);
                            ui.text(value)
                                .text_size(font_px(11.0))
                                .tabular_nums(true)
                                .text_color(text);
                        });
                    }
                });
            }

            ui.spacer();
            note(
                ui,
                t,
                "校验流程：去空格转大写 → 按国家表核对长度 → 前四位搬到末尾、字母转数字 → 对 97 取模，余数为 1 即有效。",
            );
        });
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(IbanPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_known_ibans() {
        for (input, country, length) in [
            ("DE89370400440532013000", "DE", 22usize),
            ("DE89 3704 0044 0532 0130 00", "DE", 22),
            ("GB82WEST12345698765432", "GB", 22),
            ("CH9300762011623852957", "CH", 21),
            ("FR1420041010050500013M02606", "FR", 27),
            ("NO9386011117947", "NO", 15),
            ("de89-3704-0044-0532-0130-00", "DE", 22),
        ] {
            let parsed = parse_iban(input).unwrap_or_else(|e| panic!("{input} 应当有效: {e}"));
            assert_eq!(parsed.country_code, country);
            assert_eq!(parsed.iban.len(), length);
            assert_eq!(parsed.check_digits.len(), 2);
        }
    }

    #[test]
    fn rejects_bad_checksum_and_length() {
        // 改动一位数字，mod-97 必失败。
        let err = parse_iban("DE89370400440532013001").unwrap_err();
        assert!(err.contains("mod-97"), "实际: {err}");
        // 长度不对：德国必须 22 位。
        let err = parse_iban("DE893704004405320130").unwrap_err();
        assert!(err.contains("22 位"), "实际: {err}");
        // 未启用的国家码。
        let err = parse_iban("US64SVBKUS6S3300958879").unwrap_err();
        assert!(err.contains("不是已启用"), "实际: {err}");
        // 空输入、过短输入与非 ASCII 字符（不能按字节切片而 panic）。
        assert!(parse_iban("   ").unwrap_err().contains("请输入"));
        assert!(parse_iban("DE8").unwrap_err().contains("至少"));
        assert!(
            parse_iban("德意志银行账户")
                .unwrap_err()
                .contains("非法字符")
        );
        assert!(
            parse_iban("DE89 3704 0044 0532 0130 0é")
                .unwrap_err()
                .contains("非法字符")
        );
    }

    #[test]
    fn normalizes_and_groups() {
        assert_eq!(normalize(" de89 3704-0044 "), "DE8937040044");
        assert_eq!(
            group4("DE89370400440532013000"),
            "DE89 3704 0044 0532 0130 00"
        );
        assert_eq!(group4("ABC"), "ABC");
        assert_eq!(group4(""), "");
    }

    #[test]
    fn detects_qr_iban_for_swiss_numbers() {
        // CH44 3199 9123 0008 8901 2 的银行号 31999 落在 QR-IID 区间。
        let qr = parse_iban("CH4431999123000889012").unwrap();
        assert!(qr.qr_iban, "应识别为 QR-IBAN");
        let normal = parse_iban("CH9300762011623852957").unwrap();
        assert!(!normal.qr_iban);
        let li = parse_iban("LI21088100002324013AA").unwrap();
        assert!(!li.qr_iban);
        assert!(is_qr_iid("31999123000889012"));
        assert!(is_qr_iid("3000000000"), "30000 是 QR-IID 区间的下界");
        assert!(!is_qr_iid("3200000000"), "32000 已越过上界");
        assert!(!is_qr_iid("3199"));
        assert!(!is_qr_iid("abcdefg"));
    }

    #[test]
    fn country_table_has_unique_codes_and_plausible_lengths() {
        let mut codes: Vec<&str> = COUNTRIES.iter().map(|c| c.code).collect();
        let total = codes.len();
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), total, "国家码重复");
        assert!(total >= 80, "国家表至少 80 条，实际 {total}");
        for country in COUNTRIES {
            assert_eq!(country.code.len(), 2);
            assert!(
                (15..=34).contains(&country.length),
                "{} 长度异常",
                country.code
            );
            assert!(!country.name.is_empty());
        }
    }
}
