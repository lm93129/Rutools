//! 窗口枚举与激活、前台窗口探测、光标位置以及进程管理与内存统计。

use std::cell::{Cell, RefCell};
use std::path::PathBuf;
use std::rc::Rc;

use super::Hwnd;

const SW_RESTORE: i32 = 9;
const GWL_STYLE: i32 = -16;
const GWL_EXSTYLE: i32 = -20;
const WS_EX_TOOLWINDOW: i32 = 0x0000_0080;
const WS_MAXIMIZEBOX: u32 = 0x0001_0000;
const PROCESS_TERMINATE: u32 = 0x0001;
const WM_STYLECHANGING: u32 = 0x007C;
const WM_NCDESTROY: u32 = 0x0082;
const WM_SYSKEYDOWN: u32 = 0x0104;
const WM_SYSCHAR: u32 = 0x0106;
const WM_SYSCOMMAND: u32 = 0x0112;
const SC_MAXIMIZE: usize = 0xF030;
const SC_KEYMENU: usize = 0xF100;
const VK_SHIFT: i32 = 0x10;
const VK_CONTROL: i32 = 0x11;
const VK_MENU: i32 = 0x12;
const VK_SPACE: usize = 0x20;
const VK_LWIN: i32 = 0x5B;
const VK_RWIN: i32 = 0x5C;
/// 区分本模块安装的子过程，与 cpui 使用的子类 id 错开。
const ALT_SPACE_SUBCLASS_ID: usize = 0x7275_746B;
const LAYERED_MAXIMIZE_GUARD_SUBCLASS_ID: usize = 0x7275_746D;

#[repr(C)]
struct StyleStruct {
    style_old: u32,
    style_new: u32,
}

type SubclassProc = unsafe extern "system" fn(Hwnd, u32, usize, isize, usize, usize) -> isize;

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetForegroundWindow() -> Hwnd;
    fn SetForegroundWindow(hwnd: Hwnd) -> i32;
    fn ShowWindow(hwnd: Hwnd, cmd: i32) -> i32;
    fn IsWindowVisible(hwnd: Hwnd) -> i32;
    fn IsIconic(hwnd: Hwnd) -> i32;
    fn GetWindowTextW(hwnd: Hwnd, buf: *mut u16, max: i32) -> i32;
    fn GetWindowTextLengthW(hwnd: Hwnd) -> i32;
    fn GetClassNameW(hwnd: Hwnd, buf: *mut u16, max: i32) -> i32;
    fn GetWindowThreadProcessId(hwnd: Hwnd, pid: *mut u32) -> u32;
    fn GetWindowLongW(hwnd: Hwnd, index: i32) -> i32;
    fn SetWindowLongW(hwnd: Hwnd, index: i32, new_long: i32) -> i32;
    fn GetCurrentThreadId() -> u32;
    fn AttachThreadInput(id_attach: u32, id_attach_to: u32, attach: i32) -> i32;
    fn EnumWindows(callback: extern "system" fn(Hwnd, isize) -> i32, lparam: isize) -> i32;
    fn GetCursorPos(point: *mut Point) -> i32;
    fn GetKeyState(vk: i32) -> i16;
}

// 不使用 GetWindowSubclass：它仅由 comctl32 v6 导出，会引入 manifest 强依赖。
#[link(name = "comctl32")]
unsafe extern "system" {
    fn SetWindowSubclass(
        hwnd: Hwnd,
        pfn_subclass: Option<SubclassProc>,
        uid_subclass: usize,
        ref_data: usize,
    ) -> i32;
    fn RemoveWindowSubclass(
        hwnd: Hwnd,
        pfn_subclass: Option<SubclassProc>,
        uid_subclass: usize,
    ) -> i32;
    fn DefSubclassProc(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> isize;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Hwnd;
    fn CloseHandle(handle: Hwnd) -> i32;
    fn TerminateProcess(handle: Hwnd, code: u32) -> i32;
    fn GetCurrentProcess() -> Hwnd;
    fn K32GetProcessMemoryInfo(handle: Hwnd, counters: *mut core::ffi::c_void, cb: u32) -> i32;
    fn K32EmptyWorkingSet(handle: Hwnd) -> i32;
}

/// 当前前台窗口句柄；没有则返回 `None`。
pub fn foreground_window() -> Option<Hwnd> {
    // SAFETY: 无参数调用，系统返回当前前台窗口或 0。
    let hwnd = unsafe { GetForegroundWindow() };
    (hwnd != 0).then_some(hwnd)
}

/// 读取一个顶层窗口的类名（例如资源管理器是 CabinetWClass）。
pub fn window_class_name(hwnd: Hwnd) -> Option<String> {
    let mut buf = [0u16; 256];
    // SAFETY: buf 长度固定为 256，GetClassNameW 最多写入 buf.len() 个宽字符。
    let len = unsafe { GetClassNameW(hwnd, buf.as_mut_ptr(), buf.len() as i32) };
    if len <= 0 {
        return None;
    }
    Some(String::from_utf16_lossy(&buf[..len as usize]))
}

/// 当前前台若是资源管理器，通过 Shell.Application 取它正在显示的目录。
/// PowerShell 只在这个低成本的上下文探测里按需启动一次。
pub fn explorer_folder_for_window(hwnd: Hwnd) -> Option<PathBuf> {
    let class = window_class_name(hwnd)?;
    if class != "CabinetWClass" && class != "ExploreWClass" {
        return None;
    }
    use std::os::windows::process::CommandExt;
    let script = format!(
        "[Console]::OutputEncoding=[Text.Encoding]::UTF8; $s=New-Object -ComObject Shell.Application; foreach($w in @($s.Windows())){{ if($w.HWND -eq {hwnd}){{ $p=$w.Document.Folder.Self.Path; if(-not $p){{ try{{ $u=$w.LocationURL; if($u -like 'file:///*'){{ $p=[uri]::UnescapeDataString(([uri]$u).LocalPath) }} }}catch{{}} }}; if($p){{ Write-Output $p; break }} }} }}"
    );
    let output = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-STA", "-Command", &script])
        .creation_flags(0x0800_0000)
        .output()
        .ok()?;
    if !output.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let path = text.trim().trim_start_matches('\u{feff}').trim();
    if path.is_empty() {
        return None;
    }
    let path = PathBuf::from(path);
    path.is_dir().then_some(path)
}

/// 把窗口带到前台；被前台锁挡住时短暂挂到目标线程的输入队列上重试。
pub fn activate_window(hwnd: Hwnd) {
    if hwnd == 0 {
        return;
    }
    // SAFETY: hwnd 由调用方提供（来自前台窗口或 EnumWindows），ShowWindow/SetForegroundWindow
    // 对已销毁的句柄只会返回失败，不会造成内存问题。
    unsafe {
        if IsIconic(hwnd) != 0 {
            ShowWindow(hwnd, SW_RESTORE);
        }
        if SetForegroundWindow(hwnd) != 0 {
            return;
        }
        let mut pid = 0u32;
        let target_thread = GetWindowThreadProcessId(hwnd, &mut pid);
        let current_thread = GetCurrentThreadId();
        if target_thread != 0 && target_thread != current_thread {
            AttachThreadInput(current_thread, target_thread, 1);
            SetForegroundWindow(hwnd);
            AttachThreadInput(current_thread, target_thread, 0);
        }
    }
}

/// 一个可见的顶层窗口。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WindowInfo {
    pub hwnd: Hwnd,
    pub pid: u32,
    pub title: String,
}

struct WindowCollector {
    out: Vec<WindowInfo>,
    own_pid: u32,
}

extern "system" fn collect_window(hwnd: Hwnd, lparam: isize) -> i32 {
    // SAFETY: lparam 是 collect_windows 传入的 &mut WindowCollector，存活到 EnumWindows 返回。
    let collector = unsafe { &mut *(lparam as *mut WindowCollector) };
    // SAFETY: 都是无副作用的查询调用；hwnd 由系统提供。
    unsafe {
        if IsWindowVisible(hwnd) == 0 {
            return 1;
        }
        let style = GetWindowLongW(hwnd, GWL_EXSTYLE);
        if style & WS_EX_TOOLWINDOW != 0 {
            return 1;
        }
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return 1;
        }
        let mut buf = vec![0u16; len as usize + 1];
        let copied = GetWindowTextW(hwnd, buf.as_mut_ptr(), buf.len() as i32);
        if copied <= 0 {
            return 1;
        }
        let mut pid = 0u32;
        GetWindowThreadProcessId(hwnd, &mut pid);
        if pid == collector.own_pid {
            return 1;
        }
        let title = String::from_utf16_lossy(&buf[..copied as usize]);
        if title.trim().is_empty() {
            return 1;
        }
        collector.out.push(WindowInfo { hwnd, pid, title });
    }
    1
}

/// 枚举当前可见的顶层窗口（Alt+Tab 的替代数据源）。
pub fn list_windows() -> Vec<WindowInfo> {
    let own_pid = std::process::id();
    let mut collector = WindowCollector {
        out: Vec::new(),
        own_pid,
    };
    // SAFETY: collector 在调用期间独占可变借用；EnumWindows 只回调上面的函数。
    unsafe {
        EnumWindows(collect_window, (&raw mut collector) as isize);
    }
    collector.out
}

/// 结束一个进程；权限不足时返回 `false`。
pub fn kill_process(pid: u32) -> bool {
    // SAFETY: 句柄在函数末尾关闭；TerminateProcess 对无效 pid 只返回失败。
    unsafe {
        let handle = OpenProcess(PROCESS_TERMINATE, 0, pid);
        if handle == 0 {
            return false;
        }
        let ok = TerminateProcess(handle, 1);
        CloseHandle(handle);
        ok != 0
    }
}

/// PROCESS_MEMORY_COUNTERS（x64 布局）。
#[repr(C)]
struct MemoryCounters {
    cb: u32,
    page_faults: u32,
    peak_working_set: usize,
    working_set: usize,
    quota_peak_paged: usize,
    quota_paged: usize,
    quota_peak_nonpaged: usize,
    quota_nonpaged: usize,
    pagefile: usize,
    peak_pagefile: usize,
}

fn process_memory() -> Option<MemoryCounters> {
    let mut counters = MemoryCounters {
        cb: std::mem::size_of::<MemoryCounters>() as u32,
        page_faults: 0,
        peak_working_set: 0,
        working_set: 0,
        quota_peak_paged: 0,
        quota_paged: 0,
        quota_peak_nonpaged: 0,
        quota_nonpaged: 0,
        pagefile: 0,
        peak_pagefile: 0,
    };
    // SAFETY: 传的是本地结构体指针与它的大小；进程句柄是当前进程的伪句柄。
    unsafe {
        let handle = GetCurrentProcess();
        if K32GetProcessMemoryInfo(handle, (&raw mut counters).cast(), counters.cb) == 0 {
            return None;
        }
    }
    Some(counters)
}

/// 当前进程的工作集（MB），用于页脚展示。
pub fn working_set_mb() -> f32 {
    process_memory()
        .map(|counters| counters.working_set as f32 / (1024.0 * 1024.0))
        .unwrap_or(0.0)
}

/// 当前进程的私有提交（MB）。
pub fn private_mb() -> f32 {
    process_memory()
        .map(|counters| counters.pagefile as f32 / (1024.0 * 1024.0))
        .unwrap_or(0.0)
}

/// 让系统回收本进程的工作集页（只影响工作集，不改变私有提交）。
///
/// 用于外壳枚举这类「用一下就释放」的瞬时峰值。
pub fn trim_working_set() {
    // SAFETY: 传当前进程伪句柄；失败不影响功能。
    unsafe {
        K32EmptyWorkingSet(GetCurrentProcess());
    }
}

/// 光标位置（物理像素）。
pub fn cursor_pos() -> Option<Point> {
    let mut point = Point::default();
    // SAFETY: point 是本地结构，API 只写它。
    let ok = unsafe { GetCursorPos(&mut point) };
    (ok != 0).then_some(point)
}

#[derive(Default)]
struct AltSpaceCapture {
    hwnd: Hwnd,
    pending: bool,
    on_capture: Option<Rc<dyn Fn()>>,
}

thread_local! {
    /// 单线程 UI 窗口的 Alt+Space 录制状态；用 thread_local 管理避免裸指针堆分配。
    static ALT_SPACE_CAPTURE: RefCell<AltSpaceCapture> = RefCell::new(AltSpaceCapture::default());
    /// 已挂载透明可缩放窗口防原生最大化子类的句柄。
    static LAYERED_GUARD_HWND: Cell<Hwnd> = const { Cell::new(0) };
}

fn strip_maximize_box_style(style: u32) -> u32 {
    style & !WS_MAXIMIZEBOX
}

fn is_sc_maximize(wparam: usize) -> bool {
    (wparam & 0xFFF0) == SC_MAXIMIZE
}

unsafe extern "system" fn layered_maximize_guard_subclass(
    hwnd: Hwnd,
    msg: u32,
    wparam: usize,
    lparam: isize,
    _uid: usize,
    _ref_data: usize,
) -> isize {
    if msg == WM_NCDESTROY {
        // SAFETY: 窗口销毁前卸载本子过程，并清理匹配的句柄记录。
        unsafe {
            RemoveWindowSubclass(
                hwnd,
                Some(layered_maximize_guard_subclass),
                LAYERED_MAXIMIZE_GUARD_SUBCLASS_ID,
            );
        }
        LAYERED_GUARD_HWND.with(|cell| {
            if cell.get() == hwnd {
                cell.set(0);
            }
        });
        // SAFETY: 将 WM_NCDESTROY 继续沿子类链向下传递。
        return unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    }

    if msg == WM_STYLECHANGING && wparam == GWL_STYLE as usize && lparam != 0 {
        // SAFETY: Windows 在 WM_STYLECHANGING 中保证 lparam 指向有效的 STYLESTRUCT。
        let styles = unsafe { &mut *(lparam as *mut StyleStruct) };
        styles.style_new = strip_maximize_box_style(styles.style_new);
        // SAFETY: 继续交给下一层窗口过程处理其余样式变更。
        return unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    }

    if msg == WM_SYSCOMMAND && is_sc_maximize(wparam) {
        // 阻止 Aero Snap / Win+Up / 系统菜单触发原生 SW_MAXIMIZE 导致分层窗口白屏。
        return 0;
    }

    // SAFETY: 其余消息原样交给下一层窗口过程处理。
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

/// 为透明可缩放的 `WS_EX_LAYERED` 窗口安装防原生最大化守卫：
/// 保留 `WS_SIZEBOX` 边框缩放能力，同时剥离 `WS_MAXIMIZEBOX` 并拦截 `SC_MAXIMIZE`。
pub fn guard_layered_resizable_window(hwnd: Hwnd) {
    if hwnd == 0 {
        return;
    }
    let old_hwnd = LAYERED_GUARD_HWND.with(Cell::get);
    if old_hwnd == hwnd {
        return;
    }
    if old_hwnd != 0 {
        // SAFETY: 卸载此前绑定在其他窗口句柄上的本子过程。
        unsafe {
            RemoveWindowSubclass(
                old_hwnd,
                Some(layered_maximize_guard_subclass),
                LAYERED_MAXIMIZE_GUARD_SUBCLASS_ID,
            );
        }
        LAYERED_GUARD_HWND.with(|cell| cell.set(0));
    }
    // SAFETY: hwnd 是当前 UI 线程的存活窗口，仅移除 WS_MAXIMIZEBOX，保留缩放样式。
    let style = unsafe { GetWindowLongW(hwnd, GWL_STYLE) } as u32;
    let stripped = strip_maximize_box_style(style);
    if stripped != style {
        // SAFETY: 同上，将移除 WS_MAXIMIZEBOX 后的样式写回当前存活窗口。
        unsafe {
            SetWindowLongW(hwnd, GWL_STYLE, stripped as i32);
        }
    }
    // SAFETY: hwnd 是当前 UI 线程正在运行的窗口；ref_data 为 0，不传递裸指针。
    let ok = unsafe {
        SetWindowSubclass(
            hwnd,
            Some(layered_maximize_guard_subclass),
            LAYERED_MAXIMIZE_GUARD_SUBCLASS_ID,
            0,
        )
    };
    if ok != 0 {
        LAYERED_GUARD_HWND.with(|cell| cell.set(hwnd));
    }
}

fn is_alt_only_mods(alt: bool, ctrl: bool, shift: bool, win: bool) -> bool {
    alt && !ctrl && !shift && !win
}

fn is_key_repeat(lparam: isize) -> bool {
    (lparam & (1 << 30)) != 0
}

fn is_alt_context(lparam: isize) -> bool {
    (lparam & (1 << 29)) != 0
}

fn key_down(vk: i32) -> bool {
    // SAFETY: GetKeyState 无指针参数，仅读取调用线程的消息队列按键状态。
    (unsafe { GetKeyState(vk) } as u16 & 0x8000) != 0
}

unsafe extern "system" fn alt_space_subclass(
    hwnd: Hwnd,
    msg: u32,
    wparam: usize,
    lparam: isize,
    _uid: usize,
    _ref_data: usize,
) -> isize {
    if msg == WM_NCDESTROY {
        // SAFETY: 窗口销毁前卸载本子过程，随后清理匹配句柄的线程局部状态。
        unsafe {
            RemoveWindowSubclass(hwnd, Some(alt_space_subclass), ALT_SPACE_SUBCLASS_ID);
        }
        ALT_SPACE_CAPTURE.with(|cell| {
            let mut state = cell.borrow_mut();
            if state.hwnd == hwnd {
                state.hwnd = 0;
                state.pending = false;
                state.on_capture = None;
            }
        });
        // SAFETY: 将 WM_NCDESTROY 继续沿子类链向下传递。
        return unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    }

    if msg == WM_SYSKEYDOWN
        && wparam == VK_SPACE
        && is_alt_only_mods(
            is_alt_context(lparam) || key_down(VK_MENU),
            key_down(VK_CONTROL),
            key_down(VK_SHIFT),
            key_down(VK_LWIN) || key_down(VK_RWIN),
        )
    {
        if !is_key_repeat(lparam) {
            let callback = ALT_SPACE_CAPTURE.with(|cell| {
                let mut state = cell.borrow_mut();
                state.pending = true;
                state.on_capture.clone()
            });
            // 在释放 RefCell 借用后再触发回调，避免重入引发 BorrowMutError。
            if let Some(on_capture) = callback {
                on_capture();
            }
        }
        // 吞掉纯 Alt+Space（含按住重复），阻止 winit/cpui 弹出系统窗口菜单。
        return 0;
    }

    if msg == WM_SYSCHAR && wparam == VK_SPACE {
        return 0;
    }

    if msg == WM_SYSCOMMAND && (wparam & 0xFFF0) == SC_KEYMENU && lparam == VK_SPACE as isize {
        return 0;
    }

    // SAFETY: 其余消息原样交给下一层窗口过程处理。
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

/// 在录制快捷键期间挂载窗口子类，拦截被 cpui/winit 吞掉的纯 Alt+Space。
pub fn begin_alt_space_capture(hwnd: Hwnd, on_capture: impl Fn() + 'static) {
    if hwnd == 0 {
        return;
    }
    let old_hwnd = ALT_SPACE_CAPTURE.with(|cell| {
        let mut state = cell.borrow_mut();
        let prev = state.hwnd;
        state.pending = false;
        state.on_capture = Some(Rc::new(on_capture));
        prev
    });
    if old_hwnd != 0 && old_hwnd != hwnd {
        // SAFETY: 卸载此前绑定在其他窗口句柄上的本子过程。
        unsafe {
            RemoveWindowSubclass(old_hwnd, Some(alt_space_subclass), ALT_SPACE_SUBCLASS_ID);
        }
    }
    if old_hwnd != hwnd {
        // SAFETY: hwnd 是当前 UI 线程正在运行的窗口；ref_data 为 0，不传递裸指针。
        let ok =
            unsafe { SetWindowSubclass(hwnd, Some(alt_space_subclass), ALT_SPACE_SUBCLASS_ID, 0) };
        ALT_SPACE_CAPTURE.with(|cell| {
            let mut state = cell.borrow_mut();
            state.hwnd = if ok != 0 { hwnd } else { 0 };
        });
    }
}

/// 结束录制并卸载 Alt+Space 拦截子类。
pub fn end_alt_space_capture() {
    let hwnd = ALT_SPACE_CAPTURE.with(|cell| {
        let mut state = cell.borrow_mut();
        state.pending = false;
        state.on_capture = None;
        std::mem::take(&mut state.hwnd)
    });
    if hwnd != 0 {
        // SAFETY: 卸载本线程此前成功安装的同 id 子过程。
        unsafe {
            RemoveWindowSubclass(hwnd, Some(alt_space_subclass), ALT_SPACE_SUBCLASS_ID);
        }
    }
}

/// 读取并清除一次录制期间捕获到的纯 Alt+Space 事件。
pub fn take_captured_alt_space() -> bool {
    ALT_SPACE_CAPTURE.with(|cell| {
        let mut state = cell.borrow_mut();
        std::mem::take(&mut state.pending)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn alt_only_mods_rejects_extra_modifiers() {
        assert!(is_alt_only_mods(true, false, false, false));
        assert!(!is_alt_only_mods(false, false, false, false));
        assert!(!is_alt_only_mods(true, true, false, false));
        assert!(!is_alt_only_mods(true, false, true, false));
        assert!(!is_alt_only_mods(true, false, false, true));
    }

    #[test]
    fn lparam_flags_detect_repeat_and_alt_context() {
        assert!(!is_key_repeat(0));
        assert!(is_key_repeat(1 << 30));
        assert!(!is_alt_context(0));
        assert!(is_alt_context(1 << 29));
        assert!(is_key_repeat((1 << 30) | (1 << 29)));
        assert!(is_alt_context((1 << 30) | (1 << 29)));
    }

    #[test]
    fn captured_alt_space_starts_empty() {
        end_alt_space_capture();
        assert!(!take_captured_alt_space());
    }

    #[test]
    fn strip_maximize_box_preserves_resize_style() {
        const WS_SIZEBOX: u32 = 0x0004_0000;
        const WS_MINIMIZEBOX: u32 = 0x0002_0000;
        let style = WS_SIZEBOX | WS_MAXIMIZEBOX | WS_MINIMIZEBOX;
        assert_eq!(strip_maximize_box_style(style), WS_SIZEBOX | WS_MINIMIZEBOX);
        assert_eq!(strip_maximize_box_style(WS_SIZEBOX), WS_SIZEBOX);
    }

    #[test]
    fn is_sc_maximize_masks_low_four_bits() {
        assert!(is_sc_maximize(SC_MAXIMIZE));
        assert!(is_sc_maximize(SC_MAXIMIZE | 0x0002));
        assert!(is_sc_maximize(SC_MAXIMIZE | 0x000F));
        assert!(!is_sc_maximize(SC_KEYMENU));
        assert!(!is_sc_maximize(0xF020));
    }
}
