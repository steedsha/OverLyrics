//! Desktop lyrics command draining and snapshot publication bridge.
use super::*;

fn find_active_lyric_pair(rows: &[Row], pos: f64) -> (Option<(usize, &Row)>, Option<(f64, f64)>) {
    // Zero-allocation single pass over main lyric rows.
    let mut active_pair: Option<(usize, &Row)> = None;
    let mut first_main: Option<(usize, &Row)> = None;
    let mut last_main: Option<(usize, &Row)> = None;
    let mut prev_before_next: Option<(usize, &Row)> = None;
    let mut next_after_pos: Option<(usize, &Row)> = None;
    for (idx, r) in rows.iter().enumerate() {
        if r.is_bg || r.text.trim().is_empty() {
            continue;
        }
        if first_main.is_none() {
            first_main = Some((idx, r));
        }
        if pos >= r.start_ms && pos <= r.end_ms + 350.0 {
            active_pair = Some((idx, r));
        }
        if next_after_pos.is_none() && r.start_ms > pos {
            prev_before_next = last_main;
            next_after_pos = Some((idx, r));
        }
        last_main = Some((idx, r));
    }

    let mut interlude_range = None;
    if active_pair.is_none() && first_main.is_some() {
        if let Some((_, next_row)) = next_after_pos {
            let next_start = next_row.start_ms;
            let prev_end = prev_before_next.map(|(_, r)| r.end_ms).unwrap_or(0.0);
            if next_start - prev_end >= 3000.0 && pos >= prev_end && pos < next_start {
                interlude_range = Some((prev_end, next_start));
            } else if let Some(prev) = prev_before_next {
                active_pair = Some(prev);
            } else {
                active_pair = first_main;
            }
        } else {
            active_pair = last_main;
        }
    }
    (active_pair, interlude_range)
}

impl PlayerView {
    pub fn tick_live_for_desktop(&mut self) {
        let now_ms = self.now_ms();
        self.settings.tick(now_ms);
        if !self.wp.active {
            let live_now_ms = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs_f64() * 1000.0)
                .unwrap_or(now_ms);
            self.advance(now_ms, live_now_ms);
        }
        self.sync_desktop_bridge();
    }

    pub(super) fn flush_pending_desktop_cfg_save(&mut self) {
        if let Some((cfg, _)) = self.pending_desktop_cfg_save.take() {
            if let Some(live) = self.live.as_ref() {
                let _ = live.config.patch(cfg.to_patch());
            }
        }
    }

    fn drain_desktop_commands(&mut self, now_ms: f64) -> bool {
        let mut candidates_dirty = false;
        for cmd in self.children.desktop_bridge.drain_commands() {
            match cmd {
                crate::player::desktop_lyrics::DesktopCommand::Prev => {
                    self.live_action(oly_platform_win::smtc::control::Action::Prev);
                    candidates_dirty = true;
                }
                crate::player::desktop_lyrics::DesktopCommand::PlayPause => self.live_toggle(),
                crate::player::desktop_lyrics::DesktopCommand::Next => {
                    self.live_action(oly_platform_win::smtc::control::Action::Next);
                    candidates_dirty = true;
                }
                crate::player::desktop_lyrics::DesktopCommand::SeekMs(ms) => {
                    self.live_seek(ms);
                }
                crate::player::desktop_lyrics::DesktopCommand::SyncNudge(delta) => self.nudge_sync(delta),
                crate::player::desktop_lyrics::DesktopCommand::OpenVolume => self.open_live_volume(now_ms),
                crate::player::desktop_lyrics::DesktopCommand::SetVolumePct(pct) => {
                    if self.volume.app().trim().is_empty() {
                        self.open_live_volume(now_ms);
                    }
                    let clamped = pct.clamp(0.0, 100.0);
                    if self.volume.status().is_editable() {
                        if let Some(write) = self.volume.on_slide(clamped, now_ms) {
                            self.send_volume_write(write);
                        }
                    } else if let Some(app) = self
                        .live
                        .as_ref()
                        .and_then(|l| l.model.packet.as_ref())
                        .map(|p| p.app.clone())
                        .filter(|a| !a.trim().is_empty())
                    {
                        self.send_volume_write(VolumeWrite {
                            app,
                            value: clamped,
                            source: VolumeSource::AppMixer,
                            generation: 0,
                        });
                    }
                }
                crate::player::desktop_lyrics::DesktopCommand::PickCandidate {
                    source,
                    id,
                    candidate_index,
                    fallback_index,
                } => {
                    self.picker_kind = PickerKind::Lyrics;
                    self.pressed_candidate = Some((source, id, candidate_index));
                    self.pick_lyric_candidate_at(fallback_index);
                    self.pressed_candidate = None;
                    candidates_dirty = true;
                }
                crate::player::desktop_lyrics::DesktopCommand::ToggleSmartTranslation {
                    key,
                    fallback_index,
                } => {
                    self.picker_kind = PickerKind::Lyrics;
                    let idx = if !key.is_empty() {
                        self.candidates()
                            .iter()
                            .position(|e| e.smart_translation_key == key)
                            .unwrap_or(fallback_index)
                    } else {
                        fallback_index
                    };
                    self.toggle_smart_translation_at(idx);
                    self.settings.tick(now_ms);
                    self.sync_smart_translation();
                    candidates_dirty = true;
                }
                crate::player::desktop_lyrics::DesktopCommand::ClearSmartTranslation => {
                    self.picker_kind = PickerKind::Lyrics;
                    self.clear_smart_translation_current();
                    candidates_dirty = true;
                }
                crate::player::desktop_lyrics::DesktopCommand::RefreshLyrics => {
                    self.picker_kind = PickerKind::Lyrics;
                    self.trigger_picker_refresh();
                    candidates_dirty = true;
                }
                crate::player::desktop_lyrics::DesktopCommand::ImportLyrics => {
                    self.trigger_picker_import();
                    candidates_dirty = true;
                }
                crate::player::desktop_lyrics::DesktopCommand::ImportLyricPath(path) => {
                    self.import_lyric_file(&path, false);
                    candidates_dirty = true;
                }
                crate::player::desktop_lyrics::DesktopCommand::PickLyricsFolder => {
                    self.trigger_picker_folder();
                    candidates_dirty = true;
                }
                crate::player::desktop_lyrics::DesktopCommand::SetLyricsFolder(dir) => {
                    let dir_str = dir.to_string_lossy().to_string();
                    self.change_setting(oly_core::config::keys::LYRICS_CUSTOM_DIR, serde_json::json!(dir_str));
                    if let Some(live) = self.live.as_mut() {
                        live.local_folder.set_dir(Some(dir));
                        live.status = "已添加本地歌词目录，正在后台扫描匹配…".into();
                    }
                    self.settings.status = "已设置本地歌词扫描目录，正在后台建立索引…".into();
                    candidates_dirty = true;
                }
                crate::player::desktop_lyrics::DesktopCommand::DeleteCustomLyric(id) => {
                    if self.delete_custom_lyric_by_id(&id) {
                        candidates_dirty = true;
                    }
                }
                crate::player::desktop_lyrics::DesktopCommand::SubmitManualSearch(query) => {
                    self.submit_manual_search_query(query);
                    candidates_dirty = true;
                }
                crate::player::desktop_lyrics::DesktopCommand::PickManualSearchCandidate {
                    source,
                    id,
                    fallback_index,
                } => {
                    let idx = if !source.is_empty() || !id.is_empty() {
                        self.manual_search
                            .candidates
                            .iter()
                            .position(|c| c.source == source && c.id == id)
                            .unwrap_or(fallback_index)
                    } else {
                        fallback_index
                    };
                    self.pick_manual_search_candidate_at(idx);
                    candidates_dirty = true;
                }
                crate::player::desktop_lyrics::DesktopCommand::ClearManualSearch => {
                    self.close_manual_search_page();
                    self.manual_search.candidates.clear();
                    self.manual_search.submitted = false;
                    candidates_dirty = true;
                }
                crate::player::desktop_lyrics::DesktopCommand::Close => {
                    self.flush_pending_desktop_cfg_save();
                    self.clear_desktop_child_state();
                }
                crate::player::desktop_lyrics::DesktopCommand::SaveConfig(cfg) => {
                    // Apply immediately in memory, debounce disk persist so
                    // color/font drags do not trigger 100+ atomic writes/sec.
                    self.apply_desktop_cfg_patch(&cfg, false);
                    self.pending_desktop_cfg_save = Some((cfg, now_ms + 250.0));
                }
                crate::player::desktop_lyrics::DesktopCommand::SetLyricEngine(engine) => {
                    let val = match engine {
                        model::LyricEngine::Classic => "classic",
                        model::LyricEngine::Amll => "amll",
                    };
                    if let Some(live) = self.live.as_ref() {
                        let _ = live.config.patch(serde_json::json!({
                            "display": { "lyricEngine": val }
                        }));
                    }
                    if let Some(disp) = self
                        .settings
                        .config
                        .get_mut("display")
                        .and_then(|v| v.as_object_mut())
                    {
                        disp.insert("lyricEngine".into(), serde_json::json!(val));
                    }
                    self.sync_profile_display();
                }
            }
        }
        candidates_dirty
    }

    /// Drains desktop/wallpaper control commands and publishes the latest snapshot
    /// without touching `self.last_ms` (so the main window's frame `dt` stays intact).
    pub fn sync_desktop_bridge(&mut self) {
        let now_ms = self.now_ms();
        let candidates_dirty = self.drain_desktop_commands(now_ms);
        if self
            .pending_desktop_cfg_save
            .as_ref()
            .is_some_and(|(_, deadline)| now_ms >= *deadline)
        {
            self.flush_pending_desktop_cfg_save();
        }

        let pos = self.lyric_time();
        let (active_pair, interlude_range) = find_active_lyric_pair(&self.rows, pos);
        let (active_row_index, active_row) = match active_pair {
            Some((idx, r)) => (Some(idx), Some(r.clone())),
            None => (None, None),
        };
        let track_key = self
            .live
            .as_ref()
            .and_then(|l| l.model.packet.as_ref())
            .filter(|p| !p.is_idle_state())
            .map(|p| p.track_key())
            .unwrap_or_default();
        let (track_title, track_artist) = self
            .live
            .as_ref()
            .and_then(|l| l.track.as_ref())
            .map(|t| {
                let raw_a = t.artist.as_deref().unwrap_or("");
                let (clean_a, _) = oly_engine::motion_cover::split_smtc_artist_album(raw_a, "");
                (t.title.clone(), clean_a)
            })
            .or_else(|| {
                self.doc
                    .as_ref()
                    .map(|d| (d.title.clone(), d.artist.clone()))
            })
            .unwrap_or_default();
        let manual_search_prefill = self.manual_search_prefill_query();
        let volume_enabled = self.volume.status().is_editable();
        let volume_pct = if volume_enabled {
            self.volume.value()
        } else {
            self.vol_sync
                .cached
                .as_ref()
                .map(|(_, v)| *v)
                .unwrap_or_else(|| self.volume.value())
        };
        let volume_status = if volume_enabled {
            format!("{}%", volume_pct.round() as i32)
        } else {
            "—".into()
        };
        let volume_label = self.volume.status().label().to_string();
        if candidates_dirty || now_ms >= self.children.desktop_candidates_next_ms {
            self.children.desktop_candidates_cache =
                Arc::new(self.candidates_for(PickerKind::Lyrics));
            self.children.desktop_manual_search_cache = if self.manual_search.candidates.is_empty() {
                Arc::new(Vec::new())
            } else {
                Arc::new(self.manual_search_entries())
            };
            self.children.desktop_candidates_next_ms = now_ms + 350.0;
        }
        let candidates = Arc::clone(&self.children.desktop_candidates_cache);
        let manual_search_entries = Arc::clone(&self.children.desktop_manual_search_cache);
        let refresh_searching = self.picker_refresh_active
            || self.live.as_ref().is_some_and(|l| l.status == "正在搜索歌词…");
        self.children.desktop_bridge
            .update_snapshot(crate::player::desktop_lyrics::DesktopSnapshot {
                playing: self.playing,
                track_key,
                track_title,
                track_artist,
                display: self.display,
                position_ms: pos,
                duration_ms: self.duration_ms,
                sampled_at: std::time::Instant::now(),
                active_row,
                active_row_index,
                rows: Arc::clone(&self.children.desktop_rows_cache),
                doc_rev: self.amll_doc_rev,
                rows_rev: self.trans.rows_rev,
                interlude_range,
                sync_offset_ms: self.sync.offset_ms(),
                volume_pct,
                volume_enabled,
                volume_status,
                volume_label,
                candidates,
                refresh_searching,
                manual_search_prefill,
                manual_search_entries,
                manual_search_searching: self.manual_search.searching,
                manual_search_submitted: self.manual_search.submitted,
                desktop_lyrics_active: self.children.desktop_child.is_some(),
            });
    }
}
