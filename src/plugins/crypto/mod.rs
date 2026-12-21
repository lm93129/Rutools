//! 加密安全类工具。

pub mod cypher;
pub mod hash;
pub mod hmac_generator;
pub mod mnemonic;
pub mod pdf_signature;
pub mod pw_hash;
pub mod rsa_keypair;
pub mod shared;
pub mod strength;
pub mod token;
pub mod ulid_generator;
pub mod uuid_generator;

use crate::plugins::{Plugin, PluginKind, category, plugin};

pub fn plugins() -> Vec<Plugin> {
    vec![
        plugin(
            "token-generator",
            "钥",
            "令牌生成器",
            "按字符集与长度批量生成加密随机令牌，自动去重，一键复制。",
            category::CRYPTO,
            "token 令牌 随机 密码 生成 字符串 去重",
            PluginKind::Custom(token::page),
        ),
        plugin(
            "hash-text",
            "算",
            "文本哈希",
            "一次算出 MD5、SHA 家族、SHA3 与 RIPEMD 的十六进制摘要。",
            category::CRYPTO,
            "hash 哈希 md5 sha1 sha256 sha512 sha3 ripemd 摘要 校验",
            PluginKind::Custom(hash::page),
        ),
        plugin(
            "bcrypt",
            "锁",
            "bcrypt 密码哈希",
            "按 cost 生成 bcrypt 哈希，或校验密码与已有哈希是否匹配。",
            category::CRYPTO,
            "bcrypt 密码 哈希 加盐 校验 cost 口令",
            PluginKind::Custom(pw_hash::page),
        ),
        plugin(
            "uuid-generator",
            "U",
            "UUID 生成器",
            "生成 v1、v3、v4、v5 与 nil UUID，命名空间可自定义。",
            category::CRYPTO,
            "uuid guid 唯一 标识 随机 v4 v5 命名空间",
            PluginKind::Custom(uuid_generator::page),
        ),
        plugin(
            "ulid-generator",
            "L",
            "ULID 生成器",
            "生成 26 位 Crockford Base32 的 ULID，按字符串排序即按时间排序。",
            category::CRYPTO,
            "ulid 唯一 标识 时间排序 26 位 base32",
            PluginKind::Custom(ulid_generator::page),
        ),
        plugin(
            "encryption",
            "密",
            "文本加密/解密",
            "口令派生密钥后加密或解密文本，密文自带算法与参数。",
            category::CRYPTO,
            "encrypt 加密 解密 aes rc4 3des 口令 密文",
            PluginKind::Custom(cypher::page),
        ),
        plugin(
            "bip39-generator",
            "词",
            "BIP39 助记词",
            "生成 12–24 词英文助记词，并派生可选口令的种子。",
            category::CRYPTO,
            "bip39 助记词 mnemonic 钱包 seed 种子 词表",
            PluginKind::Custom(mnemonic::page),
        ),
        plugin(
            "password-strength-analyser",
            "强",
            "密码强度分析",
            "按字符集与长度估算熵，给出评级与粗略的破解耗时。",
            category::CRYPTO,
            "password strength 密码 强度 熵 破解 评级 安全",
            PluginKind::Custom(strength::page),
        ),
        plugin(
            "rsa-key-pair-generator",
            "R",
            "RSA 密钥对",
            "生成 1024/2048/4096 位 RSA 密钥对，导出 PEM 公私钥。",
            category::CRYPTO,
            "rsa 密钥对 公钥 私钥 pem 生成 非对称 加密",
            PluginKind::Custom(rsa_keypair::page),
        ),
        plugin(
            "pdf-signature-checker",
            "署",
            "PDF 签名检查",
            "读取 PDF 的签名域与 ByteRange，核对签名是否覆盖全文。",
            category::CRYPTO,
            "pdf 签名 检查 signature byterange subfilter 文档",
            PluginKind::Custom(pdf_signature::page),
        ),
        plugin(
            "hmac-generator",
            "署",
            "HMAC 生成器",
            "用密钥和消息算出 MD5、SHA-1、SHA-256、SHA-512 的 HMAC 签名。",
            category::CRYPTO,
            "hmac 签名 消息认证 密钥 sha256 md5 校验",
            PluginKind::Custom(hmac_generator::page),
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registers_all_eleven_tools() {
        let plugins = plugins();
        assert_eq!(plugins.len(), 11);
        let mut ids: Vec<&str> = plugins.iter().map(|p| p.id).collect();
        ids.sort_unstable();
        ids.dedup();
        assert_eq!(ids.len(), 11, "插件 id 不能重复");
        assert!(ids.contains(&"token-generator"));
        assert!(ids.contains(&"hash-text"));
        assert!(ids.contains(&"bcrypt"));
        assert!(ids.contains(&"encryption"));
        assert!(ids.contains(&"bip39-generator"));
        assert!(ids.contains(&"rsa-key-pair-generator"));
        assert!(ids.contains(&"pdf-signature-checker"));
        assert!(ids.iter().any(|id| id.ends_with("strength-analyser")));
        for plugin in &plugins {
            assert!(!plugin.title.is_empty());
            assert!(!plugin.desc.is_empty());
            assert!(!plugin.keywords.is_empty());
            assert!(plugin.glyph.chars().count() <= 2);
        }
    }
}
