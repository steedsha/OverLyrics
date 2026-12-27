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
    window.text_system().layout_line(
        &SharedString::from(s.to_string()),
        px(size),
        &[run],
        None,
    )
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
    let (full_w, _) = measure(window, text, base_size, weight);
    if full_w <= unscaled_max + 0.5 {
        paint_text_scaled(window, text, x, top, base_size, scale_ratio, weight, color);
        return;
    }
    let ell = "…";
    let (ell_w, _) = measure(window, ell, base_size, weight);
    let budget = (unscaled_max - ell_w).max(0.0);
    let mut best = 0usize;
    for (idx, _) in text.char_indices().skip(1) {
        let (w, _) = measure(window, &text[..idx], base_size, weight);
        if w <= budget {
            best = idx;
        } else {
            break;
        }
    }
    let mut buf = String::with_capacity(best + ell.len());
    buf.push_str(&text[..best]);
    buf.push_str(ell);
    paint_text_scaled(window, &buf, x, top, base_size, scale_ratio, weight, color);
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
