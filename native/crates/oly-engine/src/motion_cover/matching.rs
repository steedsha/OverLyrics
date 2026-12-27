use super::*;

fn is_cjk_char(ch: char) -> bool {
    matches!(
        ch,
        '\u{3040}'..='\u{30ff}'
            | '\u{3400}'..='\u{4dbf}'
            | '\u{4e00}'..='\u{9fff}'
            | '\u{ac00}'..='\u{d7af}'
    )
}

fn is_bracket_char(ch: char) -> bool {
    matches!(ch, '(' | ')' | '[' | ']' | '（' | '）' | '【' | '】' | '「' | '」')
}

fn is_tight_punct(ch: char) -> bool {
    matches!(ch, ':' | ',' | '/' | '·')
}

pub fn norm(value: &str) -> String {
    let simplified = crate::zhconv::to_simplified(&value.to_lowercase());
    let chars: Vec<char> = simplified.chars().collect();
    let mut mapped = Vec::with_capacity(chars.len());
    for (i, &ch) in chars.iter().enumerate() {
        let m = match ch {
            '\u{2018}' | '\u{2019}' | '\u{02bc}' => '\'',
            '\u{201c}' | '\u{201d}' => '"',
            '\u{3000}' => ' ',
            '\u{ff01}'..='\u{ff5e}' => char::from_u32(ch as u32 - 0xfee0).unwrap_or(ch),
            '\u{30fb}' | '\u{2027}' | '\u{2022}' | '\u{00b7}' | '\u{ff65}' => '·',
            '.' if i > 0
                && i + 1 < chars.len()
                && is_cjk_char(chars[i - 1])
                && is_cjk_char(chars[i + 1]) =>
            {
                '·'
            }
            other if other.is_whitespace() => ' ',
            other => other,
        };
        mapped.push(m);
    }

    // Strip brackets while dropping spaces that only separated text from a non-ASCII
    // bracketed tag (`冬 未了 (苏打绿版)` == `冬 未了(苏打绿版)`), yet keeping word spaces
    // before ASCII tokens like `(feat. ...)` or `(Live)`.
    let mut out = String::with_capacity(mapped.len());
    let mut pending_space = false;
    let mut space_before_bracket = false;
    let mut prev_emitted: Option<char> = None;

    for ch in mapped {
        if ch == ' ' {
            if prev_emitted.is_some() {
                pending_space = true;
            }
            continue;
        }
        if is_bracket_char(ch) {
            if pending_space {
                space_before_bracket = true;
            }
            continue;
        }
        if is_tight_punct(ch) {
            pending_space = false;
            space_before_bracket = false;
            out.push(ch);
            prev_emitted = Some(ch);
            continue;
        }
        if pending_space {
            let suppress = prev_emitted.is_some_and(is_tight_punct)
                || (space_before_bracket && !ch.is_ascii_alphanumeric());
            if !suppress {
                out.push(' ');
            }
            pending_space = false;
            space_before_bracket = false;
        }
        out.push(ch);
        prev_emitted = Some(ch);
    }
    out
}

pub fn strip_suffix(value: &str) -> String {
    let lower = value.to_lowercase();
    let raw = WS_RE.replace_all(&lower, " ");
    let raw = raw.trim();
    let without_single = SINGLE_EP_RE.replace(raw, "");
    let without_edition = EDITION_RE.replace(&without_single, "");
    norm(&without_edition)
}

pub(super) fn base_album_key(value: &str) -> String {
    let lower = value.to_lowercase();
    let raw = WS_RE.replace_all(&lower, " ");
    let raw = raw.trim();
    let without_single = SINGLE_EP_RE.replace(raw, "");
    let without_edition = EDITION_RE.replace(&without_single, "");
    let trimmed = without_edition.trim();
    if let Some(caps) = PAREN_SUBTITLE_RE.captures(trimmed) {
        let inner = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        if !ALBUM_EDITION_TAG_RE.is_match(inner) {
            let without_sub = PAREN_SUBTITLE_RE.replace(trimmed, "");
            let key = norm(&without_sub);
            if !key.is_empty() {
                return key;
            }
        }
    }
    norm(trimmed)
}

pub(super) fn is_single_or_ep(album: &str) -> bool {
    SINGLE_EP_RE.is_match(album) || MINI_ALBUM_RE.is_match(album)
}

pub(super) fn has_han(value: &str) -> bool {
    HAN_RE.is_match(value)
}

pub(super) fn has_kana(value: &str) -> bool {
    KANA_RE.is_match(value)
}

pub(super) fn has_hangul(value: &str) -> bool {
    HANGUL_RE.is_match(value)
}

pub(super) fn is_cross_script_text(a: &str, b: &str) -> bool {
    crate::identity::is_cross_script(a, &[b.to_string()])
}

pub(super) fn is_cross_script_disallowed_release(
    cand_title: &str,
    cand_album: &str,
    want_title: &str,
    want_album: &str,
) -> bool {
    let want_flagged =
        CROSS_SCRIPT_REJECT_RE.is_match(want_title) || CROSS_SCRIPT_REJECT_RE.is_match(want_album);
    if want_flagged {
        return false;
    }
    CROSS_SCRIPT_REJECT_RE.is_match(cand_title) || CROSS_SCRIPT_REJECT_RE.is_match(cand_album)
}

pub(super) fn duration_within(cand_ms: Option<u64>, want_ms: Option<u64>, tol_ms: u64) -> bool {
    match (cand_ms, want_ms) {
        (Some(c), Some(w)) if c > 0 && w > 0 => c.abs_diff(w) <= tol_ms,
        _ => false,
    }
}

pub(super) fn build_artwork_url(template: &str, size: u32) -> Option<String> {
    let trimmed = template.trim();
    if trimmed.is_empty()
        || (!trimmed.starts_with("https://") && !trimmed.starts_with("http://"))
    {
        return None;
    }
    let dim = size.to_string();
    Some(trimmed.replace("{w}", &dim).replace("{h}", &dim))
}

pub fn title_key(value: &str) -> String {
    let stripped = strip_suffix(value);
    FEAT_TAIL_RE.replace(&stripped, "").trim().to_string()
}

pub(super) fn base_title_key(value: &str) -> String {
    let trimmed = value.trim();
    if let Some(caps) = PAREN_SUBTITLE_RE.captures(trimmed) {
        let inner = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        if !VERSION_TAG_RE.is_match(inner) {
            let without_sub = PAREN_SUBTITLE_RE.replace(trimmed, "");
            return title_key(&without_sub);
        }
    }
    title_key(trimmed)
}

pub(super) fn title_matches(cand_title: &str, wanted_title: &str) -> bool {
    let wt = title_key(wanted_title);
    if wt.is_empty() {
        return false;
    }
    if title_key(cand_title) == wt {
        return true;
    }
    let wb = base_title_key(wanted_title);
    !wb.is_empty() && base_title_key(cand_title) == wb
}

pub(super) fn is_bare_self_titled(album: &str, title: &str) -> bool {
    let trimmed = album.trim();
    if trimmed.is_empty() || SINGLE_EP_RE.is_match(trimmed) {
        return false;
    }
    let al = strip_suffix(trimmed);
    let tk = title_key(title);
    !al.is_empty() && !tk.is_empty() && al == tk
}

pub(super) fn is_non_studio_album(album: &str) -> bool {
    NON_STUDIO_ALBUM_RE.is_match(album)
}

pub(super) fn fold_latin_accents(value: &str) -> String {
    value
        .chars()
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ä' | 'ã' | 'å' | 'ā' => 'a',
            'é' | 'è' | 'ê' | 'ë' | 'ē' => 'e',
            'í' | 'ì' | 'î' | 'ï' | 'ī' => 'i',
            'ó' | 'ò' | 'ô' | 'ö' | 'õ' | 'ø' | 'ō' => 'o',
            'ú' | 'ù' | 'û' | 'ü' | 'ū' => 'u',
            'ñ' => 'n',
            'ç' => 'c',
            'ý' | 'ÿ' => 'y',
            other => other,
        })
        .collect()
}

pub fn artist_key(value: &str) -> String {
    let normalized = fold_latin_accents(&norm(value));
    ARTIST_SPLIT_RE
        .split(&normalized)
        .next()
        .unwrap_or("")
        .trim()
        .to_string()
}

pub(super) fn primary_search_artist(artist: &str) -> &str {
    let trimmed = artist.trim();
    let lead = ARTIST_SPLIT_RE.split(trimmed).next().unwrap_or("").trim();
    if lead.is_empty() { trimmed } else { lead }
}

fn is_artist_stopword(token: &str) -> bool {
    matches!(
        token,
        "the" | "and" | "of" | "dj" | "mc" | "mr" | "ms" | "dr" | "lil" | "feat" | "ft" | "with"
    )
}

fn push_alias(out: &mut Vec<String>, raw: &str) {
    let key = fold_latin_accents(&norm(raw));
    if key.is_empty() || is_artist_stopword(&key) {
        return;
    }
    if !out.iter().any(|existing| existing == &key) {
        out.push(key);
    }
}

/// Extracts exact primary collaborator aliases without loosening into fuzzy substring matching:
/// - splits lead collaborators (`A / B`, `A & B`) while ignoring `feat.` guests
/// - unwraps parenthetical bilingual aliases (`周杰伦 (Jay Chou)`)
/// - splits clean Latin↔CJK stage-name boundaries (`G.E.M.邓紫棋`, `G.E.M. 邓紫棋`)
pub(super) fn artist_aliases(value: &str) -> Vec<String> {
    let lead_raw = FEAT_TAIL_RE.replace(value.trim(), "");
    let mut out = Vec::new();
    for part in lead_raw.split([',', '&', '/', '、', '，']) {
        let trimmed = part.trim();
        if trimmed.is_empty() {
            continue;
        }
        push_alias(&mut out, trimmed);
        if let Some(caps) = PAREN_SUBTITLE_RE.captures(trimmed) {
            let outer = PAREN_SUBTITLE_RE.replace(trimmed, "");
            let inner = caps.get(1).map(|m| m.as_str()).unwrap_or("");
            if !VERSION_TAG_RE.is_match(inner) {
                push_alias(&mut out, &outer);
                push_alias(&mut out, inner);
            }
        }
        // Clean Latin <-> CJK/Hangul boundary split (e.g. `G.E.M.邓紫棋` -> `g.e.m.` + `邓紫棋`).
        let folded = fold_latin_accents(&norm(trimmed));
        if LATIN_RE.is_match(&folded) && CJK_HANGUL_RE.is_match(&folded) {
            let mut latin_seg = String::new();
            let mut cjk_seg = String::new();
            for ch in folded.chars() {
                if ch.is_ascii_alphanumeric() || matches!(ch, '.' | '\'' | '-' | ' ') {
                    latin_seg.push(ch);
                } else if matches!(
                    ch,
                    '\u{3040}'..='\u{30ff}'
                        | '\u{3400}'..='\u{9fff}'
                        | '\u{ac00}'..='\u{d7af}'
                ) {
                    cjk_seg.push(ch);
                }
            }
            let latin_trim = latin_seg.trim();
            let latin_alnum = latin_trim
                .chars()
                .filter(|c| c.is_ascii_alphanumeric())
                .count();
            if latin_alnum >= 2 {
                push_alias(&mut out, latin_trim);
            }
            let cjk_trim = cjk_seg.trim();
            if cjk_trim.chars().count() >= 2 {
                push_alias(&mut out, cjk_trim);
            }
        }
    }
    out
}

pub(super) fn artists_match(cand_artist: &str, wanted_artist: &str) -> bool {
    if wanted_artist.trim().is_empty() {
        return true;
    }
    let ca = artist_aliases(cand_artist);
    let wa = artist_aliases(wanted_artist);
    if ca.is_empty() || wa.is_empty() {
        return false;
    }
    ca.iter().any(|c| wa.iter().any(|w| c == w))
}

pub fn split_smtc_artist_album(artist: &str, album: &str) -> (String, String) {
    let raw_artist = artist.trim();
    if let Some(caps) = SMTC_SPLIT_RE.captures(raw_artist) {
        let parsed_artist = caps.get(1).map(|m| m.as_str().trim()).unwrap_or("");
        let parsed_album = caps.get(2).map(|m| m.as_str().trim()).unwrap_or("");
        let final_album = if album.trim().is_empty() {
            parsed_album
        } else {
            album.trim()
        };
        (parsed_artist.to_string(), final_album.to_string())
    } else {
        (raw_artist.to_string(), album.trim().to_string())
    }
}

pub fn same_artist_album(
    cand_artist: &str,
    cand_album: &str,
    artist: &str,
    album: &str,
) -> bool {
    same_artist_album_impl(cand_artist, cand_album, artist, album, false)
}

pub(super) fn same_artist_album_for_track(
    cand_artist: &str,
    cand_album: &str,
    title: &str,
    artist: &str,
    album: &str,
) -> bool {
    same_artist_album_impl(
        cand_artist,
        cand_album,
        artist,
        album,
        is_bare_self_titled(album, title),
    )
}

pub(super) fn album_matches_for_track(
    cand_album: &str,
    album: &str,
    allow_bare_single_match: bool,
) -> bool {
    if album.is_empty() {
        return true;
    }
    let actual = strip_suffix(cand_album);
    let wanted = strip_suffix(album);
    if actual.is_empty() || wanted.is_empty() {
        return false;
    }
    let want_single = is_single_or_ep(album);
    let cand_single = is_single_or_ep(cand_album);
    // Explicit `- Single` / `- EP` releases have their own artwork and must never
    // match a full studio album (even a same-named one), and studio albums must
    // not match a `- Single` / `- EP` unless the player omitted the suffix on a
    // self-titled single (e.g. QQ/NetEase reporting `album == title`).
    if want_single && !cand_single {
        return false;
    }
    if !want_single && cand_single && !allow_bare_single_match {
        return false;
    }
    let actual_base = base_album_key(cand_album);
    let wanted_base = base_album_key(album);
    let base_eq = !actual_base.is_empty() && actual_base == wanted_base;
    if want_single || cand_single {
        actual == wanted || base_eq
    } else {
        actual == wanted
            || base_eq
            || (actual.chars().count() >= 6
                && wanted.chars().count() >= 6
                && (actual.contains(&wanted) || wanted.contains(&actual))
                && ALBUM_EDITION_TAG_RE.is_match(&actual)
                    == ALBUM_EDITION_TAG_RE.is_match(&wanted))
    }
}

fn same_artist_album_impl(
    cand_artist: &str,
    cand_album: &str,
    artist: &str,
    album: &str,
    allow_bare_single_match: bool,
) -> bool {
    if !artist.is_empty() && !artists_match(cand_artist, artist) {
        return false;
    }
    album_matches_for_track(cand_album, album, allow_bare_single_match)
}

pub fn score_of(
    cand_title: &str,
    cand_artist: &str,
    cand_album: &str,
    title: &str,
    artist: &str,
    album: &str,
) -> i32 {
    let t = title_key(cand_title);
    let wanted_t = title_key(title);
    let bt = base_title_key(cand_title);
    let wanted_bt = base_title_key(title);
    let a = norm(cand_artist);
    let wanted_a = norm(artist);
    let raw_al = norm(cand_album);
    let raw_wanted_al = norm(album);
    let al = strip_suffix(cand_album);
    let wanted_al = strip_suffix(album);
    let base_al = base_album_key(cand_album);
    let wanted_base_al = base_album_key(album);

    let mut score = 0;
    if (!t.is_empty() && t == wanted_t) || (!bt.is_empty() && bt == wanted_bt) {
        score += 5;
    } else if !t.is_empty() && !wanted_t.is_empty() && (t.contains(&wanted_t) || wanted_t.contains(&t)) {
        score += 2;
    }

    if !wanted_a.is_empty() && (a == wanted_a || artists_match(cand_artist, artist)) {
        score += 3;
    } else if !a.is_empty() && !wanted_a.is_empty() && (a.contains(&wanted_a) || wanted_a.contains(&a)) {
        score += 1;
    }

    if !wanted_al.is_empty() && (al == wanted_al || (!base_al.is_empty() && base_al == wanted_base_al)) {
        score += 6;
        if raw_al == raw_wanted_al {
            score += 2;
        }
    } else if !wanted_al.is_empty() && !al.is_empty() && (al.contains(&wanted_al) || wanted_al.contains(&al)) {
        score += 1;
    } else if !wanted_al.is_empty() && !al.is_empty() && !is_single_or_ep(album) {
        score -= 4;
    }
    if !album.is_empty() && !cand_album.is_empty() && !is_single_or_ep(album) && is_single_or_ep(cand_album) {
        score -= 3;
    }
    score
}

pub fn resolve_url(base: &str, rel: &str) -> Option<String> {
    let rel = rel.trim();
    if rel.is_empty() {
        return None;
    }
    if rel.starts_with("http://") || rel.starts_with("https://") {
        return Some(rel.to_string());
    }
    let scheme_end = base.find("://")?;
    let scheme = &base[..scheme_end];
    if rel.starts_with("//") {
        return Some(format!("{scheme}:{rel}"));
    }
    let after_scheme = &base[scheme_end + 3..];
    let authority_end = after_scheme
        .find(['/', '?', '#'])
        .map(|i| scheme_end + 3 + i)
        .unwrap_or(base.len());
    let origin = &base[..authority_end];
    if rel.starts_with('/') {
        return Some(format!("{origin}{rel}"));
    }
    let path_only = base[authority_end..]
        .split(['?', '#'])
        .next()
        .unwrap_or("/");
    let mut segments: Vec<&str> = match path_only.rfind('/') {
        Some(idx) => path_only[..=idx]
            .split('/')
            .filter(|s| !s.is_empty())
            .collect(),
        None => Vec::new(),
    };
    let (rel_path, rel_tail) = match rel.find(['?', '#']) {
        Some(idx) => (&rel[..idx], &rel[idx..]),
        None => (rel, ""),
    };
    for seg in rel_path.split('/') {
        match seg {
            "" | "." => {}
            ".." => {
                segments.pop();
            }
            s => segments.push(s),
        }
    }
    let joined = segments.join("/");
    Some(format!("{origin}/{joined}{rel_tail}"))
}

pub fn pick_variant_from_playlist(text: &str, master_url: &str) -> Option<String> {
    pick_variant_from_playlist_with_quality(text, master_url, MotionQuality::HighH264)
}

pub fn pick_variant_from_playlist_with_quality(
    text: &str,
    master_url: &str,
    quality: MotionQuality,
) -> Option<String> {
    let lines: Vec<&str> = text.lines().collect();
    // Rank by (pixel_count, effective_bandwidth, raw_bandwidth) so higher
    // resolution always wins over lower resolution, and highest bitrate wins
    // within the same resolution.
    let mut best: Option<((u64, u64, u64), String)> = None;
    for (i, line) in lines.iter().enumerate() {
        if !line.starts_with("#EXT-X-STREAM-INF") {
            continue;
        }
        let codecs = CODECS_RE
            .captures(line)
            .and_then(|c| c.get(1))
            .map(|m| m.as_str())
            .unwrap_or("");
        let lower_codecs = codecs.to_lowercase();
        let video_range = VIDEO_RANGE_RE
            .captures(line)
            .and_then(|c| c.get(1))
            .map(|m| m.as_str().to_ascii_uppercase())
            .unwrap_or_default();

        // Skip HDR / Dolby Vision / 10-bit HEVC Main10 streams since our D3D11
        // NV12 pipeline renders 8-bit SDR (10-bit PQ would look washed out).
        let is_hdr = matches!(video_range.as_str(), "PQ" | "HLG")
            || lower_codecs.contains("dvh1")
            || lower_codecs.contains("dvhe")
            || lower_codecs.contains("hvc1.2.")
            || lower_codecs.contains("hev1.2.");
        if is_hdr {
            continue;
        }

        let is_hevc = lower_codecs.contains("hvc1") || lower_codecs.contains("hev1");
        if is_hevc && quality == MotionQuality::HighH264 {
            continue;
        }

        let Some(res_caps) = RES_RE.captures(line) else {
            continue;
        };
        let width: u32 = res_caps.get(1)?.as_str().parse().ok()?;
        let height: u32 = res_caps.get(2)?.as_str().parse().ok()?;
        if width == 0 || height == 0 || height > MAX_HEIGHT {
            continue;
        }
        let bandwidth: u64 = BW_RE
            .captures(line)
            .and_then(|c| c.get(1))
            .and_then(|m| m.as_str().parse().ok())
            .unwrap_or(0);

        let mut uri = "";
        for cand in &lines[i + 1..] {
            let trimmed = cand.trim();
            if trimmed.is_empty() {
                continue;
            }
            if trimmed.starts_with('#') {
                break;
            }
            uri = trimmed;
            break;
        }
        if uri.is_empty() {
            continue;
        }

        let pixels = (width as u64).saturating_mul(height as u64);
        // Under UltraHevc, account for HEVC's ~1.5x compression efficiency at
        // equal resolution while keeping resolution as the primary sort key.
        let eff_bw = if is_hevc {
            bandwidth.saturating_mul(3) / 2
        } else {
            bandwidth
        };
        let rank = (pixels, eff_bw, bandwidth);
        let replace = match &best {
            None => true,
            Some((best_rank, _)) => rank > *best_rank,
        };
        if replace {
            best = Some((rank, uri.to_string()));
        }
    }
    let (_, uri) = best?;
    resolve_url(master_url, &uri)
}

pub fn variant_mp4_from_playlist(text: &str, variant_url: &str) -> Option<String> {
    let uri = if let Some(caps) = MAP_URI_RE.captures(text) {
        caps.get(1)?.as_str().to_string()
    } else {
        text.lines()
            .map(str::trim)
            .find(|line| !line.is_empty() && !line.starts_with('#'))?
            .to_string()
    };
    resolve_url(variant_url, &uri)
}

pub fn extract_master_m3u8(html: &str) -> Option<String> {
    let caps = MOTION_M3U8_RE.captures(html)?;
    let raw = caps.get(1)?.as_str();
    Some(
        raw.replace("\\u002F", "/")
            .replace("\\u002f", "/")
            .replace("\\/", "/"),
    )
}
