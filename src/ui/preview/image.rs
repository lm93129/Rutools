//! 位图图片预览：解码 PNG / JPG / GIF / BMP / ICO，限制体积与分辨率后缩放显示。

use std::path::Path;

use cpui::{Bitmap, Ui};

use super::state::PreviewBody;
use crate::theme::{Tokens, font_px};

const MAX_IMAGE_BYTES: u64 = 20 * 1024 * 1024;
const MAX_IMAGE_SIDE: u32 = 12_000;
const MAX_IMAGE_PIXELS: u64 = 48_000_000;

/// 当前内置解码器支持的位图扩展名。
pub(super) fn is_supported(name: &str) -> bool {
    matches!(
        super::extension_lower(name).as_str(),
        "png" | "jpg" | "jpeg" | "gif" | "bmp" | "ico"
    )
}

pub(super) fn load(path: &Path, size_bytes: u64) -> PreviewBody {
    use image::GenericImageView;
    if size_bytes > MAX_IMAGE_BYTES {
        return PreviewBody::Message(
            "图片文件超过 20 MB，已跳过解码以防卡顿；请按 Enter 用系统看图打开。".to_string(),
        );
    }
    let reader = match image::ImageReader::open(path) {
        Ok(r) => match r.with_guessed_format() {
            Ok(r) => r,
            Err(error) => return PreviewBody::Message(format!("无法识别图片格式：{error}")),
        },
        Err(error) => return PreviewBody::Message(format!("无法打开图片：{error}")),
    };
    let (width, height) = match reader.into_dimensions() {
        Ok(dims) => dims,
        Err(error) => return PreviewBody::Message(format!("图片头解析失败：{error}")),
    };
    let pixels = (width as u64).saturating_mul(height as u64);
    if width == 0
        || height == 0
        || width > MAX_IMAGE_SIDE
        || height > MAX_IMAGE_SIDE
        || pixels > MAX_IMAGE_PIXELS
    {
        return PreviewBody::Message(format!(
            "图片分辨率过大（{width} × {height}），已跳过解码以防内存溢出；请按 Enter 用系统看图打开。"
        ));
    }
    let img = match image::ImageReader::open(path)
        .and_then(|r| r.with_guessed_format())
        .map_err(image::ImageError::IoError)
        .and_then(|r| r.decode())
    {
        Ok(img) => img,
        Err(error) => return PreviewBody::Message(format!("图片解码失败：{error}")),
    };
    let (width, height) = img.dimensions();
    let scaled = if width > 760 || height > 440 {
        img.thumbnail(760, 440)
    } else {
        img
    };
    let rgba = scaled.to_rgba8();
    let (w, h) = rgba.dimensions();
    match Bitmap::from_rgba(w, h, rgba.into_raw()) {
        Some(bitmap) => PreviewBody::Image {
            bitmap,
            width,
            height,
        },
        None => PreviewBody::Message("图片解码结果为空".to_string()),
    }
}

pub(super) fn render(
    ui: &mut Ui<'_>,
    bitmap: &Bitmap,
    original_width: u32,
    original_height: u32,
    title: &str,
    t: &Tokens,
) {
    let (bw, bh) = bitmap.size();
    let max_w = 680.0;
    let max_h = 360.0;
    let scale = (max_w / bw.max(1) as f32)
        .min(max_h / bh.max(1) as f32)
        .min(1.0);
    ui.scroll().w_fill().h_fill().children(|ui| {
        ui.column().w_fill().items_center().gap(4).children(|ui| {
            ui.image(bitmap)
                .size((bw as f32 * scale).max(1.0), (bh as f32 * scale).max(1.0))
                .alt(title);
            ui.text(format!("原图 {original_width} × {original_height}"))
                .text_size(font_px(9.0))
                .text_color(t.muted);
        });
    });
}

#[cfg(test)]
mod tests {
    use crate::ui::preview::state::{PreviewBody, load};

    #[test]
    fn png_preview_decodes_to_bitmap() {
        let dir = std::env::temp_dir().join(format!("rt-preview-png-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("pixel.png");
        image::RgbaImage::from_pixel(2, 3, image::Rgba([255, 0, 0, 255]))
            .save(&path)
            .unwrap();
        let state = load(&path);
        assert!(matches!(
            state.body,
            PreviewBody::Image {
                width: 2,
                height: 3,
                ..
            }
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
