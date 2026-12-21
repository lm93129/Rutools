//! Everything64.dll 动态加载与实时查询封装。

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use super::FileEntry;
use super::scan::is_always_excluded_path;

/// Everything SDK 的函数表。
pub(super) struct Everything {
    set_search: unsafe extern "system" fn(*const u16),
    set_max: unsafe extern "system" fn(u32),
    query: unsafe extern "system" fn(i32) -> i32,
    num_results: unsafe extern "system" fn() -> u32,
    result_path: unsafe extern "system" fn(u32, *mut u16, u32) -> u32,
}

// SAFETY: Everything64.dll 导出函数均为进程级全局入口，且调用统一受外层 Mutex 串行化保护。
unsafe impl Send for Everything {}

pub(super) fn everything_search(
    everything: &Option<Arc<Mutex<Everything>>>,
    query: &str,
    limit: usize,
) -> Option<Vec<(FileEntry, i32)>> {
    let everything = everything.as_ref()?;
    let everything = everything.lock().ok()?;
    if query.trim().chars().count() < 2 {
        return None;
    }
    let wide: Vec<u16> = OsStr::new(query)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: 函数指针来自 Everything64.dll 的导出表；宽字符串以 0 结尾，缓冲区足够大。
    unsafe {
        let raw_limit = (limit.saturating_mul(3)).min(u32::MAX as usize) as u32;
        (everything.set_search)(wide.as_ptr());
        (everything.set_max)(raw_limit);
        if (everything.query)(1) == 0 {
            return None;
        }
        let count = (everything.num_results)().min(raw_limit);
        let mut out = Vec::with_capacity(limit.min(count as usize));
        let mut buf = vec![0u16; 32768];
        for index in 0..count {
            if out.len() >= limit {
                break;
            }
            let copied = (everything.result_path)(index, buf.as_mut_ptr(), buf.len() as u32);
            if copied == 0 {
                continue;
            }
            let path = PathBuf::from(String::from_utf16_lossy(&buf[..copied as usize]));
            if is_always_excluded_path(&path) {
                continue;
            }
            let is_dir = std::fs::metadata(&path)
                .map(|meta| meta.is_dir())
                .unwrap_or(false);
            if let Some(entry) = FileEntry::new(path, is_dir) {
                out.push((entry, 1000 - out.len() as i32));
            }
        }
        Some(out)
    }
}

pub(super) fn load_everything() -> Option<Everything> {
    let mut candidates = Vec::new();
    for env_key in ["ProgramFiles", "ProgramFiles(x86)"] {
        if let Some(dir) = std::env::var_os(env_key) {
            candidates.push(
                PathBuf::from(dir)
                    .join("Everything")
                    .join("Everything64.dll"),
            );
        }
    }
    for fallback in [
        "C:\\Program Files\\Everything\\Everything64.dll",
        "C:\\Program Files (x86)\\Everything\\Everything64.dll",
    ] {
        let p = PathBuf::from(fallback);
        if !candidates.contains(&p) {
            candidates.push(p);
        }
    }
    for candidate in candidates {
        if !candidate.is_file() {
            continue;
        }
        let wide: Vec<u16> = candidate
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
        // SAFETY: 仅从绝对系统安装目录加载 Everything64.dll；失败时 FreeLibrary 释放句柄。
        unsafe {
            let module = LoadLibraryW(wide.as_ptr());
            if module == 0 {
                continue;
            }
            let set_search = GetProcAddress(module, c"Everything_SetSearchW".as_ptr() as *const u8);
            let set_max = GetProcAddress(module, c"Everything_SetMax".as_ptr() as *const u8);
            let query = GetProcAddress(module, c"Everything_QueryW".as_ptr() as *const u8);
            let num_results =
                GetProcAddress(module, c"Everything_GetNumResults".as_ptr() as *const u8);
            let result_path = GetProcAddress(
                module,
                c"Everything_GetResultFullPathNameW".as_ptr() as *const u8,
            );
            if let (
                Some(set_search),
                Some(set_max),
                Some(query),
                Some(num_results),
                Some(result_path),
            ) = (set_search, set_max, query, num_results, result_path)
            {
                return Some(Everything {
                    set_search: std::mem::transmute::<
                        unsafe extern "system" fn() -> isize,
                        unsafe extern "system" fn(*const u16),
                    >(set_search),
                    set_max: std::mem::transmute::<
                        unsafe extern "system" fn() -> isize,
                        unsafe extern "system" fn(u32),
                    >(set_max),
                    query: std::mem::transmute::<
                        unsafe extern "system" fn() -> isize,
                        unsafe extern "system" fn(i32) -> i32,
                    >(query),
                    num_results: std::mem::transmute::<
                        unsafe extern "system" fn() -> isize,
                        unsafe extern "system" fn() -> u32,
                    >(num_results),
                    result_path: std::mem::transmute::<
                        unsafe extern "system" fn() -> isize,
                        unsafe extern "system" fn(u32, *mut u16, u32) -> u32,
                    >(result_path),
                });
            }
            FreeLibrary(module);
        }
    }
    None
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LoadLibraryW(name: *const u16) -> isize;
    fn FreeLibrary(module: isize) -> i32;
    fn GetProcAddress(
        module: isize,
        name: *const u8,
    ) -> Option<unsafe extern "system" fn() -> isize>;
}
