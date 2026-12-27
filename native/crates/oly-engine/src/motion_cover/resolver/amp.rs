use super::super::*;
use super::{ArtworkValidator, MotionCoverResolver};

const T_ARTWORK_MS: u64 = 4_000;
const CROSS_ARTIST_DUR_TOL_MS: u64 = 3_000;
const CROSS_ARTIST_NO_ART_DUR_TOL_MS: u64 = 2_000;
const CROSS_TITLE_DUR_TOL_MS: u64 = 2_500;

// Candidate tuple:
// (exact_edition, has_motion, score, country, collection_id, m3u8, known_no_motion, match_info)
type AmpCand = (bool, bool, i32, &'static str, String, Option<String>, bool, MotionMatch);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::motion_cover) struct StorefrontQuery {
    pub country: &'static str,
    pub locale: Option<&'static str>,
}

/// Locale-aware Apple Music Catalog storefront plan.
/// Requests `us?l=zh-Hans` first for CJK input so the full global catalog returns official
/// Simplified Chinese metadata (`太阳之子` / `周杰伦`) without losing non-CN releases,
/// then falls back to `cn` for mainland-exclusive licensing/editions.
pub(in crate::motion_cover) fn amp_storefront_plan(
    title: &str,
    artist: &str,
    album: &str,
) -> Vec<StorefrontQuery> {
    let combined_han = has_han(title) || has_han(artist) || has_han(album);
    let combined_kana = has_kana(title) || has_kana(artist) || has_kana(album);
    let combined_hangul = has_hangul(title) || has_hangul(artist) || has_hangul(album);
    let combined_latin =
        LATIN_RE.is_match(title) || LATIN_RE.is_match(artist) || LATIN_RE.is_match(album);
    if combined_kana {
        let mut plan = vec![StorefrontQuery {
            country: "jp",
            locale: None,
        }];
        if combined_han {
            plan.push(StorefrontQuery {
                country: "us",
                locale: Some("zh-Hans"),
            });
        }
        plan.push(StorefrontQuery {
            country: "us",
            locale: None,
        });
        plan
    } else if combined_hangul {
        vec![
            StorefrontQuery {
                country: "kr",
                locale: None,
            },
            StorefrontQuery {
                country: "us",
                locale: None,
            },
        ]
    } else if combined_han {
        let latin_only_artist =
            !artist.trim().is_empty() && LATIN_RE.is_match(artist) && !has_han(artist);
        let mut plan = vec![StorefrontQuery {
            country: "us",
            locale: Some("zh-Hans"),
        }];
        if latin_only_artist {
            plan.push(StorefrontQuery {
                country: "us",
                locale: None,
            });
        }
        plan.push(StorefrontQuery {
            country: "cn",
            locale: None,
        });
        if combined_latin && !latin_only_artist {
            plan.push(StorefrontQuery {
                country: "us",
                locale: None,
            });
        }
        plan.push(StorefrontQuery {
            country: "jp",
            locale: None,
        });
        plan
    } else {
        vec![
            StorefrontQuery {
                country: "us",
                locale: None,
            },
            StorefrontQuery {
                country: "jp",
                locale: Some("en-US"),
            },
        ]
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
enum CrossTier {
    /// Title & album already match strictly; only the artist is cross-script (e.g. `李知恩` vs `IU`).
    ArtistOnly = 0,
    /// Title or album is also cross-script (requires BOTH strict visual match AND track duration).
    TitleOrAlbum = 1,
}

#[derive(Clone, Debug)]
struct CrossCand {
    tier: CrossTier,
    exact_edition: bool,
    has_motion: bool,
    country: &'static str,
    collection_id: String,
    m3u8: Option<String>,
    artwork_url: Option<String>,
    durations_ms: Vec<u64>,
    match_info: MotionMatch,
}

fn sort_amp_candidates(cands: &mut [AmpCand]) {
    cands.sort_by(|a, b| {
        b.0.cmp(&a.0)
            .then_with(|| b.1.cmp(&a.1))
            .then_with(|| b.2.cmp(&a.2))
    });
}

fn sort_cross_candidates(cands: &mut [CrossCand]) {
    cands.sort_by(|a, b| {
        a.tier
            .cmp(&b.tier)
            .then_with(|| b.exact_edition.cmp(&a.exact_edition))
            .then_with(|| b.has_motion.cmp(&a.has_motion))
            .then_with(|| (!b.durations_ms.is_empty()).cmp(&(!a.durations_ms.is_empty())))
            .then_with(|| b.match_info.score.cmp(&a.match_info.score))
    });
}

fn locale_suffix(locale: Option<&str>) -> String {
    match locale {
        Some(l) if !l.is_empty() => format!("&l={}", net::encode_component(l)),
        _ => String::new(),
    }
}

fn fetch_artwork_bytes(url_template: &str, transport: &dyn Transport) -> Option<Vec<u8>> {
    let url = build_artwork_url(url_template, 100)?;
    let req = net::HttpRequest::get(url, T_ARTWORK_MS).header(MOTION_UA.0, MOTION_UA.1);
    let resp = transport.send(&req).ok()?;
    if resp.status >= 200 && resp.status < 300 && !resp.body.is_empty() {
        Some(resp.body)
    } else {
        None
    }
}

fn extract_album_track_durations(val: &serde_json::Value) -> Vec<u64> {
    val.pointer("/data/0/relationships/tracks/data")
        .and_then(|v| v.as_array())
        .map(|tracks| {
            tracks
                .iter()
                .filter_map(|t| {
                    t.pointer("/attributes/durationInMillis")
                        .and_then(|v| v.as_u64())
                })
                .filter(|&d| d > 0)
                .collect()
        })
        .unwrap_or_default()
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
        let mut storefronts = Vec::with_capacity(4);
        for sf in [country, "us", "cn", "jp"] {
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

    fn fetch_amp_album_details(
        &self,
        collection_id: &str,
        country: &str,
        headers: &[(&str, &str)],
        transport: &dyn Transport,
    ) -> Option<(Option<String>, Vec<u64>)> {
        let mut storefronts = Vec::with_capacity(4);
        for sf in [country, "us", "cn", "jp"] {
            if !storefronts.contains(&sf) {
                storefronts.push(sf);
            }
        }
        for sf in storefronts {
            let url = format!(
                "https://amp-api.music.apple.com/v1/catalog/{sf}/albums/{collection_id}?extend=editorialVideo"
            );
            match net::get_json(transport, &url, headers, T_SEARCH_MS) {
                Ok(val) => {
                    let m3u8 = val
                        .pointer("/data/0/attributes/editorialVideo")
                        .and_then(extract_editorial_square_video);
                    let durations = extract_album_track_durations(&val);
                    if m3u8.is_some() || !durations.is_empty() {
                        return Some((m3u8, durations));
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
        duration_ms: Option<u64>,
        max_cache_mb: u64,
        quality: MotionQuality,
        now: f64,
        transport: &dyn Transport,
        mut artwork_validator: ArtworkValidator<'_>,
    ) -> Option<(MotionResult, bool)> {
        let dev_token = crate::apple_music::fetch_developer_token(transport).ok()?;
        let auth = format!("Bearer {dev_token}");
        let headers = [
            MOTION_UA,
            ("Authorization", auth.as_str()),
            ("Origin", "https://music.apple.com"),
            ("Referer", "https://music.apple.com/"),
        ];

        let plan = amp_storefront_plan(title, artist, album);
        let allow_albumless_fallback = album.trim().is_empty();
        let has_distinct_album = !allow_albumless_fallback
            && !is_single_or_ep(album)
            && !is_bare_self_titled(album, title);
        let mut any_api_ok = false;
        let mut any_api_err = false;
        let mut matched_any = false;
        let mut cross_cands: Vec<CrossCand> = Vec::new();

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

        for sf in plan {
            let country = sf.country;
            let l_qs = locale_suffix(sf.locale);
            if has_distinct_album {
                let lead_artist = primary_search_artist(artist);
                let album_term = if lead_artist.is_empty() {
                    album.to_string()
                } else {
                    format!("{album} {lead_artist}")
                };
                let url = format!(
                    "https://amp-api.music.apple.com/v1/catalog/{country}/search?types=albums&term={}&limit=8&extend=editorialVideo{l_qs}",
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
                            return Some((res, false));
                        }
                        collect_cross_album_candidates(
                            &val,
                            country,
                            title,
                            artist,
                            album,
                            false,
                            &mut cross_cands,
                        );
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
                "https://amp-api.music.apple.com/v1/catalog/{country}/search?types=albums,songs&term={}&limit=10&extend=editorialVideo{l_qs}",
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
                        return Some((res, false));
                    }
                    collect_cross_album_candidates(
                        &val,
                        country,
                        title,
                        artist,
                        album,
                        allow_albumless_fallback,
                        &mut cross_cands,
                    );
                    collect_cross_song_candidates(
                        &val,
                        country,
                        title,
                        artist,
                        album,
                        allow_albumless_fallback,
                        &mut cross_cands,
                    );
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

        // Tier 2: Cross-script rescue guarded by physical invariants (cover artwork fingerprint
        // and track duration). Never runs if Tier 1 already confirmed the exact release has no motion.
        let mut inconclusive_cross = false;
        if !matched_any && !cross_cands.is_empty() {
            // Merge album + song hits sharing the same collection_id so we keep both
            // prefetched `m3u8` and track `durationInMillis` without an extra album lookup.
            let mut merged: Vec<CrossCand> = Vec::with_capacity(cross_cands.len());
            for cand in cross_cands {
                if let Some(existing) = merged
                    .iter_mut()
                    .find(|e| e.collection_id == cand.collection_id)
                {
                    if cand.tier < existing.tier {
                        existing.tier = cand.tier;
                    }
                    existing.exact_edition |= cand.exact_edition;
                    if existing.m3u8.is_none() && cand.m3u8.is_some() {
                        existing.m3u8 = cand.m3u8;
                        existing.has_motion = true;
                    }
                    if existing.artwork_url.is_none() && cand.artwork_url.is_some() {
                        existing.artwork_url = cand.artwork_url;
                    }
                    for d in cand.durations_ms {
                        if !existing.durations_ms.contains(&d) {
                            existing.durations_ms.push(d);
                        }
                    }
                } else {
                    merged.push(cand);
                }
            }
            sort_cross_candidates(&mut merged);
            let mut checked = 0usize;
            for cand in merged {
                if checked >= TRY_CANDIDATES {
                    break;
                }
                match cand.tier {
                    CrossTier::ArtistOnly => {
                        let any_dur_ok = |tol: u64| {
                            cand.durations_ms
                                .iter()
                                .any(|&d| duration_within(Some(d), duration_ms, tol))
                        };
                        if !cand.has_motion
                            && !cand.durations_ms.is_empty()
                            && duration_ms.is_some()
                            && !any_dur_ok(CROSS_ARTIST_DUR_TOL_MS)
                        {
                            continue;
                        }
                        let verified = if let Some(validator) = artwork_validator.as_deref_mut() {
                            let Some(art_tpl) = cand.artwork_url.as_deref() else {
                                continue;
                            };
                            checked += 1;
                            fetch_artwork_bytes(art_tpl, transport)
                                .is_some_and(|bytes| validator(&bytes, ArtworkMatchStrength::Standard))
                        } else if !album.is_empty() && any_dur_ok(CROSS_ARTIST_NO_ART_DUR_TOL_MS) {
                            checked += 1;
                            true
                        } else {
                            inconclusive_cross = true;
                            false
                        };
                        if !verified {
                            continue;
                        }
                        match self.asset_for_with_master(
                            &cand.collection_id,
                            cand.country,
                            cand.m3u8.as_deref(),
                            max_cache_mb,
                            quality,
                            now,
                            transport,
                        ) {
                            Ok(Some((file, cached))) => {
                                if cached {
                                    self.store.touch(&file);
                                }
                                return Some((
                                    MotionResult {
                                        ok: true,
                                        file: Some(file),
                                        collection_id: Some(cand.collection_id),
                                        cached,
                                        album_hit: false,
                                        match_info: Some(cand.match_info),
                                        reason: None,
                                    },
                                    true,
                                ));
                            }
                            Ok(None) => {}
                            Err(_) => any_api_err = true,
                        }
                    }
                    CrossTier::TitleOrAlbum => {
                        let Some(want_dur) = duration_ms.filter(|&d| d > 0) else {
                            inconclusive_cross = true;
                            continue;
                        };
                        let Some(validator) = artwork_validator.as_deref_mut() else {
                            inconclusive_cross = true;
                            continue;
                        };
                        let mut dur_ok = cand.durations_ms.iter().any(|&d| {
                            duration_within(Some(d), Some(want_dur), CROSS_TITLE_DUR_TOL_MS)
                        });
                        if !cand.has_motion && !cand.durations_ms.is_empty() && !dur_ok {
                            continue;
                        }
                        let Some(art_tpl) = cand.artwork_url.as_deref() else {
                            continue;
                        };
                        checked += 1;
                        let art_ok = fetch_artwork_bytes(art_tpl, transport)
                            .is_some_and(|bytes| validator(&bytes, ArtworkMatchStrength::Strict));
                        if !art_ok {
                            continue;
                        }
                        let mut master_m3u8 = cand.m3u8.clone();
                        if master_m3u8.is_none() || !dur_ok {
                            if let Some((fetched_m3u8, track_durs)) = self.fetch_amp_album_details(
                                &cand.collection_id,
                                cand.country,
                                &headers,
                                transport,
                            ) {
                                if master_m3u8.is_none() {
                                    master_m3u8 = fetched_m3u8;
                                }
                                if !dur_ok {
                                    dur_ok = track_durs.iter().any(|&d| {
                                        duration_within(
                                            Some(d),
                                            Some(want_dur),
                                            CROSS_TITLE_DUR_TOL_MS,
                                        )
                                    });
                                }
                            }
                        }
                        if !dur_ok {
                            continue;
                        }
                        let Some(m3u8) = master_m3u8 else {
                            continue;
                        };
                        match self.asset_for_with_master(
                            &cand.collection_id,
                            cand.country,
                            Some(&m3u8),
                            max_cache_mb,
                            quality,
                            now,
                            transport,
                        ) {
                            Ok(Some((file, cached))) => {
                                if cached {
                                    self.store.touch(&file);
                                }
                                return Some((
                                    MotionResult {
                                        ok: true,
                                        file: Some(file),
                                        collection_id: Some(cand.collection_id),
                                        cached,
                                        album_hit: false,
                                        match_info: Some(cand.match_info),
                                        reason: None,
                                    },
                                    true,
                                ));
                            }
                            Ok(None) => {}
                            Err(_) => any_api_err = true,
                        }
                    }
                }
            }
        }

        if !any_api_ok {
            return None;
        }
        if matched_any && !any_api_err {
            return Some((MotionResult::fail("no-motion"), false));
        }
        if inconclusive_cross {
            return Some((MotionResult::fail("inconclusive"), false));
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

fn extract_artwork_template(attrs: &serde_json::Value) -> Option<String> {
    attrs
        .pointer("/artwork/url")
        .and_then(|v| v.as_str())
        .map(str::trim)
        .filter(|u| !u.is_empty())
        .map(str::to_string)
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
    let want_single = is_single_or_ep(album);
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
        let exact_edition = album.is_empty() || is_single_or_ep(cand_album) == want_single;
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
    let want_single = is_single_or_ep(album);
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
        let exact_edition = album.is_empty() || is_single_or_ep(cand_album) == want_single;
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

fn collect_cross_album_candidates(
    val: &serde_json::Value,
    country: &'static str,
    title: &str,
    artist: &str,
    album: &str,
    allow_albumless_fallback: bool,
    out: &mut Vec<CrossCand>,
) {
    let Some(items) = val
        .pointer("/results/albums/data")
        .and_then(|v| v.as_array())
    else {
        return;
    };
    let want_single = is_single_or_ep(album);
    let allow_bare = is_bare_self_titled(album, title);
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
        if is_cross_script_disallowed_release("", cand_album, title, album) {
            continue;
        }
        let m3u8 = attrs
            .get("editorialVideo")
            .and_then(extract_editorial_square_video);
        if m3u8.is_none() {
            continue;
        }
        let artwork_url = extract_artwork_template(attrs);
        let cand_single = is_single_or_ep(cand_album);
        if !album.is_empty() {
            if want_single && !cand_single {
                continue;
            }
            if !want_single && cand_single && !allow_bare {
                continue;
            }
        }
        let artist_cross = !artist.is_empty()
            && !artists_match(cand_artist, artist)
            && is_cross_script_text(artist, cand_artist);
        let album_ok = if !album.is_empty() {
            album_matches_for_track(cand_album, album, allow_bare)
        } else {
            allow_albumless_fallback && album_matches_for_track(cand_album, title, true)
        };
        let tier = if artist_cross && album_ok {
            CrossTier::ArtistOnly
        } else {
            let text_cross = (!album.is_empty() && is_cross_script_text(album, cand_album))
                || is_cross_script_text(title, cand_album);
            if text_cross && (artists_match(cand_artist, artist) || artist_cross) {
                CrossTier::TitleOrAlbum
            } else {
                continue;
            }
        };
        let exact_edition = album.is_empty() || cand_single == want_single;
        let score = score_of(title, cand_artist, cand_album, title, artist, album);
        out.push(CrossCand {
            tier,
            exact_edition,
            has_motion: true,
            country,
            collection_id: cid.to_string(),
            m3u8,
            artwork_url,
            durations_ms: Vec::new(),
            match_info: MotionMatch {
                collection_id: cid.to_string(),
                score,
                track_name: title.to_string(),
                artist_name: cand_artist.to_string(),
                collection_name: cand_album.to_string(),
            },
        });
    }
}

fn collect_cross_song_candidates(
    val: &serde_json::Value,
    country: &'static str,
    title: &str,
    artist: &str,
    album: &str,
    allow_albumless_fallback: bool,
    out: &mut Vec<CrossCand>,
) {
    let Some(items) = val
        .pointer("/results/songs/data")
        .and_then(|v| v.as_array())
    else {
        return;
    };
    let want_single = is_single_or_ep(album);
    let allow_bare = is_bare_self_titled(album, title);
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
        if is_cross_script_disallowed_release(cand_title, cand_album, title, album) {
            continue;
        }
        let cand_single = is_single_or_ep(cand_album);
        if !album.is_empty() {
            if want_single && !cand_single {
                continue;
            }
            if !want_single && cand_single && !allow_bare {
                continue;
            }
        }
        let artist_exact = artists_match(cand_artist, artist);
        let artist_cross =
            !artist.is_empty() && !artist_exact && is_cross_script_text(artist, cand_artist);
        if !artist_exact && !artist_cross {
            continue;
        }
        let t_match = title_matches(cand_title, title);
        let album_ok = if !album.is_empty() {
            album_matches_for_track(cand_album, album, allow_bare)
        } else {
            allow_albumless_fallback && !is_non_studio_album(cand_album)
        };
        let tier = if t_match && artist_cross && album_ok {
            CrossTier::ArtistOnly
        } else {
            let text_cross = is_cross_script_text(title, cand_title)
                || (!album.is_empty() && is_cross_script_text(album, cand_album));
            if text_cross {
                CrossTier::TitleOrAlbum
            } else {
                continue;
            }
        };
        let artwork_url = extract_artwork_template(attrs);
        let duration_ms = attrs
            .get("durationInMillis")
            .and_then(|v| v.as_u64())
            .filter(|&d| d > 0);
        let exact_edition = album.is_empty() || cand_single == want_single;
        let score = score_of(cand_title, cand_artist, cand_album, title, artist, album);
        out.push(CrossCand {
            tier,
            exact_edition,
            has_motion: false,
            country,
            collection_id: cid.clone(),
            m3u8: None,
            artwork_url,
            durations_ms: duration_ms.into_iter().collect(),
            match_info: MotionMatch {
                collection_id: cid,
                score,
                track_name: cand_title.to_string(),
                artist_name: cand_artist.to_string(),
                collection_name: cand_album.to_string(),
            },
        });
    }
}
