//! Pure geometry and lighting for the player view.
//!
//! Everything here is a function of the window size, the display settings and
//! the playhead, so it can be tested without a GPU or an App. The view itself
//! only converts these numbers into paint calls.
//!
//! The layout constants are not invented: they are the ones the frozen
//! `reference/ui-results.json` dump recorded for the three viewports, and the
//! three predictions below reproduce its region table to the hundredth of a
//! pixel at 1920x1080, 1272x843 and 800x500.

use oly_contracts::AmllLine;
use oly_render::emphasis::GLOW_ALPHA_SCALE;

/// The `fontSize` the shipped profile is calibrated against.
pub const BASE_FONT: f32 = 100.0;

/// Default frame rate cap (Hz); values at or above the display rate follow DWM VSync.
pub const DEFAULT_MAX_FPS: u32 = 600;

/// Standard selectable frame rate tiers in descending order.
pub const MAX_FPS_TIERS: &[u32] = &[
    600, 540, 500, 480, 360, 240, 180, 165, 144, 120, 90, 75, 60, 30,
];

/// Static fallback FPS choice table (settings dynamically trims this to the user's display max).
pub const MAX_FPS_OPTIONS: &[(&str, &str)] = &[
    ("600", "600 FPS"),
    ("540", "540 FPS"),
    ("500", "500 FPS"),
    ("480", "480 FPS"),
    ("360", "360 FPS"),
    ("240", "240 FPS"),
    ("180", "180 FPS"),
    ("165", "165 FPS"),
    ("144", "144 FPS"),
    ("120", "120 FPS"),
    ("90", "90 FPS"),
    ("75", "75 FPS"),
    ("60", "60 FPS"),
    ("30", "30 FPS"),
];

/// Display settings that change geometry or opacity.
///
/// Resolved from the base display section and active cover/nocover profile.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Display {
    pub font_family: &'static str,
    pub trans_font_family: &'static str,
    pub enable_spring: bool,
    pub enable_scale: bool,
    pub align_right: bool,
    pub hide_passed_lines: bool,
    pub spring_feel: SpringFeel,
    pub line_width_aspect: f32,
    pub line_padding_x: Option<f32>,
    pub line_radius: f32,
    pub hover_bg_alpha: f32,
    pub font_size: f64,
    pub trans_font_size: f64,
    pub weight: f32,
    pub trans_weight: f32,
    pub letter_spacing_em: f32,
    pub line_height_em: f32,
    pub show_translation: bool,
    pub show_romanization: bool,
    pub roman_font_scale: f32,
    pub phonetic_opacity: f32,
    pub blur_max: bool,
    pub blur_strength: f32,
    pub balanced: bool,
    pub unplayed: f32,
    pub idle: f32,
    pub trans_opacity: f32,
    pub trans_current: f32,
    pub bg_opacity: f32,
    pub bg_scale: f32,
    pub bg_trans_scale: f32,
    pub dot_scale: f32,
    pub edge_feather: f32,
    pub top_offset: f32,
    pub word_fade: f32,
    pub long_syllable: i64,
    pub line_gap: f32,
    pub inner_gap: f32,
    pub bright: f32,
    pub show_cover: bool,
    pub cover_shadow: bool,
    pub hd_cover_upgrade: bool,
    pub motion_cover: bool,
    pub immersion_background: bool,
    pub immersion_compact: bool,
    pub desktop_refraction: bool,
    pub show_lyric_fps: bool,
    pub max_fps: u32,
    pub hdr_output: bool,
    pub hdr_peak_boost: f32,
    pub beat_follow: bool,
    pub beat_flash_threshold: f32,
    pub beat_flash_strength: f32,
    pub beat_wobble_threshold: f32,
    pub beat_wobble_strength: f32,
    pub poster_beat_wobble: f32,
    pub cover_layout: CoverLayout,
    pub fusion_style: FusionStyle,
    pub motion_ultra_hevc: bool,
    pub motion_cache_mb: u64,
    pub show_progress: bool,
    pub auto_hide_window_controls: bool,
    pub theme_mode: ThemeMode,
    pub dda_glass_style: oly_ui::glass::WindowGlassStyle,
    pub accent_auto: bool,
    pub accent_hex: u32,
    pub cover_radius: f32,
    pub corner_radius: f32,
    pub lyric_engine: LyricEngine,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum CoverLayout {
    Classic,
    #[default]
    Fusion,
    Extended,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FusionStyle {
    #[default]
    Fusion,
    Extended,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum LyricEngine {
    #[default]
    Classic,
    Amll,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ThemeMode {
    LiquidGlass,
    Light,
    Dark,
}

impl ThemeMode {
    pub const fn to_ui(self) -> oly_ui::theme::ThemeMode {
        match self {
            Self::LiquidGlass => oly_ui::theme::ThemeMode::Clear,
            Self::Light => oly_ui::theme::ThemeMode::Light,
            Self::Dark => oly_ui::theme::ThemeMode::Dark,
        }
    }

    /// Theme mode for floating media/immersive overlays: respects the user's selected
    /// `Light` / `Dark` / `LiquidGlass` theme using calibrated high-translucency glass recipes.
    pub const fn overlay_mode(self) -> Self {
        self
    }
}

pub(crate) fn resolve_theme_mode(raw: &str, desktop_refraction: bool) -> ThemeMode {
    match raw.trim().to_ascii_lowercase().as_str() {
        "light" => ThemeMode::Light,
        "dark" => ThemeMode::Dark,
        "glass" if desktop_refraction => ThemeMode::LiquidGlass,
        _ => Display::system_default_theme_mode(),
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum SpringFeel { Soft, Standard, Lively }

impl Default for Display {
    fn default() -> Self {
        Self::from_config(&oly_core::config::default_config())
    }
}

impl Display {
    /// Resolve the current window profile, keeping shared visibility controls in base.
    pub fn effective_json(config: &serde_json::Value) -> serde_json::Value {
        Self::effective_json_for(config, None)
    }

    /// Resolve a display config object using an explicit profile key (`cover` / `nocover` / `mini`)
    /// when supplied, or inferring `cover` / `nocover` from `showCover` otherwise.
    pub fn effective_json_for(
        config: &serde_json::Value,
        profile_override: Option<&str>,
    ) -> serde_json::Value {
        let base = config.get("display").unwrap_or(config);
        let mut result = base.as_object().cloned().unwrap_or_default();
        let cover = base.get("showCover").and_then(serde_json::Value::as_bool).unwrap_or(true);
        let profile = profile_override.unwrap_or(if cover { "cover" } else { "nocover" });
        let store = base.get("typeProfiles").and_then(|p| p.get(profile));
        if let Some(values) = store.and_then(serde_json::Value::as_object) {
            result.extend(values.clone());
        }
        // Keep hover highlight corner radius consistent with Window (`cover`) when
        // `mini`/`nocover` does not explicitly override `lineRadius`.
        if profile != "cover"
            && store.and_then(|s| s.get("lineRadius")).is_none()
            && let Some(cover_r) = base
                .get("typeProfiles")
                .and_then(|p| p.get("cover"))
                .and_then(|c| c.get("lineRadius"))
        {
            result.insert("lineRadius".into(), cover_r.clone());
        }
        // This particular value deliberately ignores the base section, like the drawer.
        let top = store.and_then(|s| s.get("playingLineTopOffset")).and_then(serde_json::Value::as_f64)
            .filter(|n| n.is_finite()).unwrap_or(match profile {
                "cover" => 42.0,
                _ => 50.0,
            });
        result.insert("playingLineTopOffset".into(), serde_json::json!(top));
        result.insert("showCover".into(), serde_json::json!(cover));
        serde_json::Value::Object(result)
    }

    /// O(1) single-field equivalent of [`Self::effective_json_for`] to avoid cloning the
    /// entire config tree per row when painting or ticking Settings.
    pub fn effective_field_for(
        config: &serde_json::Value,
        profile_override: Option<&str>,
        field: &str,
    ) -> serde_json::Value {
        let base = config.get("display").unwrap_or(config);
        let cover = base
            .get("showCover")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(true);
        if field == "showCover" {
            return serde_json::json!(cover);
        }
        let profile = profile_override.unwrap_or(if cover { "cover" } else { "nocover" });
        let store = base.get("typeProfiles").and_then(|p| p.get(profile));
        if field == "playingLineTopOffset" {
            let top = store
                .and_then(|s| s.get("playingLineTopOffset"))
                .and_then(serde_json::Value::as_f64)
                .filter(|n| n.is_finite())
                .unwrap_or(match profile {
                    "cover" => 42.0,
                    _ => 50.0,
                });
            return serde_json::json!(top);
        }
        if let Some(val) = store.and_then(|s| s.get(field)) {
            return val.clone();
        }
        if field == "lineRadius" && profile != "cover" {
            if let Some(cover_r) = base
                .get("typeProfiles")
                .and_then(|p| p.get("cover"))
                .and_then(|c| c.get("lineRadius"))
            {
                return cover_r.clone();
            }
        }
        base.get(field).cloned().unwrap_or(serde_json::Value::Null)
    }

    /// Parse `Display` for an explicit profile key (`cover` / `nocover` / `mini`), keeping
    /// that profile's `typeProfiles[profile]` values separate from other modes.
    pub fn from_config_for(config: &serde_json::Value, profile: &str) -> Self {
        Self::from_resolved(&Self::effective_json_for(config, Some(profile)))
    }

    pub fn from_config(config: &serde_json::Value) -> Self {
        Self::from_resolved(&Self::effective_json(config))
    }

    fn from_resolved(v: &serde_json::Value) -> Self {
        let num = |key: &str, fallback: f64| v.get(key).and_then(serde_json::Value::as_f64).filter(|x| x.is_finite()).unwrap_or(fallback);
        let boolean = |key: &str, fallback| v.get(key).and_then(serde_json::Value::as_bool).unwrap_or(fallback);
        let string = |key: &str| v.get(key).and_then(serde_json::Value::as_str).unwrap_or("");
        let pct = |key: &str, fallback| (num(key, fallback) / 100.0).clamp(0.0, 1.0) as f32;
        let font_family = font_family(string("fontFamily"));
        let trans_family = string("transFontFamily");
        Self {
            font_family,
            trans_font_family: if trans_family.is_empty() { font_family } else { self::font_family(trans_family) },
            enable_spring: boolean("enableSpring", true),
            enable_scale: boolean("enableScale", true),
            align_right: string("align") == "right",
            hide_passed_lines: boolean("hidePassedLines", false),
            spring_feel: match string("springFeel") { "soft" | "calm" => SpringFeel::Soft, "lively" | "strong" => SpringFeel::Lively, _ => SpringFeel::Standard },
            line_width_aspect: num("lineWidthAspect", 1.0).clamp(0.3, 1.0) as f32,
            line_padding_x: v.get("linePaddingX").and_then(serde_json::Value::as_f64).filter(|n| n.is_finite()).map(|n| n.clamp(0.0, 4.0) as f32),
            line_radius: num("lineRadius", 0.5).clamp(0.0, 64.0) as f32,
            hover_bg_alpha: pct("hoverBgAlpha", 7.0),
            font_size: num("fontSize", 100.0).clamp(10.0, 400.0),
            trans_font_size: num("transFontSize", 100.0).clamp(10.0, 400.0),
            weight: num("fontWeight", 800.0).clamp(100.0, 900.0).round() as f32,
            trans_weight: num("transFontWeight", 500.0).clamp(100.0, 900.0).round() as f32,
            letter_spacing_em: num("letterSpacing", 0.005).clamp(-0.2, 1.0) as f32,
            line_height_em: 1.2,
            show_translation: boolean("showTranslation", true),
            show_romanization: boolean("showRomanization", false),
            roman_font_scale: (num("romanFontScale", 50.0).clamp(20.0, 150.0) / 100.0) as f32,
            phonetic_opacity: pct("phoneticLyricsOpacity", 30.0),
            blur_max: boolean("blurMax", false),
            blur_strength: num("blurStrength", 150.0).clamp(50.0, 400.0) as f32,
            balanced: string("lineBreakMode") == "balanced",
            unplayed: pct("unplayedOriginalOpacity", 60.0),
            idle: pct("idleLineOpacity", 20.0),
            trans_opacity: pct("translatedLyricsOpacity", 20.0),
            trans_current: pct("transCurrentAlpha", 85.0),
            bg_opacity: pct("bgLineOpacity", 40.0),
            bg_scale: (num("bgLineScale", 70.0).clamp(30.0, 150.0) / 100.0) as f32,
            bg_trans_scale: (num("bgTransLineScale", num("bgLineScale", 70.0)).clamp(30.0, 150.0) / 100.0) as f32,
            dot_scale: (num("dotScale", 100.0).clamp(30.0, 250.0) / 100.0) as f32,
            edge_feather: num("edgeFeather", 108.0).clamp(0.0, 512.0) as f32,
            top_offset: num("playingLineTopOffset", 42.0).clamp(-200.0, 400.0) as f32,
            word_fade: num("wordFadeWidth", 0.5).clamp(0.0, 2.0) as f32,
            long_syllable: num("longSyllableThreshold", 1000.0).clamp(0.0, 60_000.0) as i64,
            line_gap: num("lineGap", 0.0).clamp(-0.6, 1.5) as f32,
            inner_gap: num("innerGap", 0.0).clamp(0.0, 4.0) as f32,
            bright: pct("brightAlpha", 100.0),
            show_cover: boolean("showCover", true),
            cover_shadow: boolean("coverShadow", true),
            hd_cover_upgrade: boolean("hdCoverUpgrade", true),
            motion_cover: boolean("motionCover", true),
            immersion_background: string("windowBackground") != "glass",
            immersion_compact: boolean("immersionCompact", false),
            desktop_refraction: boolean("desktopRefraction", false),
            show_lyric_fps: boolean("showLyricFps", false),
            max_fps: parse_max_fps(v.get("maxFps")),
            hdr_output: boolean("hdrOutput", false),
            hdr_peak_boost: num("hdrPeakBoost", 1.35).clamp(1.0, 1.8) as f32,
            beat_follow: boolean("beatFollow", true),
            beat_flash_threshold: num("beatFlashThreshold", 1.08).clamp(1.01, 2.0) as f32,
            beat_flash_strength: num("beatFlashStrength", 1.15).clamp(0.0, 2.50) as f32,
            beat_wobble_threshold: num("beatWobbleThreshold", 1.10).clamp(1.02, 2.5) as f32,
            beat_wobble_strength: num("beatWobbleStrength", 1.20).clamp(0.0, 2.50) as f32,
            poster_beat_wobble: num("posterBeatWobble", 0.4).clamp(0.0, 2.0) as f32,
            cover_layout: match string("coverLayout").trim().to_ascii_lowercase().as_str() {
                "classic" => CoverLayout::Classic,
                "extended" => CoverLayout::Extended,
                _ => CoverLayout::Fusion,
            },
            fusion_style: match string("fusionStyle").trim().to_ascii_lowercase().as_str() {
                "fusion" => FusionStyle::Fusion,
                "extended" => FusionStyle::Extended,
                _ if string("coverLayout").trim().eq_ignore_ascii_case("extended") => {
                    FusionStyle::Extended
                }
                _ => FusionStyle::Fusion,
            },
            motion_ultra_hevc: boolean("motionUltraHevc", false),
            motion_cache_mb: (num("motionCoverCacheMB", 500.0).clamp(50.0, 4096.0).round()) as u64,
            show_progress: boolean("showProgress", true),
            auto_hide_window_controls: boolean("autoHideWindowControls", false),
            theme_mode: {
                let dda = boolean("desktopRefraction", false);
                resolve_theme_mode(string("themeMode"), dda)
            },
            dda_glass_style: oly_ui::glass::WindowGlassStyle::from_config_str(string("ddaGlassStyle")),
            accent_auto: {
                let s = string("uiAccentColor").trim();
                s.is_empty() || s.eq_ignore_ascii_case("auto")
            },
            accent_hex: parse_accent_hex(string("uiAccentColor")),
            cover_radius: num("coverRadius", 20.0).clamp(0.0, 48.0) as f32,
            corner_radius: num("cornerRadius", 20.0).clamp(0.0, 36.0) as f32,
            lyric_engine: match string("lyricEngine").trim().to_ascii_lowercase().as_str() {
                "classic" => LyricEngine::Classic,
                _ => LyricEngine::Amll,
            },
        }
    }

    pub fn accent_hex_from_config(config: &serde_json::Value) -> u32 {
        let s = config
            .get("display")
            .unwrap_or(config)
            .get("uiAccentColor")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        parse_accent_hex(s)
    }

    pub fn theme_mode_from_config(config: &serde_json::Value) -> ThemeMode {
        let disp = config.get("display").unwrap_or(config);
        let s = disp
            .get("themeMode")
            .and_then(serde_json::Value::as_str)
            .unwrap_or("");
        let dda = disp
            .get("desktopRefraction")
            .and_then(serde_json::Value::as_bool)
            .unwrap_or(false);
        resolve_theme_mode(s, dda)
    }

    pub fn system_default_theme_mode() -> ThemeMode {
        if oly_ui::win32_window::system_uses_light_theme() {
            ThemeMode::Light
        } else {
            ThemeMode::Dark
        }
    }

    pub fn uses_fusion(&self) -> bool {
        matches!(self.cover_layout, CoverLayout::Fusion | CoverLayout::Extended)
            && self.immersion_background
            && self.show_cover
    }

    pub fn uses_extended_glass(&self) -> bool {
        self.uses_fusion() && self.fusion_style == FusionStyle::Extended
    }

    /// Caps top anchor when passed lines are hidden in NoCover mode so the upper
    /// viewport does not sit mostly empty.
    pub fn effective_anchor_fraction(&self) -> f32 {
        let raw = (self.top_offset / 100.0).clamp(0.0, 0.85);
        if !self.show_cover && self.hide_passed_lines {
            raw.min(0.22)
        } else {
            raw
        }
    }

    pub fn spring_params(&self) -> oly_core::scroll::SpringParams {
        let (mass, damping, stiffness) = match self.spring_feel {
            SpringFeel::Soft => (0.99, 21.75, 55.8),
            SpringFeel::Standard => (0.9, 15.0, 90.0),
            SpringFeel::Lively => (0.9, 10.8, 135.0),
        };
        oly_core::scroll::SpringParams { mass, damping, stiffness, soft: false }
    }
}

fn parse_accent_hex(value: &str) -> u32 {
    match value.trim().to_ascii_lowercase().as_str() {
        "" | "auto" => 0x0A84_FF,
        "#0a84ff" | "blue" => 0x0A84_FF,
        "#ff9f0a" | "orange" => 0xFF9F_0A,
        s => s
            .strip_prefix('#')
            .and_then(|hex| u32::from_str_radix(hex, 16).ok())
            .unwrap_or(0x0A84_FF),
    }
}

/// Extract the dominant legible accent colour (`0xRRGGBB`) from an RGBA cover image.
pub fn extract_cover_accent(rgba: &[u8], width: u32, height: u32) -> Option<u32> {
    if width == 0 || height == 0 || rgba.len() < (width as usize * height as usize * 4) {
        return None;
    }
    const BINS: usize = 24;
    let mut bin_weight = [0.0f32; BINS];
    let mut bin_r = [0.0f32; BINS];
    let mut bin_g = [0.0f32; BINS];
    let mut bin_b = [0.0f32; BINS];
    let mut avg_r = 0.0f32;
    let mut avg_g = 0.0f32;
    let mut avg_b = 0.0f32;
    let mut avg_count = 0.0f32;

    let step_x = (width / 24).max(1);
    let step_y = (height / 24).max(1);
    for y in (0..height).step_by(step_y as usize) {
        for x in (0..width).step_by(step_x as usize) {
            let idx = ((y * width + x) * 4) as usize;
            let r = rgba[idx] as f32 / 255.0;
            let g = rgba[idx + 1] as f32 / 255.0;
            let b = rgba[idx + 2] as f32 / 255.0;
            avg_r += r;
            avg_g += g;
            avg_b += b;
            avg_count += 1.0;

            let max = r.max(g).max(b);
            let min = r.min(g).min(b);
            let l = (max + min) * 0.5;
            let d = max - min;
            if d < 0.06 || l < 0.08 || l > 0.92 {
                continue;
            }
            let s = d / (1.0 - (2.0 * l - 1.0).abs()).max(1e-4);
            let mut h = if (max - r).abs() < 1e-5 {
                (g - b) / d + if g < b { 6.0 } else { 0.0 }
            } else if (max - g).abs() < 1e-5 {
                (b - r) / d + 2.0
            } else {
                (r - g) / d + 4.0
            };
            h = (h / 6.0).rem_euclid(1.0);
            let bin = ((h * BINS as f32).floor() as usize).min(BINS - 1);
            let l_weight = (1.0 - (l - 0.50).abs() * 1.35).max(0.15);
            let w = (0.35 + 0.65 * s) * l_weight;
            bin_weight[bin] += w;
            bin_r[bin] += r * w;
            bin_g[bin] += g * w;
            bin_b[bin] += b * w;
        }
    }
    let (r, g, b) = if let Some((best, &w)) = bin_weight.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1))
        && w > 0.0
    {
        (bin_r[best] / w, bin_g[best] / w, bin_b[best] / w)
    } else if avg_count > 0.0 {
        (avg_r / avg_count, avg_g / avg_count, avg_b / avg_count)
    } else {
        return None;
    };

    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let mut l = (max + min) * 0.5;
    let d = max - min;
    if d < 1e-4 {
        let v = (l.clamp(0.55, 0.75) * 255.0).round() as u32;
        return Some((v << 16) | (v << 8) | v);
    }
    let mut s = d / (1.0 - (2.0 * l - 1.0).abs()).max(1e-4);
    let mut h = if (max - r).abs() < 1e-5 {
        (g - b) / d + if g < b { 6.0 } else { 0.0 }
    } else if (max - g).abs() < 1e-5 {
        (b - r) / d + 2.0
    } else {
        (r - g) / d + 4.0
    };
    h = (h / 6.0).rem_euclid(1.0);
    s = s.clamp(0.45, 0.85);
    l = l.clamp(0.50, 0.68);
    let q = if l < 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let p = 2.0 * l - q;
    let hue2rgb = |mut t: f32| -> u32 {
        if t < 0.0 { t += 1.0; }
        if t > 1.0 { t -= 1.0; }
        let c = if t < 1.0 / 6.0 {
            p + (q - p) * 6.0 * t
        } else if t < 0.5 {
            q
        } else if t < 2.0 / 3.0 {
            p + (q - p) * (2.0 / 3.0 - t) * 6.0
        } else {
            p
        };
        (c.clamp(0.0, 1.0) * 255.0).round() as u32
    };
    let rr = hue2rgb(h + 1.0 / 3.0);
    let gg = hue2rgb(h);
    let bb = hue2rgb(h - 1.0 / 3.0);
    Some((rr << 16) | (gg << 8) | bb)
}

/// Supported settings families stay static so a display snapshot remains Copy.
fn font_family(value: &str) -> &'static str {
    super::fonts::resolve_font_family(value)
}

/// Formats a signed lyric sync offset in milliseconds (`+200ms`, `-200ms`, `0ms`).
pub(in crate::player) fn offset_label(ms: i64) -> String {
    if ms > 0 {
        format!("+{ms}ms")
    } else {
        format!("{ms}ms")
    }
}

/// Parses a persisted `maxFps` config value (string `"60"` or number `60`) into Hz.
pub fn parse_max_fps(val: Option<&serde_json::Value>) -> u32 {
    val.and_then(|v| {
        v.as_str()
            .and_then(|s| s.trim().parse::<u32>().ok())
            .or_else(|| v.as_u64().and_then(|n| u32::try_from(n).ok()))
            .or_else(|| {
                v.as_f64()
                    .filter(|f| f.is_finite() && *f > 0.0)
                    .map(|f| f.round() as u32)
            })
    })
    .unwrap_or(DEFAULT_MAX_FPS)
    .clamp(15, 1000)
}

/// Normalizes a detected monitor refresh rate to the nearest standard tier within ±2 Hz
/// so Windows 59/119/143/239 Hz reports display cleanly as 60/120/144/240 FPS.
pub fn normalize_display_hz(hz: u32) -> u32 {
    let hz = hz.clamp(30, 1000);
    MAX_FPS_TIERS
        .iter()
        .copied()
        .find(|&tier| tier.abs_diff(hz) <= 2)
        .unwrap_or(hz)
}

/// Builds the descending list of `(key, label)` FPS choices capped at the user's
/// monitor refresh rate (or `DEFAULT_MAX_FPS` when unknown).
pub fn max_fps_options_for_display(max_display_hz: Option<u32>) -> Vec<(String, String)> {
    let cap = max_display_hz
        .map(normalize_display_hz)
        .unwrap_or(DEFAULT_MAX_FPS);
    let mut tiers: Vec<u32> = MAX_FPS_TIERS
        .iter()
        .copied()
        .filter(|&hz| hz <= cap)
        .collect();
    if tiers.first().copied() != Some(cap) {
        tiers.insert(0, cap);
    }
    tiers
        .into_iter()
        .map(|hz| (hz.to_string(), format!("{hz} FPS")))
        .collect()
}

/// Converts `max_fps` to an explicit GPUI frame interval. Returns `None` when the
/// requested cap is at or above the display's native rate (within a 2% clock-drift
/// margin) so DWM VSync paces frames cleanly without clock-beating drops.
pub fn effective_frame_interval(
    max_fps: u32,
    display_interval: Option<std::time::Duration>,
) -> Option<std::time::Duration> {
    let target = std::time::Duration::from_secs_f64(1.0 / max_fps.max(1) as f64);
    if let Some(native) = display_interval
        && target.as_secs_f64() <= native.as_secs_f64() * 1.02
    {
        return None;
    }
    Some(target)
}

mod layout;
mod rows;
#[cfg(test)]
mod tests;

pub use layout::*;
pub use rows::*;
