//! 证书信息卡：纯 Rust 解析 PEM / DER 编码的 X.509 证书，展示主题、颁发者与有效期。
//!
//! 只读取证书本身的公开字段，不校验证书链或签名。

use std::io::Read;
use std::path::Path;

use base64::Engine as _;
use chrono::{Local, NaiveDate, NaiveDateTime, TimeZone, Utc};

use super::state::PreviewBody;

/// 证书文件读取上限，避免畸形大文件占用内存。
const MAX_CERT_BYTES: u64 = 1024 * 1024;

/// 以信息卡展示的证书文件扩展名。
pub(super) const EXTENSIONS: &[&str] = &["cer", "crt", "der", "pem"];

pub(super) fn is_cert_name(name: &str) -> bool {
    EXTENSIONS.contains(&super::extension_lower(name).as_str())
}

pub(super) fn load(path: &Path) -> PreviewBody {
    let mut rows = vec![
        ("类型".to_string(), "证书".to_string()),
        ("路径".to_string(), path.to_string_lossy().into_owned()),
    ];
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) => return PreviewBody::Message(format!("读取失败：{error}")),
    };
    let mut bytes = Vec::new();
    if let Err(error) = file.take(MAX_CERT_BYTES + 1).read_to_end(&mut bytes) {
        return PreviewBody::Message(format!("读取失败：{error}"));
    }
    if bytes.len() as u64 > MAX_CERT_BYTES {
        rows.push((
            "说明".to_string(),
            "证书文件过大（超过 1 MB），已跳过解析；按 Enter 用默认应用打开。".to_string(),
        ));
        return PreviewBody::Info { rows };
    }
    match parse_certificate(&bytes) {
        Some(cert) => {
            rows.push(("主题".to_string(), cert.subject));
            rows.push(("颁发者".to_string(), cert.issuer));
            rows.push((
                "有效期".to_string(),
                format!(
                    "{} 至 {}",
                    format_local(cert.not_before),
                    format_local(cert.not_after)
                ),
            ));
            if !cert.serial.is_empty() {
                rows.push(("序列号".to_string(), cert.serial));
            }
            let now = Utc::now().naive_utc();
            let status = if now > cert.not_after {
                "已过期"
            } else if now < cert.not_before {
                "尚未生效"
            } else {
                "有效"
            };
            rows.push(("状态".to_string(), status.to_string()));
            PreviewBody::Info { rows }
        }
        None => {
            rows.push((
                "说明".to_string(),
                "无法解析证书内容（支持 PEM / DER 编码的 X.509 证书）；按 Enter 用默认应用打开。"
                    .to_string(),
            ));
            PreviewBody::Info { rows }
        }
    }
}

fn format_local(utc: NaiveDateTime) -> String {
    Local
        .from_utc_datetime(&utc)
        .format("%Y-%m-%d %H:%M")
        .to_string()
}

#[derive(Debug, PartialEq, Eq)]
struct Certificate {
    subject: String,
    issuer: String,
    not_before: NaiveDateTime,
    not_after: NaiveDateTime,
    serial: String,
}

/// 尝试 PEM 证书块、直接 DER，以及无标记的 Base64 证书文本。
fn parse_certificate(bytes: &[u8]) -> Option<Certificate> {
    if let Some(der) = pem_block(bytes, "CERTIFICATE")
        && let Some(cert) = parse_der(&der)
    {
        return Some(cert);
    }
    if let Some(cert) = parse_der(bytes) {
        return Some(cert);
    }
    let text = std::str::from_utf8(bytes).ok()?;
    let compact: String = text.chars().filter(|c| !c.is_whitespace()).collect();
    if !compact.is_empty()
        && compact
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
    {
        let decoded = base64::engine::general_purpose::STANDARD
            .decode(compact)
            .ok()?;
        return parse_der(&decoded);
    }
    None
}

fn pem_block(bytes: &[u8], label: &str) -> Option<Vec<u8>> {
    let text = String::from_utf8_lossy(bytes);
    let begin = format!("-----BEGIN {label}-----");
    let end = format!("-----END {label}-----");
    let start = text.find(&begin)? + begin.len();
    let stop = text[start..].find(&end)? + start;
    let body: String = text[start..stop]
        .chars()
        .filter(|c| !c.is_whitespace())
        .collect();
    base64::engine::general_purpose::STANDARD.decode(body).ok()
}

/// 读取一个 DER TLV：标签、内容切片、整段占用的字节数。
fn read_tlv(data: &[u8]) -> Option<(u8, &[u8], usize)> {
    let tag = *data.first()?;
    let first = *data.get(1)?;
    let (length, header) = if first & 0x80 == 0 {
        (first as usize, 2)
    } else {
        let count = (first & 0x7f) as usize;
        if count == 0 || count > 4 || data.len() < 2 + count {
            return None;
        }
        let mut length = 0usize;
        for &byte in &data[2..2 + count] {
            length = (length << 8) | byte as usize;
        }
        (length, 2 + count)
    };
    let end = header.checked_add(length)?;
    if end > data.len() {
        return None;
    }
    Some((tag, &data[header..end], end))
}

/// 解析 X.509 Certificate 的 tbsCertificate：序列号、颁发者、有效期、主题。
fn parse_der(bytes: &[u8]) -> Option<Certificate> {
    let (tag, cert_body, _) = read_tlv(bytes)?;
    if tag != 0x30 {
        return None;
    }
    let (tag, tbs, _) = read_tlv(cert_body)?;
    if tag != 0x30 {
        return None;
    }
    let mut rest = tbs;
    // 可选的 version [0] EXPLICIT。
    let (tag, _, used) = read_tlv(rest)?;
    if tag == 0xA0 {
        rest = &rest[used..];
    }
    let (tag, serial_bytes, used) = read_tlv(rest)?;
    if tag != 0x02 {
        return None;
    }
    rest = &rest[used..];
    // signature AlgorithmIdentifier
    let (tag, _, used) = read_tlv(rest)?;
    if tag != 0x30 {
        return None;
    }
    rest = &rest[used..];
    let (tag, issuer_der, used) = read_tlv(rest)?;
    if tag != 0x30 {
        return None;
    }
    rest = &rest[used..];
    let (tag, validity_der, used) = read_tlv(rest)?;
    if tag != 0x30 {
        return None;
    }
    rest = &rest[used..];
    let (tag, subject_der, _) = read_tlv(rest)?;
    if tag != 0x30 {
        return None;
    }
    let (not_before, not_after) = parse_validity(validity_der)?;
    Some(Certificate {
        subject: parse_name(subject_der),
        issuer: parse_name(issuer_der),
        not_before,
        not_after,
        serial: format_serial(serial_bytes),
    })
}

/// Name ::= SEQUENCE OF SET OF AttributeTypeAndValue(SEQUENCE { OID, value })。
fn parse_name(der: &[u8]) -> String {
    let mut parts = Vec::new();
    let mut cursor = der;
    while let Some((tag, set, used)) = read_tlv(cursor) {
        cursor = &cursor[used..];
        if tag != 0x31 {
            continue;
        }
        let mut set_cursor = set;
        while let Some((atv_tag, atv, atv_used)) = read_tlv(set_cursor) {
            set_cursor = &set_cursor[atv_used..];
            if atv_tag != 0x30 {
                continue;
            }
            let Some((oid_tag, oid_der, oid_used)) = read_tlv(atv) else {
                continue;
            };
            if oid_tag != 0x06 {
                continue;
            }
            let Some((value_tag, value_der, _)) = read_tlv(&atv[oid_used..]) else {
                continue;
            };
            let label = oid_label(&decode_oid(oid_der));
            let value = decode_string(value_tag, value_der);
            if !value.is_empty() {
                parts.push(format!("{label}={value}"));
            }
        }
    }
    parts.join(", ")
}

fn decode_oid(bytes: &[u8]) -> String {
    let Some(&first) = bytes.first() else {
        return String::new();
    };
    let (a, b) = if first < 40 {
        (0u64, first as u64)
    } else if first < 80 {
        (1u64, (first - 40) as u64)
    } else {
        (2u64, (first - 80) as u64)
    };
    let mut arcs = vec![a, b];
    let mut value = 0u64;
    for &byte in &bytes[1..] {
        value = (value << 7) | (byte & 0x7f) as u64;
        if byte & 0x80 == 0 {
            arcs.push(value);
            value = 0;
        }
    }
    arcs.iter()
        .map(u64::to_string)
        .collect::<Vec<_>>()
        .join(".")
}

fn oid_label(oid: &str) -> String {
    match oid {
        "2.5.4.3" => "CN".to_string(),
        "2.5.4.6" => "C".to_string(),
        "2.5.4.7" => "L".to_string(),
        "2.5.4.8" => "ST".to_string(),
        "2.5.4.10" => "O".to_string(),
        "2.5.4.11" => "OU".to_string(),
        "2.5.4.5" => "SerialNumber".to_string(),
        "2.5.4.4" => "SN".to_string(),
        "2.5.4.9" => "STREET".to_string(),
        "2.5.4.12" => "Title".to_string(),
        "1.2.840.113549.1.9.1" => "E".to_string(),
        other => other.to_string(),
    }
}

fn decode_string(tag: u8, bytes: &[u8]) -> String {
    match tag {
        0x0c => String::from_utf8_lossy(bytes).into_owned(),
        0x13 | 0x16 | 0x12 | 0x1a | 0x14 => bytes.iter().map(|&b| b as char).collect(),
        0x1e => {
            let units: Vec<u16> = bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|pair| u16::from_be_bytes(*pair))
                .collect();
            String::from_utf16_lossy(&units)
        }
        0x1c => {
            let chars: Vec<char> = bytes
                .as_chunks::<4>()
                .0
                .iter()
                .filter_map(|chunk| char::from_u32(u32::from_be_bytes(*chunk)))
                .collect();
            chars.into_iter().collect()
        }
        _ => String::new(),
    }
}

fn format_serial(bytes: &[u8]) -> String {
    let trimmed = match bytes.iter().position(|&b| b != 0) {
        Some(index) => &bytes[index..],
        None => &[],
    };
    if trimmed.is_empty() {
        return "00".to_string();
    }
    trimmed
        .iter()
        .map(|b| format!("{b:02X}"))
        .collect::<Vec<_>>()
        .join(":")
}

fn parse_validity(der: &[u8]) -> Option<(NaiveDateTime, NaiveDateTime)> {
    let (first_tag, first, used) = read_tlv(der)?;
    let (second_tag, second, _) = read_tlv(&der[used..])?;
    Some((
        parse_time(first_tag, first)?,
        parse_time(second_tag, second)?,
    ))
}

/// UTCTime(0x17) 与 GeneralizedTime(0x18)，按 UTC 解析。
fn parse_time(tag: u8, bytes: &[u8]) -> Option<NaiveDateTime> {
    let text = std::str::from_utf8(bytes)
        .ok()?
        .trim_end_matches('\0')
        .trim();
    let digits: Vec<u8> = text
        .bytes()
        .take_while(u8::is_ascii_digit)
        .map(|b| b - b'0')
        .collect();
    let (year, offset) = match tag {
        0x17 => {
            if digits.len() != 10 && digits.len() != 12 {
                return None;
            }
            let yy = i32::from(digits[0]) * 10 + i32::from(digits[1]);
            let year = if yy >= 50 { 1900 + yy } else { 2000 + yy };
            (year, 2)
        }
        0x18 => {
            if digits.len() < 12 {
                return None;
            }
            let year = i32::from(digits[0]) * 1000
                + i32::from(digits[1]) * 100
                + i32::from(digits[2]) * 10
                + i32::from(digits[3]);
            (year, 4)
        }
        _ => return None,
    };
    let value = |index: usize| -> u32 { u32::from(digits[offset + index]) };
    let month = value(0) * 10 + value(1);
    let day = value(2) * 10 + value(3);
    let hour = value(4) * 10 + value(5);
    let minute = value(6) * 10 + value(7);
    let second = if digits.len() >= offset + 10 {
        value(8) * 10 + value(9)
    } else {
        0
    };
    let _ = (month, day, hour, minute, second);
    NaiveDate::from_ymd_opt(year, month, day)?.and_hms_opt(hour, minute, second)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tlv(tag: u8, body: &[u8]) -> Vec<u8> {
        let mut out = vec![tag];
        if body.len() < 0x80 {
            out.push(body.len() as u8);
        } else {
            out.push(0x82);
            out.push((body.len() >> 8) as u8);
            out.push((body.len() & 0xff) as u8);
        }
        out.extend_from_slice(body);
        out
    }

    fn seq(body: &[u8]) -> Vec<u8> {
        tlv(0x30, body)
    }

    fn name(cn: &str, org: &str) -> Vec<u8> {
        let cn_atv = seq(&[tlv(0x06, &[0x55, 0x04, 0x03]), tlv(0x0c, cn.as_bytes())].concat());
        let org_atv = seq(&[tlv(0x06, &[0x55, 0x04, 0x0a]), tlv(0x0c, org.as_bytes())].concat());
        seq(&[tlv(0x31, &cn_atv), tlv(0x31, &org_atv)].concat())
    }

    fn sample_der() -> Vec<u8> {
        let version = tlv(0xa0, &tlv(0x02, &[2]));
        let serial = tlv(0x02, &[0x12, 0x34]);
        let alg = seq(&tlv(
            0x06,
            &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0b],
        ));
        let issuer = name("Test CA", "Example CA");
        let validity = seq(&[tlv(0x17, b"250101000000Z"), tlv(0x17, b"261231235959Z")].concat());
        let subject = name("Test Leaf", "Example Org");
        let tbs = seq(&[version, serial, alg.clone(), issuer, validity, subject].concat());
        seq(&[tbs, alg, tlv(0x03, &[0x00])].concat())
    }

    #[test]
    fn parses_der_fields() {
        let cert = parse_certificate(&sample_der()).expect("证书可解析");
        assert_eq!(cert.subject, "CN=Test Leaf, O=Example Org");
        assert_eq!(cert.issuer, "CN=Test CA, O=Example CA");
        assert_eq!(cert.serial, "12:34");
        assert_eq!(
            cert.not_before,
            NaiveDate::from_ymd_opt(2025, 1, 1)
                .unwrap()
                .and_hms_opt(0, 0, 0)
                .unwrap()
        );
        assert_eq!(
            cert.not_after,
            NaiveDate::from_ymd_opt(2026, 12, 31)
                .unwrap()
                .and_hms_opt(23, 59, 59)
                .unwrap()
        );
    }

    #[test]
    fn parses_pem_and_unmarked_base64() {
        let der = sample_der();
        let b64 = base64::engine::general_purpose::STANDARD.encode(&der);
        let pem = format!("-----BEGIN CERTIFICATE-----\n{b64}\n-----END CERTIFICATE-----\n");
        let from_pem = parse_certificate(pem.as_bytes()).expect("PEM 可解析");
        assert_eq!(from_pem.subject, "CN=Test Leaf, O=Example Org");
        let from_b64 = parse_certificate(b64.as_bytes()).expect("裸 Base64 可解析");
        assert_eq!(from_b64.subject, from_pem.subject);
    }

    #[test]
    fn invalid_certificate_still_shows_info_card() {
        let dir = std::env::temp_dir().join(format!("rt-preview-cert-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("broken.pem");
        std::fs::write(&path, b"not a certificate").unwrap();
        let state = super::super::state::load(&path);
        match state.body {
            PreviewBody::Info { rows } => {
                assert!(rows.iter().any(|(k, v)| k == "类型" && v == "证书"));
                assert!(
                    rows.iter()
                        .any(|(k, v)| k == "说明" && v.contains("无法解析证书"))
                );
            }
            _ => panic!("损坏证书应显示信息卡"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn reads_extensions() {
        assert!(is_cert_name("a.PEM"));
        assert!(is_cert_name("root.crt"));
        assert!(is_cert_name("cert.der"));
        assert!(!is_cert_name("note.txt"));
    }

    #[test]
    fn decodes_utf8_subject_and_handles_odd_generalized_time() {
        let version = tlv(0xa0, &tlv(0x02, &[2]));
        let serial = tlv(0x02, &[0x01]);
        let alg = seq(&tlv(
            0x06,
            &[0x2a, 0x86, 0x48, 0x86, 0xf7, 0x0d, 0x01, 0x01, 0x0b],
        ));
        let issuer = name("测试颁发者", "示例机构");
        let validity =
            seq(&[tlv(0x18, b"20250101000000Z"), tlv(0x18, b"20261231235959Z")].concat());
        let subject = name("测试证书", "示例组织");
        let tbs = seq(&[version, serial, alg.clone(), issuer, validity, subject].concat());
        let der = seq(&[tbs, alg, tlv(0x03, &[0x00])].concat());
        let cert = parse_certificate(&der).expect("含中文 UTF8String 证书应可解析");
        assert_eq!(cert.subject, "CN=测试证书, O=示例组织");
        assert_eq!(cert.issuer, "CN=测试颁发者, O=示例机构");

        // 13 位数字的 GeneralizedTime 不得越界 panic。
        let parsed = parse_time(0x18, b"2025010100001Z").expect("13 位 GeneralizedTime 应安全解析");
        assert_eq!(
            parsed,
            NaiveDate::from_ymd_opt(2025, 1, 1)
                .unwrap()
                .and_hms_opt(0, 0, 0)
                .unwrap()
        );
    }
}
