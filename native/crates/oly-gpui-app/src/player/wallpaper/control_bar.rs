//! Minimalist draggable liquid-glass floating control bar for Wallpaper Mode.
//!
//! - Collapsed rest state: sleek glass progress capsule showing live track progress.
//! - Hover / active state: smoothly expands (~400ms) into a 7-button liquid-glass pill:
//!   `[Pin] [Volume] [Prev] [Play/Pause] [Next] [More] [Close]`
//! - Non-topmost by default; Pin button toggles `HWND_TOPMOST` with pure white highlight.
//! - Liquid-glass bubble feedback on buttons; dragging (>4px) moves the whole bar with
//!   edge/center snapping while keeping the bubble held.
//! - Reuses `DesktopVolumePopover` and `DesktopLyricsPickerPopover` (420px dynamic height)
//!   and adds bounded elastic drag (`PressGesture` + `Elastic`) to `WallpaperMorePopover`.

use std::collections::HashMap;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Instant;

use gpui_kit::{
    App, BorderStyle, BoxShadow, ContentMask, Context, Corners, Edges, Hsla,
    InteractiveElement, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement, Render, Styled, Window, bounds, canvas,
    div, linear_color_stop, linear_gradient, point, px, quad, rgb, size,
};
use oly_core::scroll::{Spring, SpringParams};
use oly_ui::chrome;
use oly_ui::color::smoothstep01;
use oly_ui::interaction::{Feedback, state_icon_spring};
use oly_ui::win32_window;

use super::{SharedWallpaperBridge, WallpaperCommand};
use crate::player::desktop_lyrics::{
    DesktopCommand, DesktopVolumePopover, PickerHostTarget, SharedDesktopBridge,
    open_or_resize_lyrics_picker, snap_and_clamp_drag,
};
use crate::player::icons::{self, Icon};
use crate::player::model::{Box4, ThemeMode};
use crate::player::ui_v2;

use super::cover_popover::{COVER_CARD_H, COVER_CARD_W, COVER_PAD, WallpaperCoverPopover};
use super::more_popover::{MORE_WIN_H, MORE_WIN_W, WallpaperMorePopover};

pub const CONTROL_BAR_W: f32 = 316.0;
pub const CONTROL_BAR_H: f32 = 78.0;
const PILL_PAD: f32 = 10.0;
const COLLAPSED_W: f32 = 148.0;
const COLLAPSED_H: f32 = 12.0;
const COLLAPSE_DELAY_MS: f64 = 420.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum BarBtn {
    Pin,
    Volume,
    Prev,
    Play,
    Next,
    More,
    Close,
}

#[derive(Clone, Copy)]
struct DragState {
    start_cursor_phys: (i32, i32),
    start_origin_logical: (f32, f32),
    snapped_x: bool,
    snapped_y: bool,
    moved: bool,
}

pub struct WallpaperControlBar {
    wp_bridge: Arc<SharedWallpaperBridge>,
    dl_bridge: Arc<SharedDesktopBridge>,
    configured: bool,
    hwnd: isize,
    pinned: bool,
    expand_spring: Spring,
    hover_leave_ms: Option<f64>,
    play_morph: oly_ui::spring::Spring,
    cursor: Option<(f32, f32)>,
    pressed: Option<BarBtn>,
    drag: Option<DragState>,
    seek_dragging: bool,
    seek_preview_frac: Option<f32>,
    progress_rect: Box4,
    progress_fb: Feedback,
    feedback: HashMap<BarBtn, Feedback>,
    hits: Vec<(BarBtn, Box4)>,
    volume_popover: ui_v2::ReusablePopover,
    more_popover: ui_v2::ReusablePopover,
    picker_popover: ui_v2::ReusablePopover,
    last_picker_more_rect: Box4,
    pending_picker_resize: Option<bool>,
    pending_picker_close: bool,
    cover_popover: ui_v2::ReusablePopover,
    cover_open_flag: Arc<AtomicBool>,
    picker_open_flag: Arc<AtomicBool>,
    cover_locked: bool,
    more_closed_flag: Arc<AtomicBool>,
    idle_poll_pending: bool,
    dda_glass: ui_v2::SidecarDdaGlass,
    started: Instant,
    last_ms: f64,
}

impl WallpaperControlBar {
    pub fn new(
        wp_bridge: Arc<SharedWallpaperBridge>,
        dl_bridge: Arc<SharedDesktopBridge>,
    ) -> Self {
        let mut expand_spring = Spring::new(0.0);
        // Snappy Dynamic-Island style bloom (switches to critically damped on collapse).
        expand_spring.update_params(SpringParams::new(260.0, 26.5));
        Self {
            wp_bridge,
            dl_bridge,
            configured: false,
            hwnd: 0,
            pinned: false,
            expand_spring,
            hover_leave_ms: None,
            play_morph: state_icon_spring(0.0),
            cursor: None,
            pressed: None,
            drag: None,
            seek_dragging: false,
            seek_preview_frac: None,
            progress_rect: Box4::default(),
            progress_fb: Feedback::default(),
            feedback: HashMap::new(),
            hits: Vec::new(),
            volume_popover: ui_v2::ReusablePopover::default(),
            more_popover: ui_v2::ReusablePopover::default(),
            picker_popover: ui_v2::ReusablePopover::default(),
            last_picker_more_rect: Box4::default(),
            pending_picker_resize: None,
            pending_picker_close: false,
            cover_popover: ui_v2::ReusablePopover::default(),
            cover_open_flag: Arc::new(AtomicBool::new(false)),
            picker_open_flag: Arc::new(AtomicBool::new(false)),
            cover_locked: false,
            more_closed_flag: Arc::new(AtomicBool::new(false)),
            idle_poll_pending: false,
            dda_glass: ui_v2::SidecarDdaGlass::default(),
            started: Instant::now(),
            last_ms: 0.0,
        }
    }

    fn hit_at(&self, x: f32, y: f32) -> Option<BarBtn> {
        self.hits
            .iter()
            .find(|(_, r)| r.contains(x, y))
            .map(|(b, _)| *b)
    }

    fn clear_picker_manual_search(&self) {
        if self.dl_bridge.reset_manual_search_ui_if_owned(crate::player::desktop_lyrics::PickerOwner::Wallpaper) {
            self.dl_bridge.push(DesktopCommand::ClearManualSearch);
        }
    }

    /// Destroys all pooled popover windows permanently (called when exiting Wallpaper Mode).
    pub(crate) fn close_popovers(&mut self, cx: &mut App) {
        self.cover_locked = false;
        self.cover_open_flag.store(false, Ordering::SeqCst);
        self.picker_open_flag.store(false, Ordering::SeqCst);
        self.pending_picker_resize = None;
        self.pending_picker_close = false;
        self.clear_picker_manual_search();
        self.volume_popover.destroy(cx);
        self.more_popover.destroy(cx);
        self.picker_popover.destroy(cx);
        self.cover_popover.destroy(cx);
    }

    /// Hides all pooled popovers (`SW_HIDE`) for instant reuse on next open.
    pub(super) fn hide_popovers(&mut self, cx: &mut App) {
        self.cover_locked = false;
        self.cover_open_flag.store(false, Ordering::SeqCst);
        self.picker_open_flag.store(false, Ordering::SeqCst);
        self.pending_picker_resize = None;
        self.pending_picker_close = false;
        self.clear_picker_manual_search();
        self.volume_popover.hide(cx);
        self.more_popover.hide(cx);
        self.picker_popover.hide(cx);
        self.cover_popover.hide(cx);
    }

    pub(super) fn close_side_popovers(&mut self, cx: &mut App) {
        self.cover_locked = false;
        self.cover_open_flag.store(false, Ordering::SeqCst);
        self.picker_open_flag.store(false, Ordering::SeqCst);
        self.pending_picker_resize = None;
        self.pending_picker_close = false;
        self.clear_picker_manual_search();
        self.picker_popover.hide(cx);
        self.cover_popover.hide(cx);
    }

    fn any_popover_alive(&mut self, cx: &mut App) -> bool {
        let vol = self.volume_popover.is_visible(cx);
        let more = self.more_popover.is_visible(cx);
        let picker = self.picker_popover.is_visible(cx);
        let cover = self.cover_popover.is_visible(cx);
        self.cover_open_flag.store(cover, Ordering::SeqCst);
        self.picker_open_flag.store(picker, Ordering::SeqCst);
        if !cover {
            self.cover_locked = false;
        }
        vol || more || picker || cover
    }

    pub(crate) fn dismiss_cascade_if_inactive(&mut self, cx: &mut App) {
        let any_active = self.more_popover.is_active(cx)
            || self.cover_popover.is_active(cx)
            || self.picker_popover.is_active(cx);
        if !any_active {
            self.hide_popovers(cx);
        }
    }

    pub(crate) fn request_resize_picker(&mut self, focus: bool, cx: &mut Context<Self>) {
        self.pending_picker_resize = Some(focus);
        cx.notify();
    }

    pub(crate) fn request_close_picker(&mut self, cx: &mut Context<Self>) {
        self.pending_picker_close = true;
        cx.notify();
    }

    fn popover_origin(
        &self,
        anchor: Box4,
        pw: f32,
        ph: f32,
        window: &Window,
        cx: &App,
    ) -> (f32, f32) {
        let wb = window.bounds();
        let wx = f32::from(wb.origin.x);
        let wy = f32::from(wb.origin.y);
        let wh = f32::from(wb.size.height);
        let mut x = wx + anchor.x + (anchor.w - pw) * 0.5;
        let mut y = wy + wh + 4.0;
        if let Some(d) = window.display(cx) {
            let vb = d.visible_bounds();
            let dl = f32::from(vb.origin.x);
            let dt = f32::from(vb.origin.y);
            let dr = dl + f32::from(vb.size.width);
            let db = dt + f32::from(vb.size.height);
            if y + ph > db - 8.0 && wy - ph - 4.0 >= dt + 8.0 {
                y = wy - ph - 4.0;
            }
            x = x.clamp(dl + 8.0, (dr - pw - 8.0).max(dl + 8.0));
            y = y.clamp(dt + 8.0, (db - ph - 8.0).max(dt + 8.0));
        }
        (x, y)
    }

    fn toggle_volume(&mut self, anchor: Box4, window: &mut Window, cx: &mut Context<Self>) {
        if self.volume_popover.is_visible(cx) {
            self.volume_popover.hide(cx);
            return;
        }
        if self.dl_bridge.was_volume_recently_closed() {
            return;
        }
        self.hide_popovers(cx);
        self.dl_bridge.push(DesktopCommand::OpenVolume);
        let (pw, ph) = (
            crate::player::desktop_lyrics::VOLUME_POPOVER_W,
            crate::player::desktop_lyrics::VOLUME_POPOVER_H,
        );
        let pos = self.popover_origin(anchor, pw, ph, window, cx);
        let dda = self.dl_bridge.read_snapshot().display.desktop_refraction;
        let bridge = self.dl_bridge.clone();
        self.volume_popover.show_or_spawn(
            "OverLyrics Wallpaper Volume",
            pos,
            (pw, ph),
            dda,
            true,
            window,
            cx,
            move |_, cx| DesktopVolumePopover::new(bridge, cx),
        );
    }

    fn toggle_more(&mut self, anchor: Box4, window: &mut Window, cx: &mut Context<Self>) {
        if self.more_popover.is_visible(cx) {
            self.hide_popovers(cx);
            return;
        }
        if self.more_closed_flag.swap(false, Ordering::SeqCst) {
            return;
        }
        self.hide_popovers(cx);
        let (pw, ph) = (MORE_WIN_W, MORE_WIN_H);
        let pos = self.popover_origin(anchor, pw, ph, window, cx);
        let dda = self.dl_bridge.read_snapshot().display.desktop_refraction;
        let wp = self.wp_bridge.clone();
        let dl = self.dl_bridge.clone();
        let bar_weak = cx.entity().downgrade();
        let cover_open_flag = self.cover_open_flag.clone();
        let picker_open_flag = self.picker_open_flag.clone();
        let closed_flag = self.more_closed_flag.clone();
        self.more_popover.show_or_spawn(
            "OverLyrics Wallpaper More",
            pos,
            (pw, ph),
            dda,
            true,
            window,
            cx,
            move |_, cx| {
                WallpaperMorePopover::new(
                    wp,
                    dl,
                    bar_weak,
                    cover_open_flag,
                    picker_open_flag,
                    closed_flag,
                    cx,
                )
            },
        );
    }

    pub(super) fn open_cover_side(
        &mut self,
        more_rect: Box4,
        row_center_y: f32,
        lock: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.more_popover.is_visible(cx) {
            return;
        }
        if lock {
            if self.cover_popover.is_visible(cx) && self.cover_locked {
                self.cover_popover.hide(cx);
                self.cover_locked = false;
                self.cover_open_flag.store(false, Ordering::SeqCst);
                return;
            }
            self.cover_locked = true;
        }
        if self.cover_popover.is_visible(cx) {
            self.cover_open_flag.store(true, Ordering::SeqCst);
            return;
        }
        self.picker_popover.hide(cx);
        self.picker_open_flag.store(false, Ordering::SeqCst);
        let (pw, ph) = (COVER_CARD_W + COVER_PAD * 2.0, COVER_CARD_H + COVER_PAD * 2.0);
        let (pos, _) = ui_v2::side_popover_origin(
            more_rect,
            row_center_y,
            COVER_CARD_W,
            COVER_CARD_H,
            COVER_PAD,
            COVER_CARD_H * 0.5,
            false,
            1,
            window,
            cx,
        );
        let dda = self.dl_bridge.read_snapshot().display.desktop_refraction;
        let wp = self.wp_bridge.clone();
        let dl = self.dl_bridge.clone();
        let bar_weak = cx.entity().downgrade();
        let open_flag = self.cover_open_flag.clone();
        open_flag.store(true, Ordering::SeqCst);
        self.cover_popover.show_or_spawn(
            "OverLyrics Wallpaper Cover",
            pos,
            (pw, ph),
            dda,
            false,
            window,
            cx,
            move |_, cx| WallpaperCoverPopover::new(wp, dl, bar_weak, open_flag, cx),
        );
    }

    pub(super) fn close_cover_hover(&mut self, cx: &mut App) {
        if self.cover_locked {
            return;
        }
        if self.cover_popover.contains_cursor(cx) {
            return;
        }
        self.cover_popover.hide(cx);
        self.cover_open_flag.store(false, Ordering::SeqCst);
    }

    pub(super) fn toggle_picker_side(
        &mut self,
        more_rect: Box4,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.picker_popover.is_visible(cx) {
            self.clear_picker_manual_search();
            self.picker_popover.hide(cx);
            self.picker_open_flag.store(false, Ordering::SeqCst);
            return;
        }
        self.cover_popover.hide(cx);
        self.cover_locked = false;
        self.cover_open_flag.store(false, Ordering::SeqCst);
        self.last_picker_more_rect = more_rect;
        self.dl_bridge.reset_manual_search_ui();
        self.picker_open_flag.store(true, Ordering::SeqCst);
        open_or_resize_lyrics_picker(
            &mut self.picker_popover,
            "OverLyrics Wallpaper Lyrics",
            &self.dl_bridge,
            PickerHostTarget::Wallpaper(cx.entity().downgrade()),
            more_rect,
            false,
            window,
            cx,
        );
    }

    fn resize_picker_side(
        &mut self,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.picker_popover.is_visible(cx) || self.last_picker_more_rect.w <= 1.0 {
            return;
        }
        self.picker_open_flag.store(true, Ordering::SeqCst);
        open_or_resize_lyrics_picker(
            &mut self.picker_popover,
            "OverLyrics Wallpaper Lyrics",
            &self.dl_bridge,
            PickerHostTarget::Wallpaper(cx.entity().downgrade()),
            self.last_picker_more_rect,
            focus,
            window,
            cx,
        );
    }
}

impl Drop for WallpaperControlBar {
    fn drop(&mut self) {
        if self.hwnd != 0 {
            self.wp_bridge.unregister_hwnd(self.hwnd);
        }
    }
}

impl Render for WallpaperControlBar {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(hwnd) = win32_window::hwnd_from_window(window) {
            if !self.configured {
                self.configured = true;
                self.hwnd = hwnd;
                self.wp_bridge.register_hwnd(hwnd);
                let pinned = self.pinned;
                window.defer(cx, move |_, _| {
                    win32_window::configure_desktop_overlay_zorder(hwnd, pinned);
                });
            }
        }

        let _ = (self.cover_open_flag.load(Ordering::Relaxed), self.picker_open_flag.load(Ordering::Relaxed));
        if self.pending_picker_close {
            self.pending_picker_close = false;
            self.pending_picker_resize = None;
            self.clear_picker_manual_search();
            self.picker_popover.hide(cx);
            self.picker_open_flag.store(false, Ordering::SeqCst);
        } else if let Some(focus) = self.pending_picker_resize.take() {
            self.resize_picker_side(focus, window, cx);
        }

        let now = self.started.elapsed().as_secs_f64() * 1000.0;
        let dt = (now - self.last_ms).clamp(1.0, 33.0);
        self.last_ms = now;
        let sf = window.scale_factor().max(1.0);
        let vp = window.viewport_size();
        let win_w = f32::from(vp.width).max(1.0);
        let win_h = f32::from(vp.height).max(1.0);

        let full_w = (win_w - PILL_PAD * 2.0).max(1.0);
        let full_h = (win_h - PILL_PAD * 2.0).max(1.0);
        let prev_t = (self.expand_spring.position() as f32).clamp(0.0, 1.0);
        let prev_w = COLLAPSED_W + (full_w - COLLAPSED_W) * prev_t;
        let prev_h = COLLAPSED_H + (full_h - COLLAPSED_H) * prev_t;
        let prev_pill = Box4::new(
            (win_w - prev_w) * 0.5,
            (win_h - prev_h) * 0.5,
            prev_w,
            prev_h,
        );

        // Only treat cursor as active when directly over this bar AND inside the live capsule
        // halo (prevents premature blowup when hovering empty transparent corners while collapsed).
        let direct_over = win32_window::is_cursor_directly_over_hwnd(self.hwnd);
        let live_local = if direct_over {
            win32_window::cursor_in_window_logical(window).or(self.cursor)
        } else {
            None
        };
        if let Some(pos) = live_local {
            self.cursor = Some(pos);
        } else if self.drag.is_none() && !self.seek_dragging {
            self.cursor = None;
        }
        let cursor_in_zone = direct_over
            && live_local.is_some_and(|(mx, my)| {
                let (hx, hy) = if prev_t < 0.12 { (16.0, 18.0) } else { (10.0, 10.0) };
                let zone = if prev_t < 0.12 {
                    prev_pill
                } else {
                    Box4::new(PILL_PAD, PILL_PAD, full_w, full_h)
                };
                mx >= zone.x - hx
                    && mx <= zone.right() + hx
                    && my >= zone.y - hy
                    && my <= zone.bottom() + hy
            });
        let popover_open = self.any_popover_alive(cx);
        let raw_active = cursor_in_zone || popover_open || self.drag.is_some() || self.seek_dragging;
        let want_expanded = if raw_active {
            self.hover_leave_ms = None;
            true
        } else {
            let left_at = *self.hover_leave_ms.get_or_insert(now);
            now - left_at < COLLAPSE_DELAY_MS
        };
        if want_expanded {
            self.expand_spring.update_params(SpringParams::new(260.0, 26.5));
        } else {
            // Critically damped retreat so the collapsed pill never squishes or wobbles.
            self.expand_spring.update_params(SpringParams::new(240.0, 31.0));
        }
        self.expand_spring
            .set_target_position(if want_expanded { 1.0 } else { 0.0 });
        self.expand_spring.update(dt / 1000.0);
        let expand_raw = (self.expand_spring.position() as f32).max(0.0);
        let expand_t = expand_raw.clamp(0.0, 1.0);

        if let Some(mut drag) = self.drag {
            if win32_window::is_left_mouse_down() {
                if let (Some(hwnd), Some((cx_p, cy_p))) = (
                    win32_window::hwnd_from_window(window),
                    win32_window::cursor_screen_pos(),
                ) {
                    let dx = (cx_p - drag.start_cursor_phys.0) as f32 / sf;
                    let dy = (cy_p - drag.start_cursor_phys.1) as f32 / sf;
                    if !drag.moved && (dx.abs() > 4.0 || dy.abs() > 4.0) {
                        drag.moved = true;
                        self.hide_popovers(cx);
                    }
                    if drag.moved {
                        let raw_x = drag.start_origin_logical.0 + dx;
                        let raw_y = drag.start_origin_logical.1 + dy;
                        let (nx, ny, sx, sy) = snap_and_clamp_drag(
                            raw_x,
                            raw_y,
                            win_w,
                            win_h,
                            drag.snapped_x,
                            drag.snapped_y,
                            window,
                            cx,
                        );
                        drag.snapped_x = sx;
                        drag.snapped_y = sy;
                        let px_x = (nx * sf).round() as i32;
                        let px_y = (ny * sf).round() as i32;
                        let px_w = (win_w * sf).round() as i32;
                        let px_h = (win_h * sf).round() as i32;
                        cx.foreground_executor()
                            .spawn(async move {
                                win32_window::set_window_rect_physical(hwnd, px_x, px_y, px_w, px_h);
                            })
                            .detach();
                    }
                    self.drag = Some(drag);
                }
            } else {
                let was_moved = self.drag.take().is_some_and(|d| d.moved);
                self.pressed = None;
                if was_moved {
                    let wb = window.bounds();
                    self.wp_bridge.push(WallpaperCommand::SaveBarPos(
                        f32::from(wb.origin.x),
                        f32::from(wb.origin.y),
                    ));
                }
            }
        }

        let snap = self.dl_bridge.read_snapshot();
        if self.seek_dragging {
            if !win32_window::is_left_mouse_down() {
                self.seek_dragging = false;
                if let Some(frac) = self.seek_preview_frac.take() {
                    if snap.duration_ms > 1.0 {
                        self.dl_bridge
                            .push(DesktopCommand::SeekMs(frac as f64 * snap.duration_ms));
                    }
                }
            } else if let Some((lx, ly)) = win32_window::cursor_in_window_logical(window) {
                self.cursor = Some((lx, ly));
                if self.progress_rect.w > 1.0 {
                    self.seek_preview_frac =
                        Some(((lx - self.progress_rect.x) / self.progress_rect.w).clamp(0.0, 1.0));
                }
            }
        }
        let live_pos_ms = if snap.playing {
            snap.position_ms + snap.sampled_at.elapsed().as_secs_f64() * 1000.0
        } else {
            snap.position_ms
        };
        let progress_frac = self.seek_preview_frac.unwrap_or_else(|| {
            if snap.duration_ms > 1.0 {
                (live_pos_ms / snap.duration_ms).clamp(0.0, 1.0) as f32
            } else {
                0.0
            }
        });

        self.play_morph
            .set_target_position(if snap.playing { 1.0 } else { 0.0 });
        self.play_morph.update(dt / 1000.0);
        let play_morph = self.play_morph.position() as f32;

        let cur_w = (COLLAPSED_W + (full_w - COLLAPSED_W) * expand_raw).clamp(COLLAPSED_W, win_w - 4.0);
        let cur_h = (COLLAPSED_H + (full_h - COLLAPSED_H) * expand_raw).clamp(COLLAPSED_H, win_h - 4.0);
        let pill = Box4::new(
            (win_w - cur_w) * 0.5,
            (win_h - cur_h) * 0.5,
            cur_w,
            cur_h,
        );

        let btns = [
            BarBtn::Pin,
            BarBtn::Volume,
            BarBtn::Prev,
            BarBtn::Play,
            BarBtn::Next,
            BarBtn::More,
            BarBtn::Close,
        ];
        let full_pill = Box4::new(PILL_PAD, PILL_PAD, full_w, full_h);
        let inner_pad = 12.0;
        let cell_w = (full_pill.w - inner_pad * 2.0) / btns.len() as f32;
        self.hits.clear();
        for (i, b) in btns.iter().enumerate() {
            let cx_b = full_pill.x + inner_pad + cell_w * (i as f32 + 0.5);
            let cy_b = full_pill.y + 22.0;
            let sz = if *b == BarBtn::Play { 34.0 } else { 30.0 };
            self.hits
                .push((*b, Box4::new(cx_b - sz * 0.5, cy_b - sz * 0.5, sz, sz)));
        }
        let progress_rect = Box4::new(
            full_pill.x + 22.0,
            full_pill.bottom() - 18.0,
            (full_pill.w - 44.0).max(20.0),
            16.0,
        );
        self.progress_rect = progress_rect;

        let prog_hovered = expand_t > 0.45
            && self
                .cursor
                .is_some_and(|(mx, my)| progress_rect.contains(mx, my));
        self.progress_fb
            .step(prog_hovered || self.seek_dragging, self.seek_dragging, dt);
        let progress_fb = self.progress_fb;
        let seek_preview_tip: Option<(String, Box4, f32)> = if expand_t > 0.58
            && snap.duration_ms > 0.0
            && (prog_hovered || self.seek_dragging)
        {
            let cursor_x = self.cursor.map(|(mx, _)| mx).unwrap_or(progress_rect.x + progress_rect.w * progress_frac);
            let frac = if self.seek_dragging {
                self.seek_preview_frac.unwrap_or(progress_frac)
            } else {
                ((cursor_x - progress_rect.x) / progress_rect.w.max(1.0)).clamp(0.0, 1.0)
            };
            let px_anchor = (progress_rect.x + progress_rect.w * frac).clamp(progress_rect.x, progress_rect.right());
            let tip_a = (progress_fb.hover.max(progress_fb.press)).clamp(0.0, 1.0);
            if tip_a > 0.05 {
                Some((
                    chrome::format_time_mmss(frac as f64 * snap.duration_ms),
                    Box4::new(px_anchor - 1.0, progress_rect.y + 4.0, 2.0, 12.0),
                    tip_a,
                ))
            } else {
                None
            }
        } else {
            None
        };

        let hovered = if expand_t > 0.45 && !self.seek_dragging {
            self.cursor.and_then(|(mx, my)| self.hit_at(mx, my))
        } else {
            None
        };
        for b in btns {
            let is_pressed = self.pressed == Some(b);
            self.feedback
                .entry(b)
                .or_default()
                .step(hovered == Some(b) || is_pressed, is_pressed, dt);
        }

        let progress_animating = (self.progress_fb.hover > 0.005 && self.progress_fb.hover < 0.995)
            || (self.progress_fb.press > 0.005 && self.progress_fb.press < 0.995);
        let btn_animating = self.feedback.values().any(|f| {
            (f.hover > 0.005 && f.hover < 0.995) || (f.press > 0.005 && f.press < 0.995)
        });
        let animating = (snap.playing && expand_t > 0.02)
            || self.drag.is_some()
            || self.seek_dragging
            || !self.expand_spring.arrived()
            || !self.play_morph.arrived()
            || self.hover_leave_ms.is_some_and(|t| now - t < COLLAPSE_DELAY_MS)
            || progress_animating
            || btn_animating;
        if animating && window.is_visible() {
            window.request_animation_frame();
        } else if !self.idle_poll_pending {
            self.idle_poll_pending = true;
            let delay_ms = if window.is_visible() { 120 } else { 500 };
            let timer = cx
                .background_executor()
                .timer(std::time::Duration::from_millis(delay_ms));
            cx.spawn(async move |view, cx| {
                timer.await;
                let _ = view.update(cx, |v, cx| {
                    v.idle_poll_pending = false;
                    cx.notify();
                });
            })
            .detach();
        }

        let hits = self.hits.clone();
        let feedback = self.feedback.clone();
        let theme_mode = snap.display.theme_mode;
        let accent_hex = snap.display.accent_hex;
        let light_panel = theme_mode == ThemeMode::Light;
        let pinned = self.pinned;
        let dda_frame = self.dda_glass.prepare(
            window,
            snap.display.desktop_refraction,
            pill,
            pill.h * 0.5,
            oly_ui::glass::GlassRole::Window,
            theme_mode.to_ui(),
            true,
            1.0,
        );

        div()
            .size_full()
            .bg(gpui_kit::transparent_black())
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
                this.cursor = Some((x, y));
                if this.seek_dragging && this.progress_rect.w > 1.0 {
                    this.seek_preview_frac =
                        Some(((x - this.progress_rect.x) / this.progress_rect.w).clamp(0.0, 1.0));
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
                    this.cursor = Some((x, y));
                    let expanded = this.expand_spring.position() > 0.45;
                    if expanded && this.progress_rect.contains(x, y) {
                        this.seek_dragging = true;
                        this.pressed = None;
                        this.drag = None;
                        if this.progress_rect.w > 1.0 {
                            this.seek_preview_frac = Some(
                                ((x - this.progress_rect.x) / this.progress_rect.w).clamp(0.0, 1.0),
                            );
                        }
                        cx.notify();
                        return;
                    }
                    this.pressed = if expanded { this.hit_at(x, y) } else { None };
                    if let Some((cx_p, cy_p)) = win32_window::cursor_screen_pos() {
                        let wb = window.bounds();
                        this.drag = Some(DragState {
                            start_cursor_phys: (cx_p, cy_p),
                            start_origin_logical: (f32::from(wb.origin.x), f32::from(wb.origin.y)),
                            snapped_x: false,
                            snapped_y: false,
                            moved: false,
                        });
                    }
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseUpEvent, window, cx| {
                    if this.seek_dragging {
                        this.seek_dragging = false;
                        let x = f32::from(ev.position.x);
                        let frac = if this.progress_rect.w > 1.0 {
                            ((x - this.progress_rect.x) / this.progress_rect.w).clamp(0.0, 1.0)
                        } else {
                            this.seek_preview_frac.unwrap_or(0.0)
                        };
                        this.seek_preview_frac = None;
                        let dur = this.dl_bridge.read_snapshot().duration_ms;
                        if dur > 1.0 {
                            this.dl_bridge.push(DesktopCommand::SeekMs(frac as f64 * dur));
                        }
                        return;
                    }
                    let was_dragged = this.drag.take().is_some_and(|d| d.moved);
                    let down = this.pressed.take();
                    if was_dragged {
                        let wb = window.bounds();
                        this.wp_bridge.push(WallpaperCommand::SaveBarPos(
                            f32::from(wb.origin.x),
                            f32::from(wb.origin.y),
                        ));
                        return;
                    }
                    let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
                    let up = this.hit_at(x, y);
                    if down.is_some() && down == up {
                        if let Some(btn) = up {
                            let anchor = this
                                .hits
                                .iter()
                                .find(|(b, _)| *b == btn)
                                .map(|(_, r)| *r)
                                .unwrap_or(Box4::new(x - 16.0, y - 16.0, 32.0, 32.0));
                            match btn {
                                BarBtn::Pin => {
                                    this.pinned = !this.pinned;
                                    let hwnd = this.hwnd;
                                    let on_top = this.pinned;
                                    window.defer(cx, move |_, _| {
                                        win32_window::set_always_on_top(hwnd, on_top);
                                    });
                                }
                                BarBtn::Volume => this.toggle_volume(anchor, window, cx),
                                BarBtn::Prev => this.dl_bridge.push(DesktopCommand::Prev),
                                BarBtn::Play => this.dl_bridge.push(DesktopCommand::PlayPause),
                                BarBtn::Next => this.dl_bridge.push(DesktopCommand::Next),
                                BarBtn::More => this.toggle_more(anchor, window, cx),
                                BarBtn::Close => {
                                    this.close_popovers(cx);
                                    this.wp_bridge.push(WallpaperCommand::ExitWallpaper);
                                }
                            }
                        }
                    }
                }),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, _, window, cx| {
                        chrome::with_theme_mode(theme_mode.to_ui(), || {
                        if let Some(frame) = dda_frame {
                            ui_v2::paint_sidecar_dda_glass(window, frame);
                        } else {
                            chrome::paint_sidecar_glass_frame(window, pill, pill.h * 0.5, theme_mode.to_ui(), 1.0);
                        }

                        // Collapsed rest state: main-window-style gradient progress bar with luminous endpoint.
                        let prog_alpha = 1.0 - smoothstep01((expand_t / 0.55).clamp(0.0, 1.0));
                        if prog_alpha > 0.01 {
                            let inset = 2.0;
                            let track_x = pill.x + inset;
                            let track_y = pill.y + inset;
                            let track_w = (pill.w - inset * 2.0).max(1.0);
                            let track_h = (pill.h - inset * 2.0).max(2.0);
                            let filled = (track_w * progress_frac).clamp(0.0, track_w);
                            if filled > 0.5 {
                                let (fill_start, fill_end) = if light_panel {
                                    (chrome::text(0.45 * prog_alpha), chrome::text(0.88 * prog_alpha))
                                } else {
                                    (chrome::text(0.42 * prog_alpha), chrome::text(prog_alpha))
                                };
                                window.paint_quad(quad(
                                    bounds(point(px(track_x), px(track_y)), size(px(filled), px(track_h))),
                                    Corners::all(px(track_h * 0.5)),
                                    linear_gradient(
                                        90.0,
                                        linear_color_stop(fill_start, 0.0),
                                        linear_color_stop(fill_end, 1.0),
                                    ),
                                    Edges::default(),
                                    Hsla::default(),
                                    BorderStyle::Solid,
                                ));
                                let glow_w = 24.0_f32.min(filled);
                                window.paint_quad(quad(
                                    bounds(
                                        point(px(track_x + filled - glow_w), px(track_y)),
                                        size(px(glow_w), px(track_h)),
                                    ),
                                    Corners::all(px(track_h * 0.5)),
                                    linear_gradient(
                                        90.0,
                                        linear_color_stop(chrome::text(0.0), 0.0),
                                        linear_color_stop(chrome::text(0.72 * prog_alpha), 1.0),
                                    ),
                                    Edges::default(),
                                    Hsla::default(),
                                    BorderStyle::Solid,
                                ));
                                window.paint_drop_shadows(
                                    bounds(
                                        point(px(track_x + filled - glow_w), px(track_y)),
                                        size(px(glow_w), px(track_h)),
                                    ),
                                    Corners::all(px(track_h * 0.5)),
                                    &[BoxShadow::new(px(0.0), px(0.0), chrome::text(0.32 * prog_alpha))
                                        .blur_radius(px(5.0))],
                                );
                            }
                        }

                        // Expanded state: 7 liquid-glass bubble buttons + interactive progress rail,
                        // masked inside `pill` and smoothly blooming from pill center so nothing spills out.
                        let btn_alpha = smoothstep01(((expand_t - 0.18) / 0.72).clamp(0.0, 1.0));
                        let rail_alpha = smoothstep01(((expand_t - 0.30) / 0.60).clamp(0.0, 1.0));
                        let pos_t = smoothstep01(expand_t);
                        let icon_scale = 0.80 + 0.20 * btn_alpha;
                        let (pill_cx, pill_cy) = pill.centre();
                        if btn_alpha > 0.01 || rail_alpha > 0.01 {
                            window.with_content_mask(
                                Some(ContentMask {
                                    bounds: bounds(
                                        point(px(pill.x + 1.0), px(pill.y + 1.0)),
                                        size(px((pill.w - 2.0).max(1.0)), px((pill.h - 2.0).max(1.0))),
                                    ),
                                }),
                                |window| {
                            if rail_alpha > 0.01 {
                                let rail_y = pill_cy + (progress_rect.y + 5.0 - pill_cy) * (0.45 + 0.55 * pos_t);
                                let rail_w = progress_rect.w * (0.55 + 0.45 * pos_t);
                                let rail_box = Box4::new(
                                    pill_cx - rail_w * 0.5,
                                    rail_y,
                                    rail_w,
                                    5.0,
                                );
                                chrome::progress_rail_interactive_alpha(
                                    window,
                                    rail_box,
                                    progress_frac,
                                    progress_fb,
                                    rail_alpha,
                                );
                            }
                            if btn_alpha > 0.01 {
                            for (btn, rect) in &hits {
                                let fb = feedback.get(btn).copied().unwrap_or_default();
                                let (raw_bx, raw_by) = rect.centre();
                                let bx = pill_cx + (raw_bx - pill_cx) * (0.35 + 0.65 * pos_t);
                                let by = pill_cy + (raw_by - pill_cy) * (0.45 + 0.55 * pos_t);
                                let drawn_rect = Box4::new(
                                    bx - rect.w * 0.5 * icon_scale,
                                    by - rect.h * 0.5 * icon_scale,
                                    rect.w * icon_scale,
                                    rect.h * icon_scale,
                                );
                                let swell = (fb.hover * 0.35 + fb.press * 0.65).clamp(0.0, 1.0);
                                if swell > 0.01 {
                                    chrome::paint_segmented_lens(
                                        window,
                                        drawn_rect,
                                        drawn_rect.h * 0.5,
                                        swell,
                                        fb,
                                        btn_alpha,
                                    );
                                }
                                let tone = chrome::text((0.86 + 0.12 * fb.hover) * btn_alpha);
                                match btn {
                                    BarBtn::Pin => {
                                        let d = 15.0 * icon_scale;
                                        let pin_tone = if pinned {
                                            chrome::accent_rgb(accent_hex, 0.96 * btn_alpha)
                                        } else {
                                            chrome::text((0.64 + 0.24 * fb.hover) * btn_alpha)
                                        };
                                        icons::paint_elastic(
                                            window,
                                            cx,
                                            if pinned { Icon::PinFilled } else { Icon::Pin },
                                            Box4::new(bx - d * 0.5, by - d * 0.5, d, d),
                                            pin_tone,
                                            fb,
                                        );
                                    }
                                    BarBtn::Volume => {
                                        let d = 16.0 * icon_scale;
                                        icons::paint_elastic(
                                            window,
                                            cx,
                                            Icon::Volume,
                                            Box4::new(bx - d * 0.5, by - d * 0.5, d, d),
                                            tone,
                                            fb,
                                        );
                                    }
                                    BarBtn::Prev => {
                                        let d = 16.0 * icon_scale;
                                        icons::paint_elastic(
                                            window,
                                            cx,
                                            Icon::Prev,
                                            Box4::new(bx - d * 0.5, by - d * 0.5, d, d),
                                            tone,
                                            fb,
                                        );
                                    }
                                    BarBtn::Play => {
                                        let d = 20.0 * icon_scale;
                                        icons::paint_toggle(
                                            window,
                                            cx,
                                            Icon::Play,
                                            Icon::Pause,
                                            Box4::new(bx - d * 0.5, by - d * 0.5, d, d),
                                            chrome::text(0.96 * btn_alpha),
                                            fb,
                                            play_morph,
                                        );
                                    }
                                    BarBtn::Next => {
                                        let d = 16.0 * icon_scale;
                                        icons::paint_elastic(
                                            window,
                                            cx,
                                            Icon::Next,
                                            Box4::new(bx - d * 0.5, by - d * 0.5, d, d),
                                            tone,
                                            fb,
                                        );
                                    }
                                    BarBtn::More => {
                                        let d = 16.0 * icon_scale;
                                        icons::paint_elastic(
                                            window,
                                            cx,
                                            Icon::More,
                                            Box4::new(bx - d * 0.5, by - d * 0.5, d, d),
                                            tone,
                                            fb,
                                        );
                                    }
                                    BarBtn::Close => {
                                        let d = 14.0 * icon_scale;
                                        let close_tone = if fb.hover > 0.05 {
                                            Hsla::from(rgb(0xFF453A)).opacity(0.95 * btn_alpha)
                                        } else {
                                            chrome::text(0.76 * btn_alpha)
                                        };
                                        icons::paint_elastic(
                                            window,
                                            cx,
                                            Icon::Close,
                                            Box4::new(bx - d * 0.5, by - d * 0.5, d, d),
                                            close_tone,
                                            fb,
                                        );
                                    }
                                }
                            }
                            }
                                },
                            );
                            if rail_alpha > 0.5 {
                                if let Some((ref label, anchor, ta)) = seek_preview_tip {
                                    let time_sample = if label.matches(':').count() >= 2 {
                                        "8:88:88"
                                    } else {
                                        "88:88"
                                    };
                                    chrome::paint_tooltip_pill_sized(
                                        window,
                                        anchor,
                                        Box4::new(0.0, 0.0, win_w, win_h),
                                        label,
                                        Some(time_sample),
                                        ta * rail_alpha,
                                    );
                                }
                            }
                        }
                        });
                    },
                )
                .size_full(),
            )
            .into_any_element()
    }
}
