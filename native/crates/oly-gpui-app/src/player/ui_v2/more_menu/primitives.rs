//! Shared Liquid Glass dock primitives, badges, and brand visual resolvers.

use gpui::{
    bounds, linear_color_stop, linear_gradient, point, px, quad, rgb, size, App, BorderStyle,
    Corners, Edges, Hsla, Window,
};
use oly_ui::chrome;
use oly_ui::geometry::Box4;
use oly_ui::interaction::Feedback;

use crate::player::icons::{self, Icon};
use crate::player::view::PickerEntry;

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

/// Canonical brand gradient and icon for a lyric source key.
pub(in crate::player) fn source_brand_visual(source: &str) -> Option<(u32, u32, Icon)> {
    Some(match source {
        "kugou" => (0x25_8C_FF, 0x00_68_E8, Icon::BrandKugou),
        "qq" => (0x24_C7_75, 0x0F_9D_58, Icon::BrandQqMusic),
        "netease" => (0xF0_22_38, 0xD3_00_20, Icon::BrandNetease),
        "apple" | "applemusic" | "am" => (0xFC_3C_44, 0xFA_23_3B, Icon::BrandAppleMusic),
        "amlldb" | "amll" => (0x8B_5C_F6, 0x6D_28_D9, Icon::BrandAmll),
        "lrclib" => (0x63_66_F1, 0x4F_46_E5, Icon::BrandLrclib),
        "custom" => (0x14_B8_A6, 0x0F_76_6E, Icon::BrandLocalLyric),
        _ => return None,
    })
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
    if entry.source == "custom" && entry.id.starts_with("edited-") {
        return (0x14_B8_A6, 0x0D_94_88, Icon::BrandEditedLyric, "已编辑".into());
    }
    if let Some((top, bot, icon)) = source_brand_visual(entry.source.as_str()) {
        let label = match entry.source.as_str() {
            "kugou" => "酷狗",
            "qq" => "QQ",
            "netease" => "网易云",
            "apple" | "applemusic" | "am" => "Apple",
            "amlldb" | "amll" => "AMLL",
            "lrclib" => "LRCLIB",
            "custom" => "本地",
            _ => "",
        };
        return (top, bot, icon, label.into());
    }
    let short: String = entry.title.chars().take(4).collect();
    (0x64_74_8B, 0x47_55_69, Icon::Lyrics, short)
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
    let ring = 1.4_f32;
    let total_w = w + ring * 2.0;
    let total_h = h + ring * 2.0;
    let x = cx_b - total_w * 0.5;
    let y = cy_b - total_h * 0.5;
    let rad = total_h * 0.5;
    // Draw cutout ring and inner gradient circle inside a single quad SDF so sub-pixel
    // hover hop/pull snapping can never detach the bright outer ring from the fill.
    window.paint_quad(quad(
        bounds(point(px(x), px(y)), size(px(total_w), px(total_h))),
        Corners::all(px(rad)),
        linear_gradient(
            180.0,
            linear_color_stop(Hsla::from(rgb(top_rgb)).opacity(0.98 * alpha), 0.0),
            linear_color_stop(Hsla::from(rgb(bot_rgb)).opacity(0.98 * alpha), 1.0),
        ),
        Edges::all(px(ring)),
        cutout_col,
        BorderStyle::Solid,
    ));
    if !label.is_empty() {
        chrome::paint_text_box_centred(
            window,
            label,
            Box4::new(x + ring, y + ring - 0.25, w, h),
            font_sz,
            560.0,
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.98 * alpha),
        );
    }
}

/// Paints refined corner badges attached to a 24px brand app icon:
/// - Top-right: native translation (`译`, emerald) or succeeded AI translation on the active source (`AI`, indigo/accent)
/// - Bottom-right: word-timed (`逐`, sky blue), or emerald playing dot for media tiles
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
        Hsla::from(rgb(0xEE_F2_F7)).opacity(0.98 * alpha)
    } else {
        Hsla::from(rgb(0x1E_20_26)).opacity(0.98 * alpha)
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
    let has_ai = !has_native && entry.selected && entry.ai_translated;

    // Top-right primary badge: native translation (`译`) or active AI translation (`AI`).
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

    // Bottom-right secondary badge: word-by-word (`逐`).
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
            "逐",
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

