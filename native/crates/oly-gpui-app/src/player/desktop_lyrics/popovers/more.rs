use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum MoreHit {
    OrientRow,
    SyncMinus,
    SyncPlus,
    OpenDisplay,
    LyricsPicker,
    ReturnMain,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::player::desktop_lyrics) enum PaletteDrag {
    Sv,
    Hue,
}

/// Level 1 independent Liquid Glass menu for Desktop Lyrics.
pub(in crate::player::desktop_lyrics) struct DesktopMorePopover {
    bridge: Arc<SharedDesktopBridge>,
    host: crate::player::ui_v2::SidecarPopoverHost,
    feedback: HashMap<MoreHit, Feedback>,
    elastics: HashMap<MoreHit, Elastic>,
    press_gesture: PressGesture,
    pressed_hit: Option<MoreHit>,
    sync_repeat: oly_ui::interaction::StepperRepeat,
    panel_dragging: bool,
    card_rect: Box4,
    orient_row_center_y: f32,
    display_row_center_y: f32,
    hover_gate: crate::player::ui_v2::HoverSubmenuGate<MoreHit>,
    cursor: Option<(f32, f32)>,
    hits: Vec<(MoreHit, Box4)>,
}

impl DesktopMorePopover {
    pub(in crate::player::desktop_lyrics) fn new(
        bridge: Arc<SharedDesktopBridge>,
        cx: &mut Context<Self>,
    ) -> Self {
        let snap = bridge.read_snapshot();
        let host = crate::player::ui_v2::SidecarPopoverHost::new(
            snap.display.desktop_refraction,
            cx.focus_handle(),
        );
        Self {
            bridge,
            host,
            feedback: HashMap::new(),
            elastics: HashMap::new(),
            press_gesture: PressGesture::default(),
            pressed_hit: None,
            sync_repeat: oly_ui::interaction::StepperRepeat::default(),
            panel_dragging: false,
            card_rect: Box4::default(),
            orient_row_center_y: 0.0,
            display_row_center_y: 0.0,
            hover_gate: crate::player::ui_v2::HoverSubmenuGate::default(),
            cursor: None,
            hits: Vec::new(),
        }
    }
}

impl Render for DesktopMorePopover {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let orient_open = self.bridge.orient_popover_open.load(Ordering::SeqCst);
        let display_open = self.bridge.display_popover_open.load(Ordering::SeqCst);
        let picker_open = self.bridge.picker_popover_open.load(Ordering::SeqCst);
        let child_open = orient_open
            || display_open
            || picker_open
            || self.bridge.color_popover_open.load(Ordering::SeqCst);
        let (just_configured, should_close) =
            self.host.step_window(window, cx, self.panel_dragging || child_open);
        if just_configured {
            self.hover_gate = crate::player::ui_v2::HoverSubmenuGate::default();
            self.cursor = None;
        }
        if self.host.check_cascade_blur(window, child_open && !self.panel_dragging) {
            self.bridge.dispatch_popover(PopoverAction::DismissCascadeIfInactive, window, cx);
        }
        if should_close {
            self.bridge.mark_more_closed();
            self.host.hide_window(window);
            return div().into_any_element();
        }
        if !win32_window::is_left_mouse_down() {
            if self.pressed_hit.is_some() || self.panel_dragging {
                self.pressed_hit = None;
                self.sync_repeat.cancel();
                self.panel_dragging = false;
                self.press_gesture.cancel();
            }
        } else if self.panel_dragging || self.pressed_hit.is_some() {
            if let Some((lx, ly)) = win32_window::cursor_in_window_logical(window) {
                self.cursor = Some((lx, ly));
                self.press_gesture.update(lx, ly);
            }
        }

        let (now, dt) = self.host.step_motion(80.0);

        let step = crate::player::ui_v2::step_held_repeat(
            &mut self.sync_repeat,
            matches!(self.pressed_hit, Some(MoreHit::SyncMinus | MoreHit::SyncPlus)),
            now,
        );
        if step != 0 {
            self.bridge.push(DesktopCommand::SyncNudge(step as i64 * 200));
        }

        let cfg = self.bridge.read_cfg();
        let snap = self.bridge.read_snapshot();
        let vp = window.viewport_size();
        let win_w = f32::from(vp.width).max(1.0);
        let win_h = f32::from(vp.height).max(1.0);

        let raw_delta = self.press_gesture.delta();
        let (pad_x, pad_top, pad_bot) = self.host.card_padding(POPOVER_ELASTIC_PAD);
        let card_w = (win_w - pad_x * 2.0).max(120.0);
        let card_h = (win_h - pad_top - pad_bot).max(120.0);
        let cx0 = pad_x;
        let cy0 = pad_top;
        let card_rect = Box4::new(cx0, cy0, card_w, card_h);
        self.card_rect = card_rect;

        let row_x = cx0 + 8.0;
        let row_w = (card_w - 16.0).max(40.0);
        let row_h = 35.0_f32;
        let orient_row = Box4::new(row_x, cy0 + 8.0, row_w, row_h);
        let orient_pill = Box4::new(cx0 + card_w - 94.0, orient_row.y + (row_h - 25.0) * 0.5, 84.0, 25.0);
        self.orient_row_center_y = orient_row.centre().1;
        let orient_label = match cfg.orientation {
            DesktopOrientation::Horizontal => "横排",
            DesktopOrientation::Vertical => "竖排",
            DesktopOrientation::Taskbar => "任务栏",
        };
        let sync_row = Box4::new(row_x, cy0 + 48.0, row_w, row_h);
        let sync_minus = Box4::new(cx0 + card_w - 121.0, sync_row.y + (row_h - 24.0) * 0.5, 24.0, 24.0);
        let sync_plus = Box4::new(cx0 + card_w - 34.0, sync_row.y + (row_h - 24.0) * 0.5, 24.0, 24.0);
        let display_row = Box4::new(row_x, cy0 + 86.0, row_w, row_h);
        self.display_row_center_y = display_row.centre().1;
        let picker_row = Box4::new(row_x, cy0 + 124.0, row_w, row_h);
        let ret_row = Box4::new(row_x, cy0 + 170.0, row_w, row_h);

        let hits = vec![
            (MoreHit::OrientRow, orient_pill),
            (MoreHit::SyncMinus, sync_minus),
            (MoreHit::SyncPlus, sync_plus),
            (MoreHit::OpenDisplay, display_row),
            (MoreHit::LyricsPicker, picker_row),
            (MoreHit::ReturnMain, ret_row),
        ];
        self.hits = hits.clone();

        // Unified hover-triggered cascading submenus: 显示方向 only via its inner pill, 显示样式 via row.
        let live_more_cursor = win32_window::cursor_in_window_logical(window);
        let hovered_sub = live_more_cursor.and_then(|(mx, my)| {
            if orient_pill.contains(mx, my) {
                Some(MoreHit::OrientRow)
            } else if display_row.contains(mx, my) {
                Some(MoreHit::OpenDisplay)
            } else {
                None
            }
        });
        let open_sub = if orient_open {
            Some(MoreHit::OrientRow)
        } else if display_open {
            Some(MoreHit::OpenDisplay)
        } else {
            None
        };
        let cursor_in_parent = live_more_cursor.is_some_and(|(mx, my)| card_rect.contains(mx, my));
        let (gate_act, gate_pending) =
            self.hover_gate
                .step(hovered_sub, open_sub, cursor_in_parent, now);
        match gate_act {
            crate::player::ui_v2::HoverSubmenuAction::Open(target) => {
                let wb = window.bounds();
                let card_screen = Box4::new(
                    f32::from(wb.origin.x) + card_rect.x,
                    f32::from(wb.origin.y) + card_rect.y,
                    card_rect.w,
                    card_rect.h,
                );
                let act = match target {
                    MoreHit::OrientRow => PopoverAction::OpenOrientPopover(
                        card_screen,
                        f32::from(wb.origin.y) + self.orient_row_center_y,
                        false,
                    ),
                    _ => PopoverAction::OpenDisplayPopover(
                        card_screen,
                        f32::from(wb.origin.y) + self.display_row_center_y,
                        false,
                    ),
                };
                self.bridge.dispatch_popover(act, window, cx);
            }
            crate::player::ui_v2::HoverSubmenuAction::Close => {
                if orient_open {
                    self.bridge.dispatch_popover(PopoverAction::CloseOrientPopover, window, cx);
                }
                if display_open {
                    self.bridge.dispatch_popover(PopoverAction::CloseDisplayPopover, window, cx);
                }
            }
            crate::player::ui_v2::HoverSubmenuAction::None => {}
        }

        let mut fb_pending = false;
        let mut el_pending = false;
        for (hit, rect) in &hits {
            let hot = self.cursor.is_some_and(|(mx, my)| rect.contains(mx, my));
            let held = self.pressed_hit == Some(*hit);
            let fb = self.feedback.entry(*hit).or_default();
            fb_pending |= fb.step(hot, held, dt);
            let el = self.elastics.entry(*hit).or_default();
            el.step(raw_delta, held, dt);
            el_pending |= el.pending();
            fb.pull = el.pull();
            fb.squeeze = el.squeeze();
            fb.press = el.pressure().clamp(0.0, 1.0);
            if let Some((mx, my)) = self.cursor {
                fb.focus = [
                    ((mx - rect.x) / rect.w.max(1.0) * 2.0 - 1.0).clamp(-1.5, 1.5),
                    ((my - rect.y) / rect.h.max(1.0) * 2.0 - 1.0).clamp(-1.5, 1.5),
                ];
            }
        }

        let fb_map = self.feedback.clone();
        let surf_a = self.host.motion.surface_alpha();
        let cont_a = self.host.motion.content_alpha();
        let theme_mode = snap.display.theme_mode;
        let light_panel = theme_mode == ThemeMode::Light;
        let accent_hex = snap.display.accent_hex;
        let sync_label = crate::player::view::offset_label(snap.sync_offset_ms);
        let picker_summary = snap
            .candidates
            .iter()
            .find(|c| c.selected)
            .and_then(|c| c.timing_badge)
            .unwrap_or("");
        let dda_enabled = self.host.dda_window && snap.display.desktop_refraction;
        let animating = just_configured
            || self.host.motion.pending()
            || fb_pending
            || el_pending
            || self.pressed_hit.is_some()
            || self.panel_dragging
            || self.sync_repeat.is_active()
            || gate_pending;
        let dda_frame = self.host.prepare_and_schedule(
            window,
            cx,
            card_rect,
            24.0,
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
                    this.bridge.mark_more_closed();
                    this.bridge.push_popover(PopoverAction::CloseOrientPopover);
                    this.bridge.push_popover(PopoverAction::CloseDisplayPopover);
                    this.bridge.dispatch_popover(PopoverAction::CloseColorPopover, window, cx);
                    this.host.hide_window(window);
                    cx.stop_propagation();
                }
            }))
            .on_scroll(cx.listener(move |this, ev: &ScrollEvent, _, cx| {
                let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
                if !sync_row.contains(x, y) {
                    return;
                }
                let dy = match ev.delta {
                    ScrollDelta::Lines(p) => p.y,
                    ScrollDelta::Pixels(p) => f32::from(p.y) / 24.0,
                };
                if dy.abs() < 0.01 {
                    return;
                }
                let mult = if win32_window::is_shift_down() { 10 } else { 1 };
                let dir = if dy > 0.0 { 1 } else { -1 };
                this.bridge.push(DesktopCommand::SyncNudge(dir * mult * 200));
                cx.notify();
            }))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
                this.cursor = Some((x, y));
                if this.pressed_hit.is_some() || this.panel_dragging {
                    this.press_gesture.update(x, y);
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
                    let hit = this.hits.iter().find(|(_, r)| r.contains(x, y)).map(|(h, _)| *h);
                    this.press_gesture.begin(x, y);
                    if let Some(h) = hit {
                        this.pressed_hit = Some(h);
                        this.panel_dragging = false;
                        if matches!(h, MoreHit::SyncMinus | MoreHit::SyncPlus) {
                            let dir = if h == MoreHit::SyncPlus { 1 } else { -1 };
                            let now_ms = this.host.elapsed_ms();
                            this.sync_repeat.begin(dir, now_ms, win32_window::is_shift_down());
                        }
                    } else if this.card_rect.contains(x, y) {
                        this.pressed_hit = None;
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
                    let pressed = this.pressed_hit.take();
                    let cur_hit = this.hits.iter().find(|(_, r)| r.contains(x, y)).map(|(h, _)| *h);
                    let same = pressed.is_some() && cur_hit == pressed;
                    if !this.press_gesture.release(same) {
                        this.sync_repeat.cancel();
                        cx.notify();
                        return;
                    }
                    let Some(hit) = pressed else {
                        this.sync_repeat.cancel();
                        cx.notify();
                        return;
                    };
                    cx.notify();
                    let wb = window.bounds();
                    let card_screen = Box4::new(
                        f32::from(wb.origin.x) + this.card_rect.x,
                        f32::from(wb.origin.y) + this.card_rect.y,
                        this.card_rect.w,
                        this.card_rect.h,
                    );
                    match hit {
                        MoreHit::OrientRow => {
                            let row_cy_screen = f32::from(wb.origin.y) + this.orient_row_center_y;
                            this.bridge.dispatch_popover(
                                PopoverAction::OpenOrientPopover(card_screen, row_cy_screen, true),
                                window,
                                cx,
                            );
                        }
                        MoreHit::SyncMinus => {
                            let step = this.sync_repeat.finish_click(-1, win32_window::is_shift_down());
                            if step != 0 {
                                this.bridge.push(DesktopCommand::SyncNudge(step as i64 * 200));
                            }
                        }
                        MoreHit::SyncPlus => {
                            let step = this.sync_repeat.finish_click(1, win32_window::is_shift_down());
                            if step != 0 {
                                this.bridge.push(DesktopCommand::SyncNudge(step as i64 * 200));
                            }
                        }
                        MoreHit::OpenDisplay => {
                            let row_cy_screen = f32::from(wb.origin.y) + this.display_row_center_y;
                            this.bridge.dispatch_popover(
                                PopoverAction::OpenDisplayPopover(card_screen, row_cy_screen, true),
                                window,
                                cx,
                            );
                        }
                        MoreHit::LyricsPicker => {
                            this.bridge.dispatch_popover(
                                PopoverAction::OpenLyricsPicker(card_screen),
                                window,
                                cx,
                            );
                        }
                        MoreHit::ReturnMain => {
                            this.bridge.dispatch_popover(PopoverAction::ReturnToMain, window, cx);
                            this.host.hide_window(window);
                        }
                    }
                }),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, _, window, cx| {
                        let _ = (light_panel, surf_a);
                        chrome::with_theme_mode(theme_mode.to_ui(), || {
                        let fb = |h: MoreHit| fb_map.get(&h).copied().unwrap_or_default();
                        let text = |a: f32| chrome::text(a * cont_a);

                        crate::player::ui_v2::paint_sidecar_popover_backdrop(
                            window,
                            dda_frame,
                            card_rect,
                            8.0,
                            oly_ui::glass::GlassRole::Popover,
                            theme_mode.to_ui(),
                            surf_a,
                        );

                        // Row 0: 显示方向 › (hover/click inner pill opens side DesktopOrientPopover)
                        let of = fb(MoreHit::OrientRow);
                        icons::paint(
                            window,
                            cx,
                            Icon::DesktopLyrics,
                            Box4::new(cx0 + 14.0, orient_row.y + (orient_row.h - 16.0) * 0.5, 16.0, 16.0),
                            text(0.55 + 0.25 * of.hover),
                        );
                        chrome::paint_text_vcentred(
                            window,
                            "显示方向",
                            cx0 + 38.0,
                            orient_row.centre().1,
                            12.0,
                            500.0,
                            text(0.88),
                        );
                        chrome::control_surface_alpha_radius(
                            window,
                            orient_pill,
                            of,
                            orient_open,
                            cont_a,
                            orient_pill.h * 0.5,
                        );
                        chrome::paint_text_vcentred(
                            window,
                            orient_label,
                            orient_pill.x + 12.0,
                            orient_pill.centre().1,
                            11.5,
                            550.0,
                            text(0.88),
                        );
                        chrome::paint_text_vcentred(
                            window,
                            "›",
                            orient_pill.right() - 14.0,
                            orient_pill.centre().1 - 0.5,
                            13.0,
                            500.0,
                            text(0.45 + 0.30 * of.hover),
                        );

                        chrome::fill_round(
                            window,
                            cx0 + 12.0,
                            cy0 + 43.0,
                            (card_w - 24.0).max(20.0),
                            0.75,
                            0.35,
                            text(0.08),
                        );

                        // Row 1: 歌词同步
                        icons::paint(
                            window,
                            cx,
                            Icon::Sync,
                            Box4::new(cx0 + 14.0, sync_row.y + (sync_row.h - 16.0) * 0.5, 16.0, 16.0),
                            text(0.55),
                        );
                        chrome::paint_text_vcentred(
                            window,
                            "歌词同步",
                            cx0 + 38.0,
                            sync_row.centre().1,
                            12.0,
                            500.0,
                            text(0.88),
                        );
                        chrome::paint_stepper(
                            window,
                            sync_minus,
                            sync_plus,
                            fb(MoreHit::SyncMinus),
                            fb(MoreHit::SyncPlus),
                            &sync_label,
                            true,
                            cont_a,
                        );

                        // Row 2: 显示样式 › (opens L2 DesktopDisplayPopover on side)
                        let df = fb(MoreHit::OpenDisplay);
                        chrome::paint_menu_row(
                            window,
                            display_row,
                            "显示样式",
                            df,
                            accent_hex,
                            cont_a,
                            chrome::MenuRowStyle {
                                radius: 15.0,
                                icon_size: 16.0,
                                icon_inset: cx0 + 16.0 - display_row.x,
                                label_inset: cx0 + 40.0 - display_row.x,
                                selected: display_open,
                                trailing: chrome::MenuRowTrailing::Chevron,
                                ..Default::default()
                            },
                            |window, icon_r, icon_col| {
                                icons::paint(window, cx, Icon::FontSize, icon_r, icon_col);
                            },
                        );

                        // Row 3: 歌词版本
                        let pf = fb(MoreHit::LyricsPicker);
                        chrome::paint_menu_row(
                            window,
                            picker_row,
                            "歌词版本",
                            pf,
                            accent_hex,
                            cont_a,
                            chrome::MenuRowStyle {
                                radius: 15.0,
                                icon_size: 16.0,
                                icon_inset: cx0 + 16.0 - picker_row.x,
                                label_inset: cx0 + 40.0 - picker_row.x,
                                selected: picker_open,
                                trailing: chrome::MenuRowTrailing::Chevron,
                                ..Default::default()
                            },
                            |window, icon_r, icon_col| {
                                icons::paint(window, cx, Icon::List, icon_r, icon_col);
                            },
                        );
                        if !picker_summary.is_empty() {
                            let sw = chrome::measure(window, picker_summary, 11.0, 500.0).0;
                            chrome::paint_text_vcentred(
                                window,
                                picker_summary,
                                picker_row.right() - 22.0 - sw,
                                picker_row.centre().1,
                                11.0,
                                500.0,
                                chrome::text((0.46 + 0.14 * pf.hover) * cont_a),
                            );
                        }

                        chrome::paint_menu_divider(
                            window,
                            cx0 + 16.0,
                            cy0 + 164.0,
                            (card_w - 32.0).max(20.0),
                            cont_a,
                        );

                        // Row 4: 返回主窗
                        let rf = fb(MoreHit::ReturnMain);
                        chrome::paint_menu_row(
                            window,
                            ret_row,
                            "返回主窗",
                            rf,
                            accent_hex,
                            cont_a,
                            chrome::MenuRowStyle {
                                radius: 15.0,
                                icon_size: 16.0,
                                icon_inset: cx0 + 16.0 - ret_row.x,
                                label_inset: cx0 + 40.0 - ret_row.x,
                                trailing: chrome::MenuRowTrailing::Chevron,
                                ..Default::default()
                            },
                            |window, icon_r, icon_col| {
                                icons::paint(window, cx, Icon::CoverExpand, icon_r, icon_col);
                            },
                        );
                        });
                    },
                )
                .size_full(),
            )
            .into_any_element()
    }
}
