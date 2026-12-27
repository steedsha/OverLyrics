use super::*;
use crate::player::ui_v2::more_menu::{
    MoreDockLayout, MoreDockPaintProps, MoreDockTarget, compute_standalone_lyrics_layout,
    entry_brand_visual, format_sync_short, paint_dock_anchor_and_div, paint_dock_pill_toggle,
    paint_dock_root_tile, paint_dock_segmented_3, paint_dock_stepper_well, paint_more_dock,
    standalone_lyrics_card_width,
};
use crate::player::ui_v2::DockAnchorAlign;

pub(in crate::player::desktop_lyrics) const DESKTOP_MORE_ROOT_W: f32 = 368.0;
pub(in crate::player::desktop_lyrics) const DESKTOP_MORE_ROOT_H: f32 = 54.0;
const ORIENT_W: f32 = 264.0;
const SYNC_W: f32 = 204.0;
const STYLE_W: f32 = 476.0;
const COMPACT_H: f32 = 46.0;
const LYRICS_H: f32 = 62.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::player::desktop_lyrics) enum PaletteDrag {
    Sv,
    Hue,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
enum DesktopDockPage {
    #[default]
    Root,
    Orient,
    Sync,
    Style,
    Lyrics,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum DockHit {
    Close,
    Back,
    RootOrient,
    RootSync,
    RootStyle,
    RootLyrics,
    RootCloseDesktop,
    OrientSeg(usize),
    SyncMinus,
    SyncReset,
    SyncPlus,
    FontMinus,
    FontPlus,
    LinesSeg(usize),
    AutoScroll,
    ColorPill,
    Candidate(usize),
    ScrollPrev,
    ScrollNext,
    PickFolder,
    AiTranslate,
    Search,
    Import,
    Refresh,
}

/// Concentric Liquid Glass capsule dock for Desktop Lyrics, unified 1:1 with Main Window `MoreDock`:
/// - `Root`: `[ × | 方向 | 同步 | 样式 | 词源 | 退出 ]`
/// - `Orient`: `[ < | [ 横排 | 竖排 | 任务栏 ] ]` (`SegmentedLens`)
/// - `Sync`: `[ < | [ −  0ms  + ] ]`
/// - `Style`: `[ < | [ − 42px + ] | [ 1行 | 2行 | 3行 ] | 长句滚动 | ● 颜色 ]`
/// - `Lyrics`: `[ < | QQ | 酷狗 | Apple | 网易云 | LRCLIB | (✦智译) | 🔍 + ↻ ]`
pub(in crate::player::desktop_lyrics) struct DesktopMorePopover {
    bridge: Arc<SharedDesktopBridge>,
    host: crate::player::ui_v2::SidecarPopoverHost,
    page: DesktopDockPage,
    orient_lens: chrome::SegmentedLens,
    lines_lens: chrome::SegmentedLens,
    orient_track: Box4,
    lines_track: Box4,
    lyrics_scroll_x: Spring,
    lyrics_max_scroll_x: f32,
    lyrics_strip_rect: Option<Box4>,
    lyrics_strip_drag: Option<(f32, f32, bool)>,
    refresh_angle: f32,
    refresh_spinning: bool,
    feedback: HashMap<DockHit, Feedback>,
    elastics: HashMap<DockHit, Elastic>,
    press_gesture: PressGesture,
    pressed_hit: Option<DockHit>,
    pressed_candidate: Option<(String, String, usize)>,
    sync_repeat: oly_ui::interaction::StepperRepeat,
    font_repeat: oly_ui::interaction::StepperRepeat,
    keep_open_for_dialog: bool,
    card_rect: Box4,
    cursor: Option<(f32, f32)>,
    hits: Vec<(DockHit, Box4)>,
}

impl DesktopMorePopover {
    pub(in crate::player::desktop_lyrics) fn new(
        bridge: Arc<SharedDesktopBridge>,
        cx: &mut Context<Self>,
    ) -> Self {
        let snap = bridge.read_snapshot();
        let host = crate::player::ui_v2::SidecarPopoverHost::new(
            snap.display.desktop_refraction,
            cx.focus_handle(),
        );
        let mut lyrics_scroll_x = Spring::new(0.0);
        lyrics_scroll_x.update_params(SpringParams::new(240.0, 26.0));
        let mut font_repeat = oly_ui::interaction::StepperRepeat::default();
        font_repeat.shift_multiplier = 3;
        Self {
            bridge,
            host,
            page: DesktopDockPage::Root,
            orient_lens: chrome::SegmentedLens::default(),
            lines_lens: chrome::SegmentedLens::default(),
            orient_track: Box4::default(),
            lines_track: Box4::default(),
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
            font_repeat,
            keep_open_for_dialog: false,
            card_rect: Box4::new(0.0, 0.0, DESKTOP_MORE_ROOT_W, DESKTOP_MORE_ROOT_H),
            cursor: None,
            hits: Vec::new(),
        }
    }

    fn desired_card_size(&self, snap: &DesktopSnapshot) -> (f32, f32) {
        match self.page {
            DesktopDockPage::Root => (DESKTOP_MORE_ROOT_W, DESKTOP_MORE_ROOT_H),
            DesktopDockPage::Orient => (ORIENT_W, COMPACT_H),
            DesktopDockPage::Sync => (SYNC_W, COMPACT_H),
            DesktopDockPage::Style => (STYLE_W, COMPACT_H),
            DesktopDockPage::Lyrics => {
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
        self.font_repeat.cancel();
        self.orient_lens.end_drag();
        self.lines_lens.end_drag();
        self.press_gesture.cancel();
    }

    fn set_page(&mut self, next: DesktopDockPage, window: &mut Window, cx: &mut Context<Self>) {
        if self.page == next {
            return;
        }
        if self.page == DesktopDockPage::Style {
            self.bridge.dispatch_popover(PopoverAction::CloseColorPopover, window, cx);
        }
        if self.page == DesktopDockPage::Lyrics {
            self.bridge.dispatch_popover(PopoverAction::CloseLyricsPicker, window, cx);
        }
        self.page = next;
        self.lyrics_scroll_x.set_position(0.0);
        self.lyrics_scroll_x.set_target_position(0.0);
        self.orient_lens.reset();
        self.lines_lens.reset();
        self.clear_press();
        let snap = self.bridge.read_snapshot();
        let (cw, ch) = self.desired_card_size(&snap);
        self.host.resize_anchored(window, cx, cw, ch, DockAnchorAlign::Center);
    }

    fn commit_segmented_release(
        &mut self,
        x: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match self.pressed_hit {
            Some(DockHit::OrientSeg(initial)) => {
                self.pressed_hit = None;
                let slot = if self.orient_track.w > 1.0 {
                    self.orient_lens
                        .slot_at_release(self.orient_track.x, self.orient_track.w, 3, x)
                } else {
                    initial
                };
                self.orient_lens.end_drag();
                self.press_gesture.cancel();
                let orient = match slot {
                    0 => DesktopOrientation::Horizontal,
                    1 => DesktopOrientation::Vertical,
                    _ => DesktopOrientation::Taskbar,
                };
                if self.bridge.read_cfg().orientation != orient {
                    self.bridge
                        .dispatch_popover(PopoverAction::SetOrientation(orient), window, cx);
                }
                true
            }
            Some(DockHit::LinesSeg(initial)) => {
                self.pressed_hit = None;
                let slot = if self.lines_track.w > 1.0 {
                    self.lines_lens
                        .slot_at_release(self.lines_track.x, self.lines_track.w, 3, x)
                } else {
                    initial
                };
                self.lines_lens.end_drag();
                self.press_gesture.cancel();
                self.bridge.dispatch_popover(
                    PopoverAction::SetDisplayLines((slot + 1) as u8),
                    window,
                    cx,
                );
                true
            }
            _ => false,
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

impl Render for DesktopMorePopover {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if window.is_window_active() {
            self.keep_open_for_dialog = false;
        }
        let color_open = self.bridge.color_popover_open.load(Ordering::SeqCst);
        let picker_open = self.bridge.picker_popover_open.load(Ordering::SeqCst);
        let child_open = color_open || picker_open;
        let dragging_interactive = self.pressed_hit.is_some()
            || self.lyrics_strip_drag.is_some()
            || self.orient_lens.is_dragging()
            || self.lines_lens.is_dragging();
        let (just_configured, should_close) = self
            .host
            .step_window(window, cx, self.keep_open_for_dialog || child_open || dragging_interactive);
        if just_configured {
            self.page = DesktopDockPage::Root;
            self.cursor = None;
            self.clear_press();
            self.orient_lens.reset();
            self.lines_lens.reset();
            self.host.resize_anchored(
                window,
                cx,
                DESKTOP_MORE_ROOT_W,
                DESKTOP_MORE_ROOT_H,
                DockAnchorAlign::Center,
            );
        }
        if self.host.check_cascade_blur(window, child_open && !self.keep_open_for_dialog) {
            self.bridge.dispatch_popover(PopoverAction::DismissCascadeIfInactive, window, cx);
        }
        if should_close {
            self.bridge.mark_more_closed();
            self.bridge.push_popover(PopoverAction::CloseColorPopover);
            self.bridge.dispatch_popover(PopoverAction::CloseLyricsPicker, window, cx);
            self.host.hide_window(window);
            return div().into_any_element();
        }
        if !win32_window::is_left_mouse_down() {
            if self.pressed_hit.is_some() || self.lyrics_strip_drag.is_some() {
                let release_x = win32_window::cursor_in_window_logical(window)
                    .or(self.cursor)
                    .map(|(lx, _)| lx)
                    .unwrap_or(0.0);
                if !self.commit_segmented_release(release_x, window, cx) {
                    self.clear_press();
                }
            }
        } else if self.pressed_hit.is_some() || self.lyrics_strip_drag.is_some() {
            if let Some((lx, ly)) = win32_window::cursor_in_window_logical(window) {
                self.cursor = Some((lx, ly));
                self.press_gesture.update(lx, ly);
                if matches!(self.pressed_hit, Some(DockHit::OrientSeg(_))) && self.orient_track.w > 1.0 {
                    self.orient_lens
                        .update_drag(lx, self.orient_track.x, self.orient_track.w, 3, 1.5);
                    let slot = self
                        .orient_lens
                        .slot_at(self.orient_track.x, self.orient_track.w, 3, lx);
                    self.pressed_hit = Some(DockHit::OrientSeg(slot));
                } else if matches!(self.pressed_hit, Some(DockHit::LinesSeg(_))) && self.lines_track.w > 1.0 {
                    self.lines_lens
                        .update_drag(lx, self.lines_track.x, self.lines_track.w, 3, 1.5);
                    let slot = self
                        .lines_lens
                        .slot_at(self.lines_track.x, self.lines_track.w, 3, lx);
                    self.pressed_hit = Some(DockHit::LinesSeg(slot));
                }
            }
        }

        let (now, dt) = self.host.step_motion(80.0);
        let sync_step = crate::player::ui_v2::step_held_repeat(
            &mut self.sync_repeat,
            matches!(self.pressed_hit, Some(DockHit::SyncMinus | DockHit::SyncPlus)),
            now,
        );
        if sync_step != 0 {
            self.bridge.push(DesktopCommand::SyncNudge(sync_step as i64 * 200));
        }
        let font_step = crate::player::ui_v2::step_held_repeat(
            &mut self.font_repeat,
            matches!(self.pressed_hit, Some(DockHit::FontMinus | DockHit::FontPlus)),
            now,
        );
        if font_step != 0 {
            self.bridge.push_popover(PopoverAction::FontDelta(font_step as f32 * 4.0));
        }

        let cfg = self.bridge.read_cfg();
        let snap = self.bridge.read_snapshot();
        if self.page == DesktopDockPage::Lyrics && self.pressed_hit.is_none() && self.lyrics_strip_drag.is_none() {
            let (cw, ch) = self.desired_card_size(&snap);
            self.host.resize_anchored(window, cx, cw, ch, DockAnchorAlign::Center);
        }

        let vp = window.viewport_size();
        let win_w = f32::from(vp.width).max(1.0);
        let win_h = f32::from(vp.height).max(1.0);
        let (pad_x, pad_top, pad_bot) = self.host.card_padding(POPOVER_ELASTIC_PAD);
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
        if self.page != DesktopDockPage::Lyrics && !snap.refresh_searching {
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

        let mut hits: Vec<(DockHit, Box4)> = Vec::new();
        let mut lyrics_layout: Option<MoreDockLayout> = None;
        let mut orient_lens_rect = Box4::default();
        let mut orient_swell = 0.0_f32;
        let mut lines_lens_rect = Box4::default();
        let mut lines_swell = 0.0_f32;
        let mut sync_rects = (Box4::default(), Box4::default(), Box4::default(), Box4::default());
        let mut style_rects = (
            Box4::default(), // font well
            Box4::default(), // font minus
            Box4::default(), // font val
            Box4::default(), // font plus
            0.0_f32,         // div1
            Box4::default(), // lines well
            0.0_f32,         // div2
            Box4::default(), // scroll toggle
            Box4::default(), // color pill
        );
        let mut root_tiles: Vec<(DockHit, Box4)> = Vec::new();
        self.lyrics_strip_rect = None;
        self.lyrics_max_scroll_x = 0.0;

        let orient_active = match cfg.orientation {
            DesktopOrientation::Horizontal => 0usize,
            DesktopOrientation::Vertical => 1usize,
            DesktopOrientation::Taskbar => 2usize,
        };
        let lines_active = (cfg.display_lines.clamp(1, 3) - 1) as usize;

        match self.page {
            DesktopDockPage::Root => {
                hits.push((DockHit::Close, anchor_btn));
                let items = [
                    DockHit::RootOrient,
                    DockHit::RootSync,
                    DockHit::RootStyle,
                    DockHit::RootLyrics,
                    DockHit::RootCloseDesktop,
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
            DesktopDockPage::Orient => {
                hits.push((DockHit::Back, anchor_btn));
                let well_h = (card.h - 10.0).max(28.0);
                let well = Box4::new(
                    content_left,
                    card.y + (card.h - well_h) * 0.5,
                    (content_right - content_left).max(120.0),
                    well_h,
                );
                self.orient_track = well;
                let cw = well.w / 3.0;
                for i in 0..3 {
                    let sx = well.x + i as f32 * cw;
                    let sw = if i == 2 { well.right() - sx } else { cw };
                    hits.push((DockHit::OrientSeg(i), Box4::new(sx, well.y, sw, well.h)));
                }
                let pad = 1.5_f32;
                let slot_w = (cw - 2.0 * pad).max(16.0);
                let slot_x = pad + orient_active as f32 * cw;
                let held = matches!(self.pressed_hit, Some(DockHit::OrientSeg(_)));
                self.orient_lens.step(slot_x, slot_w, held, dt);
                let raw = self.orient_lens.rect(
                    well.x,
                    well.y + pad,
                    (well.h - 2.0 * pad).max(12.0),
                    Feedback::default(),
                );
                orient_lens_rect = chrome::SegmentedLens::clamp_horizontal_lens(
                    raw,
                    well,
                    slot_w,
                    anchor_div_x + 1.0,
                    card.right() + 4.0,
                    card.h + 2.0,
                );
                orient_swell = self.orient_lens.swell();
            }
            DesktopDockPage::Sync => {
                hits.push((DockHit::Back, anchor_btn));
                let well_h = (card.h - 10.0).max(28.0);
                let well_y = card.y + (card.h - well_h) * 0.5;
                let well = Box4::new(content_left, well_y, (content_right - content_left).max(116.0), well_h);
                let bsz = (well_h - 4.0).max(24.0);
                let by = well_y + (well_h - bsz) * 0.5;
                let minus = Box4::new(well.x + 2.0, by, bsz, bsz);
                let plus = Box4::new(well.right() - bsz - 2.0, by, bsz, bsz);
                let val_r = Box4::new(minus.right(), well_y, (plus.x - minus.right()).max(36.0), well_h);
                sync_rects = (well, minus, val_r, plus);
                hits.push((DockHit::SyncMinus, minus));
                hits.push((DockHit::SyncPlus, plus));
                if snap.sync_offset_ms != 0 {
                    hits.push((DockHit::SyncReset, val_r));
                }
            }
            DesktopDockPage::Style => {
                hits.push((DockHit::Back, anchor_btn));
                let well_h = (card.h - 12.0).max(28.0);
                let wy = card.y + (card.h - well_h) * 0.5;
                let bsz = (well_h - 4.0).max(24.0);
                let by = wy + (well_h - bsz) * 0.5;
                let font_well = Box4::new(content_left, wy, 108.0, well_h);
                let f_minus = Box4::new(font_well.x + 2.0, by, bsz, bsz);
                let f_plus = Box4::new(font_well.right() - bsz - 2.0, by, bsz, bsz);
                let f_val = Box4::new(f_minus.right(), wy, (f_plus.x - f_minus.right()).max(30.0), well_h);
                let div1 = font_well.right() + 6.0;
                let lines_well = Box4::new(div1 + 6.0, wy, 114.0, well_h);
                self.lines_track = lines_well;
                let div2 = lines_well.right() + 6.0;
                let scroll_r = Box4::new(div2 + 6.0, wy, 68.0, well_h);
                let color_x = scroll_r.right() + 6.0;
                let color_r = Box4::new(color_x, wy, (content_right - color_x).max(62.0), well_h);
                style_rects = (font_well, f_minus, f_val, f_plus, div1, lines_well, div2, scroll_r, color_r);

                hits.push((DockHit::FontMinus, f_minus));
                hits.push((DockHit::FontPlus, f_plus));
                let cw = lines_well.w / 3.0;
                for i in 0..3 {
                    let sx = lines_well.x + i as f32 * cw;
                    let sw = if i == 2 { lines_well.right() - sx } else { cw };
                    hits.push((DockHit::LinesSeg(i), Box4::new(sx, lines_well.y, sw, lines_well.h)));
                }
                hits.push((DockHit::AutoScroll, scroll_r));
                hits.push((DockHit::ColorPill, color_r));

                let pad = 1.5_f32;
                let slot_w = (cw - 2.0 * pad).max(16.0);
                let slot_x = pad + lines_active as f32 * cw;
                let held = matches!(self.pressed_hit, Some(DockHit::LinesSeg(_)));
                self.lines_lens.step(slot_x, slot_w, held, dt);
                let raw = self.lines_lens.rect(
                    lines_well.x,
                    lines_well.y + pad,
                    (lines_well.h - 2.0 * pad).max(12.0),
                    Feedback::default(),
                );
                lines_lens_rect = chrome::SegmentedLens::clamp_horizontal_lens(
                    raw,
                    lines_well,
                    slot_w,
                    div1 + 1.0,
                    div2 - 1.0,
                    card.h + 2.0,
                );
                lines_swell = self.lines_lens.swell();
            }
            DesktopDockPage::Lyrics => {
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
                hits.push((DockHit::Back, layout.close_or_back));
                let clip = layout.strip_clip;
                for (i, &r) in layout.strip_items.iter().enumerate() {
                    let x0 = r.x.max(clip.x);
                    let x1 = r.right().min(clip.right());
                    if x1 - x0 >= 8.0 {
                        hits.push((DockHit::Candidate(i), Box4::new(x0, r.y, x1 - x0, r.h)));
                    }
                }
                if layout.can_scroll_prev {
                    if let Some(pb) = layout.scroll_prev_btn {
                        hits.push((DockHit::ScrollPrev, pb));
                    }
                }
                if layout.can_scroll_next {
                    if let Some(nb) = layout.scroll_next_btn {
                        hits.push((DockHit::ScrollNext, nb));
                    }
                }
                if let Some(fb) = layout.empty_folder_btn {
                    hits.push((DockHit::PickFolder, fb));
                }
                if let Some(ab) = layout.ai_btn {
                    hits.push((DockHit::AiTranslate, ab));
                }
                if let Some(sb) = layout.search_btn {
                    hits.push((DockHit::Search, sb));
                }
                if let Some(ib) = layout.import_btn {
                    hits.push((DockHit::Import, ib));
                }
                if let Some(rb) = layout.refresh_btn {
                    hits.push((DockHit::Refresh, rb));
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
        let sync_label = crate::player::model::offset_label(sync_offset_ms);
        let font_label = format!("{}px", cfg.font_size.round() as i32);
        let orient_sub = match cfg.orientation {
            DesktopOrientation::Horizontal => "横排",
            DesktopOrientation::Vertical => "竖排",
            DesktopOrientation::Taskbar => "任务栏",
        };
        let style_sub = format!("{}px·{}行", cfg.font_size.round() as i32, cfg.display_lines.clamp(1, 3));
        let lyrics_sub = snap
            .candidates
            .iter()
            .find(|c| c.selected)
            .map(|e| entry_brand_visual(e, accent_hex).3)
            .unwrap_or_default();
        let color_rgb = cfg.text_color;
        let color_name = color_preset_label(color_rgb);
        let auto_scroll = cfg.auto_scroll;
        let orient_vis_slot = if let Some(DockHit::OrientSeg(k)) = self.pressed_hit {
            k
        } else {
            orient_active
        };
        let lines_vis_slot = if let Some(DockHit::LinesSeg(k)) = self.pressed_hit {
            k
        } else {
            lines_active
        };
        let refresh_angle = self.refresh_angle;
        let dda_enabled = self.host.dda_window && snap.display.desktop_refraction;
        let animating = just_configured
            || self.host.motion.pending()
            || fb_pending
            || el_pending
            || self.orient_lens.pending()
            || self.lines_lens.pending()
            || !self.lyrics_scroll_x.arrived()
            || self.refresh_spinning
            || self.refresh_angle > 0.0
            || self.pressed_hit.is_some()
            || self.sync_repeat.is_active()
            || self.font_repeat.is_active();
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
                    if this.page != DesktopDockPage::Root {
                        this.set_page(DesktopDockPage::Root, window, cx);
                    } else {
                        this.bridge.clear_more_closed();
                        this.bridge.push_popover(PopoverAction::CloseColorPopover);
                        this.bridge.dispatch_popover(PopoverAction::CloseLyricsPicker, window, cx);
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
                    DesktopDockPage::Sync if dy.abs() >= 0.01 => {
                        let mult = if win32_window::is_shift_down() { 10 } else { 1 };
                        let dir = if dy > 0.0 { 1 } else { -1 };
                        this.bridge.push(DesktopCommand::SyncNudge(dir * mult * 200));
                        cx.notify();
                    }
                    DesktopDockPage::Style if dy.abs() >= 0.01 => {
                        let dir = if dy > 0.0 { 1.0 } else { -1.0 };
                        this.bridge.push_popover(PopoverAction::FontDelta(dir * 2.0));
                        cx.notify();
                    }
                    DesktopDockPage::Lyrics if this.lyrics_max_scroll_x > 0.5 => {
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
                    if matches!(this.pressed_hit, Some(DockHit::OrientSeg(_))) && this.orient_track.w > 1.0 {
                        this.orient_lens
                            .update_drag(x, this.orient_track.x, this.orient_track.w, 3, 1.5);
                        let slot = this.orient_lens.slot_at(this.orient_track.x, this.orient_track.w, 3, x);
                        this.pressed_hit = Some(DockHit::OrientSeg(slot));
                    } else if matches!(this.pressed_hit, Some(DockHit::LinesSeg(_))) && this.lines_track.w > 1.0 {
                        this.lines_lens
                            .update_drag(x, this.lines_track.x, this.lines_track.w, 3, 1.5);
                        let slot = this.lines_lens.slot_at(this.lines_track.x, this.lines_track.w, 3, x);
                        this.pressed_hit = Some(DockHit::LinesSeg(slot));
                    }
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    if this.page != DesktopDockPage::Lyrics {
                        return;
                    }
                    let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
                    if let Some(DockHit::Candidate(i)) =
                        this.hits.iter().find(|(_, r)| r.contains(x, y)).map(|(h, _)| *h)
                    {
                        let snap = this.bridge.read_snapshot();
                        if let Some(entry) = snap
                            .candidates
                            .get(i)
                            .filter(|e| e.source == "custom" && e.path.as_os_str().is_empty())
                        {
                            this.bridge.push(DesktopCommand::DeleteCustomLyric(entry.id.clone()));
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
                    if let Some(DockHit::Candidate(i)) = hit {
                        let snap = this.bridge.read_snapshot();
                        this.pressed_candidate = snap
                            .candidates
                            .get(i)
                            .map(|r| (r.source.clone(), r.id.clone(), r.candidate_index));
                    } else {
                        this.pressed_candidate = None;
                    }
                    if this.page == DesktopDockPage::Lyrics
                        && this.lyrics_max_scroll_x > 0.5
                        && !matches!(hit, Some(DockHit::ScrollPrev | DockHit::ScrollNext))
                        && this.lyrics_strip_rect.is_some_and(|r| r.contains(x, y))
                    {
                        this.lyrics_strip_drag =
                            Some((x, this.lyrics_scroll_x.position() as f32, false));
                    }
                    match hit {
                        Some(DockHit::OrientSeg(_)) if this.orient_track.w > 1.0 => {
                            this.orient_lens
                                .update_drag(x, this.orient_track.x, this.orient_track.w, 3, 1.5);
                        }
                        Some(DockHit::LinesSeg(_)) if this.lines_track.w > 1.0 => {
                            this.lines_lens
                                .update_drag(x, this.lines_track.x, this.lines_track.w, 3, 1.5);
                        }
                        Some(DockHit::SyncMinus | DockHit::SyncPlus) => {
                            let dir = if hit == Some(DockHit::SyncPlus) { 1 } else { -1 };
                            this.sync_repeat.begin(dir, this.host.elapsed_ms(), win32_window::is_shift_down());
                        }
                        Some(DockHit::FontMinus | DockHit::FontPlus) => {
                            let dir = if hit == Some(DockHit::FontPlus) { 1 } else { -1 };
                            this.font_repeat.begin(dir, this.host.elapsed_ms(), win32_window::is_shift_down());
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
                    if this.commit_segmented_release(x, window, cx) {
                        cx.notify();
                        return;
                    }
                    let pressed = this.pressed_hit.take();
                    let pressed_cand = this.pressed_candidate.take();

                    let cur_hit = this.hits.iter().find(|(_, r)| r.contains(x, y)).map(|(h, _)| *h);
                    let same = pressed.is_some() && cur_hit == pressed;
                    let click = this.press_gesture.release(same);
                    match pressed {
                        Some(DockHit::SyncMinus | DockHit::SyncPlus) => {
                            let dir = if pressed == Some(DockHit::SyncPlus) { 1 } else { -1 };
                            let step = this.sync_repeat.finish_click(dir, win32_window::is_shift_down());
                            if click && step != 0 {
                                this.bridge.push(DesktopCommand::SyncNudge(step as i64 * 200));
                            }
                            cx.notify();
                            return;
                        }
                        Some(DockHit::FontMinus | DockHit::FontPlus) => {
                            let dir = if pressed == Some(DockHit::FontPlus) { 1 } else { -1 };
                            let step = this.font_repeat.finish_click(dir, win32_window::is_shift_down());
                            if click && step != 0 {
                                this.bridge.dispatch_popover(
                                    PopoverAction::FontDelta(step as f32 * 4.0),
                                    window,
                                    cx,
                                );
                            }
                            cx.notify();
                            return;
                        }
                        _ => {
                            this.sync_repeat.cancel();
                            this.font_repeat.cancel();
                        }
                    }
                    if !click {
                        cx.notify();
                        return;
                    }
                    let card_screen = this.card_screen_rect(window);
                    match pressed {
                        Some(DockHit::Close) => {
                            this.bridge.clear_more_closed();
                            this.bridge.push_popover(PopoverAction::CloseColorPopover);
                            this.bridge.dispatch_popover(PopoverAction::CloseLyricsPicker, window, cx);
                            this.host.hide_window(window);
                        }
                        Some(DockHit::Back) => this.set_page(DesktopDockPage::Root, window, cx),
                        Some(DockHit::RootOrient) => this.set_page(DesktopDockPage::Orient, window, cx),
                        Some(DockHit::RootSync) => this.set_page(DesktopDockPage::Sync, window, cx),
                        Some(DockHit::RootStyle) => this.set_page(DesktopDockPage::Style, window, cx),
                        Some(DockHit::RootLyrics) => this.set_page(DesktopDockPage::Lyrics, window, cx),
                        Some(DockHit::RootCloseDesktop) => {
                            this.bridge.dispatch_popover(PopoverAction::CloseDesktop, window, cx);
                            this.host.hide_window(window);
                        }
                        Some(DockHit::SyncReset) => {
                            let cur = this.bridge.read_snapshot().sync_offset_ms;
                            if cur != 0 {
                                this.bridge.push(DesktopCommand::SyncNudge(-cur));
                            }
                        }
                        Some(DockHit::AutoScroll) => {
                            this.bridge.dispatch_popover(PopoverAction::ToggleAutoScroll, window, cx);
                        }
                        Some(DockHit::ColorPill) => {
                            this.bridge.dispatch_popover(
                                PopoverAction::OpenColorPopover(card_screen, card_screen.centre().1, true),
                                window,
                                cx,
                            );
                        }
                        Some(DockHit::Candidate(i)) => {
                            let snap = this.bridge.read_snapshot();
                            if let Some((source, id, candidate_index)) = pressed_cand.or_else(|| {
                                snap.candidates
                                    .get(i)
                                    .map(|r| (r.source.clone(), r.id.clone(), r.candidate_index))
                            }) {
                                this.bridge.push(DesktopCommand::PickCandidate {
                                    source,
                                    id,
                                    candidate_index,
                                    fallback_index: i,
                                });
                            }
                        }
                        Some(DockHit::ScrollPrev) => {
                            let next = (this.lyrics_scroll_x.target() as f32 - 172.0)
                                .clamp(0.0, this.lyrics_max_scroll_x);
                            this.lyrics_scroll_x.set_target_position(next as f64);
                        }
                        Some(DockHit::ScrollNext) => {
                            let next = (this.lyrics_scroll_x.target() as f32 + 172.0)
                                .clamp(0.0, this.lyrics_max_scroll_x);
                            this.lyrics_scroll_x.set_target_position(next as f64);
                        }
                        Some(DockHit::PickFolder) => {
                            this.keep_open_for_dialog = true;
                            this.bridge.push(DesktopCommand::PickLyricsFolder);
                        }
                        Some(DockHit::AiTranslate) => {
                            let snap = this.bridge.read_snapshot();
                            if let Some((idx, entry)) =
                                snap.candidates.iter().enumerate().find(|(_, e)| e.selected)
                            {
                                if !entry.has_translation && !entry.smart_translation_key.is_empty() {
                                    this.bridge.push(DesktopCommand::ToggleSmartTranslation {
                                        key: entry.smart_translation_key.clone(),
                                        fallback_index: idx,
                                    });
                                }
                            }
                        }
                        Some(DockHit::Search) => {
                            this.bridge.dispatch_popover(
                                PopoverAction::OpenLyricsPicker(card_screen),
                                window,
                                cx,
                            );
                        }
                        Some(DockHit::Import) => {
                            this.keep_open_for_dialog = true;
                            this.bridge.push(DesktopCommand::ImportLyrics);
                        }
                        Some(DockHit::Refresh) => {
                            this.refresh_spinning = true;
                            this.bridge.push(DesktopCommand::RefreshLyrics);
                        }
                        _ => {}
                    }
                    cx.notify();
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseUpEvent, window, cx| {
                    let x = f32::from(ev.position.x);
                    if !this.commit_segmented_release(x, window, cx) {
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
                            let fb = |h: DockHit| fb_map.get(&h).copied().unwrap_or_default();
                            crate::player::ui_v2::paint_sidecar_popover_backdrop(
                                window,
                                dda_frame,
                                card,
                                pill_r,
                                oly_ui::glass::GlassRole::Popover,
                                theme_mode.to_ui(),
                                surf_a,
                            );
                            match page {
                                DesktopDockPage::Root => {
                                    paint_dock_anchor_and_div(
                                        window,
                                        cx,
                                        anchor_btn,
                                        anchor_div_x,
                                        card.y,
                                        card.h,
                                        true,
                                        light_panel,
                                        fb(DockHit::Close),
                                        cont_a,
                                    );
                                    let sync_short = format_sync_short(sync_offset_ms);
                                    for &(h, r) in &root_tiles {
                                        let (icon, label, sub, active, danger): (
                                            Icon,
                                            &str,
                                            Option<&str>,
                                            bool,
                                            bool,
                                        ) = match h {
                                            DockHit::RootOrient => (
                                                Icon::DesktopLyrics,
                                                "方向",
                                                Some(orient_sub),
                                                false,
                                                false,
                                            ),
                                            DockHit::RootSync => (
                                                Icon::Sync,
                                                sync_short.as_str(),
                                                None,
                                                sync_offset_ms != 0,
                                                false,
                                            ),
                                            DockHit::RootStyle => (
                                                Icon::FontSize,
                                                "样式",
                                                Some(style_sub.as_str()),
                                                false,
                                                false,
                                            ),
                                            DockHit::RootLyrics => (
                                                Icon::Lyrics,
                                                "词源",
                                                (!lyrics_sub.is_empty()).then_some(lyrics_sub.as_str()),
                                                false,
                                                false,
                                            ),
                                            _ => (Icon::Close, "退出", None, false, true),
                                        };
                                        paint_dock_root_tile(
                                            window,
                                            cx,
                                            r,
                                            icon,
                                            label,
                                            sub,
                                            active,
                                            danger,
                                            light_panel,
                                            accent_hex,
                                            fb(h),
                                            cont_a,
                                        );
                                    }
                                }
                                DesktopDockPage::Orient => {
                                    paint_dock_anchor_and_div(
                                        window,
                                        cx,
                                        anchor_btn,
                                        anchor_div_x,
                                        card.y,
                                        card.h,
                                        false,
                                        light_panel,
                                        fb(DockHit::Back),
                                        cont_a,
                                    );
                                    let well_h = (card.h - 10.0).max(28.0);
                                    let well = Box4::new(
                                        content_left,
                                        card.y + (card.h - well_h) * 0.5,
                                        (content_right - content_left).max(120.0),
                                        well_h,
                                    );
                                    paint_dock_segmented_3(
                                        window,
                                        well,
                                        ["横排", "竖排", "任务栏"],
                                        orient_vis_slot,
                                        orient_lens_rect,
                                        orient_swell,
                                        accent_hex,
                                        cont_a,
                                        |i| fb(DockHit::OrientSeg(i)),
                                    );
                                }
                                DesktopDockPage::Sync => {
                                    paint_dock_anchor_and_div(
                                        window,
                                        cx,
                                        anchor_btn,
                                        anchor_div_x,
                                        card.y,
                                        card.h,
                                        false,
                                        light_panel,
                                        fb(DockHit::Back),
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
                                        fb(DockHit::SyncMinus),
                                        fb(DockHit::SyncReset),
                                        fb(DockHit::SyncPlus),
                                        cont_a,
                                    );
                                }
                                DesktopDockPage::Style => {
                                    paint_dock_anchor_and_div(
                                        window,
                                        cx,
                                        anchor_btn,
                                        anchor_div_x,
                                        card.y,
                                        card.h,
                                        false,
                                        light_panel,
                                        fb(DockHit::Back),
                                        cont_a,
                                    );
                                    let (
                                        font_well,
                                        f_minus,
                                        f_val,
                                        f_plus,
                                        div1,
                                        lines_well,
                                        div2,
                                        scroll_r,
                                        color_r,
                                    ) = style_rects;
                                    paint_dock_stepper_well(
                                        window,
                                        font_well,
                                        f_minus,
                                        f_val,
                                        f_plus,
                                        false,
                                        &font_label,
                                        accent_hex,
                                        light_panel,
                                        fb(DockHit::FontMinus),
                                        Feedback::default(),
                                        fb(DockHit::FontPlus),
                                        cont_a,
                                    );
                                    for dx in [div1, div2] {
                                        chrome::fill_round(
                                            window,
                                            dx,
                                            card.y + (card.h - 16.0) * 0.5,
                                            0.85,
                                            16.0,
                                            0.4,
                                            chrome::text(0.10 * cont_a),
                                        );
                                    }
                                    paint_dock_segmented_3(
                                        window,
                                        lines_well,
                                        ["1行", "2行", "3行"],
                                        lines_vis_slot,
                                        lines_lens_rect,
                                        lines_swell,
                                        accent_hex,
                                        cont_a,
                                        |i| fb(DockHit::LinesSeg(i)),
                                    );
                                    paint_dock_pill_toggle(
                                        window,
                                        scroll_r,
                                        "长句滚动",
                                        auto_scroll,
                                        accent_hex,
                                        light_panel,
                                        fb(DockHit::AutoScroll),
                                        cont_a,
                                    );
                                    let cf = fb(DockHit::ColorPill);
                                    crate::player::ui_v2::more_menu::paint_liquid_bubble_shell(
                                        window,
                                        color_r,
                                        cf,
                                        color_open,
                                        false,
                                        light_panel,
                                        accent_hex,
                                        cont_a,
                                    );
                                    let cdx = cf.pull[0] * 0.35;
                                    let cdy = cf.pull[1] * 0.35;
                                    let dot_d = 14.0_f32;
                                    let dot_x = color_r.x + 8.0 + cdx;
                                    let dot_y = color_r.y + (color_r.h - dot_d) * 0.5 + cdy;
                                    chrome::fill_round(
                                        window,
                                        dot_x,
                                        dot_y,
                                        dot_d,
                                        dot_d,
                                        dot_d * 0.5,
                                        Hsla::from(gpui::rgb(color_rgb)).opacity(0.98 * cont_a),
                                    );
                                    chrome::stroke_round(
                                        window,
                                        dot_x,
                                        dot_y,
                                        dot_d,
                                        dot_d,
                                        dot_d * 0.5,
                                        0.85,
                                        chrome::text(0.28 * cont_a),
                                    );
                                    let tx = dot_x + dot_d + 6.0;
                                    chrome::paint_text_fitted_vcentred(
                                        window,
                                        &color_name,
                                        tx,
                                        color_r.centre().1 + cdy,
                                        (color_r.right() - (color_r.x + 8.0 + dot_d + 6.0) - 6.0).max(20.0),
                                        11.0,
                                        520.0,
                                        chrome::text((0.84 + 0.14 * cf.hover) * cont_a),
                                    );
                                }
                                DesktopDockPage::Lyrics => {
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
                                            MoreDockTarget::Close => fb(DockHit::Close),
                                            MoreDockTarget::Back => fb(DockHit::Back),
                                            MoreDockTarget::Candidate(i) => fb(DockHit::Candidate(i)),
                                            MoreDockTarget::ScrollPrev => fb(DockHit::ScrollPrev),
                                            MoreDockTarget::ScrollNext => fb(DockHit::ScrollNext),
                                            MoreDockTarget::PickFolder => fb(DockHit::PickFolder),
                                            MoreDockTarget::AiTranslate => fb(DockHit::AiTranslate),
                                            MoreDockTarget::Search => fb(DockHit::Search),
                                            MoreDockTarget::Import => fb(DockHit::Import),
                                            MoreDockTarget::Refresh => fb(DockHit::Refresh),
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
