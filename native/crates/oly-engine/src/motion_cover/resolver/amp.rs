use super::super::*;
use super::MotionCoverResolver;

// Candidate tuple: (exact_edition, has_motion, score, country, collection_id, m3u8, known_no_motion, match_info)
type AmpCand = (bool, bool, i32, &'static str, String, Option<String>, bool, MotionMatch);

fn sort_amp_candidates(cands: &mut [AmpCand]) {
    cands.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| b.2.cmp(&a.2))
    });
}

impl<S: MotionStore> MotionCoverResolver<S> {
    pub(super) fn fetch_amp_album_motion_m3u8(
        &self,
        collection_id: &str,
        country: &str,
        transport: &dyn Transport,
    ) -> Option<String> {
        let dev_token = crate::apple_music::fetch_developer_token(transport).ok()?;
        let auth = format!("Bearer {dev_token}");
        let headers = [
            MOTION_UA,
            ("Authorization", auth.as_str()),
            ("Origin", "https://music.apple.com"),
            ("Referer", "https://music.apple.com/"),
        ];
        let mut storefronts = Vec::with_capacity(3);
        for sf in [country, "us", "jp"] {
            if !storefronts.contains(&sf) {
                storefronts.push(sf);
            }
        }
        for sf in storefronts {
            let url = format!(
                "https://amp-api.music.apple.com/v1/catalog/{sf}/albums/{collection_id}?extend=editorialVideo"
            );
            match net::get_json(transport, &url, &headers, T_SEARCH_MS) {
                Ok(val) => {
                    if let Some(m3u8) = val
                        .pointer("/data/0/attributes/editorialVideo")
                        .and_then(extract_editorial_square_video)
                    {
                        return Some(m3u8);
                    }
                }
                Err(crate::net::HttpError::Status(401)) => {
                    crate::apple_music::invalidate_developer_token();
                    return None;
                }
                Err(_) => {}
            }
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn resolve_via_amp_api(
        &mut self,
        title: &str,
        artist: &str,
        album: &str,
        countries: &[&'static str],
        max_cache_mb: u64,
        quality: MotionQuality,
        now: f64,
        transport: &dyn Transport,
    ) -> Option<MotionResult> {
        let dev_token = crate::apple_music::fetch_developer_token(transport).ok()?;
        let auth = format!("Bearer {dev_token}");
        let headers = [
            MOTION_UA,
            ("Authorization", auth.as_str()),
            ("Origin", "https://music.apple.com"),
            ("Referer", "https://music.apple.com/"),
        ];

        let allow_albumless_fallback = album.trim().is_empty();
        let has_distinct_album = !allow_albumless_fallback
            && !SINGLE_EP_RE.is_match(album)
            && !is_bare_self_titled(album, title);
        let mut any_api_ok = false;
        let mut any_api_err = false;
        let mut matched_any = false;

        let try_candidates = |cands: Vec<AmpCand>,
                              resolver: &mut Self,
                              matched_any: &mut bool,
                              any_api_err: &mut bool|
         -> Option<MotionResult> {
            let mut seen = HashSet::new();
            let mut tried = 0usize;
            for (_, _, _, country, cid, m3u8, known_no_motion, info) in cands {
                if !seen.insert(cid.clone()) {
                    continue;
                }
                *matched_any = true;
                if known_no_motion {
                    continue;
                }
                tried += 1;
                if tried > TRY_CANDIDATES {
                    break;
                }
                match resolver.asset_for_with_master(
                    &cid,
                    country,
                    m3u8.as_deref(),
                    max_cache_mb,
                    quality,
                    now,
                    transport,
                ) {
                    Ok(Some((file, cached))) => {
                        if cached {
                            resolver.store.touch(&file);
                        }
                        return Some(MotionResult {
                            ok: true,
                            file: Some(file),
                            collection_id: Some(cid),
                            cached,
                            album_hit: false,
                            match_info: Some(info),
                            reason: None,
                        });
                    }
                    Ok(None) => {}
                    Err(_) => {
                        *any_api_err = true;
                    }
                }
            }
            None
        };

        for &country in countries {
            if has_distinct_album {
                let album_term = if artist.is_empty() {
                    album.to_string()
                } else {
                    format!("{album} {artist}")
                };
                let url = format!(
                    "https://amp-api.music.apple.com/v1/catalog/{country}/search?types=albums&term={}&limit=8&extend=editorialVideo",
                    net::encode_component(&album_term)
                );
                match net::get_json(transport, &url, &headers, T_SEARCH_MS) {
                    Ok(val) => {
                        any_api_ok = true;
                        let mut cands = collect_amp_album_candidates(
                            &val, country, title, artist, album, false,
                        );
                        sort_amp_candidates(&mut cands);
                        if let Some(res) =
                            try_candidates(cands, self, &mut matched_any, &mut any_api_err)
                        {
                            return Some(res);
                        }
                    }
                    Err(crate::net::HttpError::Status(401)) => {
                        crate::apple_music::invalidate_developer_token();
                        return None;
                    }
                    Err(_) => {
                        any_api_err = true;
                    }
                }
            }

            let term = if artist.is_empty() {
                title.to_string()
            } else {
                format!("{title} {artist}")
            };
            let url = format!(
                "https://amp-api.music.apple.com/v1/catalog/{country}/search?types=albums,songs&term={}&limit=10&extend=editorialVideo",
                net::encode_component(&term)
            );
            match net::get_json(transport, &url, &headers, T_SEARCH_MS) {
                Ok(val) => {
                    any_api_ok = true;
                    let mut cands = collect_amp_album_candidates(
                        &val,
                        country,
                        title,
                        artist,
                        album,
                        allow_albumless_fallback,
                    );
                    cands.extend(collect_amp_song_candidates(
                        &val,
                        country,
                        title,
                        artist,
                        album,
                        allow_albumless_fallback,
                    ));
                    sort_amp_candidates(&mut cands);
                    if let Some(res) =
                        try_candidates(cands, self, &mut matched_any, &mut any_api_err)
                    {
                        return Some(res);
                    }
                }
                Err(crate::net::HttpError::Status(401)) => {
                    crate::apple_music::invalidate_developer_token();
                    return None;
                }
                Err(_) => {
                    any_api_err = true;
                }
            }
        }

        if !any_api_ok {
            return None;
        }
        if matched_any && !any_api_err {
            return Some(MotionResult::fail("no-motion"));
        }
        None
    }
}

pub(super) fn extract_editorial_square_video(ev: &serde_json::Value) -> Option<String> {
    for key in ["motionDetailSquare", "motionSquareVideo1x1"] {
        if let Some(url) = ev
            .get(key)
            .and_then(|v| v.get("video"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|u| !u.is_empty())
        {
            return Some(url.to_string());
        }
    }
    None
}

pub(in crate::motion_cover) fn collect_amp_album_candidates(
    val: &serde_json::Value,
    country: &'static str,
    title: &str,
    artist: &str,
    album: &str,
    allow_albumless_fallback: bool,
) -> Vec<AmpCand> {
    let Some(items) = val
        .pointer("/results/albums/data")
        .and_then(|v| v.as_array())
    else {
        return Vec::new();
    };
    let want_single = SINGLE_EP_RE.is_match(album);
    let mut out = Vec::new();
    for item in items {
        let Some(cid) = item.get("id").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) else {
            continue;
        };
        let Some(attrs) = item.get("attributes") else {
            continue;
        };
        let cand_album = attrs.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let cand_artist = attrs
            .get("artistName")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let exact_album = !album.is_empty()
            && same_artist_album_for_track(cand_artist, cand_album, title, artist, album);
        let self_titled_match = allow_albumless_fallback
            && !is_non_studio_album(cand_album)
            && same_artist_album(cand_artist, cand_album, artist, title);
        if !exact_album && !self_titled_match {
            continue;
        }
        let m3u8 = attrs
            .get("editorialVideo")
            .and_then(extract_editorial_square_video);
        let known_no_motion = m3u8.is_none();
        let exact_edition = album.is_empty() || SINGLE_EP_RE.is_match(cand_album) == want_single;
        let score = score_of(title, cand_artist, cand_album, title, artist, album);
        out.push((
            exact_edition,
            m3u8.is_some(),
            score,
            country,
            cid.to_string(),
            m3u8,
            known_no_motion,
            MotionMatch {
                collection_id: cid.to_string(),
                score,
                track_name: title.to_string(),
                artist_name: cand_artist.to_string(),
                collection_name: cand_album.to_string(),
            },
        ));
    }
    out
}

pub(in crate::motion_cover) fn collect_amp_song_candidates(
    val: &serde_json::Value,
    country: &'static str,
    title: &str,
    artist: &str,
    album: &str,
    allow_albumless_fallback: bool,
) -> Vec<AmpCand> {
    let Some(items) = val
        .pointer("/results/songs/data")
        .and_then(|v| v.as_array())
    else {
        return Vec::new();
    };
    let want_single = SINGLE_EP_RE.is_match(album);
    let mut out = Vec::new();
    for item in items {
        let Some(attrs) = item.get("attributes") else {
            continue;
        };
        let cand_title = attrs.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let cand_artist = attrs
            .get("artistName")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let cand_album = attrs
            .get("albumName")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let url = attrs.get("url").and_then(|v| v.as_str()).unwrap_or("");
        let Some(cid) = ALBUM_URL_ID_RE
            .captures(url)
            .and_then(|c| c.get(1))
            .map(|m| m.as_str().to_string())
        else {
            continue;
        };
        let score = score_of(cand_title, cand_artist, cand_album, title, artist, album);
        if score < MIN_SCORE || !title_matches(cand_title, title) {
            continue;
        }
        let strict = same_artist_album_for_track(cand_artist, cand_album, title, artist, album);
        let fallback = allow_albumless_fallback
            && !is_non_studio_album(cand_album)
            && same_artist_album(cand_artist, cand_album, artist, "");
        if !strict && !fallback {
            continue;
        }
        let exact_edition = album.is_empty() || SINGLE_EP_RE.is_match(cand_album) == want_single;
        out.push((
            exact_edition,
            false,
            score,
            country,
            cid.clone(),
            None,
            false,
            MotionMatch {
                collection_id: cid,
                score,
                track_name: cand_title.to_string(),
                artist_name: cand_artist.to_string(),
                collection_name: cand_album.to_string(),
            },
        ));
    }
    out
}
