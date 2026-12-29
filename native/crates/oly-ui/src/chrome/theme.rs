use gpui::*;

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};

/// The body text colour (Apple neutral off-white for dark surfaces).
pub const TEXT_HEX: u32 = 0xF5_F5_F7;
/// Light theme body text colour (crisp deep slate for sharp readability on frosted porcelain).
pub const LIGHT_TEXT_HEX: u32 = 0x15_18_1E;
/// The default UI accent colour (Liquid Blue).
pub const ACCENT_HEX: u32 = 0x0A_84_FF;

static LIGHT_THEME: AtomicBool = AtomicBool::new(false);
static LIGHT_BLEND: AtomicU32 = AtomicU32::new(0);
static CLEAR_GLASS: AtomicBool = AtomicBool::new(false);

#[inline]
fn lerp_rgb_hex(dark: u32, light: u32, t: f32) -> u32 {
    let t = t.clamp(0.0, 1.0);
    if t <= 0.001 {
        return dark;
    }
    if t >= 0.999 {
        return light;
    }
    let ch = |a: u32, b: u32, shift: u32| -> u32 {
        let af = ((a >> shift) & 0xFF) as f32;
        let bf = ((b >> shift) & 0xFF) as f32;
        ((af + (bf - af) * t).round() as u32).min(255) << shift
    };
    ch(dark, light, 16) | ch(dark, light, 8) | ch(dark, light, 0)
}

/// Current continuous Light-theme blend (`0.0 = Dark/Clear`, `1.0 = Light`).
#[inline]
pub fn light_blend() -> f32 {
    f32::from_bits(LIGHT_BLEND.load(Ordering::Relaxed)).clamp(0.0, 1.0)
}

/// Set active UI theme for the current paint pass.
pub fn set_light_theme(light: bool) {
    LIGHT_THEME.store(light, Ordering::Relaxed);
    LIGHT_BLEND.store((if light { 1.0_f32 } else { 0.0_f32 }).to_bits(), Ordering::Relaxed);
}

/// Runs `f` with the global light-theme flag set to `light`, restoring the
/// previous value automatically via RAII even on early return or panic.
pub fn with_light_theme<R>(light: bool, f: impl FnOnce() -> R) -> R {
    with_theme(light, false, f)
}

/// Runs `f` with both `light` and `clear_glass` theme flags set, restoring both
/// automatically via RAII even on early return or panic.
pub fn with_theme<R>(light: bool, clear_glass: bool, f: impl FnOnce() -> R) -> R {
    with_theme_blend(if light { 1.0 } else { 0.0 }, clear_glass, f)
}

/// Runs `f` with a continuous `light_blend` (`0.0 = Dark`, `1.0 = Light`) so theme toggles
/// crossfade ink, borders, and surfaces smoothly instead of snapping in 1 frame.
pub fn with_theme_blend<R>(blend: f32, clear_glass: bool, f: impl FnOnce() -> R) -> R {
    struct Guard(bool, u32, bool);
    impl Drop for Guard {
        fn drop(&mut self) {
            LIGHT_THEME.store(self.0, Ordering::Relaxed);
            LIGHT_BLEND.store(self.1, Ordering::Relaxed);
            CLEAR_GLASS.store(self.2, Ordering::Relaxed);
        }
    }
    let clamped = blend.clamp(0.0, 1.0);
    let prev_light = LIGHT_THEME.swap(clamped >= 0.5, Ordering::Relaxed);
    let prev_blend = LIGHT_BLEND.swap(clamped.to_bits(), Ordering::Relaxed);
    let prev_clear = CLEAR_GLASS.swap(clear_glass, Ordering::Relaxed);
    let _guard = Guard(prev_light, prev_blend, prev_clear);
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

/// Frosted panel surface colour (neutral dark obsidian in dark mode, bright snow-white in light mode).
pub fn themed_surface(alpha: f32) -> Hsla {
    let hex = lerp_rgb_hex(0x1C_1C_1F, 0xFA_FC_FF, light_blend());
    Hsla::from(rgb(hex)).opacity(alpha)
}

/// Subtle hairline border colour for panels and cards.
pub fn themed_border(alpha: f32) -> Hsla {
    let hex = lerp_rgb_hex(TEXT_HEX, 0x00_00_00, light_blend());
    Hsla::from(rgb(hex)).opacity(alpha)
}

/// Text at `alpha` of `--text`.
pub fn text(alpha: f32) -> Hsla {
    let hex = lerp_rgb_hex(TEXT_HEX, LIGHT_TEXT_HEX, light_blend());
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

/// High-contrast label for accent-filled controls: chooses crisp white on saturated/dark
/// accents (including default Liquid Blue `0x0A84FF` in Light mode) and switches to dark
/// ink only when the accent colour itself has high perceived luminance.
pub fn accent_contrast_text(accent_hex: u32, alpha: f32) -> Hsla {
    let r = ((accent_hex >> 16) & 0xFF) as f32 / 255.0;
    let g = ((accent_hex >> 8) & 0xFF) as f32 / 255.0;
    let b = (accent_hex & 0xFF) as f32 / 255.0;
    let luma = 0.2126 * r + 0.7152 * g + 0.0722 * b;
    let hex = if luma > 0.62 { LIGHT_TEXT_HEX } else { 0xFF_FF_FF };
    Hsla::from(rgb(hex)).opacity(alpha.clamp(0.0, 1.0))
}

/// Brightens the default Liquid Blue accent on Dark and Clear glass so active segment labels
/// stay luminous and effortless to read while preserving any custom user accent colour.
#[inline]
pub(super) fn segmented_accent_hex(accent_hex: u32) -> u32 {
    if !is_light_theme() && accent_hex == ACCENT_HEX {
        0x4D_A6_FF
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

#[cfg(test)]
mod tests {
    use super::{ACCENT_HEX, accent_contrast_text, with_theme_mode};

    #[test]
    fn accent_contrast_text_uses_white_on_liquid_blue_even_in_light_mode() {
        with_theme_mode(crate::theme::ThemeMode::Light, || {
            let on_blue = accent_contrast_text(ACCENT_HEX, 0.98);
            assert!(on_blue.l > 0.9, "blue button must get white text in light mode");
            let on_yellow = accent_contrast_text(0xFF_EB_3B, 0.98);
            assert!(on_yellow.l < 0.2, "very bright accent must get dark text");
        });
    }
}
