//! Shell 启动、资源管理器定位、回收站删除、终端打开与注册表 App Paths 读取。

use std::ffi::{OsStr, OsString};
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;

use super::{Hwnd, wide};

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
const HKEY_CURRENT_USER: Hwnd = 0x8000_0001u32 as Hwnd;
const HKEY_LOCAL_MACHINE: Hwnd = 0x8000_0002u32 as Hwnd;
const KEY_READ: u32 = 0x2_0019;

#[link(name = "shell32")]
unsafe extern "system" {
    fn ShellExecuteExW(info: *mut ShellExecuteInfoW) -> i32;
    fn SHFileOperationW(info: *mut ShFileOperationW) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CloseHandle(handle: Hwnd) -> i32;
    fn GetLastError() -> u32;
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

/// 用 `shell:AppsFolder\<AUMID>` 启动商店 / UWP 应用。
pub fn launch_shell_app(aumid: &str) -> bool {
    if aumid.trim().is_empty() {
        return false;
    }
    let arg = format!("shell:AppsFolder\\{aumid}");
    shell_execute(OsStr::new("explorer.exe"), Some(OsStr::new(&arg)), false)
}

/// 打开文件或文件夹。
pub fn open_path(path: &OsStr) -> bool {
    shell_execute(path, None, false)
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
