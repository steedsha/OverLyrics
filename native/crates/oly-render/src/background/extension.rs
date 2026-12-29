//! Content-aware right/left cover edge analyzer and stratified 2D extension field
//! builder for landscape Extended Fusion (`shaders/fusion.hlsl`).
//!
//! Combines perimeter backdrop consensus, non-monotonic vertical stripe detection,
//! sticker/badge rejection, one-way clean->outlier vertical diffusion, and
//! native-pitch film-grain estimation. Pure Rust, zero Win32/D3D11 dependencies.

use super::artwork::RgbaImage;

pub const EXT_FIELD_W: usize = 64;
pub const EXT_FIELD_H: usize = 64;
pub const WORKING_GRID_DIM: usize = 128;

#[derive(Clone, Debug)]
pub struct ExtensionWorkingGrid {
    pub width: usize,
    pub height: usize,
    pub linear_rgb: Vec<[f32; 3]>,
    pub grain_strength: f32,
    pub bottom_left_luma_srgb: f32,
    pub bottom_left_contrast: f32,
    pub bottom_center_luma_srgb: f32,
    pub bottom_center_contrast: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExtensionMetrics {
    pub edge_inset_x: f32,
    pub right_luma_srgb: f32,
    pub right_ink_rgb: [f32; 3],
    pub top_right_luma_srgb: f32,
    pub bottom_left_luma_srgb: f32,
    pub bottom_left_contrast: f32,
    pub bottom_center_luma_srgb: f32,
    pub bottom_center_contrast: f32,
    pub grain_strength: f32,
    pub drift_allowance: f32,
}

impl Default for ExtensionMetrics {
    fn default() -> Self {
        Self {
            edge_inset_x: 0.015,
            right_luma_srgb: 0.25,
            right_ink_rgb: [0.08, 0.085, 0.10],
            top_right_luma_srgb: 0.25,
            bottom_left_luma_srgb: 0.25,
            bottom_left_contrast: 0.0,
            bottom_center_luma_srgb: 0.25,
            bottom_center_contrast: 0.0,
            grain_strength: 0.0,
            drift_allowance: 0.0,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ExtensionAnalysis {
    pub cut_x: f32,
    pub field: Vec<[f32; 4]>,
    pub left_edge_rgb: [[f32; 4]; EXT_FIELD_H],
    pub seam_lut: [[f32; 4]; EXT_FIELD_H],
    pub metrics: ExtensionMetrics,
}

impl Default for ExtensionAnalysis {
    fn default() -> Self {
        Self {
            cut_x: 1.0,
            field: vec![[0.0; 4]; EXT_FIELD_W * EXT_FIELD_H],
            left_edge_rgb: [[0.0; 4]; EXT_FIELD_H],
            seam_lut: [[0.0, 0.026, 0.0, 0.0]; EXT_FIELD_H],
            metrics: ExtensionMetrics::default(),
        }
    }
}

#[inline]
fn srgb_to_linear(v: f32) -> f32 {
    v.clamp(0.0, 1.0).powf(2.2)
}

#[inline]
fn linear_to_srgb(v: f32) -> f32 {
    v.clamp(0.0, 1.0).powf(1.0 / 2.2)
}

#[inline]
fn rgb_luma(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

#[inline]
fn linear_to_srgb_rgb(c: [f32; 3]) -> [f32; 3] {
    [
        linear_to_srgb(c[0]),
        linear_to_srgb(c[1]),
        linear_to_srgb(c[2]),
    ]
}

#[inline]
fn srgb_to_linear_rgb(c: [f32; 3]) -> [f32; 3] {
    [
        srgb_to_linear(c[0]),
        srgb_to_linear(c[1]),
        srgb_to_linear(c[2]),
    ]
}

#[inline]
fn srgb_luma_of_linear(c: [f32; 3]) -> f32 {
    rgb_luma(linear_to_srgb_rgb(c))
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0).max(1e-5)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
fn rgb_dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    let dr = a[0] - b[0];
    let dg = a[1] - b[1];
    let db = a[2] - b[2];
    (dr * dr + dg * dg + db * db).sqrt()
}

#[inline]
fn lerp_rgb(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

impl ExtensionWorkingGrid {
    pub fn from_rgba(img: &RgbaImage) -> Self {
        Self::from_rgba_dim(img, WORKING_GRID_DIM)
    }

    fn from_rgba_dim(img: &RgbaImage, dim: usize) -> Self {
        let w = img.width as usize;
        let h = img.height as usize;
        if w == 0 || h == 0 || img.pixels.len() < w * h * 4 {
            return Self {
                width: dim,
                height: dim,
                linear_rgb: vec![[0.0; 3]; dim * dim],
                grain_strength: 0.0,
                bottom_left_luma_srgb: 0.25,
                bottom_left_contrast: 0.0,
                bottom_center_luma_srgb: 0.25,
                bottom_center_contrast: 0.0,
            };
        }

        let mut linear_rgb = vec![[0.0f32; 3]; dim * dim];
        for gy in 0..dim {
            let y0 = (gy * h) / dim;
            let y1 = (((gy + 1) * h) / dim).max(y0 + 1).min(h);
            for gx in 0..dim {
                let x0 = (gx * w) / dim;
                let x1 = (((gx + 1) * w) / dim).max(x0 + 1).min(w);
                let mut sr = 0.0f32;
                let mut sg = 0.0f32;
                let mut sb = 0.0f32;
                let mut count = 0.0f32;
                let sy_step = ((y1 - y0) / 4).max(1);
                let sx_step = ((x1 - x0) / 4).max(1);
                let mut y = y0;
                while y < y1 {
                    let row = y * w;
                    let mut x = x0;
                    while x < x1 {
                        let off = (row + x) * 4;
                        let r = img.pixels[off] as f32 / 255.0;
                        let g = img.pixels[off + 1] as f32 / 255.0;
                        let b = img.pixels[off + 2] as f32 / 255.0;
                        sr += srgb_to_linear(r);
                        sg += srgb_to_linear(g);
                        sb += srgb_to_linear(b);
                        count += 1.0;
                        x += sx_step;
                    }
                    y += sy_step;
                }
                let inv = if count > 0.0 { 1.0 / count } else { 0.0 };
                linear_rgb[gy * dim + gx] = [sr * inv, sg * inv, sb * inv];
            }
        }

        let grain_strength = measure_film_grain(img);
        let (bottom_left_luma_srgb, bottom_left_contrast) =
            measure_region_luma_contrast(&linear_rgb, dim, dim, 0.05, 0.42, 0.82, 0.96);
        let (bottom_center_luma_srgb, bottom_center_contrast) =
            measure_region_luma_contrast(&linear_rgb, dim, dim, 0.25, 0.75, 0.82, 0.96);

        Self {
            width: dim,
            height: dim,
            linear_rgb,
            grain_strength,
            bottom_left_luma_srgb,
            bottom_left_contrast,
            bottom_center_luma_srgb,
            bottom_center_contrast,
        }
    }
}

/// Measures analog photographic film grain across 9 distributed native-pitch
/// patches using a 5×5 box smooth so 1–3 px photographic grain (including slightly
/// upscaled or JPEG-compressed covers) registers cleanly while pure digital solid
/// backdrops stay at `0.0`.
fn measure_film_grain(img: &RgbaImage) -> f32 {
    let w = img.width as usize;
    let h = img.height as usize;
    if w < 16 || h < 16 || img.pixels.len() < w * h * 4 {
        return 0.0;
    }

    let patch_w = w.min(48);
    let patch_h = h.min(48);
    let xs = [
        (w / 16).min(w.saturating_sub(patch_w)),
        (w / 2).saturating_sub(patch_w / 2),
        w.saturating_sub(patch_w + w / 16),
    ];
    let ys = [
        (h / 16).min(h.saturating_sub(patch_h)),
        (h / 2).saturating_sub(patch_h / 2),
        h.saturating_sub(patch_h + h / 16),
    ];

    let mut tile_mads = Vec::with_capacity(96);
    let mut luma_buf = vec![0.0f32; patch_w * patch_h];
    let mut smooth_buf = vec![0.0f32; patch_w * patch_h];

    for &oy in &ys {
        for &ox in &xs {
            for py in 0..patch_h {
                let row = (oy + py) * w;
                for px in 0..patch_w {
                    let off = (row + ox + px) * 4;
                    let r = img.pixels[off] as f32 / 255.0;
                    let g = img.pixels[off + 1] as f32 / 255.0;
                    let b = img.pixels[off + 2] as f32 / 255.0;
                    luma_buf[py * patch_w + px] = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                }
            }
            // 5×5 box smooth separates macro shading from 1–3 px photographic grain.
            for py in 0..patch_h {
                let y0 = py.saturating_sub(2);
                let y1 = (py + 2).min(patch_h - 1);
                for px in 0..patch_w {
                    let x0 = px.saturating_sub(2);
                    let x1 = (px + 2).min(patch_w - 1);
                    let mut sum = 0.0f32;
                    let mut cnt = 0.0f32;
                    for yy in y0..=y1 {
                        for xx in x0..=x1 {
                            sum += luma_buf[yy * patch_w + xx];
                            cnt += 1.0;
                        }
                    }
                    smooth_buf[py * patch_w + px] = sum / cnt.max(1.0);
                }
            }

            let tile = 8usize;
            let mut ty = 3;
            while ty + tile + 3 <= patch_h {
                let mut tx = 3;
                while tx + tile + 3 <= patch_w {
                    let mut macro_grad = 0.0f32;
                    let mut mean_l = 0.0f32;
                    let mut residuals = [0.0f32; 64];
                    let mut idx = 0usize;
                    for dy in 0..tile {
                        let py = ty + dy;
                        for dx in 0..tile {
                            let px = tx + dx;
                            let gx = (smooth_buf[py * patch_w + px + 1]
                                - smooth_buf[py * patch_w + px - 1])
                                .abs();
                            let gy = (smooth_buf[(py + 1) * patch_w + px]
                                - smooth_buf[(py - 1) * patch_w + px])
                                .abs();
                            macro_grad += (gx + gy) * 0.5;
                            let s = smooth_buf[py * patch_w + px];
                            mean_l += s;
                            residuals[idx] = (luma_buf[py * patch_w + px] - s).abs();
                            idx += 1;
                        }
                    }
                    macro_grad /= 64.0;
                    mean_l /= 64.0;
                    if macro_grad < 0.042 && mean_l > 0.025 && mean_l < 0.968 {
                        residuals.sort_by(|a, b| a.total_cmp(b));
                        tile_mads.push(residuals[32]);
                    }
                    tx += tile;
                }
                ty += tile;
            }
        }
    }

    if tile_mads.len() < 8 {
        return 0.0;
    }
    tile_mads.sort_by(|a, b| a.total_cmp(b));
    let median_mad = tile_mads[tile_mads.len() / 2];
    smoothstep(0.0018, 0.013, median_mad)
}

fn measure_region_luma_contrast(
    linear_rgb: &[[f32; 3]],
    w: usize,
    h: usize,
    x0_f: f32,
    x1_f: f32,
    y0_f: f32,
    y1_f: f32,
) -> (f32, f32) {
    if w == 0 || h == 0 || linear_rgb.len() < w * h {
        return (0.25, 0.0);
    }
    let x0 = ((x0_f * w as f32).floor() as usize).min(w - 1);
    let x1 = ((x1_f * w as f32).ceil() as usize).max(x0 + 1).min(w);
    let y0 = ((y0_f * h as f32).floor() as usize).min(h - 1);
    let y1 = ((y1_f * h as f32).ceil() as usize).max(y0 + 1).min(h);
    let mut samples = Vec::with_capacity((x1 - x0) * (y1 - y0));
    let mut sum = 0.0f32;
    for y in y0..y1 {
        let row = y * w;
        for x in x0..x1 {
            let l = srgb_luma_of_linear(linear_rgb[row + x]);
            samples.push(l);
            sum += l;
        }
    }
    if samples.is_empty() {
        return (0.25, 0.0);
    }
    let mean = sum / samples.len() as f32;
    let var = samples
        .iter()
        .map(|&v| {
            let d = v - mean;
            d * d
        })
        .sum::<f32>()
        / samples.len() as f32;
    let std_dev = var.sqrt();
    samples.sort_by(|a, b| a.total_cmp(b));
    let p25 = samples[samples.len() / 4];
    let p75 = samples[(samples.len() * 3) / 4];
    let contrast = (std_dev * 1.6 + (p75 - p25) * 0.65).clamp(0.0, 1.0);
    (mean.clamp(0.0, 1.0), contrast)
}

/// Quantizes interior cut columns to 0.04 steps in `[0.56, 1.0]`; values `>= 0.96`
/// snap to `1.0` so 16:9 + 1:1 covers reuse the off-thread `decode_cover` analysis.
pub fn quantize_cut_x(cut_x: f32) -> f32 {
    if !cut_x.is_finite() || cut_x >= 0.96 {
        return 1.0;
    }
    let clamped = cut_x.clamp(0.56, 0.96);
    let q = (clamped / 0.04).round() * 0.04;
    if q >= 0.96 { 1.0 } else { q.clamp(0.56, 0.96) }
}

/// Computes the exact cover UV column `puv.x` aligned with the right edge of the
/// visible landscape Extended stage (mirroring `fusion.hlsl` framing math).
pub fn compute_visible_cut_x(
    win_w: f32,
    win_h: f32,
    poster_w: f32,
    poster_h: f32,
    lyrics_x: f32,
) -> f32 {
    let win_w = if win_w.is_finite() { win_w.max(1.0) } else { 1920.0 };
    let win_h = if win_h.is_finite() { win_h.max(1.0) } else { 1080.0 };
    let poster_w = if poster_w.is_finite() { poster_w.max(1.0) } else { 1000.0 };
    let poster_h = if poster_h.is_finite() { poster_h.max(1.0) } else { 1000.0 };
    let lyrics_x = if lyrics_x.is_finite() { lyrics_x.clamp(0.42, 0.65) } else { 0.52 };

    let win_aspect = win_w / win_h;
    let poster_aspect = poster_w / poster_h;
    let side_stage_frac = (poster_aspect.min(1.18) / win_aspect.max(0.5) * 0.98).clamp(0.49, 0.565);
    let stage_aspect = (win_w * side_stage_frac) / win_h;
    let poster_cx = side_stage_frac * 0.5;
    let x_scale = if poster_aspect > stage_aspect {
        stage_aspect / poster_aspect
    } else {
        1.0
    };
    let half_suv = 0.50 / x_scale.max(0.001);
    let x_tex_max = poster_cx + half_suv * side_stage_frac;
    let x_cut_win = x_tex_max.min(lyrics_x + 0.035);
    let suv_x = (x_cut_win - poster_cx) / side_stage_frac + 0.5;
    (0.5 + (suv_x - 0.5) * x_scale).clamp(0.56, 1.0)
}

/// Detects straight outer frame borders (e.g. Polaroid white borders or black
/// pillarboxes) without misclassifying continuous studio backdrops.
fn detect_straight_border_inset(srgb: &[[f32; 3]], w: usize, h: usize, from_right: bool) -> f32 {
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
fn analyze_perimeter_backdrop(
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

/// Extracts a refined, luminous Morandi atmospheric color from the cover's non-white,
/// non-black subject interior for pure-white paper covers (W2), ensuring white lyrics
/// always have gallery-grade contrast and harmony instead of harsh black-on-white.
fn extract_subject_morandi_atmosphere(
    srgb: &[[f32; 3]],
    sticker: &[f32],
    w: usize,
    h: usize,
) -> [f32; 3] {
    let mut hue_sum = [0.0f32; 3];
    let mut w_sum = 0.0f32;
    let mut fallback_sum = [0.0f32; 3];
    let mut fallback_w = 0.0f32;
    for y in (2..h.saturating_sub(2)).step_by(2) {
        let row = y * w;
        for x in (2..w.saturating_sub(2)).step_by(2) {
            let idx = row + x;
            if sticker[idx] > 0.25 {
                continue;
            }
            let c = srgb[idx];
            let l = rgb_luma(c);
            let max_c = c[0].max(c[1]).max(c[2]);
            let min_c = c[0].min(c[1]).min(c[2]);
            let chroma = max_c - min_c;
            // Skip pure white paper & dark shadow hair/ink; favor vivid subject/frame accents.
            let not_paper = 1.0 - smoothstep(0.76, 0.90, l);
            let not_dark_shadow = smoothstep(0.14, 0.28, l);
            let subject_w = not_paper * not_dark_shadow;
            if subject_w <= 0.01 {
                continue;
            }
            fallback_sum[0] += c[0] * subject_w;
            fallback_sum[1] += c[1] * subject_w;
            fallback_sum[2] += c[2] * subject_w;
            fallback_w += subject_w;

            if chroma > 0.06 {
                // Cubic chroma weighting lets true cover accents (e.g. crimson frame)
                // dominate over dull brown hair or skin shadows.
                let cw = subject_w * chroma * chroma * chroma;
                hue_sum[0] += c[0] * cw;
                hue_sum[1] += c[1] * cw;
                hue_sum[2] += c[2] * cw;
                w_sum += cw;
            }
        }
    }

    let raw = if w_sum > 1e-4 {
        [hue_sum[0] / w_sum, hue_sum[1] / w_sum, hue_sum[2] / w_sum]
    } else if fallback_w > 1e-2 {
        [
            fallback_sum[0] / fallback_w,
            fallback_sum[1] / fallback_w,
            fallback_sum[2] / fallback_w,
        ]
    } else {
        // Pure monochrome white+black cover: calm warm-cool gallery slate.
        return [0.43, 0.44, 0.47];
    };

    let l_raw = rgb_luma(raw);
    let mut d = [raw[0] - l_raw, raw[1] - l_raw, raw[2] - l_raw];
    // De-muddy warm orange-brown hues toward refined dusty rose-mauve / warm stone.
    if d[0] > 0.02 && d[1] > d[2] {
        let yellow_excess = (d[1] - d[2]).min(d[0] - d[2]) * 0.62;
        d[1] -= yellow_excess * 0.70;
        d[2] += yellow_excess * 0.65;
    }
    let d_span = d[0].max(d[1]).max(d[2]) - d[0].min(d[1]).min(d[2]);
    if d_span < 0.035 {
        return [0.43, 0.44, 0.47];
    }
    // Curated Morandi envelope: airy luminous mid-tone (L ≈ 0.44) with refined dusty chroma.
    let target_l = 0.44f32;
    let target_chroma = (d_span * 0.60).clamp(0.11, 0.21);
    let scale = target_chroma / d_span;
    [
        (target_l + d[0] * scale).clamp(0.20, 0.68),
        (target_l + d[1] * scale).clamp(0.20, 0.68),
        (target_l + d[2] * scale).clamp(0.20, 0.68),
    ]
}

/// Measures how far inward from `col_edge` clean uniform white paper extends before
/// hitting centered artwork or typography (fraction of cover width in `[0.0, 0.40]`).
fn measure_white_margin_depth(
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

/// Deepens bright chromatic skies gently while preserving/enriching hue so white lyrics
/// stay crisp and luminous without washing out into grey.
#[inline]
fn deepen_chromatic_sky(c_lin: [f32; 3], target_luma_srgb: f32, chroma_boost: f32) -> [f32; 3] {
    let s = linear_to_srgb_rgb(c_lin);
    let ls = rgb_luma(s);
    if ls <= target_luma_srgb {
        return c_lin;
    }
    let out_s = [
        (target_luma_srgb + (s[0] - ls) * chroma_boost).clamp(0.0, 1.0),
        (target_luma_srgb + (s[1] - ls) * chroma_boost).clamp(0.0, 1.0),
        (target_luma_srgb + (s[2] - ls) * chroma_boost).clamp(0.0, 1.0),
    ];
    srgb_to_linear_rgb(out_s)
}

pub fn analyze_extension_from_grid(grid: &ExtensionWorkingGrid, cut_x: f32) -> ExtensionAnalysis {
    let w = grid.width;
    let h = grid.height;
    if w < 4 || h < 4 || grid.linear_rgb.len() < w * h {
        return ExtensionAnalysis::default();
    }
    let cut_x = if cut_x.is_finite() {
        cut_x.clamp(0.56, 1.0)
    } else {
        1.0
    };

    let srgb: Vec<[f32; 3]> = grid
        .linear_rgb
        .iter()
        .map(|&c| linear_to_srgb_rgb(c))
        .collect();
    let srgb_luma: Vec<f32> = srgb.iter().map(|&c| rgb_luma(c)).collect();

    let edge_inset_x = if cut_x >= 0.96 {
        detect_straight_border_inset(&srgb, w, h, true)
    } else {
        0.0
    };
    let left_inset_x = detect_straight_border_inset(&srgb, w, h, false);

    // Per-pixel gradient magnitude & 5×5 bimodal sticker probability in sRGB.
    let mut grad = vec![0.0f32; w * h];
    for y in 0..h {
        let ym = y.saturating_sub(1);
        let yp = (y + 1).min(h - 1);
        for x in 0..w {
            let xm = x.saturating_sub(1);
            let xp = (x + 1).min(w - 1);
            let dx = rgb_dist(srgb[y * w + xp], srgb[y * w + xm]) * 0.5;
            let dy = rgb_dist(srgb[yp * w + x], srgb[ym * w + x]) * 0.5;
            grad[y * w + x] = (dx * dx + dy * dy).sqrt();
        }
    }

    let mut sticker = vec![0.0f32; w * h];
    for y in 0..h {
        let y0 = y.saturating_sub(2);
        let y1 = (y + 2).min(h - 1);
        for x in 0..w {
            let x0 = x.saturating_sub(2);
            let x1 = (x + 2).min(w - 1);
            let mut min_l = 1.0f32;
            let mut max_l = 0.0f32;
            let mut hi_grad = 0usize;
            let mut cnt = 0usize;
            for yy in y0..=y1 {
                let row = yy * w;
                for xx in x0..=x1 {
                    let l = srgb_luma[row + xx];
                    min_l = min_l.min(l);
                    max_l = max_l.max(l);
                    if grad[row + xx] > 0.22 {
                        hi_grad += 1;
                    }
                    cnt += 1;
                }
            }
            let range = max_l - min_l;
            let density = hi_grad as f32 / cnt.max(1) as f32;
            sticker[y * w + x] =
                smoothstep(0.48, 0.72, range) * smoothstep(0.20, 0.44, density);
        }
    }

    let x_edge = (cut_x - edge_inset_x).clamp(0.05, 0.995);
    let col_edge = ((x_edge * (w - 1) as f32).round() as usize).clamp(2, w - 1);
    let band_w = ((0.12 * w as f32).round() as usize).clamp(4, col_edge);
    let col_start = col_edge.saturating_sub(band_w);
    let outer_start = col_edge.saturating_sub((band_w / 2).max(2));

    let left_col = ((left_inset_x * (w - 1) as f32).round() as usize).clamp(0, w - 3);
    let left_band_end = (left_col + band_w).min(w - 1);

    // 1. Dominant perimeter backdrop consensus (detects white studios, black voids,
    //    and deep uniform backdrops even when foreground hair/gloves/text touch the cut edge).
    let (dom_perim_srgb, uniform_backdrop_conf) =
        analyze_perimeter_backdrop(&srgb, &grad, &sticker, w, h, left_col, col_edge);
    let dom_perim_lin = srgb_to_linear_rgb(dom_perim_srgb);

    // 2. Extract symmetric left-edge profile + cleanliness (for both Centered wings
    //    and left-right background continuity checks).
    let mut left_edge_rgb = [[0.0f32; 4]; EXT_FIELD_H];
    let mut left_edge_srgb = [[0.0f32; 3]; EXT_FIELD_H];
    let mut left_clutter = [0.0f32; EXT_FIELD_H];
    for r in 0..EXT_FIELD_H {
        let y0 = (r * h) / EXT_FIELD_H;
        let y1 = (((r + 1) * h) / EXT_FIELD_H).max(y0 + 1).min(h);
        let mut w_sum = 0.0f32;
        let mut c_sum = [0.0f32; 3];
        let mut g_sum = 0.0f32;
        let mut g_cnt = 0.0f32;
        for y in y0..y1 {
            let row = y * w;
            for x in left_col..=left_band_end {
                let idx = row + x;
                let prox = 0.35
                    + 0.65
                        * (1.0
                            - (x - left_col) as f32
                                / (left_band_end - left_col).max(1) as f32);
                let wt = (-7.5 * grad[idx]).exp() * (1.0 - 0.95 * sticker[idx]) * prox;
                let lin = grid.linear_rgb[idx];
                c_sum[0] += lin[0] * wt;
                c_sum[1] += lin[1] * wt;
                c_sum[2] += lin[2] * wt;
                w_sum += wt;
                g_sum += grad[idx];
                g_cnt += 1.0;
            }
        }
        let rgb = if w_sum > 1e-4 {
            [c_sum[0] / w_sum, c_sum[1] / w_sum, c_sum[2] / w_sum]
        } else {
            grid.linear_rgb[y0 * w + left_col]
        };
        left_edge_rgb[r] = [rgb[0], rgb[1], rgb[2], 1.0];
        left_edge_srgb[r] = linear_to_srgb_rgb(rgb);
        left_clutter[r] = smoothstep(0.055, 0.24, g_sum / g_cnt.max(1.0));
    }

    // 3. Extract per-row right-edge color, local 2D clutter, texture detail, and sticker energy.
    let mut edge_rgb = [[0.0f32; 3]; EXT_FIELD_H];
    let mut local_clutter = [0.0f32; EXT_FIELD_H];
    let mut row_tex_detail = [0.0f32; EXT_FIELD_H];
    let mut row_sticker = [0.0f32; EXT_FIELD_H];
    let mut sticker_repaired = [false; EXT_FIELD_H];

    for r in 0..EXT_FIELD_H {
        let y0 = (r * h) / EXT_FIELD_H;
        let y1 = (((r + 1) * h) / EXT_FIELD_H).max(y0 + 1).min(h);
        let mut w_sum = 0.0f32;
        let mut c_sum = [0.0f32; 3];
        let mut fb_sum = [0.0f32; 3];
        let mut fb_cnt = 0.0f32;

        let mut outer_grad = 0.0f32;
        let mut outer_sticker = 0.0f32;
        let mut outer_srgb_mean = [0.0f32; 3];
        let mut outer_cnt = 0.0f32;
        let mut inner_edge_srgb = [0.0f32; 3];
        let mut far_edge_srgb = [0.0f32; 3];
        let mut y_cnt = 0.0f32;

        for y in y0..y1 {
            let row = y * w;
            for x in col_start..=col_edge {
                let idx = row + x;
                let g = grad[idx];
                let st = sticker[idx];
                let prox = 0.35 + 0.65 * ((x - col_start) as f32 / band_w.max(1) as f32);
                let weight = (-7.5 * g).exp() * (1.0 - 0.98 * st) * prox;
                let lin = grid.linear_rgb[idx];
                c_sum[0] += lin[0] * weight;
                c_sum[1] += lin[1] * weight;
                c_sum[2] += lin[2] * weight;
                w_sum += weight;

                if x >= outer_start {
                    fb_sum[0] += lin[0];
                    fb_sum[1] += lin[1];
                    fb_sum[2] += lin[2];
                    fb_cnt += 1.0;

                    outer_grad += g;
                    outer_sticker += st;
                    let sc = srgb[idx];
                    outer_srgb_mean[0] += sc[0];
                    outer_srgb_mean[1] += sc[1];
                    outer_srgb_mean[2] += sc[2];
                    outer_cnt += 1.0;
                }
            }
            let sc_in = srgb[row + outer_start];
            let sc_out = srgb[row + col_edge];
            for ch in 0..3 {
                inner_edge_srgb[ch] += sc_in[ch];
                far_edge_srgb[ch] += sc_out[ch];
            }
            y_cnt += 1.0;
        }

        if w_sum > 1e-4 {
            edge_rgb[r] = [c_sum[0] / w_sum, c_sum[1] / w_sum, c_sum[2] / w_sum];
        } else if fb_cnt > 0.0 {
            edge_rgb[r] = [fb_sum[0] / fb_cnt, fb_sum[1] / fb_cnt, fb_sum[2] / fb_cnt];
        }

        let inv_o = 1.0 / outer_cnt.max(1.0);
        let mean_s = [
            outer_srgb_mean[0] * inv_o,
            outer_srgb_mean[1] * inv_o,
            outer_srgb_mean[2] * inv_o,
        ];
        let mut spread_sq = 0.0f32;
        for y in y0..y1 {
            let row = y * w;
            for x in outer_start..=col_edge {
                let d = rgb_dist(srgb[row + x], mean_s);
                spread_sq += d * d;
            }
        }
        let spread = (spread_sq * inv_o).sqrt();
        let mean_grad = outer_grad * inv_o;
        let inv_y = 1.0 / y_cnt.max(1.0);
        let h_disc = rgb_dist(
            [
                inner_edge_srgb[0] * inv_y,
                inner_edge_srgb[1] * inv_y,
                inner_edge_srgb[2] * inv_y,
            ],
            [
                far_edge_srgb[0] * inv_y,
                far_edge_srgb[1] * inv_y,
                far_edge_srgb[2] * inv_y,
            ],
        );

        row_sticker[r] = (outer_sticker * inv_o).clamp(0.0, 1.0);
        row_tex_detail[r] = (smoothstep(0.022, 0.14, mean_grad) * 0.60
            + smoothstep(0.028, 0.15, spread) * 0.40)
            .clamp(0.0, 1.0);
        local_clutter[r] = (smoothstep(0.055, 0.25, mean_grad) * 0.55
            + smoothstep(0.05, 0.22, spread) * 0.45
            + smoothstep(0.10, 0.34, h_disc) * 0.25)
            .clamp(0.0, 1.0);
    }

    // 4. Localized corner sticker band repair (e.g., Parental Advisory label in top/bottom
    //    corner sky). Strictly restricted to top/bottom corner bands with matching calm
    //    background above & below so high-contrast mid/lower foreground objects (gloves,
    //    steering wheels, car trim) are never misclassified as corner stickers.
    let max_sticker_span = ((EXT_FIELD_H as f32) * 0.22).round() as usize;
    let mut r = 0usize;
    while r < EXT_FIELD_H {
        let is_sticker_row =
            row_sticker[r] > 0.14 || (row_sticker[r] > 0.05 && local_clutter[r] > 0.30);
        if !is_sticker_row {
            r += 1;
            continue;
        }
        let run_start = r;
        while r < EXT_FIELD_H
            && (row_sticker[r] > 0.10 || (row_sticker[r] > 0.03 && local_clutter[r] > 0.25))
        {
            r += 1;
        }
        let run_end = r;
        let run_len = run_end - run_start;
        let in_corner_band = run_start < 12 || run_end > EXT_FIELD_H.saturating_sub(12);
        if in_corner_band && run_len <= max_sticker_span {
            let above = (0..run_start)
                .rev()
                .take(4)
                .find(|&idx| local_clutter[idx] < 0.22 && row_sticker[idx] < 0.05);
            let below = (run_end..EXT_FIELD_H)
                .take(4)
                .find(|&idx| local_clutter[idx] < 0.22 && row_sticker[idx] < 0.05);
            let coherent_surround = match (above, below) {
                (Some(a), Some(b)) => {
                    rgb_dist(
                        linear_to_srgb_rgb(edge_rgb[a]),
                        linear_to_srgb_rgb(edge_rgb[b]),
                    ) < 0.22
                }
                (Some(_), None) | (None, Some(_)) => true,
                (None, None) => false,
            };
            if coherent_surround {
                for row_i in run_start..run_end {
                    let repaired = match (above, below) {
                        (Some(a), Some(b)) => {
                            let t = (row_i - a) as f32 / (b - a).max(1) as f32;
                            lerp_rgb(edge_rgb[a], edge_rgb[b], t)
                        }
                        (Some(a), None) => edge_rgb[a],
                        (None, Some(b)) => edge_rgb[b],
                        (None, None) => edge_rgb[row_i],
                    };
                    edge_rgb[row_i] = repaired;
                    local_clutter[row_i] = (local_clutter[row_i] * 0.12).min(0.10);
                    row_tex_detail[row_i] = 0.0;
                    sticker_repaired[row_i] = true;
                }
            }
        }
    }

    // 5. Separate cropped foreground subjects (`fg_subject`) from textured environmental
    //    backgrounds (`env_texture`): subjects touching the right edge (white glove,
    //    car trim) use spotlight-shadow dissolve with clean-background-only `u = 0`,
    //    while textured environments (red rocky desert, antique wall) keep faithful edge
    //    color and melt softly via wide optical lens DoF.
    let edge_srgb: [[f32; 3]; EXT_FIELD_H] = std::array::from_fn(|i| linear_to_srgb_rgb(edge_rgb[i]));
    let mut v_chaos = [0.0f32; EXT_FIELD_H];
    let mut bump = [0.0f32; EXT_FIELD_H];
    let mut perim_dev = [0.0f32; EXT_FIELD_H];
    let mut fg_outlier = [0.0f32; EXT_FIELD_H];
    let mut lr_agree_arr = [0.0f32; EXT_FIELD_H];

    let dom_perim_luma = rgb_luma(dom_perim_srgb);
    let dom_perim_chroma = dom_perim_srgb[0]
        .max(dom_perim_srgb[1])
        .max(dom_perim_srgb[2])
        - dom_perim_srgb[0]
            .min(dom_perim_srgb[1])
            .min(dom_perim_srgb[2]);
    let is_achromatic_backdrop =
        dom_perim_luma < 0.09 || (dom_perim_luma > 0.82 && dom_perim_chroma < 0.10);
    let perim_gate = if is_achromatic_backdrop {
        smoothstep(0.42, 0.68, uniform_backdrop_conf)
    } else {
        smoothstep(0.76, 0.90, uniform_backdrop_conf)
    };

    // Calm top & bottom edge anchors for triangle-inequality mid-column bump detection.
    let anchor_mean = |range: std::ops::Range<usize>, fallback: usize| -> [f32; 3] {
        let mut s = [0.0f32; 3];
        let mut n = 0.0f32;
        for k in range {
            if local_clutter[k] < 0.22 {
                s[0] += edge_srgb[k][0];
                s[1] += edge_srgb[k][1];
                s[2] += edge_srgb[k][2];
                n += 1.0;
            }
        }
        if n > 0.0 {
            [s[0] / n, s[1] / n, s[2] / n]
        } else {
            edge_srgb[fallback]
        }
    };
    let top_anchor = anchor_mean(0..10, 0);
    let bot_anchor = anchor_mean((EXT_FIELD_H - 10)..EXT_FIELD_H, EXT_FIELD_H - 1);
    let d_tb = rgb_dist(top_anchor, bot_anchor);

    for r in 0..EXT_FIELD_H {
        let d_lr = rgb_dist(edge_srgb[r], left_edge_srgb[r]);
        let c_r = edge_srgb[r][0].max(edge_srgb[r][1]).max(edge_srgb[r][2])
            - edge_srgb[r][0].min(edge_srgb[r][1]).min(edge_srgb[r][2]);
        let c_l = left_edge_srgb[r][0]
            .max(left_edge_srgb[r][1])
            .max(left_edge_srgb[r][2])
            - left_edge_srgb[r][0]
                .min(left_edge_srgb[r][1])
                .min(left_edge_srgb[r][2]);
        let d_lr_eff = d_lr.max((c_r - c_l).abs() * 1.6);
        // Symmetric textured horizons (Kyoto rocky desert, Nettles antique wall) have
        // matching color & texture on both sides; only reject asymmetric clutter diffs.
        let lr_horizon_agree = (1.0 - smoothstep(0.03, 0.12, d_lr_eff))
            * (1.0 - smoothstep(0.16, 0.42, (left_clutter[r] - local_clutter[r]).abs()));
        let lr_color_agree = 1.0 - smoothstep(0.05, 0.16, d_lr_eff);
        lr_agree_arr[r] = lr_color_agree;

        // (a) Non-monotonic vertical total variation over ±14 rows:
        //     0 on real smooth/monotonic sky/water gradients, high on stacked foreground stripes.
        let r0 = r.saturating_sub(14);
        let r1 = (r + 14).min(EXT_FIELD_H - 1);
        let mut tv = 0.0f32;
        for k in r0..r1 {
            tv += rgb_dist(edge_srgb[k], edge_srgb[k + 1]);
        }
        let net = rgb_dist(edge_srgb[r0], edge_srgb[r1]);
        let non_mono = (tv - net).max(0.0);
        let self_far_from_perim = smoothstep(0.07, 0.22, rgb_dist(edge_srgb[r], dom_perim_srgb));
        let local_jump = rgb_dist(edge_srgb[r], edge_srgb[r.saturating_sub(2)])
            .max(rgb_dist(edge_srgb[r], edge_srgb[(r + 2).min(EXT_FIELD_H - 1)]));
        v_chaos[r] = (smoothstep(0.20, 0.66, non_mono)
            * self_far_from_perim.max(smoothstep(0.16, 0.42, local_jump))
            * (1.0 - lr_horizon_agree))
            .clamp(0.0, 1.0);

        // (b) Global mid-column bump excess (triangle inequality against top->bottom chord):
        //     0 on any monotonic gradient or 2-layer split; fires on broad foreground objects
        //     (silver trim + white glove, dim cyan streak) flanked by dark backdrop, without
        //     falsely tripping on gentle sunlit cloud haze inside bright skies.
        if (3..(EXT_FIELD_H - 3)).contains(&r) {
            let excess = (rgb_dist(edge_srgb[r], top_anchor)
                + rgb_dist(edge_srgb[r], bot_anchor)
                - d_tb)
                .max(0.0);
            let is_dark_void = rgb_luma(top_anchor) < 0.10 && rgb_luma(bot_anchor) < 0.14;
            let bump_raw = if is_dark_void {
                smoothstep(0.08, 0.26, excess)
            } else {
                smoothstep(0.34, 0.72, excess)
            };
            bump[r] = (bump_raw * (1.0 - lr_horizon_agree)).clamp(0.0, 1.0);
        }

        // (c) Deviation from strong dominant perimeter backdrop (achromatic white studio /
        //     jet-black void, or >=76% uniform chromatic backdrop). Never overwrites a genuine
        //     full-width horizontal horizon/floor band where left & right edges agree.
        let dist_perim = rgb_dist(edge_srgb[r], dom_perim_srgb);
        let perim_step = if dom_perim_luma < 0.06 {
            smoothstep(0.045, 0.16, dist_perim)
        } else if is_achromatic_backdrop {
            smoothstep(0.10, 0.28, dist_perim)
        } else {
            smoothstep(0.28, 0.52, dist_perim)
        };
        perim_dev[r] = (perim_gate * perim_step * (1.0 - lr_horizon_agree)).clamp(0.0, 1.0);

        let macro_outlier = v_chaos[r].max(bump[r]).max(perim_dev[r]);
        // Only treat high local clutter as cropped foreground when left & right edges do
        // not share the same environmental texture (e.g. rocky desert / antique wallpaper).
        let asym_clutter = local_clutter[r] * (1.0 - 0.92 * lr_agree_arr[r]);
        fg_outlier[r] = macro_outlier.max(asym_clutter).clamp(0.0, 1.0);
    }

    // Light smoothing on outlier score without lifting clean rows across a sharp horizon.
    let raw_out = fg_outlier;
    for r in 0..EXT_FIELD_H {
        if raw_out[r] < 0.18 {
            fg_outlier[r] = raw_out[r];
        } else {
            let up = raw_out[r.saturating_sub(1)];
            let dn = raw_out[(r + 1).min(EXT_FIELD_H - 1)];
            fg_outlier[r] = (0.20 * up + 0.60 * raw_out[r] + 0.20 * dn).clamp(0.0, 1.0);
        }
    }

    // 6. Reconstruct clean far-right equilibrium `far_target[r]` strictly from
    //    true background anchors (never copying unrelated left-edge foreground!).
    let mut far_target = edge_rgb;

    let mut is_clean_anchor = [false; EXT_FIELD_H];
    let mut clean_count = 0usize;
    for r in 0..EXT_FIELD_H {
        if fg_outlier[r] < 0.25 {
            is_clean_anchor[r] = true;
            clean_count += 1;
        }
    }

    if clean_count == 0 {
        for r in 0..EXT_FIELD_H {
            far_target[r] = dom_perim_lin;
        }
    } else {
        for r in 0..EXT_FIELD_H {
            if is_clean_anchor[r] {
                if perim_gate > 0.45 && is_achromatic_backdrop {
                    let d_p = rgb_dist(edge_srgb[r], dom_perim_srgb);
                    let d_lr = rgb_dist(edge_srgb[r], left_edge_srgb[r]);
                    let horizon_keep = (1.0 - smoothstep(0.03, 0.12, d_lr))
                        * (1.0 - smoothstep(0.10, 0.28, left_clutter[r]))
                        * smoothstep(0.14, 0.30, d_p);
                    let pull = perim_gate * (1.0 - horizon_keep) * smoothstep(0.02, 0.12, d_p);
                    far_target[r] = lerp_rgb(edge_rgb[r], dom_perim_lin, pull);
                }
                continue;
            }
            let above = (0..r).rev().find(|&k| is_clean_anchor[k]);
            let below = (r + 1..EXT_FIELD_H).find(|&k| is_clean_anchor[k]);
            let interp = match (above, below) {
                (Some(a), Some(b)) => {
                    let t = (r - a) as f32 / (b - a).max(1) as f32;
                    lerp_rgb(far_target[a], far_target[b], t)
                }
                (Some(a), None) => far_target[a],
                (None, Some(b)) => far_target[b],
                (None, None) => dom_perim_lin,
            };
            far_target[r] = if perim_dev[r] >= 0.25 {
                lerp_rgb(interp, dom_perim_lin, smoothstep(0.25, 0.58, perim_dev[r]))
            } else {
                interp
            };
        }
    }

    // Smooth `far_target` lightly vertically so equilibrium rows never harbor sharp steps.
    for _ in 0..4 {
        let prev = far_target;
        for r in 0..EXT_FIELD_H {
            let up = prev[r.saturating_sub(1)];
            let dn = prev[(r + 1).min(EXT_FIELD_H - 1)];
            for ch in 0..3 {
                far_target[r][ch] = 0.22 * up[ch] + 0.56 * prev[r][ch] + 0.22 * dn[ch];
            }
        }
    }

    // 7. Solve 2D Screened Harmonic Laplace Diffusion (`∇²I - λ(I - I_target) = 0`):
    //    - Clean background rows pin `u = 0` to `edge_rgb[r]` (seamless color match).
    //    - Cropped foreground-subject rows (`fg_outlier >= 0.55`, e.g. white glove)
    //      initialize `u = 0` from clean background `far_target[r]` instead of extruding
    //      bright foreground pixels into a milky fog plume on the right!
    //    - Right Neumann boundary (`u = 63`, `∂I/∂u = 0`): zero right-edge rebound.
    let mut u0_rgb = edge_rgb;
    for r in 0..EXT_FIELD_H {
        let fg_clean_mix = smoothstep(0.26, 0.58, fg_outlier[r]);
        u0_rgb[r] = lerp_rgb(edge_rgb[r], far_target[r], fg_clean_mix);
    }
    let mut field_rgb = vec![[0.0f32; 3]; EXT_FIELD_W * EXT_FIELD_H];
    for r in 0..EXT_FIELD_H {
        let row_off = r * EXT_FIELD_W;
        let fo = fg_outlier[r];
        for u in 0..EXT_FIELD_W {
            let ut = u as f32 / (EXT_FIELD_W - 1) as f32;
            let init_t = if fo >= 0.25 {
                1.0 - (-ut * (4.5 + 6.5 * fo)).exp()
            } else {
                ut
            };
            field_rgb[row_off + u] = lerp_rgb(u0_rgb[r], far_target[r], init_t);
        }
    }

    let alpha_y = 2.0f32;
    for _iter in 0..64 {
        for r in 0..EXT_FIELD_H {
            let rm = r.saturating_sub(1);
            let rp = (r + 1).min(EXT_FIELD_H - 1);
            let fo = fg_outlier[r];
            let target = far_target[r];
            let row_luma = srgb_luma_of_linear(u0_rgb[r]);
            let protect_dark_sky = is_clean_anchor[r] && row_luma < 0.09;
            let protect_white_studio =
                is_clean_anchor[r] && row_luma > 0.90 && perim_gate > 0.45;
            for u in 1..EXT_FIELD_W {
                let ut = u as f32 / (EXT_FIELD_W - 1) as f32;
                let left = field_rgb[r * EXT_FIELD_W + (u - 1)];
                let up = field_rgb[rm * EXT_FIELD_W + u];
                let dn = field_rgb[rp * EXT_FIELD_W + u];
                let wy_up = if protect_dark_sky && srgb_luma_of_linear(up) > row_luma + 0.03 {
                    0.04
                } else if protect_white_studio && srgb_luma_of_linear(up) < 0.85 {
                    0.12
                } else {
                    alpha_y
                };
                let wy_dn = if protect_dark_sky && srgb_luma_of_linear(dn) > row_luma + 0.03 {
                    0.04
                } else if protect_white_studio && srgb_luma_of_linear(dn) < 0.85 {
                    0.12
                } else {
                    alpha_y
                };
                let screen_w = (0.04 + 0.36 * fo) * smoothstep(0.03, 0.38, ut);
                if u + 1 < EXT_FIELD_W {
                    let right = field_rgb[r * EXT_FIELD_W + (u + 1)];
                    let inv_d = 1.0 / (2.0 + wy_up + wy_dn + screen_w);
                    field_rgb[r * EXT_FIELD_W + u] = [
                        (left[0] + right[0] + wy_up * up[0] + wy_dn * dn[0] + screen_w * target[0])
                            * inv_d,
                        (left[1] + right[1] + wy_up * up[1] + wy_dn * dn[1] + screen_w * target[1])
                            * inv_d,
                        (left[2] + right[2] + wy_up * up[2] + wy_dn * dn[2] + screen_w * target[2])
                            * inv_d,
                    ];
                } else {
                    // Zero-flux Neumann right boundary (∂I/∂u = 0) prevents far-right rebound.
                    let inv_d = 1.0 / (1.0 + wy_up + wy_dn + screen_w);
                    field_rgb[r * EXT_FIELD_W + u] = [
                        (left[0] + wy_up * up[0] + wy_dn * dn[0] + screen_w * target[0]) * inv_d,
                        (left[1] + wy_up * up[1] + wy_dn * dn[1] + screen_w * target[1]) * inv_d,
                        (left[2] + wy_up * up[2] + wy_dn * dn[2] + screen_w * target[2]) * inv_d,
                    ];
                }
            }
        }
    }

    // 8. W2 Atmospheric Legibility Mapping (White Lyrics Everywhere):
    //    - Dark & mid-tone covers (L <= 0.48): 100% untouched.
    //    - Pure-white / near-white paper covers (e.g. minor, Blowing Smoke): replace
    //      blinding white right-hand canvas with a curated luminous Morandi atmosphere
    //      extracted from the cover's subject palette (L ≈ 0.42 + subtle vertical light),
    //      blended smoothly via a wide margin-aware mist feather in `fusion.hlsl`.
    //    - Bright chromatic skies (e.g. honeybee, L ≈ 0.65): keep u = 0 exact at the seam
    //      so corner badges stay untouched, then gently deepen luminance to L ≈ 0.48 while
    //      preserving/enriching hue across `u ∈ [0.02, 0.42]` so pure white lyrics pop.
    let morandi_base_srgb = extract_subject_morandi_atmosphere(&srgb, &sticker, w, h);
    let white_paper_conf = smoothstep(0.76, 0.88, dom_perim_luma)
        * (1.0 - smoothstep(0.06, 0.14, dom_perim_chroma))
        * smoothstep(0.42, 0.65, uniform_backdrop_conf);
    let white_margin_depth = if white_paper_conf > 0.15 {
        measure_white_margin_depth(&srgb, &grad, w, h, col_edge, dom_perim_srgb)
    } else {
        0.0
    };

    for r in 0..EXT_FIELD_H {
        let row_off = r * EXT_FIELD_W;
        let yf = r as f32 / (EXT_FIELD_H - 1) as f32;
        // Subtle gallery vertical lighting on Morandi atmosphere (airier top, grounded bottom).
        let v_scale = 1.07 - 0.16 * yf;
        let morandi_row_srgb = [
            (morandi_base_srgb[0] * v_scale).clamp(0.14, 0.68),
            (morandi_base_srgb[1] * v_scale).clamp(0.14, 0.68),
            (morandi_base_srgb[2] * v_scale).clamp(0.14, 0.68),
        ];
        let morandi_row_lin = srgb_to_linear_rgb(morandi_row_srgb);

        for u in 0..EXT_FIELD_W {
            let ut = u as f32 / (EXT_FIELD_W - 1) as f32;
            let mut c = field_rgb[row_off + u];
            let s = linear_to_srgb_rgb(c);
            let ls = rgb_luma(s);

            if white_paper_conf > 0.001 {
                // Pure-white paper W2: gallery Morandi atmosphere with gentle 2D radial
                // studio light pool (airier near upper-mid, grounded toward bottom-right).
                let dx = ut - 0.24;
                let dy = yf - 0.32;
                let rad_glow = 1.0 + 0.14 * (-(dx * dx * 2.0 + dy * dy * 2.4)).exp() - 0.08 * ut;
                let m_srgb = [
                    (morandi_row_srgb[0] * rad_glow).clamp(0.16, 0.68),
                    (morandi_row_srgb[1] * rad_glow).clamp(0.16, 0.68),
                    (morandi_row_srgb[2] * rad_glow).clamp(0.16, 0.68),
                ];
                let m_lin = srgb_to_linear_rgb(m_srgb);
                let ramp = if white_paper_conf > 0.45 {
                    1.0
                } else {
                    smoothstep(0.04, 0.36, ut)
                };
                c = lerp_rgb(c, m_lin, (white_paper_conf * ramp).clamp(0.0, 1.0));
            } else if ls > 0.46 {
                // Chromatic bright sky / sunlit clouds: exact at u=0 (corner badges stay
                // 100% crisp), then smoothly deepens to rich hue-preserved cerulean (L ≈ 0.42)
                // by `ut = 0.20` so white lyrics pop cleanly from their left edge.
                let ramp = smoothstep(0.01, 0.20, ut);
                if ramp > 0.001 {
                    let target_l = 0.39 + (ls - 0.39) * 0.10;
                    let deepened = deepen_chromatic_sky(c, target_l, 1.42);
                    let w_deep = smoothstep(0.46, 0.58, ls) * ramp;
                    c = lerp_rgb(c, deepened, w_deep);
                }
            }
            field_rgb[row_off + u] = c;
        }
        // Harmonize centered-mode left wing for pure-white covers too.
        if white_paper_conf > 0.15 {
            let cur_l = [left_edge_rgb[r][0], left_edge_rgb[r][1], left_edge_rgb[r][2]];
            let blended = lerp_rgb(cur_l, morandi_row_lin, white_paper_conf);
            left_edge_rgb[r] = [blended[0], blended[1], blended[2], 1.0];
        }
    }

    let right_luma_srgb = measure_field_luma_srgb(&field_rgb, 10, 59, 10, 54);
    let top_right_luma_srgb = measure_field_luma_srgb(&field_rgb, 28, 64, 0, 9);

    let mut field = Vec::with_capacity(EXT_FIELD_W * EXT_FIELD_H);
    for r in 0..EXT_FIELD_H {
        let conf = (1.0 - fg_outlier[r]).clamp(0.0, 1.0);
        let row_off = r * EXT_FIELD_W;
        for u in 0..EXT_FIELD_W {
            let c = field_rgb[row_off + u];
            field.push([c[0], c[1], c[2], conf]);
        }
    }

    // 9. 3-Regime Seam LUT (`[fg_dissolve, feather_w, seam_end_bias, dof_mix]`):
    //    - Sticker rows: tight 2.5% join, zero bias/DoF -> badges stay 100% crisp.
    //    - Regime A (cropped foreground subject, e.g. Don't Start Now glove): wide
    //      spotlight-falloff dissolve (`fg_dissolve` high, `dof_mix = 0` to forbid
    //      bright bokeh bleed into night sky).
    //    - Regime B (textured environment, e.g. Kyoto red rocks, Nettles antique wall):
    //      wider optical lens DoF (`7.5%–13%`, `dof_mix = 0.40–0.70`) so rocks/stars/wall
    //      melt smoothly out of focus instead of hitting a vertical knife cut.
    //    - Pure-white paper W2: wide silky Morandi mist wash proportional to measured
    //      clean white margin (`9%–18%`) completing cleanly before the lyrics column.
    //    - Regime C (clean smooth backdrop): crisp invisible 3.5%–5.5% join.
    let mut seam_lut = [[0.0f32; 4]; EXT_FIELD_H];
    let white_feather_base = if white_paper_conf > 0.25 {
        (white_margin_depth * 0.54).clamp(0.095, 0.175) * white_paper_conf
    } else {
        0.0
    };
    for r in 0..EXT_FIELD_H {
        let dy = (r as f32 / (EXT_FIELD_H - 1) as f32 - 0.5) * 2.0; // -1..1
        let dy2 = dy * dy;
        // Elliptical gallery wrap on pure-white W2 covers: crisp white hugs centered
        // artwork at y=0.5 while Morandi mist curves gracefully inward at top/bottom.
        let white_feather = white_feather_base * (0.86 + 0.34 * dy2);
        let white_bias = (0.26 + 0.46 * dy2) * white_paper_conf;

        if sticker_repaired[r] {
            seam_lut[r] = [0.0, 0.026f32.max(white_feather), white_bias, 0.0];
            continue;
        }
        let fo = fg_outlier[r];
        let fg_dissolve = smoothstep(0.24, 0.72, fo) * (1.0 - white_paper_conf * 0.85);
        let env_tex = row_tex_detail[r]
            * (1.0 - smoothstep(0.32, 0.65, fo))
            * (1.0 - white_paper_conf * 0.85);

        let clean_fw = 0.040;
        let tex_fw = clean_fw + 0.085 * smoothstep(0.18, 0.78, env_tex);
        let fg_fw = 0.115 + 0.045 * fg_dissolve;
        let base_fw = if fg_dissolve > 0.15 {
            tex_fw.max(fg_fw * smoothstep(0.10, 0.42, fg_dissolve))
        } else {
            tex_fw
        };
        let feather_w = base_fw.max(white_feather).clamp(0.026, 0.195);

        let fg_bias = smoothstep(0.20, 0.60, fo);
        let seam_end_bias = fg_bias.max(white_bias).clamp(0.0, 1.0);

        // Lens bokeh bridge strictly for textured backgrounds (zero bright bleed on fg_dissolve!).
        let dof_mix = (smoothstep(0.18, 0.75, env_tex) * 0.70 * (1.0 - fg_dissolve))
            .clamp(0.0, 0.74);
        seam_lut[r] = [fg_dissolve, feather_w, seam_end_bias, dof_mix];
    }

    // Soft downward/vertical envelope propagation on foreground dissolve rows prevents
    // isolated dark patches right below cropped arms/wheels from sticking out as nubs.
    let pre_env = seam_lut;
    for r in 0..EXT_FIELD_H {
        if sticker_repaired[r] || (is_clean_anchor[r] && srgb_luma_of_linear(edge_rgb[r]) < 0.09) {
            continue;
        }
        let r0 = r.saturating_sub(5);
        let r1 = (r + 5).min(EXT_FIELD_H - 1);
        let mut max_fg = pre_env[r][0];
        let mut max_fw = pre_env[r][1];
        let mut max_bias = pre_env[r][2];
        for k in r0..=r1 {
            if !sticker_repaired[k] && pre_env[k][0] > 0.45 {
                let d = (k as i32 - r as i32).abs() as f32 / 5.0;
                let w_env = (1.0 - d * d).max(0.0) * 0.90;
                max_fg = max_fg.max(pre_env[k][0] * w_env);
                max_fw = max_fw.max(pre_env[k][1] * w_env);
                max_bias = max_bias.max(pre_env[k][2] * w_env);
            }
        }
        seam_lut[r][0] = max_fg;
        seam_lut[r][1] = max_fw;
        seam_lut[r][2] = max_bias;
    }

    // Vertically smooth seam curves (6 passes, skipping protected sticker bands) so
    // transitions along forearms, wheels, frames, and horizons are silky C2-organic.
    for _ in 0..6 {
        let prev = seam_lut;
        for r in 0..EXT_FIELD_H {
            if sticker_repaired[r] {
                continue;
            }
            let rm = r.saturating_sub(1);
            let rp = (r + 1).min(EXT_FIELD_H - 1);
            let up = if sticker_repaired[rm] { prev[r] } else { prev[rm] };
            let dn = if sticker_repaired[rp] { prev[r] } else { prev[rp] };
            for ch in 0..4 {
                seam_lut[r][ch] = 0.22 * up[ch] + 0.56 * prev[r][ch] + 0.22 * dn[ch];
            }
        }
    }

    // Drift allowance: zero on pure black solid backdrops, subtle living motion on
    // chromatic, Morandi, and textured atmospheric covers.
    let (mean_srgb_c, tonal_spread, mean_chroma) = measure_field_richness(&field_rgb);
    let not_pure_black = smoothstep(0.03, 0.14, rgb_luma(mean_srgb_c));
    let richness = (smoothstep(0.02, 0.16, tonal_spread) * 0.65
        + smoothstep(0.05, 0.25, mean_chroma) * 0.55)
        .clamp(0.0, 1.0);
    let drift_allowance = (not_pure_black * richness.max(white_paper_conf * 0.22)).clamp(0.0, 1.0);

    let grain_backdrop_gate = smoothstep(0.04, 0.14, right_luma_srgb)
        * (1.0 - smoothstep(0.90, 0.97, right_luma_srgb))
        * (1.0 - white_paper_conf * 0.65);
    let right_ink_rgb = compute_tinted_dark_ink(&srgb);

    ExtensionAnalysis {
        cut_x,
        field,
        left_edge_rgb,
        seam_lut,
        metrics: ExtensionMetrics {
            edge_inset_x,
            right_luma_srgb,
            right_ink_rgb,
            top_right_luma_srgb,
            bottom_left_luma_srgb: grid.bottom_left_luma_srgb,
            bottom_left_contrast: grid.bottom_left_contrast,
            bottom_center_luma_srgb: grid.bottom_center_luma_srgb,
            bottom_center_contrast: grid.bottom_center_contrast,
            grain_strength: (grid.grain_strength * grain_backdrop_gate).clamp(0.0, 1.0),
            drift_allowance,
        },
    }
}

fn measure_field_luma_srgb(
    field_rgb: &[[f32; 3]],
    u0: usize,
    u1: usize,
    r0: usize,
    r1: usize,
) -> f32 {
    let u0 = u0.min(EXT_FIELD_W - 1);
    let u1 = u1.max(u0 + 1).min(EXT_FIELD_W);
    let r0 = r0.min(EXT_FIELD_H - 1);
    let r1 = r1.max(r0 + 1).min(EXT_FIELD_H);
    let mut sum = 0.0f32;
    let mut cnt = 0.0f32;
    for r in r0..r1 {
        let row = r * EXT_FIELD_W;
        for u in u0..u1 {
            sum += srgb_luma_of_linear(field_rgb[row + u]);
            cnt += 1.0;
        }
    }
    (sum / cnt.max(1.0)).clamp(0.0, 1.0)
}

fn measure_field_richness(field_rgb: &[[f32; 3]]) -> ([f32; 3], f32, f32) {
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

/// Derives refined deep charcoal ink subtly tinted ~15% toward the cover's dominant
/// hue, clamped strictly to `sRGB luma <= 0.10` for crisp contrast on bright & mid-sky stages.
fn compute_tinted_dark_ink(srgb: &[[f32; 3]]) -> [f32; 3] {
    let base = [0.075f32, 0.080, 0.095];
    let mut hue_sum = [0.0f32; 3];
    let mut w_sum = 0.0f32;
    for &c in srgb.iter().step_by(4) {
        let max_c = c[0].max(c[1]).max(c[2]);
        let min_c = c[0].min(c[1]).min(c[2]);
        let chroma = max_c - min_c;
        if chroma > 0.08 {
            let wt = chroma * chroma;
            hue_sum[0] += c[0] * wt;
            hue_sum[1] += c[1] * wt;
            hue_sum[2] += c[2] * wt;
            w_sum += wt;
        }
    }
    if w_sum <= 1e-4 {
        return base;
    }
    let dom = [hue_sum[0] / w_sum, hue_sum[1] / w_sum, hue_sum[2] / w_sum];
    let max_d = dom[0].max(dom[1]).max(dom[2]).max(1e-4);
    let norm = [dom[0] / max_d, dom[1] / max_d, dom[2] / max_d];
    let tinted = [
        base[0] * 0.85 + norm[0] * 0.11 * 0.15,
        base[1] * 0.85 + norm[1] * 0.11 * 0.15,
        base[2] * 0.85 + norm[2] * 0.11 * 0.15,
    ];
    let l = rgb_luma(tinted);
    if l > 0.10 {
        let s = 0.10 / l;
        [tinted[0] * s, tinted[1] * s, tinted[2] * s]
    } else {
        tinted
    }
}

pub fn analyze_extension(img: &RgbaImage) -> ExtensionAnalysis {
    let grid = ExtensionWorkingGrid::from_rgba(img);
    analyze_extension_from_grid(&grid, 1.0)
}

/// Fast path for 64×64 live motion cover samples from `VideoFrameSampler`.
pub fn analyze_extension_fast(img: &RgbaImage, cut_x: f32) -> ExtensionAnalysis {
    let grid = ExtensionWorkingGrid::from_rgba_dim(img, 64);
    analyze_extension_from_grid(&grid, cut_x)
}

pub fn blend_extensions(a: &ExtensionAnalysis, b: &ExtensionAnalysis, t: f32) -> ExtensionAnalysis {
    let t = t.clamp(0.0, 1.0);
    if t <= 0.0005 {
        return a.clone();
    }
    if t >= 0.9995 {
        return b.clone();
    }
    let mut field = vec![[0.0f32; 4]; EXT_FIELD_W * EXT_FIELD_H];
    for (out, (pa, pb)) in field.iter_mut().zip(a.field.iter().zip(b.field.iter())) {
        for ch in 0..4 {
            out[ch] = pa[ch] + (pb[ch] - pa[ch]) * t;
        }
    }
    let mut left_edge_rgb = [[0.0f32; 4]; EXT_FIELD_H];
    let mut seam_lut = [[0.0f32; 4]; EXT_FIELD_H];
    for r in 0..EXT_FIELD_H {
        for ch in 0..4 {
            left_edge_rgb[r][ch] =
                a.left_edge_rgb[r][ch] + (b.left_edge_rgb[r][ch] - a.left_edge_rgb[r][ch]) * t;
            seam_lut[r][ch] = a.seam_lut[r][ch] + (b.seam_lut[r][ch] - a.seam_lut[r][ch]) * t;
        }
    }
    let ma = a.metrics;
    let mb = b.metrics;
    let lerp = |x: f32, y: f32| x + (y - x) * t;
    ExtensionAnalysis {
        cut_x: lerp(a.cut_x, b.cut_x),
        field,
        left_edge_rgb,
        seam_lut,
        metrics: ExtensionMetrics {
            edge_inset_x: lerp(ma.edge_inset_x, mb.edge_inset_x),
            right_luma_srgb: lerp(ma.right_luma_srgb, mb.right_luma_srgb),
            right_ink_rgb: lerp_rgb(ma.right_ink_rgb, mb.right_ink_rgb, t),
            top_right_luma_srgb: lerp(ma.top_right_luma_srgb, mb.top_right_luma_srgb),
            bottom_left_luma_srgb: lerp(ma.bottom_left_luma_srgb, mb.bottom_left_luma_srgb),
            bottom_left_contrast: lerp(ma.bottom_left_contrast, mb.bottom_left_contrast),
            bottom_center_luma_srgb: lerp(ma.bottom_center_luma_srgb, mb.bottom_center_luma_srgb),
            bottom_center_contrast: lerp(ma.bottom_center_contrast, mb.bottom_center_contrast),
            grain_strength: lerp(ma.grain_strength, mb.grain_strength),
            drift_allowance: lerp(ma.drift_allowance, mb.drift_allowance),
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn make_img(w: u32, h: u32, mut f: impl FnMut(u32, u32) -> [u8; 4]) -> RgbaImage {
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let off = ((y * w + x) * 4) as usize;
                pixels[off..off + 4].copy_from_slice(&f(x, y));
            }
        }
        RgbaImage::new(w, h, pixels)
    }

    #[test]
    fn sticker_row_repaired_to_sky_and_low_clutter() {
        let img = make_img(128, 128, |x, y| {
            let in_badge = (105..=124).contains(&x) && (4..=15).contains(&y);
            if in_badge {
                if ((x / 2) + (y / 2)) % 2 == 0 {
                    [12, 12, 12, 255]
                } else {
                    [248, 248, 248, 255]
                }
            } else {
                [150, 180, 200, 255]
            }
        });
        let ext = analyze_extension(&img);
        for row in 2..8 {
            let c = ext.field[row * EXT_FIELD_W];
            assert!(c[2] > c[1] && c[1] > c[0], "row {row} not sky blue: {c:?}");
            assert!(
                ext.seam_lut[row][0] < 0.25,
                "badge row clutter too high: {}",
                ext.seam_lut[row][0]
            );
            assert!(
                ext.seam_lut[row][1] < 0.055,
                "badge row feather too wide: {}",
                ext.seam_lut[row][1]
            );
        }
        // Under W2, chromatic bright sky keeps exact bright sky at u=0 (badge untouched)
        // and gently deepens to rich cerulean (L ≈ 0.46..0.56) so pure white lyrics pop.
        assert!(
            (0.38..=0.56).contains(&ext.metrics.right_luma_srgb),
            "bright sky should deepen gently for white lyrics: {}",
            ext.metrics.right_luma_srgb
        );
        let far_sky = ext.field[4 * EXT_FIELD_W + 48];
        assert!(far_sky[2] > far_sky[1] && far_sky[1] > far_sky[0], "sky hue lost: {far_sky:?}");
    }

    #[test]
    fn underwater_gradient_and_grain_preserved() {
        let mut seed = 0x1234_5678u32;
        let img = make_img(128, 128, |_x, y| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let n = ((seed >> 24) as i32 - 128) / 14;
            let t = y as f32 / 127.0;
            let r = (18.0 + 110.0 * t) as i32 + n;
            let g = (42.0 + 118.0 * t) as i32 + n;
            let b = (92.0 + 98.0 * t) as i32 + n;
            [
                r.clamp(0, 255) as u8,
                g.clamp(0, 255) as u8,
                b.clamp(0, 255) as u8,
                255,
            ]
        });
        let ext = analyze_extension(&img);
        let top_luma = ext.field[4 * EXT_FIELD_W + 40][2];
        let bot_luma = ext.field[58 * EXT_FIELD_W + 40][2];
        assert!(
            bot_luma > top_luma * 2.5,
            "vertical gradient lost: top={top_luma} bot={bot_luma}"
        );
        assert!(
            ext.metrics.grain_strength > 0.25,
            "grain not detected: {}",
            ext.metrics.grain_strength
        );
    }

    #[test]
    fn dark_top_light_bottom_stratification_preserved() {
        let img = make_img(128, 128, |_x, y| {
            if y < 83 {
                [14, 34, 68, 255]
            } else {
                [135, 130, 118, 255]
            }
        });
        let ext = analyze_extension(&img);
        let top = ext.field[10 * EXT_FIELD_W + 48];
        let bot = ext.field[56 * EXT_FIELD_W + 48];
        assert!(top[2] > top[0] * 2.0, "top lost blue hue: {top:?}");
        assert!(
            bot[0] > top[0] * 4.0,
            "bottom lost warm lift: bot={bot:?} top={top:?}"
        );
    }

    #[test]
    fn night_sky_zero_upward_bleed_with_cluttered_lower_edge() {
        let img = make_img(128, 128, |x, y| {
            if y < 51 {
                [3, 3, 4, 255]
            } else if x > 92 {
                match (x + y) % 3 {
                    0 => [235, 230, 225, 255],
                    1 => [180, 65, 55, 255],
                    _ => [45, 20, 18, 255],
                }
            } else {
                [215, 110, 145, 255]
            }
        });
        let ext = analyze_extension(&img);
        for row in 0..22 {
            for u in [0, 20, 45, 63] {
                let c = ext.field[row * EXT_FIELD_W + u];
                assert!(
                    c[0] < 0.03 && c[1] < 0.03 && c[2] < 0.03,
                    "upward bleed into black sky at row={row} u={u}: {c:?}"
                );
            }
        }
        let lower_clutter_avg: f32 =
            (32..60).map(|r| ext.seam_lut[r][0]).sum::<f32>() / 28.0;
        let lower_bias_avg: f32 =
            (32..60).map(|r| ext.seam_lut[r][2]).sum::<f32>() / 28.0;
        assert!(
            lower_clutter_avg > 0.45,
            "lower foreground clutter missed: {lower_clutter_avg}"
        );
        assert!(
            lower_bias_avg > 0.45,
            "lower seam_end_bias too low: {lower_bias_avg}"
        );
    }

    #[test]
    fn pure_white_studio_uses_subject_morandi_and_keeps_bottom_left_clean() {
        let img = make_img(128, 128, |x, y| {
            let dx = x as f32 - 64.0;
            let dy = y as f32 - 72.0;
            if dx * dx + dy * dy < 32.0 * 32.0 {
                [145, 72, 58, 255]
            } else {
                [246, 245, 243, 255]
            }
        });
        let ext = analyze_extension(&img);
        for row in 0..EXT_FIELD_H {
            let c = ext.field[row * EXT_FIELD_W + 50];
            let l = srgb_luma_of_linear([c[0], c[1], c[2]]);
            assert!(
                (0.32..=0.54).contains(&l) && c[0] > c[2],
                "white studio should produce warm Morandi at row {row}: luma={l} rgb={c:?}"
            );
        }
        // Right lyrics stay white-friendly (< 0.56); bottom-left stays crisp white paper (> 0.80).
        assert!((0.34..=0.52).contains(&ext.metrics.right_luma_srgb));
        assert!(ext.metrics.bottom_left_luma_srgb > 0.80);
        assert!(ext.metrics.bottom_left_contrast < 0.12);
        assert!(ext.metrics.grain_strength < 0.08);
    }

    #[test]
    fn pure_black_with_center_cyan_glow_stays_jet_black() {
        let img = make_img(128, 128, |x, y| {
            let dx = x as f32 - 60.0;
            let dy = y as f32 - 64.0;
            if dx * dx + dy * dy < 28.0 * 28.0 {
                [60, 235, 225, 255]
            } else {
                [0, 0, 0, 255]
            }
        });
        let ext = analyze_extension(&img);
        for px in &ext.field {
            assert!(
                px[0] < 0.015 && px[1] < 0.015 && px[2] < 0.015,
                "cyan leaked into black: {px:?}"
            );
        }
        assert!(ext.metrics.drift_allowance < 0.05);
        assert!(ext.metrics.right_luma_srgb < 0.05);
    }

    #[test]
    fn polaroid_border_inset_vs_continuous_white_studio() {
        let framed = make_img(128, 128, |x, y| {
            if x < 5 || x >= 123 || y < 5 || y >= 123 {
                [250, 250, 250, 255]
            } else {
                [20, 36, 72, 255]
            }
        });
        let ext_framed = analyze_extension(&framed);
        assert!(
            ext_framed.metrics.edge_inset_x >= 0.038,
            "Polaroid frame missed: {}",
            ext_framed.metrics.edge_inset_x
        );
        assert!(
            ext_framed.metrics.right_luma_srgb < 0.35,
            "white frame bled into navy backdrop: {}",
            ext_framed.metrics.right_luma_srgb
        );

        let studio = make_img(128, 128, |x, y| {
            let dx = x as f32 - 64.0;
            let dy = y as f32 - 64.0;
            if dx * dx + dy * dy < 30.0 * 30.0 {
                [90, 60, 45, 255]
            } else {
                [248, 248, 248, 255]
            }
        });
        let ext_studio = analyze_extension(&studio);
        assert!(
            ext_studio.metrics.edge_inset_x <= 0.02,
            "false frame inset on white studio: {}",
            ext_studio.metrics.edge_inset_x
        );
    }

    #[test]
    fn extreme_split_polarity_far_right_safety_guard_preserves_seam() {
        let img = make_img(128, 128, |_x, y| {
            if y < 64 {
                [5, 5, 5, 255]
            } else {
                [245, 245, 245, 255]
            }
        });
        let ext = analyze_extension(&img);
        let seam_top = ext.field[8 * EXT_FIELD_W][0].powf(1.0 / 2.2);
        let seam_bot = ext.field[56 * EXT_FIELD_W][0].powf(1.0 / 2.2);
        assert!(
            seam_top < 0.12 && seam_bot > 0.85,
            "u=0 seam altered: top={seam_top} bot={seam_bot}"
        );
        let far_top = ext.field[8 * EXT_FIELD_W + 56][0].powf(1.0 / 2.2);
        let far_bot = ext.field[56 * EXT_FIELD_W + 56][0].powf(1.0 / 2.2);
        let light_lyrics = ext.metrics.right_luma_srgb <= 0.52;
        if light_lyrics {
            assert!(
                far_bot <= 0.64,
                "white lyrics unreadable on far-right white band: {far_bot}"
            );
        } else {
            assert!(
                far_top >= 0.36,
                "dark ink unreadable on far-right black band: {far_top}"
            );
        }
    }

    #[test]
    fn cut_x_interior_column_matches_exact_visible_pixels() {
        let img = make_img(128, 128, |x, _y| {
            if x < 109 {
                [25, 70, 180, 255]
            } else {
                [220, 30, 30, 255]
            }
        });
        let grid = ExtensionWorkingGrid::from_rgba(&img);
        let ext = analyze_extension_from_grid(&grid, quantize_cut_x(0.80));
        let seam = ext.field[32 * EXT_FIELD_W];
        assert!(
            seam[2] > seam[0] * 3.0,
            "cut_x=0.80 sampled offscreen red instead of blue: {seam:?}"
        );
        let cut_1272 = compute_visible_cut_x(1272.0, 843.0, 1000.0, 1000.0, 0.52);
        assert!(
            cut_1272 > 0.82 && cut_1272 < 0.96,
            "unexpected 1272x843 cut_x: {cut_1272}"
        );
        let cut_1080 = compute_visible_cut_x(1920.0, 1080.0, 1000.0, 1000.0, 0.52);
        assert!(
            quantize_cut_x(cut_1080) >= 0.999,
            "16:9 + 1:1 should snap to 1.0: {cut_1080}"
        );
    }

    #[test]
    fn degenerate_tiny_and_transparent_covers_do_not_panic_or_nan() {
        for img in [
            RgbaImage::new(1, 1, vec![0, 0, 0, 0]),
            RgbaImage::new(16, 1, vec![200u8; 16 * 4]),
            RgbaImage::new(1, 16, vec![128u8; 16 * 4]),
        ] {
            let ext = analyze_extension(&img);
            assert_eq!(ext.field.len(), EXT_FIELD_W * EXT_FIELD_H);
            assert!(ext.field.iter().all(|p| p.iter().all(|v| v.is_finite())));
            assert!(ext.seam_lut.iter().all(|p| p.iter().all(|v| v.is_finite())));
            assert!(ext.metrics.right_luma_srgb.is_finite());
        }
    }

    #[test]
    fn smooth_foreground_stripes_at_right_edge_do_not_barcode() {
        let img = make_img(128, 128, |x, y| {
            if y < 52 {
                [3, 3, 4, 255]
            } else if x < 24 {
                [18, 14, 16, 255]
            } else if y < 64 {
                [115, 32, 30, 255]
            } else if y < 78 {
                [205, 210, 218, 255]
            } else if y < 94 {
                [238, 232, 224, 255]
            } else if y < 108 {
                [175, 88, 38, 255]
            } else {
                [12, 10, 12, 255]
            }
        });
        let ext = analyze_extension(&img);
        for row in 0..22 {
            let c = ext.field[row * EXT_FIELD_W + 48];
            assert!(
                c[0] < 0.03 && c[1] < 0.03 && c[2] < 0.03,
                "sky polluted at row {row}: {c:?}"
            );
        }
        let mut max_lower_srgb = 0.0f32;
        for row in 28..58 {
            let l = srgb_luma_of_linear([
                ext.field[row * EXT_FIELD_W + 48][0],
                ext.field[row * EXT_FIELD_W + 48][1],
                ext.field[row * EXT_FIELD_W + 48][2],
            ]);
            max_lower_srgb = max_lower_srgb.max(l);
        }
        assert!(
            max_lower_srgb < 0.45,
            "smooth white glove/silver trim barcoded across far-right lyrics zone: max_lower_srgb={max_lower_srgb}"
        );
    }

    #[test]
    fn uniform_white_studio_with_hair_and_text_at_edge_produces_cohesive_morandi() {
        let img = make_img(128, 128, |x, y| {
            if x >= 88 && (28..42).contains(&y) {
                [235, 205, 55, 255]
            } else if x >= 92 && (42..112).contains(&y) {
                [72, 48, 36, 255]
            } else {
                [247, 246, 244, 255]
            }
        });
        let ext = analyze_extension(&img);
        for row in 10..56 {
            let c = ext.field[row * EXT_FIELD_W + 48];
            let l = srgb_luma_of_linear([c[0], c[1], c[2]]);
            assert!(
                (0.32..=0.54).contains(&l),
                "white studio Morandi luma out of range at row {row}: luma={l} rgb={c:?}"
            );
            assert!(
                ext.seam_lut[row][1] >= 0.075,
                "white studio W2 feather too abrupt at row {row}: {}",
                ext.seam_lut[row][1]
            );
        }
        assert!((0.34..=0.52).contains(&ext.metrics.right_luma_srgb));
    }

    #[test]
    fn cropped_glove_keeps_u0_dark_and_textured_desert_widens_lens_dof() {
        // 1. Cropped white glove on pure black night sky: u=0 must NOT extrude white smoke.
        let glove = make_img(128, 128, |x, y| {
            if y < 52 || y >= 114 {
                [4, 4, 5, 255]
            } else if x > 92 {
                [230, 226, 222, 255]
            } else {
                [200, 100, 130, 255]
            }
        });
        let ext_g = analyze_extension(&glove);
        let u0_glove = srgb_luma_of_linear([
            ext_g.field[40 * EXT_FIELD_W][0],
            ext_g.field[40 * EXT_FIELD_W][1],
            ext_g.field[40 * EXT_FIELD_W][2],
        ]);
        assert!(u0_glove < 0.12, "white glove extruded bright smoke at u=0: {u0_glove}");
        assert!(ext_g.seam_lut[40][0] > 0.55, "fg_dissolve too low: {:?}", ext_g.seam_lut[40]);
        assert!(ext_g.seam_lut[40][3] < 0.15, "dof_mix should be suppressed on glove: {:?}", ext_g.seam_lut[40]);

        // 2. Textured crimson desert (Kyoto archetype): vibrant red preserved at u=0, wider lens DoF.
        let mut seed = 0x55aa_1234u32;
        let desert = make_img(128, 128, |_x, y| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let n = ((seed >> 24) as i32 - 128) / 3;
            if y < 74 {
                [10, 26, 48, 255]
            } else {
                [(125 + n).clamp(15, 220) as u8, (28 + n / 3).clamp(5, 80) as u8, (32 + n / 3).clamp(5, 80) as u8, 255]
            }
        });
        let ext_d = analyze_extension(&desert);
        let u0_red = ext_d.field[50 * EXT_FIELD_W];
        assert!(u0_red[0] > u0_red[2] * 3.0, "crimson desert hue lost at u=0: {u0_red:?}");
        assert!(ext_d.seam_lut[50][1] >= 0.065, "textured desert feather too narrow: {:?}", ext_d.seam_lut[50]);
        assert!(ext_d.seam_lut[50][3] >= 0.25, "textured desert lens DoF too weak: {:?}", ext_d.seam_lut[50]);
    }

    #[test]
    fn asymmetric_car_left_seat_never_bleeds_to_far_right_and_wide_bump_dissolves() {
        // Reproduces Archetype 4 (Don't Start Now): giant bright blue moon in top-left
        // (lowering perimeter uniformity below 0.5), black night sky top-right,
        // maroon leather car seat on LEFT edge, broad silver trim + white glove
        // touching RIGHT edge, dark shadow at bottom.
        let img = make_img(128, 128, |x, y| {
            let dx = x as f32 - 14.0;
            let dy = y as f32 - 14.0;
            if dx * dx + dy * dy < 36.0 * 36.0 {
                [125, 173, 203, 255]
            } else if y < 54 {
                [6, 6, 7, 255]
            } else if y >= 114 {
                if x < 92 {
                    [210, 118, 150, 255]
                } else {
                    [18, 11, 12, 255]
                }
            } else if x < 38 {
                if y < 76 {
                    [64, 79, 82, 255]
                } else {
                    [104, 30, 22, 255]
                }
            } else if y < 78 {
                [132, 140, 148, 255]
            } else {
                [185, 182, 185, 255]
            }
        });
        let ext = analyze_extension(&img);
        for row in 0..22 {
            let c = ext.field[row * EXT_FIELD_W + 56];
            assert!(
                c[0] < 0.03 && c[1] < 0.03 && c[2] < 0.03,
                "night sky polluted at row {row}: {c:?}"
            );
        }
        for row in 28..56 {
            let far = linear_to_srgb_rgb([
                ext.field[row * EXT_FIELD_W + 63][0],
                ext.field[row * EXT_FIELD_W + 63][1],
                ext.field[row * EXT_FIELD_W + 63][2],
            ]);
            let mid = linear_to_srgb_rgb([
                ext.field[row * EXT_FIELD_W + 40][0],
                ext.field[row * EXT_FIELD_W + 40][1],
                ext.field[row * EXT_FIELD_W + 40][2],
            ]);
            assert!(
                rgb_luma(far) < 0.24,
                "wide silver/glove foreground barcoded to far right at row {row}: srgb={far:?}"
            );
            assert!(
                far[0] - far[1] < 0.06,
                "left-edge maroon car seat bled into far-right at row {row}: srgb={far:?}"
            );
            assert!(
                rgb_luma(far) <= rgb_luma(mid) + 0.02,
                "right-border rebound at row {row}: mid={mid:?} far={far:?}"
            );
        }
    }

    #[test]
    fn underwater_pale_pool_floor_preserved_despite_dark_bottom_left_foreground() {
        // Reproduces Archetype 2 (Ride): deep navy upper water, dark jeans in bottom-left,
        // dark shoe bump at y=68..76% on right, smooth pale underwater pool floor at bottom-right.
        let img = make_img(128, 128, |x, y| {
            let t = (y as f32 / 127.0).clamp(0.0, 1.0);
            if y < 86 {
                let r = (24.0 + 12.0 * t) as u8;
                let g = (54.0 + 18.0 * t) as u8;
                let b = (99.0 + 22.0 * t) as u8;
                [r, g, b, 255]
            } else if x < 42 {
                [10, 12, 48, 255]
            } else if y < 96 && x > 92 {
                [22, 38, 96, 255]
            } else {
                let ft = (y.saturating_sub(92) as f32 / 35.0).clamp(0.0, 1.0);
                let r = (82.0 + 36.0 * ft) as u8;
                let g = (100.0 + 30.0 * ft) as u8;
                let b = (138.0 + 24.0 * ft) as u8;
                [r, g, b, 255]
            }
        });
        let ext = analyze_extension(&img);
        let top_luma = srgb_luma_of_linear([
            ext.field[10 * EXT_FIELD_W + 52][0],
            ext.field[10 * EXT_FIELD_W + 52][1],
            ext.field[10 * EXT_FIELD_W + 52][2],
        ]);
        let floor_luma = srgb_luma_of_linear([
            ext.field[58 * EXT_FIELD_W + 52][0],
            ext.field[58 * EXT_FIELD_W + 52][1],
            ext.field[58 * EXT_FIELD_W + 52][2],
        ]);
        assert!(
            floor_luma > top_luma + 0.14 && floor_luma > 0.36,
            "pale pool floor collapsed into navy: top_luma={top_luma:.3} floor_luma={floor_luma:.3}"
        );
    }

    #[test]
    fn dim_cyan_bump_in_jet_black_void_dissolves_without_right_rebound() {
        // Reproduces Archetype 6 (Bobby) when a faint cyan halo reaches the right cut edge.
        let img = make_img(128, 128, |x, y| {
            if (42..64).contains(&y) && x > 24 {
                if x > 106 {
                    [4, 18, 21, 255]
                } else {
                    [50, 210, 205, 255]
                }
            } else {
                [0, 0, 0, 255]
            }
        });
        let ext = analyze_extension(&img);
        for row in 20..34 {
            let mid = ext.field[row * EXT_FIELD_W + 36];
            let far = ext.field[row * EXT_FIELD_W + 63];
            let far_srgb = linear_to_srgb_rgb([far[0], far[1], far[2]]);
            assert!(
                far_srgb[1] < 0.035 && far_srgb[2] < 0.035,
                "cyan haze persisted to far right at row {row}: srgb={far_srgb:?}"
            );
            assert!(
                far[2] <= mid[2] + 0.0005,
                "far-right cyan rebound at row {row}: mid={mid:?} far={far:?}"
            );
        }
    }
}
