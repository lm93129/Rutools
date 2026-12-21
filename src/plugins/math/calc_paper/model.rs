//! 计算稿纸数据模型、归一化不变量、多稿纸操作、Enter 带入与撤销/重做状态机。
//!
//! 所有涉及时间的函数均接受显式注入的 `now_ms: u64`，便于纯函数单测。
//! 持久化 schema v1 中**绝不**保存计算结果或缓存字段。

use std::collections::HashSet;
use std::time::{SystemTime, UNIX_EPOCH};

use chrono::{Local, TimeZone};
use serde::{Deserialize, Serialize};

/// 持久化 JSON schema 版本号。
pub const SCHEMA_VERSION: u32 = 1;
/// 撤销栈最大步数。
pub const MAX_UNDO: usize = 50;
/// 同一输入框连续打字的合并阈值（毫秒）。
pub const TYPING_MERGE_MS: u64 = 500;

fn default_next_line_key() -> u64 {
    1
}

fn default_degrees() -> bool {
    true
}

/// 单行算式与备注；不含 result 字段。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalcLine {
    pub key: u64,
    #[serde(default)]
    pub expression: String,
    #[serde(default)]
    pub remark: String,
}

impl CalcLine {
    pub fn blank(key: u64) -> Self {
        Self {
            key,
            expression: String::new(),
            remark: String::new(),
        }
    }

    /// 表达式与备注去首尾空白后均为空时视为空白行。
    /// 只有备注没有表达式的行不算空白。
    pub fn is_blank(&self) -> bool {
        self.expression.trim().is_empty() && self.remark.trim().is_empty()
    }
}

/// 单张计算稿纸。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalcPaper {
    pub id: String,
    #[serde(default)]
    pub label: String,
    #[serde(default)]
    pub created_at: u64,
    #[serde(default)]
    pub updated_at: u64,
    #[serde(default)]
    pub locked: bool,
    #[serde(default)]
    pub lines: Vec<CalcLine>,
}

impl CalcPaper {
    /// 没有任何非空白行时视为空白稿纸。
    pub fn is_blank(&self) -> bool {
        !self.lines.iter().any(|line| !line.is_blank())
    }

    /// 返回第一行的 key（若有）。
    pub fn first_line_key(&self) -> Option<u64> {
        self.lines.first().map(|line| line.key)
    }

    /// 返回最后一个非空白行的索引（若有）。
    pub fn has_line(&self, key: u64) -> bool {
        self.lines.iter().any(|line| line.key == key)
    }
}

/// 计算稿纸完整持久化存储结构（schema v1）。
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct CalcStore {
    pub version: u32,
    #[serde(default)]
    pub current_paper_id: Option<String>,
    #[serde(default = "default_next_line_key")]
    pub next_line_key: u64,
    #[serde(default = "default_degrees")]
    pub degrees: bool,
    #[serde(default)]
    pub papers: Vec<CalcPaper>,
    /// 已签发过的最大 `paper-<ms>` 时间戳，避免同毫秒创建或删除后复用 id。
    #[serde(skip)]
    max_issued_paper_ts: Option<u64>,
}

impl CalcStore {
    /// 内存默认 store：恰有一张空白稿纸、一条空白行、DEG 模式；不写盘。
    pub fn new_default(now_ms: u64) -> Self {
        let mut store = Self {
            version: SCHEMA_VERSION,
            current_paper_id: None,
            next_line_key: 1,
            degrees: true,
            papers: Vec::new(),
            max_issued_paper_ts: None,
        };
        store.new_paper(now_ms);
        store
    }

    /// 分配全库单调唯一的稳定行 key。
    pub fn alloc_line_key(&mut self) -> u64 {
        let key = self.next_line_key.max(1);
        self.next_line_key = key.saturating_add(1);
        key
    }

    /// 根据已有稿纸 id 同步已签发最大时间戳。
    fn sync_max_issued_paper_ts(&mut self) {
        for paper in &self.papers {
            if let Some(ts) = parse_paper_id_ts(&paper.id) {
                self.max_issued_paper_ts =
                    Some(self.max_issued_paper_ts.map_or(ts, |prev| prev.max(ts)));
            }
        }
    }

    /// 生成全库唯一且删除后不复用的 `paper-<ms>` id。
    pub fn next_unique_paper_id(&mut self, now_ms: u64) -> String {
        self.sync_max_issued_paper_ts();
        let mut ts = match self.max_issued_paper_ts {
            Some(prev) if prev >= now_ms => prev.saturating_add(1),
            _ => now_ms,
        };
        while self.papers.iter().any(|p| p.id == format!("paper-{ts}")) {
            ts = ts.saturating_add(1);
        }
        self.max_issued_paper_ts = Some(ts);
        format!("paper-{ts}")
    }

    /// 确保所有行 key 非 0 且全库唯一，并把 `next_line_key` 提升至最大值 + 1。
    fn normalize_keys(&mut self) {
        let mut max_key = 0u64;
        for paper in &self.papers {
            for line in &paper.lines {
                if line.key > max_key {
                    max_key = line.key;
                }
            }
        }
        if self.next_line_key <= max_key {
            self.next_line_key = max_key.saturating_add(1);
        }
        self.next_line_key = self.next_line_key.max(1);

        let mut seen = HashSet::new();
        let mut next_key = self.next_line_key;
        for paper in &mut self.papers {
            for line in &mut paper.lines {
                if line.key == 0 || !seen.insert(line.key) {
                    let reassigned = next_key.max(1);
                    next_key = reassigned.saturating_add(1);
                    line.key = reassigned;
                    seen.insert(reassigned);
                }
            }
        }
        self.next_line_key = next_key.max(1);
    }

    /// 从磁盘加载后的归一化：删去全部空白稿纸，修正每张稿纸的尾部占位行，
    /// 回退无效 `current_paper_id` 至 `updated_at` 最新的一张；若全空则新建空白稿纸。
    pub fn normalize_loaded(&mut self, now_ms: u64) {
        self.version = SCHEMA_VERSION;
        self.sync_max_issued_paper_ts();
        self.normalize_keys();
        self.papers.retain(|paper| !paper.is_blank());
        for paper in &mut self.papers {
            normalize_paper_lines(paper, &mut self.next_line_key);
        }
        self.ensure_valid_current_or_new(now_ms);
    }

    /// 运行时状态变更后的归一化：保留当前稿纸（即使为空白），移除其余空白稿纸，
    /// 保证未锁定稿纸末尾恰有一行空白占位，锁定稿纸无末尾空白占位。
    pub fn normalize_live(&mut self, now_ms: u64) {
        self.version = SCHEMA_VERSION;
        self.sync_max_issued_paper_ts();
        self.normalize_keys();
        let current_id = self.current_paper_id.clone();
        self.papers
            .retain(|paper| !paper.is_blank() || current_id.as_deref() == Some(paper.id.as_str()));
        for paper in &mut self.papers {
            if paper.is_blank() && paper.locked {
                paper.locked = false;
            }
            normalize_paper_lines(paper, &mut self.next_line_key);
        }
        self.ensure_valid_current_or_new(now_ms);
    }

    /// 供写盘使用的副本：过滤所有空白稿纸（含当前为空白时），当前为空白则 `current_paper_id = None`。
    pub fn for_persistence(&self) -> CalcStore {
        let mut copy = self.clone();
        copy.version = SCHEMA_VERSION;
        copy.normalize_keys();
        copy.papers.retain(|paper| !paper.is_blank());
        for paper in &mut copy.papers {
            normalize_paper_lines(paper, &mut copy.next_line_key);
        }
        let valid = copy
            .current_paper_id
            .as_deref()
            .is_some_and(|id| copy.papers.iter().any(|p| p.id == id));
        if !valid {
            copy.current_paper_id = None;
        }
        copy
    }

    fn ensure_valid_current_or_new(&mut self, now_ms: u64) {
        let valid = self
            .current_paper_id
            .as_deref()
            .is_some_and(|id| self.papers.iter().any(|p| p.id == id));
        if valid {
            return;
        }
        if let Some(best) = self.papers.iter().max_by(|a, b| {
            a.updated_at
                .cmp(&b.updated_at)
                .then_with(|| a.id.cmp(&b.id))
        }) {
            self.current_paper_id = Some(best.id.clone());
        } else {
            self.new_paper(now_ms);
        }
    }

    /// 新建一张空白稿纸并设为当前稿纸；返回新建稿纸 id。
    pub fn new_paper(&mut self, now_ms: u64) -> String {
        let id = self.next_unique_paper_id(now_ms);
        let key = self.alloc_line_key();
        let paper = CalcPaper {
            id: id.clone(),
            label: local_label(now_ms),
            created_at: now_ms,
            updated_at: now_ms,
            locked: false,
            lines: vec![CalcLine::blank(key)],
        };
        self.papers.push(paper);
        self.current_paper_id = Some(id.clone());
        self.normalize_live(now_ms);
        id
    }

    /// 取当前稿纸不可变引用。
    pub fn current_paper(&self) -> Option<&CalcPaper> {
        let id = self.current_paper_id.as_deref()?;
        self.papers.iter().find(|paper| paper.id == id)
    }

    /// 取当前稿纸可变引用。
    pub fn current_paper_mut(&mut self) -> Option<&mut CalcPaper> {
        let id = self.current_paper_id.as_deref()?;
        self.papers.iter_mut().find(|paper| paper.id == id)
    }

    /// 按 `created_at` 降序（同毫秒按 `id` 降序）返回稿纸下标。
    pub fn sorted_paper_indices(&self) -> Vec<usize> {
        let mut indices: Vec<usize> = (0..self.papers.len()).collect();
        indices.sort_by(|&a, &b| {
            let pa = &self.papers[a];
            let pb = &self.papers[b];
            pb.created_at
                .cmp(&pa.created_at)
                .then_with(|| pb.id.cmp(&pa.id))
        });
        indices
    }

    /// 稿纸页内搜索：按空格拆词做 AND，匹配 `label`、任一行 `expression` 或 `remark`
    /// （Unicode 小写子串匹配，不区分大小写）。返回按 `created_at` 降序的下标。
    pub fn filter_paper_indices(&self, query: &str) -> Vec<usize> {
        let terms: Vec<String> = query
            .split_whitespace()
            .map(str::to_lowercase)
            .filter(|s| !s.is_empty())
            .collect();
        let ordered = self.sorted_paper_indices();
        if terms.is_empty() {
            return ordered;
        }
        ordered
            .into_iter()
            .filter(|&idx| paper_matches_terms(&self.papers[idx], &terms))
            .collect()
    }

    /// 切换到指定稿纸；不改变 `updated_at`；自动清理之前遗弃的空白稿纸。
    /// 返回目标稿纸第一行的 key（若有）。
    pub fn select_paper(&mut self, paper_id: &str, now_ms: u64) -> Option<u64> {
        if !self.papers.iter().any(|p| p.id == paper_id) {
            return None;
        }
        self.current_paper_id = Some(paper_id.to_string());
        self.normalize_live(now_ms);
        self.current_paper().and_then(CalcPaper::first_line_key)
    }

    /// 重命名当前稿纸；去首尾空白后为空时拒绝。
    pub fn rename_current(&mut self, new_label: &str, now_ms: u64) -> Result<(), &'static str> {
        let trimmed = new_label.trim();
        if trimmed.is_empty() {
            return Err("稿纸名称不能为空");
        }
        let paper = self.current_paper_mut().ok_or("当前没有可重命名的稿纸")?;
        paper.label = trimmed.to_string();
        paper.updated_at = now_ms;
        Ok(())
    }

    /// 切换当前稿纸锁定状态；空稿纸禁止锁定。
    pub fn toggle_lock_current(&mut self, now_ms: u64) -> Result<bool, &'static str> {
        let paper = self.current_paper_mut().ok_or("当前没有可操作的稿纸")?;
        if !paper.locked && paper.is_blank() {
            return Err("空稿纸不能锁定");
        }
        paper.locked = !paper.locked;
        paper.updated_at = now_ms;
        let locked = paper.locked;
        self.normalize_live(now_ms);
        Ok(locked)
    }

    /// 清空当前稿纸（保留 id 与 label，`locked = false`）；锁定状态拒绝。
    pub fn clear_current(&mut self, now_ms: u64) -> Result<u64, &'static str> {
        let locked = self.current_paper().is_some_and(|p| p.locked);
        if locked {
            return Err("稿纸已锁定，请先解锁后再清空");
        }
        let new_key = self.alloc_line_key();
        let paper = self.current_paper_mut().ok_or("当前没有可清空的稿纸")?;
        paper.locked = false;
        paper.lines = vec![CalcLine::blank(new_key)];
        paper.updated_at = now_ms;
        self.normalize_live(now_ms);
        Ok(self
            .current_paper()
            .and_then(CalcPaper::first_line_key)
            .unwrap_or(new_key))
    }

    /// 删除当前稿纸；剩余中选最近创建的一张；删空后新建空白稿纸。返回新焦点行 key。
    pub fn delete_current(&mut self, now_ms: u64) -> u64 {
        let Some(current_id) = self.current_paper_id.clone() else {
            self.new_paper(now_ms);
            return self
                .current_paper()
                .and_then(CalcPaper::first_line_key)
                .unwrap_or(1);
        };
        self.papers.retain(|p| p.id != current_id);
        self.current_paper_id = self
            .sorted_paper_indices()
            .first()
            .map(|&idx| self.papers[idx].id.clone());
        if self.current_paper_id.is_none() {
            self.new_paper(now_ms);
        } else {
            self.normalize_live(now_ms);
        }
        self.current_paper()
            .and_then(CalcPaper::first_line_key)
            .unwrap_or(1)
    }

    /// 清空全部稿纸（含锁定稿纸），并立即新建一张空白稿纸。返回新焦点行 key。
    pub fn clear_all(&mut self, now_ms: u64) -> u64 {
        self.papers.clear();
        self.current_paper_id = None;
        self.new_paper(now_ms);
        self.current_paper()
            .and_then(CalcPaper::first_line_key)
            .unwrap_or(1)
    }

    /// 应用来自主搜索的数字 `seed` 预填；返回被填入并应聚焦的行 key。
    ///
    /// - 当前稿纸已锁定：先新建一张空白稿纸再填入；
    /// - 当前稿纸未锁定且末尾为空白占位行：写入该占位行并再补新占位行；
    /// - 当前稿纸末尾非空：追加新行，绝不覆盖已有内容。
    pub fn apply_prefill(&mut self, seed: &str, now_ms: u64) -> Option<u64> {
        let cleaned = seed.trim();
        if cleaned.is_empty() {
            return None;
        }
        let locked = self.current_paper().is_some_and(|p| p.locked);
        if locked || self.current_paper().is_none() {
            self.new_paper(now_ms);
        }
        let new_line_key = self.alloc_line_key();
        let paper = self.current_paper_mut()?;
        let target_key = if let Some(last) = paper.lines.last_mut()
            && last.is_blank()
        {
            last.expression = cleaned.to_string();
            last.key
        } else {
            paper.lines.push(CalcLine {
                key: new_line_key,
                expression: cleaned.to_string(),
                remark: String::new(),
            });
            new_line_key
        };
        paper.updated_at = now_ms;
        self.normalize_live(now_ms);
        Some(target_key)
    }
}

/// 归一化单张稿纸的末尾空白行：
/// - 未锁定：折叠多余末尾空白行（pop 末尾，保留用户正在编辑的上一空行），确保末尾恰有一行空白；
/// - 锁定：删除所有末尾空白占位行；
/// - 不删除中间的空白行。
pub fn normalize_paper_lines(paper: &mut CalcPaper, next_line_key: &mut u64) {
    if paper.locked {
        while paper.lines.last().is_some_and(CalcLine::is_blank) {
            paper.lines.pop();
        }
        return;
    }
    while paper.lines.len() >= 2
        && paper.lines[paper.lines.len() - 1].is_blank()
        && paper.lines[paper.lines.len() - 2].is_blank()
    {
        paper.lines.pop();
    }
    if paper.lines.is_empty() || !paper.lines.last().is_some_and(CalcLine::is_blank) {
        let key = (*next_line_key).max(1);
        *next_line_key = key.saturating_add(1);
        paper.lines.push(CalcLine::blank(key));
    }
}

/// 处理在表达式行按下 Enter：
/// - 锁定或当前是最后一行 → `None`；
/// - 下一行为空白占位行且当前行有可用 `plain` 结果 → 把 `plain`（无逗号）写入下一行、补新末尾空白占位、返回 `Some((next_key, true))`；
/// - 其余情况（下一行已有内容，或当前行出错/为空）→ 不改内容，返回 `Some((next_key, false))` 仅移焦点。
pub fn enter_result(
    paper: &mut CalcPaper,
    current_key: u64,
    current_plain: Option<&str>,
    next_line_key: &mut u64,
    now_ms: u64,
) -> Option<(u64, bool)> {
    if paper.locked {
        return None;
    }
    let idx = paper
        .lines
        .iter()
        .position(|line| line.key == current_key)?;
    let next_idx = idx + 1;
    if next_idx >= paper.lines.len() {
        return None;
    }
    let next_key = paper.lines[next_idx].key;
    let next_is_blank = paper.lines[next_idx].is_blank();
    if next_is_blank && let Some(plain) = current_plain {
        paper.lines[next_idx].expression = plain.to_string();
        paper.updated_at = now_ms;
        normalize_paper_lines(paper, next_line_key);
        return Some((next_key, true));
    }
    Some((next_key, false))
}

/// 焦点离开某行时：如果该行不是末尾占位行且仍为空白，则移除之并返回相邻焦点行 key（优先下一行）。
pub fn cleanup_blank_line_on_blur(paper: &mut CalcPaper, key: u64, now_ms: u64) -> Option<u64> {
    if paper.locked {
        return None;
    }
    let idx = paper.lines.iter().position(|line| line.key == key)?;
    let is_last = idx + 1 == paper.lines.len();
    if is_last || !paper.lines[idx].is_blank() {
        return None;
    }
    paper.lines.remove(idx);
    paper.updated_at = now_ms;
    paper
        .lines
        .get(idx)
        .or_else(|| idx.checked_sub(1).and_then(|prev| paper.lines.get(prev)))
        .map(|line| line.key)
}

fn paper_matches_terms(paper: &CalcPaper, terms: &[String]) -> bool {
    let label = paper.label.to_lowercase();
    let lines_lower: Vec<(String, String)> = paper
        .lines
        .iter()
        .map(|l| (l.expression.to_lowercase(), l.remark.to_lowercase()))
        .collect();
    terms.iter().all(|term| {
        label.contains(term)
            || lines_lower
                .iter()
                .any(|(expr, remark)| expr.contains(term) || remark.contains(term))
    })
}

fn parse_paper_id_ts(id: &str) -> Option<u64> {
    id.strip_prefix("paper-")?.parse::<u64>().ok()
}

/// 生成当前本地时间（毫秒）。
pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as u64)
        .unwrap_or(0)
}

/// 把 Unix 毫秒时间戳格式化为本地时间 `YYYY/MM/DD HH:MM`。
pub fn local_label(ms: u64) -> String {
    let millis = ms.min(i64::MAX as u64) as i64;
    match Local.timestamp_millis_opt(millis).earliest() {
        Some(dt) => dt.format("%Y/%m/%d %H:%M").to_string(),
        None => "计算稿纸".to_string(),
    }
}

/// 页面级撤销/重做快照（不含 degrees、临时焦点与 redo 自身，不落盘）。
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct UndoSnapshot {
    pub papers: Vec<CalcPaper>,
    pub current_paper_id: Option<String>,
    pub next_line_key: u64,
}

impl UndoSnapshot {
    pub fn capture(store: &CalcStore) -> Self {
        Self {
            papers: store.papers.clone(),
            current_paper_id: store.current_paper_id.clone(),
            next_line_key: store.next_line_key,
        }
    }

    pub fn restore_into(&self, store: &mut CalcStore, now_ms: u64) {
        store.papers = self.papers.clone();
        store.current_paper_id = self.current_paper_id.clone();
        store.next_line_key = self.next_line_key.max(1);
        store.normalize_live(now_ms);
    }
}

/// 编辑来源，用于连续打字 500ms 合并判断。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditOrigin {
    TypingLine(u64),
    TypingRemark(u64),
    Structural,
}

/// 内存态撤销/重做栈。
#[derive(Default)]
pub struct UndoStack {
    undo: Vec<UndoSnapshot>,
    redo: Vec<UndoSnapshot>,
    last_origin: Option<EditOrigin>,
    last_push_ms: u64,
}

impl UndoStack {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    /// 失焦、换行或结构性变更后打断连续打字合并。
    pub fn break_merge(&mut self) {
        self.last_origin = None;
    }

    /// 在变更 `store` **之前**调用，记录快照。
    /// 同一输入框 500ms 内连续打字合并为一步。
    pub fn record_before(&mut self, store: &CalcStore, origin: EditOrigin, now_ms: u64) {
        let should_merge = match (origin, self.last_origin) {
            (EditOrigin::TypingLine(a), Some(EditOrigin::TypingLine(b)))
            | (EditOrigin::TypingRemark(a), Some(EditOrigin::TypingRemark(b))) => {
                a == b && now_ms.saturating_sub(self.last_push_ms) < TYPING_MERGE_MS
            }
            _ => false,
        };
        self.redo.clear();
        self.last_push_ms = now_ms;
        if should_merge && !self.undo.is_empty() {
            return;
        }
        self.undo.push(UndoSnapshot::capture(store));
        if self.undo.len() > MAX_UNDO {
            let overflow = self.undo.len() - MAX_UNDO;
            self.undo.drain(0..overflow);
        }
        self.last_origin = match origin {
            EditOrigin::Structural => None,
            other => Some(other),
        };
    }

    /// 撤销一步，返回是否实际发生状态回退。
    pub fn undo(&mut self, store: &mut CalcStore, now_ms: u64) -> bool {
        let Some(prev) = self.undo.pop() else {
            return false;
        };
        self.redo.push(UndoSnapshot::capture(store));
        prev.restore_into(store, now_ms);
        self.last_origin = None;
        true
    }

    /// 重做一步，返回是否实际发生状态前进。
    pub fn redo(&mut self, store: &mut CalcStore, now_ms: u64) -> bool {
        let Some(next) = self.redo.pop() else {
            return false;
        };
        self.undo.push(UndoSnapshot::capture(store));
        next.restore_into(store, now_ms);
        self.last_origin = None;
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const T0: u64 = 1_797_838_200_000;

    #[test]
    fn default_store_has_one_blank_paper_and_deg() {
        let store = CalcStore::new_default(T0);
        assert_eq!(store.version, 1);
        assert!(store.degrees);
        assert_eq!(store.papers.len(), 1);
        assert_eq!(store.papers[0].lines.len(), 1);
        assert!(store.papers[0].is_blank());
        assert_eq!(
            store.current_paper_id.as_deref(),
            Some(store.papers[0].id.as_str())
        );
        assert_eq!(store.next_line_key, 2);

        // 持久化副本不包含空白稿纸，current_paper_id 为 None。
        let persisted = store.for_persistence();
        assert!(persisted.papers.is_empty());
        assert!(persisted.current_paper_id.is_none());
    }

    #[test]
    fn trailing_blank_line_and_lock_invariants() {
        let mut store = CalcStore::new_default(T0);
        // 空稿纸禁止锁定。
        assert_eq!(store.toggle_lock_current(T0 + 1), Err("空稿纸不能锁定"));

        let first_key = store.current_paper().unwrap().lines[0].key;
        store.current_paper_mut().unwrap().lines[0].expression = "1+2".to_string();
        store.normalize_live(T0 + 2);
        assert_eq!(store.current_paper().unwrap().lines.len(), 2);
        assert!(store.current_paper().unwrap().lines[1].is_blank());
        assert_eq!(store.current_paper().unwrap().lines[0].key, first_key);

        // 连续两个末尾空行会被折叠为一个。
        let extra = store.alloc_line_key();
        store
            .current_paper_mut()
            .unwrap()
            .lines
            .push(CalcLine::blank(extra));
        store.normalize_live(T0 + 3);
        assert_eq!(store.current_paper().unwrap().lines.len(), 2);

        // 锁定时去掉末尾空行；解锁后补回。
        assert_eq!(store.toggle_lock_current(T0 + 4), Ok(true));
        assert_eq!(store.current_paper().unwrap().lines.len(), 1);
        assert_eq!(store.toggle_lock_current(T0 + 5), Ok(false));
        assert_eq!(store.current_paper().unwrap().lines.len(), 2);
        assert!(store.current_paper().unwrap().lines[1].is_blank());
    }

    #[test]
    fn remark_only_line_is_not_blank() {
        let line = CalcLine {
            key: 1,
            expression: "   ".to_string(),
            remark: "重要说明".to_string(),
        };
        assert!(!line.is_blank());
    }

    #[test]
    fn line_keys_are_unique_and_monotonic() {
        let mut store = CalcStore {
            version: 1,
            current_paper_id: Some("paper-100".to_string()),
            next_line_key: 1,
            degrees: true,
            papers: vec![CalcPaper {
                id: "paper-100".to_string(),
                label: "t".to_string(),
                created_at: 100,
                updated_at: 100,
                locked: false,
                lines: vec![
                    CalcLine {
                        key: 5,
                        expression: "1+1".to_string(),
                        remark: String::new(),
                    },
                    CalcLine {
                        key: 5,
                        expression: "2+2".to_string(),
                        remark: String::new(),
                    },
                    CalcLine {
                        key: 0,
                        expression: "3+3".to_string(),
                        remark: String::new(),
                    },
                ],
            }],
            max_issued_paper_ts: None,
        };
        store.normalize_loaded(T0);
        let keys: Vec<u64> = store.papers[0].lines.iter().map(|l| l.key).collect();
        let set: HashSet<u64> = keys.iter().copied().collect();
        assert_eq!(keys.len(), set.len());
        assert!(keys.iter().all(|&k| k > 0));
        let max_key = *keys.iter().max().unwrap();
        assert!(store.next_line_key > max_key);
    }

    #[test]
    fn same_millisecond_new_paper_has_unique_id_and_never_reuses_after_delete() {
        let mut store = CalcStore::new_default(T0);
        let id1 = store.papers[0].id.clone();
        store.current_paper_mut().unwrap().lines[0].expression = "1".to_string();
        let id2 = store.new_paper(T0);
        store.current_paper_mut().unwrap().lines[0].expression = "2".to_string();
        let id3 = store.new_paper(T0);
        assert_ne!(id1, id2);
        assert_ne!(id2, id3);
        assert_ne!(id1, id3);

        // 删除最新创建的 id3 后，同毫秒再次新建不会复用 id3。
        store.delete_current(T0);
        let id4 = store.new_paper(T0);
        assert_ne!(id4, id3);
        assert_eq!(local_label(T0).len(), 16);
    }

    #[test]
    fn paper_sorting_selection_rename_delete_and_clear_all() {
        let mut store = CalcStore::new_default(T0);
        let p1 = store.papers[0].id.clone();
        store.current_paper_mut().unwrap().lines[0].expression = "10".to_string();
        let p2 = store.new_paper(T0 + 100);
        store.current_paper_mut().unwrap().lines[0].expression = "20".to_string();
        let p3 = store.new_paper(T0 + 200);
        store.current_paper_mut().unwrap().lines[0].expression = "30".to_string();

        // 按 created_at 降序
        let order: Vec<&str> = store
            .sorted_paper_indices()
            .into_iter()
            .map(|i| store.papers[i].id.as_str())
            .collect();
        assert_eq!(order, vec![p3.as_str(), p2.as_str(), p1.as_str()]);

        // 切换不改变 updated_at 与排序
        let p1_updated_before = store.papers.iter().find(|p| p.id == p1).unwrap().updated_at;
        store.select_paper(&p1, T0 + 5000);
        let p1_updated_after = store.papers.iter().find(|p| p.id == p1).unwrap().updated_at;
        assert_eq!(p1_updated_before, p1_updated_after);

        // 重命名去空白拒绝
        assert!(store.rename_current("   ", T0 + 6000).is_err());
        assert!(store.rename_current(" 报价单 ", T0 + 6000).is_ok());
        assert_eq!(store.current_paper().unwrap().label, "报价单");

        // 删除当前后回退到剩余最近创建的一张
        store.delete_current(T0 + 7000);
        assert_eq!(store.current_paper_id.as_deref(), Some(p3.as_str()));

        // 清空全部后保留一张新空白稿纸
        store.clear_all(T0 + 8000);
        assert_eq!(store.papers.len(), 1);
        assert!(store.papers[0].is_blank());
    }

    #[test]
    fn loaded_current_fallback_uses_latest_updated_at() {
        let mut store = CalcStore {
            version: 1,
            current_paper_id: Some("missing".to_string()),
            next_line_key: 1,
            degrees: true,
            papers: vec![
                CalcPaper {
                    id: "paper-1".to_string(),
                    label: "旧".to_string(),
                    created_at: 1,
                    updated_at: 10,
                    locked: false,
                    lines: vec![CalcLine {
                        key: 1,
                        expression: "1".to_string(),
                        remark: String::new(),
                    }],
                },
                CalcPaper {
                    id: "paper-2".to_string(),
                    label: "新".to_string(),
                    created_at: 2,
                    updated_at: 99,
                    locked: false,
                    lines: vec![CalcLine {
                        key: 2,
                        expression: "2".to_string(),
                        remark: String::new(),
                    }],
                },
                CalcPaper {
                    id: "paper-3".to_string(),
                    label: "空".to_string(),
                    created_at: 3,
                    updated_at: 200,
                    locked: false,
                    lines: vec![CalcLine::blank(3)],
                },
            ],
            max_issued_paper_ts: None,
        };
        store.normalize_loaded(T0);
        assert_eq!(store.papers.len(), 2);
        assert_eq!(store.current_paper_id.as_deref(), Some("paper-2"));
    }

    #[test]
    fn enter_result_handles_blank_non_blank_error_and_last_line() {
        let mut next_key = 10u64;
        let mut paper = CalcPaper {
            id: "paper-1".to_string(),
            label: "t".to_string(),
            created_at: T0,
            updated_at: T0,
            locked: false,
            lines: vec![
                CalcLine {
                    key: 1,
                    expression: "55+888+999".to_string(),
                    remark: String::new(),
                },
                CalcLine::blank(2),
            ],
        };
        // 下一行为空且当前成功 → 写入无逗号 plain 并补新占位行
        assert_eq!(
            enter_result(&mut paper, 1, Some("1942"), &mut next_key, T0 + 1),
            Some((2, true))
        );
        assert_eq!(paper.lines[1].expression, "1942");
        assert_eq!(paper.lines.len(), 3);
        assert!(paper.lines[2].is_blank());

        // 下一行已有内容 → 不覆盖，仅移焦点
        assert_eq!(
            enter_result(&mut paper, 1, Some("9999"), &mut next_key, T0 + 2),
            Some((2, false))
        );
        assert_eq!(paper.lines[1].expression, "1942");

        // 此时 paper.lines 有 3 行（下标 0, 1, 2）；key 2 对应下标 1，下标 2 是末尾空行（key=10）。
        // 出错/空输入 → 不写入，仅移焦点到下一行；在真正的最后一行按 Enter → None。
        paper.lines[2].expression.clear();
        assert_eq!(
            enter_result(&mut paper, 2, None, &mut next_key, T0 + 3),
            Some((10, false))
        );
        let last_key = paper.lines[2].key;
        assert_eq!(
            enter_result(&mut paper, last_key, Some("123"), &mut next_key, T0 + 4),
            None
        );
        assert_eq!(paper.lines[2].expression, "");
    }

    #[test]
    fn cleanup_blank_line_removes_only_non_trailing_blank() {
        let mut paper = CalcPaper {
            id: "paper-1".to_string(),
            label: "t".to_string(),
            created_at: T0,
            updated_at: T0,
            locked: false,
            lines: vec![
                CalcLine::blank(1),
                CalcLine {
                    key: 2,
                    expression: "3+4".to_string(),
                    remark: String::new(),
                },
                CalcLine::blank(3),
            ],
        };
        assert_eq!(cleanup_blank_line_on_blur(&mut paper, 3, T0 + 1), None);
        assert_eq!(cleanup_blank_line_on_blur(&mut paper, 1, T0 + 2), Some(2));
        assert_eq!(paper.lines.len(), 2);
        assert_eq!(paper.lines[0].key, 2);
    }

    #[test]
    fn prefill_inserts_without_overwriting_and_creates_new_when_locked() {
        let mut store = CalcStore::new_default(T0);
        let k1 = store.apply_prefill("1234", T0 + 1).unwrap();
        assert_eq!(store.current_paper().unwrap().lines[0].key, k1);
        assert_eq!(store.current_paper().unwrap().lines[0].expression, "1234");
        assert!(store.current_paper().unwrap().lines[1].is_blank());

        // 锁定后再预填 → 新建一张空白稿纸
        let old_id = store.current_paper_id.clone().unwrap();
        store.toggle_lock_current(T0 + 2).unwrap();
        let k2 = store.apply_prefill("5678", T0 + 3).unwrap();
        assert_ne!(store.current_paper_id.as_deref(), Some(old_id.as_str()));
        assert_eq!(store.current_paper().unwrap().lines[0].key, k2);
        assert_eq!(store.current_paper().unwrap().lines[0].expression, "5678");
    }

    #[test]
    fn filter_papers_matches_unicode_and_multiple_and_terms() {
        let mut store = CalcStore::new_default(T0);
        store.rename_current("House Budget", T0 + 1).unwrap();
        store.current_paper_mut().unwrap().lines[0].expression = "100+200".to_string();
        store.current_paper_mut().unwrap().lines[0].remark = "房租水电".to_string();
        let id_a = store.papers[0].id.clone();

        store.new_paper(T0 + 10);
        store.rename_current("Travel Plan", T0 + 11).unwrap();
        store.current_paper_mut().unwrap().lines[0].expression = "500*2".to_string();
        let id_b = store.current_paper_id.clone().unwrap();

        assert_eq!(store.filter_paper_indices("").len(), 2);
        let matched = store.filter_paper_indices("house 房租");
        assert_eq!(matched.len(), 1);
        assert_eq!(store.papers[matched[0]].id, id_a);

        let matched_expr = store.filter_paper_indices("500*2");
        assert_eq!(matched_expr.len(), 1);
        assert_eq!(store.papers[matched_expr[0]].id, id_b);

        assert!(store.filter_paper_indices("house 500").is_empty());
    }

    #[test]
    fn undo_redo_stack_merges_caps_and_restores_deleted_paper() {
        let mut store = CalcStore::new_default(T0);
        let mut stack = UndoStack::new();

        // 连续打字 <500ms 合并为一步
        stack.record_before(&store, EditOrigin::TypingLine(1), 1000);
        store.current_paper_mut().unwrap().lines[0].expression = "1".to_string();
        stack.record_before(&store, EditOrigin::TypingLine(1), 1200);
        store.current_paper_mut().unwrap().lines[0].expression = "12".to_string();
        stack.record_before(&store, EditOrigin::TypingLine(1), 1800);
        store.current_paper_mut().unwrap().lines[0].expression = "123".to_string();

        assert!(stack.undo(&mut store, 2000));
        assert_eq!(store.current_paper().unwrap().lines[0].expression, "12");
        assert!(stack.undo(&mut store, 2001));
        assert_eq!(store.current_paper().unwrap().lines[0].expression, "");
        assert!(!stack.undo(&mut store, 2002));

        assert!(stack.redo(&mut store, 2003));
        assert_eq!(store.current_paper().unwrap().lines[0].expression, "12");

        // 新操作清空 redo
        stack.record_before(&store, EditOrigin::Structural, 2004);
        assert!(!stack.can_redo());

        // 删除后撤销恢复 id 与行 key
        let saved_id = store.current_paper_id.clone().unwrap();
        let saved_key = store.current_paper().unwrap().lines[0].key;
        stack.record_before(&store, EditOrigin::Structural, 3000);
        store.delete_current(3000);
        assert_ne!(store.current_paper_id.as_deref(), Some(saved_id.as_str()));
        assert!(stack.undo(&mut store, 3001));
        assert_eq!(store.current_paper_id.as_deref(), Some(saved_id.as_str()));
        assert_eq!(store.current_paper().unwrap().lines[0].key, saved_key);

        // 上限 50 丢弃最旧
        let mut capped = UndoStack::new();
        for i in 0..(MAX_UNDO + 10) {
            capped.record_before(&store, EditOrigin::Structural, 4000 + i as u64);
        }
        let mut undone = 0;
        while capped.undo(&mut store, 9000) {
            undone += 1;
        }
        assert_eq!(undone, MAX_UNDO);
    }

    #[test]
    fn json_schema_contains_no_result_field() {
        let mut store = CalcStore::new_default(T0);
        store.current_paper_mut().unwrap().lines[0].expression = "55+888+999".to_string();
        store.normalize_live(T0);
        let json = serde_json::to_string_pretty(&store.for_persistence()).unwrap();
        assert!(!json.contains("\"result\""));
        assert!(json.contains("\"version\": 1"));
        assert!(json.contains("\"current_paper_id\""));
        assert!(json.contains("\"next_line_key\""));
        assert!(json.contains("\"degrees\": true"));
        let parsed: CalcStore = serde_json::from_str(&json).unwrap();
        assert_eq!(parsed.papers, store.for_persistence().papers);
    }
}
