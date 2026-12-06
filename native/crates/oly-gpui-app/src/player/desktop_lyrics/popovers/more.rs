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
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::player::desktop_lyrics) enum PaletteDrag {
    Sv,
    Hue,
}

/// Level 1 independent Liquid Glass menu for Desktop Lyrics.
pub(in crate::player::desktop_lyrics) struct DesktopMorePopover {
    bridge: Arc<SharedDesktopBridge>,
    focus: gpui_kit::FocusHandle,
    motion: PanelMotion,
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
    was_active: bool,
    configured: bool,
    cursor: Option<(f32, f32)>,
    hits: Vec<(MoreHit, Box4)>,
    dda_window: bool,
    clear_transparent: bool,
    dda_glass: crate::player::ui_v2::SidecarDdaGlass,
    started: Instant,
    last_ms: f64,
}

impl DesktopMorePopover {
    pub(in crate::player::desktop_lyrics) fn new(
        bridge: Arc<SharedDesktopBridge>,
        cx: &mut Context<Self>,
    ) -> Self {
        let snap = bridge.read_snapshot();
        let dda_window = snap.display.desktop_refraction;
        let clear_transparent = !dda_window && snap.display.theme_mode == ThemeMode::LiquidGlass;
        Self {
            bridge,
            focus: cx.focus_handle(),
            motion: PanelMotion::default(),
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
            was_active: false,
            configured: false,
            cursor: None,
            hits: Vec::new(),
            dda_window,
            clear_transparent,
            dda_glass: crate::player::ui_v2::SidecarDdaGlass::default(),
            started: Instant::now(),
            last_ms: 0.0,
        }
    }
}

impl Render for DesktopMorePopover {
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
        let orient_open = self.bridge.orient_popover_open.load(Ordering::SeqCst);
        let child_open = orient_open
            || self.bridge.display_popover_open.load(Ordering::SeqCst)
            || self.bridge.color_popover_open.load(Ordering::SeqCst)
            || self.bridge.lines_popover_open.load(Ordering::SeqCst);
        let display_open = self.bridge.display_popover_open.load(Ordering::SeqCst);
        if window.is_window_active() {
            self.was_active = true;
        } else if self.was_active && !self.panel_dragging && !child_open {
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
            if let Some((cx_p, cy_p)) = win32_window::cursor_screen_pos() {
                let sf = window.scale_factor().max(0.5);
                let wb = window.bounds();
                let lx = (cx_p as f32 / sf) - f32::from(wb.origin.x);
                let ly = (cy_p as f32 / sf) - f32::from(wb.origin.y);
                self.cursor = Some((lx, ly));
                self.press_gesture.update(lx, ly);
            }
        }

        let now = self.started.elapsed().as_secs_f64() * 1000.0;
        let dt = (now - self.last_ms).clamp(1.0, 80.0);
        self.last_ms = now;
        self.motion.step(true, dt);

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
        let (pad_x, pad_top, pad_bot) = if self.dda_window {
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

        // Hover-triggered cascading submenu for 显示方向; 显示样式 requires manual click.
        let hovered_sub = self.cursor.and_then(|(mx, my)| {
            if orient_row.contains(mx, my) {
                Some(MoreHit::OrientRow)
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
        let surf_a = self.motion.surface_alpha();
        let cont_a = self.motion.content_alpha();
        let theme_mode = snap.display.theme_mode;
        let light_panel = theme_mode == ThemeMode::Light;
        let panel_radius = snap.display.corner_radius.clamp(12.0, 22.0);
        let clear_transparent = self.clear_transparent;
        let accent_hex = snap.display.accent_hex;
        let sync_label = if snap.sync_offset_ms == 0 {
            "0ms".into()
        } else if snap.sync_offset_ms > 0 {
            format!("+{}ms", snap.sync_offset_ms)
        } else {
            format!("{}ms", snap.sync_offset_ms)
        };
        let dda_enabled = self.dda_window && snap.display.desktop_refraction;
        let dda_frame = self.dda_glass.prepare_popover(
            window,
            dda_enabled,
            card_rect,
            16.0,
            snap.display.panel_glass_preset,
            theme_mode.to_ui(),
            surf_a,
        );
        let animating = just_configured
            || self.motion.pending()
            || fb_pending
            || el_pending
            || self.pressed_hit.is_some()
            || self.panel_dragging
            || self.sync_repeat.is_active()
            || self.hover_submenu.is_some_and(|(_, since)| now - since < 110.0);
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

        div()
            .size_full()
            .track_focus(&self.focus)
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
                            let now_ms = this.started.elapsed().as_secs_f64() * 1000.0;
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

                        if let Some(frame) = dda_frame {
                            crate::player::ui_v2::paint_sidecar_dda_glass(window, frame);
                        } else {
                            crate::player::ui_v2::paint_popover_fallback(
                                window,
                                card_rect,
                                8.0,
                                panel_radius,
                                theme_mode.to_ui(),
                                surf_a,
                                clear_transparent,
                            );
                        }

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
    focus: gpui_kit::FocusHandle,
    motion: PanelMotion,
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
    was_active: bool,
    configured: bool,
    cursor: Option<(f32, f32)>,
    hits: Vec<(DisplayHit, Box4)>,
    dda_window: bool,
    clear_transparent: bool,
    dda_glass: crate::player::ui_v2::SidecarDdaGlass,
    started: Instant,
    last_ms: f64,
}

impl DesktopDisplayPopover {
    pub(in crate::player::desktop_lyrics) fn new(
        bridge: Arc<SharedDesktopBridge>,
        cx: &mut Context<Self>,
    ) -> Self {
        let cfg = bridge.read_cfg();
        let snap = bridge.read_snapshot();
        let dda_window = snap.display.desktop_refraction;
        let clear_transparent = !dda_window && snap.display.theme_mode == ThemeMode::LiquidGlass;
        Self {
            bridge,
            focus: cx.focus_handle(),
            motion: PanelMotion::default(),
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
            was_active: false,
            configured: false,
            cursor: None,
            hits: Vec::new(),
            dda_window,
            clear_transparent,
            dda_glass: crate::player::ui_v2::SidecarDdaGlass::default(),
            started: Instant::now(),
            last_ms: 0.0,
        }
    }
}

impl Render for DesktopDisplayPopover {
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
        let color_side = self.bridge.color_popover_side.load(Ordering::SeqCst);
        let color_open = color_side != 0 || self.bridge.color_popover_open.load(Ordering::SeqCst);
        let lines_side = self.bridge.lines_popover_side.load(Ordering::SeqCst);
        let lines_open = lines_side != 0 || self.bridge.lines_popover_open.load(Ordering::SeqCst);
        if window.is_window_active() {
            self.was_active = true;
        } else if self.was_active && !self.panel_dragging && !color_open && !lines_open {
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
            if let Some((cx_p, cy_p)) = win32_window::cursor_screen_pos() {
                let sf = window.scale_factor().max(0.5);
                let wb = window.bounds();
                let lx = (cx_p as f32 / sf) - f32::from(wb.origin.x);
                let ly = (cy_p as f32 / sf) - f32::from(wb.origin.y);
                self.cursor = Some((lx, ly));
                self.press_gesture.update(lx, ly);
            }
        }

        let now = self.started.elapsed().as_secs_f64() * 1000.0;
        let dt = (now - self.last_ms).clamp(1.0, 80.0);
        self.last_ms = now;
        self.motion.step(true, dt);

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
        let (pad_x, pad_top, pad_bot) = if self.dda_window {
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
        ];
        self.hits = hits.clone();

        // Hover-triggered cascading L3 submenus for 文字颜色 and 显示行数.
        let hovered_sub = self.cursor.and_then(|(mx, my)| {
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
        let surf_a = self.motion.surface_alpha();
        let cont_a = self.motion.content_alpha();
        let theme_mode = snap.display.theme_mode;
        let light_panel = theme_mode == ThemeMode::Light;
        let panel_radius = snap.display.corner_radius.clamp(12.0, 22.0);
        let clear_transparent = self.clear_transparent;
        let accent_hex = snap.display.accent_hex;
        let font_label = format!("{}px", cfg.font_size.round() as i32);
        let color_name = color_preset_label(cfg.text_color);
        let lines_label = format!("{} 行", cfg.display_lines.clamp(1, 3));
        let dda_enabled = self.dda_window && snap.display.desktop_refraction;
        let dda_frame = self.dda_glass.prepare_popover(
            window,
            dda_enabled,
            card_rect,
            16.0,
            snap.display.panel_glass_preset,
            theme_mode.to_ui(),
            surf_a,
        );
        let animating = just_configured
            || self.motion.pending()
            || fb_pending
            || el_pending
            || !self.auto_scroll_spring.arrived()
            || self.pressed_hit.is_some()
            || self.panel_dragging
            || self.font_repeat.is_active()
            || self.hover_submenu.is_some_and(|(_, since)| now - since < 110.0);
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

        div()
            .size_full()
            .track_focus(&self.focus)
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
                            let now_ms = this.started.elapsed().as_secs_f64() * 1000.0;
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
                        if let Some(frame) = dda_frame {
                            crate::player::ui_v2::paint_sidecar_dda_glass(window, frame);
                        } else {
                            crate::player::ui_v2::paint_popover_fallback(
                                window,
                                card_rect,
                                8.0,
                                panel_radius,
                                theme_mode.to_ui(),
                                surf_a,
                                clear_transparent,
                            );
                        }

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
                        });
                    },
                )
                .size_full(),
            )
            .into_any_element()
    }
}

/// Level 3 side Liquid Glass list for Display Lines (`1 行` / `2 行` / `3 行`).
/// Level 2 side popover for selecting Desktop Lyrics orientation (横排 / 竖排).
pub(in crate::player::desktop_lyrics) struct DesktopOrientPopover {
    bridge: Arc<SharedDesktopBridge>,
    focus: gpui_kit::FocusHandle,
    motion: PanelMotion,
    feedback: [Feedback; 2],
    press_gesture: PressGesture,
    pressed_orient: Option<DesktopOrientation>,
    panel_dragging: bool,
    card_rect: Box4,
    was_active: bool,
    configured: bool,
    cursor: Option<(f32, f32)>,
    hits: [(DesktopOrientation, Box4); 2],
    dda_window: bool,
    clear_transparent: bool,
    dda_glass: crate::player::ui_v2::SidecarDdaGlass,
    started: Instant,
    last_ms: f64,
}

impl DesktopOrientPopover {
    pub(in crate::player::desktop_lyrics) fn new(
        bridge: Arc<SharedDesktopBridge>,
        cx: &mut Context<Self>,
    ) -> Self {
        let snap = bridge.read_snapshot();
        let dda_window = snap.display.desktop_refraction;
        let clear_transparent = !dda_window && snap.display.theme_mode == ThemeMode::LiquidGlass;
        Self {
            bridge,
            focus: cx.focus_handle(),
            motion: PanelMotion::default(),
            feedback: [Feedback::default(); 2],
            press_gesture: PressGesture::default(),
            pressed_orient: None,
            panel_dragging: false,
            card_rect: Box4::default(),
            was_active: false,
            configured: false,
            cursor: None,
            hits: [
                (DesktopOrientation::Horizontal, Box4::default()),
                (DesktopOrientation::Vertical, Box4::default()),
            ],
            dda_window,
            clear_transparent,
            dda_glass: crate::player::ui_v2::SidecarDdaGlass::default(),
            started: Instant::now(),
            last_ms: 0.0,
        }
    }
}

impl Render for DesktopOrientPopover {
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
        } else if self.was_active && !self.panel_dragging {
            self.bridge.mark_orient_closed();
            self.bridge.push_popover(PopoverAction::DismissCascadeIfInactive);
            window.remove_window();
            return div().into_any_element();
        }
        if !win32_window::is_left_mouse_down() {
            if self.pressed_orient.is_some() || self.panel_dragging {
                self.pressed_orient = None;
                self.panel_dragging = false;
                self.press_gesture.cancel();
            }
        } else if self.panel_dragging || self.pressed_orient.is_some() {
            if let Some((cx_p, cy_p)) = win32_window::cursor_screen_pos() {
                let sf = window.scale_factor().max(0.5);
                let wb = window.bounds();
                let lx = (cx_p as f32 / sf) - f32::from(wb.origin.x);
                let ly = (cy_p as f32 / sf) - f32::from(wb.origin.y);
                self.cursor = Some((lx, ly));
                self.press_gesture.update(lx, ly);
            }
        }

        let now = self.started.elapsed().as_secs_f64() * 1000.0;
        let dt = (now - self.last_ms).clamp(1.0, 80.0);
        self.last_ms = now;
        self.motion.step(true, dt);

        let cfg = self.bridge.read_cfg();
        let snap = self.bridge.read_snapshot();
        let vp = window.viewport_size();
        let win_w = f32::from(vp.width).max(1.0);
        let win_h = f32::from(vp.height).max(1.0);

        let (pad_x, pad_top, pad_bot) = if self.dda_window {
            (
                crate::player::ui_v2::OVERLAY_PAD_X,
                crate::player::ui_v2::OVERLAY_PAD_TOP,
                crate::player::ui_v2::OVERLAY_PAD_BOT,
            )
        } else {
            (POPOVER_ELASTIC_PAD, POPOVER_ELASTIC_PAD, POPOVER_ELASTIC_PAD)
        };
        let card_w = (win_w - pad_x * 2.0).max(80.0);
        let card_h = (win_h - pad_top - pad_bot).max(64.0);
        let cx0 = pad_x;
        let cy0 = pad_top;
        let card_rect = Box4::new(cx0, cy0, card_w, card_h);
        self.card_rect = card_rect;

        let hits = [
            (
                DesktopOrientation::Horizontal,
                Box4::new(cx0 + 6.0, cy0 + 8.0, (card_w - 12.0).max(40.0), 30.0),
            ),
            (
                DesktopOrientation::Vertical,
                Box4::new(cx0 + 6.0, cy0 + 40.0, (card_w - 12.0).max(40.0), 30.0),
            ),
        ];
        self.hits = hits;

        let mut fb_pending = false;
        for (idx, &(orient, rect)) in hits.iter().enumerate() {
            let hot = self.cursor.is_some_and(|(mx, my)| rect.contains(mx, my));
            let held = self.pressed_orient == Some(orient);
            fb_pending |= self.feedback[idx].step(hot, held, dt);
        }

        let fb_arr = self.feedback;
        let surf_a = self.motion.surface_alpha();
        let cont_a = self.motion.content_alpha();
        let theme_mode = snap.display.theme_mode;
        let light_panel = theme_mode == ThemeMode::Light;
        let panel_radius = snap.display.corner_radius.clamp(12.0, 22.0);
        let clear_transparent = self.clear_transparent;
        let accent_hex = snap.display.accent_hex;
        let cur_orient = cfg.orientation;
        let dda_enabled = self.dda_window && snap.display.desktop_refraction;
        let dda_frame = self.dda_glass.prepare_popover(
            window,
            dda_enabled,
            card_rect,
            16.0,
            snap.display.panel_glass_preset,
            theme_mode.to_ui(),
            surf_a,
        );
        let animating = just_configured
            || self.motion.pending()
            || fb_pending
            || self.pressed_orient.is_some()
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

        div()
            .size_full()
            .track_focus(&self.focus)
            .bg(gpui_kit::transparent_black())
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key.as_str() == "escape" {
                    this.bridge.mark_orient_closed();
                    this.bridge.push_popover(PopoverAction::CloseOrientPopover);
                    window.remove_window();
                    cx.stop_propagation();
                }
            }))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
                this.cursor = Some((x, y));
                if this.pressed_orient.is_some() || this.panel_dragging {
                    this.press_gesture.update(x, y);
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
                    let hit = this.hits.iter().find(|(_, r)| r.contains(x, y)).map(|(o, _)| *o);
                    this.press_gesture.begin(x, y);
                    if let Some(o) = hit {
                        this.pressed_orient = Some(o);
                        this.panel_dragging = false;
                    } else if this.card_rect.contains(x, y) {
                        this.pressed_orient = None;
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
                    let pressed = this.pressed_orient.take();
                    let cur = this.hits.iter().find(|(_, r)| r.contains(x, y)).map(|(o, _)| *o);
                    let same = pressed.is_some() && cur == pressed;
                    if this.press_gesture.release(same) {
                        if let Some(o) = pressed {
                            this.bridge.push_popover(PopoverAction::SetOrientation(o));
                            this.bridge.mark_orient_closed();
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
                        let _ = (light_panel, surf_a);
                        chrome::with_theme_mode(theme_mode.to_ui(), || {
                            if let Some(frame) = dda_frame {
                                crate::player::ui_v2::paint_sidecar_dda_glass(window, frame);
                            } else {
                                crate::player::ui_v2::paint_popover_fallback(
                                    window,
                                    card_rect,
                                    8.0,
                                    panel_radius,
                                    theme_mode.to_ui(),
                                    surf_a,
                                    clear_transparent,
                                );
                            }
                            for (idx, &(orient, r)) in hits.iter().enumerate() {
                                let selected = orient == cur_orient;
                                let label = match orient {
                                    DesktopOrientation::Horizontal => "横排",
                                    DesktopOrientation::Vertical => "竖排",
                                };
                                chrome::paint_menu_row(
                                    window,
                                    r,
                                    label,
                                    fb_arr[idx],
                                    accent_hex,
                                    cont_a,
                                    chrome::MenuRowStyle {
                                        radius: 10.0,
                                        icon_size: 0.0,
                                        label_inset: 12.0,
                                        selected: false,
                                        trailing: if selected {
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

pub(in crate::player::desktop_lyrics) struct DesktopLinesPopover {
    bridge: Arc<SharedDesktopBridge>,
    focus: gpui_kit::FocusHandle,
    motion: PanelMotion,
    feedback: [Feedback; 3],
    press_gesture: PressGesture,
    pressed_line: Option<u8>,
    panel_dragging: bool,
    card_rect: Box4,
    was_active: bool,
    configured: bool,
    cursor: Option<(f32, f32)>,
    hits: [(u8, Box4); 3],
    dda_window: bool,
    clear_transparent: bool,
    dda_glass: crate::player::ui_v2::SidecarDdaGlass,
    started: Instant,
    last_ms: f64,
}

impl DesktopLinesPopover {
    pub(in crate::player::desktop_lyrics) fn new(
        bridge: Arc<SharedDesktopBridge>,
        cx: &mut Context<Self>,
    ) -> Self {
        let snap = bridge.read_snapshot();
        let dda_window = snap.display.desktop_refraction;
        let clear_transparent = !dda_window && snap.display.theme_mode == ThemeMode::LiquidGlass;
        Self {
            bridge,
            focus: cx.focus_handle(),
            motion: PanelMotion::default(),
            feedback: [Feedback::default(); 3],
            press_gesture: PressGesture::default(),
            pressed_line: None,
            panel_dragging: false,
            card_rect: Box4::default(),
            was_active: false,
            configured: false,
            cursor: None,
            hits: [(1, Box4::default()), (2, Box4::default()), (3, Box4::default())],
            dda_window,
            clear_transparent,
            dda_glass: crate::player::ui_v2::SidecarDdaGlass::default(),
            started: Instant::now(),
            last_ms: 0.0,
        }
    }
}

impl Render for DesktopLinesPopover {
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
        } else if self.was_active && !self.panel_dragging {
            self.bridge.mark_lines_closed();
            self.bridge.push_popover(PopoverAction::DismissCascadeIfInactive);
            window.remove_window();
            return div().into_any_element();
        }
        if !win32_window::is_left_mouse_down() {
            if self.pressed_line.is_some() || self.panel_dragging {
                self.pressed_line = None;
                self.panel_dragging = false;
                self.press_gesture.cancel();
            }
        } else if self.panel_dragging || self.pressed_line.is_some() {
            if let Some((cx_p, cy_p)) = win32_window::cursor_screen_pos() {
                let sf = window.scale_factor().max(0.5);
                let wb = window.bounds();
                let lx = (cx_p as f32 / sf) - f32::from(wb.origin.x);
                let ly = (cy_p as f32 / sf) - f32::from(wb.origin.y);
                self.cursor = Some((lx, ly));
                self.press_gesture.update(lx, ly);
            }
        }

        let now = self.started.elapsed().as_secs_f64() * 1000.0;
        let dt = (now - self.last_ms).clamp(1.0, 80.0);
        self.last_ms = now;
        self.motion.step(true, dt);

        let cfg = self.bridge.read_cfg();
        let snap = self.bridge.read_snapshot();
        let vp = window.viewport_size();
        let win_w = f32::from(vp.width).max(1.0);
        let win_h = f32::from(vp.height).max(1.0);

        let (pad_x, pad_top, pad_bot) = if self.dda_window {
            (
                crate::player::ui_v2::OVERLAY_PAD_X,
                crate::player::ui_v2::OVERLAY_PAD_TOP,
                crate::player::ui_v2::OVERLAY_PAD_BOT,
            )
        } else {
            (POPOVER_ELASTIC_PAD, POPOVER_ELASTIC_PAD, POPOVER_ELASTIC_PAD)
        };
        let card_w = (win_w - pad_x * 2.0).max(80.0);
        let card_h = (win_h - pad_top - pad_bot).max(80.0);
        let cx0 = pad_x;
        let cy0 = pad_top;
        let card_rect = Box4::new(cx0, cy0, card_w, card_h);
        self.card_rect = card_rect;

        let hits: [(u8, Box4); 3] = std::array::from_fn(|idx| {
            let n = (idx + 1) as u8;
            (n, Box4::new(cx0 + 6.0, cy0 + 8.0 + idx as f32 * 32.0, (card_w - 12.0).max(40.0), 30.0))
        });
        self.hits = hits;

        let mut fb_pending = false;
        for (idx, &(n, rect)) in hits.iter().enumerate() {
            let hot = self.cursor.is_some_and(|(mx, my)| rect.contains(mx, my));
            let held = self.pressed_line == Some(n);
            fb_pending |= self.feedback[idx].step(hot, held, dt);
        }

        let fb_arr = self.feedback;
        let surf_a = self.motion.surface_alpha();
        let cont_a = self.motion.content_alpha();
        let theme_mode = snap.display.theme_mode;
        let light_panel = theme_mode == ThemeMode::Light;
        let panel_radius = snap.display.corner_radius.clamp(12.0, 22.0);
        let clear_transparent = self.clear_transparent;
        let accent_hex = snap.display.accent_hex;
        let cur_lines = cfg.display_lines.clamp(1, 3);
        let dda_enabled = self.dda_window && snap.display.desktop_refraction;
        let dda_frame = self.dda_glass.prepare_popover(
            window,
            dda_enabled,
            card_rect,
            16.0,
            snap.display.panel_glass_preset,
            theme_mode.to_ui(),
            surf_a,
        );
        let animating = just_configured
            || self.motion.pending()
            || fb_pending
            || self.pressed_line.is_some()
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

        div()
            .size_full()
            .track_focus(&self.focus)
            .bg(gpui_kit::transparent_black())
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key.as_str() == "escape" {
                    this.bridge.mark_lines_closed();
                    this.bridge.push_popover(PopoverAction::CloseLinesPopover);
                    window.remove_window();
                    cx.stop_propagation();
                }
            }))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
                this.cursor = Some((x, y));
                if this.pressed_line.is_some() || this.panel_dragging {
                    this.press_gesture.update(x, y);
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
                    let hit = this.hits.iter().find(|(_, r)| r.contains(x, y)).map(|(n, _)| *n);
                    this.press_gesture.begin(x, y);
                    if let Some(n) = hit {
                        this.pressed_line = Some(n);
                        this.panel_dragging = false;
                    } else if this.card_rect.contains(x, y) {
                        this.pressed_line = None;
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
                    let pressed = this.pressed_line.take();
                    let cur = this.hits.iter().find(|(_, r)| r.contains(x, y)).map(|(n, _)| *n);
                    let same = pressed.is_some() && cur == pressed;
                    if this.press_gesture.release(same) {
                        if let Some(n) = pressed {
                            this.bridge.push_popover(PopoverAction::SetDisplayLines(n));
                            this.bridge.mark_lines_closed();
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
                        let _ = (light_panel, surf_a);
                        chrome::with_theme_mode(theme_mode.to_ui(), || {
                            if let Some(frame) = dda_frame {
                                crate::player::ui_v2::paint_sidecar_dda_glass(window, frame);
                            } else {
                                crate::player::ui_v2::paint_popover_fallback(
                                    window,
                                    card_rect,
                                    8.0,
                                    panel_radius,
                                    theme_mode.to_ui(),
                                    surf_a,
                                    clear_transparent,
                                );
                            }
                            for (idx, &(n, r)) in hits.iter().enumerate() {
                                let selected = n == cur_lines;
                                let label = format!("{n} 行");
                                chrome::paint_menu_row(
                                    window,
                                    r,
                                    &label,
                                    fb_arr[idx],
                                    accent_hex,
                                    cont_a,
                                    chrome::MenuRowStyle {
                                        radius: 10.0,
                                        icon_size: 0.0,
                                        label_inset: 12.0,
                                        selected: false,
                                        trailing: if selected {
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

