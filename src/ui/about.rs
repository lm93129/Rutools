//! 关于页：品牌标、版本徽标、更新入口与项目信息表。

use cpui::{CursorIcon, Ui};

use super::State;
use super::brand_logo;
use super::settings;
use super::update_dialog::DialogMode;
use crate::plugins::PLUGINS;
use crate::store;
use crate::theme::{Tokens, font_px};
use crate::updater::state::UpdatePhase;

/// 信息表宽度：正文面板可用宽度约 664px，两侧留出边距后居中。
const INFO_WIDTH: i32 = 500;

/// 品牌字标字号：与计算器结果一样属于展示性大字号，不套界面字号档位。
const WORDMARK_PX: f32 = 24.0;

/// 项目仓库；关于页「项目仓库」一行点击后用系统默认浏览器打开。
const REPO_URL: &str = "https://github.com/lm93129/Rutools";

pub(super) fn ui(state: &mut State, ui: &mut Ui<'_>, t: &Tokens) {
    let version = env!("CARGO_PKG_VERSION");
    let status = state.updater.status();

    ui.scroll().w_fill().h_fill().children(|ui| {
        ui.column()
            .w_fill()
            .items_center()
            .pt(18)
            .pb(6)
            .children(|ui| {
                brand_badge(ui);

                ui.column()
                    .items_center()
                    .gap(2)
                    .pt(8)
                    .pb(2)
                    .children(|ui| {
                        ui.text("rutools")
                            .text_size(WORDMARK_PX)
                            .font_bold()
                            .letter_spacing(-0.3)
                            .text_color(t.text);
                        ui.text("本地优先 · 免费工具 · 无账号")
                            .text_size(font_px(10.0))
                            .text_color(t.muted);
                    });

                ui.row().items_center().gap(8).py(8).children(|ui| {
                    ui.badge(format!("版本 {version}"));
                    match status.state {
                        UpdatePhase::Ready => {
                            let target = status.version.as_deref().unwrap_or("新版");
                            if ui
                                .button(format!("↑ 更新到 v{target}"))
                                .primary()
                                .small()
                                .clicked()
                            {
                                state.update_dialog = Some(DialogMode::Available);
                                ui.request_repaint();
                            }
                        }
                        UpdatePhase::Downloading => {
                            let label = match status.total {
                                Some(total) if total > 0 => format!(
                                    "下载更新 {:.0}%",
                                    (status.received as f32 / total as f32).clamp(0.0, 1.0) * 100.0
                                ),
                                _ => "正在下载更新…".to_string(),
                            };
                            ui.button(label).outline().small().disabled(true);
                        }
                        UpdatePhase::Checking => {
                            ui.button("正在检查…").outline().small().disabled(true);
                        }
                        UpdatePhase::Disabled => {
                            if ui.button("↻ 检查更新").outline().small().clicked() {
                                let msg = status
                                    .error
                                    .clone()
                                    .unwrap_or_else(|| "当前构建已禁用自动更新".to_string());
                                ui.toast(msg).key("about-toast");
                            }
                        }
                        UpdatePhase::Installing => {
                            ui.button("正在安装…").outline().small().disabled(true);
                        }
                        _ => {
                            if ui.button("↻ 检查更新").outline().small().clicked() {
                                state.trigger_manual_update_check(true);
                                ui.request_repaint();
                            }
                        }
                    }
                });

                ui.column().pb(8).children(|ui| info_card(ui, t, version));

                ui.text("© rutools · 数据全部留在本机")
                    .text_size(font_px(9.0))
                    .text_color(t.muted);
            });
    });
}

/// 顶部品牌图标：与 exe、任务栏、托盘及顶栏使用同一份资产，不随主题色变化。
fn brand_badge(ui: &mut Ui<'_>) {
    brand_logo(ui, 64.0);
}

/// 信息表：左侧标签、右侧取值；最后一行是可点击的数据目录。
fn info_card(ui: &mut Ui<'_>, t: &Tokens, version: &str) {
    let profile = if cfg!(debug_assertions) {
        "调试构建"
    } else {
        "发布构建"
    };
    let card = ui
        .column()
        .w(INFO_WIDTH)
        .p(6)
        .rounded(t.radius_md)
        .bg(t.surface);
    let card = if t.dark {
        card.border(1.0, t.glass_border)
    } else {
        card
    };
    card.children(|ui| {
        info_row(ui, t, "应用版本", &format!("{version} · {profile}"));
        ui.separator();
        info_row(ui, t, "核心架构", "Rust 2024 + CPUI 0.4");
        ui.separator();
        info_row(ui, t, "界面框架", "CPU 软件渲染 · 自绘无边框");
        ui.separator();
        info_row(ui, t, "运行平台", crate::platform::platform_summary());
        ui.separator();
        info_row(ui, t, "内置条目", &format!("{} 个插件", PLUGINS.len()));
        ui.separator();
        if link_row(ui, t, "项目仓库", "GitHub / Rutools")
            && let Err(e) = settings::open_target(std::ffi::OsStr::new(REPO_URL))
        {
            ui.toast(format!("打开项目地址失败：{e}"))
                .key("about-toast");
        }
        ui.separator();
        let dir = store::data_dir()
            .map(|path| path.display().to_string())
            .unwrap_or_else(|| "%APPDATA%\\rutools".to_string());
        if link_row(ui, t, "数据目录", &dir) {
            settings::open_data_dir(ui);
        }
    });
}

/// 一行只读信息：标签在左、取值在右，整行与卡片内边距对齐。
fn info_row(ui: &mut Ui<'_>, t: &Tokens, label: &str, value: &str) {
    ui.row()
        .w_fill()
        .items_center()
        .justify_between()
        .gap(16)
        .px(12)
        .py(7)
        .children(|ui| {
            ui.text(label).text_size(font_px(11.0)).text_color(t.muted);
            ui.text(value).text_size(font_px(11.0)).text_color(t.text);
        });
}

/// 一行可点击信息：取值用链接色并带外跳箭头，悬停有浅底。
fn link_row(ui: &mut Ui<'_>, t: &Tokens, label: &str, value: &str) -> bool {
    let (_, resp) = ui
        .row()
        .w_fill()
        .items_center()
        .justify_between()
        .gap(16)
        .px(12)
        .py(7)
        .rounded(t.radius_sm)
        .hover(|s| s.bg(t.hover))
        .children_with_response(|ui| {
            ui.text(label).text_size(font_px(11.0)).text_color(t.muted);
            ui.row().items_center().gap(4).children(|ui| {
                ui.text(value).text_size(font_px(11.0)).text_color(t.link);
                ui.text("↗").text_size(font_px(9.0)).text_color(t.link);
            });
        });
    if resp.hovered() {
        ui.set_cursor(CursorIcon::Pointer);
    }
    resp.clicked()
}
