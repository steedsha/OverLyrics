use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};

use gpui_kit::{
    Context, InteractiveElement, IntoElement, KeyDownEvent, MouseButton, MouseDownEvent,
    MouseMoveEvent, MouseUpEvent, ParentElement, Render, ScrollDelta, ScrollEvent, Styled, Window,
    canvas, div,
};
use oly_ui::chrome;
use oly_ui::interaction::Feedback;
use oly_ui::win32_window;

use super::{SharedWallpaperBridge, WallpaperCommand};
use crate::player::desktop_lyrics::{DesktopCommand, SharedDesktopBridge};
use crate::player::icons::{self, Icon};
use crate::player::model::Box4;
use crate::player::ui_v2;
use crate::player::view::offset_label;


const MORE_CARD_W: f32 = 268.0;
const MORE_CARD_H: f32 = 210.0;
const MORE_PAD: f32 = 0.0;
pub(super) const MORE_WIN_W: f32 = MORE_CARD_W + MORE_PAD * 2.0;
pub(super) const MORE_WIN_H: f32 = MORE_CARD_H + MORE_PAD * 2.0;

/// Liquid-glass More popover for Wallpaper Mode with bounded elastic drag:
/// 1. 歌词同步 (- / offset / +, ±200ms matching main window)
/// 2. 歌词版本 (opens 420px shared DesktopLyricsPickerPopover)
/// 3. 封面状态 (opens compact Display Cover / Motion Cover switches)
/// 4. 桌面歌词 (coexists with wallpaper mode)
/// 5. 设置 (opens standalone Settings window)
pub(super) struct WallpaperMorePopover {
    wp_bridge: Arc<SharedWallpaperBridge>,
    dl_bridge: Arc<SharedDesktopBridge>,
    host: ui_v2::SidecarPopoverHost,
    bar_weak: gpui_kit::WeakEntity<super::control_bar::WallpaperControlBar>,
    cover_open_flag: Arc<AtomicBool>,
    picker_open_flag: Arc<AtomicBool>,
    closed_flag: Arc<AtomicBool>,
    pressed_row: Option<usize>,
    pressed_stepper: Option<i32>,
    sync_repeat: oly_ui::interaction::StepperRepeat,
    cursor: Option<(f32, f32)>,
    hover_gate: ui_v2::HoverSubmenuGate<usize>,
    row_fb: [Feedback; 5],
    minus_fb: Feedback,
    plus_fb: Feedback,
    card_rect: Box4,
}

impl WallpaperMorePopover {
    pub(super) fn new(
        wp_bridge: Arc<SharedWallpaperBridge>,
        dl_bridge: Arc<SharedDesktopBridge>,
        bar_weak: gpui_kit::WeakEntity<super::control_bar::WallpaperControlBar>,
        cover_open_flag: Arc<AtomicBool>,
        picker_open_flag: Arc<AtomicBool>,
        closed_flag: Arc<AtomicBool>,
        cx: &mut Context<Self>,
    ) -> Self {
        let snap = dl_bridge.read_snapshot();
        let host = ui_v2::SidecarPopoverHost::new(
            snap.display.desktop_refraction,
            cx.focus_handle(),
        );
        Self {
            wp_bridge,
            dl_bridge,
            host,
            bar_weak,
            cover_open_flag,
            picker_open_flag,
            closed_flag,
            pressed_row: None,
            pressed_stepper: None,
            sync_repeat: oly_ui::interaction::StepperRepeat::default(),
            cursor: None,
            hover_gate: ui_v2::HoverSubmenuGate::default(),
            row_fb: [Feedback::default(); 5],
            minus_fb: Feedback::default(),
            plus_fb: Feedback::default(),
            card_rect: Box4::new(MORE_PAD, MORE_PAD, MORE_CARD_W, MORE_CARD_H),
        }
    }

    fn row_rect(card: Box4, idx: usize) -> Box4 {
        let extra = if idx == 4 { 6.0 } else { 0.0 };
        Box4::new(
            card.x + 8.0,
            card.y + 8.0 + idx as f32 * 38.0 + extra,
            (card.w - 16.0).max(20.0),
            36.0,
        )
    }

    fn stepper_rects(row: Box4) -> (Box4, Box4) {
        let btn_h = 22.0;
        let btn_y = row.y + (row.h - btn_h) * 0.5;
        let plus = Box4::new(row.right() - 28.0, btn_y, 24.0, btn_h);
        let minus = Box4::new(row.right() - 108.0, btn_y, 24.0, btn_h);
        (minus, plus)
    }
}

impl Render for WallpaperMorePopover {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let cover_open = self.cover_open_flag.load(Ordering::SeqCst);
        let picker_open = self.picker_open_flag.load(Ordering::SeqCst);
        let child_open = cover_open || picker_open;
        let (just_configured, should_close) =
            self.host.step_window(window, cx, self.pressed_stepper.is_some() || child_open);
        if just_configured {
            self.hover_gate = ui_v2::HoverSubmenuGate::default();
            self.cursor = None;
        }
        if self.host.check_cascade_blur(window, child_open && self.pressed_stepper.is_none()) {
            let bar = self.bar_weak.clone();
            cx.defer(move |cx| {
                let _ = bar.update(cx, |b, cx| b.dismiss_cascade_if_inactive(cx));
            });
        }
        if should_close {
            let bar = self.bar_weak.clone();
            cx.defer(move |cx| {
                let _ = bar.update(cx, |b, cx| b.close_side_popovers(cx));
            });
            self.closed_flag.store(true, Ordering::SeqCst);
            self.host.hide_window(window);
            return div().into_any_element();
        }
        if !win32_window::is_left_mouse_down() {
            self.pressed_row = None;
            self.pressed_stepper = None;
            self.sync_repeat.cancel();
        } else if self.pressed_row.is_some() || self.pressed_stepper.is_some() {
            if let Some((lx, ly)) = win32_window::cursor_in_window_logical(window) {
                self.cursor = Some((lx, ly));
            }
        }

        let (now, dt) = self.host.step_motion(80.0);

        let step = ui_v2::step_held_repeat(&mut self.sync_repeat, self.pressed_stepper.is_some(), now);
        if step != 0 {
            self.dl_bridge.push(DesktopCommand::SyncNudge(step as i64 * 200));
        }

        let (pad_x, pad_top, _) = self.host.card_padding(MORE_PAD);
        let card = Box4::new(pad_x, pad_top, MORE_CARD_W, MORE_CARD_H);
        self.card_rect = card;

        let snap = self.dl_bridge.read_snapshot();
        let row0 = Self::row_rect(card, 0);
        let (minus_r, plus_r) = Self::stepper_rects(row0);

        let mut fb_pending = self.minus_fb.step(
            self.cursor.is_some_and(|(mx, my)| minus_r.contains(mx, my)),
            self.pressed_stepper == Some(-1),
            dt,
        );
        fb_pending |= self.plus_fb.step(
            self.cursor.is_some_and(|(mx, my)| plus_r.contains(mx, my)),
            self.pressed_stepper == Some(1),
            dt,
        );
        for i in 0..5 {
            let r = Self::row_rect(card, i);
            let hot = i > 0 && self.cursor.is_some_and(|(mx, my)| r.contains(mx, my));
            fb_pending |= self.row_fb[i].step(hot, self.pressed_row == Some(i), dt);
        }

        let surf_a = self.host.motion.surface_alpha();
        let cont_a = self.host.motion.content_alpha();
        let theme_mode = snap.display.theme_mode;
        let panel_radius = 8.0_f32;
        let sync_text = offset_label(snap.sync_offset_ms);
        let lyrics_summary = snap
            .candidates
            .iter()
            .find(|c| c.selected)
            .and_then(|c| c.timing_badge)
            .unwrap_or("");
        let cover_summary = if !snap.display.show_cover {
            "已隐藏"
        } else if snap.display.motion_cover {
            if snap.display.cover_layout == crate::player::model::CoverLayout::Classic {
                "动态 · 经典"
            } else {
                "动态 · 融合"
            }
        } else if snap.display.cover_layout == crate::player::model::CoverLayout::Classic {
            "静态 · 经典"
        } else {
            "静态 · 融合"
        };
        let row_fb = self.row_fb;
        let minus_fb = self.minus_fb;
        let plus_fb = self.plus_fb;
        let cover_row = Self::row_rect(card, 2);
        let live_cursor = win32_window::cursor_in_window_logical(window);
        let hovered_sub = live_cursor
            .and_then(|(mx, my)| cover_row.contains(mx, my).then_some(2usize));
        let open_sub = cover_open.then_some(2usize);
        let cursor_in_parent = live_cursor.is_some_and(|(mx, my)| card.contains(mx, my));
        let (gate_act, gate_pending) =
            self.hover_gate
                .step(hovered_sub, open_sub, cursor_in_parent, now);
        match gate_act {
            ui_v2::HoverSubmenuAction::Open(_) => {
                let wb = window.bounds();
                let more_screen = Box4::new(
                    f32::from(wb.origin.x) + card.x,
                    f32::from(wb.origin.y) + card.y,
                    card.w,
                    card.h,
                );
                let row_cy = f32::from(wb.origin.y) + cover_row.centre().1;
                let bar = self.bar_weak.clone();
                window.defer(cx, move |w, cx| {
                    let _ = bar.update(cx, |b, cx| b.open_cover_side(more_screen, row_cy, false, w, cx));
                });
            }
            ui_v2::HoverSubmenuAction::Close => {
                let bar = self.bar_weak.clone();
                cx.defer(move |cx| {
                    let _ = bar.update(cx, |b, cx| b.close_cover_hover(cx));
                });
            }
            ui_v2::HoverSubmenuAction::None => {}
        }
        let dda_enabled = self.host.dda_window && snap.display.desktop_refraction;
        let animating = just_configured
            || self.host.motion.pending()
            || fb_pending
            || gate_pending
            || self.pressed_row.is_some()
            || self.pressed_stepper.is_some()
            || self.sync_repeat.is_active();
        let dda_frame = self.host.prepare_and_schedule(
            window,
            cx,
            card,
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
                    let bar = this.bar_weak.clone();
                    cx.defer(move |cx| {
                        let _ = bar.update(cx, |b, cx| b.close_side_popovers(cx));
                    });
                    this.closed_flag.store(true, Ordering::SeqCst);
                    this.host.hide_window(window);
                    cx.stop_propagation();
                }
            }))
            .on_scroll(cx.listener(move |this, ev: &ScrollEvent, _, cx| {
                let (mx, my) = (f32::from(ev.position.x), f32::from(ev.position.y));
                if !Self::row_rect(this.card_rect, 0).contains(mx, my) {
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
                this.dl_bridge.push(DesktopCommand::SyncNudge(dir * mult * 200));
                cx.notify();
            }))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
                this.cursor = Some((x, y));
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    let (mx, my) = (f32::from(ev.position.x), f32::from(ev.position.y));
                    this.cursor = Some((mx, my));
                    let c = this.card_rect;
                    let r0 = Self::row_rect(c, 0);
                    let (m_r, p_r) = Self::stepper_rects(r0);
                    if m_r.contains(mx, my) {
                        this.pressed_stepper = Some(-1);
                        let now_ms = this.host.elapsed_ms();
                        this.sync_repeat.begin(-1, now_ms, win32_window::is_shift_down());
                        cx.notify();
                        return;
                    }
                    if p_r.contains(mx, my) {
                        this.pressed_stepper = Some(1);
                        let now_ms = this.host.elapsed_ms();
                        this.sync_repeat.begin(1, now_ms, win32_window::is_shift_down());
                        cx.notify();
                        return;
                    }
                    for i in 1..5 {
                        if Self::row_rect(c, i).contains(mx, my) {
                            this.pressed_row = Some(i);
                            cx.notify();
                            return;
                        }
                    }
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseUpEvent, window, cx| {
                    let (mx, my) = (f32::from(ev.position.x), f32::from(ev.position.y));
                    if let Some(dir) = this.pressed_stepper.take() {
                        let r0 = Self::row_rect(this.card_rect, 0);
                        let (m_r, p_r) = Self::stepper_rects(r0);
                        let still_inside = if dir < 0 {
                            m_r.contains(mx, my)
                        } else {
                            p_r.contains(mx, my)
                        };
                        let step = this.sync_repeat.finish_click(dir, win32_window::is_shift_down());
                        if still_inside && step != 0 {
                            this.dl_bridge.push(DesktopCommand::SyncNudge(step as i64 * 200));
                        }
                        cx.notify();
                        return;
                    }
                    let down = this.pressed_row.take();
                    if let Some(i) = down {
                        if Self::row_rect(this.card_rect, i).contains(mx, my) {
                            let wb = window.bounds();
                            let more_screen = Box4::new(
                                f32::from(wb.origin.x) + this.card_rect.x,
                                f32::from(wb.origin.y) + this.card_rect.y,
                                this.card_rect.w,
                                this.card_rect.h,
                            );
                            let bar = this.bar_weak.clone();
                            match i {
                                1 => {
                                    window.defer(cx, move |w, cx| {
                                        let _ = bar.update(cx, |b, cx| b.toggle_picker_side(more_screen, w, cx));
                                    });
                                }
                                2 => {
                                    let row_cy = f32::from(wb.origin.y) + Self::row_rect(this.card_rect, 2).centre().1;
                                    window.defer(cx, move |w, cx| {
                                        let _ = bar.update(cx, |b, cx| b.open_cover_side(more_screen, row_cy, true, w, cx));
                                    });
                                }
                                3 => {
                                    cx.defer(move |cx| {
                                        let _ = bar.update(cx, |b, cx| b.close_side_popovers(cx));
                                    });
                                    this.wp_bridge.push(WallpaperCommand::SwitchToDesktopLyrics);
                                    this.host.hide_window(window);
                                }
                                4 => {
                                    cx.defer(move |cx| {
                                        let _ = bar.update(cx, |b, cx| b.close_side_popovers(cx));
                                    });
                                    this.wp_bridge.push(WallpaperCommand::OpenSettings);
                                    this.host.hide_window(window);
                                }
                                _ => {}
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
                                oly_ui::glass::GlassRole::Popover,
                                theme_mode.to_ui(),
                                surf_a,
                            );
                            let rows: [(&str, Icon, bool); 5] = [
                                ("歌词同步", Icon::Sync, false),
                                ("歌词版本", Icon::List, true),
                                ("封面状态", Icon::MotionCover, true),
                                ("桌面歌词", Icon::DesktopLyrics, false),
                                ("设置", Icon::Settings, false),
                            ];
                            for (i, (label, icon, has_chevron)) in rows.iter().enumerate() {
                                let r = Self::row_rect(card, i);
                                let fb = row_fb[i];
                                if i == 4 {
                                    chrome::paint_menu_divider(
                                        window,
                                        card.x + 16.0,
                                        r.y - 4.0,
                                        (card.w - 32.0).max(20.0),
                                        cont_a,
                                    );
                                }
                                chrome::paint_menu_row(
                                    window,
                                    r,
                                    label,
                                    fb,
                                    0,
                                    cont_a,
                                    chrome::MenuRowStyle {
                                        radius: 16.0,
                                        interactive: i > 0,
                                        selected: (i == 1 && picker_open) || (i == 2 && cover_open),
                                        trailing: if *has_chevron {
                                            chrome::MenuRowTrailing::Chevron
                                        } else {
                                            chrome::MenuRowTrailing::None
                                        },
                                        ..Default::default()
                                    },
                                    |window, icon_r, icon_col| {
                                        icons::paint(window, cx, *icon, icon_r, icon_col);
                                    },
                                );
                                let summary = match i {
                                    1 => lyrics_summary,
                                    2 => cover_summary,
                                    _ => "",
                                };
                                if !summary.is_empty() {
                                    let sw = chrome::measure(window, summary, 11.0, 500.0).0;
                                    chrome::paint_text_vcentred(
                                        window,
                                        summary,
                                        r.right() - 22.0 - sw,
                                        r.centre().1,
                                        11.0,
                                        500.0,
                                        chrome::text((0.46 + 0.14 * fb.hover) * cont_a),
                                    );
                                }
                                if i == 0 {
                                    chrome::paint_stepper(
                                        window,
                                        minus_r,
                                        plus_r,
                                        minus_fb,
                                        plus_fb,
                                        &sync_text,
                                        true,
                                        cont_a,
                                    );
                                }
                            }
                        });
                    },
                )
                .size_full(),
            )
            .into_any_element()
    }
}
