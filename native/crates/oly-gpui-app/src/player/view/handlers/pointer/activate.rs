//! Button, control, settings row, and volume activation handlers.

use super::super::super::*;

impl PlayerView {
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
                self.mode_bar_open = false;
                self.cover_bar_open = false;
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
                self.mode_bar_open = false;
                self.cover_bar_open = false;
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
            Some(Hot::MoreDockClose) => {
                self.tool.set_more_open(false);
                self.picker_open = false;
                self.picker_locked = false;
                self.close_manual_search_page();
            }
            Some(Hot::MoreDockBack) => {
                self.more_dock_page = crate::player::ui_v2::more_menu::MoreDockPage::Root;
                self.close_manual_search_page();
                self.picker_open = false;
                self.picker_locked = false;
                self.more_dock_scroll_x.set_position(0.0);
                self.more_dock_scroll_x.set_target_position(0.0);
            }
            Some(Hot::MoreDockItem(id)) => match id {
                0 => {
                    if self.sync.enabled() {
                        self.more_dock_page = crate::player::ui_v2::more_menu::MoreDockPage::Sync;
                    }
                }
                1 => {
                    self.picker_kind = PickerKind::Lyrics;
                    self.more_dock_page = crate::player::ui_v2::more_menu::MoreDockPage::Lyrics;
                    self.close_manual_search_page();
                    self.picker_open = false;
                    self.more_dock_scroll_x.set_position(0.0);
                    self.more_dock_scroll_x.set_target_position(0.0);
                }
                2 => {
                    if self.has_multiple_media_sessions() {
                        self.picker_kind = PickerKind::Media;
                        self.more_dock_page = crate::player::ui_v2::more_menu::MoreDockPage::Media;
                        self.close_manual_search_page();
                        self.picker_open = false;
                        self.more_dock_scroll_x.set_position(0.0);
                        self.more_dock_scroll_x.set_target_position(0.0);
                    }
                }
                _ => {
                    self.settings.set_kind(settings::SettingsKind::Application);
                    self.settings.set_scroll_immediate(0.0);
                    self.settings.close_choice();
                    if matches!(self.tool.mode(), Some(Mode::Mini | Mode::Lyrics | Mode::Album))
                        && self.settings_host.is_none()
                    {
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
            },
            Some(Hot::MoreDockScrollPrev) => {
                let next = (self.more_dock_scroll_x.target() as f32 - 172.0)
                    .clamp(0.0, self.more_dock_max_scroll_x);
                self.more_dock_scroll_x.set_target_position(next as f64);
            }
            Some(Hot::MoreDockScrollNext) => {
                let next = (self.more_dock_scroll_x.target() as f32 + 172.0)
                    .clamp(0.0, self.more_dock_max_scroll_x);
                self.more_dock_scroll_x.set_target_position(next as f64);
            }
            Some(Hot::SyncReset) => {
                let cur = self.sync.offset_ms();
                if cur != 0 {
                    self.nudge_sync(-cur);
                }
            }
            Some(Hot::DockAiTranslate) => {
                self.picker_kind = PickerKind::Lyrics;
                let list = self.candidates_for(PickerKind::Lyrics);
                if let Some((idx, entry)) = list.iter().enumerate().find(|(_, e)| e.selected) {
                    if entry.has_translation {
                        self.show_toast("当前词源已自带原生翻译");
                    } else if !entry.smart_translation_key.is_empty() {
                        self.toggle_smart_translation_at(idx);
                    }
                }
            }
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
            Some(Hot::MoreRow(i)) => {
                let has_media = self.has_multiple_media_sessions();
                let media_idx = has_media.then_some(2u8);
                let settings_idx = if has_media { 3u8 } else { 2u8 };
                if Some(i) == media_idx {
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
            Some(Hot::WindowModeToggle) => {
                self.mode_bar_open = !self.mode_bar_open;
                if self.mode_bar_open {
                    self.cover_bar_open = false;
                    self.tool.set_more_open(false);
                    self.picker_open = false;
                    self.picker_locked = false;
                    self.close_manual_search_page();
                    self.close_volume_panel();
                    self.settings.close_choice();
                    self.settings.open = false;
                }
            }
            Some(Hot::WindowModeItem(slot)) => {
                self.mode_bar_open = false;
                let mode_u8 = match slot {
                    0 => 0, // Mini
                    1 => 1, // Lyrics (Portrait)
                    _ => 2, // Window (Wide)
                };
                self.pending_mode = Some(mode_u8);
            }
            Some(Hot::WindowModeDesktop) => {
                self.mode_bar_open = false;
                if self.settings_host.is_none() {
                    self.children.pending_desktop_lyrics = true;
                }
            }
            Some(Hot::WindowModeWallpaper) => {
                self.mode_bar_open = false;
                if self.settings_host.is_none() {
                    if self.wp.active {
                        self.wp.pending_exit = true;
                    } else {
                        self.wp.pending_enter = true;
                    }
                }
            }
            Some(Hot::CoverQuickSeg(slot)) => match slot {
                0 => {
                    self.change_setting("coverLayout", serde_json::json!("classic"));
                    if !self.display.show_cover {
                        self.change_setting("showCover", serde_json::json!(true));
                    }
                }
                1 => {
                    self.change_setting("coverLayout", serde_json::json!("fusion"));
                    if !self.display.show_cover {
                        self.change_setting("showCover", serde_json::json!(true));
                    }
                }
                _ => {
                    // Mutual-exclusion guard: never leave Wide mode with both cover and lyrics hidden.
                    if self.tool.mode() == Some(Mode::Window) && self.lyrics_hidden() {
                        self.lyrics_user_hidden = false;
                        if self.lyrics_auto_hidden {
                            self.lyrics_user_force_shown = true;
                        }
                        self.show_toast("已自动恢复歌词");
                    }
                    self.cover_bar_open = false;
                    self.change_setting("showCover", serde_json::json!(false));
                    self.island_wake_ms = self.now_ms();
                }
            },
            Some(Hot::CoverQuickMotion) => {
                let next = !self.display.motion_cover;
                self.change_setting("motionCover", serde_json::json!(next));
            }
            Some(Hot::IslandCoverRestore) => {
                self.change_setting("showCover", serde_json::json!(true));
            }
            Some(Hot::SettingsClose)=>{self.settings.finish_edit(self.now_ms(),true);self.settings.close_choice();self.settings.open=false;}
            Some(Hot::SettingsPage(page))=>{self.settings.finish_edit(self.now_ms(),true);self.settings.set_page(page as usize);}
            Some(Hot::SettingChoice(index))=>{
                if self.settings.items().get(index as usize).is_some_and(|item|Some(item.key)==self.settings.editing_key){return;}
                let visual_row = self.panel_bounds.last().and_then(|r| {
                    self.settings
                        .rows(*r)
                        .into_iter()
                        .find(|(i, item, _)| *i == index as usize && Settings::is_visual_card_key(item.key))
                        .map(|(_, _, row)| row)
                });
                let changed = if let Some(row) = visual_row {
                    self.settings.select_visual_card_at(index as usize, x, row, self.now_ms())
                } else {
                    self.settings.activate_row(index as usize, self.now_ms())
                };
                if changed {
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
                if self.manual_search.open && self.picker_open {
                    self.close_manual_search_page();
                    self.picker_open = false;
                } else {
                    self.picker_kind = PickerKind::Lyrics;
                    self.open_manual_search_page();
                    self.picker_open = true;
                }
            }
            Some(Hot::ManualSearchInput) => {
                self.manual_search.focused = true;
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
                self.pick_lyric_candidate_at(i);
            }
            Some(Hot::PortraitCover | Hot::PortraitLyricPeek | Hot::WideCover) => {}
            None => {
                if self.mode_bar_open {
                    self.mode_bar_open = false;
                }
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
}
