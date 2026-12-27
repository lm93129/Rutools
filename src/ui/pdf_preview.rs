//! PDF 页面预览：用 Windows 自带的 PDF 引擎（Windows.Data.Pdf，Windows 10/11 自带，
//! 无需额外软件）把前几页渲染成位图，交给预览弹窗显示。
//!
//! WinRT 的 .join() 会阻塞线程，因此只在预览 worker 线程上调用，绝不能在 UI 线程执行。

use std::path::Path;

use cpui::Bitmap;
use windows::Data::Pdf::{PdfDocument, PdfPageRenderOptions};
use windows::Storage::StorageFile;
use windows::Storage::Streams::{DataReader, InMemoryRandomAccessStream};
use windows::core::HSTRING;

/// 预览弹窗里最多渲染的页数，避免大 PDF 一次占用过多内存。
pub(super) const MAX_PAGES: usize = 12;
/// 页面渲染宽度（像素）。预览面板的内容宽度接近它，因此显示时基本按 1:1 绘制。
const PAGE_RENDER_WIDTH: u32 = 720;

pub struct PdfPageImage {
    pub index: u32,
    pub bitmap: Bitmap,
}

pub(super) struct PdfPreview {
    pub pages: Vec<PdfPageImage>,
    pub page_count: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum PdfPreviewError {
    Password,
    Unreadable,
    Empty,
    RenderFailed,
}

impl PdfPreviewError {
    pub(super) fn message(self) -> &'static str {
        match self {
            PdfPreviewError::Password => {
                "这个 PDF 使用密码保护，暂不支持预览；按 Enter 用默认应用打开。"
            }
            PdfPreviewError::Unreadable => {
                "无法打开这个 PDF（文件可能已损坏）；按 Enter 用默认应用打开。"
            }
            PdfPreviewError::Empty => "这个 PDF 没有页面。",
            PdfPreviewError::RenderFailed => "PDF 页面渲染失败；按 Enter 用默认应用打开。",
        }
    }
}

/// WinRT 需要调用线程进入 COM apartment；预览 worker 线程可能还没有。
fn ensure_apartment() {
    use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx};
    // SAFETY: 仅在当前预览 worker 线程初始化 COM MTA，S_FALSE / RPC_E_CHANGED_MODE 均安全忽略。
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

fn open_document(path: &Path) -> Result<PdfDocument, PdfPreviewError> {
    ensure_apartment();
    let file = StorageFile::GetFileFromPathAsync(&HSTRING::from(path.as_os_str()))
        .and_then(|op| op.join())
        .map_err(|error| classify(&error))?;
    match PdfDocument::LoadFromFileAsync(&file) {
        Ok(op) => op.join().map_err(|error| classify(&error)),
        Err(error) => Err(classify(&error)),
    }
}

fn render_page(page: &windows::Data::Pdf::PdfPage, width: u32) -> Result<Bitmap, String> {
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

/// 打开 PDF 并渲染前 MAX_PAGES 页。零页 / 密码 / 损坏分别给出明确的错误。
pub(super) fn render(path: &Path) -> Result<PdfPreview, PdfPreviewError> {
    let doc = open_document(path)?;
    let page_count = doc.PageCount().map_err(|error| classify(&error))? as usize;
    if page_count == 0 {
        return Err(PdfPreviewError::Empty);
    }
    let mut pages = Vec::new();
    for index in 0..page_count.min(MAX_PAGES) {
        let Ok(page) = doc.GetPage(index as u32) else {
            continue;
        };
        if let Ok(bitmap) = render_page(&page, PAGE_RENDER_WIDTH) {
            pages.push(PdfPageImage {
                index: index as u32,
                bitmap,
            });
        }
    }
    if pages.is_empty() {
        return Err(PdfPreviewError::RenderFailed);
    }
    Ok(PdfPreview { pages, page_count })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tiny_pdf(path: &Path) {
        let content = b"0 0 1 rg 20 20 160 60 re f";
        let objects = [
            "<< /Type /Catalog /Pages 2 0 R >>".to_string(),
            "<< /Type /Pages /Kids [3 0 R] /Count 1 >>".to_string(),
            "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 200 100] /Contents 4 0 R >>".to_string(),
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

    #[test]
    fn renders_pdf_page_with_windows_engine() {
        let dir = std::env::temp_dir().join(format!("rt-pdf-page-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("page.pdf");
        tiny_pdf(&path);
        let preview = render(&path).unwrap();
        assert_eq!(preview.page_count, 1);
        assert_eq!(preview.pages.len(), 1);
        assert_eq!(preview.pages[0].index, 0);
        let (width, height) = preview.pages[0].bitmap.size();
        assert_eq!(width, PAGE_RENDER_WIDTH);
        assert_eq!(height, PAGE_RENDER_WIDTH / 2);
        let white =
            Bitmap::from_rgba(width, height, vec![255u8; (width * height * 4) as usize]).unwrap();
        assert_ne!(preview.pages[0].bitmap, white, "页面应画出蓝色矩形");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn broken_pdf_is_unreadable() {
        let dir = std::env::temp_dir().join(format!("rt-pdf-bad-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("bad.pdf");
        std::fs::write(&path, b"%PDF-1.4 broken").unwrap();
        assert!(matches!(render(&path), Err(PdfPreviewError::Unreadable)));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
