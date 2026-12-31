use oly_contracts::LyricDoc;
use oly_engine::{
    net::Transport,
    service::{LyricsService, SearchFlags},
    types::{Candidate, Track},
};
use std::sync::{Arc, Condvar, Mutex};

fn candidate_percent_value(c: &Candidate) -> Option<f64> {
    c.match_info
        .map(|m| m.percent)
        .or(c.percent)
        .filter(|p| p.is_finite())
}

fn is_qualified_pick(c: &Candidate, track: &Track, threshold: f64) -> bool {
    let pct_ok = c.rescue == Some(true)
        || candidate_percent_value(c).is_some_and(|p| p >= threshold);
    if !pct_ok {
        return false;
    }
    if let (Some(song_ms), Some(cand_ms)) = (
        track.duration_ms.filter(|d| d.is_finite() && *d > 0.0),
        c.resolved_duration_ms(),
    ) {
        if (cand_ms - song_ms).abs() > 8000.0 {
            return false;
        }
    }
    true
}

fn candidate_match_band(c: &Candidate) -> u8 {
    match candidate_percent_value(c) {
        Some(p) if p < 85.0 => 1,
        _ => 0,
    }
}

/// Late collection upgrades when a candidate is qualified over an unqualified
/// pick, enters the high-match band, has a strictly higher content tier, or
/// outranks the current pick within the same tier.
fn prefer_progressive_pick_with(
    current: Option<Candidate>,
    incoming: Option<Candidate>,
    track: &Track,
    threshold: f64,
    policy: &oly_engine::picker::SortPolicy,
) -> Option<Candidate> {
    match (current, incoming) {
        (Some(current), Some(incoming)) => {
            let cur_ok = is_qualified_pick(&current, track, threshold);
            let inc_ok = is_qualified_pick(&incoming, track, threshold);
            if !cur_ok && inc_ok {
                return Some(incoming);
            }
            if cur_ok && !inc_ok {
                return Some(current);
            }
            if policy.tier_preference == oly_engine::picker::TierPreference::SourceOrder {
                return if oly_engine::picker::cand_sort_with(&incoming, &current, policy)
                    == std::cmp::Ordering::Less
                {
                    Some(incoming)
                } else {
                    Some(current)
                };
            }
            let cur_band = candidate_match_band(&current);
            let inc_band = candidate_match_band(&incoming);
            if inc_band < cur_band {
                return Some(incoming);
            }
            if inc_band > cur_band {
                return Some(current);
            }
            let cur_ord = oly_engine::picker::group_order_with(&current, policy.tier_preference);
            let inc_ord = oly_engine::picker::group_order_with(&incoming, policy.tier_preference);
            if inc_ord < cur_ord {
                Some(incoming)
            } else if inc_ord > cur_ord {
                Some(current)
            } else if oly_engine::picker::cand_sort_with(&incoming, &current, policy)
                == std::cmp::Ordering::Less
                || candidate_percent_value(&incoming).unwrap_or(0.0)
                    >= candidate_percent_value(&current).unwrap_or(0.0) + 15.0
            {
                Some(incoming)
            } else {
                Some(current)
            }
        }
        (_, Some(incoming)) => Some(incoming),
        (current, None) => current,
    }
}

fn reconcile_candidate_metadata(cand: &Candidate, pool: &[Candidate]) -> Candidate {
    let mut merged = cand.clone();
    if let Some(fresh) = pool.iter().find(|r| r.source == cand.source && r.id == cand.id) {
        merged.percent = fresh.percent;
        merged.match_info = fresh.match_info;
        if fresh.duration_ms.is_some() {
            merged.duration_ms = fresh.duration_ms;
        }
        if fresh.duration_sec.is_some() {
            merged.duration_sec = fresh.duration_sec;
        }
    }
    merged
}

#[allow(dead_code)]
#[cfg(test)]
pub(super) fn prefer_progressive_pick(
    current: Option<Candidate>,
    incoming: Option<Candidate>,
    track: &Track,
    threshold: f64,
) -> Option<Candidate> {
    prefer_progressive_pick_with(
        current,
        incoming,
        track,
        threshold,
        &oly_engine::picker::SortPolicy::default(),
    )
}

pub struct SearchAnswer {
    pub selected:Option<(String,String)>,
    pub failed_pick: Option<(String, String)>,
    pub provider:String,
    pub generation: u64,
    epoch: u64,
    pub auto_picked: bool,
    pub manual: bool,
    pub is_raw_search: bool,
    pub searching: bool,
    pub candidates: Vec<Candidate>,
    pub doc: Option<LyricDoc>,
    pub error: String,
}
struct Job {
    generation: u64,
    epoch: u64,
    track: Track,
    candidate: Option<Candidate>,
    raw_query: Option<String>,
}
#[derive(Default)]
struct Pending {
    job: Option<Job>,
    promote: Option<(Track, String, String)>,
    stop: bool,
}
/// One in-flight request and one replaceable pending job. Dropping the view
/// signals shutdown; a currently blocked HTTP call exits on its own timeout.
pub fn resolve_track_artist_alias(config: &serde_json::Value, track: &Track) -> Track {
    let Some(aliases) = config
        .get("lyrics")
        .and_then(|l| l.get("artistAliases"))
        .and_then(|v| v.as_object())
    else {
        return track.clone();
    };
    let primary = oly_engine::strings::primary_artist(track);
    let raw = primary.trim();
    if raw.is_empty() {
        return track.clone();
    }
    let mapped = aliases.iter().find_map(|(k, v)| {
        let key = k.trim();
        let val = v.as_str().unwrap_or("").trim();
        if !key.is_empty() && !val.is_empty() && key.eq_ignore_ascii_case(raw) {
            Some(val.to_string())
        } else {
            None
        }
    });
    if let Some(mapped) = mapped {
        let mut out = track.clone();
        out.artist = Some(mapped.clone());
        out.artists = Some(vec![mapped]);
        out
    } else {
        track.clone()
    }
}

pub struct SearchWorker {
    service: Arc<LyricsService>,
    config: Option<Arc<oly_core::config::ConfigStore>>,
    pending: Arc<(Mutex<Pending>, Condvar)>,
    answer: Arc<Mutex<Option<SearchAnswer>>>,
}
impl SearchWorker {
    pub fn start(service: Arc<LyricsService>, transport: Arc<dyn Transport>) -> Self {
        Self::start_inner(service, transport, None)
    }
    pub fn start_with_config(
        service: Arc<LyricsService>,
        transport: Arc<dyn Transport>,
        config: Arc<oly_core::config::ConfigStore>,
    ) -> Self {
        Self::start_inner(service, transport, Some(config))
    }
    fn start_inner(
        service: Arc<LyricsService>,
        transport: Arc<dyn Transport>,
        config: Option<Arc<oly_core::config::ConfigStore>>,
    ) -> Self {
        let pending = Arc::new((Mutex::new(Pending::default()), Condvar::new()));
        let answer = Arc::new(Mutex::new(None));
        let (tasks, out, engine, worker_cfg) =
            (pending.clone(), answer.clone(), service.clone(), config.clone());
        std::thread::Builder::new()
            .name("lyrics-live".into())
            .spawn(move || {
                let config = worker_cfg;
                loop {
                    let (job, promote) = {
                        let (lock, wake) = &*tasks;
                        let mut p = lock.lock().unwrap_or_else(|e| e.into_inner());
                        while p.job.is_none() && p.promote.is_none() && !p.stop {
                            p = wake.wait(p).unwrap_or_else(|e| e.into_inner());
                        }
                        if p.stop {
                            break;
                        }
                        (p.job.take(), p.promote.take())
                    };
                    if let Some((track, source, id)) = promote {
                        let resolved = config
                            .as_ref()
                            .map(|c| resolve_track_artist_alias(&c.get(), &track))
                            .unwrap_or(track);
                        engine.promote_source_memory(&resolved, &source, &id);
                    }
                    let Some(mut job) = job else {
                        continue;
                    };
                    let raw_artist = oly_engine::strings::primary_artist(&job.track);
                    if let Some(c) = config.as_ref() {
                        job.track = resolve_track_artist_alias(&c.get(), &job.track);
                    }
                    if engine.epoch() != job.epoch {
                        continue;
                    }
                    if let Some(raw_q) = job.raw_query {
                        let mut progress = |list: &[Candidate]| {
                            if engine.epoch() == job.epoch {
                                *out.lock().unwrap_or_else(|e| e.into_inner()) = Some(SearchAnswer {
                                    generation: job.generation,
                                    epoch: job.epoch,
                                    auto_picked: false,
                                    manual: false,
                                    is_raw_search: true,
                                    searching: true,
                                    provider: String::new(),
                                    selected: None,
                                    failed_pick: None,
                                    candidates: list.to_vec(),
                                    doc: None,
                                    error: String::new(),
                                });
                            }
                        };
                        let (raw_rows, cancelled) =
                            engine.search_raw_live(&transport, &raw_q, job.epoch, &mut progress);
                        if !cancelled && engine.epoch() == job.epoch {
                            *out.lock().unwrap_or_else(|e| e.into_inner()) = Some(SearchAnswer {
                                generation: job.generation,
                                epoch: job.epoch,
                                auto_picked: false,
                                manual: false,
                                is_raw_search: true,
                                searching: false,
                                provider: String::new(),
                                selected: None,
                                failed_pick: None,
                                candidates: raw_rows,
                                doc: None,
                                error: String::new(),
                            });
                        }
                        continue;
                    }
                    let mut rows = Vec::new();
                    let manual = job.candidate.is_some();
                    let threshold = engine.threshold();
                    let policy = engine.sort_policy();
                    let mut delivered_pick: Option<Candidate> = None;
                    let mut cached_doc_on_screen = false;
                    let mut cached_doc_loaded: Option<oly_contracts::lyrics::LyricDoc> = None;
                    let mut remembered_hit_locked = false;
                    let pick = if let Some(c) = job.candidate {
                        Some(c)
                    } else {
                        let remembered_pref = engine.remembered_preference(&job.track);
                        let remembered = remembered_pref
                            .as_ref()
                            .filter(|(_, _, is_manual)| *is_manual)
                            .map(|(s, c, _)| (s.clone(), c.clone()));
                        if let Some((ref source, Some(ref cached_cand), is_manual)) = remembered_pref {
                            if let Some(value) = engine.load_cached_doc(&job.track, source, &cached_cand.id) {
                                let provider = value.get("provider").and_then(|v| v.as_str()).unwrap_or(source).to_string();
                                let id = value.get("id").and_then(|v| v.as_str()).unwrap_or(&cached_cand.id).to_string();
                                if let Ok(doc) = serde_json::from_value::<oly_contracts::lyrics::LyricDoc>(value) {
                                    let mut actual_pick = cached_cand.clone();
                                    actual_pick.id = id.clone();
                                    if actual_pick.verified.is_none() {
                                        actual_pick.verified = Some(verified_from_lyric_doc(&doc));
                                    }
                                    if !is_manual {
                                        let rescored = oly_engine::matching::score_candidate(&job.track, &actual_pick);
                                        actual_pick.percent = Some(rescored.percent);
                                        actual_pick.match_info = Some(oly_engine::types::MatchInfo {
                                            score: rescored.score,
                                            percent: rescored.percent,
                                        });
                                    }
                                    delivered_pick = Some(actual_pick.clone());
                                    cached_doc_on_screen = true;
                                    cached_doc_loaded = Some(doc.clone());
                                    remembered_hit_locked = is_manual;
                                    if engine.epoch() == job.epoch {
                                        *out.lock().unwrap_or_else(|e| e.into_inner()) = Some(SearchAnswer {
                                            generation: job.generation,
                                            epoch: job.epoch,
                                            auto_picked: !is_manual,
                                            manual: false,
                                            is_raw_search: false,
                                            searching: true,
                                            provider,
                                            selected: Some((source.clone(), id)),
                                            failed_pick: None,
                                            candidates: vec![actual_pick],
                                            doc: Some(doc),
                                            error: String::new(),
                                        });
                                    }
                                }
                            }
                        }
                        if !cached_doc_on_screen {
                            if let Some((source, id, value)) = engine.load_any_cached_doc(&job.track) {
                                let provider = value
                                    .get("provider")
                                    .and_then(|v| v.as_str())
                                    .unwrap_or(&source)
                                    .to_string();
                                let doc_match_percent = value
                                    .get("matchPercent")
                                    .and_then(|v| v.as_f64())
                                    .filter(|p| p.is_finite() && *p > 0.0);
                                if let Ok(doc) = serde_json::from_value::<oly_contracts::lyrics::LyricDoc>(value) {
                                    let doc_dur_ms = (doc.duration_sec.is_finite() && doc.duration_sec > 0.0)
                                        .then_some(doc.duration_sec * 1000.0);
                                    let duration_ok = match (
                                        job.track.duration_ms.filter(|d| d.is_finite() && *d > 0.0),
                                        doc_dur_ms,
                                    ) {
                                        (Some(song_ms), Some(cand_ms)) => (cand_ms - song_ms).abs() <= 8000.0,
                                        _ => true,
                                    };
                                    if duration_ok {
                                        let verified = verified_from_lyric_doc(&doc);
                                        let actual_pick = Candidate {
                                            source: source.clone(),
                                            id: id.clone(),
                                            title: if doc.title.trim().is_empty() {
                                                job.track.title.clone()
                                            } else {
                                                doc.title.clone()
                                            },
                                            artist: if doc.artist.trim().is_empty() {
                                                job.track.artist.clone()
                                            } else {
                                                Some(doc.artist.clone())
                                            },
                                            duration_sec: (doc.duration_sec.is_finite() && doc.duration_sec > 0.0)
                                                .then_some(doc.duration_sec),
                                            duration_ms: doc_dur_ms,
                                            percent: doc_match_percent,
                                            verified: Some(verified),
                                            ..Default::default()
                                        };
                                        delivered_pick = Some(actual_pick.clone());
                                        cached_doc_on_screen = true;
                                        cached_doc_loaded = Some(doc.clone());
                                        if engine.epoch() == job.epoch {
                                            *out.lock().unwrap_or_else(|e| e.into_inner()) = Some(SearchAnswer {
                                                generation: job.generation,
                                                epoch: job.epoch,
                                                auto_picked: true,
                                                manual: false,
                                                is_raw_search: false,
                                                searching: true,
                                                provider,
                                                selected: Some((source, id)),
                                                failed_pick: None,
                                                candidates: vec![actual_pick],
                                                doc: Some(doc),
                                                error: String::new(),
                                            });
                                        }
                                    }
                                }
                            }
                        }
                        let mut progress = |pool: &[Candidate]| {
                            if engine.epoch() != job.epoch || remembered_hit_locked {
                                return;
                            }
                            let best_by_tier = oly_engine::arbiter::judge_with_policy(
                                pool,
                                &job.track,
                                threshold,
                                &policy,
                            )
                            .pick;
                            let candidate = if let Some((source, old)) = &remembered {
                                let rem = pool
                                    .iter()
                                    .find(|c| {
                                        &c.source == source
                                            && old.as_ref().is_none_or(|old| old.id == c.id)
                                            && c.verified.is_some()
                                            && c.probe_failed != Some(true)
                                    })
                                    .cloned();
                                match (&delivered_pick, rem, best_by_tier) {
                                    // Manual pick always takes highest priority once found.
                                    (_, Some(r), _) => Some(r),
                                    (None, None, best) => best,
                                    (Some(_), None, _) => None,
                                }
                            } else {
                                best_by_tier
                            };
                            let Some(candidate) = candidate else { return; };
                            let is_remembered_hit = remembered.as_ref().is_some_and(|(s, o)| {
                                s == &candidate.source && o.as_ref().is_none_or(|old| old.id == candidate.id)
                            });
                            if !is_remembered_hit && !is_qualified_pick(&candidate, &job.track, threshold) {
                                return;
                            }
                            if !is_remembered_hit {
                                if let Some(cur) = delivered_pick.as_ref() {
                                    let reconciled = reconcile_candidate_metadata(cur, pool);
                                    let winner = prefer_progressive_pick_with(
                                        Some(reconciled),
                                        Some(candidate.clone()),
                                        &job.track,
                                        threshold,
                                        &policy,
                                    );
                                    let upgraded = winner.as_ref().is_some_and(|w| {
                                        w.source == candidate.source
                                            && w.id == candidate.id
                                            && (w.source != cur.source || w.id != cur.id)
                                    });
                                    if !upgraded {
                                        return;
                                    }
                                }
                            }
                            let auto_picked = !is_remembered_hit;
                            let chosen = engine.use_candidate(
                                transport.as_ref(),
                                &job.track,
                                &candidate.source,
                                &candidate,
                                job.epoch,
                                auto_picked,
                                false,
                            );
                            if chosen.stale || !chosen.ok {
                                return;
                            }
                            if let Some(value) = chosen.doc {
                                let provider = value.get("provider").and_then(|v| v.as_str()).unwrap_or(&candidate.source).to_string();
                                let id = value.get("id").and_then(|v| v.as_str()).unwrap_or(&candidate.id).to_string();
                                if let Ok(doc) = serde_json::from_value::<oly_contracts::lyrics::LyricDoc>(value) {
                                    let verified = verified_from_lyric_doc(&doc);
                                    let mut actual_pick = candidate.clone();
                                    actual_pick.id = id.clone();
                                    actual_pick.verified = Some(verified.clone());
                                    actual_pick.probe_failed = None;
                                    actual_pick.probe_timed_out = None;
                                    actual_pick.probe_error = None;
                                    let mut snap_candidates = pool.to_vec();
                                    if let Some(existing) = snap_candidates
                                        .iter_mut()
                                        .find(|c| c.source == actual_pick.source && c.id == actual_pick.id)
                                    {
                                        existing.verified = Some(verified);
                                        existing.probe_failed = None;
                                        existing.probe_timed_out = None;
                                        existing.probe_error = None;
                                    } else {
                                        snap_candidates.push(actual_pick.clone());
                                    }
                                    delivered_pick = Some(actual_pick);
                                    cached_doc_on_screen = false;
                                    if is_remembered_hit {
                                        remembered_hit_locked = true;
                                    }
                                    if engine.epoch() == job.epoch {
                                        *out.lock().unwrap_or_else(|e| e.into_inner()) = Some(SearchAnswer {
                                            generation: job.generation,
                                            epoch: job.epoch,
                                            auto_picked,
                                            manual: false,
                                            is_raw_search: false,
                                            searching: true,
                                            provider,
                                            selected: Some((candidate.source, id)),
                                            failed_pick: None,
                                            candidates: snap_candidates,
                                            doc: Some(doc),
                                            error: String::new(),
                                        });
                                    }
                                }
                            }
                        };
                        let found = engine.search_all_live(&transport, &job.track, SearchFlags::default(), job.epoch, &mut progress);
                        if found.cancelled || engine.epoch() != job.epoch {
                            continue;
                        }
                        rows = found.list;
                        let initial_judge = oly_engine::arbiter::judge_with_policy(&rows, &job.track, threshold, &policy);
                        let needs_rescue = !found.offline
                            && initial_judge.best_grade < oly_engine::arbiter::GRADE_WORD
                            && (!oly_engine::crosslang::CJK_RE.is_match(&job.track.title)
                                || !oly_engine::crosslang::CJK_RE.is_match(&raw_artist));
                        if needs_rescue {
                            let rescue = engine.cross_lang_rescue_live(
                                &transport,
                                &job.track,
                                Some(&raw_artist),
                                &rows,
                                job.epoch,
                            );
                            if rescue.cancelled || engine.epoch() != job.epoch {
                                continue;
                            }
                            if !rescue.injected.is_empty() {
                                for r in rescue.injected {
                                    if !rows.iter().any(|e| e.source == r.source && e.id == r.id) {
                                        rows.push(r);
                                    }
                                }
                                oly_engine::crosslang::mark_language_mismatches(&job.track, &mut rows);
                                rows.sort_by(|a, b| oly_engine::picker::cand_sort_with(a, b, &policy));
                            }
                        }
                        let remembered = engine
                            .remembered_preference(&job.track)
                            .filter(|(_, _, is_manual)| *is_manual)
                            .map(|(s, c, _)| (s, c));
                        let rem = remembered.as_ref().and_then(|(source, old)| {
                            rows.iter()
                                .find(|c| {
                                    &c.source == source
                                        && old.as_ref().is_none_or(|o| o.id == c.id)
                                        && c.probe_failed != Some(true)
                                })
                                .cloned()
                                .or_else(|| {
                                    delivered_pick.as_ref().filter(|d| {
                                        &d.source == source
                                            && old.as_ref().is_none_or(|o| o.id == d.id)
                                    }).cloned()
                                })
                        });
                        let judged = oly_engine::arbiter::judge_with_policy(&rows, &job.track, threshold, &policy).pick;
                        // Manual pick always wins over automatic arbitration.
                        match (rem, judged) {
                            (Some(r), _) => Some(r),
                            (None, j) => j,
                        }
                    };
                    let pick = if manual || remembered_hit_locked {
                        pick
                    } else {
                        let delivered = delivered_pick
                            .as_ref()
                            .map(|d| reconcile_candidate_metadata(d, &rows));
                        match (&delivered, &pick) {
                            (Some(d), Some(p)) if d.source == p.source && d.id == p.id => Some(d.clone()),
                            (Some(d), Some(p)) => prefer_progressive_pick_with(Some(d.clone()), Some(p.clone()), &job.track, threshold, &policy),
                            (None, Some(p)) => Some(p.clone()),
                            (Some(d), None) if cached_doc_on_screen || rows.iter().any(|r| r.source == d.source && r.id == d.id) => Some(d.clone()),
                            _ => prefer_progressive_pick_with(None, pick, &job.track, threshold, &policy),
                        }
                    };
                    let mut provider = String::new();
                    let mut selected = None;
                    let mut failed_pick = None;
                    let remembered_after = engine
                        .remembered_preference(&job.track)
                        .filter(|(_, _, is_manual)| *is_manual)
                        .map(|(s, c, _)| (s, c));
                    let auto_picked = !manual
                        && match (&remembered_after, &pick) {
                            (Some((s, o)), Some(p)) => {
                                s != &p.source || o.as_ref().is_some_and(|old| old.id != p.id)
                            }
                            _ => remembered_after.is_none(),
                        };
                    let (doc, error) = if let Some(c) = pick {
                        let same_cached_as_delivered = !manual
                            && cached_doc_on_screen
                            && delivered_pick
                                .as_ref()
                                .is_some_and(|d| d.source == c.source && d.id == c.id);
                        if same_cached_as_delivered {
                            if let Some(existing) = rows.iter_mut().find(|r| r.source == c.source && r.id == c.id) {
                                if existing.verified.is_none() && c.verified.is_some() {
                                    existing.verified = c.verified.clone();
                                    existing.probe_failed = None;
                                    existing.probe_timed_out = None;
                                    existing.probe_error = None;
                                }
                            } else {
                                rows.push(c.clone());
                            }
                            if auto_picked {
                                engine.seed_auto_pick_memory(&job.track, &c.source, &c);
                            }
                            selected = Some((c.source.clone(), c.id.clone()));
                            provider = c.source.clone();
                            (
                                cached_doc_loaded.take().or_else(|| {
                                    engine
                                        .load_cached_doc(&job.track, &c.source, &c.id)
                                        .and_then(|v| serde_json::from_value(v).ok())
                                }),
                                String::new(),
                            )
                        } else {
                            let chosen = engine.use_candidate(
                                transport.as_ref(),
                                &job.track,
                                &c.source,
                                &c,
                                job.epoch,
                                auto_picked,
                                manual,
                            );
                            if chosen.stale {
                                continue;
                            }
                            match chosen.doc {
                                Some(value) if chosen.ok => {
                                    let chosen_id = value.get("id").and_then(|v| v.as_str()).unwrap_or(&c.id).to_string();
                                    selected = Some((c.source.clone(), chosen_id.clone()));
                                    provider = value.get("provider").and_then(|v| v.as_str()).unwrap_or(&c.source).to_string();
                                    match serde_json::from_value::<oly_contracts::lyrics::LyricDoc>(value) {
                                        Ok(doc) => {
                                            let verified = verified_from_lyric_doc(&doc);
                                            if let Some(existing) = rows
                                                .iter_mut()
                                                .find(|r| r.source == c.source && r.id == chosen_id)
                                            {
                                                existing.verified = Some(verified);
                                                existing.probe_failed = None;
                                                existing.probe_timed_out = None;
                                                existing.probe_error = None;
                                            } else {
                                                let mut kept = c.clone();
                                                kept.id = chosen_id;
                                                kept.verified = Some(verified);
                                                kept.probe_failed = None;
                                                kept.probe_timed_out = None;
                                                kept.probe_error = None;
                                                rows.push(kept);
                                            }
                                            (Some(doc), String::new())
                                        }
                                        Err(e) => (None, format!("歌词格式错误：{e}")),
                                    }
                                }
                                _ => {
                                    if manual {
                                        failed_pick = Some((c.source.clone(), c.id.clone()));
                                    } else if let Some(prev) = delivered_pick.as_ref() {
                                        if !rows.iter().any(|r| r.source == prev.source && r.id == prev.id) {
                                            rows.push(prev.clone());
                                        }
                                    }
                                    (None, chosen.error)
                                }
                            }
                        }
                    } else {
                        (
                            None,
                            if !manual && rows.is_empty() && delivered_pick.is_none() {
                                "离线模式".into()
                            } else {
                                "未找到匹配歌词".into()
                            },
                        )
                    };
                    if engine.epoch() == job.epoch {
                        *out.lock().unwrap_or_else(|e| e.into_inner()) = Some(SearchAnswer {
                            generation: job.generation,
                            epoch: job.epoch,
                            auto_picked,
                            manual,
                            is_raw_search: false,
                            searching: false,
                            provider,
                            selected,
                            failed_pick,
                            candidates: rows,
                            doc,
                            error,
                        });
                    }
                }
            })
            .expect("start lyric worker");
        Self {
            service,
            config,
            pending,
            answer,
        }
    }
}

fn verified_from_lyric_doc(doc: &oly_contracts::lyrics::LyricDoc) -> oly_engine::types::Verified {
    if doc.instrumental {
        return oly_engine::types::Verified {
            word: Some(false),
            trans: Some(false),
            bg: Some(false),
            lines: Some(1),
            timeline: Some(true),
            first_ms: Some(0.0),
            foreign: Some(false),
            script: None,
        };
    }
    let word = doc
        .lines
        .iter()
        .any(|l| l.words.iter().any(|w| w.start.is_some() && w.end.is_some()));
    let trans_lines = doc.lines.iter().filter(|l| !l.trans.trim().is_empty()).count();
    let trans = oly_engine::doc::has_substantial_translation(doc.lines.len(), trans_lines);
    let bg = doc
        .lines
        .iter()
        .any(|l| l.bg.is_some() || !l.bg_words.is_empty());
    let first_ms = doc.lines.first().and_then(|l| l.start).unwrap_or(0) as f64;
    let texts: Vec<String> = doc.lines.iter().map(|l| l.text.clone()).collect();
    oly_engine::types::Verified {
        word: Some(word),
        trans: Some(trans),
        bg: Some(bg),
        lines: Some(doc.lines.len() as i64),
        timeline: Some(true),
        first_ms: Some(first_ms),
        foreign: Some(oly_engine::translate::has_foreign_lyrics(&texts)),
        script: oly_engine::crosslang::detect_lyrics_script(&texts).map(str::to_string),
    }
}

impl SearchWorker {
    pub fn clear_cache(&self) {
        self.service.clear_search_cache();
    }

    pub fn trim_idle(&self) {
        self.service.trim_idle_caches();
    }

    pub fn clear_source_memory(&self) -> usize {
        self.service.clear_source_memory()
    }

    pub fn forget_track_cache_ref(&self, track: &Track) {
        let resolved = self
            .config
            .as_ref()
            .map(|c| resolve_track_artist_alias(&c.get(), track))
            .unwrap_or_else(|| track.clone());
        self.service.forget_track_cache_ref(&resolved);
    }

    pub fn request(&self, generation: u64, track: Track, candidate: Option<Candidate>) {
        let epoch = self.service.invalidate();
        *self.answer.lock().unwrap_or_else(|e| e.into_inner()) = None;
        let (lock, wake) = &*self.pending;
        lock.lock().unwrap_or_else(|e| e.into_inner()).job = Some(Job {
            generation,
            epoch,
            track,
            candidate,
            raw_query: None,
        });
        wake.notify_one();
    }
    pub fn request_raw_search(&self, generation: u64, real_track: Track, raw_query: String) {
        let epoch = self.service.invalidate();
        *self.answer.lock().unwrap_or_else(|e| e.into_inner()) = None;
        let (lock, wake) = &*self.pending;
        lock.lock().unwrap_or_else(|e| e.into_inner()).job = Some(Job {
            generation,
            epoch,
            track: real_track,
            candidate: None,
            raw_query: Some(raw_query),
        });
        wake.notify_one();
    }
    pub fn cancel(&self) {
        self.service.invalidate();
        self.pending.0.lock().unwrap_or_else(|e| e.into_inner()).job = None;
        *self.answer.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }
    pub fn promote_pick(&self, track: Track, source: String, id: String) {
        let (lock, wake) = &*self.pending;
        lock.lock().unwrap_or_else(|e| e.into_inner()).promote = Some((track, source, id));
        wake.notify_one();
    }
    pub fn has_result(&self) -> bool {
        self.answer.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }
    pub fn take(&self) -> Option<SearchAnswer> {
        self.answer
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
            .filter(|a| a.epoch == self.service.epoch())
    }
}
impl Drop for SearchWorker {
    fn drop(&mut self) {
        self.cancel();
        self.pending
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .stop = true;
        self.pending.1.notify_one();
    }
}
