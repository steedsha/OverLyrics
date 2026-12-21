use super::*;

// ---------------------------------------------------------------- NetEase --

/// NetEase: line-level LRC plus an official `tlyric` translation.
pub struct NeteaseSource;

impl NeteaseSource {
    pub fn new() -> Self {
        Self
    }
}

impl Default for NeteaseSource {
    fn default() -> Self {
        Self::new()
    }
}

impl LyricsSource for NeteaseSource {
    fn id(&self) -> &'static str {
        "netease"
    }

    fn name(&self) -> &'static str {
        "网易云音乐"
    }

    fn supports(&self) -> Supports {
        Supports {
            word: false,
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
        let url = format!(
            "http://music.163.com/api/search/get/web?csrf_token=&s={}&type=1&offset=0&total=true&limit=12",
            net::encode_component(&keyword(track))
        );
        let reply = net::get_json(
            transport,
            &url,
            &[("Referer", "https://music.163.com/")],
            10_000,
        )?;
        let songs = reply
            .pointer("/result/songs")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        Ok(songs
            .iter()
            .filter(|row| row.get("id").is_some())
            .map(|row| Candidate {
                source: "netease".to_string(),
                id: row
                    .get("id")
                    .map(|id| id.to_string().trim_matches('"').to_string())
                    .unwrap_or_default(),
                title: text(row, "name"),
                artists: Some(
                    row.get("artists")
                        .and_then(Value::as_array)
                        .map(|artists| artists.iter().map(|a| text(a, "name")).collect())
                        .unwrap_or_default(),
                ),
                album: row
                    .get("album")
                    .map(|album| text(album, "name"))
                    .unwrap_or_default()
                    .into(),
                duration_ms: Some(number(row, "duration")),
                extra: Some(json!({})),
                ..Default::default()
            })
            .collect())
    }

    fn lyrics(
        &self,
        transport: &dyn Transport,
        candidate: &Candidate,
    ) -> Result<ProviderResult, ProviderError> {
        let url = format!(
            "https://music.163.com/api/song/lyric?id={}&lv=-1&kv=-1&tv=-1&rv=-1",
            candidate.id
        );
        let reply = net::get_json(
            transport,
            &url,
            &[("Referer", "https://music.163.com/")],
            12_000,
        )?;
        let lrc = reply
            .pointer("/lrc/lyric")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if !NETEASE_TIMING_RE.is_match(lrc) {
            return Err(ProviderError::Message(
                "网易云音乐未提供此曲目的歌词".to_string(),
            ));
        }
        let translation_lrc = reply
            .pointer("/tlyric/lyric")
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_string);
        let roma_lrc = reply
            .pointer("/romalrc/lyric")
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .map(str::to_string);
        Ok(ProviderResult {
            raw: lrc.to_string(),
            format: "lrc".to_string(),
            translation_list: None,
            romanization_list: None,
            translation_lrc,
            roma_lrc,
            reference: format!("https://music.163.com/song?id={}", candidate.id),
        })
    }
}
