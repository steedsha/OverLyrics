use std::sync::Arc;

use anyhow::Result;
use oly_contracts::MediaMs;
use oly_render::background::artwork::prepare_artwork;
use oly_render::background::extension::{
    ExtensionAnalysis, ExtensionMetrics, analyze_extension_from_grid, compute_visible_cut_x,
    quantize_cut_x,
};
use oly_render::background::fusion::PosterBlendParams;
use oly_render::background::fusion_gpu::{FusionCompositor, VideoFrameSampler};
use oly_render::background::gpu::{BackgroundRenderer, Sampling};
use oly_render::video_gpu::VideoRenderer;

use super::{FusionFrame, MOTION_LEAD_MS, PlayerScene, can_blend_static_under_motion};

/// Quantization step for breath/beat sampling values so sub-LSB float drift
/// never busts `BackgroundRenderer::last_present` or `FusionCacheKey` between 60 Hz ticks.
const BEAT_QUANTIZE_STEP: f32 = 0.002;
/// Minimum interval (ms) between beat/breath samples (60 Hz ceiling).
const BEAT_STEP_INTERVAL_MS: f64 = 1000.0 / 60.0 - 0.5;
/// Grace period (ms) before dropping an unused `FusionCompositor` while immersion stays on.
const FUSION_RELEASE_GRACE_MS: f64 = 1500.0;

#[inline]
pub(super) fn quantize_beat_value(v: f32) -> f32 {
    (v / BEAT_QUANTIZE_STEP).round() * BEAT_QUANTIZE_STEP
}

impl PlayerScene {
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

        let (frame_beat_flash, frame_beat_wobble) = if render_background {
            self.tick_background(now_ms, dt_ms, playing, fusion_cfg.enabled)?
        } else {
            (0.0, 0.0)
        };
        let motion_updated = self.tick_motion(now_ms, lyric_ms, playing, fusion_cfg.pump_motion);

        if fusion_cfg.cover_fade >= 0.999 {
            self.fusion_prev_cover = None;
            self.prev_ext_analysis = None;
        }

        let bg_ready = self
            .background
            .as_ref()
            .is_some_and(BackgroundRenderer::is_ready);
        self.tick_video_color_sync(now_ms, playing, render_background, bg_ready);
        self.tick_fusion(
            now_ms,
            dt_ms,
            playing,
            render_background,
            bg_ready,
            motion_updated,
            frame_beat_flash,
            frame_beat_wobble,
            fusion_cfg,
        )
    }

    fn tick_background(
        &mut self,
        now_ms: f64,
        dt_ms: f64,
        playing: bool,
        fusion_enabled: bool,
    ) -> Result<(f32, f32)> {
        let Some(background) = self.background.as_mut() else {
            return Ok((0.0, 0.0));
        };
        // Keep `BackgroundRenderer` in lossless undithered RGBA16F whenever
        // Fusion will sample it (eliminating double-dither and 8-bit truncation);
        // in Classic mode match the swap chain format (BGRA8 SDR or RGBA16F HDR).
        let want_bg_16f = self.hdr_16f || fusion_enabled;
        if background.is_hdr_precision() != want_bg_16f
            && background.set_hdr_precision(want_bg_16f).is_ok()
            && !self.fusion_active_output
        {
            self.bg_texture_gen = self.bg_texture_gen.wrapping_add(1);
        }
        let sim_clock = self.sim_clock_ms.get_or_insert(now_ms);
        let is_paused = !playing;
        let step_beat = self.last_beat_step_ms.is_none()
            || self.last_beat_playing != playing
            || now_ms - self.last_beat_step_ms.unwrap_or(now_ms) >= BEAT_STEP_INTERVAL_MS;

        if step_beat {
            let beat_dt = self
                .last_beat_step_ms
                .map_or(dt_ms, |prev| (now_ms - prev).clamp(0.0, 100.0));
            self.last_beat_step_ms = Some(now_ms);
            self.last_beat_playing = playing;

            let (bass, beat_flash, beat_wobble) =
                match (&self.audio, !is_paused && self.beat.enabled) {
                    (Some(monitor), true) => (
                        monitor.bass_level(),
                        monitor.beat_pulse().powf(1.10) * self.beat.flash_strength,
                        monitor.beat_wobble() * self.beat.wobble_strength,
                    ),
                    _ => (0.0, 0.0, 0.0),
                };
            let target_speed = if is_paused {
                0.0
            } else {
                1.0 + (bass as f64) * 0.45
            };
            let target_breath = if is_paused { 0.92 } else { 1.0 + bass * 0.06 };
            let ease = (beat_dt / 240.0).clamp(0.02, 0.25);
            self.sim_speed += (target_speed - self.sim_speed) * ease;
            if is_paused && self.sim_speed < 0.004 {
                self.sim_speed = 0.0;
            }
            self.breath_smooth += (target_breath - self.breath_smooth) * (ease as f32);
            if (is_paused && (self.breath_smooth - target_breath).abs() < 0.004)
                || (!is_paused && (self.breath_smooth - target_breath).abs() < 0.001)
            {
                self.breath_smooth = target_breath;
            }
            self.quantized_breath = quantize_beat_value(self.breath_smooth);
            self.quantized_beat_flash = quantize_beat_value(beat_flash);
            self.quantized_beat_wobble = quantize_beat_value(beat_wobble);
        }
        *sim_clock += dt_ms * self.sim_speed;

        let sampling = Sampling {
            breath: self.quantized_breath,
            beat_flash: self.quantized_beat_flash,
            beat_wobble: self.quantized_beat_wobble,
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
        Ok((self.quantized_beat_flash, self.quantized_beat_wobble))
    }

    fn tick_motion(
        &mut self,
        now_ms: f64,
        lyric_ms: f64,
        playing: bool,
        pump_motion: bool,
    ) -> bool {
        let Some(video) = self.video.as_mut() else {
            return false;
        };
        if !pump_motion {
            // Keep playhead paused while decoding is suspended (e.g. Mode::Lyrics)
            // so returning to fullscreen never jumps far past the loop duration.
            video.last_now_ms = None;
            return false;
        }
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
        if !need_pump {
            return false;
        }
        let device = &self.device;
        let context = &self.context;
        let mut rendered = false;
        let video_res: Result<()> = (|| {
            if video.decoder.is_none() {
                let mut dec = oly_platform_win::media::VideoDecoder::new(
                    device.clone(),
                    context.clone(),
                )?;
                dec.open(&video.path)?;
                let resume_ms = target.max(0.0) as i64;
                if resume_ms > 0 {
                    if dec.seek(MediaMs::from_millis(resume_ms)).is_err() {
                        video.playhead_ms = 0.0;
                    }
                }
                video.just_restarted = true;
                video.last_rendered_pts_ms = None;
                video.decoder = Some(dec);
            }
            let decoder = video.decoder.as_mut().expect("ensured above");
            decoder.pump(MediaMs::from_millis(target.max(0.0) as i64))?;
            if video.looped && decoder.at_eof() && decoder.pending() == 0 {
                video.playhead_ms = 0.0;
                video.just_restarted = true;
                video.last_rendered_pts_ms = None;
                let seek_ok = decoder.seek(MediaMs::from_millis(0)).is_ok()
                    && decoder.pump(MediaMs::from_millis(0)).is_ok()
                    && decoder.pending() > 0;
                if !seek_ok {
                    // Fragmented MP4s without a seek index can reject SetCurrentPosition(0);
                    // reopen the local cached clip cleanly instead of dropping back to static.
                    decoder.open(&video.path)?;
                    decoder.pump(MediaMs::from_millis(0))?;
                }
            }
            if let Some(sample) = decoder.front() {
                let pts = sample.pts_ms.millis();
                if video.looped && video.just_restarted {
                    if (pts as f64) > video.playhead_ms {
                        video.playhead_ms = pts as f64;
                    }
                    video.just_restarted = false;
                }
                if video.renderer.size() != (sample.width, sample.height)
                    && let Some(info) = decoder.info()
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
                    rendered = true;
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
            return false;
        }
        rendered
    }

    fn tick_video_color_sync(
        &mut self,
        now_ms: f64,
        playing: bool,
        render_background: bool,
        bg_ready: bool,
    ) {
        if !render_background {
            self.video_sampler = None;
            return;
        }
        if !bg_ready {
            return;
        }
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
                        if let Some(mood_img) =
                            self.video_sync
                                .ingest_frame(now_ms, &frame_img, avg_luma, bottom_luma)
                        {
                            if let Some(bg) = self.background.as_mut() {
                                let _ = bg.set_artwork(&prepare_artwork(&mood_img));
                            }
                        }
                    }
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn tick_fusion(
        &mut self,
        now_ms: f64,
        dt_ms: f64,
        playing: bool,
        render_background: bool,
        bg_ready: bool,
        motion_updated: bool,
        frame_beat_flash: f32,
        frame_beat_wobble: f32,
        fusion_cfg: FusionFrame,
    ) -> Result<()> {
        if !fusion_cfg.enabled {
            self.last_fusion_key = None;
            self.last_uploaded_ext_sig = None;
            self.ext_transition_settle_ms = 0.0;
            self.last_ext_was_motion = false;
            if !render_background {
                self.fusion_disabled_since_ms = None;
                if self.fusion.take().is_some() {
                    self.flush_and_trim();
                }
            } else if self.fusion.is_some() {
                let since = *self.fusion_disabled_since_ms.get_or_insert(now_ms);
                if now_ms - since >= FUSION_RELEASE_GRACE_MS {
                    self.fusion = None;
                    self.fusion_disabled_since_ms = None;
                    self.flush_and_trim();
                }
            }
            if self.fusion_active_output {
                self.fusion_active_output = false;
                self.bg_texture_gen = self.bg_texture_gen.wrapping_add(1);
            }
            return Ok(());
        }
        self.fusion_disabled_since_ms = None;

        let live_motion_ready = self.video.as_ref().is_some_and(|v| v.frame_rendered);
        let has_poster = live_motion_ready || self.fusion_static_cover.is_some();
        if !(render_background && bg_ready && has_poster) {
            self.last_fusion_key = None;
            if self.fusion_active_output {
                self.fusion_active_output = false;
                self.bg_texture_gen = self.bg_texture_gen.wrapping_add(1);
            }
            return Ok(());
        }

        let out_w = fusion_cfg.output_size.0.max(1);
        let out_h = fusion_cfg.output_size.1.max(1);
        let mut resized_or_new = false;
        if self.fusion.is_none() {
            match FusionCompositor::new(self.device.clone(), self.context.clone(), out_w, out_h) {
                Ok(mut comp) => {
                    if self.hdr_16f {
                        let _ = comp.set_hdr_precision(true);
                    }
                    self.fusion = Some(comp);
                    self.last_uploaded_ext_sig = None;
                    resized_or_new = true;
                }
                Err(err) => {
                    log::warn!("fusion compositor init: {err:#}");
                }
            }
        } else if let Some(comp) = self.fusion.as_mut() {
            let prev_size = comp.output_size();
            let resize_ok = if fusion_cfg.bucket_resize {
                comp.resize_bucketed(out_w, out_h).is_ok()
            } else {
                comp.resize(out_w, out_h).is_ok()
            };
            if resize_ok && comp.output_size() != prev_size {
                resized_or_new = true;
            }
        }

        let Some(comp) = self.fusion.as_mut() else {
            return Ok(());
        };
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
            let (a_srv, b_srv, b_alpha, a_size, b_size, m_blend) =
                if ma < 0.999 && same_track_static {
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

        let is_vertical = fusion_cfg.vertical_split_y.is_some();
        let lyrics_x_clamped = fusion_cfg.lyrics_x_norm.clamp(0.42, 0.65);
        let eff_poster_w = poster_a_size.0.max(1) as f32
            + (poster_b_size.0.max(1) as f32 - poster_a_size.0.max(1) as f32) * poster_b_alpha;
        let eff_poster_h = poster_a_size.1.max(1) as f32
            + (poster_b_size.1.max(1) as f32 - poster_a_size.1.max(1) as f32) * poster_b_alpha;
        let live_cut_x = compute_visible_cut_x(
            out_w as f32,
            out_h as f32,
            eff_poster_w,
            eff_poster_h,
            lyrics_x_clamped,
        );
        let cut_x_q = quantize_cut_x(compute_visible_cut_x(
            out_w as f32,
            out_h as f32,
            poster_a_size.0.max(1) as f32,
            poster_a_size.1.max(1) as f32,
            lyrics_x_clamped,
        ));
        let cut_q_key = (cut_x_q * 100.0).round() as u32;

        // Resolve viewport-cut-aligned static ExtensionAnalysis (zero work on 16:9 + 1:1).
        let static_ext: Option<Arc<ExtensionAnalysis>> = if cut_x_q >= 0.999 {
            self.static_ext_default.clone()
        } else if let (Some(sig), Some(grid)) =
            (self.fusion_last_cover_sig, self.static_ext_grid.as_ref())
        {
            let hit = self
                .cached_cut_ext
                .as_ref()
                .filter(|(s, q, _)| *s == sig && *q == cut_q_key)
                .map(|(_, _, ext)| ext.clone());
            if let Some(ext) = hit {
                Some(ext)
            } else {
                let computed = Arc::new(analyze_extension_from_grid(grid, cut_x_q));
                self.cached_cut_ext = Some((sig, cut_q_key, computed.clone()));
                Some(computed)
            }
        } else {
            self.static_ext_default.clone()
        };

        // Upload static seam hints (`sticker_mask`, smooth feather, W2 elliptical wrap)
        // only when static cover or cut changes; live motion frames run 100% pure GPU!
        let (upload_a, upload_b, upload_alpha): (
            Option<&ExtensionAnalysis>,
            Option<&ExtensionAnalysis>,
            f32,
        ) = if !is_motion && poster_b_srv.is_some() {
            match (self.prev_ext_analysis.as_deref(), static_ext.as_deref()) {
                (Some(pa), Some(sa)) => (Some(pa), Some(sa), poster_b_alpha),
                (None, Some(sa)) => (Some(sa), None, 0.0),
                (Some(pa), None) => (Some(pa), None, 0.0),
                (None, None) => (None, None, 0.0),
            }
        } else {
            (static_ext.as_deref(), None, 0.0)
        };
        let alpha_q = (upload_alpha.clamp(0.0, 1.0) * 255.0).round() as u16;
        let ext_upload_sig = (self.fusion_last_cover_sig, cut_q_key, alpha_q);
        if self.last_uploaded_ext_sig != Some(ext_upload_sig) || !comp.has_extension() {
            match (upload_a, upload_b) {
                (Some(a), Some(b)) => {
                    comp.upload_extension_blended(a, b, upload_alpha);
                    self.last_uploaded_ext_sig = Some(ext_upload_sig);
                }
                (Some(a), None) => {
                    comp.upload_extension(a);
                    self.last_uploaded_ext_sig = Some(ext_upload_sig);
                }
                _ => {}
            }
        }

        let motion_metrics = self
            .video_sync
            .is_synced()
            .then(|| self.video_sync.motion_stage_metrics());
        let active_metrics: Option<ExtensionMetrics> = if is_motion {
            if poster_b_srv.is_some() {
                match (static_ext.as_deref().map(|e| e.metrics), motion_metrics) {
                    (Some(sa), Some(mm)) => Some(lerp_ext_metrics(sa, mm, poster_b_alpha)),
                    (Some(sa), None) => Some(sa),
                    (None, Some(mm)) => Some(mm),
                    (None, None) => None,
                }
            } else {
                motion_metrics.or_else(|| static_ext.as_deref().map(|e| e.metrics))
            }
        } else {
            match (upload_a, upload_b) {
                (Some(a), Some(b)) => Some(lerp_ext_metrics(a.metrics, b.metrics, upload_alpha)),
                (Some(a), None) => Some(a.metrics),
                _ => None,
            }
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
        let ext_v2_active = if !is_vertical { 1.0 } else { 0.0 };
        let ext_m = active_metrics.unwrap_or_default();
        let eff_white_conf = if is_vertical {
            ext_m.portrait_white_paper_conf
        } else {
            ext_m.white_paper_conf
        };
        let cur_motion_gen = self.video.as_ref().and_then(|v| v.track_gen);
        let same_track_as_static =
            cur_motion_gen.is_some() && cur_motion_gen == self.fusion_static_cover_gen;
        if is_motion {
            if cur_motion_gen != self.last_ext_motion_track_gen && !same_track_as_static {
                comp.reset_temporal_history();
            }
            self.last_ext_motion_track_gen = cur_motion_gen;
        }
        let was_settling = self.ext_transition_settle_ms > 0.0;
        let motion_state_changed = is_motion != self.last_ext_was_motion;
        let in_motion_fade = (0.001..0.999).contains(&motion_blend);
        if in_motion_fade || motion_state_changed {
            self.ext_transition_settle_ms = 360.0;
        } else if self.ext_transition_settle_ms > 0.0 {
            self.ext_transition_settle_ms = (self.ext_transition_settle_ms - dt_ms).max(0.0);
        }
        self.last_ext_was_motion = is_motion;

        let ext_dt_ms = self
            .last_ext_render_ms
            .map_or(dt_ms, |prev| (now_ms - prev).clamp(4.0, 200.0));
        let motion_gpu_mode = if is_motion { motion_blend } else { 0.0 };
        let temporal_alpha_signed = if in_motion_fade || self.ext_transition_settle_ms > 0.0 {
            // Negative sign tells `ps_ext_temporal` to suppress fast beat-cut snapping
            // so Static <-> Motion switches glide cleanly without right-wing twitching.
            let a = (1.0 - (-ext_dt_ms / 120.0).exp()).clamp(0.015, 0.42) as f32;
            -a
        } else if is_motion && playing {
            (1.0 - (-ext_dt_ms / 75.0).exp()).clamp(0.02, 0.55) as f32
        } else {
            1.0
        };
        let motion_fw = (0.115 + 0.080 * eff_white_conf).clamp(0.085, 0.215);
        let uniform_seam_fw =
            ext_m.uniform_seam_fw + (motion_fw - ext_m.uniform_seam_fw) * motion_gpu_mode;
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
                    lyrics_x_clamped
                },
                fusion_cfg.center_t.clamp(0.0, 1.0),
                poster_b_alpha,
                fusion_cfg.enter_alpha.clamp(0.0, 1.0),
            ],
            poster_b_dims: [
                poster_b_size.0.max(1) as f32,
                poster_b_size.1.max(1) as f32,
                1.0,
                0.0,
            ],
            ext_style: [
                ext_m.grain_strength,
                ext_m.drift_allowance,
                ext_m.edge_inset_x,
                ext_v2_active,
            ],
            ext_gpu: [
                live_cut_x,
                uniform_seam_fw,
                temporal_alpha_signed,
                motion_gpu_mode,
            ],
            ext_morandi: [
                ext_m.morandi_rgb[0],
                ext_m.morandi_rgb[1],
                ext_m.morandi_rgb[2],
                eff_white_conf,
            ],
        };
        if let Some(bg) = self.background.as_ref() {
            let mut key_params = params;
            key_params.motion[0] = 0.0;
            key_params.blend[1] = (key_params.blend[1] * 1000.0).round() * 0.001;
            key_params.blend[3] = (key_params.blend[3] * 1000.0).round() * 0.001;
            for c in &mut key_params.spill {
                *c = (*c * 1000.0).round() * 0.001;
            }
            for c in &mut key_params.ext_style[..3] {
                *c = (*c * 1000.0).round() * 0.001;
            }
            for c in &mut key_params.ext_morandi {
                *c = (*c * 1000.0).round() * 0.001;
            }
            key_params.ext_gpu[0] = (key_params.ext_gpu[0] * 200.0).round() * 0.005;
            key_params.ext_gpu[1] = (key_params.ext_gpu[1] * 200.0).round() * 0.005;
            key_params.ext_gpu[2] = 0.0;
            key_params.ext_gpu[3] = (key_params.ext_gpu[3] * 200.0).round() * 0.005;
            let key = super::FusionCacheKey {
                bg_epoch: bg.present_epoch(),
                motion_active: is_motion,
                motion_pts_ms: self.video.as_ref().and_then(|v| v.last_rendered_pts_ms),
                motion_track_gen: cur_motion_gen,
                static_cover_gen: self.fusion_static_cover_gen,
                has_poster_b: poster_b_srv.is_some(),
                hdr_16f: self.hdr_16f,
                ext_cut_q: cut_q_key,
                params_key: key_params.to_bytes(),
            };
            if resized_or_new
                || motion_updated
                || was_settling
                || self.ext_transition_settle_ms > 0.0
                || self.last_fusion_key != Some(key)
            {
                comp.render(poster_a_srv, bg.present_srv(), poster_b_srv, params)?;
                self.last_fusion_key = Some(key);
                self.last_ext_render_ms = Some(now_ms);
            }
            if !self.fusion_active_output || resized_or_new {
                self.fusion_active_output = true;
                self.bg_texture_gen = self.bg_texture_gen.wrapping_add(1);
            }
        }
        Ok(())
    }
}

fn lerp_ext_metrics(a: ExtensionMetrics, b: ExtensionMetrics, t: f32) -> ExtensionMetrics {
    let t = t.clamp(0.0, 1.0);
    let m = |x: f32, y: f32| x + (y - x) * t;
    ExtensionMetrics {
        edge_inset_x: m(a.edge_inset_x, b.edge_inset_x),
        right_luma_srgb: m(a.right_luma_srgb, b.right_luma_srgb),
        right_ambient_rgb: [
            m(a.right_ambient_rgb[0], b.right_ambient_rgb[0]),
            m(a.right_ambient_rgb[1], b.right_ambient_rgb[1]),
            m(a.right_ambient_rgb[2], b.right_ambient_rgb[2]),
        ],
        top_right_luma_srgb: m(a.top_right_luma_srgb, b.top_right_luma_srgb),
        portrait_top_right_luma_srgb: m(
            a.portrait_top_right_luma_srgb,
            b.portrait_top_right_luma_srgb,
        ),
        bottom_field_luma_srgb: m(a.bottom_field_luma_srgb, b.bottom_field_luma_srgb),
        bottom_field_ambient_rgb: [
            m(a.bottom_field_ambient_rgb[0], b.bottom_field_ambient_rgb[0]),
            m(a.bottom_field_ambient_rgb[1], b.bottom_field_ambient_rgb[1]),
            m(a.bottom_field_ambient_rgb[2], b.bottom_field_ambient_rgb[2]),
        ],
        grain_strength: m(a.grain_strength, b.grain_strength),
        drift_allowance: m(a.drift_allowance, b.drift_allowance),
        uniform_seam_fw: m(a.uniform_seam_fw, b.uniform_seam_fw),
        white_paper_conf: m(a.white_paper_conf, b.white_paper_conf),
        portrait_white_paper_conf: m(a.portrait_white_paper_conf, b.portrait_white_paper_conf),
        morandi_rgb: [
            m(a.morandi_rgb[0], b.morandi_rgb[0]),
            m(a.morandi_rgb[1], b.morandi_rgb[1]),
            m(a.morandi_rgb[2], b.morandi_rgb[2]),
        ],
    }
}
