use super::*;

/// Shared single-choice sidecar Liquid Glass popover (used by Orientation & Display Lines).
pub(in crate::player::desktop_lyrics) struct DesktopChoicePopover<T: Copy + PartialEq + 'static, const N: usize> {
    bridge: Arc<SharedDesktopBridge>,
    host: crate::player::ui_v2::SidecarPopoverHost,
    feedback: [Feedback; N],
    press_gesture: PressGesture,
    pressed: Option<T>,
    panel_dragging: bool,
    card_rect: Box4,
    cursor: Option<(f32, f32)>,
    items: [(T, &'static str); N],
    hits: [(T, Box4); N],
    min_card_h: f32,
    current_value: fn(&DesktopLyricsConfig, &DesktopSnapshot) -> T,
    select_action: fn(T) -> PopoverAction,
    close_action: PopoverAction,
    mark_closed: fn(&SharedDesktopBridge),
}

impl<T: Copy + PartialEq + 'static, const N: usize> DesktopChoicePopover<T, N> {
    fn create(
        bridge: Arc<SharedDesktopBridge>,
        cx: &mut Context<Self>,
        items: [(T, &'static str); N],
        min_card_h: f32,
        current_value: fn(&DesktopLyricsConfig, &DesktopSnapshot) -> T,
        select_action: fn(T) -> PopoverAction,
        close_action: PopoverAction,
        mark_closed: fn(&SharedDesktopBridge),
    ) -> Self {
        let snap = bridge.read_snapshot();
        let host = crate::player::ui_v2::SidecarPopoverHost::new_child(
            snap.display.desktop_refraction,
            cx.focus_handle(),
        );
        let hits = std::array::from_fn(|i| (items[i].0, Box4::default()));
        Self {
            bridge,
            host,
            feedback: [Feedback::default(); N],
            press_gesture: PressGesture::default(),
            pressed: None,
            panel_dragging: false,
            card_rect: Box4::default(),
            cursor: None,
            items,
            hits,
            min_card_h,
            current_value,
            select_action,
            close_action,
            mark_closed,
        }
    }
}

impl<T: Copy + PartialEq + 'static, const N: usize> Render for DesktopChoicePopover<T, N> {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (just_configured, should_close) = self.host.step_window(window, cx, self.panel_dragging);
        if should_close {
            (self.mark_closed)(&self.bridge);
            self.bridge.dispatch_popover(PopoverAction::DismissCascadeIfInactive, window, cx);
            self.host.hide_window(window);
            return div().into_any_element();
        }
        if !win32_window::is_left_mouse_down() {
            if self.pressed.is_some() || self.panel_dragging {
                self.pressed = None;
                self.panel_dragging = false;
                self.press_gesture.cancel();
            }
        } else if self.panel_dragging || self.pressed.is_some() {
            if let Some((lx, ly)) = win32_window::cursor_in_window_logical(window) {
                self.cursor = Some((lx, ly));
                self.press_gesture.update(lx, ly);
            }
        }

        let (_, dt) = self.host.step_motion(80.0);
        let cfg = self.bridge.read_cfg();
        let snap = self.bridge.read_snapshot();
        let vp = window.viewport_size();
        let win_w = f32::from(vp.width).max(1.0);
        let win_h = f32::from(vp.height).max(1.0);

        let (pad_x, pad_top, pad_bot) = self.host.card_padding(POPOVER_ELASTIC_PAD);
        let card_w = (win_w - pad_x * 2.0).max(80.0);
        let card_h = (win_h - pad_top - pad_bot).max(self.min_card_h);
        let card_rect = Box4::new(pad_x, pad_top, card_w, card_h);
        self.card_rect = card_rect;

        let hits: [(T, Box4); N] = std::array::from_fn(|idx| {
            (
                self.items[idx].0,
                Box4::new(
                    pad_x + 6.0,
                    pad_top + 8.0 + idx as f32 * 32.0,
                    (card_w - 12.0).max(40.0),
                    30.0,
                ),
            )
        });
        self.hits = hits;

        let mut fb_pending = false;
        for (idx, &(val, rect)) in hits.iter().enumerate() {
            let hot = self.cursor.is_some_and(|(mx, my)| rect.contains(mx, my));
            fb_pending |= self.feedback[idx].step(hot, self.pressed == Some(val), dt);
        }

        let fb_arr = self.feedback;
        let items = self.items;
        let surf_a = self.host.motion.surface_alpha();
        let cont_a = self.host.motion.content_alpha();
        let theme_mode = snap.display.theme_mode;
        let accent_hex = snap.display.accent_hex;
        let cur_val = (self.current_value)(&cfg, &snap);
        let dda_enabled = self.host.dda_window && snap.display.desktop_refraction;
        let animating = just_configured
            || self.host.motion.pending()
            || fb_pending
            || self.pressed.is_some()
            || self.panel_dragging;
        let dda_frame = self.host.prepare_and_schedule(
            window,
            cx,
            card_rect,
            (card_rect.h * 0.45).min(24.0),
            dda_enabled,
            oly_ui::glass::GlassRole::Popover,
            theme_mode.to_ui(),
            animating,
            |v| &mut v.host.dda_glass,
        );

        div()
            .size_full()
            .track_focus(&self.host.focus)
            .bg(gpui_kit::transparent_black())
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key.as_str() == "escape" {
                    (this.mark_closed)(&this.bridge);
                    this.bridge.dispatch_popover(this.close_action.clone(), window, cx);
                    this.host.hide_window(window);
                    cx.stop_propagation();
                }
            }))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
                this.cursor = Some((x, y));
                if this.pressed.is_some() || this.panel_dragging {
                    this.press_gesture.update(x, y);
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
                    let hit = this.hits.iter().find(|(_, r)| r.contains(x, y)).map(|(v, _)| *v);
                    this.press_gesture.begin(x, y);
                    if let Some(v) = hit {
                        this.pressed = Some(v);
                        this.panel_dragging = false;
                    } else if this.card_rect.contains(x, y) {
                        this.pressed = None;
                        this.panel_dragging = true;
                    }
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseUpEvent, window, cx| {
                    let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
                    this.press_gesture.update(x, y);
                    this.panel_dragging = false;
                    let pressed = this.pressed.take();
                    let cur = this.hits.iter().find(|(_, r)| r.contains(x, y)).map(|(v, _)| *v);
                    if this.press_gesture.release(pressed.is_some() && cur == pressed) {
                        if let Some(v) = pressed {
                            this.bridge.dispatch_popover((this.select_action)(v), window, cx);
                            (this.mark_closed)(&this.bridge);
                            this.host.hide_window(window);
                        }
                    }
                    cx.notify();
                }),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, _, window, _| {
                        chrome::with_theme_mode(theme_mode.to_ui(), || {
                            crate::player::ui_v2::paint_sidecar_popover_backdrop(
                                window,
                                dda_frame,
                                card_rect,
                                8.0,
                                oly_ui::glass::GlassRole::Popover,
                                theme_mode.to_ui(),
                                surf_a,
                            );
                            for (idx, &(val, r)) in hits.iter().enumerate() {
                                chrome::paint_menu_row(
                                    window,
                                    r,
                                    items[idx].1,
                                    fb_arr[idx],
                                    accent_hex,
                                    cont_a,
                                    chrome::MenuRowStyle {
                                        radius: 14.0,
                                        icon_size: 0.0,
                                        label_inset: 12.0,
                                        selected: false,
                                        trailing: if val == cur_val {
                                            chrome::MenuRowTrailing::Checkmark
                                        } else {
                                            chrome::MenuRowTrailing::None
                                        },
                                        ..Default::default()
                                    },
                                    |_, _, _| {},
                                );
                            }
                        });
                    },
                )
                .size_full(),
            )
            .into_any_element()
    }
}

pub(in crate::player::desktop_lyrics) type DesktopOrientPopover =
    DesktopChoicePopover<DesktopOrientation, 3>;

impl DesktopOrientPopover {
    pub(in crate::player::desktop_lyrics) fn new(
        bridge: Arc<SharedDesktopBridge>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::create(
            bridge,
            cx,
            [
                (DesktopOrientation::Horizontal, "横排"),
                (DesktopOrientation::Vertical, "竖排"),
                (DesktopOrientation::Taskbar, "任务栏"),
            ],
            96.0,
            |cfg, _| cfg.orientation,
            PopoverAction::SetOrientation,
            PopoverAction::CloseOrientPopover,
            SharedDesktopBridge::mark_orient_closed,
        )
    }
}

