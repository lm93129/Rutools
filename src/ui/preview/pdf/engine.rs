//! PDF 页面预览：用 Windows 自带的 PDF 引擎（Windows.Data.Pdf，Windows 10/11 自带，
//! 无需额外软件）按需渲染。
//!
//! 打开时只读取页数和每页尺寸；预览弹窗按真实宽高比占位，滚动到视口附近的页才在
//! 独立 PDF 线程上渲染成位图（参考 rustyfiles DirectLook 的懒渲染思路）。
//!
//! WinRT 的 .join() 会阻塞线程，因此所有调用都在 PDF worker 线程上执行，绝不能在 UI 线程执行。

use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread;

use cpui::{Bitmap, Waker};
use windows::Data::Pdf::{PdfDocument, PdfPage, PdfPageRenderOptions};
use windows::Storage::FileAccessMode;
use windows::Storage::Streams::{DataReader, IRandomAccessStream, InMemoryRandomAccessStream};
use windows::Win32::System::WinRT::CreateRandomAccessStreamOnFile;
use windows::core::PCWSTR;

/// 单页在 PDF 中的逻辑尺寸（Windows.Data.Pdf 以 DIP 计，已应用页面旋转）。
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct PdfPageSize {
    pub(crate) width: f32,
    pub(crate) height: f32,
}

/// 打开 PDF 后立即能拿到的元数据：页数与每页尺寸。
pub(crate) struct PdfMeta {
    pub(crate) page_count: usize,
    pub(crate) pages: Vec<PdfPageSize>,
}

/// 页面尺寸读取失败时的 A4 兜底占位（宽高比保持常见纵向文档比例）。
const FALLBACK_PAGE: PdfPageSize = PdfPageSize {
    width: 794.0,
    height: 1123.0,
};
const MAX_PDF_PAGES: usize = 20_000;
const MAX_META_SCAN_PAGES: usize = 2_000;
const MAX_PAGE_SIDE_DIP: f32 = 20_000.0;
const MAX_RENDER_HEIGHT: u32 = 4096;
const MAX_RENDER_PIXELS: u64 = 16_000_000;
const MAX_PNG_BYTES: u64 = 32 * 1024 * 1024;
const S_OK: i32 = 0;
const S_FALSE: i32 = 1;
const RPC_E_CHANGED_MODE: i32 = 0x8001_0106u32 as i32;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PdfPreviewError {
    Password,
    Unreadable,
    Empty,
}

impl PdfPreviewError {
    pub(crate) fn message(self) -> &'static str {
        match self {
            PdfPreviewError::Password => {
                "这个 PDF 使用密码保护，暂不支持预览；按 Enter 用默认应用打开。"
            }
            PdfPreviewError::Unreadable => {
                "无法打开这个 PDF（文件可能已损坏）；按 Enter 用默认应用打开。"
            }
            PdfPreviewError::Empty => "这个 PDF 没有页面。",
        }
    }
}

/// 当前线程的 COM MTA 生命周期守卫；若已在 STA 模式下则拒绝进入以避免阻塞 `.join()` 死锁。
struct ComGuard(bool);

impl ComGuard {
    fn enter_mta() -> Result<Self, PdfPreviewError> {
        use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
        // SAFETY: 在当前线程初始化 COM MTA，返回 S_OK/S_FALSE 时由 Drop 配对 CoUninitialize。
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        match hr.0 {
            S_OK | S_FALSE => Ok(Self(true)),
            RPC_E_CHANGED_MODE => Err(PdfPreviewError::Unreadable),
            _ => Err(PdfPreviewError::Unreadable),
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.0 {
            use windows::Win32::System::Com::CoUninitialize;
            // SAFETY: 与成功的 CoInitializeEx 配对，且声明顺序保证所有 WinRT 对象先于本守卫释放。
            unsafe {
                CoUninitialize();
            }
        }
    }
}

fn classify(error: &windows::core::Error) -> PdfPreviewError {
    // 0x8007052B = ERROR_WRONG_PASSWORD
    if error.code().0 as u32 == 0x8007_052B {
        PdfPreviewError::Password
    } else {
        PdfPreviewError::Unreadable
    }
}

/// 打开 PDF。统一使用 `CreateRandomAccessStreamOnFile` 与扩展长路径，
/// 避免 `StorageFile::GetFileFromPathAsync` 拒绝 `\\?\` 前缀、相对路径与正斜杠路径。
/// 调用方必须已持有 `ComGuard`。
fn open_document(path: &Path) -> Result<PdfDocument, PdfPreviewError> {
    let wide = crate::platform::extended_wide_path(path);
    // SAFETY: wide 以 0 结尾，仅在本线程读取；扩展路径前缀兼容长路径、UNC 与常规绝对路径。
    let stream: IRandomAccessStream = unsafe {
        CreateRandomAccessStreamOnFile(PCWSTR(wide.as_ptr()), FileAccessMode::Read.0 as u32)
    }
    .map_err(|error| classify(&error))?;
    PdfDocument::LoadFromStreamAsync(&stream)
        .and_then(|op| op.join())
        .map_err(|error| classify(&error))
}

fn sanitize_page_size(width: f32, height: f32) -> PdfPageSize {
    if width.is_finite() && height.is_finite() && width > 0.0 && height > 0.0 {
        PdfPageSize {
            width: width.clamp(1.0, MAX_PAGE_SIDE_DIP),
            height: height.clamp(1.0, MAX_PAGE_SIDE_DIP),
        }
    } else {
        FALLBACK_PAGE
    }
}

/// 读取页数和每页尺寸；限制最大页数与逐页探测数量，单页失败或异常尺寸时用兜底值。
fn read_meta(doc: &PdfDocument, cancel: &AtomicBool) -> Result<PdfMeta, PdfPreviewError> {
    let raw_count = doc.PageCount().map_err(|error| classify(&error))? as usize;
    if raw_count == 0 {
        return Err(PdfPreviewError::Empty);
    }
    let page_count = raw_count.min(MAX_PDF_PAGES);
    let scan_count = page_count.min(MAX_META_SCAN_PAGES);
    let mut pages = Vec::with_capacity(page_count);
    for index in 0..scan_count {
        if index % 32 == 0 && cancel.load(Ordering::Relaxed) {
            return Err(PdfPreviewError::Unreadable);
        }
        let page_size = match doc.GetPage(index as u32).and_then(|page| page.Size()) {
            Ok(size) => sanitize_page_size(size.Width, size.Height),
            Err(_) => FALLBACK_PAGE,
        };
        pages.push(page_size);
    }
    let filler = pages.first().copied().unwrap_or(FALLBACK_PAGE);
    pages.resize(page_count, filler);
    Ok(PdfMeta { page_count, pages })
}

/// 打开 PDF 并读取元数据（不渲染任何页面）。
pub(super) fn open_meta(path: &Path) -> Result<PdfMeta, PdfPreviewError> {
    let _com = ComGuard::enter_mta()?;
    let doc = open_document(path)?;
    read_meta(&doc, &AtomicBool::new(false))
}

fn clamp_render_size(page_size: PdfPageSize, width: u32) -> (u32, u32) {
    let mut dest_w = f64::from(width.max(1));
    let mut dest_h = (dest_w * f64::from(page_size.height) / f64::from(page_size.width))
        .round()
        .max(1.0);
    if dest_h > f64::from(MAX_RENDER_HEIGHT) {
        let scale = f64::from(MAX_RENDER_HEIGHT) / dest_h;
        dest_w = (dest_w * scale).max(1.0);
        dest_h = f64::from(MAX_RENDER_HEIGHT);
    }
    if dest_w * dest_h > MAX_RENDER_PIXELS as f64 {
        let scale = (MAX_RENDER_PIXELS as f64 / (dest_w * dest_h)).sqrt();
        dest_w = (dest_w * scale).max(1.0);
        dest_h = (dest_h * scale).max(1.0);
    }
    (
        dest_w.round().max(1.0) as u32,
        (dest_h.round().max(1.0) as u32).clamp(1, MAX_RENDER_HEIGHT),
    )
}

fn render_page(page: &PdfPage, width: u32) -> Result<Bitmap, String> {
    let page_size = page
        .Size()
        .map(|s| sanitize_page_size(s.Width, s.Height))
        .unwrap_or(FALLBACK_PAGE);
    let (dest_w, dest_h) = clamp_render_size(page_size, width);
    let stream = InMemoryRandomAccessStream::new().map_err(|error| error.to_string())?;
    let options = PdfPageRenderOptions::new().map_err(|error| error.to_string())?;
    options
        .SetDestinationWidth(dest_w)
        .map_err(|error| error.to_string())?;
    options
        .SetDestinationHeight(dest_h)
        .map_err(|error| error.to_string())?;
    page.RenderWithOptionsToStreamAsync(&stream, &options)
        .and_then(|op| op.join())
        .map_err(|error| error.to_string())?;
    let stream_size = stream.Size().map_err(|error| error.to_string())?;
    if stream_size == 0 || stream_size > MAX_PNG_BYTES {
        return Err("PDF 页面图像过大".to_string());
    }
    let size = stream_size as u32;
    let input = stream
        .GetInputStreamAt(0)
        .map_err(|error| error.to_string())?;
    let reader = DataReader::CreateDataReader(&input).map_err(|error| error.to_string())?;
    let loaded = reader
        .LoadAsync(size)
        .map_err(|error| error.to_string())?
        .join()
        .map_err(|error| error.to_string())?;
    if loaded != size {
        return Err("PDF 页面图像读取不完整".to_string());
    }
    let mut png = vec![0u8; size as usize];
    reader
        .ReadBytes(&mut png)
        .map_err(|error| error.to_string())?;
    Bitmap::from_png(&png).map_err(|error| format!("PDF 页面图像解码失败：{error}"))
}

/// UI 向 PDF 线程发出的渲染请求。
enum PdfRequest {
    Render { page: usize, width: u32 },
}

/// PDF 线程回给 UI 的事件。
pub(super) enum PdfEvent {
    Opened(Result<PdfMeta, PdfPreviewError>),
    Rendered {
        page: usize,
        width: u32,
        result: Result<Bitmap, String>,
    },
    /// 请求的宽度已过期，后台直接跳过以释放前端 pending 槽位。
    Skipped {
        page: usize,
        width: u32,
    },
}

/// 一个打开的 PDF 会话：文档对象留在后台线程上，按请求逐页渲染。
pub(super) struct PdfSession {
    requests: Sender<PdfRequest>,
    events: Receiver<PdfEvent>,
    cancel: Arc<AtomicBool>,
    latest_width: Arc<AtomicU32>,
}

impl PdfSession {
    /// 启动后台线程打开文档并读取页尺寸；结果通过事件通道返回。
    pub(super) fn spawn(path: PathBuf, waker: Waker) -> Self {
        let (request_tx, request_rx) = mpsc::channel::<PdfRequest>();
        let (event_tx, event_rx) = mpsc::channel::<PdfEvent>();
        let cancel = Arc::new(AtomicBool::new(false));
        let latest_width = Arc::new(AtomicU32::new(0));
        let thread_cancel = cancel.clone();
        let thread_width = latest_width.clone();
        let _ = thread::Builder::new()
            .name("rutools-pdf".into())
            .spawn(move || {
                run_session(
                    path,
                    request_rx,
                    event_tx,
                    waker,
                    thread_cancel,
                    thread_width,
                )
            });
        Self {
            requests: request_tx,
            events: event_rx,
            cancel,
            latest_width,
        }
    }

    /// 告知后台线程当前最新目标宽度，用于快速跳过排队中的旧宽度请求。
    pub(super) fn set_target_width(&self, width: u32) {
        self.latest_width.store(width, Ordering::Relaxed);
    }

    /// 请求渲染某一页（宽度为像素）；结果以 `PdfEvent::Rendered` 或 `Skipped` 返回。
    pub(super) fn request(&self, page: usize, width: u32) {
        let _ = self.requests.send(PdfRequest::Render { page, width });
    }

    pub(super) fn try_recv(&self) -> Result<PdfEvent, TryRecvError> {
        self.events.try_recv()
    }
}

impl Drop for PdfSession {
    fn drop(&mut self) {
        self.cancel.store(true, Ordering::Relaxed);
    }
}

fn run_session(
    path: PathBuf,
    requests: Receiver<PdfRequest>,
    events: Sender<PdfEvent>,
    waker: Waker,
    cancel: Arc<AtomicBool>,
    latest_width: Arc<AtomicU32>,
) {
    let Ok(_com) = ComGuard::enter_mta() else {
        let _ = events.send(PdfEvent::Opened(Err(PdfPreviewError::Unreadable)));
        waker.wake();
        return;
    };
    let opened =
        open_document(&path).and_then(|doc| read_meta(&doc, &cancel).map(|meta| (doc, meta)));
    match opened {
        Ok((doc, meta)) => {
            if cancel.load(Ordering::Relaxed) {
                return;
            }
            if events.send(PdfEvent::Opened(Ok(meta))).is_err() {
                return;
            }
            waker.wake();
            while let Ok(PdfRequest::Render { page, width }) = requests.recv() {
                if cancel.load(Ordering::Relaxed) {
                    break;
                }
                let latest = latest_width.load(Ordering::Relaxed);
                if latest != 0 && width != latest {
                    if events.send(PdfEvent::Skipped { page, width }).is_err() {
                        break;
                    }
                    waker.wake();
                    continue;
                }
                let result = u32::try_from(page)
                    .map_err(|_| format!("页码超出范围：{}", page + 1))
                    .and_then(|index| {
                        doc.GetPage(index)
                            .map_err(|error| format!("无法读取第 {} 页：{error}", page + 1))
                    })
                    .and_then(|page| render_page(&page, width));
                if events
                    .send(PdfEvent::Rendered {
                        page,
                        width,
                        result,
                    })
                    .is_err()
                {
                    break;
                }
                waker.wake();
            }
        }
        Err(error) => {
            if !cancel.load(Ordering::Relaxed) {
                let _ = events.send(PdfEvent::Opened(Err(error)));
                waker.wake();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{Duration, Instant};

    /// 写一个 `pages` 页的极简 PDF，每页 MediaBox 为 `width × height` 点，内容是一个蓝色矩形。
    pub(super) fn write_pdf(path: &Path, pages: usize, width: u32, height: u32) {
        let content = b"0 0 1 rg 20 20 160 60 re f";
        let mut objects: Vec<String> = Vec::new();
        // 1: catalog, 2: pages, 3..3+pages: page objects, then content stream
        let kids: Vec<String> = (0..pages).map(|i| format!("{} 0 R", 3 + i)).collect();
        objects.push("<< /Type /Catalog /Pages 2 0 R >>".to_string());
        objects.push(format!(
            "<< /Type /Pages /Kids [{}] /Count {pages} >>",
            kids.join(" ")
        ));
        let content_id = 3 + pages;
        for _ in 0..pages {
            objects.push(format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {width} {height}] /Contents {content_id} 0 R >>"
            ));
        }
        objects.push(format!(
            "<< /Length {} >>\nstream\n{}\nendstream",
            content.len(),
            std::str::from_utf8(content).unwrap()
        ));
        let mut out = b"%PDF-1.4\n".to_vec();
        let mut offsets = Vec::new();
        for (index, object) in objects.iter().enumerate() {
            offsets.push(out.len());
            out.extend_from_slice(format!("{} 0 obj\n{}\nendobj\n", index + 1, object).as_bytes());
        }
        let xref = out.len();
        out.extend_from_slice(
            format!("xref\n0 {}\n0000000000 65535 f \n", objects.len() + 1).as_bytes(),
        );
        for offset in offsets {
            out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
        }
        out.extend_from_slice(
            format!(
                "trailer\n<< /Size {} /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n",
                objects.len() + 1
            )
            .as_bytes(),
        );
        std::fs::write(path, out).unwrap();
    }

    fn wait_opened(session: &PdfSession) -> Result<PdfMeta, PdfPreviewError> {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match session.try_recv() {
                Ok(PdfEvent::Opened(result)) => return result,
                Ok(_) => {}
                Err(TryRecvError::Empty) => {
                    assert!(Instant::now() < deadline, "等待 PDF 打开超时");
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(TryRecvError::Disconnected) => panic!("PDF 线程提前退出"),
            }
        }
    }

    fn wait_rendered(session: &PdfSession) -> (usize, u32, Result<Bitmap, String>) {
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match session.try_recv() {
                Ok(PdfEvent::Rendered {
                    page,
                    width,
                    result,
                }) => return (page, width, result),
                Ok(_) => {}
                Err(TryRecvError::Empty) => {
                    assert!(Instant::now() < deadline, "等待 PDF 页面渲染超时");
                    std::thread::sleep(Duration::from_millis(5));
                }
                Err(TryRecvError::Disconnected) => panic!("PDF 线程提前退出"),
            }
        }
    }

    #[test]
    fn reads_page_sizes_without_rendering() {
        let dir = std::env::temp_dir().join(format!("rt-pdf-meta-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("page.pdf");
        write_pdf(&path, 1, 200, 100);
        let meta = open_meta(&path).unwrap();
        assert_eq!(meta.page_count, 1);
        assert_eq!(meta.pages.len(), 1);
        let ratio = meta.pages[0].width / meta.pages[0].height;
        assert!(
            (ratio - 2.0).abs() < 0.01,
            "应保留 2:1 页面比例，实际 {ratio}"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn session_renders_requested_page_on_demand() {
        let dir = std::env::temp_dir().join(format!("rt-pdf-session-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("pages.pdf");
        write_pdf(&path, 3, 200, 100);
        let session = PdfSession::spawn(path.clone(), Waker::new(|| {}));
        let meta = wait_opened(&session).unwrap();
        assert_eq!(meta.page_count, 3);
        session.request(1, 400);
        let (page, width, result) = wait_rendered(&session);
        assert_eq!(page, 1);
        assert_eq!(width, 400);
        let bitmap = result.unwrap();
        let (w, h) = bitmap.size();
        assert_eq!(w, 400);
        assert!(
            (h as i32 - 200).abs() <= 1,
            "页面高度应按 2:1 比例，实际 {h}"
        );
        drop(session);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn broken_pdf_is_unreadable() {
        let dir = std::env::temp_dir().join(format!("rt-pdf-bad-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("bad.pdf");
        std::fs::write(&path, b"%PDF-1.4 broken").unwrap();
        assert!(matches!(open_meta(&path), Err(PdfPreviewError::Unreadable)));
        let session = PdfSession::spawn(path, Waker::new(|| {}));
        assert!(matches!(
            wait_opened(&session),
            Err(PdfPreviewError::Unreadable)
        ));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn long_paths_open_through_a_stream() {
        let dir = std::env::temp_dir().join(format!("rt-pdf-long-{}", std::process::id()));
        let mut dir = dir;
        while dir.to_string_lossy().len() < 270 {
            dir = dir.join("long-folder-name-for-pdf-preview");
        }
        let long_dir = format!("\\\\?\\{}", dir.display());
        let _ = std::fs::create_dir_all(&long_dir);
        let long_path = dir.join("a.pdf");
        let write_path = format!("\\\\?\\{}", long_path.display());
        // 用带前缀的路径写文件，再把不带前缀的长路径交给预览。
        {
            let tmp = std::path::PathBuf::from(&write_path);
            // 复用 write_pdf 的内容构造，但写到长路径
            let content = b"0 0 1 rg 20 20 160 60 re f";
            let objects = [
                "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
                "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents 4 0 R >>"
                    .to_string(),
                format!(
                    "<< /Length {} >>\nstream\n{}\nendstream",
                    content.len(),
                    std::str::from_utf8(content).unwrap()
                ),
            ];
            let mut out = b"%PDF-1.4\n".to_vec();
            let mut offsets = Vec::new();
            for (index, object) in objects.iter().enumerate() {
                offsets.push(out.len());
                out.extend_from_slice(
                    format!("{} 0 obj\n{}\nendobj\n", index + 1, object).as_bytes(),
                );
            }
            let xref = out.len();
            out.extend_from_slice(b"xref\n0 5\n0000000000 65535 f \n");
            for offset in offsets {
                out.extend_from_slice(format!("{offset:010} 00000 n \n").as_bytes());
            }
            out.extend_from_slice(
                format!("trailer\n<< /Size 5 /Root 1 0 R >>\nstartxref\n{xref}\n%%EOF\n")
                    .as_bytes(),
            );
            std::fs::write(&tmp, out).unwrap();
        }
        let meta = open_meta(&long_path).unwrap();
        assert_eq!(meta.page_count, 1);
        let _ = std::fs::remove_dir_all(&long_dir);
    }

    #[test]
    fn narrow_tall_page_clamps_render_height() {
        let dir = std::env::temp_dir().join(format!("rt-pdf-tall-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("tall.pdf");
        write_pdf(&path, 1, 10, 20_000);
        let session = PdfSession::spawn(path, Waker::new(|| {}));
        let _ = wait_opened(&session).unwrap();
        session.request(0, 640);
        let (page, _, result) = wait_rendered(&session);
        assert_eq!(page, 0);
        let bitmap = result.unwrap();
        let (_, h) = bitmap.size();
        assert!(h <= MAX_RENDER_HEIGHT, "渲染高度应受上限限制，实际 {h}");
        drop(session);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn extended_prefix_and_slash_paths_open_normally() {
        let dir = std::env::temp_dir().join(format!("rt-pdf-paths-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("sample.pdf");
        write_pdf(&path, 1, 200, 100);
        let abs = std::path::absolute(&path).unwrap();
        let prefixed = PathBuf::from(format!(r"\\?\{}", abs.display()));
        assert_eq!(open_meta(&prefixed).unwrap().page_count, 1);
        let slashed = PathBuf::from(abs.to_string_lossy().replace('\\', "/"));
        assert_eq!(open_meta(&slashed).unwrap().page_count, 1);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
