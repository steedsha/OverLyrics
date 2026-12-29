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

fn amlldb_row_titles(row: &Value) -> Vec<String> {
    let mut titles: Vec<String> = row
        .get("titles")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();
    let primary = text(row, "title");
    if !primary.is_empty() && !titles.iter().any(|t| t == &primary) {
        titles.insert(0, primary);
    }
    titles
}

fn amlldb_row_title_related(query: &str, row: &Value) -> bool {
    let primary = text(row, "title");
    if amlldb_title_related(query, &primary) {
        return true;
    }
    amlldb_row_titles(row)
        .iter()
        .any(|alt| amlldb_title_related(query, alt))
}

fn amlldb_row_has_am_id(row: &Value, am_id: &str) -> bool {
    let want = am_id.trim();
    if want.is_empty() {
        return false;
    }
    row.get("amIds")
        .and_then(Value::as_array)
        .is_some_and(|ids| {
            ids.iter().any(|v| match v {
                Value::String(s) => s.trim() == want,
                Value::Number(n) => n.to_string() == want,
                _ => false,
            })
        })
}

fn map_amlldb_row(row: &Value) -> Candidate {
    let titles = amlldb_row_titles(row);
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
            "titles": titles,
            "amIds": row.get("amIds").cloned().unwrap_or(Value::Null),
            "ncmIds": row.get("ncmIds").cloned().unwrap_or(Value::Null),
            "qqIds": row.get("qqIds").cloned().unwrap_or(Value::Null),
        })),
        ..Default::default()
    }
}

/// Direct AMLLDB lookup by Apple Music catalog song ID (used by cross-language AMP rescue).
pub(crate) fn search_by_am_id(
    transport: &dyn Transport,
    am_id: &str,
) -> Result<Vec<Candidate>, ProviderError> {
    let id = am_id.trim();
    if id.is_empty() {
        return Ok(Vec::new());
    }
    let reply = net::post_json(
        transport,
        "https://api.amllhub.bikonoo.com/api/v1/search-lyrics",
        &json!({ "query": id, "type": "all" }).to_string(),
        &[("Content-Type", "application/json")],
        4000,
    )?;
    let Some(rows) = reply.as_array() else {
        return Ok(Vec::new());
    };
    Ok(rows
        .iter()
        .filter(|row| !text(row, "file").is_empty())
        .filter(|row| amlldb_row_has_am_id(row, id))
        .map(map_amlldb_row)
        .collect())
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
            .filter(|row| amlldb_row_title_related(&query, row))
            .map(map_amlldb_row)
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::identity::identity_gate;
    use crate::matching::compare_track;
    use crate::net::{HttpRequest, HttpResponse};

    struct StaticTransport(String);
    impl Transport for StaticTransport {
        fn send(&self, _request: &HttpRequest) -> Result<HttpResponse, HttpError> {
            Ok(HttpResponse {
                status: 200,
                content_type: "application/json".into(),
                body: self.0.as_bytes().to_vec(),
            })
        }
    }

    #[test]
    fn multilingual_titles_pass_filter_identity_gate_and_scoring() {
        let rows = json!([
            {
                "file": "jay_love_confession.ttml",
                "title": "告白气球",
                "titles": ["告白气球", "Love Confession", "告白氣球"],
                "artist": "周杰伦",
                "artists": ["周杰伦", "Jay Chou"],
                "album": ["周杰伦的床边故事"],
                "amIds": ["1721456393"]
            },
            {
                "file": "unrelated.ttml",
                "title": "晴天",
                "titles": ["晴天", "Sunny Day"],
                "artist": "周杰伦",
                "artists": ["周杰伦", "Jay Chou"]
            }
        ]);
        let transport = StaticTransport(rows.to_string());
        let track = Track {
            title: "Love Confession".into(),
            artist: Some("Jay Chou".into()),
            duration_ms: Some(215_000.0),
            ..Default::default()
        };
        let cands = AmlldbSource::new()
            .search(&transport, &track, &SearchOptions::default())
            .unwrap();
        assert_eq!(cands.len(), 1);
        assert_eq!(cands[0].title, "告白气球");
        assert!(identity_gate(&cands[0], &track));
        let score = compare_track(&track, &cands[0]);
        assert!(score.percent >= 90.0, "expected >=90%, got {}", score.percent);

        let by_id = search_by_am_id(&transport, "1721456393").unwrap();
        assert_eq!(by_id.len(), 1);
        assert_eq!(by_id[0].id, "jay_love_confession.ttml");
        assert!(search_by_am_id(&transport, "9999999").unwrap().is_empty());
    }
}
