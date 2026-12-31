//! Live SMTC/worker polling, track transitions, cover installation, and volume sync.

use super::*;

impl PlayerView {
    pub(super) fn next_volume_req_id(&mut self) -> i64 {
        self.vol_sync.next_req_id()
    }

    pub(super) fn send_volume_write(&mut self, write: VolumeWrite) {
        if write.app.trim().is_empty() {
            return;
        }
        let app_key = write.app.clone();
        self.vol_sync.cached = Some((app_key, write.value));
        if self.source != Source::Live {
            return;
        }
        let request_id = self.next_volume_req_id();
        let mode = match write.source {
            VolumeSource::Internal => "player".to_string(),
            VolumeSource::AppMixer => "mixer".to_string(),
        };
        let value = (write.value / 100.0).clamp(0.0, 1.0) as f32;
        if let Some(live) = self.live.as_ref() {
            let _ = live.host.dispatch(crate::commands::HostCommand::VolumeSet {
                app: write.app,
                value,
                mode,
                request_id,
            });
        }
    }

    pub(super) fn close_volume_panel(&mut self) {
        self.vol_sync.clear_read();
        if self.volume.status().is_editable() && !self.volume.app().trim().is_empty() {
            self.vol_sync.cached = Some((self.volume.app().to_string(), self.volume.value()));
        }
        if let Some(write) = self.volume.flush_on_close() {
            self.send_volume_write(write);
        }
        self.tool.set_volume_open(false);
    }

    pub(super) fn open_live_volume(&mut self, mono_now: f64) {
        let app = self
            .live
            .as_ref()
            .and_then(|l| l.model.packet.as_ref())
            .filter(|p| !p.idle && !p.app.trim().is_empty())
            .map(|p| p.app.clone())
            .unwrap_or_default();
        if app.is_empty() {
            self.vol_sync.clear_read();
            self.volume = VolumePanel::open("", None, VolumeSource::Internal);
            self.volume.on_error();
            return;
        }
        let cached = self
            .vol_sync
            .cached
            .as_ref()
            .filter(|(a, _)| a == &app)
            .map(|(_, v)| *v);
        self.volume = VolumePanel::open(&app, cached, VolumeSource::Internal);
        let req_id = self.next_volume_req_id();
        self.vol_sync.read_id = Some(req_id);
        self.vol_sync.read_deadline_ms = Some(mono_now + 4000.0);
        if let Some(live) = self.live.as_ref() {
            let _ = live.host.dispatch(crate::commands::HostCommand::VolumeGet {
                app,
                mode: "auto".into(),
                request_id: req_id,
            });
        }
    }

    pub(super) fn clear_motion_surface(&mut self, window: &mut Window) {
        if let Some(scene) = self.scene.as_mut() {
            scene.clear_motion();
        }
        if let Some(old) = self.motion_surface.take() {
            window.destroy_custom_surface(old);
        }
        self.motion_size = (0, 0);
        self.motion_art.pending_path = None;
        self.motion_art.video_gen = None;
        self.motion_art.active_path = None;
        self.motion_art.active_album = None;
        self.motion_art.same_album_hold_since_ms = None;
    }

    pub(super) fn poll_live(&mut self, mono_now: f64, live_now: f64) {
        use crate::commands::UiEvent;
        let mut vol_events = Vec::new();
        let mut reset = false;
        let mut idle_reset = false;
        let mut seek_rejected = false;
        let (prev_gen, after_gen, active_app, track_meta, answer, artwork, motion_answer, seek_timed_out) = {
            let Some(live) = self.live.as_mut() else { return; };
            let prev_gen = live.model.generation();
            let events = live.inbox.lock().unwrap_or_else(|e| e.into_inner()).drain();
            for event in events {
                match event {
                    UiEvent::State(packet) => {
                        if live.model.packet.as_ref().map(|p|p.is_playing()) != Some(packet.is_playing()) { log::info!("[ui-state] playing={}",packet.is_playing()); }
                        live.host.follow(&packet.app);
                        let idle = packet.is_idle_state();
                        let same_song = !idle
                            && live.model.packet.as_ref().is_some_and(|old| {
                                !old.is_idle_state() && old.track_key() == packet.track_key()
                            });
                        if let Some(track) = live.model.feed(packet, live_now) {
                            live.search.request(live.model.generation(), track.clone(), None);
                            live.track = Some(track);
                            if !same_song {
                                live.candidates.clear();
                                live.status = "正在搜索歌词…".into();
                                reset = true;
                                idle_reset = false;
                            }
                        } else if idle {
                            live.search.cancel(); live.track = None; live.candidates.clear();
                            live.status = "等待播放器…".into(); reset = true; idle_reset = true;
                        }
                    }
                    UiEvent::Idle => {
                        live.model.idle(); live.search.cancel(); live.track = None;
                        live.candidates.clear(); live.status = "等待播放器…".into(); reset = true; idle_reset = true;
                    }
                    UiEvent::Control(answer) => {
                        if let Some(accepted) = live.model.seek_result(answer.request_id, answer.accepted) {
                            if !accepted {
                                seek_rejected = true;
                            }
                        } else if let Some(accepted) = live.model.control_result(answer.request_id, answer.accepted) {
                            live.status = if accepted { String::new() } else { "播放器未响应此操作".into() };
                        }
                    }
                    UiEvent::Volume(ev) => vol_events.push(ev),
                    UiEvent::Sessions(sessions) => {
                        live.media_sessions = sessions;
                    }
                }
            }
            if (self.picker_open && self.picker_kind == PickerKind::Media
                || self.more_dock_page == crate::player::ui_v2::more_menu::MoreDockPage::Media)
                && live.media_sessions.len() <= 1
            {
                self.picker_open = false;
                self.picker_kind = PickerKind::Lyrics;
                if self.more_dock_page == crate::player::ui_v2::more_menu::MoreDockPage::Media {
                    self.more_dock_page = crate::player::ui_v2::more_menu::MoreDockPage::Root;
                }
            }
            live.model.tick(live_now);
            let seek_timed_out = live.model.take_seek_timed_out();
            self.position_ms = live.model.position(live_now);
            self.playing = live.model.effective_playing();
            self.duration_ms = live.model.packet.as_ref().map(|p| p.duration_ms).unwrap_or(0.0);
            let answer = live.search.take().filter(|a| live.model.accepts(a.generation));
            live.request_artwork(self.display.hd_cover_upgrade);
            let after_gen = live.model.generation();
            let artwork = live.artwork.take().filter(|(g, _, _)| *g == after_gen);
            let motion_answer = live.motion.take().filter(|a| a.generation == after_gen);
            let active_app = live
                .model
                .packet
                .as_ref()
                .filter(|p| !p.idle)
                .map(|p| p.app.clone())
                .unwrap_or_default();
            let track_meta = live
                .model
                .packet
                .as_ref()
                .filter(|p| !p.idle && !p.title.trim().is_empty())
                .map(|p| {
                    (
                        after_gen,
                        p.track_key(),
                        p.title.clone(),
                        p.artist.clone(),
                        p.album.trim().to_string(),
                    )
                });
            (
                prev_gen,
                after_gen,
                active_app,
                track_meta,
                answer,
                artwork,
                motion_answer,
                seek_timed_out,
            )
        };
        if seek_rejected {
            self.show_toast("当前播放器不支持歌词跳转");
            self.pending_seek = true;
            self.lyric_prepare_smooth_seek();
        } else if seek_timed_out {
            self.show_toast("播放器未响应跳转");
            self.pending_seek = true;
            self.lyric_prepare_smooth_seek();
        }
        if self.settings.active_player != active_app {
            self.settings.active_player = active_app.clone();
            let player_offset = self.player_base_offset_ms();
            if (player_offset - self.prev_player_offset_ms).abs() > 1e-3 {
                self.prev_player_offset_ms = player_offset;
                self.pending_seek = true;
            }
            #[cfg(windows)]
            if active_app.to_lowercase().contains("applemusic")
                && !oly_platform_win::smtc::winrt::is_amsmtcfix_active()
                && !self
                    .settings
                    .config
                    .pointer("/window/appleMusicFixPrompted")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(false)
            {
                if let Some(tray) = self.children.tray.as_ref().filter(|t| t.is_ready()) {
                    tray.show_balloon(
                        "检测到正在使用 Apple Music",
                        "安装 AMSMTCFix 插件可获得毫秒级歌词同步与更准确元数据（详见官网或 GitHub）",
                    );
                    let patch = serde_json::json!({ "window": { "appleMusicFixPrompted": true } });
                    if let Some(live) = self.live.as_ref() {
                        let _ = live.config.patch(patch);
                    }
                    if let Some(w) = self.settings.config.get_mut("window").and_then(serde_json::Value::as_object_mut) {
                        w.insert("appleMusicFixPrompted".into(), serde_json::json!(true));
                    }
                }
            }
        }
        if reset {
            self.picker_refresh_active = false;
            self.close_manual_search_page();
            self.manual_search.candidates.clear();
            self.manual_search.submitted = false;
            self.children.desktop_candidates_next_ms = 0.0;
            let defer_idle_clear = idle_reset
                && self.frames > 1
                && self.cfg.capture_rgba.is_none()
                && !self.rows.is_empty()
                && self.lyrics_reveal_alpha > 0.01;
            if defer_idle_clear {
                // Keep existing rows painted while `lyrics_reveal_alpha` smoothly fades to 0.
                self.presence.pending_idle_lyrics_clear = true;
                self.lyrics_auto_hidden = true;
                self.lyrics_user_force_shown = false;
            } else {
                self.presence.pending_idle_lyrics_clear = false;
                self.clear_lyrics_document_state(idle_reset);
            }
            // Local-first 0ms display: if local custom or scanned folder lyrics match this track,
            // render immediately without waiting for online providers.
            if !idle_reset {
                let custom_enabled = self
                    .settings
                    .config
                    .pointer("/lyrics/enabledSources/custom")
                    .and_then(|v| v.as_bool())
                    .unwrap_or(true);
                if custom_enabled {
                    let threshold = self
                        .settings
                        .config
                        .pointer("/lyrics/matchThreshold")
                        .and_then(|v| v.as_f64())
                        .unwrap_or(70.0);
                    let local_hit = self.live.as_ref().and_then(|live| {
                        let tk = live.model.packet.as_ref().map(|p| p.track_key()).unwrap_or_default();
                        if let Some(entry) = live.custom_lyrics.entries_for(&tk).first() {
                            return Some((entry.id.clone(), entry.doc()));
                        }
                        if let Some(track) = live.track.as_ref() {
                            if let Some(m) = live.local_folder.matches_for(track, threshold).into_iter().next() {
                                return Some((m.id, m.doc));
                            }
                        }
                        None
                    });
                    if let Some((id, doc)) = local_hit {
                        self.doc_auto_picked = false;
                        self.auto_pick_persisted = false;
                        self.doc_identity = Some(("custom".into(), id));
                        self.doc_provider = "custom".into();
                        self.lyrics_auto_hidden = doc.instrumental;
                        self.install_document(doc, false);
                    }
                }
            }
        }
        if let Some(answer) = answer {
            self.children.desktop_candidates_next_ms = 0.0;
            if answer.is_raw_search {
                self.manual_search.candidates = answer.candidates;
                self.manual_search.searching = answer.searching;
            } else {
            let defer_refresh_update = self.picker_refresh_active && answer.searching;
            if !answer.searching {
                self.picker_refresh_active = false;
            }
            if !defer_refresh_update {
                let no_candidates = answer.candidates.is_empty()
                    && self.live.as_ref().is_none_or(|l| l.candidates.is_empty());
                if let Some(live) = self.live.as_mut() {
                    if !answer.manual {
                        if !answer.candidates.is_empty() || !answer.searching {
                            live.candidates = answer.candidates;
                        }
                    } else if let Some((source, id)) = &answer.selected {
                        if let Some(kept) = answer
                            .candidates
                            .into_iter()
                            .find(|c| &c.source == source && &c.id == id)
                        {
                            if let Some(existing) = live
                                .candidates
                                .iter_mut()
                                .find(|c| &c.source == source && &c.id == id)
                            {
                                if kept.verified.is_some() {
                                    existing.verified = kept.verified;
                                    existing.probe_failed = None;
                                    existing.probe_timed_out = None;
                                    existing.probe_error = None;
                                }
                            } else {
                                live.candidates.push(kept);
                            }
                        }
                    } else if let Some((source, id)) = &answer.failed_pick {
                        if let Some(existing) = live
                            .candidates
                            .iter_mut()
                            .find(|c| &c.source == source && &c.id == id)
                        {
                            existing.probe_failed = Some(true);
                            existing.probe_timed_out = None;
                            if !answer.error.is_empty() {
                                existing.probe_error = Some(answer.error.clone());
                            }
                        }
                    }
                    live.status = answer.error.clone();
                }
                if let Some(doc) = answer.doc {
                    let keep_local = answer.auto_picked
                        && !answer.manual
                        && self.doc.is_some()
                        && self.doc_provider == "custom"
                        && answer.provider != "custom"
                        && lyric_source_rank(&self.settings.config, "custom")
                            <= lyric_source_rank(&self.settings.config, &answer.provider);
                    if keep_local {
                        log::info!(
                            "live lyrics kept local custom over auto online provider={}",
                            answer.provider
                        );
                    } else {
                        log::info!("live lyrics installed: provider={} selected={:?} rows={}",answer.provider,answer.selected,doc.lines.len());
                        self.picked = self
                            .live
                            .as_ref()
                            .and_then(|live| {
                                answer.selected.as_ref().and_then(|(source, id)| {
                                    live.candidates.iter().position(|c| &c.source == source && &c.id == id)
                                })
                            })
                            .unwrap_or(usize::MAX);
                        let unchanged=self.doc_identity.is_some() && self.doc_identity==answer.selected;
                        self.doc_auto_picked = answer.auto_picked;
                        if !unchanged {
                            self.auto_pick_persisted = false;
                        }
                        self.doc_identity=answer.selected;
                        self.doc_provider=answer.provider;
                        self.lyrics_auto_hidden = doc.instrumental;
                        if !unchanged{self.install_document(doc, false);}
                    }
                } else if (no_candidates
                    || answer.error == "未找到匹配歌词"
                    || answer.error == "离线模式"
                    || answer.error == "当前无网络或未找到匹配歌词"
                    || !any_lyric_source_enabled(&self.settings.config))
                    && self.doc.is_none()
                {
                    self.lyrics_auto_hidden = true;
                }
            }
            }
        }
        // When background local folder scan completes, immediately try matching the current track.
        let scan_ver = self
            .live
            .as_ref()
            .map(|l| l.local_folder.scan_version())
            .unwrap_or(0);
        if scan_ver != self.last_local_scan_version {
            self.last_local_scan_version = scan_ver;
            let custom_enabled = self
                .settings
                .config
                .pointer("/lyrics/enabledSources/custom")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let can_upgrade_to_local = self.doc.is_none()
                || (self.doc_auto_picked
                    && self.doc_provider != "custom"
                    && lyric_source_rank(&self.settings.config, "custom")
                        <= lyric_source_rank(&self.settings.config, &self.doc_provider));
            if custom_enabled && can_upgrade_to_local {
                let threshold = self
                    .settings
                    .config
                    .pointer("/lyrics/matchThreshold")
                    .and_then(|v| v.as_f64())
                    .unwrap_or(70.0);
                let matched = self.live.as_ref().and_then(|live| {
                    let track = live.track.as_ref()?;
                    live.local_folder
                        .matches_for(track, threshold)
                        .into_iter()
                        .next()
                });
                if let Some(m) = matched {
                    self.doc_auto_picked = false;
                    self.auto_pick_persisted = false;
                    self.doc_identity = Some(("custom".into(), m.id));
                    self.doc_provider = "custom".into();
                    self.lyrics_auto_hidden = m.doc.instrumental;
                    self.install_document(m.doc, false);
                }
            }
        }
        if self.playing
            && self.doc.is_some()
            && self.doc_auto_picked
            && self.doc_provider != "custom"
            && !self.auto_pick_persisted
            && self.duration_ms > 5_000.0
        {
            if let (Some(live), Some((source, id))) = (self.live.as_ref(), self.doc_identity.as_ref()) {
                let media_pos = live.model.media_position(live_now);
                if media_pos >= self.duration_ms * 0.5 {
                    if let Some(track) = live.track.clone() {
                        live.search.promote_pick(track, source.clone(), id.clone());
                        self.auto_pick_persisted = true;
                        self.doc_auto_picked = false;
                    }
                }
            }
        }
        if track_meta.is_none() {
            if let Some(live) = self.live.as_ref() {
                live.motion.cancel();
            }
            self.motion_art.pending_path = None;
            self.motion_art.debounce_deadline_ms = None;
            self.motion_art.dispatched = None;
            self.motion_art.dispatched_with_cover = false;
            self.motion_art.retry_on_cover_gen = None;
            self.motion_art.frozen_for_switch = false;
            self.motion_art.frozen_since_ms = None;
            self.motion_art.same_album_hold_since_ms = None;
            if self.frames <= 1 || self.cfg.capture_rgba.is_some() {
                self.motion_art.fade = 0.0;
                self.motion_art.needs_clear = true;
                self.motion_art.active_path = None;
                self.motion_art.active_album = None;
            }
        } else if after_gen != prev_gen {
            if let Some(live) = self.live.as_ref() {
                live.motion.cancel();
            }
            self.motion_art.pending_path = None;
            self.motion_art.debounce_deadline_ms = None;
            self.motion_art.dispatched = None;
            self.motion_art.dispatched_with_cover = false;
            self.motion_art.retry_on_cover_gen = None;
            let keep_same_album = self.display.motion_cover
                && self.motion_art.fade > 0.05
                && self.scene.as_ref().is_some_and(PlayerScene::has_motion_frame)
                && self.motion_art.active_album.as_ref().is_some_and(|act| {
                    track_meta.as_ref().is_some_and(|(_, _, _, artist, album)| {
                        state::same_album_for_motion(act, album, artist)
                    })
                });
            if keep_same_album {
                // Hold the running same-album motion cover until the incoming track's
                // motion query resolves, preventing a "motion -> static -> motion" flash.
                self.motion_art.frozen_for_switch = false;
                self.motion_art.frozen_since_ms = None;
                self.motion_art.same_album_hold_since_ms = Some(mono_now);
            } else {
                // Immediately retire the outgoing track's motion cover on cross-album switch so
                // stale video can never stay visible over or compete with the incoming cover.
                self.motion_art.fade = 0.0;
                self.motion_art.frozen_for_switch = false;
                self.motion_art.frozen_since_ms = None;
                self.motion_art.same_album_hold_since_ms = None;
                self.motion_art.video_gen = None;
                self.motion_art.active_path = None;
                self.motion_art.active_album = None;
                self.motion_art.needs_clear = true;
                if let Some(scene) = self.scene.as_mut() {
                    scene.clear_motion();
                }
            }
        } else if !self.display.motion_cover && self.motion_art.last_enabled {
            if let Some(live) = self.live.as_ref() {
                live.motion.cancel();
            }
            self.motion_art.pending_path = None;
            self.motion_art.debounce_deadline_ms = None;
            self.motion_art.dispatched = None;
            self.motion_art.dispatched_with_cover = false;
            self.motion_art.retry_on_cover_gen = None;
            self.motion_art.frozen_for_switch = false;
            self.motion_art.frozen_since_ms = None;
            self.motion_art.same_album_hold_since_ms = None;
        } else if self.display.motion_ultra_hevc != self.motion_art.last_ultra_hevc {
            if let Some(live) = self.live.as_ref() {
                live.motion.cancel();
            }
            self.motion_art.pending_path = None;
            self.motion_art.debounce_deadline_ms = None;
            self.motion_art.dispatched = None;
            self.motion_art.dispatched_with_cover = false;
            self.motion_art.retry_on_cover_gen = None;
            self.motion_art.frozen_for_switch = false;
            self.motion_art.frozen_since_ms = None;
            self.motion_art.same_album_hold_since_ms = None;
            self.motion_art.active_path = None;
            self.motion_art.active_album = None;
            self.motion_art.needs_clear = true;
        }
        // Watchdog: never leave an outgoing motion cover frozen for >1.5s if SMTC delivers no cover.
        if self.motion_art.frozen_for_switch
            && self
                .motion_art
                .frozen_since_ms
                .is_some_and(|t| mono_now - t >= 1500.0)
        {
            self.motion_art.fade = 0.0;
            self.motion_art.frozen_for_switch = false;
            self.motion_art.frozen_since_ms = None;
            self.motion_art.needs_clear = true;
            self.motion_art.video_gen = None;
        }
        // Watchdog for same-album motion hold: retire cleanly if metadata later reveals
        // a different album or if the motion query takes >3.5s without resolving.
        if let Some(held_since) = self.motion_art.same_album_hold_since_ms {
            let still_same_album = self.motion_art.active_album.as_ref().is_some_and(|act| {
                track_meta.as_ref().is_some_and(|(_, _, _, artist, album)| {
                    state::same_album_for_motion(act, album, artist)
                })
            });
            if !still_same_album || mono_now - held_since >= 3500.0 {
                self.motion_art.fade = 0.0;
                self.motion_art.same_album_hold_since_ms = None;
                self.motion_art.needs_clear = true;
                self.motion_art.video_gen = None;
                self.motion_art.active_path = None;
                self.motion_art.active_album = None;
                if let Some(scene) = self.scene.as_mut() {
                    scene.clear_motion();
                }
            }
        }
        self.motion_art.last_enabled = self.display.motion_cover;
        self.motion_art.last_ultra_hevc = self.display.motion_ultra_hevc;
        let active_motion_for_gen = after_gen == prev_gen
            && !self.motion_art.frozen_for_switch
            && self.motion_art.dispatched.as_ref().is_some_and(|d| d.0 == after_gen)
            && self.motion_art.fade > 0.05
            && self.scene.as_ref().is_some_and(PlayerScene::has_motion_frame);
        let motion_won_this_gen = self.display.motion_cover
            && (motion_answer.as_ref().is_some_and(|a| a.generation == after_gen && a.file.is_some())
                || self.motion_art.pending_path.as_ref().is_some_and(|(g, _)| *g == after_gen)
                || active_motion_for_gen);
        if let Some((_, opt_cover, is_hd_upgrade)) = artwork {
            match opt_cover {
                Some(cover) => {
                    // Only skip same-track HD upgrades after this generation already installed its
                    // base cover and its own motion cover is ready; never leave the previous track's
                    // cover stuck.
                    let already_has_gen_cover = self.motion_art.bg_cover_gen == Some(after_gen);
                    if !(is_hd_upgrade && already_has_gen_cover && motion_won_this_gen) {
                        let is_same_track_hd_upgrade = already_has_gen_cover
                            && self.scene.as_ref().is_some_and(PlayerScene::has_background);
                        self.install_cover(cover, Some(after_gen), !is_same_track_hd_upgrade);
                    }
                }
                // Only clear the stale previous-track card after HD lookup explicitly missed AND
                // SMTC also had no valid cover (never nuke the live background during a track swap).
                None if is_hd_upgrade
                    && self.motion_art.bg_cover_gen != Some(after_gen)
                    && !motion_won_this_gen =>
                {
                    self.begin_cover_fade_out();
                }
                None => {}
            }
        }
        if track_meta.is_none()
            && !self.presence.pending_cover_clear
            && (self.cover.is_some()
                || self.cover_surface.is_some()
                || self.motion_art.bg_cover_hash.is_some()
                || self
                    .scene
                    .as_ref()
                    .is_some_and(|s| s.has_background() || s.has_static_cover() || s.has_motion()))
        {
            self.begin_cover_fade_out();
        }
        if (after_gen != prev_gen || (reset && !idle_reset)) && track_meta.is_some() {
            let now = self.now_ms();
            self.island_wake_ms = now;
            self.portrait_header_wake_ms = now;
        }
        // Keep the current track's motion cover alive across compact modes (including
        // Mode::Lyrics, where frame pumping simply pauses) so returning to Window mode
        // never flashes static artwork waiting for a 700ms debounce + decoder reopen.
        let motion_wanted_now =
            self.display.motion_cover && self.display.show_cover && !self.wp.sleeping;
        if motion_wanted_now {
            if let Some((generation, tk, title, artist, album)) = track_meta {
                let target_key = (generation, tk.clone(), album.clone(), self.display.motion_ultra_hevc);
                let has_gen_cover =
                    self.motion_art.bg_cover_gen == Some(generation) && self.cover.is_some();
                if has_gen_cover && self.motion_art.retry_on_cover_gen == Some(generation) {
                    self.motion_art.retry_on_cover_gen = None;
                    self.motion_art.dispatched = None;
                    self.motion_art.debounce_deadline_ms = Some((generation, mono_now));
                }
                if self.motion_art.dispatched.as_ref() != Some(&target_key) {
                    match self.motion_art.debounce_deadline_ms {
                        Some((g, deadline)) if g == generation => {
                            if mono_now >= deadline {
                                self.motion_art.debounce_deadline_ms = None;
                                self.motion_art.dispatched = Some(target_key);
                                let quality = if self.display.motion_ultra_hevc {
                                    oly_engine::motion_cover::MotionQuality::UltraHevc
                                } else {
                                    oly_engine::motion_cover::MotionQuality::HighH264
                                };
                                let duration_ms = (self.duration_ms.is_finite()
                                    && self.duration_ms > 0.0)
                                    .then_some(self.duration_ms.round() as u64);
                                let cover_thumb = (self.motion_art.bg_cover_gen == Some(generation))
                                    .then(|| self.cover.as_ref().map(crate::live::cover_thumb8))
                                    .flatten();
                                self.motion_art.dispatched_with_cover = cover_thumb.is_some();
                                if cover_thumb.is_some() {
                                    self.motion_art.retry_on_cover_gen = None;
                                }
                                if let Some(live) = self.live.as_ref() {
                                    live.motion.request(
                                        generation,
                                        tk,
                                        title,
                                        artist.clone(),
                                        album.clone(),
                                        duration_ms,
                                        cover_thumb,
                                        true,
                                        self.display.motion_cache_mb,
                                        quality,
                                    );
                                }
                            }
                        }
                        _ => {
                            self.motion_art.debounce_deadline_ms = Some((generation, mono_now + 700.0));
                        }
                    }
                }
                if let Some(ans) = motion_answer {
                    if let Some(path) = ans.file {
                        let reuse_live = self.motion_art.same_album_hold_since_ms.is_some()
                            && self.motion_art.active_path.as_ref() == Some(&path)
                            && self.scene.as_ref().is_some_and(PlayerScene::has_motion_frame);
                        if reuse_live {
                            // Exact same motion file on the same album: rebind generation
                            // in-place without reopening the decoder or flashing static art.
                            self.motion_art.same_album_hold_since_ms = None;
                            self.motion_art.video_gen = Some(ans.generation);
                            self.motion_art.retry_on_cover_gen = None;
                            self.motion_art.active_album =
                                state::normalize_motion_album_key(&album, &artist);
                            if let Some(scene) = self.scene.as_mut() {
                                scene.set_motion_track_gen(Some(ans.generation));
                            }
                        } else {
                            self.motion_art.pending_path = Some((ans.generation, path));
                            self.motion_art.same_album_hold_since_ms = None;
                            self.motion_art.retry_on_cover_gen = None;
                        }
                    } else if ans.inconclusive && !self.motion_art.dispatched_with_cover {
                        self.motion_art.retry_on_cover_gen = Some(ans.generation);
                    } else if self.motion_art.same_album_hold_since_ms.is_some() {
                        // Definitive miss for the incoming track: retire the held motion cover.
                        self.motion_art.fade = 0.0;
                        self.motion_art.same_album_hold_since_ms = None;
                        self.motion_art.needs_clear = true;
                        self.motion_art.video_gen = None;
                        self.motion_art.active_path = None;
                        self.motion_art.active_album = None;
                        if let Some(scene) = self.scene.as_mut() {
                            scene.clear_motion();
                        }
                    }
                }
            }
        }
        if let Some(rx) = self.pending_import_rx.take() {
            match rx.try_recv() {
                Ok(Some(path)) => {
                    self.import_lyric_file(&path, false);
                }
                Ok(None) => {}
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    self.pending_import_rx = Some(rx);
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {}
            }
        }
        if let Some(rx) = self.pending_folder_rx.take() {
            match rx.try_recv() {
                Ok(Some(dir)) => {
                    let dir_str = dir.to_string_lossy().to_string();
                    self.change_setting(oly_core::config::keys::LYRICS_CUSTOM_DIR, serde_json::json!(dir_str));
                    if let Some(live) = self.live.as_ref() {
                        live.local_folder.set_dir(Some(dir));
                    }
                    self.settings.status = "已设置本地歌词扫描目录，正在后台建立索引…".into();
                }
                Ok(None) => {}
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    self.pending_folder_rx = Some(rx);
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {}
            }
        }
        if let Some(rx) = self.pending_data_dir_rx.take() {
            match rx.try_recv() {
                Ok(Some(dir)) => {
                    let msg = self.relocate_data_dir(Some(&dir));
                    self.settings.status = msg;
                    self.children.sync_settings_child_config = true;
                }
                Ok(None) => {}
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    self.pending_data_dir_rx = Some(rx);
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {}
            }
        }
        if let Some(rx) = self.pending_apple_login_rx.take() {
            match rx.try_recv() {
                Ok(Ok((token, storefront))) => {
                    oly_engine::apple_music::set_auth(Some(oly_engine::apple_music::AppleMusicAuth {
                        media_user_token: token,
                        storefront: storefront.clone(),
                        expired: false,
                    }));
                    let cur_order: Vec<String> = self
                        .settings
                        .config
                        .pointer("/lyrics/sourceOrder")
                        .and_then(|v| v.as_array())
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|v| v.as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default();
                    let next_order =
                        oly_engine::picker::SortPolicy::insert_apple_music_into_order(&cur_order);
                    self.change_setting(
                        "lyrics.sourceOrder",
                        serde_json::Value::Array(
                            next_order.into_iter().map(serde_json::Value::String).collect(),
                        ),
                    );
                    self.change_setting(
                        "lyrics.enabledSources.applemusic",
                        serde_json::Value::Bool(true),
                    );
                    if let Some(live) = self.live.as_mut() {
                        live.search.clear_cache();
                        if let Some(track) = live.track.clone() {
                            live.search.request(live.model.generation(), track, None);
                        }
                    }
                    let sf_label = oly_engine::apple_music::storefront_label(&storefront);
                    self.settings.status = format!("已登录 Apple Music（{sf_label}），可自由拖动调整排序");
                    self.children.sync_settings_child_config = true;
                }
                Ok(Err(err)) => {
                    if err == oly_platform_win::apple_webview::ERR_WEBVIEW2_UNAVAILABLE {
                        self.settings.modal = Some(crate::player::settings::SettingsModal::AppleMusicToken {
                            draft: oly_ui::text_input::TextFieldState::default().with_max_chars(0),
                        });
                        self.settings.status = "未检测到 Edge WebView2，请手动粘贴 Media-User-Token".into();
                    } else {
                        self.settings.status = err;
                    }
                    self.children.sync_settings_child_config = true;
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => {
                    self.pending_apple_login_rx = Some(rx);
                }
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {}
            }
        }
        let desktop_vol_active = self.children.desktop_child.is_some() || self.wp.active;
        if self.tool.panels().volume_open || desktop_vol_active {
            if !self.volume.app().is_empty() && active_app != self.volume.app() {
                if self.tool.panels().volume_open {
                    self.close_volume_panel();
                } else if !active_app.is_empty() {
                    self.open_live_volume(mono_now);
                } else {
                    self.vol_sync.read_id = None;
                    self.vol_sync.read_deadline_ms = None;
                    self.volume = VolumePanel::open("", None, VolumeSource::Internal);
                    self.volume.on_error();
                }
            } else {
                for ev in vol_events {
                    if self.vol_sync.read_id == Some(ev.request_id) {
                        self.vol_sync.read_id = None;
                        self.vol_sync.read_deadline_ms = None;
                        let src = if ev.mode == "player" {
                            VolumeSource::Internal
                        } else {
                            VolumeSource::AppMixer
                        };
                        if ev.available {
                            if let Some(frac) = ev.value {
                                let pct = (f64::from(frac) * 100.0).clamp(0.0, 100.0);
                                self.volume.on_read(Some(pct), src);
                                if !ev.app.trim().is_empty() {
                                    self.vol_sync.cached = Some((ev.app, pct));
                                }
                            } else {
                                self.volume.on_error();
                            }
                        } else {
                            self.volume.on_error();
                        }
                    }
                }
                if self.vol_sync.is_read_timed_out(mono_now) {
                    self.vol_sync.clear_read();
                    self.volume.on_timeout();
                }
                if let Some(write) = self.volume.tick(mono_now) {
                    self.send_volume_write(write);
                }
            }
        }
    }

    pub(super) fn clear_lyrics_document_state(&mut self, idle_reset: bool) {
        self.doc = None;
        self.doc_provider.clear();
        self.doc_identity = None;
        self.doc_auto_picked = false;
        self.auto_pick_persisted = false;
        self.lines.clear();
        self.rows.clear();
        self.trans.rows_rev = self.trans.rows_rev.wrapping_add(1);
        self.amll_doc_rev = self.amll_doc_rev.wrapping_add(1);
        self.children.desktop_rows_cache = Arc::new(Vec::new());
        self.lyrics_auto_hidden = idle_reset;
        self.lyrics_user_force_shown = false;
        self.bottom_text.clear();
        self.focus_controller.reset();
        self.interlude_dots.clear_interlude(true);
        self.bottom_motion = None;
        self.bottom_alpha = 0.2;
        self.bottom_target_alpha = 0.2;
        self.browse_state = None;
        self.scroll = ScrollSurface::new();
        self.follow = model::FollowMotion::default();
        self.group_motion.clear();
        self.group_bg_slide.clear();
        self.group_bg_alpha.clear();
        self.group_passed_alpha.clear();
        self.main_scale.clear();
        self.bg_scale.clear();
        self.picked = usize::MAX;
    }

    pub(super) fn has_any_cover(&self) -> bool {
        self.cover_surface.is_some()
            || self.cover.is_some()
            || self
                .scene
                .as_ref()
                .is_some_and(|s| s.has_static_cover() || s.has_motion_frame())
    }

    /// True when artwork is active and NOT currently fading out toward idle.
    pub(super) fn has_active_cover(&self) -> bool {
        !self.presence.pending_cover_clear && self.has_any_cover()
    }

    /// Begins a smooth playing -> idle dissolve; defers GPU cover/background teardown
    /// until `immersion_alpha` and `cover_presence` both settle to 0.
    pub(super) fn begin_cover_fade_out(&mut self) {
        if self.frames <= 1
            || self.cfg.capture_rgba.is_some()
            || (self.presence.immersion_alpha <= 0.002 && self.presence.cover_presence <= 0.002)
        {
            self.presence.pending_cover_clear = false;
            self.clear_stale_cover();
            return;
        }
        self.presence.pending_cover_clear = true;
        self.cover_accent_hex = None;
    }

    pub(super) fn clear_stale_cover(&mut self) {
        self.presence.pending_cover_clear = false;
        self.cover = None;
        self.cover_accent_hex = None;
        self.motion_art.bg_cover_hash = None;
        self.motion_art.bg_cover_gen = None;
        self.motion_art.cover_fade = 1.0;
        self.motion_art.fade = 0.0;
        self.motion_art.frozen_for_switch = false;
        self.motion_art.frozen_since_ms = None;
        self.motion_art.video_gen = None;
        self.cover_dirty = true;
        if let Some(scene) = self.scene.as_mut() {
            scene.clear_cover();
        }
    }

    pub(super) fn install_cover(&mut self, mut cover: Cover, track_gen: Option<u64>, update_background: bool) {
        self.presence.pending_cover_clear = false;
        let retire_motion = self.motion_art.same_album_hold_since_ms.is_none()
            && state::should_retire_motion(
                update_background,
                self.motion_art.frozen_for_switch,
                self.motion_art.video_gen,
                track_gen,
            );
        if self.motion_art.bg_cover_hash == Some(cover.sig)
            && (self.cover_surface.is_some() || self.cover.is_some())
        {
            if track_gen.is_some() {
                self.motion_art.bg_cover_gen = track_gen;
            }
            if retire_motion {
                self.motion_art.fade = 0.0;
                self.motion_art.frozen_for_switch = false;
                self.motion_art.frozen_since_ms = None;
                self.motion_art.needs_clear = false;
                self.motion_art.video_gen = None;
                if let Some(scene) = self.scene.as_mut() {
                    scene.clear_motion();
                }
            }
            if let Some(scene) = self.scene.as_mut() {
                scene.set_static_cover_gen(track_gen);
            }
            return;
        }
        let had_visible = self.cover_surface.is_some()
            || self
                .scene
                .as_ref()
                .is_some_and(|s| s.has_static_cover() || s.has_motion_frame());
        self.motion_art.cover_fade = if had_visible { 0.0 } else { 1.0 };
        self.motion_art.bg_cover_hash = Some(cover.sig);
        if track_gen.is_some() {
            self.motion_art.bg_cover_gen = track_gen;
        }
        if retire_motion {
            self.motion_art.fade = 0.0;
            self.motion_art.frozen_for_switch = false;
            self.motion_art.frozen_since_ms = None;
            self.motion_art.needs_clear = false;
            self.motion_art.video_gen = None;
        }
        let Some(scene) = self.scene.as_mut() else {
            return;
        };
        if let Err(error) =
            scene.set_cover_with_options(&mut cover, track_gen, update_background, retire_motion)
        {
            log::warn!("background artwork: {error:#}");
        }
        self.cover_dirty = true;
        self.cover_accent_hex = cover.accent_hex;
        self.cover = Some(cover);
    }

    /// Advances the replay clock. A live source would feed the same fields from
    /// the shell; the view never branches on where they came from.
    pub(super) fn advance(&mut self, now_ms: f64, live_now_ms: f64) {
        if self.source == Source::Live {
            self.poll_live(now_ms, live_now_ms);
            self.sync_smart_translation();
            self.last_ms = now_ms;
            return;
        }
        let dt = if self.last_ms <= 0.0 {
            0.0
        } else {
            (now_ms - self.last_ms).clamp(0.0, 250.0)
        };
        self.last_ms = now_ms;
        if self.playing {
            self.position_ms += dt;
            if self.duration_ms > 0.0 && self.position_ms > self.duration_ms {
                self.position_ms = 0.0;
            }
        }
    }
}
