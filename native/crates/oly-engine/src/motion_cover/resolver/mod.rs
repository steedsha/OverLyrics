use super::*;

mod amp;

#[cfg(test)]
pub(super) use amp::{
    StorefrontQuery, amp_storefront_plan, collect_amp_album_candidates,
    collect_amp_song_candidates,
};

pub(super) type ArtworkValidator<'a> =
    Option<&'a mut dyn FnMut(&[u8], ArtworkMatchStrength) -> bool>;

pub(super) struct MemoryMemo<T> {
    order: VecDeque<String>,
    entries: HashMap<String, (T, f64)>,
}

impl<T: Clone> MemoryMemo<T> {
    fn new() -> Self {
        Self {
            order: VecDeque::new(),
            entries: HashMap::new(),
        }
    }

    fn get(&mut self, key: &str, now_ms: f64) -> Option<T> {
        let expires = self.entries.get(key).map(|(_, exp)| *exp)?;
        if now_ms >= expires {
            self.delete(key);
            return None;
        }
        self.touch_order(key);
        self.entries.get(key).map(|(v, _)| v.clone())
    }

    fn set(&mut self, key: String, value: T, expires_at_ms: f64) {
        self.delete(&key);
        self.order.push_back(key.clone());
        self.entries.insert(key, (value, expires_at_ms));
        while self.entries.len() > MEMO_LIMIT {
            if let Some(oldest) = self.order.pop_front() {
                self.entries.remove(&oldest);
            } else {
                break;
            }
        }
    }

    fn delete(&mut self, key: &str) {
        self.entries.remove(key);
        self.order.retain(|k| k != key);
    }

    fn clear(&mut self) {
        self.order.clear();
        self.entries.clear();
    }

    fn prune_expired(&mut self, now_ms: f64) {
        self.entries.retain(|_, (_, exp)| *exp > now_ms);
        self.order.retain(|k| self.entries.contains_key(k));
        if self.entries.is_empty() && self.entries.capacity() > 16 {
            self.entries = HashMap::new();
            self.order = VecDeque::new();
        }
    }

    fn touch_order(&mut self, key: &str) {
        self.order.retain(|k| k != key);
        self.order.push_back(key.to_string());
    }
}

#[derive(Clone, Debug)]
pub(super) struct AlbumMemo {
    collection_id: String,
    file: PathBuf,
    match_info: MotionMatch,
    verified_cross_script: bool,
}

#[derive(Deserialize)]
pub(super) struct SearchResponse {
    #[serde(default)]
    results: Vec<SearchHit>,
}

#[derive(Clone, Deserialize)]
pub(super) struct SearchHit {
    #[serde(rename = "collectionId")]
    collection_id: Option<serde_json::Value>,
    #[serde(rename = "trackName")]
    track_name: Option<String>,
    #[serde(rename = "artistName")]
    artist_name: Option<String>,
    #[serde(rename = "collectionName")]
    collection_name: Option<String>,
}

pub(super) fn collection_id_string(val: Option<&serde_json::Value>) -> Option<String> {
    match val? {
        serde_json::Value::Number(n) => Some(n.to_string()),
        serde_json::Value::String(s) if !s.trim().is_empty() => Some(s.trim().to_string()),
        _ => None,
    }
}

pub(super) fn now_unix_ms() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64() * 1000.0)
        .unwrap_or(0.0)
}

pub struct MotionCoverResolver<S> {
    dir: PathBuf,
    store: S,
    cache_epoch: u64,
    url_memo: MemoryMemo<Option<String>>,
    album_hit: MemoryMemo<AlbumMemo>,
    album_miss: MemoryMemo<bool>,
}

impl<S: MotionStore> MotionCoverResolver<S> {
    pub fn new(dir: PathBuf, store: S) -> Self {
        if let Err(error) = store.ensure_dir(&dir) {
            log::warn!("motion: 建缓存目录失败 {error}");
        }
        Self {
            dir,
            store,
            cache_epoch: 0,
            url_memo: MemoryMemo::new(),
            album_hit: MemoryMemo::new(),
            album_miss: MemoryMemo::new(),
        }
    }

    pub fn dir(&self) -> &Path {
        &self.dir
    }

    pub fn cache_epoch(&self) -> u64 {
        self.cache_epoch
    }

    pub fn cache_file(&self, collection_id: &str) -> PathBuf {
        self.cache_file_for_quality(collection_id, MotionQuality::HighH264)
    }

    pub fn cache_file_for_quality(&self, collection_id: &str, quality: MotionQuality) -> PathBuf {
        self.dir
            .join(format!("{collection_id}_{}.mp4", quality.tag()))
    }

    pub fn stats(&self) -> CacheStats {
        let files = self.store.list_mp4(&self.dir);
        CacheStats {
            count: files.len(),
            bytes: files.iter().map(|f| f.size).sum(),
        }
    }

    pub fn clear_cache(&mut self) -> CacheStats {
        self.cache_epoch = self.cache_epoch.saturating_add(1);
        self.url_memo.clear();
        self.album_hit.clear();
        self.album_miss.clear();
        self.store.clear_dir(&self.dir)
    }

    pub fn prune_expired(&mut self) {
        let now = now_unix_ms();
        self.url_memo.prune_expired(now);
        self.album_hit.prune_expired(now);
        self.album_miss.prune_expired(now);
    }

    pub fn prune(&self, max_cache_mb: u64) {
        let cap = max_cache_mb.max(50) * 1024 * 1024;
        let mut files = self.store.list_mp4(&self.dir);
        let mut total: u64 = files.iter().map(|f| f.size).sum();
        if total <= cap {
            return;
        }
        files.sort_by_key(|f| f.modified_ms);
        let mut removed = 0usize;
        for file in files {
            if total <= cap {
                break;
            }
            if self.store.remove(&file.path).is_ok() {
                total = total.saturating_sub(file.size);
                removed += 1;
            }
        }
        if removed > 0 {
            log::info!(
                "motion: LRU 清理 {removed} 个（现 {:.0}MB）",
                total as f64 / 1_048_576.0
            );
        }
    }

    pub fn resolve(
        &mut self,
        input: &MotionTrackInput,
        enabled: bool,
        max_cache_mb: u64,
        transport: &dyn Transport,
    ) -> MotionResult {
        self.resolve_with_quality(
            input,
            enabled,
            max_cache_mb,
            MotionQuality::HighH264,
            transport,
        )
    }

    pub fn resolve_with_quality(
        &mut self,
        input: &MotionTrackInput,
        enabled: bool,
        max_cache_mb: u64,
        quality: MotionQuality,
        transport: &dyn Transport,
    ) -> MotionResult {
        self.resolve_with_quality_and_artwork(
            input,
            enabled,
            max_cache_mb,
            quality,
            transport,
            None::<fn(&[u8], ArtworkMatchStrength) -> bool>,
        )
    }

    pub fn resolve_with_quality_and_artwork<F>(
        &mut self,
        input: &MotionTrackInput,
        enabled: bool,
        max_cache_mb: u64,
        quality: MotionQuality,
        transport: &dyn Transport,
        mut artwork_validator: Option<F>,
    ) -> MotionResult
    where
        F: FnMut(&[u8], ArtworkMatchStrength) -> bool,
    {
        if !enabled {
            return MotionResult::fail("disabled");
        }
        if input.title.trim().is_empty() {
            return MotionResult::fail("no-title");
        }
        let (artist, album) = split_smtc_artist_album(&input.artist, &input.album);
        let title = input.title.as_str();
        let now = now_unix_ms();
        let epoch = self.cache_epoch;

        let ak_base = if album.is_empty() {
            String::new()
        } else {
            format!("{}|{}", norm(&album), norm(&artist))
        };
        let ak = if ak_base.is_empty() {
            String::new()
        } else {
            format!("{ak_base}|{}", quality.tag())
        };
        if !ak.is_empty() {
            if let Some(memo) = self.album_hit.get(&ak, now) {
                let memo_valid = memo.verified_cross_script
                    || same_artist_album_for_track(
                        &memo.match_info.artist_name,
                        &memo.match_info.collection_name,
                        title,
                        &artist,
                        &album,
                    );
                if !memo_valid {
                    self.album_hit.delete(&ak);
                } else if self
                    .store
                    .size(&memo.file)
                    .is_some_and(|len| len > MIN_ASSET_BYTES)
                {
                    self.store.touch(&memo.file);
                    return MotionResult {
                        ok: true,
                        file: Some(memo.file),
                        collection_id: Some(memo.collection_id),
                        cached: true,
                        album_hit: true,
                        match_info: Some(memo.match_info),
                        reason: None,
                    };
                } else {
                    self.album_hit.delete(&ak);
                }
            }
            if self.album_miss.get(&ak_base, now).is_some() {
                return MotionResult::fail("no-motion");
            }
        }

        let validator_ref: ArtworkValidator<'_> = artwork_validator
            .as_mut()
            .map(|f| f as &mut dyn FnMut(&[u8], ArtworkMatchStrength) -> bool);
        let (result, verified_cross_script) = self.resolve_inner(
            title,
            &artist,
            &album,
            input.duration_ms,
            max_cache_mb,
            quality,
            now,
            transport,
            validator_ref,
        );
        if epoch != self.cache_epoch {
            return MotionResult::fail("cancelled");
        }
        if !ak.is_empty() {
            if result.ok
                && let (Some(cid), Some(file), Some(match_info)) = (
                    result.collection_id.clone(),
                    result.file.clone(),
                    result.match_info.clone(),
                )
            {
                self.album_hit.set(
                    ak,
                    AlbumMemo {
                        collection_id: cid,
                        file,
                        match_info,
                        verified_cross_script,
                    },
                    f64::INFINITY,
                );
            } else if result.reason == Some("no-motion") {
                self.album_miss.set(ak_base, true, now + MISSING_TTL_MS);
            }
        }
        result
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_inner(
        &mut self,
        title: &str,
        artist: &str,
        album: &str,
        duration_ms: Option<u64>,
        max_cache_mb: u64,
        quality: MotionQuality,
        now: f64,
        transport: &dyn Transport,
        artwork_validator: ArtworkValidator<'_>,
    ) -> (MotionResult, bool) {
        if let Some(res) = self.resolve_via_amp_api(
            title,
            artist,
            album,
            duration_ms,
            max_cache_mb,
            quality,
            now,
            transport,
            artwork_validator,
        ) {
            return res;
        }

        let countries: &[&'static str] = if has_han(title) || has_han(artist) || has_han(album) {
            &["cn", "jp", "us"]
        } else if LATIN_RE.is_match(artist) && !CJK_HANGUL_RE.is_match(artist) {
            &["us", "jp"]
        } else {
            &["jp", "us"]
        };

        let term = if artist.is_empty() {
            title.to_string()
        } else {
            format!("{title} {artist}")
        };

        let allow_albumless_fallback = album.trim().is_empty();
        let mut all_hits: Vec<(&'static str, SearchHit)> = Vec::new();
        let mut any_search_failed = false;
        let mut all_search_failed = true;

        let pick_from = |hits: &[(&'static str, SearchHit)]| -> (
            Vec<(bool, i32, &'static str, SearchHit, String)>,
            Vec<(bool, i32, &'static str, SearchHit, String)>,
        ) {
            let mut strict: Vec<(bool, i32, &'static str, SearchHit, String)> = Vec::new();
            let mut fallback: Vec<(bool, i32, &'static str, SearchHit, String)> = Vec::new();
            let want_single = is_single_or_ep(album);
            for (country, hit) in hits {
                let Some(cid) = collection_id_string(hit.collection_id.as_ref()) else {
                    continue;
                };
                let cand_title = hit.track_name.as_deref().unwrap_or("");
                let cand_artist = hit.artist_name.as_deref().unwrap_or("");
                let cand_album = hit.collection_name.as_deref().unwrap_or("");
                let s = score_of(cand_title, cand_artist, cand_album, title, artist, album);
                if s < MIN_SCORE || !title_matches(cand_title, title) {
                    continue;
                }
                let exact_edition = is_single_or_ep(cand_album) == want_single;
                if same_artist_album_for_track(cand_artist, cand_album, title, artist, album) {
                    strict.push((exact_edition, s, *country, hit.clone(), cid));
                } else if allow_albumless_fallback
                    && !is_non_studio_album(cand_album)
                    && same_artist_album(cand_artist, cand_album, artist, "")
                {
                    fallback.push((exact_edition, s, *country, hit.clone(), cid));
                }
            }
            strict.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
            fallback.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.cmp(&a.1)));
            let dedup = |items: Vec<(bool, i32, &'static str, SearchHit, String)>, limit: usize| {
                let mut seen = HashSet::new();
                let mut out = Vec::new();
                for item in items {
                    if seen.insert(item.4.clone()) {
                        out.push(item);
                        if out.len() >= limit {
                            break;
                        }
                    }
                }
                out
            };
            (dedup(strict, TRY_CANDIDATES), dedup(fallback, 2))
        };

        let mut picks = Vec::new();
        for &country in countries {
            let url = format!(
                "https://itunes.apple.com/search?term={}&entity=song&limit={SEARCH_LIMIT}&country={country}",
                net::encode_component(&term)
            );
            match net::get_json(transport, &url, &[MOTION_UA], T_SEARCH_MS).and_then(|val| {
                serde_json::from_value::<SearchResponse>(val)
                    .map_err(|e| crate::net::HttpError::Json(e.to_string()))
            }) {
                Ok(parsed) => {
                    all_search_failed = false;
                    all_hits.extend(parsed.results.into_iter().map(|hit| (country, hit)));
                    let (strict, fallback) = pick_from(&all_hits);
                    if !strict.is_empty() {
                        picks = strict;
                        break;
                    }
                    if !fallback.is_empty() {
                        picks = fallback;
                        break;
                    }
                }
                Err(_) => {
                    any_search_failed = true;
                }
            }
        }
        if all_search_failed {
            return (MotionResult::fail("search-error"), false);
        }
        if all_hits.is_empty() || picks.is_empty() {
            return (MotionResult::fail("no-match"), false);
        }

        let mut uncertain = any_search_failed;
        for (_, score, country, hit, cid) in picks {
            match self.asset_for_with_master(&cid, country, None, max_cache_mb, quality, now, transport) {
                Ok(Some((file, cached))) => {
                    if cached {
                        self.store.touch(&file);
                    }
                    return (
                        MotionResult {
                            ok: true,
                            file: Some(file),
                            collection_id: Some(cid),
                            cached,
                            album_hit: false,
                            match_info: Some(MotionMatch {
                                collection_id: cid_clone(&hit),
                                score,
                                track_name: hit.track_name.unwrap_or_default(),
                                artist_name: hit.artist_name.unwrap_or_default(),
                                collection_name: hit.collection_name.unwrap_or_default(),
                            }),
                            reason: None,
                        },
                        false,
                    );
                }
                Ok(None) => {}
                Err(_) => {
                    uncertain = true;
                }
            }
        }

        if uncertain {
            (MotionResult::fail("error"), false)
        } else {
            (MotionResult::fail("no-motion"), false)
        }
    }

    fn motion_mp4(
        &mut self,
        collection_id: &str,
        country: &str,
        quality: MotionQuality,
        now: f64,
        transport: &dyn Transport,
    ) -> Result<Option<String>, String> {
        let memo_key = format!("{collection_id}|{}", quality.tag());
        if let Some(memoized) = self.url_memo.get(&memo_key, now) {
            return Ok(memoized);
        }
        let mut storefronts = Vec::with_capacity(4);
        for candidate in ["cn", country, "us", "jp"] {
            if !storefronts.contains(&candidate) {
                storefronts.push(candidate);
            }
        }
        let mut master = self.fetch_amp_album_motion_m3u8(collection_id, country, transport);
        let mut any_page_ok = master.is_some();
        let mut last_err = None;
        if master.is_none() {
            for storefront in storefronts {
                let page_url =
                    format!("https://music.apple.com/{storefront}/album/x/{collection_id}");
                match net::get_text(transport, &page_url, &[MOTION_UA], T_PAGE_MS) {
                    Ok(html) => {
                        any_page_ok = true;
                        if let Some(found) = extract_master_m3u8(&html) {
                            master = Some(found);
                            break;
                        }
                    }
                    Err(err) => {
                        last_err = Some(err.to_string());
                    }
                }
            }
        }
        if !any_page_ok {
            return Err(last_err.unwrap_or_else(|| "apple music page fetch failed".into()));
        }
        let Some(master) = master else {
            self.url_memo.set(memo_key, None, now + MISSING_TTL_MS);
            return Ok(None);
        };
        self.resolve_master_m3u8(&memo_key, &master, quality, now, transport)
    }

    fn resolve_master_m3u8(
        &mut self,
        memo_key: &str,
        master: &str,
        quality: MotionQuality,
        now: f64,
        transport: &dyn Transport,
    ) -> Result<Option<String>, String> {
        let master_text =
            net::get_text(transport, master, &[MOTION_UA], T_M3U8_MS).map_err(|e| e.to_string())?;
        let Some(variant) = pick_variant_from_playlist_with_quality(&master_text, master, quality)
        else {
            self.url_memo
                .set(memo_key.to_string(), None, now + MISSING_TTL_MS);
            return Ok(None);
        };
        let variant_text = net::get_text(transport, &variant, &[MOTION_UA], T_M3U8_MS)
            .map_err(|e| e.to_string())?;
        let mp4 = variant_mp4_from_playlist(&variant_text, &variant);
        let ttl = if mp4.is_some() {
            URL_TTL_MS
        } else {
            MISSING_TTL_MS
        };
        self.url_memo
            .set(memo_key.to_string(), mp4.clone(), now + ttl);
        Ok(mp4)
    }

    fn asset_for_with_master(
        &mut self,
        collection_id: &str,
        country: &str,
        prefetched_master: Option<&str>,
        max_cache_mb: u64,
        quality: MotionQuality,
        now: f64,
        transport: &dyn Transport,
    ) -> Result<Option<(PathBuf, bool)>, String> {
        let file = self.cache_file_for_quality(collection_id, quality);
        if self.store.size(&file).is_some_and(|len| len > MIN_ASSET_BYTES) {
            return Ok(Some((file, true)));
        }
        let mp4 = if let Some(master) = prefetched_master {
            let memo_key = format!("{collection_id}|{}", quality.tag());
            if let Some(memoized) = self.url_memo.get(&memo_key, now) {
                memoized
            } else {
                self.resolve_master_m3u8(&memo_key, master, quality, now, transport)?
            }
        } else {
            self.motion_mp4(collection_id, country, quality, now, transport)?
        };
        let Some(mp4) = mp4 else {
            return Ok(None);
        };
        if let Err(err) = self.store.download(&mp4, &file, T_DL_MS) {
            let memo_key = format!("{collection_id}|{}", quality.tag());
            self.url_memo.delete(&memo_key);
            return Err(err);
        }
        self.prune(max_cache_mb);
        Ok(Some((file, false)))
    }
}

pub(super) fn cid_clone(hit: &SearchHit) -> String {
    collection_id_string(hit.collection_id.as_ref()).unwrap_or_default()
}
