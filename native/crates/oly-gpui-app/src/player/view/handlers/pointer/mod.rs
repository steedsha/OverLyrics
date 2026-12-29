//! Pointer press/release lifecycle (on_down, on_up, cancel_press) and cover-swipe threshold.

mod activate;
mod drag;

use super::super::*;

impl PlayerView {
    pub(in crate::player::view) fn on_down(&mut self, x: f32, y: f32, _active: bool) {
        self.cursor = Some((x, y));
        if self.settings.open {
            if let Some(modal) = self.settings.modal.clone() {
                let panel_r = self.panel_bounds.last().copied().unwrap_or(Box4::new(0.0, 0.0, 540.0, 440.0));
                let (box_r, f1, f2, cancel, save) = Settings::modal_rects(panel_r, &modal);
                if cancel.contains(x, y) {
                    self.pressed = Some(Hot::ModalCancel);
                    self.press_gesture.begin(x, y);
                } else if save.w > 0.0 && save.contains(x, y) {
                    self.pressed = Some(Hot::ModalSave);
                    self.press_gesture.begin(x, y);
                } else if f1.contains(x, y) || f2.is_some_and(|r| r.contains(x, y)) || !box_r.contains(x, y) {
                    self.settings.handle_modal_click(x, y, panel_r, [0.0, 0.0], self.now_ms());
                }
                return;
            }
        }
        let hit = pointer_hit(&self.hot,&self.panel_bounds,x,y);
        if self.cover_bar_open
            && !matches!(hit, Some(Hot::CoverQuickSeg(_) | Hot::CoverQuickMotion))
            && !self.cover_bar_rect.is_some_and(|r| r.contains(x, y))
        {
            self.cover_bar_open = false;
            // Dismissing the cover quick-bar via an outside click must not also trigger
            // portrait cover morphing, cover swipe, or an unintended lyric row seek.
            if hit.is_none()
                || matches!(
                    hit,
                    Some(
                        Hot::PortraitCover
                            | Hot::PortraitLyricPeek
                            | Hot::WideCover
                            | Hot::LyricRow(_)
                    )
                )
            {
                return;
            }
        }
        if self.mode_bar_open
            && !matches!(
                hit,
                Some(
                    Hot::WindowModeToggle
                        | Hot::WindowModeItem(_)
                        | Hot::WindowModeDesktop
                        | Hot::WindowModeWallpaper
                )
            )
        {
            self.mode_bar_open = false;
        }
        let editing_same = if let Some(Hot::SettingChoice(i))=hit {
            self.settings.items().get(i as usize).is_some_and(|item|Some(item.key)==self.settings.editing_key && matches!(item.control,Control::Text{..}))
        } else {false};
        if self.settings.editing_key.is_some() && !editing_same {self.settings.finish_edit(self.now_ms(),true);}
        if let Some(Hot::SettingChoice(i)) = hit {
            if !editing_same
                && self
                    .settings
                    .items()
                    .get(i as usize)
                    .is_some_and(|item| matches!(item.control, Control::Text { .. }))
            {
                self.settings.begin_edit(i as usize);
            }
        }
        self.pressed_candidate=if let Some(Hot::Candidate(i))=hit{self.candidates().get(i).map(|r|(r.source.clone(),r.id.clone(),r.candidate_index))}else{None};
        if self.manual_search.focused && !matches!(hit, Some(Hot::ManualSearchInput | Hot::ManualSearchSubmit)) {
            self.manual_search.focused = false;
        }
        self.pressed = hit;
        self.press_gesture.begin(x,y);
        self.cursor=Some((x,y));
        if self.settings.open_choice.is_some() {
            let scrollbar_hit = self.panel_bounds.last().and_then(|panel_r| {
                self.settings.dropdown_layout(*panel_r).and_then(|d| {
                    let (track, thumb, track_hit) = d.scrollbar_rects()?;
                    track_hit.contains(x, y).then_some((track, thumb, d.max_scroll))
                })
            });
            if let Some((track, thumb, max_scroll)) = scrollbar_hit {
                let travel = (track.h - thumb.h).max(1.0);
                let grab = if y >= thumb.y && y <= thumb.bottom() {
                    y - thumb.y
                } else {
                    let next_top = (y - thumb.h * 0.5).clamp(track.y, track.bottom() - thumb.h);
                    let frac = ((next_top - track.y) / travel).clamp(0.0, 1.0);
                    self.settings.set_choice_scroll(frac * max_scroll, max_scroll);
                    thumb.h * 0.5
                };
                self.dropdown_scroll_drag = Some(grab);
                self.pressed = None;
                return;
            }
        }
        if self.settings.open_choice.is_some()
            && !matches!(hit, Some(Hot::DropdownOption(_) | Hot::SettingChoice(_)))
        {
            let in_dropdown = self.panel_bounds.last().is_some_and(|panel_r| {
                self.settings
                    .dropdown_layout(*panel_r)
                    .is_some_and(|d| d.rect.contains(x, y))
            });
            if in_dropdown {
                self.pressed = None;
                return;
            }
            self.settings.close_choice();
        }
        if let Some(h @ Hot::SmartTranslation(_)) = hit {
            self.begin_switch_rubber(h, x, y);
            return;
        }
        if let Some(Hot::SettingChoice(index)) = hit {
            if let Some((_, item, row)) = self.panel_bounds.last().and_then(|r| self.settings.rows(*r).into_iter().find(|(i, _, _)| *i == index as usize)) {
                let is_source_row = item.key.starts_with("lyrics.enabledSources.");
                if matches!(item.control, Control::Switch) {
                    let track = if is_source_row {
                        Settings::source_switch_track(row)
                    } else {
                        oly_ui::details::switch_track(row)
                    };
                    if is_source_row && !track.contains(x, y) {
                        self.source_reorder_drag = Some(index as usize);
                        self.settings.source_drag = Some(index as usize);
                        self.settings.source_drag_grab_y = y - row.centre().1;
                        self.settings.source_drag_y = 0.0;
                        return;
                    }
                    self.begin_switch_rubber(Hot::SettingChoice(index), x, y);
                    return;
                }
                if let Control::Segmented(options) = item.control {
                    if !Settings::is_visual_card_key(item.key) {
                        let seg_track = Settings::segmented_track_rect(row, options.len());
                        if seg_track.contains(x, y) {
                            self.segmented_drag = Some((index as usize, item.key, seg_track, options.len()));
                            self.settings.begin_segmented_drag(item.key, x, seg_track, options.len());
                            return;
                        }
                    }
                }
            }
        }
        if matches!(hit, Some(Hot::MenuMode(_))) {
            self.staged_mode = None;
            if let Some((tx, tw)) = self.menu_mode_track() {
                self.mode_lens.update_drag(x, tx, tw, 4, 1.0);
            }
            return;
        }
        if matches!(hit, Some(Hot::WindowModeItem(_))) {
            if let Some((tx, tw)) = self.mode_bar_track() {
                self.mode_lens.update_drag(x, tx, tw, 3, 1.5);
            }
            return;
        }
        if matches!(hit, Some(Hot::CoverQuickSeg(_))) {
            if let Some((tx, tw, cnt)) = self.cover_bar_track() {
                self.cover_lens.update_drag(x, tx, tw, cnt, 1.5);
            }
            return;
        }
        if matches!(hit, Some(Hot::SettingsPage(_))) {
            if let Some((vertical, origin, span)) = self.settings_page_axis() {
                let pos = if vertical { y } else { x };
                self.settings.tab_lens.update_drag(pos, origin, span, self.settings.pages().len(), 2.0);
            }
            return;
        }
        if self.settings_host.is_none()
            && self.settings.open
            && hit.is_none()
            && self.settings.modal.is_none()
            && self.settings.open_choice.is_none()
        {
            if let Some(panel_r) = self.panel_bounds.last().copied() {
                if panel_r.contains(x, y) && y <= panel_r.y + 48.0 {
                    self.settings_sheet_drag = Some((x, y, self.settings_sheet_offset));
                    return;
                }
            }
        }
        if matches!(hit, Some(Hot::SyncMinus | Hot::SyncPlus)) {
            let dir = if hit == Some(Hot::SyncPlus) { 1 } else { -1 };
            self.sync_repeat.begin(dir, self.now_ms(), oly_ui::win32_window::is_shift_down());
        }
        if let Some(Hot::SettingSlider(index)) = hit {
            let now = self.now_ms();
            let double_clicked = self
                .slider_last_click
                .is_some_and(|(prev_i, prev_t)| prev_i == index && now - prev_t <= 360.0);
            if double_clicked {
                self.slider_last_click = None;
                self.slider_fine_anchor = None;
                self.pressed = None;
                if self.settings.reset_slider_to_default(index as usize, now).is_some() {
                    self.sync_profile_display();
                }
                return;
            }
            self.slider_last_click = Some((index, now));
            self.slider_fine_anchor = None;
        }
        if matches!(hit, Some(Hot::PortraitCover | Hot::PortraitLyricPeek | Hot::WideCover)) {
            let from_peek = hit == Some(Hot::PortraitLyricPeek);
            let wide_cover = hit == Some(Hot::WideCover);
            let cover_w = self.last_cover_rect.w.max(200.0);
            self.portrait_drag = Some(PortraitDrag {
                origin_x: x,
                origin_y: y,
                down_ms: self.now_ms(),
                max_travel: 0.0,
                cover_w,
                axis: PortraitDragAxis::Undecided,
                from_peek,
                wide_cover,
            });
            return;
        }
        if self.tool.panels().more_open
            && !self.picker_open
            && self.more_dock_max_scroll_x > 0.5
            && !matches!(hit, Some(Hot::MoreDockScrollPrev | Hot::MoreDockScrollNext))
            && self.more_dock_strip_rect.is_some_and(|r| r.contains(x, y))
        {
            self.more_dock_strip_drag =
                Some((x, self.more_dock_scroll_x.position() as f32, false));
        }
        if hit.is_none() || matches!(hit,Some(Hot::Progress | Hot::VolumeTrack | Hot::Thumb | Hot::SettingSlider(_))) {self.activate(hit,x,y);}
    }
    pub(in crate::player::view) fn on_up(&mut self,x:f32,y:f32) {
        if let Some(drag) = self.portrait_drag.take() {
            let dx = x - drag.origin_x;
            let dy = y - drag.origin_y;
            match drag.axis {
                PortraitDragAxis::HorizontalSwipe => {
                    if let Some(is_next) = evaluate_cover_swipe_release(dx, drag.cover_w) {
                        self.dispatch_cover_swipe_skip(is_next);
                    }
                    self.cover_swipe_spring.set_target_position(0.0);
                }
                PortraitDragAxis::Undecided => {
                    let held_ms = self.now_ms() - drag.down_ms;
                    let travel = drag.max_travel.max(dx.hypot(dy));
                    let clean_tap = travel <= 6.0 && held_ms <= 360.0;
                    if clean_tap {
                        if drag.from_peek {
                            self.set_portrait_record_state(false);
                        } else if !drag.wide_cover && self.tool.mode() == Some(Mode::Lyrics) {
                            self.toggle_portrait_record_state();
                        }
                    }
                }
            }
            self.cancel_press();
            return;
        }
        if self.dropdown_scroll_drag.take().is_some() {
            self.cancel_press();
            return;
        }
        if let Some(key) = self.active_switch_rubber.take() {
            let was_click = self
                .switch_rubbers
                .iter_mut()
                .find(|(h, _)| *h == key)
                .is_none_or(|(_, r)| {
                    r.update(x, y);
                    r.release()
                });
            self.cancel_press();
            if was_click {
                self.activate(Some(key), x, y);
            }
            return;
        }
        if self.source_reorder_drag.take().is_some() {
            self.settings.finish_source_drag();
            self.cancel_press();
            return;
        }
        if let Some((index, _, track, count)) = self.segmented_drag.take() {
            if self.settings.finish_segmented_drag(index, x, track, count, self.now_ms()) {
                self.sync_profile_display();
            }
            self.cancel_press();
            return;
        }
        if let Some((_, _, dragged)) = self.more_dock_strip_drag.take() {
            if dragged {
                self.cancel_press();
                return;
            }
        }
        self.press_gesture.update(x,y);
        let hit=self.pressed;
        if let Some(Hot::MenuMode(initial)) = hit {
            let slot = if let Some((tx, tw)) = self.menu_mode_track() {
                self.mode_lens.slot_at_release(tx, tw, 4, x) as u8
            } else {
                initial
            };
            self.mode_lens.end_drag();
            self.staged_mode = Some(slot);
            self.cancel_press();
            return;
        }
        if let Some(Hot::WindowModeItem(initial)) = hit {
            let slot = if let Some((tx, tw)) = self.mode_bar_track() {
                self.mode_lens.slot_at_release(tx, tw, 3, x) as u8
            } else {
                initial
            };
            self.mode_lens.end_drag();
            self.activate(Some(Hot::WindowModeItem(slot)), x, y);
            self.cancel_press();
            return;
        }
        if let Some(Hot::CoverQuickSeg(initial)) = hit {
            let slot = if let Some((tx, tw, cnt)) = self.cover_bar_track() {
                self.cover_lens.slot_at_release(tx, tw, cnt, x) as u8
            } else {
                initial
            };
            self.cover_lens.end_drag();
            self.activate(Some(Hot::CoverQuickSeg(slot)), x, y);
            self.cancel_press();
            return;
        }
        if let Some(Hot::SettingsPage(initial)) = hit {
            let page = if let Some((vertical, origin, span)) = self.settings_page_axis() {
                let pos = if vertical { y } else { x };
                self.settings.tab_lens.slot_at(origin, span, self.settings.pages().len(), pos)
            } else {
                initial as usize
            };
            self.settings.tab_lens.end_drag();
            self.settings.finish_edit(self.now_ms(), true);
            self.settings.set_page(page);
            self.cancel_press();
            return;
        }
        if matches!(hit, Some(Hot::DropdownOption(_))) {
            if let Some(Hot::DropdownOption(opt_i)) = pointer_hit(&self.hot, &self.panel_bounds, x, y) {
                self.activate(Some(Hot::DropdownOption(opt_i)), x, y);
            }
            self.cancel_press();
            return;
        }
        let same=hit.is_some()&&pointer_hit(&self.hot,&self.panel_bounds,x,y)==hit;
        let click=self.press_gesture.release(same);
        if matches!(hit, Some(Hot::SyncMinus | Hot::SyncPlus)) {
            let dir = if hit == Some(Hot::SyncPlus) { 1 } else { -1 };
            let step = self.sync_repeat.finish_click(dir, oly_ui::win32_window::is_shift_down());
            if click && step != 0 {
                self.nudge_sync(step as i64 * 200);
            }
        } else if click&&!matches!(hit,Some(Hot::Progress | Hot::VolumeTrack | Hot::Thumb | Hot::SettingSlider(_))) {self.activate(hit,x,y);}
        if self.source == Source::Live && hit == Some(Hot::Progress) {
            let target = self
                .hot
                .iter()
                .find(|(h, _)| *h == Hot::Progress)
                .map(|(_, r)| ((x - r.x) / r.w.max(1.0)).clamp(0.0, 1.0) as f64 * self.duration_ms)
                .or(self.seek_preview_ms);
            self.seek_preview_ms = None;
            if let Some(target_ms) = target {
                self.live_seek(target_ms);
            }
        }
        self.cancel_press();
    }
    pub(in crate::player::view) fn cancel_press(&mut self) {
        self.seek_preview_ms=None;
        self.pressed_candidate=None;
        self.settings_sheet_drag=None;
        self.text_drag=None;
        if let Some(key) = self.active_switch_rubber.take() {
            if let Some((_, r)) = self.switch_rubbers.iter_mut().find(|(h, _)| *h == key) {
                r.cancel();
            }
        }
        self.settings.switch_preview=None;
        self.source_reorder_drag=None;self.settings.source_drag=None;
        self.segmented_drag=None;self.settings.cancel_segmented_drag();
        self.pressed=None;
        self.slider_fine_anchor = None;
        self.sync_repeat.cancel();
        self.press_gesture.cancel();
        self.drag_thumb=None;
        self.dropdown_scroll_drag = None;
        self.portrait_drag = None;
        self.more_dock_strip_drag = None;
        self.cover_swipe_spring.set_target_position(0.0);
        self.lyric_set_thumb_held(false, self.now_ms());
        self.mode_lens.end_drag();
        self.cover_lens.end_drag();
        self.settings.tab_lens.end_drag();
    }
    pub(in crate::player::view) fn click_at(&mut self,x:f32,y:f32) {self.on_down(x,y,true);self.on_up(x,y);}
}


/// Evaluates a horizontal cover swipe release delta (logical px) relative to cover width:
/// `Some(true)` = Next track (swiped left), `Some(false)` = Prev track (swiped right),
/// `None` = below threshold (snap back).
pub(in crate::player::view) fn evaluate_cover_swipe_release(dx: f32, cover_w: f32) -> Option<bool> {
    let threshold = (cover_w * 0.34).clamp(112.0, 145.0);
    if dx <= -threshold {
        Some(true)
    } else if dx >= threshold {
        Some(false)
    } else {
        None
    }
}

#[cfg(test)]
mod portrait_gesture_tests {
    use super::evaluate_cover_swipe_release;

    #[test]
    fn cover_swipe_threshold_distinguishes_left_right_and_deadzone() {
        assert_eq!(evaluate_cover_swipe_release(0.0, 340.0), None);
        assert_eq!(evaluate_cover_swipe_release(-115.0, 340.0), None);
        assert_eq!(evaluate_cover_swipe_release(115.0, 340.0), None);
        assert_eq!(evaluate_cover_swipe_release(-116.0, 340.0), Some(true));
        assert_eq!(evaluate_cover_swipe_release(116.0, 340.0), Some(false));
        assert_eq!(evaluate_cover_swipe_release(-144.0, 500.0), None);
        assert_eq!(evaluate_cover_swipe_release(-146.0, 500.0), Some(true));
    }
}
