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

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum DisplayHit {
    FontMinus,
    FontPlus,
    ColorPill,
    LinesPill,
    AutoScroll,
    LyricEngine,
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
    hover_submenu: Option<(MoreHit, f64)>,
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
            snap.display.theme_mode == ThemeMode::LiquidGlass,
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
            hover_submenu: None,
            cursor: None,
            hits: Vec::new(),
        }
    }
}

impl Render for DesktopMorePopover {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let orient_open = self.bridge.orient_popover_open.load(Ordering::SeqCst);
        let child_open = orient_open
            || self.bridge.display_popover_open.load(Ordering::SeqCst)
            || self.bridge.color_popover_open.load(Ordering::SeqCst)
            || self.bridge.lines_popover_open.load(Ordering::SeqCst);
        let display_open = self.bridge.display_popover_open.load(Ordering::SeqCst);
        let (just_configured, should_close) =
            self.host.step_window(window, cx, self.panel_dragging || child_open);
        if should_close {
            self.bridge.mark_more_closed();
            window.remove_window();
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

        if self.sync_repeat.is_active() {
            if matches!(self.pressed_hit, Some(MoreHit::SyncMinus | MoreHit::SyncPlus))
                && win32_window::is_left_mouse_down()
            {
                self.sync_repeat.set_shift(win32_window::is_shift_down());
                let step = self.sync_repeat.step(now);
                if step != 0 {
                    self.bridge.push(DesktopCommand::SyncNudge(step as i64 * 200));
                }
            } else {
                self.sync_repeat.cancel();
            }
        }

        let cfg = self.bridge.read_cfg();
        let snap = self.bridge.read_snapshot();
        let vp = window.viewport_size();
        let win_w = f32::from(vp.width).max(1.0);
        let win_h = f32::from(vp.height).max(1.0);

        let raw_delta = self.press_gesture.delta();
        let (pad_x, pad_top, pad_bot) = if self.host.dda_window {
            (
                crate::player::ui_v2::OVERLAY_PAD_X,
                crate::player::ui_v2::OVERLAY_PAD_TOP,
                crate::player::ui_v2::OVERLAY_PAD_BOT,
            )
        } else {
            (POPOVER_ELASTIC_PAD, POPOVER_ELASTIC_PAD, POPOVER_ELASTIC_PAD)
        };
        let card_w = (win_w - pad_x * 2.0).max(120.0);
        let card_h = (win_h - pad_top - pad_bot).max(120.0);
        let cx0 = pad_x;
        let cy0 = pad_top;
        let card_rect = Box4::new(cx0, cy0, card_w, card_h);
        self.card_rect = card_rect;

        let row_x = cx0 + 6.0;
        let row_w = (card_w - 12.0).max(40.0);
        let row_h = 35.0_f32;
        let orient_row = Box4::new(row_x, cy0 + 6.0, row_w, row_h);
        let orient_pill = Box4::new(cx0 + card_w - 92.0, orient_row.y + (row_h - 25.0) * 0.5, 84.0, 25.0);
        self.orient_row_center_y = orient_row.centre().1;
        let orient_label = match cfg.orientation {
            DesktopOrientation::Horizontal => "横排",
            DesktopOrientation::Vertical => "竖排",
        };
        let sync_row = Box4::new(row_x, cy0 + 46.0, row_w, row_h);
        let sync_minus = Box4::new(cx0 + card_w - 119.0, sync_row.y + (row_h - 24.0) * 0.5, 24.0, 24.0);
        let sync_plus = Box4::new(cx0 + card_w - 32.0, sync_row.y + (row_h - 24.0) * 0.5, 24.0, 24.0);
        let display_row = Box4::new(row_x, cy0 + 84.0, row_w, row_h);
        self.display_row_center_y = display_row.centre().1;
        let picker_row = Box4::new(row_x, cy0 + 122.0, row_w, row_h);
        let ret_row = Box4::new(row_x, cy0 + 168.0, row_w, row_h);

        let hits = vec![
            (MoreHit::OrientRow, orient_row),
            (MoreHit::SyncMinus, sync_minus),
            (MoreHit::SyncPlus, sync_plus),
            (MoreHit::OpenDisplay, display_row),
            (MoreHit::LyricsPicker, picker_row),
            (MoreHit::ReturnMain, ret_row),
        ];
        self.hits = hits.clone();

        // Hover-triggered cascading submenu for 显示方向; use live OS cursor so
        // clicking inside the child popover never re-opens it from a stale cursor.
        let hovered_sub = win32_window::cursor_in_window_logical(window).and_then(|(mx, my)| {
            orient_row.contains(mx, my).then_some(MoreHit::OrientRow)
        });
        match hovered_sub {
            Some(target) => {
                let entered_ms = match self.hover_submenu {
                    Some((prev, t)) if prev == target => t,
                    _ => {
                        self.hover_submenu = Some((target, now));
                        now
                    }
                };
                if now - entered_ms >= 90.0 && target == MoreHit::OrientRow && !orient_open {
                    let wb = window.bounds();
                    let card_screen = Box4::new(
                        f32::from(wb.origin.x) + card_rect.x,
                        f32::from(wb.origin.y) + card_rect.y,
                        card_rect.w,
                        card_rect.h,
                    );
                    self.bridge.push_popover(PopoverAction::OpenOrientPopover(
                        card_screen,
                        f32::from(wb.origin.y) + self.orient_row_center_y,
                        false,
                    ));
                }
            }
            None => {
                self.hover_submenu = None;
            }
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
        let panel_radius = snap.display.corner_radius.clamp(12.0, 22.0);
        let clear_transparent = self.host.clear_transparent;
        let accent_hex = snap.display.accent_hex;
        let sync_label = if snap.sync_offset_ms == 0 {
            "0ms".into()
        } else if snap.sync_offset_ms > 0 {
            format!("+{}ms", snap.sync_offset_ms)
        } else {
            format!("{}ms", snap.sync_offset_ms)
        };
        let dda_enabled = self.host.dda_window && snap.display.desktop_refraction;
        let animating = just_configured
            || self.host.motion.pending()
            || fb_pending
            || el_pending
            || self.pressed_hit.is_some()
            || self.panel_dragging
            || self.sync_repeat.is_active()
            || self.hover_submenu.is_some_and(|(_, since)| now - since < 110.0);
        let dda_frame = self.host.prepare_and_schedule(
            window,
            cx,
            card_rect,
            16.0,
            dda_enabled,
            snap.display.panel_glass_preset,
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
                    this.bridge.push_popover(PopoverAction::CloseColorPopover);
                    this.bridge.push_popover(PopoverAction::CloseLinesPopover);
                    window.remove_window();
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
                    match hit {
                        MoreHit::OrientRow => {
                            let wb = window.bounds();
                            let card_screen = Box4::new(
                                f32::from(wb.origin.x) + this.card_rect.x,
                                f32::from(wb.origin.y) + this.card_rect.y,
                                this.card_rect.w,
                                this.card_rect.h,
                            );
                            let row_cy_screen = f32::from(wb.origin.y) + this.orient_row_center_y;
                            this.bridge.push_popover(PopoverAction::OpenOrientPopover(
                                card_screen,
                                row_cy_screen,
                                true,
                            ));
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
                            let wb = window.bounds();
                            let card_screen = Box4::new(
                                f32::from(wb.origin.x) + this.card_rect.x,
                                f32::from(wb.origin.y) + this.card_rect.y,
                                this.card_rect.w,
                                this.card_rect.h,
                            );
                            let row_cy_screen = f32::from(wb.origin.y) + this.display_row_center_y;
                            this.bridge.push_popover(PopoverAction::OpenDisplayPopover(
                                card_screen,
                                row_cy_screen,
                                true,
                            ));
                        }
                        MoreHit::LyricsPicker => {
                            this.bridge.push_popover(PopoverAction::OpenLyricsPicker);
                            window.remove_window();
                        }
                        MoreHit::ReturnMain => {
                            this.bridge.push_popover(PopoverAction::ReturnToMain);
                            window.remove_window();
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
                            panel_radius,
                            theme_mode.to_ui(),
                            surf_a,
                            clear_transparent,
                        );

                        // Row 0: 显示方向 › (hover/click opens side DesktopOrientPopover)
                        let of = fb(MoreHit::OrientRow);
                        chrome::control_surface_alpha_radius(window, orient_row, of, orient_open, cont_a, 11.0);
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
                            if orient_open { 600.0 } else { 500.0 },
                            if orient_open {
                                chrome::accent_rgb(accent_hex, 0.96 * cont_a)
                            } else {
                                text(0.88 + 0.10 * of.hover)
                            },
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
                                radius: 11.0,
                                icon_size: 16.0,
                                icon_inset: cx0 + 14.0 - display_row.x,
                                label_inset: cx0 + 38.0 - display_row.x,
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
                                radius: 11.0,
                                icon_size: 16.0,
                                icon_inset: cx0 + 14.0 - picker_row.x,
                                label_inset: cx0 + 38.0 - picker_row.x,
                                trailing: chrome::MenuRowTrailing::Chevron,
                                ..Default::default()
                            },
                            |window, icon_r, icon_col| {
                                icons::paint(window, cx, Icon::List, icon_r, icon_col);
                            },
                        );

                        chrome::paint_menu_divider(
                            window,
                            cx0 + 12.0,
                            cy0 + 162.0,
                            (card_w - 24.0).max(20.0),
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
                                radius: 11.0,
                                icon_size: 16.0,
                                icon_inset: cx0 + 14.0 - ret_row.x,
                                label_inset: cx0 + 38.0 - ret_row.x,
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

/// Level 2 side Liquid Glass submenu: 字号大小 / 文字颜色 / 显示行数 / 长句滚动.
pub(in crate::player::desktop_lyrics) struct DesktopDisplayPopover {
    bridge: Arc<SharedDesktopBridge>,
    host: crate::player::ui_v2::SidecarPopoverHost,
    auto_scroll_spring: oly_ui::spring::Spring,
    feedback: HashMap<DisplayHit, Feedback>,
    elastics: HashMap<DisplayHit, Elastic>,
    press_gesture: PressGesture,
    pressed_hit: Option<DisplayHit>,
    font_repeat: oly_ui::interaction::StepperRepeat,
    panel_dragging: bool,
    card_rect: Box4,
    color_row_center_y: f32,
    lines_row_center_y: f32,
    hover_submenu: Option<(DisplayHit, f64)>,
    cursor: Option<(f32, f32)>,
    hits: Vec<(DisplayHit, Box4)>,
}

impl DesktopDisplayPopover {
    pub(in crate::player::desktop_lyrics) fn new(
        bridge: Arc<SharedDesktopBridge>,
        cx: &mut Context<Self>,
    ) -> Self {
        let cfg = bridge.read_cfg();
        let snap = bridge.read_snapshot();
        let host = crate::player::ui_v2::SidecarPopoverHost::new(
            snap.display.desktop_refraction,
            snap.display.theme_mode == ThemeMode::LiquidGlass,
            cx.focus_handle(),
        );
        Self {
            bridge,
            host,
            auto_scroll_spring: state_icon_spring(if cfg.auto_scroll { 1.0 } else { 0.0 }),
            feedback: HashMap::new(),
            elastics: HashMap::new(),
            press_gesture: PressGesture::default(),
            pressed_hit: None,
            font_repeat: {
                let mut r = oly_ui::interaction::StepperRepeat::default();
                r.shift_multiplier = 3;
                r
            },
            panel_dragging: false,
            card_rect: Box4::default(),
            color_row_center_y: 0.0,
            lines_row_center_y: 0.0,
            hover_submenu: None,
            cursor: None,
            hits: Vec::new(),
        }
    }
}

impl Render for DesktopDisplayPopover {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let color_side = self.bridge.color_popover_side.load(Ordering::SeqCst);
        let color_open = color_side != 0 || self.bridge.color_popover_open.load(Ordering::SeqCst);
        let lines_side = self.bridge.lines_popover_side.load(Ordering::SeqCst);
        let lines_open = lines_side != 0 || self.bridge.lines_popover_open.load(Ordering::SeqCst);
        let (just_configured, should_close) = self
            .host
            .step_window(window, cx, self.panel_dragging || color_open || lines_open);
        if should_close {
            self.bridge.mark_display_closed();
            self.bridge.push_popover(PopoverAction::DismissCascadeIfInactive);
            window.remove_window();
            return div().into_any_element();
        }
        if !win32_window::is_left_mouse_down() {
            if self.pressed_hit.is_some() || self.panel_dragging {
                self.pressed_hit = None;
                self.font_repeat.cancel();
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

        if self.font_repeat.is_active() {
            if matches!(self.pressed_hit, Some(DisplayHit::FontMinus | DisplayHit::FontPlus))
                && win32_window::is_left_mouse_down()
            {
                self.font_repeat.set_shift(win32_window::is_shift_down());
                let step = self.font_repeat.step(now);
                if step != 0 {
                    self.bridge.push_popover(PopoverAction::FontDelta(step as f32 * 4.0));
                }
            } else {
                self.font_repeat.cancel();
            }
        }

        let cfg = self.bridge.read_cfg();
        let snap = self.bridge.read_snapshot();
        let vp = window.viewport_size();
        let win_w = f32::from(vp.width).max(1.0);
        let win_h = f32::from(vp.height).max(1.0);

        let raw_delta = self.press_gesture.delta();
        let (pad_x, pad_top, pad_bot) = if self.host.dda_window {
            (
                crate::player::ui_v2::OVERLAY_PAD_X,
                crate::player::ui_v2::OVERLAY_PAD_TOP,
                crate::player::ui_v2::OVERLAY_PAD_BOT,
            )
        } else {
            (POPOVER_ELASTIC_PAD, POPOVER_ELASTIC_PAD, POPOVER_ELASTIC_PAD)
        };
        let card_w = (win_w - pad_x * 2.0).max(120.0);
        let card_h = (win_h - pad_top - pad_bot).max(100.0);
        let cx0 = pad_x;
        let cy0 = pad_top;
        let card_rect = Box4::new(cx0, cy0, card_w, card_h);
        self.card_rect = card_rect;

        let row_x = cx0 + 6.0;
        let row_w = (card_w - 12.0).max(40.0);
        let row_h = 35.0_f32;
        let font_row = Box4::new(row_x, cy0 + 8.0, row_w, row_h);
        let font_minus = Box4::new(cx0 + card_w - 119.0, font_row.y + (row_h - 24.0) * 0.5, 24.0, 24.0);
        let font_plus = Box4::new(cx0 + card_w - 32.0, font_row.y + (row_h - 24.0) * 0.5, 24.0, 24.0);
        let color_row = Box4::new(row_x, cy0 + 44.0, row_w, row_h);
        let color_pill = Box4::new(cx0 + card_w - 119.0, color_row.y + (row_h - 25.0) * 0.5, 111.0, 25.0);
        self.color_row_center_y = color_row.centre().1;
        let lines_row = Box4::new(row_x, cy0 + 80.0, row_w, row_h);
        let lines_pill = Box4::new(cx0 + card_w - 92.0, lines_row.y + (row_h - 25.0) * 0.5, 84.0, 25.0);
        self.lines_row_center_y = lines_row.centre().1;
        let scroll_row = Box4::new(row_x, cy0 + 116.0, row_w, row_h);
        let scroll_track = Box4::new(cx0 + card_w - 46.0, scroll_row.centre().1 - 10.0, 36.0, 20.0);
        let engine_row = Box4::new(row_x, cy0 + 152.0, row_w, row_h);
        let engine_pill = Box4::new(cx0 + card_w - 86.0, engine_row.y + (row_h - 24.0) * 0.5, 78.0, 24.0);
        let is_amll_engine =
            snap.display.lyric_engine == crate::player::model::LyricEngine::Amll;
        self.auto_scroll_spring
            .set_target_position(if cfg.auto_scroll { 1.0 } else { 0.0 });
        self.auto_scroll_spring.update(dt / 1000.0);
        let scroll_frac = self.auto_scroll_spring.position().clamp(0.0, 1.0) as f32;

        let hits = vec![
            (DisplayHit::FontMinus, font_minus),
            (DisplayHit::FontPlus, font_plus),
            (DisplayHit::ColorPill, color_row),
            (DisplayHit::LinesPill, lines_row),
            (DisplayHit::AutoScroll, scroll_row),
            (DisplayHit::LyricEngine, engine_row),
        ];
        self.hits = hits.clone();

        // Hover-triggered cascading L3 submenus for 文字颜色 and 显示行数.
        let hovered_sub = win32_window::cursor_in_window_logical(window).and_then(|(mx, my)| {
            if color_row.contains(mx, my) {
                Some(DisplayHit::ColorPill)
            } else if lines_row.contains(mx, my) {
                Some(DisplayHit::LinesPill)
            } else {
                None
            }
        });
        match hovered_sub {
            Some(target) => {
                let entered_ms = match self.hover_submenu {
                    Some((prev, t)) if prev == target => t,
                    _ => {
                        self.hover_submenu = Some((target, now));
                        now
                    }
                };
                if now - entered_ms >= 90.0 {
                    let wb = window.bounds();
                    let card_screen = Box4::new(
                        f32::from(wb.origin.x) + card_rect.x,
                        f32::from(wb.origin.y) + card_rect.y,
                        card_rect.w,
                        card_rect.h,
                    );
                    if target == DisplayHit::ColorPill && !color_open {
                        self.bridge.push_popover(PopoverAction::OpenColorPopover(
                            card_screen,
                            f32::from(wb.origin.y) + self.color_row_center_y,
                            false,
                        ));
                    } else if target == DisplayHit::LinesPill && !lines_open {
                        self.bridge.push_popover(PopoverAction::OpenLinesPopover(
                            card_screen,
                            f32::from(wb.origin.y) + self.lines_row_center_y,
                            false,
                        ));
                    }
                }
            }
            None => {
                self.hover_submenu = None;
            }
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
        }

        let fb_map = self.feedback.clone();
        let surf_a = self.host.motion.surface_alpha();
        let cont_a = self.host.motion.content_alpha();
        let theme_mode = snap.display.theme_mode;
        let light_panel = theme_mode == ThemeMode::Light;
        let panel_radius = snap.display.corner_radius.clamp(12.0, 22.0);
        let clear_transparent = self.host.clear_transparent;
        let accent_hex = snap.display.accent_hex;
        let font_label = format!("{}px", cfg.font_size.round() as i32);
        let color_name = color_preset_label(cfg.text_color);
        let lines_label = format!("{} 行", cfg.display_lines.clamp(1, 3));
        let dda_enabled = self.host.dda_window && snap.display.desktop_refraction;
        let animating = just_configured
            || self.host.motion.pending()
            || fb_pending
            || el_pending
            || !self.auto_scroll_spring.arrived()
            || self.pressed_hit.is_some()
            || self.panel_dragging
            || self.font_repeat.is_active()
            || self.hover_submenu.is_some_and(|(_, since)| now - since < 110.0);
        let dda_frame = self.host.prepare_and_schedule(
            window,
            cx,
            card_rect,
            16.0,
            dda_enabled,
            snap.display.panel_glass_preset,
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
                    this.bridge.mark_display_closed();
                    this.bridge.push_popover(PopoverAction::CloseColorPopover);
                    this.bridge.push_popover(PopoverAction::CloseLinesPopover);
                    this.bridge.push_popover(PopoverAction::CloseDisplayPopover);
                    window.remove_window();
                    cx.stop_propagation();
                }
            }))
            .on_scroll(cx.listener(move |this, ev: &ScrollEvent, _, cx| {
                let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
                if !font_row.contains(x, y) {
                    return;
                }
                let dy = match ev.delta {
                    ScrollDelta::Lines(p) => p.y,
                    ScrollDelta::Pixels(p) => f32::from(p.y) / 24.0,
                };
                if dy.abs() < 0.01 {
                    return;
                }
                let step = if win32_window::is_shift_down() { 6.0 } else { 2.0 };
                let dir = if dy > 0.0 { 1.0 } else { -1.0 };
                this.bridge.push_popover(PopoverAction::FontDelta(dir * step));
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
                        if matches!(h, DisplayHit::FontMinus | DisplayHit::FontPlus) {
                            let dir = if h == DisplayHit::FontPlus { 1 } else { -1 };
                            let now_ms = this.host.elapsed_ms();
                            this.font_repeat.begin(dir, now_ms, win32_window::is_shift_down());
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
                        this.font_repeat.cancel();
                        cx.notify();
                        return;
                    }
                    let Some(hit) = pressed else {
                        this.font_repeat.cancel();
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
                        DisplayHit::FontMinus => {
                            let step = this.font_repeat.finish_click(-1, win32_window::is_shift_down());
                            if step != 0 {
                                this.bridge.push_popover(PopoverAction::FontDelta(step as f32 * 4.0));
                            }
                        }
                        DisplayHit::FontPlus => {
                            let step = this.font_repeat.finish_click(1, win32_window::is_shift_down());
                            if step != 0 {
                                this.bridge.push_popover(PopoverAction::FontDelta(step as f32 * 4.0));
                            }
                        }
                        DisplayHit::AutoScroll => this.bridge.push_popover(PopoverAction::ToggleAutoScroll),
                        DisplayHit::LyricEngine => {
                            let cur = this.bridge.read_snapshot().display.lyric_engine;
                            let next = match cur {
                                crate::player::model::LyricEngine::Amll => {
                                    crate::player::model::LyricEngine::Classic
                                }
                                crate::player::model::LyricEngine::Classic => {
                                    crate::player::model::LyricEngine::Amll
                                }
                            };
                            this.bridge.push(DesktopCommand::SetLyricEngine(next));
                        }
                        DisplayHit::ColorPill => {
                            let row_cy = f32::from(wb.origin.y) + this.color_row_center_y;
                            this.bridge.push_popover(PopoverAction::OpenColorPopover(card_screen, row_cy, true));
                        }
                        DisplayHit::LinesPill => {
                            let row_cy = f32::from(wb.origin.y) + this.lines_row_center_y;
                            this.bridge.push_popover(PopoverAction::OpenLinesPopover(card_screen, row_cy, true));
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
                        let fb = |h: DisplayHit| fb_map.get(&h).copied().unwrap_or_default();
                        let text = |a: f32| chrome::text(a * cont_a);
                        crate::player::ui_v2::paint_sidecar_popover_backdrop(
                            window,
                            dda_frame,
                            card_rect,
                            8.0,
                            panel_radius,
                            theme_mode.to_ui(),
                            surf_a,
                            clear_transparent,
                        );

                        // 1. 字号大小
                        icons::paint(
                            window,
                            cx,
                            Icon::FontSize,
                            Box4::new(cx0 + 14.0, font_row.y + (font_row.h - 16.0) * 0.5, 16.0, 16.0),
                            text(0.55),
                        );
                        chrome::paint_text_vcentred(
                            window,
                            "字号大小",
                            cx0 + 38.0,
                            font_row.centre().1,
                            12.0,
                            500.0,
                            text(0.88),
                        );
                        chrome::paint_stepper(
                            window,
                            font_minus,
                            font_plus,
                            fb(DisplayHit::FontMinus),
                            fb(DisplayHit::FontPlus),
                            &font_label,
                            true,
                            cont_a,
                        );

                        // 2. 文字颜色 -> L3 DesktopColorPopover
                        let cf = fb(DisplayHit::ColorPill);
                        chrome::control_surface_alpha_radius(window, color_row, cf, color_open, cont_a, 13.5);
                        icons::paint(
                            window,
                            cx,
                            Icon::Palette,
                            Box4::new(cx0 + 14.0, color_row.y + (color_row.h - 16.0) * 0.5, 16.0, 16.0),
                            text(0.55 + 0.25 * cf.hover),
                        );
                        chrome::paint_text_vcentred(
                            window,
                            "文字颜色",
                            cx0 + 38.0,
                            color_row.centre().1,
                            12.0,
                            500.0,
                            text(0.88 + 0.08 * cf.hover),
                        );
                        let color_arrow = if color_side > 0 {
                            chrome::ChoiceArrow::Right
                        } else if color_side < 0 {
                            chrome::ChoiceArrow::Left
                        } else {
                            chrome::ChoiceArrow::Right
                        };
                        chrome::paint_choice_pill_with_arrow(
                            window,
                            color_pill,
                            &format!("    {}", color_name),
                            color_open,
                            color_arrow,
                            accent_hex,
                            cf,
                            cont_a,
                        );
                        chrome::fill_round(
                            window,
                            color_pill.x + 9.0,
                            color_pill.centre().1 - 4.5,
                            9.0,
                            9.0,
                            4.5,
                            Hsla::from(rgb(cfg.text_color)).opacity(cont_a),
                        );
                        chrome::stroke_round(
                            window,
                            color_pill.x + 9.0,
                            color_pill.centre().1 - 4.5,
                            9.0,
                            9.0,
                            4.5,
                            0.75,
                            chrome::themed_border(0.32 * cont_a),
                        );

                        // 3. 显示行数 -> L3 DesktopLinesPopover
                        let lf = fb(DisplayHit::LinesPill);
                        chrome::paint_menu_row(
                            window,
                            lines_row,
                            "显示行数",
                            lf,
                            accent_hex,
                            cont_a,
                            chrome::MenuRowStyle {
                                radius: 13.5,
                                icon_size: 16.0,
                                icon_inset: cx0 + 14.0 - lines_row.x,
                                label_inset: cx0 + 38.0 - lines_row.x,
                                selected: lines_open,
                                ..Default::default()
                            },
                            |window, icon_r, icon_col| {
                                icons::paint(window, cx, Icon::List, icon_r, icon_col);
                            },
                        );
                        let lines_arrow = if lines_side < 0 {
                            chrome::ChoiceArrow::Left
                        } else {
                            chrome::ChoiceArrow::Right
                        };
                        chrome::paint_choice_pill_with_arrow(
                            window,
                            lines_pill,
                            &lines_label,
                            lines_open,
                            lines_arrow,
                            accent_hex,
                            lf,
                            cont_a,
                        );

                        // 4. 长句滚动
                        let sf = fb(DisplayHit::AutoScroll);
                        chrome::paint_menu_row(
                            window,
                            scroll_row,
                            "长句滚动",
                            sf,
                            accent_hex,
                            cont_a,
                            chrome::MenuRowStyle {
                                radius: 13.5,
                                icon_size: 16.0,
                                icon_inset: cx0 + 14.0 - scroll_row.x,
                                label_inset: cx0 + 38.0 - scroll_row.x,
                                ..Default::default()
                            },
                            |window, icon_r, icon_col| {
                                icons::paint(window, cx, Icon::Lyrics, icon_r, icon_col);
                            },
                        );
                        chrome::paint_switch_with_accent(
                            window,
                            scroll_track.x,
                            scroll_track.y,
                            scroll_track.w,
                            scroll_track.h,
                            cfg.auto_scroll,
                            scroll_frac,
                            sf,
                            accent_hex,
                            cont_a,
                        );

                        // 5. 歌词渲染引擎（全局联动切换：经典 / 新引擎）
                        let ef = fb(DisplayHit::LyricEngine);
                        chrome::paint_menu_row(
                            window,
                            engine_row,
                            "渲染引擎",
                            ef,
                            accent_hex,
                            cont_a,
                            chrome::MenuRowStyle {
                                radius: 13.5,
                                icon_size: 16.0,
                                icon_inset: cx0 + 14.0 - engine_row.x,
                                label_inset: cx0 + 38.0 - engine_row.x,
                                ..Default::default()
                            },
                            |window, icon_r, icon_col| {
                                icons::paint(window, cx, Icon::Settings, icon_r, icon_col);
                            },
                        );
                        let engine_label = if is_amll_engine { "新引擎" } else { "经典" };
                        chrome::control_surface_alpha_radius(
                            window,
                            engine_pill,
                            ef,
                            is_amll_engine,
                            cont_a,
                            12.0,
                        );
                        chrome::paint_text_box_centred(
                            window,
                            engine_label,
                            engine_pill,
                            11.5,
                            500.0,
                            text(if is_amll_engine { 0.94 } else { 0.78 }),
                        );
                        });
                    },
                )
                .size_full(),
            )
            .into_any_element()
    }
}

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
    current_value: fn(&DesktopLyricsConfig) -> T,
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
        current_value: fn(&DesktopLyricsConfig) -> T,
        select_action: fn(T) -> PopoverAction,
        close_action: PopoverAction,
        mark_closed: fn(&SharedDesktopBridge),
    ) -> Self {
        let snap = bridge.read_snapshot();
        let host = crate::player::ui_v2::SidecarPopoverHost::new(
            snap.display.desktop_refraction,
            snap.display.theme_mode == ThemeMode::LiquidGlass,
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
            self.bridge.push_popover(PopoverAction::DismissCascadeIfInactive);
            window.remove_window();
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

        let (pad_x, pad_top, pad_bot) = if self.host.dda_window {
            (
                crate::player::ui_v2::OVERLAY_PAD_X,
                crate::player::ui_v2::OVERLAY_PAD_TOP,
                crate::player::ui_v2::OVERLAY_PAD_BOT,
            )
        } else {
            (POPOVER_ELASTIC_PAD, POPOVER_ELASTIC_PAD, POPOVER_ELASTIC_PAD)
        };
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
        let panel_radius = snap.display.corner_radius.clamp(12.0, 22.0);
        let clear_transparent = self.host.clear_transparent;
        let accent_hex = snap.display.accent_hex;
        let cur_val = (self.current_value)(&cfg);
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
            16.0,
            dda_enabled,
            snap.display.panel_glass_preset,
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
                    this.bridge.push_popover(this.close_action.clone());
                    window.remove_window();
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
                            this.bridge.push_popover((this.select_action)(v));
                            (this.mark_closed)(&this.bridge);
                            window.remove_window();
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
                                panel_radius,
                                theme_mode.to_ui(),
                                surf_a,
                                clear_transparent,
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
                                        radius: 10.0,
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
    DesktopChoicePopover<DesktopOrientation, 2>;
pub(in crate::player::desktop_lyrics) type DesktopLinesPopover = DesktopChoicePopover<u8, 3>;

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
            ],
            64.0,
            |cfg| cfg.orientation,
            PopoverAction::SetOrientation,
            PopoverAction::CloseOrientPopover,
            SharedDesktopBridge::mark_orient_closed,
        )
    }
}

impl DesktopLinesPopover {
    pub(in crate::player::desktop_lyrics) fn new(
        bridge: Arc<SharedDesktopBridge>,
        cx: &mut Context<Self>,
    ) -> Self {
        Self::create(
            bridge,
            cx,
            [(1, "1 行"), (2, "2 行"), (3, "3 行")],
            80.0,
            |cfg| cfg.display_lines.clamp(1, 3),
            PopoverAction::SetDisplayLines,
            PopoverAction::CloseLinesPopover,
            SharedDesktopBridge::mark_lines_closed,
        )
    }
}

