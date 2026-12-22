//! 文件名匹配器、字符折叠、`*`/`?` 通配符与 `ext:` / `-ext:` 过滤。
//!
//! 对照 `rustyfiles/crates/rf-win/src/search/matcher.rs` 与 `rf-core/src/namefilter.rs` 实现。

use unicode_normalization::UnicodeNormalization;

/// 统一字符折叠：全角转半角、土耳其语 `İ`/`ı` 折为 `i`、去除拉丁/阿拉伯变音记号与 Tatweel，再转小写。
pub fn fold_search_chars(s: &str) -> Vec<char> {
    let mut out = Vec::with_capacity(s.len());
    for raw in s.chars() {
        let ch = match raw {
            '\u{3000}' => ' ',
            '\u{FF01}'..='\u{FF5E}' => char::from_u32(raw as u32 - 0xFEE0).unwrap_or(raw),
            'İ' | 'ı' | 'I' => 'i',
            '\u{0640}' => continue, // 阿拉伯语 Tatweel
            '\u{0671}' => '\u{0627}',
            other => other,
        };
        for decomposed in ch.nfd() {
            let code = decomposed as u32;
            // 跳过常见变音组合记号（拉丁重音、阿拉伯语元音符）。
            if (0x0300..=0x036F).contains(&code)
                || (0x064B..=0x065F).contains(&code)
                || code == 0x0670
            {
                continue;
            }
            match decomposed {
                'İ' | 'ı' => out.push('i'),
                c => {
                    for lower in c.to_lowercase() {
                        out.push(lower);
                    }
                }
            }
        }
    }
    out
}

/// 折叠为字符串（便于复用与评分）。
pub fn fold_search(s: &str) -> String {
    fold_search_chars(s).into_iter().collect()
}

/// `ext:` / `-ext:` 解析结果（如 `rapor ext:pdf,docx -ext:tmp`）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct NameFilter {
    /// 去掉 `ext:` / `-ext:` 后剩余的文件名查询词。
    pub name: String,
    /// 允许的扩展名（小写、无点）；空表示任意扩展名。
    pub exts: Vec<String>,
    /// 排除的扩展名（小写、无点）。
    pub not_exts: Vec<String>,
}

impl NameFilter {
    pub fn has_ext_filters(&self) -> bool {
        !self.exts.is_empty() || !self.not_exts.is_empty()
    }

    /// 文本中是否包含有效的 `ext:` 或 `-ext:` 词。
    pub fn has_ext_word(text: &str) -> bool {
        text.split_whitespace().any(|w| ext_list(w).is_some())
    }

    pub fn parse(text: &str) -> Self {
        let mut exts = Vec::new();
        let mut not_exts = Vec::new();
        let mut name = Vec::new();
        for word in text.split_whitespace() {
            match ext_list(word) {
                Some((exclude, list)) => {
                    let target = if exclude { &mut not_exts } else { &mut exts };
                    for raw_ext in list.trim_start_matches('=').split([',', ';']) {
                        let e: String = raw_ext
                            .trim()
                            .trim_start_matches(['*', '.'])
                            .nfc()
                            .flat_map(char::to_lowercase)
                            .collect();
                        if !e.is_empty() && !target.contains(&e) {
                            target.push(e);
                        }
                    }
                }
                None => name.push(word),
            }
        }
        Self {
            name: name.join(" "),
            exts,
            not_exts,
        }
    }

    /// 检查文件名扩展名是否符合 `ext:` / `-ext:` 规则；`.gitignore` 这类仅以点开头的视为无扩展名。
    pub fn ext_ok(&self, name: &str) -> bool {
        if self.exts.is_empty() && self.not_exts.is_empty() {
            return true;
        }
        let ext = match name.rsplit_once('.') {
            Some((stem, ext)) if !stem.is_empty() => ext,
            _ => return self.exts.is_empty(),
        };
        let lower =
            (!ext.is_ascii()).then(|| ext.nfc().flat_map(char::to_lowercase).collect::<String>());
        let matches_list = |list: &[String]| match &lower {
            None => list.iter().any(|e| e.eq_ignore_ascii_case(ext)),
            Some(l) => list.iter().any(|e| e == l),
        };
        !matches_list(&self.not_exts) && (self.exts.is_empty() || matches_list(&self.exts))
    }
}

fn ext_list(word: &str) -> Option<(bool, &str)> {
    let (exclude, word) = match word.strip_prefix('-') {
        Some(rest) => (true, rest),
        None => (false, word),
    };
    let head = word.get(..4)?;
    let rest = &word[4..];
    (head.eq_ignore_ascii_case("ext:") && !rest.trim_matches(['.', ',', ';', '=']).is_empty())
        .then_some((exclude, rest))
}

/// 文件名匹配器：空、折叠子串、通配符或带 `ext:` 约束。
pub enum Matcher {
    All,
    Substr {
        folded: Vec<char>,
        ascii_needle: Option<Vec<u8>>,
        has_non_ascii: bool,
    },
    Glob {
        folded: Vec<char>,
        ascii_suffix: Option<Vec<u8>>,
    },
    Ext(Box<Matcher>, NameFilter),
}

impl Matcher {
    pub fn new(pattern: &str) -> Self {
        if NameFilter::has_ext_word(pattern) {
            let filter = NameFilter::parse(pattern);
            let inner = Matcher::new(&filter.name);
            return Self::Ext(Box::new(inner), filter);
        }
        let trimmed = pattern.trim();
        let folded = fold_search_chars(trimmed);
        if folded.is_empty() {
            Self::All
        } else if folded.iter().any(|&c| c == '*' || c == '?') {
            let ascii_suffix = if trimmed.is_ascii()
                && let Some(tail) = trimmed.strip_prefix('*')
                && !tail.contains(['*', '?'])
            {
                Some(tail.bytes().map(|b| b.to_ascii_lowercase()).collect())
            } else {
                None
            };
            Self::Glob {
                folded,
                ascii_suffix,
            }
        } else {
            let has_non_ascii = folded.iter().any(|c| !c.is_ascii());
            let ascii_needle = if trimmed.is_ascii() {
                Some(
                    trimmed
                        .bytes()
                        .map(|b| match b {
                            b'A'..=b'Z' => b + 32,
                            other => other,
                        })
                        .collect(),
                )
            } else {
                None
            };
            Self::Substr {
                folded,
                ascii_needle,
                has_non_ascii,
            }
        }
    }

    /// 若为纯 ASCII 子串匹配，返回小写字节切片供零分配快路径使用。
    pub fn plain_ascii_substr(&self) -> Option<&[u8]> {
        match self {
            Self::Substr {
                ascii_needle: Some(bytes),
                ..
            } if !bytes.is_empty() => Some(bytes.as_slice()),
            _ => None,
        }
    }

    /// 是否含通配符或 `ext:` 过滤（此时不做路径/拼音补扫）。
    pub fn is_plain_text(&self) -> bool {
        matches!(self, Self::Substr { .. })
    }

    pub fn is_match(&self, name: &str) -> bool {
        match self {
            Self::All => true,
            Self::Substr {
                folded,
                ascii_needle,
                has_non_ascii,
            } => {
                if let Some(needle) = ascii_needle
                    && name.is_ascii()
                {
                    let hay = name.as_bytes();
                    return hay.len() >= needle.len()
                        && hay
                            .windows(needle.len())
                            .any(|w| w.eq_ignore_ascii_case(needle));
                }
                if *has_non_ascii && name.is_ascii() {
                    return false;
                }
                let n = fold_search_chars(name);
                n.len() >= folded.len() && n.windows(folded.len()).any(|w| w == folded.as_slice())
            }
            Self::Glob {
                folded,
                ascii_suffix,
            } => {
                if let Some(suffix) = ascii_suffix {
                    let hay = name.as_bytes();
                    if hay.len() >= suffix.len()
                        && hay[hay.len() - suffix.len()..].eq_ignore_ascii_case(suffix)
                    {
                        return true;
                    }
                    // 仅当文件名包含全角字符或土耳其语特殊字母时回退 NFD 折叠匹配，避免全量中文文件名堆分配。
                    if name.is_ascii()
                        || !name.chars().any(|c| {
                            ('\u{FF01}'..='\u{FF5E}').contains(&c) || matches!(c, 'İ' | 'ı')
                        })
                    {
                        return false;
                    }
                }
                glob_match_chars(folded, &fold_search_chars(name))
            }
            Self::Ext(m, f) => f.ext_ok(name) && m.is_match(name),
        }
    }
}

/// 迭代回溯通配符匹配：`*` 匹配任意序列，`?` 匹配任意单字符。
pub fn glob_match_chars(p: &[char], n: &[char]) -> bool {
    let (mut pi, mut ni) = (0usize, 0usize);
    let (mut star, mut mark) = (usize::MAX, 0usize);
    while ni < n.len() {
        if pi < p.len() && p[pi] == '*' {
            star = pi;
            mark = ni;
            pi += 1;
        } else if pi < p.len() && (p[pi] == '?' || p[pi] == n[ni]) {
            pi += 1;
            ni += 1;
        } else if star != usize::MAX {
            pi = star + 1;
            mark += 1;
            ni = mark;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// 字符串通配符匹配（供 `filequery.rs` 与 `scan.rs` 复用）。
pub fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let t: Vec<char> = text.chars().collect();
    glob_match_chars(&p, &t)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ext_words_are_parsed_and_checked() {
        let f = NameFilter::parse("rapor ext:.JPG,png;*.gif -ext:tmp");
        assert_eq!(f.name, "rapor");
        assert_eq!(f.exts, vec!["jpg", "png", "gif"]);
        assert_eq!(f.not_exts, vec!["tmp"]);
        assert!(f.ext_ok("photo.JPG"));
        assert!(!f.ext_ok("photo.tmp"));
        assert!(!f.ext_ok("photo.pdf"));
        assert!(!f.ext_ok(".jpg"));
        assert!(NameFilter::parse("-ext:lnk").ext_ok("README"));
        assert!(!NameFilter::parse("-ext:lnk").ext_ok("Chrome.LNK"));
        assert!(!NameFilter::has_ext_word("ext:"));
        assert!(!NameFilter::has_ext_word("next:pdf"));
        assert_eq!(
            NameFilter::parse("ext:=mp4 ext:mov ext:mp4").exts,
            ["mp4", "mov"]
        );
    }

    #[test]
    fn matcher_handles_case_folding_globs_and_ext() {
        assert!(Matcher::new("report").is_match("MyReport.PDF"));
        assert!(Matcher::new("*.rs").is_match("main.RS"));
        assert!(!Matcher::new("*.rs").is_match("main.rs.bak"));
        assert!(Matcher::new("rapor ext:pdf").is_match("RAPOR.PDF"));
        assert!(!Matcher::new("rapor ext:pdf").is_match("RAPOR.DOCX"));
        assert!(Matcher::new("IŞIK").is_match("ışık.png"));
        assert!(Matcher::new("cafe").is_match("cafe\u{0301}.pdf"));
        assert!(Matcher::new("الكتاب").is_match("ٱلْكِتَاب.pdf"));
        assert!(Matcher::new("ＡＢＣ").is_match("abc.txt"));
        assert_eq!(
            Matcher::new("Report").plain_ascii_substr(),
            Some(&b"report"[..])
        );
        assert_eq!(Matcher::new("*.pdf").plain_ascii_substr(), None);
        assert_eq!(Matcher::new("a ext:pdf").plain_ascii_substr(), None);
    }

    #[test]
    fn glob_edge_cases() {
        assert!(glob_match("a*b*c", "aXXbYYc"));
        assert!(!glob_match("a*b*c", "aXXbYY"));
        assert!(glob_match("*", ""));
        assert!(glob_match("?", "x") && !glob_match("?", ""));
    }

    #[test]
    fn glob_ascii_suffix_and_non_ascii_substr_fast_paths() {
        let pdf = Matcher::new("*.pdf");
        assert!(pdf.is_match("2025年度报告.pdf"));
        assert!(pdf.is_match("REPORT.PDF"));
        assert!(pdf.is_match("全角.ｐｄｆ"));
        assert!(!pdf.is_match("pdf.txt"));
        assert!(!pdf.is_match("a.pdf.bak"));
        assert!(!pdf.is_match("说明.docx"));

        let zh = Matcher::new("报告");
        assert!(zh.is_match("年度报告.pdf"));
        assert!(!zh.is_match("report.pdf"));
        assert!(!zh.is_match("CHROME_SETUP.EXE"));
    }
}
