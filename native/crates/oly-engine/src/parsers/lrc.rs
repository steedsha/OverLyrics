use super::*;

/// Strip a leading `[mm:ss(.xxx|:xxx)]` stamp from `s` without regex/allocation.
#[inline]
pub(super) fn strip_leading_lrc_stamp(s: &str) -> Option<(&str, &str)> {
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
pub(super) fn parse_lrc_meta_tag(line: &str) -> Option<(&str, &str)> {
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
