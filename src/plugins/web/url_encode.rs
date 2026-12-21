//! URL 编解码：组件编码与整段 URL 编码两种模式，解码时校验 % 序列。

use crate::plugins::Page;
use crate::plugins::kit::{TransformMode, TransformPage, TransformSpec};

/// 组件编码不需要转义的字符：`A-Za-z0-9-_.!~*'()`。
fn is_component_safe(byte: u8) -> bool {
    byte.is_ascii_alphanumeric()
        || matches!(
            byte,
            b'-' | b'_' | b'.' | b'!' | b'~' | b'*' | b'\'' | b'(' | b')'
        )
}

/// 整段 URL 编码额外保留 URL 里的分隔符，让结果仍是一条可读的地址。
fn is_url_safe(byte: u8) -> bool {
    is_component_safe(byte)
        || matches!(
            byte,
            b':' | b'/'
                | b'?'
                | b'#'
                | b'['
                | b']'
                | b'@'
                | b'!'
                | b'$'
                | b'&'
                | b'\''
                | b'('
                | b')'
                | b'*'
                | b'+'
                | b','
                | b';'
                | b'='
        )
}

/// 按给定的保留规则做百分号编码；空格一律编成 `%20`，不写成 `+`。
fn encode_with(input: &str, keep: fn(u8) -> bool) -> String {
    let mut out = String::with_capacity(input.len());
    for &byte in input.as_bytes() {
        if keep(byte) {
            out.push(byte as char);
        } else {
            out.push('%');
            out.push(hex_digit(byte >> 4));
            out.push(hex_digit(byte & 0x0F));
        }
    }
    out
}

fn hex_digit(value: u8) -> char {
    match value {
        0..=9 => (b'0' + value) as char,
        _ => (b'A' + value - 10) as char,
    }
}

/// 组件编码：用于查询参数、路径片段等单个部件。
pub fn encode_component(input: &str) -> String {
    encode_with(input, is_component_safe)
}

/// 整段 URL 编码：保留 `:/?#[]@` 等 URL 结构字符。
pub fn encode_url(input: &str) -> String {
    encode_with(input, is_url_safe)
}

/// 百分号解码；`+` 当作普通加号，空格只认 `%20`。
///
/// 遇到不完整或非十六进制的 `%` 序列时返回错误，而不是静默丢弃。
pub fn decode(input: &str) -> Result<String, String> {
    let bytes = input.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        let byte = bytes[index];
        if byte != b'%' {
            out.push(byte);
            index += 1;
            continue;
        }
        let high = bytes.get(index + 1).copied();
        let low = bytes.get(index + 2).copied();
        let (Some(high), Some(low)) = (high, low) else {
            return Err(format!(
                "第 {} 个字符处的 % 后面不足两位十六进制",
                index + 1
            ));
        };
        let (Some(high), Some(low)) = (hex_value(high), hex_value(low)) else {
            return Err(format!(
                "第 {} 个字符处的 % 序列不是合法的十六进制",
                index + 1
            ));
        };
        out.push((high << 4) | low);
        index += 3;
    }
    String::from_utf8(out).map_err(|_| "解码结果不是合法的 UTF-8 文本".to_string())
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

fn encode_component_mode(input: &str) -> Result<String, String> {
    Ok(encode_component(input))
}

fn encode_url_mode(input: &str) -> Result<String, String> {
    Ok(encode_url(input))
}

static MODES: [TransformMode; 3] = [
    TransformMode {
        label: "组件编码",
        apply: encode_component_mode,
    },
    TransformMode {
        label: "整段 URL 编码",
        apply: encode_url_mode,
    },
    TransformMode {
        label: "解码",
        apply: decode,
    },
];

static SPEC: TransformSpec = TransformSpec {
    input_label: "输入文本或 URL",
    output_label: "结果",
    input_hint: "例如 a=1&b=中文，或 https://例子.com/路径?q=值",
    output_hint: "编码或解码结果会显示在这里",
    rows: 10,
    sample: "https://例子.com/搜索?q=Rust 工具&page=2",
    modes: &MODES,
    note: "组件编码保留 A-Za-z0-9-_.!~*'()，其余按 UTF-8 字节转成 %XX；整段 URL 编码额外保留 :/?#[]@ 等结构字符。空格一律编码成 %20。",
};

pub fn page() -> Box<dyn Page> {
    Box::new(TransformPage::new(&SPEC))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encodes_component_with_rfc3986_unreserved_set() {
        assert_eq!(encode_component("abc-_.!~*'()"), "abc-_.!~*'()");
        assert_eq!(encode_component("a b"), "a%20b");
        assert_eq!(encode_component("a+b&c=d"), "a%2Bb%26c%3Dd");
    }

    #[test]
    fn encodes_utf8_bytes_of_chinese() {
        assert_eq!(encode_component("中"), "%E4%B8%AD");
    }

    #[test]
    fn url_mode_keeps_structure_characters() {
        assert_eq!(
            encode_url("https://例子.com/a?q=1#top"),
            "https://%E4%BE%8B%E5%AD%90.com/a?q=1#top"
        );
        assert_eq!(encode_url("a b"), "a%20b");
    }

    #[test]
    fn decode_round_trips_and_keeps_plus() {
        assert_eq!(decode("%E4%B8%AD%E6%96%87").unwrap(), "中文");
        assert_eq!(decode("a%20b+c").unwrap(), "a b+c");
        assert_eq!(decode("%2b").unwrap(), "+");
    }

    #[test]
    fn decode_rejects_broken_sequences() {
        assert!(decode("abc%").unwrap_err().contains("不足两位"));
        assert!(decode("%zz").unwrap_err().contains("十六进制"));
        assert!(decode("%E4%B8").is_err());
    }
}
