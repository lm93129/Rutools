//! API Key 的 Windows DPAPI 加密存储。
//!
//! 密钥文件位于 `<data_dir>/translate-keys/<provider-id>.bin`，使用当前用户范围的
//! `CryptProtectData` / `CryptUnprotectData` 加密；失败直接报错，绝不降级明文。

use std::fs;
use std::path::{Path, PathBuf};
use std::ptr;

use crate::store;

const CRYPTPROTECT_UI_FORBIDDEN: u32 = 0x01;

#[repr(C)]
struct DataBlob {
    cb_data: u32,
    pb_data: *mut u8,
}

#[link(name = "crypt32")]
unsafe extern "system" {
    fn CryptProtectData(
        data_in: *const DataBlob,
        data_descr: *const u16,
        optional_entropy: *const DataBlob,
        reserved: *mut core::ffi::c_void,
        prompt_struct: *const core::ffi::c_void,
        flags: u32,
        data_out: *mut DataBlob,
    ) -> i32;

    fn CryptUnprotectData(
        data_in: *const DataBlob,
        data_descr: *mut *mut u16,
        optional_entropy: *const DataBlob,
        reserved: *mut core::ffi::c_void,
        prompt_struct: *const core::ffi::c_void,
        flags: u32,
        data_out: *mut DataBlob,
    ) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn LocalFree(mem: *mut core::ffi::c_void) -> *mut core::ffi::c_void;
}

fn valid_id(provider_id: &str) -> bool {
    !provider_id.is_empty()
        && provider_id
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}

fn key_path(provider_id: &str) -> Option<PathBuf> {
    if !valid_id(provider_id) {
        return None;
    }
    Some(
        store::data_dir()?
            .join("translate-keys")
            .join(format!("{provider_id}.bin")),
    )
}

pub fn has_key(provider_id: &str) -> bool {
    key_path(provider_id).is_some_and(|p| p.is_file())
}

pub fn load_key(provider_id: &str) -> Option<String> {
    let path = key_path(provider_id)?;
    load_key_at(&path)
}

pub fn save_key(provider_id: &str, key: &str) -> Result<(), String> {
    let path = key_path(provider_id).ok_or_else(|| "无法确定密钥存储路径".to_string())?;
    save_key_at(&path, key)
}

pub fn clear_key(provider_id: &str) -> Result<(), String> {
    let path = key_path(provider_id).ok_or_else(|| "无法确定密钥存储路径".to_string())?;
    clear_key_at(&path)
}

fn load_key_at(path: &Path) -> Option<String> {
    let encrypted = fs::read(path).ok()?;
    let plain = unprotect(&encrypted).ok()?;
    let text = String::from_utf8(plain).ok()?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_string())
    }
}

fn save_key_at(path: &Path, key: &str) -> Result<(), String> {
    let trimmed = key.trim();
    if trimmed.is_empty() {
        return Err("API Key 不能为空".to_string());
    }
    let encrypted = protect(trimmed.as_bytes())?;
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir).map_err(|_| "创建密钥目录失败".to_string())?;
    }
    let tmp = path.with_extension("bin.tmp");
    fs::write(&tmp, &encrypted).map_err(|_| "写入临时密钥文件失败".to_string())?;
    if fs::rename(&tmp, path).is_err() {
        let _ = fs::remove_file(&tmp);
        return Err("保存密钥文件失败".to_string());
    }
    Ok(())
}

fn clear_key_at(path: &Path) -> Result<(), String> {
    if !path.exists() {
        return Ok(());
    }
    fs::remove_file(path).map_err(|_| "清除密钥文件失败".to_string())
}

fn protect(input: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = DataBlob {
        cb_data: 0,
        pb_data: ptr::null_mut(),
    };
    let data_in = DataBlob {
        cb_data: u32::try_from(input.len()).map_err(|_| "密钥过长".to_string())?,
        // DPAPI 仅读取 data_in；结构体本身要求 *mut u8。
        pb_data: input.as_ptr().cast_mut(),
    };
    // Safety: data_in 在调用期间有效；out 由 DPAPI 分配，返回成功后立刻拷贝并用 LocalFree 释放。
    let ok = unsafe {
        CryptProtectData(
            &data_in,
            ptr::null(),
            ptr::null(),
            ptr::null_mut(),
            ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out,
        )
    };
    if ok == 0 || out.pb_data.is_null() {
        return Err("DPAPI 加密失败".to_string());
    }
    // SAFETY: 已校验 CryptProtectData 成功且 out.pb_data 非空，out.cb_data 为其有效字节数；
    // 拷贝完成后立即调用 LocalFree 释放。
    let bytes = unsafe {
        let slice = std::slice::from_raw_parts(out.pb_data, out.cb_data as usize);
        let vec = slice.to_vec();
        LocalFree(out.pb_data.cast());
        vec
    };
    Ok(bytes)
}

fn unprotect(input: &[u8]) -> Result<Vec<u8>, String> {
    if input.is_empty() {
        return Err("密文为空".to_string());
    }
    let mut out = DataBlob {
        cb_data: 0,
        pb_data: ptr::null_mut(),
    };
    let data_in = DataBlob {
        cb_data: u32::try_from(input.len()).map_err(|_| "密文过长".to_string())?,
        pb_data: input.as_ptr().cast_mut(),
    };
    // Safety: data_in 在调用期间有效；out 由 DPAPI 分配，返回成功后立刻拷贝并用 LocalFree 释放。
    let ok = unsafe {
        CryptUnprotectData(
            &data_in,
            ptr::null_mut(),
            ptr::null(),
            ptr::null_mut(),
            ptr::null(),
            CRYPTPROTECT_UI_FORBIDDEN,
            &mut out,
        )
    };
    if ok == 0 || out.pb_data.is_null() {
        return Err("DPAPI 解密失败".to_string());
    }
    // SAFETY: 已校验 CryptUnprotectData 成功且 out.pb_data 非空，out.cb_data 为其有效字节数；
    // 拷贝完成后立即调用 LocalFree 释放。
    let bytes = unsafe {
        let slice = std::slice::from_raw_parts(out.pb_data, out.cb_data as usize);
        let vec = slice.to_vec();
        LocalFree(out.pb_data.cast());
        vec
    };
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dpapi_round_trip_and_corrupt_file() {
        let dir = std::env::temp_dir().join(format!("rt-dpapi-{}", std::process::id()));
        let path = dir.join("deepl.bin");
        let _ = fs::remove_dir_all(&dir);

        save_key_at(&path, "  dummy-test-value-123  ").unwrap();
        let raw = fs::read(&path).unwrap();
        assert!(!String::from_utf8_lossy(&raw).contains("dummy-test-value-123"));
        assert_eq!(load_key_at(&path).as_deref(), Some("dummy-test-value-123"));

        // 损坏密文不 panic，返回 None。
        fs::write(&path, b"not-valid-dpapi-blob").unwrap();
        assert_eq!(load_key_at(&path), None);

        clear_key_at(&path).unwrap();
        assert!(!path.exists());
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_invalid_provider_ids() {
        assert!(valid_id("deepl"));
        assert!(valid_id("edge-web"));
        assert!(!valid_id(""));
        assert!(!valid_id("../deepl"));
        assert!(!valid_id("a\\b"));
    }
}
