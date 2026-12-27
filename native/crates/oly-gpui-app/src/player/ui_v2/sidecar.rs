use super::*;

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
        role: GlassRole,
        theme_mode: UiThemeMode,
        bucketed: bool,
        opacity: f32,
    ) -> Option<SidecarDdaFrame> {
        self.prepare_inner(window, enabled, rect, radius, role, theme_mode, bucketed, false, opacity)
    }

    /// Prepares a standalone transparent popover window with unified Liquid Glass
    /// (`ensure_overlay_glass` + outer analytical drop shadow in `OVERLAY_PAD`).
    #[allow(clippy::too_many_arguments)]
    pub fn prepare_popover(
        &mut self,
        window: &Window,
        enabled: bool,
        rect: Box4,
        radius: f32,
        role: GlassRole,
        theme_mode: UiThemeMode,
        opacity: f32,
    ) -> Option<SidecarDdaFrame> {
        self.prepare_inner(window, enabled, rect, radius, role, theme_mode, false, true, opacity)
    }

    #[allow(clippy::too_many_arguments)]
    fn prepare_inner(
        &mut self,
        window: &Window,
        enabled: bool,
        rect: Box4,
        radius: f32,
        role: GlassRole,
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
                role,
                theme_mode,
                opacity,
            )?;
            if let Some(panel) = self.panel.as_mut() {
                if let Some(err) = panel.take_error() {
                    log::warn!("sidecar popover glass error: {err}");
                }
            }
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
                role,
                theme_mode,
                bucketed,
                opacity,
            )?;
            if let Some(panel) = self.panel.as_mut() {
                if let Some(err) = panel.take_error() {
                    log::warn!("sidecar bar glass error: {err}");
                }
            }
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
        cx: &mut gpui::Context<V>,
        animating: bool,
        dda_enabled: bool,
        frame: Option<&SidecarDdaFrame>,
        idle_fallback: Option<std::time::Duration>,
        mut access: impl FnMut(&mut V) -> &mut SidecarDdaGlass + 'static,
        state: &mut SidecarDdaGlass,
    ) {
        let hwnd_visible = oly_ui::win32_window::hwnd_from_window(window)
            .is_some_and(oly_ui::win32_window::is_hwnd_visible);
        if !window.is_visible() || !hwnd_visible {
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
    pub preconfigured: bool,
    pub focus_on_open: bool,
    pub was_active: bool,
}

impl SidecarWindowGuard {
    /// Configures the native Win32 popover window once on first render and
    /// returns `true` when focus was lost (caller should close the window).
    pub fn step<V: 'static>(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<V>,
        focus: &gpui::FocusHandle,
        transparent: bool,
        keep_open: bool,
    ) -> bool {
        if !self.configured {
            if let Some(hwnd) = oly_ui::win32_window::hwnd_from_window(window) {
                self.configured = true;
                if self.focus_on_open {
                    window.focus(focus, cx);
                }
                if !self.preconfigured {
                    window.defer(cx, move |_, _| {
                        if transparent {
                            oly_ui::win32_window::configure_desktop_overlay(hwnd);
                        } else {
                            oly_ui::win32_window::configure_blurred_popover(hwnd);
                        }
                    });
                }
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
    pub focus: gpui::FocusHandle,
    pub guard: SidecarWindowGuard,
    pub motion: oly_ui::panel_motion::PanelMotion,
    pub dda_window: bool,
    pub dda_glass: SidecarDdaGlass,
    window_shadow: oly_ui::window_shadow::WindowShadow,
    pending_resize_phys: Option<(i32, i32)>,
    blur_check_sent: bool,
    was_hidden: bool,
    started: std::time::Instant,
    last_ms: Option<f64>,
}

impl SidecarPopoverHost {
    pub fn new(dda_window: bool, focus: gpui::FocusHandle) -> Self {
        Self::new_with_focus(dda_window, focus, true)
    }

    /// Creates a child cascading submenu host that does not steal OS focus on open.
    pub fn new_child(dda_window: bool, focus: gpui::FocusHandle) -> Self {
        Self::new_with_focus(dda_window, focus, false)
    }

    fn new_with_focus(
        dda_window: bool,
        focus: gpui::FocusHandle,
        focus_on_open: bool,
    ) -> Self {
        Self {
            focus,
            guard: SidecarWindowGuard {
                // `spawn_glass_popover` already applied Win32 overlay/blurred flags synchronously;
                // skipping the deferred second `SWP_FRAMECHANGED` avoids an opening frame hitch.
                preconfigured: true,
                focus_on_open,
                ..Default::default()
            },
            motion: oly_ui::panel_motion::PanelMotion::default(),
            dda_window,
            dda_glass: SidecarDdaGlass::default(),
            window_shadow: oly_ui::window_shadow::WindowShadow::new(),
            pending_resize_phys: None,
            blur_check_sent: false,
            was_hidden: false,
            started: std::time::Instant::now(),
            last_ms: None,
        }
    }

    /// Hides a pooled popover window (`SW_HIDE`) instead of destroying it, resetting
    /// focus/animation state so the next open is clean and instantaneous.
    pub fn hide_window(&mut self, window: &Window) {
        self.was_hidden = true;
        self.pending_resize_phys = None;
        self.blur_check_sent = false;
        self.guard.was_active = false;
        self.motion = oly_ui::panel_motion::PanelMotion::default();
        self.last_ms = None;
        // Release per-window GPU glass & DdaHub registration while hidden so pooled
        // popovers do not pin a 4K desktop copy in VRAM.
        self.dda_glass.backdrop.destroy(window);
        if let Some(mut old) = self.dda_glass.panel.take() {
            old.destroy(window);
        }
        self.dda_glass.frames = 0;
        self.dda_glass.pacer.reset();
        self.dda_glass.poll_pending = false;
        if let Some(hwnd) = oly_ui::win32_window::hwnd_from_window(window) {
            self.window_shadow.sync(hwnd, false, POPOVER_RADIUS, window.scale_factor().max(1.0));
            if self.dda_glass.exclude_applied {
                oly_ui::win32_window::set_exclude_from_capture(hwnd, false);
                self.dda_glass.exclude_applied = false;
            }
            oly_ui::win32_window::set_popover_visible(hwnd, false, false);
        }
    }

    /// Configures Win32 window chrome once and checks blur-dismissal.
    /// Returns `(just_opened, should_close)`.
    /// When the window is hidden in a `ReusablePopover` pool, returns `(false, false)`
    /// and resets focus state so reopening never spuriously closes.
    pub fn step_window<V: 'static>(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<V>,
        keep_open: bool,
    ) -> (bool, bool) {
        let visible = oly_ui::win32_window::hwnd_from_window(window)
            .is_some_and(oly_ui::win32_window::is_hwnd_visible);
        if self.guard.configured && !visible {
            self.was_hidden = true;
            self.guard.was_active = false;
            return (false, false);
        }
        let reopened = self.was_hidden && visible;
        if reopened {
            self.was_hidden = false;
            self.pending_resize_phys = None;
            self.blur_check_sent = false;
            self.guard.was_active = false;
            self.motion = oly_ui::panel_motion::PanelMotion::default();
            self.last_ms = None;
            if self.guard.focus_on_open {
                window.focus(&self.focus, cx);
            }
        }
        let just_configured = !self.guard.configured || reopened;
        let transparent = self.dda_window;
        let should_close = self
            .guard
            .step(window, cx, &self.focus, transparent, keep_open);
        (just_configured, should_close)
    }

    /// Asynchronously resizes this sidecar capsule window in-place while preserving anchor alignment.
    pub fn resize_anchored(
        &mut self,
        window: &Window,
        cx: &App,
        new_card_w: f32,
        new_card_h: f32,
        align: DockAnchorAlign,
    ) {
        resize_sidecar_window_anchored(
            window,
            cx,
            new_card_w,
            new_card_h,
            self.dda_window,
            align,
            &mut self.pending_resize_phys,
        );
    }

    /// Returns `(pad_x, pad_top, pad_bot)` for the active window backing mode.
    pub fn card_padding(&self, fallback: f32) -> (f32, f32, f32) {
        if self.dda_window {
            (OVERLAY_PAD_X, OVERLAY_PAD_TOP, OVERLAY_PAD_BOT)
        } else {
            (fallback, fallback, fallback)
        }
    }

    /// One-shot cascade blur check: returns `true` once per focus loss when
    /// `should_check` holds, resetting automatically when the window regains focus.
    pub fn check_cascade_blur(&mut self, window: &Window, should_check: bool) -> bool {
        if window.is_window_active() {
            self.blur_check_sent = false;
            false
        } else if self.guard.was_active && should_check && !self.blur_check_sent {
            self.blur_check_sent = true;
            true
        } else {
            false
        }
    }

    pub fn elapsed_ms(&self) -> f64 {
        self.started.elapsed().as_secs_f64() * 1000.0
    }

    /// Advances the popover animation clock and [`PanelMotion`], returning `(now_ms, dt_ms)`.
    pub fn step_motion(&mut self, max_dt_ms: f64) -> (f64, f64) {
        let now = self.elapsed_ms();
        let dt = match self.last_ms {
            Some(prev) => (now - prev).clamp(1.0, max_dt_ms),
            None => 16.0_f64.min(max_dt_ms),
        };
        self.last_ms = Some(now);
        self.motion.step(true, dt);
        (now, dt)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn prepare_and_schedule<V: 'static>(
        &mut self,
        window: &mut Window,
        cx: &mut gpui::Context<V>,
        card: Box4,
        radius: f32,
        dda_enabled: bool,
        role: GlassRole,
        theme_mode: UiThemeMode,
        animating: bool,
        get_glass: impl Fn(&mut V) -> &mut SidecarDdaGlass + 'static,
    ) -> Option<SidecarDdaFrame> {
        if !self.dda_window {
            window.set_backdrop_corner_radius(radius);
            if let Some(hwnd) = oly_ui::win32_window::hwnd_from_window(window) {
                let want_shadow = window.is_visible()
                    && oly_ui::win32_window::is_hwnd_visible(hwnd)
                    && (radius - 8.0).abs() > 0.5;
                self.window_shadow
                    .sync(hwnd, want_shadow, radius, window.scale_factor().max(1.0));
            }
        }
        let dda_frame = self.dda_glass.prepare_popover(
            window,
            dda_enabled,
            card,
            radius,
            role,
            theme_mode,
            self.motion.surface_alpha(),
        );
        SidecarDdaGlass::schedule_popover_refresh(
            window,
            cx,
            animating,
            dda_enabled,
            dda_frame.as_ref(),
            Some(std::time::Duration::from_millis(if dda_enabled { 120 } else { 250 })),
            get_glass,
            &mut self.dda_glass,
        );
        dda_frame
    }
}

/// Paints either the DDA Liquid Glass frame or the unified DWM surface for a sidecar popover.
pub fn paint_sidecar_popover_backdrop(
    window: &mut Window,
    dda_frame: Option<SidecarDdaFrame>,
    card: Box4,
    dwm_radius: f32,
    role: GlassRole,
    theme_mode: UiThemeMode,
    surface_alpha: f32,
) {
    if let Some(frame) = dda_frame {
        paint_sidecar_dda_glass(window, frame);
    } else {
        paint_dwm_surface(window, card, dwm_radius, role, theme_mode, surface_alpha);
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

/// Unified hover-submenu state machine for standalone cascading menus (Desktop Lyrics + Wallpaper).
/// Opens after 85ms hover; gives a 220ms grace window when leaving onto another row inside the
/// parent card (cursor leaving the parent window toward the child submenu never closes it).
pub struct HoverSubmenuGate<T: Copy + Eq> {
    enter: Option<(T, f64)>,
    leave_ms: Option<f64>,
}

impl<T: Copy + Eq> Default for HoverSubmenuGate<T> {
    fn default() -> Self {
        Self {
            enter: None,
            leave_ms: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HoverSubmenuAction<T> {
    None,
    Open(T),
    Close,
}

impl<T: Copy + Eq> HoverSubmenuGate<T> {
    const ENTER_DELAY_MS: f64 = 85.0;
    const LEAVE_DELAY_MS: f64 = 220.0;

    /// Steps the hover timer and returns `(action, keep_animating)`.
    pub fn step(
        &mut self,
        hovered: Option<T>,
        open_target: Option<T>,
        cursor_in_parent: bool,
        now_ms: f64,
    ) -> (HoverSubmenuAction<T>, bool) {
        match hovered {
            Some(target) => {
                self.leave_ms = None;
                let entered_at = match self.enter {
                    Some((prev, t)) if prev == target => t,
                    _ => {
                        self.enter = Some((target, now_ms));
                        now_ms
                    }
                };
                if open_target == Some(target) {
                    (HoverSubmenuAction::None, false)
                } else if now_ms - entered_at >= Self::ENTER_DELAY_MS {
                    (HoverSubmenuAction::Open(target), false)
                } else {
                    (HoverSubmenuAction::None, true)
                }
            }
            None => {
                self.enter = None;
                if open_target.is_some() && cursor_in_parent {
                    let left_at = *self.leave_ms.get_or_insert(now_ms);
                    if now_ms - left_at >= Self::LEAVE_DELAY_MS {
                        self.leave_ms = None;
                        (HoverSubmenuAction::Close, false)
                    } else {
                        (HoverSubmenuAction::None, true)
                    }
                } else {
                    self.leave_ms = None;
                    (HoverSubmenuAction::None, false)
                }
            }
        }
    }
}
