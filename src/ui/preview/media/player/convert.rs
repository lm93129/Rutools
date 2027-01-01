//! 把 FilmCraft 的帧缩放并转换为 RGBA8（CPUI Bitmap 使用），CPU 并行。
//! 改编自 rustyfiles 的 rf-player convert.rs（MIT），输出通道顺序改为 RGBA。

use filmcraft_color::{Matrix, Range};
use rayon::prelude::*;

use super::source::{Frame, Planes};

struct Coeffs {
    y_off: f32,
    y_scale: f32,
    c_off: f32,
    c_scale: f32,
    rv: f32,
    gu: f32,
    gv: f32,
    bu: f32,
}

fn coeffs(frame: &Frame, bits: u32) -> Coeffs {
    let (kr, kb) = match frame.color.matrix {
        Matrix::Bt601 => Matrix::Bt601.kr_kb(),
        Matrix::Bt709 => Matrix::Bt709.kr_kb(),
        Matrix::Bt2020Ncl => Matrix::Bt2020Ncl.kr_kb(),
    };
    let kg = 1.0 - kr - kb;
    let max = ((1u32 << bits.clamp(8, 16)) - 1) as f32;
    let unit = (1u32 << bits.clamp(8, 16).saturating_sub(8)) as f32 / max;
    let (y_off, y_scale, c_off, c_scale) = match frame.color.range {
        Range::Limited => (
            16.0 * unit,
            1.0 / (219.0 * unit),
            128.0 * unit,
            1.0 / (224.0 * unit),
        ),
        Range::Full => (0.0, 1.0, 128.0 * unit, 1.0),
    };
    Coeffs {
        y_off,
        y_scale,
        c_off,
        c_scale,
        rv: 2.0 * (1.0 - kr),
        gu: -2.0 * kb * (1.0 - kb) / kg,
        gv: -2.0 * kr * (1.0 - kr) / kg,
        bu: 2.0 * (1.0 - kb),
    }
}

#[inline]
fn u8c(v: f32) -> u8 {
    (v * 255.0 + 0.5).clamp(0.0, 255.0) as u8
}

trait Plane: Sync {
    fn len(&self) -> usize;
    fn at(&self, i: usize) -> f32;
}

struct P8<'a>(&'a [u8]);
struct P16<'a>(&'a [u16], f32);

impl Plane for P8<'_> {
    fn len(&self) -> usize {
        self.0.len()
    }

    #[inline(always)]
    fn at(&self, i: usize) -> f32 {
        // SAFETY: 调用前已校验 i < len。
        unsafe { *self.0.get_unchecked(i) as f32 * (1.0 / 255.0) }
    }
}

impl Plane for P16<'_> {
    fn len(&self) -> usize {
        self.0.len()
    }

    #[inline(always)]
    fn at(&self, i: usize) -> f32 {
        // SAFETY: 调用前已校验 i < len。
        unsafe { *self.0.get_unchecked(i) as f32 * self.1 }
    }
}

const MAX_CONVERT_PIXELS: u64 = 33_177_600;

#[allow(clippy::too_many_arguments)]
fn yuv<P: Plane>(
    frame: &Frame,
    y: &P,
    u: &P,
    v: &P,
    shifts: (u32, u32),
    c: &Coeffs,
    w: u32,
    h: u32,
) -> Vec<u8> {
    let (fw, fh) = (frame.width as usize, frame.height as usize);
    let (sx, sy) = (shifts.0.min(16), shifts.1.min(16));
    let cw = (fw.saturating_add((1usize << sx) - 1)) >> sx;
    let ch = (fh.saturating_add((1usize << sy) - 1)) >> sy;
    let Some(out_len) = (w as usize)
        .checked_mul(h as usize)
        .and_then(|n| n.checked_mul(4))
    else {
        return Vec::new();
    };
    let mut out = vec![0u8; out_len];
    let Some(y_need) = fw.checked_mul(fh) else {
        return out;
    };
    let Some(c_need) = cw.checked_mul(ch) else {
        return out;
    };
    if fw == 0
        || fh == 0
        || cw == 0
        || ch == 0
        || w == 0
        || h == 0
        || y.len() < y_need
        || u.len() < c_need
        || v.len() < c_need
    {
        return out;
    }
    let (kx, ky) = (fw as f32 / w as f32, fh as f32 / h as f32);
    let cols: Vec<(usize, usize, f32, usize)> = (0..w as usize)
        .map(|ox| {
            let fx = ((ox as f32 + 0.5) * kx - 0.5).clamp(0.0, (fw - 1) as f32);
            let x0 = (fx as usize).min(fw - 1);
            let cx = ((((ox as f32 + 0.5) * kx) as usize).min(fw - 1)) >> sx;
            (x0, (x0 + 1).min(fw - 1), fx - x0 as f32, cx.min(cw - 1))
        })
        .collect();
    out.par_chunks_mut((w as usize) * 4)
        .enumerate()
        .for_each(|(oy, row)| {
            let fy = ((oy as f32 + 0.5) * ky - 0.5).clamp(0.0, (fh - 1) as f32);
            let y0 = (fy as usize).min(fh - 1);
            let (r0, r1) = (y0 * fw, (y0 + 1).min(fh - 1) * fw);
            let ty = fy - y0 as f32;
            let crow = (((((oy as f32 + 0.5) * ky) as usize).min(fh - 1)) >> sy).min(ch - 1) * cw;
            for (px, &(x0, x1, tx, cx)) in row.as_chunks_mut::<4>().0.iter_mut().zip(cols.iter()) {
                let top = y.at(r0 + x0) + (y.at(r0 + x1) - y.at(r0 + x0)) * tx;
                let bot = y.at(r1 + x0) + (y.at(r1 + x1) - y.at(r1 + x0)) * tx;
                let luma = (top + (bot - top) * ty - c.y_off) * c.y_scale;
                let cb = (u.at(crow + cx) - c.c_off) * c.c_scale;
                let cr = (v.at(crow + cx) - c.c_off) * c.c_scale;
                px[0] = u8c(luma + c.rv * cr);
                px[1] = u8c(luma + c.gu * cb + c.gv * cr);
                px[2] = u8c(luma + c.bu * cb);
                px[3] = 255;
            }
        });
    out
}

/// 把 `frame` 缩放转换为 `w`×`h` RGBA8（宽高比由调用方保证）。
pub fn to_rgba(frame: &Frame, w: u32, h: u32) -> Vec<u8> {
    let (w, h) = (w.max(1), h.max(1));
    if frame.width == 0 || frame.height == 0 {
        let len = (w as usize).saturating_mul(h as usize).saturating_mul(4);
        return vec![0u8; len];
    }
    // 缩小先在本尺寸转换再重采样，避免只读最近邻导致细线闪烁；超大帧跳过中间缓冲。
    let (iw, ih) = (frame.width.max(w), frame.height.max(h));
    let inter_pixels = u64::from(iw).saturating_mul(u64::from(ih));
    if (iw, ih) != (w, h)
        && inter_pixels <= MAX_CONVERT_PIXELS
        && let Some(small) = shrink(&convert(frame, iw, ih), (iw, ih), (w, h))
    {
        return small;
    }
    convert(frame, w, h)
}

/// 把 `rgba`（`from` 像素）按每个源像素加权重采样到 `to`。
fn shrink(rgba: &[u8], from: (u32, u32), to: (u32, u32)) -> Option<Vec<u8>> {
    use fast_image_resize::{FilterType, PixelType, ResizeAlg, ResizeOptions, Resizer, images};
    let src = images::ImageRef::new(from.0, from.1, rgba, PixelType::U8x4).ok()?;
    let mut dst = images::Image::new(to.0, to.1, PixelType::U8x4);
    let options = ResizeOptions::new()
        .resize_alg(ResizeAlg::Convolution(FilterType::CatmullRom))
        .use_alpha(false);
    Resizer::new().resize(&src, &mut dst, &options).ok()?;
    Some(dst.into_vec())
}

fn convert(frame: &Frame, w: u32, h: u32) -> Vec<u8> {
    match &frame.planes {
        Planes::Yuv8 { planes, chroma, .. } => {
            let c = coeffs(frame, 8);
            yuv(
                frame,
                &P8(&planes[0]),
                &P8(&planes[1]),
                &P8(&planes[2]),
                chroma.shifts(),
                &c,
                w,
                h,
            )
        }
        Planes::Yuv16 {
            planes,
            chroma,
            bits,
            ..
        } => {
            let c = coeffs(frame, *bits);
            let k = 1.0 / ((1u32 << (*bits).clamp(8, 16)) - 1) as f32;
            yuv(
                frame,
                &P16(&planes[0], k),
                &P16(&planes[1], k),
                &P16(&planes[2], k),
                chroma.shifts(),
                &c,
                w,
                h,
            )
        }
        Planes::Rgba8(d) => rgba(frame, w, h, d.len(), |i| {
            [
                d[i] as f32 / 255.0,
                d[i + 1] as f32 / 255.0,
                d[i + 2] as f32 / 255.0,
            ]
        }),
        Planes::RgbaF32(d) => rgba(frame, w, h, d.len(), |i| {
            let a = d[i + 3].max(1e-5);
            [
                (d[i] / a).max(0.0).powf(1.0 / 2.2),
                (d[i + 1] / a).max(0.0).powf(1.0 / 2.2),
                (d[i + 2] / a).max(0.0).powf(1.0 / 2.2),
            ]
        }),
    }
}

fn rgba(
    frame: &Frame,
    w: u32,
    h: u32,
    src_len: usize,
    at: impl Fn(usize) -> [f32; 3] + Sync,
) -> Vec<u8> {
    let (fw, fh) = (frame.width as usize, frame.height as usize);
    let Some(out_len) = (w as usize)
        .checked_mul(h as usize)
        .and_then(|n| n.checked_mul(4))
    else {
        return Vec::new();
    };
    let mut out = vec![0u8; out_len];
    let Some(src_need) = fw.checked_mul(fh).and_then(|n| n.checked_mul(4)) else {
        return out;
    };
    if fw == 0 || fh == 0 || w == 0 || h == 0 || src_len < src_need {
        return out;
    }
    out.par_chunks_mut((w as usize) * 4)
        .enumerate()
        .for_each(|(oy, row)| {
            let sy = (((oy as f32 + 0.5) * fh as f32 / h as f32) as usize).min(fh - 1);
            for ox in 0..w as usize {
                let sx = (((ox as f32 + 0.5) * fw as f32 / w as f32) as usize).min(fw - 1);
                let [r, g, b] = at((sy * fw + sx) * 4);
                let o = ox * 4;
                row[o] = u8c(r);
                row[o + 1] = u8c(g);
                row[o + 2] = u8c(b);
                row[o + 3] = 255;
            }
        });
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn malformed_frames_do_not_panic() {
        let zero = Frame {
            width: 0,
            height: 0,
            planes: Planes::Rgba8(Vec::new().into()),
            color: filmcraft_color::ColorInfo::default(),
            pts: 0.0,
        };
        assert_eq!(to_rgba(&zero, 2, 2).len(), 16);

        let truncated8 = Frame {
            width: 4,
            height: 4,
            planes: Planes::Rgba8(vec![1, 2, 3].into()),
            color: filmcraft_color::ColorInfo::default(),
            pts: 0.0,
        };
        assert_eq!(to_rgba(&truncated8, 2, 2).len(), 16);

        let truncated_f32 = Frame {
            width: 4,
            height: 4,
            planes: Planes::RgbaF32(vec![1.0, 2.0].into()),
            color: filmcraft_color::ColorInfo::default(),
            pts: 0.0,
        };
        assert_eq!(to_rgba(&truncated_f32, 2, 2).len(), 16);
    }

    #[test]
    fn yuv_handles_large_shifts_scaling_and_truncated_planes() {
        let frame = Frame {
            width: 4,
            height: 4,
            planes: Planes::Rgba8(Vec::new().into()),
            color: filmcraft_color::ColorInfo::default(),
            pts: 0.0,
        };
        let c8 = coeffs(&frame, 8);
        let y8 = vec![128u8; 16];
        let u8p = vec![128u8; 16];
        let v8p = vec![128u8; 16];
        // 超大 shift 必须安全夹紧而不发生移位溢出或越界。
        let big_shift = yuv(
            &frame,
            &P8(&y8),
            &P8(&u8p),
            &P8(&v8p),
            (100, 100),
            &c8,
            3,
            2,
        );
        assert_eq!(big_shift.len(), 3 * 2 * 4);
        // 正常 YUV8 缩放。
        let scaled8 = yuv(&frame, &P8(&y8), &P8(&u8p), &P8(&v8p), (1, 1), &c8, 6, 3);
        assert_eq!(scaled8.len(), 6 * 3 * 4);
        assert!(scaled8.as_chunks::<4>().0.iter().all(|px| px[3] == 255));
        // YUV16 缩放。
        let c16 = coeffs(&frame, 10);
        let k = 1.0 / 1023.0;
        let y16 = vec![512u16; 16];
        let u16p = vec![512u16; 4];
        let v16p = vec![512u16; 4];
        let scaled16 = yuv(
            &frame,
            &P16(&y16, k),
            &P16(&u16p, k),
            &P16(&v16p, k),
            (1, 1),
            &c16,
            2,
            2,
        );
        assert_eq!(scaled16.len(), 2 * 2 * 4);
        assert!(scaled16.as_chunks::<4>().0.iter().all(|px| px[3] == 255));
        // 截断平面应返回全零缓冲而不越界。
        let short = yuv(
            &frame,
            &P8(&[1, 2]),
            &P8(&[1]),
            &P8(&[1]),
            (1, 1),
            &c8,
            2,
            2,
        );
        assert_eq!(short, vec![0u8; 16]);
    }
}
