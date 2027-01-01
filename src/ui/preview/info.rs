//! 信息卡：非文件结果、文件夹、程序与证书等元数据展示，以及缺失路径提示。

use std::os::windows::fs::MetadataExt;
use std::path::Path;
use std::time::{Duration, Instant};

use cpui::Ui;

use super::state::{PreviewBody, PreviewState};
use crate::search::launcher::{Hit, Target, format_file_size};
use crate::theme::{Tokens, font_px};

/// 文件夹递归统计的时间预算；超出后保留已完成的部分并标注未完成。
const FOLDER_SCAN_BUDGET: Duration = Duration::from_millis(500);
const FOLDER_SCAN_MAX_VISITED: u64 = 100_000;
const FOLDER_SCAN_MAX_DEPTH: usize = 32;
const FILE_ATTRIBUTE_REPARSE_POINT: u32 = 0x400;

/// 非文件结果的信息卡：只使用已经构建好的 Hit 字段，不做磁盘 I/O。
pub(super) fn for_hit(hit: &Hit) -> PreviewState {
    let mut rows = vec![
        (
            "类型".to_string(),
            hit.tag.as_deref().unwrap_or(hit.group.label()).to_string(),
        ),
        ("来源".to_string(), hit.group.label().to_string()),
    ];
    match &hit.target {
        Target::Bookmark { url, .. } => rows.push(("链接".to_string(), url.clone())),
        Target::File { path, .. } => {
            rows.push(("路径".to_string(), path.to_string_lossy().into_owned()))
        }
        Target::Window { title, .. } => rows.push(("窗口".to_string(), title.clone())),
        Target::Calc { value } => rows.push(("结果".to_string(), value.clone())),
        _ => {}
    }
    rows.push((
        "说明".to_string(),
        "该结果没有文件内容预览；按 Enter 或双击打开。".to_string(),
    ));
    PreviewState {
        title: hit.title.clone(),
        subtitle: hit.subtitle.clone(),
        body: PreviewBody::Info { rows },
    }
}

/// 路径不存在或无法访问时的信息卡（文件可能已被移动、删除或没有权限）。
pub(super) fn missing(path: &Path) -> PreviewBody {
    PreviewBody::Info {
        rows: vec![
            ("类型".to_string(), "未知".to_string()),
            ("路径".to_string(), path.to_string_lossy().into_owned()),
            (
                "说明".to_string(),
                "文件不存在或无法访问；可能已被移动、删除，或当前账户没有读取权限。".to_string(),
            ),
        ],
    }
}

/// 文件夹信息卡：修改时间、直接子项计数与有预算上限的递归大小统计。
pub(super) fn directory(path: &Path, meta: Option<&std::fs::Metadata>) -> PreviewBody {
    let mut rows = vec![
        ("类型".to_string(), "文件夹".to_string()),
        ("路径".to_string(), path.to_string_lossy().into_owned()),
    ];
    if let Some(modified) = meta.and_then(|meta| meta.modified().ok()) {
        let time: chrono::DateTime<chrono::Local> = modified.into();
        rows.push((
            "修改时间".to_string(),
            time.format("%Y-%m-%d %H:%M").to_string(),
        ));
    }
    let stats = folder_stats(path);
    rows.push((
        "直接子项".to_string(),
        format!("{} 个文件 · {} 个文件夹", stats.top_files, stats.top_dirs),
    ));
    let size = format_file_size(stats.total_bytes);
    rows.push((
        "大小".to_string(),
        if stats.truncated {
            format!("至少 {size}（含子文件夹，统计未完成）")
        } else {
            format!("{size}（含子文件夹）")
        },
    ));
    rows.push((
        "说明".to_string(),
        "按 Enter 或双击打开文件夹。".to_string(),
    ));
    PreviewBody::Info { rows }
}

#[derive(Default)]
struct FolderStats {
    top_files: u64,
    top_dirs: u64,
    total_bytes: u64,
    truncated: bool,
}

/// 广度不限、深度和耗时受限的目录遍历；跳过重解析点（符号链接 / 目录联接）避免循环与越界统计。
fn folder_stats(path: &Path) -> FolderStats {
    let start = Instant::now();
    let mut stats = FolderStats::default();
    let mut stack = vec![(path.to_path_buf(), 0usize)];
    let mut visited = 0u64;
    'scan: while let Some((dir, depth)) = stack.pop() {
        if start.elapsed() > FOLDER_SCAN_BUDGET || visited >= FOLDER_SCAN_MAX_VISITED {
            stats.truncated = true;
            break;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries {
            if visited.is_multiple_of(64)
                && (start.elapsed() > FOLDER_SCAN_BUDGET || visited >= FOLDER_SCAN_MAX_VISITED)
            {
                stats.truncated = true;
                break 'scan;
            }
            let Ok(entry) = entry else { continue };
            let Ok(meta) = entry.metadata() else { continue };
            visited += 1;
            let is_reparse = meta.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0;
            if meta.is_dir() {
                if depth == 0 {
                    stats.top_dirs += 1;
                }
                if !is_reparse {
                    if depth < FOLDER_SCAN_MAX_DEPTH {
                        stack.push((entry.path(), depth + 1));
                    } else {
                        stats.truncated = true;
                    }
                }
            } else {
                if depth == 0 {
                    stats.top_files += 1;
                }
                if !is_reparse {
                    stats.total_bytes = stats.total_bytes.saturating_add(meta.len());
                }
            }
        }
    }
    stats
}

pub(super) fn render(ui: &mut Ui<'_>, rows: &[(String, String)], t: &Tokens) {
    ui.scroll().w_fill().h_fill().children(|ui| {
        ui.column().w_fill().gap(5).children(|ui| {
            for (key, value) in rows {
                ui.row().w_fill().items_start().gap(6).children(|ui| {
                    ui.text(key.as_str())
                        .w(56.0)
                        .text_size(font_px(9.0))
                        .text_color(t.muted);
                    ui.text(value.as_str())
                        .w_fill()
                        .text_size(font_px(10.0))
                        .text_color(t.text);
                });
            }
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::ui::preview::state::load;

    #[test]
    fn directory_card_reports_items_and_size() {
        let dir = std::env::temp_dir().join(format!("rt-preview-dir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("a.txt"), b"12345").unwrap();
        std::fs::write(dir.join("sub").join("b.bin"), vec![0u8; 1024]).unwrap();
        let state = load(&dir);
        match state.body {
            PreviewBody::Info { rows } => {
                let row = |key: &str| {
                    rows.iter()
                        .find(|(k, _)| k == key)
                        .map(|(_, v)| v.clone())
                        .unwrap_or_default()
                };
                assert_eq!(row("类型"), "文件夹");
                assert_eq!(row("直接子项"), "1 个文件 · 1 个文件夹");
                assert!(row("大小").contains("1.0 KB"), "大小行：{}", row("大小"));
                assert!(!row("修改时间").is_empty());
            }
            _ => panic!("文件夹应显示信息卡"),
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn missing_path_shows_card() {
        let path = std::env::temp_dir().join("rt-preview-no-such-file-000000");
        let _ = std::fs::remove_file(&path);
        let state = load(&path);
        match state.body {
            PreviewBody::Info { rows } => {
                assert!(
                    rows.iter()
                        .any(|(k, v)| k == "说明" && v.contains("不存在"))
                );
            }
            _ => panic!("缺失路径应显示信息卡"),
        }
    }
}
