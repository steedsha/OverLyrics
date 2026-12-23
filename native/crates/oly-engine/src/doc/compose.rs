//! Cross-source field attachment, word-timing transfer, alignment, and document composition.

use serde::{Deserialize, Serialize};

use super::credits::is_credit_text;
use crate::identity::{artist_ok, title_ok};
use crate::parsers::{is_placeholder, parse_lrc, parse_lyrics};
use crate::types::{AlignStats, BuiltDoc, DocLine, ParsedLine, ParsedLyrics, Track};

/// Which field an attached LRC fills.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Field {
    Trans,
    Roma,
}

impl Field {
    pub(super) fn get(self, line: &ParsedLine) -> Option<&String> {
        match self {
            Self::Trans => line.trans.as_ref(),
            Self::Roma => line.roma.as_ref(),
        }
    }

    pub(super) fn set(self, line: &mut ParsedLine, value: String) {
        match self {
            Self::Trans => line.trans = Some(value),
            Self::Roma => line.roma = Some(value),
        }
    }

    fn get_pair(self, line: &DocLine) -> Option<String> {
        match self {
            Self::Trans => line.trans.clone(),
            Self::Roma => line.roma.clone(),
        }
    }

    fn set_doc(self, line: &mut DocLine, value: String) {
        match self {
            Self::Trans => line.trans = Some(value),
            Self::Roma => line.roma = Some(value),
        }
    }
}

pub(super) fn apply_line_list(lines: &mut [ParsedLine], list: &[String], field: Field) -> bool {
    let slice = if list.len() == lines.len() {
        list
    } else if list.len() > lines.len() {
        let mut off = 0usize;
        while off < list.len() - lines.len() && list[off].trim().is_empty() {
            off += 1;
        }
        let s = &list[off..(off + lines.len()).min(list.len())];
        let usable = s
            .iter()
            .filter(|t| !t.trim().is_empty() && !is_placeholder(t))
            .count();
        if s.len() != lines.len() || usable * 2 < lines.len() {
            return false;
        }
        s
    } else {
        return false;
    };
    for (line, val) in lines.iter_mut().zip(slice.iter()) {
        let v = val.trim();
        if !v.is_empty() && !is_placeholder(v) && field.get(line).is_none() {
            field.set(line, v.to_string());
        }
    }
    true
}

fn norm_text(s: &str) -> String {
    s.chars()
        .filter(|c| c.is_alphanumeric())
        .collect::<String>()
        .to_lowercase()
}

/// Paste another document's `trans`/`roma` onto matching rows.
///
/// Round one requires the source text to match (punctuation ignored); round two
/// accepts a near-identical timestamp, but never for a credit row or a blank
/// row — those have no lyrics text and would steal the first sung line's
/// translation. One donor row may fill at most one target row.
pub fn attach_field(base: &mut BuiltDoc, other: &BuiltDoc, field: Field) {
    let pool: Vec<&DocLine> = other
        .lines
        .iter()
        .filter(|l| match field {
            Field::Trans => l.trans.is_some(),
            Field::Roma => l.roma.is_some(),
        })
        .collect();
    if pool.is_empty() {
        return;
    }
    let pool_norm: Vec<String> = pool.iter().map(|o| norm_text(&o.text)).collect();
    let mut used = vec![false; pool.len()];
    for line in &mut base.lines {
        let already = match field {
            Field::Trans => line.trans.is_some(),
            Field::Roma => line.roma.is_some(),
        };
        if already {
            continue;
        }
        let bt = norm_text(&line.text);
        let mut best: Option<usize> = None;
        let mut diff = f64::INFINITY;
        for (i, o) in pool.iter().enumerate() {
            if used[i] {
                continue;
            }
            let ot = &pool_norm[i];
            if !bt.is_empty()
                && !ot.is_empty()
                && *ot != bt
                && !ot.contains(&bt)
                && !bt.contains(ot.as_str())
            {
                continue;
            }
            let d = (o.start - line.start).unsigned_abs() as f64;
            if d < diff {
                diff = d;
                best = Some(i);
            }
        }
        if let Some(i) = best {
            if diff <= 1500.0 {
                if let Some(value) = field.get_pair(pool[i]) {
                    field.set_doc(line, value);
                    used[i] = true;
                }
                continue;
            }
        }
        if bt.is_empty() || is_credit_text(&line.text) {
            continue;
        }
        for (i, o) in pool.iter().enumerate() {
            if used[i] {
                continue;
            }
            let d = (o.start - line.start).unsigned_abs() as f64;
            if d <= 400.0 && d < diff {
                diff = d;
                best = Some(i);
            }
        }
        if let Some(i) = best {
            if diff <= 400.0 {
                if let Some(value) = field.get_pair(pool[i]) {
                    field.set_doc(line, value);
                    used[i] = true;
                }
            }
        }
    }
}

/// `mergeLrcField` — parse an independent LRC and attach it.
pub fn merge_lrc_field(base: &mut ParsedLyrics, lrc_text: &str, field: Field) -> usize {
    let parsed = parse_lrc(lrc_text).or_else(|| parse_lyrics(lrc_text));
    let Some(parsed) = parsed else {
        return 0;
    };
    let pool: Vec<ParsedLine> = parsed
        .lines
        .into_iter()
        .filter(|l| !l.text.is_empty() && !is_placeholder(&l.text))
        .collect();
    if pool.is_empty() {
        return 0;
    }
    let before = base.lines.iter().filter(|l| field.get(l).is_some()).count();
    let pool_norm: Vec<String> = pool.iter().map(|l| norm_text(&l.text)).collect();
    let mut used = vec![false; pool.len()];
    for line in &mut base.lines {
        if field.get(line).is_some() {
            continue;
        }
        let bt = norm_text(&line.text);
        let line_start = line.start.unwrap_or(0);
        let mut best: Option<usize> = None;
        let mut diff = f64::INFINITY;
        for (i, o) in pool.iter().enumerate() {
            if used[i] {
                continue;
            }
            let ot = &pool_norm[i];
            if !bt.is_empty() && !ot.is_empty() && *ot != bt && !ot.contains(&bt) && !bt.contains(ot.as_str()) {
                continue;
            }
            let d = (o.start.unwrap_or(0) - line_start).unsigned_abs() as f64;
            if d < diff {
                diff = d;
                best = Some(i);
            }
        }
        if let Some(i) = best {
            if diff <= 1500.0 {
                field.set(line, pool[i].text.clone());
                used[i] = true;
                continue;
            }
        }
        if bt.is_empty() || is_credit_text(&line.text) {
            continue;
        }
        for (i, o) in pool.iter().enumerate() {
            if used[i] {
                continue;
            }
            let d = (o.start.unwrap_or(0) - line_start).unsigned_abs() as f64;
            if d <= 400.0 && d < diff {
                diff = d;
                best = Some(i);
            }
        }
        if let Some(i) = best {
            if diff <= 400.0 {
                field.set(line, pool[i].text.clone());
                used[i] = true;
            }
        }
    }
    let after = base.lines.iter().filter(|l| field.get(l).is_some()).count();
    let n = after.saturating_sub(before);
    if n > 0 {
        match field {
            Field::Trans => base.has_translation = true,
            Field::Roma => base.has_romanization = Some(true),
        }
    }
    n
}

/// `attachWords` — move word timings onto rows with matching text.
pub fn attach_words(base: &mut BuiltDoc, other: &BuiltDoc) {
    let pool: Vec<&DocLine> = other
        .lines
        .iter()
        .filter(|l| l.words.as_ref().is_some_and(|w| !w.is_empty()))
        .collect();
    if pool.is_empty() {
        return;
    }
    let pool_norm: Vec<String> = pool.iter().map(|o| norm_text(&o.text)).collect();
    let mut used = vec![false; pool.len()];
    for line in &mut base.lines {
        if line.words.as_ref().is_some_and(|w| !w.is_empty()) {
            continue;
        }
        let bt = norm_text(&line.text);
        if bt.is_empty() {
            continue;
        }
        let mut best: Option<usize> = None;
        let mut diff = f64::INFINITY;
        for (i, o) in pool.iter().enumerate() {
            if used[i] {
                continue;
            }
            let ot = &pool_norm[i];
            if ot.is_empty() || (*ot != bt && !ot.contains(&bt) && !bt.contains(ot.as_str())) {
                continue;
            }
            let d = (o.start - line.start).unsigned_abs() as f64;
            if d < diff {
                diff = d;
                best = Some(i);
            }
        }
        let Some(i) = best else { continue };
        if diff > 1500.0 {
            continue;
        }
        used[i] = true;
        let donor = pool[i];
        let words = donor.words.as_deref().unwrap_or_default();
        let Some(first) = words.first() else { continue };
        let Some(last) = words.last() else { continue };
        let w0 = first.start.unwrap_or(0);
        let w1 = last.end.or(last.start).unwrap_or(w0);
        let span = (w1 - w0).max(1);
        let target = line.end.unwrap_or(line.start) - line.start;
        let k = if target > 0 && (span as f64) > target as f64 * 1.05 {
            (target as f64 / span as f64).max(0.5)
        } else {
            1.0
        };
        line.words = Some(
            words
                .iter()
                .map(|w| crate::types::Word {
                    text: w.text.clone(),
                    start: Some(line.start + (((w.start.unwrap_or(w0) - w0) as f64) * k) as i64),
                    end: Some(line.start + (((w.end.unwrap_or(w0) - w0) as f64) * k) as i64),
                })
                .collect(),
        );
    }
}

/// `transGaps` — row indices that have text but no translation.
pub fn trans_gaps(lines: &[DocLine]) -> Vec<usize> {
    let mut out = Vec::new();
    for (i, l) in lines.iter().enumerate() {
        if l.trans.is_some() {
            continue;
        }
        if !crate::translate::needs_translation(&l.text) {
            continue;
        }
        out.push(i);
    }
    out
}

/// `shouldFillGaps`
pub fn should_fill_gaps(doc: &BuiltDoc, composed_from: bool, translated_by_us: bool) -> bool {
    if !doc.ok || doc.instrumental {
        return false;
    }
    composed_from || !doc.has_translation || translated_by_us
}

/// One composed document, in the exact shape `compose()` returns.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ComposedDoc {
    pub ok: bool,
    pub provider: String,
    pub provider_name: String,
    pub id: String,
    pub title: String,
    pub artist: String,
    pub artists: Vec<String>,
    pub album: String,
    pub duration_sec: f64,
    pub reference: String,
    pub format: String,
    pub timing: String,
    pub lang: String,
    pub match_score: f64,
    pub match_percent: f64,
    pub has_word_level: bool,
    pub has_translation: bool,
    pub translation_source: Option<String>,
    pub has_romanization: bool,
    pub has_background: bool,
    pub duet: bool,
    pub instrumental: bool,
    pub used_sources: Vec<String>,
    pub manual: bool,
    pub timing_shift_ms: i64,
    pub timing_nudged: i64,
    pub timing_shift_from: Option<String>,
    pub align_stats: Option<AlignStats>,
    pub lines: Vec<DocLine>,
    /// `credits` is assigned only when the builder collected names, so an
    /// absent key and an explicit `null` are different answers here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub credits: Option<Vec<String>>,
    pub needs_translation: bool,
    pub errors: Vec<String>,
}

fn coverage(doc: &BuiltDoc, track: &Track) -> f64 {
    let Some(duration) = track.duration_ms.filter(|d| *d > 0.0) else {
        return 0.0;
    };
    let Some(last) = doc.lines.last() else {
        return 0.0;
    };
    let end = last.end.unwrap_or(last.start) as f64;
    (end / duration).min(1.05)
}

fn cover_bonus(c: f64) -> f64 {
    if c >= 0.9 {
        1.5
    } else if c >= 0.75 {
        0.0
    } else {
        -2.0
    }
}

fn rung(doc: &BuiltDoc) -> i64 {
    if doc.has_word_level && doc.has_translation {
        if doc.provider == "amlldb" {
            6
        } else {
            5
        }
    } else if doc.has_word_level {
        4
    } else if doc.has_translation {
        3
    } else {
        1
    }
}

fn shift_line(line: &mut DocLine, d: i64) {
    line.start = (line.start + d).max(0);
    if let Some(end) = line.end {
        line.end = Some((end + d).max(line.start + 200));
    }
    if let Some(words) = line.words.as_mut() {
        for w in words {
            let start = (w.start.unwrap_or(0) + d).max(0);
            w.start = Some(start);
            w.end = Some((w.end.unwrap_or(start) + d).max(start + 30));
        }
    }
}

/// Match rows by normalized text and decide whether the offset is constant
/// enough to shift the whole chart, or has to be nudged row by row.
fn align_lines(base: &mut BuiltDoc, donor: &BuiltDoc) -> AlignStats {
    let pool: Vec<&DocLine> = donor
        .lines
        .iter()
        .filter(|l| !norm_text(&l.text).is_empty() && l.start >= 0)
        .collect();
    if pool.is_empty() || base.lines.is_empty() {
        return AlignStats::default();
    }

    let mut pairs: Vec<(usize, usize, bool)> = Vec::new();
    let mut j = 0usize;
    for i in 0..base.lines.len() {
        let t = norm_text(&base.lines[i].text);
        if t.is_empty() {
            continue;
        }
        for k in j..(j + 4).min(pool.len()) {
            let o = norm_text(&pool[k].text);
            if !o.is_empty() && (o == t || o.contains(&t) || t.contains(&o)) {
                pairs.push((i, k, o == t));
                j = k;
                break;
            }
        }
    }
    if pairs.len() < 4.max((base.lines.len() as f64 * 0.4) as usize) {
        return AlignStats {
            matched: pairs.len(),
            med: 0,
            mad: 0,
        };
    }

    let mut diffs: Vec<i64> = pairs
        .iter()
        .map(|(i, k, _)| pool[*k].start - base.lines[*i].start)
        .collect();
    diffs.sort_unstable();
    let med = diffs[diffs.len() / 2];
    let mad = diffs.iter().map(|d| (d - med).abs()).sum::<i64>() / diffs.len() as i64;

    if med.abs() >= 200 && mad <= 260 {
        for line in &mut base.lines {
            shift_line(line, med);
        }
        return AlignStats {
            matched: pairs.len(),
            med,
            mad,
        };
    }

    for (i, k, exact) in &pairs {
        if !exact {
            continue;
        }
        let d = pool[*k].start - base.lines[*i].start;
        if d.abs() < 200 || d.abs() > 3000 {
            continue;
        }
        let prev = if *i > 0 { base.lines.get(*i - 1).map(|l| l.start) } else { None };
        let next = base.lines.get(*i + 1).map(|l| l.start);
        let ns = base.lines[*i].start + d;
        if prev.is_some_and(|p| ns < p + 150) {
            continue;
        }
        if next.is_some_and(|n| n - ns < 150) {
            continue;
        }
        shift_line(&mut base.lines[*i], d);
    }
    AlignStats {
        matched: pairs.len(),
        med,
        mad,
    }
}

/// A donor may only contribute when it is the same song: title, artist and a
/// duration within eight seconds. Row-level text checks cannot stop a whole
/// document from another song being merged in (a BTS `SWIM` once leaked into a
/// Night Tapes chart this way).
fn donor_ok(base: &BuiltDoc, other: &BuiltDoc) -> bool {
    if !base.title.is_empty()
        && !other.title.is_empty()
        && !title_ok(&other.title, &base.title, None)
    {
        return false;
    }
    let artists = base.artists.join(" / ");
    if !artist_ok(&other.artists, &artists) {
        return false;
    }
    if base.duration_ms > 0
        && other.duration_ms > 0
        && (other.duration_ms - base.duration_ms).abs() > 8000
    {
        return false;
    }
    true
}

/// `compose(docs, track, errors, preferDoc)` — pick the main source and merge.
pub fn compose(
    docs: &[BuiltDoc],
    track: &Track,
    errors: Vec<String>,
    prefer: Option<usize>,
) -> serde_json::Value {
    if docs.is_empty() {
        return serde_json::json!({ "ok": false, "error": "无可用歌词", "errors": errors });
    }

    let mut order: Vec<usize> = (0..docs.len()).collect();
    order.sort_by(|a, b| {
        let ra = rung(&docs[*a]) as f64 * 1000.0
            + docs[*a].match_score
            + cover_bonus(coverage(&docs[*a], track));
        let rb = rung(&docs[*b]) as f64 * 1000.0
            + docs[*b].match_score
            + cover_bonus(coverage(&docs[*b], track));
        rb.partial_cmp(&ra).unwrap_or(std::cmp::Ordering::Equal)
    });

    let base_idx = match prefer {
        Some(p) if p < docs.len() => p,
        _ => order[0],
    };
    let base_real = &docs[base_idx];
    let mut base = base_real.clone();

    if base.has_word_level {
        let donor = order.iter().map(|i| &docs[*i]).find(|d| {
            !std::ptr::eq(*d, base_real)
                && donor_ok(base_real, d)
                && !d.has_word_level
                && coverage(d, track) >= 0.6
        });
        if let Some(donor) = donor {
            let stats = align_lines(&mut base, donor);
            if stats.med != 0 {
                base.timing_shift_ms = stats.med;
                base.timing_shift_from = Some(donor.provider_name.clone());
            } else if stats.matched > 0 {
                base.timing_nudged = stats.matched as i64;
                base.timing_shift_from = Some(donor.provider_name.clone());
            }
            if stats.matched > 0 {
                base.align_stats = Some(stats);
            }
        }
    }

    for idx in order.iter().skip(1) {
        if *idx == base_idx {
            continue;
        }
        let other = &docs[*idx];
        if !donor_ok(base_real, other) {
            continue;
        }
        if !base.has_word_level && other.has_word_level {
            attach_words(&mut base, other);
            if base.lines.iter().any(|l| l.words.as_ref().is_some_and(|w| !w.is_empty())) {
                base.has_word_level = true;
            }
        }
        if !base.has_translation && other.has_translation {
            attach_field(&mut base, other, Field::Trans);
            if base.lines.iter().any(|l| l.trans.is_some()) {
                base.has_translation = true;
                base.translation_source = Some(other.provider.clone());
            }
        }
        if !base.has_romanization && other.has_romanization {
            attach_field(&mut base, other, Field::Roma);
            base.has_romanization = base.lines.iter().any(|l| l.roma.is_some());
        }
    }

    let used_sources: Vec<String> = order.iter().map(|i| docs[*i].provider_name.clone()).collect();
    let artist = base.artists.join(" / ");
    let translation_source = base
        .translation_source
        .or_else(|| base.has_translation.then(|| base.provider.clone()));
    let composed = ComposedDoc {
        ok: true,
        provider: base.provider,
        provider_name: base.provider_name,
        id: base.id,
        title: base.title,
        artist,
        artists: base.artists,
        album: base.album,
        duration_sec: (base.duration_ms as f64 / 1000.0).round(),
        reference: base.reference,
        format: base.format,
        timing: base.timing.unwrap_or_default(),
        lang: base.lang.unwrap_or_default(),
        match_score: (base.match_score * 100.0).round() / 100.0,
        match_percent: base.match_percent,
        has_word_level: base.has_word_level,
        has_translation: base.has_translation,
        translation_source,
        has_romanization: base.has_romanization,
        has_background: base.has_background,
        duet: base.duet,
        instrumental: base.instrumental,
        used_sources,
        manual: prefer.is_some(),
        timing_shift_ms: base.timing_shift_ms,
        timing_nudged: base.timing_nudged,
        timing_shift_from: base.timing_shift_from,
        align_stats: base.align_stats,
        lines: base.lines,
        credits: base.credits,
        needs_translation: !base.has_translation && !base.instrumental,
        errors,
    };
    serde_json::to_value(composed).expect("composed document serializes")
}
