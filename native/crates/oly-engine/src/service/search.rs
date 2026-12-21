use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::doc::{build_doc, ScoredCandidate};
use crate::identity::identity_gate;
use crate::matching::score_candidate;
use crate::net::Transport;
use crate::providers::SearchOptions as SourceSearchOptions;
use crate::strings::{primary_artist, title_variants, track_key};
use crate::translate::has_foreign_lyrics;
use crate::types::{Candidate, MatchInfo, Track, Verified};

use super::disk_cache::evict_search_cache;
use super::{
    BudgetTransport, CacheEntry, DEFINITIVE_PROBE_FAIL, LyricsService, MAX_CANDIDATES,
    PROBE_BUDGET_MS, PROBE_TOTAL_BUDGET_MS, ProbeOutcome, RescueResult,
    SEARCH_CACHE_EMPTY_TTL_MS, SEARCH_CACHE_TTL_MS, SearchFlags, SearchResult,
    VARIANT_CANDIDATES_PER_SOURCE, has_timeline, now_ms, raw_lyrics,
};

impl LyricsService {
    pub fn search_all(&self, transport: &dyn Transport, track: &Track, flags: SearchFlags) -> SearchResult {
        self.search_all_at(transport, track, flags, self.epoch())
    }

    /// A queued caller supplies its original epoch; never adopt a newer
    /// generation after a track switch between scheduling and execution.
    pub fn search_all_at(&self, transport: &dyn Transport, track: &Track, flags: SearchFlags, epoch: u64) -> SearchResult {
        self.search_all_with_progress(transport,track,flags,epoch,&mut |_|{})
    }

    fn run_source_search(
        &self,
        transport: &dyn Transport,
        id: &'static str,
        track: &Track,
        variants: &[String],
        flags: SearchFlags,
        epoch: u64,
    ) -> (String, Vec<Candidate>, bool, bool) {
        let Some(index) = self.by_id.get(id).copied() else {
            return (id.to_string(), Vec::new(), true, false);
        };
        let source = &self.sources[index];
        let budget = BudgetTransport::new(transport, source.search_budget_ms(), epoch, &self.cache_epoch);
        let mut rows = Vec::new();
        let mut seen = BTreeSet::new();
        let mut transport_failed = false;
        for variant in variants {
            if !self.current(epoch) || budget.expired() {
                break;
            }
            let mut query = track.clone();
            query.title = variant.clone();
            match source.search(&budget, &query, &SourceSearchOptions { keep_plain: flags.keep_plain }) {
                Ok(candidates) => {
                    // Score and identity-gate every candidate returned by the provider
                    // (typically 12-20 rows) before truncating to top-K, so an original
                    // version ranked #7..#20 behind remixes/other tracks is never dropped.
                    for mut row in candidates {
                        if !seen.insert(row.id.clone()) {
                            continue;
                        }
                        if !identity_gate(&row, track) {
                            continue;
                        }
                        row.source = id.to_string();
                        row.source_name = Some(source.name().to_string());
                        let score = score_candidate(track, &row);
                        row.percent = Some(score.percent);
                        row.match_info = Some(MatchInfo {
                            score: score.score,
                            percent: score.percent,
                        });
                        row.cap_word = Some(source.supports().word);
                        row.cap_trans = Some(source.supports().trans);
                        rows.push(row);
                    }
                }
                Err(error) => {
                    let is_net = matches!(
                        error,
                        crate::providers::ProviderError::Http(crate::net::HttpError::Transport(_))
                    );
                    (self.log)(&format!("{} 搜索失败：{error}", source.name()));
                    if is_net && rows.is_empty() {
                        transport_failed = true;
                        break;
                    }
                }
            }
            if rows.len() >= VARIANT_CANDIDATES_PER_SOURCE
                && rows.iter().any(|r| r.percent.unwrap_or(0.0) >= 90.0)
            {
                break;
            }
        }
        rows.sort_by(|a, b| {
            b.match_info
                .map(|m| m.score)
                .unwrap_or(0.0)
                .partial_cmp(&a.match_info.map(|m| m.score).unwrap_or(0.0))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        rows.truncate(VARIANT_CANDIDATES_PER_SOURCE);
        let probed = if !self.current(epoch) || (transport_failed && rows.is_empty()) {
            false
        } else {
            let probe_total_ms = PROBE_TOTAL_BUDGET_MS.max(source.probe_budget_ms());
            let probe_budget = BudgetTransport::new(transport, probe_total_ms, epoch, &self.cache_epoch);
            self.probe_round(&probe_budget, track, &mut rows, epoch)
        };
        (id.to_string(), rows, probed, transport_failed)
    }

    fn try_cached_search(
        &self,
        transport: &dyn Transport,
        key: &str,
        track: &Track,
        flags: SearchFlags,
        epoch: u64,
        progress: &mut dyn FnMut(&[Candidate]),
    ) -> Option<SearchResult> {
        if flags.force {
            return None;
        }
        let mut entry = Self::lock(&self.search_cache).get(key).cloned()?;
        let ttl = if entry.list.is_empty() {
            SEARCH_CACHE_EMPTY_TTL_MS
        } else {
            SEARCH_CACHE_TTL_MS
        };
        let fresh = now_ms() - entry.at_ms < ttl;
        // `restart` refuses an empty cached answer: that is exactly the
        // "every source says nothing" state a manual refresh overrides.
        let refused = flags.restart && entry.list.is_empty();
        if !fresh || refused {
            return None;
        }
        self.rescore(track, &mut entry.list);
        let threshold = self.threshold();
        let needs_reprobe = {
            let mut best_unprobed: BTreeMap<&str, (f64, f64)> = BTreeMap::new();
            let mut best_verified: BTreeMap<&str, f64> = BTreeMap::new();
            for c in &entry.list {
                let score = c.match_info.map(|m| m.score).unwrap_or(0.0);
                let pct = c.match_info.map(|m| m.percent).or(c.percent).unwrap_or(0.0);
                if c.verified.is_some() && c.probe_failed != Some(true) {
                    let e = best_verified.entry(c.source.as_str()).or_insert(f64::NEG_INFINITY);
                    if score > *e {
                        *e = score;
                    }
                } else if c.verified.is_none() && c.probe_failed != Some(true) {
                    let e = best_unprobed.entry(c.source.as_str()).or_insert((f64::NEG_INFINITY, 0.0));
                    if score > e.0 {
                        *e = (score, pct);
                    }
                }
            }
            best_unprobed.into_iter().any(|(src, (u_score, u_pct))| {
                u_pct >= threshold && best_verified.get(src).is_none_or(|&v_score| u_score > v_score)
            })
        };
        let mut probed = entry.probed;
        if !probed || needs_reprobe {
            entry.list.sort_by(|a, b| {
                let left = b.match_info.map(|m| m.score).unwrap_or(0.0);
                let right = a.match_info.map(|m| m.score).unwrap_or(0.0);
                left.partial_cmp(&right).unwrap_or(std::cmp::Ordering::Equal)
            });
            probed = self.probe_round(transport, track, &mut entry.list, epoch);
            if !self.current(epoch) {
                return Some(SearchResult { cancelled: true, ..Default::default() });
            }
        }
        let policy = self.sort_policy();
        crate::crosslang::mark_language_mismatches(track, &mut entry.list);
        entry.list.sort_by(|a, b| crate::picker::cand_sort_with(a, b, &policy));
        let list = entry.list.clone();
        progress(&list);
        self.store(key, entry, probed);
        let state = self.publish(key, "ready", Some(list), None, None);
        Some(SearchResult {
            list: state.list,
            probed,
            cancelled: false,
            cached: true,
            offline: false,
        })
    }

    fn finalize_search(
        &self,
        key: &str,
        track: &Track,
        mut out: Vec<Candidate>,
        completed: Vec<String>,
        all_probed: bool,
        offline: bool,
        epoch: u64,
    ) -> SearchResult {
        if !self.current(epoch) {
            return SearchResult { cancelled: true, ..Default::default() };
        }
        out.sort_by(|a, b| {
            let left = b.match_info.map(|m| m.score).unwrap_or(0.0);
            let right = a.match_info.map(|m| m.score).unwrap_or(0.0);
            left.partial_cmp(&right).unwrap_or(std::cmp::Ordering::Equal)
        });
        out.truncate(MAX_CANDIDATES);
        let mut list: Vec<Candidate> = out.into_iter().filter(|row| identity_gate(row, track)).collect();
        self.publish(key, "probing", Some(list.clone()), None, None);
        if !self.current(epoch) {
            return SearchResult { cancelled: true, ..Default::default() };
        }
        let policy = self.sort_policy();
        crate::crosslang::mark_language_mismatches(track, &mut list);
        list.sort_by(|a, b| crate::picker::cand_sort_with(a, b, &policy));
        let entry = CacheEntry {
            list: list.clone(),
            at_ms: now_ms(),
            probed: all_probed,
        };
        self.store(key, entry, all_probed);
        self.publish(key, "ready", Some(list.clone()), Some(completed), None);
        SearchResult { list, probed: all_probed, cancelled: false, cached: false, offline }
    }

    /// Live playback may install a verified answer while other sources are still responding.
    pub fn search_all_with_progress(&self, transport: &dyn Transport, track: &Track, flags: SearchFlags, epoch: u64, progress: &mut dyn FnMut(&[Candidate])) -> SearchResult {
        if !self.current(epoch) { return SearchResult { cancelled: true, ..Default::default() }; }
        let key = track_key(track);
        if let Some(hit) = self.try_cached_search(transport, &key, track, flags, epoch, progress) {
            return hit;
        }

        self.publish(&key, "searching", Some(Vec::new()), Some(Vec::new()), None);
        let mut out: Vec<Candidate> = Vec::new();
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut completed: Vec<String> = Vec::new();
        let ids = self.enabled_ids();
        let variants = title_variants(&track.title);
        let mut all_probed = true;
        let mut network_failures: usize = 0;
        let total_sources = ids.len();

        std::thread::scope(|scope| {
            let (sender, receiver) = std::sync::mpsc::channel();
            for id in &ids {
                if !self.by_id.contains_key(id) { continue; }
                let id = *id;
                let variants = &variants;
                let sender = sender.clone();
                scope.spawn(move || {
                    let _ = sender.send(self.run_source_search(transport, id, track, variants, flags, epoch));
                });
            }
            drop(sender);
            for (id, rows, probed, transport_failed) in receiver {
                if !self.current(epoch) { continue; }
                if transport_failed && rows.is_empty() {
                    network_failures += 1;
                }
                for row in rows {
                    if seen.insert(format!("{id}\u{1}{}", row.id)) { out.push(row); }
                }
                completed.push(id);
                all_probed &= probed;
                progress(&out);
                self.publish(&key, "searching", Some(identity_sorted(track, &out)), Some(completed.clone()), None);
            }
        });
        let offline = total_sources > 0 && network_failures == total_sources && out.is_empty();
        self.finalize_search(&key, track, out, completed, all_probed, offline, epoch)
    }

    /// Non-blocking live variant of `search_all_with_progress`: spawns detached
    /// provider threads and polls `epoch` every 25 ms so a track switch or
    /// metadata update returns immediately instead of waiting for slow HTTP calls.
    pub fn search_all_live(
        self: &Arc<Self>,
        transport: &Arc<dyn Transport>,
        track: &Track,
        flags: SearchFlags,
        epoch: u64,
        progress: &mut dyn FnMut(&[Candidate]),
    ) -> SearchResult {
        if !self.current(epoch) { return SearchResult { cancelled: true, ..Default::default() }; }
        let key = track_key(track);
        if let Some(hit) = self.try_cached_search(transport.as_ref(), &key, track, flags, epoch, progress) {
            return hit;
        }

        self.publish(&key, "searching", Some(Vec::new()), Some(Vec::new()), None);
        let mut out: Vec<Candidate> = Vec::new();
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let mut completed: Vec<String> = Vec::new();
        let ids = self.enabled_ids();
        let variants = Arc::new(title_variants(&track.title));
        let mut all_probed = true;
        let mut network_failures: usize = 0;
        let total_sources = ids.len();

        let (sender, receiver) = std::sync::mpsc::channel();
        for id in &ids {
            if !self.by_id.contains_key(id) { continue; }
            let id = *id;
            let svc = Arc::clone(self);
            let http = Arc::clone(transport);
            let track_cloned = track.clone();
            let variants_cloned = Arc::clone(&variants);
            let sender = sender.clone();
            let _ = std::thread::Builder::new()
                .name(format!("lyric-src-{id}"))
                .spawn(move || {
                    if !svc.current(epoch) {
                        return;
                    }
                    let res = svc.run_source_search(
                        http.as_ref(),
                        id,
                        &track_cloned,
                        &variants_cloned,
                        flags,
                        epoch,
                    );
                    let _ = sender.send(res);
                });
        }
        drop(sender);

        loop {
            if !self.current(epoch) {
                return SearchResult { cancelled: true, ..Default::default() };
            }
            match receiver.recv_timeout(std::time::Duration::from_millis(25)) {
                Ok((id, rows, probed, transport_failed)) => {
                    if !self.current(epoch) {
                        return SearchResult { cancelled: true, ..Default::default() };
                    }
                    if transport_failed && rows.is_empty() {
                        network_failures += 1;
                    }
                    for row in rows {
                        if seen.insert(format!("{id}\u{1}{}", row.id)) { out.push(row); }
                    }
                    completed.push(id);
                    all_probed &= probed;
                    progress(&out);
                    self.publish(&key, "searching", Some(identity_sorted(track, &out)), Some(completed.clone()), None);
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        let offline = total_sources > 0 && network_failures == total_sources && out.is_empty();
        self.finalize_search(&key, track, out, completed, all_probed, offline, epoch)
    }

    /// Raw free-text search across enabled sources for the manual search page:
    /// passes `raw_query` verbatim as the title, skips cache/memory/thresholds/
    /// duration filtering, and only deduplicates by `(source, id)`.
    pub fn search_raw_live(
        self: &Arc<Self>,
        transport: &Arc<dyn Transport>,
        raw_query: &str,
        epoch: u64,
        progress: &mut dyn FnMut(&[Candidate]),
    ) -> (Vec<Candidate>, bool) {
        if !self.current(epoch) {
            return (Vec::new(), true);
        }
        let q = raw_query.trim();
        if q.is_empty() {
            return (Vec::new(), false);
        }
        let raw_track = Track {
            title: q.to_string(),
            ..Default::default()
        };
        let mut out: Vec<Candidate> = Vec::new();
        let mut seen: BTreeSet<String> = BTreeSet::new();
        let ids = self.enabled_ids();
        let (sender, receiver) = std::sync::mpsc::channel();
        for id in &ids {
            let Some(index) = self.by_id.get(id).copied() else {
                continue;
            };
            let id = *id;
            let svc = Arc::clone(self);
            let http = Arc::clone(transport);
            let track_cloned = raw_track.clone();
            let sender = sender.clone();
            let _ = std::thread::Builder::new()
                .name(format!("lyric-raw-{id}"))
                .spawn(move || {
                    if !svc.current(epoch) {
                        return;
                    }
                    let source = &svc.sources[index];
                    let budget = BudgetTransport::new(
                        http.as_ref(),
                        source.search_budget_ms(),
                        epoch,
                        &svc.cache_epoch,
                    );
                    let opts = SourceSearchOptions { keep_plain: true };
                    let mut rows = source.search(&budget, &track_cloned, &opts).unwrap_or_default();
                    for row in &mut rows {
                        row.source = id.to_string();
                        row.source_name = Some(source.name().to_string());
                        row.cap_word = Some(source.supports().word);
                        row.cap_trans = Some(source.supports().trans);
                    }
                    let _ = sender.send((id, rows));
                });
        }
        drop(sender);
        loop {
            if !self.current(epoch) {
                return (out, true);
            }
            match receiver.recv_timeout(std::time::Duration::from_millis(25)) {
                Ok((id, rows)) => {
                    if !self.current(epoch) {
                        return (out, true);
                    }
                    for mut row in rows {
                        if row.source.is_empty() {
                            row.source = id.to_string();
                        }
                        if seen.insert(format!("{}\u{1}{}", row.source, row.id)) {
                            out.push(row);
                        }
                    }
                    progress(&out);
                }
                Err(std::sync::mpsc::RecvTimeoutError::Timeout) => continue,
                Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
            }
        }
        (out, false)
    }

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
        let _ = std::thread::Builder::new()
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
            });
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
                                        cand.source = src_id.to_string();
                                        cand.source_name = Some(source.name().to_string());
                                        cand.cap_word = Some(source.supports().word);
                                        cand.cap_trans = Some(source.supports().trans);
                                        cand.rescue = Some(true);
                                        let score = score_candidate(track, &cand);
                                        cand.percent = Some(score.percent);
                                        cand.match_info = Some(MatchInfo {
                                            score: score.score,
                                            percent: score.percent,
                                        });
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
                    let source = &self.sources[idx];
                    cand.source = "lrclib".to_string();
                    cand.source_name = Some(source.name().to_string());
                    cand.cap_word = Some(source.supports().word);
                    cand.cap_trans = Some(source.supports().trans);
                    cand.rescue = Some(true);
                    let score = score_candidate(track, &cand);
                    cand.percent = Some(score.percent);
                    cand.match_info = Some(MatchInfo {
                        score: score.score,
                        percent: score.percent,
                    });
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

    fn store(&self, key: &str, entry: CacheEntry, _probed: bool) {
        let mut cache = Self::lock(&self.search_cache);
        cache.insert(key.to_string(), entry);
        evict_search_cache(&mut cache);
    }

    // ---------------------------------------------------------------- probe ---

    /// Verify up to three candidates per source. Returns whether the round was
    /// authoritative (`probed`), i.e. no soft failure forced a retry next time.
    pub fn probe_round(&self, transport: &dyn Transport, _track: &Track, list: &mut Vec<Candidate>, epoch: u64) -> bool {
        let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (index, row) in list.iter().enumerate() {
            groups.entry(row.source.clone()).or_default().push(index);
        }
        if groups.len()>1 {
            let shared_budget = BudgetTransport::new(transport, PROBE_TOTAL_BUDGET_MS, epoch, &self.cache_epoch);
            let mut batches=std::thread::scope(|scope| {
                let jobs:Vec<_>=groups.values().map(|indices| {
                    let mut rows:Vec<_>=indices.iter().map(|i|list[*i].clone()).collect();
                    let budget = &shared_budget;
                    scope.spawn(move || {
                        let ok=self.probe_round(budget,_track,&mut rows,epoch);(rows,ok)
                    })
                }).collect();
                jobs.into_iter().map(|job| match job.join() {
                    Ok(batch) => batch,
                    Err(_) => {
                        log::error!("[lyrics] probe worker thread panicked; degrading batch");
                        (Vec::new(), false)
                    }
                }).collect::<Vec<_>>()
            });
            if !self.current(epoch){return false;}
            let ok=batches.iter().all(|(_,ok)|*ok);
            let by_key:BTreeMap<_,_>=batches.drain(..).flat_map(|(rows,_)|rows).map(|c|((c.source.clone(),c.id.clone()),c)).collect();
            *list=list.iter().filter_map(|c|by_key.get(&(c.source.clone(),c.id.clone())).cloned()).collect();
            return ok;
        }
        let mut outcomes: Vec<ProbeOutcome> = Vec::new();
        for (source, indices) in &groups {
            if !self.current(epoch) {
                return false;
            }
            if !self.by_id.contains_key(source.as_str()) {
                continue;
            }
            let mut outcome = ProbeOutcome::of(source);
            let try_indices: Vec<usize> = indices.iter().copied().take(3).collect();
            if let Some(first) = try_indices.first() {
                list[*first].best_of_source = Some(true);
            }
            let per_probe_ms = self
                .by_id
                .get(source.as_str())
                .map(|&idx| self.sources[idx].probe_budget_ms())
                .unwrap_or(PROBE_BUDGET_MS);
            let mut verified_rows: Vec<(String, Verified)> = Vec::new();
            for index in &try_indices {
                let row = list[*index].clone();
                if let Some(verified) = row.verified.clone().filter(|_| row.probe_failed != Some(true)) {
                    verified_rows.push((row.id.clone(), verified));
                    if row.resolved_duration_ms().is_some() {
                        break;
                    }
                    continue;
                }
                let budget=BudgetTransport::new(transport,per_probe_ms,epoch,&self.cache_epoch);
                match self.fetch_lyrics(&budget, source, &row) {
                    Ok(result) => {
                        if !self.current(epoch) {
                            outcome.cancelled = true;
                            break;
                        }
                        if !has_timeline(&result.raw) {
                            outcome.bad_ids.push(row.id.clone());
                            continue;
                        }
                        let mut best = row.clone();
                        best.match_info = Some(MatchInfo { score: 0.0, percent: row.percent.unwrap_or(0.0) });
                        let doc = build_doc(
                            &ScoredCandidate { id: source.clone(), best },
                            &raw_lyrics(&result),
                        );
                        let Some(doc) = doc else {
                            outcome.bad_ids.push(row.id.clone());
                            continue;
                        };
                        if doc.instrumental {
                            let verified = Verified {
                                word: Some(false),
                                trans: Some(false),
                                bg: Some(false),
                                lines: Some(1),
                                timeline: Some(true),
                                first_ms: Some(0.0),
                                foreign: Some(false),
                                script: None,
                            };
                            verified_rows.push((row.id.clone(), verified));
                            break;
                        }
                        if doc.lines.len() < 3 {
                            outcome.bad_ids.push(row.id.clone());
                            continue;
                        }
                        let first_ms = doc.lines.first().map(|line| line.start as f64).unwrap_or(0.0);
                        let has_bg = doc.has_background
                            || doc.lines.iter().any(|l| {
                                l.bg.is_some()
                                    || l.bg_words.as_ref().is_some_and(|w| !w.is_empty())
                            });
                        let texts: Vec<String> = doc.lines.iter().map(|l| l.text.clone()).collect();
                        let verified = Verified {
                            word: Some(doc.has_word_level),
                            trans: Some(doc.has_translation),
                            bg: Some(has_bg),
                            lines: Some(doc.lines.len() as i64),
                            timeline: Some(true),
                            first_ms: Some(first_ms),
                            foreign: Some(has_foreign_lyrics(&texts)),
                            script: crate::crosslang::detect_lyrics_script(&texts).map(str::to_string),
                        };
                        verified_rows.push((row.id.clone(), verified));
                        if row.resolved_duration_ms().is_some() {
                            break;
                        }
                    }
                    Err(error) => {
                        let message = error.to_string();
                        if is_timeout(&message) {
                            outcome.timed_out = true;
                            break;
                        }
                        if is_definitive(&message) {
                            outcome.bad_ids.push(row.id.clone());
                            continue;
                        }
                        outcome.soft = true;
                        if outcome.error.is_none() {
                            outcome.error = Some(message);
                        }
                        continue;
                    }
                }
            }
            if let Some((id, verified)) = verified_rows.first().cloned() {
                outcome.id = Some(id);
                outcome.verified = Some(verified);
                outcome.extra_verified = verified_rows.into_iter().skip(1).collect();
            } else if outcome.soft || outcome.timed_out {
                outcome.id = indices.first().map(|index| list[*index].id.clone());
            } else {
                outcome.failed = true;
                outcome.id = indices.first().map(|index| list[*index].id.clone());
            }
            outcomes.push(outcome);
        }

        let mut ok = 0;
        let mut soft = 0;
        let mut dead = 0;
        for outcome in &outcomes {
            if outcome.cancelled {
                return false;
            }
            for bad in &outcome.bad_ids {
                if let Some(row) = list.iter_mut().find(|row| row.source == outcome.source && &row.id == bad) {
                    row.probe_failed = Some(true);
                }
            }
            for (id, verified) in &outcome.extra_verified {
                if let Some(row) = list.iter_mut().find(|row| row.source == outcome.source && &row.id == id) {
                    row.verified = Some(verified.clone());
                }
            }
            let Some(id) = outcome.id.as_ref() else {
                continue;
            };
            if let Some(row) = list.iter_mut().find(|row| row.source == outcome.source && &row.id == id) {
                if outcome.failed {
                    row.probe_failed = Some(true);
                } else if let Some(verified) = outcome.verified.clone() {
                    row.verified = Some(verified);
                } else if outcome.timed_out {
                    row.probe_timed_out = Some(true);
                    row.probe_error = outcome.error.clone();
                } else if outcome.soft {
                    row.probe_error = outcome
                        .error
                        .clone()
                        .or_else(|| Some("验证未完成".to_string()));
                }
            }
            if outcome.verified.is_some() {
                ok += 1;
            } else if outcome.soft {
                soft += 1;
            } else if outcome.failed {
                dead += 1;
            }
        }
        if soft > 0 || ok == 0 {
            let sample = outcomes.iter().find(|outcome| outcome.soft).and_then(|outcome| outcome.error.clone());
            (self.log)(&format!(
                "探测：可用源 {ok} / 软失败源 {soft} / 确认不可用源 {dead}（候选 {} 条）{}",
                list.len(),
                sample.map(|text| format!(" 例：{text}")).unwrap_or_default()
            ));
        }
        soft == 0
    }
}

/// `identityGate` applied to the whole pool, sorted by score.
fn identity_sorted(track: &Track, out: &[Candidate]) -> Vec<Candidate> {
    let mut list: Vec<Candidate> = out.iter().filter(|row| identity_gate(row, track)).cloned().collect();
    list.sort_by(|a, b| {
        let left = b.match_info.map(|m| m.score).unwrap_or(0.0);
        let right = a.match_info.map(|m| m.score).unwrap_or(0.0);
        left.partial_cmp(&right).unwrap_or(std::cmp::Ordering::Equal)
    });
    list
}

/// The same song by title + artist, and by duration when both sides know it.
/// A namesake cover technically yields lyrics; inserting it would be a different
/// song's text under this title.
pub(super) fn same_song(track: &Track, candidate: &Candidate) -> bool {
    use crate::identity::{artist_ok, title_ok};
    if candidate.title.is_empty() || !title_ok(&candidate.title, &track.title, None) {
        return false;
    }
    let artists = candidate.artist_list().unwrap_or_default();
    if !artist_ok(&artists, &primary_artist(track)) {
        return false;
    }
    let duration = track.duration_ms.unwrap_or(0.0);
    let candidate_duration = candidate.resolved_duration_ms().unwrap_or(0.0);
    if duration > 0.0 && candidate_duration > 0.0 {
        return (candidate_duration - duration).abs() <= 8000.0;
    }
    candidate.percent.unwrap_or(0.0) >= 95.0
}


pub(super) fn is_timeout(message: &str) -> bool {
    message.contains("超时") || message.to_lowercase().contains("timeout")
}

pub(super) fn is_definitive(message: &str) -> bool {
    static RE: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(&format!("(?i){DEFINITIVE_PROBE_FAIL}")).expect("probe fail regex"));
    RE.is_match(message)
}
