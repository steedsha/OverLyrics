//! Unified application storage paths, legacy migration, and custom-root relocation.
//!
//! Default layout follows Windows Roaming/Local separation:
//! - Roaming (`%APPDATA%\OverLyrics`): lightweight user state (`config.json`,
//!   `lyric-offsets.json`, `source-memory.json`, `apple_music_auth.bin`, `custom-lyrics/`).
//! - Local (`%LOCALAPPDATA%\OverLyrics`): rebuildable caches and runtime artifacts
//!   (`cache/{lyrics,translations,covers,motion,fonts}`, `runtime/{PlayerVolume.ps1,webview2-apple}`, `logs/`).
//!
//! When the user chooses a custom root (e.g. `D:\OverLyrics`), a tiny bootstrap file
//! `%APPDATA%\OverLyrics\storage.json` points both `data_dir` and `local_dir` to that
//! custom root so all configs, caches, runtime files, and logs live outside `C:`.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

use serde_json::{Value, json};

use crate::config::DataRoot;

pub const CURRENT_LAYOUT_VERSION: u32 = 2;

const BOOTSTRAP_FILE: &str = "storage.json";

/// Strict allowlist of legacy Electron/Chromium artifacts left in `%APPDATA%\OverLyrics`.
/// Never removes unknown user files outside this list.
pub const ELECTRON_LEGACY_DIRS: &[&str] = &[
    "blob_storage",
    "Cache",
    "Code Cache",
    "DawnGraphiteCache",
    "DawnWebGPUCache",
    "Dictionaries",
    "Extension State",
    "GPUCache",
    "GPUPersistentCache",
    "GrShaderCache",
    "Local Storage",
    "Network",
    "Session Storage",
    "ShaderCache",
    "Shared Dictionary",
    "shared_proto_db",
    "VideoDecodeStats",
];

pub const ELECTRON_LEGACY_FILES: &[&str] = &[
    "app.log",
    "config.json.bak",
    "declarative_performance_observer.db",
    "declarative_performance_observer.db-journal",
    "DevToolsActivePort",
    "DIPS",
    "DIPS-wal",
    "Local State",
    "Preferences",
    "SharedStorage",
    "SharedStorage-wal",
    "song-offsets.json",
];

/// OverLyrics-owned files/dirs inside a data root (never deletes unrelated user files).
const OWNED_DATA_FILES: &[&str] = &[
    "config.json",
    "lyric-offsets.json",
    "source-memory.json",
    "apple_music_auth.bin",
];

const OWNED_DATA_DIRS: &[&str] = &["custom-lyrics"];

const OWNED_LOCAL_DIRS: &[&str] = &["cache", "runtime", "logs"];

#[derive(Clone, Debug, Default)]
struct StorageBootstrap {
    layout_version: u32,
    custom_root: Option<String>,
    pending_cleanup: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RelocateOutcome {
    Unchanged,
    Migrated { target: PathBuf },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AppPaths {
    default_roaming: PathBuf,
    default_local: PathBuf,
    data_dir: PathBuf,
    local_dir: PathBuf,
    custom_root: Option<PathBuf>,
    fallback_notice: Option<String>,
}

static GLOBAL_PATHS: OnceLock<AppPaths> = OnceLock::new();

impl AppPaths {
    /// Initializes and returns the process-wide `AppPaths`, running any pending
    /// cleanup and one-time legacy layout migration.
    pub fn global() -> &'static Self {
        GLOBAL_PATHS.get_or_init(Self::from_env_and_migrate)
    }

    fn from_env_and_migrate() -> Self {
        let roaming = std::env::var_os("APPDATA")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .or_else(|| {
                std::env::var_os("LOCALAPPDATA")
                    .map(PathBuf::from)
                    .filter(|p| p.is_absolute())
            })
            .unwrap_or_else(std::env::temp_dir)
            .join("OverLyrics");
        let local = std::env::var_os("LOCALAPPDATA")
            .map(PathBuf::from)
            .filter(|p| p.is_absolute())
            .unwrap_or_else(|| roaming.clone().parent().unwrap_or(Path::new(".")).to_path_buf())
            .join("OverLyrics");
        // Guard against double-joining if fallback used roaming's parent cleanly.
        let local = if local.file_name().and_then(|n| n.to_str()) == Some("OverLyrics") {
            local
        } else {
            roaming.clone()
        };
        Self::resolve_and_migrate(roaming, local)
    }

    /// Explicit, deterministic resolver used by production startup and unit tests.
    pub fn resolve_and_migrate(default_roaming: PathBuf, default_local: PathBuf) -> Self {
        let bootstrap_path = default_roaming.join(BOOTSTRAP_FILE);
        let existed = bootstrap_path.is_file();
        let mut boot = read_bootstrap(&bootstrap_path);
        let mut dirty = !existed;

        // 1. Drain any pending cleanup queued before a storage relocation restart.
        if !boot.pending_cleanup.is_empty() {
            let mut remaining = Vec::new();
            for raw in std::mem::take(&mut boot.pending_cleanup) {
                let path = PathBuf::from(&raw);
                if !path.exists() {
                    continue;
                }
                let removed = if path.is_dir() {
                    fs::remove_dir_all(&path).is_ok()
                } else {
                    fs::remove_file(&path).is_ok()
                };
                if !removed && path.exists() {
                    remaining.push(raw);
                }
            }
            // Also prune empty parent directories if they were custom roots we left behind.
            boot.pending_cleanup = remaining;
            dirty = true;
        }

        // 2. Resolve active roots (honoring customRoot with safe fallback if unavailable).
        let (data_dir, local_dir, custom_root, fallback_notice) =
            if let Some(raw_custom) = boot.custom_root.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                let candidate = PathBuf::from(raw_custom);
                if candidate.is_absolute() && ensure_dir_writable(&candidate) {
                    (candidate.clone(), candidate.clone(), Some(candidate), None)
                } else {
                    (
                        default_roaming.clone(),
                        default_local.clone(),
                        None,
                        Some(format!(
                            "自定义数据目录不可用（{}），已临时回退到默认目录",
                            candidate.display()
                        )),
                    )
                }
            } else {
                (default_roaming.clone(), default_local.clone(), None, None)
            };

        // 3. One-time layout migration for legacy native + Electron installs.
        if boot.layout_version < CURRENT_LAYOUT_VERSION {
            migrate_legacy_layout(&default_roaming, &default_local, &local_dir);
            boot.layout_version = CURRENT_LAYOUT_VERSION;
            dirty = true;
        }

        if dirty {
            let _ = write_bootstrap(&bootstrap_path, &boot);
        }

        Self {
            default_roaming,
            default_local,
            data_dir,
            local_dir,
            custom_root,
            fallback_notice,
        }
    }

    /// Lightweight constructor for isolated tests without touching global state.
    pub fn isolated(root: impl Into<PathBuf>) -> Self {
        let root = root.into();
        Self {
            default_roaming: root.clone(),
            default_local: root.clone(),
            data_dir: root.clone(),
            local_dir: root,
            custom_root: None,
            fallback_notice: None,
        }
    }

    pub fn default_roaming_dir(&self) -> &Path {
        &self.default_roaming
    }

    pub fn default_local_dir(&self) -> &Path {
        &self.default_local
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn data_root(&self) -> DataRoot {
        DataRoot::new(self.data_dir.clone())
    }

    pub fn local_dir(&self) -> &Path {
        &self.local_dir
    }

    pub fn custom_root(&self) -> Option<&Path> {
        self.custom_root.as_deref()
    }

    pub fn is_custom(&self) -> bool {
        self.custom_root.is_some()
    }

    pub fn fallback_notice(&self) -> Option<&str> {
        self.fallback_notice.as_deref()
    }

    pub fn display_summary(&self) -> String {
        if let Some(custom) = self.custom_root.as_deref() {
            custom.display().to_string()
        } else {
            format!("默认（{}）", self.data_dir.display())
        }
    }

    pub fn config_file(&self) -> PathBuf {
        self.data_dir.join("config.json")
    }

    pub fn offsets_file(&self) -> PathBuf {
        self.data_dir.join("lyric-offsets.json")
    }

    pub fn source_memory_file(&self) -> PathBuf {
        self.data_dir.join("source-memory.json")
    }

    pub fn apple_auth_file(&self) -> PathBuf {
        self.data_dir.join("apple_music_auth.bin")
    }

    pub fn custom_lyrics_dir(&self) -> PathBuf {
        self.data_dir.join("custom-lyrics")
    }

    pub fn cache_dir(&self) -> PathBuf {
        self.local_dir.join("cache")
    }

    pub fn lyrics_cache_dir(&self) -> PathBuf {
        self.cache_dir().join("lyrics")
    }

    pub fn translations_cache_dir(&self) -> PathBuf {
        self.cache_dir().join("translations")
    }

    pub fn cover_cache_dir(&self) -> PathBuf {
        self.cache_dir().join("covers")
    }

    pub fn motion_cache_dir(&self) -> PathBuf {
        self.cache_dir().join("motion")
    }

    pub fn fonts_cache_dir(&self) -> PathBuf {
        self.cache_dir().join("fonts")
    }

    pub fn runtime_dir(&self) -> PathBuf {
        self.local_dir.join("runtime")
    }

    pub fn player_volume_script(&self) -> PathBuf {
        self.runtime_dir().join("PlayerVolume.ps1")
    }

    pub fn webview2_apple_dir(&self) -> PathBuf {
        self.runtime_dir().join("webview2-apple")
    }

    pub fn logs_dir(&self) -> PathBuf {
        self.local_dir.join("logs")
    }

    /// Migrates all OverLyrics-owned data and caches to `target` (`Some(custom_dir)`)
    /// or back to the Windows default Roaming/Local directories (`None`), updates
    /// `storage.json` atomically, and queues old owned artifacts for post-restart cleanup.
    pub fn relocate(&self, target: Option<&Path>) -> Result<RelocateOutcome, String> {
        let (dest_data, dest_local, next_custom) = match target {
            Some(raw) => {
                if !raw.is_absolute() {
                    return Err("请选择绝对路径目录".into());
                }
                let normalized = normalize_target_dir(raw);
                // If user picked the default roaming/local folder itself, treat as reset to default.
                if paths_equal(&normalized, &self.default_roaming)
                    || paths_equal(&normalized, &self.default_local)
                {
                    if self.custom_root.is_none() {
                        return Ok(RelocateOutcome::Unchanged);
                    }
                    (self.default_roaming.clone(), self.default_local.clone(), None)
                } else {
                    if self.custom_root.as_deref().is_some_and(|c| paths_equal(c, &normalized)) {
                        return Ok(RelocateOutcome::Unchanged);
                    }
                    if paths_overlap(&normalized, &self.data_dir)
                        || paths_overlap(&normalized, &self.local_dir)
                    {
                        return Err("目标目录不能与当前数据目录重叠或嵌套".into());
                    }
                    (normalized.clone(), normalized.clone(), Some(normalized))
                }
            }
            None => {
                if self.custom_root.is_none() {
                    return Ok(RelocateOutcome::Unchanged);
                }
                (self.default_roaming.clone(), self.default_local.clone(), None)
            }
        };

        if !ensure_dir_writable(&dest_data) || !ensure_dir_writable(&dest_local) {
            return Err("目标目录无写入权限，请选择其他目录".into());
        }

        // 1. Copy critical user data (must succeed — abort without changing bootstrap on failure).
        for file in OWNED_DATA_FILES {
            let src = self.data_dir.join(file);
            if src.is_file() {
                copy_file_atomic(&src, &dest_data.join(file))
                    .map_err(|e| format!("迁移 {file} 失败：{e}"))?;
            }
        }
        for dir in OWNED_DATA_DIRS {
            let src = self.data_dir.join(dir);
            if src.is_dir() {
                copy_dir_recursive(&src, &dest_data.join(dir), true)
                    .map_err(|e| format!("迁移 {dir} 失败：{e}"))?;
            }
        }

        // 2. Copy rebuildable caches & runtime state (best-effort; skips locked handles like open logs/fonts/mp4).
        let dest_cache = dest_local.join("cache");
        for sub in ["lyrics", "translations", "covers", "motion"] {
            let src = self.cache_dir().join(sub);
            if src.is_dir() {
                let _ = copy_dir_recursive(&src, &dest_cache.join(sub), false);
            }
        }
        let src_wv = self.webview2_apple_dir();
        if src_wv.is_dir() {
            let _ = copy_dir_recursive(&src_wv, &dest_local.join("runtime").join("webview2-apple"), false);
        }

        // 3. Queue ONLY OverLyrics-owned files/subdirs in old locations for post-restart cleanup.
        // Never remove an arbitrary user directory recursively.
        let mut pending = Vec::new();
        if !paths_equal(&self.data_dir, &dest_data) {
            for file in OWNED_DATA_FILES {
                let p = self.data_dir.join(file);
                if p.exists() {
                    pending.push(p.display().to_string());
                }
            }
            for dir in OWNED_DATA_DIRS {
                let p = self.data_dir.join(dir);
                if p.exists() {
                    pending.push(p.display().to_string());
                }
            }
        }
        if !paths_equal(&self.local_dir, &dest_local) {
            for dir in OWNED_LOCAL_DIRS {
                let p = self.local_dir.join(dir);
                if p.exists() {
                    pending.push(p.display().to_string());
                }
            }
        }

        let bootstrap_path = self.default_roaming.join(BOOTSTRAP_FILE);
        let mut boot = read_bootstrap(&bootstrap_path);
        boot.layout_version = CURRENT_LAYOUT_VERSION;
        boot.custom_root = next_custom.as_ref().map(|p| p.display().to_string());
        boot.pending_cleanup.extend(pending);
        boot.pending_cleanup.sort();
        boot.pending_cleanup.dedup();
        write_bootstrap(&bootstrap_path, &boot)
            .map_err(|e| format!("写入存储配置文件失败：{e}"))?;

        Ok(RelocateOutcome::Migrated {
            target: next_custom.unwrap_or(dest_data),
        })
    }
}

/// Removes strictly whitelisted legacy Electron/Chromium directories and files
/// from `roaming_dir`. Safe to call repeatedly; returns count of removed items.
pub fn cleanup_electron_legacy(roaming_dir: &Path) -> usize {
    let mut removed = 0usize;
    for dir in ELECTRON_LEGACY_DIRS {
        let path = roaming_dir.join(dir);
        if path.is_dir() && fs::remove_dir_all(&path).is_ok() {
            removed += 1;
        }
    }
    for file in ELECTRON_LEGACY_FILES {
        let path = roaming_dir.join(file);
        if path.is_file() && fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}

fn migrate_legacy_layout(default_roaming: &Path, default_local: &Path, target_local: &Path) {
    // 1. Move legacy native caches from `%APPDATA%\OverLyrics\*-cache` into `local_dir/cache/*`.
    let cache_dir = target_local.join("cache");
    for (old_name, new_name) in [
        ("lyrics-cache", "lyrics"),
        ("cover-cache", "covers"),
        ("motion-cache", "motion"),
    ] {
        let src = default_roaming.join(old_name);
        if src.is_dir() {
            move_or_merge_dir(&src, &cache_dir.join(new_name));
        }
    }

    // 2. Move legacy `resources/PlayerVolume.ps1` into `local_dir/runtime/PlayerVolume.ps1`.
    let old_res_dir = default_roaming.join("resources");
    let old_ps1 = old_res_dir.join("PlayerVolume.ps1");
    if old_ps1.is_file() {
        let dest_ps1 = target_local.join("runtime").join("PlayerVolume.ps1");
        if !dest_ps1.exists() {
            let _ = copy_file_atomic(&old_ps1, &dest_ps1);
        }
        let _ = fs::remove_file(&old_ps1);
        let _ = fs::remove_dir(&old_res_dir); // only removes if empty
    }

    // 3. Move legacy `%LOCALAPPDATA%\OverLyrics\webview2-apple` into `local_dir/runtime/webview2-apple`.
    let old_wv = default_local.join("webview2-apple");
    let new_wv = target_local.join("runtime").join("webview2-apple");
    if old_wv.is_dir() && !paths_equal(&old_wv, &new_wv) {
        move_or_merge_dir(&old_wv, &new_wv);
    }

    // 4. Clean strictly whitelisted Electron/Chromium legacy artifacts in `%APPDATA%\OverLyrics`.
    cleanup_electron_legacy(default_roaming);
}

fn normalize_target_dir(raw: &Path) -> PathBuf {
    // Avoid scattering files directly onto a bare drive root like `D:\`.
    if raw.parent().is_none() {
        raw.join("OverLyrics")
    } else {
        raw.to_path_buf()
    }
}

fn norm_key(path: &Path) -> String {
    let mut s = path.to_string_lossy().replace('/', "\\");
    // Strip Windows extended-length verbatim prefixes so `\\?\D:\foo` overlaps `D:\foo`.
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\").or_else(|| s.strip_prefix(r"\\?\unc\")) {
        s = format!(r"\\{rest}");
    } else if let Some(rest) = s.strip_prefix(r"\\?\") {
        s = rest.to_string();
    }
    let trimmed = s.trim_end_matches('\\');
    #[cfg(windows)]
    {
        trimmed.to_ascii_lowercase()
    }
    #[cfg(not(windows))]
    {
        trimmed.to_string()
    }
}

fn paths_equal(a: &Path, b: &Path) -> bool {
    norm_key(a) == norm_key(b)
}

pub(crate) fn paths_overlap(a: &Path, b: &Path) -> bool {
    let ka = norm_key(a);
    let kb = norm_key(b);
    ka == kb
        || ka.starts_with(&format!("{kb}\\"))
        || kb.starts_with(&format!("{ka}\\"))
}

fn ensure_dir_writable(dir: &Path) -> bool {
    if fs::create_dir_all(dir).is_err() {
        return false;
    }
    static PROBE_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = PROBE_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let probe = dir.join(format!(".oly-probe-{}-{seq}", std::process::id()));
    match fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&probe)
    {
        Ok(_) => {
            let _ = fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

fn read_bootstrap(path: &Path) -> StorageBootstrap {
    let Ok(text) = fs::read_to_string(path) else {
        return StorageBootstrap::default();
    };
    let Ok(v) = serde_json::from_str::<Value>(&text) else {
        return StorageBootstrap::default();
    };
    let layout_version = v
        .get("layoutVersion")
        .and_then(Value::as_u64)
        .unwrap_or(0) as u32;
    let custom_root = v
        .get("customRoot")
        .and_then(Value::as_str)
        .map(str::to_string);
    let pending_cleanup = v
        .get("pendingCleanup")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|item| item.as_str().map(str::to_string))
                .collect()
        })
        .unwrap_or_default();
    StorageBootstrap {
        layout_version,
        custom_root,
        pending_cleanup,
    }
}

fn write_bootstrap(path: &Path, boot: &StorageBootstrap) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let mut obj = serde_json::Map::new();
    obj.insert("layoutVersion".into(), json!(boot.layout_version));
    if let Some(custom) = boot.custom_root.as_deref() {
        obj.insert("customRoot".into(), json!(custom));
    }
    if !boot.pending_cleanup.is_empty() {
        obj.insert("pendingCleanup".into(), json!(boot.pending_cleanup));
    }
    let text = serde_json::to_string_pretty(&Value::Object(obj))
        .map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))?;
    let tmp = path.with_extension(format!("json.{}.tmp", std::process::id()));
    fs::write(&tmp, text)?;
    if let Err(err) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

fn copy_file_atomic(src: &Path, dst: &Path) -> std::io::Result<()> {
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent)?;
    }
    let name = dst
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("file");
    let tmp = dst.with_file_name(format!("{name}.{}.tmp", std::process::id()));
    fs::copy(src, &tmp)?;
    if let Err(err) = fs::rename(&tmp, dst) {
        let _ = fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
}

fn copy_dir_recursive(src: &Path, dst: &Path, strict: bool) -> std::io::Result<()> {
    fs::create_dir_all(dst)?;
    for entry in fs::read_dir(src)? {
        let entry = match entry {
            Ok(e) => e,
            Err(e) if strict => return Err(e),
            Err(_) => continue,
        };
        let path = entry.path();
        if path.extension().and_then(|e| e.to_str()) == Some("tmp") {
            continue;
        }
        let target = dst.join(entry.file_name());
        if path.is_dir() {
            if let Err(e) = copy_dir_recursive(&path, &target, strict) {
                if strict {
                    return Err(e);
                }
            }
        } else if path.is_file() {
            if let Err(e) = copy_file_atomic(&path, &target) {
                if strict {
                    return Err(e);
                }
            }
        }
    }
    Ok(())
}

/// Moves `src` to `dst`: tries fast same-volume rename first when `dst` does not exist;
/// otherwise merges missing entries (never overwriting newer files in `dst`) and removes `src`.
fn move_or_merge_dir(src: &Path, dst: &Path) {
    if !dst.exists() {
        if let Some(parent) = dst.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if fs::rename(src, dst).is_ok() {
            return;
        }
    }
    if fs::create_dir_all(dst).is_err() {
        return;
    }
    let Ok(entries) = fs::read_dir(src) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        let target = dst.join(entry.file_name());
        if path.is_dir() {
            move_or_merge_dir(&path, &target);
        } else if path.is_file() {
            if !target.exists() {
                if fs::rename(&path, &target).is_err() {
                    let _ = copy_file_atomic(&path, &target);
                    let _ = fs::remove_file(&path);
                }
            } else {
                let _ = fs::remove_file(&path);
            }
        }
    }
    let _ = fs::remove_dir(src);
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    fn scratch(tag: &str) -> PathBuf {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("oly-paths-{tag}-{}-{n}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn migrates_legacy_caches_and_cleans_electron_allowlist_only() {
        let base = scratch("migrate");
        let roaming = base.join("roaming");
        let local = base.join("local");
        fs::create_dir_all(roaming.join("lyrics-cache")).unwrap();
        fs::write(roaming.join("lyrics-cache/a.json"), r#"{"ok":true}"#).unwrap();
        fs::create_dir_all(roaming.join("cover-cache")).unwrap();
        fs::write(roaming.join("cover-cache/c.img"), b"img").unwrap();
        fs::create_dir_all(roaming.join("motion-cache")).unwrap();
        fs::write(roaming.join("motion-cache/m.mp4"), b"mp4").unwrap();
        fs::create_dir_all(roaming.join("resources")).unwrap();
        fs::write(roaming.join("resources/PlayerVolume.ps1"), "ps1").unwrap();
        fs::create_dir_all(local.join("webview2-apple")).unwrap();
        fs::write(local.join("webview2-apple/cookie"), "tok").unwrap();

        // Electron legacy clutter + an unrelated user note file that must survive.
        fs::create_dir_all(roaming.join("GPUCache")).unwrap();
        fs::write(roaming.join("GPUCache/x"), "junk").unwrap();
        fs::write(roaming.join("Preferences"), "{}").unwrap();
        fs::write(roaming.join("song-offsets.json"), "{}").unwrap();
        fs::write(roaming.join("user-note.txt"), "keep me").unwrap();

        let paths = AppPaths::resolve_and_migrate(roaming.clone(), local.clone());
        assert_eq!(paths.data_dir(), roaming.as_path());
        assert_eq!(paths.local_dir(), local.as_path());
        assert!(!paths.is_custom());
        assert!(paths.lyrics_cache_dir().join("a.json").is_file());
        assert!(paths.cover_cache_dir().join("c.img").is_file());
        assert!(paths.motion_cache_dir().join("m.mp4").is_file());
        assert!(paths.player_volume_script().is_file());
        assert!(paths.webview2_apple_dir().join("cookie").is_file());

        assert!(!roaming.join("lyrics-cache").exists());
        assert!(!roaming.join("resources").exists());
        assert!(!roaming.join("GPUCache").exists());
        assert!(!roaming.join("Preferences").exists());
        assert!(!roaming.join("song-offsets.json").exists());
        assert!(roaming.join("user-note.txt").is_file(), "unknown user files must never be deleted");

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn relocate_to_custom_and_back_preserves_data_and_drains_cleanup_safely() {
        let base = scratch("relocate");
        let roaming = base.join("roaming");
        let local = base.join("local");
        let custom = base.join("custom-drive-root");
        fs::create_dir_all(&custom).unwrap();
        fs::write(custom.join("unrelated-user-file.txt"), "hands off").unwrap();

        let paths = AppPaths::resolve_and_migrate(roaming.clone(), local.clone());
        fs::write(paths.config_file(), r#"{"display":{}}"#).unwrap();
        fs::create_dir_all(paths.lyrics_cache_dir()).unwrap();
        fs::write(paths.lyrics_cache_dir().join("k.json"), "{}").unwrap();
        fs::create_dir_all(paths.translations_cache_dir()).unwrap();
        fs::write(paths.translations_cache_dir().join("t.json"), "{}").unwrap();

        // Reject nested directory.
        assert!(paths.relocate(Some(&roaming.join("nested"))).is_err());

        let outcome = paths.relocate(Some(&custom)).expect("relocate to custom");
        assert_eq!(outcome, RelocateOutcome::Migrated { target: custom.clone() });
        assert!(custom.join("config.json").is_file());
        assert!(custom.join("cache/lyrics/k.json").is_file());
        assert!(custom.join("cache/translations/t.json").is_file());

        // Simulated restart picks up custom root and cleans old default owned files.
        let reloaded = AppPaths::resolve_and_migrate(roaming.clone(), local.clone());
        assert!(reloaded.is_custom());
        assert_eq!(reloaded.data_dir(), custom.as_path());
        assert_eq!(reloaded.local_dir(), custom.as_path());
        assert!(!roaming.join("config.json").exists());
        assert!(!local.join("cache").exists());
        assert!(roaming.join(BOOTSTRAP_FILE).is_file());

        // Reset back to default must NOT delete unrelated files inside custom dir.
        let back = reloaded.relocate(None).expect("reset to default");
        assert_eq!(back, RelocateOutcome::Migrated { target: roaming.clone() });
        let after_reset = AppPaths::resolve_and_migrate(roaming.clone(), local.clone());
        assert!(!after_reset.is_custom());
        assert!(after_reset.config_file().is_file());
        assert!(after_reset.translations_cache_dir().join("t.json").is_file());
        assert!(!custom.join("config.json").exists());
        assert!(
            custom.join("unrelated-user-file.txt").is_file(),
            "relocate cleanup must never touch unrelated user files"
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    fn paths_overlap_detects_windows_extended_prefix() {
        let plain = Path::new(r"D:\OverLyricsData");
        let verbatim = Path::new(r"\\?\D:\OverLyricsData\sub");
        assert!(paths_overlap(plain, verbatim));
    }
}
