//! SQL 美化：自写分词器 + 排版器，关键字大写，子句换行，括号内缩进。

use cpui::Ui;

use crate::plugins::Page;
use crate::plugins::kit::{copy_button, error, note, stat};
use crate::theme::{Tokens, font_px};

/// 一个词法单元。字符串、注释、引用标识符原样保留，不做大小写改写。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Token {
    /// 关键字或裸标识符。
    Word(String),
    /// 字符串字面量，含两侧引号。
    Str(String),
    /// 引号包起来的标识符，含两侧引号。
    Quoted(String),
    /// 行注释或块注释，含前缀。
    Comment(String),
    /// 数字。
    Number(String),
    /// 单个符号，多字符运算符（<=、<>、||）会合并。
    Symbol(String),
}

const OPERATORS: [&str; 12] = [
    "<=", ">=", "<>", "!=", "||", "::", "->", ":=", "=>", "~~", "^=", "@@",
];

/// 把 SQL 切成词法单元；遇到未闭合的字符串或注释返回错误。
pub fn tokenize(input: &str) -> Result<Vec<Token>, String> {
    let chars: Vec<char> = input.chars().collect();
    let mut tokens = Vec::new();
    let mut i = 0usize;
    while i < chars.len() {
        let ch = chars[i];
        if ch.is_whitespace() {
            i += 1;
            continue;
        }
        // 行注释：-- 到行尾，或 # 到行尾。
        if (ch == '-' && chars.get(i + 1) == Some(&'-')) || ch == '#' {
            let start = i;
            while i < chars.len() && chars[i] != '\n' {
                i += 1;
            }
            tokens.push(Token::Comment(chars[start..i].iter().collect()));
            continue;
        }
        // 块注释：允许嵌套一层，避免 /* a /* b */ 提前截断。
        if ch == '/' && chars.get(i + 1) == Some(&'*') {
            let start = i;
            let mut depth = 0usize;
            while i < chars.len() {
                if chars[i] == '/' && chars.get(i + 1) == Some(&'*') {
                    depth += 1;
                    i += 2;
                    continue;
                }
                if chars[i] == '*' && chars.get(i + 1) == Some(&'/') {
                    depth -= 1;
                    i += 2;
                    if depth == 0 {
                        break;
                    }
                    continue;
                }
                i += 1;
            }
            if depth != 0 {
                return Err("块注释 /* 没有闭合的 */".to_string());
            }
            tokens.push(Token::Comment(chars[start..i].iter().collect()));
            continue;
        }
        // 字符串：单引号，内部 '' 表示一个单引号。
        if ch == '\'' {
            let start = i;
            i += 1;
            let mut closed = false;
            while i < chars.len() {
                if chars[i] == '\'' {
                    if chars.get(i + 1) == Some(&'\'') {
                        i += 2;
                        continue;
                    }
                    i += 1;
                    closed = true;
                    break;
                }
                i += 1;
            }
            if !closed {
                return Err("字符串缺少收尾的单引号".to_string());
            }
            tokens.push(Token::Str(chars[start..i].iter().collect()));
            continue;
        }
        // 引用标识符："name" 或 `name` 或 [name]。
        if ch == '"' || ch == '`' || ch == '[' {
            let close = if ch == '[' { ']' } else { ch };
            let start = i;
            i += 1;
            let mut closed = false;
            while i < chars.len() {
                if chars[i] == close {
                    i += 1;
                    closed = true;
                    break;
                }
                i += 1;
            }
            if !closed {
                return Err(format!("引用标识符 {ch} 没有闭合的 {close}"));
            }
            tokens.push(Token::Quoted(chars[start..i].iter().collect()));
            continue;
        }
        // 数字：整数、小数、科学计数。
        if ch.is_ascii_digit() {
            let start = i;
            while i < chars.len()
                && (chars[i].is_ascii_digit()
                    || chars[i] == '.'
                    || chars[i] == 'e'
                    || chars[i] == 'E'
                    || ((chars[i] == '+' || chars[i] == '-')
                        && matches!(chars.get(i.wrapping_sub(1)), Some('e') | Some('E'))))
            {
                i += 1;
            }
            tokens.push(Token::Number(chars[start..i].iter().collect()));
            continue;
        }
        // 标识符/关键字。
        if ch.is_alphanumeric() || ch == '_' || ch == '@' {
            let start = i;
            while i < chars.len()
                && (chars[i].is_alphanumeric() || chars[i] == '_' || chars[i] == '$')
            {
                i += 1;
            }
            tokens.push(Token::Word(chars[start..i].iter().collect()));
            continue;
        }
        // 多字符运算符优先。
        let two: String = chars[i..(i + 2).min(chars.len())].iter().collect();
        if OPERATORS.contains(&two.as_str()) {
            tokens.push(Token::Symbol(two));
            i += 2;
            continue;
        }
        tokens.push(Token::Symbol(ch.to_string()));
        i += 1;
    }
    Ok(tokens)
}

/// 需要单独起一行的子句开头（含多词子句）。
const CLAUSES: [&str; 16] = [
    "SELECT",
    "FROM",
    "WHERE",
    "GROUP BY",
    "ORDER BY",
    "HAVING",
    "LIMIT",
    "OFFSET",
    "UNION",
    "UNION ALL",
    "INSERT INTO",
    "VALUES",
    "UPDATE",
    "DELETE FROM",
    "WITH",
    "RETURNING",
];

/// 连接关键字：同样换行，但缩进一级。
const JOINS: [&str; 8] = [
    "JOIN",
    "LEFT JOIN",
    "RIGHT JOIN",
    "INNER JOIN",
    "OUTER JOIN",
    "CROSS JOIN",
    "FULL JOIN",
    "LEFT OUTER JOIN",
];

/// 这些词后面跟括号时不加空格，例如 COUNT(*) 而不是 COUNT (*)。
const NO_SPACE_BEFORE_PAREN: [&str; 10] = [
    "COUNT", "SUM", "AVG", "MIN", "MAX", "COALESCE", "CAST", "ROUND", "LOWER", "UPPER",
];

/// 判断一个词是否属于给定的多词短语集合；返回短语长度。
fn match_phrase<'a>(words: &[&'a str], set: &'a [&'a str]) -> Option<&'a str> {
    for phrase in set {
        let parts: Vec<&str> = phrase.split_whitespace().collect();
        if parts.len() <= words.len()
            && parts
                .iter()
                .zip(words.iter())
                .all(|(a, b)| a.eq_ignore_ascii_case(b))
        {
            return Some(phrase);
        }
    }
    None
}

/// 格式化 SQL：关键字大写、子句换行、括号内缩进。
pub fn format_sql(input: &str) -> Result<String, String> {
    let tokens = tokenize(input)?;
    if tokens.is_empty() {
        return Ok(String::new());
    }
    let mut out = String::new();
    let mut indent = 0usize;
    // 上一行是否为空，避免连续空行。
    let mut line_started = false;
    // 上一个单词，用来判断括号前要不要空格（count(*) 与 IN (…) 不同）。
    let mut prev_word: Option<String> = None;
    // 当前子句是否适合按逗号换行（SELECT 列表、GROUP BY、ORDER BY）。
    let mut break_commas = false;
    let mut index = 0usize;
    while index < tokens.len() {
        let token = &tokens[index];
        // 尝试把连续单词拼成多词子句/连接短语。
        if let Token::Word(word) = token {
            let mut words: Vec<&str> = vec![word.as_str()];
            let mut probe = index + 1;
            while probe < tokens.len() && words.len() < 3 {
                match &tokens[probe] {
                    Token::Word(next) => words.push(next.as_str()),
                    _ => break,
                }
                probe += 1;
            }
            if let Some(phrase) = match_phrase(&words, &CLAUSES) {
                newline(&mut out, &mut line_started);
                out.push_str(&"    ".repeat(indent));
                out.push_str(phrase);
                line_started = true;
                prev_word = Some(phrase.to_string());
                break_commas = matches!(phrase, "SELECT" | "GROUP BY" | "ORDER BY") && indent == 0;
                index += phrase.split_whitespace().count();
                continue;
            }
            if let Some(phrase) = match_phrase(&words, &JOINS) {
                newline(&mut out, &mut line_started);
                out.push_str(&"    ".repeat(indent + 1));
                out.push_str(phrase);
                line_started = true;
                prev_word = Some(phrase.to_string());
                break_commas = false;
                index += phrase.split_whitespace().count();
                continue;
            }
        }
        match token {
            Token::Symbol(symbol) if symbol == "(" => {
                // 函数名（COUNT、CAST 等）与标识符后紧跟括号；关键字 IN、VALUES 后要空格。
                let tight = prev_word.as_ref().is_some_and(|word| {
                    !is_keyword(word) || NO_SPACE_BEFORE_PAREN.contains(&word.as_str())
                });
                push_space(&mut out, &mut line_started, tight);
                out.push('(');
                line_started = true;
                indent += 1;
                prev_word = None;
            }
            Token::Symbol(symbol) if symbol == ")" => {
                indent = indent.saturating_sub(1);
                // 括号里最后一个记号是换行时，右括号自己起一行。
                if out.ends_with('\n') {
                    out.push_str(&"    ".repeat(indent));
                }
                out.push(')');
                line_started = true;
            }
            Token::Symbol(symbol) if symbol == "," => {
                out.push(',');
                if break_commas && indent == 0 {
                    newline(&mut out, &mut line_started);
                    // 续行缩进一级，与 SELECT / GROUP BY 的列表对齐。
                    out.push_str(&"    ".repeat(indent + 1));
                    line_started = true;
                } else {
                    out.push(' ');
                }
                prev_word = None;
            }
            Token::Symbol(symbol) if symbol == ";" => {
                out.push(';');
                newline(&mut out, &mut line_started);
                indent = 0;
            }
            Token::Word(word) => {
                let upper = word.to_ascii_uppercase();
                let is_keyword = is_keyword(&upper);
                push_space(&mut out, &mut line_started, false);
                if is_keyword {
                    out.push_str(&upper);
                } else {
                    out.push_str(word);
                }
                line_started = true;
                prev_word = Some(upper);
            }
            Token::Comment(text) => {
                newline(&mut out, &mut line_started);
                out.push_str(&"    ".repeat(indent));
                out.push_str(text);
                newline(&mut out, &mut line_started);
            }
            Token::Str(text) | Token::Quoted(text) | Token::Number(text) => {
                push_space(&mut out, &mut line_started, false);
                out.push_str(text);
                prev_word = None;
                line_started = true;
            }
            Token::Symbol(symbol) => {
                let tight = matches!(symbol.as_str(), "." | "::");
                if tight {
                    out.push_str(symbol);
                } else {
                    push_space(&mut out, &mut line_started, false);
                    out.push_str(symbol);
                }
                line_started = true;
            }
        }
        index += 1;
    }
    Ok(out.trim_end().to_string())
}

/// 结束当前行。
fn newline(out: &mut String, line_started: &mut bool) {
    let trimmed = out.trim_end();
    if !trimmed.is_empty() {
        let len = trimmed.len();
        out.truncate(len);
        out.push('\n');
    }
    *line_started = false;
}

/// 在需要的地方补一个空格；`tight` 为真时不补（左括号紧跟函数名）。
fn push_space(out: &mut String, line_started: &mut bool, tight: bool) {
    if *line_started
        && !tight
        && !out.ends_with(' ')
        && !out.ends_with('\n')
        && !out.ends_with('(')
        // `a. b` 里的点号是限定符，两侧都不留空格。
        && !out.ends_with('.')
    {
        out.push(' ');
    }
}

/// SQL 关键字表：命中就统一大写。
pub fn is_keyword(upper: &str) -> bool {
    const KEYWORDS: [&str; 58] = [
        "SELECT",
        "FROM",
        "WHERE",
        "AND",
        "OR",
        "NOT",
        "NULL",
        "IS",
        "IN",
        "LIKE",
        "BETWEEN",
        "EXISTS",
        "CASE",
        "WHEN",
        "THEN",
        "ELSE",
        "END",
        "AS",
        "ON",
        "USING",
        "JOIN",
        "LEFT",
        "RIGHT",
        "INNER",
        "OUTER",
        "FULL",
        "CROSS",
        "GROUP",
        "ORDER",
        "BY",
        "HAVING",
        "LIMIT",
        "OFFSET",
        "UNION",
        "ALL",
        "DISTINCT",
        "INSERT",
        "INTO",
        "VALUES",
        "UPDATE",
        "SET",
        "DELETE",
        "CREATE",
        "TABLE",
        "VIEW",
        "INDEX",
        "DROP",
        "ALTER",
        "ADD",
        "PRIMARY",
        "KEY",
        "FOREIGN",
        "REFERENCES",
        "DEFAULT",
        "WITH",
        "RETURNING",
        "ASC",
        "DESC",
    ];
    KEYWORDS.contains(&upper)
}

/// 页面状态。
pub struct SqlPage {
    input: String,
    output: String,
    error: String,
    copied: bool,
}

impl SqlPage {
    pub fn new() -> Self {
        Self {
            input: String::new(),
            output: String::new(),
            error: String::new(),
            copied: false,
        }
    }

    /// 重新排版。
    pub fn run(&mut self) {
        self.copied = false;
        if self.input.trim().is_empty() {
            self.output.clear();
            self.error.clear();
            return;
        }
        match format_sql(&self.input) {
            Ok(text) => {
                self.output = text;
                self.error.clear();
            }
            Err(message) => {
                self.output.clear();
                self.error = message;
            }
        }
    }

    fn ui_impl(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        ui.column().w_fill().h_fill().gap(8).children(|ui| {
            ui.row().w_fill().items_center().gap(6).children(|ui| {
                if ui.button("示例").ghost().small().clicked() {
                    self.input = SAMPLE.to_string();
                    self.run();
                    ui.request_repaint();
                }
                if ui.button("清空").ghost().small().clicked() {
                    self.input.clear();
                    self.output.clear();
                    self.error.clear();
                    ui.request_repaint();
                }
                ui.spacer();
                stat(ui, t, "字符串与注释原样保留，不做大小写改写");
            });

            ui.row().w_fill().h_fill().gap(12).children(|ui| {
                ui.column().w_fill().h_fill().gap(4).children(|ui| {
                    ui.text("原始 SQL")
                        .text_size(font_px(10.0))
                        .text_color(t.muted);
                    if ui
                        .text_input(&mut self.input)
                        .multiline(16)
                        .mono()
                        .w_fill()
                        .h_fill()
                        .placeholder("粘贴一行或一段 SQL")
                        .response()
                        .changed()
                    {
                        self.run();
                    }
                });

                ui.column().w_fill().h_fill().gap(4).children(|ui| {
                    ui.text("格式化结果")
                        .text_size(font_px(10.0))
                        .text_color(t.muted);
                    ui.text_input(&mut self.output)
                        .multiline(16)
                        .mono()
                        .read_only()
                        .w_fill()
                        .h_fill()
                        .placeholder("结果会显示在这里");
                });
            });

            ui.row().w_fill().items_center().gap(10).children(|ui| {
                copy_button(ui, t, &self.output, &mut self.copied);
                ui.spacer();
                stat(
                    ui,
                    t,
                    &format!(
                        "输入 {} 字符 · 输出 {} 行",
                        self.input.chars().count(),
                        self.output.lines().count()
                    ),
                );
            });
            error(ui, t, &self.error);
            note(
                ui,
                t,
                "只做排版，不改写语义；方言专有语法（如 PostgreSQL 的 ::）按符号原样保留。",
            );
        });
    }
}

const SAMPLE: &str = "select u.id, u.name, count(o.id) as orders from users u left join orders o on o.user_id = u.id where u.active = true and u.name like 'A%' group by u.id, u.name order by orders desc limit 10;";

impl Default for SqlPage {
    fn default() -> Self {
        Self::new()
    }
}

impl Page for SqlPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        self.ui_impl(ui, t);
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(SqlPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tokenizer_keeps_strings_and_comments_verbatim() {
        let tokens =
            tokenize("select 'It''s ok', \"Mixed Case\" -- 行注释\nfrom t /* 块 */").unwrap();
        assert!(tokens.contains(&Token::Str("'It''s ok'".to_string())));
        assert!(tokens.contains(&Token::Quoted("\"Mixed Case\"".to_string())));
        assert!(
            tokens
                .iter()
                .any(|t| matches!(t, Token::Comment(c) if c.starts_with("--")))
        );
        assert!(
            tokens
                .iter()
                .any(|t| matches!(t, Token::Comment(c) if c.starts_with("/*")))
        );
    }

    #[test]
    fn tokenizer_merges_operators_and_numbers() {
        let tokens = tokenize("a<=3.5 or b<>'x'").unwrap();
        assert!(tokens.contains(&Token::Symbol("<=".to_string())));
        assert!(tokens.contains(&Token::Number("3.5".to_string())));
        assert!(tokens.contains(&Token::Symbol("<>".to_string())));
    }

    #[test]
    fn tokenizer_reports_unclosed_literals() {
        assert!(tokenize("select 'abc").unwrap_err().contains("单引号"));
        assert!(tokenize("/* 没关").unwrap_err().contains("块注释"));
        assert!(tokenize("select \"abc").unwrap_err().contains("引用标识符"));
    }

    #[test]
    fn formats_clauses_on_their_own_lines() {
        let sql = format_sql("select a,b from t where a=1 order by b desc").unwrap();
        let lines: Vec<&str> = sql.lines().collect();
        assert_eq!(lines[0], "SELECT a,");
        assert!(lines.iter().any(|l| l.starts_with("FROM t")));
        assert!(lines.iter().any(|l| l.starts_with("WHERE a = 1")));
        assert!(lines.iter().any(|l| l.starts_with("ORDER BY b DESC")));
    }

    #[test]
    fn join_is_indented_and_parentheses_nest() {
        let sql = format_sql("select * from a join b on a.id=b.id where a.x in (1,2)").unwrap();
        assert!(sql.lines().any(|l| l.trim_start().starts_with("JOIN b")));
        assert!(sql.contains("IN ("));
        let nested = format_sql("select * from (select 1) t").unwrap();
        assert!(nested.contains('('));
        assert!(nested.contains(')'));
    }

    #[test]
    fn strings_are_not_uppercased() {
        let sql = format_sql("select 'select from' as x").unwrap();
        assert!(sql.contains("'select from'"), "实际：{sql}");
    }

    #[test]
    fn page_surfaces_errors() {
        let mut page = SqlPage::new();
        page.input = "select 'x".to_string();
        page.run();
        assert!(page.output.is_empty());
        assert!(!page.error.is_empty());
        page.input = SAMPLE.to_string();
        page.run();
        assert!(page.error.is_empty());
        assert!(page.output.starts_with("SELECT"));
    }
}
