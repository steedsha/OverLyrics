//! Main window backdrop, cover artwork, lyrics column, and track caption stages.

use super::super::*;

pub(super) fn paint_backdrop(window: &mut Window, plan: &Plan, win_radius: f32) {
    let m = &plan.metrics;
    let bg_alpha = if plan.bg.is_some() {
        crate::player::transition::quintic(plan.immersion_alpha.clamp(0.0, 1.0))
    } else {
        0.0
    };
    let glass_alpha = (1.0 - bg_alpha).clamp(0.0, 1.0);
    if glass_alpha > 0.002 {
        if plan.wallpaper_mode {
            chrome::fill_round(
                window,
                0.0,
                0.0,
                m.win_w,
                m.win_h,
                win_radius,
                Hsla::from(rgb(0x14_15_1A)),
            );
        } else if let Some(dda) = plan.dda_backdrop {
            window.paint_custom_surface_rounded(
                gpui::Bounds {
                    origin: point(px(0.0), px(0.0)),
                    size: gpui::size(px(m.win_w), px(m.win_h)),
                },
                px(win_radius),
                dda,
            );
            if let Some((wg, bw, bh)) = plan.dda_window_glass {
                crate::player::ui_v2::paint_window_glass(window, bw, bh, wg);
            }
        } else {
            let bg_color = Hsla::from(rgb(0x18_19_1E)).opacity(0.36 * glass_alpha);
            chrome::fill_round(window, 0.0, 0.0, m.win_w, m.win_h, win_radius, bg_color);
            if m.win_w > 8.0 && m.win_h > 8.0 {
                window.paint_quad(gpui::quad(
                    gpui::bounds(
                        point(px(1.0), px(1.0)),
                        gpui::size(px((m.win_w - 2.0).max(0.0)), px((m.win_h - 2.0).max(0.0))),
                    ),
                    Corners::all(px((win_radius - 1.0).max(0.0))),
                    gpui::linear_gradient(
                        180.0,
                        gpui::linear_color_stop(
                            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.085 * glass_alpha),
                            0.0,
                        ),
                        gpui::linear_color_stop(Hsla::from(rgb(0xFF_FF_FF)).opacity(0.0), 0.46),
                    ),
                    gpui::Edges::default(),
                    Hsla::default(),
                    gpui::BorderStyle::Solid,
                ));
            }
        }
    }
    if let Some(bg) = plan.bg {
        let bounds = gpui::Bounds {
            origin: point(px(0.0), px(0.0)),
            size: gpui::size(px(m.win_w), px(m.win_h)),
        };
        if bg_alpha >= 0.999 {
            window.paint_custom_surface_rounded(bounds, px(win_radius), bg);
        } else if bg_alpha > 0.002 {
            window.paint_custom_surface_rounded_opacity(bounds, px(win_radius), bg, bg_alpha);
        }
    }
}

pub(super) fn paint_cover_stage(
    window: &mut Window,
    cx: &mut App,
    plan: &Plan,
    win_radius: f32,
    fg_alpha: f32,
    cover_alpha: f32,
    cover_vis: f32,
    fusion_mix: f32,
    feedback: impl Fn(Hot) -> Feedback,
) {
    let m = &plan.metrics;
    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let lerp_box = |a: Box4, b: Box4, t: f32| {
        Box4::new(
            lerp(a.x, b.x, t),
            lerp(a.y, b.y, t),
            lerp(a.w, b.w, t),
            lerp(a.h, b.h, t),
        )
    };
    let compact_r = oly_ui::details::compact_cover_radius(plan.display.cover_radius);
    // Compute shared-element cover morph for compact mode transitions (`Mini <-> Lyrics`,
    // `Mini <-> Album`, `Album <-> Lyrics`) so the cover stays continuous across the whole morph.
    let compact_morph_geom = plan.compact_morph.and_then(|cm| {
        let mini_r = Box4::new(16.0, 16.0, 56.0, 56.0);
        let album_r = Box4::new(0.0, 0.0, m.win_w, m.win_h);
        if let Some(at) = cm.mini_album_t() {
            let box_r = lerp_box(mini_r, album_r, at);
            let rad = lerp(compact_r, win_radius, at);
            return Some((box_r, rad, fg_alpha, 1.0 - at, 1.0 - at));
        }
        let s = (m.win_w / 380.0).clamp(0.84, 1.47);
        let lyr_c = Box4::new(16.0 * s, 16.0 * s, (56.0 * s).round(), (56.0 * s).round());
        let lf = plan.lyrics_fusion_morph.clamp(0.0, 1.0);
        let fusion_poster_r = Box4::new(0.0, 0.0, m.win_w, (m.win_h * 0.585).max(56.0));
        if let Some(lt) = cm.mini_lyrics_t() {
            let pm = cm.start_portrait_morph.clamp(0.0, 1.0);
            if pm < 0.999 {
                let m_rec = model::compact_lyrics_record_metrics(m.win_w, m.win_h, &plan.display);
                let end_r = if lf > 0.5 { m_rec.cover } else { lerp_box(m_rec.cover, lyr_c, pm) };
                let rec_rad = (plan.display.cover_radius * s).min(end_r.w * 0.5);
                let end_rad = if lf > 0.5 { rec_rad } else { lerp(rec_rad, compact_r, pm) };
                let pm_vis = oly_ui::color::smoothstep01(((pm - 0.20) / 0.75).clamp(0.0, 1.0)) * lf;
                let fade = 1.0 - oly_ui::color::smoothstep01(((lt - 0.10) / 0.56).clamp(0.0, 1.0)) * pm_vis;
                return Some((
                    lerp_box(mini_r, end_r, lt),
                    lerp(compact_r, end_rad, lt),
                    (fg_alpha * fade).clamp(0.0, 1.0),
                    fade,
                    fade,
                ));
            }
            if lf > 0.001 {
                let end_r = lerp_box(lyr_c, fusion_poster_r, lf);
                let end_rad = lerp(compact_r, win_radius, lf);
                let fade = 1.0 - oly_ui::color::smoothstep01(((lt - 0.10) / 0.56).clamp(0.0, 1.0)) * lf;
                return Some((
                    lerp_box(mini_r, end_r, lt),
                    lerp(compact_r, end_rad, lt),
                    (fg_alpha * fade).clamp(0.0, 1.0),
                    fade,
                    fade,
                ));
            }
            return Some((lerp_box(mini_r, lyr_c, lt), compact_r, fg_alpha, 1.0, 1.0));
        }
        if let Some(lt) = cm.album_lyrics_t() {
            let end_r = lerp_box(lyr_c, fusion_poster_r, lf);
            let end_rad = lerp(compact_r, win_radius, lf);
            let fade = 1.0 - oly_ui::color::smoothstep01(((lt - 0.10) / 0.56).clamp(0.0, 1.0)) * lf;
            return Some((
                lerp_box(album_r, end_r, lt),
                lerp(win_radius, end_rad, lt),
                (fg_alpha * fade).clamp(0.0, 1.0),
                lt * fade,
                lt * fade,
            ));
        }
        None
    });
    // Stagger Classic card exit ahead of Fusion poster entrance (0..0.52 vs 0.14..1.0)
    // so toggling Fusion dissolves cleanly instead of ghosting two differently sized covers.
    let (cover, radius, cover_alpha, shadow_mult, border_mult) =
        if let Some((cm_box, cm_rad, cm_alpha, sh_m, bd_m)) = compact_morph_geom {
            if cm_alpha <= 0.01 {
                return;
            }
            (cm_box, cm_rad, cm_alpha, sh_m, bd_m)
        } else {
            let classic_exit_t = oly_ui::color::smoothstep01((fusion_mix / 0.52).clamp(0.0, 1.0));
            let classic_cover_alpha = (cover_alpha * (1.0 - classic_exit_t)).clamp(0.0, 1.0);
            if m.art_height <= 0.0 || classic_cover_alpha <= 0.01 {
                return;
            }
            let morph_scale = 1.0 + classic_exit_t * 0.08;
            let swipe_x = plan.cover_swipe_x;
            let swipe_scale = 1.0 - (swipe_x.abs() / 640.0).min(0.06);
            let eff_scale = if matches!(plan.mode, Mode::Window | Mode::Lyrics) {
                plan.cover_scale * morph_scale * swipe_scale
            } else {
                1.0
            };
            let cover = if matches!(plan.mode, Mode::Window | Mode::Lyrics)
                && ((eff_scale - 1.0).abs() > 0.0005 || swipe_x.abs() > 0.25)
            {
                let s = eff_scale.clamp(0.5, 1.18);
                let (cx_c, cy_c) = m.cover.centre();
                let cw = m.cover.w * s;
                let ch = m.cover.h * s;
                Box4::new(cx_c - cw * 0.5 + swipe_x, cy_c - ch * 0.5, cw, ch)
            } else {
                m.cover
            };
            let scale_r = if m.cover.w > 1.0 { cover.w / m.cover.w } else { 1.0 };
            let radius = if plan.mode == Mode::Album {
                win_radius
            } else if plan.mode == Mode::Mini {
                compact_r
            } else if plan.mode == Mode::Lyrics {
                let rec_r = (plan.display.cover_radius * scale_r * m.ui_scale).min(cover.w * 0.5);
                rec_r + (compact_r - rec_r) * plan.portrait_morph
            } else {
                (plan.display.cover_radius * scale_r * m.ui_scale).min(cover.w * 0.5)
            };
            let is_album = plan.mode == Mode::Album;
            (
                cover,
                radius,
                classic_cover_alpha,
                if is_album { 0.0 } else { 1.0 },
                if is_album { 0.0 } else { 1.0 },
            )
        };
    let use_large_sleeve_shadow = plan.mode == Mode::Window
        || (plan.mode == Mode::Lyrics && plan.portrait_morph < 0.5 && compact_morph_geom.is_none());
    let sh_alpha = (cover_alpha * shadow_mult).clamp(0.0, 1.0);
    let shadows: &[BoxShadow] = if sh_alpha <= 0.01 || !plan.display.cover_shadow {
        &[]
    } else if !use_large_sleeve_shadow {
        &[
            BoxShadow::new(
                px(0.0),
                px(cover.w * 0.032),
                Hsla::from(rgb(0x000000)).opacity(0.32 * sh_alpha),
            )
            .blur_radius(px(cover.w * 0.072)),
            BoxShadow::new(
                px(0.0),
                px(cover.w * 0.014),
                Hsla::from(rgb(0x000000)).opacity(0.24 * sh_alpha),
            )
            .blur_radius(px(cover.w * 0.028)),
            BoxShadow::new(
                px(0.0),
                px(cover.w * 0.005),
                Hsla::from(rgb(0x000000)).opacity(0.20 * sh_alpha),
            )
            .blur_radius(px(cover.w * 0.009)),
        ]
    } else {
        // Three-tier physical sleeve elevation: wide ambient aura, directional
        // key shadow, and crisp contact shadow for tangible 3D depth.
        &[
            BoxShadow::new(
                px(0.0),
                px(cover.w * 0.055),
                Hsla::from(rgb(0x000000)).opacity(0.48 * sh_alpha),
            )
            .blur_radius(px(cover.w * 0.110)),
            BoxShadow::new(
                px(0.0),
                px(cover.w * 0.026),
                Hsla::from(rgb(0x000000)).opacity(0.38 * sh_alpha),
            )
            .blur_radius(px(cover.w * 0.042)),
            BoxShadow::new(
                px(0.0),
                px(cover.w * 0.008),
                Hsla::from(rgb(0x000000)).opacity(0.32 * sh_alpha),
            )
            .blur_radius(px(cover.w * 0.012)),
        ]
    };
    window.paint_drop_shadows(
        gpui::Bounds {
            origin: point(px(cover.x), px(cover.y)),
            size: gpui::size(px(cover.w), px(cover.h)),
        },
        Corners::all(px(radius)),
        shadows,
    );
    let presence_eased = crate::player::transition::quintic(plan.cover_presence.clamp(0.0, 1.0));
    let has_art_surface = plan.cover.is_some() || plan.motion.is_some();
    let art_alpha = if has_art_surface {
        (cover_alpha * presence_eased).clamp(0.0, 1.0)
    } else {
        0.0
    };
    let blank_alpha = if has_art_surface {
        (cover_alpha * (1.0 - presence_eased)).clamp(0.0, 1.0)
    } else {
        cover_alpha
    };
    if blank_alpha > 0.008 {
        if plan.mode == Mode::Album && compact_morph_geom.is_none() {
            chrome::cover_blank_ex(
                window,
                cx,
                cover,
                radius,
                blank_alpha,
                false,
                0.22,
                -cover.h * 0.12,
            );
        } else {
            chrome::cover_blank(window, cx, cover, radius, blank_alpha, true);
        }
    }
    let art_box = if has_art_surface
        && presence_eased < 0.998
        && plan.mode != Mode::Album
        && compact_morph_geom.is_none()
    {
        let ps = 0.95 + 0.05 * presence_eased;
        let (cx_c, cy_c) = cover.centre();
        let cw = cover.w * ps;
        let ch = cover.h * ps;
        Box4::new(cx_c - cw * 0.5, cy_c - ch * 0.5, cw, ch)
    } else {
        cover
    };
    let art_radius = if cover.w > 1.0 {
        (radius * (art_box.w / cover.w)).min(art_box.w * 0.5)
    } else {
        radius
    };
    let still_needed = art_alpha > 0.005
        && plan.cover.is_some()
        && (plan.motion.is_none() || plan.motion_alpha < 0.999);
    if still_needed {
        if let Some(still) = plan.cover {
            let b = gpui::Bounds {
                origin: point(px(art_box.x), px(art_box.y)),
                size: gpui::size(px(art_box.w), px(art_box.h)),
            };
            if let Some(prev) = plan.prev_cover.filter(|_| plan.cover_fade < 0.999) {
                if art_alpha < 0.999 {
                    window.paint_custom_surface_rounded_opacity(b, px(art_radius), prev, art_alpha);
                } else {
                    window.paint_custom_surface_rounded(b, px(art_radius), prev);
                }
                let fade = oly_ui::color::smoothstep01(plan.cover_fade);
                let top_alpha = (fade * art_alpha).clamp(0.0, 1.0);
                if top_alpha > 0.002 {
                    window.paint_custom_surface_rounded_opacity(b, px(art_radius), still, top_alpha);
                }
            } else if art_alpha < 0.999 {
                window.paint_custom_surface_rounded_opacity(b, px(art_radius), still, art_alpha);
            } else {
                window.paint_custom_surface_rounded(b, px(art_radius), still);
            }
        }
    }
    if art_alpha > 0.005 {
        if let Some(motion) = plan.motion.filter(|_| plan.motion_alpha > 0.001) {
            window.paint_custom_surface_rounded_opacity(
                gpui::Bounds {
                    origin: point(px(art_box.x), px(art_box.y)),
                    size: gpui::size(px(art_box.w), px(art_box.h)),
                },
                px(art_radius),
                motion,
                (plan.motion_alpha * art_alpha).clamp(0.0, 1.0),
            );
        }
    }
    if fg_alpha < 0.995 && cover_vis > 0.99 {
        chrome::fill_round(
            window,
            cover.x,
            cover.y,
            cover.w,
            cover.h,
            radius,
            Hsla::from(rgb(0x18_18_1B)).opacity(((1.0 - fg_alpha) * 0.9).clamp(0.0, 1.0)),
        );
    }
    if plan.mode == Mode::Mini && compact_morph_geom.is_none() {
        let h = feedback(Hot::AlbumEnter).hover.clamp(0.0, 1.0);
        if h > 0.01 {
            chrome::fill_round(
                window,
                cover.x,
                cover.y,
                cover.w,
                cover.h,
                radius,
                Hsla::from(rgb(0x00_00_00)).opacity(0.42 * h * fg_alpha),
            );
            let (cx_c, cy_c) = cover.centre();
            icons::paint(
                window,
                cx,
                Icon::CoverExpand,
                Box4::new(cx_c - 10.0, cy_c - 10.0, 20.0, 20.0),
                chrome::text(0.92 * h * fg_alpha),
            );
        }
    }
    // Subtle outer contour for real sleeve artwork in windowed/compact modes;
    // Album mode is its own window frame and must never get an extra border.
    let bd_alpha = (art_alpha * border_mult).clamp(0.0, 1.0);
    if bd_alpha > 0.01 {
        chrome::stroke_round(
            window,
            art_box.x,
            art_box.y,
            art_box.w,
            art_box.h,
            art_radius,
            0.85,
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.18 * bd_alpha),
        );
    }
}

pub(super) fn paint_lyrics_column(window: &mut Window, plan: &Plan, fg_alpha: f32, cg_alpha: f32) {
    if plan.lyrics_alpha <= 0.005 {
        return;
    }
    let m = &plan.metrics;
    let lf = plan.lyrics_fusion_morph.clamp(0.0, 1.0);
    let lyrics_chrome_inset = if plan.mode == Mode::Lyrics && plan.chrome_visible {
        164.0 * m.ui_scale * (1.0 - lf)
    } else {
        0.0
    };
    let fusion_bot_inset = if plan.mode == Mode::Lyrics && plan.chrome_visible && lf > 0.001 {
        let t = crate::player::transition::quintic(plan.compact_chrome_alpha.clamp(0.0, 1.0));
        (m.lyrics.bottom() - (m.progress.y - 10.0 * m.ui_scale)).max(0.0) * t * lf
    } else {
        0.0
    };
    let reveal_lift = ((1.0 - plan.lyrics_alpha.clamp(0.0, 1.0)) * 8.0
        + if plan.compact_morph.is_some() && plan.mode == Mode::Lyrics {
            (1.0 - cg_alpha.clamp(0.0, 1.0)) * 12.0
        } else {
            0.0
        })
    .clamp(0.0, 16.0);
    let lyric_bottom = (m.lyrics.bottom() - lyrics_chrome_inset - fusion_bot_inset).max(m.lyrics.y + 1.0);
    let eff_feather = if fusion_bot_inset > 0.5 {
        m.feather_px.max(44.0 * m.ui_scale)
    } else {
        m.feather_px
    };
    let feather_top = m.lyrics.y + if eff_feather > 4.0 { 4.0 } else { 0.0 };
    let glow_pad = (m.font * 0.45).min(18.0);
    let mask_left = (m.lyric_viewport.x - glow_pad).max(0.0);
    let mask_right = (m.lyric_viewport.right() + glow_pad).min(m.win_w);
    let mask_h = if plan.amll_lyrics.is_some() {
        m.lyric_viewport.h - lyrics_chrome_inset
    } else {
        m.lyric_viewport.h - lyrics_chrome_inset - fusion_bot_inset
    };
    let mask = ContentMask {
        bounds: gpui::Bounds {
            origin: point(px(mask_left), px(m.lyric_viewport.y)),
            size: gpui::size(
                px((mask_right - mask_left).max(1.0)),
                px(mask_h.max(1.0)),
            ),
        },
    };
    window.with_content_mask(Some(mask), |window| {
        if let Some(notice) = &plan.empty_notice {
            let ink = plan.stage_polarity.lyrics_ink_rgb;
            let notice_col = Hsla::from(gpui::Rgba {
                r: ink[0],
                g: ink[1],
                b: ink[2],
                a: (0.45 * plan.lyrics_alpha * fg_alpha).clamp(0.0, 1.0),
            });
            chrome::paint_text_box_centred(
                window,
                notice,
                m.lyrics,
                15.0,
                500.0,
                notice_col,
            );
        }
        if let Some((amll_surface, amll_rect)) = plan.amll_lyrics {
            let amll_alpha = (plan.lyrics_alpha * cg_alpha * fg_alpha).clamp(0.0, 1.0);
            if amll_alpha > 0.005 {
                window.paint_custom_surface_rounded_opacity(
                    gpui::Bounds {
                        origin: point(px(amll_rect.x), px(amll_rect.y + reveal_lift)),
                        size: gpui::size(px(amll_rect.w), px(amll_rect.h)),
                    },
                    px(0.0),
                    amll_surface,
                    amll_alpha,
                );
            }
            return;
        }
        let stage_lyrics_light = if plan.mode == Mode::Window {
            plan.stage_polarity.lyrics_light_t
        } else {
            0.0
        };
        chrome::with_theme_blend(stage_lyrics_light, false, || {
            if let Some((r, alpha)) = plan.lyric_hover {
                chrome::fill_round(window, r.x, r.y + reveal_lift, r.w, r.h, m.font * plan.display.line_radius, chrome::text(alpha));
            }
            for row in &plan.rows {
                let row_top = row.top + reveal_lift;
                paint::paint_row(
                    window,
                    &row.lines,
                    row.bounds.x,
                    row_top,
                    row.lines.line_height,
                    row.lines.font_size,
                    &row.lines.words,
                    &row.light,
                    plan.lyric_position_ms,
                    row.scale,
                    row.wrapper,
                    feather_top,
                    lyric_bottom,
                    eff_feather,
                    row.bounds.w,
                    row.align,
                    row.blur,
                );
                if plan.translation {
                    let top = row_top
                        + row.lines.lines.len() as f32 * row.lines.line_height
                        + row.lines.trans_gap;
                    for (i, trans) in row.lines.trans_lines.iter().enumerate() {
                        let x = row.bounds.x + row.align.offset(row.bounds.w, f32::from(trans.width));
                        paint::paint_translation(
                            window,
                            trans,
                            x,
                            top + i as f32 * row.lines.trans_line_height,
                            row.lines.trans_font,
                            row.translation_alpha,
                            [feather_top, lyric_bottom, eff_feather],
                            row.scale,
                            row.align.pivot_x(row.bounds.x, row.bounds.w),
                            row_top + row.lines.height * 0.5,
                            row.wrapper,
                            row.blur,
                        );
                    }
                }
                let top = row_top
                    + row.lines.lines.len() as f32 * row.lines.line_height
                    + if row.lines.trans_lines.is_empty() {
                        0.0
                    } else {
                        row.lines.trans_gap + row.lines.trans_height()
                    };
                for (i, roman) in row.lines.roman_lines.iter().enumerate() {
                    let x = row.bounds.x + row.align.offset(row.bounds.w, f32::from(roman.width));
                    paint::paint_translation(
                        window,
                        roman,
                        x,
                        top + i as f32 * row.lines.roman_line_height,
                        row.lines.roman_font,
                        row.roman_alpha,
                        [feather_top, lyric_bottom, m.feather_px],
                        row.scale,
                        row.align.pivot_x(row.bounds.x, row.bounds.w),
                        row_top + row.lines.height * 0.5,
                        row.wrapper,
                        row.blur,
                    );
                }
            }
            if let Some(inter) = &plan.interlude {
                let d = inter.dot_diameter * inter.scale;
                let g = inter.dot_gap * inter.scale;
                let strip_w = inter.dot_diameter * 3.0 + inter.dot_gap * 2.0;
                let cx_i = inter.x + strip_w * 0.5;
                let cy_i = inter.y + reveal_lift + inter.dot_diameter * 0.5;
                let feather = paint::feather(cy_i, feather_top, lyric_bottom, eff_feather);
                paint::paint_interlude_strip(
                    window,
                    cx_i,
                    cy_i,
                    d,
                    g,
                    inter.dot_opacities,
                    inter.opacity * feather,
                    false,
                    None,
                    None,
                );
            }
            if let Some(bottom) = &plan.bottom {
                let bottom_top = bottom.top + reveal_lift;
                for (i, line) in bottom.lines.lines.iter().enumerate() {
                    let x = bottom.x_base + bottom.align.offset(bottom.wrap_width, f32::from(line.width));
                    paint::paint_translation(
                        window,
                        line,
                        x,
                        bottom_top + i as f32 * bottom.lines.line_height,
                        bottom.lines.font_size,
                        bottom.alpha,
                        [feather_top, lyric_bottom, m.feather_px],
                        1.0,
                        bottom.align.pivot_x(bottom.x_base, bottom.wrap_width),
                        bottom_top + bottom.lines.height * 0.5,
                        paint::WrapperTransform::default(),
                        bottom.blur,
                    );
                }
            }
        });
    });
}

#[allow(clippy::too_many_arguments)]
fn paint_meta_line_scaled(
    window: &mut Window,
    text: &str,
    x: f32,
    y: f32,
    max_w: f32,
    base_size: f32,
    scale_ratio: f32,
    weight: f32,
    color: Hsla,
    marquee: (f32, f32),
) {
    if (scale_ratio - 1.0).abs() <= 0.002 {
        paint_meta_line(window, text, x, y, max_w, base_size, weight, color, marquee);
        return;
    }
    let visual_size = base_size * scale_ratio;
    let (off, period) = marquee;
    if off > 0.0 && period > max_w {
        let clip = gpui::Bounds {
            origin: point(px(x), px(y - visual_size * 0.25)),
            size: gpui::size(px(max_w), px(visual_size * 1.65)),
        };
        window.with_content_mask(Some(gpui::ContentMask { bounds: clip }), |window| {
            chrome::paint_text_scaled(window, text, x - off, y, base_size, scale_ratio, weight, color);
            if x - off + period < x + max_w {
                chrome::paint_text_scaled(
                    window,
                    text,
                    x - off + period,
                    y,
                    base_size,
                    scale_ratio,
                    weight,
                    color,
                );
            }
        });
    } else {
        chrome::paint_text_fitted_scaled(
            window,
            text,
            x,
            y,
            max_w,
            base_size,
            scale_ratio,
            weight,
            color,
        );
    }
}

#[allow(clippy::too_many_arguments)]
fn paint_meta_line(
    window: &mut Window,
    text: &str,
    x: f32,
    y: f32,
    max_w: f32,
    size: f32,
    weight: f32,
    color: Hsla,
    marquee: (f32, f32),
) {
    let (off, period) = marquee;
    if off > 0.0 && period > max_w {
        let clip = gpui::Bounds {
            origin: point(px(x), px(y - size * 0.25)),
            size: gpui::size(px(max_w), px(size * 1.65)),
        };
        window.with_content_mask(Some(gpui::ContentMask { bounds: clip }), |window| {
            chrome::paint_text(window, text, x - off, y, size, weight, color);
            if x - off + period < x + max_w {
                chrome::paint_text(window, text, x - off + period, y, size, weight, color);
            }
        });
    } else {
        chrome::paint_text_fitted(window, text, x, y, max_w, size, weight, color);
    }
}

pub(super) fn paint_cover_meta(
    window: &mut Window,
    plan: &Plan,
    win_radius: f32,
    fg_alpha: f32,
    cg_alpha: f32,
    cover_alpha: f32,
    cover_vis: f32,
    fusion_mix: f32,
    feedback: impl Fn(Hot) -> Feedback,
) {
    let m = &plan.metrics;
    let lf = plan.lyrics_fusion_morph.clamp(0.0, 1.0);
    let compact_mini_lyrics = plan.compact_morph.and_then(CompactMorph::mini_lyrics_t);
    let top_scrim_mix = if let Some(lt) = compact_mini_lyrics {
        let pm = plan.compact_morph.map(|c| c.start_portrait_morph).unwrap_or(1.0);
        let pm_vis = oly_ui::color::smoothstep01(((pm - 0.20) / 0.75).clamp(0.0, 1.0));
        lt * lf * pm_vis
    } else if plan.mode == Mode::Lyrics {
        fusion_mix * lf
    } else {
        0.0
    };
    let album_scrim_alpha = (plan.compact_chrome_alpha.max(plan.album_meta_alpha) * cg_alpha).clamp(0.0, 1.0);
    let lyrics_fusion_scrim_alpha = if plan.mode == Mode::Lyrics && lf > 0.001 && plan.chrome_visible {
        (plan.compact_chrome_alpha * cg_alpha * fusion_mix * lf).clamp(0.0, 1.0)
    } else {
        0.0
    };
    if (plan.mode == Mode::Album && album_scrim_alpha > 0.005)
        || lyrics_fusion_scrim_alpha > 0.005
    {
        let scrim_a = if plan.mode == Mode::Album {
            album_scrim_alpha
        } else {
            lyrics_fusion_scrim_alpha
        };
        let scrim_h = if plan.mode == Mode::Album {
            196.0_f32.min(m.win_h)
        } else {
            (176.0 * m.ui_scale).min(m.win_h * 0.44)
        };
        let scrim_top = m.win_h - scrim_h;
        let bottom_r = win_radius.min(scrim_h * 0.5);
        let scrim_peak = if plan.mode == Mode::Album {
            (0.78 * scrim_a).clamp(0.0, 0.85)
        } else {
            (0.56 * scrim_a).clamp(0.0, 0.64)
        };
        window.paint_quad(gpui::quad(
            gpui::bounds(
                gpui::point(px(0.0), px(scrim_top)),
                gpui::size(px(m.win_w), px(scrim_h)),
            ),
            gpui::Corners {
                top_left: px(0.0),
                top_right: px(0.0),
                bottom_left: px(bottom_r),
                bottom_right: px(bottom_r),
            },
            gpui::linear_gradient(
                180.0,
                gpui::linear_color_stop(Hsla::from(rgb(0x00_00_00)).opacity(0.0), 0.0),
                gpui::linear_color_stop(
                    Hsla::from(rgb(0x00_00_00)).opacity(scrim_peak),
                    1.0,
                ),
            ),
            gpui::Edges::default(),
            Hsla::default(),
            gpui::BorderStyle::Solid,
        ));
    }
    if fg_alpha > 0.005 && top_scrim_mix > 0.01 {
        // Soft top gradient scrim auto-hides alongside top-left title/artist so the cover stays unobstructed at rest.
        let header_a = crate::player::transition::quintic(
            plan.portrait_fusion_header_alpha.clamp(0.0, 1.0),
        );
        let top_a = ((0.42 + 0.14 * plan.window_controls_alpha) * fg_alpha * top_scrim_mix * header_a)
            .clamp(0.0, 0.62);
        if top_a > 0.005 {
            let scrim_h = (84.0 * m.ui_scale).min(m.win_h * 0.26);
            let top_r = win_radius.min(scrim_h * 0.5);
            window.paint_quad(gpui::quad(
                gpui::bounds(
                    gpui::point(px(0.0), px(0.0)),
                    gpui::size(px(m.win_w), px(scrim_h)),
                ),
                gpui::Corners {
                    top_left: px(top_r),
                    top_right: px(top_r),
                    bottom_left: px(0.0),
                    bottom_right: px(0.0),
                },
                gpui::linear_gradient(
                    180.0,
                    gpui::linear_color_stop(Hsla::from(rgb(0x00_00_00)).opacity(top_a), 0.0),
                    gpui::linear_color_stop(Hsla::from(rgb(0x00_00_00)).opacity(0.0), 1.0),
                ),
                gpui::Edges::default(),
                Hsla::default(),
                gpui::BorderStyle::Solid,
            ));
        }
    }
    if plan.mode == Mode::Window && fusion_mix > 0.01 && cover_alpha > 0.01 {
        // Legacy Fusion (`extended_mix = 0`) keeps its protective bottom vignette;
        // seamless Extended v2 (`extended_mix -> 1`) stays clean on uniform studio
        // covers and raises only a gentle polarity-matched scrim on busy bottoms or hover.
        let win_ctrl_a = crate::player::transition::quintic(plan.window_chrome_alpha.clamp(0.0, 1.0));
        let ext_m = plan.extended_mix.clamp(0.0, 1.0);
        let pol = plan.stage_polarity;
        let legacy_peak = ((0.34 + 0.16 * win_ctrl_a) * fusion_mix * cover_alpha).clamp(0.0, 0.56);
        let smart_need = pol.bottom_scrim_need.max(win_ctrl_a * 0.42);
        let smart_peak = (smart_need * 0.26 * fusion_mix * cover_alpha).clamp(0.0, 0.28);
        let scrim_peak = legacy_peak + (smart_peak - legacy_peak) * ext_m;
        if scrim_peak > 0.004 {
            let scrim_h = (m.win_h - m.cover_meta_top + 88.0 * m.ui_scale).clamp(180.0, m.win_h * 0.48);
            let bottom_r = win_radius.min(scrim_h * 0.5);
            let scrim_rgb = if ext_m > 0.5 && pol.bottom_light_t > 0.5 {
                0xFF_FF_FF
            } else {
                0x00_00_00
            };
            window.paint_quad(gpui::quad(
                gpui::bounds(
                    gpui::point(px(0.0), px(m.win_h - scrim_h)),
                    gpui::size(px(m.win_w), px(scrim_h)),
                ),
                gpui::Corners {
                    top_left: px(0.0),
                    top_right: px(0.0),
                    bottom_left: px(bottom_r),
                    bottom_right: px(bottom_r),
                },
                gpui::linear_gradient(
                    180.0,
                    gpui::linear_color_stop(Hsla::from(rgb(scrim_rgb)).opacity(0.0), 0.0),
                    gpui::linear_color_stop(Hsla::from(rgb(scrim_rgb)).opacity(scrim_peak), 1.0),
                ),
                gpui::Edges::default(),
                Hsla::default(),
                gpui::BorderStyle::Solid,
            ));
        }
    }
    // Cross-dissolve weights when track title/artist change (or entering/exiting idle).
    let mf = plan.meta_fade.clamp(0.0, 1.0);
    let (prev_meta_w, prev_meta_dy, cur_meta_w, cur_meta_dy) = if mf < 0.995 {
        let out_t = (1.0 - (mf / 0.45).clamp(0.0, 1.0)).clamp(0.0, 1.0);
        let in_t = crate::player::transition::quintic(((mf - 0.35) / 0.65).clamp(0.0, 1.0));
        (out_t, (1.0 - out_t) * 3.0, in_t, (1.0 - in_t) * -3.0)
    } else {
        (0.0, 0.0, 1.0, 0.0)
    };
    let album_meta_a = (plan.album_meta_alpha * cg_alpha).clamp(0.0, 1.0);
    if plan.mode == Mode::Album && m.column > 0.0 && album_meta_a > 0.005 {
        let max_w = (m.win_w - 32.0).max(1.0);
        let album_lift = if plan.compact_morph.is_some() { (1.0 - cg_alpha) * 8.0 } else { 0.0 };
        for (title, artist, w_a, dy_m, use_marquee) in [
            (&plan.prev_track_title, &plan.prev_track_artist, prev_meta_w, prev_meta_dy, false),
            (&plan.track_title, &plan.track_artist, cur_meta_w, cur_meta_dy, true),
        ] {
            let a = (album_meta_a * w_a).clamp(0.0, 1.0);
            if a <= 0.005 {
                continue;
            }
            let tm = if use_marquee { plan.title_marquee } else { (0.0, 0.0) };
            let am = if use_marquee { plan.artist_marquee } else { (0.0, 0.0) };
            let title_w = chrome::measure(window, title, 18.0, 650.0).0.min(max_w);
            let title_x = if tm.0 > 0.0 { 16.0 } else { (m.win_w - title_w) * 0.5 };
            paint_meta_line(window, title, title_x, m.cover_meta_top + album_lift + dy_m, max_w, 18.0, 650., chrome::text(0.96 * a), tm);
            let artist_w = chrome::measure(window, artist, 13.0, 500.0).0.min(max_w);
            let artist_x = if am.0 > 0.0 { 16.0 } else { (m.win_w - artist_w) * 0.5 };
            paint_meta_line(window, artist, artist_x, m.cover_meta_top + 24.0 + album_lift + dy_m, max_w, 13.0, 500., chrome::text(0.66 * a), am);
        }
        return;
    }
    if plan.mode == Mode::Album
        || m.column <= 0.0
        || cover_alpha <= 0.01
        || (plan.mode == Mode::Window && !plan.display.show_cover && cover_vis <= 0.01)
    {
        return;
    }
    if plan.mode == Mode::Window {
        let ws = m.ui_scale;
        let x = m.cover.x;
        let width = m.column;
        let title_size = 26.0 * ws;
        let artist_size = 20.0 * ws;
        let title_y = m.cover_meta_top - 4.0 * ws;
        let artist_y = m.cover_meta_top + 29.0 * ws;
        let meta_a = cover_alpha;
        // Smooth continuous pose interpolation between left-aligned controls pose (0.0)
        // and centered silent/wallpaper pose (1.0):
        // - Classic (`fusion_mix = 0`): glides horizontally to cover center axis, keeping default Y gap.
        // - Fusion (`fusion_mix = 1`): glides to fusion center axis and settles lower into the vacated playbar band.
        let center_meta_t = if plan.wallpaper_mode {
            1.0
        } else if plan.display.auto_hide_window_controls {
            crate::player::transition::quintic(plan.window_meta_glide.clamp(0.0, 1.0))
        } else {
            0.0
        };
        let max_w = width + ((m.cover.w * 1.10).max(width) - width) * fusion_mix * center_meta_t;
        let center_x = m.cover.x + m.cover.w * 0.5;
        let fusion_lower_dy = (m.progress.y - title_y + 6.0 * ws).max(0.0);
        let dy = fusion_lower_dy * fusion_mix * center_meta_t;
        for (title, artist, w_a, dy_m, use_marquee) in [
            (&plan.prev_track_title, &plan.prev_track_artist, prev_meta_w, prev_meta_dy, false),
            (&plan.track_title, &plan.track_artist, cur_meta_w, cur_meta_dy, true),
        ] {
            let a = (meta_a * w_a).clamp(0.0, 1.0);
            if a <= 0.005 {
                continue;
            }
            let tm = if use_marquee { plan.title_marquee } else { (0.0, 0.0) };
            let am = if use_marquee { plan.artist_marquee } else { (0.0, 0.0) };
            let title_w = chrome::measure(window, title, title_size, 650.0).0.min(max_w);
            let artist_w = chrome::measure(window, artist, artist_size, 420.0).0.min(max_w);
            let tx = x + ((center_x - title_w * 0.5) - x) * center_meta_t;
            let ax = x + ((center_x - artist_w * 0.5) - x) * center_meta_t;
            let blt = plan.stage_polarity.bottom_light_t.clamp(0.0, 1.0);
            let ink_v = 1.0 + (0.095 - 1.0) * blt;
            let title_col = Hsla::from(gpui::Rgba {
                r: ink_v,
                g: ink_v,
                b: (ink_v + 0.012 * blt).min(1.0),
                a: (0.96 * a).clamp(0.0, 1.0),
            });
            let artist_col = Hsla::from(gpui::Rgba {
                r: ink_v,
                g: ink_v,
                b: (ink_v + 0.012 * blt).min(1.0),
                a: ((0.66 + 0.08 * blt) * a).clamp(0.0, 1.0),
            });
            let sh_a = 0.42 * fusion_mix * (1.0 - blt) * a;
            if sh_a > 0.005 {
                let sh = Hsla::from(rgb(0x00_00_00)).opacity(sh_a);
                paint_meta_line(window, title, tx, title_y + dy + dy_m + 1.2 * ws, max_w, title_size, 650., sh, tm);
                paint_meta_line(window, artist, ax, artist_y + dy + dy_m + 1.0 * ws, max_w, artist_size, 420., sh, am);
            }
            paint_meta_line(window, title, tx, title_y + dy + dy_m, max_w, title_size, 650., title_col, tm);
            paint_meta_line(window, artist, ax, artist_y + dy + dy_m, max_w, artist_size, 420., artist_col, am);
        }
    } else {
        let cs = if plan.mode == Mode::Lyrics { m.ui_scale } else { 1.0 };
        let pm = if plan.mode == Mode::Lyrics {
            plan.portrait_morph.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let pose = compute_compact_meta_pose(
            plan.mode,
            m.win_w,
            m.win_h,
            &plan.display,
            lf,
            pm,
            plan.window_controls_alpha,
            plan.track_artist.trim().is_empty(),
            plan.compact_morph,
        );
        // During Mini <-> Album or Album <-> Lyrics, fade Mini/Lyrics header meta with `cg_alpha`
        // so it clears cleanly while the shared cover expands/shrinks.
        let non_shared_meta_fade = if plan
            .compact_morph
            .is_some_and(|cm| cm.mini_album_t().is_some() || cm.album_lyrics_t().is_some())
        {
            cg_alpha
        } else {
            1.0
        };
        let fusion_meta_a = if plan.mode == Mode::Lyrics && lf > 0.001 && plan.compact_morph.is_none() {
            let header_a = crate::player::transition::quintic(
                plan.portrait_fusion_header_alpha.clamp(0.0, 1.0),
            );
            let target_h = ((1.0 - pm) + pm * header_a).clamp(0.0, 1.0);
            1.0 + (target_h - 1.0) * lf
        } else {
            1.0
        };
        let draw_meta_a = (fg_alpha * fusion_meta_a * non_shared_meta_fade).clamp(0.0, 1.0);
        if draw_meta_a > 0.005 {
            for (title, artist, w_a, dy_m, use_marquee) in [
                (&plan.prev_track_title, &plan.prev_track_artist, prev_meta_w, prev_meta_dy, false),
                (&plan.track_title, &plan.track_artist, cur_meta_w, cur_meta_dy, true),
            ] {
                let a = (draw_meta_a * w_a).clamp(0.0, 1.0);
                if a <= 0.005 {
                    continue;
                }
                let tm = if use_marquee { plan.title_marquee } else { (0.0, 0.0) };
                let am = if use_marquee { plan.artist_marquee } else { (0.0, 0.0) };
                if pose.shadow_mix > 0.01 {
                    let sh = Hsla::from(rgb(0x00_00_00)).opacity(0.45 * pose.shadow_mix * a);
                    paint_meta_line_scaled(
                        window,
                        title,
                        pose.x,
                        pose.title_y + dy_m + 1.2 * cs,
                        pose.title_w,
                        pose.title_base_size,
                        pose.title_scale,
                        pose.title_weight,
                        sh,
                        tm,
                    );
                    paint_meta_line_scaled(
                        window,
                        artist,
                        pose.x,
                        pose.artist_y + dy_m + 1.0 * cs,
                        pose.artist_w,
                        pose.artist_base_size,
                        pose.artist_scale,
                        500.,
                        sh,
                        am,
                    );
                }
                paint_meta_line_scaled(
                    window,
                    title,
                    pose.x,
                    pose.title_y + dy_m,
                    pose.title_w,
                    pose.title_base_size,
                    pose.title_scale,
                    pose.title_weight,
                    chrome::text(0.96 * a),
                    tm,
                );
                paint_meta_line_scaled(
                    window,
                    artist,
                    pose.x,
                    pose.artist_y + dy_m,
                    pose.artist_w,
                    pose.artist_base_size,
                    pose.artist_scale,
                    500.,
                    chrome::text(pose.artist_opacity * a),
                    am,
                );
            }
        }

        // Subtle 1-line live current lyric peek strip at the bottom of Portrait Record state.
        if plan.mode == Mode::Lyrics && plan.compact_morph.is_none() {
            let peek_a = (1.0 - oly_ui::color::smoothstep01((plan.portrait_morph / 0.45).clamp(0.0, 1.0))) * fg_alpha;
            if peek_a > 0.01 {
                if let Some((ref line, peek_r)) = plan.portrait_peek_line {
                    let fb = feedback(Hot::PortraitLyricPeek);
                    let p_fs = 13.5 * cs;
                    let (tw, _) = chrome::measure(window, line, p_fs, 520.0);
                    let px_x = peek_r.x + ((peek_r.w - tw.min(peek_r.w)) * 0.5).max(0.0);
                    let col = chrome::text(((0.56 + 0.30 * fb.hover).min(0.92)) * peek_a);
                    chrome::paint_text_fitted_vcentred(
                        window,
                        line,
                        px_x,
                        peek_r.centre().1,
                        peek_r.w,
                        p_fs,
                        520.0,
                        col,
                    );
                }
            }
        }
    }
}
