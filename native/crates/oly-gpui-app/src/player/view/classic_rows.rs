//! Classic CPU-laid-out lyric rows, springs, interlude dots, and end-credits planning.

use super::*;

impl PlayerView {
    /// Builds the group stack, interlude dots, and bottom credits for one frame.
    ///
    /// The offset is whatever the scroll engine holds; automatic alignment only
    /// resumes when all AMLL joint conditions hold (quiet debounce, focus
    /// change out of browsing, active playback or end credits, and target in
    /// render range).
    pub(super) fn plan_rows(&mut self, m: &Metrics, dt_ms: f64) -> (Vec<PlanRow>, Option<PlanInterlude>, Option<PlanBottom>) {
        if self.rows.is_empty() {
            self.scroll.set_bounds(0.0, 0.0);
            return (Vec::new(), None, None);
        }
        let time = self
            .hover_seek_preview_ms
            .map(|ms| ms + self.player_base_offset_ms() + self.sync.offset_ms() as f64)
            .unwrap_or_else(|| self.lyric_time());
        let now = self.now_ms();
        let force_seek = std::mem::take(&mut self.pending_seek);
        let step = self.lyric_timeline.sync_at(time, self.playing, now, force_seek);
        let groups = self.lyric_timeline.groups();
        let group_count = groups.len();
        if group_count == 0 {
            self.scroll.set_bounds(0.0, 0.0);
            return (Vec::new(), None, None);
        }

        let mut non_playback_layout_change = false;
        if self.playing != self.prev_playing {
            self.prev_playing = self.playing;
            self.interlude_dots.set_playing(self.playing);
            if self.playing {
                self.browse_idle_ms = now;
            }
            non_playback_layout_change = true;
        }
        if self.prev_viewport != (m.lyrics.w, m.lyrics.h) {
            self.prev_viewport = (m.lyrics.w, m.lyrics.h);
            non_playback_layout_change = true;
        }
        if self.prev_display.as_ref() != Some(&self.display) {
            let feel_changed = self
                .prev_display
                .as_ref()
                .is_some_and(|d| d.spring_feel != self.display.spring_feel);
            self.prev_display = Some(self.display);
            if feel_changed {
                self.pos_y_params = self.display.spring_params();
                self.interlude_dots.update_spring_params(self.pos_y_params);
            }
            non_playback_layout_change = true;
        }

        let is_initial = self.group_motion.len() != group_count;
        if is_initial
            || step.diff.is_interlude_changed
            || step.diff.is_scroll_to_changed
            || step.diff.is_end_of_song_changed
            || step.diff.is_time_jumped
        {
            let interval = self
                .lyric_timeline
                .group_start_interval(step.snapshot.scroll_to_index);
            let policy = oly_core::scroll::pos_y_spring_policy(
                step.diff.is_time_jumped,
                step.snapshot.active_interlude.is_some(),
                interval,
                step.snapshot.is_end_of_song,
            );
            let (s_scale, d_scale) = match self.display.spring_feel {
                model::SpringFeel::Soft => (0.62, 1.45),
                model::SpringFeel::Standard => (1.0, 1.0),
                model::SpringFeel::Lively => (1.5, 0.72),
            };
            self.pos_y_params = oly_core::scroll::SpringParams {
                stiffness: policy.stiffness * s_scale,
                damping: policy.damping * d_scale,
                mass: self.display.spring_params().mass,
                soft: false,
            };
            self.interlude_dots.update_spring_params(self.pos_y_params);
        }

        self.interlude_dots.sync_clock(time);
        let can_display_interlude = if let Some(inter) = step.snapshot.active_interlude {
            self.interlude_dots.set_interlude(
                inter.start_ms,
                inter.end_ms,
                step.snapshot.current_ms,
                step.diff.is_time_jumped,
                inter.anchor_line_index,
            )
        } else {
            self.interlude_dots
                .clear_interlude(step.diff.is_time_jumped);
            false
        };

        let has_duet = self.rows.iter().any(|r| r.is_duet);
        let wrap_width = m.lyrics.w * if has_duet { 0.85 } else { 1.0 };
        let bottom_shaped = self
            .shaper
            .bottom_line(&self.bottom_text, m, &self.display, wrap_width)
            .ok()
            .flatten();
        let has_bottom_content = bottom_shaped.is_some();

        let row_count = self.rows.len();
        let mut main_shaped: Vec<Option<Arc<RowLines>>> = Vec::with_capacity(group_count);
        let mut bg_shaped: Vec<Option<Arc<RowLines>>> = Vec::with_capacity(group_count);
        for g in groups {
            main_shaped.push(
                self.shaper
                    .row_indexed(
                        self.trans.rows_rev,
                        g.main_row,
                        row_count,
                        &self.rows[g.main_row],
                        m,
                        &self.display,
                        wrap_width,
                    )
                    .ok(),
            );
            bg_shaped.push(
                g.bg_row.and_then(|ri| {
                    self.shaper
                        .row_indexed(
                            self.trans.rows_rev,
                            ri,
                            row_count,
                            &self.rows[ri],
                            m,
                            &self.display,
                            wrap_width,
                        )
                        .ok()
                }),
            );
        }

        if is_initial {
            self.group_bg_slide = (0..group_count)
                .map(|g| {
                    let hidden = if groups[g].is_bg_first { 80.0 } else { -80.0 };
                    let initial = if step.active_groups[g] || !self.playing {
                        0.0
                    } else {
                        hidden
                    };
                    model::RowMotion::new(initial)
                })
                .collect();
            self.group_bg_alpha = (0..group_count)
                .map(|g| if step.active_groups[g] || !self.playing { 1.0 } else { 0.0 })
                .collect();
            let init_passed_boundary = step
                .snapshot
                .active_interlude
                .map(|i| (i.anchor_line_index + 1).max(0) as usize)
                .unwrap_or(step.snapshot.scroll_to_index);
            self.group_passed_alpha = (0..group_count)
                .map(|g| {
                    if self.display.hide_passed_lines
                        && self.playing
                        && g < init_passed_boundary
                    {
                        0.0
                    } else {
                        1.0
                    }
                })
                .collect();
            self.main_scale = (0..group_count)
                .map(|_| model::RowMotion::new(100.0))
                .collect();
            self.bg_scale = (0..group_count)
                .map(|_| model::RowMotion::new(100.0))
                .collect();
        }

        let pad_bg = model::row_padding(m, &self.display, true);
        let pad_main = model::row_padding(m, &self.display, false);
        let bg_gap = m.font * 0.3;
        let mut group_heights = Vec::with_capacity(group_count);
        for g in 0..group_count {
            let main_h = main_shaped[g]
                .as_ref()
                .map(|l| l.height)
                .unwrap_or(m.line_height);
            let h = if let Some(bg_lines) = bg_shaped[g].as_ref() {
                let bg_inner_h = (bg_lines.height - 2.0 * pad_bg).max(0.0);
                let bg_block_h = bg_gap + bg_inner_h;
                if groups[g].is_bg_first {
                    let active_prog =
                        model::bg_wrapper_progress(self.group_bg_slide[g].position());
                    main_h + bg_block_h * active_prog
                } else if step.active_groups[g] || !self.playing {
                    main_h + bg_block_h
                } else {
                    main_h
                }
            } else {
                main_h
            };
            group_heights.push(h);
        }

        if step.diff.is_time_jumped && !self.scroll.is_direct() {
            self.browse_state = None;
            self.follow.resume_now();
            let cur = self.scroll.offset();
            self.scroll.engine_mut().reset(cur);
        }
        self.scroll.tick(now);
        let mut just_exited_browsing = false;
        if self.scroll.is_browsing() {
            self.browse_state = Some((
                step.snapshot.scroll_to_index,
                step.snapshot.focus_on_interlude,
                step.snapshot.is_end_of_song,
            ));
        } else if let Some((prev_group, prev_interlude, prev_end)) = self.browse_state {
            let in_render_range = if step.snapshot.is_end_of_song && has_bottom_content {
                let h = bottom_shaped.as_ref().map(|b| b.height).unwrap_or(0.0);
                self.bottom_motion.as_ref().is_some_and(|bm| {
                    let top = m.lyrics.y + bm.position() as f32 + pad_main;
                    h > 0.0
                        && top < m.lyric_viewport.bottom()
                        && top + h > m.lyric_viewport.y
                })
            } else {
                let target_g = step.snapshot.scroll_to_index.min(group_count - 1);
                let h = group_heights[target_g];
                self.group_motion.get(target_g).is_some_and(|gm| {
                    let top = m.lyrics.y + gm.position() as f32;
                    h > 0.0
                        && top < m.lyric_viewport.bottom()
                        && top + h > m.lyric_viewport.y
                })
            };
            let idle_elapsed = !self.scroll.is_direct()
                && !self.scroll.is_browsing()
                && (now - self.browse_idle_ms >= 3000.0);
            if self.playing
                && (idle_elapsed
                    || crate::player::playback::can_auto_resume_browsing(crate::player::playback::AutoResumeInput {
                        is_direct: self.scroll.is_direct(),
                        can_resume_after_idle: self.scroll.can_resume_auto_align(now),
                        focus_on_interlude: step.snapshot.focus_on_interlude,
                        prev_scroll_to: prev_group,
                        prev_focus_interlude: prev_interlude,
                        prev_end_of_song: prev_end,
                        scroll_to_index: step.snapshot.scroll_to_index,
                        is_end_of_song: step.snapshot.is_end_of_song,
                        has_bottom_content,
                        playing_contains_target: step
                            .snapshot
                            .playing
                            .contains(&step.snapshot.scroll_to_index),
                        target_in_render_range: in_render_range,
                    }))
            {
                self.browse_state = None;
                self.follow.resume_now();
                let cur = self.scroll.offset();
                self.scroll.engine_mut().reset(cur);
                just_exited_browsing = true;
            }
        }
        if just_exited_browsing {
            let policy = oly_core::scroll::pos_y_spring_policy(
                true,
                step.snapshot.active_interlude.is_some(),
                None,
                step.snapshot.is_end_of_song,
            );
            let (s_scale, d_scale) = match self.display.spring_feel {
                model::SpringFeel::Soft => (0.62, 1.45),
                model::SpringFeel::Standard => (1.0, 1.0),
                model::SpringFeel::Lively => (1.5, 0.72),
            };
            self.pos_y_params = oly_core::scroll::SpringParams {
                stiffness: policy.stiffness * s_scale,
                damping: policy.damping * d_scale,
                mass: self.display.spring_params().mass,
                soft: false,
            };
            self.interlude_dots.update_spring_params(self.pos_y_params);
        }

        let manual = self.browse_state.is_some();
        let focal_target = self.focus_controller.resolve(
            &step.snapshot,
            group_count,
            manual,
            has_bottom_content,
            can_display_interlude,
        );

        let dot_diameter = m.font * 0.27 * self.display.dot_scale;
        let dot_gap = m.font * 0.18;
        let dots_inner_w = dot_diameter * 3.0 + dot_gap * 2.0;
        let dots_box_h = (m.win_h * 0.01)
            .clamp(m.font * 0.5, m.font * 3.0)
            .max(dot_diameter);
        let dots_elem_h = dots_box_h + m.font * 0.8;
        let dot_margin = m.font * 0.4;
        let total_interlude_h = dots_elem_h + dot_margin * 2.0;

        let layout_interlude_anchor = if can_display_interlude {
            step.snapshot.active_interlude.map(|i| i.anchor_line_index)
        } else {
            None
        }
        .or_else(|| match focal_target {
            oly_core::timeline::FocalTarget::Interlude(a) => Some(a),
            _ => None,
        });
        let interlude_slot = layout_interlude_anchor.map(|a| (a, total_interlude_h));

        let geo = model::group_geometry(
            &group_heights,
            focal_target,
            m.anchor_px,
            interlude_slot,
            has_bottom_content,
        );
        self.scroll.set_bounds(geo.min as f64, geo.max as f64);

        let offset = self.follow.step_configured(
            self.scroll.offset(),
            geo.follow_target() as f64,
            manual,
            dt_ms,
            None,
            self.display.enable_spring,
            self.pos_y_params,
        );
        self.scroll.move_to(offset);

        let offset = self.scroll.offset() as f32;
        let browsing = manual || self.follow.is_direct();
        let direct = self.scroll.is_direct();
        let snap_pos = direct || !self.display.enable_spring;

        if self.group_motion.len() != group_count {
            let base = if browsing { offset } else { geo.follow_target() };
            self.group_motion = geo
                .tops
                .iter()
                .map(|top| model::RowMotion::new((*top + base) as f64))
                .collect();
        }

        if can_display_interlude
            && let (Some(inter), Some(inter_top)) =
                (step.snapshot.active_interlude, geo.interlude_top)
        {
            let interlude_y = inter_top + if browsing { offset } else { geo.follow_target() };
            let target_y = m.lyrics.y + interlude_y + dot_margin + m.font * 0.4;
            let next_idx = ((inter.anchor_line_index + 1).max(0) as usize).min(group_count - 1);
            let next_is_duet = groups[next_idx].is_duet;
            let center_no_duet = !self.display.show_cover && !has_duet && self.tool.mode() == Some(Mode::Window);
            let dots_right = self.display.align_right ^ next_is_duet;
            let dots_x = if center_no_duet {
                m.lyrics.x + (m.lyrics.w - dots_inner_w).max(0.0) * 0.5
            } else if dots_right {
                m.lyrics.right() - dots_inner_w
            } else {
                m.lyrics.x
            };
            self.interlude_dots
                .set_transform(dots_x as f64, target_y as f64, snap_pos, self.pos_y_params);
        }
        self.interlude_dots.update(dt_ms);
        let plan_interlude = self.interlude_dots.visible_snapshot().map(|(snap, ix, iy)| PlanInterlude {
            x: ix as f32,
            y: iy as f32 + (dots_box_h - dot_diameter) * 0.5,
            dot_diameter,
            dot_gap,
            scale: snap.scale as f32,
            opacity: snap.opacity as f32,
            dot_opacities: [
                snap.dot_opacities[0] as f32,
                snap.dot_opacities[1] as f32,
                snap.dot_opacities[2] as f32,
            ],
        });

        let top_bound = m.lyrics.y - m.line_height * 2.0;
        let bottom_bound = m.lyrics.bottom() + m.line_height * 2.0;
        let disable_stagger = browsing
            || just_exited_browsing
            || step.diff.is_time_jumped
            || non_playback_layout_change
            || is_initial;
        let mut delay = 0.0;
        let mut base_delay = if disable_stagger { 0.0 } else { 0.05 };
        let passed_boundary = step
            .snapshot
            .active_interlude
            .map(|i| (i.anchor_line_index + 1).max(0) as usize)
            .unwrap_or(step.snapshot.scroll_to_index);

        let main_scale_params = oly_core::scroll::SpringParams {
            stiffness: 100.0,
            damping: 25.0,
            mass: 2.0,
            soft: false,
        };
        let bg_scale_params = oly_core::scroll::SpringParams {
            stiffness: 50.0,
            damping: 20.0,
            mass: 1.0,
            soft: false,
        };

        let mut out = Vec::with_capacity(self.rows.len());
        for g in 0..group_count {
            let group = &groups[g];
            let target_y = geo.tops[g] + if browsing { offset } else { geo.follow_target() };
            let group_y = self.group_motion[g].step(
                target_y as f64,
                snap_pos,
                delay,
                dt_ms,
                self.pos_y_params,
            ) as f32;
            let group_screen_top = m.lyrics.y + group_y;
            let is_active = step.active_groups[g];

            let scale_target_main = if !is_active && self.playing && self.display.enable_scale {
                97.0
            } else {
                100.0
            };
            let line_scale_main = self.main_scale[g].step(
                scale_target_main,
                !self.display.enable_spring,
                0.0,
                dt_ms,
                main_scale_params,
            ) as f32
                / 100.0;

            let scale_target_bg = if !is_active && self.playing { 75.0 } else { 100.0 };
            let line_scale_bg = self.bg_scale[g].step(
                scale_target_bg,
                !self.display.enable_spring,
                0.0,
                dt_ms,
                bg_scale_params,
            ) as f32
                / 100.0;

            let hidden_slide_y = if group.is_bg_first { 80.0 } else { -80.0 };
            let target_slide_y = if is_active || !self.playing {
                0.0
            } else {
                hidden_slide_y
            };
            let slide_y = self.group_bg_slide[g].step(
                target_slide_y,
                snap_pos,
                delay,
                dt_ms,
                self.pos_y_params,
            );
            let target_bg_alpha = if is_active || !self.playing { 1.0 } else { 0.0 };
            self.group_bg_alpha[g] = model::step_opacity(
                self.group_bg_alpha[g],
                target_bg_alpha,
                dt_ms,
                300.0,
                snap_pos || is_initial,
            );

            if target_y + group_heights[g] >= 0.0 {
                delay += base_delay;
                if g >= step.snapshot.scroll_to_index {
                    base_delay /= 1.05;
                }
            }

            let hide_passed = self.display.hide_passed_lines
                && self.playing
                && !browsing
                && g < passed_boundary;
            let target_passed_alpha = if hide_passed { 0.0 } else { 1.0 };
            let passed_alpha = model::step_opacity(
                self.group_passed_alpha[g],
                target_passed_alpha,
                dt_ms,
                300.0,
                snap_pos || is_initial,
            );
            self.group_passed_alpha[g] = passed_alpha;
            if passed_alpha <= 0.005 {
                continue;
            }
            let Some(main_lines) = main_shaped[g].as_ref() else {
                continue;
            };

            let blur = if self.display.blur_max && !is_active && !browsing {
                let focal_g = step.snapshot.scroll_to_index;
                let d = if g < focal_g {
                    focal_g - g + 1
                } else {
                    g.saturating_sub(step.latest_group)
                };
                let scale = self.display.blur_strength / 100.0;
                (1.0 + d as f32).min(5.0) * scale * if m.win_w <= 1024.0 { 0.8 } else { 1.0 }
            } else {
                0.0
            };
            let trans_alpha = if step.highlighted_groups[g] {
                self.display.trans_current
            } else {
                self.display.trans_opacity
            };

            // One wrapper covers main, translation, romanization and visible BG.
            let (hover_outer, _) = crate::player::playback::row_bounds(
                m.lyric_viewport, self.display.align_right,
                self.rows[group.main_row].is_duet, has_duet,
            );
            let hover_region = Some((group.main_row,
                Box4::new(hover_outer.x, group_screen_top, hover_outer.w, group_heights[g])));
            let mut main_draw_top = group_screen_top + pad_main;
            let mut bg_plan: Option<PlanRow> = None;

            if let (Some(bg_row_idx), Some(bg_lines)) = (group.bg_row, bg_shaped[g].as_ref()) {
                let bg_inner_h = (bg_lines.height - 2.0 * pad_bg).max(0.0);
                let bg_block_h = bg_gap + bg_inner_h;
                let active_prog = model::bg_wrapper_progress(slide_y);
                let w_scale = model::bg_wrapper_scale(active_prog);
                let translate_y = (slide_y / 100.0) as f32 * bg_inner_h;

                let (bg_base_top, pivot_y) = if group.is_bg_first {
                    let slot_h = bg_block_h * active_prog;
                    main_draw_top = group_screen_top + slot_h + pad_main;
                    let base = group_screen_top + pad_main - bg_block_h * (1.0 - active_prog);
                    let draw = base + translate_y;
                    (draw, draw + bg_inner_h)
                } else {
                    let base = group_screen_top + main_lines.height - pad_main + bg_gap;
                    let draw = base + translate_y;
                    (draw, draw)
                };

                let bg_alpha = self.group_bg_alpha[g];
                let bg_hidden = !is_active
                    && self.playing
                    && ((slide_y - hidden_slide_y).abs() < 0.1 || bg_alpha <= 0.001);
                if !bg_hidden
                    && bg_alpha > 0.001
                    && bg_base_top <= bottom_bound
                    && bg_base_top + bg_inner_h >= top_bound
                {
                    let bg_row = &self.rows[bg_row_idx];
                    let light = row_light(bg_row, time, is_active, true, &self.display);
                    let mut row_light = RowLight {
                        base: light.dark * bg_alpha * passed_alpha,
                        dark: light.dark * bg_alpha * passed_alpha,
                        bright: light.bright * bg_alpha * passed_alpha,
                        mask: None,
                        glow: light.glow.map(|mut g| {
                            for v in &mut g {
                                *v *= bg_alpha * passed_alpha;
                            }
                            g
                        }),
                    };
                    if light.sweep.is_some() {
                        row_light.mask = Some(self.mask_positions(bg_row, bg_lines));
                    }
                    let (bounds, align_right) = crate::player::playback::row_bounds(
                        m.lyrics,
                        self.display.align_right,
                        bg_row.is_duet,
                        has_duet,
                    );
                    let align = if !self.display.show_cover && !has_duet && self.tool.mode() == Some(Mode::Window) {
                        paint::LineAlign::Center
                    } else if align_right {
                        paint::LineAlign::Right
                    } else {
                        paint::LineAlign::Left
                    };
                    let pivot_x = align.pivot_x(bounds.x, bounds.w);
                    bg_plan = Some(PlanRow {
                        hover_region,
                        lines: bg_lines.clone(),
                        bounds,
                        align,
                        light: row_light,
                        translation_alpha: trans_alpha * bg_alpha * passed_alpha,
                        roman_alpha: self.display.phonetic_opacity * bg_alpha * passed_alpha,
                        scale: line_scale_bg,
                        wrapper: paint::WrapperTransform {
                            scale: w_scale,
                            pivot_x,
                            pivot_y,
                        },
                        blur,
                        top: bg_base_top,
                    });
                }
            }

            if let Some(bg_row_plan) = bg_plan {
                out.push(bg_row_plan);
            }

            if main_draw_top <= bottom_bound && main_draw_top + main_lines.height >= top_bound {
                let main_row = &self.rows[group.main_row];
                let light = row_light(main_row, time, is_active, false, &self.display);
                let mut row_light = RowLight {
                    base: light.dark * passed_alpha,
                    dark: light.dark * passed_alpha,
                    bright: light.bright * passed_alpha,
                    mask: None,
                    glow: light.glow.map(|mut g| {
                        for v in &mut g {
                            *v *= passed_alpha;
                        }
                        g
                    }),
                };
                if light.sweep.is_some() {
                    row_light.mask = Some(self.mask_positions(main_row, main_lines));
                }
                let (bounds, align_right) = crate::player::playback::row_bounds(
                    m.lyrics,
                    self.display.align_right,
                    main_row.is_duet,
                    has_duet,
                );
                let align = if !self.display.show_cover && !has_duet && self.tool.mode() == Some(Mode::Window) {
                    paint::LineAlign::Center
                } else if align_right {
                    paint::LineAlign::Right
                } else {
                    paint::LineAlign::Left
                };
                out.push(PlanRow {
                    hover_region,
                    lines: main_lines.clone(),
                    bounds,
                    align,
                    light: row_light,
                    translation_alpha: trans_alpha * passed_alpha,
                    roman_alpha: self.display.phonetic_opacity * passed_alpha,
                    scale: line_scale_main,
                    wrapper: paint::WrapperTransform::default(),
                    blur,
                    top: main_draw_top,
                });
            }
        }

        let plan_bottom = if let Some(bottom_lines) = bottom_shaped {
            let is_bottom_focused = focal_target == oly_core::timeline::FocalTarget::Bottom;
            let target_y = geo.bottom_top + if browsing { offset } else { geo.follow_target() };
            let bottom_y = self
                .bottom_motion
                .get_or_insert_with(|| model::RowMotion::new(target_y as f64))
                .step(
                    target_y as f64,
                    snap_pos,
                    delay,
                    dt_ms,
                    self.pos_y_params,
                ) as f32;
            self.bottom_target_alpha = if is_bottom_focused { 0.85 } else { 0.2 };
            self.bottom_alpha = model::step_opacity(
                self.bottom_alpha,
                self.bottom_target_alpha,
                dt_ms,
                400.0,
                snap_pos || is_initial,
            );
            let bottom_blur = if self.display.blur_max && !is_bottom_focused && !browsing {
                let d = group_count.saturating_sub(step.latest_group);
                (1.0 + d as f32).min(5.0) * if m.win_w <= 1024.0 { 0.8 } else { 1.0 }
            } else {
                0.0
            };
            let bottom_screen_top = m.lyrics.y + bottom_y + pad_main;
            if bottom_screen_top <= bottom_bound
                && bottom_screen_top + bottom_lines.height >= top_bound
            {
                let (bounds, align_right) = crate::player::playback::row_bounds(
                    m.lyrics,
                    self.display.align_right,
                    false,
                    has_duet,
                );
                let align = if !self.display.show_cover && !has_duet && self.tool.mode() == Some(Mode::Window) {
                    paint::LineAlign::Center
                } else if align_right {
                    paint::LineAlign::Right
                } else {
                    paint::LineAlign::Left
                };
                Some(PlanBottom {
                    lines: bottom_lines,
                    x_base: bounds.x,
                    wrap_width: bounds.w,
                    align,
                    top: bottom_screen_top,
                    alpha: self.bottom_alpha,
                    blur: bottom_blur,
                })
            } else {
                None
            }
        } else {
            self.bottom_motion = None;
            None
        };

        (out, plan_interlude, plan_bottom)
    }

    /// Mask positions for the active row, in the reference's own units.
    ///
    /// The legacy build animates a `mask-position` across the word box; the
    /// ported keyframe generator produces exactly those stops, so the wipe here
    /// is the same curve rather than a per-word linear ramp.
    pub(super) fn mask_positions(&self, row: &Row, lines: &RowLines) -> Vec<f32> {
        let progress = paint::line_progress(self.lyric_time(), row.start_ms, row.duration_ms());
        lines.masks.iter().map(|frames| position_at(frames, progress)).collect()
    }
}
