//! Per-word float curves and held-syllable long-note emphasis evaluation.

use crate::lyrics::{AmllLine, is_cjk};

use super::frame::CharEmphasisState;

pub(super) struct WordMotionGroup {
    pub(super) start_ms: i64,
    pub(super) end_ms: i64,
}

pub(super) struct SyllableEmphasis {
    pub(super) duration_ms: i64,
    pub(super) start_ms: i64,
    pub(super) threshold_ms: i64,
    pub(super) is_last_word: bool,
    /// Precomputed UTF-16 character spans `(utf16_offset, utf16_len, body_index_opt)`.
    /// `Some(body_idx)` for letters that ride the left-to-right held-note wave;
    /// `None` for surrounding punctuation (e.g. `)` or `,`) so punctuation stays calm.
    pub(super) chars: Vec<(u32, u32, Option<usize>)>,
    pub(super) body_char_count: usize,
}

pub(super) fn smoothstep01(x: f32) -> f32 {
    let t = x.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Exact CSS `ease-out` (`cubic-bezier(0, 0, 0.58, 1)`) matching classic `PlainFloat`.
pub(super) fn css_ease_out(t: f32) -> f32 {
    let x = t.clamp(0.0, 1.0);
    if x <= 0.0 || x >= 1.0 {
        return x;
    }
    let mut u = x.sqrt();
    for _ in 0..6 {
        let inv = 1.0 - u;
        let bx = (3.0 * inv * 0.58 + u) * u * u;
        let dbx = 3.0 * u * (2.0 * 0.58 * inv + u * (1.0 - 0.58));
        if dbx.abs() < 1e-6 {
            break;
        }
        u = (u - (bx - x) / dbx).clamp(0.0, 1.0);
    }
    u * u * (3.0 - 2.0 * u)
}

/// C¹-continuous asymmetric cosine ocean-swell arch on `[0, 1]`.
/// Rises smoothly from `0 -> 1` over `[0, u_peak]` with zero start/crest velocity,
/// and settles gracefully from `1 -> 0` over `[u_peak, 1]` with zero dead plateau.
pub(super) fn skewed_cosine_wave(u: f32, u_peak: f32) -> f32 {
    if u <= 0.0 || u >= 1.0 {
        return 0.0;
    }
    let peak = u_peak.clamp(0.15, 0.85);
    if u <= peak {
        let p = u / peak;
        0.5 - 0.5 * (p * std::f32::consts::PI).cos()
    } else {
        let q = (u - peak) / (1.0 - peak);
        0.5 + 0.5 * (q * std::f32::consts::PI).cos()
    }
}

fn is_emphasis_punct(ch: char) -> bool {
    ch.is_whitespace()
        || matches!(
            ch,
            ',' | '.' | '!' | '?' | ';' | ':' | '(' | ')' | '[' | ']' | '"' | '\'' | '—' | '–'
                | '-' | '…' | '，' | '。' | '！' | '？' | '（' | '）' | '、' | '「' | '」'
        )
}

pub(super) fn build_word_motion_groups(
    line: &AmllLine,
    long_syllable_ms: i64,
) -> (Vec<WordMotionGroup>, Vec<usize>, Vec<Option<SyllableEmphasis>>) {
    let mut groups: Vec<WordMotionGroup> = Vec::new();
    let mut word_to_group: Vec<usize> = Vec::with_capacity(line.words.len());

    for (wi, w) in line.words.iter().enumerate() {
        let starts_ws = w.word.chars().next().is_some_and(char::is_whitespace);
        let has_cjk = w.word.chars().any(is_cjk);
        let join_prev = if wi == 0 || starts_ws || has_cjk {
            false
        } else {
            let prev = &line.words[wi - 1].word;
            let prev_ends_ws = prev.chars().last().is_some_and(char::is_whitespace);
            let prev_cjk = prev.chars().any(is_cjk);
            !prev_ends_ws && !prev_cjk && !prev.trim().is_empty() && !w.word.trim().is_empty()
        };

        if join_prev {
            let g_idx = groups.len() - 1;
            groups[g_idx].end_ms = groups[g_idx].end_ms.max(w.end_time);
            word_to_group.push(g_idx);
        } else {
            let g_idx = groups.len();
            groups.push(WordMotionGroup {
                start_ms: w.start_time,
                end_ms: w.end_time,
            });
            word_to_group.push(g_idx);
        }
    }

    if !line.word_timed {
        let word_emphasis = (0..line.words.len()).map(|_| None).collect();
        return (groups, word_to_group, word_emphasis);
    }

    let last_non_ws = line
        .words
        .iter()
        .rposition(|w| !w.word.trim().is_empty());

    // Build per-syllable long-note emphasis honoring `long_syllable_ms` without
    // locking out user slider values down to 400ms, while still rejecting rapid
    // long spoken words (`underestimate` 13ch, `breathless` 10ch @ 107ms/ch).
    let mut word_emphasis = Vec::with_capacity(line.words.len());
    for (wi, w) in line.words.iter().enumerate() {
        let syl_dur = (w.end_time - w.start_time).max(0);
        let is_last_word = last_non_ws == Some(wi);
        let stripped = w.word.trim_matches(is_emphasis_punct);
        let eff_chars = stripped.chars().count();
        let has_cjk = stripped.chars().any(is_cjk);
        let emp = if eff_chars == 0 {
            None
        } else {
            let (eligible, eff_threshold) = if has_cjk {
                let th = if is_last_word {
                    (long_syllable_ms - 100).max(350)
                } else {
                    long_syllable_ms.max(350)
                };
                let max_chars = if is_last_word { 4 } else { 3 };
                (eff_chars <= max_chars && syl_dur >= th, th)
            } else {
                let th = if is_last_word {
                    (long_syllable_ms - 100).max(350)
                } else {
                    long_syllable_ms.max(350)
                };
                let min_ms_per_char = if is_last_word { 110.0 } else { 130.0 };
                let ms_per_char = syl_dur as f64 / eff_chars as f64;
                // Allow longer held words (e.g. `bloodstream`, 11 chars) to emphasize cohesively
                // while ms_per_char still blocks rapid spoken words.
                (
                    eff_chars <= 14 && syl_dur >= th && ms_per_char >= min_ms_per_char,
                    th,
                )
            };
            if eligible {
                let mut chars = Vec::new();
                let mut utf16_off: u32 = 0;
                let mut body_idx: usize = 0;
                for ch in w.word.chars() {
                    let ulen = ch.len_utf16() as u32;
                    if !ch.is_whitespace() {
                        if is_emphasis_punct(ch) {
                            chars.push((utf16_off, ulen, None));
                        } else {
                            chars.push((utf16_off, ulen, Some(body_idx)));
                            body_idx += 1;
                        }
                    }
                    utf16_off += ulen;
                }
                Some(SyllableEmphasis {
                    duration_ms: syl_dur,
                    start_ms: w.start_time,
                    threshold_ms: eff_threshold,
                    is_last_word,
                    chars,
                    body_char_count: body_idx,
                })
            } else {
                None
            }
        };
        word_emphasis.push(emp);
    }

    // Promote multi-syllable Latin words (e.g. Apple Music `e`+`nou`+`gh?`) so the
    // entire cohesive word rides one continuous left-to-right character wave and
    // shares the same center/duration as a single-token word (`enough?`).
    let mut group_counts = vec![0usize; groups.len()];
    let mut group_has_emp = vec![false; groups.len()];
    let mut group_body_totals = vec![0usize; groups.len()];
    for (wi, &g_idx) in word_to_group.iter().enumerate() {
        group_counts[g_idx] += 1;
        if word_emphasis[wi].is_some() {
            group_has_emp[g_idx] = true;
        }
        group_body_totals[g_idx] += line.words[wi]
            .word
            .chars()
            .filter(|&ch| !ch.is_whitespace() && !is_emphasis_punct(ch))
            .count();
    }
    let last_group = last_non_ws.map(|wi| word_to_group[wi]);
    let mut group_body_cursor = vec![0usize; groups.len()];
    for (wi, &g_idx) in word_to_group.iter().enumerate() {
        if group_counts[g_idx] <= 1 || !group_has_emp[g_idx] {
            continue;
        }
        let total_body = group_body_totals[g_idx];
        if total_body == 0 || total_body > 14 {
            continue;
        }
        let has_cjk = line.words[wi].word.chars().any(is_cjk);
        if has_cjk {
            continue;
        }
        let g = &groups[g_idx];
        let g_is_last = last_group == Some(g_idx);
        let g_th = if g_is_last {
            (long_syllable_ms - 100).max(350)
        } else {
            long_syllable_ms.max(350)
        };
        let mut chars = Vec::new();
        let mut utf16_off: u32 = 0;
        for ch in line.words[wi].word.chars() {
            let ulen = ch.len_utf16() as u32;
            if !ch.is_whitespace() {
                if is_emphasis_punct(ch) {
                    chars.push((utf16_off, ulen, None));
                } else {
                    let bi = group_body_cursor[g_idx];
                    group_body_cursor[g_idx] += 1;
                    chars.push((utf16_off, ulen, Some(bi)));
                }
            }
            utf16_off += ulen;
        }
        word_emphasis[wi] = Some(SyllableEmphasis {
            duration_ms: (g.end_ms - g.start_ms).max(0),
            start_ms: g.start_ms,
            threshold_ms: g_th,
            is_last_word: g_is_last,
            chars,
            body_char_count: total_body,
        });
    }

    (groups, word_to_group, word_emphasis)
}

/// Evaluates held-syllable emphasis in place, reusing `char_emphasis` capacity.
#[allow(clippy::too_many_arguments)]
pub(super) fn eval_syllable_emphasis(
    emp: &SyllableEmphasis,
    playhead_ms: f64,
    is_bg: bool,
    motion_live: bool,
    line_settle: f32,
    word_lift_scale: f32,
    lift_em: &mut f32,
    w_scale: &mut f32,
    glow_alpha: &mut f32,
    glow_blur_em: &mut f32,
    char_emphasis: &mut Vec<CharEmphasisState>,
) {
    let base_lift_em = *lift_em;
    let elapsed_w = playhead_ms - emp.start_ms as f64;
    let held_ms = emp.duration_ms as f64;
    let tail_ms = if emp.is_last_word { 640.0 } else { 420.0 };
    let total_window_ms = held_ms + tail_ms;
    if elapsed_w <= 0.0 || elapsed_w >= total_window_ms {
        return;
    }

    let soft_floor_ms = (emp.threshold_ms as f64 - 160.0).max(0.0);
    let excess = ((held_ms - soft_floor_ms) / 1650.0).clamp(0.0, 1.0) as f32;
    let intensity = (0.28 + 0.72 * excess).clamp(0.0, 1.0);
    let last_mult = if emp.is_last_word { 1.0 } else { 0.82 };
    let bg_mult = if is_bg { 0.68 } else { 1.0 };
    let strength = intensity * last_mult * bg_mult;
    if strength <= 0.002 {
        return;
    }

    let word_u = (elapsed_w / total_window_ms).clamp(0.0, 1.0) as f32;
    let word_wave = skewed_cosine_wave(word_u, 0.34);
    let rise_ms = (held_ms * 0.30).clamp(220.0, 460.0);
    let rise_env = smoothstep01((elapsed_w / rise_ms) as f32);
    let release_start = held_ms * 0.84;
    let release_span = (total_window_ms - release_start).max(260.0);
    let fall_env = 1.0 - smoothstep01(((elapsed_w - release_start) / release_span) as f32);
    let word_sustain = rise_env * fall_env;

    let lift_mult = 0.72 + 0.38 * word_lift_scale;
    // Emphasize a graceful slow vertical lift & subtle 3D pop (Apple Music style)
    // instead of relying purely on harsh glow bloom.
    let scale_boost = (word_wave * strength * 0.056 * line_settle).min(0.062);
    if motion_live {
        *w_scale = 1.0 + scale_boost;
        *lift_em = base_lift_em - word_wave * strength * 0.068 * lift_mult * line_settle;
    }
    *glow_alpha = ((0.52 * word_sustain + 0.48 * word_wave) * strength * 0.82).min(0.90);
    if *glow_alpha > 0.005 {
        *glow_blur_em = 0.24;
    }

    if emp.body_char_count >= 2 && (motion_live || *glow_alpha > 0.005) {
        let n = emp.body_char_count as f64;
        let center_idx = (n - 1.0) * 0.5;
        let total_stagger = (held_ms * 0.24).clamp(150.0, 520.0);
        let step_delay = total_stagger / n;
        let mut max_char_glow = 0.0_f32;
        if char_emphasis.capacity() < emp.chars.len() {
            char_emphasis.reserve(emp.chars.len() - char_emphasis.len());
        }

        for &(utf16_offset, utf16_len, body_idx_opt) in &emp.chars {
            let Some(bi) = body_idx_opt else {
                char_emphasis.push(CharEmphasisState {
                    utf16_offset,
                    utf16_len,
                    shift_x_em: 0.0,
                    lift_em: if motion_live { base_lift_em } else { 0.0 },
                    scale: 1.0,
                    glow_alpha: 0.0,
                });
                continue;
            };
            let c_delay = step_delay * bi as f64;
            let c_elapsed = elapsed_w - c_delay;
            let c_total_dur = (total_window_ms - c_delay).max(480.0);
            if c_elapsed <= 0.0 || c_elapsed >= c_total_dur {
                char_emphasis.push(CharEmphasisState {
                    utf16_offset,
                    utf16_len,
                    shift_x_em: 0.0,
                    lift_em: if motion_live { base_lift_em } else { 0.0 },
                    scale: 1.0,
                    glow_alpha: 0.0,
                });
                continue;
            }

            let u = (c_elapsed / c_total_dur).clamp(0.0, 1.0) as f32;
            let wave = skewed_cosine_wave(u, 0.32);

            let c_glow_rise_ms = (c_total_dur * 0.22).clamp(220.0, 480.0);
            let c_glow_rise = smoothstep01((c_elapsed / c_glow_rise_ms) as f32);
            let c_rel_start = (held_ms - c_delay).max(200.0) * 0.82;
            let c_rel_span = (c_total_dur - c_rel_start).max(260.0);
            let c_glow_fall =
                1.0 - smoothstep01(((c_elapsed - c_rel_start) / c_rel_span) as f32);
            let c_glow_sustain = c_glow_rise * c_glow_fall;

            let c_scale = if motion_live {
                1.0 + wave * strength * 0.052 * line_settle
            } else {
                1.0
            };
            let c_lift = if motion_live {
                base_lift_em - wave * strength * 0.095 * lift_mult * line_settle
            } else {
                0.0
            };
            let c_shift_x = if motion_live {
                ((bi as f64 - center_idx) as f32) * 0.011 * wave * strength * line_settle
            } else {
                0.0
            };
            let c_glow = ((0.55 * c_glow_sustain + 0.45 * wave) * strength * 0.94).min(0.96);
            max_char_glow = max_char_glow.max(c_glow);

            char_emphasis.push(CharEmphasisState {
                utf16_offset,
                utf16_len,
                shift_x_em: c_shift_x,
                lift_em: c_lift,
                scale: c_scale,
                glow_alpha: c_glow,
            });
        }
        *glow_alpha = (*glow_alpha).max(max_char_glow);
        if *glow_alpha > 0.005 {
            *glow_blur_em = 0.24;
        }
    }
}
