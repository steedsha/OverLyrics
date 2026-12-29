//! Live-session model and bounded background workers.

mod artwork_worker;
mod model;
mod motion_worker;
mod search_worker;

pub use artwork_worker::{ArtworkInput, ArtworkWorker};
pub(crate) use artwork_worker::cover_thumb8;
pub use model::LiveModel;
pub use motion_worker::{MotionAnswer, MotionWorker};
pub use search_worker::{SearchAnswer, SearchWorker, resolve_track_artist_alias};

#[cfg(windows)]
use artwork_worker::ArtworkSourceKey;
#[cfg(windows)]
use oly_engine::{
    service::LyricsService,
    types::{Candidate, Track},
};
#[cfg(windows)]
use std::sync::{Arc, Mutex};

#[cfg(windows)]
const PLAYER_VOLUME_PS1: &str = include_str!("../../assets/PlayerVolume.ps1");

/// Resolve `PlayerVolume.ps1` beside the binary first, or materialize our bundled copy
/// under the unified runtime path so dev/release builds always support UIA volume.
#[cfg(windows)]
pub fn resolve_player_volume_script(dest: &std::path::Path) -> Option<std::path::PathBuf> {
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            for rel in ["resources/PlayerVolume.ps1", "PlayerVolume.ps1"] {
                let candidate = dir.join(rel);
                if candidate.is_file() {
                    return Some(candidate);
                }
            }
        }
    }
    if let Some(dir) = dest.parent() {
        if let Err(e) = std::fs::create_dir_all(dir) {
            log::warn!("player volume runtime dir: {e}");
            return None;
        }
    }
    let up_to_date = std::fs::read(dest)
        .map(|existing| existing == PLAYER_VOLUME_PS1.as_bytes())
        .unwrap_or(false);
    if !up_to_date {
        if let Err(e) = std::fs::write(dest, PLAYER_VOLUME_PS1.as_bytes()) {
            log::warn!("write PlayerVolume.ps1: {e}");
            return dest.is_file().then(|| dest.to_path_buf());
        }
    }
    Some(dest.to_path_buf())
}

#[cfg(windows)]
pub struct LiveSession {
    pub paths: oly_core::paths::AppPaths,
    pub config: Arc<oly_core::config::ConfigStore>,
    pub model: LiveModel,
    pub host: crate::commands::ShellHost,
    pub inbox: Arc<Mutex<crate::commands::Inbox>>,
    pub search: SearchWorker,
    pub track: Option<Track>,
    pub candidates: Vec<Candidate>,
    pub status: String,
    pub artwork: ArtworkWorker,
    pub motion: MotionWorker,
    pub custom_lyrics: oly_engine::custom_lyrics::CustomLyricsStore,
    pub local_folder: oly_engine::local_folder::LocalFolderScanner,
    pub media_sessions: Vec<oly_platform_win::smtc::MediaSessionInfo>,
    pub pinned_media_app: Option<String>,
    cover_requested: Option<(u64, bool, Option<ArtworkSourceKey>)>,
    /// ABA-free fast-path pointer check so steady 60-240 Hz frames skip full FNV-1a hashing
    /// when `LiveModel::packet.cover_bytes` still points to the same live `Arc<[u8]>`.
    /// Also tracks `hd_enabled` so toggling HD cover upgrade OFF->ON re-triggers for the current track.
    cover_bytes_last: Option<(u64, bool, std::sync::Weak<[u8]>)>,
}

#[cfg(windows)]
impl LiveSession {
    pub fn import_custom_lyric(
        &mut self,
        path: &std::path::Path,
    ) -> Result<oly_engine::custom_lyrics::CustomLyricEntry, String> {
        let packet = self
            .model
            .packet
            .as_ref()
            .filter(|p| !p.is_idle_state())
            .ok_or_else(|| "当前没有正在播放的曲目".to_string())?;
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        self.custom_lyrics.import_file(
            &packet.track_key(),
            &packet.title,
            &packet.artist,
            &packet.album,
            (packet.duration_ms > 0.0).then_some(packet.duration_ms),
            path,
            now_ms,
        )
    }

    pub fn remove_custom_lyric(&mut self, id: &str) -> bool {
        self.custom_lyrics.remove(id)
    }

    pub fn save_edited_lyric(
        &mut self,
        ttml_raw: &str,
    ) -> Result<oly_engine::custom_lyrics::CustomLyricEntry, String> {
        let packet = self
            .model
            .packet
            .as_ref()
            .filter(|p| !p.is_idle_state())
            .ok_or_else(|| "当前没有正在播放的曲目".to_string())?;
        let now_ms = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_millis() as u64);
        self.custom_lyrics.save_edited_ttml(
            &packet.track_key(),
            &packet.title,
            &packet.artist,
            &packet.album,
            (packet.duration_ms > 0.0).then_some(packet.duration_ms),
            ttml_raw,
            now_ms,
        )
    }

    pub fn request_artwork(&mut self, hd_enabled: bool) {
        let generation = self.model.generation();
        if let Some(bytes_arc) = self
            .model
            .packet
            .as_ref()
            .and_then(|p| p.cover_bytes.as_ref())
        {
            if let Some((g, prev_hd, prev_weak)) = self.cover_bytes_last.as_ref() {
                if *g == generation
                    && (!hd_enabled || *prev_hd)
                    && prev_weak.strong_count() > 0
                    && std::ptr::eq(prev_weak.as_ptr(), Arc::as_ptr(bytes_arc))
                {
                    return;
                }
            }
        }
        let mut bytes_weak: Option<std::sync::Weak<[u8]>> = None;
        let (source_key, input) = match self.model.packet.as_ref() {
            Some(p) if p.cover_bytes.is_some() => {
                let bytes = Arc::clone(p.cover_bytes.as_ref().unwrap());
                bytes_weak = Some(Arc::downgrade(&bytes));
                let hash = oly_platform_win::smtc::cover::cover_hash(&bytes);
                (
                    Some(ArtworkSourceKey::BytesHash(hash, bytes.len())),
                    Some(ArtworkInput::Bytes(bytes)),
                )
            }
            Some(p) if p.cover.is_some() => {
                let uri = p.cover.as_ref().unwrap().clone();
                (
                    Some(ArtworkSourceKey::Uri(uri.clone())),
                    Some(ArtworkInput::Uri(uri)),
                )
            }
            _ => (None, None),
        };
        if self
            .cover_requested
            .as_ref()
            .is_some_and(|(g, prev_hd, value)| {
                *g == generation && (!hd_enabled || *prev_hd) && *value == source_key
            })
        {
            self.cover_bytes_last = bytes_weak.map(|w| (generation, hd_enabled, w));
            return;
        }
        let track = self.model.packet.as_ref().map(|p| oly_engine::hd_cover::CoverTrackInput {
            title: p.title.clone(),
            artist: p.artist.clone(),
            album: p.album.clone(),
        });
        if self.artwork.submit_input(generation, input, track, hd_enabled) {
            self.cover_requested = Some((generation, hd_enabled, source_key));
            self.cover_bytes_last = bytes_weak.map(|w| (generation, hd_enabled, w));
        }
    }
    pub fn start() -> anyhow::Result<Self> {
        let paths = oly_core::paths::AppPaths::global().clone();
        let config = Arc::new(oly_core::config::ConfigStore::load(&paths.data_root())?);
        let service_config = config.clone();
        let service = Arc::new(
            LyricsService::new(
                paths.data_dir(),
                Arc::new(move || service_config.get()),
                Arc::new(|message| log::info!("{message}")),
            )
            .with_cache_dir(paths.lyrics_cache_dir()),
        );
        service.init();
        let search = SearchWorker::start_with_config(
            service,
            Arc::new(oly_platform_win::http::NativeHttp),
            config.clone(),
        );
        let ps1_dest = paths.player_volume_script();
        let _ = std::thread::Builder::new()
            .name("oly-startup-bg".into())
            .spawn(move || {
                oly_platform_win::smtc::volume::player::init(resolve_player_volume_script(&ps1_dest));
                crate::updater::cleanup_old_binary();
            });
        crate::updater::global().start_silent_check_once();
        crate::poll::global().start_silent_fetch_once();
        let inbox = Arc::new(Mutex::new(crate::commands::Inbox::default()));
        let host = crate::commands::ShellHost::start(Arc::new(crate::commands::ShellSink::new(
            inbox.clone(),
        )))
        .ok_or_else(|| anyhow::anyhow!("SMTC worker already claimed"))?;
        let local_folder_dir = config
            .get()
            .pointer("/lyrics/customLyricsDir")
            .and_then(|v| v.as_str())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty())
            .map(std::path::PathBuf::from);
        let initial_motion_cache_mb = config
            .get()
            .pointer("/display/motionCoverCacheMB")
            .and_then(|v| v.as_f64())
            .map(|v| v.clamp(50.0, 4096.0).round() as u64)
            .unwrap_or(500);
        let artwork = ArtworkWorker::start_with_hd(paths.cover_cache_dir());
        let motion = MotionWorker::start(paths.motion_cache_dir(), initial_motion_cache_mb);
        let custom_lyrics = oly_engine::custom_lyrics::CustomLyricsStore::load(paths.data_dir());
        Ok(Self {
            paths,
            config,
            model: LiveModel::default(),
            host,
            inbox,
            search,
            track: None,
            candidates: Vec::new(),
            status: "等待播放器".into(),
            artwork,
            motion,
            custom_lyrics,
            local_folder: oly_engine::local_folder::LocalFolderScanner::new(local_folder_dir),
            media_sessions: Vec::new(),
            pinned_media_app: None,
            cover_requested: None,
            cover_bytes_last: None,
        })
    }

    pub fn clear_lyrics_cache(&self) -> usize {
        self.search.clear_cache();
        let lyrics = remove_dir_contents(&self.paths.lyrics_cache_dir());
        let translations = remove_dir_contents(&self.paths.translations_cache_dir());
        lyrics + translations
    }

    /// Trims bulky transient worker caches during deep-idle/hidden states without
    /// touching on-disk caches, user source memory, or local folder filename indices.
    pub fn trim_idle_caches(&self) {
        self.search.trim_idle();
        self.local_folder.clear_parsed_cache();
        self.artwork.trim_expired();
        self.motion.trim_expired();
    }

    pub fn clear_cover_cache(&self) -> usize {
        self.artwork.clear_hd_memory();
        self.motion.clear_memory_and_cache();
        let cover = remove_dir_contents(&self.paths.cover_cache_dir());
        let motion = remove_dir_contents(&self.paths.motion_cache_dir());
        cover + motion
    }

    pub fn reset_track_offsets(&self) -> anyhow::Result<()> {
        let store = oly_core::offsets::LyricOffsets::load(self.config.data_dir())?;
        store.clear()?;
        Ok(())
    }

    pub fn clear_source_memory(&self) -> usize {
        self.search.clear_source_memory()
    }

    pub fn reset_all_settings(&self) -> anyhow::Result<serde_json::Value> {
        let fresh = self.config.reset()?;
        Ok(fresh)
    }
}

fn remove_dir_contents(dir: &std::path::Path) -> usize {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return 0;
    };
    let mut removed = 0usize;
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            if std::fs::remove_dir_all(&path).is_ok() {
                removed += 1;
            }
        } else if std::fs::remove_file(&path).is_ok() {
            removed += 1;
        }
    }
    removed
}
