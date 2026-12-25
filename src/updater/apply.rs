//! 防 TOCTOU 启动更新助手、单文件原子替换、降权重启与启动后清理。

use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::ffi::OsStringExt;
use std::os::windows::fs::{MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::{Component, Path, PathBuf, Prefix};
use std::process::Command;
use std::thread;
use std::time::{Duration, Instant};

use super::signature::{self, Artifact, TrustedKeys};
use super::state::{JustUpdated, ReadyUpdate};
use crate::store;

pub const UPDATES_DIR: &str = "updates";
pub const PENDING_FILE: &str = "pending.json";
pub const JUST_UPDATED_FILE: &str = "just-updated.json";
const APPLY_ERROR_FILE: &str = "apply-error.txt";

const FILE_SHARE_READ: u32 = 0x0000_0001;
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x0000_0010;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x0000_0400;
const FILE_NAME_NORMALIZED: u32 = 0x0;
const VOLUME_NAME_DOS: u32 = 0x0;
const ERROR_STOPPED_ON_SYMLINK: i32 = 1920;

const SYNCHRONIZE: u32 = 0x0010_0000;
const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
const TOKEN_DUPLICATE: u32 = 0x0002;
const TOKEN_QUERY: u32 = 0x0008;
const TOKEN_ASSIGN_PRIMARY: u32 = 0x0001;
const SECURITY_IMPERSONATION: i32 = 2;
const TOKEN_PRIMARY: i32 = 1;
const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
const LOGON_WITH_PROFILE: u32 = 0x0000_0001;
const WAIT_TIMEOUT: u32 = 0x0000_0102;
const WAIT_OBJECT_0: u32 = 0;

#[repr(C)]
struct StartupInfoW {
    cb: u32,
    lp_reserved: *mut u16,
    lp_desktop: *mut u16,
    lp_title: *mut u16,
    dw_x: u32,
    dw_y: u32,
    dw_x_size: u32,
    dw_y_size: u32,
    dw_x_count_chars: u32,
    dw_y_count_chars: u32,
    dw_fill_attribute: u32,
    dw_flags: u32,
    w_show_window: u16,
    cb_reserved2: u16,
    lp_reserved2: *mut u8,
    h_std_input: isize,
    h_std_output: isize,
    h_std_error: isize,
}

#[repr(C)]
struct ProcessInformation {
    h_process: isize,
    h_thread: isize,
    dw_process_id: u32,
    dw_thread_id: u32,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetFinalPathNameByHandleW(
        h_file: isize,
        lpsz_file_path: *mut u16,
        cch_file_path: u32,
        dw_flags: u32,
    ) -> u32;
    fn OpenProcess(desired_access: u32, inherit_handle: i32, process_id: u32) -> isize;
    fn WaitForSingleObject(handle: isize, milliseconds: u32) -> u32;
    fn CloseHandle(handle: isize) -> i32;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetShellWindow() -> isize;
    fn GetWindowThreadProcessId(hwnd: isize, lpdw_process_id: *mut u32) -> u32;
}

#[link(name = "advapi32")]
unsafe extern "system" {
    fn OpenProcessToken(
        process_handle: isize,
        desired_access: u32,
        token_handle: *mut isize,
    ) -> i32;
    fn DuplicateTokenEx(
        existing_token: isize,
        desired_access: u32,
        token_attributes: *const core::ffi::c_void,
        impersonation_level: i32,
        token_type: i32,
        new_token: *mut isize,
    ) -> i32;
    fn CreateProcessWithTokenW(
        token: isize,
        logon_flags: u32,
        application_name: *const u16,
        command_line: *mut u16,
        creation_flags: u32,
        environment: *const core::ffi::c_void,
        current_directory: *const u16,
        startup_info: *const StartupInfoW,
        process_info: *mut ProcessInformation,
    ) -> i32;
}

/// 启动更新助手失败原因。
#[derive(Debug)]
pub enum ApplyError {
    /// 缓存文件丢失或未通过 SHA-256 / Ed25519 二次校验。
    Tampered,
    /// 启动失败（包含可直接展示的中文信息）。
    Failed(String),
}

pub fn updates_dir() -> Option<PathBuf> {
    store::data_dir().map(|d| d.join(UPDATES_DIR))
}

/// 原子写入文件（先写 `.partial` 再 rename 覆盖）。
pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let partial = path.with_extension("partial");
    if let Err(err) = fs::write(&partial, bytes).and_then(|_| fs::rename(&partial, path)) {
        let _ = fs::remove_file(&partial);
        return Err(err);
    }
    Ok(())
}

/// 持有文件读共享锁并校验真实路径，防止验签后到启动前被篡改或通过 Junction 劫持。
struct Held {
    _file: File,
    path: PathBuf,
}

impl Held {
    fn new(file: File, opened: &Path) -> io::Result<Self> {
        let real = final_path(&file)?;
        no_links_on(&real)?;
        let path = opened
            .file_name()
            .and_then(|name| launch_path(&real, name))
            .ok_or_else(linked_err)?;
        if final_path(&file)? != real || is_reparse_point(&file)? {
            return Err(linked_err());
        }
        Ok(Self { _file: file, path })
    }
}

fn linked_err() -> io::Error {
    io::Error::from_raw_os_error(ERROR_STOPPED_ON_SYMLINK)
}

fn final_path(file: &File) -> io::Result<PathBuf> {
    let mut buf = vec![0u16; 512];
    loop {
        // SAFETY: `file` 为有效打开句柄；传入 `buf` 可写长度，返回 0 表示失败。
        let len = unsafe {
            GetFinalPathNameByHandleW(
                file.as_raw_handle() as isize,
                buf.as_mut_ptr(),
                buf.len() as u32,
                FILE_NAME_NORMALIZED | VOLUME_NAME_DOS,
            )
        } as usize;
        if len == 0 {
            return Err(io::Error::last_os_error());
        }
        if len < buf.len() {
            buf.truncate(len);
            return Ok(PathBuf::from(OsString::from_wide(&buf)));
        }
        buf.resize(len, 0);
    }
}

fn no_links_on(real: &Path) -> io::Result<()> {
    for ancestor in real.ancestors().skip(1) {
        let attrs = fs::symlink_metadata(ancestor)?.file_attributes();
        if attrs & FILE_ATTRIBUTE_REPARSE_POINT != 0 || attrs & FILE_ATTRIBUTE_DIRECTORY == 0 {
            return Err(linked_err());
        }
    }
    Ok(())
}

fn is_reparse_point(file: &File) -> io::Result<bool> {
    Ok(file.metadata()?.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0)
}

fn launch_path(real: &Path, expected_name: &OsStr) -> Option<PathBuf> {
    let mut parts = real.components();
    let Some(Component::Prefix(prefix)) = parts.next() else {
        return None;
    };
    let mut path = match prefix.kind() {
        Prefix::VerbatimDisk(drive) => PathBuf::from(format!("{}:", char::from(drive))),
        Prefix::VerbatimUNC(server, share) => {
            let mut unc = OsString::from(r"\\");
            unc.push(server);
            unc.push(r"\");
            unc.push(share);
            PathBuf::from(unc)
        }
        _ => return None,
    };
    path.extend(parts);
    let same = std::path::absolute(&path).is_ok_and(|usual| usual == path);
    let named = path
        .file_name()
        .is_some_and(|own| own.eq_ignore_ascii_case(expected_name));
    (same && named).then_some(path)
}

/// 在旧进程中二次验签缓存包、锁定文件句柄并拉起新版更新助手（`--apply-update`）。
/// 调用方应在此之前释放 SingleInstance 互斥锁和托盘图标。
pub fn launch_updater(
    ready: &ReadyUpdate,
    keys: &TrustedKeys,
    relaunch_hidden: bool,
    just_updated: Option<&JustUpdated>,
) -> Result<(), ApplyError> {
    let mut file = match OpenOptions::new()
        .read(true)
        .share_mode(FILE_SHARE_READ)
        .open(&ready.path)
    {
        Ok(f) => f,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(ApplyError::Tampered),
        Err(e) => return Err(ApplyError::Failed(format!("无法打开更新包：{e}"))),
    };
    let mut bytes = Vec::new();
    file.read_to_end(&mut bytes)
        .map_err(|e| ApplyError::Failed(format!("读取更新包失败：{e}")))?;
    if signature::verify_artifact(
        &bytes,
        Some(&ready.sha256),
        &ready.signature,
        keys,
        Artifact::WindowsX64Exe,
        &ready.version,
    )
    .is_err()
    {
        return Err(ApplyError::Tampered);
    }
    drop(bytes);

    let held = Held::new(file, &ready.path)
        .map_err(|e| ApplyError::Failed(format!("校验更新包路径失败：{e}")))?;
    let current_exe = std::env::current_exe()
        .map_err(|e| ApplyError::Failed(format!("获取当前路径失败：{e}")))?;

    if let (Some(info), Some(dir)) = (just_updated, updates_dir())
        && let Ok(raw) = serde_json::to_vec(info)
    {
        let _ = write_atomic(&dir.join(JUST_UPDATED_FILE), &raw);
    }

    let mut cmd = Command::new(&held.path);
    cmd.arg("--apply-update")
        .arg("--target")
        .arg(&current_exe)
        .arg("--pid")
        .arg(std::process::id().to_string())
        .arg("--version")
        .arg(&ready.version);
    if relaunch_hidden {
        cmd.arg("--relaunch-hidden");
    }
    cmd.spawn()
        .map_err(|e| ApplyError::Failed(format!("启动更新助手失败：{e}")))?;
    drop(held);
    Ok(())
}

/// 常规启动时清理同目录 `.old` / `.new` 残留，并清除已安装的过期更新缓存。
pub fn cleanup_after_update() {
    if let Ok(exe) = std::env::current_exe() {
        let old = append_ext(&exe, ".old");
        let new_file = append_ext(&exe, ".new");
        let _ = fs::remove_file(old);
        let _ = fs::remove_file(new_file);
    }
    if let Some(dir) = updates_dir() {
        let pending_path = dir.join(PENDING_FILE);
        let remove_cache = fs::read_to_string(&pending_path)
            .ok()
            .and_then(|text| serde_json::from_str::<serde_json::Value>(&text).ok())
            .and_then(|v| v["version"].as_str().map(str::to_owned))
            .is_some_and(|ver| !super::state::is_newer(&ver, env!("CARGO_PKG_VERSION")));
        if remove_cache {
            let _ = fs::remove_file(&pending_path);
            if let Ok(entries) = fs::read_dir(&dir) {
                for entry in entries.flatten() {
                    let name = entry.file_name();
                    if name != JUST_UPDATED_FILE && name != APPLY_ERROR_FILE {
                        let _ = fs::remove_file(entry.path());
                    }
                }
            }
        }
    }
}

/// 读取并删除重启后待展示的更新完成说明。
pub fn take_just_updated() -> Option<JustUpdated> {
    let path = updates_dir()?.join(JUST_UPDATED_FILE);
    let text = fs::read_to_string(&path).ok()?;
    let _ = fs::remove_file(&path);
    serde_json::from_str(&text).ok()
}

/// `--apply-update` 参数解析结果。
#[derive(Debug, PartialEq, Eq)]
struct ApplyArgs {
    target: PathBuf,
    pid: u32,
    version: String,
    relaunch_hidden: bool,
    elevated: bool,
}

fn parse_apply_args(args: &[String]) -> Result<ApplyArgs, String> {
    let mut target = None;
    let mut pid = None;
    let mut version = String::new();
    let mut relaunch_hidden = false;
    let mut elevated = false;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "--target" => {
                i += 1;
                target = args.get(i).map(PathBuf::from);
            }
            "--pid" => {
                i += 1;
                pid = args.get(i).and_then(|s| s.parse::<u32>().ok());
            }
            "--version" => {
                i += 1;
                if let Some(v) = args.get(i) {
                    version = v.clone();
                }
            }
            "--relaunch-hidden" => relaunch_hidden = true,
            "--elevated" => elevated = true,
            other => return Err(format!("未知参数：{other}")),
        }
        i += 1;
    }
    Ok(ApplyArgs {
        target: target.ok_or_else(|| "缺少 --target 参数".to_string())?,
        pid: pid.unwrap_or(0),
        version,
        relaunch_hidden,
        elevated,
    })
}

/// 在新版 exe 自身中执行原地替换并重新拉起目标程序。
pub fn run_apply_update(args: &[String]) -> i32 {
    let parsed = match parse_apply_args(args) {
        Ok(p) => p,
        Err(e) => {
            log_apply_error(&e);
            return 87;
        }
    };
    let self_exe = match std::env::current_exe() {
        Ok(p) => p,
        Err(e) => {
            log_apply_error(&format!("无法获取自身路径：{e}"));
            return 1;
        }
    };
    if parsed.pid != 0 {
        wait_for_process(parsed.pid, Duration::from_secs(15));
    }

    match replace_executable(&self_exe, &parsed.target) {
        Ok(()) => {
            let mut launch_args = vec!["--updated".to_string()];
            if parsed.relaunch_hidden {
                launch_args.push(crate::platform::autostart::START_HIDDEN_ARG.to_string());
            }
            launch_target(&parsed.target, &launch_args, parsed.elevated);
            0
        }
        Err(err) if err.kind() == io::ErrorKind::PermissionDenied && !parsed.elevated => {
            if let Ok(params) = build_elevated_args(&parsed)
                && crate::platform::shell_execute(self_exe.as_os_str(), Some(&params), true)
            {
                0
            } else {
                log_apply_error(&format!(
                    "需要管理员权限替换目标文件，提权取消或失败：{err}"
                ));
                let _ = Command::new(&parsed.target).spawn();
                1
            }
        }
        Err(err) => {
            log_apply_error(&format!(
                "替换 {}（版本 {}）失败：{err}",
                parsed.target.display(),
                parsed.version
            ));
            let _ = Command::new(&parsed.target).spawn();
            1
        }
    }
}

/// 把 `source` 原子替换到 `target`（复制校验 → 备份 `.old` → 重命名 `.new` → 尽力清理 `.old`）。
pub fn replace_executable(source: &Path, target: &Path) -> io::Result<()> {
    if let Some(parent) = target.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let staged = append_ext(target, ".new");
    let backup = append_ext(target, ".old");

    let source_bytes = fs::read(source)?;
    let source_sha = signature::sha256_hex(&source_bytes);
    fs::write(&staged, &source_bytes)?;
    let staged_bytes = fs::read(&staged)?;
    if signature::sha256_hex(&staged_bytes) != source_sha {
        let _ = fs::remove_file(&staged);
        return Err(io::Error::new(
            io::ErrorKind::InvalidData,
            "复制后的临时文件 SHA-256 校验不一致",
        ));
    }

    let mut had_target = false;
    if target.exists() {
        let _ = fs::remove_file(&backup);
        retry_fs(|| fs::rename(target, &backup), 12)?;
        had_target = true;
    }

    if let Err(err) = retry_fs(|| fs::rename(&staged, target), 6) {
        if had_target {
            let _ = fs::rename(&backup, target);
        }
        let _ = fs::remove_file(&staged);
        return Err(err);
    }

    let _ = fs::remove_file(&backup);
    Ok(())
}

fn retry_fs(mut op: impl FnMut() -> io::Result<()>, attempts: usize) -> io::Result<()> {
    let mut last = None;
    for idx in 0..attempts {
        match op() {
            Ok(()) => return Ok(()),
            Err(err) if err.kind() == io::ErrorKind::PermissionDenied => return Err(err),
            Err(err) => {
                last = Some(err);
                let delay = Duration::from_millis((100 + idx as u64 * 50).min(350));
                thread::sleep(delay);
            }
        }
    }
    Err(last.unwrap_or_else(|| io::Error::other("重命名重试耗尽")))
}

fn append_ext(path: &Path, suffix: &str) -> PathBuf {
    let mut raw = path.as_os_str().to_os_string();
    raw.push(suffix);
    PathBuf::from(raw)
}

fn wait_for_process(pid: u32, timeout: Duration) {
    // SAFETY: 仅申请 SYNCHRONIZE 权限以等待进程结束，用完立即 CloseHandle。
    let handle = unsafe { OpenProcess(SYNCHRONIZE, 0, pid) };
    if handle == 0 {
        return;
    }
    let deadline = Instant::now() + timeout;
    loop {
        let remaining = deadline
            .saturating_duration_since(Instant::now())
            .as_millis()
            .min(500) as u32;
        // SAFETY: `handle` 为有效进程句柄。
        let status = unsafe { WaitForSingleObject(handle, remaining) };
        if status == WAIT_OBJECT_0 || status != WAIT_TIMEOUT || Instant::now() >= deadline {
            break;
        }
    }
    // SAFETY: 关闭上方 OpenProcess 返回的句柄。
    unsafe { CloseHandle(handle) };
}

fn quote_win_arg(arg: &str) -> String {
    if !arg.contains([' ', '\t', '"']) {
        return arg.to_string();
    }
    let mut out = String::from("\"");
    let mut backslashes = 0usize;
    for ch in arg.chars() {
        match ch {
            '\\' => backslashes += 1,
            '"' => {
                out.extend(std::iter::repeat_n('\\', backslashes * 2 + 1));
                out.push('"');
                backslashes = 0;
            }
            _ => {
                out.extend(std::iter::repeat_n('\\', backslashes));
                backslashes = 0;
                out.push(ch);
            }
        }
    }
    out.extend(std::iter::repeat_n('\\', backslashes * 2));
    out.push('"');
    out
}

fn build_elevated_args(parsed: &ApplyArgs) -> Result<OsString, ()> {
    let mut parts = vec![
        "--apply-update".to_string(),
        "--target".to_string(),
        quote_win_arg(&parsed.target.to_string_lossy()),
        "--pid".to_string(),
        "0".to_string(),
        "--version".to_string(),
        quote_win_arg(&parsed.version),
        "--elevated".to_string(),
    ];
    if parsed.relaunch_hidden {
        parts.push("--relaunch-hidden".to_string());
    }
    Ok(OsString::from(parts.join(" ")))
}

fn launch_target(target: &Path, args: &[String], try_deelevate: bool) {
    if try_deelevate && launch_as_shell_user(target, args) {
        return;
    }
    let mut cmd = Command::new(target);
    cmd.args(args);
    let _ = cmd.spawn();
}

/// 当更新助手曾通过 UAC 提权时，借 Shell（explorer.exe）令牌以标准权限启动新版 Rutools，
/// 防止新版带管理员权限导致无法接受资源管理器拖放。
fn launch_as_shell_user(target: &Path, args: &[String]) -> bool {
    // SAFETY: 所有 Win32 句柄均判零并在退出前关闭，字符串缓冲区存活至调用返回。
    unsafe {
        let shell_hwnd = GetShellWindow();
        if shell_hwnd == 0 {
            return false;
        }
        let mut shell_pid = 0u32;
        GetWindowThreadProcessId(shell_hwnd, &mut shell_pid);
        if shell_pid == 0 {
            return false;
        }
        let proc_handle = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, shell_pid);
        if proc_handle == 0 {
            return false;
        }
        let mut token = 0isize;
        let ok_token = OpenProcessToken(proc_handle, TOKEN_DUPLICATE, &mut token);
        CloseHandle(proc_handle);
        if ok_token == 0 || token == 0 {
            return false;
        }
        let mut primary = 0isize;
        let ok_dup = DuplicateTokenEx(
            token,
            TOKEN_ASSIGN_PRIMARY | TOKEN_DUPLICATE | TOKEN_QUERY,
            std::ptr::null(),
            SECURITY_IMPERSONATION,
            TOKEN_PRIMARY,
            &mut primary,
        );
        CloseHandle(token);
        if ok_dup == 0 || primary == 0 {
            return false;
        }

        let app_w: Vec<u16> = target
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        let mut cmdline = quote_win_arg(&target.to_string_lossy());
        for arg in args {
            cmdline.push(' ');
            cmdline.push_str(&quote_win_arg(arg));
        }
        let mut cmd_w: Vec<u16> = cmdline.encode_utf16().chain(std::iter::once(0)).collect();
        let dir_w: Option<Vec<u16>> = target.parent().map(|p| {
            p.as_os_str()
                .encode_wide()
                .chain(std::iter::once(0))
                .collect()
        });
        let si = StartupInfoW {
            cb: std::mem::size_of::<StartupInfoW>() as u32,
            lp_reserved: std::ptr::null_mut(),
            lp_desktop: std::ptr::null_mut(),
            lp_title: std::ptr::null_mut(),
            dw_x: 0,
            dw_y: 0,
            dw_x_size: 0,
            dw_y_size: 0,
            dw_x_count_chars: 0,
            dw_y_count_chars: 0,
            dw_fill_attribute: 0,
            dw_flags: 0,
            w_show_window: 0,
            cb_reserved2: 0,
            lp_reserved2: std::ptr::null_mut(),
            h_std_input: 0,
            h_std_output: 0,
            h_std_error: 0,
        };
        let mut pi = ProcessInformation {
            h_process: 0,
            h_thread: 0,
            dw_process_id: 0,
            dw_thread_id: 0,
        };
        let ok = CreateProcessWithTokenW(
            primary,
            LOGON_WITH_PROFILE,
            app_w.as_ptr(),
            cmd_w.as_mut_ptr(),
            CREATE_NEW_PROCESS_GROUP,
            std::ptr::null(),
            dir_w.as_ref().map_or(std::ptr::null(), |d| d.as_ptr()),
            &si,
            &mut pi,
        );
        if pi.h_thread != 0 {
            CloseHandle(pi.h_thread);
        }
        if pi.h_process != 0 {
            CloseHandle(pi.h_process);
        }
        CloseHandle(primary);
        ok != 0
    }
}

fn log_apply_error(message: &str) {
    if let Some(dir) = updates_dir() {
        let _ = fs::create_dir_all(&dir);
        let _ = fs::write(dir.join(APPLY_ERROR_FILE), message.as_bytes());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_apply_args_correctly() {
        let args = vec![
            "--target".to_string(),
            r"C:\Tools\rutools.exe".to_string(),
            "--pid".to_string(),
            "1234".to_string(),
            "--version".to_string(),
            "0.2.0".to_string(),
            "--relaunch-hidden".to_string(),
        ];
        let parsed = parse_apply_args(&args).unwrap();
        assert_eq!(parsed.target, PathBuf::from(r"C:\Tools\rutools.exe"));
        assert_eq!(parsed.pid, 1234);
        assert_eq!(parsed.version, "0.2.0");
        assert!(parsed.relaunch_hidden);
        assert!(!parsed.elevated);
    }

    #[test]
    fn replace_executable_replaces_content_and_cleans_temp_files() {
        let dir = std::env::temp_dir().join(format!("rutools-apply-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let src = dir.join("new.exe");
        let target = dir.join("rutools.exe");
        fs::write(&src, b"new-binary-v2").unwrap();
        fs::write(&target, b"old-binary-v1").unwrap();

        replace_executable(&src, &target).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"new-binary-v2");
        assert!(!append_ext(&target, ".new").exists());
        assert!(!append_ext(&target, ".old").exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn quotes_windows_arguments_with_spaces_and_backslashes() {
        assert_eq!(quote_win_arg("simple"), "simple");
        assert_eq!(
            quote_win_arg(r"C:\Program Files\Rutools\rutools.exe"),
            r#""C:\Program Files\Rutools\rutools.exe""#
        );
        assert_eq!(
            quote_win_arg(r"C:\dir with space\"),
            r#""C:\dir with space\\""#
        );
    }
}
