//! Main player window frame painting (background, cover, lyrics, transport, overlays).

mod panels;

pub(in crate::player) use panels::{
    offset_label, paint_lyrics_picker_contents, paint_manual_search_panel_contents,
    paint_volume_pill_panel_contents,
};
pub(in crate::player::view) use panels::any_lyric_source_enabled;

use super::*;

/// One fixture file: the envelope keeps the document under `doc`.
pub(super) fn load_fixture(path: &std::path::Path) -> anyhow::Result<(LyricDoc,String)> {
    let value:serde_json::Value=serde_json::from_str(&std::fs::read_to_string(path)?)?;
    let doc=value.get("doc").unwrap_or(&value);
    let provider=doc.get("provider").and_then(|p|p.as_str()).unwrap_or("fixture").to_string();
    Ok((serde_json::from_value(doc.clone())?,provider))
}

pub(super) fn paint_frame(
    window: &mut Window,
    cx: &mut App,
    plan: &Plan,
    candidates: &[PickerEntry],
    _picked: usize,
    volume_value: f64,
) {
    let light_window = plan.display.theme_mode == model::ThemeMode::Light
        && !plan.immersion
        && plan.mode == Mode::Window;
    let light_panel = plan.display.theme_mode == model::ThemeMode::Light;
    chrome::set_light_theme(if plan.settings_only { light_panel } else { light_window });
    let m = &plan.metrics;
    let feedback = |key: Hot| plan.feedback.iter().find(|(h,_)| *h == key).map(|(_,f)| *f).unwrap_or_default();
    let win_radius = if plan.fullscreen { 0.0 } else if !plan.immersion {8.0} else { plan.display.corner_radius };
    let panel_radius = if plan.settings_only {
        plan.display.corner_radius.clamp(12.0, 22.0)
    } else {
        plan.display.corner_radius.clamp(8.0, 28.0)
    };

    if !plan.settings_only {
    // 1. Immersion background, full bleed, behind everything.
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
        chrome::fill_round(
            window,
            0.0,
            0.0,
            m.win_w,
            m.win_h,
            win_radius,
            bg_color,
        );
    }

    let fg_alpha = plan.content_alpha.clamp(0.0, 1.0);
    let cg_alpha = plan.chrome_alpha.clamp(0.0, 1.0);
    if fg_alpha > 0.005 {
    // 2. Cover: motion first (it carries its own colour), else the still, else
    //    the reference's `.cover-blank` placeholder.
    let cover_vis = if plan.mode == Mode::Window { plan.cover_vis } else { 1.0 };
    let cover_alpha = (fg_alpha * cover_vis).clamp(0.0, 1.0);
    let fusion_mix = if plan.mode == Mode::Window { plan.fusion_mix.clamp(0.0, 1.0) } else { 0.0 };
    // Stagger Classic card exit ahead of Fusion poster entrance (0..0.52 vs 0.14..1.0)
    // so toggling Fusion dissolves cleanly instead of ghosting two differently sized covers.
    let classic_exit_t = oly_ui::color::smoothstep01((fusion_mix / 0.52).clamp(0.0, 1.0));
    let classic_cover_alpha = (cover_alpha * (1.0 - classic_exit_t)).clamp(0.0, 1.0);
    if m.art_height > 0.0 && classic_cover_alpha > 0.01 {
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

    // 3. Lyrics, clipped to the lyric column so a row never spills over the
    //    cover or the chrome.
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
            size: gpui_kit::size(px((mask_right - mask_left).max(1.0)), px((m.lyric_viewport.h - lyrics_chrome_inset).max(1.0))),
        },
    };
    if plan.lyrics_alpha > 0.005 {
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
        } else {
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
        } // end classic lyrics branch
    });
    } // end lyrics_alpha > 0.005

    // 4. Cover caption, under the artwork.
    //
    //    `.cover` is a 20px-gap flex column and `.cover-meta` is shifted down
    //    another `--wide-controls-drop` (12px), so the title's line box starts
    //    32px under the artwork. Both lines are 22px at `line-height: 1.25`,
    //    the artist 4px under the title and in plain weight. `Cover` returns
    //    `null` only when both `showCover` and `showMeta` are off, so the
    //    caption still paints with the artwork hidden; `metrics` carries the
    //    right top edge for both cases.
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
        #[allow(clippy::too_many_arguments)]
        let paint_meta_line = |window: &mut Window,
                               text: &str,
                               x: f32,
                               y: f32,
                               max_w: f32,
                               size: f32,
                               weight: f32,
                               color: Hsla,
                               marquee: (f32, f32)| {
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
        };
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
        } else if plan.mode != Mode::Album && m.column > 0.0 && cover_alpha > 0.01 && !(plan.mode == Mode::Window && !plan.display.show_cover && cover_vis <= 0.01) {
        let compact=matches!(plan.mode,Mode::Mini|Mode::Album|Mode::Lyrics);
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

    // 5. Playbar: one 6px rail across the column and the two time labels under
    //    it.
    //
    //    `.window-progress .track .lg-slider` widens the slider box to
    //    `calc(100% + 26px)` with `margin-inline: -13px`, but
    //    `.lg-slider-track` then sets `inset-inline: 13px`: the two cancel, and
    //    the visible rail is exactly the column. The overhang only exists to
    //    give the hit target room, which is why `Hot::Progress` is the wider
    //    box while the paint is not. The tail rule
    //    `.window-progress .time.now, .time.total { margin-inline: 0 }` also
    //    clears the base 13px label margins, so both labels sit flush with the
    //    column ends. The window form shows the time remaining on the right,
    //    with the reference's leading minus.
    if let Some((ir, ia)) = plan.island {
        chrome::set_light_theme(light_panel);
        let ia = (ia * cg_alpha).clamp(0.0, 1.0);
        if ia > 0.005 {
            if let Some(gp) = &plan.island_glass_panel {
                if let Some(g) = gp.glass {
                    window.paint_custom_surface_with_scene(
                        gpui_kit::Bounds {
                            origin: point(px(gp.rect.left as f32), px(gp.rect.top as f32)),
                            size: gpui_kit::size(px(gp.rect.width as f32), px(gp.rect.height as f32)),
                        },
                        g.surface,
                        g.snapshot,
                        g.hook,
                    );
                }
            } else {
                crate::player::ui_v2::paint_embedded_dwm_card(
                    window,
                    ir,
                    18.0,
                    oly_ui::glass::GlassRole::Popover,
                    plan.display.theme_mode.to_ui(),
                    ia,
                );
            }
            chrome::stroke_round(
                window,
                ir.x,
                ir.y,
                ir.w,
                ir.h,
                18.0,
                1.0,
                chrome::text(0.16 * ia),
            );
            let has_thumb = plan.cover.is_some();
            if let Some(still) = plan.cover {
                let thumb = gpui_kit::Bounds {
                    origin: point(px(ir.x + 10.0), px(ir.y + 8.0)),
                    size: gpui_kit::size(px(36.0), px(36.0)),
                };
                window.paint_custom_surface_rounded(thumb, px(8.0), still);
                chrome::stroke_round(window, ir.x + 10.0, ir.y + 8.0, 36.0, 36.0, 8.0, 0.75, chrome::text(0.16 * ia));
            }
            let text_x = if has_thumb { ir.x + 54.0 } else { ir.x + 16.0 };
            let meta_w = (ir.right() - 182.0 - text_x).max(60.0);
            chrome::paint_text_fitted(
                window,
                &plan.track_title,
                text_x,
                ir.y + 8.0,
                meta_w,
                13.0,
                600.0,
                chrome::text(0.95 * ia),
            );
            chrome::paint_text_fitted(
                window,
                &plan.track_artist,
                text_x,
                ir.y + 25.0,
                meta_w,
                11.0,
                450.0,
                chrome::text(0.62 * ia),
            );
        }
        chrome::set_light_theme(light_window);
    }
    let compact_cg_alpha = if matches!(plan.mode, Mode::Lyrics | Mode::Album) {
        (cg_alpha * plan.compact_chrome_alpha).clamp(0.0, 1.0)
    } else {
        cg_alpha
    };
    let show_bottom_progress = plan.display.show_progress
        && plan.chrome_visible
        && compact_cg_alpha > 0.005
        && (plan.mode != Mode::Window || cover_vis > 0.01 || plan.island.is_some());
    let island_light = if plan.island.is_some() { light_panel } else { light_window };
    if show_bottom_progress {
    chrome::set_light_theme(island_light);
    let progress = plan.chrome.progress;
    let fraction = if plan.duration_ms > 0.0 {
        (plan.position_ms / plan.duration_ms).clamp(0.0, 1.0) as f32
    } else {
        0.0
    };
    let window_ctrl_alpha = crate::player::transition::quintic(plan.window_chrome_alpha.clamp(0.0, 1.0));
    let bar_alpha = if let Some((_, ia)) = plan.island {
        (ia * cg_alpha).clamp(0.0, 1.0)
    } else if plan.mode == Mode::Window {
        (cover_alpha * window_ctrl_alpha).clamp(0.0, 1.0)
    } else {
        compact_cg_alpha
    };
    if bar_alpha > 0.005 {
    chrome::progress_rail_interactive_alpha(window, progress, fraction, feedback(Hot::Progress), bar_alpha);
    if let Some((ref label, anchor, ta)) = plan.seek_preview_tip {
        let time_sample = if plan.duration_ms >= 3_600_000.0 {
            "8:88:88"
        } else {
            "88:88"
        };
        chrome::with_theme_mode(plan.display.theme_mode.to_ui(), || {
            chrome::paint_tooltip_pill_sized(
                window,
                anchor,
                Box4::new(0.0, 0.0, m.win_w, m.win_h),
                label,
                Some(time_sample),
                ta * bar_alpha,
            );
        });
    }
    if plan.island.is_none() {
    // `.window-progress` is a 12px/4px/20px grid: the label row starts 16px
    // below the block, and a 13px line lands its ink 5px under that. The
    // measured reference ink is rows 633..642 at a block top of 611.
    let compact=matches!(plan.mode,Mode::Mini|Mode::Album|Mode::Lyrics);
    let ls = if plan.mode == Mode::Lyrics { m.ui_scale } else { 1.0 };
    let ws = if plan.mode == Mode::Window { m.ui_scale } else { ls };
    let time_size = if plan.mode == Mode::Album { 12.0 } else if plan.mode == Mode::Lyrics { 12.5 * ls } else if compact { 13.0 } else { 14.0 * ws };
    let time_top = if plan.mode == Mode::Album { progress.y + 15.0 } else if plan.mode == Mode::Lyrics { progress.y + 15.0 * ls } else if compact { progress.y - 2.0 } else { progress.y + 9.0 + 7.0 * ws };
    let time_alpha = if plan.mode == Mode::Album || plan.mode == Mode::Lyrics { 0.68 } else { 0.54 } * bar_alpha;
    let elapsed = chrome::clock_text(plan.position_ms);
    let (elapsed_w, _) = chrome::measure(window, &elapsed, time_size, 400.0);
    chrome::paint_text(
        window,
        &elapsed,
        if compact{m.progress.x}else{progress.x},
        time_top,
        time_size,
        400.0,
        chrome::text(time_alpha),
    );
    let remaining = format!(
        "-{}",
        chrome::clock_text((plan.duration_ms - plan.position_ms).max(0.0))
    );
    let (remaining_w, _) = chrome::measure(window, &remaining, time_size, 400.0);
    let avail_w = if compact { m.progress.w } else { progress.w };
    if avail_w >= elapsed_w + remaining_w + 12.0 {
        chrome::paint_text(
            window,
            &remaining,
            if compact{m.progress.right()-remaining_w}else{progress.x+progress.w-remaining_w},
            time_top,
            time_size,
            400.0,
            chrome::text(time_alpha),
        );
    }
    }

    }
    }
    chrome::set_light_theme(light_window);

    // The scrollbar stays a thin hairline at rest and thickens into a liquid capsule while held.
    if cg_alpha > 0.005 {
        if let Some(panel)=&plan.scroll_glass {
            if let Some(g) = panel.glass {
                window.paint_custom_surface_with_scene(gpui_kit::Bounds{origin:point(px(panel.rect.left as f32),px(panel.rect.top as f32)),size:gpui_kit::size(px(panel.rect.width as f32),px(panel.rect.height as f32))},g.surface,g.snapshot,g.hook);
            }
        }
        if let Some((line, alpha)) = plan.scroll_line {
            chrome::fill_round(
                window,
                line.x,
                line.y,
                line.w,
                line.h,
                line.w * 0.5,
                chrome::text(alpha * cg_alpha),
            );
        }
    }

    // 6. Transport: clean icons at rest, subtle hover hop without a circle,
    //    lively toggle bounce on state change, and a clear refractive liquid lens while held/dragged.
    let paint_btn_lens_alpha = |window: &mut Window, target: Hot, alpha: f32| {
        if let Some((hot, panel, lens_box, bf)) = &plan.button_lens {
            if *hot == target {
                if let Some(g) = panel.glass {
                    window.paint_custom_surface_with_scene(
                        gpui_kit::Bounds {
                            origin: point(px(panel.rect.left as f32), px(panel.rect.top as f32)),
                            size: gpui_kit::size(px(panel.rect.width as f32), px(panel.rect.height as f32)),
                        },
                        g.surface,
                        g.snapshot,
                        g.hook,
                    );
                }
                let radius = lens_box.w.min(lens_box.h) * 0.5;
                let swell = if target == Hot::WindowClose {
                    (bf.hover * 0.45 + bf.press * 0.48).clamp(0.0, 1.0)
                } else {
                    (bf.press * 0.85).clamp(0.0, 1.0)
                };
                chrome::paint_segmented_lens(window, *lens_box, radius, swell, *bf, alpha);
            }
        }
    };
    let btn_alpha = if plan.mode == Mode::Window {
        if let Some((_, ia)) = plan.island {
            (ia * cg_alpha).clamp(0.0, 1.0)
        } else {
            (cover_alpha * crate::player::transition::quintic(plan.window_chrome_alpha.clamp(0.0, 1.0))).clamp(0.0, 1.0)
        }
    } else {
        compact_cg_alpha
    };
    if plan.chrome_visible && btn_alpha > 0.005 {
    chrome::set_light_theme(island_light);
    let play = plan.chrome.play;
    let (pcx, pcy) = play.centre();
    let play_feedback = feedback(Hot::Play);
    paint_btn_lens_alpha(window, Hot::Play, btn_alpha);
    icons::paint_toggle(
        window,
        cx,
        Icon::Play,
        Icon::Pause,
        {let d=if plan.island.is_some(){22.}else{match plan.mode{Mode::Mini=>28.,Mode::Album=>32.,Mode::Lyrics=>34. * plan.metrics.ui_scale,_=>36. * plan.metrics.ui_scale}};Box4::new(pcx-d/2.,pcy-d/2.,d,d)},
        chrome::text(0.98 * btn_alpha),
        play_feedback,
        plan.play_morph,
    );

    let prev = plan.chrome.prev;
    let prev_feedback = feedback(Hot::Prev);
    paint_btn_lens_alpha(window, Hot::Prev, btn_alpha);
    let (x, y) = prev.centre();
    icons::paint_elastic(
        window,
        cx,
        Icon::Prev,
        {let d=if plan.island.is_some(){18.}else{match plan.mode{Mode::Mini=>22.,Mode::Album=>24.,Mode::Lyrics=>26. * plan.metrics.ui_scale,_=>28. * plan.metrics.ui_scale}};Box4::new(x-d/2.,y-d/2.,d,d)},
        chrome::text(0.90 * btn_alpha),
        prev_feedback,
    );

    if plan.control_pending {let p=plan.chrome.play;chrome::stroke_round(window,p.x+1.0,p.y+1.0,p.w-2.0,p.h-2.0,(p.w-2.0)*0.5,1.0,chrome::text(0.35 * btn_alpha));}
    let next = plan.chrome.next;
    let next_feedback = feedback(Hot::Next);
    paint_btn_lens_alpha(window, Hot::Next, btn_alpha);
    let (x, y) = next.centre();
    icons::paint_elastic(
        window,
        cx,
        Icon::Next,
        {let d=if plan.island.is_some(){18.}else{match plan.mode{Mode::Mini=>22.,Mode::Album=>24.,Mode::Lyrics=>26. * plan.metrics.ui_scale,_=>28. * plan.metrics.ui_scale}};Box4::new(x-d/2.,y-d/2.,d,d)},
        chrome::text(0.90 * btn_alpha),
        next_feedback,
    );

    let more = plan.chrome.more;
    let aux_d = if plan.island.is_some() { 18.0 } else if plan.mode == Mode::Mini { 21.0 } else if matches!(plan.mode, Mode::Window | Mode::Lyrics) { 24.0 * plan.metrics.ui_scale } else { 24.0 };
    if more.w > 0.0 && more.h > 0.0 {
        let (mx, my) = more.centre();
        let more_feedback = feedback(Hot::More);
        paint_btn_lens_alpha(window, Hot::More, btn_alpha);
        icons::paint_elastic(
            window,
            cx,
            Icon::More,
            Box4::new(mx - aux_d * 0.5, my - aux_d * 0.5, aux_d, aux_d),
            chrome::text((0.68 + 0.27 * more_feedback.hover) * btn_alpha),
            more_feedback,
        );
    }

    if plan.mode!=Mode::Mini {
    let volume = plan.chrome.volume;
    let (vx, vy) = volume.centre();
    let volume_feedback = feedback(Hot::Volume);
    paint_btn_lens_alpha(window, Hot::Volume, btn_alpha);
    icons::paint_elastic(
        window,
        cx,
        Icon::Volume,
        Box4::new(vx - aux_d * 0.5, vy - aux_d * 0.5, aux_d, aux_d),
        chrome::text((0.68 + 0.27 * volume_feedback.hover) * (if plan.volume_available { 1.0 } else { 0.45 }) * btn_alpha),
        volume_feedback,
    );

    let trans_btn = plan.chrome.translate_toggle;
    if trans_btn.w > 0.0 && trans_btn.h > 0.0 {
        let (tx, ty) = trans_btn.centre();
        let tf = if plan.has_translation {
            feedback(Hot::TranslateToggle)
        } else {
            Feedback::default()
        };
        if plan.has_translation {
            paint_btn_lens_alpha(window, Hot::TranslateToggle, btn_alpha);
        }
        let icon_color = if !plan.has_translation {
            chrome::text(0.24 * btn_alpha)
        } else if plan.translation {
            chrome::text((0.95 + 0.05 * tf.hover) * btn_alpha)
        } else {
            chrome::text((0.38 + 0.22 * tf.hover) * btn_alpha)
        };
        icons::paint_elastic(
            window,
            cx,
            if plan.has_translation && plan.translation { Icon::TranslateOn } else { Icon::TranslateOff },
            Box4::new(tx - aux_d * 0.5, ty - aux_d * 0.5, aux_d, aux_d),
            icon_color,
            tf,
        );
    }

    let lyrics_btn = plan.chrome.lyrics_toggle;
    if lyrics_btn.w > 0.0 && lyrics_btn.h > 0.0 {
        let (lx, ly) = lyrics_btn.centre();
        let lf = feedback(Hot::LyricsToggle);
        paint_btn_lens_alpha(window, Hot::LyricsToggle, btn_alpha);
        let icon_color = if plan.lyrics_visible {
            chrome::text((0.95 + 0.05 * lf.hover) * btn_alpha)
        } else {
            chrome::text((0.38 + 0.22 * lf.hover) * btn_alpha)
        };
        icons::paint_elastic(
            window,
            cx,
            Icon::Lyrics,
            Box4::new(lx - aux_d * 0.5, ly - aux_d * 0.5, aux_d, aux_d),
            icon_color,
            lf,
        );
    }

    // 7. Replay badge: the experiment never pretends the buttons reach a real
    //    player.
    }
    chrome::set_light_theme(light_window);
    }
    let fold_fb = feedback(Hot::Fold);
    let fold_shown = !plan.settings_only
        && cg_alpha > 0.005
        && matches!(plan.mode, Mode::Mini | Mode::Lyrics)
        && (oly_ui::details::fold_visible(plan.cursor, m.win_w, m.win_h)
            || fold_fb.hover > 0.01
            || fold_fb.press > 0.01);
    if fold_shown {
        let swell = fold_fb.hover.clamp(0.0, 1.0);
        let press = fold_fb.press.clamp(0.0, 1.0);
        if swell > 0.01 || press > 0.01 {
            chrome::fill_round_subpixel(
                window,
                m.win_w * 0.5 - 36.0,
                m.win_h - 14.0,
                72.0,
                13.0,
                6.5,
                chrome::text(((0.08 * swell + 0.06 * press) * cg_alpha).clamp(0.0, 0.2)),
            );
        }
        let lw = ((32.0 + 12.0 * swell - 3.0 * press) * (1.0 + fold_fb.squeeze[0] * 0.35)).max(24.0);
        let lh = ((3.0 + 2.0 * swell - 0.3 * press) * (1.0 + fold_fb.squeeze[1] * 0.35)).max(2.5);
        let lx = m.win_w * 0.5 - lw * 0.5 + fold_fb.pull[0] * 0.35;
        let ly = m.win_h - 7.5 - lh * 0.5 + fold_fb.pull[1] * 0.18;
        chrome::fill_round_subpixel(
            window,
            lx,
            ly,
            lw,
            lh,
            lh * 0.5,
            chrome::text(((0.52 + 0.40 * swell + 0.06 * press) * cg_alpha).clamp(0.0, 0.98)),
        );
    }
    let compact = matches!(plan.mode, Mode::Mini | Mode::Album | Mode::Lyrics);
    if !plan.settings_only && plan.window_controls_alpha > 0.01 {
        let wca = (plan.window_controls_alpha * fg_alpha).clamp(0.0, 1.0);
        let (_, [cap_pin, cap_min, cap_fs, cap_close]) = window_caption_rects(m.win_w, compact);
        let icon_d = if compact { 11.5 } else { 14.0 };
        let mut items = vec![
            (
                Hot::WindowPin,
                cap_pin,
                if plan.always_on_top {
                    Icon::PinFilled
                } else {
                    Icon::Pin
                },
            ),
            (Hot::WindowMinimize, cap_min, Icon::Minimize),
            (
                Hot::WindowFullscreen,
                cap_fs,
                if plan.fullscreen {
                    Icon::FullscreenExit
                } else {
                    Icon::Fullscreen
                },
            ),
            (Hot::WindowClose, cap_close, Icon::Close),
        ];
        if plan.mode == Mode::Album {
            // Soft top gradient scrim matching the bottom playback bar scrim for natural icon legibility.
            let scrim_h = 96.0_f32.min(m.win_h * 0.5);
            let top_r = win_radius.min(scrim_h * 0.5);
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
                    gpui_kit::linear_color_stop(
                        Hsla::from(rgb(0x00_00_00)).opacity((0.48 * wca).clamp(0.0, 0.55)),
                        0.0,
                    ),
                    gpui_kit::linear_color_stop(Hsla::from(rgb(0x00_00_00)).opacity(0.0), 1.0),
                ),
                gpui_kit::Edges::default(),
                Hsla::default(),
                gpui_kit::BorderStyle::Solid,
            ));
            items.push((Hot::AlbumReturn, album_return_rect(), Icon::CoverCollapse));
        }
        for (hot_key, box_r, icon) in items {
            let fb = feedback(hot_key);
            paint_btn_lens_alpha(window, hot_key, wca);
            let (bcx, bcy) = box_r.centre();
            let color = if hot_key == Hot::WindowPin && plan.always_on_top {
                chrome::accent_rgb(plan.display.accent_hex, (0.94 + 0.06 * fb.hover) * wca)
            } else {
                chrome::text((0.78 + 0.22 * fb.hover) * wca)
            };
            icons::paint_elastic(
                window,
                cx,
                icon,
                Box4::new(bcx - icon_d * 0.5, bcy - icon_d * 0.5, icon_d, icon_d),
                color,
                fb,
            );
        }
    }
    if let Some(badge) = plan.badge.as_ref() {
        let (w, _) = chrome::measure(window, badge, 11.0, 600.0);
        let shift = if matches!(plan.mode, Mode::Mini | Mode::Lyrics) {
            110.0 * plan.window_controls_alpha
        } else {
            144.0 * plan.window_controls_alpha
        };
        let bx = m.win_w - w - 24.0 - shift;
        chrome::fill_round(window, bx - 8.0, 14.0, w + 16.0, 20.0, 6.0, chrome::text(0.10 * fg_alpha));
        chrome::paint_text(window, badge, bx, 18.0, 11.0, 600.0, chrome::accent_rgb(plan.display.accent_hex, 0.9 * fg_alpha));
    }

    } // end fg_alpha > 0.005
    }
    // 8. Panels last: each one samples the frame behind it in the same pass.
    let panel_theme = plan.display.theme_mode.to_ui();
    chrome::with_theme_mode(panel_theme, || {
    for panel in &plan.panels {
        let panel_box = Box4::new(
            panel.rect.left as f32,
            panel.rect.top as f32,
            panel.rect.width as f32,
            panel.rect.height as f32,
        );
        let bounds = gpui_kit::Bounds {
            origin: point(px(panel_box.x), px(panel_box.y)),
            size: gpui_kit::size(px(panel_box.w), px(panel_box.h)),
        };
        let role = if panel.kind == PanelKind::Settings {
            oly_ui::glass::GlassRole::Modal
        } else {
            oly_ui::glass::GlassRole::Popover
        };
        if plan.settings_only && panel.kind == PanelKind::Settings {
            if let Some(dda) = plan.dda_backdrop {
                window.paint_custom_surface_rounded(
                    gpui_kit::Bounds {
                        origin: point(px(0.0), px(0.0)),
                        size: gpui_kit::size(px(m.win_w), px(m.win_h)),
                    },
                    px(8.0),
                    dda,
                );
            }
        }
        if let Some(glass) = panel.glass {
            if plan.settings_only && panel.kind == PanelKind::Settings {
                window.paint_custom_surface_with_scene(bounds, glass.surface, glass.snapshot, glass.hook);
            } else if matches!(panel.kind, PanelKind::More | PanelKind::Volume | PanelKind::Picker | PanelKind::Settings) {
                crate::player::ui_v2::paint_overlay_glass(window, panel_box, glass);
            } else {
                window.paint_custom_surface_with_scene(bounds, glass.surface, glass.snapshot, glass.hook);
            }
        } else if plan.settings_only && panel.kind == PanelKind::Settings {
            crate::player::ui_v2::paint_dwm_surface(
                window,
                panel_box,
                8.0,
                role,
                panel_theme,
                panel.surface_alpha,
            );
        } else {
            let card_radius = if matches!(panel.kind, PanelKind::More | PanelKind::Volume | PanelKind::Picker) {
                (panel_box.h * 0.45).min(24.0)
            } else {
                panel_radius
            };
            crate::player::ui_v2::paint_embedded_dwm_card(
                window,
                panel_box,
                card_radius,
                role,
                panel_theme,
                panel.surface_alpha,
            );
        }
        let text = |alpha: f32| chrome::text(alpha*panel.content_alpha);
        match panel.kind {
            PanelKind::Thumb | PanelKind::SliderLens | PanelKind::ButtonLens | PanelKind::SegmentedLens | PanelKind::TabLens | PanelKind::Dropdown => {},
            PanelKind::Settings => {
                if let Some(s) = &plan.settings_paint {
                    settings::paint(
                        window,
                        cx,
                        s,
                        panel.content_alpha,
                        |i| feedback(Hot::SettingSlider(i)),
                        |i| feedback(Hot::SettingChoice(i)),
                        |i| feedback(Hot::SettingsPage(i)),
                        |i| feedback(Hot::DropdownOption(i)),
                        feedback(Hot::SettingsClose),
                        [feedback(Hot::ModalCancel), feedback(Hot::ModalSave)],
                    );
                }
            }
            PanelKind::More => {
                use crate::player::ui_v2::more_menu::{
                    paint_more_menu, ModeLensGlass, MoreMenuProps, MoreMenuTarget,
                };
                let props = MoreMenuProps {
                    rect: panel_box,
                    content_alpha: panel.content_alpha,
                    accent_hex: plan.display.accent_hex,
                    mode_well_rect: plan.mode_well_rect,
                    mode_lens_rect: plan.mode_lens_rect,
                    mode_swell: plan.mode_swell,
                    active_mode: plan.active_mode,
                    mode_lens_glass: plan.mode_lens_glass.as_ref().and_then(|p| {
                        let g = p.glass?;
                        Some(ModeLensGlass {
                            rect: p.rect,
                            surface: g.surface,
                            snapshot: g.snapshot,
                            hook: g.hook,
                        })
                    }),
                    has_tiles: plan.more_has_tiles,
                    desktop_active: plan.desktop_lyrics_active,
                    wallpaper_active: plan.wallpaper_mode,
                    show_cover_row: plan.show_cover_row,
                    show_wallpaper_row: plan.show_wallpaper_row,
                    show_media_row: plan.show_media_row,
                    sync_label: &plan.sync_label,
                    sync_enabled: plan.sync_enabled,
                    lyrics_summary: &plan.more_lyrics_summary,
                    cover_summary: &plan.more_cover_summary,
                };
                paint_more_menu(window, cx, &props, |target| match target {
                    MoreMenuTarget::Mode(i) => feedback(Hot::MenuMode(i)),
                    MoreMenuTarget::Tile(i) => feedback(Hot::MoreTile(i)),
                    MoreMenuTarget::Row(i) => feedback(Hot::MoreRow(i)),
                    MoreMenuTarget::SyncMinus => feedback(Hot::SyncMinus),
                    MoreMenuTarget::SyncPlus => feedback(Hot::SyncPlus),
                });
            }
            PanelKind::Volume => {
                paint_volume_pill_panel_contents(
                    window,
                    cx,
                    panel.rect,
                    volume_value,
                    plan.volume_enabled,
                    plan.status.as_str(),
                    plan.volume_label.as_str(),
                    plan.display.accent_hex,
                    light_panel,
                    feedback(Hot::VolumeTrack),
                    panel.content_alpha,
                );
            }
            PanelKind::Picker => {
                let picker_title = match plan.picker_kind {
                    PickerKind::Media => "媒体",
                    PickerKind::Cover => "封面状态",
                    PickerKind::Lyrics => "歌词版本",
                };
                if plan.picker_kind == PickerKind::Cover {
                    let cover_rows = [
                        ("显示封面", Icon::CoverArt, plan.display.show_cover, plan.cover_switch_fractions[0]),
                        ("动态封面", Icon::MotionCover, plan.display.motion_cover, plan.cover_switch_fractions[1]),
                        ("融合封面", Icon::FusionCover, plan.display.cover_layout != model::CoverLayout::Classic, plan.cover_switch_fractions[2]),
                    ];
                    for (idx, (label, icon, on, frac)) in cover_rows.into_iter().enumerate() {
                        let r = cover_switch_row_rect(
                            panel.rect.left as f32,
                            panel.rect.top as f32,
                            panel.rect.width as f32,
                            idx as u8,
                        );
                        let f = feedback(Hot::CoverSwitch(idx as u8));
                        if f.hover > 0.01 {
                            chrome::fill_round(window, r.x, r.y, r.w, r.h, 16.0, text(0.055 * f.hover));
                        }
                        icons::paint(
                            window,
                            cx,
                            icon,
                            Box4::new(r.x + 8.0, r.y + (r.h - 16.0) * 0.5, 16.0, 16.0),
                            text(if on { 0.78 + 0.16 * f.hover } else { 0.50 + 0.24 * f.hover }),
                        );
                        chrome::paint_text_vcentred(
                            window,
                            label,
                            r.x + 32.0,
                            r.centre().1,
                            12.5,
                            500.0,
                            text(if on { 0.94 } else { 0.78 + 0.14 * f.hover }),
                        );
                        let track = cover_switch_track_rect(r);
                        let sw_w = (track.w * (1.0 + f.squeeze[0])).max(22.0);
                        let sw_h = (track.h * (1.0 + f.squeeze[1])).max(14.0);
                        let sw_box = Box4::new(
                            track.x + (track.w - sw_w) * 0.5 + f.pull[0],
                            track.y + (track.h - sw_h) * 0.5 + f.pull[1],
                            sw_w,
                            sw_h,
                        );
                        let sw_fb = Feedback { pull: [0.0, 0.0], squeeze: [0.0, 0.0], ..f };
                        chrome::paint_pseudo3d_shadow(window, sw_box, sw_box.h * 0.5, f.pull, panel.content_alpha);
                        chrome::paint_switch_with_accent(
                            window,
                            sw_box.x,
                            sw_box.y,
                            sw_box.w,
                            sw_box.h,
                            on,
                            frac,
                            sw_fb,
                            plan.display.accent_hex,
                            panel.content_alpha,
                        );
                        chrome::paint_pseudo3d_tilt_sheen(window, sw_box, sw_box.h * 0.5, f.pull, panel.content_alpha);
                    }
                } else if plan.picker_kind == PickerKind::Lyrics && plan.manual_search_open {
                    paint_manual_search_panel_contents(
                        window,
                        cx,
                        panel.rect,
                        plan.manual_search_text.as_str(),
                        plan.manual_search_caret,
                        plan.manual_search_selection,
                        plan.manual_search_focused,
                        plan.manual_search_searching,
                        plan.manual_search_submitted,
                        &plan.manual_search_candidates,
                        plan.manual_search_scroll_px,
                        plan.display.accent_hex,
                        light_panel,
                        panel.content_alpha,
                        feedback(Hot::ManualSearchBack),
                        feedback(Hot::ManualSearchSubmit),
                        |i| feedback(Hot::ManualSearchCandidate(i)),
                    );
                } else {
                    paint_lyrics_picker_contents(
                        window,
                        cx,
                        panel.rect,
                        picker_title,
                        plan.picker_kind == PickerKind::Lyrics,
                        candidates,
                        plan.picker_scroll_px,
                        &plan.smart_switch_fractions,
                        plan.picker_refresh_angle,
                        plan.display.accent_hex,
                        light_panel,
                        panel.content_alpha,
                        plan.track_title.as_str(),
                        Some(feedback(Hot::PickerSearchOpen)),
                        feedback(Hot::PickerImport),
                        feedback(Hot::PickerRefresh),
                        |i| feedback(Hot::Candidate(i)),
                        |i| feedback(Hot::SmartTranslation(i)),
                    );
                }
            }
            PanelKind::Island => {}
        }
    }
    });
    if let Some(lens) = &plan.slider_lens {
        if let Some(g) = lens.glass {
            window.paint_custom_surface_with_scene(
                gpui_kit::Bounds {
                    origin: point(px(lens.rect.left as f32), px(lens.rect.top as f32)),
                    size: gpui_kit::size(px(lens.rect.width as f32), px(lens.rect.height as f32)),
                },
                g.surface,
                g.snapshot,
                g.hook,
            );
        }
    }
    if !plan.settings_only && !plan.fullscreen && win_radius > 0.5 && plan.dda_window_glass.is_none() {
        chrome::stroke_round(
            window,
            0.0,
            0.0,
            m.win_w.max(1.0),
            m.win_h.max(1.0),
            win_radius,
            1.0,
            chrome::text(0.14),
        );
    }

    if plan.tooltip.is_some() || plan.toast.is_some() {
        chrome::with_theme_mode(panel_theme, || {
            let win_bounds = Box4::new(0.0, 0.0, m.win_w, m.win_h);
            if let Some((ref tip, anchor, ta)) = plan.tooltip {
                chrome::paint_tooltip_pill(window, anchor, win_bounds, tip, ta);
            }
            if let Some((ref msg, ta)) = plan.toast {
                let bottom_margin = if matches!(plan.mode, Mode::Mini | Mode::Lyrics) {
                    14.0
                } else {
                    26.0
                };
                chrome::paint_toast_pill_in(
                    window,
                    win_bounds,
                    bottom_margin,
                    msg,
                    plan.display.accent_hex,
                    ta,
                );
            }
        });
    }

    if let Some(fps_val) = plan.fps_value {
        let num_str = format!("{}", fps_val);
        let (num_w, _) = chrome::measure(window, &num_str, 11.0, 650.0);
        let (unit_w, _) = chrome::measure(window, "FPS", 9.5, 500.0);
        let dot_sz = 5.5_f32;
        let pw = (10.0 + dot_sz + 6.0 + num_w + 4.0 + unit_w + 10.0).max(66.0);
        let ph = 22.0_f32;
        let px_x = (m.win_w - pw - 12.0).max(8.0);
        let py_y = if matches!(plan.mode, Mode::Window | Mode::Album) {
            42.0
        } else {
            10.0
        };
        let dot_rgb = if fps_val >= 50 {
            0x34C759
        } else if fps_val >= 30 {
            0xFF9F0A
        } else {
            0xFF453A
        };
        chrome::fill_round(window, px_x, py_y, pw, ph, ph * 0.5, Hsla::from(rgb(0x14161A)).opacity(0.62));
        chrome::stroke_round(window, px_x, py_y, pw, ph, ph * 0.5, 1.0, Hsla::from(rgb(0xFFFFFF)).opacity(0.16));
        let cy = py_y + ph * 0.5;
        let dot_x = px_x + 9.0;
        chrome::fill_round(window, dot_x, cy - dot_sz * 0.5, dot_sz, dot_sz, dot_sz * 0.5, Hsla::from(rgb(dot_rgb)).opacity(0.95));
        let num_x = dot_x + dot_sz + 6.0;
        chrome::paint_text_vcentred(window, &num_str, num_x, cy, 11.0, 650.0, Hsla::from(rgb(0xFFFFFF)).opacity(0.95));
        chrome::paint_text_vcentred(window, "FPS", num_x + num_w + 3.5, cy + 0.5, 9.5, 500.0, Hsla::from(rgb(0xFFFFFF)).opacity(0.55));
    }

    // 9. Cursor: the pointer is drawn by the OS; this only feeds hover.
    let _ = plan.cursor;
    let _ = plan.drag_thumb;
    let _ = panel_anchor_hint(plan.chrome.more);
    chrome::set_light_theme(false);
}

fn panel_anchor_hint(r: Box4) -> f32 {
    r.y
}
