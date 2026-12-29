//! High-resolution static cover fallback resolver.
//!
//! When SMTC provides no thumbnail or only a low-resolution thumbnail, this
//! resolver fetches an 800x800+ cover from QQ Music, NetEase Cloud Music, or
//! iTunes Search, with strict title/artist validation and an LRU disk cache.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use crate::crosslang::norm_txt;
use crate::motion_cover::split_smtc_artist_album;
use crate::net::Transport;

mod providers;
mod score;

use providers::{FetchOutcome, fetch_itunes, fetch_netease, fetch_qq};
#[cfg(test)]
use score::score_candidate;

const HIT_TTL_MS: u64 = 30 * 60 * 1000;
const MISS_TTL_MS: u64 = 5 * 60 * 1000;
const MAX_IMAGE_BYTES: usize = 8 * 1024 * 1024;
const DEFAULT_MAX_CACHE_MB: u64 = 128;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CoverTrackInput {
    pub title: String,
    pub artist: String,
    pub album: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HdCoverResult {
    pub ok: bool,
    pub bytes: Option<Vec<u8>>,
    pub source: Option<&'static str>,
    pub cached: bool,
    pub reason: Option<&'static str>,
}

impl HdCoverResult {
    fn fail(reason: &'static str) -> Self {
        Self {
            ok: false,
            bytes: None,
            source: None,
            cached: false,
            reason: Some(reason),
        }
    }
}

#[derive(Clone)]
struct MemoEntry<T> {
    value: T,
    expires_at: u64,
}

const MEMO_LIMIT: usize = 512;

fn prune_memo<T>(map: &mut HashMap<String, MemoEntry<T>>, now_ms: u64) {
    map.retain(|_, entry| entry.expires_at > now_ms);
    while map.len() > MEMO_LIMIT {
        let oldest = map
            .iter()
            .min_by_key(|(_, entry)| entry.expires_at)
            .map(|(k, _)| k.clone());
        match oldest {
            Some(k) => {
                map.remove(&k);
            }
            None => break,
        }
    }
}

pub struct HdCoverResolver {
    cache_dir: PathBuf,
    hits: HashMap<String, MemoEntry<(PathBuf, &'static str)>>,
    misses: HashMap<String, MemoEntry<()>>,
}

impl HdCoverResolver {
    pub fn new(cache_dir: impl Into<PathBuf>) -> Self {
        Self {
            cache_dir: cache_dir.into(),
            hits: HashMap::new(),
            misses: HashMap::new(),
        }
    }

    pub fn resolve(
        &mut self,
        input: &CoverTrackInput,
        now_ms: u64,
        transport: &dyn Transport,
    ) -> HdCoverResult {
        self.resolve_with_validator(input, now_ms, transport, |_| true)
    }

    pub fn resolve_with_validator<F>(
        &mut self,
        input: &CoverTrackInput,
        now_ms: u64,
        transport: &dyn Transport,
        mut accept: F,
    ) -> HdCoverResult
    where
        F: FnMut(&[u8]) -> bool,
    {
        let title = input.title.trim();
        let (artist, album) = split_smtc_artist_album(&input.artist, &input.album);
        if title.is_empty() || artist.is_empty() {
            return HdCoverResult::fail("missing_metadata");
        }

        let key = cache_key(title, &artist, &album);
        if let Some(entry) = self.hits.get(&key) {
            if entry.expires_at > now_ms {
                if let Ok(bytes) = fs::read(&entry.value.0) {
                    if is_valid_image(&bytes) && accept(&bytes) {
                        return HdCoverResult {
                            ok: true,
                            bytes: Some(bytes),
                            source: Some(entry.value.1),
                            cached: true,
                            reason: None,
                        };
                    }
                }
            }
        }
        if let Some(entry) = self.misses.get(&key) {
            if entry.expires_at > now_ms {
                return HdCoverResult::fail("cached_miss");
            }
        }

        let disk_path = self.cache_dir.join(format!("{key}.img"));
        if let Ok(bytes) = fs::read(&disk_path) {
            if is_valid_image(&bytes) && accept(&bytes) {
                self.hits.insert(
                    key,
                    MemoEntry {
                        value: (disk_path, "cache"),
                        expires_at: now_ms + HIT_TTL_MS,
                    },
                );
                prune_memo(&mut self.hits, now_ms);
                return HdCoverResult {
                    ok: true,
                    bytes: Some(bytes),
                    source: Some("cache"),
                    cached: true,
                    reason: None,
                };
            }
        }

        let mut inconclusive = false;
        let mut take = |outcome: FetchOutcome| match outcome {
            FetchOutcome::Found(s, b) => Some((s, b)),
            FetchOutcome::NotFound => None,
            FetchOutcome::Inconclusive => {
                inconclusive = true;
                None
            }
        };
        let resolved = take(fetch_qq(title, &artist, &album, transport, &mut accept))
            .or_else(|| take(fetch_netease(title, &artist, &album, transport, &mut accept)))
            .or_else(|| take(fetch_itunes(title, &artist, &album, "us", transport, &mut accept)))
            .or_else(|| take(fetch_itunes(title, &artist, &album, "tw", transport, &mut accept)));

        match resolved {
            Some((source, bytes)) => {
                self.write_cache(&disk_path, &bytes);
                self.hits.insert(
                    key,
                    MemoEntry {
                        value: (disk_path, source),
                        expires_at: now_ms + HIT_TTL_MS,
                    },
                );
                prune_memo(&mut self.hits, now_ms);
                HdCoverResult {
                    ok: true,
                    bytes: Some(bytes),
                    source: Some(source),
                    cached: false,
                    reason: None,
                }
            }
            None => {
                // Only cache a negative hit when every provider definitively returned no match;
                // rapid-skip cancellations, timeouts, and validator rejections must never poison
                // the album-scoped miss cache for 5 minutes.
                if !inconclusive {
                    self.misses.insert(
                        key,
                        MemoEntry {
                            value: (),
                            expires_at: now_ms + MISS_TTL_MS,
                        },
                    );
                    prune_memo(&mut self.misses, now_ms);
                }
                HdCoverResult::fail(if inconclusive {
                    "inconclusive"
                } else {
                    "not_found"
                })
            }
        }
    }

    pub fn clear_memory(&mut self) {
        self.hits.clear();
        self.misses.clear();
    }

    pub fn prune_expired(&mut self, now_ms: u64) {
        prune_memo(&mut self.hits, now_ms);
        prune_memo(&mut self.misses, now_ms);
        if self.hits.is_empty() && self.hits.capacity() > 16 {
            self.hits = HashMap::new();
        }
        if self.misses.is_empty() && self.misses.capacity() > 16 {
            self.misses = HashMap::new();
        }
    }

    fn write_cache(&self, path: &Path, bytes: &[u8]) {
        static TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        if fs::create_dir_all(&self.cache_dir).is_err() {
            return;
        }
        let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let stem = path.file_name().and_then(|s| s.to_str()).unwrap_or("cover");
        let tmp = self
            .cache_dir
            .join(format!("{stem}.{}.{seq}.tmp", std::process::id()));
        if fs::write(&tmp, bytes).is_ok() && fs::rename(&tmp, path).is_err() {
            let _ = fs::remove_file(&tmp);
        }
        static PRUNE_WRITES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        if PRUNE_WRITES.fetch_add(1, std::sync::atomic::Ordering::Relaxed) % 8 == 0 {
            prune_cache(&self.cache_dir, DEFAULT_MAX_CACHE_MB * 1024 * 1024);
        }
    }
}

fn cache_key(title: &str, artist: &str, album: &str) -> String {
    // Version prefix invalidates pre-v2 disk cache entries written before validator gating.
    let raw = if album.is_empty() {
        format!("v2|{}|{}", norm_txt(title), norm_txt(artist))
    } else {
        format!("v2|{}|{}", norm_txt(album), norm_txt(artist))
    };
    let mut hash: u64 = 0xcbf29ce484222325;
    for b in raw.as_bytes() {
        hash ^= u64::from(*b);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    format!("{hash:016x}")
}

fn prune_cache(dir: &Path, max_bytes: u64) {
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(PathBuf, u64, std::time::SystemTime)> = Vec::new();
    let mut total = 0u64;
    for entry in entries.flatten() {
        let path = entry.path();
        let ext = path.extension().and_then(|e| e.to_str());
        if ext == Some("tmp") {
            let is_stale = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| std::time::SystemTime::now().duration_since(t).ok())
                .is_some_and(|age| age.as_secs() >= 60);
            if is_stale {
                let _ = fs::remove_file(&path);
            }
            continue;
        }
        if ext != Some("img") {
            continue;
        }
        if let Ok(meta) = entry.metadata() {
            let size = meta.len();
            let modified = meta.modified().unwrap_or(std::time::SystemTime::UNIX_EPOCH);
            total = total.saturating_add(size);
            files.push((path, size, modified));
        }
    }
    if total <= max_bytes {
        return;
    }
    files.sort_by_key(|(_, _, modified)| *modified);
    for (path, size, _) in files {
        if total <= max_bytes {
            break;
        }
        if fs::remove_file(&path).is_ok() {
            total = total.saturating_sub(size);
        }
    }
}

pub(super) fn is_valid_image(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.len() > MAX_IMAGE_BYTES {
        return false;
    }
    bytes.starts_with(&[0x89, b'P', b'N', b'G'])
        || bytes.starts_with(&[0xFF, 0xD8, 0xFF])
        || (bytes.len() > 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP")
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::{HttpRequest, HttpResponse};
    use std::sync::Mutex;

    struct StubTransport {
        responses: Mutex<Vec<(String, HttpResponse)>>,
    }

    impl Transport for StubTransport {
        fn send(&self, req: &HttpRequest) -> Result<HttpResponse, crate::net::HttpError> {
            let mut list = self.responses.lock().unwrap();
            if let Some(pos) = list.iter().position(|(pat, _)| req.url.contains(pat)) {
                Ok(list.remove(pos).1)
            } else {
                Ok(HttpResponse {
                    status: 404,
                    content_type: String::new(),
                    body: Vec::new(),
                })
            }
        }
    }

    fn fake_jpeg() -> Vec<u8> {
        vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10]
    }

    #[test]
    fn resolves_qq_cover_and_uses_disk_cache_on_repeat() {
        let dir = std::env::temp_dir().join(format!("oly-hd-cover-test-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let transport = StubTransport {
            responses: Mutex::new(vec![
                (
                    "client_search_cp".into(),
                    HttpResponse {
                        status: 200,
                        content_type: "application/json".into(),
                        body: r#"{"data":{"song":{"list":[{"songname":"晴天","albumname":"叶惠美","albummid":"000MkMni19ClKG","singer":[{"name":"周杰伦"}]}]}}}"#.as_bytes().to_vec(),
                    },
                ),
                (
                    "T002R800x800M000000MkMni19ClKG.jpg".into(),
                    HttpResponse {
                        status: 200,
                        content_type: "image/jpeg".into(),
                        body: fake_jpeg(),
                    },
                ),
            ]),
        };

        let input = CoverTrackInput {
            title: "晴天".into(),
            artist: "周杰伦".into(),
            album: "叶惠美".into(),
        };

        let mut resolver = HdCoverResolver::new(&dir);
        let first = resolver.resolve(&input, 1_000, &transport);
        assert!(first.ok);
        assert_eq!(first.source, Some("qq"));
        assert!(!first.cached);
        assert_eq!(first.bytes.as_deref(), Some(fake_jpeg().as_slice()));

        // Fresh resolver with empty transport hits disk cache.
        let empty_transport = StubTransport {
            responses: Mutex::new(Vec::new()),
        };
        let mut second_resolver = HdCoverResolver::new(&dir);
        let second = second_resolver.resolve(&input, 2_000, &empty_transport);
        assert!(second.ok);
        assert!(second.cached);
        assert_eq!(second.source, Some("cache"));
        assert_eq!(second.bytes.as_deref(), Some(fake_jpeg().as_slice()));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn rejects_mismatched_cover_artist() {
        assert!(
            score_candidate(
                "晴天 (原唱 周杰伦)",
                "某翻唱歌手",
                "翻唱合集",
                "晴天",
                "周杰伦",
                "叶惠美",
                false,
                false
            )
            .is_none()
        );
    }

    #[test]
    fn single_ep_suffix_matches_bare_single_album_without_matching_distinct_lp() {
        let s = score_candidate(
            "Good Luck, Babe!",
            "Chappell Roan",
            "Good Luck, Babe!",
            "Good Luck, Babe!",
            "Chappell Roan",
            "Good Luck, Babe! - Single",
            false,
            false,
        );
        assert!(s.is_some_and(|v| v >= 170), "expected high score, got {s:?}");

        let distinct = score_candidate(
            "Good Luck, Babe!",
            "Chappell Roan",
            "The Rise and Fall of a Midwest Princess",
            "Good Luck, Babe!",
            "Chappell Roan",
            "Good Luck, Babe! - Single",
            false,
            false,
        );
        assert!(
            distinct.is_none(),
            "distinct LP should still be rejected: {distinct:?}"
        );
    }

    #[test]
    fn strict_album_and_single_isolation_covers_hell_and_editions() {
        // Empty candidate album must not bypass album check.
        assert!(
            score_candidate(
                "HELL",
                "G.E.M. 邓紫棋",
                "",
                "HELL",
                "G.E.M.",
                "REVELATION",
                false,
                false
            )
            .is_none()
        );
        // Spanish LP Revelación must never match REVELATION or HELL - Single.
        assert!(
            score_candidate(
                "Hell",
                "G.E.M.",
                "Revelación",
                "HELL",
                "G.E.M.",
                "REVELATION",
                true,
                true
            )
            .is_none()
        );
        assert!(
            score_candidate(
                "HELL",
                "G.E.M.",
                "REVELATION",
                "HELL",
                "G.E.M.",
                "HELL - Single",
                true,
                true
            )
            .is_none()
        );
        // Cross-script artist on iTunes tw (`鄧紫棋` vs `G.E.M.`) passes when title + album match exactly.
        assert!(
            score_candidate(
                "HELL",
                "鄧紫棋",
                "HELL - Single",
                "HELL",
                "G.E.M.",
                "HELL - Single",
                true,
                true
            )
            .is_some()
        );
        // Studio LP must not match a same-named `- Single` on iTunes when album != title.
        assert!(
            score_candidate(
                "34+35",
                "Ariana Grande",
                "Positions - Single",
                "34+35",
                "Ariana Grande",
                "Positions",
                true,
                true
            )
            .is_none()
        );
        // Short album or unmatched edition suffix (`18` vs `18 Plus`, `RED` vs `Red (Taylor's Version)`) rejected.
        assert!(
            score_candidate(
                "A.I.N.Y.",
                "G.E.M.",
                "18 Plus",
                "A.I.N.Y.",
                "G.E.M.",
                "18",
                false,
                false
            )
            .is_none()
        );
        assert!(
            score_candidate(
                "Red",
                "Taylor Swift",
                "Red (Taylor's Version)",
                "Red",
                "Taylor Swift",
                "Red",
                true,
                true
            )
            .is_none()
        );
    }

    #[test]
    fn rejected_candidate_falls_through_to_next_source_without_poisoning_cache() {
        let dir = std::env::temp_dir().join(format!("oly-hd-cover-val-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let bad_jpg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x01];
        let good_jpg = vec![0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x02];
        let transport = StubTransport {
            responses: Mutex::new(vec![
                (
                    "client_search_cp".into(),
                    HttpResponse {
                        status: 200,
                        content_type: "application/json".into(),
                        body: r#"{"data":{"song":{"list":[{"songname":"HELL","albumname":"HELL","albummid":"badmid","singer":[{"name":"G.E.M."}]}]}}}"#.as_bytes().to_vec(),
                    },
                ),
                (
                    "T002R1500x1500M000badmid.jpg".into(),
                    HttpResponse {
                        status: 200,
                        content_type: "image/jpeg".into(),
                        body: bad_jpg.clone(),
                    },
                ),
                (
                    "itunes.apple.com/search".into(),
                    HttpResponse {
                        status: 200,
                        content_type: "application/json".into(),
                        body: r#"{"results":[{"trackName":"HELL","artistName":"鄧紫棋","collectionName":"HELL - Single","artworkUrl100":"https://example.com/good/100x100bb.jpg"}]}"#.as_bytes().to_vec(),
                    },
                ),
                (
                    "https://example.com/good/2000x2000bb.jpg".into(),
                    HttpResponse {
                        status: 200,
                        content_type: "image/jpeg".into(),
                        body: good_jpg.clone(),
                    },
                ),
            ]),
        };

        let input = CoverTrackInput {
            title: "HELL".into(),
            artist: "G.E.M.".into(),
            album: "HELL - Single".into(),
        };
        let mut resolver = HdCoverResolver::new(&dir);
        let res = resolver.resolve_with_validator(&input, 1_000, &transport, |b| {
            b == good_jpg.as_slice()
        });
        assert!(res.ok);
        assert_eq!(res.source, Some("itunes"));
        assert_eq!(res.bytes.as_deref(), Some(good_jpg.as_slice()));

        let _ = fs::remove_dir_all(&dir);
    }
}
