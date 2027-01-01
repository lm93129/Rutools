//! Windows Imaging Component（WIC）解码：用于 HEIC / AVIF 等依赖系统图像扩展的位图。
//!
//! 仓库守卫只允许 PDF 引擎引入 `windows` crate；这里按 platform 约定使用轻量直接 FFI：
//! `ole32` 的 `CoInitializeEx` / `CoCreateInstance`，其余 COM 方法通过虚表调用。

use std::ffi::c_void;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

/// 与 Windows `GUID` 布局一致。
#[repr(C)]
#[derive(Clone, Copy)]
struct Guid {
    data1: u32,
    data2: u16,
    data3: u16,
    data4: [u8; 8],
}

/// {cacaf262-9370-4615-a13b-9f5539da4c0a}
const CLSID_WIC_IMAGING_FACTORY: Guid = Guid {
    data1: 0xcaca_f262,
    data2: 0x9370,
    data3: 0x4615,
    data4: [0xa1, 0x3b, 0x9f, 0x55, 0x39, 0xda, 0x4c, 0x0a],
};

/// {ec5ec8a9-c395-4314-9c77-54d7a935ff70}
const IID_IWIC_IMAGING_FACTORY: Guid = Guid {
    data1: 0xec5e_c8a9,
    data2: 0xc395,
    data3: 0x4314,
    data4: [0x9c, 0x77, 0x54, 0xd7, 0xa9, 0x35, 0xff, 0x70],
};

/// GUID_WICPixelFormat32bppBGRA：{6fddc324-4e03-4bfe-b185-3d77768dc90f}
const GUID_WICPIXEL_FORMAT_32BPP_BGRA: Guid = Guid {
    data1: 0x6fdd_c324,
    data2: 0x4e03,
    data3: 0x4bfe,
    data4: [0xb1, 0x85, 0x3d, 0x77, 0x76, 0x8d, 0xc9, 0x0f],
};

const CLSCTX_INPROC_SERVER: u32 = 0x1;
const COINIT_MULTITHREADED: u32 = 0x0;
const COINIT_DISABLE_OLE1DDE: u32 = 0x4;
const S_OK: i32 = 0;
const S_FALSE: i32 = 1;
const RPC_E_CHANGED_MODE: i32 = 0x8001_0106u32 as i32;
const GENERIC_READ: u32 = 0x8000_0000;
const WIC_DECODE_METADATA_CACHE_ON_DEMAND: u32 = 0;
const WIC_BITMAP_INTERPOLATION_MODE_FANT: u32 = 3;
const WIC_BITMAP_DITHER_TYPE_NONE: u32 = 0;
const WIC_BITMAP_PALETTE_TYPE_CUSTOM: u32 = 0;

#[link(name = "ole32")]
unsafe extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, mode: u32) -> i32;
    fn CoUninitialize();
    fn CoCreateInstance(
        rclsid: *const Guid,
        outer: *mut c_void,
        context: u32,
        riid: *const Guid,
        object: *mut *mut c_void,
    ) -> i32;
}

/// 当前线程的 COM MTA 生命周期守卫；仅在 `S_OK`/`S_FALSE` 时配对 `CoUninitialize`。
struct ComGuard(bool);

impl ComGuard {
    fn enter_mta() -> Result<Self, String> {
        // SAFETY: 在当前线程初始化 COM MTA，返回 S_OK/S_FALSE 时由 Drop 配对 CoUninitialize。
        let hr = unsafe {
            CoInitializeEx(
                std::ptr::null_mut(),
                COINIT_MULTITHREADED | COINIT_DISABLE_OLE1DDE,
            )
        };
        match hr {
            S_OK | S_FALSE => Ok(Self(true)),
            RPC_E_CHANGED_MODE => Ok(Self(false)),
            other => Err(format!("初始化 COM 失败（HRESULT {other:#010x}）")),
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: 与成功的 CoInitializeEx 配对，且声明顺序保证所有 Com 对象先于本守卫释放。
            unsafe {
                CoUninitialize();
            }
        }
    }
}

type ComReleaseFn = unsafe extern "system" fn(*mut c_void) -> u32;
type CreateDecoderFromFilenameFn = unsafe extern "system" fn(
    *mut c_void,
    *const u16,
    *const Guid,
    u32,
    u32,
    *mut *mut c_void,
) -> i32;
type CreateFactoryObjectFn = unsafe extern "system" fn(*mut c_void, *mut *mut c_void) -> i32;
type GetFrameFn = unsafe extern "system" fn(*mut c_void, u32, *mut *mut c_void) -> i32;
type GetSizeFn = unsafe extern "system" fn(*mut c_void, *mut u32, *mut u32) -> i32;
type CopyPixelsFn = unsafe extern "system" fn(*mut c_void, *const c_void, u32, u32, *mut u8) -> i32;
type ScalerInitializeFn = unsafe extern "system" fn(*mut c_void, *mut c_void, u32, u32, u32) -> i32;
type ConverterInitializeFn = unsafe extern "system" fn(
    *mut c_void,
    *mut c_void,
    *const Guid,
    u32,
    *mut c_void,
    f64,
    u32,
) -> i32;

/// 一个 COM 接口指针的生命周期包装，Drop 时调用 `IUnknown::Release`。
struct Com {
    ptr: *mut c_void,
}

impl Drop for Com {
    fn drop(&mut self) {
        if self.ptr.is_null() {
            return;
        }
        // SAFETY: ptr 来自下面的 COM 创建函数且未被释放；IUnknown::Release 固定在虚表第 3 项（索引 2）。
        unsafe {
            let release: ComReleaseFn = std::mem::transmute(*com_vtable(self.ptr).add(2));
            release(self.ptr);
        }
    }
}

/// 从 COM 对象指针取虚表。
unsafe fn com_vtable(object: *mut c_void) -> *const *const c_void {
    // SAFETY: 调用方保证 object 是有效的 COM 接口指针。
    unsafe { *(object as *const *const *const c_void) }
}

/// 调用 IWICImagingFactory::CreateDecoderFromFilename（虚表索引 3）。
///
/// # Safety
/// `factory` 必须是有效的 `IWICImagingFactory` 接口指针，`path` 必须指向以 NUL 结尾的有效 UTF-16 字符串。
unsafe fn create_decoder_from_filename(
    factory: *mut c_void,
    path: *const u16,
) -> Result<*mut c_void, i32> {
    // SAFETY: factory 为有效的 IWICImagingFactory；第 3 项是 CreateDecoderFromFilename。
    let create: CreateDecoderFromFilenameFn =
        unsafe { std::mem::transmute(*com_vtable(factory).add(3)) };
    let mut decoder: *mut c_void = std::ptr::null_mut();
    // SAFETY: path 以 0 结尾且调用期间有效；decoder 为可写指针；其余参数符合接口签名。
    let hr = unsafe {
        create(
            factory,
            path,
            std::ptr::null(),
            GENERIC_READ,
            WIC_DECODE_METADATA_CACHE_ON_DEMAND,
            &mut decoder,
        )
    };
    if hr < 0 || decoder.is_null() {
        Err(hr)
    } else {
        Ok(decoder)
    }
}

/// 调用 IWICImagingFactory::CreateFormatConverter / CreateBitmapScaler（虚表索引 10 / 11）。
///
/// # Safety
/// `factory` 必须是有效的 `IWICImagingFactory` 接口指针，`index` 必须匹配对应的无参工厂方法（10 或 11）。
unsafe fn factory_object(
    factory: *mut c_void,
    index: usize,
    name: &str,
) -> Result<*mut c_void, String> {
    // SAFETY: factory 为有效的 IWICImagingFactory；index 只能是 10（FormatConverter）或 11（BitmapScaler）。
    let create: CreateFactoryObjectFn =
        unsafe { std::mem::transmute(*com_vtable(factory).add(index)) };
    let mut object: *mut c_void = std::ptr::null_mut();
    // SAFETY: object 为可写指针；接口签名只接收工厂自身与输出指针。
    let hr = unsafe { create(factory, &mut object) };
    if hr < 0 || object.is_null() {
        Err(format!("{name} 失败（HRESULT {hr:#010x}）"))
    } else {
        Ok(object)
    }
}

/// 调用 IWICBitmapDecoder::GetFrame（虚表索引 13）。
///
/// # Safety
/// `decoder` 必须是有效的 `IWICBitmapDecoder` 接口指针。
unsafe fn get_frame(decoder: *mut c_void, index: u32) -> Result<*mut c_void, String> {
    // SAFETY: decoder 为有效的 IWICBitmapDecoder；第 13 项是 GetFrame。
    let get: GetFrameFn = unsafe { std::mem::transmute(*com_vtable(decoder).add(13)) };
    let mut frame: *mut c_void = std::ptr::null_mut();
    // SAFETY: frame 为可写指针；index 是调用方给定的帧序号。
    let hr = unsafe { get(decoder, index, &mut frame) };
    if hr < 0 || frame.is_null() {
        Err(format!("GetFrame 失败（HRESULT {hr:#010x}）"))
    } else {
        Ok(frame)
    }
}

/// 调用 IWICBitmapSource::GetSize（虚表索引 3）。
///
/// # Safety
/// `source` 必须是有效的 `IWICBitmapSource` 接口指针。
unsafe fn get_size(source: *mut c_void) -> Result<(u32, u32), String> {
    // SAFETY: source 为有效的 IWICBitmapSource；第 3 项是 GetSize。
    let get: GetSizeFn = unsafe { std::mem::transmute(*com_vtable(source).add(3)) };
    let (mut width, mut height) = (0u32, 0u32);
    // SAFETY: 两个输出指针均指向当前栈上可写变量。
    let hr = unsafe { get(source, &mut width, &mut height) };
    if hr < 0 {
        Err(format!("GetSize 失败（HRESULT {hr:#010x}）"))
    } else {
        Ok((width, height))
    }
}

/// 调用 IWICBitmapScaler::Initialize（虚表索引 8）。
///
/// # Safety
/// `scaler` 必须是有效的 `IWICBitmapScaler` 接口指针，`source` 必须是有效的 `IWICBitmapSource` 且在调用期间保持存活。
unsafe fn scaler_initialize(
    scaler: *mut c_void,
    source: *mut c_void,
    width: u32,
    height: u32,
) -> Result<(), String> {
    // SAFETY: scaler 为有效的 IWICBitmapScaler；第 8 项是 Initialize。
    let initialize: ScalerInitializeFn = unsafe { std::mem::transmute(*com_vtable(scaler).add(8)) };
    // SAFETY: source 在调用期间保持存活；尺寸与插值模式符合接口签名。
    let hr = unsafe {
        initialize(
            scaler,
            source,
            width,
            height,
            WIC_BITMAP_INTERPOLATION_MODE_FANT,
        )
    };
    if hr < 0 {
        Err(format!(
            "CreateBitmapScaler 初始化失败（HRESULT {hr:#010x}）"
        ))
    } else {
        Ok(())
    }
}

/// 调用 IWICFormatConverter::Initialize（虚表索引 8）。
///
/// # Safety
/// `converter` 必须是有效的 `IWICFormatConverter` 接口指针，`source` 必须是有效的 `IWICBitmapSource` 且在调用期间保持存活。
unsafe fn converter_initialize(converter: *mut c_void, source: *mut c_void) -> Result<(), String> {
    // SAFETY: converter 为有效的 IWICFormatConverter；第 8 项是 Initialize。
    let initialize: ConverterInitializeFn =
        unsafe { std::mem::transmute(*com_vtable(converter).add(8)) };
    // SAFETY: source 在调用期间保持存活；目标格式为 32bpp BGRA，无抖动与调色板。
    let hr = unsafe {
        initialize(
            converter,
            source,
            &GUID_WICPIXEL_FORMAT_32BPP_BGRA,
            WIC_BITMAP_DITHER_TYPE_NONE,
            std::ptr::null_mut(),
            0.0,
            WIC_BITMAP_PALETTE_TYPE_CUSTOM,
        )
    };
    if hr < 0 {
        Err(format!("格式转换器初始化失败（HRESULT {hr:#010x}）"))
    } else {
        Ok(())
    }
}

/// 调用 IWICBitmapSource::CopyPixels（虚表索引 7），复制整幅位图。
///
/// # Safety
/// `source` 必须是有效的 `IWICBitmapSource` 接口指针，且 `buf_len` 必须等于或小于 `pixels.len()` 并与 `stride` 匹配。
unsafe fn copy_pixels(
    source: *mut c_void,
    stride: u32,
    buf_len: u32,
    pixels: &mut [u8],
) -> Result<(), String> {
    // SAFETY: source 为有效的 IWICBitmapSource；第 7 项是 CopyPixels。
    let copy: CopyPixelsFn = unsafe { std::mem::transmute(*com_vtable(source).add(7)) };
    // SAFETY: 缓冲区长度已由调用方用 checked_mul 和 u32::try_from 校验；prc 为空表示整幅位图。
    let hr = unsafe {
        copy(
            source,
            std::ptr::null(),
            stride,
            buf_len,
            pixels.as_mut_ptr(),
        )
    };
    if hr < 0 {
        Err(format!("读取像素失败（HRESULT {hr:#010x}）"))
    } else {
        Ok(())
    }
}

/// 以 0 结尾的 UTF-16 路径；已带扩展前缀或绝对路径达到 MAX_PATH 时规范化为 `\\?\` / `\\?\UNC\`。
fn wide_path(path: &Path) -> Vec<u16> {
    let long_prefix = [b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16];
    let has_prefix = path.as_os_str().encode_wide().take(4).eq(long_prefix);
    let abs_len = std::path::absolute(path).map_or_else(
        |_| path.as_os_str().encode_wide().count(),
        |abs| abs.as_os_str().encode_wide().count(),
    );
    if has_prefix || abs_len >= 260 {
        super::extended_wide_path(path)
    } else {
        path.as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect()
    }
}

/// WIC 解码结果：原始尺寸与缩放到不超过给定边界的 RGBA 像素。
pub struct WicImage {
    pub width: u32,
    pub height: u32,
    pub scaled_width: u32,
    pub scaled_height: u32,
    pub rgba: Vec<u8>,
}

/// 解码图片并按需缩放到不超过 `max_width`×`max_height`（不放大）。
/// 在创建缩放器与分配像素缓冲之前校验原图尺寸上限，防止超高分辨率图片引发 OOM。
pub fn decode_rgba(
    path: &Path,
    max_width: u32,
    max_height: u32,
    max_source_side: u32,
    max_source_pixels: u64,
) -> Result<WicImage, String> {
    let wide = wide_path(path);
    let _com = ComGuard::enter_mta()?;
    let mut factory: *mut c_void = std::ptr::null_mut();
    // SAFETY: CLSID / IID 均为有效的静态 GUID，factory 为可写输出指针。
    let hr = unsafe {
        CoCreateInstance(
            &CLSID_WIC_IMAGING_FACTORY,
            std::ptr::null_mut(),
            CLSCTX_INPROC_SERVER,
            &IID_IWIC_IMAGING_FACTORY,
            &mut factory,
        )
    };
    if hr < 0 || factory.is_null() {
        return Err(format!("创建 WIC 工厂失败（HRESULT {hr:#010x}）"));
    }
    let factory = Com { ptr: factory };
    let decoder = Com {
        // SAFETY: factory 为有效的 IWICImagingFactory，wide 以 NUL 结尾。
        ptr: unsafe { create_decoder_from_filename(factory.ptr, wide.as_ptr()) }
            .map_err(|hr| format!("系统没有该图片的解码器或文件无法读取（HRESULT {hr:#010x}）"))?,
    };
    let frame = Com {
        // SAFETY: decoder 为有效的 IWICBitmapDecoder。
        ptr: unsafe { get_frame(decoder.ptr, 0)? },
    };
    // SAFETY: frame 实现 IWICBitmapSource。
    let (width, height) = unsafe { get_size(frame.ptr)? };
    if width == 0 || height == 0 {
        return Err("图片尺寸为 0".to_string());
    }
    if width > max_source_side
        || height > max_source_side
        || (width as u64).saturating_mul(height as u64) > max_source_pixels
    {
        return Err(format!(
            "图片分辨率过大（{width} × {height}），已跳过解码以防内存溢出；请按 Enter 用系统看图打开。"
        ));
    }
    let scale = (max_width as f64 / f64::from(width))
        .min(max_height as f64 / f64::from(height))
        .min(1.0);
    let scaled_w = ((f64::from(width) * scale).round() as u32).max(1);
    let scaled_h = ((f64::from(height) * scale).round() as u32).max(1);
    let mut source = frame.ptr;
    let mut scaler: Option<Com> = None;
    if (scaled_w, scaled_h) != (width, height) {
        // SAFETY: factory 为有效的 IWICImagingFactory，索引 11 对应 CreateBitmapScaler。
        let scaler_ptr = unsafe { factory_object(factory.ptr, 11, "CreateBitmapScaler")? };
        let owned = Com { ptr: scaler_ptr };
        // SAFETY: owned 为有效的 IWICBitmapScaler，source（frame）在本函数内保持存活。
        unsafe { scaler_initialize(owned.ptr, source, scaled_w, scaled_h)? };
        source = owned.ptr;
        scaler = Some(owned);
    }
    // SAFETY: factory 为有效的 IWICImagingFactory，索引 10 对应 CreateFormatConverter。
    let converter_ptr = unsafe { factory_object(factory.ptr, 10, "CreateFormatConverter")? };
    let converter = Com { ptr: converter_ptr };
    // SAFETY: converter 为有效的 IWICFormatConverter，source（frame 或 scaler）在本函数内保持存活。
    unsafe { converter_initialize(converter.ptr, source)? };
    let stride = scaled_w
        .checked_mul(4)
        .ok_or_else(|| "缩放后的行宽溢出".to_string())?;
    let buf_len = (stride as usize)
        .checked_mul(scaled_h as usize)
        .ok_or_else(|| "缩放后的像素缓冲大小溢出".to_string())?;
    let buf_len_u32 = u32::try_from(buf_len).map_err(|_| "缩放后的像素缓冲过大".to_string())?;
    let mut pixels = vec![0u8; buf_len];
    // SAFETY: converter 为有效的 IWICBitmapSource，buf_len_u32 严格等于 pixels.len() 且与 stride 匹配。
    unsafe { copy_pixels(converter.ptr, stride, buf_len_u32, &mut pixels)? };
    for pixel in pixels.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    drop(converter);
    drop(scaler);
    Ok(WicImage {
        width,
        height,
        scaled_width: scaled_w,
        scaled_height: scaled_h,
        rgba: pixels,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wic_decodes_png_and_scales() {
        let dir = std::env::temp_dir().join(format!("rt-wic-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("pixel.png");
        image::RgbaImage::from_pixel(2, 1, image::Rgba([10, 20, 30, 255]))
            .save(&path)
            .unwrap();
        let decoded = decode_rgba(&path, 100, 100, 12_000, 48_000_000).unwrap();
        assert_eq!((decoded.width, decoded.height), (2, 1));
        assert_eq!((decoded.scaled_width, decoded.scaled_height), (2, 1));
        assert_eq!(decoded.rgba, [10, 20, 30, 255, 10, 20, 30, 255]);
        let scaled = decode_rgba(&path, 1, 1, 12_000, 48_000_000).unwrap();
        assert_eq!((scaled.scaled_width, scaled.scaled_height), (1, 1));
        let err = decode_rgba(&path, 100, 100, 1, 48_000_000).err().unwrap();
        assert!(err.contains("分辨率过大"), "实际错误：{err}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
