//! 位图图片预览：解码常见位图（含 WebP / TIFF / TGA / QOI 等）、
//! HEIC / AVIF（Windows WIC）与 PSD 合并图，限制体积与分辨率后缩放显示。

use std::path::Path;

use cpui::{Bitmap, Ui};

use super::psd;
use super::state::PreviewBody;
use crate::theme::{Tokens, font_px};

const MAX_IMAGE_BYTES: u64 = 20 * 1024 * 1024;
const MAX_IMAGE_SIDE: u32 = 12_000;
const MAX_IMAGE_PIXELS: u64 = 48_000_000;
const PREVIEW_MAX_W: u32 = 760;
const PREVIEW_MAX_H: u32 = 440;

/// 当前内置解码器支持的位图扩展名。
pub(super) fn is_supported(name: &str) -> bool {
    matches!(
        super::extension_lower(name).as_str(),
        "png"
            | "jpg"
            | "jpeg"
            | "gif"
            | "bmp"
            | "ico"
            | "webp"
            | "tif"
            | "tiff"
            | "tga"
            | "qoi"
            | "pnm"
            | "pbm"
            | "pgm"
            | "ppm"
            | "dds"
            | "hdr"
            | "exr"
            | "heic"
            | "heif"
            | "hif"
            | "avif"
            | "psd"
            | "psb"
    )
}

fn is_psd_format(ext: &str) -> bool {
    matches!(ext, "psd" | "psb")
}

fn is_wic_format(ext: &str) -> bool {
    matches!(ext, "heic" | "heif" | "hif" | "avif")
}

struct PreviewImage {
    width: u32,
    height: u32,
    bitmap_width: u32,
    bitmap_height: u32,
    rgba: Vec<u8>,
}

pub(super) fn load(path: &Path, size_bytes: u64) -> PreviewBody {
    if size_bytes > MAX_IMAGE_BYTES {
        return PreviewBody::Message(
            "图片文件超过 20 MB，已跳过解码以防卡顿；请按 Enter 用系统看图打开。".to_string(),
        );
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    if is_psd_format(&ext) {
        return load_psd(path);
    }
    if is_wic_format(&ext) {
        return match decode_wic(path) {
            Ok(image) => bitmap_from_rgba(
                image.width,
                image.height,
                image.bitmap_width,
                image.bitmap_height,
                image.rgba,
            ),
            Err(message) => PreviewBody::Message(message),
        };
    }
    load_with_image_crate(path)
}

fn load_with_image_crate(path: &Path) -> PreviewBody {
    use image::GenericImageView;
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
    if width == 0
        || height == 0
        || width > MAX_IMAGE_SIDE
        || height > MAX_IMAGE_SIDE
        || (width as u64).saturating_mul(height as u64) > MAX_IMAGE_PIXELS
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
    finish_dynamic(img, width, height)
}

fn load_psd(path: &Path) -> PreviewBody {
    match psd::decode(path, MAX_IMAGE_SIDE, MAX_IMAGE_PIXELS) {
        Ok(image) => match image::RgbaImage::from_raw(image.width, image.height, image.rgba) {
            Some(rgba) => finish_dynamic(
                image::DynamicImage::ImageRgba8(rgba),
                image.width,
                image.height,
            ),
            None => PreviewBody::Message("PSD 解码结果为空".to_string()),
        },
        Err(message) => PreviewBody::Message(message),
    }
}

fn finish_dynamic(img: image::DynamicImage, width: u32, height: u32) -> PreviewBody {
    let scaled = if width > PREVIEW_MAX_W || height > PREVIEW_MAX_H {
        img.thumbnail(PREVIEW_MAX_W, PREVIEW_MAX_H)
    } else {
        img
    };
    let rgba = scaled.to_rgba8();
    let (w, h) = rgba.dimensions();
    bitmap_from_rgba(width, height, w, h, rgba.into_raw())
}

fn bitmap_from_rgba(
    width: u32,
    height: u32,
    bitmap_width: u32,
    bitmap_height: u32,
    rgba: Vec<u8>,
) -> PreviewBody {
    match Bitmap::from_rgba(bitmap_width, bitmap_height, rgba) {
        Some(bitmap) => PreviewBody::Image {
            bitmap,
            width,
            height,
        },
        None => PreviewBody::Message("图片解码结果为空".to_string()),
    }
}

/// 通过 Windows Imaging Component 解码 HEIC / AVIF（依赖系统安装的 HEIF/HEVC、AVIF 图像扩展）。
fn decode_wic(path: &Path) -> Result<PreviewImage, String> {
    let decoded = crate::platform::wic::decode_rgba(path, PREVIEW_MAX_W, PREVIEW_MAX_H)
        .map_err(|error| {
            format!(
                "图片解码失败：系统 WIC 无法打开该图片（可能缺少 HEIF/HEVC 或 AVIF 图像扩展，或文件已损坏：{error}）；请按 Enter 用系统看图打开。"
            )
        })?;
    if decoded.width == 0 || decoded.height == 0 {
        return Err("图片解码失败：图片尺寸为 0".to_string());
    }
    if decoded.width > MAX_IMAGE_SIDE
        || decoded.height > MAX_IMAGE_SIDE
        || (decoded.width as u64).saturating_mul(decoded.height as u64) > MAX_IMAGE_PIXELS
    {
        return Err(format!(
            "图片分辨率过大（{} × {}），已跳过解码以防内存溢出；请按 Enter 用系统看图打开。",
            decoded.width, decoded.height
        ));
    }
    Ok(PreviewImage {
        width: decoded.width,
        height: decoded.height,
        bitmap_width: decoded.scaled_width,
        bitmap_height: decoded.scaled_height,
        rgba: decoded.rgba,
    })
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

    fn temp_dir(tag: &str) -> std::path::PathBuf {
        let dir = std::env::temp_dir().join(format!("rt-preview-{tag}-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn png_preview_decodes_to_bitmap() {
        let dir = temp_dir("png");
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

    #[test]
    fn webp_preview_decodes_from_embedded_sample() {
        use base64::Engine;
        let dir = temp_dir("webp");
        let path = dir.join("pixel.webp");
        let bytes = base64::engine::general_purpose::STANDARD
            .decode("UklGRh4AAABXRUJQVlA4TBEAAAAvAQAAAA+w//Mf8x8VMqL/AQA=")
            .unwrap();
        std::fs::write(&path, bytes).unwrap();
        let state = load(&path);
        assert!(matches!(
            state.body,
            PreviewBody::Image {
                width: 2,
                height: 1,
                ..
            }
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tiff_tga_qoi_and_pnm_previews_decode() {
        let dir = temp_dir("extra");
        let rgba = image::RgbaImage::from_pixel(3, 2, image::Rgba([10, 20, 30, 255]));
        for ext in ["tiff", "tga", "qoi"] {
            let path = dir.join(format!("pixel.{ext}"));
            rgba.save(&path).unwrap();
            let state = load(&path);
            assert!(
                matches!(
                    state.body,
                    PreviewBody::Image {
                        width: 3,
                        height: 2,
                        ..
                    }
                ),
                "{ext}"
            );
        }
        let rgb = image::RgbImage::from_pixel(3, 2, image::Rgb([10, 20, 30]));
        let path = dir.join("pixel.ppm");
        rgb.save(&path).unwrap();
        let state = load(&path);
        assert!(matches!(
            state.body,
            PreviewBody::Image {
                width: 3,
                height: 2,
                ..
            }
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn psd_preview_decodes_merged_image() {
        let dir = temp_dir("psd");
        let path = dir.join("pixel.psd");
        let mut file = b"8BPS".to_vec();
        file.extend_from_slice(&1u16.to_be_bytes());
        file.extend_from_slice(&[0u8; 6]);
        file.extend_from_slice(&3u16.to_be_bytes());
        file.extend_from_slice(&1u32.to_be_bytes());
        file.extend_from_slice(&2u32.to_be_bytes());
        file.extend_from_slice(&8u16.to_be_bytes());
        file.extend_from_slice(&3u16.to_be_bytes());
        file.extend_from_slice(&[0u8; 12]);
        file.extend_from_slice(&0u16.to_be_bytes());
        file.extend_from_slice(&[255, 0, 0, 255, 0, 0]);
        std::fs::write(&path, file).unwrap();
        let state = load(&path);
        assert!(matches!(
            state.body,
            PreviewBody::Image {
                width: 2,
                height: 1,
                ..
            }
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn heic_and_avif_unreadable_files_report_message() {
        let dir = temp_dir("wic");
        for ext in ["heic", "avif"] {
            let path = dir.join(format!("broken.{ext}"));
            std::fs::write(&path, b"not an image").unwrap();
            let state = load(&path);
            assert!(matches!(state.body, PreviewBody::Message(_)), "{ext}");
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
