use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_ID: AtomicU64 = AtomicU64::new(0);

struct TempDir {
    root: PathBuf,
}

impl TempDir {
    fn new(tag: &str) -> Self {
        let seq = NEXT_ID.fetch_add(1, Ordering::Relaxed);
        let root = std::env::temp_dir().join(format!(
            "rutools-updater-{tag}-{}-{seq}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).expect("创建临时目录失败");
        Self { root }
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn run_bin(args: &[&str], envs: &[(&str, &str)]) -> Output {
    let mut cmd = Command::new(env!("CARGO_BIN_EXE_rutools"));
    cmd.args(args);
    for (k, v) in envs {
        cmd.env(k, v);
    }
    cmd.output().expect("启动 rutools 失败")
}

fn parse_kv(stdout: &str, key: &str) -> String {
    stdout
        .lines()
        .find_map(|line| line.strip_prefix(&format!("{key}=")))
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| panic!("输出缺少 {key}=...\n{stdout}"))
        .to_string()
}

#[test]
fn updater_cli_end_to_end_sign_manifest_and_tamper_detection() {
    let tmp = TempDir::new("cli");
    // 故意放在尚不存在的子目录中，验证 --update-keygen 会自动创建父目录。
    let secret_path = tmp.root.join("keys").join("primary.key");
    let exe_path = tmp.root.join("rutools.exe");
    let notes_path = tmp.root.join("release-notes.json");
    let manifest_path = tmp.root.join("latest.json");
    let assets_dir = tmp.root.join("assets");
    fs::create_dir_all(&assets_dir).expect("创建 assets 目录失败");

    // 1. 生成密钥对并读取公钥
    let keygen = run_bin(&["--update-keygen", secret_path.to_str().unwrap()], &[]);
    assert!(
        keygen.status.success(),
        "--update-keygen 失败: {}",
        String::from_utf8_lossy(&keygen.stderr)
    );
    let keygen_out = String::from_utf8_lossy(&keygen.stdout);
    let pub_key = parse_kv(&keygen_out, "public_key");
    let key_id = parse_kv(&keygen_out, "key_id");

    let public_check = run_bin(&["--update-public", secret_path.to_str().unwrap()], &[]);
    assert!(public_check.status.success());
    let pub_out = String::from_utf8_lossy(&public_check.stdout);
    assert_eq!(parse_kv(&pub_out, "public_key"), pub_key);
    assert_eq!(parse_kv(&pub_out, "key_id"), key_id);

    // 2. 准备假 exe 与更新说明 JSON 并签名
    fs::write(&exe_path, b"fake-rutools-windows-x64-binary-v0.2.0").expect("写入假 exe 失败");
    let notes_json = serde_json::json!({
        "version": "0.2.0",
        "releases": [{
            "version": "0.2.0",
            "date": "2026-12-25",
            "notes": "- 新增应用内自动更新"
        }]
    })
    .to_string();
    fs::write(&notes_path, &notes_json).expect("写入 notes 失败");

    let secret_text = fs::read_to_string(&secret_path).expect("读取私钥失败");
    let sign = run_bin(
        &[
            "--update-sign",
            "0.2.0",
            exe_path.to_str().unwrap(),
            notes_path.to_str().unwrap(),
        ],
        &[("RUTOOLS_UPDATE_SIGNING_KEY", secret_text.trim())],
    );
    assert!(
        sign.status.success(),
        "--update-sign 失败: {}",
        String::from_utf8_lossy(&sign.stderr)
    );

    // 3. 生成清单
    let exe_sig = format!("{}.sig", exe_path.display());
    let notes_sig = format!("{}.sig", notes_path.display());
    let manifest = run_bin(
        &[
            "--update-manifest",
            "0.2.0",
            exe_path.to_str().unwrap(),
            &exe_sig,
            notes_path.to_str().unwrap(),
            &notes_sig,
            manifest_path.to_str().unwrap(),
            "--repo-url",
            "https://github.com/lm93129/Rutools",
        ],
        &[],
    );
    assert!(
        manifest.status.success(),
        "--update-manifest 失败: {}",
        String::from_utf8_lossy(&manifest.stderr)
    );

    fs::copy(&exe_path, assets_dir.join("rutools.exe")).expect("复制假 exe 失败");

    // 4. 正常验签必须通过
    let verify_ok = run_bin(
        &[
            "--verify-update",
            manifest_path.to_str().unwrap(),
            assets_dir.to_str().unwrap(),
            "--pubkey",
            &pub_key,
        ],
        &[],
    );
    assert!(
        verify_ok.status.success(),
        "正常验签应通过: {}",
        String::from_utf8_lossy(&verify_ok.stdout)
    );
    let report: serde_json::Value =
        serde_json::from_slice(&verify_ok.stdout).expect("报告应为合法 JSON");
    assert_eq!(report["passed"], true);

    // 5. 篡改清单版本号必须失败
    let mut bad_ver: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    bad_ver["version"] = serde_json::json!("0.1.9");
    let bad_ver_path = tmp.root.join("bad-ver.json");
    fs::write(&bad_ver_path, serde_json::to_vec(&bad_ver).unwrap()).unwrap();
    let verify_bad_ver = run_bin(
        &[
            "--verify-update",
            bad_ver_path.to_str().unwrap(),
            assets_dir.to_str().unwrap(),
            "--pubkey",
            &pub_key,
        ],
        &[],
    );
    assert!(!verify_bad_ver.status.success(), "篡改版本号必须拒绝");

    // 6. 篡改更新说明正文必须失败
    let mut bad_notes: serde_json::Value =
        serde_json::from_slice(&fs::read(&manifest_path).unwrap()).unwrap();
    bad_notes["notes"]["releaseNotes"] = serde_json::json!(
        r#"{"version":"0.2.0","releases":[{"version":"0.2.0","date":"2026-12-25","notes":"phishing"}]}"#
    );
    let bad_notes_path = tmp.root.join("bad-notes.json");
    fs::write(&bad_notes_path, serde_json::to_vec(&bad_notes).unwrap()).unwrap();
    let verify_bad_notes = run_bin(
        &[
            "--verify-update",
            bad_notes_path.to_str().unwrap(),
            assets_dir.to_str().unwrap(),
            "--pubkey",
            &pub_key,
        ],
        &[],
    );
    assert!(!verify_bad_notes.status.success(), "篡改更新说明必须拒绝");

    // 7. 篡改 exe 字节必须失败
    fs::write(assets_dir.join("rutools.exe"), b"tampered-binary").unwrap();
    let verify_bad_exe = run_bin(
        &[
            "--verify-update",
            manifest_path.to_str().unwrap(),
            assets_dir.to_str().unwrap(),
            "--pubkey",
            &pub_key,
        ],
        &[],
    );
    assert!(!verify_bad_exe.status.success(), "篡改 exe 字节必须拒绝");
}

#[test]
fn apply_update_waits_for_pid_and_replaces_target_file() {
    let tmp = TempDir::new("apply");
    let target = tmp.root.join("fake-target.exe");
    fs::write(&target, b"old-content").expect("写入旧目标文件失败");

    // 使用当前运行完成后立即退出的短命子进程模拟旧进程 PID。
    let mut child = Command::new("cmd.exe")
        .args(["/C", "exit 0"])
        .spawn()
        .expect("启动短命子进程失败");
    let pid = child.id().to_string();
    let _ = child.wait();

    // 以空数据目录下的隔离环境执行 --apply-update（替换后目标不是 PE，重启会静默忽略）。
    let status = Command::new(env!("CARGO_BIN_EXE_rutools"))
        .args([
            "--apply-update",
            "--target",
            target.to_str().unwrap(),
            "--pid",
            &pid,
            "--version",
            "0.2.0",
        ])
        .env("APPDATA", &tmp.root)
        .status()
        .expect("执行 --apply-update 失败");
    assert!(status.success(), "--apply-update 退出异常: {status:?}");

    let expected = fs::read(env!("CARGO_BIN_EXE_rutools")).expect("读取测试二进制失败");
    let actual = fs::read(&target).expect("读取替换后目标文件失败");
    assert_eq!(actual, expected, "目标文件应被原子替换为当前更新助手二进制");
    assert!(
        !tmp.root.join("fake-target.exe.new").exists(),
        "替换完成后不应残留 .new 文件"
    );
}
