//! Desktop lyrics AMLL D3D11 scene assembly and surface rendering.

use super::layout::DesktopLyricLayout;
use super::*;

impl DesktopLyricsView {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn render_desktop_amll_surface(
        &mut self,
        snap: &DesktopSnapshot,
        ly: &DesktopLyricLayout,
        orient: DesktopOrientation,
        is_taskbar: bool,
        show_trans: bool,
        auto_scroll: bool,
        font_size: f32,
        text_color: u32,
        line_fade: f32,
        trans_right_t: f32,
        live_pos_ms: f64,
        win_w: f32,
        win_h: f32,
        sf: f32,
        interlude_snap: Option<&oly_core::interlude::InterludeSnapshot>,
        window: &mut Window,
    ) -> Option<(CustomSurfaceHandle, Box4)> {
        let use_amll = snap.display.lyric_engine == crate::player::model::LyricEngine::Amll
            && self.amll.is_available()
            && window.is_visible();
        if !use_amll {
            self.amll.release_gpu(window);
            return None;
        }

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
        let horiz_area_top = if is_taskbar { 2.0_f32 } else { 8.0_f32 };
        let horiz_area_h = if is_taskbar {
            (win_h - 4.0).max(24.0)
        } else {
            (win_h - 16.0).max(60.0)
        };
        let vert_area_left = 8.0_f32;
        let vert_area_w = (win_w - 16.0).max(80.0);
        let weight_u32 = snap.display.weight.round().clamp(100.0, 900.0) as u32;

        if orient.is_horizontal_like() && !ly.amll_multi.is_empty() {
            let pad_x = if is_taskbar { 10.0_f32 } else { 24.0_f32 };
            let origin_x_box = (win_w - ly.horiz_avail_w) * 0.5;
            for item in &ly.amll_multi {
                let Some(r) = item.row(snap) else {
                    continue;
                };
                let s = &item.shaped;
                let cur_y = item.y;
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
                let row_overflow = is_main_active && auto_scroll && natural_w > ly.horiz_avail_w;
                let align = if ly.display_lines > 1 && ly.amll_has_duet {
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
                        let t_over = is_main_active && auto_scroll && tw > ly.horiz_avail_w;
                        (
                            ta,
                            if t_over { ly.horiz_trans_scroll } else { 0.0 },
                            t_over.then_some((pad_x, pad_x + ly.horiz_avail_w)),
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
                    avail_w: ly.horiz_avail_w,
                    scroll_x: if row_overflow { ly.horiz_main_scroll } else { 0.0 },
                    trans_scroll_x,
                    clip_x: row_overflow.then_some((pad_x, pad_x + ly.horiz_avail_w)),
                    trans_clip_x,
                });
            }
            if let (Some(iy), Some(isnap)) = (ly.amll_inline_interlude_y, interlude_snap) {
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
        } else if orient == DesktopOrientation::Vertical && !ly.vert_multi_cols.is_empty() {
            for col in &ly.vert_multi_cols {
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
                let Some(col_row) = col.row(snap) else {
                    continue;
                };
                let is_active = Some(col.idx) == snap.active_row_index
                    || (live_pos_ms >= col_row.start_ms - 80.0
                        && live_pos_ms <= col_row.end_ms + 260.0);
                let is_passed = live_pos_ms > col_row.end_ms + 260.0;
                let row_state = self.amll.eval_row(
                    col.idx,
                    col_row,
                    live_pos_ms,
                    is_active,
                    is_passed,
                    snap.playing,
                );
                let unlit_alpha =
                    (snap.display.unplayed.max(0.52) * col_alpha).clamp(0.0, col_alpha);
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
                    col_row.word_timed && is_active,
                    live_pos_ms,
                    Some(&row_state),
                ));
                if let (Some(trans_cx), Some(m_trans)) =
                    (col.trans_cx, col.measured_trans.as_ref())
                {
                    let ta = (snap.display.trans_current.max(0.78) * col_alpha).clamp(0.0, 1.0);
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
            if let (Some(ix), Some(isnap)) = (ly.vert_inline_interlude_x, interlude_snap) {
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
            let m_measured = if let Some(c) = self
                .vert_main_cache
                .as_ref()
                .filter(|c| c.matches(&row.text, ly.vert_eff_main_fs, snap.display.weight))
            {
                Arc::clone(&c.measured)
            } else {
                let t = tokenize_vertical_row(row);
                let (st, th) =
                    measure_vertical_steps(window, &t, ly.vert_eff_main_fs, snap.display.weight);
                Arc::new((t, st, th))
            };
            let row_state = snap.active_row_index.map(|idx| {
                self.amll
                    .eval_row(idx, row, live_pos_ms, true, false, snap.playing)
            });
            let unlit_alpha = (snap.display.unplayed.max(0.52) * line_fade).clamp(0.0, line_fade);
            scene.vert_cols.push(build_desktop_vert_col(
                main_cx,
                0.0,
                win_w,
                win_h,
                &m_measured.0,
                &m_measured.1,
                m_measured.2,
                ly.vert_main_scroll,
                ly.vert_eff_main_fs,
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
                let t_measured = if let Some(c) = self.vert_trans_cache.as_ref().filter(|c| {
                    c.matches(&row.translation, ly.vert_eff_trans_fs, snap.display.weight)
                }) {
                    Arc::clone(&c.measured)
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
                        ly.vert_eff_trans_fs,
                        snap.display.weight,
                    );
                    Arc::new((t, st, th))
                };
                let ta = (snap.display.trans_current.max(0.75) * line_fade).clamp(0.0, 1.0);
                scene.vert_cols.push(build_desktop_vert_col(
                    trans_cx,
                    0.0,
                    win_w,
                    win_h,
                    &t_measured.0,
                    &t_measured.1,
                    t_measured.2,
                    ly.vert_trans_scroll,
                    ly.vert_eff_trans_fs,
                    weight_u32,
                    ta,
                    ta,
                    false,
                    live_pos_ms,
                    None,
                ));
            }
        } else if let Some(isnap) = interlude_snap {
            let (ix, iy) = match orient {
                DesktopOrientation::Horizontal | DesktopOrientation::Taskbar => {
                    (win_w * 0.5, horiz_area_top + horiz_area_h * 0.5)
                }
                DesktopOrientation::Vertical => (vert_area_left + vert_area_w * 0.5, win_h * 0.5),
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
                DesktopOrientation::Horizontal | DesktopOrientation::Taskbar => {
                    scene.fallback = Some(amll_lyrics_d3d11::DesktopFallback {
                        text: fallback,
                        cx: win_w * 0.5,
                        cy: horiz_area_top + horiz_area_h * 0.5,
                        font_size: if is_taskbar {
                            (win_h * 0.34).clamp(12.0, 16.0)
                        } else {
                            (font_size * 0.68).clamp(16.0, 26.0)
                        },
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

        self.amll
            .render_scene(window, win_w, win_h, sf, &snap.display, text_color, &scene)
    }
}
