//! Generic chrome primitives are re-exported from `oly-ui`; player-specific helpers live here.

use gpui::*;

pub use oly_ui::chrome::*;

/// Default transparent cover placeholder: rounded outline + centered music-note icon only.
pub fn cover_blank(
    window: &mut Window,
    cx: &App,
    r: super::model::Box4,
    radius: f32,
    alpha: f32,
    draw_border: bool,
) {
    cover_blank_ex(window, cx, r, radius, alpha, draw_border, 0.36, 0.0);
}

/// Cover placeholder with explicit icon scale ratio and vertical center offset (used by
/// `Mode::Album` idle so the note sits cleanly above the "未在播放" caption).
#[allow(clippy::too_many_arguments)]
pub fn cover_blank_ex(
    window: &mut Window,
    cx: &App,
    r: super::model::Box4,
    radius: f32,
    alpha: f32,
    draw_border: bool,
    icon_ratio: f32,
    offset_y: f32,
) {
    let a = alpha.clamp(0.0, 1.0);
    if a <= 0.005 {
        return;
    }
    let light = is_light_theme();
    let (top_fill, bot_fill, sheen, border, note) = if light {
        (
            Hsla::from(rgb(0x14_18_1F)).opacity(0.075 * a),
            Hsla::from(rgb(0x14_18_1F)).opacity(0.035 * a),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.22 * a),
            themed_border(0.18 * a),
            Hsla::from(rgb(0x1C_1E_22)).opacity(0.46 * a),
        )
    } else {
        (
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.105 * a),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.045 * a),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.14 * a),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.18 * a),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.56 * a),
        )
    };
    window.paint_quad(quad(
        bounds(point(px(r.x), px(r.y)), size(px(r.w), px(r.h))),
        Corners::all(px(radius)),
        linear_gradient(
            180.0,
            linear_color_stop(top_fill, 0.0),
            linear_color_stop(bot_fill, 1.0),
        ),
        Edges::all(px(if draw_border { 1.0 } else { 0.0 })),
        if draw_border { border } else { transparent_black() },
        BorderStyle::Solid,
    ));
    if r.w > 8.0 && r.h > 8.0 {
        window.paint_quad(quad(
            bounds(
                point(px(r.x + 1.0), px(r.y + 1.0)),
                size(px((r.w - 2.0).max(0.0)), px((r.h - 2.0).max(0.0))),
            ),
            Corners::all(px((radius - 1.0).max(0.0))),
            linear_gradient(
                180.0,
                linear_color_stop(sheen, 0.0),
                linear_color_stop(Hsla::from(rgb(0xFF_FF_FF)).opacity(0.0), 0.38),
            ),
            Edges::default(),
            Hsla::default(),
            BorderStyle::Solid,
        ));
    }
    let icon_sz = (r.w.min(r.h) * icon_ratio).clamp(16.0, 96.0);
    let (cx_r, cy_r) = r.centre();
    let cy_eff = cy_r + offset_y;
    super::icons::paint(
        window,
        cx,
        super::icons::Icon::MusicNote,
        super::model::Box4::new(cx_r - icon_sz * 0.5, cy_eff - icon_sz * 0.5, icon_sz, icon_sz),
        note,
    );
}
