//! Rutools 应用内自动更新系统。
//!
//! - 静态清单（`latest.json` / `beta.json`）+ Stable/Beta 双通道 + GitHub 直连/加速代理多线路自动回退
//! - Ed25519（绑定产物类型、版本号与 SHA-256）+ SHA-256 严格验签
//! - 单文件绿色版防 TOCTOU 启动与原地原子替换、按需提权与降权重启
//!
//! 启用应用内更新前，请运行：
//! `cargo run -- --update-keygen <离线主私钥文件>`
//! 并将输出的 Base64 公钥填入下方 [`PUBKEYS`]（可同时填入离线备用公钥），
//! 再将主私钥内容配置为 GitHub Actions Secret `RUTOOLS_UPDATE_SIGNING_KEY`。

pub mod apply;
pub mod cli;
pub mod signature;
pub mod state;
pub mod transport;

use std::fs;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use cpui::Waker;
use serde::{Deserialize, Serialize};

use crate::store::{self, UpdateSettings};
use signature::{Artifact, TrustedKeys};
use state::{Inner, JustUpdated, ReadyUpdate, UpdateChannel, UpdatePhase, UpdateRoute};
pub use state::{ReleaseEntry, UpdateStatus};
use transport::{MAX_BINARY_BYTES, MAX_MANIFEST_BYTES, ReleaseSource, TransportError};

/// 编译期内置的信任公钥列表（Base64 编码的 32 字节 Ed25519 公钥）。
/// 支持同时列出主密钥与离线备用密钥以实现平滑轮换。
pub const PUBKEYS: &[&str] = &[
    // 主密钥（key_id: c8fd0e2333042bdb）
    "Fu9NbxZKJnRbL8WQXpneMMu55i3PmGhQH/SII/T18Uk=",
    // 离线备用密钥（key_id: d43d1ab38d4a64d6）
    "PFhUus/bwWEaLCrpw3aOoJ7KyPoXyTECt+YuJQJTomM=",
];

const FIRST_CHECK_DELAY: Duration = Duration::from_secs(60);
const SCHEDULER_TICK: Duration = Duration::from_secs(3600);
const CHECK_EVERY_SECS: u64 = 24 * 3600;
const RETRY_AFTER_SECS: u64 = 6 * 3600;
const MANIFEST_TIMEOUT: Duration = Duration::from_secs(15);
const DOWNLOAD_TIMEOUT: Duration = Duration::from_secs(300);
const PROGRESS_EVERY: Duration = Duration::from_millis(200);

/// 磁盘缓存记录（`%APPDATA%\rutools\updates\pending.json`）。
#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct PendingRecord {
    version: String,
    channel: UpdateChannel,
    file: String,
    sha256: String,
    signature: String,
    date: Option<String>,
    signed_notes: Option<state::SignedNotes>,
    source: Option<String>,
}

/// 准备启动更新助手所需的计划对象。
pub struct InstallPlan {
    ready: ReadyUpdate,
    keys: TrustedKeys,
    relaunch_hidden: bool,
    just_updated: Option<JustUpdated>,
}

impl InstallPlan {
    /// 在调用方释放 SingleInstance 与托盘图标后执行更新助手启动。
    pub fn launch(self) -> Result<(), apply::ApplyError> {
        apply::launch_updater(
            &self.ready,
            &self.keys,
            self.relaunch_hidden,
            self.just_updated.as_ref(),
        )
    }
}

struct Shared {
    inner: Mutex<Inner>,
    settings: Mutex<UpdateSettings>,
    waker: Mutex<Option<Waker>>,
}

impl Shared {
    fn wake(&self) {
        if let Some(waker) = self.waker.lock().unwrap().as_ref() {
            waker.wake();
        }
    }

    fn update_status(&self, f: impl FnOnce(&mut Inner)) -> UpdateStatus {
        let status = {
            let mut inner = self.inner.lock().unwrap();
            f(&mut inner);
            inner.told()
        };
        self.wake();
        status
    }

    fn update_found(&self, generation: u64, f: impl FnOnce(&mut Inner)) -> bool {
        let applied = {
            let mut inner = self.inner.lock().unwrap();
            if !inner.current(generation) {
                return false;
            }
            f(&mut inner);
            true
        };
        if applied {
            self.wake();
        }
        applied
    }

    fn settings(&self) -> UpdateSettings {
        self.settings.lock().unwrap().clone()
    }
}

/// 更新管理器：可安全克隆并跨线程共享，所有网络与磁盘验签均在后台线程执行。
#[derive(Clone)]
pub struct UpdateManager {
    shared: Arc<Shared>,
    enabled: bool,
}

impl UpdateManager {
    /// 创建更新管理器并启动后台恢复与定时检查线程。
    pub fn new(settings: UpdateSettings) -> Self {
        let keys = TrustedKeys::embedded();
        let disabled = disabled_reason(&keys);
        let initial_status = UpdateStatus {
            state: if disabled.is_some() {
                UpdatePhase::Disabled
            } else {
                UpdatePhase::Idle
            },
            error: disabled.clone(),
            ..Default::default()
        };
        let shared = Arc::new(Shared {
            inner: Mutex::new(Inner::new(initial_status)),
            settings: Mutex::new(settings),
            waker: Mutex::new(None),
        });
        let manager = Self {
            shared: Arc::clone(&shared),
            enabled: disabled.is_none(),
        };
        if manager.enabled {
            let worker_shared = Arc::clone(&shared);
            let _ = thread::Builder::new()
                .name("rutools-updates".to_string())
                .spawn(move || {
                    restore_cached(&worker_shared);
                    thread::sleep(FIRST_CHECK_DELAY);
                    loop {
                        let settings = worker_shared.settings();
                        let next_check = worker_shared.inner.lock().unwrap().next_check_secs;
                        if settings.auto_check && now_secs() >= next_check {
                            run_check(&worker_shared);
                        }
                        thread::sleep(SCHEDULER_TICK);
                    }
                });
        }
        manager
    }

    /// 绑定 CPUI 唤醒器，便于后台状态变化时立即刷新界面。
    pub fn set_waker(&self, waker: Waker) {
        *self.shared.waker.lock().unwrap() = Some(waker);
    }

    pub fn status(&self) -> UpdateStatus {
        self.shared.inner.lock().unwrap().told()
    }

    /// 立即在后台发起一次检查（不受自动检查开关限制）。
    pub fn check_now(&self) {
        if !self.enabled {
            return;
        }
        let shared = Arc::clone(&self.shared);
        let _ = thread::Builder::new()
            .name("rutools-update-check".to_string())
            .spawn(move || run_check(&shared));
    }

    /// 同步最新更新设置；若通道变化则清空旧缓存并递增代际号。
    pub fn apply_settings(&self, next: UpdateSettings) {
        let prev_channel = {
            let mut guard = self.shared.settings.lock().unwrap();
            let prev = guard.channel.clone();
            *guard = next.clone();
            prev
        };
        if prev_channel != next.channel && self.enabled {
            let mut forgot = false;
            self.shared.update_status(|inner| forgot = inner.reset());
            if forgot {
                discard_cache();
            }
            if next.auto_check {
                self.check_now();
            }
        }
    }

    /// 锁定进入安装态并构建安装计划。
    pub fn begin_install(
        &self,
        current_version: &str,
        relaunch_hidden: bool,
    ) -> Result<InstallPlan, String> {
        let (ready, releases) = {
            let mut inner = self.shared.inner.lock().unwrap();
            let ready = inner
                .start_install()
                .ok_or_else(|| "当前没有已就绪的更新包".to_string())?;
            let releases = inner.status.releases.clone().unwrap_or_default();
            (ready, releases)
        };
        self.shared.wake();
        let just_updated = (!releases.is_empty()).then(|| JustUpdated {
            from_version: current_version.to_string(),
            to_version: ready.version.clone(),
            releases,
        });
        Ok(InstallPlan {
            ready,
            keys: TrustedKeys::embedded(),
            relaunch_hidden,
            just_updated,
        })
    }

    /// 更新助手启动失败时回滚状态；若缓存被篡改则自动清理并重新检查。
    pub fn install_failed(&self, tampered: bool, error: String) {
        self.shared
            .update_status(|inner| inner.install_failed(tampered, Some(error)));
        if tampered {
            discard_cache();
            self.check_now();
        }
    }
}

fn disabled_reason(keys: &TrustedKeys) -> Option<String> {
    let allow_dev =
        cfg!(debug_assertions) && std::env::var("RUTOOLS_ALLOW_DEV_UPDATE").as_deref() == Ok("1");
    if cfg!(debug_assertions) && !allow_dev {
        return Some("当前为调试构建，已跳过自动更新".to_string());
    }
    if keys.is_empty() {
        return Some("当前构建未配置更新公钥，暂不可用应用内更新".to_string());
    }
    None
}

fn now_secs() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs())
}

fn safe_file_name(version: &str) -> Option<String> {
    let plain = version.strip_prefix('v').unwrap_or(version);
    (!plain.is_empty()
        && plain
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+')))
    .then(|| format!("rutools_{plain}_x64.exe"))
}

fn discard_cache() {
    if let Some(dir) = apply::updates_dir()
        && dir.exists()
        && let Ok(entries) = fs::read_dir(&dir)
    {
        for entry in entries.flatten() {
            let name = entry.file_name();
            if name != apply::JUST_UPDATED_FILE {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
}

fn save_cached(mut pending: PendingRecord, bytes: &[u8]) -> Result<ReadyUpdate, String> {
    let dir = apply::updates_dir().ok_or_else(|| "找不到 %APPDATA% 数据目录".to_string())?;
    let name = safe_file_name(&pending.version).ok_or_else(|| "版本号格式无效".to_string())?;
    fs::create_dir_all(&dir).map_err(|e| format!("创建更新缓存目录失败：{e}"))?;
    let path = dir.join(&name);
    apply::write_atomic(&path, bytes).map_err(|e| format!("写入更新包缓存失败：{e}"))?;
    pending.file = name.clone();
    let json = serde_json::to_vec(&pending).map_err(|e| e.to_string())?;
    if let Err(err) = apply::write_atomic(&dir.join(apply::PENDING_FILE), &json) {
        let _ = fs::remove_file(&path);
        return Err(format!("写入更新缓存索引失败：{err}"));
    }
    if let Ok(entries) = fs::read_dir(&dir) {
        for entry in entries.flatten() {
            let other = entry.file_name();
            if other != name.as_str()
                && other != apply::PENDING_FILE
                && other != apply::JUST_UPDATED_FILE
            {
                let _ = fs::remove_file(entry.path());
            }
        }
    }
    Ok(ReadyUpdate {
        version: pending.version,
        path,
        sha256: pending.sha256,
        signature: pending.signature,
    })
}

fn restorable(pending: &PendingRecord, channel: UpdateChannel) -> bool {
    let matches_channel = pending.channel == channel
        && (channel.allow_prerelease()
            || semver::Version::parse(pending.version.trim_start_matches('v'))
                .is_ok_and(|v| v.pre.is_empty()));
    matches_channel
        && state::is_newer(&pending.version, env!("CARGO_PKG_VERSION"))
        && safe_file_name(&pending.version).as_deref() == Some(pending.file.as_str())
}

fn restore_cached(shared: &Arc<Shared>) {
    let Some(dir) = apply::updates_dir() else {
        return;
    };
    let generation = shared.inner.lock().unwrap().generation;
    let Ok(text) = fs::read_to_string(dir.join(apply::PENDING_FILE)) else {
        return;
    };
    let channel = UpdateChannel::from_store(&shared.settings().channel);
    let Some(pending) = serde_json::from_str::<PendingRecord>(&text)
        .ok()
        .filter(|p| restorable(p, channel))
    else {
        discard_cache();
        return;
    };
    let path: PathBuf = dir.join(&pending.file);
    let keys = TrustedKeys::embedded();
    let Ok(bytes) = fs::read(&path) else {
        discard_cache();
        return;
    };
    if signature::verify_artifact(
        &bytes,
        Some(&pending.sha256),
        &pending.signature,
        &keys,
        Artifact::WindowsX64Exe,
        &pending.version,
    )
    .is_err()
    {
        discard_cache();
        return;
    }
    let size = bytes.len() as u64;
    let releases = pending
        .signed_notes
        .as_ref()
        .and_then(|notes| transport::open_notes(notes, &keys, &pending.version).ok());
    shared.update_status(|inner| {
        if inner.status.state != UpdatePhase::Idle || inner.generation != generation {
            return;
        }
        inner.ready = Some(ReadyUpdate {
            version: pending.version.clone(),
            path,
            sha256: pending.sha256,
            signature: pending.signature,
        });
        inner.status = UpdateStatus {
            state: UpdatePhase::Ready,
            version: Some(pending.version),
            releases,
            date: pending.date,
            received: size,
            total: Some(size),
            source: pending.source,
            ..Default::default()
        };
    });
}

fn run_check(shared: &Arc<Shared>) {
    let Some(mut generation) = shared.inner.lock().unwrap().begin_check() else {
        shared.wake();
        return;
    };
    loop {
        check_once(shared, generation);
        let mut again = None;
        shared.update_status(|inner| again = inner.end_check(generation));
        match again {
            Some(next) => generation = next,
            None => break,
        }
    }
}

fn check_once(shared: &Arc<Shared>, generation: u64) {
    let mut skip = false;
    shared.update_status(|inner| {
        if inner.status.state == UpdatePhase::Disabled || !inner.current(generation) {
            skip = true;
            return;
        }
        if inner.ready.is_none() {
            inner.status = UpdateStatus {
                state: UpdatePhase::Checking,
                checked_at: inner.status.checked_at,
                ..Default::default()
            };
        }
    });
    if skip {
        return;
    }

    let settings = shared.settings();
    let channel = UpdateChannel::from_store(&settings.channel);
    let route = UpdateRoute::from_store(&settings.route);
    let sources = transport::sources(route, &settings.proxy);
    let installed =
        semver::Version::parse(env!("CARGO_PKG_VERSION")).expect("包版本号必须是 SemVer");

    let mut failures = Vec::new();
    let mut found = None;
    for (idx, source) in sources.iter().enumerate() {
        match fetch_manifest(source, channel, &installed) {
            Ok(update) => {
                found = Some((idx, update));
                break;
            }
            Err(err) => {
                failures.push(format!("{}：{err}", source.label()));
            }
        }
    }

    let now = now_secs();
    let Some((idx, update)) = found else {
        let message = failures.join("；");
        shared.update_found(generation, |inner| {
            inner.next_check_secs = now + RETRY_AFTER_SECS;
            if inner.ready.is_none() {
                inner.status.state = UpdatePhase::Error;
                inner.status.error = Some(message);
                inner.status.checked_at = Some(now);
            }
        });
        return;
    };

    let source_label = sources[idx].label();
    let Some(update) = update else {
        let mut had = false;
        shared.update_found(generation, |inner| {
            had = inner.ready.take().is_some();
            inner.next_check_secs = now + CHECK_EVERY_SECS;
            inner.status = UpdateStatus {
                state: UpdatePhase::UpToDate,
                checked_at: Some(now),
                source: Some(source_label),
                ..Default::default()
            };
        });
        if had {
            discard_cache();
        }
        return;
    };

    let keys = TrustedKeys::embedded();
    let releases = update
        .signed_notes
        .as_ref()
        .and_then(|notes| transport::open_notes(notes, &keys, &update.version).ok());
    let candidate = UpdateStatus {
        version: Some(update.version.clone()),
        releases: releases.clone(),
        date: update.date.clone(),
        checked_at: Some(now),
        source: Some(source_label),
        ..Default::default()
    };

    let mut taken = None;
    shared.update_found(generation, |inner| {
        inner.next_check_secs = now + CHECK_EVERY_SECS;
        taken = Some(state::take_up(inner, candidate, &update.signature));
    });
    let Some(taken) = taken else { return };
    if taken.withdrawn {
        discard_cache();
    }
    if !taken.download {
        return;
    }

    // 从成功响应清单的线路开始尝试下载，失败再回退其他线路。
    let mut order: Vec<ReleaseSource> = sources[idx..]
        .iter()
        .chain(&sources[..idx])
        .cloned()
        .collect();
    order.dedup();

    failures.clear();
    for source in order {
        let url = match source.artifact_url(&update.url) {
            Ok(url) => url,
            Err(err) => {
                failures.push(format!("{}：{err}", source.label()));
                continue;
            }
        };
        let mut received = 0u64;
        let mut last_notify = Instant::now();
        let download_result =
            transport::fetch_stream(&url, DOWNLOAD_TIMEOUT, MAX_BINARY_BYTES, |chunk, total| {
                received += chunk as u64;
                if last_notify.elapsed() >= PROGRESS_EVERY {
                    last_notify = Instant::now();
                    shared.update_found(generation, |inner| {
                        inner.status.received = received;
                        inner.status.total = total;
                    });
                }
            });
        match download_result {
            Ok(bytes) => {
                if let Err(err) = signature::verify_artifact(
                    &bytes,
                    Some(&update.sha256),
                    &update.signature,
                    &keys,
                    Artifact::WindowsX64Exe,
                    &update.version,
                ) {
                    failures.push(format!("{}：{err}", source.label()));
                    break;
                }
                let host = source.label();
                let pending = PendingRecord {
                    version: update.version.clone(),
                    channel,
                    file: String::new(),
                    sha256: update.sha256.clone(),
                    signature: update.signature.clone(),
                    date: update.date.clone(),
                    signed_notes: update.signed_notes.clone().filter(|_| releases.is_some()),
                    source: Some(host.clone()),
                };
                match save_cached(pending, &bytes) {
                    Ok(ready) => {
                        let kept = shared.update_found(generation, |inner| {
                            inner.ready = Some(ready);
                            inner.status.state = UpdatePhase::Ready;
                            inner.status.received = bytes.len() as u64;
                            inner.status.total = Some(bytes.len() as u64);
                            inner.status.source = Some(host);
                        });
                        if !kept && shared.inner.lock().unwrap().generation != generation {
                            discard_cache();
                        }
                        return;
                    }
                    Err(err) => {
                        failures.push(err);
                        break;
                    }
                }
            }
            Err(err) => {
                failures.push(format!("{}：{err}", source.label()));
            }
        }
    }

    let message = format!("下载更新失败：{}", failures.join("；"));
    shared.update_found(generation, |inner| {
        inner.next_check_secs = now + RETRY_AFTER_SECS;
        state::download_failed(inner, taken.previous, message);
    });
}

fn fetch_manifest(
    source: &ReleaseSource,
    channel: UpdateChannel,
    installed: &semver::Version,
) -> Result<Option<transport::RemoteUpdate>, TransportError> {
    let url = source
        .manifest_url(channel)
        .map_err(TransportError::InvalidAddress)?;
    let bytes = transport::fetch_stream(&url, MANIFEST_TIMEOUT, MAX_MANIFEST_BYTES, |_, _| {})?;
    let raw: serde_json::Value =
        serde_json::from_slice(&bytes).map_err(|_| TransportError::InvalidManifest)?;
    transport::parse_manifest(&raw, installed, channel.allow_prerelease())
}

/// 格式化下载字节大小。
pub fn format_bytes(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.1} MB", bytes as f64 / (1024.0 * 1024.0))
    }
}

/// 打开指定版本的 GitHub Release 页面。
pub fn open_release_page(version: &str) -> Result<(), String> {
    let plain = version.trim().trim_start_matches('v');
    if plain.is_empty()
        || !plain
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+'))
    {
        return Err("版本号格式无效".to_string());
    }
    let url = format!("{}/releases/tag/v{plain}", transport::REPO);
    crate::platform::open_path(std::ffi::OsStr::new(&url))
        .then_some(())
        .ok_or_else(|| "无法打开浏览器".to_string())
}

/// 打开项目全部 Release 列表页面。
pub fn open_releases_page() -> Result<(), String> {
    let url = format!("{}/releases", transport::REPO);
    crate::platform::open_path(std::ffi::OsStr::new(&url))
        .then_some(())
        .ok_or_else(|| "无法打开浏览器".to_string())
}

#[allow(dead_code)]
fn _unused_store_guard() -> Option<PathBuf> {
    store::data_dir()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn embedded_pubkeys_decode_successfully() {
        for key in PUBKEYS {
            assert!(
                signature::PublicKey::decode(key).is_some(),
                "内置更新公钥无法解码：{key}"
            );
        }
        let trusted = TrustedKeys::from_base64_list(PUBKEYS).expect("内置公钥列表应合法");
        assert!(!trusted.is_empty(), "PUBKEYS 不应为空");
    }
}
