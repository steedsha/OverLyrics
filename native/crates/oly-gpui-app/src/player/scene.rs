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
use oly_contracts::MediaMs;
use oly_platform_win::audio::{
    AudioMonitor, DEFAULT_FLASH_STRENGTH, DEFAULT_FLASH_THRESHOLD, DEFAULT_WOBBLE_STRENGTH,
    DEFAULT_WOBBLE_THRESHOLD,
};
use oly_platform_win::media::VideoDecoder;
use oly_render::background::artwork::{PreparedArtwork, RgbaImage, prepare_artwork};
use oly_render::background::fusion::{FusionSmoother, PosterBlendParams, VideoColorSync};
use oly_render::background::fusion_gpu::{FusionCompositor, StaticCoverTexture, VideoFrameSampler};
use oly_render::background::gpu::{BackgroundRenderer, Sampling};
use oly_render::background::lifecycle::BackgroundClock;
use oly_render::background::presentation::{WindowMode, immersion_scrim};
use oly_render::video_gpu::{VideoContext, VideoDevice, VideoRenderer, VideoTexture};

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
    pub accent_hex: Option<u32>,
    pub sig: (usize, u64),
}

/// Decode a PNG/JPEG cover from memory and precompute its background field &
/// accent colour on the caller's background thread.
const MAX_COVER_EDGE: u32 = 2048;

pub fn decode_cover(bytes: &[u8]) -> Result<Cover> {
    use std::hash::{Hash, Hasher};
    let decoded = image::load_from_memory(bytes).context("decoding the cover image")?;
    let (raw_w, raw_h) = (decoded.width(), decoded.height());
    let decoded = if raw_w > MAX_COVER_EDGE || raw_h > MAX_COVER_EDGE {
        decoded.resize(
            MAX_COVER_EDGE,
            MAX_COVER_EDGE,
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
    Ok(Cover {
        width,
        height,
        rgba,
        prepared,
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
    pub output_size: (u32, u32),
    pub fusion_mix: f32,
    pub extended_mix: f32,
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
            output_size: (1, 1),
            fusion_mix: 1.0,
            extended_mix: 0.0,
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
    fusion_smoother: FusionSmoother,
    video_sync: VideoColorSync,
    fusion_active_output: bool,
    hdr_16f: bool,
    bg_texture_gen: u64,
    audio: Option<AudioMonitor>,
    beat: BeatConfig,
    sim_speed: f64,
    breath_smooth: f32,
    last_frame_ms: Option<f64>,
    sim_clock_ms: Option<f64>,
    video: Option<MotionCover>,
    /// Sampling policy, fixed to the frozen profile's default.
    sampling: Sampling,
    /// Cover size, for the caller's layout.
    pub cover_size: (u32, u32),
}

struct MotionCover {
    decoder: VideoDecoder,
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
            fusion_smoother: FusionSmoother::default(),
            video_sync: VideoColorSync::default(),
            fusion_active_output: false,
            hdr_16f: false,
            bg_texture_gen: 1,
            audio: None,
            beat: BeatConfig::default(),
            sim_speed: 1.0,
            breath_smooth: 1.0,
            last_frame_ms: None,
            sim_clock_ms: None,
            video: None,
            // The window shape's own scrim: the reference samples the middle
            // band of the artwork and multiplies it by `immersionScrim('window')`
            // = 0.19 at every stop. Without it the field reads far brighter
            // than the reference frame.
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
        self.cover_size = (0, 0);
        if self.fusion_active_output && !self.has_motion_frame() {
            self.fusion_active_output = false;
            self.bg_texture_gen = self.bg_texture_gen.wrapping_add(1);
        }
    }

    pub fn clear_cover(&mut self) {
        if let Some(background) = self.background.as_mut() { background.clear(); }
        self.clear_static_cover();
        self.video_sync.reset();
        if self.fusion_active_output {
            self.fusion_active_output = false;
            self.bg_texture_gen = self.bg_texture_gen.wrapping_add(1);
        }
    }

    pub fn has_background(&self) -> bool {
        self.background.as_ref().is_some_and(BackgroundRenderer::is_ready)
    }

    pub fn has_background_work(&self) -> bool {
        self.background.as_ref().is_some_and(BackgroundRenderer::has_work)
    }

    /// True while the immersion background is still animating (playing,
    /// decelerating smoothly after pause, warming up, or cross-fading).
    /// Returns `false` once paused and settled so idle GPU usage drops to ~0%.
    pub fn is_background_moving(&self) -> bool {
        self.has_background_work() || self.sim_speed > 0.004 || (self.breath_smooth - 0.92).abs() > 0.004
    }

    /// Reclaims the full-resolution Fusion output texture (up to ~33 MB at 4K)
    /// while the window is hidden or wallpaper-sleeping.
    pub fn reclaim_fusion_output(&mut self) {
        if self.fusion.take().is_some() || self.fusion_active_output {
            self.fusion_active_output = false;
            self.bg_texture_gen = self.bg_texture_gen.wrapping_add(1);
        }
    }

    /// Releases the previous track's cover texture (up to 16 MB) when crossfade is inactive.
    pub fn clear_prev_cover(&mut self) {
        self.fusion_prev_cover = None;
    }

    /// True when a decoded static cover texture is currently uploaded on the GPU.
    pub fn has_static_cover(&self) -> bool {
        self.fusion_static_cover.is_some()
    }

    /// The GPU static cover texture for zero-copy GPUI registration.
    pub fn static_cover_texture(&self) -> Option<&VideoTexture> {
        self.fusion_static_cover.as_ref().map(StaticCoverTexture::texture)
    }

    /// The previous static cover (or frozen motion snapshot) texture during track crossfade.
    pub fn prev_cover_texture(&self) -> Option<&VideoTexture> {
        self.fusion_prev_cover.as_ref().map(StaticCoverTexture::texture)
    }

    /// Install a decoded cover as the immersion background's artwork.
    pub fn set_cover(&mut self, cover: &Cover) -> Result<()> {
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
        cover: &Cover,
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
            match StaticCoverTexture::from_rgba(&self.device, &cover.rgba) {
                Ok(tex) => {
                    self.fusion_prev_cover = self.fusion_static_cover.take();
                    if self.fusion_prev_cover.is_none() {
                        self.fusion_smoother = FusionSmoother::new(tex.avg_luma, tex.bottom_luma);
                    }
                    self.fusion_static_cover = Some(tex);
                    self.fusion_static_cover_gen = track_gen;
                    self.fusion_last_cover_sig = Some(cover.sig);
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
        }
        Ok(())
    }

    /// Resize the background's present target. The window's own size is the
    /// reference: the CSS backdrop is painted at the window's device pixels.
    pub fn resize(&mut self, width: u32, height: u32) {
        if let Some(background) = self.background.as_mut() {
            let prev = background.present_size();
            let _ = background.resize(width.max(1), height.max(1));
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
            decoder,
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

    /// Advance every pass to `now_ms`.
    ///
    /// The video only re-decodes when the playhead actually moved: on a paused
    /// frame the texture from the previous frame is still correct, and pumping
    /// the decoder again would burn a decode per presented frame.
    pub fn tick(
        &mut self,
        now_ms: f64,
        lyric_ms: f64,
        playing: bool,
        render_background: bool,
        fusion_cfg: FusionFrame,
    ) -> Result<()> {
        let dt_ms = self
            .last_frame_ms
            .map_or(16.667, |prev| (now_ms - prev).clamp(0.0, 100.0));
        self.last_frame_ms = Some(now_ms);
        let mut frame_beat_flash = 0.0f32;
        let mut frame_beat_wobble = 0.0f32;
        if render_background {
            if let Some(background) = self.background.as_mut() {
                // Keep `BackgroundRenderer` in lossless undithered RGBA16F whenever
                // Fusion will sample it (eliminating double-dither and 8-bit truncation);
                // in Classic mode match the swap chain format (BGRA8 SDR or RGBA16F HDR).
                let want_bg_16f = self.hdr_16f || fusion_cfg.enabled;
                if background.is_hdr_precision() != want_bg_16f {
                    if background.set_hdr_precision(want_bg_16f).is_ok() && !self.fusion_active_output {
                        self.bg_texture_gen = self.bg_texture_gen.wrapping_add(1);
                    }
                }
                let sim_clock = self.sim_clock_ms.get_or_insert(now_ms);

                let is_paused = !playing;
                let (bass, beat_flash, beat_wobble) =
                    match (&self.audio, !is_paused && self.beat.enabled) {
                        (Some(monitor), true) => (
                            monitor.bass_level(),
                            monitor.beat_pulse().powf(1.10) * self.beat.flash_strength,
                            monitor.beat_wobble() * self.beat.wobble_strength,
                        ),
                        _ => (0.0, 0.0, 0.0),
                    };
                frame_beat_flash = beat_flash;
                frame_beat_wobble = beat_wobble;
                let target_speed = if is_paused {
                    0.0
                } else {
                    1.0 + (bass as f64) * 0.45
                };
                let target_breath = if is_paused {
                    0.92
                } else {
                    1.0 + bass * 0.06
                };
                let ease = (dt_ms / 240.0).clamp(0.02, 0.25);
                self.sim_speed += (target_speed - self.sim_speed) * ease;
                if is_paused && self.sim_speed < 0.004 {
                    self.sim_speed = 0.0;
                }
                self.breath_smooth += (target_breath - self.breath_smooth) * (ease as f32);
                if is_paused && (self.breath_smooth - target_breath).abs() < 0.004 {
                    self.breath_smooth = target_breath;
                }
                *sim_clock += dt_ms * self.sim_speed;

                let sampling = Sampling {
                    breath: self.breath_smooth,
                    beat_flash,
                    beat_wobble,
                    ..self.sampling
                };
                let times = if self.sim_speed > 0.0 {
                    self.background_clock.advance(*sim_clock)
                } else {
                    Vec::new()
                };
                background.tick(&times, now_ms, sampling)?;
                // Spread initial warm-up over a few frames (up to 4 extra bursts
                // = 450 steps/frame) instead of blocking one UI frame for all
                // 2,700 steps (18,900 draw calls).
                let mut extra_bursts = 0u32;
                while !background.is_ready() && background.has_work() && extra_bursts < 4 {
                    background.tick(&[], now_ms, sampling)?;
                    extra_bursts += 1;
                }
            }
        }
        if let Some(video) = self.video.as_mut() {
            if !fusion_cfg.pump_motion {
                // Keep playhead paused while decoding is suspended (e.g. Mode::Lyrics)
                // so returning to fullscreen never jumps far past the loop duration.
                video.last_now_ms = None;
            } else {
                let dt = video
                    .last_now_ms
                    .map(|prev| (now_ms - prev).clamp(0.0, 200.0))
                    .unwrap_or(0.0);
                video.last_now_ms = Some(now_ms);
                let target = if video.looped {
                    if playing {
                        video.playhead_ms = (video.playhead_ms.max(0.0) + dt).max(0.0);
                    } else if video.playhead_ms < 0.0 {
                        video.playhead_ms = 0.0;
                    }
                    video.playhead_ms
                } else {
                    lyric_ms + MOTION_LEAD_MS
                };
                let need_pump = if video.looped {
                    playing || !video.frame_rendered
                } else {
                    (video.playhead_ms - target).abs() >= 0.5 || playing
                };
                if need_pump {
                    let device = &self.device;
                    let context = &self.context;
                    let video_res: Result<()> = (|| {
                        video
                            .decoder
                            .pump(MediaMs::from_millis(target.max(0.0) as i64))?;
                        if video.looped && video.decoder.at_eof() && video.decoder.pending() == 0 {
                            video.playhead_ms = 0.0;
                            video.just_restarted = true;
                            video.last_rendered_pts_ms = None;
                            let seek_ok = video.decoder.seek(MediaMs::from_millis(0)).is_ok()
                                && video.decoder.pump(MediaMs::from_millis(0)).is_ok()
                                && video.decoder.pending() > 0;
                            if !seek_ok {
                                // Fragmented MP4s without a seek index can reject SetCurrentPosition(0);
                                // reopen the local cached clip cleanly instead of dropping back to static.
                                video.decoder.open(&video.path)?;
                                video.decoder.pump(MediaMs::from_millis(0))?;
                            }
                        }
                        if let Some(sample) = video.decoder.front() {
                            let pts = sample.pts_ms.millis();
                            if video.looped && video.just_restarted {
                                if (pts as f64) > video.playhead_ms {
                                    video.playhead_ms = pts as f64;
                                }
                                video.just_restarted = false;
                            }
                            if video.renderer.size() != (sample.width, sample.height)
                                && let Some(info) = video.decoder.info()
                            {
                                let space = oly_render::video::ColourSpace {
                                    matrix: info.colour.matrix,
                                    range: info.colour.range,
                                    transfer: info.colour.transfer.to_string(),
                                };
                                video.renderer = VideoRenderer::new(
                                    device,
                                    context,
                                    sample.width,
                                    sample.height,
                                    &space,
                                )?;
                                video.last_rendered_pts_ms = None;
                            }
                            if video.last_rendered_pts_ms != Some(pts) || !video.frame_rendered {
                                video
                                    .renderer
                                    .render_nv12_texture(context, &sample.texture)?;
                                video.last_rendered_pts_ms = Some(pts);
                                video.frame_rendered = true;
                            }
                        }
                        if !video.looped {
                            video.playhead_ms = target;
                        }
                        Ok(())
                    })();
                    if let Err(err) = video_res {
                        // Never abort scene.tick on motion decoder errors, or Fusion
                        // stays frozen on plain BackgroundRenderer until manual reset.
                        log::warn!(
                            "motion cover tick failed ({}); falling back to static artwork: {err:#}",
                            video.path.display()
                        );
                        self.clear_motion();
                    }
                }
            }
        }

        if fusion_cfg.cover_fade >= 0.999 {
            self.fusion_prev_cover = None;
        }

        // Live 64x64 motion cover colour sync (runs for both Classic and Fusion
        // immersion backgrounds so colour blobs always follow the live video cover).
        let bg_ready = self.background.as_ref().is_some_and(BackgroundRenderer::is_ready);
        if render_background && bg_ready {
            if let Some(video) = self.video.as_ref().filter(|v| v.frame_rendered) {
                if self.video_sync.should_sample(now_ms, !playing) {
                    if self.video_sampler.is_none() {
                        match VideoFrameSampler::new(&self.device, self.context.clone()) {
                            Ok(sampler) => self.video_sampler = Some(sampler),
                            Err(err) => log::warn!("video colour sampler init: {err:#}"),
                        }
                    }
                    if let Some(sampler) = self.video_sampler.as_mut() {
                        if let Ok(Some((frame_img, avg_luma, bottom_luma))) =
                            sampler.sample_srv_64x64(video.renderer.output_srv())
                        {
                            if let Some(mood_img) = self.video_sync.ingest_frame(
                                now_ms,
                                &frame_img,
                                avg_luma,
                                bottom_luma,
                            ) {
                                if let Some(bg) = self.background.as_mut() {
                                    let _ = bg.set_artwork(&prepare_artwork(&mood_img));
                                }
                            }
                        }
                    }
                }
            }
        } else if !render_background {
            self.video_sampler = None;
        }

        // Fusion full-bleed poster -> live background composite pass.
        if !fusion_cfg.enabled {
            // Keep the compiled FusionCompositor alive while immersion background
            // stays active so Classic <-> Fusion toggles never hitch rebuilding
            // D3D11 pipelines or full-res render targets; reclaim only when
            // immersion background itself turns off.
            if !render_background {
                self.fusion = None;
            }
            if self.fusion_active_output {
                self.fusion_active_output = false;
                self.bg_texture_gen = self.bg_texture_gen.wrapping_add(1);
            }
            return Ok(());
        }

        let live_motion_ready = self.video.as_ref().is_some_and(|v| v.frame_rendered);
        let has_poster = live_motion_ready || self.fusion_static_cover.is_some();
        if render_background && bg_ready && has_poster {
            let out_w = fusion_cfg.output_size.0.max(1);
            let out_h = fusion_cfg.output_size.1.max(1);
            let mut resized_or_new = false;
            if self.fusion.is_none() {
                match FusionCompositor::new(
                    self.device.clone(),
                    self.context.clone(),
                    out_w,
                    out_h,
                ) {
                    Ok(mut comp) => {
                        if self.hdr_16f {
                            let _ = comp.set_hdr_precision(true);
                        }
                        self.fusion = Some(comp);
                        resized_or_new = true;
                    }
                    Err(err) => {
                        log::warn!("fusion compositor init: {err:#}");
                    }
                }
            } else if let Some(comp) = self.fusion.as_mut() {
                if comp.output_size() != (out_w, out_h) {
                    if comp.resize(out_w, out_h).is_ok() {
                        resized_or_new = true;
                    }
                }
            }

            if let Some(comp) = self.fusion.as_mut() {
                let static_luma = self
                    .fusion_static_cover
                    .as_ref()
                    .map(|c| (c.avg_luma, c.bottom_luma))
                    .unwrap_or((0.35, 0.35));

                let (
                    poster_a_srv,
                    poster_b_srv,
                    poster_b_alpha,
                    poster_a_size,
                    poster_b_size,
                    is_motion,
                    motion_blend,
                    target_avg,
                    target_bot,
                    target_spill_rgb,
                    target_spill_str,
                ) = if let Some(video) = self.video.as_ref().filter(|v| v.frame_rendered) {
                    let ma = fusion_cfg.motion_alpha.clamp(0.0, 1.0);
                    let vid_size = video.renderer.size();
                    // Invariant: NEVER blend a previous track's static cover beneath a new
                    // track's motion cover during fade-in.
                    let same_track_static =
                        can_blend_static_under_motion(self.fusion_static_cover_gen, video.track_gen);
                    let (a_srv, b_srv, b_alpha, a_size, b_size, m_blend) = if ma < 0.999
                        && same_track_static
                    {
                        if let Some(sc) = self.fusion_static_cover.as_ref() {
                            (
                                sc.srv(),
                                Some(video.renderer.output_srv()),
                                ma,
                                sc.size,
                                vid_size,
                                ma,
                            )
                        } else {
                            (video.renderer.output_srv(), None, 0.0, vid_size, vid_size, 1.0)
                        }
                    } else {
                        (video.renderer.output_srv(), None, 0.0, vid_size, vid_size, 1.0)
                    };
                    (
                        a_srv,
                        b_srv,
                        b_alpha,
                        a_size,
                        b_size,
                        true,
                        m_blend,
                        if self.video_sync.is_synced() {
                            self.video_sync.avg_luma()
                        } else {
                            static_luma.0
                        },
                        if self.video_sync.is_synced() {
                            self.video_sync.bottom_luma()
                        } else {
                            static_luma.1
                        },
                        if self.video_sync.is_synced() {
                            self.video_sync.spill_rgb()
                        } else {
                            [0.0; 3]
                        },
                        if self.video_sync.is_synced() {
                            self.video_sync.spill_strength()
                        } else {
                            0.0
                        },
                    )
                } else if let Some(sc) = self.fusion_static_cover.as_ref() {
                    let cf = fusion_cfg.cover_fade.clamp(0.0, 1.0);
                    let (a_srv, b_srv, b_alpha, a_size, b_size) = if cf < 0.999 {
                        if let Some(prev) = self.fusion_prev_cover.as_ref() {
                            (
                                prev.srv(),
                                Some(sc.srv()),
                                oly_ui::color::smoothstep01(cf),
                                prev.size,
                                sc.size,
                            )
                        } else {
                            (sc.srv(), None, 0.0, sc.size, sc.size)
                        }
                    } else {
                        (sc.srv(), None, 0.0, sc.size, sc.size)
                    };
                    (
                        a_srv,
                        b_srv,
                        b_alpha,
                        a_size,
                        b_size,
                        false,
                        0.0,
                        sc.avg_luma,
                        sc.bottom_luma,
                        [0.0; 3],
                        0.0,
                    )
                } else {
                    return Ok(());
                };

                self.fusion_smoother.step(
                    dt_ms,
                    is_motion,
                    !playing,
                    target_avg,
                    target_bot,
                    target_spill_rgb,
                    target_spill_str,
                );

                let poster_wobble = if !playing || !self.beat.enabled {
                    0.0
                } else {
                    fusion_cfg.poster_beat_wobble.clamp(0.0, 2.0)
                };
                let sim_sec = (self.sim_clock_ms.unwrap_or(now_ms) * 0.001) as f32;
                let params = PosterBlendParams {
                    dims: [
                        out_w as f32,
                        out_h as f32,
                        poster_a_size.0.max(1) as f32,
                        poster_a_size.1.max(1) as f32,
                    ],
                    motion: [sim_sec, frame_beat_flash, frame_beat_wobble, poster_wobble],
                    blend: [
                        fusion_cfg.fusion_mix.clamp(0.0, 1.0),
                        self.fusion_smoother.avg_luma,
                        motion_blend,
                        self.fusion_smoother.bottom_luma,
                    ],
                    spill: [
                        self.fusion_smoother.spill_rgb[0],
                        self.fusion_smoother.spill_rgb[1],
                        self.fusion_smoother.spill_rgb[2],
                        self.fusion_smoother.spill_strength,
                    ],
                    layout: [
                        if let Some(vy) = fusion_cfg.vertical_split_y {
                            -vy.clamp(0.35, 0.70)
                        } else {
                            fusion_cfg.lyrics_x_norm.clamp(0.42, 0.65)
                        },
                        fusion_cfg.center_t.clamp(0.0, 1.0),
                        poster_b_alpha,
                        fusion_cfg.enter_alpha.clamp(0.0, 1.0),
                    ],
                    poster_b_dims: [
                        poster_b_size.0.max(1) as f32,
                        poster_b_size.1.max(1) as f32,
                        fusion_cfg.extended_mix.clamp(0.0, 1.0),
                        0.0,
                    ],
                };
                if let Some(bg) = self.background.as_ref() {
                    comp.render(poster_a_srv, bg.present_srv(), poster_b_srv, params)?;
                    if !self.fusion_active_output || resized_or_new {
                        self.fusion_active_output = true;
                        self.bg_texture_gen = self.bg_texture_gen.wrapping_add(1);
                    }
                }
            }
        } else if self.fusion_active_output {
            self.fusion_active_output = false;
            self.bg_texture_gen = self.bg_texture_gen.wrapping_add(1);
        }
        Ok(())
    }

    /// Drop the motion cover's decoder when the track changes.
    pub fn clear_motion(&mut self) {
        if let Some(video) = self.video.as_mut() {
            video.decoder.release();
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
}
