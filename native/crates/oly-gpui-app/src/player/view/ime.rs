use super::*;

impl gpui_kit::EntityInputHandler for PlayerView {
    fn accepts_text_input(&self, _window: &mut Window, _cx: &mut Context<Self>) -> bool {
        (self.settings.open && self.settings.active_text_field().is_some())
            || (self.picker_open
                && self.picker_kind == PickerKind::Lyrics
                && self.manual_search_open
                && self.manual_search_focused)
    }

    fn text_for_range(
        &mut self,
        range: std::ops::Range<usize>,
        adjusted_range: &mut Option<std::ops::Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let field = if self.manual_search_input_active() {
            &self.manual_search_field
        } else {
            self.settings.active_text_field()?
        };
        let (text, adj) = field.text_for_utf16_range(range);
        *adjusted_range = Some(adj);
        Some(text)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<gpui_kit::UTF16Selection> {
        let field = if self.manual_search_input_active() {
            &self.manual_search_field
        } else {
            self.settings.active_text_field()?
        };
        Some(gpui_kit::UTF16Selection {
            range: field.selected_utf16_range(),
            reversed: field.head < field.anchor,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<std::ops::Range<usize>> {
        if self.manual_search_input_active() {
            self.manual_search_field.marked_utf16_range()
        } else {
            self.settings.active_text_field()?.marked_utf16_range()
        }
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if self.manual_search_input_active() {
            self.manual_search_field.unmark();
            cx.notify();
        } else if let Some(field) = self.settings.active_text_field_mut() {
            field.unmark();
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
            self.manual_search_prefill_untouched = false;
            self.manual_search_field.replace_text_in_utf16_range(range, text);
            cx.notify();
        } else if let Some(field) = self.settings.active_text_field_mut() {
            field.replace_text_in_utf16_range(range, text);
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
            self.manual_search_prefill_untouched = false;
            self.manual_search_field
                .replace_and_mark_text_in_utf16_range(range, new_text, new_selected_range);
            cx.notify();
        } else if let Some(field) = self.settings.active_text_field_mut() {
            field.replace_and_mark_text_in_utf16_range(range, new_text, new_selected_range);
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
            if let Some((_, r)) = self.hot.iter().find(|(h, _)| *h == Hot::ManualSearchInput) {
                return Some(gpui_kit::Bounds {
                    origin: point(px(r.x + 12.0), px(r.y + 4.0)),
                    size: gpui_kit::size(px(2.0), px((r.h - 8.0).max(4.0))),
                });
            }
        }
        let panel_r = self
            .panel_bounds
            .last()
            .copied()
            .unwrap_or(Box4::new(0.0, 0.0, 540.0, 440.0));
        if let Some((r, _)) = self.settings.active_text_rect(panel_r) {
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
