use super::*;

#[derive(Clone, Copy, Debug)]
pub(super) struct DragState {
    pub(super) start_cursor_phys: (i32, i32),
    pub(super) start_origin_logical: (f32, f32),
    pub(super) snapped_x: bool,
    pub(super) snapped_y: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct ResizeEdges {
    pub(super) left: bool,
    pub(super) right: bool,
    pub(super) top: bool,
    pub(super) bottom: bool,
}

impl ResizeEdges {
    pub(super) fn any(self) -> bool {
        self.left || self.right || self.top || self.bottom
    }

    pub(super) fn cursor_style(self) -> Option<CursorStyle> {
        match (self.left, self.right, self.top, self.bottom) {
            (true, false, true, false) | (false, true, false, true) => {
                Some(CursorStyle::ResizeUpLeftDownRight)
            }
            (false, true, true, false) | (true, false, false, true) => {
                Some(CursorStyle::ResizeUpRightDownLeft)
            }
            (true, false, false, false) | (false, true, false, false) => {
                Some(CursorStyle::ResizeLeftRight)
            }
            (false, false, true, false) | (false, false, false, true) => {
                Some(CursorStyle::ResizeUpDown)
            }
            _ => None,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub(super) struct ResizeState {
    pub(super) edges: ResizeEdges,
    pub(super) start_cursor_phys: (i32, i32),
    pub(super) start_rect_phys: (i32, i32, i32, i32),
    pub(super) last_applied_phys: (i32, i32, i32, i32),
}

impl DesktopLyricsView {
    /// Coalesces window move/resize onto the next foreground executor tick so
    /// Win32 `SetWindowPos` -> `WM_SIZE`/`WM_MOVE` never re-enters `Window::draw`.
    pub(super) fn schedule_window_rect_phys(
        &self,
        hwnd: isize,
        x: i32,
        y: i32,
        size: Option<(i32, i32)>,
        cx: &mut Context<Self>,
    ) {
        *self
            .pending_rect_phys
            .lock()
            .unwrap_or_else(|e| e.into_inner()) = Some((hwnd, x, y, size));
        if self.rect_apply_scheduled.swap(true, Ordering::SeqCst) {
            return;
        }
        let pending = self.pending_rect_phys.clone();
        let scheduled = self.rect_apply_scheduled.clone();
        cx.foreground_executor()
            .spawn(async move {
                scheduled.store(false, Ordering::SeqCst);
                let target = pending.lock().unwrap_or_else(|e| e.into_inner()).take();
                if let Some((h, px_x, px_y, sz)) = target {
                    if let Some((pw, ph)) = sz {
                        win32_window::set_window_rect_physical(h, px_x, px_y, pw, ph);
                    } else {
                        win32_window::move_window_physical(h, px_x, px_y);
                    }
                }
            })
            .detach();
    }


    pub(super) fn hit_resize_edges(
        x: f32,
        y: f32,
        win_w: f32,
        win_h: f32,
        taskbar: bool,
    ) -> ResizeEdges {
        let m = 10.0_f32;
        ResizeEdges {
            left: x <= m,
            right: x >= win_w - m,
            top: !taskbar && y <= m,
            bottom: !taskbar && y >= win_h - m,
        }
    }

    pub(super) fn step_drag_and_resize(
        &mut self,
        sf: f32,
        win_w: f32,
        win_h: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (bool, bool) {
        let mut snap_guide_x = false;
        let mut snap_guide_y = false;
        if let Some(mut rs) = self.resize {
            if !self.cfg.locked && win32_window::is_left_mouse_down() {
                if let (Some(hwnd), Some((cx_p, cy_p))) = (
                    win32_window::hwnd_from_window(window),
                    win32_window::cursor_screen_pos(),
                ) {
                    let (disp_w, disp_h) = window
                        .display(cx)
                        .map(|d| {
                            let b = d.visible_bounds();
                            (f32::from(b.size.width), f32::from(b.size.height))
                        })
                        .unwrap_or((1920.0, 1080.0));
                    let (min_w, min_h) = self.cfg.orientation.min_window_size();
                    let (max_w, max_h) = self.cfg.orientation.max_window_size_for_display(disp_w, disp_h);
                    let min_w_p = (min_w * sf).round() as i32;
                    let min_h_p = (min_h * sf).round() as i32;
                    let max_w_p = (max_w * sf).round().max(min_w_p as f32) as i32;
                    let max_h_p = (max_h * sf).round().max(min_h_p as f32) as i32;

                    let dx_p = cx_p - rs.start_cursor_phys.0;
                    let dy_p = cy_p - rs.start_cursor_phys.1;
                    let (sx_p, sy_p, sw_p, sh_p) = rs.start_rect_phys;
                    let mut nx_p = sx_p;
                    let mut ny_p = sy_p;
                    let mut nw_p = sw_p;
                    let mut nh_p = sh_p;
                    if rs.edges.right {
                        nw_p = (sw_p + dx_p).clamp(min_w_p, max_w_p);
                    } else if rs.edges.left {
                        let right_p = sx_p + sw_p;
                        nw_p = (sw_p - dx_p).clamp(min_w_p, max_w_p);
                        nx_p = right_p - nw_p;
                    }
                    if rs.edges.bottom {
                        nh_p = (sh_p + dy_p).clamp(min_h_p, max_h_p);
                    } else if rs.edges.top {
                        let bottom_p = sy_p + sh_p;
                        nh_p = (sh_p - dy_p).clamp(min_h_p, max_h_p);
                        ny_p = bottom_p - nh_p;
                    }
                    let target_phys = (nx_p, ny_p, nw_p, nh_p);
                    self.last_origin = Some((nx_p as f32 / sf, ny_p as f32 / sf));
                    self.last_size = Some((nw_p as f32 / sf, nh_p as f32 / sf));
                    if target_phys != rs.last_applied_phys {
                        rs.last_applied_phys = target_phys;
                        self.resize = Some(rs);
                        self.schedule_window_rect_phys(
                            hwnd,
                            nx_p,
                            ny_p,
                            Some((nw_p, nh_p)),
                            cx,
                        );
                    }
                }
            } else {
                self.resize = None;
                if let Some((ox, oy)) = self.last_origin {
                    self.cfg.set_pos(ox, oy);
                }
                if let Some((rw, rh)) = self.last_size {
                    self.cfg.set_size(rw, rh);
                }
                self.bridge.set_cfg(self.cfg.clone());
                self.bridge
                    .push(DesktopCommand::SaveConfig(self.cfg.clone()));
            }
        } else if let Some(mut drag) = self.drag {
            if !self.cfg.locked && win32_window::is_left_mouse_down() {
                if let (Some(hwnd), Some((cx_p, cy_p))) = (
                    win32_window::hwnd_from_window(window),
                    win32_window::cursor_screen_pos(),
                ) {
                    let dx = (cx_p - drag.start_cursor_phys.0) as f32 / sf;
                    let dy = (cy_p - drag.start_cursor_phys.1) as f32 / sf;
                    let raw_x = drag.start_origin_logical.0 + dx;
                    let (nx, ny, sx, sy) = if self.cfg.orientation.is_taskbar() {
                        let (min_x, max_x, locked_y) = self
                            .last_taskbar_rect_phys
                            .map(|(tx, ty, tw, _)| {
                                let tx_l = tx as f32 / sf;
                                let tw_l = tw as f32 / sf;
                                let ty_l = ty as f32 / sf;
                                (
                                    tx_l - win_w * 0.5,
                                    tx_l + tw_l - win_w * 0.5,
                                    ty_l,
                                )
                            })
                            .unwrap_or((0.0, 4000.0, drag.start_origin_logical.1));
                        (raw_x.clamp(min_x, max_x), locked_y, false, false)
                    } else {
                        let raw_y = drag.start_origin_logical.1 + dy;
                        snap_and_clamp_drag(
                            raw_x,
                            raw_y,
                            win_w,
                            win_h,
                            drag.snapped_x,
                            drag.snapped_y,
                            window,
                            cx,
                        )
                    };
                    drag.snapped_x = sx;
                    drag.snapped_y = sy;
                    snap_guide_x = sx;
                    snap_guide_y = sy;
                    self.drag = Some(drag);
                    self.last_origin = Some((nx, ny));
                    self.schedule_window_rect_phys(
                        hwnd,
                        (nx * sf).round() as i32,
                        (ny * sf).round() as i32,
                        None,
                        cx,
                    );
                }
            } else {
                self.drag = None;
                if let Some((ox, oy)) = self.last_origin {
                    self.cfg.set_pos(ox, oy);
                    self.bridge.set_cfg(self.cfg.clone());
                    self.bridge
                        .push(DesktopCommand::SaveConfig(self.cfg.clone()));
                }
            }
        } else {
            let wb = window.bounds();
            let cur_origin = (f32::from(wb.origin.x), f32::from(wb.origin.y));
            if self.last_origin.is_none() {
                self.last_origin = Some(cur_origin);
            }
        }
        (snap_guide_x, snap_guide_y)
    }
}

pub fn default_origin_for(
    orientation: DesktopOrientation,
    window: &Window,
    cx: &App,
) -> (f32, f32) {
    let (w, h) = orientation.window_size();
    let (dx, dy, dw, dh) = window
        .display(cx)
        .map(|d| {
            let b = d.bounds();
            (
                f32::from(b.origin.x),
                f32::from(b.origin.y),
                f32::from(b.size.width),
                f32::from(b.size.height),
            )
        })
        .unwrap_or((0.0, 0.0, 1920.0, 1080.0));
    match orientation {
        DesktopOrientation::Horizontal => (dx + (dw - w) * 0.5, dy + dh - h - 72.0),
        DesktopOrientation::Vertical => (dx + dw - w - 28.0, dy + (dh - h) * 0.5),
        DesktopOrientation::Taskbar => (dx + 16.0, dy + dh - h),
    }
}

/// Computes the logical taskbar-docked rectangle `(x, y, w, h, visible)` from live Win32 taskbar metrics.
/// When taskbar icons are centered (Win11 default), defaults to the open left zone; when left-aligned
/// (Win10 or Win11 left-aligned), defaults to the open center zone.
pub fn taskbar_target_rect_logical(
    saved_x: Option<f32>,
    saved_w: Option<f32>,
    sf: f32,
    self_hwnd: isize,
) -> Option<(f32, f32, f32, f32, bool)> {
    let m = win32_window::query_taskbar_metrics(self_hwnd)?;
    let s = sf.max(0.5);
    let tx = m.rect_phys.0 as f32 / s;
    let ty = m.rect_phys.1 as f32 / s;
    let tw = (m.rect_phys.2 as f32 / s).max(TASKBAR_MIN_W);
    let th = (m.rect_phys.3 as f32 / s).clamp(TASKBAR_MIN_H, TASKBAR_MAX_H);
    let max_w = (tw * 0.45).max(TASKBAR_MIN_W).min(TASKBAR_MAX_W);
    let w = saved_w.unwrap_or(TASKBAR_DEFAULT_W).clamp(TASKBAR_MIN_W, max_w);
    let def_x = if m.centered_icons {
        tx + 16.0
    } else {
        tx + (tw - w) * 0.5
    };
    let min_x = tx - w * 0.5;
    let max_x = tx + tw - w * 0.5;
    let x = saved_x.unwrap_or(def_x).clamp(min_x, max_x);
    Some((x, ty, w, th, m.visible))
}

pub fn clamp_origin(
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    window: &Window,
    cx: &App,
) -> (f32, f32) {
    let Some(d) = window.display(cx) else {
        return (x, y);
    };
    let b = d.bounds();
    let min_x = f32::from(b.origin.x);
    let min_y = f32::from(b.origin.y);
    let max_x = (min_x + f32::from(b.size.width) - w).max(min_x);
    let max_y = (min_y + f32::from(b.size.height) - h).max(min_y);
    (x.clamp(min_x, max_x), y.clamp(min_y, max_y))
}

/// Resolves a saved desktop-lyrics origin across all currently connected displays.
/// If the saved rectangle falls outside every visible work area (e.g. a monitor was
/// disconnected), safely falls back to the primary display's default position.
pub fn resolve_restored_origin(
    saved: Option<(f32, f32)>,
    w: f32,
    h: f32,
    orientation: DesktopOrientation,
    window: &Window,
    cx: &App,
) -> ((f32, f32), Option<DisplayId>) {
    let sf = window.scale_factor().max(0.5);
    let hwnd = win32_window::hwnd_from_window(window).unwrap_or(0);
    resolve_restored_origin_cx(saved, w, h, orientation, sf, hwnd, cx)
}

/// Window-handle-free variant of [`resolve_restored_origin`] so tray/background
/// actions can open Desktop Lyrics even when the main window is minimized or hidden.
pub fn resolve_restored_origin_cx(
    saved: Option<(f32, f32)>,
    w: f32,
    h: f32,
    orientation: DesktopOrientation,
    scale_factor: f32,
    fallback_hwnd: isize,
    cx: &App,
) -> ((f32, f32), Option<DisplayId>) {
    if orientation.is_taskbar() {
        let sf = scale_factor.max(0.5);
        if let Some((tx, ty, _, _, _)) =
            taskbar_target_rect_logical(saved.map(|p| p.0), Some(w), sf, fallback_hwnd)
        {
            return ((tx, ty), cx.primary_display().map(|d| d.id()));
        }
    }
    let displays = cx.displays();
    if let Some((sx, sy)) = saved {
        let mut best: Option<(f32, (f32, f32), DisplayId)> = None;
        for d in &displays {
            let vb = d.visible_bounds();
            let dx = f32::from(vb.origin.x);
            let dy = f32::from(vb.origin.y);
            let dw = f32::from(vb.size.width).max(1.0);
            let dh = f32::from(vb.size.height).max(1.0);
            let ox = (sx + w).min(dx + dw) - sx.max(dx);
            let oy = (sy + h).min(dy + dh) - sy.max(dy);
            if ox >= 48.0 && oy >= 32.0 {
                let area = ox * oy;
                // Keep the same 64px reachable margin used by `snap_axis` so partially
                // off-screen positions restore accurately instead of jumping back inside.
                let min_x = dx - w + 64.0;
                let max_x = dx + dw - 64.0;
                let min_y = dy - h + 64.0;
                let max_y = dy + dh - 64.0;
                let cx_pos = if min_x <= max_x { sx.clamp(min_x, max_x) } else { dx };
                let cy_pos = if min_y <= max_y { sy.clamp(min_y, max_y) } else { dy };
                let clamped = (cx_pos, cy_pos);
                if best.is_none_or(|(best_area, _, _)| area > best_area) {
                    best = Some((area, clamped, d.id()));
                }
            }
        }
        if let Some((_, pos, did)) = best {
            return (pos, Some(did));
        }
    }
    if let Some(primary) = cx.primary_display().or_else(|| displays.first().cloned()) {
        let vb = primary.visible_bounds();
        let dx = f32::from(vb.origin.x);
        let dy = f32::from(vb.origin.y);
        let dw = f32::from(vb.size.width).max(1.0);
        let dh = f32::from(vb.size.height).max(1.0);
        let (def_x, def_y) = match orientation {
            DesktopOrientation::Horizontal => (dx + (dw - w) * 0.5, dy + dh - h - 48.0),
            DesktopOrientation::Vertical => (dx + dw - w - 28.0, dy + (dh - h) * 0.5),
            DesktopOrientation::Taskbar => (dx + 16.0, dy + dh - h),
        };
        let max_x = (dx + dw - w).max(dx);
        let max_y = (dy + dh - h).max(dy);
        return ((def_x.clamp(dx, max_x), def_y.clamp(dy, max_y)), Some(primary.id()));
    }
    let (def_x, def_y) = match orientation {
        DesktopOrientation::Horizontal => ((1920.0 - w) * 0.5, 1080.0 - h - 72.0),
        DesktopOrientation::Vertical => (1920.0 - w - 28.0, (1080.0 - h) * 0.5),
        DesktopOrientation::Taskbar => (16.0, 1080.0 - h),
    };
    (
        (def_x.clamp(0.0, (1920.0 - w).max(0.0)), def_y.clamp(0.0, (1080.0 - h).max(0.0))),
        None,
    )
}

pub(in crate::player::desktop_lyrics) fn snap_axis(
    raw: f32,
    win_len: f32,
    disp_origin: f32,
    disp_len: f32,
    was_snapped: bool,
) -> (f32, bool) {
    let start_pos = disp_origin;
    let center_pos = disp_origin + (disp_len - win_len) * 0.5;
    let end_pos = disp_origin + disp_len - win_len;
    let threshold = if was_snapped { 18.0 } else { 12.0 };
    for target in [start_pos, end_pos, center_pos] {
        if (raw - target).abs() <= threshold {
            return (target, true);
        }
    }
    let min_v = disp_origin - win_len + 64.0;
    let max_v = disp_origin + disp_len - 64.0;
    if min_v > max_v {
        return (disp_origin, false);
    }
    (raw.clamp(min_v, max_v), false)
}

pub(crate) fn snap_and_clamp_drag(
    raw_x: f32,
    raw_y: f32,
    win_w: f32,
    win_h: f32,
    was_sx: bool,
    was_sy: bool,
    window: &Window,
    cx: &App,
) -> (f32, f32, bool, bool) {
    let Some(d) = window.display(cx) else {
        return (raw_x, raw_y, false, false);
    };
    let b = d.visible_bounds();
    let (nx, sx) = snap_axis(
        raw_x,
        win_w,
        f32::from(b.origin.x),
        f32::from(b.size.width),
        was_sx,
    );
    let (ny, sy) = snap_axis(
        raw_y,
        win_h,
        f32::from(b.origin.y),
        f32::from(b.size.height),
        was_sy,
    );
    (nx, ny, sx, sy)
}

#[cfg(test)]
mod tests {
    use super::{DesktopLyricsView, snap_axis};

    #[test]
    fn hit_resize_edges_detects_corners_sides_and_interior() {
        let tl = DesktopLyricsView::hit_resize_edges(4.0, 5.0, 600.0, 120.0, false);
        assert!(tl.left && tl.top && !tl.right && !tl.bottom && tl.any());
        assert!(tl.cursor_style().is_some());

        let tb_tl = DesktopLyricsView::hit_resize_edges(4.0, 5.0, 600.0, 48.0, true);
        assert!(tb_tl.left && !tb_tl.top && !tb_tl.right && !tb_tl.bottom && tb_tl.any());

        let right = DesktopLyricsView::hit_resize_edges(596.0, 60.0, 600.0, 120.0, false);
        assert!(right.right && !right.left && !right.top && !right.bottom && right.any());
        assert!(right.cursor_style().is_some());

        let mid = DesktopLyricsView::hit_resize_edges(300.0, 60.0, 600.0, 120.0, false);
        assert!(!mid.any());
        assert!(mid.cursor_style().is_none());
    }

    #[test]
    fn snap_axis_handles_negative_secondary_monitor_coordinates() {
        // Left-side secondary monitor [-1920..0]: center for 600px window is -1260.
        let (x_center, snapped) = snap_axis(-1252.0, 600.0, -1920.0, 1920.0, false);
        assert!(snapped);
        assert!((x_center - (-1260.0)).abs() < 0.01);

        // Far outside left edge clamps so at least 64px stays reachable on monitor.
        let (x_clamped, snapped_far) = snap_axis(-3000.0, 600.0, -1920.0, 1920.0, false);
        assert!(!snapped_far);
        assert!((x_clamped - (-1920.0 - 600.0 + 64.0)).abs() < 0.01);
    }
}
