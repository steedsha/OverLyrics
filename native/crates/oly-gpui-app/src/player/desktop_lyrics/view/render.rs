use super::*;

impl DesktopLyricsView {
    fn sync_window_and_lock(
        &mut self,
        now: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        // Sync lock state if toggled externally (e.g. from the system tray switch).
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
    ) -> gpui_kit::Div {
        div()
            .size_full()
            .bg(gpui_kit::transparent_black())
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
                        this.close_popovers(cx);
                        let wb = window.bounds();
                        let origin = (f32::from(wb.origin.x), f32::from(wb.origin.y));
                        let vp = window.viewport_size();
                        let (vw, vh) = (f32::from(vp.width), f32::from(vp.height));
                        let edges = Self::hit_resize_edges(x, y, vw, vh);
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

        let (snap_guide_x, snap_guide_y) = self.step_drag_and_resize(sf, win_w, win_h, window, cx);

        let snap = self.bridge.read_snapshot();
        // High-refresh local clock interpolation so word sweep & springs run at native 60/120/144/240Hz
        // even when background snapshot sync ticks at 80ms.
        let live_pos_ms = if snap.playing {
            let elapsed = snap.sampled_at.elapsed().as_secs_f64() * 1000.0;
            snap.position_ms + elapsed.clamp(0.0, 250.0)
        } else {
            snap.position_ms
        };
        let track_diff =
            snap.track_title != self.last_track_title || snap.track_artist != self.last_track_artist;
        let track_changed =
            (!self.last_track_title.is_empty() || !self.last_track_artist.is_empty()) && track_diff;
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


        let any_popover_open = self.prune_closed_popovers(cx);
        let hovering = !self.cfg.locked
            && (os_cursor_inside
                || self.drag.is_some()
                || self.resize.is_some()
                || self.pressed_btn.is_some()
                || any_popover_open);
        if hovering {
            self.leave_at_ms = None;
            self.hover_alpha = (self.hover_alpha + (dt as f32) / 220.0).clamp(0.0, 1.0);
        } else {
            let leave_at = *self.leave_at_ms.get_or_insert(now);
            if self.cfg.locked || now - leave_at >= 220.0 {
                self.hover_alpha = (self.hover_alpha - (dt as f32) / 260.0).clamp(0.0, 1.0);
            }
        }

        let orient = self.cfg.orientation;
        let font_size = self.cfg.font_size;
        let text_color = self.cfg.text_color;
        let show_trans = self.cfg.show_translation;
        let auto_scroll = self.cfg.auto_scroll;
        let hover_alpha = smoothstep01(self.hover_alpha);

        // Screen bounds for smooth screen-half bar positioning & vertical main/trans placement.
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
        let win_x = f32::from(wb.origin.x);
        let win_y = f32::from(wb.origin.y);
        let in_top_half = (win_y + win_h * 0.5) < (disp_y + disp_h * 0.5);
        let in_right_half = (win_x + win_w * 0.5) >= (disp_x + disp_w * 0.5);
        // Horizontal: top half -> bar at bottom (1.0), bottom half -> bar at top (0.0).
        // Vertical: left half -> bar at right (1.0), right half -> bar at left (0.0).
        let target_bar_side = match orient {
            DesktopOrientation::Horizontal => if in_top_half { 1.0_f32 } else { 0.0_f32 },
            DesktopOrientation::Vertical => if !in_right_half { 1.0_f32 } else { 0.0_f32 },
        };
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
        let trans_right_t = smoothstep01(self.trans_right_blend);

        // Symmetric 7-button order: Lock on far left, Play/Pause always dead-center!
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
                let gap = 6.0_f32;
                let pad_x = 6.0_f32;
                let total_w =
                    btn_specs.len() as f32 * btn_s + (btn_specs.len() - 1) as f32 * gap + pad_x * 2.0;
                let bx = (win_w - total_w) * 0.5;
                let top_y = 6.0_f32;
                let bot_y = (win_h - 38.0).max(top_y);
                let by = top_y + (bot_y - top_y) * bar_side_t;
                for (i, (btn, _)) in btn_specs.iter().enumerate() {
                    let rx = bx + pad_x + i as f32 * (btn_s + gap);
                    buttons.push((*btn, Box4::new(rx, by + 2.0, btn_s, btn_s)));
                }
                Box4::new(bx, by, total_w, 32.0)
            }
            DesktopOrientation::Vertical => {
                let btn_s = 28.0_f32;
                let gap = 6.0_f32;
                let pad_y = 6.0_f32;
                let total_h =
                    btn_specs.len() as f32 * btn_s + (btn_specs.len() - 1) as f32 * gap + pad_y * 2.0;
                let left_x = 6.0_f32;
                let right_x = (win_w - 38.0).max(left_x);
                let bx = left_x + (right_x - left_x) * bar_side_t;
                let by = (win_h - total_h) * 0.5;
                for (i, (btn, _)) in btn_specs.iter().enumerate() {
                    let ry = by + pad_y + i as f32 * (btn_s + gap);
                    buttons.push((*btn, Box4::new(bx + 2.0, ry, btn_s, btn_s)));
                }
                Box4::new(bx, by, 32.0, total_h)
            }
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

        let horiz_avail_w = (win_w - 48.0).max(200.0);
        let display_lines = self.cfg.display_lines.clamp(1, 3);
        let shaped_active = if orient == DesktopOrientation::Vertical {
            snap.active_row.as_ref().and_then(|row| {
                self.shape_single_line(row, &snap.display, font_size, horiz_avail_w, auto_scroll)
            })
        } else {
            None
        };
        // Reuse main window's AMLL multi-line layout: full row list with harmony (`is_bg`),
        // duet left/right alignment (`r.duet`), and per-line staggered `Spring` matching `springFeel`.
        // Keep lyric bounds fixed on hover so hovering never shrinks desktop lyrics.
        let amll_has_duet = snap.rows.iter().any(|r| r.is_duet);
        let amll_area_top = 8.0_f32;
        let amll_area_h = (win_h - 16.0).max(52.0);
        struct AmllMultiRow {
            idx: usize,
            row: Row,
            shaped: Arc<RowLines>,
            y: f32,
            bg_alpha: f32,
            scale: f32,
            exiting: bool,
            exit_dim: f32,
        }
        // Inline interlude dots Y coordinate for multi-line horizontal AMLL (squeezed between lines, never clearing screen).
        let mut amll_inline_interlude_y: Option<f32> = None;
        let in_interlude = interlude_snap.is_some() || snap.interlude_range.is_some();
        let amll_multi: Vec<AmllMultiRow> = if orient == DesktopOrientation::Horizontal
            && !snap.rows.is_empty()
            && (snap.active_row.is_some() || (display_lines > 1 && in_interlude))
        {
            if amll_snap_instant || !snap.display.enable_spring {
                self.amll_exiting.clear();
                self.amll_prev_rows.clear();
            }
            let max_lines = display_lines.clamp(1, 3) as usize;
            let selected_indices = if max_lines > 1 && in_interlude {
                select_interlude_multi_indices(&snap.rows, snap.active_row_index, live_pos_ms, max_lines)
            } else if max_lines == 1 {
                snap.active_row_index
                    .filter(|&i| i < snap.rows.len() && !snap.rows[i].text.trim().is_empty())
                    .map(|i| vec![i])
                    .unwrap_or_else(|| {
                        select_amll_multi_indices(&snap.rows, snap.active_row_index, live_pos_ms, 1)
                    })
            } else {
                select_amll_multi_indices(&snap.rows, snap.active_row_index, live_pos_ms, max_lines)
            };
            // Stable fit_scale based on fixed slot budget so font size never jumps on line transitions.
            let fit_scale = if max_lines == 1 {
                1.0
            } else {
                let per_row_slots = if show_trans { 1.62 } else { 1.08 };
                let avail_per_slot = (amll_area_h / (max_lines as f32 * per_row_slots)).max(18.0);
                (avail_per_slot / (font_size * 1.25)).clamp(0.42, 1.0)
            };
            let bg_scale = snap.display.bg_scale.clamp(0.55, 0.90);
            let gap = 6.0_f32;
            let spring_params = desktop_spring_params(snap.display.spring_feel);
            let base_row_fs = (font_size * fit_scale).clamp(13.0, MAX_FONT);

            let mut shaped_window: Vec<(usize, Row, Arc<RowLines>, f32, f32, f32)> =
                Vec::with_capacity(selected_indices.len());
            for &idx in &selected_indices {
                let r = &snap.rows[idx];
                if r.text.trim().is_empty() {
                    continue;
                }
                let is_singing = live_pos_ms >= r.start_ms - 80.0 && live_pos_ms <= r.end_ms + 260.0;
                let is_active = Some(idx) == snap.active_row_index || is_singing;
                let bg_target = 1.0_f32;
                let init_alpha = if amll_snap_instant || !snap.display.enable_spring || self.amll_prev_rows.is_empty() {
                    1.0
                } else {
                    0.0
                };
                let bg_alpha = {
                    let bg_a = self.amll_bg_alpha.entry(idx).or_insert(init_alpha);
                    let step = (dt as f32 / 190.0).clamp(0.0, 1.0);
                    *bg_a = (*bg_a + step).min(bg_target);
                    smoothstep01(*bg_a)
                };
                let target_scale = if r.is_bg {
                    bg_scale
                } else if is_active || max_lines == 1 {
                    1.0
                } else {
                    0.90
                };
                let direct_sc = amll_snap_instant || !snap.display.enable_spring;
                let row_scale = {
                    let sc = self
                        .amll_row_scales
                        .entry(idx)
                        .or_insert_with(|| crate::player::model::RowMotion::new(target_scale as f64));
                    sc.step(target_scale as f64, direct_sc, 0.0, dt, spring_params) as f32
                };
                // Keep `auto_scroll` invariant across active/inactive transitions so shaper cache hits 100% (zero frame drop).
                if let Some(s) = self.shape_single_line(r, &snap.display, base_row_fs, horiz_avail_w, auto_scroll) {
                    let row_tfs = (s.font_size * 0.58).clamp(10.5, 26.0);
                    let th = if show_trans && !r.translation.trim().is_empty() {
                        2.0 + row_tfs * 1.18
                    } else {
                        0.0
                    };
                    let total_row_h = s.line_height + th + gap;
                    shaped_window.push((idx, r.clone(), s, total_row_h, bg_alpha, row_scale));
                }
            }

            // If multi-line mode is in an interlude, reserve an inline slot for the 3-dot breather
            // between the last finished row and the next upcoming row instead of clearing lyrics.
            let inline_dot_slot = if max_lines > 1 {
                interlude_snap.as_ref().map(|isnap| {
                    let base_d = (base_row_fs * 0.28 * snap.display.dot_scale).clamp(7.0, 16.0);
                    let h = (base_d * 1.8 * isnap.opacity as f32).max(0.0);
                    let insert_pos = shaped_window
                        .iter()
                        .position(|(_, r, ..)| r.start_ms > live_pos_ms)
                        .unwrap_or(shaped_window.len());
                    (insert_pos, h)
                })
            } else {
                None
            };
            let extra_dot_h = inline_dot_slot.map(|(_, h)| h).unwrap_or(0.0);

            // Vertically center the strictly <= N selected rows (+ optional inline interlude slot).
            let total_stack_h: f32 = (shaped_window
                .iter()
                .map(|(_, _, _, h, _, _)| *h)
                .sum::<f32>()
                + extra_dot_h
                - gap)
                .max(0.0);
            let mut target_ys = vec![0.0_f32; shaped_window.len()];
            let mut y_cur = if max_lines == 1 {
                amll_area_top + ((amll_area_h - total_stack_h) * 0.5).max(0.0)
            } else {
                // Anchor multi-line stack using the fixed `max_lines` slot budget so adding/removing
                // a 2nd/3rd harmony row never jerks existing rows vertically.
                let nominal_lh = base_row_fs * snap.display.line_height_em.max(1.15);
                let nominal_th = if show_trans {
                    2.0 + (base_row_fs * 0.58).clamp(10.5, 26.0) * 1.18
                } else {
                    0.0
                };
                let budget_h =
                    (max_lines as f32 * (nominal_lh + nominal_th + gap) - gap).max(0.0);
                let centered = amll_area_top + ((amll_area_h - budget_h) * 0.5).max(0.0);
                let max_top = amll_area_top + (amll_area_h - total_stack_h).max(0.0);
                centered.min(max_top)
            };
            for (k, (_, _, _, h, _, _)) in shaped_window.iter().enumerate() {
                if let Some((ins_k, dot_h)) = inline_dot_slot {
                    if k == ins_k && dot_h > 0.5 {
                        amll_inline_interlude_y = Some(y_cur + dot_h * 0.45);
                        y_cur += dot_h;
                    }
                }
                target_ys[k] = y_cur;
                y_cur += *h;
            }
            if let Some((ins_k, dot_h)) = inline_dot_slot {
                if ins_k >= shaped_window.len() && dot_h > 0.5 {
                    amll_inline_interlude_y = Some(y_cur + dot_h * 0.45);
                }
            }

            // Keep any removed row briefly so top rows glide upward and middle/trailing rows fade in place.
            let prev_first_idx = self.amll_prev_rows.first().map(|(i, ..)| *i);
            let first_new_idx = selected_indices.first().copied().unwrap_or(0);
            let first_target_y = target_ys.first().copied().unwrap_or(amll_area_top);
            if !amll_snap_instant && snap.display.enable_spring {
                let prev = std::mem::take(&mut self.amll_prev_rows);
                let drift_frac = if max_lines == 1 { 0.36 } else { 0.56 };
                for (p_idx, p_shaped, p_h, p_dim) in prev {
                    if !selected_indices.contains(&p_idx)
                        && !self.amll_exiting.iter().any(|(ei, ..)| *ei == p_idx)
                    {
                        if let Some(p_row) = snap.rows.get(p_idx) {
                            let exit_y = if p_idx < first_new_idx {
                                first_target_y - p_h * drift_frac
                            } else {
                                self.amll_row_springs
                                    .get(&p_idx)
                                    .map(|m| m.position() as f32)
                                    .unwrap_or(first_target_y)
                            };
                            self.amll_exiting.push((
                                p_idx,
                                p_row.clone(),
                                p_shaped,
                                exit_y,
                                1.0,
                                p_dim,
                            ));
                        }
                    }
                }
            }
            self.amll_exiting.retain(|(ei, ..)| !selected_indices.contains(ei));
            self.amll_prev_rows = shaped_window
                .iter()
                .map(|(i, r, s, h, bg_a, _)| {
                    let is_act = Some(*i) == snap.active_row_index
                        || (live_pos_ms >= r.start_ms - 80.0 && live_pos_ms <= r.end_ms + 260.0);
                    let base_d = if is_act {
                        if r.is_bg { 0.88 } else { 1.0 }
                    } else if r.is_bg {
                        0.50
                    } else {
                        snap.display.bg_opacity.max(0.54).clamp(0.54, 0.72)
                    };
                    (*i, Arc::clone(s), *h, base_d * *bg_a)
                })
                .collect();

            let mut out = Vec::with_capacity(shaped_window.len() + self.amll_exiting.len());
            for (e_idx, e_row, e_shaped, e_ty, e_alpha, e_start_dim) in &mut self.amll_exiting {
                *e_alpha = (*e_alpha - (dt as f32 / 360.0)).max(0.0);
                let sp = self
                    .amll_row_springs
                    .entry(*e_idx)
                    .or_insert_with(|| crate::player::model::RowMotion::new(*e_ty as f64));
                let cur_y = sp.step(*e_ty as f64, false, 0.0, dt, spring_params) as f32;
                let eased_a = smoothstep01(*e_alpha);
                if eased_a > 0.01 {
                    let base_sc = self
                        .amll_row_scales
                        .get(e_idx)
                        .map(|m| m.position() as f32)
                        .unwrap_or(0.96);
                    let sc = base_sc * (0.94 + 0.06 * eased_a);
                    out.push(AmllMultiRow {
                        idx: *e_idx,
                        row: e_row.clone(),
                        shaped: Arc::clone(e_shaped),
                        y: cur_y,
                        bg_alpha: eased_a,
                        scale: sc,
                        exiting: true,
                        exit_dim: *e_start_dim,
                    });
                }
            }
            self.amll_exiting.retain(|(_, _, _, _, a, _)| *a > 0.01);

            for (k, (idx, row, shaped, row_h, bg_alpha, row_scale)) in shaped_window.into_iter().enumerate() {
                let ty = target_ys[k] as f64;
                let sp = self.amll_row_springs.entry(idx).or_insert_with(|| {
                    let start_y = if amll_snap_instant || !snap.display.enable_spring {
                        ty
                    } else if prev_first_idx.is_some_and(|pf| idx < pf) {
                        ty - (row_h as f64) * 0.45
                    } else {
                        ty + (row_h as f64) * 0.45
                    };
                    crate::player::model::RowMotion::new(start_y)
                });
                let direct = amll_snap_instant || !snap.display.enable_spring;
                let delay = if direct || max_lines <= 1 { 0.0 } else { (k as f64) * 0.018 };
                let cur_y = sp.step(ty, direct, delay, dt, spring_params) as f32;
                out.push(AmllMultiRow {
                    idx,
                    row,
                    shaped,
                    y: cur_y,
                    bg_alpha,
                    scale: row_scale,
                    exiting: false,
                    exit_dim: 1.0,
                });
            }
            let exiting_ids: Vec<usize> = self.amll_exiting.iter().map(|(i, ..)| *i).collect();
            self.amll_row_springs
                .retain(|i, _| selected_indices.contains(i) || exiting_ids.contains(i));
            self.amll_bg_alpha
                .retain(|i, _| selected_indices.contains(i));
            self.amll_row_scales
                .retain(|i, _| selected_indices.contains(i) || exiting_ids.contains(i));
            out
        } else {
            self.amll_exiting.clear();
            self.amll_prev_rows.clear();
            Vec::new()
        };

        // Smooth progress-driven scrolling (or fit-by-font-size when auto_scroll is off) for both orientations.
        let mut vert_main_scroll = self.vert_main_scroll;
        let mut vert_trans_scroll = self.vert_trans_scroll;
        let mut vert_eff_main_fs = font_size;
        let mut vert_eff_trans_fs = (font_size * 0.62).clamp(12.0, 40.0);
        let mut horiz_main_scroll = self.horiz_main_scroll;
        let mut horiz_trans_scroll = self.horiz_trans_scroll;
        let scroll_alpha = (1.0 - (-dt / 180.0).exp()) as f32;

        if orient == DesktopOrientation::Horizontal {
            let active_horiz = if !amll_multi.is_empty() {
                amll_multi
                    .iter()
                    .find(|m| Some(m.idx) == snap.active_row_index && !m.row.is_bg)
                    .map(|m| (&m.row, &m.shaped))
            } else {
                snap.active_row.as_ref().zip(shaped_active.as_ref())
            };
            if let Some((row, shaped)) = active_horiz {
                if auto_scroll {
                    let natural_w = shaped
                        .lines
                        .first()
                        .map(|l| f32::from(l.layout.width))
                        .unwrap_or(0.0);
                    let max_sx = (natural_w - horiz_avail_w).max(0.0);
                    let prog = paint::line_progress(live_pos_ms, row.start_ms, row.duration_ms())
                        .clamp(0.0, 1.0);
                    let adj = ((prog - 0.10) / 0.78).clamp(0.0, 1.0);
                    let target_sx = max_sx * smoothstep01(adj);
                    self.horiz_main_scroll += (target_sx - self.horiz_main_scroll) * scroll_alpha;
                    if (self.horiz_main_scroll - target_sx).abs() < 0.2 {
                        self.horiz_main_scroll = target_sx;
                    }
                    horiz_main_scroll = self.horiz_main_scroll;

                    if show_trans && !row.translation.trim().is_empty() {
                        let trans_fs = if !amll_multi.is_empty() {
                            (shaped.font_size * 0.58).clamp(10.5, 26.0)
                        } else {
                            (shaped.font_size * 0.62).clamp(12.0, 40.0)
                        };
                        let (tw, _) = chrome::measure(window, row.translation.trim(), trans_fs, 500.0);
                        let max_tx = (tw - horiz_avail_w).max(0.0);
                        let target_tx = max_tx * smoothstep01(adj);
                        self.horiz_trans_scroll +=
                            (target_tx - self.horiz_trans_scroll) * scroll_alpha;
                        if (self.horiz_trans_scroll - target_tx).abs() < 0.2 {
                            self.horiz_trans_scroll = target_tx;
                        }
                        horiz_trans_scroll = self.horiz_trans_scroll;
                    } else {
                        self.horiz_trans_scroll = 0.0;
                        horiz_trans_scroll = 0.0;
                    }
                } else {
                    self.horiz_main_scroll = 0.0;
                    self.horiz_trans_scroll = 0.0;
                    horiz_main_scroll = 0.0;
                    horiz_trans_scroll = 0.0;
                }
            } else {
                self.horiz_main_scroll = 0.0;
                self.horiz_trans_scroll = 0.0;
                horiz_main_scroll = 0.0;
                horiz_trans_scroll = 0.0;
            }
        } else if let Some(row) = snap.active_row.as_ref() {
            let vis_h = (win_h - 36.0).max(60.0);
            if !self
                .vert_main_cache
                .as_ref()
                .is_some_and(|c| c.matches(&row.text, font_size, snap.display.weight))
            {
                let tokens = tokenize_vertical_row(row);
                let (steps, total) =
                    measure_vertical_steps(window, &tokens, font_size, snap.display.weight);
                self.vert_main_cache = Some(VertMeasureCache {
                    text: row.text.clone(),
                    font_bits: font_size.to_bits(),
                    weight_bits: snap.display.weight.to_bits(),
                    tokens,
                    steps,
                    total,
                });
            }
            if let Some(main_cache) = self.vert_main_cache.as_ref() {
                let main_total = main_cache.total;
                if auto_scroll {
                    let main_wt = shaped_active.as_ref().is_some_and(|s| s.word_timed);
                    let main_target = compute_vertical_scroll_target(
                        &main_cache.tokens,
                        &main_cache.steps,
                        main_total,
                        vis_h,
                        live_pos_ms,
                        row.start_ms,
                        row.duration_ms(),
                        main_wt,
                    );
                    self.vert_main_scroll += (main_target - self.vert_main_scroll) * scroll_alpha;
                    if (self.vert_main_scroll - main_target).abs() < 0.2 {
                        self.vert_main_scroll = main_target;
                    }
                    vert_main_scroll = self.vert_main_scroll;
                } else {
                    self.vert_main_scroll = 0.0;
                    vert_main_scroll = 0.0;
                    if main_total > vis_h && main_total > 1.0 {
                        vert_eff_main_fs = (font_size * (vis_h / main_total) * 0.96).clamp(12.0, font_size);
                    }
                }
            }

            if show_trans && !row.translation.trim().is_empty() {
                let max_trans_fs = (vert_eff_main_fs * 0.62).clamp(10.0, 40.0);
                if !self
                    .vert_trans_cache
                    .as_ref()
                    .is_some_and(|c| c.matches(&row.translation, max_trans_fs, snap.display.weight))
                {
                    let trans_row = Row {
                        group: row.group,
                        text: row.translation.clone(),
                        words: Vec::new(),
                        translation: String::new(),
                        romanization: String::new(),
                        start_ms: row.start_ms,
                        end_ms: row.end_ms,
                        word_timed: false,
                        is_bg: false,
                        is_duet: false,
                    };
                    let tokens = tokenize_vertical_row(&trans_row);
                    let (steps, total) =
                        measure_vertical_steps(window, &tokens, max_trans_fs, snap.display.weight);
                    self.vert_trans_cache = Some(VertMeasureCache {
                        text: row.translation.clone(),
                        font_bits: max_trans_fs.to_bits(),
                        weight_bits: snap.display.weight.to_bits(),
                        tokens,
                        steps,
                        total,
                    });
                }
                if let Some(trans_cache) = self.vert_trans_cache.as_ref() {
                    let trans_total = trans_cache.total;
                    if auto_scroll {
                        vert_eff_trans_fs = max_trans_fs;
                        let trans_target = compute_vertical_scroll_target(
                            &trans_cache.tokens,
                            &trans_cache.steps,
                            trans_total,
                            vis_h,
                            live_pos_ms,
                            row.start_ms,
                            row.duration_ms(),
                            false,
                        );
                        self.vert_trans_scroll += (trans_target - self.vert_trans_scroll) * scroll_alpha;
                        if (self.vert_trans_scroll - trans_target).abs() < 0.2 {
                            self.vert_trans_scroll = trans_target;
                        }
                        vert_trans_scroll = self.vert_trans_scroll;
                    } else {
                        self.vert_trans_scroll = 0.0;
                        vert_trans_scroll = 0.0;
                        vert_eff_trans_fs = if trans_total > vis_h && trans_total > 1.0 {
                            (max_trans_fs * (vis_h / trans_total) * 0.96).clamp(10.0, max_trans_fs)
                        } else {
                            max_trans_fs
                        };
                    }
                }
            } else {
                self.vert_trans_scroll = 0.0;
                vert_trans_scroll = 0.0;
            }
        } else {
            self.vert_main_scroll = 0.0;
            self.vert_trans_scroll = 0.0;
            vert_main_scroll = 0.0;
            vert_trans_scroll = 0.0;
        }

        // Precompute vertical multi-line column positions (with smooth horizontal slide springs
        // and independent per-column overflow scroll using live_pos_ms).
        struct VertMultiCol {
            idx: usize,
            row: Row,
            slot_left: f32,
            slot_w: f32,
            col_cx: f32,
            trans_cx: Option<f32>,
            col_fs: f32,
            col_tfs: f32,
            alpha: f32,
            scroll_y: f32,
            measured_main: Arc<(Vec<VerticalToken>, Vec<f32>, f32)>,
            measured_trans: Option<Arc<(Vec<VerticalToken>, Vec<f32>, f32)>>,
        }
        let mut vert_inline_interlude_x: Option<f32> = None;
        let vert_multi_cols: Vec<VertMultiCol> = if orient == DesktopOrientation::Vertical
            && display_lines > 1
            && !snap.rows.is_empty()
        {
            if amll_snap_instant || !snap.display.enable_spring {
                self.vert_exiting_cols.clear();
                self.vert_prev_cols.clear();
            }
            let max_lines = display_lines.clamp(1, 3) as usize;
            let v_indices = if in_interlude {
                select_interlude_multi_indices(&snap.rows, snap.active_row_index, live_pos_ms, max_lines)
            } else {
                select_amll_multi_indices(&snap.rows, snap.active_row_index, live_pos_ms, max_lines)
            };
            let v_area_left = 8.0_f32;
            let v_area_w = (win_w - 16.0).max(80.0);
            // Fixed slot width derived from `max_lines` (not `v_indices.len()`) so column count
            // changes (2 <-> 3) never jump font size, invalidate measurement cache, or jerk all columns.
            let slot_w = (v_area_w / max_lines as f32).max(28.0);
            // Screen-side adaptive column direction:
            // - Window on right half (`trans_right_t >= 0.5`): LEFTMOST col = current active row, upcoming -> right.
            // - Window on left half (`trans_right_t < 0.5`): RIGHTMOST col = current active row, upcoming -> left.
            let on_right_half = trans_right_t >= 0.5;
            let col_fs = (font_size.min(slot_w * if show_trans { 0.42 } else { 0.64 }))
                .clamp(13.0, MAX_FONT);
            let col_tfs = (col_fs * 0.58).clamp(11.0, 24.0);
            let spring_params = desktop_spring_params(snap.display.spring_feel);
            let vis_h = (win_h - 36.0).max(60.0);
            let prev_first_idx = self.vert_prev_cols.first().map(|(i, ..)| *i);
            let first_new_idx = v_indices.first().copied().unwrap_or(0);
            let first_slot_cx = if on_right_half {
                v_area_left + slot_w * 0.5
            } else {
                v_area_left + v_area_w - slot_w * 0.5
            };
            if !amll_snap_instant && snap.display.enable_spring {
                let prev = std::mem::take(&mut self.vert_prev_cols);
                for (p_idx, p_fs, p_tfs, p_scroll, p_sw, p_alpha, p_measured) in prev {
                    if !v_indices.contains(&p_idx)
                        && !self.vert_exiting_cols.iter().any(|(ei, ..)| *ei == p_idx)
                    {
                        if let Some(p_row) = snap.rows.get(p_idx) {
                            let exit_x = if p_idx < first_new_idx {
                                first_slot_cx + if on_right_half { -p_sw * 0.42 } else { p_sw * 0.42 }
                            } else {
                                self.vert_col_springs
                                    .get(&p_idx)
                                    .map(|m| m.position() as f32)
                                    .unwrap_or(first_slot_cx)
                            };
                            self.vert_exiting_cols.push((
                                p_idx,
                                p_row.clone(),
                                exit_x,
                                p_fs,
                                p_tfs,
                                p_scroll,
                                1.0,
                                p_alpha,
                                p_measured,
                            ));
                        }
                    }
                }
            }
            self.vert_exiting_cols.retain(|(ei, ..)| !v_indices.contains(ei));

            let mut cols = Vec::with_capacity(v_indices.len() + self.vert_exiting_cols.len());
            for (e_idx, e_row, e_tx, e_fs, e_tfs, e_scroll, e_alpha, e_start_a, e_measured) in
                &mut self.vert_exiting_cols
            {
                *e_alpha = (*e_alpha - (dt as f32 / 360.0)).max(0.0);
                let sp = self
                    .vert_col_springs
                    .entry(*e_idx)
                    .or_insert_with(|| crate::player::model::RowMotion::new(*e_tx as f64));
                let cur_cx = sp.step(*e_tx as f64, false, 0.0, dt, spring_params) as f32;
                let eased_a = smoothstep01(*e_alpha);
                if eased_a > 0.01 {
                    cols.push(VertMultiCol {
                        idx: *e_idx,
                        row: e_row.clone(),
                        slot_left: cur_cx - slot_w * 0.5,
                        slot_w,
                        col_cx: cur_cx,
                        trans_cx: None,
                        col_fs: *e_fs,
                        col_tfs: *e_tfs,
                        alpha: eased_a * *e_start_a,
                        scroll_y: *e_scroll,
                        measured_main: Arc::clone(e_measured),
                        measured_trans: None,
                    });
                }
            }
            self.vert_exiting_cols.retain(|(_, _, _, _, _, _, a, _, _)| *a > 0.01);

            let mut next_prev = Vec::with_capacity(v_indices.len());
            let direct = amll_snap_instant || !snap.display.enable_spring;
            for (k, &v_idx) in v_indices.iter().enumerate() {
                let r = &snap.rows[v_idx];
                if r.text.trim().is_empty() {
                    continue;
                }
                let is_active = Some(v_idx) == snap.active_row_index
                    || (live_pos_ms >= r.start_ms - 80.0 && live_pos_ms <= r.end_ms + 260.0);
                let init_alpha = if direct || prev_first_idx.is_none() { 1.0 } else { 0.0 };
                let fade_in = {
                    let va = self.vert_col_alpha.entry(v_idx).or_insert(init_alpha);
                    let step = (dt as f32 / 190.0).clamp(0.0, 1.0);
                    *va = (*va + step).min(1.0);
                    smoothstep01(*va)
                };
                let alpha = (if is_active {
                    if r.is_bg { 0.88 } else { 1.0 }
                } else if r.is_bg {
                    0.48
                } else {
                    snap.display.bg_opacity.max(0.54).clamp(0.54, 0.72)
                }) * fade_in;
                let slot_left = if on_right_half {
                    v_area_left + k as f32 * slot_w
                } else {
                    v_area_left + v_area_w - (k + 1) as f32 * slot_w
                };
                let target_cx = slot_left + slot_w * 0.5;
                if interlude_snap.is_some() && vert_inline_interlude_x.is_none() && r.start_ms > live_pos_ms {
                    vert_inline_interlude_x = Some(if k == 0 {
                        target_cx + if on_right_half { -slot_w * 0.42 } else { slot_w * 0.42 }
                    } else {
                        target_cx + if on_right_half { -slot_w * 0.5 } else { slot_w * 0.5 }
                    });
                }
                let sp = self.vert_col_springs.entry(v_idx).or_insert_with(|| {
                    let start_x = if direct {
                        target_cx as f64
                    } else {
                        let from_leading = prev_first_idx.is_some_and(|pf| v_idx < pf);
                        let delta = if from_leading { -slot_w * 0.42 } else { slot_w * 0.42 };
                        (target_cx + if on_right_half { delta } else { -delta }) as f64
                    };
                    crate::player::model::RowMotion::new(start_x)
                });
                let delay = if direct { 0.0 } else { (k as f64) * 0.018 };
                let cur_cx = sp.step(target_cx as f64, direct, delay, dt, spring_params) as f32;
                let has_trans = show_trans && !r.translation.trim().is_empty() && slot_w >= 46.0;
                let (main_cx, trans_cx) = if has_trans {
                    let sep = (slot_w * 0.21).max(col_fs * 0.62).min(slot_w * 0.30);
                    if on_right_half {
                        (cur_cx - sep * 0.85, Some(cur_cx + sep * 0.95))
                    } else {
                        (cur_cx + sep * 0.85, Some(cur_cx - sep * 0.95))
                    }
                } else {
                    (cur_cx, None)
                };
                // Keep main column font size invariant across active/inactive transitions so
                // vertical measurement & glyph caches hit 100% (zero frame drops on column shift).
                let eff_fs = if r.is_bg {
                    (col_fs * snap.display.bg_scale.clamp(0.55, 0.90)).max(11.0)
                } else {
                    col_fs
                };
                // Cached vertical tokenization & measurement per (row_idx, font_bits, weight_bits).
                let fs_bits = eff_fs.to_bits();
                let tfs_bits = col_tfs.to_bits();
                let wt_bits = snap.display.weight.to_bits();
                let entry = self.vert_multi_cache.entry(v_idx).or_insert_with(|| {
                    let toks = tokenize_vertical_row(r);
                    let (st, th) = measure_vertical_steps(window, &toks, eff_fs, snap.display.weight);
                    (fs_bits, wt_bits, Arc::new((toks, st, th)), None)
                });
                if entry.0 != fs_bits || entry.1 != wt_bits {
                    let toks = tokenize_vertical_row(r);
                    let (st, th) = measure_vertical_steps(window, &toks, eff_fs, snap.display.weight);
                    *entry = (fs_bits, wt_bits, Arc::new((toks, st, th)), None);
                }
                let measured_main = Arc::clone(&entry.2);
                let measured_trans = if has_trans {
                    let need_t = entry.3.as_ref().is_none_or(|(tb, _)| *tb != tfs_bits);
                    if need_t {
                        let trans_row = Row {
                            group: r.group,
                            text: r.translation.clone(),
                            words: Vec::new(),
                            translation: String::new(),
                            romanization: String::new(),
                            start_ms: r.start_ms,
                            end_ms: r.end_ms,
                            word_timed: false,
                            is_bg: false,
                            is_duet: false,
                        };
                        let t_toks = tokenize_vertical_row(&trans_row);
                        let (t_st, t_th) =
                            measure_vertical_steps(window, &t_toks, col_tfs, snap.display.weight);
                        entry.3 = Some((tfs_bits, Arc::new((t_toks, t_st, t_th))));
                    }
                    entry.3.as_ref().map(|(_, m)| Arc::clone(m))
                } else {
                    None
                };
                let target_scroll = if auto_scroll && measured_main.2 > vis_h {
                    compute_vertical_scroll_target(
                        &measured_main.0,
                        &measured_main.1,
                        measured_main.2,
                        vis_h,
                        live_pos_ms,
                        r.start_ms,
                        r.duration_ms(),
                        r.word_timed,
                    )
                } else {
                    0.0
                };
                let sc_entry = self.vert_col_scrolls.entry(v_idx).or_insert(target_scroll);
                *sc_entry += (target_scroll - *sc_entry) * scroll_alpha;
                if (*sc_entry - target_scroll).abs() < 0.2 {
                    *sc_entry = target_scroll;
                }
                next_prev.push((
                    v_idx,
                    eff_fs,
                    col_tfs,
                    *sc_entry,
                    slot_w,
                    alpha,
                    Arc::clone(&measured_main),
                ));
                cols.push(VertMultiCol {
                    idx: v_idx,
                    row: r.clone(),
                    slot_left: cur_cx - slot_w * 0.5,
                    slot_w,
                    col_cx: main_cx,
                    trans_cx,
                    col_fs: eff_fs,
                    col_tfs,
                    alpha,
                    scroll_y: *sc_entry,
                    measured_main,
                    measured_trans,
                });
            }
            self.vert_prev_cols = next_prev;
            let exit_v_ids: Vec<usize> = self.vert_exiting_cols.iter().map(|(i, ..)| *i).collect();
            self.vert_col_springs
                .retain(|i, _| v_indices.contains(i) || exit_v_ids.contains(i));
            self.vert_col_alpha.retain(|i, _| v_indices.contains(i));
            self.vert_col_scrolls.retain(|i, _| v_indices.contains(i));
            self.vert_multi_cache.retain(|i, _| v_indices.contains(i));
            cols
        } else {
            self.vert_col_springs.clear();
            self.vert_col_alpha.clear();
            self.vert_col_scrolls.clear();
            self.vert_exiting_cols.clear();
            self.vert_prev_cols.clear();
            Vec::new()
        };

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
            && self.volume_popover.is_none()
            && self.more_popover.is_none()
            && self.picker_popover.is_none()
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
                    Btn::Translate => if self.cfg.show_translation { "隐藏翻译" } else { "显示翻译" },
                    _ => return None,
                };
                Some((label, r, self.tooltip_alpha * self.hover_alpha))
            })
        } else {
            None
        };
        let hover_resize_edges = self
            .cursor
            .map(|(mx, my)| Self::hit_resize_edges(mx, my, win_w, win_h));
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
        let animating = snap.playing
            || hover_animating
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
            let timer = cx
                .background_executor()
                .timer(std::time::Duration::from_millis(120));
            cx.spawn(async move |view, cx| {
                timer.await;
                let _ = view.update(cx, |v, cx| {
                    v.idle_poll_pending = false;
                    cx.notify();
                });
            })
            .detach();
        }

        let use_amll = snap.display.lyric_engine == crate::player::model::LyricEngine::Amll
            && self.amll.is_available()
            && window.is_visible();
        let amll_surface: Option<(CustomSurfaceHandle, Box4)> = if use_amll {
            self.amll
                .sync_doc(&snap.rows, snap.doc_rev, snap.rows_rev, &snap.display);
            let dark_text = is_dark_color(text_color);
            let mut scene = amll_lyrics_d3d11::DesktopLyricScene {
                doc_rev: snap.doc_rev,
                playhead_ms: live_pos_ms,
                text_rgb: rgb_u32_to_f32(text_color),
                shadow: amll_lyrics_d3d11::DesktopShadow {
                    alpha: if dark_text { 0.18 } else { DESKTOP_DROP_SHADOW },
                    offset_y: if dark_text { 1.0 } else { 1.5 },
                    rgb: [0.0, 0.0, 0.0],
                },
                ..Default::default()
            };
            let horiz_area_top = 8.0_f32;
            let horiz_area_h = (win_h - 16.0).max(60.0);
            let vert_area_left = 8.0_f32;
            let vert_area_w = (win_w - 16.0).max(80.0);
            let weight_u32 = snap.display.weight.round().clamp(100.0, 900.0) as u32;

            if orient == DesktopOrientation::Horizontal && !amll_multi.is_empty() {
                let pad_x = 24.0_f32;
                let origin_x_box = (win_w - horiz_avail_w) * 0.5;
                for item in &amll_multi {
                    let r = &item.row;
                    let s = &item.shaped;
                    let cur_y = item.y;
                    let row_tfs = (s.font_size * 0.58).clamp(10.5, 26.0);
                    let th = if show_trans && !r.translation.trim().is_empty() {
                        2.0 + row_tfs * 1.18
                    } else {
                        0.0
                    };
                    let row_bot = cur_y + s.line_height + th;
                    if row_bot < -8.0 || cur_y > win_h + 8.0 {
                        continue;
                    }
                    let edge_fade_top = if cur_y < 0.0 {
                        ((cur_y + 36.0) / 36.0).clamp(0.0, 1.0)
                    } else {
                        1.0
                    };
                    let edge_fade_bot = if row_bot > win_h {
                        (((win_h + 36.0) - row_bot) / 36.0).clamp(0.0, 1.0)
                    } else {
                        1.0
                    };
                    let edge_fade = edge_fade_top.min(edge_fade_bot);
                    let is_main_active =
                        !item.exiting && Some(item.idx) == snap.active_row_index && !r.is_bg;
                    let is_active = !item.exiting
                        && (Some(item.idx) == snap.active_row_index
                            || (live_pos_ms >= r.start_ms - 80.0
                                && live_pos_ms <= r.end_ms + 260.0));
                    let is_passed = live_pos_ms > r.end_ms + 260.0;
                    let dim = if item.exiting {
                        item.exit_dim * item.bg_alpha * edge_fade
                    } else {
                        (if is_active {
                            if r.is_bg { 0.88 } else { 1.0 }
                        } else if r.is_bg {
                            0.50
                        } else {
                            snap.display.bg_opacity.max(0.54).clamp(0.54, 0.72)
                        }) * item.bg_alpha
                            * edge_fade
                    };
                    if dim < 0.02 {
                        continue;
                    }
                    let row_state = self.amll.eval_row(
                        item.idx,
                        r,
                        live_pos_ms,
                        is_active,
                        is_passed,
                        snap.playing,
                    );
                    let unlit_alpha = if is_active {
                        let floor = if r.is_bg { 0.45 } else { 0.52 };
                        (snap.display.unplayed.max(floor) * dim).clamp(0.0, dim)
                    } else {
                        dim
                    };
                    let natural_w = s
                        .lines
                        .first()
                        .map(|l| f32::from(l.layout.width))
                        .unwrap_or(0.0);
                    let row_overflow = is_main_active && auto_scroll && natural_w > horiz_avail_w;
                    let align = if display_lines > 1 && amll_has_duet {
                        if r.is_duet {
                            amll_lyrics_core::LineAlign::Right
                        } else {
                            amll_lyrics_core::LineAlign::Left
                        }
                    } else {
                        amll_lyrics_core::LineAlign::Center
                    };
                    let (trans_alpha, trans_scroll_x, trans_clip_x) =
                        if show_trans && !r.translation.trim().is_empty() {
                            let ta = (snap.display.trans_current.max(0.78) * dim).clamp(0.0, 1.0);
                            let (tw, _) =
                                chrome::measure(window, r.translation.trim(), row_tfs, 500.0);
                            let t_over = is_main_active && auto_scroll && tw > horiz_avail_w;
                            (
                                ta,
                                if t_over { horiz_trans_scroll } else { 0.0 },
                                t_over.then_some((pad_x, pad_x + horiz_avail_w)),
                            )
                        } else {
                            (0.0, 0.0, None)
                        };
                    scene.horiz_rows.push(amll_lyrics_d3d11::DesktopHorizRow {
                        row_id: item.idx,
                        row: row_state,
                        y: cur_y,
                        scale: item.scale,
                        alpha: dim,
                        unlit_alpha,
                        trans_alpha,
                        font_size: s.font_size,
                        trans_font_size: row_tfs,
                        align,
                        origin_x: origin_x_box,
                        avail_w: horiz_avail_w,
                        scroll_x: if row_overflow { horiz_main_scroll } else { 0.0 },
                        trans_scroll_x,
                        clip_x: row_overflow.then_some((pad_x, pad_x + horiz_avail_w)),
                        trans_clip_x,
                    });
                }
                if let (Some(iy), Some(isnap)) = (amll_inline_interlude_y, interlude_snap.as_ref())
                {
                    let base_d = (font_size * 0.24 * snap.display.dot_scale).clamp(6.0, 14.0);
                    let base_g = base_d * 0.72;
                    scene.interlude = Some(amll_lyrics_d3d11::DesktopInterlude {
                        cx: win_w * 0.5,
                        cy: iy,
                        dot_d: base_d * isnap.scale as f32,
                        dot_g: base_g * isnap.scale as f32,
                        dot_opacities: [
                            isnap.dot_opacities[0] as f32,
                            isnap.dot_opacities[1] as f32,
                            isnap.dot_opacities[2] as f32,
                        ],
                        opacity: isnap.opacity as f32,
                        vertical: false,
                    });
                }
            } else if orient == DesktopOrientation::Vertical && !vert_multi_cols.is_empty() {
                for col in &vert_multi_cols {
                    let clip_left = col.slot_left.max(0.0);
                    let clip_right = (col.slot_left + col.slot_w).min(win_w);
                    if clip_right <= clip_left + 1.0 {
                        continue;
                    }
                    let edge_fade_l = if col.slot_left < 0.0 {
                        ((col.slot_left + 36.0) / 36.0).clamp(0.0, 1.0)
                    } else {
                        1.0
                    };
                    let edge_fade_r = if col.slot_left + col.slot_w > win_w {
                        (((win_w + 36.0) - (col.slot_left + col.slot_w)) / 36.0).clamp(0.0, 1.0)
                    } else {
                        1.0
                    };
                    let col_alpha = col.alpha * edge_fade_l.min(edge_fade_r);
                    if col_alpha < 0.02 {
                        continue;
                    }
                    let is_active = Some(col.idx) == snap.active_row_index
                        || (live_pos_ms >= col.row.start_ms - 80.0
                            && live_pos_ms <= col.row.end_ms + 260.0);
                    let is_passed = live_pos_ms > col.row.end_ms + 260.0;
                    let row_state = self.amll.eval_row(
                        col.idx,
                        &col.row,
                        live_pos_ms,
                        is_active,
                        is_passed,
                        snap.playing,
                    );
                    let unlit_alpha = (snap.display.unplayed.max(0.52) * col_alpha)
                        .clamp(0.0, col_alpha);
                    scene.vert_cols.push(build_desktop_vert_col(
                        col.col_cx,
                        clip_left,
                        clip_right,
                        win_h,
                        &col.measured_main.0,
                        &col.measured_main.1,
                        col.measured_main.2,
                        col.scroll_y,
                        col.col_fs,
                        weight_u32,
                        col_alpha,
                        unlit_alpha,
                        col.row.word_timed && is_active,
                        live_pos_ms,
                        Some(&row_state),
                    ));
                    if let (Some(trans_cx), Some(m_trans)) =
                        (col.trans_cx, col.measured_trans.as_ref())
                    {
                        let ta =
                            (snap.display.trans_current.max(0.78) * col_alpha).clamp(0.0, 1.0);
                        scene.vert_cols.push(build_desktop_vert_col(
                            trans_cx,
                            clip_left,
                            clip_right,
                            win_h,
                            &m_trans.0,
                            &m_trans.1,
                            m_trans.2,
                            col.scroll_y,
                            col.col_tfs,
                            weight_u32,
                            ta,
                            ta,
                            false,
                            live_pos_ms,
                            None,
                        ));
                    }
                }
                if let (Some(ix), Some(isnap)) = (vert_inline_interlude_x, interlude_snap.as_ref())
                {
                    let base_d = (font_size * 0.24 * snap.display.dot_scale).clamp(6.0, 14.0);
                    let base_g = base_d * 0.72;
                    scene.interlude = Some(amll_lyrics_d3d11::DesktopInterlude {
                        cx: ix.clamp(vert_area_left + 12.0, vert_area_left + vert_area_w - 12.0),
                        cy: win_h * 0.5,
                        dot_d: base_d * isnap.scale as f32,
                        dot_g: base_g * isnap.scale as f32,
                        dot_opacities: [
                            isnap.dot_opacities[0] as f32,
                            isnap.dot_opacities[1] as f32,
                            isnap.dot_opacities[2] as f32,
                        ],
                        opacity: isnap.opacity as f32,
                        vertical: true,
                    });
                }
            } else if orient == DesktopOrientation::Vertical
                && let Some(row) = snap.active_row.as_ref()
            {
                let has_trans = show_trans && !row.translation.trim().is_empty();
                let main_cx = if has_trans {
                    let left_half_main = vert_area_left + vert_area_w * 0.34;
                    let right_half_main = vert_area_left + vert_area_w * 0.66;
                    left_half_main + (right_half_main - left_half_main) * trans_right_t
                } else {
                    vert_area_left + vert_area_w * 0.5
                };
                let (m_toks, m_steps, m_total) = if let Some(c) = self
                    .vert_main_cache
                    .as_ref()
                    .filter(|c| c.matches(&row.text, vert_eff_main_fs, snap.display.weight))
                {
                    (c.tokens.clone(), c.steps.clone(), c.total)
                } else {
                    let t = tokenize_vertical_row(row);
                    let (st, th) =
                        measure_vertical_steps(window, &t, vert_eff_main_fs, snap.display.weight);
                    (t, st, th)
                };
                let row_state = snap.active_row_index.map(|idx| {
                    self.amll
                        .eval_row(idx, row, live_pos_ms, true, false, snap.playing)
                });
                let unlit_alpha =
                    (snap.display.unplayed.max(0.52) * line_fade).clamp(0.0, line_fade);
                scene.vert_cols.push(build_desktop_vert_col(
                    main_cx,
                    0.0,
                    win_w,
                    win_h,
                    &m_toks,
                    &m_steps,
                    m_total,
                    vert_main_scroll,
                    vert_eff_main_fs,
                    weight_u32,
                    line_fade,
                    unlit_alpha,
                    row.word_timed,
                    live_pos_ms,
                    row_state.as_ref(),
                ));
                if has_trans {
                    let left_half_trans = vert_area_left + vert_area_w * 0.72;
                    let right_half_trans = vert_area_left + vert_area_w * 0.28;
                    let trans_cx =
                        left_half_trans + (right_half_trans - left_half_trans) * trans_right_t;
                    let (t_toks, t_steps, t_total) = if let Some(c) = self
                        .vert_trans_cache
                        .as_ref()
                        .filter(|c| {
                            c.matches(&row.translation, vert_eff_trans_fs, snap.display.weight)
                        })
                    {
                        (c.tokens.clone(), c.steps.clone(), c.total)
                    } else {
                        let trans_row = Row {
                            group: row.group,
                            text: row.translation.clone(),
                            words: Vec::new(),
                            translation: String::new(),
                            romanization: String::new(),
                            start_ms: row.start_ms,
                            end_ms: row.end_ms,
                            word_timed: false,
                            is_bg: false,
                            is_duet: false,
                        };
                        let t = tokenize_vertical_row(&trans_row);
                        let (st, th) = measure_vertical_steps(
                            window,
                            &t,
                            vert_eff_trans_fs,
                            snap.display.weight,
                        );
                        (t, st, th)
                    };
                    let ta = (snap.display.trans_current.max(0.75) * line_fade).clamp(0.0, 1.0);
                    scene.vert_cols.push(build_desktop_vert_col(
                        trans_cx,
                        0.0,
                        win_w,
                        win_h,
                        &t_toks,
                        &t_steps,
                        t_total,
                        vert_trans_scroll,
                        vert_eff_trans_fs,
                        weight_u32,
                        ta,
                        ta,
                        false,
                        live_pos_ms,
                        None,
                    ));
                }
            } else if let Some(isnap) = interlude_snap.as_ref() {
                let (ix, iy) = match orient {
                    DesktopOrientation::Horizontal => {
                        (win_w * 0.5, horiz_area_top + horiz_area_h * 0.5)
                    }
                    DesktopOrientation::Vertical => {
                        (vert_area_left + vert_area_w * 0.5, win_h * 0.5)
                    }
                };
                let base_d = (font_size * 0.28 * snap.display.dot_scale).clamp(7.0, 18.0);
                let base_g = base_d * 0.72;
                scene.interlude = Some(amll_lyrics_d3d11::DesktopInterlude {
                    cx: ix,
                    cy: iy,
                    dot_d: base_d * isnap.scale as f32,
                    dot_g: base_g * isnap.scale as f32,
                    dot_opacities: [
                        isnap.dot_opacities[0] as f32,
                        isnap.dot_opacities[1] as f32,
                        isnap.dot_opacities[2] as f32,
                    ],
                    opacity: isnap.opacity as f32,
                    vertical: orient == DesktopOrientation::Vertical,
                });
            } else if snap.interlude_range.is_none() {
                let fallback = if !snap.track_title.is_empty() {
                    if snap.track_artist.is_empty() {
                        snap.track_title.clone()
                    } else {
                        format!("{} · {}", snap.track_title, snap.track_artist)
                    }
                } else {
                    "OverLyrics · 等待播放".into()
                };
                match orient {
                    DesktopOrientation::Horizontal => {
                        scene.fallback = Some(amll_lyrics_d3d11::DesktopFallback {
                            text: fallback,
                            cx: win_w * 0.5,
                            cy: horiz_area_top + horiz_area_h * 0.5,
                            font_size: (font_size * 0.68).clamp(16.0, 26.0),
                            alpha: 0.78,
                        });
                    }
                    DesktopOrientation::Vertical => {
                        let fb_fs = (font_size * 0.66).clamp(15.0, 24.0);
                        let fb_row = Row {
                            group: 0,
                            text: fallback,
                            words: Vec::new(),
                            translation: String::new(),
                            romanization: String::new(),
                            start_ms: 0.0,
                            end_ms: 0.0,
                            word_timed: false,
                            is_bg: false,
                            is_duet: false,
                        };
                        let t = tokenize_vertical_row(&fb_row);
                        let (st, th) =
                            measure_vertical_steps(window, &t, fb_fs, snap.display.weight);
                        scene.vert_cols.push(build_desktop_vert_col(
                            vert_area_left + vert_area_w * 0.5,
                            0.0,
                            win_w,
                            win_h,
                            &t,
                            &st,
                            th,
                            0.0,
                            fb_fs,
                            weight_u32,
                            0.78,
                            0.78,
                            false,
                            0.0,
                            None,
                        ));
                    }
                }
            }

            self.amll.render_scene(
                window,
                win_w,
                win_h,
                sf,
                &snap.display,
                text_color,
                &scene,
            )
        } else {
            self.amll.release_gpu(window);
            None
        };

        let hover_fr = Box4::new(
            2.0,
            2.0,
            (win_w - 4.0).max(1.0),
            (win_h - 4.0).max(1.0),
        );

        Self::attach_pointer_handlers(active_cursor, cx)
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, _, window, cx| {
                        chrome::set_light_theme(false);

                        // 0. Pure transparent hover/drag/resize outline around the lyrics window
                        if hover_alpha > 0.01 {
                            let fr = hover_fr;
                            let border_a = if hover_resize_edges.is_some_and(|e| e.any()) {
                                0.44
                            } else {
                                0.16
                            };
                            chrome::stroke_round(
                                window,
                                fr.x,
                                fr.y,
                                fr.w,
                                fr.h,
                                15.0,
                                1.0,
                                Hsla::from(gpui_kit::rgb(0xFFFFFF)).opacity(border_a * hover_alpha),
                            );
                        }

                        // 1. Borderless 7-button elastic hover bar (smooth screen-half position, no lyric push!)
                        if hover_alpha > 0.01 {
                            for ((btn, icon), (_, rect)) in btn_specs.iter().zip(buttons.iter()) {
                                let fb = btn_feedback[btn.index()];
                                let swell = (fb.press * 0.95 + fb.hover * 0.22).clamp(0.0, 1.15);
                                if swell > 0.01 {
                                    let sx = (1.0 + fb.squeeze[0] * 0.45).max(0.75);
                                    let sy = (1.0 + fb.squeeze[1] * 0.45).max(0.75);
                                    let lw = rect.w * sx;
                                    let lh = rect.h * sy;
                                    let (rcx, rcy) = rect.centre();
                                    let lens_r = Box4::new(
                                        rcx - lw * 0.5 + fb.pull[0] * 0.65,
                                        rcy - lh * 0.5 + fb.pull[1] * 0.65,
                                        lw,
                                        lh,
                                    );
                                    chrome::paint_segmented_lens(
                                        window,
                                        lens_r,
                                        lens_r.w.min(lens_r.h) * 0.5,
                                        swell,
                                        fb,
                                        hover_alpha,
                                    );
                                }
                                let (bcx, bcy) = rect.centre();
                                let d = if *btn == Btn::Play { 16.0 } else { 15.0 };
                                let icon_box = Box4::new(bcx - d * 0.5, bcy - d * 0.5, d, d);
                                let base_op = if *btn == Btn::Translate && !show_trans {
                                    0.58
                                } else {
                                    0.84
                                };
                                let icon_col = Hsla::from(gpui_kit::rgb(0xFFFFFF))
                                    .opacity(((base_op + 0.16 * fb.hover).min(1.0)) * hover_alpha);
                                let shadow_box =
                                    Box4::new(icon_box.x, icon_box.y + 1.0, icon_box.w, icon_box.h);
                                let shadow_col = Hsla::from(gpui_kit::rgb(0x000000))
                                    .opacity(0.45 * hover_alpha);
                                if *btn == Btn::Play {
                                    icons::paint_toggle(
                                        window,
                                        cx,
                                        Icon::Play,
                                        Icon::Pause,
                                        shadow_box,
                                        shadow_col,
                                        fb,
                                        play_morph,
                                    );
                                    icons::paint_toggle(
                                        window,
                                        cx,
                                        Icon::Play,
                                        Icon::Pause,
                                        icon_box,
                                        icon_col,
                                        fb,
                                        play_morph,
                                    );
                                } else {
                                    icons::paint_elastic(
                                        window, cx, *icon, shadow_box, shadow_col, fb,
                                    );
                                    icons::paint_elastic(
                                        window, cx, *icon, icon_box, icon_col, fb,
                                    );
                                }
                            }
                        }

                        // Centerline magnetic snap guides while dragging
                        if snap_guide_x {
                            chrome::fill_round(
                                window,
                                win_w * 0.5 - 0.5,
                                6.0,
                                1.0,
                                (win_h - 12.0).max(1.0),
                                0.5,
                                Hsla::from(gpui_kit::rgb(0xFFFFFF)).opacity(0.45),
                            );
                        }
                        if snap_guide_y {
                            chrome::fill_round(
                                window,
                                6.0,
                                win_h * 0.5 - 0.5,
                                (win_w - 12.0).max(1.0),
                                1.0,
                                0.5,
                                Hsla::from(gpui_kit::rgb(0xFFFFFF)).opacity(0.45),
                            );
                        }

                        // Stationary lyric bounds (never pushed aside on hover!)
                        let horiz_area_top = 8.0_f32;
                        let horiz_area_h = (win_h - 16.0).max(60.0);
                        let vert_area_left = 8.0_f32;
                        let vert_area_w = (win_w - 16.0).max(80.0);

                        // 2. Native AMLL D3D11 surface OR classic GPUI lyrics + InterludeDots / fallback
                        let render_horiz_multi =
                            orient == DesktopOrientation::Horizontal && !amll_multi.is_empty();
                        let render_vert_multi =
                            orient == DesktopOrientation::Vertical && !vert_multi_cols.is_empty();
                        if let Some((surface, rect)) = amll_surface {
                            window.paint_custom_surface_rounded_opacity(
                                gpui_kit::Bounds {
                                    origin: point(px(rect.x), px(rect.y)),
                                    size: gpui_kit::size(px(rect.w), px(rect.h)),
                                },
                                px(0.0),
                                surface,
                                1.0,
                            );
                        } else if render_horiz_multi {
                                        let pad_x = 24.0_f32;
                                        let origin_x_box = (win_w - horiz_avail_w) * 0.5;
                                        window.with_content_mask(
                                            Some(ContentMask {
                                                bounds: gpui_kit::bounds(
                                                    point(px(0.0), px(0.0)),
                                                    gpui_kit::size(px(win_w), px(win_h)),
                                                ),
                                            }),
                                            |window| {
                                                for item in &amll_multi {
                                                    let r = &item.row;
                                                    let s = &item.shaped;
                                                    let cur_y = item.y;
                                                    // Stable translation font size (matches layout measurement) so GPUI's
                                                    // text layout & glyph caches hit 100% during scale spring transitions.
                                                    let row_tfs = (s.font_size * 0.58).clamp(10.5, 26.0);
                                                    let th = if show_trans && !r.translation.trim().is_empty() {
                                                        2.0 + row_tfs * 1.18
                                                    } else {
                                                        0.0
                                                    };
                                                    let row_bot = cur_y + s.line_height + th;
                                                    if row_bot < -8.0 || cur_y > win_h + 8.0 {
                                                        continue;
                                                    }
                                                    let edge_fade_top = if cur_y < 0.0 {
                                                        ((cur_y + 36.0) / 36.0).clamp(0.0, 1.0)
                                                    } else {
                                                        1.0
                                                    };
                                                    let edge_fade_bot = if row_bot > win_h {
                                                        (((win_h + 36.0) - row_bot) / 36.0).clamp(0.0, 1.0)
                                                    } else {
                                                        1.0
                                                    };
                                                    let edge_fade = edge_fade_top.min(edge_fade_bot);
                                                    let is_main_active = !item.exiting && Some(item.idx) == snap.active_row_index && !r.is_bg;
                                                    let is_active = !item.exiting
                                                        && (Some(item.idx) == snap.active_row_index
                                                            || (live_pos_ms >= r.start_ms - 80.0
                                                                && live_pos_ms <= r.end_ms + 260.0));
                                                    let dim = if item.exiting {
                                                        item.exit_dim * item.bg_alpha * edge_fade
                                                    } else {
                                                        (if is_active {
                                                            if r.is_bg { 0.88 } else { 1.0 }
                                                        } else if r.is_bg {
                                                            0.50
                                                        } else {
                                                            snap.display.bg_opacity.max(0.54).clamp(0.54, 0.72)
                                                        }) * item.bg_alpha
                                                            * edge_fade
                                                    };
                                                    if dim < 0.02 {
                                                        continue;
                                                    }
                                                    let mut row_light_val = paint::build_row_light(
                                                        r,
                                                        s,
                                                        live_pos_ms,
                                                        is_active,
                                                        dim,
                                                        &snap.display,
                                                    );
                                                    // Keep active desktop lyric highlights crisp pure color (1.0 alpha),
                                                    // and raise unplayed portion slightly so upcoming words stay readable.
                                                    if is_active && !r.is_bg {
                                                        row_light_val.bright = dim.clamp(0.0, 1.0);
                                                        row_light_val.dark = row_light_val.dark.max(0.52 * dim);
                                                        row_light_val.base = row_light_val.dark;
                                                    }
                                                    let natural_w = s
                                                        .lines
                                                        .first()
                                                        .map(|l| f32::from(l.layout.width))
                                                        .unwrap_or(0.0);
                                                    let row_overflow = is_main_active && auto_scroll && natural_w > horiz_avail_w;
                                                    let base_align = if display_lines > 1 && amll_has_duet {
                                                        if r.is_duet { LineAlign::Right } else { LineAlign::Left }
                                                    } else {
                                                        LineAlign::Center
                                                    };
                                                    let (rx, rw, ralign) = if row_overflow {
                                                        (pad_x - horiz_main_scroll, natural_w + 32.0, LineAlign::Left)
                                                    } else {
                                                        (origin_x_box, horiz_avail_w, base_align)
                                                    };
                                                    let draw_row = |window: &mut Window| {
                                                        paint::paint_row_with_shadow(
                                                            window,
                                                            s,
                                                            rx,
                                                            cur_y,
                                                            s.line_height,
                                                            s.font_size,
                                                            &s.words,
                                                            &row_light_val,
                                                            live_pos_ms,
                                                            item.scale,
                                                            WrapperTransform::default(),
                                                            -10000.0,
                                                            10000.0,
                                                            1.0,
                                                            rw,
                                                            ralign,
                                                            0.0,
                                                            DESKTOP_DROP_SHADOW,
                                                            Some(text_color),
                                                        );
                                                    };
                                                    if row_overflow {
                                                        window.with_content_mask(
                                                            Some(ContentMask {
                                                                bounds: gpui_kit::bounds(
                                                                    point(px(pad_x), px(amll_area_top)),
                                                                    gpui_kit::size(px(horiz_avail_w), px(amll_area_h)),
                                                                ),
                                                            }),
                                                            draw_row,
                                                        );
                                                    } else {
                                                        draw_row(window);
                                                    }
                                                    if show_trans && !r.translation.trim().is_empty() {
                                                        let trans_a = (snap.display.trans_current.max(0.78) * dim)
                                                            .clamp(0.0, 1.0);
                                                        if display_lines > 1 && amll_has_duet && !row_overflow {
                                                            let t_text = r.translation.trim();
                                                            let (tw, _) = chrome::measure(window, t_text, row_tfs, 500.0);
                                                            let tx = if r.is_duet {
                                                                (origin_x_box + horiz_avail_w - tw).max(origin_x_box)
                                                            } else {
                                                                origin_x_box
                                                            };
                                                            let col = Hsla::from(gpui_kit::rgb(text_color)).opacity(trans_a);
                                                            chrome::paint_text(window, t_text, tx, cur_y + s.line_height + 2.0, row_tfs, 500.0, col);
                                                        } else {
                                                            paint_horiz_translation(
                                                                window,
                                                                &r.translation,
                                                                win_w,
                                                                cur_y + s.line_height + 2.0,
                                                                row_tfs,
                                                                text_color,
                                                                trans_a,
                                                                is_main_active && auto_scroll,
                                                                if is_main_active { horiz_trans_scroll } else { 0.0 },
                                                            );
                                                        }
                                                    }
                                                }
                                                // Inline interlude breather squeezed between contextual rows in multi-line mode.
                                                if let (Some(iy), Some(isnap)) = (amll_inline_interlude_y, interlude_snap.as_ref()) {
                                                    let base_d = (font_size * 0.24 * snap.display.dot_scale).clamp(6.0, 14.0);
                                                    let base_g = base_d * 0.72;
                                                    let dark_text = is_dark_color(text_color);
                                                    let shadow_rgb = if dark_text { 0xFFFFFF } else { 0x000000 };
                                                    paint::paint_interlude_strip(
                                                        window,
                                                        win_w * 0.5,
                                                        iy,
                                                        base_d * isnap.scale as f32,
                                                        base_g * isnap.scale as f32,
                                                        [
                                                            isnap.dot_opacities[0] as f32,
                                                            isnap.dot_opacities[1] as f32,
                                                            isnap.dot_opacities[2] as f32,
                                                        ],
                                                        isnap.opacity as f32,
                                                        false,
                                                        Some(text_color),
                                                        Some((shadow_rgb, if dark_text { 0.0 } else { 1.5 })),
                                                    );
                                                }
                                            },
                                        );
                        } else if render_vert_multi {
                            for col in &vert_multi_cols {
                                let clip_left = col.slot_left.max(0.0);
                                let clip_right = (col.slot_left + col.slot_w).min(win_w);
                                if clip_right <= clip_left + 1.0 {
                                    continue;
                                }
                                let edge_fade_l = if col.slot_left < 0.0 {
                                    ((col.slot_left + 36.0) / 36.0).clamp(0.0, 1.0)
                                } else {
                                    1.0
                                };
                                let edge_fade_r = if col.slot_left + col.slot_w > win_w {
                                    (((win_w + 36.0) - (col.slot_left + col.slot_w)) / 36.0)
                                        .clamp(0.0, 1.0)
                                } else {
                                    1.0
                                };
                                let col_alpha = col.alpha * edge_fade_l.min(edge_fade_r);
                                if col_alpha < 0.02 {
                                    continue;
                                }
                                let col_mask = ContentMask {
                                    bounds: gpui_kit::bounds(
                                        point(px(clip_left), px(0.0)),
                                        gpui_kit::size(px((clip_right - clip_left).max(1.0)), px(win_h)),
                                    ),
                                };
                                window.with_content_mask(Some(col_mask), |window| {
                                    paint_vertical_text_column(
                                        window,
                                        col.col_cx,
                                        win_h,
                                        &col.row,
                                        if Some(col.idx) == snap.active_row_index {
                                            shaped_active.as_deref()
                                        } else {
                                            None
                                        },
                                        &snap.display,
                                        live_pos_ms,
                                        col.col_fs,
                                        text_color,
                                        col_alpha,
                                        1.0,
                                        col.scroll_y,
                                        Some(col.measured_main.as_ref()),
                                    );
                                    if let Some(trans_cx) = col.trans_cx {
                                        let trans_row = Row {
                                            group: col.row.group,
                                            text: col.row.translation.clone(),
                                            words: Vec::new(),
                                            translation: String::new(),
                                            romanization: String::new(),
                                            start_ms: col.row.start_ms,
                                            end_ms: col.row.end_ms,
                                            word_timed: false,
                                            is_bg: false,
                                            is_duet: false,
                                        };
                                        paint_vertical_text_column(
                                            window,
                                            trans_cx,
                                            win_h,
                                            &trans_row,
                                            None,
                                            &snap.display,
                                            live_pos_ms,
                                            col.col_tfs,
                                            text_color,
                                            (snap.display.trans_current.max(0.78) * col_alpha)
                                                .clamp(0.0, 1.0),
                                            1.0,
                                            col.scroll_y,
                                            col.measured_trans.as_deref(),
                                        );
                                    }
                                });
                            }
                            if let (Some(ix), Some(isnap)) = (vert_inline_interlude_x, interlude_snap.as_ref()) {
                                let base_d = (font_size * 0.24 * snap.display.dot_scale).clamp(6.0, 14.0);
                                let base_g = base_d * 0.72;
                                let dark_text = is_dark_color(text_color);
                                let shadow_rgb = if dark_text { 0xFFFFFF } else { 0x000000 };
                                paint::paint_interlude_strip(
                                    window,
                                    ix.clamp(vert_area_left + 12.0, vert_area_left + vert_area_w - 12.0),
                                    win_h * 0.5,
                                    base_d * isnap.scale as f32,
                                    base_g * isnap.scale as f32,
                                    [
                                        isnap.dot_opacities[0] as f32,
                                        isnap.dot_opacities[1] as f32,
                                        isnap.dot_opacities[2] as f32,
                                    ],
                                    isnap.opacity as f32,
                                    true,
                                    Some(text_color),
                                    Some((shadow_rgb, if dark_text { 0.0 } else { 1.5 })),
                                );
                            }
                        } else if let (Some(row), Some(shaped)) = (snap.active_row.as_ref(), shaped_active.as_ref()) {
                            if orient == DesktopOrientation::Vertical {
                                    let has_trans =
                                        show_trans && !row.translation.trim().is_empty();
                                    let main_cx = if has_trans {
                                        let left_half_main = vert_area_left + vert_area_w * 0.34;
                                        let right_half_main = vert_area_left + vert_area_w * 0.66;
                                        left_half_main + (right_half_main - left_half_main) * trans_right_t
                                    } else {
                                        vert_area_left + vert_area_w * 0.5
                                    };
                                    paint_vertical_text_column(
                                        window,
                                        main_cx,
                                        win_h,
                                        row,
                                        Some(shaped),
                                        &snap.display,
                                        live_pos_ms,
                                        vert_eff_main_fs,
                                        text_color,
                                        1.0,
                                        line_fade,
                                        vert_main_scroll,
                                        None,
                                    );
                                    if has_trans {
                                        let left_half_trans = vert_area_left + vert_area_w * 0.72;
                                        let right_half_trans = vert_area_left + vert_area_w * 0.28;
                                        let trans_cx = left_half_trans
                                            + (right_half_trans - left_half_trans) * trans_right_t;
                                        let trans_row = Row {
                                            group: row.group,
                                            text: row.translation.clone(),
                                            words: Vec::new(),
                                            translation: String::new(),
                                            romanization: String::new(),
                                            start_ms: row.start_ms,
                                            end_ms: row.end_ms,
                                            word_timed: false,
                                            is_bg: false,
                                            is_duet: false,
                                        };
                                        paint_vertical_text_column(
                                            window,
                                            trans_cx,
                                            win_h,
                                            &trans_row,
                                            None,
                                            &snap.display,
                                            live_pos_ms,
                                            vert_eff_trans_fs,
                                            text_color,
                                            snap.display.trans_current.max(0.75),
                                            line_fade,
                                            vert_trans_scroll,
                                            None,
                                        );
                                    }
                            }
                        } else {
                                if let Some(isnap) = interlude_snap.as_ref() {
                                    let (ix, iy) = match orient {
                                        DesktopOrientation::Horizontal => {
                                            (win_w * 0.5, horiz_area_top + horiz_area_h * 0.5)
                                        }
                                        DesktopOrientation::Vertical => {
                                            (vert_area_left + vert_area_w * 0.5, win_h * 0.5)
                                        }
                                    };
                                    let base_d = (font_size * 0.28 * snap.display.dot_scale).clamp(7.0, 18.0);
                                    let base_g = base_d * 0.72;
                                    let dark_text = is_dark_color(text_color);
                                    let shadow_rgb = if dark_text { 0xFFFFFF } else { 0x000000 };
                                    paint::paint_interlude_strip(
                                        window,
                                        ix,
                                        iy,
                                        base_d * isnap.scale as f32,
                                        base_g * isnap.scale as f32,
                                        [
                                            isnap.dot_opacities[0] as f32,
                                            isnap.dot_opacities[1] as f32,
                                            isnap.dot_opacities[2] as f32,
                                        ],
                                        isnap.opacity as f32,
                                        orient == DesktopOrientation::Vertical,
                                        Some(text_color),
                                        Some((shadow_rgb, if dark_text { 0.0 } else { 1.5 })),
                                    );
                                } else if snap.interlude_range.is_none() {
                                    let fallback = if !snap.track_title.is_empty() {
                                        if snap.track_artist.is_empty() {
                                            snap.track_title.clone()
                                        } else {
                                            format!("{} · {}", snap.track_title, snap.track_artist)
                                        }
                                    } else {
                                        "OverLyrics · 等待播放".into()
                                    };
                                    match orient {
                                        DesktopOrientation::Horizontal => {
                                            let fs = (font_size * 0.68).clamp(16.0, 26.0);
                                            let cy = horiz_area_top + horiz_area_h * 0.5;
                                            paint_horiz_translation(
                                                window,
                                                &fallback,
                                                win_w,
                                                cy - fs * 0.62,
                                                fs,
                                                text_color,
                                                0.78,
                                                false,
                                                0.0,
                                            );
                                        }
                                        DesktopOrientation::Vertical => {
                                            let col_cx = vert_area_left + vert_area_w * 0.5;
                                            let fb_row = Row {
                                                group: 0,
                                                text: fallback,
                                                words: Vec::new(),
                                                translation: String::new(),
                                                romanization: String::new(),
                                                start_ms: 0.0,
                                                end_ms: 0.0,
                                                word_timed: false,
                                                is_bg: false,
                                                is_duet: false,
                                            };
                                            paint_vertical_text_column(
                                                window,
                                                col_cx,
                                                win_h,
                                                &fb_row,
                                                None,
                                                &snap.display,
                                                0.0,
                                                (font_size * 0.66).clamp(15.0, 24.0),
                                                text_color,
                                                0.78,
                                                1.0,
                                                0.0,
                                                None,
                                            );
                                        }
                                    }
                                }
                        }

                        // 3. Brief lock/unlock toast
                        if let Some((msg, ta)) = toast_info.as_ref() {
                            chrome::with_theme_mode(snap.display.theme_mode.to_ui(), || {
                                chrome::paint_toast_pill_at(
                                    window,
                                    win_w * 0.5,
                                    8.0,
                                    (win_w - 24.0).max(120.0),
                                    msg,
                                    snap.display.accent_hex,
                                    *ta,
                                );
                            });
                        }
                        if let Some((tip, anchor, ta)) = btn_tooltip {
                            chrome::with_theme_mode(snap.display.theme_mode.to_ui(), || {
                                chrome::paint_tooltip_pill(
                                    window,
                                    anchor,
                                    Box4::new(0.0, 0.0, win_w, win_h),
                                    tip,
                                    ta,
                                );
                            });
                        }
                    },
                )
                .size_full(),
            )
            .into_any_element()
    }
}
