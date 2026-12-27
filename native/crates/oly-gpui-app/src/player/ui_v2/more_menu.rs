//! Directional-expanding Liquid Glass More Dock (`PanelKind::More` + optional `PanelKind::MoreTools`).
//!
//! Pressing the `···` button floats a concentric Liquid Glass capsule cleanly above the control row
//! (or beneath the Top Dynamic Island when anchored near the top edge), expanding rightward when
//! left-anchored (Wide) or leftward when right-anchored (Portrait/Album/Island).

use gpui::{
    bounds, linear_color_stop, linear_gradient, point, px, quad, rgb, size, App, BorderStyle,
    ContentMask, Corners, Edges, Hsla, Window,
};
use oly_ui::chrome;
use oly_ui::geometry::Box4;
use oly_ui::interaction::Feedback;

use crate::player::icons::{self, Icon};
use crate::player::view::PickerEntry;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MoreDockPage {
    #[default]
    Root,
    Sync,
    Lyrics,
    Media,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoreDockTarget {
    Close,
    Back,
    RootItem(u8),
    SyncMinus,
    SyncPlus,
    SyncReset,
    Candidate(usize),
    ScrollPrev,
    ScrollNext,
    AiTranslate,
    Search,
    Import,
    Refresh,
    PickFolder,
}

#[derive(Clone, Debug, Default)]
pub struct MoreDockLayout {
    pub page: MoreDockPage,
    pub expand_right: bool,
    pub narrow_split: bool,
    pub full_width: f32,
    pub bar: Box4,
    pub tools_bar: Option<Box4>,
    pub close_or_back: Box4,
    pub anchor_div_x: f32,
    pub root_items: Vec<(u8, Box4)>,
    pub sync_well: Box4,
    pub sync_minus: Box4,
    pub sync_value: Box4,
    pub sync_plus: Box4,
    pub strip_clip: Box4,
    pub strip_items: Vec<Box4>,
    pub strip_scroll_x: f32,
    pub max_scroll_x: f32,
    pub scroll_prev_btn: Option<Box4>,
    pub scroll_next_btn: Option<Box4>,
    pub can_scroll_prev: bool,
    pub can_scroll_next: bool,
    pub empty_folder_btn: Option<Box4>,
    pub tools_div_x: Option<f32>,
    pub ai_btn: Option<Box4>,
    pub tools_inner_div_x: Option<f32>,
    pub search_btn: Option<Box4>,
    pub import_btn: Option<Box4>,
    pub refresh_btn: Option<Box4>,
}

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
    let bar_y = if anchor.y < bar_h + 18.0 {
        // Top Dynamic Island (or tight top edge): float cleanly beneath the anchor pill.
        (anchor.bottom() + 12.0 - lift_offset).clamp(8.0, (win_h - bar_h - 8.0).max(8.0))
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
                let ty = if bar_y >= th + 16.0 {
                    bar_y - th - 8.0
                } else {
                    (bar.bottom() + 8.0).min((win_h - th - 8.0).max(8.0))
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

pub fn format_sync_short(ms: i64) -> String {
    if ms == 0 {
        return "同步".into();
    }
    let tenths = (ms as f64 / 100.0).round() as i64;
    let sign = if tenths > 0 { "+" } else { "-" };
    let abs = tenths.abs();
    if abs % 10 == 0 {
        format!("{sign}{}s", abs / 10)
    } else {
        format!("{sign}{}.{}s", abs / 10, abs % 10)
    }
}

/// Brand visual style for a lyric source or SMTC media session tile:
/// `(top_rgb, bottom_rgb, icon, short_label)`.
pub(in crate::player) fn entry_brand_visual(
    entry: &PickerEntry,
    accent_hex: u32,
) -> (u32, u32, Icon, String) {
    if entry.source == "media-auto" {
        return (accent_hex, accent_hex, Icon::MediaDevices, "自动".into());
    }
    if entry.source == "media-pin" {
        let low = entry.id.to_ascii_lowercase();
        if low.contains("applemusic") {
            return (0xFC_3C_44, 0xFA_23_3B, Icon::BrandAppleMusic, "Apple".into());
        }
        if low.contains("spotify") {
            return (0x22_D0_60, 0x16_A3_4A, Icon::BrandSpotify, "Spotify".into());
        }
        if low.contains("qqmusic") {
            return (0x24_C7_75, 0x0F_9D_58, Icon::BrandQqMusic, "QQ".into());
        }
        if low.contains("cloudmusic") {
            return (0xF0_22_38, 0xD3_00_20, Icon::BrandNetease, "网易云".into());
        }
        if low.contains("kugou") {
            return (0x25_8C_FF, 0x00_68_E8, Icon::BrandKugou, "酷狗".into());
        }
        if low.contains("msedge") {
            return (0x0E_A5_E9, 0x02_84_C7, Icon::Play, "Edge".into());
        }
        if low.contains("chrome") {
            return (0xF97316, 0xEA_43_35, Icon::Play, "Chrome".into());
        }
        let short: String = entry.title.chars().take(5).collect();
        return (0x64_74_8B, 0x47_55_69, Icon::Play, short);
    }
    match entry.source.as_str() {
        "kugou" => (0x25_8C_FF, 0x00_68_E8, Icon::BrandKugou, "酷狗".into()),
        "qq" => (0x24_C7_75, 0x0F_9D_58, Icon::BrandQqMusic, "QQ".into()),
        "netease" => (0xF0_22_38, 0xD3_00_20, Icon::BrandNetease, "网易云".into()),
        "apple" | "applemusic" | "am" => {
            (0xFC_3C_44, 0xFA_23_3B, Icon::BrandAppleMusic, "Apple".into())
        }
        "amlldb" | "amll" => (0x8B_5C_F6, 0x6D_28_D9, Icon::BrandAmll, "AMLL".into()),
        "lrclib" => (0x63_66_F1, 0x4F_46_E5, Icon::BrandLrclib, "LRCLIB".into()),
        "custom" => {
            if entry.id.starts_with("edited-") {
                (0x14_B8_A6, 0x0D_94_88, Icon::BrandEditedLyric, "已编辑".into())
            } else {
                (0x14_B8_A6, 0x0F_76_6E, Icon::BrandLocalLyric, "本地".into())
            }
        }
        _ => {
            let short: String = entry.title.chars().take(4).collect();
            (0x64_74_8B, 0x47_55_69, Icon::Lyrics, short)
        }
    }
}

/// Returns a delayed tooltip ONLY when a tile has extra information not already visible
/// on its face (media track name, custom right-click delete hint, or language mismatch).
pub(in crate::player) fn entry_tooltip_text(entry: &PickerEntry, is_media: bool) -> Option<String> {
    if is_media {
        let status = entry
            .timing_badge
            .map(|s| format!("（{s}）"))
            .unwrap_or_default();
        return Some(if entry.subtitle.trim().is_empty() {
            format!("{}{status}", entry.title)
        } else {
            format!("{}{status} · {}", entry.title, entry.subtitle)
        });
    }
    if entry.source == "custom" && entry.path.as_os_str().is_empty() {
        return Some(format!("{} · 右键删除", entry.title));
    }
    if entry.language_mismatch {
        return Some(format!("{} · 语言可能不匹配", entry.title));
    }
    None
}

pub(in crate::player) struct MoreDockPaintProps<'a> {
    pub layout: &'a MoreDockLayout,
    pub expand: f32,
    pub content_alpha: f32,
    pub accent_hex: u32,
    pub light_panel: bool,
    pub sync_offset_ms: i64,
    pub sync_label: &'a str,
    pub sync_enabled: bool,
    pub candidates: &'a [PickerEntry],
    pub media_pinned: bool,
    pub manual_search_open: bool,
    pub refresh_angle: f32,
}

pub(in crate::player) fn paint_brand_app_icon(
    window: &mut Window,
    cx: &App,
    x: f32,
    y: f32,
    sz: f32,
    top_rgb: u32,
    bot_rgb: u32,
    icon: Icon,
    alpha: f32,
) {
    let r = (sz * 0.30).clamp(5.0, 7.5);
    window.paint_quad(quad(
        bounds(point(px(x), px(y)), size(px(sz), px(sz))),
        Corners::all(px(r)),
        linear_gradient(
            180.0,
            linear_color_stop(Hsla::from(rgb(top_rgb)).opacity(alpha), 0.0),
            linear_color_stop(Hsla::from(rgb(bot_rgb)).opacity(alpha), 1.0),
        ),
        Edges::all(px(0.6)),
        Hsla::from(rgb(0xFF_FF_FF)).opacity(0.22 * alpha),
        BorderStyle::Solid,
    ));
    let isz = (sz * 0.62).round();
    icons::paint(
        window,
        cx,
        icon,
        Box4::new(x + (sz - isz) * 0.5, y + (sz - isz) * 0.5, isz, isz),
        Hsla::from(rgb(0xFF_FF_FF)).opacity(0.97 * alpha),
    );
}

fn paint_corner_badge_pill(
    window: &mut Window,
    cx_b: f32,
    cy_b: f32,
    w: f32,
    h: f32,
    top_rgb: u32,
    bot_rgb: u32,
    cutout_col: Hsla,
    label: &str,
    font_sz: f32,
    alpha: f32,
) {
    let x = cx_b - w * 0.5;
    let y = cy_b - h * 0.5;
    let rad = h * 0.5;
    let ring = 1.4_f32;
    // Crisp cutout ring separates the badge cleanly from colorful brand icons beneath it.
    chrome::fill_round(
        window,
        x - ring,
        y - ring,
        w + ring * 2.0,
        h + ring * 2.0,
        rad + ring,
        cutout_col,
    );
    window.paint_quad(quad(
        bounds(point(px(x), px(y)), size(px(w), px(h))),
        Corners::all(px(rad)),
        linear_gradient(
            180.0,
            linear_color_stop(Hsla::from(rgb(top_rgb)).opacity(0.98 * alpha), 0.0),
            linear_color_stop(Hsla::from(rgb(bot_rgb)).opacity(0.98 * alpha), 1.0),
        ),
        Edges::all(px(0.6)),
        Hsla::from(rgb(0xFF_FF_FF)).opacity(0.32 * alpha),
        BorderStyle::Solid,
    ));
    if !label.is_empty() {
        chrome::paint_text_box_centred(
            window,
            label,
            Box4::new(x, y - 0.25, w, h),
            font_sz,
            560.0,
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.98 * alpha),
        );
    }
}

/// Paints refined corner badges attached to a 24px brand app icon:
/// - Top-right: native translation (`译`, emerald) or active AI translation (`AI`, indigo/accent)
/// - Bottom-right: word-timed (`字`, sky blue), or emerald playing dot for media tiles
/// - Top-left: amber mismatch dot when `language_mismatch` is flagged
#[allow(clippy::too_many_arguments)]
pub(in crate::player) fn paint_icon_corner_badges(
    window: &mut Window,
    icon_x: f32,
    icon_y: f32,
    icon_sz: f32,
    entry: &PickerEntry,
    is_media: bool,
    light_panel: bool,
    accent_hex: u32,
    alpha: f32,
) {
    let cutout = if light_panel {
        Hsla::from(rgb(0xEE_F2_F7)).opacity(0.94 * alpha)
    } else {
        Hsla::from(rgb(0x1E_20_26)).opacity(0.94 * alpha)
    };
    if is_media {
        if entry.timing_badge == Some("播放中") {
            let d = 7.5_f32;
            paint_corner_badge_pill(
                window,
                icon_x + icon_sz - 1.0,
                icon_y + icon_sz - 1.0,
                d,
                d,
                0x34_D3_99,
                0x16_A3_4A,
                cutout,
                "",
                8.0,
                alpha,
            );
        }
        return;
    }

    if entry.language_mismatch {
        let d = 6.5_f32;
        paint_corner_badge_pill(
            window,
            icon_x + 1.0,
            icon_y + 1.0,
            d,
            d,
            0xFB_BF_24,
            0xD9_77_06,
            cutout,
            "",
            8.0,
            alpha,
        );
    }

    let is_word = entry.timing_badge == Some("逐字");
    let has_native = entry.has_translation;
    let has_ai = !has_native && entry.smart_translation;

    // Top-right primary badge: native translation (`译`) or AI translation (`AI`).
    if has_native {
        paint_corner_badge_pill(
            window,
            icon_x + icon_sz - 0.5,
            icon_y + 1.5,
            13.5,
            13.5,
            0x22_C5_5E,
            0x15_80_3D,
            cutout,
            "译",
            8.8,
            alpha,
        );
    } else if has_ai {
        paint_corner_badge_pill(
            window,
            icon_x + icon_sz + 1.0,
            icon_y + 1.5,
            17.5,
            13.0,
            accent_hex,
            0x4F_46_E5,
            cutout,
            "AI",
            8.2,
            alpha,
        );
    }

    // Bottom-right secondary badge: word-by-word (`字`).
    if is_word {
        paint_corner_badge_pill(
            window,
            icon_x + icon_sz - 0.5,
            icon_y + icon_sz - 1.0,
            13.5,
            13.5,
            0x38_BD_F8,
            0x02_84_C7,
            cutout,
            "字",
            8.8,
            alpha,
        );
    }
}

/// Paints a transparent Liquid Glass droplet bubble behind a dock button only while
/// hovered, pressed, or active — leaving resting buttons completely clean without a backdrop.
#[allow(clippy::too_many_arguments)]
pub(in crate::player) fn paint_liquid_bubble_shell(
    window: &mut Window,
    r: Box4,
    fb: Feedback,
    active: bool,
    danger: bool,
    light_panel: bool,
    accent_hex: u32,
    alpha: f32,
) {
    let a = alpha.clamp(0.0, 1.0);
    let hover = fb.hover.clamp(0.0, 1.0);
    let press = fb.press.clamp(0.0, 1.0);
    let strength = if active {
        (0.76 + 0.24 * hover.max(press)).min(1.0)
    } else {
        (hover * 0.92 + press * 0.35).clamp(0.0, 1.0)
    };
    if strength <= 0.01 || a <= 0.01 || r.w <= 2.0 || r.h <= 2.0 {
        return;
    }
    let scale = 1.0 + 0.03 * hover + 0.045 * press;
    let bw = (r.w * scale * (1.0 + fb.squeeze[0] * 0.45)).max(4.0);
    let bh = (r.h * scale * (1.0 + fb.squeeze[1] * 0.45)).max(4.0);
    let (rcx, rcy) = r.centre();
    let bx = rcx - bw * 0.5 + fb.pull[0] * 0.35;
    let by = rcy - bh * 0.5 + fb.pull[1] * 0.35;
    let rad = bh.min(bw) * 0.5;
    let b = bounds(point(px(bx), px(by)), size(px(bw), px(bh)));
    let vis = strength * a;

    // Subtle lift shadow so the transparent droplet separates cleanly from the dock glass.
    window.paint_drop_shadows(
        b,
        Corners::all(px(rad)),
        &[gpui::BoxShadow::new(
            px(0.0),
            px(1.5 + 1.0 * press),
            Hsla::from(rgb(0x00_00_00)).opacity((if light_panel { 0.09 } else { 0.18 }) * vis),
        )
        .blur_radius(px(6.0 + 2.0 * press))],
    );

    let (top_fill, bot_fill, rim) = if danger && (hover > 0.02 || press > 0.02) {
        (
            Hsla::from(rgb(0xFF_45_3A)).opacity(0.20 * vis),
            Hsla::from(rgb(0xFF_45_3A)).opacity(0.08 * vis),
            Hsla::from(rgb(0xFF_69_61)).opacity(0.46 * vis),
        )
    } else if active {
        (
            chrome::accent_rgb(accent_hex, (if light_panel { 0.16 } else { 0.22 }) * vis),
            chrome::accent_rgb(accent_hex, (if light_panel { 0.07 } else { 0.10 }) * vis),
            chrome::accent_rgb(accent_hex, (if light_panel { 0.40 } else { 0.48 }) * vis),
        )
    } else if light_panel {
        (
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.50 * vis),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.16 * vis),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.76 * vis),
        )
    } else {
        (
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.14 * vis),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.03 * vis),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.32 * vis),
        )
    };
    window.paint_quad(quad(
        b,
        Corners::all(px(rad)),
        linear_gradient(
            155.0 + fb.focus[0] * 28.0,
            linear_color_stop(top_fill, 0.0),
            linear_color_stop(bot_fill, 1.0),
        ),
        Edges::all(px(0.95)),
        rim,
        BorderStyle::Solid,
    ));
    // Crisp top meniscus specular crescent tracking pointer focus.
    if bw > 8.0 && bh > 8.0 {
        let sheen_a = if light_panel { 0.44 } else { 0.20 } * vis;
        window.paint_quad(quad(
            bounds(
                point(px(bx + 1.0), px(by + 1.0)),
                size(px((bw - 2.0).max(0.0)), px((bh - 2.0).max(0.0))),
            ),
            Corners::all(px((rad - 1.0).max(0.0))),
            linear_gradient(
                165.0 + fb.focus[0] * 24.0,
                linear_color_stop(Hsla::from(rgb(0xFF_FF_FF)).opacity(sheen_a), 0.0),
                linear_color_stop(Hsla::from(rgb(0xFF_FF_FF)).opacity(0.0), 0.44),
            ),
            Edges::default(),
            Hsla::default(),
            BorderStyle::Solid,
        ));
    }
}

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

pub const COMPACT_SEARCH_BAR_H: f32 = 46.0;
pub const COMPACT_SEARCH_ROW_H: f32 = 48.0;

#[derive(Clone, Copy, Debug)]
pub struct CompactSearchLayout {
    pub rect: Box4,
    pub radius: f32,
    pub input_rect: Box4,
    pub submit_rect: Box4,
    pub list_rect: Option<Box4>,
    pub capacity: usize,
}

/// Computes the streamlined main-window manual search capsule:
/// a single 46px Liquid Glass pill before searching, expanding cleanly when results or status appear.
pub fn compute_compact_search_layout(
    anchor: Box4,
    expand_right: bool,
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
    let h = (COMPACT_SEARCH_BAR_H + body_h).min((win_h - 16.0).max(COMPACT_SEARCH_BAR_H));
    let radius = if !has_body { h * 0.5 } else { 20.0 };
    let x = if expand_right {
        anchor.x.clamp(8.0, (win_w - w - 8.0).max(8.0))
    } else {
        (anchor.right() - w).clamp(8.0, (win_w - w - 8.0).max(8.0))
    };
    let y = if anchor.y >= h + 16.0 {
        anchor.y - h - 8.0
    } else {
        (anchor.bottom() + 8.0).min((win_h - h - 8.0).max(8.0))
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

// ---------------------------------------------------------------------------
// Shared Concentric Capsule Primitives (Desktop Lyrics & Wallpaper Mode)
// ---------------------------------------------------------------------------

/// Paints the leading Close (`×`) or Back (`<`) circular anchor button and its hairline divider.
#[allow(clippy::too_many_arguments)]
pub(in crate::player) fn paint_dock_anchor_and_div(
    window: &mut Window,
    cx: &App,
    btn_r: Box4,
    div_x: f32,
    bar_y: f32,
    bar_h: f32,
    is_close: bool,
    light_panel: bool,
    fb: Feedback,
    alpha: f32,
) {
    let a = alpha.clamp(0.0, 1.0);
    paint_liquid_bubble_shell(window, btn_r, fb, false, false, light_panel, 0x0A_84_FF, a);
    let (acx, acy) = btn_r.centre();
    let sz = if is_close { 13.0 } else { 15.0 };
    icons::paint_elastic(
        window,
        cx,
        if is_close { Icon::Close } else { Icon::ArrowLeft },
        Box4::new(acx - sz * 0.5, acy - sz * 0.5, sz, sz),
        chrome::text((0.56 + 0.36 * fb.hover) * a),
        fb,
    );
    chrome::fill_round(
        window,
        div_x,
        bar_y + (bar_h - 18.0) * 0.5,
        0.85,
        18.0,
        0.4,
        chrome::text(0.10 * a),
    );
}

/// Paints a Root-page capsule tile with icon, label, and optional 8.5px micro sub-caption.
#[allow(clippy::too_many_arguments)]
pub(in crate::player) fn paint_dock_root_tile(
    window: &mut Window,
    cx: &App,
    r: Box4,
    icon: Icon,
    label: &str,
    sub_label: Option<&str>,
    active: bool,
    danger: bool,
    light_panel: bool,
    accent_hex: u32,
    fb: Feedback,
    alpha: f32,
) {
    let a = alpha.clamp(0.0, 1.0);
    paint_liquid_bubble_shell(window, r, fb, active, danger, light_panel, accent_hex, a);
    let fg = if danger && fb.hover > 0.05 {
        Hsla::from(rgb(0xFF_45_3A)).opacity(0.95 * a)
    } else if active {
        chrome::accent_rgb(accent_hex, 0.96 * a)
    } else {
        chrome::text((0.84 + 0.14 * fb.hover) * a)
    };
    let (cx_r, _) = r.centre();
    let has_sub = sub_label.is_some_and(|s| !s.is_empty());
    let icon_sz = if has_sub { 16.0_f32 } else { 18.0_f32 };
    let iy = if has_sub { r.y + 4.0 } else { r.y + 6.0 };
    let hop = fb.hop.clamp(-0.08, 0.16);
    let content_dx = fb.pull[0] * 0.42;
    let content_dy = fb.pull[1] * 0.42 - hop * 1.8;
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
    let lbl_y = if has_sub { r.y + 21.5 } else { r.y + 26.5 };
    let lbl_col = if danger && fb.hover > 0.05 {
        fg
    } else if active {
        fg
    } else {
        chrome::text((0.74 + 0.22 * fb.hover) * a)
    };
    chrome::paint_text_box_centred(
        window,
        label,
        Box4::new(r.x + content_dx, lbl_y + content_dy, r.w, 13.5),
        10.5,
        if active { 560.0 } else { 500.0 },
        lbl_col,
    );
    if let Some(sub) = sub_label.filter(|s| !s.is_empty()) {
        let sub_col = if active {
            chrome::accent_rgb(accent_hex, 0.80 * a)
        } else {
            chrome::text(0.46 * a)
        };
        chrome::paint_text_box_centred(
            window,
            sub,
            Box4::new(
                r.x + 1.0 + content_dx,
                r.y + 34.5 + content_dy,
                (r.w - 2.0).max(16.0),
                10.5,
            ),
            8.8,
            480.0,
            sub_col,
        );
    }
}

/// Paints an inline pill stepper (`[ −  value  + ]`) matching `MoreDockPage::Sync`.
#[allow(clippy::too_many_arguments)]
pub(in crate::player) fn paint_dock_stepper_well(
    window: &mut Window,
    well: Box4,
    minus: Box4,
    value_r: Box4,
    plus: Box4,
    highlighted: bool,
    label: &str,
    accent_hex: u32,
    light_panel: bool,
    minus_fb: Feedback,
    reset_fb: Feedback,
    plus_fb: Feedback,
    alpha: f32,
) {
    let a = alpha.clamp(0.0, 1.0);
    chrome::fill_round(window, well.x, well.y, well.w, well.h, well.h * 0.5, chrome::text(0.065 * a));
    for (r, fb, sym) in [(minus, minus_fb, "−"), (plus, plus_fb, "+")] {
        paint_liquid_bubble_shell(window, r, fb, false, false, light_panel, accent_hex, a);
        chrome::paint_text_box_centred(
            window,
            sym,
            Box4::new(r.x + fb.pull[0] * 0.35, r.y + fb.pull[1] * 0.35, r.w, r.h),
            15.0,
            560.0,
            chrome::text(0.88 * a),
        );
    }
    if highlighted && (reset_fb.hover > 0.01 || reset_fb.press > 0.01) {
        let vr = Box4::new(
            value_r.x + 1.0,
            value_r.y + 2.0,
            (value_r.w - 2.0).max(16.0),
            (value_r.h - 4.0).max(16.0),
        );
        paint_liquid_bubble_shell(
            window,
            vr,
            reset_fb,
            false,
            false,
            light_panel,
            accent_hex,
            a,
        );
    }
    let val_col = if highlighted {
        chrome::accent_rgb(accent_hex, 0.96 * a)
    } else {
        chrome::text(0.88 * a)
    };
    chrome::paint_text_box_centred(window, label, value_r, 11.5, 620.0, val_col);
}

/// Paints an inline 3-option `SegmentedLens` pill selector (`横排|竖排|任务栏`, `1行|2行|3行`, `经典|融合|隐藏`).
#[allow(clippy::too_many_arguments)]
pub(in crate::player) fn paint_dock_segmented_3(
    window: &mut Window,
    seg_well: Box4,
    labels: [&str; 3],
    active_slot: usize,
    lens_rect: Box4,
    swell: f32,
    accent_hex: u32,
    alpha: f32,
    mut slot_fb: impl FnMut(usize) -> Feedback,
) {
    let a = alpha.clamp(0.0, 1.0);
    chrome::paint_segmented_well(window, seg_well, seg_well.h * 0.5, a);
    let (rest_alpha, _) = chrome::segmented_crossfade(swell);
    chrome::paint_segmented_rest_pill(
        window,
        lens_rect,
        lens_rect.h * 0.5,
        accent_hex,
        rest_alpha,
        a,
    );
    let cell_w = seg_well.w / 3.0;
    for (i, &label) in labels.iter().enumerate() {
        let sx = seg_well.x + i as f32 * cell_w;
        let sw = if i == 2 { seg_well.right() - sx } else { cell_w };
        let r = Box4::new(sx, seg_well.y, sw, seg_well.h);
        let fb = slot_fb(i);
        let selected = i == active_slot;
        if !selected && fb.hover > 0.01 {
            chrome::fill_round(
                window,
                r.x + 1.5,
                r.y + 1.5,
                (r.w - 3.0).max(4.0),
                (r.h - 3.0).max(4.0),
                ((r.h - 3.0) * 0.5).max(2.0),
                chrome::text(0.08 * fb.hover * a),
            );
        }
        let col = if selected {
            chrome::segmented_active_text_blended(accent_hex, rest_alpha, 0.98 * a)
        } else {
            chrome::text((0.68 + 0.24 * fb.hover) * a)
        };
        chrome::paint_text_box_centred(
            window,
            label,
            r,
            11.5,
            if selected { 560.0 } else { 490.0 },
            col,
        );
    }
    if swell > 0.005 {
        let active_fb = slot_fb(active_slot.min(2));
        chrome::paint_segmented_lens_styled(
            window,
            lens_rect,
            lens_rect.h * 0.5,
            swell,
            active_fb,
            a,
            false,
        );
    }
}

/// Paints a compact capsule toggle pill (`动态`, `长句滚动`) with unified Liquid Glass bubble styling.
#[allow(clippy::too_many_arguments)]
pub(in crate::player) fn paint_dock_pill_toggle(
    window: &mut Window,
    r: Box4,
    label: &str,
    on: bool,
    accent_hex: u32,
    light_panel: bool,
    fb: Feedback,
    alpha: f32,
) {
    let a = alpha.clamp(0.0, 1.0);
    paint_liquid_bubble_shell(window, r, fb, on, false, light_panel, accent_hex, a);
    let col = if on {
        if light_panel {
            chrome::accent_rgb(accent_hex, 0.96 * a)
        } else {
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.96 * a)
        }
    } else {
        chrome::text((0.68 + 0.24 * fb.hover) * a)
    };
    chrome::paint_text_box_centred(
        window,
        label,
        Box4::new(r.x + fb.pull[0] * 0.35, r.y + fb.pull[1] * 0.35, r.w, r.h),
        11.5,
        if on { 560.0 } else { 490.0 },
        col,
    );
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
    let has_track = !track_title.trim().is_empty() && track_title != "未在播放";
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
        card_h + 2.0,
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
