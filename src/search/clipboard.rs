//! 剪贴板历史：监听、去重、持久化，以及文本/图片的复制回去。
//!
//! 监听跑在独立线程的隐藏窗口里，靠 `AddClipboardFormatListener` 收 `WM_CLIPBOARDUPDATE`；
//! 主线程每帧 `poll()` 一次，把共享列表同步到本地并落盘。

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, Sender};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

use crate::platform;
use crate::platform::dib::decode_dib;

/// 最多保留的条数。
const MAX_ENTRIES: usize = 300;
/// 单条文本上限。
const MAX_TEXT: usize = 20_000;

/// 一条剪贴板记录的载荷。
#[derive(Clone, Debug)]
pub enum Payload {
    Text(String),
    Files(Vec<PathBuf>),
    Image {
        width: u32,
        height: u32,
        dib: PathBuf,
    },
}

/// 一条剪贴板记录。
#[derive(Clone, Debug)]
pub struct Entry {
    pub at: u64,
    pub hash: u64,
    pub payload: Payload,
    search_lower: String,
    preview_text: String,
}

impl Entry {
    fn new(at: u64, hash: u64, payload: Payload) -> Self {
        let search_lower = compute_search_text(&payload).to_lowercase();
        let preview_text = compute_preview(&payload);
        Self {
            at,
            hash,
            payload,
            search_lower,
            preview_text,
        }
    }

    /// 参与搜索的小写文本（零堆分配借用）。
    pub fn search_lower(&self) -> &str {
        &self.search_lower
    }

    /// 列表里显示的单行预览。
    pub fn preview(&self) -> String {
        self.preview_text.clone()
    }

    /// 类型标签。
    pub fn kind_label(&self) -> &'static str {
        match self.payload {
            Payload::Text(_) => "文本",
            Payload::Files(_) => "文件",
            Payload::Image { .. } => "图片",
        }
    }

    /// 类型图标字形。
    pub fn glyph(&self) -> &'static str {
        match self.payload {
            Payload::Text(_) => "文",
            Payload::Files(_) => "档",
            Payload::Image { .. } => "图",
        }
    }
}

/// 剪贴板历史。
pub struct Clipboard {
    entries: Vec<Entry>,
    shared: Arc<Mutex<Vec<Entry>>>,
    notify: Receiver<()>,
    path: PathBuf,
    image_dir: PathBuf,
}

fn compute_search_text(payload: &Payload) -> String {
    match payload {
        Payload::Text(text) => text.clone(),
        Payload::Files(files) => files
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect::<Vec<_>>()
            .join("\n"),
        Payload::Image { width, height, .. } => format!("图片 {width}×{height}"),
    }
}

fn compute_preview(payload: &Payload) -> String {
    match payload {
        Payload::Text(text) => {
            let line = text.split('\n').next().unwrap_or("").trim();
            let mut out: String = line.chars().take(120).collect();
            if out.is_empty() {
                out = text.chars().take(120).collect();
            }
            out
        }
        Payload::Files(files) => {
            if files.len() == 1 {
                files[0].to_string_lossy().to_string()
            } else {
                format!("{} 个文件", files.len())
            }
        }
        Payload::Image { width, height, .. } => format!("图片 {width}×{height}"),
    }
}

static SHARED: OnceLock<Arc<Mutex<Vec<Entry>>>> = OnceLock::new();
static NOTIFY: OnceLock<Mutex<Sender<()>>> = OnceLock::new();
static DIRTY: AtomicBool = AtomicBool::new(false);

impl Clipboard {
    /// 读取磁盘历史并启动监听线程。
    pub fn start() -> Self {
        let dir = appdata_dir();
        let path = dir.join("clipboard.tsv");
        let image_dir = dir.join("clip-img");
        let entries = load(&path);
        let shared = Arc::new(Mutex::new(entries.clone()));
        let _ = SHARED.set(shared.clone());
        let (tx, rx) = mpsc::channel();
        let _ = NOTIFY.set(Mutex::new(tx));
        // 启动时先收一次当前剪贴板，避免「刚复制完就打开启动器」反而没有记录。
        if let Some(entry) = capture(&image_dir)
            && let Ok(mut list) = shared.lock()
            && list.first().map(|e| e.hash) != Some(entry.hash)
        {
            list.retain(|e| e.hash != entry.hash);
            list.insert(0, entry);
            list.truncate(MAX_ENTRIES);
            DIRTY.store(true, Ordering::Release);
        }
        let image_dir_thread = image_dir.clone();
        std::thread::spawn(move || listen(image_dir_thread));
        Self {
            entries,
            shared,
            notify: rx,
            path,
            image_dir,
        }
    }

    /// 每帧调用；无变动时跳过加锁，共享列表变了就同步并落盘。
    pub fn poll(&mut self) -> bool {
        if !DIRTY.swap(false, Ordering::Acquire) {
            return false;
        }
        while self.notify.try_recv().is_ok() {}
        let Ok(shared) = self.shared.lock() else {
            return false;
        };
        let changed = shared.len() != self.entries.len()
            || shared.first().map(|e| e.hash) != self.entries.first().map(|e| e.hash);
        if changed {
            self.entries = shared.clone();
            drop(shared);
            self.save();
        }
        changed
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    /// 把一条记录放回剪贴板。
    pub fn copy_back(&self, index: usize) -> bool {
        let Some(entry) = self.entries.get(index) else {
            return false;
        };
        match &entry.payload {
            Payload::Text(text) => platform::set_clipboard_text(text),
            Payload::Files(files) => files
                .first()
                .map(|p| platform::set_clipboard_text(&p.to_string_lossy()))
                .unwrap_or(false),
            Payload::Image { dib, .. } => std::fs::read(dib)
                .map(|bytes| platform::set_clipboard_dib(&bytes))
                .unwrap_or(false),
        }
    }

    /// 图片缩略图（最长边 `max_side`）：返回 (宽, 高, RGBA)。
    pub fn thumbnail(&self, index: usize, max_side: u32) -> Option<(u32, u32, Vec<u8>)> {
        let Some(Entry {
            payload: Payload::Image { dib, .. },
            ..
        }) = self.entries.get(index)
        else {
            return None;
        };
        let bytes = std::fs::read(dib).ok()?;
        decode_dib(&bytes, max_side)
    }

    /// 清空历史。
    pub fn clear(&mut self) {
        if let Ok(mut shared) = self.shared.lock() {
            shared.clear();
        }
        self.entries.clear();
        let _ = std::fs::remove_dir_all(&self.image_dir);
        self.save();
    }

    fn save(&self) {
        let mut text = String::new();
        for entry in &self.entries {
            match &entry.payload {
                Payload::Text(value) => {
                    text.push_str(&format!(
                        "text\t{}\t{:x}\t{}\n",
                        entry.at,
                        entry.hash,
                        escape(value)
                    ));
                }
                Payload::Files(files) => {
                    let joined = files
                        .iter()
                        .map(|p| p.to_string_lossy().to_string())
                        .collect::<Vec<_>>()
                        .join("\n");
                    text.push_str(&format!(
                        "files\t{}\t{:x}\t{}\n",
                        entry.at,
                        entry.hash,
                        escape(&joined)
                    ));
                }
                Payload::Image { width, height, dib } => {
                    text.push_str(&format!(
                        "image\t{}\t{:x}\t{}\t{}\t{}\n",
                        entry.at,
                        entry.hash,
                        escape(&dib.to_string_lossy()),
                        width,
                        height
                    ));
                }
            }
        }
        if let Some(parent) = self.path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let _ = std::fs::write(&self.path, text);
    }
}

fn appdata_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("rutools")
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

fn escape(text: &str) -> String {
    text.replace('\\', "\\\\")
        .replace('\n', "\\n")
        .replace('\r', "")
        .replace('\t', "\\t")
}

fn unescape(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars();
    while let Some(ch) = chars.next() {
        if ch != '\\' {
            out.push(ch);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('\\') => out.push('\\'),
            Some(other) => out.push(other),
            None => break,
        }
    }
    out
}

fn load(path: &Path) -> Vec<Entry> {
    let Ok(text) = std::fs::read_to_string(path) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for line in text.lines() {
        let parts: Vec<&str> = line.splitn(6, '\t').collect();
        let Some(at) = parts.get(1).and_then(|v| v.parse::<u64>().ok()) else {
            continue;
        };
        let Some(hash) = parts.get(2).and_then(|v| u64::from_str_radix(v, 16).ok()) else {
            continue;
        };
        let payload = match parts.first().copied() {
            Some("text") => Payload::Text(unescape(parts.get(3).copied().unwrap_or(""))),
            Some("files") => Payload::Files(
                unescape(parts.get(3).copied().unwrap_or(""))
                    .lines()
                    .filter(|line| !line.trim().is_empty())
                    .map(PathBuf::from)
                    .collect(),
            ),
            Some("image") => {
                let dib = PathBuf::from(unescape(parts.get(3).copied().unwrap_or("")));
                if !dib.exists() {
                    continue;
                }
                Payload::Image {
                    width: parts.get(4).and_then(|v| v.parse().ok()).unwrap_or(0),
                    height: parts.get(5).and_then(|v| v.parse().ok()).unwrap_or(0),
                    dib,
                }
            }
            _ => continue,
        };
        out.push(Entry::new(at, hash, payload));
    }
    out.truncate(MAX_ENTRIES);
    out
}

fn fnv(bytes: &[u8]) -> u64 {
    let mut hash = 0xcbf2_9ce4_8422_2325u64;
    for byte in bytes {
        hash ^= u64::from(*byte);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

/// 从当前剪贴板读一条记录；没有可记录的内容时返回 None。
fn capture(image_dir: &Path) -> Option<Entry> {
    let files = platform::clipboard_files();
    if !files.is_empty() {
        let joined = files
            .iter()
            .map(|p| p.to_string_lossy().to_string())
            .collect::<Vec<_>>()
            .join("\n");
        return Some(Entry::new(
            now_secs(),
            fnv(joined.as_bytes()),
            Payload::Files(files),
        ));
    }
    if let Some(bytes) = platform::clipboard_dib()
        && let Some((width, height)) = platform::clipboard_image_size()
    {
        let hash = fnv(&bytes);
        let _ = std::fs::create_dir_all(image_dir);
        let path = image_dir.join(format!("{hash:016x}.dib"));
        if !path.exists() {
            let _ = std::fs::write(&path, &bytes);
        }
        return Some(Entry::new(
            now_secs(),
            hash,
            Payload::Image {
                width,
                height,
                dib: path,
            },
        ));
    }
    let text = platform::clipboard_text()?;
    if text.trim().is_empty() {
        return None;
    }
    let text: String = text.chars().take(MAX_TEXT).collect();
    Some(Entry::new(
        now_secs(),
        fnv(text.as_bytes()),
        Payload::Text(text),
    ))
}

fn push(entry: Entry) {
    let Some(shared) = SHARED.get() else {
        return;
    };
    let Ok(mut list) = shared.lock() else {
        return;
    };
    if list.first().map(|e| e.hash) == Some(entry.hash) {
        return;
    }
    list.retain(|e| e.hash != entry.hash);
    list.insert(0, entry);
    list.truncate(MAX_ENTRIES);
    drop(list);
    DIRTY.store(true, Ordering::Release);
    if let Some(tx) = NOTIFY.get()
        && let Ok(tx) = tx.lock()
    {
        let _ = tx.send(());
    }
}

fn on_clipboard_update(image_dir: &Path) {
    if let Some(entry) = capture(image_dir) {
        push(entry);
    }
}

// ── 隐藏窗口与消息循环 ───────────────────────────────────────────────

type Hwnd = isize;
const HWND_MESSAGE: Hwnd = -3;
const WM_CLIPBOARDUPDATE: u32 = 0x031D;

#[repr(C)]
pub(crate) struct WndClassW {
    pub(crate) style: u32,
    pub(crate) wnd_proc: Option<extern "system" fn(Hwnd, u32, usize, isize) -> isize>,
    pub(crate) cls_extra: i32,
    pub(crate) wnd_extra: i32,
    pub(crate) instance: Hwnd,
    pub(crate) icon: Hwnd,
    pub(crate) cursor: Hwnd,
    pub(crate) background: Hwnd,
    pub(crate) menu_name: *const u16,
    pub(crate) class_name: *const u16,
}

#[repr(C)]
#[derive(Default)]
pub(crate) struct MsgPoint {
    pub(crate) x: i32,
    pub(crate) y: i32,
}

#[repr(C)]
#[derive(Default)]
pub(crate) struct Msg {
    pub(crate) hwnd: Hwnd,
    pub(crate) message: u32,
    pub(crate) wparam: usize,
    pub(crate) lparam: isize,
    pub(crate) time: u32,
    pub(crate) pt: MsgPoint,
    pub(crate) private: u32,
}

#[link(name = "user32")]
unsafe extern "system" {
    pub(crate) fn RegisterClassW(class: *const WndClassW) -> u16;
    pub(crate) fn CreateWindowExW(
        ex_style: u32,
        class: *const u16,
        name: *const u16,
        style: u32,
        x: i32,
        y: i32,
        width: i32,
        height: i32,
        parent: Hwnd,
        menu: Hwnd,
        instance: Hwnd,
        param: *mut core::ffi::c_void,
    ) -> Hwnd;
    pub(crate) fn DefWindowProcW(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> isize;
    pub(crate) fn GetMessageW(msg: *mut Msg, hwnd: Hwnd, min: u32, max: u32) -> i32;
    pub(crate) fn TranslateMessage(msg: *const Msg) -> i32;
    pub(crate) fn DispatchMessageW(msg: *const Msg) -> isize;
    fn AddClipboardFormatListener(hwnd: Hwnd) -> i32;
}

#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetModuleHandleW(name: *const u16) -> Hwnd;
}

static IMAGE_DIR: OnceLock<PathBuf> = OnceLock::new();

extern "system" fn wnd_proc(hwnd: Hwnd, msg: u32, wparam: usize, lparam: isize) -> isize {
    if msg == WM_CLIPBOARDUPDATE
        && let Some(dir) = IMAGE_DIR.get()
    {
        on_clipboard_update(dir);
    }
    // SAFETY: 交回系统默认处理；四个参数都来自消息循环。
    unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
}

fn wide(text: &str) -> Vec<u16> {
    text.encode_utf16().chain(std::iter::once(0)).collect()
}

fn listen(image_dir: PathBuf) {
    let _ = IMAGE_DIR.set(image_dir);
    let class_name = wide(&format!("rutools-clip-{}", std::process::id()));
    let class = WndClassW {
        style: 0,
        wnd_proc: Some(wnd_proc),
        cls_extra: 0,
        wnd_extra: 0,
        instance: 0,
        icon: 0,
        cursor: 0,
        background: 0,
        menu_name: std::ptr::null(),
        class_name: class_name.as_ptr(),
    };
    // SAFETY: 只在监听线程里注册类并创建消息窗口；窗口句柄不跨线程传递。
    unsafe {
        let instance = GetModuleHandleW(std::ptr::null());
        let mut class = class;
        class.instance = instance;
        if RegisterClassW(&class) == 0 {
            return;
        }
        let name = wide("");
        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            name.as_ptr(),
            0,
            0,
            0,
            0,
            0,
            HWND_MESSAGE,
            0,
            instance,
            std::ptr::null_mut(),
        );
        if hwnd == 0 {
            return;
        }
        AddClipboardFormatListener(hwnd);
        let mut msg = Msg::default();
        while GetMessageW(&mut msg, 0, 0, 0) > 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_roundtrip() {
        let text = "a\tb\nc\\d";
        assert_eq!(unescape(&escape(text)), text);
    }
}
