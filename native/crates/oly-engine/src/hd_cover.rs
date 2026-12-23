//! High-resolution static cover fallback resolver.
//!
//! When SMTC provides no thumbnail or only a low-resolution thumbnail, this
//! resolver fetches an 800x800+ cover from QQ Music, NetEase Cloud Music, or
//! iTunes Search, with strict title/artist validation and an LRU disk cache.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use serde::Deserialize;

use crate::crosslang::norm_txt;
use crate::identity::{artist_ok, is_cross_script, title_ok};
use crate::motion_cover::split_smtc_artist_album;
use crate::net::{HttpRequest, Transport};

const REQUEST_TIMEOUT_MS: u64 = 6_000;
const IMAGE_TIMEOUT_MS: u64 = 8_000;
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
        let resolved = match fetch_qq(title, &artist, &album, transport, &mut accept) {
            FetchOutcome::Found(s, b) => Some((s, b)),
            FetchOutcome::NotFound => None,
            FetchOutcome::Inconclusive => {
                inconclusive = true;
                None
            }
        }
        .or_else(|| match fetch_netease(title, &artist, &album, transport, &mut accept) {
            FetchOutcome::Found(s, b) => Some((s, b)),
            FetchOutcome::NotFound => None,
            FetchOutcome::Inconclusive => {
                inconclusive = true;
                None
            }
        })
        .or_else(|| match fetch_itunes(title, &artist, &album, "us", transport, &mut accept) {
            FetchOutcome::Found(s, b) => Some((s, b)),
            FetchOutcome::NotFound => None,
            FetchOutcome::Inconclusive => {
                inconclusive = true;
                None
            }
        })
        .or_else(|| match fetch_itunes(title, &artist, &album, "tw", transport, &mut accept) {
            FetchOutcome::Found(s, b) => Some((s, b)),
            FetchOutcome::NotFound => None,
            FetchOutcome::Inconclusive => {
                inconclusive = true;
                None
            }
        });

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
        if fs::write(&tmp, bytes).is_ok() {
            if fs::rename(&tmp, path).is_err() {
                let _ = fs::remove_file(&tmp);
            }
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

fn is_valid_image(bytes: &[u8]) -> bool {
    if bytes.is_empty() || bytes.len() > MAX_IMAGE_BYTES {
        return false;
    }
    bytes.starts_with(&[0x89, b'P', b'N', b'G'])
        || bytes.starts_with(&[0xFF, 0xD8, 0xFF])
        || (bytes.len() > 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP")
}

fn is_single_ep_label(s: &str) -> bool {
    let low = s.to_lowercase();
    low.contains("- single")
        || low.contains("- ep")
        || low.ends_with(" (single)")
        || low.ends_with(" (ep)")
}

fn strip_single_ep_suffix(s: &str) -> &str {
    let trimmed = s.trim();
    for suffix in [" - single", " - ep", " (single)", " (ep)"] {
        if let Some(start) = trimmed.len().checked_sub(suffix.len()) {
            if let Some(tail) = trimmed.get(start..) {
                if start > 0 && tail.eq_ignore_ascii_case(suffix) {
                    return trimmed[..start].trim_end();
                }
            }
        }
    }
    trimmed
}

fn is_bare_self_titled(album: &str, title: &str) -> bool {
    let trimmed = album.trim();
    if trimmed.is_empty() || is_single_ep_label(trimmed) {
        return false;
    }
    let na = norm_txt(trimmed);
    let nt = norm_txt(title);
    !na.is_empty() && !nt.is_empty() && na == nt
}

fn has_unmatched_edition_tag(cand_album: &str, want_album: &str) -> bool {
    let low_c = cand_album.to_lowercase();
    let low_w = want_album.to_lowercase();
    for tag in [
        "deluxe",
        "live",
        "remix",
        "plus",
        "version",
        "remaster",
        "acoustic",
        "anniversary",
        "expanded",
        "complete",
        "instrumental",
        "special",
        "edition",
        "demo",
        "重制",
        "重生",
        "现场",
        "精选",
    ] {
        if low_c.contains(tag) && !low_w.contains(tag) {
            return true;
        }
    }
    false
}

#[allow(clippy::too_many_arguments)]
fn score_candidate(
    cand_title: &str,
    cand_artist: &str,
    cand_album: &str,
    title: &str,
    artist: &str,
    album: &str,
    strict_single_label: bool,
    allow_cross_script_artist: bool,
) -> Option<i32> {
    if !title_ok(cand_title, title, Some(artist)) {
        return None;
    }
    let a_ok = artist_ok(&[cand_artist.to_string()], artist);
    let cross_script_artist = !a_ok
        && allow_cross_script_artist
        && is_cross_script(artist, &[cand_artist.to_string()]);
    if !a_ok && !cross_script_artist {
        return None;
    }
    let mut score = 100;
    let nt = norm_txt(title);
    let nct = norm_txt(cand_title);
    let exact_title = nct == nt;
    if exact_title {
        score += 40;
    }
    if cross_script_artist && (!exact_title || album.is_empty() || cand_album.is_empty()) {
        return None;
    }
    if !album.is_empty() {
        if cand_album.is_empty() {
            return None;
        }
        let na = norm_txt(album);
        let nca = norm_txt(cand_album);
        let na_base = norm_txt(strip_single_ep_suffix(album));
        let nca_base = norm_txt(strip_single_ep_suffix(cand_album));
        let want_single = is_single_ep_label(album);
        let cand_single = is_single_ep_label(cand_album);
        let bare_self_titled = is_bare_self_titled(album, title);
        if strict_single_label {
            if want_single && !cand_single {
                return None;
            }
            if !want_single && cand_single && !bare_self_titled {
                return None;
            }
        } else {
            if !want_single && cand_single && !bare_self_titled {
                return None;
            }
            if want_single && !cand_single && (na_base.is_empty() || nca_base != na_base || na_base != nt) {
                return None;
            }
        }
        if nca == na {
            score += 45;
        } else if !na_base.is_empty() && nca_base == na_base {
            score += 35;
        } else if !cross_script_artist
            && !want_single
            && !cand_single
            && na.chars().count() >= 6
            && nca.chars().count() >= 6
            && (nca.contains(&na) || na.contains(&nca))
            && !has_unmatched_edition_tag(cand_album, album)
        {
            score += 12;
        } else {
            return None;
        }
    }
    let low_query = title.to_lowercase();
    let low_cand = cand_title.to_lowercase();
    for tag in ["翻唱", "cover", "live", "伴奏", "instrumental", "dj", "remix"] {
        if low_cand.contains(tag) && !low_query.contains(tag) {
            score -= 45;
        }
    }
    if score < 100 {
        return None;
    }
    Some(score)
}

fn url_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len() * 2);
    for b in input.as_bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                out.push(*b as char);
            }
            b' ' => out.push_str("%20"),
            _ => {
                out.push('%');
                out.push_str(&format!("{b:02X}"));
            }
        }
    }
    out
}

enum FetchOutcome {
    Found(&'static str, Vec<u8>),
    NotFound,
    Inconclusive,
}

fn fetch_image(url: &str, referer: Option<&str>, transport: &dyn Transport) -> Result<Option<Vec<u8>>, ()> {
    let mut req = HttpRequest::get(url, IMAGE_TIMEOUT_MS);
    if let Some(r) = referer {
        req = req.header("Referer", r);
    }
    let resp = transport.send(&req).map_err(|_| ())?;
    if resp.status == 404 {
        return Ok(None);
    }
    if resp.status < 200 || resp.status >= 300 {
        return Err(());
    }
    if !is_valid_image(&resp.body) {
        return Ok(None);
    }
    Ok(Some(resp.body))
}

#[derive(Deserialize)]
struct QqSearchResp {
    data: Option<QqData>,
}
#[derive(Deserialize)]
struct QqData {
    song: Option<QqSongList>,
}
#[derive(Deserialize)]
struct QqSongList {
    #[serde(default)]
    list: Vec<QqSong>,
}
#[derive(Deserialize)]
struct QqSong {
    #[serde(default)]
    songname: String,
    #[serde(default)]
    albumname: String,
    #[serde(default)]
    albummid: String,
    #[serde(default)]
    singer: Vec<QqSinger>,
}
#[derive(Deserialize)]
struct QqSinger {
    #[serde(default)]
    name: String,
}

fn fetch_qq<F>(
    title: &str,
    artist: &str,
    album: &str,
    transport: &dyn Transport,
    accept: &mut F,
) -> FetchOutcome
where
    F: FnMut(&[u8]) -> bool,
{
    let term = url_encode(&format!("{artist} {title}"));
    let url = format!(
        "https://c.y.qq.com/soso/fcgi-bin/client_search_cp?p=1&n=8&w={term}&format=json"
    );
    let req = HttpRequest::get(url, REQUEST_TIMEOUT_MS).header("Referer", "https://y.qq.com/");
    let Ok(resp) = transport.send(&req) else {
        return FetchOutcome::Inconclusive;
    };
    if resp.status < 200 || resp.status >= 300 {
        return FetchOutcome::Inconclusive;
    }
    let Ok(parsed) = serde_json::from_slice::<QqSearchResp>(&resp.body) else {
        return FetchOutcome::Inconclusive;
    };
    let Some(list) = parsed.data.and_then(|d| d.song).map(|s| s.list) else {
        return FetchOutcome::NotFound;
    };
    let mut ranked: Vec<(i32, String)> = Vec::new();
    for song in list {
        if song.albummid.trim().is_empty() {
            continue;
        }
        let singers = song
            .singer
            .iter()
            .map(|s| s.name.as_str())
            .collect::<Vec<_>>()
            .join(" / ");
        if let Some(score) = score_candidate(
            &song.songname,
            &singers,
            &song.albumname,
            title,
            artist,
            album,
            false,
            false,
        ) {
            ranked.push((score, song.albummid));
        }
    }
    ranked.sort_by(|a, b| b.0.cmp(&a.0));
    let mut tried = Vec::new();
    let mut inconclusive = false;
    for (_, albummid) in ranked {
        if tried.contains(&albummid) {
            continue;
        }
        tried.push(albummid.clone());
        let hd_url = format!("https://y.gtimg.cn/music/photo_new/T002R1500x1500M000{albummid}.jpg");
        let fallback_url = format!("https://y.gtimg.cn/music/photo_new/T002R800x800M000{albummid}.jpg");
        let img = match fetch_image(&hd_url, Some("https://y.qq.com/"), transport) {
            Ok(Some(b)) => Some(b),
            Ok(None) => match fetch_image(&fallback_url, Some("https://y.qq.com/"), transport) {
                Ok(b) => b,
                Err(()) => {
                    inconclusive = true;
                    None
                }
            },
            Err(()) => {
                inconclusive = true;
                None
            }
        };
        if let Some(bytes) = img {
            if accept(&bytes) {
                return FetchOutcome::Found("qq", bytes);
            }
            inconclusive = true;
        }
        if tried.len() >= 3 {
            break;
        }
    }
    if inconclusive {
        FetchOutcome::Inconclusive
    } else {
        FetchOutcome::NotFound
    }
}

#[derive(Deserialize)]
struct NetEaseSearchResp {
    result: Option<NetEaseSearchResult>,
}
#[derive(Deserialize)]
struct NetEaseSearchResult {
    #[serde(default)]
    songs: Vec<NetEaseSearchSong>,
}
#[derive(Deserialize)]
struct NetEaseSearchSong {
    id: u64,
    #[serde(default)]
    name: String,
    #[serde(default)]
    artists: Vec<NetEaseArtist>,
    album: Option<NetEaseAlbum>,
}
#[derive(Deserialize)]
struct NetEaseArtist {
    #[serde(default)]
    name: String,
}
#[derive(Deserialize)]
struct NetEaseAlbum {
    #[serde(default)]
    name: String,
    #[serde(rename = "picUrl", default)]
    pic_url: String,
}
#[derive(Deserialize)]
struct NetEaseDetailResp {
    #[serde(default)]
    songs: Vec<NetEaseSearchSong>,
}

fn fetch_netease<F>(
    title: &str,
    artist: &str,
    album: &str,
    transport: &dyn Transport,
    accept: &mut F,
) -> FetchOutcome
where
    F: FnMut(&[u8]) -> bool,
{
    let term = url_encode(&format!("{artist} {title}"));
    let url = format!("https://music.163.com/api/search/get/web?s={term}&type=1&limit=8");
    let req = HttpRequest::get(url, REQUEST_TIMEOUT_MS).header("Referer", "https://music.163.com/");
    let Ok(resp) = transport.send(&req) else {
        return FetchOutcome::Inconclusive;
    };
    if resp.status < 200 || resp.status >= 300 {
        return FetchOutcome::Inconclusive;
    }
    let Ok(parsed) = serde_json::from_slice::<NetEaseSearchResp>(&resp.body) else {
        return FetchOutcome::Inconclusive;
    };
    let Some(songs) = parsed.result.map(|r| r.songs) else {
        return FetchOutcome::NotFound;
    };
    let mut ranked: Vec<(i32, u64)> = Vec::new();
    for song in songs {
        let singers = song
            .artists
            .iter()
            .map(|a| a.name.as_str())
            .collect::<Vec<_>>()
            .join(" / ");
        let cand_album = song.album.as_ref().map_or("", |a| a.name.as_str());
        if let Some(score) = score_candidate(
            &song.name,
            &singers,
            cand_album,
            title,
            artist,
            album,
            false,
            false,
        ) {
            ranked.push((score, song.id));
        }
    }
    ranked.sort_by(|a, b| b.0.cmp(&a.0));
    let mut tried_urls = Vec::new();
    let mut inconclusive = false;
    for (_, song_id) in ranked.into_iter().take(3) {
        let detail_url = format!("https://music.163.com/api/song/detail/?ids=[{song_id}]");
        let detail_req = HttpRequest::get(detail_url, REQUEST_TIMEOUT_MS)
            .header("Referer", "https://music.163.com/");
        let Ok(detail_resp) = transport.send(&detail_req) else {
            inconclusive = true;
            continue;
        };
        if detail_resp.status < 200 || detail_resp.status >= 300 {
            inconclusive = true;
            continue;
        }
        let Ok(detail) = serde_json::from_slice::<NetEaseDetailResp>(&detail_resp.body) else {
            inconclusive = true;
            continue;
        };
        let Some(pic_url) = detail
            .songs
            .first()
            .and_then(|s| s.album.as_ref())
            .map(|a| a.pic_url.trim())
            .filter(|u| !u.is_empty())
        else {
            continue;
        };
        if tried_urls.iter().any(|u: &String| u == pic_url) {
            continue;
        }
        tried_urls.push(pic_url.to_string());
        let hd_url = if pic_url.contains('?') {
            pic_url.to_string()
        } else {
            format!("{pic_url}?param=1600y1600")
        };
        match fetch_image(&hd_url, Some("https://music.163.com/"), transport) {
            Ok(Some(bytes)) => {
                if accept(&bytes) {
                    return FetchOutcome::Found("netease", bytes);
                }
                inconclusive = true;
            }
            Ok(None) => {}
            Err(()) => inconclusive = true,
        }
    }
    if inconclusive {
        FetchOutcome::Inconclusive
    } else {
        FetchOutcome::NotFound
    }
}

#[derive(Deserialize)]
struct ItunesResp {
    #[serde(default)]
    results: Vec<ItunesHit>,
}
#[derive(Deserialize)]
struct ItunesHit {
    #[serde(rename = "trackName", default)]
    track_name: String,
    #[serde(rename = "artistName", default)]
    artist_name: String,
    #[serde(rename = "collectionName", default)]
    collection_name: String,
    #[serde(rename = "artworkUrl100", default)]
    artwork_url_100: String,
}

fn fetch_itunes<F>(
    title: &str,
    artist: &str,
    album: &str,
    country: &str,
    transport: &dyn Transport,
    accept: &mut F,
) -> FetchOutcome
where
    F: FnMut(&[u8]) -> bool,
{
    let term = url_encode(&format!("{artist} {title}"));
    let url = format!(
        "https://itunes.apple.com/search?term={term}&entity=song&limit=15&country={country}"
    );
    let req = HttpRequest::get(url, REQUEST_TIMEOUT_MS);
    let Ok(resp) = transport.send(&req) else {
        return FetchOutcome::Inconclusive;
    };
    if resp.status < 200 || resp.status >= 300 {
        return FetchOutcome::Inconclusive;
    }
    let Ok(parsed) = serde_json::from_slice::<ItunesResp>(&resp.body) else {
        return FetchOutcome::Inconclusive;
    };
    let mut ranked: Vec<(i32, String)> = Vec::new();
    for hit in parsed.results {
        if hit.artwork_url_100.trim().is_empty() {
            continue;
        }
        if let Some(score) = score_candidate(
            &hit.track_name,
            &hit.artist_name,
            &hit.collection_name,
            title,
            artist,
            album,
            true,
            true,
        ) {
            ranked.push((score, hit.artwork_url_100));
        }
    }
    ranked.sort_by(|a, b| b.0.cmp(&a.0));
    let mut tried = Vec::new();
    let mut inconclusive = false;
    for (_, art100) in ranked {
        if tried.contains(&art100) {
            continue;
        }
        tried.push(art100.clone());
        let hd_url = art100.replace("100x100bb", "2000x2000bb");
        let fallback_url = art100.replace("100x100bb", "1000x1000bb");
        let img = match fetch_image(&hd_url, None, transport) {
            Ok(Some(b)) => Some(b),
            Ok(None) => match fetch_image(&fallback_url, None, transport) {
                Ok(b) => b,
                Err(()) => {
                    inconclusive = true;
                    None
                }
            },
            Err(()) => {
                inconclusive = true;
                None
            }
        };
        if let Some(bytes) = img {
            if accept(&bytes) {
                return FetchOutcome::Found("itunes", bytes);
            }
            inconclusive = true;
        }
        if tried.len() >= 3 {
            break;
        }
    }
    if inconclusive {
        FetchOutcome::Inconclusive
    } else {
        FetchOutcome::NotFound
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::HttpResponse;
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
        assert!(score_candidate(
            "晴天 (原唱 周杰伦)",
            "某翻唱歌手",
            "翻唱合集",
            "晴天",
            "周杰伦",
            "叶惠美",
            false,
            false
        )
        .is_none());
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
        assert!(distinct.is_none(), "distinct LP should still be rejected: {distinct:?}");
    }

    #[test]
    fn strict_album_and_single_isolation_covers_hell_and_editions() {
        // Empty candidate album must not bypass album check.
        assert!(score_candidate("HELL", "G.E.M. 邓紫棋", "", "HELL", "G.E.M.", "REVELATION", false, false).is_none());
        // Spanish LP Revelación must never match REVELATION or HELL - Single.
        assert!(score_candidate("Hell", "G.E.M.", "Revelación", "HELL", "G.E.M.", "REVELATION", true, true).is_none());
        assert!(score_candidate("HELL", "G.E.M.", "REVELATION", "HELL", "G.E.M.", "HELL - Single", true, true).is_none());
        // Cross-script artist on iTunes tw (`鄧紫棋` vs `G.E.M.`) passes when title + album match exactly.
        assert!(score_candidate("HELL", "鄧紫棋", "HELL - Single", "HELL", "G.E.M.", "HELL - Single", true, true).is_some());
        // Studio LP must not match a same-named `- Single` on iTunes when album != title.
        assert!(score_candidate("34+35", "Ariana Grande", "Positions - Single", "34+35", "Ariana Grande", "Positions", true, true).is_none());
        // Short album or unmatched edition suffix (`18` vs `18 Plus`, `RED` vs `Red (Taylor's Version)`) rejected.
        assert!(score_candidate("A.I.N.Y.", "G.E.M.", "18 Plus", "A.I.N.Y.", "G.E.M.", "18", false, false).is_none());
        assert!(score_candidate("Red", "Taylor Swift", "Red (Taylor's Version)", "Red", "Taylor Swift", "Red", true, true).is_none());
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
        let res = resolver.resolve_with_validator(&input, 1_000, &transport, |b| b == good_jpg.as_slice());
        assert!(res.ok);
        assert_eq!(res.source, Some("itunes"));
        assert_eq!(res.bytes.as_deref(), Some(good_jpg.as_slice()));

        let _ = fs::remove_dir_all(&dir);
    }
}
