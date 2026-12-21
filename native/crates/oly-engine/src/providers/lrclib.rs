use super::*;

// ----------------------------------------------------------------- LRCLIB --

/// LRCLIB: open, free, no key. Line-level only, so it sorts below every
/// word-level source; it exists to cover catalogues the Chinese services miss.
pub struct LrclibSource;

impl LrclibSource {
    pub fn new() -> Self {
        Self
    }

    fn search_once(
        &self,
        transport: &dyn Transport,
        track: &Track,
        opts: &SearchOptions,
    ) -> Result<Vec<Candidate>, ProviderError> {
        let url = format!(
            "https://lrclib.net/api/search?q={}",
            net::encode_component(&keyword(track))
        );
        let reply = net::get_json(transport, &url, &[], 14_000)?;
        let rows = reply.as_array().cloned().unwrap_or_default();
        let entries: Vec<LrclibEntry> = rows
            .iter()
            .map(|row| LrclibEntry {
                id: row.get("id").and_then(Value::as_i64).unwrap_or(0),
                track_name: text(row, "trackName"),
                artist_name: text(row, "artistName"),
                album_name: text(row, "albumName"),
                duration_sec: number(row, "duration"),
                synced_lyrics: row
                    .get("syncedLyrics")
                    .and_then(Value::as_str)
                    .map(str::to_string),
                plain_lyrics: row
                    .get("plainLyrics")
                    .and_then(Value::as_str)
                    .map(str::to_string),
            })
            .collect();
        Ok(lrclib_map_entries(&entries, opts.keep_plain))
    }
}

impl Default for LrclibSource {
    fn default() -> Self {
        Self::new()
    }
}

impl LyricsSource for LrclibSource {
    fn id(&self) -> &'static str {
        "lrclib"
    }

    fn name(&self) -> &'static str {
        "LRCLIB"
    }

    fn supports(&self) -> Supports {
        Supports {
            word: false,
            trans: false,
            roma: false,
        }
    }

    /// The host lives outside China; a cold TLS handshake is ~2s, so the default
    /// 2.5s budget cut it off and the source looked permanently empty.
    fn search_budget_ms(&self) -> u64 {
        15_000
    }

    fn search(
        &self,
        transport: &dyn Transport,
        track: &Track,
        opts: &SearchOptions,
    ) -> Result<Vec<Candidate>, ProviderError> {
        match self.search_once(transport, track, opts) {
            Err(ProviderError::Http(err)) if err.is_server_error() => {
                // Free public service, intermittently overloaded: one retry.
                std::thread::sleep(std::time::Duration::from_secs(2));
                self.search_once(transport, track, opts)
            }
            other => other,
        }
    }

    fn lyrics(
        &self,
        _transport: &dyn Transport,
        candidate: &Candidate,
    ) -> Result<ProviderResult, ProviderError> {
        let lrc = candidate
            .extra
            .as_ref()
            .and_then(|extra| extra.get("syncedLyrics"))
            .and_then(Value::as_str)
            .filter(|text| !text.is_empty())
            .ok_or_else(|| {
                ProviderError::Message("LRCLIB 该候选未提供同步歌词".to_string())
            })?;
        Ok(ProviderResult {
            raw: lrc.to_string(),
            format: "lrc".to_string(),
            translation_list: None,
            romanization_list: None,
            translation_lrc: None,
            roma_lrc: None,
            reference: "https://lrclib.net".to_string(),
        })
    }
}
