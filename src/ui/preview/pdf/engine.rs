//! PDF 页面预览：用 Windows 自带的 PDF 引擎（Windows.Data.Pdf，Windows 10/11 自带，
//! 无需额外软件）按需渲染。
//!
//! 打开时只读取页数和每页尺寸；预览弹窗按真实宽高比占位，滚动到视口附近的页才在
//! 独立 PDF 线程上渲染成位图（参考 rustyfiles DirectLook 的懒渲染思路）。
//!
//! WinRT 的 .join() 会阻塞线程，因此所有调用都在 PDF worker 线程上执行，绝不能在 UI 线程执行。

use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender, TryRecvError};
use std::thread;

use cpui::{Bitmap, Waker};
use windows::Data::Pdf::{PdfDocument, PdfPage, PdfPageRenderOptions};
use windows::Storage::FileAccessMode;
use windows::Storage::StorageFile;
use windows::Storage::Streams::{DataReader, IRandomAccessStream, InMemoryRandomAccessStream};
use windows::Win32::System::WinRT::CreateRandomAccessStreamOnFile;
use windows::core::{HSTRING, PCWSTR};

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

/// WinRT 需要调用线程进入 COM apartment；PDF 线程可能还没有。
fn ensure_apartment() {
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
    // SAFETY: 仅在当前 PDF worker 线程初始化 COM MTA，S_FALSE / RPC_E_CHANGED_MODE 均安全忽略。
    let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
}

fn classify(error: &windows::core::Error) -> PdfPreviewError {
    // 0x8007052B = ERROR_WRONG_PASSWORD
    if error.code().0 as u32 == 0x8007_052B {
        PdfPreviewError::Password
    } else {
        PdfPreviewError::Unreadable
    }
}

/// 转成以 0 结尾的 UTF-16 路径；超过 MAX_PATH 时补 `\\?\` 前缀（用于流式打开）。
fn wide_path(path: &Path) -> Vec<u16> {
    let mut wide: Vec<u16> = path.as_os_str().encode_wide().collect();
    if wide.len() >= 260
        && !wide.starts_with(&[b'\\' as u16, b'\\' as u16, b'?' as u16, b'\\' as u16])
        && let Ok(absolute) = std::path::absolute(path)
    {
        let mut prefixed: Vec<u16> = "\\\\?\\".encode_utf16().collect();
        prefixed.extend(absolute.as_os_str().encode_wide());
        wide = prefixed;
    }
    wide.push(0);
    wide
}

/// 打开 PDF。路径达到 MAX_PATH 时 `StorageFile` 会拒绝，改为把文件流交给引擎。
fn open_document(path: &Path) -> Result<PdfDocument, PdfPreviewError> {
    ensure_apartment();
    let opened = if path.as_os_str().encode_wide().count() >= 260 {
        let wide = wide_path(path);
        // SAFETY: wide 以 0 结尾，仅在本线程读取；`\\?\` 前缀允许超过 MAX_PATH 的路径。
        let stream: IRandomAccessStream = unsafe {
            CreateRandomAccessStreamOnFile(PCWSTR(wide.as_ptr()), FileAccessMode::Read.0 as u32)
        }
        .map_err(|error| classify(&error))?;
        PdfDocument::LoadFromStreamAsync(&stream)
    } else {
        let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str()))
            .and_then(|op| op.join())
            .map_err(|error| classify(&error))?;
        PdfDocument::LoadFromFileAsync(&file)
    };
    opened
        .and_then(|op| op.join())
        .map_err(|error| classify(&error))
}

/// 读取页数和每页尺寸；单页尺寸失败时用 A4 兜底，避免整份文档打不开。
fn read_meta(doc: &PdfDocument) -> Result<PdfMeta, PdfPreviewError> {
    let page_count = doc.PageCount().map_err(|error| classify(&error))? as usize;
    if page_count == 0 {
        return Err(PdfPreviewError::Empty);
    }
    let mut pages = Vec::with_capacity(page_count);
    for index in 0..page_count {
        let (width, height) = match doc.GetPage(index as u32).and_then(|page| page.Size()) {
            Ok(size) => (size.Width, size.Height),
            Err(_) => (FALLBACK_PAGE.width, FALLBACK_PAGE.height),
        };
        pages.push(PdfPageSize {
            width: width.max(1.0),
            height: height.max(1.0),
        });
    }
    Ok(PdfMeta { page_count, pages })
}

/// 打开 PDF 并读取元数据（不渲染任何页面）。
pub(super) fn open_meta(path: &Path) -> Result<PdfMeta, PdfPreviewError> {
    let doc = open_document(path)?;
    read_meta(&doc)
}

fn render_page(page: &PdfPage, width: u32) -> Result<Bitmap, String> {
    let stream = InMemoryRandomAccessStream::new().map_err(|error| error.to_string())?;
    let options = PdfPageRenderOptions::new().map_err(|error| error.to_string())?;
    options
        .SetDestinationWidth(width)
        .map_err(|error| error.to_string())?;
    page.RenderWithOptionsToStreamAsync(&stream, &options)
        .and_then(|op| op.join())
        .map_err(|error| error.to_string())?;
    let size = u32::try_from(stream.Size().map_err(|error| error.to_string())?)
        .map_err(|_| "PDF 页面图像过大".to_string())?;
    let input = stream
        .GetInputStreamAt(0)
        .map_err(|error| error.to_string())?;
    let reader = DataReader::CreateDataReader(&input).map_err(|error| error.to_string())?;
    reader
        .LoadAsync(size)
        .map_err(|error| error.to_string())?
        .join()
        .map_err(|error| error.to_string())?;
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
}

/// 一个打开的 PDF 会话：文档对象留在后台线程上，按请求逐页渲染。
pub(super) struct PdfSession {
    requests: Sender<PdfRequest>,
    events: Receiver<PdfEvent>,
}

impl PdfSession {
    /// 启动后台线程打开文档并读取页尺寸；结果通过事件通道返回。
    pub(super) fn spawn(path: PathBuf, waker: Waker) -> Self {
        let (request_tx, request_rx) = mpsc::channel::<PdfRequest>();
        let (event_tx, event_rx) = mpsc::channel::<PdfEvent>();
        let _ = thread::Builder::new()
            .name("rutools-pdf".into())
            .spawn(move || run_session(path, request_rx, event_tx, waker));
        Self {
            requests: request_tx,
            events: event_rx,
        }
    }

    /// 请求渲染某一页（宽度为像素）；结果以 `PdfEvent::Rendered` 返回。
    pub(super) fn request(&self, page: usize, width: u32) {
        let _ = self.requests.send(PdfRequest::Render { page, width });
    }

    pub(super) fn try_recv(&self) -> Result<PdfEvent, TryRecvError> {
        self.events.try_recv()
    }
}

fn run_session(
    path: PathBuf,
    requests: Receiver<PdfRequest>,
    events: Sender<PdfEvent>,
    waker: Waker,
) {
    let opened = open_document(&path).and_then(|doc| read_meta(&doc).map(|meta| (doc, meta)));
    match opened {
        Ok((doc, meta)) => {
            if events.send(PdfEvent::Opened(Ok(meta))).is_err() {
                return;
            }
            waker.wake();
            while let Ok(PdfRequest::Render { page, width }) = requests.recv() {
                let result = doc
                    .GetPage(page as u32)
                    .map_err(|error| format!("无法读取第 {} 页：{error}", page + 1))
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
            let _ = events.send(PdfEvent::Opened(Err(error)));
            waker.wake();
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
}
