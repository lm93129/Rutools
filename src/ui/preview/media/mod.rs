//! 音视频预览：纯 Rust 路线（FilmCraft 解码 + WASAPI 输出），失败或过重时
//! 尝试 Windows Media Foundation（MFPlay）；两者都不行则展示可点击打开默认应用的信息卡。

mod com;
mod meta;
mod mfplay;
mod player;

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::time::{Duration, Instant};

use cpui::{Bitmap, Ui, Waker};

use self::meta::MediaMeta;
use self::player::{NullSink, Player, PlayerState, open_abortable, to_rgba, wasapi_sink};
use super::extension_lower;
use crate::theme::{Tokens, font_px};

/// 引擎标识。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Engine {
    FilmCraft,
    MediaFoundation,
    Unsupported,
}

pub(super) const UNSUPPORTED_MESSAGE: &str = "该编码暂不支持内置播放，点击用默认应用打开";

/// 展示给预览状态机的静态媒体卡片。
#[derive(Clone)]
pub(crate) struct MediaCard {
    pub meta: MediaMeta,
    pub engine: Engine,
    pub cover: Option<Bitmap>,
    pub rows: Vec<(String, String)>,
    /// 不支持时的提示文字。
    pub message: Option<String>,
    /// 降级原因的补充说明。
    pub detail: Option<String>,
}

pub(super) enum MediaPoll {
    /// 媒体首次就绪：预览状态机结束 loading。
    Opened(MediaCard),
    /// 元数据/引擎变化（例如切换到 Media Foundation 或最终不支持）。
    Updated(MediaCard),
    /// 帧或播放进度变化，仅需重绘。
    Changed,
}

/// 纯 Rust 路线识别的扩展名（ts、mod 另外按内容嗅探）。
const VIDEO_EXTS: &[&str] = &[
    "mp4", "m4v", "mov", "mkv", "webm", "avi", "wmv", "mxf", "mts", "m2ts", "m2t", "mpg", "mpeg",
    "vob", "m2v", "m1v", "mpv", "3gp", "y4m", "apv", "flv", "asf",
];
const AUDIO_EXTS: &[&str] = &[
    "wav", "wave", "bwf", "aif", "aiff", "mp3", "mp2", "m4a", "aac", "flac", "ogg", "opus", "wma",
];

/// 纯扩展名匹配（无磁盘 I/O）：确定的音视频扩展名（不含 `.ts`/`.mod`/`.tod`）。
pub(super) fn is_definite_media_path(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    let ext = ext.to_ascii_lowercase();
    VIDEO_EXTS.contains(&ext.as_str()) || AUDIO_EXTS.contains(&ext.as_str())
}

/// 纯扩展名匹配（无磁盘 I/O）：可能与源代码/配置冲突、需在后台线程嗅探内容的扩展名。
pub(super) fn is_ambiguous_media_path(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| matches!(ext.to_ascii_lowercase().as_str(), "ts" | "mod" | "tod"))
}

/// 文件名是否为待播放的媒体（`.ts` 与 `.mod`/`.tod` 需要看内容，避免误吞 TypeScript / Go 的 mod 文件）。
/// 注意：含磁盘读取，仅供后台线程或测试调用。
pub(super) fn is_media_path(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    match ext.to_ascii_lowercase().as_str() {
        "ts" => is_transport_stream(path),
        "mod" | "tod" => starts_mpeg_stream(path),
        _ => is_definite_media_path(path),
    }
}

fn is_video_ext_name(path: &Path) -> bool {
    let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    let ext = extension_lower(name);
    VIDEO_EXTS.contains(&ext.as_str()) || matches!(ext.as_str(), "ts" | "mod" | "tod")
}

fn is_transport_stream(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 377];
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    let n = file.read(&mut head).unwrap_or(0);
    n >= 188 && head[0] == 0x47 && (n < 189 || head[188] == 0x47)
}

fn starts_mpeg_stream(path: &Path) -> bool {
    use std::io::Read;
    let mut head = [0u8; 3];
    let Ok(mut file) = std::fs::File::open(path) else {
        return false;
    };
    file.read_exact(&mut head).is_ok() && head == [0, 0, 1]
}

/// 播放核心阶段。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Idle,
    Starting,
    FilmCraft,
    NeedMf,
    MfRunning,
    Unsupported,
}

enum Control {
    Toggle,
    Seek(f64),
    Stop,
}

enum WorkerEvent {
    Opened {
        meta: MediaMeta,
        cover: Option<Vec<u8>>,
    },
    /// 视频规格偏重：先尝试 MFPlay，失败还能退回纯 Rust。
    PreferFallback {
        meta: MediaMeta,
        cover: Option<Vec<u8>>,
    },
    Fallback {
        meta: MediaMeta,
        cover: Option<Vec<u8>>,
        reason: String,
    },
    Frame {
        bitmap: Bitmap,
        state: PlayerState,
    },
    Status(PlayerState),
}

/// 当前媒体的播放会话：一个操作系统的界面状态，配合后台解码线程或 MFPlay 会话。
pub(super) struct MediaRuntime {
    path: PathBuf,
    waker: Option<Waker>,
    events: Option<Receiver<WorkerEvent>>,
    control: Option<Sender<Control>>,
    abort: Option<Arc<AtomicBool>>,
    mf: Option<mfplay::MfPlay>,
    phase: Phase,
    meta: MediaMeta,
    cover: Option<Bitmap>,
    engine: Engine,
    frame: Option<Bitmap>,
    state: PlayerState,
    opened_once: bool,
    mf_ready: bool,
    allow_software_retry: bool,
    pending_card: Option<MediaCard>,
    detail: Option<String>,
    mf_wait_started: Option<Instant>,
    mf_play_started: Option<Instant>,
    mf_ever_played: bool,
    mf_user_paused: bool,
}

impl MediaRuntime {
    pub(super) fn new() -> Self {
        Self {
            path: PathBuf::new(),
            waker: None,
            events: None,
            control: None,
            abort: None,
            mf: None,
            phase: Phase::Idle,
            meta: MediaMeta::default(),
            cover: None,
            engine: Engine::FilmCraft,
            frame: None,
            state: PlayerState::default(),
            opened_once: false,
            mf_ready: false,
            allow_software_retry: false,
            pending_card: None,
            detail: None,
            mf_wait_started: None,
            mf_play_started: None,
            mf_ever_played: false,
            mf_user_paused: false,
        }
    }

    pub(super) fn reset(&mut self) {
        self.cleanup();
        *self = MediaRuntime::new();
    }

    fn cleanup(&mut self) {
        if let Some(abort) = self.abort.take() {
            abort.store(true, Ordering::Relaxed);
        }
        if let Some(control) = self.control.take() {
            let _ = control.send(Control::Stop);
        }
        self.events = None;
        if let Some(mut mf) = self.mf.take() {
            mf.shutdown();
        }
    }

    /// 为新的媒体目标启动纯 Rust 播放会话。
    pub(super) fn start(&mut self, path: PathBuf, waker: Waker) {
        self.reset();
        self.path = path;
        self.waker = Some(waker.clone());
        self.spawn_worker(false, waker);
    }

    fn stop_worker(&mut self) {
        if let Some(abort) = self.abort.take() {
            abort.store(true, Ordering::Relaxed);
        }
        if let Some(control) = self.control.take() {
            let _ = control.send(Control::Stop);
        }
        self.events = None;
    }

    fn spawn_worker(&mut self, prefer_software: bool, waker: Waker) {
        self.stop_worker();
        let (event_tx, event_rx) = mpsc::channel();
        let (control_tx, control_rx) = mpsc::channel();
        let abort = Arc::new(AtomicBool::new(false));
        let path = self.path.clone();
        let abort2 = abort.clone();
        let waker2 = waker.clone();
        let spawned = std::thread::Builder::new()
            .name("rutools-media".into())
            .spawn(move || {
                run_filmcraft(path, prefer_software, abort2, event_tx, control_rx, waker2);
            });
        if spawned.is_err() {
            self.phase = Phase::Unsupported;
            self.engine = Engine::Unsupported;
            self.detail = Some("无法创建媒体播放线程".to_string());
            self.pending_card = Some(self.card());
            return;
        }
        self.events = Some(event_rx);
        self.control = Some(control_tx);
        self.abort = Some(abort);
        self.phase = Phase::Starting;
        self.frame = None;
    }

    pub(super) fn poll(&mut self) -> Vec<MediaPoll> {
        let mut out = Vec::new();
        let mut batch = Vec::new();
        let mut disconnected = false;
        if let Some(rx) = &self.events {
            loop {
                match rx.try_recv() {
                    Ok(event) => batch.push(event),
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
        }
        for event in batch {
            self.handle_worker_event(event, &mut out);
        }
        if disconnected {
            self.events = None;
            self.control = None;
            if matches!(self.phase, Phase::Starting | Phase::FilmCraft) {
                self.enter_unsupported("媒体解码线程意外退出".to_string(), &mut out);
            }
        }
        if mfplay::take_click()
            && let Some(mf) = &mut self.mf
        {
            self.mf_user_paused = !mf.toggle();
        }
        let mf_info = self.mf.as_mut().map(|mf| {
            let became_ready = mf.poll();
            let st = mf.state();
            (
                became_ready,
                st,
                mf.duration(),
                mf.has_video(),
                mf.video_size(),
                mf.last_error().map(str::to_string),
            )
        });
        if let Some((became_ready, st, duration, has_video, size, error)) = mf_info {
            if let Some(error) = error {
                self.fail_mf(error, &mut out);
                return out;
            }
            if became_ready && !self.mf_ready {
                self.mf_ready = true;
                self.mf_play_started = Some(Instant::now());
                if self.meta.duration <= 0.0 && duration > 0.0 {
                    self.meta.duration = duration;
                }
                if self.meta.width.is_none() {
                    self.meta.width = size.0;
                    self.meta.height = size.1;
                }
                if has_video {
                    self.meta.has_video = true;
                }
                self.engine = Engine::MediaFoundation;
                let card = self.card();
                self.emit_card(card, &mut out);
            }
            if st.playing || st.position > 0.01 || st.ended {
                self.mf_ever_played = true;
            }
            if !self.mf_ever_played
                && !self.mf_user_paused
                && self.mf_ready
                && self
                    .mf_play_started
                    .is_some_and(|t| t.elapsed() > Duration::from_secs(4))
            {
                self.fail_mf("Media Foundation 无法播放该编码".to_string(), &mut out);
                return out;
            }
            if !self.mf_ready
                && self
                    .mf_wait_started
                    .is_some_and(|t| t.elapsed() > Duration::from_secs(8))
            {
                self.fail_mf("Media Foundation 打开超时".to_string(), &mut out);
                return out;
            }
            self.state = PlayerState {
                playing: st.playing,
                position: st.position,
                duration: st.duration,
                ended: st.ended,
            };
            if self.meta.duration <= 0.0 && st.duration > 0.0 {
                self.meta.duration = st.duration;
            }
        }
        if let Some(card) = self.pending_card.take() {
            self.emit_card(card, &mut out);
        }
        out
    }

    fn handle_worker_event(&mut self, event: WorkerEvent, out: &mut Vec<MediaPoll>) {
        match event {
            WorkerEvent::Opened { meta, cover } => {
                self.apply_meta(meta, cover);
                self.phase = Phase::FilmCraft;
                self.engine = Engine::FilmCraft;
                self.allow_software_retry = false;
                let card = self.card();
                self.emit_card(card, out);
            }
            WorkerEvent::PreferFallback { meta, cover } => {
                self.apply_meta(meta, cover);
                self.phase = Phase::NeedMf;
                self.engine = Engine::MediaFoundation;
                self.allow_software_retry = true;
                self.stop_worker();
                let card = self.card();
                self.emit_card(card, out);
            }
            WorkerEvent::Fallback {
                meta,
                cover,
                reason,
            } => {
                self.apply_meta(meta, cover);
                if is_video_ext_name(&self.path) {
                    self.meta.has_video = true;
                }
                self.phase = Phase::NeedMf; // 等 MFPlay 在 render 阶段真正创建
                self.engine = Engine::MediaFoundation;
                self.allow_software_retry = false;
                self.detail = Some(reason);
                self.stop_worker();
                let card = self.card();
                self.emit_card(card, out);
            }
            WorkerEvent::Frame { bitmap, state } => {
                self.frame = Some(bitmap);
                self.apply_state(state);
                out.push(MediaPoll::Changed);
            }
            WorkerEvent::Status(state) => {
                self.apply_state(state);
                out.push(MediaPoll::Changed);
            }
        }
    }

    fn apply_state(&mut self, state: PlayerState) {
        self.state = state;
        if state.duration > 0.0 {
            self.meta.duration = state.duration;
        }
    }

    fn apply_meta(&mut self, meta: MediaMeta, cover: Option<Vec<u8>>) {
        self.meta = meta;
        if self.cover.is_none() {
            self.cover = cover.as_deref().and_then(meta::decode_cover);
        }
        if self.meta.duration > 0.0 {
            self.state.duration = self.meta.duration;
        }
    }

    fn emit_card(&mut self, card: MediaCard, out: &mut Vec<MediaPoll>) {
        if self.opened_once {
            out.push(MediaPoll::Updated(card));
        } else {
            self.opened_once = true;
            out.push(MediaPoll::Opened(card));
        }
    }

    /// MFPlay 打开失败、超时或无法真正开始播放：按是否允许纯 Rust 重试决定降级方向。
    fn fail_mf(&mut self, reason: String, out: &mut Vec<MediaPoll>) {
        if let Some(mut mf) = self.mf.take() {
            mf.shutdown();
        }
        self.mf_ready = false;
        self.mf_ever_played = false;
        self.mf_user_paused = false;
        self.mf_play_started = None;
        self.mf_wait_started = None;
        if self.allow_software_retry {
            self.allow_software_retry = false;
            if let Some(waker) = self.waker.clone() {
                self.engine = Engine::FilmCraft;
                self.spawn_worker(true, waker);
                let card = self.card();
                self.emit_card(card, out);
                return;
            }
        }
        self.enter_unsupported(reason, out);
    }

    fn enter_unsupported(&mut self, reason: String, out: &mut Vec<MediaPoll>) {
        self.phase = Phase::Unsupported;
        self.engine = Engine::Unsupported;
        self.detail = Some(reason);
        let card = self.card();
        self.emit_card(card, out);
    }

    pub(super) fn card(&self) -> MediaCard {
        let mut rows = self.meta.rows();
        if self.engine != Engine::Unsupported {
            let label = match self.engine {
                Engine::FilmCraft => "FilmCraft（纯 Rust）",
                Engine::MediaFoundation => "Windows Media Foundation",
                Engine::Unsupported => "",
            };
            rows.push(("播放引擎".to_string(), label.to_string()));
        }
        MediaCard {
            meta: self.meta.clone(),
            engine: self.engine,
            cover: self.cover.clone(),
            rows,
            message: (self.engine == Engine::Unsupported).then(|| UNSUPPORTED_MESSAGE.to_string()),
            detail: self.detail.clone(),
        }
    }

    fn status(&self) -> (f64, f64, bool, bool) {
        if let Some(mf) = &self.mf {
            let st = mf.state();
            (
                st.position,
                self.meta.duration.max(st.duration),
                st.playing,
                st.ended,
            )
        } else {
            (
                self.state.position,
                self.meta.duration.max(self.state.duration),
                self.state.playing,
                self.state.ended,
            )
        }
    }

    fn has_video(&self) -> bool {
        if let Some(mf) = &self.mf {
            mf.has_video()
        } else {
            self.meta.has_video
        }
    }

    pub(super) fn toggle(&mut self) {
        match self.phase {
            Phase::FilmCraft => {
                if let Some(control) = &self.control {
                    let _ = control.send(Control::Toggle);
                }
            }
            Phase::MfRunning => {
                if let Some(mf) = &mut self.mf {
                    self.mf_user_paused = !mf.toggle();
                }
            }
            _ => {}
        }
    }

    pub(super) fn seek(&mut self, secs: f64) {
        match self.phase {
            Phase::FilmCraft => {
                if let Some(control) = &self.control {
                    let _ = control.send(Control::Seek(secs));
                }
                self.state.position = secs;
            }
            Phase::MfRunning => {
                if let Some(mf) = &mut self.mf {
                    mf.seek(secs);
                }
            }
            _ => {}
        }
    }

    /// 在 render 阶段按需创建 MFPlay 会话；返回 true 表示需要请求重绘。
    fn ensure_mfplay(&mut self, hwnd: isize, waker: Waker) -> bool {
        if self.phase != Phase::NeedMf || self.mf.is_some() || self.path.as_os_str().is_empty() {
            return false;
        }
        match mfplay::MfPlay::start(&self.path, hwnd, waker.clone()) {
            Ok(mf) => {
                self.mf = Some(mf);
                self.phase = Phase::MfRunning;
                self.mf_ready = false;
                self.mf_wait_started = Some(Instant::now());
                self.mf_play_started = None;
                self.mf_ever_played = false;
                self.mf_user_paused = false;
                true
            }
            Err(error) => {
                if self.allow_software_retry {
                    self.allow_software_retry = false;
                    self.engine = Engine::FilmCraft;
                    self.spawn_worker(true, waker);
                    self.pending_card = Some(self.card());
                } else {
                    self.phase = Phase::Unsupported;
                    self.engine = Engine::Unsupported;
                    self.detail = Some(format!("Media Foundation 无法打开：{error}"));
                    self.pending_card = Some(self.card());
                }
                true
            }
        }
    }

    fn open_external(&self, ui: &mut Ui<'_>) {
        if self.path.as_os_str().is_empty() {
            return;
        }
        if crate::platform::open_path(self.path.as_os_str()) {
            ui.toast("已用默认应用打开");
        } else {
            ui.toast("打开失败：请检查系统默认应用");
        }
    }

    fn frame(&self) -> Option<&Bitmap> {
        self.frame.as_ref()
    }
}

impl Drop for MediaRuntime {
    fn drop(&mut self) {
        self.cleanup();
    }
}

/// 视频区域最大显示尺寸（逻辑像素）。
const VIDEO_MAX_W: f32 = 680.0;
const VIDEO_MAX_H: f32 = 360.0;

fn video_display_size(width: Option<u32>, height: Option<u32>, panel_w: f32) -> (f32, f32) {
    let aspect = match (width, height) {
        (Some(w), Some(h)) if w > 0 && h > 0 => w as f32 / h as f32,
        _ => 16.0 / 9.0,
    };
    let max_w = (panel_w - 44.0).clamp(200.0, VIDEO_MAX_W);
    let w = max_w.min(VIDEO_MAX_H * aspect);
    let h = w / aspect;
    (w, h)
}

/// 预览位图的目标尺寸：不超过 680×360 且不放大原图。
fn target_bitmap_size(video: Option<&filmcraft_media::VideoStreamInfo>) -> (u32, u32) {
    let Some(v) = video else {
        return (1, 1);
    };
    let w = v.width.max(1) as f32;
    let h = v.height.max(1) as f32;
    let scale = (VIDEO_MAX_W / w).min(VIDEO_MAX_H / h).min(1.0);
    (
        (w * scale).round().max(1.0) as u32,
        (h * scale).round().max(1.0) as u32,
    )
}

fn prefer_mf(info: &filmcraft_media::MediaInfo) -> bool {
    let Some(v) = info.video.as_ref() else {
        return false;
    };
    let fps = v.frame_rate.as_f64();
    let fps = if fps.is_finite() && fps > 0.0 {
        fps
    } else {
        30.0
    };
    let pixels = f64::from(v.width) * f64::from(v.height);
    let codec = v.codec.to_ascii_uppercase();
    codec.contains("AV1")
        || pixels > 1920.0 * 1080.0
        || pixels * fps > 1920.0 * 1080.0 * 60.0 * 1.25
}

/// 纯 Rust 路线的工作线程：打开、探测、播放，失败时请求切换到 MFPlay。
fn run_filmcraft(
    path: PathBuf,
    prefer_software: bool,
    abort: Arc<AtomicBool>,
    events: Sender<WorkerEvent>,
    controls: Receiver<Control>,
    waker: Waker,
) {
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|s| s.to_ascii_lowercase())
        .unwrap_or_default();
    let media = match open_abortable(&path, abort.clone()) {
        Ok(media) => media,
        Err(error) => {
            let (cover, title, artist) = meta::read_tags(&path, &ext);
            let meta = MediaMeta {
                title,
                artist,
                ..MediaMeta::default()
            };
            if !abort.load(Ordering::Relaxed) {
                let _ = events.send(WorkerEvent::Fallback {
                    meta,
                    cover,
                    reason: format!("纯 Rust 无法打开该文件：{error}"),
                });
                waker.wake();
            }
            return;
        }
    };
    let info = media.info();
    let mut meta = MediaMeta::from_filmcraft(info);
    let (cover, title, artist) = meta::read_tags(&path, &ext);
    if meta.title.is_none() {
        meta.title = title;
    }
    if meta.artist.is_none() {
        meta.artist = artist;
    }
    let has_video = info.has_video();
    if has_video && !prefer_software && prefer_mf(info) {
        if !abort.load(Ordering::Relaxed) {
            let _ = events.send(WorkerEvent::PreferFallback { meta, cover });
            waker.wake();
        }
        return;
    }
    if has_video && media.frame_at(0.0).is_err() {
        if !abort.load(Ordering::Relaxed) {
            let _ = events.send(WorkerEvent::Fallback {
                meta,
                cover,
                reason: "纯 Rust 解码器不支持该视频编码".to_string(),
            });
            waker.wake();
        }
        return;
    }
    let target = target_bitmap_size(info.video.as_ref());
    if events
        .send(WorkerEvent::Opened {
            meta: meta.clone(),
            cover,
        })
        .is_err()
    {
        return;
    }
    waker.wake();
    let mut player = Player::new(media, || {
        wasapi_sink().unwrap_or_else(|_| Box::new(NullSink::new(48_000, 2)))
    });
    player.play();
    let mut last_pts = f64::NAN;
    let mut last_status = Instant::now() - Duration::from_secs(1);
    let mut last_playing = true;
    while !abort.load(Ordering::Relaxed) {
        while let Ok(control) = controls.try_recv() {
            match control {
                Control::Toggle => {
                    let state = player.state();
                    if state.playing {
                        player.pause();
                    } else {
                        player.play();
                    }
                }
                Control::Seek(secs) => player.seek(secs),
                Control::Stop => return,
            }
        }
        let state = player.state();
        let mut sent_frame = false;
        if has_video
            && let Some(frame) = player.current_frame()
            && frame.pts != last_pts
        {
            let rgba = to_rgba(&frame, target.0, target.1);
            if let Some(bitmap) = Bitmap::from_rgba(target.0, target.1, rgba) {
                if events.send(WorkerEvent::Frame { bitmap, state }).is_err() {
                    return;
                }
                waker.wake();
                last_pts = frame.pts;
                sent_frame = true;
            }
        }
        if !sent_frame
            && (last_status.elapsed() >= Duration::from_millis(120)
                || state.playing != last_playing)
        {
            if events.send(WorkerEvent::Status(state)).is_err() {
                return;
            }
            waker.wake();
            last_status = Instant::now();
            last_playing = state.playing;
        }
        std::thread::sleep(Duration::from_millis(if state.playing { 5 } else { 25 }));
    }
    drop(player);
}

fn window_hwnd(ui: &Ui<'_>) -> Option<isize> {
    use cpui::raw_window_handle::{HasWindowHandle, RawWindowHandle};
    let handle = ui.window_handle().ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(win32) => Some(win32.hwnd.get()),
        _ => None,
    }
}

/// 绘制媒体预览（播放区、控制条或降级信息卡）。
pub(super) fn render(
    ui: &mut Ui<'_>,
    runtime: &mut MediaRuntime,
    title: &str,
    panel_w: f32,
    t: &Tokens,
) {
    let card = runtime.card();
    if card.engine == Engine::Unsupported || runtime.phase == Phase::Unsupported {
        render_unsupported(ui, runtime, &card, t);
        return;
    }
    let (position, duration, playing, ended) = runtime.status();
    let has_video = runtime.has_video();
    let hwnd = window_hwnd(ui);
    let waker = ui.waker();
    let scale = ui.scale_factor();
    let mut toggle = false;
    let mut seek_to: Option<f64> = None;
    let mut video_rect: Option<(f32, f32, f32, f32)> = None;

    if has_video {
        let (vw, vh) = video_display_size(card.meta.width, card.meta.height, panel_w);
        ui.column().w_fill().items_center().children(|ui| {
            let ((), response) = ui
                .column()
                .size(vw, vh)
                .bg(if t.dark { t.surface } else { t.line })
                .rounded(t.radius_md)
                .items_center()
                .justify_center()
                .children_with_response(|ui| {
                    if let Some(frame) = runtime.frame() {
                        ui.image(frame).size(vw, vh).alt(title);
                    } else {
                        let label = if runtime.mf.is_some() {
                            "正在使用系统解码器准备视频…"
                        } else {
                            "视频加载中…"
                        };
                        ui.text(label).text_size(font_px(10.0)).text_color(t.muted);
                    }
                });
            let rect = response.rect();
            video_rect = Some((rect.x, rect.y, rect.w, rect.h));
            if response.clicked() {
                toggle = true;
            }
        });
    } else {
        render_audio_card(ui, &card, t);
    }

    // MFPlay 需要覆盖窗口位置：先尝试启动，有视频框时再摆放覆盖窗。
    if let Some(owner) = hwnd
        && runtime.ensure_mfplay(owner, waker.clone())
    {
        ui.request_repaint();
    }
    if let Some((x, y, w, h)) = video_rect
        && let Some(mf) = runtime.mf.as_mut()
    {
        mf.set_video_rect((x, y, w, h), scale);
    }

    // 控制条：播放/暂停、进度滑块、时间。
    ui.column().w_fill().gap(6).children(|ui| {
        ui.row().w_fill().items_center().gap(8).children(|ui| {
            let label = if playing {
                "暂停"
            } else if ended || (duration > 0.0 && position >= duration - 0.05) {
                "重播"
            } else {
                "播放"
            };
            if ui.button(label).small().clicked() {
                toggle = true;
            }
            let dur = if duration > 0.0 { duration } else { 1.0 };
            let mut shown = position.clamp(0.0, dur) as f32;
            if ui.slider(&mut shown, 0.0..=dur as f32).w_fill().changed() {
                seek_to = Some(shown as f64);
            }
            ui.text(format!(
                "{} / {}",
                meta::format_duration(position),
                meta::format_duration(duration)
            ))
            .text_size(font_px(9.0))
            .text_color(t.muted);
        });
        if !has_video {
            ui.row()
                .w_fill()
                .items_center()
                .justify_center()
                .gap(8)
                .children(|ui| {
                    ui.text(title)
                        .text_size(font_px(10.0))
                        .text_color(t.text)
                        .truncate();
                });
        }
    });

    if toggle {
        runtime.toggle();
        ui.request_repaint();
    }
    if let Some(secs) = seek_to {
        runtime.seek(secs);
        ui.request_repaint();
    }
    // Media Foundation 没有帧回调：等待打开与播放期间定时重绘；视频结束后也低频同步覆盖窗位置。
    if runtime.mf.is_some() && (!ended || has_video) {
        ui.request_repaint_after(Duration::from_millis(if !ended { 100 } else { 250 }));
    }
}

fn render_audio_card(ui: &mut Ui<'_>, card: &MediaCard, t: &Tokens) {
    ui.column().w_fill().gap(8).items_center().children(|ui| {
        if let Some(cover) = &card.cover {
            let (w, h) = cover.size();
            ui.image(cover).size(w as f32, h as f32).alt("封面");
        } else {
            ui.column()
                .size(120.0, 120.0)
                .rounded(t.radius_md)
                .bg(t.surface)
                .items_center()
                .justify_center()
                .children(|ui| {
                    ui.text("音").text_size(font_px(24.0)).text_color(t.accent);
                });
        }
        if let Some(meta_title) = &card.meta.title {
            ui.text(meta_title.as_str())
                .text_size(font_px(12.0))
                .text_color(t.text)
                .truncate();
        }
        if let Some(artist) = &card.meta.artist {
            ui.text(artist.as_str())
                .text_size(font_px(9.5))
                .text_color(t.muted)
                .truncate();
        }
    });
}

fn render_unsupported(ui: &mut Ui<'_>, runtime: &MediaRuntime, card: &MediaCard, t: &Tokens) {
    ui.scroll().w_fill().h_fill().children(|ui| {
        ui.column().w_fill().gap(10).items_center().children(|ui| {
            ui.row().gap(14).items_start().children(|ui| {
                if let Some(cover) = &card.cover {
                    let (w, h) = cover.size();
                    ui.image(cover).size(w as f32, h as f32).alt("封面");
                } else {
                    ui.column()
                        .size(120.0, 120.0)
                        .rounded(t.radius_md)
                        .bg(t.surface)
                        .items_center()
                        .justify_center()
                        .children(|ui| {
                            ui.text(if card.meta.has_video { "影" } else { "音" })
                                .text_size(font_px(24.0))
                                .text_color(t.accent);
                        });
                }
                ui.column().w_fill().gap(4).children(|ui| {
                    for (key, value) in &card.rows {
                        ui.row().w_fill().items_start().gap(6).children(|ui| {
                            ui.text(key.as_str())
                                .w(56.0)
                                .text_size(font_px(9.0))
                                .text_color(t.muted);
                            ui.text(value.as_str())
                                .w_fill()
                                .text_size(font_px(9.5))
                                .text_color(t.text);
                        });
                    }
                });
            });
            ui.text(card.message.as_deref().unwrap_or(UNSUPPORTED_MESSAGE))
                .text_size(font_px(10.5))
                .text_color(t.text);
            if let Some(detail) = &card.detail {
                ui.text(detail.as_str())
                    .text_size(font_px(8.5))
                    .text_color(t.muted)
                    .truncate();
            }
            if ui.button("用默认应用打开").small().clicked() {
                runtime.open_external(ui);
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use std::io::Write;
    use std::time::{Duration, Instant};

    use cpui::Waker;

    use super::*;
    use crate::ui::preview::test_util::write_tone_wav;

    fn temp_dir(tag: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("rt-media-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn media_detection_handles_content_ambiguity() {
        let dir = temp_dir("detect");
        let ts_text = dir.join("app.ts");
        std::fs::write(&ts_text, "export const x: number = 1;").unwrap();
        assert!(!is_media_path(&ts_text));
        let ts_video = dir.join("clip.ts");
        let mut bytes = vec![0u8; 400];
        bytes[0] = 0x47;
        bytes[188] = 0x47;
        bytes[376] = 0x47;
        std::fs::write(&ts_video, bytes).unwrap();
        assert!(is_media_path(&ts_video));
        let go_mod = dir.join("go.mod");
        std::fs::write(&go_mod, "module example.com/a\n\ngo 1.24\n").unwrap();
        assert!(!is_media_path(&go_mod));
        let cam_mod = dir.join("camera_mod.mod");
        std::fs::write(&cam_mod, [0u8, 0, 1, 0xb3, 1, 2]).unwrap();
        assert!(is_media_path(&cam_mod));
        assert!(is_media_path(&dir.join("song.mp3")));
        assert!(is_media_path(&dir.join("movie.mkv")));
        assert!(!is_media_path(&dir.join("doc.docx")));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn duration_formatting_and_unsupported_card_keep_metadata() {
        assert_eq!(meta::format_duration(0.0), "0:00");
        assert_eq!(meta::format_duration(65.4), "1:05");
        assert_eq!(meta::format_duration(3661.0), "1:01:01");
        let img = image::RgbaImage::from_pixel(2, 2, image::Rgba([255, 0, 0, 255]));
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        let mut runtime = MediaRuntime::new();
        runtime.meta = MediaMeta {
            has_video: true,
            width: Some(1920),
            height: Some(1080),
            duration: 90.0,
            video_codec: Some("H.264 High 4:2:2 10-bit".to_string()),
            ..MediaMeta::default()
        };
        runtime.cover = meta::decode_cover(&png);
        runtime.phase = Phase::Unsupported;
        runtime.engine = Engine::Unsupported;
        runtime.detail = Some("测试原因".to_string());
        let card = runtime.card();
        assert_eq!(card.message.as_deref(), Some(UNSUPPORTED_MESSAGE));
        assert!(card.cover.is_some(), "封面应保留");
        let value = |key: &str| {
            card.rows
                .iter()
                .find(|(k, _)| k == key)
                .map(|(_, v)| v.clone())
                .unwrap_or_default()
        };
        assert_eq!(value("时长"), "1:30");
        assert_eq!(value("分辨率"), "1920 × 1080");
        assert_eq!(value("视频编码"), "H.264 High 4:2:2 10-bit");
        assert!(!card.rows.iter().any(|(k, _)| k == "播放引擎"));
    }

    #[test]
    fn id3_tags_and_cover_are_extracted() {
        let dir = temp_dir("id3");
        let path = dir.join("tagged.mp3");
        let png = b"\x89PNG\r\n\x1a\nFAKE";
        let mut frames = Vec::new();
        let mut push_frame = |id: &[u8; 4], data: &[u8]| {
            frames.extend_from_slice(id);
            frames.extend_from_slice(&(data.len() as u32).to_be_bytes());
            frames.extend_from_slice(&[0, 0]);
            frames.extend_from_slice(data);
        };
        let mut title_data = vec![3u8];
        title_data.extend_from_slice("测试标题".as_bytes());
        push_frame(b"TIT2", &title_data);
        let mut artist_data = vec![3u8];
        artist_data.extend_from_slice("测试作者".as_bytes());
        push_frame(b"TPE1", &artist_data);
        let mut apic = vec![0u8];
        apic.extend_from_slice(b"image/png\0");
        apic.push(3);
        apic.push(0);
        apic.extend_from_slice(png);
        push_frame(b"APIC", &apic);
        let size = frames.len() as u32;
        let syncsafe = [
            ((size >> 21) & 0x7f) as u8,
            ((size >> 14) & 0x7f) as u8,
            ((size >> 7) & 0x7f) as u8,
            (size & 0x7f) as u8,
        ];
        let mut bytes = b"ID3\x03\x00\x00".to_vec();
        bytes.extend_from_slice(&syncsafe);
        bytes.extend_from_slice(&frames);
        let mut file = std::fs::File::create(&path).unwrap();
        file.write_all(&bytes).unwrap();
        let (cover, title, artist) = meta::read_tags(&path, "mp3");
        assert_eq!(title.as_deref(), Some("测试标题"));
        assert_eq!(artist.as_deref(), Some("测试作者"));
        assert_eq!(cover.as_deref(), Some(&png[..]));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn filmcraft_worker_plays_generated_wav() {
        let dir = temp_dir("wav");
        let path = dir.join("tone.wav");
        write_tone_wav(&path, 1);
        let mut runtime = MediaRuntime::new();
        runtime.start(path, Waker::new(|| {}));
        let deadline = Instant::now() + Duration::from_secs(8);
        let mut opened = None;
        let mut progressed = false;
        while Instant::now() < deadline {
            for event in runtime.poll() {
                if let MediaPoll::Opened(card) | MediaPoll::Updated(card) = event {
                    opened = Some(card);
                }
            }
            if opened.is_some() && (runtime.status().0 > 0.01 || runtime.status().2) {
                progressed = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        let card = opened.expect("WAV 应通过纯 Rust 路线打开");
        assert_eq!(card.engine, Engine::FilmCraft);
        assert!(card.meta.duration > 0.8 && card.meta.duration < 1.2);
        assert!(!card.meta.has_video);
        assert!(progressed, "音频会话应进入播放状态或推进位置");
        runtime.reset();
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unsupported_card_renders_offscreen() {
        use crate::theme::DEFAULT_THEME;
        use cpui::{App, Context, Offscreen, Ui};

        struct Harness {
            runtime: MediaRuntime,
        }
        impl App for Harness {
            fn ui(&mut self, ui: &mut Ui<'_>) {
                let tokens = crate::theme::at(DEFAULT_THEME).tokens;
                render(ui, &mut self.runtime, "demo.bin", 760.0, &tokens);
            }
        }
        let mut runtime = MediaRuntime::new();
        runtime.meta = MediaMeta {
            has_video: true,
            width: Some(1280),
            height: Some(720),
            duration: 42.0,
            ..MediaMeta::default()
        };
        runtime.phase = Phase::Unsupported;
        runtime.engine = Engine::Unsupported;
        runtime.detail = Some("Media Foundation 无法播放该编码".to_string());
        let mut app = Harness { runtime };
        let mut target = Offscreen::new(760.0, 560.0, 1.0).unwrap();
        let mut ctx = Context::new(crate::theme::at(DEFAULT_THEME).tokens.cpui());
        ctx.input.time = Some(Instant::now());
        let _ = ctx.frame(&mut target, &mut app);
        let _ = ctx.frame(&mut target, &mut app);
        let card = app.runtime.card();
        assert_eq!(card.message.as_deref(), Some(UNSUPPORTED_MESSAGE));
        assert!(
            card.rows
                .iter()
                .any(|(k, v)| k == "分辨率" && v == "1280 × 720")
        );
    }

    #[test]
    fn mp4_covr_extracts_large_png_and_decodes_cover() {
        // 构造大于 8 KiB 的 PNG，验证不会被旧版 4 KiB 窗口截断。
        let mut pixels = Vec::with_capacity(64 * 64 * 4);
        for y in 0..64u32 {
            for x in 0..64u32 {
                pixels.push(((x * 37) ^ (y * 17)) as u8);
                pixels.push(((x * 13) + (y * 53)) as u8);
                pixels.push(((x * 29) ^ (y * 41)) as u8);
                pixels.push(255);
            }
        }
        let img = image::RgbaImage::from_raw(64, 64, pixels).unwrap();
        let mut png = Vec::new();
        image::DynamicImage::ImageRgba8(img)
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .unwrap();
        assert!(
            png.len() > 8192,
            "测试 PNG 需大于 8 KiB，实际 {}",
            png.len()
        );

        let data_size = (16 + png.len()) as u32;
        let mut data_atom = Vec::with_capacity(data_size as usize);
        data_atom.extend_from_slice(&data_size.to_be_bytes());
        data_atom.extend_from_slice(b"data");
        data_atom.extend_from_slice(&14u32.to_be_bytes()); // PNG type
        data_atom.extend_from_slice(&0u32.to_be_bytes());
        data_atom.extend_from_slice(&png);

        let covr_size = (8 + data_atom.len()) as u32;
        let mut box_bytes = Vec::with_capacity(covr_size as usize);
        box_bytes.extend_from_slice(&covr_size.to_be_bytes());
        box_bytes.extend_from_slice(b"covr");
        box_bytes.extend_from_slice(&data_atom);

        let extracted = meta::find_covr(&box_bytes).expect("应完整提取大于 8 KiB 的 covr PNG");
        assert_eq!(extracted, png);
        assert!(
            meta::decode_cover(&extracted).is_some(),
            "提取的封面应可解码"
        );
    }

    #[test]
    fn tod_requires_content_sniffing() {
        let dir = temp_dir("tod-sniff");
        let text_tod = dir.join("note.tod");
        std::fs::write(&text_tod, b"plain text not mpeg").unwrap();
        assert!(!is_definite_media_path(&text_tod));
        assert!(is_ambiguous_media_path(&text_tod));
        assert!(!is_media_path(&text_tod));

        let mpeg_tod = dir.join("clip.tod");
        std::fs::write(&mpeg_tod, b"\x00\x00\x01\xba\x44\x00").unwrap();
        assert!(!is_definite_media_path(&mpeg_tod));
        assert!(is_ambiguous_media_path(&mpeg_tod));
        assert!(is_media_path(&mpeg_tod));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
