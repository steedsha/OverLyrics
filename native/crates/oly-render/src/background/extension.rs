//! Content-aware right/left cover edge analyzer and stratified 2D extension field
//! builder for landscape Extended Fusion (`shaders/fusion.hlsl`).
//!
//! Pure Rust, zero Win32/D3D11 dependencies, fully unit-testable.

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
            right_ink_rgb: [0.10, 0.10, 0.12],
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
            seam_lut: [[0.0, 0.032, 0.0, 0.0]; EXT_FIELD_H],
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

/// Measures analog photographic grain inside flat low-macro-gradient background
/// tiles directly at native pixel pitch so high-res covers don't lose fine grain
/// to downsampling.
fn measure_film_grain(img: &RgbaImage) -> f32 {
    let w = img.width as usize;
    let h = img.height as usize;
    if w < 16 || h < 16 || img.pixels.len() < w * h * 4 {
        return 0.0;
    }

    // Sample up to four 48×48 native-pitch patches around the outer corners/edges
    // where real background texture lives.
    let patch_w = w.min(48);
    let patch_h = h.min(48);
    let origins = [
        (0usize, 0usize),
        (w.saturating_sub(patch_w), 0),
        (0, h.saturating_sub(patch_h)),
        (w.saturating_sub(patch_w), h.saturating_sub(patch_h)),
    ];

    let mut tile_mads = Vec::with_capacity(64);
    let mut luma_buf = vec![0.0f32; patch_w * patch_h];
    let mut smooth_buf = vec![0.0f32; patch_w * patch_h];

    for (ox, oy) in origins {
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
        // 3×3 box smooth isolates macro structure from high-frequency film grain.
        for py in 0..patch_h {
            let y0 = py.saturating_sub(1);
            let y1 = (py + 1).min(patch_h - 1);
            for px in 0..patch_w {
                let x0 = px.saturating_sub(1);
                let x1 = (px + 1).min(patch_w - 1);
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
        let mut ty = 2;
        while ty + tile + 2 <= patch_h {
            let mut tx = 2;
            while tx + tile + 2 <= patch_w {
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
                // Only count genuinely smooth background tiles (not pure black clipped or pure white clipped).
                if macro_grad < 0.032 && mean_l > 0.03 && mean_l < 0.965 {
                    residuals.sort_by(|a, b| a.total_cmp(b));
                    tile_mads.push(residuals[32]);
                }
                tx += tile;
            }
            ty += tile;
        }
    }

    if tile_mads.is_empty() {
        return 0.0;
    }
    tile_mads.sort_by(|a, b| a.total_cmp(b));
    let median_mad = tile_mads[tile_mads.len() / 2];
    smoothstep(0.0035, 0.022, median_mad)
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

    // Precompute per-pixel gradient magnitude & 5x5 bimodal sticker probability in sRGB.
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

    // Extract per-row right-edge background color, clutter score, and sticker score.
    let x_edge = (cut_x - edge_inset_x).clamp(0.05, 0.995);
    let col_edge = ((x_edge * (w - 1) as f32).round() as usize).clamp(2, w - 1);
    let band_w = ((0.14 * w as f32).round() as usize).clamp(4, col_edge);
    let col_start = col_edge.saturating_sub(band_w);
    let outer_start = col_edge.saturating_sub((band_w / 2).max(2));

    let mut edge_rgb = [[0.0f32; 3]; EXT_FIELD_H];
    let mut clutter = [0.0f32; EXT_FIELD_H];
    let mut row_sticker = [0.0f32; EXT_FIELD_H];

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
        clutter[r] = (smoothstep(0.055, 0.25, mean_grad) * 0.55
            + smoothstep(0.05, 0.22, spread) * 0.45
            + smoothstep(0.10, 0.34, h_disc) * 0.25)
            .clamp(0.0, 1.0);
    }

    // Localized sticker band repair: narrow vertical runs (<= 22% height) carrying
    // high-contrast sticker energy surrounded by clean background rows are repaired
    // to the surrounding clean sky/backdrop color and marked low-clutter.
    let max_sticker_span = ((EXT_FIELD_H as f32) * 0.22).round() as usize;
    let mut r = 0usize;
    while r < EXT_FIELD_H {
        let is_sticker_row = row_sticker[r] > 0.14 || (row_sticker[r] > 0.05 && clutter[r] > 0.30);
        if !is_sticker_row {
            r += 1;
            continue;
        }
        let run_start = r;
        while r < EXT_FIELD_H
            && (row_sticker[r] > 0.10 || (row_sticker[r] > 0.03 && clutter[r] > 0.25))
        {
            r += 1;
        }
        let run_end = r;
        let run_len = run_end - run_start;
        if run_len <= max_sticker_span {
            let above = (0..run_start)
                .rev()
                .take(4)
                .find(|&idx| clutter[idx] < 0.22 && row_sticker[idx] < 0.05);
            let below = (run_end..EXT_FIELD_H)
                .take(4)
                .find(|&idx| clutter[idx] < 0.22 && row_sticker[idx] < 0.05);
            if above.is_some() || below.is_some() {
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
                    clutter[row_i] = (clutter[row_i] * 0.12).min(0.10);
                }
            }
        }
    }

    // Light clutter smoothing without raising clean rows above sharp horizons.
    let raw_clutter = clutter;
    for r in 0..EXT_FIELD_H {
        let up = raw_clutter[r.saturating_sub(1)];
        let dn = raw_clutter[(r + 1).min(EXT_FIELD_H - 1)];
        if raw_clutter[r] < 0.18 {
            clutter[r] = raw_clutter[r];
        } else {
            clutter[r] = (0.20 * up + 0.60 * raw_clutter[r] + 0.20 * dn).clamp(0.0, 1.0);
        }
    }

    // Build far-right ambient anchor per row with one-way clean->cluttered vertical diffusion.
    let mut anchor_rgb = edge_rgb;
    let amb_start = ((x_edge - 0.35).max(0.45) * (w - 1) as f32).round() as usize;
    let amb_start = amb_start.min(col_start);
    for r in 0..EXT_FIELD_H {
        if clutter[r] < 0.25 {
            continue;
        }
        let y0 = (r * h) / EXT_FIELD_H;
        let y1 = (((r + 1) * h) / EXT_FIELD_H).max(y0 + 1).min(h);
        let mut w_sum = 0.0f32;
        let mut c_sum = [0.0f32; 3];
        for y in y0..y1 {
            let row = y * w;
            for x in amb_start..=col_edge {
                let idx = row + x;
                let g = grad[idx];
                let l = srgb_luma[idx];
                // Suppress sharp bright foreground highlights (gloves, chrome) in cluttered bands.
                let highlight_damp = 1.0 - 0.72 * smoothstep(0.55, 0.90, l);
                let weight = (-9.0 * g).exp() * (1.0 - 0.95 * sticker[idx]) * highlight_damp;
                let lin = grid.linear_rgb[idx];
                c_sum[0] += lin[0] * weight;
                c_sum[1] += lin[1] * weight;
                c_sum[2] += lin[2] * weight;
                w_sum += weight;
            }
        }
        if w_sum > 1e-4 {
            let amb = [c_sum[0] / w_sum, c_sum[1] / w_sum, c_sum[2] / w_sum];
            anchor_rgb[r] = lerp_rgb(edge_rgb[r], amb, smoothstep(0.25, 0.70, clutter[r]));
        }
    }

    // One-way diffusion: clean rows diffuse gently into cluttered neighbors;
    // clean rows themselves stay locked (zero upward bleed into dark skies).
    for _ in 0..12 {
        let prev = anchor_rgb;
        for r in 0..EXT_FIELD_H {
            if clutter[r] < 0.25 {
                continue;
            }
            let mut sum = [prev[r][0] * 0.55, prev[r][1] * 0.55, prev[r][2] * 0.55];
            let mut w_tot = 0.55f32;
            if r > 0 {
                let wn = 0.225 * (1.0 - 0.55 * clutter[r - 1]);
                for ch in 0..3 {
                    sum[ch] += prev[r - 1][ch] * wn;
                }
                w_tot += wn;
            }
            if r + 1 < EXT_FIELD_H {
                let wn = 0.225 * (1.0 - 0.55 * clutter[r + 1]);
                for ch in 0..3 {
                    sum[ch] += prev[r + 1][ch] * wn;
                }
                w_tot += wn;
            }
            anchor_rgb[r] = [sum[0] / w_tot, sum[1] / w_tot, sum[2] / w_tot];
        }
    }

    // Populate 64x64 linear RGB extended field from u = 0..63.
    let mut field_rgb = vec![[0.0f32; 3]; EXT_FIELD_W * EXT_FIELD_H];
    for r in 0..EXT_FIELD_H {
        let cl = clutter[r];
        let row_off = r * EXT_FIELD_W;
        for u in 0..EXT_FIELD_W {
            let ut = u as f32 / (EXT_FIELD_W - 1) as f32;
            let relax = 1.0 - (-ut * (1.4 + 4.8 * cl)).exp();
            field_rgb[row_off + u] = lerp_rgb(edge_rgb[r], anchor_rgb[r], relax * cl);
        }
    }

    // Distance-progressive bilateral anisotropic vertical blur:
    // preserves horizons and locks clean skies against cluttered lower-band bleed.
    let mut blurred = field_rgb.clone();
    for u in 1..EXT_FIELD_W {
        let ut = u as f32 / (EXT_FIELD_W - 1) as f32;
        for r in 0..EXT_FIELD_H {
            let cl = clutter[r];
            let sigma_v = 0.55 + ut * (3.0 + 3.8 * cl);
            let rad = (sigma_v * 2.2).ceil() as isize;
            let center = field_rgb[r * EXT_FIELD_W + u];
            let center_srgb = linear_to_srgb_rgb(center);
            let inv_2s2 = 0.5 / (sigma_v * sigma_v).max(1e-4);
            let mut sum = [0.0f32; 3];
            let mut w_tot = 0.0f32;
            for dr in -rad..=rad {
                let nr = (r as isize + dr).clamp(0, (EXT_FIELD_H - 1) as isize) as usize;
                let nb = field_rgb[nr * EXT_FIELD_W + u];
                let mut w_g = (-(dr * dr) as f32 * inv_2s2).exp();
                // Clean-row barrier: never allow cluttered or sharply contrasting bands
                // to bleed across a horizon into a clean row.
                if cl < 0.22 {
                    let nb_srgb = linear_to_srgb_rgb(nb);
                    let diff = rgb_dist(center_srgb, nb_srgb);
                    let barrier = (-(diff * diff) / (2.0 * 0.11 * 0.11)).exp();
                    let clutter_block = if clutter[nr] > 0.30 { 0.05 } else { 1.0 };
                    w_g *= barrier * clutter_block;
                }
                for ch in 0..3 {
                    sum[ch] += nb[ch] * w_g;
                }
                w_tot += w_g;
            }
            if w_tot > 1e-6 {
                blurred[r * EXT_FIELD_W + u] = [sum[0] / w_tot, sum[1] / w_tot, sum[2] / w_tot];
            }
        }
    }

    // Gentle horizontal smoothing for u >= 2 (u = 0 stays exact edge_rgb).
    field_rgb = blurred.clone();
    for r in 0..EXT_FIELD_H {
        let row_off = r * EXT_FIELD_W;
        for u in 1..EXT_FIELD_W {
            let ut = u as f32 / (EXT_FIELD_W - 1) as f32;
            let rad = ((ut * 5.0).round() as isize).clamp(1, 5);
            let mut sum = [0.0f32; 3];
            let mut w_tot = 0.0f32;
            for du in -rad..=rad {
                let nu = (u as isize + du).clamp(0, (EXT_FIELD_W - 1) as isize) as usize;
                let w_g = (-(du * du) as f32 / (2.0 * (rad as f32 * 0.55).max(0.6).powi(2))).exp();
                let c = blurred[row_off + nu];
                for ch in 0..3 {
                    sum[ch] += c[ch] * w_g;
                }
                w_tot += w_g;
            }
            field_rgb[row_off + u] = [sum[0] / w_tot, sum[1] / w_tot, sum[2] / w_tot];
        }
    }

    // Measure raw lyrics-zone sRGB luma to choose uniform ink polarity and apply
    // seam-free mid-grey dead-zone / extreme split-polarity safety guards.
    let raw_right_luma = measure_field_luma_srgb(&field_rgb, 10, 59, 10, 54);
    let light_bg = raw_right_luma > 0.52;
    let in_mid_grey = (0.45..=0.55).contains(&raw_right_luma);
    let mid_nudge = if in_mid_grey {
        if light_bg { 1.09 } else { 0.91 }
    } else {
        1.0
    };

    for r in 0..EXT_FIELD_H {
        let row_off = r * EXT_FIELD_W;
        for u in 0..EXT_FIELD_W {
            let ut = u as f32 / (EXT_FIELD_W - 1) as f32;
            let mut c = field_rgb[row_off + u];
            if in_mid_grey {
                let m = 1.0 + (mid_nudge - 1.0) * smoothstep(0.12, 0.80, ut);
                c = [
                    (c[0] * m).clamp(0.0, 1.0),
                    (c[1] * m).clamp(0.0, 1.0),
                    (c[2] * m).clamp(0.0, 1.0),
                ];
            }
            let ramp = smoothstep(0.14, 0.85, ut);
            if ramp > 0.001 {
                let ls = srgb_luma_of_linear(c);
                if !light_bg && ls > 0.62 {
                    // Opposing bright band under white lyrics: compress gently far from seam.
                    let target_srgb = 0.56 + (ls - 0.56) * 0.14;
                    let blended_srgb = ls + (target_srgb - ls) * ramp;
                    let lin_scale = (srgb_to_linear(blended_srgb)
                        / srgb_to_linear(ls).max(1e-4))
                    .clamp(0.0, 1.0);
                    c = [c[0] * lin_scale, c[1] * lin_scale, c[2] * lin_scale];
                } else if light_bg && ls < 0.36 {
                    // Opposing dark band under dark-ink lyrics: gently lift far from seam.
                    let target_srgb = 0.42;
                    let blended_srgb = ls + (target_srgb - ls) * ramp;
                    let add_lin = (srgb_to_linear(blended_srgb) - rgb_luma(c)).max(0.0);
                    c = [
                        (c[0] + add_lin).clamp(0.0, 1.0),
                        (c[1] + add_lin).clamp(0.0, 1.0),
                        (c[2] + add_lin).clamp(0.0, 1.0),
                    ];
                }
            }
            field_rgb[row_off + u] = c;
        }
    }

    let right_luma_srgb = measure_field_luma_srgb(&field_rgb, 10, 59, 10, 54);
    let top_right_luma_srgb = measure_field_luma_srgb(&field_rgb, 28, 64, 0, 9);

    // Pack RGBA32F field (alpha = local clean-background confidence).
    let mut field = Vec::with_capacity(EXT_FIELD_W * EXT_FIELD_H);
    for r in 0..EXT_FIELD_H {
        let conf = (1.0 - clutter[r]).clamp(0.0, 1.0);
        let row_off = r * EXT_FIELD_W;
        for u in 0..EXT_FIELD_W {
            let c = field_rgb[row_off + u];
            field.push([c[0], c[1], c[2], conf]);
        }
    }

    // Symmetric left-edge profile for Centered Extended wings.
    let left_col = ((left_inset_x * (w - 1) as f32).round() as usize).clamp(0, w - 3);
    let left_band_end = (left_col + band_w).min(w - 1);
    let mut left_edge_rgb = [[0.0f32; 4]; EXT_FIELD_H];
    for r in 0..EXT_FIELD_H {
        let y0 = (r * h) / EXT_FIELD_H;
        let y1 = (((r + 1) * h) / EXT_FIELD_H).max(y0 + 1).min(h);
        let mut w_sum = 0.0f32;
        let mut c_sum = [0.0f32; 3];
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
            }
        }
        let rgb = if w_sum > 1e-4 {
            [c_sum[0] / w_sum, c_sum[1] / w_sum, c_sum[2] / w_sum]
        } else {
            grid.linear_rgb[y0 * w + left_col]
        };
        left_edge_rgb[r] = [rgb[0], rgb[1], rgb[2], 1.0];
    }

    // Per-row seam LUT: (clutter, feather_w, seam_end_bias, dof_mix).
    let mut seam_lut = [[0.0f32; 4]; EXT_FIELD_H];
    for r in 0..EXT_FIELD_H {
        let cl = clutter[r];
        let feather_w = 0.032 + 0.105 * smoothstep(0.15, 0.85, cl);
        let seam_end_bias = smoothstep(0.20, 0.65, cl);
        let dof_mix = smoothstep(0.18, 0.70, cl) * 0.85;
        seam_lut[r] = [cl, feather_w, seam_end_bias, dof_mix];
    }

    // Drift allowance: zero on pure black or pure white solid studio backdrops,
    // proportional to chromatic / tonal richness on atmospheric covers.
    let (mean_srgb_c, tonal_spread, mean_chroma) = measure_field_richness(&field_rgb);
    let not_pure_black = smoothstep(0.03, 0.14, rgb_luma(mean_srgb_c));
    let not_pure_white = 1.0
        - smoothstep(0.84, 0.94, rgb_luma(mean_srgb_c))
            * (1.0 - smoothstep(0.03, 0.12, mean_chroma));
    let richness = (smoothstep(0.02, 0.16, tonal_spread) * 0.65
        + smoothstep(0.05, 0.25, mean_chroma) * 0.55)
        .clamp(0.0, 1.0);
    let drift_allowance = (not_pure_black * not_pure_white * richness).clamp(0.0, 1.0);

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
            grain_strength: grid.grain_strength,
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
/// hue, clamped strictly to `sRGB luma <= 0.14` for crisp WCAG contrast on light stages.
fn compute_tinted_dark_ink(srgb: &[[f32; 3]]) -> [f32; 3] {
    let base = [0.095f32, 0.098, 0.112];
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
        base[0] * 0.85 + norm[0] * 0.14 * 0.15,
        base[1] * 0.85 + norm[1] * 0.14 * 0.15,
        base[2] * 0.85 + norm[2] * 0.14 * 0.15,
    ];
    let l = rgb_luma(tinted);
    if l > 0.14 {
        let s = 0.14 / l;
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
        assert!(ext.metrics.right_luma_srgb > 0.60);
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
            lower_bias_avg > 0.50,
            "lower seam_end_bias too low: {lower_bias_avg}"
        );
    }

    #[test]
    fn pure_white_studio_no_brown_bleed_and_light_polarity() {
        let img = make_img(128, 128, |x, y| {
            let dx = x as f32 - 64.0;
            let dy = y as f32 - 72.0;
            if dx * dx + dy * dy < 32.0 * 32.0 {
                [85, 58, 42, 255]
            } else {
                [246, 245, 243, 255]
            }
        });
        let ext = analyze_extension(&img);
        for row in 0..EXT_FIELD_H {
            let c = ext.field[row * EXT_FIELD_W + 50];
            assert!(
                c[0] > 0.85 && c[1] > 0.85 && c[2] > 0.85,
                "white studio polluted at row {row}: {c:?}"
            );
        }
        assert!(ext.metrics.right_luma_srgb > 0.88);
        assert!(ext.metrics.bottom_left_luma_srgb > 0.80);
        assert!(ext.metrics.bottom_left_contrast < 0.12);
        assert!(ext.metrics.drift_allowance < 0.10);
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
}
