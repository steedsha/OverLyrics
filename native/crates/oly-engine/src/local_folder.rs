//! Background read-only scanner and matcher for a user-selected local lyrics folder.
//!
//! Strictly read-only: never creates, modifies, moves, or deletes any file in the
//! user's chosen directory. Builds a lightweight in-memory index on a background
//! thread and reuses `oly_engine::matching` + `oly_engine::identity` to match
//! playing tracks against `.lrc` / `.ttml` / `.qrc` / `.yrc` / `.txt` files.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicU64, Ordering},
};

use oly_contracts::LyricDoc;

use crate::custom_lyrics::is_supported_lyric_file;
use crate::doc::{RawLyrics, ScoredCandidate, build_doc};
use crate::identity::{artist_ok, identity_gate, is_cross_script, title_ok};
use crate::matching::{HIGH, PERFECT, VERY_HIGH, compare_name, compare_track};
use crate::parsers::{parse_imported_lyrics, read_lyric_file_to_string};
use crate::strings::primary_artist;
use crate::types::{Candidate, Track};

const MAX_SCAN_DEPTH: usize = 8;
const MAX_INDEXED_FILES: usize = 20_000;
const MAX_PARSED_CACHE: usize = 64;

#[derive(Clone, Debug)]
struct IndexedFile {
    id: String,
    path: PathBuf,
    file_name: String,
    ext: String,
    stem: String,
    parent_name: String,
}

#[derive(Clone, Debug)]
pub struct LocalFolderMatch {
    pub id: String,
    pub path: PathBuf,
    pub file_name: String,
    pub ext: String,
    pub percent: f64,
    pub word_timed: bool,
    pub has_translation: bool,
    pub line_count: usize,
    pub doc: LyricDoc,
}

#[derive(Default)]
struct ScannerState {
    dir: Option<PathBuf>,
    files: Arc<Vec<IndexedFile>>,
    by_id: HashMap<String, usize>,
    parsed_cache: HashMap<String, LyricDoc>,
}

#[derive(Clone)]
pub struct LocalFolderScanner {
    state: Arc<Mutex<ScannerState>>,
    generation: Arc<AtomicU64>,
    scan_version: Arc<AtomicU64>,
}

impl Default for LocalFolderScanner {
    fn default() -> Self {
        Self::new(None)
    }
}

impl LocalFolderScanner {
    pub fn new(dir: Option<PathBuf>) -> Self {
        let scanner = Self {
            state: Arc::new(Mutex::new(ScannerState::default())),
            generation: Arc::new(AtomicU64::new(0)),
            scan_version: Arc::new(AtomicU64::new(0)),
        };
        if dir.is_some() {
            scanner.set_dir(dir);
        }
        scanner
    }

    pub fn scan_version(&self) -> u64 {
        self.scan_version.load(Ordering::SeqCst)
    }

    pub fn set_dir(&self, dir: Option<PathBuf>) {
        let clean = dir.and_then(|p| {
            let s = p.to_string_lossy();
            (!s.trim().is_empty()).then_some(p)
        });
        let scan_gen = self.generation.fetch_add(1, Ordering::SeqCst).wrapping_add(1);
        {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.dir = clean.clone();
            st.files = Arc::new(Vec::new());
            st.by_id.clear();
            st.parsed_cache.clear();
        }
        let Some(root) = clean else {
            return;
        };
        let state = self.state.clone();
        let generation = self.generation.clone();
        let scan_version = self.scan_version.clone();
        let _ = std::thread::Builder::new()
            .name("local-lyrics-scan".into())
            .spawn(move || {
                let files = scan_dir_readonly(&root);
                if generation.load(Ordering::SeqCst) != scan_gen {
                    return;
                }
                let mut by_id = HashMap::with_capacity(files.len());
                for (i, f) in files.iter().enumerate() {
                    by_id.insert(f.id.clone(), i);
                }
                let mut st = state.lock().unwrap_or_else(|e| e.into_inner());
                if generation.load(Ordering::SeqCst) != scan_gen {
                    return;
                }
                st.files = Arc::new(files);
                st.by_id = by_id;
                scan_version.fetch_add(1, Ordering::SeqCst);
            });
    }

    /// Synchronous scan helper primarily for deterministic unit tests.
    pub fn set_dir_sync(&self, dir: Option<PathBuf>) {
        let clean = dir.and_then(|p| {
            let s = p.to_string_lossy();
            (!s.trim().is_empty()).then_some(p)
        });
        self.generation.fetch_add(1, Ordering::SeqCst);
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        st.dir = clean.clone();
        st.files = Arc::new(Vec::new());
        st.by_id.clear();
        st.parsed_cache.clear();
        if let Some(root) = clean {
            let files = scan_dir_readonly(&root);
            for (i, f) in files.iter().enumerate() {
                st.by_id.insert(f.id.clone(), i);
            }
            st.files = Arc::new(files);
        }
    }

    pub fn dir(&self) -> Option<PathBuf> {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).dir.clone()
    }

    pub fn has_any(&self) -> bool {
        let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        !st.files.is_empty()
    }

    pub fn file_count(&self) -> usize {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).files.len()
    }

    /// Drops parsed `LyricDoc` copies while keeping the lightweight filename index intact.
    pub fn clear_parsed_cache(&self) {
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if st.parsed_cache.capacity() > 8 {
            st.parsed_cache = HashMap::new();
        } else {
            st.parsed_cache.clear();
        }
    }

    pub fn matches_for(&self, track: &Track, threshold: f64) -> Vec<LocalFolderMatch> {
        if track.title.trim().is_empty() {
            return Vec::new();
        }
        let norm_track = normalize_local_track(track);
        let want_artist = primary_artist(&norm_track);
        let files = {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if st.files.is_empty() {
                return Vec::new();
            }
            Arc::clone(&st.files)
        };
        let ranked: Vec<(f64, bool, IndexedFile)> = {
            let mut hits = Vec::new();
            for file in files.iter() {
                if let Some((percent, artist_verified)) = score_indexed_file(&norm_track, file) {
                    if percent >= threshold {
                        hits.push((percent, artist_verified, file.clone()));
                    }
                }
            }
            hits.sort_by(|a, b| {
                b.0.partial_cmp(&a.0)
                    .unwrap_or(std::cmp::Ordering::Equal)
                    .then_with(|| b.1.cmp(&a.1))
                    .then_with(|| ext_priority(&b.2.ext).cmp(&ext_priority(&a.2.ext)))
            });
            hits.truncate(5);
            hits
        };

        let mut out = Vec::with_capacity(ranked.len().min(3));
        for (mut percent, artist_verified, file) in ranked {
            if out.len() >= 3 {
                break;
            }
            if !artist_verified && !want_artist.is_empty() {
                if let Some(tag_artist) = read_lrc_artist_tag(&file.path) {
                    let cand_artists = vec![tag_artist];
                    if artist_ok(&cand_artists, &want_artist) {
                        percent = percent.max(100.0);
                    } else if !is_cross_script(&want_artist, &cand_artists) {
                        continue;
                    }
                }
            }
            if let Some(doc) = self.load_or_parse(&file, &norm_track) {
                let word_timed = doc.lines.iter().any(|l| !l.words.is_empty());
                let has_translation = doc.lines.iter().any(|l| !l.trans.trim().is_empty());
                let line_count = doc.lines.len();
                out.push(LocalFolderMatch {
                    id: file.id,
                    path: file.path,
                    file_name: file.file_name,
                    ext: file.ext,
                    percent,
                    word_timed,
                    has_translation,
                    line_count,
                    doc,
                });
            }
        }
        out.sort_by(|a, b| {
            b.percent
                .partial_cmp(&a.percent)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| ext_priority(&b.ext).cmp(&ext_priority(&a.ext)))
        });
        out
    }

    pub fn get_doc(&self, id: &str) -> Option<LyricDoc> {
        let (cached, file) = {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(doc) = st.parsed_cache.get(id) {
                return Some(doc.clone());
            }
            let idx = *st.by_id.get(id)?;
            (None::<LyricDoc>, st.files.get(idx)?.clone())
        };
        let _ = cached;
        self.load_or_parse(&file, &Track::default())
    }

    fn load_or_parse(&self, file: &IndexedFile, track: &Track) -> Option<LyricDoc> {
        {
            let st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(doc) = st.parsed_cache.get(&file.id) {
                return Some(doc.clone());
            }
        }
        let raw = read_lyric_file_to_string(&file.path).ok()?;
        let parsed = parse_imported_lyrics(&raw, &file.ext)?;
        if parsed.lines.is_empty() {
            return None;
        }
        let scored = ScoredCandidate {
            id: file.id.clone(),
            best: Candidate {
                source: "custom".into(),
                id: file.id.clone(),
                title: if track.title.trim().is_empty() {
                    file.stem.clone()
                } else {
                    track.title.clone()
                },
                artist: track
                    .artist
                    .as_ref()
                    .filter(|a| !a.trim().is_empty())
                    .cloned(),
                duration_sec: track.duration_ms.map(|d| d / 1000.0),
                percent: Some(100.0),
                cap_trans: Some(parsed.lines.iter().any(|l| l.trans.is_some())),
                cap_word: Some(parsed.has_word_level),
                best_of_source: Some(true),
                ..Default::default()
            },
        };
        let built = build_doc(
            &scored,
            &RawLyrics {
                raw: raw.to_string(),
                ..Default::default()
            },
        )?;
        let doc = built.to_lyric_doc();
        let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if st.parsed_cache.len() >= MAX_PARSED_CACHE {
            st.parsed_cache.clear();
        }
        st.parsed_cache.insert(file.id.clone(), doc.clone());
        Some(doc)
    }
}

fn ext_priority(ext: &str) -> u8 {
    match ext {
        "ttml" => 5,
        "qrc" | "yrc" => 4,
        "lrc" => 3,
        "txt" => 1,
        _ => 0,
    }
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in bytes {
        hash ^= u64::from(b);
        hash = hash.wrapping_mul(0x0000_0100_0000_01b3);
    }
    hash
}

fn scan_dir_readonly(root: &Path) -> Vec<IndexedFile> {
    let mut out = Vec::new();
    let mut stack: Vec<(PathBuf, usize)> = vec![(root.to_path_buf(), 0)];
    while let Some((dir, depth)) = stack.pop() {
        if depth > MAX_SCAN_DEPTH || out.len() >= MAX_INDEXED_FILES {
            continue;
        }
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            if out.len() >= MAX_INDEXED_FILES {
                break;
            }
            let path = entry.path();
            let Ok(ft) = entry.file_type() else {
                continue;
            };
            if ft.is_dir() {
                let name = entry.file_name();
                let name_str = name.to_string_lossy();
                if name_str.starts_with('.') || name_str.eq_ignore_ascii_case("node_modules") {
                    continue;
                }
                if depth < MAX_SCAN_DEPTH {
                    stack.push((path, depth + 1));
                }
            } else if ft.is_file() && is_supported_lyric_file(&path) {
                let file_name = path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_string();
                let ext = path
                    .extension()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .to_ascii_lowercase();
                let stem = path
                    .file_stem()
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                if stem.is_empty() {
                    continue;
                }
                let parent_name = path
                    .parent()
                    .and_then(|p| p.file_name())
                    .and_then(|s| s.to_str())
                    .unwrap_or("")
                    .trim()
                    .to_string();
                let id = format!(
                    "localdir-{:016x}",
                    fnv1a64(path.to_string_lossy().as_bytes())
                );
                out.push(IndexedFile {
                    id,
                    path,
                    file_name,
                    ext,
                    stem,
                    parent_name,
                });
            }
        }
    }
    out
}

fn strip_leading_track_num(stem: &str) -> &str {
    let bytes = stem.as_bytes();
    let mut i = 0;
    while i < bytes.len() && bytes[i].is_ascii_digit() {
        i += 1;
    }
    if i == 0 || i > 3 {
        return stem;
    }
    let rest = &stem[i..];
    if let Some(after) = rest.strip_prefix(". ") {
        return after.trim();
    }
    if let Some(after) = rest.strip_prefix(" - ") {
        return after.trim();
    }
    if let Some(after) = rest.strip_prefix('.') {
        return after.trim();
    }
    stem
}

fn parent_artist_hint(parent: &str) -> Option<String> {
    let p = parent.trim();
    if p.is_empty() {
        return None;
    }
    if let Some((_, right)) = p.rsplit_once(" - ") {
        let r = right.trim();
        if !r.is_empty() {
            return Some(r.to_string());
        }
    }
    Some(p.to_string())
}

fn strip_audio_extension(title: &str) -> &str {
    const AUDIO_EXTS: &[&str] = &[
        ".mp3", ".flac", ".wav", ".m4a", ".aac", ".ogg", ".opus", ".ape", ".wma", ".alac",
    ];
    let trimmed = title.trim();
    let lower = trimmed.to_ascii_lowercase();
    for ext in AUDIO_EXTS {
        if lower.ends_with(ext) && trimmed.len() > ext.len() {
            return trimmed[..trimmed.len() - ext.len()].trim();
        }
    }
    trimmed
}

fn normalize_local_track(track: &Track) -> Track {
    let mut out = track.clone();
    let clean_title = strip_audio_extension(&track.title).to_string();
    let has_artist = track
        .artist
        .as_deref()
        .is_some_and(|a| !a.trim().is_empty())
        || track
            .artists
            .as_ref()
            .is_some_and(|list| list.iter().any(|a| !a.trim().is_empty()));
    if !has_artist {
        if let Some((left, right)) = clean_title.split_once(" - ") {
            let l = left.trim();
            let r = right.trim();
            if !l.is_empty() && !r.is_empty() {
                out.artist = Some(l.to_string());
                out.title = r.to_string();
                return out;
            }
        }
    }
    out.title = clean_title;
    out
}

fn read_lrc_artist_tag(path: &Path) -> Option<String> {
    let raw = read_lyric_file_to_string(path).ok()?;
    for line in raw.lines().take(24) {
        let trimmed = line.trim();
        let Some(rest) = trimmed.strip_prefix('[') else {
            continue;
        };
        let Some(inner) = rest.strip_suffix(']') else {
            continue;
        };
        if let Some((tag, val)) = inner.split_once(':') {
            if tag.trim().eq_ignore_ascii_case("ar") {
                let v = val.trim();
                if !v.is_empty() {
                    return Some(v.to_string());
                }
            }
        }
    }
    None
}

fn split_stem_artist_title(stem: &str) -> (Vec<(String, String)>, bool) {
    // Explicit " - " or spaced em/en-dash strongly indicates "Artist - Title" / "Title - Artist".
    for sep in [" - ", " — ", " – ", " － "] {
        if let Some((left, right)) = stem.split_once(sep) {
            let l = left.trim();
            let r = right.trim();
            if !l.is_empty() && !r.is_empty() {
                return (
                    vec![
                        (r.to_string(), l.to_string()),
                        (l.to_string(), r.to_string()),
                    ],
                    true,
                );
            }
        }
    }
    // Compact separators (e.g. "周杰伦-七里香.lrc" or "周杰伦_七里香.lrc") are tried
    // without disqualifying the whole stem as a title-only candidate (e.g. "Spider-Man.lrc").
    for sep in ['－', '—', '–', '-', '_'] {
        if let Some((left, right)) = stem.split_once(sep) {
            let l = left.trim();
            let r = right.trim();
            if !l.is_empty() && !r.is_empty() {
                return (
                    vec![
                        (r.to_string(), l.to_string()),
                        (l.to_string(), r.to_string()),
                    ],
                    false,
                );
            }
        }
    }
    (Vec::new(), false)
}

fn score_indexed_file(track: &Track, file: &IndexedFile) -> Option<(f64, bool)> {
    let clean_stem = strip_leading_track_num(&file.stem);
    let (pairs, explicit_artist_sep) = split_stem_artist_title(clean_stem);
    let mut variants: Vec<(String, Option<String>)> = Vec::with_capacity(pairs.len() + 2);
    for (title, artist) in pairs {
        variants.push((title, Some(artist)));
    }
    if !explicit_artist_sep {
        if let Some(hint) = parent_artist_hint(&file.parent_name) {
            variants.push((clean_stem.to_string(), Some(hint)));
        }
        variants.push((clean_stem.to_string(), None));
    }

    let mut best: Option<(f64, bool)> = None;
    for (cand_title, cand_artist) in variants {
        let has_artist = cand_artist.is_some();
        let cand = Candidate {
            source: "custom".into(),
            id: file.id.clone(),
            title: cand_title,
            artist: cand_artist,
            ..Default::default()
        };
        if !identity_gate(&cand, track) {
            continue;
        }
        let cmp = compare_track(track, &cand);
        let pct = cmp.percent;
        if best.is_none_or(|(b, _)| pct > b) {
            best = Some((pct, has_artist));
        }
    }

    // Title-only local files (e.g. `Careless whisper（HEST remix）.lrc`) carry no artist in their
    // filename. Allow a strong title match here (kept below artist-verified 95-100% scores so
    // artist-tagged files always win ties; `[ar:]` conflict is checked before loading).
    if best.is_none() && !explicit_artist_sep {
        let want_artist = primary_artist(track);
        let artist_opt = (!want_artist.is_empty()).then_some(want_artist.as_str());
        if title_ok(clean_stem, &track.title, artist_opt) {
            let level = compare_name(Some(&track.title), Some(clean_stem));
            let title_only_pct = match level.as_deref() {
                Some(PERFECT) => Some(92.0),
                Some(VERY_HIGH) => Some(88.0),
                Some(HIGH) => Some(84.0),
                _ => None,
            };
            if let Some(pct) = title_only_pct {
                best = Some((pct, false));
            }
        }
    }

    best
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scans_and_matches_artist_title_and_nested_folder_readonly() {
        let root = std::env::temp_dir().join(format!(
            "oly-local-folder-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        let sub = root.join("范特西 - 周杰伦");
        fs::create_dir_all(&sub).unwrap();
        let f1 = root.join("周杰伦 - 七里香.lrc");
        let f2 = sub.join("01. 简单爱.lrc");
        fs::write(&f1, "[00:01.00]窗外的麻雀\n[00:05.00]在电线杆上多嘴\n").unwrap();
        fs::write(&f2, "[00:02.00]说不上为什么\n[00:06.00]我变得很主动\n").unwrap();

        let scanner = LocalFolderScanner::new(None);
        scanner.set_dir_sync(Some(root.clone()));
        assert_eq!(scanner.file_count(), 2);

        let t1 = Track {
            title: "七里香".into(),
            artist: Some("周杰伦".into()),
            ..Default::default()
        };
        let m1 = scanner.matches_for(&t1, 70.0);
        assert_eq!(m1.len(), 1);
        assert_eq!(m1[0].file_name, "周杰伦 - 七里香.lrc");
        assert!(m1[0].line_count >= 2);

        let t2 = Track {
            title: "简单爱".into(),
            artist: Some("周杰伦".into()),
            ..Default::default()
        };
        let m2 = scanner.matches_for(&t2, 70.0);
        assert_eq!(m2.len(), 1);
        assert_eq!(m2[0].file_name, "01. 简单爱.lrc");

        // Original files remain untouched
        assert!(f1.exists());
        assert!(f2.exists());
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn matches_title_only_bilingual_compact_sep_and_rejects_wrong_artist() {
        let root = std::env::temp_dir().join(format!(
            "oly-local-folder-title-only-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&root);
        fs::create_dir_all(&root).unwrap();

        let f_title_only = root.join("Careless whisper（HEST remix）.lrc");
        fs::write(
            &f_title_only,
            "[00:15.876] I feel so unsure\n[00:15.876] 心是那么犹豫\n[00:47.772]\n",
        )
        .unwrap();

        let f_wrong_artist_name = root.join("再见 - 张震岳.lrc");
        fs::write(&f_wrong_artist_name, "[00:01.00]我怕我没有机会\n").unwrap();

        let f_wrong_artist_tag = root.join("晴天.lrc");
        fs::write(&f_wrong_artist_tag, "[ar:林俊杰]\n[00:01.00]故事的小黄花\n").unwrap();

        let f_compact = root.join("周杰伦-夜曲.lrc");
        fs::write(&f_compact, "[00:01.00]一群嗜血的蚂蚁\n").unwrap();

        let scanner = LocalFolderScanner::new(None);
        scanner.set_dir_sync(Some(root.clone()));

        // Title-only file matches even when playing track has an artist and parent folder is unrelated.
        let t_careless = Track {
            title: "Careless whisper（HEST remix）".into(),
            artist: Some("George Michael; HEST".into()),
            ..Default::default()
        };
        let m_careless = scanner.matches_for(&t_careless, 70.0);
        assert_eq!(m_careless.len(), 1);
        assert_eq!(m_careless[0].file_name, "Careless whisper（HEST remix）.lrc");
        assert!(m_careless[0].has_translation);

        // Explicit wrong artist in filename is strictly rejected.
        let t_gem = Track {
            title: "再见（good bye）".into(),
            artist: Some("G.E.M.邓紫棋".into()),
            ..Default::default()
        };
        assert!(scanner.matches_for(&t_gem, 70.0).is_empty());

        // Title-only file with conflicting `[ar:]` tag is rejected.
        let t_jay = Track {
            title: "晴天".into(),
            artist: Some("周杰伦".into()),
            ..Default::default()
        };
        assert!(scanner.matches_for(&t_jay, 70.0).is_empty());

        // Compact separator "Artist-Title.lrc" matches, and `.mp3` suffix on track title is stripped.
        let t_compact = Track {
            title: "夜曲.mp3".into(),
            artist: Some("周杰伦".into()),
            ..Default::default()
        };
        let m_compact = scanner.matches_for(&t_compact, 70.0);
        assert_eq!(m_compact.len(), 1);
        assert_eq!(m_compact[0].file_name, "周杰伦-夜曲.lrc");

        let _ = fs::remove_dir_all(&root);
    }
}
