use super::super::*;
use super::{DesktopLyricsPickerPopover, PickerDown};

impl gpui_kit::EntityInputHandler for DesktopLyricsPickerPopover {
    fn accepts_text_input(&self, _window: &mut Window, _cx: &mut Context<Self>) -> bool {
        self.manual_search_input_active()
    }

    fn text_for_range(
        &mut self,
        range: std::ops::Range<usize>,
        adjusted_range: &mut Option<std::ops::Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        if !self.manual_search_input_active() {
            return None;
        }
        let (text, adj) = self
            .bridge
            .with_manual_search(|ms| ms.field.text_for_utf16_range(range));
        *adjusted_range = Some(adj);
        Some(text)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<gpui_kit::UTF16Selection> {
        if !self.manual_search_input_active() {
            return None;
        }
        Some(self.bridge.with_manual_search(|ms| gpui_kit::UTF16Selection {
            range: ms.field.selected_utf16_range(),
            reversed: ms.field.head < ms.field.anchor,
        }))
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<std::ops::Range<usize>> {
        if !self.manual_search_input_active() {
            return None;
        }
        self.bridge
            .with_manual_search(|ms| ms.field.marked_utf16_range())
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.manual_search_input_active() {
            self.bridge.with_manual_search_mut(|ms| ms.field.unmark());
            cx.notify();
        }
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<std::ops::Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.manual_search_input_active() {
            self.bridge.with_manual_search_mut(|ms| {
                ms.prefill_untouched = false;
                ms.field.replace_text_in_utf16_range(range, text);
            });
            cx.notify();
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<std::ops::Range<usize>>,
        new_text: &str,
        new_selected_range: Option<std::ops::Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.manual_search_input_active() {
            self.bridge.with_manual_search_mut(|ms| {
                ms.prefill_untouched = false;
                ms.field
                    .replace_and_mark_text_in_utf16_range(range, new_text, new_selected_range);
            });
            cx.notify();
        }
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: std::ops::Range<usize>,
        element_bounds: gpui_kit::Bounds<gpui_kit::Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<gpui_kit::Bounds<gpui_kit::Pixels>> {
        if self.manual_search_input_active() {
            let r = manual_search_input_rect(self.panel_rect());
            return Some(gpui_kit::Bounds {
                origin: point(px(r.x + 12.0), px(r.y + 4.0)),
                size: gpui_kit::size(px(2.0), px((r.h - 8.0).max(4.0))),
            });
        }
        Some(element_bounds)
    }

    fn character_index_for_point(
        &mut self,
        _point: gpui_kit::Point<gpui_kit::Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

impl DesktopLyricsPickerPopover {
    pub(super) fn handle_key_down(
        &mut self,
        ev: &KeyDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let key = ev.keystroke.key.as_str();
        let ctrl = ev.keystroke.modifiers.control;
        let shift = ev.keystroke.modifiers.shift;
        if self.bridge.is_manual_search_open() {
            if self.manual_search_input_active() {
                let outcome = self.bridge.with_manual_search_mut(|ms| {
                    let res = ms.field.handle_key_event(key, ctrl, shift, cx);
                    if matches!(res, oly_ui::text_input::TextKeyOutcome::Edited)
                        || (matches!(res, oly_ui::text_input::TextKeyOutcome::Handled)
                            && matches!(key, "left" | "right" | "home" | "end"))
                    {
                        ms.prefill_untouched = false;
                    }
                    res
                });
                match outcome {
                    oly_ui::text_input::TextKeyOutcome::Submit => {
                        self.submit_manual_search();
                        cx.stop_propagation();
                        cx.notify();
                    }
                    oly_ui::text_input::TextKeyOutcome::Cancel => {
                        self.close_manual_search_page(window, cx);
                        cx.stop_propagation();
                        cx.notify();
                    }
                    oly_ui::text_input::TextKeyOutcome::Edited
                    | oly_ui::text_input::TextKeyOutcome::Handled => {
                        cx.stop_propagation();
                        cx.notify();
                    }
                    oly_ui::text_input::TextKeyOutcome::Ignored => {}
                }
                return;
            }
            if key == "escape" {
                self.close_manual_search_page(window, cx);
                cx.stop_propagation();
                cx.notify();
                return;
            }
            if matches!(key, "enter" | "return") {
                self.submit_manual_search();
                cx.stop_propagation();
                cx.notify();
                return;
            }
            return;
        }
        if key == "escape" {
            self.bridge.picker_popover_open.store(false, Ordering::SeqCst);
            self.host.hide_window(window);
            cx.stop_propagation();
        }
    }

    pub(super) fn handle_right_mouse_down(
        &mut self,
        ev: &MouseDownEvent,
        cx: &mut Context<Self>,
    ) {
        if self.bridge.is_manual_search_open() {
            return;
        }
        let snap = self.bridge.read_snapshot();
        let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
        if let Some(PickerDown::Candidate(i)) = self.hit_at(x, y, &snap, false) {
            if let Some(entry) = snap
                .candidates
                .get(i)
                .filter(|e| e.source == "custom" && e.path.as_os_str().is_empty())
            {
                self.bridge
                    .push(DesktopCommand::DeleteCustomLyric(entry.id.clone()));
                cx.notify();
            }
        }
    }

    pub(super) fn handle_mouse_move(
        &mut self,
        ev: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
        self.cursor = Some((x, y));
        if self.panel_dragging || self.pressed_down.is_some() {
            self.press_gesture.update(x, y);
        }
        if self.text_drag && ev.dragging() {
            let input_r = manual_search_input_rect(self.panel_rect());
            self.bridge.with_manual_search_mut(|ms| {
                let idx = ms
                    .field
                    .hit_char_index(window, input_r.x, input_r.w, 10.0, 12.0, 12.0, false, x);
                ms.field.extend_selection(idx);
            });
        }
        cx.notify();
    }

    pub(super) fn handle_scroll(
        &mut self,
        ev: &ScrollEvent,
        max_scroll_px: f32,
        max_ms_scroll_px: f32,
        cx: &mut Context<Self>,
    ) {
        let dy = match ev.delta {
            ScrollDelta::Lines(p) => p.y * VERSION_ROW * 0.85,
            ScrollDelta::Pixels(p) => f32::from(p.y),
        };
        if self.bridge.is_manual_search_open() {
            let next = ((self.ms_scroll_spring.target() as f32) - dy).clamp(0.0, max_ms_scroll_px);
            self.ms_scroll_spring.set_target_position(next as f64);
        } else {
            let next = ((self.scroll_spring.target() as f32) - dy).clamp(0.0, max_scroll_px);
            self.scroll_spring.set_target_position(next as f64);
        }
        cx.notify();
    }

    pub(super) fn handle_left_mouse_down(
        &mut self,
        ev: &MouseDownEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
        self.cursor = Some((x, y));
        let snap = self.bridge.read_snapshot();
        let cur_ms_open = self.bridge.is_manual_search_open();
        let hit = self.hit_at(x, y, &snap, cur_ms_open);
        if cur_ms_open {
            if hit == Some(PickerDown::ManualInput) {
                window.focus(&self.host.focus, cx);
                let input_r = manual_search_input_rect(self.panel_rect());
                let shift = ev.modifiers.shift;
                let mut started_drag = false;
                self.bridge.with_manual_search_mut(|ms| {
                    ms.focused = true;
                    if ms.prefill_untouched {
                        ms.field.clear();
                        ms.prefill_untouched = false;
                    } else {
                        let idx = ms.field.hit_char_index(
                            window, input_r.x, input_r.w, 10.0, 12.0, 12.0, false, x,
                        );
                        if shift {
                            ms.field.extend_selection(idx);
                        } else {
                            ms.field.set_cursor(idx);
                        }
                        started_drag = true;
                    }
                });
                self.text_drag = started_drag;
                self.pressed_down = Some(PickerDown::ManualInput);
                self.press_gesture.begin(x, y);
                cx.notify();
                return;
            }
            if !matches!(hit, Some(PickerDown::ManualSubmit)) {
                self.bridge.with_manual_search_mut(|ms| ms.focused = false);
            }
        }
        if let Some(h) = hit {
            self.pressed_candidate = if let PickerDown::Candidate(i) = h {
                snap.candidates
                    .get(i)
                    .map(|r| (r.source.clone(), r.id.clone(), r.candidate_index))
            } else {
                None
            };
            self.pressed_smart_key = if let PickerDown::Smart(i) = h {
                snap.candidates
                    .get(i)
                    .map(|r| r.smart_translation_key.clone())
                    .filter(|k| !k.is_empty())
            } else {
                None
            };
            self.pressed_ms_candidate = if let PickerDown::ManualCandidate(i) = h {
                snap.manual_search_entries
                    .get(i)
                    .map(|r| (r.source.clone(), r.id.clone()))
            } else {
                None
            };
            self.pressed_down = Some(h);
            self.press_gesture.begin(x, y);
            cx.notify();
            return;
        }
        if self.card_rect.contains(x, y) {
            self.panel_dragging = true;
            self.press_gesture.begin(x, y);
        }
        cx.notify();
    }

    pub(super) fn handle_left_mouse_up(
        &mut self,
        ev: &MouseUpEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
        let dragged = self.press_gesture.dragged();
        self.press_gesture.cancel();
        self.panel_dragging = false;
        self.text_drag = false;
        let down = self.pressed_down.take();
        let pressed_cand = self.pressed_candidate.take();
        let pressed_smart = self.pressed_smart_key.take();
        let pressed_ms = self.pressed_ms_candidate.take();
        if dragged || down == Some(PickerDown::ManualInput) {
            cx.notify();
            return;
        }
        let snap = self.bridge.read_snapshot();
        let cur_ms_open = self.bridge.is_manual_search_open();
        let cur_hit = self.hit_at(x, y, &snap, cur_ms_open);
        if down.is_none() || cur_hit != down {
            cx.notify();
            return;
        }
        match down {
            Some(PickerDown::Search) => {
                self.open_manual_search_page(window, cx);
            }
            Some(PickerDown::Import) => {
                self.keep_open_for_dialog = true;
                self.bridge.push(DesktopCommand::ImportLyrics);
            }
            Some(PickerDown::Refresh) => {
                self.refresh_fb.trigger_hop(1.8);
                self.refresh_spinning = true;
                self.bridge.push(DesktopCommand::RefreshLyrics);
            }
            Some(PickerDown::PickFolder) => {
                self.keep_open_for_dialog = true;
                self.bridge.push(DesktopCommand::PickLyricsFolder);
            }
            Some(PickerDown::Smart(i)) => {
                let key = pressed_smart.unwrap_or_else(|| {
                    snap.candidates
                        .get(i)
                        .map(|r| r.smart_translation_key.clone())
                        .unwrap_or_default()
                });
                self.bridge.push(DesktopCommand::ToggleSmartTranslation {
                    key,
                    fallback_index: i,
                });
            }
            Some(PickerDown::Candidate(i)) => {
                if let Some((source, id, candidate_index)) = pressed_cand.or_else(|| {
                    snap.candidates
                        .get(i)
                        .map(|r| (r.source.clone(), r.id.clone(), r.candidate_index))
                }) {
                    self.bridge.push(DesktopCommand::PickCandidate {
                        source,
                        id,
                        candidate_index,
                        fallback_index: i,
                    });
                }
            }
            Some(PickerDown::ManualBack) => {
                self.close_manual_search_page(window, cx);
            }
            Some(PickerDown::ManualSubmit) => {
                self.submit_manual_search();
            }
            Some(PickerDown::ManualCandidate(i)) => {
                let (source, id) = pressed_ms.unwrap_or_else(|| {
                    snap.manual_search_entries
                        .get(i)
                        .map(|r| (r.source.clone(), r.id.clone()))
                        .unwrap_or_default()
                });
                self.bridge.push(DesktopCommand::PickManualSearchCandidate {
                    source,
                    id,
                    fallback_index: i,
                });
                self.bridge
                    .reset_manual_search_ui_if_owned(self.target.owner());
                if self.target.owner() == PickerOwner::Desktop {
                    self.bridge.picker_popover_open.store(false, Ordering::SeqCst);
                }
                self.target.dispatch_close(&self.bridge, window, cx);
            }
            Some(PickerDown::ManualInput) | None => {}
        }
        cx.notify();
    }
}
