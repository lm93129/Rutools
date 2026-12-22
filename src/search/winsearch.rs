//! Windows Search 内容搜索：可选、默认关闭，依赖系统 Search.CollatorDSO 索引。
//! 调用 PowerShell 的 System.Data.OleDb，不引入 OLE DB 绑定；结果在后台线程返回。

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, TryRecvError};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

const RESULT_LIMIT: usize = 24;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(8);

pub struct ContentLookup {
    pub paths: Vec<PathBuf>,
}

struct Pending {
    query: String,
    receiver: Receiver<Result<Vec<PathBuf>, String>>,
    cancel: Arc<AtomicBool>,
    started: Instant,
}

#[derive(Default)]
struct State {
    cache_query: String,
    cache: Vec<PathBuf>,
    cache_error: Option<String>,
    pending: Option<Pending>,
}

/// 一次内容搜索的缓存与小后台任务；UI 线程只做非阻塞查询。
#[derive(Default)]
pub struct ContentSearch {
    state: Mutex<State>,
}

impl ContentSearch {
    pub fn lookup(&self, query: &str) -> ContentLookup {
        let query = query.trim();
        if query.chars().count() < 2 {
            return ContentLookup { paths: Vec::new() };
        }
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        if state.cache_query == query {
            return ContentLookup {
                paths: state.cache.clone(),
            };
        }
        if let Some(pending) = state.pending.take() {
            match pending.receiver.try_recv() {
                Ok(result) => {
                    state.cache_query = pending.query;
                    match result {
                        Ok(paths) => {
                            state.cache = paths;
                            state.cache_error = None;
                        }
                        Err(err) => {
                            state.cache.clear();
                            state.cache_error = Some(err);
                        }
                    }
                    if state.cache_query == query {
                        return ContentLookup {
                            paths: state.cache.clone(),
                        };
                    }
                }
                Err(TryRecvError::Empty)
                    if pending.query == query && pending.started.elapsed() < REQUEST_TIMEOUT =>
                {
                    state.pending = Some(pending);
                    return ContentLookup { paths: Vec::new() };
                }
                Err(TryRecvError::Disconnected) | Err(TryRecvError::Empty) => {
                    // 查询已切换或超时：立即通知旧任务终止子进程，不阻塞新查询。
                    pending.cancel.store(true, Ordering::SeqCst);
                }
            }
        }
        state.pending = Some(spawn(query.to_string()));
        ContentLookup { paths: Vec::new() }
    }

    /// 是否有后台查询还没落到当前 query（也覆盖「上一个 query 的查询尚未完成」）。
    pub fn pending(&self, query: &str) -> bool {
        let query = query.trim();
        if query.chars().count() < 2 {
            return false;
        }
        let state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        state.cache_query != query && state.pending.is_some()
    }

    /// 当前查询最近一次缓存的错误信息（若存在）。
    pub fn last_error(&self, query: &str) -> Option<String> {
        let query = query.trim();
        let state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        if state.cache_query == query {
            state.cache_error.clone()
        } else {
            None
        }
    }
}

fn spawn(query: String) -> Pending {
    let (tx, receiver) = mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let worker_cancel = Arc::clone(&cancel);
    let worker_query = query.clone();
    std::thread::spawn(move || {
        let result = search_with_cancel(&worker_query, &worker_cancel);
        let _ = tx.send(result);
    });
    Pending {
        query,
        receiver,
        cancel,
        started: Instant::now(),
    }
}

#[cfg(test)]
fn search(query: &str) -> Result<Vec<PathBuf>, String> {
    search_with_cancel(query, &AtomicBool::new(false))
}

/// 清洗用户输入，生成可安全拼入 Windows Search `CONTAINS('...')` 的短语文本。
fn sanitize_contains_term(query: &str) -> String {
    let cleaned: String = query
        .chars()
        .map(|ch| {
            if ch == '"' || ch.is_control() {
                ' '
            } else {
                ch
            }
        })
        .collect();
    cleaned.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// 将 `content:` 改写为跨语言规范属性名 `System.Search.Contents:`，避免非英文 Windows 失配。
fn canonical_keywords(query: &str) -> String {
    const KEYWORD: &str = "content:";
    let mut out = String::with_capacity(query.len() + 16);
    let mut quoted = false;
    let mut at_start = true;
    let mut rest = query;
    while let Some(c) = rest.chars().next() {
        if !quoted
            && at_start
            && rest
                .get(..KEYWORD.len())
                .is_some_and(|k| k.eq_ignore_ascii_case(KEYWORD))
        {
            out.push_str("System.Search.Contents:");
            rest = &rest[KEYWORD.len()..];
            at_start = false;
            continue;
        }
        if c == '"' {
            quoted = !quoted;
        }
        at_start = c.is_whitespace() || c == '(' || (c == '-' && at_start);
        out.push(c);
        rest = &rest[c.len_utf8()..];
    }
    out
}

/// 将 Windows Search 返回的 `System.ItemUrl` 转为真实文件系统路径（避开本地化显示名）。
fn path_of_item_url(url: &str) -> Option<PathBuf> {
    let rest = url.strip_prefix("file:")?;
    let path = if let Some(local) = rest.strip_prefix("///") {
        local.replace('/', "\\")
    } else if let Some(unc) = rest.strip_prefix("//") {
        format!(r"\\{}", unc.replace('/', "\\"))
    } else {
        rest.replace('/', "\\")
    };
    (!path.is_empty()).then(|| PathBuf::from(path))
}

fn search_with_cancel(query: &str, cancel: &AtomicBool) -> Result<Vec<PathBuf>, String> {
    use std::io::{Read, Write};
    use std::os::windows::process::CommandExt;
    use std::process::Stdio;
    let safe_query = sanitize_contains_term(&canonical_keywords(query));
    if safe_query.is_empty() {
        return Ok(Vec::new());
    }
    let script = concat!(
        "$ErrorActionPreference='Stop'; ",
        "[Console]::OutputEncoding=[Text.Encoding]::UTF8; ",
        "$q=$env:RUTOOLS_CONTENT_QUERY; $limit=[int]$env:RUTOOLS_CONTENT_LIMIT; ",
        "if([string]::IsNullOrWhiteSpace($q)){exit 0}; ",
        "$escaped=$q.Replace('\"',' ').Trim().Replace(\"'\",\"''\"); ",
        "$conn=New-Object System.Data.OleDb.OleDbConnection; ",
        "$conn.ConnectionString=\"Provider=Search.CollatorDSO;Extended Properties='Application=Windows';\"; ",
        "$conn.Open(); $cmd=$conn.CreateCommand(); ",
        "$cmd.CommandText=\"SELECT TOP $limit System.ItemUrl FROM SYSTEMINDEX WHERE CONTAINS('\"\"\" + $escaped + \"\"\"')\"; ",
        "$r=$cmd.ExecuteReader(); ",
        "while($r.Read()){ if(-not $r.IsDBNull(0)){ $p=$r.GetValue(0).ToString(); if($p){ Write-Output $p } } }; ",
        "$r.Close(); $conn.Close()"
    );
    let mut child = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-STA", "-Command", "-"])
        .env("RUTOOLS_CONTENT_QUERY", &safe_query)
        .env("RUTOOLS_CONTENT_LIMIT", RESULT_LIMIT.to_string())
        .creation_flags(0x0800_0000)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|error| format!("无法启动 Windows Search 查询：{error}"))?;
    if let Some(mut stdin) = child.stdin.take() {
        stdin
            .write_all(script.as_bytes())
            .map_err(|error| format!("无法写入 Windows Search 脚本：{error}"))?;
    }
    let stdout_pipe = child.stdout.take();
    let stderr_pipe = child.stderr.take();
    let stdout_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut out) = stdout_pipe {
            let _ = out.read_to_end(&mut buf);
        }
        buf
    });
    let stderr_handle = std::thread::spawn(move || {
        let mut buf = Vec::new();
        if let Some(mut err) = stderr_pipe {
            let _ = err.read_to_end(&mut buf);
        }
        buf
    });
    let started = Instant::now();
    let status = loop {
        match child.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if cancel.load(Ordering::SeqCst) || started.elapsed() >= REQUEST_TIMEOUT {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err(if cancel.load(Ordering::SeqCst) {
                        "内容搜索已取消".to_string()
                    } else {
                        "Windows Search 查询超时，请检查系统索引服务".to_string()
                    });
                }
                std::thread::sleep(Duration::from_millis(40));
            }
            Err(error) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err(format!("Windows Search 查询失败：{error}"));
            }
        }
    };
    let stdout = stdout_handle.join().unwrap_or_default();
    let stderr = stderr_handle.join().unwrap_or_default();
    if !status.success() {
        let detail = String::from_utf8_lossy(&stderr).trim().to_string();
        let brief = detail.lines().next().unwrap_or("未知错误").trim();
        return Err(format!("Windows Search 查询失败：{brief}"));
    }
    if std::env::var_os("RUTOOLS_SEARCH_DEBUG").is_some() {
        eprintln!(
            "winsearch stdout={:?} stderr={:?}",
            String::from_utf8_lossy(&stdout),
            String::from_utf8_lossy(&stderr)
        );
    }
    let mut seen = std::collections::HashSet::new();
    let paths = String::from_utf8_lossy(&stdout)
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .filter_map(|line| path_of_item_url(line).or_else(|| Some(PathBuf::from(line))))
        .filter(|path| !super::finder::is_always_excluded_path(path))
        .filter(|path| seen.insert(path.clone()))
        .take(RESULT_LIMIT)
        .collect();
    Ok(paths)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn short_queries_do_not_spawn() {
        let search = ContentSearch::default();
        let result = search.lookup("a");
        assert!(result.paths.is_empty());
        assert!(!search.pending("a"));
    }

    #[test]
    fn sanitize_contains_term_handles_quotes_and_spaces() {
        assert_eq!(
            sanitize_contains_term("  hello  \"world\"\n "),
            "hello world"
        );
        assert_eq!(sanitize_contains_term("\"\""), "");
    }

    #[test]
    fn item_url_and_canonical_content_keyword() {
        assert_eq!(
            path_of_item_url("file:C:/Users/me/桌面/a b.txt"),
            Some(PathBuf::from(r"C:\Users\me\桌面\a b.txt"))
        );
        assert_eq!(
            path_of_item_url("file:///C:/Users/x.txt"),
            Some(PathBuf::from(r"C:\Users\x.txt"))
        );
        assert_eq!(
            path_of_item_url("file://nas/share/x.txt"),
            Some(PathBuf::from(r"\\nas\share\x.txt"))
        );
        assert_eq!(path_of_item_url("mapi://other"), None);
        assert_eq!(
            canonical_keywords("content:Kardex"),
            "System.Search.Contents:Kardex"
        );
        assert_eq!(
            canonical_keywords(r#"report (content:x OR -content:y) "content:z""#),
            r#"report (System.Search.Contents:x OR -System.Search.Contents:y) "content:z""#
        );
    }

    #[test]
    #[ignore = "depends on a populated Windows Search index"]
    fn live_windows_search_returns_existing_paths() {
        let paths = search("DeepSeek").expect("Windows Search query");
        assert!(!paths.is_empty());
    }
}
