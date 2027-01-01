//! 音视频元数据与封面提取：供信息卡和降级卡片使用。

use std::path::Path;

use cpui::Bitmap;

#[derive(Clone, Debug, Default)]
pub(crate) struct MediaMeta {
    pub has_video: bool,
    pub width: Option<u32>,
    pub height: Option<u32>,
    /// 秒；0 表示未知。
    pub duration: f64,
    pub video_codec: Option<String>,
    pub audio_codec: Option<String>,
    pub sample_rate: Option<u32>,
    pub channels: Option<u32>,
    pub container: Option<String>,
    pub title: Option<String>,
    pub artist: Option<String>,
}

impl MediaMeta {
    pub(super) fn from_filmcraft(info: &filmcraft_media::MediaInfo) -> MediaMeta {
        let video = info.video.as_ref();
        let audio = info.audio();
        MediaMeta {
            has_video: video.is_some(),
            width: video.map(|v| v.width),
            height: video.map(|v| v.height),
            duration: info.duration.seconds(),
            video_codec: video.map(|v| v.codec.clone()),
            audio_codec: audio.map(|a| a.codec.clone()),
            sample_rate: audio.map(|a| a.sample_rate),
            channels: audio.map(|a| a.channels),
            container: Some(info.container.clone()),
            ..MediaMeta::default()
        }
    }

    pub(super) fn kind_label(&self) -> &'static str {
        if self.has_video { "视频" } else { "音频" }
    }

    /// 用于信息卡的键值行。
    pub(super) fn rows(&self) -> Vec<(String, String)> {
        let mut rows = Vec::new();
        rows.push(("类型".into(), self.kind_label().to_string()));
        if self.duration > 0.0 {
            rows.push(("时长".into(), format_duration(self.duration)));
        }
        if let (Some(w), Some(h)) = (self.width, self.height) {
            rows.push(("分辨率".into(), format!("{w} × {h}")));
        }
        if let Some(v) = &self.video_codec {
            rows.push(("视频编码".into(), v.clone()));
        }
        if let Some(a) = &self.audio_codec {
            let mut text = a.clone();
            if let (Some(rate), Some(ch)) = (self.sample_rate, self.channels) {
                text.push_str(&format!(" · {rate} Hz · {ch} 声道"));
            }
            rows.push(("音频编码".into(), text));
        }
        if let Some(c) = &self.container {
            rows.push(("容器".into(), c.clone()));
        }
        if let Some(t) = &self.title {
            rows.push(("标题".into(), t.clone()));
        }
        if let Some(a) = &self.artist {
            rows.push(("作者".into(), a.clone()));
        }
        rows
    }
}

pub(super) fn format_duration(secs: f64) -> String {
    if !secs.is_finite() || secs <= 0.0 {
        return "0:00".to_string();
    }
    let total = secs.round() as u64;
    let (h, m, s) = (total / 3600, (total % 3600) / 60, total % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// 把封面图解码成最长边不超过 180 px 的缩略位图，并限制原图分辨率与分配上限以防 OOM。
pub(super) fn decode_cover(bytes: &[u8]) -> Option<Bitmap> {
    use image::ImageDecoder;
    const MAX_COVER_SIDE: u32 = 8192;
    const MAX_COVER_PIXELS: u64 = 16_000_000;
    const MAX_COVER_ALLOC: u64 = 64 * 1024 * 1024;
    let mut reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .ok()?;
    let mut limits = image::Limits::default();
    limits.max_image_width = Some(MAX_COVER_SIDE);
    limits.max_image_height = Some(MAX_COVER_SIDE);
    limits.max_alloc = Some(MAX_COVER_ALLOC);
    reader.limits(limits);
    let decoder = reader.into_decoder().ok()?;
    let (w, h) = decoder.dimensions();
    if w == 0
        || h == 0
        || w > MAX_COVER_SIDE
        || h > MAX_COVER_SIDE
        || u64::from(w).saturating_mul(u64::from(h)) > MAX_COVER_PIXELS
    {
        return None;
    }
    let img = image::DynamicImage::from_decoder(decoder).ok()?;
    let scaled = if w > 180 || h > 180 {
        img.thumbnail(180, 180)
    } else {
        img
    };
    let rgba = scaled.to_rgba8();
    let (sw, sh) = rgba.dimensions();
    Bitmap::from_rgba(sw, sh, rgba.into_raw())
}

/// 尽力提取内嵌封面与标题/作者（MP3 ID3v2、FLAC PICTURE、MP4/M4A covr）。
pub(super) fn read_tags(
    path: &Path,
    ext: &str,
) -> (Option<Vec<u8>>, Option<String>, Option<String>) {
    match ext {
        "mp3" => read_id3(path),
        "flac" => read_flac(path),
        "mp4" | "m4a" | "m4v" | "mov" | "3gp" => read_mp4_covr(path),
        _ => (None, None, None),
    }
}

fn read_head_tail(path: &Path, head: u64, tail: u64) -> (Vec<u8>, u64, Vec<u8>) {
    use std::io::{Read, Seek, SeekFrom};
    let mut file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(_) => return (Vec::new(), 0, Vec::new()),
    };
    let total = file.metadata().map(|m| m.len()).unwrap_or(0);
    let mut hb = Vec::new();
    let _ = file.by_ref().take(head).read_to_end(&mut hb);
    let mut tb = Vec::new();
    if total > head {
        let start = total.saturating_sub(tail);
        if file.seek(SeekFrom::Start(start)).is_ok() {
            let _ = file.take(tail).read_to_end(&mut tb);
        }
    }
    (hb, total, tb)
}

fn read_id3(path: &Path) -> (Option<Vec<u8>>, Option<String>, Option<String>) {
    let (head, _, _) = read_head_tail(path, 2 << 20, 0);
    if head.len() < 10 || &head[..3] != b"ID3" {
        return (None, None, None);
    }
    let version = head[3];
    if version < 3 {
        return (None, None, None);
    }
    let size = syncsafe(&head[6..10]).unwrap_or(0) as usize;
    let end = (10 + size).min(head.len());
    let mut pos = 10;
    let mut cover = None;
    let mut title = None;
    let mut artist = None;
    while pos + 10 <= end {
        let id = &head[pos..pos + 4];
        if id.contains(&0) {
            break;
        }
        let frame_size = if version == 4 {
            syncsafe(&head[pos + 4..pos + 8]).unwrap_or(0) as usize
        } else {
            u32::from_be_bytes([head[pos + 4], head[pos + 5], head[pos + 6], head[pos + 7]])
                as usize
        };
        let data_start = pos + 10;
        let data_end = data_start.saturating_add(frame_size);
        if frame_size == 0 || data_end > end {
            break;
        }
        let data = &head[data_start..data_end];
        match id {
            b"TIT2" => title = id3_text(data),
            b"TPE1" => artist = id3_text(data),
            b"APIC" => {
                if let Some(img) = id3_apic(data) {
                    cover = Some(img);
                }
            }
            _ => {}
        }
        pos = data_end;
    }
    (cover, title, artist)
}

fn syncsafe(bytes: &[u8]) -> Option<u32> {
    if bytes.len() != 4 || bytes.iter().any(|b| b & 0x80 != 0) {
        return None;
    }
    Some(
        ((bytes[0] as u32) << 21)
            | ((bytes[1] as u32) << 14)
            | ((bytes[2] as u32) << 7)
            | bytes[3] as u32,
    )
}

fn id3_text(data: &[u8]) -> Option<String> {
    let (&enc, rest) = data.split_first()?;
    let text = decode_text(enc, rest);
    let trimmed = text.trim_matches(['\0', ' ']).to_string();
    (!trimmed.is_empty()).then_some(trimmed)
}

fn decode_text(enc: u8, bytes: &[u8]) -> String {
    match enc {
        0 => bytes.iter().map(|&b| b as char).collect(),
        1 => {
            if bytes.len() >= 2 && bytes[0] == 0xFF && bytes[1] == 0xFE {
                utf16(
                    bytes[2..]
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|c| u16::from_le_bytes(*c)),
                )
            } else if bytes.len() >= 2 && bytes[0] == 0xFE && bytes[1] == 0xFF {
                utf16(
                    bytes[2..]
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|c| u16::from_be_bytes(*c)),
                )
            } else {
                utf16(
                    bytes
                        .as_chunks::<2>()
                        .0
                        .iter()
                        .map(|c| u16::from_le_bytes(*c)),
                )
            }
        }
        2 => utf16(
            bytes
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_be_bytes(*c)),
        ),
        _ => String::from_utf8_lossy(bytes).into_owned(),
    }
}

fn utf16(units: impl Iterator<Item = u16>) -> String {
    let units: Vec<u16> = units.collect();
    String::from_utf16_lossy(&units)
}

fn id3_apic(data: &[u8]) -> Option<Vec<u8>> {
    let (&enc, mut rest) = data.split_first()?;
    // MIME 类型以 0 结尾
    let mime_end = rest.iter().position(|b| *b == 0)?;
    rest = &rest[mime_end + 1..];
    // 图片类型 1 字节
    rest = rest.get(1..)?;
    // 描述文字（按编码以 0 结尾）
    let desc_end = if enc == 1 || enc == 2 {
        let mut i = 0;
        while i + 1 < rest.len() {
            if rest[i] == 0 && rest[i + 1] == 0 {
                break;
            }
            i += 2;
        }
        (i + 2).min(rest.len())
    } else {
        rest.iter().position(|b| *b == 0)? + 1
    };
    let img = rest.get(desc_end..)?;
    (!img.is_empty()).then(|| img.to_vec())
}

fn read_flac(path: &Path) -> (Option<Vec<u8>>, Option<String>, Option<String>) {
    use std::io::Read;
    let mut file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(_) => return (None, None, None),
    };
    let mut head = Vec::new();
    let _ = file.by_ref().take(2 << 20).read_to_end(&mut head);
    if !head.starts_with(b"fLaC") {
        return (None, None, None);
    }
    let mut pos = 4;
    let mut cover = None;
    let mut title = None;
    let mut artist = None;
    while pos + 4 <= head.len() {
        let header = head[pos];
        let last = header & 0x80 != 0;
        let ty = header & 0x7f;
        let len = ((head[pos + 1] as usize) << 16)
            | ((head[pos + 2] as usize) << 8)
            | head[pos + 3] as usize;
        let start = pos + 4;
        let end = start.saturating_add(len);
        if end > head.len() {
            break;
        }
        let block = &head[start..end];
        match ty {
            4 => {
                if let Some((t, a)) = parse_vorbis_comment(block) {
                    title = title.or(t);
                    artist = artist.or(a);
                }
            }
            6 => {
                if let Some(img) = parse_flac_picture(block) {
                    cover = Some(img);
                }
            }
            _ => {}
        }
        if last {
            break;
        }
        pos = end;
    }
    (cover, title, artist)
}

fn parse_flac_picture(block: &[u8]) -> Option<Vec<u8>> {
    let take_u32 = |at: &mut usize| -> Option<u32> {
        let end = at.checked_add(4)?;
        let v = block.get(*at..end)?;
        *at = end;
        Some(u32::from_be_bytes([v[0], v[1], v[2], v[3]]))
    };
    let mut at = 0;
    take_u32(&mut at)?; // 图片类型
    let mime_len = take_u32(&mut at)? as usize;
    at = at.checked_add(mime_len)?;
    let desc_len = take_u32(&mut at)? as usize;
    at = at.checked_add(desc_len)?;
    let _width = take_u32(&mut at)?;
    let _height = take_u32(&mut at)?;
    let _depth = take_u32(&mut at)?;
    let _colors = take_u32(&mut at)?;
    let data_len = take_u32(&mut at)? as usize;
    let data = block.get(at..at.checked_add(data_len)?)?;
    (!data.is_empty()).then(|| data.to_vec())
}

fn parse_vorbis_comment(block: &[u8]) -> Option<(Option<String>, Option<String>)> {
    let mut at = 0usize;
    let len = block.get(0..4)?;
    let vendor_len = u32::from_le_bytes([len[0], len[1], len[2], len[3]]) as usize;
    at = at.checked_add(4)?.checked_add(vendor_len)?;
    let count_bytes = block.get(at..at.checked_add(4)?)?;
    let count = u32::from_le_bytes([
        count_bytes[0],
        count_bytes[1],
        count_bytes[2],
        count_bytes[3],
    ]);
    at = at.checked_add(4)?;
    let mut title = None;
    let mut artist = None;
    for _ in 0..count.min(256) {
        let l = block.get(at..at.checked_add(4)?)?;
        let n = u32::from_le_bytes([l[0], l[1], l[2], l[3]]) as usize;
        at = at.checked_add(4)?;
        let end = at.checked_add(n)?;
        let s = block.get(at..end)?;
        at = end;
        let text = String::from_utf8_lossy(s);
        if let Some((k, v)) = text.split_once('=') {
            if k.eq_ignore_ascii_case("title") && title.is_none() {
                title = Some(v.to_string());
            }
            if k.eq_ignore_ascii_case("artist") && artist.is_none() {
                artist = Some(v.to_string());
            }
        }
    }
    Some((title, artist))
}

fn read_mp4_covr(path: &Path) -> (Option<Vec<u8>>, Option<String>, Option<String>) {
    let (head, _, tail) = read_head_tail(path, 4 << 20, 4 << 20);
    for buf in [&head, &tail] {
        if let Some(img) = find_covr(buf) {
            return (Some(img), None, None);
        }
    }
    (None, None, None)
}

pub(super) fn find_covr(bytes: &[u8]) -> Option<Vec<u8>> {
    const MAX_COVR_WINDOW: usize = 4 << 20;
    const MAX_COVR_BOX: usize = 8 << 20;
    const MAX_COVR_CANDIDATES: usize = 32;
    let mut at = 0;
    let mut attempts = 0usize;
    let mut fallback_exhausted = false;
    while let Some(i) = find_bytes(&bytes[at..], b"covr") {
        if attempts >= MAX_COVR_CANDIDATES {
            break;
        }
        attempts += 1;
        let start = at + i;
        // 优先按标准 MP4 box 解析 `covr` -> `data`（8B box 头 + 4B type + 4B locale）。
        if start >= 4 {
            let box_size = u32::from_be_bytes([
                bytes[start - 4],
                bytes[start - 3],
                bytes[start - 2],
                bytes[start - 1],
            ]) as usize;
            if (16..=MAX_COVR_BOX).contains(&box_size)
                && let Some(covr_end) = (start - 4).checked_add(box_size)
                && covr_end <= bytes.len()
            {
                let covr_body = &bytes[start + 4..covr_end];
                if let Some(dpos) = find_bytes(covr_body, b"data")
                    && dpos >= 4
                {
                    let sub_start = dpos - 4;
                    let data_size = u32::from_be_bytes([
                        covr_body[sub_start],
                        covr_body[sub_start + 1],
                        covr_body[sub_start + 2],
                        covr_body[sub_start + 3],
                    ]) as usize;
                    if data_size >= 16
                        && let Some(sub_end) = sub_start.checked_add(data_size)
                        && sub_end <= covr_body.len()
                    {
                        let img = &covr_body[sub_start + 16..sub_end];
                        if !img.is_empty() {
                            return Some(img.to_vec());
                        }
                    }
                }
            }
        }
        // 非标准布局兜底：在最多 4 MiB 窗口内查找完整 JPEG 或 PNG；覆盖到末尾仍未找到则不再重复扫描。
        if !fallback_exhausted {
            let window_end = start.saturating_add(MAX_COVR_WINDOW).min(bytes.len());
            let window = &bytes[start..window_end];
            if let Some(j) = find_bytes(window, &[0xFF, 0xD8, 0xFF]) {
                let img = &window[j..];
                if img.len() > 2
                    && let Some(end) = find_bytes(&img[2..], &[0xFF, 0xD9])
                {
                    return Some(img[..end + 4].to_vec());
                }
            }
            if let Some(j) = find_bytes(window, b"\x89PNG\r\n\x1a\n") {
                let img = &window[j..];
                if let Some(iend) = find_bytes(img, b"IEND") {
                    let end = iend.saturating_add(8).min(img.len());
                    return Some(img[..end].to_vec());
                }
            }
            if window_end == bytes.len() {
                fallback_exhausted = true;
            }
        }
        at = start + 4;
        if at >= bytes.len() {
            break;
        }
    }
    None
}

fn find_bytes(hay: &[u8], needle: &[u8]) -> Option<usize> {
    if needle.is_empty() || needle.len() > hay.len() {
        return None;
    }
    hay.windows(needle.len()).position(|w| w == needle)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn repeated_covr_without_image_finishes_quickly() {
        let data = b"covr".repeat(256 * 1024); // 1 MiB
        let start = Instant::now();
        assert!(find_covr(&data).is_none());
        assert!(
            start.elapsed() < Duration::from_millis(500),
            "find_covr 耗时过长：{:?}",
            start.elapsed()
        );
    }

    #[test]
    fn malformed_flac_picture_with_max_mime_len_returns_none() {
        let mut block = Vec::new();
        block.extend_from_slice(&3u32.to_be_bytes()); // picture type
        block.extend_from_slice(&u32::MAX.to_be_bytes()); // mime_len
        block.extend_from_slice(&[0u8; 32]);
        assert!(parse_flac_picture(&block).is_none());
    }
}
