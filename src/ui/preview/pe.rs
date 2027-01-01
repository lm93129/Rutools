//! 可执行文件 / 动态库信息卡：解析 PE 头得到架构，并通过 Windows 版本 API 读取版本资源。
//!
//! 只读取文件与系统版本资源，不执行目标程序。

use std::ffi::c_void;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

use super::state::PreviewBody;

const MAX_VERSION_INFO_BYTES: u32 = 4 * 1024 * 1024;
const MAX_TRANSLATIONS: usize = 32;

// 仓库守卫只允许 PDF 引擎引入 windows crate；这里直接链接 version.dll，保持轻量 FFI。
#[link(name = "version")]
unsafe extern "system" {
    fn GetFileVersionInfoSizeW(lptstr_filename: *const u16, lpdw_handle: *mut u32) -> u32;
    fn GetFileVersionInfoW(
        lptstr_filename: *const u16,
        dw_handle: u32,
        dw_len: u32,
        lp_data: *mut c_void,
    ) -> i32;
    fn VerQueryValueW(
        p_block: *const c_void,
        lp_sub_block: *const u16,
        lplp_buffer: *mut *mut c_void,
        pu_len: *mut u32,
    ) -> i32;
}

/// 以信息卡（而不是十六进制视图）展示的可执行文件类扩展名。
pub(super) const EXTENSIONS: &[&str] = &[
    "exe", "dll", "sys", "ocx", "cpl", "scr", "drv", "efi", "mui", "ax",
];

pub(super) fn is_pe_name(name: &str) -> bool {
    EXTENSIONS.contains(&super::extension_lower(name).as_str())
}

pub(super) fn load(path: &Path, name: &str) -> PreviewBody {
    let ext = super::extension_lower(name);
    let mut rows = vec![
        (
            "类型".to_string(),
            format!("{}（{}）", type_label(&ext), ext.to_ascii_uppercase()),
        ),
        ("路径".to_string(), path.to_string_lossy().into_owned()),
    ];
    match pe_arch(path) {
        Some(arch) => rows.push(("架构".to_string(), arch)),
        None => {
            rows.push((
                "说明".to_string(),
                "无法解析 PE 头，可能不是有效的 Windows 可执行文件；按 Enter 用默认应用打开。"
                    .to_string(),
            ));
            return PreviewBody::Info { rows };
        }
    }
    if let Some(info) = version_info(path) {
        for (label, value) in [
            ("文件说明", info.description),
            ("产品名称", info.product_name),
            ("文件版本", info.file_version),
            ("产品版本", info.product_version),
            ("公司名称", info.company),
            ("版权信息", info.copyright),
        ] {
            if !value.is_empty() {
                rows.push((label.to_string(), value));
            }
        }
    }
    PreviewBody::Info { rows }
}

fn type_label(ext: &str) -> &'static str {
    match ext {
        "exe" => "应用程序",
        "dll" => "动态链接库",
        "sys" => "系统驱动",
        "ocx" | "ax" => "ActiveX 控件",
        "cpl" => "控制面板项",
        "scr" => "屏幕保护程序",
        "drv" => "驱动程序",
        "efi" => "EFI 应用程序",
        "mui" => "多语言资源",
        _ => "可执行文件",
    }
}

/// 从 DOS 头找到 PE 头并读取 Machine 字段；非 PE 文件返回 None。
fn pe_arch(path: &Path) -> Option<String> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut dos = [0u8; 64];
    file.read_exact(&mut dos).ok()?;
    if &dos[..2] != b"MZ" {
        return None;
    }
    let offset = u32::from_le_bytes(dos[0x3c..0x40].try_into().ok()?) as u64;
    file.seek(SeekFrom::Start(offset)).ok()?;
    let mut header = [0u8; 6];
    file.read_exact(&mut header).ok()?;
    if &header[..4] != b"PE\0\0" {
        return None;
    }
    Some(machine_name(u16::from_le_bytes([header[4], header[5]])))
}

fn machine_name(machine: u16) -> String {
    match machine {
        0x014c => "x86".to_string(),
        0x8664 => "x64".to_string(),
        0xaa64 => "ARM64".to_string(),
        0xa641 => "ARM64EC".to_string(),
        0x01c0 => "ARM".to_string(),
        0x01c4 => "ARMv7".to_string(),
        0x0200 => "IA64".to_string(),
        other => format!("未知（0x{other:04X}）"),
    }
}

#[derive(Default)]
struct VersionInfo {
    description: String,
    product_name: String,
    file_version: String,
    product_version: String,
    company: String,
    copyright: String,
}

const STRING_KEYS: &[&str] = &[
    "FileDescription",
    "ProductName",
    "FileVersion",
    "ProductVersion",
    "CompanyName",
    "LegalCopyright",
];

/// 读取 VS_VERSIONINFO：优先字符串表，缺失时退回 VS_FIXEDFILEINFO 的数字版本。
fn version_info(path: &Path) -> Option<VersionInfo> {
    let wide = crate::platform::extended_wide_path(path);
    let mut handle = 0u32;
    // SAFETY: wide 是以 NUL 结尾的 UTF-16 路径，handle 是可写的局部变量。
    let size = unsafe { GetFileVersionInfoSizeW(wide.as_ptr(), &mut handle) };
    if size == 0 || size > MAX_VERSION_INFO_BYTES {
        return None;
    }
    // 用 u32 分配以保证 VS_FIXEDFILEINFO 指针所需的 4 字节对齐。
    let mut buffer = vec![0u32; (size as usize).div_ceil(4)];
    // SAFETY: buffer 至少 size 字节且按 4 字节对齐，路径 NUL 结尾。
    let loaded = unsafe {
        GetFileVersionInfoW(wide.as_ptr(), 0, size, buffer.as_mut_ptr().cast::<c_void>())
    };
    if loaded == 0 {
        return None;
    }

    let mut translations = query_translations(&buffer);
    if translations.is_empty() {
        translations.push((0x0409, 0x04b0));
    }
    let mut info = VersionInfo::default();
    for (lang, codepage) in translations.into_iter().take(MAX_TRANSLATIONS) {
        for key in STRING_KEYS {
            let sub = format!("\\StringFileInfo\\{lang:04x}{codepage:04x}\\{key}");
            if let Some(value) = query_string(&buffer, &sub) {
                set_field(&mut info, key, value);
            }
        }
        if !info.description.is_empty()
            && !info.product_name.is_empty()
            && !info.file_version.is_empty()
            && !info.product_version.is_empty()
            && !info.company.is_empty()
            && !info.copyright.is_empty()
        {
            break;
        }
    }
    if let Some((major, minor, patch, build)) = fixed_version(&buffer) {
        let version = format!("{major}.{minor}.{patch}.{build}");
        if info.file_version.is_empty() {
            info.file_version = version.clone();
        }
        if info.product_version.is_empty() {
            info.product_version = version;
        }
    }
    Some(info)
}

fn set_field(info: &mut VersionInfo, key: &str, value: String) {
    let slot = match key {
        "FileDescription" => &mut info.description,
        "ProductName" => &mut info.product_name,
        "FileVersion" => &mut info.file_version,
        "ProductVersion" => &mut info.product_version,
        "CompanyName" => &mut info.company,
        "LegalCopyright" => &mut info.copyright,
        _ => return,
    };
    if slot.is_empty() {
        *slot = value;
    }
}

/// 查询版本块中的子项，返回指向块内数据的指针与长度。
fn query(buffer: &[u32], sub: &str) -> Option<(*const u8, u32)> {
    let wide: Vec<u16> = sub.encode_utf16().chain(std::iter::once(0)).collect();
    let mut pointer: *mut c_void = std::ptr::null_mut();
    let mut len = 0u32;
    // SAFETY: buffer 是有效的版本信息块，wide 是以 NUL 结尾的 UTF-16 查询路径，输出指针与长度均为可写局部变量。
    let ok = unsafe {
        VerQueryValueW(
            buffer.as_ptr().cast::<c_void>(),
            wide.as_ptr(),
            &mut pointer,
            &mut len,
        )
    };
    if ok == 0 || pointer.is_null() || len == 0 {
        return None;
    }
    Some((pointer.cast::<u8>(), len))
}

/// 读取翻译表（语言、代码页）；长度按字节给出。
fn query_translations(buffer: &[u32]) -> Vec<(u16, u16)> {
    let Some((pointer, len)) = query(buffer, "\\VarFileInfo\\Translation") else {
        return Vec::new();
    };
    let available = available_bytes(buffer, pointer);
    let bytes = (len as usize).min(available);
    let count = (bytes / 4).min(MAX_TRANSLATIONS);
    if count == 0 {
        return Vec::new();
    }
    // SAFETY: pointer 指向 buffer 内至少 bytes 字节的数据（由 available 限制），按 u8 读取无对齐要求。
    let raw = unsafe { std::slice::from_raw_parts(pointer, count * 4) };
    raw.as_chunks::<4>()
        .0
        .iter()
        .map(|chunk| {
            (
                u16::from_ne_bytes([chunk[0], chunk[1]]),
                u16::from_ne_bytes([chunk[2], chunk[3]]),
            )
        })
        .collect()
}

/// 读取字符串表项；VerQueryValue 返回的字符串长度按字符计，按 len 与剩余字节数双重截断并扫描到 NUL。
fn query_string(buffer: &[u32], sub: &str) -> Option<String> {
    let (pointer, len) = query(buffer, sub)?;
    let available = available_bytes(buffer, pointer);
    let max_chars = (len as usize).min(available / 2).min(1024);
    if max_chars == 0 {
        return None;
    }
    // SAFETY: pointer 指向 buffer 内可读区域，max_chars 按剩余字节数截断，按 u8 读取无对齐要求。
    let raw = unsafe { std::slice::from_raw_parts(pointer, max_chars * 2) };
    let mut chars = Vec::with_capacity(max_chars);
    for chunk in raw.as_chunks::<2>().0 {
        let unit = u16::from_ne_bytes([chunk[0], chunk[1]]);
        if unit == 0 {
            break;
        }
        chars.push(unit);
    }
    let text = String::from_utf16_lossy(&chars).trim().to_string();
    (!text.is_empty()).then_some(text)
}

fn available_bytes(buffer: &[u32], pointer: *const u8) -> usize {
    let base = buffer.as_ptr() as usize;
    let at = pointer as usize;
    if at < base {
        return 0;
    }
    let total = buffer.len().saturating_mul(4);
    total.saturating_sub(at - base)
}

/// 读取 VS_FIXEDFILEINFO 的四个版本字段（偏移见结构定义：FileVersionMS/LS、ProductVersionMS/LS）。
fn fixed_version(buffer: &[u32]) -> Option<(u16, u16, u16, u16)> {
    let (pointer, len) = query(buffer, "\\")?;
    if len < 24 || available_bytes(buffer, pointer) < 24 {
        return None;
    }
    // SAFETY: pointer 指向 buffer 内至少 24 字节、按 4 字节对齐的 VS_FIXEDFILEINFO。
    let read =
        |offset: usize| unsafe { std::ptr::read_unaligned(pointer.add(offset).cast::<u32>()) };
    let signature = read(0);
    if signature != 0xFEEF04BD {
        return None;
    }
    let file_ms = read(8);
    let file_ls = read(12);
    if file_ms == 0 && file_ls == 0 {
        return None;
    }
    Some((
        (file_ms >> 16) as u16,
        (file_ms & 0xffff) as u16,
        (file_ls >> 16) as u16,
        (file_ls & 0xffff) as u16,
    ))
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use super::*;

    #[test]
    fn recognizes_pe_extensions() {
        assert!(is_pe_name("setup.EXE"));
        assert!(is_pe_name("kernel32.dll"));
        assert!(!is_pe_name("cert.pem"));
        assert!(!is_pe_name("archive.zip"));
    }

    #[test]
    fn machine_names_cover_common_architectures() {
        assert_eq!(machine_name(0x8664), "x64");
        assert_eq!(machine_name(0x014c), "x86");
        assert_eq!(machine_name(0xaa64), "ARM64");
        assert!(machine_name(0x1234).contains("0x1234"));
    }

    #[test]
    fn pe_arch_reads_current_test_executable() {
        let exe = std::env::current_exe().unwrap();
        let arch = pe_arch(&exe).expect("测试程序本身是 PE 文件");
        assert!(!arch.is_empty());
    }

    #[test]
    fn non_pe_file_gets_explanation_instead_of_version() {
        let dir = std::env::temp_dir().join(format!("rt-preview-pe-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let fake = dir.join("fake.exe");
        std::fs::write(&fake, b"not a pe file").unwrap();
        let state = super::super::state::load(&fake);
        match state.body {
            PreviewBody::Info { rows } => {
                assert!(
                    rows.iter()
                        .any(|(k, v)| k == "类型" && v.contains("应用程序"))
                );
                assert!(
                    rows.iter()
                        .any(|(k, v)| k == "说明" && v.contains("无法解析 PE 头"))
                );
            }
            _ => panic!("exe 应走信息卡"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn version_info_of_current_test_executable_can_be_read() {
        let exe = std::env::current_exe().unwrap();
        // 测试程序可能没有版本资源；只要能不崩溃地返回即可。
        if let Some(info) = version_info(&exe) {
            assert!(info.description.is_empty() || !info.description.contains('\0'));
        }
        let _: PathBuf = exe;
    }

    #[test]
    fn version_info_reads_windows_system_library() {
        let dll = Path::new(r"C:\Windows\System32\kernel32.dll");
        if !dll.exists() {
            return;
        }
        let info = version_info(dll).expect("kernel32.dll 应带版本资源");
        let has_version = !info.file_version.is_empty() || !info.product_version.is_empty();
        assert!(has_version, "应能从字符串表或 VS_FIXEDFILEINFO 读到版本号");
        let has_text = !info.description.is_empty()
            || !info.product_name.is_empty()
            || !info.company.is_empty();
        assert!(has_text, "应能读到至少一个字符串字段");
    }

    #[test]
    fn available_bytes_rejects_pointer_before_buffer() {
        let buffer = [0u32; 8];
        let before = (buffer.as_ptr() as usize - 4) as *const u8;
        assert_eq!(available_bytes(&buffer, before), 0);
        let inside = buffer.as_ptr().cast::<u8>().wrapping_add(8);
        assert_eq!(available_bytes(&buffer, inside), 24);
        let after = buffer.as_ptr().cast::<u8>().wrapping_add(64);
        assert_eq!(available_bytes(&buffer, after), 0);
    }

    #[test]
    fn version_info_reads_extended_prefix_system_library() {
        let dll = Path::new(r"\\?\C:\Windows\System32\kernel32.dll");
        if !dll.exists() {
            return;
        }
        let info = version_info(dll).expect("扩展路径 kernel32.dll 应带版本资源");
        assert!(!info.file_version.is_empty() || !info.product_version.is_empty());
    }
}
