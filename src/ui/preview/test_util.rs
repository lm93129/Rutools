//! 预览模块测试共用辅助：构造文件命中、等待后台加载、渲染弹窗的测试 harness。

use std::path::Path;
use std::time::{Duration, Instant};

use cpui::{App, Ui};

use super::{InlinePreview, render_preview_dialog};
use crate::search::launcher::{Group, Hit, Target};
use crate::theme::DEFAULT_THEME;

pub(super) fn sample_file_hit(path: &Path) -> Hit {
    Hit {
        id: format!("file:{}", path.to_string_lossy()),
        group: Group::File,
        glyph: "件".to_string(),
        icon: None,
        title: path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default(),
        subtitle: "1 B · 测试目录".to_string(),
        tag: Some("文档".to_string()),
        target: Target::File {
            path: path.to_path_buf(),
            is_dir: false,
        },
    }
}

/// 生成 `seconds` 秒、8 kHz 单声道 16-bit PCM 的正弦波 WAV，供媒体预览测试使用。
pub(super) fn write_tone_wav(path: &Path, seconds: u32) {
    let rate = 8000u32;
    let samples = rate * seconds;
    let data_len = samples * 2;
    let mut bytes = Vec::with_capacity(44 + data_len as usize);
    bytes.extend_from_slice(b"RIFF");
    bytes.extend_from_slice(&(36 + data_len).to_le_bytes());
    bytes.extend_from_slice(b"WAVEfmt ");
    bytes.extend_from_slice(&16u32.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&1u16.to_le_bytes());
    bytes.extend_from_slice(&rate.to_le_bytes());
    bytes.extend_from_slice(&(rate * 2).to_le_bytes());
    bytes.extend_from_slice(&2u16.to_le_bytes());
    bytes.extend_from_slice(&16u16.to_le_bytes());
    bytes.extend_from_slice(b"data");
    bytes.extend_from_slice(&data_len.to_le_bytes());
    for i in 0..samples {
        let v = ((i * 4) as f32 * std::f32::consts::TAU / rate as f32).sin() * 4000.0;
        bytes.extend_from_slice(&(v as i16).to_le_bytes());
    }
    std::fs::write(path, bytes).unwrap();
}

pub(super) fn wait_for_preview(preview: &mut InlinePreview) {
    let deadline = Instant::now() + Duration::from_secs(5);
    while preview.loading() && Instant::now() < deadline {
        preview.poll();
        std::thread::sleep(Duration::from_millis(5));
    }
    preview.poll();
}

pub(super) struct PreviewDialogHarness {
    pub(super) preview: InlinePreview,
    pub(super) dismissed: bool,
}

impl App for PreviewDialogHarness {
    fn ui(&mut self, ui: &mut Ui<'_>) {
        let tokens = crate::theme::at(DEFAULT_THEME).tokens;
        if render_preview_dialog(ui, &mut self.preview, &tokens) {
            self.preview.close();
            self.dismissed = true;
        }
    }
}

fn crc32(data: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &byte in data {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            let mask = (crc & 1).wrapping_neg();
            crc = (crc >> 1) ^ (0xEDB8_8320u32 & mask);
        }
    }
    !crc
}

/// 写一个只含存储条目（不压缩）的最小 ZIP，供压缩包与 OpenDocument 预览测试使用。
pub(super) fn stored_zip(path: &Path, entries: &[(&str, &[u8])]) {
    let mut data = Vec::new();
    let mut central = Vec::new();
    for (name, content) in entries {
        let name_bytes = name.as_bytes();
        let crc = crc32(content);
        let size = content.len() as u32;
        let offset = data.len() as u32;
        data.extend_from_slice(&0x0403_4b50u32.to_le_bytes());
        data.extend_from_slice(&20u16.to_le_bytes());
        data.extend_from_slice(&0x0800u16.to_le_bytes());
        data.extend_from_slice(&0u16.to_le_bytes());
        data.extend_from_slice(&0u16.to_le_bytes());
        data.extend_from_slice(&0u16.to_le_bytes());
        data.extend_from_slice(&crc.to_le_bytes());
        data.extend_from_slice(&size.to_le_bytes());
        data.extend_from_slice(&size.to_le_bytes());
        data.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        data.extend_from_slice(&0u16.to_le_bytes());
        data.extend_from_slice(name_bytes);
        data.extend_from_slice(content);

        central.extend_from_slice(&0x0201_4b50u32.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&20u16.to_le_bytes());
        central.extend_from_slice(&0x0800u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&crc.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&size.to_le_bytes());
        central.extend_from_slice(&(name_bytes.len() as u16).to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u16.to_le_bytes());
        central.extend_from_slice(&0u32.to_le_bytes());
        central.extend_from_slice(&offset.to_le_bytes());
        central.extend_from_slice(name_bytes);
    }
    let central_offset = data.len() as u32;
    let central_size = central.len() as u32;
    data.extend_from_slice(&central);
    data.extend_from_slice(&0x0605_4b50u32.to_le_bytes());
    data.extend_from_slice(&0u16.to_le_bytes());
    data.extend_from_slice(&0u16.to_le_bytes());
    data.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    data.extend_from_slice(&(entries.len() as u16).to_le_bytes());
    data.extend_from_slice(&central_size.to_le_bytes());
    data.extend_from_slice(&central_offset.to_le_bytes());
    data.extend_from_slice(&0u16.to_le_bytes());
    std::fs::write(path, data).unwrap();
}
