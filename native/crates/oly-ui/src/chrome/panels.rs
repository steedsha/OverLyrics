use gpui_kit::*;
use super::*;

/// Subtle horizontal divider line inside liquid glass menus and dialogs.
pub fn paint_menu_divider(window: &mut Window, x: f32, y: f32, width: f32, opacity: f32) {
    fill_round(window, x, y, width.max(1.0), 0.75, 0.35, text(0.08 * opacity));
}

/// Optional trailing indicator for [`paint_menu_row`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MenuRowTrailing {
    None,
    Chevron,
    Checkmark,
}

/// Visual options for [`paint_menu_row`].
#[derive(Clone, Copy, Debug)]
pub struct MenuRowStyle {
    pub radius: f32,
    pub font_size: f32,
    pub icon_size: f32,
    pub icon_inset: f32,
    pub label_inset: f32,
    pub interactive: bool,
    pub selected: bool,
    pub danger: bool,
    pub trailing: MenuRowTrailing,
}

impl Default for MenuRowStyle {
    fn default() -> Self {
        Self {
            radius: 11.0,
            font_size: 12.0,
            icon_size: 15.0,
            icon_inset: 10.0,
            label_inset: 32.0,
            interactive: true,
            selected: false,
            danger: false,
            trailing: MenuRowTrailing::None,
        }
    }
}

/// Unified menu/popover row primitive used across tray, desktop lyrics, and
/// wallpaper popovers. Keeps icon rendering injected so `oly-ui` stays free of
/// application icon tables.
#[allow(clippy::too_many_arguments)]
pub fn paint_menu_row(
    window: &mut Window,
    r: crate::geometry::Box4,
    label: &str,
    f: crate::interaction::Feedback,
    accent_hex: u32,
    opacity: f32,
    style: MenuRowStyle,
    paint_icon: impl FnOnce(&mut Window, crate::geometry::Box4, Hsla),
) {
    let clear = is_clear_glass();
    let red_hover = style.danger && f.hover > 0.05;
    if style.interactive {
        if style.danger && (f.hover > 0.01 || f.press > 0.01) {
            let hover_bg = Hsla::from(rgb(0xFF3B30))
                .opacity((0.12 * f.hover + 0.06 * f.press) * opacity);
            fill_round(window, r.x, r.y, r.w, r.h, style.radius, hover_bg);
        } else if clear {
            let active_a = (if style.selected { 1.0_f32 } else { 0.0_f32 }).max(f.hover).max(f.press);
            if active_a > 0.01 {
                let fill_a = (if style.selected { 0.20 } else { 0.15 * f.hover + 0.08 * f.press }) * opacity;
                let rim_a = (if style.selected { 0.38 } else { 0.30 * f.hover + 0.12 * f.press }) * opacity;
                window.paint_quad(quad(
                    bounds(point(px(r.x), px(r.y)), size(px(r.w), px(r.h))),
                    Corners::all(px(style.radius)),
                    Hsla::from(rgb(0xFF_FF_FF)).opacity(fill_a.min(0.32)),
                    Edges::all(px(0.8)),
                    Hsla::from(rgb(0xFF_FF_FF)).opacity(rim_a.min(0.48)),
                    BorderStyle::Solid,
                ));
            }
        } else {
            control_surface_alpha_radius(window, r, f, style.selected, opacity, style.radius);
        }
    }
    if style.icon_size > 0.0 {
        let icon_col = if red_hover {
            Hsla::from(rgb(0xFF3B30)).opacity((0.90 + 0.08 * f.hover) * opacity)
        } else if style.selected && style.trailing == MenuRowTrailing::Checkmark {
            accent_rgb(accent_hex, 0.95 * opacity)
        } else {
            text((0.56 + 0.25 * f.hover) * opacity)
        };
        let icon_rect = crate::geometry::Box4::new(
            r.x + style.icon_inset,
            r.y + (r.h - style.icon_size) * 0.5,
            style.icon_size,
            style.icon_size,
        );
        paint_icon(window, icon_rect, icon_col);
    }
    let label_col = if red_hover {
        Hsla::from(rgb(0xFF3B30)).opacity((0.92 + 0.06 * f.hover) * opacity)
    } else if style.selected {
        text(0.96 * opacity)
    } else {
        text((0.88 + 0.08 * f.hover) * opacity)
    };
    let weight = if style.selected { 600.0 } else { 500.0 };
    paint_text_vcentred(
        window,
        label,
        r.x + style.label_inset,
        r.centre().1,
        style.font_size,
        weight,
        label_col,
    );
    match style.trailing {
        MenuRowTrailing::None => {}
        MenuRowTrailing::Chevron => {
            chevron(
                window,
                r.right() - 15.0,
                r.y + (r.h - 8.0) * 0.5,
                text((0.36 + 0.30 * f.hover) * opacity),
            );
        }
        MenuRowTrailing::Checkmark => {
            paint_text_vcentred(
                window,
                "✓",
                r.right() - 20.0,
                r.centre().1,
                12.5,
                650.0,
                accent_rgb(accent_hex, 0.95 * opacity),
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
pub fn paint_glass_button(
    window: &mut Window,
    r: crate::geometry::Box4,
    label: &str,
    accent_hex: u32,
    primary: bool,
    danger: bool,
    f: crate::interaction::Feedback,
    opacity: f32,
) {
    let press = f.press.max(0.0);
    let w = (r.w * (1.0 + f.squeeze[0] - 0.018 * press)).max(12.0);
    let h = (r.h * (1.0 + f.squeeze[1] - 0.024 * press)).max(12.0);
    let x = r.x + (r.w - w) * 0.5 + f.pull[0];
    let y = r.y + (r.h - h) * 0.5 + f.pull[1];
    let radius = (h * 0.34).clamp(7.0, 10.0);
    let light = is_light_theme();
    let clear = is_clear_glass();

    let (top_col, bot_col, border_col, label_col) = if danger {
        let red = Hsla::from(rgb(0xFF_45_3A));
        let top_a = (if clear { 0.16 } else if light { 0.14 } else { 0.22 } + 0.08 * f.hover + 0.06 * press) * opacity;
        let bot_a = (if clear { 0.06 } else if light { 0.08 } else { 0.12 } + 0.04 * f.hover) * opacity;
        let rim = red.opacity((if clear { 0.48 } else { 0.36 } + 0.24 * f.hover + 0.14 * f.flash) * opacity);
        let fg = Hsla::from(rgb(if light { 0xC9_2A_22 } else { 0xFF_69_61 })).opacity(0.96 * opacity);
        (red.opacity(top_a), red.opacity(bot_a), rim, fg)
    } else if primary {
        let base_a = if clear { 0.68 } else if light { 0.90 } else { 0.72 };
        let top = accent_rgb(accent_hex, (base_a + 0.08 * f.hover + 0.06 * f.flash).clamp(0.0, 1.0) * opacity);
        let bot = accent_rgb(accent_hex, (base_a - 0.14 + 0.06 * f.hover).clamp(0.0, 1.0) * opacity);
        let rim = Hsla::from(rgb(0xFF_FF_FF)).opacity((if clear { 0.62 } else if light { 0.32 } else { 0.26 } + 0.16 * f.hover) * opacity);
        let fg = if clear {
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.98 * opacity)
        } else {
            accent_contrast_text(accent_hex, 0.98 * opacity)
        };
        (top, bot, rim, fg)
    } else if clear {
        let top = Hsla::from(rgb(0xFF_FF_FF)).opacity((0.15 + 0.10 * f.hover + 0.06 * press) * opacity);
        let bot = Hsla::from(rgb(0xFF_FF_FF)).opacity((0.06 + 0.06 * f.hover) * opacity);
        let rim = Hsla::from(rgb(0xFF_FF_FF)).opacity((0.32 + 0.16 * f.hover + 0.08 * press) * opacity);
        let fg = text((0.92 + 0.08 * f.hover).min(1.0) * opacity);
        (top, bot, rim, fg)
    } else if light {
        let top = Hsla::from(rgb(0xFF_FF_FF)).opacity((0.82 + 0.12 * f.hover + 0.06 * press) * opacity);
        let bot = Hsla::from(rgb(0xE8_EE_F7)).opacity((0.68 + 0.10 * f.hover) * opacity);
        let rim = themed_border((0.14 + 0.14 * f.hover + 0.12 * press + 0.10 * f.flash) * opacity);
        let fg = text((0.88 + 0.10 * f.hover).min(1.0) * opacity);
        (top, bot, rim, fg)
    } else {
        let top = text((0.12 + 0.08 * f.hover + 0.06 * press + 0.08 * f.flash).min(1.0) * opacity);
        let bot = text((0.05 + 0.05 * f.hover + 0.03 * press).min(1.0) * opacity);
        let rim = text((0.18 + 0.20 * f.hover + 0.14 * press + 0.14 * f.flash).min(1.0) * opacity);
        let fg = text((0.90 + 0.08 * f.hover).min(1.0) * opacity);
        (top, bot, rim, fg)
    };

    let btn_box = crate::geometry::Box4::new(x, y, w, h);
    paint_pseudo3d_shadow(window, btn_box, radius, f.pull, opacity);
    paint_perspective_round_box(
        window,
        btn_box,
        radius,
        f.pull,
        linear_gradient(
            180.0,
            linear_color_stop(top_col, 0.0),
            linear_color_stop(bot_col, 1.0),
        ),
        0.85,
        border_col,
    );
    paint_pseudo3d_tilt_sheen(window, btn_box, radius, f.pull, opacity);
    paint_text_box_centred(window, label, btn_box, 12.0, 580.0, label_col);
}

/// Paints a recessed liquid-glass text input field with centred text, scrolling overflow, and caret.
#[allow(clippy::too_many_arguments)]
pub fn paint_glass_input(
    window: &mut Window,
    r: crate::geometry::Box4,
    placeholder: &str,
    raw: &str,
    secret: bool,
    active: bool,
    caret_visible: bool,
    accent_hex: u32,
    opacity: f32,
) {
    let end = raw.chars().count();
    paint_glass_input_selectable(
        window,
        r,
        placeholder,
        raw,
        secret,
        active,
        caret_visible,
        end,
        None,
        accent_hex,
        opacity,
    );
}

/// Paints a recessed liquid-glass text input field with drag-selection highlight and positioned caret.
#[allow(clippy::too_many_arguments)]
pub fn paint_glass_input_selectable(
    window: &mut Window,
    r: crate::geometry::Box4,
    placeholder: &str,
    raw: &str,
    secret: bool,
    active: bool,
    caret_visible: bool,
    caret_char: usize,
    selection: Option<(usize, usize)>,
    accent_hex: u32,
    opacity: f32,
) {
    let light = is_light_theme();
    let clear = is_clear_glass();
    let radius = (r.h * 0.28).clamp(7.0, 9.5);
    let (top_col, bot_col) = if clear {
        let top_a = if active { 0.18 } else { 0.11 };
        let bot_a = if active { 0.10 } else { 0.06 };
        (
            Hsla::from(rgb(0xFF_FF_FF)).opacity(top_a * opacity),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(bot_a * opacity),
        )
    } else if light {
        let top_a = if active { 0.94 } else { 0.78 };
        let bot_a = if active { 0.90 } else { 0.72 };
        (
            Hsla::from(rgb(0xFF_FF_FF)).opacity(top_a * opacity),
            Hsla::from(rgb(0xF3_F6_FB)).opacity(bot_a * opacity),
        )
    } else {
        let a_top = if active { 0.16 } else { 0.09 };
        let a_bot = if active { 0.10 } else { 0.05 };
        (
            Hsla::from(rgb(0x0A_0C_10)).opacity(a_top * 2.2 * opacity),
            text(a_bot * opacity),
        )
    };
    let border_col = if active {
        accent_rgb(accent_hex, 0.96 * opacity)
    } else if clear {
        Hsla::from(rgb(0xFF_FF_FF)).opacity(0.32 * opacity)
    } else {
        themed_border((if light { 0.13 } else { 0.18 }) * opacity)
    };
    window.paint_quad(quad(
        bounds(point(px(r.x), px(r.y)), size(px(r.w), px(r.h))),
        Corners::all(px(radius)),
        linear_gradient(
            180.0,
            linear_color_stop(top_col, 0.0),
            linear_color_stop(bot_col, 1.0),
        ),
        Edges::all(px(if active { 2.0 } else { 0.85 })),
        border_col,
        BorderStyle::Solid,
    ));

    let shown = if secret && !raw.is_empty() {
        "•".repeat(raw.chars().count().min(48))
    } else if raw.is_empty() {
        placeholder.to_owned()
    } else {
        raw.to_owned()
    };
    let text_x = r.x + 10.0;
    let text_max_w = (r.w - 22.0).max(14.0);
    let text_w = measure(window, &shown, 12.0, 500.0).0;
    let draw_x = if !raw.is_empty() && text_w > text_max_w {
        text_x - (text_w - text_max_w)
    } else {
        text_x
    };
    let prefix_w = |window: &mut Window, char_idx: usize| -> f32 {
        if raw.is_empty() || char_idx == 0 {
            return 0.0;
        }
        let sub: String = shown.chars().take(char_idx).collect();
        measure(window, &sub, 12.0, 500.0).0
    };
    let mask = ContentMask {
        bounds: bounds(point(px(text_x), px(r.y + 1.0)), size(px(text_max_w), px((r.h - 2.0).max(1.0)))),
    };
    let sel_px = if active && !raw.is_empty() {
        selection.and_then(|(a, b)| {
            (a != b).then(|| {
                let (lo, hi) = (a.min(b), a.max(b));
                let x0 = draw_x + prefix_w(window, lo);
                let x1 = draw_x + prefix_w(window, hi);
                (x0, (x1 - x0).max(2.0))
            })
        })
    } else {
        None
    };
    let caret_px = if active && caret_visible && sel_px.is_none() {
        let clamped = caret_char.min(raw.chars().count());
        Some((draw_x + prefix_w(window, clamped) + 0.5).clamp(text_x, text_x + text_max_w))
    } else {
        None
    };
    window.with_content_mask(Some(mask), |window| {
        if let Some((sx, sw)) = sel_px {
            let sh = 17.0_f32.min((r.h - 8.0).max(10.0));
            fill_round(
                window,
                sx,
                r.y + (r.h - sh) * 0.5,
                sw,
                sh,
                3.5,
                accent_rgb(accent_hex, 0.24 * opacity),
            );
        }
        paint_text_vcentred(
            window,
            &shown,
            draw_x,
            r.centre().1,
            12.0,
            500.0,
            text((if raw.is_empty() { 0.42 } else { 0.94 }) * opacity),
        );
    });
    if let Some(caret_x) = caret_px {
        let caret_h = 15.0_f32.min((r.h - 10.0).max(10.0));
        fill_round(
            window,
            caret_x,
            r.y + (r.h - caret_h) * 0.5,
            1.5,
            caret_h,
            0.75,
            accent_rgb(accent_hex, 0.95 * opacity),
        );
    }
}

/// Paints a translucent sidecar / popover window frame matching [`crate::theme::ThemeMode`],
/// suitable for independent Win32 overlay popovers (color picker, volume, lyrics picker, close dialog).
pub fn paint_sidecar_glass_frame(
    window: &mut Window,
    r: crate::geometry::Box4,
    radius: f32,
    mode: crate::theme::ThemeMode,
    surface_alpha: f32,
) {
    let a = surface_alpha.clamp(0.0, 1.0);
    if a <= 0.005 {
        return;
    }
    let (bg, rim, sheen_top, lip_top) = match mode {
        crate::theme::ThemeMode::Light => (
            Hsla::from(rgb(0xFA_FC_FF)).opacity(0.76 * a),
            Hsla::from(rgb(0x00_00_00)).opacity(0.12 * a),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.24 * a),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.50 * a),
        ),
        crate::theme::ThemeMode::Dark => (
            Hsla::from(rgb(0x14_16_1C)).opacity(0.58 * a),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.18 * a),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.10 * a),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.24 * a),
        ),
        crate::theme::ThemeMode::Clear => (
            Hsla::from(rgb(0x12_14_1A)).opacity(0.32 * a),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.22 * a),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.12 * a),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.30 * a),
        ),
    };
    window.paint_quad(quad(
        bounds(point(px(r.x), px(r.y)), size(px(r.w), px(r.h))),
        Corners::all(px(radius)),
        bg,
        Edges::all(px(1.0)),
        rim,
        BorderStyle::Solid,
    ));
    if r.h > 8.0 && r.w > 8.0 {
        window.paint_quad(quad(
            bounds(
                point(px(r.x + 1.0), px(r.y + 1.0)),
                size(px((r.w - 2.0).max(0.0)), px((r.h - 2.0).max(0.0))),
            ),
            Corners::all(px((radius - 1.0).max(0.0))),
            linear_gradient(
                180.0,
                linear_color_stop(sheen_top, 0.0),
                linear_color_stop(Hsla::from(rgb(0xFF_FF_FF)).opacity(0.0), 0.55),
            ),
            Edges::default(),
            Hsla::default(),
            BorderStyle::Solid,
        ));
        let lip_inset = (radius * 0.7).clamp(6.0, (r.w * 0.4).max(6.0));
        if r.w > lip_inset * 2.0 + 4.0 {
            window.paint_quad(quad(
                bounds(
                    point(px(r.x + lip_inset), px(r.y + 1.0)),
                    size(px(r.w - lip_inset * 2.0), px(1.0)),
                ),
                Corners::all(px(0.5)),
                lip_top,
                Edges::default(),
                Hsla::default(),
                BorderStyle::Solid,
            ));
        }
    }
}

/// Paints a compact status/tag pill (e.g. `逐字`, `逐行`, `歌词模式`, `实时生效`).
pub fn paint_badge(
    window: &mut Window,
    r: crate::geometry::Box4,
    label: &str,
    accent_hex: Option<u32>,
    opacity: f32,
) {
    let a = opacity.clamp(0.0, 1.0);
    if a <= 0.01 {
        return;
    }
    let radius = (r.h * 0.34).clamp(5.0, r.h * 0.5);
    let clear = is_clear_glass();
    let (bg, border, fg) = if let Some(hex) = accent_hex {
        (
            accent_rgb(hex, (if clear { 0.16 } else { 0.13 }) * a),
            accent_rgb(hex, (if clear { 0.45 } else { 0.28 }) * a),
            accent_rgb(hex, 0.96 * a),
        )
    } else if clear {
        (
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.28 * a),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.68 * a),
            text(0.82 * a),
        )
    } else {
        (
            text(0.075 * a),
            themed_border(0.10 * a),
            text(0.68 * a),
        )
    };
    window.paint_quad(quad(
        bounds(point(px(r.x), px(r.y)), size(px(r.w), px(r.h))),
        Corners::all(px(radius)),
        bg,
        Edges::all(px(0.75)),
        border,
        BorderStyle::Solid,
    ));
    paint_text_box_centred(window, label, r, 11.0, 580.0, fg);
}

/// Formats a playback duration/position in milliseconds into `mm:ss` (or `h:mm:ss`).
pub fn format_time_mmss(ms: f64) -> String {
    let total_secs = if ms.is_finite() && ms > 0.0 {
        (ms / 1000.0).floor() as u64
    } else {
        0
    };
    let hours = total_secs / 3600;
    let mins = (total_secs % 3600) / 60;
    let secs = total_secs % 60;
    if hours > 0 {
        format!("{hours}:{mins:02}:{secs:02}")
    } else {
        format!("{mins:02}:{secs:02}")
    }
}

/// Paints a refined Liquid Glass toast capsule centred at `center_x` with top at `top_y`.
/// Features theme-adaptive gradient glass fill, soft elevation shadow, top specular sheen,
/// luminous accent status dot with outer halo, and subtle entrance/exit rise easing.
#[allow(clippy::too_many_arguments)]
pub fn paint_toast_pill_at(
    window: &mut Window,
    center_x: f32,
    top_y: f32,
    max_width: f32,
    msg: &str,
    accent_hex: u32,
    opacity: f32,
) {
    let a = opacity.clamp(0.0, 1.0);
    if a <= 0.008 || msg.is_empty() {
        return;
    }
    let font_size = 12.0_f32;
    let (tw, _) = measure(window, msg, font_size, 560.0);
    let max_w = max_width.max(96.0);
    let pill_w = (tw + 38.0).clamp(88.0, max_w);
    let pill_h = 30.0_f32;
    let radius = pill_h * 0.5;
    let rise = (1.0 - a) * 7.0;
    let pill_r = crate::geometry::Box4::new(
        (center_x - pill_w * 0.5).round(),
        (top_y + rise).round(),
        pill_w.round(),
        pill_h,
    );

    elevation(window, pill_r, radius, 0.30 * a);

    let (top_bg, bot_bg, border, top_sheen, fg) = if is_light_theme() {
        (
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.95 * a),
            Hsla::from(rgb(0xF1_F5_FB)).opacity(0.91 * a),
            Hsla::from(rgb(0x14_18_1F)).opacity(0.13 * a),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.85 * a),
            Hsla::from(rgb(0x14_18_1F)).opacity(0.92 * a),
        )
    } else if is_clear_glass() {
        (
            Hsla::from(rgb(0x18_1C_24)).opacity(0.74 * a),
            Hsla::from(rgb(0x0E_11_17)).opacity(0.66 * a),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.24 * a),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.32 * a),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.96 * a),
        )
    } else {
        (
            Hsla::from(rgb(0x20_23_2B)).opacity(0.94 * a),
            Hsla::from(rgb(0x14_16_1C)).opacity(0.92 * a),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.17 * a),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.22 * a),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.95 * a),
        )
    };

    window.paint_quad(quad(
        bounds(
            point(px(pill_r.x), px(pill_r.y)),
            size(px(pill_r.w), px(pill_r.h)),
        ),
        Corners::all(px(radius)),
        linear_gradient(
            180.0,
            linear_color_stop(top_bg, 0.0),
            linear_color_stop(bot_bg, 1.0),
        ),
        Edges::all(px(0.9)),
        border,
        BorderStyle::Solid,
    ));

    // Omit the 1px crown hairline — it rendered as a stray horizontal bar above the toast text.
    let _ = top_sheen;

    // Luminous accent indicator dot (soft outer halo + crisp core).
    let dot_cx = pill_r.x + 14.0;
    let dot_cy = pill_r.centre().1;
    fill_round(
        window,
        dot_cx - 6.0,
        dot_cy - 6.0,
        12.0,
        12.0,
        6.0,
        accent_rgb(accent_hex, 0.24 * a),
    );
    fill_round(
        window,
        dot_cx - 3.25,
        dot_cy - 3.25,
        6.5,
        6.5,
        3.25,
        accent_rgb(accent_hex, 0.96 * a),
    );

    paint_text_fitted_vcentred(
        window,
        msg,
        pill_r.x + 25.0,
        dot_cy,
        (pill_r.w - 37.0).max(32.0),
        font_size,
        560.0,
        fg,
    );
}

/// Paints a bottom-centered refined Liquid Glass toast inside `container`.
pub fn paint_toast_pill_in(
    window: &mut Window,
    container: crate::geometry::Box4,
    bottom_margin: f32,
    msg: &str,
    accent_hex: u32,
    opacity: f32,
) {
    let top_y = container.bottom() - 30.0 - bottom_margin;
    paint_toast_pill_at(
        window,
        container.centre().0,
        top_y,
        (container.w - 32.0).max(96.0),
        msg,
        accent_hex,
        opacity,
    );
}

/// Paints a bottom-centered auto-fading toast pill with an accent status dot.
pub fn paint_toast_pill(
    window: &mut Window,
    win_w: f32,
    y: f32,
    msg: &str,
    accent_hex: u32,
    opacity: f32,
) {
    paint_toast_pill_at(
        window,
        win_w * 0.5,
        y,
        (win_w - 48.0).max(120.0),
        msg,
        accent_hex,
        opacity,
    );
}

/// Computes a pill width that never rounds below the measured text width,
/// preventing subpixel `.round()` truncation (e.g. `00:32` -> `00:...`).
fn tooltip_pill_width(measured_w: f32, min_content_w: f32, pad_x: f32, container_w: f32) -> f32 {
    let content_w = measured_w.max(min_content_w).ceil() + 2.0;
    let max_w = (container_w - 12.0).max(36.0).floor();
    (content_w + pad_x * 2.0).ceil().min(max_w)
}

/// Paints a compact Liquid Glass tooltip or time-preview capsule anchored above `anchor`
/// (automatically flipping below if clipped by `bounds.y`, and clamped horizontally inside `bounds`).
pub fn paint_tooltip_pill(
    window: &mut Window,
    anchor: crate::geometry::Box4,
    container: crate::geometry::Box4,
    label: &str,
    opacity: f32,
) {
    paint_tooltip_pill_sized(window, anchor, container, label, None, opacity);
}

/// Same as [`paint_tooltip_pill`], optionally locking a stable minimum text width
/// measured from `min_width_sample` (e.g. `"88:88"` for progress scrub previews)
/// so proportional digits never jitter the bubble width while scrubbing.
pub fn paint_tooltip_pill_sized(
    window: &mut Window,
    anchor: crate::geometry::Box4,
    container: crate::geometry::Box4,
    label: &str,
    min_width_sample: Option<&str>,
    opacity: f32,
) {
    let a = opacity.clamp(0.0, 1.0);
    if a <= 0.01 || label.is_empty() {
        return;
    }
    let font_size = 11.0_f32;
    let (tw, _) = measure(window, label, font_size, 560.0);
    let min_tw = min_width_sample
        .map(|s| measure(window, s, font_size, 560.0).0)
        .unwrap_or(0.0);
    let pad_x = 9.0_f32;
    let pill_w = tooltip_pill_width(tw, min_tw, pad_x, container.w);
    let pill_h = 24.0_f32;
    let radius = 8.0_f32;
    let gap = 7.0_f32;
    let prefer_above = anchor.y - gap - pill_h >= container.y + 4.0;
    let base_y = if prefer_above {
        anchor.y - gap - pill_h
    } else {
        (anchor.bottom() + gap).min(container.bottom() - pill_h - 4.0)
    };
    let drift = (1.0 - a) * if prefer_above { 4.0 } else { -4.0 };
    let min_x = container.x + 6.0;
    let max_x = (container.right() - pill_w - 6.0).max(min_x);
    let x = (anchor.centre().0 - pill_w * 0.5).clamp(min_x, max_x);
    let tip_r = crate::geometry::Box4::new(x.round(), (base_y + drift).round(), pill_w, pill_h);

    elevation(window, tip_r, radius, 0.24 * a);
    let (top_bg, bot_bg, border, fg) = if is_light_theme() {
        (
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.94 * a),
            Hsla::from(rgb(0xF0_F4_FA)).opacity(0.90 * a),
            Hsla::from(rgb(0x14_18_1F)).opacity(0.13 * a),
            Hsla::from(rgb(0x14_18_1F)).opacity(0.90 * a),
        )
    } else if is_clear_glass() {
        (
            Hsla::from(rgb(0x16_1A_22)).opacity(0.78 * a),
            Hsla::from(rgb(0x0D1016)).opacity(0.70 * a),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.24 * a),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.96 * a),
        )
    } else {
        (
            Hsla::from(rgb(0x20_23_2B)).opacity(0.94 * a),
            Hsla::from(rgb(0x13_15_1B)).opacity(0.92 * a),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.18 * a),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.95 * a),
        )
    };

    window.paint_quad(quad(
        bounds(
            point(px(tip_r.x), px(tip_r.y)),
            size(px(tip_r.w), px(tip_r.h)),
        ),
        Corners::all(px(radius)),
        linear_gradient(
            180.0,
            linear_color_stop(top_bg, 0.0),
            linear_color_stop(bot_bg, 1.0),
        ),
        Edges::all(px(0.85)),
        border,
        BorderStyle::Solid,
    ));
    let avail_w = (tip_r.w - pad_x * 2.0).max(16.0);
    if tw <= avail_w + 0.5 {
        let text_x = tip_r.x + pad_x + ((avail_w - tw) * 0.5).max(0.0);
        paint_text_vcentred(window, label, text_x, tip_r.centre().1, font_size, 560.0, fg);
    } else {
        paint_text_fitted_vcentred(
            window,
            label,
            tip_r.x + pad_x,
            tip_r.centre().1,
            avail_w,
            font_size,
            560.0,
            fg,
        );
    }
}

/// Paints the clean 2-size scrollbar capsule (`2.2px` rest line -> `4.8px` hover/drag glass pill,
/// no oversized press expansion) adapting automatically to Light / Dark / Clear themes.
pub fn paint_scrollbar_capsule(
    window: &mut Window,
    thumb: crate::geometry::Box4,
    active: f32,
    press: f32,
    opacity: f32,
) {
    let a = opacity.clamp(0.0, 1.0);
    if a <= 0.01 {
        return;
    }
    let sb_r = thumb.w * 0.5;
    let light = is_light_theme();
    let clear = is_clear_glass();
    if active > 0.05 {
        if light && !clear {
            elevation(window, thumb, sb_r, 0.24 * active * a);
        }
        let top = Hsla::from(rgb(0xFF_FF_FF)).opacity(
            if !light {
                (0.48 + 0.14 * active) * a
            } else if clear {
                (0.56 + 0.20 * active) * a
            } else {
                (0.88 + 0.08 * active) * a
            },
        );
        let bot = Hsla::from(rgb(if !light { 0xD8_E0_F0 } else { 0xEC_F0_F7 })).opacity(
            if !light {
                (0.36 + 0.14 * active) * a
            } else if clear {
                (0.34 + 0.16 * active) * a
            } else {
                (0.80 + 0.08 * active) * a
            },
        );
        let rim = if !light || clear {
            Hsla::from(rgb(0xFF_FF_FF)).opacity((if clear { 0.72 } else { 0.28 } + 0.12 * press) * a)
        } else {
            Hsla::from(rgb(0x14_18_1F)).opacity((0.16 + 0.06 * press) * a)
        };
        window.paint_quad(quad(
            bounds(point(px(thumb.x), px(thumb.y)), size(px(thumb.w), px(thumb.h))),
            Corners::all(px(sb_r)),
            linear_gradient(180.0, linear_color_stop(top, 0.0), linear_color_stop(bot, 1.0)),
            Edges::all(px(0.8)),
            rim,
            BorderStyle::Solid,
        ));
    } else {
        let rest_col = if !light {
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.26 * a)
        } else {
            Hsla::from(rgb(0x14_18_1F)).opacity(0.24 * a)
        };
        fill_round(window, thumb.x, thumb.y, thumb.w, thumb.h, sb_r, rest_col);
    }
}

/// Paints a GPU-accelerated 2D HSV Saturation-Value plane + 6-stop Rainbow Hue bar with glass loupes.
pub fn paint_hsv_palette(
    window: &mut Window,
    sv_rect: crate::geometry::Box4,
    hue_rect: crate::geometry::Box4,
    hsv: (f32, f32, f32),
    opacity: f32,
) {
    let pure_hue = crate::color::hsv_to_rgb(hsv.0, 1.0, 1.0);
    // 1. Mathematically exact SV square in 2 GPU linear-gradient quads:
    //    Pass A: Horizontal White -> PureHue(H)
    window.paint_quad(quad(
        bounds(point(px(sv_rect.x), px(sv_rect.y)), size(px(sv_rect.w), px(sv_rect.h))),
        Corners::all(px(12.0)),
        linear_gradient(
            90.0,
            linear_color_stop(Hsla::from(rgb(0xFF_FF_FF)).opacity(opacity), 0.0),
            linear_color_stop(Hsla::from(rgb(pure_hue)).opacity(opacity), 1.0),
        ),
        Edges::default(),
        transparent_black(),
        BorderStyle::Solid,
    ));
    //    Pass B: Vertical Transparent -> Black (multiplies color by V = 1 - y)
    window.paint_quad(quad(
        bounds(point(px(sv_rect.x), px(sv_rect.y)), size(px(sv_rect.w), px(sv_rect.h))),
        Corners::all(px(12.0)),
        linear_gradient(
            180.0,
            linear_color_stop(Hsla::from(rgb(0x00_00_00)).opacity(0.0), 0.0),
            linear_color_stop(Hsla::from(rgb(0x00_00_00)).opacity(opacity), 1.0),
        ),
        Edges::all(px(1.0)),
        if is_clear_glass() {
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.68 * opacity)
        } else {
            themed_border(0.24 * opacity)
        },
        BorderStyle::Solid,
    ));

    // SV Loupe cursor
    let lx = sv_rect.x + sv_rect.w * hsv.1.clamp(0.0, 1.0);
    let ly = sv_rect.y + sv_rect.h * (1.0 - hsv.2.clamp(0.0, 1.0));
    let cur_rgb = crate::color::hsv_to_rgb(hsv.0, hsv.1, hsv.2);
    fill_round_subpixel(window, lx - 9.0, ly - 8.0, 18.0, 18.0, 9.0, Hsla::from(rgb(0x00_00_00)).opacity(0.32 * opacity));
    fill_round_subpixel(window, lx - 7.5, ly - 7.5, 15.0, 15.0, 7.5, Hsla::from(rgb(cur_rgb)).opacity(opacity));
    stroke_round(window, lx - 8.0, ly - 8.0, 16.0, 16.0, 8.0, 2.2, Hsla::from(rgb(0xFF_FF_FF)).opacity(0.98 * opacity));

    // 2. Mathematically exact 6-segment Rainbow Hue bar (0..360 deg)
    const HUE_STOPS: [u32; 7] = [
        0xFF_00_00, 0xFF_FF_00, 0x00_FF_00, 0x00_FF_FF, 0x00_00_FF, 0xFF_00_FF, 0xFF_00_00,
    ];
    let seg_w = hue_rect.w / 6.0;
    let r_hue = hue_rect.h * 0.5;
    for i in 0..6 {
        let sx = hue_rect.x + i as f32 * seg_w;
        let sw = if i == 5 {
            (hue_rect.right() - sx).max(1.0)
        } else {
            seg_w + 0.6
        };
        let corners = Corners {
            top_left: px(if i == 0 { r_hue } else { 0.0 }),
            bottom_left: px(if i == 0 { r_hue } else { 0.0 }),
            top_right: px(if i == 5 { r_hue } else { 0.0 }),
            bottom_right: px(if i == 5 { r_hue } else { 0.0 }),
        };
        window.paint_quad(quad(
            bounds(point(px(sx), px(hue_rect.y)), size(px(sw), px(hue_rect.h))),
            corners,
            linear_gradient(
                90.0,
                linear_color_stop(Hsla::from(rgb(HUE_STOPS[i])).opacity(opacity), 0.0),
                linear_color_stop(Hsla::from(rgb(HUE_STOPS[i + 1])).opacity(opacity), 1.0),
            ),
            Edges::default(),
            transparent_black(),
            BorderStyle::Solid,
        ));
    }
    stroke_round(
        window,
        hue_rect.x,
        hue_rect.y,
        hue_rect.w,
        hue_rect.h,
        r_hue,
        0.9,
        if is_clear_glass() {
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.68 * opacity)
        } else {
            themed_border(0.24 * opacity)
        },
    );

    // Hue thumb
    let hx = hue_rect.x + hue_rect.w * (hsv.0 / 360.0).clamp(0.0, 1.0);
    let hy = hue_rect.centre().1;
    fill_round_subpixel(window, hx - 9.5, hy - 8.5, 19.0, 19.0, 9.5, Hsla::from(rgb(0x00_00_00)).opacity(0.28 * opacity));
    fill_round_subpixel(window, hx - 8.5, hy - 8.5, 17.0, 17.0, 8.5, Hsla::from(rgb(pure_hue)).opacity(opacity));
    stroke_round(window, hx - 8.5, hy - 8.5, 17.0, 17.0, 8.5, 2.2, Hsla::from(rgb(0xFF_FF_FF)).opacity(0.98 * opacity));
}

#[cfg(test)]
mod time_format_tests {
    use super::{format_time_mmss, tooltip_pill_width};

    #[test]
    fn format_time_mmss_handles_zero_minutes_and_hours() {
        assert_eq!(format_time_mmss(-100.0), "00:00");
        assert_eq!(format_time_mmss(0.0), "00:00");
        assert_eq!(format_time_mmss(102_500.0), "01:42");
        assert_eq!(format_time_mmss(3_661_000.0), "1:01:01");
    }

    #[test]
    fn tooltip_pill_width_never_truncates_fractional_text_width() {
        let pad_x = 9.0;
        for measured in [28.1_f32, 30.4, 30.5, 31.49, 44.2] {
            let pill_w = tooltip_pill_width(measured, 0.0, pad_x, 800.0);
            assert!(
                pill_w - pad_x * 2.0 >= measured,
                "measured={measured} truncated inside pill_w={pill_w}"
            );
        }
        // Stable scrub template keeps narrow ("01:11") and wide ("00:48") times identical.
        let w_narrow = tooltip_pill_width(27.2, 33.4, pad_x, 800.0);
        let w_wide = tooltip_pill_width(33.1, 33.4, pad_x, 800.0);
        assert_eq!(w_narrow, w_wide);
    }
}
