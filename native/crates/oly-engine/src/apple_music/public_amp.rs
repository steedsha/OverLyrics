use super::*;

/// Result of unauthenticated Apple Music public AMP two-step cross-language bridging.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub(crate) struct AmpCrossLangBridge {
    pub zh_title: Option<String>,
    pub zh_artist: Option<String>,
    pub am_id: String,
}

pub(super) fn amp_public_get_json(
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

pub(super) fn is_non_chinese_amp_genre(attrs: &Value) -> bool {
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

pub(super) fn amp_en_artist_match(cand_artist: &str, want_artist: &str) -> bool {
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

pub(super) fn extract_amp_zh_pair(val: &Value) -> Option<(String, String)> {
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

