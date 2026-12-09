//! Zero-dependency AMLL TTML parser producing [`LyricDoc`].
//!
//! Mirrors OverLyrics's `oly-engine::parsers::parse_ttml` rules (`ttm:agent`,
//! `ttm:role="x-bg"`, `x-translation`, `x-roman`, `<amll:meta>`, inter-span
//! whitespace preservation) so real AMLL `.ttml` charts load directly into
//! `LyricStage`.

use std::collections::HashSet;

use crate::lyrics::{BgField, LyricDoc, LyricLine, Word};

struct SpanBlock {
    attrs: String,
    inner: String,
    end: usize,
}

/// Parse TTML timestamps: `MM:SS.mmm`, `HH:MM:SS.mmm`, bare `SS.mmm`, or
/// offset values with `ms`/`s`/`m`/`h` suffix.
pub fn parse_ttml_time(value: &str) -> Option<i64> {
    let text = value.trim();
    if text.is_empty() {
        return None;
    }
    if text.contains(':') {
        let parts: Vec<&str> = text.split(':').collect();
        if !(2..=3).contains(&parts.len()) {
            return None;
        }
        let mut seconds = 0.0_f64;
        for part in parts {
            let v: f64 = part.trim().parse().ok()?;
            seconds = seconds * 60.0 + v;
        }
        return Some((seconds * 1000.0).round() as i64);
    }
    let (num, factor) = if let Some(s) = text.strip_suffix("ms") {
        (s, 1.0)
    } else if let Some(s) = text.strip_suffix('s') {
        (s, 1000.0)
    } else if let Some(s) = text.strip_suffix('m') {
        (s, 60_000.0)
    } else if let Some(s) = text.strip_suffix('h') {
        (s, 3_600_000.0)
    } else {
        (text, 1000.0)
    };
    let v: f64 = num.trim().parse().ok()?;
    Some((v * factor).round() as i64)
}

fn xml_unescape(text: &str) -> String {
    text.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&#39;", "'")
        .replace("&amp;", "&")
}

fn strip_tags(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut in_tag = false;
    for ch in text.chars() {
        match ch {
            '<' => in_tag = true,
            '>' => in_tag = false,
            _ if !in_tag => out.push(ch),
            _ => {}
        }
    }
    out
}

fn collapse_ws(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut prev_ws = false;
    for ch in text.chars() {
        if ch.is_whitespace() {
            if !prev_ws {
                out.push(' ');
                prev_ws = true;
            }
        } else {
            out.push(ch);
            prev_ws = false;
        }
    }
    out.trim().to_string()
}

fn read_attr(attrs: &str, name: &str) -> Option<String> {
    let bytes = attrs.as_bytes();
    let needle = format!("{name}=");
    let mut search = 0usize;
    while let Some(rel) = attrs[search..].find(&needle) {
        let start = search + rel;
        let boundary_ok = start == 0
            || bytes[start - 1].is_ascii_whitespace()
            || bytes[start - 1] == b'<';
        let after = start + needle.len();
        if boundary_ok && after < bytes.len() {
            let quote = bytes[after];
            if quote == b'"' || quote == b'\'' {
                let val_start = after + 1;
                if let Some(end_rel) = attrs[val_start..].find(quote as char) {
                    return Some(xml_unescape(&attrs[val_start..val_start + end_rel]));
                }
            }
        }
        search = after;
    }
    None
}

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

fn read_span_block(html: &str, pos: usize) -> Option<SpanBlock> {
    if !html[pos..].starts_with("<span") {
        return None;
    }
    let bytes = html.as_bytes();
    let gt = pos + html[pos..].find('>')?;
    if gt > pos && bytes[gt - 1] == b'/' {
        return Some(SpanBlock {
            attrs: html[pos + 5..gt - 1].to_string(),
            inner: String::new(),
            end: gt + 1,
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
                    attrs: html[pos + 5..gt].to_string(),
                    inner: html[gt + 1..at].to_string(),
                    end: tag_gt + 1,
                });
            }
        }
        cursor = tag_gt + 1;
    }
    None
}

fn collect_meta(raw: &str, key: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while let Some(rel) = raw[pos..].find("<amll:meta") {
        let start = pos + rel;
        let Some(gt_rel) = raw[start..].find('>') else {
            break;
        };
        let tag = &raw[start + 10..start + gt_rel];
        if read_attr(tag, "key").as_deref() == Some(key)
            && let Some(val) = read_attr(tag, "value")
            && !val.trim().is_empty()
        {
            out.push(val.trim().to_string());
        }
        pos = start + gt_rel + 1;
    }
    out
}

fn parse_bg_block(inner: &str) -> (String, Vec<Word>, Option<String>) {
    let mut bg_text = String::new();
    let mut bws: Vec<Word> = Vec::new();
    let mut btr: Option<String> = None;
    let mut pos = 0usize;

    while pos < inner.len() {
        let Some(lt_rel) = inner[pos..].find('<') else {
            let tail = xml_unescape(&inner[pos..]);
            if tail.chars().all(char::is_whitespace)
                && !tail.is_empty()
                && let Some(last) = bws.last_mut()
                && !last.text.ends_with(' ')
            {
                last.text.push(' ');
            }
            bg_text.push_str(&tail);
            break;
        };
        let lt = pos + lt_rel;
        if lt > pos {
            let gap = xml_unescape(&inner[pos..lt]);
            if gap.contains(char::is_whitespace)
                && let Some(last) = bws.last_mut()
                && !last.text.ends_with(' ')
            {
                last.text.push(' ');
            }
            bg_text.push_str(&gap);
        }
        if !inner[lt..].starts_with("<span") {
            pos = match inner[lt..].find('>') {
                Some(gt_rel) => lt + gt_rel + 1,
                None => inner.len(),
            };
            continue;
        }
        let Some(block) = read_span_block(inner, lt) else {
            break;
        };
        match read_attr(&block.attrs, "ttm:role").as_deref() {
            Some("x-translation") => {
                let t = collapse_ws(&strip_tags(&xml_unescape(&block.inner)));
                if !t.is_empty() {
                    btr = Some(t);
                }
            }
            Some("x-roman") => {}
            _ => {
                let word_text = strip_tags(&xml_unescape(&block.inner));
                if let Some(ws) = read_attr(&block.attrs, "begin").and_then(|s| parse_ttml_time(&s))
                {
                    let we = read_attr(&block.attrs, "end").and_then(|s| parse_ttml_time(&s));
                    bws.push(Word {
                        start: Some(ws),
                        end: we,
                        text: word_text.clone(),
                    });
                }
                bg_text.push_str(&word_text);
            }
        }
        pos = block.end;
    }

    (collapse_ws(&bg_text), bws, btr)
}

/// Parse an AMLL TTML document into [`LyricDoc`]. Returns `None` if no timed
/// `<p>` elements exist.
pub fn parse_ttml(raw: &str) -> Option<LyricDoc> {
    let mut lines: Vec<LyricLine> = Vec::new();
    let mut singers: HashSet<String> = HashSet::new();

    // Parse body dur if present.
    let mut duration_sec = 0.0_f64;
    if let Some(body_pos) = raw.find("<body")
        && let Some(gt_rel) = raw[body_pos..].find('>')
        && let Some(dur_str) = read_attr(&raw[body_pos + 5..body_pos + gt_rel], "dur")
        && let Some(ms) = parse_ttml_time(&dur_str)
    {
        duration_sec = (ms as f64 / 1000.0).max(0.0);
    }

    let mut pos = 0usize;
    while let Some(rel) = raw[pos..].find("<p") {
        let p_start = pos + rel;
        let next_byte = raw.as_bytes().get(p_start + 2).copied().unwrap_or(0);
        if next_byte != b' ' && next_byte != b'\t' && next_byte != b'\n' && next_byte != b'\r' && next_byte != b'>' {
            pos = p_start + 2;
            continue;
        }
        let Some(gt_rel) = raw[p_start..].find('>') else {
            break;
        };
        let attrs = &raw[p_start + 2..p_start + gt_rel];
        let body_start = p_start + gt_rel + 1;
        let Some(close_rel) = raw[body_start..].find("</p>") else {
            break;
        };
        let body = &raw[body_start..body_start + close_rel];
        pos = body_start + close_rel + 4;

        let Some(start) = read_attr(attrs, "begin").and_then(|s| parse_ttml_time(&s)) else {
            continue;
        };
        let end = read_attr(attrs, "end").and_then(|s| parse_ttml_time(&s));
        let agent = read_attr(attrs, "ttm:agent");
        if let Some(ref a) = agent {
            singers.insert(a.clone());
        }

        let mut words: Vec<Word> = Vec::new();
        let mut trans = String::new();
        let mut roma = String::new();
        let mut bg: Option<BgField> = None;
        let mut bg_words: Vec<Word> = Vec::new();
        let mut bg_trans: Option<String> = None;
        let mut text_buf = String::new();

        let mut cur = 0usize;
        while cur < body.len() {
            let Some(lt_rel) = body[cur..].find('<') else {
                let tail = xml_unescape(&body[cur..]);
                if tail.contains(char::is_whitespace)
                    && let Some(last) = words.last_mut()
                    && !last.text.ends_with(' ')
                {
                    last.text.push(' ');
                }
                text_buf.push_str(&tail);
                break;
            };
            let lt = cur + lt_rel;
            if lt > cur {
                let gap = xml_unescape(&body[cur..lt]);
                // Preserve inter-word spaces (e.g. `</span> <span`) on the preceding span
                // while keeping intra-word syllable spans (`</span><span`) seamlessly joined.
                if gap.contains(char::is_whitespace)
                    && let Some(last) = words.last_mut()
                    && !last.text.ends_with(' ')
                {
                    last.text.push(' ');
                }
                text_buf.push_str(&gap);
            }
            if !body[lt..].starts_with("<span") {
                cur = match body[lt..].find('>') {
                    Some(g) => lt + g + 1,
                    None => body.len(),
                };
                continue;
            }
            let Some(block) = read_span_block(body, lt) else {
                break;
            };
            match read_attr(&block.attrs, "ttm:role").as_deref() {
                Some("x-translation") => {
                    trans = collapse_ws(&strip_tags(&xml_unescape(&block.inner)));
                }
                Some("x-roman") => {
                    let r = collapse_ws(&strip_tags(&xml_unescape(&block.inner)));
                    if !r.is_empty() {
                        roma = r;
                    }
                }
                Some("x-bg") => {
                    let (bt, bws, btr) = parse_bg_block(&block.inner);
                    if !bt.is_empty() {
                        bg = Some(BgField::Text(bt));
                        bg_words = bws;
                        bg_trans = btr;
                    }
                }
                _ => {
                    let word_text = strip_tags(&xml_unescape(&block.inner));
                    if let Some(ws) =
                        read_attr(&block.attrs, "begin").and_then(|s| parse_ttml_time(&s))
                    {
                        let we = read_attr(&block.attrs, "end").and_then(|s| parse_ttml_time(&s));
                        words.push(Word {
                            start: Some(ws),
                            end: we,
                            text: word_text.clone(),
                        });
                    }
                    text_buf.push_str(&word_text);
                }
            }
            cur = block.end;
        }

        // Trim any stray trailing space on the final word of the line.
        if let Some(last) = words.last_mut() {
            let trimmed = last.text.trim_end().to_string();
            last.text = trimmed;
        }
        if let Some(last) = bg_words.last_mut() {
            let trimmed = last.text.trim_end().to_string();
            last.text = trimmed;
        }

        // Fill missing word end timestamps from next word or line end.
        for i in 0..words.len() {
            if words[i].end.is_none() {
                words[i].end = if i + 1 < words.len() {
                    words[i + 1].start
                } else {
                    end
                };
            }
        }
        for i in 0..bg_words.len() {
            if bg_words[i].end.is_none() {
                bg_words[i].end = if i + 1 < bg_words.len() {
                    bg_words[i + 1].start
                } else {
                    end
                };
            }
        }

        let text = collapse_ws(&text_buf);
        if text.is_empty() && bg.is_none() {
            continue;
        }
        lines.push(LyricLine {
            start: Some(start),
            end,
            text,
            trans,
            roma,
            words,
            bg,
            bg_words,
            bg_trans,
            singer: agent,
        });
    }

    if lines.is_empty() {
        return None;
    }
    lines.sort_by_key(|l| l.start.unwrap_or(i64::MIN));

    // Fill missing line ends from next line start.
    for i in 0..lines.len() {
        if lines[i].end.is_none() {
            lines[i].end = lines.get(i + 1).and_then(|next| next.start);
        }
    }

    let max_end_sec = lines
        .iter()
        .filter_map(|l| l.end.or(l.start))
        .max()
        .unwrap_or(0) as f64
        / 1000.0;
    if duration_sec < max_end_sec {
        duration_sec = max_end_sec + 2.0;
    }

    let titles = collect_meta(raw, "musicName");
    let artists = collect_meta(raw, "artists");
    let albums = collect_meta(raw, "album");

    Some(LyricDoc {
        title: titles.first().cloned().unwrap_or_default(),
        artist: artists.join(", "),
        artists,
        album: albums.first().cloned().unwrap_or_default(),
        duration_sec,
        lines,
        credits: Vec::new(),
        duet: singers.len() > 1,
        instrumental: false,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_amll_ttml_syllables_duets_and_bg_harmonies() {
        let ttml = r#"<tt xmlns="http://www.w3.org/ns/ttml"><head><metadata>
            <amll:meta key="musicName" value="Fortnight"/>
            <amll:meta key="artists" value="Taylor Swift"/>
            <amll:meta key="artists" value="Post Malone"/>
        </metadata></head><body dur="00:12.000"><div>
            <p begin="00:01.000" end="00:04.000" ttm:agent="v1"><span begin="00:01.000" end="00:01.500">su</span><span begin="00:01.500" end="00:02.000">ppo</span><span begin="00:02.000" end="00:02.500">sed</span> <span begin="00:02.500" end="00:04.000">to</span><span ttm:role="x-translation" xml:lang="zh-CN">本应</span></p>
            <p begin="00:04.500" end="00:09.000" ttm:agent="v2"><span begin="00:04.500" end="00:06.000">Flo</span><span begin="00:06.000" end="00:09.000">rida</span><span ttm:role="x-bg" begin="00:05.000" end="00:09.000"><span begin="00:05.000" end="00:09.000">(Florida)</span><span ttm:role="x-translation">佛罗里达</span></span><span ttm:role="x-translation">佛罗里达</span></p>
        </div></body></tt>"#;

        let doc = parse_ttml(ttml).expect("valid ttml");
        assert_eq!(doc.title, "Fortnight");
        assert!(doc.duet);
        assert_eq!(doc.lines.len(), 2);
        // Intra-word syllables stay joined; inter-word space stays attached to `sed `.
        let l0 = &doc.lines[0];
        let joined: String = l0.words.iter().map(|w| w.text.as_str()).collect();
        assert_eq!(joined, "supposed to");
        assert_eq!(l0.trans, "本应");
        let l1 = &doc.lines[1];
        assert_eq!(l1.singer.as_deref(), Some("v2"));
        assert!(l1.bg.is_some());
        assert_eq!(l1.bg_trans.as_deref(), Some("佛罗里达"));
    }
}
