//! Standalone AMLL lyric styling and motion tuning parameters.
//!
//! Decoupled from OverLyrics's full window `Display` config so the animation
//! sandbox can evolve independently and map cleanly back when integrating.

use crate::scroll::SpringParams;

/// Overall spring character preset.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SpringFeel {
    Soft,
    Standard,
    Lively,
}

impl SpringFeel {
    pub fn next(self) -> Self {
        match self {
            Self::Soft => Self::Standard,
            Self::Standard => Self::Lively,
            Self::Lively => Self::Soft,
        }
    }

    pub fn scales(self) -> (f64, f64) {
        match self {
            Self::Soft => (0.62, 1.45),
            Self::Standard => (1.0, 1.0),
            Self::Lively => (1.5, 0.72),
        }
    }

    pub fn mass(self) -> f64 {
        match self {
            Self::Soft => 0.99,
            Self::Standard | Self::Lively => 0.90,
        }
    }

    pub fn base_params(self) -> SpringParams {
        let (s, d) = self.scales();
        SpringParams {
            stiffness: 90.0 * s,
            damping: 15.0 * d,
            mass: self.mass(),
            soft: false,
        }
    }
}

/// Optical DirectWrite font softness/crispness preset calibrated for light text on dark backgrounds.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum FontCrispness {
    /// Softer macOS-like dark-mode grayscale anti-aliasing (`gamma=1.65, contrast=0.20`).
    Soft,
    /// Apple Music balanced optical edge (`gamma=1.85, contrast=0.35`).
    Balanced,
    /// Extra-crisp high-contrast edge ideal for 1080p / low-DPI displays (`gamma=2.00, contrast=0.55`).
    Crisp,
}

impl FontCrispness {
    pub fn next(self) -> Self {
        match self {
            Self::Soft => Self::Balanced,
            Self::Balanced => Self::Crisp,
            Self::Crisp => Self::Soft,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Soft => "Soft",
            Self::Balanced => "Balanced",
            Self::Crisp => "Crisp",
        }
    }

    /// Returns `(gamma, enhanced_contrast)` for `IDWriteFactory::CreateCustomRenderingParams`.
    pub fn dwrite_params(self) -> (f32, f32) {
        match self {
            Self::Soft => (1.65, 0.20),
            Self::Balanced => (1.85, 0.35),
            Self::Crisp => (2.00, 0.55),
        }
    }
}

/// Horizontal alignment for main lyric rows (duet rows mirror across the viewport).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LineAlign {
    #[default]
    Left,
    Center,
    Right,
}

/// Visual typography and layout configuration for AMLL lyrics.
#[derive(Clone, Debug, PartialEq)]
pub struct LyricStyle {
    pub font_family: String,
    pub trans_font_family: String,
    pub font_size: f32,
    pub font_weight: u32,
    /// Native weight used for CJK main-line runs so static Medium fonts (`500`) never get
    /// smeared by DirectWrite synthetic bolding (`DWRITE_FONT_SIMULATIONS_BOLD`).
    pub cjk_font_weight: u32,
    pub trans_font_size: f32,
    pub trans_font_weight: u32,
    /// Optical letter-spacing (in `em`) applied to Latin display main lyrics (negative = tighter).
    pub letter_spacing_em: f32,
    /// DirectWrite grayscale gamma & contrast profile controlling glyph edge softness/crispness.
    pub font_crispness: FontCrispness,
    /// Horizontal alignment for standard (non-duet) rows.
    pub align: LineAlign,
    /// Base ink color in linear/sRGB `[0.0..1.0]` (default white `[1.0, 1.0, 1.0]`; set dark ink for Light themes).
    pub text_rgb: [f32; 3],
    /// Optional soft ambient shadow behind white lyrics on bright seamless stages,
    /// `[r, g, b, alpha]` in `0.0..=1.0` (`alpha <= 0.005` disables with zero overhead).
    pub text_shadow_rgba: [f32; 4],
    /// Opacity of the hover highlight pill behind a hovered clickable lyric row (`0.0` disables).
    pub hover_bg_alpha: f32,
    /// Corner radius in DIPs of the hover highlight pill.
    pub hover_radius_px: f32,
    /// Narrow all rows (not only `is_duet`) to `duet_width_fraction` when a song contains duet parts.
    pub duet_narrow_all: bool,
    /// Distribute wrapped lines evenly instead of filling the first line greedily.
    pub balanced_wrap: bool,
    pub line_height_em: f32,
    pub line_gap: f32,
    pub trans_gap: f32,
    /// Fraction of viewport height where the focal line's top rests (matches OverLyrics classic).
    pub anchor_fraction: f32,
    /// Top padding (DIPs) added to the focal anchor to align text ink top with classic `row_padding`.
    pub anchor_top_pad_px: f32,
    /// Optional reference height (DIPs) used to compute `anchor_y` when the surface is clipped by bottom chrome (`0.0` = `viewport_h`).
    pub anchor_viewport_h: f32,
    /// Fraction of viewport width used by duet lines so left/right scan distance stays comfortable.
    pub duet_width_fraction: f32,
    pub padding_x: f32,
    pub edge_feather_px: f32,
    /// Bottom fade-out inset (DIPs) applied in shader space without resizing layout viewport
    /// (used when compact fusion bottom controls rise over lyrics).
    pub bottom_fade_inset_px: f32,
    pub show_translation: bool,
    pub show_romanization: bool,
    /// Romanization / phonetic sub-line size as a multiple of `font_size`.
    pub roman_font_scale: f32,
    /// Base opacity multiplier for romanization sub-lines relative to active/inactive state.
    pub roman_alpha: f32,
    /// Scale multiplier for interlude breathing dots (`1.0` = standard Apple Music proportion).
    pub dot_scale: f32,
    /// Fade passed (already sung) lyric rows completely out instead of keeping them dimmed.
    pub hide_passed_lines: bool,
    /// Whether to draw songwriter/artist credits below the final lyric line.
    pub show_credits: bool,
    /// Localized prefix before songwriter credits (e.g. `"创作者："` or `"Written by: "`).
    pub credits_prefix: String,
    pub active_alpha: f32,
    /// Opacity of unsung words on the active line (controls karaoke sweep contrast).
    pub unlit_active_alpha: f32,
    pub inactive_alpha: f32,
    pub passed_alpha: f32,
    pub trans_active_alpha: f32,
    pub trans_inactive_alpha: f32,
    pub bg_scale: f32,
    pub bg_trans_scale: f32,
    pub bg_opacity: f32,
    /// Display DPI scale used to snap settled row `target_y` onto physical pixels (`1.0` = 100%).
    pub dpi_scale: f32,
}

impl Default for LyricStyle {
    fn default() -> Self {
        Self {
            font_family: "Pretendard".to_string(),
            trans_font_family: "微软雅黑".to_string(),
            font_size: 34.2,
            font_weight: 650,
            cjk_font_weight: 650,
            trans_font_size: 17.1,
            trans_font_weight: 500,
            letter_spacing_em: 0.0,
            font_crispness: FontCrispness::Balanced,
            align: LineAlign::Left,
            text_rgb: [1.0, 1.0, 1.0],
            text_shadow_rgba: [0.0; 4],
            hover_bg_alpha: 0.08,
            hover_radius_px: 14.0,
            duet_narrow_all: false,
            balanced_wrap: false,
            line_height_em: 1.20,
            line_gap: 38.0,
            trans_gap: 5.0,
            anchor_fraction: 0.34,
            anchor_top_pad_px: 0.0,
            anchor_viewport_h: 0.0,
            duet_width_fraction: 0.82,
            padding_x: 56.0,
            edge_feather_px: 48.0,
            bottom_fade_inset_px: 0.0,
            show_translation: true,
            show_romanization: false,
            roman_font_scale: 0.45,
            roman_alpha: 0.85,
            dot_scale: 1.0,
            hide_passed_lines: false,
            show_credits: true,
            credits_prefix: "创作者：".to_string(),
            active_alpha: 1.0,
            unlit_active_alpha: 0.48,
            inactive_alpha: 0.36,
            passed_alpha: 0.34,
            trans_active_alpha: 0.72,
            trans_inactive_alpha: 0.36,
            bg_scale: 0.80,
            bg_trans_scale: 0.80,
            bg_opacity: 0.78,
            dpi_scale: 1.0,
        }
    }
}

impl LyricStyle {
    /// Softly lifted active-sung brightness for background harmony rows:
    /// bright enough to read clearly while staying gently subordinate to lead lines,
    /// and dropping cleanly to `0.0` when `bg_opacity` is turned down to `0%`.
    pub fn bg_lit_alpha(&self) -> f32 {
        let base = self.bg_opacity.clamp(0.0, 1.0);
        if base <= 0.001 {
            return 0.0;
        }
        let hi = self.active_alpha.clamp(0.0, 1.0).max(base);
        (base + (hi - base) * 0.55).clamp(0.0, 1.0)
    }

    /// Unsung/preview brightness for active harmony rows, preserving crisp karaoke sweep contrast.
    pub fn bg_unlit_alpha(&self) -> f32 {
        let lit = self.bg_lit_alpha();
        if lit <= 0.001 {
            return 0.0;
        }
        self.bg_opacity.clamp(0.0, 1.0).min(lit * 0.78)
    }
}

/// Motion, wave-spring, depth-of-field blur, and karaoke wipe parameters.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MotionConfig {
    pub enable_spring: bool,
    pub spring_feel: SpringFeel,
    /// Per-row wave delay (ms) away from the active focal row.
    pub stagger_step_ms: f64,
    /// Hard cap on wave stagger delay (ms) so distant rows never lag excessively.
    pub stagger_max_ms: f64,
    /// Smoothly interpolate background harmony row expansion instead of snapping row height.
    pub smooth_bg_expand: bool,
    /// Continuous GPU depth-of-field blur toggle (maps to OverLyrics's "non-active line blur").
    pub enable_blur: bool,
    /// Maximum continuous blur radius in DIPs for distant out-of-focus rows.
    pub blur_max_px: f32,
    /// Keep the immediate next line clearer (multiplier on its blur) for comfortable read-ahead.
    pub next_line_blur_scale: f32,
    /// Soft karaoke gradient edge width (in multiples of line-height).
    pub word_fade_width: f32,
    /// Subtle vertical lift multiplier (em) for actively sung words.
    pub word_lift_scale: f32,
    /// Long syllable emphasis threshold in milliseconds.
    pub long_syllable_ms: i64,
    /// Subtle scale on the active line (`1.0` = full size, matching classic).
    pub active_line_scale: f32,
    /// Subtle scale on inactive lines while playing (`0.97` = classic gentle recession, `1.0` = disabled).
    pub inactive_line_scale: f32,
}

impl Default for MotionConfig {
    fn default() -> Self {
        Self {
            enable_spring: true,
            spring_feel: SpringFeel::Standard,
            stagger_step_ms: 52.0,
            stagger_max_ms: 320.0,
            smooth_bg_expand: true,
            enable_blur: false,
            blur_max_px: 5.5,
            next_line_blur_scale: 0.28,
            word_fade_width: 0.58,
            word_lift_scale: 1.0,
            long_syllable_ms: 1000,
            active_line_scale: 1.0,
            inactive_line_scale: 0.97,
        }
    }
}
