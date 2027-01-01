//! 快捷启动页面：拖入或选择应用快捷方式 / 可执行文件 / 文件夹，一键启动。

use std::path::{Path, PathBuf};

use cpui::{Bitmap, CursorIcon, FileDialog, FileDialogOutcome, Response, Ui};

use super::icons;
use super::{State, items};
use crate::platform;
use crate::plugins::PLUGINS;
use crate::search::apps::Target as AppTarget;
use crate::store::{self, QuickLaunchEntry};
use crate::theme::{Tokens, font_px};

const DIALOG_KEY: &str = "quick-launch-add";
const TOAST_KEY: &str = "quick-launch-toast";

impl State {
    /// 把一批文件路径加入快捷启动并给出提示。
    pub(super) fn add_quick_launch_paths(&mut self, paths: &[PathBuf], ui: &mut Ui<'_>) {
        let mut entries = Vec::with_capacity(paths.len());
        for path in paths {
            let text = path.to_string_lossy().trim().to_string();
            if text.is_empty() {
                continue;
            }
            entries.push(QuickLaunchEntry {
                name: store::default_quick_name(path),
                path: text,
            });
        }
        self.add_quick_launch_entries(entries, ui);
    }

    /// 把一批条目加入快捷启动并给出提示。
    pub(super) fn add_quick_launch_entries(
        &mut self,
        entries: Vec<QuickLaunchEntry>,
        ui: &mut Ui<'_>,
    ) {
        let total = entries.len();
        if total == 0 {
            return;
        }
        let added = self.store.add_quick_launch(entries);
        let skipped = total.saturating_sub(added);
        let msg = if added == 0 {
            if total == 1 {
                "该条目已在快捷启动中".to_string()
            } else {
                format!("{total} 个条目均已在快捷启动中")
            }
        } else if skipped == 0 {
            format!("已添加 {added} 个快捷启动")
        } else {
            format!("已添加 {added} 个快捷启动，跳过 {skipped} 个重复项")
        };
        ui.toast(msg).key(TOAST_KEY);
        ui.request_repaint();
    }

    /// 把单个条目加入快捷启动并给出提示。
    pub(super) fn add_quick_launch_entry(&mut self, entry: QuickLaunchEntry, ui: &mut Ui<'_>) {
        self.add_quick_launch_entries(vec![entry], ui);
    }

    /// 把一个内置应用/插件加入快捷启动并给出提示。
    pub(super) fn add_quick_launch_plugin(&mut self, plugin_index: usize, ui: &mut Ui<'_>) -> bool {
        let Some(plugin) = PLUGINS.get(plugin_index) else {
            let msg = "未找到对应的内置应用".to_string();
            self.last_launch = Some(msg.clone());
            ui.toast(msg).key(TOAST_KEY);
            ui.request_repaint();
            return false;
        };
        let entry = QuickLaunchEntry {
            name: plugin.title.to_string(),
            path: store::quick_plugin_path(plugin.id),
        };
        let added = self.store.add_quick_launch([entry]);
        let msg = if added == 0 {
            format!("「{}」已在快捷启动中", plugin.title)
        } else {
            format!("已将「{}」添加到快捷启动", plugin.title)
        };
        self.last_launch = Some(msg.clone());
        ui.toast(msg).key(TOAST_KEY);
        ui.request_repaint();
        true
    }

    /// 读取并缓存快捷启动条目的系统图标，避免每帧调用 SHGetFileInfoW。
    pub(super) fn quick_launch_icon(&mut self, entry: &QuickLaunchEntry) -> Option<Bitmap> {
        let path = &entry.path;
        if store::quick_plugin_id(path).is_some() {
            return None;
        }
        let key = path.to_ascii_lowercase();
        if let Some(cached) = self.quick_icons.get(&key) {
            return cached.clone();
        }
        let bitmap = if let Some(aumid) = store::quick_app_id(path) {
            // 商店应用复用应用索引里已补齐的图标，缺失时按显示名枚举一次 AppsFolder。
            let from_index = self
                .launcher
                .apps
                .apps
                .iter()
                .find(|app| matches!(&app.target, AppTarget::ShellParse(id) if id == aumid))
                .and_then(|app| app.icon.clone());
            from_index.or_else(|| {
                platform::apps_folder_icons(40, |name| name.eq_ignore_ascii_case(&entry.name))
                    .into_iter()
                    .next()
                    .and_then(|(_, (w, h, rgba))| Bitmap::from_rgba(w, h, rgba))
            })
        } else {
            platform::file_icon(Path::new(path).as_os_str(), 40)
                .and_then(|(w, h, rgba)| Bitmap::from_rgba(w, h, rgba))
        };
        self.quick_icons.insert(key, bitmap.clone());
        bitmap
    }

    pub(super) fn quick_launch_ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        let count = self.store.quick_launch.len();
        let hovering = ui.files_hovering();
        let mut open_picker = false;

        ui.row()
            .w_fill()
            .items_center()
            .justify_between()
            .children(|ui| {
                ui.row().items_center().gap(8).children(|ui| {
                    ui.text("快捷启动")
                        .text_size(font_px(13.0))
                        .font_weight(t.title_weight())
                        .letter_spacing(t.title_tracking())
                        .text_color(t.text);
                    if count > 0 {
                        ui.text(format!("{count} 项"))
                            .text_size(font_px(10.0))
                            .text_color(t.muted);
                    }
                });
                if ui.button("添加…").outline().small().clicked() {
                    open_picker = true;
                }
            });

        if count == 0 {
            let zone = t
                .card(
                    ui.column()
                        .w_fill()
                        .h_fill()
                        .justify_center()
                        .items_center()
                        .gap(10)
                        .p(24),
                    t.radius,
                )
                .border(1.5, if hovering { t.primary } else { t.line })
                .border_dashed();
            let zone = if hovering { zone.bg(t.selected) } else { zone };
            zone.children(|ui| {
                ui.row()
                    .size(44, 44)
                    .rounded(t.radius_md)
                    .bg(if hovering {
                        t.primary.alpha(0.18)
                    } else {
                        t.icon_plugin_bg
                    })
                    .justify_center()
                    .items_center()
                    .children(|ui| {
                        ui.text("▸")
                            .text_size(font_px(18.0))
                            .text_color(if hovering {
                                t.primary
                            } else {
                                t.icon_plugin_fg
                            });
                    });
                ui.text(if hovering {
                    "松开鼠标添加到快捷启动"
                } else {
                    "拖入应用快捷方式到这里"
                })
                .text_size(font_px(13.0))
                .font_weight(t.title_weight())
                .letter_spacing(t.title_tracking())
                .text_color(if hovering { t.primary } else { t.text });
                ui.text("支持拖入 .lnk / .exe / .url / 文件夹，或右键内置应用添加到快捷启动")
                    .text_size(font_px(10.0))
                    .text_color(t.muted);
                if ui.button("选择文件…").outline().small().clicked() {
                    open_picker = true;
                }
            });
        } else {
            if hovering {
                ui.row()
                    .w_fill()
                    .justify_center()
                    .items_center()
                    .py(10)
                    .px(12)
                    .rounded(t.radius_md)
                    .bg(t.selected)
                    .border(1.5, t.primary)
                    .border_dashed()
                    .children(|ui| {
                        ui.text("松开鼠标即可添加到快捷启动")
                            .text_size(font_px(11.0))
                            .font_weight(t.title_weight())
                            .text_color(t.primary);
                    });
            }

            let entries = self.store.quick_launch.clone();
            let icons: Vec<Option<Bitmap>> = entries
                .iter()
                .map(|entry| self.quick_launch_icon(entry))
                .collect();

            let mut to_launch: Option<(String, String, bool)> = None;
            let mut to_reveal: Option<String> = None;
            let mut to_remove: Option<(String, String)> = None;

            ui.scroll().w_fill().h_fill().children(|ui| {
                ui.grid(195).w_fill().gap(10).children(|ui| {
                    for (entry, icon) in entries.into_iter().zip(icons) {
                        let subtitle = quick_subtitle(&entry.path);
                        let placeholder = quick_glyph(&entry);
                        let is_plugin = entry.plugin_id().is_some();
                        let is_store_app = store::quick_app_id(&entry.path).is_some();
                        let (remove_resp, card) = t
                            .card(ui.row().w_fill().items_center().gap(10).p(10), t.radius_md)
                            .hover(|s| s.border(1, t.primary.alpha(0.45)))
                            .children_with_response(|ui| -> Response {
                                let tile_border = t.dark.then_some(t.glass_border);
                                let plugin_item = entry.plugin_id().and_then(items::resolve);
                                if let Some(item) = plugin_item {
                                    icons::plugin_box(
                                        ui,
                                        item.id,
                                        item.category,
                                        36.0,
                                        20.0,
                                        t.radius_sm,
                                        tile_border,
                                        t,
                                    );
                                } else {
                                    let icon_box = ui
                                        .row()
                                        .size(36, 36)
                                        .rounded(t.radius_sm)
                                        .bg(t.icon_plugin_bg)
                                        .justify_center()
                                        .items_center();
                                    let icon_box = if t.dark {
                                        icon_box.border(1.0, t.glass_border)
                                    } else {
                                        icon_box
                                    };
                                    icon_box.children(|ui| {
                                        if let Some(bmp) = icon {
                                            ui.image(&bmp).size(28, 28);
                                        } else {
                                            ui.text(placeholder.as_str())
                                                .text_size(font_px(14.0))
                                                .font_weight(t.title_weight())
                                                .text_color(t.icon_plugin_fg);
                                        }
                                    });
                                }
                                ui.column().w_fill().gap(2).children(|ui| {
                                    ui.text(entry.name.as_str())
                                        .text_size(font_px(12.0))
                                        .font_weight(t.title_weight())
                                        .letter_spacing(t.title_tracking())
                                        .text_color(t.text)
                                        .truncate();
                                    ui.text(subtitle.as_str())
                                        .text_size(font_px(9.0))
                                        .text_color(t.muted)
                                        .truncate();
                                });
                                let (_, remove_resp) = ui
                                    .row()
                                    .size(22, 22)
                                    .rounded(6.0)
                                    .hover(|s| s.bg(t.hover))
                                    .justify_center()
                                    .items_center()
                                    .children_with_response(|ui| {
                                        ui.text("×").text_size(font_px(12.0)).text_color(t.muted);
                                    });
                                remove_resp
                            });

                        if remove_resp.hovered() || card.hovered() {
                            ui.set_cursor(CursorIcon::Pointer);
                        }
                        if remove_resp.clicked() {
                            to_remove = Some((entry.name.clone(), entry.path.clone()));
                        } else if card.clicked() {
                            to_launch = Some((entry.name.clone(), entry.path.clone(), false));
                        }
                        let shown = ui.context_menu(&card).children(|ui| {
                            if is_plugin {
                                if ui.menu_item("打开").clicked() {
                                    to_launch =
                                        Some((entry.name.clone(), entry.path.clone(), false));
                                }
                            } else {
                                if ui.menu_item("启动").clicked() {
                                    to_launch =
                                        Some((entry.name.clone(), entry.path.clone(), false));
                                }
                                if !is_store_app {
                                    if ui.menu_item("以管理员身份运行").clicked() {
                                        to_launch =
                                            Some((entry.name.clone(), entry.path.clone(), true));
                                    }
                                    if ui.menu_item("打开所在位置").clicked() {
                                        to_reveal = Some(entry.path.clone());
                                    }
                                }
                            }
                            if ui.menu_item("移除").danger().clicked() {
                                to_remove = Some((entry.name.clone(), entry.path.clone()));
                            }
                        });
                        self.context_menu_open |= shown.is_some();
                    }
                });
            });

            ui.text("将快捷方式拖入此页面即可添加 · 点击卡片启动 · 右键更多操作")
                .text_size(font_px(9.0))
                .text_color(t.muted);

            if let Some((name, path, as_admin)) = to_launch {
                if let Some(plugin_id) = store::quick_plugin_id(&path) {
                    if let Some(item) = items::resolve(plugin_id) {
                        self.open_item(ui, &item);
                    } else {
                        ui.toast(format!("内置应用不可用：{name}")).key(TOAST_KEY);
                        ui.request_repaint();
                    }
                } else {
                    let ok = if let Some(aumid) = store::quick_app_id(&path) {
                        platform::launch_shell_app(aumid)
                    } else {
                        platform::shell_execute(Path::new(&path).as_os_str(), None, as_admin)
                    };
                    if ok {
                        let msg = format!("已启动 {name}");
                        self.last_launch = Some(msg.clone());
                        ui.toast(msg).key(TOAST_KEY);
                        ui.request_repaint();
                    } else {
                        ui.toast(format!("启动失败：{name}")).key(TOAST_KEY);
                        ui.request_repaint();
                    }
                }
            } else if let Some(path) = to_reveal {
                if !platform::reveal_path(Path::new(&path).as_os_str()) {
                    ui.toast("找不到文件位置").key(TOAST_KEY);
                }
                ui.request_repaint();
            } else if let Some((name, path)) = to_remove
                && self.store.remove_quick_launch(&path)
            {
                self.quick_icons.remove(&path.to_ascii_lowercase());
                ui.toast(format!("已移除 {name}")).key(TOAST_KEY);
                ui.request_repaint();
            }
        }

        if open_picker {
            ui.show_file_dialog(
                DIALOG_KEY,
                FileDialog::open_files()
                    .title("选择要添加到快捷启动的快捷方式或应用")
                    .filter(
                        "快捷方式与应用",
                        &["lnk", "exe", "url", "bat", "cmd", "msc", "appref-ms"],
                    ),
            );
        }
        let chosen = match ui.file_dialog_outcome(DIALOG_KEY) {
            Some(FileDialogOutcome::Chosen(paths)) => Some(paths.to_vec()),
            Some(FileDialogOutcome::Unavailable) => {
                ui.toast("系统没有可用的文件选择对话框").key(TOAST_KEY);
                None
            }
            _ => None,
        };
        if let Some(paths) = chosen {
            self.add_quick_launch_paths(&paths, ui);
        }
    }
}

/// 提取快捷启动条目的首字符占位符（无图标时显示）。
pub(super) fn quick_placeholder(name: &str) -> String {
    name.chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_else(|| "▸".to_string())
}

/// 解析快捷启动条目的无图标占位字形：内置插件优先使用插件字形。
pub(super) fn quick_glyph(entry: &QuickLaunchEntry) -> String {
    if let Some(item) = entry.plugin_id().and_then(items::resolve) {
        return item.glyph.to_string();
    }
    quick_placeholder(&entry.name)
}

/// 生成卡片副标题：内置插件显示分类，本地路径按扩展名标注类型并附带所在目录名。
pub(super) fn quick_subtitle(path_str: &str) -> String {
    if let Some(plugin_id) = store::quick_plugin_id(path_str) {
        return match items::resolve(plugin_id) {
            Some(item) => format!("内置应用 · {}", item.category),
            None => "内置应用".to_string(),
        };
    }
    if store::quick_app_id(path_str).is_some() {
        return "商店应用".to_string();
    }
    let path = Path::new(path_str);
    let kind = match path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .as_deref()
    {
        Some("lnk") => "快捷方式",
        Some("exe") => "程序",
        Some("url") => "网络快捷方式",
        Some("bat" | "cmd") => "脚本",
        Some("msc") => "控制台",
        Some("appref-ms") => "应用引用",
        Some(ext) if !ext.is_empty() => "文件",
        _ => "路径",
    };
    let parent = path
        .parent()
        .and_then(|p| p.file_name())
        .map(|n| n.to_string_lossy().into_owned())
        .filter(|s| !s.is_empty());
    match parent {
        Some(dir) => format!("{kind} · {dir}"),
        None => kind.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quick_glyph_and_subtitle_handle_builtin_plugins_and_paths() {
        let hosts = QuickLaunchEntry {
            name: "Hosts 管理".to_string(),
            path: store::quick_plugin_path("hosts"),
        };
        let hosts_item = items::resolve("hosts").expect("应存在 hosts 插件");
        assert_eq!(quick_glyph(&hosts), hosts_item.glyph);
        assert_eq!(
            quick_subtitle(&hosts.path),
            format!("内置应用 · {}", hosts_item.category)
        );

        let calc = QuickLaunchEntry {
            name: "计算稿纸".to_string(),
            path: store::quick_plugin_path("math-evaluator"),
        };
        let calc_item = items::resolve("math-evaluator").expect("应存在计算稿纸插件");
        assert_eq!(quick_glyph(&calc), calc_item.glyph);
        assert_eq!(
            quick_subtitle(&calc.path),
            format!("内置应用 · {}", calc_item.category)
        );

        let unknown = QuickLaunchEntry {
            name: "未知插件".to_string(),
            path: store::quick_plugin_path("no-such-plugin"),
        };
        assert_eq!(quick_glyph(&unknown), "未");
        assert_eq!(quick_subtitle(&unknown.path), "内置应用");

        let exe = QuickLaunchEntry {
            name: "demo".to_string(),
            path: "D:\\Tools\\demo.exe".to_string(),
        };
        assert_eq!(quick_glyph(&exe), "D");
        assert_eq!(quick_subtitle(&exe.path), "程序 · Tools");

        let store_app = QuickLaunchEntry {
            name: "计算器".to_string(),
            path: store::quick_app_path("Microsoft.WindowsCalculator_8wekyb3d8bbwe!App"),
        };
        assert_eq!(quick_glyph(&store_app), "计");
        assert_eq!(quick_subtitle(&store_app.path), "商店应用");
    }
}
