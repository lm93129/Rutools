//! 翻译工具：页面（`page`）与核心引擎，核心含语言检测、极简 provider 契约编排、结果校验与优先级排序。

pub mod http;
mod page;
pub mod providers;
pub mod secret;

pub use page::page;

use std::time::{Duration, Instant};

use crate::store::TranslateSettings;

pub use providers::{ProviderSpec, providers};

/// 单次翻译总超时预算（毫秒）。
pub const TOTAL_TIMEOUT_MS: u64 = 15_000;
/// 单个翻译源超时上限（毫秒）。
pub const PER_PROVIDER_TIMEOUT_MS: u64 = 5_000;
/// 单次翻译输入字符上限。
pub const MAX_INPUT_CHARS: usize = 5_000;
/// DeepL 免费版默认接口地址。
pub const DEFAULT_DEEPL_URL: &str = "https://api-free.deepl.com/v2/translate";
/// OpenAI 兼容 LLM 默认接口地址。
pub const DEFAULT_OPENAI_URL: &str = "https://api.openai.com/v1/chat/completions";
/// OpenAI 兼容 LLM 默认模型名称。
pub const DEFAULT_OPENAI_MODEL: &str = "gpt-4o-mini";

/// 业务语言枚举；`Auto` 仅存在于 UI 与编排器，不会传给 provider。
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Lang {
    Auto,
    Zh,
    En,
    Ja,
    Ko,
}

impl Lang {
    pub const ALL: [Lang; 5] = [Lang::Auto, Lang::Zh, Lang::En, Lang::Ja, Lang::Ko];

    pub fn label(self) -> &'static str {
        match self {
            Lang::Auto => "自动",
            Lang::Zh => "中文",
            Lang::En => "English",
            Lang::Ja => "日本語",
            Lang::Ko => "한국어",
        }
    }
}

#[derive(Clone, Debug)]
pub struct TranslateRequest {
    pub text: String,
    pub from: Lang,
    pub to: Lang,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TranslateSuccess {
    pub text: String,
    pub provider_id: &'static str,
    pub provider_name: &'static str,
    pub elapsed_ms: u64,
    pub detected: Lang,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AttemptFailure {
    pub provider_id: &'static str,
    pub message: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TranslateError {
    EmptyInput,
    NoTranslatableText,
    TooLong { max: usize },
    SameLanguage,
    NoProvider,
    AllFailed(Vec<AttemptFailure>),
}

impl TranslateError {
    /// 转为面向用户的中文错误文案；不包含任何 API key 或用户原文。
    pub fn display_zh(&self) -> String {
        match self {
            TranslateError::EmptyInput => "请输入要翻译的文本".to_string(),
            TranslateError::NoTranslatableText => "没有可翻译的文字".to_string(),
            TranslateError::TooLong { max } => format!("最多 {max} 字符，请分段翻译"),
            TranslateError::SameLanguage => "源语言与目标语言相同，请切换目标语言".to_string(),
            TranslateError::NoProvider => {
                "没有可用的翻译源。请到 设置 → 工具与存储 → 翻译 中启用，或填写 API Key。"
                    .to_string()
            }
            TranslateError::AllFailed(attempts) => {
                let parts: Vec<String> = attempts
                    .iter()
                    .map(|a| format!("{} {}", provider_display_name(a.provider_id), a.message))
                    .collect();
                format!("翻译失败：{}", parts.join("；"))
            }
        }
    }
}

/// 根据 provider id 返回显示名；未在注册表中找到时退回原 id。
pub fn provider_display_name(id: &str) -> &str {
    providers()
        .iter()
        .find(|p| p.id == id)
        .map(|p| p.name)
        .unwrap_or(id)
}

/// 轻量语种检测：平假名/片假名 > 谚文 > 汉字 > 拉丁字母。
pub fn detect_lang(text: &str) -> Option<Lang> {
    let mut has_hangul = false;
    let mut has_han = false;
    let mut has_latin = false;
    for c in text.chars() {
        let code = c as u32;
        if (0x3040..=0x30FF).contains(&code)
            || (0x31F0..=0x31FF).contains(&code)
            || (0xFF66..=0xFF9F).contains(&code)
        {
            return Some(Lang::Ja);
        }
        if (0xAC00..=0xD7AF).contains(&code)
            || (0x1100..=0x11FF).contains(&code)
            || (0x3130..=0x318F).contains(&code)
        {
            has_hangul = true;
        } else if (0x4E00..=0x9FFF).contains(&code)
            || (0x3400..=0x4DBF).contains(&code)
            || (0xF900..=0xFAFF).contains(&code)
        {
            has_han = true;
        } else if c.is_ascii_alphabetic() || (0x00C0..=0x024F).contains(&code) {
            has_latin = true;
        }
    }
    if has_hangul {
        Some(Lang::Ko)
    } else if has_han {
        Some(Lang::Zh)
    } else if has_latin {
        Some(Lang::En)
    } else {
        None
    }
}

/// 解析目标语言：`Auto` 时中文→英文，其余→中文。
pub fn resolve_target(from: Lang, to: Lang) -> Lang {
    if to != Lang::Auto {
        to
    } else if from == Lang::Zh {
        Lang::En
    } else {
        Lang::Zh
    }
}

/// 归一化比较串：只保留字母和数字并转小写，用于原文回显判定。
pub fn comparable(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// 读取某翻译源的有效优先级（覆盖值优先，否则默认优先级）。
pub fn effective_priority(spec: &ProviderSpec, settings: &TranslateSettings) -> i32 {
    settings
        .priorities
        .iter()
        .rev()
        .find(|(id, _)| id == spec.id)
        .map(|(_, prio)| *prio)
        .unwrap_or(spec.default_priority)
}

/// 返回全部翻译源及其有效优先级（降序，并列保持注册表顺序），供设置页展示。
pub fn ordered_all_providers<'a>(
    all: &'a [ProviderSpec],
    settings: &TranslateSettings,
) -> Vec<(&'a ProviderSpec, i32)> {
    let mut list: Vec<(&'a ProviderSpec, i32)> = all
        .iter()
        .map(|spec| (spec, effective_priority(spec, settings)))
        .collect();
    // sort_by_key 是稳定排序，并列时保持注册表顺序。
    list.sort_by_key(|a| std::cmp::Reverse(a.1));
    list
}

/// 返回当前真正参与自动选源的翻译源（已启用、所需 key 已配置，按优先级降序）。
pub fn ordered_providers<'a>(
    all: &'a [ProviderSpec],
    settings: &TranslateSettings,
    has_key: impl Fn(&str) -> bool,
) -> Vec<&'a ProviderSpec> {
    let mut list: Vec<(&'a ProviderSpec, i32)> = all
        .iter()
        .filter(|spec| !settings.disabled.iter().any(|id| id == spec.id))
        .filter(|spec| !spec.needs_key || has_key(spec.id))
        .map(|spec| (spec, effective_priority(spec, settings)))
        .collect();
    list.sort_by_key(|a| std::cmp::Reverse(a.1));
    list.into_iter().map(|(spec, _)| spec).collect()
}

/// 生成首次使用提示文案。
pub fn first_use_notice(settings: &TranslateSettings) -> String {
    let active = ordered_providers(providers(), settings, secret::has_key);
    if active.is_empty() {
        return "翻译会把文本发送到第三方翻译源。当前没有已启用的翻译源。".to_string();
    }
    let names: Vec<&str> = active.iter().map(|p| p.name).collect();
    format!(
        "翻译会把文本发送到第三方翻译源。当前按优先级：{}。",
        names.join(" → ")
    )
}

/// 校验输入并解析具体源/目标语言（UI 与核心编排共用，避免重复校验逻辑）。
pub fn validate_request(request: &TranslateRequest) -> Result<(&str, Lang, Lang), TranslateError> {
    let trimmed = request.text.trim();
    if trimmed.is_empty() {
        return Err(TranslateError::EmptyInput);
    }
    if !trimmed.chars().any(char::is_alphabetic) {
        return Err(TranslateError::NoTranslatableText);
    }
    if trimmed.chars().count() > MAX_INPUT_CHARS {
        return Err(TranslateError::TooLong {
            max: MAX_INPUT_CHARS,
        });
    }
    let from = if request.from == Lang::Auto {
        detect_lang(trimmed).ok_or(TranslateError::NoTranslatableText)?
    } else {
        request.from
    };
    let to = resolve_target(from, request.to);
    if from == to {
        return Err(TranslateError::SameLanguage);
    }
    Ok((trimmed, from, to))
}

/// 生产入口：使用全局静态注册表与 DPAPI 密钥存储执行翻译。
pub fn translate(
    request: &TranslateRequest,
    settings: &TranslateSettings,
) -> Result<TranslateSuccess, TranslateError> {
    let _guard = providers::scope_runtime_config(settings);
    translate_with_providers(
        request,
        providers(),
        settings,
        TOTAL_TIMEOUT_MS,
        PER_PROVIDER_TIMEOUT_MS,
        secret::load_key,
    )
}

/// 可注入测试的编排入口。
pub fn translate_with_providers(
    request: &TranslateRequest,
    all: &[ProviderSpec],
    settings: &TranslateSettings,
    total_timeout_ms: u64,
    per_provider_timeout_ms: u64,
    load_key: impl Fn(&str) -> Option<String>,
) -> Result<TranslateSuccess, TranslateError> {
    let (trimmed, from, to) = validate_request(request)?;

    // 预加载需 key 源的密钥，既避免重复 DPAPI 解密，也确保无 key/解密失败时不参与调度。
    let mut candidates: Vec<(&ProviderSpec, i32, Option<String>)> = Vec::new();
    for spec in all {
        if settings.disabled.iter().any(|id| id == spec.id) {
            continue;
        }
        let key = if spec.needs_key {
            match load_key(spec.id).filter(|k| !k.trim().is_empty()) {
                Some(k) => Some(k),
                None => continue,
            }
        } else {
            None
        };
        candidates.push((spec, effective_priority(spec, settings), key));
    }
    candidates.sort_by_key(|a| std::cmp::Reverse(a.1));

    if candidates.is_empty() {
        return Err(TranslateError::NoProvider);
    }

    let source_comparable = comparable(trimmed);
    let deadline = Instant::now() + Duration::from_millis(total_timeout_ms);
    let mut attempts: Vec<AttemptFailure> = Vec::new();

    for (spec, _, key) in candidates {
        let remaining = deadline.saturating_duration_since(Instant::now());
        if remaining.is_zero() {
            if attempts.is_empty() {
                attempts.push(AttemptFailure {
                    provider_id: spec.id,
                    message: "超时".to_string(),
                });
            }
            break;
        }
        let budget_ms = (remaining.as_millis() as u64)
            .min(per_provider_timeout_ms)
            .max(1);
        let started = Instant::now();
        match (spec.translate)(trimmed, from, to, key.as_deref(), budget_ms) {
            Ok(raw) => {
                let out = raw.trim();
                if out.is_empty() {
                    attempts.push(AttemptFailure {
                        provider_id: spec.id,
                        message: "响应格式异常".to_string(),
                    });
                    continue;
                }
                if comparable(out) == source_comparable {
                    attempts.push(AttemptFailure {
                        provider_id: spec.id,
                        message: "返回了原文".to_string(),
                    });
                    continue;
                }
                return Ok(TranslateSuccess {
                    text: out.to_string(),
                    provider_id: spec.id,
                    provider_name: spec.name,
                    elapsed_ms: started.elapsed().as_millis() as u64,
                    detected: from,
                });
            }
            Err(err) => {
                attempts.push(AttemptFailure {
                    provider_id: spec.id,
                    message: err.message().to_string(),
                });
            }
        }
    }

    Err(TranslateError::AllFailed(attempts))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plugins::text::translate::providers::ProviderError;
    use std::cell::Cell;

    thread_local! {
        static CALL_COUNT: Cell<usize> = const { Cell::new(0) };
    }

    fn bump_calls() {
        CALL_COUNT.with(|c| c.set(c.get() + 1));
    }

    fn reset_calls() {
        CALL_COUNT.with(|c| c.set(0));
    }

    fn get_calls() -> usize {
        CALL_COUNT.with(Cell::get)
    }

    fn ok_zh(
        _text: &str,
        from: Lang,
        to: Lang,
        _key: Option<&str>,
        _ms: u64,
    ) -> Result<String, ProviderError> {
        assert_ne!(from, Lang::Auto);
        assert_ne!(to, Lang::Auto);
        bump_calls();
        Ok("你好".to_string())
    }

    fn err_timeout(
        _: &str,
        _: Lang,
        _: Lang,
        _: Option<&str>,
        _: u64,
    ) -> Result<String, ProviderError> {
        bump_calls();
        Err(ProviderError::Timeout)
    }

    fn err_429(
        _: &str,
        _: Lang,
        _: Lang,
        _: Option<&str>,
        _: u64,
    ) -> Result<String, ProviderError> {
        bump_calls();
        Err(ProviderError::RateLimited)
    }

    fn echo_source(
        text: &str,
        _: Lang,
        _: Lang,
        _: Option<&str>,
        _: u64,
    ) -> Result<String, ProviderError> {
        bump_calls();
        Ok(format!("{text}!"))
    }

    fn empty_ok(
        _: &str,
        _: Lang,
        _: Lang,
        _: Option<&str>,
        _: u64,
    ) -> Result<String, ProviderError> {
        bump_calls();
        Ok("   ".to_string())
    }

    fn slow_fail(
        _: &str,
        _: Lang,
        _: Lang,
        _: Option<&str>,
        _: u64,
    ) -> Result<String, ProviderError> {
        bump_calls();
        std::thread::sleep(Duration::from_millis(60));
        Err(ProviderError::Timeout)
    }

    #[test]
    fn detect_lang_priority_and_symbols() {
        assert_eq!(detect_lang("Hello world"), Some(Lang::En));
        assert_eq!(detect_lang("你好世界"), Some(Lang::Zh));
        assert_eq!(detect_lang("こんにちは世界"), Some(Lang::Ja));
        assert_eq!(detect_lang("안녕하세요"), Some(Lang::Ko));
        assert_eq!(detect_lang("123 !?"), None);
        // 混排优先级：kana > hangul > han > latin
        assert_eq!(detect_lang("Hello 你好 안녕 あ"), Some(Lang::Ja));
        assert_eq!(detect_lang("Hello 你好 안녕"), Some(Lang::Ko));
        assert_eq!(detect_lang("Hello 你好"), Some(Lang::Zh));
    }

    #[test]
    fn resolve_target_auto_and_explicit() {
        assert_eq!(resolve_target(Lang::Zh, Lang::Auto), Lang::En);
        assert_eq!(resolve_target(Lang::En, Lang::Auto), Lang::Zh);
        assert_eq!(resolve_target(Lang::Ja, Lang::Auto), Lang::Zh);
        assert_eq!(resolve_target(Lang::Ko, Lang::Auto), Lang::Zh);
        assert_eq!(resolve_target(Lang::Zh, Lang::Ja), Lang::Ja);
        assert_eq!(resolve_target(Lang::En, Lang::En), Lang::En);
    }

    #[test]
    fn comparable_strips_punctuation_and_lowercases() {
        assert_eq!(comparable("Hello!"), comparable("hello"));
        assert_ne!(comparable("你好"), comparable("你好，世界"));
    }

    #[test]
    fn validation_errors_short_circuit() {
        let specs = [ProviderSpec {
            id: "fake",
            name: "假源",
            needs_key: false,
            default_priority: 100,
            translate: ok_zh,
        }];
        let settings = TranslateSettings::default();
        let req = |text: &str, from, to| TranslateRequest {
            text: text.to_string(),
            from,
            to,
        };
        assert_eq!(
            translate_with_providers(
                &req("   ", Lang::Auto, Lang::Auto),
                &specs,
                &settings,
                5000,
                1000,
                |_| None
            ),
            Err(TranslateError::EmptyInput)
        );
        assert_eq!(
            translate_with_providers(
                &req("1234 !?", Lang::Auto, Lang::Auto),
                &specs,
                &settings,
                5000,
                1000,
                |_| None
            ),
            Err(TranslateError::NoTranslatableText)
        );
        let too_long = "a".repeat(MAX_INPUT_CHARS + 1);
        assert_eq!(
            translate_with_providers(
                &req(&too_long, Lang::Auto, Lang::Auto),
                &specs,
                &settings,
                5000,
                1000,
                |_| None
            ),
            Err(TranslateError::TooLong {
                max: MAX_INPUT_CHARS
            })
        );
        assert_eq!(
            translate_with_providers(
                &req("Hello", Lang::En, Lang::En),
                &specs,
                &settings,
                5000,
                1000,
                |_| None
            ),
            Err(TranslateError::SameLanguage)
        );
    }

    #[test]
    fn ordering_respects_priority_disabled_key_and_ties() {
        let specs = [
            ProviderSpec {
                id: "a",
                name: "A",
                needs_key: false,
                default_priority: 100,
                translate: ok_zh,
            },
            ProviderSpec {
                id: "b",
                name: "B",
                needs_key: false,
                default_priority: 90,
                translate: ok_zh,
            },
            ProviderSpec {
                id: "c",
                name: "C",
                needs_key: false,
                default_priority: 90,
                translate: ok_zh,
            },
            ProviderSpec {
                id: "d",
                name: "D",
                needs_key: true,
                default_priority: 110,
                translate: ok_zh,
            },
        ];
        let settings = TranslateSettings::default();
        let ids: Vec<&str> = ordered_providers(&specs, &settings, |_| false)
            .into_iter()
            .map(|p| p.id)
            .collect();
        assert_eq!(ids, vec!["a", "b", "c"]);

        let mut overridden = TranslateSettings::default();
        overridden.priorities.push(("c".to_string(), 105));
        overridden.disabled.push("a".to_string());
        let ids2: Vec<&str> = ordered_providers(&specs, &overridden, |id| id == "d")
            .into_iter()
            .map(|p| p.id)
            .collect();
        assert_eq!(ids2, vec!["d", "c", "b"]);
    }

    #[test]
    fn fallback_stops_on_first_success_and_rejects_echo_and_empty() {
        reset_calls();
        let specs = [
            ProviderSpec {
                id: "echo",
                name: "回显源",
                needs_key: false,
                default_priority: 120,
                translate: echo_source,
            },
            ProviderSpec {
                id: "empty",
                name: "空响应源",
                needs_key: false,
                default_priority: 110,
                translate: empty_ok,
            },
            ProviderSpec {
                id: "ok",
                name: "正常源",
                needs_key: false,
                default_priority: 100,
                translate: ok_zh,
            },
            ProviderSpec {
                id: "never",
                name: "不该调用",
                needs_key: false,
                default_priority: 90,
                translate: err_429,
            },
        ];
        let settings = TranslateSettings::default();
        let req = TranslateRequest {
            text: "Hello".to_string(),
            from: Lang::Auto,
            to: Lang::Auto,
        };
        let res = translate_with_providers(&req, &specs, &settings, 5000, 1000, |_| None).unwrap();
        assert_eq!(res.provider_id, "ok");
        assert_eq!(res.text, "你好");
        assert_eq!(res.detected, Lang::En);
        assert_eq!(get_calls(), 3);
    }

    #[test]
    fn all_failed_aggregates_and_deadline_stops_remaining() {
        let specs = [
            ProviderSpec {
                id: "edge-web",
                name: "微软 Edge 网页",
                needs_key: false,
                default_priority: 100,
                translate: err_timeout,
            },
            ProviderSpec {
                id: "google-web",
                name: "Google 网页",
                needs_key: false,
                default_priority: 90,
                translate: err_429,
            },
        ];
        let settings = TranslateSettings::default();
        let req = TranslateRequest {
            text: "Hello".to_string(),
            from: Lang::Auto,
            to: Lang::Auto,
        };
        let err =
            translate_with_providers(&req, &specs, &settings, 5000, 1000, |_| None).unwrap_err();
        let msg = err.display_zh();
        assert_eq!(msg, "翻译失败：微软 Edge 网页 超时；Google 网页 429");

        // 总预算耗尽后不再调用后面的 provider
        reset_calls();
        let timed = [
            ProviderSpec {
                id: "s1",
                name: "慢源",
                needs_key: false,
                default_priority: 100,
                translate: slow_fail,
            },
            ProviderSpec {
                id: "s2",
                name: "后续源",
                needs_key: false,
                default_priority: 90,
                translate: ok_zh,
            },
        ];
        let res = translate_with_providers(&req, &timed, &settings, 30, 100, |_| None);
        assert!(matches!(res, Err(TranslateError::AllFailed(_))));
        assert_eq!(get_calls(), 1);
    }
}
