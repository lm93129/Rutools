//! 文件与 AppsFolder（UWP / 商店应用）图标提取。

use std::ffi::OsStr;

use super::wide;

const SHGFI_ICON: u32 = 0x0000_0100;
const SHGFI_LARGEICON: u32 = 0x0000_0000;
const SHGFI_USEFILEATTRIBUTES: u32 = 0x0000_0010;
const FILE_ATTRIBUTE_DIRECTORY: u32 = 0x0000_0010;
const FILE_ATTRIBUTE_NORMAL: u32 = 0x0000_0080;
const DIB_RGB_COLORS: u32 = 0;

#[repr(C)]
struct ShFileInfoW {
    h_icon: isize,
    i_icon: i32,
    attributes: u32,
    display_name: [u16; 260],
    type_name: [u16; 80],
}

#[repr(C)]
#[derive(Default)]
struct IconInfoW {
    icon: i32,
    x_hotspot: u32,
    y_hotspot: u32,
    mask: isize,
    color: isize,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct BitmapInfoHeader {
    size: u32,
    width: i32,
    height: i32,
    planes: u16,
    bit_count: u16,
    compression: u32,
    size_image: u32,
    x_pels: i32,
    y_pels: i32,
    clr_used: u32,
    clr_important: u32,
}

#[repr(C)]
#[derive(Default)]
struct Bitmap {
    kind: i32,
    width: i32,
    height: i32,
    width_bytes: i32,
    planes: u16,
    bits_pixel: u16,
    bits: *mut core::ffi::c_void,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct BitmapInfo {
    header: BitmapInfoHeader,
    colors: [u32; 3],
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetLastError() -> u32;
}

#[link(name = "shell32")]
unsafe extern "system" {
    fn SHGetFileInfoW(
        path: *const u16,
        attributes: u32,
        info: *mut ShFileInfoW,
        size: u32,
        flags: u32,
    ) -> usize;
    fn SHGetKnownFolderIDList(
        folder: *const Guid,
        flags: u32,
        token: isize,
        pidl: *mut *mut core::ffi::c_void,
    ) -> i32;
    fn SHBindToObject(
        folder: *mut core::ffi::c_void,
        pidl: *const core::ffi::c_void,
        bind_ctx: *mut core::ffi::c_void,
        iid: *const Guid,
        out: *mut *mut core::ffi::c_void,
    ) -> i32;
    fn ILCombine(
        pidl1: *const core::ffi::c_void,
        pidl2: *const core::ffi::c_void,
    ) -> *mut core::ffi::c_void;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn GetIconInfo(icon: isize, info: *mut IconInfoW) -> i32;
    fn DestroyIcon(icon: isize) -> i32;
    fn GetDC(hwnd: isize) -> isize;
    fn ReleaseDC(hwnd: isize, dc: isize) -> i32;
}

#[link(name = "gdi32")]
unsafe extern "system" {
    fn CreateCompatibleDC(dc: isize) -> isize;
    fn DeleteDC(dc: isize) -> i32;
    fn DeleteObject(object: isize) -> i32;
    fn GetObjectW(object: isize, size: i32, out: *mut core::ffi::c_void) -> i32;
    fn GetDIBits(
        dc: isize,
        bitmap: isize,
        start: u32,
        lines: u32,
        bits: *mut core::ffi::c_void,
        info: *mut BitmapInfo,
        usage: u32,
    ) -> i32;
}

/// 一个 GUID（与 Windows 的 GUID 布局一致）。
#[repr(C)]
#[derive(Clone, Copy)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

/// {1e87508d-89c2-42f0-8a7e-645a0f50ca58}
const FOLDERID_APPS_FOLDER: Guid = Guid {
    data1: 0x1e87_508d,
    data2: 0x89c2,
    data3: 0x42f0,
    data4: [0x8a, 0x7e, 0x64, 0x5a, 0x0f, 0x50, 0xca, 0x58],
};

/// {000214E6-0000-0000-C000-000000000046}
const IID_SHELL_FOLDER: Guid = Guid {
    data1: 0x0002_14e6,
    data2: 0x0000,
    data3: 0x0000,
    data4: [0xc0, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x46],
};

const SHGFI_DISPLAYNAME: u32 = 0x0000_0200;
const SHGFI_PIDL: u32 = 0x0000_0008;
const SHCONTF_FOLDERS: u32 = 0x0000_0020;
const SHCONTF_NONFOLDERS: u32 = 0x0000_0040;
const COINIT_APARTMENTTHREADED: u32 = 0x2;

#[link(name = "ole32")]
unsafe extern "system" {
    fn CoTaskMemFree(ptr: *mut core::ffi::c_void);
    fn CoInitializeEx(reserved: *mut core::ffi::c_void, mode: u32) -> i32;
    fn CoUninitialize();
}

type ComReleaseFn = unsafe extern "system" fn(*mut core::ffi::c_void) -> u32;
type ComEnumObjectsFn = unsafe extern "system" fn(
    *mut core::ffi::c_void,
    isize,
    u32,
    *mut *mut core::ffi::c_void,
) -> i32;
type ComNextFn = unsafe extern "system" fn(
    *mut core::ffi::c_void,
    u32,
    *mut *mut core::ffi::c_void,
    *mut u32,
) -> i32;

/// 从 COM 对象指针取虚表。
unsafe fn com_vtable(object: *mut core::ffi::c_void) -> *const *const core::ffi::c_void {
    // SAFETY: 调用方保证 object 是有效的 COM 接口指针。
    unsafe { *(object as *const *const *const core::ffi::c_void) }
}

unsafe fn com_release(object: *mut core::ffi::c_void) {
    if object.is_null() {
        return;
    }
    // SAFETY: IUnknown::Release 固定在虚表第 3 项。
    let release: ComReleaseFn = unsafe { std::mem::transmute(*com_vtable(object).add(2)) };
    // SAFETY: 调用方保证 COM 接口指针有效，且上行已从对应虚表槽位取出匹配签名的函数指针。
    unsafe { release(object) };
}

unsafe fn shell_folder_enum(folder: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
    // SAFETY: IShellFolder::EnumObjects 紧跟在 ParseDisplayName 之后，是第 5 项（索引 4）。
    let enumerate: ComEnumObjectsFn = unsafe { std::mem::transmute(*com_vtable(folder).add(4)) };
    let mut out: *mut core::ffi::c_void = std::ptr::null_mut();
    // SAFETY: 调用方保证 COM 接口指针有效，且上行已从对应虚表槽位取出匹配签名的函数指针。
    let hr = unsafe { enumerate(folder, 0, SHCONTF_FOLDERS | SHCONTF_NONFOLDERS, &mut out) };
    if hr < 0 { std::ptr::null_mut() } else { out }
}

unsafe fn enum_next(list: *mut core::ffi::c_void) -> *mut core::ffi::c_void {
    // SAFETY: IEnumIDList::Next 是第 4 项（索引 3）。
    let next: ComNextFn = unsafe { std::mem::transmute(*com_vtable(list).add(3)) };
    let mut child: *mut core::ffi::c_void = std::ptr::null_mut();
    let mut fetched = 0u32;
    // SAFETY: 调用方保证 COM 接口指针有效，且上行已从对应虚表槽位取出匹配签名的函数指针。
    let hr = unsafe { next(list, 1, &mut child, &mut fetched) };
    if hr < 0 || fetched == 0 {
        std::ptr::null_mut()
    } else {
        child
    }
}

fn utf16z_to_string(buf: &[u16]) -> String {
    let len = buf.iter().position(|c| *c == 0).unwrap_or(buf.len());
    String::from_utf16_lossy(&buf[..len])
}

/// 图标结果条目：`显示名 -> (宽, 高, RGBA)`。
pub type IconEntry = (String, (u32, u32, Vec<u8>));

/// 枚举 AppsFolder，返回「显示名 -> 图标」；用于 UWP / 商店应用。
pub fn apps_folder_icons(max_side: u32, keep: impl Fn(&str) -> bool) -> Vec<IconEntry> {
    let mut out = Vec::new();
    // SAFETY: 所有 COM/PIDL 资源都在下面显式释放；失败路径同样回收。
    unsafe {
        let com = CoInitializeEx(std::ptr::null_mut(), COINIT_APARTMENTTHREADED) >= 0;
        let mut folder_pidl: *mut core::ffi::c_void = std::ptr::null_mut();
        let hr = SHGetKnownFolderIDList(&FOLDERID_APPS_FOLDER, 0, 0, &mut folder_pidl);
        if hr >= 0 && !folder_pidl.is_null() {
            let mut folder: *mut core::ffi::c_void = std::ptr::null_mut();
            let hr = SHBindToObject(
                std::ptr::null_mut(),
                folder_pidl.cast(),
                std::ptr::null_mut(),
                &IID_SHELL_FOLDER,
                &mut folder,
            );
            if hr >= 0 && !folder.is_null() {
                let list = shell_folder_enum(folder);
                if !list.is_null() {
                    loop {
                        let child = enum_next(list);
                        if child.is_null() {
                            break;
                        }
                        let absolute = ILCombine(folder_pidl.cast(), child.cast());
                        if !absolute.is_null() {
                            let mut info = ShFileInfoW {
                                h_icon: 0,
                                i_icon: 0,
                                attributes: 0,
                                display_name: [0; 260],
                                type_name: [0; 80],
                            };
                            let ok = SHGetFileInfoW(
                                absolute.cast(),
                                0,
                                &mut info,
                                std::mem::size_of::<ShFileInfoW>() as u32,
                                SHGFI_ICON | SHGFI_PIDL | SHGFI_LARGEICON | SHGFI_DISPLAYNAME,
                            );
                            if ok != 0 && info.h_icon != 0 {
                                let name = utf16z_to_string(&info.display_name);
                                if !name.is_empty()
                                    && keep(&name)
                                    && let Some(rgba) = icon_to_rgba(info.h_icon, max_side)
                                {
                                    out.push((name, rgba));
                                }
                                DestroyIcon(info.h_icon);
                            }
                            CoTaskMemFree(absolute);
                        }
                        CoTaskMemFree(child);
                    }
                    com_release(list);
                }
                com_release(folder);
            }
            CoTaskMemFree(folder_pidl);
        }
        if com {
            CoUninitialize();
        }
    }
    out
}

/// 读取文件或快捷方式的图标，解成 RGBA（最长边限制为 max_side）。
pub fn file_icon(path: &OsStr, max_side: u32) -> Option<(u32, u32, Vec<u8>)> {
    let wide_path = wide(path);
    let mut info = ShFileInfoW {
        h_icon: 0,
        i_icon: 0,
        attributes: 0,
        display_name: [0; 260],
        type_name: [0; 80],
    };
    // SAFETY: 传入以 0 结尾的路径和足够大的结构体；成功后 HICON 由本函数销毁。
    let ok = unsafe {
        SHGetFileInfoW(
            wide_path.as_ptr(),
            0,
            &mut info,
            std::mem::size_of::<ShFileInfoW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON,
        )
    };
    if ok == 0 || info.h_icon == 0 {
        if std::env::var_os("RUTOOLS_ICON_DEBUG").is_some() {
            // SAFETY: GetLastError 只读取当前线程最后一次 Win32 错误码，无指针或前置状态要求。
            let err = unsafe { GetLastError() };
            eprintln!(
                "icon: SHGetFileInfoW ok={ok} hicon={} err={err} path={}",
                info.h_icon,
                path.to_string_lossy()
            );
        }
        return None;
    }
    let icon = info.h_icon;
    hicon_to_rgba(icon, max_side)
}

/// 只按扩展名（或文件夹属性）取 Windows 文件类型图标，不访问磁盘上的具体文件。
///
/// 搜索结果这类批量列表里同一扩展名的图标完全一致，调用方应按扩展名缓存。
/// `is_dir` 为真时返回系统文件夹图标；没有扩展名的文件返回 `None`。
pub fn file_type_icon(name: &str, is_dir: bool, max_side: u32) -> Option<(u32, u32, Vec<u8>)> {
    let (probe, attributes) = if is_dir {
        (String::from("folder"), FILE_ATTRIBUTE_DIRECTORY)
    } else {
        let extension = std::path::Path::new(name).extension()?;
        if extension.is_empty() {
            return None;
        }
        (
            format!("x.{}", extension.to_string_lossy()),
            FILE_ATTRIBUTE_NORMAL,
        )
    };
    let wide_probe = wide(OsStr::new(&probe));
    let mut info = ShFileInfoW {
        h_icon: 0,
        i_icon: 0,
        attributes: 0,
        display_name: [0; 260],
        type_name: [0; 80],
    };
    // SAFETY: probe 是以 0 结尾的路径；USEFILEATTRIBUTES 让 Shell 只按扩展名/属性查图标，
    // 不要求该文件真实存在。成功返回的 HICON 由 hicon_to_rgba 销毁。
    let ok = unsafe {
        SHGetFileInfoW(
            wide_probe.as_ptr(),
            attributes,
            &mut info,
            std::mem::size_of::<ShFileInfoW>() as u32,
            SHGFI_ICON | SHGFI_LARGEICON | SHGFI_USEFILEATTRIBUTES,
        )
    };
    if ok == 0 || info.h_icon == 0 {
        if std::env::var_os("RUTOOLS_ICON_DEBUG").is_some() {
            // SAFETY: GetLastError 只读取当前线程最后一次 Win32 错误码，无指针或前置状态要求。
            let err = unsafe { GetLastError() };
            eprintln!(
                "icon: type probe failed ok={ok} hicon={} err={err} name={name}",
                info.h_icon
            );
        }
        return None;
    }
    hicon_to_rgba(info.h_icon, max_side)
}

/// 把 HICON 解成 RGBA 并销毁句柄；所有成功取得的图标都从这里释放。
fn hicon_to_rgba(icon: isize, max_side: u32) -> Option<(u32, u32, Vec<u8>)> {
    let result = icon_to_rgba(icon, max_side);
    // SAFETY: SHGetFileInfoW 返回的图标句柄由调用方销毁。
    unsafe { DestroyIcon(icon) };
    result
}

fn icon_to_rgba(icon: isize, max_side: u32) -> Option<(u32, u32, Vec<u8>)> {
    let mut info = IconInfoW::default();
    // SAFETY: icon 是有效图标句柄，info 是本地结构体。
    if unsafe { GetIconInfo(icon, &mut info) } == 0 {
        if std::env::var_os("RUTOOLS_ICON_DEBUG").is_some() {
            eprintln!("icon: GetIconInfo failed");
        }
        return None;
    }
    if std::env::var_os("RUTOOLS_ICON_DEBUG").is_some() {
        eprintln!("icon: color={} mask={}", info.color, info.mask);
    }
    let result = if info.color != 0 {
        color_bitmap_rgba(info.color, max_side)
    } else {
        None
    };
    // SAFETY: GetIconInfo 创建的两个位图由调用方删除。
    unsafe {
        if info.mask != 0 {
            DeleteObject(info.mask);
        }
        if info.color != 0 {
            DeleteObject(info.color);
        }
    }
    result
}

fn color_bitmap_rgba(bitmap: isize, max_side: u32) -> Option<(u32, u32, Vec<u8>)> {
    // SAFETY: 屏幕 DC 与兼容 DC 都在函数末尾释放。
    let screen = unsafe { GetDC(0) };
    if screen == 0 {
        return None;
    }
    // SAFETY: screen 已校验非零，返回的兼容 DC 在本函数所有返回路径上均会被 DeleteDC 释放。
    let dc = unsafe { CreateCompatibleDC(screen) };
    if dc == 0 {
        // SAFETY: screen 由 GetDC 取得。
        unsafe { ReleaseDC(0, screen) };
        return None;
    }
    let mut bm = Bitmap::default();
    // SAFETY: bitmap 是有效位图句柄；bm 是本地结构体，大小按 BITMAP 传入。
    let got_object = unsafe {
        GetObjectW(
            bitmap,
            std::mem::size_of::<Bitmap>() as i32,
            (&raw mut bm).cast(),
        )
    };
    if got_object == 0 || bm.width <= 0 || bm.height <= 0 {
        if std::env::var_os("RUTOOLS_ICON_DEBUG").is_some() {
            eprintln!(
                "icon: GetObject failed got={got_object} w={} h={}",
                bm.width, bm.height
            );
        }
        // SAFETY: 释放前面创建的 DC。
        unsafe {
            DeleteDC(dc);
            ReleaseDC(0, screen);
        }
        return None;
    }
    let width = bm.width as u32;
    let rows = bm.height as u32;
    let mut bmi = BitmapInfo::default();
    bmi.header.size = std::mem::size_of::<BitmapInfoHeader>() as u32;
    bmi.header.width = width as i32;
    bmi.header.height = rows as i32;
    bmi.header.planes = 1;
    bmi.header.bit_count = 32;
    bmi.header.compression = 0;
    let mut pixels = vec![0u8; width as usize * rows as usize * 4];
    let mut result = None;
    // SAFETY: 缓冲区按位图尺寸分配，GetDIBits 只写这么多字节。
    unsafe {
        let copied = GetDIBits(
            dc,
            bitmap,
            0,
            rows,
            pixels.as_mut_ptr().cast(),
            &mut bmi,
            DIB_RGB_COLORS,
        );
        if copied != 0 {
            let header_bytes = std::mem::size_of::<BitmapInfoHeader>();
            let mut dib = vec![0u8; header_bytes + pixels.len()];
            std::ptr::copy_nonoverlapping(
                (&raw const bmi.header).cast::<u8>(),
                dib.as_mut_ptr(),
                header_bytes,
            );
            dib[header_bytes..].copy_from_slice(&pixels);
            result = super::dib::decode_dib(&dib, max_side);
        } else if std::env::var_os("RUTOOLS_ICON_DEBUG").is_some() {
            eprintln!("icon: GetDIBits failed w={width} h={rows}");
        }
        DeleteDC(dc);
        ReleaseDC(0, screen);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::file_type_icon;

    #[test]
    fn file_type_icon_uses_extension_or_folder_attributes() {
        for name in ["报告.xlsx", "报告.docx", "README.md"] {
            let (width, height, rgba) =
                file_type_icon(name, false, 28).expect("扩展名应能取到系统图标");
            assert!(width > 0 && height > 0);
            assert_eq!(rgba.len(), (width * height * 4) as usize);
        }
        assert!(file_type_icon("README", false, 28).is_none());
        assert!(file_type_icon("任意目录", true, 28).is_some());
    }
}
