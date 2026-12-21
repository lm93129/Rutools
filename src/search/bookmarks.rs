//! 浏览器书签索引：读取 Chromium 系（Chrome / Edge / Brave / Vivaldi / Chromium）的 Bookmarks JSON。
//!
//! 书签文件很小，解析放在后台线程；读不到或格式变化时静默跳过，不影响启动。

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver};

use serde_json::Value;

use crate::search::{self, Pinyin};

/// 一条书签。
#[derive(Clone, Debug)]
pub struct Bookmark {
    pub title: String,
    title_lower: String,
    pub url: String,
    url_lower: String,
    pub folder: String,
    folder_lower: String,
    pub source: &'static str,
    pub pinyin: Option<Pinyin>,
}

/// 书签索引与后台加载通道。
pub struct BookmarkIndex {
    items: Vec<Bookmark>,
    pending: Option<Receiver<Vec<Bookmark>>>,
}

impl BookmarkIndex {
    pub fn build() -> Self {
        let mut index = Self {
            items: Vec::new(),
            pending: None,
        };
        index.spawn_load();
        index
    }

    fn spawn_load(&mut self) {
        let (tx, rx) = mpsc::channel();
        self.pending = Some(rx);
        std::thread::spawn(move || {
            let _ = tx.send(load_all());
        });
    }

    /// 每帧调用；后台结果到达时合并并返回 true。
    pub fn poll(&mut self) -> bool {
        let Some(rx) = &self.pending else {
            return false;
        };
        let Ok(items) = rx.try_recv() else {
            return false;
        };
        self.pending = None;
        self.items = items;
        true
    }

    pub fn len(&self) -> usize {
        self.items.len()
    }

    /// 按标题 / 文件夹 / URL 打分，返回最多 `limit` 条。
    pub fn search(&self, query: &str, limit: usize) -> Vec<(Bookmark, i32)> {
        let mut ranked: Vec<(usize, i32)> = Vec::new();
        for (index, item) in self.items.iter().enumerate() {
            let fields = [
                (item.title_lower.as_str(), item.pinyin.as_ref(), 100),
                (item.folder_lower.as_str(), None, 45),
                (item.url_lower.as_str(), None, 55),
            ];
            if let Some(score) = search::best_score_lower(query, &fields) {
                ranked.push((index, score));
            }
        }
        ranked.sort_by_key(|a| std::cmp::Reverse(a.1));
        ranked.truncate(limit);
        ranked
            .into_iter()
            .map(|(index, score)| (self.items[index].clone(), score))
            .collect()
    }
}

fn load_all() -> Vec<Bookmark> {
    let mut out = Vec::new();
    let Some(local) = std::env::var_os("LOCALAPPDATA") else {
        return out;
    };
    let local = PathBuf::from(local);
    let browsers: [(&'static str, &'static str); 5] = [
        ("Chrome", "Google\\Chrome\\User Data"),
        ("Edge", "Microsoft\\Edge\\User Data"),
        ("Brave", "BraveSoftware\\Brave-Browser\\User Data"),
        ("Vivaldi", "Vivaldi\\User Data"),
        ("Chromium", "Chromium\\User Data"),
    ];
    let mut seen: HashMap<String, usize> = HashMap::new();
    for (source, relative) in browsers {
        let root = local.join(relative);
        for profile in profiles(&root) {
            let file = profile.join("Bookmarks");
            let text = std::fs::read_to_string(&file)
                .or_else(|_| std::fs::read_to_string(file.with_extension("bak")));
            let Ok(text) = text else {
                continue;
            };
            for bookmark in parse(&text, source) {
                let key = bookmark.url.to_lowercase();
                if let Some(&index) = seen.get(&key) {
                    if bookmark.title.len() > out[index].title.len() {
                        out[index] = bookmark;
                    }
                } else {
                    seen.insert(key, out.len());
                    out.push(bookmark);
                }
                if out.len() >= 20_000 {
                    return out;
                }
            }
        }
    }
    out
}

fn profiles(root: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(root) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().to_string();
        if name != "Default" && !name.starts_with("Profile ") {
            continue;
        }
        if entry.file_type().map(|t| t.is_dir()).unwrap_or(false) {
            out.push(entry.path());
        }
    }
    out
}

/// 解析一个 Chromium Bookmarks 文件，供单测直接调用。
pub fn parse(text: &str, source: &'static str) -> Vec<Bookmark> {
    let Ok(root) = serde_json::from_str::<Value>(text) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let Some(roots) = root.get("roots").and_then(Value::as_object) else {
        return out;
    };
    for (key, node) in roots {
        let fallback = match key.as_str() {
            "bookmark_bar" => "书签栏",
            "other" => "其他书签",
            "synced" => "移动设备书签",
            "workspaces_v2" => "工作区",
            _ => key.as_str(),
        };
        let folder = node
            .get("name")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|name| !name.is_empty())
            .unwrap_or(fallback)
            .to_string();
        walk_root(node, &folder, source, &mut out);
    }
    out
}

/// 根节点只借用它的显示名作为文件夹前缀，不再把根名重复拼一次。
fn walk_root(node: &Value, folder: &str, source: &'static str, out: &mut Vec<Bookmark>) {
    let Some(children) = node.get("children").and_then(Value::as_array) else {
        return;
    };
    for child in children {
        walk(child, folder, source, out);
    }
}

fn walk(node: &Value, folder: &str, source: &'static str, out: &mut Vec<Bookmark>) {
    let ty = node.get("type").and_then(Value::as_str).unwrap_or("");
    let name = node
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    if ty == "url" {
        let Some(url) = node.get("url").and_then(Value::as_str) else {
            return;
        };
        let url = url.trim();
        if url.is_empty() {
            return;
        }
        let title = if name.is_empty() {
            url.to_string()
        } else {
            name.to_string()
        };
        out.push(Bookmark {
            pinyin: search::pinyin_of(&title),
            title_lower: title.to_lowercase(),
            url_lower: url.to_lowercase(),
            folder_lower: folder.to_lowercase(),
            title,
            url: url.to_string(),
            folder: folder.to_string(),
            source,
        });
        return;
    }
    let Some(children) = node.get("children").and_then(Value::as_array) else {
        return;
    };
    let next = if name.is_empty() {
        folder.to_string()
    } else if folder.is_empty() {
        name.to_string()
    } else {
        format!("{folder} / {name}")
    };
    for child in children {
        walk(child, &next, source, out);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_url_nodes() {
        let text = r#"{
            "roots": {
                "bookmark_bar": {
                    "type": "folder", "name": "书签栏",
                    "children": [
                        {"type": "url", "name": "GitHub", "url": "https://github.com/"},
                        {"type": "folder", "name": "文档", "children": [
                            {"type": "url", "name": "Rust 文档", "url": "https://doc.rust-lang.org/"}
                        ]}
                    ]
                }
            }
        }"#;
        let items = parse(text, "Chrome");
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].title, "GitHub");
        assert_eq!(items[1].folder, "书签栏 / 文档");
        assert!(items[1].pinyin.is_some());
    }

    #[test]
    fn tolerates_invalid_json() {
        assert!(parse("not json", "Edge").is_empty());
    }

    #[test]
    fn parses_workspaces_v2_with_chinese_fallback() {
        let text = r#"{
            "roots": {
                "workspaces_v2": {
                    "type": "folder",
                    "name": "",
                    "children": [
                        {"type": "url", "name": "工作区页", "url": "https://ws.example/"}
                    ]
                }
            }
        }"#;
        let items = parse(text, "Edge");
        assert_eq!(items.len(), 1);
        assert_eq!(items[0].folder, "工作区");
    }
}
