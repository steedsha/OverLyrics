//! Small paint helpers shared by the player's window chrome: text, vector
//! icons, buttons and sliders.
//!
//! Everything here draws into the window's own scene through the public paint
//! API, so the chrome shares one GPU device and one frame with the lyrics
//! instead of standing up a second surface.

use gpui_kit::*;

use std::sync::atomic::{AtomicBool, Ordering};

/// The body text colour (`--text` in the shipped stylesheet).
pub const TEXT_HEX: u32 = 0xF4_F6_F8;
/// Light theme body text colour (soft charcoal slate for comfortable contrast on bright glass).
pub const LIGHT_TEXT_HEX: u32 = 0x1F_24_2D;
/// The default UI accent colour (Liquid Blue).
pub const ACCENT_HEX: u32 = 0x0A_84_FF;

static LIGHT_THEME: AtomicBool = AtomicBool::new(false);
static CLEAR_GLASS: AtomicBool = AtomicBool::new(false);

/// Set active UI theme for the current paint pass.
pub fn set_light_theme(light: bool) {
    LIGHT_THEME.store(light, Ordering::Relaxed);
}

/// Runs `f` with the global light-theme flag set to `light`, restoring the
/// previous value automatically via RAII even on early return or panic.
pub fn with_light_theme<R>(light: bool, f: impl FnOnce() -> R) -> R {
    with_theme(light, false, f)
}

/// Runs `f` with both `light` and `clear_glass` theme flags set, restoring both
/// automatically via RAII even on early return or panic.
pub fn with_theme<R>(light: bool, clear_glass: bool, f: impl FnOnce() -> R) -> R {
    struct Guard(bool, bool);
    impl Drop for Guard {
        fn drop(&mut self) {
            LIGHT_THEME.store(self.0, Ordering::Relaxed);
            CLEAR_GLASS.store(self.1, Ordering::Relaxed);
        }
    }
    let prev_light = LIGHT_THEME.swap(light, Ordering::Relaxed);
    let prev_clear = CLEAR_GLASS.swap(clear_glass, Ordering::Relaxed);
    let _guard = Guard(prev_light, prev_clear);
    f()
}

/// Runs `f` with the explicit three-state [`crate::theme::ThemeMode`] active, restoring
/// previous flags automatically via RAII even on early return or panic.
pub fn with_theme_mode<R>(mode: crate::theme::ThemeMode, f: impl FnOnce() -> R) -> R {
    with_theme(mode.uses_dark_ink(), mode.is_clear_glass(), f)
}

/// Active three-state [`crate::theme::ThemeMode`] for the current paint pass.
pub fn theme_mode() -> crate::theme::ThemeMode {
    if is_clear_glass() {
        crate::theme::ThemeMode::Clear
    } else if is_light_theme() {
        crate::theme::ThemeMode::Light
    } else {
        crate::theme::ThemeMode::Dark
    }
}

/// Whether the active paint pass is using the light theme.
pub fn is_light_theme() -> bool {
    LIGHT_THEME.load(Ordering::Relaxed)
}

/// Whether the active paint pass is using the pure transparent Liquid Glass theme.
pub fn is_clear_glass() -> bool {
    CLEAR_GLASS.load(Ordering::Relaxed)
}

/// Computes `(scale_factor, illumination)` for a segmented slot overlapped by a dragging glass lens
/// (works for both horizontal and vertical [`SegmentedLens`] tracks).
pub fn lens_slot_magnification(
    slot_r: crate::geometry::Box4,
    lens_r: crate::geometry::Box4,
    swell: f32,
) -> (f32, f32) {
    let ox = (lens_r.right().min(slot_r.right()) - lens_r.x.max(slot_r.x)).max(0.0) / slot_r.w.max(1.0);
    let oy = (lens_r.bottom().min(slot_r.bottom()) - lens_r.y.max(slot_r.y)).max(0.0) / slot_r.h.max(1.0);
    let overlap = (ox * oy).clamp(0.0, 1.0);
    let illum = (overlap * swell.clamp(0.0, 1.0)).clamp(0.0, 1.0);
    (1.0 + 0.18 * illum, illum)
}

/// Active lyric glyph RGB (`0xRRGGBB`) for the current theme.
pub fn lyric_text_rgb() -> u32 {
    if is_light_theme() { LIGHT_TEXT_HEX } else { TEXT_HEX }
}

/// Frosted panel surface colour (shallow dark in dark mode, bright snow-white in light mode).
pub fn themed_surface(alpha: f32) -> Hsla {
    let hex = if is_light_theme() { 0xFA_FC_FF } else { 0x16_18_1D };
    Hsla::from(rgb(hex)).opacity(alpha)
}

/// Subtle hairline border colour for panels and cards.
pub fn themed_border(alpha: f32) -> Hsla {
    let hex = if is_light_theme() { 0x00_00_00 } else { TEXT_HEX };
    Hsla::from(rgb(hex)).opacity(alpha)
}

/// Text at `alpha` of `--text`.
pub fn text(alpha: f32) -> Hsla {
    let hex = if is_light_theme() { LIGHT_TEXT_HEX } else { TEXT_HEX };
    Hsla::from(rgb(hex)).opacity(alpha)
}

/// The default accent at `alpha`.
pub fn accent(alpha: f32) -> Hsla {
    Hsla::from(rgb(ACCENT_HEX)).opacity(alpha)
}

/// Any hex colour at `alpha`.
pub fn accent_rgb(hex: u32, alpha: f32) -> Hsla {
    Hsla::from(rgb(hex)).opacity(alpha)
}

/// High-contrast label for active segments: keep the active theme text colour in light mode
/// so bright or custom accents never swallow the selected label, and crisp white in dark/glass mode.
pub fn accent_contrast_text(_accent_hex: u32, alpha: f32) -> Hsla {
    if is_light_theme() {
        text(alpha.clamp(0.0, 1.0))
    } else {
        Hsla::from(rgb(0xFFFFFF)).opacity(alpha.clamp(0.0, 1.0))
    }
}

/// Brightens the default Liquid Blue accent on Dark and Clear glass so active segment labels
/// stay luminous and effortless to read while preserving any custom user accent colour.
#[inline]
fn segmented_accent_hex(accent_hex: u32) -> u32 {
    if !is_light_theme() && accent_hex == ACCENT_HEX {
        0x40_9C_FF
    } else {
        accent_hex
    }
}

/// High-contrast accent label for active segments, matching `oly-ui-lab` across Light, Dark, and Clear.
pub fn segmented_active_text(accent_hex: u32, alpha: f32) -> Hsla {
    accent_rgb(segmented_accent_hex(accent_hex), alpha.clamp(0.0, 1.0))
}

/// Smooth overlapping crossfade factors `(rest_alpha, glass_alpha)` for segmented selectors.
pub fn segmented_crossfade(swell: f32) -> (f32, f32) {
    let smoothstep = |a: f32, b: f32, x: f32| -> f32 {
        let u = ((x - a) / (b - a)).clamp(0.0, 1.0);
        u * u * (3.0 - 2.0 * u)
    };
    let t = swell.clamp(0.0, 1.0);
    let glass_alpha = smoothstep(0.0, 0.38, t);
    let rest_alpha = 1.0 - smoothstep(0.04, 0.92, t);
    (rest_alpha, glass_alpha)
}

/// Smoothly keeps active segment labels crisp in the active accent colour across rest and glass states.
pub fn segmented_active_text_blended(accent_hex: u32, _rest_alpha: f32, alpha: f32) -> Hsla {
    accent_rgb(segmented_accent_hex(accent_hex), alpha.clamp(0.0, 1.0))
}

/// The interface font.
///
/// Pretendard carries the Latin and the Cyrillic; the CJK families come from
/// the platform through the fallback chain, because the shipped CJK family is
/// not packaged with the experiment.
pub fn ui_font(weight: f32) -> Font {
    let mut font = gpui_kit::font("Pretendard");
    font.weight = FontWeight(weight);
    font.fallbacks = Some(FontFallbacks::from_fonts(vec![
        "Microsoft YaHei".to_string(),
        "Segoe UI".to_string(),
        "SimHei".to_string(),
        "Deng".to_string(),
    ]));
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

/// Shapes one line without drawing it. Returns `(width, ascent)`.
pub fn measure(window: &Window, s: &str, size: f32, weight: f32) -> (f32, f32) {
    if s.is_empty() {
        return (0.0, size);
    }
    let run = text_run(s.len(), weight, text(1.0));
    let layout = window.text_system().layout_line(
        &SharedString::from(s.to_string()),
        px(size),
        &[run],
        None,
    );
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
    let run = text_run(s.len(), weight, color);
    let layout = window.text_system().layout_line(
        &SharedString::from(s.to_string()),
        px(size),
        &[run],
        None,
    );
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
    let (w, _) = measure(window, s, size, weight);
    paint_text(window, s, x + (width - w) * 0.5, top, size, weight, color);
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
    let (w, ascent) = measure(window, s, size, weight);
    let x = r.x + (r.w - w) * 0.5;
    let top = r.y + (r.h - size) * 0.5 - (ascent - size * 0.78) * 0.35;
    paint_text(window, s, x, top, size, weight, color)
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
    let (_, ascent) = measure(window, s, size, weight);
    let top = cy - size * 0.5 - (ascent - size * 0.78) * 0.35;
    paint_text(window, s, x, top, size, weight, color)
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

/// Three centred horizontal filter/sort bars (longest at top, shortest at bottom),
/// matching the circular Liquid Glass action button in the iOS reference.
pub fn icon_filter_lines(window: &mut Window, cx: f32, cy: f32, size: f32, color: Hsla) {
    let h = (size * 0.115).clamp(1.5, 2.2);
    let gap = size * 0.27;
    let widths = [size * 0.88, size * 0.58, size * 0.28];
    for (i, w) in widths.iter().enumerate() {
        let y = cy + (i as f32 - 1.0) * gap - h * 0.5;
        fill_round(window, cx - w * 0.5, y, *w, h, h * 0.5, color);
    }
}

/// 2×2 rounded-square dashboard icon (`仪表盘`).
pub fn icon_tab_dashboard(window: &mut Window, cx: f32, cy: f32, size: f32, color: Hsla) {
    let gap = size * 0.11;
    let cell = (size - gap) * 0.5;
    let rad = cell * 0.34;
    let x0 = cx - size * 0.5;
    let y0 = cy - size * 0.5;
    for r in 0..2 {
        for c in 0..2 {
            fill_round(
                window,
                x0 + c as f32 * (cell + gap),
                y0 + r as f32 * (cell + gap),
                cell,
                cell,
                rad,
                color,
            );
        }
    }
}

/// Filled globe icon with crisp white meridian & equator cutouts (`代理`).
pub fn icon_tab_proxy(window: &mut Window, cx: f32, cy: f32, size: f32, color: Hsla, cutout: Hsla) {
    let r = size * 0.48;
    fill_round(window, cx - r, cy - r, r * 2.0, r * 2.0, r, color);
    let sw = (size * 0.085).clamp(1.3, 2.2);
    // Horizontal equator bar
    fill_round(window, cx - r * 0.92, cy - sw * 0.5, r * 1.84, sw, sw * 0.5, cutout);
    // Vertical meridian ellipse outline (approximated by a smooth oval stroke)
    let ew = r * 0.94;
    let eh = r * 1.92;
    stroke_round(window, cx - ew * 0.5, cy - eh * 0.5, ew, eh, ew * 0.48, sw, cutout);
}

/// Document with folded corner & two lines (`配置`).
pub fn icon_tab_config(window: &mut Window, cx: f32, cy: f32, size: f32, color: Hsla, cutout: Hsla) {
    let w = size * 0.76;
    let h = size * 0.94;
    let x = cx - w * 0.5;
    let y = cy - h * 0.5;
    fill_round(window, x, y, w, h, size * 0.16, color);
    // Folded top-right triangle cutout
    let fold = w * 0.34;
    paint_polygon(
        window,
        vec![
            point(px(x + w - fold), px(y - 0.5)),
            point(px(x + w + 0.5), px(y - 0.5)),
            point(px(x + w + 0.5), px(y + fold)),
        ],
        cutout,
    );
    // Two interior lines
    let lh = (size * 0.09).clamp(1.4, 2.2);
    fill_round(window, x + w * 0.22, cy - lh * 0.4, w * 0.52, lh, lh * 0.5, cutout);
    fill_round(window, x + w * 0.22, cy + size * 0.16, w * 0.34, lh, lh * 0.5, cutout);
}

/// Briefcase / toolbox icon (`工具`).
pub fn icon_tab_tools(window: &mut Window, cx: f32, cy: f32, size: f32, color: Hsla, cutout: Hsla) {
    let w = size * 0.96;
    let h = size * 0.68;
    let x = cx - w * 0.5;
    let y = cy - h * 0.36;
    // Top handle arch
    let hw = w * 0.42;
    let hh = size * 0.26;
    stroke_round(
        window,
        cx - hw * 0.5,
        y - hh * 0.62,
        hw,
        hh,
        hh * 0.4,
        (size * 0.10).clamp(1.6, 2.4),
        color,
    );
    // Main briefcase body
    fill_round(window, x, y, w, h, size * 0.16, color);
    // Horizontal clasp line + center buckle ring
    let lh = (size * 0.075).clamp(1.2, 2.0);
    fill_round(window, x, y + h * 0.44 - lh * 0.5, w, lh, 0.0, cutout);
    let bd = size * 0.24;
    fill_round(window, cx - bd * 0.5, y + h * 0.44 - bd * 0.5, bd, bd, bd * 0.5, cutout);
    let bi = bd * 0.46;
    fill_round(window, cx - bi * 0.5, y + h * 0.44 - bi * 0.5, bi, bi, bi * 0.5, color);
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

/// Computes the live slider knob box including hover/press scale, squeeze, and pull.
pub fn slider_knob_rect(
    x: f32,
    y: f32,
    width: f32,
    fraction: f32,
    response: crate::interaction::Feedback,
) -> crate::geometry::Box4 {
    let fraction = fraction.clamp(0.0, 1.0);
    let knob_x = x + width * fraction + response.pull[0] * 0.35;
    let cy = y + response.pull[1] * 0.25;
    let scale = 1.0 + 0.08 * response.hover + 0.14 * response.press.max(0.0);
    let kw = 16.0 * scale * (1.0 + response.squeeze[0] * 0.65);
    let kh = 16.0 * scale * (1.0 + response.squeeze[1] * 0.65);
    crate::geometry::Box4::new(knob_x - kw * 0.5, cy - kh * 0.5, kw, kh)
}

/// A slider: track, filled portion, knob. Returns the knob centre x.
#[allow(clippy::too_many_arguments)]
pub fn paint_slider(
    window: &mut Window,
    x: f32,
    y: f32,
    width: f32,
    fraction: f32,
    accent_color: Hsla,
    dim: Hsla,
    response: crate::interaction::Feedback,
    opacity: f32,
) -> f32 {
    let fraction = fraction.clamp(0.0, 1.0);
    let press = response.press.max(0.0);
    let track_h = 4.0 * (1.0 + 0.35 * press + 0.06 * response.hover);
    let cy = y;
    fill_round(
        window,
        x,
        cy - track_h * 0.5,
        width,
        track_h,
        track_h * 0.5,
        dim,
    );
    let filled = width * fraction;
    if filled > 0.5 {
        fill_round(
            window,
            x,
            cy - track_h * 0.5,
            filled,
            track_h,
            track_h * 0.5,
            accent_color,
        );
        let glow_w = 12.0_f32.min(filled);
        let white = Hsla::from(rgb(0xFF_FF_FF));
        window.paint_quad(quad(
            bounds(
                point(px(x + filled - glow_w), px(cy - track_h * 0.5)),
                size(px(glow_w), px(track_h)),
            ),
            Corners::all(px(track_h * 0.5)),
            linear_gradient(
                90.0,
                linear_color_stop(white.opacity(0.0), 0.0),
                linear_color_stop(white.opacity((0.35 + 0.25 * press) * opacity), 1.0),
            ),
            Edges::default(),
            Hsla::default(),
            BorderStyle::Solid,
        ));
    }
    let kr = slider_knob_rect(x, y, width, fraction, response);
    let radius = kr.w.min(kr.h) * 0.5;
    elevation(window, kr, radius, (0.55 + 0.22 * press + 0.08 * response.hover) * opacity);
    if is_light_theme() {
        let body_a = (0.97 - press.clamp(0.0, 1.0) * 0.14) * opacity;
        let top = Hsla::from(rgb(0xFF_FF_FF)).opacity(body_a);
        let bot = Hsla::from(rgb(0xF1_F4_F9)).opacity(body_a);
        let rim = Hsla::from(rgb(0x14_18_1F)).opacity((0.12 + 0.08 * response.hover + 0.08 * press) * opacity);
        window.paint_quad(quad(
            bounds(point(px(kr.x), px(kr.y)), size(px(kr.w), px(kr.h))),
            Corners::all(px(radius)),
            linear_gradient(
                180.0,
                linear_color_stop(top, 0.0),
                linear_color_stop(bot, 1.0),
            ),
            Edges::all(px(0.85)),
            rim,
            BorderStyle::Solid,
        ));
    } else {
        let body_alpha = (0.88 * (1.0 - press.clamp(0.0, 1.0) * 0.72) + 0.06 * response.flash) * opacity;
        let rim_alpha = (0.78 + 0.18 * press + 0.10 * response.hover) * opacity;
        window.paint_quad(quad(
            bounds(point(px(kr.x), px(kr.y)), size(px(kr.w), px(kr.h))),
            Corners::all(px(radius)),
            linear_gradient(
                180.0,
                linear_color_stop(text((body_alpha + 0.10).min(1.0)), 0.0),
                linear_color_stop(text(body_alpha * 0.86), 1.0),
            ),
            Edges::all(px(0.85 + 0.25 * press)),
            text(rim_alpha.min(1.0)),
            BorderStyle::Solid,
        ));
    }
    x + filled
}

/// A two-state switch pill. `fraction` animates the knob between the ends.
#[allow(clippy::too_many_arguments)]
pub fn paint_switch(
    window: &mut Window,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    on: bool,
    fraction: f32,
    opacity: f32,
) {
    paint_switch_animated(
        window,
        x,
        y,
        w,
        h,
        on,
        fraction,
        crate::interaction::Feedback::default(),
        opacity,
    );
}

/// A two-state switch pill with liquid droplet thumb stretch and track recoil.
#[allow(clippy::too_many_arguments)]
pub fn paint_switch_animated(
    window: &mut Window,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    on: bool,
    fraction: f32,
    f: crate::interaction::Feedback,
    opacity: f32,
) {
    paint_switch_with_accent(window, x, y, w, h, on, fraction, f, ACCENT_HEX, opacity);
}

/// A two-state switch pill with a liquid-transparent glass track and an accent-coloured liquid droplet knob.
#[allow(clippy::too_many_arguments)]
pub fn paint_switch_with_accent(
    window: &mut Window,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    _on: bool,
    fraction: f32,
    f: crate::interaction::Feedback,
    accent_hex: u32,
    opacity: f32,
) {
    let fraction = fraction.clamp(0.0, 1.0);
    let press = f.press.max(0.0);
    let track_scale = 1.0 + 0.03 * f.hover - 0.03 * press;
    let tw = w * track_scale;
    let th = h * track_scale;
    let tx = x + (w - tw) * 0.5 + f.pull[0] * 0.12;
    let ty = y + (h - th) * 0.5 + f.pull[1] * 0.08;
    // Recessed neutral liquid-transparent glass well.
    if is_light_theme() {
        let r_on = ((accent_hex >> 16) & 0xff) as f32 / 255.0;
        let g_on = ((accent_hex >> 8) & 0xff) as f32 / 255.0;
        let b_on = (accent_hex & 0xff) as f32 / 255.0;
        // Blend cleanly from recessed translucent silver-grey (OFF) into luminous accent (ON).
        let off_r = 0.08;
        let off_g = 0.095;
        let off_b = 0.12;
        let off_a = (0.14 - 0.02 * f.hover).clamp(0.08, 0.20);
        let on_a = (0.86 + 0.08 * f.hover).clamp(0.0, 1.0);
        let track_col = Hsla::from(Rgba {
            r: off_r + (r_on - off_r) * fraction,
            g: off_g + (g_on - off_g) * fraction,
            b: off_b + (b_on - off_b) * fraction,
            a: (off_a + (on_a - off_a) * fraction) * opacity,
        });
        let rim_col = if fraction > 0.5 {
            Hsla::from(rgb(0xFF_FF_FF)).opacity((0.28 + 0.14 * f.hover) * opacity)
        } else {
            Hsla::from(rgb(0x14_18_1F)).opacity((0.11 + 0.05 * f.hover + 0.04 * press) * opacity)
        };
        window.paint_quad(quad(
            bounds(point(px(tx), px(ty)), size(px(tw), px(th))),
            Corners::all(px(th * 0.5)),
            track_col,
            Edges::all(px(0.85)),
            rim_col,
            BorderStyle::Solid,
        ));
        let kr = crate::details::switch_knob(crate::geometry::Box4::new(tx, ty, tw, th), fraction, press);
        let kh = kr.h;
        elevation(window, kr, kh * 0.5, (0.45 + 0.20 * press + 0.08 * f.hover) * opacity);
        let body_a = (0.98 - press.clamp(0.0, 1.0) * 0.10) * opacity;
        let top = Hsla::from(rgb(0xFF_FF_FF)).opacity(body_a);
        let bot = Hsla::from(rgb(0xF1_F4_F9)).opacity(body_a);
        let knob_rim = Hsla::from(rgb(0x14_18_1F))
            .opacity((0.10 + 0.06 * f.hover + 0.06 * press) * (1.0 - 0.35 * fraction) * opacity);
        window.paint_quad(quad(
            bounds(point(px(kr.x), px(kr.y)), size(px(kr.w), px(kr.h))),
            Corners::all(px(kh * 0.5)),
            linear_gradient(
                180.0,
                linear_color_stop(top, 0.0),
                linear_color_stop(bot, 1.0),
            ),
            Edges::all(px(0.8)),
            knob_rim,
            BorderStyle::Solid,
        ));
        return;
    }
    let r_on = ((accent_hex >> 16) & 0xff) as f32 / 255.0;
    let g_on = ((accent_hex >> 8) & 0xff) as f32 / 255.0;
    let b_on = (accent_hex & 0xff) as f32 / 255.0;
    let off_r = 0.16;
    let off_g = 0.18;
    let off_b = 0.22;
    let off_a = (0.68 + 0.10 * f.hover).clamp(0.0, 0.90);
    let on_a = (0.86 + 0.08 * f.hover).clamp(0.0, 1.0);
    let track_col = Hsla::from(Rgba {
        r: off_r + (r_on - off_r) * fraction,
        g: off_g + (g_on - off_g) * fraction,
        b: off_b + (b_on - off_b) * fraction,
        a: (off_a + (on_a - off_a) * fraction) * opacity,
    });
    let rim_col = Hsla::from(rgb(0xFF_FF_FF))
        .opacity((0.16 + 0.14 * fraction + 0.10 * f.hover + 0.06 * press) * opacity);
    window.paint_quad(quad(
        bounds(point(px(tx), px(ty)), size(px(tw), px(th))),
        Corners::all(px(th * 0.5)),
        track_col,
        Edges::all(px(0.85)),
        rim_col,
        BorderStyle::Solid,
    ));
    let kr = crate::details::switch_knob(crate::geometry::Box4::new(tx, ty, tw, th), fraction, press);
    let kh = kr.h;
    elevation(window, kr, kh * 0.5, (0.55 + 0.22 * press) * opacity);
    let body_a = (0.96 - press.clamp(0.0, 1.0) * 0.10) * opacity;
    let top = Hsla::from(rgb(0xFF_FF_FF)).opacity(body_a);
    let bot = Hsla::from(rgb(0xE8_EE_F6)).opacity(body_a);
    let knob_rim = Hsla::from(rgb(0xFF_FF_FF)).opacity((0.62 + 0.20 * f.hover) * opacity);
    window.paint_quad(quad(
        bounds(point(px(kr.x), px(kr.y)), size(px(kr.w), px(kr.h))),
        Corners::all(px(kh * 0.5)),
        linear_gradient(
            180.0,
            linear_color_stop(top, 0.0),
            linear_color_stop(bot, 1.0),
        ),
        Edges::all(px(0.8)),
        knob_rim,
        BorderStyle::Solid,
    ));
}

/// Formats a millisecond count as `m:ss`.
pub fn clock_text(ms: f64) -> String {
    let total = (ms.max(0.0) / 1000.0).floor() as u64;
    format!("{}:{:02}", total / 60, total % 60)
}

/// Soft elevation shares GPUI's existing shadow pass.
pub fn elevation(window: &mut Window, r: crate::geometry::Box4, radius: f32, strength: f32) {
    window.paint_drop_shadows(
        bounds(point(px(r.x), px(r.y)), size(px(r.w), px(r.h))),
        Corners::all(px(radius)),
        &[
            BoxShadow::new(px(0.0), px(10.0), Hsla::from(rgb(0)).opacity(0.25 * strength)).blur_radius(px(28.0)),
            BoxShadow::new(px(0.0), px(2.0), Hsla::from(rgb(0)).opacity(0.18 * strength)).blur_radius(px(5.0)),
        ],
    );
}

/// Directional floating drop shadow for pseudo-3D rubber pull: offsets opposite the pull
/// vector and softens as the control lifts off the surface.
pub fn paint_pseudo3d_shadow(
    window: &mut Window,
    r: crate::geometry::Box4,
    radius: f32,
    pull: [f32; 2],
    opacity: f32,
) {
    let mag = (pull[0].hypot(pull[1]) / 11.0).clamp(0.0, 1.2);
    if mag <= 0.015 || opacity <= 0.01 {
        return;
    }
    let ox = -pull[0] * 0.55;
    let oy = 3.0 + 7.5 * mag - pull[1] * 0.42;
    let alpha = mag.min(1.0) * opacity;
    window.paint_drop_shadows(
        bounds(point(px(r.x), px(r.y)), size(px(r.w), px(r.h))),
        Corners::all(px(radius)),
        &[
            BoxShadow::new(px(ox), px(oy), Hsla::from(rgb(0)).opacity(0.20 * alpha))
                .blur_radius(px(14.0 + 14.0 * mag)),
            BoxShadow::new(px(ox * 0.38), px(oy * 0.35), Hsla::from(rgb(0)).opacity(0.14 * alpha))
                .blur_radius(px(4.5 + 3.5 * mag)),
        ],
    );
}

/// Builds a subtle 3D perspective-projected rounded-rectangle path (trapezoid tilt toward `pull`).
/// Uses smooth polyline corner arcs so both fill and stroke are 100% spike-free.
fn build_perspective_round_path(
    r: crate::geometry::Box4,
    radius: f32,
    pull: [f32; 2],
    stroke_width: Option<f32>,
) -> Option<gpui_kit::Path<gpui_kit::Pixels>> {
    let hw = (r.w * 0.5).max(1.0);
    let hh = (r.h * 0.5).max(1.0);
    let cr = radius.clamp(0.0, hw.min(hh));
    let cx = r.x + hw;
    let cy = r.y + hh;
    let tx = (pull[0] / 11.0).clamp(-1.1, 1.1);
    let ty = (pull[1] / 11.0).clamp(-1.1, 1.1);
    // Gentle, natural 3D tilt (~3.5–4% perspective taper at full pull).
    let cam = 4.4_f32;
    let proj = |u: f32, v: f32| {
        let nu = u / hw;
        let nv = v / hh;
        let z = (nu * tx + nv * ty) * 0.16;
        let p = cam / (cam - z);
        point(px(cx + u * p), px(cy + v * p))
    };

    let mut b = match stroke_width {
        Some(sw) => PathBuilder::stroke(px(sw)),
        None => PathBuilder::fill(),
    };
    const ARC_STEPS: usize = 8;
    let corners: [(f32, f32, f32, f32); 4] = [
        (hw - cr, -hh + cr, -std::f32::consts::FRAC_PI_2, 0.0),                        // top-right
        (hw - cr, hh - cr, 0.0, std::f32::consts::FRAC_PI_2),                           // bottom-right
        (-hw + cr, hh - cr, std::f32::consts::FRAC_PI_2, std::f32::consts::PI),         // bottom-left
        (-hw + cr, -hh + cr, std::f32::consts::PI, std::f32::consts::PI * 1.5),         // top-left
    ];
    let mut started = false;
    for &(ccx, ccy, a0, a1) in &corners {
        let steps = if cr > 0.5 { ARC_STEPS } else { 0 };
        for s in 0..=steps {
            let t = if steps == 0 { 0.0 } else { s as f32 / steps as f32 };
            let a = a0 + (a1 - a0) * t;
            let pt = proj(ccx + cr * a.cos(), ccy + cr * a.sin());
            if !started {
                b.move_to(pt);
                started = true;
            } else {
                b.line_to(pt);
            }
        }
    }
    b.close();
    b.build().ok()
}

/// Paints a rounded box with true 3D perspective trapezoid projection whenever `pull` is active,
/// falling back to the fast quad path at rest.
#[allow(clippy::too_many_arguments)]
pub fn paint_perspective_round_box(
    window: &mut Window,
    r: crate::geometry::Box4,
    radius: f32,
    pull: [f32; 2],
    fill: impl Into<gpui_kit::Background>,
    border_width: f32,
    border_col: Hsla,
) {
    if pull[0].hypot(pull[1]) > 0.35 {
        if let Some(path) = build_perspective_round_path(r, radius, pull, None) {
            window.paint_path(path, fill);
        }
        if border_width > 0.05
            && border_col.a > 0.005
            && let Some(path) = build_perspective_round_path(r, radius, pull, Some(border_width))
        {
            window.paint_path(path, border_col);
        }
        return;
    }
    window.paint_quad(quad(
        bounds(point(px(r.x), px(r.y)), size(px(r.w), px(r.h))),
        Corners::all(px(radius)),
        fill,
        Edges::all(px(border_width)),
        border_col,
        BorderStyle::Solid,
    ));
}

/// Subtle directional tilt sheen overlay for pseudo-3D rubber pull: brightens the lifted
/// side facing the pointer and softly shades the opposite edge, clipped to the 3D trapezoid.
pub fn paint_pseudo3d_tilt_sheen(
    window: &mut Window,
    r: crate::geometry::Box4,
    radius: f32,
    pull: [f32; 2],
    opacity: f32,
) {
    let dist = pull[0].hypot(pull[1]);
    let mag = (dist / 11.0).clamp(0.0, 1.0);
    if mag <= 0.015 || opacity <= 0.01 {
        return;
    }
    // CSS gradient angle: direction from stop 0.0 (pulled/lifted side) -> stop 1.0 (opposite shaded side).
    let dx = -pull[0];
    let dy = -pull[1];
    let angle = dx.atan2(-dy).to_degrees();
    let light = is_light_theme();
    let lift_col = Hsla::from(rgb(0xFF_FF_FF)).opacity((if light { 0.28 } else { 0.18 }) * mag * opacity);
    let shade_col = Hsla::from(rgb(0x14_18_1F)).opacity((if light { 0.10 } else { 0.22 }) * mag * opacity);
    let rim_col = Hsla::from(rgb(0xFF_FF_FF)).opacity((if light { 0.45 } else { 0.28 }) * mag * opacity);
    paint_perspective_round_box(
        window,
        r,
        radius,
        pull,
        linear_gradient(
            angle,
            linear_color_stop(lift_col, 0.0),
            linear_color_stop(shade_col, 1.0),
        ),
        0.95,
        rim_col,
    );
}

/// A plain glass icon button: quiet at rest and hover (only the icon bounces
/// gently on hover); a liquid glass circle with a specular rim blooms around
/// the button only while it is held or dragged.
pub fn button_surface(window: &mut Window, r: crate::geometry::Box4, f: crate::interaction::Feedback) {
    button_surface_alpha(window, r, f, 1.0);
}

/// [`button_surface`] modulated by a foreground fade factor `alpha`.
pub fn button_surface_alpha(
    window: &mut Window,
    r: crate::geometry::Box4,
    f: crate::interaction::Feedback,
    alpha: f32,
) {
    let alpha = alpha.clamp(0.0, 1.0);
    if alpha <= 0.005 {
        return;
    }
    let press = f.press.clamp(0.0, 1.0);
    let hover = f.hover.clamp(0.0, 1.0);
    if is_light_theme() {
        if hover <= 0.01 && press <= 0.01 {
            return;
        }
        let scale = (0.94 + 0.06 * hover + 0.04 * press).clamp(0.90, 1.06);
        let w = r.w * scale * (1.0 + f.squeeze[0] * 0.72);
        let h = r.h * scale * (1.0 + f.squeeze[1] * 0.72);
        let x = r.x + (r.w - w) * 0.5 + f.pull[0] * 0.55;
        let y = r.y + (r.h - h) * 0.5 + f.pull[1] * 0.55;
        let radius = w.min(h) * 0.5;
        let vis = (hover * 0.88 + press * 0.12).clamp(0.0, 1.0) * alpha;
        let box_r = crate::geometry::Box4::new(x, y, w, h);
        elevation(window, box_r, radius, 0.24 * vis);
        let top = Hsla::from(rgb(0xFF_FF_FF)).opacity((0.88 - 0.06 * press) * vis);
        let bot = Hsla::from(rgb(0xF1_F5_FA)).opacity((0.80 - 0.06 * press) * vis);
        let rim = Hsla::from(rgb(0x14_18_1F)).opacity((0.10 + 0.05 * press) * vis);
        window.paint_quad(quad(
            bounds(point(px(x), px(y)), size(px(w), px(h))),
            Corners::all(px(radius)),
            linear_gradient(180.0, linear_color_stop(top, 0.0), linear_color_stop(bot, 1.0)),
            Edges::all(px(0.8)),
            rim,
            BorderStyle::Solid,
        ));
        return;
    }
    if hover <= 0.01 && press <= 0.01 {
        return;
    }
    let scale = (0.94 + 0.06 * hover + 0.04 * press).clamp(0.90, 1.06);
    let w = r.w * scale * (1.0 + f.squeeze[0] * 0.72);
    let h = r.h * scale * (1.0 + f.squeeze[1] * 0.72);
    let x = r.x + (r.w - w) * 0.5 + f.pull[0] * 0.55;
    let y = r.y + (r.h - h) * 0.5 + f.pull[1] * 0.55;
    let radius = w.min(h) * 0.5;
    let vis = (hover * 0.85 + press * 0.15).clamp(0.0, 1.0) * alpha;
    let top_stop = Hsla::from(rgb(0xFF_FF_FF)).opacity((0.14 + 0.08 * press) * vis);
    let bot_stop = Hsla::from(rgb(0xB8_C2_D8)).opacity((0.07 + 0.05 * press) * vis);
    let rim_alpha = ((0.20 + 0.16 * press) * vis).clamp(0.0, 0.55);
    window.paint_quad(quad(
        bounds(point(px(x), px(y)), size(px(w), px(h))),
        Corners::all(px(radius)),
        linear_gradient(
            180.0,
            linear_color_stop(top_stop, 0.0),
            linear_color_stop(bot_stop, 1.0),
        ),
        Edges::all(px(0.85)),
        Hsla::from(rgb(0xFF_FF_FF)).opacity(rim_alpha),
        BorderStyle::Solid,
    ));
}

/// Unified window/dialog close button background matching Mini mode's top-right
/// close control: completely borderless at rest, blooming a circular liquid
/// glass lens on hover and press with elastic pull/squeeze.
pub fn paint_close_button_surface(
    window: &mut Window,
    r: crate::geometry::Box4,
    f: crate::interaction::Feedback,
    alpha: f32,
) {
    let alpha = alpha.clamp(0.0, 1.0);
    if alpha <= 0.005 || (f.hover <= 0.01 && f.press <= 0.01) {
        return;
    }
    let press = f.press.clamp(0.0, 1.0);
    let hover = f.hover.clamp(0.0, 1.0);
    let scale = (0.90 + 0.14 * press).max(0.85);
    let lw = r.w * scale * (1.0 + f.squeeze[0] * 0.72);
    let lh = r.h * scale * (1.0 + f.squeeze[1] * 0.72);
    let cx = r.x + r.w * 0.5 + f.pull[0] * 0.55;
    let cy = r.y + r.h * 0.5 + f.pull[1] * 0.55;
    let lens_box = crate::geometry::Box4::new(cx - lw * 0.5, cy - lh * 0.5, lw, lh);
    if is_light_theme() {
        let r_pill = lw.min(lh) * 0.5;
        let vis = (hover * 0.90 + press * 0.10).clamp(0.0, 1.0) * alpha;
        elevation(window, lens_box, r_pill, 0.22 * vis);
        let top = Hsla::from(rgb(0xFF_FF_FF)).opacity((0.88 - 0.08 * press) * vis);
        let bot = Hsla::from(rgb(0xF2_F5_FA)).opacity((0.80 - 0.06 * press) * vis);
        let rim = Hsla::from(rgb(0x14_18_1F)).opacity((0.10 + 0.04 * press) * vis);
        window.paint_quad(quad(
            bounds(point(px(lens_box.x), px(lens_box.y)), size(px(lens_box.w), px(lens_box.h))),
            Corners::all(px(r_pill)),
            linear_gradient(180.0, linear_color_stop(top, 0.0), linear_color_stop(bot, 1.0)),
            Edges::all(px(0.8)),
            rim,
            BorderStyle::Solid,
        ));
        return;
    }
    let swell = (hover * 0.45 + press * 0.48).clamp(0.0, 1.0);
    paint_segmented_lens(window, lens_box, lw.min(lh) * 0.5, swell, f, alpha);
}

/// The window playbar rail: the reference's 6px pill with a white gradient on
/// a blue-grey bed, a soft glow where the fill ends, and no knob until the
/// slider is hovered or dragged.
pub fn progress_rail(window: &mut Window, progress: crate::geometry::Box4, fraction: f32) {
    progress_rail_interactive(window, progress, fraction, crate::interaction::Feedback::default());
}

/// Interactive playbar rail that thickens when held and reveals a liquid lens knob on hover/drag.
pub fn progress_rail_interactive(
    window: &mut Window,
    progress: crate::geometry::Box4,
    fraction: f32,
    f: crate::interaction::Feedback,
) {
    progress_rail_interactive_alpha(window, progress, fraction, f, 1.0);
}

/// [`progress_rail_interactive`] modulated by a foreground fade factor `alpha`.
pub fn progress_rail_interactive_alpha(
    window: &mut Window,
    progress: crate::geometry::Box4,
    fraction: f32,
    f: crate::interaction::Feedback,
    alpha: f32,
) {
    let alpha = alpha.clamp(0.0, 1.0);
    if alpha <= 0.005 {
        return;
    }
    let press = f.press.max(0.0);
    let compact_bar = progress.h <= 5.0;
    let base_h = if compact_bar { progress.h.max(2.0) } else { 6.0 };
    let h = base_h * (1.0 + 0.32 * press + 0.08 * f.hover);
    let center_y = if compact_bar {
        progress.y + progress.h * 0.5
    } else {
        progress.y + 6.0
    };
    let y = center_y - h * 0.5;
    let rail_bg = if is_light_theme() {
        Hsla::from(rgb(0x14_18_1F)).opacity((0.12 + 0.05 * f.hover) * alpha)
    } else {
        Hsla::from(rgb(0xCD_D3_EB)).opacity((0.22 + 0.06 * f.hover) * alpha)
    };
    fill_round(
        window,
        progress.x,
        y,
        progress.w,
        h,
        h * 0.5,
        rail_bg,
    );
    let clamped = fraction.clamp(0.0, 1.0);
    let filled = progress.w * clamped;
    if filled > 0.5 {
        let (fill_start, fill_end) = if is_light_theme() {
            (text(0.45 * alpha), text(0.88 * alpha))
        } else {
            (text(0.42 * alpha), text(alpha))
        };
        window.paint_quad(quad(
            bounds(point(px(progress.x), px(y)), size(px(filled), px(h))),
            Corners::all(px(h * 0.5)),
            linear_gradient(
                90.0,
                linear_color_stop(fill_start, 0.0),
                linear_color_stop(fill_end, 1.0),
            ),
            Edges::default(),
            Hsla::default(),
            BorderStyle::Solid,
        ));
        let glow_w = 24.0_f32.min(filled);
        if is_light_theme() {
            let white = Hsla::from(rgb(0xFF_FF_FF));
            window.paint_quad(quad(
                bounds(
                    point(px(progress.x + filled - glow_w), px(y)),
                    size(px(glow_w), px(h)),
                ),
                Corners::all(px(h * 0.5)),
                linear_gradient(
                    90.0,
                    linear_color_stop(white.opacity(0.0), 0.0),
                    linear_color_stop(white.opacity((0.35 + 0.25 * press) * alpha), 1.0),
                ),
                Edges::default(),
                Hsla::default(),
                BorderStyle::Solid,
            ));
        } else {
            window.paint_quad(quad(
                bounds(
                    point(px(progress.x + filled - glow_w), px(y)),
                    size(px(glow_w), px(h)),
                ),
                Corners::all(px(h * 0.5)),
                linear_gradient(
                    90.0,
                    linear_color_stop(text(0.0), 0.0),
                    linear_color_stop(text(0.7 * alpha), 1.0),
                ),
                Edges::default(),
                Hsla::default(),
                BorderStyle::Solid,
            ));
            window.paint_drop_shadows(
                bounds(
                    point(px(progress.x + filled - glow_w), px(y)),
                    size(px(glow_w), px(h)),
                ),
                Corners::all(px(h * 0.5)),
                &[BoxShadow::new(px(0.0), px(0.0), text(0.30 * alpha)).blur_radius(px(5.0))],
            );
        }
    }
    let reveal = (f.hover + press).clamp(0.0, 1.0) * alpha;
    if reveal > 0.01 {
        let base_d = 11.0 + 5.0 * press;
        let kw = base_d * (1.0 + f.squeeze[0] * 0.5);
        let kh = base_d * (1.0 + f.squeeze[1] * 0.5);
        let kx = (progress.x + filled).clamp(progress.x + kw * 0.5, progress.right() - kw * 0.5);
        let ky = y + h * 0.5;
        let kr = crate::geometry::Box4::new(kx - kw * 0.5, ky - kh * 0.5, kw, kh);
        elevation(window, kr, kh * 0.5, 0.55 * reveal);
        if is_light_theme() {
            let body_a = (0.97 - press.clamp(0.0, 1.0) * 0.12) * reveal;
            let top = Hsla::from(rgb(0xFF_FF_FF)).opacity(body_a);
            let bot = Hsla::from(rgb(0xF1_F4_F9)).opacity(body_a);
            let rim = Hsla::from(rgb(0x14_18_1F)).opacity((0.14 + 0.08 * press) * reveal);
            window.paint_quad(quad(
                bounds(point(px(kr.x), px(kr.y)), size(px(kr.w), px(kr.h))),
                Corners::all(px(kh * 0.5)),
                linear_gradient(
                    180.0,
                    linear_color_stop(top, 0.0),
                    linear_color_stop(bot, 1.0),
                ),
                Edges::all(px(0.85)),
                rim,
                BorderStyle::Solid,
            ));
        } else {
            let body_alpha = (0.92 * (1.0 - press * 0.65)) * reveal;
            window.paint_quad(quad(
                bounds(point(px(kr.x), px(kr.y)), size(px(kr.w), px(kr.h))),
                Corners::all(px(kh * 0.5)),
                linear_gradient(
                    145.0,
                    linear_color_stop(text((body_alpha + 0.08 * alpha).min(1.0)), 0.0),
                    linear_color_stop(text(body_alpha * 0.85), 1.0),
                ),
                Edges::all(px(0.85)),
                text((0.85 * reveal).min(1.0)),
                BorderStyle::Solid,
            ));
        }
    }
}

/// `artistLabel` from `src/shared/track-labels.ts`.
///
/// Presentation only: the provider's artist keeps the album in the same field
/// ("Birdy — Beautiful Lies (Deluxe)"), and the cover shows just the name.
/// Never use this string for SMTC identity or a lyric lookup.
pub fn artist_label(artist: &str, album: &str) -> String {
    let label = artist.trim();
    let album = album.trim();
    if !album.is_empty() {
        let lower_label = label.to_lowercase();
        let lower_album = album.to_lowercase();
        if lower_label.ends_with(&lower_album) {
            let cut = label.len().saturating_sub(album.len());
            if label.is_char_boundary(cut)
                && let Some(name) = strip_trailing_separator(&label[..cut])
                && !name.is_empty()
            {
                return name;
            }
        }
    }
    match label.split_once(" — ") {
        Some((head, _)) => {
            let head = head.trim();
            if head.is_empty() {
                label.to_string()
            } else {
                head.to_string()
            }
        }
        None => label.to_string(),
    }
}

/// `/(?:\s+[—–-]\s*|\s*[·•|]\s*)$/`, applied to the album prefix.
///
/// The two alternatives differ on purpose: a dash only counts as a separator
/// when whitespace precedes it, while the low dots and the pipe do not. A bare
/// hyphen inside a name ("Jay-Z") must therefore survive.
fn strip_trailing_separator(prefix: &str) -> Option<String> {
    let trimmed = prefix.trim_end();
    for separator in ["—", "–", "-"] {
        if let Some(head) = trimmed.strip_suffix(separator)
            && head.ends_with(char::is_whitespace)
        {
            return Some(head.trim().to_string());
        }
    }
    for separator in ["·", "•", "|"] {
        if let Some(head) = trimmed.strip_suffix(separator) {
            return Some(head.trim().to_string());
        }
    }
    None
}

#[cfg(test)]
mod track_label_tests {
    use super::artist_label;

    #[test]
    fn an_artist_that_ends_with_the_album_drops_the_album() {
        assert_eq!(
            artist_label("Birdy — Beautiful Lies (Deluxe)", "Beautiful Lies (Deluxe)"),
            "Birdy"
        );
        assert_eq!(artist_label("Birdy - Beautiful Lies", "Beautiful Lies"), "Birdy");
        assert_eq!(artist_label("Birdy · Beautiful Lies", "Beautiful Lies"), "Birdy");
    }

    #[test]
    fn a_hyphen_inside_a_name_is_not_a_separator() {
        assert_eq!(artist_label("Jay-Z", "Z"), "Jay-Z");
        assert_eq!(artist_label("Jay-Z", ""), "Jay-Z");
    }

    #[test]
    fn an_artist_album_pair_is_split_when_the_album_field_is_empty() {
        assert_eq!(artist_label("Birdy — Beautiful Lies", ""), "Birdy");
        assert_eq!(artist_label("  Birdy  ", ""), "Birdy");
        assert_eq!(artist_label("", ""), "");
    }

    #[test]
    fn a_prefix_that_is_only_a_separator_keeps_the_original_label() {
        assert_eq!(artist_label(" — Album", "Album"), "— Album");
    }

    static THEME_TEST_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());

    #[test]
    fn with_light_theme_restores_previous_state_on_return_and_panic() {
        let _guard = THEME_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        use super::{is_light_theme, set_light_theme, with_light_theme};
        set_light_theme(false);
        with_light_theme(true, || {
            assert!(is_light_theme());
            with_light_theme(false, || {
                assert!(!is_light_theme());
            });
            assert!(is_light_theme());
        });
        assert!(!is_light_theme());
        let _ = std::panic::catch_unwind(|| {
            with_light_theme(true, || panic!("simulated paint panic"));
        });
        assert!(!is_light_theme());
    }

    #[test]
    fn segmented_lens_glides_between_slots_and_swells_while_held() {
        let mut lens = super::SegmentedLens::default();
        let base_well = crate::geometry::Box4::new(8.0, 6.0, 236.0, 32.0);
        lens.step(1.0, 56.0, false, 16.0);
        assert!(!lens.pending());
        assert_eq!(lens.well_rect(base_well).w, base_well.w);

        // Press and drag freely across the 4 slots.
        lens.update_drag(180.0, 10.0, 232.0, 4, 1.0);
        assert!(lens.is_dragging());
        lens.step(1.0, 56.0, true, 16.0);
        assert!(lens.pending());
        assert!(lens.swell() > 0.0);
        let expanded_well = lens.well_rect(base_well);
        assert!(expanded_well.w > base_well.w);
        assert!(expanded_well.h > base_well.h);
        let r_held = lens.rect(10.0, 8.0, 28.0, crate::interaction::Feedback::default());
        assert!(r_held.h > 28.0);
        assert!(r_held.w > 56.0);
        assert_eq!(lens.slot_at(10.0, 232.0, 4, 180.0), 2);
        assert_eq!(lens.slot_at(10.0, 232.0, 4, 235.0), 3);

        // Release onto slot 2 and let the underdamped jelly spring settle.
        lens.end_drag();
        assert!(!lens.is_dragging());
        for _ in 0..160 {
            lens.step(117.0, 56.0, false, 16.0);
        }
        assert!(lens.settled_near_target());
        assert!(!lens.pending());
        let r_settled = lens.rect(10.0, 8.0, 28.0, crate::interaction::Feedback::default());
        assert!((r_settled.x - 127.0).abs() < 0.5);
        assert!((r_settled.h - 28.0).abs() < 0.2);
    }

    #[test]
    fn segmented_crossfade_overlaps_smoothly_and_fling_projects_next_slot() {
        let (r0, g0) = super::segmented_crossfade(0.0);
        assert!((r0 - 1.0).abs() < 0.001 && g0 == 0.0);
        let (r_mid, g_mid) = super::segmented_crossfade(0.35);
        assert!(r_mid > 0.1 && r_mid < 0.9, "rest pill blooms during release: {r_mid}");
        assert!(g_mid > 0.6, "glass remains visible during overlap: {g_mid}");
        let (r1, g1) = super::segmented_crossfade(1.0);
        assert_eq!(r1, 0.0);
        assert!((g1 - 1.0).abs() < 0.001);

        let mut lens = super::SegmentedLens::default();
        lens.step(1.0, 56.0, false, 16.0);
        for step in 0..4 {
            lens.update_drag(30.0 + step as f32 * 22.0, 10.0, 232.0, 4, 1.0);
            lens.step(1.0, 56.0, true, 16.0);
        }
        // Cursor is still inside slot 1 (at x = 112 -> 102/58 = 1.75), but strong rightward velocity projects into slot 2.
        assert_eq!(lens.slot_at(10.0, 232.0, 4, 112.0), 1);
        assert_eq!(lens.slot_at_release(10.0, 232.0, 4, 112.0), 2);
    }

    #[test]
    fn with_theme_mode_and_lens_magnification_work_on_both_axes() {
        let _guard = THEME_TEST_LOCK.lock().unwrap_or_else(|e| e.into_inner());
        use super::{is_clear_glass, is_light_theme, lens_slot_magnification, theme_mode, with_theme_mode};
        use crate::geometry::Box4;
        use crate::theme::ThemeMode;

        with_theme_mode(ThemeMode::Clear, || {
            assert_eq!(theme_mode(), ThemeMode::Clear);
            assert!(!is_light_theme());
            assert!(is_clear_glass());
            with_theme_mode(ThemeMode::Dark, || {
                assert_eq!(theme_mode(), ThemeMode::Dark);
                assert!(!is_light_theme());
                assert!(!is_clear_glass());
            });
            assert_eq!(theme_mode(), ThemeMode::Clear);
        });

        let slot = Box4::new(20.0, 10.0, 60.0, 32.0);
        let (scale_idle, illum_idle) = lens_slot_magnification(slot, slot, 0.0);
        assert_eq!(scale_idle, 1.0);
        assert_eq!(illum_idle, 0.0);

        let (scale_full, illum_full) = lens_slot_magnification(slot, slot, 1.0);
        assert!((scale_full - 1.18).abs() < 0.001);
        assert!((illum_full - 1.0).abs() < 0.001);

        let far = Box4::new(200.0, 10.0, 60.0, 32.0);
        let (scale_far, illum_far) = lens_slot_magnification(slot, far, 1.0);
        assert_eq!(scale_far, 1.0);
        assert_eq!(illum_far, 0.0);
    }
}

/// A tactile, quiet surface: hover lifts the rim, press compresses the fill.
pub fn control_surface(window: &mut Window, r: crate::geometry::Box4, f: crate::interaction::Feedback, selected: bool) {
    control_surface_shape(window, r, f, selected, 1.0, None);
}
pub fn control_surface_alpha(window: &mut Window, r: crate::geometry::Box4, f: crate::interaction::Feedback, selected: bool, opacity: f32) {
    control_surface_shape(window, r, f, selected, opacity, Some(10.0));
}
pub fn control_surface_alpha_radius(
    window: &mut Window,
    r: crate::geometry::Box4,
    f: crate::interaction::Feedback,
    selected: bool,
    opacity: f32,
    radius: f32,
) {
    control_surface_shape(window, r, f, selected, opacity, Some(radius));
}
fn control_surface_shape(
    window: &mut Window,
    r: crate::geometry::Box4,
    f: crate::interaction::Feedback,
    selected: bool,
    opacity: f32,
    fixed_radius: Option<f32>,
) {
    let factor=(64.0/r.w.max(64.0)).min(1.0);
    let press=f.press.max(0.0);
    let w=r.w*(1.0+f.squeeze[0]*factor);let h=r.h*(1.0+f.squeeze[1]*factor);
    let x=r.x+(r.w-w)*0.5+f.pull[0]*factor;let y=r.y+(r.h-h)*0.5+f.pull[1]*factor;
    let radius = fixed_radius.map(|r| r.min(w.min(h) * 0.5)).unwrap_or_else(|| w.min(h) * 0.5);
    if is_light_theme() {
        // Airy, borderless light neutral-grey highlight for macOS-style light menus & controls.
        let base = if selected { 0.042 } else { 0.0 };
        let fill_a = (base + f.hover * 0.048 + press * 0.032) * opacity;
        if fill_a <= 0.001 {
            return;
        }
        let neutral = Hsla::from(rgb(0x14_18_1F));
        fill_round(window, x, y, w, h, radius, neutral.opacity(fill_a.min(0.14)));
        return;
    }
    let base=if selected {0.13} else {0.0};
    let alpha=(base+f.hover*0.09+press*0.045+f.flash*0.08)*opacity;
    let gleam=(f.hover*0.11+press*0.05+f.flash*0.10)*opacity;
    let rim=((if selected {0.20} else {0.0})+f.hover*0.22+press*0.12+f.flash*0.16)*opacity;
    if alpha <= 0.001 && rim <= 0.001 {
        return;
    }
    window.paint_quad(quad(
        bounds(point(px(x), px(y)), size(px(w), px(h))),
        Corners::all(px(radius)),
        linear_gradient(
            180.0,
            linear_color_stop(text((alpha + gleam).min(1.0)), 0.0),
            linear_color_stop(text((alpha * 0.62).min(1.0)), 1.0),
        ),
        Edges::all(px(0.8)),
        text(rim.min(1.0)),
        BorderStyle::Solid,
    ));
}

/// Shared sliding, free-dragging, and jelly-deforming selection capsule for `.lg-segmented` controls.
pub struct SegmentedLens {
    x: crate::spring::Spring,
    tail_x: crate::spring::Spring,
    width: crate::spring::Spring,
    swell: crate::spring::Spring,
    jelly: crate::spring::Spring,
    drag_x: Option<f32>,
    prev_drag_target: Option<f32>,
    last_vx: f32,
    drag_vx: f32,
    initialized: bool,
}

impl Default for SegmentedLens {
    fn default() -> Self {
        let mut x = crate::spring::Spring::new(0.0);
        let mut tail_x = crate::spring::Spring::new(0.0);
        let mut width = crate::spring::Spring::new(56.0);
        let mut swell = crate::spring::Spring::new(0.0);
        let mut jelly = crate::spring::Spring::new(0.0);
        x.update_params(crate::spring::SpringParams::new(88.0, 16.5));
        tail_x.update_params(crate::spring::SpringParams::new(54.0, 13.8));
        width.update_params(crate::spring::SpringParams::new(105.0, 17.5));
        swell.update_params(crate::spring::SpringParams::new(34.0, 11.8));
        jelly.update_params(crate::spring::SpringParams::new(120.0, 17.2));
        Self {
            x,
            tail_x,
            width,
            swell,
            jelly,
            drag_x: None,
            prev_drag_target: None,
            last_vx: 0.0,
            drag_vx: 0.0,
            initialized: false,
        }
    }
}

impl SegmentedLens {
    pub fn update_drag(&mut self, cursor_x: f32, track_x: f32, track_w: f32, count: usize, pad: f32) {
        let cell_w = track_w / count.max(1) as f32;
        let slot_w = (cell_w - 2.0 * pad).max(16.0);
        let min_x = pad;
        let max_x = (track_w - slot_w - pad).max(min_x);
        let raw = cursor_x - track_x - slot_w * 0.5;
        let clamped = if raw < min_x {
            min_x - (min_x - raw).min(44.0) * 0.34
        } else if raw > max_x {
            max_x + (raw - max_x).min(44.0) * 0.34
        } else {
            raw
        };
        self.drag_x = Some(clamped);
    }

    pub fn end_drag(&mut self) {
        self.drag_x = None;
        self.prev_drag_target = None;
        self.drag_vx = 0.0;
    }

    pub fn is_dragging(&self) -> bool {
        self.drag_x.is_some()
    }

    pub fn slot_at(&self, track_x: f32, track_w: f32, count: usize, cursor_x: f32) -> usize {
        if count <= 1 {
            return 0;
        }
        let cell_w = (track_w / count as f32).max(1.0);
        let idx = ((cursor_x - track_x) / cell_w).floor() as isize;
        idx.clamp(0, count as isize - 1) as usize
    }

    /// Chooses the target slot on pointer release, factoring in flick velocity
    /// so throwing the capsule smoothly commits to the thrown-to segment.
    pub fn slot_at_release(&self, track_x: f32, track_w: f32, count: usize, cursor_x: f32) -> usize {
        if count <= 1 {
            return 0;
        }
        let cell_w = (track_w / count as f32).max(1.0);
        let fling_shift = if self.drag_vx.abs() > 160.0 {
            (self.drag_vx * 0.095).clamp(-cell_w * 0.92, cell_w * 0.92)
        } else {
            0.0
        };
        self.slot_at(track_x, track_w, count, cursor_x + fling_shift)
    }

    pub fn step(&mut self, slot_x: f32, slot_w: f32, held: bool, dt_ms: f64) {
        let target_x = self.drag_x.unwrap_or(slot_x);
        let desired_x_params = if self.drag_x.is_some() {
            crate::spring::SpringParams::new(2200.0, 82.0)
        } else {
            crate::spring::SpringParams::new(88.0, 16.5)
        };
        let desired_tail_params = if self.drag_x.is_some() {
            crate::spring::SpringParams::new(150.0, 18.0)
        } else {
            crate::spring::SpringParams::new(54.0, 13.8)
        };
        let desired_swell_params = if held || self.drag_x.is_some() {
            crate::spring::SpringParams::new(190.0, 21.0)
        } else {
            crate::spring::SpringParams::new(34.0, 11.8)
        };
        if !self.initialized {
            self.x.update_params(desired_x_params);
            self.tail_x.update_params(desired_tail_params);
            self.swell.update_params(desired_swell_params);
            self.x.set_position(target_x as f64);
            self.tail_x.set_position(target_x as f64);
            self.width.set_position(slot_w as f64);
            self.initialized = true;
        } else {
            if self.x.params() != desired_x_params {
                self.x.update_params(desired_x_params);
            }
            if self.tail_x.params() != desired_tail_params {
                self.tail_x.update_params(desired_tail_params);
            }
            if self.swell.params() != desired_swell_params {
                self.swell.update_params(desired_swell_params);
            }
            self.x.set_target_position(target_x as f64);
            self.tail_x.set_target_position(target_x as f64);
            self.width.set_target_position(slot_w as f64);
        }
        let travel_swell = if !held && self.drag_x.is_none() {
            let rem = (self.x.target() - self.x.position()).abs() as f32;
            (rem / 28.0).clamp(0.0, 0.48) as f64
        } else {
            0.0
        };
        self.swell.set_target_position(if held || self.drag_x.is_some() {
            1.0
        } else {
            travel_swell
        });
        let dt_s = (dt_ms.clamp(0.0, 100.0)) / 1000.0;
        let prev_x = self.x.position() as f32;
        self.x.update(dt_s);
        self.tail_x.update(dt_s);
        self.width.update(dt_s);
        self.swell.update(dt_s);
        let vx = if dt_s > 0.0001 {
            (self.x.position() as f32 - prev_x) / dt_s as f32
        } else {
            0.0
        };
        self.last_vx = vx;
        if let Some(dx) = self.drag_x {
            if let Some(prev) = self.prev_drag_target
                && dt_s > 0.0001
            {
                let pointer_vx = (dx - prev) / dt_s as f32;
                self.drag_vx = self.drag_vx * 0.42 + pointer_vx * 0.58;
            }
            self.prev_drag_target = Some(dx);
        } else {
            self.prev_drag_target = None;
            self.drag_vx *= 0.85;
        }
        let stretch_target = (((vx.abs() / 440.0).min(1.0)).powf(1.35) * 0.24) as f64;
        self.jelly.set_target_position(stretch_target);
        self.jelly.update(dt_s);
    }

    /// Expands the groove well noticeably along both axes while dragging the liquid slider.
    pub fn well_rect_axis(&self, base: crate::geometry::Box4, vertical: bool) -> crate::geometry::Box4 {
        let s = (self.swell.position() as f32).clamp(-0.08, 1.25);
        let (dw, dh) = if vertical {
            ((6.0 * s).max(base.w * 0.11 * s), (10.0 * s).max(base.h * 0.028 * s))
        } else {
            ((10.0 * s).max(base.w * 0.028 * s), (6.0 * s).max(base.h * 0.11 * s))
        };
        crate::geometry::Box4::new(
            base.x - dw * 0.5,
            base.y - dh * 0.5,
            base.w + dw,
            base.h + dh,
        )
    }

    pub fn well_rect(&self, base: crate::geometry::Box4) -> crate::geometry::Box4 {
        self.well_rect_axis(base, false)
    }

    pub fn rect(
        &self,
        track_x: f32,
        track_y: f32,
        track_h: f32,
        f: crate::interaction::Feedback,
    ) -> crate::geometry::Box4 {
        let swell = (self.swell.position() as f32).clamp(-0.10, 1.30);
        let jelly = (self.jelly.position() as f32).clamp(-0.22, 0.30);
        let base_w = (self.width.position() as f32).max(16.0);
        let head = self.x.position() as f32;
        let tail = self.tail_x.position() as f32;
        let tail_delta = tail - head;
        let tail_left = (tail_delta * 0.55).min(0.0).max(-base_w * 0.42);
        let tail_right = (tail_delta * 0.55).max(0.0).min(base_w * 0.42);
        let base_x = track_x + head + tail_left;
        let tailed_w = base_w + (tail_right - tail_left);
        let tail_thin = ((tail_delta.abs() / base_w.max(1.0)) * 0.14).min(0.12);
        let sx = (1.0 + 0.36 * swell) * (1.0 + jelly * 0.65) * (1.0 + f.squeeze[0] * 0.35);
        let squash = (0.18 * jelly + 0.28 * tail_thin).min(0.30 * swell.max(0.0));
        let sy = (1.0 + 0.66 * swell) * (1.0 - squash) * (1.0 + f.squeeze[1] * 0.35);
        let w = tailed_w * sx;
        let h = track_h * sy;
        let x = base_x + (tailed_w - w) * 0.5 + f.pull[0] * 0.35;
        let y = track_y + (track_h - h) * 0.5 + f.pull[1] * 0.25;
        crate::geometry::Box4::new(x, y, w, h)
    }

    /// Computes a vertical sliding/jelly selection box for vertical segmented rails.
    pub fn v_rect(
        &self,
        list_x: f32,
        list_y: f32,
        list_w: f32,
        f: crate::interaction::Feedback,
    ) -> crate::geometry::Box4 {
        let swell = (self.swell.position() as f32).clamp(-0.10, 1.30);
        let jelly = (self.jelly.position() as f32).clamp(-0.22, 0.30);
        let base_h = (self.width.position() as f32).max(16.0);
        let head = self.x.position() as f32;
        let tail = self.tail_x.position() as f32;
        let tail_delta = tail - head;
        let tail_top = (tail_delta * 0.55).min(0.0).max(-base_h * 0.42);
        let tail_bot = (tail_delta * 0.55).max(0.0).min(base_h * 0.42);
        let base_y = list_y + head + tail_top;
        let tailed_h = base_h + (tail_bot - tail_top);
        let tail_thin = ((tail_delta.abs() / base_h.max(1.0)) * 0.12).min(0.10);
        let sy = (1.0 + 0.40 * swell) * (1.0 + jelly * 0.6) * (1.0 + f.squeeze[1] * 0.35);
        let sx = (1.0 + 0.10 * swell) * (1.0 - 0.30 * jelly - tail_thin) * (1.0 + f.squeeze[0] * 0.35);
        let w = list_w * sx;
        let h = tailed_h * sy;
        let x = list_x + (list_w - w) * 0.5 + f.pull[0] * 0.25;
        let y = base_y + (tailed_h - h) * 0.5 + f.pull[1] * 0.35;
        crate::geometry::Box4::new(x, y, w, h)
    }

    pub fn swell(&self) -> f32 {
        self.swell.position() as f32
    }

    pub fn settled_near_target(&self) -> bool {
        self.initialized
            && self.drag_x.is_none()
            && (self.x.position() - self.x.target()).abs() < 0.8
            && self.last_vx.abs() < 12.0
            && self.swell.position().abs() < 0.12
    }

    pub fn pending(&self) -> bool {
        self.initialized
            && (self.drag_x.is_some()
                || !self.x.arrived()
                || !self.tail_x.arrived()
                || !self.width.arrived()
                || !self.swell.arrived()
                || !self.jelly.arrived())
    }

    pub fn reset(&mut self) {
        self.drag_x = None;
        self.prev_drag_target = None;
        self.last_vx = 0.0;
        self.drag_vx = 0.0;
        self.initialized = false;
    }
}

/// Paints the translucent rounded glass bed behind a segmented selector.
pub fn paint_segmented_well(window: &mut Window, r: crate::geometry::Box4, radius: f32, opacity: f32) {
    let radius = radius.min(r.w.min(r.h) * 0.5);
    if is_clear_glass() {
        elevation(window, r, radius, 0.10 * opacity);
        let top = Hsla::from(rgb(0xFF_FF_FF)).opacity(0.09 * opacity);
        let bot = Hsla::from(rgb(0xFF_FF_FF)).opacity(0.04 * opacity);
        let rim = Hsla::from(rgb(0xFF_FF_FF)).opacity(0.18 * opacity);
        window.paint_quad(quad(
            bounds(point(px(r.x), px(r.y)), size(px(r.w), px(r.h))),
            Corners::all(px(radius)),
            linear_gradient(
                180.0,
                linear_color_stop(top, 0.0),
                linear_color_stop(bot, 1.0),
            ),
            Edges::all(px(0.95)),
            rim,
            BorderStyle::Solid,
        ));
        return;
    }
    if is_light_theme() {
        elevation(window, r, radius, 0.11 * opacity);
        let top = Hsla::from(rgb(0xFF_FF_FF)).opacity(0.44 * opacity);
        let bot = Hsla::from(rgb(0xF6_F8_FC)).opacity(0.32 * opacity);
        let rim = Hsla::from(rgb(0xFF_FF_FF)).opacity(0.68 * opacity);
        window.paint_quad(quad(
            bounds(point(px(r.x), px(r.y)), size(px(r.w), px(r.h))),
            Corners::all(px(radius)),
            linear_gradient(
                180.0,
                linear_color_stop(top, 0.0),
                linear_color_stop(bot, 1.0),
            ),
            Edges::all(px(0.95)),
            rim,
            BorderStyle::Solid,
        ));
        return;
    }
    elevation(window, r, radius, 0.34 * opacity);
    let top = Hsla::from(rgb(0x1E_22_2B)).opacity(0.84 * opacity);
    let bot = Hsla::from(rgb(0x16_19_20)).opacity(0.80 * opacity);
    let rim = Hsla::from(rgb(0xFF_FF_FF)).opacity(0.11 * opacity);
    window.paint_quad(quad(
        bounds(point(px(r.x), px(r.y)), size(px(r.w), px(r.h))),
        Corners::all(px(radius)),
        linear_gradient(
            180.0,
            linear_color_stop(top, 0.0),
            linear_color_stop(bot, 1.0),
        ),
        Edges::all(px(0.85)),
        rim,
        BorderStyle::Solid,
    ));
}

/// Paints the quiet, borderless neutral selection pill shown when a segmented selector is at rest
/// (matches the clean iOS 26 tab bar aesthetic in both light and dark modes).
pub fn paint_segmented_rest_pill(
    window: &mut Window,
    r: crate::geometry::Box4,
    radius: f32,
    _accent_hex: u32,
    rest_alpha: f32,
    opacity: f32,
) {
    let a = (rest_alpha * opacity).clamp(0.0, 1.0);
    if a <= 0.01 {
        return;
    }
    let r_pill = radius.min(r.w.min(r.h) * 0.5);
    if is_clear_glass() {
        window.paint_subpixel_quad(quad(
            bounds(point(px(r.x), px(r.y)), size(px(r.w), px(r.h))),
            Corners::all(px(r_pill)),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.14 * a),
            Edges::all(px(0.8)),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.24 * a),
            BorderStyle::Solid,
        ));
        return;
    }
    let col = if is_light_theme() {
        Hsla::from(rgb(0x14_18_1F)).opacity(0.065 * a)
    } else {
        Hsla::from(rgb(0xFF_FF_FF)).opacity(0.11 * a)
    };
    fill_round_subpixel(window, r.x, r.y, r.w, r.h, r_pill, col);
}

/// Paints the subtle specular shell of the `.lg-selection-lens` droplet only while sliding/dragging.
pub fn paint_segmented_lens(
    window: &mut Window,
    r: crate::geometry::Box4,
    _radius: f32,
    swell: f32,
    f: crate::interaction::Feedback,
    opacity: f32,
) {
    let swell = swell.clamp(0.0, 1.25);
    if swell <= 0.001 {
        return;
    }
    let (_, strength) = segmented_crossfade(swell);
    let r_pill = r.h * 0.5;
    let elev = if is_light_theme() { 0.34 } else { 0.22 };
    elevation(window, r, r_pill, (elev * swell * strength) * opacity);
    let top_alpha = (0.03 * swell + 0.018 * f.hover) * strength * opacity;
    let bot_alpha = (0.008 * swell + 0.006 * f.hover) * strength * opacity;
    window.paint_subpixel_quad(quad(
        bounds(point(px(r.x), px(r.y)), size(px(r.w), px(r.h))),
        Corners::all(px(r_pill)),
        linear_gradient(
            150.0 + f.focus[0] * 35.0,
            linear_color_stop(text(top_alpha.min(1.0)), 0.0),
            linear_color_stop(text(bot_alpha.min(1.0)), 1.0),
        ),
        Edges::default(),
        gpui_kit::transparent_black(),
        BorderStyle::Solid,
    ));
}

/// Paints an integrated `.lg-stepper` capsule well and its left/right `-` / `+` buttons.
#[allow(clippy::too_many_arguments)]
pub fn paint_stepper(
    window: &mut Window,
    minus_rect: crate::geometry::Box4,
    plus_rect: crate::geometry::Box4,
    minus_feedback: crate::interaction::Feedback,
    plus_feedback: crate::interaction::Feedback,
    label: &str,
    enabled: bool,
    opacity: f32,
) {
    let well = crate::geometry::Box4::new(
        minus_rect.x - 2.0,
        minus_rect.y - 1.0,
        (plus_rect.right() - minus_rect.x) + 4.0,
        minus_rect.h + 2.0,
    );
    let r = well.h * 0.5;
    let light = is_light_theme();
    let clear = is_clear_glass();
    let step_bg = if clear {
        Hsla::from(rgb(0xFF_FF_FF)).opacity(0.08 * opacity)
    } else if light {
        Hsla::from(rgb(0x14_18_1F)).opacity(0.058 * opacity)
    } else {
        Hsla::from(rgb(0x09_0A_0D)).opacity(0.28 * opacity)
    };
    fill_round(window, well.x, well.y, well.w, well.h, r, step_bg);
    if !light {
        fill_round(window, well.x, well.y, well.w, well.h, r, text(0.07 * opacity));
    }
    stroke_round(
        window,
        well.x,
        well.y,
        well.w,
        well.h,
        r,
        0.85,
        if clear {
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.28 * opacity)
        } else {
            text((if light { 0.09 } else { 0.14 }) * opacity)
        },
    );
    for (b, f, sym) in [(minus_rect, minus_feedback, "−"), (plus_rect, plus_feedback, "+")] {
        let press = f.press.max(0.0);
        let scale = 1.0 - 0.06 * press + 0.02 * f.hover;
        let bw = b.w * scale;
        let bh = b.h * scale;
        let bx = b.x + (b.w - bw) * 0.5 + f.pull[0] * 0.25;
        let by = b.y + (b.h - bh) * 0.5 + f.pull[1] * 0.25;
        if clear {
            let top = Hsla::from(rgb(0xFF_FF_FF)).opacity((0.10 + 0.10 * f.hover - 0.03 * press).clamp(0.0, 1.0) * opacity);
            let bot = Hsla::from(rgb(0xFF_FF_FF)).opacity((0.04 + 0.06 * f.hover - 0.02 * press).clamp(0.0, 1.0) * opacity);
            let rim = Hsla::from(rgb(0xFF_FF_FF)).opacity((0.18 + 0.16 * f.hover) * opacity);
            window.paint_quad(quad(
                bounds(point(px(bx), px(by)), size(px(bw), px(bh))),
                Corners::all(px(bh * 0.5)),
                linear_gradient(180.0, linear_color_stop(top, 0.0), linear_color_stop(bot, 1.0)),
                Edges::all(px(0.85)),
                rim,
                BorderStyle::Solid,
            ));
        } else if light {
            let btn_box = crate::geometry::Box4::new(bx, by, bw, bh);
            if f.hover > 0.02 {
                elevation(window, btn_box, bh * 0.5, 0.18 * f.hover * opacity);
            }
            let top = Hsla::from(rgb(0xFF_FF_FF)).opacity((0.76 + 0.18 * f.hover - 0.08 * press).clamp(0.0, 1.0) * opacity);
            let bot = Hsla::from(rgb(0xF1_F4_F9)).opacity((0.68 + 0.16 * f.hover - 0.06 * press).clamp(0.0, 1.0) * opacity);
            let rim = Hsla::from(rgb(0x14_18_1F)).opacity((0.09 + 0.04 * f.hover + 0.04 * press) * opacity);
            window.paint_quad(quad(
                bounds(point(px(bx), px(by)), size(px(bw), px(bh))),
                Corners::all(px(bh * 0.5)),
                linear_gradient(180.0, linear_color_stop(top, 0.0), linear_color_stop(bot, 1.0)),
                Edges::all(px(0.75)),
                rim,
                BorderStyle::Solid,
            ));
        } else {
            let fill_a = (0.06 + 0.12 * f.hover + 0.08 * press + 0.14 * f.flash) * opacity;
            fill_round(window, bx, by, bw, bh, bh * 0.5, text(fill_a));
            if f.hover > 0.01 || press > 0.01 {
                stroke_round(window, bx, by, bw, bh, bh * 0.5, 0.75, text((0.22 * f.hover + 0.28 * press) * opacity));
            }
        }
        paint_text_box_centred(
            window,
            sym,
            b,
            15.0,
            500.0,
            text(if enabled { 0.92 } else { 0.28 } * opacity),
        );
    }
    let mid_x = minus_rect.right() + 2.0;
    let mid_w = (plus_rect.x - mid_x - 2.0).max(20.0);
    paint_text_box_centred(
        window,
        label,
        crate::geometry::Box4::new(mid_x, minus_rect.y, mid_w, minus_rect.h),
        10.5,
        550.0,
        text(if enabled { 0.90 } else { 0.48 } * opacity),
    );
}

/// Paints a tactile liquid glass choice pill (`Control::Choice`) with specular rim and animated chevron.
pub fn paint_choice_pill(
    window: &mut Window,
    r: crate::geometry::Box4,
    label: &str,
    f: crate::interaction::Feedback,
    opacity: f32,
) {
    paint_choice_pill_state(window, r, label, false, ACCENT_HEX, f, opacity);
}

/// Arrow direction for `paint_choice_pill_with_arrow`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChoiceArrow {
    Down,
    Up,
    Right,
    Left,
}

/// Paints a tactile liquid glass choice pill (`Control::Choice`) with open/closed dropdown state.
pub fn paint_choice_pill_state(
    window: &mut Window,
    r: crate::geometry::Box4,
    label: &str,
    open: bool,
    accent_hex: u32,
    f: crate::interaction::Feedback,
    opacity: f32,
) {
    let arrow = if open { ChoiceArrow::Up } else { ChoiceArrow::Down };
    paint_choice_pill_with_arrow(window, r, label, open, arrow, accent_hex, f, opacity);
}

/// Paints a tactile liquid glass choice pill with an explicit arrow direction.
#[allow(clippy::too_many_arguments)]
pub fn paint_choice_pill_with_arrow(
    window: &mut Window,
    r: crate::geometry::Box4,
    label: &str,
    open: bool,
    arrow: ChoiceArrow,
    accent_hex: u32,
    f: crate::interaction::Feedback,
    opacity: f32,
) {
    let press = f.press.max(0.0);
    let w = (r.w * (1.0 + f.squeeze[0] - 0.015 * press)).max(12.0);
    let h = (r.h * (1.0 + f.squeeze[1] - 0.02 * press)).max(12.0);
    let x = r.x + (r.w - w) * 0.5 + f.pull[0];
    let y = r.y + (r.h - h) * 0.5 + f.pull[1];
    let pill_box = crate::geometry::Box4::new(x, y, w, h);
    paint_pseudo3d_shadow(window, pill_box, 9.5, f.pull, opacity);
    let (top_col, bot_col, border_col) = if is_clear_glass() {
        let lift = (f.hover * 0.08 + if open { 0.08 } else { 0.0 } - press * 0.03).clamp(-0.04, 0.14);
        let top = Hsla::from(rgb(0xFF_FF_FF)).opacity((0.11 + lift).clamp(0.0, 0.30) * opacity);
        let bot = Hsla::from(rgb(0xFF_FF_FF)).opacity((0.05 + lift * 0.6).clamp(0.0, 0.22) * opacity);
        let rim = if open {
            accent_rgb(segmented_accent_hex(accent_hex), 0.72 * opacity)
        } else {
            Hsla::from(rgb(0xFF_FF_FF)).opacity((0.22 + 0.14 * f.hover) * opacity)
        };
        (top, bot, rim)
    } else if is_light_theme() {
        // Light glass pill: lift & brighten cleanly on hover (never darken into mud).
        if f.hover > 0.02 || open {
            elevation(window, pill_box, 9.5, (0.16 * f.hover + if open { 0.14 } else { 0.0 }) * opacity);
        }
        let lift = (f.hover * 0.18 + if open { 0.16 } else { 0.0 } - press * 0.08).clamp(-0.1, 0.24);
        let top = Hsla::from(rgb(0xFF_FF_FF)).opacity((0.76 + lift).clamp(0.0, 0.96) * opacity);
        let bot = Hsla::from(rgb(0xF0_F4_FA)).opacity((0.66 + lift * 0.85).clamp(0.0, 0.92) * opacity);
        let rim = if open {
            accent_rgb(accent_hex, 0.62 * opacity)
        } else {
            Hsla::from(rgb(0x14_18_1F)).opacity((0.11 + 0.03 * f.hover + 0.05 * press) * opacity)
        };
        (top, bot, rim)
    } else {
        let top_a = (0.09 + 0.08 * f.hover + 0.05 * press + 0.09 * f.flash + if open { 0.05 } else { 0.0 }) * opacity;
        let bot_a = (0.05 + 0.04 * f.hover + 0.03 * press) * opacity;
        let rim = if open {
            accent_rgb(accent_hex, 0.55 * opacity)
        } else {
            let rim_a = (0.14 + 0.22 * f.hover + 0.16 * press + 0.14 * f.flash) * opacity;
            text(rim_a.min(1.0))
        };
        (text(top_a.min(1.0)), text(bot_a.min(1.0)), rim)
    };
    paint_perspective_round_box(
        window,
        pill_box,
        9.5,
        f.pull,
        linear_gradient(
            180.0,
            linear_color_stop(top_col, 0.0),
            linear_color_stop(bot_col, 1.0),
        ),
        0.85,
        border_col,
    );
    paint_pseudo3d_tilt_sheen(window, pill_box, 9.5, f.pull, opacity);
    let cy = y + h * 0.5;
    paint_text_fitted_vcentred(
        window,
        label,
        x + 11.0,
        cy,
        (w - 34.0).max(20.0),
        13.0,
        550.0,
        text((0.92 + 0.06 * f.hover).min(1.0) * opacity),
    );
    let arrow_col = text((0.56 + 0.32 * f.hover) * opacity);
    match arrow {
        ChoiceArrow::Down => chevron_vertical(window, x + w - 18.0, cy - 2.5 + 0.8 * press, false, arrow_col),
        ChoiceArrow::Up => chevron_vertical(window, x + w - 18.0, cy - 2.5 + 0.8 * press, true, arrow_col),
        ChoiceArrow::Right => chevron_horizontal(window, x + w - 16.0, cy - 4.0 + 0.6 * press, true, arrow_col),
        ChoiceArrow::Left => chevron_horizontal(window, x + w - 16.0, cy - 4.0 + 0.6 * press, false, arrow_col),
    }
}

/// Paints a single liquid glass option row inside a dropdown list or version picker.
#[allow(clippy::too_many_arguments)]
pub fn paint_list_item(
    window: &mut Window,
    r: crate::geometry::Box4,
    label: &str,
    selected: bool,
    swatch_hex: Option<u32>,
    accent_hex: u32,
    f: crate::interaction::Feedback,
    opacity: f32,
) {
    let _=accent_hex;
    let x=r.x+38.;
    if selected {checkmark(window,r.x+12.,r.y+(r.h-8.)/2.,text(0.94*opacity));}
    if let Some(hex)=swatch_hex {
        fill_round(window,x,r.y+(r.h-10.)/2.,10.,10.,5.,accent_rgb(hex,opacity));
    }
    let tx=x+if swatch_hex.is_some(){18.}else{0.};
    let (title,subtitle)=label.split_once('\n').unwrap_or((label,""));
    let title_y=r.y+if subtitle.is_empty(){(r.h-18.)/2.}else{8.};
    paint_text_fitted(window,title,tx,title_y,(r.right()-tx-14.).max(1.),15.,500.,text((0.9+0.08*f.hover)*opacity));
    if !subtitle.is_empty(){paint_text_fitted(window,subtitle,tx,r.y+33.,(r.right()-tx-14.).max(1.),12.,400.,text(0.43*opacity));}

}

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
    } else if clear && style.selected {
        accent_rgb(accent_hex, 0.96 * opacity)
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

/// Paints a tactile liquid-glass button that adapts across Light, Dark, and LiquidGlass themes.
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
    let (bg, rim) = match mode {
        crate::theme::ThemeMode::Light => (
            Hsla::from(rgb(0xFA_FC_FF)).opacity(0.88 * a),
            Hsla::from(rgb(0x00_00_00)).opacity(0.12 * a),
        ),
        crate::theme::ThemeMode::Dark => (
            Hsla::from(rgb(0x16_18_1D)).opacity(0.84 * a),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.16 * a),
        ),
        crate::theme::ThemeMode::Clear => (
            Hsla::from(rgb(0x12_14_1A)).opacity(0.29 * a),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.18 * a),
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

    // Subtle top specular inner sheen hairline across the capsule crown.
    let sheen_w = (pill_r.w - radius * 1.4).max(16.0);
    fill_round(
        window,
        pill_r.x + (pill_r.w - sheen_w) * 0.5,
        pill_r.y + 1.0,
        sheen_w,
        1.0,
        0.5,
        top_sheen,
    );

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

/// Paints a compact Liquid Glass tooltip or time-preview capsule anchored above `anchor`
/// (automatically flipping below if clipped by `bounds.y`, and clamped horizontally inside `bounds`).
pub fn paint_tooltip_pill(
    window: &mut Window,
    anchor: crate::geometry::Box4,
    container: crate::geometry::Box4,
    label: &str,
    opacity: f32,
) {
    let a = opacity.clamp(0.0, 1.0);
    if a <= 0.01 || label.is_empty() {
        return;
    }
    let font_size = 11.0_f32;
    let (tw, _) = measure(window, label, font_size, 560.0);
    let pad_x = 9.0_f32;
    let pill_w = (tw + pad_x * 2.0).min((container.w - 12.0).max(36.0));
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
    let tip_r = crate::geometry::Box4::new(x.round(), (base_y + drift).round(), pill_w.round(), pill_h);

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
    paint_text_fitted_vcentred(
        window,
        label,
        tip_r.x + pad_x,
        tip_r.centre().1,
        (tip_r.w - pad_x * 2.0).max(16.0),
        font_size,
        560.0,
        fg,
    );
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
    use super::format_time_mmss;

    #[test]
    fn format_time_mmss_handles_zero_minutes_and_hours() {
        assert_eq!(format_time_mmss(-100.0), "00:00");
        assert_eq!(format_time_mmss(0.0), "00:00");
        assert_eq!(format_time_mmss(102_500.0), "01:42");
        assert_eq!(format_time_mmss(3_661_000.0), "1:01:01");
    }
}
