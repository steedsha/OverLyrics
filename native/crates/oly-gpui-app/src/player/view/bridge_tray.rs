//! System tray actions, tray menu popover, minimize-to-tray, and close confirmation dialog.
use super::*;

impl PlayerView {
    pub(super) fn minimize_to_tray(&mut self, window: &mut Window, cx: &mut Context<Self>) {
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
        window.trim_gpu_memory(true, false);
        if let Some(live) = self.live.as_ref() {
            live.trim_idle_caches();
        }
        let hwnd = self
            .main_hwnd
            .or_else(|| oly_ui::win32_window::hwnd_from_window(window));
        if let Some(h) = hwnd {
            self.main_hwnd = Some(h);
            oly_ui::win32_window::set_window_visible(h, false);
        }
        self.memory_lifecycle.mark_hidden_immediate(self.now_ms());
        self.step_memory_lifecycle(window, cx);
    }

    fn show_main_from_tray(&mut self, cx: &mut Context<Self>) {
        if self.wp.active {
            self.exit_wallpaper_mode(cx, true);
        } else if let Some(h) = self.main_hwnd {
            self.prepare_main_window_dda_reset();
            crate::player::tray::focus_main_hwnd(h);
            cx.notify();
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
        if let Ok(child) = cx.open_window_sync(options, move |_, cx| {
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
            let _ = child.update(cx, |_, w, cx| {
                if let Some(h) = oly_ui::win32_window::hwnd_from_window(w) {
                    if dda {
                        oly_ui::win32_window::configure_desktop_overlay(h);
                    } else {
                        oly_ui::win32_window::configure_blurred_popover(h);
                    }
                }
                cx.notify();
            });
            self.children.close_dialog = Some(child.into());
        }
    }

    pub(super) fn handle_tray_pending(&mut self, scale_factor: f32, cx: &mut Context<Self>) {
        for ev in self.children.tray_bridge.drain_events() {
            match ev {
                crate::player::tray::TrayEvent::ShowMain => self.show_main_from_tray(cx),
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
                    let about_page = settings::APPLICATION_PAGES
                        .iter()
                        .position(|&p| p == "关于")
                        .unwrap_or(settings::APPLICATION_PAGES.len().saturating_sub(1));
                    self.open_settings_at_page(about_page, cx);
                }
            }
        }
        for act in self.children.tray_bridge.drain_actions() {
            match act {
                crate::player::tray::TrayAction::ShowMain => self.show_main_from_tray(cx),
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
                    self.save_desktop_lyrics_cfg(&cfg);
                    self.children.tray_bridge.update_snapshot(crate::player::tray::TrayMenuSnapshot {
                        theme_mode: self.display.theme_mode,
                        corner_radius: self.display.corner_radius,
                        accent_hex: self.display.accent_hex,
                        desktop_refraction: self.display.desktop_refraction,
                        desktop_open: self.children.desktop_child.is_some(),
                        desktop_locked: cfg.locked,
                        wallpaper_open: self.wp.active,
                        wallpaper_bar_hidden: self.wp.bar_hidden,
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
                crate::player::tray::TrayAction::ShowWallpaperBar => {
                    if self.wp.active && self.wp.bar_hidden {
                        self.spawn_wallpaper_control_bar(None, cx);
                        cx.notify();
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
            wallpaper_bar_hidden: self.wp.bar_hidden,
        });
        let dda = self.display.desktop_refraction;
        let show_bar_row = self.wp.active && self.wp.bar_hidden;
        let (pw, ph) = crate::player::tray::TrayMenuPopover::window_size_for(
            desktop_open,
            show_bar_row,
            dda,
        );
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
            window_bounds: Some(WindowBounds::Windowed(gpui::bounds(
                point(px(px_pos), px(py_pos)),
                size(px(pw), px(ph)),
            ))),
            titlebar: Some(TitlebarOptions {
                title: Some("OverLyrics Tray Menu".into()),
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
            display_id: chosen_display,
            ..Default::default()
        };
        let bridge = self.children.tray_bridge.clone();
        if let Ok(child) = cx.open_window_sync(options, move |_, cx| {
            cx.new(|cx| crate::player::tray::TrayMenuPopover::new(bridge, cx))
        }) {
            let _ = child.update(cx, |_, w, cx| {
                if let Some(h) = oly_ui::win32_window::hwnd_from_window(w) {
                    if dda {
                        oly_ui::win32_window::configure_desktop_overlay(h);
                    } else {
                        oly_ui::win32_window::configure_blurred_popover(h);
                    }
                }
                cx.notify();
            });
            self.children.tray_menu = Some(child.into());
        }
    }
}
