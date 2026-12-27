use std::collections::HashMap;
use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use gpui::{
    Context, InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement, Render, ScrollDelta, ScrollEvent, Styled, Window,
    canvas, div,
};
use oly_core::scroll::{Spring, SpringParams};
use oly_ui::chrome;
use oly_ui::elastic::{Elastic, PressGesture};
use oly_ui::interaction::Feedback;
use oly_ui::win32_window;

use super::{SharedWallpaperBridge, WallpaperCommand};
use crate::player::desktop_lyrics::{DesktopCommand, SharedDesktopBridge};
use crate::player::icons::Icon;
use crate::player::model::{Box4, CoverLayout, ThemeMode, offset_label};
use crate::player::ui_v2::more_menu::{
    MoreDockLayout, MoreDockPaintProps, MoreDockTarget, compute_standalone_lyrics_layout,
    entry_brand_visual, format_sync_short, paint_dock_anchor_and_div, paint_dock_pill_toggle,
    paint_dock_root_tile, paint_dock_segmented_3, paint_dock_stepper_well, paint_more_dock,
    standalone_lyrics_card_width,
};
use crate::player::ui_v2::{self, DockAnchorAlign};

pub(super) const MORE_WIN_W: f32 = 368.0;
pub(super) const MORE_WIN_H: f32 = 54.0;
const SYNC_W: f32 = 204.0;
const COVER_W: f32 = 284.0;
const COMPACT_H: f32 = 46.0;
const LYRICS_H: f32 = 62.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum WallpaperDockPage {
    #[default]
    Root,
    Sync,
    Lyrics,
    Cover,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum WpHit {
    Close,
    Back,
    RootSync,
    RootLyrics,
    RootCover,
    RootDesktop,
    RootSettings,
    SyncMinus,
    SyncReset,
    SyncPlus,
    CoverSeg(usize),
    CoverMotion,
    Candidate(usize),
    ScrollPrev,
    ScrollNext,
    PickFolder,
    AiTranslate,
    Search,
    Import,
    Refresh,
}

/// Concentric Liquid Glass capsule dock for Wallpaper Mode, unified 1:1 with Main Window `MoreDock`:
/// - `Root`: `[ × | 同步 | 词源 | 封面 | 桌词 | 设置 ]`
/// - `Sync`: `[ < | [ −  0ms  + ] ]`
/// - `Lyrics`: `[ < | QQ | 酷狗 | Apple | 网易云 | LRCLIB | (✦智译) | 🔍 + ↻ ]`
/// - `Cover`: `[ < | [ 经典 | 融合 | 隐藏 ] | 动态 ]`
pub(super) struct WallpaperMorePopover {
    wp_bridge: Arc<SharedWallpaperBridge>,
    dl_bridge: Arc<SharedDesktopBridge>,
    host: ui_v2::SidecarPopoverHost,
    bar_weak: gpui::WeakEntity<super::control_bar::WallpaperControlBar>,
    picker_open_flag: Arc<AtomicBool>,
    page: WallpaperDockPage,
    cover_lens: chrome::SegmentedLens,
    cover_track: Box4,
    lyrics_scroll_x: Spring,
    lyrics_max_scroll_x: f32,
    lyrics_strip_rect: Option<Box4>,
    lyrics_strip_drag: Option<(f32, f32, bool)>,
    refresh_angle: f32,
    refresh_spinning: bool,
    feedback: HashMap<WpHit, Feedback>,
    elastics: HashMap<WpHit, Elastic>,
    press_gesture: PressGesture,
    pressed_hit: Option<WpHit>,
    pressed_candidate: Option<(String, String, usize)>,
    sync_repeat: oly_ui::interaction::StepperRepeat,
    keep_open_for_dialog: bool,
    cursor: Option<(f32, f32)>,
    card_rect: Box4,
    hits: Vec<(WpHit, Box4)>,
}

impl WallpaperMorePopover {
    pub(super) fn new(
        wp_bridge: Arc<SharedWallpaperBridge>,
        dl_bridge: Arc<SharedDesktopBridge>,
        bar_weak: gpui::WeakEntity<super::control_bar::WallpaperControlBar>,
        picker_open_flag: Arc<AtomicBool>,
        cx: &mut Context<Self>,
    ) -> Self {
        let snap = dl_bridge.read_snapshot();
        let host = ui_v2::SidecarPopoverHost::new(
            snap.display.desktop_refraction,
            cx.focus_handle(),
        );
        let mut lyrics_scroll_x = Spring::new(0.0);
        lyrics_scroll_x.update_params(SpringParams::new(240.0, 26.0));
        Self {
            wp_bridge,
            dl_bridge,
            host,
            bar_weak,
            picker_open_flag,
            page: WallpaperDockPage::Root,
            cover_lens: chrome::SegmentedLens::default(),
            cover_track: Box4::default(),
            lyrics_scroll_x,
            lyrics_max_scroll_x: 0.0,
            lyrics_strip_rect: None,
            lyrics_strip_drag: None,
            refresh_angle: 0.0,
            refresh_spinning: false,
            feedback: HashMap::new(),
            elastics: HashMap::new(),
            press_gesture: PressGesture::default(),
            pressed_hit: None,
            pressed_candidate: None,
            sync_repeat: oly_ui::interaction::StepperRepeat::default(),
            keep_open_for_dialog: false,
            cursor: None,
            card_rect: Box4::new(0.0, 0.0, MORE_WIN_W, MORE_WIN_H),
            hits: Vec::new(),
        }
    }

    fn desired_card_size(&self, snap: &crate::player::desktop_lyrics::DesktopSnapshot) -> (f32, f32) {
        match self.page {
            WallpaperDockPage::Root => (MORE_WIN_W, MORE_WIN_H),
            WallpaperDockPage::Sync => (SYNC_W, COMPACT_H),
            WallpaperDockPage::Cover => (COVER_W, COMPACT_H),
            WallpaperDockPage::Lyrics => {
                let has_track = !snap.track_title.trim().is_empty() && snap.track_title != "未在播放";
                let show_ai = snap
                    .candidates
                    .iter()
                    .find(|c| c.selected)
                    .is_some_and(|c| !c.has_translation && !c.smart_translation_key.is_empty());
                let w = standalone_lyrics_card_width(snap.candidates.len(), has_track, show_ai);
                (w, LYRICS_H)
            }
        }
    }

    fn clear_press(&mut self) {
        self.pressed_hit = None;
        self.pressed_candidate = None;
        self.lyrics_strip_drag = None;
        self.sync_repeat.cancel();
        self.cover_lens.end_drag();
        self.press_gesture.cancel();
    }

    fn set_page(&mut self, next: WallpaperDockPage, window: &mut Window, cx: &mut Context<Self>) {
        if self.page == next {
            return;
        }
        if self.page == WallpaperDockPage::Lyrics {
            let bar = self.bar_weak.clone();
            cx.defer(move |cx| {
                let _ = bar.update(cx, |b, cx| b.close_side_popovers(cx));
            });
        }
        self.page = next;
        self.lyrics_scroll_x.set_position(0.0);
        self.lyrics_scroll_x.set_target_position(0.0);
        self.cover_lens.reset();
        self.clear_press();
        let snap = self.dl_bridge.read_snapshot();
        let (cw, ch) = self.desired_card_size(&snap);
        self.host.resize_anchored(window, cx, cw, ch, DockAnchorAlign::Left);
    }

    fn commit_cover_release(&mut self, x: f32) -> bool {
        if let Some(WpHit::CoverSeg(initial)) = self.pressed_hit {
            self.pressed_hit = None;
            let slot = if self.cover_track.w > 1.0 {
                self.cover_lens
                    .slot_at_release(self.cover_track.x, self.cover_track.w, 3, x)
            } else {
                initial
            };
            self.cover_lens.end_drag();
            self.press_gesture.cancel();
            let (show_cover, fusion) = match slot {
                0 => (true, false),
                1 => (true, true),
                _ => (false, false),
            };
            self.wp_bridge
                .push(WallpaperCommand::SetCoverMode { show_cover, fusion });
            true
        } else {
            false
        }
    }

    fn card_screen_rect(&self, window: &Window) -> Box4 {
        let wb = window.bounds();
        Box4::new(
            f32::from(wb.origin.x) + self.card_rect.x,
            f32::from(wb.origin.y) + self.card_rect.y,
            self.card_rect.w,
            self.card_rect.h,
        )
    }
}

impl Render for WallpaperMorePopover {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if window.is_window_active() {
            self.keep_open_for_dialog = false;
        }
        let picker_open = self.picker_open_flag.load(Ordering::SeqCst);
        let dragging_interactive = self.pressed_hit.is_some()
            || self.lyrics_strip_drag.is_some()
            || self.cover_lens.is_dragging();
        let (just_configured, should_close) = self.host.step_window(
            window,
            cx,
            self.keep_open_for_dialog || picker_open || dragging_interactive,
        );
        if just_configured {
            self.page = WallpaperDockPage::Root;
            self.cursor = None;
            self.clear_press();
            self.cover_lens.reset();
            self.host.resize_anchored(
                window,
                cx,
                MORE_WIN_W,
                MORE_WIN_H,
                DockAnchorAlign::Left,
            );
        }
        if self.host.check_cascade_blur(window, picker_open && !self.keep_open_for_dialog) {
            let bar = self.bar_weak.clone();
            cx.defer(move |cx| {
                let _ = bar.update(cx, |b, cx| b.dismiss_cascade_if_inactive(cx));
            });
        }
        if should_close {
            let bar = self.bar_weak.clone();
            cx.defer(move |cx| {
                let _ = bar.update(cx, |b, cx| b.close_side_popovers(cx));
            });
            self.dl_bridge.mark_wallpaper_more_closed();
            self.host.hide_window(window);
            return div().into_any_element();
        }
        if !win32_window::is_left_mouse_down() {
            if self.pressed_hit.is_some() || self.lyrics_strip_drag.is_some() {
                let release_x = win32_window::cursor_in_window_logical(window)
                    .or(self.cursor)
                    .map(|(lx, _)| lx)
                    .unwrap_or(0.0);
                if !self.commit_cover_release(release_x) {
                    self.clear_press();
                }
            }
        } else if self.pressed_hit.is_some() || self.lyrics_strip_drag.is_some() {
            if let Some((lx, ly)) = win32_window::cursor_in_window_logical(window) {
                self.cursor = Some((lx, ly));
                self.press_gesture.update(lx, ly);
                if matches!(self.pressed_hit, Some(WpHit::CoverSeg(_))) && self.cover_track.w > 1.0 {
                    self.cover_lens
                        .update_drag(lx, self.cover_track.x, self.cover_track.w, 3, 1.5);
                    let slot = self
                        .cover_lens
                        .slot_at(self.cover_track.x, self.cover_track.w, 3, lx);
                    self.pressed_hit = Some(WpHit::CoverSeg(slot));
                }
            }
        }

        let (now, dt) = self.host.step_motion(80.0);
        let sync_step = ui_v2::step_held_repeat(
            &mut self.sync_repeat,
            matches!(self.pressed_hit, Some(WpHit::SyncMinus | WpHit::SyncPlus)),
            now,
        );
        if sync_step != 0 {
            self.dl_bridge.push(DesktopCommand::SyncNudge(sync_step as i64 * 200));
        }

        let snap = self.dl_bridge.read_snapshot();
        if self.page == WallpaperDockPage::Lyrics
            && self.pressed_hit.is_none()
            && self.lyrics_strip_drag.is_none()
        {
            let (cw, ch) = self.desired_card_size(&snap);
            self.host.resize_anchored(window, cx, cw, ch, DockAnchorAlign::Left);
        }

        let vp = window.viewport_size();
        let win_w = f32::from(vp.width).max(1.0);
        let win_h = f32::from(vp.height).max(1.0);
        let (pad_x, pad_top, pad_bot) = self.host.card_padding(0.0);
        let card = Box4::new(
            pad_x,
            pad_top,
            (win_w - pad_x * 2.0).max(120.0),
            (win_h - pad_top - pad_bot).max(40.0),
        );
        self.card_rect = card;

        if snap.refresh_searching {
            self.refresh_spinning = true;
        }
        if self.page != WallpaperDockPage::Lyrics && !snap.refresh_searching {
            self.refresh_angle = 0.0;
            self.refresh_spinning = false;
        } else if self.refresh_spinning || self.refresh_angle > 0.0 {
            let next = self.refresh_angle + std::f32::consts::TAU * 1.45 * (dt as f32 / 1000.0);
            if next >= std::f32::consts::TAU {
                if snap.refresh_searching {
                    self.refresh_angle = next % std::f32::consts::TAU;
                } else {
                    self.refresh_angle = 0.0;
                    self.refresh_spinning = false;
                }
            } else {
                self.refresh_angle = next;
            }
        }

        let edge_pad = 6.0_f32;
        let anchor_sz = 34.0_f32;
        let div_gap = 10.0_f32;
        let anchor_btn = Box4::new(
            card.x + edge_pad,
            card.y + (card.h - anchor_sz) * 0.5,
            anchor_sz,
            anchor_sz,
        );
        let anchor_div_x = anchor_btn.right() + div_gap * 0.5;
        let content_left = anchor_btn.right() + div_gap;
        let content_right = (card.right() - edge_pad).max(content_left + 40.0);
        let inner_y = card.y + 4.0;
        let inner_h = (card.h - 8.0).max(24.0);

        let mut hits: Vec<(WpHit, Box4)> = Vec::new();
        let mut root_tiles: Vec<(WpHit, Box4)> = Vec::new();
        let mut sync_rects = (Box4::default(), Box4::default(), Box4::default(), Box4::default());
        let mut cover_rects = (Box4::default(), 0.0_f32, Box4::default());
        let mut cover_lens_rect = Box4::default();
        let mut cover_swell = 0.0_f32;
        let mut lyrics_layout: Option<MoreDockLayout> = None;
        self.lyrics_strip_rect = None;
        self.lyrics_max_scroll_x = 0.0;

        let cover_active: usize = if !snap.display.show_cover {
            2
        } else if snap.display.cover_layout == CoverLayout::Classic {
            0
        } else {
            1
        };

        match self.page {
            WallpaperDockPage::Root => {
                hits.push((WpHit::Close, anchor_btn));
                let items = [
                    WpHit::RootSync,
                    WpHit::RootLyrics,
                    WpHit::RootCover,
                    WpHit::RootDesktop,
                    WpHit::RootSettings,
                ];
                let gap = 4.0_f32;
                let avail = (content_right - content_left).max(160.0);
                let sw = ((avail - gap * 4.0) / 5.0).min(58.0).max(40.0);
                let total = sw * 5.0 + gap * 4.0;
                let mut x = content_left + ((avail - total) * 0.5).max(0.0);
                for h in items {
                    let r = Box4::new(x, inner_y, sw, inner_h);
                    root_tiles.push((h, r));
                    hits.push((h, r));
                    x += sw + gap;
                }
            }
            WallpaperDockPage::Sync => {
                hits.push((WpHit::Back, anchor_btn));
                let well_h = (card.h - 10.0).max(28.0);
                let well_y = card.y + (card.h - well_h) * 0.5;
                let well = Box4::new(content_left, well_y, (content_right - content_left).max(116.0), well_h);
                let bsz = (well_h - 4.0).max(24.0);
                let by = well_y + (well_h - bsz) * 0.5;
                let minus = Box4::new(well.x + 2.0, by, bsz, bsz);
                let plus = Box4::new(well.right() - bsz - 2.0, by, bsz, bsz);
                let val_r = Box4::new(minus.right(), well_y, (plus.x - minus.right()).max(36.0), well_h);
                sync_rects = (well, minus, val_r, plus);
                hits.push((WpHit::SyncMinus, minus));
                hits.push((WpHit::SyncPlus, plus));
                if snap.sync_offset_ms != 0 {
                    hits.push((WpHit::SyncReset, val_r));
                }
            }
            WallpaperDockPage::Cover => {
                hits.push((WpHit::Back, anchor_btn));
                let well_h = (card.h - 12.0).max(28.0);
                let wy = card.y + (card.h - well_h) * 0.5;
                let motion_w = 50.0_f32;
                let div_w = 11.0_f32;
                let seg_w = (content_right - content_left - div_w - motion_w).max(116.0);
                let seg_well = Box4::new(content_left, wy, seg_w, well_h);
                self.cover_track = seg_well;
                let div_x = seg_well.right() + div_w * 0.5;
                let motion_x = seg_well.right() + div_w;
                let motion_r = Box4::new(motion_x, wy, (content_right - motion_x).max(40.0), well_h);
                cover_rects = (seg_well, div_x, motion_r);
                let cw = seg_well.w / 3.0;
                for i in 0..3 {
                    let sx = seg_well.x + i as f32 * cw;
                    let sw = if i == 2 { seg_well.right() - sx } else { cw };
                    hits.push((WpHit::CoverSeg(i), Box4::new(sx, seg_well.y, sw, seg_well.h)));
                }
                hits.push((WpHit::CoverMotion, motion_r));

                let pad = 1.5_f32;
                let slot_w = (cw - 2.0 * pad).max(16.0);
                let slot_x = pad + cover_active as f32 * cw;
                let held = matches!(self.pressed_hit, Some(WpHit::CoverSeg(_)));
                self.cover_lens.step(slot_x, slot_w, held, dt);
                let raw = self.cover_lens.rect(
                    seg_well.x,
                    seg_well.y + pad,
                    (seg_well.h - 2.0 * pad).max(12.0),
                    Feedback::default(),
                );
                cover_lens_rect = chrome::SegmentedLens::clamp_horizontal_lens(
                    raw,
                    seg_well,
                    slot_w,
                    anchor_div_x + 1.0,
                    motion_r.x - 1.0,
                    card.h + 2.0,
                );
                cover_swell = self.cover_lens.swell();
            }
            WallpaperDockPage::Lyrics => {
                let has_track = !snap.track_title.trim().is_empty() && snap.track_title != "未在播放";
                let show_ai = snap
                    .candidates
                    .iter()
                    .find(|c| c.selected)
                    .is_some_and(|c| !c.has_translation && !c.smart_translation_key.is_empty());
                let probe = compute_standalone_lyrics_layout(
                    card,
                    snap.candidates.len(),
                    has_track,
                    show_ai,
                    self.lyrics_scroll_x.position() as f32,
                );
                let clamped_t = (self.lyrics_scroll_x.target() as f32).clamp(0.0, probe.max_scroll_x);
                self.lyrics_scroll_x.set_target_position(clamped_t as f64);
                self.lyrics_scroll_x.update(dt / 1000.0);
                let sx = (self.lyrics_scroll_x.position() as f32).clamp(0.0, probe.max_scroll_x);
                let layout = compute_standalone_lyrics_layout(
                    card,
                    snap.candidates.len(),
                    has_track,
                    show_ai,
                    sx,
                );
                self.lyrics_max_scroll_x = layout.max_scroll_x;
                self.lyrics_strip_rect = Some(layout.strip_clip);
                hits.push((WpHit::Back, layout.close_or_back));
                let clip = layout.strip_clip;
                for (i, &r) in layout.strip_items.iter().enumerate() {
                    let x0 = r.x.max(clip.x);
                    let x1 = r.right().min(clip.right());
                    if x1 - x0 >= 8.0 {
                        hits.push((WpHit::Candidate(i), Box4::new(x0, r.y, x1 - x0, r.h)));
                    }
                }
                if layout.can_scroll_prev {
                    if let Some(pb) = layout.scroll_prev_btn {
                        hits.push((WpHit::ScrollPrev, pb));
                    }
                }
                if layout.can_scroll_next {
                    if let Some(nb) = layout.scroll_next_btn {
                        hits.push((WpHit::ScrollNext, nb));
                    }
                }
                if let Some(fb) = layout.empty_folder_btn {
                    hits.push((WpHit::PickFolder, fb));
                }
                if let Some(ab) = layout.ai_btn {
                    hits.push((WpHit::AiTranslate, ab));
                }
                if let Some(sb) = layout.search_btn {
                    hits.push((WpHit::Search, sb));
                }
                if let Some(ib) = layout.import_btn {
                    hits.push((WpHit::Import, ib));
                }
                if let Some(rb) = layout.refresh_btn {
                    hits.push((WpHit::Refresh, rb));
                }
                lyrics_layout = Some(layout);
            }
        }
        self.hits = hits.clone();

        let raw_delta = self.press_gesture.delta();
        let mut fb_pending = false;
        let mut el_pending = false;
        for (hit, rect) in &hits {
            let hot = self.cursor.is_some_and(|(mx, my)| rect.contains(mx, my));
            let held = self.pressed_hit == Some(*hit);
            let fb = self.feedback.entry(*hit).or_default();
            fb_pending |= fb.step(hot, held, dt);
            let el = self.elastics.entry(*hit).or_default();
            el.step(raw_delta, held, dt);
            el_pending |= el.pending();
            fb.pull = el.pull();
            fb.squeeze = el.squeeze();
            fb.press = el.pressure().clamp(0.0, 1.0);
        }

        let fb_map = self.feedback.clone();
        let surf_a = self.host.motion.surface_alpha();
        let cont_a = self.host.motion.content_alpha();
        let theme_mode = snap.display.theme_mode.overlay_mode();
        let light_panel = theme_mode == ThemeMode::Light;
        let accent_hex = snap.display.accent_hex;
        let page = self.page;
        let sync_offset_ms = snap.sync_offset_ms;
        let sync_label = offset_label(sync_offset_ms);
        let lyrics_sub = snap
            .candidates
            .iter()
            .find(|c| c.selected)
            .map(|e| entry_brand_visual(e, accent_hex).3)
            .unwrap_or_default();
        let cover_sub = if !snap.display.show_cover {
            "已隐藏"
        } else if snap.display.cover_layout == CoverLayout::Classic {
            "经典"
        } else {
            "融合"
        };
        let motion_on = snap.display.motion_cover;
        let desktop_on = snap.desktop_lyrics_active;
        let cover_vis_slot = if let Some(WpHit::CoverSeg(k)) = self.pressed_hit {
            k
        } else {
            cover_active
        };
        let refresh_angle = self.refresh_angle;
        let dda_enabled = self.host.dda_window && snap.display.desktop_refraction;
        let animating = just_configured
            || self.host.motion.pending()
            || fb_pending
            || el_pending
            || self.cover_lens.pending()
            || !self.lyrics_scroll_x.arrived()
            || self.refresh_spinning
            || self.refresh_angle > 0.0
            || self.pressed_hit.is_some()
            || self.sync_repeat.is_active();
        let pill_r = card.h * 0.5;
        let dda_frame = self.host.prepare_and_schedule(
            window,
            cx,
            card,
            pill_r,
            dda_enabled,
            oly_ui::glass::GlassRole::Popover,
            theme_mode.to_ui(),
            animating,
            |v| &mut v.host.dda_glass,
        );

        div()
            .size_full()
            .track_focus(&self.host.focus)
            .bg(gpui::transparent_black())
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key.as_str() == "escape" {
                    if this.page != WallpaperDockPage::Root {
                        this.set_page(WallpaperDockPage::Root, window, cx);
                    } else {
                        let bar = this.bar_weak.clone();
                        cx.defer(move |cx| {
                            let _ = bar.update(cx, |b, cx| b.close_side_popovers(cx));
                        });
                        this.dl_bridge.clear_wallpaper_more_closed();
                        this.host.hide_window(window);
                    }
                    cx.stop_propagation();
                    cx.notify();
                }
            }))
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                let dy = match ev.delta {
                    ScrollDelta::Lines(p) => p.y,
                    ScrollDelta::Pixels(p) => f32::from(p.y) / 24.0,
                };
                match this.page {
                    WallpaperDockPage::Sync if dy.abs() >= 0.01 => {
                        let mult = if win32_window::is_shift_down() { 10 } else { 1 };
                        let dir = if dy > 0.0 { 1 } else { -1 };
                        this.dl_bridge.push(DesktopCommand::SyncNudge(dir * mult * 200));
                        cx.notify();
                    }
                    WallpaperDockPage::Lyrics if this.lyrics_max_scroll_x > 0.5 => {
                        let delta_px = match ev.delta {
                            ScrollDelta::Pixels(d) => {
                                let dx = f32::from(d.x);
                                if dx.abs() > 0.5 { -dx } else { -f32::from(d.y) }
                            }
                            ScrollDelta::Lines(d) => {
                                let dx = d.x;
                                if dx.abs() > 0.01 { -dx * 54.0 } else { -d.y * 54.0 }
                            }
                        };
                        if delta_px.abs() >= 0.5 {
                            let next = (this.lyrics_scroll_x.target() as f32 + delta_px)
                                .clamp(0.0, this.lyrics_max_scroll_x);
                            this.lyrics_scroll_x.set_target_position(next as f64);
                            cx.notify();
                        }
                    }
                    _ => {}
                }
            }))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
                this.cursor = Some((x, y));
                if let Some((ox, start_scroll, mut dragged)) = this.lyrics_strip_drag {
                    let dx = x - ox;
                    if !dragged && dx.abs() > 5.0 {
                        dragged = true;
                        this.pressed_hit = None;
                        this.pressed_candidate = None;
                    }
                    if dragged {
                        let next = (start_scroll - dx).clamp(0.0, this.lyrics_max_scroll_x);
                        this.lyrics_scroll_x.set_position(next as f64);
                        this.lyrics_scroll_x.set_target_position(next as f64);
                    }
                    this.lyrics_strip_drag = Some((ox, start_scroll, dragged));
                } else if this.pressed_hit.is_some() {
                    this.press_gesture.update(x, y);
                    if matches!(this.pressed_hit, Some(WpHit::CoverSeg(_))) && this.cover_track.w > 1.0 {
                        this.cover_lens
                            .update_drag(x, this.cover_track.x, this.cover_track.w, 3, 1.5);
                        let slot = this.cover_lens.slot_at(this.cover_track.x, this.cover_track.w, 3, x);
                        this.pressed_hit = Some(WpHit::CoverSeg(slot));
                    }
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    if this.page != WallpaperDockPage::Lyrics {
                        return;
                    }
                    let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
                    if let Some(WpHit::Candidate(i)) =
                        this.hits.iter().find(|(_, r)| r.contains(x, y)).map(|(h, _)| *h)
                    {
                        let snap = this.dl_bridge.read_snapshot();
                        if let Some(entry) = snap
                            .candidates
                            .get(i)
                            .filter(|e| e.source == "custom" && e.path.as_os_str().is_empty())
                        {
                            this.dl_bridge.push(DesktopCommand::DeleteCustomLyric(entry.id.clone()));
                            cx.notify();
                        }
                    }
                }),
            )
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
                    this.cursor = Some((x, y));
                    let hit = this.hits.iter().find(|(_, r)| r.contains(x, y)).map(|(h, _)| *h);
                    this.press_gesture.begin(x, y);
                    this.pressed_hit = hit;
                    if let Some(WpHit::Candidate(i)) = hit {
                        let snap = this.dl_bridge.read_snapshot();
                        this.pressed_candidate = snap
                            .candidates
                            .get(i)
                            .map(|r| (r.source.clone(), r.id.clone(), r.candidate_index));
                    } else {
                        this.pressed_candidate = None;
                    }
                    if this.page == WallpaperDockPage::Lyrics
                        && this.lyrics_max_scroll_x > 0.5
                        && !matches!(hit, Some(WpHit::ScrollPrev | WpHit::ScrollNext))
                        && this.lyrics_strip_rect.is_some_and(|r| r.contains(x, y))
                    {
                        this.lyrics_strip_drag =
                            Some((x, this.lyrics_scroll_x.position() as f32, false));
                    }
                    match hit {
                        Some(WpHit::CoverSeg(_)) if this.cover_track.w > 1.0 => {
                            this.cover_lens
                                .update_drag(x, this.cover_track.x, this.cover_track.w, 3, 1.5);
                        }
                        Some(WpHit::SyncMinus | WpHit::SyncPlus) => {
                            let dir = if hit == Some(WpHit::SyncPlus) { 1 } else { -1 };
                            this.sync_repeat.begin(dir, this.host.elapsed_ms(), win32_window::is_shift_down());
                        }
                        _ => {}
                    }
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseUpEvent, window, cx| {
                    let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
                    if let Some((_, _, dragged)) = this.lyrics_strip_drag.take() {
                        if dragged {
                            this.clear_press();
                            cx.notify();
                            return;
                        }
                    }
                    this.press_gesture.update(x, y);
                    if this.commit_cover_release(x) {
                        cx.notify();
                        return;
                    }
                    let pressed = this.pressed_hit.take();
                    let pressed_cand = this.pressed_candidate.take();

                    let cur_hit = this.hits.iter().find(|(_, r)| r.contains(x, y)).map(|(h, _)| *h);
                    let same = pressed.is_some() && cur_hit == pressed;
                    let click = this.press_gesture.release(same);
                    if matches!(pressed, Some(WpHit::SyncMinus | WpHit::SyncPlus)) {
                        let dir = if pressed == Some(WpHit::SyncPlus) { 1 } else { -1 };
                        let step = this.sync_repeat.finish_click(dir, win32_window::is_shift_down());
                        if click && step != 0 {
                            this.dl_bridge.push(DesktopCommand::SyncNudge(step as i64 * 200));
                        }
                        cx.notify();
                        return;
                    }
                    this.sync_repeat.cancel();
                    if !click {
                        cx.notify();
                        return;
                    }
                    let card_screen = this.card_screen_rect(window);
                    let bar = this.bar_weak.clone();
                    match pressed {
                        Some(WpHit::Close) => {
                            cx.defer(move |cx| {
                                let _ = bar.update(cx, |b, cx| b.close_side_popovers(cx));
                            });
                            this.dl_bridge.clear_wallpaper_more_closed();
                            this.host.hide_window(window);
                        }
                        Some(WpHit::Back) => this.set_page(WallpaperDockPage::Root, window, cx),
                        Some(WpHit::RootSync) => this.set_page(WallpaperDockPage::Sync, window, cx),
                        Some(WpHit::RootLyrics) => this.set_page(WallpaperDockPage::Lyrics, window, cx),
                        Some(WpHit::RootCover) => this.set_page(WallpaperDockPage::Cover, window, cx),
                        Some(WpHit::RootDesktop) => {
                            this.wp_bridge.push(WallpaperCommand::SwitchToDesktopLyrics);
                        }
                        Some(WpHit::RootSettings) => {
                            cx.defer(move |cx| {
                                let _ = bar.update(cx, |b, cx| b.close_side_popovers(cx));
                            });
                            this.wp_bridge.push(WallpaperCommand::OpenSettings);
                            this.dl_bridge.clear_wallpaper_more_closed();
                            this.host.hide_window(window);
                        }
                        Some(WpHit::SyncReset) => {
                            let cur = this.dl_bridge.read_snapshot().sync_offset_ms;
                            if cur != 0 {
                                this.dl_bridge.push(DesktopCommand::SyncNudge(-cur));
                            }
                        }
                        Some(WpHit::CoverMotion) => {
                            this.wp_bridge.push(WallpaperCommand::ToggleMotionCover);
                        }
                        Some(WpHit::Candidate(i)) => {
                            let snap = this.dl_bridge.read_snapshot();
                            if let Some((source, id, candidate_index)) = pressed_cand.or_else(|| {
                                snap.candidates
                                    .get(i)
                                    .map(|r| (r.source.clone(), r.id.clone(), r.candidate_index))
                            }) {
                                this.dl_bridge.push(DesktopCommand::PickCandidate {
                                    source,
                                    id,
                                    candidate_index,
                                    fallback_index: i,
                                });
                            }
                        }
                        Some(WpHit::ScrollPrev) => {
                            let next = (this.lyrics_scroll_x.target() as f32 - 172.0)
                                .clamp(0.0, this.lyrics_max_scroll_x);
                            this.lyrics_scroll_x.set_target_position(next as f64);
                        }
                        Some(WpHit::ScrollNext) => {
                            let next = (this.lyrics_scroll_x.target() as f32 + 172.0)
                                .clamp(0.0, this.lyrics_max_scroll_x);
                            this.lyrics_scroll_x.set_target_position(next as f64);
                        }
                        Some(WpHit::PickFolder) => {
                            this.keep_open_for_dialog = true;
                            this.dl_bridge.push(DesktopCommand::PickLyricsFolder);
                        }
                        Some(WpHit::AiTranslate) => {
                            let snap = this.dl_bridge.read_snapshot();
                            if let Some((idx, entry)) =
                                snap.candidates.iter().enumerate().find(|(_, e)| e.selected)
                            {
                                if !entry.has_translation && !entry.smart_translation_key.is_empty() {
                                    this.dl_bridge.push(DesktopCommand::ToggleSmartTranslation {
                                        key: entry.smart_translation_key.clone(),
                                        fallback_index: idx,
                                    });
                                }
                            }
                        }
                        Some(WpHit::Search) => {
                            window.defer(cx, move |w, cx| {
                                let _ = bar.update(cx, |b, cx| b.toggle_picker_side(card_screen, w, cx));
                            });
                        }
                        Some(WpHit::Import) => {
                            this.keep_open_for_dialog = true;
                            this.dl_bridge.push(DesktopCommand::ImportLyrics);
                        }
                        Some(WpHit::Refresh) => {
                            this.refresh_spinning = true;
                            this.dl_bridge.push(DesktopCommand::RefreshLyrics);
                        }
                        _ => {}
                    }
                    cx.notify();
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseUpEvent, _, cx| {
                    let x = f32::from(ev.position.x);
                    if !this.commit_cover_release(x) {
                        this.clear_press();
                    }
                    cx.notify();
                }),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, _, window, cx| {
                        chrome::with_theme_mode(theme_mode.to_ui(), || {
                            let fb = |h: WpHit| fb_map.get(&h).copied().unwrap_or_default();
                            ui_v2::paint_sidecar_popover_backdrop(
                                window,
                                dda_frame,
                                card,
                                pill_r,
                                oly_ui::glass::GlassRole::Popover,
                                theme_mode.to_ui(),
                                surf_a,
                            );
                            match page {
                                WallpaperDockPage::Root => {
                                    paint_dock_anchor_and_div(
                                        window,
                                        cx,
                                        anchor_btn,
                                        anchor_div_x,
                                        card.y,
                                        card.h,
                                        true,
                                        light_panel,
                                        fb(WpHit::Close),
                                        cont_a,
                                    );
                                    let sync_short = format_sync_short(sync_offset_ms);
                                    for &(h, r) in &root_tiles {
                                        let (icon, label, sub, active): (
                                            Icon,
                                            &str,
                                            Option<&str>,
                                            bool,
                                        ) = match h {
                                            WpHit::RootSync => (
                                                Icon::Sync,
                                                sync_short.as_str(),
                                                None,
                                                sync_offset_ms != 0,
                                            ),
                                            WpHit::RootLyrics => (
                                                Icon::Lyrics,
                                                "词源",
                                                (!lyrics_sub.is_empty()).then_some(lyrics_sub.as_str()),
                                                false,
                                            ),
                                            WpHit::RootCover => (
                                                Icon::MotionCover,
                                                "封面",
                                                Some(cover_sub),
                                                false,
                                            ),
                                            WpHit::RootDesktop => (
                                                Icon::DesktopLyrics,
                                                "桌词",
                                                None,
                                                desktop_on,
                                            ),
                                            _ => (Icon::Settings, "设置", None, false),
                                        };
                                        paint_dock_root_tile(
                                            window,
                                            cx,
                                            r,
                                            icon,
                                            label,
                                            sub,
                                            active,
                                            false,
                                            light_panel,
                                            accent_hex,
                                            fb(h),
                                            cont_a,
                                        );
                                    }
                                }
                                WallpaperDockPage::Sync => {
                                    paint_dock_anchor_and_div(
                                        window,
                                        cx,
                                        anchor_btn,
                                        anchor_div_x,
                                        card.y,
                                        card.h,
                                        false,
                                        light_panel,
                                        fb(WpHit::Back),
                                        cont_a,
                                    );
                                    let (well, minus, val_r, plus) = sync_rects;
                                    paint_dock_stepper_well(
                                        window,
                                        well,
                                        minus,
                                        val_r,
                                        plus,
                                        sync_offset_ms != 0,
                                        &sync_label,
                                        accent_hex,
                                        light_panel,
                                        fb(WpHit::SyncMinus),
                                        fb(WpHit::SyncReset),
                                        fb(WpHit::SyncPlus),
                                        cont_a,
                                    );
                                }
                                WallpaperDockPage::Cover => {
                                    paint_dock_anchor_and_div(
                                        window,
                                        cx,
                                        anchor_btn,
                                        anchor_div_x,
                                        card.y,
                                        card.h,
                                        false,
                                        light_panel,
                                        fb(WpHit::Back),
                                        cont_a,
                                    );
                                    let (seg_well, div_x, motion_r) = cover_rects;
                                    paint_dock_segmented_3(
                                        window,
                                        seg_well,
                                        ["经典", "融合", "隐藏"],
                                        cover_vis_slot,
                                        cover_lens_rect,
                                        cover_swell,
                                        accent_hex,
                                        cont_a,
                                        |i| fb(WpHit::CoverSeg(i)),
                                    );
                                    chrome::fill_round(
                                        window,
                                        div_x,
                                        card.y + (card.h - 14.0) * 0.5,
                                        0.85,
                                        14.0,
                                        0.4,
                                        chrome::text(0.14 * cont_a),
                                    );
                                    paint_dock_pill_toggle(
                                        window,
                                        motion_r,
                                        "动态",
                                        motion_on,
                                        accent_hex,
                                        light_panel,
                                        fb(WpHit::CoverMotion),
                                        cont_a,
                                    );
                                }
                                WallpaperDockPage::Lyrics => {
                                    if let Some(ref dl) = lyrics_layout {
                                        let props = MoreDockPaintProps {
                                            layout: dl,
                                            expand: 1.0,
                                            content_alpha: cont_a,
                                            accent_hex,
                                            light_panel,
                                            sync_offset_ms,
                                            sync_label: &sync_label,
                                            sync_enabled: true,
                                            candidates: &snap.candidates,
                                            media_pinned: false,
                                            manual_search_open: picker_open,
                                            refresh_angle,
                                        };
                                        paint_more_dock(window, cx, &props, |target| match target {
                                            MoreDockTarget::Close => fb(WpHit::Close),
                                            MoreDockTarget::Back => fb(WpHit::Back),
                                            MoreDockTarget::Candidate(i) => fb(WpHit::Candidate(i)),
                                            MoreDockTarget::ScrollPrev => fb(WpHit::ScrollPrev),
                                            MoreDockTarget::ScrollNext => fb(WpHit::ScrollNext),
                                            MoreDockTarget::PickFolder => fb(WpHit::PickFolder),
                                            MoreDockTarget::AiTranslate => fb(WpHit::AiTranslate),
                                            MoreDockTarget::Search => fb(WpHit::Search),
                                            MoreDockTarget::Import => fb(WpHit::Import),
                                            MoreDockTarget::Refresh => fb(WpHit::Refresh),
                                            _ => Feedback::default(),
                                        });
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
