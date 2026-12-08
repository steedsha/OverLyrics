use gpui_kit::*;

use std::sync::atomic::{AtomicBool, Ordering};

/// The body text colour (`--text` in the shipped stylesheet).
pub const TEXT_HEX: u32 = 0xF4_F6_F8;
/// Light theme body text colour (soft charcoal slate for comfortable contrast on bright glass).
pub const LIGHT_TEXT_HEX: u32 = 0x1F_24_2D;
/// The default UI accent colour (Liquid Blue).
pub const ACCENT_HEX: u32 = 0x0A_84_FF;

static LIGHT_THEME: AtomicBool = AtomicBool::new(false);
static CLEAR_GLASS: AtomicBool = AtomicBool::new(false);

/// Set active UI theme for the current paint pass.
pub fn set_light_theme(light: bool) {
    LIGHT_THEME.store(light, Ordering::Relaxed);
}

/// Runs `f` with the global light-theme flag set to `light`, restoring the
/// previous value automatically via RAII even on early return or panic.
pub fn with_light_theme<R>(light: bool, f: impl FnOnce() -> R) -> R {
    with_theme(light, false, f)
}

/// Runs `f` with both `light` and `clear_glass` theme flags set, restoring both
/// automatically via RAII even on early return or panic.
pub fn with_theme<R>(light: bool, clear_glass: bool, f: impl FnOnce() -> R) -> R {
    struct Guard(bool, bool);
    impl Drop for Guard {
        fn drop(&mut self) {
            LIGHT_THEME.store(self.0, Ordering::Relaxed);
            CLEAR_GLASS.store(self.1, Ordering::Relaxed);
        }
    }
    let prev_light = LIGHT_THEME.swap(light, Ordering::Relaxed);
    let prev_clear = CLEAR_GLASS.swap(clear_glass, Ordering::Relaxed);
    let _guard = Guard(prev_light, prev_clear);
    f()
}

/// Runs `f` with the explicit three-state [`crate::theme::ThemeMode`] active, restoring
/// previous flags automatically via RAII even on early return or panic.
pub fn with_theme_mode<R>(mode: crate::theme::ThemeMode, f: impl FnOnce() -> R) -> R {
    with_theme(mode.uses_dark_ink(), mode.is_clear_glass(), f)
}

/// Active three-state [`crate::theme::ThemeMode`] for the current paint pass.
pub fn theme_mode() -> crate::theme::ThemeMode {
    if is_clear_glass() {
        crate::theme::ThemeMode::Clear
    } else if is_light_theme() {
        crate::theme::ThemeMode::Light
    } else {
        crate::theme::ThemeMode::Dark
    }
}

/// Whether the active paint pass is using the light theme.
pub fn is_light_theme() -> bool {
    LIGHT_THEME.load(Ordering::Relaxed)
}

/// Whether the active paint pass is using the pure transparent Liquid Glass theme.
pub fn is_clear_glass() -> bool {
    CLEAR_GLASS.load(Ordering::Relaxed)
}

/// Computes `(scale_factor, illumination)` for a segmented slot overlapped by a dragging glass lens
/// (works for both horizontal and vertical [`SegmentedLens`] tracks).
pub fn lens_slot_magnification(
    slot_r: crate::geometry::Box4,
    lens_r: crate::geometry::Box4,
    swell: f32,
) -> (f32, f32) {
    let ox = (lens_r.right().min(slot_r.right()) - lens_r.x.max(slot_r.x)).max(0.0) / slot_r.w.max(1.0);
    let oy = (lens_r.bottom().min(slot_r.bottom()) - lens_r.y.max(slot_r.y)).max(0.0) / slot_r.h.max(1.0);
    let overlap = (ox * oy).clamp(0.0, 1.0);
    let illum = (overlap * swell.clamp(0.0, 1.0)).clamp(0.0, 1.0);
    (1.0 + 0.18 * illum, illum)
}

/// Active lyric glyph RGB (`0xRRGGBB`) for the current theme.
pub fn lyric_text_rgb() -> u32 {
    if is_light_theme() { LIGHT_TEXT_HEX } else { TEXT_HEX }
}

/// Frosted panel surface colour (shallow dark in dark mode, bright snow-white in light mode).
pub fn themed_surface(alpha: f32) -> Hsla {
    let hex = if is_light_theme() { 0xFA_FC_FF } else { 0x16_18_1D };
    Hsla::from(rgb(hex)).opacity(alpha)
}

/// Subtle hairline border colour for panels and cards.
pub fn themed_border(alpha: f32) -> Hsla {
    let hex = if is_light_theme() { 0x00_00_00 } else { TEXT_HEX };
    Hsla::from(rgb(hex)).opacity(alpha)
}

/// Text at `alpha` of `--text`.
pub fn text(alpha: f32) -> Hsla {
    let hex = if is_light_theme() { LIGHT_TEXT_HEX } else { TEXT_HEX };
    Hsla::from(rgb(hex)).opacity(alpha)
}

/// The default accent at `alpha`.
pub fn accent(alpha: f32) -> Hsla {
    Hsla::from(rgb(ACCENT_HEX)).opacity(alpha)
}

/// Any hex colour at `alpha`.
pub fn accent_rgb(hex: u32, alpha: f32) -> Hsla {
    Hsla::from(rgb(hex)).opacity(alpha)
}

/// High-contrast label for active segments: keep the active theme text colour in light mode
/// so bright or custom accents never swallow the selected label, and crisp white in dark/glass mode.
pub fn accent_contrast_text(_accent_hex: u32, alpha: f32) -> Hsla {
    if is_light_theme() {
        text(alpha.clamp(0.0, 1.0))
    } else {
        Hsla::from(rgb(0xFFFFFF)).opacity(alpha.clamp(0.0, 1.0))
    }
}

/// Brightens the default Liquid Blue accent on Dark and Clear glass so active segment labels
/// stay luminous and effortless to read while preserving any custom user accent colour.
#[inline]
pub(super) fn segmented_accent_hex(accent_hex: u32) -> u32 {
    if !is_light_theme() && accent_hex == ACCENT_HEX {
        0x40_9C_FF
    } else {
        accent_hex
    }
}

/// High-contrast accent label for active segments, matching `oly-ui-lab` across Light, Dark, and Clear.
pub fn segmented_active_text(accent_hex: u32, alpha: f32) -> Hsla {
    accent_rgb(segmented_accent_hex(accent_hex), alpha.clamp(0.0, 1.0))
}

/// Smooth overlapping crossfade factors `(rest_alpha, glass_alpha)` for segmented selectors.
pub fn segmented_crossfade(swell: f32) -> (f32, f32) {
    let smoothstep = |a: f32, b: f32, x: f32| -> f32 {
        let u = ((x - a) / (b - a)).clamp(0.0, 1.0);
        u * u * (3.0 - 2.0 * u)
    };
    let t = swell.clamp(0.0, 1.0);
    let glass_alpha = smoothstep(0.0, 0.38, t);
    let rest_alpha = 1.0 - smoothstep(0.04, 0.92, t);
    (rest_alpha, glass_alpha)
}

/// Smoothly keeps active segment labels crisp in the active accent colour across rest and glass states.
pub fn segmented_active_text_blended(accent_hex: u32, _rest_alpha: f32, alpha: f32) -> Hsla {
    accent_rgb(segmented_accent_hex(accent_hex), alpha.clamp(0.0, 1.0))
}
