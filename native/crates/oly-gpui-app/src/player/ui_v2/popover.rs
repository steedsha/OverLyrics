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
    if let Ok((child, _)) =
        gpui_kit::open_window(options, cx, move |w, cx| cx.new(|cx| build(w, cx)))
    {
        if let Some(root) = child.downcast::<gpui_kit::base::Root>() {
            let _ = root.update(cx, |r, w, cx| {
                r.style().background = Some(gpui_kit::transparent_black().into());
                if let Some(h) = oly_ui::win32_window::hwnd_from_window(w) {
                    if dda_transparent {
                        oly_ui::win32_window::configure_desktop_overlay(h);
                    } else {
                        oly_ui::win32_window::configure_blurred_popover(h);
                    }
                }
                cx.notify();
            });
        }
        Some(child)
    } else {
        None
    }
}

/// Reusable hidden-window pool slot for a standalone frosted-glass popover.
/// Closes via `SW_HIDE` instead of destroying the HWND/SwapChain so subsequent opens
/// skip OS window + D3D11 + DirectComposition cold startup (<16ms).
#[derive(Default)]
pub struct ReusablePopover {
    handle: Option<AnyWindowHandle>,
    hwnd: isize,
    dda: bool,
    size_px: (f32, f32),
    visible: bool,
}

impl ReusablePopover {
    pub fn is_visible(&mut self, cx: &mut App) -> bool {
        let Some(h) = self.handle else {
            self.visible = false;
            return false;
        };
        if self.hwnd != 0 {
            let shown = oly_ui::win32_window::is_hwnd_visible(self.hwnd);
            if !shown {
                self.visible = false;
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
        }
        self.visible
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
                        oly_ui::win32_window::set_window_rect_physical(
                            hwnd,
                            (win_pos.0 * sf).round() as i32,
                            (win_pos.1 * sf).round() as i32,
                            (win_size.0 * sf).round().max(1.0) as i32,
                            (win_size.1 * sf).round().max(1.0) as i32,
                        );
                        oly_ui::win32_window::set_popover_visible(hwnd, true, focus);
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
    }

    pub fn hide(&mut self, cx: &mut App) {
        self.visible = false;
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
