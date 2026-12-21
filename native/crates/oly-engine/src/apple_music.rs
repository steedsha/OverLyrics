//! Apple Music lyrics provider (`amp-api.music.apple.com`) and shared auth state.
//!
//! Requires a user-provided `Media-User-Token` (obtained via Apple Music web
//! login with an active subscription). When unauthenticated or expired, search
//! returns an empty list immediately with zero network overhead.

use std::sync::{LazyLock, Mutex, RwLock};
use std::time::{Duration, Instant};

use regex::Regex;
use serde_json::{Value, json};

use crate::net::{self, HttpError, HttpRequest, Transport};
use crate::providers::{LyricsSource, ProviderError, ProviderResult, SearchOptions, Supports};
use crate::types::{Candidate, Track};

const APPLE_WEB_ORIGIN: &str = "https://music.apple.com";
const APPLE_WEB_REFERER: &str = "https://music.apple.com/";
const APPLE_UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36";
const DEV_TOKEN_TTL: Duration = Duration::from_secs(12 * 60 * 60);
const RATE_LIMIT_COOLDOWN: Duration = Duration::from_secs(60);

static SCRIPT_SRC_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)src="((?:https://music\.apple\.com)?/assets/index[~-][^"]+\.js)""#)
        .expect("apple script src regex")
});
static DEV_JWT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"eyJ(?:hbGciOiJFUzI1NiI|0eXAiOiJKV1QiLCJhbGciOiJFUzI1NiI)[A-Za-z0-9_-]*\.[A-Za-z0-9_-]{20,}\.[A-Za-z0-9_-]{20,}",
    )
    .expect("apple dev jwt regex")
});

/// Runtime Apple Music authentication state synced from platform DPAPI storage.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AppleMusicAuth {
    pub media_user_token: String,
    pub storefront: String,
    pub expired: bool,
}

static AUTH_STATE: RwLock<Option<AppleMusicAuth>> = RwLock::new(None);
static DEV_TOKEN_CACHE: Mutex<Option<(String, Instant)>> = Mutex::new(None);
static COOLDOWN_UNTIL: Mutex<Option<Instant>> = Mutex::new(None);

/// Normalizes a `Media-User-Token` copied from cookies or DevTools (strips
/// surrounding whitespace/quotes and decodes URL-encoded base64 characters).
pub fn normalize_media_user_token(raw: &str) -> String {
    let mut trimmed = raw.trim().trim_matches('"').trim_matches('\'').trim();
    if let Some((k, v)) = trimmed.split_once('=') {
        if k.trim().eq_ignore_ascii_case("media-user-token") {
            trimmed = v.trim().trim_matches('"').trim_matches('\'').trim();
        }
    }
    if !trimmed.contains('%') {
        return trimmed.to_string();
    }
    trimmed
        .replace("%2B", "+")
        .replace("%2b", "+")
        .replace("%2F", "/")
        .replace("%2f", "/")
        .replace("%3D", "=")
        .replace("%3d", "=")
}

/// Updates the process-wide Apple Music auth state (called on startup / login / logout).
pub fn set_auth(auth: Option<AppleMusicAuth>) {
    let auth = auth.map(|mut a| {
        a.media_user_token = normalize_media_user_token(&a.media_user_token);
        a
    });
    *AUTH_STATE.write().unwrap_or_else(|e| e.into_inner()) = auth;
    *COOLDOWN_UNTIL.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Returns a snapshot of the current Apple Music auth state.
pub fn get_auth() -> Option<AppleMusicAuth> {
    AUTH_STATE.read().unwrap_or_else(|e| e.into_inner()).clone()
}

/// Returns true when credentials are present (even if marked expired).
pub fn is_logged_in() -> bool {
    AUTH_STATE
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .is_some_and(|a| !a.media_user_token.trim().is_empty())
}

/// Returns true when stored credentials were rejected with 401/403.
pub fn is_expired() -> bool {
    AUTH_STATE
        .read()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
        .is_some_and(|a| a.expired)
}

/// Marks the active Apple Music token as expired so further searches skip it until re-login.
pub fn mark_expired() {
    if let Some(auth) = AUTH_STATE.write().unwrap_or_else(|e| e.into_inner()).as_mut() {
        auth.expired = true;
    }
}

/// Clears the cached web developer JWT so the next call re-fetches it.
pub fn invalidate_developer_token() {
    *DEV_TOKEN_CACHE.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

/// Human-friendly Chinese label for an Apple Music storefront code.
pub fn storefront_label(code: &str) -> String {
    match code.trim().to_ascii_lowercase().as_str() {
        "cn" => "国区".into(),
        "hk" => "港区".into(),
        "tw" => "台区".into(),
        "us" => "美区".into(),
        "jp" => "日区".into(),
        "gb" | "uk" => "英区".into(),
        "kr" => "韩区".into(),
        "sg" => "新加坡".into(),
        "ca" => "加区".into(),
        "au" => "澳区".into(),
        "de" => "德区".into(),
        "fr" => "法区".into(),
        "" => "未知区服".into(),
        other => other.to_ascii_uppercase(),
    }
}

fn in_cooldown() -> bool {
    COOLDOWN_UNTIL
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .is_some_and(|until| Instant::now() < until)
}

fn trigger_cooldown() {
    *COOLDOWN_UNTIL.lock().unwrap_or_else(|e| e.into_inner()) =
        Some(Instant::now() + RATE_LIMIT_COOLDOWN);
}

pub(crate) fn fetch_developer_token(transport: &dyn Transport) -> Result<String, ProviderError> {
    if let Some((tok, fetched_at)) = DEV_TOKEN_CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .as_ref()
    {
        if fetched_at.elapsed() < DEV_TOKEN_TTL {
            return Ok(tok.clone());
        }
    }

    let html = net::get_text(
        transport,
        "https://music.apple.com/us/browse",
        &[("User-Agent", APPLE_UA)],
        8_000,
    )?;
    let script_path = SCRIPT_SRC_RE
        .captures(&html)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_string())
        .ok_or_else(|| ProviderError::Message("无法定位 Apple Music 前端脚本".into()))?;
    let script_url = if script_path.starts_with("http") {
        script_path
    } else {
        format!("{APPLE_WEB_ORIGIN}{script_path}")
    };
    let js = net::get_text(transport, &script_url, &[("User-Agent", APPLE_UA)], 10_000)?;
    let token = DEV_JWT_RE
        .find(&js)
        .map(|m| m.as_str().to_string())
        .ok_or_else(|| ProviderError::Message("无法提取 Apple Music 公共令牌".into()))?;

    *DEV_TOKEN_CACHE.lock().unwrap_or_else(|e| e.into_inner()) =
        Some((token.clone(), Instant::now()));
    Ok(token)
}

fn amp_get_json(
    transport: &dyn Transport,
    url: &str,
    media_user_token: &str,
    timeout_ms: u64,
) -> Result<(u16, Value), ProviderError> {
    for attempt in 0..2 {
        let dev_token = fetch_developer_token(transport)?;
        let req = HttpRequest::get(url, timeout_ms)
            .header("Authorization", format!("Bearer {dev_token}"))
            .header("Media-User-Token", media_user_token)
            .header("Origin", APPLE_WEB_ORIGIN)
            .header("Referer", APPLE_WEB_REFERER)
            .header("User-Agent", APPLE_UA)
            .header("Accept", "application/json");
        let resp = transport.send(&req)?;
        if resp.status == 401 && attempt == 0 {
            invalidate_developer_token();
            continue;
        }
        if resp.status == 429 {
            trigger_cooldown();
            return Err(ProviderError::Http(HttpError::Status(429)));
        }
        if resp.status == 401 || resp.status == 403 {
            return Ok((resp.status, Value::Null));
        }
        if resp.status == 404 {
            return Ok((404, Value::Null));
        }
        if resp.status >= 400 {
            return Err(ProviderError::Http(HttpError::Status(resp.status)));
        }
        let body = resp.text();
        let val: Value = serde_json::from_str(&body)
            .map_err(|_| ProviderError::Message("Apple Music 返回 JSON 格式错误".into()))?;
        return Ok((resp.status, val));
    }
    Err(ProviderError::Message("Apple Music 认证失败".into()))
}

/// Verifies a `Media-User-Token` against `/v1/me/storefront` and returns the storefront code.
pub fn verify_token(transport: &dyn Transport, media_user_token: &str) -> Result<String, String> {
    let token = normalize_media_user_token(media_user_token);
    if token.len() < 32 {
        return Err("Token 格式无效（长度过短）".into());
    }
    let (status, val) = amp_get_json(
        transport,
        "https://amp-api.music.apple.com/v1/me/storefront",
        &token,
        10_000,
    )
    .map_err(|e| format!("验证失败：{e}"))?;
    if status == 401 || status == 403 {
        return Err("Token 无效或已过期，请重新登录 Apple Music".into());
    }
    let storefront = val
        .pointer("/data/0/id")
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .ok_or_else(|| "无法读取 Apple Music 账号区服信息".to_string())?;
    Ok(storefront.to_ascii_lowercase())
}

fn search_keyword(track: &Track) -> String {
    let title = track.title.trim();
    let artist = track.artist.as_deref().unwrap_or("").trim();
    if artist.is_empty() {
        title.to_string()
    } else {
        format!("{title} {artist}")
    }
}

fn extract_ttml(val: &Value) -> Option<String> {
    let ttml = val
        .pointer("/data/0/attributes/ttml")
        .and_then(Value::as_str)?
        .trim();
    if ttml.is_empty() || !ttml.contains("<p") {
        return None;
    }
    Some(ttml.to_string())
}

pub struct AppleMusicSource;

impl AppleMusicSource {
    pub fn new() -> Self {
        Self
    }
}

impl Default for AppleMusicSource {
    fn default() -> Self {
        Self::new()
    }
}

impl LyricsSource for AppleMusicSource {
    fn id(&self) -> &'static str {
        "applemusic"
    }

    fn name(&self) -> &'static str {
        "Apple Music"
    }

    fn supports(&self) -> Supports {
        Supports {
            word: true,
            trans: true,
            roma: true,
        }
    }

    fn search_budget_ms(&self) -> u64 {
        // Leave headroom for cold developer-token bootstrap before catalog search.
        10_000
    }

    fn probe_budget_ms(&self) -> u64 {
        // Lyrics probing may try up to 3 sequential endpoints.
        9_000
    }

    fn search(
        &self,
        transport: &dyn Transport,
        track: &Track,
        _opts: &SearchOptions,
    ) -> Result<Vec<Candidate>, ProviderError> {
        let Some(auth) = get_auth() else {
            return Ok(Vec::new());
        };
        if auth.expired || auth.media_user_token.trim().is_empty() || in_cooldown() {
            return Ok(Vec::new());
        }
        let kw = search_keyword(track);
        if kw.is_empty() {
            return Ok(Vec::new());
        }
        let storefront = if auth.storefront.trim().is_empty() {
            "us"
        } else {
            auth.storefront.trim()
        };
        let url = format!(
            "https://amp-api.music.apple.com/v1/catalog/{}/search?types=songs&limit=10&term={}",
            net::encode_component(storefront),
            net::encode_component(&kw),
        );
        let (status, val) = amp_get_json(transport, &url, &auth.media_user_token, 6_000)?;
        if status == 401 || status == 403 {
            mark_expired();
            return Err(ProviderError::Message("Apple Music 登录已过期".into()));
        }
        let Some(items) = val.pointer("/results/songs/data").and_then(Value::as_array) else {
            return Ok(Vec::new());
        };
        let mut out = Vec::with_capacity(items.len());
        for item in items {
            let Some(id) = item.get("id").and_then(Value::as_str).filter(|s| !s.is_empty()) else {
                continue;
            };
            let attrs = item.get("attributes");
            let title = attrs
                .and_then(|a| a.get("name"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            if title.is_empty() {
                continue;
            }
            let artist_raw = attrs
                .and_then(|a| a.get("artistName"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            let artists: Vec<String> = artist_raw
                .split(['&', ',', '、'])
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect();
            let album = attrs
                .and_then(|a| a.get("albumName"))
                .and_then(Value::as_str)
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
            let duration_sec = attrs
                .and_then(|a| a.get("durationInMillis"))
                .and_then(Value::as_f64)
                .map(|ms| ms / 1000.0);
            out.push(Candidate {
                source: "applemusic".to_string(),
                id: id.to_string(),
                title,
                artists: (!artists.is_empty()).then_some(artists),
                album,
                duration_sec,
                extra: Some(json!({ "storefront": storefront })),
                ..Default::default()
            });
        }
        Ok(out)
    }

    fn lyrics(
        &self,
        transport: &dyn Transport,
        candidate: &Candidate,
    ) -> Result<ProviderResult, ProviderError> {
        let Some(auth) = get_auth() else {
            return Err(ProviderError::Message("未登录 Apple Music".into()));
        };
        if auth.expired || auth.media_user_token.trim().is_empty() {
            return Err(ProviderError::Message("Apple Music 登录已过期".into()));
        }
        let storefront = candidate
            .extra
            .as_ref()
            .and_then(|e| e.get("storefront"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .unwrap_or(if auth.storefront.is_empty() {
                "us"
            } else {
                auth.storefront.as_str()
            });
        let sf = net::encode_component(storefront);
        let id = net::encode_component(&candidate.id);
        let endpoints = [
            format!(
                "https://amp-api.music.apple.com/v1/catalog/{sf}/songs/{id}/syllable-lyrics?l=zh-Hans&extend=ttmlLocalizations"
            ),
            format!("https://amp-api.music.apple.com/v1/catalog/{sf}/songs/{id}/syllable-lyrics"),
            format!("https://amp-api.music.apple.com/v1/catalog/{sf}/songs/{id}/lyrics"),
        ];
        for url in &endpoints {
            let (status, val) = amp_get_json(transport, url, &auth.media_user_token, 5_000)?;
            if status == 401 || status == 403 {
                mark_expired();
                return Err(ProviderError::Message("Apple Music 登录已过期".into()));
            }
            if status == 404 {
                continue;
            }
            if let Some(ttml) = extract_ttml(&val) {
                return Ok(ProviderResult {
                    raw: ttml,
                    format: "ttml".to_string(),
                    translation_list: None,
                    romanization_list: None,
                    translation_lrc: None,
                    roma_lrc: None,
                    reference: "https://music.apple.com/".to_string(),
                });
            }
        }
        Err(ProviderError::Message("Apple Music 未提供此曲目的歌词".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::HttpResponse;
    use std::sync::atomic::{AtomicUsize, Ordering};

    struct MockTransport {
        calls: AtomicUsize,
        handler: Box<dyn Fn(&HttpRequest) -> Result<HttpResponse, HttpError> + Send + Sync>,
    }

    impl Transport for MockTransport {
        fn send(&self, request: &HttpRequest) -> Result<HttpResponse, HttpError> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            (self.handler)(request)
        }
    }

    static TEST_LOCK: Mutex<()> = Mutex::new(());

    #[test]
    fn unauthenticated_search_makes_zero_http_calls() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        set_auth(None);
        let transport = MockTransport {
            calls: AtomicUsize::new(0),
            handler: Box::new(|_| panic!("must not call transport when unauthenticated")),
        };
        let src = AppleMusicSource::new();
        let res = src
            .search(
                &transport,
                &Track {
                    title: "Blinding Lights".into(),
                    artist: Some("The Weeknd".into()),
                    ..Default::default()
                },
                &SearchOptions::default(),
            )
            .unwrap();
        assert!(res.is_empty());
        assert_eq!(transport.calls.load(Ordering::SeqCst), 0);
    }

    #[test]
    fn authenticated_search_and_syllable_lyrics_parse_cleanly() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        invalidate_developer_token();
        set_auth(Some(AppleMusicAuth {
            media_user_token: "A".repeat(64),
            storefront: "us".into(),
            expired: false,
        }));
        let fake_jwt = format!(
            "eyJ0eXAiOiJKV1QiLCJhbGciOiJFUzI1NiIsImtpZCI6IldlYlBsYXlLaWQifQ.{}.{}",
            "B".repeat(40),
            "C".repeat(40)
        );
        let fake_jwt_clone = fake_jwt.clone();
        let transport = MockTransport {
            calls: AtomicUsize::new(0),
            handler: Box::new(move |req| {
                let body = if req.url.contains("/us/browse") {
                    r#"<html><script type="module" src="/assets/index~abc123.js"></script></html>"#
                        .to_string()
                } else if req.url.contains("/assets/index~abc123.js") {
                    format!(r#"const t="{fake_jwt_clone}";"#)
                } else if req.url.contains("/v1/catalog/us/search") {
                    json!({
                        "results": {
                            "songs": {
                                "data": [{
                                    "id": "1488408568",
                                    "attributes": {
                                        "name": "Blinding Lights",
                                        "artistName": "The Weeknd",
                                        "albumName": "After Hours",
                                        "durationInMillis": 200040
                                    }
                                }]
                            }
                        }
                    })
                    .to_string()
                } else if req.url.contains("/syllable-lyrics") {
                    json!({
                        "data": [{
                            "attributes": {
                                "ttml": r#"<tt><body><div><p begin="00:10.000" end="00:12.000"><span begin="00:10.000" end="00:11.000">Yeah</span></p></div></body></tt>"#
                            }
                        }]
                    })
                    .to_string()
                } else {
                    return Ok(HttpResponse {
                        status: 404,
                        content_type: String::new(),
                        body: Vec::new(),
                    });
                };
                Ok(HttpResponse {
                    status: 200,
                    content_type: String::new(),
                    body: body.into_bytes(),
                })
            }),
        };

        let src = AppleMusicSource::new();
        let cands = src
            .search(
                &transport,
                &Track {
                    title: "Blinding Lights".into(),
                    artist: Some("The Weeknd".into()),
                    ..Default::default()
                },
                &SearchOptions::default(),
            )
            .unwrap();
        assert_eq!(cands.len(), 1);
        assert_eq!(cands[0].source, "applemusic");
        assert_eq!(cands[0].id, "1488408568");
        let lyr = src.lyrics(&transport, &cands[0]).unwrap();
        assert_eq!(lyr.format, "ttml");
        assert!(lyr.raw.contains("Yeah"));
        assert_eq!(
            normalize_media_user_token(" \"abc%2Bdef%2Fghi%3D\" "),
            "abc+def/ghi="
        );
        set_auth(None);
    }
}
