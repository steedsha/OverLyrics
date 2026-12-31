//! Pure geometry, scroll-spring, and feedback stepping for More Dock & Compact Search (no paint side-effects).

use oly_ui::chrome;
use oly_ui::geometry::Box4;
use oly_ui::interaction::Feedback;

use crate::player::view::PickerEntry;
use super::{
    COMPACT_SEARCH_BAR_H, COMPACT_SEARCH_ROW_H, CompactSearchLayout, MoreDockLayout, MoreDockPage,
};

#[allow(clippy::too_many_arguments)]
pub fn compute_more_dock_layout(
    page: MoreDockPage,
    anchor: Box4,
    win_w: f32,
    win_h: f32,
    expand: f32,
    animated_full_w: Option<f32>,
    show_media: bool,
    cand_count: usize,
    has_track: bool,
    show_ai_btn: bool,
    manual_search_open: bool,
    scroll_x: f32,
) -> MoreDockLayout {
    let expand = expand.clamp(0.0, 1.0);
    let eased = crate::player::transition::quintic(expand);
    let expand_right = anchor.centre().0 < win_w * 0.5;

    let bar_h = match page {
        MoreDockPage::Sync => 46.0_f32,
        MoreDockPage::Root => 54.0_f32,
        MoreDockPage::Lyrics | MoreDockPage::Media => 62.0_f32,
    };
    let lift_offset = (1.0 - eased) * 7.0;
    let opens_below = anchor.y < bar_h + 18.0;
    let bar_y = if opens_below {
        // Top Dynamic Island (or tight top edge): float cleanly beneath the anchor pill.
        (anchor.bottom() + 10.0 - lift_offset).clamp(8.0, (win_h - bar_h - 8.0).max(8.0))
    } else {
        // Float cleanly above the playbar so transport buttons remain unobstructed.
        (anchor.y - bar_h - 10.0 + lift_offset).clamp(8.0, (win_h - bar_h - 8.0).max(8.0))
    };

    let (left_anchor, right_anchor, max_w) = if expand_right {
        let la = (anchor.x - 6.0).clamp(8.0, (win_w - 64.0).max(8.0));
        (la, 0.0, (win_w - la - 12.0).max(168.0))
    } else {
        let ra = (anchor.right() + 6.0).clamp(64.0, (win_w - 8.0).max(64.0));
        (0.0, ra, (ra - 12.0).max(168.0))
    };

    let edge_pad = 6.0_f32;
    let anchor_btn_sz = 34.0_f32;
    let div_gap = 10.0_f32;
    let root_count = 3usize + usize::from(show_media);
    let root_slot_w = 56.0_f32;
    let root_gap = 4.0_f32;
    let strip_slot_w = 56.0_f32;
    let strip_gap = 3.0_f32;
    let icon_tools_w = 28.0 * 3.0 + 2.0 * 2.0; // search + import + refresh = 88px
    let inline_tools_w = if show_ai_btn {
        58.0 + 9.0 + icon_tools_w
    } else {
        icon_tools_w
    };

    // Split tools into an upper floating pill on narrow windows OR whenever keeping tools inline
    // would squeeze the candidate strip below 4 comfortable tiles.
    let min_inline_strip_w = 4.0 * strip_slot_w + 3.0 * strip_gap;
    let inline_4_w = edge_pad * 2.0
        + anchor_btn_sz
        + div_gap
        + min_inline_strip_w
        + div_gap
        + inline_tools_w;
    let narrow_split = page == MoreDockPage::Lyrics
        && (win_w <= 520.0 || (cand_count >= 4 && max_w < inline_4_w));

    let desired_full_w = match page {
        MoreDockPage::Root => {
            edge_pad * 2.0
                + anchor_btn_sz
                + div_gap
                + root_count as f32 * root_slot_w
                + (root_count.saturating_sub(1)) as f32 * root_gap
        }
        MoreDockPage::Sync => edge_pad * 2.0 + anchor_btn_sz + div_gap + 144.0,
        MoreDockPage::Lyrics => {
            let strip_w = if cand_count == 0 {
                if has_track { 156.0 } else { 96.0 }
            } else {
                cand_count as f32 * strip_slot_w
                    + (cand_count.saturating_sub(1)) as f32 * strip_gap
            };
            let tools_extra = if narrow_split {
                10.0 // Extra right semicircle cap clearance when no inline tools sit on the right.
            } else {
                div_gap + inline_tools_w
            };
            edge_pad * 2.0 + anchor_btn_sz + div_gap + strip_w + tools_extra
        }
        MoreDockPage::Media => {
            let strip_w = if cand_count == 0 {
                96.0
            } else {
                cand_count as f32 * strip_slot_w
                    + (cand_count.saturating_sub(1)) as f32 * strip_gap
            };
            edge_pad * 2.0 + anchor_btn_sz + div_gap + strip_w + 10.0
        }
    };
    let target_full_w = desired_full_w.min(max_w);
    let eff_full_w = animated_full_w
        .filter(|w| *w > 40.0)
        .unwrap_or(target_full_w)
        .min(max_w);
    let collapsed_w = (anchor.w.max(36.0) + 8.0).min(eff_full_w);
    let cur_w = collapsed_w + (eff_full_w - collapsed_w) * eased;

    let (bar_x, full_left, full_right) = if expand_right {
        (left_anchor, left_anchor, left_anchor + eff_full_w)
    } else {
        let bx = (right_anchor - cur_w).max(8.0);
        let fl = (right_anchor - eff_full_w).max(8.0);
        (bx, fl, fl + eff_full_w)
    };
    let bar = Box4::new(bar_x, bar_y, cur_w, bar_h);

    let mut out = MoreDockLayout {
        page,
        expand_right,
        opens_below,
        narrow_split,
        full_width: target_full_w,
        bar,
        ..Default::default()
    };

    let anchor_on_right = page == MoreDockPage::Root && !expand_right;
    let btn_y = bar_y + (bar_h - anchor_btn_sz) * 0.5;
    let (content_left, content_right) = if anchor_on_right {
        let cx = full_right - edge_pad - anchor_btn_sz;
        out.close_or_back = Box4::new(cx, btn_y, anchor_btn_sz, anchor_btn_sz);
        out.anchor_div_x = cx - div_gap * 0.5;
        (full_left + edge_pad, cx - div_gap)
    } else {
        let cx = full_left + edge_pad;
        out.close_or_back = Box4::new(cx, btn_y, anchor_btn_sz, anchor_btn_sz);
        out.anchor_div_x = cx + anchor_btn_sz + div_gap * 0.5;
        (cx + anchor_btn_sz + div_gap, full_right - edge_pad)
    };

    let inner_y = bar_y + 4.0;
    let inner_h = (bar_h - 8.0).max(24.0);

    match page {
        MoreDockPage::Root => {
            let mut ids = vec![0u8, 1u8];
            if show_media {
                ids.push(2u8);
            }
            ids.push(3u8);
            let avail = (content_right - content_left).max(80.0);
            let sw = ((avail - (ids.len().saturating_sub(1)) as f32 * root_gap) / ids.len() as f32)
                .min(root_slot_w)
                .max(38.0);
            let total = sw * ids.len() as f32 + (ids.len().saturating_sub(1)) as f32 * root_gap;
            let mut x = content_left + ((avail - total) * 0.5).max(0.0);
            for id in ids {
                out.root_items.push((id, Box4::new(x, inner_y, sw, inner_h)));
                x += sw + root_gap;
            }
        }
        MoreDockPage::Sync => {
            let well_h = (bar_h - 10.0).max(28.0);
            let well_y = bar_y + (bar_h - well_h) * 0.5;
            let well_w = (content_right - content_left).clamp(116.0, 152.0);
            let well = Box4::new(content_left, well_y, well_w, well_h);
            out.sync_well = well;
            let bsz = (well_h - 4.0).max(24.0);
            let by = well_y + (well_h - bsz) * 0.5;
            out.sync_minus = Box4::new(well.x + 2.0, by, bsz, bsz);
            out.sync_plus = Box4::new(well.right() - bsz - 2.0, by, bsz, bsz);
            out.sync_value = Box4::new(
                out.sync_minus.right(),
                well_y,
                (out.sync_plus.x - out.sync_minus.right()).max(36.0),
                well_h,
            );
        }
        MoreDockPage::Lyrics | MoreDockPage::Media => {
            let has_inline_tools = page == MoreDockPage::Lyrics && !narrow_split;
            let strip_outer_right = if has_inline_tools {
                let tools_left = (content_right - inline_tools_w).max(content_left + 56.0);
                out.tools_div_x = Some(tools_left - div_gap * 0.5);
                let mut ix = tools_left;
                if show_ai_btn {
                    let th = 30.0_f32;
                    let ty = bar_y + (bar_h - th) * 0.5;
                    let ai_r = Box4::new(ix, ty, 58.0, th);
                    out.ai_btn = Some(ai_r);
                    out.tools_inner_div_x = Some(ai_r.right() + 4.5);
                    ix = ai_r.right() + 9.0;
                }
                let ib = 28.0_f32;
                let iy = bar_y + (bar_h - ib) * 0.5;
                out.search_btn = Some(Box4::new(ix, iy, ib, ib));
                ix += ib + 2.0;
                out.import_btn = Some(Box4::new(ix, iy, ib, ib));
                ix += ib + 2.0;
                out.refresh_btn = Some(Box4::new(ix, iy, ib, ib));
                (tools_left - div_gap).max(content_left + 40.0)
            } else {
                content_right
            };
            // Keep 54px-tall tiles strictly inside the R=31px right semicircle (inset >= 16px).
            let right_safe_pad = if has_inline_tools { 0.0 } else { 10.0 };
            let base_left = content_left;
            let base_right = (strip_outer_right - right_safe_pad).max(base_left + 40.0);
            let total_w = if cand_count == 0 {
                0.0
            } else {
                cand_count as f32 * strip_slot_w
                    + (cand_count.saturating_sub(1)) as f32 * strip_gap
            };
            let target_content_w =
                (target_full_w - edge_pad * 2.0 - anchor_btn_sz - div_gap).max(40.0);
            let target_strip_outer_w = if has_inline_tools {
                (target_content_w - div_gap - inline_tools_w).max(40.0)
            } else {
                target_content_w
            };
            let target_base_w = (target_strip_outer_w - right_safe_pad).max(40.0);
            // Decide overflow from the settled target width so expanding from Root -> Lyrics
            // never spawns temporary scroll chevrons that vanish and snap tiles at the end.
            let overflow = cand_count > 0
                && total_w > target_base_w + 1.0
                && target_strip_outer_w >= 112.0;
            let (clip_left, clip_right) = if overflow {
                let bw = 22.0_f32;
                let bh = 32.0_f32;
                let by = bar_y + (bar_h - bh) * 0.5;
                out.scroll_prev_btn = Some(Box4::new(content_left, by, bw, bh));
                out.scroll_next_btn = Some(Box4::new(strip_outer_right - bw, by, bw, bh));
                (content_left + bw + 2.0, (strip_outer_right - bw - 2.0).max(content_left + bw + 42.0))
            } else {
                (base_left, base_right)
            };
            out.strip_clip = Box4::new(
                clip_left,
                bar_y + 2.0,
                (clip_right - clip_left).max(40.0),
                bar_h - 4.0,
            );
            if cand_count == 0 {
                if page == MoreDockPage::Lyrics && has_track {
                    let bw = (out.strip_clip.w - 4.0).clamp(84.0, 144.0);
                    let bh = 30.0;
                    out.empty_folder_btn = Some(Box4::new(
                        out.strip_clip.x + (out.strip_clip.w - bw) * 0.5,
                        bar_y + (bar_h - bh) * 0.5,
                        bw,
                        bh,
                    ));
                }
            } else {
                out.max_scroll_x = if overflow {
                    (total_w - out.strip_clip.w).max(0.0)
                } else {
                    0.0
                };
                let sx = scroll_x.clamp(0.0, out.max_scroll_x);
                out.strip_scroll_x = sx;
                let mut x = out.strip_clip.x - sx;
                for _ in 0..cand_count {
                    out.strip_items
                        .push(Box4::new(x, inner_y, strip_slot_w, inner_h));
                    x += strip_slot_w + strip_gap;
                }
                if overflow {
                    out.can_scroll_prev = sx > 1.5;
                    out.can_scroll_next = sx < out.max_scroll_x - 1.5;
                }
            }

            if narrow_split && !manual_search_open {
                let desired_tw = if show_ai_btn { 174.0_f32 } else { 98.0_f32 };
                let tw = desired_tw.min((win_w - 16.0).max(96.0));
                let th = 34.0_f32;
                let tx = if expand_right {
                    bar.x.clamp(8.0, (win_w - tw - 8.0).max(8.0))
                } else {
                    (bar.right() - tw).clamp(8.0, (win_w - tw - 8.0).max(8.0))
                };
                let ty = if opens_below || bar_y < th + 16.0 {
                    (bar.bottom() + 8.0).min((win_h - th - 8.0).max(8.0))
                } else {
                    bar_y - th - 8.0
                };
                let tb = Box4::new(tx, ty, tw, th);
                out.tools_bar = Some(tb);
                let mut ix = tb.x + 6.0;
                if show_ai_btn {
                    let ai_r = Box4::new(tb.x + 5.0, tb.y + 4.0, 62.0, th - 8.0);
                    out.ai_btn = Some(ai_r);
                    out.tools_inner_div_x = Some(ai_r.right() + 5.0);
                    ix = ai_r.right() + 10.0;
                }
                let ib = 26.0_f32;
                let iy = tb.y + (th - ib) * 0.5;
                out.search_btn = Some(Box4::new(ix, iy, ib, ib));
                ix += ib + 4.0;
                out.import_btn = Some(Box4::new(ix, iy, ib, ib));
                ix += ib + 4.0;
                out.refresh_btn = Some(Box4::new(ix, iy, ib, ib));
            }
        }
    }

    out
}

/// Computes the streamlined main-window manual search capsule:
/// a single 46px Liquid Glass pill before searching, expanding cleanly when results or status appear.
#[allow(clippy::too_many_arguments)]
pub fn compute_compact_search_layout(
    anchor: Box4,
    expand_right: bool,
    prefer_below: bool,
    win_w: f32,
    win_h: f32,
    cand_count: usize,
    searching: bool,
    submitted: bool,
) -> CompactSearchLayout {
    let w = (win_w - 24.0).clamp(240.0, 384.0);
    let has_body = cand_count > 0 || searching || submitted;
    let capacity = cand_count.clamp(1, 4);
    let body_h = if cand_count > 0 {
        6.0 + capacity as f32 * COMPACT_SEARCH_ROW_H + 6.0
    } else if has_body {
        36.0
    } else {
        0.0
    };
    let below_y = anchor.bottom() + 8.0;
    let max_h = if prefer_below {
        (win_h - below_y - 8.0).max(COMPACT_SEARCH_BAR_H)
    } else {
        (win_h - 16.0).max(COMPACT_SEARCH_BAR_H)
    };
    let h = (COMPACT_SEARCH_BAR_H + body_h).min(max_h);
    let radius = if !has_body { h * 0.5 } else { 20.0 };
    let x = if expand_right {
        anchor.x.clamp(8.0, (win_w - w - 8.0).max(8.0))
    } else {
        (anchor.right() - w).clamp(8.0, (win_w - w - 8.0).max(8.0))
    };
    let y = if prefer_below {
        below_y.min((win_h - h - 8.0).max(8.0))
    } else if anchor.y >= h + 16.0 {
        anchor.y - h - 8.0
    } else {
        below_y.min((win_h - h - 8.0).max(8.0))
    };
    let rect = Box4::new(x, y, w, h);
    let submit_w = 54.0_f32;
    let submit_rect = Box4::new(x + w - submit_w - 7.0, y + 7.0, submit_w, 32.0);
    let input_x = x + 7.0;
    let input_rect = Box4::new(
        input_x,
        y + 7.0,
        (submit_rect.x - input_x - 6.0).max(80.0),
        32.0,
    );
    let list_rect = if has_body && h > COMPACT_SEARCH_BAR_H + 8.0 {
        Some(Box4::new(
            x,
            y + COMPACT_SEARCH_BAR_H,
            w,
            (h - COMPACT_SEARCH_BAR_H).max(0.0),
        ))
    } else {
        None
    };
    let eff_cap = list_rect
        .map(|lr| (((lr.h - 12.0) / COMPACT_SEARCH_ROW_H).floor() as usize).clamp(1, 4))
        .unwrap_or(1);
    CompactSearchLayout {
        rect,
        radius,
        input_rect,
        submit_rect,
        list_rect,
        capacity: eff_cap,
    }
}


/// Computes the desired card width (logical px) for a standalone Lyrics strip capsule (`h = 62px`).
pub(in crate::player) fn standalone_lyrics_card_width(
    cand_count: usize,
    has_track: bool,
    show_ai_btn: bool,
) -> f32 {
    let strip_slot_w = 56.0_f32;
    let strip_gap = 3.0_f32;
    let icon_tools_w = 88.0_f32;
    let inline_tools_w = if show_ai_btn {
        58.0 + 9.0 + icon_tools_w
    } else {
        icon_tools_w
    };
    let strip_w = if cand_count == 0 {
        if has_track { 156.0 } else { 96.0 }
    } else {
        let visible = cand_count.min(6);
        let base = visible as f32 * strip_slot_w + (visible.saturating_sub(1)) as f32 * strip_gap;
        if cand_count > 6 { base + 48.0 } else { base }
    };
    (12.0 + 34.0 + 10.0 + strip_w + 10.0 + inline_tools_w).clamp(260.0, 560.0)
}

/// Builds a [`MoreDockLayout`] mapped directly onto a standalone capsule card (`card`) for
/// Desktop Lyrics and Wallpaper Mode's Lyrics sub-page so `paint_more_dock` can render it 1:1.
pub(in crate::player) fn compute_standalone_lyrics_layout(
    card: Box4,
    cand_count: usize,
    has_track: bool,
    show_ai_btn: bool,
    scroll_x: f32,
) -> MoreDockLayout {
    let anchor = Box4::new(card.x + 6.0, card.bottom() + 10.0, 34.0, 34.0);
    let mut layout = compute_more_dock_layout(
        MoreDockPage::Lyrics,
        anchor,
        (card.x + card.w + 32.0).max(640.0),
        (card.bottom() + 64.0).max(200.0),
        1.0,
        Some(card.w),
        false,
        cand_count,
        has_track,
        show_ai_btn,
        false,
        scroll_x,
    );
    // Align layout strictly onto `card` (independent of virtual anchor y/x).
    let dx = card.x - layout.bar.x;
    let dy = card.y - layout.bar.y;
    let shift = |b: Box4| Box4::new(b.x + dx, b.y + dy, b.w, b.h);
    layout.bar = card;
    layout.close_or_back = shift(layout.close_or_back);
    layout.anchor_div_x += dx;
    layout.strip_clip = shift(layout.strip_clip);
    for r in &mut layout.strip_items {
        *r = shift(*r);
    }
    layout.scroll_prev_btn = layout.scroll_prev_btn.map(shift);
    layout.scroll_next_btn = layout.scroll_next_btn.map(shift);
    layout.empty_folder_btn = layout.empty_folder_btn.map(shift);
    layout.tools_div_x = layout.tools_div_x.map(|x| x + dx);
    layout.ai_btn = layout.ai_btn.map(shift);
    layout.tools_inner_div_x = layout.tools_inner_div_x.map(|x| x + dx);
    layout.search_btn = layout.search_btn.map(shift);
    layout.import_btn = layout.import_btn.map(shift);
    layout.refresh_btn = layout.refresh_btn.map(shift);
    layout.tools_bar = None;
    layout.expand_right = true;
    layout
}

/// Steps the refresh-icon rotation animation shared by Main, Desktop Lyrics, and Wallpaper docks.
pub(in crate::player) fn step_refresh_spinner(
    refresh_searching: bool,
    visible: bool,
    dt_ms: f64,
    spinning: &mut bool,
    angle: &mut f32,
) {
    if refresh_searching {
        *spinning = true;
    }
    if !visible && !refresh_searching {
        *angle = 0.0;
        *spinning = false;
    } else if *spinning || *angle > 0.0 {
        let next = *angle + std::f32::consts::TAU * 1.45 * (dt_ms.clamp(0.0, 100.0) as f32 / 1000.0);
        if next >= std::f32::consts::TAU {
            if refresh_searching {
                *angle = next % std::f32::consts::TAU;
            } else {
                *angle = 0.0;
                *spinning = false;
            }
        } else {
            *angle = next;
        }
    }
}

/// Computes `(has_track, show_ai_btn)` for standalone Lyrics dock width/layout.
pub(in crate::player) fn standalone_lyrics_flags(
    track_title: &str,
    candidates: &[PickerEntry],
) -> (bool, bool) {
    let has_track = !crate::player::chrome::is_idle_placeholder(track_title);
    let show_ai = candidates
        .iter()
        .find(|c| c.selected)
        .is_some_and(|c| !c.has_translation && !c.smart_translation_key.is_empty());
    (has_track, show_ai)
}

/// Computes `(well, minus, val_rect, plus)` for a centered inline stepper well inside a dock card.
pub(in crate::player) fn compute_dock_stepper_rects(
    left: f32,
    width: f32,
    card_y: f32,
    card_h: f32,
    inset_y: f32,
    min_val_w: f32,
) -> (Box4, Box4, Box4, Box4) {
    let well_h = (card_h - inset_y).max(28.0);
    let well_y = card_y + (card_h - well_h) * 0.5;
    let well = Box4::new(left, well_y, width, well_h);
    let bsz = (well_h - 4.0).max(24.0);
    let by = well_y + (well_h - bsz) * 0.5;
    let minus = Box4::new(well.x + 2.0, by, bsz, bsz);
    let plus = Box4::new(well.right() - bsz - 2.0, by, bsz, bsz);
    let val_r = Box4::new(minus.right(), well_y, (plus.x - minus.right()).max(min_val_w), well_h);
    (well, minus, val_r, plus)
}

/// Steps a 3-slot [`chrome::SegmentedLens`] and returns `(clamped_lens_rect, swell)`.
#[allow(clippy::too_many_arguments)]
pub(in crate::player) fn step_dock_segmented_lens_3(
    lens: &mut chrome::SegmentedLens,
    well: Box4,
    active_slot: usize,
    held: bool,
    dt_ms: f64,
    clamp_left: f32,
    clamp_right: f32,
    card_h: f32,
) -> (Box4, f32) {
    let cw = well.w / 3.0;
    let pad = 1.5_f32;
    let slot_w = (cw - 2.0 * pad).max(16.0);
    let slot_x = pad + active_slot as f32 * cw;
    lens.step(slot_x, slot_w, held, dt_ms);
    let raw = lens.rect(well.x, well.y + pad, (well.h - 2.0 * pad).max(12.0), Feedback::default());
    let clamped = chrome::SegmentedLens::clamp_horizontal_lens(
        raw,
        well,
        slot_w,
        clamp_left,
        clamp_right,
        (card_h - 4.0).max(well.h),
    );
    (clamped, lens.swell())
}

/// Steps per-hit [`Feedback`] and [`oly_ui::elastic::Elastic`] state maps for standalone dock popovers.
pub(in crate::player) fn step_dock_hits_feedback<H: Copy + Eq + std::hash::Hash>(
    hits: &[(H, Box4)],
    cursor: Option<(f32, f32)>,
    pressed: Option<H>,
    raw_delta: [f32; 2],
    dt_ms: f64,
    feedback: &mut std::collections::HashMap<H, Feedback>,
    elastics: &mut std::collections::HashMap<H, oly_ui::elastic::Elastic>,
) -> (bool, bool) {
    let mut fb_pending = false;
    let mut el_pending = false;
    for (hit, rect) in hits {
        let hot = cursor.is_some_and(|(mx, my)| rect.contains(mx, my));
        let held = pressed == Some(*hit);
        let fb = feedback.entry(*hit).or_default();
        fb_pending |= fb.step(hot, held, dt_ms);
        let el = elastics.entry(*hit).or_default();
        el.step(raw_delta, held, dt_ms);
        el_pending |= el.pending();
        fb.pull = el.pull();
        fb.squeeze = el.squeeze();
        fb.press = el.pressure().clamp(0.0, 1.0);
    }
    (fb_pending, el_pending)
}

/// Converts a GPUI scroll delta into horizontal pixel movement for lyric/media candidate strips.
pub(in crate::player) fn scroll_delta_to_strip_px(delta: gpui::ScrollDelta) -> f32 {
    match delta {
        gpui::ScrollDelta::Pixels(d) => {
            let dx = f32::from(d.x);
            if dx.abs() > 0.5 { -dx } else { -f32::from(d.y) }
        }
        gpui::ScrollDelta::Lines(d) => {
            let dx = d.x;
            if dx.abs() > 0.01 { -dx * 54.0 } else { -d.y * 54.0 }
        }
    }
}

/// Steps the horizontal scroll spring and computes the final [`MoreDockLayout`] for a standalone Lyrics card.
pub(in crate::player) fn step_standalone_lyrics_layout(
    card: Box4,
    track_title: &str,
    candidates: &[PickerEntry],
    scroll_spring: &mut oly_core::scroll::Spring,
    dt_ms: f64,
) -> MoreDockLayout {
    let (has_track, show_ai) = standalone_lyrics_flags(track_title, candidates);
    let probe = compute_standalone_lyrics_layout(
        card,
        candidates.len(),
        has_track,
        show_ai,
        scroll_spring.position() as f32,
    );
    let clamped_t = (scroll_spring.target() as f32).clamp(0.0, probe.max_scroll_x);
    scroll_spring.set_target_position(clamped_t as f64);
    scroll_spring.update(dt_ms / 1000.0);
    let sx = (scroll_spring.position() as f32).clamp(0.0, probe.max_scroll_x);
    compute_standalone_lyrics_layout(card, candidates.len(), has_track, show_ai, sx)
}
