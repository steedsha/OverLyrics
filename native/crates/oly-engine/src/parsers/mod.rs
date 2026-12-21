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

mod bilingual;
mod lrc;
mod qrc_krc;
mod ttml;
mod yrc;
#[cfg(test)]
mod tests;

use bilingual::*;
pub use lrc::parse_lrc;
pub use qrc_krc::{parse_krc, parse_plain, parse_qrc};
pub use ttml::{parse_ttml, parse_ttml_time};
pub use yrc::parse_yrc;
use yrc::strip_tags;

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
