use std::sync::{Arc, Condvar, Mutex};

#[cfg(windows)]
use super::motion_worker::GenerationTransport;

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) enum ArtworkSourceKey {
    Uri(String),
    BytesHash(u64, usize),
}

#[derive(Clone)]
pub enum ArtworkInput {
    Uri(String),
    Bytes(Arc<[u8]>),
}

type ArtworkJob = (
    u64,
    Option<ArtworkInput>,
    Option<oly_engine::hd_cover::CoverTrackInput>,
    bool,
);

#[derive(Default)]
struct HdCoverState {
    job: Option<(u64, oly_engine::hd_cover::CoverTrackInput, u32, Option<[u8; 8 * 8 * 3]>, bool)>,
    clear_memory: bool,
    trim_expired: bool,
    stop: bool,
}

const STALE_SMTC_FALLBACK_TIMEOUT: std::time::Duration = std::time::Duration::from_millis(2500);

/// Downsamples a cover RGBA image to an 8×8 average RGB fingerprint for fast
/// anti-wrong-cover validation before swapping SMTC art with an HD or motion lookup.
pub(crate) fn cover_thumb8(cover: &crate::player::scene::Cover) -> [u8; 8 * 8 * 3] {
    let mut out = [0u8; 8 * 8 * 3];
    let w = cover.width as usize;
    let h = cover.height as usize;
    if w == 0 || h == 0 || cover.rgba.pixels.len() < w * h * 4 {
        return out;
    }
    for gy in 0..8 {
        let y0 = gy * h / 8;
        let y1 = ((gy + 1) * h / 8).max(y0 + 1).min(h);
        for gx in 0..8 {
            let x0 = gx * w / 8;
            let x1 = ((gx + 1) * w / 8).max(x0 + 1).min(w);
            let mut r = 0u64;
            let mut g = 0u64;
            let mut b = 0u64;
            let mut count = 0u64;
            for y in y0..y1 {
                let row = y * w * 4;
                for x in x0..x1 {
                    let i = row + x * 4;
                    r += u64::from(cover.rgba.pixels[i]);
                    g += u64::from(cover.rgba.pixels[i + 1]);
                    b += u64::from(cover.rgba.pixels[i + 2]);
                    count += 1;
                }
            }
            if count > 0 {
                let idx = (gy * 8 + gx) * 3;
                out[idx] = (r / count) as u8;
                out[idx + 1] = (g / count) as u8;
                out[idx + 2] = (b / count) as u8;
            }
        }
    }
    out
}

fn thumbs_look_similar(a: &[u8; 8 * 8 * 3], b: &[u8; 8 * 8 * 3]) -> bool {
    thumbs_look_similar_with_thresholds(a, b, 36.0, 0.72, 22.0)
}

pub(super) fn thumbs_look_similar_with_thresholds(
    a: &[u8; 8 * 8 * 3],
    b: &[u8; 8 * 8 * 3],
    max_mae: f32,
    min_corr: f32,
    flat_max_mae: f32,
) -> bool {
    let n = a.len() as f32;
    let mut diff_sum = 0.0f32;
    let mut sum_a = 0.0f32;
    let mut sum_b = 0.0f32;
    for i in 0..a.len() {
        let av = a[i] as f32;
        let bv = b[i] as f32;
        diff_sum += (av - bv).abs();
        sum_a += av;
        sum_b += bv;
    }
    let mean_diff = diff_sum / n;
    let mean_a = sum_a / n;
    let mean_b = sum_b / n;
    let mut cov = 0.0f32;
    let mut var_a = 0.0f32;
    let mut var_b = 0.0f32;
    for i in 0..a.len() {
        let da = a[i] as f32 - mean_a;
        let db = b[i] as f32 - mean_b;
        cov += da * db;
        var_a += da * da;
        var_b += db * db;
    }
    // Near-flat solid covers have negligible variance; fall back to tight MAE.
    if var_a < 16.0 * n || var_b < 16.0 * n {
        return mean_diff <= flat_max_mae;
    }
    let corr = cov / (var_a * var_b).sqrt();
    // Require both close average tone and strong spatial/color correlation so
    // distinct editions (e.g. REVELATION vs Revelación) and unrelated dark covers fail.
    mean_diff <= max_mae && corr >= min_corr
}

/// Detects Apple Music / SMTC track-change races where a new track arrives with
/// byte-identical thumbnail art from the previous track on a clearly different album.
/// Only triggers when BOTH tracks carry non-empty, distinct album names so players
/// that omit SMTC `AlbumTitle` never false-positive when switching same-album tracks.
fn is_stale_smtc_cover(
    prev: Option<(u64, (usize, u64), &str, &str)>,
    generation: u64,
    cover_sig: (usize, u64),
    track: Option<&oly_engine::hd_cover::CoverTrackInput>,
) -> bool {
    let Some((prev_gen, prev_sig, prev_album, _prev_title)) = prev else {
        return false;
    };
    if prev_gen == generation || prev_sig != cover_sig {
        return false;
    }
    let Some(t) = track else {
        return false;
    };
    let cur_album = t.album.trim().to_ascii_lowercase();
    !prev_album.is_empty() && !cur_album.is_empty() && prev_album != cur_album
}

#[derive(Default)]
struct ArtworkPending {
    job: Option<ArtworkJob>,
    stop: bool,
}

/// Decode off the render thread. Latest-wins queue: rapid track skips always
/// overwrite the pending slot instead of silently dropping the newest track.
pub struct ArtworkWorker {
    pending: Arc<(Mutex<ArtworkPending>, Condvar)>,
    hd_pending: Option<Arc<(Mutex<HdCoverState>, Condvar)>>,
    latest_gen: Arc<std::sync::atomic::AtomicU64>,
    output: Arc<Mutex<Option<(u64, Option<crate::player::scene::Cover>, bool)>>>,
}
impl ArtworkWorker {
    pub fn start() -> Self {
        Self::start_inner(None, STALE_SMTC_FALLBACK_TIMEOUT)
    }

    pub fn start_with_hd(cache_dir: std::path::PathBuf) -> Self {
        Self::start_inner(Some(cache_dir), STALE_SMTC_FALLBACK_TIMEOUT)
    }

    fn start_inner(
        hd_cache_dir: Option<std::path::PathBuf>,
        stale_fallback_timeout: std::time::Duration,
    ) -> Self {
        let pending = Arc::new((Mutex::new(ArtworkPending::default()), Condvar::new()));
        let output = Arc::new(Mutex::new(None));
        let latest_gen = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let hd_installed_gen = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let hd_pending = hd_cache_dir.map(|cache_dir| {
            let state = Arc::new((Mutex::new(HdCoverState::default()), Condvar::new()));
            let st = state.clone();
            let hd_out = output.clone();
            let hd_gen = latest_gen.clone();
            let hd_done_gen = hd_installed_gen.clone();
            std::thread::Builder::new()
                .name("hd-cover-live".into())
                .spawn(move || {
                    let mut resolver = oly_engine::hd_cover::HdCoverResolver::new(cache_dir);
                    #[cfg(windows)]
                    let raw_transport = oly_platform_win::http::NativeHttp;
                    loop {
                        let (job, clear, trim_expired) = {
                            let (lock, wake) = &*st;
                            let mut s = lock.lock().unwrap_or_else(|e| e.into_inner());
                            while !s.stop && s.job.is_none() && !s.clear_memory && !s.trim_expired {
                                s = wake.wait(s).unwrap_or_else(|e| e.into_inner());
                            }
                            if s.stop {
                                return;
                            }
                            let clear = std::mem::take(&mut s.clear_memory);
                            let trim_expired = std::mem::take(&mut s.trim_expired);
                            (s.job.take(), clear, trim_expired)
                        };
                        if clear {
                            resolver.clear_memory();
                        } else if trim_expired {
                            let now_ms = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map_or(0, |d| d.as_millis() as u64);
                            resolver.prune_expired(now_ms);
                        }
                        let Some((generation, track, smtc_min_dim, smtc_thumb, allow_clear_on_miss)) = job else {
                            continue;
                        };
                        if hd_gen.load(std::sync::atomic::Ordering::Acquire) != generation {
                            continue;
                        }
                        #[cfg(windows)]
                        {
                            let transport = GenerationTransport {
                                inner: &raw_transport,
                                expected: generation,
                                current: &hd_gen,
                            };
                            let now_ms = std::time::SystemTime::now()
                                .duration_since(std::time::UNIX_EPOCH)
                                .map_or(0, |d| d.as_millis() as u64);
                            let mut accepted_cover: Option<crate::player::scene::Cover> = None;
                            let res = resolver.resolve_with_validator(&track, now_ms, &transport, |bytes| {
                                // Fast header-only dimension gate avoids full decode/resize/blur on
                                // candidates that cannot beat the current SMTC artwork resolution.
                                if let Ok(reader) = image::ImageReader::new(std::io::Cursor::new(bytes))
                                    .with_guessed_format()
                                    && let Ok((w, h)) = reader.into_dimensions()
                                    && w.min(h) <= smtc_min_dim
                                {
                                    return false;
                                }
                                let Ok(hd_cover) = crate::player::scene::decode_cover(bytes) else {
                                    return false;
                                };
                                let hd_min = hd_cover.width.min(hd_cover.height);
                                if hd_min <= smtc_min_dim {
                                    return false;
                                }
                                let similar = smtc_thumb.as_ref().is_none_or(|st| {
                                    let ht = cover_thumb8(&hd_cover);
                                    thumbs_look_similar(st, &ht)
                                });
                                if !similar {
                                    return false;
                                }
                                accepted_cover = Some(hd_cover);
                                true
                            });
                            if hd_gen.load(std::sync::atomic::Ordering::Acquire) != generation {
                                continue;
                            }
                            if let Some(hd_cover) = accepted_cover {
                                let hd_min = hd_cover.width.min(hd_cover.height);
                                if hd_gen.load(std::sync::atomic::Ordering::Acquire) == generation {
                                    log::info!(
                                        "hd cover upgraded '{}' ({smtc_min_dim} -> {hd_min}, src={:?})",
                                        track.title,
                                        res.source
                                    );
                                    hd_done_gen
                                        .store(generation, std::sync::atomic::Ordering::Release);
                                    let mut guard =
                                        hd_out.lock().unwrap_or_else(|e| e.into_inner());
                                    *guard = Some((generation, Some(hd_cover), true));
                                }
                            } else {
                                log::info!(
                                    "hd cover miss '{}' (album='{}', smtc_min={smtc_min_dim}, reason={:?})",
                                    track.title,
                                    track.album,
                                    res.reason
                                );
                                // Only signal a definitive empty cover when SMTC had no cover at all
                                // (never wipe when a held stale-SMTC fallback is pending release).
                                if allow_clear_on_miss
                                    && smtc_thumb.is_none()
                                    && hd_gen.load(std::sync::atomic::Ordering::Acquire) == generation
                                {
                                    let mut guard =
                                        hd_out.lock().unwrap_or_else(|e| e.into_inner());
                                    if guard.is_none() {
                                        *guard = Some((generation, None, true));
                                    }
                                }
                            }
                        }
                        #[cfg(not(windows))]
                        let _ = (
                            &mut resolver,
                            &hd_done_gen,
                            generation,
                            track,
                            smtc_min_dim,
                            smtc_thumb,
                            allow_clear_on_miss,
                        );
                    }
                })
                .expect("start hd cover worker");
            state
        });
        let p = pending.clone();
        let out = output.clone();
        let hd_for_worker = hd_pending.clone();
        let worker_gen = latest_gen.clone();
        let worker_hd_done = hd_installed_gen;
        std::thread::Builder::new()
            .name("artwork-live".into())
            .spawn(move || {
                let mut prev_smtc: Option<(u64, (usize, u64), String, String)> = None;
                let mut stale_fallback: Option<(
                    u64,
                    std::time::Instant,
                    crate::player::scene::Cover,
                    Option<(String, String)>,
                )> = None;
                loop {
                    let job = {
                        let (lock, wake) = &*p;
                        let mut s = lock.lock().unwrap_or_else(|e| e.into_inner());
                        loop {
                            if s.stop {
                                return;
                            }
                            if s.job.is_some() {
                                break s.job.take();
                            }
                            if let Some((fb_gen, deadline, _, _)) = stale_fallback.as_ref() {
                                let cur_gen =
                                    worker_gen.load(std::sync::atomic::Ordering::Acquire);
                                let hd_done =
                                    worker_hd_done.load(std::sync::atomic::Ordering::Acquire);
                                if cur_gen != *fb_gen || hd_done == *fb_gen {
                                    stale_fallback = None;
                                    continue;
                                }
                                let now = std::time::Instant::now();
                                if now >= *deadline {
                                    break None;
                                }
                                let (guard, _) = wake
                                    .wait_timeout(s, deadline.saturating_duration_since(now))
                                    .unwrap_or_else(|e| e.into_inner());
                                s = guard;
                            } else {
                                s = wake.wait(s).unwrap_or_else(|e| e.into_inner());
                            }
                        }
                    };
                    let Some((generation, source, track, hd_enabled)) = job else {
                        if let Some((fb_gen, _, fb_cover, fb_meta)) = stale_fallback.take() {
                            let cur_gen = worker_gen.load(std::sync::atomic::Ordering::Acquire);
                            let hd_done =
                                worker_hd_done.load(std::sync::atomic::Ordering::Acquire);
                            if cur_gen == fb_gen && hd_done != fb_gen {
                                if let Some((album, title)) = fb_meta {
                                    prev_smtc = Some((fb_gen, fb_cover.sig, album, title));
                                }
                                log::info!(
                                    "smtc stale-cover fallback released after timeout (gen={fb_gen})"
                                );
                                *out.lock().unwrap_or_else(|e| e.into_inner()) =
                                    Some((fb_gen, Some(fb_cover), false));
                            }
                        }
                        continue;
                    };
                    stale_fallback = None;
                    let cover = source.and_then(|source| {
                        let result = match source {
                            ArtworkInput::Bytes(bytes) => {
                                crate::player::scene::decode_cover(&bytes)
                            }
                            ArtworkInput::Uri(source) => {
                                use base64::Engine;
                                if source.starts_with("data:") {
                                    source
                                        .split_once(',')
                                        .ok_or_else(|| anyhow::anyhow!("invalid cover URI"))
                                        .and_then(|(_, data)| {
                                            Ok(base64::engine::general_purpose::STANDARD.decode(data)?)
                                        })
                                        .and_then(|bytes| crate::player::scene::decode_cover(&bytes))
                                } else {
                                    crate::player::scene::decode_cover_file(std::path::Path::new(&source))
                                }
                            }
                        };
                        match result {
                            Ok(cover) => Some(cover),
                            Err(e) => {
                                log::warn!("live artwork: {e:#}");
                                None
                            }
                        }
                    });
                    let smtc_min_dim = cover.as_ref().map_or(0, |c| c.width.min(c.height));
                    let stale_smtc = cover.as_ref().is_some_and(|c| {
                        is_stale_smtc_cover(
                            prev_smtc
                                .as_ref()
                                .map(|(g, s, a, t)| (*g, *s, a.as_str(), t.as_str())),
                            generation,
                            c.sig,
                            track.as_ref(),
                        )
                    });
                    if let (Some(c), Some(t)) = (cover.as_ref(), track.as_ref()) {
                        if !stale_smtc {
                            prev_smtc = Some((
                                generation,
                                c.sig,
                                t.album.trim().to_ascii_lowercase(),
                                t.title.trim().to_ascii_lowercase(),
                            ));
                        }
                    }
                    if stale_smtc {
                        if let Some(t) = track.as_ref() {
                            log::info!(
                                "smtc cover stale for '{}' (album='{}', same sig as prev track); holding briefly for retry/hd",
                                t.title,
                                t.album
                            );
                        }
                    }
                    // When SMTC handed us the previous track's exact thumbnail bytes for a new
                    // album, skip the similarity gate so HD lookup can replace it with real art.
                    let smtc_thumb = if stale_smtc {
                        None
                    } else {
                        cover.as_ref().map(cover_thumb8)
                    };
                    let hd_min_dim = if stale_smtc { 0 } else { smtc_min_dim };
                    let had_smtc_cover = cover.is_some();
                    if worker_gen.load(std::sync::atomic::Ordering::Acquire) == generation {
                        // Do not install the stale cover immediately; hold it briefly so SMTC
                        // retry / HD lookup can swap in fresh art, then release on timeout if
                        // both tracks genuinely share the same cover image.
                        if !stale_smtc && cover.is_some() {
                            *out.lock().unwrap_or_else(|e| e.into_inner()) =
                                Some((generation, cover, false));
                        } else if stale_smtc {
                            if let Some(held) = cover {
                                let meta = track.as_ref().map(|t| {
                                    (
                                        t.album.trim().to_ascii_lowercase(),
                                        t.title.trim().to_ascii_lowercase(),
                                    )
                                });
                                stale_fallback = Some((
                                    generation,
                                    std::time::Instant::now() + stale_fallback_timeout,
                                    held,
                                    meta,
                                ));
                            }
                        } else if !hd_enabled {
                            *out.lock().unwrap_or_else(|e| e.into_inner()) =
                                Some((generation, None, false));
                        }
                        // Upgrade low-res SMTC thumbnails (< cover_max_edge, min 1000px) so Fusion stays crisp.
                        let hd_trigger = crate::player::scene::cover_max_edge().min(1000);
                        if hd_enabled && hd_min_dim < hd_trigger {
                            if let (Some(hd), Some(track)) = (&hd_for_worker, track) {
                                let allow_clear_on_miss = !had_smtc_cover;
                                let (lock, wake) = &**hd;
                                lock.lock().unwrap_or_else(|e| e.into_inner()).job = Some((
                                    generation,
                                    track,
                                    hd_min_dim,
                                    smtc_thumb,
                                    allow_clear_on_miss,
                                ));
                                wake.notify_one();
                            }
                        }
                    }
                }
            })
            .expect("start artwork worker");
        Self {
            pending,
            hd_pending,
            latest_gen,
            output,
        }
    }
    pub fn submit(&self, generation: u64, source: Option<String>) -> bool {
        self.submit_with_track(generation, source, None)
    }
    pub fn submit_with_track(
        &self,
        generation: u64,
        source: Option<String>,
        track: Option<oly_engine::hd_cover::CoverTrackInput>,
    ) -> bool {
        self.submit_input(generation, source.map(ArtworkInput::Uri), track, true)
    }
    pub fn submit_input(
        &self,
        generation: u64,
        source: Option<ArtworkInput>,
        track: Option<oly_engine::hd_cover::CoverTrackInput>,
        hd_enabled: bool,
    ) -> bool {
        self.latest_gen
            .store(generation, std::sync::atomic::Ordering::Release);
        let (lock, wake) = &*self.pending;
        lock.lock().unwrap_or_else(|e| e.into_inner()).job =
            Some((generation, source, track, hd_enabled));
        wake.notify_one();
        true
    }
    pub fn clear_hd_memory(&self) {
        if let Some(hd) = &self.hd_pending {
            let (lock, wake) = &**hd;
            let mut s = lock.lock().unwrap_or_else(|e| e.into_inner());
            s.job = None;
            s.clear_memory = true;
            wake.notify_one();
        }
    }
    pub fn trim_expired(&self) {
        if let Some(hd) = &self.hd_pending {
            let (lock, wake) = &**hd;
            let mut s = lock.lock().unwrap_or_else(|e| e.into_inner());
            s.trim_expired = true;
            wake.notify_one();
        }
    }
    pub fn has_result(&self) -> bool {
        self.output.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }
    pub fn take(&self) -> Option<(u64, Option<crate::player::scene::Cover>, bool)> {
        self.output.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

impl Drop for ArtworkWorker {
    fn drop(&mut self) {
        {
            let (lock, wake) = &*self.pending;
            lock.lock().unwrap_or_else(|e| e.into_inner()).stop = true;
            wake.notify_one();
        }
        if let Some(hd) = &self.hd_pending {
            let (lock, wake) = &**hd;
            lock.lock().unwrap_or_else(|e| e.into_inner()).stop = true;
            wake.notify_one();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stale_smtc_cover_flags_different_album_only() {
        let sig = (1234usize, 99u64);
        let gloria = oly_engine::hd_cover::CoverTrackInput {
            title: "GLORIA".into(),
            artist: "G.E.M.".into(),
            album: "Revelation".into(),
        };
        let same_album = oly_engine::hd_cover::CoverTrackInput {
            title: "21".into(),
            artist: "Gracie Abrams".into(),
            album: "minor".into(),
        };
        assert!(is_stale_smtc_cover(Some((1, sig, "minor", "21")), 2, sig, Some(&gloria)));
        assert!(!is_stale_smtc_cover(Some((1, sig, "minor", "21")), 2, sig, Some(&same_album)));
        assert!(!is_stale_smtc_cover(Some((1, sig, "minor", "21")), 1, sig, Some(&gloria)));
        assert!(!is_stale_smtc_cover(Some((1, (10, 20), "minor", "21")), 2, sig, Some(&gloria)));
        // Missing album metadata (common on NetEase/QQ SMTC) must NOT false-positive on same-album tracks.
        let no_album_next = oly_engine::hd_cover::CoverTrackInput {
            title: "Track 2".into(),
            artist: "Artist".into(),
            album: String::new(),
        };
        assert!(!is_stale_smtc_cover(Some((1, sig, "", "track 1")), 2, sig, Some(&no_album_next)));
        assert!(!is_stale_smtc_cover(Some((1, sig, "minor", "track 1")), 2, sig, Some(&no_album_next)));
        assert!(!is_stale_smtc_cover(Some((1, sig, "", "track 1")), 2, sig, Some(&gloria)));
    }

    #[test]
    fn stale_smtc_cover_releases_after_timeout_when_albums_share_art() {
        let mut png = Vec::new();
        {
            let img = image::RgbaImage::from_pixel(4, 4, image::Rgba([200, 40, 80, 255]));
            img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
                .unwrap();
        }
        let bytes: Arc<[u8]> = Arc::from(png);
        let worker = ArtworkWorker::start_inner(None, std::time::Duration::from_millis(40));
        let t1 = oly_engine::hd_cover::CoverTrackInput {
            title: "Song A".into(),
            artist: "Artist".into(),
            album: "Album Std".into(),
        };
        let t2 = oly_engine::hd_cover::CoverTrackInput {
            title: "Song B".into(),
            artist: "Artist".into(),
            album: "Album Deluxe".into(),
        };
        worker.submit_input(1, Some(ArtworkInput::Bytes(bytes.clone())), Some(t1), false);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        let first = loop {
            if let Some(v) = worker.take() {
                break v;
            }
            assert!(std::time::Instant::now() < deadline, "timed out waiting for gen 1");
            std::thread::sleep(std::time::Duration::from_millis(5));
        };
        assert_eq!(first.0, 1);
        assert!(first.1.is_some());

        // Gen 2 has a different album name but identical cover bytes: held briefly, then released.
        worker.submit_input(2, Some(ArtworkInput::Bytes(bytes)), Some(t2), false);
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        let second = loop {
            if let Some(v) = worker.take() {
                break v;
            }
            assert!(std::time::Instant::now() < deadline, "timed out waiting for gen 2 fallback");
            std::thread::sleep(std::time::Duration::from_millis(10));
        };
        assert_eq!(second.0, 2);
        assert!(second.1.is_some());
    }

    #[test]
    fn thumbs_similarity_requires_both_tone_and_spatial_correlation() {
        let mut base = [0u8; 8 * 8 * 3];
        let mut shifted = [0u8; 8 * 8 * 3];
        let mut inverted = [0u8; 8 * 8 * 3];
        for i in 0..base.len() {
            let v = ((i * 7) % 160 + 20) as u8;
            base[i] = v;
            shifted[i] = v.saturating_add(8);
            inverted[i] = 200u8.saturating_sub(v);
        }
        assert!(thumbs_look_similar(&base, &shifted));
        assert!(!thumbs_look_similar(&base, &inverted));

        // Two unrelated dark covers with small MAE (~20) but opposite gradients must fail.
        let mut dark_a = [0u8; 8 * 8 * 3];
        let mut dark_b = [0u8; 8 * 8 * 3];
        for i in 0..dark_a.len() {
            dark_a[i] = if i % 2 == 0 { 10 } else { 40 };
            dark_b[i] = if i % 2 == 0 { 40 } else { 10 };
        }
        assert!(!thumbs_look_similar(&dark_a, &dark_b));
    }
}
