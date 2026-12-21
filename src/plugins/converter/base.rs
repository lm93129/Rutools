//! 进制转换：2–36 进制之间互转，支持负数与 0x/0b/0o 前缀。

use crate::plugins::Page;
use crate::plugins::kit::{TransformMode, TransformPage, TransformSpec};

const DIGITS: &[u8; 36] = b"0123456789abcdefghijklmnopqrstuvwxyz";

/// 把 `value` 按 `base` 写成字符串；`upper` 决定字母大小写。
pub fn to_base(value: i128, base: u32, upper: bool) -> Result<String, String> {
    if !(2..=36).contains(&base) {
        return Err(format!("进制必须在 2–36 之间，收到 {base}"));
    }
    let mut magnitude = value.unsigned_abs();
    let mut digits = Vec::new();
    loop {
        let digit = (magnitude % base as u128) as usize;
        digits.push(DIGITS[digit] as char);
        magnitude /= base as u128;
        if magnitude == 0 {
            break;
        }
    }
    let mut text: String = digits.into_iter().rev().collect();
    if upper {
        text = text.to_uppercase();
    }
    if value < 0 {
        text.insert(0, '-');
    }
    Ok(text)
}

/// 按 `base` 解析字符串，容忍前后空白、正负号、下划线与 0x/0b/0o 前缀。
pub fn parse_in_base(input: &str, base: u32) -> Result<i128, String> {
    if !(2..=36).contains(&base) {
        return Err(format!("进制必须在 2–36 之间，收到 {base}"));
    }
    let mut text = input.trim().replace('_', "");
    if text.is_empty() {
        return Err("请输入要转换的数字".to_string());
    }
    let negative = text.starts_with('-');
    if negative || text.starts_with('+') {
        text = text[1..].to_string();
    }
    let lowered = text.to_ascii_lowercase();
    // 前缀只在与目标进制相符时剥离，避免把 0x 前缀当成 33 进制数字。
    let body = match (base, lowered.as_str()) {
        (16, _) if lowered.starts_with("0x") => &lowered[2..],
        (2, _) if lowered.starts_with("0b") => &lowered[2..],
        (8, _) if lowered.starts_with("0o") => &lowered[2..],
        _ => lowered.as_str(),
    };
    if body.is_empty() {
        return Err("只有前缀没有数字".to_string());
    }
    let mut value: i128 = 0;
    for (position, ch) in body.chars().enumerate() {
        let digit = match ch {
            '0'..='9' => ch as u32 - '0' as u32,
            'a'..='z' => ch as u32 - 'a' as u32 + 10,
            _ => return Err(format!("第 {} 个字符「{ch}」不是合法的数字", position + 1)),
        };
        if digit >= base {
            return Err(format!(
                "字符「{ch}」在 {base} 进制里不存在，最大只到 {}",
                DIGITS[(base - 1) as usize]
            ));
        }
        value = value
            .checked_mul(base as i128)
            .and_then(|v| v.checked_add(digit as i128))
            .ok_or_else(|| "数字太大，超出 128 位整数范围".to_string())?;
    }
    Ok(if negative { -value } else { value })
}

/// 把输入的整数按指定进制解析后，展开成常用进制的对照表。
pub fn convert_all(input: &str, base: u32) -> Result<Vec<(String, String)>, String> {
    let value = parse_in_base(input, base)?;
    let mut rows = Vec::new();
    for target in [2u32, 8, 10, 16, 36] {
        let text = to_base(value, target, target == 16)?;
        rows.push((format!("{target} 进制"), text));
    }
    rows.push(("十进制分组".to_string(), group_digits(&value.to_string())));
    Ok(rows)
}

/// 十进制按三位一组加逗号，方便读大数。
pub fn group_digits(text: &str) -> String {
    let (sign, digits) = match text.strip_prefix('-') {
        Some(rest) => ("-", rest),
        None => ("", text),
    };
    let mut out = String::new();
    for (index, ch) in digits.chars().enumerate() {
        if index > 0 && (digits.len() - index) % 3 == 0 {
            out.push(',');
        }
        out.push(ch);
    }
    format!("{sign}{out}")
}

fn convert_base10(input: &str) -> Result<String, String> {
    join_rows(convert_all(input, 10)?)
}

fn convert_base2(input: &str) -> Result<String, String> {
    join_rows(convert_all(input, 2)?)
}

fn convert_base16(input: &str) -> Result<String, String> {
    join_rows(convert_all(input, 16)?)
}

fn convert_base36(input: &str) -> Result<String, String> {
    join_rows(convert_all(input, 36)?)
}

fn join_rows(rows: Vec<(String, String)>) -> Result<String, String> {
    Ok(rows
        .into_iter()
        .map(|(label, value)| format!("{label}：{value}"))
        .collect::<Vec<_>>()
        .join("\n"))
}

static MODES: [TransformMode; 4] = [
    TransformMode {
        label: "十进制输入",
        apply: convert_base10,
    },
    TransformMode {
        label: "二进制输入",
        apply: convert_base2,
    },
    TransformMode {
        label: "十六进制输入",
        apply: convert_base16,
    },
    TransformMode {
        label: "36 进制输入",
        apply: convert_base36,
    },
];

pub static SPEC: TransformSpec = TransformSpec {
    input_label: "输入数字",
    output_label: "各进制结果",
    input_hint: "输入整数，可用 - 号与前缀",
    output_hint: "转换结果会显示在这里",
    rows: 8,
    sample: "255",
    modes: &MODES,
    note: "支持 2–36 进制；0x / 0b / 0o 前缀需与所选进制一致才会剥离，下划线会被忽略。",
};

pub fn page() -> Box<dyn Page> {
    Box::new(TransformPage::new(&SPEC))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_between_bases() {
        assert_eq!(to_base(255, 16, true).unwrap(), "FF");
        assert_eq!(to_base(255, 2, false).unwrap(), "11111111");
        assert_eq!(to_base(255, 8, false).unwrap(), "377");
        assert_eq!(to_base(35, 36, false).unwrap(), "z");
        assert_eq!(to_base(0, 10, false).unwrap(), "0");
        assert_eq!(parse_in_base("FF", 16).unwrap(), 255);
        assert_eq!(parse_in_base("0xff", 16).unwrap(), 255);
        assert_eq!(parse_in_base("0b1010", 2).unwrap(), 10);
        assert_eq!(parse_in_base("0o777", 8).unwrap(), 511);
    }

    #[test]
    fn handles_negative_and_separators() {
        assert_eq!(to_base(-255, 16, false).unwrap(), "-ff");
        assert_eq!(parse_in_base("-0xff", 16).unwrap(), -255);
        assert_eq!(parse_in_base(" 1_000 ", 10).unwrap(), 1000);
        assert_eq!(group_digits("-1234567"), "-1,234,567");
    }

    #[test]
    fn rejects_bad_input() {
        assert!(parse_in_base("12g", 16).is_err());
        assert!(parse_in_base("2", 2).is_err());
        assert!(parse_in_base("", 10).is_err());
        assert!(parse_in_base("0x", 16).is_err());
        assert!(to_base(1, 37, false).is_err());
        assert!(to_base(1, 1, false).is_err());
    }

    #[test]
    fn convert_all_lists_five_bases() {
        let rows = convert_all("255", 10).unwrap();
        assert_eq!(rows[0].1, "11111111");
        assert_eq!(rows[2].1, "255");
        assert_eq!(rows[3].1, "FF");
        assert_eq!(rows[5].1, "255");
    }
}
