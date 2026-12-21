use super::*;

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
