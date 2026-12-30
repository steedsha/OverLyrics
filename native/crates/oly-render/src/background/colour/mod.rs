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

mod palette_flow;
#[cfg(test)]
mod tests;

use palette_flow::blend_palette_flow;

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

/// Summary metrics returned by [`colour_artwork_with_metrics`].
#[derive(Clone, Copy, Debug)]
pub struct ColourArtworkMetrics {
    pub gain: f64,
    pub mono_factor: f32,
    pub light_paper_mix: f32,
    pub stage_luma_srgb: f32,
    pub stage_ambient_rgb: [f32; 3],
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
    colour_artwork_with_metrics(pixels, cover, params).gain
}

/// Same as [`colour_artwork`], also returning monochrome factor, high-key paper
/// weight, and approximate post-shader display luminance/ambient RGB.
pub fn colour_artwork_with_metrics(
    pixels: &mut [u8],
    cover: CoverSample<'_>,
    params: &mut ColourParams,
) -> ColourArtworkMetrics {
    assert_eq!(
        pixels.len(),
        SIZE * SIZE * 4,
        "scene source must be 200x200 RGBA8"
    );
    oklch_tone_map(pixels, 1.22, 0.05);
    let flow = blend_palette_flow(pixels, cover.rgba);

    if params.light > 0.0 {
        apply_top_left_light(pixels, params.light);
    }

    if params.auto {
        params.gain = 1.0;
    }
    ColourArtworkMetrics {
        gain: params.gain,
        mono_factor: flow.mono_factor,
        light_paper_mix: flow.light_paper_mix,
        stage_luma_srgb: flow.stage_luma_srgb,
        stage_ambient_rgb: flow.stage_ambient_rgb,
    }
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
            // Keep white / off-white paper pixels in the refined mid-silver range
            // so the direct pixel blend harmonizes with the silver lobes instead of
            // dragging white covers down into dark charcoal/mud.
            let paper_l = (0.66 * l.clamp(0.76, 1.0)).clamp(0.50, 0.68);
            let ln = base_l * (1.0 - paper_px) + paper_l * paper_px;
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
        let (a_new, b_new) = if mud_shift > 0.01 && h_deg > 52.0 {
            let (sin_h, cos_h) = h_eff.sin_cos();
            (c_clamped * cos_h, c_clamped * sin_h)
        } else if c > 1e-12 {
            let scale = c_clamped / c;
            (a * scale, b * scale)
        } else {
            (0.0, 0.0)
        };
        let lin = oklab_to_linear(l_new, a_new, b_new);
        pixels[i * 4] = linear_to_srgb_u8(lin[0]);
        pixels[i * 4 + 1] = linear_to_srgb_u8(lin[1]);
        pixels[i * 4 + 2] = linear_to_srgb_u8(lin[2]);
        pixels[i * 4 + 3] = 255;
    }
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
