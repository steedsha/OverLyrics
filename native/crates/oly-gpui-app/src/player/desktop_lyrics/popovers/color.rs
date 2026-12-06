use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ColorView {
    Presets,
    CustomPalette,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
enum ColorHit {
    Preset(usize),
    CustomOpen,
    PaletteBack,
    PaletteReset,
    PaletteDone,
}

/// Independent right-side secondary popover for Desktop Lyrics text color presets + GPU HSV custom palette.
pub(in crate::player::desktop_lyrics) struct DesktopColorPopover {
    bridge: Arc<SharedDesktopBridge>,
    focus: gpui_kit::FocusHandle,
    motion: PanelMotion,
    view: ColorView,
    hsv: (f32, f32, f32),
    palette_drag: Option<PaletteDrag>,
    sv_rect: Box4,
    hue_rect: Box4,
    feedback: HashMap<ColorHit, Feedback>,
    elastics: HashMap<ColorHit, Elastic>,
    press_gesture: PressGesture,
    pressed_hit: Option<ColorHit>,
    panel_dragging: bool,
    card_rect: Box4,
    hits: Vec<(ColorHit, Box4)>,
    cursor: Option<(f32, f32)>,
    was_active: bool,
    configured: bool,
    dda_window: bool,
    clear_transparent: bool,
    dda_glass: crate::player::ui_v2::SidecarDdaGlass,
    started: Instant,
    last_ms: f64,
}

impl DesktopColorPopover {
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
            view: ColorView::Presets,
            hsv: rgb_to_hsv(cfg.text_color),
            palette_drag: None,
            sv_rect: Box4::default(),
            hue_rect: Box4::default(),
            feedback: HashMap::new(),
            elastics: HashMap::new(),
            press_gesture: PressGesture::default(),
            pressed_hit: None,
            panel_dragging: false,
            card_rect: Box4::default(),
            hits: Vec::new(),
            cursor: None,
            was_active: false,
            configured: false,
            dda_window,
            clear_transparent,
            dda_glass: crate::player::ui_v2::SidecarDdaGlass::default(),
            started: Instant::now(),
            last_ms: 0.0,
        }
    }

    fn apply_palette_pointer(&mut self, drag: PaletteDrag, x: f32, y: f32) {
        match drag {
            PaletteDrag::Sv => {
                let s = ((x - self.sv_rect.x) / self.sv_rect.w.max(1.0)).clamp(0.0, 1.0);
                let v = (1.0 - (y - self.sv_rect.y) / self.sv_rect.h.max(1.0)).clamp(0.0, 1.0);
                self.hsv.1 = s;
                self.hsv.2 = v;
            }
            PaletteDrag::Hue => {
                let h = ((x - self.hue_rect.x) / self.hue_rect.w.max(1.0)).clamp(0.0, 1.0) * 360.0;
                self.hsv.0 = h;
            }
        }
        let rgb = hsv_to_rgb(self.hsv.0, self.hsv.1, self.hsv.2);
        self.bridge.push_popover(PopoverAction::SetColor(rgb));
    }
}

impl Render for DesktopColorPopover {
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
        } else if self.was_active && self.palette_drag.is_none() && !self.panel_dragging {
            self.bridge.mark_color_closed();
            self.bridge.push_popover(PopoverAction::DismissCascadeIfInactive);
            window.remove_window();
            return div().into_any_element();
        }
        if !win32_window::is_left_mouse_down() {
            if self.palette_drag.is_some() {
                self.palette_drag = None;
            }
            if self.pressed_hit.is_some() || self.panel_dragging {
                self.pressed_hit = None;
                self.panel_dragging = false;
                self.press_gesture.cancel();
            }
        } else if self.palette_drag.is_some() || self.panel_dragging || self.pressed_hit.is_some() {
            if let Some((cx_p, cy_p)) = win32_window::cursor_screen_pos() {
                let sf = window.scale_factor().max(0.5);
                let wb = window.bounds();
                let lx = (cx_p as f32 / sf) - f32::from(wb.origin.x);
                let ly = (cy_p as f32 / sf) - f32::from(wb.origin.y);
                self.cursor = Some((lx, ly));
                if let Some(drag) = self.palette_drag {
                    self.apply_palette_pointer(drag, lx, ly);
                } else {
                    self.press_gesture.update(lx, ly);
                }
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

        let pad = 12.0_f32;
        let inner_w = (card_w - pad * 2.0).max(80.0);
        let item_h = 32.0_f32;
        let list_top = cy0 + 8.0;

        let pal_back = Box4::new(cx0 + 10.0, cy0 + 8.0, 54.0, 26.0);
        let sv_rect = Box4::new(cx0 + pad, cy0 + 38.0, inner_w, 82.0);
        let hue_rect = Box4::new(cx0 + pad, cy0 + 126.0, inner_w, 14.0);
        let preview_rect = Box4::new(cx0 + pad, cy0 + 146.0, inner_w, 24.0);
        let pal_reset = Box4::new(cx0 + pad, cy0 + 178.0, (inner_w - 8.0) * 0.5, 26.0);
        let pal_done = Box4::new(
            cx0 + pad + (inner_w + 8.0) * 0.5,
            cy0 + 178.0,
            (inner_w - 8.0) * 0.5,
            26.0,
        );
        self.sv_rect = sv_rect;
        self.hue_rect = hue_rect;

        let mut hits = Vec::new();
        match self.view {
            ColorView::Presets => {
                for i in 0..COLOR_PRESETS.len() {
                    let r = Box4::new(cx0 + 6.0, list_top + i as f32 * item_h, card_w - 12.0, item_h);
                    hits.push((ColorHit::Preset(i), r));
                }
                let custom_y = list_top + COLOR_PRESETS.len() as f32 * item_h + 6.0;
                hits.push((
                    ColorHit::CustomOpen,
                    Box4::new(cx0 + 6.0, custom_y, card_w - 12.0, item_h),
                ));
            }
            ColorView::CustomPalette => {
                hits.extend_from_slice(&[
                    (ColorHit::PaletteBack, pal_back),
                    (ColorHit::PaletteReset, pal_reset),
                    (ColorHit::PaletteDone, pal_done),
                ]);
            }
        }
        self.hits = hits.clone();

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
        let view_mode = self.view;
        let hsv = self.hsv;
        let surf_a = self.motion.surface_alpha();
        let cont_a = self.motion.content_alpha();
        let theme_mode = snap.display.theme_mode;
        let light_panel = theme_mode == ThemeMode::Light;
        let panel_radius = snap.display.corner_radius.clamp(12.0, 22.0);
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
            || self.palette_drag.is_some()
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
        let accent_hex = snap.display.accent_hex;

        div()
            .size_full()
            .track_focus(&self.focus)
            .bg(gpui_kit::transparent_black())
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key.as_str() == "escape" {
                    if this.view == ColorView::CustomPalette {
                        this.view = ColorView::Presets;
                        cx.notify();
                    } else {
                        this.bridge.mark_color_closed();
                        this.bridge.push_popover(PopoverAction::CloseColorPopover);
                        window.remove_window();
                    }
                    cx.stop_propagation();
                }
            }))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
                this.cursor = Some((x, y));
                if let Some(drag) = this.palette_drag {
                    this.apply_palette_pointer(drag, x, y);
                } else if this.pressed_hit.is_some() || this.panel_dragging {
                    this.press_gesture.update(x, y);
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
                    if this.view == ColorView::CustomPalette {
                        if this.sv_rect.contains(x, y) {
                            this.palette_drag = Some(PaletteDrag::Sv);
                            this.apply_palette_pointer(PaletteDrag::Sv, x, y);
                            cx.notify();
                            return;
                        }
                        if this.hue_rect.contains(x, y) {
                            this.palette_drag = Some(PaletteDrag::Hue);
                            this.apply_palette_pointer(PaletteDrag::Hue, x, y);
                            cx.notify();
                            return;
                        }
                    }
                    let hit = this.hits.iter().find(|(_, r)| r.contains(x, y)).map(|(h, _)| *h);
                    this.press_gesture.begin(x, y);
                    if let Some(h) = hit {
                        this.pressed_hit = Some(h);
                        this.panel_dragging = false;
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
                    if this.palette_drag.take().is_some() {
                        cx.notify();
                        return;
                    }
                    this.press_gesture.update(x, y);
                    this.panel_dragging = false;
                    let pressed = this.pressed_hit.take();
                    let cur_hit = this.hits.iter().find(|(_, r)| r.contains(x, y)).map(|(h, _)| *h);
                    let same = pressed.is_some() && cur_hit == pressed;
                    if !this.press_gesture.release(same) {
                        cx.notify();
                        return;
                    }
                    let Some(hit) = pressed else {
                        cx.notify();
                        return;
                    };
                    match hit {
                        ColorHit::Preset(i) => {
                            if let Some(&(rgb_v, _)) = COLOR_PRESETS.get(i) {
                                this.hsv = rgb_to_hsv(rgb_v);
                                this.bridge.push_popover(PopoverAction::SetColor(rgb_v));
                            }
                        }
                        ColorHit::CustomOpen => {
                            this.hsv = rgb_to_hsv(this.bridge.read_cfg().text_color);
                            this.view = ColorView::CustomPalette;
                        }
                        ColorHit::PaletteBack => {
                            this.view = ColorView::Presets;
                        }
                        ColorHit::PaletteReset => {
                            let def = COLOR_PRESETS[0].0;
                            this.hsv = rgb_to_hsv(def);
                            this.bridge.push_popover(PopoverAction::SetColor(def));
                        }
                        ColorHit::PaletteDone => {
                            this.bridge.mark_color_closed();
                            this.bridge.push_popover(PopoverAction::CloseColorPopover);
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
                        let _ = light_panel;
                        chrome::with_theme_mode(theme_mode.to_ui(), || {
                        let fb = |h: ColorHit| fb_map.get(&h).copied().unwrap_or_default();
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

                        if view_mode == ColorView::CustomPalette {
                            let back_fb = fb(ColorHit::PaletteBack);
                            chrome::control_surface_alpha_radius(
                                window, pal_back, back_fb, false, cont_a, 8.0,
                            );
                            chrome::paint_text_box_centred(
                                window,
                                "‹ 返回",
                                pal_back,
                                12.0,
                                600.0,
                                text(0.84 + 0.14 * back_fb.hover),
                            );
                            chrome::paint_text_box_centred(
                                window,
                                "自定义颜色",
                                Box4::new(cx0 + pad + 44.0, cy0 + 8.0, inner_w - 88.0, 26.0),
                                12.5,
                                650.0,
                                text(0.95),
                            );

                            chrome::paint_hsv_palette(window, sv_rect, hue_rect, hsv, cont_a);

                            let cur_rgb = hsv_to_rgb(hsv.0, hsv.1, hsv.2);
                            chrome::fill_round(
                                window,
                                preview_rect.x,
                                preview_rect.y,
                                preview_rect.w,
                                preview_rect.h,
                                8.0,
                                chrome::text(0.06 * cont_a),
                            );
                            chrome::stroke_round(
                                window,
                                preview_rect.x,
                                preview_rect.y,
                                preview_rect.w,
                                preview_rect.h,
                                8.0,
                                0.85,
                                chrome::themed_border(0.16 * cont_a),
                            );
                            chrome::fill_round(
                                window,
                                preview_rect.x + 8.0,
                                preview_rect.centre().1 - 7.5,
                                15.0,
                                15.0,
                                7.5,
                                Hsla::from(rgb(cur_rgb)).opacity(cont_a),
                            );
                            chrome::stroke_round(
                                window,
                                preview_rect.x + 8.0,
                                preview_rect.centre().1 - 7.5,
                                15.0,
                                15.0,
                                7.5,
                                0.9,
                                chrome::themed_border(0.28 * cont_a),
                            );
                            chrome::paint_text_vcentred(
                                window,
                                &format!("#{:06X}", cur_rgb),
                                preview_rect.x + 30.0,
                                preview_rect.centre().1,
                                12.0,
                                650.0,
                                text(0.92),
                            );
                            chrome::paint_text_vcentred(
                                window,
                                "实时生效",
                                preview_rect.right() - 56.0,
                                preview_rect.centre().1,
                                11.0,
                                500.0,
                                text(0.52),
                            );

                            chrome::paint_glass_button(
                                window,
                                pal_reset,
                                "恢复纯白",
                                accent_hex,
                                false,
                                false,
                                fb(ColorHit::PaletteReset),
                                cont_a,
                            );
                            chrome::paint_glass_button(
                                window,
                                pal_done,
                                "完成",
                                accent_hex,
                                true,
                                false,
                                fb(ColorHit::PaletteDone),
                                cont_a,
                            );
                            return;
                        }

                        let mut matched_preset = false;
                        for (i, &(rgb_v, label)) in COLOR_PRESETS.iter().enumerate() {
                            let r = Box4::new(
                                cx0 + 6.0,
                                list_top + i as f32 * item_h,
                                card_w - 12.0,
                                item_h,
                            );
                            let selected = cfg.text_color == rgb_v;
                            matched_preset |= selected;
                            let f = fb(ColorHit::Preset(i));
                            chrome::paint_menu_row(
                                window,
                                r,
                                label,
                                f,
                                accent_hex,
                                cont_a,
                                chrome::MenuRowStyle {
                                    radius: 10.0,
                                    font_size: 12.0,
                                    icon_size: 11.0,
                                    icon_inset: 10.0,
                                    label_inset: 28.0,
                                    selected: false,
                                    trailing: if selected {
                                        chrome::MenuRowTrailing::Checkmark
                                    } else {
                                        chrome::MenuRowTrailing::None
                                    },
                                    ..Default::default()
                                },
                                |window, icon_r, _| {
                                    chrome::fill_round(
                                        window,
                                        icon_r.x,
                                        icon_r.y,
                                        icon_r.w,
                                        icon_r.h,
                                        icon_r.h * 0.5,
                                        Hsla::from(rgb(rgb_v)).opacity(0.96 * cont_a),
                                    );
                                    chrome::stroke_round(
                                        window,
                                        icon_r.x,
                                        icon_r.y,
                                        icon_r.w,
                                        icon_r.h,
                                        icon_r.h * 0.5,
                                        0.6,
                                        chrome::themed_border(0.28 * cont_a),
                                    );
                                },
                            );
                        }
                        let div_y = list_top + COLOR_PRESETS.len() as f32 * item_h + 2.5;
                        chrome::paint_menu_divider(
                            window,
                            cx0 + 12.0,
                            div_y,
                            (card_w - 24.0).max(20.0),
                            cont_a,
                        );
                        let custom_r = Box4::new(cx0 + 6.0, div_y + 3.5, card_w - 12.0, item_h);
                        let cf = fb(ColorHit::CustomOpen);
                        chrome::paint_menu_row(
                            window,
                            custom_r,
                            "自定义调色板…",
                            cf,
                            accent_hex,
                            cont_a,
                            chrome::MenuRowStyle {
                                radius: 10.0,
                                font_size: 12.0,
                                icon_size: 11.0,
                                icon_inset: 10.0,
                                label_inset: 28.0,
                                selected: false,
                                trailing: chrome::MenuRowTrailing::Chevron,
                                ..Default::default()
                            },
                            |window, icon_r, _| {
                                window.paint_quad(quad(
                                    bounds(
                                        point(px(icon_r.x), px(icon_r.y)),
                                        size(px(icon_r.w), px(icon_r.h)),
                                    ),
                                    Corners::all(px(icon_r.h * 0.5)),
                                    linear_gradient(
                                        135.0,
                                        linear_color_stop(
                                            Hsla::from(rgb(0xFF5E94)).opacity(cont_a),
                                            0.0,
                                        ),
                                        linear_color_stop(
                                            Hsla::from(rgb(0x4FC3FF)).opacity(cont_a),
                                            1.0,
                                        ),
                                    ),
                                    Edges::all(px(0.6)),
                                    chrome::themed_border(0.30 * cont_a),
                                    BorderStyle::Solid,
                                ));
                            },
                        );
                        if !matched_preset {
                            chrome::paint_text_vcentred(
                                window,
                                "✓",
                                custom_r.right() - 32.0,
                                custom_r.centre().1,
                                12.5,
                                650.0,
                                chrome::accent_rgb(accent_hex, 0.95 * cont_a),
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

