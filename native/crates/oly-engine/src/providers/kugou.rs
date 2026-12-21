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
            let clean = low.trim_matches(|c: char| !c.is_alphanumeric() && c != '*');
            !matches!(
                clean,
                "fuck" | "fucked" | "fucking" | "shit" | "bitch" | "ass" | "asshole" | "damn"
            ) && !clean.contains('*')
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
        let mut info = self.search_rows(transport, &keyword(track))?;
        // Kugou occasionally censors or drops hits when explicit words appear in the query.
        if info.is_empty() {
            let cleaned = strip_explicit_words(&track.title);
            let artist = track.artist.clone().unwrap_or_default();
            let fallback_kw = [cleaned.as_str(), artist.as_str()]
                .into_iter()
                .filter(|p| !p.trim().is_empty())
                .collect::<Vec<_>>()
                .join(" ");
            if !fallback_kw.is_empty() && fallback_kw != keyword(track) {
                info = self.search_rows(transport, &fallback_kw)?;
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
            let fb_url = format!(
                "https://lyrics.kugou.com/search?ver=1&man=yes&client=pc&keyword={}&duration={}&hash={}",
                net::encode_component(&fb_query),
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
