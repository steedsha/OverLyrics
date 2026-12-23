//! Document assembly: `buildDoc`, `stripMetaLines`, field attachment, `compose`.
//!
//! Ported 1:1 from the builder half of `src/engine/index.ts`. The order of the
//! steps is load-bearing, not stylistic:
//!
//! 1. parse the raw chart,
//! 2. paste row-indexed translations (KRC's `translationList`) **before**
//!    `stripMetaLines` removes the leading credit rows — otherwise the arrays no
//!    longer line up and the whole translation is dropped,
//! 3. strip metadata rows,
//! 4. detect the instrumental placeholder,
//! 5. paste independent translation/romanisation LRCs by time,
//! 6. drop rows without a start time (a plain-text chart must not become a
//!    zero-row `ok: true` document).
//!
//! Goldens: `native/tests/fixtures/oracle/engine/{build-doc,attach,compose}.json`.

mod compose;
mod credits;

pub use compose::{
    attach_field, attach_words, compose, merge_lrc_field, should_fill_gaps, trans_gaps,
    ComposedDoc, Field,
};
pub use credits::{instrumental_only, strip_meta_lines};

use serde::{Deserialize, Serialize};

use compose::apply_line_list;
use crate::parsers::parse_lyrics;
use crate::types::{BuiltDoc, Candidate, DocLine, ParsedLine};

/// The line shown for an instrumental track.
pub const INSTRUMENTAL_TEXT: &str = "纯音乐，请欣赏";

/// The raw payload a source returned for one candidate.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RawLyrics {
    pub raw: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub translation_list: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub romanization_list: Option<Vec<String>>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub translation_lrc: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roma_lrc: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
}

/// What the source layer knows about the chosen provider + candidate.
#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase", default)]
pub struct ScoredCandidate {
    pub id: String,
    pub best: Candidate,
}

/// True when translation rows cover enough of the document to earn a `[翻译]`
/// quality badge. Full-length tracks (> 8 lines) require at least 10% coverage
/// so a few sporadic English-phrase translations in a Chinese song never
/// masquerade as a translated release.
pub fn has_substantial_translation(total_lines: usize, trans_lines: usize) -> bool {
    if trans_lines == 0 {
        return false;
    }
    total_lines <= 8 || trans_lines * 10 >= total_lines
}

/// `buildDoc(scored, ly)` — turn one source's raw payload into a document.
pub fn build_doc(scored: &ScoredCandidate, ly: &RawLyrics) -> Option<BuiltDoc> {
    let mut base = parse_lyrics(&ly.raw)?;
    if base.lines.is_empty() {
        return None;
    }

    if let Some(list) = ly.translation_list.as_ref().filter(|l| !l.is_empty()) {
        if apply_line_list(&mut base.lines, list, Field::Trans) {
            base.has_translation = base.lines.iter().any(|l| l.trans.is_some());
        }
    }
    if let Some(list) = ly.romanization_list.as_ref().filter(|l| !l.is_empty()) {
        if apply_line_list(&mut base.lines, list, Field::Roma) {
            base.has_romanization = Some(base.lines.iter().any(|l| l.roma.is_some()));
        }
    }

    let artist = scored.best.artist_text();
    strip_meta_lines(&mut base, &scored.best.title, &artist);

    let instrumental = instrumental_only(&base.lines);
    if instrumental {
        base.lines = vec![ParsedLine {
            start: Some(0),
            end: None,
            text: INSTRUMENTAL_TEXT.to_string(),
            words: Vec::new(),
            ..ParsedLine::default()
        }];
        base.has_word_level = false;
        base.has_translation = false;
        base.has_romanization = None;
        base.has_background = None;
    } else if base.lines.is_empty() {
        return None;
    }

    if let Some(lrc) = ly.translation_lrc.as_ref().filter(|_| !base.has_translation) {
        merge_lrc_field(&mut base, lrc, Field::Trans);
    }
    if let Some(lrc) = ly.roma_lrc.as_ref().filter(|_| base.has_romanization != Some(true)) {
        merge_lrc_field(&mut base, lrc, Field::Roma);
    }

    let out_lines: Vec<ParsedLine> = base.lines.into_iter().filter(|l| l.start.is_some()).collect();
    if out_lines.is_empty() {
        return None;
    }
    if base.has_translation {
        let trans_count = out_lines
            .iter()
            .filter(|l| l.trans.as_deref().is_some_and(|t| !t.trim().is_empty()))
            .count();
        base.has_translation = has_substantial_translation(out_lines.len(), trans_count);
    }

    let lines = out_lines
        .into_iter()
        .map(|l| DocLine {
            start: l.start.unwrap_or(0),
            end: l.end,
            text: l.text,
            bg: l.bg,
            trans: l.trans,
            roma: l.roma,
            singer: l.singer,
            bg_words: l.bg_words,
            bg_trans: l.bg_trans,
            words: (!l.words.is_empty()).then_some(l.words),
        })
        .collect();

    // `scored.best.match?.score ?? 0` — the score the search stage recorded on
    // the candidate. `percent` is the picker's own field and is only a fallback
    // for callers that hand a picker result straight to `buildDoc`.
    let (match_score, match_percent) = match scored.best.match_info.as_ref() {
        Some(info) => (info.score, info.percent),
        None => {
            let percent = scored.best.percent.unwrap_or(0.0);
            (percent, percent)
        }
    };
    // `scored.best.durationMs || 0`; older call sites only carried seconds.
    let duration_ms = match (scored.best.duration_ms, scored.best.duration_sec) {
        (Some(ms), _) => ms.round() as i64,
        (None, Some(sec)) => (sec * 1000.0).round() as i64,
        (None, None) => 0,
    };
    Some(BuiltDoc {
        ok: true,
        provider: scored.id.clone(),
        provider_name: source_label(&scored.id).to_string(),
        id: scored.best.id.clone(),
        title: scored.best.title.clone(),
        artists: scored.best.artists.clone().unwrap_or_default(),
        album: scored.best.album.clone().unwrap_or_default(),
        duration_ms,
        match_score,
        match_percent,
        reference: ly.reference.clone().unwrap_or_default(),
        format: base.format,
        timing: base.timing,
        lang: base.lang,
        has_word_level: base.has_word_level,
        has_translation: base.has_translation,
        has_romanization: base.has_romanization.unwrap_or(false),
        has_background: base.has_background.unwrap_or(false),
        duet: base.duet.unwrap_or(false),
        instrumental,
        lines,
        credits: base.credits,
        ..BuiltDoc::default()
    })
}

/// `SOURCE_LABEL[scored.id] || scored.id` — providers the table does not know
/// (LRCLIB) display their own id rather than borrowing another source's name.
fn source_label(id: &str) -> &str {
    match id {
        "kugou" => "酷狗音乐",
        "netease" => "网易云音乐",
        "qq" => "QQ 音乐",
        other => other,
    }
}

#[cfg(test)]
mod translation_threshold_tests {
    use super::*;
    use crate::types::ParsedLyrics;

    #[test]
    fn sparse_translations_on_full_tracks_do_not_earn_translation_badge() {
        assert!(!has_substantial_translation(112, 3));
        assert!(!has_substantial_translation(50, 4));
        assert!(has_substantial_translation(50, 5));
        assert!(has_substantial_translation(34, 34));
        assert!(has_substantial_translation(3, 1));
        assert!(!has_substantial_translation(3, 0));
    }

    #[test]
    fn build_doc_preserves_single_word_karaoke_timings() {
        let scored = ScoredCandidate {
            id: "amll".into(),
            best: Candidate {
                source: "amll".into(),
                id: "t1".into(),
                title: "Test".into(),
                percent: Some(100.0),
                ..Default::default()
            },
        };
        let raw = RawLyrics {
            raw: r#"<tt xmlns="http://www.w3.org/ns/ttml"><body><div><p begin="1.000s" end="4.000s"><span begin="1.200s" end="2.800s">Yeah</span></p></div></body></tt>"#.into(),
            ..Default::default()
        };
        let doc = build_doc(&scored, &raw).expect("built doc");
        assert!(doc.has_word_level);
        let words = doc.lines[0].words.as_ref().expect("single word kept");
        assert_eq!(words.len(), 1);
        assert_eq!(words[0].start, Some(1200));
        assert_eq!(words[0].end, Some(2800));
    }

    #[test]
    fn strip_meta_lines_cleans_trailing_credits_block() {
        let mut parsed = ParsedLyrics {
            lines: vec![
                ParsedLine { start: Some(1000), text: "Hello world".into(), ..Default::default() },
                ParsedLine { start: Some(5000), text: "Mixed by: John Doe".into(), ..Default::default() },
                ParsedLine { start: Some(6000), text: "Produced by: Jane Doe".into(), ..Default::default() },
            ],
            ..Default::default()
        };
        strip_meta_lines(&mut parsed, "Song", "Artist");
        assert_eq!(parsed.lines.len(), 1);
        assert_eq!(parsed.lines[0].text, "Hello world");
    }
}
