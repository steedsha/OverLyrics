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

use gpui_kit::{App, Context, Window};
use oly_core::scroll::{Spring, SpringParams};
use oly_ui::interaction::{Feedback, state_icon_spring};

use super::SharedWallpaperBridge;
use crate::player::desktop_lyrics::{
    DesktopCommand, DesktopVolumePopover, PickerHostTarget, SharedDesktopBridge,
    open_or_resize_lyrics_picker,
};
use crate::player::model::Box4;
use crate::player::ui_v2;

use super::cover_popover::{COVER_CARD_H, COVER_CARD_W, COVER_PAD, WallpaperCoverPopover};
use super::more_popover::{MORE_WIN_H, MORE_WIN_W, WallpaperMorePopover};

mod paint;

pub const CONTROL_BAR_W: f32 = 316.0;
pub const CONTROL_BAR_H: f32 = 78.0;
pub(super) const PILL_PAD: f32 = 10.0;
pub(super) const COLLAPSED_W: f32 = 148.0;
pub(super) const COLLAPSED_H: f32 = 12.0;
pub(super) const COLLAPSE_DELAY_MS: f64 = 420.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum BarBtn {
    Pin,
    Volume,
    Prev,
    Play,
    Next,
    More,
    Close,
}

#[derive(Clone, Copy)]
pub(super) struct DragState {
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
        if self
            .dl_bridge
            .reset_manual_search_ui_if_owned(crate::player::desktop_lyrics::PickerOwner::Wallpaper)
        {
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
