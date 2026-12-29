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
const PUBLIC_NET_COOLDOWN: Duration = Duration::from_secs(3 * 60);

static AMP_NON_ORIGINAL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)live|remix|演唱|concert|cover|翻唱|piano|钢琴|instrumental|伴奏|karaoke|纯音乐|\bdj\b")
        .expect("amp non original regex")
});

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
static PUBLIC_NET_COOLDOWN_UNTIL: Mutex<Option<Instant>> = Mutex::new(None);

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

fn public_net_in_cooldown() -> bool {
    PUBLIC_NET_COOLDOWN_UNTIL
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .is_some_and(|until| Instant::now() < until)
}

fn trigger_public_net_cooldown() {
    *PUBLIC_NET_COOLDOWN_UNTIL
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = Some(Instant::now() + PUBLIC_NET_COOLDOWN);
}

#[cfg(test)]
pub(crate) static TEST_LOCK: Mutex<()> = Mutex::new(());

#[cfg(test)]
pub(crate) fn clear_public_cooldown() {
    *COOLDOWN_UNTIL.lock().unwrap_or_else(|e| e.into_inner()) = None;
    *PUBLIC_NET_COOLDOWN_UNTIL
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = None;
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

/// Result of unauthenticated Apple Music public AMP two-step cross-language bridging.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct AmpCrossLangBridge {
    pub zh_title: Option<String>,
    pub zh_artist: Option<String>,
    pub am_id: String,
}

fn amp_public_get_json(
    transport: &dyn Transport,
    url: &str,
    timeout_ms: u64,
) -> Result<(u16, Value), ProviderError> {
    if in_cooldown() || public_net_in_cooldown() {
        return Err(ProviderError::Message("Apple Music 公共接口冷却中".into()));
    }
    for attempt in 0..2 {
        let dev_token = match fetch_developer_token(transport) {
            Ok(tok) => tok,
            Err(ProviderError::Http(HttpError::Transport(msg))) => {
                trigger_public_net_cooldown();
                return Err(ProviderError::Http(HttpError::Transport(msg)));
            }
            Err(err) => return Err(err),
        };
        let req = HttpRequest::get(url, timeout_ms)
            .header("Authorization", format!("Bearer {dev_token}"))
            .header("Origin", APPLE_WEB_ORIGIN)
            .header("Referer", APPLE_WEB_REFERER)
            .header("User-Agent", APPLE_UA)
            .header("Accept", "application/json");
        let resp = match transport.send(&req) {
            Ok(r) => r,
            Err(HttpError::Transport(msg)) => {
                trigger_public_net_cooldown();
                return Err(ProviderError::Http(HttpError::Transport(msg)));
            }
            Err(err) => return Err(ProviderError::Http(err)),
        };
        if resp.status == 401 && attempt == 0 {
            invalidate_developer_token();
            continue;
        }
        if resp.status == 429 {
            trigger_cooldown();
            return Err(ProviderError::Http(HttpError::Status(429)));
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
    Err(ProviderError::Message("Apple Music 公共认证失败".into()))
}

fn is_non_chinese_amp_genre(attrs: &Value) -> bool {
    attrs
        .get("genreNames")
        .and_then(Value::as_array)
        .is_some_and(|genres| {
            genres.iter().filter_map(Value::as_str).any(|g| {
                matches!(
                    g.trim().to_ascii_lowercase().as_str(),
                    "j-pop" | "k-pop" | "kayokyoku" | "enka"
                )
            })
        })
}

fn amp_en_artist_match(cand_artist: &str, want_artist: &str) -> bool {
    use crate::crosslang::{artist_name_variants, norm_txt};
    let parts: Vec<String> = cand_artist
        .split(['&', ',', '、', '/'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_string)
        .collect();
    let cand_norm = norm_txt(cand_artist);
    for av in artist_name_variants(want_artist) {
        if crate::identity::artist_ok(&parts, &av) {
            return true;
        }
        let wa = norm_txt(&av);
        if wa.is_empty() {
            continue;
        }
        if wa == cand_norm || (wa.chars().count() >= 3 && cand_norm.contains(&wa)) {
            return true;
        }
        let wtoks: Vec<&str> = wa.split_whitespace().filter(|w| w.chars().count() >= 2).collect();
        let ctoks: Vec<&str> = cand_norm.split_whitespace().collect();
        if !wtoks.is_empty() && wtoks.iter().all(|w| ctoks.contains(w)) {
            return true;
        }
    }
    false
}

/// Strictly verifies a US/en-US AMP search hit before Step-2 localization.
/// Iron rule: MUST verify English title match (or album match when duration is known)
/// + English artist match + duration within ±3.5 s. Never falls back to arbitrary CJK titles.
pub(crate) fn pick_amp_en_candidate(
    items: &[Value],
    track: &Track,
    raw_artist: &str,
) -> Option<(String, String)> {
    use crate::crosslang::{
        DURATION_IDENTITY_WINDOW_MS, VERSION_MARK_RE, has_kana_or_hangul, norm_txt, strip_parens,
    };

    let want_title = track.title.trim();
    if want_title.is_empty() || raw_artist.trim().is_empty() {
        return None;
    }
    let want_versioned = VERSION_MARK_RE.is_match(want_title);
    let want_dur = track.duration_ms.filter(|d| d.is_finite() && *d > 0.0);
    let want_title_norm = norm_txt(&strip_parens(want_title));
    let want_album = track.album.as_deref().map(str::trim).filter(|s| !s.is_empty());

    let mut cands: Vec<(u8, f64, usize, String, String)> = Vec::new();
    for (idx, item) in items.iter().enumerate() {
        let Some(id) = item.get("id").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) else {
            continue;
        };
        let Some(attrs) = item.get("attributes") else {
            continue;
        };
        let name = attrs.get("name").and_then(Value::as_str).unwrap_or("").trim();
        let artist_name = attrs.get("artistName").and_then(Value::as_str).unwrap_or("").trim();
        let album_name = attrs.get("albumName").and_then(Value::as_str).unwrap_or("").trim();
        let dur_ms = attrs.get("durationInMillis").and_then(Value::as_f64).unwrap_or(0.0);
        let isrc = attrs.get("isrc").and_then(Value::as_str).unwrap_or("").trim();

        if name.is_empty() || artist_name.is_empty() {
            continue;
        }
        if !want_versioned && AMP_NON_ORIGINAL_RE.is_match(name) {
            continue;
        }
        if is_non_chinese_amp_genre(attrs)
            || has_kana_or_hangul(name)
            || has_kana_or_hangul(artist_name)
        {
            continue;
        }
        let dur_diff = match want_dur {
            Some(wd) => {
                if dur_ms <= 0.0 {
                    continue;
                }
                let diff = (dur_ms - wd).abs();
                if diff > DURATION_IDENTITY_WINDOW_MS {
                    continue;
                }
                diff
            }
            None => 0.0,
        };
        if !amp_en_artist_match(artist_name, raw_artist) {
            continue;
        }

        let cand_title_norm = norm_txt(&strip_parens(name));
        let title_hit = crate::identity::title_ok(name, want_title, Some(raw_artist))
            || (!want_title_norm.is_empty() && cand_title_norm == want_title_norm);
        if title_hit {
            cands.push((0, dur_diff, idx, id.to_string(), isrc.to_string()));
            continue;
        }

        // Album-match fallback (e.g. `Common Jasmine Orange` listed as `Qi-Li-Xiang`
        // under album `Common Jasmine Orange`) requires a verified duration window.
        if want_dur.is_some() && !album_name.is_empty() {
            let norm_album = norm_txt(&strip_parens(album_name));
            let album_matches_track = want_album
                .is_some_and(|wa| crate::identity::title_ok(album_name, wa, Some(raw_artist)));
            let album_matches_title = want_title_norm.chars().count() >= 4
                && !norm_album.is_empty()
                && (norm_album == want_title_norm || norm_album.contains(&want_title_norm));
            if album_matches_track || album_matches_title {
                cands.push((1, dur_diff, idx, id.to_string(), isrc.to_string()));
            }
        }
    }

    cands.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
            .then_with(|| a.2.cmp(&b.2))
    });
    cands.into_iter().next().map(|(_, _, _, id, isrc)| (id, isrc))
}

fn extract_amp_zh_pair(val: &Value) -> Option<(String, String)> {
    use crate::crosslang::{CJK_RE, has_kana_or_hangul};
    let attrs = val.pointer("/data/0/attributes")?;
    if is_non_chinese_amp_genre(attrs) {
        return None;
    }
    let name = attrs.get("name").and_then(Value::as_str).unwrap_or("").trim();
    let artist_raw = attrs.get("artistName").and_then(Value::as_str).unwrap_or("").trim();
    if name.is_empty() && artist_raw.is_empty() {
        return None;
    }
    if has_kana_or_hangul(name) || has_kana_or_hangul(artist_raw) {
        return None;
    }
    if !CJK_RE.is_match(name) && !CJK_RE.is_match(artist_raw) {
        return None;
    }
    let primary_artist = artist_raw
        .split(['&', ',', '、', '/'])
        .next()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(artist_raw);
    Some((
        crate::zhconv::to_simplified(name),
        crate::zhconv::to_simplified(primary_artist),
    ))
}

/// Two-step unauthenticated Apple Music public AMP bridge:
/// 1. Search `us/search?l=en-US` and strictly verify English title (or album) + artist + ±3.5 s duration;
/// 2. Look up the verified `song_id` with `us/songs/{id}?l=zh-Hans` (fallback `cn/songs/{id}`, `cn`/`tw` ISRC).
pub(crate) fn resolve_chinese_via_public_amp(
    transport: &dyn Transport,
    track: &Track,
    raw_artist: &str,
) -> Option<AmpCrossLangBridge> {
    use crate::crosslang::CJK_RE;

    if in_cooldown() || public_net_in_cooldown() {
        return None;
    }
    let term = format!("{} {}", track.title.trim(), raw_artist.trim());
    let term = term.trim();
    if term.is_empty() {
        return None;
    }
    let search_url = format!(
        "https://amp-api.music.apple.com/v1/catalog/us/search?types=songs&limit=10&l=en-US&term={}",
        net::encode_component(term),
    );
    let (status, val) = amp_public_get_json(transport, &search_url, 2_500).ok()?;
    if status != 200 {
        return None;
    }
    let items = val.pointer("/results/songs/data").and_then(Value::as_array)?;
    let (song_id, isrc) = pick_amp_en_candidate(items, track, raw_artist)?;

    let sf_id = net::encode_component(&song_id);
    let mut endpoints = vec![
        format!("https://amp-api.music.apple.com/v1/catalog/us/songs/{sf_id}?l=zh-Hans"),
        format!("https://amp-api.music.apple.com/v1/catalog/cn/songs/{sf_id}"),
    ];
    if !isrc.is_empty() {
        let enc_isrc = net::encode_component(&isrc);
        endpoints.push(format!(
            "https://amp-api.music.apple.com/v1/catalog/cn/songs?filter[isrc]={enc_isrc}"
        ));
        endpoints.push(format!(
            "https://amp-api.music.apple.com/v1/catalog/tw/songs?filter[isrc]={enc_isrc}&l=zh-Hans"
        ));
    }

    let mut best: Option<(String, String)> = None;
    for url in &endpoints {
        let Ok((st, body)) = amp_public_get_json(transport, url, 2_000) else {
            break;
        };
        if st != 200 {
            continue;
        }
        if let Some((zh_t, zh_a)) = extract_amp_zh_pair(&body) {
            let has_cjk_title = CJK_RE.is_match(&zh_t);
            if has_cjk_title {
                best = Some((zh_t, zh_a));
                break;
            }
            if best.is_none() {
                best = Some((zh_t, zh_a));
            }
        }
    }

    let (zh_t, zh_a) = best?;
    Some(AmpCrossLangBridge {
        zh_title: (!zh_t.is_empty()).then_some(zh_t),
        zh_artist: (!zh_a.is_empty()).then_some(zh_a),
        am_id: song_id,
    })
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

    #[test]
    fn public_amp_strict_gate_prevents_same_artist_collision_and_allows_album_match() {
        // Ten Years / Eason Chan (205s) MUST NOT collide with 阿牛 / Eason Chan (205s).
        let ten_years = Track {
            title: "Ten Years".into(),
            artist: Some("Eason Chan".into()),
            duration_ms: Some(205_000.0),
            ..Default::default()
        };
        let collision_items = vec![json!({
            "id": "999001",
            "attributes": {
                "name": "阿牛",
                "artistName": "Eason Chan",
                "albumName": "U87",
                "durationInMillis": 205000,
                "isrc": "HK123"
            }
        })];
        assert_eq!(pick_amp_en_candidate(&collision_items, &ten_years, "Eason Chan"), None);

        // Same-artist fake title trap MUST be rejected even with exact duration match.
        let fake_track = Track {
            title: "Totally Fake Song XYZ".into(),
            artist: Some("Jay Chou".into()),
            duration_ms: Some(269_000.0),
            ..Default::default()
        };
        let fake_items = vec![json!({
            "id": "12345",
            "attributes": {
                "name": "Qi-Li-Xiang",
                "artistName": "Jay Chou",
                "albumName": "Common Jasmine Orange",
                "durationInMillis": 269000
            }
        })];
        assert_eq!(pick_amp_en_candidate(&fake_items, &fake_track, "Jay Chou"), None);

        // Real album-title match (`Common Jasmine Orange` -> `Qi-Li-Xiang`) passes with ±3.5s duration.
        let real_cjo = Track {
            title: "Common Jasmine Orange".into(),
            artist: Some("Jay Chou".into()),
            duration_ms: Some(269_000.0),
            ..Default::default()
        };
        assert_eq!(
            pick_amp_en_candidate(&fake_items, &real_cjo, "Jay Chou"),
            Some(("12345".into(), String::new()))
        );

        // J-Pop track MUST be rejected.
        let lemon = Track {
            title: "Lemon".into(),
            artist: Some("Kenshi Yonezu".into()),
            duration_ms: Some(255_000.0),
            ..Default::default()
        };
        let jp_items = vec![json!({
            "id": "777",
            "attributes": {
                "name": "Lemon",
                "artistName": "Kenshi Yonezu",
                "genreNames": ["J-Pop"],
                "durationInMillis": 255000
            }
        })];
        assert_eq!(pick_amp_en_candidate(&jp_items, &lemon, "Kenshi Yonezu"), None);
    }

    #[test]
    fn public_amp_two_step_resolves_zh_hans_and_cools_down_on_network_error() {
        let _guard = TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        clear_public_cooldown();
        invalidate_developer_token();
        set_auth(None);

        let fake_jwt = format!(
            "eyJ0eXAiOiJKV1QiLCJhbGciOiJFUzI1NiIsImtpZCI6IldlYlBsYXlLaWQifQ.{}.{}",
            "D".repeat(40),
            "E".repeat(40)
        );
        let jwt_clone = fake_jwt.clone();
        let transport = MockTransport {
            calls: AtomicUsize::new(0),
            handler: Box::new(move |req| {
                assert!(
                    !req.headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("Media-User-Token")),
                    "public AMP bridge must not require Media-User-Token"
                );
                let body = if req.url.contains("/us/browse") {
                    r#"<html><script src="/assets/index~pub1.js"></script></html>"#.to_string()
                } else if req.url.contains("/assets/index~pub1.js") {
                    format!(r#"const t="{jwt_clone}";"#)
                } else if req.url.contains("/v1/catalog/us/search") {
                    json!({
                        "results": {
                            "songs": {
                                "data": [{
                                    "id": "1721456393",
                                    "attributes": {
                                        "name": "Love Confession",
                                        "artistName": "Jay Chou",
                                        "albumName": "Jay Chou's Bedtime Stories",
                                        "durationInMillis": 215000,
                                        "isrc": "TWK971601308"
                                    }
                                }]
                            }
                        }
                    })
                    .to_string()
                } else if req.url.contains("/v1/catalog/us/songs/1721456393?l=zh-Hans") {
                    json!({
                        "data": [{
                            "attributes": {
                                "name": "告白氣球",
                                "artistName": "周杰倫"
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

        let track = Track {
            title: "Love Confession".into(),
            artist: Some("Jay Chou".into()),
            duration_ms: Some(215_500.0),
            ..Default::default()
        };
        let bridge = resolve_chinese_via_public_amp(&transport, &track, "Jay Chou").unwrap();
        assert_eq!(bridge.zh_title.as_deref(), Some("告白气球"));
        assert_eq!(bridge.zh_artist.as_deref(), Some("周杰伦"));
        assert_eq!(bridge.am_id, "1721456393");

        // Simulate unreachable network -> triggers 3-min cooldown; second call makes 0 HTTP calls.
        let failing = MockTransport {
            calls: AtomicUsize::new(0),
            handler: Box::new(|_| Err(HttpError::Transport("timeout".into()))),
        };
        assert!(resolve_chinese_via_public_amp(&failing, &track, "Jay Chou").is_none());
        let first_calls = failing.calls.load(Ordering::SeqCst);
        assert!(first_calls >= 1);
        assert!(resolve_chinese_via_public_amp(&failing, &track, "Jay Chou").is_none());
        assert_eq!(failing.calls.load(Ordering::SeqCst), first_calls);

        clear_public_cooldown();
    }
}
