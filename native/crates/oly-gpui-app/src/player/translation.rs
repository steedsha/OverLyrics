//! Bounded background smart translation. Results only patch missing translations;
//! provider text, word timing and the current lyric animation remain untouched.
use std::{
    collections::{HashMap, hash_map::DefaultHasher},
    fs,
    hash::{Hash, Hasher},
    path::{Path, PathBuf},
    sync::{
        Arc, Condvar, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    thread,
    time::{SystemTime, UNIX_EPOCH},
};

use oly_contracts::{
    config::{TranslationConfig, is_translation_enabled, translation_settings},
    lyrics::LyricDoc,
};
use oly_engine::{
    net::{HttpError, HttpRequest, HttpResponse, Transport},
    translate::needs_translation,
    translate_net::{self, Engine, TranslateOptions},
};
use oly_platform_win::http::NativeHttp;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

const TRANSLATION_DISK_CACHE_LIMIT_BYTES: u64 = 20 * 1024 * 1024;
const TIER_FREE: &str = "free";
const TIER_AI: &str = "ai";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct TranslationPatch {
    pub line_index: usize,
    pub is_bg: bool,
    /// Guard against applying a result to a different version's row.
    pub original_text: String,
    pub translation: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct CachedTranslationFile {
    preference_key: String,
    target: String,
    tier: String,
    patches: Vec<TranslationPatch>,
}

/// Maps engine mode to its persistent cache tier (`free` vs `ai`), decoupled from
/// API keys and specific model names so key rotation never invalidates saved AI output.
pub fn engine_tier(engine: Engine) -> &'static str {
    match engine {
        Engine::Free => TIER_FREE,
        Engine::Ai | Engine::AiFirst => TIER_AI,
    }
}

pub(super) fn fnv1a64(parts: &[&[u8]]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for part in parts {
        for &b in *part {
            hash ^= b as u64;
            hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
        }
    }
    hash
}

fn translation_disk_path(dir: &Path, preference_key: &str, target: &str, tier: &str) -> PathBuf {
    let h1 = fnv1a64(&[
        preference_key.as_bytes(),
        b"\x01",
        target.as_bytes(),
        b"\x01",
        tier.as_bytes(),
    ]);
    let h2 = fnv1a64(&[
        tier.as_bytes(),
        b"\x02",
        target.as_bytes(),
        b"\x02",
        preference_key.as_bytes(),
    ]);
    dir.join(format!("{h1:016x}{h2:016x}.json"))
}

fn load_disk_patches(
    dir: &Path,
    preference_key: &str,
    target: &str,
    tier: &str,
) -> Option<Vec<TranslationPatch>> {
    if preference_key.trim().is_empty() {
        return None;
    }
    let path = translation_disk_path(dir, preference_key, target, tier);
    let text = fs::read_to_string(&path).ok()?;
    let parsed: CachedTranslationFile = serde_json::from_str(&text).ok()?;
    if parsed.preference_key != preference_key || parsed.target != target || parsed.tier != tier {
        return None;
    }
    if let Ok(meta) = fs::metadata(&path) {
        let needs_touch = meta
            .modified()
            .ok()
            .and_then(|t| SystemTime::now().duration_since(t).ok())
            .is_none_or(|age| age.as_secs() >= 600);
        if needs_touch {
            if let Ok(file) = fs::OpenOptions::new().write(true).open(&path) {
                let _ = file.set_modified(SystemTime::now());
            }
        }
    }
    Some(parsed.patches)
}

fn save_disk_patches(
    dir: &Path,
    preference_key: &str,
    target: &str,
    tier: &str,
    patches: &[TranslationPatch],
    limit_bytes: u64,
) -> bool {
    if preference_key.trim().is_empty() || patches.is_empty() {
        return false;
    }
    if fs::create_dir_all(dir).is_err() {
        return false;
    }
    let payload = CachedTranslationFile {
        preference_key: preference_key.to_string(),
        target: target.to_string(),
        tier: tier.to_string(),
        patches: patches.to_vec(),
    };
    let Ok(bytes) = serde_json::to_vec(&payload) else {
        return false;
    };
    let path = translation_disk_path(dir, preference_key, target, tier);
    let base = path.file_name().and_then(|s| s.to_str()).unwrap_or("trans");
    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    let tmp = dir.join(format!("{base}.{}.{seq}.tmp", std::process::id()));
    if fs::write(&tmp, bytes).is_err() {
        return false;
    }
    if fs::rename(&tmp, &path).is_err() {
        let _ = fs::remove_file(&tmp);
        return false;
    }
    enforce_translation_cache_budget(dir, limit_bytes);
    true
}

/// Removes persisted translation files for `(preference_key, target)` across both
/// `free` and `ai` tiers so a right-click clear always resets cleanly.
pub fn delete_disk_cache_for(dir: &Path, preference_key: &str, target: &str) -> usize {
    if preference_key.trim().is_empty() {
        return 0;
    }
    let mut removed = 0;
    for tier in [TIER_FREE, TIER_AI] {
        let path = translation_disk_path(dir, preference_key, target, tier);
        if fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}

fn enforce_translation_cache_budget(dir: &Path, limit_bytes: u64) {
    static PRUNE_WRITES: AtomicU64 = AtomicU64::new(0);
    let n = PRUNE_WRITES.fetch_add(1, Ordering::Relaxed);
    if limit_bytes >= 1024 * 1024 && n % 16 != 0 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let now = SystemTime::now();
    let mut files: Vec<(SystemTime, u64, PathBuf)> = Vec::new();
    let mut total: u64 = 0;
    for entry in entries.flatten() {
        let path = entry.path();
        let ext = path.extension().and_then(|e| e.to_str());
        if ext == Some("tmp") {
            let stale = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| now.duration_since(t).ok())
                .is_some_and(|age| age.as_secs() >= 60);
            if stale {
                let _ = fs::remove_file(&path);
            }
            continue;
        }
        if ext != Some("json") {
            continue;
        }
        let Ok(meta) = entry.metadata() else {
            continue;
        };
        if !meta.is_file() {
            continue;
        }
        let size = meta.len();
        let mtime = meta.modified().unwrap_or(UNIX_EPOCH);
        total = total.saturating_add(size);
        files.push((mtime, size, path));
    }
    if total > limit_bytes {
        files.sort_by_key(|(mtime, _, _)| *mtime);
        for (_, size, path) in files {
            if total <= limit_bytes {
                break;
            }
            if fs::remove_file(&path).is_ok() {
                total = total.saturating_sub(size);
            }
        }
    }
}

fn match_cached_rows(
    rows: &[(usize, bool, String)],
    cached: &[TranslationPatch],
) -> Vec<String> {
    let mut exact: HashMap<(usize, bool, &str), &str> = HashMap::with_capacity(cached.len());
    let mut by_text: HashMap<(bool, &str), &str> = HashMap::with_capacity(cached.len());
    for p in cached {
        if p.translation.trim().is_empty() {
            continue;
        }
        exact.insert((p.line_index, p.is_bg, p.original_text.as_str()), p.translation.as_str());
        by_text
            .entry((p.is_bg, p.original_text.as_str()))
            .or_insert(p.translation.as_str());
    }
    rows.iter()
        .map(|(line_index, is_bg, text)| {
            exact
                .get(&(*line_index, *is_bg, text.as_str()))
                .or_else(|| by_text.get(&(*is_bg, text.as_str())))
                .copied()
                .unwrap_or_default()
                .to_string()
        })
        .collect()
}

#[derive(Clone, Debug)]
pub struct TranslationResult {
    pub generation: u64,
    pub identity: String,
    pub epoch: u64,
    pub patches: Vec<TranslationPatch>,
    /// Populated when translation produced no rows and the engine reported an error.
    pub error: Option<String>,
}

pub fn translation_enabled(config: &Value, preference_key: &str) -> bool {
    is_translation_enabled(config, preference_key)
}

/// Use the existing curated AI resolver: it validates model/endpoint and only
/// forwards the key to the provider to which it belongs.
pub fn translate_options(config: &Value, doc: &LyricDoc) -> TranslateOptions {
    let lyrics = config.get("lyrics").unwrap_or(&Value::Null);
    let string = |key: &str| lyrics.get(key).and_then(Value::as_str).map(str::to_owned);
    let settings = translation_settings(&TranslationConfig {
        ai_preset: string("aiPreset"),
        ai_model: string("aiModel"),
        ai_key: string("aiKey"),
        translate_target: string("translateTarget"),
        ai_base_url: string("aiBaseUrl"),
        libre_url: string("libreUrl"),
    });
    let engine = Engine::parse(lyrics.get("translateEngine").and_then(Value::as_str).unwrap_or("free"));
    let libre_url = string("libreUrl").filter(|url| translate_net::libre_url_ok(url));
    TranslateOptions {
        engine,
        target: settings.target.to_string(),
        budget_ms: if engine == Engine::Free { translate_net::FREE_BUDGET_MS } else { translate_net::AI_BUDGET_MS },
        libre_url,
        ai: (engine != Engine::Free).then_some(settings.ai),
        ai_fallback: lyrics.get("aiFallback").and_then(Value::as_bool) != Some(false),
        song: json!({"title": doc.title, "artist": doc.artist, "artists": doc.artists, "album": doc.album}),
    }
}

/// Only foreign rows (main and harmony/bg) with no provider-supplied translation are eligible.
pub fn missing_translation_lines(doc: &LyricDoc) -> Vec<(usize, bool, String)> {
    if doc.instrumental { return Vec::new(); }
    let mut out = Vec::new();
    for (index, line) in doc.lines.iter().enumerate() {
        if line.trans.trim().is_empty() && needs_translation(&line.text) {
            out.push((index, false, line.text.clone()));
        }
        if let Some(bg_text) = line.bg.as_ref().and_then(|b| b.harmony_text()) {
            let bg_trans = line.bg_trans.as_deref().unwrap_or("");
            if bg_trans.trim().is_empty() && needs_translation(bg_text) {
                out.push((index, true, bg_text.to_string()));
            }
        }
    }
    out
}

/// Safe to apply directly to the installed document; no full document install
/// or clock/animation reset is needed. Returns the number of changed rows.
pub fn apply_patches(doc: &mut LyricDoc, patches: &[TranslationPatch]) -> usize {
    let mut changed = 0;
    for patch in patches {
        if let Some(line) = doc.lines.get_mut(patch.line_index) {
            if patch.is_bg {
                let matches_bg = line
                    .bg
                    .as_ref()
                    .and_then(|b| b.harmony_text())
                    .is_some_and(|t| t == patch.original_text);
                let empty_trans = line.bg_trans.as_deref().unwrap_or("").trim().is_empty();
                if matches_bg && empty_trans && !patch.translation.trim().is_empty() {
                    line.bg_trans = Some(patch.translation.clone());
                    changed += 1;
                }
            } else if line.text == patch.original_text && line.trans.trim().is_empty() && !patch.translation.trim().is_empty() {
                line.trans = patch.translation.clone();
                changed += 1;
            }
        }
    }
    changed
}

struct Job {
    generation: u64,
    identity: String,
    preference_key: String,
    epoch: u64,
    cache_key: u64,
    rows: Vec<(usize, bool, String)>,
    options: TranslateOptions,
}

#[derive(Default)]
struct State {
    epoch: u64,
    /// Includes generation, document identity, text and configuration. This also
    /// suppresses duplicate requests while the same result is being displayed.
    desired: Option<u64>,
    pending: Option<Job>,
    result: Option<TranslationResult>,
    clear_prefs: Vec<String>,
    clear_all_mem: bool,
    stopped: bool,
}

impl State {
    fn invalidate(&mut self) {
        self.epoch = self.epoch.wrapping_add(1);
        self.pending = None;
        self.result = None;
    }
    fn accepts(&self, epoch: u64) -> bool { !self.stopped && self.epoch == epoch }
    fn publish(&mut self, result: TranslationResult) {
        if self.accepts(result.epoch) { self.result = Some(result); }
    }
}

type Shared = Arc<(Mutex<State>, Condvar)>;

/// One active request and one replaceable pending request. Calling `request`
/// every UI poll is safe: identical input does not restart network work.
pub struct TranslationWorker {
    shared: Shared,
    disk_cache_dir: Option<PathBuf>,
}

impl Default for TranslationWorker {
    fn default() -> Self { Self::new() }
}

impl TranslationWorker {
    pub fn new() -> Self {
        Self::new_with_cache_dir(None)
    }

    pub fn new_with_cache_dir(disk_cache_dir: Option<PathBuf>) -> Self {
        let shared = Arc::new((Mutex::new(State::default()), Condvar::new()));
        let worker = Arc::clone(&shared);
        let worker_dir = disk_cache_dir.clone();
        thread::Builder::new()
            .name("lyric-translation".into())
            .spawn(move || run(worker, worker_dir))
            .expect("translation worker thread");
        Self { shared, disk_cache_dir }
    }

    /// `identity` must identify the installed source/version. `preference_key`
    /// is config::candidate_translation_key(track_key, source, id), which intentionally
    /// differs from the source/version identity. Calling this after any config
    /// edit also fences results that were started with the old settings.
    pub fn request(&self, generation: u64, identity: String, preference_key: String, doc: LyricDoc, config: Value) {
        let rows = missing_translation_lines(&doc);
        let options = translate_options(&config, &doc);
        let cache_key = translation_cache_key(&rows, &options);
        let mut hasher = DefaultHasher::new();
        generation.hash(&mut hasher);
        identity.hash(&mut hasher);
        preference_key.hash(&mut hasher);
        cache_key.hash(&mut hasher);
        // Include preference/config changes even when their resolved engine is
        // unchanged: disable + re-enable must never revive an older result.
        config.to_string().hash(&mut hasher);
        let desired = hasher.finish();
        let enabled = translation_enabled(&config, &preference_key);
        let (lock, wake) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        if state.desired == Some(desired) { return; }
        state.invalidate();
        state.desired = Some(desired);
        if enabled && !rows.is_empty() {
            state.pending = Some(Job { generation, identity, preference_key, epoch: state.epoch, cache_key, rows, options });
        }
        wake.notify_one();
    }

    /// Clears both on-disk (free + ai tiers) and in-memory caches for one
    /// `(preference_key, target)` and fences any in-flight job.
    pub fn clear_preference(&self, preference_key: &str, target: &str) {
        if let Some(dir) = self.disk_cache_dir.as_deref() {
            delete_disk_cache_for(dir, preference_key, target);
        }
        let (lock, wake) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        state.invalidate();
        state.desired = None;
        if !preference_key.trim().is_empty() {
            state.clear_prefs.push(preference_key.to_string());
        }
        wake.notify_one();
    }

    /// Drops all in-memory cached translations (used after global cache clear).
    pub fn clear_all_memory(&self) {
        let (lock, wake) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        state.invalidate();
        state.desired = None;
        state.clear_all_mem = true;
        wake.notify_one();
    }

    /// Call immediately when translation is disabled or the track/version is
    /// replaced, before polling results. In-flight HTTP cannot be aborted by
    /// NativeHttp; the transport fences every subsequent request and result.
    pub fn cancel(&self) {
        let (lock, wake) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        state.invalidate();
        state.desired = None;
        wake.notify_one();
    }

    pub fn has_result(&self) -> bool {
        self.shared
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .result
            .is_some()
    }

    pub fn take(&self) -> Option<TranslationResult> {
        let mut state = self.shared.0.lock().unwrap_or_else(|e| e.into_inner());
        let result = state.result.take()?;
        state.accepts(result.epoch).then_some(result)
    }
}

impl Drop for TranslationWorker {
    fn drop(&mut self) {
        let (lock, wake) = &*self.shared;
        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
        state.invalidate();
        state.stopped = true;
        wake.notify_one();
        // Do not join a blocking HTTP request from the UI thread.
    }
}

/// Cache only translation input and effective engine options, never identity or
/// preference toggles. Keys are opaque hashes; API keys are never logged.
fn translation_cache_key(rows: &[(usize, bool, String)], options: &TranslateOptions) -> u64 {
    let mut hasher = DefaultHasher::new();
    rows.hash(&mut hasher);
    format!("{:?}", options.engine).hash(&mut hasher);
    options.target.hash(&mut hasher);
    options.libre_url.hash(&mut hasher);
    options.ai_fallback.hash(&mut hasher);
    options.song.to_string().hash(&mut hasher);
    if let Some(ai) = options.ai.as_ref() {
        ai.base_url.hash(&mut hasher);
        ai.model.hash(&mut hasher);
        ai.api_key.hash(&mut hasher);
        ai.request.to_string().hash(&mut hasher);
    }
    hasher.finish()
}

struct FencedTransport { shared: Shared, epoch: u64 }
impl Transport for FencedTransport {
    fn send(&self, request: &HttpRequest) -> Result<HttpResponse, HttpError> {
        if !self.shared.0.lock().unwrap_or_else(|e| e.into_inner()).accepts(self.epoch) {
            return Err(HttpError::Transport("translation cancelled".into()));
        }
        let response = NativeHttp.send(request);
        if !self.shared.0.lock().unwrap_or_else(|e| e.into_inner()).accepts(self.epoch) {
            return Err(HttpError::Transport("translation cancelled".into()));
        }
        response
    }
}

fn run(shared: Shared, disk_cache_dir: Option<PathBuf>) {
    let mut cache: HashMap<u64, (String, Vec<String>)> = HashMap::new();
    loop {
        let (job, clear_all, clear_prefs) = {
            let (lock, wake) = &*shared;
            let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
            while !state.stopped
                && state.pending.is_none()
                && !state.clear_all_mem
                && state.clear_prefs.is_empty()
            {
                state = wake.wait(state).unwrap_or_else(|e| e.into_inner());
            }
            if state.stopped { return; }
            let clear_all = std::mem::take(&mut state.clear_all_mem);
            let clear_prefs = std::mem::take(&mut state.clear_prefs);
            let job = state.pending.take();
            (job, clear_all, clear_prefs)
        };
        if clear_all {
            cache.clear();
        } else if !clear_prefs.is_empty() {
            cache.retain(|_, (pref, _)| !clear_prefs.contains(pref));
        }
        let Some(job) = job else { continue; };
        if !shared.0.lock().unwrap_or_else(|e| e.into_inner()).accepts(job.epoch) { continue; }
        let tier = engine_tier(job.options.engine);
        let (translated, error) = if let Some((_, cached)) = cache.get(&job.cache_key) {
            (cached.clone(), None)
        } else {
            let mut resolved = vec![String::new(); job.rows.len()];
            let mut disk_matched = 0usize;
            if let Some(dir) = disk_cache_dir.as_deref() {
                if let Some(disk_patches) =
                    load_disk_patches(dir, &job.preference_key, &job.options.target, tier)
                {
                    let matched = match_cached_rows(&job.rows, &disk_patches);
                    disk_matched = matched.iter().filter(|s| !s.trim().is_empty()).count();
                    resolved = matched;
                }
            }
            let missing_slots: Vec<usize> = resolved
                .iter()
                .enumerate()
                .filter_map(|(i, s)| s.trim().is_empty().then_some(i))
                .collect();
            let mut err = None;
            let mut newly_filled = false;
            if !missing_slots.is_empty() {
                let texts: Vec<String> = missing_slots
                    .iter()
                    .map(|&i| job.rows[i].2.clone())
                    .collect();
                let transport = FencedTransport { shared: Arc::clone(&shared), epoch: job.epoch };
                let outcome = translate_net::translate_lines(&transport, &texts, &job.options);
                if !shared.0.lock().unwrap_or_else(|e| e.into_inner()).accepts(job.epoch) { continue; }
                for (&slot, line) in missing_slots.iter().zip(outcome.lines) {
                    if !line.trim().is_empty() {
                        resolved[slot] = line;
                        newly_filled = true;
                    }
                }
                if !newly_filled && disk_matched == 0 && !outcome.errors.is_empty() {
                    err = Some(outcome.errors[0].clone());
                }
            }
            let any_filled = disk_matched > 0 || newly_filled;
            // Cache only useful responses. Failed jobs remain deduplicated until
            // inputs change or cancel()/clear_preference() explicitly requests a retry.
            if any_filled {
                if cache.len() >= 32 { cache.clear(); }
                cache.insert(job.cache_key, (job.preference_key.clone(), resolved.clone()));
            }
            if newly_filled {
                if let Some(dir) = disk_cache_dir.as_deref() {
                    let to_save: Vec<TranslationPatch> = job
                        .rows
                        .iter()
                        .zip(&resolved)
                        .filter_map(|((line_index, is_bg, original_text), translation)| {
                            (!translation.trim().is_empty()).then(|| TranslationPatch {
                                line_index: *line_index,
                                is_bg: *is_bg,
                                original_text: original_text.clone(),
                                translation: translation.clone(),
                            })
                        })
                        .collect();
                    save_disk_patches(
                        dir,
                        &job.preference_key,
                        &job.options.target,
                        tier,
                        &to_save,
                        TRANSLATION_DISK_CACHE_LIMIT_BYTES,
                    );
                }
            }
            (resolved, err)
        };
        let patches = job.rows.into_iter().zip(translated).filter_map(|((line_index, is_bg, original_text), translation)| {
            (!translation.trim().is_empty()).then_some(TranslationPatch { line_index, is_bg, original_text, translation })
        }).collect();
        shared.0.lock().unwrap_or_else(|e| e.into_inner()).publish(TranslationResult {
            generation: job.generation, identity: job.identity, epoch: job.epoch, patches, error,
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oly_contracts::{config::source_translation_key, lyrics::{LyricLine, Word}};

    fn document() -> LyricDoc {
        LyricDoc { title: "Song".into(), lines: vec![
            LyricLine { text: "Hello world".into(), trans: "已有译文".into(), ..Default::default() },
            LyricLine { text: "The night is young".into(), start: Some(42), words: vec![Word { text: "The".into(), start: Some(42), end: Some(99) }], ..Default::default() },
            LyricLine { text: "晴天".into(), ..Default::default() },
            LyricLine { text: "♪".into(), ..Default::default() },
        ], ..Default::default() }
    }

    #[test]
    fn missing_foreign_rows_preserve_provider_translation_and_word_timing() {
        let mut doc = document();
        assert_eq!(missing_translation_lines(&doc), vec![(1, false, "The night is young".into())]);
        let words = doc.lines[1].words.clone();
        let patches = vec![
            TranslationPatch { line_index: 0, is_bg: false, original_text: doc.lines[0].text.clone(), translation: "replace".into() },
            TranslationPatch { line_index: 1, is_bg: false, original_text: doc.lines[1].text.clone(), translation: "夜正年轻".into() },
        ];
        assert_eq!(apply_patches(&mut doc, &patches), 1);
        assert_eq!(doc.lines[0].trans, "已有译文");
        assert_eq!(doc.lines[1].start, Some(42));
        assert_eq!(doc.lines[1].words, words);
        doc.lines[1].trans.clear();
        doc.lines[1].text = "Different version".into();
        assert_eq!(apply_patches(&mut doc, &patches), 0);
    }

    #[test]
    fn preferences_use_original_song_source_key_and_literal_boolean() {
        let key = source_translation_key("track-key", " QQ ");
        let mut config = json!({"lyrics":{"autoTranslate":false,"translationOverrides":{}}});
        config["lyrics"]["translationOverrides"][&key] = json!(true);
        assert!(translation_enabled(&config, &key));
        config["lyrics"]["translationOverrides"][&key] = json!(false);
        config["lyrics"]["autoTranslate"] = json!(true);
        assert!(!translation_enabled(&config, &key));
        config["lyrics"]["translationOverrides"][&key] = json!("false");
        assert!(translation_enabled(&config, &key));
    }

    #[test]
    fn options_resolve_ai_target_libre_and_fallback() {
        let config = json!({"lyrics":{"translateEngine":"ai-first","translateTarget":"ja","aiPreset":"deepseek","aiKey":"secret","libreUrl":"https://libre.example","aiFallback":false}});
        let options = translate_options(&config, &document());
        assert_eq!(options.engine, Engine::AiFirst);
        assert_eq!(options.target, "ja");
        assert_eq!(options.ai.as_ref().unwrap().api_key, "secret");
        assert_eq!(options.libre_url.as_deref(), Some("https://libre.example"));
        assert!(!options.ai_fallback);
        let free = translate_options(&json!({"lyrics":{"libreUrl":"file:///tmp"}}), &document());
        assert_eq!(free.engine, Engine::Free);
        assert!(free.ai.is_none());
        assert!(free.libre_url.is_none());
    }

    #[test]
    fn config_and_document_changes_produce_different_cache_keys() {
        let doc = document();
        let rows = missing_translation_lines(&doc);
        let a = translate_options(&json!({}), &doc);
        let b = translate_options(&json!({"lyrics":{"translateTarget":"ja"}}), &doc);
        assert_ne!(translation_cache_key(&rows, &a), translation_cache_key(&rows, &b));
        assert_ne!(translation_cache_key(&rows, &a), translation_cache_key(&[(1, false, "Another line".into())], &a));
    }

    #[test]
    fn harmony_bg_lines_are_collected_and_patched() {
        use oly_contracts::lyrics::BgField;
        let mut doc = LyricDoc {
            lines: vec![LyricLine {
                text: "Main line".into(),
                trans: "主句译文".into(),
                bg: Some(BgField::Text("I am waiting for you".into())),
                bg_trans: None,
                ..Default::default()
            }],
            ..Default::default()
        };
        assert_eq!(missing_translation_lines(&doc), vec![(0, true, "I am waiting for you".into())]);
        let applied = apply_patches(&mut doc, &[TranslationPatch {
            line_index: 0,
            is_bg: true,
            original_text: "I am waiting for you".into(),
            translation: "我在等你".into(),
        }]);
        assert_eq!(applied, 1);
        assert_eq!(doc.lines[0].bg_trans.as_deref(), Some("我在等你"));
    }

    #[test]
    fn latest_epoch_rejects_old_generation_identity_and_disable_results() {
        let mut state = State::default();
        let stale = TranslationResult { generation: 1, identity: "qq:old".into(), epoch: state.epoch, patches: vec![], error: None };
        state.invalidate(); // New generation, source/version, config edit, or disable.
        state.publish(stale);
        assert!(state.result.is_none());
        let latest = TranslationResult { generation: 2, identity: "netease:new".into(), epoch: state.epoch, patches: vec![], error: None };
        state.publish(latest);
        assert_eq!(state.result.as_ref().unwrap().identity, "netease:new");
        state.invalidate();
        assert!(state.result.is_none());
        assert!(!state.accepts(state.epoch.wrapping_sub(1)));
        state.stopped = true;
        assert!(!state.accepts(state.epoch));
    }

    #[test]
    fn disk_cache_separates_free_and_ai_tiers_and_clear_removes_both() {
        let dir = std::env::temp_dir().join(format!("oly-trans-cache-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        let pref = r#"["track-a","qq","123"]"#;
        let free_patches = vec![TranslationPatch {
            line_index: 1,
            is_bg: false,
            original_text: "The night is young".into(),
            translation: "夜晚还很年轻".into(),
        }];
        let ai_patches = vec![TranslationPatch {
            line_index: 1,
            is_bg: false,
            original_text: "The night is young".into(),
            translation: "夜色正浓".into(),
        }];

        assert!(save_disk_patches(&dir, pref, "zh-CHS", engine_tier(Engine::Free), &free_patches, 1024 * 1024));
        assert!(save_disk_patches(&dir, pref, "zh-CHS", engine_tier(Engine::Ai), &ai_patches, 1024 * 1024));

        // Free and AI tiers remain isolated; AiFirst shares the AI tier.
        assert_eq!(load_disk_patches(&dir, pref, "zh-CHS", engine_tier(Engine::Free)), Some(free_patches));
        assert_eq!(load_disk_patches(&dir, pref, "zh-CHS", engine_tier(Engine::AiFirst)), Some(ai_patches));
        assert_eq!(load_disk_patches(&dir, pref, "ja", engine_tier(Engine::Ai)), None);

        // Right-click clear removes both free and ai tiers for the current target.
        assert_eq!(delete_disk_cache_for(&dir, pref, "zh-CHS"), 2);
        assert_eq!(load_disk_patches(&dir, pref, "zh-CHS", engine_tier(Engine::Free)), None);
        assert_eq!(load_disk_patches(&dir, pref, "zh-CHS", engine_tier(Engine::Ai)), None);

        let _ = fs::remove_dir_all(&dir);
    }
}
