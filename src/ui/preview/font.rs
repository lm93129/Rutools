//! 字体预览：ttf-parser 读取字体族、样式与字形信息，用 tiny-skia 光栅化示例文字。

use std::path::Path;

use cpui::{Bitmap, Ui};
use tiny_skia::{FillRule, Paint, PathBuilder, Pixmap, Transform};
use ttf_parser::{Face, OutlineBuilder};

use super::state::PreviewBody;
use crate::theme::{Tokens, font_px};

const MAX_FONT_BYTES: u64 = 64 * 1024 * 1024;
/// 示例位图的统一宽度；字号与内容超出时按比例缩小。
const SAMPLE_WIDTH: u32 = 640;
const PADDING: f32 = 10.0;
const SAMPLE_SIZES: [u32; 4] = [12, 18, 24, 36];

pub(super) fn is_font(name: &str) -> bool {
    matches!(
        super::extension_lower(name).as_str(),
        "ttf" | "otf" | "ttc" | "otc"
    )
}

fn name_of(face: &Face<'_>, ids: &[u16]) -> Option<String> {
    for &id in ids {
        let mut fallback = None;
        for name in face.names() {
            if name.name_id != id {
                continue;
            }
            let Some(text) = name.to_string() else {
                continue;
            };
            let text = text.trim_matches('\0').trim().to_string();
            if text.is_empty() {
                continue;
            }
            if name.language_id == 0x0409 {
                return Some(text);
            }
            fallback.get_or_insert(text);
        }
        if fallback.is_some() {
            return fallback;
        }
    }
    None
}

fn advance_units(face: &Face<'_>, text: &str) -> f32 {
    let mut width = 0.0;
    let upem = face.units_per_em().max(1) as f32;
    for ch in text.chars() {
        match face.glyph_index(ch) {
            Some(glyph) => {
                width += face
                    .glyph_hor_advance(glyph)
                    .map_or(0, |advance| advance as u32) as f32;
            }
            None if ch == ' ' => width += upem * 0.25,
            None => {}
        }
    }
    width
}

struct OutlinePath<'a> {
    builder: &'a mut PathBuilder,
    scale: f32,
    pen_x: f32,
    baseline: f32,
}

impl OutlineBuilder for OutlinePath<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.builder
            .move_to(self.pen_x + x * self.scale, self.baseline - y * self.scale);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.builder
            .line_to(self.pen_x + x * self.scale, self.baseline - y * self.scale);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.builder.quad_to(
            self.pen_x + x1 * self.scale,
            self.baseline - y1 * self.scale,
            self.pen_x + x * self.scale,
            self.baseline - y * self.scale,
        );
    }

    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.builder.cubic_to(
            self.pen_x + x1 * self.scale,
            self.baseline - y1 * self.scale,
            self.pen_x + x2 * self.scale,
            self.baseline - y2 * self.scale,
            self.pen_x + x * self.scale,
            self.baseline - y * self.scale,
        );
    }

    fn close(&mut self) {
        self.builder.close();
    }
}

/// 把一行示例文字按指定字号画到白底位图；字体缺字时直接跳过该字符。
fn render_sample(face: &Face<'_>, text: &str, size: u32) -> Option<Bitmap> {
    let upem = face.units_per_em() as f32;
    if upem <= 0.0 {
        return None;
    }
    let ascent = f32::from(face.ascender());
    let descent = f32::from(face.descender());
    let line_height = (ascent - descent).max(upem);
    let mut scale = size as f32 / upem;
    let available = SAMPLE_WIDTH as f32 - PADDING * 2.0;
    let width = advance_units(face, text) * scale;
    if width > available {
        scale *= available / width;
    }
    let height = (line_height * scale + PADDING * 2.0)
        .ceil()
        .clamp(1.0, 4096.0) as u32;
    let mut pixmap = Pixmap::new(SAMPLE_WIDTH, height)?;
    pixmap.fill(tiny_skia::Color::from_rgba8(255, 255, 255, 255));
    let baseline = PADDING + ascent * scale;
    let mut builder = PathBuilder::new();
    let mut pen_x = PADDING;
    for ch in text.chars() {
        match face.glyph_index(ch) {
            Some(glyph) => {
                let mut outline = OutlinePath {
                    builder: &mut builder,
                    scale,
                    pen_x,
                    baseline,
                };
                face.outline_glyph(glyph, &mut outline);
                pen_x += face
                    .glyph_hor_advance(glyph)
                    .map_or(0, |advance| advance as u32) as f32
                    * scale;
            }
            None if ch == ' ' => pen_x += upem * 0.25 * scale,
            None => {}
        }
    }
    let path = builder.finish()?;
    let mut paint = Paint::default();
    paint.set_color_rgba8(24, 24, 27, 255);
    paint.anti_alias = true;
    pixmap.fill_path(
        &path,
        &paint,
        FillRule::Winding,
        Transform::identity(),
        None,
    );
    Bitmap::from_rgba(SAMPLE_WIDTH, height, pixmap.data().to_vec())
}

fn sample_text(size: u32, has_cjk: bool) -> String {
    match size {
        12 => "The quick brown fox jumps over the lazy dog 0123456789".to_string(),
        18 => "The quick brown fox jumps over the lazy dog".to_string(),
        24 if has_cjk => "Rutools 字体预览 0123456789".to_string(),
        24 => "Rutools Preview 0123456789".to_string(),
        _ => "Aa Bb Cc 123".to_string(),
    }
}

pub(super) fn load(path: &Path, size_bytes: u64) -> PreviewBody {
    if size_bytes > MAX_FONT_BYTES {
        return PreviewBody::Message(
            "字体文件超过 64 MB，已跳过预览；请按 Enter 用系统应用打开。".to_string(),
        );
    }
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) => return PreviewBody::Message(format!("读取失败：{error}")),
    };
    let mut data = Vec::new();
    if let Err(error) = std::io::Read::read_to_end(
        &mut std::io::Read::take(file, MAX_FONT_BYTES + 1),
        &mut data,
    ) {
        return PreviewBody::Message(format!("读取失败：{error}"));
    }
    if data.len() as u64 > MAX_FONT_BYTES {
        return PreviewBody::Message(
            "字体文件超过 64 MB，已跳过预览；请按 Enter 用系统应用打开。".to_string(),
        );
    }
    let face = match Face::parse(&data, 0) {
        Ok(face) => face,
        Err(error) => return PreviewBody::Message(format!("无法解析字体：{error}")),
    };
    let family = name_of(&face, &[16, 1]).unwrap_or_else(|| "（未知）".to_string());
    let style = name_of(&face, &[17, 2]).unwrap_or_else(|| "（未知）".to_string());
    let weight = face.weight().to_number();
    let mut info = vec![
        ("字体族".to_string(), family),
        ("样式".to_string(), style),
        ("字重".to_string(), weight.to_string()),
        ("字形数".to_string(), face.number_of_glyphs().to_string()),
        (
            "度量".to_string(),
            format!(
                "{} 单位/em · 上升 {} · 下降 {}",
                face.units_per_em(),
                face.ascender(),
                face.descender()
            ),
        ),
    ];
    if let Some(count) = ttf_parser::fonts_in_collection(&data)
        && count > 1
    {
        info.push((
            "字体集合".to_string(),
            format!("{count} 个字体（显示第 1 个）"),
        ));
    }
    let has_cjk = face.glyph_index('字').is_some();
    let mut samples = Vec::new();
    for size in SAMPLE_SIZES {
        if let Some(bitmap) = render_sample(&face, &sample_text(size, has_cjk), size) {
            samples.push((size, bitmap));
        }
    }
    if samples.is_empty() {
        return PreviewBody::Message("字体没有可显示的示例字形。".to_string());
    }
    PreviewBody::Font { info, samples }
}

pub(super) fn render(
    ui: &mut Ui<'_>,
    info: &[(String, String)],
    samples: &[(u32, Bitmap)],
    t: &Tokens,
) {
    ui.scroll().w_fill().h_fill().children(|ui| {
        ui.column().w_fill().gap(8.0).children(|ui| {
            ui.column().w_fill().gap(5.0).children(|ui| {
                for (key, value) in info {
                    ui.row().w_fill().items_start().gap(6.0).children(|ui| {
                        ui.text(key.as_str())
                            .w(56.0)
                            .text_size(font_px(9.0))
                            .text_color(t.muted);
                        ui.text(value.as_str())
                            .w_fill()
                            .text_size(font_px(10.0))
                            .text_color(t.text);
                    });
                }
            });
            ui.separator();
            for (size, bitmap) in samples {
                let (width, height) = bitmap.size();
                ui.column().w_fill().gap(3.0).children(|ui| {
                    ui.text(format!("{size} px"))
                        .text_size(font_px(8.5))
                        .text_color(t.muted);
                    ui.image(bitmap)
                        .size(width as f32, height as f32)
                        .alt(format!("字体示例 {size} px"));
                });
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::preview::state::load as load_state;

    #[test]
    fn font_extensions_are_case_insensitive() {
        assert!(is_font("Font.TTF"));
        assert!(is_font("body.otf"));
        assert!(is_font("collection.ttc"));
        assert!(is_font("web.otc"));
        assert!(!is_font("readme.txt"));
    }

    #[test]
    fn invalid_font_shows_message() {
        let dir = std::env::temp_dir().join(format!("rt-preview-font-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("broken.ttf");
        std::fs::write(&path, b"not a font").unwrap();
        assert!(matches!(load_state(&path).body, PreviewBody::Message(_)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn system_font_renders_metadata_and_samples() {
        let Some(windir) = std::env::var_os("WINDIR") else {
            return;
        };
        let fonts = Path::new(&windir).join("Fonts");
        let Some(path) = ["arial.ttf", "segoeui.ttf", "msyh.ttc"]
            .into_iter()
            .map(|name| fonts.join(name))
            .find(|path| path.is_file())
        else {
            return;
        };
        match load_state(&path).body {
            PreviewBody::Font { info, samples } => {
                assert!(!info.is_empty());
                assert!(!samples.is_empty());
                assert!(
                    samples
                        .iter()
                        .any(|(size, bitmap)| *size == 36 && bitmap.size().0 == SAMPLE_WIDTH)
                );
            }
            _ => panic!("系统字体应能生成字体预览"),
        }
    }

    #[test]
    fn empty_outline_sample_returns_none() {
        let Some(windir) = std::env::var_os("WINDIR") else {
            return;
        };
        let fonts = Path::new(&windir).join("Fonts");
        let Some(path) = ["arial.ttf", "segoeui.ttf", "msyh.ttc"]
            .into_iter()
            .map(|name| fonts.join(name))
            .find(|path| path.is_file())
        else {
            return;
        };
        let data = std::fs::read(&path).unwrap();
        let face = Face::parse(&data, 0).unwrap();
        assert!(render_sample(&face, "\u{E000}", 24).is_none());
        assert!(render_sample(&face, "   ", 24).is_none());
    }
}
