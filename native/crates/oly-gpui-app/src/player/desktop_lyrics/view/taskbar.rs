use super::*;

impl DesktopLyricsView {
    /// Synchronizes taskbar-docked desktop lyrics with `Shell_TrayWnd` visibility,
    /// geometry, and Z-order, returning `(tb_vis, tb_slide_y)`.
    pub(super) fn sync_taskbar_docking(
        &mut self,
        now: f64,
        dt: f64,
        sf: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (f32, f32) {
        let is_tb = self.cfg.orientation.is_taskbar();
        self.taskbar_mode_active.store(is_tb, Ordering::Relaxed);
        if is_tb {
            if let Some(hwnd) = win32_window::hwnd_from_window(window) {
                self.taskbar_hwnd.store(hwnd, Ordering::Relaxed);
                if now - self.last_taskbar_poll_ms >= 33.0 {
                    self.last_taskbar_poll_ms = now;
                    if let Some(m) = win32_window::query_taskbar_metrics(hwnd) {
                        self.taskbar_target_vis = m.visible_ratio;
                        let rect_changed = self.last_taskbar_rect_phys != Some(m.rect_phys);
                        self.last_taskbar_rect_phys = Some(m.rect_phys);
                        if m.visible {
                            if self.taskbar_hwnd_hidden {
                                self.taskbar_hwnd_hidden = false;
                                window.defer(cx, move |_, _| {
                                    win32_window::set_window_visible(hwnd, true);
                                    win32_window::raise_above_taskbar(hwnd);
                                });
                            } else if rect_changed || win32_window::is_taskbar_above(hwnd) {
                                window.defer(cx, move |_, _| {
                                    win32_window::raise_above_taskbar(hwnd);
                                });
                            }
                            // Only re-dock geometry when the taskbar is resting fully on-screen
                            // (ratio >= 0.95), avoiding chasing transient auto-hide slide rects.
                            if rect_changed
                                && m.visible_ratio >= 0.95
                                && self.drag.is_none()
                                && self.resize.is_none()
                            {
                                if let Some((tx, ty, tw, th, _)) = taskbar_target_rect_logical(
                                    self.cfg.taskbar_x,
                                    self.cfg.taskbar_w,
                                    sf,
                                    hwnd,
                                ) {
                                    self.last_origin = Some((tx, ty));
                                    self.last_size = Some((tw, th));
                                    self.schedule_window_rect_phys(
                                        hwnd,
                                        (tx * sf).round() as i32,
                                        (ty * sf).round() as i32,
                                        Some(((tw * sf).round() as i32, (th * sf).round() as i32)),
                                        cx,
                                    );
                                }
                            }
                        }
                    }
                }
                let tau_ms = if self.taskbar_target_vis < self.taskbar_vis {
                    42.0_f32
                } else {
                    55.0_f32
                };
                let blend = 1.0 - (-(dt as f32) / tau_ms).exp();
                self.taskbar_vis =
                    (self.taskbar_vis + (self.taskbar_target_vis - self.taskbar_vis) * blend)
                        .clamp(0.0, 1.0);
                if (self.taskbar_vis - self.taskbar_target_vis).abs() < 0.002 {
                    self.taskbar_vis = self.taskbar_target_vis;
                }
                if self.taskbar_target_vis <= 0.001
                    && self.taskbar_vis <= 0.008
                    && !self.taskbar_hwnd_hidden
                    && !self.prune_closed_popovers(cx).0
                {
                    self.taskbar_hwnd_hidden = true;
                    self.hide_popovers(cx);
                    window.defer(cx, move |_, _| {
                        win32_window::set_window_visible(hwnd, false);
                    });
                }
            }
            let tb_vis = smoothstep01(self.taskbar_vis);
            (tb_vis, (1.0 - tb_vis) * 16.0)
        } else {
            self.taskbar_vis = 1.0;
            self.taskbar_target_vis = 1.0;
            if self.taskbar_hwnd_hidden {
                self.taskbar_hwnd_hidden = false;
                if let Some(hwnd) = win32_window::hwnd_from_window(window) {
                    window.defer(cx, move |_, _| {
                        win32_window::set_window_visible(hwnd, true);
                    });
                }
            }
            (1.0, 0.0)
        }
    }
}
