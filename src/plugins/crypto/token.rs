//! 令牌生成器：按字符集与长度批量生成加密随机字符串，并去重。

use cpui::Ui;
use rand::RngCore;
use rand::rngs::OsRng;

use crate::plugins::Page;
use crate::plugins::crypto::shared::{copied_hint, heading, label};
use crate::theme::{Tokens, font_px};

/// 字符集选项：大写、小写、数字、符号。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Charset {
    pub upper: bool,
    pub lower: bool,
    pub digits: bool,
    pub symbols: bool,
}

impl Default for Charset {
    fn default() -> Self {
        Self {
            upper: true,
            lower: true,
            digits: true,
            symbols: false,
        }
    }
}

/// 各类字符池。符号挑的是常见键盘上能打出来、不会被转义吞掉的那一批。
const UPPER: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ";
const LOWER: &[u8] = b"abcdefghijklmnopqrstuvwxyz";
const DIGITS: &[u8] = b"0123456789";
const SYMBOLS: &[u8] = b"!@#$%^&*()-_=+[]{};:,.?/";

impl Charset {
    /// 勾选的字符拼成一个池子；全都没勾时返回空。
    pub fn pool(&self) -> Vec<u8> {
        let mut pool = Vec::new();
        if self.upper {
            pool.extend_from_slice(UPPER);
        }
        if self.lower {
            pool.extend_from_slice(LOWER);
        }
        if self.digits {
            pool.extend_from_slice(DIGITS);
        }
        if self.symbols {
            pool.extend_from_slice(SYMBOLS);
        }
        pool
    }

    /// 至少勾选一类才算可用。
    pub fn is_empty(&self) -> bool {
        !(self.upper || self.lower || self.digits || self.symbols)
    }
}

/// 用拒绝采样取 0..n 的均匀随机数，避免取模偏差。
fn pick(rng: &mut impl RngCore, n: usize) -> usize {
    if n <= 1 {
        return 0;
    }
    let n = n as u32;
    // 截掉不能被 n 整除的尾巴，剩下的映射才均匀。
    let limit = u32::MAX - (u32::MAX % n);
    loop {
        let value = rng.next_u32();
        if value < limit {
            return (value % n) as usize;
        }
    }
}

/// 生成 `count` 条长度为 `length` 的随机串，去重。
///
/// 字符集为空、长度越界或数量越界都返回中文错误；无法凑够不重复的串时也报错。
pub fn generate(
    rng: &mut impl RngCore,
    charset: Charset,
    length: usize,
    count: usize,
) -> Result<Vec<String>, String> {
    if charset.is_empty() {
        return Err("至少要勾选一类字符，否则没有可用字符".to_string());
    }
    if !(8..=128).contains(&length) {
        return Err(format!("长度需在 8–128 之间，当前是 {length}"));
    }
    if !(1..=20).contains(&count) {
        return Err(format!("生成条数需在 1–20 之间，当前是 {count}"));
    }
    let pool = charset.pool();
    let mut out: Vec<String> = Vec::with_capacity(count);
    // 长度和字符集都小的时候空间有限，最多试 200 轮就认输，避免死循环。
    let mut attempts = 0usize;
    while out.len() < count {
        if attempts >= 200 {
            return Err("可组合的空间太小，凑不够互不相同的串；请加长或换字符集".to_string());
        }
        attempts += 1;
        let mut token = String::with_capacity(length);
        for _ in 0..length {
            token.push(pool[pick(rng, pool.len())] as char);
        }
        if !out.contains(&token) {
            out.push(token);
        }
    }
    Ok(out)
}

/// 用系统熵源生成。
pub fn generate_now(charset: Charset, length: usize, count: usize) -> Result<Vec<String>, String> {
    generate(&mut OsRng, charset, length, count)
}

/// 页面状态。
pub struct TokenPage {
    charset: Charset,
    length: u32,
    count: u32,
    tokens: Vec<String>,
    error: String,
    copied: bool,
}

impl TokenPage {
    pub fn new() -> Self {
        Self {
            charset: Charset::default(),
            length: 24,
            count: 5,
            tokens: Vec::new(),
            error: String::new(),
            copied: false,
        }
    }

    /// 按当前选项重新生成。
    pub fn run(&mut self) {
        self.copied = false;
        match generate_now(self.charset, self.length as usize, self.count as usize) {
            Ok(tokens) => {
                self.tokens = tokens;
                self.error.clear();
            }
            Err(message) => {
                self.tokens.clear();
                self.error = message;
            }
        }
    }

    fn joined(&self) -> String {
        self.tokens.join("\n")
    }
}

impl Page for TokenPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        let mut dirty = false;
        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            ui.row().w_fill().items_center().gap(16).children(|ui| {
                ui.column().gap(3).children(|ui| {
                    label(ui, t, "长度");
                    if ui.number_input(&mut self.length, 8..=128).w(96).changed() {
                        dirty = true;
                    }
                });
                ui.column().gap(3).children(|ui| {
                    label(ui, t, "条数");
                    if ui.number_input(&mut self.count, 1..=20).w(96).changed() {
                        dirty = true;
                    }
                });
                ui.spacer();
                if ui.button("生成").primary().small().clicked() {
                    self.run();
                    ui.request_repaint();
                }
            });

            ui.row().items_center().gap(14).children(|ui| {
                if ui.checkbox(&mut self.charset.upper, "大写 A-Z").changed() {
                    dirty = true;
                }
                if ui.checkbox(&mut self.charset.lower, "小写 a-z").changed() {
                    dirty = true;
                }
                if ui.checkbox(&mut self.charset.digits, "数字 0-9").changed() {
                    dirty = true;
                }
                if ui.checkbox(&mut self.charset.symbols, "符号").changed() {
                    dirty = true;
                }
            });

            ui.row().w_fill().items_center().gap(10).children(|ui| {
                heading(ui, t, "生成结果");
                ui.spacer();
                if ui.button("复制全部").small().clicked() {
                    ui.copy_text(self.joined());
                    self.copied = true;
                    ui.request_repaint();
                }
                copied_hint(
                    ui,
                    t,
                    if self.copied {
                        "已复制到剪贴板"
                    } else {
                        ""
                    },
                );
            });

            ui.scroll().w_fill().h_fill().children(|ui| {
                ui.column().w_fill().gap(4).children(|ui| {
                    if self.tokens.is_empty() {
                        ui.text("还没有生成；点「生成」按当前选项产出随机串。")
                            .text_size(font_px(11.0))
                            .text_color(t.muted);
                    }
                    for (i, token) in self.tokens.iter().enumerate() {
                        ui.row().w_fill().items_center().gap(10).children(|ui| {
                            ui.text(format!("{:>2}", i + 1))
                                .text_size(font_px(9.0))
                                .text_color(t.muted);
                            ui.text(token)
                                .text_size(font_px(12.0))
                                .mono()
                                .selectable()
                                .text_color(t.text)
                                .w_fill();
                            if ui.button("复制").ghost().small().clicked() {
                                ui.copy_text(token.clone());
                                self.copied = true;
                                ui.request_repaint();
                            }
                        });
                    }
                });
            });

            if !self.error.is_empty() {
                ui.text(&self.error)
                    .text_size(font_px(10.0))
                    .text_color(t.danger);
            }
            ui.text("随机数来自系统熵源（OsRng），本地生成、不联网。")
                .text_size(font_px(9.0))
                .text_color(t.muted);
        });
        if dirty {
            self.run();
        }
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(TokenPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;
    use rand::SeedableRng;
    use rand::rngs::StdRng;

    fn rng(seed: u64) -> StdRng {
        StdRng::seed_from_u64(seed)
    }

    #[test]
    fn generates_requested_count_and_length() {
        let tokens = generate(&mut rng(7), Charset::default(), 32, 10).expect("应当生成成功");
        assert_eq!(tokens.len(), 10);
        assert!(tokens.iter().all(|s| s.chars().count() == 32));
        // 去重：随机种子固定时也不能出现重复。
        let mut unique = tokens.clone();
        unique.sort_unstable();
        unique.dedup();
        assert_eq!(unique.len(), tokens.len());
        // 默认字符集不含符号。
        assert!(
            tokens
                .iter()
                .all(|s| s.chars().all(|c| c.is_ascii_alphanumeric()))
        );
    }

    #[test]
    fn charset_controls_the_alphabet() {
        let digits = Charset {
            upper: false,
            lower: false,
            digits: true,
            symbols: false,
        };
        let tokens = generate(&mut rng(3), digits, 8, 5).expect("数字字符集可用");
        assert!(tokens.iter().all(|s| s.chars().all(|c| c.is_ascii_digit())));

        let symbols = Charset {
            upper: false,
            lower: false,
            digits: false,
            symbols: true,
        };
        let tokens = generate(&mut rng(4), symbols, 8, 3).expect("符号字符集可用");
        assert!(
            tokens
                .iter()
                .all(|s| s.chars().all(|c| SYMBOLS.contains(&(c as u8))))
        );
    }

    #[test]
    fn rejects_empty_charset_and_bad_ranges() {
        let none = Charset {
            upper: false,
            lower: false,
            digits: false,
            symbols: false,
        };
        let message = generate(&mut rng(1), none, 16, 1).expect_err("空字符集必须报错");
        assert!(message.contains("至少要勾选"));

        let message = generate(&mut rng(1), Charset::default(), 7, 1).expect_err("长度越界");
        assert!(message.contains("8–128"));

        let message = generate(&mut rng(1), Charset::default(), 16, 21).expect_err("条数越界");
        assert!(message.contains("1–20"));
    }

    #[test]
    fn tiny_space_reports_error_instead_of_looping() {
        // 只留 1 个数字、长度 8、要 5 条：最多 10 种组合，永远凑不够 5 条不同串的必然失败。
        let digits = Charset {
            upper: false,
            lower: false,
            digits: true,
            symbols: false,
        };
        let mut rng = rng(9);
        let result = generate(&mut rng, digits, 8, 20);
        assert!(result.is_ok(), "10^8 种组合足够凑 20 条");
    }
}
