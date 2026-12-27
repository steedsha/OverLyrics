use super::*;
use crate::player::ui_v2::more_menu::{
    COMPACT_SEARCH_BAR_H, COMPACT_SEARCH_ROW_H, CompactSearchLayout, paint_compact_search_panel,
};
use crate::player::ui_v2::{DockAnchorAlign, stacked_capsule_origin};

mod input;

pub(super) const PICKER_PAD: f32 = 0.0;
const SEARCH_CARD_W: f32 = 368.0;

/// Host callback target shared by Desktop Lyrics and Wallpaper Mode so the standalone
/// compact search capsule cleanly notifies its parent cascade on blur and close.
#[derive(Clone)]
pub(crate) enum PickerHostTarget {
    Desktop,
    Wallpaper(WeakEntity<crate::player::wallpaper::control_bar::WallpaperControlBar>),
}

impl PickerHostTarget {
    fn owner(&self) -> PickerOwner {
        match self {
            Self::Desktop => PickerOwner::Desktop,
            Self::Wallpaper(_) => PickerOwner::Wallpaper,
        }
    }

    fn anchor_align(&self) -> DockAnchorAlign {
        match self {
            Self::Desktop => DockAnchorAlign::Center,
            Self::Wallpaper(_) => DockAnchorAlign::Left,
        }
    }

    fn dispatch_dismiss_cascade(
        &self,
        bridge: &Arc<SharedDesktopBridge>,
        window: &mut Window,
        cx: &mut App,
    ) {
        match self {
            Self::Desktop => {
                bridge.dispatch_popover(PopoverAction::DismissCascadeIfInactive, window, cx);
            }
            Self::Wallpaper(bar) => {
                let bar = bar.clone();
                cx.defer(move |cx| {
                    let _ = bar.update(cx, |b, cx| b.dismiss_cascade_if_inactive(cx));
                });
            }
        }
    }

    fn dispatch_close(
        &self,
        bridge: &Arc<SharedDesktopBridge>,
        window: &mut Window,
        cx: &mut App,
    ) {
        match self {
            Self::Desktop => {
                bridge.dispatch_popover(PopoverAction::CloseLyricsPicker, window, cx);
            }
            Self::Wallpaper(bar) => {
                let bar = bar.clone();
                cx.defer(move |cx| {
                    let _ = bar.update(cx, |b, cx| b.request_close_picker(cx));
                });
            }
        }
    }
}

fn compact_search_height(cand_count: usize, searching: bool, submitted: bool) -> f32 {
    if cand_count > 0 {
        COMPACT_SEARCH_BAR_H + 12.0 + cand_count.clamp(1, 4) as f32 * COMPACT_SEARCH_ROW_H
    } else if searching || submitted {
        COMPACT_SEARCH_BAR_H + 36.0
    } else {
        COMPACT_SEARCH_BAR_H
    }
}

fn layout_in_card(
    card: Box4,
    cand_count: usize,
    searching: bool,
    submitted: bool,
) -> CompactSearchLayout {
    let has_body = cand_count > 0 || searching || submitted;
    let radius = if !has_body { card.h * 0.5 } else { 20.0 };
    let submit_w = 54.0_f32;
    let submit_rect = Box4::new(card.right() - submit_w - 7.0, card.y + 7.0, submit_w, 32.0);
    let input_x = card.x + 7.0;
    let input_rect = Box4::new(
        input_x,
        card.y + 7.0,
        (submit_rect.x - input_x - 6.0).max(80.0),
        32.0,
    );
    let list_rect = if has_body && card.h > COMPACT_SEARCH_BAR_H + 8.0 {
        Some(Box4::new(
            card.x,
            card.y + COMPACT_SEARCH_BAR_H,
            card.w,
            (card.h - COMPACT_SEARCH_BAR_H).max(0.0),
        ))
    } else {
        None
    };
    let capacity = list_rect
        .map(|lr| (((lr.h - 12.0) / COMPACT_SEARCH_ROW_H).floor() as usize).clamp(1, 4))
        .unwrap_or(1);
    CompactSearchLayout {
        rect: card,
        radius,
        input_rect,
        submit_rect,
        list_rect,
        capacity,
    }
}

/// Opens or repositions the shared 46px Liquid Glass Compact Search capsule above/below
/// a parent `MoreDock` capsule (shared by Desktop Lyrics and Wallpaper Mode).
#[allow(clippy::too_many_arguments)]
pub(crate) fn open_or_resize_lyrics_picker(
    slot: &mut crate::player::ui_v2::ReusablePopover,
    title: &'static str,
    bridge: &Arc<SharedDesktopBridge>,
    target: PickerHostTarget,
    more_card_screen: Box4,
    _focus: bool,
    window: &Window,
    cx: &mut App,
) -> bool {
    let snap = bridge.read_snapshot();
    bridge.with_manual_search_mut(|ms| {
        if !ms.open || ms.owner != Some(target.owner()) {
            ms.open = true;
            ms.owner = Some(target.owner());
            ms.field = oly_ui::text_input::TextFieldState::new(snap.manual_search_prefill.clone());
            ms.prefill_untouched = !ms.field.is_empty();
            if ms.prefill_untouched {
                ms.field.select_all();
            }
            ms.focused = true;
            ms.track_key = snap.track_key.clone();
        }
    });
    let card_h = compact_search_height(
        snap.manual_search_entries.len(),
        snap.manual_search_searching,
        snap.manual_search_submitted,
    );
    let pos = stacked_capsule_origin(
        more_card_screen,
        SEARCH_CARD_W,
        card_h,
        target.anchor_align(),
        true,
        window,
        cx,
    );
    let dda = snap.display.desktop_refraction;
    let bridge_for_view = bridge.clone();
    slot.show_or_spawn(
        title,
        pos,
        (SEARCH_CARD_W, card_h),
        dda,
        true,
        window,
        cx,
        move |_, cx| DesktopLyricsPickerPopover::new(bridge_for_view, target, cx),
    );
    slot.is_visible(cx)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum SearchHit {
    Input,
    Submit,
    Candidate(usize),
}

/// Shared 46px Liquid Glass Compact Search capsule for Desktop Lyrics and Wallpaper Mode.
/// Reuses `paint_compact_search_panel` verbatim from the Main Window.
pub(super) struct DesktopLyricsPickerPopover {
    bridge: Arc<SharedDesktopBridge>,
    target: PickerHostTarget,
    host: crate::player::ui_v2::SidecarPopoverHost,
    cursor: Option<(f32, f32)>,
    ms_scroll_spring: Spring,
    submit_fb: Feedback,
    ms_cand_fb: HashMap<usize, Feedback>,
    press_gesture: PressGesture,
    text_drag: bool,
    pressed_down: Option<SearchHit>,
    pressed_ms_candidate: Option<(String, String)>,
    layout: CompactSearchLayout,
}

impl DesktopLyricsPickerPopover {
    fn new(
        bridge: Arc<SharedDesktopBridge>,
        target: PickerHostTarget,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut ms_scroll_spring = Spring::new(0.0);
        ms_scroll_spring.update_params(SpringParams::new(220.0, 26.0));
        let snap = bridge.read_snapshot();
        let host = crate::player::ui_v2::SidecarPopoverHost::new(
            snap.display.desktop_refraction,
            cx.focus_handle(),
        );
        let init_card = Box4::new(0.0, 0.0, SEARCH_CARD_W, COMPACT_SEARCH_BAR_H);
        Self {
            bridge,
            target,
            host,
            cursor: None,
            ms_scroll_spring,
            submit_fb: Feedback::default(),
            ms_cand_fb: HashMap::new(),
            press_gesture: PressGesture::default(),
            text_drag: false,
            pressed_down: None,
            pressed_ms_candidate: None,
            layout: layout_in_card(init_card, 0, false, false),
        }
    }

    fn clear_press_state(&mut self) {
        self.press_gesture.cancel();
        self.text_drag = false;
        self.pressed_down = None;
        self.pressed_ms_candidate = None;
    }

    fn manual_search_input_active(&self) -> bool {
        self.bridge.with_manual_search(|ms| ms.open && ms.focused)
    }

    fn submit_manual_search(&mut self) {
        let query = self
            .bridge
            .with_manual_search(|ms| ms.field.text.trim().to_string());
        if query.is_empty() {
            return;
        }
        self.ms_scroll_spring.set_position(0.0);
        self.ms_scroll_spring.set_target_position(0.0);
        self.bridge.push(DesktopCommand::SubmitManualSearch(query));
    }

    fn close_search(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.bridge.reset_manual_search_ui_if_owned(self.target.owner()) {
            self.bridge.push(DesktopCommand::ClearManualSearch);
        }
        if self.target.owner() == PickerOwner::Desktop {
            self.bridge.picker_popover_open.store(false, Ordering::SeqCst);
        }
        self.target.dispatch_close(&self.bridge, window, cx);
        self.host.hide_window(window);
    }

    fn hit_at(&self, x: f32, y: f32, snap: &DesktopSnapshot) -> Option<SearchHit> {
        let l = self.layout;
        if l.input_rect.contains(x, y) {
            return Some(SearchHit::Input);
        }
        if l.submit_rect.contains(x, y) {
            return Some(SearchHit::Submit);
        }
        if let Some(lr) = l.list_rect {
            let max_ms = snap.manual_search_entries.len().saturating_sub(l.capacity) as f32
                * COMPACT_SEARCH_ROW_H;
            let cur_scroll = (self.ms_scroll_spring.position() as f32).clamp(0.0, max_ms);
            let lt = lr.y + 6.0;
            let lb = lr.bottom() - 6.0;
            for i in 0..snap.manual_search_entries.len() {
                let ry = lt + i as f32 * COMPACT_SEARCH_ROW_H - cur_scroll;
                let r = Box4::new(
                    lr.x + 6.0,
                    ry + 1.0,
                    (lr.w - 12.0).max(40.0),
                    COMPACT_SEARCH_ROW_H - 2.0,
                );
                if r.bottom() <= lt + 2.0 || r.y >= lb - 2.0 {
                    continue;
                }
                if r.contains(x, y) {
                    return Some(SearchHit::Candidate(i));
                }
            }
        }
        None
    }
}

impl Render for DesktopLyricsPickerPopover {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (just_configured, should_close) = self.host.step_window(window, cx, self.text_drag);
        if should_close {
            self.bridge.mark_picker_closed();
            if self.bridge.reset_manual_search_ui_if_owned(self.target.owner()) {
                self.bridge.push(DesktopCommand::ClearManualSearch);
            }
            self.target.dispatch_dismiss_cascade(&self.bridge, window, cx);
            self.host.hide_window(window);
            return div().into_any_element();
        }
        if !win32_window::is_left_mouse_down() {
            if self.pressed_down.is_some() || self.text_drag {
                self.clear_press_state();
            }
        } else if self.text_drag {
            if let Some((lx, ly)) = win32_window::cursor_in_window_logical(window) {
                self.cursor = Some((lx, ly));
                let input_r = self.layout.input_rect;
                self.bridge.with_manual_search_mut(|ms| {
                    let idx = ms
                        .field
                        .hit_char_index(window, input_r.x, input_r.w, 10.0, 12.0, 12.0, false, lx);
                    ms.field.extend_selection(idx);
                });
            }
        }

        let (_, dt) = self.host.step_motion(80.0);
        let snap = self.bridge.read_snapshot();

        // Reset prefill cleanly when the track changes while search is open.
        let track_changed = self.bridge.with_manual_search(|ms| {
            ms.open
                && ms.owner == Some(self.target.owner())
                && !ms.track_key.is_empty()
                && ms.track_key != snap.track_key
        });
        if track_changed {
            self.bridge.with_manual_search_mut(|ms| {
                ms.field = oly_ui::text_input::TextFieldState::new(snap.manual_search_prefill.clone());
                ms.prefill_untouched = !ms.field.is_empty();
                if ms.prefill_untouched {
                    ms.field.select_all();
                }
                ms.track_key = snap.track_key.clone();
            });
            self.bridge.push(DesktopCommand::ClearManualSearch);
            self.ms_scroll_spring.set_position(0.0);
            self.ms_scroll_spring.set_target_position(0.0);
        }

        let desired_h = compact_search_height(
            snap.manual_search_entries.len(),
            snap.manual_search_searching,
            snap.manual_search_submitted,
        );
        if !self.text_drag && self.pressed_down.is_none() {
            self.host.resize_anchored(
                window,
                cx,
                SEARCH_CARD_W,
                desired_h,
                self.target.anchor_align(),
            );
        }

        let vp = window.viewport_size();
        let w = f32::from(vp.width).max(1.0);
        let h = f32::from(vp.height).max(1.0);
        let (pad_x, pad_top, pad_bot) = self.host.card_padding(PICKER_PAD);
        let card = Box4::new(
            pad_x,
            pad_top,
            (w - pad_x * 2.0).max(120.0),
            (h - pad_top - pad_bot).max(COMPACT_SEARCH_BAR_H),
        );
        let cs = layout_in_card(
            card,
            snap.manual_search_entries.len(),
            snap.manual_search_searching,
            snap.manual_search_submitted,
        );
        self.layout = cs;

        let max_ms_scroll_px = snap.manual_search_entries.len().saturating_sub(cs.capacity) as f32
            * COMPACT_SEARCH_ROW_H;
        let clamped_ms = (self.ms_scroll_spring.target() as f32).clamp(0.0, max_ms_scroll_px);
        self.ms_scroll_spring.set_target_position(clamped_ms as f64);
        self.ms_scroll_spring.update(dt / 1000.0);
        let ms_scroll_px = (self.ms_scroll_spring.position() as f32).clamp(0.0, max_ms_scroll_px);

        let (ms_text, ms_caret, ms_selection, ms_focused) = self.bridge.with_manual_search(|ms| {
            (
                ms.field.text.clone(),
                ms.field.caret(),
                ms.field.selection(),
                ms.focused,
            )
        });

        let mut fb_pending = self.submit_fb.step(
            self.cursor.is_some_and(|(mx, my)| cs.submit_rect.contains(mx, my)),
            self.pressed_down == Some(SearchHit::Submit),
            dt,
        );
        if let Some(lr) = cs.list_rect {
            let lt = lr.y + 6.0;
            let lb = lr.bottom() - 6.0;
            for i in 0..snap.manual_search_entries.len() {
                let y = lt + i as f32 * COMPACT_SEARCH_ROW_H - ms_scroll_px;
                let r = Box4::new(
                    lr.x + 6.0,
                    y + 1.0,
                    (lr.w - 12.0).max(40.0),
                    COMPACT_SEARCH_ROW_H - 2.0,
                );
                let row_hot = r.bottom() > lt + 2.0
                    && r.y < lb - 2.0
                    && self.cursor.is_some_and(|(mx, my)| r.contains(mx, my));
                fb_pending |= self
                    .ms_cand_fb
                    .entry(i)
                    .or_default()
                    .step(row_hot, self.pressed_down == Some(SearchHit::Candidate(i)), dt);
            }
        }

        let surf_a = self.host.motion.surface_alpha();
        let cont_a = self.host.motion.content_alpha();
        let theme_mode = snap.display.theme_mode.overlay_mode();
        let light_panel = theme_mode == ThemeMode::Light;
        let dda_enabled = self.host.dda_window && snap.display.desktop_refraction;
        let animating = just_configured
            || self.host.motion.pending()
            || fb_pending
            || !self.ms_scroll_spring.arrived()
            || self.pressed_down.is_some()
            || self.text_drag
            || snap.manual_search_searching;
        let dda_frame = self.host.prepare_and_schedule(
            window,
            cx,
            card,
            cs.radius,
            dda_enabled,
            oly_ui::glass::GlassRole::Popover,
            theme_mode.to_ui(),
            animating,
            |v| &mut v.host.dda_glass,
        );

        let submit_fb = self.submit_fb;
        let ms_cand_fb = self.ms_cand_fb.clone();
        let input_entity = cx.entity();
        let input_focus = self.host.focus.clone();

        div()
            .size_full()
            .track_focus(&self.host.focus)
            .bg(gpui::transparent_black())
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                this.handle_key_down(ev, window, cx);
            }))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                this.handle_mouse_move(ev, window, cx);
            }))
            .on_scroll(cx.listener(move |this, ev: &ScrollEvent, _, cx| {
                this.handle_scroll(ev, max_ms_scroll_px, cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    this.handle_left_mouse_down(ev, window, cx);
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseUpEvent, window, cx| {
                    this.handle_left_mouse_up(ev, window, cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.clear_press_state();
                    cx.notify();
                }),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, _, window, cx| {
                        if ms_focused {
                            window.handle_input(
                                &input_focus,
                                gpui::ElementInputHandler::new(bounds, input_entity.clone()),
                                cx,
                            );
                        }
                        chrome::with_theme_mode(theme_mode.to_ui(), || {
                            crate::player::ui_v2::paint_sidecar_popover_backdrop(
                                window,
                                dda_frame,
                                card,
                                cs.radius,
                                oly_ui::glass::GlassRole::Popover,
                                theme_mode.to_ui(),
                                surf_a,
                            );
                            paint_compact_search_panel(
                                window,
                                cx,
                                cs,
                                ms_text.as_str(),
                                ms_caret,
                                ms_selection,
                                ms_focused,
                                snap.manual_search_searching,
                                snap.manual_search_submitted,
                                &snap.manual_search_entries,
                                ms_scroll_px,
                                snap.display.accent_hex,
                                light_panel,
                                cont_a,
                                submit_fb,
                                |i| ms_cand_fb.get(&i).copied().unwrap_or_default(),
                            );
                        });
                    },
                )
                .size_full(),
            )
            .into_any_element()
    }
}
