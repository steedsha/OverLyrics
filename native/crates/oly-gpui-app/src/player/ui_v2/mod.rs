//! Clean, decoupled Liquid Glass UI surface helpers.
//!
//! Three physical backdrop paths, one unified `GlassRole × ThemeMode` visual language:
//! - `OpaqueScene` (immersion canvas or DDA desktop capture): D3D11 `FigmaGlassSpec::for_role`
//!   with Apple-style Light vibrancy and optical bevel refraction.
//! - `EmbeddedDwm` (in-window overlays over a non-immersion DWM window): `paint_embedded_dwm_card`
//!   skips double-refraction over semi-transparent DWM pixels and renders a crisp frosted card.
//! - `NativeDwm` (standalone Win32 `Blurred` windows without DDA): `paint_dwm_surface` pairs
//!   native DWM blur with role-calibrated translucent tint and specular hairline rim.

pub mod more_menu;

use gpui::{
    AnyWindowHandle, App, AppContext, BorderStyle, Bounds, BoxShadow, Context, Corners,
    CustomSurfaceHandle, Edges, Hsla, PaintHook, Render, TitlebarOptions, Window,
    WindowBackgroundAppearance, WindowBounds, WindowOptions, bounds, linear_color_stop,
    linear_gradient, point, px, quad, rgb, size,
};
use oly_ui::geometry::Box4;
use oly_ui::glass::{FigmaGlassSpec, GlassPanel, GlassRole};
use oly_ui::glass_pass::{Material, Rect as GlassRect};
use oly_ui::theme::ThemeMode as UiThemeMode;

/// Outer drop-shadow padding around every `GlassPanel` overlay with analytical drop shadows.
pub const OVERLAY_PAD_X: f32 = 24.0;
pub const OVERLAY_PAD_TOP: f32 = 16.0;
pub const OVERLAY_PAD_BOT: f32 = 34.0;

/// Unified Apple HIG concentric corner radii shared identically across Immersion,
/// native DWM Glass (`HostBackdropBrush`), and experimental DDA refraction.
pub const POPOVER_RADIUS: f32 = 18.0;
pub const MAIN_POPOVER_RADIUS: f32 = 20.0;
pub const DIALOG_RADIUS: f32 = 18.0;
pub const TRAY_MENU_RADIUS: f32 = 16.0;

/// Computes a height-clamped popover corner radius that stays concentric on compact cards.
#[inline]
pub fn popover_radius_for_height(h: f32, max_r: f32) -> f32 {
    (h * 0.45).min(max_r)
}

/// Computes the unified Settings window/sheet corner radius matching `"窗口与面板圆角"`.
#[inline]
pub fn settings_corner_radius(corner_radius: f32) -> f32 {
    corner_radius.clamp(14.0, 22.0)
}

#[derive(Clone, Copy)]
pub struct OverlayGlassHandle {
    pub surface: CustomSurfaceHandle,
    pub snapshot: CustomSurfaceHandle,
    pub hook: PaintHook,
    /// Logical size of the underlying texture when bucketed larger than the drawn rect.
    pub backing_size: Option<(f32, f32)>,
}

/// Allocates or reuses a fixed-size D3D11 `GlassPanel` configured with the unified
/// `FigmaGlassSpec::for_role(role, theme_mode)`.
#[allow(clippy::too_many_arguments)]
pub fn ensure_overlay_glass(
    slot: &mut Option<GlassPanel>,
    window: &Window,
    w: f32,
    h: f32,
    radius: f32,
    scale: f32,
    role: GlassRole,
    theme_mode: UiThemeMode,
    opacity: f32,
) -> Option<OverlayGlassHandle> {
    let surf_w = w + OVERLAY_PAD_X * 2.0;
    let surf_h = h + OVERLAY_PAD_TOP + OVERLAY_PAD_BOT;
    let pw = (surf_w * scale).round().max(1.0) as u32;
    let ph = (surf_h * scale).round().max(1.0) as u32;

    let needs_new = match slot {
        Some(p) => p.pixels() != (pw, ph),
        None => true,
    };
    if needs_new {
        if let Some(mut old) = slot.take() {
            old.destroy(window);
        }
        let mat = Material::popover_clear();
        if let Ok(panel) = GlassPanel::create(window, pw, ph, mat, scale as f64) {
            *slot = Some(panel);
        }
    }

    let panel = slot.as_mut()?;
    let mut spec = FigmaGlassSpec::for_role(role, theme_mode);
    spec.corner_radius = radius;
    // Full-pill capsules must use the true Euclidean pill SDF so corners stay circular and never bulge.
    if radius >= h * 0.45 {
        spec.corner_smoothing = 0.0;
    }
    spec.opacity = opacity.clamp(0.0, 1.0);
    panel.set_figma_glass(Some(spec), scale);
    panel.set_shape(
        GlassRect {
            left: (OVERLAY_PAD_X * scale) as f64,
            top: (OVERLAY_PAD_TOP * scale) as f64,
            width: (w * scale) as f64,
            height: (h * scale) as f64,
        },
        (radius * scale) as f64,
    );

    Some(OverlayGlassHandle {
        surface: panel.surface(),
        snapshot: panel.snapshot(),
        hook: panel.hook(),
        backing_size: None,
    })
}

/// Allocates or reuses a bucketed `GlassPanel` overlay so width/height animations
/// (e.g. `MoreDock`, `ModeBar`, `CompactSearch`) never reallocate D3D11 textures per frame.
#[allow(clippy::too_many_arguments)]
pub fn ensure_overlay_glass_bucketed(
    slot: &mut Option<GlassPanel>,
    window: &Window,
    w: f32,
    h: f32,
    hint_w: f32,
    hint_h: f32,
    radius: f32,
    scale: f32,
    role: GlassRole,
    theme_mode: UiThemeMode,
    opacity: f32,
) -> Option<OverlayGlassHandle> {
    let need_pw = ((w + OVERLAY_PAD_X * 2.0) * scale).ceil().max(1.0) as u32;
    let need_ph = ((h + OVERLAY_PAD_TOP + OVERLAY_PAD_BOT) * scale).ceil().max(1.0) as u32;
    let alloc_pw = (((hint_w.max(w) + OVERLAY_PAD_X * 2.0) * scale).ceil().max(1.0) as u32)
        .next_multiple_of(256);
    let alloc_ph = (((hint_h.max(h) + OVERLAY_PAD_TOP + OVERLAY_PAD_BOT) * scale)
        .ceil()
        .max(1.0) as u32)
        .next_multiple_of(128);

    let needs_new = match slot {
        Some(p) => {
            let (cur_w, cur_h) = p.pixels();
            cur_w < need_pw || cur_h < need_ph
        }
        None => true,
    };
    if needs_new {
        if let Some(mut old) = slot.take() {
            old.destroy(window);
        }
        let mat = Material::popover_clear();
        if let Ok(panel) = GlassPanel::create(window, alloc_pw, alloc_ph, mat, scale as f64) {
            *slot = Some(panel);
        }
    }

    let panel = slot.as_mut()?;
    let (cur_pw, cur_ph) = panel.pixels();
    let mut spec = FigmaGlassSpec::for_role(role, theme_mode);
    spec.corner_radius = radius;
    if radius >= h * 0.45 {
        spec.corner_smoothing = 0.0;
    }
    spec.opacity = opacity.clamp(0.0, 1.0);
    panel.set_figma_glass(Some(spec), scale);
    panel.set_shape(
        GlassRect {
            left: (OVERLAY_PAD_X * scale) as f64,
            top: (OVERLAY_PAD_TOP * scale) as f64,
            width: (w * scale) as f64,
            height: (h * scale) as f64,
        },
        (radius * scale) as f64,
    );

    Some(OverlayGlassHandle {
        surface: panel.surface(),
        snapshot: panel.snapshot(),
        hook: panel.hook(),
        backing_size: Some((cur_pw as f32 / scale, cur_ph as f32 / scale)),
    })
}

/// Composites a `GlassPanel` overlay surface with its outer shadow padding.
pub fn paint_overlay_glass(window: &mut Window, rect: Box4, handle: OverlayGlassHandle) {
    let (bw, bh) = handle.backing_size.unwrap_or((
        rect.w + OVERLAY_PAD_X * 2.0,
        rect.h + OVERLAY_PAD_TOP + OVERLAY_PAD_BOT,
    ));
    window.paint_custom_surface_with_scene(
        Bounds {
            origin: point(px(rect.x - OVERLAY_PAD_X), px(rect.y - OVERLAY_PAD_TOP)),
            size: size(px(bw), px(bh)),
        },
        handle.surface,
        handle.snapshot,
        handle.hook,
    );
}

/// Allocates or reuses a 256px-bucketed full-window `GlassPanel` (zero outer shadow padding)
/// so window morph / resize animations never reallocate GPU textures per frame.
/// Returns `(handle, bucket_logical_w, bucket_logical_h)`.
#[allow(clippy::too_many_arguments)]
pub fn ensure_window_glass(
    slot: &mut Option<GlassPanel>,
    window: &Window,
    w: f32,
    h: f32,
    radius: f32,
    scale: f32,
    role: GlassRole,
    theme_mode: UiThemeMode,
    resizing: bool,
    opacity: f32,
) -> Option<(OverlayGlassHandle, f32, f32)> {
    ensure_window_glass_spec(
        slot,
        window,
        w,
        h,
        radius,
        scale,
        FigmaGlassSpec::for_role(role, theme_mode),
        resizing,
        opacity,
    )
}

#[allow(clippy::too_many_arguments)]
pub fn ensure_window_glass_spec(
    slot: &mut Option<GlassPanel>,
    window: &Window,
    w: f32,
    h: f32,
    radius: f32,
    scale: f32,
    mut spec: FigmaGlassSpec,
    resizing: bool,
    opacity: f32,
) -> Option<(OverlayGlassHandle, f32, f32)> {
    let need_pw = (w * scale).ceil().max(1.0) as u32;
    let need_ph = (h * scale).ceil().max(1.0) as u32;
    let (target_pw, target_ph) = if resizing {
        (need_pw.next_multiple_of(256), need_ph.next_multiple_of(256))
    } else {
        (need_pw, need_ph)
    };

    let needs_new = match slot {
        Some(p) => {
            let (cur_w, cur_h) = p.pixels();
            if resizing {
                cur_w < need_pw || cur_h < need_ph
            } else {
                cur_w != need_pw || cur_h != need_ph
            }
        }
        None => true,
    };
    if needs_new {
        if let Some(mut old) = slot.take() {
            old.destroy(window);
        }
        let mat = Material::popover_clear();
        if let Ok(panel) = GlassPanel::create(window, target_pw, target_ph, mat, scale as f64) {
            *slot = Some(panel);
        }
    }

    let panel = slot.as_mut()?;
    let (cur_pw, cur_ph) = panel.pixels();
    spec.drop1_alpha = 0.0;
    spec.drop2_alpha = 0.0;
    spec.corner_radius = radius;
    if radius >= h * 0.45 {
        spec.corner_smoothing = 0.0;
    }
    spec.opacity = opacity.clamp(0.0, 1.0);
    panel.set_figma_glass(Some(spec), scale);
    panel.set_shape(
        GlassRect {
            left: 0.0,
            top: 0.0,
            width: (w * scale) as f64,
            height: (h * scale) as f64,
        },
        (radius * scale) as f64,
    );

    Some((
        OverlayGlassHandle {
            surface: panel.surface(),
            snapshot: panel.snapshot(),
            hook: panel.hook(),
            backing_size: None,
        },
        cur_pw as f32 / scale,
        cur_ph as f32 / scale,
    ))
}

/// Composites a bucketed full-window `GlassPanel` surface at `(0, 0)`.
pub fn paint_window_glass(
    window: &mut Window,
    bucket_w: f32,
    bucket_h: f32,
    handle: OverlayGlassHandle,
) {
    window.paint_custom_surface_with_scene(
        Bounds {
            origin: point(px(0.0), px(0.0)),
            size: size(px(bucket_w), px(bucket_h)),
        },
        handle.surface,
        handle.snapshot,
        handle.hook,
    );
}

/// Fixed backing texture size (logical px) for dragging segmented pill lenses.
/// Allocated once per slot and never recreated when pill width/swell changes during fast drags.
pub const PILL_BACKING_W: f32 = 260.0;
pub const PILL_BACKING_H: f32 = 88.0;

/// Allocates or reuses a fixed-size D3D11 `GlassPanel` configured with `FigmaGlassSpec::for_lens`
/// for smooth, zero-allocation segmented lens dragging.
#[allow(clippy::too_many_arguments)]
pub fn ensure_pill_glass(
    slot: &mut Option<GlassPanel>,
    window: &Window,
    local_x: f32,
    local_y: f32,
    shape_w: f32,
    shape_h: f32,
    scale: f32,
    theme_mode: UiThemeMode,
    opacity: f32,
) -> Option<OverlayGlassHandle> {
    let pw = (PILL_BACKING_W * scale).round().max(1.0) as u32;
    let ph = (PILL_BACKING_H * scale).round().max(1.0) as u32;
    let needs_new = match slot {
        Some(p) => p.pixels() != (pw, ph),
        None => true,
    };
    if needs_new {
        if let Some(mut old) = slot.take() {
            old.destroy(window);
        }
        let mat = Material::popover_clear();
        if let Ok(panel) = GlassPanel::create(window, pw, ph, mat, scale as f64) {
            *slot = Some(panel);
        }
    }
    let panel = slot.as_mut()?;
    let sw = shape_w.clamp(4.0, (PILL_BACKING_W - 8.0).max(4.0));
    let sh = shape_h.clamp(4.0, (PILL_BACKING_H - 8.0).max(4.0));
    let ox = local_x.clamp(2.0, (PILL_BACKING_W - sw - 2.0).max(2.0));
    let oy = local_y.clamp(2.0, (PILL_BACKING_H - sh - 2.0).max(2.0));
    let pill_spec = FigmaGlassSpec::for_lens(theme_mode, sw.min(sh), opacity);
    panel.set_figma_glass(Some(pill_spec), scale);
    panel.set_shape(
        GlassRect {
            left: (ox * scale) as f64,
            top: (oy * scale) as f64,
            width: (sw * scale) as f64,
            height: (sh * scale) as f64,
        },
        (pill_spec.corner_radius * scale) as f64,
    );
    Some(OverlayGlassHandle {
        surface: panel.surface(),
        snapshot: panel.snapshot(),
        hook: panel.hook(),
        backing_size: None,
    })
}

/// Paints a crisp DWM-harmonized embedded card for overlays inside a non-immersion DWM window
/// (Mini / Lyrics / non-immersion Window without DDA). Skips double-refraction over semi-transparent
/// host pixels while muting underlying lyrics cleanly and keeping soft elevation depth.
pub fn paint_embedded_dwm_card(
    window: &mut Window,
    rect: Box4,
    radius: f32,
    role: GlassRole,
    theme_mode: UiThemeMode,
    surface_alpha: f32,
) {
    let a = surface_alpha.clamp(0.0, 1.0);
    if a <= 0.005 || rect.w <= 1.0 || rect.h <= 1.0 {
        return;
    }
    let is_modal = role == GlassRole::Modal;
    let card_bounds = bounds(point(px(rect.x), px(rect.y)), size(px(rect.w), px(rect.h)));
    let shadows = [
        BoxShadow::new(
            px(0.0),
            px(if is_modal { 14.0 } else { 10.0 }),
            Hsla::from(rgb(0x00_00_00)).opacity((if is_modal { 0.28 } else { 0.22 }) * a),
        )
        .blur_radius(px(if is_modal { 28.0 } else { 20.0 })),
        BoxShadow::new(
            px(0.0),
            px(2.0),
            Hsla::from(rgb(0x00_00_00)).opacity(0.12 * a),
        )
        .blur_radius(px(6.0)),
    ];
    window.paint_drop_shadows(card_bounds, Corners::all(px(radius)), &shadows);

    let (tint, rim, sheen_top) = match theme_mode {
        UiThemeMode::Light => (
            Hsla::from(rgb(0xF4_F7_FB)).opacity((if is_modal { 0.92 } else { 0.82 }) * a),
            Hsla::from(rgb(0x0F_17_2A)).opacity(0.14 * a),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.32 * a),
        ),
        UiThemeMode::Dark => (
            Hsla::from(rgb(0x1C_1E_24)).opacity((if is_modal { 0.86 } else { 0.66 }) * a),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.20 * a),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.13 * a),
        ),
        UiThemeMode::Clear => (
            Hsla::from(rgb(0x1E_20_26)).opacity((if is_modal { 0.80 } else { 0.54 }) * a),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.26 * a),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.14 * a),
        ),
    };
    paint_frosted_shell(window, rect, radius, tint, rim, sheen_top);
}

/// Unified frosted surface for standalone Win32 `WindowBackgroundAppearance::Blurred` windows
/// (Settings sidecar, Desktop Lyrics popovers, Wallpaper popovers, Close dialog, Tray menu)
/// when DDA desktop refraction is off.
pub fn paint_dwm_surface(
    window: &mut Window,
    rect: Box4,
    radius: f32,
    role: GlassRole,
    theme_mode: UiThemeMode,
    surface_alpha: f32,
) {
    let a = surface_alpha.clamp(0.0, 1.0);
    if a <= 0.005 || rect.w <= 1.0 || rect.h <= 1.0 {
        return;
    }
    let is_modal = role == GlassRole::Modal;
    let lerp_rgb = |c0: u32, c1: u32, t: f32| -> u32 {
        let ch = |sh: u32| -> u32 {
            let a0 = ((c0 >> sh) & 0xFF) as f32;
            let a1 = ((c1 >> sh) & 0xFF) as f32;
            ((a0 + (a1 - a0) * t).round() as u32).min(255) << sh
        };
        ch(16) | ch(8) | ch(0)
    };
    let (tint, rim, sheen_top) = match theme_mode {
        UiThemeMode::Clear => (
            Hsla::from(rgb(0x1B_1D_22)).opacity((if is_modal { 0.46 } else { 0.32 }) * a),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.24 * a),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.12 * a),
        ),
        UiThemeMode::Light | UiThemeMode::Dark => {
            let lb = oly_ui::chrome::light_blend();
            let tint_rgb = lerp_rgb(0x1A_1C_22, 0xF6_F9_FD, lb);
            let tint_a = if is_modal {
                0.72 + (0.76 - 0.72) * lb
            } else {
                0.52 + (0.60 - 0.52) * lb
            };
            let rim_rgb = lerp_rgb(0xFF_FF_FF, 0x0F_17_2A, lb);
            let rim_a = 0.20 + (0.13 - 0.20) * lb;
            let sheen_a = 0.13 + (0.26 - 0.13) * lb;
            (
                Hsla::from(rgb(tint_rgb)).opacity(tint_a * a),
                Hsla::from(rgb(rim_rgb)).opacity(rim_a * a),
                Hsla::from(rgb(0xFF_FF_FF)).opacity(sheen_a * a),
            )
        }
    };
    paint_frosted_shell(window, rect, radius, tint, rim, sheen_top);
}

fn paint_frosted_shell(
    window: &mut Window,
    rect: Box4,
    radius: f32,
    tint: Hsla,
    rim: Hsla,
    sheen_top: Hsla,
) {
    window.paint_quad(quad(
        bounds(point(px(rect.x), px(rect.y)), size(px(rect.w), px(rect.h))),
        Corners::all(px(radius)),
        tint,
        Edges::all(px(1.0)),
        rim,
        BorderStyle::Solid,
    ));
    if rect.w > 8.0 && rect.h > 8.0 {
        window.paint_quad(quad(
            bounds(
                point(px(rect.x + 1.0), px(rect.y + 1.0)),
                size(px((rect.w - 2.0).max(0.0)), px((rect.h - 2.0).max(0.0))),
            ),
            Corners::all(px((radius - 1.0).max(0.0))),
            linear_gradient(
                180.0,
                linear_color_stop(sheen_top, 0.0),
                linear_color_stop(Hsla::from(rgb(0xFF_FF_FF)).opacity(0.0), 0.45),
            ),
            Edges::default(),
            Hsla::default(),
            BorderStyle::Solid,
        ));
    }
}

mod popover;
mod sidecar;

pub use popover::*;
pub use sidecar::*;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hover_submenu_gate_delays_open_and_protects_child_travel() {
        let mut gate = HoverSubmenuGate::<u8>::default();
        assert_eq!(gate.step(Some(1), None, true, 0.0), (HoverSubmenuAction::None, true));
        assert_eq!(gate.step(Some(1), None, true, 50.0), (HoverSubmenuAction::None, true));
        assert_eq!(gate.step(Some(1), None, true, 90.0), (HoverSubmenuAction::Open(1), false));
        // Cursor leaving parent window toward child must NOT start close countdown.
        assert_eq!(gate.step(None, Some(1), false, 150.0), (HoverSubmenuAction::None, false));
        assert_eq!(gate.step(None, Some(1), false, 600.0), (HoverSubmenuAction::None, false));
        // Moving onto another row inside parent starts 220ms grace window.
        assert_eq!(gate.step(None, Some(1), true, 700.0), (HoverSubmenuAction::None, true));
        assert_eq!(gate.step(None, Some(1), true, 850.0), (HoverSubmenuAction::None, true));
        assert_eq!(gate.step(None, Some(1), true, 930.0), (HoverSubmenuAction::Close, false));
    }
}
