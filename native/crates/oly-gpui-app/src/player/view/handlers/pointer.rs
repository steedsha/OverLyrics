//! Pointer press, release, drag, and button/row activation handlers.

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
        if self.manual_search_focused && !matches!(hit, Some(Hot::ManualSearchInput | Hot::ManualSearchSubmit)) {
            self.manual_search_focused = false;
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
        if let Some(h @ (Hot::CoverSwitch(_) | Hot::SmartTranslation(_))) = hit {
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
                    let seg_track = Settings::segmented_track_rect(row, options.len());
                    if seg_track.contains(x, y) {
                        self.segmented_drag = Some((index as usize, item.key, seg_track, options.len()));
                        self.settings.begin_segmented_drag(item.key, x, seg_track, options.len());
                        return;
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
        if hit.is_none() || matches!(hit,Some(Hot::Progress | Hot::VolumeTrack | Hot::Thumb | Hot::SettingSlider(_))) {self.activate(hit,x,y);}
    }
    pub(in crate::player::view) fn on_up(&mut self,x:f32,y:f32) {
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
        self.lyric_set_thumb_held(false, self.now_ms());
        self.mode_lens.end_drag();
        self.settings.tab_lens.end_drag();
    }
    pub(in crate::player::view) fn click_at(&mut self,x:f32,y:f32) {self.on_down(x,y,true);self.on_up(x,y);}
    pub(in crate::player::view) fn activate(&mut self,hit:Option<Hot>,x:f32,y:f32) {
        if self.source == Source::Live {
            use oly_platform_win::smtc::control::Action;
            match hit {
                Some(Hot::Play) => { self.live_toggle(); return; }
                Some(Hot::Prev) => { self.live_action(Action::Prev); return; }
                Some(Hot::Next) => { self.live_action(Action::Next); return; }
                _ => {}
            }
        }
        match hit {
            Some(Hot::Play) => {
                self.playing = !self.playing;
            }
            Some(Hot::Prev) => {
                self.position_ms = (self.position_ms - 5000.0).max(0.0);
                self.pending_seek = true;
            }
            Some(Hot::Next) => {
                self.position_ms = (self.position_ms + 5000.0).min(self.duration_ms.max(0.0));
                self.pending_seek = true;
            }
            Some(Hot::More) => {
                let _open = self.tool.toggle_more();
                self.picker_open = false;
                self.picker_locked = false;
                self.close_manual_search_page();
                self.close_volume_panel();
                self.settings.close_choice();
                self.settings.open=false;
                if let Some((_, fb)) = self.feedback.iter_mut().find(|(h, _)| *h == Hot::More) {
                    fb.trigger_hop(1.3);
                }
            }
            Some(Hot::TranslateToggle) => {
                if self.has_any_translation() {
                    self.change_setting(
                        "showTranslation",
                        serde_json::Value::Bool(!self.display.show_translation),
                    );
                    if let Some((_, fb)) = self.feedback.iter_mut().find(|(h, _)| *h == Hot::TranslateToggle) {
                        fb.trigger_hop(1.3);
                    }
                }
            }
            Some(Hot::LyricsToggle) => {
                if self.lyrics_hidden() {
                    self.lyrics_user_hidden = false;
                    if self.lyrics_auto_hidden {
                        self.lyrics_user_force_shown = true;
                    }
                } else if self.lyrics_auto_hidden && self.lyrics_user_force_shown {
                    self.lyrics_user_force_shown = false;
                } else {
                    self.lyrics_user_force_shown = false;
                    self.lyrics_user_hidden = true;
                }
                if let Some((_, fb)) = self.feedback.iter_mut().find(|(h, _)| *h == Hot::LyricsToggle) {
                    fb.trigger_hop(1.3);
                }
            }
            Some(Hot::Fold)=>{self.pending_mode=Some(if self.tool.mode()==Some(Mode::Mini){1}else{0});}
            Some(Hot::Volume) => {
                self.settings.close_choice();
                self.settings.open=false;
                self.picker_open = false;
                let open = self.tool.toggle_volume();
                self.tool.set_more_open(false);
                if open {
                    if self.source == Source::Live {
                        self.open_live_volume(self.now_ms());
                    } else {
                        self.volume = VolumePanel::open("", Some(self.volume.value()), VolumeSource::Internal);
                        self.volume.on_read(Some(self.volume.value()), VolumeSource::Internal);
                    }
                } else {
                    self.close_volume_panel();
                }
                if let Some((_, fb)) = self.feedback.iter_mut().find(|(h, _)| *h == Hot::Volume) {
                    fb.trigger_hop(1.3);
                }
            }
            Some(Hot::Progress) => {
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
            }
            Some(Hot::Thumb) => {
                let now = self.now_ms();
                self.drag_thumb = Some((y, self.lyric_scroll_metrics().0));
                self.lyric_set_thumb_held(true, now);
            }
            Some(Hot::SyncMinus)=>self.nudge_sync(-200),
            Some(Hot::SyncPlus)=>self.nudge_sync(200),
            Some(Hot::LyricRow(idx)) => {
                if let Some(start_ms) = self.lyric_row_start_ms(idx) {
                    if self.source == Source::Live && !self.can_seek_live() {
                        self.show_toast("当前播放器不支持歌词跳转");
                        return;
                    }
                    let offset_ms = self.player_base_offset_ms() + self.sync.offset_ms() as f64;
                    let target_ms = (start_ms - offset_ms).clamp(0.0, self.duration_ms.max(0.0));
                    let dispatched = if self.source == Source::Live {
                        self.live_seek(target_ms)
                    } else {
                        self.position_ms = target_ms;
                        self.pending_seek = true;
                        self.lyric_prepare_smooth_seek();
                        true
                    };
                    if !dispatched && self.source == Source::Live {
                        self.show_toast("当前播放器不支持歌词跳转");
                    }
                }
            }
            Some(Hot::MenuMode(mode))=>{self.pending_mode=Some(mode);},
            Some(Hot::MoreRow(1)) => {
                if self.picker_open && self.picker_kind == PickerKind::Lyrics && self.picker_locked {
                    self.picker_open = false;
                    self.picker_locked = false;
                    self.close_manual_search_page();
                } else {
                    self.picker_kind = PickerKind::Lyrics;
                    self.picker_locked = true;
                    self.close_manual_search_page();
                    self.picker_scroll_spring.set_position(0.0);
                    self.picker_scroll_spring.set_target_position(0.0);
                    self.picker_open = true;
                }
            }
            Some(Hot::MoreTile(idx)) => {
                if idx == 0 && self.settings_host.is_none() {
                    self.children.pending_desktop_lyrics = true;
                } else if idx == 1 && self.settings_host.is_none() {
                    if self.wp.active {
                        self.wp.pending_exit = true;
                    } else {
                        self.wp.pending_enter = true;
                    }
                }
                self.tool.set_more_open(false);
                self.picker_open = false;
                self.picker_locked = false;
                self.close_manual_search_page();
            }
            Some(Hot::MoreRow(i)) => {
                let show_cover = !matches!(self.tool.mode(), Some(Mode::Lyrics | Mode::Album));
                let show_wallpaper = self.settings_host.is_none()
                    && (self.tool.mode() == Some(Mode::Window) || self.last_fullscreen);
                let has_tiles = show_wallpaper
                    && self.hot.iter().any(|(h, _)| matches!(h, Hot::MoreTile(_)));
                let has_media = self.has_multiple_media_sessions();
                let mut cur = 2u8;
                let cover_idx = if show_cover {
                    let idx = cur;
                    cur += 1;
                    Some(idx)
                } else {
                    None
                };
                let desktop_idx = if !has_tiles {
                    let idx = cur;
                    cur += 1;
                    Some(idx)
                } else {
                    None
                };
                let wallpaper_idx = if show_wallpaper && !has_tiles {
                    let idx = cur;
                    cur += 1;
                    Some(idx)
                } else {
                    None
                };
                let media_idx = if has_media {
                    let idx = cur;
                    cur += 1;
                    Some(idx)
                } else {
                    None
                };
                let settings_idx = cur;
                if Some(i) == cover_idx {
                    if self.picker_open && self.picker_kind == PickerKind::Cover && self.picker_locked {
                        self.picker_open = false;
                        self.picker_locked = false;
                    } else {
                        self.picker_kind = PickerKind::Cover;
                        self.picker_locked = true;
                        self.close_manual_search_page();
                        self.picker_scroll_spring.set_position(0.0);
                        self.picker_scroll_spring.set_target_position(0.0);
                        self.picker_open = true;
                    }
                } else if Some(i) == desktop_idx && self.settings_host.is_none() {
                    self.children.pending_desktop_lyrics = true;
                    self.tool.set_more_open(false);
                    self.picker_open = false;
                    self.picker_locked = false;
                    self.close_manual_search_page();
                } else if Some(i) == wallpaper_idx {
                    if self.wp.active {
                        self.wp.pending_exit = true;
                    } else {
                        self.wp.pending_enter = true;
                    }
                    self.tool.set_more_open(false);
                    self.picker_open = false;
                    self.picker_locked = false;
                    self.close_manual_search_page();
                } else if Some(i) == media_idx {
                    self.picker_kind = PickerKind::Media;
                    self.picker_locked = true;
                    self.close_manual_search_page();
                    self.picker_scroll_spring.set_position(0.0);
                    self.picker_scroll_spring.set_target_position(0.0);
                    self.picker_open = true;
                } else if i == settings_idx {
                    self.settings.set_kind(settings::SettingsKind::Application);
                    self.settings.set_scroll_immediate(0.0);
                    self.settings.close_choice();
                    if matches!(self.tool.mode(),Some(Mode::Mini|Mode::Lyrics|Mode::Album)) && self.settings_host.is_none() {
                        self.settings.open = false;
                        self.children.pending_settings_window = Some(0);
                    } else {
                        self.settings_sheet_offset = [0.0, 0.0];
                        self.settings_sheet_drag = None;
                        self.settings.open = true;
                    }
                    self.tool.set_more_open(false);
                    self.picker_open = false;
                    self.picker_locked = false;
                    self.close_manual_search_page();
                }
            }
            Some(Hot::SettingsClose)=>{self.settings.finish_edit(self.now_ms(),true);self.settings.close_choice();self.settings.open=false;}
            Some(Hot::SettingsPage(page))=>{self.settings.finish_edit(self.now_ms(),true);self.settings.set_page(page as usize);}
            Some(Hot::SettingChoice(index))=>{
                if self.settings.items().get(index as usize).is_some_and(|item|Some(item.key)==self.settings.editing_key){return;}
                if self.settings.activate_row(index as usize, self.now_ms()) {
                    self.sync_profile_display();
                }
            }
            Some(Hot::DropdownOption(opt_i))=>{
                if self.settings.select_choice_option(opt_i as usize, self.now_ms()) {
                    self.sync_profile_display();
                }
            }
            Some(Hot::ModalCancel) => {
                self.settings.modal = None;
            }
            Some(Hot::ModalSave) => {
                self.settings.commit_modal(self.now_ms());
            }
            Some(Hot::SettingSlider(index))=>{self.slide_setting(index,x);}
            Some(Hot::WindowPin) => {
                self.always_on_top = !self.always_on_top;
                self.applied_always_on_top = None;
                let patch = serde_json::json!({ "window": { "alwaysOnTop": self.always_on_top } });
                if let Some(live) = self.live.as_ref() {
                    let _ = live.config.patch(patch.clone());
                }
                if let Some(obj) = self.settings.config.as_object_mut() {
                    let win_obj = obj
                        .entry("window")
                        .or_insert_with(|| serde_json::json!({}));
                    if let Some(w) = win_obj.as_object_mut() {
                        w.insert("alwaysOnTop".into(), serde_json::json!(self.always_on_top));
                    }
                }
            }
            Some(Hot::WindowMinimize) => {
                self.pending_minimize = true;
            }
            Some(Hot::WindowFullscreen) => {
                self.pending_mode = Some(if self.last_fullscreen { self.pre_fullscreen_mode } else { 3 });
            }
            Some(Hot::WindowClose) => {
                if self.settings_host.is_some() {
                    self.pending_quit = true;
                } else {
                    match self
                        .settings
                        .value("window.closeAction")
                        .as_str()
                        .unwrap_or("ask")
                    {
                        "minimize" => {
                            self.children.pending_minimize_to_tray = true;
                        }
                        "quit" => {
                            self.pending_quit = true;
                        }
                        _ => {
                            self.children.pending_close_dialog = true;
                        }
                    }
                }
            }

            Some(Hot::VolumeTrack) => {
                if let Some((_, r)) = self.hot.iter().find(|(h, _)| *h == Hot::VolumeTrack) {
                    let f = ((x - r.x) / r.w.max(1.0)).clamp(0.0, 1.0) as f64;
                    let value = SLIDER_MIN + f * (SLIDER_MAX - SLIDER_MIN);
                    if let Some(write) = self.volume.on_slide(value, self.now_ms()) {
                        self.send_volume_write(write);
                    }
                }
            }
            Some(Hot::CoverSwitch(i)) => {
                if i == 2 {
                    let next = if self.display.cover_layout == model::CoverLayout::Classic {
                        "fusion"
                    } else {
                        "classic"
                    };
                    self.change_setting("coverLayout", serde_json::json!(next));
                } else {
                    let setting_key = if i == 0 { "showCover" } else { "motionCover" };
                    let current_on = self.settings.value(setting_key).as_bool().unwrap_or(true);
                    let next = !current_on;
                    self.change_setting(setting_key, serde_json::json!(next));
                    if i == 0 {
                        self.picker_open = false;
                        self.tool.set_more_open(false);
                        self.panel_motion[0] = PanelMotion::default();
                        self.panel_motion[2] = PanelMotion::default();
                        if !next {
                            self.island_wake_ms = self.now_ms();
                        }
                    }
                }
            }
            Some(Hot::SmartTranslation(i)) => {
                self.toggle_smart_translation_at(i);
            }
            Some(Hot::AlbumEnter) => {
                if self.tool.mode() == Some(Mode::Mini) {
                    self.pending_mode = Some(4);
                }
            }
            Some(Hot::AlbumReturn) => {
                if self.tool.mode() == Some(Mode::Album) {
                    self.pending_mode = Some(0);
                }
            }
            Some(Hot::PickerSearchOpen) => {
                self.open_manual_search_page();
            }
            Some(Hot::ManualSearchBack) => {
                self.close_manual_search_page();
            }
            Some(Hot::ManualSearchInput) => {
                self.manual_search_focused = true;
            }
            Some(Hot::ManualSearchSubmit) => {
                self.submit_manual_search();
            }
            Some(Hot::ManualSearchCandidate(i)) => {
                self.pick_manual_search_candidate_at(i);
            }
            Some(Hot::PickerImport) => {
                self.trigger_picker_import();
            }
            Some(Hot::PickerPickFolder) => {
                self.trigger_picker_folder();
            }
            Some(Hot::PickerRefresh) => {
                if let Some((_, fb)) = self.feedback.iter_mut().find(|(h, _)| *h == Hot::PickerRefresh) {
                    fb.trigger_hop(1.8);
                }
                self.trigger_picker_refresh();
            }
            Some(Hot::Candidate(i)) => {
                self.tool.set_more_open(true);
                self.picker_open = true;
                self.pick_lyric_candidate_at(i);
            }
            None => {
                if self.settings.open && !self.panel_bounds.last().is_some_and(|r|r.contains(x,y)) {self.settings.close_choice();self.settings.open=false;}
                // A pointer down outside both panels closes them, exactly like
                // the legacy capture-phase listener.
                if !self.panel_bounds.iter().any(|r|r.contains(x,y)) && !self.hot.iter().any(|(h, r)| r.contains(x, y) && !matches!(h, Hot::Progress)) {
                    self.tool.set_more_open(false);
                    self.picker_open = false;
                    self.picker_locked = false;
                    self.close_manual_search_page();
                    self.close_volume_panel();
                }
            }
        }
    }

    pub(in crate::player::view) fn change_setting(&mut self,key:&str,value:serde_json::Value) {
        self.settings.set(key,value,self.now_ms(),false);
        self.sync_profile_display();
        self.children.sync_settings_child_config = true;
    }
    pub(in crate::player::view) fn slide_setting(&mut self,index:u8,x:f32) {
        if let Some((_,r))=self.hot.iter().find(|(h,_)|*h==Hot::SettingSlider(index)).copied() {
            let now = self.now_ms();
            if oly_ui::win32_window::is_shift_down() {
                if let Some((min, max, _)) = self
                    .settings
                    .items()
                    .get(index as usize)
                    .and_then(|item| item.control.slider_bounds())
                {
                    let (anchor_x, anchor_val) = match self.slider_fine_anchor {
                        Some((i, ax, av)) if i == index => (ax, av),
                        _ => {
                            let cur = self.settings.slider_value(index as usize).unwrap_or(min);
                            self.slider_fine_anchor = Some((index, x, cur));
                            (x, cur)
                        }
                    };
                    let delta_frac = ((x - anchor_x) / r.w.max(1.0)) as f64 * 0.20;
                    self.settings.slide_value(index as usize, anchor_val + delta_frac * (max - min), now);
                    self.sync_profile_display();
                    return;
                }
            } else {
                self.slider_fine_anchor = None;
            }
            self.settings.slide(index as usize,(x-r.x)/r.w.max(1.0),now);
            self.sync_profile_display();
        }
    }

    pub(in crate::player::view) fn nudge_volume(&mut self, delta_pct: f64, show_feedback: bool) {
        let now = self.now_ms();
        if self.source == Source::Live && !self.volume.status().is_editable() {
            // Ensure volume target is initialised for keyboard volume control outside the volume popup.
            self.open_live_volume(now);
            if !self.volume.status().is_editable() {
                return;
            }
        }
        let next = (self.volume.value() + delta_pct).clamp(SLIDER_MIN, SLIDER_MAX);
        if let Some(write) = self.volume.on_slide(next, now) {
            self.send_volume_write(write);
        }
        if show_feedback {
            self.show_toast(format!("音量 {}%", next.round() as i32));
        }
    }
    pub(in crate::player::view) fn on_drag(&mut self, x: f32, y: f32) {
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
