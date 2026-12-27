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
        self.shaper.clear();
        if let Some(scene) = self.scene.as_ref() {
            scene.flush_and_trim();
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
        let (sw, sh) = (632.0_f32, 496.0_f32);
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
