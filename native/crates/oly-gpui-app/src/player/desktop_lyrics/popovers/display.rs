use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum DisplayHit {
    FontMinus,
    FontPlus,
    ColorPill,
    LinesSeg,
    AutoScroll,
}

/// Level 2 side Liquid Glass submenu: 字号大小 / 文字颜色 / 显示行数 / 长句滚动.
pub(in crate::player::desktop_lyrics) struct DesktopDisplayPopover {
    bridge: Arc<SharedDesktopBridge>,
    host: crate::player::ui_v2::SidecarPopoverHost,
    auto_scroll_spring: oly_ui::spring::Spring,
    lines_lens: chrome::SegmentedLens,
    lines_track: Box4,
    feedback: HashMap<DisplayHit, Feedback>,
    elastics: HashMap<DisplayHit, Elastic>,
    press_gesture: PressGesture,
    pressed_hit: Option<DisplayHit>,
    font_repeat: oly_ui::interaction::StepperRepeat,
    panel_dragging: bool,
    card_rect: Box4,
    color_row_center_y: f32,
    hover_gate: crate::player::ui_v2::HoverSubmenuGate<DisplayHit>,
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
        let host = crate::player::ui_v2::SidecarPopoverHost::new_child(
            snap.display.desktop_refraction,
            cx.focus_handle(),
        );
        Self {
            bridge,
            host,
            auto_scroll_spring: state_icon_spring(if cfg.auto_scroll { 1.0 } else { 0.0 }),
            lines_lens: chrome::SegmentedLens::default(),
            lines_track: Box4::default(),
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
            hover_gate: crate::player::ui_v2::HoverSubmenuGate::default(),
            cursor: None,
            hits: Vec::new(),
        }
    }
}

impl Render for DesktopDisplayPopover {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let color_side = self.bridge.color_popover_side.load(Ordering::SeqCst);
        let color_open = color_side != 0 || self.bridge.color_popover_open.load(Ordering::SeqCst);
        let (just_configured, _should_close) = self.host.step_window(window, cx, true);
        if just_configured {
            self.hover_gate = crate::player::ui_v2::HoverSubmenuGate::default();
            self.cursor = None;
        }
        if self.host.check_cascade_blur(window, !self.panel_dragging) {
            self.bridge.dispatch_popover(PopoverAction::DismissCascadeIfInactive, window, cx);
        }
        if !win32_window::is_left_mouse_down() {
            if self.pressed_hit.is_some() || self.panel_dragging {
                self.pressed_hit = None;
                self.lines_lens.end_drag();
                self.font_repeat.cancel();
                self.panel_dragging = false;
                self.press_gesture.cancel();
            }
        } else if self.panel_dragging || self.pressed_hit.is_some() {
            if let Some((lx, ly)) = win32_window::cursor_in_window_logical(window) {
                self.cursor = Some((lx, ly));
                self.press_gesture.update(lx, ly);
                if self.pressed_hit == Some(DisplayHit::LinesSeg) {
                    self.lines_lens
                        .update_drag(lx, self.lines_track.x, self.lines_track.w, 3, 2.0);
                }
            }
        }

        let (now, dt) = self.host.step_motion(80.0);

        let step = crate::player::ui_v2::step_held_repeat(
            &mut self.font_repeat,
            matches!(self.pressed_hit, Some(DisplayHit::FontMinus | DisplayHit::FontPlus)),
            now,
        );
        if step != 0 {
            self.bridge.push_popover(PopoverAction::FontDelta(step as f32 * 4.0));
        }

        let cfg = self.bridge.read_cfg();
        let snap = self.bridge.read_snapshot();
        let vp = window.viewport_size();
        let win_w = f32::from(vp.width).max(1.0);
        let win_h = f32::from(vp.height).max(1.0);

        let raw_delta = self.press_gesture.delta();
        let (pad_x, pad_top, pad_bot) = self.host.card_padding(POPOVER_ELASTIC_PAD);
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
        let lines_seg = Box4::new(cx0 + card_w - 118.0, lines_row.y + (row_h - 26.0) * 0.5, 110.0, 26.0);
        self.lines_track = lines_seg;
        let scroll_row = Box4::new(row_x, cy0 + 116.0, row_w, row_h);
        let scroll_track = Box4::new(cx0 + card_w - 46.0, scroll_row.centre().1 - 10.0, 36.0, 20.0);
        let cur_lines = cfg.display_lines.clamp(1, 3);
        let lines_active_slot = (cur_lines - 1) as usize;
        let lines_cell_w = lines_seg.w / 3.0;
        let lines_pad = 2.0_f32;
        let lines_slot_w = (lines_cell_w - 2.0 * lines_pad).max(16.0);
        let lines_slot_x = lines_pad + lines_active_slot as f32 * lines_cell_w;
        let lines_held = self.pressed_hit == Some(DisplayHit::LinesSeg);
        self.lines_lens.step(lines_slot_x, lines_slot_w, lines_held, dt);
        self.auto_scroll_spring
            .set_target_position(if cfg.auto_scroll { 1.0 } else { 0.0 });
        self.auto_scroll_spring.update(dt / 1000.0);
        let scroll_frac = self.auto_scroll_spring.position().clamp(0.0, 1.0) as f32;

        let hits = vec![
            (DisplayHit::FontMinus, font_minus),
            (DisplayHit::FontPlus, font_plus),
            (DisplayHit::ColorPill, color_pill),
            (DisplayHit::LinesSeg, lines_seg),
            (DisplayHit::AutoScroll, scroll_row),
        ];
        self.hits = hits.clone();

        // Hover-triggered cascading color palette only via inner color_pill.
        let live_disp_cursor = win32_window::cursor_in_window_logical(window);
        let hovered_sub = live_disp_cursor
            .and_then(|(mx, my)| color_pill.contains(mx, my).then_some(DisplayHit::ColorPill));
        let open_sub = color_open.then_some(DisplayHit::ColorPill);
        let cursor_in_parent = live_disp_cursor.is_some_and(|(mx, my)| card_rect.contains(mx, my));
        let (gate_act, gate_pending) =
            self.hover_gate
                .step(hovered_sub, open_sub, cursor_in_parent, now);
        match gate_act {
            crate::player::ui_v2::HoverSubmenuAction::Open(_) => {
                let wb = window.bounds();
                let card_screen = Box4::new(
                    f32::from(wb.origin.x) + card_rect.x,
                    f32::from(wb.origin.y) + card_rect.y,
                    card_rect.w,
                    card_rect.h,
                );
                self.bridge.dispatch_popover(
                    PopoverAction::OpenColorPopover(
                        card_screen,
                        f32::from(wb.origin.y) + self.color_row_center_y,
                        false,
                    ),
                    window,
                    cx,
                );
            }
            crate::player::ui_v2::HoverSubmenuAction::Close => {
                if color_open {
                    self.bridge.dispatch_popover(PopoverAction::CloseColorPopover, window, cx);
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
        }

        let fb_map = self.feedback.clone();
        let surf_a = self.host.motion.surface_alpha();
        let cont_a = self.host.motion.content_alpha();
        let theme_mode = snap.display.theme_mode;
        let light_panel = theme_mode == ThemeMode::Light;
        let accent_hex = snap.display.accent_hex;
        let font_label = format!("{}px", cfg.font_size.round() as i32);
        let color_name = color_preset_label(cfg.text_color);
        let dda_enabled = self.host.dda_window && snap.display.desktop_refraction;
        let lines_fb = self.feedback.get(&DisplayHit::LinesSeg).copied().unwrap_or_default();
        let lines_well_box = self.lines_lens.well_rect(lines_seg);
        let lines_lens_box = self.lines_lens.rect(
            lines_seg.x,
            lines_seg.y + lines_pad,
            (lines_seg.h - 2.0 * lines_pad).max(12.0),
            lines_fb,
        );
        let lines_swell = self.lines_lens.swell();
        let lines_visual_slot = if self.lines_lens.is_dragging() || lines_swell > 0.05 {
            self.lines_lens
                .slot_at(lines_seg.x, lines_seg.w, 3, lines_lens_box.centre().0)
        } else {
            lines_active_slot
        };
        let animating = just_configured
            || self.host.motion.pending()
            || fb_pending
            || el_pending
            || !self.auto_scroll_spring.arrived()
            || self.lines_lens.pending()
            || self.pressed_hit.is_some()
            || self.panel_dragging
            || self.font_repeat.is_active()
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
                    this.bridge.mark_display_closed();
                    this.bridge.push_popover(PopoverAction::CloseColorPopover);
                    this.bridge.dispatch_popover(PopoverAction::CloseDisplayPopover, window, cx);
                    this.host.hide_window(window);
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
                    if this.pressed_hit == Some(DisplayHit::LinesSeg) {
                        this.lines_lens
                            .update_drag(x, this.lines_track.x, this.lines_track.w, 3, 2.0);
                    }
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
                        if h == DisplayHit::LinesSeg {
                            this.lines_lens
                                .update_drag(x, this.lines_track.x, this.lines_track.w, 3, 2.0);
                        } else if matches!(h, DisplayHit::FontMinus | DisplayHit::FontPlus) {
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
                    if pressed == Some(DisplayHit::LinesSeg) {
                        let slot = this.lines_lens.slot_at_release(
                            this.lines_track.x,
                            this.lines_track.w,
                            3,
                            x,
                        );
                        this.lines_lens.end_drag();
                        this.press_gesture.cancel();
                        cx.notify();
                        this.bridge.dispatch_popover(
                            PopoverAction::SetDisplayLines((slot + 1) as u8),
                            window,
                            cx,
                        );
                        return;
                    }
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
                                this.bridge.dispatch_popover(PopoverAction::FontDelta(step as f32 * 4.0), window, cx);
                            }
                        }
                        DisplayHit::FontPlus => {
                            let step = this.font_repeat.finish_click(1, win32_window::is_shift_down());
                            if step != 0 {
                                this.bridge.dispatch_popover(PopoverAction::FontDelta(step as f32 * 4.0), window, cx);
                            }
                        }
                        DisplayHit::AutoScroll => this.bridge.dispatch_popover(PopoverAction::ToggleAutoScroll, window, cx),
                        DisplayHit::LinesSeg => {}
                        DisplayHit::ColorPill => {
                            let row_cy = f32::from(wb.origin.y) + this.color_row_center_y;
                            this.bridge.dispatch_popover(PopoverAction::OpenColorPopover(card_screen, row_cy, true), window, cx);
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
                            oly_ui::glass::GlassRole::Popover,
                            theme_mode.to_ui(),
                            surf_a,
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

                        // 2. 文字颜色 -> L3 DesktopColorPopover (inner pill triggers hover/click)
                        let cf = fb(DisplayHit::ColorPill);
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
                            text(0.88),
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

                        // 3. 显示行数 (reuses glass SegmentedLens slider control)
                        icons::paint(
                            window,
                            cx,
                            Icon::List,
                            Box4::new(cx0 + 14.0, lines_row.y + (lines_row.h - 16.0) * 0.5, 16.0, 16.0),
                            text(0.55),
                        );
                        chrome::paint_text_vcentred(
                            window,
                            "显示行数",
                            cx0 + 38.0,
                            lines_row.centre().1,
                            12.0,
                            500.0,
                            text(0.88),
                        );
                        let lf = fb(DisplayHit::LinesSeg);
                        chrome::paint_segmented_well(window, lines_well_box, lines_well_box.h * 0.5, cont_a);
                        let pill_radius = lines_lens_box.h * 0.5;
                        let (rest_alpha, _) = chrome::segmented_crossfade(lines_swell);
                        chrome::paint_segmented_rest_pill(
                            window,
                            lines_lens_box,
                            pill_radius,
                            accent_hex,
                            rest_alpha,
                            cont_a,
                        );
                        let base_cx = lines_seg.centre().0;
                        let spread = if lines_seg.w > 2.0 { lines_well_box.w / lines_seg.w } else { 1.0 };
                        let seg_font_sz = 12.0 * (1.0 + 0.08 * lines_swell.max(0.0));
                        for (slot_i, lbl) in ["1", "2", "3"].iter().enumerate() {
                            let slot_cx = base_cx + ((lines_seg.x + (slot_i as f32 + 0.5) * lines_cell_w) - base_cx) * spread;
                            let sb = Box4::new(slot_cx - lines_cell_w * 0.5, lines_seg.y, lines_cell_w, lines_seg.h);
                            let selected = slot_i == lines_visual_slot;
                            chrome::paint_text_box_centred(
                                window,
                                lbl,
                                sb,
                                seg_font_sz,
                                if selected { 600.0 } else { 500.0 },
                                if selected {
                                    chrome::segmented_active_text_blended(accent_hex, rest_alpha, 0.98 * cont_a)
                                } else {
                                    text(0.66 + 0.20 * lf.hover)
                                },
                            );
                        }
                        if lines_swell > 0.005 {
                            chrome::paint_segmented_lens(window, lines_lens_box, pill_radius, lines_swell, lf, cont_a);
                        }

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
