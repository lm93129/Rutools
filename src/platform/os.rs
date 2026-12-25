//! Windows 系统版本探测、平台摘要格式化、最低版本检查与错误提示框。
//!
//! 使用 `ntdll::RtlGetVersion` 读取真实内核版本，避免 `GetVersionExW` 在缺少
//! 应用 manifest 时受兼容伪装（Version Lie）影响而将 Win10/11 误报为 6.2.9200。

use std::ffi::OsStr;
use std::sync::OnceLock;

use super::{Hwnd, wide};

const STATUS_SUCCESS: i32 = 0;
const VER_NT_WORKSTATION: u8 = 1;
const MB_OK: u32 = 0x0000_0000;
const MB_ICONERROR: u32 = 0x0000_0010;

/// 对应 Win32/NT `RTL_OSVERSIONINFOEXW`（总大小 284 字节）。
#[repr(C)]
#[derive(Clone, Copy)]
struct RtlOsVersionInfoExW {
    dw_os_version_info_size: u32,
    dw_major_version: u32,
    dw_minor_version: u32,
    dw_build_number: u32,
    dw_platform_id: u32,
    sz_csd_version: [u16; 128],
    w_service_pack_major: u16,
    w_service_pack_minor: u16,
    w_suite_mask: u16,
    w_product_type: u8,
    w_reserved: u8,
}

#[link(name = "ntdll")]
unsafe extern "system" {
    fn RtlGetVersion(info: *mut RtlOsVersionInfoExW) -> i32;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn MessageBoxW(hwnd: Hwnd, text: *const u16, caption: *const u16, flags: u32) -> i32;
}

/// 操作系统真实内核版本与产品类型。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OsVersion {
    pub major: u32,
    pub minor: u32,
    pub build: u32,
    pub is_server: bool,
}

impl OsVersion {
    /// 返回对应的 Windows 市场名；无法识别时返回 `None`。
    pub fn market_name(self) -> Option<&'static str> {
        if self.is_server {
            match (self.major, self.minor) {
                (10, _) if self.build >= 26100 => Some("Windows Server 2025"),
                (10, _) if self.build >= 20348 => Some("Windows Server 2022"),
                (10, _) if self.build >= 17763 => Some("Windows Server 2019"),
                (10, _) => Some("Windows Server 2016"),
                (6, 3) => Some("Windows Server 2012 R2"),
                (6, 2) => Some("Windows Server 2012"),
                (6, 1) => Some("Windows Server 2008 R2"),
                (6, 0) => Some("Windows Server 2008"),
                _ => None,
            }
        } else {
            match (self.major, self.minor) {
                (10, _) if self.build >= 22000 => Some("Windows 11"),
                (10, _) => Some("Windows 10"),
                (6, 3) => Some("Windows 8.1"),
                (6, 2) => Some("Windows 8"),
                (6, 1) => Some("Windows 7"),
                (6, 0) => Some("Windows Vista"),
                (5, 1) => Some("Windows XP"),
                _ => None,
            }
        }
    }

    /// 供设备信息等详情页展示的完整版本标签。
    pub fn detailed_label(self) -> String {
        match self.market_name() {
            Some(name) => format!(
                "{name}（内核 {}.{}.{}）",
                self.major, self.minor, self.build
            ),
            None => format!("Windows（未知版本 {}.{}）", self.major, self.minor),
        }
    }

    /// 是否满足 Rutools 最低运行要求（Windows 10 / 11 及同代 Server 内核）。
    pub fn is_supported(self) -> bool {
        self.major >= 10
    }
}

/// 读取当前 Windows 真实内核版本（进程级缓存）。
pub fn os_version() -> Option<OsVersion> {
    static CACHED: OnceLock<Option<OsVersion>> = OnceLock::new();
    *CACHED.get_or_init(query_os_version)
}

fn query_os_version() -> Option<OsVersion> {
    let mut info = RtlOsVersionInfoExW {
        dw_os_version_info_size: std::mem::size_of::<RtlOsVersionInfoExW>() as u32,
        dw_major_version: 0,
        dw_minor_version: 0,
        dw_build_number: 0,
        dw_platform_id: 0,
        sz_csd_version: [0; 128],
        w_service_pack_major: 0,
        w_service_pack_minor: 0,
        w_suite_mask: 0,
        w_product_type: 0,
        w_reserved: 0,
    };
    // SAFETY: 结构体为 repr(C)，dw_os_version_info_size 已设为精确字节大小，
    // 指针指向当前栈上的有效可写缓冲区，调用期间不会释放或别名访问。
    let status = unsafe { RtlGetVersion(&mut info) };
    if status != STATUS_SUCCESS {
        return None;
    }
    Some(OsVersion {
        major: info.dw_major_version,
        minor: info.dw_minor_version,
        build: info.dw_build_number,
        is_server: info.w_product_type != VER_NT_WORKSTATION,
    })
}

/// 简短架构名称，用于关于页展示。
pub fn arch_short() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "x64",
        "x86" => "x86",
        "aarch64" => "ARM64",
        other => other,
    }
}

/// 格式化关于页「运行平台」摘要，例如 `Windows 11 (Build 26300) · x64`。
pub fn format_platform_summary(version: Option<OsVersion>, arch: &str) -> String {
    match version {
        Some(v) => match v.market_name() {
            Some(name) => format!("{name} (Build {}) · {arch}", v.build),
            None => format!(
                "Windows {}.{} (Build {}) · {arch}",
                v.major, v.minor, v.build
            ),
        },
        None => format!("Windows · {arch}"),
    }
}

/// 当前运行平台摘要（进程级缓存，供界面零分配读取）。
pub fn platform_summary() -> &'static str {
    static SUMMARY: OnceLock<String> = OnceLock::new();
    SUMMARY
        .get_or_init(|| format_platform_summary(os_version(), arch_short()))
        .as_str()
}

/// 校验系统版本是否受支持；探测失败时放行，避免误阻断启动。
pub fn check_supported_os(version: Option<OsVersion>) -> Result<(), String> {
    if let Some(v) = version
        && !v.is_supported()
    {
        return Err(format!(
            "Rutools 仅支持 Windows 10 / 11，当前系统为 {}。",
            v.detailed_label()
        ));
    }
    Ok(())
}

/// 校验当前宿主机是否满足最低系统版本要求。
pub fn ensure_supported_os() -> Result<(), String> {
    check_supported_os(os_version())
}

/// 弹出系统原生错误提示框（用于无控制台的 release GUI 启动前报错）。
pub fn show_error_dialog(title: &str, message: &str) {
    let wide_title = wide(OsStr::new(title));
    let wide_message = wide(OsStr::new(message));
    // SAFETY: wide_title 与 wide_message 均是以 NUL 结尾的有效 UTF-16 缓冲，
    // 在 MessageBoxW 返回前保持有效，hwnd 为 0 表示无父窗口。
    unsafe {
        MessageBoxW(
            0,
            wide_message.as_ptr(),
            wide_title.as_ptr(),
            MB_OK | MB_ICONERROR,
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rtl_os_version_info_ex_w_size_matches_win32_abi() {
        assert_eq!(std::mem::size_of::<RtlOsVersionInfoExW>(), 284);
    }

    #[test]
    fn formats_platform_summary_for_desktop_server_unknown_and_none() {
        let win11 = OsVersion {
            major: 10,
            minor: 0,
            build: 26300,
            is_server: false,
        };
        assert_eq!(
            format_platform_summary(Some(win11), "x64"),
            "Windows 11 (Build 26300) · x64"
        );

        let win10 = OsVersion {
            major: 10,
            minor: 0,
            build: 19045,
            is_server: false,
        };
        assert_eq!(
            format_platform_summary(Some(win10), "x64"),
            "Windows 10 (Build 19045) · x64"
        );

        let srv2022 = OsVersion {
            major: 10,
            minor: 0,
            build: 20348,
            is_server: true,
        };
        assert_eq!(
            format_platform_summary(Some(srv2022), "x64"),
            "Windows Server 2022 (Build 20348) · x64"
        );

        let srv2025 = OsVersion {
            major: 10,
            minor: 0,
            build: 26100,
            is_server: true,
        };
        assert_eq!(
            format_platform_summary(Some(srv2025), "x64"),
            "Windows Server 2025 (Build 26100) · x64"
        );

        let unknown = OsVersion {
            major: 4,
            minor: 0,
            build: 1381,
            is_server: false,
        };
        assert_eq!(
            format_platform_summary(Some(unknown), "x86"),
            "Windows 4.0 (Build 1381) · x86"
        );
        assert_eq!(format_platform_summary(None, "x64"), "Windows · x64");
    }

    #[test]
    fn checks_supported_os_versions() {
        assert!(
            check_supported_os(Some(OsVersion {
                major: 10,
                minor: 0,
                build: 19045,
                is_server: false,
            }))
            .is_ok()
        );
        assert!(
            check_supported_os(Some(OsVersion {
                major: 10,
                minor: 0,
                build: 26300,
                is_server: false,
            }))
            .is_ok()
        );
        assert!(
            check_supported_os(Some(OsVersion {
                major: 10,
                minor: 0,
                build: 20348,
                is_server: true,
            }))
            .is_ok()
        );
        assert!(check_supported_os(None).is_ok());

        for (major, minor, build) in [(6, 2, 9200), (6, 1, 7601)] {
            let err = check_supported_os(Some(OsVersion {
                major,
                minor,
                build,
                is_server: false,
            }))
            .expect_err("低版本 Windows 应被拒绝");
            assert!(err.contains("Windows 10 / 11"));
        }
    }

    #[test]
    fn probes_real_host_os_version_without_version_lie() {
        let version = os_version().expect("RtlGetVersion 应返回当前系统真实版本");
        assert!(
            version.major >= 10 && version.build >= 10240,
            "检测到异常版本（可能退化为 Version Lie）: {version:?}"
        );
        let summary = platform_summary();
        assert!(
            summary.contains(" (Build ") && summary.contains(" · "),
            "平台摘要格式不符合预期: {summary}"
        );
    }
}
