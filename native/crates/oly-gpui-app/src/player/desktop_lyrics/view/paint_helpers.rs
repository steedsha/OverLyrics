use super::*;

pub(super) struct VertMeasureCache {
    pub(super) text: String,
    pub(super) font_bits: u32,
    pub(super) weight_bits: u32,
    pub(super) measured: Arc<(Vec<VerticalToken>, Vec<f32>, f32)>,
}

impl VertMeasureCache {
    pub(super) fn matches(&self, text: &str, font_size: f32, weight: f32) -> bool {
        self.text == text
            && self.font_bits == font_size.to_bits()
            && self.weight_bits == weight.to_bits()
    }
}

impl DesktopLyricsView {
    pub(super) fn shape_single_line(
        &mut self,
        row: &Row,
        display: &Display,
        base_font: f32,
        max_w: f32,
        auto_scroll: bool,
    ) -> Option<Arc<RowLines>> {
        let mut d = *display;
        d.show_translation = false;
        d.show_romanization = false;
        d.balanced = false;

        if auto_scroll {
            let mut m = crate::player::model::metrics(HORIZ_W, HORIZ_H, (1920.0, 1080.0), false, &d);
            m.font = base_font;
            m.line_height = base_font * d.line_height_em.max(1.15);
            return self.shaper.row(row, &m, &d, 4096.0, 0xD100).ok();
        }

        let mut fs = base_font;
        for _ in 0..3 {
            let mut m = crate::player::model::metrics(HORIZ_W, HORIZ_H, (1920.0, 1080.0), false, &d);
            m.font = fs;
            m.line_height = fs * d.line_height_em.max(1.15);
            let probe = self.shaper.row(row, &m, &d, 4096.0, 0xD100).ok()?;
            let natural_w = probe
                .lines
                .first()
                .map(|l| f32::from(l.layout.width))
                .unwrap_or(0.0);
            if natural_w <= max_w || fs <= 14.0 {
                return Some(probe);
            }
            let upper = (fs - 1.0).max(14.0);
            fs = (fs * (max_w / natural_w) * 0.96).clamp(14.0, upper);
        }
        let mut m = crate::player::model::metrics(HORIZ_W, HORIZ_H, (1920.0, 1080.0), false, &d);
        m.font = fs;
        m.line_height = fs * d.line_height_em.max(1.15);
        self.shaper.row(row, &m, &d, max_w.max(200.0), 0xD101).ok()
    }
}

pub(in crate::player::desktop_lyrics) fn word_progress(pos_ms: f64, start_ms: f64, end_ms: f64) -> f32 {
    if !pos_ms.is_finite() || !start_ms.is_finite() || !end_ms.is_finite() {
        return 0.0;
    }
    if end_ms <= start_ms {
        return if pos_ms >= start_ms { 1.0 } else { 0.0 };
    }
    ((pos_ms - start_ms) / (end_ms - start_ms)).clamp(0.0, 1.0) as f32
}

pub(super) fn measure_vertical_steps(
    window: &Window,
    tokens: &[VerticalToken],
    fs: f32,
    weight: f32,
) -> (Vec<f32>, f32) {
    let mut steps = Vec::with_capacity(tokens.len());
    let mut total = 0.0_f32;
    let run_fs = fs * 0.92;
    for (i, tok) in tokens.iter().enumerate() {
        let next_is_latin = matches!(tokens.get(i + 1), Some(VerticalToken::RotatedRun { .. }));
        let prev_is_latin = i > 0 && matches!(tokens.get(i - 1), Some(VerticalToken::RotatedRun { .. }));
        let step = match tok {
            VerticalToken::Space => fs * 0.42,
            VerticalToken::UprightChar { .. } => fs * 1.06,
            VerticalToken::RotatedRun { text, .. } => {
                let layout = cached_vertical_shape(window, text, run_fs, weight);
                let gw = f32::from(layout.width);
                // Adjacent RotatedRuns without Space belong to the same multi-syllable English word:
                // keep exact glyph width with zero extra gap so long words never split apart.
                if next_is_latin || prev_is_latin {
                    gw.max(1.0)
                } else {
                    gw.max(fs * 0.45) + fs * 0.08
                }
            }
        };
        steps.push(step);
        total += step;
    }
    (steps, total)
}

pub fn compute_vertical_scroll_target(
    tokens: &[VerticalToken],
    steps: &[f32],
    total_h: f32,
    vis_h: f32,
    playhead_ms: f64,
    row_start_ms: f64,
    row_dur_ms: f64,
    word_timed: bool,
) -> f32 {
    if total_h <= vis_h || tokens.is_empty() {
        return 0.0;
    }
    let max_scroll = (total_h - vis_h).max(0.0);
    if word_timed {
        let mut cur_y = 0.0_f32;
        let mut focus_y: Option<f32> = None;
        let mut first_start = f64::INFINITY;
        for (tok, &step) in tokens.iter().zip(steps.iter()) {
            let timing = match tok {
                VerticalToken::UprightChar { start_ms, end_ms, .. }
                | VerticalToken::RotatedRun { start_ms, end_ms, .. } => Some((*start_ms, *end_ms)),
                VerticalToken::Space => None,
            };
            if let Some((s, e)) = timing {
                if first_start.is_infinite() {
                    first_start = s;
                }
                if playhead_ms < e {
                    let p = word_progress(playhead_ms, s, e);
                    focus_y = Some(cur_y + step * p);
                    break;
                }
            }
            cur_y += step;
        }
        let fy = if let Some(y) = focus_y {
            y
        } else if playhead_ms <= first_start {
            0.0
        } else {
            total_h
        };
        (fy - vis_h * 0.44).clamp(0.0, max_scroll)
    } else {
        let prog = paint::line_progress(playhead_ms, row_start_ms, row_dur_ms).clamp(0.0, 1.0);
        let adj = ((prog - 0.10) / 0.78).clamp(0.0, 1.0);
        max_scroll * smoothstep01(adj)
    }
}

/// Paints a single-column vertical lyric line at constant font size:
/// CJK upright, Latin/English rotated 90° clockwise, short lines centered,
/// overflowing lines smoothly scrolled with soft top/bottom edge fade.
#[allow(clippy::too_many_arguments)]
fn cached_vertical_shape(
    window: &Window,
    text: &str,
    font_size: f32,
    weight: f32,
) -> Arc<gpui::LineLayout> {
    use std::hash::{Hash, Hasher};
    thread_local! {
        static CACHE: std::cell::RefCell<HashMap<(u64, u32, u32), Vec<(SharedString, Arc<gpui::LineLayout>)>>> =
            std::cell::RefCell::new(HashMap::with_capacity(256));
    }
    let mut hasher = std::collections::hash_map::DefaultHasher::new();
    text.hash(&mut hasher);
    let bucket_key = (hasher.finish(), font_size.to_bits(), weight.to_bits());
    CACHE.with(|cell| {
        let mut map = cell.borrow_mut();
        if let Some(bucket) = map.get(&bucket_key) {
            if let Some((_, hit)) = bucket.iter().find(|(s, _)| s.as_ref() == text) {
                return Arc::clone(hit);
            }
        }
        let owned = SharedString::from(text.to_string());
        let run = chrome::text_run(owned.len(), weight, Hsla::white());
        let shaped = window.text_system().layout_line(
            &owned,
            px(font_size),
            &[run],
            None,
        );
        if map.len() >= 512 && !map.contains_key(&bucket_key) {
            if let Some(&victim) = map.keys().next() {
                map.remove(&victim);
            }
        }
        let bucket = map.entry(bucket_key).or_default();
        if bucket.len() >= 8 {
            bucket.remove(0);
        }
        bucket.push((owned, Arc::clone(&shaped)));
        shaped
    })
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_vertical_text_column(
    window: &mut Window,
    col_cx: f32,
    win_h: f32,
    row: &Row,
    shaped: Option<&RowLines>,
    display: &Display,
    playhead_ms: f64,
    base_font: f32,
    text_rgb: u32,
    base_alpha: f32,
    fade: f32,
    scroll_y: f32,
    premeasured: Option<&(Vec<VerticalToken>, Vec<f32>, f32)>,
    top_aligned: bool,
) {
    let owned_measured;
    let (tokens, steps, total_h): (&[VerticalToken], &[f32], f32) = if let Some((t, s, h)) = premeasured {
        if t.is_empty() {
            return;
        }
        (t.as_slice(), s.as_slice(), *h)
    } else {
        let t = tokenize_vertical_row(row);
        if t.is_empty() {
            return;
        }
        let (s, h) = measure_vertical_steps(window, &t, base_font, display.weight);
        owned_measured = (t, s, h);
        (&owned_measured.0, &owned_measured.1, owned_measured.2)
    };

    let fs = base_font;
    let vis_top = 18.0_f32;
    let vis_bottom = (win_h - 18.0).max(vis_top + 60.0);
    let vis_h = (vis_bottom - vis_top).max(60.0);
    let overflowing = total_h > vis_h;
    let mut cur_y = if overflowing {
        vis_top - scroll_y.clamp(0.0, (total_h - vis_h).max(0.0))
    } else if top_aligned {
        vis_top
    } else {
        vis_top + (vis_h - total_h) * 0.5
    };

    let sf = window.scale_factor();
    let dark_text = is_dark_color(text_rgb);
    let shadow_alpha_scale = if dark_text { 0.18 } else { DESKTOP_DROP_SHADOW };
    let shadow_rgb = 0x000000_u32;
    let glow_rgb = text_rgb;
    let elapsed_line = shaped.map(|s| playhead_ms - s.line_start_ms).unwrap_or(0.0);
    let word_timed = row.word_timed || shaped.is_some_and(|s| s.word_timed);
    let dark_a = (display.unplayed.max(0.52) * base_alpha * fade).clamp(0.0, 1.0);
    let bright_a = (base_alpha * fade).clamp(0.0, 1.0);
    let fade_band = 36.0_f32;
    let edge_fade = |y_pos: f32| -> f32 {
        if !overflowing {
            return 1.0;
        }
        let top_a = ((y_pos - vis_top) / fade_band).clamp(0.0, 1.0);
        let bot_a = ((vis_bottom - y_pos) / fade_band).clamp(0.0, 1.0);
        smoothstep01(top_a.min(bot_a))
    };

    let sample_amll_motion =
        |word_source: usize, char_index: usize, start_ms: f64, end_ms: f64| -> (f32, f32, f32, f32) {
            let Some(s) = shaped else {
                return (1.0, 0.0, 0.0, 0.0);
            };
            if !s.word_timed || elapsed_line < 0.0 {
                return (1.0, 0.0, 0.0, 0.0);
            }
            if let Some(Some(plan)) = s.emphasis.get(word_source) {
                if let Some(ch) = plan.chars.get(char_index) {
                    let glow_t = (elapsed_line - ch.word_delay) / plan.glow_duration.max(1.0);
                    let float_t =
                        (elapsed_line - plan.float_delay(ch)) / plan.float_duration.max(1.0);
                    let lift = if float_t > 0.0 {
                        sample_float(&ch.float, float_t.clamp(0.0, 1.0)) as f32
                    } else {
                        0.0
                    };
                    if glow_t > 0.0 {
                        let g = sample_glow(&ch.glow, glow_t.clamp(0.0, 1.0));
                        let ramp = ch.glow.first().map_or(1.0, |first| {
                            if first.offset > 0.0 && glow_t < first.offset {
                                (glow_t / first.offset).clamp(0.0, 1.0)
                            } else {
                                1.0
                            }
                        }) as f32;
                        let sc = 1.0 + (g.scale as f32 - 1.0) * ramp;
                        let glow = g.shadow_alpha as f32 * ramp * fade * base_alpha;
                        let blur = g.shadow_blur_em as f32 * fs;
                        return (sc, lift * fs, glow, blur);
                    }
                    return (1.0, lift * fs, 0.0, 0.0);
                }
            }
            let lift = PlainFloat::new(start_ms, end_ms, s.line_start_ms, s.is_bg);
            let dy = lift.lift_at((elapsed_line - lift.delay_ms) / lift.duration_ms) as f32 * fs;
            (1.0, dy, 0.0, 0.0)
        };

    for (tok, &step_h) in tokens.iter().zip(steps.iter()) {
        if overflowing && (cur_y + step_h < vis_top - 12.0 || cur_y > vis_bottom + 12.0) {
            cur_y += step_h;
            continue;
        }
        match tok {
            VerticalToken::Space => {}
            VerticalToken::UprightChar {
                ch,
                word_source,
                char_index,
                start_ms,
                end_ms,
            } => {
                let ea = edge_fade(cur_y + step_h * 0.5);
                if ea <= 0.005 {
                    cur_y += step_h;
                    continue;
                }
                let p = if word_timed {
                    word_progress(playhead_ms, *start_ms, *end_ms)
                } else {
                    1.0
                };
                let alpha = (dark_a + (bright_a - dark_a) * p) * ea;
                let (sc, lift_px, glow, blur) =
                    sample_amll_motion(*word_source, *char_index, *start_ms, *end_ms);
                let color = Hsla::from(gpui::rgb(text_rgb)).opacity(alpha);
                let layout = cached_vertical_shape(window, &ch.to_string(), fs, display.weight);
                let gw = f32::from(layout.width);
                let ascent = f32::from(layout.ascent);
                let descent = f32::from(layout.descent);
                let gx = col_cx - gw * 0.5;
                let baseline = cur_y + (step_h + ascent - descent) * 0.5;
                let cx = col_cx;
                let cy = cur_y + step_h * 0.5;
                let tx = (1.0 - sc) * cx;
                let ty = (1.0 - sc) * cy + lift_px * 0.55;
                let transform = TransformationMatrix {
                    rotation_scale: [[sc, 0.0], [0.0, sc]],
                    translation: [tx * sf, ty * sf],
                };
                for r in &layout.runs {
                    for g in &r.glyphs {
                        let origin = point(px(gx) + g.position.x, px(baseline) + g.position.y);
                        #[cfg(target_os = "windows")]
                        {
                            let mut st = transform;
                            st.translation[1] += if dark_text { 1.0 * sf } else { 1.5 * sf };
                            let _ = window.paint_lyric_glyph(
                                origin,
                                r.font_id,
                                g.id,
                                px(fs),
                                Hsla::from(gpui::rgb(shadow_rgb))
                                    .opacity((shadow_alpha_scale * alpha).clamp(0.0, 0.85)),
                                st,
                                [0.0; 4],
                                [0.0; 4],
                                2,
                            );
                            if glow * ea > 0.002 && blur > 0.0 {
                                let _ = window.paint_lyric_glyph(
                                    origin,
                                    r.font_id,
                                    g.id,
                                    px(fs),
                                    Hsla::from(gpui::rgb(glow_rgb)).opacity(glow * ea),
                                    transform,
                                    [0.0; 4],
                                    [0.0; 4],
                                    crate::player::paint::quantize_glow_blur(blur * sf * 1.5),
                                );
                            }
                            let _ = window.paint_lyric_glyph(
                                origin,
                                r.font_id,
                                g.id,
                                px(fs),
                                color,
                                transform,
                                [0.0; 4],
                                [0.0; 4],
                                0,
                            );
                        }
                        #[cfg(not(target_os = "windows"))]
                        {
                            let _ = window.paint_glyph(origin, r.font_id, g.id, px(fs), color);
                        }
                    }
                }
            }
            VerticalToken::RotatedRun {
                text,
                word_source,
                start_ms,
                end_ms,
            } => {
                let run_fs = fs * 0.92;
                let (sc, lift_px, glow, blur) =
                    sample_amll_motion(*word_source, 0, *start_ms, *end_ms);
                let layout = cached_vertical_shape(window, text, run_fs, display.weight);
                let gw = f32::from(layout.width);
                let ascent = f32::from(layout.ascent);
                let descent = f32::from(layout.descent);
                let cx = col_cx;
                let cy = cur_y + step_h * 0.5;
                let gx = cx - gw * 0.5;
                let baseline = cy + (ascent - descent) * 0.5;
                let px_d = cx * sf;
                let py_d = cy * sf;
                // 90° clockwise rotation in HLSL column-major float2x2 (tops face right, reads top-to-bottom)
                let transform = TransformationMatrix {
                    rotation_scale: [[0.0, -sc], [sc, 0.0]],
                    translation: [px_d + sc * py_d, py_d - sc * px_d + lift_px * 0.45 * sf],
                };
                let span = (*end_ms - *start_ms).max(1.0);
                for r in &layout.runs {
                    for g in &r.glyphs {
                        let gx_pos = f32::from(g.position.x);
                        let rot_y = cy + (gx + gx_pos - cx) * sc;
                        let ea = if overflowing {
                            edge_fade(rot_y)
                        } else {
                            1.0
                        };
                        if ea <= 0.01 {
                            continue;
                        }
                        let gp = if word_timed {
                            let frac = if gw > 1.0 {
                                (gx_pos / gw).clamp(0.0, 1.0) as f64
                            } else {
                                0.0
                            };
                            let gs = *start_ms + span * frac;
                            let ge = (gs + span * 0.25).min(*end_ms).max(gs + 1.0);
                            word_progress(playhead_ms, gs, ge)
                        } else {
                            1.0
                        };
                        let alpha = (dark_a + (bright_a - dark_a) * gp) * ea;
                        let color = Hsla::from(gpui::rgb(text_rgb)).opacity(alpha);
                        let origin = point(px(gx) + g.position.x, px(baseline) + g.position.y);
                        #[cfg(target_os = "windows")]
                        {
                            // Suppress drop shadow on very faint edge glyphs so they never appear as dark blobs.
                            if alpha >= 0.14 {
                                let mut st = transform;
                                st.translation[1] += if dark_text { 1.0 * sf } else { 1.5 * sf };
                                let sa = (shadow_alpha_scale * alpha * alpha.min(1.0)).clamp(0.0, 0.85);
                                let _ = window.paint_lyric_glyph(
                                    origin,
                                    r.font_id,
                                    g.id,
                                    px(run_fs),
                                    Hsla::from(gpui::rgb(shadow_rgb)).opacity(sa),
                                    st,
                                    [0.0; 4],
                                    [0.0; 4],
                                    2,
                                );
                            }
                            if glow * ea > 0.002 && blur > 0.0 {
                                let _ = window.paint_lyric_glyph(
                                    origin,
                                    r.font_id,
                                    g.id,
                                    px(run_fs),
                                    Hsla::from(gpui::rgb(glow_rgb)).opacity(glow * ea),
                                    transform,
                                    [0.0; 4],
                                    [0.0; 4],
                                    (blur * sf * 1.5).ceil().clamp(1.0, 64.0) as u16,
                                );
                            }
                            let _ = window.paint_lyric_glyph(
                                origin,
                                r.font_id,
                                g.id,
                                px(run_fs),
                                color,
                                transform,
                                [0.0; 4],
                                [0.0; 4],
                                0,
                            );
                        }
                        #[cfg(not(target_os = "windows"))]
                        {
                            let _ = window.paint_glyph(origin, r.font_id, g.id, px(run_fs), color);
                        }
                    }
                }
            }
        }
        cur_y += step_h;
    }
}

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_horiz_translation(
    window: &mut Window,
    text: &str,
    win_w: f32,
    y_top: f32,
    font_size: f32,
    text_rgb: u32,
    alpha: f32,
    auto_scroll: bool,
    scroll_x: f32,
) {
    let trimmed = text.trim();
    if trimmed.is_empty() || alpha <= 0.01 {
        return;
    }
    let pad_x = 24.0_f32;
    let max_w = (win_w - pad_x * 2.0).max(200.0);
    let (raw_w, _) = chrome::measure(window, trimmed, font_size, 500.0);
    let (fs, tw) = if !auto_scroll && raw_w > max_w && raw_w > 1.0 {
        let shrunk = (font_size * (max_w / raw_w)).clamp(11.0, font_size);
        let (w, _) = chrome::measure(window, trimmed, shrunk, 500.0);
        (shrunk, w)
    } else {
        (font_size, raw_w)
    };
    let overflowing = auto_scroll && tw > max_w;
    let x = if overflowing {
        pad_x - scroll_x.clamp(0.0, (tw - max_w).max(0.0))
    } else {
        ((win_w - tw) * 0.5).max(pad_x)
    };
    let dark_text = is_dark_color(text_rgb);
    let shadow_a = if dark_text {
        (0.18 * alpha).clamp(0.0, 0.22)
    } else {
        (0.62 * alpha).clamp(0.0, 0.85)
    };
    let draw = |window: &mut Window| {
        chrome::paint_text(
            window,
            trimmed,
            x,
            y_top + if dark_text { 0.8 } else { 1.2 },
            fs,
            500.0,
            Hsla::from(gpui::rgb(0x000000)).opacity(shadow_a),
        );
        chrome::paint_text(
            window,
            trimmed,
            x,
            y_top,
            fs,
            500.0,
            Hsla::from(gpui::rgb(text_rgb)).opacity(alpha),
        );
    };
    if overflowing {
        window.with_content_mask(
            Some(ContentMask {
                bounds: gpui::bounds(
                    point(px(pad_x), px((y_top - 4.0).max(0.0))),
                    gpui::size(px(max_w), px(fs * 1.6 + 8.0)),
                ),
            }),
            draw,
        );
    } else {
        draw(window);
    }
}

/// Strictly forward-monotonic sliding window of at most `max_lines` (1..=3) visible rows:
/// 1. Keeps currently active rows (lead vocal + overlapping next lead + active harmony).
/// 2. Fills remaining slots strictly forward with upcoming rows (never re-inserting an
///    already-finished row back at the top when overlapping vocals finish or at end-of-track).
pub(in crate::player::desktop_lyrics) fn select_amll_multi_indices(
    rows: &[Row],
    active_idx: Option<usize>,
    pos_ms: f64,
    max_lines: usize,
) -> Vec<usize> {
    let cap = max_lines.clamp(1, 3);
    if rows.is_empty() {
        return Vec::new();
    }
    let mut selected: Vec<usize> = Vec::with_capacity(cap + 2);
    for (idx, r) in rows.iter().enumerate() {
        if r.text.trim().is_empty() {
            continue;
        }
        // Unified lead/tail window for main & harmony rows so a harmony row never
        // activates earlier than its parent main line and evicts it.
        let active = pos_ms >= r.start_ms - 120.0 && pos_ms <= r.end_ms + 300.0;
        if active {
            if r.is_bg {
                // Ensure an active harmony row never orphans/skips its immediately preceding
                // parent main line (e.g., if TTML harmony starts at or slightly before main).
                if let Some(parent_idx) = rows[..idx]
                    .iter()
                    .enumerate()
                    .rev()
                    .find(|(_, pr)| !pr.is_bg && !pr.text.trim().is_empty())
                    .filter(|(_, pr)| pr.group == r.group || (r.start_ms - pr.start_ms).abs() <= 1500.0)
                    .map(|(pi, _)| pi)
                {
                    if !selected.contains(&parent_idx) && pos_ms <= rows[parent_idx].end_ms + 300.0 {
                        selected.push(parent_idx);
                    }
                }
            }
            if !selected.contains(&idx) {
                selected.push(idx);
            }
        }
    }
    // Only inject `active_idx` if nothing is actively singing, OR if `active_idx` itself is
    // still within its active tail (prevents stale `prev_before_next` fallback from resurrecting
    // an already-finished line once the next line is active).
    if let Some(ai) = active_idx {
        if ai < rows.len()
            && !rows[ai].text.trim().is_empty()
            && !selected.contains(&ai)
            && (selected.is_empty() || pos_ms <= rows[ai].end_ms + 300.0)
        {
            selected.push(ai);
            selected.sort_unstable();
        }
    }
    if selected.is_empty() {
        if let Some(first) = rows.iter().position(|r| !r.is_bg && !r.text.trim().is_empty()) {
            selected.push(first);
        } else {
            return Vec::new();
        }
    }
    if selected.len() >= cap {
        let start = selected.len() - cap;
        return selected[start..].to_vec();
    }

    let Some(&last_sel) = selected.last() else {
        return selected;
    };

    // Fill remaining slots strictly forward with upcoming rows (main rows + imminent harmony).
    // If an upcoming harmony row isn't imminent yet (>1.5s away), STOP instead of jumping over
    // it to pull a later main line that would just get pushed back out when the harmony arrives.
    for (idx, r) in rows.iter().enumerate().skip(last_sel + 1) {
        if selected.len() >= cap {
            break;
        }
        if r.text.trim().is_empty() {
            continue;
        }
        if r.is_bg && r.start_ms > pos_ms + 1500.0 {
            break;
        }
        selected.push(idx);
    }

    selected.sort_unstable();
    selected.dedup();
    selected.truncate(cap);
    selected
}

pub(super) fn desktop_spring_params(feel: crate::player::model::SpringFeel) -> SpringParams {
    match feel {
        crate::player::model::SpringFeel::Lively => SpringParams::new(185.0, 27.0),
        crate::player::model::SpringFeel::Soft => SpringParams::new(92.0, 19.5),
        crate::player::model::SpringFeel::Standard => SpringParams::new(125.0, 22.5),
    }
}

/// Frames `[prev_main (if any), next_main, next_main+1]` during an interlude in multi-line mode
/// so the 3-dot breather sits cleanly between the finished line and the upcoming line.
pub(super) fn select_interlude_multi_indices(
    rows: &[Row],
    active_idx: Option<usize>,
    pos_ms: f64,
    max_lines: usize,
) -> Vec<usize> {
    let next_idx = rows
        .iter()
        .enumerate()
        .find(|(_, r)| !r.is_bg && !r.text.trim().is_empty() && r.start_ms > pos_ms)
        .map(|(i, _)| i);
    let prev_idx = rows
        .iter()
        .enumerate()
        .rev()
        .find(|(_, r)| !r.is_bg && !r.text.trim().is_empty() && r.end_ms <= pos_ms + 300.0)
        .map(|(i, _)| i);
    let mut v = Vec::with_capacity(max_lines);
    if let Some(pi) = prev_idx {
        v.push(pi);
    }
    if let Some(ni) = next_idx {
        if !v.contains(&ni) && v.len() < max_lines {
            v.push(ni);
        }
        for (idx, r) in rows.iter().enumerate().skip(ni + 1) {
            if v.len() >= max_lines {
                break;
            }
            if r.is_bg || r.text.trim().is_empty() {
                continue;
            }
            v.push(idx);
        }
    }
    if v.is_empty() {
        select_amll_multi_indices(rows, active_idx, pos_ms, max_lines)
    } else {
        v
    }
}

#[cfg(test)]
mod tests {
    use super::{Row, select_interlude_multi_indices, word_progress};

    fn mk_row(text: &str, start_ms: f64, end_ms: f64, is_bg: bool) -> Row {
        Row {
            group: 0,
            text: text.into(),
            words: Vec::new(),
            translation: String::new(),
            romanization: String::new(),
            start_ms,
            end_ms,
            word_timed: false,
            is_bg,
            is_duet: false,
        }
    }

    #[test]
    fn word_progress_clamps_range_and_handles_zero_duration() {
        assert_eq!(word_progress(900.0, 1000.0, 2000.0), 0.0);
        assert!((word_progress(1500.0, 1000.0, 2000.0) - 0.5).abs() < 1e-5);
        assert_eq!(word_progress(2500.0, 1000.0, 2000.0), 1.0);
        assert_eq!(word_progress(1000.0, 1000.0, 1000.0), 1.0);
        assert_eq!(word_progress(999.0, 1000.0, 1000.0), 0.0);
    }

    #[test]
    fn select_interlude_multi_indices_frames_prev_and_upcoming_main_lines() {
        let rows = vec![
            mk_row("Line 1", 1000.0, 4000.0, false),
            mk_row("(bg)", 3500.0, 4200.0, true),
            mk_row("Line 2", 14000.0, 18000.0, false),
            mk_row("Line 3", 18500.0, 22000.0, false),
        ];
        // At 9000ms (mid-interlude), expect prev main (0) + upcoming main (2, 3), skipping bg (1).
        assert_eq!(select_interlude_multi_indices(&rows, None, 9000.0, 3), vec![0, 2, 3]);
        assert_eq!(select_interlude_multi_indices(&rows, None, 9000.0, 2), vec![0, 2]);
        // Leading intro before first line: no prev, just upcoming main rows.
        assert_eq!(select_interlude_multi_indices(&rows, None, 200.0, 2), vec![0, 2]);
    }
}
