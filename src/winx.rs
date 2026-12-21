//! Win32 基础能力：前台窗口、Shell 启动、窗口枚举、进程结束、剪贴板与注册表。
//!
//! 与 `fullscreen.rs`、`main.rs` 里已有的 FFI 一样，直接用系统 DLL 的导出函数，
//! 不引入额外的 windows crate。所有指针参数都在调用点说明来源与生命周期。

use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;

type Hwnd = isize;

#[repr(C)]
struct ShellExecuteInfoW {
    cb_size: u32,
    f_mask: u32,
    hwnd: Hwnd,
    lp_verb: *const u16,
    lp_file: *const u16,
    lp_parameters: *const u16,
    lp_directory: *const u16,
    n_show: i32,
    h_inst_app: Hwnd,
    lp_id_list: *mut core::ffi::c_void,
    lp_class: *const u16,
    h_key_class: Hwnd,
    dw_hot_key: u32,
    h_icon: Hwnd,
    h_process: Hwnd,
}

/// CF_HDROP 的 DROPFILES 头（20 字节，随后是宽字符路径列表）。
#[repr(C)]
struct DropFilesW {
    p_files: u32,
    pt_x: i32,
    pt_y: i32,
    f_nc: i32,
    f_wide: i32,
}

/// shell32 的 SHFileOperationW 结构，用于把文件移入回收站（FOF_ALLOWUNDO）。
/// Win32 SDK 在 32 位目标上按 1 字节对齐，64 位目标为自然对齐。
#[cfg_attr(target_pointer_width = "32", repr(C, packed(1)))]
#[cfg_attr(not(target_pointer_width = "32"), repr(C))]
struct ShFileOperationW {
    hwnd: Hwnd,
    w_func: u32,
    p_from: *const u16,
    p_to: *const u16,
    flags: u16,
    any_operations_aborted: i32,
    name_mappings: *mut core::ffi::c_void,
    progress_title: *const u16,
}

const SEE_MASK_FLAG_NO_UI: u32 = 0x0000_0400;
const SW_SHOWNORMAL: i32 = 1;
const SW_RESTORE: i32 = 9;
const GWL_EXSTYLE: i32 = -20;
const WS_EX_TOOLWINDOW: i32 = 0x0000_0080;
const PROCESS_TERMINATE: u32 = 0x0001;
const CF_UNICODETEXT: u32 = 13;
const GMEM_MOVEABLE: u32 = 0x0002;
const KEYEVENTF_KEYUP: u32 = 0x0002;
const VK_CONTROL: u8 = 0x11;
const VK_C: u8 = 0x43;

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
    fn OpenClipboard(hwnd: Hwnd) -> i32;
    fn CloseClipboard() -> i32;
    fn EmptyClipboard() -> i32;
    fn GetClipboardData(format: u32) -> Hwnd;
    fn SetClipboardData(format: u32, data: Hwnd) -> Hwnd;
    fn IsClipboardFormatAvailable(format: u32) -> i32;
    fn GetClipboardSequenceNumber() -> u32;
    fn keybd_event(vk: u8, scan: u8, flags: u32, extra: usize);
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
pub struct Point {
    pub x: i32,
    pub y: i32,
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn ShellExecuteExW(info: *mut ShellExecuteInfoW) -> i32;
    fn DragQueryFileW(hdrop: Hwnd, index: u32, buf: *mut u16, len: u32) -> u32;
    fn SHFileOperationW(info: *mut ShFileOperationW) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn OpenProcess(access: u32, inherit: i32, pid: u32) -> Hwnd;
    fn CloseHandle(handle: Hwnd) -> i32;
    fn TerminateProcess(handle: Hwnd, code: u32) -> i32;
    fn GetCurrentProcess() -> Hwnd;
    fn K32GetProcessMemoryInfo(handle: Hwnd, counters: *mut core::ffi::c_void, cb: u32) -> i32;
    fn K32EmptyWorkingSet(handle: Hwnd) -> i32;
    fn GetLastError() -> u32;
    fn Sleep(ms: u32);
    fn GlobalAlloc(flags: u32, bytes: usize) -> *mut core::ffi::c_void;
    fn GlobalFree(ptr: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
    fn GlobalLock(ptr: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
    fn GlobalUnlock(ptr: *mut core::ffi::c_void) -> i32;
    fn GlobalSize(ptr: *mut core::ffi::c_void) -> usize;
}

#[link(name = "advapi32")]
unsafe extern "system" {
    fn RegOpenKeyExW(key: Hwnd, sub: *const u16, options: u32, access: u32, out: *mut Hwnd) -> i32;
    fn RegEnumKeyExW(
        key: Hwnd,
        index: u32,
        name: *mut u16,
        name_len: *mut u32,
        reserved: *mut u32,
        class: *mut u16,
        class_len: *mut u32,
        last_write: *mut u64,
    ) -> i32;
    fn RegQueryValueExW(
        key: Hwnd,
        name: *const u16,
        reserved: *mut u32,
        kind: *mut u32,
        data: *mut u8,
        data_len: *mut u32,
    ) -> i32;
    fn RegCloseKey(key: Hwnd) -> i32;
}

const HKEY_CURRENT_USER: Hwnd = 0x8000_0001u32 as Hwnd;
const HKEY_LOCAL_MACHINE: Hwnd = 0x8000_0002u32 as Hwnd;
const KEY_READ: u32 = 0x2_0019;

fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain(std::iter::once(0)).collect()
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

/// 剪贴板里第一个目录路径（资源管理器复制的文件/文件夹列表）。
pub fn clipboard_directory() -> Option<PathBuf> {
    clipboard_files().into_iter().find(|path| path.is_dir())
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

/// 用 ShellExecuteEx 打开一个路径、快捷方式或 `shell:` 解析名。
///
/// `runas` 为真时走 UAC 提权（会弹系统确认框）。
pub fn shell_execute(target: &OsStr, args: Option<&OsStr>, runas: bool) -> bool {
    let file = wide(target);
    let verb = wide(if runas {
        OsStr::new("runas")
    } else {
        OsStr::new("open")
    });
    let params = args.map(wide);
    let mut info = ShellExecuteInfoW {
        cb_size: std::mem::size_of::<ShellExecuteInfoW>() as u32,
        f_mask: SEE_MASK_FLAG_NO_UI,
        hwnd: 0,
        lp_verb: verb.as_ptr(),
        lp_file: file.as_ptr(),
        lp_parameters: params.as_ref().map_or(std::ptr::null(), |p| p.as_ptr()),
        lp_directory: std::ptr::null(),
        n_show: SW_SHOWNORMAL,
        h_inst_app: 0,
        lp_id_list: std::ptr::null_mut(),
        lp_class: std::ptr::null(),
        h_key_class: 0,
        dw_hot_key: 0,
        h_icon: 0,
        h_process: 0,
    };
    // SAFETY: `info` 是栈上的完整结构，`cb_size` 已按结构体大小填写；
    // 其中的宽字符缓冲区（file/verb/params）活到调用结束。
    let ok = unsafe { ShellExecuteExW(&mut info) };
    if ok != 0 {
        if info.h_process != 0 {
            // SAFETY: ShellExecuteEx 返回的进程句柄由我们负责关闭。
            unsafe { CloseHandle(info.h_process) };
        }
        return true;
    }
    // 部分外壳项（如 shell:AppsFolder 解析名）不设 hProcess，仍可能成功返回 FALSE+ERROR_ACCESS_DENIED。
    // SAFETY: 读取线程局部的 GetLastError，无副作用。
    let err = unsafe { GetLastError() };
    err == 0 || err == 5
}

/// 在资源管理器里选中一个路径。
pub fn reveal_path(path: &OsStr) -> bool {
    let mut arg = OsString::from("/select,");
    arg.push(path);
    shell_execute(OsStr::new("explorer.exe"), Some(&arg), false)
}

/// 打开文件或文件夹。
pub fn open_path(path: &OsStr) -> bool {
    shell_execute(path, None, false)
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

/// 读取剪贴板文本；没有文本时返回 `None`。
pub fn clipboard_text() -> Option<String> {
    // SAFETY: OpenClipboard 之后必须在所有返回路径关闭；读到的 HGLOBAL 由系统持有，不解锁不释放。
    unsafe {
        if IsClipboardFormatAvailable(CF_UNICODETEXT) == 0 {
            return None;
        }
        if OpenClipboard(0) == 0 {
            return None;
        }
        let handle = GetClipboardData(CF_UNICODETEXT);
        if handle == 0 {
            CloseClipboard();
            return None;
        }
        let handle = handle as *mut core::ffi::c_void;
        let ptr = GlobalLock(handle) as *const u16;
        if ptr.is_null() {
            CloseClipboard();
            return None;
        }
        let max_len = GlobalSize(handle) / 2;
        let mut len = 0usize;
        while len < max_len && *ptr.add(len) != 0 {
            len += 1;
        }
        let text = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, len));
        GlobalUnlock(handle);
        CloseClipboard();
        Some(text)
    }
}

/// 写入剪贴板文本。
pub fn set_clipboard_text(text: &str) -> bool {
    let utf16: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    // SAFETY: 分配 GMEM_MOVEABLE 缓冲区并复制；SetClipboardData 成功后所有权归系统，不再 GlobalFree。
    unsafe {
        if OpenClipboard(0) == 0 {
            return false;
        }
        EmptyClipboard();
        let bytes = utf16.len() * 2;
        let handle = GlobalAlloc(GMEM_MOVEABLE, bytes);
        if handle.is_null() {
            CloseClipboard();
            return false;
        }
        let ptr = GlobalLock(handle) as *mut u8;
        if ptr.is_null() {
            GlobalFree(handle);
            CloseClipboard();
            return false;
        }
        std::ptr::copy_nonoverlapping(utf16.as_ptr() as *const u8, ptr, bytes);
        GlobalUnlock(handle);
        if SetClipboardData(CF_UNICODETEXT, handle as Hwnd) == 0 {
            GlobalFree(handle);
            CloseClipboard();
            return false;
        }
        CloseClipboard();
        true
    }
}

/// 把一组文件写入剪贴板（CF_HDROP），供资源管理器/微信等目标粘贴。
pub fn set_clipboard_files(paths: &[PathBuf]) -> bool {
    const CF_HDROP: u32 = 15;
    let mut wide: Vec<u16> = Vec::new();
    let mut count = 0usize;
    for path in paths {
        if path.as_os_str().is_empty() {
            continue;
        }
        wide.extend(path.as_os_str().encode_wide());
        wide.push(0);
        count += 1;
    }
    if count == 0 {
        return false;
    }
    wide.push(0);
    let header = DropFilesW {
        p_files: std::mem::size_of::<DropFilesW>() as u32,
        pt_x: 0,
        pt_y: 0,
        f_nc: 0,
        f_wide: 1,
    };
    let bytes = std::mem::size_of::<DropFilesW>() + wide.len() * 2;
    // SAFETY: 分配 GMEM_MOVEABLE 缓冲区；header 与宽字符列表完整复制后交给系统。
    unsafe {
        if OpenClipboard(0) == 0 {
            return false;
        }
        EmptyClipboard();
        let handle = GlobalAlloc(GMEM_MOVEABLE, bytes);
        if handle.is_null() {
            CloseClipboard();
            return false;
        }
        let ptr = GlobalLock(handle) as *mut u8;
        if ptr.is_null() {
            GlobalFree(handle);
            CloseClipboard();
            return false;
        }
        std::ptr::copy_nonoverlapping(
            &header as *const DropFilesW as *const u8,
            ptr,
            std::mem::size_of::<DropFilesW>(),
        );
        std::ptr::copy_nonoverlapping(
            wide.as_ptr() as *const u8,
            ptr.add(std::mem::size_of::<DropFilesW>()),
            wide.len() * 2,
        );
        GlobalUnlock(handle);
        if SetClipboardData(CF_HDROP, handle as Hwnd) == 0 {
            GlobalFree(handle);
            CloseClipboard();
            return false;
        }
        CloseClipboard();
        true
    }
}

/// 把单个文件或目录移入回收站（可撤销）。
pub fn recycle_path(path: &OsStr) -> bool {
    const FO_DELETE: u32 = 3;
    const FOF_ALLOWUNDO: u16 = 0x0040;
    const FOF_NOCONFIRMATION: u16 = 0x0010;
    const FOF_NOERRORUI: u16 = 0x0400;
    let mut from: Vec<u16> = path.encode_wide().collect();
    from.push(0);
    from.push(0);
    let mut info = ShFileOperationW {
        hwnd: 0,
        w_func: FO_DELETE,
        p_from: from.as_ptr(),
        p_to: std::ptr::null(),
        flags: FOF_ALLOWUNDO | FOF_NOCONFIRMATION | FOF_NOERRORUI,
        any_operations_aborted: 0,
        name_mappings: std::ptr::null_mut(),
        progress_title: std::ptr::null(),
    };
    // SAFETY: from 是双 NUL 结尾的宽字符缓冲区，活到调用结束；info 结构已完整初始化。
    let result = unsafe { SHFileOperationW(&mut info) };
    result == 0 && info.any_operations_aborted == 0
}

/// 在终端里打开某个目录（优先 Windows Terminal，退回复用 cmd）。
pub fn open_terminal(path: &OsStr) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    use std::process::Command;
    let p = PathBuf::from(path);
    let dir = if p.is_dir() {
        p
    } else {
        p.parent()
            .map(PathBuf::from)
            .ok_or_else(|| "找不到目录".to_string())?
    };
    if !dir.is_dir() {
        return Err("目录不存在".to_string());
    }
    if Command::new("wt.exe").arg("-d").arg(&dir).spawn().is_ok() {
        return Ok(());
    }
    // CREATE_NEW_CONSOLE = 0x10；cmd /K 保持窗口不立即退出。
    Command::new("cmd.exe")
        .arg("/K")
        .current_dir(&dir)
        .creation_flags(0x0000_0010)
        .spawn()
        .map(|_| ())
        .map_err(|e| format!("打开终端失败：{e}"))
}

/// 剪贴板里的文件列表（资源管理器复制文件时出现）。
pub fn clipboard_files() -> Vec<PathBuf> {
    const CF_HDROP: u32 = 15;
    // SAFETY: OpenClipboard 后所有路径都关闭；HDROP 由系统持有，DragQueryFileW 只读取。
    unsafe {
        if IsClipboardFormatAvailable(CF_HDROP) == 0 || OpenClipboard(0) == 0 {
            return Vec::new();
        }
        let handle = GetClipboardData(CF_HDROP);
        if handle == 0 {
            CloseClipboard();
            return Vec::new();
        }
        let count = DragQueryFileW(handle, u32::MAX, std::ptr::null_mut(), 0);
        let mut out = Vec::new();
        for index in 0..count {
            let len = DragQueryFileW(handle, index, std::ptr::null_mut(), 0);
            if len == 0 {
                continue;
            }
            let mut buf = vec![0u16; len as usize + 1];
            let copied = DragQueryFileW(handle, index, buf.as_mut_ptr(), buf.len() as u32);
            if copied > 0 {
                out.push(PathBuf::from(OsString::from_wide(&buf[..copied as usize])));
            }
        }
        CloseClipboard();
        out
    }
}

/// 读出剪贴板位图的原始 DIB 字节（含 BITMAPINFOHEADER）。
pub fn clipboard_dib() -> Option<Vec<u8>> {
    const CF_DIB: u32 = 8;
    const MAX_BYTES: usize = 32 * 1024 * 1024;
    // SAFETY: HGLOBAL 由系统持有；只在 OpenClipboard 期间读取，复制完即关闭。
    unsafe {
        if IsClipboardFormatAvailable(CF_DIB) == 0 || OpenClipboard(0) == 0 {
            return None;
        }
        let handle = GetClipboardData(CF_DIB);
        if handle == 0 {
            CloseClipboard();
            return None;
        }
        let handle = handle as *mut core::ffi::c_void;
        let ptr = GlobalLock(handle) as *const u8;
        if ptr.is_null() {
            CloseClipboard();
            return None;
        }
        let size = GlobalSize(handle).min(MAX_BYTES);
        let bytes = std::slice::from_raw_parts(ptr, size).to_vec();
        GlobalUnlock(handle);
        CloseClipboard();
        Some(bytes)
    }
}

/// 把 DIB 字节写回剪贴板。
pub fn set_clipboard_dib(bytes: &[u8]) -> bool {
    const CF_DIB: u32 = 8;
    // SAFETY: 分配 GMEM_MOVEABLE 并复制；成功后所有权归系统。
    unsafe {
        if bytes.is_empty() || OpenClipboard(0) == 0 {
            return false;
        }
        EmptyClipboard();
        let handle = GlobalAlloc(GMEM_MOVEABLE, bytes.len());
        if handle.is_null() {
            CloseClipboard();
            return false;
        }
        let ptr = GlobalLock(handle) as *mut u8;
        if ptr.is_null() {
            GlobalFree(handle);
            CloseClipboard();
            return false;
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), ptr, bytes.len());
        GlobalUnlock(handle);
        if SetClipboardData(CF_DIB, handle as Hwnd) == 0 {
            GlobalFree(handle);
            CloseClipboard();
            return false;
        }
        CloseClipboard();
        true
    }
}
/// 剪贴板里的位图尺寸（不解码像素，只读 BITMAPINFOHEADER）。
pub fn clipboard_image_size() -> Option<(u32, u32)> {
    const CF_DIB: u32 = 8;
    // SAFETY: 读 HGLOBAL 头部 12 字节；解锁后返回。
    unsafe {
        if IsClipboardFormatAvailable(CF_DIB) == 0 || OpenClipboard(0) == 0 {
            return None;
        }
        let handle = GetClipboardData(CF_DIB);
        if handle == 0 {
            CloseClipboard();
            return None;
        }
        let handle = handle as *mut core::ffi::c_void;
        let ptr = GlobalLock(handle) as *const u8;
        if ptr.is_null() {
            CloseClipboard();
            return None;
        }
        let size = GlobalSize(handle);
        let mut result = None;
        if size >= 12 {
            let width = std::ptr::read_unaligned(ptr.add(4) as *const i32);
            let height = std::ptr::read_unaligned(ptr.add(8) as *const i32);
            if width > 0 && height != 0 {
                result = Some((width as u32, height.unsigned_abs()));
            }
        }
        GlobalUnlock(handle);
        CloseClipboard();
        result
    }
}
/// 当前剪贴板序号，用来判断复制是否发生。
pub fn clipboard_sequence() -> u32 {
    // SAFETY: 无参数查询。
    unsafe { GetClipboardSequenceNumber() }
}

/// 模拟 Ctrl+C 取当前选中文本：先备份剪贴板文本，复制成功后恢复原内容。
///
/// 只处理文本；剪贴板原本是图片/文件时会被覆盖，这是这个折中方案的已知代价。
pub fn capture_selected_text() -> Option<String> {
    let before = clipboard_sequence();
    // 剪贴板原本是文件/图片时不覆盖它：这种场景下只取文本，牺牲「还原」换取不丢内容。
    let had_rich = !clipboard_files().is_empty() || clipboard_image_size().is_some();
    let backup = clipboard_text();
    // SAFETY: keybd_event 只是向系统输入队列投递两个按键事件。
    unsafe {
        keybd_event(VK_CONTROL, 0, 0, 0);
        keybd_event(VK_C, 0, 0, 0);
        keybd_event(VK_C, 0, KEYEVENTF_KEYUP, 0);
        keybd_event(VK_CONTROL, 0, KEYEVENTF_KEYUP, 0);
        for _ in 0..30 {
            Sleep(20);
            if GetClipboardSequenceNumber() != before {
                break;
            }
        }
    }
    let after = clipboard_text();
    if !had_rich && let Some(text) = backup {
        set_clipboard_text(&text);
    }
    after.filter(|text| !text.trim().is_empty())
}

/// 从注册表读 App Paths：返回（显示名，可执行文件）。
pub fn app_paths() -> Vec<(String, PathBuf)> {
    let mut out = Vec::new();
    for hive in [HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE] {
        let sub = wide(OsStr::new(
            "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\App Paths",
        ));
        let mut key: Hwnd = 0;
        // SAFETY: 只读打开，句柄在循环结束前关闭；缓冲区按 API 要求的长度传入。
        unsafe {
            if RegOpenKeyExW(hive, sub.as_ptr(), 0, KEY_READ, &mut key) != 0 {
                continue;
            }
            let mut index = 0u32;
            loop {
                let mut name = [0u16; 256];
                let mut name_len = name.len() as u32;
                let rc = RegEnumKeyExW(
                    key,
                    index,
                    name.as_mut_ptr(),
                    &mut name_len,
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                    std::ptr::null_mut(),
                );
                if rc != 0 {
                    break;
                }
                index += 1;
                let sub_name = String::from_utf16_lossy(&name[..name_len as usize]);
                let mut value_key: Hwnd = 0;
                let sub_name_w = wide(OsStr::new(&sub_name));
                if RegOpenKeyExW(key, sub_name_w.as_ptr(), 0, KEY_READ, &mut value_key) != 0 {
                    continue;
                }
                let value_name = wide(OsStr::new(""));
                let mut kind = 0u32;
                let mut buf = vec![0u16; 1024];
                let mut bytes = (buf.len() * 2) as u32;
                let rc = RegQueryValueExW(
                    value_key,
                    value_name.as_ptr(),
                    std::ptr::null_mut(),
                    &mut kind,
                    buf.as_mut_ptr() as *mut u8,
                    &mut bytes,
                );
                RegCloseKey(value_key);
                if rc == 0 && bytes >= 2 && kind == 1 {
                    let len = (bytes / 2) as usize;
                    let path = String::from_utf16_lossy(&buf[..len.saturating_sub(1)]);
                    if !path.trim().is_empty() {
                        let display = sub_name.trim_end_matches(".exe").to_string();
                        out.push((display, PathBuf::from(path)));
                    }
                }
            }
            RegCloseKey(key);
        }
    }
    out
}

// ── 文件图标 ─────────────────────────────────────────────────────────────

const SHGFI_ICON: u32 = 0x0000_0100;
const SHGFI_LARGEICON: u32 = 0x0000_0000;
const DIB_RGB_COLORS: u32 = 0;

#[repr(C)]
struct ShFileInfoW {
    h_icon: isize,
    i_icon: i32,
    attributes: u32,
    display_name: [u16; 260],
    type_name: [u16; 80],
}

#[repr(C)]
#[derive(Default)]
struct IconInfoW {
    icon: i32,
    x_hotspot: u32,
    y_hotspot: u32,
    mask: isize,
    color: isize,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct BitmapInfoHeader {
    size: u32,
    width: i32,
    height: i32,
    planes: u16,
    bit_count: u16,
    compression: u32,
    size_image: u32,
    x_pels: i32,
    y_pels: i32,
    clr_used: u32,
    clr_important: u32,
}

#[repr(C)]
#[derive(Default)]
struct Bitmap {
    kind: i32,
    width: i32,
    height: i32,
    width_bytes: i32,
    planes: u16,
    bits_pixel: u16,
    bits: *mut core::ffi::c_void,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct BitmapInfo {
    header: BitmapInfoHeader,
    colors: [u32; 3],
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn SHGetFileInfoW(
        path: *const u16,
        attributes: u32,
        info: *mut ShFileInfoW,
        size: u32,
        flags: u32,
    ) -> usize;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetIconInfo(icon: isize, info: *mut IconInfoW) -> i32;
    fn DestroyIcon(icon: isize) -> i32;
    fn GetDC(hwnd: isize) -> isize;
    fn ReleaseDC(hwnd: isize, dc: isize) -> i32;
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn CreateCompatibleDC(dc: isize) -> isize;
    fn DeleteDC(dc: isize) -> i32;
    fn DeleteObject(object: isize) -> i32;
    fn GetObjectW(object: isize, size: i32, out: *mut core::ffi::c_void) -> i32;
    fn GetDIBits(
        dc: isize,
        bitmap: isize,
        start: u32,
        lines: u32,
        bits: *mut core::ffi::c_void,
        info: *mut BitmapInfo,
        usage: u32,
    ) -> i32;
}

// ── AppsFolder 枚举（UWP 图标）──────────────────────────────────────────

/// 一个 GUID（与 Windows 的 GUID 布局一致）。
#[repr(C)]
#[derive(Clone, Copy)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

/// {1e87508d-89c2-42f0-8a7e-645a0f50ca58}
const FOLDERID_APPS_FOLDER: Guid = Guid {
    data1: 0x1e87_508d,
    data2: 0x89c2,
    data3: 0x42f0,
    data4: [0x8a, 0x7e, 0x64, 0x5a, 0x0f, 0x50, 0xca, 0x58],
};

/// {000214E6-0000-0000-C000-000000000046}
const IID_SHELL_FOLDER: Guid = Guid {
    data1: 0x0002_14e6,
    data2: 0x0000,
    data3: 0x0000,
    data4: [0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
};

const SHGFI_DISPLAYNAME: u32 = 0x0000_0200;
const SHGFI_PIDL: u32 = 0x0000_0008;
const SHCONTF_FOLDERS: u32 = 0x0000_0020;
const SHCONTF_NONFOLDERS: u32 = 0x0000_0040;
const COINIT_APARTMENTTHREADED: u32 = 0x2;

#[link(name = "shell32")]
unsafe extern "system" {
    fn SHGetKnownFolderIDList(
        folder: *const Guid,
        flags: u32,
        token: isize,
        pidl: *mut *mut core::ffi::c_void,
    ) -> i32;
    fn SHBindToObject(
        folder: *mut core::ffi::c_void,
        pidl: *const core::ffi::c_void,
        bind_ctx: *mut core::ffi::c_void,
        iid: *const Guid,
        out: *mut *mut core::ffi::c_void,
    ) -> i32;
    fn ILCombine(
        pidl1: *const core::ffi::c_void,
        pidl2: *const core::ffi::c_void,
    ) -> *mut core::ffi::c_void;
}

#[link(name = "ole32")]
unsafe extern "system" {
    fn CoTaskMemFree(ptr: *mut core::ffi::c_void);
    fn CoInitializeEx(reserved: *mut core::ffi::c_void, mode: u32) -> i32;
    fn CoUninitialize();
}

type ComReleaseFn = unsafe extern "system" fn(*mut core::ffi::c_void) -> u32;
type ComEnumObjectsFn = unsafe extern "system" fn(
    *mut core::ffi::c_void,
    isize,
    u32,
    *mut *mut core::ffi::c_void,
) -> i32;
type ComNextFn = unsafe extern "system" fn(
    *mut core::ffi::c_void,
    u32,
    *mut *mut core::ffi::c_void,
    *mut u32,
) -> i32;

/// 从 COM 对象指针取虚表。
unsafe fn com_vtable(object: *mut core::ffi::c_void) -> *const *const core::ffi::c_void {
    // SAFETY: 调用方保证 object 是有效的 COM 接口指针。
    unsafe { *(object as *const *const *const core::ffi::c_void) }
}

unsafe fn com_release(object: *mut core::ffi::c_void) {
    if object.is_null() {
        return;
    }
    // SAFETY: IUnknown::Release 固定在虚表第 3 项。
    let release: ComReleaseFn = unsafe { std::mem::transmute(*com_vtable(object).add(2)) };
    unsafe { release(object) };
}

unsafe fn shell_folder_enum(folder: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
    // SAFETY: IShellFolder::EnumObjects 紧跟在 ParseDisplayName 之后，是第 5 项（索引 4）。
    let enumerate: ComEnumObjectsFn = unsafe { std::mem::transmute(*com_vtable(folder).add(4)) };
    let mut out: *mut core::ffi::c_void = std::ptr::null_mut();
    let hr = unsafe { enumerate(folder, 0, SHCONTF_FOLDERS | SHCONTF_NONFOLDERS, &mut out) };
    if hr < 0 { std::ptr::null_mut() } else { out }
}

unsafe fn enum_next(list: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
    // SAFETY: IEnumIDList::Next 是第 4 项（索引 3）。
    let next: ComNextFn = unsafe { std::mem::transmute(*com_vtable(list).add(3)) };
    let mut child: *mut core::ffi::c_void = std::ptr::null_mut();
    let mut fetched = 0u32;
    let hr = unsafe { next(list, 1, &mut child, &mut fetched) };
    if hr < 0 || fetched == 0 {
        std::ptr::null_mut()
    } else {
        child
    }
}

fn utf16z_to_string(buf: &[u16]) -> String {
    let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

/// 图标结果条目：`显示名 -> (宽, 高, RGBA)`。
pub type IconEntry = (String, (u32, u32, Vec<u8>));

/// 枚举 AppsFolder，返回「显示名 -> 图标」；用于 UWP / 商店应用。
pub fn apps_folder_icons(max_side: u32, keep: impl Fn(&str) -> bool) -> Vec<IconEntry> {
    let mut out = Vec::new();
    // SAFETY: 所有 COM/PIDL 资源都在下面显式释放；失败路径同样回收。
    unsafe {
        let com = CoInitializeEx(std::ptr::null_mut(), COINIT_APARTMENTTHREADED) >= 0;
        let mut folder_pidl: *mut core::ffi::c_void = std::ptr::null_mut();
        let hr = SHGetKnownFolderIDList(&FOLDERID_APPS_FOLDER, 0, 0, &mut folder_pidl);
        if hr >= 0 && !folder_pidl.is_null() {
            let mut folder: *mut core::ffi::c_void = std::ptr::null_mut();
            let hr = SHBindToObject(
                std::ptr::null_mut(),
                folder_pidl.cast(),
                std::ptr::null_mut(),
                &IID_SHELL_FOLDER,
                &mut folder,
            );
            if hr >= 0 && !folder.is_null() {
                let list = shell_folder_enum(folder);
                if !list.is_null() {
                    loop {
                        let child = enum_next(list);
                        if child.is_null() {
                            break;
                        }
                        let absolute = ILCombine(folder_pidl.cast(), child.cast());
                        if !absolute.is_null() {
                            let mut info = ShFileInfoW {
                                h_icon: 0,
                                i_icon: 0,
                                attributes: 0,
                                display_name: [0; 260],
                                type_name: [0; 80],
                            };
                            let ok = SHGetFileInfoW(
                                absolute.cast(),
                                0,
                                &mut info,
                                std::mem::size_of::<ShFileInfoW>() as u32,
                                SHGFI_ICON | SHGFI_PIDL | SHGFI_LARGEICON | SHGFI_DISPLAYNAME,
                            );
                            if ok != 0 && info.h_icon != 0 {
                                let name = utf16z_to_string(&info.display_name);
                                if !name.is_empty()
                                    && keep(&name)
                                    && let Some(rgba) = icon_to_rgba(info.h_icon, max_side)
                                {
                                    out.push((name, rgba));
                                }
                                DestroyIcon(info.h_icon);
                            }
                            CoTaskMemFree(absolute);
                        }
                        CoTaskMemFree(child);
                    }
                    com_release(list);
                }
                com_release(folder);
            }
            CoTaskMemFree(folder_pidl);
        }
        if com {
            CoUninitialize();
        }
    }
    out
}

/// 读取文件或快捷方式的图标，解成 RGBA（最长边限制为 max_side）。
pub fn file_icon(path: &OsStr, max_side: u32) -> Option<(u32, u32, Vec<u8>)> {
    let wide_path = wide(path);
    let mut info = ShFileInfoW {
        h_icon: 0,
        i_icon: 0,
        attributes: 0,
        display_name: [0; 260],
        type_name: [0; 80],
    };
    // SAFETY: 传入以 0 结尾的路径和足够大的结构体；成功后 HICON 由本函数销毁。
    let ok = unsafe {
        SHGetFileInfoW(
            wide_path.as_ptr(),
            0,
            &mut info,
            std::mem::size_of::<ShFileInfoW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        )
    };
    if ok == 0 || info.h_icon == 0 {
        if std::env::var_os("RUTOOLS_ICON_DEBUG").is_some() {
            eprintln!(
                "icon: SHGetFileInfoW ok={ok} hicon={} err={} path={}",
                info.h_icon,
                unsafe { GetLastError() },
                path.to_string_lossy()
            );
        }
        return None;
    }
    let icon = info.h_icon;
    let result = icon_to_rgba(icon, max_side);
    // SAFETY: SHGetFileInfoW 返回的图标句柄由调用方销毁。
    unsafe { DestroyIcon(icon) };
    result
}

fn icon_to_rgba(icon: isize, max_side: u32) -> Option<(u32, u32, Vec<u8>)> {
    let mut info = IconInfoW::default();
    // SAFETY: icon 是有效图标句柄，info 是本地结构体。
    if unsafe { GetIconInfo(icon, &mut info) } == 0 {
        if std::env::var_os("RUTOOLS_ICON_DEBUG").is_some() {
            eprintln!("icon: GetIconInfo failed");
        }
        return None;
    }
    if std::env::var_os("RUTOOLS_ICON_DEBUG").is_some() {
        eprintln!("icon: color={} mask={}", info.color, info.mask);
    }
    let result = if info.color != 0 {
        color_bitmap_rgba(info.color, max_side)
    } else {
        None
    };
    // SAFETY: GetIconInfo 创建的两个位图由调用方删除。
    unsafe {
        if info.mask != 0 {
            DeleteObject(info.mask);
        }
        if info.color != 0 {
            DeleteObject(info.color);
        }
    }
    result
}

fn color_bitmap_rgba(bitmap: isize, max_side: u32) -> Option<(u32, u32, Vec<u8>)> {
    // SAFETY: 屏幕 DC 与兼容 DC 都在函数末尾释放。
    let screen = unsafe { GetDC(0) };
    if screen == 0 {
        return None;
    }
    let dc = unsafe { CreateCompatibleDC(screen) };
    if dc == 0 {
        // SAFETY: screen 由 GetDC 取得。
        unsafe { ReleaseDC(0, screen) };
        return None;
    }
    let mut bm = Bitmap::default();
    // SAFETY: bitmap 是有效位图句柄；bm 是本地结构体，大小按 BITMAP 传入。
    let got_object = unsafe {
        GetObjectW(
            bitmap,
            std::mem::size_of::<Bitmap>() as i32,
            (&raw mut bm).cast(),
        )
    };
    if got_object == 0 || bm.width <= 0 || bm.height <= 0 {
        if std::env::var_os("RUTOOLS_ICON_DEBUG").is_some() {
            eprintln!(
                "icon: GetObject failed got={got_object} w={} h={}",
                bm.width, bm.height
            );
        }
        // SAFETY: 释放前面创建的 DC。
        unsafe {
            DeleteDC(dc);
            ReleaseDC(0, screen);
        }
        return None;
    }
    let width = bm.width as u32;
    let rows = bm.height as u32;
    let mut bmi = BitmapInfo::default();
    bmi.header.size = std::mem::size_of::<BitmapInfoHeader>() as u32;
    bmi.header.width = width as i32;
    bmi.header.height = rows as i32;
    bmi.header.planes = 1;
    bmi.header.bit_count = 32;
    bmi.header.compression = 0;
    let mut pixels = vec![0u8; width as usize * rows as usize * 4];
    let mut result = None;
    // SAFETY: 缓冲区按位图尺寸分配，GetDIBits 只写这么多字节。
    unsafe {
        let copied = GetDIBits(
            dc,
            bitmap,
            0,
            rows,
            pixels.as_mut_ptr().cast(),
            &mut bmi,
            DIB_RGB_COLORS,
        );
        if copied != 0 {
            let header_bytes = std::mem::size_of::<BitmapInfoHeader>();
            let mut dib = vec![0u8; header_bytes + pixels.len()];
            std::ptr::copy_nonoverlapping(
                (&raw const bmi.header).cast::<u8>(),
                dib.as_mut_ptr(),
                header_bytes,
            );
            dib[header_bytes..].copy_from_slice(&pixels);
            result = crate::dib::decode_dib(&dib, max_side);
        } else if std::env::var_os("RUTOOLS_ICON_DEBUG").is_some() {
            eprintln!("icon: GetDIBits failed w={width} h={rows}");
        }
        DeleteDC(dc);
        ReleaseDC(0, screen);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clipboard_roundtrip() {
        // 只在本机桌面会话里跑；CI 无剪贴板时跳过。
        if std::env::var_os("RUTOOLS_SKIP_CLIPBOARD_TEST").is_some() {
            return;
        }
        let original = clipboard_text();
        let marker = format!("rutools-clip-test-{}", std::process::id());
        assert!(set_clipboard_text(&marker));
        assert_eq!(clipboard_text().as_deref(), Some(marker.as_str()));
        if let Some(text) = original {
            let _ = set_clipboard_text(&text);
        }
    }

    #[test]
    fn clipboard_file_list_roundtrip() {
        if std::env::var_os("RUTOOLS_SKIP_CLIPBOARD_TEST").is_some() {
            return;
        }
        let original_files = clipboard_files();
        let original_text = if original_files.is_empty() {
            clipboard_text()
        } else {
            None
        };
        let dir = std::env::temp_dir().join(format!("rt-hdrop-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let file = dir.join("文件.txt");
        std::fs::write(&file, "x").unwrap();
        assert!(set_clipboard_files(std::slice::from_ref(&file)));
        assert_eq!(clipboard_files(), vec![file.clone()]);
        if !original_files.is_empty() {
            let _ = set_clipboard_files(&original_files);
        } else if let Some(text) = original_text {
            let _ = set_clipboard_text(&text);
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
