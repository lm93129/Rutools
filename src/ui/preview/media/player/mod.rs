//! 纯 Rust 音视频播放核心：借用 rustyfiles 的 rf-player（MIT）思路并裁剪，
//! 解码使用 FilmCraft 0.9，音频输出走 WASAPI 共享模式。

mod audio_out;
mod clock;
mod convert;
mod playback;
mod source;

pub use audio_out::{AudioSink, NullSink, wasapi_sink};
pub use convert::to_rgba;
pub use playback::{Player, PlayerState};
pub use source::open_abortable;
