//! 卷变更日志（USN Journal），免管理员权限读取：判断自某个游标以来哪些目录发生过变更。
//!
//! 对照 `rustyfiles/crates/rf-win/src/usn.rs` 实现：
//! - `FSCTL_QUERY_USN_JOURNAL` 在任意目录句柄（`FILE_READ_ATTRIBUTES`）上即可查询；
//! - `FSCTL_READ_UNPRIVILEGED_USN_JOURNAL`（Windows 10 1709+）不返回文件名，但保留
//!   `ParentFileReferenceNumber`，足够索引器定位变动目录并重列。

use std::collections::HashSet;
use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::Path;

const INVALID_HANDLE_VALUE: isize = -1;
const FILE_READ_ATTRIBUTES: u32 = 0x0080;
const FILE_SHARE_READ_WRITE_DELETE: u32 = 0x0007;
const OPEN_EXISTING: u32 = 3;
const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
const FSCTL_QUERY_USN_JOURNAL: u32 = 590_068;
const FSCTL_READ_UNPRIVILEGED_USN_JOURNAL: u32 = 590_763;

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct UsnJournalDataV0 {
    usn_journal_id: u64,
    first_usn: i64,
    next_usn: i64,
    lowest_valid_usn: i64,
    max_usn: i64,
    maximum_size: u64,
    allocation_delta: u64,
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ReadUsnJournalDataV1 {
    start_usn: i64,
    reason_mask: u32,
    return_only_on_close: u32,
    timeout: u64,
    bytes_to_wait_for: u64,
    usn_journal_id: u64,
    min_major_version: u16,
    max_major_version: u16,
}

#[repr(C)]
#[derive(Clone, Copy)]
struct UsnRecordV2 {
    record_length: u32,
    major_version: u16,
    minor_version: u16,
    file_reference_number: u64,
    parent_file_reference_number: u64,
    usn: i64,
    timestamp: i64,
    reason: u32,
    source_info: u32,
    security_id: u32,
    file_attributes: u32,
    file_name_length: u16,
    file_name_offset: u16,
    file_name: [u16; 1],
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct ByHandleFileInformation {
    file_attributes: u32,
    creation_time: [u32; 2],
    last_access_time: [u32; 2],
    last_write_time: [u32; 2],
    volume_serial_number: u32,
    file_size_high: u32,
    file_size_low: u32,
    number_of_links: u32,
    file_index_high: u32,
    file_index_low: u32,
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
    fn DeviceIoControl(
        device: isize,
        io_control_code: u32,
        in_buffer: *const core::ffi::c_void,
        in_buffer_size: u32,
        out_buffer: *mut core::ffi::c_void,
        out_buffer_size: u32,
        bytes_returned: *mut u32,
        overlapped: *mut core::ffi::c_void,
    ) -> i32;
    fn GetFileInformationByHandle(handle: isize, info: *mut ByHandleFileInformation) -> i32;
    fn CloseHandle(handle: isize) -> i32;
}

/// 卷变更日志的当前游标位置。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Journal {
    /// 日志被删除重建后会变化，旧游标失效。
    pub id: u64,
    /// 日志仍保留的最早一条记录（更早的记录已回绕丢弃）。
    pub first: i64,
    /// 下一条记录将要写入的位置。
    pub next: i64,
}

/// 无法从保存游标继续读取变更的原因。
#[derive(Debug, PartialEq, Eq)]
pub enum Gap {
    /// 日志被重建、记录已回绕丢失或变更量超限：需要重新全量扫描。
    Lost,
    /// 当前无日志或读取短暂失败。
    Unreadable,
}

struct Handle(isize);

impl Drop for Handle {
    fn drop(&mut self) {
        // SAFETY: Handle 独占由 CreateFileW 返回的有效句柄，仅在 Drop 中关闭一次。
        unsafe {
            CloseHandle(self.0);
        }
    }
}

fn wide_nul(s: &OsStr) -> Vec<u16> {
    s.encode_wide().chain(std::iter::once(0)).collect()
}

fn open(path: &Path) -> Option<Handle> {
    let w = wide_nul(path.as_os_str());
    // SAFETY: w 以 0 结尾；只请求 FILE_READ_ATTRIBUTES 打开目录/文件对象。
    let h = unsafe {
        CreateFileW(
            w.as_ptr(),
            FILE_READ_ATTRIBUTES,
            FILE_SHARE_READ_WRITE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            0,
        )
    };
    if h == INVALID_HANDLE_VALUE {
        None
    } else {
        Some(Handle(h))
    }
}

fn query_handle(h: isize) -> Option<Journal> {
    let mut jd = UsnJournalDataV0::default();
    let mut got = 0u32;
    // SAFETY: h 为有效句柄，jd 为完整可写栈结构，缓冲区长度与其大小一致。
    let ok = unsafe {
        DeviceIoControl(
            h,
            FSCTL_QUERY_USN_JOURNAL,
            std::ptr::null(),
            0,
            (&mut jd as *mut UsnJournalDataV0).cast(),
            std::mem::size_of::<UsnJournalDataV0>() as u32,
            &mut got,
            std::ptr::null_mut(),
        )
    };
    (ok != 0).then_some(Journal {
        id: jd.usn_journal_id,
        first: jd.first_usn,
        next: jd.next_usn,
    })
}

/// 查询 `path` 所在卷的 USN 日志；无日志（FAT/exFAT/网络盘/已禁用）返回 `None`。
pub fn query(path: &Path) -> Option<Journal> {
    let h = open(path)?;
    query_handle(h.0)
}

/// 收集自 `from`（与 `id` 配对的旧 `next`）以来发生创建/删除/重命名/修改的父目录 FRN 集合，
/// 并返回本次读到的最新 `next` 游标。变动目录数超过 `max` 时返回 `Err(Gap::Lost)`。
pub fn changed_folders(
    path: &Path,
    id: u64,
    from: i64,
    max: usize,
) -> Result<(HashSet<u64>, i64), Gap> {
    let h = open(path).ok_or(Gap::Unreadable)?;
    let j = query_handle(h.0).ok_or(Gap::Unreadable)?;
    if j.id != id || from < j.first || from > j.next {
        return Err(Gap::Lost);
    }
    let mut req = ReadUsnJournalDataV1 {
        start_usn: from,
        reason_mask: u32::MAX,
        return_only_on_close: 0,
        timeout: 0,
        bytes_to_wait_for: 0,
        usn_journal_id: id,
        min_major_version: 2,
        max_major_version: 2,
    };
    let mut buf = vec![0u8; 1 << 16];
    let mut folders = HashSet::new();
    let mut at = from;
    let rec_size = std::mem::size_of::<UsnRecordV2>();
    while at < j.next {
        let mut got = 0u32;
        // SAFETY: h 为有效句柄，req 与 buf 的指针和长度均有效，且采用同步调用无异步重叠生命周期问题。
        let ok = unsafe {
            DeviceIoControl(
                h.0,
                FSCTL_READ_UNPRIVILEGED_USN_JOURNAL,
                (&req as *const ReadUsnJournalDataV1).cast(),
                std::mem::size_of::<ReadUsnJournalDataV1>() as u32,
                buf.as_mut_ptr().cast(),
                buf.len() as u32,
                &mut got,
                std::ptr::null_mut(),
            )
        };
        if ok == 0 {
            return Err(match query_handle(h.0) {
                Some(now) if now.id == id && at >= now.first => Gap::Unreadable,
                _ => Gap::Lost,
            });
        }
        let valid = (got as usize).min(buf.len());
        if valid < 8 {
            break;
        }
        let next = i64::from_le_bytes(buf[..8].try_into().unwrap_or([0; 8]));
        let mut off = 8usize;
        while off + rec_size <= valid {
            // SAFETY: 已校验 `off + rec_size <= valid`，使用 read_unaligned 不依赖缓冲区对齐。
            let rec: UsnRecordV2 =
                unsafe { std::ptr::read_unaligned(buf.as_ptr().add(off).cast::<UsnRecordV2>()) };
            let rlen = rec.record_length as usize;
            if rlen < 8 || off + rlen > valid {
                break;
            }
            if rec.major_version == 2 {
                folders.insert(rec.parent_file_reference_number);
                if folders.len() > max {
                    return Err(Gap::Lost);
                }
            }
            off += rlen;
        }
        if next <= at {
            break;
        }
        at = next;
        req.start_usn = next;
    }
    Ok((folders, at))
}

/// 获取文件或目录在卷上的 64 位文件 ID（与 USN 记录的父目录引用号口径一致）。
pub fn file_id(path: &Path) -> Option<u64> {
    let h = open(path)?;
    let mut info = ByHandleFileInformation::default();
    // SAFETY: h 为有效句柄，info 为完整可写栈结构。
    let ok = unsafe { GetFileInformationByHandle(h.0, &mut info) };
    (ok != 0).then_some(((info.file_index_high as u64) << 32) | info.file_index_low as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_file_shows_up_as_a_changed_folder() {
        let dir = std::env::temp_dir().join(format!("rt-usn-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let Some(j) = query(&dir) else {
            eprintln!("当前卷无 USN 变更日志，跳过测试");
            let _ = std::fs::remove_dir_all(&dir);
            return;
        };
        std::fs::write(dir.join("a.txt"), b"x").unwrap();
        let (folders, next) = changed_folders(&dir, j.id, j.next, 100_000).unwrap();
        assert!(next >= j.next);
        assert!(
            folders.contains(&file_id(&dir).unwrap()),
            "临时目录应出现在变动目录集合中"
        );
        // 错误的日志 ID 必须被拒绝为 Gap::Lost。
        assert_eq!(
            changed_folders(&dir, j.id ^ 1, j.next, 10).unwrap_err(),
            Gap::Lost
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
