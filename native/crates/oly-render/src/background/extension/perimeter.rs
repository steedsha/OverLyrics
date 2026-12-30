use super::*;
use super::color::{linear_to_srgb_rgb, lerp_rgb, rgb_dist, rgb_luma, smoothstep};


/// Detects straight outer frame borders (e.g. Polaroid white borders or black
/// pillarboxes) without misclassifying continuous studio backdrops.
pub(super) fn detect_straight_border_inset(srgb: &[[f32; 3]], w: usize, h: usize, from_right: bool) -> f32 {
    let max_k = ((w as f32 * 0.08).round() as usize).clamp(2, w / 4);
    let mut detected_k = None;
    for k in 1..=max_k {
        let col_out = if from_right { w - k } else { k - 1 };
        let col_in = if from_right {
            w.saturating_sub(k + 1)
        } else {
            k.min(w - 1)
        };
        let y_start = k.min(h / 4);
        let y_end = h.saturating_sub(k).max(y_start + 1);
        let span = y_end - y_start;
        let mut step_hits = 0usize;
        let mut out_sum = [0.0f32; 3];
        for y in y_start..y_end {
            let co = srgb[y * w + col_out];
            let ci = srgb[y * w + col_in];
            out_sum[0] += co[0];
            out_sum[1] += co[1];
            out_sum[2] += co[2];
            if rgb_dist(co, ci) > 0.14 {
                step_hits += 1;
            }
        }
        let inv = 1.0 / span as f32;
        let mean_out = [out_sum[0] * inv, out_sum[1] * inv, out_sum[2] * inv];
        let mut out_var = 0.0f32;
        for y in y_start..y_end {
            let d = rgb_dist(srgb[y * w + col_out], mean_out);
            out_var += d * d;
        }
        let out_std = (out_var * inv).sqrt();
        if (step_hits as f32 * inv) >= 0.65 && out_std < 0.08 {
            detected_k = Some(k);
        }
    }
    match detected_k {
        Some(k) => ((k as f32 + 1.5) / w as f32).clamp(0.015, 0.085),
        None => 0.015,
    }
}

/// Estimates the dominant perimeter backdrop mode (`dom_srgb`) and its consensus
/// coverage fraction (`uniform_conf ∈ [0, 1]`) across top, left, bottom, and
/// right outer bands (skipping high-gradient foreground pixels and stickers).
pub(super) fn analyze_perimeter_backdrop(
    srgb: &[[f32; 3]],
    grad: &[f32],
    sticker: &[f32],
    w: usize,
    h: usize,
    left_col: usize,
    col_edge: usize,
) -> ([f32; 3], f32) {
    let mut pts: Vec<[f32; 3]> = Vec::with_capacity(256);
    let step_x = ((col_edge.saturating_sub(left_col)) / 32).max(1);
    let step_y = (h / 32).max(1);
    let y_top = (h / 16).max(2).min(h - 1);
    let y_bot = h.saturating_sub((h / 16).max(2));
    let x_l = (left_col + 2).min(w - 1);
    let x_r = col_edge.saturating_sub(1).max(x_l);

    let mut push_if_calm = |x: usize, y: usize| {
        let idx = y * w + x;
        if grad[idx] < 0.14 && sticker[idx] < 0.15 {
            pts.push(srgb[idx]);
        }
    };

    // Top & bottom perimeter strips
    let mut x = x_l;
    while x <= x_r {
        push_if_calm(x, y_top);
        push_if_calm(x, y_top / 2);
        push_if_calm(x, y_bot);
        x += step_x;
    }
    // Left & right perimeter strips (weighted strongly because horizontal continuity matters most)
    let mut y = y_top;
    while y <= y_bot {
        push_if_calm(x_l, y);
        push_if_calm((x_l + 3).min(w - 1), y);
        push_if_calm(x_r, y);
        y += step_y;
    }

    if pts.len() < 8 {
        return ([0.15, 0.15, 0.15], 0.0);
    }

    // Kernel-density medoid: exact mode with zero histogram bin quantization.
    let inv_2s2 = 0.5 / (0.10f32 * 0.10f32);
    let mut best_idx = 0usize;
    let mut best_score = -1.0f32;
    let stride = (pts.len() / 160).max(1);
    for (i, &pi) in pts.iter().enumerate().step_by(stride) {
        let mut score = 0.0f32;
        for &pj in pts.iter().step_by(stride) {
            let d = rgb_dist(pi, pj);
            score += (-(d * d) * inv_2s2).exp();
        }
        if score > best_score {
            best_score = score;
            best_idx = i;
        }
    }
    let mode_seed = pts[best_idx];

    // Refine mode as mean of inliers within sRGB distance < 0.14.
    let mut sum = [0.0f32; 3];
    let mut inliers = 0usize;
    for &p in &pts {
        if rgb_dist(p, mode_seed) < 0.14 {
            sum[0] += p[0];
            sum[1] += p[1];
            sum[2] += p[2];
            inliers += 1;
        }
    }
    let dom = if inliers > 0 {
        let inv = 1.0 / inliers as f32;
        [sum[0] * inv, sum[1] * inv, sum[2] * inv]
    } else {
        mode_seed
    };
    let uniform_conf = (inliers as f32 / pts.len() as f32).clamp(0.0, 1.0);
    (dom, uniform_conf)
}



/// Measures how far inward from `col_edge` clean uniform white paper extends before
/// hitting centered artwork or typography (fraction of cover width in `[0.0, 0.40]`).
pub(super) fn measure_white_margin_depth(
    srgb: &[[f32; 3]],
    grad: &[f32],
    w: usize,
    h: usize,
    col_edge: usize,
    dom_srgb: [f32; 3],
) -> f32 {
    let y0 = (h / 10).max(2);
    let y1 = h.saturating_sub(y0).max(y0 + 1);
    let max_scan = ((w as f32 * 0.40).round() as usize).min(col_edge);
    let mut clean_cols = 0usize;
    for k in 0..max_scan {
        let x = col_edge - k;
        let mut clean = 0usize;
        let mut total = 0usize;
        for y in y0..y1 {
            let idx = y * w + x;
            if rgb_dist(srgb[idx], dom_srgb) < 0.09 && grad[idx] < 0.06 {
                clean += 1;
            }
            total += 1;
        }
        if (clean as f32 / total.max(1) as f32) >= 0.93 {
            clean_cols += 1;
        } else {
            break;
        }
    }
    (clean_cols as f32 / w.max(1) as f32).clamp(0.0, 0.40)
}

/// Estimates lower-half lyrics background luminance & ambient RGB for Portrait
/// Vertical Optical Extension, mirroring `ps_ext_field_gpu_v`'s 8-tap bottom
/// medoid, corner agreement, and gated dark-void consensus.
pub(super) fn estimate_vertical_bottom_stage(
    srgb: &[[f32; 3]],
    w: usize,
    h: usize,
    inset_x: f32,
) -> (f32, [f32; 3]) {
    if w < 4 || h < 4 || srgb.len() < w * h {
        return (0.25, [0.25; 3]);
    }
    let inset = inset_x.clamp(0.015, 0.085);
    let y_b = ((1.0 - inset) * (h - 1) as f32).round() as usize;
    let y0 = y_b.saturating_sub(3);
    let sample_patch = |cx_f: f32, cy_f: f32| -> [f32; 3] {
        let cx = ((cx_f * (w - 1) as f32).round() as usize).min(w - 1);
        let cy = ((cy_f * (h - 1) as f32).round() as usize).min(h - 1);
        let x0 = cx.saturating_sub(1);
        let x1 = (cx + 1).min(w - 1);
        let py0 = cy.saturating_sub(1);
        let py1 = (cy + 1).min(h - 1);
        let mut s = [0.0f32; 3];
        let mut n = 0.0f32;
        for y in py0..=py1 {
            let row = y * w;
            for x in x0..=x1 {
                let c = srgb[row + x];
                s[0] += c[0];
                s[1] += c[1];
                s[2] += c[2];
                n += 1.0;
            }
        }
        let inv = 1.0 / n.max(1.0);
        [s[0] * inv, s[1] * inv, s[2] * inv]
    };
    let mut bot = [[0.0f32; 3]; 8];
    let mut bot_mean = [0.0f32; 3];
    let mut min_l = 1.0f32;
    let mut max_l = 0.0f32;
    for (b, slot) in bot.iter_mut().enumerate() {
        let ub = 0.05 + 0.90 * (b as f32 / 7.0);
        let x_c = ((ub * (w - 1) as f32).round() as usize).min(w - 1);
        let x0 = x_c.saturating_sub(1);
        let x1 = (x_c + 1).min(w - 1);
        let mut s = [0.0f32; 3];
        let mut n = 0.0f32;
        for y in y0..=y_b {
            let row = y * w;
            for x in x0..=x1 {
                let c = srgb[row + x];
                s[0] += c[0];
                s[1] += c[1];
                s[2] += c[2];
                n += 1.0;
            }
        }
        let inv = 1.0 / n.max(1.0);
        let col = [s[0] * inv, s[1] * inv, s[2] * inv];
        *slot = col;
        for ch in 0..3 {
            bot_mean[ch] += col[ch] * 0.125;
        }
        let l = rgb_luma(col);
        min_l = min_l.min(l);
        max_l = max_l.max(l);
    }
    let bot_h_var: f32 = bot.iter().map(|&c| rgb_dist(c, bot_mean)).sum::<f32>() * 0.125;
    let bot_h_span = max_l - min_l;

    let mut dom_sum = [0.0f32; 3];
    let mut dom_w = 0.0f32;
    for &ci in &bot {
        let sim: f32 = bot.iter().map(|&cj| (-10.0 * rgb_dist(ci, cj)).exp()).sum();
        let w_i = sim * sim;
        for ch in 0..3 {
            dom_sum[ch] += ci[ch] * w_i;
        }
        dom_w += w_i;
    }
    let inv_dw = 1.0 / dom_w.max(1e-4);
    let dom_bot = [dom_sum[0] * inv_dw, dom_sum[1] * inv_dw, dom_sum[2] * inv_dw];

    let mut dark_sum = [0.0f32; 3];
    let mut dark_w = 0.0f32;
    let mut dark_frac = 0.0f32;
    let perim_pts = [
        sample_patch(inset, 0.18),
        sample_patch(1.0 - inset, 0.18),
        sample_patch(inset, 0.48),
        sample_patch(1.0 - inset, 0.48),
        sample_patch(inset, 0.80),
        sample_patch(1.0 - inset, 0.80),
        sample_patch(0.18, inset),
        sample_patch(0.50, inset),
        sample_patch(0.82, inset),
        bot[0],
        bot[7],
    ];
    for c in perim_pts {
        let l = rgb_luma(c);
        let dw = (-14.0 * l).exp();
        for ch in 0..3 {
            dark_sum[ch] += c[ch] * dw;
        }
        dark_w += dw;
        dark_frac += 1.0 - smoothstep(0.045, 0.16, l);
    }
    dark_frac /= perim_pts.len() as f32;
    let inv_dark = 1.0 / dark_w.max(1e-4);
    let dark_col = [
        dark_sum[0] * inv_dark,
        dark_sum[1] * inv_dark,
        dark_sum[2] * inv_dark,
    ];
    let dark_l = rgb_luma(dark_col);

    let bot_disrupted = smoothstep(0.12, 0.26, bot_h_var) * smoothstep(0.24, 0.46, bot_h_span);
    let dark_bot_anchor = 1.0 - smoothstep(0.055, 0.16, min_l);
    let dark_void_conf = smoothstep(0.22, 0.42, dark_frac)
        * (1.0 - smoothstep(0.045, 0.15, dark_l))
        * (bot_disrupted * dark_bot_anchor)
            .max(smoothstep(0.55, 0.78, dark_frac) * dark_bot_anchor);

    let corners_match = 1.0 - smoothstep(0.05, 0.17, rgb_dist(bot[0], bot[7]));
    let corner_avg = [
        0.5 * (bot[0][0] + bot[7][0]),
        0.5 * (bot[0][1] + bot[7][1]),
        0.5 * (bot[0][2] + bot[7][2]),
    ];
    let corner_vs_dom = smoothstep(0.10, 0.24, rgb_dist(dom_bot, corner_avg));
    let corner_bg_w = corners_match * bot_disrupted.max(corner_vs_dom);

    let mut amb = lerp_rgb(dom_bot, corner_avg, corner_bg_w);
    amb = lerp_rgb(amb, dark_col, dark_void_conf);
    (rgb_luma(amb).clamp(0.0, 1.0), amb)
}

pub(super) fn measure_field_luma_rgb_srgb(
    field_rgb: &[[f32; 3]],
    u0: usize,
    u1: usize,
    r0: usize,
    r1: usize,
) -> (f32, [f32; 3]) {
    let u0 = u0.min(EXT_FIELD_W - 1);
    let u1 = u1.max(u0 + 1).min(EXT_FIELD_W);
    let r0 = r0.min(EXT_FIELD_H - 1);
    let r1 = r1.max(r0 + 1).min(EXT_FIELD_H);
    let mut sum_l = 0.0f32;
    let mut sum_c = [0.0f32; 3];
    let mut cnt = 0.0f32;
    for r in r0..r1 {
        let row = r * EXT_FIELD_W;
        for u in u0..u1 {
            let s = linear_to_srgb_rgb(field_rgb[row + u]);
            sum_l += rgb_luma(s);
            sum_c[0] += s[0];
            sum_c[1] += s[1];
            sum_c[2] += s[2];
            cnt += 1.0;
        }
    }
    let inv = 1.0 / cnt.max(1.0);
    (
        (sum_l * inv).clamp(0.0, 1.0),
        [
            (sum_c[0] * inv).clamp(0.0, 1.0),
            (sum_c[1] * inv).clamp(0.0, 1.0),
            (sum_c[2] * inv).clamp(0.0, 1.0),
        ],
    )
}

pub(super) fn measure_field_richness(field_rgb: &[[f32; 3]]) -> ([f32; 3], f32, f32) {
    let mut mean = [0.0f32; 3];
    let mut chroma_sum = 0.0f32;
    let mut cnt = 0.0f32;
    for r in (0..EXT_FIELD_H).step_by(2) {
        let row = r * EXT_FIELD_W;
        for u in (8..EXT_FIELD_W).step_by(2) {
            let s = linear_to_srgb_rgb(field_rgb[row + u]);
            mean[0] += s[0];
            mean[1] += s[1];
            mean[2] += s[2];
            chroma_sum += s[0].max(s[1]).max(s[2]) - s[0].min(s[1]).min(s[2]);
            cnt += 1.0;
        }
    }
    let inv = 1.0 / cnt.max(1.0);
    mean = [mean[0] * inv, mean[1] * inv, mean[2] * inv];
    let mean_chroma = chroma_sum * inv;
    let mut spread_sq = 0.0f32;
    for r in (0..EXT_FIELD_H).step_by(2) {
        let row = r * EXT_FIELD_W;
        for u in (8..EXT_FIELD_W).step_by(2) {
            let s = linear_to_srgb_rgb(field_rgb[row + u]);
            let d = rgb_dist(s, mean);
            spread_sq += d * d;
        }
    }
    (mean, (spread_sq * inv).sqrt(), mean_chroma)
}
