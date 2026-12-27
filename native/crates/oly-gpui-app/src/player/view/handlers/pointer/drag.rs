//! Active pointer drag state machine (portrait window drag handoff, sliders, lenses, reorder).

use super::super::super::*;

impl PlayerView {
    pub(in crate::player::view) fn on_drag(&mut self, x: f32, y: f32) {
        if let Some((origin_x, start_scroll, mut dragged)) = self.more_dock_strip_drag {
            let dx = x - origin_x;
            if !dragged && dx.abs() > 5.0 {
                dragged = true;
                self.pressed = None;
                self.pressed_candidate = None;
            }
            if dragged {
                let next = (start_scroll - dx).clamp(0.0, self.more_dock_max_scroll_x);
                self.more_dock_scroll_x.set_position(next as f64);
                self.more_dock_scroll_x.set_target_position(next as f64);
                self.more_dock_strip_drag = Some((origin_x, start_scroll, true));
                return;
            }
            self.more_dock_strip_drag = Some((origin_x, start_scroll, false));
        }
        if let Some(mut drag) = self.portrait_drag {
            let dx = x - drag.origin_x;
            let dy = y - drag.origin_y;
            let travel = dx.hypot(dy);
            drag.max_travel = drag.max_travel.max(travel);
            if drag.wide_cover {
                if drag.axis == PortraitDragAxis::Undecided
                    && dx.abs() > 18.0
                    && dx.abs() > dy.abs() * 1.25
                {
                    drag.axis = PortraitDragAxis::HorizontalSwipe;
                }
                if drag.axis == PortraitDragAxis::HorizontalSwipe {
                    let damped = (dx * 0.55).clamp(-140.0, 140.0) as f64;
                    self.cover_swipe_spring.set_position(damped);
                    self.cover_swipe_spring.set_target_position(damped);
                }
                self.portrait_drag = Some(drag);
                return;
            }
            if travel > 5.0 {
                self.portrait_drag = None;
                self.cancel_press();
                if !self.last_fullscreen {
                    if let Some(hwnd) = self.main_hwnd {
                        oly_ui::win32_window::start_window_drag(hwnd);
                    }
                }
                return;
            }
            self.portrait_drag = Some(drag);
            return;
        }
        if let Some(key) = self.active_switch_rubber {
            if let Some((_, r)) = self.switch_rubbers.iter_mut().find(|(h, _)| *h == key) {
                r.update(x, y);
            }
            return;
        }
        if let Some(mut cur_idx) = self.source_reorder_drag {
            if let Some(panel_rect) = self.panel_bounds.last().copied() {
                let source_rows: Vec<(usize, Box4)> = self
                    .settings
                    .rows(panel_rect)
                    .into_iter()
                    .filter(|(_, item, _)| item.key.starts_with("lyrics.enabledSources."))
                    .map(|(i, _, r)| (i, r))
                    .collect();
                if let (Some(&(_, first_r)), Some(&(_, last_r))) =
                    (source_rows.first(), source_rows.last())
                {
                    let min_cy = first_r.centre().1 - 8.0;
                    let max_cy = last_r.centre().1 + 8.0;
                    let desired_cy = (y - self.settings.source_drag_grab_y).clamp(min_cy, max_cy);
                    if let Some(&(_, cur_r)) = source_rows.iter().find(|&&(i, _)| i == cur_idx) {
                        let mut drag_dy = desired_cy - cur_r.centre().1;
                        let stride = 40.0_f32;
                        let now = self.now_ms();
                        while drag_dy < -stride * 0.5 && cur_idx > 0 {
                            let next_idx = cur_idx - 1;
                            if self.settings.move_source_order(cur_idx, next_idx, now) {
                                cur_idx = next_idx;
                                self.source_reorder_drag = Some(cur_idx);
                                self.settings.source_drag = Some(cur_idx);
                                drag_dy += stride;
                            } else {
                                break;
                            }
                        }
                        while drag_dy > stride * 0.5 && cur_idx + 1 < source_rows.len() {
                            let next_idx = cur_idx + 1;
                            if self.settings.move_source_order(cur_idx, next_idx, now) {
                                cur_idx = next_idx;
                                self.source_reorder_drag = Some(cur_idx);
                                self.settings.source_drag = Some(cur_idx);
                                drag_dy -= stride;
                            } else {
                                break;
                            }
                        }
                        self.settings.source_drag_y = drag_dy;
                    }
                }
            }
            return;
        }
        if let Some((_, key, track, count)) = self.segmented_drag {
            self.settings.update_segmented_drag(key, x, track, count);
            return;
        }
        self.press_gesture.update(x,y);
        if matches!(self.pressed, Some(Hot::MenuMode(_))) {
            if let Some((tx, tw)) = self.menu_mode_track() {
                self.mode_lens.update_drag(x, tx, tw, 4, 1.0);
                let slot = self.mode_lens.slot_at(tx, tw, 4, x) as u8;
                self.pressed = Some(Hot::MenuMode(slot));
            }
            return;
        }
        if matches!(self.pressed, Some(Hot::WindowModeItem(_))) {
            if let Some((tx, tw)) = self.mode_bar_track() {
                self.mode_lens.update_drag(x, tx, tw, 3, 1.5);
                let slot = self.mode_lens.slot_at(tx, tw, 3, x) as u8;
                self.pressed = Some(Hot::WindowModeItem(slot));
            }
            return;
        }
        if matches!(self.pressed, Some(Hot::CoverQuickSeg(_))) {
            if let Some((tx, tw, cnt)) = self.cover_bar_track() {
                self.cover_lens.update_drag(x, tx, tw, cnt, 1.5);
                let slot = self.cover_lens.slot_at(tx, tw, cnt, x) as u8;
                self.pressed = Some(Hot::CoverQuickSeg(slot));
            }
            return;
        }
        if matches!(self.pressed, Some(Hot::SettingsPage(_))) {
            if let Some((vertical, origin, span)) = self.settings_page_axis() {
                let pos = if vertical { y } else { x };
                let count = self.settings.pages().len();
                self.settings.tab_lens.update_drag(pos, origin, span, count, 2.0);
                let slot = self.settings.tab_lens.slot_at(origin, span, count, pos);
                if self.settings.page != slot {
                    self.settings.set_page_drag(slot);
                }
                self.pressed = Some(Hot::SettingsPage(slot as u8));
            }
            return;
        }
        if let Some(grab) = self.dropdown_scroll_drag {
            if let Some(panel_r) = self.panel_bounds.last().copied() {
                if let Some(d) = self.settings.dropdown_layout(panel_r) {
                    if let Some((track, thumb, _)) = d.scrollbar_rects() {
                        let travel = (track.h - thumb.h).max(1.0);
                        let frac = ((y - grab - track.y) / travel).clamp(0.0, 1.0);
                        self.settings.set_choice_scroll(frac * d.max_scroll, d.max_scroll);
                    }
                }
            }
            return;
        }
        if matches!(self.pressed, Some(Hot::DropdownOption(_))) {
            if let Some(Hot::DropdownOption(opt_i)) = pointer_hit(&self.hot, &self.panel_bounds, x, y) {
                self.pressed = Some(Hot::DropdownOption(opt_i));
            }
            return;
        }
        if let Some(Hot::SettingSlider(index))=self.pressed {self.slide_setting(index,x);return;}
        if self.pressed == Some(Hot::Progress) {
            if let Some((_, r)) = self.hot.iter().find(|(h, _)| *h == Hot::Progress) {
                let f = ((x - r.x) / r.w.max(1.0)).clamp(0.0, 1.0) as f64;
                let target = f * self.duration_ms;
                if self.source == Source::Live {
                    if self.can_seek_live() {
                        self.seek_preview_ms = Some(target);
                    }
                } else {
                    self.position_ms = target;
                    self.pending_seek = true;
                }
            }
            return;
        }
        if let Some((origin_y, origin_offset)) = self.drag_thumb {
            let now = self.now_ms();
            self.browse_idle_ms = now;
            self.lyric_note_pointer_activity(now);
            // The track is vertical, so the gesture is too: one pixel of thumb
            // travel covers `span / track` pixels of document. Dragging the
            // thumb *down* moves towards later content, which the engine stores
            // as a decreasing offset.
            let (_, min_off, max_off) = self.lyric_scroll_metrics();
            let span = (max_off - min_off).max(1.0);
            let travel = (self.chrome.scroll_track.h - self.chrome.scroll_thumb.h).max(1.0) as f64;
            let factor = span / travel;
            let dy = (y - origin_y) as f64;
            self.lyric_scroll_to(origin_offset - dy * factor);
        }
        if self.pressed == Some(Hot::VolumeTrack) {
            if let Some((_, r)) = self.hot.iter().find(|(h, _)| *h == Hot::VolumeTrack) {
                let f = ((x - r.x) / r.w.max(1.0)).clamp(0.0, 1.0) as f64;
                let value = SLIDER_MIN + f * (SLIDER_MAX - SLIDER_MIN);
                if let Some(write) = self.volume.on_slide(value, self.now_ms()) {
                    self.send_volume_write(write);
                }
            }
        }
        if let Some((gx, gy, start)) = self.settings_sheet_drag {
            self.settings_sheet_offset = [start[0] + (x - gx), start[1] + (y - gy)];
            return;
        }
    }
}
