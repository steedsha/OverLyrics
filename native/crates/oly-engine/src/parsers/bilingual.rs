use super::*;

pub(super) fn script_signature(s: &str) -> (bool, bool, bool, bool) {
    let (mut latin, mut han, mut kana, mut hangul) = (false, false, false, false);
    for c in s.chars() {
        if c.is_ascii_alphabetic() {
            latin = true;
        } else if ('\u{3040}'..='\u{30FF}').contains(&c) {
            kana = true;
        } else if ('\u{AC00}'..='\u{D7AF}').contains(&c) {
            hangul = true;
        } else if ('\u{4E00}'..='\u{9FFF}').contains(&c)
            || ('\u{3400}'..='\u{4DBF}').contains(&c)
        {
            han = true;
        }
    }
    (latin, han, kana, hangul)
}

pub(super) fn is_cross_script_pair(a: &str, b: &str) -> bool {
    let (al, ah, ak, ahg) = script_signature(a);
    let (bl, bh, bk, bhg) = script_signature(b);
    let a_cjk_only = ah && !al && !ak && !ahg;
    let b_cjk_only = bh && !bl && !bk && !bhg;
    let a_latin_only = al && !ah && !ak && !ahg;
    let b_latin_only = bl && !bh && !bk && !bhg;
    (a_latin_only && (bh || bk || bhg))
        || (b_latin_only && (ah || ak || ahg))
        || ((ak || ahg) && b_cjk_only)
        || ((bk || bhg) && a_cjk_only)
}

pub(super) fn is_latin_romanization(s: &str) -> bool {
    let (l, h, k, hg) = script_signature(s);
    l && !h && !k && !hg
}

pub(super) fn merge_same_timestamp_bilingual(lines: Vec<ParsedLine>) -> (Vec<ParsedLine>, bool, bool) {
    // Partition into contiguous groups sharing the exact same start timestamp.
    let mut groups: Vec<Vec<ParsedLine>> = Vec::new();
    for line in lines {
        if let Some(last_group) = groups.last_mut() {
            if last_group[0].start == line.start && line.start.is_some() {
                last_group.push(line);
                continue;
            }
        }
        groups.push(vec![line]);
    }

    // Never count `[00:00.00]` credit stacks as bilingual evidence so online
    // tracks with multi-line credits keep `has_translation = false` and still
    // attach their separate translation LRC track in `build_doc`.
    let mut non_zero_groups = 0usize;
    let mut multi_groups = 0usize;
    let mut has_cross_script = false;
    for g in &groups {
        if g[0].start == Some(0) {
            continue;
        }
        non_zero_groups += 1;
        if g.len() >= 2 {
            multi_groups += 1;
            if is_cross_script_pair(&g[0].text, &g[1].text)
                || (g.len() >= 3 && is_cross_script_pair(&g[0].text, &g[2].text))
            {
                has_cross_script = true;
            }
        }
    }

    let should_merge = (multi_groups >= 2 && multi_groups * 2 >= non_zero_groups)
        || (multi_groups >= 1 && has_cross_script);
    if !should_merge {
        return (groups.into_iter().flatten().collect(), false, false);
    }

    let mut out = Vec::with_capacity(groups.len());
    let mut has_trans = false;
    let mut has_roma = false;
    for mut g in groups {
        if g.len() < 2 || g[0].start == Some(0) {
            out.extend(g);
            continue;
        }
        if g.len() == 2 && g[0].words.is_empty() && !g[1].words.is_empty() {
            g.swap(0, 1);
        }
        let mut primary = g.remove(0);
        if g.len() == 1 {
            primary.trans = Some(g.remove(0).text);
            has_trans = true;
        } else {
            let second = g.remove(0).text;
            let third = g.remove(0).text;
            let (_, ph, pk, phg) = script_signature(&primary.text);
            let primary_non_latin = ph || pk || phg;
            if primary_non_latin && is_latin_romanization(&second) && !is_latin_romanization(&third) {
                primary.roma = Some(second);
                primary.trans = Some(third);
                has_roma = true;
                has_trans = true;
            } else if primary_non_latin && !is_latin_romanization(&second) && is_latin_romanization(&third) {
                primary.trans = Some(second);
                primary.roma = Some(third);
                has_trans = true;
                has_roma = true;
            } else {
                primary.trans = Some(second);
                primary.roma = Some(third);
                has_trans = true;
                has_roma = true;
            }
        }
        out.push(primary);
    }
    (out, has_trans, has_roma)
}

pub(super) fn has_uniform_word_timing(words: &[Word]) -> bool {
    if words.len() < 2 {
        return false;
    }
    let mut min_d = i64::MAX;
    let mut max_d = i64::MIN;
    let mut count = 0usize;
    for w in words {
        let (Some(s), Some(e)) = (w.start, w.end) else {
            return false;
        };
        let d = (e - s).max(0);
        min_d = min_d.min(d);
        max_d = max_d.max(d);
        count += 1;
    }
    count >= 2 && (max_d - min_d) <= 2
}

pub(super) fn is_gap_stuffed_translation_pair(orig: &ParsedLine, cand: &ParsedLine) -> bool {
    let (Some(os), Some(oe), Some(cs)) = (orig.start, orig.end, cand.start) else {
        return false;
    };
    if os <= 0 || oe <= os || (cs - oe).abs() > 200 {
        return false;
    }
    if !is_cross_script_pair(&orig.text, &cand.text) {
        return false;
    }
    let (_, ch, ck, chg) = script_signature(&cand.text);
    if !(ch && !ck && !chg) {
        return false;
    }
    let orig_dur = oe - os;
    let cand_dur = cand.end.map(|ce| (ce - cs).max(0)).unwrap_or(0);
    has_uniform_word_timing(&cand.words)
        || (cand.words.is_empty() && !orig.words.is_empty())
        || cand_dur <= 600
        || (cand_dur > 0 && cand_dur * 2 <= orig_dur)
}

/// Merge QQ/Kugou "gap-stuffed" interleaved bilingual lyrics where each foreign
/// sung line `[s, e]` is immediately followed by its Chinese translation line
/// stuffed into the silence gap `[e, next_s]` with uniform synthetic char timings.
pub(super) fn merge_interleaved_bilingual(lines: Vec<ParsedLine>) -> (Vec<ParsedLine>, bool) {
    let non_zero = lines.iter().filter(|l| l.start.is_some_and(|s| s > 0)).count();
    if non_zero < 6 {
        return (lines, false);
    }
    let mut matched_pairs = 0usize;
    let mut i = 0usize;
    while i + 1 < lines.len() {
        if is_gap_stuffed_translation_pair(&lines[i], &lines[i + 1]) {
            matched_pairs += 1;
            i += 2;
        } else {
            i += 1;
        }
    }
    if matched_pairs < 3 || matched_pairs * 2 * 10 < non_zero * 7 {
        return (lines, false);
    }
    let mut out = Vec::with_capacity(lines.len().saturating_sub(matched_pairs));
    let mut iter = lines.into_iter().peekable();
    while let Some(mut line) = iter.next() {
        if let Some(next) = iter.peek() {
            if is_gap_stuffed_translation_pair(&line, next) {
                let trans = iter.next().expect("peeked translation line");
                line.trans = Some(trans.text);
            }
        }
        out.push(line);
    }
    (out, true)
}

pub(super) fn apply_end_markers(lines: &mut [ParsedLine], end_markers: &mut Vec<i64>) {
    if end_markers.is_empty() || lines.is_empty() {
        return;
    }
    end_markers.sort_unstable();
    end_markers.dedup();
    let mut m_idx = 0usize;
    for i in 0..lines.len() {
        let Some(start) = lines[i].start else {
            continue;
        };
        let next_start = lines[i + 1..]
            .iter()
            .filter_map(|l| l.start)
            .find(|&s| s > start);
        while m_idx < end_markers.len() && end_markers[m_idx] <= start {
            m_idx += 1;
        }
        if m_idx < end_markers.len() {
            let marker = end_markers[m_idx];
            if next_start.is_none_or(|ns| marker < ns) {
                if lines[i].end.is_none_or(|e| marker < e) {
                    lines[i].end = Some(marker);
                }
            }
        }
    }
}
