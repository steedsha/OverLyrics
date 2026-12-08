use std::sync::{
    Arc,
    atomic::{AtomicBool, Ordering},
};
use std::time::Instant;

use gpui_kit::{
    Context, FocusHandle, InteractiveElement, IntoElement, KeyDownEvent, MouseButton,
    MouseDownEvent, MouseMoveEvent, MouseUpEvent, ParentElement, Render, ScrollDelta, ScrollEvent,
    Styled, Window, canvas, div,
};
use oly_ui::chrome;
use oly_ui::interaction::Feedback;
use oly_ui::panel_motion::PanelMotion;
use oly_ui::win32_window;

use super::{SharedWallpaperBridge, WallpaperCommand};
use crate::player::desktop_lyrics::{DesktopCommand, SharedDesktopBridge};
use crate::player::icons::{self, Icon};
use crate::player::model::{Box4, ThemeMode};
use crate::player::ui_v2;
use crate::player::view::offset_label;


const MORE_CARD_W: f32 = 248.0;
const MORE_CARD_H: f32 = 194.0;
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
    focus: FocusHandle,
    open_picker_flag: Arc<AtomicBool>,
    open_cover_flag: Arc<AtomicBool>,
    closed_flag: Arc<AtomicBool>,
    motion: PanelMotion,
    pressed_row: Option<usize>,
    pressed_stepper: Option<i32>,
    sync_repeat: oly_ui::interaction::StepperRepeat,
    cursor: Option<(f32, f32)>,
    row_fb: [Feedback; 5],
    minus_fb: Feedback,
    plus_fb: Feedback,
    card_rect: Box4,
    dda_window: bool,
    clear_transparent: bool,
    dda_glass: ui_v2::SidecarDdaGlass,
    was_active: bool,
    configured: bool,
    started: Instant,
    last_ms: f64,
}

impl WallpaperMorePopover {
    pub(super) fn new(
        wp_bridge: Arc<SharedWallpaperBridge>,
        dl_bridge: Arc<SharedDesktopBridge>,
        open_picker_flag: Arc<AtomicBool>,
        open_cover_flag: Arc<AtomicBool>,
        closed_flag: Arc<AtomicBool>,
        cx: &mut Context<Self>,
    ) -> Self {
        let snap = dl_bridge.read_snapshot();
        let dda_window = snap.display.desktop_refraction;
        let clear_transparent = !dda_window && snap.display.theme_mode == ThemeMode::LiquidGlass;
        Self {
            wp_bridge,
            dl_bridge,
            focus: cx.focus_handle(),
            open_picker_flag,
            open_cover_flag,
            closed_flag,
            motion: PanelMotion::default(),
            pressed_row: None,
            pressed_stepper: None,
            sync_repeat: oly_ui::interaction::StepperRepeat::default(),
            cursor: None,
            row_fb: [Feedback::default(); 5],
            minus_fb: Feedback::default(),
            plus_fb: Feedback::default(),
            card_rect: Box4::new(MORE_PAD, MORE_PAD, MORE_CARD_W, MORE_CARD_H),
            dda_window,
            clear_transparent,
            dda_glass: ui_v2::SidecarDdaGlass::default(),
            was_active: false,
            configured: false,
            started: Instant::now(),
            last_ms: 0.0,
        }
    }

    fn row_rect(card: Box4, idx: usize) -> Box4 {
        Box4::new(
            card.x + 7.0,
            card.y + 7.0 + idx as f32 * 36.0,
            (card.w - 14.0).max(20.0),
            34.0,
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
        } else if self.was_active {
            self.closed_flag.store(true, Ordering::SeqCst);
            window.remove_window();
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

        let now = self.started.elapsed().as_secs_f64() * 1000.0;
        let dt = (now - self.last_ms).clamp(1.0, 80.0);
        self.last_ms = now;
        self.motion.step(true, dt);

        if self.sync_repeat.is_active() {
            if self.pressed_stepper.is_some() && win32_window::is_left_mouse_down() {
                self.sync_repeat.set_shift(win32_window::is_shift_down());
                let step = self.sync_repeat.step(now);
                if step != 0 {
                    self.dl_bridge.push(DesktopCommand::SyncNudge(step as i64 * 200));
                }
            } else {
                self.sync_repeat.cancel();
            }
        }

        let (pad_x, pad_top) = if self.dda_window {
            (ui_v2::OVERLAY_PAD_X, ui_v2::OVERLAY_PAD_TOP)
        } else {
            (MORE_PAD, MORE_PAD)
        };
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

        let surf_a = self.motion.surface_alpha();
        let cont_a = self.motion.content_alpha();
        let theme_mode = snap.display.theme_mode;
        let panel_radius = 8.0_f32;
        let transparent_radius = snap.display.corner_radius.clamp(12.0, 22.0);
        let clear_transparent = self.clear_transparent;
        let sync_text = offset_label(snap.sync_offset_ms);
        let row_fb = self.row_fb;
        let minus_fb = self.minus_fb;
        let plus_fb = self.plus_fb;
        let dda_enabled = self.dda_window && snap.display.desktop_refraction;
        let dda_frame = self.dda_glass.prepare_popover(
            window,
            dda_enabled,
            card,
            16.0,
            snap.display.panel_glass_preset,
            theme_mode.to_ui(),
            surf_a,
        );
        let animating = just_configured
            || self.motion.pending()
            || fb_pending
            || self.pressed_row.is_some()
            || self.pressed_stepper.is_some()
            || self.sync_repeat.is_active();
        ui_v2::SidecarDdaGlass::schedule_popover_refresh(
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
                    this.closed_flag.store(true, Ordering::SeqCst);
                    window.remove_window();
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
                        let now_ms = this.started.elapsed().as_secs_f64() * 1000.0;
                        this.sync_repeat.begin(-1, now_ms, win32_window::is_shift_down());
                        cx.notify();
                        return;
                    }
                    if p_r.contains(mx, my) {
                        this.pressed_stepper = Some(1);
                        let now_ms = this.started.elapsed().as_secs_f64() * 1000.0;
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
                            match i {
                                1 => {
                                    this.open_picker_flag.store(true, Ordering::SeqCst);
                                }
                                2 => {
                                    this.open_cover_flag.store(true, Ordering::SeqCst);
                                }
                                3 => {
                                    this.wp_bridge.push(WallpaperCommand::SwitchToDesktopLyrics);
                                }
                                4 => {
                                    this.wp_bridge.push(WallpaperCommand::OpenSettings);
                                }
                                _ => {}
                            }
                            window.remove_window();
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
                            if let Some(frame) = dda_frame {
                                ui_v2::paint_sidecar_dda_glass(window, frame);
                            } else {
                                ui_v2::paint_popover_fallback(
                                    window,
                                    card,
                                    panel_radius,
                                    transparent_radius,
                                    theme_mode.to_ui(),
                                    surf_a,
                                    clear_transparent,
                                );
                            }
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
                                        card.x + 12.0,
                                        r.y - 1.5,
                                        (card.w - 24.0).max(20.0),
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
                                        interactive: i > 0,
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
