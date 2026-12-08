use gpui_kit::*;
use super::*;

/// A filled rounded rectangle.
pub fn fill_round(window: &mut Window, x: f32, y: f32, w: f32, h: f32, r: f32, bg: Hsla) {
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    window.paint_quad(quad(
        bounds(point(px(x), px(y)), size(px(w), px(h))),
        Corners::all(px(r)),
        bg,
        Edges::default(),
        Hsla::default(),
        BorderStyle::Solid,
    ));
}

/// A filled rounded rectangle without integer pixel edge snapping for silky dot scaling.
pub fn fill_round_subpixel(window: &mut Window, x: f32, y: f32, w: f32, h: f32, r: f32, bg: Hsla) {
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    window.paint_subpixel_quad(quad(
        bounds(point(px(x), px(y)), size(px(w), px(h))),
        Corners::all(px(r)),
        bg,
        Edges::default(),
        Hsla::default(),
        BorderStyle::Solid,
    ));
}

/// A rounded rectangle outline.
#[allow(clippy::too_many_arguments)]
pub fn stroke_round(
    window: &mut Window,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    r: f32,
    width: f32,
    color: Hsla,
) {
    if w <= 0.0 || h <= 0.0 {
        return;
    }
    window.paint_quad(quad(
        bounds(point(px(x), px(y)), size(px(w), px(h))),
        Corners::all(px(r)),
        color.opacity(0.0),
        Edges::all(px(width)),
        color,
        BorderStyle::Solid,
    ));
}

fn paint_polygon(window: &mut Window, points: Vec<Point<Pixels>>, color: Hsla) {
    if points.len() < 3 {
        return;
    }
    let mut builder = PathBuilder::fill();
    builder.add_polygon(&points, true);
    if let Ok(path) = builder.build() {
        window.paint_path(path, color);
    }
}

/// A crisp geometric `×` close icon centred exactly on `(cx, cy)`.
pub fn icon_close(window: &mut Window, cx: f32, cy: f32, size: f32, color: Hsla) {
    let half = size * 0.5;
    let stroke = (size * 0.13).clamp(1.2, 2.0);
    for (dx, dy) in [(half, half), (half, -half)] {
        let mut p = PathBuilder::stroke(px(stroke));
        p.move_to(point(px(cx - dx), px(cy - dy)));
        p.line_to(point(px(cx + dx), px(cy + dy)));
        if let Ok(path) = p.build() {
            window.paint_path(path, color);
        }
    }
}

/// Optically centred magnifying-glass search icon.
pub fn icon_search(window: &mut Window, cx: f32, cy: f32, size: f32, color: Hsla) {
    let r = size * 0.34;
    let stroke = (size * 0.115).clamp(1.35, 2.0);
    let ocx = cx - size * 0.08;
    let ocy = cy - size * 0.08;
    stroke_round(window, ocx - r, ocy - r, r * 2.0, r * 2.0, r, stroke, color);
    let diag = r * 0.72;
    let hx0 = ocx + diag;
    let hy0 = ocy + diag;
    let hx1 = ocx + r + size * 0.20;
    let hy1 = ocy + r + size * 0.20;
    let mut b = PathBuilder::stroke(px(stroke * 1.05));
    b.move_to(point(px(hx0), px(hy0)));
    b.line_to(point(px(hx1), px(hy1)));
    if let Ok(path) = b.build() {
        window.paint_path(path, color);
    }
}

/// A play triangle.
pub fn icon_play(window: &mut Window, x: f32, y: f32, size: f32, color: Hsla) {
    paint_polygon(
        window,
        vec![
            point(px(x + size * 0.16), px(y)),
            point(px(x + size), px(y + size * 0.5)),
            point(px(x + size * 0.16), px(y + size)),
        ],
        color,
    );
}

/// Two pause bars.
pub fn icon_pause(window: &mut Window, x: f32, y: f32, size: f32, color: Hsla) {
    let bar = size * 0.26;
    let gap = size * 0.32;
    fill_round(window, x + size * 0.08, y, bar, size, size * 0.08, color);
    fill_round(window, x + size * 0.08 + gap, y, bar, size, size * 0.08, color);
}

/// A skip triangle with its end bar; `forward` mirrors it.
pub fn icon_skip(window: &mut Window, x: f32, y: f32, size: f32, color: Hsla, forward: bool) {
    let bar = size * 0.14;
    if forward {
        paint_polygon(
            window,
            vec![
                point(px(x), px(y)),
                point(px(x + size - bar * 1.8), px(y + size * 0.5)),
                point(px(x), px(y + size)),
            ],
            color,
        );
        fill_round(
            window,
            x + size - bar,
            y,
            bar,
            size,
            bar * 0.4,
            color,
        );
    } else {
        paint_polygon(
            window,
            vec![
                point(px(x + size), px(y)),
                point(px(x + bar * 1.8), px(y + size * 0.5)),
                point(px(x + size), px(y + size)),
            ],
            color,
        );
        fill_round(window, x, y, bar, size, bar * 0.4, color);
    }
}

/// Three dots, the "more" affordance.
pub fn icon_more(window: &mut Window, x: f32, y: f32, size: f32, color: Hsla) {
    let d = size * 0.19;
    let cy = y + size * 0.5 - d * 0.5;
    for i in 0..3 {
        let cx = x + size * 0.5 + (i as f32 - 1.0) * size * 0.28 - d * 0.5;
        fill_round(window, cx, cy, d, d, d * 0.5, color);
    }
}

/// A speaker: a box plus a cone, with two sound arcs.
pub fn icon_volume(window: &mut Window, x: f32, y: f32, size: f32, color: Hsla) {
    let cy = y + size * 0.5;
    fill_round(
        window,
        x + size * 0.06,
        cy - size * 0.13,
        size * 0.2,
        size * 0.26,
        size * 0.04,
        color,
    );
    paint_polygon(
        window,
        vec![
            point(px(x + size * 0.22), px(cy - size * 0.14)),
            point(px(x + size * 0.46), px(cy - size * 0.34)),
            point(px(x + size * 0.46), px(cy + size * 0.34)),
            point(px(x + size * 0.22), px(cy + size * 0.14)),
        ],
        color,
    );
    for (i, scale) in [0.30_f32, 0.46].iter().enumerate() {
        let r = size * scale;
        let mut builder = PathBuilder::stroke(px(size * 0.055 * (1.0 + i as f32 * 0.0)));
        builder.move_to(point(px(x + size * 0.52), px(cy - r * 0.72)));
        builder.cubic_bezier_to(
            point(px(x + size * 0.52 + r * 0.42), px(cy)),
            point(px(x + size * 0.52 + r * 0.42), px(cy)),
            point(px(x + size * 0.52), px(cy + r * 0.72)),
        );
        if let Ok(path) = builder.build() {
            window.paint_path(path, color);
        }
    }
}


pub fn chevron_vertical(window: &mut Window, x: f32, y: f32, up: bool, color: Hsla) {
    let mut p = PathBuilder::stroke(px(1.5));
    if up {
        p.move_to(point(px(x), px(y + 5.0)));
        p.line_to(point(px(x + 4.0), px(y + 1.0)));
        p.line_to(point(px(x + 8.0), px(y + 5.0)));
    } else {
        p.move_to(point(px(x), px(y + 1.0)));
        p.line_to(point(px(x + 4.0), px(y + 5.0)));
        p.line_to(point(px(x + 8.0), px(y + 1.0)));
    }
    if let Ok(path) = p.build() {
        window.paint_path(path, color);
    }
}

pub fn chevron_horizontal(window: &mut Window, x: f32, y: f32, right: bool, color: Hsla) {
    let mut p = PathBuilder::stroke(px(1.5));
    if right {
        p.move_to(point(px(x + 1.0), px(y)));
        p.line_to(point(px(x + 5.0), px(y + 4.0)));
        p.line_to(point(px(x + 1.0), px(y + 8.0)));
    } else {
        p.move_to(point(px(x + 5.0), px(y)));
        p.line_to(point(px(x + 1.0), px(y + 4.0)));
        p.line_to(point(px(x + 5.0), px(y + 8.0)));
    }
    if let Ok(path) = p.build() {
        window.paint_path(path, color);
    }
}

pub fn checkmark(window: &mut Window, x: f32, y: f32, color: Hsla) {
    let mut p = PathBuilder::stroke(px(1.75));
    p.move_to(point(px(x), px(y + 4.0)));
    p.line_to(point(px(x + 3.2), px(y + 7.2)));
    p.line_to(point(px(x + 9.0), px(y + 0.8)));
    if let Ok(path) = p.build() {
        window.paint_path(path, color);
    }
}

// (Cover placeholder moved to host apps; chevron and text fitting primitives follow.)
pub fn chevron(window: &mut Window, x: f32, y: f32, color: Hsla) {
    let mut p = PathBuilder::stroke(px(1.5));
    p.move_to(point(px(x), px(y)));
    p.line_to(point(px(x+4.0), px(y+4.0)));
    p.line_to(point(px(x), px(y+8.0)));
    if let Ok(path) = p.build() { window.paint_path(path, color); }
}

/// Keep provider titles inside their row, including mixed CJK/Latin labels.
#[allow(clippy::too_many_arguments)]
pub fn paint_text_fitted(window: &mut Window, text: &str, x: f32, y: f32, width: f32, size: f32, weight: f32, color: Hsla) {
    if measure(window, text, size, weight).0 <= width {
        paint_text(window, text, x, y, size, weight, color);
        return;
    }
    let char_ends: Vec<usize> = text
        .char_indices()
        .map(|(i, c)| i + c.len_utf8())
        .collect();
    let mut lo = 0usize;
    let mut hi = char_ends.len();
    let mut probe = String::with_capacity(text.len() + 4);
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        probe.clear();
        probe.push_str(&text[..char_ends[mid - 1]]);
        probe.push('…');
        if measure(window, &probe, size, weight).0 <= width {
            lo = mid;
        } else {
            hi = mid - 1;
        }
    }
    probe.clear();
    if lo > 0 {
        probe.push_str(&text[..char_ends[lo - 1]]);
    }
    probe.push('…');
    paint_text(window, &probe, x, y, size, weight, color);
}
