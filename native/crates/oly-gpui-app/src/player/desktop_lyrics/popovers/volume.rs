use super::*;

pub(crate) const VOLUME_POPOVER_W: f32 = 240.0 + POPOVER_ELASTIC_PAD * 2.0;
pub(crate) const VOLUME_POPOVER_H: f32 = 96.0 + POPOVER_ELASTIC_PAD * 2.0;

/// Independent Liquid Glass Volume popover window — reuses `paint_volume_panel_contents`
/// with elastic panel dragging inside outer padding (matching More popover & Close dialog).
pub(crate) struct DesktopVolumePopover {
    bridge: Arc<SharedDesktopBridge>,
    focus: gpui_kit::FocusHandle,
    motion: PanelMotion,
    track_fb: Feedback,
    cursor: Option<(f32, f32)>,
    dragging: bool,
    drag_pct: Option<f64>,
    panel_dragging: bool,
    press_gesture: PressGesture,
    was_active: bool,
    configured: bool,
    started: Instant,
    last_ms: f64,
    card: Box4,
    track: Box4,
    dda_window: bool,
    clear_transparent: bool,
    dda_glass: crate::player::ui_v2::SidecarDdaGlass,
}

impl DesktopVolumePopover {
    pub(crate) fn new(bridge: Arc<SharedDesktopBridge>, cx: &mut Context<Self>) -> Self {
        let snap = bridge.read_snapshot();
        let dda_window = snap.display.desktop_refraction;
        let clear_transparent = !dda_window && snap.display.theme_mode == ThemeMode::LiquidGlass;
        Self {
            bridge,
            focus: cx.focus_handle(),
            motion: PanelMotion::default(),
            track_fb: Feedback::default(),
            cursor: None,
            dragging: false,
            drag_pct: None,
            panel_dragging: false,
            press_gesture: PressGesture::default(),
            was_active: false,
            configured: false,
            started: Instant::now(),
            last_ms: 0.0,
            card: Box4::new(POPOVER_ELASTIC_PAD, POPOVER_ELASTIC_PAD, 240.0, 96.0),
            track: Box4::new(POPOVER_ELASTIC_PAD + 14.0, POPOVER_ELASTIC_PAD + 50.0, 212.0, 24.0),
            dda_window,
            clear_transparent,
            dda_glass: crate::player::ui_v2::SidecarDdaGlass::default(),
        }
    }

    fn apply_x(&mut self, x: f32) {
        let f = ((x - self.track.x) / self.track.w.max(1.0)).clamp(0.0, 1.0) as f64;
        let pct = f * 100.0;
        self.drag_pct = Some(pct);
        self.bridge.push(DesktopCommand::SetVolumePct(pct));
    }
}

impl Render for DesktopVolumePopover {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let just_configured = !self.configured;
        if let Some(hwnd) = win32_window::hwnd_from_window(window) {
            if !self.configured {
                self.configured = true;
                window.focus(&self.focus, cx);
                let transparent = self.dda_window || self.clear_transparent;
                window.defer(cx, move |_, _| {
                    if transparent {
                        win32_window::configure_desktop_overlay(hwnd);
                    } else {
                        win32_window::configure_blurred_popover(hwnd);
                    }
                });
            }
        }
        if window.is_window_active() {
            self.was_active = true;
        } else if self.was_active && !self.dragging && !self.panel_dragging {
            self.bridge.mark_volume_closed();
            window.remove_window();
            return div().into_any_element();
        }
        if !win32_window::is_left_mouse_down() {
            if self.dragging || self.panel_dragging {
                self.dragging = false;
                self.drag_pct = None;
                self.panel_dragging = false;
                self.press_gesture.cancel();
            }
        } else if self.dragging || self.panel_dragging {
            if let Some((cx_p, cy_p)) = win32_window::cursor_screen_pos() {
                let sf = window.scale_factor().max(0.5);
                let wb = window.bounds();
                let lx = (cx_p as f32 / sf) - f32::from(wb.origin.x);
                let ly = (cy_p as f32 / sf) - f32::from(wb.origin.y);
                self.cursor = Some((lx, ly));
                if self.dragging {
                    self.apply_x(lx);
                } else {
                    self.press_gesture.update(lx, ly);
                }
            }
        }

        let now = self.started.elapsed().as_secs_f64() * 1000.0;
        let dt = (now - self.last_ms).clamp(1.0, 80.0);
        self.last_ms = now;
        self.motion.step(true, dt);
        let snap = self.bridge.read_snapshot();
        let vp = window.viewport_size();
        let w = f32::from(vp.width).max(1.0);
        let h = f32::from(vp.height).max(1.0);
        let (pad_x, pad_top, pad_bot) = if self.dda_window {
            (
                crate::player::ui_v2::OVERLAY_PAD_X,
                crate::player::ui_v2::OVERLAY_PAD_TOP,
                crate::player::ui_v2::OVERLAY_PAD_BOT,
            )
        } else {
            (POPOVER_ELASTIC_PAD, POPOVER_ELASTIC_PAD, POPOVER_ELASTIC_PAD)
        };
        let card_w = (w - pad_x * 2.0).max(120.0);
        let card_h = (h - pad_top - pad_bot).max(60.0);
        let card = Box4::new(pad_x, pad_top, card_w, card_h);
        let track = Box4::new(card.x + 14.0, card.y + 50.0, (card.w - 28.0).max(60.0), 24.0);
        self.card = card;
        self.track = track;
        let hovered = self.cursor.is_some_and(|(mx, my)| track.contains(mx, my));
        let fb_pending = self.track_fb.step(hovered, self.dragging, dt);
        let track_fb = self.track_fb;
        let surf_a = self.motion.surface_alpha();
        let cont_a = self.motion.content_alpha();
        let theme_mode = snap.display.theme_mode;
        let light_panel = theme_mode == ThemeMode::Light;
        let panel_radius = snap.display.corner_radius.clamp(12.0, 22.0);
        let dda_enabled = self.dda_window && snap.display.desktop_refraction;
        let dda_frame = self.dda_glass.prepare_popover(
            window,
            dda_enabled,
            card,
            16.0,
            snap.display.panel_glass_preset,
            theme_mode.to_ui(),
            surf_a,
        );
        let animating = just_configured
            || self.motion.pending()
            || fb_pending
            || self.dragging
            || self.panel_dragging;
        crate::player::ui_v2::SidecarDdaGlass::schedule_popover_refresh(
            window,
            cx,
            animating,
            dda_enabled,
            dda_frame.as_ref(),
            Some(std::time::Duration::from_millis(120)),
            |v| &mut v.dda_glass,
            &mut self.dda_glass,
        );
        let clear_transparent = self.clear_transparent;
        let panel_rect = GlassRect {
            left: card.x as f64,
            top: card.y as f64,
            width: card.w as f64,
            height: card.h as f64,
        };
        let display_pct = self.drag_pct.unwrap_or(snap.volume_pct);
        let display_status = if snap.volume_enabled {
            format!("{}%", display_pct.round() as i32)
        } else {
            snap.volume_status.clone()
        };

        div()
            .size_full()
            .track_focus(&self.focus)
            .bg(gpui_kit::transparent_black())
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key.as_str() == "escape" {
                    this.bridge.mark_volume_closed();
                    window.remove_window();
                    cx.stop_propagation();
                }
            }))
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _, cx| {
                let snap = this.bridge.read_snapshot();
                if !snap.volume_enabled {
                    return;
                }
                let dy = match ev.delta {
                    ScrollDelta::Lines(p) => p.y,
                    ScrollDelta::Pixels(p) => f32::from(p.y) / 24.0,
                };
                if dy.abs() < 0.01 {
                    return;
                }
                let step = if win32_window::is_shift_down() { 1.0 } else { 5.0 };
                let dir = if dy > 0.0 { 1.0 } else { -1.0 };
                let base = this.drag_pct.unwrap_or(snap.volume_pct);
                let next = (base + dir * step).clamp(0.0, 100.0);
                this.bridge.push(DesktopCommand::SetVolumePct(next));
                cx.notify();
            }))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
                this.cursor = Some((x, y));
                if this.dragging {
                    this.apply_x(x);
                } else if this.panel_dragging {
                    this.press_gesture.update(x, y);
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
                    if this.track.contains(x, y) && this.bridge.read_snapshot().volume_enabled {
                        this.dragging = true;
                        this.apply_x(x);
                    } else if this.card.contains(x, y) {
                        this.panel_dragging = true;
                        this.press_gesture.begin(x, y);
                    }
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.dragging = false;
                    this.drag_pct = None;
                    this.panel_dragging = false;
                    this.press_gesture.cancel();
                    cx.notify();
                }),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, _, window, _| {
                        let _ = light_panel;
                        chrome::with_theme_mode(theme_mode.to_ui(), || {
                            if let Some(frame) = dda_frame {
                                crate::player::ui_v2::paint_sidecar_dda_glass(window, frame);
                            } else {
                                crate::player::ui_v2::paint_popover_fallback(
                                    window,
                                    card,
                                    8.0,
                                    panel_radius,
                                    theme_mode.to_ui(),
                                    surf_a,
                                    clear_transparent,
                                );
                            }
                            paint_volume_panel_contents(
                                window,
                                panel_rect,
                                display_pct,
                                snap.volume_enabled,
                                display_status.as_str(),
                                snap.volume_label.as_str(),
                                snap.display.accent_hex,
                                track_fb,
                                cont_a,
                            );
                        });
                    },
                )
                .size_full(),
            )
            .into_any_element()
    }
}

