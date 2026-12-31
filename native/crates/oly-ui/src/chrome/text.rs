use gpui::*;
use super::*;

/// The interface font.
///
/// Uses Windows native hinted UI faces (`Segoe UI` + `Microsoft YaHei UI`) so 11–14px
/// panel copy renders with crisp, balanced proportions and true Regular/Bold hierarchy
/// instead of using the condensed lyric display face (`檎风黑体 CHS`).
pub fn ui_font(weight: f32) -> Font {
    static UI_FONTS: std::sync::OnceLock<[Font; 3]> = std::sync::OnceLock::new();
    let fonts = UI_FONTS.get_or_init(|| {
        let fallbacks = FontFallbacks::from_fonts(vec![
            "Microsoft YaHei UI".to_string(),
            "Microsoft YaHei".to_string(),
            "Pretendard".to_string(),
            "SimHei".to_string(),
        ]);
        let make = |w: f32| {
            let mut f = gpui::font("Segoe UI");
            f.weight = FontWeight(w);
            f.fallbacks = Some(fallbacks.clone());
            f
        };
        [make(400.0), make(600.0), make(700.0)]
    });
    let idx = if weight >= 650.0 {
        2
    } else if weight >= 575.0 {
        1
    } else {
        0
    };
    fonts[idx].clone()
}

pub fn text_run(len: usize, weight: f32, color: Hsla) -> TextRun {
    TextRun {
        len,
        font: ui_font(weight),
        color,
        background_color: None,
        underline: None,
        strikethrough: None,
    }
}

fn intern_shared(s: &str) -> SharedString {
    use std::cell::RefCell;
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};
    if s.len() > 128 {
        return SharedString::from(s.to_string());
    }
    let mut h = DefaultHasher::new();
    s.hash(&mut h);
    let hash = h.finish();
    const SLOTS: usize = 64;
    thread_local! {
        static CACHE: RefCell<[(u64, SharedString); SLOTS]> =
            RefCell::new(std::array::from_fn(|_| (0, SharedString::new_static(""))));
    }
    CACHE.with(|cell| {
        let mut table = cell.borrow_mut();
        let idx = (hash as usize) & (SLOTS - 1);
        if table[idx].0 == hash && table[idx].1.as_ref() == s {
            return table[idx].1.clone();
        }
        let shared = SharedString::from(s.to_string());
        table[idx] = (hash, shared.clone());
        shared
    })
}

/// Shapes one line of chrome text once so callers can inspect width/ascent and paint without
/// running a second DirectWrite COM layout round-trip.
fn shape_line(
    window: &Window,
    s: &str,
    size: f32,
    weight: f32,
    color: Hsla,
) -> std::sync::Arc<LineLayout> {
    let run = text_run(s.len(), weight, color);
    let shared = intern_shared(s);
    window.text_system().layout_line(&shared, px(size), &[run], None)
}

/// Truncates `text` with a trailing `…` to fit `max_w` using binary search, cached in a
/// small thread-local table so static truncated labels cost O(1) and 0 heap allocs per frame.
pub fn fit_text_cached(
    window: &Window,
    text: &str,
    max_w: f32,
    size: f32,
    weight: f32,
) -> SharedString {
    use std::cell::RefCell;
    use std::collections::hash_map::DefaultHasher;
    use std::hash::{Hash, Hasher};

    let mut h = DefaultHasher::new();
    text.hash(&mut h);
    max_w.to_bits().hash(&mut h);
    size.to_bits().hash(&mut h);
    weight.to_bits().hash(&mut h);
    let key = h.finish();

    const SLOTS: usize = 32;
    thread_local! {
        static FIT_CACHE: RefCell<[(u64, u32, u32, u32, SharedString, SharedString); SLOTS]> =
            RefCell::new(std::array::from_fn(|_| {
                (0, 0, 0, 0, SharedString::new_static(""), SharedString::new_static(""))
            }));
    }
    let (wb, sb, wtb) = (max_w.to_bits(), size.to_bits(), weight.to_bits());
    if let Some(hit) = FIT_CACHE.with(|cell| {
        let table = cell.borrow();
        let idx = (key as usize) & (SLOTS - 1);
        let e = &table[idx];
        (e.0 == key && e.1 == wb && e.2 == sb && e.3 == wtb && e.4.as_ref() == text)
            .then(|| e.5.clone())
    }) {
        return hit;
    }

    let fitted = if measure(window, text, size, weight).0 <= max_w + 0.5 {
        intern_shared(text)
    } else {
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
            if measure(window, &probe, size, weight).0 <= max_w {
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
        SharedString::from(probe)
    };

    let orig = intern_shared(text);
    FIT_CACHE.with(|cell| {
        let mut table = cell.borrow_mut();
        let idx = (key as usize) & (SLOTS - 1);
        table[idx] = (key, wb, sb, wtb, orig, fitted.clone());
    });
    fitted
}

fn paint_shaped_line(
    window: &mut Window,
    layout: &LineLayout,
    x: f32,
    top: f32,
    size: f32,
    color: Hsla,
    tracking_em: f32,
) -> f32 {
    let scale = window.scale_factor().max(1.0);
    // Snap UI chrome origin and baseline to physical pixel rows so grayscale DirectWrite
    // never smears horizontal CJK strokes across two pixel rows.
    let snapped_x = (x * scale).round() / scale;
    let baseline = ((top + f32::from(layout.ascent)) * scale).round() / scale;
    let track = tracking_em * size;
    let mut advance = 0.0_f32;
    for shaped_run in &layout.runs {
        for glyph in &shaped_run.glyphs {
            let origin = point(px(snapped_x) + glyph.position.x + px(advance), px(baseline));
            let _ = window.paint_glyph(
                origin,
                shaped_run.font_id,
                glyph.id,
                px(size),
                color,
            );
        }
        // Tracking accumulates per glyph, not per run; `glyphs` is the
        // sequence the shaper produced for this run.
        advance += track * shaped_run.glyphs.len() as f32;
    }
    f32::from(layout.width) + track * layout.runs.iter().map(|r| r.glyphs.len()).sum::<usize>() as f32
}

/// Shapes one line without drawing it. Returns `(width, ascent)`.
pub fn measure(window: &Window, s: &str, size: f32, weight: f32) -> (f32, f32) {
    if s.is_empty() {
        return (0.0, size);
    }
    let layout = shape_line(window, s, size, weight, text(1.0));
    (f32::from(layout.width), f32::from(layout.ascent))
}

/// Draws one line of chrome text with its top-left corner at `(x, top)`.
///
/// Returns the advance width, so callers can lay out a row of mixed pieces
/// without a second shaping pass.
pub fn paint_text(
    window: &mut Window,
    s: &str,
    x: f32,
    top: f32,
    size: f32,
    weight: f32,
    color: Hsla,
) -> f32 {
    paint_text_tracked(window, s, x, top, size, weight, color, 0.0)
}

/// Paints a line shaped at `base_size` and GPU-scaled by `scale_ratio` around `(x, top)`,
/// keeping glyph atlas entries pinned to endpoint font sizes during morph animations.
#[allow(clippy::too_many_arguments)]
pub fn paint_text_scaled(
    window: &mut Window,
    s: &str,
    x: f32,
    top: f32,
    base_size: f32,
    scale_ratio: f32,
    weight: f32,
    color: Hsla,
) -> f32 {
    if s.is_empty() {
        return 0.0;
    }
    if (scale_ratio - 1.0).abs() <= 0.002 {
        return paint_text(window, s, x, top, base_size, weight, color);
    }
    let layout = shape_line(window, s, base_size, weight, color);
    let dpr = window.scale_factor().max(1.0);
    let baseline = top + f32::from(layout.ascent);
    let ox_d = x * dpr;
    let oy_d = top * dpr;
    let transform = TransformationMatrix {
        rotation_scale: [[scale_ratio, 0.0], [0.0, scale_ratio]],
        translation: [ox_d * (1.0 - scale_ratio), oy_d * (1.0 - scale_ratio)],
    };
    for shaped_run in &layout.runs {
        for glyph in &shaped_run.glyphs {
            let origin = point(px(x) + glyph.position.x, px(baseline));
            let _ = window.paint_glyph_transformed(
                origin,
                shaped_run.font_id,
                glyph.id,
                px(base_size),
                color,
                transform,
            );
        }
    }
    f32::from(layout.width) * scale_ratio
}

/// Fitted variant of [`paint_text_scaled`] that truncates with an ellipsis when exceeding `max_w`.
#[allow(clippy::too_many_arguments)]
pub fn paint_text_fitted_scaled(
    window: &mut Window,
    text: &str,
    x: f32,
    top: f32,
    max_w: f32,
    base_size: f32,
    scale_ratio: f32,
    weight: f32,
    color: Hsla,
) {
    if text.is_empty() || max_w <= 1.0 {
        return;
    }
    if (scale_ratio - 1.0).abs() <= 0.002 {
        paint_text_fitted(window, text, x, top, max_w, base_size, weight, color);
        return;
    }
    let unscaled_max = max_w / scale_ratio.max(0.05);
    let fitted = fit_text_cached(window, text, unscaled_max, base_size, weight);
    paint_text_scaled(window, fitted.as_ref(), x, top, base_size, scale_ratio, weight, color);
}

/// [`paint_text`] with CSS `letter-spacing`, expressed in ems.
///
/// The reference sets `letter-spacing: -.02em` on the window cover title, so
/// the title is measurably tighter than the default advance. Tracking is added
/// after every glyph, which is what the CSS property does, and the returned
/// width includes the trailing gap.
#[allow(clippy::too_many_arguments)]
pub fn paint_text_tracked(
    window: &mut Window,
    s: &str,
    x: f32,
    top: f32,
    size: f32,
    weight: f32,
    color: Hsla,
    tracking_em: f32,
) -> f32 {
    if s.is_empty() {
        return 0.0;
    }
    let layout = shape_line(window, s, size, weight, color);
    paint_shaped_line(window, &layout, x, top, size, color, tracking_em)
}

/// One line of text, horizontally centred in `[x, x + width)`.
#[allow(clippy::too_many_arguments)]
pub fn paint_text_centred(
    window: &mut Window,
    s: &str,
    x: f32,
    width: f32,
    top: f32,
    size: f32,
    weight: f32,
    color: Hsla,
) -> f32 {
    if s.is_empty() {
        return 0.0;
    }
    let layout = shape_line(window, s, size, weight, color);
    let w = f32::from(layout.width);
    paint_shaped_line(window, &layout, x + (width - w) * 0.5, top, size, color, 0.0);
    w
}

/// One line of text, optically centred both horizontally and vertically inside `r`.
pub fn paint_text_box_centred(
    window: &mut Window,
    s: &str,
    r: crate::geometry::Box4,
    size: f32,
    weight: f32,
    color: Hsla,
) -> f32 {
    if s.is_empty() {
        return 0.0;
    }
    let layout = shape_line(window, s, size, weight, color);
    let w = f32::from(layout.width);
    let ascent = f32::from(layout.ascent);
    let x = r.x + (r.w - w) * 0.5;
    let top = r.y + (r.h - size) * 0.5 - (ascent - size * 0.78) * 0.35;
    paint_shaped_line(window, &layout, x, top, size, color, 0.0)
}

/// Like [`paint_text_box_centred`], applying a GPU subpixel translation `(dx, dy)` while
/// moving so elastic liquid-bubble text never snaps across integer pixels during recoil.
#[allow(clippy::too_many_arguments)]
pub fn paint_text_box_centred_offset(
    window: &mut Window,
    s: &str,
    r: crate::geometry::Box4,
    dx: f32,
    dy: f32,
    size: f32,
    weight: f32,
    color: Hsla,
) -> f32 {
    if s.is_empty() {
        return 0.0;
    }
    if dx.abs() <= 0.005 && dy.abs() <= 0.005 {
        return paint_text_box_centred(window, s, r, size, weight, color);
    }
    let layout = shape_line(window, s, size, weight, color);
    let w = f32::from(layout.width);
    let ascent = f32::from(layout.ascent);
    let scale = window.scale_factor().max(1.0);
    let x = r.x + (r.w - w) * 0.5;
    let top = r.y + (r.h - size) * 0.5 - (ascent - size * 0.78) * 0.35;
    let snapped_x = (x * scale).round() / scale;
    let baseline = ((top + ascent) * scale).round() / scale;
    let transform = TransformationMatrix {
        rotation_scale: [[1.0, 0.0], [0.0, 1.0]],
        translation: [dx * scale, dy * scale],
    };
    for shaped_run in &layout.runs {
        for glyph in &shaped_run.glyphs {
            let origin = point(px(snapped_x) + glyph.position.x, px(baseline));
            let _ = window.paint_glyph_transformed(
                origin,
                shaped_run.font_id,
                glyph.id,
                px(size),
                color,
                transform,
            );
        }
    }
    w
}

/// One line of text, left-aligned at `x` and optically centred vertically around `cy`.
pub fn paint_text_vcentred(
    window: &mut Window,
    s: &str,
    x: f32,
    cy: f32,
    size: f32,
    weight: f32,
    color: Hsla,
) -> f32 {
    if s.is_empty() {
        return 0.0;
    }
    let layout = shape_line(window, s, size, weight, color);
    let ascent = f32::from(layout.ascent);
    let top = cy - size * 0.5 - (ascent - size * 0.78) * 0.35;
    paint_shaped_line(window, &layout, x, top, size, color, 0.0)
}

/// Fitted text, left-aligned at `x` and optically centred vertically around `cy`.
#[allow(clippy::too_many_arguments)]
pub fn paint_text_fitted_vcentred(
    window: &mut Window,
    text: &str,
    x: f32,
    cy: f32,
    width: f32,
    size: f32,
    weight: f32,
    color: Hsla,
) {
    let (_, ascent) = measure(window, text, size, weight);
    let top = cy - size * 0.5 - (ascent - size * 0.78) * 0.35;
    paint_text_fitted(window, text, x, top, width, size, weight, color);
}

/// Computes the visual top `y` and baseline `y` for a line optically centred around `cy`.
pub fn vcentred_line_metrics(window: &Window, s: &str, cy: f32, size: f32, weight: f32) -> (f32, f32) {
    let (_, ascent) = measure(window, s, size, weight);
    let top = cy - size * 0.5 - (ascent - size * 0.78) * 0.35;
    (top, top + ascent)
}

/// Draws text aligned to a shared `baseline_y` so mixed font sizes sit cleanly on one line.
#[allow(clippy::too_many_arguments)]
pub fn paint_text_at_baseline(
    window: &mut Window,
    s: &str,
    x: f32,
    baseline_y: f32,
    size: f32,
    weight: f32,
    color: Hsla,
) -> f32 {
    if s.is_empty() {
        return 0.0;
    }
    let layout = shape_line(window, s, size, weight, color);
    let top = baseline_y - f32::from(layout.ascent);
    paint_shaped_line(window, &layout, x, top, size, color, 0.0)
}

/// Fitted text aligned to a shared `baseline_y`.
#[allow(clippy::too_many_arguments)]
pub fn paint_text_fitted_at_baseline(
    window: &mut Window,
    s: &str,
    x: f32,
    baseline_y: f32,
    width: f32,
    size: f32,
    weight: f32,
    color: Hsla,
) {
    if s.is_empty() {
        return;
    }
    let (_, ascent) = measure(window, s, size, weight);
    let top = baseline_y - ascent;
    paint_text_fitted(window, s, x, top, width, size, weight, color);
}

fn static_clock_glyph(ch: char) -> Option<&'static str> {
    match ch {
        '0' => Some("0"),
        '1' => Some("1"),
        '2' => Some("2"),
        '3' => Some("3"),
        '4' => Some("4"),
        '5' => Some("5"),
        '6' => Some("6"),
        '7' => Some("7"),
        '8' => Some("8"),
        '9' => Some("9"),
        ':' => Some(":"),
        '-' => Some("-"),
        _ => None,
    }
}

fn tabular_slot_width(window: &Window, ch: char, digit_w: f32, size: f32, weight: f32) -> f32 {
    if ch.is_ascii_digit() {
        digit_w
    } else if let Some(s) = static_clock_glyph(ch) {
        measure(window, s, size, weight).0
    } else {
        let mut buf = [0u8; 4];
        measure(window, ch.encode_utf8(&mut buf), size, weight).0
    }
}

/// Measures a clock string (`2:18`, `-2:23`) using fixed tabular digit widths so
/// ticking digits never jitter horizontally.
pub fn measure_tabular_clock(window: &Window, s: &str, size: f32, weight: f32) -> f32 {
    if s.is_empty() {
        return 0.0;
    }
    let digit_w = measure(window, "0", size, weight).0;
    s.chars()
        .map(|ch| tabular_slot_width(window, ch, digit_w, size, weight))
        .sum()
}

/// Paints a tabular-width clock string directly (instant change on tick, no rolling).
#[allow(clippy::too_many_arguments)]
pub fn paint_tabular_clock(
    window: &mut Window,
    curr: &str,
    x: f32,
    top: f32,
    size: f32,
    weight: f32,
    color: Hsla,
) -> f32 {
    if curr.is_empty() || color.a <= 0.002 {
        return 0.0;
    }
    let digit_w = measure(window, "0", size, weight).0;
    let mut cursor_x = x;
    let mut buf = [0u8; 4];
    for cc in curr.chars() {
        let sw = tabular_slot_width(window, cc, digit_w, size, weight);
        let s = static_clock_glyph(cc).unwrap_or_else(|| cc.encode_utf8(&mut buf));
        let layout = shape_line(window, s, size, weight, color);
        let cw = f32::from(layout.width);
        paint_shaped_line(window, &layout, cursor_x + (sw - cw) * 0.5, top, size, color, 0.0);
        cursor_x += sw;
    }
    cursor_x - x
}

/// Vertically centred variant of [`paint_tabular_clock`].
#[allow(clippy::too_many_arguments)]
pub fn paint_tabular_clock_vcentred(
    window: &mut Window,
    curr: &str,
    x: f32,
    cy: f32,
    size: f32,
    weight: f32,
    color: Hsla,
) -> f32 {
    let (_, ascent) = measure(window, "0", size, weight);
    let top = cy - size * 0.5 - (ascent - size * 0.78) * 0.35;
    paint_tabular_clock(window, curr, x, top, size, weight, color)
}
