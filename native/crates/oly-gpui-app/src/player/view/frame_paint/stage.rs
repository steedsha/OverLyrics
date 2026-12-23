//! Main window backdrop, cover artwork, lyrics column, and track caption stages.

use super::super::*;

pub(super) fn paint_backdrop(window: &mut Window, plan: &Plan, win_radius: f32, light_window: bool) {
    let m = &plan.metrics;
    if let Some(bg) = plan.bg {
        window.paint_custom_surface_rounded(
            gpui_kit::Bounds {
                origin: point(px(0.0), px(0.0)),
                size: gpui_kit::size(px(m.win_w), px(m.win_h)),
            },
            px(win_radius),
            bg,
        );
    } else if let Some(dda) = plan.dda_backdrop {
        window.paint_custom_surface_rounded(
            gpui_kit::Bounds {
                origin: point(px(0.0), px(0.0)),
                size: gpui_kit::size(px(m.win_w), px(m.win_h)),
            },
            px(win_radius),
            dda,
        );
        if let Some((wg, bw, bh)) = plan.dda_window_glass {
            crate::player::ui_v2::paint_window_glass(window, bw, bh, wg);
        }
    } else {
        let bg_color = if light_window {
            Hsla::from(rgb(0xF6_F8_FC)).opacity(0.62)
        } else {
            Hsla::from(rgb(0x16_18_1D)).opacity(if plan.immersion { 1.0 } else { 0.40 })
        };
        chrome::fill_round(window, 0.0, 0.0, m.win_w, m.win_h, win_radius, bg_color);
    }
}

pub(super) fn paint_cover_stage(
    window: &mut Window,
    cx: &mut App,
    plan: &Plan,
    win_radius: f32,
    light_window: bool,
    fg_alpha: f32,
    cover_alpha: f32,
    cover_vis: f32,
    fusion_mix: f32,
    feedback: impl Fn(Hot) -> Feedback,
) {
    let m = &plan.metrics;
    // Stagger Classic card exit ahead of Fusion poster entrance (0..0.52 vs 0.14..1.0)
    // so toggling Fusion dissolves cleanly instead of ghosting two differently sized covers.
    let classic_exit_t = oly_ui::color::smoothstep01((fusion_mix / 0.52).clamp(0.0, 1.0));
    let classic_cover_alpha = (cover_alpha * (1.0 - classic_exit_t)).clamp(0.0, 1.0);
    if m.art_height <= 0.0 || classic_cover_alpha <= 0.01 {
        return;
    }
    let cover_alpha = classic_cover_alpha;
    let morph_scale = 1.0 + classic_exit_t * 0.08;
    let eff_scale = if plan.mode == Mode::Window {
        plan.cover_scale * morph_scale
    } else {
        1.0
    };
    let cover = if plan.mode == Mode::Window && (eff_scale - 1.0).abs() > 0.0005 {
        let s = eff_scale.clamp(0.5, 1.18);
        let (cx_c, cy_c) = m.cover.centre();
        let cw = m.cover.w * s;
        let ch = m.cover.h * s;
        Box4::new(cx_c - cw * 0.5, cy_c - ch * 0.5, cw, ch)
    } else {
        m.cover
    };
    let scale_r = if m.cover.w > 1.0 { cover.w / m.cover.w } else { 1.0 };
    let radius = if plan.mode == Mode::Album {
        win_radius
    } else if matches!(plan.mode, Mode::Mini | Mode::Lyrics) {
        oly_ui::details::compact_cover_radius(plan.display.cover_radius)
    } else {
        (plan.display.cover_radius * scale_r * m.ui_scale).min(cover.w * 0.5)
    };
    let shadows: &[BoxShadow] = if plan.mode == Mode::Album || !plan.display.cover_shadow {
        &[]
    } else if matches!(plan.mode, Mode::Mini | Mode::Lyrics) {
        let s_k = if light_window { 0.55 } else { 1.0 };
        &[
            BoxShadow::new(
                px(0.0),
                px(cover.w * 0.032),
                Hsla::from(rgb(0x000000)).opacity(0.32 * s_k * cover_alpha),
            )
            .blur_radius(px(cover.w * 0.072)),
            BoxShadow::new(
                px(0.0),
                px(cover.w * 0.014),
                Hsla::from(rgb(0x000000)).opacity(0.24 * s_k * cover_alpha),
            )
            .blur_radius(px(cover.w * 0.028)),
            BoxShadow::new(
                px(0.0),
                px(cover.w * 0.005),
                Hsla::from(rgb(0x000000)).opacity(0.20 * s_k * cover_alpha),
            )
            .blur_radius(px(cover.w * 0.009)),
        ]
    } else {
        // Two-tier soft sleeve elevation: fewer overlapping 8-bit passes reduce banding
        // and grey haze while keeping a grounded contact edge.
        let s_k = if light_window { 0.50 } else { 1.0 };
        &[
            BoxShadow::new(
                px(0.0),
                px(cover.w * 0.036),
                Hsla::from(rgb(0x000000)).opacity(0.30 * s_k * cover_alpha),
            )
            .blur_radius(px(cover.w * 0.072)),
            BoxShadow::new(
                px(0.0),
                px(cover.w * 0.010),
                Hsla::from(rgb(0x000000)).opacity(0.24 * s_k * cover_alpha),
            )
            .blur_radius(px(cover.w * 0.018)),
        ]
    };
    window.paint_drop_shadows(
        gpui_kit::Bounds {
            origin: point(px(cover.x), px(cover.y)),
            size: gpui_kit::size(px(cover.w), px(cover.h)),
        },
        Corners::all(px(radius)),
        shadows,
    );
    let still_needed = plan.cover.is_some()
        && (plan.motion.is_none() || plan.motion_alpha < 0.999);
    if still_needed {
        if let Some(still) = plan.cover {
            let b = gpui_kit::Bounds {
                origin: point(px(cover.x), px(cover.y)),
                size: gpui_kit::size(px(cover.w), px(cover.h)),
            };
            if let Some(prev) = plan.prev_cover.filter(|_| plan.cover_fade < 0.999) {
                if cover_alpha < 0.999 {
                    window.paint_custom_surface_rounded_opacity(b, px(radius), prev, cover_alpha);
                } else {
                    window.paint_custom_surface_rounded(b, px(radius), prev);
                }
                let fade = oly_ui::color::smoothstep01(plan.cover_fade);
                let top_alpha = (fade * cover_alpha).clamp(0.0, 1.0);
                if top_alpha > 0.002 {
                    window.paint_custom_surface_rounded_opacity(b, px(radius), still, top_alpha);
                }
            } else if cover_alpha < 0.999 {
                window.paint_custom_surface_rounded_opacity(b, px(radius), still, cover_alpha);
            } else {
                window.paint_custom_surface_rounded(b, px(radius), still);
            }
        }
    }
    if let Some(motion) = plan.motion.filter(|_| plan.motion_alpha > 0.001) {
        window.paint_custom_surface_rounded_opacity(
            gpui_kit::Bounds {
                origin: point(px(cover.x), px(cover.y)),
                size: gpui_kit::size(px(cover.w), px(cover.h)),
            },
            px(radius),
            motion,
            (plan.motion_alpha * cover_alpha).clamp(0.0, 1.0),
        );
    } else if plan.cover.is_none() && cover_alpha > 0.01 {
        chrome::cover_blank(window, cx, cover, radius, cover_alpha, plan.mode != Mode::Album);
    }
    if fg_alpha < 0.995 && cover_vis > 0.99 {
        chrome::fill_round(
            window,
            cover.x,
            cover.y,
            cover.w,
            cover.h,
            radius,
            Hsla::from(rgb(0x18_19_1C)).opacity(((1.0 - fg_alpha) * 0.9).clamp(0.0, 1.0)),
        );
    }
    if plan.mode == Mode::Mini {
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
    if plan.mode != Mode::Album && (plan.cover.is_some() || plan.motion.is_some()) {
        chrome::stroke_round(
            window,
            cover.x,
            cover.y,
            cover.w,
            cover.h,
            radius,
            0.85,
            if light_window {
                Hsla::from(rgb(0x0F_17_2A)).opacity(0.14 * cover_alpha)
            } else {
                Hsla::from(rgb(0xFF_FF_FF)).opacity(0.18 * cover_alpha)
            },
        );
    }
}

pub(super) fn paint_lyrics_column(window: &mut Window, plan: &Plan, fg_alpha: f32, cg_alpha: f32) {
    if plan.lyrics_alpha <= 0.005 {
        return;
    }
    let m = &plan.metrics;
    let lyrics_chrome_inset = if plan.mode == Mode::Lyrics && plan.chrome_visible && !plan.lyrics_fusion {
        164.0 * m.ui_scale
    } else {
        0.0
    };
    let lyric_bottom = m.lyrics.bottom() - lyrics_chrome_inset;
    let feather_top = m.lyrics.y + if m.feather_px > 4.0 { 4.0 } else { 0.0 };
    let glow_pad = (m.font * 0.45).min(18.0);
    let mask_left = (m.lyric_viewport.x - glow_pad).max(0.0);
    let mask_right = (m.lyric_viewport.right() + glow_pad).min(m.win_w);
    let mask = ContentMask {
        bounds: gpui_kit::Bounds {
            origin: point(px(mask_left), px(m.lyric_viewport.y)),
            size: gpui_kit::size(
                px((mask_right - mask_left).max(1.0)),
                px((m.lyric_viewport.h - lyrics_chrome_inset).max(1.0)),
            ),
        },
    };
    window.with_content_mask(Some(mask), |window| {
        if let Some(notice) = &plan.empty_notice {
            chrome::paint_text_box_centred(
                window,
                notice,
                m.lyrics,
                15.0,
                500.0,
                chrome::text(0.45 * plan.lyrics_alpha * fg_alpha),
            );
        }
        if let Some((amll_surface, amll_rect)) = plan.amll_lyrics {
            let amll_alpha = (plan.lyrics_alpha * cg_alpha * fg_alpha).clamp(0.0, 1.0);
            if amll_alpha > 0.005 {
                window.paint_custom_surface_rounded_opacity(
                    gpui_kit::Bounds {
                        origin: point(px(amll_rect.x), px(amll_rect.y)),
                        size: gpui_kit::size(px(amll_rect.w), px(amll_rect.h)),
                    },
                    px(0.0),
                    amll_surface,
                    amll_alpha,
                );
            }
            return;
        }
        if let Some((r, alpha)) = plan.lyric_hover {
            chrome::fill_round(window, r.x, r.y, r.w, r.h, m.font * plan.display.line_radius, chrome::text(alpha));
        }
        for row in &plan.rows {
            paint::paint_row(
                window,
                &row.lines,
                row.bounds.x,
                row.top,
                row.lines.line_height,
                row.lines.font_size,
                &row.lines.words,
                &row.light,
                plan.lyric_position_ms,
                row.scale,
                row.wrapper,
                feather_top,
                lyric_bottom,
                m.feather_px,
                row.bounds.w,
                row.align,
                row.blur,
            );
            if plan.translation {
                let top = row.top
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
                        [feather_top, lyric_bottom, m.feather_px],
                        row.scale,
                        row.align.pivot_x(row.bounds.x, row.bounds.w),
                        row.top + row.lines.height * 0.5,
                        row.wrapper,
                        row.blur,
                    );
                }
            }
            let top = row.top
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
                    row.top + row.lines.height * 0.5,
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
            let cy_i = inter.y + inter.dot_diameter * 0.5;
            let feather = paint::feather(cy_i, feather_top, lyric_bottom, m.feather_px);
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
            for (i, line) in bottom.lines.lines.iter().enumerate() {
                let x = bottom.x_base + bottom.align.offset(bottom.wrap_width, f32::from(line.width));
                paint::paint_translation(
                    window,
                    line,
                    x,
                    bottom.top + i as f32 * bottom.lines.line_height,
                    bottom.lines.font_size,
                    bottom.alpha,
                    [feather_top, lyric_bottom, m.feather_px],
                    1.0,
                    bottom.align.pivot_x(bottom.x_base, bottom.wrap_width),
                    bottom.top + bottom.lines.height * 0.5,
                    paint::WrapperTransform::default(),
                    bottom.blur,
                );
            }
        }
    });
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
        let clip = gpui_kit::Bounds {
            origin: point(px(x), px(y - size * 0.25)),
            size: gpui_kit::size(px(max_w), px(size * 1.65)),
        };
        window.with_content_mask(Some(gpui_kit::ContentMask { bounds: clip }), |window| {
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
) {
    let m = &plan.metrics;
    let album_scrim_alpha = (plan.compact_chrome_alpha.max(plan.album_meta_alpha) * cg_alpha).clamp(0.0, 1.0);
    let lyrics_fusion_scrim_alpha = if plan.lyrics_fusion && plan.chrome_visible {
        (plan.compact_chrome_alpha * cg_alpha).clamp(0.0, 1.0)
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
        window.paint_quad(gpui_kit::quad(
            gpui_kit::bounds(
                gpui_kit::point(px(0.0), px(scrim_top)),
                gpui_kit::size(px(m.win_w), px(scrim_h)),
            ),
            gpui_kit::Corners {
                top_left: px(0.0),
                top_right: px(0.0),
                bottom_left: px(bottom_r),
                bottom_right: px(bottom_r),
            },
            gpui_kit::linear_gradient(
                180.0,
                gpui_kit::linear_color_stop(Hsla::from(rgb(0x00_00_00)).opacity(0.0), 0.0),
                gpui_kit::linear_color_stop(
                    Hsla::from(rgb(0x00_00_00)).opacity((0.78 * scrim_a).clamp(0.0, 0.85)),
                    1.0,
                ),
            ),
            gpui_kit::Edges::default(),
            Hsla::default(),
            gpui_kit::BorderStyle::Solid,
        ));
    }
    if plan.lyrics_fusion && fg_alpha > 0.005 {
        // Permanent soft top gradient scrim so top-left title/artist stay legible on bright covers.
        let scrim_h = (84.0 * m.ui_scale).min(m.win_h * 0.26);
        let top_r = win_radius.min(scrim_h * 0.5);
        let top_a = ((0.42 + 0.14 * plan.window_controls_alpha) * fg_alpha).clamp(0.0, 0.62);
        window.paint_quad(gpui_kit::quad(
            gpui_kit::bounds(
                gpui_kit::point(px(0.0), px(0.0)),
                gpui_kit::size(px(m.win_w), px(scrim_h)),
            ),
            gpui_kit::Corners {
                top_left: px(top_r),
                top_right: px(top_r),
                bottom_left: px(0.0),
                bottom_right: px(0.0),
            },
            gpui_kit::linear_gradient(
                180.0,
                gpui_kit::linear_color_stop(Hsla::from(rgb(0x00_00_00)).opacity(top_a), 0.0),
                gpui_kit::linear_color_stop(Hsla::from(rgb(0x00_00_00)).opacity(0.0), 1.0),
            ),
            gpui_kit::Edges::default(),
            Hsla::default(),
            gpui_kit::BorderStyle::Solid,
        ));
    }
    let album_meta_a = (plan.album_meta_alpha * cg_alpha).clamp(0.0, 1.0);
    if plan.mode == Mode::Album && m.column > 0.0 && album_meta_a > 0.005 {
        let max_w = (m.win_w - 32.0).max(1.0);
        let title_w = chrome::measure(window, &plan.track_title, 18.0, 650.0).0.min(max_w);
        let title_x = if plan.title_marquee.0 > 0.0 { 16.0 } else { (m.win_w - title_w) * 0.5 };
        paint_meta_line(window, &plan.track_title, title_x, m.cover_meta_top, max_w, 18.0, 650., chrome::text(0.96 * album_meta_a), plan.title_marquee);
        let artist_w = chrome::measure(window, &plan.track_artist, 13.0, 500.0).0.min(max_w);
        let artist_x = if plan.artist_marquee.0 > 0.0 { 16.0 } else { (m.win_w - artist_w) * 0.5 };
        paint_meta_line(window, &plan.track_artist, artist_x, m.cover_meta_top + 24.0, max_w, 13.0, 500., chrome::text(0.66 * album_meta_a), plan.artist_marquee);
        return;
    }
    if plan.mode == Mode::Album
        || m.column <= 0.0
        || cover_alpha <= 0.01
        || (plan.mode == Mode::Window && !plan.display.show_cover && cover_vis <= 0.01)
    {
        return;
    }
    let compact = matches!(plan.mode, Mode::Mini | Mode::Album | Mode::Lyrics);
    let cs = if plan.mode == Mode::Lyrics { m.ui_scale } else { 1.0 };
    let ws = if plan.mode == Mode::Window { m.ui_scale } else { cs };
    let x = if plan.lyrics_fusion {
        m.wide_left
    } else if compact {
        m.cover.x + m.art_height + if m.art_height > 0.0 { 13.0 * cs } else { 0.0 }
    } else {
        m.cover.x
    };
    let title_size = if plan.lyrics_fusion {
        17.5 * cs
    } else if compact {
        19.0 * cs
    } else {
        26.0 * ws
    };
    let artist_size = if plan.lyrics_fusion {
        12.5 * cs
    } else if compact {
        13.5 * cs
    } else {
        20.0 * ws
    };
    let width = if plan.lyrics_fusion {
        m.column
    } else if compact {
        m.win_w - x - 16.0 * cs
    } else {
        m.column
    };
    let title_width = if plan.lyrics_fusion {
        (m.column - 106.0 * plan.window_controls_alpha).max(60.0)
    } else {
        width
    };
    let title_y = if compact { m.cover_meta_top } else { m.cover_meta_top - 4.0 * ws };
    let artist_y = if plan.lyrics_fusion {
        m.cover_meta_top + 23.0 * cs
    } else if compact {
        m.cover_meta_top + 28.0 * cs
    } else {
        m.cover_meta_top + 29.0 * ws
    };
    let meta_a = if plan.mode == Mode::Window { cover_alpha } else { fg_alpha };
    if plan.mode == Mode::Window {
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
        let title_w = chrome::measure(window, &plan.track_title, title_size, 650.0).0.min(max_w);
        let artist_w = chrome::measure(window, &plan.track_artist, artist_size, 420.0).0.min(max_w);
        let tx = x + ((center_x - title_w * 0.5) - x) * center_meta_t;
        let ax = x + ((center_x - artist_w * 0.5) - x) * center_meta_t;
        let fusion_lower_dy = (m.progress.y - title_y + 6.0 * ws).max(0.0);
        let dy = fusion_lower_dy * fusion_mix * center_meta_t;
        if fusion_mix > 0.01 {
            let sh = Hsla::from(rgb(0x00_00_00)).opacity(0.42 * fusion_mix * meta_a);
            paint_meta_line(window, &plan.track_title, tx, title_y + dy + 1.2 * ws, max_w, title_size, 650., sh, plan.title_marquee);
            paint_meta_line(window, &plan.track_artist, ax, artist_y + dy + 1.0 * ws, max_w, artist_size, 420., sh, plan.artist_marquee);
        }
        paint_meta_line(window, &plan.track_title, tx, title_y + dy, max_w, title_size, 650., chrome::text(0.96 * meta_a), plan.title_marquee);
        paint_meta_line(window, &plan.track_artist, ax, artist_y + dy, max_w, artist_size, 420., chrome::text(0.66 * meta_a), plan.artist_marquee);
    } else {
        let title_weight = if plan.lyrics_fusion { 680.0 } else { 650.0 };
        if plan.lyrics_fusion || fusion_mix > 0.01 {
            let sh_k = if plan.lyrics_fusion { 1.0 } else { fusion_mix };
            let sh = Hsla::from(rgb(0x00_00_00)).opacity(0.45 * sh_k * meta_a);
            paint_meta_line(window, &plan.track_title, x, title_y + 1.2 * ws, title_width, title_size, title_weight, sh, plan.title_marquee);
            paint_meta_line(window, &plan.track_artist, x, artist_y + 1.0 * ws, width, artist_size, 500., sh, plan.artist_marquee);
        }
        paint_meta_line(window, &plan.track_title, x, title_y, title_width, title_size, title_weight, chrome::text(0.96 * meta_a), plan.title_marquee);
        paint_meta_line(window, &plan.track_artist, x, artist_y, width, artist_size, 500., chrome::text(if plan.lyrics_fusion { 0.78 } else { 0.60 } * meta_a), plan.artist_marquee);
    }
}
