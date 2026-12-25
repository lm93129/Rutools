//! 更新清单解析、多线路 URL 构造与 HTTPS-only 流式下载（基于 ureq 3.6）。
//!
//! 所有网络请求都必须在后台线程执行，手动处理重定向并在每一跳强制校验 https://。

use std::fmt;
use std::io::Read;
use std::sync::LazyLock;
use std::time::Duration;

use serde_json::Value;
use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use url::Url;

use super::signature::{self, Artifact, TrustedKeys};
use super::state::{NotesPayload, ReleaseEntry, SignedNotes, UpdateChannel, UpdateRoute};

pub const REPO: &str = "https://github.com/lm93129/Rutools";
pub const PROXY_PRESETS: [&str; 3] = [
    "https://gh-proxy.com/",
    "https://gh-proxy.org/",
    "https://ghfast.top/",
];
#[cfg(all(target_os = "windows", target_arch = "x86_64"))]
pub const PLATFORM_KEY: &str = "windows-x86_64";
#[cfg(all(target_os = "windows", target_arch = "aarch64"))]
pub const PLATFORM_KEY: &str = "windows-aarch64";
#[cfg(not(all(
    target_os = "windows",
    any(target_arch = "x86_64", target_arch = "aarch64")
)))]
compile_error!("当前仅支持 windows-x86_64 与 windows-aarch64 目标平台");

pub const MAX_MANIFEST_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_BINARY_BYTES: usize = 128 * 1024 * 1024;
pub const MAX_NOTES_BYTES: usize = 2 * 1024 * 1024;
pub const MAX_RELEASES: usize = 20;
const MAX_REDIRECTS: usize = 5;
const STREAM_CHUNK_BYTES: usize = 64 * 1024;

static AGENT: LazyLock<Agent> = LazyLock::new(|| {
    let tls = TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(0)
        .tls_config(tls)
        .build()
        .into()
});

#[derive(Debug, Clone)]
pub enum TransportError {
    Network(String),
    Timeout,
    HttpStatus(u16),
    TooLarge,
    InsecureRedirect,
    InvalidManifest,
    Prerelease,
    InvalidAddress(String),
}

impl fmt::Display for TransportError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Network(detail) => write!(f, "网络连接失败：{detail}"),
            Self::Timeout => f.write_str("请求超时"),
            Self::HttpStatus(code) => write!(f, "服务器返回 HTTP {code}"),
            Self::TooLarge => f.write_str("响应体超出允许上限"),
            Self::InsecureRedirect => f.write_str("拒绝跳转到非 HTTPS 地址"),
            Self::InvalidManifest => f.write_str("更新清单格式无效或缺少当前平台信息"),
            Self::Prerelease => f.write_str("稳定版通道收到预发布版本，已忽略该源"),
            Self::InvalidAddress(msg) => write!(f, "{msg}"),
        }
    }
}

impl std::error::Error for TransportError {}

/// 更新下载源。
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ReleaseSource {
    GitHub,
    Proxy(String),
}

impl ReleaseSource {
    pub fn label(&self) -> String {
        match self {
            Self::GitHub => "GitHub".to_string(),
            Self::Proxy(prefix) => Url::parse(prefix)
                .ok()
                .and_then(|u| u.host_str().map(str::to_owned))
                .unwrap_or_else(|| "proxy".to_string()),
        }
    }

    pub fn manifest_url(&self, channel: UpdateChannel) -> Result<Url, String> {
        let upstream = format!(
            "{REPO}/releases/latest/download/{}",
            channel.manifest_file()
        );
        match self {
            Self::GitHub => via(&upstream, None),
            Self::Proxy(prefix) => via(&upstream, Some(prefix)),
        }
    }

    /// 构造安装包下载地址：直连和代理模式均要求原始地址与官方仓库同源，防 IP 泄露与开放 SSRF。
    pub fn artifact_url(&self, original: &Url) -> Result<Url, String> {
        if !on_github(original) {
            return Err("清单中的下载地址不属于官方 GitHub 仓库".to_string());
        }
        match self {
            Self::GitHub => Ok(original.clone()),
            Self::Proxy(prefix) => via(original.as_str(), Some(prefix)),
        }
    }
}

fn on_github(url: &Url) -> bool {
    Url::parse(REPO).is_ok_and(|repo| repo.origin() == url.origin())
}

fn via(url: &str, prefix: Option<&str>) -> Result<Url, String> {
    let joined = format!("{}{url}", prefix.unwrap_or_default());
    let parsed = Url::parse(&joined).map_err(|_| "更新地址格式无效".to_string())?;
    if parsed.scheme() != "https" {
        return Err("更新地址必须使用 https://".to_string());
    }
    Ok(parsed)
}

/// 规范化并校验代理前缀：必须为无 query/fragment 的 https:// 地址，自动补齐末尾 `/`。
pub fn normalize_proxy(raw: &str) -> Result<String, String> {
    let trimmed = raw.trim();
    let parsed = Url::parse(trimmed).map_err(|_| "代理地址格式无效".to_string())?;
    if parsed.scheme() != "https" || parsed.host_str().is_none() {
        return Err("加速代理必须使用 https:// 地址".to_string());
    }
    if parsed.query().is_some() || parsed.fragment().is_some() {
        return Err("加速代理地址不能包含查询参数或锚点".to_string());
    }
    Ok(if trimmed.ends_with('/') {
        trimmed.to_string()
    } else {
        format!("{trimmed}/")
    })
}

/// 根据线路策略生成尝试顺序。
pub fn sources(route: UpdateRoute, proxy: &str) -> Vec<ReleaseSource> {
    match route {
        UpdateRoute::Direct => vec![ReleaseSource::GitHub],
        UpdateRoute::Proxy => vec![ReleaseSource::Proxy(proxy.to_string())],
        UpdateRoute::Auto => {
            let mut list = vec![
                ReleaseSource::GitHub,
                ReleaseSource::Proxy(proxy.to_string()),
            ];
            for preset in PROXY_PRESETS {
                if !preset.eq_ignore_ascii_case(proxy) {
                    list.push(ReleaseSource::Proxy(preset.to_string()));
                }
            }
            list
        }
    }
}

/// 解析清单后发现的远端新版本。
#[derive(Clone, Debug)]
pub struct RemoteUpdate {
    pub version: String,
    pub date: Option<String>,
    pub url: Url,
    pub sha256: String,
    pub signature: String,
    pub signed_notes: Option<SignedNotes>,
}

/// 解析更新清单 JSON 并按当前版本和通道策略筛选。
pub fn parse_manifest(
    raw: &Value,
    installed: &semver::Version,
    allow_prerelease: bool,
) -> Result<Option<RemoteUpdate>, TransportError> {
    let version = raw["version"]
        .as_str()
        .ok_or(TransportError::InvalidManifest)?
        .trim()
        .trim_start_matches('v')
        .to_string();
    let remote = semver::Version::parse(&version).map_err(|_| TransportError::InvalidManifest)?;
    // 稳定版通道无论版本号高低，收到预发布版本都直接视为该源错误，避免误撤回已下载更新。
    if !allow_prerelease && !remote.pre.is_empty() {
        return Err(TransportError::Prerelease);
    }
    if remote <= *installed {
        return Ok(None);
    }
    let platform = raw
        .get("platforms")
        .and_then(|p| p.get(PLATFORM_KEY))
        .ok_or(TransportError::InvalidManifest)?;
    let url_str = platform["url"]
        .as_str()
        .ok_or(TransportError::InvalidManifest)?;
    let url = Url::parse(url_str).map_err(|_| TransportError::InvalidManifest)?;
    if url.scheme() != "https" {
        return Err(TransportError::InvalidManifest);
    }
    let sha256 = platform["sha256"]
        .as_str()
        .map(str::trim)
        .filter(|s| signature::is_valid_sha256_hex(s))
        .ok_or(TransportError::InvalidManifest)?
        .to_ascii_lowercase();
    let signature = platform["signature"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or(TransportError::InvalidManifest)?
        .to_string();
    let date = raw["pub_date"]
        .as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let signed_notes = raw
        .get("notes")
        .cloned()
        .and_then(|v| serde_json::from_value::<SignedNotes>(v).ok());
    Ok(Some(RemoteUpdate {
        version,
        date,
        url,
        sha256,
        signature,
        signed_notes,
    }))
}

/// 校验并解包清单内联的签名更新说明。
pub fn open_notes(
    signed: &SignedNotes,
    keys: &TrustedKeys,
    version: &str,
) -> Result<Vec<ReleaseEntry>, String> {
    if signed.release_notes.len() > MAX_NOTES_BYTES {
        return Err("更新说明体积超出上限".to_string());
    }
    signature::verify_artifact(
        signed.release_notes.as_bytes(),
        None,
        &signed.signature,
        keys,
        Artifact::ReleaseNotes,
        version,
    )
    .map_err(|e| e.to_string())?;
    let payload: NotesPayload = serde_json::from_str(&signed.release_notes)
        .map_err(|_| "更新说明 JSON 无效".to_string())?;
    if payload.version.trim_start_matches('v') != version.trim_start_matches('v') {
        return Err("更新说明版本号与清单不一致".to_string());
    }
    let mut releases = payload.releases;
    releases.truncate(MAX_RELEASES);
    Ok(releases)
}

/// 执行 HTTPS-only 请求，手动跟随最多 5 跳 HTTPS 重定向，并流式限制最大字节数。
pub fn fetch_stream(
    start_url: &Url,
    timeout: Duration,
    limit: usize,
    mut on_chunk: impl FnMut(usize, Option<u64>),
) -> Result<Vec<u8>, TransportError> {
    let mut current = start_url.clone();
    let user_agent = concat!("Rutools/", env!("CARGO_PKG_VERSION"));
    for _ in 0..=MAX_REDIRECTS {
        if current.scheme() != "https" {
            return Err(TransportError::InsecureRedirect);
        }
        let response = AGENT
            .get(current.as_str())
            .header("User-Agent", user_agent)
            .config()
            .timeout_global(Some(timeout))
            .build()
            .call()
            .map_err(map_ureq_error)?;
        let status = response.status().as_u16();
        if matches!(status, 301 | 302 | 303 | 307 | 308) {
            let location = response
                .headers()
                .get("location")
                .and_then(|v| v.to_str().ok())
                .ok_or(TransportError::HttpStatus(status))?;
            let next = current
                .join(location)
                .map_err(|_| TransportError::InsecureRedirect)?;
            if next.scheme() != "https" {
                return Err(TransportError::InsecureRedirect);
            }
            current = next;
            continue;
        }
        if !(200..=299).contains(&status) {
            return Err(TransportError::HttpStatus(status));
        }
        let total = response
            .headers()
            .get("content-length")
            .and_then(|v| v.to_str().ok())
            .and_then(|s| s.trim().parse::<u64>().ok());
        if total.is_some_and(|len| len > limit as u64) {
            return Err(TransportError::TooLarge);
        }
        let mut reader = response.into_body().into_reader();
        return read_limited(&mut reader, total, limit, &mut on_chunk);
    }
    Err(TransportError::Network("重定向次数过多".to_string()))
}

fn read_limited(
    reader: &mut impl Read,
    total: Option<u64>,
    limit: usize,
    on_chunk: &mut impl FnMut(usize, Option<u64>),
) -> Result<Vec<u8>, TransportError> {
    if total.is_some_and(|len| len > limit as u64) {
        return Err(TransportError::TooLarge);
    }
    let mut bytes = Vec::new();
    let mut buf = [0u8; STREAM_CHUNK_BYTES];
    loop {
        let read = reader.read(&mut buf).map_err(|e| {
            if matches!(
                e.kind(),
                std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
            ) {
                TransportError::Timeout
            } else {
                TransportError::Network("读取响应中断".to_string())
            }
        })?;
        if read == 0 {
            break;
        }
        if read > limit - bytes.len() {
            return Err(TransportError::TooLarge);
        }
        bytes
            .try_reserve(read)
            .map_err(|_| TransportError::TooLarge)?;
        bytes.extend_from_slice(&buf[..read]);
        on_chunk(read, total);
    }
    Ok(bytes)
}

fn map_ureq_error(err: ureq::Error) -> TransportError {
    match err {
        ureq::Error::Timeout(_) => TransportError::Timeout,
        ureq::Error::Io(io)
            if matches!(
                io.kind(),
                std::io::ErrorKind::TimedOut | std::io::ErrorKind::WouldBlock
            ) =>
        {
            TransportError::Timeout
        }
        other => TransportError::Network(other.to_string()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::updater::signature::SecretKey;

    fn sample_manifest(version: &str, url: &str) -> Value {
        serde_json::json!({
            "version": version,
            "pub_date": "2026-12-25",
            "platforms": {
                PLATFORM_KEY: {
                    "url": url,
                    "sha256": "a".repeat(64),
                    "signature": "c2ln"
                }
            }
        })
    }

    #[test]
    fn platform_key_matches_target_arch() {
        let expected = format!("windows-{}", std::env::consts::ARCH);
        assert_eq!(PLATFORM_KEY, expected);
    }

    #[test]
    fn normalizes_and_validates_proxy_prefix() {
        assert_eq!(
            normalize_proxy("https://gh-proxy.com").unwrap(),
            "https://gh-proxy.com/"
        );
        assert_eq!(
            normalize_proxy("  https://ghfast.top/  ").unwrap(),
            "https://ghfast.top/"
        );
        assert!(normalize_proxy("http://gh-proxy.com/").is_err());
        assert!(normalize_proxy("https://gh-proxy.com/?a=1").is_err());
        assert!(normalize_proxy("https://gh-proxy.com/#frag").is_err());
    }

    #[test]
    fn source_rejects_non_github_artifact_urls() {
        let evil = Url::parse("https://evil.example/rutools.exe").unwrap();
        assert!(ReleaseSource::GitHub.artifact_url(&evil).is_err());
        assert!(
            ReleaseSource::Proxy("https://gh-proxy.com/".to_string())
                .artifact_url(&evil)
                .is_err()
        );
        let good =
            Url::parse("https://github.com/lm93129/Rutools/releases/download/v0.2.0/rutools.exe")
                .unwrap();
        assert_eq!(ReleaseSource::GitHub.artifact_url(&good).unwrap(), good);
        assert_eq!(
            ReleaseSource::Proxy("https://gh-proxy.com/".to_string())
                .artifact_url(&good)
                .unwrap()
                .as_str(),
            "https://gh-proxy.com/https://github.com/lm93129/Rutools/releases/download/v0.2.0/rutools.exe"
        );
    }

    #[test]
    fn stable_channel_rejects_prereleases_regardless_of_version() {
        let installed = semver::Version::parse("0.2.0-beta.2").unwrap();
        let url = "https://github.com/lm93129/Rutools/releases/download/v0.2.0/rutools.exe";
        for ver in ["0.2.0-beta.1", "0.2.0-beta.2", "0.2.0-beta.3"] {
            assert!(matches!(
                parse_manifest(&sample_manifest(ver, url), &installed, false),
                Err(TransportError::Prerelease)
            ));
        }
        assert!(
            parse_manifest(&sample_manifest("0.2.0-beta.2", url), &installed, true)
                .unwrap()
                .is_none()
        );
        let next = parse_manifest(&sample_manifest("0.2.0-beta.3", url), &installed, true)
            .unwrap()
            .unwrap();
        assert_eq!(next.version, "0.2.0-beta.3");
        let stable = parse_manifest(&sample_manifest("0.2.0", url), &installed, false)
            .unwrap()
            .unwrap();
        assert_eq!(stable.version, "0.2.0");
    }

    #[test]
    fn rejects_insecure_scheme_and_oversized_stream() {
        let installed = semver::Version::parse("0.1.0").unwrap();
        assert!(
            parse_manifest(
                &sample_manifest("0.2.0", "http://github.com/lm93129/Rutools/rutools.exe"),
                &installed,
                false
            )
            .is_err()
        );

        let mut cursor = std::io::Cursor::new(vec![1u8; 10]);
        let mut reported = 0usize;
        assert!(matches!(
            read_limited(&mut cursor, None, 4, &mut |n, _| reported += n),
            Err(TransportError::TooLarge)
        ));
        assert_eq!(reported, 0);

        let mut cursor2 = std::io::Cursor::new(vec![1u8; 4]);
        let ok = read_limited(&mut cursor2, Some(4), 4, &mut |n, _| reported += n).unwrap();
        assert_eq!(ok.len(), 4);
        assert_eq!(reported, 4);
    }

    #[test]
    fn open_notes_verifies_signature_and_version_binding() {
        let sk = SecretKey::from_seed([5; 32]);
        let pk = sk.public_key_base64();
        let keys = TrustedKeys::from_base64_list(&[pk.as_str()]).unwrap();
        let payload = serde_json::json!({
            "version": "0.2.0",
            "releases": [{ "version": "0.2.0", "date": "2026-12-25", "notes": "- 新增自动更新" }]
        })
        .to_string();
        let sig = sk
            .sign(Artifact::ReleaseNotes, "0.2.0", payload.as_bytes())
            .unwrap();
        let signed = SignedNotes {
            release_notes: payload,
            signature: sig,
        };
        let entries = open_notes(&signed, &keys, "0.2.0").unwrap();
        assert_eq!(entries.len(), 1);
        assert_eq!(entries[0].version, "0.2.0");
        assert!(open_notes(&signed, &keys, "0.2.1").is_err());
    }
}
