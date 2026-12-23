//! Provider fetchers for HD static covers (QQ Music, NetEase Cloud Music, iTunes Search).

use serde::Deserialize;

use super::is_valid_image;
use super::score::score_candidate;
use crate::net::{HttpRequest, Transport};

const REQUEST_TIMEOUT_MS: u64 = 6_000;
const IMAGE_TIMEOUT_MS: u64 = 8_000;

pub(super) enum FetchOutcome {
    Found(&'static str, Vec<u8>),
    NotFound,
    Inconclusive,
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

fn fetch_image(
    url: &str,
    referer: Option<&str>,
    transport: &dyn Transport,
) -> Result<Option<Vec<u8>>, ()> {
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

fn fetch_image_pair(
    hd_url: &str,
    fallback_url: &str,
    referer: Option<&str>,
    transport: &dyn Transport,
    inconclusive: &mut bool,
) -> Option<Vec<u8>> {
    match fetch_image(hd_url, referer, transport) {
        Ok(Some(b)) => Some(b),
        Ok(None) => match fetch_image(fallback_url, referer, transport) {
            Ok(b) => b,
            Err(()) => {
                *inconclusive = true;
                None
            }
        },
        Err(()) => {
            *inconclusive = true;
            None
        }
    }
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

pub(super) fn fetch_qq<F>(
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
        let fallback_url =
            format!("https://y.gtimg.cn/music/photo_new/T002R800x800M000{albummid}.jpg");
        if let Some(bytes) = fetch_image_pair(
            &hd_url,
            &fallback_url,
            Some("https://y.qq.com/"),
            transport,
            &mut inconclusive,
        ) {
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

pub(super) fn fetch_netease<F>(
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

pub(super) fn fetch_itunes<F>(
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
        if let Some(bytes) =
            fetch_image_pair(&hd_url, &fallback_url, None, transport, &mut inconclusive)
        {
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
