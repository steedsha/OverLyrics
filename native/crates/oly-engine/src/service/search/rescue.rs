use std::collections::BTreeSet;
use std::sync::Arc;

use crate::matching::score_candidate;
use crate::net::Transport;
use crate::providers::{LyricsSource, SearchOptions as SourceSearchOptions};
use crate::strings::{primary_artist, title_variants, track_key};
use crate::types::{Candidate, MatchInfo, Track};

use super::super::disk_cache::evict_search_cache;
use super::super::{BudgetTransport, CacheEntry, LyricsService, PROBE_TOTAL_BUDGET_MS, RescueResult, now_ms};

fn push_title_dedup(
    zh_titles: &mut Vec<String>,
    seen: &mut BTreeSet<String>,
    candidate: String,
) {
    let trimmed = candidate.trim();
    let key = crate::crosslang::norm_txt(trimmed);
    if !key.is_empty() && seen.insert(key) {
        zh_titles.push(trimmed.to_string());
    }
}

fn stamp_rescued_candidate(cand: &mut Candidate, src_id: &str, source: &dyn LyricsSource, track: &Track) {
    cand.source = src_id.to_string();
    cand.source_name = Some(source.name().to_string());
    cand.cap_word = Some(source.supports().word);
    cand.cap_trans = Some(source.supports().trans);
    cand.rescue = Some(true);
    let score = score_candidate(track, cand);
    cand.percent = Some(score.percent);
    cand.match_info = Some(MatchInfo {
        score: score.score,
        percent: score.percent,
    });
}

impl LyricsService {
    /// Non-blocking variant of [`Self::cross_lang_rescue`] for the live worker.
    /// Polls `epoch` every 25 ms instead of blocking on `std::thread::scope` so a
    /// track switch cancels immediately instead of stalling the search queue.
    pub fn cross_lang_rescue_live(
        self: &Arc<Self>,
        transport: &Arc<dyn Transport>,
        track: &Track,
        raw_artist: Option<&str>,
        existing: &[Candidate],
        epoch: u64,
    ) -> RescueResult {
        if !self.current(epoch) {
            return RescueResult { cancelled: true, ..Default::default() };
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let svc = Arc::clone(self);
        let http = Arc::clone(transport);
        let track_cloned = track.clone();
        let raw_artist_owned = raw_artist.map(str::to_string);
        let existing_cloned = existing.to_vec();
        if let Err(err) = std::thread::Builder::new()
            .name("lyric-rescue".into())
            .spawn(move || {
                if !svc.current(epoch) {
                    return;
                }
                let res = svc.cross_lang_rescue(
                    http.as_ref(),
                    &track_cloned,
                    raw_artist_owned.as_deref(),
                    &existing_cloned,
                    epoch,
                );
                let _ = tx.send(res);
            })
        {
            log::warn!("failed to spawn lyric rescue thread: {err}");
        }
        loop {
            if !self.current(epoch) {
                return RescueResult { cancelled: true, ..Default::default() };
            }
            match rx.recv_timeout(std::time::Duration::from_millis(25)) {
                Ok(res) => return res,
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                    return RescueResult { cancelled: !self.current(epoch), ..Default::default() };
                }
            }
        }
    }

    /// Cross-language rescue: when a track has an English title or romanized artist
    /// and phase-1 search did not yield a word-level match, try to recover the
    /// Chinese artist (via manual alias or consensus lookup) and Chinese title (via
    /// LRCLIB bilingual entries), then re-query Chinese providers with strict checks.
    pub fn cross_lang_rescue(
        &self,
        transport: &dyn Transport,
        track: &Track,
        raw_artist: Option<&str>,
        existing: &[Candidate],
        epoch: u64,
    ) -> RescueResult {
        use crate::apple_music::{AmpCrossLangBridge, resolve_chinese_via_public_amp};
        use crate::crosslang::{
            CJK_RE, VERSION_MARK_RE, artist_name_variants, chinese_artist_pinyin_variants,
            consensus_chinese_artist, extract_chinese_titles, has_kana_or_hangul,
            pick_l1_candidate, pick_lrclib_entry,
        };
        use crate::zhconv::to_simplified;

        if !self.current(epoch) {
            return RescueResult { cancelled: true, ..Default::default() };
        }
        let want_title = track.title.trim();
        if want_title.is_empty() {
            return RescueResult::default();
        }
        let mapped_artist = primary_artist(track);
        let title_has_cjk = CJK_RE.is_match(want_title);
        let mapped_artist_has_cjk = CJK_RE.is_match(&mapped_artist);
        if title_has_cjk && mapped_artist_has_cjk {
            return RescueResult::default();
        }

        let raw_latin_artist = raw_artist
            .map(str::trim)
            .filter(|s| !s.is_empty() && !CJK_RE.is_match(s))
            .map(str::to_string)
            .or_else(|| {
                (!mapped_artist.is_empty() && !mapped_artist_has_cjk).then(|| mapped_artist.clone())
            });
        let zh_artist_preset = mapped_artist_has_cjk.then(|| mapped_artist.clone());
        if zh_artist_preset.is_none() && raw_latin_artist.is_none() {
            return RescueResult::default();
        }

        let has_dur = track.duration_ms.is_some_and(|d| d.is_finite() && d > 0.0);
        let require_strict_lrclib_dur = raw_latin_artist.is_none();
        let need_lrclib = !title_has_cjk && (raw_latin_artist.is_some() || has_dur);
        let artist_vars = raw_latin_artist
            .as_deref()
            .map(artist_name_variants)
            .unwrap_or_else(|| {
                zh_artist_preset
                    .as_deref()
                    .map(chinese_artist_pinyin_variants)
                    .unwrap_or_default()
            });
        let title_vars = title_variants(want_title);
        let enabled = self.enabled_ids();

        let has_cjk_target = ["kugou", "netease", "qq"]
            .iter()
            .any(|id| enabled.contains(id) && self.by_id.contains_key(id));
        let has_amlldb = enabled.contains(&"amlldb") && self.by_id.contains_key("amlldb");
        let has_rev_source = ["kugou", "netease"]
            .iter()
            .any(|id| enabled.contains(id) && self.by_id.contains_key(id));
        let can_amp_bridge = !title_has_cjk
            && raw_latin_artist.is_some()
            && (has_cjk_target || has_amlldb);
        let can_resolve_l1 =
            (has_cjk_target && (zh_artist_preset.is_some() || has_rev_source)) || can_amp_bridge;
        let can_fallback_lrclib = !title_has_cjk
            && !existing.iter().any(|c| c.source == "lrclib")
            && enabled.contains(&"lrclib")
            && self.by_id.contains_key("lrclib");
        if !can_resolve_l1 && !can_fallback_lrclib {
            return RescueResult::default();
        }

        let mut rev_artist_lists: Vec<Vec<String>> = Vec::new();
        let mut lrc_entries: Vec<Candidate> = Vec::new();
        let mut amp_bridge: Option<AmpCrossLangBridge> = None;

        std::thread::scope(|scope| {
            let (tx_rev, rx_rev) = std::sync::mpsc::channel::<Vec<Vec<String>>>();
            let (tx_lrc, rx_lrc) = std::sync::mpsc::channel::<Vec<Candidate>>();
            let (tx_amp, rx_amp) = std::sync::mpsc::channel::<Option<AmpCrossLangBridge>>();

            if zh_artist_preset.is_none() && !artist_vars.is_empty() {
                for src_id in ["kugou", "netease"] {
                    if !enabled.contains(&src_id) {
                        continue;
                    }
                    let Some(idx) = self.by_id.get(src_id).copied() else { continue };
                    let source = &self.sources[idx];
                    let artist_vars = &artist_vars;
                    let tx = tx_rev.clone();
                    scope.spawn(move || {
                        let budget = BudgetTransport::new(transport, 4500, epoch, &self.cache_epoch);
                        let mut lists = Vec::new();
                        for av in artist_vars {
                            if !self.current(epoch) || budget.expired() {
                                break;
                            }
                            let q = Track {
                                title: String::new(),
                                artist: Some(av.clone()),
                                ..Default::default()
                            };
                            if let Ok(rows) = source.search(&budget, &q, &SourceSearchOptions::default()) {
                                let top5: Vec<Candidate> = rows.into_iter().take(5).collect();
                                // Exclude Japanese/Korean artists written in kanji (e.g. `米津玄師`)
                                // whose top results carry kana or hangul.
                                let has_jp_or_kr = top5.iter().any(|r| {
                                    has_kana_or_hangul(&r.title)
                                        || r.artist_list()
                                            .unwrap_or_default()
                                            .iter()
                                            .any(|a| has_kana_or_hangul(a))
                                });
                                if has_jp_or_kr {
                                    continue;
                                }
                                let names: Vec<String> = top5
                                    .into_iter()
                                    .flat_map(|r| r.artist_list().unwrap_or_default())
                                    .collect();
                                if !names.is_empty() {
                                    lists.push(names);
                                }
                            }
                        }
                        let _ = tx.send(lists);
                    });
                }
            }
            drop(tx_rev);

            if can_amp_bridge {
                if let Some(raw_la) = raw_latin_artist.as_deref() {
                    let tx = tx_amp.clone();
                    scope.spawn(move || {
                        // Independent short budget (4s) so non-proxy networks fall back promptly.
                        let budget = BudgetTransport::new(transport, 4000, epoch, &self.cache_epoch);
                        if !self.current(epoch) || budget.expired() {
                            return;
                        }
                        let _ = tx.send(resolve_chinese_via_public_amp(&budget, track, raw_la));
                    });
                }
            }
            drop(tx_amp);

            if need_lrclib {
                if let Some(idx) = self.by_id.get("lrclib").copied() {
                    if enabled.contains(&"lrclib") {
                        let source = &self.sources[idx];
                        let artist_vars = &artist_vars;
                        let title_vars = &title_vars;
                        let tx = tx_lrc.clone();
                        scope.spawn(move || {
                            let budget = BudgetTransport::new(transport, 5000, epoch, &self.cache_epoch);
                            let mut out = Vec::new();
                            let mut seen = BTreeSet::new();
                            let avs: Vec<Option<String>> = if artist_vars.is_empty() {
                                vec![None]
                            } else {
                                artist_vars.iter().cloned().map(Some).collect()
                            };
                            for tv in title_vars.iter().take(2) {
                                for av in &avs {
                                    if !self.current(epoch) || budget.expired() {
                                        break;
                                    }
                                    let q = Track {
                                        title: tv.clone(),
                                        artist: av.clone(),
                                        duration_ms: track.duration_ms,
                                        ..Default::default()
                                    };
                                    if let Ok(rows) = source.search(&budget, &q, &SourceSearchOptions { keep_plain: true }) {
                                        for r in rows {
                                            if seen.insert(format!("{}\u{1}{}", r.id, r.title)) {
                                                out.push(r);
                                            }
                                        }
                                    }
                                }
                            }
                            let _ = tx.send(out);
                        });
                    }
                }
            }
            drop(tx_lrc);

            for lists in rx_rev {
                rev_artist_lists.extend(lists);
            }
            for bridge in rx_amp {
                if bridge.is_some() {
                    amp_bridge = bridge;
                }
            }
            for entries in rx_lrc {
                lrc_entries.extend(entries);
            }
        });

        if !self.current(epoch) {
            return RescueResult { cancelled: true, ..Default::default() };
        }

        let mut zh_artist = zh_artist_preset
            .or_else(|| consensus_chinese_artist(&rev_artist_lists))
            .or_else(|| amp_bridge.as_ref().and_then(|b| b.zh_artist.clone()));

        let mut zh_titles: Vec<String> = Vec::new();
        let mut seen_titles: BTreeSet<String> = BTreeSet::new();

        if title_has_cjk {
            push_title_dedup(&mut zh_titles, &mut seen_titles, want_title.to_string());
        } else {
            // Priority 1: Apple Music public AMP two-step verified Chinese title.
            if let Some(ref bridge) = amp_bridge {
                if let Some(ref zt) = bridge.zh_title {
                    if CJK_RE.is_match(zt) {
                        push_title_dedup(&mut zh_titles, &mut seen_titles, zt.clone());
                    }
                }
            }

            // Priority 2: NetEase cloudsearch/pc explicit alia[]/tns[] alias rescue
            // (fast direct domestic fallback when AMP missed or is unreachable).
            if has_cjk_target && !zh_titles.iter().any(|t| CJK_RE.is_match(t)) && self.current(epoch) {
                let budget = BudgetTransport::new(transport, 3500, epoch, &self.cache_epoch);
                let ne_hits = crate::providers::netease::search_explicit_alias_rescue(
                    &budget,
                    track,
                    zh_artist.as_deref(),
                    raw_latin_artist.as_deref(),
                );
                for (nt, na) in ne_hits {
                    if zh_artist.is_none() && !na.is_empty() {
                        zh_artist = Some(na);
                    }
                    push_title_dedup(&mut zh_titles, &mut seen_titles, nt);
                }
            }

            // Priority 3: LRCLIB bilingual title extraction fallback.
            for zt in extract_chinese_titles(
                &lrc_entries,
                &title_vars,
                zh_artist.as_deref(),
                track.duration_ms,
                require_strict_lrclib_dur,
            ) {
                push_title_dedup(&mut zh_titles, &mut seen_titles, zt);
            }

            // Preserve official English title from AMP (e.g. `Mojito / 周杰伦`) when no CJK title exists.
            if zh_titles.is_empty() {
                if let Some(ref bridge) = amp_bridge {
                    if let Some(ref zt) = bridge.zh_title {
                        push_title_dedup(&mut zh_titles, &mut seen_titles, zt.clone());
                    }
                }
            }
        }

        // Songs whose official title is English even on Chinese services (e.g.
        // "Mojito" by Jay Chou): once we resolved a CJK artist name from a
        // Latin artist, try the original title too.
        if zh_titles.is_empty() && zh_artist.is_some() && raw_latin_artist.is_some() {
            for tv in title_vars.iter().take(2) {
                push_title_dedup(&mut zh_titles, &mut seen_titles, tv.clone());
            }
        }
        zh_titles.truncate(4);

        let amp_am_id = amp_bridge
            .as_ref()
            .map(|b| b.am_id.trim())
            .filter(|s| !s.is_empty())
            .map(str::to_string);

        (self.log)(&format!(
            "跨语言救援：[{}] {} -> 中文歌手「{}」，中文歌名候选 {:?}{}",
            want_title,
            mapped_artist,
            zh_artist.as_deref().unwrap_or("无"),
            zh_titles,
            amp_am_id
                .as_deref()
                .map(|id| format!("，AMP ID={id}"))
                .unwrap_or_default()
        ));

        let mut rescued: Vec<Candidate> = Vec::new();
        let has_domestic_query = zh_artist.is_some() && !zh_titles.is_empty() && has_cjk_target;
        let has_am_id_query = amp_am_id.is_some() && has_amlldb;
        if has_domestic_query || has_am_id_query {
            let mut simp_titles = Vec::new();
            for zt in &zh_titles {
                let s = to_simplified(zt);
                if !s.is_empty() && !simp_titles.contains(&s) {
                    simp_titles.push(s);
                }
            }
            let want_versioned = VERSION_MARK_RE.is_match(want_title);
            std::thread::scope(|scope| {
                let (tx, rx) = std::sync::mpsc::channel::<Candidate>();
                if let Some(ref zh_a) = zh_artist {
                    if !simp_titles.is_empty() {
                        for src_id in ["kugou", "netease", "qq"] {
                            if !enabled.contains(&src_id) {
                                continue;
                            }
                            let Some(idx) = self.by_id.get(src_id).copied() else { continue };
                            let source = &self.sources[idx];
                            let simp_titles = &simp_titles;
                            let tx = tx.clone();
                            scope.spawn(move || {
                                let budget = BudgetTransport::new(transport, 4500, epoch, &self.cache_epoch);
                                for zt in simp_titles {
                                    if !self.current(epoch) || budget.expired() {
                                        break;
                                    }
                                    let q = Track {
                                        title: zt.clone(),
                                        artist: Some(zh_a.clone()),
                                        duration_ms: track.duration_ms,
                                        ..Default::default()
                                    };
                                    if let Ok(rows) = source.search(&budget, &q, &SourceSearchOptions::default()) {
                                        if let Some(mut cand) = pick_l1_candidate(&rows, zh_a, zt, track.duration_ms, want_versioned) {
                                            stamp_rescued_candidate(&mut cand, src_id, source.as_ref(), track);
                                            let _ = tx.send(cand);
                                            break;
                                        }
                                    }
                                }
                            });
                        }
                    }
                }
                if let Some(ref am_id) = amp_am_id {
                    if has_amlldb {
                        if let Some(idx) = self.by_id.get("amlldb").copied() {
                            let source = &self.sources[idx];
                            let tx = tx.clone();
                            scope.spawn(move || {
                                let budget = BudgetTransport::new(transport, 4000, epoch, &self.cache_epoch);
                                if !self.current(epoch) || budget.expired() {
                                    return;
                                }
                                if let Ok(rows) = crate::providers::amlldb::search_by_am_id(&budget, am_id) {
                                    for mut cand in rows.into_iter().take(2) {
                                        stamp_rescued_candidate(&mut cand, "amlldb", source.as_ref(), track);
                                        let _ = tx.send(cand);
                                    }
                                }
                            });
                        }
                    }
                }
                drop(tx);
                for cand in rx {
                    if !existing.iter().any(|e| e.source == cand.source && e.id == cand.id)
                        && !rescued.iter().any(|e| e.source == cand.source && e.id == cand.id)
                    {
                        rescued.push(cand);
                    }
                }
            });
        }

        if rescued.is_empty() && !title_has_cjk && !existing.iter().any(|c| c.source == "lrclib") {
            let synced_only: Vec<Candidate> = lrc_entries
                .into_iter()
                .filter(|e| {
                    e.extra
                        .as_ref()
                        .and_then(|x| x.get("syncedLyrics"))
                        .and_then(|v| v.as_str())
                        .is_some_and(|s| !s.trim().is_empty())
                        && (has_dur || !VERSION_MARK_RE.is_match(&e.title))
                })
                .collect();
            if let Some(mut cand) = pick_lrclib_entry(&synced_only, &title_vars, &artist_vars, track.duration_ms) {
                if let Some(idx) = self.by_id.get("lrclib").copied() {
                    stamp_rescued_candidate(&mut cand, "lrclib", self.sources[idx].as_ref(), track);
                    rescued.push(cand);
                }
            }
        }

        if !self.current(epoch) {
            return RescueResult { cancelled: true, ..Default::default() };
        }

        if !rescued.is_empty() {
            let probe_budget = BudgetTransport::new(transport, PROBE_TOTAL_BUDGET_MS, epoch, &self.cache_epoch);
            self.probe_round(&probe_budget, track, &mut rescued, epoch);
            rescued.retain(|r| {
                r.probe_failed != Some(true)
                    && r.verified.as_ref().is_some_and(|v| {
                        v.timeline != Some(false) && v.lines.is_none_or(|n| n > 0)
                    })
            });
        }

        if !self.current(epoch) {
            return RescueResult { cancelled: true, ..Default::default() };
        }

        if !rescued.is_empty() {
            let key = track_key(track);
            let mut cache = Self::lock(&self.search_cache);
            let entry = cache.entry(key).or_insert_with(|| CacheEntry {
                list: Vec::new(),
                at_ms: now_ms(),
                probed: true,
            });
            for row in &rescued {
                if !entry.list.iter().any(|c| c.source == row.source && c.id == row.id) {
                    entry.list.push(row.clone());
                }
            }
            evict_search_cache(&mut cache);
        }

        RescueResult {
            injected: rescued,
            zh_artist,
            zh_titles,
            cancelled: false,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::{HttpError, HttpRequest, HttpResponse};
    use serde_json::json;

    fn test_service() -> LyricsService {
        let dir = std::env::temp_dir().join(format!(
            "oly_rescue_test_{}_{}",
            std::process::id(),
            now_ms()
        ));
        LyricsService::new(dir, Arc::new(|| json!({})), Arc::new(|_| {}))
    }

    struct RescueMockTransport;
    impl Transport for RescueMockTransport {
        fn send(&self, req: &HttpRequest) -> Result<HttpResponse, HttpError> {
            let body = if req.url.contains("mobilecdn.kugou.com/api/v3/search/song") {
                if req.url.contains("Kenshi") || req.url.contains("Yonezu") {
                    json!({
                        "data": {
                            "info": [
                                { "songname": "Lemon", "singername": "米津玄師", "duration": 255, "hash": "h1" },
                                { "songname": "アイネクライネ", "singername": "米津玄師", "duration": 288, "hash": "h2" },
                                { "songname": "馬と鹿", "singername": "米津玄師", "duration": 265, "hash": "h3" }
                            ]
                        }
                    })
                    .to_string()
                } else {
                    json!({ "data": { "info": [] } }).to_string()
                }
            } else if req.url.contains("music.163.com/api/search/get/web") {
                json!({
                    "result": {
                        "songs": [
                            { "id": 1, "name": "Lemon", "artists": [{ "name": "米津玄師" }], "duration": 255000 },
                            { "id": 2, "name": "ピースサイン", "artists": [{ "name": "米津玄師" }], "duration": 238000 },
                            { "id": 3, "name": "パプリカ", "artists": [{ "name": "米津玄師" }], "duration": 211000 }
                        ]
                    }
                })
                .to_string()
            } else {
                return Err(HttpError::Transport("blocked in unit test".into()));
            };
            Ok(HttpResponse {
                status: 200,
                content_type: "application/json".into(),
                body: body.into_bytes(),
            })
        }
    }

    #[test]
    fn kana_filter_blocks_japanese_kanji_artist_false_positive() {
        let _guard = crate::apple_music::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::apple_music::clear_public_cooldown();
        let svc = test_service();
        let track = Track {
            title: "Lemon".into(),
            artist: Some("Kenshi Yonezu".into()),
            duration_ms: Some(255_000.0),
            ..Default::default()
        };
        let res = svc.cross_lang_rescue(&RescueMockTransport, &track, Some("Kenshi Yonezu"), &[], svc.epoch());
        assert_eq!(res.zh_artist, None);
        assert!(res.injected.is_empty());
        crate::apple_music::clear_public_cooldown();
    }

    #[test]
    fn rescue_falls_back_to_netease_explicit_alias_when_amp_is_unreachable() {
        let _guard = crate::apple_music::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::apple_music::clear_public_cooldown();
        struct NeteaseFallbackTransport;
        impl Transport for NeteaseFallbackTransport {
            fn send(&self, req: &HttpRequest) -> Result<HttpResponse, HttpError> {
                let body = if req.url.contains("music.163.com/api/cloudsearch/pc") {
                    json!({
                        "result": {
                            "songs": [{
                                "id": 4242,
                                "name": "江南",
                                "ar": [{ "name": "林俊杰", "alias": ["JJ Lin"] }],
                                "alia": ["River South"],
                                "tns": [],
                                "dt": 267000
                            }]
                        }
                    })
                    .to_string()
                } else if req.url.contains("music.163.com/api/search/get/web") {
                    if req.url.contains("JJ") {
                        json!({
                            "result": {
                                "songs": [
                                    { "id": 1, "name": "江南", "artists": [{ "name": "林俊杰" }], "duration": 267000 },
                                    { "id": 2, "name": "曹操", "artists": [{ "name": "林俊杰" }], "duration": 240000 },
                                    { "id": 3, "name": "修炼爱情", "artists": [{ "name": "林俊杰" }], "duration": 287000 }
                                ]
                            }
                        })
                        .to_string()
                    } else {
                        json!({
                            "result": {
                                "songs": [
                                    { "id": 4242, "name": "江南", "artists": [{ "name": "林俊杰" }], "duration": 267000 }
                                ]
                            }
                        })
                        .to_string()
                    }
                } else if req.url.contains("music.163.com/api/song/lyric?id=4242") {
                    json!({
                        "lrc": {
                            "lyric": "[00:10.00]风到这里就是粘\n[00:14.00]粘住过客的思念\n[00:18.00]雨到了这里缠成线\n"
                        }
                    })
                    .to_string()
                } else {
                    return Err(HttpError::Transport("amp/other unreachable".into()));
                };
                Ok(HttpResponse {
                    status: 200,
                    content_type: "application/json".into(),
                    body: body.into_bytes(),
                })
            }
        }

        let svc = test_service();
        let track = Track {
            title: "River South".into(),
            artist: Some("JJ Lin".into()),
            duration_ms: Some(267_200.0),
            ..Default::default()
        };
        let res = svc.cross_lang_rescue(&NeteaseFallbackTransport, &track, Some("JJ Lin"), &[], svc.epoch());
        assert_eq!(res.zh_artist.as_deref(), Some("林俊杰"));
        assert!(res.zh_titles.iter().any(|t| t == "江南"), "zh_titles={:?}", res.zh_titles);
        assert!(
            res.injected.iter().any(|c| c.source == "netease" && c.id == "4242"),
            "injected={:?}",
            res.injected
        );
        crate::apple_music::clear_public_cooldown();
    }

    #[test]
    fn rescue_amp_two_step_also_hits_amlldb_by_am_id() {
        let _guard = crate::apple_music::TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        crate::apple_music::clear_public_cooldown();
        crate::apple_music::invalidate_developer_token();

        let fake_jwt = format!(
            "eyJ0eXAiOiJKV1QiLCJhbGciOiJFUzI1NiIsImtpZCI6IldlYlBsYXlLaWQifQ.{}.{}",
            "F".repeat(40),
            "G".repeat(40)
        );
        struct AmpAndAmlldbTransport(String);
        impl Transport for AmpAndAmlldbTransport {
            fn send(&self, req: &HttpRequest) -> Result<HttpResponse, HttpError> {
                let body = if req.url.contains("/us/browse") {
                    r#"<html><script src="/assets/index~resc1.js"></script></html>"#.to_string()
                } else if req.url.contains("/assets/index~resc1.js") {
                    format!(r#"const t="{}";"#, self.0)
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
                                        "durationInMillis": 215000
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
                                "name": "告白气球",
                                "artistName": "周杰伦"
                            }
                        }]
                    })
                    .to_string()
                } else if req.url.contains("api.amllhub.bikonoo.com/api/v1/search-lyrics") {
                    json!([{
                        "file": "1721456393.ttml",
                        "title": "告白气球",
                        "titles": ["告白气球", "Love Confession"],
                        "artist": "周杰伦",
                        "artists": ["周杰伦", "Jay Chou"],
                        "amIds": ["1721456393"]
                    }])
                    .to_string()
                } else if req.url.contains("raw-lyrics/1721456393.ttml") {
                    r#"<tt><body><div><p begin="00:10.000" end="00:12.000"><span begin="00:10.000" end="00:12.000">塞纳河畔</span></p><p begin="00:13.000" end="00:15.000"><span begin="00:13.000" end="00:15.000">左岸的咖啡</span></p><p begin="00:16.000" end="00:18.000"><span begin="00:16.000" end="00:18.000">我手一杯</span></p></div></body></tt>"#.to_string()
                } else {
                    return Ok(HttpResponse {
                        status: 404,
                        content_type: String::new(),
                        body: Vec::new(),
                    });
                };
                Ok(HttpResponse {
                    status: 200,
                    content_type: "application/json".into(),
                    body: body.into_bytes(),
                })
            }
        }

        let svc = test_service();
        let track = Track {
            title: "Love Confession".into(),
            artist: Some("Jay Chou".into()),
            duration_ms: Some(215_000.0),
            ..Default::default()
        };
        let res = svc.cross_lang_rescue(
            &AmpAndAmlldbTransport(fake_jwt),
            &track,
            Some("Jay Chou"),
            &[],
            svc.epoch(),
        );
        assert_eq!(res.zh_artist.as_deref(), Some("周杰伦"));
        assert!(res.zh_titles.iter().any(|t| t == "告白气球"));
        assert!(
            res.injected.iter().any(|c| c.source == "amlldb" && c.id == "1721456393.ttml"),
            "expected AMLLDB amId rescue hit, got {:?}",
            res.injected
        );
        crate::apple_music::clear_public_cooldown();
    }
}
