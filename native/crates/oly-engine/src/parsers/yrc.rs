use super::*;

pub(super) fn strip_tags(text: &str) -> String {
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
