//! The GPU passes the player needs, on the window's own device.
//!
//! Three producers run here and all of them hand the renderer a texture rather
//! than pixels: the am_bg v36 immersion background, the motion cover's NV12
//! decode, and (later) the local glass panels. They share one `ID3D11Device`
//! with GPUI, so `register_gpu_surface` can composite them in scene order and
//! nothing is read back per frame.
//!
//! Decoding the static cover is the one CPU step: a PNG has to become an
//! `RgbaImage` before `prepare_artwork` can derive the field, and it happens once
//! per track rather than once per frame.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use anyhow::{Context, Result};
use oly_platform_win::audio::{
    AudioMonitor, DEFAULT_FLASH_STRENGTH, DEFAULT_FLASH_THRESHOLD, DEFAULT_WOBBLE_STRENGTH,
    DEFAULT_WOBBLE_THRESHOLD,
};
use oly_platform_win::media::VideoDecoder;
use oly_render::background::artwork::{PreparedArtwork, RgbaImage, prepare_artwork};
use oly_render::background::extension::{
    ExtensionAnalysis, ExtensionUpload, ExtensionWorkingGrid, analyze_extension_from_grid,
};
use oly_render::background::fusion::{FusionSmoother, VideoColorSync};
use oly_render::background::fusion_gpu::{FusionCompositor, StaticCoverTexture, VideoFrameSampler};
use oly_render::background::gpu::{BackgroundRenderer, Sampling};
use oly_render::background::lifecycle::BackgroundClock;
use oly_render::background::presentation::{WindowMode, immersion_scrim};
use oly_render::video_gpu::{VideoContext, VideoDevice, VideoRenderer, VideoTexture};

mod tick;

/// Where the motion cover's playhead sits relative to the song clock.
///
/// The reference ties the motion video to the track's own position; the frozen
/// fixture starts its clip 10 s in so the sample plate had visible movement on
/// its first frame. Keeping the same offset here means a fixture replay shows
/// the same frames as the plate did.
pub const MOTION_LEAD_MS: f64 = 10_000.0;

/// One decoded still cover, with artwork field, accent colour, and signature
/// precomputed off the UI thread inside `decode_cover`.
#[derive(Clone)]
pub struct Cover {
    pub width: u32,
    pub height: u32,
    pub rgba: Arc<RgbaImage>,
    pub prepared: Arc<PreparedArtwork>,
    pub ext_grid: Arc<ExtensionWorkingGrid>,
    pub ext_default: Arc<ExtensionAnalysis>,
    pub accent_hex: Option<u32>,
    pub sig: (usize, u64),
}

/// Decode a PNG/JPEG cover from memory and precompute its background field &
/// accent colour on the caller's background thread.
const MIN_COVER_EDGE: u32 = 1024;
const MAX_COVER_EDGE: u32 = 2048;

static TARGET_COVER_MAX_EDGE: std::sync::atomic::AtomicU32 =
    std::sync::atomic::AtomicU32::new(MIN_COVER_EDGE);

/// Updates the dynamic cover decode ceiling (`max(1024, physical_display_edge)`, capped at 2048)
/// so portrait cards avoid oversampling 2048px covers while 1080p/4K screens stay native sharp.
pub fn set_cover_max_edge(edge: u32) {
    TARGET_COVER_MAX_EDGE.store(
        edge.clamp(MIN_COVER_EDGE, MAX_COVER_EDGE),
        std::sync::atomic::Ordering::Relaxed,
    );
}

pub fn cover_max_edge() -> u32 {
    TARGET_COVER_MAX_EDGE.load(std::sync::atomic::Ordering::Relaxed)
}

pub fn decode_cover(bytes: &[u8]) -> Result<Cover> {
    use std::hash::{Hash, Hasher};
    let decoded = image::load_from_memory(bytes).context("decoding the cover image")?;
    let (raw_w, raw_h) = (decoded.width(), decoded.height());
    let max_edge = cover_max_edge();
    let decoded = if raw_w > max_edge || raw_h > max_edge {
        decoded.resize(
            max_edge,
            max_edge,
            image::imageops::FilterType::CatmullRom,
        )
    } else {
        decoded
    };
    let rgba_img = decoded.into_rgba8();
    let (width, height) = rgba_img.dimensions();
    let raw_pixels = rgba_img.into_raw();
    let mut h = std::collections::hash_map::DefaultHasher::new();
    width.hash(&mut h);
    height.hash(&mut h);
    // Hash the compressed cover bytes (~100-500 KB) instead of the decoded 16 MB
    // RGBA8 buffer — ~50x faster while uniquely identifying the exact artwork.
    bytes.hash(&mut h);
    let sig = (bytes.len(), h.finish());
    let accent_hex = super::model::extract_cover_accent(&raw_pixels, width, height);
    let rgba = Arc::new(RgbaImage::new(width, height, raw_pixels));
    let prepared = Arc::new(prepare_artwork(&rgba));
    let ext_grid = Arc::new(ExtensionWorkingGrid::from_rgba(&rgba));
    let ext_default = Arc::new(analyze_extension_from_grid(&ext_grid, 1.0));
    Ok(Cover {
        width,
        height,
        rgba,
        prepared,
        ext_grid,
        ext_default,
        accent_hex,
        sig,
    })
}

pub fn decode_cover_file(path: &Path) -> Result<Cover> {
    let bytes = std::fs::read(path)
        .with_context(|| format!("reading the cover at {}", path.display()))?;
    decode_cover(&bytes)
}

/// Runtime audio-beat reactivity controls for the immersion background.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BeatConfig {
    /// True only when an immersion surface is active in the main window.
    pub active: bool,
    /// User toggle: whether the immersion background follows audio drum beats.
    pub enabled: bool,
    pub flash_threshold: f32,
    pub flash_strength: f32,
    pub wobble_threshold: f32,
    pub wobble_strength: f32,
}

impl Default for BeatConfig {
    fn default() -> Self {
        Self {
            active: false,
            enabled: true,
            flash_threshold: DEFAULT_FLASH_THRESHOLD,
            flash_strength: DEFAULT_FLASH_STRENGTH,
            wobble_threshold: DEFAULT_WOBBLE_THRESHOLD,
            wobble_strength: DEFAULT_WOBBLE_STRENGTH,
        }
    }
}

/// Per-frame parameters driving the full-bleed Fusion poster compositor.
#[derive(Clone, Copy, Debug)]
pub struct FusionFrame {
    pub enabled: bool,
    pub bucket_resize: bool,
    pub output_size: (u32, u32),
    pub fusion_mix: f32,
    pub enter_alpha: f32,
    pub pump_motion: bool,
    pub lyrics_x_norm: f32,
    pub vertical_split_y: Option<f32>,
    pub center_t: f32,
    pub poster_beat_wobble: f32,
    pub cover_fade: f32,
    pub motion_alpha: f32,
}

impl Default for FusionFrame {
    fn default() -> Self {
        Self {
            enabled: false,
            bucket_resize: false,
            output_size: (1, 1),
            fusion_mix: 1.0,
            enter_alpha: 1.0,
            pump_motion: true,
            lyrics_x_norm: 0.490,
            vertical_split_y: None,
            center_t: 0.0,
            poster_beat_wobble: 0.55,
            cover_fade: 1.0,
            motion_alpha: 0.0,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) struct FusionCacheKey {
    bg_epoch: u64,
    motion_active: bool,
    motion_pts_ms: Option<i64>,
    motion_track_gen: Option<u64>,
    static_cover_gen: Option<u64>,
    has_poster_b: bool,
    hdr_16f: bool,
    ext_cut_q: u32,
    /// `PosterBlendParams` with `motion[0]` (`sim_sec`) zeroed so idle zoom steps at 60 Hz
    /// alongside `bg_epoch`, and smoothed luma/spill fields quantized to 1/1000 to prevent
    /// asymptotic f32 creep from forcing 239 Hz full-res redraws.
    params_key: [u8; 144],
}

/// Everything that draws into the window through a registered surface.
pub struct PlayerScene {
    device: VideoDevice,
    context: VideoContext,
    background: Option<BackgroundRenderer>,
    background_clock: BackgroundClock,
    fusion: Option<FusionCompositor>,
    video_sampler: Option<VideoFrameSampler>,
    fusion_static_cover: Option<StaticCoverTexture>,
    fusion_static_cover_gen: Option<u64>,
    fusion_prev_cover: Option<StaticCoverTexture>,
    fusion_last_cover_sig: Option<(usize, u64)>,
    static_prepared: Option<Arc<PreparedArtwork>>,
    static_ext_grid: Option<Arc<ExtensionWorkingGrid>>,
    static_ext_default: Option<ExtensionUpload>,
    cached_cut_ext: Option<((usize, u64), u32, ExtensionUpload)>,
    prev_ext_analysis: Option<ExtensionUpload>,
    last_uploaded_ext_sig: Option<(Option<(usize, u64)>, u32, u16)>,
    last_ext_motion_track_gen: Option<u64>,
    last_ext_render_ms: Option<f64>,
    last_ext_was_motion: bool,
    ext_transition_settle_ms: f64,
    fusion_smoother: FusionSmoother,
    video_sync: VideoColorSync,
    fusion_active_output: bool,
    last_fusion_key: Option<FusionCacheKey>,
    hdr_16f: bool,
    bg_texture_gen: u64,
    audio: Option<AudioMonitor>,
    beat: BeatConfig,
    sim_speed: f64,
    breath_smooth: f32,
    last_beat_step_ms: Option<f64>,
    last_beat_playing: bool,
    quantized_breath: f32,
    quantized_beat_flash: f32,
    quantized_beat_wobble: f32,
    fusion_disabled_since_ms: Option<f64>,
    last_frame_ms: Option<f64>,
    sim_clock_ms: Option<f64>,
    video: Option<MotionCover>,
    /// Sampling policy, fixed to the frozen profile's default.
    sampling: Sampling,
    /// Cover size, for the caller's layout.
    pub cover_size: (u32, u32),
}

struct MotionCover {
    /// Dropped during sustained pause (`SoftIdle`) to free Media Foundation / DXVA
    /// decoder buffers (~30–60 MB) while `renderer` keeps displaying the frozen frame.
    decoder: Option<VideoDecoder>,
    renderer: VideoRenderer,
    path: PathBuf,
    playhead_ms: f64,
    looped: bool,
    just_restarted: bool,
    last_now_ms: Option<f64>,
    frame_rendered: bool,
    last_rendered_pts_ms: Option<i64>,
    track_gen: Option<u64>,
}

impl PlayerScene {
    /// Build the passes on the window's device. Returns `None` only when the
    /// window cannot hand out a device at all, which is a platform failure the
    /// caller reports rather than a panic.
    pub fn new(device: VideoDevice, context: VideoContext) -> Self {
        let background = BackgroundRenderer::from_device(device.clone(), context.clone()).ok();
        Self {
            device,
            context,
            background,
            background_clock: BackgroundClock::new(),
            fusion: None,
            video_sampler: None,
            fusion_static_cover: None,
            fusion_static_cover_gen: None,
            fusion_prev_cover: None,
            fusion_last_cover_sig: None,
            static_prepared: None,
            static_ext_grid: None,
            static_ext_default: None,
            cached_cut_ext: None,
            prev_ext_analysis: None,
            last_uploaded_ext_sig: None,
            last_ext_motion_track_gen: None,
            last_ext_render_ms: None,
            last_ext_was_motion: false,
            ext_transition_settle_ms: 0.0,
            fusion_smoother: FusionSmoother::default(),
            video_sync: VideoColorSync::default(),
            fusion_active_output: false,
            last_fusion_key: None,
            hdr_16f: false,
            bg_texture_gen: 1,
            audio: None,
            beat: BeatConfig::default(),
            sim_speed: 1.0,
            breath_smooth: 1.0,
            last_beat_step_ms: None,
            last_beat_playing: true,
            quantized_breath: 1.0,
            quantized_beat_flash: 0.0,
            quantized_beat_wobble: 0.0,
            fusion_disabled_since_ms: None,
            last_frame_ms: None,
            sim_clock_ms: None,
            video: None,
            sampling: Sampling {
                sample_y: 0.21875,
                sample_height: 0.5625,
                scrim: immersion_scrim(WindowMode::Window),
                ..Sampling::default()
            },
            cover_size: (0, 0),
        }
    }

    pub fn device(&self) -> &VideoDevice {
        &self.device
    }

    pub fn context(&self) -> &VideoContext {
        &self.context
    }

    pub fn set_hdr_precision(&mut self, enabled: bool) {
        if self.hdr_16f == enabled {
            return;
        }
        self.hdr_16f = enabled;
        let mut changed = false;
        let bg_16f = enabled || self.fusion_active_output;
        if let Some(bg) = self.background.as_mut() {
            if bg.is_hdr_precision() != bg_16f {
                if let Err(err) = bg.set_hdr_precision(bg_16f) {
                    log::warn!("background HDR precision switch failed: {err:#}");
                } else if !self.fusion_active_output {
                    changed = true;
                }
            }
        }
        if let Some(comp) = self.fusion.as_mut() {
            if let Err(err) = comp.set_hdr_precision(enabled) {
                log::warn!("fusion HDR precision switch failed: {err:#}");
            } else {
                changed = true;
            }
        }
        if changed {
            self.bg_texture_gen = self.bg_texture_gen.wrapping_add(1);
        }
    }

    pub fn set_beat(&mut self, beat: BeatConfig) {
        self.beat = beat;
        if beat.active && beat.enabled {
            let monitor = self.audio.get_or_insert_with(AudioMonitor::spawn);
            monitor.set_flash_threshold(beat.flash_threshold);
            monitor.set_wobble_threshold(beat.wobble_threshold);
        } else if self.audio.is_some() {
            self.audio = None;
        }
    }

    /// Stops background WASAPI loopback capture immediately when the main window is hidden.
    pub fn pause_audio(&mut self) {
        self.beat.active = false;
        self.audio = None;
    }

    pub fn clear_static_cover(&mut self) {
        self.fusion_static_cover = None;
        self.fusion_static_cover_gen = None;
        self.fusion_prev_cover = None;
        self.fusion_last_cover_sig = None;
        self.static_prepared = None;
        self.static_ext_grid = None;
        self.static_ext_default = None;
        self.cached_cut_ext = None;
        self.prev_ext_analysis = None;
        self.last_uploaded_ext_sig = None;
        self.cover_size = (0, 0);
        if self.fusion_active_output && !self.has_motion_frame() {
            self.fusion_active_output = false;
            self.bg_texture_gen = self.bg_texture_gen.wrapping_add(1);
        }
    }

    pub fn clear_cover(&mut self) {
        if let Some(background) = self.background.as_mut() {
            background.clear();
        }
        self.clear_static_cover();
        self.video_sync.reset();
        self.last_ext_motion_track_gen = None;
        self.last_ext_render_ms = None;
        self.last_ext_was_motion = false;
        self.ext_transition_settle_ms = 0.0;
        if let Some(fusion) = self.fusion.as_ref() {
            fusion.reset_temporal_history();
        }
        if self.fusion_active_output {
            self.fusion_active_output = false;
            self.bg_texture_gen = self.bg_texture_gen.wrapping_add(1);
        }
    }

    /// True while the GPU extended field is settling smoothly after a Static <-> Motion switch.
    pub fn is_ext_transition_settling(&self) -> bool {
        self.ext_transition_settle_ms > 0.0
    }

    pub fn has_background(&self) -> bool {
        self.background
            .as_ref()
            .is_some_and(BackgroundRenderer::is_ready)
    }

    pub fn has_background_work(&self) -> bool {
        self.background
            .as_ref()
            .is_some_and(BackgroundRenderer::has_work)
    }

    /// True while the immersion background is still animating (playing,
    /// decelerating smoothly after pause, warming up, or cross-fading).
    /// Returns `false` once paused and settled so idle GPU usage drops to ~0%.
    pub fn is_background_moving(&self) -> bool {
        self.has_background_work()
            || self.sim_speed > 0.004
            || (self.breath_smooth - 0.92).abs() > 0.004
    }

    /// Flushes deferred D3D11 resource releases and trims DXGI driver slabs.
    /// Call only on idle / transition / hide boundaries, never per frame.
    pub fn flush_and_trim(&self) {
        oly_render::flush_and_trim(&self.device, &self.context);
    }

    /// True when Fusion is disabled and waiting out its 1.5s grace period before GPU release.
    pub fn has_pending_fusion_release(&self) -> bool {
        self.fusion.is_some() && self.fusion_disabled_since_ms.is_some()
    }

    /// Reclaims the full-resolution Fusion output texture (up to ~33 MB at 4K)
    /// while the window is hidden or wallpaper-sleeping.
    pub fn reclaim_fusion_output(&mut self) {
        self.last_fusion_key = None;
        self.fusion_disabled_since_ms = None;
        let dropped = self.fusion.take().is_some();
        if dropped || self.fusion_active_output {
            self.fusion_active_output = false;
            self.bg_texture_gen = self.bg_texture_gen.wrapping_add(1);
        }
        if dropped {
            self.flush_and_trim();
        }
    }

    /// Releases the previous track's cover texture (up to 16 MB) when crossfade is inactive.
    pub fn clear_prev_cover(&mut self) {
        self.fusion_prev_cover = None;
        self.prev_ext_analysis = None;
    }

    /// Unloads the Media Foundation video decoder while keeping the last rendered
    /// BGRA frame intact on screen, reclaiming ~30-60 MB during sustained pause
    /// with zero visual change and seamless resume.
    pub fn suspend_motion_decoder(&mut self) -> bool {
        let Some(video) = self.video.as_mut() else {
            return false;
        };
        if !video.frame_rendered {
            return false;
        }
        if let Some(mut dec) = video.decoder.take() {
            dec.release();
            video.renderer.clear_nv12_srv_cache();
            video.last_now_ms = None;
            return true;
        }
        false
    }

    /// Soft-idle reclamation for a visible paused window: drops MF decoder (keeping
    /// last video frame), video colour sampler, previous crossfade cover, and audio loopback.
    pub fn release_soft_idle(&mut self) -> bool {
        let mut released = self.suspend_motion_decoder();
        if self.video_sampler.take().is_some() {
            released = true;
        }
        if self.fusion_prev_cover.take().is_some() {
            self.prev_ext_analysis = None;
            released = true;
        }
        if self.audio.take().is_some() {
            released = true;
        }
        if self.fusion_active_output
            && let Some(bg) = self.background.as_mut()
            && bg.present_size() != (1, 1)
        {
            let _ = bg.resize(1, 1);
            released = true;
        }
        if released {
            self.flush_and_trim();
        }
        released
    }

    /// Deep-idle reclamation for a visible trackless window (`UiEvent::Idle`):
    /// releases Fusion, motion video, cover textures, and shrinks background target to 1x1.
    pub fn release_deep_idle(&mut self) {
        self.pause_audio();
        self.clear_motion();
        self.video_sampler = None;
        self.reclaim_fusion_output();
        self.clear_cover();
        self.resize(1, 1);
        self.flush_and_trim();
    }

    /// True when a decoded static cover texture is currently uploaded on the GPU.
    pub fn has_static_cover(&self) -> bool {
        self.fusion_static_cover.is_some()
    }

    /// The GPU static cover texture for zero-copy GPUI registration.
    pub fn static_cover_texture(&self) -> Option<&VideoTexture> {
        self.fusion_static_cover
            .as_ref()
            .map(StaticCoverTexture::texture)
    }

    /// The previous static cover (or frozen motion snapshot) texture during track crossfade.
    pub fn prev_cover_texture(&self) -> Option<&VideoTexture> {
        self.fusion_prev_cover
            .as_ref()
            .map(StaticCoverTexture::texture)
    }

    /// Install a decoded cover as the immersion background's artwork.
    pub fn set_cover(&mut self, cover: &mut Cover) -> Result<()> {
        self.set_cover_with_options(cover, None, true, true)
    }

    /// Updates the track generation tag on the current static cover without re-uploading
    /// (used when a same-album track shares the identical decoded cover signature).
    pub fn set_static_cover_gen(&mut self, track_gen: Option<u64>) {
        if self.fusion_static_cover.is_some() {
            self.fusion_static_cover_gen = track_gen;
        }
    }

    /// Install a decoded cover, optionally skipping `BackgroundRenderer::set_artwork`
    /// (used for same-track HD resolution upgrades so the live background doesn't
    /// visibly re-warm or flash mid-track). `retire_motion` must be true ONLY when
    /// the active video decoder belongs to an outgoing track frozen for crossfade,
    /// never when a late cover arrives for the track whose motion cover is already playing.
    pub fn set_cover_with_options(
        &mut self,
        cover: &mut Cover,
        track_gen: Option<u64>,
        update_background: bool,
        retire_motion: bool,
    ) -> Result<()> {
        self.cover_size = (cover.width, cover.height);
        self.static_prepared = Some(cover.prepared.clone());
        if update_background {
            self.video_sync.reset();
        }
        let same_sig =
            self.fusion_last_cover_sig == Some(cover.sig) && self.fusion_static_cover.is_some();
        if retire_motion {
            // Always retire outgoing motion even on same-sig album switches so stale
            // video can never stay frozen over the incoming track.
            self.clear_motion();
        }
        if !same_sig {
            let upload = if let Some(img) = Arc::get_mut(&mut cover.rgba) {
                StaticCoverTexture::from_rgba_in_place(
                    &self.device,
                    &self.context,
                    img.width,
                    img.height,
                    &mut img.pixels,
                )
            } else {
                StaticCoverTexture::from_rgba(&self.device, &self.context, &cover.rgba)
            };
            match upload {
                Ok(tex) => {
                    self.fusion_prev_cover = self.fusion_static_cover.take();
                    self.prev_ext_analysis = self
                        .cached_cut_ext
                        .take()
                        .map(|(_, _, ext)| ext)
                        .or(self.static_ext_default);
                    if self.fusion_prev_cover.is_none() {
                        self.fusion_smoother = FusionSmoother::new(tex.avg_luma, tex.bottom_luma);
                    }
                    self.fusion_static_cover = Some(tex);
                    self.fusion_static_cover_gen = track_gen;
                    self.fusion_last_cover_sig = Some(cover.sig);
                    self.static_ext_grid = Some(cover.ext_grid.clone());
                    self.static_ext_default = Some(cover.ext_default.to_upload());
                    self.last_uploaded_ext_sig = None;
                    self.last_fusion_key = None;
                }
                Err(err) => {
                    log::warn!("fusion static cover upload failed: {err:#}");
                    self.fusion_static_cover = None;
                    self.fusion_static_cover_gen = None;
                    self.fusion_last_cover_sig = None;
                }
            }
        } else {
            self.fusion_static_cover_gen = track_gen;
        }
        if update_background {
            if let Some(background) = self.background.as_mut() {
                background.set_artwork(&cover.prepared)?;
            }
            self.last_fusion_key = None;
        }
        Ok(())
    }

    /// Resize the background's present target. The window's own size is the
    /// reference: the CSS backdrop is painted at the window's device pixels.
    pub fn resize(&mut self, width: u32, height: u32) {
        self.resize_with_bucketing(width, height, false);
    }

    /// Resize the background's present target, optionally bucketing up in 256px steps
    /// during interactive resizes / transitions so rapid bounds changes don't churn slabs.
    pub fn resize_with_bucketing(&mut self, width: u32, height: u32, bucketed: bool) {
        if let Some(background) = self.background.as_mut() {
            let prev = background.present_size();
            let _ = if bucketed {
                background.resize_bucketed(width.max(1), height.max(1))
            } else {
                background.resize(width.max(1), height.max(1))
            };
            if background.present_size() != prev && !self.fusion_active_output {
                self.bg_texture_gen = self.bg_texture_gen.wrapping_add(1);
            }
        }
    }

    /// Open a motion cover synced to `lyric_ms + MOTION_LEAD_MS`. Idempotent for the same path.
    pub fn open_motion(&mut self, path: &Path) -> Result<()> {
        self.open_motion_mode(path, false, None)
    }

    /// Open a motion cover that loops continuously from EOF back to `0 ms`.
    pub fn open_motion_looped(&mut self, path: &Path, track_gen: Option<u64>) -> Result<()> {
        self.open_motion_mode(path, true, track_gen)
    }

    fn open_motion_mode(&mut self, path: &Path, looped: bool, track_gen: Option<u64>) -> Result<()> {
        if let Some(v) = self
            .video
            .as_mut()
            .filter(|v| v.path == path && v.looped == looped)
        {
            v.track_gen = track_gen;
            return Ok(());
        }
        self.video = None;
        let mut decoder = VideoDecoder::new(self.device.clone(), self.context.clone())?;
        let info = decoder.open(path)?;
        let space = oly_render::video::ColourSpace {
            matrix: info.colour.matrix,
            range: info.colour.range,
            transfer: info.colour.transfer.to_string(),
        };
        let renderer = VideoRenderer::new(
            &self.device,
            &self.context,
            info.width,
            info.height,
            &space,
        )?;
        self.video = Some(MotionCover {
            decoder: Some(decoder),
            renderer,
            path: path.to_path_buf(),
            playhead_ms: if looped { 0.0 } else { -1.0 },
            looped,
            just_restarted: true,
            last_now_ms: None,
            frame_rendered: false,
            last_rendered_pts_ms: None,
            track_gen,
        });
        self.video_sync.reset();
        let same_track_upgrade =
            track_gen.is_some() && track_gen == self.fusion_static_cover_gen;
        if same_track_upgrade {
            if let Some(ext) = self.static_ext_default.as_ref() {
                self.video_sync.seed_morandi(
                    ext.metrics.white_paper_conf,
                    ext.metrics.portrait_white_paper_conf,
                    ext.metrics.morandi_rgb,
                );
            }
        } else {
            self.last_ext_motion_track_gen = None;
            if let Some(fusion) = self.fusion.as_ref() {
                fusion.reset_temporal_history();
            }
        }
        Ok(())
    }

    pub fn has_motion(&self) -> bool {
        self.video.is_some()
    }

    /// True once at least one video frame has been decoded into the output texture,
    /// keeping the still cover visible until frame 0 is ready.
    pub fn has_motion_frame(&self) -> bool {
        self.video.as_ref().is_some_and(|v| v.frame_rendered)
    }

    /// The motion cover's output texture, for `register_gpu_surface`.
    pub fn motion_texture(&self) -> Option<VideoTexture> {
        self.video.as_ref().map(|v| v.renderer.output_texture())
    }

    /// The background's present texture, for `register_gpu_surface`.
    /// When Fusion mode is active, returns the full-resolution Fusion output.
    pub fn background_texture(&self) -> Option<&VideoTexture> {
        if self.fusion_active_output {
            if let Some(fusion) = self.fusion.as_ref() {
                return Some(fusion.output_texture());
            }
        }
        self.background.as_ref().map(|b| b.present_texture_handle())
    }

    /// Monotonic generation bumped whenever the active background texture handle changes
    /// (e.g. Classic <-> Fusion switch or resize), so `sync_background` re-registers even
    /// when both textures happen to share the same pixel dimensions.
    pub fn background_texture_gen(&self) -> u64 {
        self.bg_texture_gen
    }

    /// True if the last frame produced a full-bleed Fusion composite in `background_texture()`.
    pub fn is_fusion_active(&self) -> bool {
        self.fusion_active_output
    }

    /// True when Fusion holds a settled, up-to-date frozen output and does not need
    /// `BackgroundRenderer` at full resolution (e.g. during `SoftIdle`).
    pub fn is_fusion_frozen_ready(&self) -> bool {
        self.fusion_active_output && self.last_fusion_key.is_some() && !self.has_background_work()
    }

    /// The background's present-target size, so the view knows when to
    /// re-register the surface after a resize.
    pub fn background_size(&self) -> (u32, u32) {
        if self.fusion_active_output {
            if let Some(fusion) = self.fusion.as_ref() {
                return fusion.output_size();
            }
        }
        self.background
            .as_ref()
            .map(BackgroundRenderer::present_size)
            .unwrap_or((0, 0))
    }

    /// The motion cover's output size.
    pub fn motion_size(&self) -> (u32, u32) {
        self.video
            .as_ref()
            .map(|v| v.renderer.size())
            .unwrap_or((0, 0))
    }

    /// Rebinds the currently playing motion cover to a new track generation (used when
    /// switching tracks within the same album that shares the exact same motion file).
    pub fn set_motion_track_gen(&mut self, track_gen: Option<u64>) {
        if let Some(video) = self.video.as_mut() {
            video.track_gen = track_gen;
        }
        self.last_ext_motion_track_gen = track_gen;
    }

    /// Drop the motion cover's decoder when the track changes.
    pub fn clear_motion(&mut self) {
        self.last_fusion_key = None;
        if let Some(video) = self.video.as_mut() {
            if let Some(dec) = video.decoder.as_mut() {
                dec.release();
            }
            video.decoder = None;
        }
        self.video = None;
        if let Some(sampler) = self.video_sampler.as_mut() {
            sampler.reset();
        }
        if self.video_sync.is_synced() {
            self.video_sync.reset();
            if let (Some(bg), Some(prep)) =
                (self.background.as_mut(), self.static_prepared.as_ref())
            {
                let _ = bg.set_artwork(prep);
            }
        }
    }
}

impl Drop for PlayerScene {
    fn drop(&mut self) {
        self.audio = None;
        self.clear_motion();
    }
}

/// Invariant: only composite `fusion_static_cover` underneath a fading-in motion cover
/// when both assets belong to the same track generation (never cross-blend two tracks).
pub(crate) fn can_blend_static_under_motion(
    static_gen: Option<u64>,
    video_gen: Option<u64>,
) -> bool {
    static_gen == video_gen
}

#[cfg(test)]
mod background_animation_tests {
    use oly_render::background::{BackgroundClock, BackgroundScene};

    #[test]
    fn paused_song_background_advances_shader_time_at_the_same_rate_across_displays() {
        for hz in [30, 60, 144, 240] {
            let mut clock = BackgroundClock::new();
            let mut background = BackgroundScene::new();
            background.set_artwork(0.0);
            // Warm the artwork without advancing the song or animation clock.
            while !background.is_ready() {
                background.tick(&[], 0.0);
            }
            clock.advance(0.0);
            let mut rendered_times = Vec::new();
            for frame in 1..=hz * 2 {
                let now_ms = f64::from(frame) * 1000.0 / f64::from(hz);
                let steps = clock.advance(now_ms);
                rendered_times.extend(background.tick(&steps, now_ms).steps);
            }
            assert_eq!(rendered_times.len(), 120, "{hz} Hz display");
            assert!(rendered_times.windows(2).all(|pair| pair[1] > pair[0]));
            assert!((background.time() - 2.0).abs() < 1e-10);
        }
    }

    #[test]
    fn beat_quantization_absorbs_sub_threshold_drift_and_cover_cap_clamps() {
        use super::{cover_max_edge, set_cover_max_edge, tick::quantize_beat_value};

        assert_eq!(quantize_beat_value(1.0004), quantize_beat_value(0.9997));
        assert_ne!(quantize_beat_value(1.000), quantize_beat_value(1.004));

        set_cover_max_edge(559);
        assert_eq!(cover_max_edge(), 1024);
        set_cover_max_edge(1080);
        assert_eq!(cover_max_edge(), 1080);
        set_cover_max_edge(4096);
        assert_eq!(cover_max_edge(), 2048);
        set_cover_max_edge(1024);
    }
}
