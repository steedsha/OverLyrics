//! Bridge between OverLyrics's `PlayerView` and the `amll-lyrics-*` D3D11 lyric engine.
//!
//! Keeps `oly-gpui-app`'s classic GPUI renderer completely intact while allowing
//! users to opt into the DirectWrite + D2D1 + Dual Kawase D3D11 engine on the
//! main window (Window / Lyrics / Wallpaper modes).

use amll_lyrics_core::{
    AmllLine as CoreLine, AmllWord as CoreWord, FontCrispness, FrameInput, LineAlign, LyricFrame,
    LyricStage, LyricStyle, MotionConfig, SpringFeel as CoreSpringFeel,
};
use amll_lyrics_d3d11::{LyricSurfaceRenderer, OutputAlphaMode};
use gpui::{CustomSurfaceHandle, Window};

use super::model::{Box4, Display, Metrics, Row, SpringFeel};
use super::scene::PlayerScene;
use crate::ui::controls::Mode;

/// Output of one AMLL lyric frame ready for `PlayerView` painting & hit-testing.
pub(crate) struct AmllPaintOutput {
    pub surface: CustomSurfaceHandle,
    pub rect: Box4,
    pub row_hits: Vec<(usize, Box4)>,
    pub is_animating: bool,
    pub scroll_classic: (f64, f64, f64),
}

pub(crate) struct AmllLyricsBridge {
    stage: LyricStage,
    frame_buf: LyricFrame,
    renderer: Option<LyricSurfaceRenderer>,
    surface: Option<CustomSurfaceHandle>,
    surface_size: (u32, u32),
    last_doc_rev: Option<u64>,
    last_rows_rev: Option<u64>,
    last_hovered_row: Option<usize>,
    cached_has_duet: bool,
    dirty: bool,
    init_failed: bool,
}

impl Default for AmllLyricsBridge {
    fn default() -> Self {
        Self::new()
    }
}

impl AmllLyricsBridge {
    pub fn new() -> Self {
        Self {
            stage: LyricStage::new(LyricStyle::default(), MotionConfig::default()),
            frame_buf: LyricFrame::default(),
            renderer: None,
            surface: None,
            surface_size: (0, 0),
            last_doc_rev: None,
            last_rows_rev: None,
            last_hovered_row: None,
            cached_has_duet: false,
            dirty: true,
            init_failed: false,
        }
    }

    pub fn is_available(&self) -> bool {
        !self.init_failed
    }

    pub fn is_browsing(&self) -> bool {
        self.stage.is_browsing()
    }

    pub fn row_start_ms(&self, idx: usize) -> Option<f64> {
        self.stage.lines().get(idx).map(|l| l.start_time)
    }

    pub fn prepare_smooth_seek(&mut self) {
        self.stage.prepare_smooth_seek();
        self.dirty = true;
    }

    pub fn note_pointer_activity(&mut self, wall_ms: f64) {
        self.stage.note_pointer_activity(wall_ms);
    }

    pub fn on_wheel(&mut self, delta_y: f64, pixel_mode: bool, wall_ms: f64) -> bool {
        self.dirty = true;
        self.stage.on_wheel(delta_y, pixel_mode, wall_ms)
    }

    /// Scrollbar tuple `(offset, min, max)` converted to OverLyrics's classic sign
    /// convention (where larger offset = earlier content) for `Chrome::build`.
    pub fn scroll_classic_metrics(&self) -> (f64, f64, f64) {
        amll_to_classic_scroll(self.stage.scroll_metrics())
    }

    pub fn scroll_to_classic(&mut self, classic_offset: f64) {
        self.stage.scroll_to(-classic_offset);
        self.dirty = true;
    }

    pub fn set_thumb_held(&mut self, held: bool, wall_ms: f64) {
        self.stage.set_thumb_held(held, wall_ms);
        self.dirty = true;
    }

    /// True when offscreen GPU render targets or atlas pages are currently allocated.
    pub fn has_gpu_resources(&self) -> bool {
        self.surface.is_some()
            || self.renderer.as_ref().is_some_and(|r| {
                r.present_texture_handle().is_some() || r.atlas_vram_bytes() > 0
            })
    }

    /// Destroys the GPUI surface handle and frees all offscreen D3D11 textures while
    /// retaining `LayoutCache` so switching back to lyrics avoids full-song re-shaping.
    /// Returns `true` if any GPU resources were actually released.
    pub fn release_gpu(&mut self, window: &mut Window) -> bool {
        let mut released = false;
        if let Some(old) = self.surface.take() {
            window.destroy_custom_surface(old);
            released = true;
        }
        self.surface_size = (0, 0);
        if let Some(renderer) = self.renderer.as_mut() {
            if renderer.present_texture_handle().is_some() || renderer.atlas_vram_bytes() > 0 {
                released = true;
            }
            renderer.release_targets();
        }
        self.dirty = true;
        released
    }

    /// Releases transient DoF blur & bloom scratch targets while keeping the
    /// rendered lyric surface visible on screen (zero flicker during long pause).
    pub fn release_idle_scratch(&mut self) -> bool {
        self.renderer
            .as_mut()
            .is_some_and(LyricSurfaceRenderer::release_idle_scratch)
    }

    /// Clears lyrics and layout cache (e.g. on track unload).
    pub fn clear(&mut self, window: &mut Window) {
        self.stage.clear();
        self.last_doc_rev = None;
        self.last_rows_rev = None;
        self.last_hovered_row = None;
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.clear_layout_cache();
        }
        self.release_gpu(window);
    }

    fn ensure_renderer(&mut self, scene: &PlayerScene) -> bool {
        if self.renderer.is_some() {
            return true;
        }
        if self.init_failed {
            return false;
        }
        let device = scene.device().clone();
        let context = scene.context().clone();
        match create_amll_renderer(device, context, "AMLL D3D11 lyric engine") {
            Some(renderer) => {
                self.renderer = Some(renderer);
                self.dirty = true;
                true
            }
            None => {
                self.init_failed = true;
                false
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub fn sync_and_render(
        &mut self,
        window: &mut Window,
        scene: &PlayerScene,
        rows: &[Row],
        credits: &str,
        doc_rev: u64,
        rows_rev: u64,
        m: &Metrics,
        display: &Display,
        mode: Mode,
        lyrics_fusion: bool,
        _immersion: bool,
        has_dda_window_glass: bool,
        wallpaper_mode: bool,
        chrome_visible: bool,
        compact_chrome_alpha: f32,
        scale_factor: f32,
        playhead_ms: f64,
        wall_ms: f64,
        dt_ms: f64,
        is_playing: bool,
        force_seek: bool,
        cursor: Option<(f32, f32)>,
        pointer_blocked: bool,
        is_resizing: bool,
    ) -> Option<AmllPaintOutput> {
        if rows.is_empty() {
            if !self.stage.is_empty() || self.surface.is_some() {
                self.clear(window);
            }
            return None;
        }
        if !self.ensure_renderer(scene) {
            return None;
        }

        // Compute symmetric horizontal bloom margin and snap the surface rect to
        // exact physical pixels so GPUI composites `present` 1:1 with zero
        // half-pixel bilinear softening.
        let dpr = scale_factor.clamp(0.5, 4.0);
        let snap_px = |v: f32| (v * dpr).round() / dpr;
        let pad_x = m.lyrics.x.min((m.win_w - m.lyrics.right()).max(0.0)).clamp(0.0, 48.0);
        let lyric_h = (m.lyrics.h
            - if mode == Mode::Lyrics && chrome_visible && !lyrics_fusion {
                164.0 * m.ui_scale
            } else {
                0.0
            })
        .max(1.0);
        let rx = snap_px((m.lyrics.x - pad_x).max(0.0));
        let ry = snap_px(m.lyrics.y);
        let phys_w = ((m.lyrics.w + pad_x * 2.0).min((m.win_w - rx).max(1.0)) * dpr)
            .round()
            .max(1.0) as u32;
        let phys_h = (lyric_h * dpr).round().max(1.0) as u32;
        let rect = Box4::new(rx, ry, phys_w as f32 / dpr, phys_h as f32 / dpr);

        let _ = has_dda_window_glass;
        if self.last_doc_rev != Some(doc_rev) || self.last_rows_rev != Some(rows_rev) {
            self.cached_has_duet = rows.iter().any(|r| r.is_duet);
        }
        let has_duet = self.cached_has_duet;
        let bottom_fade_inset_px = if mode == Mode::Lyrics && lyrics_fusion && chrome_visible {
            let t = crate::player::transition::quintic(compact_chrome_alpha.clamp(0.0, 1.0));
            (m.lyrics.bottom() - (m.progress.y - 10.0 * m.ui_scale)).max(0.0) * t
        } else {
            0.0
        };
        let (mut new_style, new_motion) = build_style_and_motion(
            display,
            m,
            mode,
            lyrics_fusion,
            has_duet,
            pad_x,
            wallpaper_mode,
            scene.stage_polarity(),
        );
        new_style.bottom_fade_inset_px = bottom_fade_inset_px;
        // Apply style/motion BEFORE `load_lines` so newly loaded songs immediately
        // classify long-syllable emphasis and springs with the active Display settings.
        let style_changed = self.stage.style != new_style || self.stage.motion != new_motion;
        if style_changed {
            self.stage.style = new_style;
            self.stage.motion = new_motion;
        }

        // Sync document / live AI translation updates.
        let mut content_changed = false;
        let mut snap_seek = force_seek;
        if self.last_doc_rev != Some(doc_rev) {
            let projected = project_rows(rows);
            self.stage.load_lines(projected);
            self.stage.set_credits(credits);
            if let Some(renderer) = self.renderer.as_mut() {
                renderer.clear_layout_cache();
            }
            self.last_doc_rev = Some(doc_rev);
            self.last_rows_rev = Some(rows_rev);
            self.last_hovered_row = None;
            content_changed = true;
            snap_seek = true;
        } else if self.last_rows_rev != Some(rows_rev) {
            // In-place update when async AI translations arrive, preserving row springs.
            if self.stage.row_count() == rows.len() {
                let mut i = 0usize;
                let changed = self.stage.update_line_texts(|line| {
                    if let Some(src) = rows.get(i) {
                        line.translated_lyric.clone_from(&src.translation);
                        line.roman_lyric.clone_from(&src.romanization);
                    }
                    i += 1;
                });
                content_changed |= changed;
            } else {
                let projected = project_rows(rows);
                self.stage.load_lines(projected);
                self.stage.set_credits(credits);
                if let Some(renderer) = self.renderer.as_mut() {
                    renderer.clear_layout_cache();
                }
                content_changed = true;
            }
            self.last_rows_rev = Some(rows_rev);
        }

        let renderer = self.renderer.as_mut()?;
        let prev_size = renderer.present_size();
        let prev_logical = renderer.logical_size();
        let prev_dpr = renderer.dpi_scale();
        let resize_res = if is_resizing {
            renderer.resize_scaled_bucketed(phys_w, phys_h, dpr)
        } else {
            renderer.resize_scaled(phys_w, phys_h, dpr)
        };
        if let Err(err) = resize_res {
            log::warn!("AMLL lyric resize ({phys_w}x{phys_h}): {err:#}");
            return None;
        }
        let backing_size = renderer.present_size();
        let (lw, lh) = renderer.logical_size();
        let resized = prev_size != backing_size
            || (prev_logical.0 - lw).abs() > 0.5
            || (prev_logical.1 - lh).abs() > 0.5
            || (prev_dpr - dpr).abs() > 1e-3;
        if self.surface.is_none() || self.surface_size != backing_size {
            if let Some(old) = self.surface.take() {
                window.destroy_custom_surface(old);
            }
            let texture = renderer.present_texture_handle()?;
            match window.register_gpu_surface(texture) {
                Ok(handle) => {
                    self.surface = Some(handle);
                    self.surface_size = backing_size;
                }
                Err(err) => {
                    log::warn!("AMLL lyric register_gpu_surface: {err:#}");
                    return None;
                }
            }
        }
        let paint_rect = Box4::new(
            rx,
            ry,
            backing_size.0 as f32 / dpr,
            backing_size.1 as f32 / dpr,
        );
        let heights = renderer
            .measure_row_heights_cached(self.stage.doc_rev(), self.stage.lines(), &self.stage.style, lw)
            .ok();
        self.stage.step_into(
            FrameInput {
                playhead_ms,
                wall_ms,
                dt_ms,
                is_playing,
                viewport_w: lw,
                viewport_h: lh,
                force_seek: snap_seek,
            },
            heights,
            &mut self.frame_buf,
        );

        let hovered_row = if wallpaper_mode || pointer_blocked {
            None
        } else {
            cursor
                .filter(|&(x, y)| rect.contains(x, y))
                .and_then(|(_, y)| LyricStage::hit_test_row_index(&self.frame_buf, y - rect.y))
        };
        self.frame_buf.hovered_row = hovered_row;

        let needs_gpu_render = self.dirty
            || resized
            || content_changed
            || style_changed
            || self.frame_buf.is_animating
            || hovered_row != self.last_hovered_row;
        if needs_gpu_render {
            if let Err(err) =
                renderer.render(&self.frame_buf, &self.stage.style, &self.stage.motion, [0.0; 4])
            {
                log::warn!("AMLL lyric render: {err:#}");
                return None;
            }
            self.dirty = false;
            self.last_hovered_row = hovered_row;
        }

        let row_hits: Vec<(usize, Box4)> = self
            .frame_buf
            .rows
            .iter()
            .filter(|r| r.alpha > 0.01 && r.height > 1.0 && r.y + r.height > 0.0 && r.y < rect.h)
            .map(|r| {
                let y0 = (rect.y + r.y).max(rect.y);
                let y1 = (rect.y + r.y + r.height).min(rect.bottom());
                (
                    r.index,
                    Box4::new(m.lyrics.x, y0, m.lyrics.w, (y1 - y0).max(0.0)),
                )
            })
            .filter(|(_, b)| b.h > 1.0)
            .collect();

        Some(AmllPaintOutput {
            surface: self.surface?,
            rect: paint_rect,
            row_hits,
            is_animating: self.frame_buf.is_animating,
            scroll_classic: amll_to_classic_scroll(self.stage.scroll_metrics()),
        })
    }
}

pub(crate) fn amll_to_classic_scroll((offset, min, max): (f64, f64, f64)) -> (f64, f64, f64) {
    (-offset, -max, -min)
}

pub(crate) fn project_rows(rows: &[Row]) -> Vec<CoreLine> {
    rows.iter()
        .map(|r| CoreLine {
            words: r
                .words
                .iter()
                .map(|(word, start_time, end_time)| CoreWord {
                    start_time: *start_time,
                    end_time: *end_time,
                    word: word.clone(),
                })
                .collect(),
            translated_lyric: r.translation.clone(),
            roman_lyric: r.romanization.clone(),
            start_time: r.start_ms,
            end_time: r.end_ms,
            is_bg: r.is_bg,
            is_duet: r.is_duet,
            src_index: r.group,
            word_timed: r.word_timed,
        })
        .collect()
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_style_and_motion(
    d: &Display,
    m: &Metrics,
    mode: Mode,
    lyrics_fusion: bool,
    has_duet: bool,
    padding_x: f32,
    wallpaper_mode: bool,
    polarity: oly_render::background::fusion::StagePolarity,
) -> (LyricStyle, MotionConfig) {
    let font_weight = d.weight.round().clamp(100.0, 900.0) as u32;
    // Match CJK stroke weight to the configured Latin weight so bundled `檎风黑体 CHS`
    // (Medium 500) no longer looks noticeably thinner next to Bold Pretendard glyphs.
    let cjk_font_weight = if d.trans_font_family == "檎风黑体 CHS" {
        font_weight.clamp(550, 700)
    } else {
        font_weight
    };
    let align = if !d.show_cover && !has_duet && mode == Mode::Window {
        LineAlign::Center
    } else if d.align_right {
        LineAlign::Right
    } else {
        LineAlign::Left
    };
    // Match classic `row_height` / `row_padding` vertical spacing proportions.
    let line_gap = (m.font
        * (2.0 * (0.4 + d.line_gap).max(0.0) + (0.2 + d.line_gap).max(0.0)))
    .clamp(8.0, 180.0);
    let trans_gap = (m.trans_font * (0.16 + d.inner_gap).max(0.0)).clamp(0.0, 64.0);
    let light_t = polarity.lyrics_light_t.clamp(0.0, 1.0);
    let bright_boost = light_t.max(polarity.lyrics_bright_boost.clamp(0.0, 1.0));
    let unlit_active_alpha = d.unplayed + (0.68 - d.unplayed).max(0.0) * bright_boost;
    let inactive_alpha = d.idle + (0.58 - d.idle).max(0.0) * bright_boost;
    let trans_inactive_alpha = d.trans_opacity + (0.54 - d.trans_opacity).max(0.0) * bright_boost;
    let style = LyricStyle {
        font_family: d.font_family.to_string(),
        trans_font_family: d.trans_font_family.to_string(),
        font_size: m.font,
        font_weight,
        cjk_font_weight,
        trans_font_size: m.trans_font,
        trans_font_weight: d.trans_weight.round().clamp(100.0, 900.0) as u32,
        letter_spacing_em: d.letter_spacing_em,
        font_crispness: FontCrispness::Balanced,
        align,
        text_rgb: polarity.lyrics_ink_rgb,
        text_shadow_rgba: polarity.lyrics_shadow_rgba,
        hover_bg_alpha: if wallpaper_mode { 0.0 } else { d.hover_bg_alpha },
        hover_radius_px: (m.font * d.line_radius).clamp(0.0, 48.0),
        duet_narrow_all: has_duet,
        balanced_wrap: d.balanced,
        line_height_em: d.line_height_em,
        line_gap,
        trans_gap,
        anchor_fraction: d.effective_anchor_fraction(),
        anchor_top_pad_px: if lyrics_fusion {
            super::model::row_padding(m, d, false).max(m.feather_px + 2.0 * m.ui_scale)
        } else {
            super::model::row_padding(m, d, false)
        },
        anchor_viewport_h: m.lyrics.h,
        duet_width_fraction: 0.85,
        padding_x,
        edge_feather_px: m.feather_px,
        bottom_fade_inset_px: 0.0,
        show_translation: d.show_translation,
        show_romanization: d.show_romanization,
        roman_font_scale: d.roman_font_scale,
        roman_alpha: d.phonetic_opacity,
        dot_scale: d.dot_scale,
        hide_passed_lines: d.hide_passed_lines,
        show_credits: true,
        credits_prefix: String::new(),
        active_alpha: d.bright,
        unlit_active_alpha,
        inactive_alpha,
        passed_alpha: inactive_alpha,
        trans_active_alpha: d.trans_current,
        trans_inactive_alpha,
        bg_scale: d.bg_scale,
        bg_trans_scale: d.bg_trans_scale,
        bg_opacity: d.bg_opacity,
    };
    let motion = MotionConfig {
        enable_spring: d.enable_spring,
        spring_feel: match d.spring_feel {
            SpringFeel::Soft => CoreSpringFeel::Soft,
            SpringFeel::Standard => CoreSpringFeel::Standard,
            SpringFeel::Lively => CoreSpringFeel::Lively,
        },
        enable_blur: d.blur_max,
        blur_max_px: (5.5 * (d.blur_strength / 150.0)).clamp(1.5, 14.0),
        word_fade_width: d.word_fade,
        long_syllable_ms: d.long_syllable,
        active_line_scale: 1.0,
        inactive_line_scale: if d.enable_scale { 0.97 } else { 1.0 },
        ..MotionConfig::default()
    };
    (style, motion)
}

/// Shared D3D11 + DirectWrite lyric renderer creation for main window and desktop lyrics.
pub(super) fn create_amll_renderer(
    device: windows::Win32::Graphics::Direct3D11::ID3D11Device,
    context: windows::Win32::Graphics::Direct3D11::ID3D11DeviceContext,
    label: &str,
) -> Option<LyricSurfaceRenderer> {
    let mapped_paths = super::fonts::mapped_font_paths();
    let created = if !mapped_paths.is_empty() {
        LyricSurfaceRenderer::from_device_with_font_files(device, context, mapped_paths)
    } else {
        let blobs = super::fonts::decompress_embedded_fonts();
        if blobs.is_empty() {
            LyricSurfaceRenderer::from_device(device, context)
        } else {
            LyricSurfaceRenderer::from_device_with_owned_fonts(device, context, blobs)
        }
    };
    match created {
        Ok(mut renderer) => {
            renderer.set_output_alpha_mode(OutputAlphaMode::Straight);
            log::info!("{label} initialized (mapped_fonts={})", mapped_paths.len());
            Some(renderer)
        }
        Err(err) => {
            log::warn!("{label} init failed ({err:#}); falling back to classic");
            None
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classic_scroll_conversion_maps_top_and_bottom_consistently() {
        // AMLL: min = -200 (top), max = 800 (bottom)
        let (off_top, min_c, max_c) = amll_to_classic_scroll((-200.0, -200.0, 800.0));
        assert_eq!((off_top, min_c, max_c), (200.0, -800.0, 200.0));
        // Classic Chrome::build normalizes `(off - min) / (max - min)`:
        // top => 1.0 (thumb at track top), bottom => 0.0 (thumb at track bottom).
        let span = max_c - min_c;
        assert!(((off_top - min_c) / span - 1.0).abs() < 1e-9);
        let (off_bot, _, _) = amll_to_classic_scroll((800.0, -200.0, 800.0));
        assert!(((off_bot - min_c) / span).abs() < 1e-9);
    }

    #[test]
    fn display_to_amll_maps_typography_theme_and_motion_fields() {
        let mut d = Display::default();
        d.align_right = true;
        d.blur_max = true;
        d.enable_scale = false;
        d.balanced = true;
        d.line_radius = 0.5;
        d.spring_feel = SpringFeel::Lively;
        let m = super::super::model::metrics(1272.0, 843.0, (1920.0, 1080.0), false, &d);

        let dark = oly_render::background::fusion::StagePolarity::default();
        let (style_main, motion) =
            build_style_and_motion(&d, &m, Mode::Window, false, false, 18.0, false, dark);
        assert_eq!(style_main.align, LineAlign::Right);
        assert_eq!(style_main.text_rgb, [1.0, 1.0, 1.0]);
        assert!(style_main.balanced_wrap);
        assert!((style_main.hover_radius_px - (m.font * 0.5).clamp(0.0, 48.0)).abs() < 1e-4);
        assert!(motion.enable_blur);
        assert_eq!(motion.active_line_scale, 1.0);
        assert_eq!(motion.inactive_line_scale, 1.0);
        assert_eq!(motion.spring_feel, CoreSpringFeel::Lively);
        assert!(style_main.credits_prefix.is_empty());

        // No-cover window mode auto-centers when not a duet (matches classic).
        d.show_cover = false;
        let (style_centered, _) =
            build_style_and_motion(&d, &m, Mode::Window, false, false, 18.0, false, dark);
        assert_eq!(style_centered.align, LineAlign::Center);
        let (style_duet, _) =
            build_style_and_motion(&d, &m, Mode::Window, false, true, 18.0, false, dark);
        assert_eq!(style_duet.align, LineAlign::Right);
        assert!(style_duet.duet_narrow_all);
        assert!((style_duet.duet_width_fraction - 0.85).abs() < 1e-6);

        let (style_wp, _) =
            build_style_and_motion(&d, &m, Mode::Window, false, false, 18.0, true, dark);
        assert_eq!(style_wp.text_rgb, [1.0, 1.0, 1.0]);
        assert_eq!(style_wp.hover_bg_alpha, 0.0);

        d.top_offset = 15.0;
        let mf = super::super::model::compact_lyrics_fusion_metrics(380.0, 650.0, &d);
        let (style_lf, _) =
            build_style_and_motion(&d, &mf, Mode::Lyrics, true, false, 20.0, false, dark);
        assert!((style_lf.anchor_fraction - 0.15).abs() < 1e-4);
        assert!(style_lf.anchor_top_pad_px >= mf.feather_px);
        d.top_offset = 0.0;
        let mf0 = super::super::model::compact_lyrics_fusion_metrics(380.0, 650.0, &d);
        let (style_lf0, _) =
            build_style_and_motion(&d, &mf0, Mode::Lyrics, true, false, 20.0, false, dark);
        assert!(style_lf0.anchor_fraction.abs() < 1e-4);
    }

    #[test]
    fn build_style_and_motion_applies_dark_ink_and_alpha_floors_on_light_stage() {
        let mut d = Display::default();
        d.idle = 0.22;
        d.unplayed = 0.25;
        d.trans_opacity = 0.20;
        let m = super::super::model::metrics(1920.0, 1080.0, (1920.0, 1080.0), false, &d);

        let dark = oly_render::background::fusion::StagePolarity::default();
        let (style_dark, _) =
            build_style_and_motion(&d, &m, Mode::Window, false, false, 18.0, false, dark);
        assert_eq!(style_dark.text_rgb, [1.0, 1.0, 1.0]);
        assert!((style_dark.inactive_alpha - 0.22).abs() < 1e-6);

        let light = oly_render::background::fusion::StagePolarity {
            lyrics_light_t: 1.0,
            lyrics_ink_rgb: [0.11, 0.10, 0.12],
            lyrics_shadow_rgba: [0.0; 4],
            lyrics_bright_boost: 0.0,
            bottom_light_t: 1.0,
            bottom_scrim_need: 0.0,
            top_right_light_t: 1.0,
        };
        let (style_light, _) =
            build_style_and_motion(&d, &m, Mode::Window, false, false, 18.0, false, light);
        assert_eq!(style_light.text_rgb, [0.11, 0.10, 0.12]);
        assert!(style_light.inactive_alpha >= 0.52, "inactive={}", style_light.inactive_alpha);
        assert!(style_light.unlit_active_alpha >= 0.56, "unlit={}", style_light.unlit_active_alpha);
        assert!(
            style_light.trans_inactive_alpha >= 0.48,
            "trans_inactive={}",
            style_light.trans_inactive_alpha
        );

        let bright_brat = oly_render::background::fusion::StagePolarity {
            lyrics_light_t: 0.0,
            lyrics_ink_rgb: [1.0, 1.0, 1.0],
            lyrics_shadow_rgba: [0.04, 0.10, 0.01, 0.46],
            lyrics_bright_boost: 1.0,
            bottom_light_t: 0.0,
            bottom_scrim_need: 0.0,
            top_right_light_t: 1.0,
        };
        let (style_brat, _) =
            build_style_and_motion(&d, &m, Mode::Window, false, false, 18.0, false, bright_brat);
        assert_eq!(style_brat.text_rgb, [1.0, 1.0, 1.0]);
        assert!(style_brat.text_shadow_rgba[3] > 0.40);
        assert!(style_brat.inactive_alpha >= 0.55);
    }

    #[test]
    fn project_rows_preserves_words_translations_bg_duet_and_word_timed() {
        let src = vec![Row {
            text: "Hello ".into(),
            words: vec![("Hello ".into(), 1000, 1500)],
            start_ms: 1000.0,
            end_ms: 2000.0,
            is_bg: true,
            is_duet: true,
            word_timed: false,
            group: 3,
            translation: "你好".into(),
            romanization: "he-lo".into(),
        }];
        let out = project_rows(&src);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].words[0].word, "Hello ");
        assert_eq!(out[0].translated_lyric, "你好");
        assert_eq!(out[0].roman_lyric, "he-lo");
        assert!(out[0].is_bg && out[0].is_duet && out[0].src_index == 3 && !out[0].word_timed);
    }
}
