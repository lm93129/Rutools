//! 摄像头拍照与录制：原生 MediaFoundation 采集，拍照存 PNG，录制存 GIF。
//!
//! 与浏览器版的差异：这里没有实时音视频编码器，录制输出的是无声 GIF 帧动画，
//! 帧率与时长都可控；页面里如实说明这一点。

use std::path::PathBuf;
use std::time::{Duration, Instant};

use cpui::{Bitmap, Ui};
use image::codecs::gif::GifEncoder;
use image::{Delay, RgbaImage};
use nokhwa::pixel_format::RgbFormat;
use nokhwa::utils::{ApiBackend, CameraIndex, RequestedFormat, RequestedFormatType};
use nokhwa::{Camera, query};

use crate::plugins::Page;
use crate::plugins::kit::{error, note, section, stat};
use crate::theme::{Tokens, font_px};

/// 预览最长边：太大只会拖慢 CPU 合成。
const PREVIEW_MAX: u32 = 420;
/// 录制帧率上限与总帧数上限，避免长时间占满内存。
const MAX_FPS: u32 = 12;
const MAX_FRAMES: usize = 120;

struct Device {
    index: u32,
    name: String,
}

struct Recording {
    frames: Vec<RgbaImage>,
    interval: Duration,
    last: Instant,
}

pub struct CameraPage {
    devices: Vec<Device>,
    scanned: bool,
    selected: usize,
    camera: Option<Camera>,
    preview: Option<Bitmap>,
    frame_size: (u32, u32),
    error: String,
    message: String,
    recording: Option<Recording>,
    fps: u32,
    last_grab: Instant,
}

impl CameraPage {
    pub fn new() -> Self {
        Self {
            devices: Vec::new(),
            scanned: false,
            selected: 0,
            camera: None,
            preview: None,
            frame_size: (0, 0),
            error: String::new(),
            message: String::new(),
            recording: None,
            fps: 8,
            last_grab: Instant::now(),
        }
    }

    fn scan(&mut self) {
        self.scanned = true;
        self.devices.clear();
        match query(ApiBackend::Auto) {
            Ok(list) => {
                for info in list {
                    let index = match info.index() {
                        CameraIndex::Index(i) => *i,
                        CameraIndex::String(_) => 0,
                    };
                    self.devices.push(Device {
                        index,
                        name: info.human_name(),
                    });
                }
                if self.devices.is_empty() {
                    self.error = "没有检测到摄像头，请确认设备已连接且未被其他程序独占".to_string();
                } else {
                    self.error.clear();
                }
            }
            Err(e) => {
                self.error = format!("枚举摄像头失败：{e}");
            }
        }
    }

    fn open(&mut self) {
        self.close();
        let Some(device) = self.devices.get(self.selected) else {
            self.error = "请先选择一个摄像头".to_string();
            return;
        };
        let format =
            RequestedFormat::new::<RgbFormat>(RequestedFormatType::AbsoluteHighestFrameRate);
        match Camera::new(CameraIndex::Index(device.index), format) {
            Ok(mut camera) => match camera.open_stream() {
                Ok(()) => {
                    self.error.clear();
                    self.message = format!("已打开 {}", device.name);
                    self.camera = Some(camera);
                }
                Err(e) => {
                    self.error = format!("打开视频流失败：{e}");
                }
            },
            Err(e) => {
                self.error = format!("无法打开摄像头：{e}");
            }
        }
    }

    fn close(&mut self) {
        if let Some(mut camera) = self.camera.take() {
            let _ = camera.stop_stream();
        }
        self.preview = None;
        self.frame_size = (0, 0);
    }

    /// 抓一帧 RGB 图；失败时写错误并关闭预览。
    fn grab(&mut self) -> Option<RgbaImage> {
        let camera = self.camera.as_mut()?;
        let buffer = match camera.frame() {
            Ok(buffer) => buffer,
            Err(e) => {
                self.error = format!("读取画面失败：{e}");
                self.camera = None;
                return None;
            }
        };
        let resolution = buffer.resolution();
        let image = match buffer.decode_image::<RgbFormat>() {
            Ok(image) => image,
            Err(e) => {
                self.error = format!("解码画面失败：{e}");
                return None;
            }
        };
        self.frame_size = (resolution.width_x, resolution.height_y);
        RgbaImage::from_raw(resolution.width_x, resolution.height_y, image.into_raw())
    }

    fn update_preview(&mut self) {
        if self.camera.is_none() {
            return;
        }
        if self.last_grab.elapsed() < Duration::from_millis(50) {
            return;
        }
        self.last_grab = Instant::now();
        if let Some(image) = self.grab() {
            let (w, h) = (image.width(), image.height());
            let scale = (w.max(h) as f32 / PREVIEW_MAX as f32).max(1.0);
            let (tw, th) = (
                (w as f32 / scale).round().max(1.0) as u32,
                (h as f32 / scale).round().max(1.0) as u32,
            );
            let resized =
                image::imageops::resize(&image, tw, th, image::imageops::FilterType::Triangle);
            self.preview = Bitmap::from_rgba(tw, th, resized.into_raw());
        }
    }

    /// 照片与录制的落盘目录：`%USERPROFILE%\Pictures\rutools`。
    fn output_dir() -> PathBuf {
        let home = std::env::var_os("USERPROFILE")
            .map(PathBuf::from)
            .unwrap_or_default();
        home.join("Pictures").join("rutools")
    }

    fn save_photo(&mut self) {
        let Some(image) = self.grab() else {
            return;
        };
        let dir = Self::output_dir();
        if let Err(e) = std::fs::create_dir_all(&dir) {
            self.error = format!("无法创建保存目录 {}：{e}", dir.display());
            return;
        }
        let name = format!("photo-{}.png", stamp());
        let path = dir.join(name);
        match image.save(&path) {
            Ok(()) => {
                self.error.clear();
                self.message = format!("已保存照片：{}", path.display());
            }
            Err(e) => self.error = format!("保存失败：{e}"),
        }
    }

    fn start_recording(&mut self) {
        if self.camera.is_none() {
            self.error = "请先打开摄像头".to_string();
            return;
        }
        self.recording = Some(Recording {
            frames: Vec::new(),
            interval: Duration::from_millis(1000 / self.fps.clamp(1, MAX_FPS) as u64),
            last: Instant::now(),
        });
        self.message = "录制中…再次点击结束并保存 GIF".to_string();
    }

    fn tick_recording(&mut self) {
        let Some(rec) = self.recording.as_mut() else {
            return;
        };
        if rec.frames.len() >= MAX_FRAMES {
            self.finish_recording();
            return;
        }
        if rec.last.elapsed() < rec.interval {
            return;
        }
        rec.last = Instant::now();
        if let (Some(image), Some(rec)) = (self.grab(), self.recording.as_mut()) {
            rec.frames.push(image);
        }
    }

    fn finish_recording(&mut self) {
        let Some(rec) = self.recording.take() else {
            return;
        };
        if rec.frames.is_empty() {
            self.error = "没有采集到画面，未保存".to_string();
            return;
        }
        let dir = Self::output_dir();
        if let Err(e) = std::fs::create_dir_all(&dir) {
            self.error = format!("无法创建保存目录 {}：{e}", dir.display());
            return;
        }
        let path = dir.join(format!("record-{}.gif", stamp()));
        let file = match std::fs::File::create(&path) {
            Ok(file) => file,
            Err(e) => {
                self.error = format!("无法写入 {}：{e}", path.display());
                return;
            }
        };
        let mut encoder = GifEncoder::new(file);
        let delay = Delay::from_saturating_duration(rec.interval);
        let result = encoder.encode_frames(
            rec.frames
                .iter()
                .map(|frame| image::Frame::from_parts(frame.clone(), 0, 0, delay)),
        );
        match result {
            Ok(()) => {
                self.error.clear();
                self.message = format!("已保存 {} 帧 GIF：{}", rec.frames.len(), path.display());
            }
            Err(e) => self.error = format!("编码 GIF 失败：{e}"),
        }
    }
}

impl Page for CameraPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        if !self.scanned {
            self.scan();
        }
        self.update_preview();
        self.tick_recording();
        if self.camera.is_some() || self.recording.is_some() {
            ui.request_repaint_after(Duration::from_millis(40));
        }

        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                if ui.button("刷新设备").ghost().small().clicked() {
                    self.scan();
                    ui.request_repaint();
                }
                if self.devices.is_empty() {
                    ui.text("未发现摄像头")
                        .text_size(font_px(10.0))
                        .text_color(t.muted);
                } else {
                    let labels: Vec<String> = self
                        .devices
                        .iter()
                        .enumerate()
                        .map(|(i, device)| {
                            if device.name.is_empty() {
                                format!("摄像头 {}", i + 1)
                            } else {
                                device.name.clone()
                            }
                        })
                        .collect();
                    let mut pick = None;
                    for (i, label) in labels.iter().enumerate() {
                        if crate::plugins::kit::chip(ui, t, label, self.selected == i) {
                            pick = Some(i);
                        }
                    }
                    if let Some(i) = pick {
                        self.selected = i;
                        self.open();
                        ui.request_repaint();
                    }
                }
            });
            error(ui, t, &self.error);
            ui.row().w_fill().gap(12).children(|ui| {
                ui.column().w_fill().gap(8).children(|ui| {
                    ui.row().items_center().gap(8).children(|ui| {
                        if self.camera.is_some() {
                            if ui.button("关闭预览").small().clicked() {
                                self.close();
                                ui.request_repaint();
                            }
                        } else if ui.button("打开摄像头").primary().small().clicked() {
                            self.open();
                            ui.request_repaint();
                        }
                        if ui.button("拍照").small().clicked() {
                            self.save_photo();
                        }
                        let recording = self.recording.is_some();
                        let label = if recording {
                            "结束录制"
                        } else {
                            "开始录制"
                        };
                        if ui.button(label).small().clicked() {
                            if recording {
                                self.finish_recording();
                            } else {
                                self.start_recording();
                            }
                            ui.request_repaint();
                        }
                    });
                    ui.row().items_center().gap(6).children(|ui| {
                        ui.text("录制帧率")
                            .text_size(font_px(10.0))
                            .text_color(t.muted);
                        for fps in [4u32, 8, 12] {
                            if crate::plugins::kit::chip(
                                ui,
                                t,
                                &format!("{fps} fps"),
                                self.fps == fps,
                            ) {
                                self.fps = fps;
                            }
                        }
                        ui.spacer();
                        if self.recording.is_some() {
                            let count =
                                self.recording.as_ref().map(|r| r.frames.len()).unwrap_or(0);
                            stat(ui, t, &format!("已采集 {count}/{MAX_FRAMES} 帧"));
                        }
                    });
                    if !self.message.is_empty() {
                        ui.text(&self.message)
                            .text_size(font_px(10.0))
                            .text_color(t.link);
                    }
                    if self.frame_size.0 > 0 {
                        stat(
                            ui,
                            t,
                            &format!("采集分辨率 {}×{}", self.frame_size.0, self.frame_size.1),
                        );
                    }
                    section(ui, t, "说明");
                    note(ui, t, "拍照保存为 PNG，录制保存为无声 GIF（最多 120 帧）。");
                    note(ui, t, "文件写入「图片\\rutools」目录，路径会显示在上方。");
                });
                ui.column()
                    .w_fill()
                    .h_fill()
                    .items_center()
                    .justify_center()
                    .gap(6)
                    .children(|ui| {
                        t.card(ui.column().p(8), t.radius).children(|ui| {
                            if let Some(bitmap) = &self.preview {
                                ui.image(bitmap)
                                    .size(PREVIEW_MAX as f32, PREVIEW_MAX as f32 * 0.75);
                            } else {
                                ui.row()
                                    .size(PREVIEW_MAX as f32, 240.0)
                                    .justify_center()
                                    .items_center()
                                    .children(|ui| {
                                        ui.text("预览区域")
                                            .text_size(font_px(11.0))
                                            .text_color(t.muted);
                                    });
                            }
                        });
                        stat(
                            ui,
                            t,
                            if self.camera.is_some() {
                                "实时预览"
                            } else {
                                "未打开摄像头"
                            },
                        );
                    });
            });
        });
    }
}

fn stamp() -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default();
    format!("{}", now.as_secs())
}

pub fn page() -> Box<dyn Page> {
    Box::new(CameraPage::new())
}
