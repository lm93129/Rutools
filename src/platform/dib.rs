//! DIB（BITMAPINFOHEADER + 像素）解码：剪贴板图片与应用图标共用。

fn read_u16(bytes: &[u8], offset: usize) -> u16 {
    u16::from_le_bytes([bytes[offset], bytes[offset + 1]])
}

fn read_u32(bytes: &[u8], offset: usize) -> u32 {
    u32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

fn read_i32(bytes: &[u8], offset: usize) -> i32 {
    i32::from_le_bytes([
        bytes[offset],
        bytes[offset + 1],
        bytes[offset + 2],
        bytes[offset + 3],
    ])
}

/// 把 DIB 解成 RGBA，并按 `max_side` 最近邻缩小。
///
/// 支持 24/32 位 BI_RGB（含自下而上与自上而下），其他格式返回 `None`。
pub fn decode_dib(bytes: &[u8], max_side: u32) -> Option<(u32, u32, Vec<u8>)> {
    if bytes.len() < 40 {
        return None;
    }
    let header = read_u32(bytes, 0) as usize;
    let width = read_i32(bytes, 4);
    let height = read_i32(bytes, 8);
    let bpp = read_u16(bytes, 14);
    let compression = read_u32(bytes, 16);
    let palette = read_u32(bytes, 32) as usize * 4;
    if width <= 0 || height == 0 || compression != 0 || !(bpp == 24 || bpp == 32) {
        return None;
    }
    let width = width as u32;
    let height_abs = height.unsigned_abs();
    let bottom_up = height > 0;
    let stride = (width as usize * bpp as usize).div_ceil(32) * 4;
    let offset = header + palette;
    if offset + stride * height_abs as usize > bytes.len() {
        return None;
    }
    let scale = (width.max(height_abs) as f32 / max_side.max(1) as f32).max(1.0);
    let out_w = (width as f32 / scale).round().max(1.0) as u32;
    let out_h = (height_abs as f32 / scale).round().max(1.0) as u32;
    let mut rgba = vec![0u8; (out_w * out_h * 4) as usize];
    let mut any_alpha = false;
    for y in 0..out_h {
        let src_y = ((y as f32 * scale) as usize).min(height_abs as usize - 1);
        let row = if bottom_up {
            height_abs as usize - 1 - src_y
        } else {
            src_y
        };
        for x in 0..out_w {
            let src_x = ((x as f32 * scale) as usize).min(width as usize - 1);
            let base = offset + row * stride + src_x * (bpp as usize / 8);
            let (b, g, r, a) = if bpp == 32 {
                (
                    bytes[base],
                    bytes[base + 1],
                    bytes[base + 2],
                    bytes[base + 3],
                )
            } else {
                (bytes[base], bytes[base + 1], bytes[base + 2], 255)
            };
            any_alpha |= a != 0;
            let idx = ((y * out_w + x) * 4) as usize;
            rgba[idx] = r;
            rgba[idx + 1] = g;
            rgba[idx + 2] = b;
            rgba[idx + 3] = a;
        }
    }
    // 很多 CF_DIB 的 alpha 通道是全 0（当作不透明位图），直接画会整张透明。
    if bpp == 32 && !any_alpha {
        for pixel in rgba.as_chunks_mut::<4>().0 {
            pixel[3] = 255;
        }
    }
    Some((out_w, out_h, rgba))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decode_32bpp_bottom_up() {
        // 2×1 像素：蓝、红（BGRA），高度 1 表示 bottom-up 也只有一行。
        let mut dib = vec![0u8; 40 + 8];
        dib[0..4].copy_from_slice(&40u32.to_le_bytes());
        dib[4..8].copy_from_slice(&2i32.to_le_bytes());
        dib[8..12].copy_from_slice(&1i32.to_le_bytes());
        dib[12..14].copy_from_slice(&1u16.to_le_bytes());
        dib[14..16].copy_from_slice(&32u16.to_le_bytes());
        dib[40..44].copy_from_slice(&[255, 0, 0, 255]); // 蓝
        dib[44..48].copy_from_slice(&[0, 0, 255, 255]); // 红
        let (w, h, rgba) = decode_dib(&dib, 16).expect("解码成功");
        assert_eq!((w, h), (2, 1));
        assert_eq!(&rgba[0..4], &[0, 0, 255, 255]);
        assert_eq!(&rgba[4..8], &[255, 0, 0, 255]);
    }

    #[test]
    fn rejects_palette_bitmap() {
        let mut dib = vec![0u8; 40 + 8];
        dib[0..4].copy_from_slice(&40u32.to_le_bytes());
        dib[4..8].copy_from_slice(&2i32.to_le_bytes());
        dib[8..12].copy_from_slice(&1i32.to_le_bytes());
        dib[14..16].copy_from_slice(&8u16.to_le_bytes());
        assert!(decode_dib(&dib, 16).is_none());
    }
}
