//! PSD / PSB 合并图像解码：只读取文档末尾保存的合成图（不解析图层），
//! 支持 raw / PackBits RLE / ZIP 压缩，覆盖灰度、索引色、RGB 与 CMYK。

use std::io::Read;
use std::path::Path;

use flate2::read::ZlibDecoder;

const MAX_FILE_BYTES: u64 = 20 * 1024 * 1024;
const MAX_ZIP_DECOMPRESS: usize = 256 * 1024 * 1024;

pub(super) struct PsdImage {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

struct Reader<'a> {
    data: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn take(&mut self, n: usize) -> Result<&'a [u8], String> {
        let end = self
            .pos
            .checked_add(n)
            .ok_or_else(|| "PSD 结构损坏".to_string())?;
        let slice = self
            .data
            .get(self.pos..end)
            .ok_or_else(|| "PSD 文件不完整".to_string())?;
        self.pos = end;
        Ok(slice)
    }

    fn u16(&mut self) -> Result<u16, String> {
        let bytes = self.take(2)?;
        Ok(u16::from_be_bytes([bytes[0], bytes[1]]))
    }

    fn u32(&mut self) -> Result<u32, String> {
        let bytes = self.take(4)?;
        Ok(u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]))
    }

    fn u64(&mut self) -> Result<u64, String> {
        let bytes = self.take(8)?;
        Ok(u64::from_be_bytes([
            bytes[0], bytes[1], bytes[2], bytes[3], bytes[4], bytes[5], bytes[6], bytes[7],
        ]))
    }

    fn skip(&mut self, n: u64) -> Result<(), String> {
        let n = usize::try_from(n).map_err(|_| "PSD 数据块过大".to_string())?;
        self.take(n).map(|_| ())
    }
}

pub(super) fn decode(path: &Path, max_side: u32, max_pixels: u64) -> Result<PsdImage, String> {
    let file =
        std::fs::File::open(path).map_err(|error| format!("无法读取 PSD 文件：{error}"))?;
    let mut data = Vec::new();
    file.take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut data)
        .map_err(|error| format!("无法读取 PSD 文件：{error}"))?;
    if data.len() as u64 > MAX_FILE_BYTES {
        return Err(
            "图片文件超过 20 MB，已跳过解码以防卡顿；请按 Enter 用系统看图打开。".to_string(),
        );
    }
    decode_bytes(&data, max_side, max_pixels)
}

fn decode_bytes(data: &[u8], max_side: u32, max_pixels: u64) -> Result<PsdImage, String> {
    let mut reader = Reader { data, pos: 0 };
    if reader.take(4)? != b"8BPS" {
        return Err("不是有效的 PSD 文件（缺少 8BPS 标识）".to_string());
    }
    let version = reader.u16()?;
    let psb = match version {
        1 => false,
        2 => true,
        other => return Err(format!("暂不支持 PSD 版本 {other}")),
    };
    reader.take(6)?; // 保留字段
    let channels = reader.u16()? as usize;
    let height = reader.u32()? as usize;
    let width = reader.u32()? as usize;
    let depth = reader.u16()?;
    let mode = reader.u16()?;
    if width == 0 || height == 0 {
        return Err("PSD 图像尺寸为 0".to_string());
    }
    let pixels = (width as u64).saturating_mul(height as u64);
    if width as u64 > max_side as u64 || height as u64 > max_side as u64 || pixels > max_pixels {
        return Err(format!(
            "图片分辨率过大（{width} × {height}），已跳过解码以防内存溢出；请按 Enter 用系统看图打开。"
        ));
    }
    if !(1..=56).contains(&channels) {
        return Err("PSD 通道数无效".to_string());
    }
    if depth != 8 && depth != 16 {
        return Err(format!("暂不支持 {depth} 位深的 PSD"));
    }
    // 基础通道数；RGB/灰度/索引色后面的第一个额外通道视为透明通道。
    let base = match mode {
        1 | 2 => 1,
        3 => 3,
        4 => 4,
        other => return Err(format!("暂不支持这种颜色模式的 PSD（模式 {other}）")),
    };
    if channels < base {
        return Err("PSD 通道数不足".to_string());
    }
    // 颜色模式数据：索引色的调色板在这里（零拷贝借用）。
    let color_len = reader.u32()? as usize;
    let palette = reader.take(color_len)?;
    // PSD 规范中索引色调色板采用非交错平面存储：256B R、256B G、256B B。
    if mode == 2 && palette.len() < 768 {
        return Err("索引色 PSD 调色板不完整".to_string());
    }
    // 图像资源（跳过）。
    let resources_len = reader.u32()?;
    reader.skip(resources_len as u64)?;
    // 图层与蒙版信息（跳过；合并图紧随其后）。
    let layer_len = if psb {
        reader.u64()?
    } else {
        reader.u32()? as u64
    };
    reader.skip(layer_len)?;

    let compression = reader.u16()?;
    let bytes_per_sample = (depth / 8) as usize;
    let row_bytes = width
        .checked_mul(bytes_per_sample)
        .ok_or_else(|| "PSD 行宽溢出".to_string())?;
    let pixel_count = width
        .checked_mul(height)
        .ok_or_else(|| "PSD 图像像素数溢出".to_string())?;
    let rgba_bytes = pixel_count
        .checked_mul(4)
        .ok_or_else(|| "PSD 图像数据过大".to_string())?;
    // CMYK 渲染只使用前 4 通道，避免白白解码未使用的第 5 通道。
    let planes = if mode == 4 {
        4
    } else {
        base + usize::from(channels > base)
    };
    // 逐平面直接写入目标 RGBA 缓冲，避免额外持有完整多通道 planes_data 造成双倍峰值内存。
    let mut rgba = vec![255u8; rgba_bytes];
    match compression {
        0 => {
            let plane_bytes = pixel_count
                .checked_mul(bytes_per_sample)
                .ok_or_else(|| "PSD 通道数据过大".to_string())?;
            for channel in 0..planes {
                let raw_plane = reader.take(plane_bytes)?;
                for (pixel_index, sample) in raw_plane.chunks_exact(bytes_per_sample).enumerate() {
                    write_plane_sample(mode, channel, palette, &mut rgba, pixel_index, sample[0]);
                }
            }
        }
        1 => {
            let entry = if psb { 4 } else { 2 };
            let total_rows = channels
                .checked_mul(height)
                .ok_or_else(|| "PSD 行数溢出".to_string())?;
            let table = reader.take(
                total_rows
                    .checked_mul(entry)
                    .ok_or_else(|| "PSD 行表过大".to_string())?,
            )?;
            let mut row = vec![0u8; row_bytes];
            for channel in 0..planes {
                for y in 0..height {
                    let offset = (channel * height + y) * entry;
                    let compressed_len = if psb {
                        u32::from_be_bytes([
                            table[offset],
                            table[offset + 1],
                            table[offset + 2],
                            table[offset + 3],
                        ]) as usize
                    } else {
                        u16::from_be_bytes([table[offset], table[offset + 1]]) as usize
                    };
                    let packed = reader.take(compressed_len)?;
                    row.fill(0);
                    unpack_bits(packed, &mut row)?;
                    let row_start = y * width;
                    for (x, sample) in row.chunks_exact(bytes_per_sample).enumerate() {
                        write_plane_sample(
                            mode,
                            channel,
                            palette,
                            &mut rgba,
                            row_start + x,
                            sample[0],
                        );
                    }
                }
            }
        }
        2 => {
            let plane_bytes = row_bytes
                .checked_mul(height)
                .ok_or_else(|| "PSD 通道数据过大".to_string())?;
            let needed = planes
                .checked_mul(plane_bytes)
                .ok_or_else(|| "PSD 图像数据过大".to_string())?;
            if needed > MAX_ZIP_DECOMPRESS {
                return Err("PSD ZIP 解压数据过大，已跳过解码以防内存溢出。".to_string());
            }
            let remaining = &data[reader.pos..];
            let mut limited = ZlibDecoder::new(remaining).take(needed as u64);
            let mut row_buf = vec![0u8; row_bytes];
            for channel in 0..planes {
                for y in 0..height {
                    limited.read_exact(&mut row_buf).map_err(|error| {
                        if error.kind() == std::io::ErrorKind::UnexpectedEof {
                            "PSD ZIP 数据长度不符".to_string()
                        } else {
                            format!("PSD 解压失败：{error}")
                        }
                    })?;
                    let row_start = y * width;
                    for (x, sample) in row_buf.chunks_exact(bytes_per_sample).enumerate() {
                        write_plane_sample(
                            mode,
                            channel,
                            palette,
                            &mut rgba,
                            row_start + x,
                            sample[0],
                        );
                    }
                }
            }
        }
        3 => return Err("暂不支持带预测的 ZIP 压缩 PSD".to_string()),
        other => return Err(format!("未知的 PSD 压缩方式 {other}")),
    }

    Ok(PsdImage {
        width: width as u32,
        height: height as u32,
        rgba,
    })
}

/// 将单通道样本就地写入 RGBA 缓冲；调用前已保证索引色调色板长度 >= 768 且 pixel_index 在界内。
fn write_plane_sample(
    mode: u16,
    channel: usize,
    palette: &[u8],
    rgba: &mut [u8],
    pixel_index: usize,
    value: u8,
) {
    let offset = pixel_index * 4;
    match mode {
        1 => {
            if channel == 0 {
                rgba[offset] = value;
                rgba[offset + 1] = value;
                rgba[offset + 2] = value;
            } else if channel == 1 {
                rgba[offset + 3] = value;
            }
        }
        2 => {
            if channel == 0 {
                let i = value as usize;
                rgba[offset] = palette[i];
                rgba[offset + 1] = palette[256 + i];
                rgba[offset + 2] = palette[512 + i];
            } else if channel == 1 {
                rgba[offset + 3] = value;
            }
        }
        3 => {
            if channel < 4 {
                rgba[offset + channel] = value;
            }
        }
        4 => {
            // PSD 的 CMYK 数据是反相存储的（255 表示无油墨），前 3 通道暂存 C/M/Y，第 4 通道按 K 换算。
            if channel < 3 {
                rgba[offset + channel] = value;
            } else if channel == 3 {
                let k = value as u32;
                rgba[offset] = (rgba[offset] as u32 * k / 255) as u8;
                rgba[offset + 1] = (rgba[offset + 1] as u32 * k / 255) as u8;
                rgba[offset + 2] = (rgba[offset + 2] as u32 * k / 255) as u8;
            }
        }
        _ => {}
    }
}

/// PackBits 解压：长度字节 n 大于等于 0 表示随后 n+1 个原始字节，
/// 小于 0（-128 除外）表示下一字节重复 1-n 次。
fn unpack_bits(source: &[u8], destination: &mut [u8]) -> Result<(), String> {
    let (mut input, mut output) = (0usize, 0usize);
    while output < destination.len() {
        let Some(&header) = source.get(input) else {
            return Err("PSD RLE 数据不完整".to_string());
        };
        input += 1;
        let control = header as i8;
        if control >= 0 {
            let count = control as usize + 1;
            let bytes = source
                .get(input..input + count)
                .ok_or_else(|| "PSD RLE 原始数据不完整".to_string())?;
            let room = (destination.len() - output).min(count);
            destination[output..output + room].copy_from_slice(&bytes[..room]);
            input += count;
            output += room;
        } else if control != -128 {
            let count = (1 - control as isize) as usize;
            let value = *source
                .get(input)
                .ok_or_else(|| "PSD RLE 重复数据不完整".to_string())?;
            input += 1;
            let room = (destination.len() - output).min(count);
            destination[output..output + room].fill(value);
            output += room;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn header(width: u32, height: u32, channels: u16, depth: u16, mode: u16) -> Vec<u8> {
        let mut out = b"8BPS".to_vec();
        out.extend_from_slice(&1u16.to_be_bytes());
        out.extend_from_slice(&[0u8; 6]);
        out.extend_from_slice(&channels.to_be_bytes());
        out.extend_from_slice(&height.to_be_bytes());
        out.extend_from_slice(&width.to_be_bytes());
        out.extend_from_slice(&depth.to_be_bytes());
        out.extend_from_slice(&mode.to_be_bytes());
        out
    }

    #[test]
    fn raw_rgb_psd_decodes() {
        let mut file = header(2, 1, 3, 8, 3);
        file.extend_from_slice(&0u32.to_be_bytes()); // 颜色模式数据
        file.extend_from_slice(&0u32.to_be_bytes()); // 图像资源
        file.extend_from_slice(&0u32.to_be_bytes()); // 图层与蒙版
        file.extend_from_slice(&0u16.to_be_bytes()); // 原始数据
        file.extend_from_slice(&[255, 0, 0, 255, 0, 0]);
        let image = decode_bytes(&file, 12_000, 48_000_000).unwrap();
        assert_eq!((image.width, image.height), (2, 1));
        assert_eq!(image.rgba, [255, 0, 0, 255, 0, 255, 0, 255]);
    }

    #[test]
    fn rle_rgb_psd_decodes() {
        let mut file = header(2, 1, 3, 8, 3);
        file.extend_from_slice(&[0u8; 12]);
        file.extend_from_slice(&1u16.to_be_bytes()); // PackBits RLE
        // 三个通道各一行，每行 2 字节：字面量压缩为 1 个长度字节 + 2 个字节。
        for _ in 0..3 {
            file.extend_from_slice(&3u16.to_be_bytes());
        }
        for row in [[255u8, 0], [0, 255], [0, 0]] {
            file.push(1);
            file.extend_from_slice(&row);
        }
        let image = decode_bytes(&file, 12_000, 48_000_000).unwrap();
        assert_eq!(image.rgba, [255, 0, 0, 255, 0, 255, 0, 255]);
    }

    #[test]
    fn oversized_psd_is_rejected_before_decoding() {
        let file = header(20_000, 1, 3, 8, 3);
        let error = decode_bytes(&file, 12_000, 48_000_000).err().unwrap();
        assert!(error.contains("分辨率过大"));
    }

    #[test]
    fn indexed_psd_uses_planar_palette() {
        let mut file = header(2, 1, 1, 8, 2);
        let mut palette = vec![0u8; 768];
        // 索引 0 = 红色，索引 1 = 绿色（平面存储：R[0..256], G[256..512], B[512..768]）
        palette[0] = 255;
        palette[256 + 1] = 255;
        file.extend_from_slice(&(palette.len() as u32).to_be_bytes());
        file.extend_from_slice(&palette);
        file.extend_from_slice(&0u32.to_be_bytes()); // 图像资源
        file.extend_from_slice(&0u32.to_be_bytes()); // 图层与蒙版
        file.extend_from_slice(&0u16.to_be_bytes()); // 原始数据
        file.extend_from_slice(&[0, 1]);
        let image = decode_bytes(&file, 12_000, 48_000_000).unwrap();
        assert_eq!(image.rgba, [255, 0, 0, 255, 0, 255, 0, 255]);
    }

    #[test]
    fn zip_psd_streams_needed_planes_and_rejects_truncated() {
        use flate2::Compression;
        use flate2::write::ZlibEncoder;
        use std::io::Write;

        let mut file = header(2, 1, 5, 16, 3);
        file.extend_from_slice(&[0u8; 12]);
        file.extend_from_slice(&2u16.to_be_bytes()); // ZIP
        // 5 通道 × 2 像素 × 2 字节（只取高字节）；RGB + A 只读前 4 通道。
        let mut raw = Vec::new();
        for high in [255u8, 0, 0, 200, 128] {
            raw.extend_from_slice(&[high, 0, 0, 0]);
        }
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
        enc.write_all(&raw).unwrap();
        let compressed = enc.finish().unwrap();
        file.extend_from_slice(&compressed);
        let image = decode_bytes(&file, 12_000, 48_000_000).unwrap();
        assert_eq!(image.rgba, [255, 0, 0, 200, 0, 0, 0, 0]);

        // 截断的 ZIP 流应返回长度不符错误。
        let mut bad = header(2, 1, 3, 8, 3);
        bad.extend_from_slice(&[0u8; 12]);
        bad.extend_from_slice(&2u16.to_be_bytes());
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
        enc.write_all(&[1, 2]).unwrap();
        bad.extend_from_slice(&enc.finish().unwrap());
        let err = decode_bytes(&bad, 12_000, 48_000_000).err().unwrap();
        assert!(err.contains("长度不符"), "实际错误：{err}");
    }

    #[test]
    fn cmyk_and_grayscale_alpha_psd_decode_in_place() {
        let mut cmyk = header(2, 1, 4, 8, 4);
        cmyk.extend_from_slice(&[0u8; 12]);
        cmyk.extend_from_slice(&0u16.to_be_bytes()); // raw
        // C, M, Y, K（各 2 像素）
        cmyk.extend_from_slice(&[255, 100, 200, 255, 0, 255, 255, 127]);
        let img = decode_bytes(&cmyk, 12_000, 48_000_000).unwrap();
        assert_eq!(
            img.rgba,
            [
                255,
                200,
                0,
                255,
                (100u32 * 127 / 255) as u8,
                (255u32 * 127 / 255) as u8,
                (255u32 * 127 / 255) as u8,
                255,
            ]
        );

        let mut ga = header(2, 1, 2, 8, 1);
        ga.extend_from_slice(&[0u8; 12]);
        ga.extend_from_slice(&0u16.to_be_bytes()); // raw
        ga.extend_from_slice(&[10, 200, 128, 64]);
        let img = decode_bytes(&ga, 12_000, 48_000_000).unwrap();
        assert_eq!(img.rgba, [10, 10, 10, 128, 200, 200, 200, 64]);
    }
}
