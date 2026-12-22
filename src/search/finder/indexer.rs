//! 多卷后台索引调度服务（实例化，无全局可变状态）。
//!
//! 对照 `rustyfiles/crates/rf-win/src/indexer.rs` 实现：
//! - 启动时先秒开加载各卷 `.rfidx`（即刻可搜），随后尝试用免提权 USN Journal 追赶离线变更；
//! - NTFS/ReFS 日志卷每秒轮询 USN（`follow_journal`），不长期挂载 `ReadDirectoryChangesW` 句柄；
//! - 非日志卷（FAT32/exFAT/SMB/云虚拟盘）挂载 `ReadDirectoryChangesW` 监听，并带有 5m 超时熔断
//!   + 10m 静默保护防止风暴空转；
//! - 索引结构未变时每 5 分钟仅写 56B `.rfpos`，有变更时最多每 30 分钟写 `.rfidx` 主文件（死条目
//!   超 20% 时先 `compact()`）。

use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock, RwLockReadGuard};
use std::time::{Duration, Instant};

use super::drives::{self, idle_for};
use super::nameindex::{self, BuildCounters, NameIndex};
use super::scan::ExcludeRules;
use super::watcher::{WatcherGuard, spawn_directory_watcher};
use super::{BuildStats, FileEntry, usn};

const IDLE_BEFORE_WALK: Duration = Duration::from_secs(60);
const RESCAN_NETWORK: Duration = Duration::from_secs(30 * 60);
const POSITION_EVERY: Duration = Duration::from_secs(5 * 60);
const WHOLE_SAVE_EVERY: Duration = Duration::from_secs(30 * 60);
const STUCK_WALK_LIMIT: Duration = Duration::from_secs(5 * 60);
const STUCK_QUIET: Duration = Duration::from_secs(10 * 60);
const STUCK_IDLE: Duration = Duration::from_secs(2 * 60);
const SEARCH_WAIT: Duration = Duration::from_secs(2);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum State {
    Building = 0,
    Ready = 1,
    Failed = 2,
}

impl State {
    fn from_u8(v: u8) -> Self {
        match v {
            1 => Self::Ready,
            2 => Self::Failed,
            _ => Self::Building,
        }
    }
}

/// 非日志卷遍历配额判定（纯函数，便于单测验证真值表）。
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Quota {
    Go,
    Wait,
    GiveUp,
}

fn quota(
    started: Option<Instant>,
    stuck_at: Option<Instant>,
    now: Instant,
    idle: Duration,
) -> Quota {
    if let Some(since) = started
        && now.duration_since(since) >= STUCK_WALK_LIMIT
    {
        return Quota::GiveUp;
    }
    let Some(given_up) = stuck_at else {
        return Quota::Go;
    };
    if now.duration_since(given_up) >= STUCK_QUIET || idle >= STUCK_IDLE {
        Quota::Go
    } else {
        Quota::Wait
    }
}

pub(super) fn file_for(dir: &Path, root: &Path) -> PathBuf {
    let raw = root.to_string_lossy();
    let tag: String = raw
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = tag.trim_matches('_');
    let name = if trimmed.is_empty() {
        "root".to_string()
    } else if trimmed.len() <= 64 {
        trimmed.to_string()
    } else {
        // 对超长自定义目录截断并拼接完整路径的 FNV-1a 64 位哈希，防止超长或碰撞。
        let mut hash = 0xcbf2_9ce4_8422_2325u64;
        for &b in raw.as_bytes() {
            hash ^= u64::from(b);
            hash = hash.wrapping_mul(0x0100_0000_01b3);
        }
        format!("{}_{hash:016x}", &trimmed[..48])
    };
    dir.join(format!("{name}.rfidx"))
}

#[derive(Clone)]
struct SharedNotify {
    change_seq: Arc<AtomicU64>,
    waker: Arc<OnceLock<cpui::Waker>>,
    last_build_elapsed_ms: Arc<AtomicU64>,
    incrementally_updated: Arc<AtomicBool>,
    force_immediate: bool,
}

impl SharedNotify {
    fn bump(&self) {
        self.change_seq.fetch_add(1, Ordering::Release);
        if let Some(w) = self.waker.get() {
            w.wake();
        }
    }
}

struct Slot {
    root: PathBuf,
    file: PathBuf,
    index: RwLock<Option<NameIndex>>,
    state: AtomicU8,
    initial_done: AtomicBool,
    dirty: Arc<Mutex<HashSet<PathBuf>>>,
    changed_since_save: AtomicBool,
    journaled: bool,
    spinning: bool,
    network: bool,
    cloud: bool,
    rescanning: AtomicBool,
    save_lock: Mutex<()>,
    watcher: Mutex<Option<WatcherGuard>>,
    counters: Arc<BuildCounters>,
    rules: Arc<ExcludeRules>,
    stuck: Mutex<Option<Instant>>,
}

impl Slot {
    fn state(&self) -> State {
        State::from_u8(self.state.load(Ordering::Acquire))
    }

    fn stuck_at(&self) -> Option<Instant> {
        *self.stuck.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn mark_stuck(&self) {
        *self.stuck.lock().unwrap_or_else(|e| e.into_inner()) = Some(Instant::now());
    }

    fn clear_stuck(&self) {
        *self.stuck.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
}

/// 单个卷或多卷集合的后台索引管理器。
pub struct Indexer {
    slots: Vec<Arc<Slot>>,
    cancel: Arc<AtomicBool>,
    threads: Mutex<Vec<std::thread::JoinHandle<()>>>,
    stopped: AtomicBool,
    change_seq: Arc<AtomicU64>,
    dir: PathBuf,
    last_build_elapsed_ms: Arc<AtomicU64>,
    incrementally_updated: Arc<AtomicBool>,
}

/// 汇总快照数据（供 `Finder::poll()` 读取）。
pub struct IndexerSummary {
    pub ready_roots: usize,
    pub building: bool,
    pub failed_all: bool,
    pub live_entries: usize,
    pub dirs: usize,
    pub names_pool_bytes: usize,
    pub updated_at: Option<u64>,
    pub build_stats: BuildStats,
    pub elapsed_ms: Option<u64>,
    pub incrementally_updated: bool,
}

impl Indexer {
    pub fn start(
        roots: Vec<PathBuf>,
        dir: PathBuf,
        rules: Arc<ExcludeRules>,
        waker: Arc<OnceLock<cpui::Waker>>,
        force_immediate: bool,
    ) -> Arc<Self> {
        let _ = std::fs::create_dir_all(&dir);
        let cancel = Arc::new(AtomicBool::new(false));
        let change_seq = Arc::new(AtomicU64::new(0));
        let last_build_elapsed_ms = Arc::new(AtomicU64::new(u64::MAX));
        let incrementally_updated = Arc::new(AtomicBool::new(false));
        let mut slots = Vec::with_capacity(roots.len());

        for root in roots {
            let journaled = usn::query(&root).is_some();
            let spinning = drives::seek_penalty(&root) == Some(true);
            let network = drives::is_network_path(&root);
            let cloud = !journaled && !network && drives::is_cloud_drive(&root);
            let dirty = Arc::new(Mutex::new(HashSet::new()));
            let slot = Arc::new(Slot {
                file: file_for(&dir, &root),
                root: root.clone(),
                index: RwLock::new(None),
                state: AtomicU8::new(State::Building as u8),
                initial_done: AtomicBool::new(false),
                dirty: Arc::clone(&dirty),
                changed_since_save: AtomicBool::new(false),
                journaled,
                spinning,
                network,
                cloud,
                rescanning: AtomicBool::new(false),
                save_lock: Mutex::new(()),
                watcher: Mutex::new(None),
                counters: Arc::new(BuildCounters::default()),
                rules: Arc::clone(&rules),
                stuck: Mutex::new(None),
            });
            // 非日志卷从启动伊始挂递归监听，避免首轮全量遍历期间丢变更。
            if !slot.journaled {
                *slot.watcher.lock().unwrap_or_else(|e| e.into_inner()) =
                    spawn_directory_watcher(root, dir.clone(), dirty);
            }
            slots.push(slot);
        }

        let indexer = Arc::new(Self {
            slots,
            cancel: Arc::clone(&cancel),
            threads: Mutex::new(Vec::new()),
            stopped: AtomicBool::new(false),
            change_seq: Arc::clone(&change_seq),
            dir,
            last_build_elapsed_ms: Arc::clone(&last_build_elapsed_ms),
            incrementally_updated: Arc::clone(&incrementally_updated),
        });

        let mut handles = Vec::with_capacity(indexer.slots.len());
        for slot in &indexer.slots {
            let worker_slot = Arc::clone(slot);
            let cancel = Arc::clone(&cancel);
            let notify = SharedNotify {
                change_seq: Arc::clone(&change_seq),
                waker: Arc::clone(&waker),
                last_build_elapsed_ms: Arc::clone(&last_build_elapsed_ms),
                incrementally_updated: Arc::clone(&incrementally_updated),
                force_immediate,
            };
            if let Ok(h) = std::thread::Builder::new()
                .name("rt-indexer".into())
                .spawn(move || run_slot(worker_slot, cancel, notify))
            {
                handles.push(h);
            } else {
                slot.state.store(State::Failed as u8, Ordering::Release);
                slot.initial_done.store(true, Ordering::Release);
            }
        }
        *indexer.threads.lock().unwrap_or_else(|e| e.into_inner()) = handles;
        indexer
    }

    pub fn change_seq(&self) -> u64 {
        self.change_seq.load(Ordering::Acquire)
    }

    pub fn stop(&self) {
        if self.stopped.swap(true, Ordering::AcqRel) {
            return;
        }
        self.cancel.store(true, Ordering::SeqCst);
        for slot in &self.slots {
            let w = slot
                .watcher
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .take();
            drop(w);
        }
        let handles = std::mem::take(&mut *self.threads.lock().unwrap_or_else(|e| e.into_inner()));
        for h in handles {
            let _ = h.join();
        }
        for slot in &self.slots {
            save_slot(slot);
        }
    }

    pub fn cache_size_bytes(&self) -> u64 {
        let Ok(rd) = std::fs::read_dir(&self.dir) else {
            return 0;
        };
        let mut total = 0u64;
        for entry in rd.flatten() {
            let path = entry.path();
            let ext = path
                .extension()
                .and_then(|s| s.to_str())
                .map(str::to_ascii_lowercase);
            if matches!(ext.as_deref(), Some("rfidx" | "rfpos"))
                && let Ok(meta) = entry.metadata()
            {
                total = total.saturating_add(meta.len());
            }
        }
        total
    }

    pub fn summary(&self) -> IndexerSummary {
        let mut ready_roots = 0usize;
        let mut building = false;
        let mut failed_roots = 0usize;
        let mut live_entries = 0usize;
        let mut dirs = 0usize;
        let mut names_pool_bytes = 0usize;
        let mut updated_at: Option<u64> = None;
        let mut c_entries = 0usize;
        let mut c_skipped = 0usize;
        let mut c_denied = 0usize;

        for slot in &self.slots {
            match slot.state() {
                State::Ready => ready_roots += 1,
                State::Failed => failed_roots += 1,
                State::Building => {}
            }
            if !slot.initial_done.load(Ordering::Acquire) {
                building = true;
            }
            c_entries += slot.counters.entries.load(Ordering::Relaxed);
            c_skipped += slot.counters.skipped.load(Ordering::Relaxed);
            c_denied += slot.counters.denied.load(Ordering::Relaxed);
            if let Ok(guard) = slot.index.try_read()
                && let Some(ix) = guard.as_ref()
            {
                live_entries += ix.live_entries();
                dirs += ix.dir_count();
                names_pool_bytes += ix.names_pool_bytes();
                let ts = ix.updated_at();
                updated_at = Some(updated_at.map_or(ts, |prev| prev.max(ts)));
            }
        }

        let elapsed_raw = self.last_build_elapsed_ms.load(Ordering::Relaxed);
        let total_roots = self.slots.len();
        IndexerSummary {
            ready_roots,
            building,
            failed_all: total_roots > 0 && failed_roots == total_roots,
            live_entries,
            dirs,
            names_pool_bytes,
            updated_at,
            build_stats: BuildStats {
                entries: if c_entries > 0 {
                    c_entries
                } else {
                    live_entries
                },
                skipped: c_skipped,
                denied: c_denied,
            },
            elapsed_ms: (elapsed_raw != u64::MAX).then_some(elapsed_raw),
            incrementally_updated: self.incrementally_updated.load(Ordering::Relaxed),
        }
    }

    pub fn has_ready(&self) -> bool {
        self.slots.iter().any(|s| s.state() == State::Ready)
    }

    /// 跨所有就绪卷执行启动器检索，返回 `(结果, 就绪卷数量)`。
    pub fn search_all(
        &self,
        query: &str,
        include_hidden: bool,
        limit: usize,
    ) -> (Vec<(FileEntry, i32)>, usize) {
        let mut ready_roots = 0usize;
        let mut out = Vec::new();
        for slot in &self.slots {
            if slot.state() != State::Ready {
                continue;
            }
            ready_roots += 1;
            if let Some(guard) = try_read_for(&slot.index, SEARCH_WAIT)
                && let Some(ix) = guard.as_ref()
            {
                out.extend(ix.search_for_launcher(query, include_hidden, limit));
            }
        }
        let mut seen = HashSet::new();
        out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.name.cmp(&b.0.name)));
        out.retain(|(entry, _)| seen.insert(entry.path.clone()));
        out.truncate(limit);
        (out, ready_roots)
    }

    /// 跨所有就绪卷执行完整无截断检索，返回 `(全部结果, 就绪卷数量)`。
    pub fn search_complete_all(
        &self,
        fq: &crate::search::filequery::FileQuery,
        kind: Option<super::FileKind>,
        include_hidden: bool,
    ) -> (Vec<(FileEntry, i32)>, usize) {
        let mut ready_roots = 0usize;
        let mut roots: Vec<String> = Vec::new();
        let mut out = Vec::new();
        for slot in &self.slots {
            if slot.state() != State::Ready {
                continue;
            }
            ready_roots += 1;
            roots.push(slot.root.to_string_lossy().to_lowercase());
            if let Some(guard) = try_read_for(&slot.index, SEARCH_WAIT)
                && let Some(ix) = guard.as_ref()
            {
                out.extend(ix.search_complete(fq, kind, include_hidden));
            }
        }
        // 仅当多卷根之间存在前缀重叠时才分配 HashSet 去重；互不相交的盘符跳过。
        let has_overlap = roots.len() > 1
            && (0..roots.len()).any(|i| {
                ((i + 1)..roots.len()).any(|j| {
                    let (a, b) = (
                        roots[i].trim_end_matches('\\'),
                        roots[j].trim_end_matches('\\'),
                    );
                    a == b || a.starts_with(&format!("{b}\\")) || b.starts_with(&format!("{a}\\"))
                })
            });
        if has_overlap {
            let mut seen = HashSet::with_capacity(out.len());
            out.retain(|(entry, _)| seen.insert(entry.path.clone()));
        }
        (out, ready_roots)
    }

    /// 跨所有就绪卷均匀采样候选条目。
    pub fn browse_all(&self, include_hidden: bool, limit: usize) -> Vec<(FileEntry, i32)> {
        if limit == 0 {
            return Vec::new();
        }
        let ready: Vec<&Arc<Slot>> = self
            .slots
            .iter()
            .filter(|s| s.state() == State::Ready)
            .collect();
        if ready.is_empty() {
            return Vec::new();
        }
        let per = limit.div_ceil(ready.len()).max(1);
        let mut out = Vec::new();
        for slot in ready {
            if let Some(guard) = try_read_for(&slot.index, SEARCH_WAIT)
                && let Some(ix) = guard.as_ref()
            {
                out.extend(ix.browse(include_hidden, per));
            }
        }
        out.truncate(limit);
        out
    }

    /// 为指定路径匹配最具体的索引根（最长前缀胜出，与顺序无关）。
    #[cfg(test)]
    pub(super) fn most_specific_root<'a>(
        roots: impl Iterator<Item = &'a Path>,
        under: &Path,
    ) -> Option<usize> {
        let lower = under.to_string_lossy().to_lowercase();
        roots
            .enumerate()
            .filter(|(_, root)| {
                under.starts_with(root) || lower.starts_with(&root.to_string_lossy().to_lowercase())
            })
            .max_by_key(|(_, root)| root.as_os_str().len())
            .map(|(i, _)| i)
    }
}

impl Drop for Indexer {
    fn drop(&mut self) {
        self.stop();
    }
}

fn try_read_for<T>(lock: &RwLock<T>, timeout: Duration) -> Option<RwLockReadGuard<'_, T>> {
    if let Ok(guard) = lock.try_read() {
        return Some(guard);
    }
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(2));
        if let Ok(guard) = lock.try_read() {
            return Some(guard);
        }
    }
    None
}

fn wait_until_idle(cancel: &AtomicBool) -> bool {
    if cfg!(test) {
        return true;
    }
    while !cancel.load(Ordering::Relaxed) {
        if idle_for() >= IDLE_BEFORE_WALK {
            return true;
        }
        std::thread::sleep(Duration::from_secs(5));
    }
    false
}

fn save_slot(slot: &Slot) {
    let _save_guard = slot.save_lock.lock().unwrap_or_else(|e| e.into_inner());
    if !slot.changed_since_save.load(Ordering::Relaxed) {
        let pos_res = {
            let guard = slot.index.read().unwrap_or_else(|e| e.into_inner());
            guard.as_ref().map(|ix| ix.save_position(&slot.file))
        };
        match pos_res {
            None | Some(Ok(true)) => return,
            Some(_) => {}
        }
    }
    {
        let mut guard = slot.index.write().unwrap_or_else(|e| e.into_inner());
        if let Some(ix) = guard.as_mut()
            && !ix.is_empty()
            && ix.len() - ix.live() > ix.len() / 5
        {
            ix.compact();
        }
    }
    let guard = slot.index.read().unwrap_or_else(|e| e.into_inner());
    if let Some(ix) = guard.as_ref() {
        slot.changed_since_save.store(false, Ordering::Relaxed);
        if ix.save(&slot.file).is_err() {
            slot.changed_since_save.store(true, Ordering::Relaxed);
        }
    }
}

fn finish_walk(slot: &Slot, fresh: NameIndex, notify: &SharedNotify, started: Instant) {
    if !fresh.is_empty() {
        fresh.warm_pinyin();
    }
    *slot.index.write().unwrap_or_else(|e| e.into_inner()) = Some(fresh);
    slot.changed_since_save.store(true, Ordering::Relaxed);
    // 先落盘再置 Ready/initial_done，确保 `--scan` 与测试退出时 `.rfidx` 已就绪。
    save_slot(slot);
    slot.state.store(State::Ready as u8, Ordering::Release);
    notify
        .last_build_elapsed_ms
        .store(started.elapsed().as_millis() as u64, Ordering::Relaxed);
    slot.initial_done.store(true, Ordering::Release);
    notify.bump();
}

fn run_slot(slot: Arc<Slot>, cancel: Arc<AtomicBool>, notify: SharedNotify) {
    let started = Instant::now();
    // 1. 先加载已有缓存，即刻可搜。
    let loaded = match NameIndex::load(&slot.file, Arc::clone(&slot.rules)) {
        Ok(ix) if ix.root() == slot.root => {
            ix.warm_pinyin();
            *slot.index.write().unwrap_or_else(|e| e.into_inner()) = Some(ix);
            slot.state.store(State::Ready as u8, Ordering::Release);
            notify.bump();
            true
        }
        _ => false,
    };

    // 2. 通过免提权 USN Journal 追赶离线期间的变化。
    if loaded {
        let caught = nameindex::catch_up_locked(&slot.index, &cancel);
        match caught {
            Ok(changed_dirs) => {
                if changed_dirs > 0 {
                    slot.changed_since_save.store(true, Ordering::Relaxed);
                    notify.incrementally_updated.store(true, Ordering::Relaxed);
                    save_slot(&slot);
                }
                notify
                    .last_build_elapsed_ms
                    .store(started.elapsed().as_millis() as u64, Ordering::Relaxed);
                slot.initial_done.store(true, Ordering::Release);
                notify.bump();
                follow(slot, &cancel, &notify);
                return;
            }
            Err(_) if std::env::var_os("RUTOOLS_NO_REBUILD").is_some() => {
                notify
                    .last_build_elapsed_ms
                    .store(started.elapsed().as_millis() as u64, Ordering::Relaxed);
                slot.initial_done.store(true, Ordering::Release);
                notify.bump();
                follow(slot, &cancel, &notify);
                return;
            }
            Err(_) => {}
        }
    }

    // 3. 已有缓存重建或机械盘首扫：非强制模式下等待系统空闲。
    if !notify.force_immediate && (loaded || slot.spinning) && !wait_until_idle(&cancel) {
        slot.initial_done.store(true, Ordering::Release);
        notify.bump();
        return;
    }

    // 4. 日志卷直接构建；非日志卷带 5m 超时熔断保护。
    let walk_started = Instant::now();
    if slot.journaled {
        slot.counters.reset();
        let fresh = NameIndex::build_counting(
            &slot.root,
            Arc::clone(&slot.rules),
            &cancel,
            &slot.counters,
            || notify.bump(),
        );
        if !cancel.load(Ordering::Relaxed) {
            finish_walk(&slot, fresh, &notify, walk_started);
        } else {
            slot.initial_done.store(true, Ordering::Release);
            notify.bump();
            return;
        }
        follow(slot, &cancel, &notify);
        return;
    }

    let walk_stop = Arc::new(AtomicBool::new(false));
    let (s2, w2) = (Arc::clone(&slot), Arc::clone(&walk_stop));
    let change_seq = Arc::clone(&notify.change_seq);
    let waker = Arc::clone(&notify.waker);
    let walk_handle = std::thread::Builder::new()
        .name("rt-indexer-walk".into())
        .spawn(move || {
            s2.counters.reset();
            let fresh = NameIndex::build_counting(
                &s2.root,
                Arc::clone(&s2.rules),
                &w2,
                &s2.counters,
                || {
                    change_seq.fetch_add(1, Ordering::Release);
                    if let Some(w) = waker.get() {
                        w.wake();
                    }
                },
            );
            (fresh, w2.load(Ordering::Relaxed))
        });

    if let Ok(handle) = walk_handle {
        while !handle.is_finished()
            && quota(
                Some(walk_started),
                slot.stuck_at(),
                Instant::now(),
                idle_for(),
            ) != Quota::GiveUp
            && !cancel.load(Ordering::Relaxed)
        {
            std::thread::sleep(Duration::from_millis(200));
        }
        if cancel.load(Ordering::Relaxed) {
            walk_stop.store(true, Ordering::Relaxed);
        } else if !handle.is_finished()
            && quota(
                Some(walk_started),
                slot.stuck_at(),
                Instant::now(),
                idle_for(),
            ) == Quota::GiveUp
        {
            walk_stop.store(true, Ordering::Relaxed);
            slot.mark_stuck();
        }
        if let Ok((fresh, stopped)) = handle.join()
            && !stopped
            && !cancel.load(Ordering::Relaxed)
        {
            slot.clear_stuck();
            finish_walk(&slot, fresh, &notify, walk_started);
        } else {
            slot.initial_done.store(true, Ordering::Release);
            notify.bump();
        }
    } else {
        slot.state.store(State::Failed as u8, Ordering::Release);
        slot.initial_done.store(true, Ordering::Release);
        notify.bump();
    }
    if !cancel.load(Ordering::Relaxed) {
        follow(slot, &cancel, &notify);
    }
}

fn follow(slot: Arc<Slot>, cancel: &Arc<AtomicBool>, notify: &SharedNotify) {
    if slot.journaled {
        follow_journal(&slot, cancel, notify);
        return;
    }
    let mut last_save = Instant::now();
    let rescan_period = (slot.network || slot.cloud).then_some(RESCAN_NETWORK);
    let mut last_rescan = Instant::now();
    let mut seen = usn::query(&slot.root).map(|j| j.next);

    while !cancel.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_secs(1));
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        if quota(None, slot.stuck_at(), Instant::now(), idle_for()) == Quota::Wait {
            continue;
        }
        let now = usn::query(&slot.root).map(|j| j.next);
        let dirs: Vec<PathBuf> = slot
            .dirty
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .drain()
            .collect();
        if !dirs.is_empty() && nameindex::refresh_locked(&slot.index, &dirs, cancel) {
            slot.changed_since_save.store(true, Ordering::Relaxed);
            notify.incrementally_updated.store(true, Ordering::Relaxed);
            notify.bump();
        }
        if let Some(next) = seen
            && let Some(ix) = slot
                .index
                .write()
                .unwrap_or_else(|e| e.into_inner())
                .as_mut()
        {
            ix.set_journal_next(next);
        }
        seen = now;
        if let Some(period) = rescan_period
            && quota(None, slot.stuck_at(), Instant::now(), idle_for()) == Quota::Go
            && last_rescan.elapsed() >= period
            && !slot.rescanning.swap(true, Ordering::Relaxed)
        {
            last_rescan = Instant::now();
            let s2 = Arc::clone(&slot);
            let c2 = Arc::clone(cancel);
            let n2 = notify.clone();
            let _ = std::thread::Builder::new()
                .name("rt-rescan".into())
                .spawn(move || {
                    s2.counters.reset();
                    let fresh = NameIndex::build_counting(
                        &s2.root,
                        Arc::clone(&s2.rules),
                        &c2,
                        &s2.counters,
                        || {},
                    );
                    if !c2.load(Ordering::Relaxed) && !fresh.is_empty() {
                        fresh.warm_pinyin();
                        *s2.index.write().unwrap_or_else(|e| e.into_inner()) = Some(fresh);
                        s2.changed_since_save.store(true, Ordering::Relaxed);
                        save_slot(&s2);
                        n2.bump();
                    }
                    s2.rescanning.store(false, Ordering::Relaxed);
                });
        }
        maybe_periodic_save(&slot, &mut last_save);
    }
}

fn follow_journal(slot: &Slot, cancel: &AtomicBool, notify: &SharedNotify) {
    let mut last_save = Instant::now();
    let mut unreadable = 0u32;
    while !cancel.load(Ordering::Relaxed) {
        std::thread::sleep(Duration::from_secs(1));
        if cancel.load(Ordering::Relaxed) {
            break;
        }
        match nameindex::catch_up_locked(&slot.index, cancel) {
            Ok(0) => unreadable = 0,
            Ok(_) => {
                unreadable = 0;
                slot.changed_since_save.store(true, Ordering::Relaxed);
                notify.incrementally_updated.store(true, Ordering::Relaxed);
                notify.bump();
            }
            Err(usn::Gap::Unreadable) if unreadable < 10 => unreadable += 1,
            Err(_) => {
                if !wait_until_idle(cancel) {
                    return;
                }
                slot.counters.reset();
                let fresh = NameIndex::build_counting(
                    &slot.root,
                    Arc::clone(&slot.rules),
                    cancel,
                    &slot.counters,
                    || notify.bump(),
                );
                if cancel.load(Ordering::Relaxed) {
                    return;
                }
                fresh.warm_pinyin();
                *slot.index.write().unwrap_or_else(|e| e.into_inner()) = Some(fresh);
                slot.changed_since_save.store(true, Ordering::Relaxed);
                unreadable = 0;
                notify.bump();
            }
        }
        maybe_periodic_save(slot, &mut last_save);
    }
}

fn maybe_periodic_save(slot: &Slot, last_save: &mut Instant) {
    let unchanged_due =
        !slot.changed_since_save.load(Ordering::Relaxed) && last_save.elapsed() > POSITION_EVERY;
    if unchanged_due || last_save.elapsed() > WHOLE_SAVE_EVERY {
        save_slot(slot);
        *last_save = Instant::now();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn most_specific_root_picks_longest_prefix() {
        let roots = [Path::new(r"C:\"), Path::new(r"D:\"), Path::new(r"D:\Cloud")];
        let pick = |p: &str| Indexer::most_specific_root(roots.iter().copied(), Path::new(p));
        assert_eq!(pick(r"D:\Cloud\Docs\a.txt"), Some(2));
        assert_eq!(pick(r"d:\cloud\x"), Some(2));
        assert_eq!(pick(r"D:\Other\a.txt"), Some(1));
        assert_eq!(pick(r"C:\Users"), Some(0));
        assert_eq!(pick(r"E:\none"), None);
    }

    #[test]
    fn non_journaled_walk_quota_truth_table() {
        let now = Instant::now();
        let expired = now - STUCK_WALK_LIMIT;
        assert_eq!(
            quota(Some(expired), None, now, Duration::ZERO),
            Quota::GiveUp
        );
        assert_eq!(quota(Some(now), None, now, Duration::ZERO), Quota::Go);
        assert_eq!(quota(None, None, now, Duration::ZERO), Quota::Go);
        let stuck = now - Duration::from_secs(10);
        assert_eq!(quota(None, Some(stuck), now, Duration::ZERO), Quota::Wait);
        assert_eq!(quota(None, Some(stuck), now, STUCK_IDLE), Quota::Go);
        assert_eq!(
            quota(None, Some(stuck), now + STUCK_QUIET, Duration::ZERO),
            Quota::Go
        );
    }

    #[test]
    fn file_for_short_and_long_paths() {
        let dir = Path::new(r"C:\cache");
        assert_eq!(file_for(dir, Path::new(r"C:\")), dir.join("c.rfidx"));
        assert_eq!(file_for(dir, Path::new(r"\")), dir.join("root.rfidx"));
        let deep_a = format!(
            r"D:\{}\alpha",
            std::iter::repeat_n("segment", 12)
                .collect::<Vec<_>>()
                .join(r"\")
        );
        let deep_b = format!(
            r"D:\{}\beta",
            std::iter::repeat_n("segment", 12)
                .collect::<Vec<_>>()
                .join(r"\")
        );
        let fa = file_for(dir, Path::new(&deep_a));
        let fb = file_for(dir, Path::new(&deep_b));
        let name_a = fa.file_name().unwrap().to_string_lossy();
        let name_b = fb.file_name().unwrap().to_string_lossy();
        assert!(name_a.ends_with(".rfidx"));
        assert_eq!(name_a.len(), 48 + 1 + 16 + ".rfidx".len());
        assert_ne!(name_a, name_b);
    }

    #[test]
    fn start_catches_up_from_journal_and_saves() {
        let base = std::env::temp_dir().join(format!("rt-indexer-catchup-{}", std::process::id()));
        let root = base.join("tree");
        let cache_dir = base.join("index");
        let _ = std::fs::remove_dir_all(&base);
        std::fs::create_dir_all(root.join("sub")).unwrap();
        std::fs::create_dir_all(&cache_dir).unwrap();
        if usn::query(&root).is_none() {
            let _ = std::fs::remove_dir_all(&base);
            return;
        }
        std::fs::write(root.join("sub/eski.txt"), b"x").unwrap();
        let file = file_for(&cache_dir, &root);
        let initial = NameIndex::build(&root, Arc::default(), &AtomicBool::new(false));
        initial.save(&file).unwrap();
        let saved_at = std::fs::metadata(&file).unwrap().modified().unwrap();
        std::thread::sleep(Duration::from_millis(50));
        std::fs::write(root.join("sub/yeni.txt"), b"x").unwrap();

        let indexer = Indexer::start(
            vec![root.clone()],
            cache_dir,
            Arc::default(),
            Arc::new(OnceLock::new()),
            true,
        );
        let deadline = Instant::now() + Duration::from_secs(10);
        loop {
            let saved = std::fs::metadata(&file)
                .ok()
                .and_then(|m| m.modified().ok())
                .is_some_and(|m| m > saved_at);
            let (hits, ready) = indexer.search_all("yeni", false, 10);
            if saved && ready > 0 && hits.iter().any(|(f, _)| f.name == "yeni.txt") {
                break;
            }
            assert!(Instant::now() < deadline, "未在超时前完成 USN 追赶与落盘");
            std::thread::sleep(Duration::from_millis(50));
        }
        indexer.stop();
        let _ = std::fs::remove_dir_all(&base);
    }
}
