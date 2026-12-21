//! Desktop lyrics canvas paint pass (hover frame, toolbar, AMLL/classic lyrics, toast, tooltip).

use super::layout::DesktopLyricLayout;
use super::*;
use crate::player::paint;

pub(super) struct DesktopPaintArgs {
    pub(super) snap: Arc<DesktopSnapshot>,
    pub(super) ly: DesktopLyricLayout,
    pub(super) amll_surface: Option<(CustomSurfaceHandle, Box4)>,
    pub(super) orient: DesktopOrientation,
    pub(super) is_taskbar: bool,
    pub(super) show_trans: bool,
    pub(super) auto_scroll: bool,
    pub(super) font_size: f32,
    pub(super) text_color: u32,
    pub(super) hover_alpha: f32,
    pub(super) hover_fr: Box4,
    pub(super) hover_resize_edges: Option<ResizeEdges>,
    pub(super) tb_vis: f32,
    pub(super) tb_slide_y: f32,
    pub(super) win_w: f32,
    pub(super) win_h: f32,
    pub(super) btn_specs: [(Btn, Icon); Btn::COUNT],
    pub(super) buttons: Vec<(Btn, Box4)>,
    pub(super) btn_feedback: [Feedback; Btn::COUNT],
    pub(super) play_morph: f32,
    pub(super) snap_guide_x: bool,
    pub(super) snap_guide_y: bool,
    pub(super) live_pos_ms: f64,
    pub(super) line_fade: f32,
    pub(super) trans_right_t: f32,
    pub(super) interlude_snap: Option<oly_core::interlude::InterludeSnapshot>,
    pub(super) toast_info: Option<(String, f32)>,
    pub(super) btn_tooltip: Option<(&'static str, Box4, f32)>,
}

pub(super) fn paint_desktop_canvas(
    a: &DesktopPaintArgs,
    window: &mut Window,
    cx: &mut App,
) {
    chrome::set_light_theme(false);

    // 0. Pure transparent hover/drag/resize outline around the lyrics window
    if a.hover_alpha > 0.01 && a.tb_vis > 0.01 {
        let fr = a.hover_fr;
        let border_a = if a.hover_resize_edges.is_some_and(|e| e.any()) {
            0.44
        } else {
            0.16
        };
        if a.is_taskbar {
            chrome::fill_round(
                window,
                fr.x,
                fr.y + a.tb_slide_y,
                fr.w,
                fr.h,
                8.0,
                Hsla::from(gpui_kit::rgb(0xFFFFFF)).opacity(0.06 * a.hover_alpha * a.tb_vis),
            );
        }
        chrome::stroke_round(
            window,
            fr.x,
            fr.y + a.tb_slide_y,
            fr.w,
            fr.h,
            if a.is_taskbar { 8.0 } else { 15.0 },
            1.0,
            Hsla::from(gpui_kit::rgb(0xFFFFFF)).opacity(border_a * a.hover_alpha * a.tb_vis),
        );
    }

    // 1. Borderless 7-button elastic hover bar (omitted in Taskbar mode; right-click opens More)
    if a.hover_alpha > 0.01 && !a.is_taskbar {
        for ((btn, icon), (_, rect)) in a.btn_specs.iter().zip(a.buttons.iter()) {
            let fb = a.btn_feedback[btn.index()];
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
                    a.hover_alpha,
                );
            }
            let (bcx, bcy) = rect.centre();
            let d = if *btn == Btn::Play { 16.0 } else { 15.0 };
            let icon_box = Box4::new(bcx - d * 0.5, bcy - d * 0.5, d, d);
            let base_op = if *btn == Btn::Translate && !a.show_trans {
                0.58
            } else {
                0.84
            };
            let icon_col = Hsla::from(gpui_kit::rgb(0xFFFFFF))
                .opacity(((base_op + 0.16 * fb.hover).min(1.0)) * a.hover_alpha);
            let shadow_box = Box4::new(icon_box.x, icon_box.y + 1.0, icon_box.w, icon_box.h);
            let shadow_col = Hsla::from(gpui_kit::rgb(0x000000)).opacity(0.45 * a.hover_alpha);
            if *btn == Btn::Play {
                icons::paint_toggle(
                    window,
                    cx,
                    Icon::Play,
                    Icon::Pause,
                    shadow_box,
                    shadow_col,
                    fb,
                    a.play_morph,
                );
                icons::paint_toggle(
                    window,
                    cx,
                    Icon::Play,
                    Icon::Pause,
                    icon_box,
                    icon_col,
                    fb,
                    a.play_morph,
                );
            } else {
                icons::paint_elastic(window, cx, *icon, shadow_box, shadow_col, fb);
                icons::paint_elastic(window, cx, *icon, icon_box, icon_col, fb);
            }
        }
    }

    // Centerline magnetic snap guides while dragging
    if a.snap_guide_x {
        chrome::fill_round(
            window,
            a.win_w * 0.5 - 0.5,
            6.0,
            1.0,
            (a.win_h - 12.0).max(1.0),
            0.5,
            Hsla::from(gpui_kit::rgb(0xFFFFFF)).opacity(0.45),
        );
    }
    if a.snap_guide_y {
        chrome::fill_round(
            window,
            6.0,
            a.win_h * 0.5 - 0.5,
            (a.win_w - 12.0).max(1.0),
            1.0,
            0.5,
            Hsla::from(gpui_kit::rgb(0xFFFFFF)).opacity(0.45),
        );
    }

    let horiz_area_top = if a.is_taskbar { 2.0_f32 } else { 8.0_f32 };
    let horiz_area_h = if a.is_taskbar {
        (a.win_h - 4.0).max(24.0)
    } else {
        (a.win_h - 16.0).max(60.0)
    };
    let vert_area_left = 8.0_f32;
    let vert_area_w = (a.win_w - 16.0).max(80.0);

    // 2. Native AMLL D3D11 surface OR classic GPUI lyrics + InterludeDots / fallback
    let render_horiz_multi = a.orient.is_horizontal_like() && !a.ly.amll_multi.is_empty();
    let render_vert_multi =
        a.orient == DesktopOrientation::Vertical && !a.ly.vert_multi_cols.is_empty();
    if a.tb_vis <= 0.01 {
        // Taskbar hidden: skip lyric draw while hidden.
    } else if let Some((surface, rect)) = a.amll_surface {
        window.paint_custom_surface_rounded_opacity(
            gpui_kit::Bounds {
                origin: point(px(rect.x), px(rect.y + a.tb_slide_y)),
                size: gpui_kit::size(px(rect.w), px(rect.h)),
            },
            px(0.0),
            surface,
            a.tb_vis,
        );
    } else if render_horiz_multi {
        let pad_x = if a.is_taskbar { 10.0_f32 } else { 24.0_f32 };
        let origin_x_box = (a.win_w - a.ly.horiz_avail_w) * 0.5;
        window.with_content_mask(
            Some(ContentMask {
                bounds: gpui_kit::bounds(
                    point(px(0.0), px(0.0)),
                    gpui_kit::size(px(a.win_w), px(a.win_h)),
                ),
            }),
            |window| {
                for item in &a.ly.amll_multi {
                    let Some(r) = item.row(&a.snap) else {
                        continue;
                    };
                    let s = &item.shaped;
                    let cur_y = item.y + a.tb_slide_y;
                    let row_tfs = if a.is_taskbar {
                        (s.font_size * 0.76).clamp(10.0, 13.5)
                    } else {
                        (s.font_size * 0.58).clamp(10.5, 26.0)
                    };
                    let th = if a.show_trans && !r.translation.trim().is_empty() {
                        (if a.is_taskbar { 1.0 } else { 2.0 }) + row_tfs * 1.16
                    } else {
                        0.0
                    };
                    let row_bot = cur_y + s.line_height + th;
                    if row_bot < -8.0 || cur_y > a.win_h + 8.0 {
                        continue;
                    }
                    let edge_fade_top = if cur_y < 0.0 {
                        ((cur_y + 36.0) / 36.0).clamp(0.0, 1.0)
                    } else {
                        1.0
                    };
                    let edge_fade_bot = if row_bot > a.win_h {
                        (((a.win_h + 36.0) - row_bot) / 36.0).clamp(0.0, 1.0)
                    } else {
                        1.0
                    };
                    let edge_fade = edge_fade_top.min(edge_fade_bot);
                    let is_main_active =
                        !item.exiting && Some(item.idx) == a.snap.active_row_index && !r.is_bg;
                    let is_active = !item.exiting
                        && (Some(item.idx) == a.snap.active_row_index
                            || (a.live_pos_ms >= r.start_ms - 80.0
                                && a.live_pos_ms <= r.end_ms + 260.0));
                    let dim = if item.exiting {
                        item.exit_dim * item.bg_alpha * edge_fade
                    } else {
                        (if is_active {
                            if r.is_bg { 0.88 } else { 1.0 }
                        } else if r.is_bg {
                            0.50
                        } else {
                            a.snap.display.bg_opacity.max(0.54).clamp(0.54, 0.72)
                        }) * item.bg_alpha
                            * edge_fade
                    };
                    if dim < 0.02 {
                        continue;
                    }
                    let mut row_light_val = paint::build_row_light(
                        r,
                        s,
                        a.live_pos_ms,
                        is_active,
                        dim,
                        &a.snap.display,
                    );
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
                    let row_overflow =
                        is_main_active && a.auto_scroll && natural_w > a.ly.horiz_avail_w;
                    let base_align = if a.ly.display_lines > 1 && a.ly.amll_has_duet {
                        if r.is_duet {
                            LineAlign::Right
                        } else {
                            LineAlign::Left
                        }
                    } else {
                        LineAlign::Center
                    };
                    let (rx, rw, ralign) = if row_overflow {
                        (pad_x - a.ly.horiz_main_scroll, natural_w + 32.0, LineAlign::Left)
                    } else {
                        (origin_x_box, a.ly.horiz_avail_w, base_align)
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
                            a.live_pos_ms,
                            item.scale,
                            WrapperTransform::default(),
                            -10000.0,
                            10000.0,
                            1.0,
                            rw,
                            ralign,
                            0.0,
                            DESKTOP_DROP_SHADOW,
                            Some(a.text_color),
                        );
                    };
                    if row_overflow {
                        window.with_content_mask(
                            Some(ContentMask {
                                bounds: gpui_kit::bounds(
                                    point(px(pad_x), px(a.ly.amll_area_top)),
                                    gpui_kit::size(px(a.ly.horiz_avail_w), px(a.ly.amll_area_h)),
                                ),
                            }),
                            draw_row,
                        );
                    } else {
                        draw_row(window);
                    }
                    if a.show_trans && !r.translation.trim().is_empty() {
                        let trans_a = (a.snap.display.trans_current.max(0.78) * dim).clamp(0.0, 1.0);
                        if a.ly.display_lines > 1 && a.ly.amll_has_duet && !row_overflow {
                            let t_text = r.translation.trim();
                            let (tw, _) = chrome::measure(window, t_text, row_tfs, 500.0);
                            let tx = if r.is_duet {
                                (origin_x_box + a.ly.horiz_avail_w - tw).max(origin_x_box)
                            } else {
                                origin_x_box
                            };
                            let col = Hsla::from(gpui_kit::rgb(a.text_color)).opacity(trans_a);
                            chrome::paint_text(
                                window,
                                t_text,
                                tx,
                                cur_y + s.line_height + 2.0,
                                row_tfs,
                                500.0,
                                col,
                            );
                        } else {
                            paint_horiz_translation(
                                window,
                                &r.translation,
                                a.win_w,
                                cur_y + s.line_height + 2.0,
                                row_tfs,
                                a.text_color,
                                trans_a,
                                is_main_active && a.auto_scroll,
                                if is_main_active {
                                    a.ly.horiz_trans_scroll
                                } else {
                                    0.0
                                },
                            );
                        }
                    }
                }
                if let (Some(iy), Some(isnap)) =
                    (a.ly.amll_inline_interlude_y, a.interlude_snap.as_ref())
                {
                    let base_d = (a.font_size * 0.24 * a.snap.display.dot_scale).clamp(6.0, 14.0);
                    let base_g = base_d * 0.72;
                    let dark_text = is_dark_color(a.text_color);
                    let shadow_rgb = if dark_text { 0xFFFFFF } else { 0x000000 };
                    paint::paint_interlude_strip(
                        window,
                        a.win_w * 0.5,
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
                        Some(a.text_color),
                        Some((shadow_rgb, if dark_text { 0.0 } else { 1.5 })),
                    );
                }
            },
        );
    } else if render_vert_multi {
        for col in &a.ly.vert_multi_cols {
            let clip_left = col.slot_left.max(0.0);
            let clip_right = (col.slot_left + col.slot_w).min(a.win_w);
            if clip_right <= clip_left + 1.0 {
                continue;
            }
            let edge_fade_l = if col.slot_left < 0.0 {
                ((col.slot_left + 36.0) / 36.0).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let edge_fade_r = if col.slot_left + col.slot_w > a.win_w {
                (((a.win_w + 36.0) - (col.slot_left + col.slot_w)) / 36.0).clamp(0.0, 1.0)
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
                    gpui_kit::size(px((clip_right - clip_left).max(1.0)), px(a.win_h)),
                ),
            };
            window.with_content_mask(Some(col_mask), |window| {
                let Some(col_row) = col.row(&a.snap) else {
                    return;
                };
                paint_vertical_text_column(
                    window,
                    col.col_cx,
                    a.win_h,
                    col_row,
                    if Some(col.idx) == a.snap.active_row_index {
                        a.ly.shaped_active.as_deref()
                    } else {
                        None
                    },
                    &a.snap.display,
                    a.live_pos_ms,
                    col.col_fs,
                    a.text_color,
                    col_alpha,
                    1.0,
                    col.scroll_y,
                    Some(col.measured_main.as_ref()),
                );
                if let Some(trans_cx) = col.trans_cx {
                    let trans_row = Row {
                        group: col_row.group,
                        text: col_row.translation.clone(),
                        words: Vec::new(),
                        translation: String::new(),
                        romanization: String::new(),
                        start_ms: col_row.start_ms,
                        end_ms: col_row.end_ms,
                        word_timed: false,
                        is_bg: false,
                        is_duet: false,
                    };
                    paint_vertical_text_column(
                        window,
                        trans_cx,
                        a.win_h,
                        &trans_row,
                        None,
                        &a.snap.display,
                        a.live_pos_ms,
                        col.col_tfs,
                        a.text_color,
                        (a.snap.display.trans_current.max(0.78) * col_alpha).clamp(0.0, 1.0),
                        1.0,
                        col.scroll_y,
                        col.measured_trans.as_deref(),
                    );
                }
            });
        }
        if let (Some(ix), Some(isnap)) =
            (a.ly.vert_inline_interlude_x, a.interlude_snap.as_ref())
        {
            let base_d = (a.font_size * 0.24 * a.snap.display.dot_scale).clamp(6.0, 14.0);
            let base_g = base_d * 0.72;
            let dark_text = is_dark_color(a.text_color);
            let shadow_rgb = if dark_text { 0xFFFFFF } else { 0x000000 };
            paint::paint_interlude_strip(
                window,
                ix.clamp(vert_area_left + 12.0, vert_area_left + vert_area_w - 12.0),
                a.win_h * 0.5,
                base_d * isnap.scale as f32,
                base_g * isnap.scale as f32,
                [
                    isnap.dot_opacities[0] as f32,
                    isnap.dot_opacities[1] as f32,
                    isnap.dot_opacities[2] as f32,
                ],
                isnap.opacity as f32,
                true,
                Some(a.text_color),
                Some((shadow_rgb, if dark_text { 0.0 } else { 1.5 })),
            );
        }
    } else if let (Some(row), Some(shaped)) =
        (a.snap.active_row.as_ref(), a.ly.shaped_active.as_ref())
    {
        if a.orient == DesktopOrientation::Vertical {
            let has_trans = a.show_trans && !row.translation.trim().is_empty();
            let main_cx = if has_trans {
                let left_half_main = vert_area_left + vert_area_w * 0.34;
                let right_half_main = vert_area_left + vert_area_w * 0.66;
                left_half_main + (right_half_main - left_half_main) * a.trans_right_t
            } else {
                vert_area_left + vert_area_w * 0.5
            };
            paint_vertical_text_column(
                window,
                main_cx,
                a.win_h,
                row,
                Some(shaped),
                &a.snap.display,
                a.live_pos_ms,
                a.ly.vert_eff_main_fs,
                a.text_color,
                1.0,
                a.line_fade,
                a.ly.vert_main_scroll,
                None,
            );
            if has_trans {
                let left_half_trans = vert_area_left + vert_area_w * 0.72;
                let right_half_trans = vert_area_left + vert_area_w * 0.28;
                let trans_cx =
                    left_half_trans + (right_half_trans - left_half_trans) * a.trans_right_t;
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
                    a.win_h,
                    &trans_row,
                    None,
                    &a.snap.display,
                    a.live_pos_ms,
                    a.ly.vert_eff_trans_fs,
                    a.text_color,
                    a.snap.display.trans_current.max(0.75),
                    a.line_fade,
                    a.ly.vert_trans_scroll,
                    None,
                );
            }
        }
    } else if let Some(isnap) = a.interlude_snap.as_ref() {
        let (ix, iy) = match a.orient {
            DesktopOrientation::Horizontal | DesktopOrientation::Taskbar => {
                (a.win_w * 0.5, horiz_area_top + horiz_area_h * 0.5 + a.tb_slide_y)
            }
            DesktopOrientation::Vertical => (vert_area_left + vert_area_w * 0.5, a.win_h * 0.5),
        };
        let base_d = (a.font_size * 0.28 * a.snap.display.dot_scale).clamp(7.0, 18.0);
        let base_g = base_d * 0.72;
        let dark_text = is_dark_color(a.text_color);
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
            a.orient == DesktopOrientation::Vertical,
            Some(a.text_color),
            Some((shadow_rgb, if dark_text { 0.0 } else { 1.5 })),
        );
    } else if a.snap.interlude_range.is_none() {
        let fallback = if !a.snap.track_title.is_empty() {
            if a.snap.track_artist.is_empty() {
                a.snap.track_title.clone()
            } else {
                format!("{} · {}", a.snap.track_title, a.snap.track_artist)
            }
        } else {
            "OverLyrics · 等待播放".into()
        };
        match a.orient {
            DesktopOrientation::Horizontal | DesktopOrientation::Taskbar => {
                let fs = if a.is_taskbar {
                    (a.win_h * 0.34).clamp(12.0, 16.0)
                } else {
                    (a.font_size * 0.68).clamp(16.0, 26.0)
                };
                let cy = horiz_area_top + horiz_area_h * 0.5 + a.tb_slide_y;
                paint_horiz_translation(
                    window,
                    &fallback,
                    a.win_w,
                    cy - fs * 0.62,
                    fs,
                    a.text_color,
                    0.78 * a.tb_vis,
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
                    a.win_h,
                    &fb_row,
                    None,
                    &a.snap.display,
                    0.0,
                    (a.font_size * 0.66).clamp(15.0, 24.0),
                    a.text_color,
                    0.78,
                    1.0,
                    0.0,
                    None,
                );
            }
        }
    }

    // 3. Brief lock/unlock toast & button tooltip
    if let Some((msg, ta)) = a.toast_info.as_ref() {
        chrome::with_theme_mode(a.snap.display.theme_mode.to_ui(), || {
            chrome::paint_toast_pill_at(
                window,
                a.win_w * 0.5,
                8.0,
                (a.win_w - 24.0).max(120.0),
                msg,
                a.snap.display.accent_hex,
                *ta,
            );
        });
    }
    if let Some((tip, anchor, ta)) = a.btn_tooltip {
        chrome::with_theme_mode(a.snap.display.theme_mode.to_ui(), || {
            chrome::paint_tooltip_pill(
                window,
                anchor,
                Box4::new(0.0, 0.0, a.win_w, a.win_h),
                tip,
                ta,
            );
        });
    }
}
