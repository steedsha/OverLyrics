//! Lossless TTML and LRC (enhanced word-level & plain line-level) serializers
//! plus script-aware syllable splitting for the built-in lyric editor.

use oly_contracts::{BgField, LyricDoc, LyricLine, Word};

/// Supported lyric export formats offered in the editor save dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum LyricExportFormat {
    /// AMLL / Apple Music compatible TTML (lossless: words, duet, harmony, trans, roma).
    Ttml,
    /// Enhanced LRC with `<mm:ss.xx>` inline word timestamps + bilingual translation lines.
    EnhancedLrc,
    /// Standard line-timed LRC + bilingual translation lines.
    PlainLrc,
}

impl LyricExportFormat {
    pub fn from_filter_index(idx: u32) -> Self {
        match idx {
            2 => Self::EnhancedLrc,
            3 => Self::PlainLrc,
            _ => Self::Ttml,
        }
    }

    pub fn extension(self) -> &'static str {
        match self {
            Self::Ttml => "ttml",
            Self::EnhancedLrc | Self::PlainLrc => "lrc",
        }
    }

    pub fn serialize(self, doc: &LyricDoc) -> String {
        match self {
            Self::Ttml => export_ttml(doc),
            Self::EnhancedLrc => export_enhanced_lrc(doc),
            Self::PlainLrc => export_plain_lrc(doc),
        }
    }
}

fn xml_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for ch in s.chars() {
        match ch {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            '\'' => out.push_str("&apos;"),
            _ => out.push(ch),
        }
    }
    out
}

/// Formats milliseconds as `MM:SS.mmm` (or `H:MM:SS.mmm` if >= 1 hour) for TTML.
pub fn format_ttml_time(ms: i64) -> String {
    let clamped = ms.max(0);
    let hours = clamped / 3_600_000;
    let mins = (clamped % 3_600_000) / 60_000;
    let secs = (clamped % 60_000) / 1_000;
    let millis = clamped % 1_000;
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}.{millis:03}")
    } else {
        format!("{mins:02}:{secs:02}.{millis:03}")
    }
}

/// Formats milliseconds as `MM:SS.xx` (centiseconds) for LRC.
pub fn format_lrc_time(ms: i64) -> String {
    let clamped = ms.max(0);
    let mins = clamped / 60_000;
    let secs = (clamped % 60_000) / 1_000;
    let cs = (clamped % 1_000) / 10;
    format!("{mins:02}:{secs:02}.{cs:02}")
}

fn is_standalone_bg(line: &LyricLine) -> bool {
    line.bg.as_ref().is_some_and(BgField::is_flag)
}

fn line_time_bounds(line: &LyricLine, fallback_end_delta: i64) -> (i64, i64) {
    let start = line
        .start
        .or_else(|| line.words.first().and_then(|w| w.start))
        .unwrap_or(0)
        .max(0);
    let end = line
        .end
        .or_else(|| line.words.last().and_then(|w| w.end))
        .unwrap_or(start + fallback_end_delta)
        .max(start + 1);
    (start, end)
}

fn write_words_xml(out: &mut String, words: &[Word], fallback_text: &str, line_start: i64, line_end: i64) {
    if words.is_empty() {
        out.push_str(&xml_escape(fallback_text));
        return;
    }
    for (i, w) in words.iter().enumerate() {
        let ws = w.start.unwrap_or(line_start).max(0);
        let we = w
            .end
            .or_else(|| words.get(i + 1).and_then(|n| n.start))
            .unwrap_or(line_end)
            .max(ws + 1);
        out.push_str("<span begin=\"");
        out.push_str(&format_ttml_time(ws));
        out.push_str("\" end=\"");
        out.push_str(&format_ttml_time(we));
        out.push_str("\">");
        out.push_str(&xml_escape(&w.text));
        out.push_str("</span>");
    }
}

/// Serializes a [`LyricDoc`] into AMLL / Apple Music compatible TTML XML.
///
/// Preserves word-level timestamps, duet agents (`v1`/`v2`), nested & standalone
/// harmony lines (`ttm:role="x-bg"`), translations, and romanizations.
pub fn export_ttml(doc: &LyricDoc) -> String {
    let has_word_timing = doc.lines.iter().any(|l| !l.words.is_empty());
    let has_duet = doc.duet
        || doc
            .lines
            .iter()
            .any(|l| l.singer.as_deref().is_some_and(|s| s == "v2"));
    let total_ms = (doc.duration_sec * 1000.0).round() as i64;
    let doc_dur = doc
        .lines
        .iter()
        .filter_map(|l| l.end.or(l.start))
        .max()
        .unwrap_or(0)
        .max(total_ms);

    let mut out = String::with_capacity(doc.lines.len() * 180 + 512);
    out.push_str("<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n");
    out.push_str("<tt xmlns=\"http://www.w3.org/ns/ttml\" xmlns:ttm=\"http://www.w3.org/ns/ttml#metadata\" xmlns:itunes=\"http://music.apple.com/lyric-ttml-internal\" itunes:timing=\"");
    out.push_str(if has_word_timing { "Word" } else { "Line" });
    out.push_str("\">\n  <head>\n    <metadata>\n      <ttm:agent type=\"person\" xml:id=\"v1\"/>\n");
    if has_duet {
        out.push_str("      <ttm:agent type=\"person\" xml:id=\"v2\"/>\n");
    }
    out.push_str("    </metadata>\n  </head>\n  <body");
    if doc_dur > 0 {
        out.push_str(" dur=\"");
        out.push_str(&format_ttml_time(doc_dur));
        out.push('"');
    }
    out.push_str(">\n    <div>\n");

    let mut i = 0usize;
    while i < doc.lines.len() {
        let line = &doc.lines[i];
        // A standalone `bg: true` line with no preceding parent falls back to its own `<p>` with `x-bg`.
        if is_standalone_bg(line) {
            let (s, e) = line_time_bounds(line, 2500);
            out.push_str("      <p begin=\"");
            out.push_str(&format_ttml_time(s));
            out.push_str("\" end=\"");
            out.push_str(&format_ttml_time(e));
            out.push_str("\" ttm:agent=\"");
            out.push_str(if line.singer.as_deref() == Some("v2") { "v2" } else { "v1" });
            out.push_str("\"><span ttm:role=\"x-bg\">");
            write_words_xml(&mut out, &line.words, &line.text, s, e);
            if !line.trans.trim().is_empty() {
                out.push_str("<span ttm:role=\"x-translation\" xml:lang=\"zh-Hans\">");
                out.push_str(&xml_escape(line.trans.trim()));
                out.push_str("</span>");
            }
            out.push_str("</span></p>\n");
            i += 1;
            continue;
        }

        let (start, end) = line_time_bounds(line, 3000);
        let agent = if line.singer.as_deref() == Some("v2") {
            "v2"
        } else {
            "v1"
        };
        out.push_str("      <p begin=\"");
        out.push_str(&format_ttml_time(start));
        out.push_str("\" end=\"");
        out.push_str(&format_ttml_time(end));
        out.push_str("\" ttm:agent=\"");
        out.push_str(agent);
        out.push_str("\">");

        write_words_xml(&mut out, &line.words, &line.text, start, end);

        // Inline harmony from `line.bg = BgField::Text(...)`
        if let Some(bg_text) = line.bg.as_ref().and_then(BgField::harmony_text) {
            out.push_str("<span ttm:role=\"x-bg\">");
            write_words_xml(&mut out, &line.bg_words, bg_text, start, end);
            if let Some(bt) = line.bg_trans.as_deref().filter(|s| !s.trim().is_empty()) {
                out.push_str("<span ttm:role=\"x-translation\" xml:lang=\"zh-Hans\">");
                out.push_str(&xml_escape(bt.trim()));
                out.push_str("</span>");
            }
            out.push_str("</span>");
        }

        // Attached standalone harmony row immediately following this lead row (`bg: true`)
        if i + 1 < doc.lines.len() && is_standalone_bg(&doc.lines[i + 1]) {
            let bg_line = &doc.lines[i + 1];
            let (bs, be) = line_time_bounds(bg_line, 2000);
            out.push_str("<span ttm:role=\"x-bg\">");
            write_words_xml(&mut out, &bg_line.words, &bg_line.text, bs, be);
            if !bg_line.trans.trim().is_empty() {
                out.push_str("<span ttm:role=\"x-translation\" xml:lang=\"zh-Hans\">");
                out.push_str(&xml_escape(bg_line.trans.trim()));
                out.push_str("</span>");
            }
            out.push_str("</span>");
            i += 1;
        }

        if !line.trans.trim().is_empty() {
            out.push_str("<span ttm:role=\"x-translation\" xml:lang=\"zh-Hans\">");
            out.push_str(&xml_escape(line.trans.trim()));
            out.push_str("</span>");
        }
        if !line.roma.trim().is_empty() {
            out.push_str("<span ttm:role=\"x-roman\">");
            out.push_str(&xml_escape(line.roma.trim()));
            out.push_str("</span>");
        }
        out.push_str("</p>\n");
        i += 1;
    }

    out.push_str("    </div>\n  </body>\n</tt>\n");
    out
}

fn write_lrc_headers(out: &mut String, doc: &LyricDoc) {
    if !doc.title.trim().is_empty() {
        out.push_str("[ti:");
        out.push_str(doc.title.trim());
        out.push_str("]\n");
    }
    if !doc.artist.trim().is_empty() {
        out.push_str("[ar:");
        out.push_str(doc.artist.trim());
        out.push_str("]\n");
    }
    if !doc.album.trim().is_empty() {
        out.push_str("[al:");
        out.push_str(doc.album.trim());
        out.push_str("]\n");
    }
}

/// Serializes a [`LyricDoc`] into Enhanced LRC (`[mm:ss.xx]<mm:ss.xx>word...`).
pub fn export_enhanced_lrc(doc: &LyricDoc) -> String {
    let mut out = String::with_capacity(doc.lines.len() * 96 + 128);
    write_lrc_headers(&mut out, doc);
    for line in &doc.lines {
        let (start, end) = line_time_bounds(line, 3000);
        let tag = format_lrc_time(start);
        out.push('[');
        out.push_str(&tag);
        out.push(']');
        if !line.words.is_empty() {
            for w in &line.words {
                let ws = w.start.unwrap_or(start);
                out.push('<');
                out.push_str(&format_lrc_time(ws));
                out.push('>');
                out.push_str(&w.text);
            }
            out.push('<');
            out.push_str(&format_lrc_time(end));
            out.push('>');
        } else {
            out.push_str(&line.text);
        }
        out.push('\n');
        if !line.trans.trim().is_empty() {
            out.push('[');
            out.push_str(&tag);
            out.push(']');
            out.push_str(line.trans.trim());
            out.push('\n');
        }
        if let Some(bg_text) = line.bg.as_ref().and_then(BgField::harmony_text) {
            let bs = line.bg_words.first().and_then(|w| w.start).unwrap_or(start);
            let be = line.bg_words.last().and_then(|w| w.end).unwrap_or(end);
            let btag = format_lrc_time(bs);
            out.push('[');
            out.push_str(&btag);
            out.push(']');
            if !line.bg_words.is_empty() {
                for w in &line.bg_words {
                    out.push('<');
                    out.push_str(&format_lrc_time(w.start.unwrap_or(bs)));
                    out.push('>');
                    out.push_str(&w.text);
                }
                out.push('<');
                out.push_str(&format_lrc_time(be));
                out.push('>');
            } else {
                out.push('(');
                out.push_str(bg_text);
                out.push(')');
            }
            out.push('\n');
        }
    }
    out
}

/// Serializes a [`LyricDoc`] into standard line-timed LRC (`[mm:ss.xx]text`).
pub fn export_plain_lrc(doc: &LyricDoc) -> String {
    let mut out = String::with_capacity(doc.lines.len() * 64 + 128);
    write_lrc_headers(&mut out, doc);
    for line in &doc.lines {
        let (start, _) = line_time_bounds(line, 3000);
        let tag = format_lrc_time(start);
        out.push('[');
        out.push_str(&tag);
        out.push(']');
        out.push_str(&line.text);
        out.push('\n');
        if !line.trans.trim().is_empty() {
            out.push('[');
            out.push_str(&tag);
            out.push(']');
            out.push_str(line.trans.trim());
            out.push('\n');
        }
    }
    out
}

fn is_cjk_unit(c: char) -> bool {
    matches!(
        c,
        '\u{3040}'..='\u{30FF}'
            | '\u{3400}'..='\u{4DBF}'
            | '\u{4E00}'..='\u{9FFF}'
            | '\u{AC00}'..='\u{D7AF}'
            | '\u{F900}'..='\u{FAFF}'
    )
}

/// Splits a line's text into script-aware timed tokens (CJK per-character,
/// Latin/other scripts per-word with trailing space preserved) and distributes
/// `[start_ms, end_ms]` proportionally by character weight.
pub fn split_text_to_words(text: &str, start_ms: i64, end_ms: i64) -> Vec<Word> {
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return Vec::new();
    }
    let mut tokens: Vec<String> = Vec::new();
    let mut buf = String::new();
    let mut chars = trimmed.chars().peekable();
    while let Some(c) = chars.next() {
        if is_cjk_unit(c) {
            if !buf.is_empty() {
                tokens.push(std::mem::take(&mut buf));
            }
            let mut unit = String::new();
            unit.push(c);
            // Attach trailing punctuation/spaces to the character so nothing floats alone.
            while let Some(&nc) = chars.peek() {
                if nc.is_whitespace() || matches!(nc, '，' | '。' | '、' | '！' | '？' | ',' | '.' | '!' | '?') {
                    unit.push(nc);
                    chars.next();
                } else {
                    break;
                }
            }
            tokens.push(unit);
        } else if c.is_whitespace() {
            buf.push(c);
            while let Some(&nc) = chars.peek() {
                if nc.is_whitespace() {
                    chars.next();
                } else {
                    break;
                }
            }
            if !buf.is_empty() {
                tokens.push(std::mem::take(&mut buf));
            }
        } else {
            buf.push(c);
        }
    }
    if !buf.is_empty() {
        tokens.push(buf);
    }

    let s = start_ms.max(0);
    let e = end_ms.max(s + tokens.len().max(1) as i64 * 10);
    let total_span = (e - s) as f64;
    let weights: Vec<f64> = tokens
        .iter()
        .map(|t| {
            let trimmed_len = t.trim().chars().count().max(1);
            if t.chars().any(is_cjk_unit) {
                2.0
            } else {
                (trimmed_len as f64).sqrt().max(1.0)
            }
        })
        .collect();
    let total_w: f64 = weights.iter().sum::<f64>().max(1.0);

    let mut cur = s as f64;
    let mut out = Vec::with_capacity(tokens.len());
    for (idx, (tok, w)) in tokens.into_iter().zip(weights).enumerate() {
        let ws = cur.round() as i64;
        let next_cur = cur + total_span * (w / total_w);
        let we = if idx + 1 == out.capacity() {
            e
        } else {
            (next_cur.round() as i64).max(ws + 1).min(e)
        };
        out.push(Word {
            start: Some(ws),
            end: Some(we),
            text: tok,
        });
        cur = next_cur;
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::parsers::parse_ttml;

    #[test]
    fn ttml_roundtrip_preserves_words_duet_bg_and_translation() {
        let doc = LyricDoc {
            title: "Test Song".into(),
            artist: "Tester".into(),
            duration_sec: 12.0,
            duet: true,
            lines: vec![
                LyricLine {
                    start: Some(1000),
                    end: Some(4000),
                    text: "Hello world".into(),
                    trans: "你好世界".into(),
                    roma: "ni hao".into(),
                    words: vec![
                        Word { start: Some(1000), end: Some(2200), text: "Hello ".into() },
                        Word { start: Some(2200), end: Some(4000), text: "world".into() },
                    ],
                    bg: None,
                    bg_words: Vec::new(),
                    bg_trans: None,
                    singer: Some("v1".into()),
                },
                LyricLine {
                    start: Some(2500),
                    end: Some(4200),
                    text: "oh yeah".into(),
                    trans: "哦耶".into(),
                    roma: String::new(),
                    words: vec![
                        Word { start: Some(2500), end: Some(3200), text: "oh ".into() },
                        Word { start: Some(3200), end: Some(4200), text: "yeah".into() },
                    ],
                    bg: Some(BgField::Flag(true)),
                    bg_words: Vec::new(),
                    bg_trans: None,
                    singer: Some("v1".into()),
                },
                LyricLine {
                    start: Some(5000),
                    end: Some(8000),
                    text: "Second voice".into(),
                    trans: "对唱声部".into(),
                    roma: String::new(),
                    words: vec![
                        Word { start: Some(5000), end: Some(6500), text: "Second ".into() },
                        Word { start: Some(6500), end: Some(8000), text: "voice".into() },
                    ],
                    bg: None,
                    bg_words: Vec::new(),
                    bg_trans: None,
                    singer: Some("v2".into()),
                },
            ],
            ..Default::default()
        };

        let xml = export_ttml(&doc);
        let parsed = parse_ttml(&xml).expect("exported TTML must parse cleanly");
        assert!(parsed.has_word_level);
        assert_eq!(parsed.lines.len(), 2, "attached bg row nests under its lead row");
        assert_eq!(parsed.lines[0].words.len(), 2);
        assert_eq!(parsed.lines[0].trans.as_deref(), Some("你好世界"));
        assert_eq!(parsed.lines[0].roma.as_deref(), Some("ni hao"));
        assert_eq!(parsed.lines[0].bg.as_ref().and_then(|v| v.as_str()), Some("oh yeah"));
        assert_eq!(parsed.lines[0].bg_words.as_ref().map(Vec::len), Some(2));
        assert_eq!(parsed.lines[0].bg_trans.as_deref(), Some("哦耶"));
        assert_eq!(parsed.lines[1].singer.as_deref(), Some("v2"));
        assert_eq!(parsed.lines[1].trans.as_deref(), Some("对唱声部"));
    }

    #[test]
    fn enhanced_lrc_and_plain_lrc_export_format() {
        let doc = LyricDoc {
            title: "Demo".into(),
            artist: "Art".into(),
            lines: vec![LyricLine {
                start: Some(12340),
                end: Some(15000),
                text: "Hi there".into(),
                trans: "你好".into(),
                words: vec![
                    Word { start: Some(12340), end: Some(13500), text: "Hi ".into() },
                    Word { start: Some(13500), end: Some(15000), text: "there".into() },
                ],
                ..Default::default()
            }],
            ..Default::default()
        };
        let elrc = export_enhanced_lrc(&doc);
        assert!(elrc.contains("[00:12.34]<00:12.34>Hi <00:13.50>there<00:15.00>"));
        assert!(elrc.contains("[00:12.34]你好"));

        let plrc = export_plain_lrc(&doc);
        assert!(plrc.contains("[00:12.34]Hi there\n[00:12.34]你好"));
    }

    #[test]
    fn split_text_to_words_handles_cjk_latin_and_mixed() {
        let words = split_text_to_words("你好 world", 1000, 4000);
        assert_eq!(words.len(), 3);
        assert_eq!(words[0].text, "你");
        assert_eq!(words[1].text, "好 ");
        assert_eq!(words[2].text, "world");
        assert_eq!(words[0].start, Some(1000));
        assert_eq!(words[2].end, Some(4000));
    }
}
