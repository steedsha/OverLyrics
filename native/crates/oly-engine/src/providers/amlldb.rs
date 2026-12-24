use super::*;

// ----------------------------------------------------------------- AMLLDB --

/// AMLL community library: hand-made word-level TTML, the only source with
/// duet agents and harmony blocks. Search matches a title substring, so the
/// query carries the title alone and a local word-level filter removes noise.
pub struct AmlldbSource;

impl AmlldbSource {
    pub fn new() -> Self {
        Self
    }
}

impl Default for AmlldbSource {
    fn default() -> Self {
        Self::new()
    }
}

impl LyricsSource for AmlldbSource {
    fn id(&self) -> &'static str {
        "amlldb"
    }

    fn name(&self) -> &'static str {
        "AMLL 歌词库"
    }

    fn supports(&self) -> Supports {
        Supports {
            word: true,
            trans: true,
            roma: false,
        }
    }

    fn search_budget_ms(&self) -> u64 {
        9000
    }

    fn probe_budget_ms(&self) -> u64 {
        18_000
    }

    fn search(
        &self,
        transport: &dyn Transport,
        track: &Track,
        _opts: &SearchOptions,
    ) -> Result<Vec<Candidate>, ProviderError> {
        let query = track.title.trim().to_string();
        if query.is_empty() {
            return Ok(Vec::new());
        }
        let reply = net::post_json(
            transport,
            "https://api.amllhub.bikonoo.com/api/v1/search-lyrics",
            &json!({ "query": query, "type": "all" }).to_string(),
            &[("Content-Type", "application/json")],
            8000,
        )?;
        let Some(rows) = reply.as_array() else {
            log::warn!("amlldb search returned unexpected non-array JSON");
            return Ok(Vec::new());
        };
        Ok(rows
            .iter()
            .filter(|row| !text(row, "file").is_empty())
            .filter(|row| amlldb_title_related(&query, &text(row, "title")))
            .map(|row| {
                let artists = row
                    .get("artists")
                    .and_then(Value::as_array)
                    .map(|artists| {
                        artists
                            .iter()
                            .filter_map(Value::as_str)
                            .map(str::to_string)
                            .collect::<Vec<_>>()
                    })
                    .filter(|artists: &Vec<String>| !artists.is_empty())
                    .unwrap_or_else(|| {
                        text(row, "artist")
                            .split('/')
                            .map(|part| part.trim().to_string())
                            .filter(|part| !part.is_empty())
                            .collect()
                    });
                let album = row
                    .get("album")
                    .and_then(Value::as_array)
                    .and_then(|albums| albums.first())
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let file = text(row, "file");
                Candidate {
                    source: "amlldb".to_string(),
                    id: file.clone(),
                    title: text(row, "title"),
                    artists: Some(artists),
                    album: Some(album),
                    duration_ms: Some(0.0),
                    extra: Some(json!({
                        "file": file,
                        "amIds": row.get("amIds").cloned().unwrap_or(Value::Null),
                        "ncmIds": row.get("ncmIds").cloned().unwrap_or(Value::Null),
                        "qqIds": row.get("qqIds").cloned().unwrap_or(Value::Null),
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
        let file = {
            let file = extra_text(candidate, "file");
            if file.is_empty() {
                candidate.id.clone()
            } else {
                file
            }
        };
        if file.is_empty() {
            return Err(ProviderError::Message(
                "AMLL 歌词库候选缺少文件名".to_string(),
            ));
        }
        let encoded = net::encode_component(&file);
        let mirrors: [(String, u64); 3] = [
            (
                format!("https://raw.githubusercontent.com/amll-dev/amll-ttml-db/main/raw-lyrics/{encoded}"),
                5_000,
            ),
            (
                format!("https://testingcf.jsdelivr.net/gh/amll-dev/amll-ttml-db@main/raw-lyrics/{encoded}"),
                7_000,
            ),
            (
                format!("https://amlldb.bikonoo.com/raw-lyrics/{encoded}"),
                6_000,
            ),
        ];
        let mut raw = None;
        let mut last_err = None;
        for (url, timeout_ms) in &mirrors {
            match net::get_text(transport, url, &[], *timeout_ms) {
                Ok(text) => {
                    raw = Some(text);
                    break;
                }
                Err(err) => {
                    last_err = Some(ProviderError::from(err));
                }
            }
        }
        let raw = match raw {
            Some(text) => text,
            None => {
                return Err(last_err
                    .unwrap_or_else(|| ProviderError::Message("AMLL 歌词下载失败".to_string())))
            }
        };
        if !AMLL_TTML_GATE_RE.is_match(&raw) {
            // The probe classifies "格式错误" as definitively unusable; wording
            // matters, so keep it.
            return Err(ProviderError::Message(
                "AMLL 歌词库返回的内容格式错误（不是 TTML 歌词）".to_string(),
            ));
        }
        Ok(ProviderResult {
            raw,
            format: "ttml".to_string(),
            translation_list: None,
            romanization_list: None,
            translation_lrc: None,
            roma_lrc: None,
            reference: "https://amlldb.bikonoo.com/".to_string(),
        })
    }
}
