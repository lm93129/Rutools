//! 开机自动启动：在当前用户的 Run 启动项里登记 rutools。
//!
//! 只写 `HKCU\Software\Microsoft\Windows\CurrentVersion\Run`，不需要管理员权限；
//! 关闭时删除同名值。读取失败或值不存在都按“未启用”处理。

const RUN_KEY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Run";
const VALUE_NAME: &str = "rutools";
/// 开机启动及后台重启时传入的隐藏主界面参数。
pub const START_HIDDEN_ARG: &str = "--start-hidden";

/// `HKEY_CURRENT_USER` 在 64 位下是符号扩展后的预定义句柄。
const HKEY_CURRENT_USER: isize = 0x8000_0001u32 as i32 as isize;
const KEY_QUERY_VALUE: u32 = 0x0001;
const KEY_SET_VALUE: u32 = 0x0002;
const REG_SZ: u32 = 1;
const REG_EXPAND_SZ: u32 = 2;
const ERROR_SUCCESS: i32 = 0;
const ERROR_FILE_NOT_FOUND: i32 = 2;

#[link(name = "advapi32")]
unsafe extern "system" {
    fn RegOpenKeyExW(
        hkey: isize,
        sub_key: *const u16,
        options: u32,
        sam: u32,
        result: *mut isize,
    ) -> i32;
    fn RegQueryValueExW(
        hkey: isize,
        value_name: *const u16,
        reserved: *mut u32,
        value_type: *mut u32,
        data: *mut u8,
        data_size: *mut u32,
    ) -> i32;
    fn RegSetValueExW(
        hkey: isize,
        value_name: *const u16,
        reserved: u32,
        value_type: u32,
        data: *const u8,
        data_size: u32,
    ) -> i32;
    fn RegDeleteValueW(hkey: isize, value_name: *const u16) -> i32;
    fn RegCloseKey(hkey: isize) -> i32;
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 当前是否已经登记了开机启动。
pub fn enabled() -> bool {
    // SAFETY: key_path 与 name 均为以 NUL 结尾的本地 UTF-16 缓冲，
    // 打开的注册表句柄在返回前经由 RegCloseKey 关闭。
    unsafe {
        let key_path = wide(RUN_KEY);
        let mut key = 0isize;
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            key_path.as_ptr(),
            0,
            KEY_QUERY_VALUE,
            &mut key,
        ) != ERROR_SUCCESS
        {
            return false;
        }
        let name = wide(VALUE_NAME);
        let mut size = 0u32;
        let found = RegQueryValueExW(
            key,
            name.as_ptr(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            &mut size,
        ) == ERROR_SUCCESS
            && size > 0;
        RegCloseKey(key);
        found
    }
}

/// 打开或关闭开机启动；失败时返回可直接展示的中文原因。
pub fn set(on: bool) -> Result<(), String> {
    // SAFETY: key_path、name、data 均为以 NUL 结尾的本地 UTF-16 缓冲，
    // 写入长度按 UTF-16 字节数 (data.len() * 2) 计算，句柄在所有返回路径上均关闭。
    unsafe {
        let key_path = wide(RUN_KEY);
        let mut key = 0isize;
        let rc = RegOpenKeyExW(
            HKEY_CURRENT_USER,
            key_path.as_ptr(),
            0,
            KEY_SET_VALUE,
            &mut key,
        );
        if rc != ERROR_SUCCESS {
            return Err(format!("无法打开启动项注册表（错误码 {rc}）"));
        }
        let name = wide(VALUE_NAME);
        let rc = if on {
            let Some(command) = command_line() else {
                RegCloseKey(key);
                return Err("无法取得当前程序路径".to_string());
            };
            let data: Vec<u16> = command.encode_utf16().chain(std::iter::once(0)).collect();
            RegSetValueExW(
                key,
                name.as_ptr(),
                0,
                REG_SZ,
                data.as_ptr().cast(),
                (data.len() * 2) as u32,
            )
        } else {
            RegDeleteValueW(key, name.as_ptr())
        };
        RegCloseKey(key);
        if rc == ERROR_SUCCESS || (!on && rc == ERROR_FILE_NOT_FOUND) {
            Ok(())
        } else {
            Err(format!("写入启动项失败（错误码 {rc}）"))
        }
    }
}

/// 写进注册表的命令行：带引号的 exe 绝对路径 + 默认后台启动参数。
pub fn command_line() -> Option<String> {
    let exe = std::env::current_exe().ok()?;
    Some(format_command(&exe.to_string_lossy()))
}

/// 若当前程序已登记开机启动但缺少 `--start-hidden`，自动补全启动参数。
pub fn sync_if_enabled() {
    let (Some(existing), Ok(exe)) = (read_command(), std::env::current_exe()) else {
        return;
    };
    if needs_hidden_arg_migration(&existing, &exe.to_string_lossy()) {
        let _ = set(true);
    }
}

fn read_command() -> Option<String> {
    // SAFETY: key_path 与 name 均为以 NUL 结尾的本地 UTF-16 缓冲，
    // 打开的注册表句柄在所有返回路径上均经由 RegCloseKey 关闭。
    unsafe {
        let key_path = wide(RUN_KEY);
        let mut key = 0isize;
        if RegOpenKeyExW(
            HKEY_CURRENT_USER,
            key_path.as_ptr(),
            0,
            KEY_QUERY_VALUE,
            &mut key,
        ) != ERROR_SUCCESS
        {
            return None;
        }
        let name = wide(VALUE_NAME);
        let mut value_type = 0u32;
        let mut size = 0u32;
        let rc = RegQueryValueExW(
            key,
            name.as_ptr(),
            std::ptr::null_mut(),
            &mut value_type,
            std::ptr::null_mut(),
            &mut size,
        );
        if rc != ERROR_SUCCESS || size == 0 || (value_type != REG_SZ && value_type != REG_EXPAND_SZ)
        {
            RegCloseKey(key);
            return None;
        }
        let mut buf = vec![0u16; (size as usize).div_ceil(2)];
        let rc = RegQueryValueExW(
            key,
            name.as_ptr(),
            std::ptr::null_mut(),
            &mut value_type,
            buf.as_mut_ptr().cast(),
            &mut size,
        );
        RegCloseKey(key);
        if rc != ERROR_SUCCESS || (value_type != REG_SZ && value_type != REG_EXPAND_SZ) {
            return None;
        }
        let len = (size as usize / 2).min(buf.len());
        let units = &buf[..len];
        let end = units.iter().position(|&c| c == 0).unwrap_or(units.len());
        Some(String::from_utf16_lossy(&units[..end]))
    }
}

fn format_command(path: &str) -> String {
    format!("\"{path}\" {START_HIDDEN_ARG}")
}

fn split_command_exe(command: &str) -> Option<(&str, &str)> {
    let trimmed = command.trim();
    if let Some(after_quote) = trimmed.strip_prefix('"') {
        let close = after_quote.find('"')?;
        Some((&after_quote[..close], &after_quote[close + 1..]))
    } else {
        match trimmed.find(char::is_whitespace) {
            Some(pos) => Some((&trimmed[..pos], &trimmed[pos..])),
            None => Some((trimmed, "")),
        }
    }
}

fn normalize_windows_path(path: &str) -> String {
    let trimmed = path.trim();
    let stripped = trimmed.strip_prefix(r"\\?\").unwrap_or(trimmed);
    stripped.replace('/', "\\")
}

fn needs_hidden_arg_migration(existing: &str, current_exe: &str) -> bool {
    let Some((exe_path, rest_args)) = split_command_exe(existing) else {
        return false;
    };
    if !normalize_windows_path(exe_path).eq_ignore_ascii_case(&normalize_windows_path(current_exe))
    {
        return false;
    }
    !rest_args
        .split_whitespace()
        .any(|arg| arg == START_HIDDEN_ARG)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn command_includes_quotes_and_start_hidden() {
        assert_eq!(
            format_command(r"C:\Program Files\rutools.exe"),
            r#""C:\Program Files\rutools.exe" --start-hidden"#
        );
    }

    #[test]
    fn current_command_has_quotes_and_hidden_arg() {
        if let Some(command) = command_line() {
            assert!(command.starts_with('\"'));
            assert!(command.ends_with(&format!(" {START_HIDDEN_ARG}")));
            assert!(command.len() > START_HIDDEN_ARG.len() + 3);
        }
    }

    #[test]
    fn migration_matches_same_exe_missing_hidden_arg() {
        let current = r"C:\Apps\rutools.exe";
        assert!(needs_hidden_arg_migration(
            r#""C:\Apps\rutools.exe""#,
            current
        ));
        assert!(needs_hidden_arg_migration(r"C:\Apps\rutools.exe", current));
        assert!(needs_hidden_arg_migration(
            r#""c:/apps/rutools.exe" --updated"#,
            current
        ));
        assert!(needs_hidden_arg_migration(
            r#""\\?\C:\Apps\rutools.exe""#,
            current
        ));
    }

    #[test]
    fn migration_skips_when_already_hidden_other_exe_or_malformed() {
        let current = r"C:\Apps\rutools.exe";
        assert!(!needs_hidden_arg_migration(
            r#""C:\Apps\rutools.exe" --start-hidden"#,
            current
        ));
        assert!(!needs_hidden_arg_migration(
            r#""C:\Apps\rutools.exe" --updated --start-hidden"#,
            current
        ));
        assert!(!needs_hidden_arg_migration(
            r#""D:\Other\rutools.exe""#,
            current
        ));
        assert!(!needs_hidden_arg_migration(
            r#""C:\Apps\rutools.exe"#,
            current
        ));
    }
}
