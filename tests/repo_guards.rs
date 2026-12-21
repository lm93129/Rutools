use std::path::{Path, PathBuf};

fn collect_rs_files(dir: &Path, out: &mut Vec<PathBuf>) {
    if let Ok(entries) = std::fs::read_dir(dir) {
        for entry in entries.flatten() {
            let path = entry.path();
            if path.is_dir() {
                collect_rs_files(&path, out);
            } else if path.extension().and_then(|s| s.to_str()) == Some("rs") {
                out.push(path);
            }
        }
    }
}

fn check_lines(rel: &str, body: &str) {
    for (idx, line) in body.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.starts_with("//") {
            continue;
        }
        let code = trimmed.split("//").next().unwrap_or(trimmed);
        assert!(
            !code.contains("SetWindowPos"),
            "{rel}:{} 禁止调用 SetWindowPos（CPUI 浮窗应在创建时用 Options::position 定位）",
            idx + 1
        );
        assert!(
            !code.contains("Microsoft/Windows/Start Menu"),
            "{rel}:{} 开始菜单路径必须用 PathBuf::join，避免正斜杠导致 SHGetFileInfoW 返回 0",
            idx + 1
        );
        assert!(
            !(code.contains(".w(1)") || code.contains(".w(1.0)")),
            "{rel}:{} 请使用 ui.vertical_separator()，不要手画 1px 矩形充当竖向分隔线",
            idx + 1
        );
        for (pos, _) in code.match_indices(".drag_window()") {
            let before = &code[..pos];
            assert!(
                before.ends_with("ui"),
                "{rel}:{} 禁止调用 Container::drag_window()（会触发 Win32 SW_MAXIMIZE 导致透明窗白屏或浮窗误放大），请改用 children_with_response + ui.drag_window()",
                idx + 1
            );
        }
    }
}

/// 把消融评估与历史踩坑中反复出现的代码模式固化为自动化防回归检查。
#[test]
fn cpui_and_win32_pitfall_guards() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let src_dir = manifest_dir.join("src");
    let mut files = Vec::new();
    collect_rs_files(&src_dir, &mut files);
    assert!(!files.is_empty(), "未扫描到 src/**/*.rs");

    for path in files {
        let content = std::fs::read_to_string(&path).expect("读取源码失败");
        let rel = path
            .strip_prefix(manifest_dir)
            .unwrap_or(&path)
            .to_string_lossy();
        check_lines(&rel, &content);
    }
}
