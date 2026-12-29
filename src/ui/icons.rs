//! 统一矢量图标与语义色彩映射（基于 CPUI 0.4.0 内建 `IconName`）。
//!
//! 亮色「冷雾陶瓷」保持克制的雾灰底 + 岩黑/信号青点睛；
//! 深色「棱镜深空」按插件分类启用青/碧/紫/靛四组低饱和微光色阶。

use std::path::Path;

use cpui::{Color, IconName, Ui};

use crate::plugins::{PLUGINS, category};
use crate::search::launcher::{Group, Hit, Target};
use crate::theme::Tokens;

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
        b if bytes_eq(b, category::TEXT.as_bytes()) => IconName::Type,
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

/// 单个插件的矢量图标：高频插件使用专属语义图标，其余回退到所属分类图标。
pub(super) fn plugin_icon(id: &str, cat: &str) -> IconName {
    match id {
        "hosts" => IconName::Server,
        "calculator" | "math-evaluator" => IconName::Sigma,
        "qrcode" | "wifi-qr" => IconName::Modules,
        "color-picker" | "color-converter" => IconName::Pipette,
        "json-viewer" | "json-minify" | "json-to-csv" | "json-diff" | "json-to-yaml"
        | "json-to-toml" | "json-to-xml" => IconName::Braces,
        "uuid-generator" | "ulid-generator" | "token-generator" | "rsa-keypair" => IconName::Key,
        "hash" | "hmac-generator" | "pw-hash" | "pdf-signature" => IconName::Shield,
        "jwt" => IconName::LockKeyhole,
        "regex-tester" | "regex-cheatsheet" => IconName::Regex,
        "git-cheatsheet" => IconName::GitBranch,
        "crontab-generator" => IconName::Clock,
        "translate" => IconName::Globe,
        "diff" => IconName::Compare,
        "camera" => IconName::Camera,
        "timer" => IconName::Timer,
        _ => category_icon(cat),
    }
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

/// 统一搜索结果条目的矢量图标。
pub(super) fn hit_icon(hit: &Hit) -> IconName {
    match &hit.target {
        Target::Plugin(idx) => PLUGINS
            .get(*idx)
            .map(|p| plugin_icon(p.id, p.category))
            .unwrap_or(IconName::Modules),
        Target::File { path, is_dir } => file_path_icon(path, *is_dir),
        Target::App(_) => IconName::Rocket,
        Target::Tool(_) => IconName::Wrench,
        Target::Bookmark { .. } => IconName::Bookmark,
        Target::Setting { .. } => IconName::Gear,
        Target::Window { .. } => IconName::FloatingWindow,
        Target::Clip(_) => IconName::Clipboard,
        Target::Calc { .. } | Target::CalcPaper { .. } => IconName::Sigma,
        Target::Translate { .. } => IconName::Globe,
        Target::FileSearch { .. } | Target::FileSearchView { .. } => IconName::FileSearch,
    }
}

/// 按插件分类返回 `(背景色, 前景色)`。
///
/// 亮色冷雾陶瓷统一使用雾灰图标盒，避免花哨杂色；
/// 深色棱镜深空启用青 / 碧 / 紫 / 靛四组低饱和语义微光。
pub(super) fn category_tint(cat: &str, t: &Tokens) -> (Color, Color) {
    if !t.dark {
        return (t.icon_plugin_bg, t.icon_plugin_fg);
    }
    match cat {
        category::NETWORK | category::WEB => {
            (Color::hex(0x35D4D0).alpha(0.16), Color::hex(0x67F0EC))
        }
        category::DEV | category::DATA => (Color::hex(0x34D399).alpha(0.16), Color::hex(0x7EF2C4)),
        category::MEDIA | category::TEXT => {
            (Color::hex(0xA78BFA).alpha(0.18), Color::hex(0xD0C0FF))
        }
        _ => (Color::hex(0x6B8EFF).alpha(0.18), Color::hex(0xA5BFFF)),
    }
}

/// 按搜索结果分组返回 `(背景色, 前景色)`。
pub(super) fn hit_tint(hit: &Hit, t: &Tokens) -> (Color, Color) {
    if let Target::Plugin(idx) = &hit.target
        && let Some(plugin) = PLUGINS.get(*idx)
    {
        return category_tint(plugin.category, t);
    }
    if !t.dark {
        return (t.icon_plugin_bg, t.icon_plugin_fg);
    }
    match hit.group {
        Group::File => (Color::hex(0x35D4D0).alpha(0.16), Color::hex(0x67F0EC)),
        Group::Calc => (Color::hex(0x6B8EFF).alpha(0.18), Color::hex(0xA5BFFF)),
        Group::Clip | Group::Window => (Color::hex(0xA78BFA).alpha(0.18), Color::hex(0xD0C0FF)),
        _ => (Color::hex(0x34D399).alpha(0.16), Color::hex(0x7EF2C4)),
    }
}

/// 绘制统一圆角矢量图标盒。
#[allow(clippy::too_many_arguments)]
pub(super) fn icon_box(
    ui: &mut Ui<'_>,
    icon: IconName,
    box_sz: f32,
    icon_sz: f32,
    radius: f32,
    bg: Color,
    fg: Color,
    border: Option<Color>,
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
    container.children(|ui| {
        ui.icon(icon).size(icon_sz).text_color(fg);
    });
}
