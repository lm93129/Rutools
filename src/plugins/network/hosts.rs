//! Hosts 切换插件：保留多套方案，写入系统 hosts 前校验并备份。

use std::fs;
use std::path::PathBuf;
use std::time::{SystemTime, UNIX_EPOCH};

use cpui::{Color, Ui};

use crate::theme::{Tokens, font_px};

const DEFAULT_SYSTEM_HOSTS: &str = r"C:\Windows\System32\drivers\etc\hosts";

const TEMPLATE: &str = "# rutools Hosts 方案\n# 一行一条：IP 主机名\n127.0.0.1 localhost\n";

#[derive(Clone)]
struct Profile {
    name: String,
    path: PathBuf,
    content: String,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Selected {
    System,
    Profile(usize),
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum StatusKind {
    Info,
    Ok,
    Error,
}

pub struct HostsState {
    system_path: PathBuf,
    profiles_dir: PathBuf,
    profiles: Vec<Profile>,
    selected: Selected,
    draft: String,
    status: String,
    status_kind: StatusKind,
    needs_admin: bool,
    dirty: bool,
    restart_requested: bool,
}

impl HostsState {
    pub fn new() -> Self {
        let system = std::env::var_os("RUTOOLS_HOSTS_PATH")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(DEFAULT_SYSTEM_HOSTS));
        let dir = std::env::var_os("RUTOOLS_HOSTS_DIR")
            .map(PathBuf::from)
            .unwrap_or_else(|| appdata_dir().join("hosts"));
        Self::with_paths(system, dir)
    }

    /// 便于测试：显式指定系统 hosts 与方案目录。
    pub fn with_paths(system_path: PathBuf, profiles_dir: PathBuf) -> Self {
        let mut state = Self {
            system_path,
            profiles_dir,
            profiles: Vec::new(),
            selected: Selected::System,
            draft: String::new(),
            status: String::new(),
            status_kind: StatusKind::Info,
            needs_admin: false,
            dirty: false,
            restart_requested: false,
        };
        state.reload();
        state
    }

    pub fn restart_requested(&self) -> bool {
        self.restart_requested
    }

    pub fn clear_restart_request(&mut self) {
        self.restart_requested = false;
    }

    fn reload(&mut self) {
        let _ = fs::create_dir_all(&self.profiles_dir);
        self.profiles.clear();
        if let Ok(entries) = fs::read_dir(&self.profiles_dir) {
            let mut profiles: Vec<Profile> = entries
                .flatten()
                .filter_map(|entry| {
                    let path = entry.path();
                    if path.extension().and_then(|e| e.to_str()) != Some("hosts") {
                        return None;
                    }
                    let name = path.file_stem()?.to_string_lossy().to_string();
                    let content = fs::read_to_string(&path).ok()?;
                    Some(Profile {
                        name,
                        path,
                        content,
                    })
                })
                .collect();
            profiles.sort_by(|a, b| a.name.cmp(&b.name));
            self.profiles = profiles;
        }
        self.selected = Selected::System;
        self.draft = self.read_system();
        self.dirty = false;
        self.needs_admin = false;
        let count = self.profiles.len();
        self.set_status(
            format!("已载入系统 hosts 与 {count} 个方案"),
            StatusKind::Info,
        );
    }

    fn read_system(&self) -> String {
        fs::read_to_string(&self.system_path).unwrap_or_default()
    }

    fn set_status(&mut self, text: impl Into<String>, kind: StatusKind) {
        self.status = text.into();
        self.status_kind = kind;
    }

    fn selected_name(&self) -> String {
        match self.selected {
            Selected::System => "系统 hosts".to_string(),
            Selected::Profile(i) => self.profiles[i].name.clone(),
        }
    }

    fn select_system(&mut self) {
        self.selected = Selected::System;
        self.draft = self.read_system();
        self.dirty = false;
        self.needs_admin = false;
        self.set_status("已切换到系统 hosts", StatusKind::Info);
    }

    fn select_profile(&mut self, i: usize) {
        if i >= self.profiles.len() {
            return;
        }
        self.selected = Selected::Profile(i);
        self.draft = self.profiles[i].content.clone();
        self.dirty = false;
        self.needs_admin = false;
        let name = self.profiles[i].name.clone();
        self.set_status(format!("已切换到方案「{name}」"), StatusKind::Info);
    }

    fn unique_name(&self) -> String {
        for n in 1..1000 {
            let name = format!("方案 {n}");
            if !self.profiles.iter().any(|p| p.name == name) {
                return name;
            }
        }
        "方案".to_string()
    }

    fn new_profile(&mut self) {
        let _ = fs::create_dir_all(&self.profiles_dir);
        let name = self.unique_name();
        let path = self.profiles_dir.join(format!("{name}.hosts"));
        if let Err(e) = fs::write(&path, TEMPLATE) {
            self.set_status(format!("新建方案失败：{e}"), StatusKind::Error);
            return;
        }
        self.profiles.push(Profile {
            name: name.clone(),
            path,
            content: TEMPLATE.to_string(),
        });
        self.profiles.sort_by(|a, b| a.name.cmp(&b.name));
        let i = self
            .profiles
            .iter()
            .position(|p| p.name == name)
            .unwrap_or(0);
        self.selected = Selected::Profile(i);
        self.draft = TEMPLATE.to_string();
        self.dirty = false;
        self.needs_admin = false;
        self.set_status(format!("已新建「{name}」，编辑后点保存"), StatusKind::Ok);
    }

    pub fn save(&mut self) {
        match self.selected {
            Selected::System => self.save_as_new(),
            Selected::Profile(i) => {
                if i >= self.profiles.len() {
                    return;
                }
                let path = self.profiles[i].path.clone();
                match fs::write(&path, self.draft.as_bytes()) {
                    Ok(()) => {
                        self.profiles[i].content = self.draft.clone();
                        self.dirty = false;
                        let name = self.profiles[i].name.clone();
                        self.set_status(format!("已保存方案「{name}」"), StatusKind::Ok);
                    }
                    Err(e) => self.set_status(format!("保存失败：{e}"), StatusKind::Error),
                }
            }
        }
    }

    pub fn save_as_new(&mut self) {
        let _ = fs::create_dir_all(&self.profiles_dir);
        let name = self.unique_name();
        let path = self.profiles_dir.join(format!("{name}.hosts"));
        match fs::write(&path, self.draft.as_bytes()) {
            Ok(()) => {
                self.profiles.push(Profile {
                    name: name.clone(),
                    path,
                    content: self.draft.clone(),
                });
                self.profiles.sort_by(|a, b| a.name.cmp(&b.name));
                let i = self
                    .profiles
                    .iter()
                    .position(|p| p.name == name)
                    .unwrap_or(0);
                self.selected = Selected::Profile(i);
                self.dirty = false;
                self.set_status(format!("已另存为「{name}」"), StatusKind::Ok);
            }
            Err(e) => self.set_status(format!("保存失败：{e}"), StatusKind::Error),
        }
    }

    fn delete_selected(&mut self) {
        let Selected::Profile(i) = self.selected else {
            self.set_status("系统 hosts 不能删除", StatusKind::Info);
            return;
        };
        if i >= self.profiles.len() {
            return;
        }
        let profile = self.profiles.remove(i);
        if let Err(e) = fs::remove_file(&profile.path) {
            self.set_status(format!("删除失败：{e}"), StatusKind::Error);
            self.profiles.insert(i, profile);
            return;
        }
        self.selected = Selected::System;
        self.draft = self.read_system();
        self.dirty = false;
        self.set_status(format!("已删除方案「{}」", profile.name), StatusKind::Ok);
    }

    pub fn validate(&self) -> Vec<String> {
        validate_hosts(&self.draft)
    }

    fn check(&mut self) {
        let errors = self.validate();
        if errors.is_empty() {
            self.set_status("校验通过，可以应用", StatusKind::Ok);
        } else {
            self.set_status(errors[0].clone(), StatusKind::Error);
        }
    }

    pub fn apply(&mut self) {
        let errors = self.validate();
        if !errors.is_empty() {
            self.set_status(format!("校验失败：{}", errors[0]), StatusKind::Error);
            return;
        }
        if matches!(self.selected, Selected::Profile(_)) {
            self.save();
        }
        let backup = match self.backup_current() {
            Ok(path) => path,
            Err(e) => {
                self.set_status(format!("备份失败：{e}"), StatusKind::Error);
                return;
            }
        };
        match fs::write(&self.system_path, self.draft.as_bytes()) {
            Ok(()) => {
                self.dirty = false;
                self.needs_admin = false;
                let backup = backup
                    .map(|p| p.display().to_string())
                    .unwrap_or_else(|| "（原文件不存在）".to_string());
                self.set_status(
                    format!("已应用到系统 hosts；备份：{backup}"),
                    StatusKind::Ok,
                );
            }
            Err(e) => {
                self.needs_admin = true;
                self.set_status(
                    format!("写入系统 hosts 失败：{e}（需要管理员权限）"),
                    StatusKind::Error,
                );
            }
        }
    }

    fn backup_current(&self) -> Result<Option<PathBuf>, String> {
        if !self.system_path.exists() {
            return Ok(None);
        }
        let dir = self.profiles_dir.join("backups");
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let path = dir.join(format!("hosts-{ts}.bak"));
        let bytes = fs::read(&self.system_path).map_err(|e| e.to_string())?;
        fs::write(&path, bytes).map_err(|e| e.to_string())?;
        Ok(Some(path))
    }

    fn restart_as_admin(&mut self) {
        if run_as_admin() {
            self.restart_requested = true;
            self.set_status("已请求管理员权限，确认 UAC 后应用会重启", StatusKind::Info);
        } else {
            self.set_status("申请管理员权限被取消或失败", StatusKind::Error);
        }
    }

    pub fn ui(&mut self, ui: &mut Ui<'_>, t: &Tokens) {
        let text = t.text;
        let muted = t.muted;
        let accent = t.link;
        let error = t.danger;
        let ok = t.ok;
        let clear = Color::hex(0xFFFFFF).alpha(0.0);

        ui.column().w_fill().h_fill().gap(8).children(|ui| {
            // 工具栏
            ui.row().w_fill().items_center().gap(6).children(|ui| {
                if ui.button("新建方案").small().clicked() {
                    self.new_profile();
                    ui.request_repaint();
                }
                let save_label = if matches!(self.selected, Selected::System) {
                    "另存为方案"
                } else {
                    "保存"
                };
                if ui.button(save_label).small().clicked() {
                    self.save();
                    ui.request_repaint();
                }
                if matches!(self.selected, Selected::Profile(_))
                    && ui.button("删除方案").small().clicked()
                {
                    self.delete_selected();
                    ui.request_repaint();
                }
                ui.spacer();
                if ui.button("校验").small().clicked() {
                    self.check();
                    ui.request_repaint();
                }
                if ui.button("刷新").ghost().small().clicked() {
                    self.reload();
                    ui.request_repaint();
                }
                if ui.button("应用到系统").primary().small().clicked() {
                    self.apply();
                    ui.request_repaint();
                }
            });

            ui.row().w_fill().h_fill().gap(10).children(|ui| {
                // 方案列表
                t.card(ui.column().w(176).h_fill().p(9).gap(4), t.radius)
                    .children(|ui| {
                        ui.text(format!("方案 · {}", self.profiles.len()))
                            .text_size(font_px(10.0))
                            .text_color(muted);
                        ui.scroll().w_fill().h_fill().children(|ui| {
                            ui.column().w_fill().gap(2).children(|ui| {
                                let system_active = self.selected == Selected::System;
                                let system_lines = self.read_system().lines().count();
                                let (_, resp) = ui
                                    .row()
                                    .w_fill()
                                    .px(9)
                                    .py(7)
                                    .rounded(t.radius_md)
                                    .bg(if system_active { t.glass_strong } else { clear })
                                    .border(1, if system_active { t.glass_border } else { clear })
                                    .children_with_response(|ui| {
                                        ui.column().gap(0).children(|ui| {
                                            ui.text("系统 hosts")
                                                .text_size(font_px(12.0))
                                                .font_weight(t.title_weight())
                                                .letter_spacing(t.title_tracking())
                                                .text_color(if system_active {
                                                    accent
                                                } else {
                                                    text
                                                });
                                            ui.text(format!("{system_lines} 行"))
                                                .text_size(font_px(9.0))
                                                .text_color(muted);
                                        });
                                    });
                                if resp.clicked() {
                                    self.select_system();
                                    ui.request_repaint();
                                }

                                let names: Vec<String> =
                                    self.profiles.iter().map(|p| p.name.clone()).collect();
                                for (i, name) in names.iter().enumerate() {
                                    let active = self.selected == Selected::Profile(i);
                                    let lines = self.profiles[i].content.lines().count();
                                    let (_, resp) = ui
                                        .row()
                                        .w_fill()
                                        .px(9)
                                        .py(7)
                                        .rounded(t.radius_md)
                                        .bg(if active { t.glass_strong } else { clear })
                                        .border(1, if active { t.glass_border } else { clear })
                                        .children_with_response(|ui| {
                                            ui.column().gap(0).children(|ui| {
                                                ui.text(name)
                                                    .text_size(font_px(12.0))
                                                    .font_weight(t.title_weight())
                                                    .letter_spacing(t.title_tracking())
                                                    .text_color(if active { accent } else { text })
                                                    .truncate();
                                                ui.text(format!("{lines} 行"))
                                                    .text_size(font_px(9.0))
                                                    .text_color(muted);
                                            });
                                        });
                                    if resp.clicked() {
                                        self.select_profile(i);
                                        ui.request_repaint();
                                    }
                                }
                            });
                        });
                    });

                // 编辑器
                t.card(ui.column().w_fill().h_fill().p(11).gap(6), t.radius)
                    .children(|ui| {
                        ui.row()
                            .w_fill()
                            .items_center()
                            .justify_between()
                            .children(|ui| {
                                ui.text(self.selected_name())
                                    .text_size(font_px(12.0))
                                    .font_weight(t.title_weight())
                                    .letter_spacing(t.title_tracking())
                                    .text_color(text);
                                ui.text(if self.dirty { "未保存" } else { "已保存" })
                                    .text_size(font_px(10.0))
                                    .text_color(if self.dirty { accent } else { muted });
                            });
                        ui.text(self.system_path.display().to_string())
                            .text_size(font_px(9.0))
                            .text_color(muted)
                            .truncate();
                        let input = ui
                            .textarea(&mut self.draft)
                            .multiline(10)
                            .mono()
                            .w_fill()
                            .response();
                        if input.changed() {
                            self.dirty = true;
                            self.needs_admin = false;
                            self.set_status("已修改，保存方案或应用到系统", StatusKind::Info);
                        }
                        ui.row().w_fill().items_center().gap(8).children(|ui| {
                            let color = match self.status_kind {
                                StatusKind::Info => muted,
                                StatusKind::Ok => ok,
                                StatusKind::Error => error,
                            };
                            ui.text(&self.status)
                                .text_size(font_px(10.0))
                                .text_color(color)
                                .truncate();
                            if self.needs_admin && ui.button("以管理员身份重启").small().clicked()
                            {
                                self.restart_as_admin();
                                ui.request_repaint();
                            }
                        });
                        ui.text(format!("方案目录：{}", self.profiles_dir.display()))
                            .text_size(font_px(9.0))
                            .text_color(muted)
                            .truncate();
                    });
            });
        });
    }
}

fn appdata_dir() -> PathBuf {
    std::env::var_os("APPDATA")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("."))
        .join("rutools")
}

pub fn validate_hosts(content: &str) -> Vec<String> {
    let mut errors = Vec::new();
    for (i, line) in content.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let data = line.split('#').next().unwrap_or("").trim();
        if data.is_empty() {
            continue;
        }
        let fields: Vec<&str> = data.split_whitespace().collect();
        if fields.len() < 2 {
            errors.push(format!("第 {} 行：需要 IP 和至少一个主机名", i + 1));
            continue;
        }
        if fields[0].parse::<std::net::IpAddr>().is_err() {
            errors.push(format!("第 {} 行：IP 不合法「{}」", i + 1, fields[0]));
        }
        for host in &fields[1..] {
            if !valid_host(host) {
                errors.push(format!("第 {} 行：主机名不合法「{}」", i + 1, host));
            }
        }
    }
    errors
}

fn valid_host(host: &str) -> bool {
    if host.is_empty() || host.len() > 253 {
        return false;
    }
    host.chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
        && !host.starts_with('-')
        && !host.ends_with('-')
}

#[cfg(windows)]
fn run_as_admin() -> bool {
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ShellExecuteW(
            hwnd: isize,
            operation: *const u16,
            file: *const u16,
            parameters: *const u16,
            directory: *const u16,
            show: i32,
        ) -> isize;
    }

    fn wide(s: &std::ffi::OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    let Ok(exe) = std::env::current_exe() else {
        return false;
    };
    let verb: Vec<u16> = "runas\0".encode_utf16().collect();
    let file = wide(exe.as_os_str());
    let dir = exe
        .parent()
        .map(|p| wide(p.as_os_str()))
        .unwrap_or_default();
    let dir = if dir.is_empty() {
        std::ptr::null()
    } else {
        dir.as_ptr()
    };
    let result =
        unsafe { ShellExecuteW(0, verb.as_ptr(), file.as_ptr(), std::ptr::null(), dir, 1) };
    result > 32
}

#[cfg(not(windows))]
fn run_as_admin() -> bool {
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(tag: &str) -> PathBuf {
        let unique = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "rutools-hosts-{tag}-{}-{unique}",
            std::process::id()
        ));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn validation_accepts_comments_and_ipv6() {
        let text = "# comment\n127.0.0.1 localhost\n::1 localhost\n10.0.0.1 a.local b.local\n";
        assert!(validate_hosts(text).is_empty());
    }

    #[test]
    fn validation_rejects_bad_lines() {
        let text = "127.0.0.1\nnot-an-ip example.com\n127.0.0.1 bad/host\n";
        let errors = validate_hosts(text);
        assert_eq!(errors.len(), 3);
        assert!(errors[0].contains("至少一个主机名"));
        assert!(errors[1].contains("IP 不合法"));
        assert!(errors[2].contains("主机名不合法"));
    }

    #[test]
    fn save_apply_and_backup() {
        let dir = temp_dir("apply");
        let system = dir.join("hosts");
        fs::write(&system, "127.0.0.1 old\n").unwrap();
        let profiles = dir.join("profiles");
        let mut hosts = HostsState::with_paths(system.clone(), profiles.clone());
        hosts.draft = "127.0.0.1 localhost\n10.0.0.1 test.local\n".to_string();
        hosts.save_as_new();
        assert_eq!(hosts.profiles.len(), 1);
        hosts.apply();
        assert_eq!(
            fs::read_to_string(&system).unwrap(),
            "127.0.0.1 localhost\n10.0.0.1 test.local\n"
        );
        let backups: Vec<_> = fs::read_dir(profiles.join("backups"))
            .unwrap()
            .flatten()
            .collect();
        assert_eq!(backups.len(), 1);
        assert_eq!(
            fs::read_to_string(backups[0].path()).unwrap(),
            "127.0.0.1 old\n"
        );
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn new_profile_and_select_roundtrip() {
        let dir = temp_dir("profile");
        let system = dir.join("hosts");
        fs::write(&system, "127.0.0.1 localhost\n").unwrap();
        let mut hosts = HostsState::with_paths(system, dir.join("profiles"));
        hosts.new_profile();
        assert_eq!(hosts.profiles.len(), 1);
        assert!(hosts.selected_name().starts_with("方案"));
        hosts.draft = "127.0.0.1 hosted\n".to_string();
        hosts.save();
        assert_eq!(hosts.profiles[0].content, "127.0.0.1 hosted\n");
        hosts.select_system();
        assert_eq!(hosts.draft, "127.0.0.1 localhost\n");
        let _ = fs::remove_dir_all(&dir);
    }
}
