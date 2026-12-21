//! 阻塞 HTTP 小封装：仅提供 GET JSON 与 POST JSON，响应体上限 1 MiB。
//!
//! 所有请求都只能在后台线程调用；错误信息不包含完整 URL、用户正文或 API key。

use std::io::ErrorKind;
use std::sync::LazyLock;
use std::time::Duration;

use serde_json::Value;
use ureq::Agent;
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};

use crate::plugins::text::translate::providers::ProviderError;

const MAX_BODY_BYTES: u64 = 1024 * 1024;

static AGENT: LazyLock<Agent> = LazyLock::new(|| {
    let tls = TlsConfig::builder()
        .provider(TlsProvider::NativeTls)
        .root_certs(RootCerts::PlatformVerifier)
        .build();
    Agent::config_builder()
        .http_status_as_error(false)
        .max_redirects(5)
        .tls_config(tls)
        .build()
        .into()
});

pub fn get_json(
    url: &str,
    timeout_ms: u64,
    headers: &[(&str, &str)],
) -> Result<Value, ProviderError> {
    let timeout = Duration::from_millis(timeout_ms.max(1));
    let mut req = AGENT
        .get(url)
        .config()
        .timeout_global(Some(timeout))
        .build();
    for (name, value) in headers {
        req = req.header(*name, *value);
    }
    let response = req.call().map_err(map_ureq_error)?;
    read_json_response(response)
}

pub fn post_json(
    url: &str,
    timeout_ms: u64,
    headers: &[(&str, &str)],
    body: &Value,
) -> Result<Value, ProviderError> {
    let payload = serde_json::to_vec(body).map_err(|_| ProviderError::BadResponse)?;
    let timeout = Duration::from_millis(timeout_ms.max(1));
    let mut req = AGENT
        .post(url)
        .header("Content-Type", "application/json")
        .config()
        .timeout_global(Some(timeout))
        .build();
    for (name, value) in headers {
        req = req.header(*name, *value);
    }
    let response = req.send(payload.as_slice()).map_err(map_ureq_error)?;
    read_json_response(response)
}

pub fn post_form(
    url: &str,
    timeout_ms: u64,
    headers: &[(&str, &str)],
    form: &[(&str, &str)],
) -> Result<Value, ProviderError> {
    let mut serializer = url::form_urlencoded::Serializer::new(String::new());
    for (key, value) in form {
        serializer.append_pair(key, value);
    }
    let payload = serializer.finish();
    let timeout = Duration::from_millis(timeout_ms.max(1));
    let mut req = AGENT
        .post(url)
        .header(
            "Content-Type",
            "application/x-www-form-urlencoded; charset=utf-8",
        )
        .config()
        .timeout_global(Some(timeout))
        .build();
    for (name, value) in headers {
        req = req.header(*name, *value);
    }
    let response = req.send(payload.as_bytes()).map_err(map_ureq_error)?;
    read_json_response(response)
}

fn read_json_response(
    mut response: ureq::http::Response<ureq::Body>,
) -> Result<Value, ProviderError> {
    let status = response.status().as_u16();
    match status {
        200..=299 => {}
        401 | 403 => return Err(ProviderError::Auth),
        429 => return Err(ProviderError::RateLimited),
        code => return Err(ProviderError::Http(code)),
    }
    let text = response
        .body_mut()
        .with_config()
        .limit(MAX_BODY_BYTES)
        .read_to_string()
        .map_err(map_body_error)?;
    serde_json::from_str(&text).map_err(|_| ProviderError::BadResponse)
}

fn map_ureq_error(err: ureq::Error) -> ProviderError {
    match err {
        ureq::Error::Timeout(_) => ProviderError::Timeout,
        ureq::Error::Io(io_err)
            if matches!(io_err.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) =>
        {
            ProviderError::Timeout
        }
        _ => ProviderError::Network,
    }
}

fn map_body_error(err: ureq::Error) -> ProviderError {
    match err {
        ureq::Error::Timeout(_) => ProviderError::Timeout,
        ureq::Error::Io(io_err)
            if matches!(io_err.kind(), ErrorKind::TimedOut | ErrorKind::WouldBlock) =>
        {
            ProviderError::Timeout
        }
        _ => ProviderError::BadResponse,
    }
}
