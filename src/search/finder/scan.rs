//! 索引排除规则（`SKIP_NAMES`、`%WINDIR%`、`CACHEDIR.TAG`、用户 glob 规则）、
//! 索引缓存目录与无缓存时的常用目录快速兜底扫描。
//!
//! 对照 `rustyfiles/crates/rf-win/src/nameindex.rs` 的排除策略实现。

use std::path::{Component, Path, PathBuf};

use super::FileEntry;
use super::matcher::glob_match;

const MAX_FILES: usize = 20_000;
const MAX_DEPTH: usize = 4;

/// 内置跳过的目录名（小写）：对齐 `rustyfiles::SKIP_NAMES`。
/// 目录本身仍会被列入索引（便于按名找到），但不会递归进入。
pub const SKIP_NAMES: &[&str] = &[
    "appdata",
    "node_modules",
    ".git",
    "$recycle.bin",
    "system volume information",
    "__pycache__",
    ".cargo",
    ".rustup",
    ".gradle",
    ".nuget",
];

/// 按索引根生效的排除规则（`SKIP_NAMES` + `%WINDIR%` + `CACHEDIR.TAG` + 用户模式）。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ExcludeRules {
    /// 用户配置的规则（已去除空白并统一为小写、`\` 分隔）。
    pub patterns: Vec<String>,
}

impl ExcludeRules {
    pub fn from_patterns(raw_patterns: &[String]) -> Self {
        let mut patterns = Vec::new();
        for raw in raw_patterns {
            let cleaned = raw
                .trim()
                .trim_end_matches(['\\', '/'])
                .replace('/', "\\")
                .to_lowercase();
            if !cleaned.is_empty() && !patterns.contains(&cleaned) {
                patterns.push(cleaned);
            }
        }
        Self { patterns }
    }

    /// 按规则判断是否应跳过进入 `dir`（不触盘检查 `CACHEDIR.TAG`）。
    ///
    /// 注意：只检查严格位于 `root` 之下的相对目录，绝不因 `root` 自身或其祖先
    /// 位于 `%TEMP%` 等路径下而拒绝扫描显式指定的根目录。
    pub fn skipped_dir_by_rule(&self, root: &Path, dir: &Path) -> bool {
        let Ok(rel) = dir.strip_prefix(root) else {
            return false;
        };
        if rel.as_os_str().is_empty() {
            return false;
        }
        let mut rel_wrapped = String::from("\\");
        for comp in rel.components() {
            let Component::Normal(os_name) = comp else {
                continue;
            };
            let seg = os_name.to_string_lossy().to_lowercase();
            if is_always_excluded_dir_for_index(&seg) || is_noise_dir(&seg) {
                return true;
            }
            rel_wrapped.push_str(&seg);
            rel_wrapped.push('\\');
        }
        if rel_wrapped.contains("\\go\\pkg\\mod\\")
            || rel_wrapped.contains("\\package cache\\")
            || rel_wrapped.contains("\\programdata\\microsoft\\windows defender\\")
            || rel_wrapped.contains("\\program files\\windowsapps\\")
        {
            return true;
        }
        let Some(name) = dir.file_name().map(|n| n.to_string_lossy().to_lowercase()) else {
            return false;
        };
        if name == "windows"
            && std::env::var_os("WINDIR").is_some_and(|w| {
                Path::new(&w).eq(dir)
                    || w.to_string_lossy()
                        .eq_ignore_ascii_case(&dir.to_string_lossy())
            })
        {
            return true;
        }
        if !self.patterns.is_empty() && self.matches_pattern(dir, &name) {
            return true;
        }
        false
    }

    /// 判断目录是否应跳过递归进入（含 `CACHEDIR.TAG` 探测）。
    pub fn skipped_dir(&self, root: &Path, dir: &Path) -> bool {
        self.skipped_dir_by_rule(root, dir) || dir.join("CACHEDIR.TAG").exists()
    }

    /// 判断普通文件是否命中用户自定义排除规则。
    pub fn excluded_file(&self, path: &Path, name: &str) -> bool {
        if self.patterns.is_empty() {
            return false;
        }
        self.matches_pattern(path, &name.to_lowercase())
    }

    /// 判断 `dir` 自身或其任意严格祖先（低于 `root`）是否为跳过目录。
    pub fn inside_skipped(&self, root: &Path, dir: &Path) -> bool {
        for anc in dir.ancestors() {
            if anc == root {
                break;
            }
            if !anc.starts_with(root) {
                break;
            }
            if self.skipped_dir(root, anc) {
                return true;
            }
        }
        false
    }

    fn matches_pattern(&self, path: &Path, name_lower: &str) -> bool {
        let path_text = path
            .to_string_lossy()
            .trim_end_matches(['\\', '/'])
            .replace('/', "\\")
            .to_lowercase();
        for pattern in &self.patterns {
            let hit = if pattern.contains('\\') || pattern.contains(':') {
                path_text == *pattern || glob_match(pattern, &path_text)
            } else {
                glob_match(pattern, name_lower)
            };
            if hit {
                return true;
            }
        }
        false
    }
}

/// 索引缓存目录：`%APPDATA%\rutools\index`（每个卷一个 `.rfidx` + 可选 `.rfpos`）。
pub(super) fn index_cache_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("rutools")
        .join("index")
}

pub(super) fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// 供索引扫描使用的内置排除目录名判定：排除单纯 `"windows"`（由 `%WINDIR%` 精确比对处理，避免误伤项目子目录）。
fn is_always_excluded_dir_for_index(lower: &str) -> bool {
    lower != "windows" && is_always_excluded_dir_lower(lower)
}

fn is_always_excluded_dir_lower(lower: &str) -> bool {
    SKIP_NAMES.contains(&lower)
        || matches!(
            lower,
            "windows"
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
                | ".pnpm"
                | ".bun"
                | ".npm"
                | ".npm-cache"
                | ".yarn"
                | ".yarn-cache"
                | ".m2"
                | ".ivy2"
                | ".sbt"
                | ".cache"
                | "site-packages"
                | "bower_components"
                | "recovery"
                | "perflogs"
                | "config.msi"
                | "msocache"
                | "windows defender"
        )
}

/// 供 `winsearch.rs`、`everything.rs` 与兜底扫描使用的内置排除目录名判定。
pub(crate) fn is_always_excluded_dir(name: &str) -> bool {
    is_always_excluded_dir_lower(&name.to_ascii_lowercase())
}

fn is_noise_dir(name: &str) -> bool {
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

/// 无缓存首次建索引期间的快速兜底扫描（桌面 / 文档 / 下载，最多 2 万条、深度 4）。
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
        let rules = ExcludeRules::from_patterns(&[
            "*.tmp".to_string(),
            "node_modules".to_string(),
            r"*\cache\*".to_string(),
        ]);
        assert!(rules.excluded_file(Path::new(r"C:\x\a.tmp"), "a.tmp"));
        assert!(rules.excluded_file(Path::new(r"C:\x\node_modules"), "node_modules"));
        assert!(!rules.excluded_file(Path::new(r"C:\x\a.txt"), "a.txt"));
        assert!(rules.excluded_file(Path::new(r"D:\Cache\x.dat"), "x.dat"));
        assert!(rules.skipped_dir_by_rule(Path::new(r"C:\"), Path::new(r"C:\proj\node_modules")));
        assert!(!rules.skipped_dir_by_rule(
            Path::new(r"C:\Users\me\AppData\Local\Temp\rt-root"),
            Path::new(r"C:\Users\me\AppData\Local\Temp\rt-root")
        ));
    }

    #[test]
    fn cachedir_tag_marks_directory_as_skipped() {
        let root = std::env::temp_dir().join(format!("rt-cachedir-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let custom = root.join("custom_cache_dir");
        std::fs::create_dir_all(&custom).unwrap();
        let rules = ExcludeRules::default();
        assert!(!rules.skipped_dir(&root, &custom));
        std::fs::write(custom.join("CACHEDIR.TAG"), b"Signature: 8a477f59").unwrap();
        assert!(rules.skipped_dir(&root, &custom));
        assert!(!rules.skipped_dir(&root, &root));
        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn skipped_dir_by_rule_excludes_package_and_build_caches_without_blocking_root() {
        let rules = ExcludeRules::default();
        let root = Path::new(r"C:\Users\me\AppData\Local\Temp\rt-root");
        assert!(!rules.skipped_dir_by_rule(root, &root.join("docs")));
        assert!(!rules.skipped_dir_by_rule(root, &root.join(r"projects\windows")));

        let drive = Path::new(r"D:\");
        for rel in [
            r".pnpm-store",
            r".pnpm-store\v10",
            r".bun\install",
            r"proj\target",
            r"proj\dist",
            r"proj\build",
            r"proj\cache",
            r"proj\logs",
            r"python\Lib\site-packages",
            r"go\pkg\mod",
            r"Program Files\WindowsApps",
        ] {
            assert!(
                rules.skipped_dir_by_rule(drive, &drive.join(rel)),
                "目录应被排除: {rel}"
            );
        }
    }

    #[test]
    fn always_excluded_path_catches_nested_and_slash_variants() {
        for blocked in [
            r"C:\Users\me\AppData\Local\Temp\a.txt",
            "C:/Users/me/AppData/Roaming/cfg.json",
            r"C:\Users\me\AppData",
            r"D:\proj\node_modules\pkg\index.js",
            r"D:\proj\.git\HEAD",
            r"C:\$Recycle.Bin\S-1-5\deleted.txt",
            r"D:\System Volume Information\IndexerVolumeGuid",
            r"D:\py\__pycache__\mod.pyc",
            r"C:\Users\me\.cargo\registry\src\a.rs",
            r"C:\Users\me\.rustup\toolchains\stable\bin\rustc.exe",
            r"C:\Users\me\.gradle\caches\a.jar",
            r"C:\Users\me\.nuget\packages\pkg\a.dll",
        ] {
            assert!(
                is_always_excluded_path(Path::new(blocked)),
                "路径应被始终排除: {blocked}"
            );
        }
        assert!(!is_always_excluded_path(Path::new(
            r"D:\workspase\rutools\src\main.rs"
        )));
    }
}
