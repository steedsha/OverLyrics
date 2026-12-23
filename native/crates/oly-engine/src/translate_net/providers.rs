//! Free machine-translation HTTP providers (MyMemory, Youdao aidemo, LibreTranslate).

use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Value, json};

use crate::net::{self, Transport};

static MM_JUNK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)MYMEMORY WARNING|INVALID SOURCE LANGUAGE|INVALID LANGUAGE PAIR|QUERY LENGTH LIMIT|IS AN INVALID",
    )
    .expect("mymemory junk regex")
});

/// Project language code → LibreTranslate code.
pub fn libre_target(target: &str) -> String {
    let t = target.trim();
    if t.is_empty() {
        return "zh".to_string();
    }
    match t {
        "zh-CHS" | "zh-CN" | "zh" => "zh".to_string(),
        "zh-CHT" | "zh-TW" | "zh-HK" => "zh-Hant".to_string(),
        other => other.to_string(),
    }
}

/// Request body for a LibreTranslate instance.
pub fn libre_body(text: &str, target: &str) -> Value {
    json!({
        "q": text,
        "source": "auto",
        "target": libre_target(target),
        "format": "text",
    })
}

/// Only `http(s)` is accepted: this value comes from the config file and is
/// spliced into a request URL, so `file:` or `javascript:` must never pass.
pub fn libre_url_ok(url: &str) -> bool {
    let raw = url.trim();
    if raw.is_empty() {
        return false;
    }
    let lower = raw.to_lowercase();
    (lower.starts_with("http://") && raw.len() > 7) || (lower.starts_with("https://") && raw.len() > 8)
}

/// `url` without trailing slashes plus `/translate`.
pub fn libre_endpoint(url: &str) -> String {
    format!("{}/translate", url.trim().trim_end_matches('/'))
}

pub(super) fn fetch_json(
    transport: &dyn Transport,
    request: net::HttpRequest,
) -> Result<Value, crate::net::HttpError> {
    let text = net::exchange_text(transport, request)?;
    serde_json::from_str(&text)
        .map_err(|_| crate::net::HttpError::Json("响应内容不是合法 JSON".to_string()))
}

/// Engine 1: MyMemory. `source` must be known and the payload must fit.
pub fn mymemory(
    transport: &dyn Transport,
    text: &str,
    target: &str,
    source: &str,
    timeout_ms: u64,
) -> Result<String, crate::net::HttpError> {
    if text.len() > 500 {
        return Err(crate::net::HttpError::Transport(
            "需要自动识别源语言或文本超出字节限制".to_string(),
        ));
    }
    let to = if target.starts_with("zh") { "zh-CN" } else { target };
    let langpair = format!("{source}|{to}");
    let url = format!(
        "https://api.mymemory.translated.net/get?q={}&langpair={}",
        net::encode_component(text),
        net::encode_component(&langpair)
    );
    let reply = fetch_json(transport, net::HttpRequest::get(url, timeout_ms))?;
    if let Some(status) = reply.get("responseStatus").and_then(Value::as_f64) {
        if status as i64 != 200 {
            let detail = reply
                .get("responseDetails")
                .and_then(Value::as_str)
                .unwrap_or("服务状态异常");
            return Err(crate::net::HttpError::Transport(detail.to_string()));
        }
    }
    let out = reply
        .pointer("/responseData/translatedText")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if out.is_empty() {
        return Err(crate::net::HttpError::Transport("返回内容为空".to_string()));
    }
    if MM_JUNK.is_match(out) {
        return Err(crate::net::HttpError::Transport("配额受限或请求被拒绝".to_string()));
    }
    Ok(out.to_string())
}

/// Engine 2: Youdao's demo endpoint.
pub fn youdao(
    transport: &dyn Transport,
    text: &str,
    target: &str,
    timeout_ms: u64,
) -> Result<String, crate::net::HttpError> {
    let url = format!(
        "https://aidemo.youdao.com/trans?q={}&from=auto&to={}",
        net::encode_component(text),
        net::encode_component(target)
    );
    let reply = fetch_json(transport, net::HttpRequest::get(url, timeout_ms))?;
    if let Some(code) = reply.get("errorCode").and_then(Value::as_f64) {
        if code as i64 != 0 {
            let reason = if code as i64 == 102 {
                "不支持此语言（102）".to_string()
            } else {
                format!("errorCode {code}")
            };
            let message = reply
                .get("msg")
                .and_then(Value::as_str)
                .unwrap_or(&reason)
                .to_string();
            return Err(crate::net::HttpError::Transport(message));
        }
    }
    let out = match reply.get("translation") {
        Some(Value::Array(parts)) => parts
            .iter()
            .filter_map(Value::as_str)
            .collect::<Vec<_>>()
            .join("\n"),
        Some(Value::String(text)) => text.clone(),
        _ => String::new(),
    };
    if out.trim().is_empty() {
        return Err(crate::net::HttpError::Transport("返回内容为空".to_string()));
    }
    Ok(out)
}

/// Engine 3: a self-hosted LibreTranslate instance.
pub fn libre(
    transport: &dyn Transport,
    text: &str,
    target: &str,
    url: &str,
    timeout_ms: u64,
) -> Result<String, crate::net::HttpError> {
    let body = serde_json::to_string(&libre_body(text, target)).expect("libre body encodes");
    let request = net::HttpRequest::post(libre_endpoint(url), body.into_bytes(), timeout_ms)
        .header("content-type", "application/json");
    let reply = fetch_json(transport, request)?;
    let out = reply
        .get("translatedText")
        .and_then(Value::as_str)
        .unwrap_or_default();
    if out.is_empty() {
        return Err(crate::net::HttpError::Transport("返回内容为空".to_string()));
    }
    Ok(out.to_string())
}
