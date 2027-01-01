//! Windows 平台底层能力：窗口与进程、Shell 与注册表、剪贴板、图标提取、开机自启、全屏检测、系统版本与 DIB 解码。

pub mod autostart;
pub mod clipboard;
pub mod dib;
pub mod fullscreen;
pub mod icons;
pub mod os;
pub mod shell;
pub mod wic;
pub mod window;

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;

pub(super) type Hwnd = isize;

pub(super) fn wide(text: &OsStr) -> Vec<u16> {
    text.encode_wide().chain(std::iter::once(0)).collect()
}

/// 将路径规范化为以 NUL 结尾的 Windows 扩展长度 UTF-16 路径（支持长路径与 UNC）。
/// 按 UTF-16 码元拼接，避免 `to_string_lossy` 破坏含孤立代理项的非 UTF-8 路径。
pub fn extended_wide_path(path: &std::path::Path) -> Vec<u16> {
    let abs = std::path::absolute(path).unwrap_or_else(|_| path.to_path_buf());
    let units: Vec<u16> = abs.as_os_str().encode_wide().collect();
    let extended_prefix = [b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16];
    let device_prefix = [b'\\' as u16, b'\\' as u16, b'.' as u16, b'\\' as u16];
    let unc_lead = [b'\\' as u16, b'\\' as u16];
    let mut out = if units.starts_with(&extended_prefix) || units.starts_with(&device_prefix) {
        units
    } else if units.starts_with(&unc_lead) {
        let mut prefixed: Vec<u16> = r"\\?\UNC\".encode_utf16().collect();
        prefixed.extend_from_slice(&units[2..]);
        prefixed
    } else if units.len() >= 3 && units[1] == b':' as u16 && units[2] == b'\\' as u16 {
        let mut prefixed: Vec<u16> = r"\\?\".encode_utf16().collect();
        prefixed.extend_from_slice(&units);
        prefixed
    } else {
        units
    };
    out.push(0);
    out
}

pub use clipboard::{
    capture_selected_text, clipboard_dib, clipboard_directory, clipboard_files,
    clipboard_image_size, clipboard_text, set_clipboard_dib, set_clipboard_files,
    set_clipboard_text,
};
pub use icons::{apps_folder_icons, file_icon, file_type_icon};
pub use os::{OsVersion, ensure_supported_os, os_version, platform_summary, show_error_dialog};
pub use shell::{
    app_paths, launch_shell_app, open_path, open_terminal, recycle_path, reveal_path, shell_execute,
};
pub use window::{
    WindowInfo, activate_window, begin_alt_space_capture, cursor_pos, end_alt_space_capture,
    explorer_folder_for_window, foreground_window, guard_layered_resizable_window, kill_process,
    list_windows, private_mb, take_captured_alt_space, trim_working_set, window_class_name,
    working_set_mb,
};

#[cfg(test)]
mod tests {
    use std::path::Path;

    use super::extended_wide_path;

    fn decode_nul(wide: &[u16]) -> String {
        assert_eq!(wide.last(), Some(&0));
        String::from_utf16_lossy(&wide[..wide.len() - 1])
    }

    #[test]
    fn extended_wide_path_handles_local_unc_prefixed_and_slashes() {
        assert_eq!(
            decode_nul(&extended_wide_path(Path::new(r"C:\tmp\demo.pdf"))),
            r"\\?\C:\tmp\demo.pdf"
        );
        assert_eq!(
            decode_nul(&extended_wide_path(Path::new(r"\\server\share\a.pdf"))),
            r"\\?\UNC\server\share\a.pdf"
        );
        assert_eq!(
            decode_nul(&extended_wide_path(Path::new(r"\\?\C:\tmp\demo.pdf"))),
            r"\\?\C:\tmp\demo.pdf"
        );
        assert_eq!(
            decode_nul(&extended_wide_path(Path::new("C:/tmp/dir/demo.pdf"))),
            r"\\?\C:\tmp\dir\demo.pdf"
        );
    }
}
