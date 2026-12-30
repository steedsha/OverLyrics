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

/// Compact upload payload containing only the seam LUT and metrics actually
/// consumed by the v4 GPU compositor (~1.1 KiB inline vs 65.5 KiB full field).
#[derive(Clone, Copy, Debug)]
pub struct ExtensionUpload {
    pub seam_lut: [[f32; 4]; EXT_FIELD_H],
    pub metrics: ExtensionMetrics,
}

impl ExtensionAnalysis {
    #[inline]
    pub fn to_upload(&self) -> ExtensionUpload {
        ExtensionUpload {
            seam_lut: self.seam_lut,
            metrics: self.metrics,
        }
    }
}

#[derive(Clone, Debug)]
pub struct ExtensionAnalysis {
    pub cut_x: f32,
    pub field: Vec<[f32; 4]>,
    pub seam_lut: [[f32; 4]; EXT_FIELD_H],
    pub metrics: ExtensionMetrics,
}

impl Default for ExtensionAnalysis {
    fn default() -> Self {
        Self {
            cut_x: 1.0,
            field: vec![[0.0; 4]; EXT_FIELD_W * EXT_FIELD_H],
            seam_lut: [[0.0, 0.026, 0.0, 0.0]; EXT_FIELD_H],
            metrics: ExtensionMetrics::default(),
        }
    }
}


mod color;
pub(super) use color::srgb_u8_to_linear;
mod grid;
mod morandi;
mod perimeter;

use color::{
    lerp_rgb, linear_to_srgb_rgb, rgb_dist, rgb_luma, smoothstep, srgb_luma_of_linear,
    srgb_to_linear_rgb,
};
pub use grid::{compute_visible_cut_x, quantize_cut_x};
pub use morandi::analyze_morandi_from_rgba;
use morandi::extract_subject_morandi_atmosphere;
use perimeter::{
    analyze_perimeter_backdrop, detect_straight_border_inset, estimate_vertical_bottom_stage,
    measure_field_luma_rgb_srgb, measure_field_richness, measure_white_margin_depth,
};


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

    // 2. Extract symmetric left-edge profile + cleanliness (for left-right background continuity checks).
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



pub fn analyze_extension(img: &RgbaImage) -> ExtensionAnalysis {
    let grid = ExtensionWorkingGrid::from_rgba(img);
    analyze_extension_from_grid(&grid, 1.0)
}


#[cfg(test)]
mod tests;
