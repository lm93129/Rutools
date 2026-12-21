//! 按键信息：捕获页面里的按键并显示键名、修饰键与输入字符，附常用按键参考表。
//!
//! CPUI 只向上层暴露逻辑按键（`Key`）与修饰键状态，不提供物理扫描码；
//! 因此页面如实说明「物理键码不可得」，而不是编造一个数字。

use cpui::{Key, Shortcut, Ui};

use crate::plugins::Page;
use crate::plugins::web::common::{count_line, empty_state, search_box};
use crate::theme::{Tokens, font_px};

/// 一次按键捕获的结果。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Captured {
    /// 键名，例如 `A`、`Enter`、`F5`。
    pub name: String,
    /// 按下的修饰键，例如 `Ctrl+Shift`。
    pub modifiers: String,
    /// 这一帧提交的字符（普通字母、中文输入法结果）。
    pub text: String,
}

/// 修饰键拼成可读文本；没有修饰键时返回空串。
pub fn modifier_text(shift: bool, ctrl: bool, alt: bool) -> String {
    let mut parts = Vec::new();
    if ctrl {
        parts.push("Ctrl");
    }
    if alt {
        parts.push("Alt");
    }
    if shift {
        parts.push("Shift");
    }
    parts.join("+")
}

/// 逻辑按键转成键名；字符键按大写显示。
pub fn key_name(key: Key) -> String {
    format!("{}", Shortcut::new(key))
}

/// 组合键的完整文本，例如 `Ctrl+Shift+S`。
pub fn combo_text(modifiers: &str, name: &str) -> String {
    if modifiers.is_empty() {
        name.to_string()
    } else {
        format!("{modifiers}+{name}")
    }
}

/// 常用按键参考：键名、含义与典型用途。
pub struct KeyRow {
    pub name: &'static str,
    pub meaning: &'static str,
    pub usage: &'static str,
}

pub static KEYS: &[KeyRow] = &[
    KeyRow {
        name: "Esc",
        meaning: "Escape",
        usage: "取消当前操作、关闭弹层",
    },
    KeyRow {
        name: "Tab",
        meaning: "Tab",
        usage: "切换焦点、缩进",
    },
    KeyRow {
        name: "CapsLock",
        meaning: "Caps Lock",
        usage: "大写锁定",
    },
    KeyRow {
        name: "Shift",
        meaning: "Shift",
        usage: "输入大写、扩展选区",
    },
    KeyRow {
        name: "Ctrl",
        meaning: "Control",
        usage: "与其它键组合成快捷键",
    },
    KeyRow {
        name: "Alt",
        meaning: "Alternate",
        usage: "打开菜单、组合快捷键",
    },
    KeyRow {
        name: "Space",
        meaning: "空格",
        usage: "输入空格、激活焦点控件",
    },
    KeyRow {
        name: "Enter",
        meaning: "回车",
        usage: "确认、提交、换行",
    },
    KeyRow {
        name: "Backspace",
        meaning: "退格",
        usage: "删除光标前一个字符",
    },
    KeyRow {
        name: "Delete",
        meaning: "删除",
        usage: "删除光标后一个字符",
    },
    KeyRow {
        name: "Insert",
        meaning: "插入",
        usage: "切换插入/覆盖模式",
    },
    KeyRow {
        name: "Home",
        meaning: "行首",
        usage: "跳到行首",
    },
    KeyRow {
        name: "End",
        meaning: "行尾",
        usage: "跳到行尾",
    },
    KeyRow {
        name: "PageUp",
        meaning: "上翻页",
        usage: "向上翻一屏",
    },
    KeyRow {
        name: "PageDown",
        meaning: "下翻页",
        usage: "向下翻一屏",
    },
    KeyRow {
        name: "Left",
        meaning: "左方向键",
        usage: "向左移动光标",
    },
    KeyRow {
        name: "Right",
        meaning: "右方向键",
        usage: "向右移动光标",
    },
    KeyRow {
        name: "Up",
        meaning: "上方向键",
        usage: "向上移动光标或选择",
    },
    KeyRow {
        name: "Down",
        meaning: "下方向键",
        usage: "向下移动光标或选择",
    },
    KeyRow {
        name: "F1",
        meaning: "功能键 F1",
        usage: "常见为帮助",
    },
    KeyRow {
        name: "F2",
        meaning: "功能键 F2",
        usage: "常见为重命名",
    },
    KeyRow {
        name: "F3",
        meaning: "功能键 F3",
        usage: "常见为查找下一个",
    },
    KeyRow {
        name: "F4",
        meaning: "功能键 F4",
        usage: "常见为地址栏/下拉列表",
    },
    KeyRow {
        name: "F5",
        meaning: "功能键 F5",
        usage: "刷新",
    },
    KeyRow {
        name: "F6",
        meaning: "功能键 F6",
        usage: "切换窗格",
    },
    KeyRow {
        name: "F7",
        meaning: "功能键 F7",
        usage: "拼写检查",
    },
    KeyRow {
        name: "F8",
        meaning: "功能键 F8",
        usage: "启动选项",
    },
    KeyRow {
        name: "F9",
        meaning: "功能键 F9",
        usage: "刷新域",
    },
    KeyRow {
        name: "F10",
        meaning: "功能键 F10",
        usage: "激活菜单栏",
    },
    KeyRow {
        name: "F11",
        meaning: "功能键 F11",
        usage: "全屏",
    },
    KeyRow {
        name: "F12",
        meaning: "功能键 F12",
        usage: "开发者工具",
    },
];

/// 参考表搜索：键名与说明都参与匹配。
pub fn search(query: &str) -> Vec<&'static KeyRow> {
    let needle = query.trim().to_ascii_lowercase();
    if needle.is_empty() {
        return KEYS.iter().collect();
    }
    KEYS.iter()
        .filter(|row| {
            row.name.to_ascii_lowercase().contains(&needle)
                || row.meaning.to_ascii_lowercase().contains(&needle)
                || row.usage.contains(&needle)
        })
        .collect()
}

/// 按键信息页面状态。
pub struct KeycodePage {
    captured: Vec<Captured>,
    query: String,
    copied: bool,
}

impl KeycodePage {
    pub fn new() -> Self {
        Self {
            captured: Vec::new(),
            query: String::new(),
            copied: false,
        }
    }

    /// 记录一次按键；最多保留最近 12 条。
    fn push(&mut self, captured: Captured) {
        self.captured.insert(0, captured);
        self.captured.truncate(12);
        self.copied = false;
    }

    fn captured_text(&self) -> String {
        self.captured
            .iter()
            .map(|item| {
                let combo = combo_text(&item.modifiers, &item.name);
                if item.text.is_empty() {
                    combo
                } else {
                    format!("{combo}（输入：{}）", item.text)
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    }
}

impl Default for KeycodePage {
    fn default() -> Self {
        Self::new()
    }
}

impl Page for KeycodePage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        // 按键属于全局输入，这里先把它们从输入队列里取走，避免被下层控件吃掉。
        let input_keys: Vec<Key> = ui.input().keys.clone();
        let shift = ui.input().shift;
        let ctrl = ui.input().command;
        let typed = ui.input().text.clone();
        let modifiers = modifier_text(shift, ctrl, false);
        for key in input_keys {
            let captured = Captured {
                name: key_name(key),
                modifiers: modifiers.clone(),
                text: String::new(),
            };
            self.push(captured);
        }
        if !typed.is_empty() && !typed.chars().all(char::is_whitespace) {
            self.push(Captured {
                name: format!("字符 {}", typed.chars().next().unwrap_or('?')),
                modifiers,
                text: typed,
            });
        }

        ui.column().w_fill().h_fill().gap(8).children(|ui| {
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                ui.text("按任意键，这里会记录键名与修饰键")
                    .text_size(font_px(10.0))
                    .text_color(t.muted);
                ui.spacer();
                if ui.button("清空记录").ghost().small().clicked() {
                    self.captured.clear();
                    self.copied = false;
                }
                if ui.button("复制记录").ghost().small().clicked() {
                    ui.copy_text(self.captured_text());
                    self.copied = true;
                }
                if self.copied {
                    ui.text("已复制")
                        .text_size(font_px(9.0))
                        .text_color(t.link);
                }
            });

            ui.column()
                .w_fill()
                .h(cpui::Sizing::Fixed(150.0))
                .rounded(t.radius_md)
                .bg(t.surface)
                .border(1, t.line)
                .p(10)
                .gap(4)
                .children(|ui| {
                    if self.captured.is_empty() {
                        empty_state(ui, t, "还没有捕获到按键")
                    } else {
                        for item in &self.captured {
                            ui.text(combo_text(&item.modifiers, &item.name))
                                .text_size(font_px(11.0))
                                .text_color(t.text)
                                .selectable();
                        }
                    }
                });

            crate::plugins::kit::note(
                ui,
                t,
                "CPUI 只暴露逻辑按键与修饰键，不提供 Windows 虚拟键码（VK_）与物理扫描码；需要精确键码时请用系统自带的按键查看工具。输入框会吃掉字符键，先点一下空白处再按键。",
            );

            ui.separator();
            search_box(ui, t, &mut self.query, "搜索键名或用途");
            let hits = search(&self.query);
            count_line(ui, t, KEYS.len(), hits.len());
            ui.scroll().w_fill().h_fill().children(|ui| {
                ui.column().w_fill().gap(3).children(|ui| {
                    for row in &hits {
                        ui.row().w_fill().items_center().gap(10).children(|ui| {
                            ui.text(row.name)
                                .text_size(font_px(10.0))
                                .text_color(t.link)
                                .w(cpui::Sizing::Fixed(96.0));
                            ui.text(row.meaning)
                                .text_size(font_px(10.0))
                                .text_color(t.text)
                                .w(cpui::Sizing::Fixed(140.0));
                            ui.text(row.usage)
                                .text_size(font_px(9.0))
                                .text_color(t.muted);
                        });
                    }
                });
            });
        });
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(KeycodePage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn modifier_text_orders_ctrl_alt_shift() {
        assert_eq!(modifier_text(false, false, false), "");
        assert_eq!(modifier_text(true, false, false), "Shift");
        assert_eq!(modifier_text(true, true, true), "Ctrl+Alt+Shift");
    }

    #[test]
    fn combo_text_joins_or_returns_plain_name() {
        assert_eq!(combo_text("", "Enter"), "Enter");
        assert_eq!(combo_text("Ctrl", "S"), "Ctrl+S");
    }

    #[test]
    fn key_names_are_non_empty() {
        assert_eq!(key_name(Key::Enter), "Enter");
        assert_eq!(key_name(Key::Escape), "Esc");
        assert_eq!(key_name(Key::F5), "F5");
    }

    #[test]
    fn search_filters_reference_table() {
        assert_eq!(search("").len(), KEYS.len());
        assert!(search("刷新").iter().any(|row| row.name == "F5"));
        assert!(search("f12").iter().any(|row| row.usage.contains("开发者")));
        assert!(search("没有这个键").is_empty());
    }

    #[test]
    fn captures_keep_recent_entries_only() {
        let mut page = KeycodePage::new();
        for i in 0..20 {
            page.push(Captured {
                name: format!("K{i}"),
                modifiers: String::new(),
                text: String::new(),
            });
        }
        assert_eq!(page.captured.len(), 12);
        assert_eq!(page.captured[0].name, "K19");
        assert!(page.captured_text().starts_with("K19"));
    }
}
