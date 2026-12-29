//! Hosts 切换插件：保留多套方案，写入系统 hosts 前校验并备份。

use std::fs;
use std::ops::Range;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use cpui::{Color, Shortcut, Ui};

use crate::theme::{Tokens, font_px};

const DEFAULT_SYSTEM_HOSTS: &str = r"C:\Windows\System32\drivers\etc\hosts";
const MAX_BACKUPS: usize = 3;

const TEMPLATE: &str = "# rutools Hosts 方案\n# 一行一条：IP 主机名\n127.0.0.1 localhost\n";

#[derive(Clone)]
struct Profile {
    name: String,
    path: PathBuf,
    content: String,
}

#[derive(Clone)]
struct Backup {
    path: PathBuf,
    timestamp_ms: u128,
    label: String,
    full_label: String,
    content: String,
    lines: usize,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Selected {
    System,
    Profile(usize),
    Backup(usize),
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
    backups: Vec<Backup>,
    system_lines: usize,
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
            backups: Vec::new(),
            system_lines: 0,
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

    fn backups_dir(&self) -> PathBuf {
        self.profiles_dir.join("backups")
    }

    fn refresh_backups(&mut self) {
        let dir = self.backups_dir();
        let mut backups: Vec<Backup> = fs::read_dir(&dir)
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let path = entry.path();
                if path.extension().and_then(|e| e.to_str()) != Some("bak") {
                    return None;
                }
                let content = fs::read_to_string(&path).ok()?;
                let timestamp_ms = parse_backup_timestamp_ms(&path);
                let (label, full_label) = format_backup_labels(timestamp_ms);
                let lines = content.lines().count();
                Some(Backup {
                    path,
                    timestamp_ms,
                    label,
                    full_label,
                    content,
                    lines,
                })
            })
            .collect();
        backups.sort_by(|a, b| {
            b.timestamp_ms
                .cmp(&a.timestamp_ms)
                .then_with(|| b.path.cmp(&a.path))
        });
        if backups.len() > MAX_BACKUPS {
            for old in &backups[MAX_BACKUPS..] {
                let _ = fs::remove_file(&old.path);
            }
            backups.truncate(MAX_BACKUPS);
        }
        self.backups = backups;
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
        self.refresh_backups();
        self.selected = Selected::System;
        self.draft = self.read_system();
        self.system_lines = self.draft.lines().count();
        self.dirty = false;
        self.needs_admin = false;
        let profile_count = self.profiles.len();
        let backup_count = self.backups.len();
        self.set_status(
            format!("已载入系统 hosts、{profile_count} 个方案与 {backup_count} 份备份"),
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
            Selected::Profile(i) => self
                .profiles
                .get(i)
                .map(|p| p.name.clone())
                .unwrap_or_else(|| "方案".to_string()),
            Selected::Backup(i) => self
                .backups
                .get(i)
                .map(|b| format!("备份 · {}", b.full_label))
                .unwrap_or_else(|| "备份".to_string()),
        }
    }

    fn selected_path(&self) -> PathBuf {
        match self.selected {
            Selected::System => self.system_path.clone(),
            Selected::Profile(i) => self
                .profiles
                .get(i)
                .map(|p| p.path.clone())
                .unwrap_or_else(|| self.profiles_dir.clone()),
            Selected::Backup(i) => self
                .backups
                .get(i)
                .map(|b| b.path.clone())
                .unwrap_or_else(|| self.backups_dir()),
        }
    }

    fn select_system(&mut self) {
        self.selected = Selected::System;
        self.draft = self.read_system();
        self.system_lines = self.draft.lines().count();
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

    fn select_backup(&mut self, i: usize) {
        if i >= self.backups.len() {
            return;
        }
        self.selected = Selected::Backup(i);
        self.draft = self.backups[i].content.clone();
        self.dirty = false;
        self.needs_admin = false;
        let label = self.backups[i].full_label.clone();
        self.set_status(
            format!("正在预览备份「{label}」，点击「恢复此备份」可写回系统"),
            StatusKind::Info,
        );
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
            Selected::System | Selected::Backup(_) => self.save_as_new(),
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
        self.system_lines = self.draft.lines().count();
        self.dirty = false;
        self.set_status(format!("已删除方案「{}」", profile.name), StatusKind::Ok);
    }

    pub fn backup_now(&mut self) {
        match self.backup_current() {
            Ok(Some(_)) => {
                self.set_status(
                    format!("已备份当前系统 hosts（仅保留最近 {MAX_BACKUPS} 份）"),
                    StatusKind::Ok,
                );
            }
            Ok(None) => {
                self.set_status("系统 hosts 文件不存在，无需备份", StatusKind::Info);
            }
            Err(e) => {
                self.set_status(format!("备份失败：{e}"), StatusKind::Error);
            }
        }
    }

    pub fn restore_backup(&mut self, i: usize) {
        let Some(backup) = self.backups.get(i).cloned() else {
            self.set_status("备份不存在或已被清理", StatusKind::Error);
            return;
        };
        match fs::write(&self.system_path, backup.content.as_bytes()) {
            Ok(()) => {
                self.system_lines = backup.lines;
                self.selected = Selected::System;
                self.draft = backup.content;
                self.dirty = false;
                self.needs_admin = false;
                self.set_status(
                    format!("已从备份「{}」恢复系统 hosts", backup.full_label),
                    StatusKind::Ok,
                );
            }
            Err(e) => {
                self.needs_admin = true;
                self.set_status(
                    format!("恢复系统 hosts 失败：{e}（需要管理员权限）"),
                    StatusKind::Error,
                );
            }
        }
    }

    pub fn delete_backup(&mut self, i: usize) {
        if i >= self.backups.len() {
            return;
        }
        let backup = self.backups.remove(i);
        if let Err(e) = fs::remove_file(&backup.path) {
            self.set_status(format!("删除备份失败：{e}"), StatusKind::Error);
            self.backups.insert(i, backup);
            return;
        }
        self.selected = Selected::System;
        self.draft = self.read_system();
        self.system_lines = self.draft.lines().count();
        self.dirty = false;
        self.needs_admin = false;
        self.set_status(
            format!("已删除备份「{}」", backup.full_label),
            StatusKind::Ok,
        );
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
                self.system_lines = self.draft.lines().count();
                self.dirty = false;
                self.needs_admin = false;
                let msg = if backup.is_some() {
                    format!("已应用到系统 hosts（已自动备份，保留最近 {MAX_BACKUPS} 份）")
                } else {
                    "已应用到系统 hosts（原文件不存在，未生成备份）".to_string()
                };
                self.set_status(msg, StatusKind::Ok);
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

    fn backup_current(&mut self) -> Result<Option<PathBuf>, String> {
        if !self.system_path.exists() {
            return Ok(None);
        }
        let dir = self.backups_dir();
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let mut ts_ms = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0);
        if let Some(latest) = self.backups.first() {
            ts_ms = ts_ms.max(latest.timestamp_ms.saturating_add(1));
        }
        let mut path = dir.join(format!("hosts-{ts_ms}.bak"));
        while path.exists() {
            ts_ms = ts_ms.saturating_add(1);
            path = dir.join(format!("hosts-{ts_ms}.bak"));
        }
        let bytes = fs::read(&self.system_path).map_err(|e| e.to_string())?;
        fs::write(&path, bytes).map_err(|e| e.to_string())?;
        self.refresh_backups();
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
                match self.selected {
                    Selected::System => {
                        if ui.button("另存为方案").small().clicked() {
                            self.save_as_new();
                            ui.request_repaint();
                        }
                        if ui.button("备份当前").small().clicked() {
                            self.backup_now();
                            ui.request_repaint();
                        }
                    }
                    Selected::Profile(_) => {
                        if ui.button("保存").small().clicked() {
                            self.save();
                            ui.request_repaint();
                        }
                        if ui.button("删除方案").small().clicked() {
                            self.delete_selected();
                            ui.request_repaint();
                        }
                    }
                    Selected::Backup(i) => {
                        if ui.button("另存为方案").small().clicked() {
                            self.save_as_new();
                            ui.request_repaint();
                        }
                        if ui.button("删除备份").small().clicked() {
                            self.delete_backup(i);
                            ui.request_repaint();
                        }
                    }
                }
                ui.spacer();
                if let Selected::Backup(i) = self.selected {
                    if ui.button("刷新").ghost().small().clicked() {
                        self.reload();
                        ui.request_repaint();
                    }
                    if ui.button("恢复此备份").primary().small().clicked() {
                        self.restore_backup(i);
                        ui.request_repaint();
                    }
                } else {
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
                }
            });

            ui.row().w_fill().h_fill().gap(10).children(|ui| {
                // 方案与备份列表
                t.card(ui.column().w(192).h_fill().p(9).gap(4), t.radius)
                    .children(|ui| {
                        ui.scroll().w_fill().h_fill().children(|ui| {
                            ui.column().w_fill().gap(4).children(|ui| {
                                ui.text(format!("方案 · {}", self.profiles.len()))
                                    .text_size(font_px(10.0))
                                    .text_color(muted);
                                ui.column().w_fill().gap(2).children(|ui| {
                                    let system_active = self.selected == Selected::System;
                                    let system_lines = self.system_lines;
                                    let (_, resp) = ui
                                        .row()
                                        .w_fill()
                                        .px(9)
                                        .py(7)
                                        .rounded(t.radius_md)
                                        .bg(if system_active { t.glass_strong } else { clear })
                                        .border(
                                            1,
                                            if system_active { t.glass_border } else { clear },
                                        )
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

                                    let profiles: Vec<(String, usize)> = self
                                        .profiles
                                        .iter()
                                        .map(|p| (p.name.clone(), p.content.lines().count()))
                                        .collect();
                                    for (i, (name, lines)) in profiles.iter().enumerate() {
                                        let active = self.selected == Selected::Profile(i);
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
                                                        .text_color(if active {
                                                            accent
                                                        } else {
                                                            text
                                                        })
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

                                ui.separator();

                                ui.text(format!("最近备份 · {}/{MAX_BACKUPS}", self.backups.len()))
                                    .text_size(font_px(10.0))
                                    .text_color(muted);
                                if self.backups.is_empty() {
                                    ui.column().w_fill().px(9).py(6).gap(2).children(|ui| {
                                        ui.text("暂无备份")
                                            .text_size(font_px(11.0))
                                            .text_color(muted);
                                        ui.text(format!("应用前自动备份，保留 {MAX_BACKUPS} 份"))
                                            .text_size(font_px(9.0))
                                            .text_color(muted);
                                    });
                                } else {
                                    let backups: Vec<(String, usize)> = self
                                        .backups
                                        .iter()
                                        .map(|b| (b.label.clone(), b.lines))
                                        .collect();
                                    ui.column().w_fill().gap(2).children(|ui| {
                                        for (i, (label, lines)) in backups.iter().enumerate() {
                                            let active = self.selected == Selected::Backup(i);
                                            let meta = if i == 0 {
                                                format!("{lines} 行 · 最新")
                                            } else {
                                                format!("{lines} 行")
                                            };
                                            let (_, resp) = ui
                                                .row()
                                                .w_fill()
                                                .px(9)
                                                .py(7)
                                                .rounded(t.radius_md)
                                                .bg(if active { t.glass_strong } else { clear })
                                                .border(
                                                    1,
                                                    if active { t.glass_border } else { clear },
                                                )
                                                .children_with_response(|ui| {
                                                    ui.column().gap(0).children(|ui| {
                                                        ui.text(label)
                                                            .text_size(font_px(11.0))
                                                            .font_weight(t.title_weight())
                                                            .text_color(if active {
                                                                accent
                                                            } else {
                                                                text
                                                            })
                                                            .truncate();
                                                        ui.text(meta)
                                                            .text_size(font_px(9.0))
                                                            .text_color(muted);
                                                    });
                                                });
                                            if resp.clicked() {
                                                self.select_backup(i);
                                                ui.request_repaint();
                                            }
                                        }
                                    });
                                }
                            });
                        });
                    });

                // 编辑器 / 备份预览
                let is_backup = matches!(self.selected, Selected::Backup(_));
                let badge = if is_backup {
                    "只读备份"
                } else if self.dirty {
                    "未保存"
                } else {
                    "已保存"
                };
                let badge_color = if !is_backup && self.dirty {
                    accent
                } else {
                    muted
                };
                let selected_path = self.selected_path();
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
                                ui.text(badge)
                                    .text_size(font_px(10.0))
                                    .text_color(badge_color);
                            });
                        ui.text(selected_path.display().to_string())
                            .text_size(font_px(9.0))
                            .text_color(muted)
                            .truncate();
                        let mut input = ui
                            .textarea(&mut self.draft)
                            .multiline(10)
                            .mono()
                            .w_fill()
                            .h_fill();
                        if is_backup {
                            input = input.read_only();
                        }
                        let response = input.response();
                        if !is_backup
                            && ui.shortcut_pressed(Shortcut::command('/'))
                            && let Some(selection) = ui.text_selection(&response)
                        {
                            let (start, end) = comment_selection_range(
                                &self.draft,
                                selection.caret,
                                selection.anchor,
                            );
                            let (next, next_selection) = toggle_comments(
                                &self.draft,
                                start,
                                end,
                                selection.caret,
                                selection.anchor,
                            );
                            if next != self.draft {
                                let delta = next.len() as isize - self.draft.len() as isize;
                                let replacement_end =
                                    (end as isize + delta).max(start as isize) as usize;
                                ui.replace_text(
                                    &response,
                                    start..end,
                                    &next[start..replacement_end],
                                );
                                ui.select_text(&response, next_selection);
                                self.dirty = true;
                                self.needs_admin = false;
                                self.set_status("已切换注释（Ctrl+/）", StatusKind::Info);
                                ui.request_repaint();
                            }
                        }
                        if response.changed() && !is_backup {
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
                        ui.text(format!(
                            "方案目录：{}（备份自动保留最近 {MAX_BACKUPS} 份） · Ctrl+/ 注释/取消注释",
                            self.profiles_dir.display()
                        ))
                        .text_size(font_px(9.0))
                        .text_color(muted)
                        .truncate();
                    });
            });
        });
    }
}

/// 计算光标/选区覆盖的整行字节范围（含行首，不含行尾换行符）。
fn comment_selection_range(text: &str, caret: usize, anchor: usize) -> (usize, usize) {
    let sel_start = caret.min(anchor).min(text.len());
    let sel_end = caret.max(anchor).min(text.len());
    let start = text[..sel_start].rfind('\n').map_or(0, |i| i + 1);
    let end = if sel_end > sel_start && sel_end > 0 && text.as_bytes()[sel_end - 1] == b'\n' {
        sel_end - 1
    } else {
        text[sel_end..]
            .find('\n')
            .map_or(text.len(), |i| sel_end + i)
    };
    let (mut start, mut end) = (start, end.max(start));
    // 光标停在末尾空行时回退到上一条非空行，方便直接注释 hosts 最后一条规则。
    while start == end && text[start..end].trim().is_empty() && start > 0 {
        let prev_end = start - 1;
        start = text[..prev_end].rfind('\n').map_or(0, |i| i + 1);
        end = prev_end;
    }
    (start, end)
}

/// 对 text[start..end] 覆盖的行切换 # 注释，返回新文本与映射后的选区。
///
/// 覆盖行全部已注释时取消注释，否则给未注释的非空行加上 "# "；空白行保持不变。
/// caret/anchor 为原文本字节偏移，会跟随各行增删同步映射。
pub fn toggle_comments(
    text: &str,
    start: usize,
    end: usize,
    caret: usize,
    anchor: usize,
) -> (String, Range<usize>) {
    let start = start.min(text.len());
    let end = end.min(text.len()).max(start);
    if start == end {
        return (text.to_string(), caret.min(anchor)..caret.max(anchor));
    }

    #[derive(Clone, Copy)]
    enum LineKind {
        Blank,
        /// 已注释行，值为需删除的字节数（# 及至多一个空白）。
        Commented(usize),
        Plain,
    }

    let mut lines: Vec<(usize, usize, usize, LineKind)> = Vec::new();
    let mut commented = 0usize;
    let mut plain = 0usize;
    let mut pos = start;
    while pos < end {
        let line_end = text[pos..end].find('\n').map_or(end, |i| pos + i);
        let indent = text[pos..line_end]
            .bytes()
            .take_while(|b| matches!(b, b' ' | b'\t'))
            .count();
        let content = &text[pos + indent..line_end];
        let kind = if content.is_empty() {
            LineKind::Blank
        } else if content.starts_with('#') {
            let extra = usize::from(
                content
                    .as_bytes()
                    .get(1)
                    .is_some_and(|b| matches!(b, b' ' | b'\t')),
            );
            commented += 1;
            LineKind::Commented(1 + extra)
        } else {
            plain += 1;
            LineKind::Plain
        };
        lines.push((pos, line_end, pos + indent, kind));
        pos = if line_end < end { line_end + 1 } else { end };
    }

    let uncomment = commented > 0 && plain == 0;
    let mut out = String::with_capacity(text.len() + 2 * plain);
    out.push_str(&text[..start]);
    // (注释改动位置, 删除字节数, 行增量, 原行尾偏移)
    let mut changes: Vec<(usize, usize, isize, usize)> = Vec::with_capacity(lines.len());
    let mut total_delta = 0isize;
    for (line_start, line_end, change_at, kind) in lines {
        let (skip, delta) = match kind {
            LineKind::Blank => (0, 0),
            LineKind::Commented(remove) if uncomment => (remove, -(remove as isize)),
            LineKind::Commented(_) => (0, 0),
            LineKind::Plain if !uncomment => (0, 2),
            LineKind::Plain => (0, 0),
        };
        out.push_str(&text[line_start..change_at]);
        if !uncomment && matches!(kind, LineKind::Plain) {
            out.push_str("# ");
        }
        out.push_str(&text[change_at + skip..line_end]);
        if line_end < end {
            out.push('\n');
        }
        total_delta += delta;
        changes.push((change_at, skip, delta, line_end));
    }
    out.push_str(&text[end..]);

    let map = |offset: usize| -> usize {
        if offset < start {
            return offset;
        }
        if offset >= end {
            return (offset as isize + total_delta).max(0) as usize;
        }
        let mut prev_delta = 0isize;
        for (change_at, skip, delta, line_end) in &changes {
            if offset <= *line_end {
                let mapped = if offset < *change_at {
                    offset as isize + prev_delta
                } else if offset < *change_at + skip {
                    *change_at as isize + prev_delta
                } else {
                    offset as isize + prev_delta + delta
                };
                return mapped.max(0) as usize;
            }
            prev_delta += delta;
        }
        (offset as isize + total_delta).max(0) as usize
    };
    let a = map(caret.min(anchor));
    let b = map(caret.max(anchor));
    (out, a.min(b)..a.max(b))
}

fn parse_backup_timestamp_ms(path: &Path) -> u128 {
    if let Some(stem) = path.file_stem().and_then(|s| s.to_str())
        && let Some(raw) = stem.strip_prefix("hosts-")
        && !raw.is_empty()
        && raw.bytes().all(|b| b.is_ascii_digit())
        && let Ok(value) = raw.parse::<u128>()
    {
        return if value < 100_000_000_000 {
            value.saturating_mul(1000)
        } else {
            value
        };
    }
    fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_millis())
        .unwrap_or(0)
}

fn format_backup_labels(ts_ms: u128) -> (String, String) {
    let millis = ts_ms.min(u64::MAX as u128) as u64;
    let time = UNIX_EPOCH + Duration::from_millis(millis);
    let dt: chrono::DateTime<chrono::Local> = time.into();
    (
        dt.format("%m-%d %H:%M:%S").to_string(),
        dt.format("%Y-%m-%d %H:%M:%S").to_string(),
    )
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
    // SAFETY: verb、file 均为以 NUL 结尾的 UTF-16 缓冲，dir 为 NUL 结尾指针或空指针，
    // 在 ShellExecuteW 返回前保持有效。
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

    #[test]
    fn backups_keep_only_latest_three() {
        let dir = temp_dir("limit");
        let system = dir.join("hosts");
        fs::write(&system, "127.0.0.1 v0\n").unwrap();
        let profiles = dir.join("profiles");
        let mut hosts = HostsState::with_paths(system.clone(), profiles.clone());

        for v in 1..=5 {
            hosts.draft = format!("127.0.0.1 v{v}\n");
            hosts.apply();
        }

        assert_eq!(hosts.backups.len(), MAX_BACKUPS);
        let disk_count = fs::read_dir(profiles.join("backups"))
            .unwrap()
            .flatten()
            .count();
        assert_eq!(disk_count, MAX_BACKUPS);
        assert_eq!(hosts.backups[0].content, "127.0.0.1 v4\n");
        assert_eq!(hosts.backups[1].content, "127.0.0.1 v3\n");
        assert_eq!(hosts.backups[2].content, "127.0.0.1 v2\n");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn reload_prunes_legacy_backups_to_latest_three() {
        let dir = temp_dir("legacy-prune");
        let system = dir.join("hosts");
        fs::write(&system, "127.0.0.1 current\n").unwrap();
        let profiles = dir.join("profiles");
        let backups_dir = profiles.join("backups");
        fs::create_dir_all(&backups_dir).unwrap();

        for s in 1..=5 {
            fs::write(
                backups_dir.join(format!("hosts-{}.bak", 1_700_000_000 + s)),
                format!("127.0.0.1 legacy{s}\n"),
            )
            .unwrap();
        }

        let hosts = HostsState::with_paths(system, profiles);
        assert_eq!(hosts.backups.len(), MAX_BACKUPS);
        let disk_count = fs::read_dir(&backups_dir).unwrap().flatten().count();
        assert_eq!(disk_count, MAX_BACKUPS);
        assert_eq!(hosts.backups[0].content, "127.0.0.1 legacy5\n");
        assert_eq!(hosts.backups[1].content, "127.0.0.1 legacy4\n");
        assert_eq!(hosts.backups[2].content, "127.0.0.1 legacy3\n");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn select_and_restore_backup() {
        let dir = temp_dir("restore");
        let system = dir.join("hosts");
        fs::write(&system, "127.0.0.1 original\n").unwrap();
        let mut hosts = HostsState::with_paths(system.clone(), dir.join("profiles"));

        hosts.draft = "127.0.0.1 changed\n".to_string();
        hosts.apply();
        assert_eq!(fs::read_to_string(&system).unwrap(), "127.0.0.1 changed\n");
        assert_eq!(hosts.backups.len(), 1);

        hosts.select_backup(0);
        assert_eq!(hosts.selected, Selected::Backup(0));
        assert_eq!(hosts.draft, "127.0.0.1 original\n");

        hosts.restore_backup(0);
        assert_eq!(fs::read_to_string(&system).unwrap(), "127.0.0.1 original\n");
        assert_eq!(hosts.selected, Selected::System);
        assert_eq!(hosts.draft, "127.0.0.1 original\n");
        assert_eq!(hosts.backups.len(), 1);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn manual_backup_and_delete_backup() {
        let dir = temp_dir("manual-delete");
        let system = dir.join("hosts");
        fs::write(&system, "127.0.0.1 snap\n").unwrap();
        let profiles = dir.join("profiles");
        let mut hosts = HostsState::with_paths(system, profiles.clone());

        assert!(hosts.backups.is_empty());
        hosts.backup_now();
        assert_eq!(hosts.backups.len(), 1);
        let backup_path = hosts.backups[0].path.clone();
        assert!(backup_path.exists());

        hosts.select_backup(0);
        hosts.delete_backup(0);
        assert!(hosts.backups.is_empty());
        assert!(!backup_path.exists());
        assert_eq!(hosts.selected, Selected::System);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn comment_selection_range_covers_whole_lines() {
        let text = "127.0.0.1 a\n10.0.0.1 b\n# 127.0.0.1 c\n";
        assert_eq!(comment_selection_range(text, 5, 5), (0, 11));
        assert_eq!(comment_selection_range(text, 14, 18), (12, 22));
        assert_eq!(comment_selection_range(text, 0, 23), (0, 22));
        assert_eq!(comment_selection_range(text, 11, 12), (0, 11));
        assert_eq!(comment_selection_range(text, 0, 0), (0, 11));
        assert_eq!(
            comment_selection_range(text, text.len(), text.len()),
            (23, 36)
        );
    }

    #[test]
    fn toggle_comments_adds_and_removes_hash() {
        let text = "127.0.0.1 localhost\n10.0.0.1 dev.local\n";
        let (start, end) = comment_selection_range(text, 5, 5);
        let (commented, sel) = toggle_comments(text, start, end, 5, 5);
        assert_eq!(commented, "# 127.0.0.1 localhost\n10.0.0.1 dev.local\n");
        assert_eq!(sel, 7..7);

        let (uncommented, sel) = toggle_comments(&commented, start, end + 2, sel.start, sel.end);
        assert_eq!(uncommented, text);
        assert_eq!(sel, 5..5);
    }

    #[test]
    fn toggle_comments_handles_multiline_and_blank_lines() {
        let text = "127.0.0.1 a\n\n10.0.0.1 b\n";
        let (commented, sel) = toggle_comments(text, 0, text.len() - 1, 2, 15);
        assert_eq!(commented, "# 127.0.0.1 a\n\n# 10.0.0.1 b\n");
        assert_eq!(&commented[sel.start..sel.end], "7.0.0.1 a\n\n# 10");

        let (uncommented, sel) =
            toggle_comments(&commented, 0, commented.len() - 1, sel.start, sel.end);
        assert_eq!(uncommented, text);
        assert_eq!(&uncommented[sel.start..sel.end], "7.0.0.1 a\n\n10");
    }

    #[test]
    fn toggle_comments_mixed_keeps_existing_comments() {
        let text = "# 127.0.0.1 a\n  #10.0.0.1 b\n10.0.0.2 c\n";
        let (out, _) = toggle_comments(text, 0, text.len() - 1, 0, 0);
        assert_eq!(out, "# 127.0.0.1 a\n  #10.0.0.1 b\n# 10.0.0.2 c\n");

        let all_commented = "# 127.0.0.1 a\n  #10.0.0.1 b\n# 10.0.0.2 c\n";
        let (out, _) = toggle_comments(all_commented, 0, all_commented.len() - 1, 0, 0);
        assert_eq!(out, "127.0.0.1 a\n  10.0.0.1 b\n10.0.0.2 c\n");
        assert!(validate_hosts(&out).is_empty());
    }
}
