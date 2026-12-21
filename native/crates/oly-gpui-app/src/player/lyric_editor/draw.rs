use gpui_kit::{bounds, fill, point, px, rgb, size, ContentMask, Hsla, Pixels, Window};
use oly_ui::chrome;

use crate::player::model::Box4;

pub(super) fn hex_hsla(hex: u32, alpha: f32) -> Hsla {
    let mut c: Hsla = rgb(hex).into();
    c.a = alpha.clamp(0.0, 1.0);
    c
}

pub(super) fn clip_box(a: Box4, b: Box4) -> Option<Box4> {
    let x0 = a.x.max(b.x);
    let y0 = a.y.max(b.y);
    let x1 = a.right().min(b.right());
    let y1 = a.bottom().min(b.bottom());
    (x1 > x0 && y1 > y0).then(|| Box4::new(x0, y0, x1 - x0, y1 - y0))
}

pub(super) fn content_mask(r: Box4) -> ContentMask<Pixels> {
    ContentMask {
        bounds: bounds(point(px(r.x), px(r.y)), size(px(r.w.max(0.0)), px(r.h.max(0.0)))),
    }
}

pub(super) fn draw_rect(window: &mut Window, r: Box4, radius: f32, hex: u32, alpha: f32) {
    if r.w <= 0.0 || r.h <= 0.0 {
        return;
    }
    let mut q = fill(
        bounds(point(px(r.x), px(r.y)), size(px(r.w), px(r.h))),
        hex_hsla(hex, alpha),
    );
    q.corner_radii = gpui_kit::Corners::all(px(radius));
    window.paint_quad(q);
}

pub(super) fn draw_border(window: &mut Window, r: Box4, radius: f32, hex: u32, alpha: f32, width: f32) {
    if r.w <= 0.0 || r.h <= 0.0 {
        return;
    }
    let mut q = fill(
        bounds(point(px(r.x), px(r.y)), size(px(r.w), px(r.h))),
        gpui_kit::transparent_black(),
    );
    q.corner_radii = gpui_kit::Corners::all(px(radius));
    q.border_widths = gpui_kit::Edges::all(px(width));
    q.border_color = hex_hsla(hex, alpha);
    window.paint_quad(q);
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_label(
    window: &mut Window,
    x: f32,
    y: f32,
    width: f32,
    text: &str,
    font_size: f32,
    hex: u32,
    alpha: f32,
    bold: bool,
) {
    chrome::paint_text_fitted_vcentred(
        window,
        text,
        x,
        y + font_size * 0.62,
        width.max(10.0),
        font_size,
        if bold { 600.0 } else { 400.0 },
        hex_hsla(hex, alpha),
    );
}

pub(super) fn draw_label_centered(
    window: &mut Window,
    r: Box4,
    text: &str,
    font_size: f32,
    hex: u32,
    alpha: f32,
    bold: bool,
) {
    chrome::paint_text_box_centred(
        window,
        text,
        r,
        font_size,
        if bold { 600.0 } else { 400.0 },
        hex_hsla(hex, alpha),
    );
}

#[allow(clippy::too_many_arguments)]
pub(super) fn draw_label_right(
    window: &mut Window,
    right_x: f32,
    y: f32,
    max_width: f32,
    text: &str,
    font_size: f32,
    hex: u32,
    alpha: f32,
    bold: bool,
) {
    let weight = if bold { 600.0 } else { 400.0 };
    let color = hex_hsla(hex, alpha);
    let run = chrome::text_run(text.len(), weight, color);
    let laid = window.text_system().layout_line(
        &gpui_kit::SharedString::from(text.to_string()),
        px(font_size),
        &[run],
        None,
    );
    let w = f32::from(laid.width).min(max_width.max(10.0));
    chrome::paint_text_fitted_vcentred(
        window,
        text,
        right_x - w,
        y + font_size * 0.62,
        w.max(10.0),
        font_size,
        weight,
        color,
    );
}

pub(super) fn fmt_ruler_short(ms: i64) -> String {
    let c = ms.max(0);
    let m = c / 60_000;
    let s = (c % 60_000) / 1_000;
    let tenth = (c % 1_000) / 100;
    if tenth == 0 {
        format!("{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}.{tenth}")
    }
}

pub(super) fn choose_ruler_step_ms(px_per_sec: f32) -> i64 {
    let candidates = [100_i64, 200, 500, 1000, 2000, 5000, 10_000, 15_000, 30_000];
    for step in candidates {
        if (step as f32 / 1000.0) * px_per_sec >= 68.0 {
            return step;
        }
    }
    30_000
}

pub(super) fn snap_to_step(ms: i64, step_ms: i64, threshold_ms: i64) -> Option<i64> {
    let snapped = ((ms + step_ms / 2) / step_ms) * step_ms;
    ((ms - snapped).abs() <= threshold_ms).then_some(snapped.max(0))
}

