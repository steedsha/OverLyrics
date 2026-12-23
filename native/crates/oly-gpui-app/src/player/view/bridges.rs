//! Child-window, desktop lyrics, tray, and wallpaper mode bridge coordinators.
use super::*;

impl PlayerView {
    pub fn save_desktop_lyrics_cfg(&mut self, cfg: &crate::player::desktop_lyrics::DesktopLyricsConfig) {
        let patch = cfg.to_patch();
        if let Some(live) = self.live.as_ref() {
            let _ = live.config.patch(patch.clone());
        }
        if let Some(obj) = self.settings.config.as_object_mut() {
            if let Some(dl) = patch.get("desktopLyrics") {
                obj.insert("desktopLyrics".into(), dl.clone());
            }
        }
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
        self.window_shadow.detach();
        self.prepare_main_window_dda_reset();
        self.shaper.clear();
    }

    pub(super) fn minimize_to_tray(&mut self, window: &mut Window, cx: &mut App) {
        if let Some(child) = self.children.settings_child.take() {
            let _ = child.update(cx, |_, w, _| w.remove_window());
        }
        if let Some(child) = self.children.close_dialog.take() {
            let _ = child.update(cx, |_, w, _| w.remove_window());
        }
        self.settings.open = false;
        self.picker_open = false;
        self.tool.set_more_open(false);
        self.pending_mode = None;
        self.mode_transition = None;
        self.release_hidden_main_window_resources(window);
        let hwnd = self
            .main_hwnd
            .or_else(|| oly_ui::win32_window::hwnd_from_window(window));
        if let Some(h) = hwnd {
            self.main_hwnd = Some(h);
            oly_ui::win32_window::set_window_visible(h, false);
        }
    }

    pub(super) fn resolve_wallpaper_display(
        &self,
        window: &Window,
        cx: &App,
    ) -> Option<std::rc::Rc<dyn gpui_kit::PlatformDisplay>> {
        let displays = cx.displays();
        let pref_val = self.settings.value(oly_core::config::keys::WINDOW_WALLPAPER_DISPLAY);
        let pref = pref_val.as_str().unwrap_or("primary");
        if let Some(idx_str) = pref.strip_prefix("display:") {
            if let Ok(idx) = idx_str.parse::<usize>() {
                if let Some(d) = displays.get(idx) {
                    return Some(d.clone());
                }
            }
        }
        cx.primary_display()
            .or_else(|| window.display(cx))
            .or_else(|| displays.first().cloned())
    }

    pub(super) fn tick_wallpaper(&mut self, cx: &mut Context<Self>) {
        if !self.wp.active && self.children.wallpaper_control_bar.is_none() {
            return;
        }
        let cmds = self.children.wallpaper_bridge.drain_commands();
        for cmd in cmds {
            match cmd {
                crate::player::wallpaper::WallpaperCommand::OpenSettings => {
                    self.open_standalone_settings_window(0, cx);
                }
                crate::player::wallpaper::WallpaperCommand::SwitchToDesktopLyrics => {
                    if !self.close_desktop_child(cx) {
                        let sf = self
                            .main_hwnd
                            .and_then(|h| oly_ui::win32_window::window_rect_physical(h))
                            .and_then(|(x, y, w, h)| {
                                oly_ui::win32_window::monitor_scale_at_point(x + w / 2, y + h / 2)
                            })
                            .unwrap_or(1.0);
                        self.open_desktop_lyrics_window_cx(sf, cx);
                    }
                }
                crate::player::wallpaper::WallpaperCommand::ToggleShowCover => {
                    self.change_setting(
                        "display.showCover",
                        serde_json::json!(!self.display.show_cover),
                    );
                }
                crate::player::wallpaper::WallpaperCommand::ToggleMotionCover => {
                    self.change_setting(
                        "display.motionCover",
                        serde_json::json!(!self.display.motion_cover),
                    );
                }
                crate::player::wallpaper::WallpaperCommand::ToggleFusionCover => {
                    let next = if self.display.cover_layout == model::CoverLayout::Classic {
                        "fusion"
                    } else {
                        "classic"
                    };
                    self.change_setting("display.coverLayout", serde_json::json!(next));
                }
                crate::player::wallpaper::WallpaperCommand::SaveBarPos(bx, by) => {
                    if bx.is_finite() && by.is_finite() {
                        let patch = serde_json::json!({
                            "window": {
                                "wallpaperBarPos": { "x": bx.round(), "y": by.round() }
                            }
                        });
                        if let Some(live) = self.live.as_ref() {
                            let _ = live.config.patch(patch.clone());
                        }
                        if let Some(win_obj) = self
                            .settings
                            .config
                            .as_object_mut()
                            .and_then(|o| o.get_mut("window"))
                            .and_then(|w| w.as_object_mut())
                        {
                            win_obj.insert(
                                "wallpaperBarPos".into(),
                                serde_json::json!({ "x": bx.round(), "y": by.round() }),
                            );
                        }
                    }
                }
                crate::player::wallpaper::WallpaperCommand::ExitWallpaper => {
                    self.wp.pending_exit = true;
                }
            }
        }
        if self.wp.active {
            self.sync_desktop_bridge();
        }
    }

    pub(super) fn enter_wallpaper_mode(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.wp.active {
            return;
        }
        let Some(hwnd) = self
            .main_hwnd
            .or_else(|| oly_ui::win32_window::hwnd_from_window(window))
        else {
            return;
        };
        self.main_hwnd = Some(hwnd);

        if let Some(child) = self.children.settings_child.take() {
            let _ = child.update(cx, |_, w, _| w.remove_window());
        }
        self.settings.open = false;
        self.picker_open = false;
        self.tool.set_more_open(false);
        self.pending_mode = None;
        self.mode_transition = None;

        let Some(target) = self.resolve_wallpaper_display(window, cx) else {
            return;
        };
        let b = target.bounds();
        let sf = window.scale_factor().max(1.0);
        let lx = f32::from(b.origin.x);
        let ly = f32::from(b.origin.y);
        let lw = f32::from(b.size.width).max(1.0);
        let lh = f32::from(b.size.height).max(1.0);
        let phys_rect = (
            (lx * sf).round() as i32,
            (ly * sf).round() as i32,
            (lw * sf).round().max(1.0) as i32,
            (lh * sf).round().max(1.0) as i32,
        );

        self.wp.saved_win = crate::player::wallpaper::win32_workerw::capture_window_state(hwnd);
        self.wp.active = true;
        self.wp.target_phys = phys_rect;
        self.wp.attached_gen = self
            .children.wallpaper_bridge
            .taskbar_recreated_gen
            .load(std::sync::atomic::Ordering::SeqCst);
        self.wp.paused_since_ms = None;
        self.wp.last_occlusion_ms = -1000.0;
        self.wp.occluded = false;
        self.wp.sleeping = false;
        self.sync_profile_display();
        self.children.wallpaper_bridge.register_hwnd(hwnd);

        self.wp.taskbar_listener = Some(
            crate::player::wallpaper::win32_workerw::TaskbarCreatedListener::start(
                self.children.wallpaper_bridge.clone(),
            ),
        );
        self.sync_desktop_bridge();

        let (px_x, px_y, px_w, px_h) = phys_rect;
        self.wp.attach_seq = self.wp.attach_seq.wrapping_add(1);
        let attach_seq = self.wp.attach_seq;
        // Detach outer shadow before re-parenting into WorkerW so full-monitor sizing never rasterizes one.
        self.window_shadow.detach();
        // Hide briefly before re-parenting into WorkerW so the old window size never flashes.
        oly_ui::win32_window::set_window_visible(hwnd, false);
        let weak = cx.entity().downgrade();
        window.defer(cx, move |_, cx| {
            let still_active = weak
                .update(cx, |pv, _| pv.wp.active && pv.wp.attach_seq == attach_seq)
                .unwrap_or(false);
            if !still_active {
                return;
            }
            if crate::player::wallpaper::win32_workerw::attach_to_workerw(hwnd, px_x, px_y, px_w, px_h) {
                return;
            }
            // Explorer / WorkerW may not be ready during Windows cold boot; retry up to 10s.
            let _ = weak.update(cx, |_, cx| {
                cx.spawn(async move |weak, cx| {
                    for attempt in 1..=20u8 {
                        cx.background_executor()
                            .timer(std::time::Duration::from_millis(500))
                            .await;
                        let still_active = weak
                            .update(cx, |pv, _| pv.wp.active && pv.wp.attach_seq == attach_seq)
                            .unwrap_or(false);
                        if !still_active {
                            return;
                        }
                        if crate::player::wallpaper::win32_workerw::attach_to_workerw(
                            hwnd, px_x, px_y, px_w, px_h,
                        ) {
                            log::info!("[wallpaper] attached to WorkerW on retry #{attempt}");
                            let _ = weak.update(cx, |_, cx| cx.notify());
                            return;
                        }
                    }
                    log::warn!("[wallpaper] WorkerW attach failed after 20 retries; restoring main window");
                    let _ = weak.update(cx, |pv, cx| {
                        if pv.wp.active && pv.wp.attach_seq == attach_seq {
                            pv.exit_wallpaper_mode(cx, true);
                            cx.notify();
                        }
                    });
                })
                .detach();
            });
        });

        // Spawn minimalist draggable 7-button glass control bar (restoring saved pos or top-center).
        let vb = target.visible_bounds();
        let bar_w = crate::player::wallpaper::control_bar::CONTROL_BAR_W;
        let bar_h = crate::player::wallpaper::control_bar::CONTROL_BAR_H;
        let default_bx = f32::from(vb.origin.x) + (f32::from(vb.size.width) - bar_w) * 0.5;
        let default_by = f32::from(vb.origin.y) + 14.0;
        let saved_bar = self
            .settings
            .config
            .get("window")
            .and_then(|w| w.get("wallpaperBarPos"))
            .and_then(|p| Some((p.get("x")?.as_f64()? as f32, p.get("y")?.as_f64()? as f32)))
            .filter(|(x, y)| x.is_finite() && y.is_finite());
        let (bx, by, bar_display_id) = if let Some((sx, sy)) = saved_bar {
            let hit_disp = cx.displays().into_iter().find(|d| {
                let db = d.visible_bounds();
                let dl = f32::from(db.origin.x);
                let dt = f32::from(db.origin.y);
                let dr = dl + f32::from(db.size.width);
                let db_b = dt + f32::from(db.size.height);
                sx + bar_w > dl + 40.0 && sx < dr - 40.0 && sy + bar_h > dt + 16.0 && sy < db_b - 16.0
            });
            if let Some(d) = hit_disp {
                (sx, sy, Some(d.id()))
            } else {
                (default_bx, default_by, Some(target.id()))
            }
        } else {
            (default_bx, default_by, Some(target.id()))
        };
        let options = WindowOptions {
            inactive_frame_interval: None,
            window_bounds: Some(WindowBounds::Windowed(gpui_kit::bounds(
                point(px(bx), px(by)),
                size(px(bar_w), px(bar_h)),
            ))),
            titlebar: Some(TitlebarOptions {
                title: Some("OverLyrics Wallpaper Control".into()),
                appears_transparent: true,
                traffic_light_position: None,
            }),
            window_background: WindowBackgroundAppearance::Transparent,
            is_resizable: false,
            is_minimizable: false,
            focus: false,
            display_id: bar_display_id,
            ..Default::default()
        };
        let wp_bridge = self.children.wallpaper_bridge.clone();
        let dl_bridge = self.children.desktop_bridge.clone();
        if let Ok((bar, bar_view)) = gpui_kit::open_window(options, cx, move |_, cx| {
            cx.new(|_| {
                crate::player::wallpaper::control_bar::WallpaperControlBar::new(wp_bridge, dl_bridge)
            })
        }) {
            if let Some(root) = bar.downcast::<gpui_kit::base::Root>() {
                let _ = root.update(cx, |r, _, cx| {
                    r.style().background = Some(gpui_kit::transparent_black().into());
                    cx.notify();
                });
            }
            self.children.wallpaper_control_bar = Some(bar);
            self.children.wallpaper_control_bar_view = Some(bar_view.downgrade());
        }
    }

    pub(super) fn exit_wallpaper_mode(&mut self, cx: &mut App, restore_main: bool) {
        if !self.wp.active && self.children.wallpaper_control_bar.is_none() {
            return;
        }
        if let Some(view) = self
            .children.wallpaper_control_bar_view
            .take()
            .and_then(|v| v.upgrade())
        {
            view.update(cx, |bar, cx| bar.close_popovers(cx));
        }
        if let Some(bar) = self.children.wallpaper_control_bar.take() {
            let _ = bar.update(cx, |_, w, _| w.remove_window());
        }
        self.wp.taskbar_listener = None;
        self.wp.attach_seq = self.wp.attach_seq.wrapping_add(1);
        self.wp.active = false;
        self.wp.sleeping = false;
        self.wp.occluded = false;
        self.wp.paused_since_ms = None;
        self.sync_profile_display();
        let saved_win = self.wp.saved_win.take();
        let show = restore_main && self.children.desktop_child.is_none();
        if let Some(h) = self.main_hwnd {
            self.children.wallpaper_bridge.unregister_hwnd(h);
            self.prepare_main_window_dda_reset();
            crate::player::wallpaper::win32_workerw::detach_from_workerw_and_refresh(h, saved_win, show);
            if show {
                crate::player::tray::focus_main_hwnd(h);
            }
        } else {
            crate::player::wallpaper::win32_workerw::detach_from_workerw_and_refresh(0, None, false);
        }
    }

    pub(super) fn open_close_confirm_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(old) = self.children.close_dialog.take() {
            let _ = old.update(cx, |_, w, _| w.remove_window());
        }
        self.cursor = None;
        self.cursor_idle_ms = self.now_ms();
        let dda = self.display.desktop_refraction;
        let origin = crate::player::close_dialog::dialog_origin_for(window, cx, dda);
        let bounds = crate::player::close_dialog::dialog_bounds(origin, dda);
        let options = WindowOptions {
            inactive_frame_interval: None,
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            titlebar: Some(TitlebarOptions {
                title: Some("关闭窗口".into()),
                appears_transparent: true,
                traffic_light_position: None,
            }),
            window_background: if dda {
                WindowBackgroundAppearance::Transparent
            } else {
                WindowBackgroundAppearance::Blurred
            },
            is_resizable: false,
            is_minimizable: false,
            focus: true,
            display_id: window.display(cx).map(|d| d.id()),
            ..Default::default()
        };
        let bridge = self.children.close_dialog_bridge.clone();
        let theme_mode = self.display.theme_mode;
        let accent_hex = self.display.accent_hex;
        if let Ok((child, _)) = gpui_kit::open_window(options, cx, move |_, cx| {
            cx.new(|cx| {
                crate::player::close_dialog::CloseConfirmDialog::new(
                    bridge,
                    theme_mode,
                    accent_hex,
                    dda,
                    cx,
                )
            })
        }) {
            if let Some(root) = child.downcast::<gpui_kit::base::Root>() {
                let _ = root.update(cx, |r, w, cx| {
                    r.style().background = Some(gpui_kit::transparent_black().into());
                    if let Some(h) = oly_ui::win32_window::hwnd_from_window(w) {
                        if dda {
                            oly_ui::win32_window::configure_desktop_overlay(h);
                        } else {
                            oly_ui::win32_window::configure_blurred_popover(h);
                        }
                    }
                    cx.notify();
                });
            }
            self.children.close_dialog = Some(child);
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

    pub fn clear_desktop_child_state(&mut self) {
        self.children.desktop_child = None;
        self.children.desktop_child_view = None;
    }

    pub(super) fn handle_tray_pending(&mut self, scale_factor: f32, cx: &mut Context<Self>) {
        for ev in self.children.tray_bridge.drain_events() {
            match ev {
                crate::player::tray::TrayEvent::ShowMain => {
                    if self.wp.active {
                        self.exit_wallpaper_mode(cx, true);
                    } else if let Some(h) = self.main_hwnd {
                        self.prepare_main_window_dda_reset();
                        crate::player::tray::focus_main_hwnd(h);
                        cx.notify();
                    }
                }
                crate::player::tray::TrayEvent::ActivateInstance => {
                    if self.wp.active {
                        self.exit_wallpaper_mode(cx, true);
                    } else {
                        let _ = self.close_desktop_child(cx);
                        if let Some(h) = self.main_hwnd {
                            crate::player::tray::ensure_hwnd_on_cursor_monitor_if_hidden_or_offscreen(h);
                            self.prepare_main_window_dda_reset();
                            crate::player::tray::focus_main_hwnd(h);
                            cx.notify();
                        }
                    }
                }
                crate::player::tray::TrayEvent::ContextMenu(sx, sy) => {
                    self.open_tray_menu(sx, sy, scale_factor, cx);
                }
                crate::player::tray::TrayEvent::BalloonClicked => {
                    self.open_settings_at_page(6, cx);
                }
            }
        }
        for act in self.children.tray_bridge.drain_actions() {
            match act {
                crate::player::tray::TrayAction::ShowMain => {
                    if self.wp.active {
                        self.exit_wallpaper_mode(cx, true);
                    } else if let Some(h) = self.main_hwnd {
                        self.prepare_main_window_dda_reset();
                        crate::player::tray::focus_main_hwnd(h);
                        cx.notify();
                    }
                }
                crate::player::tray::TrayAction::ToggleDesktopLyrics => {
                    if self.close_desktop_child(cx) {
                        cx.notify();
                    } else {
                        self.open_desktop_lyrics_window_cx(scale_factor, cx);
                        cx.notify();
                    }
                }
                crate::player::tray::TrayAction::ToggleDesktopLock => {
                    let mut cfg = self.children.desktop_bridge.read_cfg();
                    cfg.locked = !cfg.locked;
                    self.children.desktop_bridge.set_cfg(cfg.clone());
                    let patch = cfg.to_patch();
                    if let Some(live) = self.live.as_ref() {
                        let _ = live.config.patch(patch.clone());
                    }
                    if let Some(obj) = self.settings.config.as_object_mut() {
                        if let Some(dl) = patch.get("desktopLyrics") {
                            obj.insert("desktopLyrics".into(), dl.clone());
                        }
                    }
                    self.children.tray_bridge.update_snapshot(crate::player::tray::TrayMenuSnapshot {
                        theme_mode: self.display.theme_mode,
                        corner_radius: self.display.corner_radius,
                        accent_hex: self.display.accent_hex,
                        desktop_refraction: self.display.desktop_refraction,
                        desktop_open: self.children.desktop_child.is_some(),
                        desktop_locked: cfg.locked,
                        wallpaper_open: self.wp.active,
                    });
                }
                crate::player::tray::TrayAction::ToggleWallpaper => {
                    if self.wp.active {
                        self.wp.pending_exit = true;
                    } else {
                        self.wp.pending_enter = true;
                        if let Some(h) = self.main_hwnd {
                            crate::player::tray::focus_main_hwnd(h);
                        }
                    }
                }
                crate::player::tray::TrayAction::OpenSettings => {
                    self.open_settings_at_page(0, cx);
                }
                crate::player::tray::TrayAction::Quit => {
                    self.quit_app(cx);
                    return;
                }
            }
        }
    }

    fn open_settings_at_page(&mut self, page: usize, cx: &mut Context<Self>) {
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

    fn open_standalone_settings_window(&mut self, page: usize, cx: &mut Context<Self>) {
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

    fn open_tray_menu(&mut self, screen_x: i32, screen_y: i32, scale_factor: f32, cx: &mut Context<Self>) {
        if let Some(old) = self.children.tray_menu.take() {
            let _ = old.update(cx, |_, w, _| w.remove_window());
        }
        let dcfg = self.children.desktop_bridge.read_cfg();
        let desktop_open = self.children.desktop_child.is_some();
        self.children.tray_bridge.update_snapshot(crate::player::tray::TrayMenuSnapshot {
            theme_mode: self.display.theme_mode,
            corner_radius: self.display.corner_radius,
            accent_hex: self.display.accent_hex,
            desktop_refraction: self.display.desktop_refraction,
            desktop_open,
            desktop_locked: dcfg.locked,
            wallpaper_open: self.wp.active,
        });
        let (pw, ph) = crate::player::tray::TrayMenuPopover::window_size(desktop_open);
        let tray_sf = oly_ui::win32_window::monitor_scale_at_point(screen_x, screen_y)
            .unwrap_or(scale_factor);
        let lx = screen_x as f32 / tray_sf.max(0.5);
        let ly = screen_y as f32 / tray_sf.max(0.5);
        let mut chosen_display = None;
        let mut work = (0.0_f32, 0.0_f32, 1920.0_f32, 1040.0_f32);
        for d in cx.displays() {
            let vb = d.visible_bounds();
            let b = d.bounds();
            let (bx, by, bw, bh) = (
                f32::from(b.origin.x),
                f32::from(b.origin.y),
                f32::from(b.size.width),
                f32::from(b.size.height),
            );
            let (vx, vy, vw, vh) = (
                f32::from(vb.origin.x),
                f32::from(vb.origin.y),
                f32::from(vb.size.width),
                f32::from(vb.size.height),
            );
            if chosen_display.is_none() {
                chosen_display = Some(d.id());
                work = (vx, vy, vw, vh);
            }
            if lx >= bx && lx <= bx + bw && ly >= by && ly <= by + bh {
                chosen_display = Some(d.id());
                work = (vx, vy, vw, vh);
                break;
            }
        }
        let (dx, dy, dw, dh) = work;
        let px_pos = (lx - pw * 0.5).clamp(dx + 6.0, (dx + dw - pw - 6.0).max(dx + 6.0));
        let py_pos = if ly - ph - 6.0 >= dy + 6.0 {
            ly - ph - 6.0
        } else {
            (ly + 6.0).clamp(dy + 6.0, (dy + dh - ph - 6.0).max(dy + 6.0))
        };
        let options = WindowOptions {
            inactive_frame_interval: None,
            window_bounds: Some(WindowBounds::Windowed(gpui_kit::bounds(
                point(px(px_pos), px(py_pos)),
                size(px(pw), px(ph)),
            ))),
            titlebar: Some(TitlebarOptions {
                title: Some("OverLyrics Tray Menu".into()),
                appears_transparent: true,
                traffic_light_position: None,
            }),
            window_background: WindowBackgroundAppearance::Transparent,
            is_resizable: false,
            is_minimizable: false,
            focus: true,
            display_id: chosen_display,
            ..Default::default()
        };
        let bridge = self.children.tray_bridge.clone();
        if let Ok((child, _)) =
            gpui_kit::open_window(options, cx, move |_, cx| cx.new(|cx| crate::player::tray::TrayMenuPopover::new(bridge, cx)))
        {
            if let Some(root) = child.downcast::<gpui_kit::base::Root>() {
                let _ = root.update(cx, |r, w, cx| {
                    r.style().background = Some(gpui_kit::transparent_black().into());
                    if let Some(h) = oly_ui::win32_window::hwnd_from_window(w) {
                        oly_ui::win32_window::configure_desktop_overlay(h);
                    }
                    cx.notify();
                });
            }
            self.children.tray_menu = Some(child);
        }
    }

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

    fn flush_pending_desktop_cfg_save(&mut self) {
        if let Some((cfg, _)) = self.pending_desktop_cfg_save.take() {
            if let Some(live) = self.live.as_ref() {
                let _ = live.config.patch(cfg.to_patch());
            }
        }
    }

    /// Drains desktop/wallpaper control commands and publishes the latest snapshot
    /// without touching `self.last_ms` (so the main window's frame `dt` stays intact).
    pub fn sync_desktop_bridge(&mut self) {
        let now_ms = self.now_ms();

        let mut candidates_dirty = false;
        for cmd in self.children.desktop_bridge.drain_commands() {
            match cmd {
                crate::player::desktop_lyrics::DesktopCommand::Prev => {
                    self.live_action(oly_platform_win::smtc::control::Action::Prev);
                    candidates_dirty = true;
                }
                crate::player::desktop_lyrics::DesktopCommand::PlayPause => {
                    self.live_toggle();
                }
                crate::player::desktop_lyrics::DesktopCommand::Next => {
                    self.live_action(oly_platform_win::smtc::control::Action::Next);
                    candidates_dirty = true;
                }
                crate::player::desktop_lyrics::DesktopCommand::SeekMs(ms) => {
                    self.live_seek(ms);
                }
                crate::player::desktop_lyrics::DesktopCommand::SyncNudge(delta) => {
                    self.nudge_sync(delta);
                }
                crate::player::desktop_lyrics::DesktopCommand::OpenVolume => {
                    self.open_live_volume(now_ms);
                }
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
                        self.manual_search_candidates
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
                    self.manual_search_candidates.clear();
                    self.manual_search_submitted = false;
                    candidates_dirty = true;
                }
                crate::player::desktop_lyrics::DesktopCommand::Close => {
                    self.flush_pending_desktop_cfg_save();
                    self.clear_desktop_child_state();
                }
                crate::player::desktop_lyrics::DesktopCommand::SaveConfig(cfg) => {
                    // Apply immediately in memory, debounce disk persist so
                    // color/font drags do not trigger 100+ atomic writes/sec.
                    let patch = cfg.to_patch();
                    if let Some(obj) = self.settings.config.as_object_mut() {
                        if let Some(dl) = patch.get("desktopLyrics") {
                            obj.insert("desktopLyrics".into(), dl.clone());
                        }
                    }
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
        if self
            .pending_desktop_cfg_save
            .as_ref()
            .is_some_and(|(_, deadline)| now_ms >= *deadline)
        {
            self.flush_pending_desktop_cfg_save();
        }

        let pos = self.lyric_time();
        // Zero-allocation single pass over main lyric rows.
        let mut active_pair: Option<(usize, &Row)> = None;
        let mut first_main: Option<(usize, &Row)> = None;
        let mut last_main: Option<(usize, &Row)> = None;
        let mut prev_before_next: Option<(usize, &Row)> = None;
        let mut next_after_pos: Option<(usize, &Row)> = None;
        for (idx, r) in self.rows.iter().enumerate() {
            if r.is_bg || r.text.trim().is_empty() {
                continue;
            }
            if first_main.is_none() {
                first_main = Some((idx, r));
            }
            if pos >= r.start_ms && pos <= r.end_ms + 350.0 {
                active_pair = Some((idx, r));
            }
            if next_after_pos.is_none() {
                if r.start_ms > pos {
                    prev_before_next = last_main;
                    next_after_pos = Some((idx, r));
                }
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
        let lyrics_summary = self.lyrics_menu_summary();
        let manual_search_prefill = self.manual_search_prefill_query();
        let volume_enabled = self.volume.status().is_editable();
        let volume_pct = if volume_enabled {
            self.volume.value()
        } else {
            self.vol_sync.cached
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
            self.children.desktop_manual_search_cache = if self.manual_search_candidates.is_empty() {
                Arc::new(Vec::new())
            } else {
                Arc::new(self.manual_search_entries())
            };
            self.children.desktop_candidates_next_ms = now_ms + 350.0;
        }
        let candidates = Arc::clone(&self.children.desktop_candidates_cache);
        let manual_search_entries = Arc::clone(&self.children.desktop_manual_search_cache);
        let picker_locked_rows = self.picker_locked_rows.filter(|_| self.picker_refresh_active);
        let refresh_searching = self.picker_refresh_active
            || self.live.as_ref().is_some_and(|l| l.status == "正在搜索歌词…");
        self.children.desktop_bridge
            .update_snapshot(crate::player::desktop_lyrics::DesktopSnapshot {
                playing: self.playing,
                track_key,
                track_title,
                track_artist,
                lyrics_summary,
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
                picker_locked_rows,
                refresh_searching,
                manual_search_prefill,
                manual_search_entries,
                manual_search_searching: self.manual_search_searching,
                manual_search_submitted: self.manual_search_submitted,
            });
    }
}
