//! 搜索结果的预览弹窗：文本前 64 KiB、常见图片解码为位图，以及其他结果的信息卡。
//! 磁盘读取和图片解码都在单一后台 worker 上完成，UI 只轮询结果。

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Condvar, Mutex};

use cpui::{Bitmap, Ui, Waker};

use crate::search::finder::FileKind;
use crate::search::launcher::{Hit, Target};
use crate::theme::{Tokens, font_px};

pub const TEXT_LIMIT: u64 = 64 * 1024;
const MAX_IMAGE_BYTES: u64 = 20 * 1024 * 1024;
const MAX_IMAGE_SIDE: u32 = 12_000;
const MAX_IMAGE_PIXELS: u64 = 48_000_000;
pub enum PreviewBody {
    Text {
        text: String,
        truncated: bool,
    },
    Image {
        bitmap: Bitmap,
        width: u32,
        height: u32,
    },
    Info {
        rows: Vec<(String, String)>,
    },
    Message(String),
}

pub struct PreviewState {
    pub title: String,
    pub subtitle: String,
    pub body: PreviewBody,
}

/// 一次搜索结果对应的预览身份。文件被改大小/时间后，搜索结果里的 subtitle 也会变化，
/// 因此可以用它作为轻量的刷新键，不需要在 UI 线程再读 metadata。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PreviewKey {
    key: String,
    title: String,
    subtitle: String,
}

impl PreviewKey {
    fn for_hit(hit: &Hit) -> Self {
        Self {
            key: format!(
                "{}\u{1f}{}\u{1f}{}\u{1f}{}",
                hit.id,
                hit.title,
                hit.subtitle,
                hit.tag.as_deref().unwrap_or("")
            ),
            title: hit.title.clone(),
            subtitle: hit.subtitle.clone(),
        }
    }
}

/// 非文件结果的信息卡：只使用已经构建好的 Hit 字段，不做磁盘 I/O。
pub fn info_for_hit(hit: &Hit) -> PreviewState {
    let mut rows = vec![
        (
            "类型".to_string(),
            hit.tag.as_deref().unwrap_or(hit.group.label()).to_string(),
        ),
        ("来源".to_string(), hit.group.label().to_string()),
    ];
    match &hit.target {
        Target::Bookmark { url, .. } => rows.push(("链接".to_string(), url.clone())),
        Target::File { path, .. } => {
            rows.push(("路径".to_string(), path.to_string_lossy().into_owned()))
        }
        Target::Window { title, .. } => rows.push(("窗口".to_string(), title.clone())),
        Target::Calc { value } => rows.push(("结果".to_string(), value.clone())),
        _ => {}
    }
    rows.push((
        "说明".to_string(),
        "该结果没有文件内容预览；按 Enter 或双击打开。".to_string(),
    ));
    PreviewState {
        title: hit.title.clone(),
        subtitle: hit.subtitle.clone(),
        body: PreviewBody::Info { rows },
    }
}

fn loading_state(hit: &Hit) -> PreviewState {
    PreviewState {
        title: hit.title.clone(),
        subtitle: hit.subtitle.clone(),
        body: PreviewBody::Message("正在加载预览…".to_string()),
    }
}

pub fn load(path: &Path) -> PreviewState {
    let meta = std::fs::metadata(path).ok();
    let is_dir = meta.as_ref().is_some_and(|m| m.is_dir());
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().to_string())
        .unwrap_or_else(|| path.to_string_lossy().to_string());
    let kind = FileKind::of(&name, is_dir);
    let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
    let size_text = if meta.is_some() {
        crate::search::launcher::format_file_size(size)
    } else {
        "未知大小".to_string()
    };
    let subtitle = format!(
        "{} · {}",
        kind.map_or("文件", FileKind::label),
        path.to_string_lossy()
    );
    let body = if is_dir {
        PreviewBody::Info {
            rows: vec![
                ("类型".to_string(), "文件夹".to_string()),
                ("路径".to_string(), path.to_string_lossy().into_owned()),
                (
                    "说明".to_string(),
                    "文件夹没有内容预览；按 Enter 或双击打开。".to_string(),
                ),
            ],
        }
    } else if is_supported_raster_image(&name) {
        load_image(path, size)
    } else if is_text_like(&name) {
        load_text(path)
    } else if kind == Some(FileKind::Image) {
        PreviewBody::Info {
            rows: vec![
                ("类型".to_string(), "图片".to_string()),
                ("路径".to_string(), path.to_string_lossy().into_owned()),
                (
                    "说明".to_string(),
                    "暂不支持该图片格式的内置预览（支持 PNG / JPG / GIF / BMP / ICO）；按 Enter 用默认应用打开。".to_string(),
                ),
            ],
        }
    } else {
        PreviewBody::Info {
            rows: vec![
                (
                    "类型".to_string(),
                    kind.map_or("文件", FileKind::label).to_string(),
                ),
                ("路径".to_string(), path.to_string_lossy().into_owned()),
                (
                    "说明".to_string(),
                    format!(
                        "暂不支持「{}」的内容预览；按 Enter 用默认应用打开。",
                        kind.map_or("该格式", FileKind::label)
                    ),
                ),
            ],
        }
    };
    PreviewState {
        title: name,
        subtitle: format!("{size_text} · {subtitle}"),
        body,
    }
}

fn is_supported_raster_image(name: &str) -> bool {
    let ext = Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    matches!(ext.as_str(), "png" | "jpg" | "jpeg" | "gif" | "bmp" | "ico")
}

fn is_text_like(name: &str) -> bool {
    let lower = name.to_ascii_lowercase();
    if matches!(
        lower.as_str(),
        ".gitignore"
            | ".gitattributes"
            | ".editorconfig"
            | ".env"
            | ".npmrc"
            | ".dockerignore"
            | "dockerfile"
            | "makefile"
            | "license"
            | "readme"
    ) || lower.starts_with(".env.")
    {
        return true;
    }
    let ext = Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_default();
    matches!(
        ext.as_str(),
        "txt"
            | "md"
            | "rst"
            | "log"
            | "json"
            | "jsonl"
            | "yaml"
            | "yml"
            | "toml"
            | "xml"
            | "svg"
            | "html"
            | "htm"
            | "css"
            | "scss"
            | "js"
            | "mjs"
            | "ts"
            | "tsx"
            | "jsx"
            | "rs"
            | "py"
            | "c"
            | "cpp"
            | "h"
            | "hpp"
            | "java"
            | "go"
            | "php"
            | "rb"
            | "swift"
            | "kt"
            | "sh"
            | "bat"
            | "ps1"
            | "sql"
            | "ini"
            | "cfg"
            | "csv"
            | "tsv"
            | "env"
            | "gitignore"
    )
}

/// 截断到 64KB 后避免把尾部多字节 UTF-8 字符切碎成乱码。
fn trim_incomplete_utf8_tail(bytes: &mut Vec<u8>) {
    let len = bytes.len();
    let check_start = len.saturating_sub(4);
    for tail in 1..=len.saturating_sub(check_start) {
        let idx = len - tail;
        let b = bytes[idx];
        if b < 0x80 {
            return;
        }
        if (b & 0xC0) != 0x80 {
            let expected = if (b & 0xE0) == 0xC0 {
                2
            } else if (b & 0xF0) == 0xE0 {
                3
            } else if (b & 0xF8) == 0xF0 {
                4
            } else {
                return;
            };
            if tail < expected {
                bytes.truncate(idx);
            }
            return;
        }
    }
}

fn load_text(path: &Path) -> PreviewBody {
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) => return PreviewBody::Message(format!("读取失败：{error}")),
    };
    let mut bytes = Vec::new();
    if let Err(error) = file.take(TEXT_LIMIT + 1).read_to_end(&mut bytes) {
        return PreviewBody::Message(format!("读取失败：{error}"));
    }
    let truncated = bytes.len() as u64 > TEXT_LIMIT;
    if truncated {
        bytes.truncate(TEXT_LIMIT as usize);
        trim_incomplete_utf8_tail(&mut bytes);
    }
    if bytes.contains(&0) {
        return PreviewBody::Message("看起来是二进制文件，无法按文本预览。".to_string());
    }
    let text = String::from_utf8_lossy(&bytes).into_owned();
    if text.is_empty() {
        return PreviewBody::Message("（空文件）".to_string());
    }
    PreviewBody::Text { text, truncated }
}

fn load_image(path: &Path, size_bytes: u64) -> PreviewBody {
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

/// 单一后台 worker 的任务。新任务会覆盖尚未开始的旧任务；正在解码的任务完成后，
/// 结果仍会通过 generation 校验丢弃，因此连续按方向键不会堆积线程。
struct PreviewJob {
    generation: u64,
    key: PreviewKey,
    path: PathBuf,
    cancel: Arc<AtomicBool>,
    waker: Waker,
}

struct PreviewResult {
    generation: u64,
    key: PreviewKey,
    state: PreviewState,
}

struct WorkerShared {
    job: Mutex<Option<PreviewJob>>,
    ready: Condvar,
}

struct PreviewWorker {
    shared: Arc<WorkerShared>,
    rx: Receiver<PreviewResult>,
}

impl PreviewWorker {
    fn new() -> Self {
        let shared = Arc::new(WorkerShared {
            job: Mutex::new(None),
            ready: Condvar::new(),
        });
        let (tx, rx) = mpsc::channel();
        let worker_shared = shared.clone();
        let _ = std::thread::Builder::new()
            .name("rutools-preview".into())
            .spawn(move || {
                loop {
                    let job = {
                        let mut guard = worker_shared.job.lock().unwrap_or_else(|e| e.into_inner());
                        loop {
                            if let Some(job) = guard.take() {
                                break job;
                            }
                            guard = worker_shared
                                .ready
                                .wait(guard)
                                .unwrap_or_else(|e| e.into_inner());
                        }
                    };
                    if job.cancel.load(Ordering::Relaxed) {
                        continue;
                    }
                    let title = job.key.title.clone();
                    let subtitle = job.key.subtitle.clone();
                    let state =
                        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| load(&job.path)))
                            .unwrap_or_else(|_| PreviewState {
                                title,
                                subtitle,
                                body: PreviewBody::Message(
                                    "预览失败：处理该文件时出错。".to_string(),
                                ),
                            });
                    if job.cancel.load(Ordering::Relaxed) {
                        continue;
                    }
                    let waker = job.waker.clone();
                    let result = PreviewResult {
                        generation: job.generation,
                        key: job.key,
                        state,
                    };
                    if tx.send(result).is_err() {
                        break;
                    }
                    waker.wake();
                }
            });
        Self { shared, rx }
    }

    fn submit(&self, job: PreviewJob) {
        let old = {
            let mut guard = self.shared.job.lock().unwrap_or_else(|e| e.into_inner());
            guard.replace(job)
        };
        if let Some(old) = old {
            old.cancel.store(true, Ordering::Relaxed);
        }
        self.shared.ready.notify_one();
    }

    fn try_recv(&self) -> Result<PreviewResult, TryRecvError> {
        self.rx.try_recv()
    }
}

/// 搜索结果预览弹窗的会话状态。State 持有它，三个搜索界面只负责绘制和派发。
pub struct InlinePreview {
    open: bool,
    target: Option<PreviewKey>,
    state: Option<PreviewState>,
    loading: bool,
    generation: u64,
    cancel: Option<Arc<AtomicBool>>,
    worker: PreviewWorker,
}

impl InlinePreview {
    pub fn new() -> Self {
        Self {
            open: false,
            target: None,
            state: None,
            loading: false,
            generation: 0,
            cancel: None,
            worker: PreviewWorker::new(),
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    pub fn state(&self) -> Option<&PreviewState> {
        self.state.as_ref()
    }

    pub fn loading(&self) -> bool {
        self.loading
    }

    /// 关闭并丢弃当前目标，下一次打开重新读取。
    pub fn close(&mut self) {
        self.open = false;
        self.loading = false;
        self.generation = self.generation.wrapping_add(1);
        if let Some(cancel) = self.cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        self.target = None;
        self.state = None;
    }

    /// Space：同一目标再按一次关闭，否则打开并加载。
    pub fn toggle_hit(&mut self, hit: &Hit, waker: Waker) {
        let key = PreviewKey::for_hit(hit);
        if self.open && self.target.as_ref() == Some(&key) {
            self.close();
        } else {
            self.show(hit, waker);
        }
    }

    /// 预览打开时，选择变化后跟随到新目标；选择消失则关闭。
    pub fn follow_hit(&mut self, hit: Option<&Hit>, waker: Waker) {
        if !self.open {
            return;
        }
        let Some(hit) = hit else {
            self.close();
            return;
        };
        if self.target.as_ref() == Some(&PreviewKey::for_hit(hit)) {
            return;
        }
        self.show(hit, waker);
    }

    fn show(&mut self, hit: &Hit, waker: Waker) {
        let key = PreviewKey::for_hit(hit);
        self.open = true;
        self.target = Some(key.clone());
        self.generation = self.generation.wrapping_add(1);
        if let Some(cancel) = self.cancel.take() {
            cancel.store(true, Ordering::Relaxed);
        }
        match &hit.target {
            Target::File { path, .. } => {
                self.loading = true;
                self.state = Some(loading_state(hit));
                let cancel = Arc::new(AtomicBool::new(false));
                self.cancel = Some(cancel.clone());
                self.worker.submit(PreviewJob {
                    generation: self.generation,
                    key,
                    path: path.clone(),
                    cancel,
                    waker,
                });
            }
            _ => {
                self.loading = false;
                self.state = Some(info_for_hit(hit));
            }
        }
    }

    /// 在 UI 线程轮询 worker；只接受仍属于当前打开目标和当前 generation 的结果。
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        loop {
            match self.worker.try_recv() {
                Ok(result) => {
                    if self.open
                        && self.loading
                        && result.generation == self.generation
                        && self.target.as_ref() == Some(&result.key)
                    {
                        self.state = Some(result.state);
                        self.loading = false;
                        changed = true;
                    }
                }
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    if self.loading {
                        self.loading = false;
                        if let Some(state) = self.state.as_mut() {
                            state.body = PreviewBody::Message("预览线程不可用".to_string());
                        }
                        changed = true;
                    }
                    break;
                }
            }
        }
        changed
    }
}

/// 预览弹窗：同一个窗口内的 CPUI 模态弹窗，居中显示，不再挤占列表宽度。
pub const PREVIEW_DIALOG_ID: &str = "search-preview";

pub fn render_preview_dialog(ui: &mut Ui<'_>, preview: &InlinePreview, t: &Tokens) -> bool {
    if !preview.is_open() {
        if ui.is_dialog_open(PREVIEW_DIALOG_ID) {
            ui.close_dialog(PREVIEW_DIALOG_ID);
        }
        return false;
    }
    ui.open_dialog(PREVIEW_DIALOG_ID);
    let title = preview
        .state()
        .map(|state| state.title.clone())
        .unwrap_or_else(|| "文件预览".to_string());
    let (_, window_h) = ui.window_size();
    let content_h = (window_h - 150.0).clamp(220.0, 420.0);
    let _ = ui.dialog(PREVIEW_DIALOG_ID).title(title).children(|ui| {
        let Some(state) = preview.state() else {
            ui.column()
                .w_fill()
                .h(content_h)
                .justify_center()
                .items_center()
                .children(|ui| {
                    ui.text("没有可预览的内容")
                        .text_size(font_px(10.0))
                        .text_color(t.muted);
                });
            return;
        };
        ui.column().w_fill().h(content_h).gap(6).children(|ui| {
            ui.text(state.subtitle.as_str())
                .text_size(font_px(9.0))
                .text_color(t.muted)
                .truncate();
            ui.separator();
            if preview.loading() {
                ui.column()
                    .w_fill()
                    .h_fill()
                    .justify_center()
                    .items_center()
                    .children(|ui| {
                        ui.text("正在加载预览…")
                            .text_size(font_px(10.0))
                            .text_color(t.muted);
                    });
            } else {
                match &state.body {
                    PreviewBody::Text { text, truncated } => {
                        if *truncated {
                            ui.text("仅显示前 64 KiB")
                                .text_size(font_px(9.0))
                                .text_color(t.muted);
                        }
                        ui.scroll().w_fill().h_fill().children(|ui| {
                            ui.text(text.as_str())
                                .text_size(font_px(10.0))
                                .text_color(t.text);
                        });
                    }
                    PreviewBody::Image {
                        bitmap,
                        width: original_width,
                        height: original_height,
                    } => {
                        let (bw, bh) = bitmap.size();
                        let max_w = 440.0;
                        let max_h = 300.0;
                        let scale = (max_w / bw.max(1) as f32)
                            .min(max_h / bh.max(1) as f32)
                            .min(1.0);
                        ui.scroll().w_fill().h_fill().children(|ui| {
                            ui.column().w_fill().items_center().gap(4).children(|ui| {
                                ui.image(bitmap)
                                    .size(
                                        (bw as f32 * scale).max(1.0),
                                        (bh as f32 * scale).max(1.0),
                                    )
                                    .alt(state.title.as_str());
                                ui.text(format!("原图 {original_width} × {original_height}"))
                                    .text_size(font_px(9.0))
                                    .text_color(t.muted);
                            });
                        });
                    }
                    PreviewBody::Info { rows } => {
                        ui.scroll().w_fill().h_fill().children(|ui| {
                            ui.column().w_fill().gap(5).children(|ui| {
                                for (key, value) in rows {
                                    ui.row().w_fill().items_start().gap(6).children(|ui| {
                                        ui.text(key.as_str())
                                            .w(42.0)
                                            .text_size(font_px(9.0))
                                            .text_color(t.muted);
                                        ui.text(value.as_str())
                                            .w_fill()
                                            .text_size(font_px(10.0))
                                            .text_color(t.text);
                                    });
                                }
                            });
                        });
                    }
                    PreviewBody::Message(message) => {
                        ui.column()
                            .w_fill()
                            .h_fill()
                            .justify_center()
                            .items_center()
                            .children(|ui| {
                                ui.text(message.as_str())
                                    .text_size(font_px(10.0))
                                    .text_color(t.text);
                            });
                    }
                }
            }
            ui.separator();
            ui.text("Space 关闭 · ↑↓ 切换 · Enter / 双击打开 · 点击外部关闭")
                .text_size(font_px(8.5))
                .text_color(t.muted)
                .truncate();
        });
    });
    ui.dialog_dismissed(PREVIEW_DIALOG_ID)
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use cpui::{App, Context, Key, Offscreen};

    use super::*;
    use crate::search::launcher::Group;
    use crate::theme::DEFAULT_THEME;

    fn sample_file_hit(path: &Path) -> Hit {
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

    fn wait_for_preview(preview: &mut InlinePreview) {
        let deadline = Instant::now() + Duration::from_secs(5);
        while preview.loading() && Instant::now() < deadline {
            preview.poll();
            std::thread::sleep(Duration::from_millis(5));
        }
        preview.poll();
    }

    #[test]
    fn text_preview_reads_utf8_and_truncates() {
        let dir = std::env::temp_dir().join(format!("rt-preview-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("note.txt");
        std::fs::write(&path, "你好\npreview").unwrap();
        let state = load(&path);
        assert_eq!(state.title, "note.txt");
        match state.body {
            PreviewBody::Text { text, truncated } => {
                assert!(!truncated);
                assert!(text.contains("preview"));
            }
            _ => panic!("应为文本预览"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unknown_format_is_info_card() {
        let state = load(Path::new("C:\\tmp\\archive.zip"));
        assert!(matches!(state.body, PreviewBody::Info { .. }));
    }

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

    #[test]
    fn dotfiles_svg_and_utf8_truncation_boundary() {
        let dir = std::env::temp_dir().join(format!("rt-preview-boundary-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let gitignore = dir.join(".gitignore");
        std::fs::write(&gitignore, "target/\n").unwrap();
        assert!(matches!(load(&gitignore).body, PreviewBody::Text { .. }));

        let env_local = dir.join(".env.local");
        std::fs::write(&env_local, "KEY=1\n").unwrap();
        assert!(matches!(load(&env_local).body, PreviewBody::Text { .. }));

        let svg = dir.join("icon.svg");
        std::fs::write(&svg, "<svg></svg>").unwrap();
        assert!(matches!(load(&svg).body, PreviewBody::Text { .. }));

        // 构造恰好在 64KB 处切断 3 字节中文字符的文件，确认截断后不出现替换字符 U+FFFD。
        let big = dir.join("big.txt");
        let mut content = String::from("a");
        while content.len() <= TEXT_LIMIT as usize + 12 {
            content.push('中');
        }
        std::fs::write(&big, content).unwrap();
        match load(&big).body {
            PreviewBody::Text { text, truncated } => {
                assert!(truncated);
                assert!(!text.contains('\u{FFFD}'));
            }
            _ => panic!("应为截断后的文本预览"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn inline_preview_loads_text_and_toggles_closed() {
        let dir = std::env::temp_dir().join(format!("rt-preview-inline-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("note.txt");
        std::fs::write(&path, "hello preview").unwrap();
        let hit = sample_file_hit(&path);
        let waker = Waker::new(|| {});
        let mut preview = InlinePreview::new();
        preview.toggle_hit(&hit, waker.clone());
        assert!(preview.is_open());
        wait_for_preview(&mut preview);
        assert!(!preview.loading());
        let state = preview.state().expect("preview state");
        assert_eq!(state.title, "note.txt");
        assert!(matches!(state.body, PreviewBody::Text { .. }));
        preview.toggle_hit(&hit, waker);
        assert!(!preview.is_open());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn inline_preview_latest_hit_wins() {
        let dir = std::env::temp_dir().join(format!("rt-preview-latest-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let a = dir.join("a.txt");
        let b = dir.join("b.txt");
        std::fs::write(&a, "first").unwrap();
        std::fs::write(&b, "second").unwrap();
        let waker = Waker::new(|| {});
        let mut preview = InlinePreview::new();
        preview.toggle_hit(&sample_file_hit(&a), waker.clone());
        preview.toggle_hit(&sample_file_hit(&b), waker);
        wait_for_preview(&mut preview);
        let state = preview.state().expect("preview state");
        assert_eq!(state.title, "b.txt");
        match &state.body {
            PreviewBody::Text { text, .. } => assert!(text.contains("second")),
            _ => panic!("应为最新文件的文本预览"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn inline_preview_follows_the_selected_hit_and_closes_when_selection_vanishes() {
        let dir = std::env::temp_dir().join(format!("rt-preview-follow-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let a = dir.join("a.txt");
        let b = dir.join("b.txt");
        std::fs::write(&a, "first").unwrap();
        std::fs::write(&b, "second").unwrap();
        let waker = Waker::new(|| {});
        let mut preview = InlinePreview::new();
        preview.toggle_hit(&sample_file_hit(&a), waker.clone());
        preview.follow_hit(Some(&sample_file_hit(&b)), waker.clone());
        wait_for_preview(&mut preview);
        assert_eq!(preview.state().expect("preview state").title, "b.txt");
        preview.follow_hit(None, waker);
        assert!(!preview.is_open());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn non_file_hit_shows_info_card_without_loading() {
        let hit = Hit {
            id: "bookmark:example".to_string(),
            group: Group::Bookmark,
            glyph: "书".to_string(),
            icon: None,
            title: "Example".to_string(),
            subtitle: "https://example.com".to_string(),
            tag: None,
            target: Target::Bookmark {
                url: "https://example.com".to_string(),
                title: "Example".to_string(),
            },
        };
        let mut preview = InlinePreview::new();
        preview.toggle_hit(&hit, Waker::new(|| {}));
        assert!(!preview.loading());
        assert!(matches!(
            preview.state().map(|s| &s.body),
            Some(PreviewBody::Info { .. })
        ));
    }

    struct PreviewDialogHarness {
        preview: InlinePreview,
        dismissed: bool,
    }

    impl App for PreviewDialogHarness {
        fn ui(&mut self, ui: &mut Ui<'_>) {
            let tokens = crate::theme::at(DEFAULT_THEME).tokens;
            if render_preview_dialog(ui, &self.preview, &tokens) {
                self.preview.close();
                self.dismissed = true;
            }
        }
    }

    #[test]
    fn preview_dialog_opens_and_escape_dismisses_it() {
        let hit = Hit {
            id: "bookmark:dialog".to_string(),
            group: Group::Bookmark,
            glyph: "书".to_string(),
            icon: None,
            title: "Example".to_string(),
            subtitle: "https://example.com".to_string(),
            tag: None,
            target: Target::Bookmark {
                url: "https://example.com".to_string(),
                title: "Example".to_string(),
            },
        };
        let mut preview = InlinePreview::new();
        preview.toggle_hit(&hit, Waker::new(|| {}));
        let mut app = PreviewDialogHarness {
            preview,
            dismissed: false,
        };
        let mut target = Offscreen::new(760.0, 560.0, 1.0).unwrap();
        let mut ctx = Context::new(crate::theme::at(DEFAULT_THEME).tokens.cpui());
        ctx.input.time = Some(Instant::now());
        let _ = ctx.frame(&mut target, &mut app);
        assert!(!app.dismissed);
        ctx.input.push_key(Key::Escape);
        ctx.input.time = Some(Instant::now() + Duration::from_millis(16));
        let _ = ctx.frame(&mut target, &mut app);
        assert!(app.dismissed);
        assert!(!app.preview.is_open());
    }
}
