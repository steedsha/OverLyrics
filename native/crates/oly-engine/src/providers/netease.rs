use super::*;

// ---------------------------------------------------------------- NetEase --

/// NetEase: line-level LRC plus an official `tlyric` translation.
pub struct NeteaseSource;

impl NeteaseSource {
    pub fn new() -> Self {
        Self
    }
}

impl Default for NeteaseSource {
    fn default() -> Self {
        Self::new()
    }
}

/// Extracts `(zh_title, zh_artist)` pairs from a NetEase `/api/cloudsearch/pc` response
/// strictly when `alia[]` or `tns[]` explicitly matches the English track title alongside
/// artist agreement and `±3.5 s` duration verification.
pub(crate) fn extract_netease_alias_matches(
    reply: &Value,
    track: &Track,
    zh_artist: Option<&str>,
    raw_latin_artist: Option<&str>,
) -> Vec<(String, String)> {
    use std::collections::HashSet;

    use crate::crosslang::{
        CJK_RE, DURATION_IDENTITY_WINDOW_MS, VERSION_MARK_RE, artist_name_variants,
        has_kana_or_hangul, norm_txt, strip_parens,
    };

    let want_title = track.title.trim();
    let want_t = norm_txt(&strip_parens(want_title));
    if want_t.is_empty() {
        return Vec::new();
    }
    let want_versioned = VERSION_MARK_RE.is_match(want_title);
    let want_dur = track.duration_ms.filter(|d| d.is_finite() && *d > 0.0);
    let zh_artist_n = zh_artist.map(norm_txt).filter(|s| !s.is_empty());
    let latin_vars: Vec<String> = raw_latin_artist
        .map(artist_name_variants)
        .unwrap_or_default();
    if zh_artist_n.is_none() && latin_vars.is_empty() {
        return Vec::new();
    }

    let Some(songs) = reply.pointer("/result/songs").and_then(Value::as_array) else {
        return Vec::new();
    };

    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for s in songs {
        let name = text(s, "name");
        if name.is_empty() || !CJK_RE.is_match(&name) || has_kana_or_hangul(&name) {
            continue;
        }
        if !want_versioned && VERSION_MARK_RE.is_match(&name) {
            continue;
        }
        let dt = number(s, "dt");
        if let Some(wd) = want_dur {
            if dt <= 0.0 || (dt - wd).abs() > DURATION_IDENTITY_WINDOW_MS {
                continue;
            }
        }
        let ar_arr = s.get("ar").and_then(Value::as_array);
        let ar_names: Vec<String> = ar_arr
            .map(|arr| {
                arr.iter()
                    .map(|a| text(a, "name"))
                    .filter(|n| !n.is_empty())
                    .collect()
            })
            .unwrap_or_default();
        if ar_names.is_empty() || ar_names.iter().any(|n| has_kana_or_hangul(n)) {
            continue;
        }
        let mut ar_all = ar_names.clone();
        if let Some(arr) = ar_arr {
            for a in arr {
                for field in ["alias", "tns"] {
                    if let Some(list) = a.get(field).and_then(Value::as_array) {
                        for item in list.iter().filter_map(Value::as_str) {
                            let trimmed = item.trim();
                            if !trimmed.is_empty() {
                                ar_all.push(trimmed.to_string());
                            }
                        }
                    }
                }
            }
        }

        let zh_match = zh_artist_n.as_deref().is_some_and(|za| {
            ar_names.iter().any(|a| {
                let na = norm_txt(a);
                !na.is_empty() && (na == za || na.contains(za) || za.contains(&na))
            })
        });
        let latin_match = latin_vars
            .iter()
            .any(|av| crate::identity::artist_ok(&ar_all, av));
        if !zh_match && !latin_match {
            continue;
        }

        let mut alias_hit = false;
        for field in ["alia", "tns"] {
            let Some(list) = s.get(field).and_then(Value::as_array) else {
                continue;
            };
            for raw_alias in list.iter().filter_map(Value::as_str) {
                let stripped = norm_txt(&strip_parens(raw_alias));
                let full = norm_txt(raw_alias);
                if stripped == want_t
                    || (want_dur.is_some()
                        && want_t.chars().count() >= 4
                        && !full.is_empty()
                        && full.contains(&want_t))
                {
                    alias_hit = true;
                    break;
                }
            }
            if alias_hit {
                break;
            }
        }
        if !alias_hit {
            continue;
        }

        let key = norm_txt(&strip_parens(&name));
        if !key.is_empty() && seen.insert(key) {
            out.push((name, ar_names[0].clone()));
            if out.len() >= 3 {
                break;
            }
        }
    }
    out
}

/// Queries NetEase `/api/cloudsearch/pc` for explicit `alia[]`/`tns[]` English-to-Chinese matches.
pub(crate) fn search_explicit_alias_rescue(
    transport: &dyn Transport,
    track: &Track,
    zh_artist: Option<&str>,
    raw_latin_artist: Option<&str>,
) -> Vec<(String, String)> {
    let title = track.title.trim();
    if title.is_empty() {
        return Vec::new();
    }
    let mut queries = Vec::with_capacity(2);
    if let Some(za) = zh_artist.map(str::trim).filter(|s| !s.is_empty()) {
        queries.push(format!("{za} {title}"));
    }
    if let Some(la) = raw_latin_artist.map(str::trim).filter(|s| !s.is_empty()) {
        let q = format!("{title} {la}");
        if !queries.contains(&q) {
            queries.push(q);
        }
    }
    for q in queries {
        let url = format!(
            "https://music.163.com/api/cloudsearch/pc?s={}&type=1&limit=10",
            net::encode_component(&q),
        );
        if let Ok(reply) = net::get_json(
            transport,
            &url,
            &[("Referer", "https://music.163.com/")],
            3_000,
        ) {
            let hits = extract_netease_alias_matches(&reply, track, zh_artist, raw_latin_artist);
            if !hits.is_empty() {
                return hits;
            }
        }
    }
    Vec::new()
}

impl LyricsSource for NeteaseSource {
    fn id(&self) -> &'static str {
        "netease"
    }

    fn name(&self) -> &'static str {
        "网易云音乐"
    }

    fn supports(&self) -> Supports {
        Supports {
            word: false,
            trans: true,
            roma: true,
        }
    }

    fn search(
        &self,
        transport: &dyn Transport,
        track: &Track,
        _opts: &SearchOptions,
    ) -> Result<Vec<Candidate>, ProviderError> {
        let url = format!(
            "http://music.163.com/api/search/get/web?csrf_token=&s={}&type=1&offset=0&total=true&limit=12",
            net::encode_component(&keyword(track))
        );
        let reply = net::get_json(
            transport,
            &url,
            &[("Referer", "https://music.163.com/")],
            10_000,
        )?;
        let songs = reply
            .pointer("/result/songs")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        Ok(songs
            .iter()
            .filter(|row| row.get("id").is_some())
            .map(|row| Candidate {
                source: "netease".to_string(),
                id: row
                    .get("id")
                    .map(|id| id.to_string().trim_matches('"').to_string())
                    .unwrap_or_default(),
                title: text(row, "name"),
                artists: Some(
                    row.get("artists")
                        .and_then(Value::as_array)
                        .map(|artists| artists.iter().map(|a| text(a, "name")).collect())
                        .unwrap_or_default(),
                ),
                album: row
                    .get("album")
                    .map(|album| text(album, "name"))
                    .unwrap_or_default()
                    .into(),
                duration_ms: Some(number(row, "duration")),
                extra: Some(json!({})),
                ..Default::default()
            })
            .collect())
    }

    fn lyrics(
        &self,
        transport: &dyn Transport,
        candidate: &Candidate,
    ) -> Result<ProviderResult, ProviderError> {
        let url = format!(
            "https://music.163.com/api/song/lyric?id={}&lv=-1&kv=-1&tv=-1&rv=-1",
            candidate.id
        );
        let reply = net::get_json(
            transport,
            &url,
            &[("Referer", "https://music.163.com/")],
            12_000,
        )?;
        let lrc = reply
            .pointer("/lrc/lyric")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !NETEASE_TIMING_RE.is_match(lrc) {
            return Err(ProviderError::Message(
                "网易云音乐未提供此曲目的歌词".to_string(),
            ));
        }
        let translation_lrc = reply
            .pointer("/tlyric/lyric")
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_string);
        let roma_lrc = reply
            .pointer("/romalrc/lyric")
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_string);
        Ok(ProviderResult {
            raw: lrc.to_string(),
            format: "lrc".to_string(),
            translation_list: None,
            romanization_list: None,
            translation_lrc,
            roma_lrc,
            reference: format!("https://music.163.com/song?id={}", candidate.id),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn explicit_alias_rescue_matches_alia_and_blocks_same_artist_fallback_collision() {
        let reply = json!({
            "result": {
                "songs": [
                    {
                        "id": 1001,
                        "name": "江南",
                        "ar": [{ "name": "林俊杰", "alias": ["JJ Lin"] }],
                        "alia": ["River South"],
                        "tns": [],
                        "dt": 267000
                    },
                    {
                        "id": 1002,
                        "name": "十年",
                        "ar": [{ "name": "陈奕迅", "alias": ["Eason Chan"] }],
                        "alia": [],
                        "tns": [],
                        "dt": 205000
                    }
                ]
            }
        });

        // Explicit alias hit works with Chinese or English artist.
        let river_south = Track {
            title: "River South".into(),
            artist: Some("JJ Lin".into()),
            duration_ms: Some(267_500.0),
            ..Default::default()
        };
        let hits = extract_netease_alias_matches(&reply, &river_south, Some("林俊杰"), Some("JJ Lin"));
        assert_eq!(hits, vec![("江南".into(), "林俊杰".into())]);

        // Same-artist fake-title collision MUST be rejected because `十年` has no matching `alia`/`tns`.
        let trap = Track {
            title: "Midnight Coffee Break".into(),
            artist: Some("Eason Chan".into()),
            duration_ms: Some(205_000.0),
            ..Default::default()
        };
        let trap_hits = extract_netease_alias_matches(&reply, &trap, Some("陈奕迅"), Some("Eason Chan"));
        assert!(trap_hits.is_empty());
    }
}
