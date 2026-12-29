//! 应用内更新详情弹窗与更新完成后变更说明弹窗。
//!
//! 复用 `preview.rs` 的同窗口 overlay 居中模态层风格与 `markdown_preview` 排版渲染器。

use cpui::{Key, Place, Ui};

use super::markdown_preview;
use crate::theme::{Tokens, font_px};
use crate::updater::state::{JustUpdated, UpdatePhase};
use crate::updater::{self, ReleaseEntry, UpdateStatus};

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum DialogMode {
    /// 查看当前发现的新版本详情 / 下载进度 / 安装入口。
    Available,
    /// 更新完成后首次打开窗口时展示的变更说明。
    PostUpdate(JustUpdated),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DialogAction {
    Close,
    Install,
    DismissVersion,
    OpenReleasePage,
    OpenAllReleases,
}

fn panel_width(window_w: f32) -> f32 {
    (window_w - 110.0)
        .clamp(480.0, 680.0)
        .min((window_w - 24.0).max(0.0))
}

fn content_height(window_h: f32) -> f32 {
    (window_h - 230.0).clamp(180.0, 380.0)
}

/// 渲染更新弹窗；无交互返回 `None`。
pub(super) fn render(
    ui: &mut Ui<'_>,
    mode: &DialogMode,
    status: &UpdateStatus,
    t: &Tokens,
) -> Option<DialogAction> {
    let installing =
        matches!(mode, DialogMode::Available) && status.state == UpdatePhase::Installing;
    if !installing && ui.take_key(Key::Escape) {
        return Some(DialogAction::Close);
    }

    let (window_w, window_h) = ui.window_size();
    let w = panel_width(window_w);
    let body_h = content_height(window_h);
    let mut action: Option<DialogAction> = None;

    let ((), backdrop) = ui
        .overlay(Place::Fill)
        .bg(t.cpui().scrim)
        .children_with_response(|ui| {
            ui.column()
                .w_fill()
                .h_fill()
                .justify_center()
                .items_center()
                .children(|ui| {
                    let border = if t.dark { t.glass_border } else { t.line };
                    let panel = ui
                        .column()
                        .w(w)
                        .p(20.0)
                        .gap(10.0)
                        .bg(t.card)
                        .border(1.0, border)
                        .rounded(t.radius_md);
                    let panel = if t.shadow_enabled {
                        panel.shadow(t.shadow_blur, t.shadow_offset, t.shadow)
                    } else {
                        panel
                    };
                    panel.children(|ui| match mode {
                        DialogMode::Available => {
                            render_available(ui, status, body_h, t, &mut action);
                        }
                        DialogMode::PostUpdate(info) => {
                            render_post_update(ui, info, body_h, t, &mut action);
                        }
                    });
                });
        });

    if !installing && action.is_none() && backdrop.clicked() {
        return Some(DialogAction::Close);
    }
    action
}

fn render_available(
    ui: &mut Ui<'_>,
    status: &UpdateStatus,
    body_h: f32,
    t: &Tokens,
    action: &mut Option<DialogAction>,
) {
    let current = env!("CARGO_PKG_VERSION");
    let target = status.version.as_deref().unwrap_or("新版本");

    ui.row()
        .w_fill()
        .items_center()
        .justify_between()
        .gap(8)
        .children(|ui| {
            ui.column().gap(2).children(|ui| {
                ui.text(format!("发现新版本 v{target}"))
                    .text_size(font_px(15.0))
                    .font_weight(t.title_weight())
                    .letter_spacing(t.title_tracking())
                    .text_color(t.text);
                ui.text(format!("当前 v{current} → 新版 v{target}"))
                    .text_size(font_px(10.0))
                    .text_color(t.muted);
            });
            match status.state {
                UpdatePhase::Ready => {
                    ui.badge("Ed25519 + SHA-256 已验证").success();
                }
                UpdatePhase::Downloading => {
                    ui.badge("下载中…");
                }
                UpdatePhase::Installing => {
                    ui.badge("正在准备更新…");
                }
                _ => {}
            }
        });

    // 元信息行：日期、包大小与下载来源
    let mut meta_parts = Vec::new();
    if let Some(date) = status.date.as_deref().filter(|d| !d.is_empty()) {
        meta_parts.push(format!("发布日期：{date}"));
    }
    if let Some(total) = status.total {
        meta_parts.push(format!("大小：{}", updater::format_bytes(total)));
    }
    if let Some(source) = status.source.as_deref().filter(|s| !s.is_empty()) {
        meta_parts.push(format!("来源：{source}"));
    }
    if !meta_parts.is_empty() {
        ui.text(meta_parts.join(" · "))
            .text_size(font_px(9.5))
            .text_color(t.muted);
    }

    if status.state == UpdatePhase::Downloading {
        let ratio = match status.total {
            Some(total) if total > 0 => {
                Some((status.received as f64 / total as f64).clamp(0.0, 1.0))
            }
            _ => None,
        };
        let label = match (status.total, ratio) {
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
            ui.text(label).text_size(font_px(9.0)).text_color(t.muted);
        });
    }

    ui.separator();

    // 变更说明滚动区
    let releases = status.releases.as_deref().unwrap_or(&[]);
    render_releases_scroll(
        ui,
        releases,
        body_h,
        t,
        "当前更新包未附带已签名的更新说明，可前往 GitHub Release 查看完整变更记录。",
    );

    if let Some(err) = status.error.as_deref().filter(|s| !s.is_empty()) {
        ui.text(err).text_size(font_px(9.5)).text_color(t.danger);
    }

    ui.separator();

    let installing = status.state == UpdatePhase::Installing;
    let ready = status.state == UpdatePhase::Ready;
    ui.row().w_fill().items_center().gap(8).children(|ui| {
        if !installing && ui.button("此版本不再提醒").ghost().small().clicked() {
            *action = Some(DialogAction::DismissVersion);
        }
        if ui.button("查看 Release ↗").outline().small().clicked() {
            *action = Some(DialogAction::OpenReleasePage);
        }
        ui.spacer();
        if ui
            .button("稍后")
            .outline()
            .small()
            .disabled(installing)
            .clicked()
        {
            *action = Some(DialogAction::Close);
        }
        let install_label = if installing {
            "正在启动…"
        } else {
            "重启并更新"
        };
        if ui
            .button(install_label)
            .primary()
            .small()
            .disabled(!ready)
            .clicked()
        {
            *action = Some(DialogAction::Install);
        }
    });
}

fn render_post_update(
    ui: &mut Ui<'_>,
    info: &JustUpdated,
    body_h: f32,
    t: &Tokens,
    action: &mut Option<DialogAction>,
) {
    ui.row()
        .w_fill()
        .items_center()
        .justify_between()
        .gap(8)
        .children(|ui| {
            ui.column().gap(2).children(|ui| {
                ui.text(format!("已更新至 v{}", info.to_version))
                    .text_size(font_px(15.0))
                    .font_weight(t.title_weight())
                    .letter_spacing(t.title_tracking())
                    .text_color(t.text);
                ui.text(format!("从 v{} 升级完成", info.from_version))
                    .text_size(font_px(10.0))
                    .text_color(t.muted);
            });
            ui.badge("更新完成").success();
        });

    ui.separator();

    render_releases_scroll(
        ui,
        &info.releases,
        body_h,
        t,
        "更新已完成，可前往 GitHub Releases 查看全部版本变更。",
    );

    ui.separator();

    ui.row().w_fill().items_center().gap(8).children(|ui| {
        if ui.button("查看全部 Release ↗").outline().small().clicked() {
            *action = Some(DialogAction::OpenAllReleases);
        }
        ui.spacer();
        if ui.button("知道了").primary().small().clicked() {
            *action = Some(DialogAction::Close);
        }
    });
}

fn render_releases_scroll(
    ui: &mut Ui<'_>,
    releases: &[ReleaseEntry],
    body_h: f32,
    t: &Tokens,
    empty_hint: &str,
) {
    ui.column()
        .w_fill()
        .h(body_h)
        .p(10.0)
        .bg(t.hover)
        .border(1.0, t.line)
        .rounded(t.radius_sm)
        .children(|ui| {
            if releases.is_empty() {
                ui.column()
                    .w_fill()
                    .h_fill()
                    .justify_center()
                    .items_center()
                    .children(|ui| {
                        ui.text(empty_hint)
                            .text_size(font_px(10.0))
                            .text_color(t.muted);
                    });
                return;
            }
            ui.scroll().w_fill().h_fill().children(|ui| {
                ui.column().w_fill().gap(12.0).children(|ui| {
                    for (idx, entry) in releases.iter().enumerate() {
                        if idx > 0 {
                            ui.separator();
                        }
                        ui.column().w_fill().gap(6.0).children(|ui| {
                            ui.row()
                                .w_fill()
                                .items_center()
                                .justify_between()
                                .children(|ui| {
                                    ui.text(format!("v{}", entry.version.trim_start_matches('v')))
                                        .text_size(font_px(12.0))
                                        .font_weight(t.title_weight())
                                        .text_color(t.text);
                                    if !entry.date.is_empty() {
                                        ui.text(entry.date.as_str())
                                            .text_size(font_px(9.0))
                                            .text_color(t.muted);
                                    }
                                });
                            let blocks = markdown_preview::parse(&entry.notes);
                            markdown_preview::render_blocks(ui, &blocks, t);
                        });
                    }
                });
            });
        });
}
