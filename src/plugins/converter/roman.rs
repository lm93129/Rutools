//! 罗马数字转换：1–3999 的双向转换，只接受标准减法写法。

use crate::plugins::Page;
use crate::plugins::kit::{TransformMode, TransformPage, TransformSpec};

/// 从大到小的数值/符号表，减法写法由 900、400、90、40、9、4 这几档表达。
const TABLE: [(u32, &str); 13] = [
    (1000, "M"),
    (900, "CM"),
    (500, "D"),
    (400, "CD"),
    (100, "C"),
    (90, "XC"),
    (50, "L"),
    (40, "XL"),
    (10, "X"),
    (9, "IX"),
    (5, "V"),
    (4, "IV"),
    (1, "I"),
];

/// 把 1–3999 的整数写成罗马数字。
pub fn to_roman(value: u32) -> Result<String, String> {
    if value == 0 {
        return Err("罗马数字没有 0，请输入 1–3999".to_string());
    }
    if value > 3999 {
        return Err(format!("罗马数字最大表示 3999，收到 {value}"));
    }
    let mut rest = value;
    let mut out = String::new();
    for (amount, symbol) in TABLE {
        while rest >= amount {
            out.push_str(symbol);
            rest -= amount;
        }
    }
    Ok(out)
}

/// 把罗马数字解析回整数；只接受标准写法，`IIII`、`IC` 这类会被拒绝。
pub fn from_roman(input: &str) -> Result<u32, String> {
    let text = input.trim().to_ascii_uppercase();
    if text.is_empty() {
        return Err("请输入罗马数字".to_string());
    }
    let chars: Vec<char> = text.chars().collect();
    let mut total: u32 = 0;
    let mut index = 0;
    while index < chars.len() {
        let mut matched = false;
        for (amount, symbol) in TABLE {
            let symbol_chars: Vec<char> = symbol.chars().collect();
            if chars[index..].starts_with(&symbol_chars) {
                total += amount;
                index += symbol_chars.len();
                matched = true;
                break;
            }
        }
        if !matched {
            return Err(format!(
                "第 {} 个字符「{}」不是罗马数字符号",
                index + 1,
                chars[index]
            ));
        }
    }
    if total == 0 || total > 3999 {
        return Err(format!("超出 1–3999 的范围：{total}"));
    }
    // 回写一遍，非标准写法（如 IIII、VX）在这里被拦下。
    let canonical = to_roman(total)?;
    if canonical != text {
        return Err(format!("「{text}」不是标准写法，规范写法是「{canonical}」"));
    }
    Ok(total)
}

fn number_to_roman(input: &str) -> Result<String, String> {
    let value: u32 = input
        .trim()
        .parse()
        .map_err(|_| format!("「{}」不是整数，请输入 1–3999 的阿拉伯数字", input.trim()))?;
    to_roman(value)
}

fn roman_to_number(input: &str) -> Result<String, String> {
    Ok(from_roman(input)?.to_string())
}

static MODES: [TransformMode; 2] = [
    TransformMode {
        label: "数字 → 罗马",
        apply: number_to_roman,
    },
    TransformMode {
        label: "罗马 → 数字",
        apply: roman_to_number,
    },
];

pub static SPEC: TransformSpec = TransformSpec {
    input_label: "输入",
    output_label: "结果",
    input_hint: "输入 1–3999 的整数，或 MMXXIV 这样的罗马数字",
    output_hint: "结果会显示在这里",
    rows: 6,
    sample: "2024",
    modes: &MODES,
    note: "只使用标准减法写法：4=IV、9=IX、40=XL、90=XC、400=CD、900=CM；IIII 之类的写法会被判为错误。",
};

pub fn page() -> Box<dyn Page> {
    Box::new(TransformPage::new(&SPEC))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_known_values() {
        for (value, roman) in [
            (1, "I"),
            (4, "IV"),
            (9, "IX"),
            (14, "XIV"),
            (40, "XL"),
            (90, "XC"),
            (400, "CD"),
            (1990, "MCMXC"),
            (2024, "MMXXIV"),
            (3999, "MMMCMXCIX"),
        ] {
            assert_eq!(to_roman(value).unwrap(), roman);
            assert_eq!(from_roman(roman).unwrap(), value);
        }
    }

    #[test]
    fn accepts_lowercase_and_spaces() {
        assert_eq!(from_roman("  mmxxiv ").unwrap(), 2024);
    }

    #[test]
    fn rejects_out_of_range_and_bad_forms() {
        assert!(to_roman(0).is_err());
        assert!(to_roman(4000).is_err());
        assert!(from_roman("").is_err());
        assert!(from_roman("ABC").is_err());
        assert!(from_roman("IIII").is_err());
        assert!(from_roman("VX").is_err());
    }

    #[test]
    fn mode_functions_report_errors() {
        assert_eq!(number_to_roman("12").unwrap(), "XII");
        assert_eq!(roman_to_number("XII").unwrap(), "12");
        assert!(number_to_roman("十二").is_err());
    }
}
