//! ASCII 大字：内置 5×7 点阵字体，把输入渲染成 ■ / 空格组成的方块字。
//!
//! 字体是随程序内置的一张小点阵：A–Z、0–9 与常用标点；
//! 上游 figlet 那样的多字体浏览器库不在这里，原生只内置这一套。

use cpui::Ui;

use crate::plugins::Page;
use crate::plugins::kit::{copy_button, error, note, stat};
use crate::theme::{Tokens, font_px};

/// 字形的列数。
pub const GLYPH_WIDTH: usize = 5;
/// 字形的行数。
pub const GLYPH_HEIGHT: usize = 7;
/// 每行最多多少个字符（再多字会太宽）。
pub const MAX_PER_LINE: usize = 40;

/// 5×7 点阵字体：7 行，每行 5 个字符，`#` 为实心、`.` 为空白。
static GLYPHS: &[(char, [&str; 7])] = &[
    (
        '0',
        [
            ".###.", "#...#", "#..##", "#.#.#", "##..#", "#...#", ".###.",
        ],
    ),
    (
        '1',
        [
            "..#..", ".##..", "..#..", "..#..", "..#..", "..#..", ".###.",
        ],
    ),
    (
        '2',
        [
            ".###.", "#...#", "....#", "...#.", "..#..", ".#...", "#####",
        ],
    ),
    (
        '3',
        [
            "#####", "...#.", "..#..", "...#.", "....#", "#...#", ".###.",
        ],
    ),
    (
        '4',
        [
            "...#.", "..##.", ".#.#.", "#..#.", "#####", "...#.", "...#.",
        ],
    ),
    (
        '5',
        [
            "#####", "#....", "####.", "....#", "....#", "#...#", ".###.",
        ],
    ),
    (
        '6',
        [
            "..##.", ".#...", "#....", "####.", "#...#", "#...#", ".###.",
        ],
    ),
    (
        '7',
        [
            "#####", "....#", "...#.", "..#..", ".#...", ".#...", ".#...",
        ],
    ),
    (
        '8',
        [
            ".###.", "#...#", "#...#", ".###.", "#...#", "#...#", ".###.",
        ],
    ),
    (
        '9',
        [
            ".###.", "#...#", "#...#", ".####", "....#", "...#.", ".##..",
        ],
    ),
    (
        'A',
        [
            ".###.", "#...#", "#...#", "#####", "#...#", "#...#", "#...#",
        ],
    ),
    (
        'B',
        [
            "####.", "#...#", "#...#", "####.", "#...#", "#...#", "####.",
        ],
    ),
    (
        'C',
        [
            ".###.", "#...#", "#....", "#....", "#....", "#...#", ".###.",
        ],
    ),
    (
        'D',
        [
            "####.", "#...#", "#...#", "#...#", "#...#", "#...#", "####.",
        ],
    ),
    (
        'E',
        [
            "#####", "#....", "#....", "####.", "#....", "#....", "#####",
        ],
    ),
    (
        'F',
        [
            "#####", "#....", "#....", "####.", "#....", "#....", "#....",
        ],
    ),
    (
        'G',
        [
            ".###.", "#...#", "#....", "#.###", "#...#", "#...#", ".###.",
        ],
    ),
    (
        'H',
        [
            "#...#", "#...#", "#...#", "#####", "#...#", "#...#", "#...#",
        ],
    ),
    (
        'I',
        [
            "#####", "..#..", "..#..", "..#..", "..#..", "..#..", "#####",
        ],
    ),
    (
        'J',
        [
            "..###", "...#.", "...#.", "...#.", "...#.", "#..#.", ".##..",
        ],
    ),
    (
        'K',
        [
            "#...#", "#..#.", "#.#..", "##...", "#.#..", "#..#.", "#...#",
        ],
    ),
    (
        'L',
        [
            "#....", "#....", "#....", "#....", "#....", "#....", "#####",
        ],
    ),
    (
        'M',
        [
            "#...#", "##.##", "#.#.#", "#...#", "#...#", "#...#", "#...#",
        ],
    ),
    (
        'N',
        [
            "#...#", "##..#", "#.#.#", "#..##", "#...#", "#...#", "#...#",
        ],
    ),
    (
        'O',
        [
            ".###.", "#...#", "#...#", "#...#", "#...#", "#...#", ".###.",
        ],
    ),
    (
        'P',
        [
            "####.", "#...#", "#...#", "####.", "#....", "#....", "#....",
        ],
    ),
    (
        'Q',
        [
            ".###.", "#...#", "#...#", "#...#", "#.#.#", "#..#.", ".##.#",
        ],
    ),
    (
        'R',
        [
            "####.", "#...#", "#...#", "####.", "#.#..", "#..#.", "#...#",
        ],
    ),
    (
        'S',
        [
            ".####", "#....", "#....", ".###.", "....#", "....#", "####.",
        ],
    ),
    (
        'T',
        [
            "#####", "..#..", "..#..", "..#..", "..#..", "..#..", "..#..",
        ],
    ),
    (
        'U',
        [
            "#...#", "#...#", "#...#", "#...#", "#...#", "#...#", ".###.",
        ],
    ),
    (
        'V',
        [
            "#...#", "#...#", "#...#", "#...#", "#...#", ".#.#.", "..#..",
        ],
    ),
    (
        'W',
        [
            "#...#", "#...#", "#...#", "#.#.#", "#.#.#", "##.##", "#...#",
        ],
    ),
    (
        'X',
        [
            "#...#", "#...#", ".#.#.", "..#..", ".#.#.", "#...#", "#...#",
        ],
    ),
    (
        'Y',
        [
            "#...#", "#...#", ".#.#.", "..#..", "..#..", "..#..", "..#..",
        ],
    ),
    (
        'Z',
        [
            "#####", "....#", "...#.", "..#..", ".#...", "#....", "#####",
        ],
    ),
    (
        '.',
        [
            ".....", ".....", ".....", ".....", ".....", "..##.", "..##.",
        ],
    ),
    (
        ',',
        [
            ".....", ".....", ".....", ".....", "..##.", "..##.", ".#...",
        ],
    ),
    (
        '!',
        [
            "..#..", "..#..", "..#..", "..#..", "..#..", ".....", "..#..",
        ],
    ),
    (
        '?',
        [
            ".###.", "#...#", "....#", "...#.", "..#..", ".....", "..#..",
        ],
    ),
    (
        '-',
        [
            ".....", ".....", ".....", "#####", ".....", ".....", ".....",
        ],
    ),
    (
        '_',
        [
            ".....", ".....", ".....", ".....", ".....", ".....", "#####",
        ],
    ),
    (
        '+',
        [
            ".....", "..#..", "..#..", "#####", "..#..", "..#..", ".....",
        ],
    ),
    (
        '=',
        [
            ".....", ".....", "#####", ".....", "#####", ".....", ".....",
        ],
    ),
    (
        '/',
        [
            "....#", "...#.", "...#.", "..#..", ".#...", ".#...", "#....",
        ],
    ),
    (
        '*',
        [
            ".....", "#.#.#", ".###.", "#####", ".###.", "#.#.#", ".....",
        ],
    ),
    (
        '#',
        [
            ".#.#.", ".#.#.", "#####", ".#.#.", "#####", ".#.#.", ".#.#.",
        ],
    ),
    (
        ':',
        [
            ".....", "..##.", "..##.", ".....", "..##.", "..##.", ".....",
        ],
    ),
    (
        ';',
        [
            ".....", "..##.", "..##.", ".....", "..##.", "..##.", ".#...",
        ],
    ),
    (
        '(',
        [
            "...#.", "..#..", ".#...", ".#...", ".#...", "..#..", "...#.",
        ],
    ),
    (
        ')',
        [
            ".#...", "..#..", "...#.", "...#.", "...#.", "..#..", ".#...",
        ],
    ),
    (
        '"',
        [
            "#.#.#", "#.#.#", ".....", ".....", ".....", ".....", ".....",
        ],
    ),
    (
        '\'',
        [
            "..#..", "..#..", ".....", ".....", ".....", ".....", ".....",
        ],
    ),
    (
        '%',
        [
            "##..#", "##.#.", "...#.", "..#..", ".#...", ".#.##", "#..##",
        ],
    ),
    (
        '&',
        [
            ".##..", "#..#.", "#.#..", ".#...", "#.#.#", "#..#.", ".##.#",
        ],
    ),
    (
        '@',
        [
            ".###.", "#...#", "#.###", "#.#.#", "#.###", "#....", ".###.",
        ],
    ),
    (
        '$',
        [
            "..#..", ".####", "#.#..", ".###.", "..#.#", "####.", "..#..",
        ],
    ),
    (
        '<',
        [
            "...#.", "..#..", ".#...", "#....", ".#...", "..#..", "...#.",
        ],
    ),
    (
        '>',
        [
            ".#...", "..#..", "...#.", "....#", "...#.", "..#..", ".#...",
        ],
    ),
    (
        '|',
        [
            "..#..", "..#..", "..#..", "..#..", "..#..", "..#..", "..#..",
        ],
    ),
    (
        '^',
        [
            "..#..", ".#.#.", "#...#", ".....", ".....", ".....", ".....",
        ],
    ),
    (
        '~',
        [
            ".....", ".....", ".#...", "#.#.#", "...#.", ".....", ".....",
        ],
    ),
    (
        '[',
        [
            "..###", "..#..", "..#..", "..#..", "..#..", "..#..", "..###",
        ],
    ),
    (
        ']',
        [
            "###..", "..#..", "..#..", "..#..", "..#..", "..#..", "###..",
        ],
    ),
    (
        '{',
        [
            "...##", "..#..", "..#..", ".#...", "..#..", "..#..", "...##",
        ],
    ),
    (
        '}',
        [
            "##...", "..#..", "..#..", "...#.", "..#..", "..#..", "##...",
        ],
    ),
    (
        ' ',
        [
            ".....", ".....", ".....", ".....", ".....", ".....", ".....",
        ],
    ),
];

/// 查字形；小写字母按大写处理。
pub fn glyph(ch: char) -> Option<[&'static str; 7]> {
    let target = ch.to_ascii_uppercase();
    GLYPHS
        .iter()
        .find(|(candidate, _)| *candidate == target)
        .map(|(_, rows)| *rows)
}

/// 列出不在内置点阵里的字符（换行与空白除外），去重并保持出现顺序。
pub fn missing_chars(text: &str) -> Vec<char> {
    let mut out = Vec::new();
    for ch in text.chars() {
        if ch == '\n' || ch == '\r' {
            continue;
        }
        if glyph(ch).is_none() && !out.contains(&ch) {
            out.push(ch);
        }
    }
    out
}

/// 把一段文字渲染成方块大字。
///
/// `per_line` 是每行最多容纳多少个输入字符，超出就换到下一块。
/// 未知字符按 `?` 字形画，调用方可以用 [`missing_chars`] 提示用户。
pub fn render(text: &str, per_line: usize) -> Result<String, String> {
    if per_line == 0 {
        return Err("每行字符数至少为 1".to_string());
    }
    if per_line > MAX_PER_LINE {
        return Err(format!("每行字符数不能超过 {MAX_PER_LINE}，否则一行排不下"));
    }
    if text.trim().is_empty() {
        return Ok(String::new());
    }
    let fallback = glyph('?').unwrap_or(["....."; 7]);
    let mut blocks: Vec<String> = Vec::new();
    for line in text.lines() {
        if line.trim().is_empty() {
            continue;
        }
        let chars: Vec<char> = line.chars().collect();
        for chunk in chars.chunks(per_line) {
            let mut rows: Vec<String> = vec![String::new(); GLYPH_HEIGHT];
            for (index, ch) in chunk.iter().enumerate() {
                let shape = glyph(*ch).unwrap_or(fallback);
                debug_assert_eq!(shape[0].chars().count(), GLYPH_WIDTH);
                for (row, text_row) in rows.iter_mut().enumerate() {
                    if index > 0 {
                        text_row.push(' ');
                    }
                    for cell in shape[row].chars() {
                        text_row.push(if cell == '#' { '■' } else { ' ' });
                    }
                }
            }
            blocks.push(rows.join("\n"));
        }
    }
    Ok(blocks.join("\n\n"))
}

/// 页面状态。
pub struct AsciiPage {
    input: String,
    per_line: u32,
    output: String,
    error_text: String,
    missing: Vec<char>,
    copied: bool,
}

impl AsciiPage {
    /// 新建空页面。
    pub fn new() -> Self {
        Self {
            input: String::new(),
            per_line: 12,
            output: String::new(),
            error_text: String::new(),
            missing: Vec::new(),
            copied: false,
        }
    }

    fn refresh(&mut self) {
        self.copied = false;
        self.missing = missing_chars(&self.input);
        match render(&self.input, self.per_line as usize) {
            Ok(text) => {
                self.output = text;
                self.error_text.clear();
            }
            Err(message) => {
                self.output.clear();
                self.error_text = message;
            }
        }
    }

    fn ui_impl(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        let mut changed = false;
        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            ui.row().w_fill().items_center().gap(10).children(|ui| {
                ui.text("文字").text_size(font_px(10.0)).text_color(t.muted);
                if ui
                    .text_input(&mut self.input)
                    .w_fill()
                    .placeholder("输入 A–Z、0–9 与常用标点，例如 RUTOOLS")
                    .response()
                    .changed()
                {
                    changed = true;
                }
                ui.text("每行字符数")
                    .text_size(font_px(10.0))
                    .text_color(t.muted);
                if ui
                    .number_input(&mut self.per_line, 1..=24)
                    .w(72.0)
                    .changed()
                {
                    changed = true;
                }
                if ui.button("示例").ghost().small().clicked() {
                    self.input = "RUTOOLS".to_string();
                    changed = true;
                }
                if ui.button("清空").ghost().small().clicked() {
                    self.input.clear();
                    changed = true;
                }
            });

            ui.row().w_fill().items_center().gap(10).children(|ui| {
                copy_button(ui, t, &self.output, &mut self.copied);
                ui.spacer();
                stat(
                    ui,
                    t,
                    &format!(
                        "{} 个字符 · 每行 {} 个",
                        self.input.chars().count(),
                        self.per_line
                    ),
                );
            });

            if !self.missing.is_empty() {
                let list: Vec<String> = self.missing.iter().map(|c| format!("「{c}」")).collect();
                error(
                    ui,
                    t,
                    &format!(
                        "这些字符不在内置 5×7 点阵里，已用 ? 代替：{}",
                        list.join(" ")
                    ),
                );
            }
            error(ui, t, &self.error_text);

            ui.scroll().w_fill().h_fill().children(|ui| {
                ui.text(&self.output)
                    .text_size(font_px(9.0))
                    .text_color(t.text)
                    .mono()
                    .line_height(font_px(9.5));
            });

            note(
                ui,
                t,
                "只支持内置 5×7 点阵：A–Z（小写自动转大写）、0–9 与常用标点；其他字符用 ? 占位。",
            );
        });

        if changed {
            self.refresh();
            ui.request_repaint();
        }
    }
}

impl Page for AsciiPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        self.ui_impl(ui, t);
    }
}

/// 页面工厂。
pub fn page() -> Box<dyn Page> {
    Box::new(AsciiPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn glyph_table_is_well_formed() {
        for (ch, rows) in GLYPHS {
            assert_eq!(rows.len(), GLYPH_HEIGHT, "{ch} 的行数不对");
            for row in rows {
                assert_eq!(row.chars().count(), GLYPH_WIDTH, "{ch} 的列数不对");
                assert!(row.chars().all(|c| c == '#' || c == '.'));
            }
        }
        assert!(glyph('a').is_some());
        assert_eq!(glyph('a'), glyph('A'));
        assert!(glyph('1').is_some());
        assert!(glyph('中').is_none());
    }

    #[test]
    fn renders_one_letter_as_seven_rows() {
        let art = render("A", 10).unwrap();
        let rows: Vec<&str> = art.lines().collect();
        assert_eq!(rows.len(), 7);
        assert!(rows.iter().all(|row| row.chars().count() == 5));
        assert_eq!(rows[0], " ■■■ ");
    }

    #[test]
    fn wraps_when_longer_than_per_line() {
        let art = render("ABC", 2).unwrap();
        assert_eq!(art.lines().count(), 15);
        let one = render("AB", 10).unwrap();
        assert_eq!(one.lines().count(), 7);
        assert_eq!(one.lines().next().unwrap().chars().count(), 11);
    }

    #[test]
    fn invalid_width_and_empty_input() {
        assert!(render("A", 0).is_err());
        assert!(render("A", MAX_PER_LINE + 1).is_err());
        assert_eq!(render("   ", 10).unwrap(), "");
    }

    #[test]
    fn missing_chars_are_reported_and_drawn_as_question_mark() {
        assert_eq!(missing_chars("A中B"), vec!['中']);
        let art = render("中", 10).unwrap();
        assert_eq!(art.lines().count(), 7);
        assert!(art.contains('■'));
        assert_eq!(render("\n", 10).unwrap(), "");
    }
}
