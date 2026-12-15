use std::sync::Arc;

use gpui_kit::{
    Context, InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement, Render, Styled, Window, canvas, div,
};
use oly_ui::chrome;
use oly_ui::interaction::Feedback;
use oly_ui::win32_window;

use super::{SharedWallpaperBridge, WallpaperCommand};
use crate::player::desktop_lyrics::SharedDesktopBridge;
use crate::player::icons::{self, Icon};
use crate::player::model::{Box4, CoverLayout, ThemeMode};
use crate::player::ui_v2;


pub(super) const COVER_CARD_W: f32 = 228.0;
pub(super) const COVER_CARD_H: f32 = 150.0;
pub(super) const COVER_PAD: f32 = 0.0;

/// Compact Liquid Glass popover for toggling Wallpaper cover visibility, motion cover, and Fusion layout.
pub(super) struct WallpaperCoverPopover {
    wp_bridge: Arc<SharedWallpaperBridge>,
    dl_bridge: Arc<SharedDesktopBridge>,
    host: ui_v2::SidecarPopoverHost,
    cursor: Option<(f32, f32)>,
    row_fb: [Feedback; 3],
    sw_fracs: [f32; 3],
    sw_rubbers: [oly_ui::rubber::RubberStretch; 3],
    pressed_row: Option<usize>,
    card_rect: Box4,
}

impl WallpaperCoverPopover {
    pub(super) fn new(
        wp_bridge: Arc<SharedWallpaperBridge>,
        dl_bridge: Arc<SharedDesktopBridge>,
        cx: &mut Context<Self>,
    ) -> Self {
        let snap = dl_bridge.read_snapshot();
        let host = ui_v2::SidecarPopoverHost::new(
            snap.display.desktop_refraction,
            snap.display.theme_mode == ThemeMode::LiquidGlass,
            cx.focus_handle(),
        );
        Self {
            wp_bridge,
            dl_bridge,
            host,
            cursor: None,
            row_fb: [Feedback::default(); 3],
            sw_fracs: [
                if snap.display.show_cover { 1.0 } else { 0.0 },
                if snap.display.motion_cover { 1.0 } else { 0.0 },
                if snap.display.cover_layout == CoverLayout::Fusion { 1.0 } else { 0.0 },
            ],
            sw_rubbers: std::array::from_fn(|_| oly_ui::rubber::RubberStretch::default()),
            pressed_row: None,
            card_rect: Box4::new(COVER_PAD, COVER_PAD, COVER_CARD_W, COVER_CARD_H),
        }
    }

    fn row_rect(card: Box4, idx: usize) -> Box4 {
        Box4::new(
            card.x + 8.0,
            card.y + 12.0 + idx as f32 * 42.0,
            (card.w - 16.0).max(20.0),
            38.0,
        )
    }
}

impl Render for WallpaperCoverPopover {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (just_configured, should_close) = self.host.step_window(window, cx, false);
        if should_close {
            window.remove_window();
            return div().into_any_element();
        }
        if !win32_window::is_left_mouse_down() {
            if let Some(i) = self.pressed_row.take() {
                self.sw_rubbers[i].cancel();
            }
        } else if let Some(i) = self.pressed_row {
            if let Some((lx, ly)) = win32_window::cursor_in_window_logical(window) {
                self.cursor = Some((lx, ly));
                self.sw_rubbers[i].update(lx, ly);
            }
        }

        let (_, dt) = self.host.step_motion(33.0);
        let (pad_x, pad_top) = if self.host.dda_window {
            (ui_v2::OVERLAY_PAD_X, ui_v2::OVERLAY_PAD_TOP)
        } else {
            (COVER_PAD, COVER_PAD)
        };
        let card = Box4::new(pad_x, pad_top, COVER_CARD_W, COVER_CARD_H);
        self.card_rect = card;

        let snap = self.dl_bridge.read_snapshot();
        let states = [
            snap.display.show_cover,
            snap.display.motion_cover,
            snap.display.cover_layout == CoverLayout::Fusion,
        ];
        let mut fb_pending = false;
        let mut sw_pending = false;
        let sw_rate = 1.0 - (-dt as f32 / 55.0).exp();
        let safe_card = Box4::new(card.x + 4.0, card.y + 4.0, (card.w - 8.0).max(8.0), (card.h - 8.0).max(8.0));
        let mut sw_boxes = [Box4::default(); 3];
        let mut sw_pulls = [[0.0_f32; 2]; 3];
        for i in 0..3 {
            let r = Self::row_rect(card, i);
            let hot = self.cursor.is_some_and(|(mx, my)| r.contains(mx, my));
            fb_pending |= self.row_fb[i].step(hot, self.pressed_row == Some(i), dt);
            sw_pending |= self.sw_rubbers[i].step(dt);
            let target = if states[i] { 1.0_f32 } else { 0.0 };
            self.sw_fracs[i] += (target - self.sw_fracs[i]) * sw_rate;
            if (target - self.sw_fracs[i]).abs() < 0.002 {
                self.sw_fracs[i] = target;
            } else {
                sw_pending = true;
            }
            let base_track = Box4::new(r.right() - 42.0, r.y + (r.h - 19.0) * 0.5, 34.0, 19.0);
            sw_boxes[i] = self.sw_rubbers[i].deform_clamped(base_track, safe_card);
            sw_pulls[i] = self.sw_rubbers[i].clamped_pull_squeeze(base_track, safe_card).0;
        }

        let surf_a = self.host.motion.surface_alpha();
        let cont_a = self.host.motion.content_alpha();
        let theme_mode = snap.display.theme_mode;
        let panel_radius = 8.0_f32;
        let transparent_radius = snap.display.corner_radius.clamp(12.0, 22.0);
        let clear_transparent = self.host.clear_transparent;
        let accent_hex = snap.display.accent_hex;
        let row_fb = self.row_fb;
        let fracs = self.sw_fracs;
        let dda_enabled = self.host.dda_window && snap.display.desktop_refraction;
        let animating = just_configured
            || self.host.motion.pending()
            || fb_pending
            || sw_pending
            || self.pressed_row.is_some();
        let dda_frame = self.host.prepare_and_schedule(
            window,
            cx,
            card,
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
            .on_key_down(cx.listener(|_this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key.as_str() == "escape" {
                    window.remove_window();
                    cx.stop_propagation();
                }
            }))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
                this.cursor = Some((x, y));
                if let Some(i) = this.pressed_row {
                    this.sw_rubbers[i].update(x, y);
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    let (mx, my) = (f32::from(ev.position.x), f32::from(ev.position.y));
                    this.cursor = Some((mx, my));
                    let c = this.card_rect;
                    for i in 0..3 {
                        if Self::row_rect(c, i).contains(mx, my) {
                            this.pressed_row = Some(i);
                            this.sw_rubbers[i].begin(mx, my);
                            cx.notify();
                            return;
                        }
                    }
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseUpEvent, _, cx| {
                    let down = this.pressed_row.take();
                    let (mx, my) = (f32::from(ev.position.x), f32::from(ev.position.y));
                    if let Some(i) = down {
                        this.sw_rubbers[i].update(mx, my);
                        let was_click = this.sw_rubbers[i].release();
                        if was_click && Self::row_rect(this.card_rect, i).contains(mx, my) {
                            if i == 0 {
                                this.wp_bridge.push(WallpaperCommand::ToggleShowCover);
                            } else if i == 1 {
                                this.wp_bridge.push(WallpaperCommand::ToggleMotionCover);
                            } else if i == 2 {
                                this.wp_bridge.push(WallpaperCommand::ToggleFusionCover);
                            }
                        }
                    }
                    cx.notify();
                }),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, _, window, cx| {
                        chrome::with_theme_mode(theme_mode.to_ui(), || {
                            ui_v2::paint_sidecar_popover_backdrop(
                                window,
                                dda_frame,
                                card,
                                panel_radius,
                                transparent_radius,
                                theme_mode.to_ui(),
                                surf_a,
                                clear_transparent,
                            );
                            let items = [
                                ("显示封面", Icon::CoverArt, states[0], fracs[0]),
                                ("动态封面", Icon::MotionCover, states[1], fracs[1]),
                                ("融入背景", Icon::Wallpaper, states[2], fracs[2]),
                            ];
                            for (i, (label, icon, on, frac)) in items.iter().enumerate() {
                                let r = Self::row_rect(card, i);
                                let fb = row_fb[i];
                                chrome::paint_menu_row(
                                    window,
                                    r,
                                    label,
                                    fb,
                                    accent_hex,
                                    cont_a,
                                    chrome::MenuRowStyle {
                                        radius: 10.0,
                                        ..Default::default()
                                    },
                                    |window, icon_r, icon_col| {
                                        icons::paint(window, cx, *icon, icon_r, icon_col);
                                    },
                                );
                                let sw_box = sw_boxes[i];
                                let sw_pull = sw_pulls[i];
                                let sw_fb = Feedback { pull: [0.0, 0.0], squeeze: [0.0, 0.0], ..fb };
                                chrome::paint_pseudo3d_shadow(window, sw_box, sw_box.h * 0.5, sw_pull, cont_a);
                                chrome::paint_switch_with_accent(
                                    window,
                                    sw_box.x,
                                    sw_box.y,
                                    sw_box.w,
                                    sw_box.h,
                                    *on,
                                    *frac,
                                    sw_fb,
                                    accent_hex,
                                    cont_a,
                                );
                                chrome::paint_pseudo3d_tilt_sheen(window, sw_box, sw_box.h * 0.5, sw_pull, cont_a);
                            }
                        });
                    },
                )
                .size_full(),
            )
            .into_any_element()
    }
}
