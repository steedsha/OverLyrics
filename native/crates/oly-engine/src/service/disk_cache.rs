use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::strings::track_key;
use crate::types::{Candidate, Track};

use super::{CacheEntry, LyricsService, MemoryEntry, SEARCH_CACHE_MAX, SOURCE_MEMORY_MAX, now_ms};

impl LyricsService {
    // -------------------------------------------------------- source memory ---

    fn memory_path(&self) -> PathBuf {
        self.data_dir.join("source-memory.json")
    }

    pub fn load_source_memory(&self) -> usize {
        let Ok(text) = std::fs::read_to_string(self.memory_path()) else {
            return 0;
        };
        let Ok(value) = serde_json::from_str::<Value>(&text) else {
            return 0;
        };
        let Some(object) = value.as_object() else {
            return 0;
        };
        let mut memory = Self::lock(&self.source_memory);
        for (key, entry) in object {
            let Some(source) = entry.get("source").and_then(Value::as_str) else {
                continue;
            };
            let cand = entry.get("cand").and_then(|cand| serde_json::from_value::<Candidate>(cand.clone()).ok());
            memory.insert(
                key.clone(),
                MemoryEntry {
                    source: source.to_string(),
                    cand,
                    at_ms: entry.get("at").and_then(Value::as_i64).unwrap_or(0),
                    auto_pick: entry.get("auto").and_then(Value::as_bool).unwrap_or(false),
                    promoted: entry.get("promoted").and_then(Value::as_bool).unwrap_or(false),
                    track_duration_ms: entry
                        .get("trackDurationMs")
                        .and_then(Value::as_f64)
                        .filter(|d| d.is_finite() && *d > 0.0),
                },
            );
        }
        memory.len()
    }

    /// Only manual picks are written: an automatic pick is a session-local
    /// decision, and persisting it would make a mediocre first answer stick.
    pub fn save_source_memory(&self) {
        // Lock ordering: always `source_memory_write_lock` -> `source_memory` to avoid AB-BA
        // deadlocks while guaranteeing on-disk snapshots never race or reorder.
        let _file_guard = Self::lock(&self.source_memory_write_lock);
        let text = {
            let memory = Self::lock(&self.source_memory);
            let manual: BTreeMap<&String, Value> = memory
                .iter()
                .filter(|(_, entry)| !entry.auto_pick)
                .map(|(key, entry)| {
                    let mut obj = serde_json::json!({
                        "source": entry.source,
                        "cand": entry.cand,
                        "at": entry.at_ms,
                    });
                    if let Some(map) = obj.as_object_mut() {
                        if entry.promoted {
                            map.insert("promoted".to_string(), Value::Bool(true));
                        }
                        if let Some(dur) = entry.track_duration_ms.filter(|d| d.is_finite() && *d > 0.0) {
                            map.insert("trackDurationMs".to_string(), serde_json::json!(dur));
                        }
                    }
                    (key, obj)
                })
                .collect();
            let Ok(text) = serde_json::to_string(&manual) else {
                return;
            };
            text
        };
        let _ = std::fs::create_dir_all(&self.data_dir);
        let dest = self.memory_path();
        let tmp = unique_tmp_path(&self.data_dir, "source-memory.json");
        if std::fs::write(&tmp, text).is_ok() {
            if std::fs::rename(&tmp, &dest).is_err() {
                let _ = std::fs::remove_file(&tmp);
            }
        }
    }

    pub fn remembered_source(&self, track: &Track) -> Option<(String, Option<Candidate>)> {
        let memory = Self::lock(&self.source_memory);
        memory
            .get(&track_key(track))
            .map(|entry| (entry.source.clone(), entry.cand.clone()))
    }

    pub fn remembered_manual_source(&self, track: &Track) -> Option<(String, Option<Candidate>)> {
        self.remembered_preference(track)
            .map(|(source, cand, _)| (source, cand))
    }

    /// Returns `(source, candidate, explicit_manual)` for a remembered entry that
    /// is duration-compatible with `track`. `explicit_manual` is `false` for
    /// auto-picks persisted via 50%-playback promotion so online arbitration can
    /// still upgrade them when a better version becomes available.
    pub fn remembered_preference(&self, track: &Track) -> Option<(String, Option<Candidate>, bool)> {
        Self::lock(&self.source_memory)
            .get(&track_key(track))
            .filter(|entry| !entry.auto_pick && memory_matches_track(entry, track))
            .map(|entry| (entry.source.clone(), entry.cand.clone(), !entry.promoted))
    }

    /// Promote a session-local automatic pick to a persisted preference once the
    /// listener has played normally past half the song, and persist its lyric
    /// document into the bounded on-disk cache.
    pub fn promote_source_memory(&self, track: &Track, source_id: &str, id: &str) -> bool {
        let key = track_key(track);
        let threshold = self.threshold();
        let eligible = {
            let memory = Self::lock(&self.source_memory);
            memory.get(&key).is_none_or(|entry| {
                entry.cand.as_ref().is_none_or(|c| {
                    let dur_ok = match (
                        track.duration_ms.filter(|d| d.is_finite() && *d > 0.0),
                        c.resolved_duration_ms(),
                    ) {
                        (Some(song_ms), Some(cand_ms)) => (cand_ms - song_ms).abs() <= 8000.0,
                        _ => true,
                    };
                    let pct_ok = c.rescue == Some(true)
                        || c.match_info
                            .map(|m| m.percent)
                            .or(c.percent)
                            .filter(|p| p.is_finite())
                            .is_none_or(|p| p >= threshold);
                    dur_ok && pct_ok
                })
            })
        };
        if !eligible {
            return false;
        }
        let doc_saved = self.save_cached_doc_for(&key, source_id, id);
        let promoted = {
            let mut memory = Self::lock(&self.source_memory);
            let Some(entry) = memory.get_mut(&key) else {
                return doc_saved;
            };
            if entry.source != source_id || entry.cand.as_ref().is_some_and(|c| c.id != id) {
                return doc_saved;
            }
            if !entry.auto_pick {
                return doc_saved;
            }
            entry.auto_pick = false;
            entry.promoted = true;
            entry.track_duration_ms = track.duration_ms.filter(|d| d.is_finite() && *d > 0.0);
            entry.at_ms = now_ms();
            true
        };
        if promoted {
            self.save_source_memory();
            (self.log)(&format!("自动选择已转正落盘：[{}] {source_id} key={key}", track.title));
        }
        promoted || doc_saved
    }

    fn doc_cache_dir(&self) -> PathBuf {
        self.data_dir.join("lyrics-cache")
    }

    fn doc_cache_limit_bytes(&self) -> u64 {
        let cfg = (self.config)();
        let mb = cfg
            .get("lyrics")
            .and_then(|l| l.get("lyricsCacheMB"))
            .and_then(Value::as_f64)
            .unwrap_or(50.0)
            .clamp(10.0, 500.0);
        (mb * 1024.0 * 1024.0).round() as u64
    }

    fn doc_cache_path(&self, key: &str, source_id: &str, id: &str) -> PathBuf {
        doc_cache_path_in(&self.doc_cache_dir(), key, source_id, id)
    }

    fn track_cache_ref_path(&self, key: &str) -> PathBuf {
        track_cache_ref_path_in(&self.doc_cache_dir(), key)
    }

    /// Seeds an in-memory auto-pick entry when a `.ref` disk cache hit was
    /// reused without re-running `use_candidate`, so 50%-playback promotion can
    /// still graduate it without overwriting any persisted manual/promoted pick.
    pub fn seed_auto_pick_memory(&self, track: &Track, source_id: &str, cand: &Candidate) {
        let key = track_key(track);
        let mut memory = Self::lock(&self.source_memory);
        if memory.get(&key).is_some_and(|e| !e.auto_pick) {
            return;
        }
        memory.insert(
            key,
            MemoryEntry {
                source: source_id.to_string(),
                cand: Some(cand.clone()),
                at_ms: now_ms(),
                auto_pick: true,
                promoted: false,
                track_duration_ms: track.duration_ms.filter(|d| d.is_finite() && *d > 0.0),
            },
        );
        evict_memory(&mut memory);
    }

    /// Removes the `tk-*.ref` pointer for `track` and advances its cache write
    /// sequence so clearing source memory does not immediately flash back the
    /// previously chosen cached doc before online arbitration runs.
    pub fn forget_track_cache_ref(&self, track: &Track) {
        let key = track_key(track);
        let seq = self.doc_cache_seq.fetch_add(1, Ordering::SeqCst) + 1;
        Self::lock(&self.doc_cache_latest_seq).insert(key.clone(), seq);
        let _guard = Self::lock(&self.doc_cache_write_lock);
        let _ = std::fs::remove_file(self.track_cache_ref_path(&key));
    }

    pub(super) fn save_cached_doc_async(&self, key: String, source_id: String, id: String, doc: Value, sync: bool) {
        let dir = self.doc_cache_dir();
        let limit = self.doc_cache_limit_bytes();
        let seq = self.doc_cache_seq.fetch_add(1, Ordering::SeqCst) + 1;
        {
            let mut latest = Self::lock(&self.doc_cache_latest_seq);
            latest.insert(key.clone(), seq);
            if latest.len() > 256 {
                let oldest = latest
                    .iter()
                    .min_by_key(|(_, s)| **s)
                    .map(|(k, _)| k.clone());
                if let Some(oldest) = oldest {
                    latest.remove(&oldest);
                }
            }
        }
        let write_lock = self.doc_cache_write_lock.clone();
        let latest_seq = self.doc_cache_latest_seq.clone();
        let run = move || {
            let _guard = write_lock.lock().unwrap_or_else(|p| p.into_inner());
            let still_latest = latest_seq
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get(&key)
                .copied()
                .is_none_or(|cur| cur == seq);
            if !still_latest {
                return;
            }
            write_cached_doc_files(&dir, limit, &key, &source_id, &id, &doc);
        };
        if sync {
            run();
        } else if let Err(err) = std::thread::Builder::new()
            .name("lyric-cache-write".into())
            .spawn(run)
        {
            log::warn!("failed to spawn lyric cache writer thread: {err}");
        }
    }

    fn save_cached_doc_for(&self, key: &str, source_id: &str, id: &str) -> bool {
        let doc = {
            let docs = Self::lock(&self.last_chosen_docs);
            docs.get(key)
                .filter(|(_, s, doc_id, _)| s == source_id && doc_id == id)
                .map(|(_, _, _, doc)| doc.clone())
        };
        let Some(doc) = doc else {
            return false;
        };
        // Advance write sequence so any older queued `save_cached_doc_async` cannot clobber this write.
        let seq = self.doc_cache_seq.fetch_add(1, Ordering::SeqCst) + 1;
        {
            let mut latest = Self::lock(&self.doc_cache_latest_seq);
            latest.insert(key.to_string(), seq);
            if latest.len() > 256 {
                let oldest = latest
                    .iter()
                    .min_by_key(|(_, s)| **s)
                    .map(|(k, _)| k.clone());
                if let Some(oldest) = oldest {
                    latest.remove(&oldest);
                }
            }
        }
        let _guard = Self::lock(&self.doc_cache_write_lock);
        write_cached_doc_files(
            &self.doc_cache_dir(),
            self.doc_cache_limit_bytes(),
            key,
            source_id,
            id,
            &doc,
        )
    }

    /// O(1) lookup for the most recently cached lyric doc for `track`,
    /// regardless of whether it was auto-picked or manually selected.
    pub fn load_any_cached_doc(&self, track: &Track) -> Option<(String, String, Value)> {
        let key = track_key(track);
        let ref_path = self.track_cache_ref_path(&key);
        let text = std::fs::read_to_string(&ref_path).ok()?;
        let parsed: Value = serde_json::from_str(&text).ok()?;
        if parsed.get("trackKey").and_then(Value::as_str) != Some(key.as_str()) {
            return None;
        }
        let source = parsed.get("source").and_then(Value::as_str)?.to_string();
        let id = parsed.get("id").and_then(Value::as_str)?.to_string();
        let doc = self.load_cached_doc(track, &source, &id)?;
        Some((source, id, doc))
    }

    pub fn load_cached_doc(&self, track: &Track, source_id: &str, id: &str) -> Option<Value> {
        let key = track_key(track);
        let path = self.doc_cache_path(&key, source_id, id);
        let text = std::fs::read_to_string(&path).ok()?;
        let mut parsed: Value = serde_json::from_str(&text).ok()?;
        if parsed.get("trackKey").and_then(Value::as_str) != Some(key.as_str())
            || parsed.get("source").and_then(Value::as_str) != Some(source_id)
            || parsed.get("id").and_then(Value::as_str) != Some(id)
        {
            return None;
        }
        let doc = parsed.get_mut("doc").map(Value::take)?;
        // Refresh mtime only when older than 10 minutes to avoid redundant SSD writes on every play.
        if let Ok(meta) = std::fs::metadata(&path) {
            let needs_touch = meta
                .modified()
                .ok()
                .and_then(|t| SystemTime::now().duration_since(t).ok())
                .is_none_or(|age| age.as_secs() >= 600);
            if needs_touch {
                let _guard = Self::lock(&self.doc_cache_write_lock);
                if let Ok(file) = std::fs::OpenOptions::new().write(true).open(&path) {
                    let _ = file.set_modified(SystemTime::now());
                }
            }
        }
        Some(doc)
    }

    pub fn clear_source_memory(&self) -> usize {
        let _file_guard = Self::lock(&self.source_memory_write_lock);
        let mut memory = Self::lock(&self.source_memory);
        let count = memory.len();
        memory.clear();
        drop(memory);
        let _ = std::fs::create_dir_all(&self.data_dir);
        let dest = self.memory_path();
        let tmp = unique_tmp_path(&self.data_dir, "source-memory.json");
        if std::fs::write(&tmp, "{}").is_ok() {
            if std::fs::rename(&tmp, &dest).is_err() {
                let _ = std::fs::remove_file(&tmp);
            }
        }
        count
    }

    pub fn clear_search_cache(&self) {
        Self::lock(&self.search_cache).clear();
        Self::lock(&self.search_states).clear();
        Self::lock(&self.lyric_responses).clear();
        self.lyric_bytes.store(0, Ordering::SeqCst);
        self.invalidate();
    }
}

fn memory_matches_track(entry: &MemoryEntry, track: &Track) -> bool {
    let Some(song_ms) = track.duration_ms.filter(|d| d.is_finite() && *d > 0.0) else {
        return true;
    };
    if let Some(saved_ms) = entry.track_duration_ms.filter(|d| d.is_finite() && *d > 0.0) {
        if (saved_ms - song_ms).abs() > 8000.0 {
            return false;
        }
        if entry.promoted {
            if let Some(cand_ms) = entry.cand.as_ref().and_then(|c| c.resolved_duration_ms()) {
                if (cand_ms - song_ms).abs() > 8000.0 {
                    return false;
                }
            }
        }
        return true;
    }
    // Legacy entries without `trackDurationMs` (including prior auto-promotions)
    // must match the playing track's duration so a 3:17 edit never sticks to 3:55.
    if let Some(cand_ms) = entry.cand.as_ref().and_then(|c| c.resolved_duration_ms()) {
        if (cand_ms - song_ms).abs() > 8000.0 {
            return false;
        }
    }
    true
}

fn fnv1a64(parts: &[&[u8]]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for part in parts {
        for &b in *part {
            hash ^= b as u64;
            hash = hash.wrapping_mul(0x100000001b3);
        }
    }
    hash
}

fn doc_cache_path_in(dir: &Path, key: &str, source_id: &str, id: &str) -> PathBuf {
    let h1 = fnv1a64(&[key.as_bytes(), b"\x01", source_id.as_bytes(), b"\x01", id.as_bytes()]);
    let h2 = fnv1a64(&[id.as_bytes(), b"\x02", source_id.as_bytes(), b"\x02", key.as_bytes()]);
    dir.join(format!("{h1:016x}{h2:016x}.json"))
}

fn track_cache_ref_path_in(dir: &Path, key: &str) -> PathBuf {
    let h = fnv1a64(&[b"tk\x01", key.as_bytes()]);
    dir.join(format!("tk-{h:016x}.ref"))
}

fn unique_tmp_path(dir: &Path, base_name: &str) -> PathBuf {
    static TMP_SEQ: AtomicU64 = AtomicU64::new(0);
    let seq = TMP_SEQ.fetch_add(1, Ordering::Relaxed);
    dir.join(format!("{base_name}.{}.{seq}.tmp", std::process::id()))
}

#[derive(serde::Serialize)]
struct CachedDocFile<'a> {
    #[serde(rename = "trackKey")]
    track_key: &'a str,
    source: &'a str,
    id: &'a str,
    doc: &'a Value,
}

#[derive(serde::Serialize)]
struct CachedRefFile<'a> {
    #[serde(rename = "trackKey")]
    track_key: &'a str,
    source: &'a str,
    id: &'a str,
}

pub(super) fn write_cached_doc_files(
    dir: &Path,
    limit_bytes: u64,
    key: &str,
    source_id: &str,
    id: &str,
    doc: &Value,
) -> bool {
    if std::fs::create_dir_all(dir).is_err() {
        return false;
    }
    let payload = CachedDocFile {
        track_key: key,
        source: source_id,
        id,
        doc,
    };
    let Ok(bytes) = serde_json::to_vec(&payload) else {
        return false;
    };
    let path = doc_cache_path_in(dir, key, source_id, id);
    let base = path.file_name().and_then(|s| s.to_str()).unwrap_or("doc");
    let tmp = unique_tmp_path(dir, base);
    if std::fs::write(&tmp, bytes).is_err() {
        return false;
    }
    if std::fs::rename(&tmp, &path).is_err() {
        let _ = std::fs::remove_file(&tmp);
        return false;
    }
    let ref_payload = CachedRefFile {
        track_key: key,
        source: source_id,
        id,
    };
    if let Ok(ref_bytes) = serde_json::to_vec(&ref_payload) {
        let ref_path = track_cache_ref_path_in(dir, key);
        let ref_base = ref_path.file_name().and_then(|s| s.to_str()).unwrap_or("ref");
        let ref_tmp = unique_tmp_path(dir, ref_base);
        if std::fs::write(&ref_tmp, ref_bytes).is_ok() {
            if std::fs::rename(&ref_tmp, &ref_path).is_err() {
                let _ = std::fs::remove_file(&ref_tmp);
            }
        }
    }
    enforce_doc_cache_budget(dir, limit_bytes);
    true
}

fn enforce_doc_cache_budget(dir: &Path, limit_bytes: u64) {
    static PRUNE_WRITES: AtomicU64 = AtomicU64::new(0);
    let n = PRUNE_WRITES.fetch_add(1, Ordering::Relaxed);
    // Avoid full read_dir on every single auto-pick write under production budgets.
    if limit_bytes >= 1024 * 1024 && n % 8 != 0 {
        return;
    }
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(SystemTime, u64, PathBuf)> = Vec::new();
    let mut refs: Vec<PathBuf> = Vec::new();
    let mut live_jsons: BTreeSet<String> = BTreeSet::new();
    let mut total: u64 = 0;
    let now = SystemTime::now();
    for entry in entries.flatten() {
        let path = entry.path();
        let ext = path.extension().and_then(|e| e.to_str());
        if ext == Some("tmp") {
            let is_stale = entry
                .metadata()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| now.duration_since(t).ok())
                .is_some_and(|age| age.as_secs() >= 60);
            if is_stale {
                let _ = std::fs::remove_file(&path);
            }
            continue;
        }
        if ext == Some("ref") {
            refs.push(path);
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
        if let Some(name) = path.file_name().and_then(|s| s.to_str()) {
            live_jsons.insert(name.to_string());
        }
        total = total.saturating_add(size);
        files.push((mtime, size, path));
    }
    let mut evicted_any = false;
    if total > limit_bytes {
        files.sort_by_key(|(mtime, _, _)| *mtime);
        for (_, size, path) in files {
            if total <= limit_bytes {
                break;
            }
            if std::fs::remove_file(&path).is_ok() {
                evicted_any = true;
                if let Some(name) = path.file_name().and_then(|s| s.to_str()) {
                    live_jsons.remove(name);
                }
                total = total.saturating_sub(size);
            }
        }
    }
    // Reap orphaned tk-*.ref pointers only when eviction actually removed a target .json
    // (or periodically every 64th sweep for externally deleted files), avoiding an O(N)
    // JSON parse storm on every under-budget write.
    if evicted_any || (limit_bytes >= 1024 * 1024 && n % 512 == 0) {
        for ref_path in refs {
            let keep = std::fs::read_to_string(&ref_path)
                .ok()
                .and_then(|t| serde_json::from_str::<Value>(&t).ok())
                .and_then(|v| {
                    let k = v.get("trackKey")?.as_str()?;
                    let s = v.get("source")?.as_str()?;
                    let id = v.get("id")?.as_str()?;
                    let target = doc_cache_path_in(dir, k, s, id);
                    let name = target.file_name()?.to_str()?;
                    Some(live_jsons.contains(name))
                })
                .unwrap_or(false);
            if !keep {
                let _ = std::fs::remove_file(&ref_path);
            }
        }
    }
}

pub(super) fn evict_search_cache(cache: &mut BTreeMap<String, CacheEntry>) {
    while cache.len() > SEARCH_CACHE_MAX {
        let oldest = cache
            .iter()
            .min_by_key(|(_, entry)| entry.at_ms)
            .map(|(k, _)| k.clone());
        match oldest {
            Some(oldest) => {
                cache.remove(&oldest);
            }
            None => break,
        }
    }
}

pub(super) fn evict_memory(memory: &mut BTreeMap<String, MemoryEntry>) {
    // Evict ephemeral auto-picks first, then 50%-promoted entries, preserving explicit manual picks.
    let tier = |entry: &MemoryEntry| -> u8 {
        if entry.auto_pick {
            0
        } else if entry.promoted {
            1
        } else {
            2
        }
    };
    while memory.len() > SOURCE_MEMORY_MAX {
        let victim = memory
            .iter()
            .min_by_key(|(_, entry)| (tier(entry), entry.at_ms))
            .map(|(k, _)| k.clone());
        match victim {
            Some(victim) => {
                memory.remove(&victim);
            }
            None => break,
        }
    }
}
