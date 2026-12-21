//! 电话号码解析：用 phonenumber 元数据解析号码并给出各种标准格式。
//!
//! 解析器与校验都交给 `phonenumber` crate（Google libphonenumber 的 Rust 移植），
//! 这里只做地区选择、结果整理与中文错误提示。

use cpui::Ui;
use phonenumber::{Mode, Type, country};

use crate::plugins::Page;
use crate::plugins::kit::{chip, error as error_text, note, section, text_area};
use crate::theme::{Tokens, font_px};

/// 一个可选地区：CLDR 代码、中文名与示例号码。
#[derive(Clone, Copy, Debug)]
pub struct Region {
    pub id: country::Id,
    pub name: &'static str,
    /// 该地区一个合法的本地号码示例。
    pub sample: &'static str,
}

/// 常用地区表；顺序即界面展示顺序，CN 排在最前作为默认。
pub const REGIONS: &[Region] = &[
    Region {
        id: country::Id::CN,
        name: "中国大陆",
        sample: "138 0013 8000",
    },
    Region {
        id: country::Id::HK,
        name: "中国香港",
        sample: "5123 4567",
    },
    Region {
        id: country::Id::MO,
        name: "中国澳门",
        sample: "6612 3456",
    },
    Region {
        id: country::Id::TW,
        name: "中国台湾",
        sample: "0912 345 678",
    },
    Region {
        id: country::Id::US,
        name: "美国",
        sample: "(202) 555-0143",
    },
    Region {
        id: country::Id::CA,
        name: "加拿大",
        sample: "(416) 555-0132",
    },
    Region {
        id: country::Id::GB,
        name: "英国",
        sample: "020 7946 0958",
    },
    Region {
        id: country::Id::DE,
        name: "德国",
        sample: "030 123456",
    },
    Region {
        id: country::Id::FR,
        name: "法国",
        sample: "01 42 68 53 00",
    },
    Region {
        id: country::Id::IT,
        name: "意大利",
        sample: "02 36618 1",
    },
    Region {
        id: country::Id::ES,
        name: "西班牙",
        sample: "912 34 56 78",
    },
    Region {
        id: country::Id::NL,
        name: "荷兰",
        sample: "020 123 4567",
    },
    Region {
        id: country::Id::CH,
        name: "瑞士",
        sample: "044 668 18 00",
    },
    Region {
        id: country::Id::RU,
        name: "俄罗斯",
        sample: "8 495 123-45-67",
    },
    Region {
        id: country::Id::JP,
        name: "日本",
        sample: "03-1234-5678",
    },
    Region {
        id: country::Id::KR,
        name: "韩国",
        sample: "02-1234-5678",
    },
    Region {
        id: country::Id::SG,
        name: "新加坡",
        sample: "6521 8000",
    },
    Region {
        id: country::Id::MY,
        name: "马来西亚",
        sample: "03-8000 8000",
    },
    Region {
        id: country::Id::IN,
        name: "印度",
        sample: "011 2345 6789",
    },
    Region {
        id: country::Id::AU,
        name: "澳大利亚",
        sample: "02 9374 4000",
    },
    Region {
        id: country::Id::BR,
        name: "巴西",
        sample: "11 3214 5678",
    },
];

/// 解析成功后的全部字段。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parsed {
    /// 是否通过 libphonenumber 的有效性校验。
    pub valid: bool,
    /// 是否至少长度可能（解析成功但未必真实存在）。
    pub possible: bool,
    pub e164: String,
    pub international: String,
    pub national: String,
    pub rfc3966: String,
    /// 号码类型的中文名称。
    pub kind: &'static str,
    pub country_code: u16,
    pub region: String,
}

impl Parsed {
    /// 复制用的摘要。
    pub fn summary(&self) -> String {
        format!("{} · {} · {}", self.e164, self.international, self.kind)
    }
}

/// 号码类型的中文名。
pub fn type_name(kind: Type) -> &'static str {
    match kind {
        Type::FixedLine => "固定电话",
        Type::Mobile => "移动电话",
        Type::FixedLineOrMobile => "固话或移动（无法区分）",
        Type::TollFree => "免费电话",
        Type::PremiumRate => "付费电话",
        Type::SharedCost => "分摊费用号码",
        Type::PersonalNumber => "个人号码",
        Type::Voip => "VoIP 网络电话",
        Type::Pager => "寻呼机",
        Type::Uan => "统一接入号码",
        Type::Emergency => "紧急号码",
        Type::Voicemail => "语音信箱",
        Type::ShortCode => "短号码",
        Type::StandardRate => "标准资费号码",
        Type::Carrier => "运营商号码",
        Type::NoInternational => "仅限国内拨打",
        Type::Unknown => "未知类型",
    }
}

/// 把解析错误翻成能看懂的中文原因。
pub fn describe_error(error: &phonenumber::ParseError) -> String {
    use phonenumber::ParseError;
    match error {
        ParseError::NoNumber => "没有识别出号码：至少需要 3 位数字，且不能全是 0".to_string(),
        ParseError::InvalidCountryCode => "国家码不属于任何已支持的地区".to_string(),
        ParseError::TooShortAfterIdd => "去掉国际直拨前缀后位数太少".to_string(),
        ParseError::TooShortNsn => "去掉国家码后剩余位数太少".to_string(),
        ParseError::TooLong => "位数超出 E.164 允许的 15 位上限".to_string(),
        ParseError::MalformedInteger(_) => "号码里出现了无法解析的整数片段".to_string(),
    }
}

/// 解析并格式化一个号码；`region` 为本地格式时的默认地区。
pub fn parse_number(raw: &str, region: country::Id) -> Result<Parsed, String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Err("请输入电话号码".to_string());
    }
    let number =
        phonenumber::parse(Some(region), trimmed).map_err(|error| describe_error(&error))?;
    let valid = number.is_valid();
    let possible = phonenumber::is_viable(trimmed);
    let kind = number.number_type(&phonenumber::metadata::DATABASE);
    let region_id = number
        .country()
        .id()
        .map(|id| format!("{id:?}"))
        .unwrap_or_else(|| "未知".to_string());
    Ok(Parsed {
        valid,
        possible,
        e164: number.format().mode(Mode::E164).to_string(),
        international: number.format().mode(Mode::International).to_string(),
        national: number.format().mode(Mode::National).to_string(),
        rfc3966: number.format().mode(Mode::Rfc3966).to_string(),
        kind: type_name(kind),
        country_code: number.country().code(),
        region: region_id,
    })
}

/// 电话号码页面。
pub struct PhonePage {
    input: String,
    region: usize,
    parsed: Option<Parsed>,
    error: String,
    copied: bool,
}

impl PhonePage {
    pub fn new() -> Self {
        Self {
            input: String::new(),
            region: 0,
            parsed: None,
            error: String::new(),
            copied: false,
        }
    }

    fn current(&self) -> country::Id {
        REGIONS
            .get(self.region)
            .map(|r| r.id)
            .unwrap_or(country::Id::CN)
    }

    fn run(&mut self) {
        self.copied = false;
        if self.input.trim().is_empty() {
            self.parsed = None;
            self.error.clear();
            return;
        }
        match parse_number(&self.input, self.current()) {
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

impl Page for PhonePage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        let text = t.text;
        let muted = t.muted;
        let ok = t.ok;
        let danger = t.danger;

        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                ui.text("默认地区")
                    .text_size(font_px(10.0))
                    .text_color(muted);
                ui.spacer();
                if ui.button("填入示例").ghost().small().clicked() {
                    self.input = REGIONS
                        .get(self.region)
                        .map(|r| r.sample.to_string())
                        .unwrap_or_default();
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
            });
            // 地区较多，用可换行的流式布局铺满整行。
            ui.flow().w_fill().gap(4).children(|ui| {
                for (index, region) in REGIONS.iter().enumerate() {
                    if chip(ui, t, region.name, self.region == index) {
                        self.region = index;
                        self.run();
                        ui.request_repaint();
                    }
                }
            });

            if text_area(
                ui,
                t,
                "电话号码",
                &mut self.input,
                1,
                "输入号码；带 + 号时按国际格式解析，否则按上面的默认地区解析",
            ) {
                self.run();
            }

            error_text(ui, t, &self.error);

            if let Some(parsed) = &self.parsed {
                ui.row().w_fill().items_center().gap(8).children(|ui| {
                    ui.text(if parsed.valid {
                        "有效号码"
                    } else {
                        "长度可能但不保证真实存在"
                    })
                    .text_size(font_px(11.0))
                    .font_weight(t.title_weight())
                    .letter_spacing(t.title_tracking())
                    .text_color(if parsed.valid { ok } else { danger });
                    ui.text(format!("国家码 +{}", parsed.country_code))
                        .text_size(font_px(10.0))
                        .text_color(muted);
                    ui.text(&parsed.region)
                        .text_size(font_px(10.0))
                        .text_color(muted);
                    ui.spacer();
                    if ui.button("复制 E.164").small().clicked() {
                        ui.copy_text(parsed.e164.clone());
                        self.copied = true;
                    }
                    if ui.button("复制全部").ghost().small().clicked() {
                        ui.copy_text(parsed.summary());
                        self.copied = true;
                    }
                    if self.copied {
                        ui.text("已复制").text_size(font_px(9.0)).text_color(t.link);
                    }
                });

                section(ui, t, "标准格式");
                let rows = [
                    ("E.164", parsed.e164.clone()),
                    ("国际格式", parsed.international.clone()),
                    ("国内格式", parsed.national.clone()),
                    ("RFC 3966", parsed.rfc3966.clone()),
                    ("号码类型", parsed.kind.to_string()),
                    ("国家码", format!("+{}", parsed.country_code)),
                    ("所属地区", parsed.region.clone()),
                ];
                ui.scroll().w_fill().h_fill().children(|ui| {
                    ui.column().w_fill().gap(3).children(|ui| {
                        for (label, value) in rows {
                            let (_, resp) = t
                                .card(
                                    ui.row().w_fill().items_center().gap(12).px(10).py(5),
                                    t.radius_sm,
                                )
                                .children_with_response(|ui| {
                                    ui.text(label)
                                        .text_size(font_px(10.0))
                                        .text_color(muted)
                                        .w(72);
                                    ui.text(&value)
                                        .text_size(font_px(11.0))
                                        .tabular_nums(true)
                                        .text_color(text);
                                    ui.spacer();
                                    ui.text("点击复制")
                                        .text_size(font_px(9.0))
                                        .text_color(muted);
                                });
                            if resp.clicked() {
                                ui.copy_text(value);
                                self.copied = true;
                                ui.request_repaint();
                            }
                        }
                    });
                });
            } else {
                ui.spacer();
                note(
                    ui,
                    t,
                    "号码库来自 libphonenumber 元数据；带 + 号按国际格式解析，否则以所选地区为准。",
                );
            }
        });
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(PhonePage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_chinese_mobile_number() {
        let parsed = parse_number("138 0013 8000", country::Id::CN).unwrap();
        assert!(parsed.valid);
        assert_eq!(parsed.e164, "+8613800138000");
        assert_eq!(parsed.country_code, 86);
        assert_eq!(parsed.region, "CN");
        assert_eq!(parsed.kind, "移动电话");
        assert!(parsed.international.contains("86"));
        assert!(parsed.rfc3966.starts_with("tel:"));
    }

    #[test]
    fn parses_international_numbers_without_region() {
        let parsed = parse_number("+44 20 7946 0958", country::Id::CN).unwrap();
        assert_eq!(parsed.country_code, 44);
        assert_eq!(parsed.e164, "+442079460958");
        assert!(parsed.valid);
    }

    #[test]
    fn rejects_garbage_with_reason() {
        let err = parse_number("abc", country::Id::CN).unwrap_err();
        assert!(err.contains("没有识别出号码"), "实际: {err}");
        let err = parse_number("1", country::Id::CN).unwrap_err();
        assert!(err.contains("没有识别出号码"), "实际: {err}");
        // 位数超过 E.164 的 15 位上限。
        let err = parse_number("+86 1380013800012345678", country::Id::CN).unwrap_err();
        assert!(!err.is_empty(), "超长号码应给出原因");
        assert!(
            parse_number("   ", country::Id::CN)
                .unwrap_err()
                .contains("请输入")
        );
    }

    #[test]
    fn type_names_cover_every_variant() {
        assert_eq!(type_name(Type::Mobile), "移动电话");
        assert_eq!(type_name(Type::TollFree), "免费电话");
        assert_eq!(type_name(Type::Unknown), "未知类型");
        assert_eq!(type_name(Type::Voip), "VoIP 网络电话");
    }

    #[test]
    fn region_table_starts_with_china_and_is_unique() {
        assert_eq!(REGIONS[0].id, country::Id::CN);
        assert!(REGIONS.len() >= 20);
        let mut seen: Vec<&'static str> = REGIONS.iter().map(|r| r.name).collect();
        let total = seen.len();
        seen.sort_unstable();
        seen.dedup();
        assert_eq!(seen.len(), total, "地区名重复");
        for region in REGIONS {
            assert!(!region.sample.is_empty());
        }
    }
}
