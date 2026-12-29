//! 屏幕取色插件：跟随光标的不透明圆角放大镜浮窗 + 后台单次 BitBlt 采样 + 全局低级输入钩子。

use cpui::{Color, Key, Monitor, Options, Rect, Sizing, Ui, Waker, Window};

use crate::plugins::Page;
use crate::plugins::kit::chip;
use crate::theme::{Tokens, font_px};

const GRID_SIZE: usize = 9;
const GRID_HALF: i32 = 4;
const GRID_PIXELS: usize = GRID_SIZE * GRID_SIZE;
const GRID_STRIDE_BYTES: usize = GRID_SIZE * 4;
const GRID_BYTES: usize = GRID_PIXELS * 4;

const LOUPE_W: f32 = 196.0;
const LOUPE_H: f32 = 276.0;
const CANVAS_SIZE: f32 = 162.0; // 9 × 18.0 整像素格
const LOUPE_OFFSET: f32 = 22.0;
const LOUPE_MARGIN: f32 = 6.0;

pub fn loupe_window() -> Window {
    Window::named("loupe")
}

pub fn loupe_options() -> Options {
    let mut opts = Options::new("rutools 取色")
        .size(LOUPE_W as u32, LOUPE_H as u32)
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .resizable(false)
        .visible(true)
        // 先聚焦确保浮窗被提到最前并可见；全局钩子生效后即便失焦仍可正常取色。
        .focused(true);
    #[cfg(windows)]
    if let Some((x, y)) = win::initial_loupe_position() {
        opts = opts.position(x, y);
    }
    crate::theme::ui_font(opts)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Rgb {
    pub r: u8,
    pub g: u8,
    pub b: u8,
}

impl Rgb {
    pub fn hex(&self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.r, self.g, self.b)
    }

    pub fn rgb(&self) -> String {
        format!("rgb({}, {}, {})", self.r, self.g, self.b)
    }

    pub fn hsl(&self) -> (u32, u32, u32) {
        let r = self.r as f32 / 255.0;
        let g = self.g as f32 / 255.0;
        let b = self.b as f32 / 255.0;
        let max = r.max(g).max(b);
        let min = r.min(g).min(b);
        let l = (max + min) / 2.0;
        let d = max - min;
        if d == 0.0 {
            return (0, 0, (l * 100.0).round() as u32);
        }
        let s = d / (1.0 - (2.0 * l - 1.0).abs());
        let h = if max == r {
            ((g - b) / d).rem_euclid(6.0)
        } else if max == g {
            (b - r) / d + 2.0
        } else {
            (r - g) / d + 4.0
        };
        (
            (h * 60.0).round() as u32 % 360,
            (s * 100.0).round() as u32,
            (l * 100.0).round() as u32,
        )
    }

    pub fn hsl_text(&self) -> String {
        let (h, s, l) = self.hsl();
        format!("hsl({h}, {s}%, {l}%)")
    }

    pub fn color(&self) -> Color {
        Color {
            r: self.r as f32 / 255.0,
            g: self.g as f32 / 255.0,
            b: self.b as f32 / 255.0,
            a: 1.0,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SampleSnapshot {
    pub cursor: (i32, i32),
    pub pixels: [Rgb; GRID_PIXELS],
}

impl SampleSnapshot {
    pub fn center(&self) -> Rgb {
        self.pixels[GRID_PIXELS / 2]
    }
}

/// 解码 9×9 的 32 位自上而下 `BI_RGB`（BGRA 字节序）像素缓冲区。
pub fn decode_bgra_grid(bytes: &[u8]) -> Option<[Rgb; GRID_PIXELS]> {
    if bytes.len() < GRID_BYTES {
        return None;
    }
    let mut pixels = [Rgb { r: 0, g: 0, b: 0 }; GRID_PIXELS];
    for (idx, slot) in pixels.iter_mut().enumerate() {
        let off = idx * 4;
        *slot = Rgb {
            r: bytes[off + 2],
            g: bytes[off + 1],
            b: bytes[off],
        };
    }
    Some(pixels)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PhysicalRect {
    pub left: i32,
    pub top: i32,
    pub right: i32,
    pub bottom: i32,
    pub primary: bool,
}

impl PhysicalRect {
    fn width(self) -> i32 {
        self.right - self.left
    }

    fn height(self) -> i32 {
        self.bottom - self.top
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LogicalMonitor {
    pub bounds: Rect,
    pub scale: f32,
    pub primary: bool,
}

impl From<Monitor> for LogicalMonitor {
    fn from(m: Monitor) -> Self {
        Self {
            bounds: m.bounds,
            scale: m.scale,
            primary: m.primary,
        }
    }
}

/// 将屏幕物理像素光标坐标换算到 CPUI 逻辑坐标，并返回光标所在显示器。
pub fn cursor_to_logical(
    cursor_phys: (i32, i32),
    phys_monitor: PhysicalRect,
    monitors: &[LogicalMonitor],
) -> Option<((f32, f32), LogicalMonitor)> {
    if monitors.is_empty() {
        return None;
    }
    let pw = phys_monitor.width().max(1) as f32;
    let ph = phys_monitor.height().max(1) as f32;
    let cx = cursor_phys.0 as f32;
    let cy = cursor_phys.1 as f32;

    let chosen = monitors
        .iter()
        .copied()
        .filter(|m| {
            let scale = m.scale.max(0.01);
            m.primary == phys_monitor.primary
                && ((m.bounds.w * scale) - pw).abs() <= 2.0
                && ((m.bounds.h * scale) - ph).abs() <= 2.0
        })
        .min_by(|a, b| {
            let dist = |m: &LogicalMonitor| {
                let scale = m.scale.max(0.01);
                let px = cx / scale;
                let py = cy / scale;
                let dx = (m.bounds.x - px)
                    .max(px - (m.bounds.x + m.bounds.w))
                    .max(0.0);
                let dy = (m.bounds.y - py)
                    .max(py - (m.bounds.y + m.bounds.h))
                    .max(0.0);
                dx * dx + dy * dy
            };
            dist(a).total_cmp(&dist(b))
        })
        .or_else(|| monitors.iter().copied().find(|m| m.primary))
        .or_else(|| monitors.first().copied())?;

    let scale = chosen.scale.max(0.01);
    let lx = chosen.bounds.x + (cx - phys_monitor.left as f32) / scale;
    let ly = chosen.bounds.y + (cy - phys_monitor.top as f32) / scale;
    Some(((lx, ly), chosen))
}

/// 根据逻辑光标位置与屏幕边界计算放大镜浮窗左上角位置。
/// 默认在光标右下方偏移，靠近右/下边缘时翻转到左/上方，并始终保持在屏幕内。
pub fn loupe_position(cursor_logical: (f32, f32), bounds: Rect, size: (f32, f32)) -> (f32, f32) {
    let (cx, cy) = cursor_logical;
    let (w, h) = size;
    let max_x = bounds.x + bounds.w - LOUPE_MARGIN;
    let max_y = bounds.y + bounds.h - LOUPE_MARGIN;
    let mut x = cx + LOUPE_OFFSET;
    if x + w > max_x {
        x = cx - LOUPE_OFFSET - w;
    }
    let mut y = cy + LOUPE_OFFSET;
    if y + h > max_y {
        y = cy - LOUPE_OFFSET - h;
    }
    let lo_x = bounds.x + LOUPE_MARGIN;
    let hi_x = (max_x - w).max(lo_x);
    let lo_y = bounds.y + LOUPE_MARGIN;
    let hi_y = (max_y - h).max(lo_y);
    (x.clamp(lo_x, hi_x).round(), y.clamp(lo_y, hi_y).round())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PickerEvent {
    ConfirmAtPoint(i32, i32),
    ConfirmCurrent,
    Cancel,
}

#[cfg(windows)]
mod win {
    use std::cell::RefCell;
    use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU8, Ordering};
    use std::sync::{Arc, Condvar, Mutex, PoisonError, mpsc};
    use std::thread::{self, JoinHandle};
    use std::time::Duration;

    use cpui::Waker;

    use super::{
        GRID_BYTES, GRID_HALF, GRID_SIZE, GRID_STRIDE_BYTES, LOUPE_H, LOUPE_W, PhysicalRect,
        PickerEvent, Rect, Rgb, SampleSnapshot, decode_bgra_grid, loupe_position,
    };

    const SRCCOPY: u32 = 0x00CC_0020;
    const BI_RGB: u32 = 0;
    const DIB_RGB_COLORS: u32 = 0;
    const MONITOR_DEFAULTTONEAREST: u32 = 2;
    const MONITORINFOF_PRIMARY: u32 = 1;
    const DWMWA_WINDOW_CORNER_PREFERENCE: u32 = 33;
    const DWMWCP_ROUND: i32 = 2;
    const DWMWA_BORDER_COLOR: u32 = 34;
    const DWMWA_COLOR_NONE: u32 = 0xFFFF_FFFE;

    const WH_KEYBOARD_LL: i32 = 13;
    const WH_MOUSE_LL: i32 = 14;
    const WM_QUIT: u32 = 0x0012;
    const WM_KEYDOWN: usize = 0x0100;
    const WM_KEYUP: usize = 0x0101;
    const WM_LBUTTONDOWN: usize = 0x0201;
    const WM_LBUTTONUP: usize = 0x0202;
    const WM_RBUTTONDOWN: usize = 0x0204;
    const WM_RBUTTONUP: usize = 0x0205;
    const PM_NOREMOVE: u32 = 0x0000;

    const VK_RETURN: u32 = 0x0D;
    const VK_ESCAPE: u32 = 0x1B;
    const VK_SPACE: u32 = 0x20;

    const EVENT_NONE: u8 = 0;
    const EVENT_CONFIRM_POINT: u8 = 1;
    const EVENT_CONFIRM_CURRENT: u8 = 2;
    const EVENT_CANCEL: u8 = 3;

    type HookProc = unsafe extern "system" fn(i32, usize, isize) -> isize;

    #[repr(C)]
    #[derive(Clone, Copy)]
    pub(super) struct Point {
        pub(super) x: i32,
        pub(super) y: i32,
    }

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct WinRect {
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
    }

    #[repr(C)]
    struct MonitorInfo {
        cb_size: u32,
        rc_monitor: WinRect,
        rc_work: WinRect,
        dw_flags: u32,
    }

    #[repr(C)]
    struct BitmapInfoHeader {
        bi_size: u32,
        bi_width: i32,
        bi_height: i32,
        bi_planes: u16,
        bi_bit_count: u16,
        bi_compression: u32,
        bi_size_image: u32,
        bi_x_pels_per_meter: i32,
        bi_y_pels_per_meter: i32,
        bi_clr_used: u32,
        bi_clr_important: u32,
    }

    #[repr(C)]
    struct BitmapInfo {
        header: BitmapInfoHeader,
        colors: [u32; 1],
    }

    #[repr(C)]
    struct MsLlHookStruct {
        pt: Point,
        mouse_data: u32,
        flags: u32,
        time: u32,
        dw_extra_info: usize,
    }

    #[repr(C)]
    struct KbdLlHookStruct {
        vk_code: u32,
        scan_code: u32,
        flags: u32,
        time: u32,
        dw_extra_info: usize,
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn GetCursorPos(point: *mut Point) -> i32;
        fn GetDC(hwnd: isize) -> isize;
        fn ReleaseDC(hwnd: isize, hdc: isize) -> i32;
        fn MonitorFromRect(lprc: *const WinRect, dw_flags: u32) -> isize;
        fn GetMonitorInfoW(h_monitor: isize, lpmi: *mut MonitorInfo) -> i32;
        fn GetDpiForSystem() -> u32;
        fn SetWindowsHookExW(
            id_hook: i32,
            lpfn: Option<HookProc>,
            hmod: isize,
            dw_thread_id: u32,
        ) -> isize;
        fn UnhookWindowsHookEx(hhk: isize) -> i32;
        fn CallNextHookEx(hhk: isize, n_code: i32, w_param: usize, l_param: isize) -> isize;
        fn PeekMessageW(
            lp_msg: *mut crate::search::clipboard::Msg,
            h_wnd: isize,
            w_msg_filter_min: u32,
            w_msg_filter_max: u32,
            w_remove_msg: u32,
        ) -> i32;
        fn PostThreadMessageW(id_thread: u32, msg: u32, w_param: usize, l_param: isize) -> i32;
    }

    #[link(name = "gdi32")]
    unsafe extern "system" {
        fn CreateCompatibleDC(hdc: isize) -> isize;
        fn DeleteDC(hdc: isize) -> i32;
        fn CreateDIBSection(
            hdc: isize,
            lpbmi: *const BitmapInfo,
            usage: u32,
            ppv_bits: *mut *mut core::ffi::c_void,
            h_section: isize,
            offset: u32,
        ) -> isize;
        fn SelectObject(hdc: isize, h: isize) -> isize;
        fn DeleteObject(ho: isize) -> i32;
        fn BitBlt(
            hdc: isize,
            x: i32,
            y: i32,
            cx: i32,
            cy: i32,
            hdc_src: isize,
            x1: i32,
            y1: i32,
            rop: u32,
        ) -> i32;
        fn GdiFlush() -> i32;
    }

    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn GetCurrentThreadId() -> u32;
    }

    #[link(name = "dwmapi")]
    unsafe extern "system" {
        fn DwmSetWindowAttribute(
            hwnd: *mut core::ffi::c_void,
            attribute: u32,
            value: *const core::ffi::c_void,
            size: u32,
        ) -> i32;
    }

    pub(super) fn cursor_position() -> Option<(i32, i32)> {
        let mut point = Point { x: 0, y: 0 };
        // SAFETY: point 为本地栈上可写 Point 缓冲，GetCursorPos 在调用期间仅写入该结构体。
        let ok = unsafe { GetCursorPos(&mut point) };
        (ok != 0).then_some((point.x, point.y))
    }

    pub(super) fn monitor_at_cursor(x: i32, y: i32) -> Option<PhysicalRect> {
        let rect = WinRect {
            left: x,
            top: y,
            right: x.saturating_add(1),
            bottom: y.saturating_add(1),
        };
        // SAFETY: rect 为有效的本地矩形指针，返回显示器句柄或 0。
        let hmon = unsafe { MonitorFromRect(&rect, MONITOR_DEFAULTTONEAREST) };
        if hmon == 0 {
            return None;
        }
        let mut info = MonitorInfo {
            cb_size: std::mem::size_of::<MonitorInfo>() as u32,
            rc_monitor: WinRect {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            rc_work: WinRect {
                left: 0,
                top: 0,
                right: 0,
                bottom: 0,
            },
            dw_flags: 0,
        };
        // SAFETY: info 已设置正确的 cb_size，GetMonitorInfoW 仅写入该本地结构体。
        let ok = unsafe { GetMonitorInfoW(hmon, &mut info) };
        if ok == 0 {
            return None;
        }
        Some(PhysicalRect {
            left: info.rc_monitor.left,
            top: info.rc_monitor.top,
            right: info.rc_monitor.right,
            bottom: info.rc_monitor.bottom,
            primary: (info.dw_flags & MONITORINFOF_PRIMARY) != 0,
        })
    }

    pub(super) fn initial_loupe_position() -> Option<(f32, f32)> {
        let (cx, cy) = cursor_position()?;
        let pm = monitor_at_cursor(cx, cy)?;
        // SAFETY: 无指针参数的只读系统 DPI 查询；返回值异常为 0 时回退到 96 DPI。
        let raw_dpi = unsafe { GetDpiForSystem() };
        let dpi = if raw_dpi == 0 { 96 } else { raw_dpi };
        let scale = (dpi as f32 / 96.0).max(1.0);
        let bounds = Rect::new(
            pm.left as f32 / scale,
            pm.top as f32 / scale,
            pm.width() as f32 / scale,
            pm.height() as f32 / scale,
        );
        let cursor_logical = (cx as f32 / scale, cy as f32 / scale);
        Some(loupe_position(cursor_logical, bounds, (LOUPE_W, LOUPE_H)))
    }

    pub(super) fn apply_dwm_rounded(hwnd: isize) {
        if hwnd == 0 {
            return;
        }
        let preference = DWMWCP_ROUND;
        let no_border = DWMWA_COLOR_NONE;
        // SAFETY: hwnd 为当前进程正在绘制的活窗口；preference 与 no_border 为本地有效栈变量，
        // size 与其类型字节数一致；不支持该属性的旧版系统仅返回失败码。
        unsafe {
            let _ = DwmSetWindowAttribute(
                hwnd as *mut core::ffi::c_void,
                DWMWA_WINDOW_CORNER_PREFERENCE,
                (&raw const preference).cast(),
                std::mem::size_of::<i32>() as u32,
            );
            let _ = DwmSetWindowAttribute(
                hwnd as *mut core::ffi::c_void,
                DWMWA_BORDER_COLOR,
                (&raw const no_border).cast(),
                std::mem::size_of::<u32>() as u32,
            );
        }
    }

    /// 复用单个内存 DC 与 9×9 32 位自上而下 DIBSection 的屏幕采样器。
    pub(super) struct GridSampler {
        mem_dc: isize,
        dib: isize,
        old_obj: isize,
        bits: *mut u8,
    }

    // SAFETY: GridSampler 仅包含 GDI 句柄与 DIB 像素指针，同一时刻只归单一线程持有并在 Drop 中释放。
    unsafe impl Send for GridSampler {}

    impl GridSampler {
        pub(super) fn new() -> Option<Self> {
            // SAFETY: 传入 0 创建兼容屏幕格式的内存 DC。
            let mem_dc = unsafe { CreateCompatibleDC(0) };
            if mem_dc == 0 {
                return None;
            }
            let bmi = BitmapInfo {
                header: BitmapInfoHeader {
                    bi_size: std::mem::size_of::<BitmapInfoHeader>() as u32,
                    bi_width: GRID_SIZE as i32,
                    // 负高度表示自上而下 DIB，与屏幕扫描顺序一致。
                    bi_height: -(GRID_SIZE as i32),
                    bi_planes: 1,
                    bi_bit_count: 32,
                    bi_compression: BI_RGB,
                    bi_size_image: GRID_BYTES as u32,
                    bi_x_pels_per_meter: 0,
                    bi_y_pels_per_meter: 0,
                    bi_clr_used: 0,
                    bi_clr_important: 0,
                },
                colors: [0],
            };
            let mut bits: *mut core::ffi::c_void = core::ptr::null_mut();
            // SAFETY: bmi 与 bits 均为有效本地变量，成功时返回 9×9×4 字节的可写像素缓冲区。
            let dib = unsafe { CreateDIBSection(mem_dc, &bmi, DIB_RGB_COLORS, &mut bits, 0, 0) };
            if dib == 0 || bits.is_null() {
                if dib != 0 {
                    // SAFETY: dib 非零，创建失败路径立即销毁释放。
                    unsafe {
                        let _ = DeleteObject(dib);
                    }
                }
                // SAFETY: mem_dc 非零，创建失败路径立即销毁释放。
                unsafe {
                    let _ = DeleteDC(mem_dc);
                }
                return None;
            }
            // SAFETY: mem_dc 与 dib 均有效且未销毁，返回值 old_obj 在 Drop 时恢复。
            let old_obj = unsafe { SelectObject(mem_dc, dib) };
            if old_obj == 0 || old_obj == -1 {
                // SAFETY: SelectObject 失败，依次释放 dib 与 mem_dc。
                unsafe {
                    let _ = DeleteObject(dib);
                    let _ = DeleteDC(mem_dc);
                }
                return None;
            }
            Some(Self {
                mem_dc,
                dib,
                old_obj,
                bits: bits.cast::<u8>(),
            })
        }

        pub(super) fn sample_grid(&mut self, cx: i32, cy: i32) -> Option<SampleSnapshot> {
            // SAFETY: self.bits 指向 CreateDIBSection 分配且尚未释放的 GRID_BYTES 字节内存。
            unsafe {
                core::ptr::write_bytes(self.bits, 0, GRID_BYTES);
            }
            // SAFETY: 传入 0 获取整个虚拟屏幕 DC，非零返回后在下方立即 ReleaseDC。
            let screen_dc = unsafe { GetDC(0) };
            if screen_dc == 0 {
                return None;
            }
            let src_x = cx.saturating_sub(GRID_HALF);
            let src_y = cy.saturating_sub(GRID_HALF);
            // SAFETY: 仅使用 SRCCOPY（不带 CAPTUREBLT 避免鼠标光标闪烁），尺寸与 DIB 完全一致。
            let ok = unsafe {
                BitBlt(
                    self.mem_dc,
                    0,
                    0,
                    GRID_SIZE as i32,
                    GRID_SIZE as i32,
                    screen_dc,
                    src_x,
                    src_y,
                    SRCCOPY,
                )
            };
            // SAFETY: 释放上面由 GetDC(0) 取得的屏幕 DC。
            unsafe {
                let _ = ReleaseDC(0, screen_dc);
            }
            if ok == 0 {
                return None;
            }
            // SAFETY: 确保 GDI 已把 BitBlt 结果刷入 DIB 内存后再读取像素。
            unsafe {
                let _ = GdiFlush();
            }
            // SAFETY: self.bits 指向 GRID_BYTES 字节的连续 BGRA 像素缓冲区，且仅在当前调用期间借用。
            let bytes = unsafe { core::slice::from_raw_parts(self.bits, GRID_BYTES) };
            debug_assert_eq!(GRID_STRIDE_BYTES * GRID_SIZE, GRID_BYTES);
            let pixels = decode_bgra_grid(bytes)?;
            Some(SampleSnapshot {
                cursor: (cx, cy),
                pixels,
            })
        }
    }

    impl Drop for GridSampler {
        fn drop(&mut self) {
            // SAFETY: 严格按 GDI 要求先恢复旧对象，再删除 DIB 与内存 DC。
            unsafe {
                let _ = SelectObject(self.mem_dc, self.old_obj);
                let _ = DeleteObject(self.dib);
                let _ = DeleteDC(self.mem_dc);
            }
        }
    }

    /// 用单次 1×1 `BitBlt` 读取指定屏幕物理像素颜色，避免慢速 `GetPixel`。
    pub(super) fn sample_pixel(x: i32, y: i32) -> Option<Rgb> {
        let sampler = GridSampler::new()?;
        let mem_dc = sampler.mem_dc;
        // SAFETY: 清除中心区域对应的 DIB 缓冲避免残留。
        unsafe {
            core::ptr::write_bytes(sampler.bits, 0, GRID_BYTES);
        }
        // SAFETY: 传入 0 获取屏幕 DC，读取后立即释放。
        let screen_dc = unsafe { GetDC(0) };
        if screen_dc == 0 {
            return None;
        }
        // SAFETY: 仅拷贝 (x, y) 处的单个像素到 DIB 左上角。
        let ok = unsafe { BitBlt(mem_dc, 0, 0, 1, 1, screen_dc, x, y, SRCCOPY) };
        // SAFETY: 释放屏幕 DC。
        unsafe {
            let _ = ReleaseDC(0, screen_dc);
        }
        if ok == 0 {
            return None;
        }
        // SAFETY: 刷新 GDI 确保内存已可见。
        unsafe {
            let _ = GdiFlush();
        }
        // SAFETY: sampler.bits 至少包含 4 字节（实际 GRID_BYTES 字节）有效 BGRA 数据。
        let b = unsafe { *sampler.bits };
        // SAFETY: 偏移 1 在 GRID_BYTES 范围内。
        let g = unsafe { *sampler.bits.add(1) };
        // SAFETY: 偏移 2 在 GRID_BYTES 范围内。
        let r = unsafe { *sampler.bits.add(2) };
        Some(Rgb { r, g, b })
    }

    struct PickerShared {
        stop: AtomicBool,
        wake_lock: Mutex<bool>,
        wake_cvar: Condvar,
        snapshot: Mutex<Option<SampleSnapshot>>,
        event_kind: AtomicU8,
        event_x: AtomicI32,
        event_y: AtomicI32,
        waker: Waker,
    }

    impl PickerShared {
        fn new(waker: Waker) -> Self {
            Self {
                stop: AtomicBool::new(false),
                wake_lock: Mutex::new(false),
                wake_cvar: Condvar::new(),
                snapshot: Mutex::new(None),
                event_kind: AtomicU8::new(EVENT_NONE),
                event_x: AtomicI32::new(0),
                event_y: AtomicI32::new(0),
                waker,
            }
        }

        fn push_event(&self, event: PickerEvent) {
            let (kind, x, y) = match event {
                PickerEvent::ConfirmAtPoint(x, y) => (EVENT_CONFIRM_POINT, x, y),
                PickerEvent::ConfirmCurrent => (EVENT_CONFIRM_CURRENT, 0, 0),
                PickerEvent::Cancel => (EVENT_CANCEL, 0, 0),
            };
            self.event_x.store(x, Ordering::Relaxed);
            self.event_y.store(y, Ordering::Relaxed);
            if self
                .event_kind
                .compare_exchange(EVENT_NONE, kind, Ordering::Release, Ordering::Relaxed)
                .is_ok()
            {
                self.waker.wake();
            }
        }

        fn take_event(&self) -> Option<PickerEvent> {
            let kind = self.event_kind.swap(EVENT_NONE, Ordering::AcqRel);
            match kind {
                EVENT_CONFIRM_POINT => Some(PickerEvent::ConfirmAtPoint(
                    self.event_x.load(Ordering::Relaxed),
                    self.event_y.load(Ordering::Relaxed),
                )),
                EVENT_CONFIRM_CURRENT => Some(PickerEvent::ConfirmCurrent),
                EVENT_CANCEL => Some(PickerEvent::Cancel),
                _ => None,
            }
        }

        fn should_stop(&self) -> bool {
            self.stop.load(Ordering::Acquire)
        }

        fn signal_stop(&self) {
            self.stop.store(true, Ordering::Release);
            let mut flag = self
                .wake_lock
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            *flag = true;
            self.wake_cvar.notify_all();
        }

        fn wait_interval(&self, dur: Duration) -> bool {
            let guard = self
                .wake_lock
                .lock()
                .unwrap_or_else(PoisonError::into_inner);
            if *guard || self.should_stop() {
                return true;
            }
            let (guard, _) = self
                .wake_cvar
                .wait_timeout(guard, dur)
                .unwrap_or_else(PoisonError::into_inner);
            *guard || self.should_stop()
        }
    }

    struct HookContext {
        shared: Arc<PickerShared>,
        lbutton_armed: bool,
        rbutton_armed: bool,
        swallow_key_up: u32,
    }

    thread_local! {
        static HOOK_CTX: RefCell<Option<HookContext>> = const { RefCell::new(None) };
    }

    unsafe extern "system" fn mouse_hook_proc(
        n_code: i32,
        w_param: usize,
        l_param: isize,
    ) -> isize {
        if n_code >= 0 && l_param != 0 {
            let action = match w_param {
                WM_LBUTTONDOWN => Some((1u8, None)),
                WM_LBUTTONUP => {
                    // SAFETY: WH_MOUSE_LL 回调中 n_code >= 0 时 l_param 指向有效的 MSLLHOOKSTRUCT。
                    let info = unsafe { &*(l_param as *const MsLlHookStruct) };
                    Some((2u8, Some((info.pt.x, info.pt.y))))
                }
                WM_RBUTTONDOWN => Some((3u8, None)),
                WM_RBUTTONUP => Some((4u8, None)),
                _ => None,
            };
            if let Some((code, pt)) = action {
                let mut swallow = false;
                let mut emit = None;
                HOOK_CTX.with(|cell| {
                    if let Ok(mut guard) = cell.try_borrow_mut()
                        && let Some(ctx) = guard.as_mut()
                        && !ctx.shared.should_stop()
                    {
                        match code {
                            1 => {
                                ctx.lbutton_armed = true;
                                swallow = true;
                            }
                            2 if ctx.lbutton_armed => {
                                ctx.lbutton_armed = false;
                                swallow = true;
                                if let Some((x, y)) = pt {
                                    emit = Some((
                                        Arc::clone(&ctx.shared),
                                        PickerEvent::ConfirmAtPoint(x, y),
                                    ));
                                }
                            }
                            3 => {
                                ctx.rbutton_armed = true;
                                swallow = true;
                            }
                            4 if ctx.rbutton_armed => {
                                ctx.rbutton_armed = false;
                                swallow = true;
                                emit = Some((Arc::clone(&ctx.shared), PickerEvent::Cancel));
                            }
                            _ => {}
                        }
                    }
                });
                if let Some((shared, event)) = emit {
                    shared.push_event(event);
                }
                if swallow {
                    return 1;
                }
            }
        }
        // SAFETY: 放行未消费的低级鼠标事件给钩子链下一节点。
        unsafe { CallNextHookEx(0, n_code, w_param, l_param) }
    }

    unsafe extern "system" fn keyboard_hook_proc(
        n_code: i32,
        w_param: usize,
        l_param: isize,
    ) -> isize {
        if n_code >= 0 && l_param != 0 && matches!(w_param, WM_KEYDOWN | WM_KEYUP) {
            // SAFETY: WH_KEYBOARD_LL 回调中 n_code >= 0 时 l_param 指向有效的 KBDLLHOOKSTRUCT。
            let info = unsafe { &*(l_param as *const KbdLlHookStruct) };
            let vk = info.vk_code;
            let mut swallow = false;
            let mut emit = None;
            HOOK_CTX.with(|cell| {
                if let Ok(mut guard) = cell.try_borrow_mut()
                    && let Some(ctx) = guard.as_mut()
                    && !ctx.shared.should_stop()
                {
                    if w_param == WM_KEYDOWN {
                        match vk {
                            VK_ESCAPE => {
                                ctx.swallow_key_up = vk;
                                swallow = true;
                                emit = Some((Arc::clone(&ctx.shared), PickerEvent::Cancel));
                            }
                            VK_RETURN | VK_SPACE => {
                                ctx.swallow_key_up = vk;
                                swallow = true;
                                emit = Some((Arc::clone(&ctx.shared), PickerEvent::ConfirmCurrent));
                            }
                            _ => {}
                        }
                    } else if w_param == WM_KEYUP && ctx.swallow_key_up == vk {
                        ctx.swallow_key_up = 0;
                        swallow = true;
                    }
                }
            });
            if let Some((shared, event)) = emit {
                shared.push_event(event);
            }
            if swallow {
                return 1;
            }
        }
        // SAFETY: 放行未消费的低级键盘事件（含 WM_SYSKEYDOWN，不影响 Alt+Tab / Alt+Space）。
        unsafe { CallNextHookEx(0, n_code, w_param, l_param) }
    }

    pub(super) struct PickerSession {
        shared: Arc<PickerShared>,
        hook_tid: u32,
        hook_thread: Option<JoinHandle<()>>,
        hooks_active: bool,
    }

    impl PickerSession {
        pub(super) fn start(waker: Waker) -> Self {
            let shared = Arc::new(PickerShared::new(waker));

            // 后台采样线程：复用单个 DIBSection 与内存 DC，锁外做 BitBlt，有变化或首次时唤醒 UI。
            let sampler_shared = Arc::clone(&shared);
            let _ = thread::Builder::new()
                .name("rutools-color-sampler".into())
                .spawn(move || {
                    let Some(mut sampler) = GridSampler::new() else {
                        return;
                    };
                    let mut last_snapshot: Option<SampleSnapshot> = None;
                    let mut last_cursor: Option<(i32, i32)> = None;
                    while !sampler_shared.should_stop() {
                        let cursor = cursor_position();
                        let moved = cursor != last_cursor;
                        if let Some((cx, cy)) = cursor
                            && let Some(snap) = sampler.sample_grid(cx, cy)
                            && last_snapshot.as_ref() != Some(&snap)
                        {
                            last_snapshot = Some(snap);
                            {
                                let mut slot = sampler_shared
                                    .snapshot
                                    .lock()
                                    .unwrap_or_else(PoisonError::into_inner);
                                *slot = Some(snap);
                            }
                            sampler_shared.waker.wake();
                        }
                        last_cursor = cursor;
                        let delay = if moved {
                            Duration::from_millis(4)
                        } else {
                            Duration::from_millis(40)
                        };
                        if sampler_shared.wait_interval(delay) {
                            break;
                        }
                    }
                });

            // 独立钩子线程：先 PeekMessageW 建队列，再装钩子并回传 (tid, ok)，避免 WM_QUIT 竞态。
            let hook_shared = Arc::clone(&shared);
            let (ready_tx, ready_rx) = mpsc::sync_channel::<(u32, bool)>(1);
            let hook_thread = thread::Builder::new()
                .name("rutools-color-hook".into())
                .spawn(move || {
                    // SAFETY: 无指针纯查询接口，返回当前钩子线程 ID。
                    let tid = unsafe { GetCurrentThreadId() };
                    let mut msg = crate::search::clipboard::Msg::default();
                    // SAFETY: 强制为当前线程创建消息队列，确保后续 PostThreadMessageW(WM_QUIT) 不会丢失。
                    unsafe {
                        let _ = PeekMessageW(&mut msg, 0, 0, 0, PM_NOREMOVE);
                    }
                    HOOK_CTX.with(|cell| {
                        *cell.borrow_mut() = Some(HookContext {
                            shared: hook_shared,
                            lbutton_armed: false,
                            rbutton_armed: false,
                            swallow_key_up: 0,
                        });
                    });
                    // SAFETY: 全局低级钩子在 Windows 上无需 DLL hmod，传 0 并绑定当前线程消息队列。
                    let mouse_hook =
                        unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(mouse_hook_proc), 0, 0) };
                    // SAFETY: 同上，安装低级键盘钩子。
                    let key_hook = unsafe {
                        SetWindowsHookExW(WH_KEYBOARD_LL, Some(keyboard_hook_proc), 0, 0)
                    };
                    let hooks_ok = mouse_hook != 0 && key_hook != 0;
                    let _ = ready_tx.send((tid, hooks_ok));

                    if mouse_hook != 0 || key_hook != 0 {
                        loop {
                            // SAFETY: msg 为本地可写结构；返回值 <= 0 表示收到 WM_QUIT 或出错。
                            let ret =
                                unsafe { crate::search::clipboard::GetMessageW(&mut msg, 0, 0, 0) };
                            if ret <= 0 || msg.message == WM_QUIT {
                                break;
                            }
                        }
                    }
                    if mouse_hook != 0 {
                        // SAFETY: 卸载本线程安装的低级鼠标钩子。
                        unsafe {
                            let _ = UnhookWindowsHookEx(mouse_hook);
                        }
                    }
                    if key_hook != 0 {
                        // SAFETY: 卸载本线程安装的低级键盘钩子。
                        unsafe {
                            let _ = UnhookWindowsHookEx(key_hook);
                        }
                    }
                    HOOK_CTX.with(|cell| {
                        *cell.borrow_mut() = None;
                    });
                })
                .ok();

            let (hook_tid, hooks_active) = if hook_thread.is_some() {
                ready_rx.recv().unwrap_or((0, false))
            } else {
                (0, false)
            };

            Self {
                shared,
                hook_tid,
                hook_thread,
                hooks_active,
            }
        }

        pub(super) fn hooks_active(&self) -> bool {
            self.hooks_active
        }

        pub(super) fn latest_snapshot(&self) -> Option<SampleSnapshot> {
            *self
                .shared
                .snapshot
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
        }

        pub(super) fn take_event(&self) -> Option<PickerEvent> {
            self.shared.take_event()
        }
    }

    impl Drop for PickerSession {
        fn drop(&mut self) {
            self.shared.signal_stop();
            if self.hook_tid != 0 {
                // SAFETY: 钩子线程在回传 tid 前已调用 PeekMessageW 创建消息队列，WM_QUIT 可安全投递。
                unsafe {
                    let _ = PostThreadMessageW(self.hook_tid, WM_QUIT, 0, 0);
                }
            }
            if let Some(handle) = self.hook_thread.take() {
                // 确保钩子已彻底卸载后再恢复主窗口。
                let _ = handle.join();
            }
        }
    }
}

pub struct ColorState {
    pub picking: bool,
    pub current: Option<Rgb>,
    pub snapshot: Option<SampleSnapshot>,
    pub history: Vec<Rgb>,
    pub message: String,
    pub show_loupe: bool,
    pub close_loupe: bool,
    /// 页签：0 屏幕取色，1 颜色格式转换。
    pub tab: usize,
    converter: Option<Box<dyn Page>>,
    last_loupe_pos: Option<(i32, i32)>,
    styled_hwnd: Option<isize>,
    pending_copy: Option<String>,
    #[cfg(windows)]
    session: Option<win::PickerSession>,
}

impl ColorState {
    pub fn new() -> Self {
        Self {
            picking: false,
            current: None,
            snapshot: None,
            history: Vec::new(),
            message: String::new(),
            show_loupe: false,
            close_loupe: false,
            tab: 0,
            converter: None,
            last_loupe_pos: None,
            styled_hwnd: None,
            pending_copy: None,
            #[cfg(windows)]
            session: None,
        }
    }

    pub fn start(&mut self) {
        self.picking = true;
        self.show_loupe = true;
        self.close_loupe = false;
        self.current = None;
        self.snapshot = None;
        self.last_loupe_pos = None;
        self.styled_hwnd = None;
        self.message = "移动鼠标对准颜色，左键 / Enter 取色并复制，右键 / Esc 取消".to_string();
    }

    /// 启动后台采样与全局钩子会话；返回钩子是否成功挂载（失败时由调用方 focus 浮窗作键盘回退）。
    pub fn begin_session(&mut self, waker: Waker) -> bool {
        #[cfg(windows)]
        {
            self.session = None;
            let session = win::PickerSession::start(waker);
            let active = session.hooks_active();
            self.session = Some(session);
            active
        }
        #[cfg(not(windows))]
        {
            let _ = waker;
            false
        }
    }

    fn stop_session(&mut self) {
        #[cfg(windows)]
        {
            self.session = None;
        }
    }

    fn record_pick(&mut self, rgb: Rgb) -> String {
        let hex = rgb.hex();
        self.current = Some(rgb);
        self.history.retain(|c| *c != rgb);
        self.history.insert(0, rgb);
        self.history.truncate(12);
        self.message = format!("已复制 {hex}");
        self.stop_session();
        self.picking = false;
        self.show_loupe = false;
        self.close_loupe = true;
        hex
    }

    fn complete_pick(&mut self, rgb: Rgb) {
        let hex = self.record_pick(rgb);
        #[cfg(windows)]
        let copied = crate::platform::set_clipboard_text(&hex);
        #[cfg(not(windows))]
        let copied = false;
        if !copied {
            self.pending_copy = Some(hex);
        }
    }

    /// 取消当前取色（如浮窗被 Alt+F4 关闭或全局热键中断）。
    pub fn cancel_external(&mut self) {
        self.stop_session();
        self.picking = false;
        self.show_loupe = false;
        self.close_loupe = false;
        self.message = "已取消取色".to_string();
    }

    /// 同步后台采样结果并消费全局钩子事件；返回是否有状态变化。
    pub fn poll_session(&mut self) -> bool {
        #[cfg(windows)]
        {
            let (snap, event) = match &self.session {
                Some(session) => (session.latest_snapshot(), session.take_event()),
                None => return false,
            };
            let mut changed = false;
            if snap.is_some() && snap != self.snapshot {
                self.snapshot = snap;
                self.current = snap.map(|s| s.center());
                changed = true;
            }
            if let Some(event) = event {
                match event {
                    PickerEvent::ConfirmAtPoint(x, y) => {
                        let rgb = self
                            .snapshot
                            .filter(|s| s.cursor == (x, y))
                            .map(|s| s.center())
                            .or_else(|| sample_pixel(x, y))
                            .or(self.current);
                        if let Some(rgb) = rgb {
                            self.complete_pick(rgb);
                        } else {
                            self.stop_session();
                            self.picking = false;
                            self.close_loupe = true;
                            self.message = "读取屏幕失败".to_string();
                        }
                        return true;
                    }
                    PickerEvent::ConfirmCurrent => {
                        let rgb = cursor_position()
                            .and_then(|(x, y)| {
                                self.snapshot
                                    .filter(|s| s.cursor == (x, y))
                                    .map(|s| s.center())
                                    .or_else(|| sample_pixel(x, y))
                            })
                            .or(self.current);
                        if let Some(rgb) = rgb {
                            self.complete_pick(rgb);
                        } else {
                            self.stop_session();
                            self.picking = false;
                            self.close_loupe = true;
                            self.message = "读取屏幕失败".to_string();
                        }
                        return true;
                    }
                    PickerEvent::Cancel => {
                        self.stop_session();
                        self.picking = false;
                        self.close_loupe = true;
                        self.message = "已取消取色".to_string();
                        return true;
                    }
                }
            }
            changed
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    pub fn finish(&mut self, ui: &mut Ui<'_>, keep: bool) {
        if keep && let Some(rgb) = self.current {
            let hex = rgb.hex();
            ui.copy_text(hex.clone());
            self.history.retain(|c| *c != rgb);
            self.history.insert(0, rgb);
            self.history.truncate(12);
            self.message = format!("已复制 {hex}");
        } else {
            self.message = "已取消取色".to_string();
        }
        self.stop_session();
        self.picking = false;
        self.show_loupe = false;
        self.close_loupe = true;
        // 浮窗里的操作要交给 App::update 去换窗，先唤醒一帧。
        ui.waker().wake();
    }

    /// 取色浮窗：跟随光标绘制 9×9 放大镜，纯内存渲染零 Win32 阻塞。
    pub fn loupe_ui(&mut self, ui: &mut Ui<'_>, t: &Tokens, hwnd: Option<isize>) {
        if !self.picking {
            return;
        }
        #[cfg(windows)]
        if let Some(hwnd) = hwnd
            && self.styled_hwnd != Some(hwnd)
        {
            win::apply_dwm_rounded(hwnd);
            self.styled_hwnd = Some(hwnd);
        }
        #[cfg(not(windows))]
        let _ = hwnd;

        // 键盘事件作为钩子挂载失败时的回退。
        if ui.take_key(Key::Escape) {
            self.finish(ui, false);
            return;
        }
        if ui.take_key(Key::Enter) || ui.take_key(Key::Space) {
            self.finish(ui, true);
            return;
        }

        // 仅在无后台采样会话时使用低频重绘回退。
        #[cfg(windows)]
        let has_session = self.session.is_some();
        #[cfg(not(windows))]
        let has_session = false;
        if !has_session {
            ui.request_repaint_after(std::time::Duration::from_millis(33));
        }

        let snap = self.snapshot;
        let cursor = snap.map(|s| s.cursor).or_else(cursor_position);
        if let Some(cursor_phys) = cursor {
            let monitors: Vec<LogicalMonitor> = ui
                .monitors()
                .iter()
                .copied()
                .map(LogicalMonitor::from)
                .collect();
            #[cfg(windows)]
            let phys_mon = win::monitor_at_cursor(cursor_phys.0, cursor_phys.1);
            #[cfg(not(windows))]
            let phys_mon: Option<PhysicalRect> = None;
            let pos = if let Some(pm) = phys_mon {
                cursor_to_logical(cursor_phys, pm, &monitors)
                    .map(|(logical, mon)| loupe_position(logical, mon.bounds, (LOUPE_W, LOUPE_H)))
            } else {
                monitors
                    .iter()
                    .copied()
                    .find(|m| m.primary)
                    .or_else(|| monitors.first().copied())
                    .map(|mon| {
                        let scale = mon.scale.max(0.01);
                        let logical = (cursor_phys.0 as f32 / scale, cursor_phys.1 as f32 / scale);
                        loupe_position(logical, mon.bounds, (LOUPE_W, LOUPE_H))
                    })
            };
            if let Some((lx, ly)) = pos {
                let key = (lx.round() as i32, ly.round() as i32);
                if self.last_loupe_pos != Some(key) {
                    self.last_loupe_pos = Some(key);
                    ui.set_window_position(key.0 as f32, key.1 as f32);
                }
            }
        }

        let text = t.text;
        let muted = t.muted;
        let border = t.line;
        let center = snap.map(|s| s.center()).or(self.current);
        let grid_line = if t.dark {
            Color::hex(0xFFFFFF).alpha(0.09)
        } else {
            Color::hex(0x000000).alpha(0.08)
        };
        let border_col = if t.dark {
            t.glass_highlight
        } else {
            t.line_strong
        };

        // 不透明底板铺满四角（圆角由 Win11 DWM 裁剪），避免透明分层窗在 click_through 下的显示异常。
        t.panel(ui.column().fill().p(8).gap(6), 0.0)
            .border(1.0, border_col)
            .children(|ui| {
                ui.row().w_fill().justify_center().children(|ui| {
                    ui.canvas(Sizing::Fixed(CANVAS_SIZE), Sizing::Fixed(CANVAS_SIZE))
                        .paint(|p| {
                            let (w, h) = p.size();
                            p.rect(Rect::new(0.0, 0.0, w, h), Color::hex(0x111111));
                            let cell = w / GRID_SIZE as f32;
                            if let Some(s) = snap {
                                for gy in 0..GRID_SIZE {
                                    for gx in 0..GRID_SIZE {
                                        let rgb = s.pixels[gy * GRID_SIZE + gx];
                                        p.rect(
                                            Rect::new(
                                                gx as f32 * cell,
                                                gy as f32 * cell,
                                                cell,
                                                cell,
                                            ),
                                            rgb.color(),
                                        );
                                    }
                                }
                            }
                            for i in 1..GRID_SIZE {
                                let offset = i as f32 * cell;
                                p.rect(Rect::new(offset, 0.0, 1.0, h), grid_line);
                                p.rect(Rect::new(0.0, offset, w, 1.0), grid_line);
                            }
                            let mid = GRID_HALF as f32 * cell;
                            // 黑白双圈高对比度中心准星。
                            p.rect(
                                Rect::new(mid - 2.0, mid - 2.0, cell + 4.0, cell + 4.0),
                                Color::hex(0x000000),
                            );
                            p.rect(
                                Rect::new(mid - 1.0, mid - 1.0, cell + 2.0, cell + 2.0),
                                Color::hex(0xFFFFFF),
                            );
                            p.rect(
                                Rect::new(mid, mid, cell, cell),
                                center.map(|c| c.color()).unwrap_or(Color::hex(0x000000)),
                            );
                        });
                });
                if let Some(rgb) = center {
                    ui.row().w_fill().items_center().gap(6).children(|ui| {
                        ui.row()
                            .size(18, 18)
                            .rounded(4)
                            .bg(rgb.color())
                            .border(1, border);
                        ui.text(rgb.hex())
                            .text_size(font_px(13.0))
                            .font_weight(t.title_weight())
                            .letter_spacing(t.title_tracking())
                            .text_color(text);
                        ui.spacer();
                        if let Some((cx, cy)) = cursor {
                            ui.text(format!("{cx}, {cy}"))
                                .text_size(font_px(9.0))
                                .text_color(muted);
                        }
                    });
                    ui.text(rgb.rgb()).text_size(font_px(9.5)).text_color(muted);
                    ui.text(rgb.hsl_text())
                        .text_size(font_px(9.5))
                        .text_color(muted);
                } else {
                    ui.text("正在读取屏幕…")
                        .text_size(font_px(10.0))
                        .text_color(muted);
                }
                ui.text("左键取色 · 右键 / Esc 取消")
                    .text_size(font_px(8.5))
                    .text_color(muted);
            });
    }

    /// 插件页：屏幕取色 + 颜色格式转换两个页签。
    pub fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        if let Some(hex) = self.pending_copy.take() {
            ui.copy_text(hex);
        }
        let mut switch = None;
        ui.row().w_fill().items_center().gap(6).children(|ui| {
            if chip(ui, t, "屏幕取色", self.tab == 0) {
                switch = Some(0);
            }
            if chip(ui, t, "颜色格式转换", self.tab == 1) {
                switch = Some(1);
            }
        });
        if let Some(tab) = switch {
            self.tab = tab;
            ui.request_repaint();
        }
        if self.tab == 1 {
            let page = self
                .converter
                .get_or_insert_with(crate::plugins::converter::color::page);
            page.ui(ui, t);
            return;
        }

        let text = t.text;
        let muted = t.muted;
        let border = t.line;
        let accent = t.link;

        ui.column().w_fill().h_fill().gap(10).children(|ui| {
            ui.row().w_fill().items_center().gap(10).children(|ui| {
                if ui.button("开始取色").primary().clicked() {
                    self.start();
                    ui.request_repaint();
                    ui.waker().wake();
                }
                ui.text(
                    "开始后隐藏主窗并在光标旁显示放大镜，左键 / Enter 取色并复制，右键 / Esc 取消",
                )
                .text_size(font_px(11.0))
                .text_color(muted);
            });
            if !self.message.is_empty() {
                ui.text(&self.message)
                    .text_size(font_px(11.0))
                    .text_color(accent);
            }
            ui.text("最近取色")
                .text_size(font_px(12.0))
                .font_weight(t.title_weight())
                .letter_spacing(t.title_tracking())
                .text_color(text);
            if self.history.is_empty() {
                ui.text("还没有取过颜色")
                    .text_size(font_px(11.0))
                    .text_color(muted);
            } else {
                let history = self.history.clone();
                ui.scroll().w_fill().h_fill().children(|ui| {
                    ui.column().w_fill().gap(4).children(|ui| {
                        for rgb in history {
                            let (_, resp) = t
                                .card(
                                    ui.row().w_fill().items_center().gap(10).px(10).py(7),
                                    t.radius_md,
                                )
                                .children_with_response(|ui| {
                                    ui.row()
                                        .size(24, 24)
                                        .rounded(6)
                                        .bg(rgb.color())
                                        .border(1, border);
                                    ui.text(rgb.hex())
                                        .text_size(font_px(12.0))
                                        .font_weight(t.title_weight())
                                        .letter_spacing(t.title_tracking())
                                        .text_color(text);
                                    ui.text(rgb.rgb())
                                        .text_size(font_px(11.0))
                                        .text_color(muted);
                                    ui.text(rgb.hsl_text())
                                        .text_size(font_px(11.0))
                                        .text_color(muted);
                                    ui.spacer();
                                    ui.text("点击复制")
                                        .text_size(font_px(9.0))
                                        .text_color(muted);
                                });
                            if resp.clicked() {
                                ui.copy_text(rgb.hex());
                                self.message = format!("已复制 {}", rgb.hex());
                                ui.request_repaint();
                            }
                        }
                    });
                });
            }
        });
    }
}

/// 读取光标位置（屏幕物理像素）。
pub fn cursor_position() -> Option<(i32, i32)> {
    #[cfg(windows)]
    {
        win::cursor_position()
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// 读取屏幕上某个像素的颜色（单次 1×1 BitBlt）。
pub fn sample_pixel(x: i32, y: i32) -> Option<Rgb> {
    #[cfg(windows)]
    {
        win::sample_pixel(x, y)
    }
    #[cfg(not(windows))]
    {
        let _ = (x, y);
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_monitor(bounds: Rect, scale: f32, primary: bool) -> LogicalMonitor {
        LogicalMonitor {
            bounds,
            scale,
            primary,
        }
    }

    #[test]
    fn hex_and_rgb_formatting() {
        let c = Rgb {
            r: 0xCC,
            g: 0x45,
            b: 0x20,
        };
        assert_eq!(c.hex(), "#CC4520");
        assert_eq!(c.rgb(), "rgb(204, 69, 32)");
    }

    #[test]
    fn hsl_matches_known_values() {
        assert_eq!(Rgb { r: 255, g: 0, b: 0 }.hsl(), (0, 100, 50));
        assert_eq!(Rgb { r: 0, g: 255, b: 0 }.hsl(), (120, 100, 50));
        assert_eq!(Rgb { r: 0, g: 0, b: 255 }.hsl(), (240, 100, 50));
        assert_eq!(
            Rgb {
                r: 255,
                g: 255,
                b: 255
            }
            .hsl(),
            (0, 0, 100)
        );
        assert_eq!(Rgb { r: 0, g: 0, b: 0 }.hsl(), (0, 0, 0));
        assert_eq!(
            Rgb {
                r: 128,
                g: 128,
                b: 128
            }
            .hsl(),
            (0, 0, 50)
        );
    }

    #[test]
    fn decode_bgra_grid_parses_top_down_32bpp_pixels() {
        let mut bytes = vec![0u8; GRID_BYTES];
        // 像素 0: BGRA = (0x10, 0x20, 0x30, 0xFF) -> RGB(0x30, 0x20, 0x10)
        bytes[0..4].copy_from_slice(&[0x10, 0x20, 0x30, 0xFF]);
        // 中心像素 40: BGRA = (0xAA, 0xBB, 0xCC, 0x00) -> RGB(0xCC, 0xBB, 0xAA)
        let center_off = 40 * 4;
        bytes[center_off..center_off + 4].copy_from_slice(&[0xAA, 0xBB, 0xCC, 0x00]);
        let pixels = decode_bgra_grid(&bytes).expect("应成功解码 9x9 BGRA");
        assert_eq!(
            pixels[0],
            Rgb {
                r: 0x30,
                g: 0x20,
                b: 0x10
            }
        );
        let snap = SampleSnapshot {
            cursor: (100, 200),
            pixels,
        };
        assert_eq!(
            snap.center(),
            Rgb {
                r: 0xCC,
                g: 0xBB,
                b: 0xAA
            }
        );
        assert!(decode_bgra_grid(&bytes[..GRID_BYTES - 1]).is_none());
    }

    #[test]
    fn cursor_to_logical_handles_high_dpi_and_multi_monitor() {
        // 单屏 150% 缩放（物理 2880x1620，逻辑 1920x1080）
        let m150 = [test_monitor(Rect::new(0.0, 0.0, 1920.0, 1080.0), 1.5, true)];
        let pm150 = PhysicalRect {
            left: 0,
            top: 0,
            right: 2880,
            bottom: 1620,
            primary: true,
        };
        let ((lx, ly), mon) = cursor_to_logical((1500, 900), pm150, &m150).unwrap();
        assert_eq!((lx, ly), (1000.0, 600.0));
        assert!(mon.primary);

        // 单屏 200% 缩放
        let m200 = [test_monitor(Rect::new(0.0, 0.0, 1920.0, 1080.0), 2.0, true)];
        let pm200 = PhysicalRect {
            left: 0,
            top: 0,
            right: 3840,
            bottom: 2160,
            primary: true,
        };
        let ((lx2, ly2), _) = cursor_to_logical((3840, 2160), pm200, &m200).unwrap();
        assert_eq!((lx2, ly2), (1920.0, 1080.0));

        // 混合 DPI 双屏：左侧副屏 100%（负物理坐标），右侧主屏 150%
        let dual = [
            test_monitor(Rect::new(-1920.0, 0.0, 1920.0, 1080.0), 1.0, false),
            test_monitor(Rect::new(0.0, 0.0, 1920.0, 1080.0), 1.5, true),
        ];
        let pm_left = PhysicalRect {
            left: -1920,
            top: 0,
            right: 0,
            bottom: 1080,
            primary: false,
        };
        let ((lx_l, ly_l), chosen) = cursor_to_logical((-960, 540), pm_left, &dual).unwrap();
        assert_eq!((lx_l, ly_l), (-960.0, 540.0));
        assert!(!chosen.primary);

        let ((lx_r, ly_r), chosen_r) = cursor_to_logical((300, 150), pm150, &dual).unwrap();
        assert_eq!((lx_r, ly_r), (200.0, 100.0));
        assert!(chosen_r.primary);

        // 两块同尺寸副屏消歧：按距离最近选择。
        let two_same = [
            test_monitor(Rect::new(-1920.0, 0.0, 1920.0, 1080.0), 1.0, false),
            test_monitor(Rect::new(1920.0, 0.0, 1920.0, 1080.0), 1.0, false),
        ];
        let pm_right = PhysicalRect {
            left: 1920,
            top: 0,
            right: 3840,
            bottom: 1080,
            primary: false,
        };
        let ((rx, ry), rmon) = cursor_to_logical((2000, 100), pm_right, &two_same).unwrap();
        assert_eq!((rx, ry), (2000.0, 100.0));
        assert_eq!(rmon.bounds.x, 1920.0);

        assert!(cursor_to_logical((0, 0), pm150, &[]).is_none());
    }

    #[test]
    fn loupe_position_flips_near_screen_edges_and_stays_in_bounds() {
        let bounds = Rect::new(0.0, 0.0, 1280.0, 720.0);
        let size = (LOUPE_W, LOUPE_H);
        assert_eq!(loupe_position((200.0, 150.0), bounds, size), (222.0, 172.0));
        assert_eq!(
            loupe_position((1270.0, 710.0), bounds, size),
            (
                1270.0 - LOUPE_OFFSET - LOUPE_W,
                710.0 - LOUPE_OFFSET - LOUPE_H
            )
        );
        let neg_bounds = Rect::new(-1920.0, 0.0, 1920.0, 1080.0);
        let (x, y) = loupe_position((-1915.0, 1075.0), neg_bounds, size);
        assert!(x >= -1920.0 + LOUPE_MARGIN && x + LOUPE_W <= -LOUPE_MARGIN);
        assert!(y >= LOUPE_MARGIN && y + LOUPE_H <= 1080.0 - LOUPE_MARGIN);
        // 极小屏幕不应 panic。
        let tiny = Rect::new(0.0, 0.0, 100.0, 100.0);
        let (tx, ty) = loupe_position((50.0, 50.0), tiny, size);
        assert_eq!((tx, ty), (LOUPE_MARGIN, LOUPE_MARGIN));
    }

    #[test]
    fn color_state_transitions_and_history_dedup() {
        let mut state = ColorState::new();
        state.start();
        assert!(state.picking);
        assert!(state.show_loupe);
        assert!(!state.close_loupe);

        for i in 0..14u8 {
            state.record_pick(Rgb { r: i, g: i, b: i });
        }
        assert!(!state.picking);
        assert!(state.close_loupe);
        assert_eq!(state.history.len(), 12);
        assert_eq!(
            state.history[0],
            Rgb {
                r: 13,
                g: 13,
                b: 13
            }
        );

        // 重复颜色应置顶且不增加长度。
        state.record_pick(Rgb { r: 5, g: 5, b: 5 });
        assert_eq!(state.history.len(), 12);
        assert_eq!(state.history[0], Rgb { r: 5, g: 5, b: 5 });

        state.start();
        state.cancel_external();
        assert!(!state.picking);
        assert!(!state.show_loupe);
        assert!(!state.close_loupe);
        assert_eq!(state.message, "已取消取色");
    }

    #[cfg(windows)]
    #[test]
    fn sample_grid_and_pixel_work_via_bitblt() {
        let mut sampler = win::GridSampler::new().expect("应能创建 GridSampler");
        let snap = sampler.sample_grid(0, 0).expect("9x9 BitBlt 采样应成功");
        assert_eq!(snap.cursor, (0, 0));
        let _px = sample_pixel(0, 0).expect("1x1 BitBlt 采样应成功");
    }

    #[cfg(windows)]
    #[test]
    fn initial_loupe_position_is_finite_and_valid() {
        let (x, y) = win::initial_loupe_position().expect("应能计算放大镜初始位置");
        assert!(
            x.is_finite() && y.is_finite(),
            "初始坐标必须有限: ({x}, {y})"
        );
    }

    #[test]
    fn loupe_ui_renders_visible_pixels_offscreen() {
        struct LoupeHarness {
            color: ColorState,
            tokens: Tokens,
        }

        impl cpui::App for LoupeHarness {
            fn ui(&mut self, ui: &mut Ui<'_>) {
                self.color.loupe_ui(ui, &self.tokens, None);
            }
        }

        let target_rgb = Rgb {
            r: 0xCC,
            g: 0x45,
            b: 0x20,
        };
        let mut color = ColorState::new();
        color.picking = true;
        color.snapshot = Some(SampleSnapshot {
            cursor: (200, 200),
            pixels: [target_rgb; GRID_PIXELS],
        });
        color.current = Some(target_rgb);

        let tokens = crate::theme::at(crate::theme::DEFAULT_THEME).tokens;
        let mut target = cpui::Offscreen::new(LOUPE_W, LOUPE_H, 1.0).unwrap();
        let mut ctx = cpui::Context::new(tokens.cpui());
        let mut app = LoupeHarness { color, tokens };
        let output = ctx.frame(&mut target, &mut app);
        assert!(output.drawn, "放大镜首帧应实际绘制内容");

        let snap = target.snapshot();
        let matched = snap
            .pixels
            .iter()
            .filter(|&&argb| {
                let r = ((argb >> 16) & 0xFF) as u8;
                let g = ((argb >> 8) & 0xFF) as u8;
                let b = (argb & 0xFF) as u8;
                (r, g, b) == (target_rgb.r, target_rgb.g, target_rgb.b)
            })
            .count();
        assert!(
            matched > 100,
            "离屏渲染结果应包含足够多的目标采样像素，实际匹配数量: {matched}"
        );
    }
}
