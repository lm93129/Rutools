//! 大小写与命名风格转换：camel / Pascal / snake / kebab / CONSTANT / Title。

use crate::plugins::Page;
use crate::plugins::kit::{TransformMode, TransformPage, TransformSpec};

/// 把任意命名拆成单词：分隔符、大小写边界与缩写边界都会切开。
pub fn words(input: &str) -> Vec<String> {
    let chars: Vec<char> = input.chars().collect();
    let mut out = Vec::new();
    let mut current = String::new();
    for (i, ch) in chars.iter().copied().enumerate() {
        if !ch.is_alphanumeric() {
            if !current.is_empty() {
                out.push(std::mem::take(&mut current));
            }
            continue;
        }
        if !current.is_empty() {
            let prev = current.chars().last().unwrap_or(' ');
            let next_lower = chars.get(i + 1).is_some_and(|c| c.is_lowercase());
            let boundary = (ch.is_uppercase() && (prev.is_lowercase() || prev.is_ascii_digit()))
                || (ch.is_uppercase() && prev.is_uppercase() && next_lower);
            if boundary {
                out.push(std::mem::take(&mut current));
            }
        }
        current.push(ch);
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

fn capitalize(word: &str) -> String {
    let mut chars = word.chars();
    match chars.next() {
        Some(first) => {
            let mut out = first.to_uppercase().collect::<String>();
            out.extend(chars.flat_map(|c| c.to_lowercase()));
            out
        }
        None => String::new(),
    }
}

pub fn camel(input: &str) -> Result<String, String> {
    let mut out = String::new();
    for (i, word) in words(input).iter().enumerate() {
        if i == 0 {
            out.extend(word.chars().flat_map(|c| c.to_lowercase()));
        } else {
            out.push_str(&capitalize(word));
        }
    }
    Ok(out)
}

pub fn pascal(input: &str) -> Result<String, String> {
    Ok(words(input).iter().map(|w| capitalize(w)).collect())
}

fn join_lower(input: &str, sep: &str) -> Result<String, String> {
    Ok(words(input)
        .iter()
        .map(|w| w.to_lowercase())
        .collect::<Vec<_>>()
        .join(sep))
}

fn join_upper(input: &str, sep: &str) -> Result<String, String> {
    Ok(words(input)
        .iter()
        .map(|w| w.to_uppercase())
        .collect::<Vec<_>>()
        .join(sep))
}

fn title(input: &str) -> Result<String, String> {
    Ok(words(input)
        .iter()
        .map(|w| capitalize(w))
        .collect::<Vec<_>>()
        .join(" "))
}

fn lower(input: &str) -> Result<String, String> {
    Ok(input.to_lowercase())
}

fn upper(input: &str) -> Result<String, String> {
    Ok(input.to_uppercase())
}

static MODES: [TransformMode; 8] = [
    TransformMode {
        label: "camelCase",
        apply: camel,
    },
    TransformMode {
        label: "PascalCase",
        apply: pascal,
    },
    TransformMode {
        label: "snake_case",
        apply: |s| join_lower(s, "_"),
    },
    TransformMode {
        label: "kebab-case",
        apply: |s| join_lower(s, "-"),
    },
    TransformMode {
        label: "CONSTANT_CASE",
        apply: |s| join_upper(s, "_"),
    },
    TransformMode {
        label: "Title Case",
        apply: title,
    },
    TransformMode {
        label: "小写",
        apply: lower,
    },
    TransformMode {
        label: "大写",
        apply: upper,
    },
];

pub static SPEC: TransformSpec = TransformSpec {
    input_label: "原始文本",
    output_label: "转换结果",
    input_hint: "输入变量名、标题或任意词组",
    output_hint: "结果会显示在这里",
    rows: 8,
    sample: "HTTP server_config v2",
    modes: &MODES,
    note: "命名风格转换会丢弃空格与标点；连续大写缩写会按单词边界拆分。",
};

pub fn page() -> Box<dyn Page> {
    Box::new(TransformPage::new(&SPEC))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_words() {
        assert_eq!(words("hello world"), vec!["hello", "world"]);
        assert_eq!(words("foo_bar-baz"), vec!["foo", "bar", "baz"]);
        assert_eq!(words("HTTPServer"), vec!["HTTP", "Server"]);
        assert_eq!(words("v2Beta"), vec!["v2", "Beta"]);
        assert_eq!(words("中文 内容"), vec!["中文", "内容"]);
    }

    #[test]
    fn converts_styles() {
        assert_eq!(camel("hello world").unwrap(), "helloWorld");
        assert_eq!(pascal("hello_world").unwrap(), "HelloWorld");
        assert_eq!(join_lower("HelloWorld", "_").unwrap(), "hello_world");
        assert_eq!(join_lower("HelloWorld", "-").unwrap(), "hello-world");
        assert_eq!(join_upper("hello world", "_").unwrap(), "HELLO_WORLD");
        assert_eq!(title("hello WORLD").unwrap(), "Hello World");
    }

    #[test]
    fn handles_abbreviations() {
        assert_eq!(camel("HTTP server").unwrap(), "httpServer");
        assert_eq!(pascal("user_id").unwrap(), "UserId");
    }
}
