//! HTTP plumbing shared by the provider adapters.
//!
//! The adapters never own a client. They take a [`Transport`], which keeps two
//! things true at once:
//!
//! * the shipped app can run the real network stack (WinHTTP lives in
//!   `oly-platform-win`, where `unsafe` is already confined), and
//! * the parity tests replay the recorded byte streams from
//!   `native/tests/fixtures/http/recorded.json` through the **same** request
//!   shapes the live code sends, so a changed header, URL or body fails a test.
//!
//! Timeout and status semantics are the reference's: a request that exceeds its
//! budget is reported as `请求超时` (not as a generic transport failure), and a
//! non-2xx response is `HTTP {status}` so the LRCLIB retry can recognise `5xx`.

use serde_json::Value;

pub use oly_contracts::net::{DEFAULT_UA, HttpError, HttpRequest, HttpResponse, Transport};

/// Request JSON. `headers` are merged under the default UA.
pub fn get_json(
    transport: &dyn Transport,
    url: &str,
    headers: &[(&str, &str)],
    timeout_ms: u64,
) -> Result<Value, HttpError> {
    let text = exchange(transport, HttpRequest::get(url, timeout_ms), headers)?;
    parse_json(&text)
}

/// Request a POST with a JSON body and parse the JSON reply.
pub fn post_json(
    transport: &dyn Transport,
    url: &str,
    body: &str,
    headers: &[(&str, &str)],
    timeout_ms: u64,
) -> Result<Value, HttpError> {
    let request = HttpRequest::post(url, body.as_bytes().to_vec(), timeout_ms)
        .header("Content-Type", "application/json");
    let text = exchange(transport, request, headers)?;
    parse_json(&text)
}

/// Request a POST with an `application/x-www-form-urlencoded` body.
pub fn post_form(
    transport: &dyn Transport,
    url: &str,
    body: &str,
    headers: &[(&str, &str)],
    timeout_ms: u64,
) -> Result<String, HttpError> {
    let request = HttpRequest::post(url, body.as_bytes().to_vec(), timeout_ms)
        .header("Content-Type", "application/x-www-form-urlencoded");
    exchange(transport, request, headers)
}

/// Request plain text (an XML document, a lyric body, a TTML file).
pub fn get_text(
    transport: &dyn Transport,
    url: &str,
    headers: &[(&str, &str)],
    timeout_ms: u64,
) -> Result<String, HttpError> {
    exchange(transport, HttpRequest::get(url, timeout_ms), headers)
}

/// Send one already-built request and return the body text of a 2xx reply.
///
/// This is the lowest-level entry point: adapters that need a method, headers
/// and timeout the helpers do not cover (an AI `POST` with a bearer token, a
/// form POST) build the [`HttpRequest`] themselves and call this.
pub fn exchange_text(
    transport: &dyn Transport,
    request: HttpRequest,
) -> Result<String, HttpError> {
    exchange(transport, request, &[])
}

fn exchange(
    transport: &dyn Transport,
    mut request: HttpRequest,
    headers: &[(&str, &str)],
) -> Result<String, HttpError> {
    // The caller's headers win over the UA only when it sets one explicitly;
    // otherwise the browser UA is prepended exactly like the reference.
    if !request.has_header("User-Agent") {
        request
            .headers
            .insert(0, ("User-Agent".to_string(), DEFAULT_UA.to_string()));
    }
    for (name, value) in headers {
        if !request.has_header(name) {
            request.headers.push(((*name).to_string(), (*value).to_string()));
        }
    }
    let response = transport.send(&request)?;
    if !(200..300).contains(&response.status) {
        return Err(HttpError::Status(response.status));
    }
    Ok(response.text())
}

fn parse_json(text: &str) -> Result<Value, HttpError> {
    serde_json::from_str(text).map_err(|_| HttpError::Json("响应内容不是合法 JSON".to_string()))
}

/// Percent-encode one query value the way `encodeURIComponent` does for the
/// characters these URLs carry.
pub fn encode_component(value: &str) -> String {
    let mut out = String::with_capacity(value.len());
    for byte in value.as_bytes() {
        match byte {
            b'A'..=b'Z'
            | b'a'..=b'z'
            | b'0'..=b'9'
            | b'-'
            | b'_'
            | b'.'
            | b'!'
            | b'~'
            | b'*'
            | b'\''
            | b'('
            | b')' => out.push(*byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encoding_matches_encode_uri_component_for_the_used_alphabet() {
        assert_eq!(encode_component("稻香 周杰伦"), "%E7%A8%BB%E9%A6%99%20%E5%91%A8%E6%9D%B0%E4%BC%A6");
        assert_eq!(encode_component("a-b_c.d~e"), "a-b_c.d~e");
        assert_eq!(encode_component("a/b&c"), "a%2Fb%26c");
    }

    #[test]
    fn server_errors_are_the_retry_signal() {
        assert!(HttpError::Status(503).is_server_error());
        assert!(!HttpError::Status(404).is_server_error());
        assert_eq!(HttpError::Timeout.to_string(), "请求超时");
    }
}
