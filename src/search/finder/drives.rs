//! 磁盘类型、寻道惩罚（HDD/SSD）、外接总线、网络盘、云虚拟盘检测与系统空闲时间。
//!
//! 对照 `rustyfiles/crates/rf-win/src/drives.rs` 与 `indexer.rs::idle_for` 实现。

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::store::FileSettings;

const INVALID_HANDLE_VALUE: isize = -1;
const FILE_SHARE_READ_WRITE: u32 = 0x0003;
const OPEN_EXISTING: u32 = 3;
const IOCTL_STORAGE_QUERY_PROPERTY: u32 = 2_954_240;
const STORAGE_DEVICE_PROPERTY: i32 = 0;
const STORAGE_DEVICE_SEEK_PENALTY_PROPERTY: i32 = 7;
const PROPERTY_STANDARD_QUERY: i32 = 0;

#[repr(C)]
#[derive(Clone, Copy)]
struct StoragePropertyQuery {
    property_id: i32,
    query_type: i32,
    additional_parameters: [u8; 1],
}

/// `incurs_seek_penalty` 使用 `u8` 避免驱动写入非 0/1 字节时触发 Rust `bool` 未定义行为。
#[repr(C)]
#[derive(Clone, Copy, Default)]
struct DeviceSeekPenaltyDescriptor {
    version: u32,
    size: u32,
    incurs_seek_penalty: u8,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct LastInputInfo {
    cb_size: u32,
    dw_time: u32,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetLogicalDrives() -> u32;
    fn GetDriveTypeW(root: *const u16) -> u32;
    fn GetVolumeInformationW(
        root: *const u16,
        vol_name: *mut u16,
        vol_name_size: u32,
        serial: *mut u32,
        max_component_len: *mut u32,
        fs_flags: *mut u32,
        fs_name: *mut u16,
        fs_name_size: u32,
    ) -> i32;
    fn CreateFileW(
        name: *const u16,
        access: u32,
        share: u32,
        security: *const core::ffi::c_void,
        creation: u32,
        flags: u32,
        template: isize,
    ) -> isize;
    fn DeviceIoControl(
        device: isize,
        io_control_code: u32,
        in_buffer: *const core::ffi::c_void,
        in_buffer_size: u32,
        out_buffer: *mut core::ffi::c_void,
        out_buffer_size: u32,
        bytes_returned: *mut u32,
        overlapped: *mut core::ffi::c_void,
    ) -> i32;
    fn CloseHandle(handle: isize) -> i32;
    fn GetTickCount() -> u32;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetLastInputInfo(info: *mut LastInputInfo) -> i32;
}

/// 驱动器类型（对应 `GetDriveTypeW` 返回值）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DriveKind {
    Removable,
    Fixed,
    Network,
    Optical,
    RamDisk,
    Other,
}

impl DriveKind {
    fn from_win32(code: u32) -> Self {
        match code {
            2 => Self::Removable,
            3 => Self::Fixed,
            4 => Self::Network,
            5 => Self::Optical,
            6 => Self::RamDisk,
            _ => Self::Other,
        }
    }
}

/// 一个已挂载卷的基础信息。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Drive {
    pub root: PathBuf,
    pub letter: char,
    pub kind: DriveKind,
    pub fs: String,
    pub external: bool,
    pub seek_penalty: Option<bool>,
}

fn wide_str(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn from_wide(buf: &[u16]) -> String {
    let end = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..end])
}

/// 从路径中提取 ASCII 盘符（支持 `C:\`、`C:`、`\\?\C:\...`）。
pub fn drive_letter(path: &Path) -> Option<char> {
    let text = path.to_string_lossy();
    let stripped = text.strip_prefix(r"\\?\").unwrap_or(&text);
    let b = stripped.as_bytes();
    if b.len() >= 2
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && (b.len() == 2 || b[2] == b'\\' || b[2] == b'/')
    {
        Some((b[0] as char).to_ascii_uppercase())
    } else {
        None
    }
}

/// 为 Win32 API 生成支持超长路径的 UTF-16（含结尾 NUL）：
/// 普通绝对路径补 `\\?\`，UNC 路径补 `\\?\UNC\`。
pub fn long_path(path: &Path) -> Vec<u16> {
    let s = path.to_string_lossy();
    if s.starts_with(r"\\?\") {
        return wide_str(&s);
    }
    let normalized = s.replace('/', "\\");
    if let Some(unc) = normalized.strip_prefix(r"\\") {
        wide_str(&format!(r"\\?\UNC\{unc}"))
    } else if normalized.len() >= 2
        && normalized.as_bytes()[0].is_ascii_alphabetic()
        && normalized.as_bytes()[1] == b':'
    {
        let body = if normalized.len() == 2 {
            format!(r"\\?\{normalized}\")
        } else {
            format!(r"\\?\{normalized}")
        };
        wide_str(&body)
    } else {
        wide_str(&normalized)
    }
}

fn storage_query(letter: char, property_id: i32, out: &mut [u8]) -> Option<usize> {
    let dev = wide_str(&format!(r"\\.\{letter}:"));
    // SAFETY: dev 以 0 结尾；access=0 仅用于查询存储设备属性，不需要管理员权限。
    let h = unsafe {
        CreateFileW(
            dev.as_ptr(),
            0,
            FILE_SHARE_READ_WRITE,
            std::ptr::null(),
            OPEN_EXISTING,
            0,
            0,
        )
    };
    if h == INVALID_HANDLE_VALUE {
        return None;
    }
    let query = StoragePropertyQuery {
        property_id,
        query_type: PROPERTY_STANDARD_QUERY,
        additional_parameters: [0],
    };
    let mut got = 0u32;
    // SAFETY: h 为有效句柄，query 与 out 指针和长度有效。
    let ok = unsafe {
        DeviceIoControl(
            h,
            IOCTL_STORAGE_QUERY_PROPERTY,
            (&query as *const StoragePropertyQuery).cast(),
            std::mem::size_of::<StoragePropertyQuery>() as u32,
            out.as_mut_ptr().cast(),
            out.len() as u32,
            &mut got,
            std::ptr::null_mut(),
        )
    };
    // SAFETY: 句柄由 CreateFileW 返回，仅在此处关闭一次。
    unsafe {
        CloseHandle(h);
    }
    (ok != 0).then_some(got as usize)
}

/// 判断驱动器是否位于外接总线：IEEE 1394(4)、USB(7)、SD(12)、MMC(13)。
pub fn external_bus(letter: char) -> bool {
    let mut buf = [0u8; 1024];
    let Some(got) = storage_query(
        letter.to_ascii_uppercase(),
        STORAGE_DEVICE_PROPERTY,
        &mut buf,
    ) else {
        return false;
    };
    if got < 32 {
        return false;
    }
    let bus = u32::from_le_bytes(buf[28..32].try_into().unwrap_or([0; 4]));
    matches!(bus, 4 | 7 | 12 | 13)
}

/// 查询 `path` 所在磁盘是否存在寻道惩罚（机械盘 HDD 返回 `Some(true)`，SSD 返回 `Some(false)`）。
pub fn seek_penalty(path: &Path) -> Option<bool> {
    let letter = drive_letter(path)?;
    let mut buf = [0u8; std::mem::size_of::<DeviceSeekPenaltyDescriptor>()];
    let got = storage_query(letter, STORAGE_DEVICE_SEEK_PENALTY_PROPERTY, &mut buf)?;
    if got < std::mem::size_of::<DeviceSeekPenaltyDescriptor>() {
        return None;
    }
    // SAFETY: 已检查返回字节数不小于结构体大小，且字段全为整数/u8，无有效值约束问题。
    let desc =
        unsafe { std::ptr::read_unaligned(buf.as_ptr().cast::<DeviceSeekPenaltyDescriptor>()) };
    Some(desc.incurs_seek_penalty != 0)
}

/// 判断路径是否位于网络共享或映射网络驱动器上。
pub fn is_network_path(path: &Path) -> bool {
    let s = path.to_string_lossy();
    if (s.starts_with(r"\\") && !s.starts_with(r"\\?\"))
        || s.to_ascii_lowercase().starts_with(r"\\?\unc\")
    {
        return true;
    }
    let Some(letter) = drive_letter(path) else {
        return false;
    };
    let root = wide_str(&format!(r"{letter}:\"));
    // SAFETY: root 以 0 结尾。
    unsafe { GetDriveTypeW(root.as_ptr()) == 4 }
}

/// 枚举本机 C..=Z 已挂载且存在的卷（跳过 A:/B: 避免旧设备软驱探针卡顿）。
pub fn list_drives() -> Vec<Drive> {
    // SAFETY: 无参数 Win32 查询。
    let mask = unsafe { GetLogicalDrives() };
    let mut out = Vec::new();
    for idx in 2..26u32 {
        if mask & (1 << idx) == 0 {
            continue;
        }
        let letter = (b'A' + idx as u8) as char;
        let root_str = format!(r"{letter}:\");
        let root_w = wide_str(&root_str);
        // SAFETY: root_w 以 0 结尾。
        let kind = DriveKind::from_win32(unsafe { GetDriveTypeW(root_w.as_ptr()) });
        if kind == DriveKind::Other {
            continue;
        }
        let mut fs_buf = [0u16; 64];
        // SAFETY: root_w 以 0 结尾，fs_buf 可写且长度传入正确。
        let ok = unsafe {
            GetVolumeInformationW(
                root_w.as_ptr(),
                std::ptr::null_mut(),
                0,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                fs_buf.as_mut_ptr(),
                fs_buf.len() as u32,
            )
        };
        let fs = if ok != 0 {
            from_wide(&fs_buf)
        } else {
            String::new()
        };
        let root = PathBuf::from(root_str);
        let external = kind == DriveKind::Fixed && external_bus(letter);
        let seek_penalty = if kind == DriveKind::Fixed {
            seek_penalty(&root)
        } else {
            None
        };
        out.push(Drive {
            root,
            letter,
            kind,
            fs,
            external,
            seek_penalty,
        });
    }
    out
}

/// 供设置页展示的可选本地盘符列表（包含所有存在根目录的 C..=Z 固定盘）。
pub fn drive_roots() -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = list_drives()
        .into_iter()
        .filter(|d| d.kind == DriveKind::Fixed && d.root.is_dir())
        .map(|d| d.root)
        .collect();
    if out.is_empty() {
        for letter in b'C'..=b'Z' {
            let root = PathBuf::from(format!("{}:\\", letter as char));
            if root.is_dir() {
                out.push(root);
            }
        }
    }
    out
}

/// 判断是否应由默认自动索引纳入：内置、固定、NTFS/ReFS（对齐 `rustyfiles::indexed_by_itself`）。
pub fn indexed_by_itself(d: &Drive) -> bool {
    d.kind == DriveKind::Fixed
        && !d.external
        && matches!(d.fs.to_ascii_uppercase().as_str(), "NTFS" | "REFS")
}

/// 判断是否类似虚拟云盘（如 Google Drive for Desktop 挂载的内置非 NTFS/ReFS 固定卷）。
pub fn looks_like_cloud(d: &Drive) -> bool {
    d.kind == DriveKind::Fixed
        && !d.external
        && !d.fs.is_empty()
        && !matches!(d.fs.to_ascii_uppercase().as_str(), "NTFS" | "REFS")
}

/// 自动索引的本地盘根目录列表；`hard_drives = false` 时排除机械盘（HDD）。
pub fn local_roots(hard_drives: bool) -> Vec<PathBuf> {
    list_drives()
        .into_iter()
        .filter(indexed_by_itself)
        .filter(|d| hard_drives || d.seek_penalty != Some(true))
        .map(|d| d.root)
        .collect()
}

/// 判断路径是否对应虚拟云盘根卷。
pub fn is_cloud_drive(root: &Path) -> bool {
    list_drives()
        .iter()
        .any(|d| d.root == root && looks_like_cloud(d))
}

/// 根据设置解析需要索引的根目录列表：
/// `scopes` 为空时走 `local_roots(index_hard_drives)`；非空时显式指定的盘符/目录一律接受。
pub fn roots_for_settings(settings: &FileSettings) -> Vec<PathBuf> {
    if settings.scopes.is_empty() {
        return local_roots(settings.index_hard_drives);
    }
    let mut out: Vec<PathBuf> = Vec::new();
    for scope in &settings.scopes {
        let trimmed = scope.trim();
        if trimmed.is_empty() {
            continue;
        }
        let path = PathBuf::from(trimmed);
        if path.is_dir() && !out.contains(&path) {
            out.push(path);
        }
    }
    out
}

/// 距离上次键鼠输入的空闲时长。
pub fn idle_for() -> Duration {
    let mut li = LastInputInfo {
        cb_size: std::mem::size_of::<LastInputInfo>() as u32,
        dw_time: 0,
    };
    // SAFETY: li 为完整栈结构且 cb_size 已正确设置。
    if unsafe { GetLastInputInfo(&mut li) } == 0 {
        return Duration::MAX;
    }
    // SAFETY: GetTickCount 无参数且回绕安全。
    let tick = unsafe { GetTickCount() };
    Duration::from_millis(tick.wrapping_sub(li.dw_time) as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fake_drive(kind: DriveKind, fs: &str, external: bool, seek_penalty: Option<bool>) -> Drive {
        Drive {
            root: PathBuf::from(r"G:\"),
            letter: 'G',
            kind,
            fs: fs.to_string(),
            external,
            seek_penalty,
        }
    }

    #[test]
    fn external_disk_is_not_indexed_by_itself() {
        assert!(indexed_by_itself(&fake_drive(
            DriveKind::Fixed,
            "NTFS",
            false,
            Some(false)
        )));
        assert!(indexed_by_itself(&fake_drive(
            DriveKind::Fixed,
            "ReFS",
            false,
            None
        )));
        // 外接 USB 硬盘虽被 Windows 报为 Fixed，但默认不自动索引以免阻碍安全弹出。
        assert!(!indexed_by_itself(&fake_drive(
            DriveKind::Fixed,
            "NTFS",
            true,
            Some(false)
        )));
        assert!(!indexed_by_itself(&fake_drive(
            DriveKind::Removable,
            "NTFS",
            false,
            None
        )));
        assert!(!indexed_by_itself(&fake_drive(
            DriveKind::Fixed,
            "exFAT",
            false,
            None
        )));
        assert!(!indexed_by_itself(&fake_drive(
            DriveKind::Network,
            "NTFS",
            false,
            None
        )));
    }

    #[test]
    fn only_internal_fixed_non_ntfs_counts_as_cloud_drive() {
        assert!(looks_like_cloud(&fake_drive(
            DriveKind::Fixed,
            "FAT32",
            false,
            None
        )));
        assert!(!looks_like_cloud(&fake_drive(
            DriveKind::Fixed,
            "NTFS",
            false,
            None
        )));
        assert!(!looks_like_cloud(&fake_drive(
            DriveKind::Fixed,
            "ReFS",
            false,
            None
        )));
        assert!(!looks_like_cloud(&fake_drive(
            DriveKind::Fixed,
            "exFAT",
            true,
            None
        )));
        assert!(!looks_like_cloud(&fake_drive(
            DriveKind::Removable,
            "FAT32",
            false,
            None
        )));
        assert!(!looks_like_cloud(&fake_drive(
            DriveKind::Network,
            "NTFS",
            false,
            None
        )));
        assert!(!looks_like_cloud(&fake_drive(
            DriveKind::Fixed,
            "",
            false,
            None
        )));
    }

    #[test]
    fn drive_letter_and_long_path_handle_variants() {
        assert_eq!(drive_letter(Path::new(r"C:\")), Some('C'));
        assert_eq!(drive_letter(Path::new(r"d:/docs/a.txt")), Some('D'));
        assert_eq!(drive_letter(Path::new(r"\\?\E:\work")), Some('E'));
        assert_eq!(drive_letter(Path::new(r"\\nas\share\a.txt")), None);
        assert_eq!(drive_letter(Path::new("relative.txt")), None);

        let lp = String::from_utf16_lossy(&long_path(Path::new(r"C:\tmp\a.txt")));
        assert_eq!(lp, "\\\\?\\C:\\tmp\\a.txt\0");
        let unc = String::from_utf16_lossy(&long_path(Path::new(r"\\nas\share\a.txt")));
        assert_eq!(unc, "\\\\?\\UNC\\nas\\share\\a.txt\0");
        assert!(is_network_path(Path::new(r"\\nas\share\a.txt")));
        assert!(!is_network_path(Path::new(r"C:\Windows")));
    }

    #[test]
    fn detects_c_drive() {
        let drives = list_drives();
        assert!(
            drives.iter().any(|d| d.letter == 'C'),
            "本机应能检测到 C: 盘"
        );
        let _ = seek_penalty(Path::new(r"C:\"));
    }
}
