//! 用 FilmCraft 打开媒体文件，按需取帧与音频。改编自 rustyfiles 的 rf-player（MIT）。

use std::path::Path;
use std::sync::Arc;

use anyhow::{Context, anyhow};
use filmcraft_media::reader::{FileReader, open_reader_within};
use filmcraft_media::{FrameRequest, MediaInfo, SharedSource};
use filmcraft_time::Tick;

/// 帧像素格式（FilmCraft 的 8/16 bit YUV 平面或 RGBA）。
pub type Planes = filmcraft_frame::PixelData;

/// 不流式读取的格式最多整文件读入的字节数。
const WHOLE_FILE_MAX: u64 = 64 << 20;

#[derive(Clone, Debug)]
pub struct Frame {
    pub width: u32,
    pub height: u32,
    pub planes: Planes,
    pub color: filmcraft_color::ColorInfo,
    /// 秒。
    pub pts: f64,
}

/// 打开后的视频或音频。
#[derive(Clone)]
pub struct Media {
    src: SharedSource,
}

/// 打开媒体；索引在当前线程读取，帧按需解码。`abort` 置位后所有读取会失败。
pub fn open_abortable(
    path: &Path,
    abort: Arc<std::sync::atomic::AtomicBool>,
) -> anyhow::Result<Media> {
    let inner = FileReader::open(path).with_context(|| path.display().to_string())?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let reader = Abortable { inner, abort };
    let src = open_reader_within(
        &name,
        Arc::new(reader),
        &filmcraft_codecs::reader_openers(),
        &filmcraft_codecs::openers(),
        WHOLE_FILE_MAX,
    )
    .map_err(|e| anyhow!("{name}: {e}"))?;
    Ok(Media { src })
}

struct Abortable {
    inner: FileReader,
    abort: Arc<std::sync::atomic::AtomicBool>,
}

impl filmcraft_media::ByteReader for Abortable {
    fn len(&self) -> u64 {
        filmcraft_media::ByteReader::len(&self.inner)
    }

    fn read_at(&self, offset: u64, buf: &mut [u8]) -> std::io::Result<()> {
        if self.abort.load(std::sync::atomic::Ordering::Relaxed) {
            return Err(std::io::Error::new(
                std::io::ErrorKind::Interrupted,
                "the file is no longer wanted",
            ));
        }
        self.inner.read_at(offset, buf)
    }
}

impl Media {
    pub fn info(&self) -> &MediaInfo {
        self.src.info()
    }

    /// 时长（秒）。
    pub fn duration(&self) -> f64 {
        self.info().duration.seconds()
    }

    /// `t` 秒处应显示的帧。
    pub fn frame_at(&self, t: f64) -> anyhow::Result<Frame> {
        let f = self
            .src
            .video_frame(FrameRequest::full(Tick::from_seconds_f64(t)))
            .map_err(|e| anyhow!("{e}"))?;
        // FilmCraft 帧自带的 pts 在多数来源为 0，这里按帧率反推该帧起点。
        let pts = match self
            .info()
            .video
            .as_ref()
            .map(|v| v.frame_rate.as_f64())
            .filter(|r| *r > 0.0)
        {
            Some(fps) => (t * fps + 1e-6).floor() / fps,
            None => f.pts.seconds(),
        };
        Ok(Frame {
            width: f.width,
            height: f.height,
            planes: f.data.clone(),
            color: f.color,
            pts,
        })
    }

    /// 从 `start_sample` 起取 `frames` 个音频帧（采样率 `rate`，声道交错）。
    pub fn audio(&self, start_sample: i64, frames: usize, rate: u32) -> anyhow::Result<Vec<f32>> {
        if !self.info().has_audio() {
            return Err(anyhow!("no audio stream"));
        }
        let buf = self
            .src
            .audio(start_sample, frames, rate)
            .map_err(|e| anyhow!("{e}"))?;
        let ch = buf.channel_count();
        let n = buf.frames();
        let mut out = Vec::with_capacity(n * ch);
        for i in 0..n {
            for c in &buf.channels {
                out.push(c[i]);
            }
        }
        Ok(out)
    }
}
