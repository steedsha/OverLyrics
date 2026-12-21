use super::*;

// ---------------------------------------------------------------- TTML ----
//
// The AMLL community library ships hand-authored TTML: per-syllable `<span>`s,
// a `ttm:role="x-translation"` span per line, and `x-bg` harmony blocks with
// their own word timeline and translation. The oracle exports no TTML case, so
// this block is ported straight from `parseTtml` in `src/engine/parsers.ts` and
// pinned by `tests/ttml_parity.rs`.

/// A `<span>…</span>` block read out of a TTML body.
pub(super) struct SpanBlock<'a> {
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

pub(super) fn xml_unescape(text: &str) -> std::borrow::Cow<'_, str> {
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
pub(super) fn collapse_ws(text: &str) -> String {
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
pub(super) fn find_xml_attr<'a>(attrs: &'a str, name: &str) -> Option<&'a str> {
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
pub(super) fn next_span_tag(html: &str, from: usize) -> Option<(usize, bool)> {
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
pub(super) fn read_span_block<'a>(html: &'a str, pos: usize) -> Option<SpanBlock<'a>> {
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
pub(super) fn ttml_attr_begin(attrs: &str) -> Option<i64> {
    find_xml_attr(attrs, "begin").and_then(parse_ttml_time)
}

#[inline]
pub(super) fn ttml_attr_end(attrs: &str) -> Option<i64> {
    find_xml_attr(attrs, "end").and_then(parse_ttml_time)
}

#[inline]
pub(super) fn ttml_role(attrs: &str) -> Option<&str> {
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
