//! 文本与北约音标字母表互转：字母读 Alfa…Zulu，数字读 Zero…Niner。

use crate::plugins::Page;
use crate::plugins::kit::{TransformMode, TransformPage, TransformSpec};

/// 26 个字母的北约读法（按 ICAO 文档拼写，Alfa 与 Juliett 用双写形式）。
pub const LETTERS: [(char, &str); 26] = [
    ('A', "Alfa"),
    ('B', "Bravo"),
    ('C', "Charlie"),
    ('D', "Delta"),
    ('E', "Echo"),
    ('F', "Foxtrot"),
    ('G', "Golf"),
    ('H', "Hotel"),
    ('I', "India"),
    ('J', "Juliett"),
    ('K', "Kilo"),
    ('L', "Lima"),
    ('M', "Mike"),
    ('N', "November"),
    ('O', "Oscar"),
    ('P', "Papa"),
    ('Q', "Quebec"),
    ('R', "Romeo"),
    ('S', "Sierra"),
    ('T', "Tango"),
    ('U', "Uniform"),
    ('V', "Victor"),
    ('W', "Whiskey"),
    ('X', "Xray"),
    ('Y', "Yankee"),
    ('Z', "Zulu"),
];

/// 10 个数字的读法；9 读 Niner 以免与德语 nein 混淆。
pub const DIGITS: [(char, &str); 10] = [
    ('0', "Zero"),
    ('1', "One"),
    ('2', "Two"),
    ('3', "Three"),
    ('4', "Four"),
    ('5', "Five"),
    ('6', "Six"),
    ('7', "Seven"),
    ('8', "Eight"),
    ('9', "Niner"),
];

/// 转换结果：读法文本 + 无法映射的字符清单。
pub struct Spelled {
    pub text: String,
    pub skipped: Vec<char>,
}

/// 把文本逐字符读成字母表单词；字母与数字之外的字符原样保留并记入 `skipped`。
pub fn spell(input: &str) -> Spelled {
    let mut words = Vec::new();
    let mut skipped = Vec::new();
    for ch in input.chars() {
        if ch.is_whitespace() {
            continue;
        }
        let upper = ch.to_ascii_uppercase();
        if let Some((_, word)) = LETTERS.iter().find(|(letter, _)| *letter == upper) {
            words.push((*word).to_string());
        } else if let Some((_, word)) = DIGITS.iter().find(|(digit, _)| *digit == ch) {
            words.push((*word).to_string());
        } else {
            skipped.push(ch);
            words.push(ch.to_string());
        }
    }
    Spelled {
        text: words.join(" "),
        skipped,
    }
}

/// 把字母表单词还原成文本；单词间用空白分隔，未知单词报错。
pub fn unspell(input: &str) -> Result<String, String> {
    let trimmed = input.trim();
    if trimmed.is_empty() {
        return Err("请先输入字母表读法".to_string());
    }
    let mut out = String::new();
    for (index, token) in trimmed.split_whitespace().enumerate() {
        if token.chars().count() == 1 {
            out.push_str(token);
            continue;
        }
        let lower = token.to_ascii_lowercase();
        if let Some((letter, _)) = LETTERS
            .iter()
            .find(|(_, word)| word.to_ascii_lowercase() == lower)
        {
            out.push(*letter);
        } else if let Some((digit, _)) = DIGITS
            .iter()
            .find(|(_, word)| word.to_ascii_lowercase() == lower)
        {
            out.push(*digit);
        } else {
            return Err(format!(
                "第 {} 个词「{token}」不在字母表里，可用的是 Alfa…Zulu 与 Zero…Niner",
                index + 1
            ));
        }
    }
    Ok(out)
}

fn to_spelled(input: &str) -> Result<String, String> {
    Ok(spell(input).text)
}

fn to_spelled_with_note(input: &str) -> Result<String, String> {
    let spelled = spell(input);
    if spelled.skipped.is_empty() {
        return Ok(spelled.text);
    }
    let list: String = spelled.skipped.iter().collect();
    Ok(format!("{}\n\n未映射（原样保留）：{list}", spelled.text))
}

static MODES: [TransformMode; 3] = [
    TransformMode {
        label: "文本 → 字母表",
        apply: to_spelled,
    },
    TransformMode {
        label: "字母表 → 文本",
        apply: unspell,
    },
    TransformMode {
        label: "文本 → 字母表（标注未映射）",
        apply: to_spelled_with_note,
    },
];

pub static SPEC: TransformSpec = TransformSpec {
    input_label: "输入文本",
    output_label: "结果",
    input_hint: "输入要逐字读出的文本或字母表单词",
    output_hint: "结果会显示在这里",
    rows: 8,
    sample: "RUTOOLS 2024",
    modes: &MODES,
    note: "字母用 Alfa…Zulu，数字用 Zero…Niner；空格被丢弃，标点等非字母数字字符原样保留。",
};

pub fn page() -> Box<dyn Page> {
    Box::new(TransformPage::new(&SPEC))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn spells_letters_and_digits() {
        assert_eq!(spell("AB1").text, "Alfa Bravo One");
        assert_eq!(spell("zulu").text, "Zulu Uniform Lima Uniform");
        assert_eq!(spell("9").text, "Niner");
        assert!(spell("hello world").text.starts_with("Hotel Echo"));
    }

    #[test]
    fn round_trips_text() {
        let spelled = spell("SOS 42");
        assert_eq!(unspell(&spelled.text).unwrap(), "SOS42");
    }

    #[test]
    fn keeps_unmapped_characters() {
        let spelled = spell("A-B");
        assert_eq!(spelled.skipped, vec!['-']);
        assert_eq!(spelled.text, "Alfa - Bravo");
        assert!(to_spelled_with_note("A-B").unwrap().contains("未映射"));
    }

    #[test]
    fn rejects_unknown_words() {
        assert!(unspell("").is_err());
        assert!(unspell("Alfa Nope").is_err());
    }
}
