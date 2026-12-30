use super::color::{rgb_luma, smoothstep};

/// Maps a raw subject RGB average into a soft, restrained dark-gallery charcoal/slate
/// tone (sRGB luma ≈ 0.320, subtle chroma 0.018..0.048) matching high-contrast dark
/// gallery framing for pure-white and off-white paper covers.
pub(super) fn tune_gallery_morandi_rgb(raw: [f32; 3]) -> [f32; 3] {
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
pub(super) fn extract_subject_morandi_atmosphere(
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
