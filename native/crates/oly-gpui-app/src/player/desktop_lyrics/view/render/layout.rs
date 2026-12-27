//! Desktop lyrics horizontal/vertical multi-line spring layout and overflow scroll.

use super::*;
use crate::player::paint;

pub(super) struct AmllMultiRow {
    pub(super) idx: usize,
    pub(super) exiting_row: Option<Arc<Row>>,
    pub(super) shaped: Arc<RowLines>,
    pub(super) y: f32,
    pub(super) bg_alpha: f32,
    pub(super) scale: f32,
    pub(super) exiting: bool,
    pub(super) exit_dim: f32,
}

impl AmllMultiRow {
    #[inline]
    pub(super) fn row<'a>(&'a self, snap: &'a DesktopSnapshot) -> Option<&'a Row> {
        self.exiting_row.as_deref().or_else(|| snap.rows.get(self.idx))
    }
}

pub(super) struct VertMultiCol {
    pub(super) idx: usize,
    pub(super) exiting_row: Option<Arc<Row>>,
    pub(super) slot_left: f32,
    pub(super) slot_w: f32,
    pub(super) col_cx: f32,
    pub(super) trans_cx: Option<f32>,
    pub(super) col_fs: f32,
    pub(super) col_tfs: f32,
    pub(super) alpha: f32,
    pub(super) scroll_y: f32,
    pub(super) measured_main: Arc<(Vec<VerticalToken>, Vec<f32>, f32)>,
    pub(super) measured_trans: Option<Arc<(Vec<VerticalToken>, Vec<f32>, f32)>>,
}

impl VertMultiCol {
    #[inline]
    pub(super) fn row<'a>(&'a self, snap: &'a DesktopSnapshot) -> Option<&'a Row> {
        self.exiting_row.as_deref().or_else(|| snap.rows.get(self.idx))
    }
}

pub(super) struct DesktopLyricLayout {
    pub(super) horiz_avail_w: f32,
    pub(super) display_lines: u8,
    pub(super) shaped_active: Option<Arc<RowLines>>,
    pub(super) amll_has_duet: bool,
    pub(super) amll_area_top: f32,
    pub(super) amll_area_h: f32,
    pub(super) amll_inline_interlude_y: Option<f32>,
    pub(super) amll_multi: Vec<AmllMultiRow>,
    pub(super) vert_main_scroll: f32,
    pub(super) vert_trans_scroll: f32,
    pub(super) vert_eff_main_fs: f32,
    pub(super) vert_eff_trans_fs: f32,
    pub(super) horiz_main_scroll: f32,
    pub(super) horiz_trans_scroll: f32,
    pub(super) vert_inline_interlude_x: Option<f32>,
    pub(super) vert_multi_cols: Vec<VertMultiCol>,
}

/// Chooses the target `bar_side_t` (`0.0` = top/left, `1.0` = bottom/right) so the floating
/// toolbar always faces toward the center of the monitor:
/// - Horizontal in upper half of screen -> `1.0` (toolbar below lyrics)
/// - Horizontal in lower half of screen -> `0.0` (toolbar above lyrics)
/// - Vertical in left half of screen -> `1.0` (toolbar on right)
/// - Vertical in right half of screen -> `0.0` (toolbar on left)
#[inline]
pub(super) fn desktop_toolbar_side_target(
    orient: DesktopOrientation,
    in_top_half: bool,
    in_right_half: bool,
) -> f32 {
    match orient {
        DesktopOrientation::Horizontal | DesktopOrientation::Taskbar => {
            if in_top_half { 1.0 } else { 0.0 }
        }
        DesktopOrientation::Vertical => {
            if !in_right_half { 1.0 } else { 0.0 }
        }
    }
}

/// Reserves a dedicated toolbar lane on the active `bar_side_t` edge so the 7-button
/// frosted capsule never collides with lyrics in either Horizontal or Vertical mode.
/// Returns `(horiz_top, horiz_h, vert_left, vert_w)`.
pub(super) fn desktop_lyric_safe_bounds(
    orient: DesktopOrientation,
    win_w: f32,
    win_h: f32,
    bar_side_t: f32,
) -> (f32, f32, f32, f32) {
    let t = bar_side_t.clamp(0.0, 1.0);
    match orient {
        DesktopOrientation::Taskbar => (
            2.0,
            (win_h - 4.0).max(24.0),
            8.0,
            (win_w - 16.0).max(80.0),
        ),
        DesktopOrientation::Horizontal => {
            // Toolbar occupies y = 8..40 when bar_side_t == 0 (top), or (win_h-40)..(win_h-8) when 1 (bottom).
            let top = 44.0 + (8.0 - 44.0) * t;
            let h = (win_h - 52.0).max(52.0);
            (top, h, 8.0, (win_w - 16.0).max(80.0))
        }
        DesktopOrientation::Vertical => {
            // Toolbar occupies x = 8..40 when bar_side_t == 0 (left), or (win_w-40)..(win_w-8) when 1 (right).
            let left = 44.0 + (8.0 - 44.0) * t;
            let w = (win_w - 52.0).max(60.0);
            (8.0, (win_h - 16.0).max(60.0), left, w)
        }
    }
}

impl DesktopLyricsView {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn compute_desktop_lyric_layout(
        &mut self,
        snap: &DesktopSnapshot,
        orient: DesktopOrientation,
        is_taskbar: bool,
        show_trans: bool,
        auto_scroll: bool,
        font_size: f32,
        win_w: f32,
        win_h: f32,
        bar_side_t: f32,
        live_pos_ms: f64,
        dt: f64,
        amll_snap_instant: bool,
        interlude_snap: Option<&oly_core::interlude::InterludeSnapshot>,
        window: &mut Window,
    ) -> DesktopLyricLayout {
        let horiz_avail_w = if is_taskbar {
            (win_w - 20.0).max(120.0)
        } else {
            (win_w - 48.0).max(200.0)
        };
        let display_lines = if is_taskbar {
            1
        } else {
            self.cfg.display_lines.clamp(1, 3)
        };
        let shaped_active = if orient == DesktopOrientation::Vertical {
            snap.active_row.as_ref().and_then(|row| {
                self.shape_single_line(row, &snap.display, font_size, horiz_avail_w, auto_scroll)
            })
        } else {
            None
        };
        let amll_has_duet = snap.rows.iter().any(|r| r.is_duet);
        let (amll_area_top, amll_area_h, v_safe_left, v_safe_w) =
            desktop_lyric_safe_bounds(orient, win_w, win_h, bar_side_t);

        let mut amll_inline_interlude_y: Option<f32> = None;
        let in_interlude = interlude_snap.is_some() || snap.interlude_range.is_some();
        let amll_multi: Vec<AmllMultiRow> = if orient.is_horizontal_like()
            && !snap.rows.is_empty()
            && (snap.active_row.is_some() || (display_lines > 1 && in_interlude))
        {
            if amll_snap_instant || !snap.display.enable_spring {
                self.amll_exiting.clear();
                self.amll_prev_rows.clear();
            }
            let max_lines = display_lines.clamp(1, 3) as usize;
            let selected_indices = if max_lines > 1 && in_interlude {
                select_interlude_multi_indices(
                    &snap.rows,
                    snap.active_row_index,
                    live_pos_ms,
                    max_lines,
                )
            } else if max_lines == 1 {
                snap.active_row_index
                    .filter(|&i| i < snap.rows.len() && !snap.rows[i].text.trim().is_empty())
                    .map(|i| vec![i])
                    .unwrap_or_else(|| {
                        select_amll_multi_indices(
                            &snap.rows,
                            snap.active_row_index,
                            live_pos_ms,
                            1,
                        )
                    })
            } else {
                select_amll_multi_indices(&snap.rows, snap.active_row_index, live_pos_ms, max_lines)
            };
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

            let mut shaped_window: Vec<(usize, Arc<RowLines>, f32, f32, f32)> =
                Vec::with_capacity(selected_indices.len());
            for &idx in &selected_indices {
                let r = &snap.rows[idx];
                if r.text.trim().is_empty() {
                    continue;
                }
                let is_singing =
                    live_pos_ms >= r.start_ms - 80.0 && live_pos_ms <= r.end_ms + 260.0;
                let is_active = Some(idx) == snap.active_row_index || is_singing;
                let bg_target = 1.0_f32;
                let init_alpha = if amll_snap_instant
                    || !snap.display.enable_spring
                    || self.amll_prev_rows.is_empty()
                {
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
                if let Some(s) =
                    self.shape_single_line(r, &snap.display, base_row_fs, horiz_avail_w, auto_scroll)
                {
                    let row_tfs = if is_taskbar {
                        (s.font_size * 0.76).clamp(10.0, 13.5)
                    } else {
                        (s.font_size * 0.58).clamp(10.5, 26.0)
                    };
                    let th = if show_trans && !r.translation.trim().is_empty() {
                        (if is_taskbar { 1.0 } else { 2.0 }) + row_tfs * 1.16
                    } else {
                        0.0
                    };
                    let total_row_h = s.line_height + th + if is_taskbar { 0.0 } else { gap };
                    shaped_window.push((idx, s, total_row_h, bg_alpha, row_scale));
                }
            }

            let inline_dot_slot = if max_lines > 1 {
                interlude_snap.map(|isnap| {
                    let base_d = (base_row_fs * 0.28 * snap.display.dot_scale).clamp(7.0, 16.0);
                    let h = (base_d * 1.8 * isnap.opacity as f32).max(0.0);
                    let insert_pos = shaped_window
                        .iter()
                        .position(|(idx, ..)| snap.rows[*idx].start_ms > live_pos_ms)
                        .unwrap_or(shaped_window.len());
                    (insert_pos, h)
                })
            } else {
                None
            };
            let extra_dot_h = inline_dot_slot.map(|(_, h)| h).unwrap_or(0.0);

            let total_stack_h: f32 = (shaped_window
                .iter()
                .map(|(_, _, h, _, _)| *h)
                .sum::<f32>()
                + extra_dot_h
                - gap)
                .max(0.0);
            let mut target_ys = vec![0.0_f32; shaped_window.len()];
            let mut y_cur = if max_lines == 1 {
                amll_area_top + ((amll_area_h - total_stack_h) * 0.5).max(0.0)
            } else {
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
            for (k, (_, _, h, _, _)) in shaped_window.iter().enumerate() {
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
                                Arc::new(p_row.clone()),
                                p_shaped,
                                exit_y,
                                1.0,
                                p_dim,
                            ));
                        }
                    }
                }
            }
            self.amll_exiting
                .retain(|(ei, ..)| !selected_indices.contains(ei));
            self.amll_prev_rows = shaped_window
                .iter()
                .map(|(i, s, h, bg_a, _)| {
                    let r = &snap.rows[*i];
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
                        exiting_row: Some(Arc::clone(e_row)),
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

            for (k, (idx, shaped, row_h, bg_alpha, row_scale)) in
                shaped_window.into_iter().enumerate()
            {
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
                let delay = if direct || max_lines <= 1 {
                    0.0
                } else {
                    (k as f64) * 0.018
                };
                let cur_y = sp.step(ty, direct, delay, dt, spring_params) as f32;
                out.push(AmllMultiRow {
                    idx,
                    exiting_row: None,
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

        let mut vert_main_scroll = self.vert_main_scroll;
        let mut vert_trans_scroll = self.vert_trans_scroll;
        let mut vert_eff_main_fs = font_size;
        let mut vert_eff_trans_fs = (font_size * 0.62).clamp(12.0, 40.0);
        let mut horiz_main_scroll = self.horiz_main_scroll;
        let mut horiz_trans_scroll = self.horiz_trans_scroll;
        let scroll_alpha = (1.0 - (-dt / 180.0).exp()) as f32;

        if orient.is_horizontal_like() {
            let active_horiz = if !amll_multi.is_empty() {
                amll_multi.iter().find_map(|m| {
                    let r = m.row(snap)?;
                    (Some(m.idx) == snap.active_row_index && !r.is_bg).then_some((r, &m.shaped))
                })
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
                        let (tw, _) =
                            chrome::measure(window, row.translation.trim(), trans_fs, 500.0);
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
                    measured: Arc::new((tokens, steps, total)),
                });
            }
            if let Some(main_cache) = self.vert_main_cache.as_ref() {
                let main_total = main_cache.measured.2;
                if auto_scroll {
                    let main_wt = shaped_active.as_ref().is_some_and(|s| s.word_timed);
                    let main_target = compute_vertical_scroll_target(
                        &main_cache.measured.0,
                        &main_cache.measured.1,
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
                        let min_fs = 12.0_f32.min(font_size);
                        vert_eff_main_fs =
                            (font_size * (vis_h / main_total) * 0.96).clamp(min_fs, font_size);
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
                        measured: Arc::new((tokens, steps, total)),
                    });
                }
                if let Some(trans_cache) = self.vert_trans_cache.as_ref() {
                    let trans_total = trans_cache.measured.2;
                    if auto_scroll {
                        vert_eff_trans_fs = max_trans_fs;
                        let trans_target = compute_vertical_scroll_target(
                            &trans_cache.measured.0,
                            &trans_cache.measured.1,
                            trans_total,
                            vis_h,
                            live_pos_ms,
                            row.start_ms,
                            row.duration_ms(),
                            false,
                        );
                        self.vert_trans_scroll +=
                            (trans_target - self.vert_trans_scroll) * scroll_alpha;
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
                select_interlude_multi_indices(
                    &snap.rows,
                    snap.active_row_index,
                    live_pos_ms,
                    max_lines,
                )
            } else {
                select_amll_multi_indices(&snap.rows, snap.active_row_index, live_pos_ms, max_lines)
            };
            let v_area_left = v_safe_left;
            let v_area_w = v_safe_w;
            let slot_w = (v_area_w / max_lines as f32).max(28.0);
            let col_fs = (font_size.min(slot_w * if show_trans { 0.42 } else { 0.64 }))
                .clamp(13.0, MAX_FONT);
            let col_tfs = (col_fs * 0.58).clamp(11.0, 24.0);
            let spring_params = desktop_spring_params(snap.display.spring_feel);
            let vis_h = (win_h - 36.0).max(60.0);
            let prev_first_idx = self.vert_prev_cols.first().map(|(i, ..)| *i);
            let first_new_idx = v_indices.first().copied().unwrap_or(0);
            // Traditional vertical CJK typography reads strictly right-to-left: column 0 sits rightmost.
            let first_slot_cx = v_area_left + v_area_w - slot_w * 0.5;
            if !amll_snap_instant && snap.display.enable_spring {
                let prev = std::mem::take(&mut self.vert_prev_cols);
                for (p_idx, p_fs, p_tfs, p_scroll, p_sw, p_alpha, p_measured) in prev {
                    if !v_indices.contains(&p_idx)
                        && !self.vert_exiting_cols.iter().any(|(ei, ..)| *ei == p_idx)
                    {
                        if let Some(p_row) = snap.rows.get(p_idx) {
                            let exit_x = if p_idx < first_new_idx {
                                first_slot_cx + p_sw * 0.42
                            } else {
                                self.vert_col_springs
                                    .get(&p_idx)
                                    .map(|m| m.position() as f32)
                                    .unwrap_or(first_slot_cx)
                            };
                            self.vert_exiting_cols.push((
                                p_idx,
                                Arc::new(p_row.clone()),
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
            self.vert_exiting_cols
                .retain(|(ei, ..)| !v_indices.contains(ei));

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
                        exiting_row: Some(Arc::clone(e_row)),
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
            self.vert_exiting_cols
                .retain(|(_, _, _, _, _, _, a, _, _)| *a > 0.01);

            let mut next_prev = Vec::with_capacity(v_indices.len());
            let direct = amll_snap_instant || !snap.display.enable_spring;
            for (k, &v_idx) in v_indices.iter().enumerate() {
                let r = &snap.rows[v_idx];
                if r.text.trim().is_empty() {
                    continue;
                }
                let is_active = Some(v_idx) == snap.active_row_index
                    || (live_pos_ms >= r.start_ms - 80.0 && live_pos_ms <= r.end_ms + 260.0);
                let init_alpha = if direct || prev_first_idx.is_none() {
                    1.0
                } else {
                    0.0
                };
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
                let slot_left = v_area_left + v_area_w - (k + 1) as f32 * slot_w;
                let target_cx = slot_left + slot_w * 0.5;
                if interlude_snap.is_some()
                    && vert_inline_interlude_x.is_none()
                    && r.start_ms > live_pos_ms
                {
                    vert_inline_interlude_x = Some(if k == 0 {
                        target_cx + slot_w * 0.42
                    } else {
                        target_cx + slot_w * 0.5
                    });
                }
                let sp = self.vert_col_springs.entry(v_idx).or_insert_with(|| {
                    let start_x = if direct {
                        target_cx as f64
                    } else {
                        let from_leading = prev_first_idx.is_some_and(|pf| v_idx < pf);
                        let delta = if from_leading {
                            slot_w * 0.42
                        } else {
                            -slot_w * 0.42
                        };
                        (target_cx + delta) as f64
                    };
                    crate::player::model::RowMotion::new(start_x)
                });
                let delay = if direct { 0.0 } else { (k as f64) * 0.018 };
                let cur_cx = sp.step(target_cx as f64, direct, delay, dt, spring_params) as f32;
                let has_trans = show_trans && !r.translation.trim().is_empty() && slot_w >= 46.0;
                let (main_cx, trans_cx) = if has_trans {
                    let sep = (slot_w * 0.21).max(col_fs * 0.62).min(slot_w * 0.30);
                    (cur_cx + sep * 0.85, Some(cur_cx - sep * 0.95))
                } else {
                    (cur_cx, None)
                };
                let eff_fs = if r.is_bg {
                    (col_fs * snap.display.bg_scale.clamp(0.55, 0.90)).max(11.0)
                } else {
                    col_fs
                };
                let fs_bits = eff_fs.to_bits();
                let tfs_bits = col_tfs.to_bits();
                let wt_bits = snap.display.weight.to_bits();
                let entry = self.vert_multi_cache.entry(v_idx).or_insert_with(|| {
                    let toks = tokenize_vertical_row(r);
                    let (st, th) =
                        measure_vertical_steps(window, &toks, eff_fs, snap.display.weight);
                    (fs_bits, wt_bits, Arc::new((toks, st, th)), None)
                });
                if entry.0 != fs_bits || entry.1 != wt_bits {
                    let toks = tokenize_vertical_row(r);
                    let (st, th) =
                        measure_vertical_steps(window, &toks, eff_fs, snap.display.weight);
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
                    exiting_row: None,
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
            let exit_v_ids: Vec<usize> =
                self.vert_exiting_cols.iter().map(|(i, ..)| *i).collect();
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

        DesktopLyricLayout {
            horiz_avail_w,
            display_lines,
            shaped_active,
            amll_has_duet,
            amll_area_top,
            amll_area_h,
            amll_inline_interlude_y,
            amll_multi,
            vert_main_scroll,
            vert_trans_scroll,
            vert_eff_main_fs,
            vert_eff_trans_fs,
            horiz_main_scroll,
            horiz_trans_scroll,
            vert_inline_interlude_x,
            vert_multi_cols,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{DesktopOrientation, desktop_lyric_safe_bounds, desktop_toolbar_side_target};

    #[test]
    fn desktop_safe_bounds_never_collide_with_toolbar_lane() {
        let (ht0, hh0, _, _) =
            desktop_lyric_safe_bounds(DesktopOrientation::Horizontal, 800.0, 144.0, 0.0);
        assert!(ht0 >= 40.0, "top toolbar (y=8..40) must not overlap lyrics");
        assert!(ht0 + hh0 <= 144.0);

        let (ht1, hh1, _, _) =
            desktop_lyric_safe_bounds(DesktopOrientation::Horizontal, 800.0, 144.0, 1.0);
        assert!(ht1 + hh1 <= 144.0 - 40.0, "bottom toolbar must not overlap lyrics");

        let (_, _, vl0, vw0) =
            desktop_lyric_safe_bounds(DesktopOrientation::Vertical, 144.0, 800.0, 0.0);
        assert!(vl0 >= 40.0, "left toolbar (x=8..40) must not overlap vertical columns");
        assert!(vl0 + vw0 <= 144.0);

        let (_, _, vl1, vw1) =
            desktop_lyric_safe_bounds(DesktopOrientation::Vertical, 144.0, 800.0, 1.0);
        assert!(vl1 + vw1 <= 144.0 - 40.0, "right toolbar must not overlap vertical columns");
    }

    #[test]
    fn desktop_toolbar_side_faces_screen_interior() {
        // Horizontal: upper half -> bottom (1.0), lower half -> top (0.0).
        assert_eq!(desktop_toolbar_side_target(DesktopOrientation::Horizontal, true, false), 1.0);
        assert_eq!(desktop_toolbar_side_target(DesktopOrientation::Horizontal, false, true), 0.0);
        // Vertical: left half -> right (1.0), right half -> left (0.0).
        assert_eq!(desktop_toolbar_side_target(DesktopOrientation::Vertical, false, false), 1.0);
        assert_eq!(desktop_toolbar_side_target(DesktopOrientation::Vertical, true, true), 0.0);
    }
}
