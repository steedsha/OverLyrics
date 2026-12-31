//! Shared child-window lifecycle, config patch, settings launch, and toast coordinators.
use super::*;

impl PlayerView {
    pub(super) fn apply_desktop_cfg_patch(
        &mut self,
        cfg: &crate::player::desktop_lyrics::DesktopLyricsConfig,
        persist_live: bool,
    ) {
        let patch = cfg.to_patch();
        if persist_live {
            if let Some(live) = self.live.as_ref() {
                let _ = live.config.patch(patch.clone());
            }
        }
        if let Some(obj) = self.settings.config.as_object_mut() {
            if let Some(dl) = patch.get("desktopLyrics") {
                obj.insert("desktopLyrics".into(), dl.clone());
            }
        }
    }

    pub fn save_desktop_lyrics_cfg(&mut self, cfg: &crate::player::desktop_lyrics::DesktopLyricsConfig) {
        self.apply_desktop_cfg_patch(cfg, true);
    }

    pub(super) fn persist_desktop_child_bounds(&mut self, child: AnyWindowHandle, cx: &mut App) {
        let mut cfg = self.children.desktop_bridge.read_cfg();
        let _ = child.update(cx, |_, w, _| {
            let b = w.bounds();
            cfg.set_pos(f32::from(b.origin.x), f32::from(b.origin.y));
            cfg.set_size(f32::from(b.size.width), f32::from(b.size.height));
        });
        self.children.desktop_bridge.set_cfg(cfg.clone());
        self.save_desktop_lyrics_cfg(&cfg);
    }

    pub(super) fn close_desktop_child(&mut self, cx: &mut App) -> bool {
        let Some(child) = self.children.desktop_child.take() else {
            self.children.desktop_child_view = None;
            return false;
        };
        if let Some(view) = self.children.desktop_child_view.take().and_then(|v| v.upgrade()) {
            view.update(cx, |dl, cx| dl.close_popovers(cx));
        }
        self.persist_desktop_child_bounds(child, cx);
        let _ = child.update(cx, |_, w, _| w.remove_window());
        true
    }

    pub fn clear_desktop_child_state(&mut self) {
        self.children.desktop_child = None;
        self.children.desktop_child_view = None;
    }

    pub(super) fn quit_app(&mut self, cx: &mut App) {
        if self.quitting {
            return;
        }
        self.quitting = true;
        self.flush_pending_desktop_cfg_save();
        self.settings.finish_edit(self.now_ms(), true);
        self.exit_wallpaper_mode(cx, false);
        if let Some(child) = self.children.settings_child.take() {
            let _ = child.update(cx, |_, w, _| w.remove_window());
        }
        self.close_desktop_child(cx);
        if let Some(child) = self.children.tray_menu.take() {
            let _ = child.update(cx, |_, w, _| w.remove_window());
        }
        if let Some(child) = self.children.close_dialog.take() {
            let _ = child.update(cx, |_, w, _| w.remove_window());
        }
        // Close any stray popover windows (currently leased windows return Err and are skipped).
        for win in cx.windows() {
            let _ = win.update(cx, |_, w, _| w.remove_window());
        }
        self.children.tray = None;
        cx.quit();
    }

    /// Synchronously releases heavy GPU/decoder/shaper memory when the main window is hidden
    /// (minimized to tray or swapped to desktop lyrics). Resources recreate automatically on show.
    pub(super) fn release_hidden_main_window_resources(&mut self, window: &mut Window) {
        if let Some(old_bg) = self.bg_surface.take() {
            window.destroy_custom_surface(old_bg);
        }
        self.bg_size = (0, 0);
        if let Some(old_prev) = self.prev_cover_surface.take() {
            window.destroy_custom_surface(old_prev);
        }
        if let Some(old_icon) = self.about_icon_surface.take() {
            window.destroy_custom_surface(old_icon);
        }
        self.motion_art.cover_fade = 1.0;
        if let Some(scene) = self.scene.as_mut() {
            scene.pause_audio();
            scene.reclaim_fusion_output();
            scene.clear_prev_cover();
            // Shrink the 1280px offscreen present target to 1x1 while keeping the small
            // 200px GpuScene intact so showing the window repaints immediately without
            // needing to re-decode the album cover.
            scene.resize(1, 1);
        }
        self.clear_motion_surface(window);
        // Clear dispatch tracking so returning to the main window seamlessly reloads the motion cover.
        self.motion_art.dispatched = None;
        self.motion_art.debounce_deadline_ms = None;
        self.motion_art.fade = 0.0;
        self.glass.destroy_all(window);
        self.amll.release_gpu(window);
        self.amll_hidden_since_ms = None;
        self.window_shadow.detach();
        self.prepare_main_window_dda_reset();
        self.shaper.clear_and_shrink();
        if let Some(scene) = self.scene.as_ref() {
            scene.flush_and_trim();
        }
    }

    /// Drives the tiered memory lifecycle (`Active -> SoftIdle -> DeepIdle -> Hidden`)
    /// on both visible render frames and hidden/minimized window-handle wakeups.
    pub(super) fn step_memory_lifecycle(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.settings_host.is_some()
            || self.quitting
            || self.cfg.capture_rgba.is_some()
            || self.cfg.scenario.is_some()
        {
            return;
        }
        let visible = window.is_visible();
        let has_track = self.source != Source::Live
            || self.live.as_ref().is_some_and(|l| l.track.is_some());
        let target_accent_hex = if self.display.accent_auto {
            self.cover_accent_hex.unwrap_or(self.display.accent_hex)
        } else {
            self.display.accent_hex
        };
        let interacting = self.has_active_press()
            || self.mode_transition.is_some()
            || self.presence.is_animating(target_accent_hex, self.duration_ms)
            || self.settings.open
            || self.picker_open
            || self.tool.panels().any_open()
            || self.amll.is_browsing()
            || self.browse_state.is_some();
        let input = oly_core::MemoryInput {
            visible,
            playing: self.playing,
            has_track,
            interacting,
            wallpaper_occluded: self.wp.should_release_gpu(),
        };
        let actions = self.memory_lifecycle.step(self.now_ms(), input);

        if actions.enter_hidden {
            self.release_hidden_main_window_resources(window);
            window.trim_gpu_memory(true, false);
            if let Some(live) = self.live.as_ref() {
                live.trim_idle_caches();
            }
            if self.wp.should_release_gpu()
                && let Some(bar) = self
                    .children
                    .wallpaper_control_bar_view
                    .as_ref()
                    .and_then(WeakEntity::upgrade)
            {
                bar.update(cx, |b, cx| {
                    b.reclaim_idle_popovers(std::time::Duration::ZERO, cx);
                });
            }
        } else if actions.enter_deep_idle {
            if let Some(old_bg) = self.bg_surface.take() {
                window.destroy_custom_surface(old_bg);
            }
            self.bg_size = (0, 0);
            self.clear_motion_surface(window);
            if let Some(scene) = self.scene.as_mut() {
                scene.release_deep_idle();
            }
            self.amll.clear(window);
            self.shaper.clear_and_shrink();
            self.shrink_idle_row_buffers();
            window.trim_gpu_memory(false, false);
            if let Some(live) = self.live.as_ref() {
                live.trim_idle_caches();
            }
        } else if actions.enter_soft_idle {
            let mut trimmed = self.amll.release_idle_scratch();
            if let Some(scene) = self.scene.as_mut() {
                trimmed |= scene.release_soft_idle();
            }
            if let Some(p) = self.glass.button_lens.as_mut() {
                trimmed |= p.maybe_release_idle_scratch(std::time::Duration::ZERO);
            }
            if let Some(p) = self.glass.segmented_lens.as_mut() {
                trimmed |= p.maybe_release_idle_scratch(std::time::Duration::ZERO);
            }
            if let Some(p) = self.glass.tab_lens.as_mut() {
                trimmed |= p.maybe_release_idle_scratch(std::time::Duration::ZERO);
            }
            self.shaper.clear_and_shrink();
            if let Some(live) = self.live.as_ref() {
                live.trim_idle_caches();
            }
            if trimmed && let Some(scene) = self.scene.as_ref() {
                scene.flush_and_trim();
            }
        }

        if actions.suspend_swap_chain && (!window.is_visible() || self.wp.should_release_gpu()) {
            window.trim_gpu_memory(true, true);
        }

        if actions.trim_working_set {
            #[cfg(windows)]
            {
                let cooldown = std::time::Duration::from_millis(
                    oly_platform_win::memory::DEFAULT_TRIM_COOLDOWN_MS,
                );
                oly_platform_win::memory::request_process_working_set_trim(cooldown);
            }
        }

        if let Some(wait_ms) = actions.next_wakeup_ms
            && !self.memory_timer_pending
        {
            self.memory_timer_pending = true;
            let handle = window.window_handle();
            let timer = cx
                .background_executor()
                .timer(std::time::Duration::from_millis(wait_ms));
            cx.spawn(async move |view, cx| {
                timer.await;
                let updated = handle.update(cx, |_, w, cx| {
                    let _ = view.update(cx, |pv, cx| {
                        pv.memory_timer_pending = false;
                        pv.step_memory_lifecycle(w, cx);
                    });
                });
                if updated.is_err() {
                    let _ = view.update(cx, |pv, _| {
                        pv.memory_timer_pending = false;
                    });
                }
            })
            .detach();
        }
    }

    /// Releases oversized empty row/spring Vec capacities during deep idle without
    /// thrashing normal track switches.
    fn shrink_idle_row_buffers(&mut self) {
        const CAP_THRESHOLD: usize = 128;
        if self.rows.is_empty() && self.rows.capacity() > CAP_THRESHOLD {
            self.rows = Vec::new();
        }
        if self.lines.is_empty() && self.lines.capacity() > CAP_THRESHOLD {
            self.lines = Vec::new();
        }
        if self.group_motion.is_empty() && self.group_motion.capacity() > CAP_THRESHOLD {
            self.group_motion = Vec::new();
        }
        if self.group_bg_slide.is_empty() && self.group_bg_slide.capacity() > CAP_THRESHOLD {
            self.group_bg_slide = Vec::new();
        }
        if self.group_bg_alpha.is_empty() && self.group_bg_alpha.capacity() > CAP_THRESHOLD {
            self.group_bg_alpha = Vec::new();
        }
        if self.group_passed_alpha.is_empty() && self.group_passed_alpha.capacity() > CAP_THRESHOLD
        {
            self.group_passed_alpha = Vec::new();
        }
        if self.main_scale.is_empty() && self.main_scale.capacity() > CAP_THRESHOLD {
            self.main_scale = Vec::new();
        }
        if self.bg_scale.is_empty() && self.bg_scale.capacity() > CAP_THRESHOLD {
            self.bg_scale = Vec::new();
        }
    }

    /// Clears WDA capture affinity and schedules a clean DDA/DWM surface teardown + 2-frame
    /// warmup across `SW_HIDE -> SW_SHOW` transitions so Win11 DirectComposition never blanks.
    pub(super) fn prepare_main_window_dda_reset(&mut self) {
        self.native_background = None;
        self.glass.dda_exclude_applied = false;
        self.glass.dda_reset_pending = true;
        self.glass.dda_visible_frames = 0;
        if let Some(h) = self.main_hwnd {
            oly_ui::win32_window::set_exclude_from_capture(h, false);
        }
    }

    pub(super) fn open_settings_at_page(&mut self, page: usize, cx: &mut Context<Self>) {
        let main_visible = !self.wp.active
            && self.children.desktop_child.is_none()
            && self.main_hwnd.is_some_and(crate::player::tray::is_hwnd_visible);
        if !main_visible {
            self.open_standalone_settings_window(page, cx);
            return;
        }
        if let Some(h) = self.main_hwnd {
            crate::player::tray::focus_main_hwnd(h);
        }
        self.settings.set_kind(settings::SettingsKind::Application);
        self.settings.set_page_immediate(page);
        self.settings.set_scroll_immediate(0.0);
        self.settings.close_choice();
        self.tool.set_more_open(false);
        self.picker_open = false;
        match self.tool.mode() {
            Some(Mode::Mini) => {
                self.settings.open = false;
                self.pending_mode = Some(1);
                self.children.pending_settings_after_mode = Some(page);
            }
            Some(Mode::Lyrics | Mode::Album) if self.settings_host.is_none() => {
                self.settings.open = false;
                self.children.pending_settings_window = Some(page);
            }
            _ => {
                self.settings_sheet_offset = [0.0, 0.0];
                self.settings_sheet_drag = None;
                self.settings.open = true;
            }
        }
    }

    pub(super) fn open_standalone_settings_window(&mut self, page: usize, cx: &mut Context<Self>) {
        let (sw, sh) = (660.0_f32, 520.0_f32);
        let (dx, dy, dw, dh, display_id) = cx
            .displays()
            .into_iter()
            .next()
            .map(|d| {
                let vb = d.visible_bounds();
                (
                    f32::from(vb.origin.x),
                    f32::from(vb.origin.y),
                    f32::from(vb.size.width),
                    f32::from(vb.size.height),
                    Some(d.id()),
                )
            })
            .unwrap_or((0.0, 0.0, 1920.0, 1040.0, None));
        let rect = Box4::new(dx + (dw - sw) * 0.5, dy + (dh - sh) * 0.5, sw, sh);
        self.open_settings_window_at(rect, None, display_id, page, true, cx);
    }

    pub(super) fn trigger_picker_folder(&mut self) {
        if self.pending_folder_rx.is_none() {
            let (tx, rx) = std::sync::mpsc::channel();
            self.pending_folder_rx = Some(rx);
            std::thread::Builder::new()
                .name("lyric-folder-dialog".into())
                .spawn(move || {
                    let _ = tx.send(oly_platform_win::file_dialog::pick_lyrics_folder());
                })
                .ok();
        }
    }

    pub(super) fn show_toast(&mut self, msg: impl Into<String>) {
        let now = self.now_ms();
        self.toast = Some((msg.into(), now + 1800.0));
    }
}
