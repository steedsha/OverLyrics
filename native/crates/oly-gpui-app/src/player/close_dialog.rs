//! Standalone close confirmation dialog aligned with the Liquid Glass UI v2
//! popover pipeline (DDA refraction + native DWM fallback) and Settings controls.

use std::sync::{Arc, Mutex};
use std::time::Instant;

use gpui::{
    App, Context, IntoElement, InteractiveElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement, Render, Styled, Window, WindowControlArea, div, linear_color_stop,
    linear_gradient, point, px, size,
};
use oly_ui::chrome;
use oly_ui::details::{SwitchDrag, switch_fraction, switch_track};
use oly_ui::elastic::{Elastic, PressGesture};
use oly_ui::interaction::Feedback;
use oly_ui::panel_motion::PanelMotion;
use oly_ui::spring::{Spring, SpringParams};
use oly_ui::win32_window;

use super::icons::{self, Icon};
use super::model::{Box4, ThemeMode};
use super::ui_v2;

const CARD_W: f32 = 272.0;
const CARD_H: f32 = 140.0;

pub fn dialog_size(dda_transparent: bool) -> (f32, f32) {
    if dda_transparent {
        (
            CARD_W + ui_v2::OVERLAY_PAD_X * 2.0,
            CARD_H + ui_v2::OVERLAY_PAD_TOP + ui_v2::OVERLAY_PAD_BOT,
        )
    } else {
        (CARD_W, CARD_H)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CloseChoice {
    MinimizeToTray,
    Quit,
}

impl CloseChoice {
    pub fn as_config_str(self) -> &'static str {
        match self {
            Self::MinimizeToTray => "minimize",
            Self::Quit => "quit",
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct CloseDialogResult {
    pub choice: CloseChoice,
    pub remember: bool,
}

#[derive(Default)]
pub struct SharedCloseDialogBridge {
    result: Mutex<Option<CloseDialogResult>>,
}

impl SharedCloseDialogBridge {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn submit(&self, res: CloseDialogResult) {
        *self.result.lock().unwrap_or_else(|e| e.into_inner()) = Some(res);
    }

    pub fn has_result(&self) -> bool {
        self.result.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }

    pub fn take_result(&self) -> Option<CloseDialogResult> {
        self.result.lock().unwrap_or_else(|e| e.into_inner()).take()
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hit {
    Minimize,
    Quit,
    Remember,
    CloseX,
}

fn subtract_rect(r: Box4, b: Box4) -> Vec<Box4> {
    let l = r.x.max(b.x);
    let t = r.y.max(b.y);
    let right = r.right().min(b.right());
    let bottom = r.bottom().min(b.bottom());
    if l >= right || t >= bottom {
        return vec![r];
    }
    [
        Box4::new(r.x, r.y, r.w, t - r.y),
        Box4::new(r.x, bottom, r.w, r.bottom() - bottom),
        Box4::new(r.x, t, l - r.x, bottom - t),
        Box4::new(right, t, r.right() - right, bottom - t),
    ]
    .into_iter()
    .filter(|s| s.w > 1.0 && s.h > 1.0)
    .collect()
}

fn drag_regions_for_card(card: Box4, obstacles: [Box4; 4]) -> Vec<Box4> {
    let mut regions = vec![card];
    for obs in obstacles {
        let padded = Box4::new(obs.x - 2.0, obs.y - 2.0, obs.w + 4.0, obs.h + 4.0);
        regions = regions
            .into_iter()
            .flat_map(|r| subtract_rect(r, padded))
            .collect();
    }
    regions
}

/// Paints the borderless accent-filled primary button so the left "最小化到托盘"
/// action keeps a crisp blue body without an extra bright outer rim stroke.
#[allow(clippy::too_many_arguments)]
fn paint_borderless_primary_button(
    window: &mut Window,
    r: Box4,
    label: &str,
    accent_hex: u32,
    f: Feedback,
    opacity: f32,
) {
    let press = f.press.max(0.0);
    let w = (r.w * (1.0 + f.squeeze[0] - 0.018 * press)).max(12.0);
    let h = (r.h * (1.0 + f.squeeze[1] - 0.024 * press)).max(12.0);
    let x = r.x + (r.w - w) * 0.5 + f.pull[0];
    let y = r.y + (r.h - h) * 0.5 + f.pull[1];
    let radius = (h * 0.34).clamp(7.0, 10.0);
    let light = chrome::is_light_theme();
    let clear = chrome::is_clear_glass();

    let base_a = if clear {
        0.74
    } else if light {
        0.92
    } else {
        0.78
    };
    let top = chrome::accent_rgb(
        accent_hex,
        (base_a + 0.08 * f.hover + 0.06 * f.flash).clamp(0.0, 1.0) * opacity,
    );
    let bot = chrome::accent_rgb(
        accent_hex,
        (base_a - 0.14 + 0.06 * f.hover).clamp(0.0, 1.0) * opacity,
    );
    let fg = if clear {
        gpui::Hsla::from(gpui::rgb(0xFF_FF_FF)).opacity(0.98 * opacity)
    } else {
        chrome::accent_contrast_text(accent_hex, 0.98 * opacity)
    };

    let btn_box = Box4::new(x, y, w, h);
    chrome::paint_pseudo3d_shadow(window, btn_box, radius, f.pull, opacity);
    chrome::paint_perspective_round_box(
        window,
        btn_box,
        radius,
        f.pull,
        linear_gradient(
            180.0,
            linear_color_stop(top, 0.0),
            linear_color_stop(bot, 1.0),
        ),
        0.0,
        gpui::transparent_black(),
    );
    chrome::paint_pseudo3d_tilt_sheen(window, btn_box, radius, f.pull, opacity);
    chrome::paint_text_box_centred(window, label, btn_box, 12.0, 580.0, fg);
}

pub struct CloseConfirmDialog {
    bridge: Arc<SharedCloseDialogBridge>,
    focus: gpui::FocusHandle,
    focused_once: bool,
    theme_mode: ThemeMode,
    accent_hex: u32,
    dda_window: bool,
    remember: bool,
    remember_spring: Spring,
    switch_drag: Option<SwitchDrag>,
    cursor: Option<(f32, f32)>,
    pressed: Option<Hit>,
    press_gesture: PressGesture,
    fb_min: Feedback,
    fb_quit: Feedback,
    fb_rem: Feedback,
    fb_close: Feedback,
    el_min: Elastic,
    el_quit: Elastic,
    el_rem: Elastic,
    el_close: Elastic,
    motion: PanelMotion,
    dda_glass: ui_v2::SidecarDdaGlass,
    window_shadow: oly_ui::window_shadow::WindowShadow,
    started: Instant,
    last_ms: f64,
    card_rect: Box4,
    r_min: Box4,
    r_quit: Box4,
    r_rem: Box4,
    r_switch: Box4,
    r_close: Box4,
}

impl CloseConfirmDialog {
    pub fn new(
        bridge: Arc<SharedCloseDialogBridge>,
        theme_mode: ThemeMode,
        accent_hex: u32,
        dda_window: bool,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut remember_spring = Spring::new(0.0);
        remember_spring.update_params(SpringParams::new(260.0, 26.0));
        Self {
            bridge,
            focus: cx.focus_handle(),
            focused_once: false,
            theme_mode,
            accent_hex,
            dda_window,
            remember: false,
            remember_spring,
            switch_drag: None,
            cursor: None,
            pressed: None,
            press_gesture: PressGesture::default(),
            fb_min: Feedback::default(),
            fb_quit: Feedback::default(),
            fb_rem: Feedback::default(),
            fb_close: Feedback::default(),
            el_min: Elastic::default(),
            el_quit: Elastic::default(),
            el_rem: Elastic::default(),
            el_close: Elastic::default(),
            motion: PanelMotion::default(),
            dda_glass: ui_v2::SidecarDdaGlass::default(),
            window_shadow: oly_ui::window_shadow::WindowShadow::new(),
            started: Instant::now(),
            last_ms: 0.0,
            card_rect: Box4::default(),
            r_min: Box4::default(),
            r_quit: Box4::default(),
            r_rem: Box4::default(),
            r_switch: Box4::default(),
            r_close: Box4::default(),
        }
    }

    fn hit_at(&self, x: f32, y: f32) -> Option<Hit> {
        if self.r_min.contains(x, y) {
            Some(Hit::Minimize)
        } else if self.r_quit.contains(x, y) {
            Some(Hit::Quit)
        } else if self.r_rem.contains(x, y) {
            Some(Hit::Remember)
        } else if self.r_close.contains(x, y) {
            Some(Hit::CloseX)
        } else {
            None
        }
    }
}

impl Render for CloseConfirmDialog {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.focused_once {
            self.focused_once = true;
            window.focus(&self.focus, cx);
        }
        if !win32_window::is_left_mouse_down() {
            if self.pressed.is_some() || self.switch_drag.is_some() {
                self.pressed = None;
                self.switch_drag = None;
                self.press_gesture.cancel();
            }
        } else if self.pressed.is_some() || self.switch_drag.is_some() {
            // Keep elastic pull and switch dragging alive even after the cursor leaves
            // the small standalone dialog bounds.
            if let Some((lx, ly)) = win32_window::cursor_in_window_logical(window) {
                self.cursor = Some((lx, ly));
                if let Some(drag) = self.switch_drag.as_mut() {
                    drag.update(lx);
                }
                self.press_gesture.update(lx, ly);
            }
        } else if let Some((lx, ly)) = win32_window::cursor_in_window_logical(window) {
            let vp = window.viewport_size();
            let inside = lx >= 0.0
                && ly >= 0.0
                && lx <= f32::from(vp.width)
                && ly <= f32::from(vp.height);
            if !inside {
                self.cursor = None;
            }
        }

        let now = self.started.elapsed().as_secs_f64() * 1000.0;
        let dt = (now - self.last_ms).clamp(1.0, 80.0);
        self.last_ms = now;
        self.motion.step(true, dt);

        let (pad_x, pad_top) = if self.dda_window {
            (ui_v2::OVERLAY_PAD_X, ui_v2::OVERLAY_PAD_TOP)
        } else {
            (0.0, 0.0)
        };
        let card = Box4::new(pad_x, pad_top, CARD_W, CARD_H);
        self.card_rect = card;
        let inset_x = 16.0_f32;
        let inner_w = card.w - inset_x * 2.0;
        // Offset the 26px hover hit circle right by 9.5px (6.5px box inset + ~3px SVG stroke inset)
        // so the visible `×` stroke right edge aligns flush with the switch, divider, and Quit button.
        let r_close = Box4::new(card.right() - inset_x - 16.5, card.y + 13.0, 26.0, 26.0);
        let r_rem = Box4::new(card.x + inset_x, card.y + 49.0, inner_w, 32.0);
        let sw_base = switch_track(r_rem);
        let r_switch = Box4::new(r_rem.right() - sw_base.w, sw_base.y, sw_base.w, sw_base.h);
        let btn_y = card.bottom() - 14.0 - 32.0;
        let btn_h = 32.0;
        let gap = 10.0;
        let btn_w = (inner_w - gap) * 0.5;
        let r_min = Box4::new(card.x + inset_x, btn_y, btn_w, btn_h);
        let r_quit = Box4::new(r_min.right() + gap, btn_y, btn_w, btn_h);
        self.r_min = r_min;
        self.r_quit = r_quit;
        self.r_rem = r_rem;
        self.r_switch = r_switch;
        self.r_close = r_close;

        let hot = self.cursor.and_then(|(x, y)| self.hit_at(x, y));
        let raw_delta = self.press_gesture.delta();
        let mut animating = self.motion.pending()
            || self.pressed.is_some()
            || self.switch_drag.is_some();
        let mut step_ctrl = |fb: &mut Feedback, el: &mut Elastic, is_hot: bool, is_held: bool| {
            let fb_pending = fb.step(is_hot, is_held, dt);
            el.step(raw_delta, is_held, dt);
            fb.pull = el.pull();
            fb.squeeze = el.squeeze();
            fb.press = el.pressure().clamp(0.0, 1.0);
            if fb_pending
                || fb.pull[0].abs() > 0.02
                || fb.pull[1].abs() > 0.02
                || fb.press > 0.005
            {
                animating = true;
            }
        };
        step_ctrl(
            &mut self.fb_min,
            &mut self.el_min,
            hot == Some(Hit::Minimize),
            self.pressed == Some(Hit::Minimize),
        );
        step_ctrl(
            &mut self.fb_quit,
            &mut self.el_quit,
            hot == Some(Hit::Quit),
            self.pressed == Some(Hit::Quit),
        );
        step_ctrl(
            &mut self.fb_rem,
            &mut self.el_rem,
            hot == Some(Hit::Remember) || self.switch_drag.is_some(),
            self.pressed == Some(Hit::Remember) || self.switch_drag.is_some(),
        );
        step_ctrl(
            &mut self.fb_close,
            &mut self.el_close,
            hot == Some(Hit::CloseX),
            self.pressed == Some(Hit::CloseX),
        );

        let remember_frac = if let Some(drag) = self.switch_drag {
            self.remember_spring.set_position(drag.fraction as f64);
            self.remember_spring.set_target_position(drag.fraction as f64);
            drag.fraction
        } else {
            self.remember_spring
                .set_target_position(if self.remember { 1.0 } else { 0.0 });
            self.remember_spring.update(dt / 1000.0);
            if !self.remember_spring.arrived() {
                animating = true;
            }
            self.remember_spring.position().clamp(0.0, 1.0) as f32
        };

        let theme_mode = self.theme_mode;
        let accent_hex = self.accent_hex;
        let surf_a = self.motion.surface_alpha();
        let cont_a = self.motion.content_alpha();
        let remember = self.remember;
        let fb_min = self.fb_min;
        let fb_quit = self.fb_quit;
        let fb_rem = self.fb_rem;
        let fb_close = self.fb_close;
        let dialog_r = ui_v2::DIALOG_RADIUS;
        if !self.dda_window {
            window.set_backdrop_corner_radius(dialog_r);
            if let Some(hwnd) = win32_window::hwnd_from_window(window) {
                self.window_shadow.sync(
                    hwnd,
                    window.is_visible(),
                    dialog_r,
                    window.scale_factor().max(1.0),
                );
            }
        }
        let dda_frame = self.dda_glass.prepare_popover(
            window,
            self.dda_window,
            card,
            dialog_r,
            oly_ui::glass::GlassRole::Modal,
            theme_mode.to_ui(),
            surf_a,
        );
        // Only drive continuous frames while animating, dragging, or waiting for initial DDA capture;
        // avoiding idle 144Hz commits prevents Windows 11 hardware-cursor flicker over stacked overlays.
        if animating || (self.dda_window && dda_frame.is_none()) {
            window.request_animation_frame();
        }

        let drag_regions = drag_regions_for_card(card, [r_close, r_rem, r_min, r_quit]);

        div()
            .size_full()
            .track_focus(&self.focus)
            .bg(gpui::transparent_black())
            .cursor_default()
            .on_key_down(cx.listener(|this, ev: &gpui::KeyDownEvent, window, cx| {
                match ev.keystroke.key.as_str() {
                    "escape" => {
                        window.remove_window();
                        cx.stop_propagation();
                    }
                    "enter" | "return" => {
                        this.bridge.submit(CloseDialogResult {
                            choice: CloseChoice::MinimizeToTray,
                            remember: this.remember,
                        });
                        window.remove_window();
                        cx.stop_propagation();
                    }
                    _ => {}
                }
            }))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
                this.cursor = Some((x, y));
                if let Some(drag) = this.switch_drag.as_mut() {
                    drag.update(x);
                }
                if this.pressed.is_some() || this.switch_drag.is_some() {
                    this.press_gesture.update(x, y);
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
                    this.cursor = Some((x, y));
                    this.press_gesture.begin(x, y);
                    let hit = this.hit_at(x, y);
                    if hit == Some(Hit::Remember) && this.r_switch.contains(x, y) {
                        this.switch_drag = Some(SwitchDrag {
                            index: 0,
                            track: this.r_switch,
                            origin: x,
                            fraction: switch_fraction(this.r_switch, x),
                            moved: false,
                        });
                        this.pressed = Some(Hit::Remember);
                    } else {
                        this.switch_drag = None;
                        this.pressed = hit;
                    }
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseUpEvent, window, cx| {
                    let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
                    this.press_gesture.update(x, y);
                    if let Some(mut drag) = this.switch_drag.take() {
                        drag.update(x);
                        this.pressed = None;
                        this.press_gesture.cancel();
                        this.remember = if drag.moved {
                            drag.fraction >= 0.5
                        } else {
                            !this.remember
                        };
                        cx.notify();
                        return;
                    }
                    let pressed = this.pressed.take();
                    let same = pressed.is_some() && pressed == this.hit_at(x, y);
                    if !this.press_gesture.release(same) {
                        cx.notify();
                        return;
                    }
                    if let Some(hit) = pressed {
                        match hit {
                            Hit::Minimize => {
                                this.bridge.submit(CloseDialogResult {
                                    choice: CloseChoice::MinimizeToTray,
                                    remember: this.remember,
                                });
                                window.remove_window();
                            }
                            Hit::Quit => {
                                this.bridge.submit(CloseDialogResult {
                                    choice: CloseChoice::Quit,
                                    remember: this.remember,
                                });
                                window.remove_window();
                            }
                            Hit::Remember => {
                                this.remember = !this.remember;
                            }
                            Hit::CloseX => {
                                window.remove_window();
                            }
                        }
                    }
                    cx.notify();
                }),
            )
            .child(
                gpui::canvas(
                    move |_, _, _| {},
                    move |_, _, window, cx| {
                        chrome::with_theme_mode(theme_mode.to_ui(), || {
                            if let Some(frame) = dda_frame {
                                ui_v2::paint_sidecar_dda_glass(window, frame);
                            } else {
                                ui_v2::paint_dwm_surface(
                                    window,
                                    card,
                                    dialog_r,
                                    oly_ui::glass::GlassRole::Modal,
                                    theme_mode.to_ui(),
                                    surf_a,
                                );
                            }

                            let fg_primary = chrome::text(0.95 * cont_a);
                            let fg_sub = chrome::text(0.84 * cont_a);

                            // Header: title aligned with circular glass close button
                            chrome::paint_text_vcentred(
                                window,
                                "关闭窗口",
                                card.x + inset_x,
                                r_close.centre().1,
                                14.5,
                                650.0,
                                fg_primary,
                            );
                            chrome::paint_close_button_surface(
                                window,
                                r_close,
                                fb_close,
                                cont_a,
                            );
                            icons::paint_elastic(
                                window,
                                cx,
                                Icon::Close,
                                Box4::new(r_close.x + 6.5, r_close.y + 6.5, 13.0, 13.0),
                                chrome::text((0.78 + 0.22 * fb_close.hover) * cont_a),
                                fb_close,
                            );

                            // Middle option row: Settings-identical switch control for "记住选择"
                            chrome::paint_text_vcentred(
                                window,
                                "记住选择",
                                r_rem.x,
                                r_rem.centre().1,
                                12.5,
                                500.0,
                                fg_sub,
                            );
                            let sw_w = (r_switch.w * (1.0 + fb_rem.squeeze[0])).max(24.0);
                            let sw_h = (r_switch.h * (1.0 + fb_rem.squeeze[1])).max(16.0);
                            let sw_box = Box4::new(
                                r_switch.x + (r_switch.w - sw_w) * 0.5 + fb_rem.pull[0],
                                r_switch.y + (r_switch.h - sw_h) * 0.5 + fb_rem.pull[1],
                                sw_w,
                                sw_h,
                            );
                            let sw_fb = Feedback {
                                pull: [0.0, 0.0],
                                squeeze: [0.0, 0.0],
                                ..fb_rem
                            };
                            chrome::paint_pseudo3d_shadow(
                                window,
                                sw_box,
                                sw_box.h * 0.5,
                                fb_rem.pull,
                                cont_a,
                            );
                            chrome::paint_switch_with_accent(
                                window,
                                sw_box.x,
                                sw_box.y,
                                sw_box.w,
                                sw_box.h,
                                remember,
                                remember_frac,
                                sw_fb,
                                accent_hex,
                                cont_a,
                            );
                            chrome::paint_pseudo3d_tilt_sheen(
                                window,
                                sw_box,
                                sw_box.h * 0.5,
                                fb_rem.pull,
                                cont_a,
                            );

                            // Subtle divider between option row and bottom action buttons
                            chrome::paint_menu_divider(
                                window,
                                card.x + inset_x,
                                btn_y - 9.0,
                                inner_w,
                                cont_a,
                            );

                            // Bottom action buttons: borderless accent primary + danger quit
                            paint_borderless_primary_button(
                                window,
                                r_min,
                                "最小化到托盘",
                                accent_hex,
                                fb_min,
                                cont_a,
                            );
                            chrome::paint_glass_button(
                                window,
                                r_quit,
                                "退出",
                                accent_hex,
                                false,
                                true,
                                fb_quit,
                                cont_a,
                            );
                        });
                    },
                )
                .size_full(),
            )
            .children(drag_regions.into_iter().map(|r| {
                div()
                    .absolute()
                    .left(px(r.x))
                    .top(px(r.y))
                    .w(px(r.w))
                    .h(px(r.h))
                    .window_control_area(WindowControlArea::Drag)
            }))
            .into_any_element()
    }
}

/// Computes a centered screen origin for the close confirmation dialog over `window`,
/// clamped to the active display's visible bounds so mini/album modes never clip it.
pub fn dialog_origin_for(window: &Window, cx: &App, dda_transparent: bool) -> (f32, f32) {
    let (dw, dh) = dialog_size(dda_transparent);
    let wb = window.bounds();
    let cx_win = f32::from(wb.origin.x) + f32::from(wb.size.width) * 0.5;
    let cy_win = f32::from(wb.origin.y) + f32::from(wb.size.height) * 0.5;
    let mut x = cx_win - dw * 0.5;
    let mut y = cy_win - dh * 0.5;
    if let Some(d) = window.display(cx) {
        let vb = d.visible_bounds();
        let min_x = f32::from(vb.origin.x) + 8.0;
        let min_y = f32::from(vb.origin.y) + 8.0;
        let max_x = (f32::from(vb.origin.x) + f32::from(vb.size.width) - dw - 8.0).max(min_x);
        let max_y = (f32::from(vb.origin.y) + f32::from(vb.size.height) - dh - 8.0).max(min_y);
        x = x.clamp(min_x, max_x);
        y = y.clamp(min_y, max_y);
    }
    (x, y)
}

pub fn dialog_bounds(origin: (f32, f32), dda_transparent: bool) -> gpui::Bounds<gpui::Pixels> {
    let (dw, dh) = dialog_size(dda_transparent);
    gpui::bounds(point(px(origin.0), px(origin.1)), size(px(dw), px(dh)))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dialog_size_adds_overlay_padding_only_for_dda() {
        assert_eq!(dialog_size(false), (CARD_W, CARD_H));
        assert_eq!(
            dialog_size(true),
            (
                CARD_W + ui_v2::OVERLAY_PAD_X * 2.0,
                CARD_H + ui_v2::OVERLAY_PAD_TOP + ui_v2::OVERLAY_PAD_BOT
            )
        );
    }

    #[test]
    fn close_choice_config_values() {
        assert_eq!(CloseChoice::MinimizeToTray.as_config_str(), "minimize");
        assert_eq!(CloseChoice::Quit.as_config_str(), "quit");
    }

    #[test]
    fn drag_regions_cover_title_bar_and_exclude_all_controls() {
        let card = Box4::new(24.0, 16.0, CARD_W, CARD_H);
        let inset_x = 16.0;
        let inner_w = card.w - inset_x * 2.0;
        let r_close = Box4::new(card.right() - inset_x - 16.5, card.y + 13.0, 26.0, 26.0);
        let r_rem = Box4::new(card.x + inset_x, card.y + 49.0, inner_w, 32.0);
        let btn_y = card.bottom() - 14.0 - 32.0;
        let btn_w = (inner_w - 10.0) * 0.5;
        let r_min = Box4::new(card.x + inset_x, btn_y, btn_w, 32.0);
        let r_quit = Box4::new(r_min.right() + 10.0, btn_y, btn_w, 32.0);
        // Visible `×` stroke right edge (inside 13px icon box with ~3px SVG padding) aligns flush with Quit right edge.
        let close_stroke_right = r_close.x + 6.5 + 10.0;
        assert!((close_stroke_right - r_quit.right()).abs() <= 1.0);
        assert!(r_close.right() <= card.right() - 6.0);
        let regions = drag_regions_for_card(card, [r_close, r_rem, r_min, r_quit]);
        assert!(regions.iter().any(|r| r.contains(card.x + 60.0, card.y + 24.0)));
        for ctl in [r_close, r_rem, r_min, r_quit] {
            let (cx, cy) = ctl.centre();
            assert!(!regions.iter().any(|r| r.contains(cx, cy)));
        }
    }
}
