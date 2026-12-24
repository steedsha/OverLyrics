use std::collections::BTreeSet;
use std::sync::Arc;

use crate::matching::score_candidate;
use crate::net::Transport;
use crate::providers::{LyricsSource, SearchOptions as SourceSearchOptions};
use crate::strings::{primary_artist, title_variants, track_key};
use crate::types::{Candidate, MatchInfo, Track};

use super::super::disk_cache::evict_search_cache;
use super::super::{BudgetTransport, CacheEntry, LyricsService, PROBE_TOTAL_BUDGET_MS, RescueResult, now_ms};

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
        use crate::crosslang::{
            CJK_RE, VERSION_MARK_RE, artist_name_variants, chinese_artist_pinyin_variants,
            consensus_chinese_artist, extract_chinese_titles, pick_l1_candidate, pick_lrclib_entry,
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
        let has_rev_source = ["kugou", "netease"]
            .iter()
            .any(|id| enabled.contains(id) && self.by_id.contains_key(id));
        let can_resolve_l1 = has_cjk_target && (zh_artist_preset.is_some() || has_rev_source);
        let can_fallback_lrclib = !title_has_cjk
            && !existing.iter().any(|c| c.source == "lrclib")
            && enabled.contains(&"lrclib")
            && self.by_id.contains_key("lrclib");
        if !can_resolve_l1 && !can_fallback_lrclib {
            return RescueResult::default();
        }

        let mut rev_artist_lists: Vec<Vec<String>> = Vec::new();
        let mut lrc_entries: Vec<Candidate> = Vec::new();

        std::thread::scope(|scope| {
            let (tx_rev, rx_rev) = std::sync::mpsc::channel::<Vec<Vec<String>>>();
            let (tx_lrc, rx_lrc) = std::sync::mpsc::channel::<Vec<Candidate>>();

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
                                let names: Vec<String> = rows
                                    .into_iter()
                                    .take(5)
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
            for entries in rx_lrc {
                lrc_entries.extend(entries);
            }
        });

        if !self.current(epoch) {
            return RescueResult { cancelled: true, ..Default::default() };
        }

        let zh_artist = zh_artist_preset.or_else(|| consensus_chinese_artist(&rev_artist_lists));
        let mut zh_titles = if title_has_cjk {
            vec![want_title.to_string()]
        } else {
            extract_chinese_titles(
                &lrc_entries,
                &title_vars,
                zh_artist.as_deref(),
                track.duration_ms,
                require_strict_lrclib_dur,
            )
        };
        // Songs whose official title is English even on Chinese services (e.g.
        // "Mojito" by Jay Chou / "Lemon" by Kenshi Yonezu): once we resolved a
        // CJK artist name from a Latin artist, try the original title too.
        if zh_titles.is_empty() && zh_artist.is_some() && raw_latin_artist.is_some() {
            for tv in title_vars.iter().take(2) {
                if !tv.trim().is_empty() && !zh_titles.contains(tv) {
                    zh_titles.push(tv.clone());
                }
            }
        }

        (self.log)(&format!(
            "跨语言救援：[{}] {} -> 中文歌手「{}」，中文歌名候选 {:?}",
            want_title,
            mapped_artist,
            zh_artist.as_deref().unwrap_or("无"),
            zh_titles
        ));

        let mut rescued: Vec<Candidate> = Vec::new();
        if let Some(ref zh_a) = zh_artist {
            if !zh_titles.is_empty() {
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
