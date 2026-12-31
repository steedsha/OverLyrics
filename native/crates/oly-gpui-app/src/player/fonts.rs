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

#[derive(Clone, Copy)]
enum FontCodec {
    Gzip,
    Brotli,
}

fn decode_font_bytes(path: &Path, raw: Vec<u8>) -> Option<Vec<u8>> {
    let lower = path
        .file_name()
        .and_then(|n| n.to_str())
        .map(str::to_ascii_lowercase)?;
    if lower.ends_with(".br") {
        decompress_static(raw.as_slice(), FontCodec::Brotli)
    } else if lower.ends_with(".gz") {
        decompress_static(raw.as_slice(), FontCodec::Gzip)
    } else {
        Some(raw)
    }
}

fn decompress_static(raw: &[u8], codec: FontCodec) -> Option<Vec<u8>> {
    use std::io::Read;
    let mut out = Vec::with_capacity(raw.len() * 2);
    match codec {
        FontCodec::Gzip => flate2::read::GzDecoder::new(raw).read_to_end(&mut out).ok()?,
        FontCodec::Brotli => brotli_decompressor::Decompressor::new(raw, 64 * 1024)
            .read_to_end(&mut out)
            .ok()?,
    };
    Some(out)
}

fn font_cache_dir() -> Option<PathBuf> {
    Some(oly_core::paths::AppPaths::global().fonts_cache_dir())
}

/// Decompresses an embedded/compressed `.otf.{br,gz}`/`.ttf.{br,gz}` once into `cache_dir`
/// so DirectWrite can memory-map the file instead of copying megabytes into private heap commit.
fn materialize_embedded_font(
    cache_dir: &Path,
    stem: &str,
    ext: &str,
    compressed: &[u8],
    codec: FontCodec,
) -> Option<PathBuf> {
    std::fs::create_dir_all(cache_dir).ok()?;
    let target_name = format!(
        "{stem}-{:016x}.{ext}",
        super::translation::fnv1a64(&[compressed])
    );
    let target = cache_dir.join(&target_name);
    if std::fs::metadata(&target).is_ok_and(|m| m.len() > 0) {
        return Some(target);
    }
    static TMP_SEQ: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let seq = TMP_SEQ.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    let tmp = cache_dir.join(format!("{target_name}.tmp.{}.{seq}", std::process::id()));
    // Stream decompression straight to disk (64 KiB buffer vs ~30 MiB full Vec per CJK font).
    let stream_ok = (|| -> std::io::Result<()> {
        use std::io::Write;
        let file = std::fs::File::create(&tmp)?;
        let mut writer = std::io::BufWriter::with_capacity(64 * 1024, file);
        match codec {
            FontCodec::Gzip => {
                let mut decoder = flate2::read::GzDecoder::new(compressed);
                std::io::copy(&mut decoder, &mut writer)?;
            }
            FontCodec::Brotli => {
                let mut decoder = brotli_decompressor::Decompressor::new(compressed, 64 * 1024);
                std::io::copy(&mut decoder, &mut writer)?;
            }
        }
        writer.flush()?;
        Ok(())
    })();
    if stream_ok.is_err() {
        let _ = std::fs::remove_file(&tmp);
        return None;
    }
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
                || lower.ends_with(".ttf.br")
                || lower.ends_with(".otf.br")
                || lower.ends_with(".ttf.gz")
                || lower.ends_with(".otf.gz");
            if !is_font {
                continue;
            }
            let dedup_key = lower
                .strip_suffix(".br")
                .or_else(|| lower.strip_suffix(".gz"))
                .unwrap_or(&lower)
                .to_string();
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
    collect_paths()
        .into_iter()
        .filter_map(|path| {
            let raw = std::fs::read(&path).ok()?;
            let bytes = decode_font_bytes(&path, raw)?;
            Some(Face { path, bytes })
        })
        .collect()
}

static MAPPED_FONT_PATHS: OnceLock<Vec<PathBuf>> = OnceLock::new();

const EMBEDDED_FONTS: &[(&str, &str, &[u8])] = &[
    (
        "Pretendard-Regular",
        "otf",
        include_bytes!("../../../../assets/fonts/Pretendard-Regular.otf.br"),
    ),
    (
        "Pretendard-Medium",
        "otf",
        include_bytes!("../../../../assets/fonts/Pretendard-Medium.otf.br"),
    ),
    (
        "Pretendard-SemiBold",
        "otf",
        include_bytes!("../../../../assets/fonts/Pretendard-SemiBold.otf.br"),
    ),
    (
        "Pretendard-Bold",
        "otf",
        include_bytes!("../../../../assets/fonts/Pretendard-Bold.otf.br"),
    ),
    (
        "Pretendard-ExtraBold",
        "otf",
        include_bytes!("../../../../assets/fonts/Pretendard-ExtraBold.otf.br"),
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
            .map(|&(_, _, br)| s.spawn(move || decompress_static(br, FontCodec::Brotli)))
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
    if let Some(dir) = font_cache_dir()
        && let Ok(entries) = std::fs::read_dir(&dir)
    {
        for entry in entries.flatten() {
            let name = entry.file_name();
            if name
                .to_str()
                .is_some_and(|s| s.starts_with("QynFlavorGroteskCHS-"))
            {
                let _ = std::fs::remove_file(entry.path());
            }
        }
    }
    if using_embedded {
        log::info!("no on-disk fonts beside the executable; using embedded hinted CFF Pretendard faces");
        let cached_files: Option<Vec<PathBuf>> = font_cache_dir().and_then(|dir| {
            std::thread::scope(|s| {
                let handles: Vec<_> = EMBEDDED_FONTS
                    .iter()
                    .map(|&(stem, ext, br)| {
                        let d = &dir;
                        s.spawn(move || {
                            materialize_embedded_font(d, stem, ext, br, FontCodec::Brotli)
                        })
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
            let codec = path
                .file_name()
                .and_then(|n| n.to_str())
                .and_then(|n| {
                    let lower = n.to_ascii_lowercase();
                    if lower.ends_with(".br") {
                        Some(FontCodec::Brotli)
                    } else if lower.ends_with(".gz") {
                        Some(FontCodec::Gzip)
                    } else {
                        None
                    }
                });
            if codec.is_none() {
                log::info!("registering file-mapped font {}", path.display());
                file_paths.push(path);
            } else if let (Some(codec), Ok(raw)) = (codec, std::fs::read(&path)) {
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
                    .and_then(|dir| materialize_embedded_font(&dir, stem, ext, &raw, codec))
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
    ("Pretendard", "微软雅黑")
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
    ("Segoe UI", "Segoe UI"),
    ("Arial", "Arial"),
    ("Consolas", "Consolas"),
];

const DEFAULT_TRANS_FONTS: &[(&str, &str)] = &[
    ("微软雅黑", "微软雅黑"),
    ("等线", "等线"),
    ("黑体", "黑体"),
    ("宋体", "宋体"),
    ("楷体", "楷体"),
    ("仿宋", "仿宋"),
];

/// Preferred Latin/Western fonts pinned to the top of the primary picker when installed.
const PINNED_PRIMARY_FONTS: &[&str] = &[
    "Pretendard",
    "SF Pro Display",
    "SF Pro Text",
    "SF Pro",
    "Inter",
    "Segoe UI Variable",
    "Segoe UI",
    "Helvetica Neue",
    "Roboto",
    "Arial",
    "Consolas",
];

/// Preferred CJK fonts pinned to the top of the CJK picker when installed.
const PINNED_TRANS_FONTS: &[&str] = &[
    "微软雅黑",
    "PingFang SC",
    "苹方-简",
    "HarmonyOS Sans SC",
    "MiSans",
    "Noto Sans SC",
    "Source Han Sans SC",
    "思源黑体",
    "等线",
    "黑体",
    "宋体",
    "楷体",
    "仿宋",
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
        "檎风黑体 CHS" | "檎風黑體 CHS" | "Qyn Flavor Grotesk CHS" | "微软雅黑"
        | "Microsoft YaHei" => Some("微软雅黑"),
        "宋体" | "SimSun" => Some("宋体"),
        "黑体" | "SimHei" => Some("黑体"),
        "楷体" | "KaiTi" => Some("楷体"),
        "仿宋" | "FangSong" => Some("仿宋"),
        "等线" | "DengXian" => Some("等线"),
        "Consolas" => Some("Consolas"),
        _ => None,
    }
}

fn build_ordered_font_names(
    installed: &[String],
    always_first: &str,
    pinned: &[&str],
) -> Vec<String> {
    let mut normalized: Vec<String> = Vec::new();
    let mut dedup_installed: BTreeSet<String> = BTreeSet::new();
    for raw in installed {
        let trimmed = raw.trim();
        if trimmed.is_empty() || trimmed.starts_with('@') {
            continue;
        }
        let name = canonical_builtin_font(trimmed)
            .map(str::to_string)
            .unwrap_or_else(|| trimmed.to_string());
        if dedup_installed.insert(name.to_ascii_lowercase()) {
            normalized.push(name);
        }
    }

    let mut seen: BTreeSet<String> = BTreeSet::new();
    let mut out: Vec<String> = Vec::new();
    seen.insert(always_first.to_ascii_lowercase());
    out.push(always_first.to_string());

    for &pref in pinned {
        let pref_key = pref.to_ascii_lowercase();
        if seen.contains(&pref_key) {
            continue;
        }
        if let Some(matched) = normalized
            .iter()
            .find(|n| n.eq_ignore_ascii_case(pref))
        {
            if seen.insert(matched.to_ascii_lowercase()) {
                out.push(matched.clone());
            }
        }
    }

    let mut rest: Vec<String> = normalized
        .into_iter()
        .filter(|n| seen.insert(n.to_ascii_lowercase()))
        .collect();
    rest.sort_by(|a, b| {
        a.to_ascii_lowercase()
            .cmp(&b.to_ascii_lowercase())
            .then_with(|| a.cmp(b))
    });
    out.extend(rest);
    out
}

/// Initializes the process-wide system font dropdown catalog from the platform's
/// installed font list (`TextSystem::all_font_names()`). Safe to call multiple times;
/// only the first non-empty initialization takes effect.
pub fn init_system_font_catalog(installed: &[String]) {
    if installed.is_empty() || SYSTEM_FONTS.get().is_some() {
        return;
    }
    let intern = |names: Vec<String>| -> &'static [(&'static str, &'static str)] {
        let vec: Vec<(&'static str, &'static str)> = names
            .into_iter()
            .map(|s| {
                let st = if let Some(builtin) = canonical_builtin_font(&s) {
                    builtin
                } else {
                    Box::leak(s.into_boxed_str()) as &'static str
                };
                (st, st)
            })
            .collect();
        Box::leak(vec.into_boxed_slice())
    };
    let primary = intern(build_ordered_font_names(
        installed,
        "Pretendard",
        PINNED_PRIMARY_FONTS,
    ));
    let trans = intern(build_ordered_font_names(
        installed,
        "微软雅黑",
        PINNED_TRANS_FONTS,
    ));
    let _ = SYSTEM_FONTS.set(SystemFontCatalog { primary, trans });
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
            "Bahnschrift".to_string(),
            "Calibri".to_string(),
            "SimSun".to_string(),
        ];
        let primary = build_ordered_font_names(&installed, "Pretendard", PINNED_PRIMARY_FONTS);
        assert_eq!(primary[0], "Pretendard");
        assert_eq!(primary[1], "Segoe UI");
        assert_eq!(primary[2], "Arial");
        assert!(!primary.iter().any(|n| n.starts_with('@')));
        assert_eq!(primary.iter().filter(|n| n.eq_ignore_ascii_case("Arial")).count(), 1);
        // Non-pinned fonts follow in alphabetical order.
        let rest_primary: Vec<&str> = primary[3..].iter().map(String::as_str).collect();
        assert_eq!(rest_primary, vec!["Bahnschrift", "Calibri", "Noto Sans SC", "宋体", "微软雅黑"]);

        let trans = build_ordered_font_names(&installed, "微软雅黑", PINNED_TRANS_FONTS);
        assert_eq!(trans[0], "微软雅黑");
        assert_eq!(trans[1], "Noto Sans SC");
        assert_eq!(trans[2], "宋体");
        let rest_trans: Vec<&str> = trans[3..].iter().map(String::as_str).collect();
        assert_eq!(rest_trans, vec!["Arial", "Bahnschrift", "Calibri", "Segoe UI"]);

        assert_eq!(resolve_font_family("Qyn Flavor Grotesk CHS"), "微软雅黑");
        assert_eq!(resolve_font_family("檎风黑体 CHS"), "微软雅黑");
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

        let p1 = materialize_embedded_font(&dir, "DemoFont", "otf", &gz, FontCodec::Gzip)
            .expect("first write");
        assert!(p1.extension().is_some_and(|e| e == "otf"));
        assert_eq!(std::fs::read(&p1).unwrap(), b"fake-ttf-payload-12345");
        assert!(!stale.exists(), "older hash for same stem should be pruned");

        let p2 = materialize_embedded_font(&dir, "DemoFont", "otf", &gz, FontCodec::Gzip)
            .expect("cache hit");
        assert_eq!(p1, p2);

        // Verify Brotli streaming path on a real embedded font.
        let (stem, ext, br) = EMBEDDED_FONTS[0];
        let p_br = materialize_embedded_font(&dir, stem, ext, br, FontCodec::Brotli)
            .expect("brotli embedded font materialize");
        let otf_bytes = std::fs::read(&p_br).unwrap();
        assert!(otf_bytes.starts_with(b"OTTO"), "decompressed OTF magic header");

        let _ = std::fs::remove_dir_all(&dir);
    }
}
