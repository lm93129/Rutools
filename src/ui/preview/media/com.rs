//! 媒体模块共用的极简 COM 辅助：GUID、引用计数包装与 ole32 入口。
//! 遵循仓库约定，不引入 windows crate，直接通过虚表调用 COM 方法。

use std::ffi::c_void;

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(C)]
pub(super) struct Guid {
    pub data1: u32,
    pub data2: u16,
    pub data3: u16,
    pub data4: [u8; 8],
}

pub(super) const fn guid(data1: u32, data2: u16, data3: u16, data4: [u8; 8]) -> Guid {
    Guid {
        data1,
        data2,
        data3,
        data4,
    }
}

#[link(name = "ole32")]
unsafe extern "system" {
    fn CoInitializeEx(reserved: *mut c_void, coinit: u32) -> i32;
    fn CoUninitialize();
    fn CoCreateInstance(
        rclsid: *const Guid,
        outer: *mut c_void,
        clsctx: u32,
        iid: *const Guid,
        ppv: *mut *mut c_void,
    ) -> i32;
    pub(super) fn CoTaskMemFree(ptr: *mut c_void);
}

pub(super) const COINIT_MULTITHREADED: u32 = 0;
pub(super) const CLSCTX_ALL: u32 = 23;
const S_OK: i32 = 0;
const S_FALSE: i32 = 1;

/// 当前线程的 COM MTA 生命周期守卫；仅在 `S_OK`/`S_FALSE` 时配对 `CoUninitialize`。
pub(super) struct ComGuard(bool);

impl ComGuard {
    /// 初始化当前线程为 MTA；已在其他模式时返回空守卫（不调用 `CoUninitialize`）。
    pub(super) fn init_mta() -> Self {
        // SAFETY: 无参数约束的 COM 初始化，仅在 S_OK/S_FALSE 时由 Drop 配对 CoUninitialize。
        let hr = unsafe { CoInitializeEx(std::ptr::null_mut(), COINIT_MULTITHREADED) };
        Self(hr == S_OK || hr == S_FALSE)
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: 与成功的 CoInitializeEx 配对，调用方须确保 COM 对象先于守卫释放。
            unsafe {
                CoUninitialize();
            }
        }
    }
}

/// 创建 COM 实例，返回裸接口指针（引用计数归调用方）。
pub(super) fn create_instance(clsid: &Guid, iid: &Guid) -> Result<*mut c_void, i32> {
    let mut ptr: *mut c_void = std::ptr::null_mut();
    // SAFETY: 传入合法 GUID 指针与可写输出指针。
    let hr = unsafe { CoCreateInstance(clsid, std::ptr::null_mut(), CLSCTX_ALL, iid, &mut ptr) };
    if hr < 0 {
        return Err(hr);
    }
    if ptr.is_null() {
        return Err(-1);
    }
    Ok(ptr)
}

/// 读取 COM 对象的虚表指针。
///
/// # Safety
/// `ptr` 必须是有效的 COM 接口指针。
pub(super) unsafe fn vtable(ptr: *mut c_void) -> *const *const c_void {
    // SAFETY: COM 接口首字段为指向虚表的指针，由调用方保证 ptr 有效。
    unsafe { *(ptr as *const *const *const c_void) }
}

/// 调用 IUnknown::Release。
///
/// # Safety
/// `ptr` 必须是有效的 COM 接口指针，且调用后不再使用该引用。
pub(super) unsafe fn release(ptr: *mut c_void) {
    if ptr.is_null() {
        return;
    }
    // SAFETY: Release 固定位于虚表第 3 项（索引 2）。
    let f: unsafe extern "system" fn(*mut c_void) -> u32 =
        unsafe { std::mem::transmute(*vtable(ptr).add(2)) };
    // SAFETY: 释放一个引用。
    unsafe {
        let _ = f(ptr);
    }
}

/// 管理一个 COM 接口引用的生命周期，Drop 时调用 Release。
pub(super) struct ComPtr(*mut c_void);

impl ComPtr {
    pub(super) fn new(ptr: *mut c_void) -> Self {
        ComPtr(ptr)
    }

    pub(super) fn raw(&self) -> *mut c_void {
        self.0
    }
}

impl Drop for ComPtr {
    fn drop(&mut self) {
        // SAFETY: 释放托管的一个 COM 引用。
        unsafe {
            release(self.0);
        }
    }
}

// SAFETY: 媒体模块中的 COM 对象按自由线程（MTA）方式创建，接口指针可跨线程传递；
// 具体对象只在单一所属线程上调用。
unsafe impl Send for ComPtr {}
