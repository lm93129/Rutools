//! 压缩包预览：把压缩包内容展示成树形列表，显示类型、大小与修改时间。
//!
//! zip 经纯 Rust 的 `zip` 读取，7z 经纯 Rust 的 `sevenz-rust2` 读取，rar 经 vendored `rarchive`
//! 读取（已移除其 zstd 依赖，不使用 C 压缩库）；tar 及其 gz / xz / bz2 压缩流经 `tar`
//! 与对应解码器读取，不在此处解压条目。

use std::collections::BTreeMap;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use cpui::Ui;

use super::state::PreviewBody;
use crate::search::launcher::format_file_size;
use crate::theme::{Tokens, font_px};

const MAX_ENTRIES: usize = 5000;
const MAX_ROWS: usize = 4000;
const MAX_DEPTH: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Zip,
    Rar,
    SevenZ,
    Tar,
    TarGz,
    TarXz,
    TarBz2,
    Gz,
    Xz,
    Bz2,
}

fn kind_of(name: &str) -> Option<Kind> {
    let lower = name.to_ascii_lowercase();
    for (suffix, kind) in [
        (".tar.gz", Kind::TarGz),
        (".tar.xz", Kind::TarXz),
        (".tar.bz2", Kind::TarBz2),
        (".tgz", Kind::TarGz),
        (".txz", Kind::TarXz),
        (".tbz2", Kind::TarBz2),
        (".tbz", Kind::TarBz2),
        (".tar", Kind::Tar),
        (".zip", Kind::Zip),
        (".rar", Kind::Rar),
        (".7z", Kind::SevenZ),
        (".gz", Kind::Gz),
        (".xz", Kind::Xz),
        (".bz2", Kind::Bz2),
    ] {
        if lower.ends_with(suffix) {
            return Some(kind);
        }
    }
    None
}

pub(super) fn is_archive(name: &str) -> bool {
    kind_of(name).is_some()
}

fn label_of(kind: Kind) -> &'static str {
    match kind {
        Kind::Zip => "ZIP",
        Kind::Rar => "RAR",
        Kind::SevenZ => "7Z",
        Kind::Tar => "TAR",
        Kind::TarGz => "TAR.GZ",
        Kind::TarXz => "TAR.XZ",
        Kind::TarBz2 => "TAR.BZ2",
        Kind::Gz => "GZ",
        Kind::Xz => "XZ",
        Kind::Bz2 => "BZ2",
    }
}

#[derive(Clone, Debug)]
pub struct ArchiveRow {
    pub depth: usize,
    pub name: String,
    pub is_dir: bool,
    pub size: String,
    pub modified: String,
}

struct EntryInfo {
    name: String,
    is_dir: bool,
    size: u64,
    packed: u64,
    modified: String,
}

fn system_time_text(time: SystemTime) -> String {
    let dt: chrono::DateTime<chrono::Local> = time.into();
    dt.format("%Y-%m-%d %H:%M").to_string()
}

fn nt_time_text(entry: &sevenz_rust2::ArchiveEntry) -> String {
    const EPOCH_DIFF: u64 = 116_444_736_000_000_000;
    let filetime: u64 = entry.last_modified_date.into();
    if filetime < EPOCH_DIFF {
        return String::new();
    }
    let seconds = (filetime - EPOCH_DIFF) / 10_000_000;
    UNIX_EPOCH
        .checked_add(Duration::from_secs(seconds))
        .map(system_time_text)
        .unwrap_or_default()
}

fn zip_error(error: zip::result::ZipError) -> String {
    match error {
        zip::result::ZipError::UnsupportedArchive(message)
            if message == zip::result::ZipError::PASSWORD_REQUIRED =>
        {
            "压缩包已加密，需要密码才能查看目录；请按 Enter 用系统应用打开。".to_string()
        }
        zip::result::ZipError::UnsupportedArchive(message) => {
            format!("暂不支持该 ZIP 压缩包：{message}")
        }
        zip::result::ZipError::InvalidArchive(message) => {
            format!("ZIP 压缩包已损坏：{message}")
        }
        zip::result::ZipError::CompressionMethodNotSupported(_) => {
            "压缩包使用了暂不支持的压缩方式。".to_string()
        }
        other => format!("无法读取压缩包：{other}"),
    }
}

fn rarchive_error(error: rarchive::Error) -> String {
    match error {
        rarchive::Error::NeedPassword => {
            "压缩包已加密，需要密码才能查看目录；请按 Enter 用系统应用打开。".to_string()
        }
        rarchive::Error::BadPassword => "压缩包密码不正确。".to_string(),
        rarchive::Error::OldFormat => "暂不支持 RAR 1.3 / 1.4 压缩包。".to_string(),
        rarchive::Error::NotArchive => "无法识别该 RAR 压缩包（文件可能损坏）。".to_string(),
        rarchive::Error::Corrupt(what) => format!("RAR 压缩包已损坏：{what}"),
        rarchive::Error::Unsupported(what) => format!("暂不支持该 RAR 压缩包：{what}"),
        rarchive::Error::Io(error) => format!("无法读取 RAR 压缩包：{error}"),
        rarchive::Error::BadChecksum(name) => format!("RAR 压缩包校验失败：{name}"),
    }
}

fn load_rar(path: &Path) -> Result<(Vec<EntryInfo>, bool, Vec<String>), String> {
    let archive = rarchive::Archive::open(path).map_err(rarchive_error)?;
    let entries = archive.entries();
    let total = entries.len();
    let mut infos = Vec::with_capacity(total.min(MAX_ENTRIES));
    for entry in entries.iter().take(MAX_ENTRIES) {
        let modified = entry.mtime.map(system_time_text).unwrap_or_default();
        infos.push(EntryInfo {
            name: entry.name.clone(),
            is_dir: entry.is_dir,
            size: entry.size,
            packed: entry.packed_size,
            modified,
        });
    }
    let mut notes = Vec::new();
    if archive.needs_password() {
        notes.push("压缩包含加密条目，目录仍可查看。".to_string());
    }
    Ok((infos, total > MAX_ENTRIES, notes))
}

fn sevenz_error(error: sevenz_rust2::Error) -> String {
    match error {
        sevenz_rust2::Error::PasswordRequired => {
            "压缩包已加密，需要密码才能查看目录；请按 Enter 用系统应用打开。".to_string()
        }
        sevenz_rust2::Error::UnsupportedCompressionMethod(method) => {
            format!("暂不支持该 7Z 压缩包的压缩方式：{method}")
        }
        other => format!("无法读取 7Z 压缩包：{other}"),
    }
}

fn load_zip(path: &Path) -> Result<(Vec<EntryInfo>, bool, Vec<String>), String> {
    let file = std::fs::File::open(path).map_err(|error| format!("无法打开压缩包：{error}"))?;
    let archive = zip::ZipArchive::new(file).map_err(zip_error)?;
    let total = archive.len();
    let mut infos = Vec::with_capacity(total.min(MAX_ENTRIES));
    let mut any_encrypted = false;
    for index in 0..total.min(MAX_ENTRIES) {
        let entry = archive.by_index_data(index).map_err(zip_error)?;
        let name = match entry.name() {
            Ok(name) => name.into_owned(),
            Err(_) => String::from_utf8_lossy(entry.name_raw()).into_owned(),
        };
        if entry.encrypted() {
            any_encrypted = true;
        }
        let modified = entry
            .last_modified()
            .map(|time| time.to_string())
            .unwrap_or_default();
        infos.push(EntryInfo {
            name,
            is_dir: entry.is_dir(),
            size: entry.size(),
            packed: entry.compressed_size(),
            modified,
        });
    }
    let mut notes = Vec::new();
    if any_encrypted {
        notes.push("压缩包含加密条目，目录仍可查看。".to_string());
    }
    Ok((infos, total > MAX_ENTRIES, notes))
}

fn load_7z(path: &Path) -> Result<(Vec<EntryInfo>, bool, Vec<String>), String> {
    let reader = sevenz_rust2::ArchiveReader::open(path, sevenz_rust2::Password::empty())
        .map_err(sevenz_error)?;
    let archive = reader.archive();
    let total = archive.files.len();
    let mut infos = Vec::with_capacity(total.min(MAX_ENTRIES));
    let mut any_encrypted = false;
    for (index, entry) in archive.files.iter().enumerate().take(MAX_ENTRIES) {
        if archive.is_file_encrypted(index) {
            any_encrypted = true;
        }
        let modified = if entry.has_last_modified_date {
            nt_time_text(entry)
        } else {
            String::new()
        };
        infos.push(EntryInfo {
            name: entry.name.clone(),
            is_dir: entry.is_directory,
            size: entry.size,
            packed: entry.compressed_size,
            modified,
        });
    }
    let mut notes = Vec::new();
    if any_encrypted {
        notes.push("压缩包含加密条目，目录仍可查看。".to_string());
    }
    Ok((infos, total > MAX_ENTRIES, notes))
}

fn load_tar(path: &Path, kind: Kind) -> Result<(Vec<EntryInfo>, bool), String> {
    let file = std::fs::File::open(path).map_err(|error| format!("无法打开压缩包：{error}"))?;
    let reader: Box<dyn Read> = match kind {
        Kind::Tar => Box::new(file),
        Kind::TarGz => Box::new(flate2::read::GzDecoder::new(file)),
        Kind::TarXz => Box::new(lzma_rust2::XzReader::new(file, true)),
        Kind::TarBz2 => Box::new(bzip2::read::BzDecoder::new(file)),
        _ => return Err("不是 tar 压缩包。".to_string()),
    };
    let mut archive = tar::Archive::new(reader);
    let entries = archive
        .entries()
        .map_err(|error| format!("无法读取压缩包：{error}"))?;
    let mut infos = Vec::new();
    let mut truncated = false;
    for next in entries {
        let entry = next.map_err(|error| format!("无法读取压缩包：{error}"))?;
        if infos.len() >= MAX_ENTRIES {
            truncated = true;
            break;
        }
        let Ok(entry_path) = entry.path() else {
            continue;
        };
        let name = entry_path.to_string_lossy().replace('\\', "/");
        if name.is_empty() {
            continue;
        }
        let is_dir = entry.header().entry_type().is_dir();
        let modified = entry
            .header()
            .mtime()
            .ok()
            .and_then(|seconds| UNIX_EPOCH.checked_add(Duration::from_secs(seconds)))
            .map(system_time_text)
            .unwrap_or_default();
        infos.push(EntryInfo {
            name,
            is_dir,
            size: entry.size(),
            packed: 0,
            modified,
        });
    }
    Ok((infos, truncated))
}

#[derive(Default)]
struct Node {
    is_dir: bool,
    size: u64,
    packed: u64,
    modified: Option<String>,
    children: BTreeMap<String, Node>,
}

fn insert(root: &mut Node, info: &EntryInfo) {
    let parts: Vec<String> = info
        .name
        .replace('\\', "/")
        .split('/')
        .filter(|part| !part.is_empty() && *part != "." && *part != "..")
        .map(str::to_string)
        .collect();
    if parts.is_empty() || parts.len() > MAX_DEPTH {
        return;
    }
    let last_index = parts.len() - 1;
    let mut current = root;
    for (index, part) in parts.into_iter().enumerate() {
        let last = index == last_index;
        let is_dir = !last || info.is_dir;
        let child = current.children.entry(part).or_default();
        if is_dir {
            child.is_dir = true;
        }
        if last && !info.is_dir && !child.is_dir {
            child.size = info.size;
            child.packed = info.packed;
            child.modified = Some(info.modified.clone());
        }
        current = child;
    }
}

struct Counts {
    folders: usize,
    files: usize,
    total_size: u64,
    total_packed: u64,
}

fn count(node: &Node, counts: &mut Counts) {
    for child in node.children.values() {
        if child.is_dir {
            counts.folders += 1;
            count(child, counts);
        } else {
            counts.files += 1;
            counts.total_size = counts.total_size.saturating_add(child.size);
            counts.total_packed = counts.total_packed.saturating_add(child.packed);
        }
    }
}

fn collect_rows(node: &Node, depth: usize, rows: &mut Vec<ArchiveRow>, truncated: &mut bool) {
    if depth >= MAX_DEPTH {
        *truncated = true;
        return;
    }
    let mut keys: Vec<&String> = node.children.keys().collect();
    keys.sort_by(|a, b| {
        let dir_a = node.children[*a].is_dir;
        let dir_b = node.children[*b].is_dir;
        dir_b
            .cmp(&dir_a)
            .then_with(|| a.to_lowercase().cmp(&b.to_lowercase()))
            .then_with(|| a.cmp(b))
    });
    for key in keys {
        let child = &node.children[key];
        if rows.len() >= MAX_ROWS {
            *truncated = true;
            return;
        }
        rows.push(ArchiveRow {
            depth,
            name: key.clone(),
            is_dir: child.is_dir,
            size: if child.is_dir {
                String::new()
            } else {
                format_file_size(child.size)
            },
            modified: child.modified.clone().unwrap_or_default(),
        });
        if child.is_dir {
            collect_rows(child, depth + 1, rows, truncated);
        }
    }
}

fn build_preview(
    label: &str,
    infos: &[EntryInfo],
    entries_truncated: bool,
    mut notes: Vec<String>,
) -> PreviewBody {
    let mut root = Node::default();
    for info in infos {
        insert(&mut root, info);
    }
    let mut counts = Counts {
        folders: 0,
        files: 0,
        total_size: 0,
        total_packed: 0,
    };
    count(&root, &mut counts);
    let mut rows = Vec::new();
    let mut rows_truncated = false;
    collect_rows(&root, 0, &mut rows, &mut rows_truncated);
    if entries_truncated {
        notes.push(format!("条目较多，仅统计并显示前 {MAX_ENTRIES} 项。"));
    }
    if rows_truncated {
        notes.push(format!("内容较多，仅显示前 {MAX_ROWS} 行。"));
    }
    let mut summary = format!(
        "{label} 压缩包 · {} 个文件夹，{} 个文件 · 解压后 {}",
        counts.folders,
        counts.files,
        format_file_size(counts.total_size)
    );
    if counts.total_packed > 0 {
        summary.push_str(&format!(
            " · 压缩后 {}",
            format_file_size(counts.total_packed)
        ));
    }
    PreviewBody::Archive {
        summary,
        rows,
        notes,
    }
}

fn load_single_stream(path: &Path, name: &str, kind: Kind, size_bytes: u64) -> PreviewBody {
    let suffix = match kind {
        Kind::Gz => ".gz",
        Kind::Xz => ".xz",
        Kind::Bz2 => ".bz2",
        _ => "",
    };
    let inner = if !suffix.is_empty() && name.to_ascii_lowercase().ends_with(suffix) {
        name[..name.len() - suffix.len()].to_string()
    } else {
        name.to_string()
    };
    let unpacked = if kind == Kind::Gz {
        gzip_unpacked_size(path)
    } else {
        None
    };
    let modified = std::fs::metadata(path)
        .and_then(|meta| meta.modified())
        .map(system_time_text)
        .unwrap_or_default();
    let label = label_of(kind);
    let size_text = unpacked
        .map(format_file_size)
        .unwrap_or_else(|| "—".to_string());
    let summary = format!(
        "{label} 单文件压缩 · 解压后 {size_text} · 压缩包 {}",
        format_file_size(size_bytes)
    );
    PreviewBody::Archive {
        summary,
        rows: vec![ArchiveRow {
            depth: 0,
            name: inner,
            is_dir: false,
            size: size_text,
            modified,
        }],
        notes: vec!["单文件压缩流，仅显示其概要。".to_string()],
    }
}

fn gzip_unpacked_size(path: &Path) -> Option<u64> {
    let mut file = std::fs::File::open(path).ok()?;
    let length = file.metadata().ok()?.len();
    if length < 4 {
        return None;
    }
    file.seek(SeekFrom::Start(length - 4)).ok()?;
    let mut trailer = [0u8; 4];
    file.read_exact(&mut trailer).ok()?;
    Some(u64::from(u32::from_le_bytes(trailer)))
}

pub(super) fn load(path: &Path, name: &str, size_bytes: u64) -> PreviewBody {
    let Some(kind) = kind_of(name) else {
        return PreviewBody::Message("不是支持的压缩包格式。".to_string());
    };
    match kind {
        Kind::Zip => match load_zip(path) {
            Ok((infos, truncated, notes)) => {
                build_preview(label_of(kind), &infos, truncated, notes)
            }
            Err(message) => PreviewBody::Message(message),
        },
        Kind::Rar => match load_rar(path) {
            Ok((infos, truncated, notes)) => {
                build_preview(label_of(kind), &infos, truncated, notes)
            }
            Err(message) => PreviewBody::Message(message),
        },
        Kind::SevenZ => match load_7z(path) {
            Ok((infos, truncated, notes)) => {
                build_preview(label_of(kind), &infos, truncated, notes)
            }
            Err(message) => PreviewBody::Message(message),
        },
        Kind::Tar | Kind::TarGz | Kind::TarXz | Kind::TarBz2 => match load_tar(path, kind) {
            Ok((infos, truncated)) => build_preview(label_of(kind), &infos, truncated, Vec::new()),
            Err(message) => PreviewBody::Message(message),
        },
        Kind::Gz | Kind::Xz | Kind::Bz2 => load_single_stream(path, name, kind, size_bytes),
    }
}

pub(super) fn render(
    ui: &mut Ui<'_>,
    summary: &str,
    rows: &[ArchiveRow],
    notes: &[String],
    t: &Tokens,
) {
    ui.text(summary).text_size(font_px(9.0)).text_color(t.muted);
    for note in notes {
        ui.text(note.as_str())
            .text_size(font_px(8.5))
            .text_color(t.muted);
    }
    ui.scroll().w_fill().h_fill().children(|ui| {
        ui.column().w_fill().gap(2.0).children(|ui| {
            for row in rows {
                ui.row()
                    .w_fill()
                    .items_center()
                    .gap(6.0)
                    .pl(row.depth as f32 * 14.0)
                    .children(|ui| {
                        ui.text(if row.is_dir { "▸" } else { "·" })
                            .w(12.0)
                            .text_size(font_px(9.0))
                            .text_color(t.muted);
                        ui.text(row.name.as_str())
                            .w_fill()
                            .text_size(font_px(9.5))
                            .text_color(t.text)
                            .truncate();
                        ui.text(row.size.as_str())
                            .w(72.0)
                            .text_size(font_px(8.5))
                            .text_color(t.muted)
                            .truncate();
                        ui.text(row.modified.as_str())
                            .w(112.0)
                            .text_size(font_px(8.5))
                            .text_color(t.muted)
                            .truncate();
                    });
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use std::io::Write;

    use super::*;
    use crate::ui::preview::state::load as load_state;
    use crate::ui::preview::test_util::stored_zip;

    #[test]
    fn archive_suffixes_are_recognized() {
        assert!(is_archive("a.ZIP"));
        assert!(is_archive("a.tar.gz"));
        assert!(is_archive("a.tgz"));
        assert!(is_archive("a.7z"));
        assert!(is_archive("a.rar"));
        assert!(!is_archive("a.tar.zst"));
        assert!(!is_archive("a.zst"));
        assert!(!is_archive("a.txt"));
        assert!(!is_archive("a.gz.txt"));
    }

    #[test]
    fn zip_preview_builds_tree_and_summary() {
        let dir = std::env::temp_dir().join(format!("rt-preview-zip-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("sample.zip");
        stored_zip(
            &path,
            &[
                ("docs/readme.txt", b"hello"),
                ("docs/inner/note.txt", b"note"),
                ("root.txt", b"root"),
            ],
        );
        match load_state(&path).body {
            PreviewBody::Archive { summary, rows, .. } => {
                assert!(summary.contains("ZIP 压缩包"));
                assert!(summary.contains("2 个文件夹"));
                assert!(summary.contains("3 个文件"));
                let names: Vec<&str> = rows.iter().map(|row| row.name.as_str()).collect();
                assert_eq!(names[0], "docs");
                assert_eq!(rows[0].depth, 0);
                assert!(
                    rows.iter()
                        .any(|row| row.name == "note.txt" && row.depth == 2)
                );
                assert!(
                    rows.iter()
                        .any(|row| row.name == "root.txt" && row.depth == 0)
                );
            }
            _ => panic!("应为压缩包预览"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rar_preview_builds_tree_and_summary() {
        let dir = std::env::temp_dir().join(format!("rt-preview-rar-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("sample.rar");
        let fixture = include_bytes!("../../../tests/fixtures/preview-sample.rar");
        std::fs::write(&path, fixture).unwrap();
        match load_state(&path).body {
            PreviewBody::Archive { summary, rows, .. } => {
                assert!(summary.contains("RAR 压缩包"));
                assert!(summary.contains("2 个文件夹"), "摘要：{summary}");
                assert!(summary.contains("3 个文件"), "摘要：{summary}");
                assert!(rows.iter().any(|row| row.name == "docs" && row.is_dir));
                assert!(
                    rows.iter()
                        .any(|row| row.name == "note.txt" && row.depth == 2)
                );
                assert!(
                    rows.iter()
                        .any(|row| row.name == "root.txt" && row.depth == 0)
                );
            }
            _ => panic!("应为压缩包预览"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tar_preview_lists_nested_entries() {
        let dir = std::env::temp_dir().join(format!("rt-preview-tar-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("sample.tar");
        let file = std::fs::File::create(&path).unwrap();
        let mut builder = tar::Builder::new(file);
        let mut header = tar::Header::new_gnu();
        header.set_size(5);
        header.set_mode(0o644);
        header.set_mtime(0);
        header.set_cksum();
        builder
            .append_data(&mut header, "folder/file.txt", &b"hello"[..])
            .unwrap();
        builder.finish().unwrap();
        match load_state(&path).body {
            PreviewBody::Archive { summary, rows, .. } => {
                assert!(summary.contains("TAR 压缩包"));
                assert!(rows.iter().any(|row| row.name == "folder" && row.is_dir));
                assert!(
                    rows.iter()
                        .any(|row| row.name == "file.txt" && row.depth == 1)
                );
            }
            _ => panic!("应为压缩包预览"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn invalid_archive_shows_message() {
        let dir = std::env::temp_dir().join(format!("rt-preview-7z-bad-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("broken.7z");
        std::fs::write(&path, b"not an archive").unwrap();
        assert!(matches!(load_state(&path).body, PreviewBody::Message(_)));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sevenz_preview_builds_tree_and_summary() {
        let dir = std::env::temp_dir().join(format!("rt-preview-7z-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("sample.7z");
        let mut writer = sevenz_rust2::ArchiveWriter::create(&path).unwrap();
        writer
            .push_archive_entry(
                sevenz_rust2::ArchiveEntry::new_file("docs/readme.txt"),
                Some(&b"hello"[..]),
            )
            .unwrap();
        writer
            .push_archive_entry(
                sevenz_rust2::ArchiveEntry::new_file("root.txt"),
                Some(&b"root"[..]),
            )
            .unwrap();
        writer.finish().unwrap();
        match load_state(&path).body {
            PreviewBody::Archive { summary, rows, .. } => {
                assert!(summary.contains("7Z 压缩包"));
                assert!(summary.contains("1 个文件夹"));
                assert!(summary.contains("2 个文件"));
                assert!(rows.iter().any(|row| row.name == "docs" && row.is_dir));
                assert!(
                    rows.iter()
                        .any(|row| row.name == "readme.txt" && row.depth == 1)
                );
                assert!(
                    rows.iter()
                        .any(|row| row.name == "root.txt" && row.depth == 0)
                );
            }
            _ => panic!("应为压缩包预览"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn gz_single_stream_reads_unpacked_size() {
        let dir = std::env::temp_dir().join(format!("rt-preview-gz-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("note.txt.gz");
        let file = std::fs::File::create(&path).unwrap();
        let mut encoder = flate2::write::GzEncoder::new(file, flate2::Compression::default());
        encoder.write_all(b"hello world").unwrap();
        encoder.finish().unwrap();
        match load_state(&path).body {
            PreviewBody::Archive { summary, rows, .. } => {
                assert!(summary.contains("GZ 单文件压缩"));
                assert!(summary.contains("11 B"), "摘要：{summary}");
                assert_eq!(rows.len(), 1);
                assert_eq!(rows[0].name, "note.txt");
            }
            _ => panic!("应为压缩包预览"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn tar_gz_preview_lists_entries() {
        let dir = std::env::temp_dir().join(format!("rt-preview-targz-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("sample.tar.gz");
        let file = std::fs::File::create(&path).unwrap();
        let encoder = flate2::write::GzEncoder::new(file, flate2::Compression::default());
        let mut builder = tar::Builder::new(encoder);
        let mut header = tar::Header::new_gnu();
        header.set_size(5);
        header.set_mode(0o644);
        header.set_mtime(0);
        header.set_cksum();
        builder
            .append_data(&mut header, "inside/hello.txt", &b"hello"[..])
            .unwrap();
        builder.into_inner().unwrap().finish().unwrap();
        match load_state(&path).body {
            PreviewBody::Archive { summary, rows, .. } => {
                assert!(summary.contains("TAR.GZ 压缩包"));
                assert!(rows.iter().any(|row| row.name == "inside" && row.is_dir));
                assert!(
                    rows.iter()
                        .any(|row| row.name == "hello.txt" && row.depth == 1)
                );
            }
            _ => panic!("应为压缩包预览"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }
}
