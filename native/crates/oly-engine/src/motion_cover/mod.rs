//! Apple Music motion cover lookup, m3u8 variant selection, and LRU disk cache.
//!
//! Primary path: anonymous `amp-api.music.apple.com` Catalog search (`extend=editorialVideo`)
//! -> `motionDetailSquare` (.m3u8) -> H.264 / optional SDR HEVC variant -> `#EXT-X-MAP` .mp4
//! -> atomic disk cache. Falls back to iTunes Search + SSR album page when `amp-api` is unavailable.

use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{SystemTime, UNIX_EPOCH};

use regex::Regex;
use serde::Deserialize;

use crate::net::{self, Transport};

pub const SEARCH_LIMIT: usize = 10;
pub const TRY_CANDIDATES: usize = 3;
pub const MIN_SCORE: i32 = 5;

pub const T_SEARCH_MS: u64 = 8_000;
pub const T_PAGE_MS: u64 = 12_000;
pub const T_M3U8_MS: u64 = 8_000;
pub const T_DL_MS: u64 = 90_000;

pub const MAX_HEIGHT: u32 = 4320;
pub const MEMO_LIMIT: usize = 256;
pub const MISSING_TTL_MS: f64 = 30.0 * 60.0 * 1000.0;
pub const URL_TTL_MS: f64 = 6.0 * 60.0 * 60.0 * 1000.0;
pub const MIN_ASSET_BYTES: u64 = oly_contracts::net::MIN_MOTION_ASSET_BYTES;
// Match the browser UA Apple Music SSR expects before embedding `motionDetailSquare`.
const MOTION_UA: (&str, &str) = (
    "User-Agent",
    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0.0.0 Safari/537.36",
);

static WS_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\s\u3000]+").expect("ws regex"));
static SINGLE_EP_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\s*[-–—]\s*(single|ep)\s*$").expect("single ep regex"));
static EDITION_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\s*[（(\[]\s*(deluxe|explicit|clean)[^)）\]]*[)）\]]\s*$")
        .expect("edition regex")
});
static PAREN_SUBTITLE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\s*[（(]([^()（）]+)[)）]\s*$").expect("paren subtitle regex")
});
static VERSION_TAG_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(live|remix|remixes|acoustic|instrumental|karaoke|cover|demo|sped\s+up|slowed)\b|现场|現場|版")
        .expect("version tag regex")
});
static NON_STUDIO_ALBUM_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(live|remix|remixes|acoustic|instrumental|soundtrack|ost|greatest\s+hits|best\s+of|karaoke|tribute|cover|anthology|collection|highlights|essential)\b|演唱会|現場|现场|精选|精選|原声|原聲")
        .expect("non-studio album regex")
});
static FEAT_TAIL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\s+(?:feat\.?|ft\.?|featuring)\s+.+$").expect("feat regex"));
static ARTIST_SPLIT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\s+(?:feat\.?|ft\.?|featuring)\s+|\s*[,&/、，]\s*").expect("split regex")
});
static SMTC_SPLIT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(.+?)\s+[—–]\s+(.+)$").expect("smtc split regex"));
static LATIN_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[A-Za-z]").expect("latin regex"));
static CJK_HANGUL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\u3040-\u30ff\u3400-\u9fff\uac00-\ud7af]").expect("cjk regex"));
static HAN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\u3400-\u4dbf\u4e00-\u9fff]").expect("han regex"));
static KANA_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\u3040-\u30ff]").expect("kana regex"));
static HANGUL_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\uac00-\ud7af\u1100-\u11ff]").expect("hangul regex"));
static MINI_ALBUM_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bmini\s+album\b").expect("mini album regex"));
static ALBUM_EDITION_TAG_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(live|remix|remixes|acoustic|instrumental|karaoke|cover|demo|sped\s+up|slowed|deluxe|remaster(?:ed)?|anniversary|expanded|complete|special|edition|version|plus|tribute|mandolin|lullaby|music\s+box|8-?bit|piano|orchestra)\b|现场|現場|版|重制|重製|重生|精选|精選|翻唱|伴奏|纯音乐|純音樂|演唱会|演唱會")
        .expect("album edition tag regex")
});
static CROSS_SCRIPT_REJECT_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(live|remix|remixes|acoustic|instrumental|karaoke|cover|demo|tribute|mandolin|lullaby|music\s+box|8-?bit|piano|orchestra|dj\s+mix|mixed|soundtrack|ost|greatest\s+hits|best\s+of|anthology|collection|highlights|essential)\b|演唱会|現場|现场|精选|精選|原声|原聲|翻唱|伴奏|纯音乐|純音樂|曼陀林")
        .expect("cross script reject regex")
});
static MOTION_M3U8_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?s)"motionDetailSquare".{0,1200}?"video":"([^"]+\.m3u8)""#).expect("motion regex")
});
static ALBUM_URL_ID_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"/album/(?:[^/]+/)?(\d+)").expect("album url id regex"));
static CODECS_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"CODECS="([^"]+)""#).expect("codecs regex"));
static VIDEO_RANGE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)VIDEO-RANGE=([A-Za-z0-9_-]+)").expect("video range regex"));
static RES_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"RESOLUTION=(\d+)x(\d+)").expect("res regex"));
static BW_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"BANDWIDTH=(\d+)").expect("bw regex"));
static MAP_URI_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"#EXT-X-MAP:URI="([^"]+)""#).expect("map uri regex"));

mod matching;
mod resolver;
#[cfg(test)]
mod tests;

pub use matching::*;
pub use resolver::MotionCoverResolver;

/// Stream selection tier for Apple Music motion covers.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MotionQuality {
    /// 4A (default): highest resolution & bitrate H.264 stream (no 1080p cap).
    #[default]
    HighH264,
    /// 4B (opt-in): prefer highest resolution & bitrate 8-bit SDR HEVC stream,
    /// falling back to H.264 when unavailable or unsupported by the decoder.
    UltraHevc,
}

impl MotionQuality {
    pub fn tag(self) -> &'static str {
        match self {
            Self::HighH264 => "h264",
            Self::UltraHevc => "hevc",
        }
    }
}

/// Visual fingerprint strictness when verifying a candidate album's static artwork
/// against the player's currently displayed cover.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ArtworkMatchStrength {
    /// Cross-script artist rescue (title and album already match strictly).
    Standard,
    /// Cross-script title/album rescue (requires tighter visual similarity).
    Strict,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct MotionTrackInput {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_ms: Option<u64>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MotionMatch {
    pub collection_id: String,
    pub score: i32,
    pub track_name: String,
    pub artist_name: String,
    pub collection_name: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MotionResult {
    pub ok: bool,
    pub file: Option<PathBuf>,
    pub collection_id: Option<String>,
    pub cached: bool,
    pub album_hit: bool,
    pub match_info: Option<MotionMatch>,
    pub reason: Option<&'static str>,
}

impl MotionResult {
    fn fail(reason: &'static str) -> Self {
        Self {
            ok: false,
            file: None,
            collection_id: None,
            cached: false,
            album_hit: false,
            match_info: None,
            reason: Some(reason),
        }
    }
}

#[derive(Clone, Debug)]
pub struct MotionCacheFile {
    pub name: String,
    pub path: PathBuf,
    pub size: u64,
    pub modified_ms: u128,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CacheStats {
    pub count: usize,
    pub bytes: u64,
}

pub trait MotionStore {
    fn ensure_dir(&self, dir: &Path) -> Result<(), String>;
    fn size(&self, file: &Path) -> Option<u64>;
    fn touch(&self, file: &Path);
    fn list_mp4(&self, dir: &Path) -> Vec<MotionCacheFile>;
    fn remove(&self, file: &Path) -> Result<(), String>;
    fn clear_dir(&self, dir: &Path) -> CacheStats;
    fn download(&self, url: &str, dest: &Path, timeout_ms: u64) -> Result<u64, String>;
}

/// Real filesystem + caller-injected downloader store.
pub struct DiskMotionStore<D> {
    downloader: D,
}

impl<D> DiskMotionStore<D> {
    pub fn new(downloader: D) -> Self {
        Self { downloader }
    }
}

impl<D> MotionStore for DiskMotionStore<D>
where
    D: Fn(&str, &Path, u64) -> Result<u64, String>,
{
    fn ensure_dir(&self, dir: &Path) -> Result<(), String> {
        std::fs::create_dir_all(dir).map_err(|e| e.to_string())
    }

    fn size(&self, file: &Path) -> Option<u64> {
        std::fs::metadata(file).ok().map(|m| m.len())
    }

    fn touch(&self, file: &Path) {
        if let Ok(meta) = std::fs::metadata(file) {
            let needs_touch = meta
                .modified()
                .ok()
                .and_then(|t| SystemTime::now().duration_since(t).ok())
                .is_none_or(|age| age.as_secs() >= 600);
            if !needs_touch {
                return;
            }
        }
        if let Ok(f) = std::fs::OpenOptions::new().write(true).open(file) {
            let _ = f.set_modified(SystemTime::now());
        }
    }

    fn list_mp4(&self, dir: &Path) -> Vec<MotionCacheFile> {
        let Ok(entries) = std::fs::read_dir(dir) else {
            return Vec::new();
        };
        entries
            .filter_map(Result::ok)
            .filter_map(|entry| {
                let path = entry.path();
                let name = path.file_name()?.to_string_lossy().into_owned();
                if !name.ends_with(".mp4") {
                    return None;
                }
                let meta = entry.metadata().ok()?;
                let modified_ms = meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map(|d| d.as_millis())
                    .unwrap_or(0);
                Some(MotionCacheFile {
                    name,
                    path,
                    size: meta.len(),
                    modified_ms,
                })
            })
            .collect()
    }

    fn remove(&self, file: &Path) -> Result<(), String> {
        std::fs::remove_file(file).map_err(|e| e.to_string())
    }

    fn clear_dir(&self, dir: &Path) -> CacheStats {
        let mut removed = 0usize;
        let mut bytes = 0u64;
        for file in self.list_mp4(dir) {
            if std::fs::remove_file(&file.path).is_ok() {
                removed += 1;
                bytes += file.size;
            }
        }
        CacheStats { count: removed, bytes }
    }

    fn download(&self, url: &str, dest: &Path, timeout_ms: u64) -> Result<u64, String> {
        (self.downloader)(url, dest, timeout_ms)
    }
}
