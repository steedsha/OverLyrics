//! Input actions, settings mutations, lyric sync/import, and media session helpers.

mod candidates;
mod keyboard;
mod pointer;
mod settings_actions;

use super::*;

impl PlayerView {
    /// Whether the picker is showing. The more panel hosts the entry that opens
    /// it, so both live under the same anchor.
    pub(super) fn more_open_sub(&self) -> bool {
        self.picker_open
    }

    pub(super) fn player_base_offset_ms(&self) -> f64 {
        if self.source != Source::Live {
            return 0.0;
        }
        let app = self
            .live
            .as_ref()
            .and_then(|l| l.model.packet.as_ref())
            .filter(|p| !p.idle)
            .map(|p| p.app.as_str());
        let bucket = oly_core::mapping::player_offset_key(app);
        let offsets = &self.settings.config["lyrics"]["playerSyncOffsets"];
        if bucket == "apple" || bucket == "default" {
            offsets.get(&bucket).and_then(serde_json::Value::as_f64).unwrap_or(0.0)
        } else {
            offsets
                .get(&bucket)
                .and_then(serde_json::Value::as_f64)
                .or_else(|| offsets.get("default").and_then(serde_json::Value::as_f64))
                .unwrap_or(0.0)
        }
    }

    pub(super) fn lyric_time(&self) -> f64 {
        self.position_ms + self.player_base_offset_ms() + self.sync.offset_ms() as f64
    }

    pub(super) fn update_sync(&mut self) {
        use oly_core::offsets::{SongRef, song_of_packet};
        let song = if let Some(live) = self.live.as_ref() {
            song_of_packet(live.model.packet.as_ref())
        } else {
            self.doc.as_ref().map(|d| SongRef {
                title: d.title.clone(),
                artist: if d.artist.is_empty() {
                    d.artists.join(" / ")
                } else {
                    d.artist.clone()
                },
                album: d.album.clone(),
                album_artist: String::new(),
                duration_ms: self.duration_ms,
                app: "fixture".into(),
            })
        };
        let provider = self.doc_provider.as_str();
        self.sync.select(song, provider);
        if let Some(error) = self.sync.poll() {
            log::warn!("{error}");
            if let Some(live) = self.live.as_mut() {
                live.status = error;
            }
        }
    }

    pub(super) fn nudge_sync(&mut self, delta: i64) {
        match self.sync.nudge(delta) {
            Ok(ms) => {
                log::info!("[lyric-sync] offset_ms={ms}");
                self.pending_seek = true;
            }
            Err(error) => {
                log::warn!("{error}");
                if let Some(live) = self.live.as_mut() {
                    live.status = error;
                }
            }
        }
    }

    pub(super) fn live_action(&mut self, action: oly_platform_win::smtc::control::Action) {
        let live_now = Self::live_now_ms();
        let Some(live) = self.live.as_mut() else {
            return;
        };
        let Some(request) = live.model.prepare_control(action, oly_platform_win::smtc::now_ms()) else {
            live.status = "当前播放器不支持此操作".into();
            return;
        };
        let request_id = request.request_id;
        live.model.preview_control(action, live_now);
        if !live
            .host
            .dispatch(crate::commands::HostCommand::GuardedTransport(request))
        {
            live.model.control_result(request_id, false);
            live.status = "无法连接到播放器".into();
        }
        log::info!(
            "[control-preview] action={action:?} playing={} lyric_ms={:.1} media_ms={:.1}",
            live.model.effective_playing(),
            live.model.position(live_now),
            live.model.media_position(live_now)
        );
    }

    pub(super) fn can_seek_live(&self) -> bool {
        if self.source != Source::Live {
            return self.duration_ms > 0.0;
        }
        self.live.as_ref().is_some_and(|l| l.model.can_seek())
    }

    pub(super) fn live_seek(&mut self, target_ms: f64) -> bool {
        let Some(live) = self.live.as_mut() else {
            return false;
        };
        let Some(request) = live.model.prepare_seek(target_ms, oly_platform_win::smtc::now_ms()) else {
            return false;
        };
        let request_id = request.request_id;
        if live.host.dispatch(crate::commands::HostCommand::Seek(request)) {
            let live_now = Self::live_now_ms();
            live.model.preview_seek(request_id, target_ms, live_now);
            self.position_ms = live.model.position(live_now);
            self.pending_seek = true;
            self.lyric_prepare_smooth_seek();
            return true;
        }
        false
    }

    pub(super) fn on_right_down(&mut self, x: f32, y: f32) {
        let hit = pointer_hit(&self.hot, &self.panel_bounds, x, y);
        if self.settings.open {
            let handle_special_row = |this: &mut Self, key: &str| -> bool {
                if key == "action.pickCustomLyricsDir" {
                    this.settings.pending_action = Some("action.clearCustomLyricsDir");
                    return true;
                }
                if key == "action.pickDataDir" {
                    this.settings.pending_action = Some("action.resetDataDir");
                    return true;
                }
                if key == "action.appleMusicLogin" {
                    this.settings.modal = Some(crate::player::settings::SettingsModal::AppleMusicToken {
                        draft: oly_ui::text_input::TextFieldState::default().with_max_chars(0),
                    });
                    return true;
                }
                false
            };
            match hit {
                Some(Hot::DropdownOption(opt_i)) => {
                    self.settings
                        .delete_custom_model_option(opt_i as usize, self.now_ms());
                    return;
                }
                Some(Hot::SettingChoice(row_i)) => {
                    if let Some(item) = self.settings.items().get(row_i as usize).copied() {
                        if handle_special_row(self, item.key) {
                            return;
                        }
                        if let crate::player::settings::Control::AliasRow(alias_idx) = item.control {
                            if let Some((from, _)) =
                                self.settings.artist_aliases().get(alias_idx).cloned()
                            {
                                self.settings.remove_artist_alias(&from, self.now_ms());
                            }
                            return;
                        }
                    }
                }
                Some(Hot::SettingSlider(row_i)) => {
                    if self
                        .settings
                        .remove_player_offset(row_i as usize, self.now_ms())
                        .is_some()
                    {
                        self.sync_profile_display();
                        return;
                    }
                }
                _ => {
                    if let Some(pr) = self.panel_bounds.last().copied() {
                        if let Some((row_i, item, _)) = self
                            .settings
                            .rows(pr)
                            .into_iter()
                            .find(|(_, item, row)| {
                                (matches!(
                                    item.control,
                                    crate::player::settings::Control::PlayerOffset(_)
                                ) || item.key == "action.pickCustomLyricsDir"
                                    || item.key == "action.pickDataDir"
                                    || item.key == "action.appleMusicLogin")
                                    && row.contains(x, y)
                            })
                        {
                            if handle_special_row(self, item.key) {
                                return;
                            }
                            if self.settings.remove_player_offset(row_i, self.now_ms()).is_some() {
                                self.sync_profile_display();
                                return;
                            }
                        }
                    }
                }
            }
        }
        if let Some(Hot::LyricRow(idx)) = hit {
            if self
                .settings
                .value("lyricEditorEnabled")
                .as_bool()
                .unwrap_or(false)
            {
                self.children.pending_editor_row = Some(idx);
                return;
            }
        }
        if matches!(hit, Some(Hot::DockAiTranslate | Hot::SmartTranslation(_))) {
            self.clear_smart_translation_current();
            return;
        }
        if let Some(Hot::Candidate(i)) = hit {
            let list = self.candidates();
            if let Some(entry) = list
                .get(i)
                .filter(|e| e.source == "custom" && e.path.as_os_str().is_empty())
            {
                let removed_id = entry.id.clone();
                if self.delete_custom_lyric_by_id(&removed_id) {
                    self.show_toast("已删除本地导入歌词");
                }
                return;
            }
        }
        if self.cover_bar_open {
            self.cover_bar_open = false;
            return;
        }
        let can_open_cover_bar = self.settings_host.is_none()
            && !self.wp.active
            && self.display.show_cover
            && matches!(self.tool.mode(), Some(Mode::Window | Mode::Lyrics))
            && !self.panel_bounds.iter().any(|r| r.contains(x, y))
            && self.last_cover_rect.w > 1.0
            && self.last_cover_rect.h > 1.0
            && self.last_cover_rect.contains(x, y);
        if can_open_cover_bar {
            self.cover_bar_open = true;
            self.cover_bar_anchor = (x, y);
            self.mode_bar_open = false;
            self.tool.set_more_open(false);
            self.picker_open = false;
            self.picker_locked = false;
            self.close_manual_search_page();
            self.close_volume_panel();
            self.settings.close_choice();
            self.settings.open = false;
        }
    }

    pub(super) fn live_toggle(&mut self) {
        use oly_platform_win::smtc::control::Action;
        let playing = self
            .live
            .as_ref()
            .map_or(self.playing, |live| live.model.effective_playing());
        self.live_action(if playing { Action::Pause } else { Action::Play });
    }

    pub(super) fn menu_mode_track(&self) -> Option<(f32, f32)> {
        let r0 = self.hot.iter().find(|(h, _)| *h == Hot::MenuMode(0))?.1;
        let r3 = self.hot.iter().find(|(h, _)| *h == Hot::MenuMode(3))?.1;
        Some((r0.x - 1.0, (r3.right() - r0.x + 2.0).max(1.0)))
    }

    pub(super) fn mode_bar_track(&self) -> Option<(f32, f32)> {
        let r0 = self.hot.iter().find(|(h, _)| *h == Hot::WindowModeItem(0))?.1;
        let r2 = self.hot.iter().find(|(h, _)| *h == Hot::WindowModeItem(2))?.1;
        Some((r0.x, (r2.right() - r0.x).max(1.0)))
    }

    pub(super) fn cover_bar_track(&self) -> Option<(f32, f32, usize)> {
        let r0 = self.hot.iter().find(|(h, _)| *h == Hot::CoverQuickSeg(0))?.1;
        if let Some((_, r2)) = self.hot.iter().find(|(h, _)| *h == Hot::CoverQuickSeg(2)) {
            Some((r0.x, (r2.right() - r0.x).max(1.0), 3))
        } else {
            let r1 = self.hot.iter().find(|(h, _)| *h == Hot::CoverQuickSeg(1))?.1;
            Some((r0.x, (r1.right() - r0.x).max(1.0), 2))
        }
    }

    pub(super) fn settings_page_axis(&self) -> Option<(bool, f32, f32)> {
        let vertical = self.settings.kind == settings::SettingsKind::Application;
        let r0 = self.hot.iter().find(|(h, _)| *h == Hot::SettingsPage(0))?.1;
        let last = Hot::SettingsPage((self.settings.pages().len() - 1) as u8);
        let rn = self.hot.iter().find(|(h, _)| *h == last)?.1;
        if vertical {
            Some((true, r0.y - 2.0, (rn.bottom() - r0.y + 4.0).max(1.0)))
        } else {
            Some((false, r0.x - 2.0, (rn.right() - r0.x + 4.0).max(1.0)))
        }
    }

    pub(super) fn has_active_press(&self) -> bool {
        self.pressed.is_some()
            || self.drag_thumb.is_some()
            || self.active_switch_rubber.is_some()
            || self.text_drag.is_some()
            || self.source_reorder_drag.is_some()
            || self.segmented_drag.is_some()
            || self.portrait_drag.is_some()
            || self.more_dock_strip_drag.is_some()
            || self.dropdown_scroll_drag.is_some()
            || self.settings_sheet_drag.is_some()
    }

    fn begin_switch_rubber(&mut self, key: Hot, x: f32, y: f32) {
        if let Some((_, r)) = self.switch_rubbers.iter_mut().find(|(h, _)| *h == key) {
            r.begin(x, y);
        } else {
            let mut r = oly_ui::rubber::RubberStretch::default();
            r.begin(x, y);
            self.switch_rubbers.push((key, r));
        }
        self.active_switch_rubber = Some(key);
    }

    pub(super) fn build_segmented_lens_glass(
        &mut self,
        window: &mut Window,
        kind: PanelKind,
        lens_rect: Box4,
        swell: f32,
        content_alpha: f32,
        _fb: Feedback,
        scale: f32,
        vertical: bool,
    ) -> Option<PlanPanel> {
        let swell = swell.max(0.0);
        if swell <= 0.005 {
            return None;
        }
        let lens_box = lens_rect;
        let (_, glass_alpha) = crate::player::chrome::segmented_crossfade(swell);
        let lens_alpha = (content_alpha * glass_alpha * 0.96).clamp(0.0, 0.96);
        let bw = crate::player::ui_v2::PILL_BACKING_W;
        let bh = crate::player::ui_v2::PILL_BACKING_H;
        let (cx, cy) = lens_box.centre();
        let left = (cx - bw * 0.5).round().max(0.0);
        let top = (cy - bh * 0.5).round().max(0.0);
        let local_x = (lens_box.x - left).max(2.0);
        let local_y = (lens_box.y - top).max(2.0);
        let slot = match kind {
            PanelKind::TabLens => &mut self.glass.tab_lens,
            _ => &mut self.glass.segmented_lens,
        };
        let handle = crate::player::ui_v2::ensure_pill_glass(
            slot,
            window,
            local_x,
            local_y,
            lens_box.w,
            lens_box.h,
            scale,
            self.display.theme_mode.to_ui(),
            lens_alpha,
        )?;
        let _ = vertical;
        Some(PlanPanel {
            content_alpha,
            surface_alpha: lens_alpha,
            kind,
            rect: GlassRect {
                left: left as f64,
                top: top as f64,
                width: bw as f64,
                height: bh as f64,
            },
            glass: Some(handle),
        })
    }
}
