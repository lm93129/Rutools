//! 音频输出：WASAPI 共享模式（32 位浮点混音格式），无设备时退回静音时钟。
//! 按仓库约定使用直接 FFI + COM 虚表调用（不引入 windows crate）。

use std::ffi::c_void;
use std::time::Instant;

use anyhow::{anyhow, bail};

use super::super::com::{CLSCTX_ALL, ComPtr, create_instance, guid, vtable};

pub trait AudioSink: Send {
    fn sample_rate(&self) -> u32;
    fn channels(&self) -> u16;
    fn write(&mut self, interleaved: &[f32]) -> usize;
    fn played_frames(&self) -> u64;
    fn pause(&mut self, on: bool);
    fn set_volume(&mut self, v: f32);
    /// 丢弃队列里尚未播放的音频（跳转时）；已播放计数保持不变。
    fn flush(&mut self) {}
}

/// 静音输出：按实时速度“消费”写入的样本，用于没有声卡时的播放时钟。
pub struct NullSink {
    rate: u32,
    channels: u16,
    written: u64,
    base: u64,
    since: Option<Instant>,
}

impl NullSink {
    pub fn new(rate: u32, channels: u16) -> NullSink {
        NullSink {
            rate,
            channels,
            written: 0,
            base: 0,
            since: None,
        }
    }

    fn realtime(&self) -> u64 {
        let run = self
            .since
            .map_or(0, |t| (t.elapsed().as_secs_f64() * self.rate as f64) as u64);
        (self.base + run).min(self.written)
    }
}

impl AudioSink for NullSink {
    fn sample_rate(&self) -> u32 {
        self.rate
    }

    fn channels(&self) -> u16 {
        self.channels
    }

    fn write(&mut self, interleaved: &[f32]) -> usize {
        let frames = (interleaved.len() / self.channels.max(1) as usize) as u64;
        let queued = self.written - self.realtime();
        let room = (self.rate as u64 / 5).saturating_sub(queued);
        let n = frames.min(room);
        if self.since.is_some() && self.realtime() == self.written {
            self.base = self.written;
            self.since = Some(Instant::now());
        }
        self.written += n;
        n as usize
    }

    fn played_frames(&self) -> u64 {
        self.realtime()
    }

    fn pause(&mut self, on: bool) {
        if on {
            self.base = self.realtime();
            self.since = None;
        } else if self.since.is_none() {
            self.base = self.realtime();
            self.since = Some(Instant::now());
        }
    }

    fn set_volume(&mut self, _v: f32) {}

    fn flush(&mut self) {
        self.base = self.realtime();
        self.written = self.base;
        if self.since.is_some() {
            self.since = Some(Instant::now());
        }
    }
}

#[repr(C, packed(2))]
struct WaveFormatEx {
    format_tag: u16,
    channels: u16,
    samples_per_sec: u32,
    avg_bytes_per_sec: u32,
    block_align: u16,
    bits_per_sample: u16,
    cb_size: u16,
}

#[repr(C, packed(2))]
struct WaveFormatExtensible {
    format: WaveFormatEx,
    samples: u16,
    channel_mask: u32,
    sub_format: Guid,
}

use super::super::com::Guid;

const CLSID_MM_DEVICE_ENUMERATOR: Guid = guid(
    0xBCDE_0395,
    0xE52F,
    0x467C,
    [0x8E, 0x3D, 0xC4, 0x57, 0x92, 0x91, 0x69, 0x2E],
);
const IID_IMM_DEVICE_ENUMERATOR: Guid = guid(
    0xA956_64D2,
    0x9614,
    0x4F35,
    [0xA7, 0x46, 0xDE, 0x8D, 0xB6, 0x36, 0x17, 0xE6],
);
const IID_IAUDIO_CLIENT: Guid = guid(
    0x1CB9_AD4C,
    0xDBFA,
    0x4C32,
    [0xB1, 0x78, 0xC2, 0xF5, 0x68, 0xA7, 0x03, 0xB2],
);
const IID_IAUDIO_RENDER_CLIENT: Guid = guid(
    0xF294_ACFC,
    0x3146,
    0x4483,
    [0xA7, 0xBF, 0xAD, 0xDC, 0xA7, 0xC2, 0x60, 0xE2],
);
const IID_IAUDIO_CLOCK: Guid = guid(
    0xCD63_314F,
    0x3FBA,
    0x4A1B,
    [0x81, 0x2C, 0xEF, 0x96, 0x35, 0x87, 0x28, 0xE7],
);

const KSDATAFORMAT_SUBTYPE_IEEE_FLOAT: Guid = guid(
    0x0000_0003,
    0x0000,
    0x0010,
    [0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71],
);
const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;
const SHAREMODE_SHARED: i32 = 0;
const STREAMFLAGS_AUTOCONVERT: u32 = 0x8000_0000;
const STREAMFLAGS_SRC_DEFAULT_QUALITY: u32 = 0x0800_0000;
/// 共享模式缓冲时长（100 纳秒单位）：100 ms。
const BUFFER_HNS: i64 = 1_000_000;

/// 自动释放 `CoTaskMem` 分配的混音格式指针，防止重试分支提前返回时泄漏。
struct CoTaskMem(*mut WaveFormatEx);

impl Drop for CoTaskMem {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: 指针由 GetMixFormat 返回，交由 CoTaskMemFree 释放。
            unsafe {
                super::super::com::CoTaskMemFree(self.0.cast::<c_void>());
            }
        }
    }
}

/// 从虚表取第 `index` 项并转换为函数指针类型。
///
/// # Safety
/// `ptr` 必须是有效 COM 接口指针，且 `index` 与函数签名匹配该接口。
unsafe fn slot<F: Copy>(ptr: *mut c_void, index: usize) -> F {
    // SAFETY: 由调用方保证接口与索引匹配。
    unsafe { std::mem::transmute_copy(&*vtable(ptr).add(index)) }
}

struct Wasapi {
    render: ComPtr,
    clock: ComPtr,
    client: ComPtr,
    clock_freq: u64,
    buffer_frames: u32,
    rate: u32,
    channels: u16,
    volume: f32,
    started: bool,
    paused: bool,
    /// 跳转时重置设备时钟，避免播放位置回退。
    played_offset: u64,
}

type GetDefaultEndpointFn =
    unsafe extern "system" fn(*mut c_void, i32, i32, *mut *mut c_void) -> i32;
type ActivateFn = unsafe extern "system" fn(
    *mut c_void,
    *const Guid,
    u32,
    *const c_void,
    *mut *mut c_void,
) -> i32;
type GetMixFormatFn = unsafe extern "system" fn(*mut c_void, *mut *mut WaveFormatEx) -> i32;
type InitializeFn = unsafe extern "system" fn(
    *mut c_void,
    i32,
    u32,
    i64,
    i64,
    *const WaveFormatEx,
    *const Guid,
) -> i32;
type GetServiceFn = unsafe extern "system" fn(*mut c_void, *const Guid, *mut *mut c_void) -> i32;
type GetBufferSizeFn = unsafe extern "system" fn(*mut c_void, *mut u32) -> i32;
type GetCurrentPaddingFn = unsafe extern "system" fn(*mut c_void, *mut u32) -> i32;
type StartFn = unsafe extern "system" fn(*mut c_void) -> i32;
type GetBufferFn = unsafe extern "system" fn(*mut c_void, u32, *mut *mut u8) -> i32;
type ReleaseBufferFn = unsafe extern "system" fn(*mut c_void, u32, u32) -> i32;
type GetFrequencyFn = unsafe extern "system" fn(*mut c_void, *mut u64) -> i32;
type GetPositionFn = unsafe extern "system" fn(*mut c_void, *mut u64, *mut u64) -> i32;

/// 打开默认扬声器的共享模式输出（设备混音采样率与声道数，32 位浮点）。
/// 调用方所在线程需已初始化 COM MTA（由 `ComGuard` 管理生命周期）。
pub fn wasapi_sink() -> anyhow::Result<Box<dyn AudioSink>> {
    let enumerator = ComPtr::new(
        create_instance(&CLSID_MM_DEVICE_ENUMERATOR, &IID_IMM_DEVICE_ENUMERATOR)
            .map_err(|hr| anyhow!("无法创建 MMDeviceEnumerator：0x{:08X}", hr as u32))?,
    );
    let mut device: *mut c_void = std::ptr::null_mut();
    // SAFETY: enumerator 有效，输出指针可写；eRender=0、eConsole=0。
    let hr = unsafe {
        let f: GetDefaultEndpointFn = slot(enumerator.raw(), 4);
        f(enumerator.raw(), 0, 0, &mut device)
    };
    if hr < 0 || device.is_null() {
        bail!("没有可用的默认音频输出设备：0x{:08X}", hr as u32);
    }
    let device = ComPtr::new(device);
    let make_client = || -> Result<ComPtr, anyhow::Error> {
        let mut client: *mut c_void = std::ptr::null_mut();
        // SAFETY: device 有效，传入 IAudioClient 的 IID 与可写输出指针。
        let hr = unsafe {
            let f: ActivateFn = slot(device.raw(), 3);
            f(
                device.raw(),
                &IID_IAUDIO_CLIENT,
                CLSCTX_ALL,
                std::ptr::null(),
                &mut client,
            )
        };
        if hr < 0 || client.is_null() {
            return Err(anyhow!("无法激活 IAudioClient：0x{:08X}", hr as u32));
        }
        Ok(ComPtr::new(client))
    };
    let mut client = make_client()?;
    let mut mix: *mut WaveFormatEx = std::ptr::null_mut();
    // SAFETY: client 有效，GetMixFormat 返回需 CoTaskMemFree 的格式指针。
    let hr = unsafe {
        let f: GetMixFormatFn = slot(client.raw(), 8);
        f(client.raw(), &mut mix)
    };
    if hr < 0 || mix.is_null() {
        bail!("读取音频混音格式失败：0x{:08X}", hr as u32);
    }
    let mix_guard = CoTaskMem(mix);
    // SAFETY: mix 指向系统分配的 WAVEFORMATEX，读取字段期间有效；读 extensible 子格式前校验 cb_size >= 22。
    let (rate, mut channels, float_mix) = unsafe {
        let format = &*mix_guard.0;
        let rate = format.samples_per_sec;
        let channels = format.channels;
        let is_ext_float = format.format_tag == WAVE_FORMAT_EXTENSIBLE
            && format.cb_size >= 22
            && std::ptr::read_unaligned(
                std::ptr::addr_of!((*(mix_guard.0 as *const WaveFormatExtensible)).sub_format),
            ) == KSDATAFORMAT_SUBTYPE_IEEE_FLOAT;
        let float_mix =
            format.bits_per_sample == 32 && (format.format_tag == WAVE_FORMAT_IEEE_FLOAT || is_ext_float);
        (rate, channels, float_mix)
    };
    if rate == 0 || channels == 0 {
        bail!("音频设备混音格式无效：{rate} Hz / {channels} 声道");
    }
    let plain = |ch: u16| WaveFormatEx {
        format_tag: WAVE_FORMAT_IEEE_FLOAT,
        channels: ch,
        samples_per_sec: rate,
        avg_bytes_per_sec: rate.saturating_mul(u32::from(ch)).saturating_mul(4),
        block_align: ch.saturating_mul(4),
        bits_per_sample: 32,
        cb_size: 0,
    };
    let convert = STREAMFLAGS_AUTOCONVERT | STREAMFLAGS_SRC_DEFAULT_QUALITY;
    let initialize = |client: &ComPtr, flags: u32, format: *const WaveFormatEx| -> i32 {
        // SAFETY: client 有效，format 在调用期间有效（或为 null 配合 flags 转换）。
        unsafe {
            let f: InitializeFn = slot(client.raw(), 3);
            f(
                client.raw(),
                SHAREMODE_SHARED,
                flags,
                BUFFER_HNS,
                0,
                format,
                std::ptr::null(),
            )
        }
    };
    let mut result = if float_mix {
        initialize(&client, 0, mix_guard.0)
    } else {
        initialize(&client, convert, &plain(channels))
    };
    if result < 0 && float_mix {
        client = make_client()?;
        result = initialize(&client, convert, &plain(channels));
    }
    if result < 0 && channels > 2 {
        client = make_client()?;
        channels = 2;
        result = initialize(&client, convert, &plain(2));
    }
    drop(mix_guard);
    if result < 0 {
        bail!("初始化音频流失败：0x{:08X}", result as u32);
    }
    let mut buffer_frames = 0u32;
    // SAFETY: client 有效，输出指针可写。
    let hr = unsafe {
        let f: GetBufferSizeFn = slot(client.raw(), 4);
        f(client.raw(), &mut buffer_frames)
    };
    if hr < 0 {
        bail!("读取音频缓冲区大小失败：0x{:08X}", hr as u32);
    }
    let mut render_raw: *mut c_void = std::ptr::null_mut();
    // SAFETY: client 有效，请求 IAudioRenderClient 服务。
    let hr = unsafe {
        let f: GetServiceFn = slot(client.raw(), 14);
        f(client.raw(), &IID_IAUDIO_RENDER_CLIENT, &mut render_raw)
    };
    if hr < 0 || render_raw.is_null() {
        bail!("获取音频渲染接口失败：0x{:08X}", hr as u32);
    }
    // 立即交由 ComPtr 托管，防止后续获取 clock 或 frequency 失败时泄漏 COM 引用。
    let render = ComPtr::new(render_raw);
    let mut clock: *mut c_void = std::ptr::null_mut();
    // SAFETY: client 有效，请求 IAudioClock 服务。
    let hr = unsafe {
        let f: GetServiceFn = slot(client.raw(), 14);
        f(client.raw(), &IID_IAUDIO_CLOCK, &mut clock)
    };
    if hr < 0 || clock.is_null() {
        bail!("获取音频时钟接口失败：0x{:08X}", hr as u32);
    }
    let clock = ComPtr::new(clock);
    let mut clock_freq = 0u64;
    // SAFETY: clock 有效，输出指针可写。
    let hr = unsafe {
        let f: GetFrequencyFn = slot(clock.raw(), 3);
        f(clock.raw(), &mut clock_freq)
    };
    if hr < 0 {
        bail!("读取音频时钟频率失败：0x{:08X}", hr as u32);
    }
    Ok(Box::new(Wasapi {
        client,
        render,
        clock,
        clock_freq,
        buffer_frames,
        rate,
        channels,
        volume: 1.0,
        started: false,
        paused: true,
        played_offset: 0,
    }))
}

impl Wasapi {
    fn device_played(&self) -> u64 {
        let mut pos = 0u64;
        // SAFETY: clock 有效，输出指针可写。
        let hr = unsafe {
            let f: GetPositionFn = slot(self.clock.raw(), 4);
            f(self.clock.raw(), &mut pos, std::ptr::null_mut())
        };
        if hr < 0 || self.clock_freq == 0 {
            return 0;
        }
        (pos as u128 * self.rate as u128 / self.clock_freq as u128) as u64
    }

    fn start_client(&self) -> i32 {
        // SAFETY: client 有效，Start 无额外参数。
        unsafe {
            let f: StartFn = slot(self.client.raw(), 10);
            f(self.client.raw())
        }
    }

    fn stop_client(&self) -> i32 {
        // SAFETY: client 有效，Stop 无额外参数。
        unsafe {
            let f: StartFn = slot(self.client.raw(), 11);
            f(self.client.raw())
        }
    }

    fn reset_client(&self) -> i32 {
        // SAFETY: client 有效，Reset 无额外参数。
        unsafe {
            let f: StartFn = slot(self.client.raw(), 12);
            f(self.client.raw())
        }
    }
}

impl AudioSink for Wasapi {
    fn sample_rate(&self) -> u32 {
        self.rate
    }

    fn channels(&self) -> u16 {
        self.channels
    }

    fn write(&mut self, interleaved: &[f32]) -> usize {
        let ch = self.channels as usize;
        if ch == 0 {
            return 0;
        }
        let mut padding = self.buffer_frames;
        // SAFETY: client 有效，输出指针可写；失败时按满缓冲处理。
        let hr = unsafe {
            let f: GetCurrentPaddingFn = slot(self.client.raw(), 6);
            f(self.client.raw(), &mut padding)
        };
        if hr < 0 {
            padding = self.buffer_frames;
        }
        let room = self.buffer_frames.saturating_sub(padding) as usize;
        let n = (interleaved.len() / ch).min(room);
        if n == 0 {
            return 0;
        }
        let Some(sample_count) = n.checked_mul(ch) else {
            return 0;
        };
        let mut ptr: *mut u8 = std::ptr::null_mut();
        // SAFETY: render 有效，GetBuffer 返回可写缓冲区指针，使用后 ReleaseBuffer。
        unsafe {
            let get: GetBufferFn = slot(self.render.raw(), 3);
            if get(self.render.raw(), n as u32, &mut ptr) < 0 || ptr.is_null() {
                return 0;
            }
            if (ptr as usize).is_multiple_of(std::mem::align_of::<f32>()) {
                let out = std::slice::from_raw_parts_mut(ptr as *mut f32, sample_count);
                for (o, i) in out.iter_mut().zip(interleaved) {
                    *o = i * self.volume;
                }
            } else {
                let out = ptr as *mut f32;
                for (idx, i) in interleaved.iter().take(sample_count).enumerate() {
                    std::ptr::write_unaligned(out.add(idx), i * self.volume);
                }
            }
            let release: ReleaseBufferFn = slot(self.render.raw(), 4);
            let _ = release(self.render.raw(), n as u32, 0);
            if !self.started && !self.paused {
                let _ = self.start_client();
                self.started = true;
            }
        }
        n
    }

    fn played_frames(&self) -> u64 {
        self.device_played() + self.played_offset
    }

    fn pause(&mut self, on: bool) {
        self.paused = on;
        if on {
            let _ = self.stop_client();
            self.started = false;
        } else if !self.started {
            let _ = self.start_client();
            self.started = true;
        }
    }

    fn set_volume(&mut self, v: f32) {
        self.volume = v.clamp(0.0, 1.0);
    }

    fn flush(&mut self) {
        let before = self.played_frames();
        let _ = self.stop_client();
        let _ = self.reset_client();
        // Reset 会清零设备时钟，记录偏移避免计数倒退。
        self.played_offset = before.saturating_sub(self.device_played());
        self.started = false;
        if !self.paused {
            let _ = self.start_client();
            self.started = true;
        }
    }
}

impl Drop for Wasapi {
    fn drop(&mut self) {
        let _ = self.stop_client();
    }
}
