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
    if transparent_window && !is_modal && theme_mode == UiThemeMode::Clear {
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
    is_panel: bool,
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
    let mut spec = if is_panel {
        preset.spec_for(theme_mode).for_overlay(theme_mode, true)
    } else {
        let mut s = preset.spec_for(theme_mode);
        if theme_mode == UiThemeMode::Light {
            s.stroke_weight = s.stroke_weight.min(1.5);
            s.inner_top_y = s.inner_top_y.min(2.2);
            s.inner_top_blur = s.inner_top_blur.min(4.5);
            s.inner_top_alpha *= 0.42;
            s.inner_bot_y = s.inner_bot_y.clamp(-2.5, 2.5);
            s.inner_bot_blur = s.inner_bot_blur.min(5.5);
            s.inner_bot_alpha *= 0.28;
        }
        s
    };
    spec.drop1_alpha = 0.0;
    spec.drop2_alpha = 0.0;
    spec.corner_radius = radius;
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

/// Fallback backdrop for desktop-lyrics and wallpaper popovers when DDA refraction is off:
/// Clear glass theme uses a plain translucent overlay frame without DWM blur; Light/Dark keep DWM blur.
pub fn paint_popover_fallback(
    window: &mut Window,
    rect: Box4,
    dwm_radius: f32,
    transparent_radius: f32,
    theme_mode: UiThemeMode,
    surface_alpha: f32,
    transparent_clear: bool,
) {
    if transparent_clear {
        oly_ui::chrome::paint_sidecar_glass_frame(
            window,
            rect,
            transparent_radius,
            theme_mode,
            surface_alpha,
        );
    } else {
        paint_dwm_popover_rim(window, rect, dwm_radius, theme_mode);
    }
}

/// Reusable per-window experimental DDA desktop refraction state for standalone
/// sidecar/popover windows (wallpaper control bar, desktop lyrics bar & popovers).
#[derive(Default)]
pub struct SidecarDdaGlass {
    backdrop: oly_ui::dda::DdaBackdrop,
    panel: Option<GlassPanel>,
    exclude_applied: bool,
    frames: u8,
    pacer: oly_ui::dda::DdaIdlePacer,
    poll_pending: bool,
}

#[derive(Clone, Copy)]
pub struct SidecarDdaFrame {
    pub dda_surface: CustomSurfaceHandle,
    pub glass: OverlayGlassHandle,
    pub rect: Box4,
    pub bucket_w: f32,
    pub bucket_h: f32,
    pub radius: f32,
    pub use_overlay_pad: bool,
    pub changed: bool,
    pub origin_changed: bool,
}

impl SidecarDdaGlass {
    #[allow(clippy::too_many_arguments)]
    pub fn prepare(
        &mut self,
        window: &Window,
        enabled: bool,
        rect: Box4,
        radius: f32,
        preset: FigmaGlassPreset,
        theme_mode: UiThemeMode,
        bucketed: bool,
        opacity: f32,
    ) -> Option<SidecarDdaFrame> {
        self.prepare_inner(window, enabled, rect, radius, preset, theme_mode, bucketed, false, opacity)
    }

    /// Prepares a standalone transparent popover window with lab-identical Liquid Glass
    /// (`ensure_overlay_glass(..., is_modal = false)` + outer analytical drop shadow in `OVERLAY_PAD`).
    #[allow(clippy::too_many_arguments)]
    pub fn prepare_popover(
        &mut self,
        window: &Window,
        enabled: bool,
        rect: Box4,
        radius: f32,
        preset: FigmaGlassPreset,
        theme_mode: UiThemeMode,
        opacity: f32,
    ) -> Option<SidecarDdaFrame> {
        self.prepare_inner(window, enabled, rect, radius, preset, theme_mode, false, true, opacity)
    }

    #[allow(clippy::too_many_arguments)]
    fn prepare_inner(
        &mut self,
        window: &Window,
        enabled: bool,
        rect: Box4,
        radius: f32,
        preset: FigmaGlassPreset,
        theme_mode: UiThemeMode,
        bucketed: bool,
        use_overlay_pad: bool,
        opacity: f32,
    ) -> Option<SidecarDdaFrame> {
        self.frames = self.frames.saturating_add(1);
        let want = enabled
            && self.frames >= 2
            && window.is_visible()
            && opacity > 0.01
            && rect.w >= 4.0
            && rect.h >= 4.0;
        if want != self.exclude_applied {
            if let Some(hwnd) = oly_ui::win32_window::hwnd_from_window(window) {
                oly_ui::win32_window::set_exclude_from_capture(hwnd, want);
                self.exclude_applied = want;
            }
        }
        if !want {
            self.backdrop.destroy(window);
            if let Some(mut old) = self.panel.take() {
                old.destroy(window);
            }
            return None;
        }
        let scale = window.scale_factor().max(1.0);
        let hwnd = oly_ui::win32_window::hwnd_from_window(window)?;
        let ox = (rect.x * scale).round() as i32;
        let oy = (rect.y * scale).round() as i32;
        let pw = (rect.w * scale).round().max(1.0) as u32;
        let ph = (rect.h * scale).round().max(1.0) as u32;
        let dda_frame = self.backdrop.update_subrect(window, hwnd, ox, oy, pw, ph)?;
        if use_overlay_pad {
            let glass = ensure_overlay_glass(
                &mut self.panel,
                window,
                rect.w,
                rect.h,
                radius,
                scale,
                preset,
                theme_mode,
                false,
                false,
                opacity,
            )?;
            Some(SidecarDdaFrame {
                dda_surface: dda_frame.surface,
                glass,
                rect,
                bucket_w: rect.w,
                bucket_h: rect.h,
                radius,
                use_overlay_pad: true,
                changed: dda_frame.changed,
                origin_changed: dda_frame.origin_changed,
            })
        } else {
            let (glass, bucket_w, bucket_h) = ensure_window_glass(
                &mut self.panel,
                window,
                rect.w,
                rect.h,
                radius,
                scale,
                preset,
                theme_mode,
                bucketed,
                true,
                opacity,
            )?;
            Some(SidecarDdaFrame {
                dda_surface: dda_frame.surface,
                glass,
                rect,
                bucket_w,
                bucket_h,
                radius,
                use_overlay_pad: false,
                changed: dda_frame.changed,
                origin_changed: dda_frame.origin_changed,
            })
        }
    }

    /// Drives adaptive refresh for standalone popover windows so idle popovers
    /// back off instead of spinning at 144 Hz.
    #[allow(clippy::too_many_arguments)]
    pub fn schedule_popover_refresh<V: 'static>(
        window: &mut Window,
        cx: &mut gpui_kit::Context<V>,
        animating: bool,
        dda_enabled: bool,
        frame: Option<&SidecarDdaFrame>,
        idle_fallback: Option<std::time::Duration>,
        mut access: impl FnMut(&mut V) -> &mut SidecarDdaGlass + 'static,
        state: &mut SidecarDdaGlass,
    ) {
        if !window.is_visible() {
            return;
        }
        let delay = if dda_enabled {
            let awaiting = frame.is_none();
            let changed = frame.is_some_and(|f| f.changed);
            let origin_changed = frame.is_some_and(|f| f.origin_changed);
            match state.pacer.next(animating, awaiting, changed, origin_changed) {
                oly_ui::dda::DdaCadence::Immediate => {
                    window.request_animation_frame();
                    return;
                }
                oly_ui::dda::DdaCadence::PollAfter(d) => Some(d),
            }
        } else if animating {
            state.pacer.reset();
            window.request_animation_frame();
            return;
        } else {
            idle_fallback
        };
        if let Some(delay) = delay {
            if !state.poll_pending {
                state.poll_pending = true;
                let timer = cx.background_executor().timer(delay);
                cx.spawn(async move |view, cx| {
                    timer.await;
                    let _ = view.update(cx, |view, cx| {
                        access(view).poll_pending = false;
                        cx.notify();
                    });
                })
                .detach();
            }
        }
    }
}

/// Shared HWND configuration + focus-dismiss lifecycle for standalone sidecar
/// popovers (desktop lyrics popovers, wallpaper popovers, tray menu).
#[derive(Default)]
pub struct SidecarWindowGuard {
    pub configured: bool,
    pub was_active: bool,
}

impl SidecarWindowGuard {
    /// Configures the native Win32 popover window once on first render and
    /// returns `true` when focus was lost (caller should close the window).
    pub fn step<V: 'static>(
        &mut self,
        window: &mut Window,
        cx: &mut gpui_kit::Context<V>,
        focus: &gpui_kit::FocusHandle,
        transparent: bool,
        keep_open: bool,
    ) -> bool {
        if !self.configured {
            if let Some(hwnd) = oly_ui::win32_window::hwnd_from_window(window) {
                self.configured = true;
                window.focus(focus, cx);
                window.defer(cx, move |_, _| {
                    if transparent {
                        oly_ui::win32_window::configure_desktop_overlay(hwnd);
                    } else {
                        oly_ui::win32_window::configure_blurred_popover(hwnd);
                    }
                });
            }
        }
        if window.is_window_active() {
            self.was_active = true;
            false
        } else {
            self.was_active && !keep_open
        }
    }
}

/// Shared lifecycle, animation clock, and DDA/fallback glass state for
/// standalone sidecar popover windows.
pub struct SidecarPopoverHost {
    pub focus: gpui_kit::FocusHandle,
    pub guard: SidecarWindowGuard,
    pub motion: oly_ui::panel_motion::PanelMotion,
    pub dda_window: bool,
    pub clear_transparent: bool,
    pub dda_glass: SidecarDdaGlass,
    started: std::time::Instant,
    last_ms: f64,
}

impl SidecarPopoverHost {
    pub fn new(dda_window: bool, liquid_glass_theme: bool, focus: gpui_kit::FocusHandle) -> Self {
        Self {
            focus,
            guard: SidecarWindowGuard::default(),
            motion: oly_ui::panel_motion::PanelMotion::default(),
            dda_window,
            clear_transparent: !dda_window && liquid_glass_theme,
            dda_glass: SidecarDdaGlass::default(),
            started: std::time::Instant::now(),
            last_ms: 0.0,
        }
    }

    /// Configures Win32 window chrome once and checks blur-dismissal.
    /// Returns `(just_configured, should_close)`.
    pub fn step_window<V: 'static>(
        &mut self,
        window: &mut Window,
        cx: &mut gpui_kit::Context<V>,
        keep_open: bool,
    ) -> (bool, bool) {
        let just_configured = !self.guard.configured;
        let transparent = self.dda_window || self.clear_transparent;
        let should_close = self
            .guard
            .step(window, cx, &self.focus, transparent, keep_open);
        (just_configured, should_close)
    }

    pub fn elapsed_ms(&self) -> f64 {
        self.started.elapsed().as_secs_f64() * 1000.0
    }

    /// Advances the popover animation clock and [`PanelMotion`], returning `(now_ms, dt_ms)`.
    pub fn step_motion(&mut self, max_dt_ms: f64) -> (f64, f64) {
        let now = self.elapsed_ms();
        let dt = (now - self.last_ms).clamp(1.0, max_dt_ms);
        self.last_ms = now;
        self.motion.step(true, dt);
        (now, dt)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn prepare_and_schedule<V: 'static>(
        &mut self,
        window: &mut Window,
        cx: &mut gpui_kit::Context<V>,
        card: Box4,
        radius: f32,
        dda_enabled: bool,
        preset: FigmaGlassPreset,
        theme_mode: UiThemeMode,
        animating: bool,
        get_glass: impl Fn(&mut V) -> &mut SidecarDdaGlass + 'static,
    ) -> Option<SidecarDdaFrame> {
        let dda_frame = self.dda_glass.prepare_popover(
            window,
            dda_enabled,
            card,
            radius,
            preset,
            theme_mode,
            self.motion.surface_alpha(),
        );
        SidecarDdaGlass::schedule_popover_refresh(
            window,
            cx,
            animating,
            dda_enabled,
            dda_frame.as_ref(),
            Some(std::time::Duration::from_millis(120)),
            get_glass,
            &mut self.dda_glass,
        );
        dda_frame
    }
}

/// Paints either the DDA glass frame or the DWM/clear fallback rim for a sidecar popover.
pub fn paint_sidecar_popover_backdrop(
    window: &mut Window,
    dda_frame: Option<SidecarDdaFrame>,
    card: Box4,
    dwm_radius: f32,
    transparent_radius: f32,
    theme_mode: UiThemeMode,
    surface_alpha: f32,
    clear_transparent: bool,
) {
    if let Some(frame) = dda_frame {
        paint_sidecar_dda_glass(window, frame);
    } else {
        paint_popover_fallback(
            window,
            card,
            dwm_radius,
            transparent_radius,
            theme_mode,
            surface_alpha,
            clear_transparent,
        );
    }
}

/// Composites a [`SidecarDdaFrame`] onto a standalone sidecar/popover window:
/// pixel-aligned rounded desktop crop first, followed by the Figma Liquid Glass shader pass.
pub fn paint_sidecar_dda_glass(window: &mut Window, frame: SidecarDdaFrame) {
    window.paint_custom_surface_rounded(
        Bounds {
            origin: point(px(frame.rect.x), px(frame.rect.y)),
            size: size(px(frame.rect.w), px(frame.rect.h)),
        },
        px(frame.radius),
        frame.dda_surface,
    );
    if frame.use_overlay_pad {
        paint_overlay_glass(window, frame.rect, frame.glass);
    } else {
        window.paint_custom_surface_with_scene(
            Bounds {
                origin: point(px(frame.rect.x), px(frame.rect.y)),
                size: size(px(frame.bucket_w), px(frame.bucket_h)),
            },
            frame.glass.surface,
            frame.glass.snapshot,
            frame.glass.hook,
        );
    }
}
