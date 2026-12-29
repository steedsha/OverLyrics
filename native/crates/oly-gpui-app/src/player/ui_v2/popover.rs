use super::*;

/// Computes the screen-space origin and side (`1` = right, `-1` = left) for a
/// side-by-side cascading popover next to `parent_card_screen` with an 8px gap.
/// Prefers the right side (or `preferred_side` if ±1) and flips only when room runs out.
#[allow(clippy::too_many_arguments)]
pub fn side_popover_origin(
    parent_card_screen: Box4,
    row_center_y_screen: f32,
    card_w: f32,
    card_h: f32,
    pad: f32,
    align_y_in_card: f32,
    align_bottom: bool,
    preferred_side: i8,
    window: &Window,
    cx: &App,
) -> ((f32, f32), i8) {
    let (dx, dy, dw, dh) = window
        .display(cx)
        .map(|d| {
            let b = d.visible_bounds();
            (
                f32::from(b.origin.x),
                f32::from(b.origin.y),
                f32::from(b.size.width),
                f32::from(b.size.height),
            )
        })
        .unwrap_or((0.0, 0.0, 1920.0, 1080.0));
    let pw = card_w + pad * 2.0;
    let ph = card_h + pad * 2.0;
    let gap = 8.0_f32;
    let right_x = parent_card_screen.right() + gap - pad;
    let left_x = parent_card_screen.x - gap - card_w - pad;
    let min_x = dx + 6.0;
    let max_x = (dx + dw - pw - 6.0).max(min_x);
    let right_fits = right_x + pw <= dx + dw - 6.0;
    let left_fits = left_x >= min_x;
    let (px_c, side): (f32, i8) = match preferred_side {
        -1 => {
            if left_fits {
                (left_x, -1)
            } else if right_fits {
                (right_x, 1)
            } else {
                (left_x.clamp(min_x, max_x), -1)
            }
        }
        _ => {
            if right_fits {
                (right_x, 1)
            } else if left_fits {
                (left_x, -1)
            } else {
                let space_right = (dx + dw) - parent_card_screen.right();
                let space_left = parent_card_screen.x - dx;
                if space_right >= space_left {
                    (right_x.clamp(min_x, max_x), 1)
                } else {
                    (left_x.clamp(min_x, max_x), -1)
                }
            }
        }
    };
    let raw_y = if align_bottom {
        parent_card_screen.bottom() - card_h - pad
    } else {
        row_center_y_screen - align_y_in_card - pad
    };
    let py_c = raw_y.clamp(dy + 6.0, (dy + dh - ph - 6.0).max(dy + 6.0));
    ((px_c, py_c), side)
}

/// Spawns a standalone frosted-glass popover window shared by Desktop Lyrics and Wallpaper Mode.
/// Pass `focus = false` for cascading child submenus so opening them never steals parent focus.
#[allow(clippy::too_many_arguments)]
pub fn spawn_glass_popover<V: 'static + Render>(
    title: &'static str,
    pos: (f32, f32),
    size_px: (f32, f32),
    dda_transparent: bool,
    focus: bool,
    window: &Window,
    cx: &mut App,
    build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
) -> Option<AnyWindowHandle> {
    let (win_pos, win_size, bg_appearance) = if dda_transparent {
        (
            (pos.0 - OVERLAY_PAD_X, pos.1 - OVERLAY_PAD_TOP),
            (
                size_px.0 + OVERLAY_PAD_X * 2.0,
                size_px.1 + OVERLAY_PAD_TOP + OVERLAY_PAD_BOT,
            ),
            WindowBackgroundAppearance::Transparent,
        )
    } else {
        (pos, size_px, WindowBackgroundAppearance::Blurred)
    };
    let options = WindowOptions {
        inactive_frame_interval: None,
        window_bounds: Some(WindowBounds::Windowed(bounds(
            point(px(win_pos.0), px(win_pos.1)),
            size(px(win_size.0), px(win_size.1)),
        ))),
        titlebar: Some(TitlebarOptions {
            title: Some(title.into()),
            appears_transparent: true,
            traffic_light_position: None,
        }),
        window_background: bg_appearance,
        is_resizable: false,
        is_minimizable: false,
        focus,
        display_id: window.display(cx).map(|d| d.id()),
        ..Default::default()
    };
    if let Ok(child) = cx.open_window_sync(options, move |w, cx| cx.new(|cx| build(w, cx))) {
        let _ = child.update(cx, |_, w, cx| {
            if let Some(h) = oly_ui::win32_window::hwnd_from_window(w) {
                if dda_transparent {
                    oly_ui::win32_window::configure_desktop_overlay(h);
                } else {
                    oly_ui::win32_window::configure_blurred_popover(h);
                }
            }
            cx.notify();
        });
        Some(child.into())
    } else {
        None
    }
}

/// Reusable hidden-window pool slot for a standalone frosted-glass popover.
/// Closes via `SW_HIDE` for instant reopen (<16ms), then automatically destroys
/// its HWND/SwapChain/Atlas once idle past `POPOVER_IDLE_DESTROY_TTL`.
pub const POPOVER_IDLE_DESTROY_TTL: std::time::Duration = std::time::Duration::from_secs(30);

#[derive(Default)]
pub struct ReusablePopover {
    handle: Option<AnyWindowHandle>,
    hwnd: isize,
    dda: bool,
    size_px: (f32, f32),
    visible: bool,
    hidden_since: Option<std::time::Instant>,
}

impl ReusablePopover {
    pub fn is_visible(&mut self, cx: &mut App) -> bool {
        let Some(h) = self.handle else {
            self.visible = false;
            self.hidden_since = None;
            return false;
        };
        if self.hwnd != 0 {
            let shown = oly_ui::win32_window::is_hwnd_visible(self.hwnd);
            if !shown {
                self.visible = false;
                self.hidden_since.get_or_insert_with(std::time::Instant::now);
            }
            return self.visible && shown;
        }
        let alive_and_shown = h
            .update(cx, |_, w, _| {
                oly_ui::win32_window::hwnd_from_window(w)
                    .is_some_and(oly_ui::win32_window::is_hwnd_visible)
            })
            .unwrap_or(self.visible);
        if !alive_and_shown {
            self.visible = false;
            self.hidden_since.get_or_insert_with(std::time::Instant::now);
        }
        self.visible
    }

    pub fn has_hidden_handle(&self) -> bool {
        self.handle.is_some() && !self.visible
    }

    /// Destroys a hidden pooled popover window once it has stayed unused for `max_idle`.
    /// Returns `true` if a pooled window was destroyed.
    pub fn reclaim_if_idle(&mut self, max_idle: std::time::Duration, cx: &mut App) -> bool {
        if self.handle.is_none() || self.visible {
            return false;
        }
        let since = *self.hidden_since.get_or_insert_with(std::time::Instant::now);
        if since.elapsed() >= max_idle {
            self.destroy(cx);
            return true;
        }
        false
    }

    pub fn is_active(&self, cx: &mut App) -> bool {
        if !self.visible {
            return false;
        }
        let Some(h) = self.handle else {
            return false;
        };
        h.update(cx, |_, w, _| {
            oly_ui::win32_window::hwnd_from_window(w)
                .is_some_and(oly_ui::win32_window::is_hwnd_visible)
                && w.is_window_active()
        })
        .unwrap_or(false)
    }

    pub fn contains_cursor(&self, cx: &mut App) -> bool {
        if !self.visible {
            return false;
        }
        let Some(h) = self.handle else {
            return false;
        };
        h.update(cx, |_, w, _| {
            oly_ui::win32_window::hwnd_from_window(w)
                .is_some_and(oly_ui::win32_window::cursor_in_window)
        })
        .unwrap_or(false)
    }

    #[allow(clippy::too_many_arguments)]
    pub fn show_or_spawn<V: 'static + Render>(
        &mut self,
        title: &'static str,
        pos: (f32, f32),
        size_px: (f32, f32),
        dda_transparent: bool,
        focus: bool,
        window: &Window,
        cx: &mut App,
        build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
    ) {
        let size_changed = (self.size_px.0 - size_px.0).abs() > 0.5
            || (self.size_px.1 - size_px.1).abs() > 0.5;
        if self.handle.is_some() && (self.dda != dda_transparent || size_changed) {
            self.destroy(cx);
        }
        if let Some(h) = self.handle {
            let (win_pos, win_size) = if dda_transparent {
                (
                    (pos.0 - OVERLAY_PAD_X, pos.1 - OVERLAY_PAD_TOP),
                    (
                        size_px.0 + OVERLAY_PAD_X * 2.0,
                        size_px.1 + OVERLAY_PAD_TOP + OVERLAY_PAD_BOT,
                    ),
                )
            } else {
                (pos, size_px)
            };
            let reused = h
                .update(cx, |_, w, cx| {
                    if let Some(hwnd) = oly_ui::win32_window::hwnd_from_window(w) {
                        let sf = w.scale_factor().max(1.0);
                        let px_x = (win_pos.0 * sf).round() as i32;
                        let px_y = (win_pos.1 * sf).round() as i32;
                        let px_w = (win_size.0 * sf).round().max(1.0) as i32;
                        let px_h = (win_size.1 * sf).round().max(1.0) as i32;
                        let vp = w.viewport_size();
                        let need_resize = (f32::from(vp.width) - win_size.0).abs() >= 1.0
                            || (f32::from(vp.height) - win_size.1).abs() >= 1.0;
                        // Never call SetWindowPos with a size change synchronously inside an active
                        // GPUI borrow: synchronous WM_SIZE drops `window.bounds_changed(cx)` on
                        // re-entrant borrow failure, leaving `viewport_size()` permanently stale.
                        oly_ui::win32_window::move_window_physical(hwnd, px_x, px_y);
                        oly_ui::win32_window::set_popover_visible(hwnd, true, focus);
                        if need_resize {
                            cx.foreground_executor()
                                .spawn(async move {
                                    oly_ui::win32_window::set_window_rect_physical(
                                        hwnd, px_x, px_y, px_w, px_h,
                                    );
                                })
                                .detach();
                        }
                        w.refresh();
                        cx.refresh_windows();
                        hwnd
                    } else {
                        0
                    }
                })
                .unwrap_or(0);
            if reused != 0 {
                self.hwnd = reused;
                self.visible = true;
                self.hidden_since = None;
                return;
            }
            self.handle = None;
            self.hwnd = 0;
        }
        self.handle = spawn_glass_popover(
            title,
            pos,
            size_px,
            dda_transparent,
            focus,
            window,
            cx,
            build,
        );
        self.hwnd = self
            .handle
            .and_then(|h| {
                h.update(cx, |_, w, _| oly_ui::win32_window::hwnd_from_window(w))
                    .ok()
                    .flatten()
            })
            .unwrap_or(0);
        self.dda = dda_transparent;
        self.size_px = size_px;
        self.visible = self.handle.is_some();
        self.hidden_since = None;
    }

    pub fn hide(&mut self, cx: &mut App) {
        self.visible = false;
        if self.handle.is_some() {
            self.hidden_since.get_or_insert_with(std::time::Instant::now);
        }
        if let Some(h) = self.handle {
            let ok = h
                .update(cx, |_, w, _| {
                    if let Some(hwnd) = oly_ui::win32_window::hwnd_from_window(w) {
                        oly_ui::win32_window::set_popover_visible(hwnd, false, false);
                    }
                })
                .is_ok();
            // Never drop `self.handle` on transient re-entrant borrow failure: hide via HWND directly
            // so the popover is never orphaned and can still be destroyed cleanly later.
            if !ok && self.hwnd != 0 {
                oly_ui::win32_window::set_popover_visible(self.hwnd, false, false);
            }
        }
    }

    pub fn destroy(&mut self, cx: &mut App) {
        self.visible = false;
        self.hidden_since = None;
        let hwnd = std::mem::take(&mut self.hwnd);
        if let Some(h) = self.handle.take() {
            if h.update(cx, |_, w, _| w.remove_window()).is_err() {
                if hwnd != 0 {
                    oly_ui::win32_window::set_popover_visible(hwnd, false, false);
                }
                cx.defer(move |cx| {
                    let _ = h.update(cx, |_, w, _| w.remove_window());
                });
            }
        }
    }
}

/// Horizontal anchor mode when resizing a standalone capsule dock window in-place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DockAnchorAlign {
    Center,
    Left,
}

/// Resizes an active standalone sidecar capsule window in-place without destroying its HWND
/// or losing focus, preserving horizontal anchor alignment and clamping within monitor bounds.
/// Dispatches `SetWindowPos` asynchronously on the foreground executor so `WM_SIZE` runs outside
/// the active GPUI `render`/event borrow and `window.bounds_changed(cx)` always updates `viewport_size()`.
pub fn resize_sidecar_window_anchored(
    window: &Window,
    cx: &App,
    new_card_w: f32,
    new_card_h: f32,
    dda_window: bool,
    align: DockAnchorAlign,
    pending_phys: &mut Option<(i32, i32)>,
) {
    let Some(hwnd) = oly_ui::win32_window::hwnd_from_window(window) else {
        return;
    };
    let (pad_x, pad_top, pad_bot) = if dda_window {
        (OVERLAY_PAD_X, OVERLAY_PAD_TOP, OVERLAY_PAD_BOT)
    } else {
        (0.0, 0.0, 0.0)
    };
    let new_win_w = new_card_w + pad_x * 2.0;
    let new_win_h = new_card_h + pad_top + pad_bot;
    let sf = window.scale_factor().max(1.0);
    let px_w = (new_win_w * sf).round().max(1.0) as i32;
    let px_h = (new_win_h * sf).round().max(1.0) as i32;

    let vp = window.viewport_size();
    let vp_w = f32::from(vp.width).max(1.0);
    let vp_h = f32::from(vp.height).max(1.0);
    let wb = window.bounds();
    let cur_x = f32::from(wb.origin.x);
    let cur_y = f32::from(wb.origin.y);
    let cur_w = f32::from(wb.size.width).max(1.0);
    let cur_h = f32::from(wb.size.height).max(1.0);
    if (vp_w - new_win_w).abs() < 1.0
        && (vp_h - new_win_h).abs() < 1.0
        && (cur_w - new_win_w).abs() < 1.0
        && (cur_h - new_win_h).abs() < 1.0
    {
        *pending_phys = None;
        return;
    }
    if *pending_phys == Some((px_w, px_h)) {
        return;
    }
    *pending_phys = Some((px_w, px_h));

    let cur_card_x = cur_x + pad_x;
    let cur_card_w = (cur_w - pad_x * 2.0).max(1.0);
    let mut next_card_x = match align {
        DockAnchorAlign::Center => cur_card_x + (cur_card_w - new_card_w) * 0.5,
        DockAnchorAlign::Left => cur_card_x,
    };
    let mut next_card_y = cur_y + pad_top;
    if let Some(d) = window.display(cx) {
        let vb = d.visible_bounds();
        let dl = f32::from(vb.origin.x);
        let dt = f32::from(vb.origin.y);
        let dr = dl + f32::from(vb.size.width);
        let db = dt + f32::from(vb.size.height);
        next_card_x = next_card_x.clamp(dl + 8.0, (dr - new_card_w - 8.0).max(dl + 8.0));
        next_card_y = next_card_y.clamp(dt + 8.0, (db - new_card_h - 8.0).max(dt + 8.0));
    }
    let px_x = ((next_card_x - pad_x) * sf).round() as i32;
    let px_y = ((next_card_y - pad_top) * sf).round() as i32;
    cx.foreground_executor()
        .spawn(async move {
            oly_ui::win32_window::set_window_rect_physical(hwnd, px_x, px_y, px_w, px_h);
        })
        .detach();
}

/// Computes the screen-space origin `(card_x, card_y)` for a compact secondary capsule
/// (e.g. 46px Compact Search or Color Swatches) stacked cleanly above or below a parent capsule.
pub fn stacked_capsule_origin(
    parent_card_screen: Box4,
    card_w: f32,
    card_h: f32,
    align: DockAnchorAlign,
    prefer_below: bool,
    window: &Window,
    cx: &App,
) -> (f32, f32) {
    let (dx, dy, dw, dh) = window
        .display(cx)
        .map(|d| {
            let b = d.visible_bounds();
            (
                f32::from(b.origin.x),
                f32::from(b.origin.y),
                f32::from(b.size.width),
                f32::from(b.size.height),
            )
        })
        .unwrap_or((0.0, 0.0, 1920.0, 1080.0));
    let gap = 8.0_f32;
    let raw_x = match align {
        DockAnchorAlign::Center => parent_card_screen.centre().0 - card_w * 0.5,
        DockAnchorAlign::Left => parent_card_screen.x,
    };
    let below_y = parent_card_screen.bottom() + gap;
    let above_y = parent_card_screen.y - card_h - gap;
    let fits_below = below_y + card_h <= dy + dh - 8.0;
    let fits_above = above_y >= dy + 8.0;
    let raw_y = if prefer_below {
        if fits_below || !fits_above { below_y } else { above_y }
    } else if fits_above || !fits_below {
        above_y
    } else {
        below_y
    };
    (
        raw_x.clamp(dx + 8.0, (dx + dw - card_w - 8.0).max(dx + 8.0)),
        raw_y.clamp(dy + 8.0, (dy + dh - card_h - 8.0).max(dy + 8.0)),
    )
}

/// Drives an active [`oly_ui::interaction::StepperRepeat`] while the mouse is held,
/// cancelling it immediately if released. Returns the discrete step delta (`0` if none).
pub fn step_held_repeat(
    repeat: &mut oly_ui::interaction::StepperRepeat,
    holding: bool,
    now_ms: f64,
) -> i32 {
    if !repeat.is_active() {
        return 0;
    }
    if holding && oly_ui::win32_window::is_left_mouse_down() {
        repeat.set_shift(oly_ui::win32_window::is_shift_down());
        repeat.step(now_ms)
    } else {
        repeat.cancel();
        0
    }
}
