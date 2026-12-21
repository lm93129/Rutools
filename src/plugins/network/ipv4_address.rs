//! IPv4 地址转换：点分十进制与整数、二进制、十六进制、IPv6 映射地址互转。
//!
//! 同一套解析函数被子网计算与范围展开复用；非法输入返回带原因的中文错误。

use std::net::Ipv6Addr;

use crate::plugins::Page;
use crate::plugins::kit::{TransformMode, TransformPage, TransformSpec};

/// 解析点分十进制地址，返回 32 位整数。
pub fn parse_ipv4(input: &str) -> Result<u32, String> {
    let text = input.trim();
    if text.is_empty() {
        return Err("请输入 IPv4 地址，例如 192.168.1.1".to_string());
    }
    let parts: Vec<&str> = text.split('.').collect();
    if parts.len() != 4 {
        return Err(format!(
            "IPv4 地址需要 4 段十进制数，当前是 {} 段：{text}",
            parts.len()
        ));
    }
    let mut value = 0u32;
    for (i, part) in parts.iter().enumerate() {
        if part.is_empty() {
            return Err(format!("第 {} 段为空：{text}", i + 1));
        }
        if part.len() > 3 || !part.bytes().all(|b| b.is_ascii_digit()) {
            return Err(format!("第 {} 段「{part}」不是 0–255 的十进制数", i + 1));
        }
        if part.len() > 1 && part.starts_with('0') {
            return Err(format!(
                "第 {} 段「{part}」带前导零，容易被误读为八进制",
                i + 1
            ));
        }
        let octet: u32 = part
            .parse()
            .map_err(|_| format!("第 {} 段「{part}」不是合法数字", i + 1))?;
        if octet > 255 {
            return Err(format!("第 {} 段「{part}」超出 0–255 的范围", i + 1));
        }
        value = (value << 8) | octet;
    }
    Ok(value)
}

/// 32 位整数转点分十进制。
pub fn format_ipv4(value: u32) -> String {
    format!(
        "{}.{}.{}.{}",
        (value >> 24) & 0xFF,
        (value >> 16) & 0xFF,
        (value >> 8) & 0xFF,
        value & 0xFF
    )
}

/// 十进制整数（0–4294967295）转地址。
pub fn parse_decimal(input: &str) -> Result<u32, String> {
    let text = input.trim();
    if text.is_empty() {
        return Err("请输入十进制整数".to_string());
    }
    let digits = text.strip_prefix('+').unwrap_or(text);
    if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
        return Err(format!("「{text}」不是十进制整数"));
    }
    let value: u64 = digits
        .parse()
        .map_err(|_| format!("「{text}」超出 64 位整数范围"))?;
    if value > u32::MAX as u64 {
        return Err(format!("{value} 超出 IPv4 整数范围 0–4294967295"));
    }
    Ok(value as u32)
}

/// 十六进制（可带 0x 前缀）转地址。
pub fn parse_hex(input: &str) -> Result<u32, String> {
    let text = input.trim();
    let digits = text
        .strip_prefix("0x")
        .or_else(|| text.strip_prefix("0X"))
        .unwrap_or(text);
    if digits.is_empty() {
        return Err("请输入十六进制数".to_string());
    }
    if !digits.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(format!("「{text}」含非十六进制字符"));
    }
    if digits.len() > 8 {
        return Err(format!(
            "十六进制需要 8 位以内（32 bit），当前 {} 位",
            digits.len()
        ));
    }
    u32::from_str_radix(digits, 16).map_err(|_| format!("「{text}」不是合法十六进制数"))
}

/// 二进制（可带 0b 前缀，允许空格或点分组）转地址。
pub fn parse_binary(input: &str) -> Result<u32, String> {
    let text = input.trim();
    let body = text
        .strip_prefix("0b")
        .or_else(|| text.strip_prefix("0B"))
        .unwrap_or(text);
    let digits: String = body
        .chars()
        .filter(|c| !c.is_whitespace() && *c != '.')
        .collect();
    if digits.is_empty() {
        return Err("请输入二进制数".to_string());
    }
    if !digits.bytes().all(|b| b == b'0' || b == b'1') {
        return Err(format!("「{text}」含非二进制字符（只能是 0 或 1）"));
    }
    if digits.len() > 32 {
        return Err(format!("二进制需要 32 位以内，当前 {} 位", digits.len()));
    }
    u32::from_str_radix(&digits, 2).map_err(|_| format!("「{text}」不是合法二进制数"))
}

/// 32 位整数转 IPv6 映射地址。
pub fn to_ipv6_mapped(value: u32) -> Ipv6Addr {
    Ipv6Addr::new(
        0,
        0,
        0,
        0,
        0,
        0xffff,
        (value >> 16) as u16,
        (value & 0xffff) as u16,
    )
}

/// IPv6 映射地址（::ffff:a.b.c.d 或 ::ffff:xxxx:xxxx）转回 32 位整数。
pub fn from_ipv6_mapped(input: &str) -> Result<u32, String> {
    let text = input.trim();
    if text.is_empty() {
        return Err("请输入 IPv6 映射地址，例如 ::ffff:192.168.1.1".to_string());
    }
    let addr: Ipv6Addr = text
        .parse()
        .map_err(|_| format!("「{text}」不是合法的 IPv6 地址"))?;
    match addr.to_ipv4_mapped() {
        Some(v4) => Ok(u32::from(v4)),
        None => Err(format!(
            "「{text}」不是 IPv4 映射地址（需要 ::ffff:a.b.c.d 形式）"
        )),
    }
}

/// 地址转 8 位一组的二进制串。
pub fn binary_dotted(value: u32) -> String {
    let text = format!("{value:032b}");
    text.as_bytes()
        .chunks(8)
        .map(|chunk| String::from_utf8_lossy(chunk).to_string())
        .collect::<Vec<_>>()
        .join(".")
}

/// IPv6 映射的短格式。
pub fn ipv6_mapped_short(value: u32) -> String {
    format!("::ffff:{}", format_ipv4(value))
}

/// IPv6 映射的完整 8 组格式。
pub fn ipv6_mapped_full(value: u32) -> String {
    to_ipv6_mapped(value)
        .segments()
        .iter()
        .map(|segment| format!("{segment:04x}"))
        .collect::<Vec<_>>()
        .join(":")
}

/// 把一个 32 位地址展开成全部等价写法。
pub fn describe(value: u32, source: &str) -> String {
    format!(
        "{source}：{value}\nIPv4：{}\n十六进制：0x{value:08X}\n二进制：{}\nIPv6 映射：{}\nIPv6 完整：{}",
        format_ipv4(value),
        binary_dotted(value),
        ipv6_mapped_short(value),
        ipv6_mapped_full(value)
    )
}

fn forward(input: &str) -> Result<String, String> {
    let value = parse_ipv4(input)?;
    Ok(describe(value, "十进制"))
}

fn from_decimal_mode(input: &str) -> Result<String, String> {
    let value = parse_decimal(input)?;
    Ok(describe(value, "十进制"))
}

fn from_hex_mode(input: &str) -> Result<String, String> {
    let value = parse_hex(input)?;
    Ok(describe(value, "十六进制"))
}

fn from_binary_mode(input: &str) -> Result<String, String> {
    let value = parse_binary(input)?;
    Ok(describe(value, "二进制"))
}

fn from_ipv6_mode(input: &str) -> Result<String, String> {
    let value = from_ipv6_mapped(input)?;
    Ok(describe(value, "IPv6 映射"))
}

static MODES: [TransformMode; 5] = [
    TransformMode {
        label: "地址 → 各格式",
        apply: forward,
    },
    TransformMode {
        label: "十进制 → 地址",
        apply: from_decimal_mode,
    },
    TransformMode {
        label: "十六进制 → 地址",
        apply: from_hex_mode,
    },
    TransformMode {
        label: "二进制 → 地址",
        apply: from_binary_mode,
    },
    TransformMode {
        label: "IPv6 映射 → 地址",
        apply: from_ipv6_mode,
    },
];

pub static SPEC: TransformSpec = TransformSpec {
    input_label: "输入",
    output_label: "转换结果",
    input_hint: "192.168.1.1 / 3232235777 / 0xC0A80101 / ::ffff:192.168.1.1",
    output_hint: "结果会显示在这里",
    rows: 10,
    sample: "192.168.1.1",
    modes: &MODES,
    note: "反向模式接受带 0x / 0b 前缀的数值；IPv6 映射必须是 ::ffff:a.b.c.d 形式。",
};

pub fn page() -> Box<dyn Page> {
    Box::new(TransformPage::new(&SPEC))
}

#[cfg(test)]
mod tests {
    use std::net::Ipv4Addr;

    use super::*;

    #[test]
    fn dotted_and_integer_round_trip() {
        let value = parse_ipv4(" 192.168.1.1 ").unwrap();
        assert_eq!(value, 3232235777);
        assert_eq!(format_ipv4(value), "192.168.1.1");
        assert_eq!(parse_decimal("3232235777").unwrap(), value);
        assert_eq!(parse_decimal("4294967295").unwrap(), u32::MAX);
    }

    #[test]
    fn other_bases_parse() {
        assert_eq!(parse_hex("0xC0A80101").unwrap(), 0xC0A80101);
        assert_eq!(parse_hex("c0a80101").unwrap(), 0xC0A80101);
        assert_eq!(
            parse_binary("11000000.10101000.00000001.00000001").unwrap(),
            0xC0A80101
        );
        assert_eq!(
            binary_dotted(0xC0A80101),
            "11000000.10101000.00000001.00000001"
        );
    }

    #[test]
    fn ipv6_mapped_round_trip() {
        let value = 0xC0A80101;
        assert_eq!(
            to_ipv6_mapped(value).to_ipv4_mapped(),
            Some(Ipv4Addr::new(192, 168, 1, 1))
        );
        assert_eq!(from_ipv6_mapped("::ffff:192.168.1.1").unwrap(), value);
        assert_eq!(from_ipv6_mapped("::ffff:c0a8:101").unwrap(), value);
        assert_eq!(ipv6_mapped_short(value), "::ffff:192.168.1.1");
    }

    #[test]
    fn invalid_input_is_explained() {
        assert!(parse_ipv4("192.168.1.256").is_err());
        assert!(parse_ipv4("192.168.1").is_err());
        assert!(parse_ipv4("192.168.01.1").is_err());
        assert!(parse_decimal("4294967296").is_err());
        assert!(parse_hex("0xGG").is_err());
        assert!(parse_binary("0b102").is_err());
        assert!(from_ipv6_mapped("2001:db8::1").is_err());
    }
}
