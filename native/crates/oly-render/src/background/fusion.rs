//! Portable CPU-side state and analysis helpers for the full-bleed Fusion
//! poster-to-background mode (`shaders/fusion.hlsl`).
//!
//! Zero Win32/D3D11 dependencies outside the Windows-only shader compile test.

use super::artwork::RgbaImage;
use super::extension::ExtensionMetrics;

/// HLSL source for `vs_main`, `ps_poster_blend`, and `ps_copy` (`shaders/fusion.hlsl`).
#[cfg(any(test, not(oly_precompiled_shaders)))]
pub const FUSION_SHADER_SOURCE: &str = include_str!("../../shaders/fusion.hlsl");

/// Dimension of the tiny GPU-downsampled RGBA8 frame fed into [`VideoColorSync`].
pub const VIDEO_SAMPLE_DIM: u32 = 64;
/// Cadence (ms) for lightweight live motion frame sampling (Ambilight spill + luma).
pub const VIDEO_LIVE_SAMPLE_MS: f64 = 120.0;
/// Multi-frame averaging window (ms) before settling the 4-lobe background mood once.
pub const VIDEO_MOOD_WINDOW_MS: f64 = 4800.0;
/// Minimum cooldown (ms) between sustained multi-second scene mood swaps.
pub const VIDEO_SUSTAINED_SHIFT_COOLDOWN_MS: f64 = 4800.0;
/// Default left-poster elastic beat-bounce multiplier (`g_motion.w`).
pub const DEFAULT_POSTER_WOBBLE: f32 = 0.55;

/// Constant buffer layout for `cbuffer PosterBlendParams : register(b1)` in
/// `shaders/fusion.hlsl` (144 bytes, 16-byte aligned).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct PosterBlendParams {
    /// `(win_w, win_h, poster_a_w, poster_a_h)`
    pub dims: [f32; 4],
    /// `(time_sec, beat_flash, beat_wobble, poster_wobble_strength)`
    pub motion: [f32; 4],
    /// `(fusion_toggle_mix, avg_luma_smooth, motion_blend, bottom_luma_smooth)`
    pub blend: [f32; 4],
    /// `(spill_r, spill_g, spill_b, spill_strength)` live Ambilight edge glow
    pub spill: [f32; 4],
    /// `(lyrics_x_norm, center_t, poster_b_alpha, enter_alpha)`
    pub layout: [f32; 4],
    /// `(poster_b_w, poster_b_h, extended_glass_mix, hdr_16f)`
    pub poster_b_dims: [f32; 4],
    /// `(grain_strength, drift_allowance, right_edge_inset, ext_v2_active)`
    pub ext_style: [f32; 4],
    /// `(cut_x, uniform_seam_fw, temporal_alpha, motion_gpu_mode)`
    pub ext_gpu: [f32; 4],
    /// `(morandi_r, morandi_g, morandi_b, white_paper_conf)`
    pub ext_morandi: [f32; 4],
}

impl PosterBlendParams {
    pub fn to_bytes(self) -> [u8; 144] {
        let mut out = [0u8; 144];
        let mut at = 0;
        for row in [
            self.dims,
            self.motion,
            self.blend,
            self.spill,
            self.layout,
            self.poster_b_dims,
            self.ext_style,
            self.ext_gpu,
            self.ext_morandi,
        ] {
            for v in row {
                out[at..at + 4].copy_from_slice(&v.to_le_bytes());
                at += 4;
            }
        }
        debug_assert_eq!(at, 144);
        out
    }
}

/// 3-zone adaptive stage polarity driving lyrics ink, soft ambient lyric contrast
/// halo on bright seamless stages, bottom caption/playbar polarity, and top-right controls.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct StagePolarity {
    pub lyrics_light_t: f32,
    pub lyrics_ink_rgb: [f32; 3],
    /// Soft ambient shadow behind white lyrics on bright seamless stages (`brat`, `honeybee`),
    /// `[r, g, b, alpha]` in `0.0..=1.0`. Zero alpha on dark/mid stages.
    pub lyrics_shadow_rgba: [f32; 4],
    /// Smooth `[0.0..=1.0]` legibility boost for unlit/inactive white lyrics on bright stages.
    pub lyrics_bright_boost: f32,
    pub bottom_light_t: f32,
    pub bottom_scrim_need: f32,
    pub top_right_light_t: f32,
}

impl Default for StagePolarity {
    fn default() -> Self {
        Self {
            lyrics_light_t: 0.0,
            lyrics_ink_rgb: [1.0, 1.0, 1.0],
            lyrics_shadow_rgba: [0.0; 4],
            lyrics_bright_boost: 0.0,
            bottom_light_t: 0.0,
            bottom_scrim_need: 0.0,
            top_right_light_t: 0.0,
        }
    }
}

impl StagePolarity {
    pub fn quantized(self) -> Self {
        let q = |v: f32| (v.clamp(0.0, 1.0) * 255.0).round() / 255.0;
        Self {
            lyrics_light_t: q(self.lyrics_light_t),
            lyrics_ink_rgb: [
                q(self.lyrics_ink_rgb[0]),
                q(self.lyrics_ink_rgb[1]),
                q(self.lyrics_ink_rgb[2]),
            ],
            lyrics_shadow_rgba: [
                q(self.lyrics_shadow_rgba[0]),
                q(self.lyrics_shadow_rgba[1]),
                q(self.lyrics_shadow_rgba[2]),
                q(self.lyrics_shadow_rgba[3]),
            ],
            lyrics_bright_boost: q(self.lyrics_bright_boost),
            bottom_light_t: q(self.bottom_light_t),
            bottom_scrim_need: q(self.bottom_scrim_need),
            top_right_light_t: q(self.top_right_light_t),
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct StagePolaritySmoother {
    current: StagePolarity,
    lyrics_is_light: bool,
    bottom_is_light: bool,
    top_right_is_light: bool,
    animating: bool,
}

impl StagePolaritySmoother {
    pub fn current(&self) -> StagePolarity {
        self.current
    }

    pub fn is_animating(&self) -> bool {
        self.animating
    }

    fn evaluate_targets(
        &mut self,
        extended_gate: f32,
        center_t: f32,
        metrics: Option<&ExtensionMetrics>,
    ) -> StagePolarity {
        let gate = extended_gate.clamp(0.0, 1.0);
        let center_t = center_t.clamp(0.0, 1.0);
        let Some(m) = metrics.filter(|_| gate > 0.001) else {
            self.lyrics_is_light = false;
            self.bottom_is_light = false;
            self.top_right_is_light = false;
            return StagePolarity::default();
        };

        // White lyrics everywhere on dark, Morandi, bright sky (`honeybee`), and bright
        // neon (`brat`) stages; only fall back to dark ink on extreme near-white stages
        // (> 0.86) that somehow bypassed W2 Morandi.
        if self.lyrics_is_light {
            if m.right_luma_srgb < 0.78 {
                self.lyrics_is_light = false;
            }
        } else if m.right_luma_srgb > 0.86 {
            self.lyrics_is_light = true;
        }

        let eff_bot_luma =
            m.bottom_left_luma_srgb + (m.bottom_center_luma_srgb - m.bottom_left_luma_srgb) * center_t;
        if self.bottom_is_light {
            if eff_bot_luma < 0.66 {
                self.bottom_is_light = false;
            }
        } else if eff_bot_luma > 0.74 {
            self.bottom_is_light = true;
        }

        // Thin hairline top-right window caption icons flip to charcoal slightly earlier
        // (0.66 / 0.58) so close/min/max glyphs stay sharp on bright neon/sky covers.
        if self.top_right_is_light {
            if m.top_right_luma_srgb < 0.58 {
                self.top_right_is_light = false;
            }
        } else if m.top_right_luma_srgb > 0.66 {
            self.top_right_is_light = true;
        }

        let lyrics_t = if self.lyrics_is_light { gate } else { 0.0 };
        let bottom_t = if self.bottom_is_light { gate } else { 0.0 };
        let top_right_t = if self.top_right_is_light { gate } else { 0.0 };
        let eff_bot_contrast = m.bottom_left_contrast
            + (m.bottom_center_contrast - m.bottom_left_contrast) * center_t;
        let scrim_need = smoothstep_f32(0.10, 0.28, eff_bot_contrast) * gate;
        let ink = [
            1.0 + (m.right_ink_rgb[0] - 1.0) * lyrics_t,
            1.0 + (m.right_ink_rgb[1] - 1.0) * lyrics_t,
            1.0 + (m.right_ink_rgb[2] - 1.0) * lyrics_t,
        ];
        // Soft ambient hue-harmonized shadow & contrast lift behind white lyrics on
        // seamless bright stages (e.g. brat green L≈0.69, honeybee sky L≈0.64).
        let bright_boost = smoothstep_f32(0.48, 0.68, m.right_luma_srgb) * (1.0 - lyrics_t) * gate;
        let shadow_rgb = harmonize_shadow_rgb(m.right_ambient_rgb);
        let shadow_rgba = [
            shadow_rgb[0],
            shadow_rgb[1],
            shadow_rgb[2],
            (0.46 * bright_boost).clamp(0.0, 0.52),
        ];
        StagePolarity {
            lyrics_light_t: lyrics_t,
            lyrics_ink_rgb: ink,
            lyrics_shadow_rgba: shadow_rgba,
            lyrics_bright_boost: bright_boost,
            bottom_light_t: bottom_t,
            bottom_scrim_need: scrim_need,
            top_right_light_t: top_right_t,
        }
    }

    pub fn snap(
        &mut self,
        extended_gate: f32,
        center_t: f32,
        metrics: Option<&ExtensionMetrics>,
    ) {
        self.lyrics_is_light = false;
        self.bottom_is_light = false;
        self.top_right_is_light = false;
        self.current = self.evaluate_targets(extended_gate, center_t, metrics);
        self.animating = false;
    }

    pub fn step(
        &mut self,
        dt_ms: f64,
        is_motion: bool,
        extended_gate: f32,
        center_t: f32,
        metrics: Option<&ExtensionMetrics>,
    ) -> StagePolarity {
        let target = self.evaluate_targets(extended_gate, center_t, metrics);
        let tau = if is_motion { 600.0 } else { 260.0 };
        let ease = (1.0 - (-dt_ms.clamp(0.0, 200.0) / tau).exp()).clamp(0.01, 0.45) as f32;
        let mut moving = false;
        let mut approach = |cur: &mut f32, tgt: f32| {
            let next = *cur + (tgt - *cur) * ease;
            if (next - tgt).abs() < 0.002 {
                *cur = tgt;
            } else {
                *cur = next;
                moving = true;
            }
        };
        approach(&mut self.current.lyrics_light_t, target.lyrics_light_t);
        for c in 0..3 {
            approach(&mut self.current.lyrics_ink_rgb[c], target.lyrics_ink_rgb[c]);
        }
        for c in 0..4 {
            approach(
                &mut self.current.lyrics_shadow_rgba[c],
                target.lyrics_shadow_rgba[c],
            );
        }
        approach(
            &mut self.current.lyrics_bright_boost,
            target.lyrics_bright_boost,
        );
        approach(&mut self.current.bottom_light_t, target.bottom_light_t);
        approach(&mut self.current.bottom_scrim_need, target.bottom_scrim_need);
        approach(&mut self.current.top_right_light_t, target.top_right_light_t);
        self.animating = moving;
        self.current
    }
}

/// Derives a deeply harmonized ambient shadow color from the right-stage background
/// color (e.g. deep olive on neon lime green, deep cerulean on sunlit sky, charcoal on
/// achromatic grey), capped strictly at sRGB luma `<= 0.11`.
fn harmonize_shadow_rgb(bg_srgb: [f32; 3]) -> [f32; 3] {
    let max_c = bg_srgb[0].max(bg_srgb[1]).max(bg_srgb[2]).max(1e-4);
    let min_c = bg_srgb[0].min(bg_srgb[1]).min(bg_srgb[2]);
    let chroma = (max_c - min_c).clamp(0.0, 1.0);
    let norm = [bg_srgb[0] / max_c, bg_srgb[1] / max_c, bg_srgb[2] / max_c];
    let tint_w = (chroma * 1.45).clamp(0.0, 0.72);
    let base = [0.050f32, 0.056, 0.068];
    let out = [
        base[0] * (1.0 - tint_w) + norm[0] * 0.14 * tint_w,
        base[1] * (1.0 - tint_w) + norm[1] * 0.14 * tint_w,
        base[2] * (1.0 - tint_w) + norm[2] * 0.14 * tint_w,
    ];
    let l = 0.2126 * out[0] + 0.7152 * out[1] + 0.0722 * out[2];
    if l > 0.11 {
        let s = 0.11 / l;
        [out[0] * s, out[1] * s, out[2] * s]
    } else {
        out
    }
}

/// Per-frame liquid temporal smoother driving `g_blend.{y,w}` and `g_spill`.
#[derive(Clone, Copy, Debug)]
pub struct FusionSmoother {
    pub avg_luma: f32,
    pub bottom_luma: f32,
    pub spill_rgb: [f32; 3],
    pub spill_strength: f32,
}

impl Default for FusionSmoother {
    fn default() -> Self {
        Self::new(0.35, 0.35)
    }
}

impl FusionSmoother {
    pub fn new(avg_luma: f32, bottom_luma: f32) -> Self {
        Self {
            avg_luma,
            bottom_luma,
            spill_rgb: [0.0; 3],
            spill_strength: 0.0,
        }
    }

    /// Advances temporal smoothing for one render frame.
    ///
    /// Uses 420ms / 240ms luma damping and 650ms / 520ms liquid Ambilight
    /// damping so fast-strobing motion covers turn into smooth breathing light
    /// waves without pumping the bottom control mist.
    #[allow(clippy::too_many_arguments)]
    pub fn step(
        &mut self,
        dt_ms: f64,
        is_motion: bool,
        is_paused: bool,
        target_avg_luma: f32,
        target_bottom_luma: f32,
        target_spill_rgb: [f32; 3],
        target_spill_strength: f32,
    ) {
        let luma_tau = if is_motion { 420.0 } else { 240.0 };
        let luma_ease = (1.0 - (-dt_ms / luma_tau).exp()).clamp(0.01, 0.35) as f32;
        self.avg_luma += (target_avg_luma - self.avg_luma) * luma_ease;
        self.bottom_luma += (target_bottom_luma - self.bottom_luma) * luma_ease;

        if !is_paused || !is_motion {
            let spill_rgb_ease = (1.0 - (-dt_ms / 650.0).exp()).clamp(0.008, 0.25) as f32;
            let spill_str_ease = (1.0 - (-dt_ms / 520.0).exp()).clamp(0.008, 0.25) as f32;
            for c in 0..3 {
                self.spill_rgb[c] +=
                    (target_spill_rgb[c] - self.spill_rgb[c]) * spill_rgb_ease;
            }
            self.spill_strength +=
                (target_spill_strength - self.spill_strength) * spill_str_ease;
        }
    }
}

/// Dual-layer motion cover colour synchronizer:
/// 1. Live lightweight 64x64 sampling (~120ms) updates right-edge Ambilight
///    spill colour and anti-flicker bottom-control brightness at zero scene
///    rebuild cost.
/// 2. The 4-lobe background palette anchors on the first non-black frame,
///    settles ONCE after ~4.8s onto the multi-frame loop average so fast-cut
///    videos stay cohesive instead of disco-swapping, and only crossfades
///    again on sustained multi-second scene shifts.
#[derive(Default)]
pub struct VideoColorSync {
    synced_for_motion: bool,
    mood_settled: bool,
    started_ms: f64,
    last_sample_ms: f64,
    last_bg_update_ms: f64,
    first_frame_attempts: u32,
    mood_samples: u32,
    mood_accum: Vec<f32>,
    ema_pixels: Vec<f32>,
    last_bg_pixels: Option<Vec<u8>>,
    avg_luma: f32,
    bottom_luma: f32,
    spill_rgb: [f32; 3],
    spill_strength: f32,
    right_luma_srgb: f32,
    right_ambient_rgb: [f32; 3],
    top_right_luma_srgb: f32,
    bottom_left_luma_srgb: f32,
    bottom_left_contrast: f32,
    bottom_center_luma_srgb: f32,
    bottom_center_contrast: f32,
}

impl VideoColorSync {
    pub fn reset(&mut self) {
        self.synced_for_motion = false;
        self.mood_settled = false;
        self.started_ms = 0.0;
        self.last_sample_ms = 0.0;
        self.last_bg_update_ms = 0.0;
        self.first_frame_attempts = 0;
        self.mood_samples = 0;
        self.mood_accum.clear();
        self.ema_pixels.clear();
        self.last_bg_pixels = None;
        self.avg_luma = 0.35;
        self.bottom_luma = 0.35;
        self.spill_rgb = [0.0; 3];
        self.spill_strength = 0.0;
        self.right_luma_srgb = 0.25;
        self.right_ambient_rgb = [0.25, 0.25, 0.25];
        self.top_right_luma_srgb = 0.25;
        self.bottom_left_luma_srgb = 0.25;
        self.bottom_left_contrast = 0.0;
        self.bottom_center_luma_srgb = 0.25;
        self.bottom_center_contrast = 0.0;
    }

    pub fn is_synced(&self) -> bool {
        self.synced_for_motion
    }

    pub fn should_sample(&self, t_ms: f64, is_paused: bool) -> bool {
        !self.synced_for_motion
            || (!is_paused && (t_ms - self.last_sample_ms) >= VIDEO_LIVE_SAMPLE_MS)
    }

    pub fn avg_luma(&self) -> f32 {
        self.avg_luma
    }

    pub fn bottom_luma(&self) -> f32 {
        self.bottom_luma
    }

    pub fn spill_rgb(&self) -> [f32; 3] {
        self.spill_rgb
    }

    pub fn spill_strength(&self) -> f32 {
        self.spill_strength
    }

    /// Lightweight macro stage metrics derived from the live 64×64 video sample
    /// solely for smooth UI chrome & lyric-halo polarity (never drives GPU seams).
    pub fn motion_stage_metrics(&self) -> ExtensionMetrics {
        ExtensionMetrics {
            edge_inset_x: 0.015,
            right_luma_srgb: self.right_luma_srgb,
            right_ambient_rgb: self.right_ambient_rgb,
            right_ink_rgb: [0.08, 0.085, 0.10],
            top_right_luma_srgb: self.top_right_luma_srgb,
            bottom_left_luma_srgb: self.bottom_left_luma_srgb,
            bottom_left_contrast: self.bottom_left_contrast,
            bottom_center_luma_srgb: self.bottom_center_luma_srgb,
            bottom_center_contrast: self.bottom_center_contrast,
            grain_strength: 0.0,
            drift_allowance: 0.0,
            white_paper_conf: 0.0,
            morandi_rgb: [0.43, 0.44, 0.47],
            uniform_seam_fw: 0.115,
        }
    }

    /// Ingests one 64x64 RGBA8 video sample. Returns `Some(RgbaImage)` only when
    /// the caller should feed a new palette anchor to `BackgroundRenderer::set_artwork`.
    pub fn ingest_frame(
        &mut self,
        t_ms: f64,
        frame: &RgbaImage,
        avg_luma: f32,
        bottom_luma: f32,
    ) -> Option<RgbaImage> {
        self.last_sample_ms = t_ms;
        let (spill_rgb, spill_strength) =
            extract_right_edge_spill(&frame.pixels, frame.width, frame.height, avg_luma);
        self.spill_rgb = spill_rgb;
        self.spill_strength = spill_strength;
        let (r_luma, r_rgb, tr_luma, bl_luma, bl_con, bc_luma, bc_con) =
            sample_motion_stage_stats(&frame.pixels, frame.width, frame.height);

        if !self.synced_for_motion {
            self.avg_luma = avg_luma;
            self.bottom_luma = bottom_luma;
            self.right_luma_srgb = r_luma;
            self.right_ambient_rgb = r_rgb;
            self.top_right_luma_srgb = tr_luma;
            self.bottom_left_luma_srgb = bl_luma;
            self.bottom_left_contrast = bl_con;
            self.bottom_center_luma_srgb = bc_luma;
            self.bottom_center_contrast = bc_con;
            self.first_frame_attempts += 1;
            if avg_luma < 0.045 && self.first_frame_attempts < 4 {
                return None;
            }
            self.synced_for_motion = true;
            self.started_ms = t_ms;
            self.last_bg_update_ms = t_ms;
            self.mood_samples = 1;
            self.mood_accum = rgb_bytes_to_f32(&frame.pixels);
            self.ema_pixels = self.mood_accum.clone();
            self.last_bg_pixels = Some(frame.pixels.clone());
            return Some(frame.clone());
        }

        self.avg_luma += (avg_luma - self.avg_luma) * 0.14;
        self.bottom_luma += (bottom_luma - self.bottom_luma) * 0.10;
        let m_ease = 0.16f32;
        self.right_luma_srgb += (r_luma - self.right_luma_srgb) * m_ease;
        for c in 0..3 {
            self.right_ambient_rgb[c] += (r_rgb[c] - self.right_ambient_rgb[c]) * m_ease;
        }
        self.top_right_luma_srgb += (tr_luma - self.top_right_luma_srgb) * m_ease;
        self.bottom_left_luma_srgb += (bl_luma - self.bottom_left_luma_srgb) * m_ease;
        self.bottom_left_contrast += (bl_con - self.bottom_left_contrast) * m_ease;
        self.bottom_center_luma_srgb += (bc_luma - self.bottom_center_luma_srgb) * m_ease;
        self.bottom_center_contrast += (bc_con - self.bottom_center_contrast) * m_ease;

        let rgb_len = (frame.pixels.len() / 4) * 3;
        if self.ema_pixels.len() != rgb_len {
            self.ema_pixels = rgb_bytes_to_f32(&frame.pixels);
        } else {
            let alpha = 0.055f32;
            for (i, px) in frame.pixels.chunks_exact(4).enumerate() {
                let base = i * 3;
                self.ema_pixels[base] += (px[0] as f32 - self.ema_pixels[base]) * alpha;
                self.ema_pixels[base + 1] += (px[1] as f32 - self.ema_pixels[base + 1]) * alpha;
                self.ema_pixels[base + 2] += (px[2] as f32 - self.ema_pixels[base + 2]) * alpha;
            }
        }

        if !self.mood_settled {
            if self.mood_accum.len() != rgb_len {
                self.mood_accum = rgb_bytes_to_f32(&frame.pixels);
                self.mood_samples = 1;
            } else {
                for (i, px) in frame.pixels.chunks_exact(4).enumerate() {
                    let base = i * 3;
                    self.mood_accum[base] += px[0] as f32;
                    self.mood_accum[base + 1] += px[1] as f32;
                    self.mood_accum[base + 2] += px[2] as f32;
                }
                self.mood_samples += 1;
            }
            if (t_ms - self.started_ms) >= VIDEO_MOOD_WINDOW_MS && self.mood_samples >= 12 {
                self.mood_settled = true;
                let inv = 1.0 / self.mood_samples as f32;
                let avg_f32: Vec<f32> = self.mood_accum.iter().map(|v| v * inv).collect();
                let mood_rgba = rgb_f32_to_rgba(&avg_f32);
                self.ema_pixels = avg_f32;
                let changed = self
                    .last_bg_pixels
                    .as_deref()
                    .is_none_or(|prev| mean_rgb_diff(prev, &mood_rgba) > 0.045);
                if changed {
                    self.last_bg_update_ms = t_ms;
                    self.last_bg_pixels = Some(mood_rgba.clone());
                    return Some(RgbaImage {
                        width: frame.width,
                        height: frame.height,
                        pixels: mood_rgba,
                    });
                }
            }
            return None;
        }

        if (t_ms - self.last_bg_update_ms) >= VIDEO_SUSTAINED_SHIFT_COOLDOWN_MS {
            let ema_rgba = rgb_f32_to_rgba(&self.ema_pixels);
            let changed = self
                .last_bg_pixels
                .as_deref()
                .is_none_or(|prev| mean_rgb_diff(prev, &ema_rgba) > 0.115);
            if changed {
                self.last_bg_update_ms = t_ms;
                self.last_bg_pixels = Some(ema_rgba.clone());
                return Some(RgbaImage {
                    width: frame.width,
                    height: frame.height,
                    pixels: ema_rgba,
                });
            }
        }
        None
    }
}

/// Computes `(whole_avg_luma, bottom_control_luma)` in `0..=1`.
pub fn analyze_cover_luma(pixels: &[u8], width: u32, height: u32) -> (f32, f32) {
    let w = width.max(1) as usize;
    let h = height.max(1) as usize;
    let total_px = w * h;
    if pixels.len() < total_px * 4 {
        return (0.35, 0.35);
    }

    let step_x = (w / 64).max(1);
    let step_y = (h / 64).max(1);
    let mut sum_all = 0.0f64;
    let mut cnt_all = 0usize;

    let y0 = (h * 70) / 100;
    let y1 = ((h * 96) / 100).max(y0 + 1).min(h);
    let x0 = (w * 10) / 100;
    let x1 = ((w * 84) / 100).max(x0 + 1).min(w);

    let mut sum_bot = 0.0f64;
    let mut cnt_bot = 0usize;
    let mut hist = [0u32; 32];

    let mut y = 0;
    while y < h {
        let in_y = y >= y0 && y < y1;
        let row = y * w;
        let mut x = 0;
        while x < w {
            let off = (row + x) * 4;
            let r = pixels[off] as f64 / 255.0;
            let g = pixels[off + 1] as f64 / 255.0;
            let b = pixels[off + 2] as f64 / 255.0;
            let luma = (0.2126 * r + 0.7152 * g + 0.0722 * b).clamp(0.0, 1.0);
            sum_all += luma;
            cnt_all += 1;

            if in_y && x >= x0 && x < x1 {
                sum_bot += luma;
                cnt_bot += 1;
                let bin = ((luma * 31.999) as usize).min(31);
                hist[bin] += 1;
            }
            x += step_x;
        }
        y += step_y;
    }

    let avg_luma = if cnt_all > 0 {
        (sum_all / cnt_all as f64) as f32
    } else {
        0.35
    };

    let bottom_luma = if cnt_bot > 0 {
        let mean_bot = (sum_bot / cnt_bot as f64) as f32;
        let target_rank = ((cnt_bot as f64) * 0.80).ceil() as u32;
        let mut acc = 0u32;
        let mut p80 = mean_bot;
        for (bin, &c) in hist.iter().enumerate() {
            acc += c;
            if acc >= target_rank {
                p80 = (bin as f32 + 0.5) / 32.0;
                break;
            }
        }
        (0.50 * mean_bot + 0.50 * p80).clamp(0.0, 1.0)
    } else {
        avg_luma
    };

    (avg_luma, bottom_luma)
}

/// Extracts the live Ambilight right-edge spill colour `(linear_rgb, strength)`
/// from a motion cover frame (`x ∈ [0.52, 0.96]`, `y ∈ [0.10, 0.90]`).
pub fn extract_right_edge_spill(
    pixels: &[u8],
    width: u32,
    height: u32,
    whole_avg_luma: f32,
) -> ([f32; 3], f32) {
    let w = width.max(1) as usize;
    let h = height.max(1) as usize;
    if pixels.len() < w * h * 4 {
        return ([0.0; 3], 0.0);
    }

    let x0 = (w * 52) / 100;
    let x1 = ((w * 96) / 100).max(x0 + 1).min(w);
    let y0 = (h * 10) / 100;
    let y1 = ((h * 90) / 100).max(y0 + 1).min(h);

    let mut sum_r = 0.0f64;
    let mut sum_g = 0.0f64;
    let mut sum_b = 0.0f64;
    let mut sum_chroma = 0.0f64;
    let mut sum_w = 0.0f64;

    for y in y0..y1 {
        let row = y * w;
        for x in x0..x1 {
            let off = (row + x) * 4;
            let r = pixels[off] as f32 / 255.0;
            let g = pixels[off + 1] as f32 / 255.0;
            let b = pixels[off + 2] as f32 / 255.0;
            let max_c = r.max(g).max(b);
            let min_c = r.min(g).min(b);
            let chroma = max_c - min_c;
            let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;

            let weight =
                ((0.12 + 1.80 * chroma * chroma) * smoothstep_f32(0.03, 0.20, luma)) as f64;
            if weight <= 1e-6 {
                continue;
            }
            sum_r += (r.powf(2.2) as f64) * weight;
            sum_g += (g.powf(2.2) as f64) * weight;
            sum_b += (b.powf(2.2) as f64) * weight;
            sum_chroma += (chroma as f64) * weight;
            sum_w += weight;
        }
    }

    if sum_w <= 1e-6 {
        return ([0.0; 3], 0.0);
    }

    let mut sr = (sum_r / sum_w) as f32;
    let mut sg = (sum_g / sum_w) as f32;
    let mut sb = (sum_b / sum_w) as f32;
    let avg_chroma = (sum_chroma / sum_w) as f32;
    let spill_luma = 0.2126 * sr + 0.7152 * sg + 0.0722 * sb;
    if spill_luma > 0.42 {
        let s = 0.42 / spill_luma;
        sr *= s;
        sg *= s;
        sb *= s;
    }

    let chroma_gate = smoothstep_f32(0.06, 0.28, avg_chroma);
    let paper_gate = 1.0 - 0.85 * smoothstep_f32(0.55, 0.75, whole_avg_luma);
    let luma_gate = smoothstep_f32(0.015, 0.12, spill_luma);
    let strength = (chroma_gate * paper_gate * luma_gate).clamp(0.0, 1.0);
    ([sr, sg, sb], strength)
}

fn sample_motion_stage_stats(
    pixels: &[u8],
    width: u32,
    height: u32,
) -> (f32, [f32; 3], f32, f32, f32, f32, f32) {
    let w = width.max(1) as usize;
    let h = height.max(1) as usize;
    if pixels.len() < w * h * 4 {
        return (0.25, [0.25; 3], 0.25, 0.25, 0.0, 0.25, 0.0);
    }
    let region = |x0_f: f32, x1_f: f32, y0_f: f32, y1_f: f32| -> (f32, [f32; 3], f32) {
        let x0 = ((x0_f * w as f32).floor() as usize).min(w - 1);
        let x1 = ((x1_f * w as f32).ceil() as usize).max(x0 + 1).min(w);
        let y0 = ((y0_f * h as f32).floor() as usize).min(h - 1);
        let y1 = ((y1_f * h as f32).ceil() as usize).max(y0 + 1).min(h);
        let mut sum_l = 0.0f32;
        let mut sum_sq = 0.0f32;
        let mut sum_rgb = [0.0f32; 3];
        let mut cnt = 0.0f32;
        for y in y0..y1 {
            let row = y * w;
            for x in x0..x1 {
                let off = (row + x) * 4;
                let r = pixels[off] as f32 / 255.0;
                let g = pixels[off + 1] as f32 / 255.0;
                let b = pixels[off + 2] as f32 / 255.0;
                let l = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                sum_l += l;
                sum_sq += l * l;
                sum_rgb[0] += r;
                sum_rgb[1] += g;
                sum_rgb[2] += b;
                cnt += 1.0;
            }
        }
        let inv = 1.0 / cnt.max(1.0);
        let mean_l = (sum_l * inv).clamp(0.0, 1.0);
        let std_l = (sum_sq * inv - mean_l * mean_l).max(0.0).sqrt();
        (
            mean_l,
            [
                (sum_rgb[0] * inv).clamp(0.0, 1.0),
                (sum_rgb[1] * inv).clamp(0.0, 1.0),
                (sum_rgb[2] * inv).clamp(0.0, 1.0),
            ],
            (std_l * 2.2).clamp(0.0, 1.0),
        )
    };
    let (r_luma, r_rgb, _) = region(0.84, 0.98, 0.14, 0.86);
    let (tr_luma, _, _) = region(0.82, 0.98, 0.02, 0.18);
    let (bl_luma, _, bl_con) = region(0.05, 0.42, 0.82, 0.96);
    let (bc_luma, _, bc_con) = region(0.25, 0.75, 0.82, 0.96);
    (r_luma, r_rgb, tr_luma, bl_luma, bl_con, bc_luma, bc_con)
}

fn smoothstep_f32(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0).max(1e-5)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn rgb_bytes_to_f32(rgba: &[u8]) -> Vec<f32> {
    let mut out = Vec::with_capacity((rgba.len() / 4) * 3);
    for px in rgba.chunks_exact(4) {
        out.push(px[0] as f32);
        out.push(px[1] as f32);
        out.push(px[2] as f32);
    }
    out
}

fn rgb_f32_to_rgba(rgb: &[f32]) -> Vec<u8> {
    let mut out = Vec::with_capacity((rgb.len() / 3) * 4);
    for px in rgb.chunks_exact(3) {
        out.push(px[0].round().clamp(0.0, 255.0) as u8);
        out.push(px[1].round().clamp(0.0, 255.0) as u8);
        out.push(px[2].round().clamp(0.0, 255.0) as u8);
        out.push(255);
    }
    out
}

fn mean_rgb_diff(a: &[u8], b: &[u8]) -> f32 {
    let n = a.len().min(b.len()) / 4;
    if n == 0 {
        return 0.0;
    }
    let mut sum = 0.0f64;
    for i in 0..n {
        let off = i * 4;
        let dr = (a[off] as i32 - b[off] as i32).abs() as f64;
        let dg = (a[off + 1] as i32 - b[off + 1] as i32).abs() as f64;
        let db = (a[off + 2] as i32 - b[off + 2] as i32).abs() as f64;
        sum += (dr + dg + db) / (3.0 * 255.0);
    }
    (sum / n as f64) as f32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn poster_blend_params_is_16_byte_aligned() {
        assert_eq!(std::mem::size_of::<PosterBlendParams>(), 144);
        assert_eq!(std::mem::size_of::<PosterBlendParams>() % 16, 0);
    }

    #[test]
    fn stage_polarity_hysteresis_and_bright_ambient_shadow_halo() {
        let mut sm = StagePolaritySmoother::default();
        let make_m = |luma: f32, amb: [f32; 3]| ExtensionMetrics {
            right_luma_srgb: luma,
            right_ambient_rgb: amb,
            right_ink_rgb: [0.10, 0.10, 0.12],
            top_right_luma_srgb: luma,
            bottom_left_luma_srgb: luma,
            bottom_left_contrast: 0.04,
            bottom_center_luma_srgb: luma,
            bottom_center_contrast: 0.04,
            ..ExtensionMetrics::default()
        };
        // Brat neon green (L ≈ 0.69) and bright sky (L ≈ 0.65) MUST keep pure white lyrics
        // while enabling soft harmonized ambient shadow halo + bright boost!
        let brat = make_m(0.69, [0.54, 0.81, 0.0]);
        for _ in 0..60 {
            sm.step(50.0, false, 1.0, 0.0, Some(&brat));
        }
        let p_brat = sm.current().quantized();
        assert_eq!(p_brat.lyrics_light_t, 0.0);
        assert_eq!(p_brat.lyrics_ink_rgb, [1.0, 1.0, 1.0]);
        assert!(p_brat.lyrics_bright_boost > 0.90, "brat boost missed: {p_brat:?}");
        assert!(p_brat.lyrics_shadow_rgba[3] > 0.35, "brat shadow halo missed: {p_brat:?}");
        assert!(
            p_brat.lyrics_shadow_rgba[1] > p_brat.lyrics_shadow_rgba[2],
            "brat shadow not harmonized toward green: {:?}",
            p_brat.lyrics_shadow_rgba
        );
        assert_eq!(p_brat.top_right_light_t, 1.0, "top-right chrome icons should flip on brat");

        // Oscillating inside [0.78, 0.86] hysteresis band must never flip lyrics to dark ink.
        for i in 0..40 {
            let l = if i % 2 == 0 { 0.78 } else { 0.85 };
            let p = sm.step(50.0, false, 1.0, 0.0, Some(&make_m(l, [l, l, l])));
            assert!(p.lyrics_light_t < 0.01, "false flip inside hysteresis: {p:?}");
        }
        // Extreme white fallback (> 0.86) flips smoothly to dark ink and clears white halo.
        let bright = make_m(0.92, [0.92, 0.92, 0.92]);
        for _ in 0..60 {
            sm.step(50.0, false, 1.0, 0.0, Some(&bright));
        }
        let p_bright = sm.current().quantized();
        assert_eq!(p_bright.lyrics_light_t, 1.0);
        assert!(p_bright.lyrics_shadow_rgba[3] < 0.02);
        let ink_luma = 0.2126 * p_bright.lyrics_ink_rgb[0]
            + 0.7152 * p_bright.lyrics_ink_rgb[1]
            + 0.0722 * p_bright.lyrics_ink_rgb[2];
        assert!(ink_luma <= 0.14, "dark ink too bright: {ink_luma}");

        // Switching to Classic / Fusion (`extended_gate = 0.0`) relaxes back to pure white, zero shadow.
        for _ in 0..60 {
            sm.step(50.0, false, 0.0, 0.0, Some(&bright));
        }
        let p_off = sm.current().quantized();
        assert_eq!(p_off.lyrics_light_t, 0.0);
        assert_eq!(p_off.lyrics_ink_rgb, [1.0, 1.0, 1.0]);
        assert_eq!(p_off.lyrics_shadow_rgba[3], 0.0);
    }

    #[test]
    fn stage_polarity_quantized_settles_to_exact_steady_state() {
        let mut sm = StagePolaritySmoother::default();
        let bright = ExtensionMetrics {
            right_luma_srgb: 0.92,
            right_ink_rgb: [0.11, 0.10, 0.12],
            top_right_luma_srgb: 0.90,
            bottom_left_luma_srgb: 0.90,
            ..ExtensionMetrics::default()
        };
        sm.step(16.0, false, 1.0, 0.0, Some(&bright));
        assert!(sm.is_animating(), "should be animating right after polarity change");
        for _ in 0..160 {
            sm.step(16.0, false, 1.0, 0.0, Some(&bright));
        }
        assert!(!sm.is_animating(), "failed to settle to steady state: {:?}", sm.current());
        assert_eq!(sm.current().quantized().lyrics_light_t, 1.0);
    }

    #[test]
    fn stage_polarity_bottom_scrim_and_center_mode_routing() {
        let mut sm = StagePolaritySmoother::default();
        let clean_white = ExtensionMetrics {
            bottom_left_luma_srgb: 0.94,
            bottom_left_contrast: 0.04,
            bottom_center_luma_srgb: 0.12,
            bottom_center_contrast: 0.34,
            ..ExtensionMetrics::default()
        };
        sm.snap(1.0, 0.0, Some(&clean_white));
        let p_side = sm.current();
        assert_eq!(p_side.bottom_light_t, 1.0);
        assert_eq!(p_side.bottom_scrim_need, 0.0);

        sm.snap(1.0, 1.0, Some(&clean_white));
        let p_center = sm.current();
        assert_eq!(p_center.bottom_light_t, 0.0);
        assert!(p_center.bottom_scrim_need > 0.70, "busy bottom_center should request scrim: {}", p_center.bottom_scrim_need);
    }

    #[cfg(target_os = "windows")]
    #[allow(unsafe_code)]
    #[test]
    fn fusion_shader_compiles() {
        use std::ffi::c_void;
        use windows::Win32::Graphics::Direct3D::Fxc::{D3DCompile, D3DCOMPILE_OPTIMIZATION_LEVEL3};
        use windows::core::PCSTR;

        for (entry, target) in [
            (c"vs_main", c"vs_4_1"),
            (c"ps_poster_blend", c"ps_4_1"),
            (c"ps_copy", c"ps_4_1"),
            (c"ps_ext_prep", c"ps_4_1"),
            (c"ps_v_glass_prep", c"ps_4_1"),
            (c"ps_ext_blur_h", c"ps_4_1"),
            (c"ps_ext_blur_v", c"ps_4_1"),
            (c"ps_ext_amb_prep", c"ps_4_1"),
            (c"ps_ext_field_gpu", c"ps_4_1"),
            (c"ps_ext_temporal", c"ps_4_1"),
            (c"ps_ext_left_edge", c"ps_4_1"),
        ] {
            let mut blob = None;
            let mut err = None;
            let hr = unsafe {
                D3DCompile(
                    FUSION_SHADER_SOURCE.as_ptr() as *const c_void,
                    FUSION_SHADER_SOURCE.len(),
                    PCSTR::null(),
                    None,
                    None,
                    PCSTR(entry.as_ptr() as *const u8),
                    PCSTR(target.as_ptr() as *const u8),
                    D3DCOMPILE_OPTIMIZATION_LEVEL3,
                    0,
                    &mut blob,
                    Some(&mut err),
                )
            };
            assert!(
                hr.is_ok() && blob.is_some(),
                "fusion.hlsl {:?} failed to compile",
                entry
            );
        }
    }

    #[test]
    fn tpdf_ign_and_soft_knee_are_band_free_and_c1_smooth() {
        let tpdf_ign = |x: f64, y: f64| -> f64 {
            let ign = (52.9829189 * (x * 0.06711056 + y * 0.00583715).fract()).fract();
            let o = ign * 2.0 - 1.0;
            o.signum() * (1.0 - (1.0 - o.abs()).max(0.0).sqrt())
        };
        let mut min_var = f64::MAX;
        let mut max_var = 0.0f64;
        for step in 0..10 {
            let base = 70.0 + step as f64 * 0.1;
            let (mut sum, mut sum_sq, mut n) = (0.0, 0.0, 0.0);
            for y in 0..64 {
                for x in 0..64 {
                    let q = (base + tpdf_ign(x as f64 + 0.5, y as f64 + 0.5)).round();
                    let err = q - base;
                    sum += err;
                    sum_sq += err * err;
                    n += 1.0;
                }
            }
            let mean = sum / n;
            let var = sum_sq / n - mean * mean;
            assert!(mean.abs() < 0.03, "step {step} mean bias {mean}");
            min_var = min_var.min(var);
            max_var = max_var.max(var);
        }
        assert!(max_var / min_var < 1.15, "variance ratio {}", max_var / min_var);

        let soft = |x: f64, knee: f64, slope: f64| -> f64 {
            let w = (knee * 0.35).max(1e-4);
            let d = x - (knee - w);
            if d <= 0.0 {
                return x;
            }
            let t = (d / (2.0 * w)).min(1.0);
            if d < 2.0 * w {
                x - (1.0 - slope) * w * t * t
            } else {
                knee + (x - knee) * slope
            }
        };
        let (k, s, eps) = (0.16, 0.28, 1e-6);
        let a = k * 0.65;
        let b = k * 1.35;
        assert!(((soft(a + eps, k, s) - soft(a - eps, k, s)) / (2.0 * eps) - 1.0).abs() < 1e-4);
        assert!(((soft(b + eps, k, s) - soft(b - eps, k, s)) / (2.0 * eps) - s).abs() < 1e-4);
    }

    #[test]
    fn analyze_cover_luma_separates_top_and_bottom_control_brightness() {
        let w = 64u32;
        let h = 64u32;
        let mut top_white = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            let v = if y < 32 { 245u8 } else { 20u8 };
            for x in 0..w {
                let off = ((y * w + x) * 4) as usize;
                top_white[off] = v;
                top_white[off + 1] = v;
                top_white[off + 2] = v;
                top_white[off + 3] = 255;
            }
        }
        let (avg1, bot1) = analyze_cover_luma(&top_white, w, h);
        assert!(avg1 > 0.45 && avg1 < 0.60, "avg1={avg1}");
        assert!(bot1 < 0.15, "dark bottom should not trigger fog: bot1={bot1}");

        let mut bot_white = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            let v = if y < 32 { 20u8 } else { 245u8 };
            for x in 0..w {
                let off = ((y * w + x) * 4) as usize;
                bot_white[off] = v;
                bot_white[off + 1] = v;
                bot_white[off + 2] = v;
                bot_white[off + 3] = 255;
            }
        }
        let (_avg2, bot2) = analyze_cover_luma(&bot_white, w, h);
        assert!(bot2 > 0.85, "bright bottom should trigger fog: bot2={bot2}");
    }

    #[test]
    fn extract_right_edge_spill_tracks_vivid_neon_and_stays_quiet_on_white_paper() {
        let make_solid = |r: u8, g: u8, b: u8| -> Vec<u8> {
            let mut buf = vec![0u8; 64 * 64 * 4];
            for px in buf.chunks_exact_mut(4) {
                px[0] = r;
                px[1] = g;
                px[2] = b;
                px[3] = 255;
            }
            buf
        };
        let red = make_solid(230, 30, 45);
        let (rgb_r, str_r) = extract_right_edge_spill(&red, 64, 64, 0.25);
        assert!(str_r > 0.75, "vivid neon red should emit strong spill: {str_r}");
        assert!(rgb_r[0] > rgb_r[1] * 4.0 && rgb_r[0] > rgb_r[2] * 4.0);

        let paper = make_solid(238, 236, 232);
        let (_rgb_p, str_p) = extract_right_edge_spill(&paper, 64, 64, 0.92);
        assert!(str_p < 0.05, "white paper should not wash right Morandi bg: {str_p}");
    }

    #[test]
    fn video_color_sync_holds_steady_under_fast_strobe() {
        let make_frame = |r: u8, g: u8, b: u8| -> (RgbaImage, f32, f32) {
            let mut pixels = vec![0u8; 16 * 16 * 4];
            for px in pixels.chunks_exact_mut(4) {
                px[0] = r;
                px[1] = g;
                px[2] = b;
                px[3] = 255;
            }
            let (avg, bot) = analyze_cover_luma(&pixels, 16, 16);
            (
                RgbaImage {
                    width: 16,
                    height: 16,
                    pixels,
                },
                avg,
                bot,
            )
        };
        let frames = [
            make_frame(220, 20, 30),
            make_frame(230, 170, 20),
            make_frame(20, 20, 28),
        ];
        let mut sync = VideoColorSync::default();
        let mut bg_swaps = 0usize;
        for step in 0..165 {
            let t_ms = step as f64 * VIDEO_LIVE_SAMPLE_MS;
            let (ref img, avg, bot) = frames[(step / 3) % frames.len()];
            if sync.ingest_frame(t_ms, img, avg, bot).is_some() {
                bg_swaps += 1;
            }
        }
        assert!(
            bg_swaps <= 2,
            "fast strobe should settle once instead of disco-swapping: bg_swaps={bg_swaps}"
        );
    }
}
