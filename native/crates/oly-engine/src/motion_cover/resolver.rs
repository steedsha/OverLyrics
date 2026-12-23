use super::*;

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
                if !same_artist_album_for_track(
                    &memo.match_info.artist_name,
                    &memo.match_info.collection_name,
                    title,
                    &artist,
                    &album,
                ) {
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

        let result = self.resolve_inner(
            title,
            &artist,
            &album,
            max_cache_mb,
            quality,
            now,
            transport,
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
                    },
                    f64::INFINITY,
                );
            } else if result.reason == Some("no-motion") {
                self.album_miss.set(ak_base, true, now + MISSING_TTL_MS);
            }
        }
        result
    }

    fn resolve_inner(
        &mut self,
        title: &str,
        artist: &str,
        album: &str,
        max_cache_mb: u64,
        quality: MotionQuality,
        now: f64,
        transport: &dyn Transport,
    ) -> MotionResult {
        let latin_artist = LATIN_RE.is_match(artist) && !CJK_HANGUL_RE.is_match(artist);
        let countries = if latin_artist {
            ["us", "jp"]
        } else {
            ["jp", "us"]
        };

        if let Some(res) = self.resolve_via_amp_api(
            title,
            artist,
            album,
            &countries,
            max_cache_mb,
            quality,
            now,
            transport,
        ) {
            return res;
        }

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
            let want_single = SINGLE_EP_RE.is_match(album);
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
                let exact_edition = SINGLE_EP_RE.is_match(cand_album) == want_single;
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
        for country in countries {
            let url = format!(
                "https://itunes.apple.com/search?term={}&entity=song&limit={SEARCH_LIMIT}&country={country}",
                net::encode_component(&term)
            );
            match net::get_json(transport, &url, &[MOTION_UA], T_SEARCH_MS)
                .and_then(|val| serde_json::from_value::<SearchResponse>(val).map_err(|e| crate::net::HttpError::Json(e.to_string())))
            {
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
            return MotionResult::fail("search-error");
        }
        if all_hits.is_empty() || picks.is_empty() {
            return MotionResult::fail("no-match");
        }

        let mut uncertain = any_search_failed;
        for (_, score, country, hit, cid) in picks {
            match self.asset_for(&cid, country, max_cache_mb, quality, now, transport) {
                Ok(Some((file, cached))) => {
                    if cached {
                        self.store.touch(&file);
                    }
                    return MotionResult {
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
                    };
                }
                Ok(None) => {}
                Err(_) => {
                    uncertain = true;
                }
            }
        }

        if uncertain {
            MotionResult::fail("error")
        } else {
            MotionResult::fail("no-motion")
        }
    }

    fn asset_for(
        &mut self,
        collection_id: &str,
        country: &str,
        max_cache_mb: u64,
        quality: MotionQuality,
        now: f64,
        transport: &dyn Transport,
    ) -> Result<Option<(PathBuf, bool)>, String> {
        let file = self.cache_file_for_quality(collection_id, quality);
        if self.store.size(&file).is_some_and(|len| len > MIN_ASSET_BYTES) {
            return Ok(Some((file, true)));
        }
        let Some(mp4) = self.motion_mp4(collection_id, country, quality, now, transport)? else {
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

    fn fetch_amp_album_motion_m3u8(
        &self,
        collection_id: &str,
        country: &str,
        transport: &dyn Transport,
    ) -> Option<String> {
        let dev_token = crate::apple_music::fetch_developer_token(transport).ok()?;
        let auth = format!("Bearer {dev_token}");
        let headers = [
            MOTION_UA,
            ("Authorization", auth.as_str()),
            ("Origin", "https://music.apple.com"),
            ("Referer", "https://music.apple.com/"),
        ];
        let mut storefronts = Vec::with_capacity(3);
        for sf in [country, "us", "jp"] {
            if !storefronts.contains(&sf) {
                storefronts.push(sf);
            }
        }
        for sf in storefronts {
            let url = format!(
                "https://amp-api.music.apple.com/v1/catalog/{sf}/albums/{collection_id}?extend=editorialVideo"
            );
            match net::get_json(transport, &url, &headers, T_SEARCH_MS) {
                Ok(val) => {
                    if let Some(m3u8) = val
                        .pointer("/data/0/attributes/editorialVideo")
                        .and_then(extract_editorial_square_video)
                    {
                        return Some(m3u8);
                    }
                }
                Err(crate::net::HttpError::Status(401)) => {
                    crate::apple_music::invalidate_developer_token();
                    return None;
                }
                Err(_) => {}
            }
        }
        None
    }

    #[allow(clippy::too_many_arguments)]
    fn resolve_via_amp_api(
        &mut self,
        title: &str,
        artist: &str,
        album: &str,
        countries: &[&'static str],
        max_cache_mb: u64,
        quality: MotionQuality,
        now: f64,
        transport: &dyn Transport,
    ) -> Option<MotionResult> {
        let dev_token = crate::apple_music::fetch_developer_token(transport).ok()?;
        let auth = format!("Bearer {dev_token}");
        let headers = [
            MOTION_UA,
            ("Authorization", auth.as_str()),
            ("Origin", "https://music.apple.com"),
            ("Referer", "https://music.apple.com/"),
        ];

        let allow_albumless_fallback = album.trim().is_empty();
        let has_distinct_album =
            !allow_albumless_fallback && !SINGLE_EP_RE.is_match(album) && !is_bare_self_titled(album, title);
        let mut any_api_ok = false;
        let mut any_api_err = false;
        let mut matched_any = false;

        // Candidate tuple: (exact_edition, has_motion, score, country, collection_id, m3u8, known_no_motion, match_info)
        type AmpCand = (bool, bool, i32, &'static str, String, Option<String>, bool, MotionMatch);

        let try_candidates = |cands: Vec<AmpCand>,
                              resolver: &mut Self,
                              matched_any: &mut bool,
                              any_api_err: &mut bool|
         -> Option<MotionResult> {
            let mut seen = HashSet::new();
            let mut tried = 0usize;
            for (_, _, _, country, cid, m3u8, known_no_motion, info) in cands {
                if !seen.insert(cid.clone()) {
                    continue;
                }
                *matched_any = true;
                if known_no_motion {
                    continue;
                }
                tried += 1;
                if tried > TRY_CANDIDATES {
                    break;
                }
                match resolver.asset_for_with_master(
                    &cid,
                    country,
                    m3u8.as_deref(),
                    max_cache_mb,
                    quality,
                    now,
                    transport,
                ) {
                    Ok(Some((file, cached))) => {
                        if cached {
                            resolver.store.touch(&file);
                        }
                        return Some(MotionResult {
                            ok: true,
                            file: Some(file),
                            collection_id: Some(cid),
                            cached,
                            album_hit: false,
                            match_info: Some(info),
                            reason: None,
                        });
                    }
                    Ok(None) => {}
                    Err(_) => {
                        *any_api_err = true;
                    }
                }
            }
            None
        };

        for &country in countries {
            // 1. When playing a track from a named non-single album, search albums directly
            //    so pre-release singles or deep cuts still find the album's animated cover.
            if has_distinct_album {
                let album_term = if artist.is_empty() {
                    album.to_string()
                } else {
                    format!("{album} {artist}")
                };
                let url = format!(
                    "https://amp-api.music.apple.com/v1/catalog/{country}/search?types=albums&term={}&limit=8&extend=editorialVideo",
                    net::encode_component(&album_term)
                );
                match net::get_json(transport, &url, &headers, T_SEARCH_MS) {
                    Ok(val) => {
                        any_api_ok = true;
                        let mut cands = collect_amp_album_candidates(
                            &val, country, title, artist, album, false,
                        );
                        cands.sort_by(|a, b| {
                            b.0.cmp(&a.0)
                                .then_with(|| b.1.cmp(&a.1))
                                .then_with(|| b.2.cmp(&a.2))
                        });
                        if let Some(res) =
                            try_candidates(cands, self, &mut matched_any, &mut any_api_err)
                        {
                            return Some(res);
                        }
                    }
                    Err(crate::net::HttpError::Status(401)) => {
                        crate::apple_music::invalidate_developer_token();
                        return None;
                    }
                    Err(_) => {
                        any_api_err = true;
                    }
                }
            }

            // 2. Search both albums and songs by title + artist (handles singles, self-titled
            //    albums like Geese - Getting Killed, and tracks without album metadata).
            let term = if artist.is_empty() {
                title.to_string()
            } else {
                format!("{title} {artist}")
            };
            let url = format!(
                "https://amp-api.music.apple.com/v1/catalog/{country}/search?types=albums,songs&term={}&limit=10&extend=editorialVideo",
                net::encode_component(&term)
            );
            match net::get_json(transport, &url, &headers, T_SEARCH_MS) {
                Ok(val) => {
                    any_api_ok = true;
                    let mut cands = collect_amp_album_candidates(
                        &val,
                        country,
                        title,
                        artist,
                        album,
                        allow_albumless_fallback,
                    );
                    cands.extend(collect_amp_song_candidates(
                        &val,
                        country,
                        title,
                        artist,
                        album,
                        allow_albumless_fallback,
                    ));
                    cands.sort_by(|a, b| {
                        b.0.cmp(&a.0)
                            .then_with(|| b.1.cmp(&a.1))
                            .then_with(|| b.2.cmp(&a.2))
                    });
                    if let Some(res) =
                        try_candidates(cands, self, &mut matched_any, &mut any_api_err)
                    {
                        return Some(res);
                    }
                }
                Err(crate::net::HttpError::Status(401)) => {
                    crate::apple_music::invalidate_developer_token();
                    return None;
                }
                Err(_) => {
                    any_api_err = true;
                }
            }
        }

        if !any_api_ok {
            // Fall back to legacy iTunes + SSR HTML path when amp-api is unreachable.
            return None;
        }
        if matched_any && !any_api_err {
            return Some(MotionResult::fail("no-motion"));
        }
        // Let legacy iTunes path attempt a final fallback if amp-api found no match or errored.
        None
    }
}

pub(super) fn extract_editorial_square_video(ev: &serde_json::Value) -> Option<String> {
    for key in ["motionDetailSquare", "motionSquareVideo1x1"] {
        if let Some(url) = ev
            .get(key)
            .and_then(|v| v.get("video"))
            .and_then(|v| v.as_str())
            .map(str::trim)
            .filter(|u| !u.is_empty())
        {
            return Some(url.to_string());
        }
    }
    None
}

pub(super) fn collect_amp_album_candidates(
    val: &serde_json::Value,
    country: &'static str,
    title: &str,
    artist: &str,
    album: &str,
    allow_albumless_fallback: bool,
) -> Vec<(bool, bool, i32, &'static str, String, Option<String>, bool, MotionMatch)> {
    let Some(items) = val
        .pointer("/results/albums/data")
        .and_then(|v| v.as_array())
    else {
        return Vec::new();
    };
    let want_single = SINGLE_EP_RE.is_match(album);
    let mut out = Vec::new();
    for item in items {
        let Some(cid) = item.get("id").and_then(|v| v.as_str()).filter(|s| !s.is_empty()) else {
            continue;
        };
        let Some(attrs) = item.get("attributes") else {
            continue;
        };
        let cand_album = attrs.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let cand_artist = attrs
            .get("artistName")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let exact_album = !album.is_empty()
            && same_artist_album_for_track(cand_artist, cand_album, title, artist, album);
        let self_titled_match = allow_albumless_fallback
            && !is_non_studio_album(cand_album)
            && same_artist_album(cand_artist, cand_album, artist, title);
        if !exact_album && !self_titled_match {
            continue;
        }
        let m3u8 = attrs
            .get("editorialVideo")
            .and_then(extract_editorial_square_video);
        let known_no_motion = m3u8.is_none();
        let exact_edition = album.is_empty() || SINGLE_EP_RE.is_match(cand_album) == want_single;
        let score = score_of(title, cand_artist, cand_album, title, artist, album);
        out.push((
            exact_edition,
            m3u8.is_some(),
            score,
            country,
            cid.to_string(),
            m3u8,
            known_no_motion,
            MotionMatch {
                collection_id: cid.to_string(),
                score,
                track_name: title.to_string(),
                artist_name: cand_artist.to_string(),
                collection_name: cand_album.to_string(),
            },
        ));
    }
    out
}

pub(super) fn collect_amp_song_candidates(
    val: &serde_json::Value,
    country: &'static str,
    title: &str,
    artist: &str,
    album: &str,
    allow_albumless_fallback: bool,
) -> Vec<(bool, bool, i32, &'static str, String, Option<String>, bool, MotionMatch)> {
    let Some(items) = val
        .pointer("/results/songs/data")
        .and_then(|v| v.as_array())
    else {
        return Vec::new();
    };
    let want_single = SINGLE_EP_RE.is_match(album);
    let mut out = Vec::new();
    for item in items {
        let Some(attrs) = item.get("attributes") else {
            continue;
        };
        let cand_title = attrs.get("name").and_then(|v| v.as_str()).unwrap_or("");
        let cand_artist = attrs
            .get("artistName")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let cand_album = attrs
            .get("albumName")
            .and_then(|v| v.as_str())
            .unwrap_or("");
        let url = attrs.get("url").and_then(|v| v.as_str()).unwrap_or("");
        let Some(cid) = ALBUM_URL_ID_RE
            .captures(url)
            .and_then(|c| c.get(1))
            .map(|m| m.as_str().to_string())
        else {
            continue;
        };
        let score = score_of(cand_title, cand_artist, cand_album, title, artist, album);
        if score < MIN_SCORE || !title_matches(cand_title, title) {
            continue;
        }
        let strict = same_artist_album_for_track(cand_artist, cand_album, title, artist, album);
        let fallback = allow_albumless_fallback
            && !is_non_studio_album(cand_album)
            && same_artist_album(cand_artist, cand_album, artist, "");
        if !strict && !fallback {
            continue;
        }
        let exact_edition = album.is_empty() || SINGLE_EP_RE.is_match(cand_album) == want_single;
        out.push((
            exact_edition,
            false,
            score,
            country,
            cid.clone(),
            None,
            false,
            MotionMatch {
                collection_id: cid,
                score,
                track_name: cand_title.to_string(),
                artist_name: cand_artist.to_string(),
                collection_name: cand_album.to_string(),
            },
        ));
    }
    out
}

pub(super) fn cid_clone(hit: &SearchHit) -> String {
    collection_id_string(hit.collection_id.as_ref()).unwrap_or_default()
}
