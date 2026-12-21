//! 计算稿纸持久化：独立 JSON 文件读取、原子写入、字节去重与损坏备份。
//!
//! 生产路径固定为 `%APPDATA%\rutools\calc-papers.json`；所有读写核心接受显式路径，
//! 单元测试只在系统临时目录下运行，绝不触碰真实 `%APPDATA%`。

use std::fs;
use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use super::model::{CalcStore, SCHEMA_VERSION};

const FILE_NAME: &str = "calc-papers.json";
static TMP_SEQ: AtomicU64 = AtomicU64::new(0);

/// 生产数据文件路径：`%APPDATA%\rutools\calc-papers.json`。
pub fn default_path() -> Option<PathBuf> {
    crate::store::data_dir().map(|dir| dir.join(FILE_NAME))
}

/// 加载结果。
pub struct LoadOutcome {
    pub store: CalcStore,
    pub notice: Option<String>,
    /// 原文件损坏且备份失败时置 true：本次运行禁止覆盖原文件。
    pub backup_failed: bool,
    pub last_saved: Option<Vec<u8>>,
}

/// 从指定路径加载稿纸库。
///
/// - 文件不存在：返回内存中默认空白稿纸，无错误提示；
/// - 文件损坏 / 空文件 / 未知版本：备份为 `calc-papers.corrupt-<ms>.json`，绝不静默覆盖。
pub fn load_from(path: &Path, now_ms: u64) -> LoadOutcome {
    let raw = match fs::read(path) {
        Ok(bytes) => bytes,
        Err(err) if err.kind() == ErrorKind::NotFound => {
            let store = CalcStore::new_default(now_ms);
            let last_saved = serde_json::to_vec_pretty(&store.for_persistence()).ok();
            return LoadOutcome {
                store,
                notice: None,
                backup_failed: false,
                last_saved,
            };
        }
        Err(err) => {
            eprintln!("calc paper read failed ({}): {err}", path.display());
            let backup_failed = true;
            return LoadOutcome {
                store: CalcStore::new_default(now_ms),
                notice: Some(format!(
                    "读取稿纸文件失败（{err}），当前已进入只读保护模式以避免覆盖原文件。"
                )),
                backup_failed,
                last_saved: None,
            };
        }
    };

    match parse_store_bytes(&raw) {
        Ok(mut store) => {
            store.normalize_loaded(now_ms);
            let last_saved = serde_json::to_vec_pretty(&store.for_persistence()).ok();
            LoadOutcome {
                store,
                notice: None,
                backup_failed: false,
                last_saved,
            }
        }
        Err(reason) => {
            eprintln!("calc paper corrupt ({}): {reason}", path.display());
            match backup_corrupt_file(path, now_ms) {
                Ok(backup_path) => {
                    let name = backup_path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("calc-papers.corrupt.json");
                    LoadOutcome {
                        store: CalcStore::new_default(now_ms),
                        notice: Some(format!(
                            "检测到稿纸数据损坏（{reason}），已备份为 {name}，已为你新建空白稿纸。"
                        )),
                        backup_failed: false,
                        last_saved: None,
                    }
                }
                Err(backup_err) => {
                    eprintln!(
                        "calc paper backup failed ({}): {backup_err}",
                        path.display()
                    );
                    LoadOutcome {
                        store: CalcStore::new_default(now_ms),
                        notice: Some(format!(
                            "检测到稿纸数据损坏且备份失败（{backup_err}），当前为只读保护模式以避免覆盖原文件。"
                        )),
                        backup_failed: true,
                        last_saved: None,
                    }
                }
            }
        }
    }
}

fn parse_store_bytes(raw: &[u8]) -> Result<CalcStore, String> {
    let text = std::str::from_utf8(raw).map_err(|_| "文件不是有效的 UTF-8".to_string())?;
    if text.trim().is_empty() {
        return Err("文件内容为空".to_string());
    }
    let store: CalcStore = serde_json::from_str(text).map_err(|e| format!("JSON 结构无效：{e}"))?;
    if store.version != SCHEMA_VERSION {
        return Err(format!("不支持的数据版本：{}", store.version));
    }
    Ok(store)
}

fn backup_corrupt_file(path: &Path, now_ms: u64) -> Result<PathBuf, std::io::Error> {
    let dir = path.parent().unwrap_or_else(|| Path::new("."));
    let mut candidate = dir.join(format!("calc-papers.corrupt-{now_ms}.json"));
    let mut suffix = 1u64;
    while candidate.exists() {
        candidate = dir.join(format!("calc-papers.corrupt-{now_ms}-{suffix}.json"));
        suffix += 1;
    }
    if fs::rename(path, &candidate).is_ok() {
        return Ok(candidate);
    }
    fs::copy(path, &candidate)?;
    Ok(candidate)
}

/// 原子保存到指定路径。
///
/// - 序列化字节与 `last_saved` 一致时直接跳过写盘并返回 `Ok(false)`；
/// - 实际写盘成功返回 `Ok(true)`；
/// - 任何错误均不 panic，且仅通过 `eprintln!` 输出路径和错误原因（不泄露算式正文）。
pub fn save_to(
    path: &Path,
    store: &CalcStore,
    last_saved: &mut Option<Vec<u8>>,
    backup_failed: bool,
) -> Result<bool, String> {
    if backup_failed {
        return Err("损坏文件未成功备份，已暂停保存以保护原文件".to_string());
    }
    let persisted = store.for_persistence();
    let bytes = serde_json::to_vec_pretty(&persisted).map_err(|e| format!("序列化失败：{e}"))?;
    if last_saved.as_deref() == Some(bytes.as_slice()) {
        return Ok(false);
    }
    let parent = path.parent().unwrap_or_else(|| Path::new("."));
    if !parent.as_os_str().is_empty()
        && let Err(err) = fs::create_dir_all(parent)
    {
        eprintln!("calc paper mkdir failed ({}): {err}", parent.display());
        return Err(format!("创建目录失败：{err}"));
    }
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp_path = parent.join(format!("calc-papers.tmp-{}-{seq}.json", std::process::id()));
    let write_res = (|| -> std::io::Result<()> {
        let mut file = fs::File::create(&tmp_path)?;
        file.write_all(&bytes)?;
        file.sync_all()?;
        Ok(())
    })();
    if let Err(err) = write_res {
        let _ = fs::remove_file(&tmp_path);
        eprintln!("calc paper write failed ({}): {err}", tmp_path.display());
        return Err(format!("写入临时文件失败：{err}"));
    }
    if let Err(err) = fs::rename(&tmp_path, path) {
        let _ = fs::remove_file(&tmp_path);
        eprintln!("calc paper rename failed ({}): {err}", path.display());
        return Err(format!("替换稿纸文件失败：{err}"));
    }
    *last_saved = Some(bytes);
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    const T0: u64 = 1_797_838_200_000;

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir = std::env::temp_dir().join(format!(
            "rutools-calc-paper-{tag}-{}-{nanos}",
            std::process::id()
        ));
        let _ = fs::create_dir_all(&dir);
        dir
    }

    #[test]
    fn missing_file_starts_blank_without_writing_or_error() {
        let dir = temp_dir("missing");
        let path = dir.join("calc-papers.json");
        let outcome = load_from(&path, T0);
        assert!(outcome.notice.is_none());
        assert!(!outcome.backup_failed);
        assert_eq!(outcome.store.papers.len(), 1);
        assert!(outcome.store.papers[0].is_blank());
        assert!(!path.exists());

        // 未修改默认空白状态时跳过写盘。
        let mut last_saved = outcome.last_saved;
        let wrote = save_to(&path, &outcome.store, &mut last_saved, false).unwrap();
        assert!(!wrote);
        assert!(!path.exists());

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn save_and_load_round_trip_filters_blank_and_dedups_writes() {
        let dir = temp_dir("roundtrip");
        let path = dir.join("calc-papers.json");
        let mut store = CalcStore::new_default(T0);
        store.current_paper_mut().unwrap().lines[0].expression = "55+888+999".to_string();
        store.current_paper_mut().unwrap().lines[0].remark = "总计".to_string();
        // 再建一张空白稿纸，持久化时应被过滤。
        store.new_paper(T0 + 1000);
        store.degrees = false;

        let mut last_saved = None;
        assert!(save_to(&path, &store, &mut last_saved, false).unwrap());
        assert!(!save_to(&path, &store, &mut last_saved, false).unwrap());

        let raw = fs::read_to_string(&path).unwrap();
        assert!(!raw.contains("\"result\""));

        let loaded = load_from(&path, T0 + 2000);
        assert!(loaded.notice.is_none());
        assert!(!loaded.store.degrees);
        assert_eq!(loaded.store.papers.len(), 1);
        assert_eq!(loaded.store.papers[0].lines[0].expression, "55+888+999");
        assert_eq!(loaded.store.papers[0].lines[0].remark, "总计");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn corrupt_json_empty_file_and_unknown_version_are_backed_up() {
        for (tag, content) in [
            ("bad-json", "{ broken"),
            ("empty", "   \n  "),
            ("version", r#"{"version": 99, "papers": []}"#),
        ] {
            let dir = temp_dir(tag);
            let path = dir.join("calc-papers.json");
            fs::write(&path, content).unwrap();

            let outcome = load_from(&path, T0);
            assert!(outcome.notice.is_some(), "{tag} 应给出损坏提示");
            assert!(!outcome.backup_failed);
            assert_eq!(outcome.store.papers.len(), 1);
            assert!(outcome.store.papers[0].is_blank());

            let backup = dir.join(format!("calc-papers.corrupt-{T0}.json"));
            assert!(backup.exists(), "{tag} 应生成备份文件");
            assert_eq!(fs::read_to_string(&backup).unwrap(), content);

            let _ = fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn write_failure_returns_err_without_panic() {
        let dir = temp_dir("write-err");
        // 目标路径本身是一个已存在的目录，rename 必然失败。
        let path_as_dir = dir.join("calc-papers.json");
        fs::create_dir_all(&path_as_dir).unwrap();

        let mut store = CalcStore::new_default(T0);
        store.current_paper_mut().unwrap().lines[0].expression = "1+1".to_string();
        let mut last_saved = None;
        assert!(save_to(&path_as_dir, &store, &mut last_saved, false).is_err());

        // backup_failed 时拒绝写入。
        let normal_path = dir.join("other.json");
        assert!(save_to(&normal_path, &store, &mut last_saved, true).is_err());

        let _ = fs::remove_dir_all(&dir);
    }
}
