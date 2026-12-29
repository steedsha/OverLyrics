//! Desktop lyrics frame render pipeline, split by job across submodules:
//! - [`layout`]: horizontal/vertical multi-line spring layout & overflow scrolling
//! - [`amll_scene`]: native AMLL D3D11 scene assembly and rendering
//! - [`paint`]: GPUI canvas paint pass (hover frame, toolbar, AMLL/classic lyrics, overlays)

mod amll_scene;
mod layout;
mod paint;

use super::*;
use paint::{DesktopPaintArgs, paint_desktop_canvas};

impl DesktopLyricsView {
    fn sync_window_and_lock(
        &mut self,
        now: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let bridge_locked = self.bridge.read_cfg().locked;
        if bridge_locked != self.cfg.locked {
            self.set_locked(bridge_locked, now, cx);
        }

        let mut os_cursor_inside = self.cursor.is_some();
        if let Some(hwnd) = win32_window::hwnd_from_window(window) {
            if !self.configured_hwnd {
                self.configured_hwnd = true;
                window.defer(cx, move |_, _| {
                    win32_window::configure_desktop_overlay(hwnd);
                });
            }
            os_cursor_inside = win32_window::cursor_in_window(hwnd);
            if !os_cursor_inside && self.pressed_btn.is_none() {
                self.cursor = None;
            }
            let hc = self.hotkey.counter.load(Ordering::SeqCst);
            if hc != self.last_hotkey_count {
                self.last_hotkey_count = hc;
                self.set_locked(!self.cfg.locked, now, cx);
            }
            if self.applied_click_through != Some(self.cfg.locked) {
                let want_locked = self.cfg.locked;
                self.applied_click_through = Some(want_locked);
                window.defer(cx, move |_, _| {
                    win32_window::set_click_through(hwnd, want_locked);
                });
            }
        }
        if self.pressed_btn.is_some() && !win32_window::is_left_mouse_down() {
            self.pressed_btn = None;
            self.press_gesture.cancel();
        }
        os_cursor_inside
    }

    fn attach_pointer_handlers(
        active_cursor: CursorStyle,
        cx: &mut Context<Self>,
    ) -> gpui::Div {
        div()
            .size_full()
            .bg(gpui::transparent_black())
            .cursor(active_cursor)
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
                this.cursor = Some((x, y));
                if this.pressed_btn.is_some() {
                    this.press_gesture.update(x, y);
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    if this.cfg.locked {
                        return;
                    }
                    let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
                    if let Some((btn, _rect)) = this.hit_button(x, y) {
                        this.pressed_btn = Some(btn);
                        this.press_gesture.begin(x, y);
                    } else if let Some(cpos) = win32_window::cursor_screen_pos() {
                        this.hide_popovers(cx);
                        let wb = window.bounds();
                        let origin = (f32::from(wb.origin.x), f32::from(wb.origin.y));
                        let vp = window.viewport_size();
                        let (vw, vh) = (f32::from(vp.width), f32::from(vp.height));
                        let edges = Self::hit_resize_edges(
                            x,
                            y,
                            vw,
                            vh,
                            this.cfg.orientation.is_taskbar(),
                        );
                        this.last_origin = Some(origin);
                        this.last_size = Some((vw, vh));
                        if edges.any() {
                            let sf = window.scale_factor().max(0.5);
                            let start_rect_phys = win32_window::hwnd_from_window(window)
                                .and_then(win32_window::window_rect_physical)
                                .unwrap_or((
                                    (origin.0 * sf).round() as i32,
                                    (origin.1 * sf).round() as i32,
                                    (vw * sf).round() as i32,
                                    (vh * sf).round() as i32,
                                ));
                            this.resize = Some(ResizeState {
                                edges,
                                start_cursor_phys: cpos,
                                start_rect_phys,
                                last_applied_phys: start_rect_phys,
                            });
                        } else {
                            this.drag = Some(DragState {
                                start_cursor_phys: cpos,
                                start_origin_logical: origin,
                                snapped_x: false,
                                snapped_y: false,
                            });
                        }
                    }
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseUpEvent, window, cx| {
                    let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
                    this.press_gesture.update(x, y);
                    if let Some(btn) = this.pressed_btn.take() {
                        let hit = this.hit_button(x, y);
                        let same = hit.is_some_and(|(b, _)| b == btn);
                        if this.press_gesture.release(same) {
                            if let Some((_, rect)) = hit {
                                this.handle_button(btn, rect, window, cx);
                            }
                        }
                    } else {
                        this.press_gesture.cancel();
                    }
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    if this.cfg.locked {
                        return;
                    }
                    let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
                    let vp = window.viewport_size();
                    let vh = f32::from(vp.height).max(1.0);
                    let anchor = Box4::new((x - 10.0).max(0.0), y.min(vh), 20.0, 20.0);
                    this.toggle_more_popover(anchor, window, cx);
                    cx.notify();
                }),
            )
    }
}

impl Render for DesktopLyricsView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.parent.upgrade().is_none() {
            self.close_popovers(cx);
            window.remove_window();
            return div().into_any_element();
        }
        let now = self.now_ms();
        let dt = (now - self.last_ms).clamp(1.0, 33.0);
        self.last_ms = now;

        // Throttle cross-window parent sync to ~20Hz (50ms) so high-refresh local interpolation
        // stays silky smooth without thrashing the main window on every 120Hz frame.
        if now - self.last_parent_tick_ms >= 50.0 {
            self.last_parent_tick_ms = now;
            let parent = self.parent.clone();
            window.defer(cx, move |_, cx| {
                let _ = parent.update(cx, |pv, _| {
                    pv.tick_live_for_desktop();
                });
            });
        }

        if self.drain_popover_actions(window, cx) {
            return div().into_any_element();
        }

        let os_cursor_inside = self.sync_window_and_lock(now, window, cx);

        let sf = window.scale_factor();
        let vp = window.viewport_size();
        let win_w = f32::from(vp.width).max(1.0);
        let win_h = f32::from(vp.height).max(1.0);

        let (tb_vis, tb_slide_y) = self.sync_taskbar_docking(now, dt, sf, window, cx);
        let (snap_guide_x, snap_guide_y) = self.step_drag_and_resize(sf, win_w, win_h, window, cx);

        let snap = self.bridge.read_snapshot();
        window.set_max_frame_interval(crate::player::model::effective_frame_interval(
            snap.display.max_fps,
            window.refresh_interval(cx),
        ));
        let live_pos_ms = if snap.playing {
            let elapsed = snap.sampled_at.elapsed().as_secs_f64() * 1000.0;
            snap.position_ms + elapsed.clamp(0.0, 250.0)
        } else {
            snap.position_ms
        };
        let track_diff = snap.track_title != self.last_track_title
            || snap.track_artist != self.last_track_artist;
        let track_changed = (!self.last_track_title.is_empty()
            || !self.last_track_artist.is_empty())
            && track_diff;
        if track_diff {
            self.last_track_title.clear();
            self.last_track_title.push_str(&snap.track_title);
            self.last_track_artist.clear();
            self.last_track_artist.push_str(&snap.track_artist);
        }
        let mut amll_snap_instant = track_changed;
        if track_changed {
            self.last_live_pos_ms = None;
            self.amll_row_springs.clear();
            self.amll_bg_alpha.clear();
            self.amll_row_scales.clear();
            self.amll_prev_rows.clear();
            self.amll_exiting.clear();
            self.vert_col_springs.clear();
            self.vert_col_alpha.clear();
            self.vert_col_scrolls.clear();
            self.vert_multi_cache.clear();
            self.vert_prev_cols.clear();
            self.vert_exiting_cols.clear();
        }
        if let Some(prev_pos) = self.last_live_pos_ms {
            if (live_pos_ms - prev_pos).abs() > 1500.0 {
                amll_snap_instant = true;
            }
        }
        self.last_live_pos_ms = Some(live_pos_ms);
        if snap.active_row_index != self.last_row_idx {
            let prev_idx = self.last_row_idx;
            let first = prev_idx.is_none();
            self.last_row_idx = snap.active_row_index;
            self.line_fade_start_ms = if first { now - 1000.0 } else { now };
            self.vert_main_scroll = 0.0;
            self.vert_trans_scroll = 0.0;
            self.horiz_main_scroll = 0.0;
            self.horiz_trans_scroll = 0.0;
            if first && self.amll_prev_rows.is_empty() && self.vert_prev_cols.is_empty() {
                amll_snap_instant = true;
            }
        }
        let line_fade = ((now - self.line_fade_start_ms) / 180.0).clamp(0.0, 1.0) as f32;

        self.play_morph
            .set_target_position(if snap.playing { 1.0 } else { 0.0 });
        self.play_morph.update(dt / 1000.0);
        let play_morph = self.play_morph.position().clamp(0.0, 1.0) as f32;

        self.interlude_dots.set_playing(snap.playing);
        self.interlude_dots.sync_clock(live_pos_ms);
        if snap.active_row.is_none() {
            if let Some((s, e)) = snap.interlude_range {
                if self.last_interlude != Some((s, e)) {
                    self.last_interlude = Some((s, e));
                    self.interlude_dots
                        .set_interlude(s, e, live_pos_ms, false, 0);
                }
            } else if self.last_interlude.is_some() {
                self.last_interlude = None;
                self.interlude_dots.clear_interlude(false);
            }
        } else if self.last_interlude.is_some() {
            self.last_interlude = None;
            self.interlude_dots.clear_interlude(false);
        }
        self.interlude_dots.update(dt);
        let interlude_snap = self.interlude_dots.visible_snapshot().map(|(s, _, _)| s);

        let (any_popover_open, volume_open, more_open) = self.prune_closed_popovers(cx);
        #[cfg(feature = "qa-capture")]
        let force_hover = self.qa_force_hover;
        #[cfg(not(feature = "qa-capture"))]
        let force_hover = false;
        let hovering = !self.cfg.locked
            && (os_cursor_inside
                || force_hover
                || self.drag.is_some()
                || self.resize.is_some()
                || self.pressed_btn.is_some()
                || any_popover_open);
        if hovering {
            self.leave_at_ms = None;
            if force_hover {
                self.hover_alpha = 1.0;
            } else {
                self.hover_alpha = (self.hover_alpha + (dt as f32) / 220.0).clamp(0.0, 1.0);
            }
        } else {
            let leave_at = *self.leave_at_ms.get_or_insert(now);
            if self.cfg.locked || now - leave_at >= 220.0 {
                self.hover_alpha = (self.hover_alpha - (dt as f32) / 260.0).clamp(0.0, 1.0);
            }
        }

        let orient = self.cfg.orientation;
        let is_taskbar = orient.is_taskbar();
        let show_trans = self.cfg.show_translation;
        let auto_scroll = self.cfg.auto_scroll;
        let has_active_trans = show_trans
            && snap
                .active_row
                .as_ref()
                .is_some_and(|r| !r.translation.trim().is_empty());
        let font_size = if is_taskbar {
            if has_active_trans {
                (win_h * 0.35).clamp(12.5, 18.0)
            } else {
                (win_h * 0.44).clamp(14.5, 22.0)
            }
        } else {
            self.cfg.font_size
        };
        let text_color = self.cfg.text_color;
        let hover_alpha = smoothstep01(self.hover_alpha);

        let (in_top_half, in_right_half) = if let Some(((wl, wt, wr, wb_p), (ml, mt, mr, mb))) =
            win32_window::hwnd_from_window(window)
                .and_then(win32_window::window_monitor_work_rect_physical)
        {
            // Compare physical centers directly so multi-monitor & mixed-DPI scales never skew.
            ((wt + wb_p) < (mt + mb), (wl + wr) >= (ml + mr))
        } else {
            let wb = window.bounds();
            let (disp_x, disp_y, disp_w, disp_h) = window
                .display(cx)
                .map(|d| {
                    let b = d.visible_bounds();
                    (
                        f32::from(b.origin.x),
                        f32::from(b.origin.y),
                        f32::from(b.size.width),
                        f32::from(b.size.height),
                    )
                })
                .unwrap_or((0.0, 0.0, 1920.0, 1080.0));
            let win_x = self.last_origin.map(|o| o.0).unwrap_or_else(|| f32::from(wb.origin.x));
            let win_y = self.last_origin.map(|o| o.1).unwrap_or_else(|| f32::from(wb.origin.y));
            (
                (win_y + win_h * 0.5) < (disp_y + disp_h * 0.5),
                (win_x + win_w * 0.5) >= (disp_x + disp_w * 0.5),
            )
        };
        let target_bar_side =
            layout::desktop_toolbar_side_target(orient, in_top_half, in_right_half);
        if !self.bar_side_inited {
            self.bar_side_inited = true;
            self.bar_side_blend = target_bar_side;
        } else {
            let step = (dt as f32) / 340.0;
            if self.bar_side_blend < target_bar_side {
                self.bar_side_blend = (self.bar_side_blend + step).min(target_bar_side);
            } else if self.bar_side_blend > target_bar_side {
                self.bar_side_blend = (self.bar_side_blend - step).max(target_bar_side);
            }
        }
        let bar_side_t = smoothstep01(self.bar_side_blend);

        let target_trans_right = if in_right_half { 1.0_f32 } else { 0.0_f32 };
        if !self.trans_side_inited {
            self.trans_side_inited = true;
            self.trans_right_blend = target_trans_right;
        } else {
            let step = (dt as f32) / 320.0;
            if self.trans_right_blend < target_trans_right {
                self.trans_right_blend = (self.trans_right_blend + step).min(target_trans_right);
            } else if self.trans_right_blend > target_trans_right {
                self.trans_right_blend = (self.trans_right_blend - step).max(target_trans_right);
            }
        }
        let _trans_right_t = smoothstep01(self.trans_right_blend);

        let btn_specs: [(Btn, Icon); Btn::COUNT] = [
            (Btn::Lock, Icon::Lock),
            (Btn::Volume, Icon::Volume),
            (Btn::Prev, Icon::Prev),
            (Btn::Play, Icon::Play),
            (Btn::Next, Icon::Next),
            (
                Btn::Translate,
                if show_trans {
                    Icon::TranslateOn
                } else {
                    Icon::TranslateOff
                },
            ),
            (Btn::More, Icon::More),
        ];

        let mut buttons = Vec::with_capacity(btn_specs.len());
        let bar_rect = match orient {
            DesktopOrientation::Horizontal => {
                let btn_s = 28.0_f32;
                let gap = 5.0_f32;
                let group_extra = 9.0_f32;
                let pad_x = 6.0_f32;
                let total_w = btn_specs.len() as f32 * btn_s
                    + (btn_specs.len() - 1) as f32 * gap
                    + group_extra * 2.0
                    + pad_x * 2.0;
                let bx = (win_w - total_w) * 0.5;
                let top_y = 8.0_f32;
                let bot_y = (win_h - 40.0).max(top_y);
                let by = top_y + (bot_y - top_y) * bar_side_t;
                let mut rx = bx + pad_x;
                for (i, (btn, _)) in btn_specs.iter().enumerate() {
                    if i == 2 || i == 5 {
                        rx += group_extra;
                    }
                    buttons.push((*btn, Box4::new(rx, by + 2.0, btn_s, btn_s)));
                    rx += btn_s + gap;
                }
                Box4::new(bx, by, total_w, 32.0)
            }
            DesktopOrientation::Vertical => {
                let btn_s = 28.0_f32;
                let gap = 5.0_f32;
                let group_extra = 9.0_f32;
                let pad_y = 6.0_f32;
                let total_h = btn_specs.len() as f32 * btn_s
                    + (btn_specs.len() - 1) as f32 * gap
                    + group_extra * 2.0
                    + pad_y * 2.0;
                let left_x = 8.0_f32;
                let right_x = (win_w - 40.0).max(left_x);
                let bx = left_x + (right_x - left_x) * bar_side_t;
                let by = (win_h - total_h) * 0.5;
                let mut ry = by + pad_y;
                for (i, (btn, _)) in btn_specs.iter().enumerate() {
                    if i == 2 || i == 5 {
                        ry += group_extra;
                    }
                    buttons.push((*btn, Box4::new(bx + 2.0, ry, btn_s, btn_s)));
                    ry += btn_s + gap;
                }
                Box4::new(bx, by, 32.0, total_h)
            }
            DesktopOrientation::Taskbar => Box4::new(0.0, 0.0, win_w, win_h),
        };
        self.bar_rect = bar_rect;
        self.buttons = buttons.clone();

        let raw_delta = self.press_gesture.delta();
        let mut btn_animating = false;
        for (btn, rect) in &buttons {
            let idx = btn.index();
            let hovered = self.cursor.is_some_and(|(mx, my)| rect.contains(mx, my));
            let held = self.pressed_btn == Some(*btn);
            btn_animating |= self.btn_feedback[idx].step(hovered, held, dt);
            self.btn_elastic[idx].step(raw_delta, held, dt);
            btn_animating |= self.btn_elastic[idx].pending();
            let el = &self.btn_elastic[idx];
            let fb = &mut self.btn_feedback[idx];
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
        let btn_feedback = self.btn_feedback;

        let ly = self.compute_desktop_lyric_layout(
            &snap,
            orient,
            is_taskbar,
            show_trans,
            auto_scroll,
            font_size,
            win_w,
            win_h,
            bar_side_t,
            live_pos_ms,
            dt,
            amll_snap_instant,
            interlude_snap.as_ref(),
            window,
        );

        let toast_info = self.toast.as_ref().and_then(|(msg, until)| {
            if now >= *until {
                None
            } else {
                let a = ((*until - now) / 300.0).clamp(0.0, 1.0) as f32;
                Some((msg.clone(), a))
            }
        });
        if toast_info.is_none() {
            self.toast = None;
        }
        let hovered_btn = if !self.cfg.locked
            && self.hover_alpha > 0.35
            && self.pressed_btn.is_none()
            && self.drag.is_none()
            && self.resize.is_none()
            && !any_popover_open
        {
            self.cursor
                .and_then(|(mx, my)| self.hit_button(mx, my))
                .filter(|(b, _)| matches!(b, Btn::Lock | Btn::Translate))
        } else {
            None
        };
        let tip_ready = match hovered_btn {
            Some((b, _)) => {
                let since = match self.tooltip_hover {
                    Some((prev, t)) if prev == b => t,
                    _ => {
                        self.tooltip_hover = Some((b, now));
                        self.tooltip_alpha = 0.0;
                        now
                    }
                };
                now - since >= 450.0
            }
            None => {
                self.tooltip_hover = None;
                false
            }
        };
        let tip_target = if tip_ready { 1.0 } else { 0.0 };
        self.tooltip_alpha = crate::player::model::step_opacity(
            self.tooltip_alpha,
            tip_target,
            dt,
            if tip_target > 0.5 { 140.0 } else { 100.0 },
            false,
        );
        let btn_tooltip: Option<(&'static str, Box4, f32)> = if self.tooltip_alpha > 0.01 {
            hovered_btn.and_then(|(b, r)| {
                let label = match b {
                    Btn::Lock => "锁定桌面歌词 (Ctrl+L)",
                    Btn::Translate => {
                        if self.cfg.show_translation {
                            "隐藏翻译"
                        } else {
                            "显示翻译"
                        }
                    }
                    _ => return None,
                };
                Some((label, r, self.tooltip_alpha * self.hover_alpha))
            })
        } else {
            None
        };
        let hover_resize_edges = self
            .cursor
            .map(|(mx, my)| Self::hit_resize_edges(mx, my, win_w, win_h, is_taskbar));
        let active_cursor = if self.cfg.locked {
            CursorStyle::Arrow
        } else {
            self.resize
                .map(|r| r.edges)
                .or(hover_resize_edges)
                .and_then(ResizeEdges::cursor_style)
                .unwrap_or(CursorStyle::Arrow)
        };

        let play_target = if snap.playing { 1.0 } else { 0.0 };
        let amll_animating = !self.amll_exiting.is_empty()
            || !self.vert_exiting_cols.is_empty()
            || self
                .amll_row_springs
                .values()
                .any(crate::player::model::RowMotion::pending)
            || self
                .amll_row_scales
                .values()
                .any(crate::player::model::RowMotion::pending)
            || self
                .vert_col_springs
                .values()
                .any(crate::player::model::RowMotion::pending);
        let hover_animating = if hovering {
            self.hover_alpha < 0.999
        } else {
            self.hover_alpha > 0.001
        };
        let taskbar_animating =
            is_taskbar && (self.taskbar_vis - self.taskbar_target_vis).abs() > 0.002;
        let animating = snap.playing
            || hover_animating
            || taskbar_animating
            || (self.bar_side_blend - target_bar_side).abs() > 0.001
            || (self.trans_right_blend - target_trans_right).abs() > 0.001
            || line_fade < 0.999
            || amll_animating
            || (self.play_morph.position() - play_target).abs() > 0.002
            || interlude_snap.is_some()
            || toast_info.is_some()
            || btn_animating
            || !self.configured_hwnd;
        if animating && window.is_visible() {
            window.request_animation_frame();
        } else if !self.idle_poll_pending {
            self.idle_poll_pending = true;
            let delay_ms = if window.is_visible() { 120 } else { 500 };
            let timer = cx
                .background_executor()
                .timer(std::time::Duration::from_millis(delay_ms));
            cx.spawn(async move |view, cx| {
                timer.await;
                let _ = view.update(cx, |v, cx| {
                    v.idle_poll_pending = false;
                    cx.notify();
                });
            })
            .detach();
        }

        let trackless_idle =
            snap.rows.is_empty() && snap.track_title.is_empty() && !snap.playing;
        if trackless_idle {
            let since = *self.trackless_since_ms.get_or_insert(now);
            if now - since >= oly_core::DEEP_IDLE_DELAY_MS && !self.idle_gpu_released {
                self.idle_gpu_released = true;
                self.amll.release_gpu(window);
                self.shaper.clear_and_shrink();
                self.vert_multi_cache.clear();
                self.amll_row_springs.clear();
                self.amll_bg_alpha.clear();
                self.amll_row_scales.clear();
                self.vert_col_springs.clear();
                self.vert_col_alpha.clear();
                self.vert_col_scrolls.clear();
                window.trim_gpu_memory(false, false);
            }
        } else {
            self.trackless_since_ms = None;
            self.idle_gpu_released = false;
        }

        let amll_surface = self.render_desktop_amll_surface(
            &snap,
            &ly,
            orient,
            is_taskbar,
            show_trans,
            auto_scroll,
            font_size,
            text_color,
            line_fade,
            bar_side_t,
            live_pos_ms,
            win_w,
            win_h,
            sf,
            interlude_snap.as_ref(),
            window,
        );

        let paint_args = DesktopPaintArgs {
            snap,
            ly,
            amll_surface,
            orient,
            is_taskbar,
            show_trans,
            volume_open,
            more_open,
            auto_scroll,
            font_size,
            text_color,
            hover_alpha,
            hover_fr: Box4::new(2.0, 2.0, (win_w - 4.0).max(1.0), (win_h - 4.0).max(1.0)),
            hover_resize_edges,
            tb_vis,
            tb_slide_y,
            win_w,
            win_h,
            bar_rect,
            bar_side_t,
            btn_specs,
            buttons,
            btn_feedback,
            play_morph,
            snap_guide_x,
            snap_guide_y,
            live_pos_ms,
            line_fade,
            interlude_snap,
            toast_info,
            btn_tooltip,
        };

        Self::attach_pointer_handlers(active_cursor, cx)
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, _, window, cx| paint_desktop_canvas(&paint_args, window, cx),
                )
                .size_full(),
            )
            .into_any_element()
    }
}
