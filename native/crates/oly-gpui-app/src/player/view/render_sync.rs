use super::*;

pub(super) struct DdaStepResult {
    pub(super) want_dda: bool,
    pub(super) dda_frame: Option<oly_ui::dda::DdaFrame>,
    pub(super) dda_backdrop_surface: Option<CustomSurfaceHandle>,
    pub(super) dda_changed: bool,
    pub(super) dda_origin_changed: bool,
    pub(super) dda_window_glass: Option<(crate::player::ui_v2::OverlayGlassHandle, f32, f32)>,
}

impl PlayerView {
    /// Processes deferred window actions (minimize, close dialog, wallpaper enter/exit,
    /// desktop lyrics, sidecar settings). Returns `true` when this settings host window
    /// has closed itself and `render()` should return early.
    pub(super) fn process_pending_window_actions(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if self.pending_minimize {
            self.pending_minimize = false;
            window.minimize_window();
        }
        if let Some(msg) = crate::updater::global().take_notice() {
            self.settings.status = msg;
        }
        if let Some(msg) = crate::poll::global().take_notice() {
            self.settings.status = msg;
        }
        let completed_votes = crate::poll::global().take_completed_votes();
        if !completed_votes.is_empty() {
            let mut voted = serde_json::Map::new();
            for (poll_id, option_ids) in completed_votes {
                let val = if option_ids.len() == 1 {
                    serde_json::Value::String(option_ids[0].clone())
                } else {
                    serde_json::Value::Array(
                        option_ids.into_iter().map(serde_json::Value::String).collect(),
                    )
                };
                voted.insert(poll_id, val);
            }
            let patch = serde_json::json!({ "poll": { "votedPolls": voted } });
            if let Some(live) = self.live.as_ref() {
                let _ = live.config.patch(patch.clone());
            }
            oly_core::config::merge(&mut self.settings.config, patch);
            self.children.sync_settings_child_config = true;
        }
        if crate::updater::global().take_restart_ready() {
            self.pending_quit = true;
        }
        if let Some(res) = self.children.close_dialog_bridge.take_result() {
            self.children.close_dialog = None;
            if res.remember {
                self.change_setting(
                    "window.closeAction",
                    serde_json::json!(res.choice.as_config_str()),
                );
            }
            match res.choice {
                crate::player::close_dialog::CloseChoice::MinimizeToTray => {
                    self.minimize_to_tray(window, cx);
                }
                crate::player::close_dialog::CloseChoice::Quit => {
                    self.pending_quit = true;
                }
            }
        }
        if self.settings_host.is_none() && self.main_hwnd.is_none() {
            self.main_hwnd = oly_ui::win32_window::hwnd_from_window(window);
        }
        if self.children.pending_minimize_to_tray {
            self.children.pending_minimize_to_tray = false;
            self.minimize_to_tray(window, cx);
        }
        if self.pending_quit {
            self.pending_quit = false;
            self.quit_app(cx);
        }
        if self.settings_host.is_none() {
            if self.wp.pending_exit {
                self.wp.pending_exit = false;
                self.exit_wallpaper_mode(cx, true);
            }
            if self.wp.pending_enter {
                self.wp.pending_enter = false;
                let this = cx.entity().downgrade();
                window.defer(cx, move |w, cx| {
                    let _ = this.update(cx, |pv, cx| {
                        pv.enter_wallpaper_mode(w, cx);
                    });
                });
            }
            self.tick_wallpaper(cx);
            if self.children.pending_close_dialog {
                self.children.pending_close_dialog = false;
                let this = cx.entity().downgrade();
                window.defer(cx, move |w, cx| {
                    let _ = this.update(cx, |pv, cx| {
                        pv.open_close_confirm_dialog(w, cx);
                    });
                });
            }
            if self.children.pending_desktop_lyrics {
                self.children.pending_desktop_lyrics = false;
                let this = cx.entity().downgrade();
                window.defer(cx, move |w, cx| {
                    let _ = this.update(cx, |pv, cx| {
                        if !pv.close_desktop_child(cx) {
                            pv.open_desktop_lyrics_window_cx(w.scale_factor().max(0.5), cx);
                        }
                    });
                });
            }
        }
        if self.children.pending_settings_after_mode.is_some()
            && self.pending_mode.is_none()
            && self.mode_transition.is_none()
            && self.tool.mode() == Some(Mode::Lyrics)
        {
            self.children.pending_settings_window = self.children.pending_settings_after_mode.take();
        }
        if let Some(page) = self.children.pending_settings_window.take() {
            let this = cx.entity().downgrade();
            window.defer(cx, move |w, cx| {
                let _ = this.update(cx, |pv, cx| {
                    pv.open_settings_window(page, w, cx);
                });
            });
        }
        if self.children.editor_child.is_some() {
            self.children
                .editor_bridge
                .update_play_state(self.lyric_time(), self.playing);
        }
        if let Some(row_idx) = self.children.pending_editor_row.take() {
            let this = cx.entity().downgrade();
            window.defer(cx, move |w, cx| {
                let _ = this.update(cx, |pv, cx| {
                    pv.open_lyric_editor_window(row_idx, w, cx);
                });
            });
        }
        if self.settings_host.is_some() && !self.settings.open && !self.panel_motion[3].visible() {
            self.glass.destroy_all(window);
            self.window_shadow.detach();
            window.remove_window();
            return true;
        }
        false
    }

    pub(super) fn step_pending_mode_transition(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.settings_host.is_none() {
            let effective_top = self.always_on_top && !window.is_fullscreen();
            if self.applied_always_on_top != Some(effective_top) {
                if let Some(hwnd) = oly_ui::win32_window::hwnd_from_window(window) {
                    oly_ui::win32_window::set_always_on_top(hwnd, effective_top);
                    self.applied_always_on_top = Some(effective_top);
                }
            }
            if let Some(mode) = self.pending_mode.take() {
                if let Some(child) = self.children.settings_child.take() {
                    let _ = child.update(cx, |_, w, _| w.remove_window());
                }
                let target_shape = crate::player::transition::WindowShape::from_u8(mode);
                let cur_logical = crate::player::transition::WindowShape::from_mode(
                    self.tool.mode().unwrap_or(Mode::Window),
                    window.is_fullscreen(),
                );
                let same_target = cur_logical == target_shape && self.mode_transition.is_none();
                let already_going = self
                    .mode_transition
                    .as_ref()
                    .is_some_and(|t| t.to_shape == target_shape);
                if !same_target && !already_going {
                    let wb = window.bounds();
                    let cur_rect = crate::player::transition::RectF::new(
                        f32::from(wb.origin.x),
                        f32::from(wb.origin.y),
                        f32::from(wb.size.width),
                        f32::from(wb.size.height),
                    );
                    if self.mode_transition.is_none() {
                        self.geometry_memory.record_leaving(cur_logical, cur_rect);
                        if cur_logical == crate::player::transition::WindowShape::Window
                            && !window.is_fullscreen()
                        {
                            self.wide_size = Some((cur_rect.w, cur_rect.h));
                        }
                    }
                    if target_shape == crate::player::transition::WindowShape::Fullscreen
                        && !window.is_fullscreen()
                    {
                        self.pre_fullscreen_mode = match cur_logical {
                            crate::player::transition::WindowShape::Mini => 0,
                            crate::player::transition::WindowShape::Lyrics => 1,
                            _ => 2,
                        };
                    }
                    let screen_area = window.display(cx).map(|d| {
                        let b = d.bounds();
                        crate::player::transition::RectF::new(
                            f32::from(b.origin.x),
                            f32::from(b.origin.y),
                            f32::from(b.size.width),
                            f32::from(b.size.height),
                        )
                    });
                    let work_area = window.display(cx).map(|d| {
                        let b = d.visible_bounds();
                        crate::player::transition::RectF::new(
                            f32::from(b.origin.x),
                            f32::from(b.origin.y),
                            f32::from(b.size.width),
                            f32::from(b.size.height),
                        )
                    });
                    self.close_volume_panel();
                    self.mode_bar_open = false;
                    self.cover_bar_open = false;
                    self.tool.set_more_open(false);
                    self.picker_open = false;
                    self.settings.open = false;
                    self.settings.close_choice();
                    let now_ms = self.now_ms();
                    self.chrome_wake_ms = if target_shape == crate::player::transition::WindowShape::Lyrics {
                        -10_000.0
                    } else {
                        now_ms
                    };
                    if target_shape == crate::player::transition::WindowShape::Lyrics {
                        self.portrait_header_wake_ms = now_ms;
                    }
                    self.cursor_idle_ms = now_ms;
                    let from_shape = self
                        .mode_transition
                        .as_ref()
                        .filter(|t| {
                            t.to_shape != crate::player::transition::WindowShape::Fullscreen
                                || window.is_fullscreen()
                        })
                        .map(|t| t.to_shape)
                        .unwrap_or(cur_logical);
                    let captured_portrait_morph =
                        if from_shape == crate::player::transition::WindowShape::Lyrics {
                            self.portrait_morph.position().clamp(0.0, 1.0) as f32
                        } else {
                            1.0
                        };
                    self.tool.on_mode_changed(target_shape.to_mode());
                    if target_shape == crate::player::transition::WindowShape::Lyrics {
                        // Entering portrait Lyrics mode always starts in Lyrics state (1.0).
                        self.portrait_target = 1.0;
                        self.portrait_morph.set_position(1.0);
                        self.portrait_morph.set_target_position(1.0);
                    }
                    self.portrait_drag = None;
                    self.cover_swipe_spring.set_position(0.0);
                    self.cover_swipe_spring.set_target_position(0.0);
                    self.sync_profile_display();
                    let target_area = if target_shape == crate::player::transition::WindowShape::Fullscreen {
                        screen_area.or(work_area)
                    } else {
                        work_area
                    };
                    let target_rect = crate::player::transition::transition_target(
                        cur_rect,
                        from_shape,
                        target_shape,
                        self.wide_size.unwrap_or((1280.0, 840.0)),
                        target_area,
                        self.geometry_memory.wide_bounds,
                        self.geometry_memory.compact_origin,
                        self.geometry_memory.lyrics_size,
                    );
                    let mut tr = crate::player::transition::ModeTransition::new(
                        from_shape,
                        target_shape,
                        cur_rect,
                        target_rect,
                    );
                    tr.start_portrait_morph = captured_portrait_morph;
                    self.mode_transition = Some(tr);
                }
            }
        }
    }

    pub(super) fn resolve_frame_mode_and_bounds(
        &mut self,
        window: &mut Window,
    ) -> (Mode, f32, f32, bool) {
        let mut render_mode = if self.wp.active {
            Mode::Window
        } else {
            self.tool.mode().unwrap_or(Mode::Window)
        };
        let mut content_alpha = 1.0_f32;
        let mut chrome_alpha = 1.0_f32;
        let step_now = self.now_ms();
        let mut render_fullscreen = window.is_fullscreen();
        // Release native aspect lock before stepping any mode morph or entering wallpaper/fullscreen
        // so WM_WINDOWPOSCHANGING / WM_GETMINMAXINFO never clamp transition bounds.
        if self.aspect_resize_lock.is_some()
            && (self.mode_transition.is_some()
                || self.pending_mode.is_some()
                || self.wp.active
                || render_fullscreen)
        {
            if let Some(hwnd) = self
                .main_hwnd
                .or_else(|| oly_ui::win32_window::hwnd_from_window(window))
            {
                self.aspect_resize_lock = None;
                oly_ui::win32_window::set_aspect_resize_lock(hwnd, None, window.scale_factor());
            }
        }
        self.active_compact_morph = None;
        if let Some(tr) = self.mode_transition.as_mut() {
            let step = tr.step(step_now, window.is_fullscreen());
            render_mode = step.render_mode;
            content_alpha = step.content_alpha;
            chrome_alpha = step.chrome_alpha;
            self.active_compact_morph = step.compact_progress.map(|(p, t)| CompactMorph {
                from: tr.from_shape,
                to: tr.to_shape,
                p,
                t,
                start_portrait_morph: tr.start_portrait_morph,
            });
            render_fullscreen = if step.finished {
                tr.to_shape == crate::player::transition::WindowShape::Fullscreen
            } else {
                tr.render_fullscreen(window.is_fullscreen(), step_now)
            };
            if let Some(b) = step.bounds {
                window.set_bounds(gpui::Bounds {
                    origin: point(px(b.x), px(b.y)),
                    size: gpui::size(px(b.w), px(b.h)),
                });
            }
            if step.trigger_fullscreen_toggle {
                window.toggle_fullscreen();
            }
            if step.finished {
                let landed_lyrics = tr.to_shape == crate::player::transition::WindowShape::Lyrics;
                self.mode_transition = None;
                self.active_compact_morph = None;
                if landed_lyrics {
                    self.chrome_wake_ms = -10_000.0;
                } else {
                    self.portrait_target = 1.0;
                    self.portrait_morph.set_position(1.0);
                    self.portrait_morph.set_target_position(1.0);
                }
            }
        }
        if !self.wp.active
            && window.is_visible()
            && self.tool.mode() == Some(Mode::Mini)
            && self.pending_mode.is_none()
            && self.mode_transition.is_none()
        {
            let h = if self.settings.open || self.panel_motion[3].visible() {
                650.0
            } else {
                176.0
            };
            if (f32::from(window.viewport_size().height) - h).abs() > 0.5 {
                window.resize(gpui::size(px(380.0), px(h)));
            }
        }
        if !self.wp.active
            && self.settings_host.is_none()
            && !window.is_fullscreen()
            && self
                .mode_transition
                .as_ref()
                .is_none_or(|t| !t.involves_fullscreen())
        {
            if self.pending_lyrics_size_reset {
                self.pending_lyrics_size_reset = false;
                if self.tool.mode() == Some(Mode::Lyrics) && self.mode_transition.is_none() {
                    let wb = window.bounds();
                    let cur = crate::player::transition::RectF::new(
                        f32::from(wb.origin.x),
                        f32::from(wb.origin.y),
                        f32::from(wb.size.width),
                        f32::from(wb.size.height),
                    );
                    let target = crate::player::transition::RectF::new(
                        cur.x,
                        cur.y,
                        crate::player::transition::MINI_WIDTH,
                        crate::player::transition::LYRICS_HEIGHT,
                    );
                    if (cur.w - target.w).abs() > 1.0 || (cur.h - target.h).abs() > 1.0 {
                        let mut tr = crate::player::transition::ModeTransition::new(
                            crate::player::transition::WindowShape::Lyrics,
                            crate::player::transition::WindowShape::Lyrics,
                            cur,
                            target,
                        );
                        tr.morph_ms = 280.0;
                        self.mode_transition = Some(tr);
                    }
                }
            }
            let allow_resize = self.tool.mode() != Some(Mode::Mini);
            if window.is_resizable() != allow_resize {
                window.set_resizable(allow_resize);
            }
            let sf = window.scale_factor();
            let sf_key = (sf * 100.0).round() as u32;
            let want_aspect_mode = if self.mode_transition.is_none()
                && self.pending_mode.is_none()
                && self.cfg.capture_rgba.is_none()
                && self.cfg.scenario.is_none()
            {
                match self.tool.mode() {
                    Some(Mode::Album) => Some((Mode::Album, sf_key)),
                    Some(Mode::Lyrics) => Some((Mode::Lyrics, sf_key)),
                    _ => None,
                }
            } else {
                None
            };
            if let Some(hwnd) = self
                .main_hwnd
                .or_else(|| oly_ui::win32_window::hwnd_from_window(window))
            {
                // Keep native aspect lock in sync with settled Album / Lyrics mode so drags and
                // Windows snap/arrange heuristics can never collapse or stretch the portrait frame.
                if self.aspect_resize_lock != want_aspect_mode {
                    self.aspect_resize_lock = want_aspect_mode;
                    let lock = want_aspect_mode.map(|(m, _)| match m {
                        Mode::Album => oly_ui::win32_window::AspectResizeLock {
                            aspect: 1.0,
                            min_w_dip: crate::player::transition::ALBUM_MIN_SIZE,
                            max_w_dip: crate::player::transition::ALBUM_MAX_SIZE,
                        },
                        _ => oly_ui::win32_window::AspectResizeLock {
                            aspect: crate::player::transition::LYRICS_ASPECT,
                            min_w_dip: crate::player::transition::LYRICS_MIN_WIDTH,
                            max_w_dip: crate::player::transition::LYRICS_MAX_WIDTH,
                        },
                    });
                    oly_ui::win32_window::set_aspect_resize_lock(hwnd, lock, sf);
                }
            }
            if window.is_visible()
                && matches!(self.tool.mode(), Some(Mode::Lyrics | Mode::Album))
                && self.mode_transition.is_none()
                && self.pending_mode.is_none()
                && self.cfg.capture_rgba.is_none()
                && self.cfg.scenario.is_none()
                && !oly_ui::win32_window::is_left_mouse_down()
            {
                let vp = window.viewport_size();
                let vw = f32::from(vp.width);
                let vh = f32::from(vp.height);
                let (aspect, min_w, mut max_w) = match self.tool.mode() {
                    Some(Mode::Album) => (
                        1.0_f32,
                        crate::player::transition::ALBUM_MIN_SIZE,
                        crate::player::transition::ALBUM_MAX_SIZE,
                    ),
                    _ => (
                        crate::player::transition::LYRICS_ASPECT,
                        crate::player::transition::LYRICS_MIN_WIDTH,
                        crate::player::transition::LYRICS_MAX_WIDTH,
                    ),
                };
                if let Some(hwnd) = self
                    .main_hwnd
                    .or_else(|| oly_ui::win32_window::hwnd_from_window(window))
                {
                    if let Some((_, (wl, wt, wr, wb))) =
                        oly_ui::win32_window::window_monitor_work_rect_physical(hwnd)
                    {
                        let sf_safe = sf.max(0.5);
                        let work_w = ((wr - wl).max(200) as f32) / sf_safe;
                        let work_h = ((wb - wt).max(200) as f32) / sf_safe;
                        let cap = (work_w * 0.92).min(work_h * 0.92 * aspect);
                        max_w = max_w.min(cap).max(min_w);
                    }
                }
                let target_w = vw.clamp(min_w, max_w).round();
                let target_h = (target_w / aspect).round();
                if (vw - target_w).abs() > 2.5 || (vh - target_h).abs() > 2.5 {
                    window.resize(gpui::size(px(target_w), px(target_h)));
                }
            }
            if window.is_visible()
                && self.tool.mode() == Some(Mode::Lyrics)
                && self.mode_transition.is_none()
                && self.pending_mode.is_none()
                && self.cfg.capture_rgba.is_none()
                && self.cfg.scenario.is_none()
            {
                let vp = window.viewport_size();
                let clamped = crate::player::transition::clamp_lyrics_size(f32::from(vp.width));
                if (f32::from(vp.height) - clamped.1).abs() <= 4.0 {
                    let saved = self.geometry_memory.lyrics_size.unwrap_or((
                        crate::player::transition::MINI_WIDTH,
                        crate::player::transition::LYRICS_HEIGHT,
                    ));
                    if (clamped.0 - saved.0).abs() >= 2.0 {
                        self.geometry_memory.lyrics_size = Some(clamped);
                        self.pending_lyrics_size_save = Some((clamped, step_now + 450.0));
                    }
                }
            }
            if let Some(((lw, lh), due)) = self.pending_lyrics_size_save {
                if step_now >= due && !oly_ui::win32_window::is_left_mouse_down() {
                    self.pending_lyrics_size_save = None;
                    let patch = serde_json::json!({
                        "window": { "lyricsWidth": lw.round() as i32, "lyricsHeight": lh.round() as i32 }
                    });
                    if let Some(live) = self.live.as_ref() {
                        let _ = live.config.patch(patch.clone());
                    }
                    oly_core::config::merge(&mut self.settings.config, patch);
                    self.children.sync_settings_child_config = true;
                }
            }
            if window.is_visible()
                && self.tool.mode() == Some(Mode::Window)
                && self.mode_transition.is_none()
                && self.pending_mode.is_none()
                && self.cfg.capture_rgba.is_none()
                && self.cfg.scenario.is_none()
                && !oly_ui::win32_window::is_left_mouse_down()
            {
                let vp = window.viewport_size();
                let vw = f32::from(vp.width);
                let vh = f32::from(vp.height);
                if vw < 758.0 || vh < 498.0 {
                    window.resize(gpui::size(px(vw.max(760.0)), px(vh.max(500.0))));
                }
            }
        }
        if self.settings_host.is_none() {
            let sf = window.scale_factor();
            let sf_key = (sf * 100.0).round() as u32;
            let want_min_track = if !self.wp.active
                && !window.is_fullscreen()
                && self.cfg.capture_rgba.is_none()
                && self.cfg.scenario.is_none()
                && self.tool.mode() == Some(Mode::Window)
                && self.mode_transition.is_none()
                && self.pending_mode.is_none()
            {
                Some(sf_key)
            } else {
                None
            };
            if self.window_min_track_lock != want_min_track {
                if let Some(hwnd) = self
                    .main_hwnd
                    .or_else(|| oly_ui::win32_window::hwnd_from_window(window))
                {
                    self.window_min_track_lock = want_min_track;
                    oly_ui::win32_window::set_min_track_size(
                        hwnd,
                        want_min_track.map(|_| (760.0, 500.0)),
                        sf,
                    );
                }
            }
        }
        (render_mode, content_alpha, chrome_alpha, render_fullscreen)
    }

    pub(super) fn sync_frame_runtime_and_children(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> (f64, f64, f64) {
        let bounds=window.window_bounds();
        if Some(bounds)!=self.last_window_bounds {log::debug!("[window-input] bounds={bounds:?}");self.last_window_bounds=Some(bounds);}
        if let Some(at) = self.cfg.freeze_ms {
            self.playing = false;
            self.position_ms = at;
        }
        let now = self.now_ms();
        let dt = if self.last_ms <= 0.0 {
            0.0
        } else {
            (now - self.last_ms).clamp(0.0, 250.0)
        };
        if self.settings.open
            || self.settings_host.is_some()
            || self.frames == 0
            || self.frames % 120 == 0
        {
            let displays = cx.displays();
            if self.settings_host.is_none() {
                self.settings.display_count = displays.len().max(1);
            }
            self.settings.max_display_hz = displays
                .into_iter()
                .filter_map(|d| d.refresh_interval())
                .chain(window.refresh_interval(cx))
                .filter_map(|iv| {
                    let secs = iv.as_secs_f64();
                    (secs.is_finite() && secs > 0.0).then(|| (1.0 / secs).round() as u32)
                })
                .max();
        }
        if self.settings_host.is_none() {
            self.settings.has_local_lyrics = self
                .live
                .as_ref()
                .is_some_and(|l| l.custom_lyrics.has_any() || l.local_folder.has_any());
            let cur_wp_disp_val = self.settings.value(oly_core::config::keys::WINDOW_WALLPAPER_DISPLAY);
            let cur_wp_disp = cur_wp_disp_val.as_str().unwrap_or("primary");
            if !self.wp.last_display.is_empty()
                && cur_wp_disp != self.wp.last_display
                && self.wp.active
            {
                self.wp.pending_reattach = true;
            }
            if cur_wp_disp != self.wp.last_display {
                self.wp.last_display = cur_wp_disp.to_string();
            }
            if self.wp.active {
                let taskbar_gen = self
                    .children.wallpaper_bridge
                    .taskbar_recreated_gen
                    .load(std::sync::atomic::Ordering::SeqCst);
                if self.wp.pending_reattach || taskbar_gen != self.wp.attached_gen {
                    self.wp.pending_reattach = false;
                    self.wp.attached_gen = taskbar_gen;
                    if let (Some(hwnd), Some(target)) =
                        (self.main_hwnd, self.resolve_wallpaper_display(window, cx))
                    {
                        let b = target.bounds();
                        let sf = window.scale_factor().max(1.0);
                        let phys_rect = (
                            (f32::from(b.origin.x) * sf).round() as i32,
                            (f32::from(b.origin.y) * sf).round() as i32,
                            (f32::from(b.size.width).max(1.0) * sf).round().max(1.0) as i32,
                            (f32::from(b.size.height).max(1.0) * sf).round().max(1.0) as i32,
                        );
                        self.wp.target_phys = phys_rect;
                        let (x, y, w_px, h_px) = phys_rect;
                        window.defer(cx, move |_, _| {
                            crate::player::wallpaper::win32_workerw::attach_to_workerw(
                                hwnd, x, y, w_px, h_px,
                            );
                        });
                    }
                }
                if now - self.wp.last_occlusion_ms >= 260.0 {
                    self.wp.last_occlusion_ms = now;
                    let own = self.children.wallpaper_bridge.own_hwnds();
                    let pause_on_occlude = self
                        .settings
                        .value(oly_core::config::keys::WINDOW_WALLPAPER_PAUSE_ON_OCCLUDE)
                        .as_bool()
                        .unwrap_or(true);
                    let extra_ignore: Vec<String> = self
                        .settings
                        .value(oly_core::config::keys::WINDOW_WALLPAPER_OCCLUSION_IGNORE)
                        .as_array()
                        .map(|arr| {
                            arr.iter()
                                .filter_map(|v| v.as_str().map(str::to_string))
                                .collect()
                        })
                        .unwrap_or_default();
                    self.wp.occluded =
                        crate::player::wallpaper::win32_workerw::is_desktop_occluded_or_locked(
                            self.wp.target_phys,
                            &own,
                            pause_on_occlude,
                            &extra_ignore,
                        );
                }
                self.wp.update_sleep_state(self.playing, now);
            } else {
                self.wp.update_sleep_state(self.playing, now);
            }
        }
        self.settings.tick(now);
        if let Some(host)=self.settings_host.as_mut(){
            if host.last_config!=self.settings.config{
                let config=self.settings.config.clone();host.last_config=config.clone();
                let _=host.parent.update(cx,|parent,cx|{parent.settings.config=config;parent.sync_profile_display();parent.sync_desktop_bridge();cx.notify();});
            }
            if host.parent.upgrade().is_none(){self.settings.open=false;}
        }
        let live_now = if self.source == Source::Live { Self::live_now_ms() } else { now };
        self.advance(now, live_now);
        if self.settings_host.is_none() {
            if let Some(child_view) = self.children.settings_child_view.clone() {
                let push_config = self.children.sync_settings_child_config;
                self.children.sync_settings_child_config = false;
                let active_player = self.settings.active_player.clone();
                let profile = self.settings.profile;
                let display_mode_label = self.settings.display_mode_label;
                let track_artist = self
                    .live
                    .as_ref()
                    .and_then(|l| l.track.as_ref())
                    .map(oly_engine::strings::primary_artist)
                    .unwrap_or_default();
                let differs = push_config
                    || child_view.upgrade().is_some_and(|v| {
                        let r = v.read(cx);
                        r.settings.active_player != active_player
                            || r.settings.current_track_artist != track_artist
                            || r.settings.profile != profile
                            || r.settings.display_mode_label != display_mode_label
                    });
                if differs {
                    let config = push_config.then(|| self.settings.config.clone());
                    let status = push_config.then(|| self.settings.status.clone());
                    let apple_modal = if push_config
                        && matches!(
                            self.settings.modal,
                            Some(crate::player::settings::SettingsModal::AppleMusicToken { .. })
                        ) {
                        self.settings.modal.take()
                    } else {
                        None
                    };
                    let _ = child_view.update(cx, |v, cx| {
                        if let Some(config) = config {
                            v.settings.config = config.clone();
                            if let Some(host) = v.settings_host.as_mut() {
                                host.last_config = config;
                            }
                        }
                        if let Some(status) = status.filter(|s| !s.is_empty()) {
                            v.settings.status = status;
                        }
                        if let Some(modal) = apple_modal {
                            v.settings.modal = Some(modal);
                        }
                        v.settings.profile = profile;
                        v.settings.display_mode_label = display_mode_label;
                        v.sync_profile_display();
                        v.settings.active_player = active_player;
                        v.settings.current_track_artist = track_artist;
                        cx.notify();
                    });
                }
            } else {
                self.children.sync_settings_child_config = false;
            }
        }
        self.update_sync();
        self.frames += 1;
        (now, dt, live_now)
    }

    pub(super) fn step_offscreen_capture(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.cfg.capture_rgba.is_some() && !self.qa.captured {
            if self.qa.capture_ready {
                self.qa.captured = true;
                self.take_offscreen_capture(window);
                cx.quit();
            } else {
                // Pin the clock before the warm-up so every frame the capture
                // could read shows the same media time.
                self.playing = false;
                if let Some(at) = self.cfg.capture_at_ms {
                    self.position_ms = at;
                }
                // The background pass needs a few frames before its first
                // present texture has content, and the glyph atlas fills on
                // first use. Capturing frame 1 would copy a cleared target.
                if self.frames >= 30 {
                    self.qa.capture_ready = true;
                }
                window.request_animation_frame();
                cx.notify();
            }
        }
    }

    pub(super) fn step_dda_refraction(
        &mut self,
        m: &Metrics,
        _render_mode: Mode,
        scale: f32,
        immersion: bool,
        render_fullscreen: bool,
        window: &mut Window,
    ) -> DdaStepResult {
        // Experimental real-time desktop refraction (DXGI DDA): active only when
        // enabled in settings, after the first swapchain present (`self.frames >= 2`) and
        // after any `SW_HIDE -> SW_SHOW` restore completes a clean teardown + 2-frame warmup.
        if !window.is_visible() {
            self.glass.dda_visible_frames = 0;
        }
        if self.glass.dda_reset_pending {
            self.glass.dda_reset_pending = false;
            self.glass.dda_visible_frames = 0;
            self.glass.dda_backdrop.destroy(window);
            if let Some(mut old) = self.glass.dda_window.take() {
                old.destroy(window);
            }
            if let Some(hwnd) = oly_ui::win32_window::hwnd_from_window(window) {
                oly_ui::win32_window::set_exclude_from_capture(hwnd, false);
            }
            self.glass.dda_exclude_applied = false;
        } else if window.is_visible() {
            self.glass.dda_visible_frames = self.glass.dda_visible_frames.saturating_add(1);
        }
        let want_dda = self.display.desktop_refraction
            && self.frames >= 2
            && self.glass.dda_visible_frames >= 2
            && window.is_visible()
            && (!immersion || self.settings_host.is_some());
        if want_dda != self.glass.dda_exclude_applied {
            if let Some(hwnd) = oly_ui::win32_window::hwnd_from_window(window) {
                oly_ui::win32_window::set_exclude_from_capture(hwnd, want_dda);
                self.glass.dda_exclude_applied = want_dda;
            }
        }
        // Main-window (including fullscreen & wallpaper) scRGB 16F HDR output:
        // only active when BOTH enabled in settings AND Windows HDR is on for the
        // current monitor. SDR displays stay on native BGRA8 so DWM composites 1:1
        // without un-dithered 16F->8-bit truncation.
        if !self.cfg.settings_only {
            let want_hdr_cfg = self.display.hdr_output;
            let boost_q = if want_hdr_cfg {
                (self.display.hdr_peak_boost.clamp(1.0, 1.8) * 100.0).round() as u32
            } else {
                100
            };
            let now_ms = self.last_ms;
            if !want_hdr_cfg {
                self.hdr_last_poll_ms = 0.0;
            }
            let need_poll = (!want_hdr_cfg && self.hdr_applied.0)
                || (want_hdr_cfg
                    && (self.hdr_last_poll_ms <= 0.0
                        || now_ms - self.hdr_last_poll_ms >= 1000.0
                        || self.hdr_applied.2 != boost_q));
            if need_poll {
                if want_hdr_cfg {
                    self.hdr_last_poll_ms = now_ms.max(1.0);
                }
                let (want_hdr, sdr_nits, peak_boost) = if want_hdr_cfg {
                    oly_ui::win32_window::hwnd_from_window(window)
                        .map(oly_ui::win32_window::query_monitor_hdr_state)
                        .filter(|info| info.hdr_active)
                        .map(|info| (true, info.sdr_white_nits, self.display.hdr_peak_boost))
                        .unwrap_or((false, 80.0, 1.0))
                } else {
                    (false, 80.0, 1.0)
                };
                let eff_boost_q = (peak_boost.clamp(1.0, 1.8) * 100.0).round() as u32;
                let key = (want_hdr, (sdr_nits * 10.0).round() as u32, eff_boost_q);
                if key != self.hdr_applied {
                    let active = window.set_hdr_output(want_hdr, sdr_nits, peak_boost);
                    self.hdr_applied = (active, key.1, key.2);
                    if let Some(scene) = self.scene.as_mut() {
                        scene.set_hdr_precision(active);
                    }
                }
            }
        }
        let dda_frame = if want_dda {
            let dda_pw = (m.win_w * scale).round().max(1.0) as u32;
            let dda_ph = (m.win_h * scale).round().max(1.0) as u32;
            oly_ui::win32_window::hwnd_from_window(window)
                .and_then(|hwnd| self.glass.dda_backdrop.update(window, hwnd, dda_pw, dda_ph))
        } else {
            self.glass.dda_backdrop.destroy(window);
            if let Some(mut old) = self.glass.dda_window.take() {
                old.destroy(window);
            }
            None
        };
        let dda_backdrop_surface = dda_frame.map(|f| f.surface);
        let dda_changed = dda_frame.is_some_and(|f| f.changed);
        let dda_origin_changed = dda_frame.is_some_and(|f| f.origin_changed);
        let dda_window_glass = if !self.settings_host.is_some() {
            if dda_backdrop_surface.is_some() {
                let win_r = if render_fullscreen || self.wp.active {
                    0.0
                } else {
                    self.display.corner_radius
                };
                crate::player::ui_v2::ensure_window_glass_spec(
                    &mut self.glass.dda_window,
                    window,
                    m.win_w,
                    m.win_h,
                    win_r,
                    scale,
                    oly_ui::glass::FigmaGlassSpec::for_window_dda(self.display.dda_glass_style),
                    self.mode_transition.is_some(),
                    1.0,
                )
            } else {
                if let Some(mut old) = self.glass.dda_window.take() {
                    old.destroy(window);
                }
                None
            }
        } else {
            None
        };
        DdaStepResult {
            want_dda,
            dda_frame,
            dda_backdrop_surface,
            dda_changed,
            dda_origin_changed,
            dda_window_glass,
        }
    }
}
