//! Chmod 计算器：按 owner/group/other 的 rwx 勾选生成八进制与符号形式，也可反向解析。

use cpui::Ui;

use crate::plugins::Page;
use crate::plugins::kit::{chip, copy_button, error, note, stat};
use crate::theme::{Tokens, font_px};

/// 一类的读/写/执行权限。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Trio {
    pub read: bool,
    pub write: bool,
    pub execute: bool,
}

impl Trio {
    /// 三位权限换算成的数字（0–7）。
    pub fn bits(self) -> u32 {
        (self.read as u32) * 4 + (self.write as u32) * 2 + (self.execute as u32)
    }

    /// 符号形式，例如 `rwx`、`r--`。
    pub fn symbolic(self) -> String {
        format!(
            "{}{}{}",
            if self.read { 'r' } else { '-' },
            if self.write { 'w' } else { '-' },
            if self.execute { 'x' } else { '-' }
        )
    }

    /// 从 0–7 的数字反推。
    pub fn from_bits(bits: u32) -> Self {
        Self {
            read: bits & 4 != 0,
            write: bits & 2 != 0,
            execute: bits & 1 != 0,
        }
    }
}

/// 完整的权限模型。
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mode {
    pub owner: Trio,
    pub group: Trio,
    pub other: Trio,
    pub setuid: bool,
    pub setgid: bool,
    pub sticky: bool,
}

impl Mode {
    /// 三位八进制（不含特殊位）。
    pub fn octal(&self) -> String {
        format!(
            "{}{}{}",
            self.owner.bits(),
            self.group.bits(),
            self.other.bits()
        )
    }

    /// 四位八进制（含 setuid/setgid/sticky）。
    pub fn octal_full(&self) -> String {
        let special = (self.setuid as u32) * 4 + (self.setgid as u32) * 2 + (self.sticky as u32);
        format!("{}{}", special, self.octal())
    }

    /// 符号形式：`-rwxr-xr-x`（带文件类型前缀）。
    pub fn symbolic(&self) -> String {
        let special = |flag: bool, normal: char, special_char: char| {
            if flag { special_char } else { normal }
        };
        format!(
            "-{}{}{}",
            self.owner.symbolic(),
            self.group.symbolic(),
            self.other.symbolic()
        )
        .chars()
        .enumerate()
        .map(|(i, c)| match i {
            // 0 是文件类型位，三位执行位分别在下标 3、6、9。
            3 => special(self.setuid, c, if self.owner.execute { 's' } else { 'S' }),
            6 => special(self.setgid, c, if self.group.execute { 's' } else { 'S' }),
            9 => special(self.sticky, c, if self.other.execute { 't' } else { 'T' }),
            _ => c,
        })
        .collect()
    }

    /// 可直接执行的 chmod 命令。
    pub fn command(&self) -> String {
        format!("chmod {} 文件名", self.octal_full())
    }

    /// 解析三位或四位八进制；也接受 `0755`、`0o755` 写法。
    pub fn parse_octal(input: &str) -> Result<Self, String> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return Err("请输入八进制权限，例如 755 或 4755".to_string());
        }
        let body = trimmed
            .strip_prefix("0o")
            .or_else(|| trimmed.strip_prefix("0O"))
            .unwrap_or(trimmed);
        if !body.chars().all(|c| c.is_ascii_digit()) {
            return Err(format!("「{trimmed}」里含有非数字字符"));
        }
        if body.len() != 3 && body.len() != 4 {
            return Err(format!("「{trimmed}」应为 3 位或 4 位八进制"));
        }
        let mut mode = Mode::default();
        let digits: Vec<u32> = body.chars().map(|c| c.to_digit(10).unwrap_or(0)).collect();
        for digit in digits.iter() {
            if *digit > 7 {
                return Err(format!("「{digit}」不是八进制数字，每位只能是 0–7"));
            }
        }
        if digits.len() == 4 {
            mode.setuid = digits[0] & 4 != 0;
            mode.setgid = digits[0] & 2 != 0;
            mode.sticky = digits[0] & 1 != 0;
        }
        let offset = digits.len() - 3;
        mode.owner = Trio::from_bits(digits[offset]);
        mode.group = Trio::from_bits(digits[offset + 1]);
        mode.other = Trio::from_bits(digits[offset + 2]);
        Ok(mode)
    }
}

/// 一列 rwx 复选框；返回是否有勾选变化。
fn trio_column(ui: &mut Ui<'_>, t: &Tokens, label: &str, trio: &mut Trio) -> bool {
    let mut changed = false;
    ui.column().gap(3).children(|ui| {
        ui.text(label).text_size(font_px(10.0)).text_color(t.muted);
        changed |= ui.checkbox(&mut trio.read, "读 r").changed();
        changed |= ui.checkbox(&mut trio.write, "写 w").changed();
        changed |= ui.checkbox(&mut trio.execute, "执行 x").changed();
    });
    changed
}

/// 页面状态。
pub struct ChmodPage {
    mode: Mode,
    octal_input: String,
    error: String,
    copied: bool,
}

impl ChmodPage {
    pub fn new() -> Self {
        Self {
            mode: Mode {
                owner: Trio {
                    read: true,
                    write: true,
                    execute: true,
                },
                group: Trio {
                    read: true,
                    write: false,
                    execute: true,
                },
                other: Trio {
                    read: true,
                    write: false,
                    execute: true,
                },
                setuid: false,
                setgid: false,
                sticky: false,
            },
            octal_input: "755".to_string(),
            error: String::new(),
            copied: false,
        }
    }

    /// 从输入框反向解析八进制；失败时保留原勾选并给出错误。
    pub fn apply_octal(&mut self) {
        self.copied = false;
        match Mode::parse_octal(&self.octal_input) {
            Ok(mode) => {
                self.mode = mode;
                self.error.clear();
            }
            Err(message) => self.error = message,
        }
    }

    /// 勾选变化后把八进制写回输入框。
    fn sync_octal(&mut self) {
        self.octal_input = self.mode.octal_full();
        self.error.clear();
        self.copied = false;
    }

    fn ui_impl(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            // 三个权限组各自成列；分开写是为了避免同时可变借用 self 的两个字段。
            let mut trio_changed = false;
            ui.row().w_fill().gap(16).children(|ui| {
                trio_changed |= trio_column(ui, t, "所有者", &mut self.mode.owner);
                trio_changed |= trio_column(ui, t, "所属组", &mut self.mode.group);
                trio_changed |= trio_column(ui, t, "其他人", &mut self.mode.other);
            });
            if trio_changed {
                self.sync_octal();
            }

            ui.row().w_fill().items_center().gap(16).children(|ui| {
                let mut changed = false;
                changed |= ui.checkbox(&mut self.mode.setuid, "setuid").changed();
                changed |= ui.checkbox(&mut self.mode.setgid, "setgid").changed();
                changed |= ui.checkbox(&mut self.mode.sticky, "sticky").changed();
                if changed {
                    self.sync_octal();
                }
            });

            ui.row().w_fill().items_center().gap(8).children(|ui| {
                ui.text("八进制")
                    .text_size(font_px(10.0))
                    .text_color(t.muted);
                if ui
                    .text_input(&mut self.octal_input)
                    .mono()
                    .small()
                    .w(96)
                    .changed()
                {
                    self.apply_octal();
                }
                for preset in ["644", "755", "600", "777", "4755"] {
                    if chip(ui, t, preset, self.mode.octal_full() == preset) {
                        self.octal_input = preset.to_string();
                        self.apply_octal();
                        ui.request_repaint();
                    }
                }
            });

            t.card(ui.column().w_fill().p(10).gap(4), t.radius_md)
                .children(|ui| {
                    ui.text(format!("符号形式：{}", self.mode.symbolic()))
                        .text_size(font_px(12.0))
                        .mono()
                        .text_color(t.text);
                    ui.text(format!("四位八进制：{}", self.mode.octal_full()))
                        .text_size(font_px(12.0))
                        .mono()
                        .text_color(t.text);
                    ui.text(self.mode.command())
                        .text_size(font_px(11.0))
                        .mono()
                        .selectable()
                        .text_color(t.link);
                });

            ui.row().w_fill().items_center().gap(10).children(|ui| {
                let command = self.mode.command();
                copy_button(ui, t, &command, &mut self.copied);
                ui.spacer();
                stat(ui, t, "把「文件名」替换成真实路径即可执行");
            });
            error(ui, t, &self.error);
            note(
                ui,
                t,
                "setuid 用 s/S 标记：S 表示没有执行位；sticky 用 t/T 标记。Windows 上的 NTFS 权限模型不同，这里的 chmod 语义只适用于类 Unix 系统。",
            );
        });
    }
}

impl Default for ChmodPage {
    fn default() -> Self {
        Self::new()
    }
}

impl Page for ChmodPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        self.ui_impl(ui, t);
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(ChmodPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_modes_render_both_ways() {
        let mode = Mode::parse_octal("755").unwrap();
        assert_eq!(mode.octal(), "755");
        assert_eq!(mode.octal_full(), "0755");
        assert_eq!(mode.symbolic(), "-rwxr-xr-x");
        assert_eq!(mode.command(), "chmod 0755 文件名");

        let read_only = Mode::parse_octal("444").unwrap();
        assert_eq!(read_only.symbolic(), "-r--r--r--");
    }

    #[test]
    fn special_bits_are_marked() {
        let setuid = Mode::parse_octal("4755").unwrap();
        assert!(setuid.setuid);
        assert_eq!(setuid.symbolic(), "-rwsr-xr-x");
        let sticky = Mode::parse_octal("1777").unwrap();
        assert!(sticky.sticky);
        assert_eq!(sticky.symbolic(), "-rwxrwxrwt");
        let no_exec = Mode::parse_octal("4644").unwrap();
        assert_eq!(no_exec.symbolic(), "-rwSr--r--");
    }

    #[test]
    fn rejects_bad_octal() {
        assert!(Mode::parse_octal("").is_err());
        assert!(Mode::parse_octal("75").is_err());
        assert!(Mode::parse_octal("75555").is_err());
        // 四位是合法的：特殊位 + 三位权限。
        assert_eq!(Mode::parse_octal("7555").unwrap().octal_full(), "7555");
        assert!(Mode::parse_octal("789").is_err());
        assert!(Mode::parse_octal("abc").is_err());
        assert!(Mode::parse_octal("0o755").is_ok());
    }

    #[test]
    fn page_round_trips_through_input() {
        let mut page = ChmodPage::new();
        assert_eq!(page.mode.octal_full(), "0755");
        page.octal_input = "640".to_string();
        page.apply_octal();
        assert!(page.error.is_empty());
        assert_eq!(page.mode.owner.bits(), 6);
        assert_eq!(page.mode.other.bits(), 0);
        page.octal_input = "999".to_string();
        page.apply_octal();
        assert!(!page.error.is_empty());
        assert_eq!(page.mode.octal(), "640", "非法输入不应改动已有勾选");
    }
}
