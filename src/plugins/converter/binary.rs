//! 文本与二进制互转：UTF-8 字节 → 8 位二进制，可带空格分隔，并支持反向解析。

use crate::plugins::Page;
use crate::plugins::kit::{TransformMode, TransformPage, TransformSpec};

/// 把文本的 UTF-8 字节写成 8 位二进制串。
pub fn to_binary(input: &str, spaced: bool) -> String {
    let parts: Vec<String> = input
        .as_bytes()
        .iter()
        .map(|byte| format!("{byte:08b}"))
        .collect();
    if spaced {
        parts.join(" ")
    } else {
        parts.concat()
    }
}

/// 把二进制串还原成文本；空白与常见分隔符会被忽略。
pub fn from_binary(input: &str) -> Result<String, String> {
    let bits: String = input
        .chars()
        .filter(|ch| !ch.is_whitespace() && *ch != ',' && *ch != '|' && *ch != '-' && *ch != '_')
        .collect();
    if bits.is_empty() {
        return Err("请先输入二进制内容".to_string());
    }
    if let Some(bad) = bits.chars().find(|ch| *ch != '0' && *ch != '1') {
        return Err(format!("「{bad}」不是二进制位，只允许 0 和 1"));
    }
    if !bits.len().is_multiple_of(8) {
        return Err(format!(
            "二进制位共 {} 个，不是 8 的整数倍，最后一个字节不完整",
            bits.len()
        ));
    }
    let mut bytes = Vec::with_capacity(bits.len() / 8);
    for chunk in bits.as_bytes().chunks(8) {
        let mut value = 0u8;
        for bit in chunk {
            value = (value << 1) | u8::from(*bit == b'1');
        }
        bytes.push(value);
    }
    String::from_utf8(bytes).map_err(|_| "这些字节不是合法的 UTF-8 文本，无法显示".to_string())
}

fn encode_spaced(input: &str) -> Result<String, String> {
    Ok(to_binary(input, true))
}

fn encode_compact(input: &str) -> Result<String, String> {
    Ok(to_binary(input, false))
}

fn decode(input: &str) -> Result<String, String> {
    from_binary(input)
}

static MODES: [TransformMode; 3] = [
    TransformMode {
        label: "编码（空格分隔）",
        apply: encode_spaced,
    },
    TransformMode {
        label: "编码（连写）",
        apply: encode_compact,
    },
    TransformMode {
        label: "解码",
        apply: decode,
    },
];

pub static SPEC: TransformSpec = TransformSpec {
    input_label: "输入",
    output_label: "结果",
    input_hint: "输入文本，或 01001000 这样的二进制位",
    output_hint: "结果会显示在这里",
    rows: 8,
    sample: "Hi",
    modes: &MODES,
    note: "按 UTF-8 字节编码，中文与 emoji 会占多个字节；解码时忽略空格、逗号、竖线与短横。",
};

pub fn page() -> Box<dyn Page> {
    Box::new(TransformPage::new(&SPEC))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_ascii() {
        assert_eq!(to_binary("Hi", true), "01001000 01101001");
        assert_eq!(to_binary("Hi", false), "0100100001101001");
        assert_eq!(from_binary("01001000 01101001").unwrap(), "Hi");
    }

    #[test]
    fn handles_multibyte_text() {
        let encoded = to_binary("中", true);
        assert_eq!(encoded, "11100100 10111000 10101101");
        assert_eq!(from_binary(&encoded).unwrap(), "中");
    }

    #[test]
    fn accepts_mixed_separators() {
        assert_eq!(from_binary("01001000,01101001").unwrap(), "Hi");
        assert_eq!(from_binary("0100 1000|0110-1001").unwrap(), "Hi");
    }

    #[test]
    fn rejects_bad_binary() {
        assert!(from_binary("").is_err());
        assert!(from_binary("01002").is_err());
        assert!(from_binary("0100100").is_err());
        assert!(from_binary("11111111").is_err());
    }
}
