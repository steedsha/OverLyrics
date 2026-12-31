//! Wallpaper WorkerW mode entry, exit, display resolution, and control bar bridge.
use super::*;

impl PlayerView {
    pub(super) fn resolve_wallpaper_display(
        &self,
        window: &Window,
        cx: &App,
    ) -> Option<std::rc::Rc<dyn gpui::PlatformDisplay>> {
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
                    self.change_setting("display.showCover", serde_json::json!(!self.display.show_cover));
                }
                crate::player::wallpaper::WallpaperCommand::ToggleMotionCover => {
                    self.change_setting("display.motionCover", serde_json::json!(!self.display.motion_cover));
                }
                crate::player::wallpaper::WallpaperCommand::ToggleFusionCover => {
                    let next = if self.display.cover_layout == model::CoverLayout::Classic {
                        "fusion"
                    } else {
                        "classic"
                    };
                    self.change_setting("display.coverLayout", serde_json::json!(next));
                }
                crate::player::wallpaper::WallpaperCommand::SetCoverMode { show_cover, fusion } => {
                    if show_cover {
                        let layout = if fusion { "fusion" } else { "classic" };
                        self.change_setting("display.coverLayout", serde_json::json!(layout));
                    }
                    if self.display.show_cover != show_cover {
                        self.change_setting("display.showCover", serde_json::json!(show_cover));
                    }
                }
                crate::player::wallpaper::WallpaperCommand::SaveBarPos(bx, by) => {
                    if bx.is_finite() && by.is_finite() {
                        let pos = serde_json::json!({ "x": bx.round(), "y": by.round() });
                        let patch = serde_json::json!({ "window": { "wallpaperBarPos": pos.clone() } });
                        if let Some(live) = self.live.as_ref() {
                            let _ = live.config.patch(patch);
                        }
                        if let Some(win_obj) = self
                            .settings
                            .config
                            .as_object_mut()
                            .and_then(|o| o.get_mut("window"))
                            .and_then(|w| w.as_object_mut())
                        {
                            win_obj.insert("wallpaperBarPos".into(), pos);
                        }
                    }
                }
                crate::player::wallpaper::WallpaperCommand::HideControlBar => {
                    self.hide_wallpaper_control_bar(cx);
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
        self.wp.bar_hidden = false;
        self.wp.target_phys = phys_rect;
        self.wp.attached_gen = self
            .children
            .wallpaper_bridge
            .taskbar_recreated_gen
            .load(std::sync::atomic::Ordering::SeqCst);
        self.wp.paused_since_ms = None;
        self.wp.last_occlusion_ms = -1000.0;
        self.wp.occluded = false;
        self.wp.pause_idle = false;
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

        // Spawn minimalist draggable glass control bar (restoring saved pos or top-center).
        self.spawn_wallpaper_control_bar(Some(target), cx);
    }

    pub(super) fn spawn_wallpaper_control_bar(
        &mut self,
        preferred_display: Option<std::rc::Rc<dyn gpui::PlatformDisplay>>,
        cx: &mut Context<Self>,
    ) {
        if let Some(view) = self
            .children
            .wallpaper_control_bar_view
            .take()
            .and_then(|v| v.upgrade())
        {
            view.update(cx, |bar, cx| bar.close_popovers(cx));
        }
        if let Some(bar) = self.children.wallpaper_control_bar.take() {
            let _ = bar.update(cx, |_, w, _| w.remove_window());
        }
        let target = preferred_display.or_else(|| {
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
            cx.primary_display().or_else(|| displays.first().cloned())
        });
        let Some(target) = target else {
            return;
        };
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
            window_bounds: Some(WindowBounds::Windowed(gpui::bounds(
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
        if let Ok(bar) = cx.open_window_sync(options, move |_, cx| {
            cx.new(|_| {
                crate::player::wallpaper::control_bar::WallpaperControlBar::new(wp_bridge, dl_bridge)
            })
        }) {
            if let Ok(bar_view) = bar.entity(cx) {
                self.children.wallpaper_control_bar_view = Some(bar_view.downgrade());
            }
            self.children.wallpaper_control_bar = Some(bar.into());
            self.wp.bar_hidden = false;
        }
    }

    pub(super) fn hide_wallpaper_control_bar(&mut self, cx: &mut Context<Self>) {
        if !self.wp.active {
            return;
        }
        if let Some(view) = self
            .children
            .wallpaper_control_bar_view
            .take()
            .and_then(|v| v.upgrade())
        {
            view.update(cx, |bar, cx| bar.close_popovers(cx));
        }
        if let Some(bar) = self.children.wallpaper_control_bar.take() {
            let _ = bar.update(cx, |_, w, _| w.remove_window());
        }
        self.wp.bar_hidden = true;
        self.show_toast("悬浮条已隐藏，可通过托盘恢复");
        cx.notify();
    }

    pub(super) fn exit_wallpaper_mode(&mut self, cx: &mut App, restore_main: bool) {
        if !self.wp.active && self.children.wallpaper_control_bar.is_none() {
            return;
        }
        if let Some(view) = self
            .children
            .wallpaper_control_bar_view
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
        self.wp.bar_hidden = false;
        self.wp.sleeping = false;
        self.wp.pause_idle = false;
        self.wp.occluded = false;
        self.wp.paused_since_ms = None;
        self.sync_profile_display();
        let saved_win = self.wp.saved_win.take();
        let show = restore_main;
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
}
