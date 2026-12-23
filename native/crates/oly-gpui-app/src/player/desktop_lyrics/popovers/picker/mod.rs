use super::*;

mod input;

pub(super) const PICKER_PAD: f32 = 0.0;

/// Host callback target shared by Desktop Lyrics and Wallpaper Mode so the standalone
/// lyrics picker cleanly notifies its own parent cascade on blur, resize, and close.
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

    fn dispatch_resize(
        &self,
        bridge: &Arc<SharedDesktopBridge>,
        focus: bool,
        window: &mut Window,
        cx: &mut App,
    ) {
        match self {
            Self::Desktop => {
                bridge.dispatch_popover(PopoverAction::ResizeLyricsPicker { focus }, window, cx);
            }
            Self::Wallpaper(bar) => {
                let bar = bar.clone();
                cx.defer(move |cx| {
                    let _ = bar.update(cx, |b, cx| b.request_resize_picker(focus, cx));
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

/// Shared host helper for opening or resizing the standalone Lyrics Picker popover
/// next to a parent More menu card (reused by Desktop Lyrics and Wallpaper Mode).
#[allow(clippy::too_many_arguments)]
pub(crate) fn open_or_resize_lyrics_picker(
    slot: &mut crate::player::ui_v2::ReusablePopover,
    title: &'static str,
    bridge: &Arc<SharedDesktopBridge>,
    target: PickerHostTarget,
    more_card_screen: Box4,
    focus: bool,
    window: &Window,
    cx: &mut App,
) -> bool {
    let snap = bridge.read_snapshot();
    let ms_open = bridge.is_manual_search_open();
    let visible_rows = if ms_open {
        4
    } else {
        snap.picker_locked_rows
            .unwrap_or_else(|| snap.candidates.len().clamp(1, 4))
    };
    let (card_w, card_h) = lyrics_picker_card_size(ms_open, visible_rows);
    let pad = PICKER_PAD;
    let (pw, ph) = (card_w + pad * 2.0, card_h + pad * 2.0);
    let (pos, _) = crate::player::ui_v2::side_popover_origin(
        more_card_screen,
        more_card_screen.centre().1,
        card_w,
        card_h,
        pad,
        0.0,
        true,
        1,
        window,
        cx,
    );
    let dda = snap.display.desktop_refraction;
    let bridge_for_view = bridge.clone();
    slot.show_or_spawn(
        title,
        pos,
        (pw, ph),
        dda,
        focus,
        window,
        cx,
        move |_, cx| DesktopLyricsPickerPopover::new(bridge_for_view, target, focus, cx),
    );
    slot.is_visible(cx)
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum PickerDown {
    Search,
    Import,
    Refresh,
    PickFolder,
    Smart(usize),
    Candidate(usize),
    ManualBack,
    ManualInput,
    ManualSubmit,
    ManualCandidate(usize),
}

/// Independent Liquid Glass Lyrics Version Picker & Manual Search popover — reuses
/// `paint_lyrics_picker_contents` and `paint_manual_search_panel_contents` across
/// Desktop Lyrics and Wallpaper Mode.
pub(super) struct DesktopLyricsPickerPopover {
    bridge: Arc<SharedDesktopBridge>,
    target: PickerHostTarget,
    host: crate::player::ui_v2::SidecarPopoverHost,
    cursor: Option<(f32, f32)>,
    scroll_spring: Spring,
    ms_scroll_spring: Spring,
    refresh_angle: f32,
    refresh_spinning: bool,
    search_fb: Feedback,
    import_fb: Feedback,
    refresh_fb: Feedback,
    back_fb: Feedback,
    submit_fb: Feedback,
    search_el: Elastic,
    import_el: Elastic,
    refresh_el: Elastic,
    back_el: Elastic,
    cand_fb: HashMap<usize, Feedback>,
    smart_fb: HashMap<usize, Feedback>,
    ms_cand_fb: HashMap<usize, Feedback>,
    smart_springs: HashMap<String, oly_ui::spring::Spring>,
    press_gesture: PressGesture,
    panel_dragging: bool,
    text_drag: bool,
    pressed_down: Option<PickerDown>,
    pressed_candidate: Option<(String, String, usize)>,
    pressed_smart_key: Option<String>,
    pressed_ms_candidate: Option<(String, String)>,
    card_rect: Box4,
    keep_open_for_dialog: bool,
    resize_requested: bool,
}

impl DesktopLyricsPickerPopover {
    fn new(
        bridge: Arc<SharedDesktopBridge>,
        target: PickerHostTarget,
        focus_on_open: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut scroll_spring = Spring::new(0.0);
        scroll_spring.update_params(SpringParams::new(220.0, 26.0));
        let mut ms_scroll_spring = Spring::new(0.0);
        ms_scroll_spring.update_params(SpringParams::new(220.0, 26.0));
        let snap = bridge.read_snapshot();
        let host = if focus_on_open {
            crate::player::ui_v2::SidecarPopoverHost::new(
                snap.display.desktop_refraction,
                cx.focus_handle(),
            )
        } else {
            crate::player::ui_v2::SidecarPopoverHost::new_child(
                snap.display.desktop_refraction,
                cx.focus_handle(),
            )
        };
        Self {
            bridge,
            target,
            host,
            cursor: None,
            scroll_spring,
            ms_scroll_spring,
            refresh_angle: 0.0,
            refresh_spinning: false,
            search_fb: Feedback::default(),
            import_fb: Feedback::default(),
            refresh_fb: Feedback::default(),
            back_fb: Feedback::default(),
            submit_fb: Feedback::default(),
            search_el: Elastic::default(),
            import_el: Elastic::default(),
            refresh_el: Elastic::default(),
            back_el: Elastic::default(),
            cand_fb: HashMap::new(),
            smart_fb: HashMap::new(),
            ms_cand_fb: HashMap::new(),
            smart_springs: HashMap::new(),
            press_gesture: PressGesture::default(),
            panel_dragging: false,
            text_drag: false,
            pressed_down: None,
            pressed_candidate: None,
            pressed_smart_key: None,
            pressed_ms_candidate: None,
            card_rect: Box4::new(PICKER_PAD, PICKER_PAD, 420.0, 240.0),
            keep_open_for_dialog: false,
            resize_requested: false,
        }
    }

    fn clear_press_state(&mut self) {
        self.press_gesture.cancel();
        self.panel_dragging = false;
        self.text_drag = false;
        self.pressed_down = None;
        self.pressed_candidate = None;
        self.pressed_smart_key = None;
        self.pressed_ms_candidate = None;
    }

    fn panel_rect(&self) -> GlassRect {
        GlassRect {
            left: self.card_rect.x as f64,
            top: self.card_rect.y as f64,
            width: self.card_rect.w as f64,
            height: self.card_rect.h as f64,
        }
    }

    fn manual_search_input_active(&self) -> bool {
        self.bridge.with_manual_search(|ms| ms.open && ms.focused)
    }

    fn submit_manual_search(&mut self) {
        let query = self.bridge.with_manual_search(|ms| ms.field.text.trim().to_string());
        if query.is_empty() {
            return;
        }
        self.ms_scroll_spring.set_position(0.0);
        self.ms_scroll_spring.set_target_position(0.0);
        self.bridge.push(DesktopCommand::SubmitManualSearch(query));
    }

    fn open_manual_search_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let snap = self.bridge.read_snapshot();
        self.bridge.with_manual_search_mut(|ms| {
            ms.open = true;
            ms.owner = Some(self.target.owner());
            ms.field = oly_ui::text_input::TextFieldState::new(snap.manual_search_prefill.clone());
            ms.prefill_untouched = !ms.field.is_empty();
            if ms.prefill_untouched {
                ms.field.select_all();
            }
            ms.focused = true;
            ms.track_key = snap.track_key.clone();
        });
        self.bridge.push(DesktopCommand::ClearManualSearch);
        self.ms_scroll_spring.set_position(0.0);
        self.ms_scroll_spring.set_target_position(0.0);
        self.resize_requested = true;
        self.target.dispatch_resize(&self.bridge, true, window, cx);
    }

    fn close_manual_search_page(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.bridge.reset_manual_search_ui_if_owned(self.target.owner()) {
            self.bridge.push(DesktopCommand::ClearManualSearch);
        }
        self.text_drag = false;
        self.resize_requested = true;
        self.target.dispatch_resize(&self.bridge, true, window, cx);
    }

    fn hit_at(&self, x: f32, y: f32, snap: &DesktopSnapshot, ms_open: bool) -> Option<PickerDown> {
        let pr = self.panel_rect();
        if ms_open {
            if manual_search_back_rect(pr).contains(x, y) {
                return Some(PickerDown::ManualBack);
            }
            if manual_search_input_rect(pr).contains(x, y) {
                return Some(PickerDown::ManualInput);
            }
            if manual_search_submit_rect(pr).contains(x, y) {
                return Some(PickerDown::ManualSubmit);
            }
            let cap = (((self.card_rect.h - MANUAL_SEARCH_HEADER) / VERSION_ROW).floor() as usize)
                .clamp(1, 5);
            let max_ms = snap.manual_search_entries.len().saturating_sub(cap) as f32 * VERSION_ROW;
            let cur_scroll = (self.ms_scroll_spring.position() as f32).clamp(0.0, max_ms);
            let lt = self.card_rect.y + MANUAL_SEARCH_HEADER;
            let lb = lt + cap as f32 * VERSION_ROW;
            for i in 0..snap.manual_search_entries.len() {
                let ry = lt + i as f32 * VERSION_ROW - cur_scroll;
                if ry + VERSION_ROW <= lt + 2.0 || ry >= lb - 2.0 {
                    continue;
                }
                let r = Box4::new(self.card_rect.x + 8.0, ry, self.card_rect.w - 16.0, VERSION_ROW - 4.0);
                if r.contains(x, y) {
                    return Some(PickerDown::ManualCandidate(i));
                }
            }
            return None;
        }
        if picker_search_rect(pr).contains(x, y) {
            return Some(PickerDown::Search);
        }
        if picker_import_rect(pr).contains(x, y) {
            return Some(PickerDown::Import);
        }
        if picker_refresh_rect(pr).contains(x, y) {
            return Some(PickerDown::Refresh);
        }
        let can_pick_folder = snap.candidates.is_empty()
            && !snap.track_title.trim().is_empty()
            && snap.track_title != "未在播放";
        if can_pick_folder && picker_offline_folder_btn_rect(pr).contains(x, y) {
            return Some(PickerDown::PickFolder);
        }
        let capacity = (((self.card_rect.h - VERSION_HEADER) / VERSION_ROW).floor() as usize).clamp(1, 4);
        let max_scroll_px = snap.candidates.len().saturating_sub(capacity) as f32 * VERSION_ROW;
        let cur_scroll = (self.scroll_spring.position() as f32).clamp(0.0, max_scroll_px);
        let lt = self.card_rect.y + VERSION_HEADER;
        let lb = lt + capacity as f32 * VERSION_ROW;
        for (i, entry) in snap.candidates.iter().enumerate() {
            let ry = lt + i as f32 * VERSION_ROW - cur_scroll;
            if ry + VERSION_ROW <= lt + 2.0 || ry >= lb - 2.0 {
                continue;
            }
            let r = Box4::new(self.card_rect.x + 8.0, ry, self.card_rect.w - 16.0, VERSION_ROW - 4.0);
            if !entry.has_translation
                && !entry.smart_translation_key.is_empty()
                && picker_smart_btn_rect(r).contains(x, y)
            {
                return Some(PickerDown::Smart(i));
            }
            if r.contains(x, y) {
                return Some(PickerDown::Candidate(i));
            }
        }
        None
    }

    fn step_action_icon(
        fb: &mut Feedback,
        el: &mut Elastic,
        rect: Box4,
        cursor: Option<(f32, f32)>,
        held: bool,
        raw_delta: [f32; 2],
        dt: f64,
    ) -> bool {
        let hot = cursor.is_some_and(|(mx, my)| rect.contains(mx, my));
        let mut pending = fb.step(hot, held, dt);
        el.step(raw_delta, held, dt);
        pending |= el.pending();
        fb.pull = el.pull();
        fb.squeeze = el.squeeze();
        fb.press = el.pressure().clamp(0.0, 1.0);
        if let Some((mx, my)) = cursor {
            fb.focus = [
                ((mx - rect.x) / rect.w.max(1.0) * 2.0 - 1.0).clamp(-1.5, 1.5),
                ((my - rect.y) / rect.h.max(1.0) * 2.0 - 1.0).clamp(-1.5, 1.5),
            ];
        }
        pending
    }
}

impl Render for DesktopLyricsPickerPopover {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if window.is_window_active() {
            self.keep_open_for_dialog = false;
        }
        let (just_configured, should_close) = self.host.step_window(
            window,
            cx,
            self.keep_open_for_dialog || self.panel_dragging || self.text_drag,
        );
        if just_configured {
            self.resize_requested = false;
        }
        if should_close {
            if self.target.owner() == PickerOwner::Desktop {
                self.bridge.picker_popover_open.store(false, Ordering::SeqCst);
            }
            if self.bridge.reset_manual_search_ui_if_owned(self.target.owner()) {
                self.bridge.push(DesktopCommand::ClearManualSearch);
            }
            self.target.dispatch_dismiss_cascade(&self.bridge, window, cx);
            self.host.hide_window(window);
            return div().into_any_element();
        }
        if !win32_window::is_left_mouse_down() {
            if self.panel_dragging || self.pressed_down.is_some() || self.text_drag {
                self.clear_press_state();
            }
        } else if self.panel_dragging || self.pressed_down.is_some() || self.text_drag {
            if let Some((lx, ly)) = win32_window::cursor_in_window_logical(window) {
                self.cursor = Some((lx, ly));
                self.press_gesture.update(lx, ly);
                if self.text_drag {
                    let input_r = manual_search_input_rect(self.panel_rect());
                    self.bridge.with_manual_search_mut(|ms| {
                        let idx = ms
                            .field
                            .hit_char_index(window, input_r.x, input_r.w, 10.0, 12.0, 12.0, false, lx);
                        ms.field.extend_selection(idx);
                    });
                }
            }
        }

        let (_, dt) = self.host.step_motion(80.0);
        let snap = self.bridge.read_snapshot();

        // Track changes reset an open manual search page back to the lyrics list, matching Main Window.
        let track_changed_in_ms = self.bridge.with_manual_search(|ms| {
            ms.open
                && ms.owner == Some(self.target.owner())
                && !ms.track_key.is_empty()
                && ms.track_key != snap.track_key
        });
        if track_changed_in_ms {
            if self.bridge.reset_manual_search_ui_if_owned(self.target.owner()) {
                self.bridge.push(DesktopCommand::ClearManualSearch);
            }
            self.scroll_spring.set_position(0.0);
            self.scroll_spring.set_target_position(0.0);
        }

        let (ms_open, ms_text, ms_caret, ms_selection, ms_focused) = self.bridge.with_manual_search(|ms| {
            (
                ms.open,
                ms.field.text.clone(),
                ms.field.caret(),
                ms.field.selection(),
                ms.focused,
            )
        });

        let vp = window.viewport_size();
        let w = f32::from(vp.width).max(1.0);
        let h = f32::from(vp.height).max(1.0);
        let (pad_x, pad_top, pad_bot) = self.host.card_padding(PICKER_PAD);
        let card_w = (w - pad_x * 2.0).max(120.0);
        let card_h = (h - pad_top - pad_bot).max(80.0);
        let card = Box4::new(pad_x, pad_top, card_w, card_h);
        self.card_rect = card;
        let panel_rect = GlassRect {
            left: card.x as f64,
            top: card.y as f64,
            width: card.w as f64,
            height: card.h as f64,
        };

        // Keep window height synced when candidate count changes (or track resets manual search)
        // while avoiding any resize during active press/drag or refresh lock.
        let desired_rows = if ms_open {
            4
        } else {
            snap.picker_locked_rows
                .unwrap_or_else(|| snap.candidates.len().clamp(1, 4))
        };
        let (_, desired_card_h) = lyrics_picker_card_size(ms_open, desired_rows);
        if !self.resize_requested
            && !self.panel_dragging
            && self.pressed_down.is_none()
            && !self.text_drag
            && !self.keep_open_for_dialog
            && (card.h - desired_card_h).abs() > 2.5
        {
            self.resize_requested = true;
            self.target
                .dispatch_resize(&self.bridge, window.is_window_active(), window, cx);
        }

        let capacity = (((card.h - VERSION_HEADER) / VERSION_ROW).floor() as usize).clamp(1, 4);
        let max_scroll_px = snap.candidates.len().saturating_sub(capacity) as f32 * VERSION_ROW;
        let clamped_t = (self.scroll_spring.target() as f32).clamp(0.0, max_scroll_px);
        self.scroll_spring.set_target_position(clamped_t as f64);
        self.scroll_spring.update(dt / 1000.0);
        let scroll_px = (self.scroll_spring.position() as f32).clamp(0.0, max_scroll_px);

        let ms_cap = (((card.h - MANUAL_SEARCH_HEADER) / VERSION_ROW).floor() as usize).clamp(1, 5);
        let max_ms_scroll_px =
            snap.manual_search_entries.len().saturating_sub(ms_cap) as f32 * VERSION_ROW;
        let clamped_ms = (self.ms_scroll_spring.target() as f32).clamp(0.0, max_ms_scroll_px);
        self.ms_scroll_spring.set_target_position(clamped_ms as f64);
        self.ms_scroll_spring.update(dt / 1000.0);
        let ms_scroll_px = (self.ms_scroll_spring.position() as f32).clamp(0.0, max_ms_scroll_px);

        if snap.refresh_searching {
            self.refresh_spinning = true;
        }
        if self.refresh_spinning || self.refresh_angle > 0.0 {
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

        let raw_delta = self.press_gesture.delta();
        let mut fb_pending = false;
        let mut smart_fractions = Vec::new();
        let mut smart_pending = false;
        if ms_open {
            fb_pending |= Self::step_action_icon(
                &mut self.back_fb,
                &mut self.back_el,
                manual_search_back_rect(panel_rect),
                self.cursor,
                self.pressed_down == Some(PickerDown::ManualBack),
                raw_delta,
                dt,
            );
            let submit_box = manual_search_submit_rect(panel_rect);
            fb_pending |= self.submit_fb.step(
                self.cursor.is_some_and(|(mx, my)| submit_box.contains(mx, my)),
                self.pressed_down == Some(PickerDown::ManualSubmit),
                dt,
            );
            let list_top = card.y + MANUAL_SEARCH_HEADER;
            let list_bot = list_top + ms_cap as f32 * VERSION_ROW;
            for i in 0..snap.manual_search_entries.len() {
                let y = list_top + i as f32 * VERSION_ROW - ms_scroll_px;
                let row_hot = y + VERSION_ROW > list_top + 2.0
                    && y < list_bot - 2.0
                    && self.cursor.is_some_and(|(mx, my)| {
                        Box4::new(card.x + 8.0, y, card.w - 16.0, VERSION_ROW - 4.0)
                            .contains(mx, my)
                    });
                fb_pending |= self
                    .ms_cand_fb
                    .entry(i)
                    .or_default()
                    .step(row_hot, self.pressed_down == Some(PickerDown::ManualCandidate(i)), dt);
            }
        } else {
            fb_pending |= Self::step_action_icon(
                &mut self.search_fb,
                &mut self.search_el,
                picker_search_rect(panel_rect),
                self.cursor,
                self.pressed_down == Some(PickerDown::Search),
                raw_delta,
                dt,
            );
            fb_pending |= Self::step_action_icon(
                &mut self.import_fb,
                &mut self.import_el,
                picker_import_rect(panel_rect),
                self.cursor,
                self.pressed_down == Some(PickerDown::Import),
                raw_delta,
                dt,
            );
            fb_pending |= Self::step_action_icon(
                &mut self.refresh_fb,
                &mut self.refresh_el,
                picker_refresh_rect(panel_rect),
                self.cursor,
                self.pressed_down == Some(PickerDown::Refresh),
                raw_delta,
                dt,
            );

            let list_top = card.y + VERSION_HEADER;
            let list_bot = list_top + capacity as f32 * VERSION_ROW;
            for (i, entry) in snap.candidates.iter().enumerate() {
                let y = list_top + i as f32 * VERSION_ROW - scroll_px;
                let row_rect = if y + VERSION_ROW > list_top + 2.0 && y < list_bot - 2.0 {
                    Some(Box4::new(card.x + 8.0, y, card.w - 16.0, VERSION_ROW - 4.0))
                } else {
                    None
                };
                let smart_rect = row_rect.map(picker_smart_btn_rect);
                let smart_hot = smart_rect
                    .is_some_and(|sr| self.cursor.is_some_and(|(mx, my)| sr.contains(mx, my)));
                let row_hot = !smart_hot
                    && row_rect
                        .is_some_and(|rr| self.cursor.is_some_and(|(mx, my)| rr.contains(mx, my)));
                fb_pending |= self
                    .cand_fb
                    .entry(i)
                    .or_default()
                    .step(row_hot, self.pressed_down == Some(PickerDown::Candidate(i)), dt);
                fb_pending |= self
                    .smart_fb
                    .entry(i)
                    .or_default()
                    .step(smart_hot, self.pressed_down == Some(PickerDown::Smart(i)), dt);

                if !entry.has_translation && !entry.smart_translation_key.is_empty() {
                    let target = if entry.smart_translation { 1.0 } else { 0.0 };
                    let sp = self
                        .smart_springs
                        .entry(entry.smart_translation_key.clone())
                        .or_insert_with(|| state_icon_spring(target));
                    sp.set_target_position(target);
                    sp.update(dt / 1000.0);
                    smart_pending |= !sp.arrived();
                    smart_fractions.push((
                        entry.smart_translation_key.clone(),
                        sp.position().clamp(0.0, 1.0) as f32,
                    ));
                }
            }
            self.smart_springs
                .retain(|k, _| snap.candidates.iter().any(|c| c.smart_translation_key == *k));
        }

        let surf_a = self.host.motion.surface_alpha();
        let cont_a = self.host.motion.content_alpha();
        let theme_mode = snap.display.theme_mode;
        let light_panel = theme_mode == ThemeMode::Light;
        let dda_enabled = self.host.dda_window && snap.display.desktop_refraction;
        let animating = just_configured
            || self.host.motion.pending()
            || fb_pending
            || smart_pending
            || !self.scroll_spring.arrived()
            || !self.ms_scroll_spring.arrived()
            || self.refresh_spinning
            || self.refresh_angle > 0.0
            || self.pressed_down.is_some()
            || self.panel_dragging
            || self.text_drag;
        let dda_frame = self.host.prepare_and_schedule(
            window,
            cx,
            card,
            (card.h * 0.45).min(24.0),
            dda_enabled,
            oly_ui::glass::GlassRole::Popover,
            theme_mode.to_ui(),
            animating,
            |v| &mut v.host.dda_glass,
        );
        let refresh_angle = self.refresh_angle;
        let search_fb = self.search_fb;
        let import_fb = self.import_fb;
        let refresh_fb = self.refresh_fb;
        let back_fb = self.back_fb;
        let submit_fb = self.submit_fb;
        // Only clone the feedback maps used by the active page.
        let (cand_fb, smart_fb, ms_cand_fb) = if ms_open {
            (HashMap::new(), HashMap::new(), self.ms_cand_fb.clone())
        } else {
            (self.cand_fb.clone(), self.smart_fb.clone(), HashMap::new())
        };
        let input_entity = cx.entity();
        let input_focus = self.host.focus.clone();
        let input_active = ms_open && ms_focused;

        div()
            .size_full()
            .track_focus(&self.host.focus)
            .bg(gpui_kit::transparent_black())
            .on_drop::<gpui_kit::ExternalPaths>(cx.listener(|this, paths: &gpui_kit::ExternalPaths, _, cx| {
                if let Some(dir) = paths.0.iter().find(|p| p.is_dir()) {
                    this.bridge.push(DesktopCommand::SetLyricsFolder(dir.clone()));
                    cx.notify();
                } else if let Some(path) = paths
                    .0
                    .iter()
                    .find(|p| oly_engine::custom_lyrics::is_supported_lyric_file(p))
                {
                    this.bridge.push(DesktopCommand::ImportLyricPath(path.clone()));
                    cx.notify();
                }
            }))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                this.handle_key_down(ev, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    this.handle_right_mouse_down(ev, cx);
                }),
            )
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                this.handle_mouse_move(ev, window, cx);
            }))
            .on_scroll(cx.listener(move |this, ev: &ScrollEvent, _, cx| {
                this.handle_scroll(ev, max_scroll_px, max_ms_scroll_px, cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                    this.handle_left_mouse_down(ev, window, cx);
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseUpEvent, window, cx| {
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
                        if input_active {
                            window.handle_input(
                                &input_focus,
                                gpui_kit::ElementInputHandler::new(bounds, input_entity.clone()),
                                cx,
                            );
                        }
                        chrome::with_theme_mode(theme_mode.to_ui(), || {
                            crate::player::ui_v2::paint_sidecar_popover_backdrop(
                                window,
                                dda_frame,
                                card,
                                8.0,
                                oly_ui::glass::GlassRole::Popover,
                                theme_mode.to_ui(),
                                surf_a,
                            );
                            if ms_open {
                                paint_manual_search_panel_contents(
                                    window,
                                    cx,
                                    panel_rect,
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
                                    back_fb,
                                    submit_fb,
                                    |i| ms_cand_fb.get(&i).copied().unwrap_or_default(),
                                );
                            } else {
                                paint_lyrics_picker_contents(
                                    window,
                                    cx,
                                    panel_rect,
                                    "歌词版本",
                                    true,
                                    &snap.candidates,
                                    scroll_px,
                                    &smart_fractions,
                                    refresh_angle,
                                    snap.display.accent_hex,
                                    light_panel,
                                    cont_a,
                                    snap.track_title.as_str(),
                                    Some(search_fb),
                                    import_fb,
                                    refresh_fb,
                                    |i| cand_fb.get(&i).copied().unwrap_or_default(),
                                    |i| smart_fb.get(&i).copied().unwrap_or_default(),
                                );
                            }
                        });
                    },
                )
                .size_full(),
            )
            .into_any_element()
    }
}
