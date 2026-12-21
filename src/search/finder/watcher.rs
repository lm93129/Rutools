//! 基于 ReadDirectoryChangesW 的目录变化监听与线程生命周期守卫。

use std::os::windows::ffi::OsStrExt;
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Sender;
use std::sync::{Arc, Mutex};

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

/// 监听线程生命周期守卫：析构时通过 CancelIoEx 唤醒阻塞的 ReadDirectoryChangesW 并安全回收句柄。
pub(super) struct WatcherGuard {
    stop: Arc<AtomicBool>,
    handle: Arc<Mutex<isize>>,
}

impl Drop for WatcherGuard {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Ok(guard) = self.handle.lock()
            && *guard != INVALID_HANDLE_VALUE
        {
            // SAFETY: 在持有句柄互斥锁期间调用 CancelIoEx，确保句柄尚未被 CloseHandle。
            unsafe {
                CancelIoEx(*guard, std::ptr::null());
            }
        }
    }
}

/// 为一个扫描根启动 ReadDirectoryChangesW 监听；事件只发路径，索引更新在主线程做。
pub(super) fn spawn_directory_watcher(root: PathBuf, tx: Sender<PathBuf>) -> WatcherGuard {
    let stop = Arc::new(AtomicBool::new(false));
    let handle_slot = Arc::new(Mutex::new(INVALID_HANDLE_VALUE));
    let worker_stop = Arc::clone(&stop);
    let worker_handle = Arc::clone(&handle_slot);
    std::thread::spawn(move || {
        let wide: Vec<u16> = root
            .as_os_str()
            .encode_wide()
            .chain(std::iter::once(0))
            .collect();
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
            // SAFETY: buffer 为 64KB 的 8 字节对齐缓冲区；同步读取会在事件到达或 CancelIoEx 时返回。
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
            // returned == 0 表示内核通知缓冲溢出，触发根目录刷新并继续监听。
            if returned == 0 {
                if tx.send(root.clone()).is_err() {
                    break;
                }
                continue;
            }
            let valid_bytes = (returned as usize).min(buf_bytes);
            let base = buffer.as_ptr() as *const u8;
            let mut offset = 0usize;
            let mut receiver_closed = false;
            loop {
                if !offset.is_multiple_of(entry_align) || offset + name_field_off > valid_bytes {
                    break;
                }
                // SAFETY: offset 按 FileNotifyInformation 对齐且头部字段完整落在 valid_bytes 内。
                let info = unsafe { &*(base.add(offset) as *const FileNotifyInformation) };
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
                    let name =
                        unsafe { std::slice::from_raw_parts(info.file_name.as_ptr(), name_len) };
                    if tx.send(root.join(String::from_utf16_lossy(name))).is_err() {
                        receiver_closed = true;
                        break;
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
            if receiver_closed {
                break;
            }
        }
        if let Ok(mut guard) = worker_handle.lock() {
            let h = std::mem::replace(&mut *guard, INVALID_HANDLE_VALUE);
            if h != INVALID_HANDLE_VALUE {
                // SAFETY: handle 在锁保护下只关闭一次，Drop 中不会再对其调用 CancelIoEx。
                unsafe {
                    CloseHandle(h);
                }
            }
        }
    });
    WatcherGuard {
        stop,
        handle: handle_slot,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc;
    use std::time::Duration;

    #[test]
    fn watcher_reports_created_file() {
        let dir = std::env::temp_dir().join(format!("rt-watch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let (tx, rx) = mpsc::channel();
        let _guard = spawn_directory_watcher(dir.clone(), tx);
        std::thread::sleep(Duration::from_millis(150));
        let path = dir.join("watched.txt");
        std::fs::write(&path, "watch").unwrap();
        let event = rx.recv_timeout(Duration::from_secs(3)).unwrap();
        assert!(event.ends_with("watched.txt"));
        drop(_guard);
        std::thread::sleep(Duration::from_millis(50));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
