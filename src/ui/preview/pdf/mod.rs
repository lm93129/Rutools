//! PDF 预览：按真实页尺寸占位，滚动到可见页才懒渲染并缓存位图。
//!
//! `engine.rs` 封装 Windows.Data.Pdf（打开文档、读页尺寸、按请求渲染单页）；
//! 本模块负责界面侧缓存、请求调度、淘汰策略与虚拟列表绘制。

mod engine;

use std::path::{Path, PathBuf};

use cpui::{Bitmap, Ui, Waker};

use super::state::PreviewBody;
use crate::theme::{Tokens, font_px};
pub(crate) use engine::PdfPageSize;
use engine::{PdfMeta, PdfPreviewError};

/// PDF 会话回给预览状态机的事件种类。
pub(super) enum PdfEventKind {
    Opened(Result<PdfMeta, PdfPreviewError>),
    /// 某页渲染完成（成功写入缓存或记录失败），界面需要重绘。
    Rendered,
    /// 后台 PDF 线程退出，在途页面已标记失败。
    Disconnected,
}

/// 文件名是否以 .pdf 结尾。
pub(super) fn is_pdf(name: &str) -> bool {
    super::extension_lower(name) == "pdf"
}

pub(super) fn is_pdf_path(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("pdf"))
}

pub(super) fn load(path: &Path) -> PreviewBody {
    match engine::open_meta(path) {
        Ok(meta) => PreviewBody::Pdf {
            pages: meta.pages,
            page_count: meta.page_count,
        },
        Err(error) => PreviewBody::Message(error.message().to_string()),
    }
}

/// PDF 预览最多同时缓存的页面位图数量（最近/可见的页优先保留）。
const PDF_CACHE_MAX_PAGES: usize = 8;
/// PDF 预览位图缓存的总字节上限；超过后优先淘汰视口外的页。
const PDF_CACHE_MAX_BYTES: usize = 64 * 1024 * 1024;
/// 在途的 PDF 页面渲染请求上限，避免快速滚动时堆积大量过期渲染。
const PDF_MAX_PENDING: usize = 3;
/// 每页块内页码标签行高、标签与页面间距、页块间距（逻辑像素）。固定行高保证虚拟列表测高稳定。
const PDF_LABEL_H: f32 = 16.0;
const PDF_LABEL_GAP: f32 = 4.0;
const PDF_GAP: f32 = 10.0;

struct PdfCachedPage {
    page: usize,
    width: u32,
    bitmap: Bitmap,
    bytes: usize,
    used: u64,
}

/// PDF 预览的界面侧状态：后台会话、位图缓存、在途请求和失败页。
pub(super) struct PdfRuntime {
    session: Option<engine::PdfSession>,
    cache: Vec<PdfCachedPage>,
    pending: Vec<(usize, u32)>,
    failures: Vec<(usize, u32, String)>,
    clock: u64,
    width: Option<u32>,
    /// 最近一帧的预取范围（含可见页上下各一页），用于淘汰视口外的缓存。
    range: Option<(usize, usize)>,
    /// 最近一次布局的顶部页索引，用于状态栏显示“第 x / N 页”。
    top_page: usize,
    /// 后台 PDF 会话线程是否已异常退出。
    disconnected: bool,
}

impl PdfRuntime {
    pub(super) fn new() -> Self {
        Self {
            session: None,
            cache: Vec::new(),
            pending: Vec::new(),
            failures: Vec::new(),
            clock: 0,
            width: None,
            range: None,
            top_page: 0,
            disconnected: false,
        }
    }

    pub(super) fn reset(&mut self) {
        *self = Self::new();
    }

    /// 为新的 PDF 目标启动后台会话；旧会话随发送端一起释放，线程会在当前页结束后退出。
    pub(super) fn start(&mut self, path: PathBuf, waker: Waker) {
        self.reset();
        self.session = Some(engine::PdfSession::spawn(path, waker));
    }

    /// 取出 PDF 会话的一条事件；页面渲染结果在这里直接写入缓存或失败表。
    pub(super) fn poll(&mut self) -> Option<PdfEventKind> {
        let next = self.session.as_ref()?.try_recv();
        match next {
            Ok(engine::PdfEvent::Opened(result)) => Some(PdfEventKind::Opened(result)),
            Ok(engine::PdfEvent::Rendered {
                page,
                width,
                result,
            }) => {
                self.pending.retain(|&(p, w)| !(p == page && w == width));
                match result {
                    Ok(bitmap) => self.store(page, width, bitmap),
                    Err(message) => self.fail(page, width, message),
                }
                Some(PdfEventKind::Rendered)
            }
            Ok(engine::PdfEvent::Skipped { page, width }) => {
                self.pending.retain(|&(p, w)| !(p == page && w == width));
                Some(PdfEventKind::Rendered)
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => None,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.session = None;
                self.disconnected = true;
                let pending = std::mem::take(&mut self.pending);
                for (page, width) in pending {
                    self.fail(page, width, "PDF 预览线程不可用".to_string());
                }
                Some(PdfEventKind::Disconnected)
            }
        }
    }

    /// 取一页当前宽度的位图并刷新其最近使用时间（Bitmap 克隆只增加引用计数）。
    fn bitmap(&mut self, page: usize, width: u32) -> Option<Bitmap> {
        let entry = self
            .cache
            .iter_mut()
            .find(|entry| entry.page == page && entry.width == width)?;
        self.clock = self.clock.wrapping_add(1);
        entry.used = self.clock;
        Some(entry.bitmap.clone())
    }

    fn failed(&self, page: usize, width: u32) -> bool {
        self.failures
            .iter()
            .any(|(p, w, _)| *p == page && *w == width)
    }

    fn store(&mut self, page: usize, width: u32, bitmap: Bitmap) {
        let (w, h) = bitmap.size();
        let bytes = (w as usize).saturating_mul(h as usize).saturating_mul(4);
        self.clock = self.clock.wrapping_add(1);
        let used = self.clock;
        self.cache
            .retain(|entry| !(entry.page == page && entry.width == width));
        self.cache.push(PdfCachedPage {
            page,
            width,
            bitmap,
            bytes,
            used,
        });
        self.failures
            .retain(|(p, w, _)| !(*p == page && *w == width));
        self.evict(Some((page, width)));
    }

    fn fail(&mut self, page: usize, width: u32, message: String) {
        self.failures
            .retain(|(p, w, _)| !(*p == page && *w == width));
        self.failures.push((page, width, message));
    }

    /// 把缓存限制在页数与字节预算内：先淘汰旧宽度的图，再优先淘汰视口外最久未用的页；
    /// 避免淘汰当前视口内条目导致 `store -> evict -> 重绘 -> sync` 的无限重渲染死循环。
    fn evict(&mut self, keep: Option<(usize, u32)>) {
        if let Some(width) = self.width {
            self.cache.retain(|entry| entry.width == width);
        }
        let wanted = self.range;
        let hard_bytes = PDF_CACHE_MAX_BYTES.saturating_mul(2);
        loop {
            let total_bytes: usize = self.cache.iter().map(|entry| entry.bytes).sum();
            let over_soft =
                self.cache.len() > PDF_CACHE_MAX_PAGES || total_bytes > PDF_CACHE_MAX_BYTES;
            if !over_soft {
                break;
            }
            let outside_victim = self
                .cache
                .iter()
                .enumerate()
                .filter(|(_, entry)| {
                    !wanted.is_some_and(|(a, b)| entry.page >= a && entry.page <= b)
                })
                .min_by_key(|(_, entry)| entry.used)
                .map(|(idx, _)| idx);
            if let Some(victim) = outside_victim {
                self.cache.remove(victim);
                continue;
            }
            if total_bytes > hard_bytes
                && self.cache.len() > 1
                && let Some((victim, _)) = self
                    .cache
                    .iter()
                    .enumerate()
                    .filter(|(_, entry)| keep != Some((entry.page, entry.width)))
                    .min_by_key(|(_, entry)| entry.used)
            {
                self.cache.remove(victim);
                continue;
            }
            break;
        }
    }

    /// 根据本帧虚拟列表实际构建的页索引，请求缺失页面并淘汰远离视口的缓存。
    fn sync(&mut self, built: &[usize], page_count: usize, width: u32, top_page: usize) {
        self.top_page = top_page.min(page_count.saturating_sub(1));
        self.width = Some(width);
        self.failures.retain(|(_, w, _)| *w == width);
        if page_count == 0 {
            self.range = None;
            return;
        }
        // 告知后台最新目标宽度以快速跳过过期请求，同时保留在途 pending 计数以维持背压。
        if let Some(session) = &self.session {
            session.set_target_width(width);
        }
        // 虚拟列表只构建可见行（另带少量余量）；上下各多预取一页，但总范围不超过缓存页上限。
        let (first, last) = match (built.iter().min().copied(), built.iter().max().copied()) {
            (Some(bmin), Some(bmax)) => {
                let bmax = bmax.min(page_count - 1);
                let bmin = bmin.min(bmax);
                if bmax - bmin + 1 >= PDF_CACHE_MAX_PAGES {
                    let mid = (bmin + bmax) / 2;
                    let half = PDF_CACHE_MAX_PAGES / 2;
                    let start = mid
                        .saturating_sub(half)
                        .min(page_count.saturating_sub(PDF_CACHE_MAX_PAGES));
                    let end = (start + PDF_CACHE_MAX_PAGES - 1).min(page_count - 1);
                    (start, end)
                } else {
                    let expanded = (bmin.saturating_sub(1), (bmax + 1).min(page_count - 1));
                    if expanded.1 - expanded.0 < PDF_CACHE_MAX_PAGES {
                        expanded
                    } else {
                        (bmin, bmax)
                    }
                }
            }
            _ => (0, (page_count - 1).min(1)),
        };
        self.range = Some((first, last));
        self.evict(None);
        let Some(session) = &self.session else {
            return;
        };
        let center = (first + last) as f32 / 2.0;
        let mut missing: Vec<usize> = (first..=last)
            .filter(|&page| {
                !self
                    .cache
                    .iter()
                    .any(|entry| entry.page == page && entry.width == width)
                    && !self.pending.contains(&(page, width))
                    && !self.failed(page, width)
            })
            .collect();
        missing.sort_by_key(|&page| ((page as f32 - center).abs() * 1000.0) as i64);
        for page in missing {
            if self.pending.len() >= PDF_MAX_PENDING {
                break;
            }
            session.request(page, width);
            self.pending.push((page, width));
        }
    }
}

/// 预览位图的渲染宽度：页面显示宽度 × 显示缩放，按 160 px 分档并限制在 320–1280 px。
/// 分档避免窗口宽度微调时每个像素都触发整页重渲染。
fn pdf_render_width(page_w: f32, scale: f32) -> u32 {
    const BUCKET: f32 = 160.0;
    const MIN_WIDTH: u32 = 320;
    const MAX_WIDTH: u32 = 1280;
    let physical = page_w.max(1.0) * scale.max(1.0);
    let stepped = (physical / BUCKET).ceil() * BUCKET;
    (stepped as u32).clamp(MIN_WIDTH, MAX_WIDTH)
}

/// 绘制 PDF 预览：虚拟列表只构建可见页，按真实宽高比占位；未渲染的页显示占位框，
/// 绘制后把本帧可见页交给 `PdfRuntime::sync` 请求缺失位图并淘汰远离视口的缓存。
pub(super) fn render(
    ui: &mut Ui<'_>,
    pdf: &mut PdfRuntime,
    title: &str,
    sizes: &[PdfPageSize],
    page_count: usize,
    panel_w: f32,
    t: &Tokens,
) {
    let page_w = (panel_w - 70.0).max(220.0);
    let render_width = pdf_render_width(page_w, ui.scale_factor());
    // 列表尚未测量各行时的高度估计（按 A4 纵向 + 页码行/间距），进入视口后会按实际高度修正。
    let estimate = page_w * 1.414 + PDF_LABEL_H + PDF_LABEL_GAP + PDF_GAP;
    let mut built: Vec<usize> = Vec::new();
    let top_page = pdf.top_page;
    ui.column()
        .w_fill()
        .h_fill()
        .p(10.0)
        .bg(t.hover)
        .border(1.0, t.line)
        .rounded(t.radius_sm)
        .gap(6.0)
        .children(|ui| {
            // 固定在顶部的状态栏：总页数与当前页（当前页取自上一帧列表布局）。
            ui.row()
                .w_fill()
                .h(PDF_LABEL_H)
                .items_center()
                .gap(8.0)
                .children(|ui| {
                    ui.text(format!("共 {page_count} 页"))
                        .text_size(font_px(8.5))
                        .text_color(t.muted)
                        .truncate();
                    if page_count > 1 {
                        ui.text(format!(
                            "第 {} / {page_count} 页",
                            top_page.min(page_count - 1) + 1
                        ))
                        .text_size(font_px(8.5))
                        .text_color(t.muted)
                        .truncate();
                    }
                });
            let list = ui
                .list(sizes.len())
                .estimated_row_height(estimate)
                .fill()
                .show(|ui, index| {
                    built.push(index);
                    let size = sizes[index];
                    let page_h =
                        (page_w * size.height / size.width.max(1.0)).clamp(1.0, page_w * 8.0);
                    let bitmap = pdf.bitmap(index, render_width);
                    let failed =
                        bitmap.is_none() && (pdf.failed(index, render_width) || pdf.disconnected);
                    ui.column()
                        .w_fill()
                        .items_center()
                        .gap(PDF_LABEL_GAP)
                        .pb(PDF_GAP)
                        .children(|ui| {
                            ui.row()
                                .w_fill()
                                .h(PDF_LABEL_H)
                                .items_center()
                                .children(|ui| {
                                    ui.text(format!("第 {} 页", index + 1))
                                        .text_size(font_px(8.5))
                                        .text_color(t.muted)
                                        .truncate();
                                });
                            if let Some(bitmap) = bitmap {
                                ui.image(&bitmap).size(page_w, page_h).alt(title);
                            } else {
                                ui.column()
                                    .w(page_w)
                                    .h(page_h)
                                    .justify_center()
                                    .items_center()
                                    .bg(t.card)
                                    .border(1.0, t.line)
                                    .rounded(t.radius_sm)
                                    .children(|ui| {
                                        ui.text(if failed {
                                            "这一页渲染失败"
                                        } else {
                                            "正在渲染…"
                                        })
                                        .text_size(font_px(9.0))
                                        .text_color(t.muted);
                                    });
                            }
                        });
                });
            let top_page = ui.top_row(&list).0.min(sizes.len().saturating_sub(1));
            if top_page != pdf.top_page {
                // 顶部页码在列表绘制前已画完，换页后补一帧让状态栏与滚动位置同步。
                ui.request_repaint();
            }
            pdf.sync(&built, sizes.len(), render_width, top_page);
        });
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use cpui::{Context, Offscreen, Waker};

    use super::*;
    use crate::theme::DEFAULT_THEME;
    use crate::ui::preview::state::PreviewBody;
    use crate::ui::preview::test_util::{PreviewDialogHarness, sample_file_hit};

    /// 写一个 `pages` 页的极简 PDF（每页 MediaBox 为 `width × height` 点，内容是一个蓝色矩形）。
    fn write_pdf_pages(path: &Path, pages: usize, width: u32, height: u32) {
        let content = b"0 0 1 rg 20 20 160 60 re f";
        let mut objects: Vec<String> = Vec::new();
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

    #[test]
    fn pdf_file_preview_exposes_page_sizes_without_rendering() {
        let dir = std::env::temp_dir().join(format!("rt-preview-pdf-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("hello.pdf");
        write_pdf_pages(&path, 1, 300, 200);
        let state = crate::ui::preview::state::load(&path);
        assert_eq!(state.title, "hello.pdf");
        match state.body {
            PreviewBody::Pdf { pages, page_count } => {
                assert_eq!(page_count, 1);
                assert_eq!(pages.len(), 1);
                assert!(pages[0].width > 0.0 && pages[0].height > 0.0);
                let ratio = pages[0].width / pages[0].height;
                assert!(
                    (ratio - 1.5).abs() < 0.01,
                    "应保留 3:2 页面比例，实际 {ratio}"
                );
            }
            _ => panic!("应为 PDF 页面预览"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pdf_render_width_buckets_and_clamps() {
        assert_eq!(pdf_render_width(690.0, 1.0), 800);
        assert_eq!(pdf_render_width(690.0, 1.5), 1120);
        assert_eq!(pdf_render_width(690.0, 2.0), 1280);
        assert_eq!(pdf_render_width(10.0, 1.0), 320);
        assert_eq!(pdf_render_width(3000.0, 1.0), 1280);
    }

    fn pump_pdf_events(runtime: &mut PdfRuntime, want: &[usize], deadline: Instant) {
        while !want
            .iter()
            .all(|&page| runtime.cache.iter().any(|entry| entry.page == page))
        {
            assert!(Instant::now() < deadline, "等待 PDF 页面 {want:?} 渲染超时");
            if runtime.poll().is_none() {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
    }

    #[test]
    fn pdf_runtime_requests_nearby_pages_and_evicts_far_ones() {
        let dir = std::env::temp_dir().join(format!("rt-pdf-runtime-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("pages.pdf");
        write_pdf_pages(&path, 20, 200, 100);
        let mut runtime = PdfRuntime::new();
        runtime.start(path.clone(), Waker::new(|| {}));
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            match runtime.poll() {
                Some(PdfEventKind::Opened(Ok(_))) => break,
                Some(PdfEventKind::Opened(Err(error))) => {
                    panic!("PDF 打开失败: {}", error.message())
                }
                Some(_) => {}
                None => {
                    assert!(Instant::now() < deadline, "等待 PDF 打开超时");
                    std::thread::sleep(Duration::from_millis(5));
                }
            }
        }
        // 视口只构建第 0、1 页：最多请求 0..=2，不会把 20 页全部渲染。
        runtime.sync(&[0, 1], 20, 640, 0);
        assert_eq!(runtime.range, Some((0, 2)));
        pump_pdf_events(&mut runtime, &[0, 1], deadline);
        assert!(runtime.cache.len() <= PDF_MAX_PENDING);
        assert!(!runtime.cache.iter().any(|entry| entry.page >= 3));
        // 依次滚动到远处：每次只请求附近页，缓存最终受上限约束并淘汰最远的旧页。
        for (top, page) in [(5usize, 5usize), (9, 9), (13, 13), (17, 17)] {
            runtime.sync(&[top, top + 1], 20, 640, page);
            pump_pdf_events(&mut runtime, &[top, top + 1], deadline);
        }
        assert!(runtime.cache.len() <= PDF_CACHE_MAX_PAGES);
        assert!(
            !runtime.cache.iter().any(|entry| entry.page == 0),
            "远离视口的旧页应被淘汰"
        );
        assert!(runtime.cache.iter().any(|entry| entry.page == 17));
        runtime.reset();
        assert!(runtime.cache.is_empty() && runtime.session.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pdf_dialog_lazily_renders_visible_page() {
        let dir = std::env::temp_dir().join(format!("rt-pdf-dialog-{}", std::process::id()));
        let _ = std::fs::create_dir_all(&dir);
        let path = dir.join("many.pdf");
        write_pdf_pages(&path, 24, 200, 100);
        let mut preview = crate::ui::preview::InlinePreview::new();
        preview.toggle_hit(&sample_file_hit(&path), Waker::new(|| {}));
        let mut app = PreviewDialogHarness {
            preview,
            dismissed: false,
        };
        let mut target = Offscreen::new(760.0, 560.0, 1.0).unwrap();
        let mut ctx = Context::new(crate::theme::at(DEFAULT_THEME).tokens.cpui());
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            app.preview.poll();
            ctx.input.time = Some(Instant::now());
            let _ = ctx.frame(&mut target, &mut app);
            if app.preview.pdf.cache.iter().any(|entry| entry.page == 0) {
                break;
            }
            assert!(Instant::now() < deadline, "等待 PDF 首页渲染超时");
            std::thread::sleep(Duration::from_millis(10));
        }
        // 虚拟列表 + 懒渲染：只渲染视口附近的页，缓存受页数上限约束。
        assert!(app.preview.pdf.cache.len() <= PDF_CACHE_MAX_PAGES);
        assert!(app.preview.pdf.cache.len() < 24);
        // 760 窗口：面板 664，页面显示宽 594，按 160 分档后渲染宽度为 640。
        assert!(app.preview.pdf.cache.iter().all(|entry| entry.width == 640));
        // 模拟滚轮向下滚动：虚拟列表滚到后面的页，懒渲染随之请求新的可见页。
        ctx.input.pointer = Some((380.0, 260.0));
        ctx.input.time = Some(Instant::now());
        let _ = ctx.frame(&mut target, &mut app);
        ctx.input.scroll = 700.0;
        ctx.input.scroll_began = true;
        ctx.input.time = Some(Instant::now() + Duration::from_millis(16));
        let _ = ctx.frame(&mut target, &mut app);
        ctx.input.scroll = 0.0;
        ctx.input.scroll_began = false;
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            app.preview.poll();
            ctx.input.time = Some(Instant::now());
            let _ = ctx.frame(&mut target, &mut app);
            if app.preview.pdf.cache.iter().any(|entry| entry.page >= 2) {
                break;
            }
            assert!(Instant::now() < deadline, "滚动后应懒渲染新的可见页");
            std::thread::sleep(Duration::from_millis(10));
        }
        assert!(app.preview.pdf.cache.len() <= PDF_CACHE_MAX_PAGES);
        app.preview.close();
        assert!(app.preview.pdf.cache.is_empty());
        assert!(app.preview.pdf.session.is_none());
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn pdf_runtime_caps_range_and_does_not_thrash_cache() {
        let mut runtime = PdfRuntime::new();
        let built: Vec<usize> = (0..12).collect();
        runtime.sync(&built, 20, 640, 0);
        let (first, last) = runtime.range.expect("range");
        assert!(
            last - first < PDF_CACHE_MAX_PAGES,
            "预取范围不应超过缓存页上限：{first}..={last}"
        );
        // 即使视口内某页位图超过软上限，也不得在 store 时将自身淘汰造成死循环。
        let big = Bitmap::from_rgba(2, 2, vec![255; 16]).unwrap();
        runtime.cache.push(PdfCachedPage {
            page: first,
            width: 640,
            bitmap: big.clone(),
            bytes: PDF_CACHE_MAX_BYTES + 1024,
            used: 1,
        });
        runtime.evict(Some((first, 640)));
        assert!(
            runtime.cache.iter().any(|entry| entry.page == first),
            "视口内唯一条目不应被自身淘汰"
        );
    }

    #[test]
    fn pdf_runtime_marks_disconnected_after_session_exits() {
        let dir = std::env::temp_dir().join(format!("rt-pdf-disc-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("bad.pdf");
        std::fs::write(&path, b"%PDF-1.4 broken").unwrap();
        let mut runtime = PdfRuntime::new();
        runtime.start(path, Waker::new(|| {}));
        let deadline = Instant::now() + Duration::from_secs(5);
        while !runtime.disconnected && Instant::now() < deadline {
            if runtime.poll().is_none() {
                std::thread::sleep(Duration::from_millis(5));
            }
        }
        assert!(
            runtime.disconnected,
            "损坏 PDF 的后台线程退出后应标记 disconnected"
        );
        let _ = std::fs::remove_dir_all(&dir);
    }
}
