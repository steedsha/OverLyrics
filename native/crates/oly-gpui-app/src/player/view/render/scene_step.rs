use super::*;

#[cfg(feature = "qa-capture")]
pub(in crate::player::view) struct CornerBackdrop;
#[cfg(feature = "qa-capture")]
impl Render for CornerBackdrop {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().bg(rgb(0xffffff)).child(
            canvas(
                |_, _, _| {},
                |bounds, _, window, _| {
                    let w = f32::from(bounds.size.width);
                    let h = f32::from(bounds.size.height);
                    for (bx, by) in [(0., 0.), (w - 64., 0.), (0., h - 64.), (w - 64., h - 64.)] {
                        for y in 0..16 {
                            for x in 0..16 {
                                chrome::fill_round(
                                    window,
                                    bx + x as f32 * 4.,
                                    by + y as f32 * 4.,
                                    4.,
                                    4.,
                                    0.,
                                    Hsla::from(rgb(if (x + y) % 2 == 0 {
                                        0x181820
                                    } else {
                                        0xeed3ed
                                    })),
                                );
                            }
                        }
                    }
                },
            )
            .size_full(),
        )
    }
}

impl PlayerView {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn step_scene_and_background(
        &mut self,
        m: &model::Metrics,
        fusion_lyrics_x: f32,
        render_mode: Mode,
        render_fullscreen: bool,
        content_alpha: f32,
        cover_vis: f32,
        fusion_mix_raw: f32,
        lyrics_fusion_morph: f32,
        center_t: f32,
        now: f64,
        dt: f64,
        scale: f32,
        phys: (u32, u32),
        is_resizing: bool,
        window: &mut Window,
    ) -> (bool, bool, bool, f32) {
        let motion_path = self.motion_art.pending_path.take().and_then(|(generation, path)| {
            (self.display.motion_cover
                && self
                    .live
                    .as_ref()
                    .is_some_and(|l| l.model.generation() == generation))
            .then_some((generation, path))
        });
        let tick_playing = if self.source == Source::Live {
            self.live
                .as_ref()
                .is_some_and(|l| l.model.effective_playing())
        } else {
            self.playing
        };
        let snap_presence = self.frames <= 1 || self.cfg.capture_rgba.is_some();
        let immersion_cfg = self.wp.active
            || (self.display.immersion_background
                && (matches!(render_mode, Mode::Window) || self.display.immersion_compact));
        // Keep the background renderer & Fusion alive while dissolving out to glass/idle.
        let render_bg = self.settings_host.is_none()
            && ((immersion_cfg && !self.presence.pending_cover_clear)
                || self.presence.immersion_alpha > 0.002);
        // Advance cover crossfade & motion fade BEFORE `scene.tick` so Fusion and
        // Classic surfaces stay on the exact same frame with zero 1-frame lag pops.
        self.sync_cover_surface(window, dt);
        let dt_s = (dt.clamp(0.0, 100.0)) / 1000.0;
        let motion_frame_ready_pre = self
            .scene
            .as_ref()
            .is_some_and(PlayerScene::has_motion_frame);
        let lyrics_fusion = lyrics_fusion_morph > 0.001 && render_mode == Mode::Lyrics;
        let compact_fusion_enter = self.active_compact_morph.and_then(|cm| {
            let lt = cm.mini_lyrics_t().or_else(|| cm.album_lyrics_t())?;
            if lyrics_fusion_morph <= 0.001 {
                return None;
            }
            let pm_vis = oly_ui::color::smoothstep01(
                ((cm.start_portrait_morph - 0.20) / 0.75).clamp(0.0, 1.0),
            );
            let enter = oly_ui::color::smoothstep01(((lt - 0.14) / 0.68).clamp(0.0, 1.0))
                * pm_vis
                * lyrics_fusion_morph;
            (enter > 0.001).then_some(enter)
        });
        let motion_visible_in_mode =
            render_mode != Mode::Lyrics || lyrics_fusion || compact_fusion_enter.is_some();
        let keep_motion_alive = self.display.motion_cover
            && self.display.show_cover
            && !self.presence.pending_cover_clear
            && window.is_visible()
            && !self.wp.sleeping;
        if keep_motion_alive {
            if motion_frame_ready_pre
                && motion_visible_in_mode
                && !self.motion_art.frozen_for_switch
            {
                self.motion_art.fade = (self.motion_art.fade + (dt_s as f32) / 0.45).min(1.0);
            }
        } else if self.motion_surface.is_some()
            && self.motion_art.fade > 0.0
            && window.is_visible()
            && !self.wp.should_release_gpu()
            && self.cover_vis_spring.position() > 0.001
        {
            self.motion_art.fade = (self.motion_art.fade - (dt_s as f32) / 0.36).max(0.0);
            if self.motion_art.fade <= 0.001 {
                self.motion_art.fade = 0.0;
                self.clear_motion_surface(window);
                self.motion_art.dispatched = None;
                self.motion_art.debounce_deadline_ms = None;
                self.motion_art.frozen_for_switch = false;
                self.motion_art.frozen_since_ms = None;
            }
        } else {
            self.motion_art.fade = 0.0;
            self.motion_art.frozen_for_switch = false;
            self.motion_art.frozen_since_ms = None;
            if self.motion_surface.is_some()
                || self.scene.as_ref().is_some_and(PlayerScene::has_motion)
            {
                self.clear_motion_surface(window);
                self.motion_art.dispatched = None;
                self.motion_art.debounce_deadline_ms = None;
            }
        }
        let motion_alpha = {
            let s = self.motion_art.fade.clamp(0.0, 1.0);
            s * s * (3.0 - 2.0 * s)
        };
        let window_fullscreen_morph = self.mode_transition.as_ref().is_some_and(|t| {
            matches!(
                t.from_shape,
                crate::player::transition::WindowShape::Window
                    | crate::player::transition::WindowShape::Fullscreen
            ) && matches!(
                t.to_shape,
                crate::player::transition::WindowShape::Window
                    | crate::player::transition::WindowShape::Fullscreen
            )
        });
        let (fusion_enter_t, eff_fusion_mix, fusion_vertical_split) =
            if let Some(cm_enter) = compact_fusion_enter.filter(|_| render_bg) {
                (cm_enter, 1.0_f32, Some(0.555_f32))
            } else if render_mode == Mode::Window && render_bg {
                // Keep Fusion live across Window <-> Fullscreen morphs instead of dropping
                // back to static-cover `BackgroundRenderer` while `content_alpha` dips to 0.
                let enter = if window_fullscreen_morph {
                    cover_vis.clamp(0.0, 1.0)
                } else {
                    (content_alpha.clamp(0.0, 1.0) * cover_vis).clamp(0.0, 1.0)
                };
                (enter, fusion_mix_raw, None)
            } else if lyrics_fusion && render_bg {
                (
                    content_alpha.clamp(0.0, 1.0),
                    fusion_mix_raw,
                    Some((m.lyrics.y / m.win_h.max(1.0)).clamp(0.35, 0.65)),
                )
            } else {
                (0.0, 0.0, None)
            };
        let fusion_active_now = render_bg && eff_fusion_mix > 0.001 && fusion_enter_t > 0.001;
        let transition_morph_hidden = self.mode_transition.is_some()
            && !window_fullscreen_morph
            && content_alpha <= 0.005
            && !self.presence.is_animating(self.display.accent_hex, self.duration_ms);
        let has_bg_artwork = self.cover.is_some()
            || self.cover_surface.is_some()
            || self
                .scene
                .as_ref()
                .is_some_and(|s| s.has_background() || s.has_static_cover() || s.has_motion());
        let mut hevc_open_failed_path: Option<PathBuf> = None;
        if let Some(scene) = self.scene.as_mut() {
            if let Some((path_gen, path)) = motion_path {
                if let Err(error) = scene.open_motion_looped(&path, Some(path_gen)) {
                    log::warn!("live motion cover {}: {error:#}", path.display());
                    if path
                        .file_name()
                        .and_then(|n| n.to_str())
                        .is_some_and(|n| n.ends_with("_hevc.mp4"))
                    {
                        hevc_open_failed_path = Some(path);
                    }
                } else {
                    self.motion_art.frozen_for_switch = false;
                    self.motion_art.frozen_since_ms = None;
                    self.motion_art.same_album_hold_since_ms = None;
                    self.motion_art.video_gen = Some(path_gen);
                    self.motion_art.active_path = Some(path);
                    self.motion_art.active_album = self
                        .live
                        .as_ref()
                        .and_then(|l| l.track.as_ref())
                        .and_then(|t| {
                            super::state::normalize_motion_album_key(
                                t.album.as_deref().unwrap_or(""),
                                t.artist.as_deref().unwrap_or(""),
                            )
                        });
                    // If the current track has no matching static cover yet, avoid fading
                    // over a stale track's cover by presenting the motion cover directly.
                    if self.motion_art.bg_cover_gen != Some(path_gen) {
                        self.motion_art.fade = 1.0;
                    }
                }
            }
            scene.set_beat(crate::player::scene::BeatConfig {
                active: render_bg
                    && !self.presence.pending_cover_clear
                    && window.is_visible()
                    && !self.wp.sleeping
                    && tick_playing,
                enabled: self.display.beat_follow,
                flash_threshold: self.display.beat_flash_threshold,
                flash_strength: self.display.beat_flash_strength,
                wobble_threshold: self.display.beat_wobble_threshold,
                wobble_strength: self.display.beat_wobble_strength,
            });
            if !transition_morph_hidden {
                let fusion_frozen_soft_idle = self.memory_lifecycle.is_soft_idle_or_deeper()
                    && !is_resizing
                    && fusion_active_now
                    && self.motion_art.cover_fade >= 0.999
                    && scene.is_fusion_frozen_ready();
                let want_bg_target = render_bg
                    && window.is_visible()
                    && !self.wp.should_release_gpu()
                    && (has_bg_artwork || self.wp.active)
                    && !self.memory_lifecycle.is_deep_idle_or_deeper()
                    && !fusion_frozen_soft_idle;
                if want_bg_target {
                    // Cap BackgroundRenderer at 640px once fully settled in Fusion (its internal
                    // simulation is 200px, so 640px is 3.2x oversampled with 4x less VRAM/fillrate);
                    // keep native physical resolution in Classic mode and during Classic <-> Fusion
                    // transitions so `t_bg` never resizes mid-blend.
                    let (bg_w, bg_h) = if fusion_active_now && eff_fusion_mix >= 0.995 {
                        let max_edge = phys.0.max(phys.1);
                        if max_edge > 640 {
                            let s = 640.0 / max_edge as f32;
                            (
                                ((phys.0 as f32 * s).round() as u32).max(1),
                                ((phys.1 as f32 * s).round() as u32).max(1),
                            )
                        } else {
                            phys
                        }
                    } else {
                        phys
                    };
                    scene.resize_with_bucketing(bg_w, bg_h, is_resizing);
                } else if scene.background_size() != (1, 1) {
                    scene.resize(1, 1);
                }
                if window.is_visible() && !self.wp.should_release_gpu() {
                    let fusion_cfg = crate::player::scene::FusionFrame {
                        enabled: fusion_active_now,
                        bucket_resize: is_resizing,
                        output_size: phys,
                        fusion_mix: eff_fusion_mix,
                        enter_alpha: fusion_enter_t,
                        pump_motion: keep_motion_alive
                            && motion_visible_in_mode
                            && !self.motion_art.frozen_for_switch,
                        lyrics_x_norm: (fusion_lyrics_x / m.win_w.max(1.0)).clamp(0.42, 0.65),
                        vertical_split_y: fusion_vertical_split,
                        center_t: if lyrics_fusion || compact_fusion_enter.is_some() {
                            0.0
                        } else {
                            center_t
                        },
                        poster_beat_wobble: self.display.poster_beat_wobble,
                        cover_fade: self.motion_art.cover_fade,
                        motion_alpha,
                    };
                    if let Err(error) =
                        scene.tick(now, self.position_ms, tick_playing, render_bg, fusion_cfg)
                    {
                        log::warn!("scene tick: {error:#}");
                    }
                } else {
                    scene.reclaim_fusion_output();
                }
            }
        }
        if let Some(bad_hevc) = hevc_open_failed_path {
            let _ = std::fs::remove_file(&bad_hevc);
            self.motion_art.dispatched = None;
            self.motion_art.debounce_deadline_ms = None;
            self.change_setting("motionUltraHevc", serde_json::json!(false));
            self.show_toast("系统缺少 HEVC 解码扩展，已自动回退高清 H.264");
        }
        let bg_ready = self.scene.as_ref().is_some_and(PlayerScene::has_background);
        let want_immersion_visual =
            self.settings_host.is_none() && immersion_cfg && !self.presence.pending_cover_clear && bg_ready;
        let want_cover_presence = self.has_active_cover();
        self.presence.step_immersion(want_immersion_visual, dt, snap_presence);
        self.presence.step_cover_presence(want_cover_presence, dt, snap_presence);
        if self.presence.ready_to_finalize_cover_clear() {
            self.clear_stale_cover();
            self.clear_motion_surface(window);
            self.sync_cover_surface(window, 0.0);
        }
        let keep_bg_surface = self.settings_host.is_none()
            && window.is_visible()
            && (want_immersion_visual || self.presence.immersion_alpha > 0.002);
        self.sync_background(window, scale, keep_bg_surface);
        // Zero-flicker DWM backdrop switch: activate `Blurred` on frame 0 of fade-out
        // while `immersion_alpha` is still ~1.0, and switch to `Transparent` only after
        // fade-in has completely sealed the window (`immersion_alpha >= 0.999`).
        let native_opaque = self.wp.active
            || (want_immersion_visual && self.presence.immersion_alpha >= 0.999);
        let eff_win_radius = if render_fullscreen || self.wp.active {
            0.0
        } else if self.settings_host.is_some() {
            crate::player::ui_v2::settings_corner_radius(self.display.corner_radius)
        } else {
            self.display.corner_radius
        };
        if self.settings_host.is_none() && self.native_background != Some(native_opaque) {
            window.set_backdrop_corner_radius(eff_win_radius);
            window.set_background_appearance(if native_opaque {
                WindowBackgroundAppearance::Transparent
            } else {
                WindowBackgroundAppearance::Blurred
            });
            self.native_background = Some(native_opaque);
        } else if !native_opaque || self.settings_host.is_some() {
            window.set_backdrop_corner_radius(eff_win_radius);
        }
        {
            let want_window_shadow = !render_fullscreen
                && !self.wp.active
                && self.mode_transition.is_none()
                && window.is_visible()
                && !window.is_maximized()
                && self.cfg.capture_rgba.is_none()
                && if self.settings_host.is_some() {
                    !self.display.desktop_refraction && (eff_win_radius - 8.0).abs() > 0.5
                } else {
                    native_opaque || (eff_win_radius - 8.0).abs() > 0.5
                };
            if let Some(hwnd) = self
                .main_hwnd
                .or_else(|| oly_ui::win32_window::hwnd_from_window(window))
            {
                self.window_shadow.sync(
                    hwnd,
                    want_window_shadow,
                    eff_win_radius,
                    scale,
                );
            }
        }
        self.sync_motion(window);
        (tick_playing, native_opaque, render_bg, motion_alpha)
    }

    pub(super) fn resolve_track_artist_cached(&mut self) -> String {
        let raw_pair = self
            .live
            .as_ref()
            .and_then(|l| l.model.packet.as_ref())
            .map(|p| (p.artist.as_str(), p.album.as_str()));
        if let Some((artist, album)) = raw_pair {
            if self.cached_artist_label.0 != artist || self.cached_artist_label.1 != album {
                self.cached_artist_label.0.clear();
                self.cached_artist_label.0.push_str(artist);
                self.cached_artist_label.1.clear();
                self.cached_artist_label.1.push_str(album);
                self.cached_artist_label.2 = chrome::artist_label(artist, album);
            }
            self.cached_artist_label.2.clone()
        } else if let Some(d) = self.doc.as_ref() {
            if d.artist.is_empty() {
                let raw = d.artists.join(" / ");
                if self.cached_artist_label.0 != raw || self.cached_artist_label.1 != d.album {
                    self.cached_artist_label.0 = raw;
                    self.cached_artist_label.1.clear();
                    self.cached_artist_label.1.push_str(&d.album);
                    self.cached_artist_label.2 =
                        chrome::artist_label(&self.cached_artist_label.0, &d.album);
                }
            } else if self.cached_artist_label.0 != d.artist
                || self.cached_artist_label.1 != d.album
            {
                self.cached_artist_label.0.clear();
                self.cached_artist_label.0.push_str(&d.artist);
                self.cached_artist_label.1.clear();
                self.cached_artist_label.1.push_str(&d.album);
                self.cached_artist_label.2 = chrome::artist_label(&d.artist, &d.album);
            }
            self.cached_artist_label.2.clone()
        } else {
            String::new()
        }
    }

    pub(super) fn sample_fps(&mut self, now: f64, dt: f64) -> Option<u32> {
        if self.display.show_lyric_fps && self.settings_host.is_none() {
            if self.fps_window_start_ms <= 0.0 || now < self.fps_window_start_ms {
                self.fps_window_start_ms = now;
                self.fps_window_frames = 1;
                if self.fps_display == 0 {
                    self.fps_display = (1000.0 / dt.max(1.0)).round().clamp(1.0, 999.0) as u32;
                }
            } else {
                self.fps_window_frames = self.fps_window_frames.saturating_add(1);
                let elapsed = now - self.fps_window_start_ms;
                if elapsed >= 500.0 {
                    let measured = ((self.fps_window_frames as f64) * 1000.0 / elapsed)
                        .round()
                        .clamp(1.0, 999.0) as u32;
                    self.fps_display = measured;
                    self.fps_window_start_ms = now;
                    self.fps_window_frames = 0;
                }
            }
            Some(self.fps_display.max(1))
        } else {
            self.fps_window_start_ms = 0.0;
            self.fps_window_frames = 0;
            self.fps_display = 0;
            None
        }
    }
}

