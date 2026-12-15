//! Lyric text parsers: LRC (with ESLRC word stamps), QRC, KRC, plain text.
//!
//! Ported 1:1 from `src/engine/parsers.ts`. Every quirk here is load-bearing:
//! the QRC word grammar puts the **text before** its `(start,dur)` tag while KRC
//! puts the tag first, the KRC offsets are relative to the line start while QRC's
//! are absolute, and the `[mm:ss:xx]` colon-fraction form exists because users
//! hand-edit LRC files that way. The goldens under
//! `native/tests/fixtures/oracle/engine/parse.json` pin all of it.

use std::collections::BTreeMap;

use regex::Regex;
use std::sync::LazyLock;

use crate::types::{ParsedLine, ParsedLyrics, Word};

fn re(pattern: &str) -> Regex {
    Regex::new(pattern).expect("static parser regex compiles")
}

/// Upper bound for parsed lyric timestamps (1 year in ms), keeping `start + 5000`
/// and downstream `i64` arithmetic strictly overflow-free.
const MAX_LYRIC_TIME_MS: f64 = 86_400_000.0 * 365.0;

fn finite_nonneg_ms(ms: f64) -> Option<i64> {
    if !ms.is_finite() || ms < 0.0 || ms > MAX_LYRIC_TIME_MS {
        return None;
    }
    Some(ms.round() as i64)
}

#[inline]
fn parse_u64_digits(bytes: &[u8]) -> Option<u64> {
    if bytes.is_empty() {
        return None;
    }
    let mut acc: u64 = 0;
    for &b in bytes {
        if !b.is_ascii_digit() {
            return None;
        }
        acc = acc.checked_mul(10)?.checked_add((b - b'0') as u64)?;
    }
    Some(acc)
}

#[inline]
fn parse_nonneg_decimal(bytes: &[u8]) -> Option<f64> {
    if bytes.is_empty() {
        return None;
    }
    let dot = bytes.iter().position(|&b| b == b'.');
    match dot {
        None => Some(parse_u64_digits(bytes)? as f64),
        Some(d) => {
            if d == 0 || d + 1 >= bytes.len() {
                return None;
            }
            let int_part = parse_u64_digits(&bytes[..d])? as f64;
            let frac_bytes = &bytes[d + 1..];
            let mut frac: u64 = 0;
            let mut scale: f64 = 1.0;
            for (idx, &b) in frac_bytes.iter().enumerate() {
                if !b.is_ascii_digit() {
                    return None;
                }
                if idx < 9 {
                    frac = frac * 10 + (b - b'0') as u64;
                    scale *= 10.0;
                }
            }
            Some(int_part + frac as f64 / scale)
        }
    }
}

/// `[mm:ss.xx]` / `[mm:ss.xxx]` / `[m:ss]` / `[mm:ss:xx]` (colon fraction) → ms.
pub fn parse_lrc_time(tag: &str) -> Option<i64> {
    let bytes = tag.trim().as_bytes();
    let c1 = bytes.iter().position(|&b| b == b':')?;
    let min_bytes = &bytes[..c1];
    let rest = &bytes[c1 + 1..];
    if let Some(c2) = rest.iter().position(|&b| b == b':') {
        let sec_bytes = &rest[..c2];
        let frac_bytes = &rest[c2 + 1..];
        if !(1..=3).contains(&min_bytes.len())
            || !(1..=2).contains(&sec_bytes.len())
            || !(1..=3).contains(&frac_bytes.len())
        {
            return None;
        }
        let minutes = parse_u64_digits(min_bytes)? as f64;
        let seconds = parse_u64_digits(sec_bytes)? as f64;
        let frac_val = parse_u64_digits(frac_bytes)? as f64;
        let div = match frac_bytes.len() {
            1 => 10.0,
            2 => 100.0,
            _ => 1000.0,
        };
        return finite_nonneg_ms((minutes * 60.0 + seconds + frac_val / div) * 1000.0);
    }
    let minutes = parse_u64_digits(min_bytes)? as f64;
    let seconds = parse_nonneg_decimal(rest)?;
    finite_nonneg_ms((minutes * 60.0 + seconds) * 1000.0)
}

/// `[offset:-500]` → ms; absent means 0.
pub fn lrc_offset(text: &str) -> i64 {
    static OFFSET: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)\[offset:\s*([+-]?\d+)\s*\]").expect("offset regex"));
    OFFSET
        .captures(text)
        .and_then(|m| m[1].parse::<i64>().ok())
        .unwrap_or(0)
}

/// Blank lines and `//`-only lines never occupy a row.
#[inline]
pub fn is_placeholder(s: &str) -> bool {
    let t = s.trim();
    t.is_empty() || t.bytes().all(|b| b == b'/')
}

/// Read a local lyric file with automatic encoding detection:
/// UTF-8 (with or without BOM), UTF-16 LE/BE (with BOM), falling back to GB18030
/// (superset of GBK/GB2312) for legacy Windows ANSI `.lrc` files.
pub fn read_lyric_file_to_string(path: &std::path::Path) -> std::io::Result<String> {
    let bytes = std::fs::read(path)?;
    Ok(decode_lyric_bytes(&bytes))
}

pub fn decode_lyric_bytes(bytes: &[u8]) -> String {
    if let Some(rest) = bytes.strip_prefix(&[0xEF, 0xBB, 0xBF]) {
        return String::from_utf8_lossy(rest).into_owned();
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFF, 0xFE]) {
        let (cow, _, _) = encoding_rs::UTF_16LE.decode(rest);
        return cow.into_owned();
    }
    if let Some(rest) = bytes.strip_prefix(&[0xFE, 0xFF]) {
        let (cow, _, _) = encoding_rs::UTF_16BE.decode(rest);
        return cow.into_owned();
    }
    if let Ok(s) = std::str::from_utf8(bytes) {
        return s.strip_prefix('\u{FEFF}').unwrap_or(s).to_string();
    }
    let (cow, _, _) = encoding_rs::GB18030.decode(bytes);
    let s = cow.as_ref();
    s.strip_prefix('\u{FEFF}').unwrap_or(s).to_string()
}

/// A row with no end (or an end at/before its start) runs until the next row
/// with a strictly later start; the last row gets five seconds.
fn fill_gaps(lines: &mut [ParsedLine]) {
    for i in 0..lines.len() {
        let invalid = match (lines[i].start, lines[i].end) {
            (Some(start), Some(end)) => end <= start,
            (_, None) => true,
            (None, Some(_)) => false,
        };
        if invalid {
            let start = lines[i].start.unwrap_or(0);
            let next = lines[i + 1..]
                .iter()
                .filter_map(|l| l.start)
                .find(|&s| s > start);
            lines[i].end = Some(next.unwrap_or_else(|| start.saturating_add(5000)));
        }
    }
}

/// Drop a repeated `(start, text)` row; a translation on the dropped row is
/// inherited by the survivor.
fn dedupe(lines: Vec<ParsedLine>) -> Vec<ParsedLine> {
    let mut out: Vec<ParsedLine> = Vec::with_capacity(lines.len());
    for l in lines {
        match out.last_mut() {
            Some(prev) if prev.start == l.start && prev.text == l.text => {
                // ParsedLine carries no translation yet; nothing to inherit here,
                // but the branch must still swallow the duplicate.
            }
            _ => out.push(l),
        }
    }
    out
}

/// Close every word window: a word ends where the next one starts, and the last
/// word ends with its line.
fn close_words(lines: &mut [ParsedLine]) {
    for l in lines.iter_mut() {
        let line_end = l.end;
        let starts: Vec<Option<i64>> = l.words.iter().map(|w| w.start).collect();
        for i in 0..l.words.len() {
            if l.words[i].end.is_none() {
                l.words[i].end = if i + 1 < starts.len() {
                    starts[i + 1]
                } else {
                    line_end
                };
            }
        }
    }
}

/// Split `rest` on a delimiter regex with one capture group, keeping the
/// delimiters as their own segments, exactly like `String.split(/(...)/)`.
fn split_keep(rest: &str, delim: &Regex) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cursor = 0usize;
    for m in delim.find_iter(rest) {
        if m.start() > cursor {
            parts.push(rest[cursor..m.start()].to_string());
        }
        parts.push(m.as_str().to_string());
        cursor = m.end();
    }
    if cursor < rest.len() {
        parts.push(rest[cursor..].to_string());
    }
    parts
}

fn script_signature(s: &str) -> (bool, bool, bool, bool) {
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

fn is_cross_script_pair(a: &str, b: &str) -> bool {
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

fn is_latin_romanization(s: &str) -> bool {
    let (l, h, k, hg) = script_signature(s);
    l && !h && !k && !hg
}

fn merge_same_timestamp_bilingual(lines: Vec<ParsedLine>) -> (Vec<ParsedLine>, bool, bool) {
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

fn has_uniform_word_timing(words: &[Word]) -> bool {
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

fn is_gap_stuffed_translation_pair(orig: &ParsedLine, cand: &ParsedLine) -> bool {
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
fn merge_interleaved_bilingual(lines: Vec<ParsedLine>) -> (Vec<ParsedLine>, bool) {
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

fn apply_end_markers(lines: &mut [ParsedLine], end_markers: &mut Vec<i64>) {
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

/// Strip a leading `[mm:ss(.xxx|:xxx)]` stamp from `s` without regex/allocation.
#[inline]
fn strip_leading_lrc_stamp(s: &str) -> Option<(&str, &str)> {
    let bytes = s.as_bytes();
    if bytes.first().copied() != Some(b'[') {
        return None;
    }
    let close = bytes[1..].iter().position(|&b| b == b']')? + 1;
    let inner = &s[1..close];
    let ib = inner.as_bytes();
    let c1 = ib.iter().position(|&b| b == b':')?;
    if !(1..=3).contains(&c1) || !ib[..c1].iter().all(u8::is_ascii_digit) {
        return None;
    }
    let after = &ib[c1 + 1..];
    if let Some(sep) = after.iter().position(|&b| b == b'.' || b == b':') {
        if !(1..=2).contains(&sep) || !after[..sep].iter().all(u8::is_ascii_digit) {
            return None;
        }
        let frac = &after[sep + 1..];
        if !(1..=3).contains(&frac.len()) || !frac.iter().all(u8::is_ascii_digit) {
            return None;
        }
    } else if !(1..=2).contains(&after.len()) || !after.iter().all(u8::is_ascii_digit) {
        return None;
    }
    Some((inner, &s[close + 1..]))
}

#[inline]
fn parse_lrc_meta_tag(line: &str) -> Option<(&str, &str)> {
    let inner = line.strip_prefix('[')?.strip_suffix(']')?;
    let colon = inner.find(':')?;
    let key = &inner[..colon];
    let val = &inner[colon + 1..];
    if key.is_empty()
        || !key.bytes().all(|b| b.is_ascii_alphabetic() || b == b'#')
        || val.as_bytes().contains(&b']')
    {
        return None;
    }
    Some((key, val))
}

/// Parse LRC, including the enhanced `<mm:ss.xx>` per-word stamps.
pub fn parse_lrc(raw: &str) -> Option<ParsedLyrics> {
    static WORD_MARK: LazyLock<Regex> =
        LazyLock::new(|| re(r"<\d{1,3}:\d{1,2}(?:[.:]\d{1,3})?>"));
    static WORD_SPLIT: LazyLock<Regex> =
        LazyLock::new(|| re(r"(<\d{1,3}:\d{1,2}(?:[.:]\d{1,3})?>)"));

    if !raw.as_bytes().contains(&b'[') {
        return None;
    }

    let offset = lrc_offset(raw);
    let mut lines: Vec<ParsedLine> = Vec::new();
    let mut end_markers: Vec<i64> = Vec::new();
    let mut meta: BTreeMap<String, String> = BTreeMap::new();
    let mut stamps: Vec<&str> = Vec::with_capacity(4);
    let mut saw_any_stamp = false;

    for raw_line in raw.split(['\n', '\r']) {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }

        stamps.clear();
        let mut rest_slice = line;
        while let Some((stamp, tail)) = strip_leading_lrc_stamp(rest_slice) {
            stamps.push(stamp);
            rest_slice = tail;
        }
        if stamps.is_empty() {
            if let Some((key, val)) = parse_lrc_meta_tag(line) {
                meta.insert(key.to_ascii_lowercase(), val.trim().to_string());
            }
            continue;
        }
        saw_any_stamp = true;

        let mut words: Vec<Word> = Vec::new();
        let body: String = if rest_slice.as_bytes().contains(&b'<') && WORD_MARK.is_match(rest_slice)
        {
            let parts = split_keep(rest_slice, &WORD_SPLIT);
            let mut pending: Option<Option<i64>> = None;
            let mut buf = String::new();
            for p in parts {
                if p.starts_with('<') {
                    if let Some(start) = pending {
                        words.push(Word {
                            start,
                            end: None,
                            text: std::mem::take(&mut buf),
                        });
                    }
                    pending = Some(parse_lrc_time(&p[1..p.len() - 1]));
                    buf.clear();
                } else {
                    buf.push_str(&p);
                }
            }
            if let Some(start) = pending {
                words.push(Word {
                    start,
                    end: None,
                    text: std::mem::take(&mut buf),
                });
            }
            let joined: String = words.iter().map(|w| w.text.as_str()).collect();
            joined.trim().to_string()
        } else {
            rest_slice.trim().to_string()
        };

        if is_placeholder(&body) && words.is_empty() {
            for &s in &stamps {
                if let Some(t) = parse_lrc_time(s) {
                    end_markers.push(t.saturating_add(offset));
                }
            }
            continue;
        }

        for &s in &stamps {
            let Some(t) = parse_lrc_time(s) else { continue };
            let shifted: Vec<Word> = words
                .iter()
                .map(|w| Word {
                    start: w.start.map(|x| x.saturating_add(offset)),
                    end: w.end,
                    text: w.text.clone(),
                })
                .collect();
            lines.push(ParsedLine {
                start: Some(t.saturating_add(offset)),
                end: None,
                text: body.clone(),
                words: shifted,
                ..Default::default()
            });
        }
    }

    if !saw_any_stamp || lines.is_empty() {
        return None;
    }
    lines.sort_by_key(|l| l.start.unwrap_or(i64::MIN));
    let lines = dedupe(lines);
    let (mut lines, has_translation, has_romanization) = merge_same_timestamp_bilingual(lines);
    apply_end_markers(&mut lines, &mut end_markers);
    fill_gaps(&mut lines);

    let word_lines = lines.iter().filter(|l| !l.words.is_empty()).count();
    close_words(&mut lines);
    let count = lines.len();

    Some(ParsedLyrics {
        format: "lrc".to_string(),
        timing: Some(if word_lines > 0 { "Word" } else { "Line" }.to_string()),
        lang: Some(String::new()),
        lines,
        has_word_level: word_lines > 0,
        has_translation,
        meta: Some(meta),
        plain_only: false,
        has_romanization: has_romanization.then_some(true),
        has_background: None,
        duet: None,
        credits: None,
    })
    .filter(|_| count > 0)
}

/// Parse QRC (QQ Music word-level, after decryption).
pub fn parse_qrc(raw: &str) -> Option<ParsedLyrics> {
    static GATE: LazyLock<Regex> = LazyLock::new(|| re(r"\[\d+,\d+\]"));
    static CONTENT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?s)LyricContent="(.*?)"\s*/?>"#).expect("content regex"));
    static HEAD: LazyLock<Regex> = LazyLock::new(|| re(r"^\[(\d+),(\d+)\](.*)$"));
    static TAG: LazyLock<Regex> = LazyLock::new(|| re(r"^\[([a-zA-Z#]+):([^\]]*)\]$"));
    static HAS_PAIR: LazyLock<Regex> = LazyLock::new(|| re(r"\(\d+,\d+\)"));
    static PAIR: LazyLock<Regex> = LazyLock::new(|| re(r"\((\d+),(\d+)\)"));
    static HAS_ANGLE: LazyLock<Regex> = LazyLock::new(|| re(r"<\d+,\d+(?:,\d+)?>"));
    static ANGLE_SPLIT: LazyLock<Regex> = LazyLock::new(|| re(r"(<\d+,\d+(?:,\d+)?>)"));
    static ANGLE: LazyLock<Regex> = LazyLock::new(|| re(r"^<(\d+),(\d+)(?:,\d+)?>$"));

    if !GATE.is_match(raw) {
        return None;
    }

    let mut body = raw.to_string();
    if let Some(m) = CONTENT.captures(raw) {
        body = m[1].to_string();
    }
    body = body
        .replace("&quot;", "\"")
        .replace("&amp;", "&")
        .replace("&lt;", "<")
        .replace("&gt;", ">");

    let offset = lrc_offset(&body);
    let mut lines: Vec<ParsedLine> = Vec::new();
    let mut meta: BTreeMap<String, String> = BTreeMap::new();

    static LINE_SPLIT: LazyLock<Regex> = LazyLock::new(|| re(r"[\r\n]+"));
    for raw_line in LINE_SPLIT.split(&body) {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let Some(head) = HEAD.captures(line) else {
            if let Some(tag) = TAG.captures(line) {
                meta.insert(tag[1].to_lowercase(), tag[2].trim().to_string());
            }
            continue;
        };
        let start: i64 = head[1].parse::<i64>().ok()? + offset;
        let dur: i64 = head[2].parse::<i64>().ok()?;
        let mut rest = head[3].to_string();

        let mut words: Vec<Word> = Vec::new();
        // QRC writes the text **before** its `(start,dur)` tag; the tag carries
        // absolute milliseconds.
        if HAS_PAIR.is_match(&rest) {
            let mut cursor = 0usize;
            for m in PAIR.captures_iter(&rest.clone()) {
                let Some(whole) = m.get(0) else { continue; };
                let st: i64 = m[1].parse::<i64>().ok()? + offset;
                let wdur: i64 = m[2].parse::<i64>().ok()?;
                words.push(Word {
                    start: Some(st),
                    end: Some(st + wdur),
                    text: rest[cursor..whole.start()].to_string(),
                });
                cursor = whole.end();
            }
            if !words.is_empty() && cursor < rest.len() {
                let tail = rest[cursor..].to_string();
                if let Some(last) = words.last_mut() {
                    last.text.push_str(&tail);
                }
            }
            rest = words.iter().map(|w| w.text.as_str()).collect();
        } else if HAS_ANGLE.is_match(&rest) {
            let parts = split_keep(&rest, &ANGLE_SPLIT);
            let mut cur: Option<Word> = None;
            for p in parts {
                if let Some(pm) = ANGLE.captures(&p) {
                    if let Some(done) = cur.take() {
                        if !done.text.is_empty() {
                            words.push(done);
                        }
                    }
                    let off: i64 = pm[1].parse::<i64>().ok()?;
                    let wdur: i64 = pm[2].parse::<i64>().ok()?;
                    cur = Some(Word {
                        start: Some(start + off),
                        end: (wdur > 0).then_some(start + off + wdur),
                        text: String::new(),
                    });
                } else if let Some(open) = cur.as_mut() {
                    open.text.push_str(&p);
                }
            }
            if let Some(done) = cur.take() {
                if !done.text.is_empty() {
                    words.push(done);
                }
            }
            rest = words.iter().map(|w| w.text.as_str()).collect();
        }

        let txt = rest.trim().to_string();
        if is_placeholder(&txt) && words.is_empty() {
            continue;
        }
        lines.push(ParsedLine {
            start: Some(start),
            end: Some(start + dur),
            text: txt,
            words,
            ..Default::default()
        });
    }

    if lines.is_empty() {
        return None;
    }
    lines.sort_by_key(|l| l.start.unwrap_or(i64::MIN));
    let lines = dedupe(lines);
    let (mut lines, mut has_translation, has_romanization) = merge_same_timestamp_bilingual(lines);
    if !has_translation {
        let (merged, found) = merge_interleaved_bilingual(lines);
        lines = merged;
        has_translation = found;
    }
    fill_gaps(&mut lines);
    let word_lines = lines.iter().filter(|l| !l.words.is_empty()).count();
    close_words(&mut lines);

    Some(ParsedLyrics {
        format: "qrc".to_string(),
        timing: Some(if word_lines > 0 { "Word" } else { "Line" }.to_string()),
        lang: Some(String::new()),
        lines,
        has_word_level: word_lines > 0,
        has_translation,
        meta: Some(meta),
        plain_only: false,
        has_romanization: has_romanization.then_some(true),
        has_background: None,
        duet: None,
        credits: None,
    })
}

/// Parse KRC (Kugou word-level, after decryption). Angle-bracket offsets are
/// relative to the line start.
pub fn parse_krc(raw: &str) -> Option<ParsedLyrics> {
    static GATE: LazyLock<Regex> = LazyLock::new(|| re(r"\[\d+,\d+\]"));
    static HEAD: LazyLock<Regex> = LazyLock::new(|| re(r"^\[(\d+),(\d+)\](.*)$"));
    static TAG: LazyLock<Regex> = LazyLock::new(|| re(r"^\[([a-zA-Z#]+):([^\]]*)\]$"));
    static ANGLE_SPLIT: LazyLock<Regex> = LazyLock::new(|| re(r"(<\d+,\d+(?:,\d+)?>)"));
    static ANGLE: LazyLock<Regex> = LazyLock::new(|| re(r"^<(\d+),(\d+)(?:,\d+)?>$"));

    if !GATE.is_match(raw) {
        return None;
    }

    let offset = lrc_offset(raw);
    let mut lines: Vec<ParsedLine> = Vec::new();
    let mut meta: BTreeMap<String, String> = BTreeMap::new();

    static LINE_SPLIT: LazyLock<Regex> = LazyLock::new(|| re(r"[\r\n]+"));
    for raw_line in LINE_SPLIT.split(raw) {
        let line = raw_line.trim();
        if line.is_empty() {
            continue;
        }
        let Some(head) = HEAD.captures(line) else {
            if let Some(tag) = TAG.captures(line) {
                meta.insert(tag[1].to_lowercase(), tag[2].trim().to_string());
            }
            continue;
        };
        let start: i64 = head[1].parse::<i64>().ok()? + offset;
        let dur: i64 = head[2].parse::<i64>().ok()?;
        let rest = head[3].to_string();

        let mut words: Vec<Word> = Vec::new();
        let parts = split_keep(&rest, &ANGLE_SPLIT);
        let mut cur: Option<Word> = None;
        for p in parts {
            if let Some(pm) = ANGLE.captures(&p) {
                if let Some(done) = cur.take() {
                    if !done.text.is_empty() {
                        words.push(done);
                    }
                }
                let off: i64 = pm[1].parse::<i64>().ok()?;
                let wdur: i64 = pm[2].parse::<i64>().ok()?;
                cur = Some(Word {
                    start: Some(start + off),
                    end: (wdur > 0).then_some(start + off + wdur),
                    text: String::new(),
                });
            } else if let Some(open) = cur.as_mut() {
                open.text.push_str(&p);
            }
        }
        if let Some(done) = cur.take() {
            if !done.text.is_empty() {
                words.push(done);
            }
        }

        let txt = if words.is_empty() {
            rest.trim().to_string()
        } else {
            words.iter().map(|w| w.text.as_str()).collect::<String>().trim().to_string()
        };
        if is_placeholder(&txt) {
            continue;
        }
        lines.push(ParsedLine {
            start: Some(start),
            end: Some(start + dur),
            text: txt,
            words,
            ..Default::default()
        });
    }

    if lines.is_empty() {
        return None;
    }
    lines.sort_by_key(|l| l.start.unwrap_or(i64::MIN));
    let lines = dedupe(lines);
    let (mut lines, mut has_translation, has_romanization) = merge_same_timestamp_bilingual(lines);
    if !has_translation {
        let (merged, found) = merge_interleaved_bilingual(lines);
        lines = merged;
        has_translation = found;
    }
    fill_gaps(&mut lines);
    let word_lines = lines.iter().filter(|l| !l.words.is_empty()).count();
    close_words(&mut lines);
    for l in &mut lines {
        if let (Some(line_start), Some(last_end)) = (
            l.start,
            l.words
                .iter()
                .rev()
                .find(|w| !w.text.trim().is_empty())
                .and_then(|w| w.end),
        ) {
            if last_end > line_start {
                l.end = Some(last_end);
            }
        }
    }

    Some(ParsedLyrics {
        format: "krc".to_string(),
        timing: Some(if word_lines > 0 { "Word" } else { "Line" }.to_string()),
        lang: Some(String::new()),
        lines,
        has_word_level: word_lines > 0,
        has_translation,
        meta: Some(meta),
        plain_only: false,
        has_romanization: has_romanization.then_some(true),
        has_background: None,
        duet: None,
        credits: None,
    })
}

/// Untimed fallback: one row per non-metadata line.
pub fn parse_plain(raw: &str) -> ParsedLyrics {
    static TAG: LazyLock<Regex> = LazyLock::new(|| re(r"^\[[a-zA-Z#]+:[^\]]*\]$"));
    static LINE_SPLIT: LazyLock<Regex> = LazyLock::new(|| re(r"\r?\n"));

    let mut lines = Vec::new();
    for raw_line in LINE_SPLIT.split(raw) {
        let line = raw_line.trim();
        if line.is_empty() || TAG.is_match(line) {
            continue;
        }
        lines.push(ParsedLine {
            start: None,
            end: None,
            text: line.to_string(),
            words: Vec::new(),
            ..Default::default()
        });
    }

    ParsedLyrics {
        format: "plain".to_string(),
        timing: None,
        lang: None,
        has_word_level: false,
        has_translation: false,
        lines,
        meta: None,
        plain_only: true,
        has_romanization: None,
        has_background: None,
        duet: None,
        credits: None,
    }
}

// ---------------------------------------------------------------- TTML ----
//
// The AMLL community library ships hand-authored TTML: per-syllable `<span>`s,
// a `ttm:role="x-translation"` span per line, and `x-bg` harmony blocks with
// their own word timeline and translation. The oracle exports no TTML case, so
// this block is ported straight from `parseTtml` in `src/engine/parsers.ts` and
// pinned by `tests/ttml_parity.rs`.

/// A `<span>…</span>` block read out of a TTML body.
struct SpanBlock<'a> {
    inner: &'a str,
    /// Byte offset just past the closing tag.
    end: usize,
    attrs: &'a str,
}

/// `MM:SS.mmm`, `HH:MM:SS.mmm`, a bare `SS.mmm`, or an offset-time with a
/// `ms`/`s`/`m`/`h` suffix. AMLL submissions mix the bare-second form with the
/// clock form in one file, so both must parse.
pub fn parse_ttml_time(value: &str) -> Option<i64> {
    let text = value.trim();
    if text.is_empty() {
        return None;
    }
    let bytes = text.as_bytes();
    if !bytes.contains(&b':') {
        let (num_bytes, factor) = if let Some(b) = bytes.strip_suffix(b"ms") {
            (b, 1.0)
        } else if let Some(b) = bytes.strip_suffix(b"s") {
            (b, 1000.0)
        } else if let Some(b) = bytes.strip_suffix(b"m") {
            (b, 60_000.0)
        } else if let Some(b) = bytes.strip_suffix(b"h") {
            (b, 3_600_000.0)
        } else {
            (bytes, 1000.0)
        };
        let v = parse_nonneg_decimal(num_bytes)?;
        return finite_nonneg_ms(v * factor);
    }
    let mut seconds = 0.0f64;
    let mut count = 0u8;
    for part in text.split(':') {
        count += 1;
        if count > 3 {
            return None;
        }
        let p = part.trim().as_bytes();
        let v = parse_nonneg_decimal(p)?;
        seconds = seconds * 60.0 + v;
    }
    if count < 2 {
        return None;
    }
    finite_nonneg_ms(seconds * 1000.0)
}

fn xml_unescape(text: &str) -> std::borrow::Cow<'_, str> {
    if !text.as_bytes().contains(&b'&') {
        return std::borrow::Cow::Borrowed(text);
    }
    let mut out = String::with_capacity(text.len());
    let mut rest = text;
    while let Some(amp) = rest.find('&') {
        out.push_str(&rest[..amp]);
        let tail = &rest[amp..];
        if let Some(after) = tail.strip_prefix("&lt;") {
            out.push('<');
            rest = after;
        } else if let Some(after) = tail.strip_prefix("&gt;") {
            out.push('>');
            rest = after;
        } else if let Some(after) = tail.strip_prefix("&quot;") {
            out.push('"');
            rest = after;
        } else if let Some(after) = tail.strip_prefix("&apos;") {
            out.push('\'');
            rest = after;
        } else if let Some(after) = tail.strip_prefix("&amp;") {
            out.push('&');
            rest = after;
        } else {
            out.push('&');
            rest = &tail[1..];
        }
    }
    out.push_str(rest);
    std::borrow::Cow::Owned(out)
}

#[inline]
fn collapse_ws(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_ws = true;
    for ch in text.chars() {
        if ch.is_whitespace() {
            if !in_ws {
                out.push(' ');
                in_ws = true;
            }
        } else {
            out.push(ch);
            in_ws = false;
        }
    }
    if out.ends_with(' ') {
        out.pop();
    }
    out
}

/// Zero-alloc XML attribute value lookup matching `\b<name>="([^"]*)"`.
#[inline]
fn find_xml_attr<'a>(attrs: &'a str, name: &str) -> Option<&'a str> {
    let bytes = attrs.as_bytes();
    let nb = name.as_bytes();
    let mut pos = 0;
    while pos < bytes.len() {
        let rel = attrs[pos..].find(name)?;
        let idx = pos + rel;
        let boundary_ok =
            idx == 0 || (!bytes[idx - 1].is_ascii_alphanumeric() && bytes[idx - 1] != b'_');
        let after = idx + nb.len();
        if boundary_ok && bytes.get(after..after + 2) == Some(b"=\"") {
            let val_start = after + 2;
            let end_rel = attrs[val_start..].find('"')?;
            return Some(&attrs[val_start..val_start + end_rel]);
        }
        pos = idx + 1;
    }
    None
}

/// Earliest `<span` / `</span` at or after `from`, with whether it closes.
fn next_span_tag(html: &str, from: usize) -> Option<(usize, bool)> {
    let open = html[from..].find("<span").map(|i| from + i);
    let close = html[from..].find("</span").map(|i| from + i);
    match (open, close) {
        (Some(o), Some(c)) => Some(if o <= c { (o, false) } else { (c, true) }),
        (Some(o), None) => Some((o, false)),
        (None, Some(c)) => Some((c, true)),
        (None, None) => None,
    }
}

/// Read one possibly nested `<span>` block starting exactly at `pos`.
///
/// Self-closing tags (`<span/>`) neither open nor close a level: treating one
/// as an opening tag leaves the depth permanently unbalanced and swallows the
/// rest of the line.
fn read_span_block<'a>(html: &'a str, pos: usize) -> Option<SpanBlock<'a>> {
    if !html[pos..].starts_with("<span") {
        return None;
    }
    let bytes = html.as_bytes();
    let gt = pos + html[pos..].find('>')?;
    if gt > pos && bytes[gt - 1] == b'/' {
        return Some(SpanBlock {
            inner: "",
            end: gt + 1,
            attrs: &html[pos + 5..gt - 1],
        });
    }
    let mut depth = 1i32;
    let mut cursor = gt + 1;
    while let Some((at, closing)) = next_span_tag(html, cursor) {
        let tag_gt = at + html[at..].find('>')?;
        let self_closing = tag_gt > at && bytes[tag_gt - 1] == b'/';
        if !self_closing {
            depth += if closing { -1 } else { 1 };
            if depth == 0 {
                return Some(SpanBlock {
                    inner: &html[gt + 1..at],
                    end: tag_gt + 1,
                    attrs: &html[pos + 5..gt],
                });
            }
        }
        cursor = tag_gt + 1;
    }
    None
}

#[inline]
fn ttml_attr_begin(attrs: &str) -> Option<i64> {
    find_xml_attr(attrs, "begin").and_then(parse_ttml_time)
}

#[inline]
fn ttml_attr_end(attrs: &str) -> Option<i64> {
    find_xml_attr(attrs, "end").and_then(parse_ttml_time)
}

#[inline]
fn ttml_role(attrs: &str) -> Option<&str> {
    find_xml_attr(attrs, "ttm:role")
}

/// Parse AMLL-style TTML. Returns `None` when the text carries no timed `<p>`.
pub fn parse_ttml(raw: &str) -> Option<ParsedLyrics> {
    if !raw.contains("<p") || !raw.contains("begin") {
        return None;
    }

    let mut lines: Vec<ParsedLine> = Vec::new();
    let bytes = raw.as_bytes();
    let mut scan = 0usize;
    while let Some(rel) = raw[scan..].find("<p") {
        let p_start = scan + rel;
        let next_b = bytes.get(p_start + 2).copied().unwrap_or(0);
        if next_b.is_ascii_alphanumeric() || next_b == b'_' {
            scan = p_start + 2;
            continue;
        }
        let Some(gt_rel) = raw[p_start + 2..].find('>') else {
            break;
        };
        let gt = p_start + 2 + gt_rel;
        let attrs = &raw[p_start + 2..gt];
        let body_start = gt + 1;
        let Some(close_rel) = raw[body_start..].find("</p>") else {
            break;
        };
        let body_end = body_start + close_rel;
        scan = body_end + 4;

        let Some(start) = ttml_attr_begin(attrs) else {
            continue;
        };
        let end = ttml_attr_end(attrs);
        let agent = find_xml_attr(attrs, "ttm:agent").map(str::to_string);
        let body = &raw[body_start..body_end];

        let mut words: Vec<Word> = Vec::new();
        let mut trans: Option<String> = None;
        let mut roma: Option<String> = None;
        let mut bg: Option<String> = None;
        let mut bg_words: Option<Vec<Word>> = None;
        let mut bg_trans: Option<String> = None;
        let mut text_buf = String::new();

        let mut pos = 0usize;
        while pos < body.len() {
            let Some(lt_rel) = body[pos..].find('<') else {
                text_buf.push_str(&xml_unescape(&body[pos..]));
                break;
            };
            let lt = pos + lt_rel;
            if lt > pos {
                text_buf.push_str(&xml_unescape(&body[pos..lt]));
            }
            if !body[lt..].starts_with("<span") {
                pos = match body[lt..].find('>') {
                    Some(gt_rel) => lt + gt_rel + 1,
                    None => body.len(),
                };
                continue;
            }
            let Some(block) = read_span_block(body, lt) else {
                break;
            };
            match ttml_role(block.attrs) {
                Some("x-translation") => {
                    trans = Some(collapse_ws(&xml_unescape(block.inner)));
                }
                Some("x-roman") => {
                    let r = collapse_ws(&strip_tags(&xml_unescape(block.inner)));
                    if !r.is_empty() {
                        roma = Some(r);
                    }
                }
                Some("x-bg") => {
                    let mut bg_text = String::new();
                    let mut bws: Vec<Word> = Vec::new();
                    let mut btr: Option<String> = None;
                    let mut inner_pos = 0usize;
                    while inner_pos < block.inner.len() {
                        let Some(lt2_rel) = block.inner[inner_pos..].find('<') else {
                            bg_text.push_str(&xml_unescape(&block.inner[inner_pos..]));
                            break;
                        };
                        let lt2 = inner_pos + lt2_rel;
                        if lt2 > inner_pos {
                            bg_text.push_str(&xml_unescape(&block.inner[inner_pos..lt2]));
                        }
                        let Some(inner_block) = read_span_block(block.inner, lt2) else {
                            inner_pos = lt2 + 1;
                            continue;
                        };
                        match ttml_role(inner_block.attrs) {
                            Some("x-translation") => {
                                btr = Some(collapse_ws(&xml_unescape(inner_block.inner)));
                            }
                            Some("x-roman") => {}
                            _ => {
                                let word_text = strip_tags(&xml_unescape(inner_block.inner));
                                if let Some(word_start) = ttml_attr_begin(inner_block.attrs) {
                                    bws.push(Word {
                                        start: Some(word_start),
                                        end: ttml_attr_end(inner_block.attrs),
                                        text: word_text.clone(),
                                    });
                                }
                                bg_text.push_str(&word_text);
                            }
                        }
                        inner_pos = inner_block.end;
                    }
                    bg = Some(collapse_ws(&bg_text));
                    if !bws.is_empty() {
                        bg_words = Some(bws);
                    }
                    bg_trans = btr;
                }
                _ => {
                    let word_text = strip_tags(&xml_unescape(block.inner));
                    if let Some(word_start) = ttml_attr_begin(block.attrs) {
                        words.push(Word {
                            start: Some(word_start),
                            end: ttml_attr_end(block.attrs),
                            text: word_text.clone(),
                        });
                    }
                    text_buf.push_str(&word_text);
                }
            }
            pos = block.end;
        }

        let text = collapse_ws(&text_buf);
        if is_placeholder(&text) && bg.is_none() {
            continue;
        }
        lines.push(ParsedLine {
            start: Some(start),
            end,
            text,
            words,
            trans,
            roma,
            singer: agent,
            bg: bg.map(serde_json::Value::String),
            bg_words,
            bg_trans,
            ..Default::default()
        });
    }

    if lines.is_empty() {
        return None;
    }
    lines.sort_by_key(|l| l.start.unwrap_or(i64::MIN));
    fill_gaps(&mut lines);

    let word_lines = lines
        .iter()
        .filter(|l| !l.words.is_empty() || l.bg_words.as_ref().is_some_and(|w| !w.is_empty()))
        .count();
    for line in lines.iter_mut() {
        let line_end = line.end;
        for i in 0..line.words.len() {
            if line.words[i].end.is_none() {
                line.words[i].end = if i + 1 < line.words.len() {
                    line.words[i + 1].start
                } else {
                    line_end
                };
            }
        }
        if let Some(bg_words) = line.bg_words.as_mut() {
            for i in 0..bg_words.len() {
                if bg_words[i].end.is_none() {
                    bg_words[i].end = if i + 1 < bg_words.len() {
                        bg_words[i + 1].start
                    } else {
                        bg_words[i].start.map(|s| s.saturating_add(4000))
                    };
                }
            }
        }
    }

    // Two or more agents in the body mean a duet; a single voice clears the
    // column so the renderer has one code path.
    let used_agents: std::collections::BTreeSet<String> =
        lines.iter().filter_map(|l| l.singer.clone()).collect();
    let duet = used_agents.len() >= 2;
    if !duet {
        for line in lines.iter_mut() {
            line.singer = None;
        }
    }

    let has_translation = lines.iter().any(|l| l.trans.is_some());
    let has_romanization = lines.iter().any(|l| l.roma.is_some());
    let has_background = lines.iter().any(|l| l.bg.is_some());

    Some(ParsedLyrics {
        format: "ttml".to_string(),
        timing: Some(if word_lines > 0 { "Word" } else { "Line" }.to_string()),
        lang: Some(String::new()),
        lines: dedupe(lines),
        has_word_level: word_lines > 0,
        has_translation,
        meta: Some(BTreeMap::new()),
        plain_only: false,
        has_romanization: has_romanization.then_some(true),
        has_background: Some(has_background),
        duet: Some(duet),
        credits: None,
    })
}

fn strip_tags(text: &str) -> String {
    if !text.as_bytes().contains(&b'<') {
        return text.to_string();
    }
    let mut out = String::with_capacity(text.len());
    let mut pos = 0usize;
    while pos < text.len() {
        let Some(lt_rel) = text[pos..].find('<') else {
            out.push_str(&text[pos..]);
            break;
        };
        let lt = pos + lt_rel;
        out.push_str(&text[pos..lt]);
        match text[lt + 1..].find('>') {
            Some(gt_rel) => pos = lt + 1 + gt_rel + 1,
            None => {
                out.push_str(&text[lt..]);
                break;
            }
        }
    }
    out
}

/// Parse NetEase YRC word-timed lyrics (`[line_start,line_dur](word_start,word_dur,0)text`).
pub fn parse_yrc(raw: &str) -> Option<ParsedLyrics> {
    static LINE_RE: LazyLock<Regex> = LazyLock::new(|| re(r"^\[(\d+),(\d+)\](.*)$"));
    static WORD_RE: LazyLock<Regex> = LazyLock::new(|| re(r"\((\d+),(\d+),\d+\)([^()]*)"));

    if raw.trim().is_empty() {
        return None;
    }

    let mut lines: Vec<ParsedLine> = Vec::new();

    for raw_line in raw.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('{') {
            continue;
        }
        let Some(caps) = LINE_RE.captures(trimmed) else {
            continue;
        };
        let Ok(start) = caps[1].parse::<i64>() else {
            continue;
        };
        let dur = caps[2].parse::<i64>().unwrap_or(0).max(0);
        let end = (dur > 0).then_some(start + dur);
        let body = &caps[3];

        let mut words: Vec<Word> = Vec::new();
        let mut plain = String::new();
        for wcap in WORD_RE.captures_iter(body) {
            let Ok(ws) = wcap[1].parse::<i64>() else {
                continue;
            };
            let wd = wcap[2].parse::<i64>().unwrap_or(0).max(0);
            let text = &wcap[3];
            if text.is_empty() {
                continue;
            }
            plain.push_str(text);
            words.push(Word {
                start: Some(ws),
                end: (wd > 0).then_some(ws + wd),
                text: text.to_string(),
            });
        }
        if plain.trim().is_empty() {
            continue;
        }
        lines.push(ParsedLine {
            start: Some(start),
            end,
            text: plain,
            words,
            trans: None,
            roma: None,
            singer: None,
            bg: None,
            bg_words: None,
            bg_trans: None,
        });
    }

    if lines.is_empty() {
        return None;
    }
    lines.sort_by_key(|l| l.start.unwrap_or(i64::MIN));
    let lines = dedupe(lines);
    let (mut lines, mut has_translation, has_romanization) = merge_same_timestamp_bilingual(lines);
    if !has_translation {
        let (merged, found) = merge_interleaved_bilingual(lines);
        lines = merged;
        has_translation = found;
    }
    let has_words = lines.iter().any(|l| !l.words.is_empty());
    Some(ParsedLyrics {
        format: "yrc".to_string(),
        timing: Some(if has_words { "Word" } else { "Line" }.to_string()),
        lang: Some(String::new()),
        lines,
        has_word_level: has_words,
        has_translation,
        meta: Some(BTreeMap::new()),
        plain_only: false,
        has_romanization: has_romanization.then_some(true),
        has_background: None,
        duet: None,
        credits: None,
    })
}

/// Auto-detect the format and parse. Order matters: QRC's XML wrapper and its
/// text-first word grammar have to be tried before the KRC shape, and LRC is
/// only attempted once every `[start,dur]` shape has been ruled out.
pub fn parse_lyrics(raw: &str) -> Option<ParsedLyrics> {
    static TTML: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"<p\b[^>]*\bbegin\s*=\s*""#).expect("ttml regex"));
    static YRC_LINE: LazyLock<Regex> =
        LazyLock::new(|| re(r"(?m)^\[\d+,\d+\]\(\d+,\d+,\d+\)"));
    static QRC_XML: LazyLock<Regex> = LazyLock::new(|| re(r#"LyricContent=""#));
    static QRC_LINE: LazyLock<Regex> =
        LazyLock::new(|| re(r"(?m)^\[\d+,\d+\][^(<\n]*\(\d+,\d+\)"));
    static KRC_LINE: LazyLock<Regex> = LazyLock::new(|| re(r"(?m)^\[\d+,\d+\]<"));

    if raw.trim().is_empty() {
        return None;
    }

    // TTML is checked first: its `<p begin="…">` signature cannot collide with
    // the QRC/KRC/LRC shapes. A malformed TTML document falls through to the
    // rest instead of becoming an empty chart.
    if TTML.is_match(raw) {
        if let Some(doc) = parse_ttml(raw) {
            return Some(doc);
        }
    }

    if YRC_LINE.is_match(raw) {
        if let Some(doc) = parse_yrc(raw) {
            return Some(doc);
        }
    }

    if QRC_XML.is_match(raw) {
        if let Some(doc) = parse_qrc(raw) {
            return Some(doc);
        }
    }
    if QRC_LINE.is_match(raw) {
        if let Some(doc) = parse_qrc(raw).or_else(|| parse_krc(raw)) {
            return Some(doc);
        }
    }
    if KRC_LINE.is_match(raw) {
        if let Some(doc) = parse_krc(raw).or_else(|| parse_qrc(raw)) {
            return Some(doc);
        }
    }
    if let Some(doc) = parse_lrc(raw) {
        return Some(doc);
    }
    Some(parse_plain(raw))
}

/// Parse an imported local lyric file according to its extension, with auto-detection fallback.
pub fn parse_imported_lyrics(raw: &str, ext: &str) -> Option<ParsedLyrics> {
    if raw.trim().is_empty() {
        return None;
    }
    match ext.trim_start_matches('.').to_ascii_lowercase().as_str() {
        "ttml" | "xml" => parse_ttml(raw).or_else(|| parse_lyrics(raw)),
        "qrc" => parse_qrc(raw).or_else(|| parse_lyrics(raw)),
        "yrc" => parse_yrc(raw).or_else(|| parse_lyrics(raw)),
        "lrc" => parse_lrc(raw).or_else(|| parse_lyrics(raw)),
        _ => parse_lyrics(raw),
    }
}

#[cfg(test)]
mod krc_word_duration_tests {
    use super::*;

    #[test]
    fn parse_krc_preserves_word_duration_instead_of_stretching_to_next_line() {
        let raw = "[67649,17321]<0,191,0>Now <191,193,0>I'm <384,200,0>on <584,232,0>the <816,1618,0>outside\n\
                   [84970,3007]<0,182,0>Though <182,234,0>you <416,249,0>give <665,247,0>me <912,440,0>no <1352,1655,0>reason\n";
        let parsed = parse_krc(raw).expect("krc");
        assert_eq!(parsed.lines.len(), 2);
        let first = &parsed.lines[0];
        let last_word = first.words.last().expect("outside word");
        assert_eq!(last_word.text, "outside");
        assert_eq!(last_word.start, Some(68_465));
        assert_eq!(last_word.end, Some(70_083));
        assert_eq!(first.end, Some(70_083));
        let gap = parsed.lines[1].start.unwrap() - first.end.unwrap();
        assert_eq!(gap, 14_887);
    }

    #[test]
    fn parse_krc_falls_back_to_close_words_when_word_duration_is_zero() {
        let raw = "[1000,2000]<0,0,0>Hello <500,0,0>world\n[3000,1000]<0,500,0>Next\n";
        let parsed = parse_krc(raw).expect("krc");
        assert_eq!(parsed.lines[0].words[0].end, Some(1_500));
        assert_eq!(parsed.lines[0].words[1].end, Some(3_000));
    }

    #[test]
    fn parse_ttml_separates_x_roman_without_polluting_lyric_text() {
        let raw = r#"<tt><body><div><p begin="00:01.000" end="00:03.000"><span begin="00:01.000" end="00:02.000">夢</span><span begin="00:02.000" end="00:03.000">ならば</span><span ttm:role="x-roman">yu me na ra ba</span><span ttm:role="x-translation">如果是梦</span></p></div></body></tt>"#;
        let parsed = parse_ttml(raw).expect("ttml");
        assert_eq!(parsed.lines.len(), 1);
        assert_eq!(parsed.lines[0].text, "夢ならば");
        assert_eq!(parsed.lines[0].roma.as_deref(), Some("yu me na ra ba"));
        assert_eq!(parsed.lines[0].trans.as_deref(), Some("如果是梦"));
        assert_eq!(parsed.has_romanization, Some(true));
    }

    #[test]
    fn parse_lrc_merges_same_timestamp_bilingual_and_honors_blank_end_markers() {
        let raw = "\
[00:15.876] I feel so unsure
[00:15.876] 心是那么犹豫
[00:19.200] As I take your hand
[00:19.200] 当我牵起你的手
[00:24.500]
[00:40.000] Tonight the music seems so loud
[00:40.000] 今夜的音乐显得如此喧嚣
";
        let parsed = parse_lrc(raw).expect("bilingual lrc");
        assert!(parsed.has_translation);
        assert_eq!(parsed.lines.len(), 3);
        assert_eq!(parsed.lines[0].text, "I feel so unsure");
        assert_eq!(parsed.lines[0].trans.as_deref(), Some("心是那么犹豫"));
        assert_eq!(parsed.lines[0].end, Some(19_200));
        assert_eq!(parsed.lines[1].text, "As I take your hand");
        assert_eq!(parsed.lines[1].trans.as_deref(), Some("当我牵起你的手"));
        // Blank end-marker closes line 1 before the interlude.
        assert_eq!(parsed.lines[1].end, Some(24_500));
        assert_eq!(parsed.lines[2].start, Some(40_000));
    }

    #[test]
    fn parse_lrc_does_not_merge_zero_timestamp_credits_as_translation() {
        let raw = "\
[00:00.00] 作词 : 周杰伦
[00:00.00] 作曲 : 周杰伦
[00:05.00] 窗外的麻雀
[00:10.00] 在电线杆上多嘴
";
        let parsed = parse_lrc(raw).expect("lrc with credits");
        assert!(!parsed.has_translation);
        assert_eq!(parsed.lines.len(), 4);
        assert!(parsed.lines[0].trans.is_none());
        assert_eq!(parsed.lines[0].end, Some(5_000));
        assert_eq!(parsed.lines[1].end, Some(5_000));
    }

    #[test]
    fn parse_lrc_trilingual_separates_roma_and_trans() {
        let raw = "\
[00:01.00] 夢ならばどれほどよかったでしょう
[00:01.00] yume naraba dorehodo yokatta deshou
[00:01.00] 如果是梦的话该有多好
[00:06.00] 未だにあなたのことを夢にみる
[00:06.00] imada ni anata no koto o yume ni miru
[00:06.00] 至今仍会在梦中见到你
";
        let parsed = parse_lrc(raw).expect("trilingual lrc");
        assert!(parsed.has_translation);
        assert_eq!(parsed.has_romanization, Some(true));
        assert_eq!(parsed.lines.len(), 2);
        assert_eq!(parsed.lines[0].roma.as_deref(), Some("yume naraba dorehodo yokatta deshou"));
        assert_eq!(parsed.lines[0].trans.as_deref(), Some("如果是梦的话该有多好"));
    }

    #[test]
    fn decode_lyric_bytes_handles_utf8_utf16_and_gbk() {
        let text = "[00:01.00]你好世界";
        // UTF-8 with BOM
        let mut utf8_bom = vec![0xEF, 0xBB, 0xBF];
        utf8_bom.extend_from_slice(text.as_bytes());
        assert_eq!(decode_lyric_bytes(&utf8_bom), text);

        // UTF-16 LE with BOM
        let mut utf16_le = vec![0xFF, 0xFE];
        for u in text.encode_utf16() {
            utf16_le.extend_from_slice(&u.to_le_bytes());
        }
        assert_eq!(decode_lyric_bytes(&utf16_le), text);

        // GB18030 / GBK
        let (gbk, _, _) = encoding_rs::GB18030.encode(text);
        assert_eq!(decode_lyric_bytes(&gbk), text);
    }

    #[test]
    fn single_word_lines_preserve_word_timings_while_plain_lrc_stays_line_timed() {
        let ttml = r#"<tt xmlns="http://www.w3.org/ns/ttml" xmlns:ttm="http://www.w3.org/ns/ttml#metadata"><body><div>
            <p begin="1.000s" end="3.500s"><span begin="1.200s" end="2.800s">Yeah</span><span ttm:role="x-bg"><span begin="2.900s" end="3.400s">Ooh</span></span></p>
        </div></body></tt>"#;
        let parsed = parse_ttml(ttml).expect("single-word ttml");
        assert!(parsed.has_word_level);
        assert_eq!(parsed.lines[0].words.len(), 1);
        assert_eq!(parsed.lines[0].words[0].start, Some(1200));
        assert_eq!(parsed.lines[0].words[0].end, Some(2800));
        assert_eq!(parsed.lines[0].bg_words.as_ref().map(Vec::len), Some(1));

        let qrc = "[1000,2000]Always(1100,1500)\n";
        let pq = parse_qrc(qrc).expect("single-word qrc");
        assert!(pq.has_word_level);
        assert_eq!(pq.lines[0].words.len(), 1);

        let krc = "[1000,2000]<100,1500,0>Always\n";
        let pk = parse_krc(krc).expect("single-word krc");
        assert!(pk.has_word_level);
        assert_eq!(pk.lines[0].words.len(), 1);

        let plain_lrc = "[00:01.00]Always\n[00:03.00]Here\n";
        let pl = parse_lrc(plain_lrc).expect("plain lrc");
        assert!(!pl.has_word_level);
        assert!(pl.lines[0].words.is_empty());
    }

    #[test]
    fn qrc_and_krc_merge_embedded_bilingual_lines() {
        let qrc = "[47000,3000]You(47000,500) say(47500,500) they(48000,500) love(48500,500) me,(49000,1000)\n\
                   [47000,3000]你说他们爱我，\n\
                   [50000,3000]But(50000,500) I'm(50500,500) not(51000,500) magic,(51500,1500)\n\
                   [50000,3000]可我并非魔力，\n";
        let pq = parse_qrc(qrc).expect("bilingual qrc");
        assert!(pq.has_translation);
        assert!(pq.has_word_level);
        assert_eq!(pq.lines.len(), 2);
        assert_eq!(pq.lines[0].text, "You say they love me,");
        assert_eq!(pq.lines[0].trans.as_deref(), Some("你说他们爱我，"));
        assert_eq!(pq.lines[0].words.len(), 5);
        assert_eq!(pq.lines[1].trans.as_deref(), Some("可我并非魔力，"));

        let krc = "[47000,3000]<0,500,0>You <500,500,0>say\n\
                   [47000,3000]你说\n";
        let pk = parse_krc(krc).expect("bilingual krc");
        assert!(pk.has_translation);
        assert!(pk.has_word_level);
        assert_eq!(pk.lines.len(), 1);
        assert_eq!(pk.lines[0].trans.as_deref(), Some("你说"));
    }

    #[test]
    fn qrc_and_krc_merge_gap_stuffed_interleaved_bilingual_lines() {
        // Real QQ/Kugou gap-stuffed format (including a 20ms translation gap right before next English line).
        let qrc = "\
[1584,3950]Let(1584,1490) (3074,30)me(3104,290) (3394,0)down(3394,2140)，(5534,0)\n\
[5534,780]让(5534,156)我(5690,156)失(5846,156)望(6002,156)，(6158,156)\n\
[21144,4780]And(21144,310) (21454,0)gone(25464,460)，(25924,0)\n\
[25924,20]而(25924,5)如(25929,5)果(25934,5)你(25939,5)\n\
[25944,2000]I(25944,500) (26444,0)see(26444,1500)\n\
[27944,400]我(27944,100)看(28044,100)清(28144,100)了(28244,100)\n";
        let pq = parse_qrc(qrc).expect("gap-stuffed qrc");
        assert!(pq.has_translation);
        assert!(pq.has_word_level);
        assert_eq!(pq.lines.len(), 3);
        assert_eq!(pq.lines[0].text, "Let me down，");
        assert_eq!(pq.lines[0].trans.as_deref(), Some("让我失望，"));
        assert_eq!(pq.lines[1].text, "And gone，");
        assert_eq!(pq.lines[1].trans.as_deref(), Some("而如果你"));
        assert_eq!(pq.lines[2].text, "I see");
        assert_eq!(pq.lines[2].trans.as_deref(), Some("我看清了"));
    }
}
