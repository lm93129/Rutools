//! 关于页：品牌标、版本徽标与项目信息表。

use cpui::{CursorIcon, Gradient, Ui};

use crate::logo_marks;
use crate::plugins::PLUGINS;
use crate::settings;
use crate::store;
use crate::theme::{Tokens, font_px};

/// 信息表宽度：正文面板可用宽度约 664px，两侧留出边距后居中。
const INFO_WIDTH: i32 = 500;

/// 品牌字标字号：与计算器结果一样属于展示性大字号，不套界面字号档位。
const WORDMARK_PX: f32 = 24.0;

/// 项目仓库；关于页「项目仓库」一行点击后用系统默认浏览器打开。
const REPO_URL: &str = "https://github.com/lm93129/Rutools";

pub(crate) fn ui(ui: &mut Ui<'_>, t: &Tokens) {
    let version = env!("CARGO_PKG_VERSION");

    ui.scroll().w_fill().h_fill().children(|ui| {
        ui.column()
            .w_fill()
            .items_center()
            .pt(18)
            .pb(6)
            .children(|ui| {
                brand_badge(ui, t);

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
                    if ui.button("↻ 检查更新").outline().small().clicked() {
                        ui.toast(format!("当前 v{version} 为本机构建，重新编译即可更新"))
                            .key("about-toast");
                    }
                });

                ui.column().pb(8).children(|ui| info_card(ui, t, version));

                ui.text("© rutools · 数据全部留在本机")
                    .text_size(font_px(9.0))
                    .text_color(t.muted);
            });
    });
}

/// 顶部的主色底片：品牌标铺在圆角方片上，像一枚应用图标。
fn brand_badge(ui: &mut Ui<'_>, t: &Tokens) {
    ui.row()
        .size(56, 56)
        .rounded(17)
        .bg_gradient(Gradient::linear(135.0, t.primary_hover, t.primary))
        .shadow(18.0, 6.0, t.shadow)
        .justify_center()
        .items_center()
        .children(|ui| logo_marks(ui, 15.0, t.on_primary));
}

/// 信息表：左侧标签、右侧取值；最后一行是可点击的数据目录。
fn info_card(ui: &mut Ui<'_>, t: &Tokens, version: &str) {
    let profile = if cfg!(debug_assertions) {
        "调试构建"
    } else {
        "发布构建"
    };
    t.card(ui.column().w(INFO_WIDTH).p(6), t.radius)
        .children(|ui| {
            info_row(ui, t, "应用版本", &format!("{version} · {profile}"));
            ui.separator();
            info_row(ui, t, "核心架构", "Rust 2024 + CPUI 0.4");
            ui.separator();
            info_row(ui, t, "界面框架", "CPU 软件渲染 · 自绘无边框");
            ui.separator();
            info_row(ui, t, "运行平台", "Windows 10 / 11 · 本地运行");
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
