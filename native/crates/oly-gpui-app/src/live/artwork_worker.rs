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
    job: Option<(u64, oly_engine::hd_cover::CoverTrackInput, u32, Option<[u8; 8 * 8 * 3]>)>,
    clear_memory: bool,
    stop: bool,
}

/// Downsamples a cover RGBA image to an 8×8 average RGB fingerprint for fast
/// anti-wrong-cover validation before swapping SMTC art with an HD lookup.
fn cover_thumb8(cover: &crate::player::scene::Cover) -> [u8; 8 * 8 * 3] {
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
    let mut diff_sum = 0u64;
    for i in 0..a.len() {
        diff_sum += (a[i] as i32 - b[i] as i32).unsigned_abs() as u64;
    }
    // Reject obvious mismatches (different album art) while allowing mild color/crop variance.
    let mean_diff = diff_sum as f32 / a.len() as f32;
    mean_diff <= 56.0
}

/// Detects Apple Music / SMTC track-change races where a new track arrives with
/// byte-identical thumbnail art from the previous track on a different album/title.
fn is_stale_smtc_cover(
    prev: Option<(u64, (usize, u64), &str, &str)>,
    generation: u64,
    cover_sig: (usize, u64),
    track: Option<&oly_engine::hd_cover::CoverTrackInput>,
) -> bool {
    let Some((prev_gen, prev_sig, prev_album, prev_title)) = prev else {
        return false;
    };
    if prev_gen == generation || prev_sig != cover_sig {
        return false;
    }
    let Some(t) = track else {
        return false;
    };
    let cur_album = t.album.trim().to_ascii_lowercase();
    let cur_title = t.title.trim().to_ascii_lowercase();
    if !prev_album.is_empty() && !cur_album.is_empty() {
        prev_album != cur_album
    } else {
        !prev_title.is_empty() && !cur_title.is_empty() && prev_title != cur_title
    }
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
        Self::start_inner(None)
    }

    pub fn start_with_hd(cache_dir: std::path::PathBuf) -> Self {
        Self::start_inner(Some(cache_dir))
    }

    fn start_inner(hd_cache_dir: Option<std::path::PathBuf>) -> Self {
        let pending = Arc::new((Mutex::new(ArtworkPending::default()), Condvar::new()));
        let output = Arc::new(Mutex::new(None));
        let latest_gen = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let hd_pending = hd_cache_dir.map(|cache_dir| {
            let state = Arc::new((Mutex::new(HdCoverState::default()), Condvar::new()));
            let st = state.clone();
            let hd_out = output.clone();
            let hd_gen = latest_gen.clone();
            std::thread::Builder::new()
                .name("hd-cover-live".into())
                .spawn(move || {
                    let mut resolver = oly_engine::hd_cover::HdCoverResolver::new(cache_dir);
                    #[cfg(windows)]
                    let raw_transport = oly_platform_win::http::NativeHttp;
                    loop {
                        let (job, clear) = {
                            let (lock, wake) = &*st;
                            let mut s = lock.lock().unwrap_or_else(|e| e.into_inner());
                            while !s.stop && s.job.is_none() && !s.clear_memory {
                                s = wake.wait(s).unwrap_or_else(|e| e.into_inner());
                            }
                            if s.stop {
                                return;
                            }
                            let clear = std::mem::take(&mut s.clear_memory);
                            (s.job.take(), clear)
                        };
                        if clear {
                            resolver.clear_memory();
                        }
                        let Some((generation, track, smtc_min_dim, smtc_thumb)) = job else {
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
                            let res = resolver.resolve(&track, now_ms, &transport);
                            if hd_gen.load(std::sync::atomic::Ordering::Acquire) != generation {
                                continue;
                            }
                            if let Some(bytes) = res.bytes {
                                if let Ok(hd_cover) = crate::player::scene::decode_cover(&bytes) {
                                    let hd_min = hd_cover.width.min(hd_cover.height);
                                    let similar = smtc_thumb.as_ref().is_none_or(|st| {
                                        let ht = cover_thumb8(&hd_cover);
                                        thumbs_look_similar(st, &ht)
                                    });
                                    if similar
                                        && hd_min > smtc_min_dim
                                        && hd_gen.load(std::sync::atomic::Ordering::Acquire) == generation
                                    {
                                        log::info!(
                                            "hd cover upgraded '{}' ({smtc_min_dim} -> {hd_min}, src={:?})",
                                            track.title,
                                            res.source
                                        );
                                        let mut guard =
                                            hd_out.lock().unwrap_or_else(|e| e.into_inner());
                                        *guard = Some((generation, Some(hd_cover), true));
                                    } else {
                                        log::info!(
                                            "hd cover skipped '{}' (similar={similar}, {smtc_min_dim} -> {hd_min}, src={:?})",
                                            track.title,
                                            res.source
                                        );
                                    }
                                }
                            } else {
                                log::info!(
                                    "hd cover miss '{}' (album='{}', smtc_min={smtc_min_dim}, reason={:?})",
                                    track.title,
                                    track.album,
                                    res.reason
                                );
                                // Only signal a definitive empty cover when SMTC also lacked valid
                                // art for this track so we never wipe a real cover on HD miss.
                                if smtc_thumb.is_none()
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
                        let _ = (&mut resolver, generation, track, smtc_min_dim, smtc_thumb);
                    }
                })
                .expect("start hd cover worker");
            state
        });
        let p = pending.clone();
        let out = output.clone();
        let hd_for_worker = hd_pending.clone();
        let worker_gen = latest_gen.clone();
        std::thread::Builder::new()
            .name("artwork-live".into())
            .spawn(move || {
                let mut prev_smtc: Option<(u64, (usize, u64), String, String)> = None;
                loop {
                    let job = {
                        let (lock, wake) = &*p;
                        let mut s = lock.lock().unwrap_or_else(|e| e.into_inner());
                        while !s.stop && s.job.is_none() {
                            s = wake.wait(s).unwrap_or_else(|e| e.into_inner());
                        }
                        if s.stop {
                            return;
                        }
                        s.job.take()
                    };
                    let Some((generation, source, track, hd_enabled)) = job else {
                        continue;
                    };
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
                                "smtc cover stale for '{}' (album='{}', same sig as prev track); waiting for retry/hd",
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
                    if worker_gen.load(std::sync::atomic::Ordering::Acquire) == generation {
                        // Do not install the stale cover or prematurely emit `None` before
                        // SMTC retry / HD lookup gets a chance to supply the real artwork.
                        if !stale_smtc && cover.is_some() {
                            *out.lock().unwrap_or_else(|e| e.into_inner()) =
                                Some((generation, cover, false));
                        } else if !hd_enabled && !stale_smtc {
                            *out.lock().unwrap_or_else(|e| e.into_inner()) =
                                Some((generation, None, false));
                        }
                        // Lower threshold (< 1200px) so Fusion backgrounds stay crisp when opted in.
                        if hd_enabled && hd_min_dim < 1200 {
                            if let (Some(hd), Some(track)) = (&hd_for_worker, track) {
                                let (lock, wake) = &**hd;
                                lock.lock().unwrap_or_else(|e| e.into_inner()).job =
                                    Some((generation, track, hd_min_dim, smtc_thumb));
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
    }
}
