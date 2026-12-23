//! Lyric row projection, wrapping geometry, follow springs, and highlight lighting.

use super::*;

/// One lyric row as the renderer draws it.
#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    /// Concatenated word text, exactly what gets shaped.
    pub text: String,
    /// `(text, start_ms, end_ms)` in document order, untrimmed.
    pub words: Vec<(String, i64, i64)>,
    pub start_ms: f64,
    pub end_ms: f64,
    pub is_bg: bool,
    pub is_duet: bool,
    pub word_timed: bool,
    /// `_srcIndex`, used to attach the translation under the last row of a group.
    pub group: usize,
    /// Translation drawn under this row, empty when there is none.
    pub translation: String,
    pub romanization: String,
}

impl Row {
    pub fn duration_ms(&self) -> f64 {
        (self.end_ms - self.start_ms).max(0.0)
    }
}

/// Project AMLL lines onto drawable rows.
///
/// Each line keeps its own translation (`trans` on the main line, `bgTrans` on
/// the harmony line), matching AMLL's `LyricLineEl.setSubLinesText`. Empty rows
/// are dropped so an instrumental gap does not draw a blank.
fn matching_outer_parens(trimmed: &str) -> Option<(char, char)> {
    let first = trimmed.chars().next()?;
    let expected_close = match first {
        '(' => ')',
        '（' => '）',
        _ => return None,
    };
    let mut depth = 0usize;
    let len = trimmed.len();
    for (idx, ch) in trimmed.char_indices() {
        match ch {
            '(' | '（' => depth += 1,
            ')' | '）' => {
                depth = depth.saturating_sub(1);
                if depth == 0 {
                    if idx + ch.len_utf8() == len && ch == expected_close {
                        return Some((first, ch));
                    }
                    return None;
                }
            }
            _ => {}
        }
    }
    None
}

fn strip_outer_parens_str(raw: &str) -> String {
    let trimmed = raw.trim();
    if let Some((open, close)) = matching_outer_parens(trimmed) {
        trimmed[open.len_utf8()..trimmed.len() - close.len_utf8()]
            .trim()
            .to_string()
    } else {
        raw.to_string()
    }
}

fn strip_bg_word_parens(words: &mut Vec<(String, i64, i64)>, text: &str) -> String {
    let trimmed = text.trim();
    let Some((open, close)) = matching_outer_parens(trimmed) else {
        return text.to_string();
    };
    // Strip the leading opening parenthesis and any surrounding whitespace before it.
    for word in words.iter_mut() {
        let trim_s = word.0.trim_start();
        if trim_s.is_empty() {
            word.0.clear();
            continue;
        }
        if let Some(rest) = trim_s.strip_prefix(open) {
            word.0 = rest.trim_start().to_string();
        }
        break;
    }
    while words.first().is_some_and(|w| w.0.is_empty()) {
        words.remove(0);
    }
    if let Some(first) = words.first_mut() {
        let trimmed_start = first.0.trim_start().to_string();
        first.0 = trimmed_start;
    }
    // Strip the trailing closing parenthesis and any trailing whitespace after it.
    for word in words.iter_mut().rev() {
        let trim_e = word.0.trim_end();
        if trim_e.is_empty() {
            word.0.clear();
            continue;
        }
        if let Some(rest) = trim_e.strip_suffix(close) {
            word.0 = rest.trim_end().to_string();
        }
        break;
    }
    while words.last().is_some_and(|w| w.0.is_empty()) {
        words.pop();
    }
    if let Some(last) = words.last_mut() {
        let trimmed_end = last.0.trim_end().to_string();
        last.0 = trimmed_end;
    }
    words.iter().map(|w| w.0.as_str()).collect()
}

pub fn rows_from(lines: &[AmllLine]) -> Vec<Row> {
    let mut rows: Vec<Row> = Vec::with_capacity(lines.len());
    let mut main_duet = false;
    for line in lines {
        let raw_text: String = line.words.iter().map(|w| w.word.as_str()).collect();
        if raw_text.trim().is_empty() {
            continue;
        }
        let mut words: Vec<(String, i64, i64)> = line
            .words
            .iter()
            .map(|w| (w.word.clone(), w.start_time, w.end_time))
            .collect();
        let (text, translation) = if line.is_bg {
            let text = strip_bg_word_parens(&mut words, &raw_text);
            let translation = strip_outer_parens_str(line.translated_lyric.trim())
                .trim()
                .to_string();
            (text, translation)
        } else {
            (raw_text, line.translated_lyric.trim().to_string())
        };
        if text.trim().is_empty() {
            continue;
        }
        if !line.is_bg {
            main_duet = line.is_duet;
        }
        rows.push(Row {
            text,
            words,
            start_ms: line.start_time,
            end_ms: line.end_time,
            is_bg: line.is_bg,
            is_duet: main_duet,
            word_timed: line.word_timed,
            group: line.src_index,
            translation,
            romanization: line.roman_lyric.clone(),
        });
    }
    rows
}

/// Height of one drawn row, given how many visual lines it wrapped to.
pub fn row_height(lines: usize, has_translation: bool, m: &Metrics, d: &Display, is_bg: bool) -> f32 {
    let scale = if is_bg { d.bg_scale } else { 1.0 };
    let trans_scale = if is_bg { d.bg_trans_scale } else { 1.0 };
    let body = m.line_height * lines.max(1) as f32 * scale;
    let trans = if has_translation && d.show_translation {
        m.trans_height * trans_scale + m.trans_font * trans_scale * d.inner_gap
    } else {
        0.0
    };
    body + trans + row_padding(m, d, is_bg) * 2.0 + m.font * scale * (0.2 + d.line_gap).max(0.0)
}

/// Romanisation follows translation and has no inner-gap margin in adapter CSS.
pub fn roman_metrics(m: &Metrics, d: &Display, is_bg: bool) -> (f32, f32) {
    let scale = if is_bg { d.bg_scale } else { 1.0 };
    let font = (m.font * scale * d.roman_font_scale).max(10.0);
    (font, font * 1.5)
}

pub fn roman_height(has_romanization: bool, m: &Metrics, d: &Display, is_bg: bool) -> f32 {
    if has_romanization && d.show_romanization { roman_metrics(m, d, is_bg).1 } else { 0.0 }
}

/// Wrapper padding is expressed in the row's main font em, matching adapter CSS.
pub fn row_padding(m: &Metrics, d: &Display, is_bg: bool) -> f32 {
    m.font * if is_bg { d.bg_scale } else { 1.0 } * (0.4 + d.line_gap).max(0.0)
}

/// Vertical geometry of the rows for one frame.
///
/// `tops[i]` is the row's top in container coordinates with the focal row on
/// its anchor, which is the reference's zero-offset baseline; the caller adds
/// the scroll offset.
#[derive(Clone, Debug, PartialEq)]
pub struct RowGeometry {
    pub tops: Vec<f32>,
    pub heights: Vec<f32>,
    /// Sum of every row height.
    pub total: f32,
    /// Content-space top of the focal row.
    pub focal_top: f32,
    /// Scroll range that keeps the focal row reachable.
    pub min: f32,
    pub max: f32,
}

impl RowGeometry {
    pub fn follow_target(&self) -> f32 { self.max - self.focal_top }
}

/// Build the row stack for one frame.
///
/// Tops stay in content space; follow_target positions the focal row at the
/// viewport anchor without changing the range available to manual browsing.
pub fn row_geometry(
    heights: &[f32],
    focal: usize,
    anchor_px: f32,
    container_h: f32,
) -> RowGeometry {
    let mut tops = Vec::with_capacity(heights.len());
    let mut y = 0.0f32;
    for h in heights {
        tops.push(y);
        y += *h;
    }
    let total = y;
    let focal_top = tops.get(focal).copied().unwrap_or(0.0);
    let _ = container_h;
    // A content-space offset: every row remains reachable, regardless of playback.
    let min = (anchor_px - tops.last().copied().unwrap_or(0.0)).min(0.0);
    RowGeometry {
        tops,
        heights: heights.to_vec(),
        total,
        focal_top,
        min,
        max: anchor_px.max(0.0),
    }
}

/// Vertical geometry for main/BG lyric groups, optional interlude dots slot,
/// and optional bottom credits line.
#[derive(Clone, Debug, PartialEq)]
pub struct GroupGeometry {
    pub tops: Vec<f32>,
    pub heights: Vec<f32>,
    pub interlude_top: Option<f32>,
    pub bottom_top: f32,
    pub total: f32,
    pub focal_top: f32,
    pub min: f32,
    pub max: f32,
}

impl GroupGeometry {
    pub fn follow_target(&self) -> f32 {
        self.max - self.focal_top
    }
}

pub fn group_geometry(
    heights: &[f32],
    focal: oly_core::timeline::FocalTarget,
    anchor_px: f32,
    interlude: Option<(isize, f32)>,
    has_bottom: bool,
) -> GroupGeometry {
    use oly_core::timeline::FocalTarget;
    let mut tops = Vec::with_capacity(heights.len());
    let mut y = 0.0f32;
    let mut interlude_top = None;
    let interlude_anchor = interlude.map(|(a, _)| a);
    let interlude_h = interlude.map(|(_, h)| h).unwrap_or(0.0);
    if interlude_anchor == Some(-1) {
        interlude_top = Some(y);
        y += interlude_h;
    }
    for (i, h) in heights.iter().enumerate() {
        tops.push(y);
        y += *h;
        if interlude_anchor == Some(i as isize) {
            interlude_top = Some(y);
            y += interlude_h;
        }
    }
    let total = y;
    let bottom_top = y;
    let focal_top = match focal {
        FocalTarget::Line(idx) => tops.get(idx).copied().unwrap_or(0.0),
        FocalTarget::Interlude(_) => interlude_top.unwrap_or(0.0),
        FocalTarget::Bottom => bottom_top,
    };
    let last_reachable = if has_bottom {
        bottom_top
    } else {
        tops.last().copied().unwrap_or(0.0)
    };
    let min = (anchor_px - last_reachable).min(0.0);
    GroupGeometry {
        tops,
        heights: heights.to_vec(),
        interlude_top,
        bottom_top,
        total,
        focal_top,
        min,
        max: anchor_px.max(0.0),
    }
}

/// Active-ness fraction `[0, 1]` derived from AMLL's `±80` `bgSlideY` spring.
pub fn bg_wrapper_progress(slide_y: f64) -> f32 {
    (1.0 - slide_y.abs() / 80.0).clamp(0.0, 1.0) as f32
}

/// Wrapper scale (`0.8 -> 1.0`) matching AMLL's `.bgWrapper`.
pub fn bg_wrapper_scale(active_progress: f32) -> f32 {
    0.8 + active_progress * 0.2
}

/// Linear CSS-like opacity transition over `duration_ms`.
pub fn step_opacity(current: f32, target: f32, dt_ms: f64, duration_ms: f64, immediate: bool) -> f32 {
    if immediate || duration_ms <= 0.0 {
        return target;
    }
    if dt_ms <= 0.0 {
        return current;
    }
    let step = (dt_ms / duration_ms) as f32;
    if current < target {
        (current + step).min(target)
    } else if current > target {
        (current - step).max(target)
    } else {
        target
    }
}

/// Automatic motion owns the spring; direct manipulation stays one-to-one.
#[derive(Default)]
pub struct FollowMotion {
    pub(super) spring: Option<oly_core::scroll::Spring>,
    quiet_ms: f64,
    was_browsing: bool,
    params: Option<oly_core::scroll::SpringParams>,
}
impl FollowMotion {
    pub fn is_direct(&self) -> bool { self.was_browsing }
    pub fn pending(&self) -> bool { self.was_browsing || self.spring.as_ref().is_some_and(|s| !s.arrived()) }
    pub fn resume_now(&mut self) {
        self.was_browsing = false;
        self.quiet_ms = 0.0;
    }
    pub fn step(&mut self, current: f64, target: f64, browsing: bool, dt_ms: f64, interval: Option<f64>) -> f64 {
        self.step_configured(current, target, browsing, dt_ms, interval, true,
            oly_core::scroll::pos_y_spring_policy(false, false, interval, false))
    }

    pub fn step_configured(&mut self, current: f64, target: f64, browsing: bool, dt_ms: f64,
        _interval: Option<f64>, enabled: bool, params: oly_core::scroll::SpringParams) -> f64 {
        use oly_core::scroll::{Spring, AUTO_ALIGN_RESUME_DELAY_MS};
        let first = self.spring.is_none();
        let spring = self.spring.get_or_insert_with(|| Spring::new(target));
        if browsing {
            spring.set_position(current);
            self.quiet_ms = 0.0;
            self.was_browsing = true;
            return current;
        }
        if self.was_browsing {
            self.quiet_ms += dt_ms.max(0.0);
            if self.quiet_ms < AUTO_ALIGN_RESUME_DELAY_MS { return current; }
            spring.set_position(current);
            self.was_browsing = false;
        }
        if self.params != Some(params) {
            spring.update_params(params);
            self.params = Some(params);
        }
        if !enabled {
            spring.set_position(target);
            return target;
        }
        if first { return target; }
        if spring.target() != target {
            spring.set_target_position(target);
        }
        spring.update(dt_ms.clamp(0.0, 100.0) / 1000.0);
        spring.position()
    }
}

/// Per-row delayed spring, reproducing AMLL's cascade rather than a rigid stack.
pub struct RowMotion {
    pub(super) spring: oly_core::scroll::Spring,
    requested: f64,
    params: Option<oly_core::scroll::SpringParams>,
}
impl RowMotion {
    pub fn new(position: f64) -> Self { Self { spring: oly_core::scroll::Spring::new(position), requested: position, params: None } }
    pub fn position(&self) -> f64 { self.spring.position() }
    pub fn pending(&self) -> bool { !self.spring.arrived() }
    pub fn step(&mut self, target: f64, direct: bool, delay: f64, dt_ms: f64, params: oly_core::scroll::SpringParams) -> f64 {
        if direct {
            self.spring = oly_core::scroll::Spring::new(target);
            self.requested = target;
            self.params = None;
        } else {
            if (self.requested - target).abs() > 0.001 || self.params != Some(params) {
                self.requested = target;
                self.spring.update_params(params);
                self.params = Some(params);
                self.spring.set_target_after(target, delay);
            }
            self.spring.update(dt_ms.clamp(0.0, 100.0) / 1000.0);
        }
        self.spring.position()
    }
}

/// AMLL restores full size on pause; inactive playing rows settle at 97%.
pub fn line_scale_target(active: bool, playing: bool, background: bool) -> f64 {
    if active || !playing { 100.0 } else if background { 75.0 } else { 97.0 }
}

/// How one row is lit this frame.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Light {
    /// Alpha for unplayed glyphs.
    pub dark: f32,
    /// Alpha for glyphs the karaoke band has passed.
    pub bright: f32,
    /// Per-word fill progress in `[0,1]`, `None` when the row is not active.
    pub sweep: Option<Vec<f32>>,
    /// Per-word glow alpha, parallel to `sweep`.
    pub glow: Option<Vec<f32>>,
}

/// Glow envelope for one held word.
///
/// The ported animator ramps a text-shadow in and out across the note; the
/// shipped profile scales the peak by [`GLOW_ALPHA_SCALE`]. Sampling the
/// envelope directly here keeps the same shape without depending on the
/// keyframe table's internals.
pub fn glow_alpha(duration_ms: i64, progress: f32) -> f32 {glow_alpha_threshold(duration_ms,progress,1000)}
fn glow_alpha_threshold(duration_ms:i64,progress:f32,threshold:i64)->f32 {
    if duration_ms < threshold.max(0) {
        return 0.0;
    }
    let p = progress.clamp(0.0, 1.0);
    let wave = (std::f32::consts::PI * p).sin().max(0.0);
    wave.powf(0.7) * GLOW_ALPHA_SCALE as f32
}

/// Light one row at `playhead_ms`.
///
/// A row that is playing gets its per-word sweep; a row already sung keeps the
/// `unplayed` alpha but is drawn at full brightness so the eye can follow the
/// song, and a row that has not started sits at `idle`.
pub fn row_light(
    row: &Row,
    playhead_ms: f64,
    is_active: bool,
    is_bg: bool,
    d: &Display,
) -> Light {
    let base = if is_bg { d.bg_opacity } else { d.unplayed };
    let idle = if is_bg { d.bg_opacity * 0.5 } else { d.idle };
    if !is_active {
        // Passed rows keep the reference's "已唱" styling: dimmer than the
        // playing line but above the unplayed floor.
        let passed = row.end_ms <= playhead_ms;
        let alpha = if passed {
            (base * 1.15).min(1.0)
        } else {
            idle
        };
        return Light {
            dark: alpha,
            bright: alpha,
            sweep: None,
            glow: None,
        };
    }

    let mut sweep = Vec::with_capacity(row.words.len());
    let mut glow = Vec::with_capacity(row.words.len());
    let total_duration = row.duration_ms().max(1.0);
    for (_text, start, end) in &row.words {
        let span = (*end - *start).max(1) as f64;
        let p = ((playhead_ms - *start as f64) / span).clamp(0.0, 1.0) as f32;
        sweep.push(p);
        // The glow peaks while the note is held, not after it ends.
        let line_p = ((playhead_ms - row.start_ms) / total_duration).clamp(0.0, 1.0) as f32;
        glow.push(glow_alpha_threshold((*end - *start).max(0), line_p,d.long_syllable));
    }
    Light {
        dark: base,
        bright: d.bright,
        sweep: Some(sweep),
        glow: Some(glow),
    }
}

/// Index of the row playing at `playhead_ms`, preferring the last match so an
/// overlapping harmony keeps focus on the lead.
pub fn active_row(rows: &[Row], playhead_ms: f64) -> Option<usize> {
    rows.iter()
        .enumerate()
        .filter(|(_, r)| r.start_ms <= playhead_ms && playhead_ms < r.end_ms)
        .map(|(i, _)| i)
        .next()
        .or_else(|| {
            // Between lines: stay on the last row that started, so the view does
            // not jump to the top of the song in an instrumental gap.
            rows.iter()
                .enumerate()
                .filter(|(_, r)| r.start_ms <= playhead_ms)
                .map(|(i, _)| i)
                .next_back()
        })
}
