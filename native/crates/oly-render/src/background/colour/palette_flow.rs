use super::*;

/// Summary signals returned by [`blend_palette_flow`] for GPU tone-mapping
/// and Classic-mode bright-background lyric contrast protection.
#[derive(Clone, Copy, Debug)]
pub(super) struct PaletteFlowMetrics {
    pub mono_factor: f32,
    pub light_paper_mix: f32,
    pub stage_luma_srgb: f32,
    pub stage_ambient_rgb: [f32; 3],
}

/// Extracts 4 chroma-weighted Oklab palette stops from the 32x32 sample and
/// blends a multi-lobe organic gradient into `pixels` weighted by spatial
/// color variance (higher weight for minimalist / white-bordered covers).
pub(super) fn blend_palette_flow(pixels: &mut [u8], sample_rgba: &[u8]) -> PaletteFlowMetrics {
    let sn = SAMPLE_SIZE * SAMPLE_SIZE;
    let mut labs = Vec::with_capacity(sn);
    let mut base_weights = Vec::with_capacity(sn);
    let mut chromas = Vec::with_capacity(sn);
    let mut paper_vals = Vec::with_capacity(sn);
    let mut rgb_sum = [0.0f64; 3];
    let mut rgb_sq_sum = [0.0f64; 3];
    let mut inner_n = 0usize;
    let mut border_paper_sum = 0.0f64;
    let mut border_n = 0usize;
    let mut edge_paper_sum = [0.0f64; 4]; // top, bottom, left, right
    let mut edge_n = [0usize; 4];
    let mut core_paper_sum = 0.0f64;
    let mut core_dark_n = 0usize;
    let mut core_n = 0usize;

    for (pi, px) in sample_rgba.chunks_exact(4).enumerate() {
        let r = px[0] as f64 / 255.0;
        let g = px[1] as f64 / 255.0;
        let b = px[2] as f64 / 255.0;

        let lab = linear_to_oklab(
            srgb_u8_to_linear(px[0]),
            srgb_u8_to_linear(px[1]),
            srgb_u8_to_linear(px[2]),
        );
        let c = (lab[1] * lab[1] + lab[2] * lab[2]).sqrt();
        let pv = smoothstep_f64(0.70, 0.82, lab[0]) * (1.0 - smoothstep_f64(0.028, 0.062, c));
        labs.push(lab);
        chromas.push(c);
        paper_vals.push(pv);

        // Mild chroma weight (1.0 + 1.2 * c) preserves real area dominance, and
        // gently down-weighting the outermost ~10% ring keeps packaging borders
        // (e.g. Deluxe frames) from overshadowing the central artwork.
        let sx = pi % SAMPLE_SIZE;
        let sy = pi / SAMPLE_SIZE;
        if (4..SAMPLE_SIZE - 4).contains(&sx) && (4..SAMPLE_SIZE - 4).contains(&sy) {
            rgb_sum[0] += r;
            rgb_sum[1] += g;
            rgb_sum[2] += b;
            rgb_sq_sum[0] += r * r;
            rgb_sq_sum[1] += g * g;
            rgb_sq_sum[2] += b * b;
            inner_n += 1;
        } else {
            border_paper_sum += pv;
            border_n += 1;
        }
        if sy < 4 {
            edge_paper_sum[0] += pv;
            edge_n[0] += 1;
        }
        if sy >= SAMPLE_SIZE - 4 {
            edge_paper_sum[1] += pv;
            edge_n[1] += 1;
        }
        if sx < 4 {
            edge_paper_sum[2] += pv;
            edge_n[2] += 1;
        }
        if sx >= SAMPLE_SIZE - 4 {
            edge_paper_sum[3] += pv;
            edge_n[3] += 1;
        }
        if (8..SAMPLE_SIZE - 8).contains(&sx) && (8..SAMPLE_SIZE - 8).contains(&sy) {
            core_paper_sum += pv;
            if lab[0] < 0.25 {
                core_dark_n += 1;
            }
            core_n += 1;
        }
        let on_outer_border = sx < 3 || sx >= SAMPLE_SIZE - 3 || sy < 3 || sy >= SAMPLE_SIZE - 3;
        let spatial_w = if on_outer_border { 0.65 } else { 1.0 };
        base_weights.push((1.0 + 1.2 * c) * spatial_w);
    }

    // Detect white-bordered dark-void covers (e.g. Heroes & Villains):
    // ALL FOUR outer edges must be overwhelmingly paper AND the inner core must be
    // predominantly near-black (`core_dark_ratio > 0.42`, vs ~22% on Blonde). Gallery
    // white-mat covers with mid/bright portraits keep their dominant white-grey mat intact.
    let border_paper_ratio = border_paper_sum / border_n.max(1) as f64;
    let min_edge_paper = (0..4)
        .map(|k| edge_paper_sum[k] / edge_n[k].max(1) as f64)
        .fold(1.0f64, f64::min);
    let core_paper_ratio = core_paper_sum / core_n.max(1) as f64;
    let core_dark_ratio = core_dark_n as f64 / core_n.max(1) as f64;
    let white_frame_mix = smoothstep_f64(0.80, 0.94, border_paper_ratio)
        * smoothstep_f64(0.72, 0.90, min_edge_paper)
        * (1.0 - smoothstep_f64(0.18, 0.36, core_paper_ratio))
        * smoothstep_f64(0.42, 0.62, core_dark_ratio);

    let mut mask_weights = Vec::with_capacity(sn);
    let mut weights = Vec::with_capacity(sn);
    let mut mask_total = 0.0f64;
    for pi in 0..sn {
        let sx = pi % SAMPLE_SIZE;
        let sy = pi / SAMPLE_SIZE;
        let outside_core = !(8..SAMPLE_SIZE - 8).contains(&sx) || !(8..SAMPLE_SIZE - 8).contains(&sy);
        let mat_cut = if outside_core && paper_vals[pi] > 0.45 {
            white_frame_mix * paper_vals[pi]
        } else {
            0.0
        };
        let mw = (1.0 - 0.96 * mat_cut).max(0.04);
        mask_weights.push(mw);
        mask_total += mw;
        weights.push(base_weights[pi] * mw);
    }

    // Spatial RGB std on the inner 75% (4..28) so thick borders don't inflate std.
    let inf = inner_n.max(1) as f64;
    let var_r = (rgb_sq_sum[0] / inf - (rgb_sum[0] / inf).powi(2)).max(0.0);
    let var_g = (rgb_sq_sum[1] / inf - (rgb_sum[1] / inf).powi(2)).max(0.0);
    let var_b = (rgb_sq_sum[2] / inf - (rgb_sum[2] / inf).powi(2)).max(0.0);
    let spatial_std = ((var_r + var_g + var_b) / 3.0).sqrt();

    // Continuous black/white/bright-paper proportion on the effective (mat-masked) sample:
    // - Covers with lots of pure black smoothly mix deeper black into shadow/base lobes.
    // - Covers with lots of pure white OR warm cream/ivory paper walls smoothly mix calm
    //   charcoal-grey with wide Chiaroscuro depth so they never turn into flat olive-mud.
    let black_ratio: f64 = labs
        .iter()
        .zip(&chromas)
        .zip(&mask_weights)
        .filter(|&((lab, &c), _)| lab[0] < 0.18 && c < 0.035)
        .map(|(_, &mw)| mw)
        .sum::<f64>()
        / mask_total.max(1e-6);
    let white_ratio: f64 = labs
        .iter()
        .zip(&chromas)
        .zip(&mask_weights)
        .filter(|&((lab, &c), _)| lab[0] > 0.85 && c < 0.035)
        .map(|(_, &mw)| mw)
        .sum::<f64>()
        / mask_total.max(1e-6);
    let paper_ratio: f64 = paper_vals
        .iter()
        .zip(&mask_weights)
        .map(|(&pv, &mw)| pv * mw)
        .sum::<f64>()
        / mask_total.max(1e-6);
    let black_mix = ((black_ratio - 0.35) / 0.45).clamp(0.0, 1.0);
    // Any cover with >= 42–44% unmasked white/paper wall reads visually as a
    // white-dominant cover and transitions cleanly into the luminous high-key
    // silver-white fluid palette instead of murky brown/dark charcoal.
    let white_mix = smoothstep_f64(0.20, 0.44, white_ratio);
    let paper_mix = smoothstep_f64(0.20, 0.44, paper_ratio);

    // Weighted top-5% mean chroma (over unmasked content) gates pure B&W covers
    // while keeping white-bordered color accents intact.
    let mut masked_chromas: Vec<(f64, f64)> = chromas
        .iter()
        .copied()
        .zip(mask_weights.iter().copied())
        .collect();
    masked_chromas.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    let target_w = (mask_total * 0.05).max(1.0);
    let mut acc_w_c = 0.0;
    let mut acc_c_sum = 0.0;
    for (c, mw) in masked_chromas {
        let take = mw.min((target_w - acc_w_c).max(0.0));
        acc_c_sum += c * take;
        acc_w_c += take;
        if acc_w_c >= target_w {
            break;
        }
    }
    let c_top5 = acc_c_sum / acc_w_c.max(1e-6);
    let achromatic_scale = ((c_top5 - 0.015) / 0.025).clamp(0.0, 1.0);

    // Deterministic chroma-weighted k-means (k = 4): seed via farthest-point from weighted mean.
    // Weighting (da^2 + db^2) by CHROMA_W keeps small vivid subjects (e.g. denim blue,
    // blush pink, golden butterfly) from being swallowed by lightness splits of bright walls.
    const K: usize = 4;
    const CHROMA_W: f64 = 3.5;
    let w_total: f64 = weights.iter().sum();
    let mut centers = [[0.0f64; 3]; K];
    for (lab, &w) in labs.iter().zip(&weights) {
        centers[0][0] += lab[0] * w;
        centers[0][1] += lab[1] * w;
        centers[0][2] += lab[2] * w;
    }
    centers[0][0] /= w_total;
    centers[0][1] /= w_total;
    centers[0][2] /= w_total;

    for ci in 1..K {
        let mut best_idx = 0;
        let mut best_score = -1.0;
        for (idx, (&lab, &w)) in labs.iter().zip(&weights).enumerate() {
            let min_d2 = (0..ci)
                .map(|j| {
                    let dl = lab[0] - centers[j][0];
                    let da = lab[1] - centers[j][1];
                    let db = lab[2] - centers[j][2];
                    dl * dl + CHROMA_W * (da * da + db * db)
                })
                .fold(f64::INFINITY, f64::min);
            let score = min_d2 * w;
            if score > best_score {
                best_score = score;
                best_idx = idx;
            }
        }
        centers[ci] = labs[best_idx];
    }

    // Track final cluster assignments, pixel area fractions, and vertical centroids.
    let mut assign = vec![0usize; sn];
    for _ in 0..12 {
        let mut sums = [[0.0f64; 3]; K];
        let mut w_sums = [0.0f64; K];
        for (pi, (&lab, &w)) in labs.iter().zip(&weights).enumerate() {
            let mut best_c = 0;
            let mut best_d2 = f64::INFINITY;
            for (ci, c) in centers.iter().enumerate() {
                let dl = lab[0] - c[0];
                let da = lab[1] - c[1];
                let db = lab[2] - c[2];
                let d2 = dl * dl + CHROMA_W * (da * da + db * db);
                if d2 < best_d2 {
                    best_d2 = d2;
                    best_c = ci;
                }
            }
            assign[pi] = best_c;
            sums[best_c][0] += lab[0] * w;
            sums[best_c][1] += lab[1] * w;
            sums[best_c][2] += lab[2] * w;
            w_sums[best_c] += w;
        }
        for ci in 0..K {
            if w_sums[ci] > 0.0 {
                centers[ci][0] = sums[ci][0] / w_sums[ci];
                centers[ci][1] = sums[ci][1] / w_sums[ci];
                centers[ci][2] = sums[ci][2] / w_sums[ci];
            }
        }
    }

    let mut area_w_sums = [0.0f64; K];
    let mut y_sums = [0.0f64; K];
    for (pi, &ci) in assign.iter().enumerate() {
        let mw = mask_weights[pi];
        area_w_sums[ci] += mw;
        let py = (pi / SAMPLE_SIZE) as f64 + 0.5;
        y_sums[ci] += (py / SAMPLE_SIZE as f64) * mw;
    }

    #[derive(Clone, Copy)]
    struct ClusterInfo {
        lab: [f64; 3],
        area: f64,
        c: f64,
        cy: f64,
    }

    let infos: Vec<ClusterInfo> = (0..K)
        .map(|ci| {
            let area = area_w_sums[ci] / mask_total.max(1e-6);
            let lab = centers[ci];
            let c = (lab[1] * lab[1] + lab[2] * lab[2]).sqrt();
            let cy = if area_w_sums[ci] > 1e-6 {
                y_sums[ci] / area_w_sums[ci]
            } else {
                0.5
            };
            ClusterInfo { lab, area, c, cy }
        })
        .collect();

    // Explicit Primary / Secondary / Accent role separation:
    // 1. If the largest cluster covers >= 35% and is NOT an extreme pure black/white
    //    achromatic void, lock it as Primary so small bright accents (e.g. bubblegum
    //    pink or Deluxe frames) never hijack the main mood.
    // 2. If the largest cluster is a massive bright white/paper backdrop (>= 68%)
    //    and NO other cluster covers >= 15%, keep the paper backdrop as Primary so
    //    tiny 3-10% marks (e.g. Delta figures or small red lips) stay in Accent
    //    instead of hijacking the entire background into solid purple/maroon.
    // 3. Otherwise (pure black void, white backdrop with a substantial >= 15% subject,
    //    or balanced multi-color), rank by area^0.55 * (0.06 + c) with void penalty.
    let is_extreme_void = |cl: &ClusterInfo| (cl.lab[0] < 0.15 || cl.lab[0] > 0.88) && cl.c < 0.03;
    let is_bright_paper = |cl: &ClusterInfo| cl.lab[0] > 0.78 && cl.c < 0.045;

    let largest_idx = infos
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| a.area.partial_cmp(&b.area).unwrap_or(std::cmp::Ordering::Equal))
        .map(|(i, _)| i)
        .unwrap_or(0);

    let max_other_area = infos
        .iter()
        .enumerate()
        .filter(|&(i, _)| i != largest_idx)
        .map(|(_, cl)| cl.area)
        .fold(0.0f64, f64::max);
    let massive_paper_with_tiny_marks =
        infos[largest_idx].area >= 0.68 && is_bright_paper(&infos[largest_idx]) && max_other_area < 0.15;

    let pri_idx = if massive_paper_with_tiny_marks
        || (infos[largest_idx].area >= 0.35 && !is_extreme_void(&infos[largest_idx]))
    {
        largest_idx
    } else {
        infos
            .iter()
            .enumerate()
            .max_by(|(_, a), (_, b)| {
                let pa = if is_extreme_void(a) { 0.45 } else { 1.0 };
                let pb = if is_extreme_void(b) { 0.45 } else { 1.0 };
                let sa = a.area.powf(0.55) * (0.06 + a.c) * pa;
                let sb = b.area.powf(0.55) * (0.06 + b.c) * pb;
                sa.partial_cmp(&sb).unwrap_or(std::cmp::Ordering::Equal)
            })
            .map(|(i, _)| i)
            .unwrap_or(0)
    };

    let pri = infos[pri_idx];
    let remaining: Vec<ClusterInfo> = infos
        .iter()
        .enumerate()
        .filter(|&(i, _)| i != pri_idx)
        .map(|(_, &cl)| cl)
        .collect();

    let is_light_backdrop = |cl: &ClusterInfo| cl.lab[0] > 0.76 && cl.c < 0.058;
    let dominant_primary =
        pri.area >= 0.55 && !is_extreme_void(&pri) && !is_light_backdrop(&pri);

    // Secondary: largest remaining area.
    // Accent: highest chroma distinct from Secondary — UNLESS `dominant_primary`
    // is active (where lobe 1 uses Primary instead of Secondary), in which case
    // Accent must search ALL remaining clusters so a 2-colour cover's main
    // coloured subject (e.g. fire on black) is never discarded with Secondary.
    let sec_pos = remaining
        .iter()
        .enumerate()
        .max_by(|(_, a), (_, b)| a.area.partial_cmp(&b.area).unwrap_or(std::cmp::Ordering::Equal))
        .map(|(i, _)| i)
        .unwrap_or(0);
    let sec = remaining[sec_pos];
    let acc = if dominant_primary {
        remaining
            .iter()
            .copied()
            .max_by(|a, b| a.c.partial_cmp(&b.c).unwrap_or(std::cmp::Ordering::Equal))
            .unwrap_or(sec)
    } else {
        remaining
            .iter()
            .enumerate()
            .filter(|&(i, _)| i != sec_pos)
            .map(|(_, &cl)| cl)
            .max_by(|a, b| a.c.partial_cmp(&b.c).unwrap_or(std::cmp::Ordering::Equal))
            .unwrap_or(sec)
    };

    // Measure monochrome factor from max pairwise hue angle among colored clusters.
    let colored: Vec<ClusterInfo> = infos
        .iter()
        .copied()
        .filter(|cl| cl.c > 0.025 && cl.area > 0.03)
        .collect();
    let mono: f64 = if colored.len() <= 1 || achromatic_scale < 0.25 {
        1.0
    } else {
        let mut max_dh = 0.0f64;
        for i in 0..colored.len() {
            for j in (i + 1)..colored.len() {
                let h1 = colored[i].lab[2].atan2(colored[i].lab[1]);
                let h2 = colored[j].lab[2].atan2(colored[j].lab[1]);
                let d = (h1 - h2).abs();
                let dh = d.min(2.0 * std::f64::consts::PI - d);
                max_dh = max_dh.max(dh);
            }
        }
        let deg = max_dh.to_degrees();
        ((42.0 - deg) / 30.0).clamp(0.0, 1.0)
    };

    // Gently tint truly achromatic primary lobes (c < 0.012) toward the accent's hue
    // so white/neutral studio backdrops carry a subtle temperature echo of the subject.
    let mut pri_lab = pri.lab;
    if pri.c < 0.012 && acc.c > 0.04 {
        let tint = if massive_paper_with_tiny_marks { 0.08 } else { 0.14 };
        pri_lab[1] = pri_lab[1] * (1.0 - tint) + acc.lab[1] * tint;
        pri_lab[2] = pri_lab[2] * (1.0 - tint) + acc.lab[2] * tint;
    }

    // Restrained, hue-aware analogous OKLCH drift (+/- 16 deg) + clean Chiaroscuro
    // for monochrome covers. Require real chroma (pri_c > 0.055) for green-family
    // drift so warm ivory/cream paper (H ~ 88..100 deg, low chroma) is never pushed
    // toward olive-green.
    let pri_h = pri_lab[2].atan2(pri_lab[1]);
    let pri_h_deg = pri_h.to_degrees().rem_euclid(360.0);
    let pri_c = (pri_lab[1] * pri_lab[1] + pri_lab[2] * pri_lab[2]).sqrt();
    let pri_mud_gate =
        yellow_olive_mud(pri_h_deg) * (1.0 - smoothstep_f64(0.055, 0.105, pri_c));
    let pri_near_white =
        smoothstep_f64(0.76, 0.88, pri_lab[0]) * (1.0 - smoothstep_f64(0.022, 0.048, pri_c));
    let is_green_family = (102.0..=165.0).contains(&pri_h_deg) && pri_c > 0.055;
    let d_rad = 17.0f64.to_radians()
        * mono
        * achromatic_scale
        * (1.0 - 0.75 * pri_mud_gate.max(pri_near_white));
    let hue_offsets = if is_green_family {
        [-d_rad * 0.35, d_rad * 0.55, -d_rad * 0.25, d_rad * 1.05]
    } else {
        [d_rad * 0.85, -d_rad * 0.50, d_rad * 0.35, -d_rad * 0.95]
    };

    // Hue-aware bright-to-dark chroma compensation: preserve luminous pastel/sky
    // primaries when darkened, but do NOT amplify bright cream/beige/olive-yellow
    // or faintly tinted near-white paper (any hue).
    let comp_gain = (if white_mix < 0.20 { 0.85 } else { 0.55 })
        * (1.0 - 0.90 * pri_mud_gate)
        * (1.0 - 0.92 * pri_near_white);
    let pri_chroma_comp = if pri_lab[0] > 0.58 && pri_c > 0.015 {
        1.0 + ((pri_lab[0] - 0.58) / 0.30).clamp(0.0, 1.0) * comp_gain
    } else {
        1.0
    };

    // Dominant primary (>= 55% area, non-void, non-light-paper-backdrop) uses 3 : 1
    // lobe ratio. Bright cream/ivory walls release lobe 1 to Secondary so actual
    // cover subjects carry real colour instead of being drowned out by the wall.
    // On black-heavy covers with a vivid subject, avoid letting a pure-black secondary
    // cluster swallow lobe 1 completely by echoing the primary/accent hue softly.
    let colored_dark = black_mix * smoothstep_f64(0.035, 0.075, c_top5);
    let lobe1_lab = if dominant_primary {
        let h1 = pri_h + 8.0f64.to_radians() * achromatic_scale;
        [pri_lab[0], pri_c * h1.cos(), pri_c * h1.sin()]
    } else if colored_dark > 0.05 && is_extreme_void(&sec) {
        let echo_t = 0.42 * colored_dark;
        let ref_lab = if acc.c > pri_c { acc.lab } else { pri_lab };
        [
            sec.lab[0] * (1.0 - echo_t) + ref_lab[0] * echo_t,
            sec.lab[1] * (1.0 - echo_t) + ref_lab[1] * echo_t,
            sec.lab[2] * (1.0 - echo_t) + ref_lab[2] * echo_t,
        ]
    } else {
        sec.lab
    };

    // Depth boost: widen Chiaroscuro contrast on low-variance / solid covers
    // so tonal pockets survive GPU sigma=16 blur cleanly.
    let low_var_boost = smoothstep_f64(0.14, 0.02, spatial_std);
    let hi_add = 0.06 * low_var_boost;
    let lo_sub = 0.04 * low_var_boost;

    let area_gate = smoothstep_f64(0.02, 0.12, acc.area);
    let lobe_specs = [
        (
            pri_lab,
            0.68,
            0.12 + 0.06 * mono + hi_add,
            0.28 + 0.05 * mono,
            0.52 + 0.06 * mono + hi_add,
            (1.30 + 0.06 * mono) * pri_chroma_comp,
            0.05,
            0.22,
        ),
        (
            lobe1_lab,
            0.62,
            0.10,
            0.22,
            0.46,
            if dominant_primary {
                1.24 * pri_chroma_comp
            } else {
                1.24
            },
            0.04,
            0.20,
        ),
        (
            acc.lab,
            0.64,
            0.12 + 0.03 * mono,
            0.26,
            0.52 + 0.04 * mono,
            if dominant_primary {
                1.15 + 0.50 * area_gate
            } else {
                1.35 + 0.05 * mono
            },
            0.0,
            0.23,
        ),
        (
            pri_lab,
            0.42 - 0.12 * mono,
            0.03 - 0.02 * mono - lo_sub,
            (0.09 - lo_sub).max(0.06),
            0.27 - 0.08 * mono,
            (1.12 + 0.06 * mono) * pri_chroma_comp,
            0.015,
            0.17,
        ),
    ];

    // Lightness-adaptive warm-earth lift:
    // - Genuine tan/terracotta midtones keep warmth, while cream paper backdrops are
    //   gated out and the deep shadow anchor (lobe 3) stays genuinely dark for depth.
    let we = warm_earth_factor(pri_h_deg, pri_c) * (1.0 - 0.85 * paper_mix);
    let we_bright = smoothstep_f64(0.32, 0.56, pri_lab[0]);
    let we_l = we * (0.28 + 0.72 * we_bright);
    let we_shadow = we * (0.10 + 0.45 * we_bright);
    let we_dark_chroma = 1.0 + 0.14 * we * (1.0 - we_bright);
    let l_lift = [0.065 * we_l, 0.070 * we_l, 0.050 * we_l, 0.025 * we_shadow];
    let l_ceil_add = [0.080 * we_l, 0.080 * we_l, 0.060 * we_l, 0.030 * we_shadow];

    let eff_paper = white_mix.max(paper_mix * 0.96);

    // High-key silver-white temperature for white/off-white covers:
    // - Tiny 1-5% colored text/accents (e.g. Fantôme orange text, The Wall red ink,
    //   A Brief Inquiry pixel squares) are gated out by area (`< 5.5%`) so they NEVER
    //   pollute a white cover into muddy brown/taupe.
    // - Broad paper/wall hues (e.g. The 1975 blush-white wall) or substantial subjects
    //   (>= 15% area) impart only a whisper-light airy temperature (`max_c <= 0.016`).
    let mut mood_a = 0.0f64;
    let mut mood_b = 0.0f64;
    let mut mood_w = 0.0f64;
    for cl in &infos {
        let non_paper = 1.0 - smoothstep_f64(0.72, 0.84, cl.lab[0])
            * (1.0 - smoothstep_f64(0.025, 0.055, cl.c));
        let area_sig = smoothstep_f64(0.045, 0.14, cl.area);
        let paper_temp_w = cl.area * (1.0 - non_paper) * 0.90;
        let subject_w = area_sig * (cl.c * 2.8) * non_paper;
        let w = paper_temp_w + subject_w;
        mood_a += cl.lab[1] * w;
        mood_b += cl.lab[2] * w;
        mood_w += w;
    }
    let (mut silver_h, silver_base_c) = if mood_w > 1e-6 {
        let ma = mood_a / mood_w;
        let mb = mood_b / mood_w;
        let mc_raw = (ma * ma + mb * mb).sqrt();
        let mut mh = mb.atan2(ma);
        let mh_deg = mh.to_degrees().rem_euclid(360.0);
        // Keep yellow/olive-brown averages from tinting silver-white toward dingy beige.
        let mh_mud = yellow_olive_mud(mh_deg);
        if mh_mud > 0.01 && mh_deg > 46.0 {
            mh -= ((mh_deg - 44.0).min(56.0) * 0.72 * mh_mud).to_radians();
        }
        let max_c = if massive_paper_with_tiny_marks {
            0.014
        } else {
            0.026 - 0.013 * mh_mud
        };
        let mc = (mc_raw * 0.68).min(max_c) * achromatic_scale * (1.0 - 0.58 * mh_mud);
        (mh, mc)
    } else {
        (0.0, 0.0)
    };
    if silver_base_c < 1e-4 {
        silver_h = 0.0;
    }

    let lobe_areas = [
        pri.area,
        if dominant_primary { pri.area } else { sec.area },
        acc.area,
        pri.area,
    ];
    let mut tuned = [[0.0f64; 3]; K];
    let mut pri_pre_ln = 0.0f64;
    for (ci, &(lab, ls, lo, lmin, lmax, cs, cmin, cmax)) in lobe_specs.iter().enumerate() {
        let [l, a, b] = lab;
        let c = (a * a + b * b).sqrt();
        let mut h = b.atan2(a) + hue_offsets[ci];
        let h_deg_i = h.to_degrees().rem_euclid(360.0);
        let stop_gate = ((c - 0.008) / 0.014).clamp(0.0, 1.0) * achromatic_scale;
        let mut ln = (l * ls + lo + l_lift[ci])
            .clamp(lmin + l_lift[ci] * 0.7, lmax + l_ceil_add[ci]);
        if ci == 0 {
            pri_pre_ln = ln;
        } else if ci == 2 {
            // Keep tiny bright highlights on dark primaries from overpowering the
            // primary mood in linear light, while relaxing on true black-void covers.
            ln = ln.min(pri_pre_ln + 0.15 + 0.16 * black_mix);
        }
        let taper = 1.0 - smoothstep_f64(0.10, 0.19, c);
        let mut eff_cs = 1.0 + (cs - 1.0) * (0.18 + 0.82 * taper);

        // Per-lobe mud & near-white paper guard:
        // - Bright cream/ivory darkened in the olive-yellow band stays clean warm charcoal.
        // - Faintly tinted near-white paper of ANY hue (e.g. cool cyan/mint white scans)
        //   must never be inflated by `cmin` or `eff_cs` into saturated teal/pink.
        // Protect a vivid Accent lobe (ci == 2, c > 0.055) such as a golden/ruby highlight.
        let accent_protect = if ci == 2 && c > 0.055 { 1.0 } else { 0.0 };
        let lobe_mud = yellow_olive_mud(h_deg_i)
            * smoothstep_f64(0.62, 0.80, l)
            * (1.0 - smoothstep_f64(0.050, 0.090, c))
            * (1.0 - accent_protect);
        let lobe_near_white = smoothstep_f64(0.76, 0.88, l)
            * (1.0 - smoothstep_f64(0.024, 0.048, c))
            * (1.0 - accent_protect);
        let lobe_paper_guard = lobe_mud.max(lobe_near_white);

        let mut cmin_eff = f64::min(cmin, c * 1.45);
        if lobe_paper_guard > 0.01 {
            eff_cs = 1.0 + (eff_cs - 1.0) * (1.0 - lobe_paper_guard);
            if lobe_mud > 0.01 && h_deg_i > 66.0 {
                h -= ((h_deg_i - 58.0).min(42.0) * 0.70 * lobe_mud).to_radians();
            }
            cmin_eff *= 1.0 - 0.88 * lobe_paper_guard;
        }

        let mut cn =
            (c * eff_cs * we_dark_chroma).clamp(cmin_eff, f64::min(cmax, 0.185)) * stop_gate;
        if lobe_mud > 0.01 {
            cn *= 1.0 - 0.65 * lobe_mud;
        }
        if lobe_near_white > 0.01 {
            cn *= 1.0 - 0.62 * lobe_near_white;
        }
        // Darkened yellow/ochre lobes (e.g. yellow lettering or warm brown hair pressed
        // below L = 0.50) look dirty/muddy; nudge hue slightly warmer (~46 deg) and trim chroma.
        let lobe_dark_mud = yellow_olive_mud(h_deg_i)
            * (1.0 - smoothstep_f64(0.42, 0.56, ln))
            * smoothstep_f64(0.020, 0.060, cn);
        if lobe_dark_mud > 0.01 {
            if h_deg_i > 48.0 {
                h -= ((h_deg_i - 46.0).min(48.0) * 0.58 * lobe_dark_mud).to_radians();
            }
            cn *= 1.0 - 0.30 * lobe_dark_mud;
        }

        // Smoothly mix in deep shadow anchor for black-heavy covers (e.g. Lost Weekend /
        // Bloom Baby Bloom) while preserving primary & accent colour radiance instead of
        // crushing the whole backdrop into flat dead black.
        if black_mix > 0.0 {
            let b_w = match ci {
                3 => 0.70 * black_mix, // deep shadow lobe -> moody dark anchor
                1 => 0.40 * black_mix, // secondary base lobe -> deeper black ground
                0 => 0.14 * black_mix, // primary highlight -> stays luminous & colourful
                _ => 0.05 * black_mix, // accent glow -> preserves vivid spotlight colour
            };
            ln = ln * (1.0 - b_w) + 0.045 * b_w;
            cn *= 1.0 - 0.28 * b_w;
        }

        // Refined mid-silver fluid palette for white/off-white covers:
        // White & off-white dominant covers land in airy mid-silver (Oklab L ~ 0.62..0.80,
        // rendering around sRGB 0.50..0.56 after gentle shader scrim) with silky drifting
        // light clouds, crisp shadowless white-lyric legibility, and zero muddy brown.
        // Secondary/Accent lobes that represent real non-paper colored subjects (>= ~5% area)
        // retain pastel-harmonized color blobs instead of being flattened to monochrome silver.
        if eff_paper > 0.0 {
            let (m_l, m_h_off_deg, m_c_mul): (f64, f64, f64) = match ci {
                0 => (0.80, 6.0, 0.90),   // luminous silver-pearl highlight cloud
                1 => (0.72, -4.0, 0.85),  // clean calm mid-silver stage
                2 => (0.75, 4.0, 1.25),   // delicate whisper-tinted cover aura
                _ => (0.62, -8.0, 0.80),  // soft slate-silver depth pocket for fluid motion
            };
            let subject_keep = if matches!(ci, 0 | 1 | 2) {
                let area_sig = smoothstep_f64(0.038, 0.080, lobe_areas[ci]);
                let non_paper = 1.0
                    - smoothstep_f64(0.72, 0.84, l) * (1.0 - smoothstep_f64(0.025, 0.055, c));
                let chroma_sig = smoothstep_f64(0.024, 0.050, c);
                let mud_h = yellow_olive_mud(h_deg_i);
                let dark_brown = smoothstep_f64(0.44, 0.28, l)
                    * smoothstep_f64(34.0, 48.0, h_deg_i)
                    * (1.0 - smoothstep_f64(104.0, 120.0, h_deg_i));
                let muted_earth = warm_earth_factor(h_deg_i, c) * 0.75;
                let mud_damping = 1.0 - 0.90 * mud_h.max(dark_brown).max(muted_earth);
                area_sig * non_paper * chroma_sig * mud_damping * achromatic_scale
            } else {
                0.0
            };
            let l_blend = match ci {
                0 | 1 | 2 => (0.94 - 0.44 * subject_keep) * eff_paper,
                _ => 0.97 * eff_paper,
            };
            let c_blend = match ci {
                0 => (0.97 - 0.72 * subject_keep) * eff_paper,
                1 => (0.97 - 0.80 * subject_keep) * eff_paper,
                2 => (0.92 - 0.84 * subject_keep) * eff_paper,
                _ => 0.97 * eff_paper,
            };
            let m_h = silver_h + m_h_off_deg.to_radians() * achromatic_scale;
            let m_c = (silver_base_c * m_c_mul).min(0.028);
            let m_a = m_c * m_h.cos();
            let m_b = m_c * m_h.sin();
            let cn_cap = if subject_keep > 0.01 { cn.min(0.165) } else { cn };
            let cur_a = cn_cap * h.cos();
            let cur_b = cn_cap * h.sin();
            ln = ln * (1.0 - l_blend) + m_l * l_blend;
            let out_a = cur_a * (1.0 - c_blend) + m_a * c_blend;
            let out_b = cur_b * (1.0 - c_blend) + m_b * c_blend;
            tuned[ci] = [ln, out_a, out_b];
            continue;
        }

        tuned[ci] = [ln, cn * h.cos(), cn * h.sin()];
    }

    // High-contrast studio covers (white wall + dark portrait) have large spatial_std,
    // which would otherwise make `(0.26 - spatial_std) / 0.14` deeply negative and pin
    // `base_pw` to 0.38 so 62% of the darkened raw pixels bleed through as murky brown.
    // Clamp the non-paper term at 0.38 BEFORE adding `eff_paper` so white-backdrop
    // covers lean cleanly on the purified Morandi velvet lobes.
    let base_pw = (((0.26 - spatial_std) / 0.14 + 0.16 * mono).max(0.38)
        + 0.48 * eff_paper
        + 0.28 * colored_dark)
        .clamp(0.38, 0.92);
    let palette_weight = base_pw + (0.94 - base_pw) * white_frame_mix;
    // Keep all 4 anchors well inside the visible 16:9 vertical band (0.21875..0.78125).
    let (acc_y, pri_y, deep_y) = if acc.cy >= 0.5 {
        (0.64f64, 0.34f64, 0.68f64)
    } else {
        (0.36f64, 0.66f64, 0.32f64)
    };
    let anchors = [(0.22f64, pri_y), (0.74, 0.32), (0.40, acc_y), (0.80, deep_y)];
    let s_tight = 0.20 - 0.03 * mono;
    // Pre-blur energy compensation for the Accent lobe, gated by acc.area so
    // tiny 2-6% bright specks stay tasteful while larger accents remain vivid.
    let mut s_acc = if dominant_primary {
        0.18 + 0.10 * area_gate
    } else if massive_paper_with_tiny_marks {
        0.17 + 0.07 * area_gate
    } else {
        0.22 + 0.06 * area_gate
    };
    if white_mix > 0.0 && acc.c <= 0.055 {
        s_acc *= 1.0 - 0.15 * white_mix;
    }
    let sigmas = [s_tight, 0.22, s_acc, 0.24];
    let mut acc_w = if dominant_primary {
        0.65 + 0.83 * area_gate
    } else if massive_paper_with_tiny_marks {
        0.48 + 0.55 * area_gate
    } else {
        0.85 + 0.35 * area_gate
    };
    if white_mix > 0.0 && acc.c <= 0.055 {
        acc_w *= 1.0 - 0.22 * white_mix;
    }
    let lobe_weights = [1.0, 1.0, acc_w, 1.0];

    // Precompute the 1D trig warps and inverse-sigma^2 constants once instead of
    // running 80,000 sin/cos calls inside the 200x200 pixel loop.
    let mut warp_u_by_y = [0.0f64; SIZE];
    let mut warp_v_by_x = [0.0f64; SIZE];
    for i in 0..SIZE {
        let t = i as f64 / SIZE as f64;
        warp_u_by_y[i] = 0.06 * (t * 4.5 + 0.8).sin();
        warp_v_by_x[i] = 0.06 * (t * 4.0 + 1.2).cos();
    }
    let inv_two_sig2 = [
        -0.5 / (sigmas[0] * sigmas[0]),
        -0.5 / (sigmas[1] * sigmas[1]),
        -0.5 / (sigmas[2] * sigmas[2]),
        -0.5 / (sigmas[3] * sigmas[3]),
    ];

    let mut sum_r = 0.0f64;
    let mut sum_g = 0.0f64;
    let mut sum_b = 0.0f64;
    for y in 0..SIZE {
        let v = y as f64 / SIZE as f64;
        let du = warp_u_by_y[y];
        for x in 0..SIZE {
            let u = x as f64 / SIZE as f64;
            let wu = u + du;
            let wv = v + warp_v_by_x[x];

            let mut w_sum = 0.0;
            let mut lab_f = [0.0f64; 3];
            for ci in 0..K {
                let dx = wu - anchors[ci].0;
                let dy = wv - anchors[ci].1;
                let d2 = dx * dx + dy * dy;
                let w = ((d2 * inv_two_sig2[ci]).exp() + 0.04) * lobe_weights[ci];
                w_sum += w;
                lab_f[0] += w * tuned[ci][0];
                lab_f[1] += w * tuned[ci][1];
                lab_f[2] += w * tuned[ci][2];
            }
            let inv_w = 1.0 / w_sum;
            let lin_f = oklab_to_linear(lab_f[0] * inv_w, lab_f[1] * inv_w, lab_f[2] * inv_w);
            let sr = linear_to_srgb_lut(lin_f[0]);
            let sg = linear_to_srgb_lut(lin_f[1]);
            let sb = linear_to_srgb_lut(lin_f[2]);

            let idx = (y * SIZE + x) * 4;
            let dr = pixels[idx] as f64 / 255.0;
            let dg = pixels[idx + 1] as f64 / 255.0;
            let db = pixels[idx + 2] as f64 / 255.0;

            let out_r = (palette_weight * sr + (1.0 - palette_weight) * dr).clamp(0.0, 1.0);
            let out_g = (palette_weight * sg + (1.0 - palette_weight) * dg).clamp(0.0, 1.0);
            let out_b = (palette_weight * sb + (1.0 - palette_weight) * db).clamp(0.0, 1.0);
            sum_r += out_r;
            sum_g += out_g;
            sum_b += out_b;

            pixels[idx] = (out_r * 255.0).round() as u8;
            pixels[idx + 1] = (out_g * 255.0).round() as u8;
            pixels[idx + 2] = (out_b * 255.0).round() as u8;
            pixels[idx + 3] = 255;
        }
    }
    let inv_n = 1.0 / (SIZE * SIZE) as f64;
    // Approximate post-shader sRGB display luminance & ambient RGB (matching background.hlsl's
    // ~0.89 attenuation on mid-silver white covers vs ~0.76 on standard covers).
    let disp_scale = 0.76 + 0.13 * eff_paper;
    let amb_r = (sum_r * inv_n * disp_scale).clamp(0.0, 0.76) as f32;
    let amb_g = (sum_g * inv_n * disp_scale).clamp(0.0, 0.76) as f32;
    let amb_b = (sum_b * inv_n * disp_scale).clamp(0.0, 0.76) as f32;
    let stage_luma_srgb = (0.2126 * amb_r + 0.7152 * amb_g + 0.0722 * amb_b).clamp(0.0, 0.76);
    PaletteFlowMetrics {
        mono_factor: mono.max(eff_paper * 0.38) as f32,
        light_paper_mix: eff_paper as f32,
        stage_luma_srgb,
        stage_ambient_rgb: [amb_r, amb_g, amb_b],
    }
}
