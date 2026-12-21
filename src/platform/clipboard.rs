//! Win32 剪贴板读写（文本、文件列表、DIB 位图）与选区抓词。

use std::ffi::OsString;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::PathBuf;

use super::Hwnd;

/// CF_HDROP 的 DROPFILES 头（20 字节，随后是宽字符路径列表）。
#[repr(C)]
struct DropFilesW {
    p_files: u32,
    pt_x: i32,
    pt_y: i32,
    f_nc: i32,
    f_wide: i32,
}

const CF_UNICODETEXT: u32 = 13;
const GMEM_MOVEABLE: u32 = 0x0002;
const KEYEVENTF_KEYUP: u32 = 0x0002;
const VK_CONTROL: u8 = 0x11;
const VK_C: u8 = 0x43;

#[link(name = "user32")]
unsafe extern "system" {
    fn OpenClipboard(hwnd: Hwnd) -> i32;
    fn CloseClipboard() -> i32;
    fn EmptyClipboard() -> i32;
    fn GetClipboardData(format: u32) -> Hwnd;
    fn SetClipboardData(format: u32, data: Hwnd) -> Hwnd;
    fn IsClipboardFormatAvailable(format: u32) -> i32;
    fn GetClipboardSequenceNumber() -> u32;
    fn keybd_event(vk: u8, scan: u8, flags: u32, extra: usize);
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn DragQueryFileW(hdrop: Hwnd, index: u32, buf: *mut u16, len: u32) -> u32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn Sleep(ms: u32);
    fn GlobalAlloc(flags: u32, bytes: usize) -> *mut core::ffi::c_void;
    fn GlobalFree(ptr: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
    fn GlobalLock(ptr: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
    fn GlobalUnlock(ptr: *mut core::ffi::c_void) -> i32;
    fn GlobalSize(ptr: *mut core::ffi::c_void) -> usize;
}

/// 剪贴板里第一个目录路径（资源管理器复制的文件/文件夹列表）。
pub fn clipboard_directory() -> Option<PathBuf> {
    clipboard_files().into_iter().find(|path| path.is_dir())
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
