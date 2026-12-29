//! The five lyric providers, ported from `src/engine/sources/index.ts`.
//!
//! Every adapter takes a [`Transport`] instead of owning a client: the live app
//! hands it the WinHTTP stack from `oly-platform-win`, and the parity suite hands
//! it the recorded byte streams from `native/tests/fixtures/http/recorded.json`.
//! Request shapes — URL, method, headers, body, timeout — are therefore pinned
//! by fixtures: a changed header or query fails a test.
//!
//! Provider quirks that are load-bearing and easy to "fix" wrongly:
//!
//! * Kugou search results carry `hash`/`duration` (seconds) and the lyric search
//!   has to echo both back or it returns nothing;
//! * QQ search is IP rate limited: `code 2001` means cool down and let the other
//!   sources answer, never retry in place;
//! * QQ's `<content>` is encrypted hex while `<contentts>` is plain LRC, and
//!   `<contentroma>` is encrypted hex that must be inflated before the timeline
//!   sniff;
//! * LRCLIB intermittently 503s and is retried exactly once after two seconds;
//! * AMLLDB ignores the artist in the query (its server matches a title
//!   substring) and has no duration at all.

use std::fmt;
use std::io::Read;
use std::sync::Mutex;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};

use crate::decrypt::{decrypt_krc, krc_romanizations, krc_translations, triple_des_decrypt};
use crate::net::{self, HttpError, Transport};
use crate::sources::{LrclibEntry, amlldb_title_related, lrclib_map_entries};
use crate::types::{Candidate, Track};

pub(crate) mod amlldb;
mod kugou;
mod lrclib;
pub(crate) mod netease;
mod qq;

pub use amlldb::AmlldbSource;
pub use kugou::KugouSource;
pub use lrclib::LrclibSource;
pub use netease::NeteaseSource;
pub use qq::QqSource;

/// What one provider can deliver.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Supports {
    pub word: bool,
    pub trans: bool,
    pub roma: bool,
}

/// A provider failure. The search service isolates these per source: one broken
/// provider never blocks the others.
#[derive(Debug)]
pub enum ProviderError {
    Http(HttpError),
    /// The provider answered but has nothing usable ("未提供此曲目的歌词").
    Message(String),
}

impl fmt::Display for ProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Http(err) => write!(f, "{err}"),
            Self::Message(message) => write!(f, "{message}"),
        }
    }
}

impl std::error::Error for ProviderError {}

impl From<HttpError> for ProviderError {
    fn from(err: HttpError) -> Self {
        Self::Http(err)
    }
}

/// What a provider returns when a candidate's lyrics are fetched.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ProviderResult {
    pub raw: String,
    pub format: String,
    /// Per-line translation rows that belong to `raw` by line index (KRC).
    pub translation_list: Option<Vec<String>>,
    /// Per-line romanization rows that belong to `raw` by line index (KRC).
    pub romanization_list: Option<Vec<String>>,
    /// A second, independent LRC/QRC document carrying translations.
    pub translation_lrc: Option<String>,
    pub roma_lrc: Option<String>,
    pub reference: String,
}

/// Per-search knobs. `keep_plain` is LRCLIB's rescue mode: keep untimed rows so
/// a `中文 - English` title can be split, then filter them again before delivery.
#[derive(Clone, Copy, Debug, Default)]
pub struct SearchOptions {
    pub keep_plain: bool,
}

/// One lyric provider.
pub trait LyricsSource: Send + Sync {
    fn id(&self) -> &'static str;
    fn name(&self) -> &'static str;
    fn supports(&self) -> Supports;
    /// Per-source search budget. The service uses the widest one; a provider
    /// that is slow only drags itself (the fan-out is concurrent).
    fn search_budget_ms(&self) -> u64 {
        2500
    }
    /// Per-source lyric probe budget. Slow community sources (e.g. AMLL) can
    /// override this without delaying faster concurrent sources.
    fn probe_budget_ms(&self) -> u64 {
        3500
    }
    fn search(
        &self,
        transport: &dyn Transport,
        track: &Track,
        opts: &SearchOptions,
    ) -> Result<Vec<Candidate>, ProviderError>;
    fn lyrics(
        &self,
        transport: &dyn Transport,
        candidate: &Candidate,
    ) -> Result<ProviderResult, ProviderError>;
}

// ---------------------------------------------------------------- helpers --

pub(super) fn keyword(track: &Track) -> String {
    let artist = track.artist.clone().unwrap_or_default();
    [track.title.as_str(), artist.as_str()]
        .into_iter()
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

pub(super) fn text(value: &Value, key: &str) -> String {
    value
        .get(key)
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

pub(super) fn number(value: &Value, key: &str) -> f64 {
    value.get(key).and_then(Value::as_f64).unwrap_or(0.0)
}

pub(super) fn extra_text(candidate: &Candidate, key: &str) -> String {
    candidate
        .extra
        .as_ref()
        .and_then(|extra| extra.get(key))
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_string()
}

pub(super) fn extra_number(candidate: &Candidate, key: &str) -> f64 {
    candidate
        .extra
        .as_ref()
        .and_then(|extra| extra.get(key))
        .and_then(Value::as_f64)
        .unwrap_or(0.0)
}

/// `String(number)` in JS: whole values print without a fractional part.
pub(super) fn js_number(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 9e15 {
        format!("{}", value as i64)
    } else {
        format!("{value}")
    }
}

pub(super) static LRC_TIMING_RE: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"\[\d{1,3}:\d{1,2}").expect("lrc timing regex"));
pub(super) static QRC_TIMING_RE: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"\[\d+,\d+\]").expect("qrc timing regex"));
pub(super) static QRC_OR_CONTENT_RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"LyricContent=|\[\d+,\d+\]").expect("qrc regex")
});
pub(super) static NETEASE_TIMING_RE: std::sync::LazyLock<regex::Regex> =
    std::sync::LazyLock::new(|| regex::Regex::new(r"\d{1,3}:\d{1,2}").expect("timing regex"));
pub(super) static AMLL_TTML_GATE_RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r#"<p\b[^>]*\bbegin\s*=\s*""#).expect("ttml gate")
});
pub(super) static QQ_CDATA_CONTENT_RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"<content\b[^>]*>\s*<!\[CDATA\[([\s\S]*?)\]\]>").expect("qq content")
});
pub(super) static QQ_CDATA_TS_RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"<contentts\b[^>]*>\s*<!\[CDATA\[([\s\S]*?)\]\]>").expect("qq contentts")
});
pub(super) static QQ_CDATA_ROMA_RE: std::sync::LazyLock<regex::Regex> = std::sync::LazyLock::new(|| {
    regex::Regex::new(r"<contentroma\b[^>]*>\s*<!\[CDATA\[([\s\S]*?)\]\]>").expect("qq contentroma")
});

pub(super) fn has_timing(text: &str) -> bool {
    LRC_TIMING_RE.is_match(text) || QRC_TIMING_RE.is_match(text) || text.contains("LyricContent=")
}

pub(super) fn hex_bytes(text: &str) -> Option<Vec<u8>> {
    if text.len() < 32 || text.len() % 2 != 0 || !text.chars().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let mut out = Vec::with_capacity(text.len() / 2);
    let bytes = text.as_bytes();
    for pair in bytes.chunks(2) {
        let high = (pair[0] as char).to_digit(16)? as u8;
        let low = (pair[1] as char).to_digit(16)? as u8;
        out.push(high << 4 | low);
    }
    Some(out)
}

/// QQ's ciphertext is zlib-wrapped deflate; a few payloads are raw deflate.
pub(super) fn inflate_any(bytes: &[u8]) -> Option<String> {
    const MAX_INFLATED_BYTES: usize = 4 * 1024 * 1024;
    for zlib in [true, false] {
        let mut out = String::new();
        let ok = if zlib {
            flate2::read::ZlibDecoder::new(bytes)
                .take(MAX_INFLATED_BYTES as u64 + 1)
                .read_to_string(&mut out)
                .is_ok()
        } else {
            flate2::read::DeflateDecoder::new(bytes)
                .take(MAX_INFLATED_BYTES as u64 + 1)
                .read_to_string(&mut out)
                .is_ok()
        };
        if ok && out.len() <= MAX_INFLATED_BYTES {
            return Some(out);
        }
    }
    None
}

pub(super) fn split_artists(value: &str) -> Vec<String> {
    value
        .split(['\u{3001}', ','])
        .map(|part| part.trim().to_string())
        .filter(|part| !part.is_empty())
        .collect()
}


/// The registry, in the reference's order (Kugou and NetEase first, QQ third,
/// the two overseas catalogues last).
pub fn create_sources() -> Vec<Box<dyn LyricsSource>> {
    vec![
        Box::new(KugouSource::new()),
        Box::new(NeteaseSource::new()),
        Box::new(QqSource::new()),
        Box::new(LrclibSource::new()),
        Box::new(AmlldbSource::new()),
        Box::new(crate::apple_music::AppleMusicSource::new()),
    ]
}
