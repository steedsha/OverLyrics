use super::*;

pub(crate) const VOLUME_POPOVER_W: f32 = 264.0 + POPOVER_ELASTIC_PAD * 2.0;
pub(crate) const VOLUME_POPOVER_H: f32 = 72.0 + POPOVER_ELASTIC_PAD * 2.0;

/// Independent Liquid Glass Volume popover window — reuses `paint_volume_pill_panel_contents`
/// with Apple Control Center thick liquid-pill geometry (shared by Desktop Lyrics & Wallpaper Bar).
pub(crate) struct DesktopVolumePopover {
    bridge: Arc<SharedDesktopBridge>,
    host: crate::player::ui_v2::SidecarPopoverHost,
    track_fb: Feedback,
    cursor: Option<(f32, f32)>,
    dragging: bool,
    drag_pct: Option<f64>,
    panel_dragging: bool,
    press_gesture: PressGesture,
    card: Box4,
    track: Box4,
}

impl DesktopVolumePopover {
    pub(crate) fn new(bridge: Arc<SharedDesktopBridge>, cx: &mut Context<Self>) -> Self {
        let snap = bridge.read_snapshot();
        let host = crate::player::ui_v2::SidecarPopoverHost::new(
            snap.display.desktop_refraction,
            cx.focus_handle(),
        );
        Self {
            bridge,
            host,
            track_fb: Feedback::default(),
            cursor: None,
            dragging: false,
            drag_pct: None,
            panel_dragging: false,
            press_gesture: PressGesture::default(),
            card: Box4::new(POPOVER_ELASTIC_PAD, POPOVER_ELASTIC_PAD, 264.0, 72.0),
            track: Box4::new(POPOVER_ELASTIC_PAD + 10.0, POPOVER_ELASTIC_PAD + 8.0, 244.0, 34.0),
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
        let (just_configured, should_close) =
            self.host.step_window(window, cx, self.dragging || self.panel_dragging);
        if should_close {
            self.bridge.mark_volume_closed();
            self.host.hide_window(window);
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
            if let Some((lx, ly)) = win32_window::cursor_in_window_logical(window) {
                self.cursor = Some((lx, ly));
                if self.dragging {
                    self.apply_x(lx);
                } else {
                    self.press_gesture.update(lx, ly);
                }
            }
        }

        let (_, dt) = self.host.step_motion(80.0);
        let snap = self.bridge.read_snapshot();
        let vp = window.viewport_size();
        let w = f32::from(vp.width).max(1.0);
        let h = f32::from(vp.height).max(1.0);
        let (pad_x, pad_top, pad_bot) = if self.host.dda_window {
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
        let track = Box4::new(card.x + 10.0, card.y + 8.0, (card.w - 20.0).max(60.0), 34.0);
        self.card = card;
        self.track = track;
        let hovered = self.cursor.is_some_and(|(mx, my)| track.contains(mx, my));
        let fb_pending = self.track_fb.step(hovered, self.dragging, dt);
        let track_fb = self.track_fb;
        let surf_a = self.host.motion.surface_alpha();
        let cont_a = self.host.motion.content_alpha();
        let theme_mode = snap.display.theme_mode.overlay_mode();
        let light_panel = theme_mode == ThemeMode::Light;
        let dda_enabled = self.host.dda_window && snap.display.desktop_refraction;
        let animating = just_configured
            || self.host.motion.pending()
            || fb_pending
            || self.dragging
            || self.panel_dragging;
        let pop_r = crate::player::ui_v2::popover_radius_for_height(
            card.h,
            crate::player::ui_v2::POPOVER_RADIUS,
        );
        let dda_frame = self.host.prepare_and_schedule(
            window,
            cx,
            card,
            pop_r,
            dda_enabled,
            oly_ui::glass::GlassRole::Popover,
            theme_mode.to_ui(),
            animating,
            |v| &mut v.host.dda_glass,
        );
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
            .track_focus(&self.host.focus)
            .bg(gpui::transparent_black())
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key.as_str() == "escape" {
                    this.bridge.clear_volume_closed();
                    this.host.hide_window(window);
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
                    move |_, _, window, cx| {
                        chrome::with_theme_mode(theme_mode.to_ui(), || {
                            crate::player::ui_v2::paint_sidecar_popover_backdrop(
                                window,
                                dda_frame,
                                card,
                                pop_r,
                                oly_ui::glass::GlassRole::Popover,
                                theme_mode.to_ui(),
                                surf_a,
                            );
                            paint_volume_pill_panel_contents(
                                window,
                                cx,
                                panel_rect,
                                display_pct,
                                snap.volume_enabled,
                                display_status.as_str(),
                                snap.volume_label.as_str(),
                                snap.display.accent_hex,
                                light_panel,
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

