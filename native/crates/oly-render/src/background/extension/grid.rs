use super::*;
use super::color::{srgb_luma_of_linear, srgb_to_linear};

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
pub(super) fn measure_film_grain(img: &RgbaImage) -> f32 {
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

pub(super) fn measure_region_luma(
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
