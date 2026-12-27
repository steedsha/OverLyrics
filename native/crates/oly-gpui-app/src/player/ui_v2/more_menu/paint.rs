//! Composite GPUI painters for the main More Dock and Compact Search capsules.

use gpui::{bounds, point, px, rgb, size, App, ContentMask, Hsla, Window};
use oly_ui::chrome;
use oly_ui::geometry::Box4;
use oly_ui::interaction::Feedback;

use crate::player::icons::{self, Icon};
use crate::player::view::PickerEntry;
use super::{
    COMPACT_SEARCH_ROW_H, CompactSearchLayout, MoreDockPage, MoreDockPaintProps, MoreDockTarget,
};
use super::primitives::{
    entry_brand_visual, format_sync_short, paint_brand_app_icon, paint_icon_corner_badges,
    paint_liquid_bubble_shell,
};

pub(in crate::player) fn paint_more_dock(
    window: &mut Window,
    cx: &App,
    props: &MoreDockPaintProps<'_>,
    mut feedback: impl FnMut(MoreDockTarget) -> Feedback,
) {
    let l = props.layout;
    let a = props.content_alpha.clamp(0.0, 1.0);
    if a <= 0.01 {
        return;
    }
    let mut paint_body = |window: &mut Window| {
        let anchor_is_close = l.page == MoreDockPage::Root;
        let ab = l.close_or_back;
        let af = feedback(if anchor_is_close {
            MoreDockTarget::Close
        } else {
            MoreDockTarget::Back
        });
        paint_liquid_bubble_shell(
            window,
            ab,
            af,
            false,
            false,
            props.light_panel,
            props.accent_hex,
            a,
        );
        let (acx, acy) = ab.centre();
        let a_sz = if anchor_is_close { 13.0 } else { 15.0 };
        icons::paint_elastic(
            window,
            cx,
            if anchor_is_close {
                Icon::Close
            } else if l.expand_right {
                Icon::ArrowLeft
            } else {
                Icon::ChevronRight
            },
            Box4::new(acx - a_sz * 0.5, acy - a_sz * 0.5, a_sz, a_sz),
            chrome::text((0.56 + 0.36 * af.hover) * a),
            af,
        );
        chrome::fill_round(
            window,
            l.anchor_div_x,
            l.bar.y + (l.bar.h - 18.0) * 0.5,
            0.85,
            18.0,
            0.4,
            chrome::text(0.09 * a),
        );

        match l.page {
            MoreDockPage::Root => {
                let sync_short = format_sync_short(props.sync_offset_ms);
                for &(id, r) in &l.root_items {
                    let fb = feedback(MoreDockTarget::RootItem(id));
                    let (icon, label, active, disabled, media_dot): (
                        Icon,
                        &str,
                        bool,
                        bool,
                        Option<u32>,
                    ) = match id {
                        0 => (
                            Icon::Sync,
                            sync_short.as_str(),
                            props.sync_offset_ms != 0,
                            !props.sync_enabled,
                            None,
                        ),
                        1 => (Icon::Lyrics, "歌词", false, false, None),
                        2 => (
                            Icon::MediaDevices,
                            "媒体",
                            props.media_pinned,
                            false,
                            Some(if props.media_pinned {
                                props.accent_hex
                            } else {
                                0x22_C5_5E
                            }),
                        ),
                        _ => (Icon::Settings, "设置", false, false, None),
                    };
                    let item_a = if disabled { a * 0.38 } else { a };
                    if !disabled {
                        paint_liquid_bubble_shell(
                            window,
                            r,
                            fb,
                            active,
                            false,
                            props.light_panel,
                            props.accent_hex,
                            item_a,
                        );
                    }
                    let fg = if active {
                        chrome::accent_rgb(props.accent_hex, 0.96 * item_a)
                    } else {
                        chrome::text((0.84 + 0.14 * fb.hover) * item_a)
                    };
                    let (cx_r, _) = r.centre();
                    let icon_sz = 18.0_f32;
                    let iy = r.y + 6.0;
                    let hop = fb.hop.clamp(-0.08, 0.16);
                    let lift_y = -hop * 1.8;
                    let content_dx = fb.pull[0] * 0.42;
                    let content_dy = fb.pull[1] * 0.42 + lift_y;
                    let icon_fb = Feedback {
                        pull: [fb.pull[0] * 0.72, fb.pull[1] * 0.72],
                        ..fb
                    };
                    icons::paint_elastic(
                        window,
                        cx,
                        icon,
                        Box4::new(cx_r - icon_sz * 0.5, iy, icon_sz, icon_sz),
                        fg,
                        icon_fb,
                    );
                    if let Some(drgb) = media_dot {
                        chrome::fill_round(
                            window,
                            cx_r + 7.5 + content_dx,
                            iy + content_dy,
                            5.0,
                            5.0,
                            2.5,
                            Hsla::from(rgb(drgb)).opacity(0.95 * item_a),
                        );
                    }
                    chrome::paint_text_box_centred(
                        window,
                        label,
                        Box4::new(r.x + content_dx, r.y + 26.5 + content_dy, r.w, 15.0),
                        10.5,
                        if active { 560.0 } else { 500.0 },
                        if active {
                            fg
                        } else {
                            chrome::text((0.72 + 0.22 * fb.hover) * item_a)
                        },
                    );
                }
            }
            MoreDockPage::Sync => {
                let sw = l.sync_well;
                chrome::fill_round(
                    window,
                    sw.x,
                    sw.y,
                    sw.w,
                    sw.h,
                    sw.h * 0.5,
                    chrome::text(0.06 * a),
                );
                for (target, r, sym) in [
                    (MoreDockTarget::SyncMinus, l.sync_minus, "−"),
                    (MoreDockTarget::SyncPlus, l.sync_plus, "+"),
                ] {
                    let fb = feedback(target);
                    if props.sync_enabled {
                        paint_liquid_bubble_shell(
                            window,
                            r,
                            fb,
                            false,
                            false,
                            props.light_panel,
                            props.accent_hex,
                            a,
                        );
                    }
                    chrome::paint_text_box_centred(
                        window,
                        sym,
                        Box4::new(
                            r.x + fb.pull[0] * 0.35,
                            r.y + fb.pull[1] * 0.35,
                            r.w,
                            r.h,
                        ),
                        15.0,
                        560.0,
                        chrome::text(if props.sync_enabled { 0.88 } else { 0.35 } * a),
                    );
                }
                if props.sync_offset_ms != 0 && props.sync_enabled {
                    let rf = feedback(MoreDockTarget::SyncReset);
                    if rf.hover > 0.01 || rf.press > 0.01 {
                        let vr = Box4::new(
                            l.sync_value.x + 1.0,
                            l.sync_value.y + 2.0,
                            (l.sync_value.w - 2.0).max(16.0),
                            (l.sync_value.h - 4.0).max(16.0),
                        );
                        paint_liquid_bubble_shell(
                            window,
                            vr,
                            rf,
                            false,
                            false,
                            props.light_panel,
                            props.accent_hex,
                            a,
                        );
                    }
                }
                let val_col = if props.sync_offset_ms != 0 {
                    chrome::accent_rgb(props.accent_hex, 0.96 * a)
                } else {
                    chrome::text(if props.sync_enabled { 0.88 } else { 0.42 } * a)
                };
                chrome::paint_text_box_centred(
                    window,
                    props.sync_label,
                    l.sync_value,
                    12.0,
                    620.0,
                    val_col,
                );
            }
            MoreDockPage::Lyrics | MoreDockPage::Media => {
                let is_media = l.page == MoreDockPage::Media;
                let clip = l.strip_clip;
                let mask = ContentMask {
                    bounds: bounds(
                        point(px(clip.x), px(clip.y)),
                        size(px(clip.w.max(1.0)), px(clip.h.max(1.0))),
                    ),
                };
                window.with_content_mask(Some(mask), |window| {
                    if props.candidates.is_empty() {
                        if let Some(fb_r) = l.empty_folder_btn {
                            let f = feedback(MoreDockTarget::PickFolder);
                            paint_liquid_bubble_shell(
                                window,
                                fb_r,
                                f,
                                false,
                                false,
                                props.light_panel,
                                props.accent_hex,
                                a,
                            );
                            chrome::paint_text_box_centred(
                                window,
                                "暂无歌词 · 选目录",
                                Box4::new(
                                    fb_r.x + f.pull[0] * 0.35,
                                    fb_r.y + f.pull[1] * 0.35,
                                    fb_r.w,
                                    fb_r.h,
                                ),
                                11.0,
                                520.0,
                                chrome::text((0.76 + 0.20 * f.hover) * a),
                            );
                        } else {
                            chrome::paint_text_box_centred(
                                window,
                                if is_media { "无其他媒体" } else { "暂无歌词" },
                                clip,
                                11.5,
                                500.0,
                                chrome::text(0.54 * a),
                            );
                        }
                        return;
                    }
                    for (i, (&r, entry)) in
                        l.strip_items.iter().zip(props.candidates.iter()).enumerate()
                    {
                        let vis_w = (r.right().min(clip.right()) - r.x.max(clip.x)).max(0.0);
                        if vis_w <= 1.0 {
                            continue;
                        }
                        // Smoothly fade partially scrolled edge tiles without any opaque overlay box.
                        let edge_t = (vis_w / r.w.max(1.0)).clamp(0.0, 1.0);
                        let tile_a = a * (edge_t * edge_t * (3.0 - 2.0 * edge_t));
                        if tile_a <= 0.01 {
                            continue;
                        }
                        let fb = feedback(MoreDockTarget::Candidate(i));
                        paint_liquid_bubble_shell(
                            window,
                            r,
                            fb,
                            entry.selected,
                            false,
                            props.light_panel,
                            props.accent_hex,
                            tile_a,
                        );
                        let (top_rgb, bot_rgb, icon, short) =
                            entry_brand_visual(entry, props.accent_hex);
                        let (cx_r, _) = r.centre();
                        let hop = fb.hop.clamp(-0.08, 0.16);
                        let content_dx = fb.pull[0] * 0.38;
                        let content_dy = fb.pull[1] * 0.38 - hop * 1.6;
                        let icon_box_sz = 24.0_f32;
                        let dx = cx_r - icon_box_sz * 0.5 + content_dx;
                        let dy = r.y + 7.5 + content_dy;
                        let icon_alpha =
                            (if entry.selected { 1.0 } else { 0.90 + 0.10 * fb.hover }) * tile_a;
                        paint_brand_app_icon(
                            window,
                            cx,
                            dx,
                            dy,
                            icon_box_sz,
                            top_rgb,
                            bot_rgb,
                            icon,
                            icon_alpha,
                        );
                        paint_icon_corner_badges(
                            window,
                            dx,
                            dy,
                            icon_box_sz,
                            entry,
                            is_media,
                            props.light_panel,
                            props.accent_hex,
                            tile_a,
                        );

                        let lbl_col = if entry.selected {
                            chrome::accent_rgb(props.accent_hex, 0.96 * tile_a)
                        } else {
                            chrome::text((0.80 + 0.18 * fb.hover) * tile_a)
                        };
                        chrome::paint_text_box_centred(
                            window,
                            &short,
                            Box4::new(
                                r.x + 1.0 + content_dx,
                                r.y + 34.5 + content_dy,
                                (r.w - 2.0).max(16.0),
                                14.5,
                            ),
                            10.5,
                            if entry.selected { 560.0 } else { 490.0 },
                            lbl_col,
                        );
                    }
                });

                // Dedicated overflow chevrons outside strip_clip so they never overlap tiles
                // or protrude beyond the capsule's rounded end-caps.
                for (opt_r, enabled, target, icon) in [
                    (
                        l.scroll_prev_btn,
                        l.can_scroll_prev,
                        MoreDockTarget::ScrollPrev,
                        Icon::ArrowLeft,
                    ),
                    (
                        l.scroll_next_btn,
                        l.can_scroll_next,
                        MoreDockTarget::ScrollNext,
                        Icon::ChevronRight,
                    ),
                ] {
                    let Some(btn_r) = opt_r else { continue };
                    let fb = if enabled {
                        feedback(target)
                    } else {
                        Feedback::default()
                    };
                    if enabled {
                        paint_liquid_bubble_shell(
                            window,
                            btn_r,
                            fb,
                            false,
                            false,
                            props.light_panel,
                            props.accent_hex,
                            a,
                        );
                    }
                    let (bcx, bcy) = btn_r.centre();
                    let col_a = if enabled {
                        (0.68 + 0.28 * fb.hover) * a
                    } else {
                        0.22 * a
                    };
                    icons::paint_elastic(
                        window,
                        cx,
                        icon,
                        Box4::new(bcx - 6.0, bcy - 6.0, 12.0, 12.0),
                        chrome::text(col_a),
                        fb,
                    );
                }

                // Subtle 2px horizontal scroll progress bar along the bottom of the candidate strip.
                if l.max_scroll_x > 1.0 && clip.w > 48.0 {
                    let track_w = (clip.w - 28.0).max(24.0);
                    let track_x = clip.x + (clip.w - track_w) * 0.5;
                    let track_y = l.bar.bottom() - 3.0;
                    let total_w = clip.w + l.max_scroll_x;
                    let thumb_w = ((clip.w / total_w) * track_w)
                        .clamp(18.0_f32.min(track_w), track_w);
                    let frac = (l.strip_scroll_x / l.max_scroll_x).clamp(0.0, 1.0);
                    let thumb_x = track_x + frac * (track_w - thumb_w);
                    chrome::fill_round(
                        window,
                        track_x,
                        track_y,
                        track_w,
                        2.0,
                        1.0,
                        chrome::text(0.08 * a),
                    );
                    chrome::fill_round(
                        window,
                        thumb_x,
                        track_y,
                        thumb_w,
                        2.0,
                        1.0,
                        chrome::text(0.30 * a),
                    );
                }

                if !is_media && !l.narrow_split {
                    if let Some(dx) = l.tools_div_x {
                        chrome::fill_round(
                            window,
                            dx,
                            l.bar.y + (l.bar.h - 20.0) * 0.5,
                            0.85,
                            20.0,
                            0.4,
                            chrome::text(0.09 * a),
                        );
                    }
                    paint_dock_tools_inner(window, cx, props, &mut feedback);
                }
            }
        }
    };

    if props.expand < 0.98 {
        let mask = ContentMask {
            bounds: bounds(
                point(px(l.bar.x + 2.0), px(l.bar.y)),
                size(px((l.bar.w - 4.0).max(1.0)), px(l.bar.h)),
            ),
        };
        window.with_content_mask(Some(mask), paint_body);
    } else {
        paint_body(window);
    }
}

pub(in crate::player) fn paint_more_dock_tools(
    window: &mut Window,
    cx: &App,
    props: &MoreDockPaintProps<'_>,
    mut feedback: impl FnMut(MoreDockTarget) -> Feedback,
) {
    if props.layout.tools_bar.is_none() || props.content_alpha <= 0.01 {
        return;
    }
    paint_dock_tools_inner(window, cx, props, &mut feedback);
}

fn paint_dock_tools_inner(
    window: &mut Window,
    cx: &App,
    props: &MoreDockPaintProps<'_>,
    feedback: &mut impl FnMut(MoreDockTarget) -> Feedback,
) {
    let l = props.layout;
    let a = props.content_alpha.clamp(0.0, 1.0);
    if let Some(ai_r) = l.ai_btn {
        let selected = props.candidates.iter().find(|c| c.selected);
        let ai_on = selected.is_some_and(|c| c.smart_translation);
        let af = feedback(MoreDockTarget::AiTranslate);
        paint_liquid_bubble_shell(
            window,
            ai_r,
            af,
            ai_on,
            false,
            props.light_panel,
            props.accent_hex,
            a,
        );
        let adx = af.pull[0] * 0.35;
        let ady = af.pull[1] * 0.35;
        chrome::paint_text_box_centred(
            window,
            "✦ 智译",
            Box4::new(ai_r.x + adx, ai_r.y + ady, ai_r.w, ai_r.h),
            10.5,
            if ai_on { 560.0 } else { 500.0 },
            if ai_on {
                if props.light_panel {
                    chrome::accent_rgb(props.accent_hex, 0.96 * a)
                } else {
                    Hsla::from(rgb(0xFF_FF_FF)).opacity(0.98 * a)
                }
            } else {
                chrome::accent_rgb(props.accent_hex, (0.86 + 0.12 * af.hover) * a)
            },
        );
    }
    if let Some(dx) = l.tools_inner_div_x {
        let cy = l
            .search_btn
            .map(|r| r.centre().1)
            .unwrap_or_else(|| l.bar.centre().1);
        chrome::fill_round(window, dx, cy - 7.0, 0.85, 14.0, 0.4, chrome::text(0.09 * a));
    }
    for (opt_r, target, icon, active, angle) in [
        (
            l.search_btn,
            MoreDockTarget::Search,
            Icon::Search,
            props.manual_search_open,
            0.0_f32,
        ),
        (l.import_btn, MoreDockTarget::Import, Icon::Plus, false, 0.0),
        (
            l.refresh_btn,
            MoreDockTarget::Refresh,
            Icon::Refresh,
            false,
            props.refresh_angle,
        ),
    ] {
        let Some(r) = opt_r else { continue };
        let fb = feedback(target);
        paint_liquid_bubble_shell(
            window,
            r,
            fb,
            active,
            false,
            props.light_panel,
            props.accent_hex,
            a,
        );
        let (icx, icy) = r.centre();
        let isz = 13.5_f32;
        let col = if active {
            if props.light_panel {
                chrome::accent_rgb(props.accent_hex, 0.96 * a)
            } else {
                Hsla::from(rgb(0xFF_FF_FF)).opacity(0.98 * a)
            }
        } else {
            chrome::text((0.76 + 0.22 * fb.hover) * a)
        };
        icons::paint_elastic_rotated(
            window,
            cx,
            icon,
            Box4::new(icx - isz * 0.5, icy - isz * 0.5, isz, isz),
            col,
            fb,
            angle,
        );
    }
}


#[allow(clippy::too_many_arguments)]
pub(in crate::player) fn paint_compact_search_panel(
    window: &mut Window,
    cx: &App,
    layout: CompactSearchLayout,
    query_text: &str,
    caret_char: usize,
    selection: Option<(usize, usize)>,
    focused: bool,
    searching: bool,
    submitted: bool,
    candidates: &[PickerEntry],
    scroll_px: f32,
    accent_hex: u32,
    light_panel: bool,
    content_alpha: f32,
    submit_fb: Feedback,
    candidate_fb: impl Fn(usize) -> Feedback,
) {
    let a = content_alpha.clamp(0.0, 1.0);
    if a <= 0.01 {
        return;
    }
    let text = |alpha: f32| chrome::text(alpha * a);
    let accent = |alpha: f32| chrome::accent_rgb(accent_hex, alpha * a);

    chrome::paint_glass_input_selectable(
        window,
        layout.input_rect,
        "搜索歌名或歌手…",
        query_text,
        false,
        focused,
        focused,
        caret_char,
        selection,
        accent_hex,
        a,
    );

    let sb = layout.submit_rect;
    let sb_alpha = if searching {
        0.62
    } else if submit_fb.press > 0.01 {
        0.76
    } else {
        0.88 + 0.10 * submit_fb.hover
    };
    chrome::fill_round(window, sb.x, sb.y, sb.w, sb.h, sb.h * 0.5, accent(sb_alpha));
    chrome::paint_text_box_centred(
        window,
        if searching { "…" } else { "搜索" },
        sb,
        11.5,
        620.0,
        Hsla::from(rgb(0xFF_FF_FF)).opacity(0.98 * a),
    );

    let Some(lr) = layout.list_rect else {
        return;
    };
    chrome::fill_round(
        window,
        layout.rect.x + 12.0,
        lr.y,
        (layout.rect.w - 24.0).max(12.0),
        0.85,
        0.4,
        text(0.09),
    );

    if candidates.is_empty() {
        let msg = if searching {
            "正在全词源搜索…"
        } else if submitted {
            "未找到相关歌词，换个关键词试试"
        } else {
            ""
        };
        if !msg.is_empty() {
            chrome::paint_text_box_centred(window, msg, lr, 11.5, 500.0, text(0.56));
        }
        return;
    }

    let list_top = lr.y + 6.0;
    let list_h = (lr.h - 12.0).max(1.0);
    let list_bot = list_top + list_h;
    let max_scroll =
        (candidates.len().saturating_sub(layout.capacity) as f32 * COMPACT_SEARCH_ROW_H).max(0.0);
    let scroll_px = scroll_px.clamp(0.0, max_scroll);
    let blue = Hsla::from(rgb(if light_panel { 0x00_7A_FF } else { 0x60_A5_FA })).opacity(0.92 * a);
    let green = Hsla::from(rgb(if light_panel { 0x15_80_3D } else { 0x4A_DE_80 })).opacity(0.92 * a);
    let muted = text(if light_panel { 0.44 } else { 0.48 });

    window.with_content_mask(
        Some(ContentMask {
            bounds: bounds(
                point(px(lr.x), px(list_top)),
                size(px(lr.w.max(1.0)), px(list_h)),
            ),
        }),
        |window| {
            for (i, entry) in candidates.iter().enumerate() {
                let y = list_top + i as f32 * COMPACT_SEARCH_ROW_H - scroll_px;
                if y + COMPACT_SEARCH_ROW_H < list_top - 2.0 || y > list_bot + 2.0 {
                    continue;
                }
                let r = Box4::new(lr.x + 6.0, y + 1.0, (lr.w - 12.0).max(40.0), COMPACT_SEARCH_ROW_H - 2.0);
                let fb = candidate_fb(i);
                if entry.selected {
                    let fill = if light_panel { 0.08 } else { 0.16 };
                    chrome::fill_round(window, r.x, r.y, r.w, r.h, 14.0, text(fill));
                } else if fb.hover > 0.01 {
                    let fill = if light_panel { 0.055 } else { 0.095 };
                    chrome::fill_round(window, r.x, r.y, r.w, r.h, 14.0, text(fill * fb.hover));
                }

                let (top_rgb, bot_rgb, icon, _) = entry_brand_visual(entry, accent_hex);
                let icon_sz = 22.0_f32;
                let ix = r.x + 8.0;
                let iy = r.y + (r.h - icon_sz) * 0.5;
                paint_brand_app_icon(window, cx, ix, iy, icon_sz, top_rgb, bot_rgb, icon, a);

                // Right-aligned ultra-light colored micro capability text.
                let is_word = entry.timing_badge == Some("逐字");
                let cap_text = match (is_word, entry.has_translation) {
                    (true, true) => Some(("逐字", Some("译"))),
                    (true, false) => Some(("逐字", None)),
                    (false, true) => Some(("原译", None)),
                    (false, false) => None,
                };
                let right_pad = 10.0_f32;
                let cap_w = if let Some((first, second)) = cap_text {
                    let w1 = chrome::measure(window, first, 9.5, 600.0).0;
                    let w2 = second
                        .map(|s| {
                            chrome::measure(window, "·", 9.5, 580.0).0
                                + chrome::measure(window, s, 9.5, 600.0).0
                        })
                        .unwrap_or(0.0);
                    let mut cx_t = r.right() - right_pad - (w1 + w2);
                    let cy_t = r.centre().1;
                    let c1 = if is_word { blue } else { green };
                    chrome::paint_text_vcentred(window, first, cx_t, cy_t, 9.5, 600.0, c1);
                    cx_t += w1;
                    if let Some(s) = second {
                        let dw = chrome::measure(window, "·", 9.5, 580.0).0;
                        chrome::paint_text_vcentred(window, "·", cx_t, cy_t, 9.5, 580.0, text(0.32));
                        cx_t += dw;
                        chrome::paint_text_vcentred(window, s, cx_t, cy_t, 9.5, 600.0, green);
                    }
                    w1 + w2 + 8.0
                } else {
                    let fallback = entry.timing_badge.unwrap_or("逐行");
                    let wf = chrome::measure(window, fallback, 9.5, 500.0).0;
                    chrome::paint_text_vcentred(
                        window,
                        fallback,
                        r.right() - right_pad - wf,
                        r.centre().1,
                        9.5,
                        500.0,
                        muted,
                    );
                    wf + 8.0
                };

                let tx = ix + icon_sz + 9.0;
                let max_tw = (r.right() - right_pad - cap_w - tx).max(40.0);
                chrome::paint_text_fitted_vcentred(
                    window,
                    &entry.title,
                    tx,
                    r.y + 15.0,
                    max_tw,
                    12.5,
                    if entry.selected { 650.0 } else { 600.0 },
                    if entry.selected {
                        accent(0.96)
                    } else {
                        text(0.92 + 0.08 * fb.hover)
                    },
                );
                chrome::paint_text_fitted_vcentred(
                    window,
                    &entry.subtitle,
                    tx,
                    r.y + 32.0,
                    max_tw,
                    10.5,
                    450.0,
                    text(0.54 + 0.14 * fb.hover),
                );
            }
        },
    );

    if candidates.len() > layout.capacity && max_scroll > 0.5 {
        let track_x = lr.right() - 5.5;
        let track_h = (list_h - 8.0).max(0.0);
        if track_h > 4.0 {
            let thumb_h = ((layout.capacity as f32 / candidates.len() as f32) * track_h)
                .clamp(18.0_f32.min(track_h), track_h);
            let frac = (scroll_px / max_scroll).clamp(0.0, 1.0);
            chrome::fill_round(
                window,
                track_x,
                list_top + 4.0 + (track_h - thumb_h) * frac,
                2.4,
                thumb_h,
                1.2,
                text(0.24),
            );
        }
    }
}

