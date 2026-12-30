//! Bundled font registration, resolved relative to the executable.
//!
//! The renderer's family names (`Pretendard`, `檎风黑体 CHS`) only resolve if
//! the faces are installed in the text system before the first layout. A debug
//! run puts the exe in `target/debug`, a shipped run puts it in
//! `dist-experiment`; both carry `assets/fonts/*.ttf` beside them, so the same
//! lookup serves the dev tree and the installed bundle. A missing face is
//! reported and *not* substituted: the platform fallback chain takes over, and
//! the record says which family was asked for, so a CJK mismatch is visible in
//! the delivery notes instead of silently reshaping the window.
//!
//! The text system reports bundled and platform-installed families through one
//! list, so "the family resolves" and "we shipped the face" are different
//! facts. [`Registration`] keeps both: the delivery record must not call a face
//! bundled when it came from the machine's own font directory.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

/// One face found on disk.
pub struct Face {
    pub path: PathBuf,
    pub bytes: Vec<u8>,
}

/// What the text system knows after registration, split by where it came from.
pub struct Registration {
    /// Every family name the text system reports.
    pub all: Vec<String>,
    /// Families that only appeared because this process registered bytes from
    /// `assets/fonts`, i.e. the ones the delivery bundle actually carries.
    pub bundled: Vec<String>,
}

/// Candidate directories, in order: beside the exe, then beside the manifest.
///
/// The second entry is what makes `cargo run` work: the exe lives in
/// `target/<profile>` while the assets live in the crate's `../../assets`.
pub fn search_dirs() -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            out.push(dir.join("assets"));
            out.push(dir.join("assets").join("fonts"));
            // `target/debug/overlyrics.exe` -> `native/assets`.
            out.push(dir.join("..").join("..").join("assets"));
            out.push(dir.join("..").join("..").join("assets").join("fonts"));
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        out.push(cwd.join("assets"));
        out.push(cwd.join("assets").join("fonts"));
        out.push(cwd.join("native").join("assets"));
        out.push(cwd.join("native").join("assets").join("fonts"));
    }
    let manifest_assets = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..").join("assets");
    out.push(manifest_assets.clone());
    out.push(manifest_assets.join("fonts"));
    out
}

fn decode_font_bytes(path: &Path, raw: Vec<u8>) -> Option<Vec<u8>> {
    let lower = path
        .file_name()
        .and_then(|n| n.to_str())
        .map(str::to_ascii_lowercase)?;
    if lower.ends_with(".gz") {
        use std::io::Read;
        let mut dec = flate2::read::GzDecoder::new(raw.as_slice());
        let mut out = Vec::with_capacity(raw.len() * 2);
        dec.read_to_end(&mut out).ok()?;
        Some(out)
    } else {
        Some(raw)
    }
}

fn decompress_gz_static(raw: &[u8]) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut dec = flate2::read::GzDecoder::new(raw);
    let mut out = Vec::with_capacity(raw.len() * 2);
    dec.read_to_end(&mut out).ok()?;
    Some(out)
}

fn fnv1a64(bytes: &[u8]) -> u64 {
    let mut h = 0xcbf2_9ce4_8422_2325u64;
    for &b in bytes {
        h ^= u64::from(b);
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}

fn font_cache_dir() -> Option<PathBuf> {
    Some(oly_core::paths::AppPaths::global().fonts_cache_dir())
}

/// Decompresses an embedded `.otf.gz`/`.ttf.gz` once into `cache_dir` so DirectWrite
/// can memory-map the file instead of copying megabytes into private heap commit.
fn materialize_embedded_font(cache_dir: &Path, stem: &str, ext: &str, gz: &[u8]) -> Option<PathBuf> {
    std::fs::create_dir_all(cache_dir).ok()?;
    let target_name = format!("{stem}-{:016x}.{ext}", fnv1a64(gz));
    let target = cache_dir.join(&target_name);
    if std::fs::metadata(&target).is_ok_and(|m| m.len() > 0) {
        return Some(target);
    }
    let decoded = decompress_gz_static(gz)?;
    let tmp = cache_dir.join(format!("{target_name}.tmp.{}", std::process::id()));
    std::fs::write(&tmp, &decoded).ok()?;
    if std::fs::rename(&tmp, &target).is_err() {
        let _ = std::fs::remove_file(&tmp);
        if !std::fs::metadata(&target).is_ok_and(|m| m.len() > 0) {
            return None;
        }
    }
    let prefix = format!("{stem}-");
    if let Ok(entries) = std::fs::read_dir(cache_dir) {
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(s) = name.to_str() else { continue };
            if s.starts_with(&prefix)
                && (s.ends_with(".ttf") || s.ends_with(".otf"))
                && s != target_name
            {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    Some(target)
}

/// Lists discovered on-disk font paths (deduped identically to `collect`) without
/// reading uncompressed `.ttf`/`.otf` files into memory.
fn collect_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    let mut seen = BTreeSet::new();
    for dir in search_dirs() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()).map(str::to_string)
            else {
                continue;
            };
            let lower = name.to_ascii_lowercase();
            let is_font = lower.ends_with(".ttf")
                || lower.ends_with(".otf")
                || lower.ends_with(".ttf.gz")
                || lower.ends_with(".otf.gz");
            if !is_font {
                continue;
            }
            let dedup_key = lower.strip_suffix(".gz").unwrap_or(&lower).to_string();
            if !seen.insert(dedup_key) {
                continue;
            }
            if lower.starts_with("pretendardvariable.") && seen.contains("pretendard.ttf")
                || lower.starts_with("pretendard.") && seen.contains("pretendardvariable.ttf")
            {
                continue;
            }
            paths.push(path);
        }
    }
    paths
}

/// Read every `.ttf`/`.otf`/`.ttf.gz`/`.otf.gz` the search finds. Duplicate file names keep the
/// first hit, so an installed bundle is never mixed with the dev tree.
pub fn collect() -> Vec<Face> {
    let mut faces: Vec<Face> = Vec::new();
    let mut seen = BTreeSet::new();
    for dir in search_dirs() {
        let Ok(entries) = std::fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()).map(str::to_string)
            else {
                continue;
            };
            let lower = name.to_ascii_lowercase();
            let is_font = lower.ends_with(".ttf")
                || lower.ends_with(".otf")
                || lower.ends_with(".ttf.gz")
                || lower.ends_with(".otf.gz");
            if !is_font {
                continue;
            }
            let dedup_key = lower.strip_suffix(".gz").unwrap_or(&lower).to_string();
            if !seen.insert(dedup_key) {
                continue;
            }
            if lower.starts_with("pretendardvariable.") && seen.contains("pretendard.ttf")
                || lower.starts_with("pretendard.") && seen.contains("pretendardvariable.ttf")
            {
                continue;
            }
            if let Ok(raw) = std::fs::read(&path) {
                if let Some(bytes) = decode_font_bytes(&path, raw) {
                    faces.push(Face { path, bytes });
                }
            }
        }
    }
    faces
}

static MAPPED_FONT_PATHS: OnceLock<Vec<PathBuf>> = OnceLock::new();

const EMBEDDED_FONTS: &[(&str, &str, &[u8])] = &[
    (
        "Pretendard-Regular",
        "otf",
        include_bytes!("../../../../assets/fonts/Pretendard-Regular.otf.gz"),
    ),
    (
        "Pretendard-Medium",
        "otf",
        include_bytes!("../../../../assets/fonts/Pretendard-Medium.otf.gz"),
    ),
    (
        "Pretendard-SemiBold",
        "otf",
        include_bytes!("../../../../assets/fonts/Pretendard-SemiBold.otf.gz"),
    ),
    (
        "Pretendard-Bold",
        "otf",
        include_bytes!("../../../../assets/fonts/Pretendard-Bold.otf.gz"),
    ),
    (
        "Pretendard-ExtraBold",
        "otf",
        include_bytes!("../../../../assets/fonts/Pretendard-ExtraBold.otf.gz"),
    ),
    (
        "QynFlavorGroteskCHS-Medium",
        "otf",
        include_bytes!("../../../../assets/fonts/QynFlavorGroteskCHS-Medium.otf.gz"),
    ),
];

/// Disk paths of bundled/cached fonts registered with DirectWrite so secondary
/// renderers (`amll-lyrics-d3d11`) memory-map the exact same files with zero extra
/// private commit.
pub fn mapped_font_paths() -> &'static [PathBuf] {
    MAPPED_FONT_PATHS.get().map_or(&[], Vec::as_slice)
}

/// Decompresses the embedded fonts on demand when disk-mapped font paths are unavailable.
pub fn decompress_embedded_fonts() -> Vec<Vec<u8>> {
    std::thread::scope(|s| {
        let handles: Vec<_> = EMBEDDED_FONTS
            .iter()
            .map(|&(_, _, gz)| s.spawn(move || decompress_gz_static(gz)))
            .collect();
        handles
            .into_iter()
            .filter_map(|h| h.join().ok().flatten())
            .collect()
    })
}

/// Register the faces once and report what the text system ended up with.
///
/// The bundled set is the difference between the family list before and after
/// `add_fonts`; a name that was already there came from the platform, and a
/// name that appears afterwards came from the bytes beside the executable.
pub fn register(
    text_system: &std::sync::Arc<gpui::TextSystem>,
) -> anyhow::Result<Registration> {
    let disk_paths = collect_paths();
    let using_embedded = disk_paths.is_empty();
    let before: Option<BTreeSet<String>> = if using_embedded {
        None
    } else {
        Some(text_system.all_font_names().into_iter().collect())
    };
    if using_embedded {
        log::info!("no on-disk fonts beside the executable; using embedded hinted CFF Pretendard + Qinfeng Hei CHS faces");
        let cached_files: Option<Vec<PathBuf>> = font_cache_dir().and_then(|dir| {
            std::thread::scope(|s| {
                let handles: Vec<_> = EMBEDDED_FONTS
                    .iter()
                    .map(|&(stem, ext, gz)| {
                        let d = &dir;
                        s.spawn(move || materialize_embedded_font(d, stem, ext, gz))
                    })
                    .collect();
                let mut out = Vec::with_capacity(handles.len());
                for h in handles {
                    out.push(h.join().ok().flatten()?);
                }
                Some(out)
            })
        });
        let mapped_ok = match cached_files {
            Some(paths) => match text_system.add_font_files(paths.clone()) {
                Ok(()) => {
                    let _ = MAPPED_FONT_PATHS.set(paths);
                    true
                }
                Err(err) => {
                    log::warn!("disk-mapped embedded font registration failed ({err:#}); falling back to in-memory fonts");
                    false
                }
            },
            None => false,
        };
        if !mapped_ok {
            let payload: Vec<std::borrow::Cow<'static, [u8]>> = decompress_embedded_fonts()
                .into_iter()
                .map(std::borrow::Cow::Owned)
                .collect();
            if !payload.is_empty() {
                text_system.add_fonts(payload)?;
            }
        }
    } else {
        let mut file_paths = Vec::new();
        let mut mem_payload = Vec::new();
        for path in disk_paths {
            let is_gz = path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.to_ascii_lowercase().ends_with(".gz"));
            if !is_gz {
                log::info!("registering file-mapped font {}", path.display());
                file_paths.push(path);
            } else if let Ok(raw) = std::fs::read(&path) {
                let inner_name = path.file_stem().and_then(|s| s.to_str()).unwrap_or("font.ttf");
                let ext = if inner_name.to_ascii_lowercase().ends_with(".otf") {
                    "otf"
                } else {
                    "ttf"
                };
                let stem = inner_name
                    .strip_suffix(".otf")
                    .or_else(|| inner_name.strip_suffix(".OTF"))
                    .or_else(|| inner_name.strip_suffix(".ttf"))
                    .or_else(|| inner_name.strip_suffix(".TTF"))
                    .unwrap_or(inner_name);
                if let Some(cached) = font_cache_dir()
                    .and_then(|dir| materialize_embedded_font(&dir, stem, ext, &raw))
                {
                    log::info!("registering cached font {}", cached.display());
                    file_paths.push(cached);
                } else if let Some(bytes) = decode_font_bytes(&path, raw) {
                    log::info!("registering font {}", path.display());
                    mem_payload.push(std::borrow::Cow::Owned(bytes));
                }
            }
        }
        if !file_paths.is_empty() {
            match text_system.add_font_files(file_paths.clone()) {
                Ok(()) => {
                    let _ = MAPPED_FONT_PATHS.set(file_paths);
                }
                Err(err) => {
                    log::warn!("file-mapped font registration failed ({err:#}); retrying in-memory");
                    for path in file_paths {
                        if let Ok(bytes) = std::fs::read(&path) {
                            mem_payload.push(std::borrow::Cow::Owned(bytes));
                        }
                    }
                }
            }
        }
        if !mem_payload.is_empty() {
            text_system.add_fonts(mem_payload)?;
        }
    }
    let all = text_system.all_font_names();
    let bundled = if let Some(before) = before {
        all.iter()
            .filter(|name| !before.contains(*name))
            .cloned()
            .collect()
    } else {
        let (latin, cjk) = requested_families();
        all.iter()
            .filter(|name| {
                name.eq_ignore_ascii_case(latin)
                    || name.contains(latin)
                    || name.eq_ignore_ascii_case(cjk)
                    || name.contains(cjk)
            })
            .cloned()
            .collect()
    };
    Ok(Registration { all, bundled })
}

/// Which families the layout asks for, for the delivery record.
pub fn requested_families() -> (&'static str, &'static str) {
    ("Pretendard", "檎风黑体 CHS")
}

/// True when `names` contains a family the request needs (case-insensitive,
/// because the bundled face reports itself as `Pretendard`).
pub fn has_family(names: &[String], family: &str) -> bool {
    names
        .iter()
        .any(|name| name.eq_ignore_ascii_case(family) || name.contains(family))
}

/// Where one requested family came from, as the delivery record states it.
pub fn source_of(registration: &Registration, family: &str) -> &'static str {
    if has_family(&registration.bundled, family) {
        "bundled"
    } else if has_family(&registration.all, family) {
        "platform-installed"
    } else {
        "missing -> platform fallback"
    }
}

/// One-line CJK note reporting whether the default bundled CJK face (`檎风黑体 CHS`)
/// was loaded from the bundle, platform, or fell back.
pub fn cjk_status(registration: &Registration) -> String {
    let (_, cjk) = requested_families();
    format!("{cjk}: {}", source_of(registration, cjk))
}

const DEFAULT_PRIMARY_FONTS: &[(&str, &str)] = &[
    ("Pretendard", "Pretendard"),
    ("檎风黑体 CHS", "檎风黑体 CHS"),
    ("微软雅黑", "微软雅黑"),
    ("宋体", "宋体"),
    ("黑体", "黑体"),
    ("楷体", "楷体"),
    ("仿宋", "仿宋"),
    ("等线", "等线"),
    ("Consolas", "Consolas"),
];

const DEFAULT_TRANS_FONTS: &[(&str, &str)] = &[
    ("", "继承"),
    ("檎风黑体 CHS", "檎风黑体 CHS"),
    ("Pretendard", "Pretendard"),
    ("微软雅黑", "微软雅黑"),
    ("宋体", "宋体"),
    ("黑体", "黑体"),
    ("楷体", "楷体"),
    ("仿宋", "仿宋"),
    ("等线", "等线"),
    ("Consolas", "Consolas"),
];

struct SystemFontCatalog {
    primary: &'static [(&'static str, &'static str)],
    trans: &'static [(&'static str, &'static str)],
}

static SYSTEM_FONTS: OnceLock<SystemFontCatalog> = OnceLock::new();
static CUSTOM_INTERNED_FONTS: OnceLock<Mutex<Vec<&'static str>>> = OnceLock::new();

fn canonical_builtin_font(raw: &str) -> Option<&'static str> {
    match raw.trim() {
        "Pretendard" => Some("Pretendard"),
        "檎风黑体 CHS" | "檎風黑體 CHS" | "Qyn Flavor Grotesk CHS" => Some("檎风黑体 CHS"),
        "微软雅黑" | "Microsoft YaHei" => Some("微软雅黑"),
        "宋体" | "SimSun" => Some("宋体"),
        "黑体" | "SimHei" => Some("黑体"),
        "楷体" | "KaiTi" => Some("楷体"),
        "仿宋" | "FangSong" => Some("仿宋"),
        "等线" | "DengXian" => Some("等线"),
        "Consolas" => Some("Consolas"),
        _ => None,
    }
}

fn build_system_font_names(installed: &[String]) -> Vec<String> {
    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut out: Vec<String> = Vec::new();
    for &(name, _) in DEFAULT_PRIMARY_FONTS {
        seen.insert(name.to_ascii_lowercase());
        out.push(name.to_string());
    }
    let mut extras: Vec<String> = Vec::new();
    for raw in installed {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('@') {
            continue;
        }
        if canonical_builtin_font(trimmed).is_some() {
            continue;
        }
        let key = trimmed.to_ascii_lowercase();
        if seen.insert(key) {
            extras.push(trimmed.to_string());
        }
    }
    extras.sort_by(|a, b| a.to_ascii_lowercase().cmp(&b.to_ascii_lowercase()).then_with(|| a.cmp(b)));
    out.extend(extras);
    out
}

/// Initializes the process-wide system font dropdown catalog from the platform's
/// installed font list (`TextSystem::all_font_names()`). Safe to call multiple times;
/// only the first non-empty initialization takes effect.
pub fn init_system_font_catalog(installed: &[String]) {
    if installed.is_empty() || SYSTEM_FONTS.get().is_some() {
        return;
    }
    let names = build_system_font_names(installed);
    let interned: Vec<&'static str> = names
        .into_iter()
        .map(|s| {
            if let Some(builtin) = canonical_builtin_font(&s) {
                builtin
            } else {
                Box::leak(s.into_boxed_str()) as &'static str
            }
        })
        .collect();
    let primary_vec: Vec<(&'static str, &'static str)> =
        interned.iter().map(|&n| (n, n)).collect();
    let mut trans_vec: Vec<(&'static str, &'static str)> = Vec::with_capacity(interned.len() + 1);
    trans_vec.push(("", "继承"));
    // Keep 檎风黑体 CHS right after 继承 as the recommended default CJK translation font.
    trans_vec.push(("檎风黑体 CHS", "檎风黑体 CHS"));
    for &n in &interned {
        if n != "檎风黑体 CHS" {
            trans_vec.push((n, n));
        }
    }
    let _ = SYSTEM_FONTS.set(SystemFontCatalog {
        primary: Box::leak(primary_vec.into_boxed_slice()),
        trans: Box::leak(trans_vec.into_boxed_slice()),
    });
}

/// Option list for the primary lyric font picker (`fontFamily`).
pub fn primary_font_options() -> &'static [(&'static str, &'static str)] {
    SYSTEM_FONTS
        .get()
        .map(|c| c.primary)
        .unwrap_or(DEFAULT_PRIMARY_FONTS)
}

/// Option list for the translation lyric font picker (`transFontFamily`).
pub fn trans_font_options() -> &'static [(&'static str, &'static str)] {
    SYSTEM_FONTS
        .get()
        .map(|c| c.trans)
        .unwrap_or(DEFAULT_TRANS_FONTS)
}

/// Resolves a configured font family name to a static lifetime string so `Display`
/// stays `Copy`, supporting both bundled defaults and any installed system font.
pub fn resolve_font_family(value: &str) -> &'static str {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        return "Pretendard";
    }
    if let Some(builtin) = canonical_builtin_font(trimmed) {
        return builtin;
    }
    if let Some(cat) = SYSTEM_FONTS.get() {
        if let Some(&(canonical, _)) = cat
            .primary
            .iter()
            .find(|&&(name, _)| name.eq_ignore_ascii_case(trimmed))
        {
            return canonical;
        }
    }
    // Support custom system font names saved in config before catalog init (or from
    // another session) with a hard cap to prevent unbounded interning.
    const MAX_CUSTOM_INTERNED: usize = 128;
    let pool = CUSTOM_INTERNED_FONTS.get_or_init(|| Mutex::new(Vec::new()));
    let mut guard = pool.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(&existing) = guard.iter().find(|&&s| s.eq_ignore_ascii_case(trimmed)) {
        return existing;
    }
    if guard.len() < MAX_CUSTOM_INTERNED && trimmed.len() <= 128 {
        let leaked: &'static str = Box::leak(trimmed.to_string().into_boxed_str());
        guard.push(leaked);
        return leaked;
    }
    "Pretendard"
}

/// Path helper for the delivery bundle: the exe's own directory.
pub fn exe_dir() -> Option<PathBuf> {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::std::prelude::v1::test]
    fn system_font_catalog_filters_vertical_aliases_and_preserves_defaults() {
        let installed = vec![
            "@Microsoft YaHei".to_string(),
            "Segoe UI".to_string(),
            "Qyn Flavor Grotesk CHS".to_string(),
            "Arial".to_string(),
            "arial".to_string(),
            "   ".to_string(),
            "Noto Sans SC".to_string(),
        ];
        let names = build_system_font_names(&installed);
        assert_eq!(names[0], "Pretendard");
        assert_eq!(names[1], "檎风黑体 CHS");
        assert!(!names.iter().any(|n| n.starts_with('@')));
        assert_eq!(names.iter().filter(|n| n.eq_ignore_ascii_case("Arial")).count(), 1);
        assert!(names.contains(&"Noto Sans SC".to_string()));
        assert!(names.contains(&"Segoe UI".to_string()));
        assert_eq!(resolve_font_family("Qyn Flavor Grotesk CHS"), "檎风黑体 CHS");
        assert_eq!(resolve_font_family("Noto Sans SC"), "Noto Sans SC");
        assert_eq!(resolve_font_family(""), "Pretendard");
    }

    #[test]
    fn bundled_pretendard_faces_are_discoverable_from_search_dirs() {
        let faces = collect();
        let has_pretendard = faces.iter().any(|f| {
            f.path
                .file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with("Pretendard"))
        });
        assert!(has_pretendard, "search_dirs should locate bundled Pretendard font faces");
    }

    #[test]
    fn materialize_embedded_font_caches_and_prunes_stale_hashes() {
        use std::io::Write;
        let dir = std::env::temp_dir().join(format!("oly-font-cache-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let stale = dir.join("DemoFont-0000000000000000.ttf");
        std::fs::write(&stale, b"stale").unwrap();

        let mut enc = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::fast());
        enc.write_all(b"fake-ttf-payload-12345").unwrap();
        let gz = enc.finish().unwrap();

        let p1 = materialize_embedded_font(&dir, "DemoFont", "otf", &gz).expect("first write");
        assert!(p1.extension().is_some_and(|e| e == "otf"));
        assert_eq!(std::fs::read(&p1).unwrap(), b"fake-ttf-payload-12345");
        assert!(!stale.exists(), "older hash for same stem should be pruned");

        let p2 = materialize_embedded_font(&dir, "DemoFont", "otf", &gz).expect("cache hit");
        assert_eq!(p1, p2);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
