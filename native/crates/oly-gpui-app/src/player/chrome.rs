//! Generic chrome primitives are re-exported from `oly-ui`; player-specific helpers live here.

use gpui_kit::*;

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
    let a = alpha.clamp(0.0, 1.0);
    if a <= 0.005 {
        return;
    }
    let light = is_light_theme();
    let (border, note) = if light {
        (
            themed_border(0.18 * a),
            Hsla::from(rgb(0x1C_1E_22)).opacity(0.36 * a),
        )
    } else {
        (
            text(0.22 * a),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.38 * a),
        )
    };
    if draw_border {
        stroke_round(window, r.x, r.y, r.w, r.h, radius, 1.0, border);
    }
    let icon_sz = (r.w.min(r.h) * 0.36).clamp(16.0, 96.0);
    let (cx_r, cy_r) = r.centre();
    super::icons::paint(
        window,
        cx,
        super::icons::Icon::MusicNote,
        super::model::Box4::new(cx_r - icon_sz * 0.5, cy_r - icon_sz * 0.5, icon_sz, icon_sz),
        note,
    );
}
