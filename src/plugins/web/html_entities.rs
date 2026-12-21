//! HTML 实体：转义 5 个关键字符，解码常见命名实体与数字实体。

use crate::plugins::Page;
use crate::plugins::kit::{TransformMode, TransformPage, TransformSpec};

/// 常见命名实体表：名称（不含 & 与 ;）与对应字符。
///
/// 只覆盖日常排版与符号场景，不是 HTML5 的完整实体表。
pub const NAMED: &[(&str, char)] = &[
    ("amp", '&'),
    ("lt", '<'),
    ("gt", '>'),
    ("quot", '"'),
    ("apos", '\''),
    ("nbsp", '\u{00A0}'),
    ("copy", '\u{00A9}'),
    ("reg", '\u{00AE}'),
    ("trade", '\u{2122}'),
    ("hellip", '\u{2026}'),
    ("mdash", '\u{2014}'),
    ("ndash", '\u{2013}'),
    ("lsquo", '\u{2018}'),
    ("rsquo", '\u{2019}'),
    ("ldquo", '\u{201C}'),
    ("rdquo", '\u{201D}'),
    ("laquo", '\u{00AB}'),
    ("raquo", '\u{00BB}'),
    ("middot", '\u{00B7}'),
    ("bull", '\u{2022}'),
    ("dagger", '\u{2020}'),
    ("deg", '\u{00B0}'),
    ("plusmn", '\u{00B1}'),
    ("times", '\u{00D7}'),
    ("divide", '\u{00F7}'),
    ("frac12", '\u{00BD}'),
    ("frac14", '\u{00BC}'),
    ("frac34", '\u{00BE}'),
    ("sup2", '\u{00B2}'),
    ("sup3", '\u{00B3}'),
    ("micro", '\u{00B5}'),
    ("para", '\u{00B6}'),
    ("sect", '\u{00A7}'),
    ("euro", '\u{20AC}'),
    ("pound", '\u{00A3}'),
    ("yen", '\u{00A5}'),
    ("cent", '\u{00A2}'),
    ("larr", '\u{2190}'),
    ("rarr", '\u{2192}'),
    ("uarr", '\u{2191}'),
    ("darr", '\u{2193}'),
    ("harr", '\u{2194}'),
    ("infin", '\u{221E}'),
    ("ne", '\u{2260}'),
    ("le", '\u{2264}'),
    ("ge", '\u{2265}'),
    ("radic", '\u{221A}'),
    ("sum", '\u{2211}'),
    ("prod", '\u{220F}'),
    ("alpha", '\u{03B1}'),
    ("beta", '\u{03B2}'),
    ("gamma", '\u{03B3}'),
    ("delta", '\u{03B4}'),
    ("pi", '\u{03C0}'),
    ("sigma", '\u{03C3}'),
    ("omega", '\u{03C9}'),
    ("check", '\u{2713}'),
    ("cross", '\u{2717}'),
    ("star", '\u{2606}'),
    ("starf", '\u{2605}'),
    ("hearts", '\u{2665}'),
    ("spades", '\u{2660}'),
    ("clubs", '\u{2663}'),
    ("diams", '\u{2666}'),
];

/// 转义 5 个在 HTML 里有语法含义的字符，其余原样保留。
pub fn escape(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for ch in input.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(ch),
        }
    }
    out
}

/// 解码实体；未知实体原样保留，避免把用户内容改坏。
pub fn decode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'&' {
            let ch = input[index..].chars().next().unwrap_or('\u{FFFD}');
            out.push(ch);
            index += ch.len_utf8();
            continue;
        }
        match decode_at(input, index + 1) {
            Some((ch, next)) => {
                out.push(ch);
                index = next;
            }
            None => {
                out.push('&');
                index += 1;
            }
        }
    }
    out
}

/// 从 `start`（`&` 之后）解析一个实体，返回字符与实体之后的字节位置。
fn decode_at(input: &str, start: usize) -> Option<(char, usize)> {
    let rest = input.get(start..)?;
    let end = rest.find(';')?;
    // 实体名一般不超过 10 个字符，过长的片段多半不是实体。
    if end == 0 || end > 12 {
        return None;
    }
    let name = &rest[..end];
    let ch = if let Some(number) = name.strip_prefix('#') {
        let code = if let Some(hex) = number
            .strip_prefix('x')
            .or_else(|| number.strip_prefix('X'))
        {
            u32::from_str_radix(hex, 16).ok()?
        } else {
            number.parse::<u32>().ok()?
        };
        char::from_u32(code)?
    } else {
        NAMED
            .iter()
            .find(|(key, _)| *key == name)
            .map(|(_, ch)| *ch)?
    };
    Some((ch, start + end + 1))
}

/// 把 `&` 写成实体名，用于生成实体文本。
#[allow(dead_code)]
pub fn entity_name(ch: char) -> Option<&'static str> {
    NAMED
        .iter()
        .find(|(_, value)| *value == ch)
        .map(|(key, _)| *key)
}

fn escape_mode(input: &str) -> Result<String, String> {
    Ok(escape(input))
}

fn decode_mode(input: &str) -> Result<String, String> {
    Ok(decode(input))
}

static MODES: [TransformMode; 2] = [
    TransformMode {
        label: "转义",
        apply: escape_mode,
    },
    TransformMode {
        label: "解码",
        apply: decode_mode,
    },
];

static SPEC: TransformSpec = TransformSpec {
    input_label: "输入",
    output_label: "结果",
    input_hint: "例如 <a href=\"x\">链接 & 说明</a> 或 &lt;p&gt;",
    output_hint: "转义或解码结果会显示在这里",
    rows: 10,
    sample: "<p class=\"note\">价格 &lt; 100 &amp; 库存 &gt; 0</p>",
    modes: &MODES,
    note: "转义只处理 & < > \" ' 五个字符；解码支持常见命名实体与 &#65;、&#x41; 两种数字写法，未知实体原样保留。",
};

pub fn page() -> Box<dyn Page> {
    Box::new(TransformPage::new(&SPEC))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escapes_the_five_syntax_characters() {
        assert_eq!(escape("<a href=\"x\">"), "&lt;a href=&quot;x&quot;&gt;");
        assert_eq!(escape("a & b"), "a &amp; b");
        assert_eq!(escape("it's"), "it&#39;s");
        assert_eq!(escape("中文原样"), "中文原样");
    }

    #[test]
    fn decodes_named_and_numeric_entities() {
        assert_eq!(decode("&lt;p&gt;"), "<p>");
        assert_eq!(decode("&#65;&#x41;&#x4e2d;"), "AA中");
        assert_eq!(decode("&nbsp;&hellip;"), "\u{00A0}\u{2026}");
    }

    #[test]
    fn keeps_unknown_or_broken_entities() {
        assert_eq!(decode("&unknown;"), "&unknown;");
        assert_eq!(decode("a & b"), "a & b");
        assert_eq!(decode("100 &lt 200"), "100 &lt 200");
        assert_eq!(decode("&#xZZ;"), "&#xZZ;");
    }

    #[test]
    fn escape_decode_round_trip() {
        let text = "<div class=\"a\">中文 & 'x'</div>";
        assert_eq!(decode(&escape(text)), text);
        assert_eq!(entity_name('<'), Some("lt"));
        assert_eq!(entity_name('中'), None);
    }
}
