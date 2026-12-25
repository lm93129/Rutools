//! 应用内更新的 Ed25519 + SHA-256 签名与验签。
//!
//! 签名覆盖固定格式声明（上下文 + 产物类型 + 版本号 + SHA-256），
//! 防止代理篡改文件、跨版本降级或把一种产物挪用为另一种产物。
//!
//! 文本编码：
//! - 公钥：Base64(32 字节 Ed25519 公钥)
//! - 签名：Base64(8 字节 key_id || 64 字节 Ed25519 签名)
//! - 私钥：`rutools-ed25519-seed:` + Base64(32 字节随机种子)

use std::fmt;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ed25519_dalek::{Signature, Signer, SigningKey, VerifyingKey};
use rand::RngCore;
use sha2::{Digest, Sha256};

pub const CONTEXT: &str = "rutools-update-v1";
pub const SECRET_PREFIX: &str = "rutools-ed25519-seed:";
const KEY_ID_BYTES: usize = 8;
const PUBLIC_KEY_BYTES: usize = 32;
const SIGNATURE_BYTES: usize = 64;

/// 签名绑定的产物类型。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Artifact {
    WindowsX64Exe,
    ReleaseNotes,
}

impl Artifact {
    pub const fn label(self) -> &'static str {
        match self {
            Self::WindowsX64Exe => "windows-x86_64-exe",
            Self::ReleaseNotes => "release-notes",
        }
    }

    /// 根据文件名识别对应的更新产物类型。
    pub fn of_file_name(name: &str) -> Option<Self> {
        let lower = name.to_ascii_lowercase();
        if lower == "release-notes.json" {
            return Some(Self::ReleaseNotes);
        }
        if lower == "rutools.exe"
            || (lower.starts_with("rutools")
                && (lower.ends_with("_x64.exe") || lower.ends_with("-x64.exe")))
        {
            return Some(Self::WindowsX64Exe);
        }
        None
    }
}

/// 验签或密钥编解码错误（固定文本，避免泄露内部路径或敏感信息）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SigError {
    Malformed,
    UnknownKey,
    Invalid,
    HashMismatch,
    InvalidVersion,
    InvalidHash,
}

impl fmt::Display for SigError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::Malformed => "更新签名或密钥格式无效",
            Self::UnknownKey => "更新签名使用了不受信任的密钥",
            Self::Invalid => "更新签名校验未通过",
            Self::HashMismatch => "文件 SHA-256 校验不一致",
            Self::InvalidVersion => "更新版本号格式无效",
            Self::InvalidHash => "SHA-256 摘要格式无效",
        })
    }
}

impl std::error::Error for SigError {}

/// 公钥 SHA-256 的前 8 字节，用于主备多公钥快速定位。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct KeyId([u8; KEY_ID_BYTES]);

impl KeyId {
    fn of(public_bytes: &[u8; PUBLIC_KEY_BYTES]) -> Self {
        let digest = Sha256::digest(public_bytes);
        let mut id = [0u8; KEY_ID_BYTES];
        id.copy_from_slice(&digest[..KEY_ID_BYTES]);
        Self(id)
    }
}

impl fmt::Display for KeyId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for b in self.0 {
            write!(f, "{b:02x}")?;
        }
        Ok(())
    }
}

/// 计算字节切片的小写十六进制 SHA-256 摘要。
pub fn sha256_hex(data: &[u8]) -> String {
    let digest = Sha256::digest(data);
    let mut out = String::with_capacity(64);
    for b in digest {
        use fmt::Write as _;
        let _ = write!(out, "{b:02x}");
    }
    out
}

/// 判断字符串是否为 64 位十六进制 SHA-256 摘要。
pub fn is_valid_sha256_hex(text: &str) -> bool {
    text.len() == 64 && text.bytes().all(|b| b.is_ascii_hexdigit())
}

/// 构造待签名的规范化声明文本。
pub fn statement(artifact: Artifact, version: &str, sha256_hex: &str) -> Result<Vec<u8>, SigError> {
    let version = version.strip_prefix('v').unwrap_or(version);
    let plain = |c: char| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '+');
    if version.is_empty() || version.len() > 64 || !version.chars().all(plain) {
        return Err(SigError::InvalidVersion);
    }
    if sha256_hex.len() != 64
        || !sha256_hex
            .bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    {
        return Err(SigError::InvalidHash);
    }
    Ok(format!(
        "{CONTEXT}\nartifact:{}\nversion:{version}\nsha256:{sha256_hex}\n",
        artifact.label()
    )
    .into_bytes())
}

/// 客户端信任的 Ed25519 公钥。
#[derive(Clone)]
pub struct PublicKey {
    id: KeyId,
    key: VerifyingKey,
}

impl PublicKey {
    pub fn decode(text: &str) -> Option<Self> {
        let bytes = STANDARD.decode(text.trim()).ok()?;
        let raw: [u8; PUBLIC_KEY_BYTES] = bytes.try_into().ok()?;
        let key = VerifyingKey::from_bytes(&raw).ok()?;
        Some(Self {
            id: KeyId::of(&raw),
            key,
        })
    }
}

impl fmt::Debug for PublicKey {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "PublicKey({})", self.id)
    }
}

/// 信任的公钥集合（支持主备密钥轮换）。
#[derive(Clone, Debug, Default)]
pub struct TrustedKeys {
    keys: Vec<PublicKey>,
}

impl TrustedKeys {
    /// 读取编译期内置公钥。仅在 debug 构建且显式设置 `RUTOOLS_ALLOW_DEV_UPDATE=1`
    /// 时允许从 `RUTOOLS_UPDATE_PUBKEY` 注入测试公钥；release 构建严格只认 `super::PUBKEYS`。
    pub fn embedded() -> Self {
        #[cfg(debug_assertions)]
        if std::env::var("RUTOOLS_ALLOW_DEV_UPDATE").as_deref() == Ok("1")
            && let Ok(key) = std::env::var("RUTOOLS_UPDATE_PUBKEY")
            && let Ok(trusted) = Self::from_base64_list(&[key.as_str()])
        {
            return trusted;
        }
        Self::from_base64_list(super::PUBKEYS).unwrap_or_default()
    }

    pub fn from_base64_list(list: &[&str]) -> Result<Self, SigError> {
        let mut keys = Vec::with_capacity(list.len());
        for text in list {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                continue;
            }
            let key = PublicKey::decode(trimmed).ok_or(SigError::Malformed)?;
            if !keys.iter().any(|k: &PublicKey| k.id == key.id) {
                keys.push(key);
            }
        }
        Ok(Self { keys })
    }

    pub fn is_empty(&self) -> bool {
        self.keys.is_empty()
    }
}

/// 校验产物的 SHA-256（可选外部预期值）与 Ed25519 严格签名，成功返回签名密钥 ID。
pub fn verify_artifact(
    data: &[u8],
    expected_sha256: Option<&str>,
    signature_b64: &str,
    keys: &TrustedKeys,
    artifact: Artifact,
    version: &str,
) -> Result<KeyId, SigError> {
    let actual_sha = sha256_hex(data);
    if let Some(expected) = expected_sha256
        && !actual_sha.eq_ignore_ascii_case(expected.trim())
    {
        return Err(SigError::HashMismatch);
    }
    let raw = STANDARD
        .decode(signature_b64.trim())
        .map_err(|_| SigError::Malformed)?;
    if raw.len() != KEY_ID_BYTES + SIGNATURE_BYTES {
        return Err(SigError::Malformed);
    }
    let (id_slice, sig_slice) = raw.split_at(KEY_ID_BYTES);
    let key = keys
        .keys
        .iter()
        .find(|key| key.id.0 == id_slice)
        .ok_or(SigError::UnknownKey)?;
    let sig_bytes: [u8; SIGNATURE_BYTES] = sig_slice.try_into().map_err(|_| SigError::Malformed)?;
    let sig = Signature::from_bytes(&sig_bytes);
    let msg = statement(artifact, version, &actual_sha)?;
    key.key
        .verify_strict(&msg, &sig)
        .map_err(|_| SigError::Invalid)?;
    Ok(key.id)
}

/// 签名私钥（仅 CLI 签名工具与测试使用；常规运行路径只验签）。
pub struct SecretKey {
    signing: SigningKey,
    id: KeyId,
}

impl SecretKey {
    /// 从 32 字节种子构造私钥。
    pub fn from_seed(seed: [u8; PUBLIC_KEY_BYTES]) -> Self {
        let signing = SigningKey::from_bytes(&seed);
        let pub_bytes = signing.verifying_key().to_bytes();
        Self {
            signing,
            id: KeyId::of(&pub_bytes),
        }
    }

    /// 使用操作系统安全随机源生成新私钥。
    pub fn generate() -> Self {
        let mut seed = [0u8; PUBLIC_KEY_BYTES];
        rand::rngs::OsRng.fill_bytes(&mut seed);
        let key = Self::from_seed(seed);
        // 擦除栈上的临时种子副本。
        seed.fill(0);
        key
    }

    /// 编码为带前缀的文本形式，避免误当成其他密钥。
    pub fn encode(&self) -> String {
        let mut seed = self.signing.to_bytes();
        let encoded = format!("{SECRET_PREFIX}{}", STANDARD.encode(seed));
        seed.fill(0);
        encoded
    }

    /// 从带前缀的文本形式解码私钥。
    pub fn decode(text: &str) -> Result<Self, SigError> {
        let trimmed = text.trim();
        let body = trimmed
            .strip_prefix(SECRET_PREFIX)
            .ok_or(SigError::Malformed)?;
        let bytes = STANDARD
            .decode(body.trim())
            .map_err(|_| SigError::Malformed)?;
        let mut seed: [u8; PUBLIC_KEY_BYTES] = bytes.try_into().map_err(|_| SigError::Malformed)?;
        let key = Self::from_seed(seed);
        seed.fill(0);
        Ok(key)
    }

    pub fn public_key_base64(&self) -> String {
        STANDARD.encode(self.signing.verifying_key().to_bytes())
    }

    pub fn id(&self) -> KeyId {
        self.id
    }

    /// 对指定产物字节生成 Base64(key_id || signature)。
    pub fn sign(&self, artifact: Artifact, version: &str, data: &[u8]) -> Result<String, SigError> {
        let digest = sha256_hex(data);
        let msg = statement(artifact, version, &digest)?;
        let sig = self.signing.sign(&msg);
        let mut combined = Vec::with_capacity(KEY_ID_BYTES + SIGNATURE_BYTES);
        combined.extend_from_slice(&self.id.0);
        combined.extend_from_slice(&sig.to_bytes());
        Ok(STANDARD.encode(combined))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_key(byte: u8) -> SecretKey {
        SecretKey::from_seed([byte; 32])
    }

    #[test]
    fn key_encode_decode_round_trip() {
        let sk = SecretKey::generate();
        let text = sk.encode();
        assert!(text.starts_with(SECRET_PREFIX));
        let restored = SecretKey::decode(&text).unwrap();
        assert_eq!(sk.id(), restored.id());
        assert_eq!(sk.public_key_base64(), restored.public_key_base64());
        assert!(SecretKey::decode("wrong-prefix:abc").is_err());
    }

    #[test]
    fn sign_and_verify_binds_bytes_hash_version_and_artifact() {
        let sk = test_key(7);
        let pk_b64 = sk.public_key_base64();
        let keys = TrustedKeys::from_base64_list(&[pk_b64.as_str()]).unwrap();
        let payload = b"rutools fake binary payload";
        let sha = sha256_hex(payload);
        let sig = sk.sign(Artifact::WindowsX64Exe, "0.2.0", payload).unwrap();

        let id = verify_artifact(
            payload,
            Some(&sha),
            &sig,
            &keys,
            Artifact::WindowsX64Exe,
            "v0.2.0",
        )
        .unwrap();
        assert_eq!(id, sk.id());

        // 篡改字节
        assert_eq!(
            verify_artifact(
                b"tampered",
                None,
                &sig,
                &keys,
                Artifact::WindowsX64Exe,
                "0.2.0"
            ),
            Err(SigError::Invalid)
        );
        // 预期 SHA-256 不一致
        assert_eq!(
            verify_artifact(
                payload,
                Some(&"0".repeat(64)),
                &sig,
                &keys,
                Artifact::WindowsX64Exe,
                "0.2.0"
            ),
            Err(SigError::HashMismatch)
        );
        // 降级/跨版本挪用
        assert_eq!(
            verify_artifact(
                payload,
                Some(&sha),
                &sig,
                &keys,
                Artifact::WindowsX64Exe,
                "0.1.9"
            ),
            Err(SigError::Invalid)
        );
        // 跨产物类型挪用
        assert_eq!(
            verify_artifact(
                payload,
                Some(&sha),
                &sig,
                &keys,
                Artifact::ReleaseNotes,
                "0.2.0"
            ),
            Err(SigError::Invalid)
        );
    }

    #[test]
    fn supports_primary_and_backup_keys_and_rejects_unknown() {
        let primary = test_key(1);
        let backup = test_key(2);
        let foreign = test_key(3);
        let p1 = primary.public_key_base64();
        let p2 = backup.public_key_base64();
        let keys = TrustedKeys::from_base64_list(&[p1.as_str(), p2.as_str()]).unwrap();
        let payload = b"notes";

        let sig_backup = backup
            .sign(Artifact::ReleaseNotes, "0.3.0", payload)
            .unwrap();
        assert_eq!(
            verify_artifact(
                payload,
                None,
                &sig_backup,
                &keys,
                Artifact::ReleaseNotes,
                "0.3.0"
            ),
            Ok(backup.id())
        );

        let sig_foreign = foreign
            .sign(Artifact::ReleaseNotes, "0.3.0", payload)
            .unwrap();
        assert_eq!(
            verify_artifact(
                payload,
                None,
                &sig_foreign,
                &keys,
                Artifact::ReleaseNotes,
                "0.3.0"
            ),
            Err(SigError::UnknownKey)
        );
    }

    #[test]
    fn recognizes_release_file_names() {
        assert_eq!(
            Artifact::of_file_name("rutools.exe"),
            Some(Artifact::WindowsX64Exe)
        );
        assert_eq!(
            Artifact::of_file_name("Rutools_0.2.0_x64.exe"),
            Some(Artifact::WindowsX64Exe)
        );
        assert_eq!(
            Artifact::of_file_name("rutools-0.2.0-x64.exe"),
            Some(Artifact::WindowsX64Exe)
        );
        assert_eq!(
            Artifact::of_file_name("release-notes.json"),
            Some(Artifact::ReleaseNotes)
        );
        assert_eq!(Artifact::of_file_name("other.bin"), None);
    }
}
