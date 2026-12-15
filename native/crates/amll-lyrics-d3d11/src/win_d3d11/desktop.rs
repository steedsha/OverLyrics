//! Desktop Lyrics DirectWrite + D3D11 rendering pipeline.
//!
//! Renders transparent always-on-top desktop lyrics (both Horizontal 1–3 lines
//! and Vertical 1–3 columns) through the shared `RowAtlas`, GPU-instanced quad
//! shader, Dual Kawase Bloom pyramid, and exact premultiplied-to-straight drop
//! shadow compositing.

use std::collections::HashMap;

use amll_lyrics_core::{LineAlign, LyricStyle, MotionConfig, RowRenderState, position_at};
use anyhow::{Context, Result};
use windows::Win32::Graphics::DirectWrite::{IDWriteTextFormat, IDWriteTextLayout};
use windows_numerics::Matrix3x2;

use super::atlas::{AtlasKey, RasterJob};
use super::fonts::{apply_script_typography, has_color_emoji};
use super::layout_cache::{
    CachedCharEntry, CachedWordGeom, CachedWordMasks, WordSpanInput, extract_word_geoms, fnv1a_str,
    hit_test_range, shared_word_center, word_rect_vertical_bounds,
};
use super::quads::{
    TaggedQuad, make_sweep, mat_row0, mat_row1, mul_matrix, scale_and_translate_about, tint_rgb,
};
use super::renderer::LyricSurfaceRenderer;
use super::shaders::{
    QUAD_MODE_CIRCLE_DOT, QUAD_MODE_COLOR_BGRA, QUAD_MODE_MONO_A8, QuadInstance,
};

const DESKTOP_STRIP_PAD_X: f32 = 14.0;
const DESKTOP_STRIP_MIN_PAD_Y: f32 = 8.0;
const DESKTOP_CHAR_PAD: f32 = 8.0;
const MAX_DESKTOP_HORIZ_CACHE: usize = 64;
const MAX_DESKTOP_TEXT_CACHE: usize = 512;

/// Drop shadow configuration for transparent desktop overlay readability.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DesktopShadow {
    pub alpha: f32,
    pub offset_y: f32,
    pub rgb: [f32; 3],
}

impl Default for DesktopShadow {
    fn default() -> Self {
        Self {
            alpha: 0.68,
            offset_y: 1.5,
            rgb: [0.0, 0.0, 0.0],
        }
    }
}

/// 3-dot interlude breathing indicator in desktop lyrics.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct DesktopInterlude {
    pub cx: f32,
    pub cy: f32,
    pub dot_d: f32,
    pub dot_g: f32,
    pub dot_opacities: [f32; 3],
    pub opacity: f32,
    pub vertical: bool,
}

/// Horizontal desktop lyrics row (single-line, optional translation, karaoke & emphasis).
#[derive(Clone, Debug)]
pub struct DesktopHorizRow {
    pub row_id: usize,
    pub row: RowRenderState,
    pub y: f32,
    pub scale: f32,
    pub alpha: f32,
    pub unlit_alpha: f32,
    pub trans_alpha: f32,
    pub font_size: f32,
    pub trans_font_size: f32,
    pub align: LineAlign,
    pub origin_x: f32,
    pub avail_w: f32,
    pub scroll_x: f32,
    pub trans_scroll_x: f32,
    pub clip_x: Option<(f32, f32)>,
    pub trans_clip_x: Option<(f32, f32)>,
}

/// One vertical glyph unit (upright CJK/punctuation char or 90° CW rotated Latin run).
#[derive(Clone, Debug)]
pub struct DesktopVertToken {
    pub text: String,
    pub rotated: bool,
    pub cy: f32,
    pub font_size: f32,
    pub sweep_progress: f32,
    pub word_timed: bool,
    pub scale: f32,
    pub lift_px: f32,
    pub glow_alpha: f32,
    pub edge_alpha: f32,
}

/// One vertical desktop lyrics column (main lyric or translation).
#[derive(Clone, Debug)]
pub struct DesktopVertCol {
    pub col_cx: f32,
    pub clip_left: f32,
    pub clip_right: f32,
    pub vis_top: f32,
    pub vis_bottom: f32,
    pub overflowing: bool,
    pub alpha: f32,
    pub unlit_alpha: f32,
    pub weight: u32,
    pub tokens: Vec<DesktopVertToken>,
}

/// Centered single-line horizontal fallback notice (e.g., track title or waiting state).
#[derive(Clone, Debug)]
pub struct DesktopFallback {
    pub text: String,
    pub cx: f32,
    pub cy: f32,
    pub font_size: f32,
    pub alpha: f32,
}

/// Complete desktop lyrics frame submitted to [`LyricSurfaceRenderer::render_desktop`].
#[derive(Clone, Debug, Default)]
pub struct DesktopLyricScene {
    pub doc_rev: u64,
    pub playhead_ms: f64,
    pub text_rgb: [f32; 3],
    pub shadow: DesktopShadow,
    pub horiz_rows: Vec<DesktopHorizRow>,
    pub vert_cols: Vec<DesktopVertCol>,
    pub interlude: Option<DesktopInterlude>,
    pub fallback: Option<DesktopFallback>,
}

pub(super) struct DesktopTextEntry {
    pub(super) layout: IDWriteTextLayout,
    pub(super) width: f32,
    pub(super) height: f32,
    pub(super) tight_x0: f32,
    pub(super) tight_x1: f32,
    pub(super) is_color: bool,
}

pub(super) struct DesktopHorizEntry {
    pub(super) main_wide: Vec<u16>,
    pub(super) font_size: f32,
    pub(super) line_start_ms: f64,
    pub(super) line_duration_ms: f64,
    pub(super) main_layout: IDWriteTextLayout,
    pub(super) main_width: f32,
    pub(super) main_height: f32,
    pub(super) tight_x0: f32,
    pub(super) tight_x1: f32,
    pub(super) main_is_color: bool,
    pub(super) char_fmt: IDWriteTextFormat,
    pub(super) char_entries: HashMap<(u32, u32), CachedCharEntry>,
    pub(super) word_geoms: Vec<CachedWordGeom>,
    pub(super) word_masks: Option<CachedWordMasks>,
}

impl DesktopHorizEntry {
    fn ensure_char_entry(
        &mut self,
        dwrite_factory: &windows::Win32::Graphics::DirectWrite::IDWriteFactory,
        style: &LyricStyle,
        utf16_start: u32,
        utf16_len: u32,
    ) -> Option<&CachedCharEntry> {
        let key = (utf16_start, utf16_len);
        if !self.char_entries.contains_key(&key) {
            let s = utf16_start as usize;
            let e = utf16_start.saturating_add(utf16_len) as usize;
            let slice = self.main_wide.get(s..e)?;
            if slice.is_empty() {
                return None;
            }
            let layout = unsafe {
                dwrite_factory.CreateTextLayout(slice, &self.char_fmt, 2048.0, 2048.0)
            }
            .ok()?;
            let sub_str = String::from_utf16_lossy(slice);
            apply_script_typography(&layout, &sub_str, self.font_size, style);
            let mut tm = Default::default();
            let _ = unsafe { layout.GetMetrics(&mut tm) };
            let metrics = unsafe { hit_test_range(&self.main_layout, utf16_start, utf16_len) }
                .unwrap_or_default();
            let layout_w = tm
                .widthIncludingTrailingWhitespace
                .max(tm.width)
                .max(self.font_size * 0.4);
            let layout_h = tm.height.max(self.font_size);
            self.char_entries.insert(
                key,
                CachedCharEntry {
                    layout,
                    metrics,
                    layout_w,
                    layout_h,
                    is_color: has_color_emoji(&sub_str),
                },
            );
        }
        self.char_entries.get(&key)
    }

    fn ensure_word_masks(&mut self, word_fade_width: f32) -> &CachedWordMasks {
        let hit = self
            .word_masks
            .as_ref()
            .is_some_and(|m| m.matches_fade(word_fade_width));
        if !hit {
            self.word_masks = Some(CachedWordMasks::build(
                &self.word_geoms,
                self.font_size,
                self.line_start_ms,
                self.line_duration_ms,
                word_fade_width,
            ));
        }
        self.word_masks.as_ref().expect("just populated")
    }
}

#[derive(Default)]
pub(super) struct DesktopRenderCache {
    pub(super) style_sig: Option<u64>,
    pub(super) horiz: HashMap<u64, DesktopHorizEntry>,
    pub(super) texts: HashMap<u64, DesktopTextEntry>,
}

impl DesktopRenderCache {
    pub(super) fn clear(&mut self) {
        self.style_sig = None;
        self.horiz.clear();
        self.texts.clear();
    }
}

fn desktop_style_sig(style: &LyricStyle) -> u64 {
    let mut h = fnv1a_str(&style.font_family);
    h = h.rotate_left(13) ^ fnv1a_str(&style.trans_font_family);
    h = h.rotate_left(7) ^ (style.font_weight as u64);
    h = h.rotate_left(7) ^ (style.cjk_font_weight as u64);
    h = h.rotate_left(7) ^ (style.trans_font_weight as u64);
    h = h.rotate_left(7) ^ ((style.letter_spacing_em * 1000.0).round() as i64 as u64);
    h = h.rotate_left(7) ^ ((style.line_height_em * 1000.0).round() as u64);
    h
}

fn desktop_text_key(
    text: &str,
    family: &str,
    font_size: f32,
    weight: u32,
    cjk_weight: u32,
    letter_spacing_em: f32,
) -> u64 {
    let mut h = fnv1a_str(text);
    h = h.rotate_left(11) ^ fnv1a_str(family);
    h = h.rotate_left(9) ^ ((font_size.max(1.0) * 10.0).round() as u64);
    h = h.rotate_left(7) ^ (weight as u64);
    h = h.rotate_left(7) ^ (cjk_weight as u64);
    h = h.rotate_left(5) ^ ((letter_spacing_em * 1000.0).round() as i64 as u64);
    h
}

fn desktop_horiz_key(doc_rev: u64, row: &DesktopHorizRow, style_sig: u64) -> u64 {
    let mut h = style_sig ^ doc_rev.rotate_left(17) ^ (row.row_id as u64).rotate_left(29);
    h ^= ((row.font_size.max(1.0) * 10.0).round() as u64).rotate_left(7);
    h ^= (row.row.words.len() as u64).rotate_left(3);
    for w in &row.row.words {
        h = h.rotate_left(5) ^ fnv1a_str(&w.text);
    }
    h
}

fn rot90_cw_scale_about(
    scale: f32,
    cx: f32,
    cy: f32,
    dx: f32,
    dy: f32,
) -> Matrix3x2 {
    Matrix3x2 {
        M11: 0.0,
        M12: scale,
        M21: -scale,
        M22: 0.0,
        M31: cx + scale * cy + dx,
        M32: cy - scale * cx + dy,
    }
}

fn with_clip_x(mut r0: [f32; 4], mut r1: [f32; 4], clip_x: Option<(f32, f32)>) -> ([f32; 4], [f32; 4]) {
    if let Some((cl, cr)) = clip_x {
        r0[3] = cl;
        r1[3] = cr;
    }
    (r0, r1)
}

fn offset_matrix(m: Matrix3x2, dx: f32, dy: f32) -> Matrix3x2 {
    Matrix3x2 {
        M31: m.M31 + dx,
        M32: m.M32 + dy,
        ..m
    }
}

impl LyricSurfaceRenderer {
    /// Measures a single non-wrapping line of text with DirectWrite using the
    /// exact font stack and typography rules of the AMLL D3D11 engine.
    pub fn measure_desktop_text(
        &mut self,
        text: &str,
        style: &LyricStyle,
        font_size: f32,
        weight: u32,
        use_trans_family: bool,
    ) -> Result<(f32, f32)> {
        if text.is_empty() {
            return Ok((0.0, font_size * style.line_height_em.max(1.15)));
        }
        let family = if use_trans_family {
            style.trans_font_family.as_str()
        } else {
            style.font_family.as_str()
        };
        let key = desktop_text_key(
            text,
            family,
            font_size,
            weight,
            style.cjk_font_weight,
            if use_trans_family { 0.0 } else { style.letter_spacing_em },
        );
        let entry = self.ensure_desktop_text_entry(
            key,
            text,
            family,
            font_size,
            weight,
            style,
            !use_trans_family,
        )?;
        Ok((entry.width, entry.height))
    }

    #[allow(clippy::too_many_arguments)]
    fn ensure_desktop_text_entry(
        &mut self,
        key: u64,
        text: &str,
        family: &str,
        font_size: f32,
        weight: u32,
        style: &LyricStyle,
        apply_script_typo: bool,
    ) -> Result<&DesktopTextEntry> {
        if !self.desktop_cache.texts.contains_key(&key) {
            if self.desktop_cache.texts.len() >= MAX_DESKTOP_TEXT_CACHE {
                self.desktop_cache.texts.clear();
            }
            let fmt = self.layout_cache.get_or_create_format_nowrap(
                &self.dwrite_factory,
                family,
                weight,
                font_size,
                style.line_height_em.max(1.15),
                LineAlign::Left,
            )?;
            let wide: Vec<u16> = text.encode_utf16().collect();
            let layout: IDWriteTextLayout = unsafe {
                self.dwrite_factory
                    .CreateTextLayout(&wide, &fmt, 4096.0, 2048.0)
            }
            .context("CreateTextLayout(desktop text)")?;
            if apply_script_typo {
                apply_script_typography(&layout, text, font_size, style);
            }
            let mut m = Default::default();
            unsafe { layout.GetMetrics(&mut m)? };
            let width = m.widthIncludingTrailingWhitespace.max(m.width).max(1.0);
            let height = m.height.max(1.0);
            let tight_x0 = m.left.floor().max(0.0);
            let tight_x1 = (m.left + width).ceil().max(tight_x0 + 1.0);
            let is_color = has_color_emoji(text);
            self.desktop_cache.texts.insert(
                key,
                DesktopTextEntry {
                    layout,
                    width,
                    height,
                    tight_x0,
                    tight_x1,
                    is_color,
                },
            );
        }
        Ok(self.desktop_cache.texts.get(&key).expect("just inserted"))
    }

    fn ensure_desktop_horiz_entry(
        &mut self,
        key: u64,
        row: &DesktopHorizRow,
        style: &LyricStyle,
        motion: &MotionConfig,
    ) -> Result<()> {
        if !self.desktop_cache.horiz.contains_key(&key) {
            if self.desktop_cache.horiz.len() >= MAX_DESKTOP_HORIZ_CACHE {
                self.desktop_cache.horiz.clear();
            }
            let font_size = row.font_size.max(10.0);
            let fmt = self.layout_cache.get_or_create_format_nowrap(
                &self.dwrite_factory,
                &style.font_family,
                style.font_weight,
                font_size,
                style.line_height_em.max(1.15),
                LineAlign::Left,
            )?;
            let spans: Vec<WordSpanInput<'_>> = row
                .row
                .words
                .iter()
                .map(|w| WordSpanInput {
                    text: w.text.as_str(),
                    start_ms: w.start_ms,
                    end_ms: w.end_ms,
                })
                .collect();
            let main_text: String = spans.iter().map(|s| s.text).collect();
            let wide: Vec<u16> = main_text.encode_utf16().collect();
            let main_layout: IDWriteTextLayout = unsafe {
                self.dwrite_factory
                    .CreateTextLayout(&wide, &fmt, 4096.0, 2048.0)
            }
            .context("CreateTextLayout(desktop horiz)")?;
            apply_script_typography(&main_layout, &main_text, font_size, style);
            let mut metrics = Default::default();
            unsafe { main_layout.GetMetrics(&mut metrics)? };
            let main_width = metrics
                .widthIncludingTrailingWhitespace
                .max(metrics.width)
                .max(1.0);
            let main_height = metrics.height.max(1.0);
            let tight_x0 = metrics.left.floor().max(0.0);
            let tight_x1 = (metrics.left + main_width).ceil().max(tight_x0 + 1.0);
            let main_is_color = has_color_emoji(&main_text);
            let word_geoms = extract_word_geoms(&main_layout, &spans, font_size)?;
            let line_duration_ms = (row.row.end_ms - row.row.start_ms).max(1.0);
            self.desktop_cache.horiz.insert(
                key,
                DesktopHorizEntry {
                    main_wide: wide,
                    font_size,
                    line_start_ms: row.row.start_ms,
                    line_duration_ms,
                    main_layout,
                    main_width,
                    main_height,
                    tight_x0,
                    tight_x1,
                    main_is_color,
                    char_fmt: fmt,
                    char_entries: HashMap::new(),
                    word_geoms,
                    word_masks: None,
                },
            );
        }

        let entry = self.desktop_cache.horiz.get_mut(&key).expect("ensured");
        if row.row.word_timed
            && (row.row.is_active || row.row.words.iter().any(|w| w.glow_alpha > 0.005))
        {
            if entry.word_geoms.len() == row.row.words.len() {
                for wi in 0..row.row.words.len() {
                    let word = &row.row.words[wi];
                    if word.char_emphasis.is_empty() {
                        continue;
                    }
                    let base_start = entry.word_geoms[wi].utf16_start;
                    for ce in &word.char_emphasis {
                        let _ = entry.ensure_char_entry(
                            &self.dwrite_factory,
                            style,
                            base_start + ce.utf16_offset,
                            ce.utf16_len,
                        );
                    }
                }
            }
            entry.ensure_word_masks(motion.word_fade_width);
        }
        Ok(())
    }

    /// Renders a desktop lyrics scene (horizontal 1–3 lines or vertical 1–3 columns)
    /// into the shared `present` BGRA8 surface using DirectWrite + RowAtlas +
    /// Dual Kawase Bloom + exact premultiplied-to-straight shadow compositing.
    pub fn render_desktop(
        &mut self,
        scene: &DesktopLyricScene,
        style: &LyricStyle,
        motion: &MotionConfig,
    ) -> Result<()> {
        let Some((vw, vh, phys_w, phys_h)) = self.targets.as_ref().map(|t| {
            (
                t.width as f32 / t.dpi_scale,
                t.height as f32 / t.dpi_scale,
                t.width,
                t.height,
            )
        }) else {
            return Ok(());
        };

        let s_sig = desktop_style_sig(style);
        if self.desktop_cache.style_sig != Some(s_sig) {
            self.desktop_cache.clear();
            self.desktop_cache.style_sig = Some(s_sig);
            self.atlas.clear_slots();
        }
        self.ensure_rendering_params(style);

        // 1. Ensure layouts & compute cache keys for all visible elements.
        let mut horiz_keys: Vec<(u64, Option<u64>)> = Vec::with_capacity(scene.horiz_rows.len());
        let mut has_bloom = false;
        for hrow in &scene.horiz_rows {
            if hrow.row.words.iter().any(|w| w.glow_alpha > 0.005) {
                has_bloom = true;
            }
            let mkey = desktop_horiz_key(scene.doc_rev, hrow, s_sig);
            self.ensure_desktop_horiz_entry(mkey, hrow, style, motion)?;
            let tkey = if hrow.trans_alpha > 0.005 && !hrow.row.translation.trim().is_empty() {
                let t_trimmed = hrow.row.translation.trim();
                let k = desktop_text_key(
                    t_trimmed,
                    &style.trans_font_family,
                    hrow.trans_font_size,
                    style.trans_font_weight,
                    style.cjk_font_weight,
                    0.0,
                );
                self.ensure_desktop_text_entry(
                    k,
                    t_trimmed,
                    &style.trans_font_family,
                    hrow.trans_font_size,
                    style.trans_font_weight,
                    style,
                    false,
                )?;
                Some(k)
            } else {
                None
            };
            horiz_keys.push((mkey, tkey));
        }

        let mut vert_keys: Vec<Vec<u64>> = Vec::with_capacity(scene.vert_cols.len());
        for col in &scene.vert_cols {
            let mut col_keys = Vec::with_capacity(col.tokens.len());
            for tok in &col.tokens {
                if tok.glow_alpha > 0.005 {
                    has_bloom = true;
                }
                let k = desktop_text_key(
                    &tok.text,
                    &style.font_family,
                    tok.font_size,
                    col.weight,
                    style.cjk_font_weight,
                    0.0,
                );
                self.ensure_desktop_text_entry(
                    k,
                    &tok.text,
                    &style.font_family,
                    tok.font_size,
                    col.weight,
                    style,
                    true,
                )?;
                col_keys.push(k);
            }
            vert_keys.push(col_keys);
        }

        let fallback_key = if let Some(fb) = &scene.fallback {
            if !fb.text.trim().is_empty() && fb.alpha > 0.005 {
                let k = desktop_text_key(
                    fb.text.trim(),
                    &style.trans_font_family,
                    fb.font_size,
                    style.trans_font_weight,
                    style.cjk_font_weight,
                    0.0,
                );
                self.ensure_desktop_text_entry(
                    k,
                    fb.text.trim(),
                    &style.trans_font_family,
                    fb.font_size,
                    style.trans_font_weight,
                    style,
                    false,
                )?;
                Some(k)
            } else {
                None
            }
        } else {
            None
        };

        // 2. Rasterize any missing atlas slots (0 D2D calls on steady playback frames).
        for attempt in 0..2 {
            self.pending_jobs.clear();
            for (hrow, &(mkey, tkey)) in scene.horiz_rows.iter().zip(horiz_keys.iter()) {
                if let Some(entry) = self.desktop_cache.horiz.get(&mkey) {
                    let main_ak = AtlasKey::DesktopText(mkey);
                    if self.atlas.get(&main_ak).is_none() {
                        let pad_y = (entry.font_size * 0.48).max(DESKTOP_STRIP_MIN_PAD_Y);
                        let x0 = entry.tight_x0 - DESKTOP_STRIP_PAD_X;
                        let x1 = entry.tight_x1 + DESKTOP_STRIP_PAD_X;
                        self.pending_jobs.push(RasterJob {
                            key: main_ak,
                            layout: entry.main_layout.clone(),
                            dip_x0: x0,
                            dip_y0: -pad_y,
                            dip_w: (x1 - x0).max(1.0),
                            dip_h: (entry.main_height + pad_y * 2.0).max(1.0),
                            is_color: entry.main_is_color,
                            use_outline: false,
                        });
                    }
                    if entry.word_geoms.len() == hrow.row.words.len() {
                        for (wi, word) in hrow.row.words.iter().enumerate() {
                            if word.char_emphasis.is_empty() {
                                continue;
                            }
                            let base_start = entry.word_geoms[wi].utf16_start;
                            for ce in &word.char_emphasis {
                                let cstart = base_start + ce.utf16_offset;
                                let clen = ce.utf16_len;
                                let ckey = AtlasKey::DesktopChar(mkey, cstart, clen);
                                if self.atlas.get(&ckey).is_none()
                                    && let Some(ce_entry) = entry.char_entries.get(&(cstart, clen))
                                {
                                    self.pending_jobs.push(RasterJob {
                                        key: ckey,
                                        layout: ce_entry.layout.clone(),
                                        dip_x0: -DESKTOP_CHAR_PAD,
                                        dip_y0: -DESKTOP_CHAR_PAD,
                                        dip_w: ce_entry.layout_w + DESKTOP_CHAR_PAD * 2.0,
                                        dip_h: ce_entry.layout_h + DESKTOP_CHAR_PAD * 2.0,
                                        is_color: ce_entry.is_color,
                                        use_outline: true,
                                    });
                                }
                            }
                        }
                    }
                }
                if let Some(tk) = tkey {
                    queue_text_job(&self.atlas, &self.desktop_cache.texts, tk, &mut self.pending_jobs);
                }
            }
            for col_keys in &vert_keys {
                for &tk in col_keys {
                    queue_text_job(&self.atlas, &self.desktop_cache.texts, tk, &mut self.pending_jobs);
                }
            }
            if let Some(fk) = fallback_key {
                queue_text_job(&self.atlas, &self.desktop_cache.texts, fk, &mut self.pending_jobs);
            }

            if self.pending_jobs.is_empty() {
                break;
            }
            unsafe { self.unbind_shader_io() };
            let recycled = self.atlas.rasterize_jobs(
                &self.device,
                &self.d2d_factory,
                self.rendering_params.as_ref(),
                self.outline_rendering_params.as_ref(),
                &self.pending_jobs,
                attempt == 0,
            )?;
            if !recycled {
                break;
            }
        }

        // 3. Lazy Bloom lifecycle & Dual Kawase Bloom pass.
        if has_bloom {
            self.bloom_idle_frames = 0;
            let bloom_rtv_and_size = {
                let targets = self.targets.as_mut().expect("checked");
                let bloom = targets.ensure_bloom(&self.device)?;
                (
                    bloom.bloom_half.rtv.clone(),
                    bloom.bloom_half.width,
                    bloom.bloom_half.height,
                )
            };
            self.quad_scratch.clear();
            for (hrow, &(mkey, _)) in scene.horiz_rows.iter().zip(horiz_keys.iter()) {
                if hrow.row.words.iter().any(|w| w.glow_alpha > 0.005) {
                    emit_desktop_horiz_bloom(
                        &self.desktop_cache,
                        &self.atlas,
                        &mut self.quad_scratch,
                        scene.playhead_ms,
                        hrow,
                        mkey,
                    );
                }
            }
            for (col, col_keys) in scene.vert_cols.iter().zip(vert_keys.iter()) {
                emit_desktop_vert_bloom(
                    &self.desktop_cache,
                    &self.atlas,
                    &mut self.quad_scratch,
                    col,
                    col_keys,
                );
            }
            unsafe {
                self.unbind_shader_io();
                self.context
                    .ClearRenderTargetView(&bloom_rtv_and_size.0, &[0.0, 0.0, 0.0, 0.0]);
            }
            let feather_px = if !scene.vert_cols.is_empty() { 36.0 } else { 20.0 };
            self.draw_tagged_quads(
                &bloom_rtv_and_size.0,
                bloom_rtv_and_size.1,
                bloom_rtv_and_size.2,
                vw,
                vh,
                feather_px,
                false,
                true,
            )?;
            unsafe { self.run_bloom_kawase()? };
        } else {
            self.bloom_idle_frames = self.bloom_idle_frames.saturating_add(1);
            if self.bloom_idle_frames >= 180
                && let Some(targets) = self.targets.as_mut()
            {
                targets.release_bloom();
            }
        }

        // 4. Premultiplied Shadow + Sharp foreground pass into `sharp_premul` (exact Porter-Duff).
        let sharp_rtv = {
            let targets = self.targets.as_mut().expect("checked");
            targets.ensure_sharp_premul(&self.device)?.rtv.clone()
        };
        unsafe {
            self.unbind_shader_io();
            self.context
                .ClearRenderTargetView(&sharp_rtv, &[0.0, 0.0, 0.0, 0.0]);
        }

        self.quad_scratch.clear();
        let draw_shadow = scene.shadow.alpha > 0.005;
        let passes: &[bool] = if draw_shadow { &[true, false] } else { &[false] };
        for &is_shadow in passes {
            for (hrow, &(mkey, tkey)) in scene.horiz_rows.iter().zip(horiz_keys.iter()) {
                emit_desktop_horiz_row(
                    &self.desktop_cache,
                    &self.atlas,
                    &mut self.quad_scratch,
                    scene.playhead_ms,
                    hrow,
                    mkey,
                    tkey,
                    scene.text_rgb,
                    scene.shadow,
                    is_shadow,
                );
            }
            for (col, col_keys) in scene.vert_cols.iter().zip(vert_keys.iter()) {
                emit_desktop_vert_col(
                    &self.desktop_cache,
                    &self.atlas,
                    &mut self.quad_scratch,
                    col,
                    col_keys,
                    scene.text_rgb,
                    scene.shadow,
                    is_shadow,
                );
            }
            if let Some(inter) = &scene.interlude {
                emit_desktop_interlude(
                    &mut self.quad_scratch,
                    inter,
                    scene.text_rgb,
                    scene.shadow,
                    is_shadow,
                );
            }
            if let (Some(fb), Some(fk)) = (&scene.fallback, fallback_key) {
                emit_desktop_fallback(
                    &self.desktop_cache,
                    &self.atlas,
                    &mut self.quad_scratch,
                    fb,
                    fk,
                    scene.text_rgb,
                    scene.shadow,
                    is_shadow,
                );
            }
        }

        let feather_px = if !scene.vert_cols.is_empty() { 36.0 } else { 20.0 };
        self.draw_tagged_quads(
            &sharp_rtv,
            phys_w,
            phys_h,
            vw,
            vh,
            feather_px,
            false,
            false,
        )?;

        // 5. Composite `sharp_premul` OVER `bloom` into straight-alpha `present`.
        let mut comp_style = style.clone();
        comp_style.text_rgb = scene.text_rgb;
        comp_style.edge_feather_px = 0.0;
        unsafe {
            self.run_composite_base_ex(&comp_style, [0.0; 4], false, has_bloom, true)?;
        }
        Ok(())
    }
}

fn queue_text_job(
    atlas: &super::atlas::RowAtlas,
    cache: &HashMap<u64, DesktopTextEntry>,
    key: u64,
    jobs: &mut Vec<RasterJob>,
) {
    let ak = AtlasKey::DesktopText(key);
    if atlas.get(&ak).is_some() {
        return;
    }
    if jobs.iter().any(|j| j.key == ak) {
        return;
    }
    let Some(entry) = cache.get(&key) else {
        return;
    };
    let pad_y = (entry.height * 0.25).max(DESKTOP_STRIP_MIN_PAD_Y);
    let x0 = entry.tight_x0 - DESKTOP_STRIP_PAD_X;
    let x1 = entry.tight_x1 + DESKTOP_STRIP_PAD_X;
    jobs.push(RasterJob {
        key: ak,
        layout: entry.layout.clone(),
        dip_x0: x0,
        dip_y0: -pad_y,
        dip_w: (x1 - x0).max(1.0),
        dip_h: (entry.height + pad_y * 2.0).max(1.0),
        is_color: entry.is_color,
        use_outline: false,
    });
}

fn resolve_horiz_origin(
    align: LineAlign,
    origin_x: f32,
    avail_w: f32,
    natural_w: f32,
    scroll_x: f32,
    clip_x: Option<(f32, f32)>,
) -> f32 {
    if let Some((cl, _)) = clip_x {
        cl - scroll_x
    } else {
        match align {
            LineAlign::Left => origin_x,
            LineAlign::Center => origin_x + (avail_w - natural_w) * 0.5,
            LineAlign::Right => origin_x + (avail_w - natural_w),
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_desktop_horiz_row(
    cache: &DesktopRenderCache,
    atlas: &super::atlas::RowAtlas,
    quads: &mut Vec<TaggedQuad>,
    playhead_ms: f64,
    hrow: &DesktopHorizRow,
    mkey: u64,
    tkey: Option<u64>,
    text_rgb: [f32; 3],
    shadow: DesktopShadow,
    is_shadow: bool,
) {
    let Some(entry) = cache.horiz.get(&mkey) else {
        return;
    };
    let Some(main_slot) = atlas.get(&AtlasKey::DesktopText(mkey)).copied() else {
        return;
    };
    let (pw, ph) = atlas.page_size(main_slot.page_idx);
    let main_mode = if main_slot.is_color_bgra {
        QUAD_MODE_COLOR_BGRA
    } else {
        QUAD_MODE_MONO_A8
    };

    let base_alpha = hrow.alpha.clamp(0.0, 1.0);
    if base_alpha <= 0.005 {
        return;
    }

    let origin_x = resolve_horiz_origin(
        hrow.align,
        hrow.origin_x,
        hrow.avail_w,
        entry.main_width,
        hrow.scroll_x,
        hrow.clip_x,
    );
    let pivot_x = match hrow.align {
        LineAlign::Left => origin_x,
        LineAlign::Center => origin_x + entry.main_width * 0.5,
        LineAlign::Right => origin_x + entry.main_width,
    };
    let pivot_y = hrow.y + entry.main_height * 0.5;
    let base_xform = if (hrow.scale - 1.0).abs() > 0.0005 {
        scale_and_translate_about(hrow.scale, pivot_x, pivot_y, 0.0, 0.0)
    } else {
        Matrix3x2::identity()
    };
    let shadow_dy = if is_shadow { shadow.offset_y } else { 0.0 };
    let row_xform = offset_matrix(base_xform, 0.0, shadow_dy);
    let alpha_mul = if is_shadow { shadow.alpha } else { 1.0 };
    let rgb = if is_shadow { shadow.rgb } else { text_rgb };
    let feather_mode = if hrow.clip_x.is_some() { 2.0 } else { 0.0 };

    let row = &hrow.row;
    if row.is_active
        && row.word_timed
        && !entry.word_geoms.is_empty()
        && entry.word_geoms.len() == row.words.len()
        && let Some(masks) = &entry.word_masks
    {
        let line_offset = ((playhead_ms - entry.line_start_ms) / entry.line_duration_ms)
            .clamp(0.0, 1.0) as f32;
        let lit_a = (base_alpha * alpha_mul).clamp(0.0, 1.0);
        let unlit_a = (hrow.unlit_alpha.clamp(0.0, base_alpha) * alpha_mul).clamp(0.0, 1.0);

        for (wi, geom) in entry.word_geoms.iter().enumerate() {
            if geom.is_whitespace || geom.rects.is_empty() {
                continue;
            }
            let word = &row.words[wi];
            let spec = masks.specs[wi];
            let mask_pos = position_at(&masks.keyframes[wi], line_offset);
            let mask_width = spec.total_aspect() * spec.total_width();
            let band_start_local = mask_pos + spec.left_percent() / 100.0 * mask_width;

            if !word.char_emphasis.is_empty() {
                for ce in &word.char_emphasis {
                    let ckey = (geom.utf16_start + ce.utf16_offset, ce.utf16_len);
                    let Some(ce_entry) = entry.char_entries.get(&ckey) else {
                        continue;
                    };
                    let Some(cslot) =
                        atlas.get(&AtlasKey::DesktopChar(mkey, ckey.0, ckey.1)).copied()
                    else {
                        continue;
                    };
                    let cmode = if cslot.is_color_bgra {
                        QUAD_MODE_COLOR_BGRA
                    } else {
                        QUAD_MODE_MONO_A8
                    };
                    for m in &ce_entry.metrics {
                        if m.width <= 0.01 {
                            continue;
                        }
                        let parent = geom
                            .rects
                            .iter()
                            .find(|r| (r.top - m.top).abs() < 2.0)
                            .unwrap_or(&geom.rects[0]);
                        let char_left = origin_x + m.left;
                        let char_right = char_left + m.width;
                        let char_top = hrow.y + m.top;
                        let char_cx = char_left + m.width * 0.5;
                        let char_cy = char_top + m.height * 0.5;
                        let char_xform = scale_and_translate_about(
                            ce.scale.clamp(0.95, 1.12),
                            char_cx,
                            char_cy,
                            ce.shift_x_em * entry.font_size,
                            ce.lift_em * entry.font_size,
                        );
                        let total_xform = mul_matrix(char_xform, row_xform);
                        let grad_start_x = (origin_x + parent.left) - spec.padding
                            + (band_start_local - parent.offset_in_word);
                        let grad_end_x = grad_start_x + spec.fade_width;
                        let sweep = make_sweep(
                            grad_start_x,
                            grad_end_x,
                            char_left,
                            char_right,
                            lit_a,
                            unlit_a,
                        );
                        let (r0, r1) = with_clip_x(
                            mat_row0(total_xform),
                            mat_row1(total_xform),
                            hrow.clip_x,
                        );
                        quads.push(TaggedQuad {
                            page_idx: Some(cslot.page_idx),
                            inst: QuadInstance {
                                dst_rect: [
                                    char_left + cslot.dip_x0,
                                    char_top + cslot.dip_y0,
                                    cslot.dip_w,
                                    cslot.dip_h,
                                ],
                                uv_rect: [cslot.u0, cslot.v0, cslot.du, cslot.dv],
                                xform_row0: r0,
                                xform_row1: r1,
                                sweep,
                                color_mode: [rgb[0], rgb[1], rgb[2], cmode],
                                clip_extra: [-1e6, 1e6, 0.0, feather_mode],
                            },
                        });
                    }
                }
                continue;
            }

            let lift_px = word.lift_em * entry.font_size;
            let word_scale = word.scale.clamp(0.85, 1.35);
            let (word_cx, word_cy) = shared_word_center(&entry.word_geoms, &hrow.row.words, wi);
            let word_xform = if (word_scale - 1.0).abs() > 0.0005 || lift_px.abs() > 0.05 {
                let wx = scale_and_translate_about(
                    word_scale,
                    origin_x + word_cx,
                    hrow.y + word_cy,
                    0.0,
                    lift_px,
                );
                mul_matrix(wx, row_xform)
            } else {
                row_xform
            };
            let (r0, r1) = with_clip_x(mat_row0(word_xform), mat_row1(word_xform), hrow.clip_x);

            for rect in &geom.rects {
                if rect.width <= 0.01 {
                    continue;
                }
                let rect_left = origin_x + rect.left;
                let rect_right = rect_left + rect.width;
                let grad_start_x =
                    rect_left - spec.padding + (band_start_local - rect.offset_in_word);
                let grad_end_x = grad_start_x + spec.fade_width;
                let sweep = make_sweep(
                    grad_start_x,
                    grad_end_x,
                    rect_left,
                    rect_right,
                    lit_a,
                    unlit_a,
                );
                let (ct, cb) = word_rect_vertical_bounds(rect, 0.0, entry.font_size);
                let lx0 = rect.left - if rect.is_line_start { 12.0 } else { 0.0 };
                let lx1 = rect.left + rect.width + if rect.is_line_end { 12.0 } else { 0.0 };
                let uv = main_slot.sub_uv(lx0, ct, lx1, cb, pw, ph);
                quads.push(TaggedQuad {
                    page_idx: Some(main_slot.page_idx),
                    inst: QuadInstance {
                        dst_rect: [origin_x + lx0, hrow.y + ct, lx1 - lx0, cb - ct],
                        uv_rect: uv,
                        xform_row0: r0,
                        xform_row1: r1,
                        sweep,
                        color_mode: [rgb[0], rgb[1], rgb[2], main_mode],
                        clip_extra: [-1e6, 1e6, 0.0, feather_mode],
                    },
                });
            }
        }
    } else {
        let a = (base_alpha * alpha_mul).clamp(0.0, 1.0);
        let (r0, r1) = with_clip_x(mat_row0(row_xform), mat_row1(row_xform), hrow.clip_x);
        quads.push(TaggedQuad {
            page_idx: Some(main_slot.page_idx),
            inst: QuadInstance {
                dst_rect: [
                    origin_x + main_slot.dip_x0,
                    hrow.y + main_slot.dip_y0,
                    main_slot.dip_w,
                    main_slot.dip_h,
                ],
                uv_rect: [main_slot.u0, main_slot.v0, main_slot.du, main_slot.dv],
                xform_row0: r0,
                xform_row1: r1,
                sweep: [0.0, 0.0, a, a],
                color_mode: [rgb[0], rgb[1], rgb[2], main_mode],
                clip_extra: [-1e6, 1e6, 0.0, feather_mode],
            },
        });
    }

    // Optional translation sub-line.
    if let Some(tk) = tkey
        && let (Some(tentry), Some(tslot)) = (
            cache.texts.get(&tk),
            atlas.get(&AtlasKey::DesktopText(tk)).copied(),
        )
    {
        let ta = (hrow.trans_alpha.clamp(0.0, 1.0) * alpha_mul).clamp(0.0, 1.0);
        if ta > 0.005 {
            let t_origin_x = resolve_horiz_origin(
                hrow.align,
                hrow.origin_x,
                hrow.avail_w,
                tentry.width,
                hrow.trans_scroll_x,
                hrow.trans_clip_x,
            );
            let sub_y = hrow.y + entry.main_height + 2.0;
            let t_xform = offset_matrix(Matrix3x2::identity(), 0.0, shadow_dy);
            let (r0, r1) = with_clip_x(mat_row0(t_xform), mat_row1(t_xform), hrow.trans_clip_x);
            let t_feather = if hrow.trans_clip_x.is_some() { 2.0 } else { 0.0 };
            let t_col = if is_shadow {
                shadow.rgb
            } else {
                tint_rgb(text_rgb, [0.96, 0.98, 1.0])
            };
            let t_mode = if tslot.is_color_bgra {
                QUAD_MODE_COLOR_BGRA
            } else {
                QUAD_MODE_MONO_A8
            };
            quads.push(TaggedQuad {
                page_idx: Some(tslot.page_idx),
                inst: QuadInstance {
                    dst_rect: [
                        t_origin_x + tslot.dip_x0,
                        sub_y + tslot.dip_y0,
                        tslot.dip_w,
                        tslot.dip_h,
                    ],
                    uv_rect: [tslot.u0, tslot.v0, tslot.du, tslot.dv],
                    xform_row0: r0,
                    xform_row1: r1,
                    sweep: [0.0, 0.0, ta, ta],
                    color_mode: [t_col[0], t_col[1], t_col[2], t_mode],
                    clip_extra: [-1e6, 1e6, 0.0, t_feather],
                },
            });
        }
    }
}

fn emit_desktop_horiz_bloom(
    cache: &DesktopRenderCache,
    atlas: &super::atlas::RowAtlas,
    quads: &mut Vec<TaggedQuad>,
    playhead_ms: f64,
    hrow: &DesktopHorizRow,
    mkey: u64,
) {
    let Some(entry) = cache.horiz.get(&mkey) else {
        return;
    };
    if !hrow.row.word_timed || entry.word_geoms.len() != hrow.row.words.len() {
        return;
    }
    let Some(masks) = &entry.word_masks else {
        return;
    };
    let Some(main_slot) = atlas.get(&AtlasKey::DesktopText(mkey)).copied() else {
        return;
    };
    let (pw, ph) = atlas.page_size(main_slot.page_idx);
    let main_mode = if main_slot.is_color_bgra {
        QUAD_MODE_COLOR_BGRA
    } else {
        QUAD_MODE_MONO_A8
    };
    let origin_x = resolve_horiz_origin(
        hrow.align,
        hrow.origin_x,
        hrow.avail_w,
        entry.main_width,
        hrow.scroll_x,
        hrow.clip_x,
    );
    let pivot_x = match hrow.align {
        LineAlign::Left => origin_x,
        LineAlign::Center => origin_x + entry.main_width * 0.5,
        LineAlign::Right => origin_x + entry.main_width,
    };
    let pivot_y = hrow.y + entry.main_height * 0.5;
    let row_xform = if (hrow.scale - 1.0).abs() > 0.0005 {
        scale_and_translate_about(hrow.scale, pivot_x, pivot_y, 0.0, 0.0)
    } else {
        Matrix3x2::identity()
    };
    let line_offset =
        ((playhead_ms - entry.line_start_ms) / entry.line_duration_ms).clamp(0.0, 1.0) as f32;
    let feather_mode = if hrow.clip_x.is_some() { 2.0 } else { 0.0 };

    for (wi, geom) in entry.word_geoms.iter().enumerate() {
        let word = &hrow.row.words[wi];
        if geom.is_whitespace || geom.rects.is_empty() || word.glow_alpha <= 0.005 {
            continue;
        }
        let spec = masks.specs[wi];
        let mask_pos = position_at(&masks.keyframes[wi], line_offset);
        let mask_width = spec.total_aspect() * spec.total_width();
        let band_start_local = mask_pos + spec.left_percent() / 100.0 * mask_width;

        if !word.char_emphasis.is_empty() {
            for ce in &word.char_emphasis {
                if ce.glow_alpha <= 0.005 {
                    continue;
                }
                let ckey = (geom.utf16_start + ce.utf16_offset, ce.utf16_len);
                let Some(ce_entry) = entry.char_entries.get(&ckey) else {
                    continue;
                };
                let Some(cslot) =
                    atlas.get(&AtlasKey::DesktopChar(mkey, ckey.0, ckey.1)).copied()
                else {
                    continue;
                };
                let glow_a = (ce.glow_alpha * hrow.alpha * 0.90).clamp(0.0, 1.0);
                if glow_a <= 0.004 {
                    continue;
                }
                let cmode = if cslot.is_color_bgra {
                    QUAD_MODE_COLOR_BGRA
                } else {
                    QUAD_MODE_MONO_A8
                };
                for m in &ce_entry.metrics {
                    if m.width <= 0.01 {
                        continue;
                    }
                    let parent = geom
                        .rects
                        .iter()
                        .find(|r| (r.top - m.top).abs() < 2.0)
                        .unwrap_or(&geom.rects[0]);
                    let char_left = origin_x + m.left;
                    let char_right = char_left + m.width;
                    let char_top = hrow.y + m.top;
                    let char_xform = scale_and_translate_about(
                        ce.scale.clamp(0.95, 1.12),
                        char_left + m.width * 0.5,
                        char_top + m.height * 0.5,
                        ce.shift_x_em * entry.font_size,
                        ce.lift_em * entry.font_size,
                    );
                    let total_xform = mul_matrix(char_xform, row_xform);
                    let grad_start_x = (origin_x + parent.left) - spec.padding
                        + (band_start_local - parent.offset_in_word);
                    let grad_end_x = grad_start_x + spec.fade_width;
                    let sweep =
                        make_sweep(grad_start_x, grad_end_x, char_left, char_right, glow_a, 0.0);
                    let (r0, r1) =
                        with_clip_x(mat_row0(total_xform), mat_row1(total_xform), hrow.clip_x);
                    quads.push(TaggedQuad {
                        page_idx: Some(cslot.page_idx),
                        inst: QuadInstance {
                            dst_rect: [
                                char_left + cslot.dip_x0,
                                char_top + cslot.dip_y0,
                                cslot.dip_w,
                                cslot.dip_h,
                            ],
                            uv_rect: [cslot.u0, cslot.v0, cslot.du, cslot.dv],
                            xform_row0: r0,
                            xform_row1: r1,
                            sweep,
                            color_mode: [1.0, 1.0, 1.0, cmode],
                            clip_extra: [-1e6, 1e6, 0.0, feather_mode],
                        },
                    });
                }
            }
            continue;
        }

        let glow_a = (word.glow_alpha * hrow.alpha * 0.85).clamp(0.0, 1.0);
        if glow_a <= 0.004 {
            continue;
        }
        let lift_px = word.lift_em * entry.font_size;
        let word_scale = word.scale.clamp(0.85, 1.35);
        let (word_cx, word_cy) = shared_word_center(&entry.word_geoms, &hrow.row.words, wi);
        let word_xform = if (word_scale - 1.0).abs() > 0.0005 || lift_px.abs() > 0.05 {
            let wx = scale_and_translate_about(
                word_scale,
                origin_x + word_cx,
                hrow.y + word_cy,
                0.0,
                lift_px,
            );
            mul_matrix(wx, row_xform)
        } else {
            row_xform
        };
        let (r0, r1) = with_clip_x(mat_row0(word_xform), mat_row1(word_xform), hrow.clip_x);
        for rect in &geom.rects {
            if rect.width <= 0.01 {
                continue;
            }
            let rect_left = origin_x + rect.left;
            let rect_right = rect_left + rect.width;
            let grad_start_x =
                rect_left - spec.padding + (band_start_local - rect.offset_in_word);
            let grad_end_x = grad_start_x + spec.fade_width;
            let sweep = make_sweep(grad_start_x, grad_end_x, rect_left, rect_right, glow_a, 0.0);
            let (ct, cb) = word_rect_vertical_bounds(rect, 0.0, entry.font_size);
            let lx0 = rect.left - if rect.is_line_start { 12.0 } else { 0.0 };
            let lx1 = rect.left + rect.width + if rect.is_line_end { 12.0 } else { 0.0 };
            let uv = main_slot.sub_uv(lx0, ct, lx1, cb, pw, ph);
            quads.push(TaggedQuad {
                page_idx: Some(main_slot.page_idx),
                inst: QuadInstance {
                    dst_rect: [origin_x + lx0, hrow.y + ct, lx1 - lx0, cb - ct],
                    uv_rect: uv,
                    xform_row0: r0,
                    xform_row1: r1,
                    sweep,
                    color_mode: [1.0, 1.0, 1.0, main_mode],
                    clip_extra: [-1e6, 1e6, 0.0, feather_mode],
                },
            });
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_desktop_vert_col(
    cache: &DesktopRenderCache,
    atlas: &super::atlas::RowAtlas,
    quads: &mut Vec<TaggedQuad>,
    col: &DesktopVertCol,
    col_keys: &[u64],
    text_rgb: [f32; 3],
    shadow: DesktopShadow,
    is_shadow: bool,
) {
    let base_alpha = col.alpha.clamp(0.0, 1.0);
    if base_alpha <= 0.005 {
        return;
    }
    let clip_x = Some((col.clip_left, col.clip_right));
    let (clip_top, clip_bot, feather_mode) = if col.overflowing {
        (col.vis_top, col.vis_bottom, 3.0)
    } else {
        (-1e6, 1e6, 0.0)
    };
    let shadow_dy = if is_shadow { shadow.offset_y } else { 0.0 };
    let alpha_mul = if is_shadow { shadow.alpha } else { 1.0 };
    let rgb = if is_shadow { shadow.rgb } else { text_rgb };

    for (tok, &tk) in col.tokens.iter().zip(col_keys.iter()) {
        let ea = tok.edge_alpha.clamp(0.0, 1.0);
        if ea <= 0.005 {
            continue;
        }
        let (Some(entry), Some(slot)) = (
            cache.texts.get(&tk),
            atlas.get(&AtlasKey::DesktopText(tk)).copied(),
        ) else {
            continue;
        };
        let mode = if slot.is_color_bgra {
            QUAD_MODE_COLOR_BGRA
        } else {
            QUAD_MODE_MONO_A8
        };
        let lit_a = (base_alpha * ea * alpha_mul).clamp(0.0, 1.0);
        let unlit_a = (col.unlit_alpha.clamp(0.0, base_alpha) * ea * alpha_mul).clamp(0.0, 1.0);
        if lit_a <= 0.004 && unlit_a <= 0.004 {
            continue;
        }

        let origin_x = col.col_cx - entry.width * 0.5;
        let origin_y = tok.cy - entry.height * 0.5;
        let sc = tok.scale.clamp(0.85, 1.35);

        let (xform, sweep) = if tok.rotated {
            let xf = rot90_cw_scale_about(sc, col.col_cx, tok.cy, 0.0, tok.lift_px * 0.45 + shadow_dy);
            let sw = if tok.word_timed {
                let p = tok.sweep_progress.clamp(0.0, 1.0);
                let fade_w = (entry.height * 0.55).max(6.0);
                let g0 = (origin_x - fade_w) + p * (entry.width + fade_w);
                make_sweep(g0, g0 + fade_w, origin_x, origin_x + entry.width, lit_a, unlit_a)
            } else {
                [0.0, 0.0, lit_a, lit_a]
            };
            (xf, sw)
        } else {
            let xf = scale_and_translate_about(
                sc,
                col.col_cx,
                tok.cy,
                0.0,
                tok.lift_px * 0.55 + shadow_dy,
            );
            let sw = if tok.word_timed {
                let p = tok.sweep_progress.clamp(0.0, 1.0);
                if p >= 0.999 {
                    [0.0, 0.0, lit_a, lit_a]
                } else if p <= 0.001 {
                    [0.0, 0.0, unlit_a, unlit_a]
                } else {
                    let fade_h = (entry.height * 0.48).max(4.0);
                    let g0 = (origin_y - fade_h) + p * (entry.height + fade_h);
                    [g0, -1.0 / fade_h, lit_a, unlit_a]
                }
            } else {
                [0.0, 0.0, lit_a, lit_a]
            };
            (xf, sw)
        };

        let (r0, r1) = with_clip_x(mat_row0(xform), mat_row1(xform), clip_x);
        quads.push(TaggedQuad {
            page_idx: Some(slot.page_idx),
            inst: QuadInstance {
                dst_rect: [
                    origin_x + slot.dip_x0,
                    origin_y + slot.dip_y0,
                    slot.dip_w,
                    slot.dip_h,
                ],
                uv_rect: [slot.u0, slot.v0, slot.du, slot.dv],
                xform_row0: r0,
                xform_row1: r1,
                sweep,
                color_mode: [rgb[0], rgb[1], rgb[2], mode],
                clip_extra: [clip_top, clip_bot, 0.0, feather_mode],
            },
        });
    }
}

fn emit_desktop_vert_bloom(
    cache: &DesktopRenderCache,
    atlas: &super::atlas::RowAtlas,
    quads: &mut Vec<TaggedQuad>,
    col: &DesktopVertCol,
    col_keys: &[u64],
) {
    let clip_x = Some((col.clip_left, col.clip_right));
    let (clip_top, clip_bot, feather_mode) = if col.overflowing {
        (col.vis_top, col.vis_bottom, 3.0)
    } else {
        (-1e6, 1e6, 0.0)
    };
    for (tok, &tk) in col.tokens.iter().zip(col_keys.iter()) {
        let glow_a = (tok.glow_alpha * col.alpha * tok.edge_alpha * 0.90).clamp(0.0, 1.0);
        if glow_a <= 0.005 {
            continue;
        }
        let (Some(entry), Some(slot)) = (
            cache.texts.get(&tk),
            atlas.get(&AtlasKey::DesktopText(tk)).copied(),
        ) else {
            continue;
        };
        let mode = if slot.is_color_bgra {
            QUAD_MODE_COLOR_BGRA
        } else {
            QUAD_MODE_MONO_A8
        };
        let origin_x = col.col_cx - entry.width * 0.5;
        let origin_y = tok.cy - entry.height * 0.5;
        let sc = tok.scale.clamp(0.85, 1.35);
        let xform = if tok.rotated {
            rot90_cw_scale_about(sc, col.col_cx, tok.cy, 0.0, tok.lift_px * 0.45)
        } else {
            scale_and_translate_about(sc, col.col_cx, tok.cy, 0.0, tok.lift_px * 0.55)
        };
        let (r0, r1) = with_clip_x(mat_row0(xform), mat_row1(xform), clip_x);
        quads.push(TaggedQuad {
            page_idx: Some(slot.page_idx),
            inst: QuadInstance {
                dst_rect: [
                    origin_x + slot.dip_x0,
                    origin_y + slot.dip_y0,
                    slot.dip_w,
                    slot.dip_h,
                ],
                uv_rect: [slot.u0, slot.v0, slot.du, slot.dv],
                xform_row0: r0,
                xform_row1: r1,
                sweep: [0.0, 0.0, glow_a, glow_a],
                color_mode: [1.0, 1.0, 1.0, mode],
                clip_extra: [clip_top, clip_bot, 0.0, feather_mode],
            },
        });
    }
}

fn emit_desktop_interlude(
    quads: &mut Vec<TaggedQuad>,
    inter: &DesktopInterlude,
    text_rgb: [f32; 3],
    shadow: DesktopShadow,
    is_shadow: bool,
) {
    let r = inter.dot_d * 0.5;
    if r <= 0.25 || inter.opacity <= 0.01 {
        return;
    }
    let span = inter.dot_d * 3.0 + inter.dot_g * 2.0;
    let rgb = if is_shadow { shadow.rgb } else { text_rgb };
    let alpha_mul = if is_shadow { shadow.alpha } else { 1.0 };
    let shadow_dy = if is_shadow { shadow.offset_y } else { 0.0 };

    for (di, &dot_a) in inter.dot_opacities.iter().enumerate() {
        let a = (dot_a * inter.opacity * alpha_mul).clamp(0.0, 1.0);
        if a <= 0.008 {
            continue;
        }
        let step = r + di as f32 * (inter.dot_d + inter.dot_g) - span * 0.5;
        let (cx, cy) = if inter.vertical {
            (inter.cx, inter.cy + step + shadow_dy)
        } else {
            (inter.cx + step, inter.cy + shadow_dy)
        };
        quads.push(TaggedQuad {
            page_idx: None,
            inst: QuadInstance {
                dst_rect: [cx - r, cy - r, inter.dot_d, inter.dot_d],
                uv_rect: [0.0; 4],
                xform_row0: [1.0, 0.0, 0.0, 0.0],
                xform_row1: [0.0, 1.0, 0.0, 0.0],
                sweep: [0.0, 0.0, a, a],
                color_mode: [rgb[0], rgb[1], rgb[2], QUAD_MODE_CIRCLE_DOT],
                clip_extra: [-1e6, 1e6, 0.0, 0.0],
            },
        });
    }
}

#[allow(clippy::too_many_arguments)]
fn emit_desktop_fallback(
    cache: &DesktopRenderCache,
    atlas: &super::atlas::RowAtlas,
    quads: &mut Vec<TaggedQuad>,
    fb: &DesktopFallback,
    fk: u64,
    text_rgb: [f32; 3],
    shadow: DesktopShadow,
    is_shadow: bool,
) {
    let (Some(entry), Some(slot)) = (
        cache.texts.get(&fk),
        atlas.get(&AtlasKey::DesktopText(fk)).copied(),
    ) else {
        return;
    };
    let a = (fb.alpha * if is_shadow { shadow.alpha } else { 1.0 }).clamp(0.0, 1.0);
    if a <= 0.005 {
        return;
    }
    let rgb = if is_shadow { shadow.rgb } else { text_rgb };
    let mode = if slot.is_color_bgra {
        QUAD_MODE_COLOR_BGRA
    } else {
        QUAD_MODE_MONO_A8
    };
    let x = fb.cx - entry.width * 0.5;
    let y = fb.cy - entry.height * 0.5 + if is_shadow { shadow.offset_y } else { 0.0 };
    quads.push(TaggedQuad {
        page_idx: Some(slot.page_idx),
        inst: QuadInstance {
            dst_rect: [x + slot.dip_x0, y + slot.dip_y0, slot.dip_w, slot.dip_h],
            uv_rect: [slot.u0, slot.v0, slot.du, slot.dv],
            xform_row0: [1.0, 0.0, 0.0, 0.0],
            xform_row1: [0.0, 1.0, 0.0, 0.0],
            sweep: [0.0, 0.0, a, a],
            color_mode: [rgb[0], rgb[1], rgb[2], mode],
            clip_extra: [-1e6, 1e6, 0.0, 0.0],
        },
    });
}
