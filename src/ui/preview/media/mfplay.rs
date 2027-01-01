//! Windows Media Foundation（MFPlay）兜底播放：纯 Rust 解码失败或视频过重时使用。
//! 播放窗口是一层宿主窗口之上的覆盖窗；按仓库约定使用直接 FFI 与 COM 虚表调用。

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, Once, OnceLock};

use cpui::Waker;

use super::com::{ComPtr, Guid, guid, vtable};

type Hwnd = isize;
type Hmodule = isize;
type Lresult = isize;

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> Hmodule;
    fn LoadLibraryW(name: *const u16) -> Hmodule;
    fn GetProcAddress(module: Hmodule, name: *const u8) -> *const c_void;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn RegisterClassExW(class: *const WndClassEx) -> u16;
    fn CreateWindowExW(
        ex_style: u32,
        class: *const u16,
        title: *const u16,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: Hwnd,
        menu: Hwnd,
        instance: Hmodule,
        param: *mut c_void,
    ) -> Hwnd;
    fn DefWindowProcW(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> Lresult;
    fn DestroyWindow(hwnd: Hwnd) -> i32;
    fn ShowWindow(hwnd: Hwnd, cmd: i32) -> i32;
    fn MoveWindow(hwnd: Hwnd, x: i32, y: i32, w: i32, h: i32, repaint: i32) -> i32;
    fn ClientToScreen(hwnd: Hwnd, point: *mut Point) -> i32;
}

#[repr(C)]
struct Point {
    x: i32,
    y: i32,
}

#[repr(C)]
struct WndClassEx {
    cb_size: u32,
    style: u32,
    wnd_proc: Option<unsafe extern "system" fn(Hwnd, u32, usize, isize) -> Lresult>,
    cls_extra: i32,
    wnd_extra: i32,
    instance: Hmodule,
    icon: isize,
    cursor: isize,
    background: isize,
    menu_name: *const u16,
    class_name: *const u16,
    icon_small: isize,
}

const WS_POPUP: u32 = 0x8000_0000;
const WS_EX_NOACTIVATE: u32 = 0x0800_0000;
const WS_EX_TOOLWINDOW: u32 = 0x0000_0080;
const SW_HIDE: i32 = 0;
const SW_SHOWNOACTIVATE: i32 = 4;
const WM_LBUTTONDOWN: u32 = 0x0201;

static MF_TOGGLE: AtomicBool = AtomicBool::new(false);
static MF_WAKER: Mutex<Option<Waker>> = Mutex::new(None);
static CLASS_READY: Once = Once::new();

fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

fn wide_str(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(std::iter::once(0)).collect()
}

fn long_path(path: &Path) -> Vec<u16> {
    crate::platform::extended_wide_path(path)
}

unsafe extern "system" fn overlay_proc(
    hwnd: Hwnd,
    msg: u32,
    wparam: usize,
    lparam: isize,
) -> Lresult {
    if msg == WM_LBUTTONDOWN {
        MF_TOGGLE.store(true, Ordering::Relaxed);
        wake();
        return 0;
    }
    // SAFETY: 自定义窗口过程把未处理消息交给系统默认过程。
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn wake() {
    if let Ok(guard) = MF_WAKER.lock()
        && let Some(w) = guard.as_ref()
    {
        w.wake();
    }
}

pub(super) fn set_waker(waker: Waker) {
    if let Ok(mut guard) = MF_WAKER.lock() {
        *guard = Some(waker);
    }
}

fn ensure_class() {
    CLASS_READY.call_once(|| {
        let class_name = wide_str("RutoolsMfVideo");
        let wc = WndClassEx {
            cb_size: std::mem::size_of::<WndClassEx>() as u32,
            style: 0,
            wnd_proc: Some(overlay_proc),
            cls_extra: 0,
            wnd_extra: 0,
            // SAFETY: 无参数的模块句柄查询。
            instance: unsafe { GetModuleHandleW(std::ptr::null()) },
            icon: 0,
            cursor: 0,
            background: 0,
            menu_name: std::ptr::null(),
            class_name: class_name.as_ptr(),
            icon_small: 0,
        };
        // SAFETY: 注册无背景刷的最小窗口类；同名类已存在时失败可忽略。
        unsafe {
            let _ = RegisterClassExW(&wc);
        }
    });
}

struct Overlay {
    hwnd: Hwnd,
    owner: Hwnd,
    visible: bool,
    last_rect: Option<(i32, i32, i32, i32)>,
}

impl Overlay {
    fn create(owner: Hwnd) -> Result<Overlay, String> {
        ensure_class();
        let class_name = wide_str("RutoolsMfVideo");
        // SAFETY: 创建一个隐藏的弹出式覆盖窗口，父/所有者为主窗口句柄；
        // 使用 WS_EX_NOACTIVATE 避免点击视频时抢走主窗口焦点（Esc 仍由主窗口接收）。
        let hwnd = unsafe {
            let instance = GetModuleHandleW(std::ptr::null());
            CreateWindowExW(
                WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                class_name.as_ptr(),
                std::ptr::null(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                owner,
                0,
                instance,
                std::ptr::null_mut(),
            )
        };
        if hwnd == 0 {
            return Err("无法创建视频覆盖窗口".to_string());
        }
        Ok(Overlay {
            hwnd,
            owner,
            visible: false,
            last_rect: None,
        })
    }

    /// 把覆盖窗放到主窗口客户区的 `(x, y, w, h)`（物理像素）位置并显示；位置或可见性变化时返回 true。
    fn place(&mut self, x: i32, y: i32, w: i32, h: i32) -> bool {
        let mut origin = Point { x: 0, y: 0 };
        // SAFETY: origin 是可写点；用主窗口客户区原点换算屏幕坐标。
        unsafe {
            let _ = ClientToScreen(self.owner, &mut origin);
        }
        let target = (origin.x + x, origin.y + y, w.max(1), h.max(1));
        let was_visible = self.visible;
        if !self.visible {
            // SAFETY: 显示覆盖窗口且不抢焦点。
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            }
            self.visible = true;
        }
        let moved = self.last_rect != Some(target);
        if moved {
            // SAFETY: 移动并调整自建覆盖窗口尺寸。
            unsafe {
                let _ = MoveWindow(self.hwnd, target.0, target.1, target.2, target.3, 1);
            }
            self.last_rect = Some(target);
        }
        !was_visible || moved
    }

    fn hide(&mut self) {
        if self.visible {
            // SAFETY: 隐藏覆盖窗口。
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            self.visible = false;
            self.last_rect = None;
        }
    }
}

impl Drop for Overlay {
    fn drop(&mut self) {
        // SAFETY: 会话结束时销毁自建窗口。
        unsafe {
            let _ = DestroyWindow(self.hwnd);
        }
    }
}

type MfStartupFn = unsafe extern "system" fn(u32, u32) -> i32;
type MfCreatePlayerFn =
    unsafe extern "system" fn(*const u16, i32, u32, *mut c_void, Hwnd, *mut *mut c_void) -> i32;
type MfCreateFileFn = unsafe extern "system" fn(i32, i32, i32, *const u16, *mut *mut c_void) -> i32;
type MfCreateSourceResolverFn = unsafe extern "system" fn(*mut *mut c_void) -> i32;

struct MfApi {
    create_player: MfCreatePlayerFn,
    create_file: MfCreateFileFn,
    create_resolver: MfCreateSourceResolverFn,
}

fn mf_api() -> Option<&'static MfApi> {
    static API: OnceLock<Option<MfApi>> = OnceLock::new();
    API.get_or_init(|| {
        let plat_name = wide_str("mfplat.dll");
        // SAFETY: 动态加载系统媒体 DLL；失败时优雅回退。
        let plat = unsafe { LoadLibraryW(plat_name.as_ptr()) };
        if plat == 0 {
            return None;
        }
        let play_name = wide_str("mfplay.dll");
        // SAFETY: 同上，加载 MFPlay DLL。
        let play = unsafe { LoadLibraryW(play_name.as_ptr()) };
        if play == 0 {
            return None;
        }
        // SAFETY: 从已加载模块解析系统导出函数地址。
        let (startup, create_player, create_file, create_resolver) = unsafe {
            let startup = GetProcAddress(plat, c"MFStartup".as_ptr().cast());
            let create_player = GetProcAddress(play, c"MFPCreateMediaPlayer".as_ptr().cast());
            let create_file = GetProcAddress(plat, c"MFCreateFile".as_ptr().cast());
            let create_resolver = GetProcAddress(plat, c"MFCreateSourceResolver".as_ptr().cast());
            (startup, create_player, create_file, create_resolver)
        };
        if startup.is_null()
            || create_player.is_null()
            || create_file.is_null()
            || create_resolver.is_null()
        {
            return None;
        }
        // SAFETY: 函数签名与系统文档一致。
        let startup = unsafe { std::mem::transmute::<*const c_void, MfStartupFn>(startup) };
        // SAFETY: MFStartup 只需要在进程内调用一次，失败则放弃 MFPlay。
        if unsafe { startup(131_184, 0) } < 0 {
            return None;
        }
        Some(MfApi {
            // SAFETY: 函数签名与系统文档一致。
            create_player: unsafe {
                std::mem::transmute::<*const c_void, MfCreatePlayerFn>(create_player)
            },
            // SAFETY: 函数签名与系统文档一致。
            create_file: unsafe {
                std::mem::transmute::<*const c_void, MfCreateFileFn>(create_file)
            },
            // SAFETY: 函数签名与系统文档一致。
            create_resolver: unsafe {
                std::mem::transmute::<*const c_void, MfCreateSourceResolverFn>(create_resolver)
            },
        })
    })
    .as_ref()
}

/// MFP_POSITIONTYPE_100NS：全零 GUID。
const POSITION_100NS: Guid = guid(0, 0, 0, [0; 8]);
const MFP_OPTION_NO_REMOTE_DESKTOP_OPTIMIZATION: u32 = 4;

#[repr(C)]
struct PropVariant {
    vt: u16,
    r1: u16,
    r2: u16,
    r3: u16,
    data: [u8; 16],
}

impl PropVariant {
    fn zeroed() -> Self {
        // SAFETY: 全零 PROPVARIANT 表示 VT_EMPTY。
        unsafe { std::mem::zeroed() }
    }

    fn from_i64(value: i64) -> Self {
        let mut p = Self::zeroed();
        p.vt = 20; // VT_I8
        p.data[..8].copy_from_slice(&value.to_le_bytes());
        p
    }

    fn as_secs(&self) -> f64 {
        if self.vt != 20 && self.vt != 21 {
            return 0.0;
        }
        let mut bytes = [0u8; 8];
        bytes.copy_from_slice(&self.data[..8]);
        let secs = if self.vt == 20 {
            i64::from_le_bytes(bytes) as f64 / 1e7
        } else {
            u64::from_le_bytes(bytes) as f64 / 1e7
        };
        secs.max(0.0)
    }
}

#[repr(C)]
struct Size {
    cx: i32,
    cy: i32,
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct MfState {
    pub playing: bool,
    pub position: f64,
    pub duration: f64,
    pub ended: bool,
}

/// 从虚表取第 `index` 项并转换为函数指针类型。
///
/// # Safety
/// `ptr` 必须是有效 COM 接口指针，且 `index` 与函数签名匹配该接口。
unsafe fn slot<F: Copy>(ptr: *mut c_void, index: usize) -> F {
    // SAFETY: 由调用方保证接口与索引匹配。
    unsafe { std::mem::transmute_copy(&*vtable(ptr).add(index)) }
}

type PlayFn = unsafe extern "system" fn(*mut c_void) -> i32;
type SetPositionFn = unsafe extern "system" fn(*mut c_void, *const Guid, *const PropVariant) -> i32;
type GetPositionFn = unsafe extern "system" fn(*mut c_void, *const Guid, *mut PropVariant) -> i32;
type GetDurationFn = unsafe extern "system" fn(*mut c_void, *const Guid, *mut PropVariant) -> i32;
type GetStateFn = unsafe extern "system" fn(*mut c_void, *mut i32) -> i32;
type GetMediaItemFn = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32;
type GetNativeVideoSizeFn = unsafe extern "system" fn(*mut c_void, *mut Size, *mut Size) -> i32;
type HasVideoFn = unsafe extern "system" fn(*mut c_void, *mut i32, *mut i32) -> i32;
type ShutdownFn = unsafe extern "system" fn(*mut c_void) -> i32;
type CreateItemFromObjectFn =
    unsafe extern "system" fn(*mut c_void, *mut c_void, i32, usize, *mut *mut c_void) -> i32;
type SetMediaItemFn = unsafe extern "system" fn(*mut c_void, *mut c_void) -> i32;
type CreateObjectFromByteStreamFn = unsafe extern "system" fn(
    *mut c_void,
    *mut c_void,
    *const u16,
    u32,
    *mut c_void,
    *mut i32,
    *mut *mut c_void,
) -> i32;

pub(super) struct MfPlay {
    player: Option<ComPtr>,
    item: Option<ComPtr>,
    overlay: Option<Overlay>,
    ready: bool,
    has_video: bool,
    duration: f64,
    width: Option<u32>,
    height: Option<u32>,
    error: Option<String>,
}

impl MfPlay {
    /// 在主窗口线程上创建 MFPlay 会话。
    pub(super) fn start(path: &Path, owner: Hwnd, waker: Waker) -> Result<MfPlay, String> {
        set_waker(waker);
        let api = mf_api().ok_or_else(|| "系统缺少 Media Foundation".to_string())?;
        let overlay = Overlay::create(owner)?;
        let abs_len = std::path::absolute(path).map_or_else(
            |_| path.as_os_str().encode_wide().count(),
            |p| p.as_os_str().encode_wide().count(),
        );
        let has_extended = path.as_os_str().encode_wide().take(4).eq([
            b'\\' as u16,
            b'\\' as u16,
            b'?' as u16,
            b'\\' as u16,
        ]);
        let long = abs_len >= 260 || has_extended;
        let url = if long {
            Vec::new()
        } else {
            wide(path.as_os_str())
        };
        let url_ptr = if long { std::ptr::null() } else { url.as_ptr() };
        let mut raw: *mut c_void = std::ptr::null_mut();
        // SAFETY: URL 指针有效或为空；不传回调；覆盖窗句柄承载视频输出。
        let hr = unsafe {
            (api.create_player)(
                url_ptr,
                0,
                MFP_OPTION_NO_REMOTE_DESKTOP_OPTIMIZATION,
                std::ptr::null_mut(),
                overlay.hwnd,
                &mut raw,
            )
        };
        if hr < 0 || raw.is_null() {
            return Err(format!("MFPlay 创建失败：0x{:08X}", hr as u32));
        }
        let player = ComPtr::new(raw);
        if long {
            give_stream(api, &player, path).map_err(|e| {
                // SAFETY: 刚创建的播放器释放。
                unsafe {
                    let shutdown: ShutdownFn = slot(player.raw(), 38);
                    let _ = shutdown(player.raw());
                }
                format!("MFPlay 无法打开长路径：{e}")
            })?;
        }
        Ok(MfPlay {
            player: Some(player),
            item: None,
            overlay: Some(overlay),
            ready: false,
            has_video: false,
            duration: 0.0,
            width: None,
            height: None,
            error: None,
        })
    }

    /// 打开完成后自动开始播放；返回 true 表示状态有变化。
    pub(super) fn poll(&mut self) -> bool {
        let Some(player) = &self.player else {
            return false;
        };
        if self.ready {
            return false;
        }
        let mut raw_item: *mut c_void = std::ptr::null_mut();
        // SAFETY: player 有效，输出指针可写。
        let hr = unsafe {
            let f: GetMediaItemFn = slot(player.raw(), 18);
            f(player.raw(), &mut raw_item)
        };
        if hr < 0 || raw_item.is_null() {
            return false;
        }
        let item = ComPtr::new(raw_item);
        let mut has_video = 0i32;
        let mut selected = 0i32;
        // SAFETY: item 有效，输出指针可写。
        let hr = unsafe {
            let f: HasVideoFn = slot(item.raw(), 10);
            f(item.raw(), &mut has_video, &mut selected)
        };
        self.has_video = hr >= 0 && has_video != 0;
        let mut prop = PropVariant::zeroed();
        // SAFETY: 读取媒体时长（100 纳秒单位）。
        let hr = unsafe {
            let f: GetDurationFn = slot(item.raw(), 13);
            f(item.raw(), &POSITION_100NS, &mut prop)
        };
        if hr >= 0 {
            self.duration = prop.as_secs();
        }
        if self.has_video {
            let mut size = Size { cx: 0, cy: 0 };
            // SAFETY: 读取视频原始尺寸。
            let hr = unsafe {
                let f: GetNativeVideoSizeFn = slot(player.raw(), 25);
                f(player.raw(), &mut size, std::ptr::null_mut())
            };
            if hr >= 0 && size.cx > 0 && size.cy > 0 {
                self.width = Some(size.cx as u32);
                self.height = Some(size.cy as u32);
            }
        }
        self.item = Some(item);
        self.ready = true;
        // SAFETY: 媒体项就绪后开始播放。
        let hr = unsafe {
            let f: PlayFn = slot(player.raw(), 3);
            f(player.raw())
        };
        if hr < 0 {
            self.error = Some(format!("MFPlay 播放失败：0x{:08X}", hr as u32));
        }
        true
    }

    pub(super) fn last_error(&self) -> Option<&str> {
        self.error.as_deref()
    }

    pub(super) fn has_video(&self) -> bool {
        self.has_video
    }

    pub(super) fn duration(&self) -> f64 {
        self.duration
    }

    pub(super) fn video_size(&self) -> (Option<u32>, Option<u32>) {
        (self.width, self.height)
    }

    pub(super) fn state(&self) -> MfState {
        let Some(player) = &self.player else {
            return MfState::default();
        };
        let mut raw_state = 0i32;
        // SAFETY: 查询播放状态；失败时按停止处理。
        let hr = unsafe {
            let f: GetStateFn = slot(player.raw(), 13);
            f(player.raw(), &mut raw_state)
        };
        if hr < 0 {
            raw_state = 0;
        }
        // MFPlay 状态：0 空、1 停止、2 播放中、3 暂停、4 关闭。
        let playing = raw_state == 2;
        let mut prop = PropVariant::zeroed();
        // SAFETY: 读取当前播放位置（100 纳秒单位）。
        let hr = unsafe {
            let f: GetPositionFn = slot(player.raw(), 8);
            f(player.raw(), &POSITION_100NS, &mut prop)
        };
        let position = if hr >= 0 { prop.as_secs() } else { 0.0 };
        let ended = raw_state == 1 && self.duration > 0.0 && position >= self.duration - 0.2;
        MfState {
            playing,
            position,
            duration: self.duration,
            ended,
        }
    }

    pub(super) fn toggle(&mut self) -> bool {
        let Some(player) = &self.player else {
            return false;
        };
        if !self.ready {
            return false;
        }
        let st = self.state();
        if st.playing {
            // SAFETY: 暂停播放（Pause 位于虚表索引 4）。
            let _ = unsafe {
                let f: PlayFn = slot(player.raw(), 4);
                f(player.raw())
            };
            false
        } else {
            if st.ended || (st.duration > 0.0 && st.position >= st.duration - 0.05) {
                let at = PropVariant::from_i64(0);
                // SAFETY: 回到起点。
                let _ = unsafe {
                    let f: SetPositionFn = slot(player.raw(), 7);
                    f(player.raw(), &POSITION_100NS, &at)
                };
            }
            // SAFETY: 开始播放。
            let _ = unsafe {
                let f: PlayFn = slot(player.raw(), 3);
                f(player.raw())
            };
            true
        }
    }

    pub(super) fn seek(&mut self, secs: f64) {
        let Some(player) = &self.player else {
            return;
        };
        if !self.ready {
            return;
        }
        let at = PropVariant::from_i64((secs.max(0.0) * 1e7) as i64);
        // SAFETY: 设置播放位置。
        let _ = unsafe {
            let f: SetPositionFn = slot(player.raw(), 7);
            f(player.raw(), &POSITION_100NS, &at)
        };
    }

    /// 把覆盖窗放置在 CPUI 预览框中；`rect` 是相对主窗口客户区的逻辑坐标。
    pub(super) fn set_video_rect(&mut self, rect: (f32, f32, f32, f32), scale: f32) {
        let Some(overlay) = self.overlay.as_mut() else {
            return;
        };
        if !self.has_video {
            overlay.hide();
            return;
        }
        let x = (rect.0 * scale).round() as i32;
        let y = (rect.1 * scale).round() as i32;
        let w = (rect.2 * scale).round() as i32;
        let h = (rect.3 * scale).round() as i32;
        if w <= 0 || h <= 0 {
            overlay.hide();
            return;
        }
        if overlay.place(x, y, w, h)
            && let Some(player) = &self.player
        {
            // SAFETY: IMFPMediaPlayer::UpdateVideo 位于虚表索引 32，位置或尺寸变化后刷新视频输出。
            unsafe {
                let update: PlayFn = slot(player.raw(), 32);
                let _ = update(player.raw());
            }
        }
    }

    pub(super) fn shutdown(&mut self) {
        if let Some(overlay) = self.overlay.as_mut() {
            overlay.hide();
        }
        if let Some(player) = self.player.take() {
            // SAFETY: 关闭 MFPlay 会话并释放播放器。
            unsafe {
                let stop: PlayFn = slot(player.raw(), 5);
                let _ = stop(player.raw());
                let shutdown: ShutdownFn = slot(player.raw(), 38);
                let _ = shutdown(player.raw());
            }
        }
        self.item = None;
        self.overlay = None;
        self.ready = false;
    }
}

impl Drop for MfPlay {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// 长路径：用字节流创建媒体项。
fn give_stream(api: &MfApi, player: &ComPtr, path: &Path) -> Result<(), String> {
    let long = long_path(path);
    let name = wide(path.as_os_str());
    let mut stream_raw: *mut c_void = std::ptr::null_mut();
    // SAFETY: 字符串以 0 结尾；MF_ACCESSMODE_READ=1、OPENMODE_FAIL_IF_NOT_EXIST=0、
    // MF_FILEFLAGS_NONE=0。
    let hr = unsafe { (api.create_file)(1, 0, 0, long.as_ptr(), &mut stream_raw) };
    if hr < 0 || stream_raw.is_null() {
        return Err(format!("无法读取文件流：0x{:08X}", hr as u32));
    }
    let stream = ComPtr::new(stream_raw);
    let mut resolver_raw: *mut c_void = std::ptr::null_mut();
    // SAFETY: 创建源解析器。
    let hr = unsafe { (api.create_resolver)(&mut resolver_raw) };
    if hr < 0 || resolver_raw.is_null() {
        return Err(format!("无法创建源解析器：0x{:08X}", hr as u32));
    }
    let resolver = ComPtr::new(resolver_raw);
    let mut kind = 0i32;
    let mut source_raw: *mut c_void = std::ptr::null_mut();
    // SAFETY: 用字节流与文件名解析媒体源（MF_RESOLUTION_MEDIASOURCE=1）。
    let hr = unsafe {
        let f: CreateObjectFromByteStreamFn = slot(resolver.raw(), 4);
        f(
            resolver.raw(),
            stream.raw(),
            name.as_ptr(),
            1,
            std::ptr::null_mut(),
            &mut kind,
            &mut source_raw,
        )
    };
    if hr < 0 || source_raw.is_null() {
        return Err(format!("无法解析媒体源：0x{:08X}", hr as u32));
    }
    let source = ComPtr::new(source_raw);
    let mut item_raw: *mut c_void = std::ptr::null_mut();
    // SAFETY: 由媒体源创建播放项。
    let hr = unsafe {
        let f: CreateItemFromObjectFn = slot(player.raw(), 15);
        f(player.raw(), source.raw(), 1, 0, &mut item_raw)
    };
    if hr < 0 || item_raw.is_null() {
        return Err(format!("无法创建媒体项：0x{:08X}", hr as u32));
    }
    let item = ComPtr::new(item_raw);
    // SAFETY: 把媒体项交给播放器。
    let hr = unsafe {
        let f: SetMediaItemFn = slot(player.raw(), 16);
        f(player.raw(), item.raw())
    };
    if hr < 0 {
        return Err(format!("无法设置媒体项：0x{:08X}", hr as u32));
    }
    Ok(())
}

/// 检查是否有待处理的覆盖窗点击，并在需要时切换播放/暂停。
pub(super) fn take_click() -> bool {
    MF_TOGGLE.swap(false, Ordering::Relaxed)
}
