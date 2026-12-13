use gpui_kit::*;
use super::*;

/// The interface font.
///
/// Pretendard carries the Latin and the Cyrillic; the CJK families come from
/// the platform through the fallback chain, because the shipped CJK family is
/// not packaged with the experiment.
pub fn ui_font(weight: f32) -> Font {
    static UI_FALLBACKS: std::sync::OnceLock<FontFallbacks> = std::sync::OnceLock::new();
    let fallbacks = UI_FALLBACKS.get_or_init(|| {
        FontFallbacks::from_fonts(vec![
            "Microsoft YaHei".to_string(),
            "Segoe UI".to_string(),
            "SimHei".to_string(),
            "Deng".to_string(),
        ])
    });
    let mut font = gpui_kit::font("Pretendard");
    font.weight = FontWeight(weight);
    font.fallbacks = Some(fallbacks.clone());
    font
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
    let baseline = top + f32::from(layout.ascent);
    let track = tracking_em * size;
    let mut advance = 0.0_f32;
    for shaped_run in &layout.runs {
        for glyph in &shaped_run.glyphs {
            let origin = point(px(x) + glyph.position.x + px(advance), px(baseline));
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
