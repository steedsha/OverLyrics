//! Playbar, island card, transport buttons, fold bar, and window caption controls.

use super::super::*;

fn paint_btn_lens_alpha(window: &mut Window, plan: &Plan, target: Hot, alpha: f32) {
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
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_playbar_and_scrollbar(
    window: &mut Window,
    plan: &Plan,
    light_window: bool,
    light_panel: bool,
    cg_alpha: f32,
    cover_alpha: f32,
    cover_vis: f32,
    compact_cg_alpha: f32,
    feedback: impl Fn(Hot) -> Feedback,
) {
    let m = &plan.metrics;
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
            chrome::stroke_round(window, ir.x, ir.y, ir.w, ir.h, 18.0, 1.0, chrome::text(0.16 * ia));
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
            chrome::paint_text_fitted(window, &plan.track_title, text_x, ir.y + 8.0, meta_w, 13.0, 600.0, chrome::text(0.95 * ia));
            chrome::paint_text_fitted(window, &plan.track_artist, text_x, ir.y + 25.0, meta_w, 11.0, 450.0, chrome::text(0.62 * ia));
        }
        chrome::set_light_theme(light_window);
    }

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
                let time_sample = if plan.duration_ms >= 3_600_000.0 { "8:88:88" } else { "88:88" };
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
                let compact = matches!(plan.mode, Mode::Mini | Mode::Album | Mode::Lyrics);
                let ls = if plan.mode == Mode::Lyrics { m.ui_scale } else { 1.0 };
                let ws = if plan.mode == Mode::Window { m.ui_scale } else { ls };
                let time_size = if plan.mode == Mode::Album {
                    12.0
                } else if plan.mode == Mode::Lyrics {
                    12.5 * ls
                } else if compact {
                    13.0
                } else {
                    14.0 * ws
                };
                let time_top = if plan.mode == Mode::Album {
                    progress.y + 15.0
                } else if plan.mode == Mode::Lyrics {
                    progress.y + 15.0 * ls
                } else if compact {
                    progress.y - 2.0
                } else {
                    progress.y + 9.0 + 7.0 * ws
                };
                let time_alpha = if plan.mode == Mode::Album || plan.mode == Mode::Lyrics {
                    0.68
                } else {
                    0.54
                } * bar_alpha;
                let elapsed = chrome::clock_text(plan.position_ms);
                let (elapsed_w, _) = chrome::measure(window, &elapsed, time_size, 400.0);
                chrome::paint_text(
                    window,
                    &elapsed,
                    if compact { m.progress.x } else { progress.x },
                    time_top,
                    time_size,
                    400.0,
                    chrome::text(time_alpha),
                );
                let remaining = format!("-{}", chrome::clock_text((plan.duration_ms - plan.position_ms).max(0.0)));
                let (remaining_w, _) = chrome::measure(window, &remaining, time_size, 400.0);
                let avail_w = if compact { m.progress.w } else { progress.w };
                if avail_w >= elapsed_w + remaining_w + 12.0 {
                    chrome::paint_text(
                        window,
                        &remaining,
                        if compact { m.progress.right() - remaining_w } else { progress.x + progress.w - remaining_w },
                        time_top,
                        time_size,
                        400.0,
                        chrome::text(time_alpha),
                    );
                }
            }
        }
        chrome::set_light_theme(light_window);
    }

    // The scrollbar stays a thin hairline at rest and thickens into a liquid capsule while held.
    if cg_alpha > 0.005 {
        if let Some(panel) = &plan.scroll_glass {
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
        }
        if let Some((line, alpha)) = plan.scroll_line {
            chrome::fill_round(window, line.x, line.y, line.w, line.h, line.w * 0.5, chrome::text(alpha * cg_alpha));
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_transport(
    window: &mut Window,
    cx: &mut App,
    plan: &Plan,
    light_window: bool,
    light_panel: bool,
    cg_alpha: f32,
    cover_alpha: f32,
    compact_cg_alpha: f32,
    feedback: impl Fn(Hot) -> Feedback,
) {
    let btn_alpha = if plan.mode == Mode::Window {
        if let Some((_, ia)) = plan.island {
            (ia * cg_alpha).clamp(0.0, 1.0)
        } else {
            (cover_alpha * crate::player::transition::quintic(plan.window_chrome_alpha.clamp(0.0, 1.0))).clamp(0.0, 1.0)
        }
    } else {
        compact_cg_alpha
    };
    if !plan.chrome_visible || btn_alpha <= 0.005 {
        return;
    }
    let island_light = if plan.island.is_some() { light_panel } else { light_window };
    chrome::set_light_theme(island_light);

    let play = plan.chrome.play;
    let (pcx, pcy) = play.centre();
    let play_feedback = feedback(Hot::Play);
    paint_btn_lens_alpha(window, plan, Hot::Play, btn_alpha);
    let play_d = if plan.island.is_some() {
        22.0
    } else {
        match plan.mode {
            Mode::Mini => 28.0,
            Mode::Album => 32.0,
            Mode::Lyrics => 34.0 * plan.metrics.ui_scale,
            _ => 36.0 * plan.metrics.ui_scale,
        }
    };
    icons::paint_toggle(
        window,
        cx,
        Icon::Play,
        Icon::Pause,
        Box4::new(pcx - play_d / 2.0, pcy - play_d / 2.0, play_d, play_d),
        chrome::text(0.98 * btn_alpha),
        play_feedback,
        plan.play_morph,
    );

    let skip_d = if plan.island.is_some() {
        18.0
    } else {
        match plan.mode {
            Mode::Mini => 22.0,
            Mode::Album => 24.0,
            Mode::Lyrics => 26.0 * plan.metrics.ui_scale,
            _ => 28.0 * plan.metrics.ui_scale,
        }
    };
    for (hot, rect, icon) in [
        (Hot::Prev, plan.chrome.prev, Icon::Prev),
        (Hot::Next, plan.chrome.next, Icon::Next),
    ] {
        let fb = feedback(hot);
        paint_btn_lens_alpha(window, plan, hot, btn_alpha);
        let (x, y) = rect.centre();
        icons::paint_elastic(window, cx, icon, Box4::new(x - skip_d / 2.0, y - skip_d / 2.0, skip_d, skip_d), chrome::text(0.90 * btn_alpha), fb);
    }

    if plan.control_pending {
        let p = plan.chrome.play;
        chrome::stroke_round(window, p.x + 1.0, p.y + 1.0, p.w - 2.0, p.h - 2.0, (p.w - 2.0) * 0.5, 1.0, chrome::text(0.35 * btn_alpha));
    }

    let more = plan.chrome.more;
    let aux_d = if plan.island.is_some() {
        18.0
    } else if plan.mode == Mode::Mini {
        21.0
    } else if matches!(plan.mode, Mode::Window | Mode::Lyrics) {
        24.0 * plan.metrics.ui_scale
    } else {
        24.0
    };
    if more.w > 0.0 && more.h > 0.0 {
        let (mx, my) = more.centre();
        let more_feedback = feedback(Hot::More);
        paint_btn_lens_alpha(window, plan, Hot::More, btn_alpha);
        icons::paint_elastic(
            window,
            cx,
            Icon::More,
            Box4::new(mx - aux_d * 0.5, my - aux_d * 0.5, aux_d, aux_d),
            chrome::text((0.68 + 0.27 * more_feedback.hover) * btn_alpha),
            more_feedback,
        );
    }

    if plan.mode != Mode::Mini {
        let volume = plan.chrome.volume;
        let (vx, vy) = volume.centre();
        let volume_feedback = feedback(Hot::Volume);
        paint_btn_lens_alpha(window, plan, Hot::Volume, btn_alpha);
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
                paint_btn_lens_alpha(window, plan, Hot::TranslateToggle, btn_alpha);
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
            paint_btn_lens_alpha(window, plan, Hot::LyricsToggle, btn_alpha);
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
    }
    chrome::set_light_theme(light_window);
}

pub(super) fn paint_window_chrome(
    window: &mut Window,
    cx: &mut App,
    plan: &Plan,
    win_radius: f32,
    fg_alpha: f32,
    cg_alpha: f32,
    feedback: impl Fn(Hot) -> Feedback,
) {
    let m = &plan.metrics;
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
        // Fixed stack array avoids per-frame heap allocation for window caption controls.
        let items = [
            (Hot::WindowPin, cap_pin, if plan.always_on_top { Icon::PinFilled } else { Icon::Pin }),
            (Hot::WindowMinimize, cap_min, Icon::Minimize),
            (Hot::WindowFullscreen, cap_fs, if plan.fullscreen { Icon::FullscreenExit } else { Icon::Fullscreen }),
            (Hot::WindowClose, cap_close, Icon::Close),
            (Hot::AlbumReturn, album_return_rect(), Icon::CoverCollapse),
        ];
        let count = if plan.mode == Mode::Album {
            // Soft top gradient scrim matching the bottom playback bar scrim for natural icon legibility.
            let scrim_h = 96.0_f32.min(m.win_h * 0.5);
            let top_r = win_radius.min(scrim_h * 0.5);
            window.paint_quad(gpui_kit::quad(
                gpui_kit::bounds(gpui_kit::point(px(0.0), px(0.0)), gpui_kit::size(px(m.win_w), px(scrim_h))),
                gpui_kit::Corners {
                    top_left: px(top_r),
                    top_right: px(top_r),
                    bottom_left: px(0.0),
                    bottom_right: px(0.0),
                },
                gpui_kit::linear_gradient(
                    180.0,
                    gpui_kit::linear_color_stop(Hsla::from(rgb(0x00_00_00)).opacity((0.48 * wca).clamp(0.0, 0.55)), 0.0),
                    gpui_kit::linear_color_stop(Hsla::from(rgb(0x00_00_00)).opacity(0.0), 1.0),
                ),
                gpui_kit::Edges::default(),
                Hsla::default(),
                gpui_kit::BorderStyle::Solid,
            ));
            5
        } else {
            4
        };
        for &(hot_key, box_r, icon) in &items[..count] {
            let fb = feedback(hot_key);
            paint_btn_lens_alpha(window, plan, hot_key, wca);
            let (bcx, bcy) = box_r.centre();
            let color = if hot_key == Hot::WindowPin && plan.always_on_top {
                chrome::accent_rgb(plan.display.accent_hex, (0.94 + 0.06 * fb.hover) * wca)
            } else {
                chrome::text((0.78 + 0.22 * fb.hover) * wca)
            };
            icons::paint_elastic(window, cx, icon, Box4::new(bcx - icon_d * 0.5, bcy - icon_d * 0.5, icon_d, icon_d), color, fb);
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
}
