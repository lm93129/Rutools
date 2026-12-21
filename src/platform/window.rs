//! 窗口枚举与激活、前台窗口探测、光标位置以及进程管理与内存统计。

use std::path::PathBuf;

use super::Hwnd;

const SW_RESTORE: i32 = 9;
const GWL_EXSTYLE: i32 = -20;
const WS_EX_TOOLWINDOW: i32 = 0x0000_0080;
const PROCESS_TERMINATE: u32 = 0x0001;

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
    fn GetCurrentThreadId() -> u32;
    fn AttachThreadInput(id_attach: u32, id_attach_to: u32, attach: i32) -> i32;
    fn EnumWindows(callback: extern "system" fn(Hwnd, isize) -> i32, lparam: isize) -> i32;
    fn GetCursorPos(point: *mut Point) -> i32;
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
