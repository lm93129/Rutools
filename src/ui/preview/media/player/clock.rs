//! 播放时钟：有音频时按声卡已播放帧数推进，无音频时按墙钟推进。

use std::time::Instant;

use super::audio_out::AudioSink;

#[derive(Clone, Copy, Debug)]
pub struct Clock {
    secs: f64,
}

impl Clock {
    pub fn audio<S: AudioSink + ?Sized>(sink: &S) -> Clock {
        Clock {
            secs: sink.played_frames() as f64 / sink.sample_rate().max(1) as f64,
        }
    }

    pub fn wall(since: Instant) -> Clock {
        Clock {
            secs: since.elapsed().as_secs_f64(),
        }
    }

    pub fn now(&self) -> f64 {
        self.secs
    }
}
