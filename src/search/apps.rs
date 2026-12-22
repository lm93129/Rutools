//! 应用索引：开始菜单快捷方式、注册表 App Paths、PATH 可执行文件，
//! 以及后台补齐的 `Get-StartApps` 列表（含 UWP 应用）。
//!
//! 同步部分只扫开始菜单与 App Paths（几十毫秒）；PATH 与 Get-StartApps 在后台线程完成，
//! 结果通过 channel 回到主线程合并，启动过程不等它们。

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::mpsc::{self, Receiver};

use cpui::Bitmap;

use crate::platform;
use crate::search::{self, Pinyin};

/// 应用怎么启动。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Target {
    /// 开始菜单里的 .lnk：直接交给 ShellExecute。
    Shortcut(PathBuf),
    /// 可执行文件全路径。
    Exe(PathBuf),
    /// `shell:AppsFolder\<AppID>` 解析名（UWP 与部分商店应用）。
    ShellParse(String),
}

/// 一个可启动的应用。
#[derive(Clone, Debug)]
pub struct App {
    pub name: String,
    pub name_lower: String,
    pub target: Target,
    pub pinyin: Option<Pinyin>,
    /// 来源，用于结果副标题。
    pub source: &'static str,
    /// 图标（后台线程按需解码，PATH 里的可执行文件不取）。
    pub icon: Option<Bitmap>,
    /// 是否已经尝试过取图标（包括「取不到」的负结果，避免每次启动重试）。
    pub icon_checked: bool,
}

impl App {
    fn new(name: String, target: Target, source: &'static str) -> Self {
        let name_lower = name.to_lowercase();
        let pinyin = search::pinyin_of(&name);
        Self {
            name,
            name_lower,
            target,
            pinyin,
            source,
            icon: None,
            icon_checked: false,
        }
    }

    /// 返回应用的本地可执行文件或快捷方式路径（纯 UWP 应用返回 None）。
    pub fn path(&self) -> Option<&Path> {
        match &self.target {
            Target::Shortcut(path) | Target::Exe(path) => Some(path.as_path()),
            Target::ShellParse(id)
                if id.contains(":\\") && id.to_ascii_lowercase().ends_with(".exe") =>
            {
                Some(Path::new(id))
            }
            Target::ShellParse(_) => None,
        }
    }

    /// 启动应用；`as_admin` 走 UAC 提权。
    pub fn launch(&self, as_admin: bool) -> bool {
        match &self.target {
            Target::Shortcut(path) | Target::Exe(path) => {
                platform::shell_execute(path.as_os_str(), None, as_admin)
            }
            Target::ShellParse(id) => {
                if id.contains(":\\") && id.to_ascii_lowercase().ends_with(".exe") {
                    return platform::shell_execute(OsStr::new(id), None, as_admin);
                }
                let arg = format!("shell:AppsFolder\\{id}");
                platform::shell_execute(OsStr::new("explorer.exe"), Some(OsStr::new(&arg)), false)
            }
        }
    }
}

/// 图标缓存文件标识与版本。
const ICON_MAGIC: &[u8; 8] = b"RTIC0001";

/// 后台图标线程的消息。
enum IconMsg {
    Batch(Vec<(String, Bitmap)>),
    Done,
}

/// 应用索引与后台补齐通道。
pub struct AppIndex {
    pub apps: Vec<App>,
    pending: Option<Receiver<Vec<App>>>,
    icon_pending: Option<Receiver<IconMsg>>,
}

impl AppIndex {
    /// 同步扫描开始菜单与 App Paths，同时启动后台补齐线程。
    pub fn build() -> Self {
        let mut index = Self {
            apps: Vec::new(),
            pending: None,
            icon_pending: None,
        };
        index.add_many(load_cache());
        index.add_many(start_menu_apps());
        index.add_many(app_path_apps());
        index.apply_icon_cache();
        index.spawn_refresh();
        index.spawn_icons();
        index
    }

    /// 合并一批应用，按名字去重（先来的优先）。
    pub fn add_many(&mut self, apps: Vec<App>) {
        let mut names: HashSet<String> = self.apps.iter().map(|a| key(&a.name)).collect();
        for app in apps {
            let k = key(&app.name);
            if names.insert(k) {
                self.apps.push(app);
            }
        }
        self.apps.sort_by(|a, b| a.name_lower.cmp(&b.name_lower));
    }

    fn spawn_refresh(&mut self) {
        if self.pending.is_some() {
            return;
        }
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        std::thread::spawn(move || {
            let mut apps = path_apps();
            apps.extend(start_apps());
            let _ = tx.send(apps);
        });
    }

    /// 每帧调用：后台补齐的应用与图标到达时合并并返回 true。
    pub fn poll(&mut self) -> bool {
        let mut changed = false;
        if let Some(rx) = &self.pending
            && let Ok(apps) = rx.try_recv()
        {
            self.pending = None;
            self.add_many(apps);
            save_cache(&self.apps);
            changed = true;
        }
        if let Some(rx) = self.icon_pending.take() {
            let mut disconnected = false;
            let mut finished = false;
            loop {
                match rx.try_recv() {
                    Ok(IconMsg::Batch(batch)) => {
                        let mut icons: HashMap<String, Bitmap> = batch
                            .into_iter()
                            .map(|(name, icon)| (key(&name), icon))
                            .collect();
                        for app in &mut self.apps {
                            if let Some(icon) = icons.remove(&key(&app.name)) {
                                app.icon = Some(icon);
                                app.icon_checked = true;
                                changed = true;
                            }
                        }
                    }
                    Ok(IconMsg::Done) => {
                        finished = true;
                    }
                    Err(std::sync::mpsc::TryRecvError::Empty) => break,
                    Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                        disconnected = true;
                        break;
                    }
                }
            }
            if finished {
                // 没取到图标的也在缓存里记一条「已尝试」，下次启动不再重算。
                for app in &mut self.apps {
                    if app.source != "PATH" {
                        app.icon_checked = true;
                    }
                }
            }
            if finished || disconnected {
                save_icons(&self.apps);
                // 外壳枚举会临时把工作集顶上去，完成后让系统回收。
                crate::platform::trim_working_set();
            } else {
                self.icon_pending = Some(rx);
            }
        }
        changed
    }

    /// 每个应用的目标作为缓存 key 的一部分：exe 被移动后旧图标自动失效。
    fn apply_icon_cache(&mut self) {
        let cache = load_icons();
        if cache.is_empty() {
            return;
        }
        for app in &mut self.apps {
            if let Some(value) = cache.get(&icon_key(app)) {
                app.icon = value.clone();
                app.icon_checked = true;
            }
        }
    }

    /// 后台补齐缺失的图标：先一次枚举 AppsFolder（UWP + 商店应用），
    /// 再按 exe / 快捷方式逐个提取；PATH 里的可执行文件跳过。
    fn spawn_icons(&mut self) {
        if self.icon_pending.is_some() {
            return;
        }
        let needs: Vec<(String, Target)> = self
            .apps
            .iter()
            .filter(|app| app.source != "PATH" && !app.icon_checked)
            .map(|app| (app.name.clone(), app.target.clone()))
            .collect();
        if needs.is_empty() {
            return;
        }
        let wanted: HashSet<String> = needs.iter().map(|(name, _)| key(name)).collect();
        let need_shell = needs
            .iter()
            .any(|(_, target)| matches!(target, Target::ShellParse(_)));
        let (tx, rx) = mpsc::channel();
        self.icon_pending = Some(rx);
        std::thread::spawn(move || {
            let mut covered: HashSet<String> = HashSet::new();
            let mut batch = Vec::new();
            // 只有还缺 ShellParse 应用图标时才枚举 AppsFolder（它要花几百毫秒）。
            let folder_icons = if need_shell {
                crate::platform::apps_folder_icons(28, |name| wanted.contains(&key(name)))
            } else {
                Vec::new()
            };
            for (name, (width, height, rgba)) in folder_icons {
                let k = key(&name);
                if !wanted.contains(&k) || covered.contains(&k) {
                    continue;
                }
                if let Some(icon) = Bitmap::from_rgba(width, height, rgba) {
                    covered.insert(k);
                    batch.push((name, icon));
                    if batch.len() >= 32
                        && tx.send(IconMsg::Batch(std::mem::take(&mut batch))).is_err()
                    {
                        return;
                    }
                }
            }
            for (name, target) in needs {
                let k = key(&name);
                if covered.contains(&k) {
                    continue;
                }
                if let Some(icon) = icon_for(&target) {
                    batch.push((name, icon));
                    if batch.len() >= 32
                        && tx.send(IconMsg::Batch(std::mem::take(&mut batch))).is_err()
                    {
                        return;
                    }
                }
            }
            if !batch.is_empty() {
                let _ = tx.send(IconMsg::Batch(batch));
            }
            let _ = tx.send(IconMsg::Done);
        });
    }

    /// 已经拿到图标的应用数（自检用）。
    pub fn icon_count(&self) -> usize {
        self.apps.iter().filter(|app| app.icon.is_some()).count()
    }

    /// 已经尝试过取图标的非 PATH 应用数（自检用）。
    pub fn icon_checked_count(&self) -> usize {
        self.apps
            .iter()
            .filter(|app| app.source != "PATH" && app.icon_checked)
            .count()
    }
}

/// 给一个启动目标取图标。
fn icon_for(target: &Target) -> Option<Bitmap> {
    match target {
        Target::Shortcut(path) | Target::Exe(path) => icon_from_path(path.as_os_str()),
        Target::ShellParse(id) => {
            if id.contains(":\\") && id.to_ascii_lowercase().ends_with(".exe") {
                icon_from_path(OsStr::new(id))
            } else {
                // 非 exe 的 UWP / 商店应用图标改由后台 `apps_folder_icons` 按显示名批量补齐。
                None
            }
        }
    }
}

fn icon_cache_path() -> PathBuf {
    appdata_dir().join("icons.bin")
}

/// 图标缓存 key：应用名 + 目标路径（目标变了，旧图标自然失效）。
fn icon_key(app: &App) -> String {
    format!("{}\t{}", key(&app.name), target_key(&app.target))
}

fn target_key(target: &Target) -> String {
    match target {
        Target::Shortcut(path) | Target::Exe(path) => path.to_string_lossy().into_owned(),
        Target::ShellParse(id) => format!("shell:{id}"),
    }
}

fn load_icons() -> HashMap<String, Option<Bitmap>> {
    let Ok(bytes) = std::fs::read(icon_cache_path()) else {
        return HashMap::new();
    };
    let Some(magic) = bytes.get(0..8) else {
        return HashMap::new();
    };
    if magic != ICON_MAGIC {
        return HashMap::new();
    }
    let mut at = 8usize;
    let Some(raw) = bytes.get(at..at + 4) else {
        return HashMap::new();
    };
    let count = u32::from_le_bytes(raw.try_into().unwrap_or([0; 4])) as usize;
    at += 4;
    let mut out = HashMap::new();
    for _ in 0..count.min(4096) {
        let Some(raw) = bytes.get(at..at + 2) else {
            break;
        };
        let key_len = u16::from_le_bytes(raw.try_into().unwrap_or([0; 2])) as usize;
        at += 2;
        let Some(raw) = bytes.get(at..at + key_len) else {
            break;
        };
        let Ok(key) = std::str::from_utf8(raw) else {
            break;
        };
        let key = key.to_string();
        at += key_len;
        let Some(raw) = bytes.get(at..at + 4) else {
            break;
        };
        let width = u16::from_le_bytes([raw[0], raw[1]]) as u32;
        let height = u16::from_le_bytes([raw[2], raw[3]]) as u32;
        at += 4;
        if width == 0 || height == 0 {
            out.insert(key, None);
            continue;
        }
        let pixel_bytes = width as usize * height as usize * 4;
        let Some(pixels) = bytes.get(at..at + pixel_bytes) else {
            break;
        };
        at += pixel_bytes;
        if let Some(bitmap) = Bitmap::from_rgba(width, height, pixels.to_vec()) {
            out.insert(key, Some(bitmap));
        }
    }
    out
}

fn save_icons(apps: &[App]) {
    let with_icons: Vec<&App> = apps
        .iter()
        .filter(|app| app.icon.is_some() || app.icon_checked)
        .collect();
    if with_icons.is_empty() {
        return;
    }
    let mut out = Vec::with_capacity(16 + with_icons.len() * 3200);
    out.extend_from_slice(ICON_MAGIC);
    out.extend_from_slice(&(with_icons.len() as u32).to_le_bytes());
    for app in with_icons {
        let key = icon_key(app);
        let key_bytes = key.as_bytes();
        let key_len = key_bytes.len().min(u16::MAX as usize);
        out.extend_from_slice(&(key_len as u16).to_le_bytes());
        out.extend_from_slice(&key_bytes[..key_len]);
        match app.icon.as_ref() {
            Some(icon) => {
                let (width, height) = icon.size();
                out.extend_from_slice(&(width as u16).to_le_bytes());
                out.extend_from_slice(&(height as u16).to_le_bytes());
                out.extend_from_slice(icon.rgba());
            }
            None => {
                // 0×0 表示「已尝试，但没有图标」。
                out.extend_from_slice(&0u16.to_le_bytes());
                out.extend_from_slice(&0u16.to_le_bytes());
            }
        }
    }
    let path = icon_cache_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let tmp = path.with_extension("tmp");
    if std::fs::write(&tmp, &out).is_ok() {
        let _ = std::fs::remove_file(&path);
        let _ = std::fs::rename(&tmp, &path);
    }
}

fn icon_from_path(path: &OsStr) -> Option<Bitmap> {
    let (width, height, rgba) = crate::platform::file_icon(path, 28)?;
    Bitmap::from_rgba(width, height, rgba)
}

fn key(name: &str) -> String {
    name.chars()
        .filter(|c| !c.is_whitespace())
        .collect::<String>()
        .to_lowercase()
}

fn appdata_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("rutools")
}

fn cache_path() -> PathBuf {
    appdata_dir().join("apps.tsv")
}

fn cache_line(app: &App) -> Option<String> {
    match &app.target {
        Target::ShellParse(id) => Some(format!("startapp\t{}\t{}", clean(&app.name), clean(id))),
        _ => None,
    }
}

fn clean(text: &str) -> String {
    text.replace(['\t', '\n', '\r'], " ")
}

fn load_cache() -> Vec<App> {
    let Ok(text) = std::fs::read_to_string(cache_path()) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for line in text.lines() {
        let mut parts = line.splitn(3, '\t');
        if parts.next() != Some("startapp") {
            continue;
        }
        let (Some(name), Some(id)) = (parts.next(), parts.next()) else {
            continue;
        };
        if !name.trim().is_empty() && !id.trim().is_empty() {
            out.push(App::new(
                name.to_string(),
                Target::ShellParse(id.to_string()),
                "开始菜单",
            ));
        }
    }
    out
}

fn save_cache(apps: &[App]) {
    let mut text = String::new();
    for app in apps {
        if let Some(line) = cache_line(app) {
            text.push_str(&line);
            text.push('\n');
        }
    }
    let path = cache_path();
    if let Some(parent) = path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    let _ = std::fs::write(path, text);
}

/// 开始菜单里的 .lnk（系统级 + 用户级）。
fn start_menu_apps() -> Vec<App> {
    let mut dirs = Vec::new();
    if let Some(program_data) = std::env::var_os("ProgramData") {
        dirs.push(
            PathBuf::from(program_data)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs"),
        );
    }
    if let Some(appdata) = std::env::var_os("APPDATA") {
        dirs.push(
            PathBuf::from(appdata)
                .join("Microsoft")
                .join("Windows")
                .join("Start Menu")
                .join("Programs"),
        );
    }
    let mut out = Vec::new();
    for dir in dirs {
        collect_shortcuts(&dir, 0, &mut out);
    }
    out
}

fn collect_shortcuts(dir: &Path, depth: usize, out: &mut Vec<App>) {
    if depth > 4 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().to_string();
        if name.starts_with('.') {
            continue;
        }
        let is_dir = entry.file_type().map(|t| t.is_dir()).unwrap_or(false);
        if is_dir {
            collect_shortcuts(&path, depth + 1, out);
            continue;
        }
        if !name.to_ascii_lowercase().ends_with(".lnk") {
            continue;
        }
        let lower = name.to_lowercase();
        if lower.contains("uninstall")
            || lower.contains("卸载")
            || lower.contains("帮助")
            || lower.contains("readme")
            || lower.contains("website")
        {
            continue;
        }
        let title = shortcut_title(&name, &path);
        if title.is_empty() {
            continue;
        }
        out.push(App::new(title, Target::Shortcut(path), "开始菜单"));
    }
}

fn shortcut_title(file_name: &str, path: &Path) -> String {
    let stem = file_name.trim_end_matches(".lnk");
    let stem = stem
        .trim_end_matches(" - 快捷方式")
        .trim_end_matches(" - Shortcut")
        .trim();
    if !stem.is_empty() {
        return stem.to_string();
    }
    path.file_stem()
        .map(|s| s.to_string_lossy().to_string())
        .unwrap_or_default()
}

/// 注册表 App Paths。
fn app_path_apps() -> Vec<App> {
    platform::app_paths()
        .into_iter()
        .map(|(name, path)| App::new(name, Target::Exe(path), "App Paths"))
        .collect()
}

/// PATH 目录里的 .exe（后台线程用，数量大，限制上限）。
fn path_apps() -> Vec<App> {
    let Some(path) = std::env::var_os("PATH") else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut seen = HashSet::new();
    for dir in std::env::split_paths(&path) {
        if out.len() >= 1500 {
            break;
        }
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if out.len() >= 1500 {
                break;
            }
            let file_name = entry.file_name().to_string_lossy().to_string();
            let lower = file_name.to_lowercase();
            if !lower.ends_with(".exe") || lower.starts_with("unins") {
                continue;
            }
            let stem = file_name.trim_end_matches(".exe").trim_end_matches(".EXE");
            if stem.is_empty() || !seen.insert(key(stem)) {
                continue;
            }
            out.push(App::new(
                stem.to_string(),
                Target::Exe(entry.path()),
                "PATH",
            ));
        }
    }
    out
}

/// 用 `Get-StartApps` 拿到开始菜单里的全部应用（含 UWP）。
fn start_apps() -> Vec<App> {
    let script = "[Console]::OutputEncoding=[Text.Encoding]::UTF8; Get-StartApps | ForEach-Object { $_.Name + [char]9 + $_.AppID }";
    let output = Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", script])
        .creation_flags(0x0800_0000)
        .output();
    let Ok(output) = output else {
        return Vec::new();
    };
    if !output.status.success() {
        return Vec::new();
    }
    let text = String::from_utf8_lossy(&output.stdout);
    let mut out = Vec::new();
    for line in text.lines() {
        let mut parts = line.splitn(2, '\t');
        let (Some(name), Some(id)) = (parts.next(), parts.next()) else {
            continue;
        };
        let name = name.trim();
        let id = id.trim();
        if name.is_empty() || id.is_empty() {
            continue;
        }
        out.push(App::new(
            name.to_string(),
            Target::ShellParse(id.to_string()),
            "开始菜单",
        ));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dedupes_by_name() {
        let mut index = AppIndex {
            apps: Vec::new(),
            pending: None,
            icon_pending: None,
        };
        index.add_many(vec![
            App::new("记事本".into(), Target::Exe(PathBuf::from("a.exe")), "PATH"),
            App::new(
                " 记事本 ".into(),
                Target::Exe(PathBuf::from("b.exe")),
                "PATH",
            ),
            App::new(
                "Notepad".into(),
                Target::Exe(PathBuf::from("c.exe")),
                "PATH",
            ),
        ]);
        assert_eq!(index.apps.len(), 2);
    }

    #[test]
    fn shortcut_title_strips_suffix() {
        let title = shortcut_title("微信 - 快捷方式.lnk", Path::new("x.lnk"));
        assert_eq!(title, "微信");
    }
}
