use oly_engine::net::Transport;
use std::sync::{Arc, Condvar, Mutex};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct MotionAnswer {
    pub generation: u64,
    pub track_key: String,
    pub file: Option<std::path::PathBuf>,
    pub collection_id: Option<String>,
    pub album_hit: bool,
    pub inconclusive: bool,
}

#[derive(Clone)]
struct MotionJob {
    generation: u64,
    track_key: String,
    title: String,
    artist: String,
    album: String,
    duration_ms: Option<u64>,
    cover_thumb: Option<[u8; 8 * 8 * 3]>,
    enabled: bool,
    max_cache_mb: u64,
    quality: oly_engine::motion_cover::MotionQuality,
}

#[derive(Default)]
struct MotionState {
    job: Option<MotionJob>,
    clear_requested: bool,
    trim_expired: bool,
    prune_mb: Option<u64>,
    stop: bool,
}

#[cfg(windows)]
pub(super) struct GenerationTransport<'a> {
    pub(super) inner: &'a dyn Transport,
    pub(super) expected: u64,
    pub(super) current: &'a std::sync::atomic::AtomicU64,
}

#[cfg(windows)]
impl Transport for GenerationTransport<'_> {
    fn send(
        &self,
        request: &oly_contracts::net::HttpRequest,
    ) -> Result<oly_contracts::net::HttpResponse, oly_contracts::net::HttpError> {
        if self.current.load(std::sync::atomic::Ordering::Acquire) != self.expected {
            return Err(oly_contracts::net::HttpError::Timeout);
        }
        self.inner.send(request)
    }
}

/// Bounded latest-wins background resolver for Apple Music animated album covers.
#[cfg(windows)]
pub struct MotionWorker {
    pending: Arc<(Mutex<MotionState>, Condvar)>,
    answer: Arc<Mutex<Option<MotionAnswer>>>,
    latest_gen: Arc<std::sync::atomic::AtomicU64>,
}

#[cfg(windows)]
impl MotionWorker {
    pub fn start(cache_dir: std::path::PathBuf, initial_max_cache_mb: u64) -> Self {
        let pending = Arc::new((Mutex::new(MotionState::default()), Condvar::new()));
        let answer = Arc::new(Mutex::new(None));
        let latest_gen = Arc::new(std::sync::atomic::AtomicU64::new(0));
        let p = pending.clone();
        let out = answer.clone();
        let gen_ref = latest_gen.clone();
        std::thread::Builder::new()
            .name("motion-cover-live".into())
            .spawn(move || {
                let raw_transport = oly_platform_win::http::NativeHttp;
                let store = oly_engine::motion_cover::DiskMotionStore::new(
                    oly_platform_win::http::download_motion_mp4,
                );
                let mut resolver =
                    oly_engine::motion_cover::MotionCoverResolver::new(cache_dir, store);
                resolver.prune(initial_max_cache_mb);
                loop {
                    let (job, clear_cache, trim_expired, prune_mb) = {
                        let (lock, wake) = &*p;
                        let mut state = lock.lock().unwrap_or_else(|e| e.into_inner());
                        while !state.stop
                            && state.job.is_none()
                            && !state.clear_requested
                            && !state.trim_expired
                            && state.prune_mb.is_none()
                        {
                            state = wake.wait(state).unwrap_or_else(|e| e.into_inner());
                        }
                        if state.stop {
                            return;
                        }
                        let clear = std::mem::take(&mut state.clear_requested);
                        let trim_expired = std::mem::take(&mut state.trim_expired);
                        let prune = state.prune_mb.take();
                        (state.job.take(), clear, trim_expired, prune)
                    };
                    if clear_cache {
                        let _ = resolver.clear_cache();
                    } else if trim_expired {
                        resolver.prune_expired();
                    }
                    if let Some(mb) = prune_mb {
                        resolver.prune(mb.max(50));
                    }
                    let Some(job) = job else {
                        continue;
                    };
                    let transport = GenerationTransport {
                        inner: &raw_transport,
                        expected: job.generation,
                        current: &gen_ref,
                    };
                    let input = oly_engine::motion_cover::MotionTrackInput {
                        title: job.title,
                        artist: job.artist,
                        album: job.album,
                        duration_ms: job.duration_ms,
                    };
                    let validator = job.cover_thumb.map(|smtc_thumb| {
                        move |bytes: &[u8],
                              strength: oly_engine::motion_cover::ArtworkMatchStrength|
                              -> bool {
                            let Ok(cand_cover) = crate::player::scene::decode_cover(bytes) else {
                                return false;
                            };
                            let cand_thumb = super::artwork_worker::cover_thumb8(&cand_cover);
                            match strength {
                                oly_engine::motion_cover::ArtworkMatchStrength::Standard => {
                                    super::artwork_worker::thumbs_look_similar_with_thresholds(
                                        &smtc_thumb,
                                        &cand_thumb,
                                        28.0,
                                        0.80,
                                        18.0,
                                    )
                                }
                                oly_engine::motion_cover::ArtworkMatchStrength::Strict => {
                                    super::artwork_worker::thumbs_look_similar_with_thresholds(
                                        &smtc_thumb,
                                        &cand_thumb,
                                        25.0,
                                        0.85,
                                        16.0,
                                    )
                                }
                            }
                        }
                    });
                    let resolved = resolver.resolve_with_quality_and_artwork(
                        &input,
                        job.enabled,
                        job.max_cache_mb.max(50),
                        job.quality,
                        &transport,
                        validator,
                    );
                    let current = gen_ref.load(std::sync::atomic::Ordering::Acquire);
                    if current == job.generation {
                        *out.lock().unwrap_or_else(|e| e.into_inner()) = Some(MotionAnswer {
                            generation: job.generation,
                            track_key: job.track_key,
                            file: resolved.file,
                            collection_id: resolved.collection_id,
                            album_hit: resolved.album_hit,
                            inconclusive: resolved.reason == Some("inconclusive"),
                        });
                    }
                }
            })
            .expect("start motion cover worker");
        Self {
            pending,
            answer,
            latest_gen,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn request(
        &self,
        generation: u64,
        track_key: String,
        title: String,
        artist: String,
        album: String,
        duration_ms: Option<u64>,
        cover_thumb: Option<[u8; 8 * 8 * 3]>,
        enabled: bool,
        max_cache_mb: u64,
        quality: oly_engine::motion_cover::MotionQuality,
    ) {
        self.latest_gen
            .store(generation, std::sync::atomic::Ordering::Release);
        *self.answer.lock().unwrap_or_else(|e| e.into_inner()) = None;
        let (lock, wake) = &*self.pending;
        lock.lock().unwrap_or_else(|e| e.into_inner()).job = Some(MotionJob {
            generation,
            track_key,
            title,
            artist,
            album,
            duration_ms,
            cover_thumb,
            enabled,
            max_cache_mb,
            quality,
        });
        wake.notify_one();
    }

    pub fn cancel(&self) {
        self.latest_gen
            .fetch_add(1, std::sync::atomic::Ordering::Release);
        self.pending
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .job = None;
        *self.answer.lock().unwrap_or_else(|e| e.into_inner()) = None;
    }

    pub fn clear_memory_and_cache(&self) {
        self.cancel();
        let (lock, wake) = &*self.pending;
        lock.lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear_requested = true;
        wake.notify_one();
    }

    pub fn trim_expired(&self) {
        let (lock, wake) = &*self.pending;
        lock.lock()
            .unwrap_or_else(|e| e.into_inner())
            .trim_expired = true;
        wake.notify_one();
    }

    pub fn prune(&self, max_cache_mb: u64) {
        let (lock, wake) = &*self.pending;
        lock.lock()
            .unwrap_or_else(|e| e.into_inner())
            .prune_mb = Some(max_cache_mb);
        wake.notify_one();
    }

    pub fn has_result(&self) -> bool {
        self.answer.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }

    pub fn take(&self) -> Option<MotionAnswer> {
        self.answer.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

#[cfg(windows)]
impl Drop for MotionWorker {
    fn drop(&mut self) {
        self.cancel();
        self.pending
            .0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .stop = true;
        self.pending.1.notify_one();
    }
}
