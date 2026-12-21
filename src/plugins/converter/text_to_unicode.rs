//! 文本与 Unicode 表示互转：\uXXXX 转义、HTML 数字实体、UTF-8 十六进制。

use crate::plugins::Page;
use crate::plugins::kit::{TransformMode, TransformPage, TransformSpec};

/// 文本 → `\uXXXX`；BMP 之外的字符写成 UTF-16 代理对。
pub fn to_escaped(input: &str) -> String {
    let mut out = String::new();
    for ch in input.chars() {
        let code = ch as u32;
        if code < 0x1_0000 {
            out.push_str(&format!("\\u{code:04X}"));
        } else {
            let value = code - 0x1_0000;
            let high = 0xD800 + (value >> 10);
            let low = 0xDC00 + (value & 0x3FF);
            out.push_str(&format!("\\u{high:04X}\\u{low:04X}"));
        }
    }
    out
}

/// 文本 → HTML 数字实体（十进制码点）。
pub fn to_html_entities(input: &str) -> String {
    input
        .chars()
        .map(|ch| format!("&#{};", ch as u32))
        .collect()
}

/// 文本 → UTF-8 十六进制字节，按空格分组。
pub fn to_utf8_hex(input: &str) -> String {
    input
        .as_bytes()
        .iter()
        .map(|byte| format!("{byte:02X}"))
        .collect::<Vec<_>>()
        .join(" ")
}

/// `\uXXXX` / `\u{XXXXX}` 反转义；孤立代理项会报错。
pub fn from_escaped(input: &str) -> Result<String, String> {
    let mut out = String::new();
    let chars: Vec<char> = input.chars().collect();
    let mut index = 0;
    while index < chars.len() {
        if chars[index] != '\\' {
            out.push(chars[index]);
            index += 1;
            continue;
        }
        match chars.get(index + 1) {
            Some('u') => {
                if chars.get(index + 2) == Some(&'{') {
                    let end = chars[index + 3..]
                        .iter()
                        .position(|ch| *ch == '}')
                        .map(|offset| index + 3 + offset)
                        .ok_or_else(|| format!("第 {} 个字符处的 \\u{{ 缺少右花括号", index + 1))?;
                    let digits: String = chars[index + 3..end].iter().collect();
                    let code = u32::from_str_radix(digits.trim(), 16)
                        .map_err(|_| format!("「{digits}」不是十六进制码点"))?;
                    out.push(
                        char::from_u32(code).ok_or_else(|| format!("0x{code:X} 不是有效码点"))?,
                    );
                    index = end + 1;
                } else {
                    let digits: String = chars
                        .get(index + 2..index + 6)
                        .ok_or_else(|| format!("第 {} 个字符处的 \\u 转义不完整", index + 1))?
                        .iter()
                        .collect();
                    let code = u32::from_str_radix(&digits, 16)
                        .map_err(|_| format!("「{digits}」不是四位十六进制数"))?;
                    index += 6;
                    if (0xD800..0xDC00).contains(&code) {
                        // 高代理：必须紧跟一个低代理。
                        let rest: String =
                            chars.get(index..index + 6).unwrap_or(&[]).iter().collect();
                        let low_digits = rest.strip_prefix("\\u").ok_or_else(|| {
                            "代理对不完整：高代理后面缺少 \\uDC00 形式的低代理".to_string()
                        })?;
                        let low = u32::from_str_radix(low_digits, 16)
                            .map_err(|_| format!("低代理「{low_digits}」不是十六进制数"))?;
                        if !(0xDC00..0xE000).contains(&low) {
                            return Err(format!("0x{low:X} 不是低代理码点"));
                        }
                        let combined = 0x1_0000 + ((code - 0xD800) << 10) + (low - 0xDC00);
                        out.push(
                            char::from_u32(combined)
                                .ok_or_else(|| format!("0x{combined:X} 不是有效码点"))?,
                        );
                        index += 6;
                    } else if (0xDC00..0xE000).contains(&code) {
                        return Err(format!("0x{code:X} 是孤立的低代理，无法单独组成字符"));
                    } else {
                        out.push(
                            char::from_u32(code)
                                .ok_or_else(|| format!("0x{code:X} 不是有效码点"))?,
                        );
                    }
                }
            }
            Some('n') => {
                out.push('\n');
                index += 2;
            }
            Some('t') => {
                out.push('\t');
                index += 2;
            }
            Some('r') => {
                out.push('\r');
                index += 2;
            }
            Some('\\') => {
                out.push('\\');
                index += 2;
            }
            Some(other) => {
                out.push('\\');
                out.push(*other);
                index += 2;
            }
            None => {
                out.push('\\');
                index += 1;
            }
        }
    }
    Ok(out)
}

/// HTML 数字实体（`&#65;` / `&#x41;`）反转义；其他命名实体按常见几个处理。
pub fn from_html_entities(input: &str) -> Result<String, String> {
    let mut out = String::new();
    let mut rest = input;
    while let Some(start) = rest.find('&') {
        out.push_str(&rest[..start]);
        let tail = &rest[start..];
        let Some(end) = tail.find(';') else {
            out.push_str(tail);
            rest = "";
            break;
        };
        let entity = &tail[1..end];
        let decoded = if let Some(hex) = entity
            .strip_prefix("#x")
            .or_else(|| entity.strip_prefix("#X"))
        {
            u32::from_str_radix(hex, 16)
                .ok()
                .and_then(char::from_u32)
                .map(|ch| ch.to_string())
        } else if let Some(dec) = entity.strip_prefix('#') {
            dec.parse::<u32>()
                .ok()
                .and_then(char::from_u32)
                .map(|ch| ch.to_string())
        } else {
            match entity {
                "amp" => Some("&".to_string()),
                "lt" => Some("<".to_string()),
                "gt" => Some(">".to_string()),
                "quot" => Some("\"".to_string()),
                "apos" => Some("'".to_string()),
                "nbsp" => Some("\u{00A0}".to_string()),
                _ => None,
            }
        };
        match decoded {
            Some(text) => out.push_str(&text),
            None => return Err(format!("无法识别的实体「&{entity};」")),
        }
        rest = &tail[end + 1..];
    }
    out.push_str(rest);
    Ok(out)
}

/// UTF-8 十六进制字节反转义；也接受 `0x` 前缀与逗号分隔。
pub fn from_utf8_hex(input: &str) -> Result<String, String> {
    let cleaned = input.replace("0x", " ").replace("0X", " ");
    let mut bytes = Vec::new();
    for token in cleaned.split([' ', ',', '\n', '\t', '-', '|']) {
        let token = token.trim();
        if token.is_empty() {
            continue;
        }
        if token.len() != 2 || !token.chars().all(|ch| ch.is_ascii_hexdigit()) {
            return Err(format!("「{token}」不是两位十六进制字节"));
        }
        bytes.push(u8::from_str_radix(token, 16).map_err(|_| format!("「{token}」无法解析"))?);
    }
    if bytes.is_empty() {
        return Err("请先输入十六进制字节".to_string());
    }
    String::from_utf8(bytes).map_err(|_| "这些字节不是合法的 UTF-8 文本".to_string())
}

static MODES: [TransformMode; 6] = [
    TransformMode {
        label: "→ \\uXXXX",
        apply: |input| Ok(to_escaped(input)),
    },
    TransformMode {
        label: "→ HTML 实体",
        apply: |input| Ok(to_html_entities(input)),
    },
    TransformMode {
        label: "→ UTF-8 Hex",
        apply: |input| Ok(to_utf8_hex(input)),
    },
    TransformMode {
        label: "\\uXXXX → 文本",
        apply: from_escaped,
    },
    TransformMode {
        label: "HTML → 文本",
        apply: from_html_entities,
    },
    TransformMode {
        label: "Hex → 文本",
        apply: from_utf8_hex,
    },
];

pub static SPEC: TransformSpec = TransformSpec {
    input_label: "输入",
    output_label: "结果",
    input_hint: "输入文本，或 \\u4F60、&#20320;、E4 BD A0 这样的表示",
    output_hint: "结果会显示在这里",
    rows: 8,
    sample: "你好",
    modes: &MODES,
    note: "\\uXXXX 按 UTF-16 码元输出，BMP 之外的字符（emoji 等）写成代理对；HTML 实体用十进制码点。",
};

pub fn page() -> Box<dyn Page> {
    Box::new(TransformPage::new(&SPEC))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_bmp_text() {
        assert_eq!(to_escaped("Hi"), "\\u0048\\u0069");
        assert_eq!(to_escaped("你"), "\\u4F60");
        assert_eq!(from_escaped("\\u4F60\\u597D").unwrap(), "你好");
    }

    #[test]
    fn escapes_surrogate_pairs() {
        assert_eq!(to_escaped("🚀"), "\\uD83D\\uDE80");
        assert_eq!(from_escaped("\\uD83D\\uDE80").unwrap(), "🚀");
    }

    #[test]
    fn converts_html_entities() {
        assert_eq!(to_html_entities("A中"), "&#65;&#20013;");
        assert_eq!(from_html_entities("&#65;&#x4E2D;").unwrap(), "A中");
        assert_eq!(from_html_entities("a&amp;b").unwrap(), "a&b");
        assert!(from_html_entities("&nope;").is_err());
    }

    #[test]
    fn converts_utf8_hex() {
        assert_eq!(to_utf8_hex("你"), "E4 BD A0");
        assert_eq!(from_utf8_hex("E4 BD A0").unwrap(), "你");
        assert_eq!(from_utf8_hex("0xE4,0xBD,0xA0").unwrap(), "你");
        assert!(from_utf8_hex("E4 BD").is_err());
        assert!(from_utf8_hex("GG").is_err());
    }

    #[test]
    fn rejects_broken_escapes() {
        assert!(from_escaped("\\uZZZZ").is_err());
        assert!(from_escaped("\\u12").is_err());
        assert!(from_escaped("\\uDC00").is_err());
        assert!(from_escaped("\\uD83D").is_err());
    }
}
