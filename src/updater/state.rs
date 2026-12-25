//! 应用内更新的状态机与数据结构。
//!
//! 仅管理状态流转、代际隔离（防止通道切换竞态）与安装互斥，不触碰网络或磁盘。

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::store;

/// 更新通道。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateChannel {
    #[default]
    Stable,
    Beta,
}

impl UpdateChannel {
    pub fn from_store(raw: &str) -> Self {
        if raw.eq_ignore_ascii_case(store::UPDATE_CHANNEL_BETA) {
            Self::Beta
        } else {
            Self::Stable
        }
    }

    pub fn allow_prerelease(self) -> bool {
        self == Self::Beta
    }

    pub fn manifest_file(self) -> &'static str {
        match self {
            Self::Stable => "latest.json",
            Self::Beta => "beta.json",
        }
    }
}

/// 下载线路策略。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum UpdateRoute {
    #[default]
    Auto,
    Direct,
    Proxy,
}

impl UpdateRoute {
    pub fn from_store(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            store::UPDATE_ROUTE_DIRECT => Self::Direct,
            store::UPDATE_ROUTE_PROXY => Self::Proxy,
            _ => Self::Auto,
        }
    }
}

/// 更新生命周期阶段。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum UpdatePhase {
    Disabled,
    #[default]
    Idle,
    Checking,
    UpToDate,
    Downloading,
    Ready,
    Installing,
    Error,
}

/// 单条版本变更记录。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReleaseEntry {
    pub version: String,
    pub date: String,
    pub notes: String,
}

/// 清单中的签名更新说明信封。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SignedNotes {
    pub release_notes: String,
    pub signature: String,
}

/// 签名更新说明解码后的载荷。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct NotesPayload {
    pub version: String,
    pub releases: Vec<ReleaseEntry>,
}

/// 暴露给 UI 的更新状态快照。
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct UpdateStatus {
    pub state: UpdatePhase,
    pub version: Option<String>,
    pub releases: Option<Vec<ReleaseEntry>>,
    pub date: Option<String>,
    pub received: u64,
    pub total: Option<u64>,
    pub error: Option<String>,
    pub checked_at: Option<u64>,
    pub source: Option<String>,
    pub checks_ended: u64,
}

/// 已下载并验签通过、等待安装的更新包。
#[derive(Clone, Debug)]
pub struct ReadyUpdate {
    pub version: String,
    pub path: PathBuf,
    pub sha256: String,
    pub signature: String,
}

/// 重启后向用户展示「刚更新完成」的说明数据。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JustUpdated {
    pub from_version: String,
    pub to_version: String,
    pub releases: Vec<ReleaseEntry>,
}

/// 持有代际号与互斥标记的内部状态机。
pub(crate) struct Inner {
    pub(crate) status: UpdateStatus,
    pub(crate) ready: Option<ReadyUpdate>,
    pub(crate) next_check_secs: u64,
    checking: Option<u64>,
    again: bool,
    pub(crate) generation: u64,
    ended: u64,
}

impl Inner {
    pub(crate) fn new(status: UpdateStatus) -> Self {
        Self {
            status,
            ready: None,
            next_check_secs: 0,
            checking: None,
            again: false,
            generation: 0,
            ended: 0,
        }
    }

    /// 导出当前对外状态（附带已结束的检查计数）。
    pub(crate) fn told(&self) -> UpdateStatus {
        UpdateStatus {
            checks_ended: self.ended,
            ..self.status.clone()
        }
    }

    /// 切换通道时忘记旧缓存并递增代际号；禁用或安装中拒绝重置。
    pub(crate) fn reset(&mut self) -> bool {
        if matches!(
            self.status.state,
            UpdatePhase::Disabled | UpdatePhase::Installing
        ) {
            return false;
        }
        self.generation += 1;
        self.again = false;
        self.ready = None;
        self.next_check_secs = 0;
        self.status = UpdateStatus {
            state: UpdatePhase::Idle,
            ..Default::default()
        };
        true
    }

    /// 尝试开始一次检查；若已有旧代际检查正在运行，则标记结束后补查一次。
    pub(crate) fn begin_check(&mut self) -> Option<u64> {
        if matches!(
            self.status.state,
            UpdatePhase::Disabled | UpdatePhase::Installing
        ) {
            return None;
        }
        let Some(running) = self.checking else {
            self.checking = Some(self.generation);
            return Some(self.generation);
        };
        if running != self.generation {
            self.again = true;
            self.status.state = UpdatePhase::Checking;
        }
        None
    }

    /// 结束当前代际检查；若期间发生通道重置且有排队检查，返回新代际号继续执行。
    pub(crate) fn end_check(&mut self, generation: u64) -> Option<u64> {
        self.ended += 1;
        if self.again && self.generation != generation {
            self.again = false;
            self.checking = Some(self.generation);
            return Some(self.generation);
        }
        self.again = false;
        self.checking = None;
        None
    }

    /// 判断检查结果是否仍然有效。
    pub(crate) fn current(&self, generation: u64) -> bool {
        self.generation == generation && self.status.state != UpdatePhase::Installing
    }

    /// 标记进入安装状态，并返回待安装更新包。
    pub(crate) fn start_install(&mut self) -> Option<ReadyUpdate> {
        let ready = self
            .ready
            .clone()
            .filter(|_| self.status.state == UpdatePhase::Ready)?;
        self.status.state = UpdatePhase::Installing;
        self.status.error = None;
        Some(ready)
    }

    /// 安装启动失败时回滚状态；若缓存文件被篡改则丢弃缓存并触发重下。
    pub(crate) fn install_failed(&mut self, changed: bool, error: Option<String>) {
        if self.status.state != UpdatePhase::Installing {
            return;
        }
        if changed {
            self.ready = None;
            self.next_check_secs = 0;
            self.status.state = UpdatePhase::Error;
        } else {
            self.status.state = UpdatePhase::Ready;
        }
        self.status.error = error;
    }
}

/// 比较 SemVer 优先级（忽略构建元数据）。
pub(crate) fn ranks_above(version: &str, than: &str) -> bool {
    let a = semver::Version::parse(version.trim_start_matches('v'));
    let b = semver::Version::parse(than.trim_start_matches('v'));
    matches!((a, b), (Ok(a), Ok(b)) if a.cmp_precedence(&b).is_gt())
}

/// 判断 `version` 是否严格高于 `than`。
pub(crate) fn is_newer(version: &str, than: &str) -> bool {
    let a = semver::Version::parse(version.trim_start_matches('v'));
    let b = semver::Version::parse(than.trim_start_matches('v'));
    matches!((a, b), (Ok(a), Ok(b)) if a > b)
}

/// 接收一次检查发现的新版本后的动作建议。
pub(crate) struct TakenUp {
    pub(crate) download: bool,
    pub(crate) previous: Option<UpdateStatus>,
    pub(crate) withdrawn: bool,
}

/// 应用检查发现的新版本：检测撤回、复用已缓存包或切换为下载中。
pub(crate) fn take_up(inner: &mut Inner, found: UpdateStatus, signature: &str) -> TakenUp {
    let withdrawn = inner.ready.as_ref().is_some_and(|r| {
        found
            .version
            .as_deref()
            .is_some_and(|v| ranks_above(&r.version, v))
    });
    if withdrawn {
        inner.ready = None;
    }
    let kept = inner.ready.as_ref().is_some_and(|r| {
        found.version.as_deref() == Some(r.version.as_str()) && r.signature == signature
    });
    let previous = (inner.ready.is_some() && !kept && inner.status.state == UpdatePhase::Ready)
        .then(|| inner.status.clone());
    let size = if kept { inner.status.total } else { None };
    inner.status = UpdateStatus {
        state: if kept {
            UpdatePhase::Ready
        } else {
            UpdatePhase::Downloading
        },
        received: size.unwrap_or_default(),
        total: size,
        ..found
    };
    TakenUp {
        download: !kept,
        previous,
        withdrawn,
    }
}

/// 下载失败时：若已有旧的可安装缓存则恢复它，否则置为 Error。
pub(crate) fn download_failed(inner: &mut Inner, previous: Option<UpdateStatus>, error: String) {
    match previous.filter(|_| inner.ready.is_some()) {
        Some(offer) => inner.status = offer,
        None => {
            inner.status.state = UpdatePhase::Error;
            inner.status.error = Some(error);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ready_item(version: &str, sig: &str) -> ReadyUpdate {
        ReadyUpdate {
            version: version.to_string(),
            path: PathBuf::from(format!("C:\\cache\\rutools_{version}.exe")),
            sha256: "a".repeat(64),
            signature: sig.to_string(),
        }
    }

    #[test]
    fn reset_bumps_generation_and_queues_follow_up_check() {
        let mut inner = Inner::new(UpdateStatus::default());
        let gen0 = inner.begin_check().unwrap();
        assert_eq!(gen0, 0);
        // 同代际重复请求直接合并。
        assert_eq!(inner.begin_check(), None);
        assert!(!inner.again);

        assert!(inner.reset());
        assert_eq!(inner.generation, 1);
        assert!(!inner.current(gen0));
        assert!(inner.current(1));

        // 切换通道后发起新检查，排队到旧检查结束。
        assert_eq!(inner.begin_check(), None);
        assert!(inner.again);
        assert_eq!(inner.status.state, UpdatePhase::Checking);

        assert_eq!(inner.end_check(gen0), Some(1));
        assert_eq!(inner.told().checks_ended, 1);
        assert_eq!(inner.end_check(1), None);
        assert_eq!(inner.told().checks_ended, 2);
    }

    #[test]
    fn withdrawn_version_clears_ready_cache_and_failure_keeps_older_valid_cache() {
        let mut inner = Inner::new(UpdateStatus {
            state: UpdatePhase::Ready,
            version: Some("0.3.0".to_string()),
            total: Some(100),
            ..Default::default()
        });
        inner.ready = Some(ready_item("0.3.0", "sig-3"));

        // 线上回退到 0.2.0：视为撤回 0.3.0。
        let taken = take_up(
            &mut inner,
            UpdateStatus {
                version: Some("0.2.0".to_string()),
                ..Default::default()
            },
            "sig-2",
        );
        assert!(taken.withdrawn);
        assert!(taken.download);
        assert!(taken.previous.is_none());
        assert!(inner.ready.is_none());

        // 已有 0.2.0，检查到 0.4.0 且下载失败时应保留 0.2.0。
        inner.ready = Some(ready_item("0.2.0", "sig-2"));
        inner.status.state = UpdatePhase::Ready;
        inner.status.version = Some("0.2.0".to_string());
        let taken2 = take_up(
            &mut inner,
            UpdateStatus {
                version: Some("0.4.0".to_string()),
                ..Default::default()
            },
            "sig-4",
        );
        assert!(!taken2.withdrawn);
        assert!(taken2.previous.is_some());
        download_failed(&mut inner, taken2.previous, "network".to_string());
        assert_eq!(inner.status.state, UpdatePhase::Ready);
        assert_eq!(inner.status.version.as_deref(), Some("0.2.0"));
    }

    #[test]
    fn install_transitions_and_tampered_rollback() {
        let mut inner = Inner::new(UpdateStatus {
            state: UpdatePhase::Ready,
            version: Some("0.2.0".to_string()),
            ..Default::default()
        });
        inner.ready = Some(ready_item("0.2.0", "sig"));

        assert!(inner.start_install().is_some());
        assert_eq!(inner.status.state, UpdatePhase::Installing);
        assert!(!inner.reset());

        // 取消或启动失败且文件未篡改：回到 Ready。
        inner.install_failed(false, Some("cancelled".to_string()));
        assert_eq!(inner.status.state, UpdatePhase::Ready);
        assert!(inner.ready.is_some());

        // 再次安装遇到文件篡改：清空 ready 并转 Error。
        assert!(inner.start_install().is_some());
        inner.install_failed(true, Some("tampered".to_string()));
        assert_eq!(inner.status.state, UpdatePhase::Error);
        assert!(inner.ready.is_none());
    }
}
