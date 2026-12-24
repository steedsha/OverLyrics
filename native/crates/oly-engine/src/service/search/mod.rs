use std::collections::{BTreeMap, BTreeSet};
use std::sync::Arc;

use crate::identity::identity_gate;
use crate::matching::score_candidate;
use crate::net::Transport;
use crate::providers::SearchOptions as SourceSearchOptions;
use crate::strings::{primary_artist, title_variants, track_key};
use crate::types::{Candidate, MatchInfo, Track};

use super::disk_cache::evict_search_cache;
use super::{
    BudgetTransport, CacheEntry, DEFINITIVE_PROBE_FAIL, LyricsService, MAX_CANDIDATES,
    PROBE_TOTAL_BUDGET_MS, SEARCH_CACHE_EMPTY_TTL_MS, SEARCH_CACHE_TTL_MS, SearchFlags,
    SearchResult, VARIANT_CANDIDATES_PER_SOURCE, now_ms,
};

mod probe;
mod rescue;

impl LyricsService {
    pub fn search_all(&self, transport: &dyn Transport, track: &Track, flags: SearchFlags) -> SearchResult {
        self.search_all_at(transport, track, flags, self.epoch())
    }

    /// A queued caller supplies its original epoch; never adopt a newer
    /// generation after a track switch between scheduling and execution.
    pub fn search_all_at(&self, transport: &dyn Transport, track: &Track, flags: SearchFlags, epoch: u64) -> SearchResult {
        self.search_all_with_progress(transport, track, flags, epoch, &mut |_| {})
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
        sort_by_match_score(&mut rows);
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
            sort_by_match_score(&mut entry.list);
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
        sort_by_match_score(&mut out);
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
            if let Err(err) = std::thread::Builder::new()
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
                })
            {
                log::warn!("failed to spawn lyric search thread for {id}: {err}");
            }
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
            if let Err(err) = std::thread::Builder::new()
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
                    let mut rows = match source.search(&budget, &track_cloned, &opts) {
                        Ok(rows) => rows,
                        Err(err) => {
                            log::debug!("manual search failed on {id}: {err}");
                            Vec::new()
                        }
                    };
                    for row in &mut rows {
                        row.source = id.to_string();
                        row.source_name = Some(source.name().to_string());
                        row.cap_word = Some(source.supports().word);
                        row.cap_trans = Some(source.supports().trans);
                    }
                    let _ = sender.send((id, rows));
                })
            {
                log::warn!("failed to spawn manual lyric search thread for {id}: {err}");
            }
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

    fn store(&self, key: &str, entry: CacheEntry, _probed: bool) {
        let mut cache = Self::lock(&self.search_cache);
        cache.insert(key.to_string(), entry);
        evict_search_cache(&mut cache);
    }
}

fn sort_by_match_score(rows: &mut [Candidate]) {
    rows.sort_by(|a, b| {
        let left = b.match_info.map(|m| m.score).unwrap_or(0.0);
        let right = a.match_info.map(|m| m.score).unwrap_or(0.0);
        left.partial_cmp(&right).unwrap_or(std::cmp::Ordering::Equal)
    });
}

/// `identityGate` applied to the whole pool, sorted by score.
fn identity_sorted(track: &Track, out: &[Candidate]) -> Vec<Candidate> {
    let mut list: Vec<Candidate> = out.iter().filter(|row| identity_gate(row, track)).cloned().collect();
    sort_by_match_score(&mut list);
    list
}

/// The same song by title + artist, and by duration when both sides know it.
/// A namesake cover technically yields lyrics; inserting it would be a different
/// song's text under this title.
pub(in crate::service) fn same_song(track: &Track, candidate: &Candidate) -> bool {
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

pub(in crate::service) fn is_timeout(message: &str) -> bool {
    message.contains("超时") || message.to_lowercase().contains("timeout")
}

pub(in crate::service) fn is_definitive(message: &str) -> bool {
    static RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
        regex::Regex::new(&format!("(?i){DEFINITIVE_PROBE_FAIL}")).expect("probe fail regex")
    });
    RE.is_match(message)
}
