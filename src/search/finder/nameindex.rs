//! 紧凑名称索引（SoA + 全局唯一文件名驻留池 + 目录 FRN 映射 + 双阶段位图搜索 +
//! 唯一名拼音缓存 + 三段式无锁刷新 + `.rfidx` v3 / 56B `.rfpos` 持久化）。
//!
//! 架构与算法对照 `rustyfiles/crates/rf-win/src/nameindex.rs` 实现：
//! - 每个节点固定 9 字节：`parent: u32`、`name_id: u32`、`flags: u8`；
//! - 节点 0 是索引根本身；所有不同文件名在 `Names` 池中仅存一份；
//! - 搜索先在唯一名表上并行匹配生成位图，再并行扫描 `name_id` 数组并通过 `valid()` 回溯祖先；
//! - 删除目录仅标记 `REMOVED` 墓碑，不遍历子树；死条目超 20% 时在保存前执行 `compact()`。

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::{Instant, UNIX_EPOCH};

use crate::search;

use super::drives::{self, long_path};
use super::matcher::{Matcher, fold_search};
use super::scan::{ExcludeRules, now_secs};
use super::{FileEntry, usn};

const NONE: u32 = u32::MAX;
const DIR: u8 = 1;
const HIDDEN: u8 = 2;
const REPARSE: u8 = 4;
const CLOUD: u8 = 8;
const REMOVED: u8 = 128;

const FILE_ATTR_DIRECTORY: u32 = 0x0010;
const FILE_ATTR_HIDDEN: u32 = 0x0002;
const FILE_ATTR_SYSTEM: u32 = 0x0004;
const FILE_ATTR_REPARSE_POINT: u32 = 0x0400;

const GENERIC_READ: u32 = 0x8000_0000;
const FILE_SHARE_READ_WRITE_DELETE: u32 = 0x0007;
const OPEN_EXISTING: u32 = 3;
const FILE_FLAG_BACKUP_SEMANTICS: u32 = 0x0200_0000;
const INVALID_HANDLE_VALUE: isize = -1;
const ERROR_ACCESS_DENIED: u32 = 5;
const ERROR_FILE_NOT_FOUND: u32 = 2;
const ERROR_NO_MORE_FILES: u32 = 18;
const FILE_ID_EXTD_DIRECTORY_INFO: i32 = 19;
const FILE_ID_EXTD_DIRECTORY_RESTART_INFO: i32 = 20;
const FIND_EX_INFO_BASIC: i32 = 1;
const FIND_EX_SEARCH_NAME_MATCH: i32 = 0;
const FIND_FIRST_EX_LARGE_FETCH: u32 = 2;
const THREAD_PRIORITY_BELOW_NORMAL: i32 = -1;
const THREAD_MODE_BACKGROUND_BEGIN: i32 = 0x0001_0000;

const INDEX_MAGIC: &[u8; 8] = b"RFNIX\0\0\x03";
const POS_MAGIC: &[u8; 8] = b"RFPOS\0\0\x01";
const POS_BYTES: usize = 56;
const PARALLEL_NAMES_THRESHOLD: usize = 4_096;
const PARALLEL_ENTRIES_THRESHOLD: usize = 32_768;
const MAX_JOURNAL_CHANGED_FOLDERS: usize = 200_000;

#[repr(C)]
struct FileIdExtdDirInfo {
    next_entry_offset: u32,
    file_index: u32,
    creation_time: i64,
    last_access_time: i64,
    last_write_time: i64,
    change_time: i64,
    end_of_file: i64,
    allocation_size: i64,
    file_attributes: u32,
    file_name_length: u32,
    ea_size: u32,
    reparse_point_tag: u32,
    file_id: [u8; 16],
    file_name: [u16; 1],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct Win32FindDataW {
    file_attributes: u32,
    creation_time: [u32; 2],
    last_access_time: [u32; 2],
    last_write_time: [u32; 2],
    file_size_high: u32,
    file_size_low: u32,
    reserved0: u32,
    reserved1: u32,
    file_name: [u16; 260],
    alternate_file_name: [u16; 14],
}

impl Default for Win32FindDataW {
    fn default() -> Self {
        // SAFETY: 所有字段均为整数或整数数组，全零位模式合法。
        unsafe { core::mem::zeroed() }
    }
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
    fn GetFileInformationByHandleEx(
        handle: isize,
        class: i32,
        info: *mut core::ffi::c_void,
        buffer_size: u32,
    ) -> i32;
    fn FindFirstFileExW(
        pattern: *const u16,
        info_level: i32,
        data: *mut core::ffi::c_void,
        search_op: i32,
        search_filter: *mut core::ffi::c_void,
        flags: u32,
    ) -> isize;
    fn FindNextFileW(handle: isize, data: *mut Win32FindDataW) -> i32;
    fn FindClose(handle: isize) -> i32;
    fn CloseHandle(handle: isize) -> i32;
    fn GetLastError() -> u32;
    fn GetCurrentThread() -> isize;
    fn SetThreadPriority(thread: isize, priority: i32) -> i32;
}

/// 机械盘遍历全局互斥锁：防止多块机械盘或同盘多分区并发寻道产生剧烈抖动与噪音。
static SPINNING_WALK: Mutex<()> = Mutex::new(());
static SAVE_SEQ: AtomicU64 = AtomicU64::new(0);

/// 构建过程共享计数（供设置页进度条与跳过/无权限统计实时读取）。
#[derive(Default)]
pub struct BuildCounters {
    pub entries: AtomicUsize,
    pub skipped: AtomicUsize,
    pub denied: AtomicUsize,
}

impl BuildCounters {
    pub fn reset(&self) {
        self.entries.store(0, Ordering::Relaxed);
        self.skipped.store(0, Ordering::Relaxed);
        self.denied.store(0, Ordering::Relaxed);
    }
}

/// 开放寻址 ID 哈希集合：每个槽仅占 4 字节（不复制存储 key），负载上限 7/8，删除采用后向回填。
struct IdTable {
    slots: Vec<u32>,
    len: usize,
}

impl IdTable {
    fn new() -> Self {
        Self {
            slots: Vec::new(),
            len: 0,
        }
    }

    fn mask(&self) -> usize {
        self.slots.len() - 1
    }

    fn find(&self, hash: u64, is: impl Fn(u32) -> bool) -> Option<u32> {
        if self.slots.is_empty() {
            return None;
        }
        let mut at = hash as usize & self.mask();
        loop {
            match self.slots[at] {
                NONE => return None,
                id if is(id) => return Some(id),
                _ => at = (at + 1) & self.mask(),
            }
        }
    }

    fn insert(&mut self, hash: u64, id: u32, hash_of: impl Fn(u32) -> u64) {
        if (self.len + 1) * 8 > self.slots.len() * 7 {
            self.grow((self.len + 1).max(16), &hash_of);
        }
        let mut at = hash as usize & self.mask();
        while self.slots[at] != NONE {
            at = (at + 1) & self.mask();
        }
        self.slots[at] = id;
        self.len += 1;
    }

    fn grow(&mut self, n: usize, hash_of: &impl Fn(u32) -> u64) {
        let size = (n * 8 / 7 + 1).next_power_of_two().max(16);
        if size <= self.slots.len() {
            return;
        }
        let old = std::mem::replace(&mut self.slots, vec![NONE; size]);
        let mask = size - 1;
        for id in old.into_iter().filter(|&id| id != NONE) {
            let mut at = hash_of(id) as usize & mask;
            while self.slots[at] != NONE {
                at = (at + 1) & mask;
            }
            self.slots[at] = id;
        }
    }

    fn remove(&mut self, hash: u64, id: u32, hash_of: impl Fn(u32) -> u64) {
        if self.slots.is_empty() {
            return;
        }
        let mask = self.mask();
        let mut at = hash as usize & mask;
        loop {
            match self.slots[at] {
                NONE => return,
                x if x == id => break,
                _ => at = (at + 1) & mask,
            }
        }
        self.slots[at] = NONE;
        self.len -= 1;
        let mut hole = at;
        let mut next = (at + 1) & mask;
        while self.slots[next] != NONE {
            let home = hash_of(self.slots[next]) as usize & mask;
            let between = if hole <= next {
                hole < home && home <= next
            } else {
                hole < home || home <= next
            };
            if !between {
                self.slots[hole] = self.slots[next];
                self.slots[next] = NONE;
                hole = next;
            }
            next = (next + 1) & mask;
        }
    }

    fn clear(&mut self) {
        self.slots = Vec::new();
        self.len = 0;
    }

    #[allow(dead_code)]
    #[cfg(test)]
    fn memory(&self) -> usize {
        self.slots.capacity() * 4
    }
}

/// 唯一文件名表上的增量扁平拼音缓存（`Names` 只追加不删除，因此 `name_id` 永久稳定）。
///
/// 采用连续字节池 + 偏移表存储，避免每条 `Box<Pinyin>` 产生多次小对象堆分配。
#[derive(Default)]
struct PinyinCache {
    built_for_names: usize,
    name_ids: Vec<u32>,
    /// 长度 = `2 * name_ids.len() + 1`（空时为空或 `[0]`）。
    /// 第 `i` 项 `full = &bytes[offsets[2*i]..offsets[2*i+1]]`，
    /// `initials = &bytes[offsets[2*i+1]..offsets[2*i+2]]`。
    offsets: Vec<u32>,
    bytes: Vec<u8>,
}

impl PinyinCache {
    fn iter(&self) -> impl Iterator<Item = (u32, &str, &str)> + '_ {
        self.name_ids.iter().enumerate().map(|(i, &id)| {
            let s0 = self.offsets[2 * i] as usize;
            let s1 = self.offsets[2 * i + 1] as usize;
            let s2 = self.offsets[2 * i + 2] as usize;
            let full = std::str::from_utf8(&self.bytes[s0..s1]).unwrap_or("");
            let initials = std::str::from_utf8(&self.bytes[s1..s2]).unwrap_or("");
            (id, full, initials)
        })
    }

    fn shrink_to_fit(&mut self) {
        self.name_ids.shrink_to_fit();
        self.offsets.shrink_to_fit();
        self.bytes.shrink_to_fit();
    }

    #[allow(dead_code)]
    #[cfg(test)]
    fn memory(&self) -> usize {
        self.name_ids.capacity() * 4 + self.offsets.capacity() * 4 + self.bytes.capacity()
    }
}

/// 紧凑排序 FRN -> 节点 ID 映射（`keys` 严格升序且无重复，二分查找，12 B/条）。
#[derive(Default)]
struct FrnMap {
    keys: Vec<u64>,
    vals: Vec<u32>,
}

impl FrnMap {
    fn new() -> Self {
        Self::default()
    }

    fn from_parts(keys: Vec<u64>, vals: Vec<u32>) -> Self {
        if keys.len() == vals.len() && keys.windows(2).all(|w| w[0] < w[1]) {
            let mut out = Self { keys, vals };
            out.shrink_to_fit();
            return out;
        }
        let mut out = Self::new();
        out.extend_pairs(keys.into_iter().zip(vals));
        out.shrink_to_fit();
        out
    }

    fn len(&self) -> usize {
        self.keys.len()
    }

    #[cfg(test)]
    fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }

    fn get(&self, frn: u64) -> Option<u32> {
        self.keys.binary_search(&frn).ok().map(|idx| self.vals[idx])
    }

    fn insert(&mut self, frn: u64, node: u32) {
        match self.keys.binary_search(&frn) {
            Ok(idx) => self.vals[idx] = node,
            Err(idx) => {
                self.keys.insert(idx, frn);
                self.vals.insert(idx, node);
            }
        }
    }

    fn extend_pairs(&mut self, pairs: impl IntoIterator<Item = (u64, u32)>) {
        let iter = pairs.into_iter();
        let (hint, _) = iter.size_hint();
        let mut all: Vec<(u64, u32)> = Vec::with_capacity(self.len().saturating_add(hint));
        all.extend(self.iter());
        all.extend(iter);
        if all.is_empty() {
            return;
        }
        // 稳定排序配合覆盖逻辑：重复 key 时保留后插入的值（对齐 HashMap::insert 覆盖语义）。
        all.sort_by_key(|&(k, _)| k);
        self.keys.clear();
        self.vals.clear();
        self.keys.reserve(all.len());
        self.vals.reserve(all.len());
        for (k, v) in all {
            if self.keys.last() == Some(&k) {
                if let Some(last) = self.vals.last_mut() {
                    *last = v;
                }
            } else {
                self.keys.push(k);
                self.vals.push(v);
            }
        }
    }

    fn iter(&self) -> impl Iterator<Item = (u64, u32)> + '_ {
        self.keys.iter().copied().zip(self.vals.iter().copied())
    }

    fn shrink_to_fit(&mut self) {
        self.keys.shrink_to_fit();
        self.vals.shrink_to_fit();
    }

    #[allow(dead_code)]
    #[cfg(test)]
    fn memory(&self) -> usize {
        self.keys.capacity() * 8 + self.vals.capacity() * 4
    }
}

/// 全局唯一文件名池：所有不同 UTF-8 文件名仅存一份。
struct Names {
    pool: Vec<u8>,
    off: Vec<u32>,
    lookup: IdTable,
    pinyin: RwLock<PinyinCache>,
}

impl Names {
    fn new() -> Self {
        Self {
            pool: Vec::new(),
            off: vec![0],
            lookup: IdTable::new(),
            pinyin: RwLock::new(PinyinCache::default()),
        }
    }

    fn len(&self) -> usize {
        self.off.len() - 1
    }

    fn get(&self, k: u32) -> &[u8] {
        &self.pool[self.off[k as usize] as usize..self.off[k as usize + 1] as usize]
    }

    fn get_str(&self, k: u32) -> &str {
        std::str::from_utf8(self.get(k)).unwrap_or("")
    }

    fn hash(name: &[u8]) -> u64 {
        // FNV-1a：短文件名零分配哈希，高位移位混叠到低位降低线性探测冲突。
        let mut h: u64 = 0xcbf2_9ce4_8422_2325;
        for &b in name {
            h = (h ^ b as u64).wrapping_mul(0x0000_0100_0000_01b3);
        }
        h ^ (h >> 29)
    }

    fn intern(&mut self, name: &[u8]) -> u32 {
        let h = Self::hash(name);
        let (pool, off) = (&self.pool, &self.off);
        let get = |k: u32| &pool[off[k as usize] as usize..off[k as usize + 1] as usize];
        if let Some(k) = self.lookup.find(h, |k| get(k) == name) {
            return k;
        }
        let k = self.len() as u32;
        self.pool.extend_from_slice(name);
        self.off.push(self.pool.len() as u32);
        let (pool, off) = (&self.pool, &self.off);
        self.lookup.insert(h, k, |j| {
            Self::hash(&pool[off[j as usize] as usize..off[j as usize + 1] as usize])
        });
        k
    }

    fn drop_lookup(&mut self) {
        self.lookup.clear();
    }

    /// 确保唯一名拼音缓存覆盖到当前全部 `names.len()`（懒加载 + 扁平字节池）。
    fn ensure_pinyin(&self) {
        let total = self.len();
        {
            let guard = self.pinyin.read().unwrap_or_else(|e| e.into_inner());
            if guard.built_for_names >= total {
                return;
            }
        }
        let mut guard = self.pinyin.write().unwrap_or_else(|e| e.into_inner());
        let start = guard.built_for_names;
        if start >= total {
            return;
        }
        if guard.offsets.is_empty() {
            guard.offsets.push(0);
        }
        let mut full_buf = String::new();
        let mut init_buf = String::new();
        for k in start..total {
            let bytes = self.get(k as u32);
            if bytes.is_ascii() {
                continue;
            }
            let Ok(name) = std::str::from_utf8(bytes) else {
                continue;
            };
            if search::write_pinyin_into(name, &mut full_buf, &mut init_buf) {
                guard.bytes.extend_from_slice(full_buf.as_bytes());
                let mid = guard.bytes.len() as u32;
                guard.offsets.push(mid);
                guard.bytes.extend_from_slice(init_buf.as_bytes());
                let end = guard.bytes.len() as u32;
                guard.offsets.push(end);
                guard.name_ids.push(k as u32);
            }
        }
        guard.built_for_names = total;
        guard.shrink_to_fit();
    }

    #[allow(dead_code)]
    #[cfg(test)]
    fn memory(&self) -> usize {
        let pinyin_mem = self
            .pinyin
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .memory();
        self.pool.capacity() + self.off.capacity() * 4 + self.lookup.memory() + pinyin_mem
    }

    fn shrink(&mut self) {
        self.pool.shrink_to_fit();
        self.off.shrink_to_fit();
        self.drop_lookup();
    }
}

/// 单个目录的工作结果块：名称已驻留进共享 `Names`，仅记录节点区间与目录 FRN。
struct Chunk {
    base: u32,
    parent: u32,
    ids: Vec<u32>,
    flags: Vec<u8>,
    frns: Vec<(u32, u64)>,
}

/// 单个目录枚举结果。
struct Listing {
    names: Vec<u8>,
    lens: Vec<u16>,
    flags: Vec<u8>,
    ids: Vec<u64>,
    denied: bool,
}

/// 判断是否应进入该目录：普通目录进入；重解析点仅云盘占位目录（`0x9000xxxx`）进入，
/// Junction 与符号链接仅保留自身条目不进入。
fn enters(f: u8) -> bool {
    f & DIR != 0 && (f & REPARSE == 0 || f & CLOUD != 0)
}

fn flags_of(attrs: u32, tag: u32, name: &[u8]) -> u8 {
    let mut f = 0u8;
    if attrs & FILE_ATTR_DIRECTORY != 0 {
        f |= DIR;
    }
    if attrs & (FILE_ATTR_HIDDEN | FILE_ATTR_SYSTEM) != 0 || name.starts_with(b".") {
        f |= HIDDEN;
    }
    if attrs & FILE_ATTR_REPARSE_POINT != 0 {
        f |= REPARSE;
        // Windows Cloud Files API（OneDrive、Proton Drive、pCloud 等）标签范围为 0x9000xxxx，
        // 仅读取本地占位元数据，不会触发云端文件下载。
        if tag & 0xF000_0000 == 0x9000_0000 {
            f |= CLOUD;
        }
    }
    f
}

fn fold_key(name: &str) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    for c in name.chars().flat_map(char::to_lowercase) {
        c.hash(&mut h);
    }
    h.finish()
}

/// 枚举目录并尝试用 `FileIdExtdDirectoryInfo` 一次获取 64 位 FRN 与 `ReparsePointTag`；
/// 不支持的卷（部分网络盘/FAT）自动回退 `FindFirstFileExW(FIND_FIRST_EX_LARGE_FETCH)`。
fn list_dir(dir: &Path) -> Listing {
    let mut out = Listing {
        names: Vec::new(),
        lens: Vec::new(),
        flags: Vec::new(),
        ids: Vec::new(),
        denied: false,
    };
    let mut push = |name: &[u16], attrs: u32, tag: u32, id: u64| {
        if name == [b'.' as u16] || name == [b'.' as u16, b'.' as u16] {
            return;
        }
        let s = String::from_utf16_lossy(name);
        if s.is_empty() || s.len() > u16::MAX as usize {
            return;
        }
        out.flags.push(flags_of(attrs, tag, s.as_bytes()));
        out.names.extend_from_slice(s.as_bytes());
        out.lens.push(s.len() as u16);
        out.ids.push(id);
    };
    match list_with_ids(dir, &mut push) {
        Some(Ok(())) => return out,
        Some(Err(code)) => {
            if code == ERROR_ACCESS_DENIED {
                out.denied = true;
            }
            return out;
        }
        None => {}
    }
    if let Err(code) = for_each_find_data(dir, |d| {
        let end = d
            .file_name
            .iter()
            .position(|&c| c == 0)
            .unwrap_or(d.file_name.len());
        push(&d.file_name[..end], d.file_attributes, d.reserved0, 0);
    }) && code == ERROR_ACCESS_DENIED
    {
        out.denied = true;
    }
    out
}

/// 返回 `None` 表示当前文件系统不支持 `FileIdExtdDirectoryInfo`，需回退 `FindFirstFileExW`。
fn list_with_ids(
    dir: &Path,
    push: &mut impl FnMut(&[u16], u32, u32, u64),
) -> Option<Result<(), u32>> {
    let w = long_path(dir);
    // SAFETY: w 以 0 结尾；打开目录句柄用于批量枚举。
    let h = unsafe {
        CreateFileW(
            w.as_ptr(),
            GENERIC_READ,
            FILE_SHARE_READ_WRITE_DELETE,
            std::ptr::null(),
            OPEN_EXISTING,
            FILE_FLAG_BACKUP_SEMANTICS,
            0,
        )
    };
    if h == INVALID_HANDLE_VALUE {
        // SAFETY: 读取刚失败的 Win32 错误码。
        let code = unsafe { GetLastError() };
        return if code == ERROR_ACCESS_DENIED {
            Some(Err(code))
        } else {
            None
        };
    }
    let mut buf = vec![0u64; 8 * 1024];
    let buf_bytes = buf.len() * 8;
    let name_off = std::mem::offset_of!(FileIdExtdDirInfo, file_name);
    let mut first = true;
    let mut ok = true;
    loop {
        let class = if first {
            FILE_ID_EXTD_DIRECTORY_RESTART_INFO
        } else {
            FILE_ID_EXTD_DIRECTORY_INFO
        };
        // SAFETY: buf 为 64 KiB 8 字节对齐缓冲，长度与传入字节数匹配。
        let res = unsafe {
            GetFileInformationByHandleEx(h, class, buf.as_mut_ptr().cast(), buf_bytes as u32)
        };
        if res == 0 {
            // SAFETY: 读取刚失败的 Win32 错误码。
            let code = unsafe { GetLastError() };
            if first && code != ERROR_NO_MORE_FILES {
                ok = false;
            }
            break;
        }
        first = false;
        let base = buf.as_ptr() as *const u8;
        let mut off = 0usize;
        loop {
            if off + name_off > buf_bytes {
                break;
            }
            // SAFETY: GetFileInformationByHandleEx 返回的条目按 8 字节对齐且偏移已越界校验。
            let info = unsafe { &*(base.add(off).cast::<FileIdExtdDirInfo>()) };
            let name_bytes = info.file_name_length as usize;
            let Some(name_end) = off
                .checked_add(name_off)
                .and_then(|start| start.checked_add(name_bytes))
            else {
                break;
            };
            if name_end > buf_bytes {
                break;
            }
            let units = name_bytes / 2;
            // SAFETY: `name_end <= buf_bytes`，且 `file_name` 按 u16 对齐。
            let name = unsafe { std::slice::from_raw_parts(info.file_name.as_ptr(), units) };
            // NTFS 上前 8 字节是文件记录号+序列，与 USN Journal / BY_HANDLE_FILE_INFORMATION 口径一致。
            let id = u64::from_le_bytes(info.file_id[0..8].try_into().unwrap_or([0; 8]));
            push(name, info.file_attributes, info.reparse_point_tag, id);
            if info.next_entry_offset == 0 {
                break;
            }
            let Some(next) = off.checked_add(info.next_entry_offset as usize) else {
                break;
            };
            if next <= off || next >= buf_bytes {
                break;
            }
            off = next;
        }
    }
    // SAFETY: 句柄由 CreateFileW 返回，此处关闭一次。
    unsafe {
        CloseHandle(h);
    }
    ok.then_some(Ok(()))
}

fn for_each_find_data(dir: &Path, mut f: impl FnMut(&Win32FindDataW)) -> Result<(), u32> {
    let mut pattern = long_path(dir);
    pattern.pop();
    if pattern.last() != Some(&(b'\\' as u16)) {
        pattern.push(b'\\' as u16);
    }
    pattern.push(b'*' as u16);
    pattern.push(0);
    let mut data = Win32FindDataW::default();
    // SAFETY: pattern 以 0 结尾，data 为完整可写结构。
    let handle = unsafe {
        FindFirstFileExW(
            pattern.as_ptr(),
            FIND_EX_INFO_BASIC,
            (&mut data as *mut Win32FindDataW).cast(),
            FIND_EX_SEARCH_NAME_MATCH,
            std::ptr::null_mut(),
            FIND_FIRST_EX_LARGE_FETCH,
        )
    };
    if handle == INVALID_HANDLE_VALUE {
        // SAFETY: 读取刚失败的 Win32 错误码。
        let code = unsafe { GetLastError() };
        return if code == ERROR_FILE_NOT_FOUND {
            Ok(())
        } else {
            Err(code)
        };
    }
    let res = loop {
        f(&data);
        // SAFETY: handle 为有效 FindFirstFileExW 句柄。
        if unsafe { FindNextFileW(handle, &mut data) } == 0 {
            // SAFETY: 读取刚失败的 Win32 错误码。
            let code = unsafe { GetLastError() };
            break if code == ERROR_NO_MORE_FILES {
                Ok(())
            } else {
                Err(code)
            };
        }
    };
    // SAFETY: handle 在循环结束后关闭一次。
    unsafe {
        FindClose(handle);
    }
    res
}

/// 三段式刷新计划（第 1 步，短读锁生成）。
pub struct RefreshPlan {
    generation: u64,
    dirs: Vec<PlanDir>,
}

struct PlanDir {
    node: u32,
    path: PathBuf,
    kids: Vec<Kid>,
}

struct Kid {
    id: u32,
    name: String,
    flags: u8,
    frn: u64,
}

/// 三段式刷新结果（第 2 步，完全无锁读取磁盘）。
pub struct Refresh {
    generation: u64,
    dirs: Vec<DirDiff>,
}

struct DirDiff {
    node: u32,
    removed: Vec<u32>,
    flags: Vec<(u32, u8)>,
    added: Vec<Added>,
}

struct Added {
    name: String,
    flags: u8,
    frn: u64,
    sub: Option<NameIndex>,
}

/// 第 2 步：在完全不持锁的情况下重列计划中的目录，并为新增子目录递归建子索引。
pub fn read_refresh(
    plan: RefreshPlan,
    rules: &Arc<ExcludeRules>,
    cancel: &AtomicBool,
    root: &Path,
) -> Refresh {
    let mut out = Refresh {
        generation: plan.generation,
        dirs: Vec::new(),
    };
    for d in plan.dirs {
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        let Listing {
            names,
            lens,
            flags,
            ids,
            ..
        } = list_dir(&d.path);
        let mut now: HashMap<String, (u8, u64)> = HashMap::new();
        let mut off = 0usize;
        for ((&len, &f), &frn) in lens.iter().zip(&flags).zip(&ids) {
            let name = String::from_utf8_lossy(&names[off..off + len as usize]).into_owned();
            off += len as usize;
            if f & DIR == 0 && rules.excluded_file(&d.path.join(&name), &name) {
                continue;
            }
            now.insert(name, (f, frn));
        }
        let mut diff = DirDiff {
            node: d.node,
            removed: Vec::new(),
            flags: Vec::new(),
            added: Vec::new(),
        };
        for kid in d.kids {
            match now.remove(&kid.name) {
                Some((f, frn)) => {
                    // 目录被删除后又以同名重建，或文件/目录类型互换：移除旧节点并整棵子树重读。
                    let replaced = kid.flags & DIR != 0
                        && f & DIR != 0
                        && kid.frn != 0
                        && frn != 0
                        && kid.frn != frn;
                    if replaced || (kid.flags & DIR) != (f & DIR) {
                        diff.removed.push(kid.id);
                        now.insert(kid.name, (f, frn));
                    } else {
                        diff.flags.push((kid.id, f));
                    }
                }
                None => diff.removed.push(kid.id),
            }
        }
        for (name, (f, frn)) in now {
            let path = d.path.join(&name);
            let sub =
                (enters(f) && !rules.skipped_dir(root, &path) && !cancel.load(Ordering::Relaxed))
                    .then(|| NameIndex::build_subtree(&path, root, Arc::clone(rules), cancel));
            diff.added.push(Added {
                name,
                flags: f,
                frn,
                sub,
            });
        }
        out.dirs.push(diff);
    }
    out
}

/// 在共享锁保护的索引上执行三段式刷新（磁盘 I/O 期间不持任何锁，搜索不被阻塞）。
pub fn refresh_locked(
    lock: &RwLock<Option<NameIndex>>,
    dirs: &[PathBuf],
    cancel: &AtomicBool,
) -> bool {
    let (plan, rules, root) = {
        let g = lock.read().unwrap_or_else(|e| e.into_inner());
        let Some(ix) = g.as_ref() else {
            return false;
        };
        let plan = ix.plan_refresh(dirs);
        if plan.dirs.is_empty() {
            return false;
        }
        (plan, Arc::clone(&ix.rules), ix.root.clone())
    };
    let r = read_refresh(plan, &rules, cancel, &root);
    let changed = r
        .dirs
        .iter()
        .any(|d| !d.removed.is_empty() || !d.added.is_empty() || !d.flags.is_empty());
    let mut g = lock.write().unwrap_or_else(|e| e.into_inner());
    let Some(ix) = g.as_mut() else {
        return false;
    };
    ix.apply_refresh(r) && changed
}

/// 通过免提权 USN Journal 增量追赶共享索引（读锁在调用写锁前严格释放，避免自死锁）。
pub fn catch_up_locked(
    lock: &RwLock<Option<NameIndex>>,
    cancel: &AtomicBool,
) -> Result<usize, usn::Gap> {
    let (root, (id, from)) = {
        let g = lock.read().unwrap_or_else(|e| e.into_inner());
        let ix = g.as_ref().ok_or(usn::Gap::Lost)?;
        (ix.root.clone(), ix.journal.ok_or(usn::Gap::Lost)?)
    };
    let (frns, next) = usn::changed_folders(&root, id, from, MAX_JOURNAL_CHANGED_FOLDERS)?;
    let (plan, rules) = {
        let g = lock.read().unwrap_or_else(|e| e.into_inner());
        let ix = g.as_ref().ok_or(usn::Gap::Lost)?;
        let dirs = ix.journal_dirs(&frns);
        (ix.plan_refresh(&dirs), Arc::clone(&ix.rules))
    };
    let count = plan.dirs.len();
    let r = if count > 0 {
        Some(read_refresh(plan, &rules, cancel, &root))
    } else {
        None
    };
    if cancel.load(Ordering::Relaxed) {
        return Ok(count);
    }
    let mut g = lock.write().unwrap_or_else(|e| e.into_inner());
    let ix = g.as_mut().ok_or(usn::Gap::Lost)?;
    if ix.journal.map(|j| j.0) == Some(id) {
        let applied = match r {
            Some(refresh) => ix.apply_refresh(refresh),
            None => true,
        };
        if applied {
            ix.journal = Some((id, next));
            if count > 0 {
                ix.updated_at = now_secs();
            }
        }
    }
    Ok(count)
}

/// 核心内存名称索引（每个条目 9 字节 SoA）。
pub struct NameIndex {
    root: PathBuf,
    parent: Vec<u32>,
    name_id: Vec<u32>,
    flags: Vec<u8>,
    names: Names,
    dirs: IdTable,
    removed: usize,
    frn: FrnMap,
    journal: Option<(u64, i64)>,
    generation: u64,
    rules: Arc<ExcludeRules>,
    updated_at: u64,
}

impl NameIndex {
    pub fn root(&self) -> &Path {
        &self.root
    }

    /// 总节点数（含 node 0 根节点与已标记 `REMOVED` 的墓碑节点）。
    pub fn len(&self) -> usize {
        self.parent.len()
    }

    /// 存活节点数（含 node 0 根节点，对齐 `rustyfiles::Index::live`）。
    pub fn live(&self) -> usize {
        self.parent.len() - self.removed
    }

    /// 对外显示的真实文件/目录条目数（不含合成根节点 0）。
    pub fn live_entries(&self) -> usize {
        self.live().saturating_sub(1)
    }

    pub fn is_empty(&self) -> bool {
        self.parent.len() <= 1
    }

    #[cfg(test)]
    pub fn distinct_names(&self) -> usize {
        self.names.len()
    }

    pub fn dir_count(&self) -> usize {
        self.dirs.len
    }

    pub fn names_pool_bytes(&self) -> usize {
        self.names.pool.len()
    }

    pub fn updated_at(&self) -> u64 {
        self.updated_at
    }

    #[cfg(test)]
    pub fn journal(&self) -> Option<(u64, i64)> {
        self.journal
    }

    pub fn set_journal_next(&mut self, next: i64) {
        if let Some((_, n)) = self.journal.as_mut() {
            *n = next;
        }
    }

    #[allow(dead_code)]
    #[cfg(test)]
    pub fn memory(&self) -> usize {
        self.parent.capacity() * 4
            + self.name_id.capacity() * 4
            + self.flags.capacity()
            + self.names.memory()
            + self.dirs.memory()
            + self.frn.memory()
    }

    fn name(&self, i: u32) -> &str {
        self.names.get_str(self.name_id[i as usize])
    }

    fn shrink(&mut self) {
        self.parent.shrink_to_fit();
        self.name_id.shrink_to_fit();
        self.flags.shrink_to_fit();
        self.names.shrink();
        self.frn.shrink_to_fit();
    }

    fn empty(root: PathBuf, rules: Arc<ExcludeRules>) -> Self {
        let mut names = Names::new();
        names.intern(b"");
        Self {
            root,
            parent: vec![NONE],
            name_id: vec![0],
            flags: vec![DIR],
            names,
            dirs: IdTable::new(),
            removed: 0,
            frn: FrnMap::new(),
            journal: None,
            generation: 0,
            rules,
            updated_at: now_secs(),
        }
    }

    /// 构建索引（无进度回调便捷封装）。
    #[cfg(test)]
    pub fn build(root: &Path, rules: Arc<ExcludeRules>, cancel: &AtomicBool) -> Self {
        let counters = BuildCounters::default();
        Self::build_counting(root, rules, cancel, &counters, || {})
    }

    /// 按指定全局规则根 `rule_root` 递归构建子树（供刷新新增子目录使用）。
    fn build_subtree(
        dir: &Path,
        rule_root: &Path,
        rules: Arc<ExcludeRules>,
        cancel: &AtomicBool,
    ) -> Self {
        let counters = BuildCounters::default();
        Self::build_inner(dir, rule_root, rules, cancel, &counters, || {})
    }

    /// 并行遍历 `root` 构建索引：SSD 用 4–8 线程低优先级，HDD 用单线程后台 I/O 优先级且串行执行。
    pub fn build_counting(
        root: &Path,
        rules: Arc<ExcludeRules>,
        cancel: &AtomicBool,
        counters: &BuildCounters,
        on_progress: impl Fn() + Sync,
    ) -> Self {
        Self::build_inner(root, root, rules, cancel, counters, on_progress)
    }

    fn build_inner(
        root: &Path,
        rule_root: &Path,
        rules: Arc<ExcludeRules>,
        cancel: &AtomicBool,
        counters: &BuildCounters,
        on_progress: impl Fn() + Sync,
    ) -> Self {
        // 先记录遍历前的 USN 游标：扫描期间发生的修改可由后续 catch_up 补齐。
        let journal = usn::query(root).map(|j| (j.id, j.next));
        let spinning = drives::seek_penalty(root) == Some(true);
        let _one_at_a_time =
            spinning.then(|| SPINNING_WALK.lock().unwrap_or_else(|e| e.into_inner()));
        let threads = if spinning {
            1
        } else {
            std::thread::available_parallelism()
                .map_or(4, |n| n.get())
                .clamp(4, 8)
        };

        let next = AtomicU32::new(1);
        let chunks = Mutex::new(Vec::<Chunk>::new());
        let mut table = Names::new();
        table.intern(b"");
        let names = Mutex::new(table);
        let last_report_ms = AtomicU64::new(0);
        let started = Instant::now();

        let queue_state = (
            Mutex::new((VecDeque::from([(root.to_path_buf(), 0u32)]), 0usize)),
            Condvar::new(),
        );
        std::thread::scope(|sc| {
            for idx in 0..threads {
                let q = &queue_state;
                let next = &next;
                let chunks = &chunks;
                let names = &names;
                let rules = &rules;
                let last_report_ms = &last_report_ms;
                let on_progress = &on_progress;
                let _ = std::thread::Builder::new()
                    .name(format!("rt-index-{idx}"))
                    .spawn_scoped(sc, move || {
                        // SAFETY: 对当前工作线程调整 CPU / I/O 优先级，避免争抢前台交互。
                        unsafe {
                            let prio = if spinning {
                                THREAD_MODE_BACKGROUND_BEGIN
                            } else {
                                THREAD_PRIORITY_BELOW_NORMAL
                            };
                            SetThreadPriority(GetCurrentThread(), prio);
                        }
                        let (lock, cvar) = q;
                        loop {
                            let (dir, parent_id) = {
                                let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
                                loop {
                                    if cancel.load(Ordering::Relaxed) {
                                        if state.1 == 0 && state.0.is_empty() {
                                            return;
                                        }
                                        state.0.clear();
                                        cvar.notify_all();
                                        return;
                                    }
                                    if let Some(item) = state.0.pop_front() {
                                        state.1 += 1;
                                        break item;
                                    }
                                    if state.1 == 0 {
                                        return;
                                    }
                                    state = cvar.wait(state).unwrap_or_else(|e| e.into_inner());
                                }
                            };
                            let mut subdirs = Vec::new();
                            if !cancel.load(Ordering::Relaxed) {
                                let listing = list_dir(&dir);
                                if listing.denied {
                                    counters.denied.fetch_add(1, Ordering::Relaxed);
                                }
                                if !listing.lens.is_empty() {
                                    let mut kept_names: Vec<(usize, usize)> =
                                        Vec::with_capacity(listing.lens.len());
                                    let mut kept_flags: Vec<u8> =
                                        Vec::with_capacity(listing.lens.len());
                                    let mut kept_fids: Vec<u64> =
                                        Vec::with_capacity(listing.lens.len());
                                    let mut off = 0usize;
                                    for ((&len, &f), &fid) in
                                        listing.lens.iter().zip(&listing.flags).zip(&listing.ids)
                                    {
                                        let len = len as usize;
                                        let slice = &listing.names[off..off + len];
                                        off += len;
                                        if f & DIR == 0 && !rules.patterns.is_empty() {
                                            let s = std::str::from_utf8(slice).unwrap_or("");
                                            if rules.excluded_file(&dir.join(s), s) {
                                                continue;
                                            }
                                        }
                                        kept_names.push((off - len, len));
                                        kept_flags.push(f);
                                        kept_fids.push(fid);
                                    }
                                    if !kept_flags.is_empty() {
                                        let count = kept_flags.len();
                                        let frns: Vec<(u32, u64)> = kept_flags
                                            .iter()
                                            .zip(&kept_fids)
                                            .enumerate()
                                            .filter(|(_, (f, fid))| **f & DIR != 0 && **fid != 0)
                                            .map(|(k, (_, fid))| (k as u32, *fid))
                                            .collect();
                                        let base = next.fetch_add(count as u32, Ordering::Relaxed);
                                        counters.entries.fetch_add(count, Ordering::Relaxed);
                                        let ids: Vec<u32> = {
                                            let mut table =
                                                names.lock().unwrap_or_else(|e| e.into_inner());
                                            kept_names
                                                .iter()
                                                .map(|&(start, len)| {
                                                    table.intern(&listing.names[start..start + len])
                                                })
                                                .collect()
                                        };
                                        for (i, (&(start, len), &f)) in
                                            kept_names.iter().zip(&kept_flags).enumerate()
                                        {
                                            if enters(f) {
                                                let name = std::str::from_utf8(
                                                    &listing.names[start..start + len],
                                                )
                                                .unwrap_or("");
                                                let sub = dir.join(name);
                                                if rules.skipped_dir(rule_root, &sub) {
                                                    counters
                                                        .skipped
                                                        .fetch_add(1, Ordering::Relaxed);
                                                } else {
                                                    subdirs.push((sub, base + i as u32));
                                                }
                                            }
                                        }
                                        chunks.lock().unwrap_or_else(|e| e.into_inner()).push(
                                            Chunk {
                                                base,
                                                parent: parent_id,
                                                ids,
                                                flags: kept_flags,
                                                frns,
                                            },
                                        );
                                        let now_ms = started.elapsed().as_millis() as u64;
                                        let prev = last_report_ms.load(Ordering::Relaxed);
                                        if now_ms.saturating_sub(prev) >= 80
                                            && last_report_ms
                                                .compare_exchange(
                                                    prev,
                                                    now_ms,
                                                    Ordering::Relaxed,
                                                    Ordering::Relaxed,
                                                )
                                                .is_ok()
                                        {
                                            on_progress();
                                        }
                                    }
                                }
                            }
                            let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
                            state.1 -= 1;
                            for sub in subdirs {
                                state.0.push_back(sub);
                            }
                            cvar.notify_all();
                        }
                    });
            }
        });

        let total = next.load(Ordering::Relaxed) as usize;
        let mut chunks = chunks.into_inner().unwrap_or_else(|e| e.into_inner());
        chunks.sort_unstable_by_key(|c| c.base);
        let mut ix = Self::empty(root.to_path_buf(), rules);
        ix.names = names.into_inner().unwrap_or_else(|e| e.into_inner());
        ix.parent.resize(total, NONE);
        ix.name_id.resize(total, 0);
        ix.flags.resize(total, REMOVED);
        let mut frn_pairs = Vec::new();
        for c in chunks {
            for (k, (&id, &f)) in c.ids.iter().zip(&c.flags).enumerate() {
                let i = c.base as usize + k;
                ix.parent[i] = c.parent;
                ix.name_id[i] = id;
                ix.flags[i] = f;
            }
            for (k, frn) in c.frns {
                frn_pairs.push((frn, c.base + k));
            }
        }
        if let Some(root_id) = usn::file_id(root) {
            frn_pairs.push((root_id, 0));
        }
        ix.frn.extend_pairs(frn_pairs);
        ix.journal = journal;
        ix.removed = ix.flags.iter().filter(|&&f| f & REMOVED != 0).count();
        ix.index_dirs();
        ix.shrink();
        ix.updated_at = now_secs();
        ix
    }

    fn dir_hash(parent: u32, folded: u64) -> u64 {
        (folded ^ (parent as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)).rotate_left(17)
    }

    fn dir_hash_of(&self, i: u32) -> u64 {
        Self::dir_hash(self.parent[i as usize], fold_key(self.name(i)))
    }

    fn index_dirs(&mut self) {
        self.dirs.clear();
        let dirs: Vec<u32> = (1..self.parent.len() as u32)
            .filter(|&i| self.flags[i as usize] & (DIR | REMOVED) == DIR)
            .collect();
        let hashes: Vec<u64> = dirs.iter().map(|&i| self.dir_hash_of(i)).collect();
        let mut t = IdTable::new();
        t.grow(dirs.len(), &|i| self.dir_hash_of(i));
        for (&i, &h) in dirs.iter().zip(&hashes) {
            t.insert(h, i, |_| unreachable!("已按目录数量预分配足够容量"));
        }
        self.dirs = t;
    }

    fn child_dir(&self, parent: u32, key: u64) -> Option<u32> {
        self.dirs.find(Self::dir_hash(parent, key), |i| {
            self.parent[i as usize] == parent && fold_key(self.name(i)) == key
        })
    }

    fn node_of(&self, path: &Path) -> Option<u32> {
        let rel = path.strip_prefix(&self.root).ok().or_else(|| {
            let (r, p) = (self.root.to_str()?, path.to_str()?);
            let r_trim = r.trim_end_matches(['\\', '/']);
            if p.len() >= r_trim.len()
                && p.is_char_boundary(r_trim.len())
                && p[..r_trim.len()].to_lowercase() == r_trim.to_lowercase()
            {
                Some(Path::new(&p[r_trim.len()..]))
            } else {
                None
            }
        })?;
        let mut id = 0u32;
        for c in rel.components() {
            let std::path::Component::Normal(n) = c else {
                continue;
            };
            id = self.child_dir(id, fold_key(&n.to_string_lossy()))?;
        }
        Some(id)
    }

    fn valid(&self, mut i: u32, hidden: bool, under: Option<u32>) -> bool {
        let mut inside = under.is_none_or(|u| u == 0);
        let mut above_under = false;
        while i != 0 && i != NONE {
            let f = self.flags[i as usize];
            if Some(i) == under {
                inside = true;
                above_under = true;
            }
            if f & REMOVED != 0 || (!hidden && !above_under && f & HIDDEN != 0) {
                return false;
            }
            i = self.parent[i as usize];
        }
        inside && i == 0
    }

    fn depth(&self, mut i: u32) -> u32 {
        let mut d = 0;
        while i != 0 && i != NONE {
            d += 1;
            i = self.parent[i as usize];
        }
        d
    }

    pub fn path(&self, i: u32) -> PathBuf {
        let mut parts = Vec::new();
        let mut j = i;
        while j != 0 && j != NONE {
            parts.push(self.name(j));
            j = self.parent[j as usize];
        }
        let mut p = self.root.clone();
        for part in parts.iter().rev() {
            p.push(part);
        }
        p
    }

    /// 阶段一：在唯一文件名表上并行匹配并产出位图（每名 1 bit）。
    fn name_matches(&self, pattern: &str) -> (Vec<u64>, bool, bool) {
        let matcher = Matcher::new(pattern);
        let ascii_needle = matcher.plain_ascii_substr();
        let is_plain_text = matcher.is_plain_text();
        let name_count = self.names.len();
        let mut matched = vec![0u64; name_count.div_ceil(64)];
        if name_count == 0 {
            return (matched, false, is_plain_text);
        }
        let threads = if name_count < PARALLEL_NAMES_THRESHOLD {
            1
        } else {
            std::thread::available_parallelism()
                .map_or(4, |t| t.get())
                .clamp(1, 16)
        };
        let any = AtomicBool::new(false);
        let words_per = matched.len().div_ceil(threads).max(1);
        std::thread::scope(|s| {
            for (t, out) in matched.chunks_mut(words_per).enumerate() {
                let matcher = &matcher;
                let any = &any;
                s.spawn(move || {
                    let lo = t * words_per * 64;
                    let mut local_any = false;
                    for (w, word) in out.iter_mut().enumerate() {
                        let base = lo + w * 64;
                        let mut bits = 0u64;
                        let limit = (name_count.saturating_sub(base)).min(64);
                        for b in 0..limit {
                            let k = (base + b) as u32;
                            let bytes = self.names.get(k);
                            let hit = if let Some(needle) = ascii_needle
                                && bytes.is_ascii()
                            {
                                bytes.len() >= needle.len()
                                    && bytes
                                        .windows(needle.len())
                                        .any(|win| win.eq_ignore_ascii_case(needle))
                            } else {
                                matcher.is_match(self.names.get_str(k))
                            };
                            if hit {
                                bits |= 1u64 << b;
                            }
                        }
                        *word = bits;
                        if bits != 0 {
                            local_any = true;
                        }
                    }
                    if local_any {
                        any.store(true, Ordering::Relaxed);
                    }
                });
            }
        });
        (matched, any.load(Ordering::Relaxed), is_plain_text)
    }

    /// 精确匹配搜索（按索引顺序）；`under` 位于排除目录内或不在索引中时返回 `None`。
    #[cfg(test)]
    pub fn search(
        &self,
        pattern: &str,
        under: Option<&Path>,
        include_hidden: bool,
        max: usize,
    ) -> Option<Vec<PathBuf>> {
        let under = match under {
            Some(p) => {
                if self.rules.inside_skipped(&self.root, p) {
                    return None;
                }
                Some(self.node_of(p)?)
            }
            None => None,
        };
        if max == 0 {
            return Some(Vec::new());
        }
        let (matched, any, _) = self.name_matches(pattern);
        if !any {
            return Some(Vec::new());
        }
        let n = self.parent.len();
        let threads = if n < PARALLEL_ENTRIES_THRESHOLD {
            1
        } else {
            std::thread::available_parallelism()
                .map_or(4, |t| t.get())
                .clamp(1, 16)
        };
        let per = n.div_ceil(threads).max(1);
        let found = Mutex::new(Vec::<(usize, Vec<u32>)>::new());
        let matched = &matched;
        std::thread::scope(|s| {
            for t in 0..threads {
                let lo = t * per;
                let hi = ((t + 1) * per).min(n);
                if lo >= hi {
                    break;
                }
                let found = &found;
                s.spawn(move || {
                    let mut hits = Vec::new();
                    for i in lo.max(1)..hi {
                        if self.flags[i] & REMOVED != 0 {
                            continue;
                        }
                        let k = self.name_id[i] as usize;
                        if matched[k / 64] & (1u64 << (k % 64)) != 0
                            && self.valid(i as u32, include_hidden, under)
                        {
                            hits.push(i as u32);
                            if hits.len() >= max {
                                break;
                            }
                        }
                    }
                    found
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .push((lo, hits));
                });
            }
        });
        let mut parts = found.into_inner().unwrap_or_else(|e| e.into_inner());
        parts.sort_unstable_by_key(|p| p.0);
        Some(
            parts
                .into_iter()
                .flat_map(|p| p.1)
                .take(max)
                .map(|i| self.path(i))
                .collect(),
        )
    }

    /// 排序检索：只保留得分最高的唯一名（`KEEP_NAMES = 600.max(max * 2)`），再并行扫条目按
    /// `(score desc, depth asc, id asc)` 排序返回 `(score, path, is_dir)`。
    #[allow(dead_code)]
    #[cfg(test)]
    pub fn search_ranked_entries(
        &self,
        pattern: &str,
        under: Option<&Path>,
        include_hidden: bool,
        dirs_only: bool,
        max: usize,
        rank: &(dyn Fn(&str) -> Option<i32> + Sync),
    ) -> Option<Vec<(i32, PathBuf, bool)>> {
        let under = match under {
            Some(p) => {
                if self.rules.inside_skipped(&self.root, p) {
                    return None;
                }
                Some(self.node_of(p)?)
            }
            None => None,
        };
        if max == 0 {
            return Some(Vec::new());
        }
        let (matched, any, _) = self.name_matches(pattern);
        if !any {
            return Some(Vec::new());
        }
        let keep_names = 600usize.max(max.saturating_mul(2));
        let hits = self.collect_ranked_from_bitmap(
            &matched,
            under,
            include_hidden,
            dirs_only,
            max,
            keep_names,
            rank,
        );
        Some(
            hits.into_iter()
                .map(|(sc, i)| (sc, self.path(i), self.flags[i as usize] & DIR != 0))
                .collect(),
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn collect_ranked_from_bitmap(
        &self,
        matched: &[u64],
        under: Option<u32>,
        include_hidden: bool,
        dirs_only: bool,
        max: usize,
        keep_names: usize,
        rank: &(dyn Fn(&str) -> Option<i32> + Sync),
    ) -> Vec<(i32, u32)> {
        let threads = if matched.len() * 64 < PARALLEL_NAMES_THRESHOLD {
            1
        } else {
            std::thread::available_parallelism()
                .map_or(4, |t| t.get())
                .clamp(1, 16)
        };
        let per_w = matched.len().div_ceil(threads).max(1);
        let mut parts: Vec<Vec<(i32, u32)>> = vec![Vec::new(); matched.len().div_ceil(per_w)];
        std::thread::scope(|s| {
            for (c, (words, scored)) in matched.chunks(per_w).zip(parts.iter_mut()).enumerate() {
                s.spawn(move || {
                    for (i, &word) in words.iter().enumerate() {
                        let w = c * per_w + i;
                        let mut bits = word;
                        while bits != 0 {
                            let b = bits.trailing_zeros() as usize;
                            bits &= bits - 1;
                            let k = (w * 64 + b) as u32;
                            if let Some(sc) = rank(self.names.get_str(k)) {
                                scored.push((sc, k));
                            }
                        }
                    }
                });
            }
        });
        let mut scored = parts.concat();
        if scored.is_empty() {
            return Vec::new();
        }
        scored.sort_unstable_by_key(|a| std::cmp::Reverse(a.0));
        scored.truncate(keep_names);
        let mut score_of: HashMap<u32, i32> = HashMap::with_capacity(scored.len());
        let mut kept = vec![0u64; matched.len()];
        for (sc, k) in &scored {
            score_of.insert(*k, *sc);
            kept[*k as usize / 64] |= 1u64 << (*k % 64);
        }
        let n = self.parent.len();
        let entry_threads = if n < PARALLEL_ENTRIES_THRESHOLD {
            1
        } else {
            std::thread::available_parallelism()
                .map_or(4, |t| t.get())
                .clamp(1, 16)
        };
        let per = n.div_ceil(entry_threads).max(1);
        let found = Mutex::new(Vec::<(i32, u32, u32)>::new());
        let score_of = &score_of;
        let kept = &kept;
        std::thread::scope(|s| {
            for t in 0..entry_threads {
                let lo = t * per;
                let hi = ((t + 1) * per).min(n);
                if lo >= hi {
                    break;
                }
                let found = &found;
                s.spawn(move || {
                    let mut hits = Vec::new();
                    for i in lo.max(1)..hi {
                        let f = self.flags[i];
                        if f & REMOVED != 0 || (dirs_only && f & DIR == 0) {
                            continue;
                        }
                        let id = self.name_id[i];
                        if kept
                            .get(id as usize / 64)
                            .is_none_or(|w| (w >> (id % 64)) & 1 == 0)
                        {
                            continue;
                        }
                        let Some(&sc) = score_of.get(&id) else {
                            continue;
                        };
                        if self.valid(i as u32, include_hidden, under) {
                            hits.push((sc, self.depth(i as u32), i as u32));
                        }
                    }
                    found.lock().unwrap_or_else(|e| e.into_inner()).extend(hits);
                });
            }
        });
        let mut hits = found.into_inner().unwrap_or_else(|e| e.into_inner());
        hits.sort_unstable_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
        hits.into_iter()
            .take(max)
            .map(|(sc, _, i)| (sc, i))
            .collect()
    }

    /// 阶段一通用工具：在唯一文件名表上并行计算自定义谓词的位图（每名 1 bit）。
    fn build_name_bitmap(&self, pred: &(dyn Fn(&str) -> bool + Sync)) -> (Vec<u64>, bool) {
        let name_count = self.names.len();
        let mut matched = vec![0u64; name_count.div_ceil(64)];
        if name_count == 0 {
            return (matched, false);
        }
        let threads = if name_count < PARALLEL_NAMES_THRESHOLD {
            1
        } else {
            std::thread::available_parallelism()
                .map_or(4, |t| t.get())
                .clamp(1, 16)
        };
        let any = AtomicBool::new(false);
        let words_per = matched.len().div_ceil(threads).max(1);
        std::thread::scope(|s| {
            for (t, out) in matched.chunks_mut(words_per).enumerate() {
                let any = &any;
                s.spawn(move || {
                    let lo = t * words_per * 64;
                    let mut local_any = false;
                    for (w, word) in out.iter_mut().enumerate() {
                        let base = lo + w * 64;
                        let mut bits = 0u64;
                        let limit = (name_count.saturating_sub(base)).min(64);
                        for b in 0..limit {
                            let k = (base + b) as u32;
                            if pred(self.names.get_str(k)) {
                                bits |= 1u64 << b;
                            }
                        }
                        *word = bits;
                        if bits != 0 {
                            local_any = true;
                        }
                    }
                    if local_any {
                        any.store(true, Ordering::Relaxed);
                    }
                });
            }
        });
        (matched, any.load(Ordering::Relaxed))
    }

    /// 完整无截断检索（不适用 600 唯一名上限或 `max` 截断），保证数据完整性。
    pub fn search_complete(
        &self,
        fq: &crate::search::filequery::FileQuery,
        kind: Option<super::FileKind>,
        include_hidden: bool,
    ) -> Vec<(FileEntry, i32)> {
        use crate::search::filequery::{in_term_aliases, in_term_matches};
        let n = self.parent.len();
        if n <= 1 {
            return Vec::new();
        }
        let has_long_kw = fq.keywords.iter().any(|w| w.chars().count() >= 2);
        if !fq.has_filters() && kind.is_none() && !has_long_kw {
            return Vec::new();
        }
        let name_globs: Vec<&String> = fq.globs.iter().filter(|g| !g.contains('\\')).collect();
        let has_path_globs = fq.globs.iter().any(|g| g.contains('\\'));
        let has_name_filter = !name_globs.is_empty() || !fq.ext_filter.exts.is_empty();

        // 策略 1：含文件名通配符（不含 `\`）或 `ext:` 正向过滤时，只在唯一名表上生成精确位图再并行扫条目。
        if has_name_filter {
            if kind == Some(super::FileKind::Folder) {
                return Vec::new();
            }
            let glob_matchers: Vec<Matcher> = name_globs.iter().map(|g| Matcher::new(g)).collect();
            let (matched, any) = self.build_name_bitmap(&|name| {
                if !fq.ext_filter.ext_ok(name) {
                    return false;
                }
                if let Some(k) = kind
                    && super::FileKind::of(name, false) != Some(k)
                {
                    return false;
                }
                glob_matchers.iter().all(|m| m.is_match(name))
            });
            if !any {
                return Vec::new();
            }
            let need_pre = !fq.keywords.is_empty() || has_path_globs || !fq.in_terms.is_empty();
            let primary_folded = fq
                .keywords
                .iter()
                .max_by_key(|w| w.chars().count())
                .map(|w| fold_search(w));
            let threads = if n < PARALLEL_ENTRIES_THRESHOLD {
                1
            } else {
                std::thread::available_parallelism()
                    .map_or(4, |t| t.get())
                    .clamp(1, 16)
            };
            let per = n.div_ceil(threads).max(1);
            let found = Mutex::new(Vec::<(FileEntry, i32)>::new());
            let matched = &matched;
            let primary_folded = primary_folded.as_deref();
            std::thread::scope(|s| {
                for t in 0..threads {
                    let lo = t * per;
                    let hi = ((t + 1) * per).min(n);
                    if lo >= hi {
                        break;
                    }
                    let found = &found;
                    s.spawn(move || {
                        let mut hits = Vec::new();
                        for i in lo.max(1)..hi {
                            let f = self.flags[i];
                            if f & (REMOVED | DIR) != 0 {
                                continue;
                            }
                            let k = self.name_id[i] as usize;
                            if matched[k / 64] & (1u64 << (k % 64)) == 0
                                || !self.valid(i as u32, include_hidden, None)
                            {
                                continue;
                            }
                            let node = i as u32;
                            let name = self.name(node);
                            let path = self.path(node);
                            if need_pre && !fq.matches_pre(name, &path.to_string_lossy(), false) {
                                continue;
                            }
                            let depth = self.depth(node) as i32;
                            let raw = match primary_folded {
                                Some(kw) => score_launcher_name(name, kw).unwrap_or(420),
                                None => 500,
                            };
                            let score = (raw - depth * 4).max(1);
                            hits.push((
                                FileEntry {
                                    path,
                                    name: name.to_string(),
                                    pinyin: None,
                                    is_dir: false,
                                },
                                score,
                            ));
                        }
                        if !hits.is_empty() {
                            found.lock().unwrap_or_else(|e| e.into_inner()).extend(hits);
                        }
                    });
                }
            });
            return found.into_inner().unwrap_or_else(|e| e.into_inner());
        }

        // 策略 2：存在不含路径分隔符的关键词时，用唯一名位图 + 祖先目录传播 + 全量拼音缓存补扫。
        if let Some(primary_kw) = fq.keywords.iter().max_by_key(|w| w.chars().count())
            && !primary_kw.contains(['\\', '/', ':'])
        {
            let (matched, any, _) = self.name_matches(primary_kw);
            let folded_kw = fold_search(primary_kw);
            let allow_pinyin = fq.keywords.len() == 1
                && !fq.has_filters()
                && primary_kw
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b == b' ');
            let mut py_scores: HashMap<u32, i32> = HashMap::new();
            let mut py_kept = Vec::new();
            if allow_pinyin {
                self.names.ensure_pinyin();
                let query_lower = primary_kw.to_ascii_lowercase();
                let cache = self.names.pinyin.read().unwrap_or_else(|e| e.into_inner());
                py_kept.resize(self.names.len().div_ceil(64), 0u64);
                for (name_id, full, initials) in cache.iter() {
                    if let Some(sc) = search::score_pinyin_parts(&query_lower, full, initials) {
                        py_scores.insert(name_id, sc - 120);
                        if (name_id as usize / 64) < py_kept.len() {
                            py_kept[name_id as usize / 64] |= 1u64 << (name_id % 64);
                        }
                    }
                }
            }
            if !any && py_scores.is_empty() {
                return Vec::new();
            }
            let need_pre = fq.keywords.len() > 1 || fq.has_filters();
            let mut ancestor_hit = vec![false; n];
            let mut out = Vec::new();
            for i in 1..n {
                let f = self.flags[i];
                if f & REMOVED != 0 {
                    continue;
                }
                let p = self.parent[i];
                let inherited = p != NONE && (p as usize) < i && ancestor_hit[p as usize];
                let k = self.name_id[i] as usize;
                let self_hit = matched[k / 64] & (1u64 << (k % 64)) != 0;
                let is_dir = f & DIR != 0;
                if is_dir && (self_hit || inherited) {
                    ancestor_hit[i] = true;
                }
                let py_hit = !py_scores.is_empty()
                    && py_kept
                        .get(k / 64)
                        .is_some_and(|w| (w >> (k % 64)) & 1 != 0);
                if !(self_hit || inherited || py_hit) {
                    continue;
                }
                let node = i as u32;
                let name = self.name(node);
                if kind.is_some() && super::FileKind::of(name, is_dir) != kind {
                    continue;
                }
                if !fq.ext_filter.ext_ok(name) || !self.valid(node, include_hidden, None) {
                    continue;
                }
                let path = self.path(node);
                let score = if self_hit || inherited {
                    if need_pre && !fq.matches_pre(name, &path.to_string_lossy(), is_dir) {
                        continue;
                    }
                    let depth = self.depth(node) as i32;
                    if self_hit {
                        let raw = score_launcher_name(name, &folded_kw).unwrap_or(420);
                        (raw + if is_dir { 15 } else { 0 } - depth * 4).max(1)
                    } else {
                        (420 - depth * 4 + if is_dir { 5 } else { 0 }).max(1)
                    }
                } else {
                    let Some(&py_sc) = py_scores.get(&(k as u32)) else {
                        continue;
                    };
                    let depth = self.depth(node) as i32;
                    (py_sc - depth * 4).max(1)
                };
                out.push((
                    FileEntry {
                        path,
                        name: name.to_string(),
                        pinyin: None,
                        is_dir,
                    },
                    score,
                ));
            }
            return out;
        }

        // 策略 3：仅含 `in:` 目录条件时，在目录节点上自顶向下传播匹配标记并收集全部后代条目。
        if !fq.in_terms.is_empty() {
            let simple_term = (fq.in_terms.len() == 1
                && !fq.in_terms[0].contains(['\\', '/', ':']))
            .then(|| fq.in_terms[0].as_str());
            let dir_bitmap = simple_term.map(|term| {
                let aliases = in_term_aliases(term);
                self.build_name_bitmap(&|name| {
                    let lower = name.to_lowercase();
                    lower.contains(term) || aliases.iter().any(|&a| lower == a)
                })
                .0
            });
            let mut ancestor_in = vec![false; n];
            let mut out = Vec::new();
            for i in 1..n {
                let f = self.flags[i];
                if f & REMOVED != 0 {
                    continue;
                }
                let p = self.parent[i];
                let inherited = p != NONE && (p as usize) < i && ancestor_in[p as usize];
                let is_dir = f & DIR != 0;
                if is_dir {
                    let self_in = if inherited {
                        true
                    } else if let Some(ref bm) = dir_bitmap {
                        let k = self.name_id[i] as usize;
                        bm[k / 64] & (1u64 << (k % 64)) != 0
                    } else {
                        let dir_path = self.path(i as u32);
                        let probe = format!(
                            "{}\\_",
                            dir_path.to_string_lossy().replace('/', "\\").to_lowercase()
                        );
                        fq.in_terms.iter().all(|t| in_term_matches(t, &probe))
                    };
                    if self_in {
                        ancestor_in[i] = true;
                    }
                }
                if !inherited || (is_dir && fq.size.is_some()) {
                    continue;
                }
                let node = i as u32;
                let name = self.name(node);
                if kind.is_some() && super::FileKind::of(name, is_dir) != kind {
                    continue;
                }
                if !fq.ext_filter.ext_ok(name) || !self.valid(node, include_hidden, None) {
                    continue;
                }
                let path = self.path(node);
                if has_path_globs && !fq.matches_pre(name, &path.to_string_lossy(), is_dir) {
                    continue;
                }
                let depth = self.depth(node) as i32;
                out.push((
                    FileEntry {
                        path,
                        name: name.to_string(),
                        pinyin: None,
                        is_dir,
                    },
                    (420 - depth * 4).max(1),
                ));
            }
            return out;
        }

        // 策略 4：兜底全量扫描（仅 `kind` / `-ext:` / `size:` / `modified:` / 路径通配符 / 含路径分隔符关键词）。
        let threads = if n < PARALLEL_ENTRIES_THRESHOLD {
            1
        } else {
            std::thread::available_parallelism()
                .map_or(4, |t| t.get())
                .clamp(1, 16)
        };
        let per = n.div_ceil(threads).max(1);
        let found = Mutex::new(Vec::<(FileEntry, i32)>::new());
        std::thread::scope(|s| {
            for t in 0..threads {
                let lo = t * per;
                let hi = ((t + 1) * per).min(n);
                if lo >= hi {
                    break;
                }
                let found = &found;
                s.spawn(move || {
                    let mut hits = Vec::new();
                    for i in lo.max(1)..hi {
                        let f = self.flags[i];
                        if f & REMOVED != 0 {
                            continue;
                        }
                        let is_dir = f & DIR != 0;
                        if is_dir && fq.size.is_some() {
                            continue;
                        }
                        let node = i as u32;
                        let name = self.name(node);
                        if kind.is_some() && super::FileKind::of(name, is_dir) != kind {
                            continue;
                        }
                        if !fq.ext_filter.ext_ok(name) || !self.valid(node, include_hidden, None) {
                            continue;
                        }
                        let path = self.path(node);
                        if !fq.matches_pre(name, &path.to_string_lossy(), is_dir) {
                            continue;
                        }
                        let depth = self.depth(node) as i32;
                        hits.push((
                            FileEntry {
                                path,
                                name: name.to_string(),
                                pinyin: None,
                                is_dir,
                            },
                            (400 - depth * 4).max(1),
                        ));
                    }
                    if !hits.is_empty() {
                        found.lock().unwrap_or_else(|e| e.into_inner()).extend(hits);
                    }
                });
            }
        });
        found.into_inner().unwrap_or_else(|e| e.into_inner())
    }

    /// 供 `rutools` 启动器使用的综合检索：
    /// 1. 唯一名位图主通道（对齐 `rustyfiles` 的排名机制）；
    /// 2. 结果不足时复用同一位图补扫祖先目录名；
    /// 3. 结果仍不足且查询为纯 ASCII 字母数字时，补扫唯一名拼音缓存。
    pub fn search_for_launcher(
        &self,
        query: &str,
        include_hidden: bool,
        max: usize,
    ) -> Vec<(FileEntry, i32)> {
        let trimmed = query.trim();
        if trimmed.chars().count() < 2 || self.parent.len() <= 1 || max == 0 {
            return Vec::new();
        }
        let (matched, any, is_plain_text) = self.name_matches(trimmed);
        let folded_q = fold_search(trimmed);
        let mut out: Vec<(FileEntry, i32)> = Vec::new();
        let mut seen_nodes: HashSet<u32> = HashSet::new();

        if any {
            let keep_names = 600usize.max(max.saturating_mul(2));
            let rank = |name: &str| {
                if is_plain_text {
                    score_launcher_name(name, &folded_q)
                } else {
                    Some(500)
                }
            };
            let ranked = self.collect_ranked_from_bitmap(
                &matched,
                None,
                include_hidden,
                false,
                max,
                keep_names,
                &rank,
            );
            for (raw_score, node) in ranked {
                if !seen_nodes.insert(node) {
                    continue;
                }
                let is_dir = self.flags[node as usize] & DIR != 0;
                let depth = self.depth(node) as i32;
                let score = (raw_score + if is_dir { 15 } else { 0 } - depth * 4).max(1);
                out.push((self.entry_of(node), score));
            }
        }

        // 祖先目录名补扫：复用阶段一位图，单趟传播命中的目录祖先。
        if out.len() < max && is_plain_text && any {
            let n = self.parent.len();
            let mut ancestor_score = vec![0i32; n];
            for i in 1..n {
                let f = self.flags[i];
                if f & REMOVED != 0 {
                    continue;
                }
                let p = self.parent[i];
                let inherited = if p != NONE && (p as usize) < i {
                    ancestor_score[p as usize]
                } else {
                    0
                };
                let self_dir_score = if f & DIR != 0 {
                    let k = self.name_id[i] as usize;
                    if matched[k / 64] & (1u64 << (k % 64)) != 0 {
                        420
                    } else {
                        0
                    }
                } else {
                    0
                };
                let sc = self_dir_score.max(inherited);
                ancestor_score[i] = sc;
                if inherited > 0
                    && !seen_nodes.contains(&(i as u32))
                    && self.valid(i as u32, include_hidden, None)
                {
                    let depth = self.depth(i as u32) as i32;
                    let score = (inherited - depth * 4 + if f & DIR != 0 { 5 } else { 0 }).max(1);
                    seen_nodes.insert(i as u32);
                    out.push((self.entry_of(i as u32), score));
                    if out.len() >= max {
                        break;
                    }
                }
            }
        }

        // 唯一名拼音补扫：只扫含汉字的唯一名列表。
        if out.len() < max
            && is_plain_text
            && trimmed
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b' ')
        {
            self.names.ensure_pinyin();
            let query_lower = trimmed.to_ascii_lowercase();
            let mut py_scores: HashMap<u32, i32> = HashMap::new();
            let mut py_kept = vec![0u64; self.names.len().div_ceil(64)];
            {
                let cache = self.names.pinyin.read().unwrap_or_else(|e| e.into_inner());
                let mut best: Vec<(i32, u32)> = Vec::new();
                for (name_id, full, initials) in cache.iter() {
                    if let Some(sc) = search::score_pinyin_parts(&query_lower, full, initials) {
                        best.push((sc - 120, name_id));
                    }
                }
                best.sort_unstable_by_key(|a| std::cmp::Reverse(a.0));
                best.truncate(600usize.max(max.saturating_mul(2)));
                for (sc, k) in best {
                    py_scores.insert(k, sc);
                    if (k as usize / 64) < py_kept.len() {
                        py_kept[k as usize / 64] |= 1u64 << (k % 64);
                    }
                }
            }
            if !py_scores.is_empty() {
                let mut hits: Vec<(i32, u32, u32)> = Vec::new();
                for i in 1..self.parent.len() {
                    if self.flags[i] & REMOVED != 0 || seen_nodes.contains(&(i as u32)) {
                        continue;
                    }
                    let k = self.name_id[i];
                    if py_kept
                        .get(k as usize / 64)
                        .is_none_or(|w| (w >> (k % 64)) & 1 == 0)
                    {
                        continue;
                    }
                    let Some(&sc) = py_scores.get(&k) else {
                        continue;
                    };
                    if self.valid(i as u32, include_hidden, None) {
                        hits.push((sc, self.depth(i as u32), i as u32));
                    }
                }
                hits.sort_unstable_by(|a, b| b.0.cmp(&a.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)));
                for (sc, depth, node) in hits {
                    if out.len() >= max {
                        break;
                    }
                    if seen_nodes.insert(node) {
                        out.push((self.entry_of(node), (sc - depth as i32 * 4).max(1)));
                    }
                }
            }
        }

        out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.name.cmp(&b.0.name)));
        out.truncate(max);
        out
    }

    /// 无关键词时均匀步长采样有效条目（供纯 `size:` / `modified:` 过滤作候选池）。
    pub fn browse(&self, include_hidden: bool, limit: usize) -> Vec<(FileEntry, i32)> {
        let total = self.parent.len();
        if limit == 0 || total <= 1 {
            return Vec::new();
        }
        let step = (total - 1).div_ceil(limit).max(1);
        let mut out = Vec::new();
        let mut i = 1usize;
        while i < total && out.len() < limit {
            if self.valid(i as u32, include_hidden, None) {
                out.push((self.entry_of(i as u32), 0));
            }
            i += step;
        }
        out
    }

    fn entry_of(&self, node: u32) -> FileEntry {
        FileEntry {
            path: self.path(node),
            name: self.name(node).to_string(),
            pinyin: None,
            is_dir: self.flags[node as usize] & DIR != 0,
        }
    }

    /// 刷新指定目录（单测/同步路径）。
    #[cfg(test)]
    pub fn refresh_dirs(&mut self, dirs: &[PathBuf], cancel: &AtomicBool) -> bool {
        let plan = self.plan_refresh(dirs);
        if plan.dirs.is_empty() {
            return false;
        }
        let rules = Arc::clone(&self.rules);
        let root = self.root.clone();
        let r = read_refresh(plan, &rules, cancel, &root);
        let applied = self.apply_refresh(r);
        if applied {
            self.updated_at = now_secs();
        }
        applied
    }

    /// 第 1 步：生成刷新计划（仅需读索引）。
    pub fn plan_refresh(&self, dirs: &[PathBuf]) -> RefreshPlan {
        let mut nodes: Vec<(u32, PathBuf)> = Vec::new();
        for d in dirs {
            if self.rules.inside_skipped(&self.root, d) {
                continue;
            }
            if let Some(n) = self.node_of(d)
                && !nodes.iter().any(|(m, _)| *m == n)
            {
                nodes.push((n, d.clone()));
            }
        }
        let mut plan = RefreshPlan {
            generation: self.generation,
            dirs: Vec::new(),
        };
        if nodes.is_empty() {
            return plan;
        }
        let many = nodes.len() > 16;
        let wanted: HashMap<u32, usize> = if many {
            nodes
                .iter()
                .enumerate()
                .map(|(k, (n, _))| (*n, k))
                .collect()
        } else {
            HashMap::new()
        };
        let mut kids: Vec<Vec<u32>> = vec![Vec::new(); nodes.len()];
        for i in 1..self.parent.len() {
            if self.flags[i] & REMOVED != 0 {
                continue;
            }
            let p = self.parent[i];
            let k = if many {
                wanted.get(&p).copied()
            } else {
                nodes.iter().position(|(n, _)| *n == p)
            };
            if let Some(k) = k {
                kids[k].push(i as u32);
            }
        }
        let child_dirs: HashSet<u32> = kids
            .iter()
            .flatten()
            .copied()
            .filter(|&i| self.flags[i as usize] & DIR != 0)
            .collect();
        let mut frn_of: HashMap<u32, u64> = HashMap::new();
        if !child_dirs.is_empty() {
            for (frn, id) in self.frn.iter() {
                if child_dirs.contains(&id) {
                    frn_of.insert(id, frn);
                }
            }
        }
        for ((node, path), ids) in nodes.into_iter().zip(kids) {
            let kids = ids
                .into_iter()
                .map(|i| Kid {
                    id: i,
                    name: self.name(i).to_string(),
                    flags: self.flags[i as usize],
                    frn: frn_of.get(&i).copied().unwrap_or(0),
                })
                .collect();
            plan.dirs.push(PlanDir { node, path, kids });
        }
        plan
    }

    /// 第 3 步：应用无锁磁盘读取结果（若期间发生过 `compact()` 则放弃并返回 `false`）。
    pub fn apply_refresh(&mut self, r: Refresh) -> bool {
        if r.generation != self.generation {
            return false;
        }
        for d in r.dirs {
            for k in d.removed {
                self.mark_removed(d.node, k);
            }
            for (k, f) in d.flags {
                self.flags[k as usize] = f;
            }
            for a in d.added {
                let id = self.push(d.node, &a.name, a.flags);
                if a.flags & DIR != 0 && a.frn != 0 {
                    self.frn.insert(a.frn, id);
                }
                if let Some(sub) = a.sub {
                    self.graft(&sub, id);
                }
            }
        }
        self.updated_at = now_secs();
        true
    }

    fn mark_removed(&mut self, parent: u32, k: u32) {
        if self.flags[k as usize] & REMOVED != 0 {
            return;
        }
        self.flags[k as usize] |= REMOVED;
        self.removed += 1;
        if self.flags[k as usize] & DIR != 0 {
            let h = Self::dir_hash(parent, fold_key(self.name(k)));
            let (parent_of, names, name_id) = (&self.parent, &self.names, &self.name_id);
            let hash_of = |i: u32| {
                Self::dir_hash(
                    parent_of[i as usize],
                    fold_key(names.get_str(name_id[i as usize])),
                )
            };
            self.dirs.remove(h, k, hash_of);
        }
    }

    fn journal_dirs(&self, frns: &HashSet<u64>) -> Vec<PathBuf> {
        frns.iter()
            .filter_map(|f| self.frn.get(*f))
            .filter(|&n| self.valid(n, true, None))
            .map(|n| self.path(n))
            .collect()
    }

    #[cfg(test)]
    pub fn catch_up(&mut self, cancel: &AtomicBool) -> Result<usize, usn::Gap> {
        let (id, from) = self.journal.ok_or(usn::Gap::Lost)?;
        let (frns, next) = usn::changed_folders(&self.root, id, from, MAX_JOURNAL_CHANGED_FOLDERS)?;
        let dirs = self.journal_dirs(&frns);
        let count = dirs.len();
        self.refresh_dirs(&dirs, cancel);
        if !cancel.load(Ordering::Relaxed) {
            self.journal = Some((id, next));
            if count > 0 {
                self.updated_at = now_secs();
            }
        }
        Ok(count)
    }

    fn push(&mut self, parent: u32, name: &str, f: u8) -> u32 {
        let k = self.names.intern(name.as_bytes());
        self.push_id(parent, k, f)
    }

    fn push_id(&mut self, parent: u32, k: u32, f: u8) -> u32 {
        let id = self.parent.len() as u32;
        self.parent.push(parent);
        self.name_id.push(k);
        self.flags.push(f);
        if f & DIR != 0 {
            let h = self.dir_hash_of(id);
            let (parent_of, names, name_id) = (&self.parent, &self.names, &self.name_id);
            let hash_of = |i: u32| {
                Self::dir_hash(
                    parent_of[i as usize],
                    fold_key(names.get_str(name_id[i as usize])),
                )
            };
            self.dirs.insert(h, id, hash_of);
        }
        id
    }

    fn graft(&mut self, sub: &NameIndex, at: u32) {
        let base = self.parent.len() as u32 - 1;
        let frn_pairs: Vec<(u64, u32)> = sub
            .frn
            .iter()
            .filter(|&(_, n)| n != 0)
            .map(|(frn, n)| (frn, base + n))
            .collect();
        if !frn_pairs.is_empty() {
            self.frn.extend_pairs(frn_pairs);
        }
        for i in 1..sub.parent.len() as u32 {
            let f = sub.flags[i as usize];
            let p = sub.parent[i as usize];
            let parent = match p {
                0 => at,
                NONE => NONE,
                p => base + p,
            };
            let id = self.push(parent, sub.name(i), f);
            debug_assert_eq!(id, base + i);
            if f & REMOVED != 0 {
                self.removed += 1;
            }
        }
    }

    /// 清除所有墓碑节点及被删目录的后代，重建紧凑数组并自增 `generation`。
    pub fn compact(&mut self) {
        let n = self.parent.len();
        let mut keep = vec![false; n];
        keep[0] = true;
        let mut map = vec![NONE; n];
        map[0] = 0;
        let names = std::mem::replace(&mut self.names, Names::new());
        let mut out = NameIndex {
            root: self.root.clone(),
            parent: vec![NONE],
            name_id: vec![0],
            flags: vec![DIR],
            names,
            dirs: IdTable::new(),
            removed: 0,
            frn: FrnMap::new(),
            journal: self.journal,
            generation: self.generation + 1,
            rules: Arc::clone(&self.rules),
            updated_at: self.updated_at,
        };
        for i in 1..n {
            let p = self.parent[i];
            if self.flags[i] & REMOVED != 0 || p == NONE || !keep[p as usize] {
                continue;
            }
            keep[i] = true;
            map[i] = out.push_id(map[p as usize], self.name_id[i], self.flags[i]);
        }
        let mut frn_keys = Vec::with_capacity(self.frn.len());
        let mut frn_vals = Vec::with_capacity(self.frn.len());
        for (f, node) in self.frn.iter() {
            let mapped = map[node as usize];
            if mapped != NONE {
                frn_keys.push(f);
                frn_vals.push(mapped);
            }
        }
        out.frn = FrnMap::from_parts(frn_keys, frn_vals);
        out.shrink();
        *self = out;
    }

    // -------------------------------------------------------------- 持久化

    /// 伴生 56 字节 USN 游标文件路径（`.rfpos`）。
    pub fn position_file(path: &Path) -> PathBuf {
        path.with_extension("rfpos")
    }

    fn position_bytes(&self) -> Vec<u8> {
        let (jid, jnext) = self.journal.unwrap_or((0, -1));
        let mut b = Vec::with_capacity(POS_BYTES);
        b.extend_from_slice(POS_MAGIC);
        for v in [
            self.parent.len() as u64,
            self.names.len() as u64,
            self.names.pool.len() as u64,
            jid,
        ] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        b.extend_from_slice(&jnext.to_le_bytes());
        let sum = pos_checksum(&b);
        b.extend_from_slice(&sum.to_le_bytes());
        b
    }

    /// 原子写出 `.rfidx` v3 主文件，并删除旧 `.rfpos` 避免游标不一致。
    pub fn save(&self, path: &Path) -> std::io::Result<()> {
        if let Some(parent) = path.parent() {
            std::fs::create_dir_all(parent)?;
        }
        let seq = SAVE_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = path.with_file_name(format!(
            "{}.{}.{seq}.tmp",
            path.file_stem().and_then(|s| s.to_str()).unwrap_or("index"),
            std::process::id()
        ));
        let write_res = (|| -> std::io::Result<()> {
            let mut f = std::io::BufWriter::with_capacity(64 * 1024, std::fs::File::create(&tmp)?);
            f.write_all(INDEX_MAGIC)?;
            let root = self.root.to_string_lossy();
            f.write_all(&(root.len() as u32).to_le_bytes())?;
            f.write_all(root.as_bytes())?;
            f.write_all(&(self.parent.len() as u64).to_le_bytes())?;
            f.write_all(&(self.names.len() as u64).to_le_bytes())?;
            f.write_all(&(self.names.pool.len() as u64).to_le_bytes())?;
            f.write_all(as_bytes(&self.parent))?;
            f.write_all(as_bytes(&self.name_id))?;
            f.write_all(&self.flags)?;
            f.write_all(as_bytes(&self.names.off))?;
            f.write_all(&self.names.pool)?;
            let (jid, jnext) = self.journal.unwrap_or((0, -1));
            f.write_all(&jid.to_le_bytes())?;
            f.write_all(&jnext.to_le_bytes())?;
            f.write_all(&(self.frn.len() as u64).to_le_bytes())?;
            f.write_all(as_bytes(&self.frn.keys))?;
            f.write_all(as_bytes(&self.frn.vals))?;
            f.flush()
        })();
        if let Err(err) = write_res {
            let _ = std::fs::remove_file(&tmp);
            return Err(err);
        }
        let _ = std::fs::remove_file(Self::position_file(path));
        if let Err(err) = std::fs::rename(&tmp, path) {
            let _ = std::fs::remove_file(&tmp);
            return Err(err);
        }
        Ok(())
    }

    /// 索引结构未变时仅更新 56 字节伴生 `.rfpos`，不重写多 MB 的 `.rfidx` 主文件。
    pub fn save_position(&self, path: &Path) -> std::io::Result<bool> {
        use std::io::{Seek, SeekFrom};
        let mut f = std::fs::File::open(path)?;
        let mut magic = [0u8; 8];
        f.read_exact(&mut magic)?;
        let rl = read_u32(&mut f)? as u64;
        f.seek(SeekFrom::Current(rl as i64))?;
        let (n, k, pl) = (read_u64(&mut f)?, read_u64(&mut f)?, read_u64(&mut f)?);
        if &magic != INDEX_MAGIC
            || n != self.parent.len() as u64
            || k != self.names.len() as u64
            || pl != self.names.pool.len() as u64
        {
            return Ok(false);
        }
        let Some((jid, _)) = self.journal else {
            return Ok(true);
        };
        let at = 8 + 4 + rl + 24 + 9 * n + 4 * (k + 1) + pl;
        f.seek(SeekFrom::Start(at))?;
        let saved_id = read_u64(&mut f)?;
        if saved_id != jid && saved_id != 0 {
            return Ok(false);
        }
        drop(f);
        let pos = Self::position_file(path);
        let seq = SAVE_SEQ.fetch_add(1, Ordering::Relaxed);
        let tmp = pos.with_file_name(format!(
            "{}.{}.{seq}.rfpos.tmp",
            pos.file_stem().and_then(|s| s.to_str()).unwrap_or("index"),
            std::process::id()
        ));
        if let Err(err) = std::fs::write(&tmp, self.position_bytes()) {
            let _ = std::fs::remove_file(&tmp);
            return Err(err);
        }
        if let Err(err) = std::fs::rename(&tmp, &pos) {
            let _ = std::fs::remove_file(&tmp);
            return Err(err);
        }
        Ok(true)
    }

    fn read_position(&self, path: &Path) -> Option<((u64, i64), u64)> {
        let pos = Self::position_file(path);
        let b = std::fs::read(&pos).ok()?;
        if b.len() != POS_BYTES
            || &b[..8] != POS_MAGIC
            || pos_checksum(&b[..48]).to_le_bytes() != b[48..]
        {
            return None;
        }
        let u = |i: usize| u64::from_le_bytes(b[i..i + 8].try_into().unwrap_or([0; 8]));
        let (jid, jnext) = (u(32), u(40) as i64);
        let (id, _) = self.journal?;
        if u(8) != self.parent.len() as u64
            || u(16) != self.names.len() as u64
            || u(24) != self.names.pool.len() as u64
            || (jid != id && id != 0)
            || jnext < 0
        {
            return None;
        }
        let written = std::fs::metadata(&pos).ok()?.modified().ok()?;
        let saved = std::fs::metadata(path).ok()?.modified().ok()?;
        let secs = written
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        (written >= saved).then_some(((jid, jnext), secs))
    }

    /// 流式加载 `.rfidx` v3 文件并严格校验长度、UTF-8 字符边界及下标范围。
    pub fn load(path: &Path, rules: Arc<ExcludeRules>) -> std::io::Result<Self> {
        let bad = || std::io::Error::new(std::io::ErrorKind::InvalidData, "无效的索引文件");
        let file = std::fs::File::open(path)?;
        let meta = file.metadata()?;
        let size = meta.len() as usize;
        let mut updated_at = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let mut f = std::io::BufReader::with_capacity(64 * 1024, file);
        let mut magic = [0u8; 8];
        f.read_exact(&mut magic)?;
        if &magic != INDEX_MAGIC {
            return Err(bad());
        }
        let rl = read_u32(&mut f)? as usize;
        if rl > 4096 {
            return Err(bad());
        }
        let mut root_bytes = vec![0u8; rl];
        f.read_exact(&mut root_bytes)?;
        let root = PathBuf::from(String::from_utf8_lossy(&root_bytes).into_owned());
        let n = read_u64(&mut f)? as usize;
        let k = read_u64(&mut f)? as usize;
        let pl = read_u64(&mut f)? as usize;
        if n == 0
            || n.checked_mul(9)
                .and_then(|x| x.checked_add(k.checked_add(1)?.checked_mul(4)?))
                .and_then(|x| x.checked_add(pl))
                .and_then(|x| x.checked_add(24))
                .is_none_or(|x| x > size)
        {
            return Err(bad());
        }
        let parent = read_vec_u32(&mut f, n)?;
        let name_id = read_vec_u32(&mut f, n)?;
        let mut flags = vec![0u8; n];
        f.read_exact(&mut flags)?;
        let off = read_vec_u32(&mut f, k + 1)?;
        let mut pool = vec![0u8; pl];
        f.read_exact(&mut pool)?;
        if off[0] != 0
            || off[k] as usize != pl
            || off.windows(2).any(|w| w[0] > w[1])
            || std::str::from_utf8(&pool).is_err()
        {
            return Err(bad());
        }
        let text = std::str::from_utf8(&pool).unwrap_or("");
        if off.iter().any(|&o| !text.is_char_boundary(o as usize)) {
            return Err(bad());
        }
        if (0..n)
            .any(|i| name_id[i] as usize >= k || (parent[i] != NONE && parent[i] as usize >= n))
        {
            return Err(bad());
        }
        let jid = read_u64(&mut f)?;
        let jnext = read_u64(&mut f)? as i64;
        let nf = read_u64(&mut f)? as usize;
        if nf > n {
            return Err(bad());
        }
        let mut frns = vec![0u64; nf];
        f.read_exact(as_bytes_mut(&mut frns))?;
        let nodes = read_vec_u32(&mut f, nf)?;
        if nodes.iter().any(|&v| v as usize >= n) {
            return Err(bad());
        }
        let removed = flags.iter().filter(|&&f| f & REMOVED != 0).count();
        let names = Names {
            pool,
            off,
            lookup: IdTable::new(),
            pinyin: RwLock::new(PinyinCache::default()),
        };
        let journal = (jnext >= 0).then_some((jid, jnext));
        let mut ix = Self {
            root,
            parent,
            name_id,
            flags,
            names,
            dirs: IdTable::new(),
            removed,
            frn: FrnMap::from_parts(frns, nodes),
            journal,
            generation: 0,
            rules,
            updated_at,
        };
        ix.index_dirs();
        if let Some((pos, pos_secs)) = ix.read_position(path) {
            ix.journal = Some(pos);
            if pos_secs > updated_at {
                updated_at = pos_secs;
            }
            ix.updated_at = updated_at;
        }
        Ok(ix)
    }
}

/// 启动器文件名打分：完全相等 > 前缀 > 词边界 > 中间子串（按长度差略加分）。
pub(super) fn score_launcher_name(name: &str, folded_q: &str) -> Option<i32> {
    if folded_q.is_empty() {
        return Some(0);
    }
    let n = fold_search(name);
    let short = (40 - n.chars().count() as i32).max(0);
    if n == folded_q {
        return Some(1000);
    }
    if n.starts_with(folded_q) {
        return Some(800 + short);
    }
    let is_start = |i: usize| {
        i == 0
            || !n[..i]
                .chars()
                .next_back()
                .is_some_and(char::is_alphanumeric)
    };
    if n.match_indices(folded_q).any(|(i, _)| is_start(i)) {
        return Some(600 + short);
    }
    if let Some(i) = n.find(folded_q) {
        return Some(400 - (i as i32).min(100) + short / 2);
    }
    None
}

fn pos_checksum(b: &[u8]) -> u64 {
    b.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &x| {
        (h ^ x as u64).wrapping_mul(0x0100_0000_01b3)
    })
}

fn read_u32(r: &mut impl Read) -> std::io::Result<u32> {
    let mut b = [0u8; 4];
    r.read_exact(&mut b)?;
    Ok(u32::from_le_bytes(b))
}

fn read_u64(r: &mut impl Read) -> std::io::Result<u64> {
    let mut b = [0u8; 8];
    r.read_exact(&mut b)?;
    Ok(u64::from_le_bytes(b))
}

fn as_bytes<T: Copy>(v: &[T]) -> &[u8] {
    // SAFETY: 仅用于 u8/u32/u64 等无填充、任意位模式合法的基础整数切片，目标为小端 Windows。
    unsafe { std::slice::from_raw_parts(v.as_ptr().cast::<u8>(), std::mem::size_of_val(v)) }
}

fn as_bytes_mut<T: Copy>(v: &mut [T]) -> &mut [u8] {
    // SAFETY: 同上，且持有 `&mut [T]` 保证独占访问。
    unsafe { std::slice::from_raw_parts_mut(v.as_mut_ptr().cast::<u8>(), std::mem::size_of_val(v)) }
}

fn read_vec_u32(r: &mut impl Read, n: usize) -> std::io::Result<Vec<u32>> {
    let mut v = vec![0u32; n];
    r.read_exact(as_bytes_mut(&mut v))?;
    Ok(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tree(tag: &str) -> PathBuf {
        let root = std::env::temp_dir().join(format!("rt-nameindex-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        for (dir, files) in [
            ("", vec!["Rapor.pdf", "notlar.txt"]),
            ("Proje", vec!["main.rs", "RAPOR eski.docx"]),
            ("Proje/Çizimler", vec!["ışık.png", "İkon.svg"]),
        ] {
            let d = root.join(dir);
            std::fs::create_dir_all(&d).unwrap();
            for f in files {
                std::fs::write(d.join(f), b"x").unwrap();
            }
        }
        root
    }

    fn names(v: &[PathBuf]) -> Vec<String> {
        let mut n: Vec<String> = v
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        n.sort();
        n
    }

    #[test]
    fn builds_and_finds_case_insensitively() {
        let root = tree("find");
        let ix = NameIndex::build(&root, Arc::default(), &AtomicBool::new(false));
        assert_eq!(ix.live(), 9);
        assert_eq!(ix.live_entries(), 8);
        assert_eq!(
            names(&ix.search("rapor", None, false, 100).unwrap()),
            ["RAPOR eski.docx", "Rapor.pdf"]
        );
        assert_eq!(
            names(&ix.search("IŞIK", None, false, 100).unwrap()),
            ["ışık.png"]
        );
        assert_eq!(
            names(&ix.search("*.rs", None, false, 100).unwrap()),
            ["main.rs"]
        );
        assert_eq!(
            names(
                &ix.search("rapor", Some(&root.join("Proje")), false, 100)
                    .unwrap()
            ),
            ["RAPOR eski.docx"]
        );
        assert!(
            ix.search("rapor", Some(&root.join("yok")), false, 100)
                .is_none()
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn cloud_folder_enters_but_junction_does_not() {
        let dir = FILE_ATTR_DIRECTORY | FILE_ATTR_REPARSE_POINT;
        assert!(enters(flags_of(FILE_ATTR_DIRECTORY, 0, b"Docs")));
        assert!(enters(flags_of(dir, 0x9000_601a, b"OneDrive")));
        assert!(!enters(flags_of(dir, 0xA000_0003, b"Junction")));
        assert!(!enters(flags_of(dir, 0xA000_000C, b"Symlink")));
        assert!(!enters(flags_of(
            FILE_ATTR_REPARSE_POINT,
            0x9000_601a,
            b"cloud.pdf"
        )));
    }

    #[test]
    fn left_out_folders_stay_out_after_changes() {
        let root = tree("skipout");
        std::fs::create_dir_all(root.join("node_modules/pkg")).unwrap();
        std::fs::write(root.join("node_modules/pkg/index.js"), b"x").unwrap();
        let mut ix = NameIndex::build(&root, Arc::default(), &AtomicBool::new(false));
        assert_eq!(
            names(&ix.search("node_modules", None, false, 10).unwrap()),
            ["node_modules"]
        );
        std::fs::write(root.join("node_modules/yeni.js"), b"x").unwrap();
        ix.refresh_dirs(
            &[root.join("node_modules"), root.join("node_modules/pkg")],
            &AtomicBool::new(false),
        );
        assert!(ix.search("js", None, false, 100).unwrap().is_empty());
        assert!(
            ix.search("js", Some(&root.join("node_modules")), false, 100)
                .is_none()
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_folder_made_again_is_read_anew() {
        let root = tree("again");
        let mut ix = NameIndex::build(&root, Arc::default(), &AtomicBool::new(false));
        if ix.frn.is_empty() {
            let _ = std::fs::remove_dir_all(&root);
            return;
        }
        std::fs::remove_dir_all(root.join("Proje")).unwrap();
        std::fs::create_dir_all(root.join("Proje")).unwrap();
        std::fs::write(root.join("Proje/yepyeni.txt"), b"x").unwrap();
        ix.refresh_dirs(std::slice::from_ref(&root), &AtomicBool::new(false));
        assert_eq!(
            names(&ix.search("yepyeni", None, false, 10).unwrap()),
            ["yepyeni.txt"]
        );
        assert!(ix.search("main", None, false, 10).unwrap().is_empty());
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn stale_refresh_is_dropped_and_searches_go_on() {
        let root = tree("locked");
        let mut ix = NameIndex::build(&root, Arc::default(), &AtomicBool::new(false));
        std::fs::write(root.join("sonradan.txt"), b"x").unwrap();
        let rules = Arc::clone(&ix.rules);
        let plan = ix.plan_refresh(std::slice::from_ref(&root));
        let r = read_refresh(plan, &rules, &AtomicBool::new(false), &root);
        ix.compact();
        assert!(!ix.apply_refresh(r));
        assert!(ix.search("sonradan", None, false, 10).unwrap().is_empty());

        let lock = RwLock::new(Some(ix));
        assert!(refresh_locked(
            &lock,
            std::slice::from_ref(&root),
            &AtomicBool::new(false)
        ));
        assert_eq!(
            names(
                &lock
                    .read()
                    .unwrap()
                    .as_ref()
                    .unwrap()
                    .search("sonradan", None, false, 10)
                    .unwrap()
            ),
            ["sonradan.txt"]
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn follows_changes_and_survives_saving_and_compact() {
        let root = tree("change");
        let mut ix = NameIndex::build(&root, Arc::default(), &AtomicBool::new(false));
        std::fs::remove_file(root.join("notlar.txt")).unwrap();
        std::fs::write(root.join("yeni rapor.md"), b"x").unwrap();
        std::fs::create_dir_all(root.join("Arşiv/2026")).unwrap();
        std::fs::write(root.join("Arşiv/2026/eski rapor.pdf"), b"x").unwrap();
        std::fs::remove_dir_all(root.join("Proje")).unwrap();
        ix.refresh_dirs(std::slice::from_ref(&root), &AtomicBool::new(false));
        assert!(ix.search("notlar", None, false, 10).unwrap().is_empty());
        assert!(ix.search("main", None, false, 10).unwrap().is_empty());
        assert_eq!(
            names(&ix.search("rapor", None, false, 10).unwrap()),
            ["Rapor.pdf", "eski rapor.pdf", "yeni rapor.md"]
        );
        let file = root.with_extension("rfidx");
        ix.save(&file).unwrap();
        let mut back = NameIndex::load(&file, Arc::default()).unwrap();
        back.compact();
        assert_eq!(back.removed, 0);
        assert_eq!(
            names(&back.search("rapor", None, false, 10).unwrap()),
            ["Rapor.pdf", "eski rapor.pdf", "yeni rapor.md"]
        );
        let _ = std::fs::remove_file(&file);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn id_table_finds_inserts_and_removes_like_a_set() {
        let hash = |id: u32| (id % 37) as u64 * 0x9e37_79b9;
        let mut t = IdTable::new();
        let mut model = HashSet::new();
        let mut x = 12345u32;
        for step in 0..10_000 {
            x = x.wrapping_mul(1_103_515_245).wrapping_add(12345);
            let id = (x >> 8) % 500;
            if model.contains(&id) && step % 3 != 0 {
                t.remove(hash(id), id, hash);
                model.remove(&id);
            } else if !model.contains(&id) {
                t.insert(hash(id), id, hash);
                model.insert(id);
            }
            if step % 997 == 0 {
                for probe in 0..500 {
                    assert_eq!(
                        t.find(hash(probe), |i| i == probe).is_some(),
                        model.contains(&probe)
                    );
                }
            }
        }
        assert_eq!(t.len, model.len());
    }

    #[test]
    fn names_are_stored_once() {
        let root = tree("names");
        for d in ["a", "b", "c"] {
            std::fs::create_dir_all(root.join(d)).unwrap();
            std::fs::write(root.join(d).join("README.md"), b"x").unwrap();
        }
        let ix = NameIndex::build(&root, Arc::default(), &AtomicBool::new(false));
        assert_eq!(ix.distinct_names(), 13);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn catches_up_from_the_change_journal() {
        let root = tree("journal");
        if usn::query(&root).is_none() {
            let _ = std::fs::remove_dir_all(&root);
            return;
        }
        let ix = NameIndex::build(&root, Arc::default(), &AtomicBool::new(false));
        assert!(ix.journal().is_some());
        let file = root.with_extension("j.rfidx");
        ix.save(&file).unwrap();
        drop(ix);
        std::fs::write(root.join("Proje/Çizimler/yeni rapor.png"), b"x").unwrap();
        std::fs::create_dir_all(root.join("Yeni/İç")).unwrap();
        std::fs::write(root.join("Yeni/İç/rapor özet.txt"), b"x").unwrap();
        std::fs::remove_file(root.join("Rapor.pdf")).unwrap();
        std::fs::rename(root.join("Proje"), root.join("Projeler")).unwrap();
        let mut back = NameIndex::load(&file, Arc::default()).unwrap();
        let changed = back.catch_up(&AtomicBool::new(false)).unwrap();
        assert!(changed >= 1);
        let found = back.search("rapor", None, false, 20).unwrap();
        assert_eq!(
            names(&found),
            ["RAPOR eski.docx", "rapor özet.txt", "yeni rapor.png"]
        );
        assert!(found.contains(&root.join("Projeler/Çizimler/yeni rapor.png")));
        assert_eq!(back.catch_up(&AtomicBool::new(false)).unwrap(), 0);
        let _ = std::fs::remove_file(&file);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn position_saves_leave_index_untouched_and_reject_corrupt() {
        let root = tree("pos");
        let mut ix = NameIndex::build(&root, Arc::default(), &AtomicBool::new(false));
        ix.journal = Some((7, 100));
        let file = root.with_extension("pos.rfidx");
        let pos = NameIndex::position_file(&file);
        ix.save(&file).unwrap();
        let bytes = std::fs::read(&file).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(30));
        ix.set_journal_next(150);
        assert!(ix.save_position(&file).unwrap());
        assert_eq!(std::fs::read(&file).unwrap(), bytes);
        assert_eq!(
            NameIndex::load(&file, Arc::default()).unwrap().journal(),
            Some((7, 150))
        );
        // 损坏的校验和会被忽略，回退到主文件中的游标 100。
        let mut bad = std::fs::read(&pos).unwrap();
        bad[POS_BYTES - 12] ^= 1;
        std::fs::write(&pos, &bad).unwrap();
        assert_eq!(
            NameIndex::load(&file, Arc::default()).unwrap().journal(),
            Some((7, 100))
        );
        // 全量保存会删除旧 .rfpos。
        ix.set_journal_next(180);
        ix.save(&file).unwrap();
        assert!(!pos.exists());
        assert_eq!(
            NameIndex::load(&file, Arc::default()).unwrap().journal(),
            Some((7, 180))
        );
        let _ = std::fs::remove_file(&file);
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn load_rejects_non_char_boundary_corrupted_cache() {
        let dir = std::env::temp_dir().join(format!("rt-nameindex-badutf8-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("bad.rfidx");
        let mut f = std::fs::File::create(&file).unwrap();
        f.write_all(INDEX_MAGIC).unwrap();
        f.write_all(&2u32.to_le_bytes()).unwrap();
        f.write_all(b"C:").unwrap();
        f.write_all(&2u64.to_le_bytes()).unwrap(); // n = 2
        f.write_all(&2u64.to_le_bytes()).unwrap(); // k = 2
        let pool = "报".as_bytes(); // 3 字节 UTF-8
        f.write_all(&(pool.len() as u64).to_le_bytes()).unwrap();
        f.write_all(as_bytes(&[NONE, 0u32])).unwrap(); // parent
        f.write_all(as_bytes(&[0u32, 1u32])).unwrap(); // name_id
        f.write_all(&[DIR, 0u8]).unwrap(); // flags
        f.write_all(as_bytes(&[0u32, 1u32, 3u32])).unwrap(); // off[1]=1 落在字符内部
        f.write_all(pool).unwrap();
        f.write_all(&0u64.to_le_bytes()).unwrap();
        f.write_all(&(-1i64).to_le_bytes()).unwrap();
        f.write_all(&0u64.to_le_bytes()).unwrap();
        drop(f);
        assert!(NameIndex::load(&file, Arc::default()).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn launcher_search_supports_ranking_ancestor_path_pinyin_and_hidden() {
        let root = std::env::temp_dir().join(format!("rt-nameindex-launch-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(root.join("Documents")).unwrap();
        std::fs::write(root.join("Documents/report.txt"), b"x").unwrap();
        std::fs::write(root.join("settings"), b"x").unwrap();
        std::fs::write(root.join("settings_extra.txt"), b"x").unwrap();
        std::fs::write(root.join("my_settings.txt"), b"x").unwrap();
        std::fs::write(root.join("预算报告.xlsx"), b"x").unwrap();
        std::fs::write(root.join(".hidden.txt"), b"x").unwrap();

        let ix = NameIndex::build(&root, Arc::default(), &AtomicBool::new(false));
        let exact = score_launcher_name("settings", "settings").unwrap();
        let prefix = score_launcher_name("settings_extra.txt", "settings").unwrap();
        let inner = score_launcher_name("my_settings.txt", "settings").unwrap();
        assert!(exact > prefix && prefix > inner);

        assert!(
            ix.search_for_launcher("documents", false, 10)
                .iter()
                .any(|(f, _)| f.name == "report.txt")
        );
        assert!(
            ix.search_for_launcher("ysbg", false, 10)
                .iter()
                .any(|(f, _)| f.name == "预算报告.xlsx")
        );
        assert!(
            ix.search_for_launcher("yusuan", false, 10)
                .iter()
                .any(|(f, _)| f.name == "预算报告.xlsx")
        );
        assert!(ix.search_for_launcher("hidden", false, 10).is_empty());
        assert!(
            ix.search_for_launcher("hidden", true, 10)
                .iter()
                .any(|(f, _)| f.name == ".hidden.txt")
        );
        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn search_complete_returns_all_matches_without_truncation() {
        use crate::search::filequery::FileQuery;
        let root =
            std::env::temp_dir().join(format!("rt-nameindex-complete-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let dl = root.join("Downloads");
        let sub = dl.join("deep");
        std::fs::create_dir_all(&sub).unwrap();
        for i in 0..1_200 {
            let dir = if i % 2 == 0 { &dl } else { &sub };
            std::fs::write(dir.join(format!("doc_{i:04}.pdf")), b"x").unwrap();
        }
        std::fs::write(dl.join("main.c"), b"x").unwrap();
        std::fs::write(dl.join("报告_2025.pdf"), b"x").unwrap();
        std::fs::write(dl.join("预算报告.xlsx"), b"x").unwrap();
        std::fs::create_dir_all(dl.join("fake.pdf")).unwrap();

        let ix = NameIndex::build(&root, Arc::default(), &AtomicBool::new(false));
        let pdf_hits = ix.search_complete(&FileQuery::parse("*.pdf", 0), None, false);
        assert_eq!(
            pdf_hits.len(),
            1_201,
            "应完整返回全部 1201 个 PDF 且排除目录"
        );

        let c_hits = ix.search_complete(&FileQuery::parse("*.c", 0), None, false);
        assert_eq!(c_hits.len(), 1);
        assert_eq!(c_hits[0].0.name, "main.c");

        let combo_hits = ix.search_complete(&FileQuery::parse("报告 *.pdf", 0), None, false);
        assert_eq!(combo_hits.len(), 1);
        assert_eq!(combo_hits[0].0.name, "报告_2025.pdf");

        let in_hits = ix.search_complete(&FileQuery::parse("in:下载", 0), None, false);
        assert_eq!(
            in_hits.len(),
            1_205,
            "Downloads 下应包含 1203 个文件与 2 个子目录（deep、fake.pdf）"
        );
        let py_hits = ix.search_complete(&FileQuery::parse("ysbg", 0), None, false);
        assert!(py_hits.iter().any(|(f, _)| f.name == "预算报告.xlsx"));

        let multi_hits = ix.search_complete(&FileQuery::parse("deep doc_0001", 0), None, false);
        assert_eq!(multi_hits.len(), 1);
        assert_eq!(multi_hits[0].0.name, "doc_0001.pdf");

        std::fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn load_rejects_old_v2_magic() {
        let dir = std::env::temp_dir().join(format!("rt-nameindex-v2-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("old.rfidx");
        std::fs::write(&file, b"RFNIX\0\0\x02").unwrap();
        assert!(NameIndex::load(&file, Arc::default()).is_err());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn frn_map_sorts_overwrites_and_extends() {
        let mut m = FrnMap::from_parts(vec![30, 10, 20, 10], vec![3, 1, 2, 11]);
        assert_eq!(m.len(), 3);
        assert_eq!(m.get(10), Some(11));
        assert_eq!(m.get(20), Some(2));
        assert_eq!(m.get(30), Some(3));
        assert_eq!(m.get(99), None);
        m.insert(15, 150);
        m.insert(20, 200);
        assert_eq!(m.get(15), Some(150));
        assert_eq!(m.get(20), Some(200));
        m.extend_pairs([(5, 50), (30, 300)]);
        assert_eq!(m.keys, vec![5, 10, 15, 20, 30]);
        assert_eq!(m.vals, vec![50, 11, 150, 200, 300]);
    }

    #[test]
    fn lookup_is_dropped_and_pinyin_cache_is_lazy_and_incremental() {
        let root = std::env::temp_dir().join(format!("rt-nameindex-lazy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("项目计划.md"), b"x").unwrap();

        let ix = NameIndex::build(&root, Arc::default(), &AtomicBool::new(false));
        assert_eq!(ix.names.lookup.len, 0);
        assert!(ix.names.lookup.slots.is_empty());
        assert_eq!(ix.names.pinyin.read().unwrap().built_for_names, 0);

        let file = root.with_extension("lazy.rfidx");
        ix.save(&file).unwrap();
        let mut back = NameIndex::load(&file, Arc::default()).unwrap();
        assert_eq!(back.names.lookup.len, 0);
        assert!(back.names.lookup.slots.is_empty());
        assert_eq!(back.names.pinyin.read().unwrap().built_for_names, 0);

        assert!(
            back.search_for_launcher("xmjh", false, 10)
                .iter()
                .any(|(f, _)| f.name == "项目计划.md")
        );
        assert!(back.names.pinyin.read().unwrap().built_for_names > 0);
        assert!(back.memory() > 0);

        // 增量刷新新增中文文件后仍可按拼音搜到。
        std::fs::write(root.join("预算明细.xlsx"), b"x").unwrap();
        assert!(back.refresh_dirs(std::slice::from_ref(&root), &AtomicBool::new(false)));
        assert!(
            back.search_for_launcher("ysmx", false, 10)
                .iter()
                .any(|(f, _)| f.name == "预算明细.xlsx")
        );
        let _ = std::fs::remove_file(&file);
        let _ = std::fs::remove_dir_all(&root);
    }
}
