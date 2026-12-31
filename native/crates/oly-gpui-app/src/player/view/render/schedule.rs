//! Frame redraw cadence, cursor/chrome idle timers, and window drag regions.

use super::*;

pub(super) struct RedrawInputs {
    pub(super) render_mode: Mode,
    pub(super) immersion: bool,
    pub(super) use_amll: bool,
    pub(super) amll_animating: bool,
    pub(super) lyrics_visible: bool,
    pub(super) chrome_visible: bool,
    pub(super) tooltip_animating: bool,
    pub(super) toast_animating: bool,
    pub(super) marquee_animating: bool,
    pub(super) nocover_island: bool,
    pub(super) feedback_pending: bool,
    pub(super) translation_pending: bool,
    pub(super) cap_hovered: bool,
    pub(super) window_auto_hide: bool,
    pub(super) want_dda: bool,
    pub(super) dda_has_frame: bool,
    pub(super) dda_changed: bool,
    pub(super) dda_origin_changed: bool,
    pub(super) tooltip_wait_ms: Option<u64>,
    pub(super) now: f64,
}

impl PlayerView {
    pub(super) fn schedule_frame_redraw(
        &mut self,
        inp: RedrawInputs,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let now = inp.now;
        if self.sync_repeat.is_active() {
            if matches!(self.pressed, Some(Hot::SyncMinus | Hot::SyncPlus))
                && oly_ui::win32_window::is_left_mouse_down()
            {
                self.sync_repeat
                    .set_shift(oly_ui::win32_window::is_shift_down());
                let step = self.sync_repeat.step(now);
                if step != 0 {
                    self.nudge_sync(step as i64 * 200);
                }
            } else {
                self.sync_repeat.cancel();
            }
        }

        let dda_warming_up = self.glass.dda_reset_pending
            || (self.display.desktop_refraction
                && window.is_visible()
                && self.glass.dda_visible_frames < 2
                && (!inp.immersion || self.settings_host.is_some()));
        let target_accent_hex = if self.display.accent_auto {
            self.cover_accent_hex.unwrap_or(self.display.accent_hex)
        } else {
            self.display.accent_hex
        };
        let animating = self.settings.animating()
            || dda_warming_up
            || self.presence.is_animating(target_accent_hex, self.duration_ms)
            || inp.tooltip_animating
            || inp.toast_animating
            || inp.marquee_animating
            || self.sync_repeat.is_active()
            || !self.picker_scroll_spring.arrived()
            || !self.manual_search.scroll_spring.arrived()
            || self.settings.status_alpha > 0.001
            || !self.lyrics_center.arrived()
            || (self.lyrics_reveal_alpha > 0.001 && self.lyrics_reveal_alpha < 0.999)
            || !self.cover_scale_spring.arrived()
            || !self.cover_vis_spring.arrived()
            || !self.fusion_mix_spring.arrived()
            || !self.lyrics_fusion_morph.arrived()
            || !self.portrait_morph.arrived()
            || !self.cover_swipe_spring.arrived()
            || self.mode_lens.pending()
            || self.cover_lens.pending()
            || (self.portrait_fusion_header_alpha > 0.001 && self.portrait_fusion_header_alpha < 0.999)
            || self.staged_mode.is_some()
            || self.pending_mode.is_some()
            || self.pending_lyrics_size_save.is_some()
            || self.pending_lyrics_size_reset
            || self.mode_transition.is_some()
            || self.volume.has_pending_write()
            || self.motion_art.cover_fade < 1.0
            || (self.motion_art.fade > 0.001 && self.motion_art.fade < 0.999)
            || (self.display.motion_cover
                && self.display.show_cover
                && !self.motion_art.frozen_for_switch
                && self.motion_art.fade < 0.999
                && self
                    .scene
                    .as_ref()
                    .is_some_and(PlayerScene::has_motion_frame))
            || (self.island_drop > 0.001 && self.island_drop < 0.999)
            || (inp.nocover_island && (now - self.island_wake_ms) < 3800.0)
            || self.cover_gone_at_ms.is_some_and(|t| now - t < 240.0)
            || (self.compact_chrome_alpha > 0.001 && self.compact_chrome_alpha < 0.999)
            || (self.window_chrome_alpha > 0.001 && self.window_chrome_alpha < 0.999)
            || (self.window_meta_glide > 0.001 && self.window_meta_glide < 0.999)
            || self.window_meta_hide_since.is_some_and(|t| now - t < 240.0)
            || self.window_meta_wake_since.is_some_and(|t| now - t < 200.0)
            || (self.album_meta_alpha > 0.001 && self.album_meta_alpha < 0.999)
            || (!self.display.motion_cover && self.motion_art.fade > 0.001)
            || self
                .scene
                .as_ref()
                .is_some_and(|s| s.has_motion() && !s.has_motion_frame())
            || self.children.pending_settings_window.is_some()
            || !self.play_morph.arrived()
            || inp.feedback_pending
            || inp.translation_pending
            || self.panel_motion.iter().any(PanelMotion::pending)
            || self.dropdown_scroll_drag.is_some()
            || (self.dropdown_scroll_press > 0.005 && self.dropdown_scroll_press < 0.995)
            || self.picker_refresh_spinning
            || self.picker_refresh_angle > 0.0
            || (!inp.use_amll
                && ((self.browse_state.is_none() && self.follow.pending())
                    || self.group_motion.iter().any(model::RowMotion::pending)
                    || self.group_bg_slide.iter().any(model::RowMotion::pending)
                    || self.main_scale.iter().any(model::RowMotion::pending)
                    || self.bg_scale.iter().any(model::RowMotion::pending)
                    || self
                        .bottom_motion
                        .as_ref()
                        .is_some_and(model::RowMotion::pending)
                    || self
                        .group_bg_alpha
                        .iter()
                        .any(|&a| a > 0.001 && a < 0.999)
                    || self
                        .group_passed_alpha
                        .iter()
                        .any(|&a| a > 0.001 && a < 0.999)
                    || (self.bottom_alpha - self.bottom_target_alpha).abs() > 0.001
                    || (!self.rows.is_empty() && self.interlude_dots.pending())
                    || self.scroll.engine().is_interacting()
                    || self.scroll.engine().has_inertia()))
            || self.scene.as_ref().is_some_and(|s| {
                s.has_background_work() || s.is_ext_transition_settling()
            })
            || (!inp.use_amll && self.playing && inp.lyrics_visible && !self.rows.is_empty())
            || self.scenario.is_some()
            || self.cfg.seconds.is_some()
            || inp.amll_animating
            || (inp.use_amll && self.playing && self.amll.is_browsing())
            || self.thumb_elastic.pending()
            || self.drag_thumb.is_some()
            || (inp.cap_hovered && self.window_controls_alpha < 0.999)
            || (!inp.cap_hovered && self.window_controls_alpha > 0.001)
            || (self.mode_bar_expand > 0.001 && self.mode_bar_expand < 0.999)
            || (self.more_dock_expand > 0.001 && self.more_dock_expand < 0.999)
            || !self.more_dock_width_spring.arrived()
            || !self.more_dock_scroll_x.arrived()
            || self.cover_bar_motion.pending();
        // 60 Hz pacing for dynamic immersion background / motion cover when no
        // native-refresh UI morph or lyric scroll animation needs 239 Hz.
        let motion_visible_in_mode =
            inp.render_mode != Mode::Lyrics || self.is_lyrics_fusion(inp.render_mode);
        let cadence_60hz = (inp.immersion
            && self
                .scene
                .as_ref()
                .is_some_and(PlayerScene::is_background_moving))
            || (self.playing
                && self.display.motion_cover
                && self.display.show_cover
                && motion_visible_in_mode
                && self.motion_art.fade > 0.001
                && self
                    .scene
                    .as_ref()
                    .is_some_and(PlayerScene::has_motion_frame));
        let paced_delay_ms: Option<u64> = if animating {
            None
        } else if cadence_60hz {
            Some(16)
        } else if self.playing {
            // No moving backdrop, motion cover, or active animation: 8 Hz when
            // progress bar / clock are visible, 4 Hz when chrome is hidden.
            Some(if inp.chrome_visible { 120 } else { 250 })
        } else {
            None
        };
        let sidecar_open = self
            .children
            .settings_child_view
            .as_ref()
            .is_some_and(|w| w.upgrade().is_some());
        if !sidecar_open && self.children.settings_child.is_some() {
            self.children.settings_child = None;
            self.children.settings_child_view = None;
            if let Some(scene) = self.scene.as_ref() {
                scene.flush_and_trim();
            }
        }
        let cursor_can_hide = self.settings_host.is_none()
            && !self.wp.active
            && !sidecar_open
            && self.children.close_dialog.is_none()
            && window.is_window_active()
            && matches!(inp.render_mode, Mode::Window | Mode::Lyrics)
            && !self.tool.panels().any_open()
            && !self.mode_bar_open
            && !self.cover_bar_open
            && !self.settings.open
            && !self.picker_open
            && self.pressed.is_none()
            && self.drag_thumb.is_none()
            && self.active_switch_rubber.is_none()
            && self.settings.editing_key.is_none()
            && (self.cursor.is_some() || window.is_fullscreen());
        if cursor_can_hide && now - self.cursor_idle_ms >= 3000.0 && cx.is_cursor_visible() {
            window.hide_cursor_until_mouse_moves(cx);
        }
        if (self.settings_host.is_none() || self.display.desktop_refraction)
            && self.frames == 1
            && self.cfg.capture_rgba.is_none()
            && self.cfg.scenario.is_none()
        {
            window.request_animation_frame();
        }
        let dda_interactive = window.is_window_active() || self.cursor.is_some() || self.playing;
        let dda_cadence = if inp.want_dda {
            Some(self.glass.dda_pacer.next_with_focus(
                animating,
                !inp.dda_has_frame,
                inp.dda_changed,
                inp.dda_origin_changed,
                dda_interactive,
            ))
        } else {
            self.glass.dda_pacer.reset();
            None
        };
        let drive_immediate = match dda_cadence {
            Some(oly_ui::dda::DdaCadence::Immediate) => true,
            Some(oly_ui::dda::DdaCadence::PollAfter(_)) => false,
            None => animating,
        };
        let allow_motion_fade_tick = !self.wp.should_release_gpu()
            && self.motion_surface.is_some()
            && self.motion_art.fade > 0.001;
        if drive_immediate && window.is_visible() && (!self.wp.sleeping || allow_motion_fade_tick) {
            window.request_animation_frame();
        } else {
            if let Some(delay_ms) = paced_delay_ms {
                if window.is_visible() && !self.wp.sleeping && !self.paced_redraw_pending {
                    self.paced_redraw_pending = true;
                    let timer = cx
                        .background_executor()
                        .timer(std::time::Duration::from_millis(delay_ms));
                    cx.spawn(async move |view, cx| {
                        timer.await;
                        let _ = view.update(cx, |view, cx| {
                            view.paced_redraw_pending = false;
                            cx.notify();
                        });
                    })
                    .detach();
                }
            }
            if let Some(oly_ui::dda::DdaCadence::PollAfter(delay)) = dda_cadence {
                if window.is_visible() && !self.wp.sleeping && !self.glass.dda_poll_pending {
                    self.glass.dda_poll_pending = true;
                    let timer = cx.background_executor().timer(delay);
                    cx.spawn(async move |view, cx| {
                        timer.await;
                        let _ = view.update(cx, |view, cx| {
                            view.glass.dda_poll_pending = false;
                            cx.notify();
                        });
                    })
                    .detach();
                }
            }
            if (self.source == Source::Live || crate::updater::global().is_busy())
                && !self.live_poll_pending
            {
                self.live_poll_pending = true;
                let poll_ms = if window.is_visible() && !self.wp.sleeping {
                    120
                } else if self.playing {
                    250
                } else {
                    500
                };
                let executor = cx.background_executor().clone();
                cx.spawn(async move |view, cx| {
                    loop {
                        executor
                            .timer(std::time::Duration::from_millis(poll_ms))
                            .await;
                        let mut should_wake = false;
                        let keep_polling = view
                            .update(cx, |view, _| {
                                if view.quitting {
                                    view.live_poll_pending = false;
                                    return false;
                                }
                                if view.has_pending_background_wakeup() {
                                    view.live_poll_pending = false;
                                    should_wake = true;
                                    return false;
                                }
                                true
                            })
                            .unwrap_or(false);
                        if should_wake {
                            let _ = view.update(cx, |_, cx| cx.notify());
                        }
                        if !keep_polling {
                            break;
                        }
                    }
                })
                .detach();
            }
            if let Some(wait_ms) = inp.tooltip_wait_ms {
                if !self.tooltip_wake_pending {
                    self.tooltip_wake_pending = true;
                    let timer = cx
                        .background_executor()
                        .timer(std::time::Duration::from_millis(wait_ms));
                    cx.spawn(async move |view, cx| {
                        timer.await;
                        let _ = view.update(cx, |view, cx| {
                            view.tooltip_wake_pending = false;
                            cx.notify();
                        });
                    })
                    .detach();
                }
            }
        }
        // Keep auto-hide timers armed regardless of `drive_immediate` so
        // transitioning from animated/playing frames to idle never drops the wakeup.
        if cursor_can_hide && now - self.cursor_idle_ms < 3000.0 && !self.cursor_hide_pending {
            self.cursor_hide_pending = true;
            let wait_ms = ((3050.0 - (now - self.cursor_idle_ms)).clamp(50.0, 3050.0)) as u64;
            let timer = cx
                .background_executor()
                .timer(std::time::Duration::from_millis(wait_ms));
            cx.spawn(async move |view, cx| {
                timer.await;
                let _ = view.update(cx, |view, cx| {
                    view.cursor_hide_pending = false;
                    cx.notify();
                });
            })
            .detach();
        }
        if inp.window_auto_hide
            && now - self.chrome_wake_ms < 3000.0
            && !self.window_chrome_hide_pending
        {
            self.window_chrome_hide_pending = true;
            let wait_ms = ((3050.0 - (now - self.chrome_wake_ms)).clamp(50.0, 3050.0)) as u64;
            let timer = cx
                .background_executor()
                .timer(std::time::Duration::from_millis(wait_ms));
            cx.spawn(async move |view, cx| {
                timer.await;
                let _ = view.update(cx, |view, cx| {
                    view.window_chrome_hide_pending = false;
                    cx.notify();
                });
            })
            .detach();
        }
        if self.pending_resize_settle && !self.resize_settle_timer_pending {
            self.resize_settle_timer_pending = true;
            let wait_ms = ((320.0 - (now - self.last_resize_ms)).clamp(30.0, 320.0)) as u64;
            let timer = cx
                .background_executor()
                .timer(std::time::Duration::from_millis(wait_ms));
            cx.spawn(async move |view, cx| {
                timer.await;
                let _ = view.update(cx, |view, cx| {
                    view.resize_settle_timer_pending = false;
                    cx.notify();
                });
            })
            .detach();
        }
        if let Some(since) = self.amll_hidden_since_ms {
            if !self.amll_release_timer_pending {
                self.amll_release_timer_pending = true;
                let wait_ms = ((1550.0 - (now - since)).clamp(50.0, 1550.0)) as u64;
                let timer = cx
                    .background_executor()
                    .timer(std::time::Duration::from_millis(wait_ms));
                cx.spawn(async move |view, cx| {
                    timer.await;
                    let _ = view.update(cx, |view, cx| {
                        view.amll_release_timer_pending = false;
                        cx.notify();
                    });
                })
                .detach();
            }
        }
        if self
            .scene
            .as_ref()
            .is_some_and(PlayerScene::has_pending_fusion_release)
            && !self.fusion_release_timer_pending
        {
            self.fusion_release_timer_pending = true;
            let timer = cx
                .background_executor()
                .timer(std::time::Duration::from_millis(1550));
            cx.spawn(async move |view, cx| {
                timer.await;
                let _ = view.update(cx, |view, cx| {
                    view.fusion_release_timer_pending = false;
                    cx.notify();
                });
            })
            .detach();
        }
        if inp.render_mode == Mode::Lyrics
            && self.is_lyrics_fusion(inp.render_mode)
            && now - self.portrait_header_wake_ms < 3000.0
            && !self.portrait_header_hide_pending
        {
            self.portrait_header_hide_pending = true;
            let wait_ms =
                ((3050.0 - (now - self.portrait_header_wake_ms)).clamp(50.0, 3050.0)) as u64;
            let timer = cx
                .background_executor()
                .timer(std::time::Duration::from_millis(wait_ms));
            cx.spawn(async move |view, cx| {
                timer.await;
                let _ = view.update(cx, |view, cx| {
                    view.portrait_header_hide_pending = false;
                    cx.notify();
                });
            })
            .detach();
        }
    }

    /// Returns true if any background worker, bridge, or playback timer actually has
    /// pending work so idle polling avoids blind 8.3 Hz / 2–4 Hz full GPUI repaints.
    fn has_pending_background_wakeup(&self) -> bool {
        if self.playing
            || self.wp.active
            || self.toast.is_some()
            || self.motion_art.debounce_deadline_ms.is_some()
            || self.vol_sync.read_id.is_some()
            || self.pending_folder_rx.is_some()
            || self.pending_data_dir_rx.is_some()
            || self.pending_apple_login_rx.is_some()
            || self.pending_import_rx.is_some()
            || self.children.tray_bridge.has_pending()
            || self.children.desktop_bridge.has_pending()
            || self.children.wallpaper_bridge.has_pending()
            || self.children.close_dialog_bridge.has_result()
            || self.trans.worker.as_ref().is_some_and(|w| w.has_result())
            || crate::updater::global().is_busy()
            || crate::poll::global().has_pending_ui()
        {
            return true;
        }
        if let Some(live) = self.live.as_ref() {
            let inbox_nonempty = !live
                .inbox
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_empty();
            if inbox_nonempty
                || live.search.has_result()
                || live.artwork.has_result()
                || live.motion.has_result()
                || live.local_folder.scan_version() != self.last_local_scan_version
            {
                return true;
            }
        }
        false
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn build_drag_regions(
        &self,
        m: &model::Metrics,
        render_mode: Mode,
        fold_obstacle: bool,
        fold_box: Box4,
        island_plan: Option<(Box4, f32)>,
        cap_allowed: bool,
        cap_rects: [Box4; 4],
        mode_bar: ModeBarLayout,
        cover_quick_pill: Option<CoverQuickPillLayout>,
    ) -> Vec<Box4> {
        let [_, cap_min, cap_fs, cap_close] = cap_rects;
        let mut drag_metrics = m.clone();
        if (render_mode == Mode::Window && self.lyrics_hidden())
            || render_mode == Mode::Lyrics
        {
            // Only visible lyric rows (`Hot::LyricRow` in `self.hot`) block dragging in portrait mode.
            drag_metrics.lyric_viewport = Box4::default();
        }
        if self.settings_host.is_some() {
            if self.settings.modal.is_none() && self.settings.open_choice.is_none() {
                let r = Box4::new(0.0, 0.0, m.win_w.max(320.0), m.win_h.max(280.0));
                let close_box = Settings::close_rect_for(self.settings.kind, r);
                let mut regs = vec![Box4::new(0.0, 0.0, (close_box.x - 8.0).max(40.0), 44.0)];
                if self.settings.kind == settings::SettingsKind::Application {
                    let sw = Settings::sidebar_width_for(self.settings.kind, r);
                    let last_tab_bot = 52.0 + self.settings.pages().len() as f32 * 38.0 + 6.0;
                    if m.win_h > last_tab_bot + 16.0 {
                        regs.push(Box4::new(0.0, last_tab_bot, sw, m.win_h - last_tab_bot));
                    }
                }
                regs
            } else {
                Vec::new()
            }
        } else {
            input::drag_regions(
                &drag_metrics,
                self.hot
                    .iter()
                    .map(|(_, r)| *r)
                    .chain(self.panel_bounds.iter().copied())
                    .chain(fold_obstacle.then_some(fold_box))
                    .chain(island_plan.map(|(ir, _)| ir))
                    .chain(cover_quick_pill.map(|g| g.pill))
                    .chain((cap_allowed && mode_bar.expand > 0.01).then_some(mode_bar.bar))
                    .chain(cap_allowed.then_some(mode_bar.toggle))
                    .chain(
                        cap_allowed
                            .then_some([cap_min, cap_fs, cap_close])
                            .into_iter()
                            .flatten(),
                    ),
            )
        }
    }
}
