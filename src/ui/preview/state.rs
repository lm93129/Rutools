//! 预览会话状态机：按文件类型分派加载、管理后台 worker / PDF 会话，并轮询结果。
//!
//! 搜索界面只通过 `InlinePreview` 的打开/关闭/切换/跟随与 `poll` 交互；
//! 弹窗绘制在 `dialog.rs`，各类型的读取与渲染在对应的类型模块里。

use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Condvar, Mutex};

use cpui::{Bitmap, Waker};

use super::{
    archive, cert, email, font, hex, html, image, info, markdown, media, odf, pdf, pe, rtf, table,
    text,
};
use crate::search::finder::FileKind;
use crate::search::launcher::{Hit, Target};

pub enum PreviewBody {
    Text {
        text: String,
        truncated: bool,
    },
    Markdown {
        blocks: Vec<markdown::MdBlock>,
        truncated: bool,
    },
    Pdf {
        /// 每页的逻辑尺寸（DIP）；位图由 `PdfRuntime` 按可见页懒渲染并缓存。
        pages: Vec<pdf::PdfPageSize>,
        page_count: usize,
    },
    Image {
        bitmap: Bitmap,
        width: u32,
        height: u32,
    },
    Table {
        headers: Vec<String>,
        rows: Vec<Vec<String>>,
        widths: Vec<f32>,
        caption: String,
    },
    Email {
        headers: Vec<(String, String)>,
        body: String,
        attachments: Vec<String>,
        attachment_total: usize,
        truncated: bool,
    },
    Font {
        info: Vec<(String, String)>,
        samples: Vec<(u32, Bitmap)>,
    },
    /// HTML / RTF / OpenDocument 清洗后提取出的 Markdown 结构块。
    Document {
        blocks: Vec<markdown::MdBlock>,
        truncated: bool,
        notice: &'static str,
    },
    Archive {
        summary: String,
        rows: Vec<archive::ArchiveRow>,
        notes: Vec<String>,
    },
    /// 音视频预览或最终降级信息卡，动态帧与进度由 `MediaRuntime` 持有。
    Media {
        card: media::MediaCard,
    },
    /// 未知二进制的十六进制转储（文件开头若干字节）。
    Hex {
        text: String,
        total_size: u64,
        shown: usize,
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

fn loading_state(hit: &Hit) -> PreviewState {
    PreviewState {
        title: hit.title.clone(),
        subtitle: hit.subtitle.clone(),
        body: PreviewBody::Message("正在加载预览…".to_string()),
    }
}

/// 按文件类型分派加载；所有磁盘读取都在预览 worker 线程（或 PDF 会话线程）上完成。
#[cfg(test)]
pub fn load(path: &Path) -> PreviewState {
    load_with_cancel(path, &AtomicBool::new(false))
}

fn load_with_cancel(path: &Path, cancel: &AtomicBool) -> PreviewState {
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
    let body = if meta.is_none() {
        info::missing(path)
    } else if is_dir {
        info::directory(path, meta.as_ref())
    } else if image::is_supported(&name) {
        image::load(path, size)
    } else if markdown::is_markdown(&name) {
        markdown::load(path)
    } else if pdf::is_pdf(&name) {
        pdf::load(path)
    } else if font::is_font(&name) {
        font::load(path, size)
    } else if email::is_email(&name) {
        email::load(path, size)
    } else if table::is_table(&name) {
        table::load(path, size)
    } else if html::is_html(&name) {
        html::load(path, size)
    } else if rtf::is_rtf(&name) {
        rtf::load(path, size)
    } else if odf::is_odf(&name) {
        odf::load(path, size)
    } else if archive::is_archive(&name) {
        archive::load(path, &name, size, cancel)
    } else if text::is_text_like(&name) {
        text::load(path)
    } else if pe::is_pe_name(&name) {
        pe::load(path, &name)
    } else if cert::is_cert_name(&name) {
        cert::load(path)
    } else if kind == Some(FileKind::Image) {
        // 内置解码器仍不支持的图片格式（如 AI 矢量文件）按未知二进制降级。
        hex::load(path, size)
    } else {
        sniff_unknown(path, size)
    };
    PreviewState {
        title: name,
        subtitle: format!("{size_text} · {subtitle}"),
        body,
    }
}

/// 未知扩展名的降级分流：读开头 8 KiB 判断像文本还是二进制。
fn sniff_unknown(path: &Path, size: u64) -> PreviewBody {
    if size == 0 {
        return PreviewBody::Message("（空文件）".to_string());
    }
    let file = match std::fs::File::open(path) {
        Ok(file) => file,
        Err(error) => return PreviewBody::Message(format!("读取失败：{error}")),
    };
    let mut head = Vec::new();
    if let Err(error) = file.take(super::hex::HEX_LIMIT).read_to_end(&mut head) {
        return PreviewBody::Message(format!("读取失败：{error}"));
    }
    if text::looks_like_text(&head) {
        text::load(path)
    } else {
        hex::load(path, size)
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

enum WorkerOutcome {
    Ready(Box<PreviewState>),
    /// `.ts`/`.mod`/`.tod` 经后台内容嗅探确认为真实音视频流，交由 UI 线程拉起播放会话。
    Media(PathBuf),
}

struct PreviewResult {
    generation: u64,
    key: PreviewKey,
    outcome: WorkerOutcome,
    waker: Waker,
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
                    // 对可能为 TypeScript / go.mod 的扩展名在后台线程嗅探，避免阻塞主 UI 线程。
                    let is_media = media::is_ambiguous_media_path(&job.path)
                        && media::is_media_path(&job.path);
                    if job.cancel.load(Ordering::Relaxed) {
                        continue;
                    }
                    let outcome = if is_media {
                        WorkerOutcome::Media(job.path)
                    } else {
                        let title = job.key.title.clone();
                        let subtitle = job.key.subtitle.clone();
                        let state = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                            load_with_cancel(&job.path, &job.cancel)
                        }))
                        .unwrap_or_else(|_| PreviewState {
                            title,
                            subtitle,
                            body: PreviewBody::Message(
                                "预览失败：处理该文件时出错。".to_string(),
                            ),
                        });
                        WorkerOutcome::Ready(Box::new(state))
                    };
                    if job.cancel.load(Ordering::Relaxed) {
                        continue;
                    }
                    let waker = job.waker.clone();
                    let result = PreviewResult {
                        generation: job.generation,
                        key: job.key,
                        outcome,
                        waker: waker.clone(),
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
    /// 弹窗是否打开；绘制层（dialog）读取。
    pub(super) open: bool,
    target: Option<PreviewKey>,
    /// 当前预览内容；绘制层只读用于渲染，状态机在 poll 时更新。
    pub(super) state: Option<PreviewState>,
    /// 是否仍在等待首次加载；绘制层读取以显示加载态。
    pub(super) loading: bool,
    generation: u64,
    cancel: Option<Arc<AtomicBool>>,
    worker: PreviewWorker,
    /// PDF 懒渲染会话；绘制层可变借用它请求可见页并淘汰缓存。
    pub(super) pdf: pdf::PdfRuntime,
    /// 音视频播放会话；绘制层借用它绘制帧、控制条或信息卡。
    pub(super) media: media::MediaRuntime,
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
            pdf: pdf::PdfRuntime::new(),
            media: media::MediaRuntime::new(),
        }
    }

    pub fn is_open(&self) -> bool {
        self.open
    }

    #[cfg(test)]
    pub fn state(&self) -> Option<&PreviewState> {
        self.state.as_ref()
    }

    #[cfg(test)]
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
        self.pdf.reset();
        self.media.reset();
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
                if media::is_definite_media_path(path) {
                    // 确定音视频扩展名直接走独立播放会话；.ts/.mod/.tod 交给后台 worker 嗅探。
                    self.cancel = None;
                    self.pdf.reset();
                    self.media.start(path.clone(), waker);
                } else if pdf::is_pdf_path(path) {
                    // PDF 走独立的按需渲染会话：先读页数与页尺寸，滚动到可见页再渲染位图。
                    self.cancel = None;
                    self.media.reset();
                    self.pdf.start(path.clone(), waker);
                } else {
                    self.pdf.reset();
                    self.media.reset();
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
            }
            _ => {
                self.pdf.reset();
                self.media.reset();
                self.loading = false;
                self.state = Some(info::for_hit(hit));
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
                        match result.outcome {
                            WorkerOutcome::Ready(state) => {
                                self.state = Some(*state);
                                self.loading = false;
                            }
                            WorkerOutcome::Media(path) => {
                                self.cancel = None;
                                self.pdf.reset();
                                self.media.start(path, result.waker);
                            }
                        }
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
        if self.poll_pdf() {
            changed = true;
        }
        if self.poll_media() {
            changed = true;
        }
        changed
    }

    /// 处理 PDF 后台会话事件：打开完成、页面渲染完成或线程退出。
    fn poll_pdf(&mut self) -> bool {
        let mut changed = false;
        while let Some(event) = self.pdf.poll() {
            match event {
                pdf::PdfEventKind::Opened(result) => {
                    if self.loading {
                        if let Some(state) = self.state.as_mut() {
                            state.body = match result {
                                Ok(meta) => PreviewBody::Pdf {
                                    pages: meta.pages,
                                    page_count: meta.page_count,
                                },
                                Err(error) => PreviewBody::Message(error.message().to_string()),
                            };
                        }
                        self.loading = false;
                        changed = true;
                    }
                }
                pdf::PdfEventKind::Rendered => changed = true,
                pdf::PdfEventKind::Disconnected => {
                    if self.loading {
                        self.loading = false;
                        if let Some(state) = self.state.as_mut() {
                            state.body = PreviewBody::Message("预览线程不可用".to_string());
                        }
                    }
                    changed = true;
                }
            }
        }
        changed
    }

    /// 处理媒体会话事件：首次就绪结束 loading，引擎切换与最终降级更新卡片。
    fn poll_media(&mut self) -> bool {
        let mut changed = false;
        for event in self.media.poll() {
            match event {
                media::MediaPoll::Opened(card) => {
                    if let Some(state) = self.state.as_mut() {
                        state.body = PreviewBody::Media { card };
                    }
                    self.loading = false;
                    changed = true;
                }
                media::MediaPoll::Updated(card) => {
                    if let Some(state) = self.state.as_mut() {
                        state.body = PreviewBody::Media { card };
                    }
                    changed = true;
                }
                media::MediaPoll::Changed => changed = true,
            }
        }
        changed
    }
}

#[cfg(test)]
mod tests {
    use cpui::Waker;

    use super::*;
    use crate::search::launcher::Group;
    use crate::ui::preview::test_util::{sample_file_hit, wait_for_preview};

    #[test]
    fn unknown_binary_is_hex_preview() {
        let dir = std::env::temp_dir().join(format!("rt-preview-unknown-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("data.bin");
        std::fs::write(&path, b"PK\x03\x04\x14\x00\x00\x00\x08\x00").unwrap();
        let state = load(&path);
        assert!(
            matches!(state.body, PreviewBody::Hex { .. }),
            "未知二进制应为十六进制预览"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unknown_text_is_text_preview() {
        let dir =
            std::env::temp_dir().join(format!("rt-preview-unknown-text-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("script.custom");
        std::fs::write(&path, "hello unknown text\n").unwrap();
        let state = load(&path);
        assert!(
            matches!(state.body, PreviewBody::Text { .. }),
            "未知文本应为文本预览"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_file_is_info_card() {
        let state = load(Path::new("C:\\tmp\\no-such-rutools-preview-file.zip"));
        assert!(matches!(state.body, PreviewBody::Info { .. }));
    }

    #[test]
    fn pe_and_certificate_dispatch_to_info_cards() {
        let dir = std::env::temp_dir().join(format!("rt-preview-dispatch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join("tool.dll");
        std::fs::write(&exe, b"not pe").unwrap();
        assert!(matches!(load(&exe).body, PreviewBody::Info { .. }));
        let cert = dir.join("cert.cer");
        std::fs::write(&cert, b"not a certificate").unwrap();
        assert!(matches!(load(&cert).body, PreviewBody::Info { .. }));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn dotfiles_and_svg_dispatch_to_text() {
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
}
