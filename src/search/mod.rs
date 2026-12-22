//! 查询解析、拼音索引与结果打分。
//!
//! 纯逻辑模块：不碰 Win32、不碰界面，方便单测。

pub mod apps;
pub mod bookmarks;
pub mod clipboard;
pub mod filequery;
pub mod finder;
pub mod launcher;
pub mod syssettings;
pub mod tools;
pub mod winsearch;

use pinyin::ToPinyin;

/// 一次最多返回的结果数。
pub const MAX_RESULTS: usize = 60;

/// 输入前缀决定搜哪一类来源。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Mode {
    All,
    Commands,
    Windows,
    Clipboard,
    Files,
    Content,
    Calc,
}

impl Mode {
    /// 结果区标题，也用于空结果时的提示。
    pub fn hint(self) -> &'static str {
        match self {
            Mode::All => "文件、书签、应用、设置、剪贴板与命令",
            Mode::Commands => "内置命令与工具",
            Mode::Windows => "打开的窗口",
            Mode::Clipboard => "剪贴板历史",
            Mode::Files => "文件与文件夹",
            Mode::Content => "文件内容（Windows Search）",
            Mode::Calc => "计算表达式",
        }
    }

    pub fn empty_hint(self) -> &'static str {
        match self {
            Mode::All => "试试「微信」、\"显示\"、\"github\" 或「=1+2」",
            Mode::Commands => "试试「控制面板」「hosts」「取色」",
            Mode::Windows => "没有打开的窗口匹配",
            Mode::Clipboard => "按 # 后输入内容筛选剪贴板",
            Mode::Files => "输入 ~文件名 开始搜索；空的 ~ 显示最近文件",
            Mode::Content => "输入 ?关键词 搜索文件内容；需在设置中开启 Windows Search 内容搜索",
            Mode::Calc => "输入算式，例如 =12*30",
        }
    }
}

/// 解析后的输入。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Parsed {
    pub mode: Mode,
    pub text: String,
}

/// 解析前缀：`>` 命令、`@` 窗口、`#` 剪贴板、`~` 文件、`=` 计算。
pub fn parse(raw: &str) -> Parsed {
    let trimmed = raw.trim();
    if let Some(rest) = file_alias_query(trimmed) {
        return Parsed {
            mode: Mode::Files,
            text: normalize(rest),
        };
    }
    let (mode, rest) = match trimmed.chars().next() {
        Some('>') => (Mode::Commands, &trimmed[1..]),
        Some('@') => (Mode::Windows, &trimmed[1..]),
        Some('#') => (Mode::Clipboard, &trimmed[1..]),
        Some('~') => (Mode::Files, &trimmed[1..]),
        Some('?') => (Mode::Content, &trimmed[1..]),
        Some('=') => (Mode::Calc, &trimmed[1..]),
        _ => (Mode::All, trimmed),
    };
    Parsed {
        mode,
        text: normalize(rest),
    }
}

/// 文件搜索关键词别名：本地搜索 / find（可跟空格 + 查询）。
fn file_alias_query(trimmed: &str) -> Option<&str> {
    let rest = if let Some(rest) = trimmed.strip_prefix("本地搜索") {
        Some(rest)
    } else if trimmed
        .get(..4)
        .is_some_and(|prefix| prefix.eq_ignore_ascii_case("find"))
    {
        trimmed.get(4..)
    } else {
        None
    }?;
    if rest.chars().next().is_some_and(char::is_whitespace) {
        Some(rest.trim_start())
    } else {
        None
    }
}

/// 折叠大小写与全角空格，搜索统一用小写。
pub fn normalize(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '\u{3000}' => ' ',
            '\u{FF01}'..='\u{FF5E}' => char::from_u32(c as u32 - 0xFEE0).unwrap_or(c),
            _ => c,
        })
        .collect::<String>()
        .to_lowercase()
}

/// 标题的拼音索引：全拼与首字母。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Pinyin {
    /// 全拼连写，例如「控制面板」→ `kongzhimianban`。
    pub full: String,
    /// 首字母连写，例如「控制面板」→ `kzmb`。
    pub initials: String,
}

/// 将标题的拼音索引写入复用缓冲区（零额外堆分配）；没有汉字或结果为空时返回 `false`。
pub fn write_pinyin_into(text: &str, full: &mut String, initials: &mut String) -> bool {
    full.clear();
    initials.clear();
    let mut has_han = false;
    for ch in text.chars() {
        if ch.is_ascii_alphanumeric() {
            let lower = ch.to_ascii_lowercase();
            full.push(lower);
            initials.push(lower);
            continue;
        }
        if let Some(py) = ch.to_pinyin() {
            let syllable = py.plain();
            full.push_str(syllable);
            if let Some(first) = syllable.chars().next() {
                initials.push(first);
            }
            has_han = true;
        } else if ch.is_whitespace() || matches!(ch, '-' | '_' | '.' | '/' | '·') {
            full.push(' ');
        }
    }
    has_han && !full.trim().is_empty()
}

/// 为标题生成拼音索引；没有汉字时返回 `None`。
pub fn pinyin_of(text: &str) -> Option<Pinyin> {
    let mut full = String::new();
    let mut initials = String::new();
    write_pinyin_into(text, &mut full, &mut initials).then_some(Pinyin { full, initials })
}

/// 在一组字段里取最高分（自动跳过纯 ASCII 小写字段的分配）。
pub fn best_score(query: &str, fields: &[(&str, Option<&Pinyin>, i32)]) -> Option<i32> {
    if query.is_empty() {
        return Some(0);
    }
    let mut best: Option<i32> = None;
    for (text, pin, weight) in fields {
        if text.is_empty() {
            continue;
        }
        let owned;
        let lower = if text.is_ascii() && !text.bytes().any(|b| b.is_ascii_uppercase()) {
            *text
        } else {
            owned = text.to_lowercase();
            owned.as_str()
        };
        if let Some(score) = score_field(query, lower, *pin) {
            let score = score * weight / 100;
            best = Some(best.map_or(score, |b: i32| b.max(score)));
        }
    }
    best
}

/// 在一组已转小写的字段里取最高分（零额外堆分配）。
pub fn best_score_lower(query: &str, fields: &[(&str, Option<&Pinyin>, i32)]) -> Option<i32> {
    if query.is_empty() {
        return Some(0);
    }
    let mut best: Option<i32> = None;
    for (text_lower, pin, weight) in fields {
        if text_lower.is_empty() {
            continue;
        }
        if let Some(score) = score_field(query, text_lower, *pin) {
            let score = score * weight / 100;
            best = Some(best.map_or(score, |b: i32| b.max(score)));
        }
    }
    best
}

/// 专供拼音切片匹配（`full` 与 `initials` 均为纯 ASCII 小写，零堆分配）。
pub fn score_pinyin_parts(query: &str, full: &str, initials: &str) -> Option<i32> {
    if query.is_empty() {
        return Some(0);
    }
    if full == query {
        Some(940)
    } else if full.starts_with(query) {
        Some(900 - (full.len() as i32 - query.len() as i32).max(0))
    } else if initials == query || initials.starts_with(query) {
        Some(870)
    } else {
        subsequence(query, full).map(|score| score - 40)
    }
}

/// 专供拼音索引匹配（`pin.full` 与 `pin.initials` 均为纯 ASCII 小写，零堆分配）。
pub fn score_pinyin(query: &str, pin: &Pinyin) -> Option<i32> {
    score_pinyin_parts(query, &pin.full, &pin.initials)
}

/// 单字段打分：精确 > 前缀 > 词首 > 子串 > 子序列，拼音按一档略低处理。
pub fn score_field(query: &str, text_lower: &str, pin: Option<&Pinyin>) -> Option<i32> {
    if query.is_empty() {
        return Some(0);
    }
    let mut best: Option<i32> = None;
    if let Some(pos) = text_lower.find(query) {
        let score = if pos == 0 && text_lower.len() == query.len() {
            1200
        } else if pos == 0 {
            1000 - (text_lower.chars().count() as i32 - query.chars().count() as i32).max(0)
        } else if is_boundary(text_lower, pos) {
            880 - (pos as i32 / 2).min(400)
        } else {
            700 - (pos as i32).min(500)
        };
        best = Some(score);
    }
    if best.is_none()
        && text_lower.len() <= 512
        && let Some(score) = subsequence(query, text_lower)
    {
        // 子序列只作为兜底：得分太低说明字符是散落在长句里的，会带来噪音（例如
        // github 匹配到 regedit registry zhucebiao）。
        if score >= 45 {
            best = Some(score);
        }
    }
    if let Some(pin) = pin
        && let Some(score) = score_pinyin(query, pin)
    {
        best = Some(best.map_or(score, |b: i32| b.max(score)));
    }
    best
}

/// 词边界：开头、空格/分隔符之后、或 camelCase 的大写前（已转小写，故按原始文本判断不了，这里只看分隔符）。
fn is_boundary(text: &str, byte_pos: usize) -> bool {
    if byte_pos == 0 {
        return true;
    }
    let prev = text[..byte_pos].chars().next_back().unwrap_or(' ');
    is_boundary_char(prev)
}

#[inline]
fn is_boundary_char(ch: char) -> bool {
    ch.is_whitespace() || matches!(ch, '-' | '_' | '.' | '/' | '\\' | '(' | '[' | '·')
}

#[inline]
fn is_boundary_byte(b: u8) -> bool {
    b.is_ascii_whitespace() || matches!(b, b'-' | b'_' | b'.' | b'/' | b'\\' | b'(' | b'[')
}

/// 子序列匹配（零堆分配，简化的 fzf 打分）：连续命中、词边界命中加分，跳字扣分。
fn subsequence(query: &str, text: &str) -> Option<i32> {
    if query.is_empty() || text.len() < query.len() {
        return None;
    }
    if query.is_ascii() && text.is_ascii() {
        return subsequence_ascii(query.as_bytes(), text.as_bytes());
    }
    let mut t_iter = text.chars();
    let mut idx = 0usize;
    let mut prev_char: Option<char> = None;
    let mut last: Option<usize> = None;
    let mut first_checked = false;
    let mut q_len = 0usize;
    let mut score = 0i32;

    for qc in query.chars() {
        q_len += 1;
        let mut found = None;
        for tc in t_iter.by_ref() {
            let cur_idx = idx;
            let cur_prev = prev_char;
            idx += 1;
            prev_char = Some(tc);
            if tc == qc {
                found = Some((cur_idx, cur_prev));
                break;
            }
        }
        let (hit_idx, hit_prev) = found?;
        let at_boundary = hit_idx == 0 || hit_prev.is_none_or(is_boundary_char);
        if !first_checked {
            // 首个命中必须落在词边界上，否则就是字符散落在单词内部的噪音。
            if !at_boundary {
                return None;
            }
            first_checked = true;
        }
        let mut add = 10;
        if at_boundary {
            add += 25;
        }
        if let Some(prev) = last {
            if hit_idx == prev + 1 {
                add += 20;
            } else {
                add -= ((hit_idx - prev - 1) as i32 * 2).min(20);
            }
        }
        score += add;
        last = Some(hit_idx);
    }
    let total_t_len = idx + t_iter.count();
    // 命中越早越短越好。
    score -= (total_t_len.saturating_sub(q_len)) as i32 / 2;
    Some(score.max(1))
}

#[inline]
fn subsequence_ascii(q: &[u8], t: &[u8]) -> Option<i32> {
    if q.is_empty() || t.len() < q.len() {
        return None;
    }
    let mut pos = 0usize;
    let mut score = 0i32;
    let mut last: Option<usize> = None;
    let mut first_checked = false;
    for &qb in q {
        let mut found = None;
        let mut idx = pos;
        while idx < t.len() {
            if t[idx] == qb {
                found = Some(idx);
                break;
            }
            idx += 1;
        }
        let idx = found?;
        let at_boundary = idx == 0 || is_boundary_byte(t[idx - 1]);
        if !first_checked {
            if !at_boundary {
                return None;
            }
            first_checked = true;
        }
        let mut add = 10;
        if at_boundary {
            add += 25;
        }
        if let Some(prev) = last {
            if idx == prev + 1 {
                add += 20;
            } else {
                add -= ((idx - prev - 1) as i32 * 2).min(20);
            }
        }
        score += add;
        pos = idx + 1;
        last = Some(idx);
    }
    score -= (t.len() - q.len()) as i32 / 2;
    Some(score.max(1))
}

/// frecency：使用次数取对数，再按 7 天半衰期做时间衰减。
pub fn frecency(count: u32, last_used: u64, now: u64) -> f32 {
    if count == 0 || last_used == 0 {
        return 0.0;
    }
    let days = now.saturating_sub(last_used) as f32 / 86_400.0;
    (1.0 + count as f32).ln() * (-days / 7.0).exp()
}

/// 把 frecency 折成打分加成（0–150）。
pub fn frecency_bonus(count: u32, last_used: u64, now: u64) -> i32 {
    (frecency(count, last_used, now) * 90.0).round().min(150.0) as i32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_prefixes() {
        assert_eq!(parse(">hosts").mode, Mode::Commands);
        assert_eq!(parse(">hosts").text, "hosts");
        assert_eq!(parse("@chrome").mode, Mode::Windows);
        assert_eq!(parse("#token").mode, Mode::Clipboard);
        assert_eq!(parse("~预算").mode, Mode::Files);
        assert_eq!(parse("?报告").mode, Mode::Content);
        assert_eq!(parse("=1+2").mode, Mode::Calc);
        assert_eq!(parse("  微信  ").text, "微信");
        // 单独的「本地搜索」/「find」走 command_hits 的命令结果，回车才进入文件模式。
        assert_eq!(parse("本地搜索").mode, Mode::All);
        assert_eq!(parse("find").mode, Mode::All);
        assert_eq!(parse("本地搜索 报告").text, "报告");
        assert_eq!(parse("find report").mode, Mode::Files);
        assert_eq!(parse("find report").text, "report");
        assert_eq!(parse("findme").mode, Mode::All);
    }

    #[test]
    fn pinyin_full_and_initials() {
        let pin = pinyin_of("控制面板").expect("有汉字");
        assert_eq!(pin.full, "kongzhimianban");
        assert_eq!(pin.initials, "kzmb");
        assert!(pinyin_of("Explorer").is_none());
    }

    #[test]
    fn exact_beats_prefix_beats_substring() {
        let exact = score_field("settings", "settings", None).unwrap();
        let prefix = score_field("set", "settings", None).unwrap();
        let inner = score_field("tings", "settings", None).unwrap();
        assert!(exact > prefix, "{exact} > {prefix}");
        assert!(prefix > inner, "{prefix} > {inner}");
    }

    #[test]
    fn pinyin_matches() {
        let pin = pinyin_of("控制面板").unwrap();
        assert!(score_field("kzmb", "控制面板", Some(&pin)).is_some());
        assert!(score_field("kongzhi", "控制面板", Some(&pin)).is_some());
        assert!(score_field("xyz", "控制面板", Some(&pin)).is_none());
    }

    #[test]
    fn github_does_not_match_regedit() {
        let score = best_score(
            "github",
            &[
                ("注册表编辑器", None, 100),
                ("打开注册表编辑器，Windows 可能请求提升权限", None, 70),
                ("regedit registry zhucebiao", None, 60),
                ("开发工具", None, 50),
            ],
        );
        assert!(score.is_none(), "score={score:?}");
    }

    #[test]
    fn fuzzy_subsequence() {
        assert!(score_field("cpl", "control panel", None).is_some());
        assert!(score_field("zzz", "control panel", None).is_none());
        // 非 ASCII UTF-8 子序列路径：首命中在词边界上应命中，不在边界上应返回 None。
        assert!(subsequence("报汇总", "报告-汇总").is_some());
        assert!(subsequence("告总", "报告-汇总").is_none());
        assert_eq!(subsequence("ab", "a·b"), Some(68));
    }

    #[test]
    fn score_pinyin_and_best_score_lower_match_expected() {
        let pin = pinyin_of("控制面板").unwrap();
        assert_eq!(score_pinyin("kongzhimianban", &pin), Some(940));
        assert_eq!(score_pinyin("kzmb", &pin), Some(870));
        assert_eq!(score_pinyin("kongzhi", &pin), Some(893));
        assert!(score_pinyin("kmb", &pin).is_some());
        assert!(score_pinyin("xyz", &pin).is_none());

        let fields = [("控制面板", Some(&pin), 100), ("control panel", None, 80)];
        assert_eq!(best_score_lower("kzmb", &fields), Some(870));
        assert_eq!(best_score_lower("control", &fields), Some(795));
    }

    #[test]
    fn long_text_score_field_is_clamped_positive() {
        let long = format!("{}needle", "a".repeat(2000));
        let score = score_field("needle", &long, None).unwrap();
        assert_eq!(score, 200);
        let boundary_long = format!("{} needle", "a".repeat(2000));
        let bscore = score_field("needle", &boundary_long, None).unwrap();
        assert_eq!(bscore, 480);
        // 超长文本未 find 命中时不跑子序列兜底。
        assert!(score_field("aneed", &boundary_long, None).is_none());
    }

    #[test]
    fn frecency_decays() {
        let now = 1_800_000_000u64;
        let fresh = frecency(10, now - 60, now);
        let stale = frecency(10, now - 86_400 * 30, now);
        assert!(fresh > stale);
        assert_eq!(frecency(0, 0, now), 0.0);
    }
}
