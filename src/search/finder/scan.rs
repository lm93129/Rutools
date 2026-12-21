//! 目录遍历、扫描根解析、排除规则（glob 与系统/缓存目录）与常用目录兜底扫描。

use std::path::{Component, Path, PathBuf};
use std::time::{Duration, Instant};

use crate::store::FileSettings;

use super::index::{FileIndex, IndexBuilder};
use super::{BuildStats, FileEntry};

const MAX_FILES: usize = 20_000;
const MAX_DEPTH: usize = 4;
pub(super) const INDEX_CAP: usize = 1_400_000;
pub(super) const CACHE_MAX_AGE_SECS: u64 = 21_600;

pub(super) fn index_cache_path() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("rutools")
        .join("file-index.bin")
}

pub(super) fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

struct ProgressReporter<F> {
    on_progress: F,
    last_report: Instant,
    last_entries: usize,
    last_touched: usize,
}

impl<F: FnMut(BuildStats)> ProgressReporter<F> {
    fn new(on_progress: F) -> Self {
        Self {
            on_progress,
            last_report: Instant::now(),
            last_entries: 0,
            last_touched: 0,
        }
    }

    fn emit(&mut self, builder: &IndexBuilder) {
        let stats = builder.stats();
        self.last_entries = stats.entries;
        self.last_touched = stats.skipped + stats.denied;
        self.last_report = Instant::now();
        (self.on_progress)(stats);
    }

    fn maybe_report(&mut self, builder: &IndexBuilder) {
        let entries = builder.len();
        let touched = builder.skipped + builder.denied;
        let elapsed = self.last_report.elapsed();
        let entries_advanced = entries > self.last_entries
            && (elapsed >= Duration::from_millis(60)
                || (entries - self.last_entries >= 4096 && elapsed >= Duration::from_millis(25)));
        let skipped_advanced =
            touched != self.last_touched && elapsed >= Duration::from_millis(120);
        if entries_advanced || skipped_advanced {
            self.emit(builder);
        }
    }

    fn flush(&mut self, builder: &IndexBuilder) {
        let touched = builder.skipped + builder.denied;
        if builder.len() != self.last_entries || touched != self.last_touched {
            self.emit(builder);
        }
    }
}

/// 建索引：按扫描设置取根目录，跳过系统 / 构建目录，结果写进紧凑结构。
pub(super) fn build_index(
    settings: &FileSettings,
    on_progress: impl FnMut(BuildStats),
) -> Option<(FileIndex, BuildStats)> {
    let mut builder = IndexBuilder::new();
    let roots = scan_roots(settings);
    if roots.is_empty() {
        return None;
    }
    let mut reporter = ProgressReporter::new(on_progress);
    let root_count = roots.len();
    for (idx, root) in roots.into_iter().enumerate() {
        let remaining_roots = (root_count - idx).max(1);
        let remaining_cap = INDEX_CAP.saturating_sub(builder.len());
        let quota = remaining_cap.div_ceil(remaining_roots);
        let root_limit = (builder.len() + quota).min(INDEX_CAP);
        walk(&root, &mut builder, &mut reporter, root_limit, settings);
        if builder.len() >= INDEX_CAP {
            break;
        }
    }
    if builder.len() == 0 {
        return None;
    }
    reporter.flush(&builder);
    let stats = builder.stats();
    Some((builder.finish(), stats))
}

pub fn drive_roots() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for letter in b'C'..=b'Z' {
        let root = PathBuf::from(format!("{}:\\", letter as char));
        if root.is_dir() {
            out.push(root);
        }
    }
    out
}

pub(super) fn scan_roots(settings: &FileSettings) -> Vec<PathBuf> {
    if settings.scopes.is_empty() {
        return drive_roots();
    }
    let mut out: Vec<PathBuf> = Vec::new();
    for scope in &settings.scopes {
        let trimmed = scope.trim();
        if trimmed.is_empty() {
            continue;
        }
        let path = PathBuf::from(trimmed);
        if path.is_dir() && !out.contains(&path) {
            out.push(path);
        }
    }
    out
}

fn walk<F: FnMut(BuildStats)>(
    root: &Path,
    builder: &mut IndexBuilder,
    reporter: &mut ProgressReporter<F>,
    limit: usize,
    settings: &FileSettings,
) {
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        if builder.len() >= INDEX_CAP || builder.len() >= limit {
            return;
        }
        if depth > 64 {
            builder.skipped += 1;
            reporter.maybe_report(builder);
            continue;
        }
        if is_skipped_under_root(root, &dir) {
            builder.skipped += 1;
            reporter.maybe_report(builder);
            continue;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            builder.denied += 1;
            reporter.maybe_report(builder);
            continue;
        };
        for entry in entries.flatten() {
            if builder.len() >= INDEX_CAP || builder.len() >= limit {
                return;
            }
            let name = entry.file_name().to_string_lossy().to_string();
            if name.is_empty() || (!settings.include_hidden && name.starts_with('.')) {
                continue;
            }
            let path = entry.path();
            let Ok(meta) = std::fs::symlink_metadata(&path) else {
                continue;
            };
            let attrs = std::os::windows::fs::MetadataExt::file_attributes(&meta);
            if attrs & 0x400 != 0 {
                continue;
            }
            if !settings.include_hidden && attrs & 0x6 != 0 {
                continue;
            }
            if is_excluded_path(&path, &name, &settings.excludes) {
                builder.skipped += 1;
                reporter.maybe_report(builder);
                continue;
            }
            let is_dir = meta.is_dir();
            if is_dir {
                if is_always_excluded_dir(&name)
                    || is_noise_dir(&name)
                    || is_skipped_under_root(root, &path)
                {
                    builder.skipped += 1;
                    reporter.maybe_report(builder);
                    continue;
                }
                builder.push(&path, true);
                stack.push((path, depth + 1));
            } else if meta.is_file() {
                builder.push(&path, false);
            }
            reporter.maybe_report(builder);
        }
    }
}

/// 排除规则：不含路径分隔符的模式只匹配文件名；含分隔符的匹配完整路径。
/// 规则大小写不敏感，支持 * 与 ?。
pub(super) fn is_excluded_path(path: &Path, name: &str, patterns: &[String]) -> bool {
    let path_text = path.to_string_lossy().replace('/', "\\").to_lowercase();
    let name_text = name.to_lowercase();
    for raw in patterns {
        let pattern = raw.trim().replace('/', "\\").to_lowercase();
        if pattern.is_empty() {
            continue;
        }
        let hit = if pattern.contains('\\') {
            glob_match(&pattern, &path_text)
        } else {
            glob_match(&pattern, &name_text)
        };
        if hit {
            return true;
        }
    }
    false
}

pub(crate) fn glob_match(pattern: &str, text: &str) -> bool {
    let p: Vec<char> = pattern.chars().collect();
    let s: Vec<char> = text.chars().collect();
    let (mut pi, mut si) = (0usize, 0usize);
    let mut star: Option<usize> = None;
    let mut star_si = 0usize;
    while si < s.len() {
        if pi < p.len() && (p[pi] == '?' || p[pi] == s[si]) {
            pi += 1;
            si += 1;
        } else if pi < p.len() && p[pi] == '*' {
            star = Some(pi);
            star_si = si;
            pi += 1;
        } else if let Some(star_pi) = star {
            pi = star_pi + 1;
            star_si += 1;
            si = star_si;
        } else {
            return false;
        }
    }
    while pi < p.len() && p[pi] == '*' {
        pi += 1;
    }
    pi == p.len()
}

/// 始终排除的系统目录与开发缓存目录（大小写不敏感，不受任何开关影响）。
pub(crate) fn is_always_excluded_dir(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "appdata"
            | "node_modules"
            | ".git"
            | "$recycle.bin"
            | "system volume information"
            | "__pycache__"
            | ".cargo"
            | ".rustup"
            | ".gradle"
            | ".nuget"
            | "windows"
            | "windows.old"
            | "winsxs"
            | "windowsapps"
            | "target"
            | "dist"
            | "build"
            | "obj"
            | "venv"
            | ".venv"
            | ".pytest_cache"
            | ".mypy_cache"
            | ".ruff_cache"
            | ".tox"
            | ".next"
            | ".nuxt"
            | ".parcel-cache"
            | ".turbo"
            | ".svelte-kit"
            | ".pnpm-store"
            | ".npm"
            | ".yarn"
            | ".m2"
            | ".ivy2"
            | ".sbt"
            | ".cache"
            | "recovery"
            | "perflogs"
            | "config.msi"
            | "msocache"
            | "windows defender"
    )
}

pub(super) fn is_noise_dir(name: &str) -> bool {
    matches!(
        name.to_ascii_lowercase().as_str(),
        "cache"
            | "caches"
            | "cachedata"
            | "code cache"
            | "gpucache"
            | "dawncache"
            | "crashpad"
            | "temp"
            | "tmp"
            | "logs"
    )
}

/// 路径是否命中始终排除规则（任一目录段命中或命中已知缓存/系统子路径）。
pub(crate) fn is_always_excluded_path(path: &Path) -> bool {
    for part in path.components() {
        if let Component::Normal(name) = part
            && let Some(name) = name.to_str()
            && (is_always_excluded_dir(name) || is_noise_dir(name))
        {
            return true;
        }
    }
    let normalized = path
        .to_string_lossy()
        .replace('/', "\\")
        .to_ascii_lowercase();
    let wrapped = if normalized.starts_with('\\') {
        normalized
    } else {
        format!("\\{normalized}")
    };
    wrapped.contains("\\go\\pkg\\mod")
        || wrapped.contains("\\site-packages")
        || wrapped.contains("\\package cache")
        || wrapped.contains("\\programdata\\microsoft\\windows defender")
        || wrapped.contains("\\program files\\windowsapps")
}

/// 在给定扫描根下检查 `path` 是否应跳过：
/// - 扫描根是盘符时，`strip_prefix(root)` 等价于整条相对路径，所有祖先与子目录均会受检；
/// - 显式指定子目录作为扫描根时，仅检查该根自身末级目录名及其下子路径，避免误拒位于 `%TEMP%` 下的目录。
fn is_skipped_under_root(root: &Path, path: &Path) -> bool {
    if let Some(root_name) = root.file_name().and_then(|n| n.to_str())
        && is_always_excluded_dir(root_name)
    {
        return true;
    }
    if let Ok(rel) = path.strip_prefix(root) {
        if rel.as_os_str().is_empty() {
            return false;
        }
        return is_always_excluded_path(rel);
    }
    is_always_excluded_path(path)
}

pub(super) fn is_skipped_for_settings(path: &Path, settings: &FileSettings) -> bool {
    if !settings.scopes.is_empty() {
        for raw in &settings.scopes {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            let root = Path::new(trimmed);
            if path.strip_prefix(root).is_ok() {
                return is_skipped_under_root(root, path);
            }
        }
    }
    is_always_excluded_path(path)
}

pub(super) fn scan_common_dirs() -> Vec<FileEntry> {
    let mut roots = Vec::new();
    if let Some(home) = std::env::var_os("USERPROFILE") {
        let home = PathBuf::from(home);
        for name in ["Desktop", "Documents", "Downloads"] {
            let dir = home.join(name);
            if dir.is_dir() {
                roots.push(dir);
            }
        }
    }
    let mut out = Vec::new();
    for root in roots {
        walk_fallback(&root, 0, &mut out);
        if out.len() >= MAX_FILES {
            break;
        }
    }
    out
}

fn walk_fallback(dir: &Path, depth: usize, out: &mut Vec<FileEntry>) {
    if depth > MAX_DEPTH || out.len() >= MAX_FILES {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        if out.len() >= MAX_FILES {
            return;
        }
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') || is_always_excluded_dir(&name) || is_noise_dir(&name) {
            continue;
        }
        let path = entry.path();
        if is_always_excluded_path(&path) {
            continue;
        }
        let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
        if let Some(file) = FileEntry::new(path.clone(), is_dir) {
            out.push(file);
        }
        if is_dir {
            walk_fallback(&path, depth + 1, out);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excludes_match_name_or_full_path_globs() {
        let patterns = vec!["*.tmp".to_string(), "node_modules".to_string()];
        assert!(is_excluded_path(
            Path::new("C:\\x\\a.tmp"),
            "a.tmp",
            &patterns
        ));
        assert!(is_excluded_path(
            Path::new("C:\\x\\node_modules"),
            "node_modules",
            &patterns
        ));
        assert!(!is_excluded_path(
            Path::new("C:\\x\\a.txt"),
            "a.txt",
            &patterns
        ));
        let path_rule = vec!["*\\cache\\*".to_string()];
        assert!(is_excluded_path(
            Path::new("D:\\Cache\\x.dat"),
            "x.dat",
            &path_rule
        ));
        assert!(glob_match("a?c*", "abcdef"));
        assert!(!glob_match("a?c", "abcdef"));
    }

    #[test]
    fn scan_settings_limit_scope_and_excludes() {
        let dir = std::env::temp_dir().join(format!("rt-scan-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("sub")).unwrap();
        std::fs::write(dir.join("a.txt"), "a").unwrap();
        std::fs::write(dir.join("b.tmp"), "b").unwrap();
        std::fs::write(dir.join("sub").join("c.txt"), "c").unwrap();
        std::fs::write(dir.join(".hidden.txt"), "h").unwrap();
        let settings = FileSettings {
            scopes: vec![dir.to_string_lossy().to_string()],
            excludes: vec!["*.tmp".to_string()],
            include_hidden: false,
        };
        let index = build_index(&settings, |_| {}).unwrap().0;
        assert!(index.search("c.", 5).iter().any(|(f, _)| f.name == "c.txt"));
        assert!(index.search("b.", 5).is_empty());
        assert!(index.search("hidden", 5).is_empty());
        let mut open = settings.clone();
        open.include_hidden = true;
        let index = build_index(&open, |_| {}).unwrap().0;
        assert!(
            index
                .search("hidden", 5)
                .iter()
                .any(|(f, _)| f.name == ".hidden.txt")
        );
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn always_excludes_appdata_and_dev_cache_dirs() {
        let dir = std::env::temp_dir().join(format!("rt-always-excl-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(dir.join("docs")).unwrap();
        std::fs::write(dir.join("docs").join("keep_me.txt"), "ok").unwrap();

        let excluded_dirs = [
            "AppData",
            "node_modules",
            ".git",
            "$Recycle.Bin",
            "System Volume Information",
            "__pycache__",
            ".cargo",
            ".rustup",
            ".gradle",
            ".nuget",
        ];
        for (i, folder) in excluded_dirs.iter().enumerate() {
            let sub = dir.join(folder);
            std::fs::create_dir_all(&sub).unwrap();
            std::fs::write(sub.join(format!("secret_{i}.txt")), "skip").unwrap();
        }

        for include_hidden in [false, true] {
            let settings = FileSettings {
                scopes: vec![dir.to_string_lossy().to_string()],
                excludes: Vec::new(),
                include_hidden,
            };
            let index = build_index(&settings, |_| {}).unwrap().0;
            assert!(
                index
                    .search("keep_me", 5)
                    .iter()
                    .any(|(f, _)| f.name == "keep_me.txt")
            );
            assert!(
                index.search("secret_", 20).is_empty(),
                "include_hidden={include_hidden} 时不应索引任何始终排除目录中的文件"
            );
        }
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn always_excluded_path_catches_nested_and_slash_variants() {
        for blocked in [
            "C:\\Users\\me\\AppData\\Local\\Temp\\a.txt",
            "C:/Users/me/AppData/Roaming/cfg.json",
            "C:\\Users\\me\\AppData",
            "D:\\proj\\node_modules\\pkg\\index.js",
            "D:\\proj\\.git\\HEAD",
            "C:\\$Recycle.Bin\\S-1-5\\deleted.txt",
            "D:\\System Volume Information\\IndexerVolumeGuid",
            "D:\\py\\__pycache__\\mod.pyc",
            "C:\\Users\\me\\.cargo\\registry\\src\\a.rs",
            "C:\\Users\\me\\.rustup\\toolchains\\stable\\bin\\rustc.exe",
            "C:\\Users\\me\\.gradle\\caches\\a.jar",
            "C:\\Users\\me\\.nuget\\packages\\pkg\\a.dll",
        ] {
            assert!(
                is_always_excluded_path(Path::new(blocked)),
                "路径应被始终排除: {blocked}"
            );
        }
        assert!(!is_always_excluded_path(Path::new(
            "D:\\workspase\\rutools\\src\\main.rs"
        )));
    }

    #[test]
    fn build_index_reports_progress_for_small_directory() {
        let dir = std::env::temp_dir().join(format!("rt-small-progress-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        for i in 0..5 {
            std::fs::write(dir.join(format!("file_{i}.txt")), "ok").unwrap();
        }
        let settings = FileSettings {
            scopes: vec![dir.to_string_lossy().to_string()],
            excludes: Vec::new(),
            include_hidden: false,
        };
        let mut reports = Vec::new();
        let (_, stats) = build_index(&settings, |s| reports.push(s)).unwrap();
        let _ = std::fs::remove_dir_all(&dir);
        assert!(
            reports.iter().any(|s| s.entries > 0),
            "小目录扫描结束前也应上报至少一次有效进度"
        );
        assert_eq!(reports.last().map(|s| s.entries), Some(stats.entries));
    }
}
