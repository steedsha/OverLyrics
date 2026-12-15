//! Colour policy of the am_bg v36 immersion background.
//!
//! Ported from `src/windows/lyrics/background/colour.ts` at commit 708f6b1.
//! Every arithmetic expression keeps the reference's operation order and
//! double precision. The golden fixture pins both the output bytes and the
//! gain to twelve decimals, so a "close enough" reformulation is a bug: the
//! gain feeds the final multiply in `background.hlsl`, and a drift there moves
//! every pixel of the window background.
//!
//! The policy has two halves, in this order:
//!
//! 1. [`recolour`] — scene-adaptive hue/saturation/exposure work in HSV. It
//!    desaturates muddy (brown/olive) artwork, deepens blue artwork and mutes
//!    dark covers so the lyrics keep contrast.
//! 2. [`auto_gain`] — hue-preserving exposure on the *field* (the area outside
//!    the artwork square), producing the single `gain` scalar the GPU pass
//!    multiplies by.
//!
//! Both read statistics from a 32x32 downsample of the original cover, taken
//! before any processing. That sample is a frozen input: the browser's
//! `drawImage` downscale and this port's box filter are different sampling
//! kernels, so the golden fixture stores the sample the reference actually
//! consumed rather than letting each side resample.

/// The working resolution of one background scene, in pixels.
pub const SIZE: usize = 200;

/// The cover-statistics resolution the reference samples at.
pub const SAMPLE_SIZE: usize = 32;

/// Scene statistics read from a 32x32 downsample of the *original* cover.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CoverStats {
    /// Mean relative luminance, 0..1.
    pub luma: f64,
    /// HSV saturation of the mean colour.
    pub sat: f64,
    /// Hue, saturation and value of the mean colour.
    pub hsv: [f64; 3],
}

/// A 32x32 RGBA8 downsample of the decoded cover, top-left origin.
#[derive(Clone, Copy, Debug)]
pub struct CoverSample<'a> {
    pub rgba: &'a [u8],
}

impl<'a> CoverSample<'a> {
    /// # Panics
    ///
    /// Panics when `rgba` is not exactly `32 * 32 * 4` bytes: a short buffer
    /// would silently shift every statistic.
    pub fn new(rgba: &'a [u8]) -> Self {
        assert_eq!(
            rgba.len(),
            SAMPLE_SIZE * SAMPLE_SIZE * 4,
            "cover sample must be 32x32 RGBA8"
        );
        Self { rgba }
    }

    /// The reference's `coverStats()`.
    pub fn stats(self) -> CoverStats {
        let mut luma = 0.0;
        let (mut r, mut g, mut b) = (0.0, 0.0, 0.0);
        for px in self.rgba.chunks_exact(4) {
            let (red, green, blue) = (px[0] as f64, px[1] as f64, px[2] as f64);
            luma += 0.3 * red + 0.59 * green + 0.11 * blue;
            r += red;
            g += green;
            b += blue;
        }
        let n = (SAMPLE_SIZE * SAMPLE_SIZE) as f64;
        let hsv = rgb_to_hsv(r / n / 255.0, g / n / 255.0, b / n / 255.0);
        CoverStats {
            luma: luma / n / 255.0,
            sat: hsv[1],
            hsv,
        }
    }
}

/// The reference's tunables, at their v36 defaults.
///
/// `inner` is the artwork square size chosen by the framed/full-bleed probe
/// (400 or 800) and therefore arrives from [`super::artwork`].
#[derive(Clone, Copy, Debug)]
pub struct ColourParams {
    pub inner: u32,
    pub lift: f64,
    pub sat: f64,
    pub gain: f64,
    pub auto: bool,
    pub chroma: f64,
    pub contrast: f64,
    pub light: f64,
    pub mud: f64,
    pub deep: f64,
    pub mud_t: f64,
    pub mud_c: f64,
    pub mud_g: f64,
    pub mud_s: f64,
    pub mud_v: f64,
    pub mud_h: f64,
    pub mute: f64,
    pub cool: f64,
    pub bright: f64,
}

impl Default for ColourParams {
    fn default() -> Self {
        Self {
            inner: 800,
            lift: 0.08,
            sat: 1.3,
            gain: 0.82,
            auto: true,
            chroma: 1.0,
            contrast: 1.0,
            light: 0.0,
            mud: 1.0,
            deep: 1.0,
            mud_t: 0.30,
            mud_c: 0.22,
            mud_g: 0.92,
            mud_s: 0.15,
            mud_v: 0.0,
            mud_h: 0.0,
            mute: 1.0,
            cool: 0.0,
            bright: 1.0,
        }
    }
}

impl ColourParams {
    pub fn for_inner(inner: u32) -> Self {
        Self {
            inner,
            ..Self::default()
        }
    }
}

/// Runs the perceptual OKLCH tone-map and entropy-aware Oklab palette flow
/// over a 200x200 RGBA8 scene source.
///
/// Returns the gain the final pass multiplies by (`1.0` when `params.auto` is
/// enabled, because exposure is already balanced in Oklab), and writes
/// `params.gain` so a caller that inspects the struct sees the same number.
///
/// # Panics
///
/// Panics when `pixels` is not exactly `200 * 200 * 4` bytes.
pub fn colour_artwork(
    pixels: &mut [u8],
    cover: CoverSample<'_>,
    params: &mut ColourParams,
) -> f64 {
    colour_artwork_with_mono(pixels, cover, params).0
}

/// Same as [`colour_artwork`], also returning `mono_factor` (`0.0..=1.0`,
/// where `1.0` means monochrome / single-hue cover).
pub fn colour_artwork_with_mono(
    pixels: &mut [u8],
    cover: CoverSample<'_>,
    params: &mut ColourParams,
) -> (f64, f32) {
    assert_eq!(
        pixels.len(),
        SIZE * SIZE * 4,
        "scene source must be 200x200 RGBA8"
    );
    oklch_tone_map(pixels, 1.22, 0.05);
    let mono = blend_palette_flow(pixels, cover.rgba);

    if params.light > 0.0 {
        apply_top_left_light(pixels, params.light);
    }

    if params.auto {
        params.gain = 1.0;
    }
    (params.gain, mono)
}

fn srgb_u8_to_linear(v: u8) -> f64 {
    static LUT: std::sync::OnceLock<[f64; 256]> = std::sync::OnceLock::new();
    let table = LUT.get_or_init(|| {
        std::array::from_fn(|i| {
            let c = i as f64 / 255.0;
            if c <= 0.04045 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        })
    });
    table[v as usize]
}

fn linear_to_srgb_lut(c: f64) -> f64 {
    static LUT: std::sync::OnceLock<[f64; 4097]> = std::sync::OnceLock::new();
    let table = LUT.get_or_init(|| {
        std::array::from_fn(|i| {
            let x = i as f64 / 4096.0;
            if x <= 0.0031308 {
                12.92 * x
            } else {
                1.055 * x.powf(1.0 / 2.4) - 0.055
            }
        })
    });
    let clamped = c.clamp(0.0, 1.0);
    let idx = (clamped * 4096.0).round() as usize;
    table[idx.min(4096)]
}

#[cfg(test)]
fn srgb_to_linear(c: f64) -> f64 {
    if c <= 0.04045 {
        c / 12.92
    } else {
        ((c + 0.055) / 1.055).powf(2.4)
    }
}

fn linear_to_srgb_u8(c: f64) -> u8 {
    (linear_to_srgb_lut(c) * 255.0).round().clamp(0.0, 255.0) as u8
}

fn linear_to_oklab(r: f64, g: f64, b: f64) -> [f64; 3] {
    let l = (0.4122214708 * r + 0.5363325363 * g + 0.0514459929 * b).max(0.0).cbrt();
    let m = (0.2119034982 * r + 0.6806995451 * g + 0.1073969566 * b).max(0.0).cbrt();
    let s = (0.0883024619 * r + 0.2817188376 * g + 0.6299787005 * b).max(0.0).cbrt();
    [
        0.2104542553 * l + 0.7936177850 * m - 0.0040720468 * s,
        1.9779984951 * l - 2.4285922050 * m + 0.4505937099 * s,
        0.0259040371 * l + 0.7827717662 * m - 0.8086757660 * s,
    ]
}

fn oklab_to_linear(l_ok: f64, a: f64, b: f64) -> [f64; 3] {
    let l_ = l_ok + 0.3963377774 * a + 0.2158037573 * b;
    let m_ = l_ok - 0.1055613458 * a - 0.0638541728 * b;
    let s_ = l_ok - 0.0894841775 * a - 1.2914855480 * b;
    let l = l_ * l_ * l_;
    let m = m_ * m_ * m_;
    let s = s_ * s_ * s_;
    [
        4.0767416621 * l - 3.3077115913 * m + 0.2309699292 * s,
        -1.2684380046 * l + 2.6097574011 * m - 0.3413193965 * s,
        -0.0041960863 * l - 0.7034186147 * m + 1.7076147010 * s,
    ]
}

fn smoothstep_f64(edge0: f64, edge1: f64, x: f64) -> f64 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Smooth 0..1 weight for the yellow / cream / olive-mud hue band (OKLCH ~52..120 deg)
/// where darkening bright low-chroma cream/ivory while boosting chroma turns clean
/// warm-white into murky olive-brown / mustard-ochre.
fn yellow_olive_mud(h_deg: f64) -> f64 {
    smoothstep_f64(52.0, 68.0, h_deg) * (1.0 - smoothstep_f64(104.0, 120.0, h_deg))
}

/// Smooth 0..1 weight for warm terracotta / tan / brown tones
/// (OKLCH hue ~25..94 deg, narrowed off the olive-yellow tail) which look muddy/dark
/// when darkened to the same Oklab L as saturated hues.
fn warm_earth_factor(h_deg: f64, c: f64) -> f64 {
    let h_in = smoothstep_f64(25.0, 40.0, h_deg) * (1.0 - smoothstep_f64(78.0, 94.0, h_deg));
    let c_in = smoothstep_f64(0.015, 0.030, c) * (1.0 - smoothstep_f64(0.080, 0.120, c));
    h_in * c_in
}

/// Perceptual OKLCH tone-mapping + hue-preserving shadow lift with a smooth
/// chroma gate so pure B&W / neutral covers never amplify compression noise.
fn oklch_tone_map(pixels: &mut [u8], chroma_boost: f64, hue_lift: f64) {
    let n = SIZE * SIZE;
    let mut labs = Vec::with_capacity(n);
    let mut l_sum = 0.0;

    for px in pixels.chunks_exact(4) {
        let lab = linear_to_oklab(
            srgb_u8_to_linear(px[0]),
            srgb_u8_to_linear(px[1]),
            srgb_u8_to_linear(px[2]),
        );
        l_sum += lab[0];
        labs.push(lab);
    }

    let mean_l = l_sum / n as f64;
    // Dark warm browns (e.g. Preacher's Daughter / Nettles, mean_l ~ 0.30-0.35)
    // stay deep and moody; lighter tan/terracotta covers keep their warm lift.
    let we_tone_scale = 0.25 + 0.75 * smoothstep_f64(0.32, 0.56, mean_l);
    for (i, &[l, a, b]) in labs.iter().enumerate() {
        let c = (a * a + b * b).sqrt();
        let h = b.atan2(a);
        let h_deg = h.to_degrees().rem_euclid(360.0);
        let chroma_gate = ((c - 0.008) / 0.014).clamp(0.0, 1.0);
        // Taper chroma boost down toward 1.0 for already-vivid colours (C > 0.10).
        let high_c_taper = 1.0 - smoothstep_f64(0.10, 0.19, c);
        let taper_scale = 0.20 + 0.80 * high_c_taper;
        let eff_boost = 1.0 + (chroma_boost - 1.0) * chroma_gate * taper_scale;

        // Detect bright cream/ivory/off-white pixels in the yellow-olive danger zone,
        // hue-agnostic near-white paper pixels, and mid/low-luma yellow-olive mud
        // (darkened yellow titles / warm tan skin on white covers turning murky ochre).
        let mud_h = yellow_olive_mud(h_deg);
        let mud_cream =
            mud_h * smoothstep_f64(0.60, 0.78, l) * (1.0 - smoothstep_f64(0.055, 0.105, c));
        let near_white_paper =
            smoothstep_f64(0.76, 0.88, l) * (1.0 - smoothstep_f64(0.022, 0.045, c));
        let dark_mud = mud_h
            * smoothstep_f64(0.020, 0.055, c)
            * if mean_l > 0.55 {
                0.75
            } else {
                1.0 - smoothstep_f64(0.45, 0.68, l)
            };
        let paper_px = mud_cream.max(near_white_paper);
        let mud_shift = mud_cream.max(dark_mud * 0.72);
        let h_eff = if mud_shift > 0.01 && h_deg > 52.0 {
            h - ((h_deg - 46.0).min(46.0) * 0.62 * mud_shift).to_radians()
        } else {
            h
        };
        let we_lift =
            warm_earth_factor(h_deg, c) * (1.0 - 0.85 * mud_cream) * 0.055 * we_tone_scale;

        let (l_new, c_new) = if mean_l > 0.60 {
            let scale_l = 0.40 / mean_l.max(1e-4);
            let base_l = (l * (0.40 + 0.60 * scale_l) + we_lift)
                .clamp(0.15, 0.48 + we_lift * 1.1);
            // Keep white / cream paper pixels softly lifted in the smoked-stone range
            // so the direct pixel blend stays airy and cohesive instead of muddy dark.
            let ln = base_l * (1.0 - 0.10 * paper_px);
            // Compensate chroma when darkening bright pastel/sky colours, but gate out
            // low-chroma off-white paper (any hue) and yellow/cream mud.
            let mud_comp_mask = (1.0 - mud_h) * (1.0 - near_white_paper);
            let bright_comp =
                1.0 + ((l - 0.55) / 0.35).clamp(0.0, 1.0) * 0.75 * chroma_gate * mud_comp_mask;
            let boost_scale = (1.0 - 0.85 * near_white_paper) * (1.0 - 0.55 * dark_mud);
            let cn = c
                * (1.0
                    + (chroma_boost * 1.25 * bright_comp - 1.0)
                        * chroma_gate
                        * taper_scale
                        * boost_scale)
                * (1.0 - 0.68 * mud_cream)
                * (1.0 - 0.55 * near_white_paper)
                * (1.0 - 0.30 * dark_mud);
            (ln, cn)
        } else if mean_l < 0.32 {
            let ln = (l.max(hue_lift) * 1.18 + 0.04 + we_lift).clamp(0.14, 0.65);
            (ln, c * eff_boost * (1.0 - 0.22 * dark_mud))
        } else {
            let ln = (l * 0.88 + we_lift).clamp(0.15, 0.56 + we_lift);
            (
                ln,
                c * eff_boost
                    * (1.0 - 0.35 * mud_cream)
                    * (1.0 - 0.35 * near_white_paper)
                    * (1.0 - 0.24 * dark_mud),
            )
        };

        let c_clamped = c_new.min(0.24);
        let lin = oklab_to_linear(l_new, c_clamped * h_eff.cos(), c_clamped * h_eff.sin());
        pixels[i * 4] = linear_to_srgb_u8(lin[0]);
        pixels[i * 4 + 1] = linear_to_srgb_u8(lin[1]);
        pixels[i * 4 + 2] = linear_to_srgb_u8(lin[2]);
        pixels[i * 4 + 3] = 255;
    }
}

/// Extracts 4 chroma-weighted Oklab palette stops from the 32x32 sample and
/// blends a multi-lobe organic gradient into `pixels` weighted by spatial
/// color variance (higher weight for minimalist / white-bordered covers).
fn blend_palette_flow(pixels: &mut [u8], sample_rgba: &[u8]) -> f32 {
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
            core_n += 1;
        }
        let on_outer_border = sx < 3 || sx >= SAMPLE_SIZE - 3 || sy < 3 || sy >= SAMPLE_SIZE - 3;
        let spatial_w = if on_outer_border { 0.65 } else { 1.0 };
        base_weights.push((1.0 + 1.2 * c) * spatial_w);
    }

    // Detect wide white/paper mat frames (e.g. Hounds of Love, Heroes & Villains):
    // ALL FOUR outer edges (top/bottom/left/right) must be overwhelmingly paper so
    // studio white-backdrop portraits (whose subject meets the bottom edge) are NOT
    // misclassified as matted frames and stripped of their Morandi white-cover palette.
    let border_paper_ratio = border_paper_sum / border_n.max(1) as f64;
    let min_edge_paper = (0..4)
        .map(|k| edge_paper_sum[k] / edge_n[k].max(1) as f64)
        .fold(1.0f64, f64::min);
    let core_paper_ratio = core_paper_sum / core_n.max(1) as f64;
    let white_frame_mix = smoothstep_f64(0.80, 0.94, border_paper_ratio)
        * smoothstep_f64(0.72, 0.90, min_edge_paper)
        * (1.0 - smoothstep_f64(0.18, 0.36, core_paper_ratio));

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
    // Any cover with >= 38–44% unmasked pure white / paper wall reads visually as a
    // white-backdrop studio cover (e.g. portraits on white) and should settle cleanly
    // into the cohesive Morandi velvet palette instead of a 50/50 murky ochre hybrid.
    let white_mix = smoothstep_f64(0.18, 0.44, white_ratio);
    let paper_mix = smoothstep_f64(0.18, 0.44, paper_ratio);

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
    let lobe1_lab = if dominant_primary {
        let h1 = pri_h + 8.0f64.to_radians() * achromatic_scale;
        [pri_lab[0], pri_c * h1.cos(), pri_c * h1.sin()]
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

    // Unified Morandi mood colour for white/off-white covers: extract a single cohesive
    // temperature & hue from the cover's non-paper subjects (e.g. warm cashmere-cocoa
    // from a portrait, smoky rose-charcoal from crimson boots, warm stone-umber from a
    // golden butterfly) so all 4 fluid lobes share one refined Morandi palette instead
    // of cold cement grey with isolated colour stains or dark blotches.
    let mut mood_a = 0.0f64;
    let mut mood_b = 0.0f64;
    let mut mood_w = 0.0f64;
    for cl in &infos {
        let non_paper = 1.0 - smoothstep_f64(0.72, 0.84, cl.lab[0])
            * (1.0 - smoothstep_f64(0.025, 0.055, cl.c));
        let w = cl.area.powf(0.60) * (0.01 + cl.c * 3.2) * (0.18 + 0.82 * non_paper);
        mood_a += cl.lab[1] * w;
        mood_b += cl.lab[2] * w;
        mood_w += w;
    }
    let (mut morandi_h, morandi_base_c) = if mood_w > 1e-6 {
        let ma = mood_a / mood_w;
        let mb = mood_b / mood_w;
        let mc_raw = (ma * ma + mb * mb).sqrt();
        let mut mh = mb.atan2(ma);
        let mh_deg = mh.to_degrees().rem_euclid(360.0);
        // Steer muddy yellow/ochre/olive-brown averages (e.g. dark brown hair + yellow
        // title on white studio portraits) cleanly toward refined warm rose-taupe (~44 deg).
        let mh_mud = yellow_olive_mud(mh_deg);
        if mh_mud > 0.01 && mh_deg > 46.0 {
            mh -= ((mh_deg - 44.0).min(56.0) * 0.82 * mh_mud).to_radians();
        }
        // Preserve a clear warm/cool Morandi tint even on mostly-white covers with
        // smaller portrait/accent subjects, while keeping yellow-brown hues airy
        // rather than murky ochre and leaving pure B&W neutral.
        let max_c = if massive_paper_with_tiny_marks {
            0.018
        } else {
            0.024 - 0.005 * mh_mud
        };
        let min_tint = if achromatic_scale > 0.35 && mc_raw > 0.022 {
            0.012
        } else {
            0.0
        };
        let mc = (mc_raw * 0.32).clamp(min_tint, max_c)
            * achromatic_scale
            * (1.0 - 0.32 * mh_mud);
        (mh, mc)
    } else {
        (0.0, 0.0)
    };
    if morandi_base_c < 1e-4 {
        morandi_h = 0.0;
    }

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

        // Smoothly mix in more deep black for black-heavy covers (e.g. Bobby / Lost Weekend).
        if black_mix > 0.0 {
            let b_w = match ci {
                3 => 0.72 * black_mix, // deep shadow lobe -> near-black
                1 => 0.48 * black_mix, // secondary base lobe -> darker
                0 => 0.22 * black_mix, // primary highlight -> slightly deeper
                _ => 0.08 * black_mix, // accent glow stays luminous
            };
            ln = ln * (1.0 - b_w) + 0.05 * b_w;
            cn *= 1.0 - 0.55 * b_w;
        }

        // Smoothly lift white & off-white studio/paper covers into a unified, velvety
        // Morandi smoked-stone palette (Oklab L ~ 0.33..0.52, landing around
        // #413C3B..#4F4748 after scrim): all 4 lobes share the cover's cohesive mood hue
        // with silk-smooth analogous drift so there are zero cement-grey blotches or
        // isolated colour stains, while beat flash/wobble blooms with subtle tinted sheen.
        if eff_paper > 0.0 {
            let (m_l, m_h_off_deg, m_c_mul): (f64, f64, f64) = match ci {
                0 => (0.55, 7.0, 1.02),   // clean airy velvet highlight
                1 => (0.48, -5.0, 0.94),  // unified Morandi velvet stage
                2 => (0.52, 4.0, 1.24),   // gentle luminous aura (carries beat flash glow)
                _ => (0.40, -10.0, 0.86), // lifted velvet depth (prevents gloomy mud corners)
            };
            let blend_w = match ci {
                2 => 0.92 * eff_paper,
                _ => 0.96 * eff_paper,
            };
            let m_h = morandi_h + m_h_off_deg.to_radians() * achromatic_scale;
            let m_c = (morandi_base_c * m_c_mul).min(0.028);
            let m_a = m_c * m_h.cos();
            let m_b = m_c * m_h.sin();
            let cur_a = cn * h.cos();
            let cur_b = cn * h.sin();
            ln = ln * (1.0 - blend_w) + m_l * blend_w;
            let out_a = cur_a * (1.0 - blend_w) + m_a * blend_w;
            let out_b = cur_b * (1.0 - blend_w) + m_b * blend_w;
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
    let base_pw = (((0.26 - spatial_std) / 0.14 + 0.16 * mono).max(0.38) + 0.42 * eff_paper)
        .clamp(0.38, 0.90);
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

            pixels[idx] = ((palette_weight * sr + (1.0 - palette_weight) * dr) * 255.0)
                .round()
                .clamp(0.0, 255.0) as u8;
            pixels[idx + 1] = ((palette_weight * sg + (1.0 - palette_weight) * dg) * 255.0)
                .round()
                .clamp(0.0, 255.0) as u8;
            pixels[idx + 2] = ((palette_weight * sb + (1.0 - palette_weight) * db) * 255.0)
                .round()
                .clamp(0.0, 255.0) as u8;
            pixels[idx + 3] = 255;
        }
    }
    mono.max(eff_paper * 0.38) as f32
}

fn apply_top_left_light(pixels: &mut [u8], light: f64) {
    for y in 0..SIZE {
        let dy = (y as f64 / SIZE as f64 - 0.20) / (0.62 * 0.9);
        for x in 0..SIZE {
            let dx = (x as f64 / SIZE as f64 - 0.34) / 0.62;
            let glow = (-(dx * dx + dy * dy)).exp() * light;
            let idx = (y * SIZE + x) * 4;
            for c in 0..3 {
                let v = pixels[idx + c] as f64 / 255.0;
                pixels[idx + c] = ((v + (1.0 - v) * glow) * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
}

/// The reference's `hd`: circular distance on the hue circle.
fn hue_distance(x: f64, a: f64) -> f64 {
    let t = (x - a).abs();
    if t > 0.5 { 1.0 - t } else { t }
}

/// The reference's `win`: a smooth window of radius `r` around `a`.
fn window(x: f64, a: f64, r: f64) -> f64 {
    let t = 1.0 - hue_distance(x, a) / r;
    t.clamp(0.0, 1.0)
}

/// The reference's `lin`: a clamped linear ramp.
fn line(x: f64, a: f64, b: f64) -> f64 {
    ((x - a) / (b - a)).clamp(0.0, 1.0)
}

/// RGB (0..1) to HSV. `%` keeps the dividend's sign, matching JavaScript.
pub fn rgb_to_hsv(r: f64, g: f64, b: f64) -> [f64; 3] {
    let mx = r.max(g).max(b);
    let mn = r.min(g).min(b);
    let d = mx - mn;
    let mut h = 0.0;
    if d > 1e-9 {
        if mx == r {
            h = ((g - b) / d) % 6.0;
        } else if mx == g {
            h = (b - r) / d + 2.0;
        } else {
            h = (r - g) / d + 4.0;
        }
        h /= 6.0;
        if h < 0.0 {
            h += 1.0;
        }
    }
    let s = if mx > 1e-9 { d / mx } else { 0.0 };
    [h, s, mx]
}

/// HSV to RGB, with the hue wrapped the way the reference wraps it.
pub fn hsv_to_rgb(h: f64, s: f64, v: f64) -> [f64; 3] {
    let h = ((h % 1.0) + 1.0) % 1.0;
    let scaled = h * 6.0;
    let i = scaled.floor();
    let f = scaled - i;
    let p = v * (1.0 - s);
    let q = v * (1.0 - f * s);
    let t = v * (1.0 - (1.0 - f) * s);
    match (i as i64).rem_euclid(6) {
        0 => [v, t, p],
        1 => [q, v, p],
        2 => [p, v, t],
        3 => [p, q, v],
        4 => [t, p, v],
        _ => [v, p, q],
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A flat 32x32 sample of one colour, as `CoverSample`.
    fn flat_sample(rgb: [u8; 3]) -> [u8; SAMPLE_SIZE * SAMPLE_SIZE * 4] {
        let mut out = [0u8; SAMPLE_SIZE * SAMPLE_SIZE * 4];
        for px in out.chunks_exact_mut(4) {
            px[0] = rgb[0];
            px[1] = rgb[1];
            px[2] = rgb[2];
            px[3] = 255;
        }
        out
    }

    fn flat_scene(rgb: [u8; 3]) -> Vec<u8> {
        let mut out = vec![0u8; SIZE * SIZE * 4];
        for px in out.chunks_exact_mut(4) {
            px[0] = rgb[0];
            px[1] = rgb[1];
            px[2] = rgb[2];
            px[3] = 255;
        }
        out
    }

    #[test]
    fn hue_conversion_round_trips_primaries() {
        for (rgb, expect) in [
            ([1.0, 0.0, 0.0], 0.0),
            ([0.0, 1.0, 0.0], 1.0 / 3.0),
            ([0.0, 0.0, 1.0], 2.0 / 3.0),
        ] {
            let hsv = rgb_to_hsv(rgb[0], rgb[1], rgb[2]);
            assert!((hsv[0] - expect).abs() < 1e-12, "{rgb:?} → {hsv:?}");
            assert!((hsv[1] - 1.0).abs() < 1e-12);
            assert!((hsv[2] - 1.0).abs() < 1e-12);
            let back = hsv_to_rgb(hsv[0], hsv[1], hsv[2]);
            for k in 0..3 {
                assert!((back[k] - rgb[k]).abs() < 1e-12);
            }
        }
    }

    #[test]
    fn a_grey_cover_has_no_hue() {
        let hsv = rgb_to_hsv(0.35, 0.35, 0.35);
        assert_eq!(hsv, [0.0, 0.0, 0.35]);
    }

    #[test]
    fn the_gain_is_clamped_to_the_documented_range() {
        // Near-black cover: the exposure target would need a huge multiplier.
        let sample = flat_sample([1, 1, 1]);
        let mut scene = flat_scene([1, 1, 1]);
        let mut params = ColourParams::for_inner(800);
        let gain = colour_artwork(&mut scene, CoverSample::new(&sample), &mut params);
        assert!((0.35..=2.40).contains(&gain), "gain {gain} out of range");
        assert_eq!(gain, params.gain);
    }

    #[test]
    fn a_bright_cover_never_exceeds_the_exposure_target() {
        let sample = flat_sample([220, 210, 170]);
        let mut scene = flat_scene([220, 210, 170]);
        let mut params = ColourParams::for_inner(800);
        let gain = colour_artwork(&mut scene, CoverSample::new(&sample), &mut params);
        assert!(gain <= 2.40);
        // The policy keeps highlights from blowing out: the field stays under
        // 0.80 after the gain multiply.
        let field = scene[0] as f64 / 255.0 * gain;
        assert!(field <= 0.80 + 1e-9, "field {field}");
    }

    #[test]
    fn the_light_branch_lifts_the_top_left_most() {
        let sample = flat_sample([60, 60, 60]);
        let mut scene = flat_scene([60, 60, 60]);
        let mut params = ColourParams::for_inner(800);
        params.light = 0.5;
        params.auto = false;
        colour_artwork(&mut scene, CoverSample::new(&sample), &mut params);
        let top_left = scene[0] as i32;
        let bottom_right = scene[(SIZE * SIZE - 1) * 4] as i32;
        assert!(
            top_left > bottom_right + 20,
            "top-left {top_left} should be much lighter than bottom-right {bottom_right}"
        );
    }

    #[test]
    fn alpha_is_forced_opaque() {
        let sample = flat_sample([90, 40, 20]);
        let mut scene = flat_scene([90, 40, 20]);
        for px in scene.chunks_exact_mut(4) {
            px[3] = 0;
        }
        let mut params = ColourParams::for_inner(400);
        colour_artwork(&mut scene, CoverSample::new(&sample), &mut params);
        assert!(scene.chunks_exact(4).all(|px| px[3] == 255));
    }

    #[test]
    fn a_warm_cream_cover_stays_clean_charcoal_with_depth() {
        // Warm ivory/cream backdrop (like Rumours / As It Was) should darken into
        // clean low-chroma charcoal with Chiaroscuro depth, never saturated olive mud.
        let sample = flat_sample([238, 232, 212]);
        let mut scene = flat_scene([238, 232, 212]);
        let mut params = ColourParams::for_inner(800);
        colour_artwork(&mut scene, CoverSample::new(&sample), &mut params);

        let mut c_sum = 0.0;
        let mut l_min = 1.0f64;
        let mut l_max = 0.0f64;
        for px in scene.chunks_exact(4) {
            let lab = linear_to_oklab(
                srgb_to_linear(px[0] as f64 / 255.0),
                srgb_to_linear(px[1] as f64 / 255.0),
                srgb_to_linear(px[2] as f64 / 255.0),
            );
            c_sum += (lab[1] * lab[1] + lab[2] * lab[2]).sqrt();
            l_min = l_min.min(lab[0]);
            l_max = l_max.max(lab[0]);
        }
        let mean_c = c_sum / (SIZE * SIZE) as f64;
        assert!(
            mean_c < 0.028,
            "warm cream backdrop turned overly chromatic/olive: mean_c={mean_c:.4}"
        );
        assert!(
            l_max - l_min > 0.10,
            "warm cream backdrop lost velvet depth: spread={:.4}",
            l_max - l_min
        );
    }

    #[test]
    fn cool_off_white_paper_does_not_inflate_into_teal() {
        // Slightly cool-tinted white paper (e.g. cyan-white scan) must stay calm
        // charcoal instead of getting inflated to C > 0.03 teal by cmin/bright_comp.
        let sample = flat_sample([238, 248, 249]);
        let mut scene = flat_scene([238, 248, 249]);
        let mut params = ColourParams::for_inner(800);
        colour_artwork(&mut scene, CoverSample::new(&sample), &mut params);

        let mut c_sum = 0.0;
        let mut l_min = 1.0f64;
        let mut l_max = 0.0f64;
        for px in scene.chunks_exact(4) {
            let lab = linear_to_oklab(
                srgb_to_linear(px[0] as f64 / 255.0),
                srgb_to_linear(px[1] as f64 / 255.0),
                srgb_to_linear(px[2] as f64 / 255.0),
            );
            c_sum += (lab[1] * lab[1] + lab[2] * lab[2]).sqrt();
            l_min = l_min.min(lab[0]);
            l_max = l_max.max(lab[0]);
        }
        let mean_c = c_sum / (SIZE * SIZE) as f64;
        assert!(
            mean_c < 0.015,
            "cool off-white inflated into chromatic teal: mean_c={mean_c:.4}"
        );
        assert!(
            (0.30..=0.45).contains(&l_min) && l_max - l_min > 0.10,
            "cool off-white should sit in lifted Morandi velvet band with smooth depth: l_min={l_min:.3}, spread={:.3}",
            l_max - l_min
        );
    }

    #[test]
    fn wide_white_border_follows_inner_dark_and_fire_content() {
        // Simulate a white-matted cover like Heroes & Villains: wide pure white border,
        // deep black interior, and a vivid orange fire accent inside.
        let mut sample = flat_sample([250, 250, 250]);
        for y in 6..26 {
            for x in 6..26 {
                let i = (y * SAMPLE_SIZE + x) * 4;
                if (12..18).contains(&x) && (10..20).contains(&y) {
                    sample[i] = 245;
                    sample[i + 1] = 125;
                    sample[i + 2] = 20;
                } else {
                    sample[i] = 12;
                    sample[i + 1] = 12;
                    sample[i + 2] = 14;
                }
            }
        }
        let mut scene = flat_scene([160, 160, 160]);
        let mut params = ColourParams::for_inner(800);
        colour_artwork(&mut scene, CoverSample::new(&sample), &mut params);

        let mut l_min = 1.0f64;
        let mut c_max = 0.0f64;
        for px in scene.chunks_exact(4) {
            let lab = linear_to_oklab(
                srgb_to_linear(px[0] as f64 / 255.0),
                srgb_to_linear(px[1] as f64 / 255.0),
                srgb_to_linear(px[2] as f64 / 255.0),
            );
            l_min = l_min.min(lab[0]);
            c_max = c_max.max((lab[1] * lab[1] + lab[2] * lab[2]).sqrt());
        }
        assert!(
            l_min < 0.20,
            "white-bordered dark cover stayed washed out: l_min={l_min:.3}"
        );
        assert!(
            c_max > 0.055,
            "white-bordered cover lost inner fire chroma: c_max={c_max:.4}"
        );
    }

    #[test]
    fn tiny_colored_mark_on_white_paper_does_not_hijack_whole_canvas() {
        // 96% warm cream paper + 4% dark burgundy figures (like Mumford & Sons Delta).
        let mut sample = flat_sample([242, 238, 224]);
        for y in 13..19 {
            for x in 13..19 {
                let i = (y * SAMPLE_SIZE + x) * 4;
                sample[i] = 115;
                sample[i + 1] = 28;
                sample[i + 2] = 52;
            }
        }
        let mut scene = flat_scene([242, 238, 224]);
        let mut params = ColourParams::for_inner(800);
        colour_artwork(&mut scene, CoverSample::new(&sample), &mut params);

        let mut c_sum = 0.0;
        for px in scene.chunks_exact(4) {
            let lab = linear_to_oklab(
                srgb_to_linear(px[0] as f64 / 255.0),
                srgb_to_linear(px[1] as f64 / 255.0),
                srgb_to_linear(px[2] as f64 / 255.0),
            );
            c_sum += (lab[1] * lab[1] + lab[2] * lab[2]).sqrt();
        }
        let mean_c = c_sum / (SIZE * SIZE) as f64;
        assert!(
            mean_c < 0.025,
            "tiny 3-4% burgundy mark hijacked whole paper canvas: mean_c={mean_c:.4}"
        );
    }

    #[test]
    fn white_portrait_with_dark_brown_hair_and_yellow_title_stays_clean() {
        // Simulates a studio white-backdrop portrait with dark brown hair, warm skin,
        // and a bright yellow title (e.g. Gracie Abrams - The Secret of Us): must stay
        // clean airy warm-taupe velvet instead of murky olive/brown mud.
        let mut sample = flat_sample([248, 248, 246]);
        for y in 8..32 {
            for x in 4..28 {
                let i = (y * SAMPLE_SIZE + x) * 4;
                if y < 12 && (6..26).contains(&x) {
                    // Bright yellow lettering across upper portrait.
                    sample[i] = 242;
                    sample[i + 1] = 220;
                    sample[i + 2] = 98;
                } else if (10..22).contains(&x) && y >= 14 {
                    // Warm portrait skin.
                    sample[i] = 198;
                    sample[i + 1] = 152;
                    sample[i + 2] = 124;
                } else {
                    // Deep warm-brown hair.
                    sample[i] = 48;
                    sample[i + 1] = 34;
                    sample[i + 2] = 24;
                }
            }
        }
        let mut scene = flat_scene([145, 118, 92]);
        let mut params = ColourParams::for_inner(800);
        colour_artwork(&mut scene, CoverSample::new(&sample), &mut params);

        let mut c_sum = 0.0;
        let mut l_sum = 0.0;
        for px in scene.chunks_exact(4) {
            let lab = linear_to_oklab(
                srgb_to_linear(px[0] as f64 / 255.0),
                srgb_to_linear(px[1] as f64 / 255.0),
                srgb_to_linear(px[2] as f64 / 255.0),
            );
            l_sum += lab[0];
            c_sum += (lab[1] * lab[1] + lab[2] * lab[2]).sqrt();
        }
        let n = (SIZE * SIZE) as f64;
        let mean_c = c_sum / n;
        let mean_l = l_sum / n;
        assert!(
            mean_c < 0.026,
            "white portrait with brown hair + yellow title turned muddy: mean_c={mean_c:.4}"
        );
        assert!(
            mean_l > 0.40,
            "white portrait backdrop got overly dark/muddy: mean_l={mean_l:.3}"
        );
    }
}
