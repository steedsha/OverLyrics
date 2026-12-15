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
);

#[derive(Default)]
struct HdCoverState {
    job: Option<(u64, oly_engine::hd_cover::CoverTrackInput, u32)>,
    clear_memory: bool,
    stop: bool,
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
    output: Arc<Mutex<Option<(u64, Option<crate::player::scene::Cover>)>>>,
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
                        let Some((generation, track, smtc_min_dim)) = job else {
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
                                    if hd_cover.width.min(hd_cover.height) > smtc_min_dim
                                        && hd_gen.load(std::sync::atomic::Ordering::Acquire) == generation
                                    {
                                        let mut guard =
                                            hd_out.lock().unwrap_or_else(|e| e.into_inner());
                                        *guard = Some((generation, Some(hd_cover)));
                                    }
                                }
                            }
                        }
                        #[cfg(not(windows))]
                        let _ = (&mut resolver, generation, track, smtc_min_dim);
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
                    let Some((generation, source, track)) = job else {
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
                    if worker_gen.load(std::sync::atomic::Ordering::Acquire) == generation {
                        *out.lock().unwrap_or_else(|e| e.into_inner()) = Some((generation, cover));
                        // Fusion fills the full window height (1080p–4K), so upgrade any
                        // sub-1000px SMTC thumbnail in the background when a crisper match exists.
                        if smtc_min_dim < 1000 {
                            if let (Some(hd), Some(track)) = (&hd_for_worker, track) {
                                let (lock, wake) = &**hd;
                                lock.lock().unwrap_or_else(|e| e.into_inner()).job =
                                    Some((generation, track, smtc_min_dim));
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
        self.submit_input(generation, source.map(ArtworkInput::Uri), track)
    }
    pub fn submit_input(
        &self,
        generation: u64,
        source: Option<ArtworkInput>,
        track: Option<oly_engine::hd_cover::CoverTrackInput>,
    ) -> bool {
        self.latest_gen
            .store(generation, std::sync::atomic::Ordering::Release);
        let (lock, wake) = &*self.pending;
        lock.lock().unwrap_or_else(|e| e.into_inner()).job = Some((generation, source, track));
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
    pub fn take(&self) -> Option<(u64, Option<crate::player::scene::Cover>)> {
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
