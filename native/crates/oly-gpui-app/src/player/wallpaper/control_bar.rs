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
    AnyWindowHandle, App, BorderStyle, BoxShadow, Context, Corners, Edges, FocusHandle, Hsla,
    InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement, Render, ScrollDelta, ScrollEvent, Styled, Window, bounds, canvas,
    div, linear_color_stop, linear_gradient, point, px, quad, rgb, size,
};
use oly_core::scroll::{Spring, SpringParams};
use oly_ui::chrome;
use oly_ui::color::smoothstep01;
use oly_ui::interaction::{Feedback, state_icon_spring};
use oly_ui::win32_window;

use super::{SharedWallpaperBridge, WallpaperCommand};
use crate::player::desktop_lyrics::{
    DesktopCommand, DesktopLyricsPickerPopover, DesktopLyricsView, DesktopVolumePopover,
    SharedDesktopBridge, snap_and_clamp_drag,
};
use crate::player::icons::{self, Icon};
use crate::player::model::{Box4, ThemeMode};
use crate::player::ui_v2;
use oly_ui::panel_motion::PanelMotion;
use crate::player::view::{VERSION_HEADER, VERSION_ROW, offset_label};

pub const CONTROL_BAR_W: f32 = 316.0;
pub const CONTROL_BAR_H: f32 = 72.0;
const PILL_PAD: f32 = 10.0;
const COLLAPSED_W: f32 = 156.0;
const COLLAPSED_H: f32 = 10.0;
const COLLAPSE_DELAY_MS: f64 = 220.0;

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
    volume_popover: Option<AnyWindowHandle>,
    more_popover: Option<AnyWindowHandle>,
    picker_popover: Option<AnyWindowHandle>,
    cover_popover: Option<AnyWindowHandle>,
    pending_open_picker: Arc<AtomicBool>,
    pending_open_cover: Arc<AtomicBool>,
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
        // Slower, silky underdamped spring with gentle overshoot bounce on expand & collapse.
        expand_spring.update_params(SpringParams::new(115.0, 13.5));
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
            volume_popover: None,
            more_popover: None,
            picker_popover: None,
            cover_popover: None,
            pending_open_picker: Arc::new(AtomicBool::new(false)),
            pending_open_cover: Arc::new(AtomicBool::new(false)),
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

    pub(crate) fn close_popovers(&mut self, cx: &mut App) {
        for slot in [
            &mut self.volume_popover,
            &mut self.more_popover,
            &mut self.picker_popover,
            &mut self.cover_popover,
        ] {
            if let Some(h) = slot.take() {
                let _ = h.update(cx, |_, w, _| w.remove_window());
            }
        }
    }

    fn any_popover_alive(&mut self, cx: &mut App) -> bool {
        let mut alive = false;
        for slot in [
            &mut self.volume_popover,
            &mut self.more_popover,
            &mut self.picker_popover,
            &mut self.cover_popover,
        ] {
            if let Some(h) = *slot {
                if h.update(cx, |_, _, _| ()).is_ok() {
                    alive = true;
                } else {
                    *slot = None;
                }
            }
        }
        alive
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
        if let Some(h) = self.volume_popover.take() {
            if h.update(cx, |_, w, _| w.remove_window()).is_ok() {
                return;
            }
        }
        if self.dl_bridge.was_volume_recently_closed() {
            return;
        }
        self.close_popovers(cx);
        self.dl_bridge.push(DesktopCommand::OpenVolume);
        let (pw, ph) = (
            crate::player::desktop_lyrics::VOLUME_POPOVER_W,
            crate::player::desktop_lyrics::VOLUME_POPOVER_H,
        );
        let pos = self.popover_origin(anchor, pw, ph, window, cx);
        let snap = self.dl_bridge.read_snapshot();
        let dda = snap.display.desktop_refraction;
        let clear = snap.display.theme_mode == ThemeMode::LiquidGlass;
        let bridge = self.dl_bridge.clone();
        self.volume_popover = DesktopLyricsView::spawn_glass_popover(
            "OverLyrics Wallpaper Volume",
            pos,
            (pw, ph),
            dda,
            clear,
            window,
            cx,
            move |_, cx| DesktopVolumePopover::new(bridge, cx),
        );
    }

    fn toggle_more(&mut self, anchor: Box4, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(h) = self.more_popover.take() {
            if h.update(cx, |_, w, _| w.remove_window()).is_ok() {
                return;
            }
        }
        if self.more_closed_flag.swap(false, Ordering::SeqCst) {
            return;
        }
        self.close_popovers(cx);
        let (pw, ph) = (MORE_WIN_W, MORE_WIN_H);
        let pos = self.popover_origin(anchor, pw, ph, window, cx);
        let snap = self.dl_bridge.read_snapshot();
        let dda = snap.display.desktop_refraction;
        let clear = snap.display.theme_mode == ThemeMode::LiquidGlass;
        let wp = self.wp_bridge.clone();
        let dl = self.dl_bridge.clone();
        let open_picker = self.pending_open_picker.clone();
        let open_cover = self.pending_open_cover.clone();
        let closed_flag = self.more_closed_flag.clone();
        self.more_popover = DesktopLyricsView::spawn_glass_popover(
            "OverLyrics Wallpaper More",
            pos,
            (pw, ph),
            dda,
            clear,
            window,
            cx,
            move |_, cx| WallpaperMorePopover::new(wp, dl, open_picker, open_cover, closed_flag, cx),
        );
    }

    fn open_cover_popover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_popovers(cx);
        let anchor = self
            .hits
            .iter()
            .find(|(b, _)| *b == BarBtn::More)
            .map(|(_, r)| *r)
            .unwrap_or_else(|| Box4::new(CONTROL_BAR_W - 76.0, 6.0, 32.0, 44.0));
        let (pw, ph) = (COVER_CARD_W + COVER_PAD * 2.0, COVER_CARD_H + COVER_PAD * 2.0);
        let pos = self.popover_origin(anchor, pw, ph, window, cx);
        let snap = self.dl_bridge.read_snapshot();
        let dda = snap.display.desktop_refraction;
        let clear = snap.display.theme_mode == ThemeMode::LiquidGlass;
        let wp = self.wp_bridge.clone();
        let dl = self.dl_bridge.clone();
        self.cover_popover = DesktopLyricsView::spawn_glass_popover(
            "OverLyrics Wallpaper Cover",
            pos,
            (pw, ph),
            dda,
            clear,
            window,
            cx,
            move |_, cx| WallpaperCoverPopover::new(wp, dl, cx),
        );
    }

    fn open_picker(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_popovers(cx);
        let snap = self.dl_bridge.read_snapshot();
        let visible_rows = snap.candidates.len().clamp(1, 4);
        let pad = super::super::desktop_lyrics::PICKER_PAD;
        let pw = 420.0_f32 + pad * 2.0;
        let ph = VERSION_HEADER + visible_rows as f32 * VERSION_ROW + 8.0 + pad * 2.0;
        let anchor = self
            .hits
            .iter()
            .find(|(b, _)| *b == BarBtn::More)
            .map(|(_, r)| *r)
            .unwrap_or_else(|| Box4::new(CONTROL_BAR_W - 76.0, 6.0, 32.0, 44.0));
        let pos = self.popover_origin(anchor, pw, ph, window, cx);
        let dda = snap.display.desktop_refraction;
        let clear = snap.display.theme_mode == ThemeMode::LiquidGlass;
        let bridge = self.dl_bridge.clone();
        self.picker_popover = DesktopLyricsView::spawn_glass_popover(
            "OverLyrics Wallpaper Lyrics",
            pos,
            (pw, ph),
            dda,
            clear,
            window,
            cx,
            move |_, cx| DesktopLyricsPickerPopover::new(bridge, cx),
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

        if self.pending_open_picker.swap(false, Ordering::SeqCst) {
            let this = cx.entity().downgrade();
            window.defer(cx, move |w, cx| {
                let _ = this.update(cx, |bar, cx| bar.open_picker(w, cx));
            });
        }
        if self.pending_open_cover.swap(false, Ordering::SeqCst) {
            let this = cx.entity().downgrade();
            window.defer(cx, move |w, cx| {
                let _ = this.update(cx, |bar, cx| bar.open_cover_popover(w, cx));
            });
        }

        let now = self.started.elapsed().as_secs_f64() * 1000.0;
        let dt = (now - self.last_ms).clamp(1.0, 33.0);
        self.last_ms = now;
        let sf = window.scale_factor().max(1.0);
        let vp = window.viewport_size();
        let win_w = f32::from(vp.width).max(1.0);
        let win_h = f32::from(vp.height).max(1.0);

        // Only treat cursor as inside when this bar is directly under the cursor (not occluded by Settings/apps).
        let cursor_inside = win32_window::is_cursor_directly_over_hwnd(self.hwnd);
        if !cursor_inside && self.drag.is_none() && !self.seek_dragging {
            self.cursor = None;
        }
        let popover_open = self.any_popover_alive(cx);
        let raw_active = cursor_inside || popover_open || self.drag.is_some() || self.seek_dragging;
        let want_expanded = if raw_active {
            self.hover_leave_ms = None;
            true
        } else {
            let left_at = *self.hover_leave_ms.get_or_insert(now);
            now - left_at < COLLAPSE_DELAY_MS
        };
        self.expand_spring
            .set_target_position(if want_expanded { 1.0 } else { 0.0 });
        self.expand_spring.update(dt / 1000.0);
        let expand_raw = self.expand_spring.position() as f32;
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
                        self.close_popovers(cx);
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
                self.drag = None;
                self.pressed = None;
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

        let full_w = (win_w - PILL_PAD * 2.0).max(1.0);
        let full_h = (win_h - PILL_PAD * 2.0).max(1.0);
        let cur_w = (COLLAPSED_W + (full_w - COLLAPSED_W) * expand_raw).clamp(8.0, win_w - 2.0);
        let cur_h = (COLLAPSED_H + (full_h - COLLAPSED_H) * expand_raw).clamp(6.0, win_h - 2.0);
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
        let inner_pad = 10.0;
        let cell_w = (full_pill.w - inner_pad * 2.0) / btns.len() as f32;
        self.hits.clear();
        for (i, b) in btns.iter().enumerate() {
            let cx_b = full_pill.x + inner_pad + cell_w * (i as f32 + 0.5);
            let cy_b = full_pill.y + 20.0;
            let sz = if *b == BarBtn::Play { 32.0 } else { 28.0 };
            self.hits
                .push((*b, Box4::new(cx_b - sz * 0.5, cy_b - sz * 0.5, sz, sz)));
        }
        let progress_rect = Box4::new(
            full_pill.x + 20.0,
            full_pill.bottom() - 15.0,
            (full_pill.w - 40.0).max(20.0),
            12.0,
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

        let animating = snap.playing
            || cursor_inside
            || popover_open
            || self.drag.is_some()
            || self.seek_dragging
            || !self.expand_spring.arrived()
            || !self.play_morph.arrived()
            || self.hover_leave_ms.is_some()
            || self.progress_fb.hover > 0.005
            || self.progress_fb.press > 0.005
            || self.feedback.values().any(|f| f.hover > 0.005 || f.press > 0.005);
        if animating && window.is_visible() {
            window.request_animation_frame();
        } else if !self.idle_poll_pending {
            self.idle_poll_pending = true;
            let timer = cx
                .background_executor()
                .timer(std::time::Duration::from_millis(120));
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
        let light_panel = theme_mode == ThemeMode::Light;
        let pinned = self.pinned;
        let dda_frame = self.dda_glass.prepare(
            window,
            snap.display.desktop_refraction,
            pill,
            pill.h * 0.5,
            snap.display.panel_glass_preset,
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
                        let prog_alpha = 1.0 - smoothstep01((expand_t * 1.45).clamp(0.0, 1.0));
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

                        // Expanded state: 7 liquid-glass bubble buttons + interactive progress rail.
                        let btn_alpha = smoothstep01(expand_t);
                        let icon_scale = 0.82 + 0.18 * btn_alpha;
                        if btn_alpha > 0.01 {
                            if expand_t > 0.58 {
                                let rail_box = Box4::new(
                                    progress_rect.x,
                                    progress_rect.y + 3.0,
                                    progress_rect.w,
                                    5.0,
                                );
                                chrome::progress_rail_interactive(
                                    window,
                                    rail_box,
                                    progress_frac,
                                    progress_fb,
                                );
                                if let Some((ref label, anchor, ta)) = seek_preview_tip {
                                    chrome::paint_tooltip_pill(
                                        window,
                                        anchor,
                                        Box4::new(0.0, 0.0, win_w, win_h),
                                        label,
                                        ta * btn_alpha,
                                    );
                                }
                            }
                            for (btn, rect) in &hits {
                                let fb = feedback.get(btn).copied().unwrap_or_default();
                                let swell = (fb.hover * 0.35 + fb.press * 0.65).clamp(0.0, 1.0);
                                if swell > 0.01 {
                                    chrome::paint_segmented_lens(
                                        window,
                                        *rect,
                                        rect.h * 0.5,
                                        swell,
                                        fb,
                                        btn_alpha,
                                    );
                                }
                                let (bx, by) = rect.centre();
                                let tone = chrome::text((0.86 + 0.12 * fb.hover) * btn_alpha);
                                match btn {
                                    BarBtn::Pin => {
                                        let d = 15.0 * icon_scale;
                                        let pin_tone = if pinned {
                                            Hsla::from(rgb(0xFFFFFF)).opacity(0.98 * btn_alpha)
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
                        });
                    },
                )
                .size_full(),
            )
            .into_any_element()
    }
}

const MORE_CARD_W: f32 = 248.0;
const MORE_CARD_H: f32 = 194.0;
const MORE_PAD: f32 = 0.0;
const MORE_WIN_W: f32 = MORE_CARD_W + MORE_PAD * 2.0;
const MORE_WIN_H: f32 = MORE_CARD_H + MORE_PAD * 2.0;

/// Liquid-glass More popover for Wallpaper Mode with bounded elastic drag:
/// 1. 歌词同步 (- / offset / +, ±200ms matching main window)
/// 2. 歌词版本 (opens 420px shared DesktopLyricsPickerPopover)
/// 3. 封面状态 (opens compact Display Cover / Motion Cover switches)
/// 4. 桌面歌词 (coexists with wallpaper mode)
/// 5. 设置 (opens standalone Settings window)
struct WallpaperMorePopover {
    wp_bridge: Arc<SharedWallpaperBridge>,
    dl_bridge: Arc<SharedDesktopBridge>,
    focus: FocusHandle,
    open_picker_flag: Arc<AtomicBool>,
    open_cover_flag: Arc<AtomicBool>,
    closed_flag: Arc<AtomicBool>,
    motion: PanelMotion,
    pressed_row: Option<usize>,
    pressed_stepper: Option<i32>,
    sync_repeat: oly_ui::interaction::StepperRepeat,
    cursor: Option<(f32, f32)>,
    row_fb: [Feedback; 5],
    minus_fb: Feedback,
    plus_fb: Feedback,
    card_rect: Box4,
    dda_window: bool,
    clear_transparent: bool,
    dda_glass: ui_v2::SidecarDdaGlass,
    was_active: bool,
    configured: bool,
    started: Instant,
    last_ms: f64,
}

impl WallpaperMorePopover {
    fn new(
        wp_bridge: Arc<SharedWallpaperBridge>,
        dl_bridge: Arc<SharedDesktopBridge>,
        open_picker_flag: Arc<AtomicBool>,
        open_cover_flag: Arc<AtomicBool>,
        closed_flag: Arc<AtomicBool>,
        cx: &mut Context<Self>,
    ) -> Self {
        let snap = dl_bridge.read_snapshot();
        let dda_window = snap.display.desktop_refraction;
        let clear_transparent = !dda_window && snap.display.theme_mode == ThemeMode::LiquidGlass;
        Self {
            wp_bridge,
            dl_bridge,
            focus: cx.focus_handle(),
            open_picker_flag,
            open_cover_flag,
            closed_flag,
            motion: PanelMotion::default(),
            pressed_row: None,
            pressed_stepper: None,
            sync_repeat: oly_ui::interaction::StepperRepeat::default(),
            cursor: None,
            row_fb: [Feedback::default(); 5],
            minus_fb: Feedback::default(),
            plus_fb: Feedback::default(),
            card_rect: Box4::new(MORE_PAD, MORE_PAD, MORE_CARD_W, MORE_CARD_H),
            dda_window,
            clear_transparent,
            dda_glass: ui_v2::SidecarDdaGlass::default(),
            was_active: false,
            configured: false,
            started: Instant::now(),
            last_ms: 0.0,
        }
    }

    fn row_rect(card: Box4, idx: usize) -> Box4 {
        Box4::new(
            card.x + 7.0,
            card.y + 7.0 + idx as f32 * 36.0,
            (card.w - 14.0).max(20.0),
            34.0,
        )
    }

    fn stepper_rects(row: Box4) -> (Box4, Box4) {
        let btn_h = 22.0;
        let btn_y = row.y + (row.h - btn_h) * 0.5;
        let plus = Box4::new(row.right() - 28.0, btn_y, 24.0, btn_h);
        let minus = Box4::new(row.right() - 108.0, btn_y, 24.0, btn_h);
        (minus, plus)
    }
}

impl Render for WallpaperMorePopover {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let just_configured = !self.configured;
        if let Some(hwnd) = win32_window::hwnd_from_window(window) {
            if !self.configured {
                self.configured = true;
                window.focus(&self.focus, cx);
                let transparent = self.dda_window || self.clear_transparent;
                window.defer(cx, move |_, _| {
                    if transparent {
                        win32_window::configure_desktop_overlay(hwnd);
                    } else {
                        win32_window::configure_blurred_popover(hwnd);
                    }
                });
            }
        }
        if window.is_window_active() {
            self.was_active = true;
        } else if self.was_active {
            self.closed_flag.store(true, Ordering::SeqCst);
            window.remove_window();
            return div().into_any_element();
        }
        if !win32_window::is_left_mouse_down() {
            self.pressed_row = None;
            self.pressed_stepper = None;
            self.sync_repeat.cancel();
        } else if self.pressed_row.is_some() || self.pressed_stepper.is_some() {
            if let Some((lx, ly)) = win32_window::cursor_in_window_logical(window) {
                self.cursor = Some((lx, ly));
            }
        }

        let now = self.started.elapsed().as_secs_f64() * 1000.0;
        let dt = (now - self.last_ms).clamp(1.0, 80.0);
        self.last_ms = now;
        self.motion.step(true, dt);

        if self.sync_repeat.is_active() {
            if self.pressed_stepper.is_some() && win32_window::is_left_mouse_down() {
                self.sync_repeat.set_shift(win32_window::is_shift_down());
                let step = self.sync_repeat.step(now);
                if step != 0 {
                    self.dl_bridge.push(DesktopCommand::SyncNudge(step as i64 * 200));
                }
            } else {
                self.sync_repeat.cancel();
            }
        }

        let (pad_x, pad_top) = if self.dda_window {
            (ui_v2::OVERLAY_PAD_X, ui_v2::OVERLAY_PAD_TOP)
        } else {
            (MORE_PAD, MORE_PAD)
        };
        let card = Box4::new(pad_x, pad_top, MORE_CARD_W, MORE_CARD_H);
        self.card_rect = card;

        let snap = self.dl_bridge.read_snapshot();
        let row0 = Self::row_rect(card, 0);
        let (minus_r, plus_r) = Self::stepper_rects(row0);

        let mut fb_pending = self.minus_fb.step(
            self.cursor.is_some_and(|(mx, my)| minus_r.contains(mx, my)),
            self.pressed_stepper == Some(-1),
            dt,
        );
        fb_pending |= self.plus_fb.step(
            self.cursor.is_some_and(|(mx, my)| plus_r.contains(mx, my)),
            self.pressed_stepper == Some(1),
            dt,
        );
        for i in 0..5 {
            let r = Self::row_rect(card, i);
            let hot = i > 0 && self.cursor.is_some_and(|(mx, my)| r.contains(mx, my));
            fb_pending |= self.row_fb[i].step(hot, self.pressed_row == Some(i), dt);
        }

        let surf_a = self.motion.surface_alpha();
        let cont_a = self.motion.content_alpha();
        let theme_mode = snap.display.theme_mode;
        let panel_radius = 8.0_f32;
        let transparent_radius = snap.display.corner_radius.clamp(12.0, 22.0);
        let clear_transparent = self.clear_transparent;
        let sync_text = offset_label(snap.sync_offset_ms);
        let row_fb = self.row_fb;
        let minus_fb = self.minus_fb;
        let plus_fb = self.plus_fb;
        let dda_enabled = self.dda_window && snap.display.desktop_refraction;
        let dda_frame = self.dda_glass.prepare_popover(
            window,
            dda_enabled,
            card,
            16.0,
            snap.display.panel_glass_preset,
            theme_mode.to_ui(),
            surf_a,
        );
        let animating = just_configured
            || self.motion.pending()
            || fb_pending
            || self.pressed_row.is_some()
            || self.pressed_stepper.is_some()
            || self.sync_repeat.is_active();
        ui_v2::SidecarDdaGlass::schedule_popover_refresh(
            window,
            cx,
            animating,
            dda_enabled,
            dda_frame.as_ref(),
            Some(std::time::Duration::from_millis(120)),
            |v| &mut v.dda_glass,
            &mut self.dda_glass,
        );

        div()
            .size_full()
            .track_focus(&self.focus)
            .bg(gpui_kit::transparent_black())
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key.as_str() == "escape" {
                    this.closed_flag.store(true, Ordering::SeqCst);
                    window.remove_window();
                    cx.stop_propagation();
                }
            }))
            .on_scroll(cx.listener(move |this, ev: &ScrollEvent, _, cx| {
                let (mx, my) = (f32::from(ev.position.x), f32::from(ev.position.y));
                if !Self::row_rect(this.card_rect, 0).contains(mx, my) {
                    return;
                }
                let dy = match ev.delta {
                    ScrollDelta::Lines(p) => p.y,
                    ScrollDelta::Pixels(p) => f32::from(p.y) / 24.0,
                };
                if dy.abs() < 0.01 {
                    return;
                }
                let mult = if win32_window::is_shift_down() { 10 } else { 1 };
                let dir = if dy > 0.0 { 1 } else { -1 };
                this.dl_bridge.push(DesktopCommand::SyncNudge(dir * mult * 200));
                cx.notify();
            }))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
                this.cursor = Some((x, y));
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    let (mx, my) = (f32::from(ev.position.x), f32::from(ev.position.y));
                    this.cursor = Some((mx, my));
                    let c = this.card_rect;
                    let r0 = Self::row_rect(c, 0);
                    let (m_r, p_r) = Self::stepper_rects(r0);
                    if m_r.contains(mx, my) {
                        this.pressed_stepper = Some(-1);
                        let now_ms = this.started.elapsed().as_secs_f64() * 1000.0;
                        this.sync_repeat.begin(-1, now_ms, win32_window::is_shift_down());
                        cx.notify();
                        return;
                    }
                    if p_r.contains(mx, my) {
                        this.pressed_stepper = Some(1);
                        let now_ms = this.started.elapsed().as_secs_f64() * 1000.0;
                        this.sync_repeat.begin(1, now_ms, win32_window::is_shift_down());
                        cx.notify();
                        return;
                    }
                    for i in 1..5 {
                        if Self::row_rect(c, i).contains(mx, my) {
                            this.pressed_row = Some(i);
                            cx.notify();
                            return;
                        }
                    }
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseUpEvent, window, cx| {
                    let (mx, my) = (f32::from(ev.position.x), f32::from(ev.position.y));
                    if let Some(dir) = this.pressed_stepper.take() {
                        let r0 = Self::row_rect(this.card_rect, 0);
                        let (m_r, p_r) = Self::stepper_rects(r0);
                        let still_inside = if dir < 0 {
                            m_r.contains(mx, my)
                        } else {
                            p_r.contains(mx, my)
                        };
                        let step = this.sync_repeat.finish_click(dir, win32_window::is_shift_down());
                        if still_inside && step != 0 {
                            this.dl_bridge.push(DesktopCommand::SyncNudge(step as i64 * 200));
                        }
                        cx.notify();
                        return;
                    }
                    let down = this.pressed_row.take();
                    if let Some(i) = down {
                        if Self::row_rect(this.card_rect, i).contains(mx, my) {
                            match i {
                                1 => {
                                    this.open_picker_flag.store(true, Ordering::SeqCst);
                                }
                                2 => {
                                    this.open_cover_flag.store(true, Ordering::SeqCst);
                                }
                                3 => {
                                    this.wp_bridge.push(WallpaperCommand::SwitchToDesktopLyrics);
                                }
                                4 => {
                                    this.wp_bridge.push(WallpaperCommand::OpenSettings);
                                }
                                _ => {}
                            }
                            window.remove_window();
                        }
                    }
                    cx.notify();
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
                                ui_v2::paint_popover_fallback(
                                    window,
                                    card,
                                    panel_radius,
                                    transparent_radius,
                                    theme_mode.to_ui(),
                                    surf_a,
                                    clear_transparent,
                                );
                            }
                            let rows: [(&str, Icon, bool); 5] = [
                                ("歌词同步", Icon::Sync, false),
                                ("歌词版本", Icon::List, true),
                                ("封面状态", Icon::MotionCover, true),
                                ("桌面歌词", Icon::DesktopLyrics, false),
                                ("设置", Icon::Settings, false),
                            ];
                            for (i, (label, icon, has_chevron)) in rows.iter().enumerate() {
                                let r = Self::row_rect(card, i);
                                let fb = row_fb[i];
                                if i == 4 {
                                    chrome::paint_menu_divider(
                                        window,
                                        card.x + 12.0,
                                        r.y - 1.5,
                                        (card.w - 24.0).max(20.0),
                                        cont_a,
                                    );
                                }
                                chrome::paint_menu_row(
                                    window,
                                    r,
                                    label,
                                    fb,
                                    0,
                                    cont_a,
                                    chrome::MenuRowStyle {
                                        interactive: i > 0,
                                        trailing: if *has_chevron {
                                            chrome::MenuRowTrailing::Chevron
                                        } else {
                                            chrome::MenuRowTrailing::None
                                        },
                                        ..Default::default()
                                    },
                                    |window, icon_r, icon_col| {
                                        icons::paint(window, cx, *icon, icon_r, icon_col);
                                    },
                                );
                                if i == 0 {
                                    chrome::paint_stepper(
                                        window,
                                        minus_r,
                                        plus_r,
                                        minus_fb,
                                        plus_fb,
                                        &sync_text,
                                        true,
                                        cont_a,
                                    );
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

const COVER_CARD_W: f32 = 228.0;
const COVER_CARD_H: f32 = 108.0;
const COVER_PAD: f32 = 0.0;

/// Compact Liquid Glass popover for toggling Wallpaper cover visibility & motion cover.
struct WallpaperCoverPopover {
    wp_bridge: Arc<SharedWallpaperBridge>,
    dl_bridge: Arc<SharedDesktopBridge>,
    focus: FocusHandle,
    motion: PanelMotion,
    cursor: Option<(f32, f32)>,
    row_fb: [Feedback; 2],
    sw_fracs: [f32; 2],
    sw_rubbers: [oly_ui::rubber::RubberStretch; 2],
    pressed_row: Option<usize>,
    card_rect: Box4,
    dda_window: bool,
    clear_transparent: bool,
    dda_glass: ui_v2::SidecarDdaGlass,
    was_active: bool,
    configured: bool,
    started: Instant,
    last_ms: f64,
}

impl WallpaperCoverPopover {
    fn new(
        wp_bridge: Arc<SharedWallpaperBridge>,
        dl_bridge: Arc<SharedDesktopBridge>,
        cx: &mut Context<Self>,
    ) -> Self {
        let snap = dl_bridge.read_snapshot();
        let dda_window = snap.display.desktop_refraction;
        let clear_transparent = !dda_window && snap.display.theme_mode == ThemeMode::LiquidGlass;
        Self {
            wp_bridge,
            dl_bridge,
            focus: cx.focus_handle(),
            motion: PanelMotion::default(),
            cursor: None,
            row_fb: [Feedback::default(); 2],
            sw_fracs: [
                if snap.display.show_cover { 1.0 } else { 0.0 },
                if snap.display.motion_cover { 1.0 } else { 0.0 },
            ],
            sw_rubbers: std::array::from_fn(|_| oly_ui::rubber::RubberStretch::default()),
            pressed_row: None,
            card_rect: Box4::new(COVER_PAD, COVER_PAD, COVER_CARD_W, COVER_CARD_H),
            dda_window,
            clear_transparent,
            dda_glass: ui_v2::SidecarDdaGlass::default(),
            was_active: false,
            configured: false,
            started: Instant::now(),
            last_ms: 0.0,
        }
    }

    fn row_rect(card: Box4, idx: usize) -> Box4 {
        Box4::new(
            card.x + 8.0,
            card.y + 12.0 + idx as f32 * 42.0,
            (card.w - 16.0).max(20.0),
            38.0,
        )
    }
}

impl Render for WallpaperCoverPopover {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let just_configured = !self.configured;
        if let Some(hwnd) = win32_window::hwnd_from_window(window) {
            if !self.configured {
                self.configured = true;
                window.focus(&self.focus, cx);
                let transparent = self.dda_window || self.clear_transparent;
                window.defer(cx, move |_, _| {
                    if transparent {
                        win32_window::configure_desktop_overlay(hwnd);
                    } else {
                        win32_window::configure_blurred_popover(hwnd);
                    }
                });
            }
        }
        if window.is_window_active() {
            self.was_active = true;
        } else if self.was_active {
            window.remove_window();
            return div().into_any_element();
        }
        if !win32_window::is_left_mouse_down() {
            if let Some(i) = self.pressed_row.take() {
                self.sw_rubbers[i].cancel();
            }
        } else if let Some(i) = self.pressed_row {
            if let Some((lx, ly)) = win32_window::cursor_in_window_logical(window) {
                self.cursor = Some((lx, ly));
                self.sw_rubbers[i].update(lx, ly);
            }
        }

        let now = self.started.elapsed().as_secs_f64() * 1000.0;
        let dt = (now - self.last_ms).clamp(1.0, 33.0);
        self.last_ms = now;
        self.motion.step(true, dt);

        let (pad_x, pad_top) = if self.dda_window {
            (ui_v2::OVERLAY_PAD_X, ui_v2::OVERLAY_PAD_TOP)
        } else {
            (COVER_PAD, COVER_PAD)
        };
        let card = Box4::new(pad_x, pad_top, COVER_CARD_W, COVER_CARD_H);
        self.card_rect = card;

        let snap = self.dl_bridge.read_snapshot();
        let states = [snap.display.show_cover, snap.display.motion_cover];
        let mut fb_pending = false;
        let mut sw_pending = false;
        let sw_rate = 1.0 - (-dt as f32 / 55.0).exp();
        let safe_card = Box4::new(card.x + 4.0, card.y + 4.0, (card.w - 8.0).max(8.0), (card.h - 8.0).max(8.0));
        let mut sw_boxes = [Box4::default(); 2];
        let mut sw_pulls = [[0.0_f32; 2]; 2];
        for i in 0..2 {
            let r = Self::row_rect(card, i);
            let hot = self.cursor.is_some_and(|(mx, my)| r.contains(mx, my));
            fb_pending |= self.row_fb[i].step(hot, self.pressed_row == Some(i), dt);
            sw_pending |= self.sw_rubbers[i].step(dt);
            let target = if states[i] { 1.0_f32 } else { 0.0 };
            self.sw_fracs[i] += (target - self.sw_fracs[i]) * sw_rate;
            if (target - self.sw_fracs[i]).abs() < 0.002 {
                self.sw_fracs[i] = target;
            } else {
                sw_pending = true;
            }
            let base_track = Box4::new(r.right() - 42.0, r.y + (r.h - 19.0) * 0.5, 34.0, 19.0);
            sw_boxes[i] = self.sw_rubbers[i].deform_clamped(base_track, safe_card);
            sw_pulls[i] = self.sw_rubbers[i].clamped_pull_squeeze(base_track, safe_card).0;
        }

        let surf_a = self.motion.surface_alpha();
        let cont_a = self.motion.content_alpha();
        let theme_mode = snap.display.theme_mode;
        let panel_radius = 8.0_f32;
        let transparent_radius = snap.display.corner_radius.clamp(12.0, 22.0);
        let clear_transparent = self.clear_transparent;
        let accent_hex = snap.display.accent_hex;
        let row_fb = self.row_fb;
        let fracs = self.sw_fracs;
        let dda_enabled = self.dda_window && snap.display.desktop_refraction;
        let dda_frame = self.dda_glass.prepare_popover(
            window,
            dda_enabled,
            card,
            16.0,
            snap.display.panel_glass_preset,
            theme_mode.to_ui(),
            surf_a,
        );
        let animating = just_configured
            || self.motion.pending()
            || fb_pending
            || sw_pending
            || self.pressed_row.is_some();
        ui_v2::SidecarDdaGlass::schedule_popover_refresh(
            window,
            cx,
            animating,
            dda_enabled,
            dda_frame.as_ref(),
            Some(std::time::Duration::from_millis(120)),
            |v| &mut v.dda_glass,
            &mut self.dda_glass,
        );

        div()
            .size_full()
            .track_focus(&self.focus)
            .bg(gpui_kit::transparent_black())
            .on_key_down(cx.listener(|_this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key.as_str() == "escape" {
                    window.remove_window();
                    cx.stop_propagation();
                }
            }))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
                this.cursor = Some((x, y));
                if let Some(i) = this.pressed_row {
                    this.sw_rubbers[i].update(x, y);
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    let (mx, my) = (f32::from(ev.position.x), f32::from(ev.position.y));
                    this.cursor = Some((mx, my));
                    let c = this.card_rect;
                    for i in 0..2 {
                        if Self::row_rect(c, i).contains(mx, my) {
                            this.pressed_row = Some(i);
                            this.sw_rubbers[i].begin(mx, my);
                            cx.notify();
                            return;
                        }
                    }
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseUpEvent, _, cx| {
                    let down = this.pressed_row.take();
                    let (mx, my) = (f32::from(ev.position.x), f32::from(ev.position.y));
                    if let Some(i) = down {
                        this.sw_rubbers[i].update(mx, my);
                        let was_click = this.sw_rubbers[i].release();
                        if was_click && Self::row_rect(this.card_rect, i).contains(mx, my) {
                            if i == 0 {
                                this.wp_bridge.push(WallpaperCommand::ToggleShowCover);
                            } else if i == 1 {
                                this.wp_bridge.push(WallpaperCommand::ToggleMotionCover);
                            }
                        }
                    }
                    cx.notify();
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
                                ui_v2::paint_popover_fallback(
                                    window,
                                    card,
                                    panel_radius,
                                    transparent_radius,
                                    theme_mode.to_ui(),
                                    surf_a,
                                    clear_transparent,
                                );
                            }
                            let items = [
                                ("显示封面", Icon::CoverArt, states[0], fracs[0]),
                                ("动态封面", Icon::MotionCover, states[1], fracs[1]),
                            ];
                            for (i, (label, icon, on, frac)) in items.iter().enumerate() {
                                let r = Self::row_rect(card, i);
                                let fb = row_fb[i];
                                chrome::paint_menu_row(
                                    window,
                                    r,
                                    label,
                                    fb,
                                    accent_hex,
                                    cont_a,
                                    chrome::MenuRowStyle {
                                        radius: 10.0,
                                        ..Default::default()
                                    },
                                    |window, icon_r, icon_col| {
                                        icons::paint(window, cx, *icon, icon_r, icon_col);
                                    },
                                );
                                let sw_box = sw_boxes[i];
                                let sw_pull = sw_pulls[i];
                                let sw_fb = Feedback { pull: [0.0, 0.0], squeeze: [0.0, 0.0], ..fb };
                                chrome::paint_pseudo3d_shadow(window, sw_box, sw_box.h * 0.5, sw_pull, cont_a);
                                chrome::paint_switch_with_accent(
                                    window,
                                    sw_box.x,
                                    sw_box.y,
                                    sw_box.w,
                                    sw_box.h,
                                    *on,
                                    *frac,
                                    sw_fb,
                                    accent_hex,
                                    cont_a,
                                );
                                chrome::paint_pseudo3d_tilt_sheen(window, sw_box, sw_box.h * 0.5, sw_pull, cont_a);
                            }
                        });
                    },
                )
                .size_full(),
            )
            .into_any_element()
    }
}
