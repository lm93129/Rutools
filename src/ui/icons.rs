//! 统一矢量图标与语义色彩映射（基于 CPUI 0.4.0 内建 `IconName`）。
//!
//! 亮色「冷雾陶瓷」保持克制的雾灰底 + 岩黑/信号青点睛；
//! 深色「棱镜深空」按插件分类启用青/碧/紫/靛四组低饱和微光色阶。

use std::path::Path;

use cpui::{Color, IconName, Sizing, Ui};

use super::plugin_icons;
use crate::plugins::{PLUGINS, category};
use crate::search::launcher::{Group, Hit, Target};
use crate::search::tools::TOOLS;
use crate::theme::Tokens;

/// 图标盒内绘制的矢量内容：内建单图标、插件专属组合图标或系统工具图标。
#[derive(Clone, Copy, Debug)]
pub(super) enum IconArt {
    Named(IconName),
    Plugin(&'static str),
    Tool(&'static str),
}

/// 图标内部点睛色：亮色用信号青，深色用低饱和暖琥珀金，与四类冰彩前景都能拉开层次。
pub(super) fn accent_for(t: &Tokens) -> Color {
    if t.dark {
        Color::hex(0xF2C572)
    } else {
        t.accent
    }
}

/// 插件分类对应的线框矢量图标。
pub(super) const fn category_icon(cat: &str) -> IconName {
    match cat.as_bytes() {
        b if bytes_eq(b, category::CRYPTO.as_bytes()) => IconName::Lock,
        b if bytes_eq(b, category::CONVERTER.as_bytes()) => IconName::ArrowLeftRight,
        b if bytes_eq(b, category::WEB.as_bytes()) => IconName::Globe,
        b if bytes_eq(b, category::MEDIA.as_bytes()) => IconName::Image,
        b if bytes_eq(b, category::DEV.as_bytes()) => IconName::Code,
        b if bytes_eq(b, category::NETWORK.as_bytes()) => IconName::Server,
        b if bytes_eq(b, category::MATH.as_bytes()) => IconName::Sigma,
        b if bytes_eq(b, category::MEASUREMENT.as_bytes()) => IconName::Timer,
        b if bytes_eq(b, category::TEXT.as_bytes()) => IconName::Text,
        b if bytes_eq(b, category::DATA.as_bytes()) => IconName::ShieldCheck,
        _ => IconName::Modules,
    }
}

const fn bytes_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut i = 0;
    while i < a.len() {
        if a[i] != b[i] {
            return false;
        }
        i += 1;
    }
    true
}

/// 文件类型筛选侧栏（0=全部，1..=7 对应 `FileKind::ALL`）的矢量图标。
pub(super) fn file_filter_icon(index: usize) -> IconName {
    match index {
        0 => IconName::Files,
        1 => IconName::FileText,
        2 => IconName::FileImage,
        3 => IconName::FileVideo,
        4 => IconName::FileAudio,
        5 => IconName::FileArchive,
        6 => IconName::FileCode,
        _ => IconName::Folder,
    }
}

/// 根据文件扩展名选择对应的文件矢量图标。
pub(super) fn file_path_icon(path: &Path, is_dir: bool) -> IconName {
    if is_dir {
        return IconName::Folder;
    }
    let ext = path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase());
    match ext.as_deref() {
        Some("png" | "jpg" | "jpeg" | "gif" | "webp" | "svg" | "bmp" | "ico") => {
            IconName::FileImage
        }
        Some(
            "rs" | "ts" | "tsx" | "js" | "jsx" | "py" | "json" | "toml" | "yaml" | "yml" | "html"
            | "css" | "md" | "sql" | "xml" | "sh" | "ps1" | "c" | "cpp" | "h" | "go" | "java",
        ) => IconName::FileCode,
        Some("zip" | "7z" | "rar" | "tar" | "gz" | "bz2" | "xz") => IconName::FileArchive,
        Some("mp4" | "mkv" | "mov" | "avi" | "webm" | "wmv") => IconName::FileVideo,
        Some("mp3" | "wav" | "flac" | "m4a" | "ogg" | "aac") => IconName::FileAudio,
        _ => IconName::FileText,
    }
}

/// 统一搜索结果条目的矢量图标：插件、系统工具、计算与翻译都走专属图标，不再回退分类或统一扳手。
pub(super) fn hit_art(hit: &Hit) -> IconArt {
    match &hit.target {
        Target::Plugin(idx) => PLUGINS
            .get(*idx)
            .map(|p| IconArt::Plugin(p.id))
            .unwrap_or(IconArt::Named(IconName::Modules)),
        Target::Tool(idx) => TOOLS
            .get(*idx)
            .map(|tool| IconArt::Tool(tool.id))
            .unwrap_or(IconArt::Named(IconName::Wrench)),
        Target::Calc { .. } => IconArt::Plugin("calculator"),
        Target::CalcPaper { .. } => IconArt::Plugin("math-evaluator"),
        Target::Translate { .. } => IconArt::Plugin("translate"),
        Target::File { path, is_dir } => IconArt::Named(file_path_icon(path, *is_dir)),
        Target::App(_) => IconArt::Named(IconName::Rocket),
        Target::Bookmark { .. } => IconArt::Named(IconName::Bookmark),
        Target::Setting { .. } => IconArt::Named(IconName::Gear),
        Target::Window { .. } => IconArt::Named(IconName::FloatingWindow),
        Target::Clip(_) => IconArt::Named(IconName::Clipboard),
        Target::FileSearch { .. } | Target::FileSearchView { .. } => {
            IconArt::Named(IconName::FileSearch)
        }
    }
}

/// 按插件分类返回 `(背景色, 前景色)`。
///
/// 亮色冷雾陶瓷统一使用雾灰图标盒；深色棱镜深空启用青 / 碧 / 紫 / 靛四组低饱和语义色，
/// 且预合成为不透明底色（减少软件渲染逐像素混合开销，同时供图标叠层徽章挖空遮挡使用）。
pub(super) fn category_tint(cat: &str, t: &Tokens) -> (Color, Color) {
    if !t.dark {
        return (t.icon_plugin_bg, t.icon_plugin_fg);
    }
    match cat {
        category::NETWORK | category::WEB => {
            (t.card.mix(Color::hex(0x35D4D0), 0.16), Color::hex(0x67F0EC))
        }
        category::DEV | category::DATA => {
            (t.card.mix(Color::hex(0x34D399), 0.16), Color::hex(0x7EF2C4))
        }
        category::MEDIA | category::TEXT => {
            (t.card.mix(Color::hex(0xA78BFA), 0.18), Color::hex(0xD0C0FF))
        }
        _ => (t.card.mix(Color::hex(0x6B8EFF), 0.18), Color::hex(0xA5BFFF)),
    }
}

/// 按搜索结果分组返回 `(背景色, 前景色)`。
pub(super) fn hit_tint(hit: &Hit, t: &Tokens) -> (Color, Color) {
    match &hit.target {
        Target::Plugin(idx) => {
            if let Some(plugin) = PLUGINS.get(*idx) {
                return category_tint(plugin.category, t);
            }
        }
        Target::Calc { .. } | Target::CalcPaper { .. } => {
            return category_tint(category::MATH, t);
        }
        Target::Translate { .. } => {
            return category_tint(category::TEXT, t);
        }
        _ => {}
    }
    if !t.dark {
        return (t.icon_plugin_bg, t.icon_plugin_fg);
    }
    match hit.group {
        Group::File => (t.card.mix(Color::hex(0x35D4D0), 0.16), Color::hex(0x67F0EC)),
        Group::Calc => (t.card.mix(Color::hex(0x6B8EFF), 0.18), Color::hex(0xA5BFFF)),
        Group::Clip | Group::Window => {
            (t.card.mix(Color::hex(0xA78BFA), 0.18), Color::hex(0xD0C0FF))
        }
        _ => (t.card.mix(Color::hex(0x34D399), 0.16), Color::hex(0x7EF2C4)),
    }
}

/// 绘制统一圆角矢量图标盒。
#[allow(clippy::too_many_arguments)]
pub(super) fn icon_box(
    ui: &mut Ui<'_>,
    art: IconArt,
    box_sz: f32,
    icon_sz: f32,
    radius: f32,
    bg: Color,
    fg: Color,
    border: Option<Color>,
    accent: Color,
) {
    let base = ui
        .row()
        .size(box_sz, box_sz)
        .rounded(radius)
        .bg(bg)
        .justify_center()
        .items_center();
    let container = match border {
        Some(color) => base.border(1.0, color),
        None => base,
    };
    let named_tool = match art {
        IconArt::Tool(id) => plugin_icons::tool_named_icon(id),
        _ => None,
    };
    container.children(|ui| match art {
        IconArt::Named(icon) => {
            ui.icon(icon).size(icon_sz).text_color(fg);
        }
        IconArt::Tool(_) if named_tool.is_some() => {
            if let Some(icon) = named_tool {
                ui.icon(icon).size(icon_sz).text_color(fg);
            }
        }
        _ => {
            ui.canvas(Sizing::Fixed(icon_sz), Sizing::Fixed(icon_sz))
                .pointer_events_none()
                .paint(|p| match art {
                    IconArt::Plugin(id) => {
                        plugin_icons::paint_plugin(p, id, icon_sz, fg, accent, bg);
                    }
                    IconArt::Tool(id) => {
                        plugin_icons::paint_tool(p, id, icon_sz, fg, accent, bg);
                    }
                    IconArt::Named(_) => {}
                });
        }
    });
}

/// 按插件 ID 绘制专属图标盒（分类色板 + 主题点睛色）。
#[allow(clippy::too_many_arguments)]
pub(super) fn plugin_box(
    ui: &mut Ui<'_>,
    id: &'static str,
    cat: &str,
    box_sz: f32,
    icon_sz: f32,
    radius: f32,
    border: Option<Color>,
    t: &Tokens,
) {
    let (bg, fg) = category_tint(cat, t);
    icon_box(
        ui,
        IconArt::Plugin(id),
        box_sz,
        icon_sz,
        radius,
        bg,
        fg,
        border,
        accent_for(t),
    );
}
