use gpui::*;
use super::*;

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
    if is_light_theme() {
        let s_str = (1.0 + 0.25 * press + 0.12 * response.hover) * opacity;
        window.paint_drop_shadows(
            bounds(point(px(kr.x), px(kr.y)), size(px(kr.w), px(kr.h))),
            Corners::all(px(radius)),
            &[
                BoxShadow::new(px(0.0), px(4.0), Hsla::from(rgb(0x0F_17_2A)).opacity(0.12 * s_str))
                    .blur_radius(px(10.0)),
                BoxShadow::new(px(0.0), px(1.5), Hsla::from(rgb(0x0F_17_2A)).opacity(0.18 * s_str))
                    .blur_radius(px(4.0)),
            ],
        );
        let body_a = (0.99 - press.clamp(0.0, 1.0) * 0.12) * opacity;
        let top = Hsla::from(rgb(0xFF_FF_FF)).opacity(body_a);
        let bot = Hsla::from(rgb(0xF3_F5_F9)).opacity(body_a);
        let rim = Hsla::from(rgb(0x14_18_1F)).opacity((0.22 + 0.08 * response.hover + 0.08 * press) * opacity);
        window.paint_quad(quad(
            bounds(point(px(kr.x), px(kr.y)), size(px(kr.w), px(kr.h))),
            Corners::all(px(radius)),
            linear_gradient(
                180.0,
                linear_color_stop(top, 0.0),
                linear_color_stop(bot, 1.0),
            ),
            Edges::all(px(1.0)),
            rim,
            BorderStyle::Solid,
        ));
    } else {
        elevation(window, kr, radius, (0.55 + 0.22 * press + 0.08 * response.hover) * opacity);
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
    // Neutral Apple dark switch OFF track (#787880 @ ~34%) smoothly blending into accent.
    let off_r = 0.47;
    let off_g = 0.47;
    let off_b = 0.50;
    let off_a = (0.34 + 0.08 * f.hover).clamp(0.0, 0.52);
    let on_a = (0.88 + 0.08 * f.hover).clamp(0.0, 1.0);
    let track_col = Hsla::from(Rgba {
        r: off_r + (r_on - off_r) * fraction,
        g: off_g + (g_on - off_g) * fraction,
        b: off_b + (b_on - off_b) * fraction,
        a: (off_a + (on_a - off_a) * fraction) * opacity,
    });
    let rim_col = Hsla::from(rgb(0xFF_FF_FF))
        .opacity((0.12 + 0.12 * fraction + 0.08 * f.hover + 0.06 * press) * opacity);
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
    elevation(window, kr, kh * 0.5, (0.48 + 0.20 * press) * opacity);
    let body_a = (0.98 - press.clamp(0.0, 1.0) * 0.08) * opacity;
    let top = Hsla::from(rgb(0xFF_FF_FF)).opacity(body_a);
    let bot = Hsla::from(rgb(0xF0_F0_F4)).opacity(body_a);
    let knob_rim = Hsla::from(rgb(0xFF_FF_FF)).opacity((0.55 + 0.18 * f.hover) * opacity);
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
) -> Option<gpui::Path> {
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
    fill: impl Into<gpui::Background>,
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
    let top_stop = Hsla::from(rgb(0xFF_FF_FF)).opacity((0.13 + 0.08 * press) * vis);
    let bot_stop = Hsla::from(rgb(0xE8_E8_ED)).opacity((0.06 + 0.04 * press) * vis);
    let rim_alpha = ((0.16 + 0.14 * press) * vis).clamp(0.0, 0.48);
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
        Hsla::from(rgb(0xFF_FF_FF)).opacity((0.20 + 0.06 * f.hover) * alpha)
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
    use super::super::*;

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
        use super::super::{is_light_theme, set_light_theme, with_light_theme};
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
        let mut lens = SegmentedLens::default();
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
        let (r0, g0) = segmented_crossfade(0.0);
        assert!((r0 - 1.0).abs() < 0.001 && g0 == 0.0);
        let (r_mid, g_mid) = segmented_crossfade(0.35);
        assert!(r_mid > 0.1 && r_mid < 0.9, "rest pill blooms during release: {r_mid}");
        assert!(g_mid > 0.6, "glass remains visible during overlap: {g_mid}");
        let (r1, g1) = segmented_crossfade(1.0);
        assert_eq!(r1, 0.0);
        assert!((g1 - 1.0).abs() < 0.001);

        let mut lens = SegmentedLens::default();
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
        use super::super::{is_clear_glass, is_light_theme, lens_slot_magnification, theme_mode, with_theme_mode};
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
