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

fn rel_unix(manifest_dir: &Path, path: &Path) -> String {
    path.strip_prefix(manifest_dir)
        .unwrap_or(path)
        .to_string_lossy()
        .replace('\\', "/")
}

/// 剥离行尾 `//` 注释，跳过普通双引号字符串字面量内的 `//`（如 `"https://..."`）。
fn strip_line_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut in_str = false;
    let mut escape = false;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if in_str {
            if escape {
                escape = false;
            } else if b == b'\\' {
                escape = true;
            } else if b == b'"' {
                in_str = false;
            }
        } else if b == b'"' {
            // 简单跳过字符字面量 `'"'`。
            if i >= 1 && i + 1 < bytes.len() && bytes[i - 1] == b'\'' && bytes[i + 1] == b'\'' {
                i += 1;
                continue;
            }
            in_str = true;
        } else if b == b'/' && i + 1 < bytes.len() && bytes[i + 1] == b'/' {
            return &line[..i];
        }
        i += 1;
    }
    line
}

/// 截取独立 `#[cfg(test)] mod tests` 块之前的生产代码，避免被文件中间的测试辅助函数误截断。
fn non_test_code(body: &str) -> &str {
    let lines: Vec<(usize, &str)> = {
        let mut out = Vec::new();
        let mut offset = 0;
        for line in body.split_inclusive('\n') {
            out.push((offset, line));
            offset += line.len();
        }
        out
    };
    for (idx, (offset, line)) in lines.iter().enumerate() {
        if line.trim() == "#[cfg(test)]" {
            for (_, next) in &lines[idx + 1..] {
                let t = next.trim();
                if t.is_empty() || t.starts_with("//") {
                    continue;
                }
                if t.starts_with("mod tests") {
                    return &body[..*offset];
                }
                break;
            }
        }
    }
    body
}

/// 按 ASCII 标识符边界检查 `code` 中是否出现 `ident`。
fn contains_ident(code: &str, ident: &str) -> bool {
    let bytes = code.as_bytes();
    let is_word = |b: u8| b.is_ascii_alphanumeric() || b == b'_';
    for (pos, _) in code.match_indices(ident) {
        let before_ok = pos == 0 || !is_word(bytes[pos - 1]);
        let end = pos + ident.len();
        let after_ok = end == bytes.len() || !is_word(bytes[end]);
        if before_ok && after_ok {
            return true;
        }
    }
    false
}

/// 按模块根边界检查 `code` 中是否出现 `crate_prefix`（如 `windows::`），避免误匹配 `std::os::windows::`。
fn contains_crate_prefix(code: &str, crate_prefix: &str) -> bool {
    let bytes = code.as_bytes();
    for (pos, _) in code.match_indices(crate_prefix) {
        let before_ok = pos == 0 || {
            let prev = bytes[pos - 1];
            if prev == b':' {
                // 仅把独立的根路径 `::windows::` 视为匹配，忽略 `std::os::windows::`。
                pos >= 2
                    && bytes[pos - 2] == b':'
                    && (pos == 2
                        || !(bytes[pos - 3].is_ascii_alphanumeric() || bytes[pos - 3] == b'_'))
            } else {
                !(prev.is_ascii_alphanumeric() || prev == b'_')
            }
        };
        if before_ok {
            return true;
        }
    }
    false
}

/// 将字符串字面量替换为 `""`，避免文档/错误提示文案误触发标识符检查。
fn strip_string_literals(line: &str) -> String {
    let mut out = String::with_capacity(line.len());
    let mut in_str = false;
    let mut escape = false;
    let chars: Vec<char> = line.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        if in_str {
            if escape {
                escape = false;
            } else if c == '\\' {
                escape = true;
            } else if c == '"' {
                in_str = false;
                out.push('"');
            }
        } else if c == '"' {
            if i >= 1 && i + 1 < chars.len() && chars[i - 1] == '\'' && chars[i + 1] == '\'' {
                out.push(c);
            } else {
                in_str = true;
                out.push('"');
            }
        } else {
            out.push(c);
        }
        i += 1;
    }
    out
}

fn check_cpui_and_win32_pitfalls(rel: &str, body: &str) {
    let prod = non_test_code(body);
    let prod_lines: Vec<&str> = prod.lines().collect();

    for (idx, line) in body.lines().enumerate() {
        let code = strip_line_comment(line);
        if code.trim().is_empty() {
            continue;
        }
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
        assert!(
            !(contains_ident(code, "GetVersionExW")
                || contains_ident(code, "GetVersionExA")
                || contains_ident(code, "GetVersion")),
            "{rel}:{} 禁止调用 GetVersion/GetVersionEx*（会受 Version Lie 影响），请复用 platform::os（ntdll::RtlGetVersion）",
            idx + 1
        );
        if rel != "src/ui/preview/pdf/engine.rs" {
            assert!(
                !contains_crate_prefix(code, "windows::"),
                "{rel}:{} 除 src/ui/preview/pdf/engine.rs 外禁止引入 windows::，请保持轻量直接 FFI 写法",
                idx + 1
            );
        }
    }

    // 生产代码调用 PowerShell 时必须在后续 8 行内显式设置 CREATE_NO_WINDOW，防止 GUI 闪黑窗。
    for (idx, line) in prod_lines.iter().enumerate() {
        let code = strip_line_comment(line);
        if code.contains("Command::new(\"powershell.exe\")")
            || code.contains("Command::new(\"powershell\")")
        {
            let end = (idx + 9).min(prod_lines.len());
            let window: String = prod_lines[idx..end]
                .iter()
                .map(|l| strip_line_comment(l))
                .collect::<Vec<_>>()
                .join("\n");
            assert!(
                window.contains(".creation_flags(0x0800_0000)")
                    || window.contains("CREATE_NO_WINDOW"),
                "{rel}:{} 调用 PowerShell 必须设置 .creation_flags(0x0800_0000) 或 CREATE_NO_WINDOW，防止 GUI 闪黑窗",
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
        let rel = rel_unix(manifest_dir, &path);
        check_cpui_and_win32_pitfalls(&rel, &content);
    }
}

/// 固化纯二进制形态、WinRT 线程隔离、纯逻辑模块边界与高精度引擎禁用原生浮点的架构约定。
#[test]
fn architecture_boundaries() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));

    // 保持纯桌面二进制应用，不拆 lib.rs。
    assert!(
        !manifest_dir.join("src/lib.rs").exists(),
        "本项目保持纯桌面二进制形态，不应新增 src/lib.rs"
    );

    // WinRT PDF 渲染包含阻塞 .join()，只能由 src/ui/preview/pdf/engine.rs 的后台会话线程调用。
    let mut files = Vec::new();
    collect_rs_files(&manifest_dir.join("src"), &mut files);
    for path in files {
        let rel = rel_unix(manifest_dir, &path);
        if rel == "src/ui/mod.rs" || rel.starts_with("src/ui/preview/") {
            continue;
        }
        let content = std::fs::read_to_string(&path).expect("读取源码失败");
        for (idx, line) in content.lines().enumerate() {
            let code = strip_line_comment(line);
            assert!(
                !code.contains("pdf_preview") && !code.contains("preview::pdf"),
                "{rel}:{} 禁止直接引用 PDF 预览内部模块（WinRT .join() 只能在 src/ui/preview/pdf/engine.rs 的后台会话线程调用）",
                idx + 1
            );
        }
    }

    // 纯逻辑模块无副作用边界（仅检查生产代码）。
    let purity_rules: &[(&str, &[&str])] = &[
        (
            "src/search/mod.rs",
            &["extern \"system\"", "cpui::", "std::fs", "Command::new"],
        ),
        (
            "src/search/filequery.rs",
            &["std::fs", "std::env", "extern \"system\"", "Command::new"],
        ),
        (
            "src/updater/state.rs",
            &["std::fs", "ureq", "Command::new", "extern \"system\""],
        ),
    ];
    for (rel, forbidden) in purity_rules {
        let content = std::fs::read_to_string(manifest_dir.join(rel)).expect("读取源码失败");
        let prod = non_test_code(&content);
        for (idx, line) in prod.lines().enumerate() {
            let code = strip_line_comment(line);
            for pat in *forbidden {
                assert!(
                    !code.contains(pat),
                    "{rel}:{} 纯逻辑模块禁止依赖 `{pat}`",
                    idx + 1
                );
            }
        }
    }

    // 计算稿纸高精度引擎禁止经由 f64 / f32 中转。
    let engine_rel = "src/plugins/math/calc_paper/engine.rs";
    let engine = std::fs::read_to_string(manifest_dir.join(engine_rel)).expect("读取源码失败");
    for (idx, line) in non_test_code(&engine).lines().enumerate() {
        let code = strip_string_literals(strip_line_comment(line));
        assert!(
            !(contains_ident(&code, "f64") || contains_ident(&code, "f32")),
            "{engine_rel}:{} 高精度计算稿纸引擎禁止使用 f64 / f32 中转",
            idx + 1
        );
    }
}

/// 校验插件目录与 10 个分类一一对应，并与 README.md 中的分类/总数/系统工具数保持同步。
#[test]
fn plugin_directory_and_readme_sync() {
    let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
    let plugins_dir = manifest_dir.join("src/plugins");

    let expected_dirs = [
        "converter",
        "crypto",
        "data",
        "dev",
        "math",
        "measurement",
        "media",
        "network",
        "text",
        "web",
    ];
    let mut actual_dirs: Vec<String> = std::fs::read_dir(&plugins_dir)
        .expect("读取 src/plugins 目录失败")
        .flatten()
        .filter(|e| e.path().is_dir())
        .map(|e| e.file_name().to_string_lossy().into_owned())
        .collect();
    actual_dirs.sort();
    assert_eq!(
        actual_dirs, expected_dirs,
        "src/plugins 一级分类目录与预期 10 分类不一致"
    );

    let mut counts = std::collections::BTreeMap::new();
    let mut total_plugins = 0usize;
    for dir in expected_dirs {
        let mod_path = plugins_dir.join(dir).join("mod.rs");
        assert!(mod_path.exists(), "分类目录 {dir} 缺少 mod.rs");
        let content = std::fs::read_to_string(&mod_path).expect("读取分类 mod.rs 失败");
        assert!(
            content.contains("pub fn plugins()"),
            "src/plugins/{dir}/mod.rs 缺少 pub fn plugins()"
        );
        let count: usize = content
            .lines()
            .map(strip_line_comment)
            .filter(|code| !code.contains("fn plugin("))
            .map(|code| code.matches("plugin(").count())
            .sum();
        counts.insert(dir.to_string(), count);
        total_plugins += count;
    }

    let readme = std::fs::read_to_string(manifest_dir.join("README.md")).expect("读取 README 失败");
    let mut seen_rows = 0usize;
    for line in readme.lines() {
        let trimmed = line.trim();
        if !trimmed.starts_with('|') {
            continue;
        }
        let cols: Vec<&str> = trimmed
            .trim_matches('|')
            .split('|')
            .map(str::trim)
            .collect();
        if cols.len() == 3
            && let Some(dir) = cols[0].strip_prefix('`').and_then(|s| s.strip_suffix('`'))
            && let Some(expected_count) = counts.get(dir)
        {
            let doc_count: usize = cols[2]
                .parse()
                .unwrap_or_else(|_| panic!("README 分类 {dir} 插件数无法解析: {}", cols[2]));
            assert_eq!(
                doc_count, *expected_count,
                "README.md 中分类 `{dir}` 插件数（{doc_count}）与源码（{expected_count}）不一致"
            );
            seen_rows += 1;
        }
    }
    assert_eq!(
        seen_rows,
        expected_dirs.len(),
        "README.md 分类表应完整覆盖全部 10 个插件分类"
    );
    assert!(
        readme.contains(&format!("{total_plugins} 个内置插件")),
        "README.md 应包含 \"{total_plugins} 个内置插件\""
    );

    let tools_rs = std::fs::read_to_string(manifest_dir.join("src/search/tools.rs"))
        .expect("读取 tools.rs 失败");
    let marker = "pub const TOOLS: [Tool; ";
    let start = tools_rs
        .find(marker)
        .expect("src/search/tools.rs 中未找到 pub const TOOLS: [Tool; N]")
        + marker.len();
    let end = tools_rs[start..]
        .find(']')
        .expect("pub const TOOLS 类型声明缺少 ]");
    let tools_count: usize = tools_rs[start..start + end]
        .trim()
        .parse()
        .expect("TOOLS 数量解析失败");
    assert!(
        readme.contains(&format!("{tools_count} 个系统工具")),
        "README.md 应包含 \"{tools_count} 个系统工具\""
    );
}
