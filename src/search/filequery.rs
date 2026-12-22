//! 文件搜索的轻量语法：`*.pdf`、`size:>10M`、`modified:today`、`in:下载`。
//! 纯解析与匹配逻辑，不碰文件系统。

use std::time::{SystemTime, UNIX_EPOCH};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SizeOp {
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SizeFilter {
    pub op: SizeOp,
    pub bytes: u64,
}

impl SizeFilter {
    pub fn matches(self, size: u64) -> bool {
        match self.op {
            SizeOp::Lt => size < self.bytes,
            SizeOp::Le => size <= self.bytes,
            SizeOp::Gt => size > self.bytes,
            SizeOp::Ge => size >= self.bytes,
            SizeOp::Eq => size == self.bytes,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TimeFilter {
    pub after: Option<u64>,
    pub before: Option<u64>,
}

use super::finder::matcher::NameFilter;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct FileQuery {
    pub keywords: Vec<String>,
    pub globs: Vec<String>,
    pub in_terms: Vec<String>,
    pub ext_filter: NameFilter,
    pub size: Option<SizeFilter>,
    pub modified: Option<TimeFilter>,
    pub invalid: Vec<String>,
}

impl FileQuery {
    pub fn parse(raw: &str, now: u64) -> Self {
        let mut query = Self::default();
        let mut ext_words = Vec::new();
        for token in tokenize(raw) {
            let lower = token.to_lowercase();
            if lower.starts_with("ext:") || lower.starts_with("-ext:") {
                if NameFilter::has_ext_word(&token) {
                    ext_words.push(token);
                } else {
                    query.keywords.push(lower);
                }
            } else if let Some(rest) = lower.strip_prefix("size:") {
                if let Some(filter) = parse_size(rest) {
                    query.size = Some(filter);
                } else {
                    query.invalid.push(token);
                }
            } else if let Some(rest) = lower.strip_prefix("modified:") {
                if let Some(filter) = parse_modified(rest, now) {
                    query.modified = Some(filter);
                } else {
                    query.invalid.push(token);
                }
            } else if lower.starts_with("in:") {
                let rest = &token[3..];
                let term = rest.trim_matches('"').replace('/', "\\").to_lowercase();
                if !term.is_empty() {
                    query.in_terms.push(term);
                }
            } else if token.contains('*') || token.contains('?') {
                query.globs.push(lower.replace('/', "\\"));
            } else {
                query.keywords.push(lower);
            }
        }
        if !ext_words.is_empty() {
            query.ext_filter = NameFilter::parse(&ext_words.join(" "));
        }
        query
    }

    pub fn has_filters(&self) -> bool {
        !self.globs.is_empty()
            || !self.in_terms.is_empty()
            || self.ext_filter.has_ext_filters()
            || self.size.is_some()
            || self.modified.is_some()
    }

    pub fn needs_metadata(&self) -> bool {
        self.size.is_some() || self.modified.is_some()
    }

    /// 交给 FileIndex::search 的候选关键词；全是元数据条件时返回 None（改走 browse 采样）。
    pub fn candidate_text(&self) -> Option<String> {
        if let Some(word) = self.keywords.iter().max_by_key(|word| word.chars().count()) {
            return Some(word.clone());
        }
        if let Some(literal) = self
            .globs
            .iter()
            .flat_map(|glob| glob.split(['*', '?']))
            .map(|part| part.trim_matches(|ch| ch == '.' || ch == '\\' || ch == '/'))
            .filter(|part| part.chars().count() >= 2)
            .max_by_key(|part| part.chars().count())
        {
            return Some(literal.to_string());
        }
        if let Some(term) = self.in_terms.iter().max_by_key(|term| term.chars().count()) {
            let segment = term.rsplit(['\\', '/']).next().unwrap_or(term);
            if segment.chars().count() >= 2 {
                return Some(segment.to_string());
            }
        }
        if let Some(ext) = self
            .ext_filter
            .exts
            .iter()
            .filter(|e| e.chars().count() >= 2)
            .max_by_key(|e| e.chars().count())
        {
            return Some(format!(".{ext}"));
        }
        None
    }

    /// 不需要读文件元数据的过滤（文件名、路径、通配符）。
    pub fn matches_pre(&self, name: &str, path: &str, is_dir: bool) -> bool {
        if is_dir && (!self.globs.is_empty() || !self.ext_filter.exts.is_empty()) {
            return false;
        }
        if !self.ext_filter.ext_ok(name) {
            return false;
        }
        let name_lower = name.to_lowercase();
        let path_lower = path.replace('/', "\\").to_lowercase();
        if !self.keywords.iter().all(|word| path_lower.contains(word)) {
            return false;
        }
        for glob in &self.globs {
            let hit = if glob.contains('\\') {
                super::finder::glob_match(glob, &path_lower)
                    || (!glob.starts_with('*')
                        && super::finder::glob_match(&format!("*\\{glob}"), &path_lower))
            } else {
                super::finder::glob_match(glob, &name_lower)
            };
            if !hit {
                return false;
            }
        }
        self.in_terms
            .iter()
            .all(|term| in_term_matches(term, &path_lower))
    }

    pub fn matches_metadata(&self, size: u64, modified: Option<SystemTime>, is_dir: bool) -> bool {
        if self
            .size
            .is_some_and(|filter| is_dir || !filter.matches(size))
        {
            return false;
        }
        if let Some(filter) = self.modified {
            let Some(time) = modified else {
                return false;
            };
            let secs = time
                .duration_since(UNIX_EPOCH)
                .map(|duration| duration.as_secs())
                .unwrap_or(0);
            if filter.after.is_some_and(|after| secs < after) {
                return false;
            }
            if filter.before.is_some_and(|before| secs >= before) {
                return false;
            }
        }
        true
    }
}

pub(crate) fn in_term_aliases(term: &str) -> &'static [&'static str] {
    match term {
        "下载" => &["downloads"],
        "桌面" => &["desktop"],
        "文档" => &["documents"],
        "图片" => &["pictures"],
        "音乐" => &["music"],
        "视频" => &["videos"],
        _ => &[],
    }
}

pub(crate) fn in_term_matches(term: &str, path: &str) -> bool {
    let dir_part = path.rsplit_once('\\').map_or("", |(dir, _)| dir);
    let term = term.trim_end_matches('\\');
    if term.is_empty() || dir_part.is_empty() {
        return false;
    }
    if term.contains('\\') || term.contains(':') {
        return dir_part == term
            || dir_part.starts_with(&format!("{term}\\"))
            || dir_part.ends_with(&format!("\\{term}"))
            || dir_part.contains(&format!("\\{term}\\"));
    }
    if dir_part.split('\\').any(|seg| seg == term) {
        return true;
    }
    let aliases = in_term_aliases(term);
    if aliases
        .iter()
        .any(|alias| dir_part.split('\\').any(|seg| seg == *alias))
    {
        return true;
    }
    // 中文或自定义短词允许作为单个目录段内的子串，但绝不匹配文件名本身。
    dir_part.split('\\').any(|seg| seg.contains(term))
}

fn tokenize(raw: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut current = String::new();
    let mut quote: Option<char> = None;
    for ch in raw.chars() {
        if let Some(q) = quote {
            if ch == q {
                quote = None;
            } else {
                current.push(ch);
            }
        } else if ch == '"' || ch == '\'' {
            quote = Some(ch);
        } else if ch.is_whitespace() {
            if !current.is_empty() {
                out.push(std::mem::take(&mut current));
            }
        } else {
            current.push(ch);
        }
    }
    if !current.is_empty() {
        out.push(current);
    }
    out
}

fn parse_size(rest: &str) -> Option<SizeFilter> {
    let text = rest.trim();
    let (op, text) = if let Some(rest) = text.strip_prefix(">=") {
        (SizeOp::Ge, rest)
    } else if let Some(rest) = text.strip_prefix("<=") {
        (SizeOp::Le, rest)
    } else if let Some(rest) = text.strip_prefix('>') {
        (SizeOp::Gt, rest)
    } else if let Some(rest) = text.strip_prefix('<') {
        (SizeOp::Lt, rest)
    } else if let Some(rest) = text.strip_prefix('=') {
        (SizeOp::Eq, rest)
    } else {
        (SizeOp::Eq, text)
    };
    let split = text
        .find(|c: char| !c.is_ascii_digit() && c != '.')
        .unwrap_or(text.len());
    let (number, unit) = text.split_at(split);
    let number: f64 = number.parse().ok()?;
    if !number.is_finite() || number < 0.0 {
        return None;
    }
    let multiplier = match unit.trim() {
        "" | "b" => 1.0,
        "k" | "kb" => 1024.0,
        "m" | "mb" => 1024.0 * 1024.0,
        "g" | "gb" => 1024.0 * 1024.0 * 1024.0,
        "t" | "tb" => 1024.0 * 1024.0 * 1024.0 * 1024.0,
        _ => return None,
    };
    Some(SizeFilter {
        op,
        bytes: (number * multiplier) as u64,
    })
}

fn parse_modified(rest: &str, now: u64) -> Option<TimeFilter> {
    use chrono::{Local, NaiveDate, TimeZone};
    let text = rest.trim();
    let now_dt = Local.timestamp_opt(now as i64, 0).single()?;
    let today = now_dt.date_naive();
    let start = |date: NaiveDate| -> Option<u64> {
        Local
            .from_local_datetime(&date.and_hms_opt(0, 0, 0)?)
            .earliest()
            .map(|dt| dt.timestamp().max(0) as u64)
    };
    if text == "today" {
        return Some(TimeFilter {
            after: start(today),
            before: today.succ_opt().and_then(start),
        });
    }
    if text == "yesterday" {
        let yesterday = today.pred_opt()?;
        return Some(TimeFilter {
            after: start(yesterday),
            before: start(today),
        });
    }
    if text == "week" {
        return Some(TimeFilter {
            after: Some(now.saturating_sub(7 * 86_400)),
            before: None,
        });
    }
    if let Some(days) = text.strip_suffix('d').and_then(|n| n.parse::<u64>().ok()) {
        return Some(TimeFilter {
            after: Some(now.saturating_sub(days.saturating_mul(86_400))),
            before: None,
        });
    }
    let date = NaiveDate::parse_from_str(text, "%Y-%m-%d").ok()?;
    Some(TimeFilter {
        after: start(date),
        before: date.succ_opt().and_then(start),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_globs_size_modified_and_in() {
        let now = 1_800_000_000;
        let q = FileQuery::parse("报告 *.pdf size:>10M modified:today in:下载", now);
        assert_eq!(q.keywords, vec!["报告"]);
        assert_eq!(q.globs, vec!["*.pdf"]);
        assert_eq!(
            q.size,
            Some(SizeFilter {
                op: SizeOp::Gt,
                bytes: 10 * 1024 * 1024
            })
        );
        assert!(q.modified.is_some());
        assert_eq!(q.in_terms, vec!["下载"]);
        assert!(q.invalid.is_empty());
    }

    #[test]
    fn glob_and_metadata_match() {
        let q = FileQuery::parse("*.pdf size:>=2K", 0);
        assert!(q.matches_pre("Report.PDF", "D:\\docs\\Report.PDF", false));
        assert!(!q.matches_pre("Report.PDF", "D:\\docs\\Report.PDF", true));
        assert!(!q.matches_pre("Report.docx", "D:\\docs\\Report.docx", false));
        assert!(q.matches_metadata(2048, None, false));
        assert!(!q.matches_metadata(2047, None, false));
    }

    #[test]
    fn in_downloads_aliases_and_quoted_paths() {
        let q = FileQuery::parse("in:下载", 0);
        assert!(q.matches_pre("a.txt", "C:\\Users\\me\\Downloads\\a.txt", false));
        assert!(!q.matches_pre("a.txt", "C:\\Users\\me\\Documents\\a.txt", false));
        let q = FileQuery::parse("in:\"D:\\My Files\\子目录\"", 0);
        assert_eq!(q.in_terms, vec!["d:\\my files\\子目录"]);
        assert!(q.matches_pre("a.txt", "D:\\My Files\\子目录\\a.txt", false));
    }

    #[test]
    fn candidate_text_prefers_keywords_then_glob_literal() {
        assert_eq!(
            FileQuery::parse("报告 *.pdf", 0)
                .candidate_text()
                .as_deref(),
            Some("报告")
        );
        assert_eq!(
            FileQuery::parse("*.pdf", 0).candidate_text().as_deref(),
            Some("pdf")
        );
        assert_eq!(FileQuery::parse("size:>10M", 0).candidate_text(), None);
    }

    #[test]
    fn invalid_size_is_reported_not_keyword() {
        let q = FileQuery::parse("size:nope", 0);
        assert_eq!(q.invalid, vec!["size:nope"]);
        assert!(q.keywords.is_empty());
    }

    #[test]
    fn candidate_text_falls_back_from_short_glob_to_in_term() {
        let q = FileQuery::parse("*.c in:documents", 0);
        assert_eq!(q.candidate_text().as_deref(), Some("documents"));
    }

    #[test]
    fn case_insensitive_in_and_slash_glob_match() {
        let q = FileQuery::parse("In:下载 src/*.rs", 0);
        assert_eq!(q.in_terms, vec!["下载"]);
        assert_eq!(q.globs, vec!["src\\*.rs"]);
        assert!(q.matches_pre(
            "main.rs",
            "C:\\Users\\me\\Downloads\\proj\\src\\main.rs",
            false
        ));
        assert!(!q.matches_pre(
            "main.rs",
            "C:\\Users\\me\\Documents\\proj\\src\\main.rs",
            false
        ));
        // in: 条件仅匹配父目录，不误匹配文件名。
        let only_in = FileQuery::parse("iN:report", 0);
        assert!(!only_in.matches_pre("report.txt", "C:\\other\\report.txt", false));
        assert!(only_in.matches_pre("a.txt", "C:\\report\\a.txt", false));
    }

    #[test]
    fn ext_and_minus_ext_filter_match_and_candidate() {
        let q = FileQuery::parse("报告 ext:pdf,docx -ext:docx", 0);
        assert!(q.has_filters());
        assert!(q.matches_pre("年度报告.PDF", "D:\\docs\\年度报告.PDF", false));
        assert!(!q.matches_pre("年度报告.docx", "D:\\docs\\年度报告.docx", false));
        assert!(!q.matches_pre("年度报告.pdf", "D:\\docs\\年度报告.pdf", true));
        assert_eq!(
            FileQuery::parse("ext:pdf", 0).candidate_text().as_deref(),
            Some(".pdf")
        );
    }
}
