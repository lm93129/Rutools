//! PSD / PSB 合并图像解码：只读取文档末尾保存的合成图（不解析图层），
//! 支持 raw / PackBits RLE / ZIP 压缩，覆盖灰度、索引色、RGB 与 CMYK。

use std::io::Read;
use std::path::Path;

use flate2::read::ZlibDecoder;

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
    let data = std::fs::read(path).map_err(|error| format!("无法读取 PSD 文件：{error}"))?;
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
    // 颜色模式数据：索引色的调色板在这里。
    let color_len = reader.u32()? as usize;
    let palette = reader.take(color_len)?.to_vec();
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
    let planes = base + usize::from(channels > base);
    let mut planes_data: Vec<Vec<u8>> = Vec::with_capacity(planes);
    match compression {
        0 => {
            for channel in 0..channels {
                let plane_bytes = reader.take(
                    (width * height)
                        .checked_mul(bytes_per_sample)
                        .ok_or_else(|| "PSD 通道数据过大".to_string())?,
                )?;
                if channel < planes {
                    let mut plane = Vec::with_capacity(width * height);
                    for sample in plane_bytes.chunks_exact(bytes_per_sample) {
                        plane.push(sample[0]);
                    }
                    planes_data.push(plane);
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
            for channel in 0..channels {
                let mut plane =
                    Vec::with_capacity(if channel < planes { width * height } else { 0 });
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
                    if channel < planes {
                        row.fill(0);
                        unpack_bits(packed, &mut row)?;
                        for sample in row.chunks_exact(bytes_per_sample) {
                            plane.push(sample[0]);
                        }
                    }
                }
                if channel < planes {
                    planes_data.push(plane);
                }
            }
        }
        2 => {
            let plane_bytes = row_bytes
                .checked_mul(height)
                .ok_or_else(|| "PSD 通道数据过大".to_string())?;
            let expected = channels
                .checked_mul(plane_bytes)
                .ok_or_else(|| "PSD 图像数据过大".to_string())?;
            let remaining = &data[reader.pos..];
            let mut decoder = ZlibDecoder::new(remaining);
            let mut raw = Vec::with_capacity(expected.min(64 << 20));
            decoder
                .by_ref()
                .take(expected as u64 + 1)
                .read_to_end(&mut raw)
                .map_err(|error| format!("PSD 解压失败：{error}"))?;
            if raw.len() != expected {
                return Err("PSD ZIP 数据长度不符".to_string());
            }
            for channel in 0..planes {
                let start = channel * plane_bytes;
                let mut plane = Vec::with_capacity(width * height);
                for sample in raw[start..start + plane_bytes].chunks_exact(bytes_per_sample) {
                    plane.push(sample[0]);
                }
                planes_data.push(plane);
            }
        }
        3 => return Err("暂不支持带预测的 ZIP 压缩 PSD".to_string()),
        other => return Err(format!("未知的 PSD 压缩方式 {other}")),
    }

    let mut rgba = vec![255u8; width * height * 4];
    match mode {
        1 => {
            let gray = &planes_data[0];
            for (index, px) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let value = gray[index];
                px[0] = value;
                px[1] = value;
                px[2] = value;
            }
            if let Some(alpha) = planes_data.get(1) {
                for (index, px) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    px[3] = alpha[index];
                }
            }
        }
        2 => {
            let indices = &planes_data[0];
            if palette.len() < 3 {
                return Err("索引色 PSD 缺少调色板".to_string());
            }
            for (index, px) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let at = indices[index] as usize * 3;
                if at + 2 < palette.len() {
                    px[0] = palette[at];
                    px[1] = palette[at + 1];
                    px[2] = palette[at + 2];
                }
            }
            if let Some(alpha) = planes_data.get(1) {
                for (index, px) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                    px[3] = alpha[index];
                }
            }
        }
        3 => {
            let (red, green, blue) = (&planes_data[0], &planes_data[1], &planes_data[2]);
            let alpha = planes_data.get(3);
            for (index, px) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                px[0] = red[index];
                px[1] = green[index];
                px[2] = blue[index];
                if let Some(alpha) = alpha {
                    px[3] = alpha[index];
                }
            }
        }
        4 => {
            let (cyan, magenta, yellow, black) = (
                &planes_data[0],
                &planes_data[1],
                &planes_data[2],
                &planes_data[3],
            );
            // PSD 的 CMYK 数据是反相存储的（255 表示无油墨），按乘以 K 的近似换算成 RGB。
            for (index, px) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
                let k = black[index] as u32;
                px[0] = (cyan[index] as u32 * k / 255) as u8;
                px[1] = (magenta[index] as u32 * k / 255) as u8;
                px[2] = (yellow[index] as u32 * k / 255) as u8;
            }
        }
        _ => unreachable!(),
    }
    Ok(PsdImage {
        width: width as u32,
        height: height as u32,
        rgba,
    })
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
}
