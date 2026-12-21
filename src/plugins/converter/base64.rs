//! Base64 字符串编解码：标准与 URL 安全字符集，解码兼容缺省填充。

use crate::plugins::Page;
use crate::plugins::kit::{TransformMode, TransformPage, TransformSpec};

const ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
const URL_ALPHABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";

/// 把字节编码成 Base64；`url_safe` 使用 `-` `_` 且不带填充。
pub fn encode_bytes(input: &[u8], url_safe: bool) -> String {
    let alphabet = if url_safe { URL_ALPHABET } else { ALPHABET };
    let mut out = String::with_capacity(input.len().div_ceil(3) * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let triple = (b0 << 16) | (b1 << 8) | b2;
        out.push(alphabet[((triple >> 18) & 0x3F) as usize] as char);
        out.push(alphabet[((triple >> 12) & 0x3F) as usize] as char);
        if chunk.len() > 1 {
            out.push(alphabet[((triple >> 6) & 0x3F) as usize] as char);
        } else if !url_safe {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(alphabet[(triple & 0x3F) as usize] as char);
        } else if !url_safe {
            out.push('=');
        }
    }
    out
}

/// 解码 Base64，接受标准/URL 安全字符集、任意空白与缺省填充。
pub fn decode_bytes(input: &str) -> Result<Vec<u8>, String> {
    let mut bits: u32 = 0;
    let mut count = 0;
    let mut out = Vec::new();
    let mut padding = 0usize;
    for ch in input.chars() {
        if ch.is_whitespace() {
            continue;
        }
        if ch == '=' {
            padding += 1;
            continue;
        }
        if padding > 0 {
            return Err("填充符 `=` 之后不能再出现内容".to_string());
        }
        let value = match ch {
            'A'..='Z' => ch as u32 - 'A' as u32,
            'a'..='z' => ch as u32 - 'a' as u32 + 26,
            '0'..='9' => ch as u32 - '0' as u32 + 52,
            '+' | '-' => 62,
            '/' | '_' => 63,
            _ => return Err(format!("不是合法的 Base64 字符：{ch}")),
        };
        bits = (bits << 6) | value;
        count += 1;
        if count == 4 {
            out.push((bits >> 16) as u8);
            out.push(((bits >> 8) & 0xFF) as u8);
            out.push((bits & 0xFF) as u8);
            bits = 0;
            count = 0;
        }
    }
    match count {
        0 => {}
        2 => {
            bits <<= 12;
            out.push((bits >> 16) as u8);
        }
        3 => {
            bits <<= 6;
            out.push((bits >> 16) as u8);
            out.push(((bits >> 8) & 0xFF) as u8);
        }
        _ => return Err("Base64 长度不完整：缺少 2 或 3 个字符".to_string()),
    }
    Ok(out)
}

fn encode_standard(input: &str) -> Result<String, String> {
    Ok(encode_bytes(input.as_bytes(), false))
}

fn encode_url(input: &str) -> Result<String, String> {
    Ok(encode_bytes(input.as_bytes(), true))
}

fn decode(input: &str) -> Result<String, String> {
    let bytes = decode_bytes(input)?;
    String::from_utf8(bytes).map_err(|_| "解码结果不是 UTF-8 文本，无法按字符串显示".to_string())
}

static MODES: [TransformMode; 3] = [
    TransformMode {
        label: "标准编码",
        apply: encode_standard,
    },
    TransformMode {
        label: "URL 安全编码",
        apply: encode_url,
    },
    TransformMode {
        label: "解码",
        apply: decode,
    },
];

pub static SPEC: TransformSpec = TransformSpec {
    input_label: "输入文本",
    output_label: "结果",
    input_hint: "输入要编码的文本，或要解码的 Base64",
    output_hint: "结果会显示在这里",
    rows: 10,
    sample: "rutools · 本地优先的工具箱",
    modes: &MODES,
    note: "Base64 是编码不是加密；URL 安全字符集用 - 和 _ 代替 + 和 /，并省略末尾填充。",
};

pub fn page() -> Box<dyn Page> {
    Box::new(TransformPage::new(&SPEC))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc4648_vectors() {
        for (plain, encoded) in [
            ("", ""),
            ("f", "Zg=="),
            ("fo", "Zm8="),
            ("foo", "Zm9v"),
            ("foob", "Zm9vYg=="),
            ("fooba", "Zm9vYmE="),
            ("foobar", "Zm9vYmFy"),
        ] {
            assert_eq!(encode_bytes(plain.as_bytes(), false), encoded);
            assert_eq!(decode_bytes(encoded).unwrap(), plain.as_bytes());
        }
    }

    #[test]
    fn url_safe_alphabet_and_missing_padding() {
        // 0xFB 0xFF 产生 +/，URL 安全版本应为 -_。
        let raw = [0xFB, 0xFF];
        assert_eq!(encode_bytes(&raw, false), "+/8=");
        assert_eq!(encode_bytes(&raw, true), "-_8");
        assert_eq!(decode_bytes("- _ 8").unwrap(), raw);
        assert_eq!(decode_bytes("Zm9vYmFy").unwrap(), b"foobar");
    }

    #[test]
    fn round_trips_chinese() {
        let text = "中文与 emoji 🚀";
        let encoded = encode_bytes(text.as_bytes(), false);
        assert_eq!(decode(&encoded).unwrap(), text);
    }

    #[test]
    fn rejects_invalid_input() {
        assert!(decode_bytes("a").is_err());
        assert!(decode_bytes("ab$c").is_err());
        assert!(decode_bytes("Zg==extra").is_err());
    }
}
