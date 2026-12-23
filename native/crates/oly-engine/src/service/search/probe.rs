use std::collections::BTreeMap;

use crate::doc::{ScoredCandidate, build_doc};
use crate::net::Transport;
use crate::translate::has_foreign_lyrics;
use crate::types::{Candidate, MatchInfo, Track, Verified};

use super::super::{
    BudgetTransport, LyricsService, PROBE_BUDGET_MS, PROBE_TOTAL_BUDGET_MS, ProbeOutcome,
    has_timeline, raw_lyrics,
};
use super::{is_definitive, is_timeout};

impl LyricsService {
    /// Verify up to three candidates per source. Returns whether the round was
    /// authoritative (`probed`), i.e. no soft failure forced a retry next time.
    pub fn probe_round(&self, transport: &dyn Transport, _track: &Track, list: &mut Vec<Candidate>, epoch: u64) -> bool {
        let mut groups: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (index, row) in list.iter().enumerate() {
            groups.entry(row.source.clone()).or_default().push(index);
        }
        if groups.len() > 1 {
            let shared_budget = BudgetTransport::new(transport, PROBE_TOTAL_BUDGET_MS, epoch, &self.cache_epoch);
            let mut batches = std::thread::scope(|scope| {
                let jobs: Vec<_> = groups.values().map(|indices| {
                    let mut rows: Vec<_> = indices.iter().map(|i| list[*i].clone()).collect();
                    let budget = &shared_budget;
                    scope.spawn(move || {
                        let ok = self.probe_round(budget, _track, &mut rows, epoch);
                        (rows, ok)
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
            if !self.current(epoch) {
                return false;
            }
            let ok = batches.iter().all(|(_, ok)| *ok);
            let by_key: BTreeMap<_, _> = batches
                .drain(..)
                .flat_map(|(rows, _)| rows)
                .map(|c| ((c.source.clone(), c.id.clone()), c))
                .collect();
            *list = list
                .iter()
                .filter_map(|c| by_key.get(&(c.source.clone(), c.id.clone())).cloned())
                .collect();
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
                let budget = BudgetTransport::new(transport, per_probe_ms, epoch, &self.cache_epoch);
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
                        best.match_info = Some(MatchInfo {
                            score: 0.0,
                            percent: row.percent.unwrap_or(0.0),
                        });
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
            let sample = outcomes
                .iter()
                .find(|outcome| outcome.soft)
                .and_then(|outcome| outcome.error.clone());
            (self.log)(&format!(
                "探测：可用源 {ok} / 软失败源 {soft} / 确认不可用源 {dead}（候选 {} 条）{}",
                list.len(),
                sample.map(|text| format!(" 例：{text}")).unwrap_or_default()
            ));
        }
        soft == 0
    }
}
