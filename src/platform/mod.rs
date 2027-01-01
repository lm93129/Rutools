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
