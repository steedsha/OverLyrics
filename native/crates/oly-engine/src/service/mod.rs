//! The lyrics service: fan-out search, probing, source memory, lyric cache.
//!
//! Ported from `LyricsService` in `src/engine/index.ts`. The reference is async
//! because it runs on Node; this port is synchronous and takes a [`Transport`],
//! so a test drives it with recorded or synthetic bytes and every ordering is
//! explicit instead of being left to a scheduler.
//!
//! Three invariants are load-bearing and each has a test:
//!
//! * **A generation number fences every writer.** A search that started before
//!   the cache was invalidated must never publish into the new generation —
//!   otherwise a slow answer for the previous song lands in the panel of the
//!   current one.
//! * **Probing happens before the list is delivered.** Handing out unverified
//!   candidates and retracting them a moment later is what the reference calls
//!   "先放出来，闪一下才说没有源"; users see the list jump.
//! * **A soft probe failure never removes a row.** Only a provider saying
//!   "no lyrics / decrypt failed / not found" is definitive. A timeout or a
//!   reset connection leaves the row in place, unverified but selectable.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::doc::{build_doc, compose, RawLyrics, ScoredCandidate};
use crate::matching::score_candidate;
use crate::net::{Transport, HttpRequest, HttpResponse, HttpError};
use crate::providers::{create_sources, LyricsSource, ProviderError, ProviderResult};
use crate::strings::track_key;
use crate::translate::has_foreign_lyrics;
use crate::types::{Candidate, MatchInfo, Track, Verified};

/// Per-source search budget. The fan-out is concurrent in the reference; a slow
/// source must not hold the panel, which is what this ceiling encodes.
pub const SEARCH_BUDGET_MS: u64 = 2500;
/// One lyric fetch during a probe. Kugou's probe is search + download + decrypt
/// (≈2 s measured), so 1.2 s would misjudge a healthy source.
pub const PROBE_BUDGET_MS: u64 = 3500;
/// Whole-round probe ceiling. Past this the list is delivered with the probe
/// still running and `probed: false`.
pub const PROBE_TOTAL_BUDGET_MS: u64 = 9000;
pub const SEARCH_CACHE_MAX: usize = 96;
pub const SEARCH_CACHE_TTL_MS: i64 = 10 * 60 * 1000;
/// An empty result is only believed for 30 s: a cold song searched during a
/// network wobble would otherwise poison the panel for ten minutes.
pub const SEARCH_CACHE_EMPTY_TTL_MS: i64 = 30 * 1000;
pub const VARIANT_CANDIDATES_PER_SOURCE: usize = 6;
pub const MAX_CANDIDATES: usize = 60;
pub const LYRIC_RESPONSE_TTL_MS: i64 = 120_000;
pub const LYRIC_RESPONSE_MAX: usize = 48;
pub const LYRIC_RESPONSE_BYTES: usize = 3 * 1024 * 1024;
pub const LYRIC_RESPONSE_ITEM_BYTES: usize = 1024 * 1024;
pub const SOURCE_MEMORY_MAX: usize = 400;

/// Which probe failures are the provider *definitively* reporting that this
/// candidate cannot be used. Everything else is "we do not know yet".
pub const DEFINITIVE_PROBE_FAIL: &str = concat!(
    r"没有[^，。！？]{0,10}歌词|无歌词|沒有歌詞|未找到|找不到|没有找到|不存在|",
    r"解密失败|解析失败|无法解析|格式错误|no\s+lyric|not\s+found|",
    r"invalid\s+(response|data|format)|decrypt"
);

/// `withTimeout(promise, ms, '搜索超时')` / `'探测超时'`.
pub const SEARCH_TIMEOUT_MESSAGE: &str = "搜索超时";
pub const PROBE_TIMEOUT_MESSAGE: &str = "探测超时";

struct BudgetTransport<'a> {
    inner:&'a dyn Transport,
    deadline:std::time::Instant,
    epoch:u64,
    current:&'a AtomicU64,
}
impl<'a> BudgetTransport<'a> {
    fn new(inner:&'a dyn Transport,ms:u64,epoch:u64,current:&'a AtomicU64)->Self {
        Self{inner,deadline:std::time::Instant::now()+std::time::Duration::from_millis(ms),epoch,current}
    }
    fn expired(&self)->bool {self.current.load(Ordering::SeqCst)!=self.epoch || std::time::Instant::now()>=self.deadline}
}
impl Transport for BudgetTransport<'_> {
    fn send(&self,request:&HttpRequest)->Result<HttpResponse,HttpError> {
        if self.expired(){return Err(HttpError::Timeout);}
        let mut request=request.clone();
        let remaining=self.deadline.saturating_duration_since(std::time::Instant::now()).as_millis().max(1) as u64;
        request.timeout_ms=if request.timeout_ms==0{remaining}else{request.timeout_ms.min(remaining)};
        self.inner.send(&request)
    }
}

fn now_ms() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or(0)
}

/// Filters one search call. `force` ignores the cache; `restart` also drops a
/// cached *empty* answer, which is what the panel's refresh button asks for.
#[derive(Clone, Copy, Debug, Default)]
pub struct SearchFlags {
    pub force: bool,
    pub restart: bool,
    /// LRCLIB's rescue mode: keep untimed rows so a bilingual title can be split.
    pub keep_plain: bool,
}

/// One published snapshot of the search panel.
#[derive(Clone, Debug, Default)]
pub struct SearchState {
    pub key: String,
    pub revision: u64,
    /// `idle` | `searching` | `probing` | `ready` | `error`
    pub phase: String,
    pub list: Vec<Candidate>,
    pub completed: Vec<String>,
    pub error: String,
}

/// What `search_all` returns.
#[derive(Clone, Debug, Default)]
pub struct SearchResult {
    pub list: Vec<Candidate>,
    pub probed: bool,
    /// The generation moved on while this search was in flight.
    pub cancelled: bool,
    pub cached: bool,
    pub offline: bool,
}

/// Output of the cross-language rescue pass.
#[derive(Clone, Debug, Default)]
pub struct RescueResult {
    pub injected: Vec<Candidate>,
    pub zh_artist: Option<String>,
    pub zh_titles: Vec<String>,
    pub cancelled: bool,
}

/// A candidate the user (or the automatic picker) settled on.
#[derive(Clone, Debug, Default)]
pub struct ChosenDoc {
    pub ok: bool,
    pub doc: Option<Value>,
    pub error: String,
    pub stale: bool,
}

#[derive(Clone, Debug)]
struct CacheEntry {
    list: Vec<Candidate>,
    at_ms: i64,
    probed: bool,
}

#[derive(Clone, Debug)]
struct LyricHit {
    value: ProviderResult,
    at_ms: i64,
    bytes: usize,
}

#[derive(Clone, Debug)]
struct MemoryEntry {
    source: String,
    cand: Option<Candidate>,
    at_ms: i64,
    /// Automatic picks live in memory only: after a restart the app picks again
    /// so a mediocre first pick cannot stick across sessions.
    auto_pick: bool,
    /// True when persisted via 50%-playback promotion rather than an explicit
    /// manual click in the picker.
    promoted: bool,
    /// Track duration observed when the pick was recorded, so a pick saved for
    /// one cut (e.g. 3:17 radio edit) never locks onto another cut (e.g. 3:55).
    track_duration_ms: Option<f64>,
}

#[derive(Debug, Default)]
struct ProbeOutcome {
    source: String,
    id: Option<String>,
    verified: Option<Verified>,
    extra_verified: Vec<(String, Verified)>,
    bad_ids: Vec<String>,
    timed_out: bool,
    soft: bool,
    failed: bool,
    error: Option<String>,
    cancelled: bool,
}

impl ProbeOutcome {
    fn of(source: &str) -> Self {
        Self {
            source: source.to_string(),
            ..Default::default()
        }
    }
}

#[derive(Debug, Default, Clone, Copy)]
pub struct ProbeSummary {
    pub ok_count: usize,
    pub soft_count: usize,
    pub dead_count: usize,
    /// No soft failure happened, so the round may be cached as authoritative.
    pub authoritative: bool,
}

type ConfigFn = Arc<dyn Fn() -> Value + Send + Sync>;
type LogFn = Arc<dyn Fn(&str) + Send + Sync>;

/// The service. One instance per app; the provider list is fixed at
/// construction and every cache is internally synchronised.
pub struct LyricsService {
    data_dir: PathBuf,
    doc_cache_dir: PathBuf,
    config: ConfigFn,
    log: LogFn,
    sources: Vec<Box<dyn LyricsSource>>,
    by_id: BTreeMap<&'static str, usize>,
    search_cache: Mutex<BTreeMap<String, CacheEntry>>,
    search_states: Mutex<BTreeMap<String, SearchState>>,
    search_revision: AtomicU64,
    cache_epoch: AtomicU64,
    lyric_responses: Mutex<BTreeMap<String, LyricHit>>,
    lyric_bytes: AtomicU64,
    source_memory: Mutex<BTreeMap<String, MemoryEntry>>,
    source_memory_write_lock: Mutex<()>,
    last_chosen_docs: Mutex<BTreeMap<String, (u64, String, String, Value)>>,
    last_chosen_seq: AtomicU64,
    doc_cache_write_lock: Arc<Mutex<()>>,
    doc_cache_latest_seq: Arc<Mutex<BTreeMap<String, u64>>>,
    doc_cache_seq: AtomicU64,
}

impl LyricsService {
    pub fn new(data_dir: impl Into<PathBuf>, config: ConfigFn, log: LogFn) -> Self {
        Self::with_sources(data_dir, config, log, create_sources())
    }

    pub fn with_sources(
        data_dir: impl Into<PathBuf>,
        config: ConfigFn,
        log: LogFn,
        sources: Vec<Box<dyn LyricsSource>>,
    ) -> Self {
        let mut by_id = BTreeMap::new();
        for (index, source) in sources.iter().enumerate() {
            by_id.insert(source.id(), index);
        }
        let data_dir = data_dir.into();
        let doc_cache_dir = data_dir.join("lyrics-cache");
        Self {
            data_dir,
            doc_cache_dir,
            config,
            log,
            sources,
            by_id,
            search_cache: Mutex::new(BTreeMap::new()),
            search_states: Mutex::new(BTreeMap::new()),
            search_revision: AtomicU64::new(0),
            cache_epoch: AtomicU64::new(0),
            lyric_responses: Mutex::new(BTreeMap::new()),
            lyric_bytes: AtomicU64::new(0),
            source_memory: Mutex::new(BTreeMap::new()),
            source_memory_write_lock: Mutex::new(()),
            last_chosen_docs: Mutex::new(BTreeMap::new()),
            last_chosen_seq: AtomicU64::new(0),
            doc_cache_write_lock: Arc::new(Mutex::new(())),
            doc_cache_latest_seq: Arc::new(Mutex::new(BTreeMap::new())),
            doc_cache_seq: AtomicU64::new(0),
        }
    }

    fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
        mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn with_cache_dir(mut self, dir: impl Into<PathBuf>) -> Self {
        self.doc_cache_dir = dir.into();
        self
    }

    pub fn source_ids(&self) -> Vec<&'static str> {
        self.sources.iter().map(|source| source.id()).collect()
    }

    /// One-time startup: read the remembered manual picks.
    pub fn init(&self) -> usize {
        self.load_source_memory()
    }

    /// Reclaims bulky transient in-memory lyric/search caches while preserving
    /// remembered user picks (`source_memory`) and live unexpired search hits.
    pub fn trim_idle_caches(&self) {
        let now = now_ms();
        {
            let mut responses = Self::lock(&self.lyric_responses);
            responses.clear();
            self.lyric_bytes.store(0, Ordering::SeqCst);
        }
        Self::lock(&self.last_chosen_docs).clear();
        Self::lock(&self.search_states).clear();
        {
            let mut cache = Self::lock(&self.search_cache);
            cache.retain(|_, entry| {
                let ttl = if entry.list.is_empty() {
                    SEARCH_CACHE_EMPTY_TTL_MS
                } else {
                    SEARCH_CACHE_TTL_MS
                };
                now - entry.at_ms < ttl
            });
        }
    }

    // ------------------------------------------------------------- generation --

    pub fn epoch(&self) -> u64 {
        self.cache_epoch.load(Ordering::SeqCst)
    }

    /// Invalidate everything in flight. Called when the configuration changes
    /// enough to alter results (sources, threshold) and when the user clears the
    /// cache: a search that started under the old rules must not publish.
    pub fn invalidate(&self) -> u64 {
        self.cache_epoch.fetch_add(1, Ordering::SeqCst) + 1
    }

    fn current(&self, epoch: u64) -> bool {
        epoch == self.epoch()
    }

    // --------------------------------------------------------------- state ----

    pub fn search_state(&self, key: &str) -> SearchState {
        if let Some(state) = Self::lock(&self.search_states).get(key) {
            return state.clone();
        }
        let hit = Self::lock(&self.search_cache).get(key).cloned();
        SearchState {
            key: key.to_string(),
            revision: 0,
            phase: if hit.is_some() { "ready" } else { "idle" }.to_string(),
            list: hit.map(|entry| entry.list).unwrap_or_default(),
            completed: Vec::new(),
            error: String::new(),
        }
    }

    fn publish(&self, key: &str, phase: &str, list: Option<Vec<Candidate>>, completed: Option<Vec<String>>, error: Option<String>) -> SearchState {
        let mut state = self.search_state(key);
        state.phase = phase.to_string();
        if let Some(list) = list {
            state.list = list;
        }
        if let Some(completed) = completed {
            state.completed = completed;
        }
        if let Some(error) = error {
            state.error = error;
        }
        state.revision = self.search_revision.fetch_add(1, Ordering::SeqCst) + 1;
        let mut states = Self::lock(&self.search_states);
        states.insert(key.to_string(), state.clone());
        if states.len() > SEARCH_CACHE_MAX {
            let oldest = states
                .iter()
                .min_by_key(|(_, s)| s.revision)
                .map(|(k, _)| k.clone());
            if let Some(oldest) = oldest {
                states.remove(&oldest);
            }
        }
        state
    }

    // --------------------------------------------------------------- search ---

    /// The configured match threshold. The panel filters with the same number
    /// the service ranks by, so this is part of the public surface.
    pub fn threshold(&self) -> f64 {
        (self.config)()
            .pointer("/lyrics/matchThreshold")
            .and_then(Value::as_f64)
            .unwrap_or(70.0)
    }

    /// Configured source order and tier preference shared with the picker UI.
    pub fn sort_policy(&self) -> crate::picker::SortPolicy {
        let cfg = (self.config)();
        crate::picker::SortPolicy::from_config(&cfg)
    }

    fn enabled_ids(&self) -> Vec<&'static str> {
        let config = (self.config)();
        let enabled = config.pointer("/lyrics/enabledSources");
        self.sources
            .iter()
            .filter(|source| {
                if source.id() == "applemusic"
                    && (!crate::apple_music::is_logged_in() || crate::apple_music::is_expired())
                {
                    return false;
                }
                enabled
                    .and_then(|map| map.get(source.id()))
                    .map(|flag| flag != &Value::Bool(false))
                    .unwrap_or(true)
            })
            .map(|source| source.id())
            .collect()
    }

    /// Metadata arrives in several packets; cached scores must follow it.
    pub fn rescore(&self, track: &Track, list: &mut [Candidate]) {
        for candidate in list.iter_mut() {
            let score = score_candidate(track, candidate);
            candidate.percent = Some(score.percent);
            candidate.match_info = Some(MatchInfo {
                score: score.score,
                percent: score.percent,
            });
        }
    }



    /// Same candidate, same download: the panel and the picker share one fetch,
    /// and a short TTL keeps a re-open instant without pinning stale lyrics.
    fn fetch_lyrics(&self, transport: &dyn Transport, source_id: &str, candidate: &Candidate) -> Result<ProviderResult, ProviderError> {
        let key = lyric_cache_key(source_id, candidate);
        if let Some(key) = key.as_ref() {
            let mut cache = Self::lock(&self.lyric_responses);
            if let Some(hit) = cache.get(key).cloned() {
                if now_ms() - hit.at_ms < LYRIC_RESPONSE_TTL_MS {
                    return Ok(hit.value);
                }
                cache.remove(key);
                self.lyric_bytes.fetch_sub(hit.bytes as u64, Ordering::SeqCst);
            }
        }
        let Some(index) = self.by_id.get(source_id).copied() else {
            return Err(ProviderError::Message("未知歌词来源".to_string()));
        };
        let value = self.sources[index].lyrics(transport, candidate)?;
        if let Some(key) = key {
            let bytes = value.raw.len() + value.translation_lrc.as_ref().map(String::len).unwrap_or(0);
            if bytes <= LYRIC_RESPONSE_ITEM_BYTES {
                let mut cache = Self::lock(&self.lyric_responses);
                let mut total = self.lyric_bytes.load(Ordering::SeqCst) as usize;
                if let Some(prev) = cache.insert(key, LyricHit { value: value.clone(), at_ms: now_ms(), bytes }) {
                    total = total.saturating_sub(prev.bytes);
                }
                total = total.saturating_add(bytes);
                while cache.len() > LYRIC_RESPONSE_MAX || total > LYRIC_RESPONSE_BYTES {
                    let oldest = cache
                        .iter()
                        .min_by_key(|(_, hit)| hit.at_ms)
                        .map(|(k, _)| k.clone());
                    match oldest {
                        Some(oldest) => {
                            if let Some(removed) = cache.remove(&oldest) {
                                total = total.saturating_sub(removed.bytes);
                            }
                        }
                        None => break,
                    }
                }
                self.lyric_bytes.store(total as u64, Ordering::SeqCst);
            }
        }
        Ok(value)
    }

    // -------------------------------------------------------------- choosing --

    /// The user picked a row. The clicked candidate goes first; up to three more
    /// from the same source follow, because one upload can be undecodable while
    /// the next has full word timing.
    ///
    /// `epoch` is the generation the caller observed when the row was clicked.
    /// If the cache was invalidated meanwhile the answer is `stale` and nothing
    /// is written — a slow download must never replace the current song's doc.
    pub fn use_candidate(&self, transport: &dyn Transport, track: &Track, source_id: &str, cand: &Candidate, epoch: u64, auto_pick: bool, persist: bool) -> ChosenDoc {
        if !self.current(epoch) {
            return ChosenDoc { ok: false, stale: true, ..Default::default() };
        }
        if !self.by_id.contains_key(source_id) {
            return ChosenDoc { ok: false, error: "未知歌词来源".to_string(), ..Default::default() };
        }
        let mut attempts: Vec<Candidate> = vec![cand.clone()];
        let key = track_key(track);
        let min_percent = cand
            .match_info
            .map(|m| m.percent)
            .or(cand.percent)
            .filter(|&p| p >= self.threshold())
            .map(|_| self.threshold());
        if let Some(entry) = Self::lock(&self.search_cache).get(&key).cloned() {
            for row in entry.list {
                let row_percent = row
                    .match_info
                    .map(|m| m.percent)
                    .or(row.percent)
                    .unwrap_or(0.0);
                if row.source == source_id
                    && row.id != cand.id
                    && row.probe_failed != Some(true)
                    && min_percent.is_none_or(|t| row_percent >= t)
                    && same_song(track, &row)
                {
                    attempts.push(row);
                }
            }
        }
        let mut first_error: Option<String> = None;
        for attempt in attempts.iter().take(4) {
            if !self.current(epoch) {
                return ChosenDoc { ok: false, stale: true, ..Default::default() };
            }
            let lyrics = match self.fetch_lyrics(transport, source_id, attempt) {
                Ok(lyrics) => lyrics,
                Err(error) => {
                    if first_error.is_none() {
                        first_error = Some(error.to_string());
                    }
                    continue;
                }
            };
            if !self.current(epoch) {
                return ChosenDoc { ok: false, stale: true, ..Default::default() };
            }
            let mut best = attempt.clone();
            best.match_info = Some(MatchInfo { score: 0.0, percent: attempt.percent.unwrap_or(0.0) });
            let Some(doc) = build_doc(&ScoredCandidate { id: source_id.to_string(), best }, &raw_lyrics(&lyrics)) else {
                if first_error.is_none() {
                    first_error = Some("歌词解析失败".to_string());
                }
                continue;
            };
            let verified = verified_from_built_doc(&doc);
            let mut final_doc = compose(&[doc], track, Vec::new(), None);
            let ok = final_doc.get("ok").and_then(Value::as_bool).unwrap_or(false);
            if !ok {
                return ChosenDoc { ok: false, doc: Some(final_doc), error: String::new(), stale: false };
            }
            if !self.current(epoch) {
                return ChosenDoc { ok: false, stale: true, ..Default::default() };
            }
            if let Some(object) = final_doc.as_object_mut() {
                object.insert("manual".to_string(), Value::Bool(!auto_pick));
                object.insert("auto".to_string(), Value::Bool(auto_pick));
            }
            let mut remembered_cand = attempt.clone();
            remembered_cand.verified = Some(verified);
            remembered_cand.probe_failed = None;
            remembered_cand.probe_timed_out = None;
            remembered_cand.probe_error = None;
            // Remember *before* any document cache write: the fingerprint of the
            // remembered pick is what tells a later load which cache entry is
            // still the user's choice.
            {
                let mut memory = Self::lock(&self.source_memory);
                memory.insert(
                    key.clone(),
                    MemoryEntry {
                        source: source_id.to_string(),
                        cand: Some(remembered_cand),
                        at_ms: now_ms(),
                        auto_pick,
                        promoted: false,
                        track_duration_ms: track.duration_ms.filter(|d| d.is_finite() && *d > 0.0),
                    },
                );
                evict_memory(&mut memory);
            }
            if persist {
                self.save_source_memory();
            }
            let doc_id = chosen_id(&final_doc, &attempt.id);
            {
                let seq = self.last_chosen_seq.fetch_add(1, Ordering::Relaxed);
                let mut docs = Self::lock(&self.last_chosen_docs);
                docs.insert(
                    key.clone(),
                    (seq, source_id.to_string(), doc_id.clone(), final_doc.clone()),
                );
                while docs.len() > 16 {
                    let oldest = docs
                        .iter()
                        .min_by_key(|(_, (s, _, _, _))| *s)
                        .map(|(k, _)| k.clone());
                    if let Some(oldest) = oldest {
                        docs.remove(&oldest);
                    } else {
                        break;
                    }
                }
            }
            // Persist validated online lyric doc (respecting lyricsCacheMB) so offline
            // reuse does not depend on playing past 50%. Manual picks write synchronously
            // for immediate persistence; auto picks offload disk I/O off the hot path.
            self.save_cached_doc_async(
                key.clone(),
                source_id.to_string(),
                doc_id,
                final_doc.clone(),
                persist,
            );
            (self.log)(&format!(
                "已记住：[{}] {source_id} key={}{}",
                track.title,
                key,
                if auto_pick { "（自动，仅内存）" } else { "（手选，落盘）" }
            ));
            return ChosenDoc { ok: true, doc: Some(final_doc), error: String::new(), stale: false };
        }
        ChosenDoc {
            ok: false,
            doc: None,
            error: format!(
                "{}已尝试 {} 份候选均未通过校验（{}）",
                source_id,
                attempts.len().min(4),
                first_error.unwrap_or_else(|| "原因未知".to_string())
            ),
            stale: false,
        }
    }

}

mod disk_cache;
mod search;

use disk_cache::evict_memory;
use search::same_song;
#[cfg(test)]
use search::{is_definitive, is_timeout};

fn chosen_id(doc: &Value, fallback: &str) -> String {
    doc.get("id")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .unwrap_or(fallback)
        .to_string()
}

fn lyric_cache_key(source_id: &str, candidate: &Candidate) -> Option<String> {
    if candidate.id.is_empty() {
        return None;
    }
    let extra = |key: &str| {
        candidate
            .extra
            .as_ref()
            .and_then(|value| value.get(key))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string()
    };
    serde_json::to_string(&[source_id, candidate.id.as_str(), extra("file").as_str(), extra("mid").as_str(), extra("id").as_str()]).ok()
}

fn verified_from_built_doc(doc: &crate::types::BuiltDoc) -> Verified {
    if doc.instrumental {
        return Verified {
            word: Some(false),
            trans: Some(false),
            bg: Some(false),
            lines: Some(1),
            timeline: Some(true),
            first_ms: Some(0.0),
            foreign: Some(false),
            script: None,
        };
    }
    let first_ms = doc.lines.first().map(|line| line.start as f64).unwrap_or(0.0);
    let has_bg = doc.has_background
        || doc.lines.iter().any(|l| {
            l.bg.is_some() || l.bg_words.as_ref().is_some_and(|w| !w.is_empty())
        });
    let texts: Vec<String> = doc.lines.iter().map(|l| l.text.clone()).collect();
    Verified {
        word: Some(doc.has_word_level),
        trans: Some(doc.has_translation),
        bg: Some(has_bg),
        lines: Some(doc.lines.len() as i64),
        timeline: Some(true),
        first_ms: Some(first_ms),
        foreign: Some(has_foreign_lyrics(&texts)),
        script: crate::crosslang::detect_lyrics_script(&texts).map(str::to_string),
    }
}

fn raw_lyrics(result: &ProviderResult) -> RawLyrics {
    RawLyrics {
        raw: result.raw.clone(),
        translation_list: result.translation_list.clone(),
        romanization_list: result.romanization_list.clone(),
        translation_lrc: result.translation_lrc.clone(),
        roma_lrc: result.roma_lrc.clone(),
        reference: Some(result.reference.clone()),
    }
}

/// Any of the three timeline shapes the four providers emit: LRC, QRC, TTML.
fn has_timeline(raw: &str) -> bool {
    static LRC: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"\[\d{1,3}:\d{1,2}").expect("lrc timing"));
    static QRC: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r"\[\d+,\d+\]").expect("qrc timing"));
    static TTML: std::sync::LazyLock<regex::Regex> =
        std::sync::LazyLock::new(|| regex::Regex::new(r#"<p\b[^>]*\bbegin\s*=\s*"[\d:]"#).expect("ttml timing"));
    LRC.is_match(raw) || QRC.is_match(raw) || TTML.is_match(raw)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn timeline_gate_accepts_all_three_shapes() {
        assert!(has_timeline("[00:12.34]hello"));
        assert!(has_timeline("[1234,567]hello(0,100)"));
        assert!(has_timeline("<p begin=\"1.5s\" end=\"3s\">hi</p>"));
        assert!(!has_timeline("just some plain text"));
    }

    #[test]
    fn only_definitive_failures_remove_a_candidate() {
        // The reference list is narrow: 没有…歌词 / 无歌词 / 未找到 / 找不到 /
        // 不存在 / 解密失败 / …. A provider saying "未提供此曲目的歌词" does
        // *not* match it, so in the shipped app that answer leaves the row in
        // the panel as unverified instead of deleting it. The port keeps that
        // quirk: tightening the regex here would drop candidates the reference
        // still shows, and the two stores would diverge.
        assert!(!is_definitive("酷狗音乐未提供此曲目的歌词"));
        assert!(is_definitive("未找到这首歌的歌词"));
        assert!(is_definitive("QQ 音乐歌词解密失败"));
        assert!(!is_definitive("请求超时"));
        assert!(!is_definitive("connection reset by peer"));
    }

    #[test]
    fn timeout_is_recognised_in_both_spellings() {
        assert!(is_timeout("探测超时"));
        assert!(is_timeout("operation timeout"));
        assert!(!is_timeout("HTTP 503"));
    }

    #[test]
    fn trim_idle_caches_drops_transient_buffers_but_preserves_source_memory() {
        let dir = std::env::temp_dir().join(format!("oly-svc-trim-{}", std::process::id()));
        let svc = LyricsService::with_sources(
            &dir,
            Arc::new(|| serde_json::json!({})),
            Arc::new(|_| {}),
            Vec::new(),
        );
        LyricsService::lock(&svc.lyric_responses).insert(
            "k".into(),
            LyricHit {
                value: ProviderResult::default(),
                at_ms: now_ms(),
                bytes: 512,
            },
        );
        svc.lyric_bytes.store(512, Ordering::SeqCst);
        LyricsService::lock(&svc.last_chosen_docs).insert(
            "k".into(),
            (1, "qq".into(), "id".into(), serde_json::json!({"ok": true})),
        );
        LyricsService::lock(&svc.search_states).insert("k".into(), SearchState::default());
        LyricsService::lock(&svc.source_memory).insert(
            "keep".into(),
            MemoryEntry {
                source: "qq".into(),
                cand: None,
                at_ms: now_ms(),
                auto_pick: false,
                promoted: false,
                track_duration_ms: None,
            },
        );

        svc.trim_idle_caches();
        assert!(LyricsService::lock(&svc.lyric_responses).is_empty());
        assert_eq!(svc.lyric_bytes.load(Ordering::SeqCst), 0);
        assert!(LyricsService::lock(&svc.last_chosen_docs).is_empty());
        assert!(LyricsService::lock(&svc.search_states).is_empty());
        assert!(LyricsService::lock(&svc.source_memory).contains_key("keep"));
    }
}

#[cfg(test)] mod request_budget_tests {
 use super::*;
 struct Capture(Mutex<Vec<u64>>);
 impl Transport for Capture {fn send(&self,r:&HttpRequest)->Result<HttpResponse,HttpError>{self.0.lock().unwrap().push(r.timeout_ms);Ok(HttpResponse::default())}}
 #[test] fn provider_requests_share_deadline_and_stop_on_epoch_change() {
  let inner=Capture(Mutex::new(Vec::new()));let epoch=AtomicU64::new(3);
  let limited=BudgetTransport::new(&inner,100,3,&epoch);
  limited.send(&HttpRequest::get("https://example.invalid",12000)).unwrap();
  assert!(inner.0.lock().unwrap()[0]<=100);
  epoch.store(4,Ordering::SeqCst);assert!(matches!(limited.send(&HttpRequest::default()),Err(HttpError::Timeout)));
  assert_eq!(inner.0.lock().unwrap().len(),1);
 }
}
