use super::*;
use crate::player::ui_v2::DockAnchorAlign;

pub(in crate::player::desktop_lyrics) const COLOR_SWATCH_W: f32 = 208.0;
pub(in crate::player::desktop_lyrics) const COLOR_SWATCH_H: f32 = 40.0;
const COLOR_PALETTE_W: f32 = 240.0;
const COLOR_PALETTE_H: f32 = 214.0;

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
    host: crate::player::ui_v2::SidecarPopoverHost,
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
}

impl DesktopColorPopover {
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
        let (just_configured, should_close) = self
            .host
            .step_window(window, cx, self.palette_drag.is_some() || self.panel_dragging);
        if just_configured {
            self.view = ColorView::Presets;
            self.palette_drag = None;
            self.pressed_hit = None;
            self.panel_dragging = false;
            self.cursor = None;
            self.host.resize_anchored(
                window,
                cx,
                COLOR_SWATCH_W,
                COLOR_SWATCH_H,
                DockAnchorAlign::Center,
            );
        }
        if should_close {
            self.bridge.mark_color_closed();
            self.bridge.dispatch_popover(PopoverAction::DismissCascadeIfInactive, window, cx);
            self.host.hide_window(window);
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
            if let Some((lx, ly)) = win32_window::cursor_in_window_logical(window) {
                self.cursor = Some((lx, ly));
                if let Some(drag) = self.palette_drag {
                    self.apply_palette_pointer(drag, lx, ly);
                } else {
                    self.press_gesture.update(lx, ly);
                }
            }
        }

        let (_, dt) = self.host.step_motion(80.0);

        let cfg = self.bridge.read_cfg();
        let snap = self.bridge.read_snapshot();
        let vp = window.viewport_size();
        let win_w = f32::from(vp.width).max(1.0);
        let win_h = f32::from(vp.height).max(1.0);

        let raw_delta = self.press_gesture.delta();
        let (pad_x, pad_top, pad_bot) = self.host.card_padding(POPOVER_ELASTIC_PAD);
        let card_w = (win_w - pad_x * 2.0).max(80.0);
        let card_h = (win_h - pad_top - pad_bot).max(36.0);
        let cx0 = pad_x;
        let cy0 = pad_top;
        let card_rect = Box4::new(cx0, cy0, card_w, card_h);
        self.card_rect = card_rect;

        let pad = 12.0_f32;
        let inner_w = (card_w - pad * 2.0).max(80.0);
        let swatch_hit = 26.0_f32;
        let swatch_gap = 4.0_f32;
        let div_span = 14.0_f32;
        let presets_n = COLOR_PRESETS.len();
        let row_total_w =
            presets_n as f32 * swatch_hit + (presets_n.saturating_sub(1)) as f32 * swatch_gap
                + div_span
                + swatch_hit;
        let row_x0 = cx0 + ((card_w - row_total_w) * 0.5).max(8.0);
        let row_y0 = cy0 + (card_h - swatch_hit) * 0.5;
        let div_x = row_x0 + presets_n as f32 * swatch_hit + (presets_n.saturating_sub(1)) as f32 * swatch_gap + div_span * 0.5;
        let custom_dot_r = Box4::new(div_x + div_span * 0.5, row_y0, swatch_hit, swatch_hit);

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
                for i in 0..presets_n {
                    let rx = row_x0 + i as f32 * (swatch_hit + swatch_gap);
                    hits.push((ColorHit::Preset(i), Box4::new(rx, row_y0, swatch_hit, swatch_hit)));
                }
                hits.push((ColorHit::CustomOpen, custom_dot_r));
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
        let surf_a = self.host.motion.surface_alpha();
        let cont_a = self.host.motion.content_alpha();
        let theme_mode = snap.display.theme_mode.overlay_mode();
        let light_panel = theme_mode == ThemeMode::Light;
        let dda_enabled = self.host.dda_window && snap.display.desktop_refraction;
        let animating = just_configured
            || self.host.motion.pending()
            || fb_pending
            || el_pending
            || self.pressed_hit.is_some()
            || self.palette_drag.is_some()
            || self.panel_dragging;
        let pop_r = if view_mode == ColorView::Presets {
            card_h * 0.5
        } else {
            crate::player::ui_v2::POPOVER_RADIUS
        };
        let dda_frame = self.host.prepare_and_schedule(
            window,
            cx,
            card_rect,
            pop_r,
            dda_enabled,
            oly_ui::glass::GlassRole::Popover,
            theme_mode.to_ui(),
            animating,
            |v| &mut v.host.dda_glass,
        );
        let accent_hex = snap.display.accent_hex;

        div()
            .size_full()
            .track_focus(&self.host.focus)
            .bg(gpui::transparent_black())
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key.as_str() == "escape" {
                    if this.view == ColorView::CustomPalette {
                        this.view = ColorView::Presets;
                        this.host.resize_anchored(
                            window,
                            cx,
                            COLOR_SWATCH_W,
                            COLOR_SWATCH_H,
                            DockAnchorAlign::Center,
                        );
                        cx.notify();
                    } else {
                        this.bridge.clear_color_closed();
                        this.bridge.dispatch_popover(PopoverAction::CloseColorPopover, window, cx);
                        this.host.hide_window(window);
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
                            this.host.resize_anchored(
                                window,
                                cx,
                                COLOR_PALETTE_W,
                                COLOR_PALETTE_H,
                                DockAnchorAlign::Center,
                            );
                        }
                        ColorHit::PaletteBack => {
                            this.view = ColorView::Presets;
                            this.host.resize_anchored(
                                window,
                                cx,
                                COLOR_SWATCH_W,
                                COLOR_SWATCH_H,
                                DockAnchorAlign::Center,
                            );
                        }
                        ColorHit::PaletteReset => {
                            let def = COLOR_PRESETS[0].0;
                            this.hsv = rgb_to_hsv(def);
                            this.bridge.push_popover(PopoverAction::SetColor(def));
                        }
                        ColorHit::PaletteDone => {
                            this.bridge.clear_color_closed();
                            this.bridge.dispatch_popover(PopoverAction::CloseColorPopover, window, cx);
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
                        let _ = light_panel;
                        chrome::with_theme_mode(theme_mode.to_ui(), || {
                        let fb = |h: ColorHit| fb_map.get(&h).copied().unwrap_or_default();
                        let text = |a: f32| chrome::text(a * cont_a);

                        crate::player::ui_v2::paint_sidecar_popover_backdrop(
                            window,
                            dda_frame,
                            card_rect,
                            pop_r,
                            oly_ui::glass::GlassRole::Popover,
                            theme_mode.to_ui(),
                            surf_a,
                        );

                        if view_mode == ColorView::CustomPalette {
                            if card_h < 150.0 {
                                return;
                            }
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
                        for (i, &(rgb_v, _)) in COLOR_PRESETS.iter().enumerate() {
                            let rx = row_x0 + i as f32 * (swatch_hit + swatch_gap);
                            let r = Box4::new(rx, row_y0, swatch_hit, swatch_hit);
                            let selected = cfg.text_color == rgb_v;
                            matched_preset |= selected;
                            let f = fb(ColorHit::Preset(i));
                            let (dcx, dcy) = (
                                r.centre().0 + f.pull[0] * 0.35,
                                r.centre().1 + f.pull[1] * 0.35,
                            );
                            let dot_d = 18.5 + 2.0 * f.hover - 1.2 * f.press;
                            if selected {
                                let ring_d = dot_d + 5.0;
                                chrome::stroke_round(
                                    window,
                                    dcx - ring_d * 0.5,
                                    dcy - ring_d * 0.5,
                                    ring_d,
                                    ring_d,
                                    ring_d * 0.5,
                                    1.6,
                                    chrome::accent_rgb(accent_hex, 0.96 * cont_a),
                                );
                            } else if f.hover > 0.02 {
                                let ring_d = dot_d + 4.0;
                                chrome::stroke_round(
                                    window,
                                    dcx - ring_d * 0.5,
                                    dcy - ring_d * 0.5,
                                    ring_d,
                                    ring_d,
                                    ring_d * 0.5,
                                    1.0,
                                    chrome::text(0.30 * f.hover * cont_a),
                                );
                            }
                            chrome::fill_round(
                                window,
                                dcx - dot_d * 0.5,
                                dcy - dot_d * 0.5,
                                dot_d,
                                dot_d,
                                dot_d * 0.5,
                                Hsla::from(rgb(rgb_v)).opacity(0.98 * cont_a),
                            );
                            chrome::stroke_round(
                                window,
                                dcx - dot_d * 0.5,
                                dcy - dot_d * 0.5,
                                dot_d,
                                dot_d,
                                dot_d * 0.5,
                                0.8,
                                chrome::themed_border(0.28 * cont_a),
                            );
                        }
                        chrome::fill_round(
                            window,
                            div_x - 0.4,
                            cy0 + (card_h - 16.0) * 0.5,
                            0.85,
                            16.0,
                            0.4,
                            chrome::text(0.14 * cont_a),
                        );
                        let cf = fb(ColorHit::CustomOpen);
                        let (ccx, ccy) = (
                            custom_dot_r.centre().0 + cf.pull[0] * 0.35,
                            custom_dot_r.centre().1 + cf.pull[1] * 0.35,
                        );
                        let cdot_d = 18.5 + 2.0 * cf.hover - 1.2 * cf.press;
                        if !matched_preset {
                            let ring_d = cdot_d + 5.0;
                            chrome::stroke_round(
                                window,
                                ccx - ring_d * 0.5,
                                ccy - ring_d * 0.5,
                                ring_d,
                                ring_d,
                                ring_d * 0.5,
                                1.6,
                                chrome::accent_rgb(accent_hex, 0.96 * cont_a),
                            );
                        } else if cf.hover > 0.02 {
                            let ring_d = cdot_d + 4.0;
                            chrome::stroke_round(
                                window,
                                ccx - ring_d * 0.5,
                                ccy - ring_d * 0.5,
                                ring_d,
                                ring_d,
                                ring_d * 0.5,
                                1.0,
                                chrome::text(0.30 * cf.hover * cont_a),
                            );
                        }
                        window.paint_quad(quad(
                            bounds(
                                point(px(ccx - cdot_d * 0.5), px(ccy - cdot_d * 0.5)),
                                size(px(cdot_d), px(cdot_d)),
                            ),
                            Corners::all(px(cdot_d * 0.5)),
                            linear_gradient(
                                135.0,
                                linear_color_stop(
                                    Hsla::from(rgb(0xFF5E94)).opacity(0.98 * cont_a),
                                    0.0,
                                ),
                                linear_color_stop(
                                    Hsla::from(rgb(0x4FC3FF)).opacity(0.98 * cont_a),
                                    1.0,
                                ),
                            ),
                            Edges::all(px(0.8)),
                            chrome::themed_border(0.30 * cont_a),
                            BorderStyle::Solid,
                        ));
                        // Crisp inner dot hints at custom color picker / displays active custom hue.
                        let inner_d = if !matched_preset { 7.5 } else { 5.5 };
                        let inner_col = if !matched_preset {
                            Hsla::from(rgb(cfg.text_color)).opacity(0.98 * cont_a)
                        } else {
                            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.90 * cont_a)
                        };
                        chrome::fill_round(
                            window,
                            ccx - inner_d * 0.5,
                            ccy - inner_d * 0.5,
                            inner_d,
                            inner_d,
                            inner_d * 0.5,
                            inner_col,
                        );

                        });
                    },
                )
                .size_full(),
            )
            .into_any_element()
    }
}

