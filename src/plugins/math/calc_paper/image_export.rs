//! 复制为图片：使用 CPUI 离屏渲染当前稿纸为 2x PNG 剪贴板图像。
//!
//! 只渲染非空白行与专用导出排版（不含按钮、侧栏、焦点框）；
//! 总像素超过 `MAX_EXPORT_PIXELS` 时拒绝渲染以防止内存爆炸。

use cpui::{App, Bitmap, ClipboardImage, Context, FontSet, Offscreen, Sizing, Ui};

use crate::theme::{Tokens, font_px};

use super::engine::LineEval;
use super::model::CalcPaper;

/// 导出图像逻辑宽度。
pub const EXPORT_WIDTH: f32 = 640.0;
/// 导出图像缩放倍率（2x）。
pub const EXPORT_SCALE: f32 = 2.0;
/// 导出图像物理总像素上限。
pub const MAX_EXPORT_PIXELS: u64 = 16_000_000;

/// 导出用单行视图数据（仅非空白行）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ExportRow {
    pub expression: String,
    pub result_text: String,
    pub is_error: bool,
    pub remark: String,
}

/// 从稿纸与求值缓存提取待导出的非空白行。
pub fn prepare_export_rows(paper: &CalcPaper, evals: &[LineEval]) -> Vec<ExportRow> {
    paper
        .lines
        .iter()
        .enumerate()
        .filter(|(_, line)| !line.is_blank())
        .map(|(idx, line)| {
            let (result_text, is_error) = match evals.get(idx) {
                Some(LineEval::Value(v)) => (v.display.clone(), false),
                Some(LineEval::Error(msg)) => (msg.clone(), true),
                Some(LineEval::Empty) | None => (String::new(), false),
            };
            ExportRow {
                expression: line.expression.trim().to_string(),
                result_text,
                is_error,
                remark: line.remark.trim().to_string(),
            }
        })
        .collect()
}

/// 估算导出逻辑高度并校验像素上限。
pub fn compute_export_height(rows: &[ExportRow]) -> Result<f32, String> {
    if rows.is_empty() {
        return Err("当前稿纸没有内容".to_string());
    }
    let header_h = 68.0;
    let footer_h = 46.0;
    let outer_pad = 40.0;
    let mut body_h = 0.0f32;
    for row in rows {
        let expr_lines = estimate_wrapped_lines(&row.expression, 34);
        let result_lines = if row.result_text.is_empty() {
            0
        } else {
            estimate_wrapped_lines(&row.result_text, 28)
        };
        let remark_lines = if row.remark.is_empty() {
            0
        } else {
            estimate_wrapped_lines(&row.remark, 42)
        };
        let row_h = 24.0
            + (expr_lines as f32) * 24.0
            + (result_lines as f32) * 28.0
            + if remark_lines > 0 {
                6.0 + (remark_lines as f32) * 20.0
            } else {
                0.0
            };
        body_h += row_h + 10.0;
    }
    let height = (outer_pad + header_h + body_h + footer_h).ceil();
    let phys_w = (EXPORT_WIDTH * EXPORT_SCALE).ceil() as u64;
    let phys_h = (height * EXPORT_SCALE).ceil() as u64;
    let total_pixels = phys_w.saturating_mul(phys_h);
    if total_pixels > MAX_EXPORT_PIXELS {
        return Err("稿纸太长，暂时无法复制为图片，可导出 Markdown".to_string());
    }
    Ok(height)
}

fn estimate_wrapped_lines(text: &str, chars_per_line: usize) -> usize {
    let mut total = 0usize;
    for part in text.lines() {
        // 粗略按显示宽度估算（非 ASCII 字符按 2 列算），避免长公式/中文截断。
        let width: usize = part.chars().map(|c| if c.is_ascii() { 1 } else { 2 }).sum();
        total += width.div_ceil(chars_per_line.max(1)).max(1);
    }
    total.max(1)
}

/// 把 CPUI `Offscreen::snapshot()` 的 `0xAARRGGBB` 像素转为 `Bitmap::from_rgba` 所需字节序。
pub fn argb_to_rgba(pixels: &[u32]) -> Vec<u8> {
    let mut out = Vec::with_capacity(pixels.len() * 4);
    for &p in pixels {
        let a = ((p >> 24) & 0xff) as u8;
        let r = ((p >> 16) & 0xff) as u8;
        let g = ((p >> 8) & 0xff) as u8;
        let b = (p & 0xff) as u8;
        out.push(r);
        out.push(g);
        out.push(b);
        out.push(a);
    }
    out
}

struct ExportApp {
    label: String,
    rows: Vec<ExportRow>,
    tokens: Tokens,
}

impl App for ExportApp {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        let t = self.tokens;
        ui.column()
            .w(Sizing::Fixed(EXPORT_WIDTH))
            .h_fill()
            .bg(t.bg)
            .p(20)
            .gap(12)
            .children(|ui| {
                // 标题
                ui.row()
                    .w_fill()
                    .items_center()
                    .justify_between()
                    .children(|ui| {
                        ui.text(self.label.as_str())
                            .text_size(font_px(18.0))
                            .font_weight(t.title_weight())
                            .text_color(t.text);
                        ui.text("计算稿纸")
                            .text_size(font_px(11.0))
                            .text_color(t.muted);
                    });
                ui.separator();

                // 内容行（完整换行，不省略）
                ui.column().w_fill().gap(10).children(|ui| {
                    for row in &self.rows {
                        ui.column()
                            .w_fill()
                            .px(14)
                            .py(10)
                            .rounded(t.radius_md)
                            .bg(t.surface)
                            .border(1.0, t.line)
                            .gap(4)
                            .children(|ui| {
                                if !row.expression.is_empty() {
                                    ui.text(row.expression.as_str())
                                        .mono()
                                        .text_size(15.0)
                                        .text_color(t.text)
                                        .w_fill();
                                }
                                if !row.result_text.is_empty() {
                                    let prefix = if row.is_error { "" } else { "= " };
                                    ui.row().w_fill().justify_end().children(|ui| {
                                        ui.text(format!("{prefix}{}", row.result_text))
                                            .mono()
                                            .text_size(if row.is_error { 13.0 } else { 19.0 })
                                            .font_weight(t.title_weight())
                                            .text_color(if row.is_error {
                                                t.danger
                                            } else {
                                                t.primary
                                            });
                                    });
                                }
                                if !row.remark.is_empty() {
                                    ui.text(format!("备注：{}", row.remark))
                                        .text_size(font_px(11.0))
                                        .text_color(t.muted)
                                        .w_fill();
                                }
                            });
                    }
                });

                ui.spacer();
                ui.separator();
                ui.row().w_fill().justify_center().children(|ui| {
                    ui.text("rutools · 计算稿纸")
                        .text_size(font_px(10.0))
                        .text_color(t.muted);
                });
            });
    }
}

fn export_fonts() -> FontSet {
    let mut fonts = FontSet::default();
    #[cfg(target_os = "windows")]
    {
        fonts.ui = vec![
            cpui::FontSpec::Name("Segoe UI".into()),
            cpui::FontSpec::Name("Microsoft YaHei".into()),
        ];
    }
    fonts
}

/// 离屏渲染当前稿纸为剪贴板 PNG 图像。
pub fn render_paper_image(
    paper: &CalcPaper,
    evals: &[LineEval],
    tokens: &Tokens,
) -> Result<ClipboardImage, String> {
    let rows = prepare_export_rows(paper, evals);
    let height = compute_export_height(&rows)?;
    let fonts = export_fonts();
    let mut target = Offscreen::with_fonts(EXPORT_WIDTH, height, EXPORT_SCALE, &fonts)
        .map_err(|e| format!("创建离屏画布失败：{e}"))?;
    let mut ctx = Context::new(tokens.cpui());
    let mut app = ExportApp {
        label: if paper.label.trim().is_empty() {
            "计算稿纸".to_string()
        } else {
            paper.label.clone()
        },
        rows,
        tokens: *tokens,
    };
    ctx.frame(&mut target, &mut app);
    let snap = target.snapshot();
    if snap.width == 0 || snap.height == 0 || snap.pixels.is_empty() {
        return Err("离屏渲染输出为空".to_string());
    }
    let rgba = argb_to_rgba(&snap.pixels);
    let bitmap = Bitmap::from_rgba(snap.width, snap.height, rgba)
        .ok_or_else(|| "构造位图失败".to_string())?;
    ClipboardImage::from_bitmap(&bitmap).ok_or_else(|| "编码 PNG 图片失败".to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::math::calc_paper::engine::Evaluated;
    use crate::plugins::math::calc_paper::model::CalcLine;

    #[test]
    fn empty_paper_is_rejected() {
        let paper = CalcPaper {
            id: "paper-1".to_string(),
            label: "空".to_string(),
            created_at: 0,
            updated_at: 0,
            locked: false,
            lines: vec![CalcLine::blank(1)],
        };
        let rows = prepare_export_rows(&paper, &[LineEval::Empty]);
        assert_eq!(
            compute_export_height(&rows),
            Err("当前稿纸没有内容".to_string())
        );
    }

    #[test]
    fn height_limit_rejects_excessive_paper() {
        let rows: Vec<ExportRow> = (0..300)
            .map(|i| ExportRow {
                expression: format!("{i}+1"),
                result_text: format!("{}", i + 1),
                is_error: false,
                remark: String::new(),
            })
            .collect();
        assert_eq!(
            compute_export_height(&rows),
            Err("稿纸太长，暂时无法复制为图片，可导出 Markdown".to_string())
        );
    }

    #[test]
    fn argb_to_rgba_converts_channel_order() {
        let rgba = argb_to_rgba(&[0xFF112233, 0x80AABBCC]);
        assert_eq!(rgba, vec![0x11, 0x22, 0x33, 0xFF, 0xAA, 0xBB, 0xCC, 0x80]);
    }

    #[test]
    fn offscreen_render_produces_non_empty_png() {
        let paper = CalcPaper {
            id: "paper-1".to_string(),
            label: "2026/12/21 15:30".to_string(),
            created_at: 0,
            updated_at: 0,
            locked: false,
            lines: vec![
                CalcLine {
                    key: 1,
                    expression: "55+888+999".to_string(),
                    remark: "合计金额".to_string(),
                },
                CalcLine::blank(2),
            ],
        };
        let evals = vec![
            LineEval::Value(Evaluated {
                plain: "1942".to_string(),
                display: "1,942".to_string(),
            }),
            LineEval::Empty,
        ];
        let img = render_paper_image(&paper, &evals, &crate::theme::THEMES[0].tokens).unwrap();
        let (w, h) = img.size();
        assert_eq!(w, (EXPORT_WIDTH * EXPORT_SCALE) as u32);
        assert!(h > 0);
        assert!(img.png().starts_with(b"\x89PNG"));
    }
}
