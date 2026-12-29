//! Main `PlayerView` frame render pipeline, split by job across submodules:
//! - [`layout`]: cover/fusion/center springs, chrome geometry, dynamic island, base hit rects
//! - [`panels`]: More/Volume/Picker/Settings popovers, GPU glass handles, settings hit rects
//! - [`lenses`]: pointer feedback, elastic/rubber switches, liquid lenses, glass slot reclamation
//! - [`schedule`]: redraw cadence, DDA pacer, idle auto-hide timers, window drag regions

mod layout;
mod lenses;
mod panels;
mod schedule;

use super::render_sync::DdaStepResult;
use super::*;
pub(super) use layout::PORTRAIT_RECORD_META_AUX_RESERVE;
#[cfg(test)]
pub(super) use layout::portrait_lyrics_controls;
use schedule::RedrawInputs;

#[cfg(feature = "qa-capture")]
pub(super) struct CornerBackdrop;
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
    fn step_scene_and_background(
        &mut self,
        m: &model::Metrics,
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
        let (fusion_enter_t, eff_fusion_mix, fusion_vertical_split) =
            if let Some(cm_enter) = compact_fusion_enter.filter(|_| render_bg) {
                (cm_enter, 1.0_f32, Some(0.555_f32))
            } else if render_mode == Mode::Window && render_bg {
                (
                    (content_alpha.clamp(0.0, 1.0) * cover_vis).clamp(0.0, 1.0),
                    fusion_mix_raw,
                    None,
                )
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
                    self.motion_art.video_gen = Some(path_gen);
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
                let want_bg_target = render_bg
                    && window.is_visible()
                    && !self.wp.should_release_gpu()
                    && (has_bg_artwork || self.wp.active)
                    && !self.memory_lifecycle.is_deep_idle_or_deeper();
                if want_bg_target {
                    // Cap BackgroundRenderer at 1280px only when Fusion consumes it as a
                    // soft 16F backdrop; in Classic mode render at native physical pixels
                    // so 1-LSB TPDF dither stays 1:1 without bilinear upscaling blur.
                    let (bg_w, bg_h) = if fusion_active_now {
                        let max_edge = phys.0.max(phys.1);
                        if max_edge > 1280 {
                            let s = 1280.0 / max_edge as f32;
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
                        extended_mix: if lyrics_fusion || compact_fusion_enter.is_some() {
                            1.0
                        } else {
                            self.extended_mix_spring.position().clamp(0.0, 1.0) as f32
                        },
                        enter_alpha: fusion_enter_t,
                        pump_motion: motion_visible_in_mode && !self.motion_art.frozen_for_switch,
                        lyrics_x_norm: (m.lyric_viewport.x / m.win_w.max(1.0)).clamp(0.42, 0.65),
                        vertical_split_y: fusion_vertical_split,
                        center_t: if lyrics_fusion || compact_fusion_enter.is_some() {
                            0.0
                        } else {
                            center_t
                        },
                        poster_beat_wobble: self.display.poster_beat_wobble,
                        cover_fade: self.motion_art.cover_fade,
                        motion_alpha,
                        snap_polarity: self.frames <= 1 || self.cfg.capture_rgba.is_some(),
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

    fn resolve_track_artist_cached(&mut self) -> String {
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

    fn sample_fps(&mut self, now: f64, dt: f64) -> Option<u32> {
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

impl Render for PlayerView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.process_pending_window_actions(window, cx) {
            return div().into_any_element();
        }
        self.step_pending_mode_transition(window, cx);
        let (render_mode, content_alpha, chrome_alpha, render_fullscreen) =
            self.resolve_frame_mode_and_bounds(window);
        let (now, dt, live_now) = self.sync_frame_runtime_and_children(window, cx);
        window.set_max_frame_interval(model::effective_frame_interval(
            self.display.max_fps,
            window.refresh_interval(cx),
        ));
        if self.cursor.is_some()
            && !self.wp.active
            && !self.has_active_press()
            && self.cfg.scenario.is_none()
            && self.cfg.capture_rgba.is_none()
        {
            if let Some(hwnd) = self
                .main_hwnd
                .or_else(|| oly_ui::win32_window::hwnd_from_window(window))
            {
                if !oly_ui::win32_window::cursor_in_window(hwnd) {
                    self.cursor = None;
                }
            }
        }

        self.apply_scenario(now, window, cx);
        if self.cfg.evidence_dir.is_some() {
            self.cadence.observe(window, now);
        }
        self.step_offscreen_capture(window, cx);

        if !self.qa.reported {
            if let Some(limit) = self.cfg.seconds {
                let elapsed = self.scenario.as_ref().map(|s| s.elapsed(now)).unwrap_or(now);
                if elapsed >= limit as f64 * 1000.0 {
                    self.qa.reported = true;
                    self.write_reports();
                    cx.quit();
                }
            }
        }
        self.forward_pending_settings_actions(window, cx);

        let layout::FrameSprings {
            metrics: mut m,
            cover_vis,
            cover_scale,
            fusion_mix_raw,
            lyrics_fusion_morph,
            center_t,
            lyrics_alpha,
            portrait_morph,
            cover_swipe_x,
        } = self.step_cover_and_fusion_springs(render_mode, dt, window, cx);

        let scale = window.scale_factor();
        let phys = (
            (m.win_w * scale).round().max(1.0) as u32,
            (m.win_h * scale).round().max(1.0) as u32,
        );
        if self.settings_host.is_none() {
            crate::player::scene::set_cover_max_edge(phys.0.min(phys.1));
        }
        if self.last_phys_size != (0, 0) && self.last_phys_size != phys {
            self.last_resize_ms = now;
            self.pending_resize_settle = true;
        }
        self.last_phys_size = phys;
        let is_resizing = self.mode_transition.is_some()
            || (self.pending_resize_settle && now - self.last_resize_ms < 300.0);
        let mut need_gpu_trim = false;
        if self.pending_resize_settle && !is_resizing {
            self.pending_resize_settle = false;
            need_gpu_trim = true;
        }
        let is_visible = window.is_visible();
        if self.was_visible && !is_visible {
            need_gpu_trim = true;
        }
        self.was_visible = is_visible;
        self.step_memory_lifecycle(window, cx);

        let (tick_playing, immersion, render_bg, motion_alpha) = self.step_scene_and_background(
            &m,
            render_mode,
            render_fullscreen,
            content_alpha,
            cover_vis,
            fusion_mix_raw,
            lyrics_fusion_morph,
            center_t,
            now,
            dt,
            scale,
            phys,
            is_resizing,
            window,
        );

        let lyrics_fusion = render_mode == Mode::Lyrics && lyrics_fusion_morph > 0.5;
        let amll_bucket_resize =
            is_resizing || (lyrics_fusion_morph > 0.001 && lyrics_fusion_morph < 0.999);
        let use_amll = self.amll_active();
        let amll_render_allowed = use_amll
            && !matches!(render_mode, Mode::Mini | Mode::Album)
            && content_alpha > 0.005
            && chrome_alpha > 0.005
            && lyrics_alpha > 0.005
            && is_visible
            && !self.wp.should_release_gpu();
        let amll_out = if amll_render_allowed {
            self.amll_hidden_since_ms = None;
            let chrome_vis_est = !self.wp.active
                && (!matches!(render_mode, Mode::Lyrics | Mode::Album)
                    || self.compact_chrome_alpha > 0.005);
            let playbar_blocks_pointer = render_mode == Mode::Lyrics
                && chrome_vis_est
                && self
                    .cursor
                    .is_some_and(|(_, y)| y >= (m.progress.y - 18.0 * m.ui_scale).max(0.0));
            let pointer_blocked = self.settings.open
                || self.picker_open
                || self.tool.panels().any_open()
                || playbar_blocks_pointer
                || (self.source == Source::Live && !self.can_seek_live())
                || self
                    .cursor
                    .is_some_and(|(x, y)| self.panel_bounds.iter().any(|b| b.contains(x, y)));
            let force_seek = std::mem::take(&mut self.pending_seek);
            let playhead_ms = self
                .hover_seek_preview_ms
                .map(|ms| ms + self.player_base_offset_ms() + self.sync.offset_ms() as f64)
                .unwrap_or_else(|| self.lyric_time());
            if let Some(scene) = self.scene.as_ref() {
                self.amll.sync_and_render(
                    window,
                    scene,
                    &self.rows,
                    &self.bottom_text,
                    self.amll_doc_rev,
                    self.trans.rows_rev,
                    &m,
                    &self.display,
                    render_mode,
                    lyrics_fusion,
                    immersion,
                    self.display.desktop_refraction && !immersion,
                    self.wp.active,
                    chrome_vis_est,
                    self.compact_chrome_alpha,
                    scale,
                    playhead_ms,
                    now,
                    dt,
                    tick_playing,
                    force_seek,
                    self.cursor,
                    pointer_blocked,
                    amll_bucket_resize,
                )
            } else {
                None
            }
        } else {
            if !use_amll
                || matches!(render_mode, Mode::Mini | Mode::Album)
                || !is_visible
                || self.wp.should_release_gpu()
            {
                self.amll_hidden_since_ms = None;
                if self.amll.release_gpu(window) {
                    need_gpu_trim = true;
                }
            } else if self.amll.has_gpu_resources() {
                let since = *self.amll_hidden_since_ms.get_or_insert(now);
                if now - since >= 1500.0 {
                    self.amll_hidden_since_ms = None;
                    if self.amll.release_gpu(window) {
                        need_gpu_trim = true;
                    }
                }
            } else {
                self.amll_hidden_since_ms = None;
            }
            None
        };
        if need_gpu_trim {
            if let Some(scene) = self.scene.as_ref() {
                scene.flush_and_trim();
            }
        }
        let amll_animating = amll_out.as_ref().is_some_and(|o| o.is_animating);

        let (mut plan_rows, mut plan_interlude, mut plan_bottom) =
            if amll_out.is_some()
                || (use_amll && self.lines.is_empty())
                || matches!(render_mode, Mode::Mini | Mode::Album)
                || content_alpha <= 0.005
                || lyrics_alpha <= 0.005
                || !window.is_visible()
                || self.wp.should_release_gpu()
            {
                (Vec::new(), None, None)
            } else {
                self.plan_rows(&m, dt)
            };
        let row_fade = chrome_alpha * lyrics_alpha;
        if row_fade < 0.999 {
            for row in &mut plan_rows {
                row.light.base *= row_fade;
                row.light.dark *= row_fade;
                row.light.bright *= row_fade;
                row.translation_alpha *= row_fade;
                row.roman_alpha *= row_fade;
            }
            if let Some(inter) = plan_interlude.as_mut() {
                inter.opacity *= row_fade;
            }
            if let Some(bottom) = plan_bottom.as_mut() {
                bottom.alpha *= row_fade;
            }
        }

        let scroll_tuple = if let Some(ref amll) = amll_out {
            amll.scroll_classic
        } else {
            let engine = self.scroll.engine();
            (engine.offset(), engine.min_offset(), engine.max_offset())
        };
        let mut cl = self.resolve_chrome_and_hits(
            &mut m,
            render_mode,
            chrome_alpha,
            cover_vis,
            center_t,
            lyrics_alpha,
            portrait_morph,
            scroll_tuple,
            now,
            dt,
            scale,
            window,
        );

        let DdaStepResult {
            want_dda,
            dda_frame,
            dda_backdrop_surface,
            dda_changed,
            dda_origin_changed,
            dda_window_glass,
        } = self.step_dda_refraction(&m, render_mode, scale, immersion, render_fullscreen, window);
        let overlay_uses_gpu_glass =
            ((self.presence.immersion_alpha > 0.5 || self.wp.active) && self.settings_host.is_none())
                || dda_backdrop_surface.is_some();

        let mut hot = std::mem::take(&mut cl.hot);
        let mut pf = self.build_frame_panels(
            &m,
            &cl.chrome,
            cl.island_plan,
            render_mode,
            render_fullscreen,
            overlay_uses_gpu_glass,
            now,
            dt,
            scale,
            &mut hot,
            window,
        );
        let lf = self.step_feedback_and_lenses(
            &m,
            render_mode,
            chrome_alpha,
            lyrics_alpha,
            dt,
            scale,
            amll_out.as_ref(),
            &plan_rows,
            &cl,
            &mut pf,
            hot,
            window,
        );

        let badge = match self.source {
            Source::Replay => Some(format!(
                "REPLAY · {:.1}x",
                if self.playing { 1.0 } else { 0.0 }
            )),
            Source::Live => None,
        };
        let status = if self.volume.status().is_editable() {
            format!("{}%", self.volume.value().round() as i32)
        } else {
            "—".into()
        };
        let volume_label = self.volume.status().label().to_string();
        let volume_available = self.source != Source::Live
            || self
                .live
                .as_ref()
                .and_then(|l| l.model.packet.as_ref())
                .is_some_and(|p| !p.idle && !p.app.trim().is_empty());
        let empty_notice = if render_mode == Mode::Window
            && self.rows.is_empty()
            && !self.lyrics_hidden()
            && lyrics_alpha > 0.01
        {
            if self.source == Source::Live {
                self.live.as_ref().map(|live| {
                    if live.track.is_none() {
                        "未在播放".to_string()
                    } else if !live.status.is_empty() {
                        live.status.clone()
                    } else {
                        "未获取到歌词".to_string()
                    }
                })
            } else {
                None
            }
        } else {
            None
        };
        let candidates = pf.picker_candidates;
        let snap_presence = self.frames <= 1 || self.cfg.capture_rgba.is_some();
        let target_accent_hex = if self.display.accent_auto {
            self.cover_accent_hex.unwrap_or(self.display.accent_hex)
        } else {
            self.display.accent_hex
        };
        let smoothed_accent_hex = self
            .presence
            .step_accent(target_accent_hex, dt, snap_presence);
        let mut display_for_plan = self.display;
        display_for_plan.accent_hex = smoothed_accent_hex;
        if let Some(sp) = pf.settings_paint.as_mut() {
            sp.accent_hex = display_for_plan.accent_hex;
        }
        let mut island_glass_panel = None;
        if let Some((ir, eased)) = cl.island_plan {
            if overlay_uses_gpu_glass {
                if let Some(g) = crate::player::ui_v2::ensure_overlay_glass(
                    &mut self.glass.island,
                    window,
                    ir.w,
                    ir.h,
                    ir.h * 0.5,
                    scale,
                    oly_ui::glass::GlassRole::Popover,
                    self.display.theme_mode.overlay_mode().to_ui(),
                    eased,
                ) {
                    island_glass_panel = Some(PlanPanel {
                        content_alpha: eased,
                        surface_alpha: eased,
                        kind: PanelKind::Island,
                        rect: GlassRect {
                            left: ir.x as f64,
                            top: ir.y as f64,
                            width: ir.w as f64,
                            height: ir.h as f64,
                        },
                        glass: Some(g),
                    });
                }
            }
        }
        let mut mode_bar_glass = None;
        if cl.mode_bar.expand > 0.01 && !self.wp.active && self.settings_host.is_none() {
            let bar = cl.mode_bar.bar;
            let bar_a = (self.window_controls_alpha * (cl.mode_bar.expand * 1.8).clamp(0.0, 1.0))
                .clamp(0.0, 1.0);
            if overlay_uses_gpu_glass && bar_a > 0.01 && bar.w >= 16.0 && bar.h >= 16.0 {
                if let Some(g) = crate::player::ui_v2::ensure_overlay_glass_bucketed(
                    &mut self.glass.mode_bar,
                    window,
                    bar.w,
                    bar.h,
                    286.0_f32.max(bar.w),
                    bar.h,
                    bar.h * 0.5,
                    scale,
                    oly_ui::glass::GlassRole::Popover,
                    self.display.theme_mode.overlay_mode().to_ui(),
                    bar_a,
                ) {
                    mode_bar_glass = Some(PlanPanel {
                        content_alpha: bar_a,
                        surface_alpha: bar_a,
                        kind: PanelKind::ModeBar,
                        rect: GlassRect {
                            left: bar.x as f64,
                            top: bar.y as f64,
                            width: bar.w as f64,
                            height: bar.h as f64,
                        },
                        glass: Some(g),
                    });
                }
            }
        }
        let mut cover_bar_glass = None;
        if let Some(g_bar) = cl.cover_quick_pill {
            if !self.wp.active && self.settings_host.is_none() {
                let pa = crate::player::transition::quintic(self.cover_pill_alpha.clamp(0.0, 1.0));
                if overlay_uses_gpu_glass && pa > 0.01 && g_bar.pill.w >= 16.0 && g_bar.pill.h >= 16.0 {
                    if let Some(g) = crate::player::ui_v2::ensure_overlay_glass(
                        &mut self.glass.cover_bar,
                        window,
                        g_bar.pill.w,
                        g_bar.pill.h,
                        g_bar.pill.h * 0.5,
                        scale,
                        oly_ui::glass::GlassRole::Popover,
                        self.display.theme_mode.overlay_mode().to_ui(),
                        pa,
                    ) {
                        cover_bar_glass = Some(PlanPanel {
                            content_alpha: pa,
                            surface_alpha: pa,
                            kind: PanelKind::CoverBar,
                            rect: GlassRect {
                                left: g_bar.pill.x as f64,
                                top: g_bar.pill.y as f64,
                                width: g_bar.pill.w as f64,
                                height: g_bar.pill.h as f64,
                            },
                            glass: Some(g),
                        });
                    }
                }
            }
        }
        let seg_lens_active = lf.mode_bar_lens.as_ref().is_some_and(|(_, _, g)| g.is_some())
            || lf.cover_bar_lens.as_ref().is_some_and(|(_, _, g)| g.is_some());
        self.reclaim_unused_glass_slots(
            window,
            island_glass_panel.as_ref(),
            mode_bar_glass.as_ref(),
            cover_bar_glass.as_ref(),
            cl.scroll_glass.as_ref(),
            lf.slider_lens.as_ref(),
            lf.button_lens.as_ref(),
            seg_lens_active,
            pf.settings_paint.as_ref(),
        );
        self.last_fullscreen = window.is_fullscreen();
        let render_overlays::FrameOverlays {
            seek_preview_tip,
            tooltip,
            toast,
            tooltip_wait_ms,
            tooltip_animating,
            toast_animating,
        } = self.compute_frame_overlays(render_mode, &cl.chrome, &candidates, now, dt);

        let fps_value = self.sample_fps(now, dt);
        let track_title = self
            .live
            .as_ref()
            .and_then(|l| l.model.packet.as_ref())
            .map(|p| p.title.clone())
            .or_else(|| self.doc.as_ref().map(|d| d.title.clone()))
            .unwrap_or_else(|| {
                if self.source == Source::Live {
                    "未在播放".into()
                } else {
                    "暂无歌词".into()
                }
            });
        let track_artist = self.resolve_track_artist_cached();
        self.presence
            .step_meta(&track_title, &track_artist, dt, snap_presence);
        let plan_position_ms = self.seek_preview_ms.unwrap_or_else(|| {
            self.live
                .as_ref()
                .map(|l| l.model.media_position(live_now))
                .unwrap_or(self.position_ms)
        });
        let display_progress_frac =
            self.presence
                .step_progress_frac(self.duration_ms, plan_position_ms, dt, snap_presence);
        let meta_hover_allowed = !self.wp.active
            && self.settings_host.is_none()
            && !self.settings.open
            && !self.picker_open
            && !self.manual_search.open
            && !self.tool.panels().any_open();
        let (title_marquee, artist_marquee, marquee_animating) = if m.column > 0.0 {
            let (tx, ty, tw, ts, t_base, t_wt, ax, ay, aw, asz, a_base, a_wt, gap, spd, scaled_measure) =
                if render_mode == Mode::Album
                    && self
                        .active_compact_morph
                        .is_none_or(|cm| cm.mini_lyrics_t().is_none())
                {
                    let mw = (m.win_w - 32.0).max(1.0);
                    (
                        16.0,
                        m.cover_meta_top,
                        mw,
                        18.0,
                        18.0,
                        650.0,
                        16.0,
                        m.cover_meta_top + 24.0,
                        mw,
                        13.0,
                        13.0,
                        500.0,
                        40.0,
                        44.0,
                        false,
                    )
                } else if matches!(render_mode, Mode::Mini | Mode::Lyrics) {
                    let pose = compute_compact_meta_pose(
                        render_mode,
                        m.win_w,
                        m.win_h,
                        &self.display,
                        lyrics_fusion_morph,
                        portrait_morph,
                        self.window_controls_alpha,
                        track_artist.trim().is_empty(),
                        self.active_compact_morph,
                    );
                    let s = if render_mode == Mode::Lyrics { m.ui_scale } else { 1.0 };
                    let scaled = (pose.title_scale - 1.0).abs() > 0.002
                        || (pose.artist_scale - 1.0).abs() > 0.002;
                    (
                        pose.x,
                        pose.title_y,
                        pose.title_w,
                        pose.title_base_size * pose.title_scale,
                        pose.title_base_size,
                        pose.title_weight,
                        pose.x,
                        pose.artist_y,
                        pose.artist_w,
                        pose.artist_base_size * pose.artist_scale,
                        pose.artist_base_size,
                        500.0,
                        40.0 * s,
                        44.0 * s.clamp(0.85, 1.25),
                        scaled,
                    )
                } else {
                    let ws = m.ui_scale;
                    let f_mix = if render_bg { fusion_mix_raw } else { 0.0 };
                    let center_meta_t = if self.wp.active {
                        1.0
                    } else if self.display.auto_hide_window_controls {
                        crate::player::transition::quintic(
                            self.window_meta_glide.clamp(0.0, 1.0),
                        )
                    } else {
                        0.0
                    };
                    let max_w =
                        m.column + ((m.cover.w * 1.10).max(m.column) - m.column) * f_mix * center_meta_t;
                    let center_x = m.cover.x + m.cover.w * 0.5;
                    let base_ty = m.cover_meta_top - 4.0 * ws;
                    let base_ay = m.cover_meta_top + 29.0 * ws;
                    let fusion_lower_dy = (m.progress.y - base_ty + 6.0 * ws).max(0.0);
                    let dy = fusion_lower_dy * f_mix * center_meta_t;
                    let mx = m.cover.x + ((center_x - max_w * 0.5) - m.cover.x) * center_meta_t;
                    (
                        mx,
                        base_ty + dy,
                        max_w,
                        26.0 * ws,
                        26.0 * ws,
                        650.0,
                        mx,
                        base_ay + dy,
                        max_w,
                        20.0 * ws,
                        20.0 * ws,
                        420.0,
                        48.0 * ws,
                        48.0 * ws.clamp(0.7, 1.2),
                        false,
                    )
                };
            let title_box = Box4::new(tx, ty - 2.0, tw, ts * 1.45);
            let artist_box = Box4::new(ax, ay - 2.0, aw, asz * 1.45);
            let title_hov = meta_hover_allowed
                && self.cursor.is_some_and(|(mx, my)| title_box.contains(mx, my));
            let artist_hov = meta_hover_allowed
                && self.cursor.is_some_and(|(mx, my)| artist_box.contains(mx, my));
            // During morphs measure at endpoint font sizes and scale width so
            // DirectWrite `tab_intervals` and GPUI glyph caches never churn intermediate sizes.
            let (title_w, artist_w) = if scaled_measure {
                (
                    chrome::measure(window, &track_title, t_base, t_wt).0 * (ts / t_base.max(1.0)),
                    chrome::measure(window, &track_artist, a_base, a_wt).0 * (asz / a_base.max(1.0)),
                )
            } else {
                (
                    chrome::measure(window, &track_title, ts, t_wt).0,
                    chrome::measure(window, &track_artist, asz, a_wt).0,
                )
            };
            let (to, tp, ta) = self
                .title_marquee
                .step(&track_title, title_w, tw, gap, spd, title_hov, dt);
            let (ao, ap, aa) = self
                .artist_marquee
                .step(&track_artist, artist_w, aw, gap, spd, artist_hov, dt);
            ((to, tp), (ao, ap), ta || aa)
        } else {
            ((0.0, 0.0), (0.0, 0.0), false)
        };
        let portrait_peek_line = if render_mode == Mode::Lyrics && portrait_morph < 0.6 {
            self.current_active_lyric_line()
                .map(|line| (line, model::portrait_lyric_peek_rect(m.win_w, m.win_h)))
        } else {
            None
        };
        let more_dock_media_active = self
            .live
            .as_ref()
            .is_some_and(|l| l.pinned_media_app.is_some());
        let plan = Plan {
            settings_only: self.settings_host.is_some(),
            immersion,
            immersion_alpha: self.presence.immersion_alpha,
            cover_presence: self.presence.cover_presence,
            fusion_mix: if (render_mode == Mode::Window || lyrics_fusion_morph > 0.001) && render_bg {
                fusion_mix_raw
            } else {
                0.0
            },
            extended_mix: if render_mode == Mode::Window && render_bg {
                self.extended_mix_spring.position().clamp(0.0, 1.0) as f32
            } else {
                0.0
            },
            stage_polarity: self
                .scene
                .as_ref()
                .map_or_else(Default::default, PlayerScene::stage_polarity),
            lyrics_fusion,
            lyrics_fusion_morph,
            compact_morph: self.active_compact_morph,
            prev_track_title: self.presence.prev_meta.0.clone(),
            prev_track_artist: self.presence.prev_meta.1.clone(),
            meta_fade: self.presence.meta_fade,
            display_progress_frac,
            metrics: m.clone(),
            chrome: cl.chrome.clone(),
            bg: if self.presence.immersion_alpha <= 0.002
                || !self.scene.as_ref().is_some_and(PlayerScene::has_background)
            {
                None
            } else {
                self.bg_surface
            },
            dda_backdrop: dda_backdrop_surface,
            dda_window_glass,
            cover: self.cover_surface,
            prev_cover: self.prev_cover_surface,
            cover_fade: self.motion_art.cover_fade,
            motion: if motion_alpha > 0.001 {
                self.motion_surface
            } else {
                None
            },
            motion_alpha,
            amll_lyrics: amll_out.as_ref().map(|o| (o.surface, o.rect)),
            rows: plan_rows,
            lyric_hover: if self.wp.active { None } else { lf.lyric_hover },
            interlude: plan_interlude,
            bottom: plan_bottom,
            panels: pf.panels,
            position_ms: plan_position_ms,
            duration_ms: self.duration_ms,
            play_morph: self.play_morph.position() as f32,
            translation: self.display.show_translation,
            has_translation: self.has_any_translation(),
            badge,
            status,
            track_title,
            track_artist,
            title_marquee,
            artist_marquee,
            cursor: self.cursor,
            feedback: self.feedback.clone(),
            volume_enabled: self.volume.status().is_editable(),
            lyric_position_ms: self.lyric_time(),
            sync_enabled: self.sync.enabled(),
            sync_offset_ms: self.sync.offset_ms(),
            sync_label: crate::player::model::offset_label(self.sync.offset_ms()),
            more_dock: pf.more_dock,
            compact_search: pf.compact_search,
            more_dock_expand: self.more_dock_expand,
            more_dock_media_active,
            volume_label,
            volume_available,
            always_on_top: self.always_on_top,
            chrome_visible: lf.chrome_visible,
            content_alpha,
            chrome_alpha,
            compact_chrome_alpha: self.compact_chrome_alpha,
            window_chrome_alpha: self.window_chrome_alpha,
            window_meta_glide: self.window_meta_glide,
            album_meta_alpha: self.album_meta_alpha,
            cover_scale,
            cover_vis,
            portrait_morph,
            cover_swipe_x,
            portrait_peek_line,
            manual_search_open: self.manual_search.open,
            manual_search_text: self.manual_search.field.text.clone(),
            manual_search_caret: self.manual_search.field.caret(),
            manual_search_selection: self.manual_search.field.selection(),
            manual_search_focused: self.manual_search.focused,
            manual_search_searching: self.manual_search.searching,
            manual_search_submitted: self.manual_search.submitted,
            manual_search_scroll_px: self.manual_search.scroll_spring.position().max(0.0) as f32,
            manual_search_candidates: pf.manual_search_entries,
            desktop_lyrics_active: self.children.desktop_child.is_some(),
            wallpaper_mode: self.wp.active,
            picker_refresh_angle: self.picker_refresh_angle,
            mode: render_mode,
            fullscreen: render_fullscreen || self.wp.active,
            control_pending: self
                .live
                .as_ref()
                .is_some_and(|l| l.model.control_pending()),
            lyrics_visible: !self.lyrics_hidden(),
            lyrics_alpha,
            empty_notice,
            island: if self.wp.active { None } else { cl.island_plan },
            island_glass_panel: if self.wp.active {
                None
            } else {
                island_glass_panel
            },
            display: display_for_plan,
            settings_paint: pf.settings_paint,
            seek_preview_tip,
            tooltip,
            toast,
            fps_value,
            scroll_glass: if self.wp.active { None } else { cl.scroll_glass },
            scroll_line: if self.wp.active { None } else { lf.scroll_line },
            slider_lens: if self.wp.active { None } else { lf.slider_lens },
            button_lens: if self.wp.active { None } else { lf.button_lens },
            window_controls_alpha: if self.wp.active {
                0.0
            } else {
                self.window_controls_alpha
            },
            mode_bar: cl.mode_bar,
            mode_bar_glass: if self.wp.active { None } else { mode_bar_glass },
            mode_bar_lens: if self.wp.active { None } else { lf.mode_bar_lens },
            cover_quick_pill: if self.wp.active {
                None
            } else {
                cl.cover_quick_pill
            },
            cover_bar_glass: if self.wp.active { None } else { cover_bar_glass },
            cover_bar_lens: if self.wp.active { None } else { lf.cover_bar_lens },
            cover_bar_active: if let Some(Hot::CoverQuickSeg(k)) = self.pressed {
                k
            } else if !self.display.show_cover && render_mode == Mode::Window {
                2
            } else if self.display.cover_layout == model::CoverLayout::Classic {
                0
            } else {
                1
            },
            cover_pill_alpha: if self.wp.active {
                0.0
            } else {
                self.cover_pill_alpha
            },
            active_mode: if let Some(Hot::WindowModeItem(k)) = self.pressed {
                Some(k)
            } else {
                pf.active_mode_u8
            },
            portrait_fusion_header_alpha: self.portrait_fusion_header_alpha,
        };

        let picked = self.picked;
        let volume_value = self.volume.value();

        self.schedule_frame_redraw(
            RedrawInputs {
                render_mode,
                immersion,
                use_amll,
                amll_animating,
                lyrics_visible: !matches!(render_mode, Mode::Mini | Mode::Album)
                    && content_alpha > 0.005
                    && lyrics_alpha > 0.005,
                tooltip_animating,
                toast_animating,
                marquee_animating,
                nocover_island: cl.nocover_island,
                feedback_pending: lf.feedback_pending,
                translation_pending: pf.translation_pending,
                cap_hovered: cl.cap_hovered,
                window_auto_hide: cl.window_auto_hide,
                want_dda,
                dda_has_frame: dda_frame.is_some(),
                dda_changed,
                dda_origin_changed,
                tooltip_wait_ms,
                now,
            },
            window,
            cx,
        );

        let fold_obstacle = cl.compact_fold_allowed
            && !self.tool.panels().any_open()
            && !self.settings.open
            && !self.picker_open;
        let drag_regions = self.build_drag_regions(
            &m,
            render_mode,
            fold_obstacle,
            cl.fold_box,
            cl.island_plan,
            cl.cap_allowed,
            cl.cap_rects,
            cl.mode_bar,
            cl.cover_quick_pill,
        );
        let drag_view = cx.entity().downgrade();
        let input_entity = cx.entity();
        let input_focus = self.focus.clone();
        let input_active = (self.settings.open && self.settings.active_text_field().is_some())
            || self.manual_search_input_active();
        let view_w = plan.metrics.win_w;
        let view_h = plan.metrics.win_h;
        let canvas = canvas(
            move |_bounds, _window, _cx| {},
            move |bounds, _state, window, cx| {
                if input_active {
                    window.handle_input(
                        &input_focus,
                        gpui::ElementInputHandler::new(bounds, input_entity.clone()),
                        cx,
                    );
                }
                paint_frame(window, cx, &plan, &candidates, picked, volume_value);
                let view = drag_view.clone();
                window.on_mouse_event(move |ev: &MouseMoveEvent, phase, _window, cx| {
                    if phase != DispatchPhase::Bubble || !ev.dragging() {
                        return;
                    }
                    let x = f32::from(ev.position.x);
                    let y = f32::from(ev.position.y);
                    if x >= 0.0 && y >= 0.0 && x < view_w && y < view_h {
                        return;
                    }
                    let _ = view.update(cx, |this, cx| {
                        if !this.has_active_press() {
                            return;
                        }
                        this.cursor = Some((x, y));
                        let now = this.now_ms();
                        this.record_cursor_activity(now);
                        this.on_drag(x, y);
                        cx.notify();
                    });
                });
            },
        )
        .size_full();

        self.build_root_element(canvas, drag_regions, fold_obstacle, cl.fold_box, cx)
    }
}
