//! Playbar, island card, transport buttons, fold bar, and window caption controls.

use super::super::*;

fn paint_btn_lens_alpha(window: &mut Window, plan: &Plan, target: Hot, alpha: f32) {
    if let Some((hot, panel, lens_box, bf)) = &plan.button_lens {
        if *hot == target {
            if let Some(g) = panel.glass {
                window.paint_custom_surface_with_scene(
                    gpui::Bounds {
                        origin: point(px(panel.rect.left as f32), px(panel.rect.top as f32)),
                        size: gpui::size(px(panel.rect.width as f32), px(panel.rect.height as f32)),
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
    cx: &mut App,
    plan: &Plan,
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
            let cap_r = ir.h * 0.5;
            if let Some(gp) = &plan.island_glass_panel {
                if let Some(g) = gp.glass {
                    crate::player::ui_v2::paint_overlay_glass(window, ir, g);
                }
            } else {
                crate::player::ui_v2::paint_embedded_dwm_card(
                    window,
                    ir,
                    cap_r,
                    oly_ui::glass::GlassRole::Popover,
                    plan.display.theme_mode.overlay_mode().to_ui(),
                    ia,
                );
                chrome::stroke_round(window, ir.x, ir.y, ir.w, ir.h, cap_r, 0.85, chrome::text(0.13 * ia));
            }
            let has_thumb = plan.cover.is_some();
            if let Some(still) = plan.cover {
                let thumb_box = Box4::new(ir.x + 10.0, ir.y + 9.0, 38.0, 38.0);
                let thumb = gpui::Bounds {
                    origin: point(px(thumb_box.x), px(thumb_box.y)),
                    size: gpui::size(px(thumb_box.w), px(thumb_box.h)),
                };
                window.paint_custom_surface_rounded(thumb, px(12.0), still);
                let restore_h = feedback(Hot::IslandCoverRestore).hover.clamp(0.0, 1.0);
                if restore_h > 0.01 {
                    chrome::fill_round(
                        window,
                        thumb_box.x,
                        thumb_box.y,
                        thumb_box.w,
                        thumb_box.h,
                        12.0,
                        Hsla::from(rgb(0x00_00_00)).opacity(0.52 * restore_h * ia),
                    );
                    let (tcx, tcy) = thumb_box.centre();
                    icons::paint(
                        window,
                        cx,
                        Icon::CoverExpand,
                        Box4::new(tcx - 8.5, tcy - 8.5, 17.0, 17.0),
                        Hsla::from(rgb(0xFF_FF_FF)).opacity(0.95 * restore_h * ia),
                    );
                }
                chrome::stroke_round(
                    window,
                    thumb_box.x,
                    thumb_box.y,
                    thumb_box.w,
                    thumb_box.h,
                    12.0,
                    0.75,
                    chrome::text(0.14 * ia),
                );
            }
            // Zone 2 (top): single-line "Title · Artist" fitted cleanly above the 5px scrub rail.
            let center_x = if has_thumb { ir.x + 58.0 } else { ir.x + 22.0 };
            let center_right = (plan.chrome.prev.x - 14.0).max(center_x + 40.0);
            let meta_w = (center_right - center_x).max(40.0);
            let meta_cy = ir.y + 18.5;
            let artist = plan.track_artist.trim();
            if artist.is_empty() {
                chrome::paint_text_fitted_vcentred(
                    window,
                    &plan.track_title,
                    center_x,
                    meta_cy,
                    meta_w,
                    12.5,
                    620.0,
                    chrome::text(0.95 * ia),
                );
            } else {
                let title_full_w = chrome::measure(window, &plan.track_title, 12.5, 620.0).0;
                let sep = " · ";
                let sep_w = chrome::measure(window, sep, 11.5, 500.0).0;
                let artist_full_w = chrome::measure(window, artist, 11.5, 450.0).0;
                let (title_budget, draw_artist) = if title_full_w + sep_w + artist_full_w <= meta_w {
                    (title_full_w + 1.0, true)
                } else if meta_w >= 110.0 {
                    ((meta_w * 0.64).min(title_full_w + 1.0), true)
                } else {
                    (meta_w, false)
                };
                chrome::paint_text_fitted_vcentred(
                    window,
                    &plan.track_title,
                    center_x,
                    meta_cy,
                    title_budget,
                    12.5,
                    620.0,
                    chrome::text(0.95 * ia),
                );
                if draw_artist {
                    let used_title_w = title_full_w.min(title_budget);
                    let rem_w = meta_w - used_title_w - sep_w;
                    if rem_w >= 24.0 {
                        chrome::paint_text_vcentred(
                            window,
                            sep,
                            center_x + used_title_w,
                            meta_cy,
                            11.5,
                            500.0,
                            chrome::text(0.36 * ia),
                        );
                        chrome::paint_text_fitted_vcentred(
                            window,
                            artist,
                            center_x + used_title_w + sep_w,
                            meta_cy,
                            rem_w,
                            11.5,
                            450.0,
                            chrome::text(0.58 * ia),
                        );
                    }
                }
            }
            // Subtle vertical hairline separating transport controls from utility controls.
            if plan.chrome.translate_toggle.w > 0.0 {
                chrome::fill_round(
                    window,
                    plan.chrome.translate_toggle.x - 7.5,
                    ir.y + 19.0,
                    0.85,
                    18.0,
                    0.4,
                    chrome::text(0.11 * ia),
                );
            }
        }
        chrome::set_light_theme(false);
    }

    let show_bottom_progress = plan.display.show_progress
        && plan.chrome_visible
        && compact_cg_alpha > 0.005
        && (plan.mode != Mode::Window || cover_vis > 0.01 || plan.island.is_some());
    let island_light = plan.island.is_some() && light_panel;
    let stage_bottom_light = plan.mode == Mode::Window
        && plan.island.is_none()
        && plan.stage_polarity.bottom_light_t > 0.5;
    if show_bottom_progress {
        chrome::set_light_theme(island_light || stage_bottom_light);
        let progress = plan.chrome.progress;
        let fraction = plan.display_progress_frac.clamp(0.0, 1.0);
        let window_ctrl_alpha = crate::player::transition::quintic(plan.window_chrome_alpha.clamp(0.0, 1.0));
        let is_idle = plan.duration_ms <= 0.0
            && plan.track_artist.trim().is_empty()
            && (plan.track_title.trim().is_empty() || plan.track_title == "未在播放");
        let bar_alpha = if let Some((_, ia)) = plan.island {
            (ia * cg_alpha).clamp(0.0, 1.0)
        } else if plan.mode == Mode::Window {
            (cover_alpha * window_ctrl_alpha).clamp(0.0, 1.0)
        } else {
            compact_cg_alpha
        };
        if bar_alpha > 0.005 {
            chrome::progress_rail_interactive_alpha(
                window,
                progress,
                fraction,
                feedback(Hot::Progress),
                bar_alpha * if is_idle { 0.65 } else { 1.0 },
            );
            if let Some((ref label, anchor, ta)) = plan.seek_preview_tip {
                let time_sample = if plan.duration_ms >= 3_600_000.0 { "8:88:88" } else { "88:88" };
                chrome::with_theme_mode(plan.display.theme_mode.overlay_mode().to_ui(), || {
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
            let pos_sec = (plan.position_ms.max(0.0) / 1000.0).floor() as i64;
            let rem_ms = (plan.duration_ms - plan.position_ms).max(0.0);
            let rem_sec = (rem_ms / 1000.0).floor() as i64;
            thread_local! {
                static TIME_CACHE: std::cell::RefCell<((i64, i64), String, String)> =
                    const { std::cell::RefCell::new(((-1, -1), String::new(), String::new())) };
            }
            if let Some((ir, _)) = plan.island {
                let center_x = if plan.cover.is_some() { ir.x + 58.0 } else { ir.x + 22.0 };
                if progress.x - center_x >= 28.0 {
                    let time_alpha = (if is_idle { 0.34 } else { 0.54 }) * bar_alpha;
                    let rail_cy = progress.centre().1;
                    TIME_CACHE.with(|cell| {
                        let mut cache = cell.borrow_mut();
                        if cache.0 != (pos_sec, rem_sec) {
                            cache.0 = (pos_sec, rem_sec);
                            cache.1 = chrome::clock_text(plan.position_ms);
                            cache.2.clear();
                            cache.2.push('-');
                            cache.2.push_str(&chrome::clock_text(rem_ms));
                        }
                        let elapsed = &cache.1;
                        let remaining = &cache.2;
                        let elapsed_w = chrome::measure(window, elapsed, 10.0, 500.0).0;
                        chrome::paint_text_vcentred(
                            window,
                            elapsed,
                            (progress.x - 6.0 - elapsed_w).max(center_x),
                            rail_cy,
                            10.0,
                            500.0,
                            chrome::text(time_alpha),
                        );
                        chrome::paint_text_vcentred(
                            window,
                            remaining,
                            progress.right() + 6.0,
                            rail_cy,
                            10.0,
                            500.0,
                            chrome::text(time_alpha),
                        );
                    });
                }
            } else {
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
                let time_alpha = if is_idle {
                    0.38
                } else if plan.mode == Mode::Album || plan.mode == Mode::Lyrics {
                    0.68
                } else {
                    0.54
                } * bar_alpha;
                TIME_CACHE.with(|cell| {
                    let mut cache = cell.borrow_mut();
                    if cache.0 != (pos_sec, rem_sec) {
                        cache.0 = (pos_sec, rem_sec);
                        cache.1 = chrome::clock_text(plan.position_ms);
                        cache.2.clear();
                        cache.2.push('-');
                        cache.2.push_str(&chrome::clock_text(rem_ms));
                    }
                    let elapsed = &cache.1;
                    let remaining = &cache.2;
                    let (elapsed_w, _) = chrome::measure(window, elapsed, time_size, 400.0);
                    chrome::paint_text(
                        window,
                        elapsed,
                        if compact { m.progress.x } else { progress.x },
                        time_top,
                        time_size,
                        400.0,
                        chrome::text(time_alpha),
                    );
                    let (remaining_w, _) = chrome::measure(window, remaining, time_size, 400.0);
                    let avail_w = if compact { m.progress.w } else { progress.w };
                    if avail_w >= elapsed_w + remaining_w + 12.0 {
                        chrome::paint_text(
                            window,
                            remaining,
                            if compact { m.progress.right() - remaining_w } else { progress.x + progress.w - remaining_w },
                            time_top,
                            time_size,
                            400.0,
                            chrome::text(time_alpha),
                        );
                    }
                });
            }
        }
        chrome::set_light_theme(false);
    }

    // The scrollbar stays a thin hairline at rest and thickens into a liquid capsule while held.
    if cg_alpha > 0.005 {
        if let Some(panel) = &plan.scroll_glass {
            if let Some(g) = panel.glass {
                window.paint_custom_surface_with_scene(
                    gpui::Bounds {
                        origin: point(px(panel.rect.left as f32), px(panel.rect.top as f32)),
                        size: gpui::size(px(panel.rect.width as f32), px(panel.rect.height as f32)),
                    },
                    g.surface,
                    g.snapshot,
                    g.hook,
                );
            }
        }
        if let Some((line, alpha)) = plan.scroll_line {
            let scroll_light = if plan.mode == Mode::Window {
                plan.stage_polarity.lyrics_light_t
            } else {
                0.0
            };
            chrome::with_theme_blend(scroll_light, false, || {
                chrome::fill_round(window, line.x, line.y, line.w, line.h, line.w * 0.5, chrome::text(alpha * cg_alpha));
            });
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_transport(
    window: &mut Window,
    cx: &mut App,
    plan: &Plan,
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
    let island_light = plan.island.is_some() && light_panel;
    let stage_bottom_light = plan.mode == Mode::Window
        && plan.island.is_none()
        && plan.stage_polarity.bottom_light_t > 0.5;
    chrome::set_light_theme(island_light || stage_bottom_light);
    let is_idle = plan.duration_ms <= 0.0
        && plan.track_artist.trim().is_empty()
        && (plan.track_title.trim().is_empty() || plan.track_title == "未在播放");
    let transport_dim = if is_idle { 0.42 } else { 1.0 };

    let play = plan.chrome.play;
    let (pcx, pcy) = play.centre();
    let play_feedback = feedback(Hot::Play);
    if plan.island.is_some() {
        crate::player::ui_v2::more_menu::paint_liquid_bubble_shell(
            window,
            play,
            play_feedback,
            false,
            false,
            light_panel,
            plan.display.accent_hex,
            btn_alpha,
        );
    }
    paint_btn_lens_alpha(window, plan, Hot::Play, btn_alpha);
    let (play_base_d, play_scale) = if plan.island.is_some() {
        (20.0, 1.0)
    } else {
        match plan.mode {
            Mode::Mini => (28.0, 1.0),
            Mode::Album => (32.0, 1.0),
            Mode::Lyrics => {
                let pm = plan.portrait_morph.clamp(0.0, 1.0);
                let s = plan.metrics.ui_scale;
                if pm <= 0.005 {
                    (48.0 * s, 1.0)
                } else if pm >= 0.995 {
                    (34.0 * s, 1.0)
                } else {
                    let cur = (48.0 + (34.0 - 48.0) * pm) * s;
                    (48.0 * s, cur / (48.0 * s))
                }
            }
            _ => (36.0 * plan.metrics.ui_scale, 1.0),
        }
    };
    icons::paint_toggle_scaled(
        window,
        cx,
        Icon::Play,
        Icon::Pause,
        Box4::new(
            pcx - play_base_d / 2.0,
            pcy - play_base_d / 2.0,
            play_base_d,
            play_base_d,
        ),
        play_scale,
        chrome::text(0.98 * btn_alpha * transport_dim),
        play_feedback,
        plan.play_morph,
    );

    let (skip_base_d, skip_scale) = if plan.island.is_some() {
        (16.5, 1.0)
    } else {
        match plan.mode {
            Mode::Mini => (22.0, 1.0),
            Mode::Album => (24.0, 1.0),
            Mode::Lyrics => {
                let pm = plan.portrait_morph.clamp(0.0, 1.0);
                let s = plan.metrics.ui_scale;
                if pm <= 0.005 {
                    (38.0 * s, 1.0)
                } else if pm >= 0.995 {
                    (26.0 * s, 1.0)
                } else {
                    let cur = (38.0 + (26.0 - 38.0) * pm) * s;
                    (38.0 * s, cur / (38.0 * s))
                }
            }
            _ => (28.0 * plan.metrics.ui_scale, 1.0),
        }
    };
    for (hot, rect, icon) in [
        (Hot::Prev, plan.chrome.prev, Icon::Prev),
        (Hot::Next, plan.chrome.next, Icon::Next),
    ] {
        let fb = feedback(hot);
        if plan.island.is_some() {
            crate::player::ui_v2::more_menu::paint_liquid_bubble_shell(
                window,
                rect,
                fb,
                false,
                false,
                light_panel,
                plan.display.accent_hex,
                btn_alpha,
            );
        }
        paint_btn_lens_alpha(window, plan, hot, btn_alpha);
        let (x, y) = rect.centre();
        icons::paint_elastic_scaled(
            window,
            cx,
            icon,
            Box4::new(
                x - skip_base_d / 2.0,
                y - skip_base_d / 2.0,
                skip_base_d,
                skip_base_d,
            ),
            skip_scale,
            chrome::text(0.90 * btn_alpha * transport_dim),
            fb,
        );
    }

    if plan.control_pending {
        let p = plan.chrome.play;
        chrome::stroke_round(window, p.x + 1.0, p.y + 1.0, p.w - 2.0, p.h - 2.0, (p.w - 2.0) * 0.5, 1.0, chrome::text(0.35 * btn_alpha));
    }

    let more = plan.chrome.more;
    let (aux_base_d, aux_scale) = if plan.island.is_some() {
        (16.5, 1.0)
    } else if plan.mode == Mode::Mini {
        (21.0, 1.0)
    } else if plan.mode == Mode::Lyrics {
        let pm = plan.portrait_morph.clamp(0.0, 1.0);
        let s = plan.metrics.ui_scale;
        if pm <= 0.005 {
            (22.0 * s, 1.0)
        } else if pm >= 0.995 {
            (24.0 * s, 1.0)
        } else {
            let cur = (22.0 + (24.0 - 22.0) * pm) * s;
            (24.0 * s, cur / (24.0 * s))
        }
    } else if plan.mode == Mode::Window {
        (24.0 * plan.metrics.ui_scale, 1.0)
    } else {
        (24.0, 1.0)
    };
    if more.w > 0.0 && more.h > 0.0 {
        let (mx, my) = more.centre();
        let more_feedback = feedback(Hot::More);
        if plan.island.is_some() {
            crate::player::ui_v2::more_menu::paint_liquid_bubble_shell(
                window,
                more,
                more_feedback,
                plan.more_dock_expand > 0.3,
                false,
                light_panel,
                plan.display.accent_hex,
                btn_alpha,
            );
        }
        paint_btn_lens_alpha(window, plan, Hot::More, btn_alpha);
        let more_col = if plan.more_dock_expand > 0.3 {
            chrome::accent_rgb(plan.display.accent_hex, (0.90 + 0.10 * more_feedback.hover) * btn_alpha)
        } else {
            chrome::text((0.68 + 0.27 * more_feedback.hover) * btn_alpha)
        };
        icons::paint_elastic_scaled(
            window,
            cx,
            Icon::More,
            Box4::new(
                mx - aux_base_d * 0.5,
                my - aux_base_d * 0.5,
                aux_base_d,
                aux_base_d,
            ),
            aux_scale,
            more_col,
            more_feedback,
        );
    }

    if plan.mode != Mode::Mini {
        let volume = plan.chrome.volume;
        let (vx, vy) = volume.centre();
        let volume_feedback = feedback(Hot::Volume);
        if plan.island.is_some() {
            crate::player::ui_v2::more_menu::paint_liquid_bubble_shell(
                window,
                volume,
                volume_feedback,
                false,
                false,
                light_panel,
                plan.display.accent_hex,
                btn_alpha,
            );
        }
        paint_btn_lens_alpha(window, plan, Hot::Volume, btn_alpha);
        icons::paint_elastic_scaled(
            window,
            cx,
            Icon::Volume,
            Box4::new(
                vx - aux_base_d * 0.5,
                vy - aux_base_d * 0.5,
                aux_base_d,
                aux_base_d,
            ),
            aux_scale,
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
                if plan.island.is_some() {
                    crate::player::ui_v2::more_menu::paint_liquid_bubble_shell(
                        window,
                        trans_btn,
                        tf,
                        plan.translation,
                        false,
                        light_panel,
                        plan.display.accent_hex,
                        btn_alpha,
                    );
                }
                paint_btn_lens_alpha(window, plan, Hot::TranslateToggle, btn_alpha);
            }
            let icon_color = if !plan.has_translation {
                chrome::text(0.24 * btn_alpha)
            } else if plan.translation {
                chrome::text((0.95 + 0.05 * tf.hover) * btn_alpha)
            } else {
                chrome::text((0.38 + 0.22 * tf.hover) * btn_alpha)
            };
            icons::paint_elastic_scaled(
                window,
                cx,
                if plan.has_translation && plan.translation { Icon::TranslateOn } else { Icon::TranslateOff },
                Box4::new(tx - aux_base_d * 0.5, ty - aux_base_d * 0.5, aux_base_d, aux_base_d),
                aux_scale,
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
            icons::paint_elastic_scaled(
                window,
                cx,
                Icon::Lyrics,
                Box4::new(lx - aux_base_d * 0.5, ly - aux_base_d * 0.5, aux_base_d, aux_base_d),
                aux_scale,
                icon_color,
                lf,
            );
        }
    }
    chrome::set_light_theme(false);
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_window_chrome(
    window: &mut Window,
    cx: &mut App,
    plan: &Plan,
    light_panel: bool,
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

    if let Some(g) = plan.cover_quick_pill {
        let pa = (crate::player::transition::quintic(plan.cover_pill_alpha.clamp(0.0, 1.0))
            * fg_alpha)
            .clamp(0.0, 1.0);
        if pa > 0.01 {
            chrome::set_light_theme(light_panel);
            let pill = g.pill;
            let pr = pill.h * 0.5;
            let has_cover_glass = plan.cover_bar_glass.as_ref().and_then(|gp| gp.glass).is_some();
            if let Some(glass) = plan.cover_bar_glass.as_ref().and_then(|gp| gp.glass) {
                crate::player::ui_v2::paint_overlay_glass(window, pill, glass);
            } else {
                crate::player::ui_v2::paint_embedded_dwm_card(
                    window,
                    pill,
                    pr,
                    oly_ui::glass::GlassRole::Popover,
                    plan.display.theme_mode.overlay_mode().to_ui(),
                    pa,
                );
            }
            if !has_cover_glass {
                chrome::stroke_round(
                    window,
                    pill.x,
                    pill.y,
                    pill.w,
                    pill.h,
                    pr,
                    0.85,
                    chrome::text(0.16 * pa),
                );
            }
            chrome::paint_segmented_well(window, g.seg_well, g.seg_well.h * 0.5, pa);
            let rest_alpha = if let Some((lens_r, swell, _)) = &plan.cover_bar_lens {
                let (ra, _) = chrome::segmented_crossfade(*swell);
                chrome::paint_segmented_rest_pill(
                    window,
                    *lens_r,
                    lens_r.h * 0.5,
                    plan.display.accent_hex,
                    ra,
                    pa,
                );
                ra
            } else {
                1.0
            };
            let active_slot = plan.cover_bar_active as usize;
            for i in 0..g.seg_count {
                let r = g.seg_rects[i];
                let fb = feedback(Hot::CoverQuickSeg(i as u8));
                let selected = i == active_slot;
                if !selected && fb.hover > 0.01 {
                    chrome::fill_round(
                        window,
                        r.x + 1.5,
                        r.y + 1.5,
                        (r.w - 3.0).max(4.0),
                        (r.h - 3.0).max(4.0),
                        ((r.h - 3.0) * 0.5).max(2.0),
                        chrome::text(0.08 * fb.hover * pa),
                    );
                }
                let col = if selected {
                    chrome::segmented_active_text_blended(
                        plan.display.accent_hex,
                        rest_alpha,
                        0.98 * pa,
                    )
                } else {
                    chrome::text((0.68 + 0.24 * fb.hover) * pa)
                };
                chrome::paint_text_box_centred(
                    window,
                    COVER_BAR_LABELS[i],
                    r,
                    13.0,
                    if selected { 620.0 } else { 500.0 },
                    col,
                );
            }
            if let Some((lens_r, swell, ref lens_glass)) = plan.cover_bar_lens {
                if swell > 0.005 {
                    let active_fb = feedback(Hot::CoverQuickSeg(active_slot.min(2) as u8));
                    if let Some(gp) = lens_glass {
                        if let Some(glass) = gp.glass {
                            window.paint_custom_surface_with_scene(
                                gpui::Bounds {
                                    origin: point(px(gp.rect.left as f32), px(gp.rect.top as f32)),
                                    size: gpui::size(
                                        px(gp.rect.width as f32),
                                        px(gp.rect.height as f32),
                                    ),
                                },
                                glass.surface,
                                glass.snapshot,
                                glass.hook,
                            );
                        }
                    } else {
                        chrome::paint_segmented_lens(
                            window,
                            lens_r,
                            lens_r.h * 0.5,
                            swell,
                            active_fb,
                            pa,
                        );
                    }
                }
            }
            let div_y = pill.y + (pill.h - 16.0) * 0.5;
            chrome::fill_round(window, g.div_x, div_y, 0.85, 16.0, 0.4, chrome::text(0.16 * pa));

            let m_fb = feedback(Hot::CoverQuickMotion);
            let m_on = plan.display.motion_cover;
            let motion_r = g.motion;
            paint_btn_lens_alpha(window, plan, Hot::CoverQuickMotion, pa);
            crate::player::ui_v2::more_menu::paint_liquid_bubble_shell(
                window,
                motion_r,
                m_fb,
                m_on,
                false,
                light_panel,
                plan.display.accent_hex,
                pa,
            );
            let m_col = if m_on {
                if light_panel {
                    chrome::accent_rgb(plan.display.accent_hex, 0.96 * pa)
                } else {
                    Hsla::from(rgb(0xFF_FF_FF)).opacity(0.96 * pa)
                }
            } else {
                chrome::text((0.68 + 0.24 * m_fb.hover) * pa)
            };
            let m_dx = m_fb.pull[0] * 0.35;
            let m_dy = m_fb.pull[1] * 0.35;
            chrome::paint_text_box_centred(
                window,
                "动态",
                Box4::new(motion_r.x + m_dx, motion_r.y + m_dy, motion_r.w, motion_r.h),
                13.0,
                if m_on { 600.0 } else { 500.0 },
                m_col,
            );
            chrome::set_light_theme(false);
        }
    }

    let compact = matches!(plan.mode, Mode::Mini | Mode::Album | Mode::Lyrics);
    if !plan.settings_only && plan.window_controls_alpha > 0.01 {
        let wca = (plan.window_controls_alpha * fg_alpha).clamp(0.0, 1.0);
        let mb = plan.mode_bar;
        let (_, [cap_pin, cap_min, cap_fs, cap_close]) = window_caption_rects(m.win_w, compact);
        let icon_d = if compact { 11.5 } else { 14.0 };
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
            window.paint_quad(gpui::quad(
                gpui::bounds(gpui::point(px(0.0), px(0.0)), gpui::size(px(m.win_w), px(scrim_h))),
                gpui::Corners {
                    top_left: px(top_r),
                    top_right: px(top_r),
                    bottom_left: px(0.0),
                    bottom_right: px(0.0),
                },
                gpui::linear_gradient(
                    180.0,
                    gpui::linear_color_stop(Hsla::from(rgb(0x00_00_00)).opacity((0.48 * wca).clamp(0.0, 0.55)), 0.0),
                    gpui::linear_color_stop(Hsla::from(rgb(0x00_00_00)).opacity(0.0), 1.0),
                ),
                gpui::Edges::default(),
                Hsla::default(),
                gpui::BorderStyle::Solid,
            ));
            5
        } else {
            4
        };
        let stage_top_right_light =
            plan.mode == Mode::Window && plan.stage_polarity.top_right_light_t > 0.5;
        chrome::set_light_theme(stage_top_right_light);
        for &(hot_key, box_r, icon) in &items[..count] {
            let item_a = if hot_key == Hot::AlbumReturn {
                wca * (1.0 - mb.expand).clamp(0.0, 1.0)
            } else {
                wca
            };
            if item_a <= 0.01 {
                continue;
            }
            let fb = feedback(hot_key);
            paint_btn_lens_alpha(window, plan, hot_key, item_a);
            let (bcx, bcy) = box_r.centre();
            let color = if hot_key == Hot::WindowPin && plan.always_on_top {
                chrome::accent_rgb(plan.display.accent_hex, (0.94 + 0.06 * fb.hover) * item_a)
            } else {
                chrome::text((0.78 + 0.22 * fb.hover) * item_a)
            };
            icons::paint_elastic(window, cx, icon, Box4::new(bcx - icon_d * 0.5, bcy - icon_d * 0.5, icon_d, icon_d), color, fb);
        }
        chrome::set_light_theme(false);

        // Top-right Window Mode Switcher: single icon at rest, expands strictly leftward
        // into a theme-aware floating glass capsule with a SegmentedLens 3-mode selector.
        if mb.expand > 0.01 {
            chrome::set_light_theme(light_panel);
            let bar_a = (wca * (mb.expand * 1.8).clamp(0.0, 1.0)).clamp(0.0, 1.0);
            let br = mb.bar.h * 0.5;
            let has_mode_glass = plan.mode_bar_glass.as_ref().and_then(|gp| gp.glass).is_some();
            if let Some(glass) = plan.mode_bar_glass.as_ref().and_then(|gp| gp.glass) {
                crate::player::ui_v2::paint_overlay_glass(window, mb.bar, glass);
            } else {
                crate::player::ui_v2::paint_embedded_dwm_card(
                    window,
                    mb.bar,
                    br,
                    oly_ui::glass::GlassRole::Popover,
                    plan.display.theme_mode.overlay_mode().to_ui(),
                    bar_a,
                );
            }
            if !has_mode_glass {
                chrome::stroke_round(
                    window,
                    mb.bar.x,
                    mb.bar.y,
                    mb.bar.w,
                    mb.bar.h,
                    br,
                    0.85,
                    chrome::text(0.16 * bar_a),
                );
            }
            let inner_a = (wca * ((mb.expand - 0.14) / 0.86).clamp(0.0, 1.0)).clamp(0.0, 1.0);
            if inner_a > 0.01 {
                let paint_inner = |window: &mut Window| {
                    chrome::paint_segmented_well(window, mb.seg_well, mb.seg_well.h * 0.5, inner_a);
                    let rest_alpha = if let Some((lens_r, swell, _)) = &plan.mode_bar_lens {
                        let (ra, _) = chrome::segmented_crossfade(*swell);
                        chrome::paint_segmented_rest_pill(
                            window,
                            *lens_r,
                            lens_r.h * 0.5,
                            plan.display.accent_hex,
                            ra,
                            inner_a,
                        );
                        ra
                    } else {
                        1.0
                    };
                    let font_sz = if mb.narrow { 11.5 } else { 13.0 };
                    for (i, &label) in MODE_BAR_LABELS.iter().enumerate() {
                        let r = mb.mode_rects[i];
                        let selected = plan.active_mode == Some(i as u8);
                        let fb = feedback(Hot::WindowModeItem(i as u8));
                        if !selected && fb.hover > 0.01 {
                            chrome::fill_round(
                                window,
                                r.x + 1.5,
                                r.y + 1.5,
                                (r.w - 3.0).max(4.0),
                                (r.h - 3.0).max(4.0),
                                ((r.h - 3.0) * 0.5).max(2.0),
                                chrome::text(0.08 * fb.hover * inner_a),
                            );
                        }
                        let col = if selected {
                            chrome::segmented_active_text_blended(
                                plan.display.accent_hex,
                                rest_alpha,
                                0.98 * inner_a,
                            )
                        } else {
                            chrome::text((0.68 + 0.24 * fb.hover) * inner_a)
                        };
                        chrome::paint_text_box_centred(
                            window,
                            label,
                            r,
                            font_sz,
                            if selected { 600.0 } else { 500.0 },
                            col,
                        );
                    }
                    if let Some((lens_r, swell, ref lens_glass)) = plan.mode_bar_lens {
                        if swell > 0.005 {
                            let active_fb = plan
                                .active_mode
                                .map(|k| feedback(Hot::WindowModeItem(k)))
                                .unwrap_or_default();
                            if let Some(gp) = lens_glass {
                                if let Some(glass) = gp.glass {
                                    window.paint_custom_surface_with_scene(
                                        gpui::Bounds {
                                            origin: point(
                                                px(gp.rect.left as f32),
                                                px(gp.rect.top as f32),
                                            ),
                                            size: gpui::size(
                                                px(gp.rect.width as f32),
                                                px(gp.rect.height as f32),
                                            ),
                                        },
                                        glass.surface,
                                        glass.snapshot,
                                        glass.hook,
                                    );
                                }
                            } else {
                                chrome::paint_segmented_lens(
                                    window,
                                    lens_r,
                                    lens_r.h * 0.5,
                                    swell,
                                    active_fb,
                                    inner_a,
                                );
                            }
                        }
                    }
                    chrome::fill_round(
                        window,
                        mb.divider_x,
                        mb.bar.y + (mb.bar.h - 16.0) * 0.5,
                        0.85,
                        16.0,
                        0.4,
                        chrome::text(0.16 * inner_a),
                    );
                    for (hot_k, r, icon, label, active) in [
                        (Hot::WindowModeDesktop, mb.desktop, Icon::DesktopLyrics, "桌词", plan.desktop_lyrics_active),
                        (Hot::WindowModeWallpaper, mb.wallpaper, Icon::Wallpaper, "壁纸", plan.wallpaper_mode),
                    ] {
                        let fb = feedback(hot_k);
                        paint_btn_lens_alpha(window, plan, hot_k, inner_a);
                        crate::player::ui_v2::more_menu::paint_liquid_bubble_shell(
                            window,
                            r,
                            fb,
                            active,
                            false,
                            light_panel,
                            plan.display.accent_hex,
                            inner_a,
                        );
                        let dx = fb.pull[0] * 0.35;
                        let dy = fb.pull[1] * 0.35;
                        if mb.narrow {
                            let (icx, icy) = r.centre();
                            let col = if active {
                                chrome::accent_rgb(plan.display.accent_hex, 0.96 * inner_a)
                            } else {
                                chrome::text((0.72 + 0.24 * fb.hover) * inner_a)
                            };
                            icons::paint_elastic(
                                window,
                                cx,
                                icon,
                                Box4::new(icx - 7.5, icy - 7.5, 15.0, 15.0),
                                col,
                                fb,
                            );
                        } else {
                            let col = if active {
                                if light_panel {
                                    chrome::accent_rgb(plan.display.accent_hex, 0.96 * inner_a)
                                } else {
                                    Hsla::from(rgb(0xFF_FF_FF)).opacity(0.96 * inner_a)
                                }
                            } else {
                                chrome::text((0.72 + 0.24 * fb.hover) * inner_a)
                            };
                            chrome::paint_text_box_centred(
                                window,
                                label,
                                Box4::new(r.x + dx, r.y + dy, r.w, r.h),
                                12.5,
                                if active { 600.0 } else { 500.0 },
                                col,
                            );
                        }
                    }
                };
                if mb.expand < 0.98 {
                    let clip_mask = gpui::ContentMask {
                        bounds: gpui::bounds(
                            point(px(mb.bar.x + 2.0), px(mb.bar.y)),
                            size(px((mb.bar.w - 4.0).max(1.0)), px(mb.bar.h)),
                        ),
                    };
                    window.with_content_mask(Some(clip_mask), paint_inner);
                } else {
                    paint_inner(window);
                }
            }
            let tog_fb = feedback(Hot::WindowModeToggle);
            paint_btn_lens_alpha(window, plan, Hot::WindowModeToggle, wca);
            crate::player::ui_v2::more_menu::paint_liquid_bubble_shell(
                window,
                mb.toggle,
                tog_fb,
                false,
                false,
                light_panel,
                plan.display.accent_hex,
                wca,
            );
            let (tcx, tcy) = mb.toggle.centre();
            let tog_col = if mb.expand > 0.4 {
                chrome::accent_rgb(plan.display.accent_hex, (0.92 + 0.08 * tog_fb.hover) * wca)
            } else {
                chrome::text((0.78 + 0.22 * tog_fb.hover) * wca)
            };
            icons::paint_elastic(
                window,
                cx,
                Icon::WindowLayout,
                Box4::new(tcx - icon_d * 0.5, tcy - icon_d * 0.5, icon_d, icon_d),
                tog_col,
                tog_fb,
            );
            chrome::set_light_theme(false);
        } else {
            let tog_fb = feedback(Hot::WindowModeToggle);
            paint_btn_lens_alpha(window, plan, Hot::WindowModeToggle, wca);
            let (tcx, tcy) = mb.toggle.centre();
            let tog_col = chrome::text((0.78 + 0.22 * tog_fb.hover) * wca);
            icons::paint_elastic(
                window,
                cx,
                Icon::WindowLayout,
                Box4::new(tcx - icon_d * 0.5, tcy - icon_d * 0.5, icon_d, icon_d),
                tog_col,
                tog_fb,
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
}
