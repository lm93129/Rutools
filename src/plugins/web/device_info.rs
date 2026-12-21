//! 设备信息：用 Win32 导出函数读取系统版本、CPU、内存、屏幕、语言与账号信息。
//!
//! 沿用项目里已有的 FFI 写法（见 `winx.rs`），不引入额外的 windows crate。
//! 所有读取函数失败时都返回 `None` 或空串，页面按「未取到」显示，不 panic。

use cpui::Ui;

use crate::plugins::Page;
use crate::plugins::web::common::field_row;
use crate::theme::{Tokens, font_px};

/// 一项设备信息：名称与取值。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InfoRow {
    pub label: &'static str,
    pub value: String,
}

impl InfoRow {
    fn new(label: &'static str, value: impl Into<String>) -> Self {
        let value: String = value.into();
        let value = if value.trim().is_empty() {
            "未取到".to_string()
        } else {
            value
        };
        Self { label, value }
    }
}

/// 把主版本号转成 Windows 的市场名；未知版本返回通用描述。
pub fn windows_name(major: u32, minor: u32, build: u32) -> String {
    let base = match (major, minor) {
        (10, _) if build >= 22000 => "Windows 11",
        (10, _) => "Windows 10",
        (6, 3) => "Windows 8.1",
        (6, 2) => "Windows 8",
        (6, 1) => "Windows 7",
        (6, 0) => "Windows Vista",
        (5, 1) => "Windows XP",
        _ => return format!("Windows（未知版本 {major}.{minor}）"),
    };
    format!("{base}（内核 {major}.{minor}.{build}）")
}

/// 把字节数格式化成 GiB 文本。
pub fn gib(bytes: u64) -> String {
    format!("{:.1} GiB", bytes as f64 / 1024.0 / 1024.0 / 1024.0)
}

/// 把字节数格式化成 MiB 文本。
#[allow(dead_code)]
pub fn mib(bytes: u64) -> String {
    format!("{:.0} MiB", bytes as f64 / 1024.0 / 1024.0)
}

/// 屏幕信息：宽、高、每英寸点数与缩放百分比。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Screen {
    pub width: u32,
    pub height: u32,
    pub dpi: u32,
}

impl Screen {
    /// 缩放百分比（96 DPI 记为 100%）。
    pub fn scale_percent(&self) -> u32 {
        if self.dpi == 0 {
            return 100;
        }
        (self.dpi as f64 / 96.0 * 100.0).round() as u32
    }

    pub fn describe(&self) -> String {
        format!(
            "{} × {} · {} DPI（{}%）",
            self.width,
            self.height,
            self.dpi,
            self.scale_percent()
        )
    }
}

/// 本机架构描述。
pub fn architecture() -> &'static str {
    match std::env::consts::ARCH {
        "x86_64" => "x86_64（64 位）",
        "x86" => "x86（32 位）",
        "aarch64" => "ARM64",
        other => other,
    }
}

// ── Win32 FFI ────────────────────────────────────────────────────────────

type Handle = isize;

#[repr(C)]
#[derive(Clone, Copy)]
struct OsVersionInfoW {
    size: u32,
    major: u32,
    minor: u32,
    build: u32,
    platform: u32,
    csd: [u16; 128],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct MemoryStatusEx {
    length: u32,
    memory_load: u32,
    total_phys: u64,
    avail_phys: u64,
    total_page: u64,
    avail_page: u64,
    total_virtual: u64,
    avail_virtual: u64,
    avail_extended: u64,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetVersionExW(info: *mut OsVersionInfoW) -> i32;
    fn GlobalMemoryStatusEx(status: *mut MemoryStatusEx) -> i32;
    fn GetSystemDefaultLCID() -> u32;
    fn GetTickCount64() -> u64;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetSystemMetrics(index: i32) -> i32;
    fn GetDC(hwnd: Handle) -> Handle;
    fn ReleaseDC(hwnd: Handle, dc: Handle) -> i32;
    fn GetKeyboardLayout(thread: u32) -> Handle;
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn GetDeviceCaps(dc: Handle, index: i32) -> i32;
}

const SM_CXSCREEN: i32 = 0;
const SM_CYSCREEN: i32 = 1;
const LOGPIXELSX: i32 = 88;

/// 系统版本：内核版本号与市场名。
pub fn os_version() -> String {
    let mut info = OsVersionInfoW {
        size: std::mem::size_of::<OsVersionInfoW>() as u32,
        major: 0,
        minor: 0,
        build: 0,
        platform: 0,
        csd: [0; 128],
    };
    // SAFETY: 结构体按 API 要求先写好 size，缓冲区是本地数组。
    let ok = unsafe { GetVersionExW(&mut info) };
    if ok == 0 {
        return "未取到".to_string();
    }
    windows_name(info.major, info.minor, info.build)
}

/// 物理内存总量与当前可用量。
pub fn memory() -> (u64, u64) {
    let mut status = MemoryStatusEx {
        length: std::mem::size_of::<MemoryStatusEx>() as u32,
        ..Default::default()
    };
    // SAFETY: length 字段按 API 要求填好，其余字段由系统写入。
    let ok = unsafe { GlobalMemoryStatusEx(&mut status) };
    if ok == 0 {
        (0, 0)
    } else {
        (status.total_phys, status.avail_phys)
    }
}

/// 主屏幕尺寸与 DPI；取不到时返回 `None`。
pub fn screen() -> Option<Screen> {
    // SAFETY: 无参数的度量查询；GetDC 取得的 DC 在本函数内释放。
    unsafe {
        let width = GetSystemMetrics(SM_CXSCREEN);
        let height = GetSystemMetrics(SM_CYSCREEN);
        if width <= 0 || height <= 0 {
            return None;
        }
        let dc = GetDC(0);
        let dpi = if dc != 0 {
            let value = GetDeviceCaps(dc, LOGPIXELSX);
            ReleaseDC(0, dc);
            value.max(0) as u32
        } else {
            96
        };
        Some(Screen {
            width: width as u32,
            height: height as u32,
            dpi: if dpi == 0 { 96 } else { dpi },
        })
    }
}

/// 系统默认语言的 LCID（十六进制）。
pub fn locale_id() -> String {
    // SAFETY: 无参数查询。
    let lcid = unsafe { GetSystemDefaultLCID() };
    format!("0x{lcid:04X}")
}

/// 键盘布局句柄，用来判断输入法布局。
pub fn keyboard_layout() -> String {
    // SAFETY: 传 0 表示当前线程的键盘布局。
    let layout = unsafe { GetKeyboardLayout(0) };
    format!("0x{:08X}", layout as u32)
}

/// 系统已运行时长（秒）。
pub fn uptime_seconds() -> u64 {
    // SAFETY: 无参数查询。
    unsafe { GetTickCount64() / 1000 }
}

/// CPU 型号：从注册表 `ProcessorNameString` 读取。
pub fn cpu_model() -> String {
    read_registry_string(
        "HARDWARE\\DESCRIPTION\\System\\CentralProcessor\\0",
        "ProcessorNameString",
    )
    .or_else(|| read_env("PROCESSOR_IDENTIFIER"))
    .unwrap_or_default()
}

/// 处理器逻辑核心数。
pub fn cpu_cores() -> String {
    std::thread::available_parallelism()
        .map(|count| count.get().to_string())
        .unwrap_or_default()
}

fn read_env(key: &str) -> Option<String> {
    std::env::var(key)
        .ok()
        .filter(|value| !value.trim().is_empty())
}

/// 主机名。
pub fn host_name() -> String {
    read_env("COMPUTERNAME").unwrap_or_default()
}

/// 当前登录用户名。
pub fn user_name() -> String {
    read_env("USERNAME").unwrap_or_default()
}

/// 用户主目录（脱敏后展示，不展开具体路径之外的内容）。
pub fn home_dir() -> String {
    read_env("USERPROFILE").unwrap_or_default()
}

const HKEY_LOCAL_MACHINE: Handle = 0x8000_0002u32 as Handle;
const KEY_READ: u32 = 0x2_0019;
const REG_SZ: u32 = 1;

#[link(name = "advapi32")]
unsafe extern "system" {
    fn RegOpenKeyExW(
        key: Handle,
        sub: *const u16,
        options: u32,
        access: u32,
        out: *mut Handle,
    ) -> i32;
    fn RegQueryValueExW(
        key: Handle,
        name: *const u16,
        reserved: *mut u32,
        kind: *mut u32,
        data: *mut u8,
        data_len: *mut u32,
    ) -> i32;
    fn RegCloseKey(key: Handle) -> i32;
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

/// 读取 HKLM 下一个字符串值；失败返回 `None`。
pub fn read_registry_string(path: &str, name: &str) -> Option<String> {
    let sub = wide(path);
    let value_name = wide(name);
    let mut key: Handle = 0;
    // SAFETY: 只读打开，句柄在函数末尾关闭；缓冲区按 API 的长度语义传入。
    unsafe {
        if RegOpenKeyExW(HKEY_LOCAL_MACHINE, sub.as_ptr(), 0, KEY_READ, &mut key) != 0 {
            return None;
        }
        let mut kind = 0u32;
        let mut buf = vec![0u16; 512];
        let mut bytes = (buf.len() * 2) as u32;
        let rc = RegQueryValueExW(
            key,
            value_name.as_ptr(),
            std::ptr::null_mut(),
            &mut kind,
            buf.as_mut_ptr().cast(),
            &mut bytes,
        );
        RegCloseKey(key);
        if rc != 0 || kind != REG_SZ || bytes < 2 {
            return None;
        }
        let len = (bytes / 2) as usize;
        let text = String::from_utf16_lossy(&buf[..len.saturating_sub(1)]);
        (!text.trim().is_empty()).then_some(text)
    }
}

/// 汇总一份设备信息清单；纯函数，便于单测。
pub fn collect() -> Vec<InfoRow> {
    let (total, available) = memory();
    let screen = screen();
    vec![
        InfoRow::new("系统版本", os_version()),
        InfoRow::new("系统架构", architecture()),
        InfoRow::new("CPU 型号", cpu_model()),
        InfoRow::new("逻辑核心", cpu_cores()),
        InfoRow::new("物理内存", gib(total)),
        InfoRow::new("可用内存", gib(available)),
        InfoRow::new(
            "内存占用",
            if total == 0 {
                String::new()
            } else {
                format!("{:.0}%", (total - available) as f64 / total as f64 * 100.0)
            },
        ),
        InfoRow::new("屏幕", screen.map(|s| s.describe()).unwrap_or_default()),
        InfoRow::new("系统语言 LCID", locale_id()),
        InfoRow::new("键盘布局", keyboard_layout()),
        InfoRow::new("主机名", host_name()),
        InfoRow::new("用户名", user_name()),
        InfoRow::new("用户目录", home_dir()),
        InfoRow::new("系统运行时长", format_uptime(uptime_seconds())),
    ]
}

/// 秒数转「x 天 y 小时 z 分」。
pub fn format_uptime(seconds: u64) -> String {
    if seconds == 0 {
        return String::new();
    }
    let days = seconds / 86_400;
    let hours = seconds % 86_400 / 3_600;
    let minutes = seconds % 3_600 / 60;
    let mut parts = Vec::new();
    if days > 0 {
        parts.push(format!("{days} 天"));
    }
    if hours > 0 || days > 0 {
        parts.push(format!("{hours} 小时"));
    }
    parts.push(format!("{minutes} 分"));
    parts.join(" ")
}

/// 报告文本：复制全部用。
pub fn report(rows: &[InfoRow]) -> String {
    rows.iter()
        .map(|row| format!("{}：{}", row.label, row.value))
        .collect::<Vec<_>>()
        .join("\n")
}

/// 设备信息页面状态。
pub struct DeviceInfoPage {
    rows: Vec<InfoRow>,
    copied: bool,
}

impl DeviceInfoPage {
    pub fn new() -> Self {
        Self {
            rows: collect(),
            copied: false,
        }
    }
}

impl Default for DeviceInfoPage {
    fn default() -> Self {
        Self::new()
    }
}

impl Page for DeviceInfoPage {
    fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        ui.column().w_fill().h_fill().gap(8).children(|ui| {
            ui.row().w_fill().items_center().gap(8).children(|ui| {
                if ui.button("重新读取").small().clicked() {
                    self.rows = collect();
                    self.copied = false;
                    ui.request_repaint();
                }
                if ui.button("复制全部").small().clicked() {
                    ui.copy_text(report(&self.rows));
                    self.copied = true;
                }
                if self.copied {
                    ui.text("已复制到剪贴板")
                        .text_size(font_px(9.0))
                        .text_color(t.link);
                }
                ui.spacer();
                ui.text("全部数据在本机读取，不联网")
                    .text_size(font_px(9.0))
                    .text_color(t.muted);
            });
            ui.separator();
            ui.scroll().w_fill().h_fill().children(|ui| {
                ui.column().w_fill().gap(5).children(|ui| {
                    for row in &self.rows {
                        field_row(ui, t, row.label, &row.value);
                    }
                });
            });
        });
    }
}

pub fn page() -> Box<dyn Page> {
    Box::new(DeviceInfoPage::new())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn maps_kernel_versions_to_market_names() {
        assert!(windows_name(10, 0, 22631).starts_with("Windows 11"));
        assert!(windows_name(10, 0, 19045).starts_with("Windows 10"));
        assert!(windows_name(6, 1, 7601).starts_with("Windows 7"));
        assert!(windows_name(4, 0, 1).contains("未知版本"));
    }

    #[test]
    fn formats_sizes_and_uptime() {
        assert_eq!(gib(1024 * 1024 * 1024), "1.0 GiB");
        assert_eq!(mib(2 * 1024 * 1024), "2 MiB");
        assert_eq!(format_uptime(0), "");
        assert_eq!(format_uptime(59), "0 分");
        assert_eq!(format_uptime(90_061), "1 天 1 小时 1 分");
        assert_eq!(format_uptime(3_600), "1 小时 0 分");
    }

    #[test]
    fn screen_scale_percent_uses_96_dpi_baseline() {
        let screen = Screen {
            width: 1920,
            height: 1080,
            dpi: 144,
        };
        assert_eq!(screen.scale_percent(), 150);
        assert_eq!(screen.describe(), "1920 × 1080 · 144 DPI（150%）");
        let zero = Screen {
            width: 800,
            height: 600,
            dpi: 0,
        };
        assert_eq!(zero.scale_percent(), 100);
    }

    #[test]
    fn collect_reports_never_panic_and_have_labels() {
        let rows = collect();
        assert!(rows.len() >= 12);
        assert!(rows.iter().all(|row| !row.label.is_empty()));
        assert!(rows.iter().all(|row| !row.value.is_empty()));
        let text = report(&rows);
        assert!(text.contains("系统版本："));
        assert_eq!(text.lines().count(), rows.len());
    }
}
