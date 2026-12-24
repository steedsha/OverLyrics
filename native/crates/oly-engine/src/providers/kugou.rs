use super::*;

// ------------------------------------------------------------------ Kugou --

/// Kugou: no login, word-level KRC plus its own Chinese translation.
pub struct KugouSource;

impl KugouSource {
    pub fn new() -> Self {
        Self
    }

    fn search_rows(&self, transport: &dyn Transport, kw: &str) -> Result<Vec<Value>, ProviderError> {
        let url = format!(
            "http://mobilecdn.kugou.com/api/v3/search/song?format=json&keyword={}&page=1&pagesize=12&showtype=1",
            net::encode_component(kw)
        );
        let reply = net::get_json(transport, &url, &[], 10_000)?;
        Ok(reply
            .pointer("/data/info")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default())
    }
}

fn strip_explicit_words(s: &str) -> String {
    s.split_whitespace()
        .filter(|w| {
            let low = w.to_lowercase();
            let trimmed = low
                .trim_matches(|c: char| !c.is_alphanumeric() && c != '*' && c != '\'');
            let stripped = trimmed
                .strip_suffix("'s")
                .unwrap_or(trimmed)
                .trim_matches('\'');
            let is_explicit = matches!(
                stripped,
                "fuck"
                    | "fucked"
                    | "fucking"
                    | "fuckin"
                    | "fucker"
                    | "fuckers"
                    | "fucks"
                    | "motherfucker"
                    | "motherfucking"
                    | "motherfuckin"
                    | "shit"
                    | "shitty"
                    | "shits"
                    | "bitch"
                    | "bitches"
                    | "bitchy"
                    | "ass"
                    | "asshole"
                    | "assholes"
                    | "damn"
                    | "dick"
                    | "dicks"
                    | "pussy"
                    | "cunt"
                    | "cunts"
                    | "slut"
                    | "sluts"
                    | "whore"
                    | "whores"
                    | "nigga"
                    | "niggas"
                    | "nigger"
                    | "niggers"
                    | "cock"
                    | "hoe"
                    | "hoes"
            );
            !is_explicit && !trimmed.contains('*')
        })
        .collect::<Vec<_>>()
        .join(" ")
}

impl Default for KugouSource {
    fn default() -> Self {
        Self::new()
    }
}

impl LyricsSource for KugouSource {
    fn id(&self) -> &'static str {
        "kugou"
    }

    fn name(&self) -> &'static str {
        "酷狗音乐"
    }

    fn supports(&self) -> Supports {
        Supports {
            word: true,
            trans: true,
            roma: true,
        }
    }

    fn search(
        &self,
        transport: &dyn Transport,
        track: &Track,
        _opts: &SearchOptions,
    ) -> Result<Vec<Candidate>, ProviderError> {
        let orig_kw = keyword(track);
        let mut info = self.search_rows(transport, &orig_kw)?;
        // Kugou both hard-drops (`info.is_empty()`) and soft-censors explicit queries
        // (returning non-empty 30s snippets or unrelated rows while hiding the real
        // full-length `*`-masked track). When the title contains explicit/`*` words,
        // merge a stripped-query pass deduplicated by `hash`.
        let cleaned = strip_explicit_words(&track.title);
        let artist = track.artist.clone().unwrap_or_default();
        let fallback_kw = [cleaned.as_str(), artist.as_str()]
            .into_iter()
            .filter(|p| !p.trim().is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        if !fallback_kw.is_empty() && fallback_kw != orig_kw {
            if let Ok(extra) = self.search_rows(transport, &fallback_kw) {
                let mut seen: std::collections::HashSet<String> = info
                    .iter()
                    .map(|row| text(row, "hash"))
                    .filter(|h| !h.is_empty())
                    .collect();
                for row in extra {
                    let h = text(&row, "hash");
                    if !h.is_empty() && seen.insert(h) {
                        info.push(row);
                    }
                }
            }
        }
        Ok(info
            .iter()
            .filter(|row| !text(row, "hash").is_empty())
            .map(|row| {
                let hash = text(row, "hash");
                let duration = number(row, "duration");
                Candidate {
                    source: "kugou".to_string(),
                    id: hash.clone(),
                    title: text(row, "songname"),
                    artists: Some(split_artists(&text(row, "singername"))),
                    album: Some(text(row, "album_name")),
                    duration_ms: Some(duration * 1000.0),
                    extra: Some(json!({
                        "hash": hash,
                        "duration": duration,
                        "albumId": text(row, "album_id"),
                    })),
                    ..Default::default()
                }
            })
            .collect())
    }

    fn lyrics(
        &self,
        transport: &dyn Transport,
        candidate: &Candidate,
    ) -> Result<ProviderResult, ProviderError> {
        let first_artist = candidate
            .artists
            .as_ref()
            .and_then(|list| list.first())
            .cloned()
            .unwrap_or_default();
        let query = [candidate.title.as_str(), first_artist.as_str()]
            .into_iter()
            .filter(|part| !part.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        let duration = extra_number(candidate, "duration");
        let hash = extra_text(candidate, "hash");
        let search_url = format!(
            "https://lyrics.kugou.com/search?ver=1&man=yes&client=pc&keyword={}&duration={}&hash={}",
            net::encode_component(&query),
            js_number(duration),
            net::encode_component(&hash)
        );
        let reply = net::get_json(transport, &search_url, &[], 12_000)?;
        let mut list = reply
            .get("candidates")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if list.is_empty() && !hash.is_empty() {
            let cleaned = strip_explicit_words(&candidate.title);
            let fb_query = [cleaned.as_str(), first_artist.as_str()]
                .into_iter()
                .filter(|p| !p.trim().is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            let fb_kw = if fb_query != query {
                fb_query.as_str()
            } else {
                ""
            };
            let fb_url = format!(
                "https://lyrics.kugou.com/search?ver=1&man=yes&client=pc&keyword={}&duration={}&hash={}",
                net::encode_component(fb_kw),
                js_number(duration),
                net::encode_component(&hash)
            );
            if let Ok(fb_reply) = net::get_json(transport, &fb_url, &[], 12_000) {
                list = fb_reply
                    .get("candidates")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
            }
        }
        if list.is_empty() {
            return Err(ProviderError::Message(
                "酷狗音乐未提供此曲目的歌词".to_string(),
            ));
        }
        // Prefer the candidate whose song name matches; fall back to the first.
        let pick = list
            .iter()
            .find(|row| {
                let song = text(row, "song");
                !song.is_empty() && song.to_lowercase() == candidate.title.to_lowercase()
            })
            .unwrap_or(&list[0]);
        let download_url = format!(
            "https://lyrics.kugou.com/download?ver=1&client=pc&id={}&accesskey={}&fmt=krc&charset=utf8",
            text(pick, "id"),
            net::encode_component(&text(pick, "accesskey"))
        );
        let download = net::get_json(transport, &download_url, &[], 12_000)?;
        let content = text(&download, "content");
        if content.is_empty() {
            return Err(ProviderError::Message(
                "酷狗音乐歌词下载失败".to_string(),
            ));
        }
        let raw = decrypt_krc(&content)
            .ok_or_else(|| ProviderError::Message("酷狗音乐歌词解密失败".to_string()))?;
        let translation_list = krc_translations(&raw);
        let romanization_list = krc_romanizations(&raw);
        Ok(ProviderResult {
            format: "krc".to_string(),
            translation_list,
            romanization_list,
            reference: format!("https://www.kugou.com/song/#hash={hash}"),
            raw,
            translation_lrc: None,
            roma_lrc: None,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::net::{HttpRequest, HttpResponse};
    use std::sync::Mutex;

    #[test]
    fn strip_explicit_words_handles_inflections_and_spares_normal_words() {
        assert_eq!(
            strip_explicit_words("Fucked My Way Up to the Top"),
            "My Way Up to the Top"
        );
        assert_eq!(strip_explicit_words("Fuckin' Problems"), "Problems");
        assert_eq!(strip_explicit_words("F*ckin' Problems"), "Problems");
        assert_eq!(strip_explicit_words("Bitch Better Have My Money"), "Better Have My Money");
        assert_eq!(strip_explicit_words("Bitch"), "");
        assert_eq!(strip_explicit_words("Dick's Picks"), "Picks");
        assert_eq!(
            strip_explicit_words("Classic Cocktail in Essex"),
            "Classic Cocktail in Essex"
        );
        assert_eq!(strip_explicit_words("Ho Hey"), "Ho Hey");
        assert_eq!(strip_explicit_words("Highway to Hell"), "Highway to Hell");
    }

    struct RecordingTransport {
        urls: Mutex<Vec<String>>,
    }

    impl Transport for RecordingTransport {
        fn send(&self, req: &HttpRequest) -> Result<HttpResponse, HttpError> {
            self.urls.lock().unwrap().push(req.url.clone());
            let body = if req.url.contains("keyword=Fucked%20My%20Way") {
                json!({
                    "data": {
                        "info": [{
                            "hash": "snippet30",
                            "songname": "Fucked My Way Up To the Top",
                            "singername": "Lana Del Rey",
                            "duration": 30,
                            "album_name": "",
                            "album_id": ""
                        }]
                    }
                })
            } else if req.url.contains("keyword=My%20Way%20Up%20to%20the%20Top%20Lana%20Del%20Rey") {
                json!({
                    "data": {
                        "info": [
                            {
                                "hash": "snippet30",
                                "songname": "Fucked My Way Up To the Top",
                                "singername": "Lana Del Rey",
                                "duration": 30,
                                "album_name": "",
                                "album_id": ""
                            },
                            {
                                "hash": "full212",
                                "songname": "****ed My Way Up To The Top (Explicit)",
                                "singername": "Lana Del Rey",
                                "duration": 212,
                                "album_name": "Ultraviolence (Deluxe) [Explicit]",
                                "album_id": "1"
                            }
                        ]
                    }
                })
            } else {
                json!({
                    "data": {
                        "info": [{
                            "hash": "normal1",
                            "songname": "Yellow",
                            "singername": "Coldplay",
                            "duration": 266,
                            "album_name": "Parachutes",
                            "album_id": "2"
                        }]
                    }
                })
            };
            Ok(HttpResponse {
                status: 200,
                content_type: "application/json".into(),
                body: body.to_string().into_bytes(),
            })
        }
    }

    #[test]
    fn search_merges_stripped_fallback_even_when_primary_is_non_empty() {
        let src = KugouSource::new();
        let tr = RecordingTransport {
            urls: Mutex::new(Vec::new()),
        };
        let rows = src
            .search(
                &tr,
                &Track {
                    title: "Fucked My Way Up to the Top".into(),
                    artist: Some("Lana Del Rey".into()),
                    duration_ms: Some(212_000.0),
                    ..Default::default()
                },
                &SearchOptions::default(),
            )
            .unwrap();
        assert_eq!(rows.len(), 2);
        assert!(rows.iter().any(|r| r.id == "snippet30"));
        assert!(rows.iter().any(|r| r.id == "full212"));
        assert_eq!(tr.urls.lock().unwrap().len(), 2);

        let tr_normal = RecordingTransport {
            urls: Mutex::new(Vec::new()),
        };
        let normal = src
            .search(
                &tr_normal,
                &Track {
                    title: "Yellow".into(),
                    artist: Some("Coldplay".into()),
                    duration_ms: Some(266_000.0),
                    ..Default::default()
                },
                &SearchOptions::default(),
            )
            .unwrap();
        assert_eq!(normal.len(), 1);
        assert_eq!(tr_normal.urls.lock().unwrap().len(), 1);
    }
}
