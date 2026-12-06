//! Clean, decoupled Liquid Glass UI redraw modules aligned with `oly-ui-lab`.
//!
//! Material boundary:
//! - In-window overlays (above immersive cover / background): D3D11 `FigmaGlassSpec`
//!   with fixed outer shadow padding (`OVERLAY_PAD_*`) and cached textures.
//! - Standalone Win32 popovers (above Windows desktop): native DWM acrylic/mica +
//!   lightweight specular hairline rim (never a flat solid fill).

pub mod more_menu;

use gpui_kit::{
    bounds, point, px, quad, rgb, size, BorderStyle, Bounds, Corners, CustomSurfaceHandle, Edges,
    Hsla, PaintHook, Window,
};
use oly_ui::geometry::Box4;
use oly_ui::glass::{FigmaGlassPreset, GlassPanel};
use oly_ui::glass_pass::{Material, Rect as GlassRect};
use oly_ui::theme::ThemeMode as UiThemeMode;

/// Outer drop-shadow padding around every in-window `FigmaGlassSpec` overlay.
pub const OVERLAY_PAD_X: f32 = 24.0;
pub const OVERLAY_PAD_TOP: f32 = 16.0;
pub const OVERLAY_PAD_BOT: f32 = 34.0;

#[derive(Clone, Copy)]
pub struct OverlayGlassHandle {
    pub surface: CustomSurfaceHandle,
    pub snapshot: CustomSurfaceHandle,
    pub hook: PaintHook,
}

/// Allocates or reuses a fixed-size D3D11 `GlassPanel` configured with `FigmaGlassSpec`.
/// Textures are only recreated when the backing device pixel size changes.
/// When `transparent_window` is true (non-immersion DWM window like Lyrics/Mini mode),
/// `Clear` overlays enforce a minimum gentle frost so unblurred lyrics behind the panel
/// soften into a clean glassy glow instead of colliding sharply with menu labels.
#[allow(clippy::too_many_arguments)]
pub fn ensure_overlay_glass(
    slot: &mut Option<GlassPanel>,
    window: &Window,
    w: f32,
    h: f32,
    radius: f32,
    scale: f32,
    preset: FigmaGlassPreset,
    theme_mode: UiThemeMode,
    is_modal: bool,
    transparent_window: bool,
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
    let mut spec = preset
        .spec_for(theme_mode)
        .for_overlay(theme_mode, is_modal);
    if transparent_window && theme_mode == UiThemeMode::Clear {
        spec.frost_radius = spec.frost_radius.max(18.0);
        spec.fill_alpha = spec.fill_alpha.min(-0.18);
    }
    spec.corner_radius = radius;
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
    })
}

/// Composites a `FigmaGlassSpec` overlay surface with its outer shadow padding.
pub fn paint_overlay_glass(window: &mut Window, rect: Box4, handle: OverlayGlassHandle) {
    window.paint_custom_surface_with_scene(
        Bounds {
            origin: point(px(rect.x - OVERLAY_PAD_X), px(rect.y - OVERLAY_PAD_TOP)),
            size: size(
                px(rect.w + OVERLAY_PAD_X * 2.0),
                px(rect.h + OVERLAY_PAD_TOP + OVERLAY_PAD_BOT),
            ),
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
    preset: FigmaGlassPreset,
    theme_mode: UiThemeMode,
    resizing: bool,
) -> Option<(OverlayGlassHandle, f32, f32)> {
    let need_pw = (w * scale).ceil().max(1.0) as u32;
    let need_ph = (h * scale).ceil().max(1.0) as u32;
    let bucket_pw = need_pw.next_multiple_of(256);
    let bucket_ph = need_ph.next_multiple_of(256);

    let needs_new = match slot {
        Some(p) => {
            let (cur_w, cur_h) = p.pixels();
            cur_w < need_pw
                || cur_h < need_ph
                || (!resizing && (cur_w > bucket_pw + 512 || cur_h > bucket_ph + 512))
        }
        None => true,
    };
    if needs_new {
        if let Some(mut old) = slot.take() {
            old.destroy(window);
        }
        let mat = Material::popover_clear();
        if let Ok(panel) = GlassPanel::create(window, bucket_pw, bucket_ph, mat, scale as f64) {
            *slot = Some(panel);
        }
    }

    let panel = slot.as_mut()?;
    let (cur_pw, cur_ph) = panel.pixels();
    let mut spec = preset
        .spec_for(theme_mode)
        .for_overlay(theme_mode, true);
    spec.corner_radius = radius;
    spec.opacity = 1.0;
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
        },
        cur_pw as f32 / scale,
        cur_ph as f32 / scale,
    ))
}

/// Composites a bucketed full-window `FigmaGlassSpec` surface at `(0, 0)`.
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

/// Allocates or reuses a fixed-size D3D11 `GlassPanel` configured with `FigmaGlassSpec::for_pill`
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
    preset: FigmaGlassPreset,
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
    let pill_spec = preset
        .spec_for(theme_mode)
        .for_pill(sw.min(sh), true, opacity);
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
    })
}

/// Paints the balanced frosted veil and lightweight specular hairline border for a standalone
/// Win32 `WindowBackgroundAppearance::Blurred` popover or sidecar window.
/// Relies on Windows 11 native DWM `HostBackdropBrush` for Gaussian blur while ensuring
/// consistent readability across both dark wallpapers and bright white windows underneath.
pub fn paint_dwm_popover_rim(
    window: &mut Window,
    rect: Box4,
    radius: f32,
    theme_mode: UiThemeMode,
) {
    let (tint, rim) = match theme_mode {
        UiThemeMode::Light => (
            Hsla::from(rgb(0xF6_F8_FC)).opacity(0.78),
            Hsla::from(rgb(0x14_18_1F)).opacity(0.12),
        ),
        UiThemeMode::Dark => (
            Hsla::from(rgb(0x14_16_1C)).opacity(0.68),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.12),
        ),
        UiThemeMode::Clear => (
            Hsla::from(rgb(0x14_18_20)).opacity(0.36),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.22),
        ),
    };
    window.paint_quad(quad(
        bounds(point(px(rect.x), px(rect.y)), size(px(rect.w), px(rect.h))),
        Corners::all(px(radius)),
        tint,
        Edges::all(px(1.0)),
        rim,
        BorderStyle::Solid,
    ));
}
