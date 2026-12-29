//! Cross-language rescue helpers.
//!
//! Ported 1:1 from `tests/oracle/crosslang.js`. The rescue chain exists because
//! a Chinese track whose SMTC metadata is English will never match a mainland
//! source on the string layer: the title is a different language and the artist
//! is pinyin. Consensus over the first few candidates plus a duration window is
//! the only identity evidence left.

use std::collections::HashSet;
use std::sync::LazyLock;

use regex::Regex;

use crate::data::pinyin;
use crate::types::{Candidate, Track};
use crate::zhconv::to_simplified;

/// Any CJK ideograph.
pub static CJK_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\u{3400}-\u{4dbf}\u{4e00}-\u{9fff}]").expect("cjk"));

/// Version markers (Live / Remix / Cover) sorted to the bottom unless the playing track itself is versioned.
pub static VERSION_MARK_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)live|remix|演唱|concert|cover|翻唱").expect("version_mark"));

/// Two candidates within this window are considered the same recording.
pub const DURATION_IDENTITY_WINDOW_MS: f64 = 3500.0;

/// Lowercase, punctuation → space, traditional → simplified, collapse.
pub fn norm_txt(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.to_lowercase().chars() {
        if c.is_alphanumeric() || c.is_whitespace() {
            out.push(c);
        } else {
            out.push(' ');
        }
    }
    let simplified = to_simplified(&out);
    simplified.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// `Yanzi Sun` → `["Yanzi Sun", "Sun Yanzi"]`; a single word stays alone.
///
/// The swap only applies when the *whole* trimmed string is printable ASCII
/// (`/^[\x20-\x7e]+$/`), so `"Hello，世界！"` keeps its single unsplit form even
/// though it contains spaces.
pub fn artist_name_variants(name: &str) -> Vec<String> {
    let raw = name.trim();
    if raw.is_empty() {
        return Vec::new();
    }
    let tokens: Vec<&str> = raw.split_whitespace().collect();
    let printable_ascii = raw.chars().all(|c| ('\u{20}'..='\u{7e}').contains(&c));
    if tokens.len() == 2 && printable_ascii {
        let swapped = format!("{} {}", tokens[1], tokens[0]);
        if swapped.to_lowercase() != raw.to_lowercase() {
            return vec![raw.to_string(), swapped];
        }
    }
    vec![raw.to_string()]
}

/// Generate romanized (pinyin) search variants for a Chinese artist name so LRCLIB
/// can be queried when SMTC provided a Chinese artist with an English song title.
pub fn chinese_artist_pinyin_variants(zh_artist: &str) -> Vec<String> {
    let simplified = to_simplified(zh_artist.trim());
    let syllables: Vec<&str> = simplified
        .chars()
        .filter(|c| CJK_RE.is_match(&c.to_string()))
        .filter_map(|c| pinyin::lookup(c).and_then(|s| s.split(',').next()))
        .collect();
    let mut out = Vec::new();
    match syllables.len() {
        0 => {}
        1 => out.push(syllables[0].to_string()),
        2 => {
            out.push(format!("{} {}", syllables[0], syllables[1]));
            out.push(format!("{} {}", syllables[1], syllables[0]));
        }
        3 => {
            out.push(format!("{} {}{}", syllables[0], syllables[1], syllables[2]));
            out.push(format!("{}{} {}", syllables[1], syllables[2], syllables[0]));
        }
        _ => out.push(syllables.join(" ")),
    }
    out
}

/// Strip a parenthetical remark (both widths) from the tail.
pub(crate) fn strip_parens(s: &str) -> String {
    let mut out = s.to_string();
    for (open, close) in [('(', ')'), ('\u{FF08}', '\u{FF09}')] {
        if let (Some(i), Some(j)) = (out.find(open), out.rfind(close)) {
            if j > i {
                out = format!("{}{}", &out[..i], &out[j + close.len_utf8()..]);
            }
        }
    }
    out.trim().to_string()
}

/// `綠光 - Green Light` → `綠光` when the right half is the wanted title.
///
/// `zh_artist` short-circuits the check: when the prefix is the known Chinese
/// artist name, the other half is the title and is returned instead.
pub fn parse_chinese_title(track_name: &str, want_title: &str, zh_artist: Option<&str>) -> Option<String> {
    let idx = track_name.find(" - ")?;
    let pre = track_name[..idx].trim();
    let post = track_name[idx + 3..].trim();
    if pre.is_empty() || post.is_empty() || !CJK_RE.is_match(pre) {
        return None;
    }
    if let Some(zh) = zh_artist {
        if !zh.trim().is_empty() && norm_txt(pre) == norm_txt(zh) {
            return Some(post.to_string());
        }
    }
    let stripped = strip_parens(post);
    let target = norm_txt(want_title);
    if !target.is_empty() && norm_txt(&stripped).contains(&target) {
        return Some(pre.to_string());
    }
    None
}

/// The most common Chinese artist among the first five entries of each list.
pub fn consensus_chinese_artist(lists: &[Vec<String>]) -> Option<String> {
    let mut counts: std::collections::HashMap<String, usize> = std::collections::HashMap::new();
    for list in lists {
        for name in list.iter().take(5) {
            if CJK_RE.is_match(name) {
                *counts.entry(name.trim().to_string()).or_default() += 1;
            }
        }
    }
    counts
        .into_iter()
        .filter(|(_, n)| *n >= 3)
        .max_by_key(|(_, n)| *n)
        .map(|(name, _)| name)
}

fn cand_duration_ms(c: &Candidate) -> f64 {
    c.duration_ms
        .filter(|d| d.is_finite() && *d > 0.0)
        .or_else(|| {
            c.duration_sec
                .filter(|d| d.is_finite() && *d > 0.0)
                .map(|d| d * 1000.0)
        })
        .unwrap_or(0.0)
}

/// Variant-aware bilingual title parser: checks any of `want_titles` against the right half.
pub fn parse_chinese_title_with_variants(
    track_name: &str,
    want_titles: &[String],
    zh_artist: Option<&str>,
) -> Option<String> {
    let idx = track_name.find(" - ")?;
    let pre = track_name[..idx].trim();
    let post = track_name[idx + 3..].trim();
    if pre.is_empty() || post.is_empty() || !CJK_RE.is_match(pre) {
        return None;
    }
    let pre_clean = strip_parens(pre);
    if !pre_clean.is_empty() && CJK_RE.is_match(&pre_clean) {
        let post_norm = norm_txt(&strip_parens(post));
        if want_titles.iter().any(|w| {
            let nw = norm_txt(w);
            !nw.is_empty() && post_norm.contains(&nw)
        }) {
            return Some(pre_clean);
        }
    }
    if let Some(zh) = zh_artist {
        let post_clean = strip_parens(post);
        if !zh.trim().is_empty()
            && !pre_clean.is_empty()
            && norm_txt(&pre_clean) == norm_txt(zh)
            && !post_clean.is_empty()
            && CJK_RE.is_match(&post_clean)
        {
            return Some(post_clean);
        }
    }
    None
}

/// Extract up to 3 distinct Chinese title candidates from LRCLIB entries, ordered by
/// duration proximity to `duration_ms`. When `require_strict_duration` is true (e.g.
/// title-only LRCLIB lookup when SMTC artist is already Chinese), entries without a
/// matching duration within `±DURATION_IDENTITY_WINDOW_MS` are rejected.
pub fn extract_chinese_titles(
    entries: &[Candidate],
    want_titles: &[String],
    zh_artist: Option<&str>,
    duration_ms: Option<f64>,
    require_strict_duration: bool,
) -> Vec<String> {
    let want_dur = duration_ms.filter(|d| d.is_finite() && *d > 0.0).unwrap_or(0.0);
    if require_strict_duration && want_dur <= 0.0 {
        return Vec::new();
    }
    let mut ranked: Vec<(&Candidate, i32, f64)> = entries
        .iter()
        .filter_map(|e| {
            let d = cand_duration_ms(e);
            if want_dur > 0.0 && d > 0.0 {
                let diff = (d - want_dur).abs();
                if diff > DURATION_IDENTITY_WINDOW_MS {
                    return None;
                }
                Some((e, 0, diff))
            } else {
                Some((e, 1, 0.0))
            }
        })
        .collect();
    ranked.sort_by(|a, b| {
        a.1.cmp(&b.1)
            .then_with(|| a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal))
    });

    let mut seen = HashSet::new();
    let mut out = Vec::new();
    for (e, _, _) in ranked {
        if let Some(zh) = parse_chinese_title_with_variants(&e.title, want_titles, zh_artist) {
            let key = norm_txt(&zh);
            if !key.is_empty() && seen.insert(key) {
                out.push(zh);
                if out.len() >= 3 {
                    break;
                }
            }
        }
    }
    out
}

/// Three-gate verification for rescued Chinese-source candidates:
/// 1. Artist matches `zh_artist` after `norm_txt` (handles Simplified/Traditional differences);
/// 2. Title contains `zh_title` after `norm_txt`;
/// 3. Duration falls within `±3.5 s` when SMTC duration is known (or excludes Live/Remix when unknown).
pub fn pick_l1_candidate(
    rows: &[Candidate],
    zh_artist: &str,
    zh_title: &str,
    duration_ms: Option<f64>,
    want_versioned: bool,
) -> Option<Candidate> {
    let zh_artist_n = norm_txt(zh_artist);
    let zh_title_n = norm_txt(zh_title);
    if zh_artist_n.is_empty() || zh_title_n.is_empty() {
        return None;
    }
    let mut ok: Vec<&Candidate> = rows
        .iter()
        .filter(|c| {
            let artists = c.artist_list().unwrap_or_default();
            let artist_match = artists.iter().any(|a| {
                let na = norm_txt(a);
                !na.is_empty() && (na == zh_artist_n || na.contains(&zh_artist_n))
            });
            artist_match && norm_txt(&c.title).contains(&zh_title_n)
        })
        .collect();
    if ok.is_empty() {
        return None;
    }
    ok.sort_by_key(|c| {
        let v = VERSION_MARK_RE.is_match(&c.title);
        if want_versioned { !v } else { v }
    });

    let want_dur = duration_ms.filter(|d| d.is_finite() && *d > 0.0).unwrap_or(0.0);
    if want_dur > 0.0 {
        let mut near: Vec<(&Candidate, f64)> = ok
            .into_iter()
            .filter_map(|c| {
                let d = cand_duration_ms(c);
                if d > 0.0 {
                    let diff = (d - want_dur).abs();
                    if diff <= DURATION_IDENTITY_WINDOW_MS {
                        return Some((c, diff));
                    }
                }
                None
            })
            .collect();
        near.sort_by(|a, b| {
            let av = VERSION_MARK_RE.is_match(&a.0.title);
            let bv = VERSION_MARK_RE.is_match(&b.0.title);
            let vo = if want_versioned {
                (!av).cmp(&(!bv))
            } else {
                av.cmp(&bv)
            };
            vo.then_with(|| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
        });
        near.first().map(|(c, _)| (*c).clone())
    } else {
        if !want_versioned {
            ok.retain(|c| !VERSION_MARK_RE.is_match(&c.title));
        }
        ok.first().map(|c| (*c).clone())
    }
}

/// Fallback LRCLIB entry picker (line-level synced lyrics). Rejects explicit duration conflicts.
pub fn pick_lrclib_entry(
    entries: &[Candidate],
    title_variants: &[String],
    artist_variants: &[String],
    duration_ms: Option<f64>,
) -> Option<Candidate> {
    let titles: Vec<String> = title_variants
        .iter()
        .map(|t| norm_txt(t))
        .filter(|t| !t.is_empty())
        .collect();
    let artists: Vec<String> = artist_variants
        .iter()
        .map(|a| norm_txt(a))
        .filter(|a| !a.is_empty())
        .collect();
    if titles.is_empty() || artists.is_empty() {
        return None;
    }
    let want_dur = duration_ms.filter(|d| d.is_finite() && *d > 0.0).unwrap_or(0.0);
    let mut rel: Vec<(&Candidate, f64)> = entries
        .iter()
        .filter_map(|e| {
            let t = norm_txt(&e.title);
            let a = norm_txt(&e.artist_list().unwrap_or_default().join(" "));
            if t.is_empty() || a.is_empty() {
                return None;
            }
            if !titles.iter().any(|x| t.contains(x)) {
                return None;
            }
            if !artists.iter().any(|x| a.contains(x) || x.contains(&a)) {
                return None;
            }
            let d = cand_duration_ms(e);
            if want_dur > 0.0 && d > 0.0 && (d - want_dur).abs() > DURATION_IDENTITY_WINDOW_MS {
                return None;
            }
            let score = if want_dur > 0.0 && d > 0.0 {
                1e6 - (d - want_dur).abs()
            } else {
                0.0
            };
            Some((e, score))
        })
        .collect();
    rel.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(std::cmp::Ordering::Equal));
    rel.first().map(|(e, _)| (*e).clone())
}

/// Detects the dominant script/language fingerprint of original lyric lines:
/// `"ja"` (kana >= 5%), `"ko"` (hangul >= 3%), `"zh"` (CJK >= 20%),
/// `"es"` (Latin >= 60% with Spanish diacritics or common stopwords), or `"lat"`.
pub fn detect_lyrics_script(lines: &[String]) -> Option<&'static str> {
    let mut cjk = 0usize;
    let mut kana = 0usize;
    let mut hangul = 0usize;
    let mut latin = 0usize;
    let mut es_acc = 0usize;
    let mut es_words = 0usize;

    for line in lines {
        for ch in line.chars() {
            match ch {
                '\u{3400}'..='\u{4DBF}' | '\u{4E00}'..='\u{9FFF}' => cjk += 1,
                '\u{3040}'..='\u{30FF}' => kana += 1,
                '\u{AC00}'..='\u{D7AF}' | '\u{1100}'..='\u{11FF}' => hangul += 1,
                'a'..='z' | 'A'..='Z' => latin += 1,
                'á' | 'é' | 'í' | 'ó' | 'ú' | 'ñ' | 'ü' | '¿' | '¡'
                | 'Á' | 'É' | 'Í' | 'Ó' | 'Ú' | 'Ñ' => {
                    latin += 1;
                    es_acc += 1;
                }
                _ => {}
            }
        }
        for tok in line.split(|c: char| !c.is_alphabetic()) {
            let low = tok.to_lowercase();
            if matches!(
                low.as_str(),
                "que" | "los" | "las" | "una" | "por" | "para" | "como"
                    | "pero" | "tengo" | "quiero" | "contigo" | "noche" | "siempre" | "todo"
            ) {
                es_words += 1;
            }
        }
    }

    let tot = cjk + kana + hangul + latin;
    if tot < 12 {
        return None;
    }
    if kana * 100 / tot >= 5 {
        return Some("ja");
    }
    if hangul * 100 / tot >= 3 {
        return Some("ko");
    }
    if cjk * 100 / tot >= 20 {
        return Some("zh");
    }
    if latin * 100 / tot >= 60 && (es_acc * 100 / latin.max(1) >= 2 || es_words >= 4) {
        return Some("es");
    }
    if latin * 100 / tot >= 50 {
        return Some("lat");
    }
    None
}

/// True when `cand_title` carries an explicit language-version tag (e.g. `Mandarin Version`,
/// `Spanish Ver.`, `国语版`) that was not requested by `track_title`.
pub fn has_unrequested_language_version_tag(track_title: &str, cand_title: &str) -> bool {
    let want = track_title.to_lowercase();
    let cand = cand_title.to_lowercase();
    const TAGS: &[(&str, &[&str])] = &[
        ("mandarin", &["mandarin", "国语", "國語", "中文"]),
        ("chinese ver", &["chinese", "中文", "国语", "國語", "mandarin"]),
        ("cantonese", &["cantonese", "粤语", "粵語"]),
        ("spanish ver", &["spanish", "español", "espanol", "西语", "西班牙"]),
        ("versión español", &["spanish", "español", "espanol", "西语"]),
        ("japanese ver", &["japanese", "日文", "日语", "日本語"]),
        ("korean ver", &["korean", "韩文", "韩语", "한국어"]),
        ("english ver", &["english", "英文", "英语"]),
        ("国语版", &["国语", "國語", "mandarin", "中文"]),
        ("國語版", &["国语", "國語", "mandarin", "中文"]),
        ("粤语版", &["粤语", "粵語", "cantonese"]),
        ("粵語版", &["粤语", "粵語", "cantonese"]),
        ("中文版", &["中文", "chinese", "mandarin", "国语", "國語"]),
        ("日文版", &["日文", "日语", "japanese", "日本語"]),
        ("日语版", &["日文", "日语", "japanese", "日本語"]),
        ("韩文版", &["韩文", "韩语", "korean"]),
        ("西语版", &["西语", "spanish", "español"]),
        ("英文版", &["英文", "英语", "english"]),
    ];
    for (needle, allow_if_want_has) in TAGS {
        if cand.contains(needle) && !allow_if_want_has.iter().any(|k| want.contains(k)) {
            return true;
        }
    }
    false
}

/// True when `s` contains Japanese kana or Korean hangul.
/// Used to prevent Japanese/Korean artists written in kanji (e.g. `米津玄師`)
/// from being misclassified as Chinese artists during cross-language rescue.
pub(crate) fn has_kana_or_hangul(s: &str) -> bool {
    s.chars().any(|c| {
        matches!(
            c,
            '\u{3040}'..='\u{30FF}' | '\u{AC00}'..='\u{D7AF}' | '\u{1100}'..='\u{11FF}'
        )
    })
}

fn has_cjk_kana_hangul(s: &str) -> bool {
    s.chars().any(|c| {
        matches!(
            c,
            '\u{3400}'..='\u{4DBF}'
                | '\u{4E00}'..='\u{9FFF}'
                | '\u{3040}'..='\u{30FF}'
                | '\u{AC00}'..='\u{D7AF}'
                | '\u{1100}'..='\u{11FF}'
        )
    })
}

fn scripts_mutually_exclusive(consensus: &str, cand: &str) -> bool {
    match (consensus, cand) {
        ("zh", "es" | "lat") | ("es" | "lat", "zh" | "ja" | "ko") => true,
        ("ja", "es" | "zh" | "ko") | ("ko", "es" | "zh" | "ja") => true,
        _ => false,
    }
}

/// Composes common NFD combining diacritics into NFC so `Revelacio\u{0301}n`
/// matches `Revelación` while preserving accent distinctions (`Revelation` != `Revelación`).
fn norm_album_exact(s: &str) -> String {
    static BRACKET_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\s*[\(\[（【].*?[\)\]）】]\s*").expect("album bracket"));
    let mut nfc = String::with_capacity(s.len());
    let mut chars = s.trim().chars().peekable();
    while let Some(ch) = chars.next() {
        let composed = match (ch, chars.peek().copied()) {
            ('a', Some('\u{0301}')) | ('A', Some('\u{0301}')) => Some(if ch == 'a' { 'á' } else { 'Á' }),
            ('e', Some('\u{0301}')) | ('E', Some('\u{0301}')) => Some(if ch == 'e' { 'é' } else { 'É' }),
            ('i', Some('\u{0301}')) | ('I', Some('\u{0301}')) => Some(if ch == 'i' { 'í' } else { 'Í' }),
            ('o', Some('\u{0301}')) | ('O', Some('\u{0301}')) => Some(if ch == 'o' { 'ó' } else { 'Ó' }),
            ('u', Some('\u{0301}')) | ('U', Some('\u{0301}')) => Some(if ch == 'u' { 'ú' } else { 'Ú' }),
            ('n', Some('\u{0303}')) | ('N', Some('\u{0303}')) => Some(if ch == 'n' { 'ñ' } else { 'Ñ' }),
            ('u', Some('\u{0308}')) | ('U', Some('\u{0308}')) => Some(if ch == 'u' { 'ü' } else { 'Ü' }),
            ('c', Some('\u{0327}')) | ('C', Some('\u{0327}')) => Some(if ch == 'c' { 'ç' } else { 'Ç' }),
            ('a', Some('\u{0300}')) | ('A', Some('\u{0300}')) => Some(if ch == 'a' { 'à' } else { 'À' }),
            ('e', Some('\u{0300}')) | ('E', Some('\u{0300}')) => Some(if ch == 'e' { 'è' } else { 'È' }),
            _ => None,
        };
        if let Some(c) = composed {
            let _ = chars.next();
            nfc.push(c);
        } else {
            nfc.push(ch);
        }
    }
    let lowered = nfc.to_lowercase();
    let stripped = BRACKET_RE.replace_all(&lowered, " ");
    stripped.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Arbitrates competing lyric scripts without letting Pass-1 version tags poison
/// the script vote or letting low-match (`<80%`) junk override exact track matches:
/// 1. NFC diacritic-preserving album match (unique script).
/// 2. Explicit East Asian characters in playing track metadata.
/// 3. Duration proximity (top-2 median per script) for same-title multi-language releases.
/// 4. Clear untagged cross-source consensus (>=2 untagged sources vs 0 rivals), or
///    single strong script (>=2 sources at >=80%) sinking weaker `<80%` outliers.
/// Ties with no distinguishing signal stay unmarked instead of accusing the real song.
pub fn mark_language_mismatches(track: &Track, list: &mut [Candidate]) {
    let track_has_east_asian = has_cjk_kana_hangul(&track.title)
        || track.artist.as_deref().is_some_and(has_cjk_kana_hangul)
        || track
            .artists
            .as_ref()
            .is_some_and(|v| v.iter().any(|a| has_cjk_kana_hangul(a)));
    let want_album = track.album.as_deref().map(norm_album_exact).filter(|s| !s.is_empty());
    let want_dur_ms = track.duration_ms.filter(|&d| d > 0.0);

    for c in list.iter_mut() {
        c.language_mismatch = None;
    }

    // Collect full high-confidence script distribution before applying any tag flags.
    let mut script_sources: std::collections::HashMap<&str, HashSet<&str>> =
        std::collections::HashMap::new();
    let mut script_untagged_sources: std::collections::HashMap<&str, HashSet<&str>> =
        std::collections::HashMap::new();
    let mut script_dur_errs: std::collections::HashMap<&str, Vec<f64>> =
        std::collections::HashMap::new();
    let mut script_exact_album: HashSet<&str> = HashSet::new();

    for c in list.iter() {
        if c.probe_failed == Some(true) {
            continue;
        }
        let Some(script) = c.verified.as_ref().and_then(|v| v.script.as_deref()) else {
            continue;
        };
        let pct = c.match_info.map(|m| m.percent).or(c.percent).unwrap_or(0.0);
        if pct < 80.0 {
            continue;
        }
        script_sources
            .entry(script)
            .or_default()
            .insert(c.source.as_str());
        if !has_unrequested_language_version_tag(&track.title, &c.title) {
            script_untagged_sources
                .entry(script)
                .or_default()
                .insert(c.source.as_str());
        }
        if let (Some(want_ms), Some(cand_ms)) = (want_dur_ms, c.resolved_duration_ms()) {
            let err_s = (cand_ms - want_ms).abs() / 1000.0;
            script_dur_errs.entry(script).or_default().push(err_s);
        }
        if let (Some(want_alb), Some(cand_alb)) = (want_album.as_deref(), c.album.as_deref()) {
            if !cand_alb.trim().is_empty() && norm_album_exact(cand_alb) == want_alb {
                script_exact_album.insert(script);
            }
        }
    }

    let present: Vec<&str> = script_sources.keys().copied().collect();
    let has_conflict = present.iter().enumerate().any(|(i, a)| {
        present[i + 1..].iter().any(|b| scripts_mutually_exclusive(a, b))
    });

    enum Verdict {
        Script(String),
        TrackEastAsianOnly,
        None,
    }

    let verdict = if present.len() >= 2 && has_conflict {
        let mut chosen: Option<&str> = None;
        // 1. Exact NFC diacritic-preserving album match (unique script).
        let alb_hits: Vec<&str> = present
            .iter()
            .copied()
            .filter(|s| script_exact_album.contains(s))
            .collect();
        if alb_hits.len() == 1 {
            chosen = Some(alb_hits[0]);
        }
        // 2. Playing track metadata contains East Asian script.
        if chosen.is_none() && track_has_east_asian {
            let ea_hits: Vec<&str> = present
                .iter()
                .copied()
                .filter(|s| matches!(*s, "zh" | "ja" | "ko"))
                .collect();
            if ea_hits.len() == 1 {
                chosen = Some(ea_hits[0]);
            }
        }
        // 3. Duration proximity (top-2 median per script rejects live/medley outliers).
        if chosen.is_none() && want_dur_ms.is_some() {
            let mut stats: Vec<(&str, f64, f64)> = present
                .iter()
                .copied()
                .filter_map(|s| {
                    let mut errs = script_dur_errs.get(s)?.clone();
                    if errs.is_empty() {
                        return None;
                    }
                    errs.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
                    let take_n = errs.len().min(2);
                    let med = errs[..take_n].iter().sum::<f64>() / take_n as f64;
                    Some((s, med, errs[0]))
                })
                .collect();
            stats.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal));
            if stats.len() >= 2 {
                let (s0, m0, b0) = stats[0];
                let (_, m1, _) = stats[1];
                if (m0 <= 1.5 && (m1 - m0) >= 1.2)
                    || (b0 <= 0.6 && m1 >= 1.3 && (m1 - m0) >= 0.8)
                {
                    chosen = Some(s0);
                }
            }
        }
        // 4. Clear untagged cross-source consensus (>=2 untagged vs 0 rivals).
        if chosen.is_none() {
            let mut untagged_ranked: Vec<(&str, usize)> = present
                .iter()
                .copied()
                .map(|s| {
                    (
                        s,
                        script_untagged_sources.get(s).map_or(0, HashSet::len),
                    )
                })
                .collect();
            untagged_ranked.sort_by(|a, b| b.1.cmp(&a.1));
            if untagged_ranked[0].1 >= 2
                && untagged_ranked.get(1).is_none_or(|(_, n)| *n == 0)
            {
                chosen = Some(untagged_ranked[0].0);
            }
        }
        chosen
            .map(|s| Verdict::Script(s.to_string()))
            .unwrap_or(Verdict::None)
    } else if present.len() == 1 {
        let only = present[0];
        if track_has_east_asian && matches!(only, "es" | "lat") {
            Verdict::TrackEastAsianOnly
        } else if script_sources.get(only).is_some_and(|s| s.len() >= 2) {
            // Single strong consensus (>=2 sources at >=80%) marks weaker `<80%` outliers.
            Verdict::Script(only.to_string())
        } else {
            Verdict::None
        }
    } else {
        Verdict::None
    };

    for c in list.iter_mut() {
        let cand_script = c.verified.as_ref().and_then(|v| v.script.as_deref());
        let cand_meta_ea = has_cjk_kana_hangul(&c.title)
            || c.artist.as_deref().is_some_and(has_cjk_kana_hangul)
            || c.artists
                .as_ref()
                .is_some_and(|v| v.iter().any(|a| has_cjk_kana_hangul(a)));
        match &verdict {
            Verdict::Script(win) => {
                if let Some(sc) = cand_script {
                    if scripts_mutually_exclusive(win, sc) {
                        c.language_mismatch = Some(true);
                    }
                }
            }
            Verdict::TrackEastAsianOnly => {
                if matches!(cand_script, Some("es" | "lat")) && !cand_meta_ea {
                    c.language_mismatch = Some(true);
                }
            }
            Verdict::None => {
                if has_unrequested_language_version_tag(&track.title, &c.title) {
                    c.language_mismatch = Some(true);
                } else if track_has_east_asian
                    && matches!(cand_script, Some("es" | "lat"))
                    && !cand_meta_ea
                {
                    c.language_mismatch = Some(true);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn norms_and_variants() {
        assert_eq!(
            norm_txt("  Hello\u{ff0c}\u{4e16}\u{754c}\u{ff01}  "),
            "hello 世界"
        );
        assert_eq!(norm_txt("我懷念的"), "我怀念的");
        assert_eq!(artist_name_variants("Yanzi Sun"), vec!["Yanzi Sun", "Sun Yanzi"]);
        assert_eq!(artist_name_variants("Adele"), vec!["Adele"]);
    }

    #[test]
    fn chinese_prefix_is_recovered() {
        assert_eq!(
            parse_chinese_title("綠光 - Green Light", "Green Light", Some("Yanzi Sun")),
            Some("綠光".to_string())
        );
        assert_eq!(parse_chinese_title("Green Light", "Green Light", None), None);
    }

    #[test]
    fn script_detection_handles_mixed_and_east_asian_lyrics() {
        // Mixed Chinese + English (Green Light) -> zh
        let gl = vec![
            "Green light's right here".to_string(),
            "期待着一个幸运和一个冲击".to_string(),
            "多么奇妙的际遇 翻越过前面山顶和层层白云".to_string(),
        ];
        assert_eq!(detect_lyrics_script(&gl), Some("zh"));

        // Korean with heavy English (Super Shy) -> ko
        let ss = vec![
            "I'm super shy super shy".to_string(),
            "But wait a minute while I make you mine".to_string(),
            "떨리는 지금도 you're on my mind".to_string(),
        ];
        assert_eq!(detect_lyrics_script(&ss), Some("ko"));

        // Japanese with kanji + kana -> ja
        let lemon = vec!["夢ならばどれほどよかったでしょう".to_string()];
        assert_eq!(detect_lyrics_script(&lemon), Some("ja"));

        // Spanish -> es
        let es = vec![
            "Sí sabes que ya llevo un rato mirándote".to_string(),
            "Tengo que bailar contigo hoy".to_string(),
        ];
        assert_eq!(detect_lyrics_script(&es), Some("es"));
    }

    #[test]
    fn language_mismatch_sinks_mandarin_despacito_and_metadata_conflicts() {
        let track = Track {
            title: "Despacito".into(),
            artist: Some("Luis Fonsi".into()),
            ..Default::default()
        };
        let mut list = vec![
            Candidate {
                source: "kugou".into(),
                id: "1".into(),
                title: "Despacito 缓缓 (Mandarin Version)".into(),
                percent: Some(90.0),
                verified: Some(crate::types::Verified {
                    script: Some("zh".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            Candidate {
                source: "netease".into(),
                id: "2".into(),
                title: "Despacito".into(),
                percent: Some(95.0),
                verified: Some(crate::types::Verified {
                    script: Some("es".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
            Candidate {
                source: "lrclib".into(),
                id: "3".into(),
                title: "Despacito".into(),
                percent: Some(95.0),
                verified: Some(crate::types::Verified {
                    script: Some("es".into()),
                    ..Default::default()
                }),
                ..Default::default()
            },
        ];
        mark_language_mismatches(&track, &mut list);
        assert_eq!(list[0].language_mismatch, Some(true));
        assert_eq!(list[1].language_mismatch, None);
        assert_eq!(list[2].language_mismatch, None);
    }

    #[test]
    fn gloria_bilingual_arbitration_and_nfc_album_matching() {
        assert_eq!(norm_album_exact("Revelacio\u{0301}n"), "revelación");
        assert_ne!(norm_album_exact("Revelacio\u{0301}n"), norm_album_exact("Revelation"));

        let cand = |source: &str, id: &str, title: &str, album: &str, dur_ms: f64, pct: f64, script: &str| Candidate {
            source: source.into(),
            id: id.into(),
            title: title.into(),
            album: Some(album.into()),
            duration_ms: Some(dur_ms),
            percent: Some(pct),
            verified: Some(crate::types::Verified {
                script: Some(script.into()),
                ..Default::default()
            }),
            ..Default::default()
        };

        // Chinese GLORIA 4:05: even if NetEase carries "(中文版)", it must not poison Pass 2.
        let zh_track = Track {
            title: "GLORIA".into(),
            artist: Some("G.E.M.".into()),
            album: Some("Revelation".into()),
            duration_ms: Some(245_000.0),
            ..Default::default()
        };
        let mut zh_list = vec![
            cand("netease", "1", "Gloria", "Revelacio\u{0301}n", 247_000.0, 90.0, "es"),
            cand("apple", "2", "Gloria", "Revelacio\u{0301}n", 247_000.0, 99.0, "es"),
            cand("apple", "3", "GLORIA", "Revelation", 245_000.0, 100.0, "zh"),
            cand("netease", "4", "GLORIA (中文版)", "启示录", 245_000.0, 90.0, "zh"),
        ];
        mark_language_mismatches(&zh_track, &mut zh_list);
        assert_eq!(zh_list[0].language_mismatch, Some(true));
        assert_eq!(zh_list[1].language_mismatch, Some(true));
        assert_eq!(zh_list[2].language_mismatch, None);
        assert_eq!(zh_list[3].language_mismatch, None);

        // Spanish GLORIA 4:07 with NFD/NFC mismatch must select Spanish cleanly.
        let es_track = Track {
            title: "GLORIA".into(),
            artist: Some("G.E.M.".into()),
            album: Some("Revelación".into()),
            duration_ms: Some(247_000.0),
            ..Default::default()
        };
        let mut es_list = vec![
            cand("netease", "1", "GLORIA", "启示录", 245_000.0, 98.8, "zh"),
            cand("netease", "2", "Gloria", "Revelacio\u{0301}n", 247_000.0, 100.0, "es"),
        ];
        mark_language_mismatches(&es_track, &mut es_list);
        assert_eq!(es_list[0].language_mismatch, Some(true));
        assert_eq!(es_list[1].language_mismatch, None);

        // Green Light: 75.8% Korean junk must not outvote the 100% Chinese match.
        let gl_track = Track {
            title: "Green Light".into(),
            artist: Some("Yanzi Sun".into()),
            album: Some("Kite".into()),
            duration_ms: Some(193_000.0),
            ..Default::default()
        };
        let mut gl_list = vec![
            cand("netease", "1", "Green Light", "No Way Home", 118_000.0, 75.8, "ko"),
            cand("kugou", "2", "Green Light", "Kiss My Lips", 240_000.0, 75.8, "ko"),
            cand("qq", "3", "Green Light", "Kiss My Lips", 240_000.0, 75.8, "ko"),
            cand("lrclib", "4", "Green Light", "Kite", 192_000.0, 100.0, "zh"),
        ];
        mark_language_mismatches(&gl_track, &mut gl_list);
        assert_eq!(gl_list[3].language_mismatch, None);

        // Strong single consensus (>=2 sources at >=80%) still sinks a weak `<80%` outlier.
        let mhwgo_track = Track {
            title: "My Heart Will Go On".into(),
            artist: Some("Celine Dion".into()),
            album: Some("Let's Talk About Love".into()),
            duration_ms: Some(280_000.0),
            ..Default::default()
        };
        let mut mhwgo_list = vec![
            cand("netease", "1", "My Heart Will Go On", "X", 263_000.0, 75.8, "zh"),
            cand("kugou", "2", "My Heart Will Go On", "Let's Talk About Love", 280_000.0, 95.0, "lat"),
            cand("qq", "3", "My Heart Will Go On", "Let's Talk About Love", 280_000.0, 95.0, "lat"),
        ];
        mark_language_mismatches(&mhwgo_track, &mut mhwgo_list);
        assert_eq!(mhwgo_list[0].language_mismatch, Some(true));
        assert_eq!(mhwgo_list[1].language_mismatch, None);
        assert_eq!(mhwgo_list[2].language_mismatch, None);
    }
}
