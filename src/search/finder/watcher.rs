//! 基于 ReadDirectoryChangesW 的目录变化监听（仅用于无 USN 日志的卷，如 FAT32/exFAT/SMB/云虚拟盘）。
//!
//! 监听线程只收集发生变化的父目录写入 `dirty` 集合（忽略索引缓存目录自身），
//! 由 `indexer::follow` 按秒批量触发三段式无锁刷新。

use std::collections::HashSet;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

use super::drives::long_path;

const INVALID_HANDLE_VALUE: isize = -1;
const FILE_LIST_DIRECTORY: u32 = 0x0001;
const FILE_SHARE_READ_WRITE_DELETE: u32 = 0x0007;
const OPEN_EXISTING: u32 = 3;
const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
const FILE_NOTIFY_CHANGE: u32 = 0x0000_001B;

#[repr(C)]
struct FileNotifyInformation {
    next_entry_offset: u32,
    action: u32,
    file_name_length: u32,
    file_name: [u16; 1],
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn CreateFileW(
        name: *const u16,
        access: u32,
        share: u32,
        security: *const core::ffi::c_void,
        creation: u32,
        flags: u32,
        template: isize,
    ) -> isize;
    fn ReadDirectoryChangesW(
        handle: isize,
        buffer: *mut core::ffi::c_void,
        length: u32,
        subtree: i32,
        filter: u32,
        returned: *mut u32,
        overlapped: *mut core::ffi::c_void,
        completion: *mut core::ffi::c_void,
    ) -> i32;
    fn CancelIoEx(handle: isize, overlapped: *const core::ffi::c_void) -> i32;
    fn CloseHandle(handle: isize) -> i32;
}

/// 监听线程生命周期守卫：析构时通过 CancelIoEx 唤醒阻塞读取并等待线程退出释放根目录句柄。
pub(super) struct WatcherGuard {
    stop: Arc<AtomicBool>,
    handle: Arc<Mutex<isize>>,
    thread: Option<std::thread::JoinHandle<()>>,
}

impl Drop for WatcherGuard {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Ok(guard) = self.handle.lock()
            && *guard != INVALID_HANDLE_VALUE
        {
            // SAFETY: 持有句柄互斥锁期间调用 CancelIoEx，确保句柄尚未被 CloseHandle。
            unsafe {
                CancelIoEx(*guard, std::ptr::null());
            }
        }
        if let Some(t) = self.thread.take() {
            let _ = t.join();
        }
    }
}

/// 为非日志卷启动 `ReadDirectoryChangesW` 递归监听，将变动父目录写入 `dirty`。
pub(super) fn spawn_directory_watcher(
    root: PathBuf,
    ignore_dir: PathBuf,
    dirty: Arc<Mutex<HashSet<PathBuf>>>,
) -> Option<WatcherGuard> {
    let stop = Arc::new(AtomicBool::new(false));
    let handle_slot = Arc::new(Mutex::new(INVALID_HANDLE_VALUE));
    let worker_stop = Arc::clone(&stop);
    let worker_handle = Arc::clone(&handle_slot);
    let ignore_lower = ignore_dir
        .to_string_lossy()
        .trim_end_matches(['\\', '/'])
        .to_lowercase();

    let thread = std::thread::Builder::new()
        .name("rt-watch".into())
        .spawn(move || {
            let wide = long_path(&root);
            // SAFETY: wide 以 0 结尾；目录句柄受 worker_handle 保护并在退出时关闭一次。
            let handle = unsafe {
                CreateFileW(
                    wide.as_ptr(),
                    FILE_LIST_DIRECTORY,
                    FILE_SHARE_READ_WRITE_DELETE,
                    std::ptr::null(),
                    OPEN_EXISTING,
                    FILE_FLAG_BACKUP_SEMANTICS,
                    0,
                )
            };
            if handle == INVALID_HANDLE_VALUE {
                return;
            }
            if let Ok(mut guard) = worker_handle.lock() {
                if worker_stop.load(Ordering::SeqCst) {
                    // SAFETY: 刚创建且未存入锁，仅此关闭一次。
                    unsafe { CloseHandle(handle) };
                    return;
                }
                *guard = handle;
            }
            let mut buffer = vec![0u64; 8192];
            let buf_bytes = buffer.len() * std::mem::size_of::<u64>();
            let name_field_off = std::mem::offset_of!(FileNotifyInformation, file_name);
            let entry_align = std::mem::align_of::<FileNotifyInformation>();
            while !worker_stop.load(Ordering::SeqCst) {
                let mut returned = 0u32;
                // SAFETY: buffer 为 64 KiB 8 字节对齐缓冲；同步读取在事件到达或 CancelIoEx 时返回。
                let ok = unsafe {
                    ReadDirectoryChangesW(
                        handle,
                        buffer.as_mut_ptr().cast(),
                        buf_bytes as u32,
                        1,
                        FILE_NOTIFY_CHANGE,
                        &mut returned,
                        std::ptr::null_mut(),
                        std::ptr::null_mut(),
                    )
                };
                if ok == 0 || worker_stop.load(Ordering::SeqCst) {
                    break;
                }
                // returned == 0 表示内核通知缓冲溢出，标记根目录需重新核对。
                if returned == 0 {
                    if let Ok(mut set) = dirty.lock() {
                        set.insert(root.clone());
                    }
                    continue;
                }
                let valid_bytes = (returned as usize).min(buf_bytes);
                let base = buffer.as_ptr() as *const u8;
                let mut offset = 0usize;
                let mut batch = Vec::new();
                loop {
                    if !offset.is_multiple_of(entry_align) || offset + name_field_off > valid_bytes
                    {
                        break;
                    }
                    // SAFETY: offset 按 FileNotifyInformation 对齐且头部字段落在 valid_bytes 内。
                    let info = unsafe { &*(base.add(offset).cast::<FileNotifyInformation>()) };
                    let byte_len = info.file_name_length as usize;
                    let Some(name_end) = offset
                        .checked_add(name_field_off)
                        .and_then(|start| start.checked_add(byte_len))
                    else {
                        break;
                    };
                    if name_end > valid_bytes {
                        break;
                    }
                    let name_len = byte_len / 2;
                    if name_len > 0 {
                        // SAFETY: name_end <= valid_bytes，且 file_name 偏移对齐于 u16。
                        let name = unsafe {
                            std::slice::from_raw_parts(info.file_name.as_ptr(), name_len)
                        };
                        let full = root.join(String::from_utf16_lossy(name));
                        if !ignore_lower.is_empty()
                            && full
                                .to_string_lossy()
                                .to_lowercase()
                                .starts_with(&ignore_lower)
                        {
                            // 忽略索引缓存目录自身的写入，避免刷新自激风暴。
                        } else if let Some(parent) = full.parent() {
                            batch.push(parent.to_path_buf());
                        }
                    }
                    if info.next_entry_offset == 0 {
                        break;
                    }
                    let Some(next) = offset.checked_add(info.next_entry_offset as usize) else {
                        break;
                    };
                    if next <= offset || next >= valid_bytes {
                        break;
                    }
                    offset = next;
                }
                if !batch.is_empty()
                    && let Ok(mut set) = dirty.lock()
                {
                    for p in batch {
                        set.insert(p);
                    }
                }
            }
            if let Ok(mut guard) = worker_handle.lock() {
                let h = std::mem::replace(&mut *guard, INVALID_HANDLE_VALUE);
                if h != INVALID_HANDLE_VALUE {
                    // SAFETY: 在锁保护下仅关闭一次，Drop 中不会再对其调用 CancelIoEx。
                    unsafe {
                        CloseHandle(h);
                    }
                }
            }
        })
        .ok()?;

    Some(WatcherGuard {
        stop,
        handle: handle_slot,
        thread: Some(thread),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    #[test]
    fn watcher_reports_created_file_parent_and_ignores_cache_dir() {
        let dir = std::env::temp_dir().join(format!("rt-watch-{}", std::process::id()));
        let ignore = dir.join("cache");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&ignore).unwrap();
        let dirty = Arc::new(Mutex::new(HashSet::new()));
        let guard = spawn_directory_watcher(dir.clone(), ignore.clone(), Arc::clone(&dirty))
            .expect("应成功启动目录监听");
        std::thread::sleep(Duration::from_millis(120));
        std::fs::write(ignore.join("skip.rfidx"), "skip").unwrap();
        std::thread::sleep(Duration::from_millis(120));
        assert!(dirty.lock().unwrap().is_empty(), "缓存目录写入应被忽略");
        std::fs::write(dir.join("watched.txt"), "watch").unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while dirty.lock().unwrap().is_empty() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(dirty.lock().unwrap().contains(&dir));
        drop(guard);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
