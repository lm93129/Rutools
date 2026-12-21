//! 翻译源静态注册表、统一语言代码表与五个适配器。

use std::cell::RefCell;
use std::sync::{OnceLock, RwLock};
use std::time::Instant;

use serde_json::{Value, json};
use url::Url;

use crate::plugins::text::translate::{
    DEFAULT_DEEPL_URL, DEFAULT_OPENAI_MODEL, DEFAULT_OPENAI_URL, Lang, PER_PROVIDER_TIMEOUT_MS,
    comparable, http, secret,
};
use crate::store::TranslateSettings;

const MYMEMORY_MAX_BYTES: usize = 500;
const OPENAI_TEST_TIMEOUT_MS: u64 = 10_000;

/// 翻译源统一错误分类（不包含 API key 或用户输入）。
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProviderError {
    Timeout,
    Network,
    Http(u16),
    Auth,
    RateLimited,
    BadResponse,
    TooLong,
}

impl ProviderError {
    pub fn message(self) -> String {
        match self {
            ProviderError::Timeout => "超时".to_string(),
            ProviderError::Network => "请求失败".to_string(),
            ProviderError::Http(code) => format!("HTTP {code}"),
            ProviderError::Auth => "API Key 无效或无权限".to_string(),
            ProviderError::RateLimited => "429".to_string(),
            ProviderError::BadResponse => "响应格式异常".to_string(),
            ProviderError::TooLong => "文本过长".to_string(),
        }
    }
}

/// 极简翻译源函数签名：`(text, from, to, key, timeout_ms)`。
pub type TranslateFn = fn(&str, Lang, Lang, Option<&str>, u64) -> Result<String, ProviderError>;

/// 极简翻译源契约。
pub struct ProviderSpec {
    pub id: &'static str,
    pub name: &'static str,
    pub needs_key: bool,
    pub default_priority: i32,
    /// `text` 已 trim；`from` / `to` 必为具体语言（非 `Auto`）；`timeout_ms` 为本次剩余预算。
    pub translate: TranslateFn,
}

static PROVIDERS: [ProviderSpec; 5] = [
    ProviderSpec {
        id: "edge-web",
        name: "微软 Edge 网页",
        needs_key: false,
        default_priority: 100,
        translate: edge_translate,
    },
    ProviderSpec {
        id: "google-web",
        name: "Google 网页",
        needs_key: false,
        default_priority: 90,
        translate: google_translate,
    },
    ProviderSpec {
        id: "mymemory",
        name: "MyMemory",
        needs_key: false,
        default_priority: 80,
        translate: mymemory_translate,
    },
    ProviderSpec {
        id: "deepl",
        name: "DeepL API",
        needs_key: true,
        default_priority: 60,
        translate: deepl_translate,
    },
    ProviderSpec {
        id: "openai-compat",
        name: "OpenAI 兼容 LLM",
        needs_key: true,
        default_priority: 50,
        translate: openai_translate,
    },
];

pub fn providers() -> &'static [ProviderSpec] {
    &PROVIDERS
}

#[derive(Clone, Debug)]
struct RuntimeConfig {
    deepl_url: String,
    openai_url: String,
    openai_model: String,
}

impl RuntimeConfig {
    fn from_settings(settings: &TranslateSettings) -> Self {
        let deepl = settings.deepl_url.trim();
        let oai_url = settings.openai_url.trim();
        let oai_model = settings.openai_model.trim();
        Self {
            deepl_url: if deepl.is_empty() {
                DEFAULT_DEEPL_URL.to_string()
            } else {
                deepl.to_string()
            },
            openai_url: if oai_url.is_empty() {
                DEFAULT_OPENAI_URL.to_string()
            } else {
                oai_url.to_string()
            },
            openai_model: if oai_model.is_empty() {
                DEFAULT_OPENAI_MODEL.to_string()
            } else {
                oai_model.to_string()
            },
        }
    }
}

thread_local! {
    static THREAD_RUNTIME_CONFIG: RefCell<Option<RuntimeConfig>> = const { RefCell::new(None) };
}

/// 线程局部运行时配置守卫：保持 5 参数 provider 契约的同时避免多线程并发读写全局端点竞态。
pub struct ScopedRuntimeConfig {
    previous: Option<RuntimeConfig>,
}

impl Drop for ScopedRuntimeConfig {
    fn drop(&mut self) {
        let prev = self.previous.take();
        THREAD_RUNTIME_CONFIG.with(|cell| {
            *cell.borrow_mut() = prev;
        });
    }
}

pub fn scope_runtime_config(settings: &TranslateSettings) -> ScopedRuntimeConfig {
    let next = RuntimeConfig::from_settings(settings);
    let previous = THREAD_RUNTIME_CONFIG.with(|cell| cell.borrow_mut().replace(next));
    ScopedRuntimeConfig { previous }
}

/// 校验自定义 API 端点地址：远程主机必须使用 https://，仅本机回环地址允许明文 http://。
pub fn validate_endpoint_url(raw: &str) -> Result<Url, ProviderError> {
    let parsed = Url::parse(raw.trim()).map_err(|_| ProviderError::BadResponse)?;
    match parsed.scheme() {
        "https" => {
            if parsed.host_str().is_none() {
                return Err(ProviderError::BadResponse);
            }
            Ok(parsed)
        }
        "http" => {
            let is_loopback = match parsed.host() {
                Some(url::Host::Domain(host)) => host.eq_ignore_ascii_case("localhost"),
                Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
                Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
                None => false,
            };
            if is_loopback {
                Ok(parsed)
            } else {
                Err(ProviderError::BadResponse)
            }
        }
        _ => Err(ProviderError::BadResponse),
    }
}

static DEEPL_URL: OnceLock<RwLock<String>> = OnceLock::new();
static OPENAI_CONFIG: OnceLock<RwLock<(String, String)>> = OnceLock::new();

fn deepl_url_store() -> &'static RwLock<String> {
    DEEPL_URL.get_or_init(|| RwLock::new(DEFAULT_DEEPL_URL.to_string()))
}

fn openai_config_store() -> &'static RwLock<(String, String)> {
    OPENAI_CONFIG.get_or_init(|| {
        RwLock::new((
            DEFAULT_OPENAI_URL.to_string(),
            DEFAULT_OPENAI_MODEL.to_string(),
        ))
    })
}

pub fn current_deepl_url() -> String {
    if let Some(url) =
        THREAD_RUNTIME_CONFIG.with(|cell| cell.borrow().as_ref().map(|c| c.deepl_url.clone()))
    {
        return url;
    }
    deepl_url_store()
        .read()
        .map(|s| s.clone())
        .unwrap_or_else(|_| DEFAULT_DEEPL_URL.to_string())
}

pub fn current_openai_config() -> (String, String) {
    if let Some(cfg) = THREAD_RUNTIME_CONFIG.with(|cell| {
        cell.borrow()
            .as_ref()
            .map(|c| (c.openai_url.clone(), c.openai_model.clone()))
    }) {
        return cfg;
    }
    openai_config_store()
        .read()
        .map(|c| c.clone())
        .unwrap_or_else(|_| {
            (
                DEFAULT_OPENAI_URL.to_string(),
                DEFAULT_OPENAI_MODEL.to_string(),
            )
        })
}

// ── 统一语言代码表 ────────────────────────────────────────────────────────

fn edge_lang(lang: Lang) -> Result<&'static str, ProviderError> {
    match lang {
        Lang::Zh => Ok("zh-Hans"),
        Lang::En => Ok("en"),
        Lang::Ja => Ok("ja"),
        Lang::Ko => Ok("ko"),
        Lang::Auto => Err(ProviderError::BadResponse),
    }
}

fn google_lang(lang: Lang) -> Result<&'static str, ProviderError> {
    match lang {
        Lang::Zh => Ok("zh-CN"),
        Lang::En => Ok("en"),
        Lang::Ja => Ok("ja"),
        Lang::Ko => Ok("ko"),
        Lang::Auto => Err(ProviderError::BadResponse),
    }
}

fn mymemory_lang(lang: Lang) -> Result<&'static str, ProviderError> {
    match lang {
        Lang::Zh => Ok("zh-CN"),
        Lang::En => Ok("en"),
        Lang::Ja => Ok("ja"),
        Lang::Ko => Ok("ko"),
        Lang::Auto => Err(ProviderError::BadResponse),
    }
}

fn deepl_source_lang(lang: Lang) -> Result<&'static str, ProviderError> {
    match lang {
        Lang::Zh => Ok("ZH"),
        Lang::En => Ok("EN"),
        Lang::Ja => Ok("JA"),
        Lang::Ko => Ok("KO"),
        Lang::Auto => Err(ProviderError::BadResponse),
    }
}

fn deepl_target_lang(lang: Lang) -> Result<&'static str, ProviderError> {
    match lang {
        Lang::Zh => Ok("ZH-HANS"),
        Lang::En => Ok("EN"),
        Lang::Ja => Ok("JA"),
        Lang::Ko => Ok("KO"),
        Lang::Auto => Err(ProviderError::BadResponse),
    }
}

fn openai_lang_name(lang: Lang) -> Result<&'static str, ProviderError> {
    match lang {
        Lang::Zh => Ok("Simplified Chinese"),
        Lang::En => Ok("English"),
        Lang::Ja => Ok("Japanese"),
        Lang::Ko => Ok("Korean"),
        Lang::Auto => Err(ProviderError::BadResponse),
    }
}

// ── 真实连接测试（设置页按钮调用） ─────────────────────────────────────────

pub fn test_provider(spec: &ProviderSpec, settings: &TranslateSettings) -> Result<u64, String> {
    let _guard = scope_runtime_config(settings);
    let key = if spec.needs_key {
        match secret::load_key(spec.id) {
            Some(k) => Some(k),
            None => return Err("未配置 API Key".to_string()),
        }
    } else {
        None
    };
    let timeout_ms = if spec.id == "openai-compat" {
        OPENAI_TEST_TIMEOUT_MS
    } else {
        PER_PROVIDER_TIMEOUT_MS
    };
    let start = Instant::now();
    let sample = "Hello";
    match (spec.translate)(sample, Lang::En, Lang::Zh, key.as_deref(), timeout_ms) {
        Ok(text) => {
            let trimmed = text.trim();
            if trimmed.is_empty() {
                Err("响应格式异常".to_string())
            } else if comparable(trimmed) == comparable(sample) {
                Err("返回了原文".to_string())
            } else {
                Ok(start.elapsed().as_millis() as u64)
            }
        }
        Err(err) => Err(err.message()),
    }
}

// ── HTML 实体转义/解码（Edge 网页端点专用） ────────────────────────────────

pub(crate) fn escape_html(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for c in input.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&#39;"),
            _ => out.push(c),
        }
    }
    out
}

pub(crate) fn unescape_html(input: &str) -> String {
    if !input.contains('&') {
        return input.to_string();
    }
    let mut out = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let after = &rest[amp..];
        if let Some(semi) = after.find(';') {
            let entity = &after[1..semi];
            if let Some(decoded) = decode_entity(entity) {
                out.push_str(&decoded);
                rest = &after[semi + 1..];
                continue;
            }
        }
        out.push('&');
        rest = &after[1..];
    }
    out.push_str(rest);
    out
}

fn decode_entity(entity: &str) -> Option<String> {
    match entity {
        "amp" => Some("&".to_string()),
        "lt" => Some("<".to_string()),
        "gt" => Some(">".to_string()),
        "quot" => Some("\"".to_string()),
        "apos" => Some("'".to_string()),
        _ => {
            let code = if let Some(hex) = entity
                .strip_prefix("#x")
                .or_else(|| entity.strip_prefix("#X"))
            {
                u32::from_str_radix(hex, 16).ok()?
            } else {
                let dec = entity.strip_prefix('#')?;
                dec.parse::<u32>().ok()?
            };
            char::from_u32(code).map(|c| c.to_string())
        }
    }
}

// ── edge-web ──────────────────────────────────────────────────────────────

fn edge_translate(
    text: &str,
    from: Lang,
    to: Lang,
    _key: Option<&str>,
    timeout_ms: u64,
) -> Result<String, ProviderError> {
    let from_code = edge_lang(from)?;
    let to_code = edge_lang(to)?;
    let mut url = Url::parse("https://edge.microsoft.com/translate/translatetext")
        .map_err(|_| ProviderError::BadResponse)?;
    url.query_pairs_mut()
        .append_pair("from", from_code)
        .append_pair("to", to_code)
        .append_pair("isEnterpriseClient", "false");
    let body = json!([escape_html(text)]);
    let value = http::post_json(url.as_str(), timeout_ms, &[], &body)?;
    parse_edge_response(&value)
}

pub(crate) fn parse_edge_response(value: &Value) -> Result<String, ProviderError> {
    let items = value.as_array().ok_or(ProviderError::BadResponse)?;
    if items.len() != 1 {
        return Err(ProviderError::BadResponse);
    }
    let text = items[0]
        .get("translations")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .and_then(|entry| entry.get("text"))
        .and_then(Value::as_str)
        .ok_or(ProviderError::BadResponse)?;
    let decoded = unescape_html(text);
    let trimmed = decoded.trim();
    if trimmed.is_empty() {
        return Err(ProviderError::BadResponse);
    }
    Ok(trimmed.to_string())
}

// ── google-web ────────────────────────────────────────────────────────────

fn google_translate(
    text: &str,
    from: Lang,
    to: Lang,
    _key: Option<&str>,
    timeout_ms: u64,
) -> Result<String, ProviderError> {
    let from_code = google_lang(from)?;
    let to_code = google_lang(to)?;
    let mut url = Url::parse("https://translate.googleapis.com/translate_a/single")
        .map_err(|_| ProviderError::BadResponse)?;
    url.query_pairs_mut()
        .append_pair("client", "gtx")
        .append_pair("sl", from_code)
        .append_pair("tl", to_code)
        .append_pair("dt", "t");
    // 用 POST 表单传正文，避免长中文在 GET URI 中超过长度上限返回 414。
    let value = http::post_form(url.as_str(), timeout_ms, &[], &[("q", text)])?;
    parse_google_response(&value)
}

pub(crate) fn parse_google_response(value: &Value) -> Result<String, ProviderError> {
    let segments = value
        .get(0)
        .and_then(Value::as_array)
        .ok_or(ProviderError::BadResponse)?;
    let mut out = String::new();
    for seg in segments {
        if let Some(part) = seg.get(0).and_then(Value::as_str) {
            out.push_str(part);
        }
    }
    let trimmed = out.trim();
    if trimmed.is_empty() {
        return Err(ProviderError::BadResponse);
    }
    Ok(trimmed.to_string())
}

// ── mymemory ──────────────────────────────────────────────────────────────

fn mymemory_translate(
    text: &str,
    from: Lang,
    to: Lang,
    _key: Option<&str>,
    timeout_ms: u64,
) -> Result<String, ProviderError> {
    if text.len() > MYMEMORY_MAX_BYTES {
        return Err(ProviderError::TooLong);
    }
    let from_code = mymemory_lang(from)?;
    let to_code = mymemory_lang(to)?;
    let mut url = Url::parse("https://api.mymemory.translated.net/get")
        .map_err(|_| ProviderError::BadResponse)?;
    url.query_pairs_mut()
        .append_pair("q", text)
        .append_pair("langpair", &format!("{from_code}|{to_code}"));
    let value = http::get_json(url.as_str(), timeout_ms, &[])?;
    parse_mymemory_response(&value)
}

pub(crate) fn parse_mymemory_response(value: &Value) -> Result<String, ProviderError> {
    if value.get("quotaFinished").and_then(Value::as_bool) == Some(true) {
        return Err(ProviderError::RateLimited);
    }
    let status = match value.get("responseStatus") {
        Some(Value::Number(n)) => n.as_u64(),
        Some(Value::String(s)) => s.parse::<u64>().ok(),
        _ => None,
    };
    match status {
        Some(200) => {}
        Some(429) => return Err(ProviderError::RateLimited),
        _ => return Err(ProviderError::BadResponse),
    }
    let text = value
        .get("responseData")
        .and_then(|d| d.get("translatedText"))
        .and_then(Value::as_str)
        .ok_or(ProviderError::BadResponse)?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(ProviderError::BadResponse);
    }
    Ok(trimmed.to_string())
}

// ── deepl ─────────────────────────────────────────────────────────────────

fn deepl_translate(
    text: &str,
    from: Lang,
    to: Lang,
    key: Option<&str>,
    timeout_ms: u64,
) -> Result<String, ProviderError> {
    let key = key
        .filter(|k| !k.trim().is_empty())
        .ok_or(ProviderError::Auth)?;
    let source_code = deepl_source_lang(from)?;
    let target_code = deepl_target_lang(to)?;
    let endpoint = current_deepl_url();
    let parsed = validate_endpoint_url(&endpoint)?;
    let auth = format!("DeepL-Auth-Key {}", key.trim());
    let body = json!({
        "text": [text],
        "source_lang": source_code,
        "target_lang": target_code,
    });
    let value = http::post_json(
        parsed.as_str(),
        timeout_ms,
        &[("Authorization", &auth)],
        &body,
    )?;
    parse_deepl_response(&value)
}

pub(crate) fn parse_deepl_response(value: &Value) -> Result<String, ProviderError> {
    let text = value
        .get("translations")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .and_then(|entry| entry.get("text"))
        .and_then(Value::as_str)
        .ok_or(ProviderError::BadResponse)?;
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Err(ProviderError::BadResponse);
    }
    Ok(trimmed.to_string())
}

// ── openai-compat ─────────────────────────────────────────────────────────

/// 规范化 OpenAI 兼容端点：支持完整 `/chat/completions`、Base URL（如 `.../v1`）或纯域名。
pub(crate) fn normalize_openai_endpoint(raw: &str) -> Result<String, ProviderError> {
    let trimmed = raw.trim();
    let candidate = if trimmed.is_empty() {
        DEFAULT_OPENAI_URL
    } else {
        trimmed
    };
    let mut parsed = validate_endpoint_url(candidate)?;
    let clean_path = parsed.path().trim_end_matches('/');
    if clean_path.ends_with("/chat/completions") {
        if parsed.path().ends_with('/') {
            let fixed = clean_path.to_string();
            parsed.set_path(&fixed);
        }
        return Ok(parsed.to_string());
    }
    let next_path = if clean_path.is_empty() {
        "/v1/chat/completions".to_string()
    } else {
        format!("{clean_path}/chat/completions")
    };
    parsed.set_path(&next_path);
    Ok(parsed.to_string())
}

fn openai_translate(
    text: &str,
    from: Lang,
    to: Lang,
    key: Option<&str>,
    timeout_ms: u64,
) -> Result<String, ProviderError> {
    let (endpoint, model) = current_openai_config();
    openai_translate_with(&endpoint, &model, text, from, to, key, timeout_ms)
}

fn openai_translate_with(
    endpoint: &str,
    model: &str,
    text: &str,
    from: Lang,
    to: Lang,
    key: Option<&str>,
    timeout_ms: u64,
) -> Result<String, ProviderError> {
    let key = key
        .map(str::trim)
        .filter(|k| !k.is_empty())
        .ok_or(ProviderError::Auth)?;
    let from_name = openai_lang_name(from)?;
    let to_name = openai_lang_name(to)?;
    let url = normalize_openai_endpoint(endpoint)?;
    let model = {
        let trimmed = model.trim();
        if trimmed.is_empty() {
            DEFAULT_OPENAI_MODEL
        } else {
            trimmed
        }
    };
    let system_prompt = format!(
        "You are a professional translator. Translate the user's text from {from_name} to {to_name}. Output ONLY the translation without explanations, notes, or surrounding quotes."
    );
    let auth = format!("Bearer {key}");
    let body = json!({
        "model": model,
        "temperature": 0,
        "messages": [
            { "role": "system", "content": system_prompt },
            { "role": "user", "content": text }
        ]
    });
    let value = http::post_json(&url, timeout_ms, &[("Authorization", &auth)], &body)?;
    parse_openai_response(&value)
}

fn strip_think_tags(mut text: &str) -> &str {
    loop {
        let trimmed = text.trim_start();
        if let Some(after_open) = trimmed.strip_prefix("<think>")
            && let Some(end_idx) = after_open.find("</think>")
        {
            text = &after_open[end_idx + "</think>".len()..];
            continue;
        }
        return trimmed.trim();
    }
}

pub(crate) fn parse_openai_response(value: &Value) -> Result<String, ProviderError> {
    let content = value
        .get("choices")
        .and_then(Value::as_array)
        .and_then(|arr| arr.first())
        .and_then(|choice| choice.get("message"))
        .and_then(|msg| msg.get("content"))
        .ok_or(ProviderError::BadResponse)?;

    let raw = match content {
        Value::String(s) => s.clone(),
        Value::Array(parts) => {
            let mut joined = String::new();
            for part in parts {
                if let Some(t) = part.get("text").and_then(Value::as_str) {
                    joined.push_str(t);
                }
            }
            joined
        }
        _ => return Err(ProviderError::BadResponse),
    };
    let cleaned = strip_think_tags(&raw);
    if cleaned.is_empty() {
        return Err(ProviderError::BadResponse);
    }
    Ok(cleaned.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn language_codes_cover_concrete_langs_and_reject_auto() {
        for lang in [Lang::Zh, Lang::En, Lang::Ja, Lang::Ko] {
            assert!(edge_lang(lang).is_ok());
            assert!(google_lang(lang).is_ok());
            assert!(mymemory_lang(lang).is_ok());
            assert!(deepl_source_lang(lang).is_ok());
            assert!(deepl_target_lang(lang).is_ok());
            assert!(openai_lang_name(lang).is_ok());
        }
        assert_eq!(edge_lang(Lang::Zh), Ok("zh-Hans"));
        assert_eq!(google_lang(Lang::Zh), Ok("zh-CN"));
        assert_eq!(mymemory_lang(Lang::Zh), Ok("zh-CN"));
        assert_eq!(deepl_source_lang(Lang::Zh), Ok("ZH"));
        assert_eq!(deepl_target_lang(Lang::Zh), Ok("ZH-HANS"));
        assert_eq!(openai_lang_name(Lang::Zh), Ok("Simplified Chinese"));

        assert!(edge_lang(Lang::Auto).is_err());
        assert!(google_lang(Lang::Auto).is_err());
        assert!(mymemory_lang(Lang::Auto).is_err());
        assert!(deepl_source_lang(Lang::Auto).is_err());
        assert!(deepl_target_lang(Lang::Auto).is_err());
        assert!(openai_lang_name(Lang::Auto).is_err());
    }

    #[test]
    fn html_escape_and_unescape_single_pass() {
        let raw = "a < b & c > \"d\" 'e'";
        assert_eq!(
            escape_html(raw),
            "a &lt; b &amp; c &gt; &quot;d&quot; &#39;e&#39;"
        );
        assert_eq!(unescape_html(&escape_html(raw)), raw);
        // 双重转义只解码一层，避免 &amp;lt; 变成 <
        assert_eq!(unescape_html("&amp;lt;"), "&lt;");
    }

    #[test]
    fn parse_edge_normal_and_invalid() {
        let ok = json!([{"translations":[{"text":"a &lt; b &amp; c"}]}]);
        assert_eq!(parse_edge_response(&ok), Ok("a < b & c".to_string()));
        assert_eq!(
            parse_edge_response(&json!([])),
            Err(ProviderError::BadResponse)
        );
        assert_eq!(
            parse_edge_response(&json!([{"translations":[{"text":" "}]}])),
            Err(ProviderError::BadResponse)
        );
    }

    #[test]
    fn parse_google_nested_segments() {
        let ok = json!([
            [
                ["你好，", "Hello, ", null, null],
                ["世界", "world", null, null]
            ],
            null,
            "en"
        ]);
        assert_eq!(parse_google_response(&ok), Ok("你好，世界".to_string()));
        assert_eq!(
            parse_google_response(&json!([[]])),
            Err(ProviderError::BadResponse)
        );
    }

    #[test]
    fn parse_mymemory_variants() {
        let ok_num = json!({"responseStatus": 200, "responseData": {"translatedText": "你好"}});
        let ok_str = json!({"responseStatus": "200", "responseData": {"translatedText": "世界"}});
        let quota = json!({"quotaFinished": true, "responseStatus": 200, "responseData": {"translatedText": ""}});
        let bad_status = json!({"responseStatus": 403, "responseData": {"translatedText": "x"}});
        assert_eq!(parse_mymemory_response(&ok_num), Ok("你好".to_string()));
        assert_eq!(parse_mymemory_response(&ok_str), Ok("世界".to_string()));
        assert_eq!(
            parse_mymemory_response(&quota),
            Err(ProviderError::RateLimited)
        );
        assert_eq!(
            parse_mymemory_response(&bad_status),
            Err(ProviderError::BadResponse)
        );
    }

    #[test]
    fn parse_deepl_normal() {
        let ok = json!({"translations":[{"detected_source_language":"EN","text":"你好"}]});
        assert_eq!(parse_deepl_response(&ok), Ok("你好".to_string()));
        assert_eq!(
            parse_deepl_response(&json!({"translations":[]})),
            Err(ProviderError::BadResponse)
        );
    }

    #[test]
    fn mymemory_rejects_over_500_bytes() {
        let long_text = "a".repeat(501);
        assert_eq!(
            mymemory_translate(&long_text, Lang::En, Lang::Zh, None, 1000),
            Err(ProviderError::TooLong)
        );
    }

    #[test]
    fn normalize_openai_endpoint_handles_base_and_full_urls() {
        assert_eq!(
            normalize_openai_endpoint(""),
            Ok(DEFAULT_OPENAI_URL.to_string())
        );
        assert_eq!(
            normalize_openai_endpoint("https://api.deepseek.com"),
            Ok("https://api.deepseek.com/v1/chat/completions".to_string())
        );
        assert_eq!(
            normalize_openai_endpoint("https://api.deepseek.com/v1"),
            Ok("https://api.deepseek.com/v1/chat/completions".to_string())
        );
        assert_eq!(
            normalize_openai_endpoint("https://dashscope.aliyuncs.com/compatible-mode/v1/"),
            Ok("https://dashscope.aliyuncs.com/compatible-mode/v1/chat/completions".to_string())
        );
        assert_eq!(
            normalize_openai_endpoint("http://127.0.0.1:11434/v1/chat/completions/"),
            Ok("http://127.0.0.1:11434/v1/chat/completions".to_string())
        );
        assert_eq!(
            normalize_openai_endpoint(
                "https://demo.openai.azure.com/openai/deployments/d1/chat/completions?api-version=2024-02-01"
            ),
            Ok(
                "https://demo.openai.azure.com/openai/deployments/d1/chat/completions?api-version=2024-02-01"
                    .to_string()
            )
        );
        assert_eq!(
            normalize_openai_endpoint("ftp://bad.example.com"),
            Err(ProviderError::BadResponse)
        );
        assert_eq!(
            normalize_openai_endpoint("http://remote.example.com/v1"),
            Err(ProviderError::BadResponse)
        );
        assert!(validate_endpoint_url("http://localhost:11434/v1").is_ok());
        assert!(validate_endpoint_url("https://api.deepl.com/v2/translate").is_ok());
        assert!(validate_endpoint_url("http://api.deepl.com/v2/translate").is_err());
    }

    #[test]
    fn scoped_runtime_config_isolates_threads() {
        let custom = TranslateSettings {
            deepl_url: "https://custom.deepl.test/v2/translate".to_string(),
            ..Default::default()
        };
        {
            let _guard = scope_runtime_config(&custom);
            assert_eq!(
                current_deepl_url(),
                "https://custom.deepl.test/v2/translate"
            );
            let other = std::thread::spawn(current_deepl_url).join().unwrap();
            assert_eq!(other, DEFAULT_DEEPL_URL);
        }
        assert_eq!(current_deepl_url(), DEFAULT_DEEPL_URL);
    }

    #[test]
    fn parse_openai_variants_and_think_tags() {
        let ok = json!({"choices":[{"message":{"role":"assistant","content":"  你好，世界  "}}]});
        assert_eq!(parse_openai_response(&ok), Ok("你好，世界".to_string()));

        let think = json!({"choices":[{"message":{"content":"<think>reasoning</think>\n你好"}}]});
        assert_eq!(parse_openai_response(&think), Ok("你好".to_string()));

        let parts = json!({"choices":[{"message":{"content":[{"type":"text","text":"早"},{"type":"text","text":"安"}]}}]});
        assert_eq!(parse_openai_response(&parts), Ok("早安".to_string()));

        assert_eq!(
            parse_openai_response(&json!({"choices":[]})),
            Err(ProviderError::BadResponse)
        );
    }

    #[test]
    fn openai_compat_round_trip_over_local_http() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").expect("bind localhost");
        let port = listener.local_addr().unwrap().port();
        let handle = std::thread::spawn(move || {
            for idx in 0..2 {
                let (mut stream, _) = listener.accept().unwrap();
                let mut raw = Vec::new();
                let mut chunk = [0u8; 1024];
                let mut header_end = None;
                let mut content_len = 0usize;
                loop {
                    let n = stream.read(&mut chunk).unwrap_or(0);
                    if n == 0 {
                        break;
                    }
                    raw.extend_from_slice(&chunk[..n]);
                    if header_end.is_none()
                        && let Some(pos) = raw.windows(4).position(|w| w == b"\r\n\r\n")
                    {
                        header_end = Some(pos + 4);
                        let headers = String::from_utf8_lossy(&raw[..pos]);
                        for line in headers.lines() {
                            if let Some((k, v)) = line.split_once(':')
                                && k.eq_ignore_ascii_case("content-length")
                            {
                                content_len = v.trim().parse().unwrap_or(0);
                            }
                        }
                    }
                    if let Some(end) = header_end
                        && raw.len() >= end + content_len
                    {
                        break;
                    }
                }
                let req = String::from_utf8_lossy(&raw).to_string();
                let (status, body) = if idx == 0 {
                    assert!(req.starts_with("POST /v1/chat/completions HTTP/1.1"));
                    assert!(
                        req.contains("Authorization: Bearer sk-local-test")
                            || req.contains("authorization: Bearer sk-local-test")
                    );
                    assert!(req.contains("\"model\":\"qwen-test\""));
                    assert!(req.contains("Hello"));
                    (
                        "200 OK",
                        r#"{"choices":[{"message":{"role":"assistant","content":"你好"}}]}"#,
                    )
                } else {
                    ("401 Unauthorized", r#"{"error":{"message":"bad key"}}"#)
                };
                let resp = format!(
                    "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
                let _ = stream.write_all(resp.as_bytes());
            }
        });

        let base = format!("http://127.0.0.1:{port}/v1");
        let ok = openai_translate_with(
            &base,
            "qwen-test",
            "Hello",
            Lang::En,
            Lang::Zh,
            Some("sk-local-test"),
            3000,
        );
        assert_eq!(ok, Ok("你好".to_string()));

        let unauth = openai_translate_with(
            &base,
            "qwen-test",
            "Hello",
            Lang::En,
            Lang::Zh,
            Some("bad-key"),
            3000,
        );
        assert_eq!(unauth, Err(ProviderError::Auth));
        handle.join().unwrap();
    }

    #[test]
    #[ignore = "calls live translation endpoints"]
    fn live_free_providers_smoke() {
        let defaults = TranslateSettings::default();
        for spec in providers().iter().filter(|p| !p.needs_key) {
            let res = test_provider(spec, &defaults);
            eprintln!("live {} -> {:?}", spec.id, res);
            let translated =
                (spec.translate)("Hello", Lang::En, Lang::Zh, None, PER_PROVIDER_TIMEOUT_MS);
            eprintln!("  Hello -> {:?}", translated);
        }
        let req = crate::plugins::text::translate::TranslateRequest {
            text: "Hello".to_string(),
            from: Lang::Auto,
            to: Lang::Auto,
        };
        let auto = crate::plugins::text::translate::translate(
            &req,
            &crate::store::TranslateSettings::default(),
        );
        eprintln!("auto translate -> {:?}", auto);
        assert!(auto.is_ok(), "auto translate failed: {auto:?}");
    }
}
