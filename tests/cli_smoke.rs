use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_SANDBOX_ID: AtomicU64 = AtomicU64::new(0);

/// 隔离环境变量与数据目录的临时沙盒，测试结束时自动清理。
struct TempSandbox {
    root: PathBuf,
    appdata: PathBuf,
    localappdata: PathBuf,
    home: PathBuf,
    tmp: PathBuf,
}

impl TempSandbox {
    fn new(tag: &str) -> Self {
        let seq = NEXT_SANDBOX_ID.fetch_add(1, Ordering::Relaxed);
        let root =
            std::env::temp_dir().join(format!("rutools-cli-{tag}-{}-{seq}", std::process::id()));
        let _ = fs::remove_dir_all(&root);

        let appdata = root.join("appdata");
        let localappdata = root.join("localappdata");
        let home = root.join("home");
        let tmp = root.join("tmp");
        let docs = root.join("docs");
        let state_dir = appdata.join("rutools");

        for dir in [&state_dir, &localappdata, &home, &tmp, &docs] {
            fs::create_dir_all(dir).expect("创建沙盒目录失败");
        }

        // 写入限定扫描范围的配置，避免测试遍历真实磁盘或触碰真实 %APPDATA%。
        let state = format!("# rutools state v1\nfile_scope\t{}\n", docs.display());
        fs::write(state_dir.join("state.tsv"), state).expect("写入沙盒 state.tsv 失败");
        fs::write(docs.join("预算报告.pdf"), b"%PDF-1.4").expect("写入样例 PDF 失败");
        fs::write(docs.join("chrome_setup.txt"), "setup").expect("写入样例文本失败");

        Self {
            root,
            appdata,
            localappdata,
            home,
            tmp,
        }
    }

    fn run_cli(&self, arg: &str) -> Output {
        Command::new(env!("CARGO_BIN_EXE_rutools"))
            .arg(arg)
            .env("APPDATA", &self.appdata)
            .env("LOCALAPPDATA", &self.localappdata)
            .env("USERPROFILE", &self.home)
            .env("TEMP", &self.tmp)
            .env("TMP", &self.tmp)
            .output()
            .expect("启动 rutools 可执行文件失败")
    }
}

impl Drop for TempSandbox {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn parse_query_block<'a>(stdout: &'a str, prefix: &str) -> (usize, Vec<&'a str>) {
    let mut lines = stdout.lines();
    while let Some(line) = lines.next() {
        if let Some(rest) = line.strip_prefix(prefix) {
            let count = rest
                .split_whitespace()
                .next()
                .and_then(|s| s.parse::<usize>().ok())
                .unwrap_or_else(|| panic!("无法解析命中数: {line}"));
            let mut details = Vec::new();
            for next in lines {
                if next.starts_with("   ") {
                    details.push(next);
                } else {
                    break;
                }
            }
            return (count, details);
        }
    }
    panic!("输出中未找到查询行前缀 {prefix:?}\n完整输出：\n{stdout}");
}

#[test]
fn scan_cli_indexes_scoped_dir_and_writes_report() {
    let sandbox = TempSandbox::new("scan");
    let output = sandbox.run_cli("--scan");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "--scan 退出异常: {:?}\nstdout:\n{stdout}\nstderr:\n{stderr}",
        output.status
    );

    assert!(stdout.contains("files=2"), "stdout:\n{stdout}");
    assert!(stdout.contains("status="), "stdout:\n{stdout}");
    assert!(stdout.contains("elapsed="), "stdout:\n{stdout}");

    // 兼容本机或 CI 可能安装了 Everything SDK 的情况，仅断言命中数至少为 1。
    let (hits, _) = parse_query_block(&stdout, "query \"报告\" -> ");
    assert!(hits >= 1, "报告查询命中数应至少为 1，stdout:\n{stdout}");

    let cache_dir = sandbox.appdata.join("rutools").join("index");
    let rfidx_files: Vec<_> = fs::read_dir(&cache_dir)
        .unwrap_or_else(|e| panic!("未生成隔离索引目录 {}: {e}", cache_dir.display()))
        .flatten()
        .filter(|entry| {
            entry
                .path()
                .extension()
                .and_then(|s| s.to_str())
                .is_some_and(|e| e.eq_ignore_ascii_case("rfidx"))
        })
        .collect();
    assert!(
        !rfidx_files.is_empty(),
        "隔离索引目录 {} 中应至少生成一个 .rfidx 文件",
        cache_dir.display()
    );
    let cache_meta = rfidx_files[0]
        .metadata()
        .unwrap_or_else(|e| panic!("读取 .rfidx 元数据失败: {e}"));
    assert!(cache_meta.len() > 0, "隔离 .rfidx 缓存文件不应为空");

    let report_path = sandbox.tmp.join("rutools-scan.txt");
    let report = fs::read_to_string(&report_path)
        .unwrap_or_else(|e| panic!("未生成隔离报告 {}: {e}", report_path.display()));
    assert!(report.contains("files=2"), "report:\n{report}");
}

#[test]
fn dump_cli_outputs_index_summary_and_core_queries() {
    let sandbox = TempSandbox::new("dump");
    let output = sandbox.run_cli("--dump");
    let stdout = String::from_utf8_lossy(&output.stdout);
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        output.status.success(),
        "--dump 退出异常: {:?}\nstdout:\n{stdout}\nstderr:\n{stderr}",
        output.status
    );

    for key in [
        "apps=",
        "bookmarks=",
        "settings=",
        "files=",
        "file-index=",
        "clips=",
    ] {
        assert!(
            stdout.contains(key),
            "缺少汇总字段 {key}，stdout:\n{stdout}"
        );
    }

    let (calc_expr_hits, calc_expr_lines) = parse_query_block(&stdout, "query \"=12*30\" -> ");
    assert_eq!(calc_expr_hits, 1, "stdout:\n{stdout}");
    assert!(
        calc_expr_lines.iter().any(|l| l.contains("360")),
        "算式结果应包含 360，stdout:\n{stdout}"
    );

    let (display_hits, display_lines) = parse_query_block(&stdout, "query \"显示\" -> ");
    assert!(display_hits >= 1, "stdout:\n{stdout}");
    assert!(
        display_lines.iter().any(|l| l.contains("显示设置")),
        "显示查询应命中 Windows 设置项，stdout:\n{stdout}"
    );

    // SearchOptions::PALETTE 在 Mode::All 下不检索内置系统工具，仅核对查询块正常输出。
    let (panel_hits, panel_lines) = parse_query_block(&stdout, "query \"控制面板\" -> ");
    assert!(panel_hits >= 1, "stdout:\n{stdout}");
    assert!(
        panel_lines.iter().any(|l| l.contains("控制面板")),
        "控制面板查询应有包含关键字的候选，stdout:\n{stdout}"
    );
    let (kzmb_hits, _) = parse_query_block(&stdout, "query \"kzmb\" -> ");
    assert!(kzmb_hits >= 1, "kzmb 查询应返回结果，stdout:\n{stdout}");

    let (calc_hits, _) = parse_query_block(&stdout, "query \"calc\" -> ");
    assert!(
        calc_hits >= 1,
        "calc 查询命中数应至少为 1，stdout:\n{stdout}"
    );

    let (report_hits, report_lines) = parse_query_block(&stdout, "query \"~报告\" -> ");
    assert!(report_hits >= 1, "stdout:\n{stdout}");
    assert!(
        report_lines.iter().any(|l| l.contains("预算报告.pdf")),
        "文件查询应命中沙盒样例文件，stdout:\n{stdout}"
    );

    let (pdf_hits, pdf_lines) = parse_query_block(&stdout, "syntax \"~*.pdf\" -> ");
    assert!(pdf_hits >= 1, "stdout:\n{stdout}");
    assert!(
        pdf_lines.iter().any(|l| l.contains("预算报告.pdf")),
        "文件语法查询应命中沙盒样例 PDF，stdout:\n{stdout}"
    );
}

#[cfg(windows)]
#[test]
fn exe_embeds_application_icon() {
    use std::os::windows::ffi::OsStrExt;
    use std::path::Path;

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ExtractIconExW(
            lpsz_file: *const u16,
            n_icon_index: i32,
            phicon_large: *mut isize,
            phicon_small: *mut isize,
            n_icons: u32,
        ) -> u32;
    }

    #[link(name = "user32")]
    unsafe extern "system" {
        fn DestroyIcon(hicon: isize) -> i32;
    }

    let exe = Path::new(env!("CARGO_BIN_EXE_rutools"));
    let wide: Vec<u16> = exe
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();

    // SAFETY: wide 为以 NUL 结尾的 UTF-16 路径；查询总数时句柄指针传空。
    let count = unsafe {
        ExtractIconExW(
            wide.as_ptr(),
            -1,
            std::ptr::null_mut(),
            std::ptr::null_mut(),
            0,
        )
    };
    assert!(count >= 1, "{} 未嵌入应用图标资源", exe.display());

    let mut large: isize = 0;
    let mut small: isize = 0;
    // SAFETY: wide 以 NUL 结尾，large/small 均为可写本地变量。
    let extracted = unsafe { ExtractIconExW(wide.as_ptr(), 0, &mut large, &mut small, 1) };
    assert!(extracted >= 1, "{} 提取图标句柄失败", exe.display());
    assert!(
        large != 0 && small != 0,
        "{} 应同时提供大小图标句柄（large={large}, small={small}）",
        exe.display()
    );

    // SAFETY: 释放上面成功提取的图标句柄。
    unsafe {
        DestroyIcon(large);
        DestroyIcon(small);
    }
}
