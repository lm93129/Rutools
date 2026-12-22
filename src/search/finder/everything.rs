//! Everything 原生 `WM_COPYDATA` IPC 查询（不依赖 `Everything64.dll`，同时兼容 1.4 与 1.5a）。
//!
//! 对照 `rustyfiles/crates/rf-win/src/everything.rs` 实现：
//! - 通过独立 `"rt-everything"` 线程创建 `HWND_MESSAGE` 隐藏消息窗口接收回传；
//! - 发送 `EVERYTHING_IPC_COPYDATA_QUERY2W`（`dwData = 18`），解析 `EVERYTHING_IPC_LIST2`；
//! - 多词查询优先将前序词转为 `path:w` 限定父路径，无结果时回退 `MATCHPATH`。

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Mutex, OnceLock};
use std::time::Duration;

use crate::search::clipboard::{
    CreateWindowExW, DefWindowProcW, DispatchMessageW, GetMessageW, Msg, RegisterClassW,
    TranslateMessage, WndClassW,
};
use crate::search::filequery::{FileQuery, SizeOp, in_term_aliases};

use super::matcher::fold_search;
use super::nameindex::score_launcher_name;
use super::scan::{ExcludeRules, is_always_excluded_path};
use super::{FileEntry, FileKind};

const WM_COPYDATA: u32 = 74;
const HWND_MESSAGE: isize = -3;
const MSGFLT_ALLOW: u32 = 1;
const SMTO_BLOCK: u32 = 1;
const SMTO_ABORTIFHUNG: u32 = 2;
const WS_OVERLAPPED: u32 = 0;

const QUERY2W: usize = 18;
const MATCHDIACRITICS: u32 = 0x10;
const MATCHPATH: u32 = 0x04;
const SORT_PATH_ASCENDING: u32 = 3;
const ITEM_FOLDER: u32 = 0x01;
const ITEM_DRIVE: u32 = 0x02;
const REQUEST_NAME: u32 = 0x01;
const REQUEST_PATH: u32 = 0x02;
const REQUEST_FULL_PATH_AND_NAME: u32 = 0x04;
const REQUEST_EXTENSION: u32 = 0x08;
const REQUEST_SIZE: u32 = 0x10;
const MAX_COPYDATA: usize = 64 * 1024 * 1024;
const TIMEOUT: Duration = Duration::from_millis(1500);

#[repr(C)]
struct CopyDataStruct {
    dw_data: usize,
    cb_data: u32,
    lp_data: *mut core::ffi::c_void,
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> isize;
}

#[link(name = "user32")]
unsafe extern "system" {
    fn FindWindowW(class_name: *const u16, window_name: *const u16) -> isize;
    fn ChangeWindowMessageFilterEx(
        hwnd: isize,
        message: u32,
        action: u32,
        change_filter_struct: *mut core::ffi::c_void,
    ) -> i32;
    fn SendMessageTimeoutW(
        hwnd: isize,
        msg: u32,
        w_param: usize,
        l_param: isize,
        flags: u32,
        timeout: u32,
        result: *mut usize,
    ) -> isize;
}

fn wide_str(s: &str) -> Vec<u16> {
    OsStr::new(s)
        .encode_wide()
        .chain(std::iter::once(0))
        .collect()
}

fn everything_window() -> Option<isize> {
    for class in [
        "EVERYTHING_TASKBAR_NOTIFICATION_(1.5a)",
        "EVERYTHING_TASKBAR_NOTIFICATION",
    ] {
        let w = wide_str(class);
        // SAFETY: w 以 0 结尾，window_name 为空表示按类名查找。
        let hwnd = unsafe { FindWindowW(w.as_ptr(), std::ptr::null()) };
        if hwnd != 0 {
            return Some(hwnd);
        }
    }
    None
}

/// 检查 Everything 是否正在运行（优先 1.5a，兼容 1.4）。
pub(super) fn available() -> bool {
    everything_window().is_some()
}

static AWAITED: Mutex<Option<(usize, Sender<Vec<u8>>)>> = Mutex::new(None);
static QUERY_SERIAL: Mutex<u32> = Mutex::new(0);
static QUERY_LOCK: Mutex<()> = Mutex::new(());

extern "system" fn receiver_proc(hwnd: isize, msg: u32, w_param: usize, l_param: isize) -> isize {
    if msg == WM_COPYDATA {
        if l_param == 0 {
            return 0;
        }
        // SAFETY: WM_COPYDATA 的 l_param 在消息同步分派期间指向有效 COPYDATASTRUCT。
        let cds = unsafe { &*(l_param as *const CopyDataStruct) };
        let mut awaited = AWAITED.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((id, tx)) = awaited.as_ref()
            && *id == cds.dw_data
        {
            let len = cds.cb_data as usize;
            let bytes = if cds.lp_data.is_null() || len == 0 || len > MAX_COPYDATA {
                Vec::new()
            } else {
                // SAFETY: lp_data 非空且 len <= MAX_COPYDATA，仅在 WM_COPYDATA 回调内拷贝。
                unsafe { std::slice::from_raw_parts(cds.lp_data.cast::<u8>(), len) }.to_vec()
            };
            let _ = tx.send(bytes);
            *awaited = None;
        }
        return 1;
    }
    // SAFETY: 透传其余系统消息至默认窗口过程。
    unsafe { DefWindowProcW(hwnd, msg, w_param, l_param) }
}

fn receiver() -> Option<isize> {
    static HWND_SLOT: OnceLock<Option<isize>> = OnceLock::new();
    *HWND_SLOT.get_or_init(|| {
        let (tx, rx) = channel();
        std::thread::Builder::new()
            .name("rt-everything".into())
            .spawn(move || {
                let class = wide_str("rutools_everything_reply");
                // SAFETY: 仅获取当前进程模块句柄。
                let instance = unsafe { GetModuleHandleW(std::ptr::null()) };
                let wc = WndClassW {
                    style: 0,
                    wnd_proc: Some(receiver_proc),
                    cls_extra: 0,
                    wnd_extra: 0,
                    instance,
                    icon: 0,
                    cursor: 0,
                    background: 0,
                    menu_name: std::ptr::null(),
                    class_name: class.as_ptr(),
                };
                // SAFETY: wc 的类名以 0 结尾且在调用期间存活。
                unsafe {
                    RegisterClassW(&wc);
                }
                // SAFETY: 创建仅收消息的隐藏窗口（HWND_MESSAGE）。
                let hwnd = unsafe {
                    CreateWindowExW(
                        0,
                        class.as_ptr(),
                        std::ptr::null(),
                        WS_OVERLAPPED,
                        0,
                        0,
                        0,
                        0,
                        HWND_MESSAGE,
                        0,
                        instance,
                        std::ptr::null_mut(),
                    )
                };
                if hwnd == 0 {
                    let _ = tx.send(None);
                    return;
                }
                // 允许以更高权限运行的 Everything 回传 WM_COPYDATA。
                // SAFETY: hwnd 有效。
                unsafe {
                    ChangeWindowMessageFilterEx(
                        hwnd,
                        WM_COPYDATA,
                        MSGFLT_ALLOW,
                        std::ptr::null_mut(),
                    );
                }
                let _ = tx.send(Some(hwnd));
                let mut msg = Msg::default();
                // SAFETY: 标准线程消息循环，msg 为完整栈结构。
                unsafe {
                    while GetMessageW(&mut msg, 0, 0, 0) > 0 {
                        TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                }
            })
            .ok()?;
        rx.recv().ok().flatten()
    })
}

#[derive(Debug, PartialEq, Eq)]
struct Found {
    name: String,
    dir: bool,
    size: Option<u64>,
}

fn query_with(
    search: &str,
    request: u32,
    search_flags: u32,
    max_results: u32,
    sort_type: u32,
) -> Option<Vec<Found>> {
    let _query_guard = QUERY_LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let everything = everything_window()?;
    let reply_to = receiver()?;
    let id = {
        let mut serial = QUERY_SERIAL.lock().unwrap_or_else(|e| e.into_inner());
        *serial = serial.wrapping_add(1).max(1);
        *serial as usize + 0x5254_0000
    };
    let text = wide_str(search);
    let header: [u32; 7] = [
        reply_to as u32,
        id as u32,
        search_flags,
        0,
        max_results,
        request,
        sort_type,
    ];
    let mut buf = Vec::with_capacity(28 + text.len() * 2);
    for v in header {
        buf.extend_from_slice(&v.to_le_bytes());
    }
    for c in &text {
        buf.extend_from_slice(&c.to_le_bytes());
    }
    let cds = CopyDataStruct {
        dw_data: QUERY2W,
        cb_data: buf.len() as u32,
        lp_data: buf.as_mut_ptr().cast(),
    };

    let (tx, rx) = channel();
    *AWAITED.lock().unwrap_or_else(|e| e.into_inner()) = Some((id, tx));
    // SAFETY: cds 与 buf 均在同步 SendMessageTimeoutW 期间保持有效。
    let sent = unsafe {
        SendMessageTimeoutW(
            everything,
            WM_COPYDATA,
            reply_to as usize,
            (&cds as *const CopyDataStruct) as isize,
            SMTO_BLOCK | SMTO_ABORTIFHUNG,
            TIMEOUT.as_millis() as u32,
            std::ptr::null_mut(),
        )
    };
    if sent == 0 {
        let mut awaited = AWAITED.lock().unwrap_or_else(|e| e.into_inner());
        if awaited.as_ref().is_some_and(|(cur, _)| *cur == id) {
            *awaited = None;
        }
        return None;
    }
    let reply = rx.recv_timeout(TIMEOUT).ok()?;
    let mut awaited = AWAITED.lock().unwrap_or_else(|e| e.into_inner());
    if awaited.as_ref().is_some_and(|(cur, _)| *cur == id) {
        *awaited = None;
    }
    drop(awaited);
    parse_reply(&reply).ok()
}

/// 安全解析 `EVERYTHING_IPC_LIST2` 回复，防止超大 `numitems` 或溢出长度造成 OOM。
fn parse_reply(b: &[u8]) -> Result<Vec<Found>, &'static str> {
    if b.len() < 20 {
        return Err("回复过短");
    }
    let u32_at = |o: usize| -> Result<u32, &'static str> {
        let end = o.checked_add(4).ok_or("偏移溢出")?;
        b.get(o..end)
            .map(|s| u32::from_le_bytes(s.try_into().unwrap_or([0; 4])))
            .ok_or("字段越界")
    };
    let numitems = u32_at(4)? as usize;
    let max_items = (b.len() - 20) / 8;
    if numitems > max_items {
        return Err("条目数超出缓冲区");
    }
    let request = u32_at(12)?;
    let mut out = Vec::with_capacity(numitems);
    for i in 0..numitems {
        let item_flags = u32_at(20 + i * 8)?;
        let dir = item_flags & (ITEM_FOLDER | ITEM_DRIVE) != 0;
        let mut p = u32_at(20 + i * 8 + 4)? as usize;
        let mut name = String::new();
        let read_text = |p: &mut usize| -> Result<String, &'static str> {
            let len = u32_at(*p)? as usize;
            let start = p.checked_add(4).ok_or("偏移溢出")?;
            let byte_len = len.checked_mul(2).ok_or("长度溢出")?;
            let end = start.checked_add(byte_len).ok_or("偏移溢出")?;
            let next = end.checked_add(2).ok_or("偏移溢出")?;
            let s = b.get(start..end).ok_or("文本越界")?;
            let units: Vec<u16> = s
                .as_chunks::<2>()
                .0
                .iter()
                .map(|c| u16::from_le_bytes(*c))
                .collect();
            *p = next;
            Ok(String::from_utf16_lossy(&units))
        };
        if request & REQUEST_NAME != 0 {
            name = read_text(&mut p)?;
        }
        if request & REQUEST_PATH != 0 {
            let _ = read_text(&mut p)?;
        }
        if request & REQUEST_FULL_PATH_AND_NAME != 0 {
            name = read_text(&mut p)?;
        }
        if request & REQUEST_EXTENSION != 0 {
            let _ = read_text(&mut p)?;
        }
        let size = if request & REQUEST_SIZE != 0 {
            let end = p.checked_add(8).ok_or("偏移溢出")?;
            let s = b.get(p..end).ok_or("大小越界")?;
            let v = i64::from_le_bytes(s.try_into().unwrap_or([0; 8]));
            (v >= 0).then_some(v as u64)
        } else {
            None
        };
        out.push(Found { name, dir, size });
    }
    Ok(out)
}

/// 构造 Everything 查询表达式（纯函数）：多词查询将前序词转为 `path:w`，末词匹配文件名。
fn build_search_expr(pattern: &str, dirs_only: bool) -> (String, u32) {
    let trimmed = pattern.trim();
    let has_path_sep = trimmed.contains(['\\', '/']);
    let has_operator = trimmed.contains([':', '"', '|', '!']);
    let mut parts = Vec::new();
    if dirs_only {
        parts.push("folder:".to_string());
    }
    if has_path_sep || has_operator {
        parts.push(trimmed.to_string());
        return (
            parts.join(" "),
            MATCHDIACRITICS | if has_path_sep { MATCHPATH } else { 0 },
        );
    }
    let words: Vec<&str> = trimmed.split_whitespace().collect();
    if words.len() >= 2 {
        let (parents, leaf) = words.split_at(words.len() - 1);
        for w in parents {
            parts.push(format!("path:{w}"));
        }
        parts.push(leaf[0].to_string());
        (parts.join(" "), MATCHDIACRITICS)
    } else {
        parts.push(trimmed.to_string());
        (parts.join(" "), MATCHDIACRITICS)
    }
}

/// 查询 Everything 返回 `(完整路径, 是否目录)`。
pub(super) fn search(pattern: &str, dirs_only: bool, max: usize) -> Vec<(PathBuf, bool)> {
    let trimmed = pattern.trim();
    if trimmed.is_empty() || max == 0 || !available() {
        return Vec::new();
    }
    let cap = max.min(50_000) as u32;
    let (expr, flags) = build_search_expr(trimmed, dirs_only);
    let mut out: Vec<(PathBuf, bool)> = query_with(
        &expr,
        REQUEST_FULL_PATH_AND_NAME,
        flags,
        cap,
        SORT_PATH_ASCENDING,
    )
    .unwrap_or_default()
    .into_iter()
    .filter(|f| !f.name.is_empty())
    .map(|f| (PathBuf::from(f.name), f.dir))
    .collect();
    if out.is_empty()
        && trimmed.contains(char::is_whitespace)
        && !trimmed.contains([':', '"', '|', '!'])
    {
        let fallback = if dirs_only {
            format!("folder: {trimmed}")
        } else {
            trimmed.to_string()
        };
        if let Some(found) = query_with(
            &fallback,
            REQUEST_FULL_PATH_AND_NAME,
            MATCHDIACRITICS | MATCHPATH,
            cap,
            SORT_PATH_ASCENDING,
        ) {
            out = found
                .into_iter()
                .filter(|f| !f.name.is_empty())
                .map(|f| (PathBuf::from(f.name), f.dir))
                .collect();
        }
    }
    out
}

fn path_in_scopes(path: &Path, scopes: &[PathBuf]) -> bool {
    if scopes.is_empty() {
        return true;
    }
    let path_norm = path
        .to_string_lossy()
        .replace('/', "\\")
        .to_ascii_lowercase();
    scopes.iter().any(|scope| {
        let base = scope
            .to_string_lossy()
            .replace('/', "\\")
            .trim_end_matches('\\')
            .to_ascii_lowercase();
        if base.is_empty() {
            return true;
        }
        path_norm == base
            || path_norm
                .strip_prefix(&base)
                .is_some_and(|rest| rest.starts_with('\\'))
    })
}

fn path_excluded_by_rules(path: &Path, name: &str, rules: &ExcludeRules) -> bool {
    if is_always_excluded_path(path) {
        return true;
    }
    if rules.patterns.is_empty() {
        return false;
    }
    if rules.excluded_file(path, name) {
        return true;
    }
    for anc in path.ancestors().skip(1) {
        let Some(anc_name) = anc.file_name().and_then(|s| s.to_str()) else {
            break;
        };
        if rules.excluded_file(anc, anc_name) {
            return true;
        }
    }
    false
}

fn path_depth(path: &Path) -> i32 {
    path.components().count().saturating_sub(2) as i32
}

fn quote_everything_term(term: &str) -> String {
    if term.contains(char::is_whitespace) && !term.starts_with('"') {
        format!("\"{term}\"")
    } else {
        term.to_string()
    }
}

/// 构造完整 `FileQuery` + `FileKind` 对应的 Everything 查询表达式（纯函数）。
fn build_file_query_expr(fq: &FileQuery, kind: Option<FileKind>) -> Option<(String, u32)> {
    let mut parts: Vec<String> = Vec::new();
    let mut flags = MATCHDIACRITICS;

    if let Some(k) = kind {
        if k == FileKind::Folder {
            parts.push("folder:".to_string());
        } else {
            let exts = k.extensions();
            if !exts.is_empty() {
                parts.push(format!("ext:{}", exts.join(";")));
            }
        }
    }
    if !fq.ext_filter.exts.is_empty() {
        parts.push(format!("ext:{}", fq.ext_filter.exts.join(";")));
    }
    if !fq.ext_filter.not_exts.is_empty() {
        parts.push(format!("!ext:{}", fq.ext_filter.not_exts.join(";")));
    }
    for glob in &fq.globs {
        if glob.contains('\\') {
            flags |= MATCHPATH;
            parts.push(format!("path:{}", quote_everything_term(glob)));
        } else {
            parts.push(quote_everything_term(glob));
        }
    }
    for term in &fq.in_terms {
        let mut opts = vec![format!("path:\"{term}\"")];
        for &alias in in_term_aliases(term) {
            opts.push(format!("path:\"{alias}\""));
        }
        if opts.len() == 1 {
            parts.push(opts.pop().unwrap_or_default());
        } else {
            parts.push(format!("<{}>", opts.join("|")));
        }
    }
    for kw in &fq.keywords {
        if kw.contains(['\\', '/']) {
            flags |= MATCHPATH;
        }
        parts.push(quote_everything_term(kw));
    }
    if let Some(sz) = fq.size {
        let op = match sz.op {
            SizeOp::Lt => "<",
            SizeOp::Le => "<=",
            SizeOp::Gt => ">",
            SizeOp::Ge => ">=",
            SizeOp::Eq => "",
        };
        parts.push(format!("size:{op}{}", sz.bytes));
    }
    if parts.is_empty() {
        let mod_filter = fq.modified?;
        let date_of = |secs: u64| -> Option<String> {
            use chrono::{Local, TimeZone};
            Local
                .timestamp_opt(secs as i64, 0)
                .single()
                .map(|dt| dt.format("%Y-%m-%d").to_string())
        };
        match (
            mod_filter.after.and_then(date_of),
            mod_filter.before.and_then(date_of),
        ) {
            (Some(a), Some(b)) => parts.push(format!("dm:{a}..{b}")),
            (Some(a), None) => parts.push(format!("dm:>={a}")),
            (None, Some(b)) => parts.push(format!("dm:<{b}")),
            (None, None) => parts.push("*".to_string()),
        }
    }
    Some((parts.join(" "), flags))
}

/// 供 `FinderSnapshot` 使用的 Everything 完整语法检索。
pub(super) fn search_query(
    fq: &FileQuery,
    kind: Option<FileKind>,
    include_hidden: bool,
    rules: &ExcludeRules,
    scopes: &[PathBuf],
    limit: usize,
) -> Option<Vec<(FileEntry, i32)>> {
    if limit == 0 || !available() {
        return None;
    }
    let (expr, flags) = build_file_query_expr(fq, kind)?;
    let cap = limit.min(50_000) as u32;
    let found = query_with(
        &expr,
        REQUEST_FULL_PATH_AND_NAME,
        flags,
        cap,
        SORT_PATH_ASCENDING,
    )?;
    let primary_folded = fq
        .keywords
        .iter()
        .max_by_key(|w| w.chars().count())
        .map(|w| fold_search(w));
    let mut out = Vec::with_capacity(found.len().min(limit));
    for item in found {
        if out.len() >= limit {
            break;
        }
        if item.name.is_empty() {
            continue;
        }
        let path = PathBuf::from(&item.name);
        if !path_in_scopes(&path, scopes) {
            continue;
        }
        let Some(entry) = FileEntry::new_with_hidden(path, item.dir, include_hidden) else {
            continue;
        };
        if path_excluded_by_rules(&entry.path, &entry.name, rules) {
            continue;
        }
        if kind.is_some() && FileKind::of(&entry.name, entry.is_dir) != kind {
            continue;
        }
        let path_text = entry.path.to_string_lossy();
        if !fq.matches_pre(&entry.name, &path_text, entry.is_dir) {
            continue;
        }
        let depth = path_depth(&entry.path);
        let raw = match primary_folded.as_deref() {
            Some(kw) => score_launcher_name(&entry.name, kw).unwrap_or(420),
            None => 500,
        };
        let score = (raw + if entry.is_dir { 15 } else { 0 } - depth * 4).max(1);
        out.push((entry, score));
    }
    Some(out)
}

/// 供 `FinderSnapshot` 使用的 Everything 检索（优先模式或自建索引未就绪兜底）。
pub(super) fn search_entries(
    query: &str,
    include_hidden: bool,
    rules: &ExcludeRules,
    scopes: &[PathBuf],
    limit: usize,
) -> Option<Vec<(FileEntry, i32)>> {
    let trimmed = query.trim();
    if trimmed.chars().count() < 2 || limit == 0 || !available() {
        return None;
    }
    let raw_limit = limit.saturating_mul(3).min(50_000);
    let raw = search(trimmed, false, raw_limit);
    let folded_q = fold_search(trimmed);
    let mut out = Vec::with_capacity(limit.min(raw.len()));
    for (path, is_dir) in raw {
        if out.len() >= limit {
            break;
        }
        if !path_in_scopes(&path, scopes) {
            continue;
        }
        let Some(entry) = FileEntry::new_with_hidden(path, is_dir, include_hidden) else {
            continue;
        };
        if path_excluded_by_rules(&entry.path, &entry.name, rules) {
            continue;
        }
        let depth = path_depth(&entry.path);
        let raw_score = score_launcher_name(&entry.name, &folded_q).unwrap_or(420);
        let score = (raw_score + if entry.is_dir { 15 } else { 0 } - depth * 4).max(1);
        out.push((entry, score));
    }
    out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.name.cmp(&b.0.name)));
    Some(out)
}

/// 无关键词纯语法采样兜底。
pub(super) fn browse_entries(
    include_hidden: bool,
    rules: &ExcludeRules,
    scopes: &[PathBuf],
    limit: usize,
) -> Option<Vec<(FileEntry, i32)>> {
    if limit == 0 || !available() {
        return None;
    }
    let cap = limit.saturating_mul(3).min(10_000) as u32;
    let found = query_with(
        "*",
        REQUEST_FULL_PATH_AND_NAME,
        MATCHDIACRITICS,
        cap,
        SORT_PATH_ASCENDING,
    )?;
    let mut out = Vec::with_capacity(limit.min(found.len()));
    for item in found {
        if out.len() >= limit {
            break;
        }
        if item.name.is_empty() {
            continue;
        }
        let path = PathBuf::from(item.name);
        if !path_in_scopes(&path, scopes) {
            continue;
        }
        let Some(entry) = FileEntry::new_with_hidden(path, item.dir, include_hidden) else {
            continue;
        };
        if path_excluded_by_rules(&entry.path, &entry.name, rules) {
            continue;
        }
        out.push((entry, 0));
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_rejects_oversized_numitems_without_oom() {
        let mut buf = vec![0u8; 20];
        buf[4..8].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(parse_reply(&buf).is_err());
    }

    #[test]
    fn parse_rejects_overflowing_text_len() {
        let mut buf = vec![0u8; 32];
        buf[4..8].copy_from_slice(&1u32.to_le_bytes());
        buf[12..16].copy_from_slice(&REQUEST_NAME.to_le_bytes());
        buf[24..28].copy_from_slice(&28u32.to_le_bytes());
        buf[28..32].copy_from_slice(&u32::MAX.to_le_bytes());
        assert!(parse_reply(&buf).is_err());
    }

    #[test]
    fn parse_valid_reply() {
        let mut buf = vec![0u8; 28];
        buf[4..8].copy_from_slice(&1u32.to_le_bytes());
        buf[12..16].copy_from_slice(&(REQUEST_NAME | REQUEST_SIZE).to_le_bytes());
        buf[20..24].copy_from_slice(&ITEM_FOLDER.to_le_bytes());
        let data_off = buf.len() as u32;
        buf[24..28].copy_from_slice(&data_off.to_le_bytes());
        buf.extend_from_slice(&2u32.to_le_bytes());
        buf.extend_from_slice(&(b'h' as u16).to_le_bytes());
        buf.extend_from_slice(&(b'i' as u16).to_le_bytes());
        buf.extend_from_slice(&0u16.to_le_bytes());
        buf.extend_from_slice(&42i64.to_le_bytes());

        let found = parse_reply(&buf).unwrap();
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].name, "hi");
        assert!(found[0].dir);
        assert_eq!(found[0].size, Some(42));
    }

    #[test]
    fn build_search_expr_scopes_parent_words_to_path_and_last_word_to_name() {
        assert_eq!(
            build_search_expr("ai rustyfiles", false),
            ("path:ai rustyfiles".into(), MATCHDIACRITICS)
        );
        assert_eq!(
            build_search_expr("ai rustyfiles", true),
            ("folder: path:ai rustyfiles".into(), MATCHDIACRITICS)
        );
        assert_eq!(
            build_search_expr("rustyfiles", false),
            ("rustyfiles".into(), MATCHDIACRITICS)
        );
        assert_eq!(
            build_search_expr(r"ai\rustyfiles", false),
            (r"ai\rustyfiles".into(), MATCHDIACRITICS | MATCHPATH)
        );
    }

    #[test]
    fn build_file_query_expr_covers_common_syntax() {
        let (expr, flags) =
            build_file_query_expr(&FileQuery::parse("*.pdf 报告", 0), None).unwrap();
        assert!(expr.contains("*.pdf") && expr.contains("报告"), "{expr}");
        assert_eq!(flags, MATCHDIACRITICS);

        let (expr, _) = build_file_query_expr(&FileQuery::parse("in:下载", 0), None).unwrap();
        assert!(
            expr.contains(r#"<path:"下载"|path:"downloads">"#),
            "expr={expr}"
        );

        let (expr, _) =
            build_file_query_expr(&FileQuery::parse("ext:rs -ext:bak", 0), None).unwrap();
        assert!(
            expr.contains("ext:rs") && expr.contains("!ext:bak"),
            "{expr}"
        );

        let (expr, _) =
            build_file_query_expr(&FileQuery::parse("foo", 0), Some(FileKind::Folder)).unwrap();
        assert!(expr.starts_with("folder:"), "{expr}");

        let (expr, _) =
            build_file_query_expr(&FileQuery::parse("foo", 0), Some(FileKind::Document)).unwrap();
        assert!(
            expr.contains("ext:doc;docx;") && expr.contains("foo"),
            "{expr}"
        );

        let (expr, _) = build_file_query_expr(&FileQuery::parse("size:>10M", 0), None).unwrap();
        assert_eq!(expr, "size:>10485760");

        assert!(build_file_query_expr(&FileQuery::parse("", 0), None).is_none());
    }

    #[test]
    fn path_in_scopes_checks_directory_boundaries() {
        let scopes = vec![PathBuf::from(r"D:\work")];
        assert!(path_in_scopes(Path::new(r"d:\work\a.txt"), &scopes));
        assert!(path_in_scopes(Path::new(r"D:\work"), &scopes));
        assert!(!path_in_scopes(Path::new(r"D:\workspace\a.txt"), &scopes));
        assert!(path_in_scopes(Path::new(r"C:\any.txt"), &[]));
    }
}
