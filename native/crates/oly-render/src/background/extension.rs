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
    pub portrait_top_right_luma_srgb: f32,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ExtensionMetrics {
    pub edge_inset_x: f32,
    pub right_luma_srgb: f32,
    pub right_ambient_rgb: [f32; 3],
    pub top_right_luma_srgb: f32,
    pub portrait_top_right_luma_srgb: f32,
    pub bottom_field_luma_srgb: f32,
    pub bottom_field_ambient_rgb: [f32; 3],
    pub grain_strength: f32,
    pub drift_allowance: f32,
    pub uniform_seam_fw: f32,
    pub white_paper_conf: f32,
    pub portrait_white_paper_conf: f32,
    pub morandi_rgb: [f32; 3],
}

impl Default for ExtensionMetrics {
    fn default() -> Self {
        Self {
            edge_inset_x: 0.015,
            right_luma_srgb: 0.25,
            right_ambient_rgb: [0.25, 0.25, 0.25],
            top_right_luma_srgb: 0.25,
            portrait_top_right_luma_srgb: 0.25,
            bottom_field_luma_srgb: 0.25,
            bottom_field_ambient_rgb: [0.25, 0.25, 0.25],
            grain_strength: 0.0,
            drift_allowance: 0.0,
            uniform_seam_fw: 0.105,
            white_paper_conf: 0.0,
            portrait_white_paper_conf: 0.0,
            morandi_rgb: [0.320, 0.322, 0.334],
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
                portrait_top_right_luma_srgb: 0.25,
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
        let portrait_top_right_luma_srgb =
            measure_region_luma(&linear_rgb, dim, dim, 0.68, 0.98, 0.02, 0.16);

        Self {
            width: dim,
            height: dim,
            linear_rgb,
            grain_strength,
            portrait_top_right_luma_srgb,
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

fn measure_region_luma(
    linear_rgb: &[[f32; 3]],
    w: usize,
    h: usize,
    x0_f: f32,
    x1_f: f32,
    y0_f: f32,
    y1_f: f32,
) -> f32 {
    if w == 0 || h == 0 || linear_rgb.len() < w * h {
        return 0.25;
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
            sum += l;
            samples.push(l);
        }
    }
    if samples.is_empty() {
        return 0.25;
    }
    let mean = sum / samples.len() as f32;
    samples.sort_by(|a, b| a.total_cmp(b));
    let p80 = samples[((samples.len() - 1) * 4) / 5];
    (0.40 * mean + 0.60 * p80).clamp(0.0, 1.0)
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

/// Maps a raw subject RGB average into a soft, restrained dark-gallery charcoal/slate
/// tone (sRGB luma ≈ 0.320, subtle chroma 0.018..0.048) matching high-contrast dark
/// gallery framing for pure-white and off-white paper covers.
fn tune_gallery_morandi_rgb(raw: [f32; 3]) -> [f32; 3] {
    const NEUTRAL_GALLERY: [f32; 3] = [0.320, 0.322, 0.334];
    let l_raw = rgb_luma(raw);
    let mut d = [raw[0] - l_raw, raw[1] - l_raw, raw[2] - l_raw];
    // Gently tame sickly olive-green cast without forcing warm hues into salmon pink.
    if d[1] > d[0] && d[1] > d[2] && d[0] > d[2] {
        let olive = (d[1] - d[0]).min(d[0] - d[2]) * 0.45;
        d[1] -= olive;
        d[2] += olive * 0.50;
    }
    let d_span = d[0].max(d[1]).max(d[2]) - d[0].min(d[1]).min(d[2]);
    if d_span < 0.030 {
        return NEUTRAL_GALLERY;
    }
    // Restrained gallery envelope: airy charcoal/taupe (L ≈ 0.320) with whisper-subtle
    // subject temperature echo so white lyrics stay effortlessly legible without heavy cast.
    let target_l = 0.320f32;
    let target_chroma = (d_span * 0.16).clamp(0.018, 0.048);
    let scale = target_chroma / d_span;
    [
        (target_l + d[0] * scale).clamp(0.20, 0.42),
        (target_l + d[1] * scale).clamp(0.20, 0.42),
        (target_l + d[2] * scale).clamp(0.20, 0.42),
    ]
}

/// Extracts a deep, restrained Morandi dark-gallery tone from the cover's non-white,
/// non-black subject interior for white/off-white paper covers.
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

            if chroma > 0.05 {
                let cw = subject_w * chroma * chroma;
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
        return [0.320, 0.322, 0.334];
    };
    tune_gallery_morandi_rgb(raw)
}

/// Lightweight white-paper / Morandi detector for 64×64 live motion video frames,
/// returning `(landscape_white_conf, portrait_white_conf, morandi_rgb)`.
pub fn analyze_morandi_from_rgba(pixels: &[u8], width: u32, height: u32) -> (f32, f32, [f32; 3]) {
    let w = width as usize;
    let h = height as usize;
    let neutral = [0.320, 0.322, 0.334];
    if w < 8 || h < 8 || pixels.len() < w * h * 4 {
        return (0.0, 0.0, neutral);
    }
    let px_srgb = |x: usize, y: usize| -> [f32; 3] {
        let off = (y * w + x) * 4;
        [
            pixels[off] as f32 / 255.0,
            pixels[off + 1] as f32 / 255.0,
            pixels[off + 2] as f32 / 255.0,
        ]
    };

    // Sample outer perimeter strips (top, bottom, left, right) and bottom lyrics band.
    let mut perim_white = 0.0f32;
    let mut perim_cnt = 0.0f32;
    let mut perim_l_sum = 0.0f32;
    let mut perim_c_sum = 0.0f32;
    let mut bot_white = 0.0f32;
    let mut bot_cnt = 0.0f32;
    let m = (w.min(h) / 16).max(1);
    let step_x = (w / 16).max(1);
    let step_y = (h / 16).max(1);
    let mut acc_perim = |c: [f32; 3], is_bottom: bool| {
        let l = rgb_luma(c);
        let ch = c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2]);
        let wp = smoothstep(0.75, 0.87, l) * (1.0 - smoothstep(0.07, 0.16, ch));
        perim_white += wp;
        perim_l_sum += l * (0.25 + 0.75 * wp);
        perim_c_sum += ch * (0.25 + 0.75 * wp);
        perim_cnt += 1.0;
        if is_bottom {
            bot_white += wp;
            bot_cnt += 1.0;
        }
    };
    let mut x = m;
    while x < w - m {
        acc_perim(px_srgb(x, m), false);
        acc_perim(px_srgb(x, h - 1 - m), true);
        x += step_x;
    }
    let mut y = m;
    while y < h - m {
        acc_perim(px_srgb(m, y), false);
        acc_perim(px_srgb(w - 1 - m, y), false);
        y += step_y;
    }
    let perim_frac = (perim_white / perim_cnt.max(1.0)).clamp(0.0, 1.0);
    let bot_frac = (bot_white / bot_cnt.max(1.0)).clamp(0.0, 1.0);
    let _ = (perim_l_sum, perim_c_sum);
    let landscape_conf = smoothstep(0.38, 0.64, perim_frac);
    let portrait_conf = landscape_conf.max(smoothstep(0.58, 0.80, bot_frac));
    if portrait_conf <= 0.01 {
        return (0.0, 0.0, neutral);
    }

    let mut hue_sum = [0.0f32; 3];
    let mut w_sum = 0.0f32;
    let mut fb_sum = [0.0f32; 3];
    let mut fb_w = 0.0f32;
    for sy in (2..h - 2).step_by(2) {
        for sx in (2..w - 2).step_by(2) {
            let c = px_srgb(sx, sy);
            let l = rgb_luma(c);
            let ch = c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2]);
            let sw = (1.0 - smoothstep(0.76, 0.90, l)) * smoothstep(0.14, 0.28, l);
            if sw <= 0.01 {
                continue;
            }
            fb_sum[0] += c[0] * sw;
            fb_sum[1] += c[1] * sw;
            fb_sum[2] += c[2] * sw;
            fb_w += sw;
            if ch > 0.05 {
                let cw = sw * ch * ch;
                hue_sum[0] += c[0] * cw;
                hue_sum[1] += c[1] * cw;
                hue_sum[2] += c[2] * cw;
                w_sum += cw;
            }
        }
    }
    let morandi = if w_sum > 1e-4 {
        tune_gallery_morandi_rgb([hue_sum[0] / w_sum, hue_sum[1] / w_sum, hue_sum[2] / w_sum])
    } else if fb_w > 1e-2 {
        tune_gallery_morandi_rgb([fb_sum[0] / fb_w, fb_sum[1] / fb_w, fb_sum[2] / fb_w])
    } else {
        neutral
    };
    (landscape_conf, portrait_conf, morandi)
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
            let mut chroma_sum = 0.0f32;
            let mut cnt = 0usize;
            for yy in y0..=y1 {
                let row = yy * w;
                for xx in x0..=x1 {
                    let c = srgb[row + xx];
                    let l = srgb_luma[row + xx];
                    min_l = min_l.min(l);
                    max_l = max_l.max(l);
                    chroma_sum += c[0].max(c[1]).max(c[2]) - c[0].min(c[1]).min(c[2]);
                    if grad[row + xx] > 0.22 {
                        hi_grad += 1;
                    }
                    cnt += 1;
                }
            }
            let range = max_l - min_l;
            let inv_c = 1.0 / cnt.max(1) as f32;
            let density = hi_grad as f32 * inv_c;
            let mean_chroma = chroma_sum * inv_c;
            // Real Parental Advisory corner stickers are achromatic black-and-white
            // boxes, never colorful foliage/sunlight gaps.
            let achromatic = 1.0 - smoothstep(0.08, 0.18, mean_chroma);
            sticker[y * w + x] =
                smoothstep(0.48, 0.72, range) * smoothstep(0.20, 0.44, density) * achromatic;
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
            // Require genuinely smooth/calm surrounding backdrop (e.g. uniform sky around
            // a Parental Advisory box), never textured foliage canopy + sky gaps.
            let calm_neighbor = |idx: usize| {
                local_clutter[idx] < 0.15 && row_tex_detail[idx] < 0.16 && row_sticker[idx] < 0.05
            };
            let above = (0..run_start).rev().take(4).find(|&idx| calm_neighbor(idx));
            let below = (run_end..EXT_FIELD_H).take(4).find(|&idx| calm_neighbor(idx));
            let coherent_surround = match (above, below) {
                (Some(a), Some(b)) => {
                    rgb_dist(
                        linear_to_srgb_rgb(edge_rgb[a]),
                        linear_to_srgb_rgb(edge_rgb[b]),
                    ) < 0.18
                }
                (Some(a), None) => run_end >= EXT_FIELD_H - 2 && row_tex_detail[a] < 0.12,
                (None, Some(b)) => run_start <= 2 && row_tex_detail[b] < 0.12,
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

    // 8. White / Off-White Paper Dark-Gallery Atmosphere (`minor`, `Age of the Exhibitionist`,
    //    `brand new eyes`, `RIOT!`). Chromatic solid & sky covers (`brat`, `honeybee`) stay
    //    100% pure untouched original color seamless.
    let morandi_base_srgb = extract_subject_morandi_atmosphere(&srgb, &sticker, w, h);
    let white_paper_conf = smoothstep(0.75, 0.87, dom_perim_luma)
        * (1.0 - smoothstep(0.07, 0.16, dom_perim_chroma))
        * smoothstep(0.38, 0.62, uniform_backdrop_conf);
    let white_margin_depth = if white_paper_conf > 0.15 {
        measure_white_margin_depth(&srgb, &grad, w, h, col_edge, dom_perim_srgb)
    } else {
        0.0
    };

    if white_paper_conf > 0.001 {
        for r in 0..EXT_FIELD_H {
            let row_off = r * EXT_FIELD_W;
            let yf = r as f32 / (EXT_FIELD_H - 1) as f32;
            let v_scale = 1.07 - 0.18 * yf;
            let morandi_row_srgb = [
                (morandi_base_srgb[0] * v_scale).clamp(0.18, 0.44),
                (morandi_base_srgb[1] * v_scale).clamp(0.18, 0.44),
                (morandi_base_srgb[2] * v_scale).clamp(0.18, 0.44),
            ];
            let morandi_row_lin = srgb_to_linear_rgb(morandi_row_srgb);
            for u in 0..EXT_FIELD_W {
                let ut = u as f32 / (EXT_FIELD_W - 1) as f32;
                let dx = ut - 0.24;
                let dy = yf - 0.30;
                let rad_glow = 1.0 + 0.05 * (-(dx * dx * 2.0 + dy * dy * 2.4)).exp() - 0.06 * ut;
                let m_srgb = [
                    (morandi_row_srgb[0] * rad_glow).clamp(0.18, 0.44),
                    (morandi_row_srgb[1] * rad_glow).clamp(0.18, 0.44),
                    (morandi_row_srgb[2] * rad_glow).clamp(0.18, 0.44),
                ];
                let m_lin = srgb_to_linear_rgb(m_srgb);
                let ramp = if white_paper_conf > 0.45 {
                    1.0
                } else {
                    smoothstep(0.04, 0.36, ut)
                };
                let cur = field_rgb[row_off + u];
                field_rgb[row_off + u] =
                    lerp_rgb(cur, m_lin, (white_paper_conf * ramp).clamp(0.0, 1.0));
            }
            let cur_l = [left_edge_rgb[r][0], left_edge_rgb[r][1], left_edge_rgb[r][2]];
            let blended = lerp_rgb(cur_l, morandi_row_lin, white_paper_conf);
            left_edge_rgb[r] = [blended[0], blended[1], blended[2], 1.0];
        }
    }

    let (right_luma_srgb, right_ambient_rgb) = measure_field_luma_rgb_srgb(&field_rgb, 10, 59, 10, 54);
    let (top_right_luma_srgb, _) = measure_field_luma_rgb_srgb(&field_rgb, 28, 64, 0, 10);

    let mut field = Vec::with_capacity(EXT_FIELD_W * EXT_FIELD_H);
    for r in 0..EXT_FIELD_H {
        let conf = (1.0 - fg_outlier[r]).clamp(0.0, 1.0);
        let row_off = r * EXT_FIELD_W;
        for u in 0..EXT_FIELD_W {
            let c = field_rgb[row_off + u];
            field.push([c[0], c[1], c[2], conf]);
        }
    }

    // 9. Unified Row-Invariant Cinema Seam LUT (`[sticker_mask, feather_w, 0.0, dof_mix]`):
    //    - `sticker_mask` (x): `1.0` strictly on verified top/bottom corner achromatic badges
    //      on smooth sky (`honeybee`), `0.0` everywhere else.
    //    - `feather_w` (y): tight `0.028` on verified corner stickers (vertically smoothed so
    //      no 1-row geometric notch ever forms!), smooth uniform cinema width (`0.075..0.125`,
    //      or wide flat C2 `0.135..0.185` on W2 Morandi white paper covers) everywhere else.
    //    - `dof_mix` (w): smooth macro progressive lens-DoF strength (`0.18..0.62`, suppressed
    //      on stickers and W2 white paper).
    let mut seam_lut = [[0.0f32; 4]; EXT_FIELD_H];
    let white_feather_base = if white_paper_conf > 0.25 {
        (white_margin_depth * 0.72).clamp(0.165, 0.215) * white_paper_conf
    } else {
        0.0
    };
    let mut max_fg = 0.0f32;
    let mut mean_tex = 0.0f32;
    let mut non_sticker_cnt = 0.0f32;
    let mut any_sticker = false;
    for r in 0..EXT_FIELD_H {
        if sticker_repaired[r] {
            any_sticker = true;
        } else {
            max_fg = max_fg.max(fg_outlier[r]);
            mean_tex += row_tex_detail[r];
            non_sticker_cnt += 1.0;
        }
    }
    mean_tex /= non_sticker_cnt.max(1.0);
    let scene_activity = smoothstep(0.08, 0.52, mean_tex).max(smoothstep(0.28, 0.72, max_fg));
    let uniform_seam_fw = (0.075 + 0.050 * scene_activity)
        .max(white_feather_base)
        .clamp(0.065, 0.215);
    let macro_dof_mix = ((0.18 + 0.44 * scene_activity) * (1.0 - white_paper_conf * 0.90))
        .clamp(0.0, 0.64);

    for r in 0..EXT_FIELD_H {
        if sticker_repaired[r] {
            seam_lut[r] = [1.0, 0.028f32.max(white_feather_base), 0.0, 0.0];
        } else {
            seam_lut[r] = [0.0, uniform_seam_fw.clamp(0.028, 0.215), 0.0, macro_dof_mix];
        }
    }
    if any_sticker {
        for _ in 0..2 {
            let prev = seam_lut;
            for r in 0..EXT_FIELD_H {
                let up = prev[r.saturating_sub(1)];
                let dn = prev[(r + 1).min(EXT_FIELD_H - 1)];
                seam_lut[r][1] = 0.20 * up[1] + 0.60 * prev[r][1] + 0.20 * dn[1];
                seam_lut[r][3] = 0.20 * up[3] + 0.60 * prev[r][3] + 0.20 * dn[3];
            }
        }
    }

    // Drift allowance: zero on pure black or flat solid-color backdrops, subtle living
    // motion on chromatic/Morandi/textured atmospheric static covers.
    let (mean_srgb_c, tonal_spread, mean_chroma) = measure_field_richness(&field_rgb);
    let not_pure_black = smoothstep(0.03, 0.14, rgb_luma(mean_srgb_c));
    let richness = (smoothstep(0.02, 0.16, tonal_spread) * 0.70
        + smoothstep(0.05, 0.25, mean_chroma) * smoothstep(0.015, 0.08, tonal_spread) * 0.45)
        .clamp(0.0, 1.0);
    let drift_allowance = (not_pure_black * richness.max(white_paper_conf * 0.22)).clamp(0.0, 1.0);

    let grain_backdrop_gate = smoothstep(0.04, 0.14, right_luma_srgb)
        * (1.0 - smoothstep(0.90, 0.97, right_luma_srgb));
    let (raw_bot_luma, raw_bot_amb) = estimate_vertical_bottom_stage(&srgb, w, h, edge_inset_x);
    let bot_c = raw_bot_amb[0].max(raw_bot_amb[1]).max(raw_bot_amb[2])
        - raw_bot_amb[0].min(raw_bot_amb[1]).min(raw_bot_amb[2]);
    let bot_white_conf =
        smoothstep(0.76, 0.88, raw_bot_luma) * (1.0 - smoothstep(0.07, 0.16, bot_c));
    let portrait_white_paper_conf = white_paper_conf.max(bot_white_conf);
    let bottom_field_ambient_rgb =
        lerp_rgb(raw_bot_amb, morandi_base_srgb, portrait_white_paper_conf);
    let bottom_field_luma_srgb = rgb_luma(bottom_field_ambient_rgb).clamp(0.0, 1.0);

    ExtensionAnalysis {
        cut_x,
        field,
        left_edge_rgb,
        seam_lut,
        metrics: ExtensionMetrics {
            edge_inset_x,
            right_luma_srgb,
            right_ambient_rgb,
            top_right_luma_srgb,
            portrait_top_right_luma_srgb: grid.portrait_top_right_luma_srgb,
            bottom_field_luma_srgb,
            bottom_field_ambient_rgb,
            grain_strength: (grid.grain_strength * grain_backdrop_gate).clamp(0.0, 1.0),
            drift_allowance,
            uniform_seam_fw,
            white_paper_conf,
            portrait_white_paper_conf,
            morandi_rgb: morandi_base_srgb,
        },
    }
}

/// Estimates lower-half lyrics background luminance & ambient RGB for Portrait
/// Vertical Optical Extension, mirroring `ps_ext_field_gpu_v`'s 8-tap bottom
/// medoid, corner agreement, and gated dark-void consensus.
fn estimate_vertical_bottom_stage(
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

fn measure_field_luma_rgb_srgb(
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

pub fn analyze_extension(img: &RgbaImage) -> ExtensionAnalysis {
    let grid = ExtensionWorkingGrid::from_rgba(img);
    analyze_extension_from_grid(&grid, 1.0)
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
            right_ambient_rgb: lerp_rgb(ma.right_ambient_rgb, mb.right_ambient_rgb, t),
            top_right_luma_srgb: lerp(ma.top_right_luma_srgb, mb.top_right_luma_srgb),
            portrait_top_right_luma_srgb: lerp(
                ma.portrait_top_right_luma_srgb,
                mb.portrait_top_right_luma_srgb,
            ),
            bottom_field_luma_srgb: lerp(ma.bottom_field_luma_srgb, mb.bottom_field_luma_srgb),
            bottom_field_ambient_rgb: lerp_rgb(
                ma.bottom_field_ambient_rgb,
                mb.bottom_field_ambient_rgb,
                t,
            ),
            grain_strength: lerp(ma.grain_strength, mb.grain_strength),
            drift_allowance: lerp(ma.drift_allowance, mb.drift_allowance),
            uniform_seam_fw: lerp(ma.uniform_seam_fw, mb.uniform_seam_fw),
            white_paper_conf: lerp(ma.white_paper_conf, mb.white_paper_conf),
            portrait_white_paper_conf: lerp(
                ma.portrait_white_paper_conf,
                mb.portrait_white_paper_conf,
            ),
            morandi_rgb: lerp_rgb(ma.morandi_rgb, mb.morandi_rgb, t),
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
                ext.seam_lut[row][0] > 0.5,
                "badge row sticker_mask not set: {}",
                ext.seam_lut[row][0]
            );
            assert!(
                ext.seam_lut[row][1] < 0.04,
                "badge row feather too wide: {}",
                ext.seam_lut[row][1]
            );
        }
        // Bright chromatic sky stays 100% seamless & luminous (zero darkening curtain!).
        assert!(
            ext.metrics.right_luma_srgb > 0.62,
            "bright sky should stay luminous without artificial darkening wall: {}",
            ext.metrics.right_luma_srgb
        );
        let far_sky = ext.field[4 * EXT_FIELD_W + 48];
        assert!(far_sky[2] > far_sky[1] && far_sky[1] > far_sky[0], "sky hue lost: {far_sky:?}");
    }

    #[test]
    fn solid_neon_brat_green_is_pixel_exact_seamless_without_darkening_wall() {
        let img = make_img(128, 128, |x, y| {
            // Centered blurred black text ("brat") on pure #8ACE00 neon lime green.
            if (40..88).contains(&x) && (52..76).contains(&y) {
                [12, 18, 4, 255]
            } else {
                [138, 206, 0, 255]
            }
        });
        let ext = analyze_extension(&img);
        let target_srgb = [138.0 / 255.0, 206.0 / 255.0, 0.0];
        for row in [4, 32, 60] {
            for u in [0, 16, 48, 63] {
                let c = linear_to_srgb_rgb([
                    ext.field[row * EXT_FIELD_W + u][0],
                    ext.field[row * EXT_FIELD_W + u][1],
                    ext.field[row * EXT_FIELD_W + u][2],
                ]);
                assert!(
                    rgb_dist(c, target_srgb) < 0.02,
                    "solid brat green darkened or shifted at row={row} u={u}: got={c:?} expected={target_srgb:?}"
                );
            }
        }
        assert!(ext.metrics.right_luma_srgb > 0.66);
        assert!(ext.metrics.drift_allowance < 0.05);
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
        // Seam LUT stays row-invariant (zero jagged per-row black-hole chewing) while
        // widening the smooth macro cinema feather & DoF cleanly.
        let fw_top = ext.seam_lut[10][1];
        let fw_bot = ext.seam_lut[44][1];
        assert!(
            (fw_top - fw_bot).abs() < 0.002 && fw_bot >= 0.095,
            "seam feather should be row-invariant and smooth: top={fw_top} bot={fw_bot}"
        );
        assert!(
            ext.seam_lut[44][0] < 0.01,
            "foreground glove must not be tagged as a corner sticker: {}",
            ext.seam_lut[44][0]
        );
    }

    #[test]
    fn pure_white_studio_uses_curated_morandi_gallery_atmosphere() {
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
            let s = linear_to_srgb_rgb([c[0], c[1], c[2]]);
            let l = rgb_luma(s);
            let chroma = s[0].max(s[1]).max(s[2]) - s[0].min(s[1]).min(s[2]);
            assert!(
                (0.24..=0.42).contains(&l) && chroma <= 0.08,
                "white studio right wing should land in deep reference Morandi band at row {row}: luma={l} chroma={chroma} srgb={s:?}"
            );
        }
        assert!(ext.metrics.white_paper_conf > 0.85);
        assert!(ext.metrics.portrait_white_paper_conf > 0.85);
        assert!((0.22..=0.36).contains(&ext.metrics.right_luma_srgb));
        assert!(ext.metrics.portrait_top_right_luma_srgb > 0.88);
        assert!(ext.metrics.grain_strength < 0.08);
    }

    #[test]
    fn canopy_sky_gaps_do_not_false_trigger_sticker_notch() {
        // Simulates Don't Delete the Kisses: dark green tree foliage with bright sunlit sky
        // gaps along the upper-right edge — must NOT false-trigger corner sticker repair.
        let mut seed = 0x9988_7766u32;
        let img = make_img(128, 128, |x, y| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let n = (seed >> 24) as u8;
            if y < 28 && x > 86 {
                if n > 190 {
                    [235, 242, 250, 255]
                } else {
                    [18, 28, 16, 255]
                }
            } else {
                [22 + (n % 24), 28 + (n % 28), 18 + (n % 16), 255]
            }
        });
        let ext = analyze_extension(&img);
        let fw_min = ext.seam_lut.iter().map(|r| r[1]).fold(f32::MAX, f32::min);
        let fw_max = ext.seam_lut.iter().map(|r| r[1]).fold(0.0f32, f32::max);
        assert!(
            fw_max - fw_min < 0.015,
            "tree canopy sky gaps caused discontinuous seam notch: min={fw_min} max={fw_max}"
        );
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
    fn extreme_split_polarity_preserves_top_black_and_bottom_white_seam() {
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
    fn uniform_white_studio_with_hair_and_text_at_edge_uses_morandi_gallery() {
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
        assert!(ext.metrics.white_paper_conf > 0.65);
        for row in 10..56 {
            let c = ext.field[row * EXT_FIELD_W + 48];
            let l = srgb_luma_of_linear([c[0], c[1], c[2]]);
            assert!(
                (0.20..=0.40).contains(&l),
                "white studio right field outside deep Morandi band at row {row}: luma={l} rgb={c:?}"
            );
            assert!(
                ext.seam_lut[row][1] >= 0.085,
                "white studio feather too abrupt at row {row}: {}",
                ext.seam_lut[row][1]
            );
        }
        assert!((0.22..=0.38).contains(&ext.metrics.right_luma_srgb));
    }

    #[test]
    fn cropped_glove_keeps_u0_dark_and_row_invariant_seam() {
        // 1. Cropped white glove on pure black night sky: u=0 must NOT extrude white smoke,
        //    and seam_lut stays row-invariant (zero jagged bite across glove/wheel).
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
        assert!(
            (ext_g.seam_lut[10][1] - ext_g.seam_lut[40][1]).abs() < 0.002,
            "seam feather jumped across glove rows: top={:?} mid={:?}",
            ext_g.seam_lut[10],
            ext_g.seam_lut[40]
        );
        assert!(ext_g.seam_lut[40][1] >= 0.095, "cinema feather too narrow: {:?}", ext_g.seam_lut[40]);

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
        assert!(ext_d.seam_lut[50][1] >= 0.085, "textured desert feather too narrow: {:?}", ext_d.seam_lut[50]);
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
