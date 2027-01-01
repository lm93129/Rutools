//! 设置中心：常规与外观、快捷键、隐私与权限、工具与存储。

use std::cell::RefCell;
use std::collections::HashMap;
use std::fs;
use std::path::Path;
use std::sync::mpsc::{Receiver, TryRecvError, channel};
use std::time::{Duration, Instant};

use cpui::{Container, CursorIcon, Rect, Response, Shortcut, Sizing, Ui};

use super::{Capture, State};
use crate::platform::autostart;
use crate::plugins::text::translate;
use crate::store;
use crate::theme::{self, Tokens, font_px};

/// 顶部分页；顺序与设置页一一对应。
const TABS: [(usize, &str); 5] = [
    (0, "常规与外观"),
    (1, "快捷键"),
    (2, "隐私与权限"),
    (3, "工具与存储"),
    (4, "更新"),
];

pub(super) fn ui(state: &mut State, ui: &mut Ui<'_>, t: &Tokens) {
    if state.settings_tab >= TABS.len() {
        state.settings_tab = 0;
    }
    ui.row()
        .w_fill()
        .items_center()
        .justify_between()
        .children(|ui| {
            ui.column().gap(1).children(|ui| {
                ui.text("设置")
                    .text_size(font_px(t.font_heading))
                    .font_weight(t.title_weight())
                    .letter_spacing(t.title_tracking())
                    .text_color(t.text);
                ui.text("修改后立即生效并自动保存")
                    .text_size(font_px(9.0))
                    .text_color(t.muted);
            });
            ui.badge(format!("v{}", env!("CARGO_PKG_VERSION")));
        });
    let tab_before = state.settings_tab;
    ui.row().w_fill().children(|ui| {
        ui.tabs(&mut state.settings_tab, &TABS);
    });
    let (_, area) = ui.scroll().w_fill().h_fill().children_with_response(|ui| {
        ui.column()
            .w_fill()
            .gap(12)
            .children(|ui| match state.settings_tab {
                0 => general_page(ui, state, t),
                1 => shortcuts_page(ui, state, t),
                2 => privacy_page(ui, state, t),
                3 => storage_page(ui, state, t),
                _ => update_page(ui, state, t),
            });
    });
    if tab_before != state.settings_tab {
        ui.set_scroll_offset(&area, 0.0);
    }
}

// ── 常规与外观 ───────────────────────────────────────────────────────────

fn general_page(ui: &mut Ui<'_>, state: &mut State, t: &Tokens) {
    section_header(ui, t, "外观", "选择界面方案，立即生效并写入本机状态。");
    theme_cards(ui, state, t);

    section_header(ui, t, "通用", "界面文字大小、启动、托盘与关闭窗口的行为。");
    t.card(ui.column().w_fill().px(14).py(2), t.radius)
        .children(|ui| {
            let mut scale = state.store.font_scale;
            setting_row(ui, t).children(|ui| {
                row_text(
                    ui,
                    t,
                    "界面字号",
                    "整体放大或缩小界面文字，立即生效并写入本机状态。",
                );
                if ui.segmented(&mut scale).small().children(|group| {
                    for (i, band) in theme::FONT_BANDS.iter().enumerate() {
                        group.item(i, band.name);
                    }
                }) {
                    state.switch_font_scale(scale, ui);
                    ui.toast(format!("界面字号：{}", theme::scale_name(scale)))
                        .key("settings-toast");
                }
            });
            ui.separator();

            setting_row(ui, t).children(|ui| {
                row_text(
                    ui,
                    t,
                    "界面语言",
                    "当前版本仅提供简体中文，不读取系统语言。",
                );
                ui.badge("简体中文");
            });
            ui.separator();

            let mut auto = state.autostart;
            setting_row(ui, t).children(|ui| {
                row_text(
                    ui,
                    t,
                    "开机自动启动",
                    "登录系统时自动在后台运行 rutools（不显示主界面）；写入当前用户的启动项。",
                );
                ui.row().items_center().gap(8).children(|ui| {
                    ui.text(if auto { "已启用" } else { "未启用" })
                        .text_size(font_px(9.0))
                        .text_color(if auto { t.ok } else { t.muted });
                    if ui.switch(&mut auto, "").min_h(24).changed() {
                        match autostart::set(auto) {
                            Ok(()) => {
                                state.autostart = auto;
                                ui.toast(if auto {
                                    "已设置开机自动启动"
                                } else {
                                    "已取消开机自动启动"
                                })
                                .key("settings-toast");
                            }
                            Err(e) => {
                                state.autostart = autostart::enabled();
                                ui.toast(format!("开机启动设置失败：{e}"))
                                    .key("settings-toast");
                            }
                        }
                    }
                });
            });
            ui.separator();

            let mut tray = state.store.toggles.tray;
            setting_row(ui, t).children(|ui| {
                row_text(
                    ui,
                    t,
                    "托盘图标",
                    "在任务栏通知区显示 rutools 图标与右键菜单。",
                );
                ui.row().items_center().gap(8).children(|ui| {
                    let (label, color) = if tray {
                        if state.tray.is_some() {
                            ("运行中", t.ok)
                        } else {
                            ("未创建", t.danger)
                        }
                    } else {
                        ("已关闭", t.muted)
                    };
                    ui.text(label).text_size(font_px(9.0)).text_color(color);
                    if ui.switch(&mut tray, "").min_h(24).changed() {
                        let mut next = state.store.toggles;
                        next.tray = tray;
                        state.store.set_toggles(next);
                        ui.toast(if tray {
                            "托盘图标已开启"
                        } else {
                            "托盘图标已关闭"
                        })
                        .key("settings-toast");
                    }
                });
            });
            ui.separator();

            let mut confirm = state.store.toggles.confirm_exit;
            setting_row(ui, t).children(|ui| {
                row_text(ui, t, "退出确认", "真正退出前询问一次，避免误关窗口。");
                if ui.switch(&mut confirm, "").min_h(24).changed() {
                    let mut next = state.store.toggles;
                    next.confirm_exit = confirm;
                    state.store.set_toggles(next);
                    ui.toast(if confirm {
                        "已开启退出确认"
                    } else {
                        "已关闭退出确认"
                    })
                    .key("settings-toast");
                }
            });
            ui.separator();

            let mut minimize = state.store.toggles.minimize_to_tray;
            setting_row(ui, t).children(|ui| {
                row_text(
                    ui,
                    t,
                    "最小化到托盘",
                    "关闭窗口后继续在后台运行；托盘图标关闭时该项不生效。",
                );
                if ui.switch(&mut minimize, "").min_h(24).changed() {
                    let mut next = state.store.toggles;
                    next.minimize_to_tray = minimize;
                    state.store.set_toggles(next);
                    ui.toast(if minimize {
                        "关闭窗口后收进托盘"
                    } else {
                        "关闭窗口将直接退出"
                    })
                    .key("settings-toast");
                }
            });
        });

    ui.text("设置保存在 %APPDATA%\\rutools\\state.tsv，可在「工具与存储」查看数据目录。")
        .text_size(font_px(9.0))
        .text_color(t.muted);
}

fn theme_cards(ui: &mut Ui<'_>, state: &mut State, t: &Tokens) {
    let mut pick: Option<usize> = None;
    ui.row().w_fill().gap(10).children(|ui| {
        for (i, pack) in theme::THEMES.iter().enumerate() {
            let selected = state.theme == i;
            let (_, resp) = t
                .card(ui.column().w_fill().p(10).gap(7), t.radius_md)
                .border(
                    if selected { 1.5 } else { 1.0 },
                    if selected { t.accent } else { t.line },
                )
                .hover(|s| s.border(1.0, t.accent.alpha(0.6)))
                .children_with_response(|ui| {
                    theme_preview(ui, pack.tokens);
                    ui.row()
                        .w_fill()
                        .items_center()
                        .justify_between()
                        .children(|ui| {
                            ui.text(pack.name)
                                .text_size(font_px(11.5))
                                .font_weight(t.title_weight())
                                .letter_spacing(t.title_tracking())
                                .text_color(t.text);
                            ui.text(if selected { "已应用" } else { "切换" })
                                .text_size(font_px(9.0))
                                .text_color(if selected { t.accent } else { t.muted });
                        });
                    ui.text(pack.desc)
                        .text_size(font_px(9.0))
                        .text_color(t.muted)
                        .truncate();
                });
            if resp.hovered() {
                ui.set_cursor(CursorIcon::Pointer);
            }
            if resp.clicked() {
                pick = Some(i);
            }
        }
    });
    if let Some(i) = pick {
        let name = theme::at(i).name;
        state.switch_theme(i, ui);
        ui.toast(format!("界面方案：{name}")).key("settings-toast");
    }
}

/// 主题卡里的浮岛缩略预览：雾瓷/深空底面 + 无框侧栏 + 圆角工作岛 + 搜索柔条 + 信号青点睛。
fn theme_preview(ui: &mut Ui<'_>, preview: Tokens) {
    ui.canvas(Sizing::FILL, 56.0)
        .pointer_events_none()
        .paint(|p| {
            let (w, h) = p.size();
            p.rounded(Rect::new(0.0, 0.0, w, h), 9.0, preview.bg);
            if preview.dark {
                p.rounded(
                    Rect::new(0.0, 0.0, w, h * 0.55),
                    9.0,
                    preview.primary.alpha(0.14),
                );
            }
            // 左侧无框导航短条
            p.rounded(Rect::new(8.0, 9.0, 8.0, 8.0), 2.5, preview.primary);
            p.rounded(
                Rect::new(8.0, 22.0, (w * 0.16).max(20.0), 3.0),
                1.5,
                preview.accent.alpha(0.85),
            );
            p.rounded(
                Rect::new(8.0, 30.0, (w * 0.13).max(16.0), 3.0),
                1.5,
                preview.muted.alpha(0.45),
            );
            p.rounded(
                Rect::new(8.0, 38.0, (w * 0.15).max(18.0), 3.0),
                1.5,
                preview.muted.alpha(0.32),
            );
            // 右侧圆角工作岛
            let island_x = (w * 0.25).max(38.0);
            let island_w = (w - island_x - 6.0).max(40.0);
            p.rounded(
                Rect::new(island_x, 5.0, island_w, h - 10.0),
                7.0,
                preview.card,
            );
            // 浮岛内顶部搜索柔条
            p.rounded(
                Rect::new(island_x + 7.0, 11.0, island_w - 14.0, 8.0),
                4.0,
                preview.surface,
            );
            // 浮岛快捷坞小块
            let tile_w = ((island_w - 22.0) / 3.0).max(8.0);
            for idx in 0..3 {
                p.rounded(
                    Rect::new(
                        island_x + 7.0 + idx as f32 * (tile_w + 4.0),
                        24.0,
                        tile_w,
                        12.0,
                    ),
                    3.0,
                    if idx == 0 {
                        preview.accent.alpha(0.24)
                    } else {
                        preview.hover
                    },
                );
            }
            // 底部信号点睛按钮
            p.rounded(
                Rect::new(island_x + 7.0, h - 15.0, 18.0, 4.0),
                2.0,
                preview.accent,
            );
            p.rounded(
                Rect::new(island_x + island_w - 28.0, h - 16.0, 21.0, 6.0),
                3.0,
                preview.primary,
            );
        });
}

// ── 快捷键 ───────────────────────────────────────────────────────────────

fn shortcuts_page(ui: &mut Ui<'_>, state: &mut State, t: &Tokens) {
    section_header(ui, t, "快捷键", "系统级唤醒与呼出形态；修改后立即生效。");
    t.card(ui.column().w_fill().px(14).py(2), t.radius)
        .children(|ui| {
            let summon = state.store.keys.summon.clone();
            setting_row(ui, t).children(|ui| {
                row_text(
                    ui,
                    t,
                    "全局唤醒快捷键",
                    "按一次呼出悬浮条或主工作台，再按一次收起。",
                );
                ui.row().items_center().gap(8).children(|ui| {
                    let (label, color) = if summon.is_empty() {
                        ("未设置", t.muted)
                    } else if state.hotkey_ok {
                        ("已注册", t.ok)
                    } else {
                        ("注册失败", t.danger)
                    };
                    ui.text(label).text_size(font_px(9.0)).text_color(color);
                    if shortcut_field(ui, t, &summon).clicked() {
                        state.begin_capture(Capture::Summon, ui);
                    }
                    if !summon.is_empty() && clear_shortcut_button(ui, t) {
                        state.clear_shortcut(Capture::Summon, ui);
                    }
                    if ui.button("恢复默认").outline().small().clicked() {
                        state.reset_summon_shortcut(ui);
                    }
                });
            });
            ui.separator();

            let mut mode = if state.store.keys.summon_mode == store::SUMMON_WORKBENCH {
                1
            } else {
                0
            };
            setting_row(ui, t).children(|ui| {
                row_text(
                    ui,
                    t,
                    "默认呼出形态",
                    "按全局热键时展示悬浮条还是主工作台；再按一次收起。",
                );
                if ui.segmented(&mut mode).small().children(|group| {
                    group.item(0, "悬浮条");
                    group.item(1, "工作台");
                }) {
                    let next = if mode == 0 {
                        store::SUMMON_PALETTE
                    } else {
                        store::SUMMON_WORKBENCH
                    };
                    state.store.set_key("summon_mode", next);
                    ui.toast(if mode == 0 {
                        "全局热键将呼出悬浮条"
                    } else {
                        "全局热键将呼出工作台"
                    })
                    .key("settings-toast");
                }
            });
            ui.separator();

            setting_row(ui, t).children(|ui| {
                row_text(
                    ui,
                    t,
                    "鼠标快捷唤醒",
                    "鼠标中键、侧键或右键长按呼出；当前版本仅支持键盘热键。",
                );
                ui.badge("暂未支持");
            });
            ui.separator();

            let mut guard = state.store.keys.fullscreen_guard;
            setting_row(ui, t).children(|ui| {
                row_text(
                    ui,
                    t,
                    "全屏游戏 / 演示免打扰",
                    "检测到前台全屏应用时暂停全局唤醒热键。",
                );
                if ui.switch(&mut guard, "").min_h(24).changed() {
                    state.store.set_fullscreen_guard(guard);
                    ui.toast(if guard {
                        "已开启全屏免打扰"
                    } else {
                        "已关闭全屏免打扰"
                    })
                    .key("settings-toast");
                }
            });
        });

    let mut reset_common = false;
    ui.row()
        .w_fill()
        .items_center()
        .justify_between()
        .children(|ui| {
            ui.row().items_center().gap(7).children(|ui| {
                ui.row().size(3, 12).rounded(1.5).bg(t.primary);
                ui.text("常用快捷键")
                    .text_size(font_px(11.0))
                    .font_weight(t.title_weight())
                    .letter_spacing(t.title_tracking())
                    .text_color(t.text);
            });
            if ui.button("恢复默认").outline().small().clicked() {
                reset_common = true;
            }
        });
    ui.text("主窗口聚焦时生效；动作面板快捷键在悬浮条内再按一次收起；点击键帽重新录制，× 清除。")
        .text_size(font_px(9.0))
        .text_color(t.muted);
    if reset_common {
        state.store.reset_common_keys();
        ui.toast("常用快捷键已恢复默认").key("settings-toast");
    }
    t.card(ui.column().w_fill().px(14).py(2), t.radius)
        .children(|ui| {
            editable_shortcut_row(
                ui,
                state,
                t,
                Capture::FocusSearch,
                "聚焦搜索",
                "把光标放进顶部的搜索框。",
            );
            ui.separator();
            editable_shortcut_row(
                ui,
                state,
                t,
                Capture::Palette,
                "动作面板",
                "在主界面打开悬浮条（动作面板），悬浮条内再按一次收起。",
            );
            ui.separator();
            editable_shortcut_row(
                ui,
                state,
                t,
                Capture::OpenSettings,
                "打开设置",
                "主窗口聚焦时直接进入设置页。",
            );
            ui.separator();
            setting_row(ui, t).children(|ui| {
                row_text(
                    ui,
                    t,
                    "返回上一级 / 主页",
                    "主界面按 Esc 返回主页；悬浮条内收起窗口。",
                );
                keycap_combo(ui, t, "Esc");
            });
        });

    section_header(ui, t, "高级快捷键", "按程序或插件功能分配的全局热键。");
    t.card(ui.column().w_fill().px(14).py(2), t.radius)
        .children(|ui| {
            setting_row(ui, t).children(|ui| {
                row_text(ui, t, "启动快捷键", "为指定程序设置全局启动热键。");
                ui.badge("暂未支持");
            });
            ui.separator();
            setting_row(ui, t).children(|ui| {
                row_text(ui, t, "功能快捷键", "为插件功能设置全局热键。");
                ui.badge("暂未支持");
            });
        });

    section_header(ui, t, "悬浮条内", "键盘即可完成搜索、选择与打开。");
    t.card(ui.column().w_fill().px(14).py(2), t.radius)
        .children(|ui| {
            setting_row(ui, t).children(|ui| {
                row_text(ui, t, "选择条目", "在结果列表中上下移动。");
                ui.row().gap(5).children(|ui| {
                    keycap_combo(ui, t, "↑");
                    keycap_combo(ui, t, "↓");
                });
            });
            ui.separator();
            setting_row(ui, t).children(|ui| {
                row_text(
                    ui,
                    t,
                    "打开 / 关闭",
                    "回车启动选中的插件或工具；Esc 收起悬浮条。",
                );
                ui.row().gap(5).children(|ui| {
                    keycap_combo(ui, t, "Enter");
                    keycap_combo(ui, t, "Esc");
                });
            });
        });

    ui.row()
        .w_fill()
        .items_center()
        .justify_between()
        .children(|ui| {
            ui.text("修改会立即写入 state.tsv；全局热键被占用时会提示，可重新录制。")
                .text_size(font_px(9.0))
                .text_color(t.muted);
            ui.row().items_center().gap(8).children(|ui| {
                if ui.button("全部恢复默认").outline().small().clicked() {
                    state.reset_all_shortcuts(ui);
                }
                if ui.button("打开悬浮条").primary().small().clicked() {
                    state.open_palette(ui);
                }
            });
        });
}

fn editable_shortcut_row(
    ui: &mut Ui<'_>,
    state: &mut State,
    t: &Tokens,
    target: Capture,
    title: &str,
    desc: &str,
) {
    let value = state.capture_value(target);
    setting_row(ui, t).children(|ui| {
        row_text(ui, t, title, desc);
        ui.row().items_center().gap(8).children(|ui| {
            if shortcut_field(ui, t, &value).clicked() {
                state.begin_capture(target, ui);
            }
            if !value.is_empty() && clear_shortcut_button(ui, t) {
                state.clear_shortcut(target, ui);
            }
        });
    });
}

fn shortcut_field(ui: &mut Ui<'_>, t: &Tokens, value: &str) -> Response {
    let display = shortcut_display(value);
    let (_, resp) = ui
        .row()
        .items_center()
        .gap(4)
        .px(5)
        .py(3)
        .rounded(8.0)
        .border(1, t.line)
        .bg(t.surface)
        .hover(|s| s.border(1, t.primary.alpha(0.55)))
        .children_with_response(|ui| {
            if Shortcut::parse(value).is_some() {
                keycap_combo(ui, t, &display);
            } else {
                ui.text("未设置")
                    .text_size(font_px(9.0))
                    .text_color(t.muted);
            }
        });
    if resp.hovered() {
        ui.set_cursor(CursorIcon::Pointer);
    }
    resp
}

fn clear_shortcut_button(ui: &mut Ui<'_>, t: &Tokens) -> bool {
    let (_, resp) = ui
        .row()
        .size(22, 22)
        .items_center()
        .justify_center()
        .rounded(6.0)
        .hover(|s| s.bg(t.danger.alpha(0.12)))
        .children_with_response(|ui| {
            ui.text("×").text_size(font_px(12.0)).text_color(t.muted);
        });
    if resp.hovered() {
        ui.set_cursor(CursorIcon::Pointer);
    }
    resp.clicked()
}

fn shortcut_display(value: &str) -> String {
    Shortcut::parse(value)
        .map(|shortcut| shortcut.to_string())
        .unwrap_or_else(|| "未设置".to_string())
}

// ── 隐私与权限 ───────────────────────────────────────────────────────────

fn privacy_page(ui: &mut Ui<'_>, state: &mut State, t: &Tokens) {
    t.card(ui.row().w_fill().gap(12).p(14), t.radius).children(|ui| {
        ui.row()
            .size(40, 40)
            .rounded(12.0)
            .bg(t.icon_plugin_bg)
            .justify_center()
            .items_center()
            .children(|ui| {
                ui.text("盾")
                    .text_size(font_px(16.0))
                    .font_weight(t.title_weight())
                    .text_color(t.primary);
            });
        ui.column().w_fill().gap(2).children(|ui| {
            ui.text("本地优先，按需联网")
                .text_size(font_px(12.0))
                .font_weight(t.title_weight())
                .letter_spacing(t.title_tracking())
                .text_color(t.text);
            ui.text("不需要账号；剪贴板、取色结果等只保存在本机，不上传。翻译插件会把输入文本发送给所选翻译源，自动更新仅访问 GitHub Releases；除可选的 Hosts 写入与开机启动项外，不修改系统设置。")
                .text_size(font_px(9.0))
                .text_color(t.muted);
        });
    });

    section_header(ui, t, "权限", "只申请当前功能真正需要的能力。");
    t.card(ui.column().w_fill().px(14).py(2), t.radius)
        .children(|ui| {
            setting_row(ui, t).children(|ui| {
                row_text(
                    ui,
                    t,
                    "网络访问",
                    "仅在翻译插件或启用自动更新检查时按需连接网络；其余插件全程离线运行。",
                );
                ui.badge("按需").warning();
            });
            ui.separator();
            setting_row(ui, t).children(|ui| {
                row_text(
                    ui,
                    t,
                    "管理员权限",
                    "仅在应用 Hosts 方案时通过 UAC 提权，其余功能按普通用户运行。",
                );
                ui.badge("按需").warning();
            });
            ui.separator();
            setting_row(ui, t).children(|ui| {
                row_text(
                    ui,
                    t,
                    "屏幕读取",
                    "取色插件只读取光标附近的像素，不截图、不留存画面。",
                );
                ui.badge("按需").warning();
            });
            ui.separator();
            setting_row(ui, t).children(|ui| {
                row_text(
                    ui,
                    t,
                    "剪贴板",
                    "只在本机记录文本、文件与图片（最多 300 条），不上传。",
                );
                ui.badge("本地").success();
            });
            ui.separator();
            setting_row(ui, t).children(|ui| {
                row_text(
                    ui,
                    t,
                    "文件内容搜索",
                    "可选：通过 Windows Search 系统索引搜索文件内容。默认关闭；开启后输入 ?关键词 使用。",
                );
                let mut content = state.store.content_search;
                if ui.switch(&mut content, "").min_h(24).changed() {
                    state.store.set_content_search(content);
                    state.invalidate_search_cache();
                    ui.toast(if content {
                        "已开启内容搜索，可在搜索框输入 ?关键词"
                    } else {
                        "已关闭内容搜索"
                    })
                    .key("settings-toast");
                }
            });
        });

    section_header(
        ui,
        t,
        "本地数据",
        "设置、收藏与插件数据都保存在当前用户目录。",
    );
    let dir = store::data_dir();
    t.card(ui.column().w_fill().p(14).gap(10), t.radius)
        .children(|ui| {
            ui.text(
                dir.as_ref()
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "%APPDATA%\\rutools".to_string()),
            )
            .text_size(font_px(10.0))
            .text_color(t.text);
            ui.row().items_center().gap(8).children(|ui| {
                if ui.button("打开数据目录").outline().small().clicked() {
                    open_data_dir(ui);
                }
                if ui
                    .button("清除使用记录")
                    .danger()
                    .outline()
                    .small()
                    .clicked()
                {
                    state.clear_ask = true;
                }
                if ui
                    .button("清除剪贴板历史")
                    .danger()
                    .outline()
                    .small()
                    .clicked()
                {
                    state.launcher.clips.clear();
                    ui.toast("已清除剪贴板历史").key("settings-toast");
                }
                ui.spacer();
                ui.text(format!(
                    "收藏 {} · 最近 {}",
                    state.store.favorites.len(),
                    state.store.recent.len()
                ))
                .text_size(font_px(9.0))
                .text_color(t.muted);
            });
        });
}

// ── 工具与存储 ───────────────────────────────────────────────────────────

fn storage_page(ui: &mut Ui<'_>, state: &mut State, t: &Tokens) {
    let dir = store::data_dir();
    let state_file = store::state_file();
    let state_size = state_file
        .as_ref()
        .and_then(|path| fs::metadata(path).ok())
        .map(|meta| meta.len())
        .unwrap_or(0);
    let hosts = dir.as_ref().map(|d| d.join("hosts"));
    let schemes = hosts.as_ref().map(|d| count_ext(d, "hosts")).unwrap_or(0);
    let backups = hosts
        .as_ref()
        .map(|d| count_ext(&d.join("backups"), "bak"))
        .unwrap_or(0);
    let file_count = state.launcher.files.len();
    let file_building = state.launcher.files.building();
    let file_using_ev = state.launcher.files.using_everything();
    let ev_running = cached_everything_available();
    let file_elapsed = state.launcher.files.build_elapsed_ms();
    let file_updated = state.launcher.files.updated_at();
    let file_cache = state.launcher.files.cache_size_bytes();

    section_header(
        ui,
        t,
        "存储",
        "数据只在本机；状态文件随每次设置变更即时写入。",
    );
    t.card(ui.column().w_fill().px(14).py(2), t.radius)
        .children(|ui| {
            setting_row(ui, t).children(|ui| {
                row_text(ui, t, "状态文件", "state.tsv：收藏、最近使用、主题与开关。");
                ui.text(format_size(state_size))
                    .text_size(font_px(9.0))
                    .text_color(t.text);
            });
            ui.separator();
            setting_row(ui, t).children(|ui| {
                row_text(ui, t, "收藏与最近使用", "主页与收藏页读取的记录。");
                ui.text(format!(
                    "{} / {}",
                    state.store.favorites.len(),
                    state.store.recent.len()
                ))
                .text_size(font_px(9.0))
                .text_color(t.text);
            });
            ui.separator();
            setting_row(ui, t).children(|ui| {
                row_text(
                    ui,
                    t,
                    "Hosts 方案",
                    "hosts 目录里的方案与 backups 自动备份。",
                );
                ui.text(format!("{schemes} 套 · {backups} 份备份"))
                    .text_size(font_px(9.0))
                    .text_color(t.text);
            });
            ui.separator();
            setting_row(ui, t).children(|ui| {
                row_text(
                    ui,
                    t,
                    "文件索引",
                    "目录索引缓存在数据目录；重建期间旧索引仍可搜，文件变化会监听后增量刷新。",
                );
                let status_label = if file_using_ev {
                    if ev_running {
                        "Everything 优先".to_string()
                    } else {
                        "Everything 未运行".to_string()
                    }
                } else {
                    let suffix = if file_building { " · 重建中" } else { "" };
                    format!("{file_count} 项{suffix}")
                };
                ui.text(status_label)
                    .text_size(font_px(9.0))
                    .text_color(t.text);
                if ui
                    .button("立即重建")
                    .outline()
                    .small()
                    .disabled(file_using_ev && ev_running)
                    .clicked()
                {
                    if file_building {
                        ui.toast("文件索引正在重建").key("settings-file-index");
                    } else if file_using_ev && ev_running {
                        ui.toast("Everything 优先模式下无需重建本地索引")
                            .key("settings-file-index");
                    } else {
                        state.launcher.files.rebuild();
                        ui.request_repaint();
                        ui.toast("已开始重建文件索引").key("settings-file-index");
                    }
                }
            });
            let file_building = state.launcher.files.building();
            let file_progress = state.launcher.files.build_progress();
            let file_stats = state.launcher.files.build_stats();
            if file_using_ev {
                let line = if ev_running {
                    "当前通过 Everything IPC 实时查询，未加载本地常驻索引（零索引内存占用）。"
                } else {
                    "未检测到 Everything 运行，请启动 Everything 或取消勾选下方优先开关。"
                };
                ui.text(line).text_size(font_px(9.0)).text_color(t.muted);
            } else if file_building {
                ui.request_repaint_after(Duration::from_millis(100));
                ui.progress(file_progress.map(f64::from));
                let entries = file_stats.map_or(0, |stats| stats.entries);
                let skipped = file_stats.map_or(0, |stats| stats.skipped);
                let denied = file_stats.map_or(0, |stats| stats.denied);
                let pct = file_progress
                    .map(|p| format!("（{:.0}%）", p * 100.0))
                    .unwrap_or_default();
                ui.text(format!(
                    "建立中{pct}：{entries} 项 · 跳过 {skipped} 个目录（{denied} 个无权限）"
                ))
                .text_size(font_px(9.0))
                .text_color(t.muted);
            } else {
                let mut line = format!("缓存 {}", format_size(file_cache));
                if let Some(stats) = file_stats {
                    line.push_str(&format!(
                        " · 上次 {} 项，跳过 {} 个目录（{} 个无权限）",
                        stats.entries, stats.skipped, stats.denied
                    ));
                }
                if let Some(ms) = file_elapsed {
                    line.push_str(&format!(" · {:.1}s", ms as f32 / 1000.0));
                }
                if let Some(updated) = file_updated {
                    line.push_str(&format!(" · 更新于 {}", format_index_time(updated)));
                }
                ui.text(line).text_size(font_px(9.0)).text_color(t.muted);
            }
            ui.separator();
            file_search_settings(ui, state, t);
        });

    translate_settings(ui, state, t);

    section_header(ui, t, "应用", "本机构建。");
    t.card(ui.column().w_fill().px(14).py(2), t.radius)
        .children(|ui| {
            setting_row(ui, t).children(|ui| {
                row_text(ui, t, "版本", "rutools 启动器。");
                ui.text(env!("CARGO_PKG_VERSION"))
                    .text_size(font_px(9.0))
                    .text_color(t.text);
            });
            ui.separator();
            setting_row(ui, t).children(|ui| {
                row_text(ui, t, "界面框架", "CPU 渲染的 CPUI 立即模式 UI。");
                ui.text("CPUI 0.4.0")
                    .text_size(font_px(9.0))
                    .text_color(t.text);
            });
            ui.separator();
            setting_row(ui, t).children(|ui| {
                row_text(
                    ui,
                    t,
                    "数据目录",
                    dir.as_ref()
                        .map(|p| p.display().to_string())
                        .unwrap_or_default()
                        .as_str(),
                );
                if ui.button("打开").outline().small().clicked() {
                    open_data_dir(ui);
                }
            });
        });

    ui.row().items_center().gap(8).children(|ui| {
        if ui.button("恢复默认外观").outline().small().clicked() {
            state.switch_theme(theme::DEFAULT_THEME, ui);
            ui.toast("已恢复默认外观").key("settings-toast");
        }
        ui.text("会切回默认弥散光主题；收藏与其它设置保留。")
            .text_size(font_px(9.0))
            .text_color(t.muted);
    });
}

#[derive(Default)]
struct FileSettingsUi {
    extra_draft: Option<String>,
    excludes_draft: Option<String>,
    drives_cache: Option<(Instant, Vec<String>)>,
    everything_cache: Option<(Instant, bool)>,
}

thread_local! {
    static FILE_SETTINGS_UI: RefCell<FileSettingsUi> = RefCell::new(FileSettingsUi::default());
}

fn cached_everything_available() -> bool {
    FILE_SETTINGS_UI.with(|cell| {
        let mut local = cell.borrow_mut();
        if let Some((at, avail)) = local.everything_cache
            && at.elapsed() < Duration::from_secs(3)
        {
            return avail;
        }
        let avail = crate::search::finder::everything_available();
        local.everything_cache = Some((Instant::now(), avail));
        avail
    })
}

fn cached_drives() -> Vec<String> {
    FILE_SETTINGS_UI.with(|cell| {
        let mut local = cell.borrow_mut();
        if let Some((at, list)) = &local.drives_cache
            && at.elapsed() < Duration::from_secs(5)
        {
            return list.clone();
        }
        let list: Vec<String> = crate::search::finder::drive_roots()
            .iter()
            .map(|path| path.to_string_lossy().to_string())
            .collect();
        local.drives_cache = Some((Instant::now(), list.clone()));
        list
    })
}

fn parse_multiline_entries(text: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in text.lines() {
        let cleaned = line.trim().replace('\t', "");
        if !cleaned.is_empty() && !out.iter().any(|x| x == &cleaned) {
            out.push(cleaned);
        }
    }
    out
}

fn file_search_settings(ui: &mut Ui<'_>, state: &mut State, t: &Tokens) {
    let mut draft = state.store.file.clone();
    let drives = cached_drives();
    let saved_extra_list: Vec<String> = draft
        .scopes
        .iter()
        .filter(|s| !drives.iter().any(|d| d.eq_ignore_ascii_case(s)))
        .cloned()
        .collect();
    let (mut extra, mut excludes) = FILE_SETTINGS_UI.with(|cell| {
        let mut local = cell.borrow_mut();
        let extra = local
            .extra_draft
            .get_or_insert_with(|| saved_extra_list.join("\n"))
            .clone();
        let excludes = local
            .excludes_draft
            .get_or_insert_with(|| draft.excludes.join("\n"))
            .clone();
        (extra, excludes)
    });
    let mut apply_text_drafts = false;
    let mut reset_text_drafts = false;

    ui.column().w_fill().gap(6).children(|ui| {
        row_text(
            ui,
            t,
            "搜索范围",
            "勾选固定磁盘（可多选），或填写额外目录；留空为全部固定磁盘。",
        );
        if !drives.is_empty() {
            ui.row().w_fill().items_center().gap(12).children(|ui| {
                for drive in &drives {
                    let mut on = draft.scopes.is_empty()
                        || draft.scopes.iter().any(|s| s.eq_ignore_ascii_case(drive));
                    if ui.checkbox(&mut on, drive.as_str()).changed() {
                        let mut next = if draft.scopes.is_empty() {
                            drives.clone()
                        } else {
                            draft.scopes.clone()
                        };
                        if on {
                            if !next.iter().any(|s| s.eq_ignore_ascii_case(drive)) {
                                next.push(drive.clone());
                            }
                        } else {
                            next.retain(|s| !s.eq_ignore_ascii_case(drive));
                        }
                        if next.is_empty() {
                            ui.toast("至少保留一个搜索范围；点「全部磁盘」可恢复默认")
                                .key("settings-file-index");
                        } else {
                            draft.scopes = next;
                        }
                    }
                }
                ui.spacer();
                if ui.button("全部磁盘").outline().small().clicked() {
                    draft.scopes.clear();
                    extra.clear();
                }
            });
        }
        ui.text_input(&mut extra)
            .multiline(3)
            .w_fill()
            .placeholder("额外目录（每行一条，支持回车换行），例如 D:\\资料");
        ui.separator();
        row_text(
            ui,
            t,
            "排除规则",
            "每行一条 glob，匹配文件名或完整路径；例如 *.tmp、*\\cache\\*。AppData、node_modules、.git、.pnpm-store、.bun、target、dist、build、cache、site-packages、go\\pkg\\mod、$Recycle.Bin、System Volume Information、__pycache__、.cargo、.rustup、.gradle、.nuget 等系统与开发缓存目录已内置始终排除。",
        );
        ui.text_input(&mut excludes)
            .multiline(3)
            .w_fill()
            .placeholder("例如 *.tmp 或 *\\cache\\*（支持回车换行）");
        let parsed_extra = parse_multiline_entries(&extra);
        let parsed_excludes = parse_multiline_entries(&excludes);
        let text_dirty = parsed_extra != saved_extra_list || parsed_excludes != draft.excludes;
        ui.row().w_fill().items_center().gap(8).children(|ui| {
            let save_btn = ui.button("保存目录与排除规则").small().disabled(!text_dirty);
            let save_clicked = if text_dirty {
                save_btn.primary().clicked()
            } else {
                save_btn.outline().clicked()
            };
            if save_clicked {
                apply_text_drafts = true;
            }
            if text_dirty && ui.button("撤销修改").ghost().small().clicked() {
                reset_text_drafts = true;
            }
            if text_dirty {
                ui.text("有未保存的目录或排除规则")
                    .text_size(font_px(9.0))
                    .text_color(t.link);
            }
        });
        let mut hidden = draft.include_hidden;
        if ui
            .checkbox(
                &mut hidden,
                "包含隐藏文件和系统文件（默认否，切换后即时生效）",
            )
            .changed()
        {
            draft.include_hidden = hidden;
        }
        let mut hdd = draft.index_hard_drives;
        if ui
            .checkbox(
                &mut hdd,
                "同时索引机械硬盘（HDD，默认仅自动索引内置 SSD，开启后空闲时低优先级单线程扫描）",
            )
            .changed()
        {
            draft.index_hard_drives = hdd;
        }
        let mut prefer_ev = draft.prefer_everything;
        if ui
            .checkbox(
                &mut prefer_ev,
                "优先使用 Everything（检测到 Everything 运行时不常驻内置索引，可显著降低内存；即时生效）",
            )
            .changed()
        {
            draft.prefer_everything = prefer_ev;
        }
        let ev_running = cached_everything_available();
        let ev_hint = if ev_running {
            "Everything 检测：已运行"
        } else {
            "Everything 检测：未检测到运行（开启后将等待检测到时自动切换，此前回退内置索引）"
        };
        ui.text(ev_hint).text_size(font_px(9.0)).text_color(t.muted);
        ui.text("索引按卷保存为 .rfidx 并使用免提权 USN 日志增量追赶；范围、排除与 HDD 改动点上方「立即重建」后生效，隐藏与 Everything 优先开关即时生效。内容搜索开关在「隐私与权限」页。")
            .text_size(font_px(9.0))
            .text_color(t.muted);
    });
    if apply_text_drafts {
        let mut next: Vec<String> = if draft.scopes.is_empty() {
            drives.clone()
        } else {
            draft
                .scopes
                .iter()
                .filter(|s| drives.iter().any(|d| d.eq_ignore_ascii_case(s)))
                .cloned()
                .collect()
        };
        let extra_entries = parse_multiline_entries(&extra);
        for item in &extra_entries {
            if !next.iter().any(|s| s == item) {
                next.push(item.clone());
            }
        }
        if next.is_empty() || (extra_entries.is_empty() && next.len() == drives.len()) {
            draft.scopes.clear();
        } else {
            draft.scopes = next;
        }
        draft.excludes = parse_multiline_entries(&excludes);
        extra = extra_entries.join("\n");
        excludes = draft.excludes.join("\n");
    } else if reset_text_drafts {
        extra = saved_extra_list.join("\n");
        excludes = draft.excludes.join("\n");
    }
    FILE_SETTINGS_UI.with(|cell| {
        let mut local = cell.borrow_mut();
        local.extra_draft = Some(extra);
        local.excludes_draft = Some(excludes);
    });
    if draft != state.store.file {
        let ev_toggled = draft.prefer_everything != state.store.file.prefer_everything;
        let ev_on = draft.prefer_everything;
        let needs_rebuild = !state.launcher.files.using_everything()
            && (draft.scopes != state.store.file.scopes
                || draft.excludes != state.store.file.excludes
                || draft.index_hard_drives != state.store.file.index_hard_drives);
        state.launcher.files.set_scan_settings(draft.clone());
        state.store.set_file_settings(draft);
        state.invalidate_search_cache();
        let msg = if ev_toggled {
            if ev_on {
                if state.launcher.files.using_everything() {
                    "已切换至 Everything 优先模式并释放内置索引"
                } else {
                    "已开启 Everything 优先模式（未检测到 Everything，暂用内置索引）"
                }
            } else {
                "已关闭 Everything 优先模式，正在恢复内置文件索引"
            }
        } else if needs_rebuild {
            "已保存文件搜索设置，点「立即重建」后生效"
        } else {
            "已保存文件搜索设置并即时生效"
        };
        ui.toast(msg).key("settings-file-index");
    }
}

#[derive(Default)]
struct TranslateSettingsUi {
    key_inputs: HashMap<&'static str, String>,
    key_present: HashMap<&'static str, (Instant, bool)>,
    deepl_url_draft: Option<String>,
    openai_url_draft: Option<String>,
    openai_model_draft: Option<String>,
    tests: HashMap<&'static str, Receiver<Result<u64, String>>>,
    test_results: HashMap<&'static str, Result<u64, String>>,
}

thread_local! {
    static TRANSLATE_UI: RefCell<TranslateSettingsUi> = RefCell::new(TranslateSettingsUi::default());
}

fn cached_has_key(provider_id: &'static str) -> bool {
    TRANSLATE_UI.with(|cell| {
        let mut local = cell.borrow_mut();
        if let Some((at, present)) = local.key_present.get(provider_id)
            && at.elapsed() < Duration::from_secs(2)
        {
            return *present;
        }
        let present = translate::secret::has_key(provider_id);
        local
            .key_present
            .insert(provider_id, (Instant::now(), present));
        present
    })
}

fn translate_settings(ui: &mut Ui<'_>, state: &mut State, t: &Tokens) {
    section_header(
        ui,
        t,
        "翻译",
        "翻译默认使用多个无 key 源，按 priority 从高到低自动尝试；API key 可选，用 Windows DPAPI 加密保存。",
    );

    // 轮询后台连接测试结果。
    let mut still_testing = false;
    TRANSLATE_UI.with(|cell| {
        let mut local = cell.borrow_mut();
        let mut done: Vec<(&'static str, Result<u64, String>)> = Vec::new();
        for (&id, rx) in &local.tests {
            match rx.try_recv() {
                Ok(res) => done.push((id, res)),
                Err(TryRecvError::Empty) => still_testing = true,
                Err(TryRecvError::Disconnected) => {
                    done.push((id, Err("测试线程意外退出".to_string())));
                }
            }
        }
        for (id, res) in done {
            local.tests.remove(id);
            local.test_results.insert(id, res);
        }
    });
    if still_testing {
        ui.request_repaint_after(Duration::from_millis(80));
    }

    let ordered = translate::ordered_all_providers(translate::providers(), &state.store.translate);
    let mut draft = state.store.translate.clone();
    let mut swap_req: Option<(usize, usize)> = None;
    let mut reset_order = false;

    t.card(ui.column().w_fill().px(14).py(6).gap(6), t.radius)
        .children(|ui| {
            for (idx, &(spec, prio)) in ordered.iter().enumerate() {
                if idx > 0 {
                    ui.separator();
                }
                let mut enabled = !draft.disabled.iter().any(|id| id == spec.id);
                let has_key = !spec.needs_key || cached_has_key(spec.id);
                let (testing, last_test) = TRANSLATE_UI.with(|cell| {
                    let local = cell.borrow();
                    (
                        local.tests.contains_key(spec.id),
                        local.test_results.get(spec.id).cloned(),
                    )
                });
                ui.column().w_fill().gap(4).py(4).children(|ui| {
                    ui.row().w_fill().items_center().gap(8).children(|ui| {
                        ui.text(spec.name)
                            .text_size(font_px(10.0))
                            .font_weight(t.title_weight())
                            .text_color(t.text);
                        ui.badge(if spec.needs_key {
                            "需 API key"
                        } else {
                            "无 key"
                        });
                        ui.text(format!("priority {prio}"))
                            .text_size(font_px(9.0))
                            .text_color(t.muted);
                        ui.spacer();
                        if ui.checkbox(&mut enabled, "启用").changed() {
                            if enabled {
                                draft.disabled.retain(|id| id != spec.id);
                            } else if !draft.disabled.iter().any(|id| id == spec.id) {
                                draft.disabled.push(spec.id.to_string());
                            }
                        }
                        if ui
                            .button("↑")
                            .outline()
                            .small()
                            .disabled(idx == 0)
                            .clicked()
                        {
                            swap_req = Some((idx, idx - 1));
                        }
                        if ui
                            .button("↓")
                            .outline()
                            .small()
                            .disabled(idx + 1 >= ordered.len())
                            .clicked()
                        {
                            swap_req = Some((idx, idx + 1));
                        }
                        if ui
                            .button(if testing {
                                "测试中…"
                            } else {
                                "测试连接"
                            })
                            .outline()
                            .small()
                            .disabled(testing || (spec.needs_key && !has_key))
                            .clicked()
                        {
                            let snapshot = draft.clone();
                            let (tx, rx) = channel();
                            std::thread::spawn(move || {
                                let res = translate::providers::test_provider(spec, &snapshot);
                                let _ = tx.send(res);
                            });
                            TRANSLATE_UI.with(|cell| {
                                let mut local = cell.borrow_mut();
                                local.tests.insert(spec.id, rx);
                                local.test_results.remove(spec.id);
                            });
                            ui.request_repaint();
                        }
                    });
                    if let Some(res) = last_test {
                        let (msg, color) = match res {
                            Ok(ms) => (format!("通过 · {ms} ms"), t.link),
                            Err(err) => (format!("失败：{err}"), t.danger),
                        };
                        ui.text(msg).text_size(font_px(9.0)).text_color(color);
                    }
                    if spec.id == "mymemory" {
                        ui.text("MyMemory 的提交内容会进入其翻译记忆，不要发敏感文本。")
                            .text_size(font_px(9.0))
                            .text_color(t.muted);
                    }
                    if spec.needs_key {
                        ui.text(if has_key {
                            "状态：已保存（DPAPI 加密）"
                        } else {
                            "状态：未配置 API Key（不参与自动选源）"
                        })
                        .text_size(font_px(9.0))
                        .text_color(t.muted);

                        let (mut key_input, mut deepl_url, mut openai_url, mut openai_model) =
                            TRANSLATE_UI.with(|cell| {
                                let mut local = cell.borrow_mut();
                                let key_val = local.key_inputs.entry(spec.id).or_default().clone();
                                let deepl_val = local
                                    .deepl_url_draft
                                    .get_or_insert_with(|| draft.deepl_url.clone())
                                    .clone();
                                let oai_url = local
                                    .openai_url_draft
                                    .get_or_insert_with(|| draft.openai_url.clone())
                                    .clone();
                                let oai_model = local
                                    .openai_model_draft
                                    .get_or_insert_with(|| draft.openai_model.clone())
                                    .clone();
                                (key_val, deepl_val, oai_url, oai_model)
                            });
                        let mut save_key = false;
                        let mut clear_key = false;
                        let key_placeholder = if spec.id == "openai-compat" {
                            "输入 API Key（不回显；本地免密端点可填任意占位符）"
                        } else {
                            "输入新的 API Key（不回显已存密钥）"
                        };
                        ui.row().w_fill().items_center().gap(6).children(|ui| {
                            ui.text_input(&mut key_input)
                                .password()
                                .w_fill()
                                .placeholder(key_placeholder);
                            if ui.button("保存").primary().small().clicked() {
                                save_key = true;
                            }
                            if ui
                                .button("清除")
                                .outline()
                                .small()
                                .disabled(!has_key)
                                .clicked()
                            {
                                clear_key = true;
                            }
                        });
                        let mut save_deepl_url = false;
                        if spec.id == "deepl" {
                            ui.row().w_fill().items_center().gap(6).children(|ui| {
                                ui.text_input(&mut deepl_url)
                                    .w_fill()
                                    .placeholder(translate::DEFAULT_DEEPL_URL);
                                if ui.button("保存端点").outline().small().clicked() {
                                    save_deepl_url = true;
                                }
                            });
                        }
                        let mut save_openai_cfg = false;
                        if spec.id == "openai-compat" {
                            ui.row().w_fill().items_center().gap(6).children(|ui| {
                                ui.text_input(&mut openai_url)
                                    .w_fill()
                                    .placeholder(
                                        "https://api.openai.com/v1/chat/completions（支持 Base URL）",
                                    );
                            });
                            ui.row().w_fill().items_center().gap(6).children(|ui| {
                                ui.text_input(&mut openai_model)
                                    .w_fill()
                                    .placeholder("模型名，例如 gpt-4o-mini / deepseek-chat");
                                if ui.button("保存配置").outline().small().clicked() {
                                    save_openai_cfg = true;
                                }
                            });
                        }
                        if save_key {
                            match translate::secret::save_key(spec.id, &key_input) {
                                Ok(()) => {
                                    key_input.clear();
                                    TRANSLATE_UI.with(|cell| {
                                        let mut local = cell.borrow_mut();
                                        local.test_results.remove(spec.id);
                                        local
                                            .key_present
                                            .insert(spec.id, (Instant::now(), true));
                                    });
                                    ui.toast("已加密保存 API Key").key("settings-translate");
                                }
                                Err(err) => {
                                    ui.toast(err).key("settings-translate");
                                }
                            }
                        }
                        if clear_key {
                            match translate::secret::clear_key(spec.id) {
                                Ok(()) => {
                                    TRANSLATE_UI.with(|cell| {
                                        let mut local = cell.borrow_mut();
                                        local.test_results.remove(spec.id);
                                        local
                                            .key_present
                                            .insert(spec.id, (Instant::now(), false));
                                    });
                                    ui.toast("已清除 API Key").key("settings-translate");
                                }
                                Err(err) => {
                                    ui.toast(err).key("settings-translate");
                                }
                            }
                        }
                        if save_deepl_url {
                            let trimmed = deepl_url.trim();
                            if trimmed.is_empty()
                                || translate::providers::validate_endpoint_url(trimmed).is_ok()
                            {
                                draft.deepl_url = trimmed.to_string();
                                deepl_url = draft.deepl_url.clone();
                                TRANSLATE_UI.with(|cell| {
                                    cell.borrow_mut().test_results.remove(spec.id);
                                });
                                ui.toast("已保存 DeepL 端点").key("settings-translate");
                            } else {
                                ui.toast("远程端点需使用 https://，仅本机（localhost / 127.0.0.1）允许 http://")
                                    .key("settings-translate");
                            }
                        }
                        if save_openai_cfg {
                            let trimmed_url = openai_url.trim();
                            let trimmed_model = openai_model.trim();
                            if trimmed_url.is_empty()
                                || translate::providers::validate_endpoint_url(trimmed_url).is_ok()
                            {
                                draft.openai_url = trimmed_url.to_string();
                                draft.openai_model = trimmed_model.to_string();
                                openai_url = draft.openai_url.clone();
                                openai_model = draft.openai_model.clone();
                                TRANSLATE_UI.with(|cell| {
                                    cell.borrow_mut().test_results.remove(spec.id);
                                });
                                ui.toast("已保存 OpenAI 兼容端点与模型")
                                    .key("settings-translate");
                            } else {
                                ui.toast("远程端点需使用 https://，仅本机（localhost / 127.0.0.1）允许 http://")
                                    .key("settings-translate");
                            }
                        }
                        TRANSLATE_UI.with(|cell| {
                            let mut local = cell.borrow_mut();
                            local.key_inputs.insert(spec.id, key_input);
                            local.deepl_url_draft = Some(deepl_url);
                            local.openai_url_draft = Some(openai_url);
                            local.openai_model_draft = Some(openai_model);
                        });
                    }
                });
            }
            ui.separator();
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                if ui.button("恢复默认顺序").outline().small().clicked() {
                    reset_order = true;
                }
                ui.text(
                    "数值越大越优先；默认 Edge 100 → Google 90 → MyMemory 80 → DeepL 60 → OpenAI 兼容 LLM 50。",
                )
                    .text_size(font_px(9.0))
                    .text_color(t.muted);
            });
        });

    if let Some((a, b)) = swap_req {
        let mut entries: Vec<(String, i32)> = ordered
            .iter()
            .map(|(spec, prio)| (spec.id.to_string(), *prio))
            .collect();
        if entries[a].1 == entries[b].1 {
            for (i, (_, prio)) in entries.iter_mut().enumerate() {
                *prio = 100 - (i as i32) * 10;
            }
        }
        let tmp = entries[a].1;
        entries[a].1 = entries[b].1;
        entries[b].1 = tmp;
        draft.priorities = entries;
    }
    if reset_order {
        draft.priorities.clear();
        ui.toast("已恢复默认翻译源顺序").key("settings-translate");
    }
    if draft != state.store.translate {
        state.store.set_translate_settings(draft);
    }
}

// ── 更新 ─────────────────────────────────────────────────────────────────

fn update_page(ui: &mut Ui<'_>, state: &mut State, t: &Tokens) {
    use crate::updater::state::UpdatePhase;
    use crate::updater::{self, transport};

    let status = state.updater.status();
    let version = env!("CARGO_PKG_VERSION");
    let build_label = if cfg!(debug_assertions) {
        "调试构建"
    } else if version.contains('-') {
        "测试版"
    } else {
        "稳定版"
    };

    section_header(
        ui,
        t,
        "版本与状态",
        "从 GitHub Releases 获取新版本，经 Ed25519 + SHA-256 严格验签后原地替换并重启。",
    );
    t.card(ui.column().w_fill().p(14).gap(10), t.radius)
        .children(|ui| {
            ui.row()
                .w_fill()
                .items_center()
                .justify_between()
                .gap(10)
                .children(|ui| {
                    ui.row().items_center().gap(8).children(|ui| {
                        ui.text(format!("rutools v{version}"))
                            .text_size(font_px(13.0))
                            .font_weight(t.title_weight())
                            .text_color(t.text);
                        ui.badge(build_label);
                    });
                    match status.state {
                        UpdatePhase::Disabled => ui.badge("未启用"),
                        UpdatePhase::Idle => ui.badge("待检查"),
                        UpdatePhase::Checking => ui.badge("检查中…"),
                        UpdatePhase::UpToDate => ui.badge("已是最新").success(),
                        UpdatePhase::Downloading => ui.badge("下载中…"),
                        UpdatePhase::Ready => ui.badge("可安装").success(),
                        UpdatePhase::Installing => ui.badge("安装中…"),
                        UpdatePhase::Error => ui.badge("检查失败").danger(),
                    };
                });

            let summary = match status.state {
                UpdatePhase::Disabled => status
                    .error
                    .clone()
                    .unwrap_or_else(|| "当前构建已禁用更新检查".to_string()),
                UpdatePhase::Idle => "尚未检查更新，可点击下方按钮立即检查。".to_string(),
                UpdatePhase::Checking => "正在查询最新更新清单…".to_string(),
                UpdatePhase::UpToDate => {
                    let src = status
                        .source
                        .as_deref()
                        .map(|s| format!("（来源：{s}）"))
                        .unwrap_or_default();
                    format!("当前 v{version} 已是最新版本{src}。")
                }
                UpdatePhase::Downloading => {
                    let target = status.version.as_deref().unwrap_or("新版本");
                    format!("正在后台下载 v{target}…")
                }
                UpdatePhase::Ready => {
                    let target = status.version.as_deref().unwrap_or("新版本");
                    let src = status
                        .source
                        .as_deref()
                        .map(|s| format!(" · 来源：{s}"))
                        .unwrap_or_default();
                    format!("v{target} 已下载并通过 Ed25519 + SHA-256 校验{src}。")
                }
                UpdatePhase::Installing => "正在校验缓存并启动更新助手…".to_string(),
                UpdatePhase::Error => status
                    .error
                    .clone()
                    .unwrap_or_else(|| "更新检查失败".to_string()),
            };
            ui.text(summary).text_size(font_px(9.5)).text_color(
                if status.state == UpdatePhase::Error {
                    t.danger
                } else {
                    t.muted
                },
            );

            if status.state == UpdatePhase::Downloading {
                let ratio = match status.total {
                    Some(total) if total > 0 => {
                        Some((status.received as f64 / total as f64).clamp(0.0, 1.0))
                    }
                    _ => None,
                };
                let progress_text = match (status.total, ratio) {
                    (Some(total), Some(r)) if total > 0 => format!(
                        "{} / {} ({:.0}%)",
                        updater::format_bytes(status.received),
                        updater::format_bytes(total),
                        r * 100.0
                    ),
                    _ => format!("已下载 {}", updater::format_bytes(status.received)),
                };
                ui.column().w_fill().gap(4).children(|ui| {
                    ui.progress(ratio).w_fill();
                    ui.text(progress_text)
                        .text_size(font_px(9.0))
                        .text_color(t.muted);
                });
            }

            if let Some(checked_at) = status.checked_at {
                ui.text(format!("上次检查：{}", format_index_time(checked_at)))
                    .text_size(font_px(9.0))
                    .text_color(t.muted);
            }

            ui.row().w_fill().items_center().gap(8).children(|ui| {
                let check_busy = matches!(
                    status.state,
                    UpdatePhase::Checking
                        | UpdatePhase::Downloading
                        | UpdatePhase::Installing
                        | UpdatePhase::Disabled
                );
                if ui
                    .button("立即检查更新")
                    .outline()
                    .small()
                    .disabled(check_busy)
                    .clicked()
                {
                    state.trigger_manual_update_check(false);
                    ui.request_repaint();
                }
                if status.state == UpdatePhase::Ready {
                    if ui.button("查看更新内容").outline().small().clicked() {
                        state.update_dialog = Some(super::update_dialog::DialogMode::Available);
                        ui.request_repaint();
                    }
                    if ui.button("重启并更新").primary().small().clicked() {
                        state.request_install_update(ui);
                    }
                }
                ui.spacer();
                if ui.button("打开 Releases ↗").ghost().small().clicked()
                    && let Err(e) = updater::open_releases_page()
                {
                    ui.toast(format!("打开网页失败：{e}")).key("settings-toast");
                }
            });
        });

    section_header(ui, t, "更新偏好", "控制后台检查频率、更新通道与升级说明。");
    let mut draft = state.store.update.clone();
    t.card(ui.column().w_fill().px(14).py(2), t.radius)
        .children(|ui| {
            setting_row(ui, t).children(|ui| {
                row_text(
                    ui,
                    t,
                    "自动检查更新",
                    "启动 1 分钟后检查一次，此后每 24 小时检查；失败后 6 小时重试。",
                );
                if ui.switch(&mut draft.auto_check, "").min_h(24).changed() {
                    ui.toast(if draft.auto_check {
                        "已开启自动检查更新"
                    } else {
                        "已关闭自动检查更新"
                    })
                    .key("settings-toast");
                }
            });
            ui.separator();

            setting_row(ui, t).children(|ui| {
                row_text(
                    ui,
                    t,
                    "更新后显示更新内容",
                    "完成更新后首次打开窗口时弹窗展示新版本变更记录。",
                );
                let _ = ui.switch(&mut draft.show_post_update_notes, "").min_h(24);
            });
            ui.separator();

            let mut channel_idx = if draft.channel == store::UPDATE_CHANNEL_BETA {
                1
            } else {
                0
            };
            setting_row(ui, t).children(|ui| {
                row_text(
                    ui,
                    t,
                    "更新通道",
                    "稳定版仅接收正式发布；测试版同时接收预发布版本（如 0.2.0-beta.1）。",
                );
                if ui.segmented(&mut channel_idx).small().children(|group| {
                    group.item(0, "稳定版");
                    group.item(1, "测试版");
                }) {
                    draft.channel = if channel_idx == 1 {
                        store::UPDATE_CHANNEL_BETA.to_string()
                    } else {
                        store::UPDATE_CHANNEL_STABLE.to_string()
                    };
                    ui.toast(if channel_idx == 1 {
                        "已切换到测试版通道"
                    } else {
                        "已切换到稳定版通道"
                    })
                    .key("settings-toast");
                }
            });
        });

    section_header(
        ui,
        t,
        "下载线路与加速代理",
        "第三方加速代理可获知本机 IP 与请求文件；所有更新包均经 Ed25519 + SHA-256 严格验签。",
    );
    t.card(ui.column().w_fill().p(14).gap(10), t.radius)
        .children(|ui| {
            let mut route_idx = match draft.route.as_str() {
                store::UPDATE_ROUTE_DIRECT => 1,
                store::UPDATE_ROUTE_PROXY => 2,
                _ => 0,
            };
            ui.row()
                .w_fill()
                .items_center()
                .justify_between()
                .gap(12)
                .children(|ui| {
                    row_text(
                        ui,
                        t,
                        "下载线路",
                        "自动模式依次尝试 GitHub 直连、当前加速代理与内置备用代理。",
                    );
                    if ui.segmented(&mut route_idx).small().children(|group| {
                        group.item(0, "自动");
                        group.item(1, "仅 GitHub");
                        group.item(2, "仅代理");
                    }) {
                        draft.route = match route_idx {
                            1 => store::UPDATE_ROUTE_DIRECT.to_string(),
                            2 => store::UPDATE_ROUTE_PROXY.to_string(),
                            _ => store::UPDATE_ROUTE_AUTO.to_string(),
                        };
                    }
                });

            ui.separator();

            let mut proxy_input = UPDATE_PROXY_DRAFT.with(|cell| {
                cell.borrow_mut()
                    .get_or_insert_with(|| draft.proxy.clone())
                    .clone()
            });
            ui.column().w_fill().gap(6).children(|ui| {
                row_text(
                    ui,
                    t,
                    "加速代理前缀",
                    "须为 https:// 地址，不含查询参数或锚点；点击预设可快速填入。",
                );
                ui.row().w_fill().items_center().gap(6).children(|ui| {
                    for preset in transport::PROXY_PRESETS {
                        let label = preset.trim_start_matches("https://").trim_end_matches('/');
                        let active = draft.proxy.eq_ignore_ascii_case(preset);
                        let btn = if active {
                            ui.button(label).primary().small()
                        } else {
                            ui.button(label).outline().small()
                        };
                        if btn.clicked() {
                            draft.proxy = preset.to_string();
                            proxy_input = preset.to_string();
                            ui.toast(format!("已切换加速代理为 {label}"))
                                .key("settings-toast");
                        }
                    }
                });
                ui.row().w_fill().items_center().gap(6).children(|ui| {
                    ui.text_input(&mut proxy_input)
                        .w_fill()
                        .placeholder(store::DEFAULT_UPDATE_PROXY);
                    if ui.button("保存代理").outline().small().clicked() {
                        match transport::normalize_proxy(&proxy_input) {
                            Ok(normalized) => {
                                draft.proxy = normalized.clone();
                                proxy_input = normalized;
                                ui.toast("已保存加速代理设置").key("settings-toast");
                            }
                            Err(err) => {
                                ui.toast(err).key("settings-toast");
                            }
                        }
                    }
                });
            });
            UPDATE_PROXY_DRAFT.with(|cell| {
                *cell.borrow_mut() = Some(proxy_input);
            });
        });

    if draft != state.store.update {
        state.store.set_update_settings(draft.clone());
        state.updater.apply_settings(draft);
    }
}

thread_local! {
    static UPDATE_PROXY_DRAFT: RefCell<Option<String>> = const { RefCell::new(None) };
}

// ── 通用小组件 ───────────────────────────────────────────────────────────

fn section_header(ui: &mut Ui<'_>, t: &Tokens, title: &str, desc: &str) {
    ui.row().items_center().gap(7).children(|ui| {
        ui.row().size(3, 12).rounded(1.5).bg(t.accent);
        ui.text(title)
            .text_size(font_px(11.0))
            .font_weight(t.title_weight())
            .letter_spacing(t.title_tracking())
            .text_color(t.text);
    });
    if !desc.is_empty() {
        ui.text(desc).text_size(font_px(9.0)).text_color(t.muted);
    }
}

fn setting_row<'u, 'a>(ui: &'u mut Ui<'a>, _t: &Tokens) -> Container<'u, 'a> {
    ui.row().w_fill().items_center().gap(14).py(8)
}

fn row_text(ui: &mut Ui<'_>, t: &Tokens, title: &str, desc: &str) {
    ui.column().w_fill().gap(1).children(|ui| {
        ui.text(title).text_size(font_px(10.0)).text_color(t.text);
        if !desc.is_empty() {
            ui.text(desc).text_size(font_px(9.0)).text_color(t.muted);
        }
    });
}

fn keycap(ui: &mut Ui<'_>, t: &Tokens, key: &str) {
    let cap = ui.row().px(6).py(2).rounded(5.0).bg(if t.dark {
        cpui::Color::hex(0xFFFFFF).alpha(0.08)
    } else {
        t.surface
    });
    let cap = if t.dark { cap.border(1.0, t.line) } else { cap };
    cap.children(|ui| {
        ui.text(key).text_size(font_px(9.0)).text_color(t.text);
    });
}

/// 把 `Ctrl+Shift+Space` 这类组合拆成独立键帽；设置页与录制覆盖层共用。
pub(crate) fn keycap_combo(ui: &mut Ui<'_>, t: &Tokens, combo: &str) {
    ui.row().items_center().gap(4).children(|ui| {
        for key in combo.split(['+', ' ']).filter(|key| !key.is_empty()) {
            keycap(ui, t, key);
        }
    });
}

// ── 文件工具 ─────────────────────────────────────────────────────────────

fn count_ext(dir: &Path, ext: &str) -> usize {
    fs::read_dir(dir)
        .map(|entries| {
            entries
                .flatten()
                .filter(|entry| {
                    entry
                        .path()
                        .extension()
                        .and_then(|x| x.to_str())
                        .is_some_and(|x| x == ext)
                })
                .count()
        })
        .unwrap_or(0)
}

fn format_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f32 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f32 / (1024.0 * 1024.0))
    }
}

fn format_index_time(epoch: u64) -> String {
    let time = std::time::UNIX_EPOCH + std::time::Duration::from_secs(epoch);
    let dt: chrono::DateTime<chrono::Local> = time.into();
    dt.format("%m-%d %H:%M").to_string()
}

/// 打开 `%APPDATA%\rutools`：设置页「工具与存储」与关于页共用。
pub(crate) fn open_data_dir(ui: &mut Ui<'_>) {
    let Some(dir) = store::data_dir() else {
        ui.toast("找不到 %APPDATA%，无法打开数据目录")
            .key("settings-toast");
        return;
    };
    let _ = fs::create_dir_all(&dir);
    match open_path(&dir) {
        Ok(()) => {}
        Err(e) => {
            ui.toast(format!("打开数据目录失败：{e}"))
                .key("settings-toast");
        }
    }
}

fn open_path(path: &Path) -> Result<(), String> {
    open_target(path.as_os_str())
}

/// 用系统默认程序打开一个文件、目录或 URL（ShellExecuteW 的 `open` 动作）。
///
/// 设置页「打开数据目录」与关于页「项目仓库」共用这一条系统调用。
pub(crate) fn open_target(target: &std::ffi::OsStr) -> Result<(), String> {
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ShellExecuteW(
            hwnd: isize,
            operation: *const u16,
            file: *const u16,
            parameters: *const u16,
            directory: *const u16,
            show: i32,
        ) -> isize;
    }

    fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    let verb: Vec<u16> = "open\0".encode_utf16().collect();
    let file = wide(target);
    // SAFETY: verb 与 file 均为以 NUL 结尾的本地 UTF-16 缓冲，在调用期间有效，其余指针参数传空。
    let result = unsafe {
        ShellExecuteW(
            0,
            verb.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
        )
    };
    if result > 32 {
        Ok(())
    } else {
        Err(format!("ShellExecuteW 返回 {result}"))
    }
}
