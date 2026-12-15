//! Bridge between `DesktopLyricsView` and the `amll-lyrics-*` D3D11 engine.
//!
//! Renders transparent always-on-top desktop lyrics (both Horizontal 1–3 lines
//! and Vertical 1–3 columns) via DirectWrite + D2D1 `RowAtlas` + instanced
//! smoothstep karaoke quads + Dual Kawase Bloom + exact premultiplied-to-straight
//! drop shadow, while allowing instant live switching back to the classic GPUI
//! renderer with immediate GPU VRAM reclamation.

use amll_lyrics_core::{
    FontCrispness, LineAlign, LyricStage, LyricStyle, MotionConfig, RowRenderState,
    SpringFeel as CoreSpringFeel, WordRenderState,
};
use amll_lyrics_d3d11::{
    DesktopLyricScene, DesktopVertCol, DesktopVertToken, LyricSurfaceRenderer, OutputAlphaMode,
};
use gpui_kit::{CustomSurfaceHandle, Window};

use super::{VerticalToken, word_progress};
use crate::player::amll_bridge::project_rows;
use crate::player::model::{Box4, Display, Row, SpringFeel};

pub(super) struct DesktopAmllBridge {
    stage: LyricStage,
    renderer: Option<LyricSurfaceRenderer>,
    surface: Option<CustomSurfaceHandle>,
    surface_size: (u32, u32),
    last_doc_rev: Option<u64>,
    last_rows_rev: Option<u64>,
    init_failed: bool,
}

impl Default for DesktopAmllBridge {
    fn default() -> Self {
        Self::new()
    }
}

impl DesktopAmllBridge {
    pub(super) fn new() -> Self {
        Self {
            stage: LyricStage::new(LyricStyle::default(), MotionConfig::default()),
            renderer: None,
            surface: None,
            surface_size: (0, 0),
            last_doc_rev: None,
            last_rows_rev: None,
            init_failed: false,
        }
    }

    pub(super) fn is_available(&self) -> bool {
        !self.init_failed
    }

    /// Destroys the GPUI custom surface handle and releases offscreen D3D11 targets.
    pub(super) fn release_gpu(&mut self, window: &mut Window) {
        if let Some(old) = self.surface.take() {
            window.destroy_custom_surface(old);
        }
        self.surface_size = (0, 0);
        if let Some(renderer) = self.renderer.as_mut() {
            renderer.release_targets();
        }
    }

    fn ensure_renderer(&mut self, window: &Window) -> bool {
        if self.renderer.is_some() {
            return true;
        }
        if self.init_failed {
            return false;
        }
        let Ok((device, context)) = window.gpu_device_handle() else {
            log::warn!("Desktop AMLL D3D11: no GPU device handle; falling back to classic");
            self.init_failed = true;
            return false;
        };
        let mapped_paths = crate::player::fonts::mapped_font_paths();
        let created = if !mapped_paths.is_empty() {
            LyricSurfaceRenderer::from_device_with_font_files(device, context, mapped_paths)
        } else {
            let blobs = crate::player::fonts::decompress_embedded_fonts();
            let refs: Vec<&[u8]> = blobs.iter().map(Vec::as_slice).collect();
            if refs.is_empty() {
                LyricSurfaceRenderer::from_device(device, context)
            } else {
                LyricSurfaceRenderer::from_device_with_fonts(device, context, &refs)
            }
        };
        match created {
            Ok(mut renderer) => {
                renderer.set_output_alpha_mode(OutputAlphaMode::Straight);
                self.renderer = Some(renderer);
                log::info!("Desktop Lyrics AMLL D3D11 engine initialized");
                true
            }
            Err(err) => {
                log::warn!("Desktop AMLL D3D11 init failed ({err:#}); falling back to classic");
                self.init_failed = true;
                false
            }
        }
    }

    pub(super) fn sync_doc(
        &mut self,
        rows: &[Row],
        doc_rev: u64,
        rows_rev: u64,
        display: &Display,
    ) {
        let motion = build_desktop_motion(display);
        let style = build_desktop_style(display, 0xFFFFFF);
        if self.stage.motion != motion {
            self.stage.motion = motion;
        }
        if self.stage.style != style {
            self.stage.style = style;
        }
        if self.last_doc_rev != Some(doc_rev) {
            self.stage.load_lines(project_rows(rows));
            if let Some(renderer) = self.renderer.as_mut() {
                renderer.clear_layout_cache();
            }
            self.last_doc_rev = Some(doc_rev);
            self.last_rows_rev = Some(rows_rev);
        } else if self.last_rows_rev != Some(rows_rev) {
            if self.stage.row_count() == rows.len() {
                let mut i = 0usize;
                self.stage.update_line_texts(|line| {
                    if let Some(src) = rows.get(i) {
                        line.translated_lyric.clone_from(&src.translation);
                        line.roman_lyric.clone_from(&src.romanization);
                    }
                    i += 1;
                });
            } else {
                self.stage.load_lines(project_rows(rows));
                if let Some(renderer) = self.renderer.as_mut() {
                    renderer.clear_layout_cache();
                }
            }
            self.last_rows_rev = Some(rows_rev);
        }
    }

    pub(super) fn eval_row(
        &self,
        idx: usize,
        fallback: &Row,
        playhead_ms: f64,
        is_active: bool,
        is_passed: bool,
        is_playing: bool,
    ) -> RowRenderState {
        if let Some(state) =
            self.stage
                .build_row_render_state(idx, playhead_ms, is_active, is_passed, is_playing)
        {
            return state;
        }
        fallback_row_render_state(idx, fallback, playhead_ms, is_active, is_passed, is_playing)
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_scene(
        &mut self,
        window: &mut Window,
        win_w: f32,
        win_h: f32,
        scale_factor: f32,
        display: &Display,
        text_color: u32,
        scene: &DesktopLyricScene,
    ) -> Option<(CustomSurfaceHandle, Box4)> {
        if !self.ensure_renderer(window) {
            return None;
        }
        let dpr = scale_factor.clamp(0.5, 4.0);
        let phys_w = (win_w * dpr).round().max(1.0) as u32;
        let phys_h = (win_h * dpr).round().max(1.0) as u32;
        let rect = Box4::new(0.0, 0.0, phys_w as f32 / dpr, phys_h as f32 / dpr);

        let renderer = self.renderer.as_mut()?;
        if let Err(err) = renderer.resize_scaled(phys_w, phys_h, dpr) {
            log::warn!("Desktop AMLL resize ({phys_w}x{phys_h}): {err:#}");
            return None;
        }
        if self.surface.is_none() || self.surface_size != (phys_w, phys_h) {
            if let Some(old) = self.surface.take() {
                window.destroy_custom_surface(old);
            }
            let texture = renderer.present_texture_handle()?;
            match window.register_gpu_surface(texture) {
                Ok(handle) => {
                    self.surface = Some(handle);
                    self.surface_size = (phys_w, phys_h);
                }
                Err(err) => {
                    log::warn!("Desktop AMLL register_gpu_surface: {err:#}");
                    return None;
                }
            }
        }

        let style = build_desktop_style(display, text_color);
        let motion = build_desktop_motion(display);
        if let Err(err) = renderer.render_desktop(scene, &style, &motion) {
            log::warn!("Desktop AMLL render_desktop: {err:#}");
            return None;
        }
        Some((self.surface?, rect))
    }
}

pub(super) fn rgb_u32_to_f32(rgb: u32) -> [f32; 3] {
    [
        ((rgb >> 16) & 0xFF) as f32 / 255.0,
        ((rgb >> 8) & 0xFF) as f32 / 255.0,
        (rgb & 0xFF) as f32 / 255.0,
    ]
}

fn build_desktop_style(d: &Display, text_color: u32) -> LyricStyle {
    let font_weight = d.weight.round().clamp(100.0, 900.0) as u32;
    let cjk_font_weight = if d.trans_font_family == "檎风黑体 CHS" {
        500
    } else {
        font_weight
    };
    LyricStyle {
        font_family: d.font_family.to_string(),
        trans_font_family: d.trans_font_family.to_string(),
        font_size: 36.0,
        font_weight,
        cjk_font_weight,
        trans_font_size: 20.0,
        trans_font_weight: d.trans_weight.round().clamp(100.0, 900.0) as u32,
        letter_spacing_em: d.letter_spacing_em,
        font_crispness: FontCrispness::Balanced,
        align: LineAlign::Center,
        text_rgb: rgb_u32_to_f32(text_color),
        hover_bg_alpha: 0.0,
        line_height_em: d.line_height_em.max(1.15),
        edge_feather_px: 0.0,
        show_translation: true,
        show_romanization: false,
        show_credits: false,
        dot_scale: d.dot_scale,
        ..LyricStyle::default()
    }
}

fn build_desktop_motion(d: &Display) -> MotionConfig {
    MotionConfig {
        enable_spring: d.enable_spring,
        spring_feel: match d.spring_feel {
            SpringFeel::Soft => CoreSpringFeel::Soft,
            SpringFeel::Standard => CoreSpringFeel::Standard,
            SpringFeel::Lively => CoreSpringFeel::Lively,
        },
        enable_blur: false,
        word_fade_width: d.word_fade,
        long_syllable_ms: d.long_syllable,
        ..MotionConfig::default()
    }
}

fn fallback_row_render_state(
    idx: usize,
    row: &Row,
    playhead_ms: f64,
    is_active: bool,
    is_passed: bool,
    is_playing: bool,
) -> RowRenderState {
    let words: Vec<WordRenderState> = if row.words.is_empty() {
        vec![WordRenderState {
            word_index: 0,
            text: row.text.clone(),
            start_ms: row.start_ms.round() as i64,
            end_ms: row.end_ms.round() as i64,
            fill_progress: if is_active || is_passed { 1.0 } else { 0.0 },
            lift_em: 0.0,
            scale: 1.0,
            glow_alpha: 0.0,
            glow_blur_em: 0.0,
            char_emphasis: Vec::new(),
        }]
    } else {
        row.words
            .iter()
            .enumerate()
            .map(|(wi, (text, s, e))| {
                let dur = (*e - *s).max(1) as f64;
                let fill_progress = if !is_active {
                    if is_passed { 1.0 } else { 0.0 }
                } else if !is_playing || !row.word_timed {
                    1.0
                } else {
                    ((playhead_ms - *s as f64) / dur).clamp(0.0, 1.0) as f32
                };
                WordRenderState {
                    word_index: wi,
                    text: text.clone(),
                    start_ms: *s,
                    end_ms: *e,
                    fill_progress,
                    lift_em: 0.0,
                    scale: 1.0,
                    glow_alpha: 0.0,
                    glow_blur_em: 0.0,
                    char_emphasis: Vec::new(),
                }
            })
            .collect()
    };
    RowRenderState {
        index: idx,
        src_index: row.group,
        start_ms: row.start_ms,
        end_ms: row.end_ms,
        y: 0.0,
        height: 0.0,
        scale: 1.0,
        alpha: 1.0,
        trans_alpha: 1.0,
        blur_px: 0.0,
        is_active,
        is_passed,
        is_duet: row.is_duet,
        is_bg: row.is_bg,
        word_timed: row.word_timed,
        bg_expand: 1.0,
        words,
        translation: row.translation.clone(),
        romanization: row.romanization.clone(),
    }
}

/// Builds a D3D11 [`DesktopVertCol`] from tokenized/measured vertical steps and
/// AMLL word emphasis state, matching classic vertical column placement.
#[allow(clippy::too_many_arguments)]
pub(super) fn build_desktop_vert_col(
    col_cx: f32,
    clip_left: f32,
    clip_right: f32,
    win_h: f32,
    tokens: &[VerticalToken],
    steps: &[f32],
    total_h: f32,
    scroll_y: f32,
    base_font: f32,
    weight: u32,
    alpha: f32,
    unlit_alpha: f32,
    word_timed: bool,
    playhead_ms: f64,
    row_state: Option<&RowRenderState>,
) -> DesktopVertCol {
    let vis_top = 18.0_f32;
    let vis_bottom = (win_h - 18.0).max(vis_top + 60.0);
    let vis_h = (vis_bottom - vis_top).max(60.0);
    let overflowing = total_h > vis_h;
    let mut cur_y = if overflowing {
        vis_top - scroll_y.clamp(0.0, (total_h - vis_h).max(0.0))
    } else {
        vis_top + (vis_h - total_h) * 0.5
    };

    let mut out_tokens = Vec::with_capacity(tokens.len());
    for (tok, &step_h) in tokens.iter().zip(steps.iter()) {
        if overflowing && (cur_y + step_h < vis_top - 24.0 || cur_y > vis_bottom + 24.0) {
            cur_y += step_h;
            continue;
        }
        let cy = cur_y + step_h * 0.5;
        match tok {
            VerticalToken::Space => {}
            VerticalToken::UprightChar {
                ch,
                word_source,
                char_index,
                start_ms,
                end_ms,
            } => {
                let (sc, lift_px, glow) = sample_amll_word_motion(
                    row_state,
                    *word_source,
                    Some(*char_index),
                    base_font,
                );
                let p = if word_timed {
                    word_progress(playhead_ms, *start_ms, *end_ms)
                } else {
                    1.0
                };
                out_tokens.push(DesktopVertToken {
                    text: ch.to_string(),
                    rotated: false,
                    cy,
                    font_size: base_font,
                    sweep_progress: p,
                    word_timed,
                    scale: sc,
                    lift_px,
                    glow_alpha: glow,
                    edge_alpha: 1.0,
                });
            }
            VerticalToken::RotatedRun {
                text,
                word_source,
                start_ms,
                end_ms,
            } => {
                let run_fs = base_font * 0.92;
                let (sc, lift_px, glow) =
                    sample_amll_word_motion(row_state, *word_source, None, run_fs);
                let p = if word_timed {
                    word_progress(playhead_ms, *start_ms, *end_ms)
                } else {
                    1.0
                };
                out_tokens.push(DesktopVertToken {
                    text: text.clone(),
                    rotated: true,
                    cy,
                    font_size: run_fs,
                    sweep_progress: p,
                    word_timed,
                    scale: sc,
                    lift_px,
                    glow_alpha: glow,
                    edge_alpha: 1.0,
                });
            }
        }
        cur_y += step_h;
    }

    DesktopVertCol {
        col_cx,
        clip_left,
        clip_right,
        vis_top,
        vis_bottom,
        overflowing,
        alpha,
        unlit_alpha,
        weight,
        tokens: out_tokens,
    }
}

fn sample_amll_word_motion(
    row_state: Option<&RowRenderState>,
    word_source: usize,
    char_index: Option<usize>,
    font_size: f32,
) -> (f32, f32, f32) {
    let Some(rs) = row_state else {
        return (1.0, 0.0, 0.0);
    };
    if !rs.word_timed {
        return (1.0, 0.0, 0.0);
    }
    let Some(w) = rs.words.get(word_source) else {
        return (1.0, 0.0, 0.0);
    };
    if let Some(ci) = char_index
        && let Some(ce) = w.char_emphasis.get(ci)
    {
        return (ce.scale, ce.lift_em * font_size, ce.glow_alpha);
    }
    (w.scale, w.lift_em * font_size, w.glow_alpha)
}
