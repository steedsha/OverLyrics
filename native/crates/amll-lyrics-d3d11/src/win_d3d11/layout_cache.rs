//! DirectWrite layout cache: per-row text layouts, word geometry, smoothstep mask
//! keyframes, cached per-char hit-test metrics, cached credits layout, and O(1)
//! row-height cache keyed by `(doc_rev, style_key)`.

use std::collections::HashMap;

use amll_lyrics_core::{
    AmllLine, LineAlign, LyricStyle, MaskKeyframe, MaskSpec, MaskWord, RowRenderState,
    WordRenderState, word_keyframes,
};
use anyhow::{Context, Result};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_STRETCH_NORMAL, DWRITE_FONT_STYLE_NORMAL, DWRITE_FONT_WEIGHT,
    DWRITE_HIT_TEST_METRICS, DWRITE_LINE_SPACING_METHOD_UNIFORM, DWRITE_PARAGRAPH_ALIGNMENT_NEAR,
    DWRITE_TEXT_ALIGNMENT_CENTER, DWRITE_TEXT_ALIGNMENT_LEADING, DWRITE_TEXT_ALIGNMENT_TRAILING,
    DWRITE_WORD_WRAPPING_NO_WRAP, DWRITE_WORD_WRAPPING_WRAP, IDWriteFactory, IDWriteFactory5,
    IDWriteFontCollection, IDWriteFontFallback, IDWriteTextFormat, IDWriteTextFormat1,
    IDWriteTextLayout,
};
use windows::core::{HSTRING, Interface};

use super::fonts::{
    apply_script_typography, apply_script_typography_ex, build_cjk_font_fallback, has_color_emoji,
};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct TextFormatKey {
    family: String,
    weight: u32,
    size_tenths: u32,
    line_height_millis: u32,
    align: LineAlign,
    no_wrap: bool,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(super) struct LayoutStyleKey {
    viewport_w_tenths: u32,
    font_family: String,
    trans_font_family: String,
    font_size_tenths: u32,
    font_weight: u32,
    cjk_font_weight: u32,
    trans_font_size_tenths: u32,
    trans_font_weight: u32,
    roman_font_scale_millis: u32,
    letter_spacing_millis: i32,
    line_height_millis: u32,
    align: LineAlign,
    padding_x_tenths: u32,
    duet_width_millis: u32,
    duet_narrow_all: bool,
    balanced_wrap: bool,
    bg_scale_millis: u32,
    bg_trans_scale_millis: u32,
    trans_gap_tenths: u32,
    show_romanization: bool,
}

impl LayoutStyleKey {
    pub(super) fn from_style(style: &LyricStyle, viewport_w: f32) -> Self {
        Self {
            viewport_w_tenths: (viewport_w.max(1.0) * 10.0).round() as u32,
            font_family: style.font_family.clone(),
            trans_font_family: style.trans_font_family.clone(),
            font_size_tenths: (style.font_size.max(1.0) * 10.0).round() as u32,
            font_weight: style.font_weight,
            cjk_font_weight: style.cjk_font_weight,
            trans_font_size_tenths: (style.trans_font_size.max(1.0) * 10.0).round() as u32,
            trans_font_weight: style.trans_font_weight,
            roman_font_scale_millis: (style.roman_font_scale.clamp(0.25, 1.5) * 1000.0).round()
                as u32,
            letter_spacing_millis: (style.letter_spacing_em * 1000.0).round() as i32,
            line_height_millis: (style.line_height_em.clamp(0.8, 2.5) * 1000.0).round() as u32,
            align: style.align,
            padding_x_tenths: (style.padding_x.max(0.0) * 10.0).round() as u32,
            duet_width_millis: (style.duet_width_fraction.clamp(0.4, 1.0) * 1000.0).round() as u32,
            duet_narrow_all: style.duet_narrow_all,
            balanced_wrap: style.balanced_wrap,
            bg_scale_millis: (style.bg_scale.clamp(0.3, 1.5) * 1000.0).round() as u32,
            bg_trans_scale_millis: (style.bg_trans_scale.clamp(0.3, 1.5) * 1000.0).round() as u32,
            trans_gap_tenths: (style.trans_gap.max(0.0) * 10.0).round() as u32,
            show_romanization: style.show_romanization,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct CachedWordRect {
    pub(super) left: f32,
    pub(super) top: f32,
    pub(super) width: f32,
    pub(super) height: f32,
    /// Cumulative advance width of earlier wrapped segments of this same word.
    pub(super) offset_in_word: f32,
    pub(super) is_line_start: bool,
    pub(super) is_line_end: bool,
    pub(super) is_first_line: bool,
    pub(super) is_last_line: bool,
}

#[derive(Clone, Debug)]
pub(super) struct CachedWordGeom {
    pub(super) is_whitespace: bool,
    pub(super) utf16_start: u32,
    pub(super) start_ms: i64,
    pub(super) end_ms: i64,
    pub(super) rects: Vec<CachedWordRect>,
    pub(super) word_width: f32,
    pub(super) line_height: f32,
    pub(super) center_x: f32,
    pub(super) center_y: f32,
}

pub(super) struct CachedWordMasks {
    fade_width_millis: u32,
    pub(super) specs: Vec<MaskSpec>,
    pub(super) keyframes: Vec<Vec<MaskKeyframe>>,
}

impl CachedWordMasks {
    pub(super) fn build(
        word_geoms: &[CachedWordGeom],
        font_size: f32,
        line_start_ms: f64,
        line_duration_ms: f64,
        word_fade_width: f32,
    ) -> Self {
        let clamped_fade = word_fade_width.clamp(0.05, 3.0);
        let fade_millis = (clamped_fade * 1000.0).round() as u32;
        let padding = font_size;
        let avg_line_h = word_geoms
            .iter()
            .filter_map(|g| g.rects.first().map(|r| r.height))
            .next()
            .unwrap_or(font_size * 1.2)
            .max(1.0);
        let fade_px = (avg_line_h * clamped_fade).max(4.0);
        let mask_words: Vec<MaskWord> = word_geoms
            .iter()
            .map(|g| MaskWord {
                start_ms: g.start_ms,
                end_ms: g.end_ms,
                width: g.word_width,
                padding,
            })
            .collect();
        let line_start_i64 = line_start_ms.round() as i64;
        let mut specs = Vec::with_capacity(word_geoms.len());
        let mut keyframes = Vec::with_capacity(word_geoms.len());
        for (wi, g) in word_geoms.iter().enumerate() {
            let lh = g.line_height.max(1.0);
            let spec = MaskSpec::new(g.word_width, padding, lh, clamped_fade);
            let frames = word_keyframes(
                &mask_words,
                wi,
                fade_px,
                line_start_i64,
                line_duration_ms,
            );
            specs.push(spec);
            keyframes.push(frames);
        }
        Self {
            fade_width_millis: fade_millis,
            specs,
            keyframes,
        }
    }

    pub(super) fn matches_fade(&self, word_fade_width: f32) -> bool {
        let fade_millis = (word_fade_width.clamp(0.05, 3.0) * 1000.0).round() as u32;
        self.fade_width_millis == fade_millis
    }
}

pub(super) struct CachedCharEntry {
    pub(super) layout: IDWriteTextLayout,
    pub(super) metrics: Vec<DWRITE_HIT_TEST_METRICS>,
    pub(super) layout_w: f32,
    pub(super) layout_h: f32,
    pub(super) is_color: bool,
}

pub(super) struct WordSpanInput<'a> {
    pub(super) text: &'a str,
    pub(super) start_ms: i64,
    pub(super) end_ms: i64,
}

pub(super) struct CachedRowLayout {
    pub(super) main_text: String,
    main_wide: Vec<u16>,
    pub(super) translation: String,
    pub(super) romanization: String,
    pub(super) is_bg: bool,
    pub(super) is_duet: bool,
    pub(super) line_start_ms: f64,
    pub(super) line_duration_ms: f64,
    pub(super) font_size: f32,
    pub(super) max_w: f32,
    pub(super) main_offset_x: f32,
    pub(super) main_layout: IDWriteTextLayout,
    pub(super) main_tight_x0: f32,
    pub(super) main_tight_x1: f32,
    pub(super) main_height: f32,
    pub(super) main_is_color: bool,
    char_fmt: IDWriteTextFormat,
    /// Lazily populated single-character layouts + cached hit-test metrics (zero per-frame COM calls).
    pub(super) char_entries: HashMap<(u32, u32), CachedCharEntry>,
    pub(super) trans_layout: Option<IDWriteTextLayout>,
    pub(super) trans_tight_x0: f32,
    pub(super) trans_tight_x1: f32,
    pub(super) trans_height: f32,
    pub(super) trans_is_color: bool,
    pub(super) roma_layout: Option<IDWriteTextLayout>,
    pub(super) roma_tight_x0: f32,
    pub(super) roma_tight_x1: f32,
    pub(super) roma_height: f32,
    pub(super) roma_is_color: bool,
    pub(super) total_height: f32,
    pub(super) word_geoms: Vec<CachedWordGeom>,
    pub(super) word_masks: Option<CachedWordMasks>,
}

impl CachedRowLayout {
    pub(super) fn matches_amll(&self, line: &AmllLine) -> bool {
        if self.is_bg != line.is_bg
            || self.is_duet != line.is_duet
            || self.translation != line.translated_lyric
            || self.romanization != line.roman_lyric
            || self.word_geoms.len() != line.words.len()
        {
            return false;
        }
        let mut rem = self.main_text.as_str();
        for w in &line.words {
            let Some(rest) = rem.strip_prefix(w.word.as_str()) else {
                return false;
            };
            rem = rest;
        }
        rem.is_empty()
    }

    pub(super) fn matches_row(&self, row: &RowRenderState) -> bool {
        if self.is_bg != row.is_bg
            || self.is_duet != row.is_duet
            || self.translation != row.translation
            || self.romanization != row.romanization
            || self.word_geoms.len() != row.words.len()
        {
            return false;
        }
        words_match_str(&row.words, &self.main_text)
    }

    pub(super) fn ensure_char_entry(
        &mut self,
        dwrite_factory: &IDWriteFactory,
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

    pub(super) fn effective_height(&self, show_translation: bool, trans_gap: f32) -> f32 {
        let mut h = self.main_height;
        if show_translation && self.trans_layout.is_some() {
            h += trans_gap + self.trans_height;
        }
        if self.roma_layout.is_some() {
            h += trans_gap * 0.6 + self.roma_height;
        }
        h
    }

    pub(super) fn ensure_word_masks(&mut self, word_fade_width: f32) -> &CachedWordMasks {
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

pub(super) struct CachedCredits {
    pub(super) key_hash: u64,
    pub(super) text: String,
    pub(super) layout: IDWriteTextLayout,
    pub(super) tight_x0: f32,
    pub(super) tight_x1: f32,
    pub(super) height: f32,
    pub(super) is_color: bool,
}

pub(super) struct LayoutCache {
    pub(super) style_key: Option<LayoutStyleKey>,
    formats: HashMap<TextFormatKey, IDWriteTextFormat>,
    pub(super) rows: Vec<Option<CachedRowLayout>>,
    pub(super) rebuilds: usize,
    pub(super) doc_rev_bound: Option<u64>,
    pub(super) cached_heights_show_trans: Option<bool>,
    pub(super) cached_heights: Vec<f32>,
    pub(super) credits: Option<CachedCredits>,
    pub(super) font_collection: Option<IDWriteFontCollection>,
    pub(super) font_fallback: Option<IDWriteFontFallback>,
    cjk_fallback_family: String,
}

impl LayoutCache {
    pub(super) fn new(
        font_collection: Option<IDWriteFontCollection>,
        font_fallback: Option<IDWriteFontFallback>,
    ) -> Self {
        Self {
            style_key: None,
            formats: HashMap::new(),
            rows: Vec::new(),
            rebuilds: 0,
            doc_rev_bound: None,
            cached_heights_show_trans: None,
            cached_heights: Vec::new(),
            credits: None,
            font_collection,
            font_fallback,
            cjk_fallback_family: "微软雅黑".to_string(),
        }
    }

    /// Returns `true` if style/viewport changed and cached row layouts were invalidated.
    pub(super) fn sync_style(
        &mut self,
        dwrite_factory: &IDWriteFactory,
        style: &LyricStyle,
        viewport_w: f32,
    ) -> bool {
        let mut invalidated = false;
        if self.cjk_fallback_family != style.trans_font_family {
            if let Ok(factory5) = dwrite_factory.cast::<IDWriteFactory5>() {
                self.font_fallback = build_cjk_font_fallback(
                    &factory5,
                    self.font_collection.as_ref(),
                    &style.trans_font_family,
                );
            }
            self.cjk_fallback_family = style.trans_font_family.clone();
            self.formats.clear();
            self.rows.clear();
            self.credits = None;
            self.doc_rev_bound = None;
            self.cached_heights.clear();
            self.style_key = None;
            invalidated = true;
        }
        let key = LayoutStyleKey::from_style(style, viewport_w);
        if self.style_key.as_ref() != Some(&key) {
            self.rows.clear();
            self.credits = None;
            self.doc_rev_bound = None;
            self.cached_heights_show_trans = None;
            self.cached_heights.clear();
            self.style_key = Some(key);
            invalidated = true;
        }
        invalidated
    }

    pub(super) fn clear(&mut self) {
        self.style_key = None;
        self.rows.clear();
        self.formats.clear();
        self.credits = None;
        self.doc_rev_bound = None;
        self.cached_heights_show_trans = None;
        self.cached_heights.clear();
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn get_or_create_format(
        &mut self,
        dwrite_factory: &IDWriteFactory,
        family: &str,
        weight: u32,
        size: f32,
        line_height_em: f32,
        align: LineAlign,
    ) -> Result<IDWriteTextFormat> {
        self.get_or_create_format_inner(
            dwrite_factory,
            family,
            weight,
            size,
            line_height_em,
            align,
            false,
        )
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn get_or_create_format_nowrap(
        &mut self,
        dwrite_factory: &IDWriteFactory,
        family: &str,
        weight: u32,
        size: f32,
        line_height_em: f32,
        align: LineAlign,
    ) -> Result<IDWriteTextFormat> {
        self.get_or_create_format_inner(
            dwrite_factory,
            family,
            weight,
            size,
            line_height_em,
            align,
            true,
        )
    }

    #[allow(clippy::too_many_arguments)]
    fn get_or_create_format_inner(
        &mut self,
        dwrite_factory: &IDWriteFactory,
        family: &str,
        weight: u32,
        size: f32,
        line_height_em: f32,
        align: LineAlign,
        no_wrap: bool,
    ) -> Result<IDWriteTextFormat> {
        let key = TextFormatKey {
            family: family.to_string(),
            weight,
            size_tenths: (size.max(1.0) * 10.0).round() as u32,
            line_height_millis: (line_height_em.clamp(0.8, 2.5) * 1000.0).round() as u32,
            align,
            no_wrap,
        };
        if let Some(fmt) = self.formats.get(&key) {
            return Ok(fmt.clone());
        }
        let family_h = HSTRING::from(family);
        let locale = HSTRING::from("en-us");
        // Use classic DWRITE_FONT_WEIGHT matching so intermediate weights (e.g. 650)
        // resolve discrete CJK bold faces (700) identically to GPUI instead of snapping
        // down to 500 under IDWriteFactory6 axis matching.
        let fmt: IDWriteTextFormat = unsafe {
            dwrite_factory.CreateTextFormat(
                &family_h,
                self.font_collection.as_ref(),
                DWRITE_FONT_WEIGHT(weight.clamp(100, 950) as i32),
                DWRITE_FONT_STYLE_NORMAL,
                DWRITE_FONT_STRETCH_NORMAL,
                size,
                &locale,
            )
        }
        .context("CreateTextFormat")?;
        unsafe {
            if let Some(fb) = &self.font_fallback
                && let Ok(fmt1) = fmt.cast::<IDWriteTextFormat1>()
            {
                let _ = fmt1.SetFontFallback(fb);
            }
            fmt.SetWordWrapping(if no_wrap {
                DWRITE_WORD_WRAPPING_NO_WRAP
            } else {
                DWRITE_WORD_WRAPPING_WRAP
            })?;
            fmt.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)?;
            fmt.SetTextAlignment(match align {
                LineAlign::Left => DWRITE_TEXT_ALIGNMENT_LEADING,
                LineAlign::Center => DWRITE_TEXT_ALIGNMENT_CENTER,
                LineAlign::Right => DWRITE_TEXT_ALIGNMENT_TRAILING,
            })?;
            let line_spacing = (size * line_height_em.clamp(0.9, 2.2)).max(size);
            let baseline = line_spacing * 0.78;
            fmt.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, line_spacing, baseline)?;
        }
        if self.formats.len() > 64 {
            self.formats.clear();
        }
        self.formats.insert(key, fmt.clone());
        Ok(fmt)
    }

    pub(super) fn ensure_credits(
        &mut self,
        dwrite_factory: &IDWriteFactory,
        raw_credits: &str,
        style: &LyricStyle,
        viewport_w: f32,
    ) -> Result<Option<&CachedCredits>> {
        let trimmed = raw_credits.trim();
        if trimmed.is_empty() {
            self.credits = None;
            return Ok(None);
        }
        let ctext = if !style.credits_prefix.is_empty()
            && !trimmed.starts_with(&style.credits_prefix)
        {
            format!("{}{}", style.credits_prefix, trimmed)
        } else {
            trimmed.to_string()
        };
        let key_hash = fnv1a_str(&ctext)
            ^ ((viewport_w.to_bits() as u64).rotate_left(17))
            ^ ((style.trans_font_size.to_bits() as u64).rotate_left(7));
        if self
            .credits
            .as_ref()
            .is_some_and(|c| c.key_hash == key_hash && c.text == ctext)
        {
            return Ok(self.credits.as_ref());
        }
        let credits_size = (style.trans_font_size * 0.82).clamp(12.0, 22.0);
        let usable_w = (viewport_w - style.padding_x * 2.0).max(160.0);
        let cfmt = self.get_or_create_format(
            dwrite_factory,
            &style.trans_font_family,
            style.trans_font_weight,
            credits_size,
            1.35,
            style.align,
        )?;
        let wide: Vec<u16> = ctext.encode_utf16().collect();
        let layout: IDWriteTextLayout = unsafe {
            dwrite_factory.CreateTextLayout(&wide, &cfmt, usable_w, 256.0)
        }
        .context("CreateTextLayout(credits)")?;
        apply_script_typography_ex(
            &layout,
            &ctext,
            credits_size,
            style,
            &style.trans_font_family,
            false,
        );
        let mut cm = Default::default();
        unsafe { layout.GetMetrics(&mut cm)? };
        let tight_x0 = cm.left.floor().max(0.0);
        let tight_x1 = (cm.left + cm.widthIncludingTrailingWhitespace.max(cm.width))
            .ceil()
            .clamp(tight_x0 + 1.0, usable_w);
        let is_color = has_color_emoji(&ctext);
        self.credits = Some(CachedCredits {
            key_hash,
            text: ctext,
            layout,
            tight_x0,
            tight_x1,
            height: cm.height.max(1.0),
            is_color,
        });
        Ok(self.credits.as_ref())
    }

    #[allow(clippy::too_many_arguments)]
    fn build_row_layout(
        &mut self,
        dwrite_factory: &IDWriteFactory,
        style: &LyricStyle,
        viewport_w: f32,
        words: &[WordSpanInput<'_>],
        line_start_ms: f64,
        line_end_ms: f64,
        translation: String,
        romanization: String,
        is_bg: bool,
        is_duet: bool,
    ) -> Result<CachedRowLayout> {
        let usable_w = (viewport_w - style.padding_x * 2.0).max(160.0);
        let max_w = if is_duet || style.duet_narrow_all {
            usable_w * style.duet_width_fraction
        } else {
            usable_w
        };
        let base_scale = if is_bg { style.bg_scale } else { 1.0 };
        let font_size = (style.font_size * base_scale).max(12.0);
        let main_text: String = words.iter().map(|w| w.text).collect();

        let row_align = resolve_row_align(style.align, is_duet);
        let main_fmt = self.get_or_create_format(
            dwrite_factory,
            &style.font_family,
            style.font_weight,
            font_size,
            style.line_height_em,
            row_align,
        )?;
        let char_fmt = if row_align != LineAlign::Left {
            self.get_or_create_format(
                dwrite_factory,
                &style.font_family,
                style.font_weight,
                font_size,
                style.line_height_em,
                LineAlign::Left,
            )?
        } else {
            main_fmt.clone()
        };
        let wide: Vec<u16> = main_text.encode_utf16().collect();
        let main_layout: IDWriteTextLayout = unsafe {
            dwrite_factory.CreateTextLayout(&wide, &main_fmt, max_w, 4096.0)
        }
        .context("CreateTextLayout(main)")?;
        apply_script_typography(&main_layout, &main_text, font_size, style);
        let mut main_metrics = Default::default();
        unsafe { main_layout.GetMetrics(&mut main_metrics)? };
        let mut main_offset_x = 0.0_f32;
        let mut layout_box_w = max_w;
        if style.balanced_wrap && main_metrics.lineCount >= 2 {
            let target_lines = main_metrics.lineCount;
            let mut lo = (max_w * 0.45).max(80.0);
            let mut hi = max_w;
            for _ in 0..6 {
                let mid = (lo + hi) * 0.5;
                let mut probe = Default::default();
                let ok = unsafe {
                    main_layout.SetMaxWidth(mid).is_ok()
                        && main_layout.GetMetrics(&mut probe).is_ok()
                        && probe.lineCount <= target_lines
                };
                if ok {
                    hi = mid;
                } else {
                    lo = mid;
                }
            }
            let balanced_w = (hi + 2.0).min(max_w);
            layout_box_w = balanced_w;
            unsafe {
                let _ = main_layout.SetMaxWidth(balanced_w);
                main_layout.GetMetrics(&mut main_metrics)?;
            }
            main_offset_x = match row_align {
                LineAlign::Left => 0.0,
                LineAlign::Center => (max_w - balanced_w) * 0.5,
                LineAlign::Right => max_w - balanced_w,
            };
        }
        let main_height = main_metrics.height.max(1.0);
        let word_geoms = extract_word_geoms(&main_layout, words, font_size)?;

        // Tight horizontal box containing both DWrite metrics and every extracted word rect.
        let mut main_tight_x0 = main_metrics.left.floor().max(0.0);
        let mut main_tight_x1 = (main_metrics.left
            + main_metrics
                .widthIncludingTrailingWhitespace
                .max(main_metrics.width))
        .ceil()
        .min(layout_box_w);
        for g in &word_geoms {
            for r in &g.rects {
                if r.width > 0.01 {
                    main_tight_x0 = main_tight_x0.min(r.left.floor());
                    main_tight_x1 = main_tight_x1.max((r.left + r.width).ceil());
                }
            }
        }
        if main_tight_x1 <= main_tight_x0 {
            main_tight_x0 = 0.0;
            main_tight_x1 = layout_box_w.max(1.0);
        }

        let max_word_end = words
            .iter()
            .map(|w| w.end_ms as f64)
            .fold(line_end_ms, f64::max);
        let line_duration_ms = (max_word_end - line_start_ms).max(1.0);
        let main_is_color = has_color_emoji(&main_text);

        let mut total_height = main_height;

        let mut trans_layout = None;
        let mut trans_tight_x0 = 0.0_f32;
        let mut trans_tight_x1 = 0.0_f32;
        let mut trans_height = 0.0_f32;
        let mut trans_is_color = false;
        // Always shape translation text when present so toggling `show_translation`
        // animates smoothly without rebuilding DirectWrite layouts or flashing out.
        if !translation.trim().is_empty() {
            let trans_scale = if is_bg { style.bg_trans_scale } else { 1.0 };
            let trans_size = (style.trans_font_size * trans_scale).max(11.0);
            let trans_fmt = self.get_or_create_format(
                dwrite_factory,
                &style.trans_font_family,
                style.trans_font_weight,
                trans_size,
                1.24,
                row_align,
            )?;
            let twide: Vec<u16> = translation.encode_utf16().collect();
            let tlayout: IDWriteTextLayout = unsafe {
                dwrite_factory.CreateTextLayout(&twide, &trans_fmt, max_w, 2048.0)
            }
            .context("CreateTextLayout(trans)")?;
            apply_script_typography_ex(
                &tlayout,
                &translation,
                trans_size,
                style,
                &style.trans_font_family,
                false,
            );
            let mut tmetrics = Default::default();
            unsafe { tlayout.GetMetrics(&mut tmetrics)? };
            trans_height = tmetrics.height.max(1.0);
            trans_tight_x0 = tmetrics.left.floor().max(0.0);
            trans_tight_x1 = (tmetrics.left
                + tmetrics
                    .widthIncludingTrailingWhitespace
                    .max(tmetrics.width))
            .ceil()
            .clamp(trans_tight_x0 + 1.0, max_w);
            trans_is_color = has_color_emoji(&translation);
            if style.show_translation {
                total_height += style.trans_gap + trans_height;
            }
            trans_layout = Some(tlayout);
        }

        let mut roma_layout = None;
        let mut roma_tight_x0 = 0.0_f32;
        let mut roma_tight_x1 = 0.0_f32;
        let mut roma_height = 0.0_f32;
        let mut roma_is_color = false;
        if style.show_romanization && !romanization.trim().is_empty() {
            let roma_size = (style.font_size * style.roman_font_scale * base_scale).max(10.0);
            let roma_fmt = self.get_or_create_format(
                dwrite_factory,
                &style.font_family,
                style.trans_font_weight,
                roma_size,
                1.24,
                row_align,
            )?;
            let rwide: Vec<u16> = romanization.encode_utf16().collect();
            let rlayout: IDWriteTextLayout = unsafe {
                dwrite_factory.CreateTextLayout(&rwide, &roma_fmt, max_w, 2048.0)
            }
            .context("CreateTextLayout(roma)")?;
            apply_script_typography_ex(
                &rlayout,
                &romanization,
                roma_size,
                style,
                &style.font_family,
                false,
            );
            let mut rmetrics = Default::default();
            unsafe { rlayout.GetMetrics(&mut rmetrics)? };
            roma_height = rmetrics.height.max(1.0);
            roma_tight_x0 = rmetrics.left.floor().max(0.0);
            roma_tight_x1 = (rmetrics.left
                + rmetrics
                    .widthIncludingTrailingWhitespace
                    .max(rmetrics.width))
            .ceil()
            .clamp(roma_tight_x0 + 1.0, max_w);
            roma_is_color = has_color_emoji(&romanization);
            total_height += style.trans_gap * 0.6 + roma_height;
            roma_layout = Some(rlayout);
        }

        self.rebuilds += 1;
        Ok(CachedRowLayout {
            main_text,
            main_wide: wide,
            translation,
            romanization,
            is_bg,
            is_duet,
            line_start_ms,
            line_duration_ms,
            font_size,
            max_w,
            main_offset_x,
            main_layout,
            main_tight_x0,
            main_tight_x1,
            main_height,
            main_is_color,
            char_fmt,
            char_entries: HashMap::new(),
            trans_layout,
            trans_tight_x0,
            trans_tight_x1,
            trans_height,
            trans_is_color,
            roma_layout,
            roma_tight_x0,
            roma_tight_x1,
            roma_height,
            roma_is_color,
            total_height,
            word_geoms,
            word_masks: None,
        })
    }

    pub(super) fn ensure_amll_row(
        &mut self,
        dwrite_factory: &IDWriteFactory,
        index: usize,
        line: &AmllLine,
        style: &LyricStyle,
        viewport_w: f32,
    ) -> Result<&mut CachedRowLayout> {
        if self.rows.len() <= index {
            self.rows.resize_with(index + 1, || None);
        }
        let hit = self.rows[index]
            .as_ref()
            .is_some_and(|c| c.matches_amll(line));
        if !hit {
            let spans: Vec<WordSpanInput<'_>> = line
                .words
                .iter()
                .map(|w| WordSpanInput {
                    text: w.word.as_str(),
                    start_ms: w.start_time,
                    end_ms: w.end_time,
                })
                .collect();
            let built = self.build_row_layout(
                dwrite_factory,
                style,
                viewport_w,
                &spans,
                line.start_time,
                line.end_time,
                line.translated_lyric.clone(),
                line.roman_lyric.clone(),
                line.is_bg,
                line.is_duet,
            )?;
            self.rows[index] = Some(built);
        }
        let cached = self.rows[index].as_mut().expect("just populated");
        cached.total_height = cached.effective_height(style.show_translation, style.trans_gap);
        Ok(cached)
    }

    pub(super) fn ensure_render_row(
        &mut self,
        dwrite_factory: &IDWriteFactory,
        row: &RowRenderState,
        frame_doc_rev: u64,
        style: &LyricStyle,
        viewport_w: f32,
    ) -> Result<&mut CachedRowLayout> {
        let index = row.index;
        if self.rows.len() <= index {
            self.rows.resize_with(index + 1, || None);
        }
        // O(1) fast path when `doc_rev` matches and row is already cached.
        let fast_hit = frame_doc_rev != 0
            && self.doc_rev_bound == Some(frame_doc_rev)
            && self.rows[index].is_some();
        let hit = fast_hit
            || self.rows[index]
                .as_ref()
                .is_some_and(|c| c.matches_row(row));
        if !hit {
            let spans: Vec<WordSpanInput<'_>> = row
                .words
                .iter()
                .map(|w| WordSpanInput {
                    text: w.text.as_str(),
                    start_ms: w.start_ms,
                    end_ms: w.end_ms,
                })
                .collect();
            let built = self.build_row_layout(
                dwrite_factory,
                style,
                viewport_w,
                &spans,
                row.start_ms,
                row.end_ms,
                row.translation.clone(),
                row.romanization.clone(),
                row.is_bg,
                row.is_duet,
            )?;
            self.rows[index] = Some(built);
        }
        let cached = self.rows[index].as_mut().expect("just populated");
        cached.total_height = cached.effective_height(style.show_translation, style.trans_gap);
        Ok(cached)
    }
}

pub(super) unsafe fn hit_test_range(
    layout: &IDWriteTextLayout,
    utf16_start: u32,
    utf16_len: u32,
) -> Result<Vec<DWRITE_HIT_TEST_METRICS>> {
    if utf16_len == 0 {
        return Ok(Vec::new());
    }
    let mut buf = vec![DWRITE_HIT_TEST_METRICS::default(); 4];
    let mut actual = 0u32;
    let first = unsafe {
        layout.HitTestTextRange(
            utf16_start,
            utf16_len,
            0.0,
            0.0,
            Some(buf.as_mut_slice()),
            &mut actual,
        )
    };
    if first.is_err() && actual as usize > buf.len() {
        buf.resize(actual as usize, DWRITE_HIT_TEST_METRICS::default());
        unsafe {
            layout
                .HitTestTextRange(
                    utf16_start,
                    utf16_len,
                    0.0,
                    0.0,
                    Some(buf.as_mut_slice()),
                    &mut actual,
                )
                .context("HitTestTextRange(retry)")?;
        }
    } else {
        first.context("HitTestTextRange")?;
    }
    buf.truncate(actual as usize);
    Ok(buf)
}

pub(super) fn extract_word_geoms(
    layout: &IDWriteTextLayout,
    words: &[WordSpanInput<'_>],
    font_size: f32,
) -> Result<Vec<CachedWordGeom>> {
    let mut geoms = Vec::with_capacity(words.len());
    let mut utf16_pos = 0u32;

    for w in words {
        let word_utf16_start = utf16_pos;
        let utf16_len = w.text.encode_utf16().count() as u32;
        let is_whitespace = w.text.trim().is_empty();
        let metrics = unsafe { hit_test_range(layout, utf16_pos, utf16_len)? };
        utf16_pos += utf16_len;

        let mut rects = Vec::with_capacity(metrics.len());
        let mut offset_in_word = 0.0_f32;
        let mut min_x = f32::INFINITY;
        let mut max_x = f32::NEG_INFINITY;
        let mut min_y = f32::INFINITY;
        let mut max_y = f32::NEG_INFINITY;
        let mut line_height = font_size * 1.2;

        for m in metrics {
            let rw = m.width.max(0.0);
            let rh = m.height.max(1.0);
            if rects.is_empty() {
                line_height = rh;
            }
            min_x = min_x.min(m.left);
            max_x = max_x.max(m.left + rw);
            min_y = min_y.min(m.top);
            max_y = max_y.max(m.top + rh);
            rects.push(CachedWordRect {
                left: m.left,
                top: m.top,
                width: rw,
                height: rh,
                offset_in_word,
                is_line_start: false,
                is_line_end: false,
                is_first_line: true,
                is_last_line: true,
            });
            offset_in_word += rw;
        }

        let (center_x, center_y) = if min_x.is_finite() {
            ((min_x + max_x) * 0.5, (min_y + max_y) * 0.5)
        } else {
            (0.0, font_size * 0.5)
        };

        geoms.push(CachedWordGeom {
            is_whitespace,
            utf16_start: word_utf16_start,
            start_ms: w.start_ms,
            end_ms: w.end_ms,
            rects,
            word_width: offset_in_word,
            line_height,
            center_x,
            center_y,
        });
    }

    let mut visual_lines: Vec<(f32, f32, f32, f32)> = Vec::new();
    for g in &geoms {
        for r in &g.rects {
            if r.width <= 0.01 {
                continue;
            }
            let right = r.left + r.width;
            let bottom = r.top + r.height;
            if let Some(line) = visual_lines
                .iter_mut()
                .find(|(top, _, _, _)| (r.top - *top).abs() < 2.0)
            {
                line.1 = line.1.max(bottom);
                line.2 = line.2.min(r.left);
                line.3 = line.3.max(right);
            } else {
                visual_lines.push((r.top, bottom, r.left, right));
            }
        }
    }
    let min_line_top = visual_lines
        .iter()
        .map(|l| l.0)
        .fold(f32::INFINITY, f32::min);
    let max_line_bottom = visual_lines
        .iter()
        .map(|l| l.1)
        .fold(f32::NEG_INFINITY, f32::max);
    for g in &mut geoms {
        for r in &mut g.rects {
            if let Some(&(top, bottom, min_l, max_r)) = visual_lines
                .iter()
                .find(|(top, _, _, _)| (r.top - *top).abs() < 2.0)
            {
                r.is_line_start = r.left <= min_l + 0.5;
                r.is_line_end = r.left + r.width >= max_r - 0.5;
                r.is_first_line = (top - min_line_top).abs() < 2.0;
                r.is_last_line = (bottom - max_line_bottom).abs() < 2.0;
            }
        }
    }

    Ok(geoms)
}

fn words_match_str(words: &[WordRenderState], expected: &str) -> bool {
    let mut rem = expected;
    for w in words {
        let Some(rest) = rem.strip_prefix(w.text.as_str()) else {
            return false;
        };
        rem = rest;
    }
    rem.is_empty()
}

pub(super) fn resolve_row_align(align: LineAlign, is_duet: bool) -> LineAlign {
    if !is_duet {
        return align;
    }
    match align {
        LineAlign::Left | LineAlign::Center => LineAlign::Right,
        LineAlign::Right => LineAlign::Left,
    }
}

pub(super) fn row_origin_x(align: LineAlign, vw: f32, padding_x: f32, max_w: f32) -> f32 {
    match align {
        LineAlign::Left => padding_x,
        LineAlign::Center => ((vw - max_w) * 0.5).max(padding_x),
        LineAlign::Right => vw - padding_x - max_w,
    }
}

pub(super) fn row_pivot_x(align: LineAlign, origin_x: f32, max_w: f32) -> f32 {
    match align {
        LineAlign::Left => origin_x,
        LineAlign::Center => origin_x + max_w * 0.5,
        LineAlign::Right => origin_x + max_w,
    }
}

/// Non-overlapping vertical clip bounds for wrapped visual lines (non-first lines keep `top_pad = 0.0`).
pub(super) fn word_rect_vertical_bounds(
    rect: &CachedWordRect,
    row_y: f32,
    font_size: f32,
) -> (f32, f32) {
    let rect_top = row_y + rect.top;
    let rect_bottom = rect_top + rect.height;
    let top_pad = if rect.is_first_line { font_size * 0.45 } else { 0.0 };
    let bottom_pad = if rect.is_last_line { font_size * 0.45 } else { 0.0 };
    (rect_top - top_pad, rect_bottom + bottom_pad)
}

pub(super) fn shared_word_center(
    geoms: &[CachedWordGeom],
    words: &[WordRenderState],
    idx: usize,
) -> (f32, f32) {
    let g = &geoms[idx];
    let Some(base_rect) = g.rects.first() else {
        return (g.center_x, g.center_y);
    };
    let w = &words[idx];
    let mut lo = idx;
    while lo > 0 {
        let prev_w = &words[lo - 1];
        let prev_g = &geoms[lo - 1];
        let same_group = (prev_w.scale - w.scale).abs() < 1e-4
            && (prev_w.lift_em - w.lift_em).abs() < 1e-4
            && !prev_w.text.chars().last().is_some_and(char::is_whitespace)
            && prev_g
                .rects
                .last()
                .is_some_and(|r| (r.top - base_rect.top).abs() < 4.0);
        if !same_group {
            break;
        }
        lo -= 1;
    }
    let mut hi = idx;
    while hi + 1 < words.len() {
        let cur_w = &words[hi];
        let next_w = &words[hi + 1];
        let next_g = &geoms[hi + 1];
        let same_group = (next_w.scale - w.scale).abs() < 1e-4
            && (next_w.lift_em - w.lift_em).abs() < 1e-4
            && !cur_w.text.chars().last().is_some_and(char::is_whitespace)
            && next_g
                .rects
                .first()
                .is_some_and(|r| (r.top - base_rect.top).abs() < 4.0);
        if !same_group {
            break;
        }
        hi += 1;
    }
    let mut min_x = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for geom in &geoms[lo..=hi] {
        for r in &geom.rects {
            if (r.top - base_rect.top).abs() < 4.0 {
                min_x = min_x.min(r.left);
                max_x = max_x.max(r.left + r.width);
                min_y = min_y.min(r.top);
                max_y = max_y.max(r.top + r.height);
            }
        }
    }
    if min_x.is_finite() && max_x.is_finite() {
        ((min_x + max_x) * 0.5, (min_y + max_y) * 0.5)
    } else {
        (g.center_x, g.center_y)
    }
}

pub(super) fn fnv1a_str(s: &str) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in s.as_bytes() {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    h
}
