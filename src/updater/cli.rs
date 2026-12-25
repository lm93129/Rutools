//! 纯 Rust 更新工具链 CLI 子命令（免额外工具 crate，CI 与本地可直接调用 `rutools.exe`）：
//!
//! - `--apply-update --target <exe> --pid <pid> --version <ver> [--relaunch-hidden] [--elevated]`
//! - `--update-keygen <secret-file>`
//! - `--update-public <secret-file>`
//! - `--update-sign <version> <file>...`（私钥从环境变量 `RUTOOLS_UPDATE_SIGNING_KEY` 读取）
//! - `--update-manifest <version> <exe> <exe.sig> <notes.json> <notes.json.sig> <out.json> [--repo-url <url>]`
//! - `--verify-update <manifest.json> <assets-dir> [--pubkey <base64>]`

use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::Path;

use serde_json::{Value, json};
use url::Url;

use super::apply;
use super::signature::{self, Artifact, SecretKey, TrustedKeys};
use super::state::{NotesPayload, SignedNotes};
use super::transport;

/// 若命令行包含更新子命令则执行并返回退出码，否则返回 `None` 正常启动桌面应用。
pub fn run_if_requested() -> Option<i32> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let first = args.first()?.as_str();
    match first {
        "--apply-update" => Some(apply::run_apply_update(&args[1..])),
        "--update-keygen" => Some(cmd_keygen(&args[1..])),
        "--update-public" => Some(cmd_public(&args[1..])),
        "--update-sign" => Some(cmd_sign(&args[1..])),
        "--update-manifest" => Some(cmd_manifest(&args[1..])),
        "--verify-update" => Some(cmd_verify(&args[1..])),
        _ => None,
    }
}

fn cmd_keygen(args: &[String]) -> i32 {
    let [secret_path] = args else {
        eprintln!("用法：rutools --update-keygen <私钥文件路径>");
        return 87;
    };
    let path = Path::new(secret_path);
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
        && let Err(err) = fs::create_dir_all(parent)
    {
        eprintln!("创建私钥目录 {} 失败：{err}", parent.display());
        return 1;
    }
    let key = SecretKey::generate();
    let res = OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(path)
        .and_then(|mut f| f.write_all(key.encode().as_bytes()));
    if let Err(err) = res {
        eprintln!("写入私钥文件失败（已存在文件不会被覆盖）：{err}");
        return 1;
    }
    println!("key_id={}", key.id());
    println!("public_key={}", key.public_key_base64());
    println!("secret_file={secret_path}");
    0
}

fn cmd_public(args: &[String]) -> i32 {
    let [secret_path] = args else {
        eprintln!("用法：rutools --update-public <私钥文件路径>");
        return 87;
    };
    let text = match fs::read_to_string(secret_path) {
        Ok(t) => t,
        Err(err) => {
            eprintln!("读取私钥文件失败：{err}");
            return 1;
        }
    };
    let key = match SecretKey::decode(&text) {
        Ok(k) => k,
        Err(err) => {
            eprintln!("私钥格式错误：{err}");
            return 1;
        }
    };
    println!("key_id={}", key.id());
    println!("public_key={}", key.public_key_base64());
    0
}

fn cmd_sign(args: &[String]) -> i32 {
    let Some((version, files)) = args.split_first() else {
        eprintln!("用法：rutools --update-sign <版本> <文件>...");
        return 87;
    };
    if files.is_empty() {
        eprintln!("用法：rutools --update-sign <版本> <文件>...");
        return 87;
    }
    let plain_ver = version.trim().trim_start_matches('v');
    if semver::Version::parse(plain_ver).is_err() {
        eprintln!("无效的 SemVer 版本号：{version}");
        return 87;
    }
    let key_text = match std::env::var("RUTOOLS_UPDATE_SIGNING_KEY") {
        Ok(v) if !v.trim().is_empty() => v,
        _ => {
            eprintln!("缺少环境变量 RUTOOLS_UPDATE_SIGNING_KEY");
            return 1;
        }
    };
    let key = match SecretKey::decode(&key_text) {
        Ok(k) => k,
        Err(err) => {
            eprintln!("RUTOOLS_UPDATE_SIGNING_KEY 无效：{err}");
            return 1;
        }
    };
    for file in files {
        let path = Path::new(file);
        let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
            eprintln!("无法读取文件名：{file}");
            return 1;
        };
        let Some(artifact) = Artifact::of_file_name(name) else {
            eprintln!("不支持的更新产物文件名：{name}");
            return 1;
        };
        let data = match fs::read(path) {
            Ok(d) => d,
            Err(err) => {
                eprintln!("读取 {file} 失败：{err}");
                return 1;
            }
        };
        let sig = match key.sign(artifact, plain_ver, &data) {
            Ok(s) => s,
            Err(err) => {
                eprintln!("签名 {file} 失败：{err}");
                return 1;
            }
        };
        let sig_path = format!("{file}.sig");
        if let Err(err) = fs::write(&sig_path, sig) {
            eprintln!("写入签名文件 {sig_path} 失败：{err}");
            return 1;
        }
        println!(
            "signed={file} artifact={} key_id={}",
            artifact.label(),
            key.id()
        );
    }
    0
}

fn cmd_manifest(args: &[String]) -> i32 {
    if args.len() < 6 {
        eprintln!(
            "用法：rutools --update-manifest <版本> <exe> <exe.sig> <notes.json> <notes.json.sig> <输出清单.json> [--repo-url <url>]"
        );
        return 87;
    }
    let version = args[0].trim().trim_start_matches('v');
    if semver::Version::parse(version).is_err() {
        eprintln!("无效的 SemVer 版本号：{}", args[0]);
        return 87;
    }
    let exe_path = Path::new(&args[1]);
    let exe_sig_path = Path::new(&args[2]);
    let notes_path = Path::new(&args[3]);
    let notes_sig_path = Path::new(&args[4]);
    let out_path = Path::new(&args[5]);

    let mut repo_url = transport::REPO.to_string();
    let mut i = 6;
    while i < args.len() {
        match args[i].as_str() {
            "--repo-url" => {
                i += 1;
                let Some(val) = args.get(i) else {
                    eprintln!("--repo-url 缺少参数");
                    return 87;
                };
                repo_url = val.trim_end_matches('/').to_string();
            }
            other => {
                eprintln!("未知参数：{other}");
                return 87;
            }
        }
        i += 1;
    }

    let exe_bytes = match fs::read(exe_path) {
        Ok(b) => b,
        Err(err) => {
            eprintln!("读取可执行文件失败：{err}");
            return 1;
        }
    };
    let exe_sig = match fs::read_to_string(exe_sig_path) {
        Ok(s) => s.trim().to_string(),
        Err(err) => {
            eprintln!("读取 exe 签名文件失败：{err}");
            return 1;
        }
    };
    let notes_text = match fs::read_to_string(notes_path) {
        Ok(s) => s,
        Err(err) => {
            eprintln!("读取更新日志 JSON 失败：{err}");
            return 1;
        }
    };
    let notes_sig = match fs::read_to_string(notes_sig_path) {
        Ok(s) => s.trim().to_string(),
        Err(err) => {
            eprintln!("读取更新日志签名失败：{err}");
            return 1;
        }
    };
    let payload: NotesPayload = match serde_json::from_str(&notes_text) {
        Ok(p) => p,
        Err(err) => {
            eprintln!("更新日志 JSON 格式无效：{err}");
            return 1;
        }
    };
    if payload.version.trim_start_matches('v') != version {
        eprintln!("更新日志版本号与目标版本不一致");
        return 1;
    }
    let exe_name = match exe_path.file_name().and_then(|n| n.to_str()) {
        Some(n) => n,
        None => {
            eprintln!("无法提取可执行文件名");
            return 1;
        }
    };
    let pub_date = payload
        .releases
        .first()
        .map(|r| r.date.clone())
        .filter(|d| !d.is_empty())
        .unwrap_or_else(|| chrono::Utc::now().format("%Y-%m-%d").to_string());
    let sha256 = signature::sha256_hex(&exe_bytes);
    let download_url = format!("{repo_url}/releases/download/v{version}/{exe_name}");
    if !Url::parse(&download_url).is_ok_and(|u| u.scheme() == "https") {
        eprintln!("生成的下载地址不是合法 https URL：{download_url}");
        return 1;
    }
    let manifest = json!({
        "version": version,
        "pub_date": pub_date,
        "platforms": {
            transport::PLATFORM_KEY: {
                "url": download_url,
                "sha256": sha256,
                "signature": exe_sig,
            }
        },
        "notes": {
            "releaseNotes": notes_text,
            "signature": notes_sig,
        }
    });
    let serialized = match serde_json::to_string_pretty(&manifest) {
        Ok(s) => s,
        Err(err) => {
            eprintln!("序列化清单失败：{err}");
            return 1;
        }
    };
    if let Err(err) = apply::write_atomic(out_path, serialized.as_bytes()) {
        eprintln!("写入清单文件失败：{err}");
        return 1;
    }
    println!("manifest={}", out_path.display());
    0
}

fn cmd_verify(args: &[String]) -> i32 {
    if args.len() < 2 {
        println!(
            "{}",
            json!({ "passed": false, "error": "用法：--verify-update <manifest.json> <assets-dir> [--pubkey <base64>]" })
        );
        return 87;
    }
    let manifest_path = Path::new(&args[0]);
    let assets_dir = Path::new(&args[1]);
    let mut pubkeys_override: Vec<String> = Vec::new();
    let mut i = 2;
    while i < args.len() {
        match args[i].as_str() {
            "--pubkey" => {
                i += 1;
                let Some(val) = args.get(i) else {
                    println!(
                        "{}",
                        json!({ "passed": false, "error": "--pubkey 缺少参数" })
                    );
                    return 87;
                };
                pubkeys_override.push(val.clone());
            }
            other => {
                println!(
                    "{}",
                    json!({ "passed": false, "error": format!("未知参数：{other}") })
                );
                return 87;
            }
        }
        i += 1;
    }

    let keys = if pubkeys_override.is_empty() {
        TrustedKeys::embedded()
    } else {
        let refs: Vec<&str> = pubkeys_override.iter().map(String::as_str).collect();
        match TrustedKeys::from_base64_list(&refs) {
            Ok(k) => k,
            Err(err) => {
                println!("{}", json!({ "passed": false, "error": err.to_string() }));
                return 1;
            }
        }
    };

    match verify_release(manifest_path, assets_dir, &keys) {
        Ok(checked) => {
            println!("{}", json!({ "passed": true, "checked": checked }));
            0
        }
        Err(error) => {
            println!("{}", json!({ "passed": false, "error": error }));
            1
        }
    }
}

fn verify_release(
    manifest_path: &Path,
    assets_dir: &Path,
    keys: &TrustedKeys,
) -> Result<Vec<String>, String> {
    if keys.is_empty() {
        return Err("没有可用于验签的公钥".to_string());
    }
    let meta = fs::metadata(manifest_path).map_err(|e| format!("读取清单失败：{e}"))?;
    if meta.len() > transport::MAX_MANIFEST_BYTES as u64 {
        return Err("清单体积超出上限".to_string());
    }
    let bytes = fs::read(manifest_path).map_err(|e| format!("读取清单失败：{e}"))?;
    let raw: Value = serde_json::from_slice(&bytes).map_err(|_| "清单不是合法 JSON".to_string())?;
    let version = raw["version"]
        .as_str()
        .ok_or_else(|| "清单缺少 version 字段".to_string())?
        .trim()
        .trim_start_matches('v');
    semver::Version::parse(version).map_err(|_| "清单 version 不是合法 SemVer".to_string())?;

    let platform = raw
        .get("platforms")
        .and_then(|p| p.get(transport::PLATFORM_KEY))
        .ok_or_else(|| format!("清单缺少 {} 平台条目", transport::PLATFORM_KEY))?;
    let url_str = platform["url"]
        .as_str()
        .ok_or_else(|| "平台条目缺少 url".to_string())?;
    let url = Url::parse(url_str).map_err(|_| "平台条目 url 无效".to_string())?;
    if url.scheme() != "https" {
        return Err("平台条目 url 必须使用 https://".to_string());
    }
    let file_name = url
        .path_segments()
        .and_then(|mut segs| segs.next_back())
        .filter(|name| {
            !name.is_empty()
                && name
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+' | '_'))
        })
        .ok_or_else(|| "平台条目 url 缺少合法文件名".to_string())?;
    if Artifact::of_file_name(file_name) != Some(Artifact::WindowsX64Exe) {
        return Err(format!("{file_name} 不是合法的 Windows x64 更新包文件名"));
    }
    let sha256 = platform["sha256"]
        .as_str()
        .filter(|s| signature::is_valid_sha256_hex(s))
        .ok_or_else(|| "平台条目缺少合法 sha256".to_string())?;
    let sig = platform["signature"]
        .as_str()
        .filter(|s| !s.trim().is_empty())
        .ok_or_else(|| "平台条目缺少 signature".to_string())?;

    let exe_bytes =
        fs::read(assets_dir.join(file_name)).map_err(|e| format!("读取 {file_name} 失败：{e}"))?;
    signature::verify_artifact(
        &exe_bytes,
        Some(sha256),
        sig,
        keys,
        Artifact::WindowsX64Exe,
        version,
    )
    .map_err(|e| format!("{file_name} 校验失败：{e}"))?;

    let mut checked = vec![transport::PLATFORM_KEY.to_string()];
    if let Some(notes_val) = raw.get("notes") {
        let notes: SignedNotes = serde_json::from_value(notes_val.clone())
            .map_err(|_| "清单 notes 字段格式无效".to_string())?;
        transport::open_notes(&notes, keys, version)
            .map_err(|e| format!("更新日志校验失败：{e}"))?;
        checked.push("release-notes".to_string());
    }
    Ok(checked)
}
