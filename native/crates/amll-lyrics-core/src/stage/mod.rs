//! Pure lyric animation stage (`LyricStage`).
//!
//! Turns `(LyricDoc, playhead_ms, dt_ms, viewport, scroll input)` into a
//! renderer-agnostic [`LyricFrame`]. All wave-spring scheduling, background-row
//! expansion smoothing, continuous depth-of-field blur, karaoke progress, and
//! emphasis curves live here so they can be tuned and unit-tested without a GPU.

mod emphasis;
mod frame;

#[cfg(test)]
mod tests;

pub use frame::{
    CharEmphasisState, FrameInput, InterludeRenderState, LyricFrame, RowRenderState,
    WordRenderState,
};

use crate::config::{LyricStyle, MotionConfig};
use crate::interlude::InterludeDots;
use crate::lyrics::{AmllLine, LineDisplayOptions, LyricDoc, doc_to_lines};
use crate::scroll::{ScrollEngine, Spring, SpringParams, pos_y_spring_policy};
use crate::timeline::{LineWindow, SeekDetector, Timeline};

use emphasis::{
    SyllableEmphasis, WordMotionGroup, build_word_motion_groups, css_ease_out,
    eval_syllable_emphasis, smoothstep01,
};

struct RowSprings {
    pos_y: Spring,
    last_scheduled_target_y: f64,
    scale: Spring,
    blur: Spring,
    alpha: Spring,
    trans_alpha: Spring,
    bg_expand: Spring,
    /// For paired `is_bg` harmony rows sharing `src_index` with the preceding main row,
    /// links expansion to the parent row's lifecycle so space opens once during the main
    /// line transition instead of shoving lower rows a second time mid-line.
    bg_parent: Option<usize>,
    /// Last playhead timestamp when this row was active (for brief outgoing luminance hold).
    last_active_ms: Option<f64>,
    word_groups: Vec<WordMotionGroup>,
    /// Maps each `line.words[wi]` to its cohesive `word_groups` index so split
    /// Latin syllables (e.g. `Flo`+`ri`+`da,`) lift smoothly without shearing.
    word_to_group: Vec<usize>,
    /// Per-syllable long-note emphasis plans (Some only for genuine held syllables
    /// passing both duration and per-character dwell density thresholds).
    word_emphasis: Vec<Option<SyllableEmphasis>>,
}

/// Pure AMLL lyric animation engine.
pub struct LyricStage {
    pub style: LyricStyle,
    pub motion: MotionConfig,
    lines: Vec<AmllLine>,
    credits: String,
    doc_rev: u64,
    timeline: Timeline,
    seek_detector: SeekDetector,
    scroll: ScrollEngine,
    interlude_dots: InterludeDots,
    rows: Vec<RowSprings>,
    prev_doc_y: Vec<f32>,
    /// Reusable per-frame scratch buffers to avoid heap allocations on steady frames.
    scratch_doc_y: Vec<f32>,
    scratch_eff_heights: Vec<f32>,
    scratch_bg_target_open: Vec<bool>,
    prev_scroll_offset: f32,
    display_scroll_offset: f64,
    prev_viewport_h: f32,
    last_focal_index: usize,
    last_interlude_anchor: Option<isize>,
    last_focus_on_interlude: bool,
    last_overflow_shift: f32,
    last_interlude_is_duet: bool,
    last_long_syllable_ms: i64,
    trans_reveal: Spring,
    prev_show_translation: bool,
    browsing: bool,
    browse_snapshot: Option<(usize, bool, bool)>,
    browse_idle_ms: f64,
    last_wall_ms: f64,
    prev_is_playing: bool,
    thumb_held: bool,
    direct_scroll: bool,
    smooth_seek_pending: bool,
    initialized: bool,
}

impl LyricStage {
    pub fn new(style: LyricStyle, motion: MotionConfig) -> Self {
        let last_long_syllable_ms = motion.long_syllable_ms;
        let prev_show_translation = style.show_translation;
        let mut trans_reveal = Spring::new(if prev_show_translation { 1.0 } else { 0.0 });
        trans_reveal.update_params(SpringParams::new(92.0, 18.8));
        Self {
            style,
            motion,
            lines: Vec::new(),
            credits: String::new(),
            doc_rev: 1,
            timeline: Timeline::new(Vec::new()),
            seek_detector: SeekDetector::new(),
            scroll: ScrollEngine::new(),
            interlude_dots: InterludeDots::new(),
            rows: Vec::new(),
            prev_doc_y: Vec::new(),
            scratch_doc_y: Vec::new(),
            scratch_eff_heights: Vec::new(),
            scratch_bg_target_open: Vec::new(),
            prev_scroll_offset: 0.0,
            display_scroll_offset: 0.0,
            prev_viewport_h: 0.0,
            last_focal_index: 0,
            last_interlude_anchor: None,
            last_focus_on_interlude: false,
            last_overflow_shift: 0.0,
            last_interlude_is_duet: false,
            last_long_syllable_ms,
            trans_reveal,
            prev_show_translation,
            browsing: false,
            browse_snapshot: None,
            browse_idle_ms: 0.0,
            last_wall_ms: 0.0,
            prev_is_playing: false,
            thumb_held: false,
            direct_scroll: false,
            smooth_seek_pending: false,
            initialized: false,
        }
    }

    pub fn load_doc(&mut self, doc: &LyricDoc) {
        let display = LineDisplayOptions {
            show_translation: self.style.show_translation,
            show_romanization: self.style.show_romanization,
        };
        let lines = doc_to_lines(doc, display);
        self.credits = crate::lyrics::credit_names(doc);
        self.load_lines(lines);
    }

    pub fn load_lines(&mut self, lines: Vec<AmllLine>) {
        self.doc_rev = self.doc_rev.wrapping_add(1).max(1);
        let windows = lines
            .iter()
            .map(|l| LineWindow::new(l.start_time, l.end_time))
            .collect();
        self.timeline = Timeline::new(windows);
        self.seek_detector.reset();
        self.scroll = ScrollEngine::new();
        self.interlude_dots = InterludeDots::new();
        self.rows = lines
            .iter()
            .enumerate()
            .map(|(i, line)| {
                let (word_groups, word_to_group, word_emphasis) =
                    build_word_motion_groups(line, self.motion.long_syllable_ms);
                let bg_parent = if line.is_bg && i > 0 {
                    let prev = &lines[i - 1];
                    if !prev.is_bg && prev.src_index == line.src_index {
                        Some(i - 1)
                    } else {
                        None
                    }
                } else {
                    None
                };
                let init_expand = if line.is_bg { 0.0 } else { 1.0 };
                let mut pos_y = Spring::new(0.0);
                pos_y.update_params(self.motion.spring_feel.base_params());
                let mut scale = Spring::new(1.0);
                scale.update_params(SpringParams::new(110.0, 19.0));
                let mut blur = Spring::new(0.0);
                blur.update_params(SpringParams::new(95.0, 20.0));
                let mut alpha = Spring::new(self.style.inactive_alpha as f64);
                alpha.update_params(SpringParams::new(68.0, 16.5));
                let mut trans_alpha = Spring::new(self.style.trans_inactive_alpha as f64);
                trans_alpha.update_params(SpringParams::new(68.0, 16.5));
                let mut bg_expand = Spring::new(init_expand);
                bg_expand.update_params(SpringParams::new(58.0, 15.8));
                RowSprings {
                    pos_y,
                    last_scheduled_target_y: 0.0,
                    scale,
                    blur,
                    alpha,
                    trans_alpha,
                    bg_expand,
                    bg_parent,
                    last_active_ms: None,
                    word_groups,
                    word_to_group,
                    word_emphasis,
                }
            })
            .collect();
        self.prev_doc_y = vec![0.0; lines.len()];
        self.prev_scroll_offset = 0.0;
        self.display_scroll_offset = 0.0;
        self.prev_viewport_h = 0.0;
        self.lines = lines;
        self.last_focal_index = 0;
        self.last_interlude_anchor = None;
        self.last_focus_on_interlude = false;
        self.last_overflow_shift = 0.0;
        self.last_interlude_is_duet = false;
        self.last_long_syllable_ms = self.motion.long_syllable_ms;
        self.prev_show_translation = self.style.show_translation;
        self.trans_reveal
            .set_position(if self.prev_show_translation { 1.0 } else { 0.0 });
        self.browsing = false;
        self.browse_snapshot = None;
        self.browse_idle_ms = 0.0;
        self.prev_is_playing = false;
        self.thumb_held = false;
        self.direct_scroll = false;
        self.smooth_seek_pending = false;
        self.initialized = false;
    }

    /// Clear loaded lyrics and reset stage springs/scroll state (e.g. on track unload).
    pub fn clear(&mut self) {
        self.credits.clear();
        self.load_lines(Vec::new());
    }

    /// Set songwriter/artist credits explicitly when loading pre-projected [`AmllLine`]s
    /// via [`Self::load_lines`] instead of [`Self::load_doc`].
    pub fn set_credits(&mut self, credits: impl Into<String>) {
        let next = credits.into();
        if self.credits != next {
            self.credits = next;
            self.doc_rev = self.doc_rev.wrapping_add(1).max(1);
        }
    }

    /// Monotonic revision bumped whenever lines, translations, or credits change.
    pub fn doc_rev(&self) -> u64 {
        self.doc_rev
    }

    pub fn lines(&self) -> &[AmllLine] {
        &self.lines
    }

    pub fn row_count(&self) -> usize {
        self.lines.len()
    }

    pub fn is_empty(&self) -> bool {
        self.lines.is_empty()
    }

    /// Whether the user is currently manually browsing/scrolling away from auto-follow.
    pub fn is_browsing(&self) -> bool {
        self.browsing || self.thumb_held || self.scroll.is_interacting() || self.scroll.has_inertia()
    }

    /// Exit manual scroll browsing immediately and smoothly resume following the focal line.
    pub fn resume_auto_scroll(&mut self) {
        self.browsing = false;
        self.browse_snapshot = None;
        self.thumb_held = false;
        self.direct_scroll = false;
    }

    /// Exit manual browsing and animate the next seek smoothly instead of snapping.
    pub fn prepare_smooth_seek(&mut self) {
        self.resume_auto_scroll();
        self.smooth_seek_pending = true;
    }

    /// Record pointer movement while manually browsing so the 3-second idle
    /// auto-return timer resets while the user is actively reading/moving the cursor.
    pub fn note_pointer_activity(&mut self, wall_ms: f64) {
        self.last_wall_ms = wall_ms;
        if self.is_browsing() {
            self.browse_idle_ms = wall_ms;
        }
    }

    pub fn on_wheel(&mut self, delta_y: f64, pixel_mode: bool, wall_ms: f64) -> bool {
        if !self.is_browsing() && self.initialized {
            // Re-anchor to the live visual offset so interrupting an auto-return never jumps.
            self.scroll.reset(self.display_scroll_offset);
        }
        self.browsing = true;
        self.direct_scroll = false;
        self.browse_idle_ms = wall_ms;
        self.last_wall_ms = wall_ms;
        let before = self.scroll.offset();
        let started = self.scroll.wheel(delta_y, pixel_mode, wall_ms);
        started || (self.scroll.offset() - before).abs() > 1e-6
    }

    /// Current `(offset, min_offset, max_offset)` for external scrollbar chrome.
    pub fn scroll_metrics(&self) -> (f64, f64, f64) {
        let offset = if self.is_browsing() {
            self.scroll.offset()
        } else {
            self.display_scroll_offset
        };
        (offset, self.scroll.min_offset(), self.scroll.max_offset())
    }

    /// Direct 1:1 scroll positioning for scrollbar thumb drag.
    pub fn scroll_to(&mut self, offset: f64) {
        self.browsing = true;
        self.direct_scroll = true;
        self.browse_idle_ms = self.last_wall_ms;
        let clamped = offset.clamp(self.scroll.min_offset(), self.scroll.max_offset());
        self.scroll.reset(clamped);
        self.display_scroll_offset = clamped;
    }

    /// Mark whether the external scrollbar thumb is currently held by the pointer.
    pub fn set_thumb_held(&mut self, held: bool, wall_ms: f64) {
        if held && !self.is_browsing() && self.initialized {
            self.scroll.reset(self.display_scroll_offset);
        }
        self.thumb_held = held;
        self.last_wall_ms = wall_ms;
        if held {
            self.browsing = true;
            self.direct_scroll = true;
            self.browse_idle_ms = wall_ms;
        } else if self.browsing {
            self.direct_scroll = false;
            self.browse_idle_ms = wall_ms;
            self.scroll.wheel(0.0, true, wall_ms);
        }
    }

    /// Update translation/romanization text in place without resetting row springs
    /// (used when async AI translations arrive mid-song).
    pub fn update_line_texts<F>(&mut self, mut f: F) -> bool
    where
        F: FnMut(&mut AmllLine),
    {
        let mut changed = false;
        for line in &mut self.lines {
            let prev_trans = line.translated_lyric.clone();
            let prev_roma = line.roman_lyric.clone();
            f(line);
            if line.translated_lyric != prev_trans || line.roman_lyric != prev_roma {
                changed = true;
            }
        }
        if changed {
            self.doc_rev = self.doc_rev.wrapping_add(1).max(1);
        }
        changed
    }

    /// Estimate row heights when the caller has not measured shaped text yet.
    pub fn estimate_row_heights(&self, viewport_w: f32) -> Vec<f32> {
        let usable_w = (viewport_w - self.style.padding_x * 2.0).max(200.0);
        let base_lh = self.style.font_size * self.style.line_height_em;
        let trans_lh = self.style.trans_font_size * 1.28;
        let roma_lh = (self.style.font_size * self.style.roman_font_scale).max(10.0) * 1.24;
        self.lines
            .iter()
            .map(|line| {
                let scale = if line.is_bg { self.style.bg_scale } else { 1.0 };
                let trans_scale = if line.is_bg { self.style.bg_trans_scale } else { 1.0 };
                let chars: usize = line.words.iter().map(|w| w.word.chars().count()).sum();
                let approx_w = chars as f32 * self.style.font_size * scale * 0.56;
                let max_w = if line.is_duet || self.style.duet_narrow_all {
                    usable_w * self.style.duet_width_fraction
                } else {
                    usable_w
                };
                let visual_lines = (approx_w / max_w.max(120.0)).ceil().clamp(1.0, 5.0);
                let mut h = visual_lines * base_lh * scale;
                if self.style.show_translation && !line.translated_lyric.trim().is_empty() {
                    h += self.style.trans_gap + trans_lh * trans_scale;
                }
                if self.style.show_romanization && !line.roman_lyric.trim().is_empty() {
                    h += self.style.trans_gap * 0.6 + roma_lh * scale;
                }
                h
            })
            .collect()
    }

    /// Advance all springs and produce a fresh [`LyricFrame`] for `input`.
    ///
    /// Hot render loops should prefer [`Self::step_into`] with a retained
    /// `LyricFrame` buffer to avoid per-frame string and vector allocations.
    pub fn step(&mut self, input: FrameInput, measured_heights: Option<&[f32]>) -> LyricFrame {
        let mut frame = LyricFrame::default();
        self.step_into(input, measured_heights, &mut frame);
        frame
    }

    /// Advance all springs and write the evaluated frame directly into `out`,
    /// reusing row/word buffers and strings whenever [`Self::doc_rev`] is unchanged.
    /// Evaluates word-level karaoke progress, buoyant lift, and long-syllable emphasis
    /// for a single row index — shared by `step_into` and desktop lyrics overlays.
    pub fn build_row_render_state(
        &self,
        idx: usize,
        playhead_ms: f64,
        is_active: bool,
        is_passed: bool,
        is_playing: bool,
    ) -> Option<RowRenderState> {
        let line = self.lines.get(idx)?;
        let mut words: Vec<WordRenderState> = line
            .words
            .iter()
            .enumerate()
            .map(|(wi, w)| WordRenderState {
                word_index: wi,
                text: w.word.clone(),
                start_ms: w.start_time,
                end_ms: w.end_time,
                fill_progress: if is_passed { 1.0 } else { 0.0 },
                lift_em: 0.0,
                scale: 1.0,
                glow_alpha: 0.0,
                glow_blur_em: 0.0,
                char_emphasis: Vec::new(),
            })
            .collect();
        eval_row_words(
            line,
            &self.rows[idx],
            self.motion.word_lift_scale,
            playhead_ms,
            is_active,
            is_passed,
            is_playing,
            &mut words,
        );
        Some(RowRenderState {
            index: idx,
            src_index: line.src_index,
            start_ms: line.start_time,
            end_ms: line.end_time,
            y: 0.0,
            height: 0.0,
            scale: 1.0,
            alpha: 1.0,
            trans_alpha: 1.0,
            blur_px: 0.0,
            is_active,
            is_passed,
            is_duet: line.is_duet,
            is_bg: line.is_bg,
            word_timed: line.word_timed,
            bg_expand: 1.0,
            words,
            translation: line.translated_lyric.clone(),
            romanization: line.roman_lyric.clone(),
        })
    }

    pub fn step_into(
        &mut self,
        input: FrameInput,
        measured_heights: Option<&[f32]>,
        out: &mut LyricFrame,
    ) {
        if self.lines.is_empty() {
            out.doc_rev = self.doc_rev;
            out.playhead_ms = input.playhead_ms;
            out.viewport_w = input.viewport_w;
            out.viewport_h = input.viewport_h;
            out.scroll_offset = 0.0;
            out.focal_index = 0;
            out.rows.clear();
            out.interlude = None;
            if out.credits != self.credits {
                out.credits.clone_from(&self.credits);
            }
            out.hovered_row = None;
            out.is_animating = false;
            return;
        }

        // Rebuild per-word emphasis classifications immediately if the host
        // changed `motion.long_syllable_ms` live (e.g. from Settings).
        if self.last_long_syllable_ms != self.motion.long_syllable_ms {
            for (line, row_s) in self.lines.iter().zip(self.rows.iter_mut()) {
                let (word_groups, word_to_group, word_emphasis) =
                    build_word_motion_groups(line, self.motion.long_syllable_ms);
                row_s.word_groups = word_groups;
                row_s.word_to_group = word_to_group;
                row_s.word_emphasis = word_emphasis;
            }
            self.last_long_syllable_ms = self.motion.long_syllable_ms;
        }

        let dt_ms = input.dt_ms.clamp(0.0, 64.0);
        let dt_secs = dt_ms / 1000.0;

        let smooth_seek = std::mem::take(&mut self.smooth_seek_pending);
        let jumped = input.force_seek
            || smooth_seek
            || self
                .seek_detector
                .detect(input.playhead_ms, input.is_playing, input.wall_ms);
        let is_time_jumped = self
            .timeline
            .sync_in_place(input.playhead_ms, jumped)
            .is_time_jumped;
        // Copy only scalar fields from the timeline snapshot instead of cloning
        // its `playing`/`highlighted` `Vec<usize>` buffers on every 60-240 Hz frame.
        #[derive(Clone, Copy)]
        struct SnapScalars {
            scroll_to_index: usize,
            active_interlude: Option<oly_core::timeline::Interlude>,
            is_end_of_song: bool,
            current_ms: f64,
            focus_on_interlude: bool,
        }
        let snap = {
            let s = self.timeline.snapshot();
            SnapScalars {
                scroll_to_index: s.scroll_to_index,
                active_interlude: s.active_interlude,
                is_end_of_song: s.is_end_of_song,
                current_ms: s.current_ms,
                focus_on_interlude: s.focus_on_interlude,
            }
        };
        let focal = snap.scroll_to_index.min(self.lines.len().saturating_sub(1));
        let hard_snap = !self.initialized || (input.force_seek && !smooth_seek);
        let smooth_jump = self.initialized && !hard_snap && (smooth_seek || is_time_jumped);

        let estimated;
        let heights: &[f32] = match measured_heights {
            Some(h) if h.len() == self.lines.len() => h,
            _ => {
                estimated = self.estimate_row_heights(input.viewport_w);
                &estimated
            }
        };

        // Update tempo-adaptive spring policy on focal transition or seek.
        let focal_changed = !self.initialized || focal != self.last_focal_index || is_time_jumped;
        let interval_ms = if focal > 0 {
            Some(
                (self.lines[focal].start_time - self.lines[focal - 1].start_time)
                    .abs()
                    .max(100.0),
            )
        } else if self.lines.len() > 1 {
            Some(
                (self.lines[1].start_time - self.lines[0].start_time)
                    .abs()
                    .max(100.0),
            )
        } else {
            None
        };
        let policy = pos_y_spring_policy(
            is_time_jumped,
            snap.active_interlude.is_some(),
            interval_ms,
            snap.is_end_of_song,
        );
        let (s_scale, d_scale) = self.motion.spring_feel.scales();
        let y_params = SpringParams {
            stiffness: policy.stiffness * s_scale,
            damping: policy.damping * d_scale,
            mass: self.motion.spring_feel.mass(),
            soft: false,
        };
        let cadence_scale = interval_ms
            .map(|ms| (ms / 1800.0).clamp(0.45, 1.0))
            .unwrap_or(1.0);
        let eff_stagger_ms = self.motion.stagger_step_ms * cadence_scale;

        // Resolve interlude indicator state BEFORE computing document layout.
        self.interlude_dots.set_playing(input.is_playing);
        self.interlude_dots.sync_clock(input.playhead_ms);
        self.interlude_dots.update_spring_params(y_params);
        let can_display_interlude = if let Some(inter) = snap.active_interlude {
            self.interlude_dots.set_interlude(
                inter.start_ms,
                inter.end_ms,
                snap.current_ms,
                is_time_jumped,
                inter.anchor_line_index,
            )
        } else {
            self.interlude_dots.clear_interlude(is_time_jumped);
            false
        };
        let active_interlude_anchor = if can_display_interlude {
            snap.active_interlude.map(|i| i.anchor_line_index)
        } else {
            None
        };
        let dot_diameter = self.style.font_size * 0.27;
        let dots_box_h = (input.viewport_h * 0.01)
            .clamp(self.style.font_size * 0.5, self.style.font_size * 3.0)
            .max(dot_diameter);
        let dot_margin = self.style.font_size * 0.4;
        let total_interlude_h = dots_box_h + self.style.font_size * 0.8 + dot_margin * 2.0;

        let interlude_changed = active_interlude_anchor != self.last_interlude_anchor
            || snap.focus_on_interlude != self.last_focus_on_interlude;
        let focal_changed = focal_changed || interlude_changed;

        for (i, line) in self.lines.iter().enumerate() {
            let highlighted = self.timeline.is_highlighted(i);
            let parent_highlighted = self.rows[i]
                .bg_parent
                .is_some_and(|p| self.timeline.is_highlighted(p));
            let target_expand = if !line.is_bg || highlighted || parent_highlighted {
                1.0
            } else {
                0.0
            };
            let row_s = &mut self.rows[i];
            let target_params = if line.is_bg && target_expand < 0.5 {
                // Close harmony rows snappily so they clear before rising lines overlap them.
                SpringParams::new(115.0, 21.0)
            } else {
                SpringParams::new(58.0, 15.8)
            };
            if row_s.bg_expand.params() != target_params {
                row_s.bg_expand.update_params(target_params);
            }
            if hard_snap || !self.motion.smooth_bg_expand {
                row_s.bg_expand.set_position(target_expand);
            } else {
                row_s.bg_expand.set_target_position(target_expand);
                row_s.bg_expand.update(dt_secs);
            }
        }

        // Reuse scratch buffers for document Y layout (zero Vec allocations per frame).
        self.scratch_doc_y.clear();
        self.scratch_eff_heights.clear();
        self.scratch_bg_target_open.clear();
        let mut cursor = 0.0_f32;
        let mut last_visible_bottom: Option<f32> = None;
        let mut interlude_doc_top: Option<f32> = None;
        if active_interlude_anchor == Some(-1) {
            interlude_doc_top = Some(cursor);
            cursor += total_interlude_h;
        }
        for (i, line) in self.lines.iter().enumerate() {
            let expand = self.rows[i].bg_expand.position().clamp(0.0, 1.0) as f32;
            let paired_bg = line.is_bg && self.rows[i].bg_parent.is_some();
            let target_open = self.rows[i].bg_expand.target() > 0.5;
            self.scratch_bg_target_open.push(target_open);
            let layout_expand = if paired_bg {
                if target_open { 1.0 } else { 0.0 }
            } else {
                expand
            };
            let raw_h = heights[i];
            let layout_h = if line.is_bg { raw_h * layout_expand } else { raw_h };
            let render_h = if line.is_bg { raw_h * expand } else { raw_h };
            let next_is_open_paired_bg = i + 1 < self.lines.len()
                && self.rows[i + 1].bg_parent == Some(i)
                && self.rows[i + 1].bg_expand.target() > 0.5;
            let next_is_bg = i + 1 < self.lines.len() && self.lines[i + 1].is_bg;
            let gap = if line.is_bg {
                if next_is_bg {
                    self.style.line_gap * 0.28 * layout_expand
                } else {
                    self.style.line_gap * layout_expand
                }
            } else if next_is_open_paired_bg {
                // Keep harmony rows paired beneath their parent main line with breathing room.
                (self.style.line_gap * 0.32).clamp(10.0, 18.0)
            } else {
                self.style.line_gap
            };
            self.scratch_doc_y.push(cursor);
            self.scratch_eff_heights.push(render_h);
            if layout_h > 0.01 {
                last_visible_bottom = Some(cursor + layout_h);
            }
            cursor += layout_h + gap;
            if active_interlude_anchor == Some(i as isize) {
                // Split the preceding row's trailing gap symmetrically above and below
                // the interlude slot so the breathing dots sit midway between both rows.
                let trailing_gap = last_visible_bottom
                    .map(|bottom| (cursor - bottom).max(0.0))
                    .unwrap_or(0.0);
                interlude_doc_top = Some(cursor - trailing_gap * 0.5);
                cursor += total_interlude_h;
            }
        }
        let total_height = cursor;

        let anchor_h = if self.style.anchor_viewport_h > 1.0 {
            self.style.anchor_viewport_h
        } else {
            input.viewport_h
        };
        // Round focal anchor to integer DIPs so settled active lyrics and small
        // translations land on exact physical pixel rows at 1x/2x/3x DPI.
        let anchor_y = (anchor_h * self.style.anchor_fraction + self.style.anchor_top_pad_px).round();
        let focal_top = if snap.focus_on_interlude
            && let Some(itop) = interlude_doc_top
        {
            itop
        } else {
            self.scratch_doc_y[focal]
        };
        let mut auto_scroll = (focal_top - anchor_y) as f64;
        let mut overflow_shift = 0.0_f32;
        if !snap.focus_on_interlude && !self.lines.is_empty() && input.viewport_h > 1.0 {
            let mut active_count = 0usize;
            let mut group_bottom = 0.0_f32;
            let mut last_main_bottom = 0.0_f32;
            for (i, line) in self.lines.iter().enumerate() {
                if !self.timeline.is_highlighted(i) {
                    continue;
                }
                let layout_h = if line.is_bg {
                    if self.scratch_bg_target_open[i] {
                        heights[i]
                    } else {
                        0.0
                    }
                } else {
                    heights[i]
                };
                if layout_h <= 0.01 {
                    continue;
                }
                active_count += 1;
                let row_bottom = self.scratch_doc_y[i] + layout_h;
                if row_bottom > group_bottom {
                    group_bottom = row_bottom;
                }
                if !line.is_bg && row_bottom > last_main_bottom {
                    last_main_bottom = row_bottom;
                }
            }
            if active_count >= 2 {
                let safe_bottom = (input.viewport_h * 0.84).max(anchor_y + heights[focal]);
                let top_safe = (input.viewport_h * 0.06 + self.style.anchor_top_pad_px).min(anchor_y);
                let overflow = group_bottom - (auto_scroll as f32 + safe_bottom);
                if overflow > 0.0 {
                    let max_keep_first = (anchor_y - top_safe).max(0.0);
                    overflow_shift = if overflow <= max_keep_first {
                        overflow
                    } else {
                        let target_bottom = if last_main_bottom > 0.0 {
                            last_main_bottom
                        } else {
                            group_bottom
                        };
                        (target_bottom - (auto_scroll as f32 + safe_bottom)).max(max_keep_first)
                    };
                    auto_scroll += overflow_shift as f64;
                }
            }
        }
        let overflow_changed = (overflow_shift - self.last_overflow_shift).abs() > 1.0;
        let anchor_shifted = focal_changed || overflow_changed;
        let max_scroll = (total_height - anchor_y).max(0.0) as f64;
        self.scroll.update_boundary(-anchor_y as f64, max_scroll);
        self.scroll.tick(input.wall_ms);
        self.scroll.poll_timers(input.wall_ms);

        self.last_wall_ms = input.wall_ms;
        if !self.prev_is_playing && input.is_playing && self.browsing {
            self.browse_idle_ms = input.wall_ms;
        }
        self.prev_is_playing = input.is_playing;

        let was_browsing = self.browsing;
        let actively_scrolling =
            self.thumb_held || self.scroll.is_interacting() || self.scroll.has_inertia();
        if (is_time_jumped || smooth_seek) && !self.thumb_held {
            self.browsing = false;
            self.browse_snapshot = None;
        } else if actively_scrolling {
            self.browsing = true;
            self.browse_idle_ms = input.wall_ms;
            self.browse_snapshot =
                Some((focal, snap.focus_on_interlude, snap.is_end_of_song));
        } else if self.browsing {
            let (prev_focal, prev_interlude, prev_end) = *self.browse_snapshot.get_or_insert((
                focal,
                snap.focus_on_interlude,
                snap.is_end_of_song,
            ));
            let target_top = self.scratch_doc_y[focal] - self.scroll.offset() as f32;
            let target_h = self.scratch_eff_heights[focal];
            let target_in_viewport =
                target_h > 0.0 && target_top < input.viewport_h && target_top + target_h > 0.0;
            let idle_elapsed = input.wall_ms - self.browse_idle_ms >= 3000.0;
            let focus_changed = prev_focal != focal
                || (prev_interlude && !snap.focus_on_interlude)
                || (!prev_end && snap.is_end_of_song);
            let target_active = snap.is_end_of_song || self.timeline.is_playing(focal);
            let focus_auto_resume = self.scroll.can_resume_auto_align(input.wall_ms)
                && !snap.focus_on_interlude
                && focus_changed
                && target_active
                && target_in_viewport;
            if input.is_playing && (idle_elapsed || focus_auto_resume) {
                self.browsing = false;
                self.browse_snapshot = None;
            }
        }
        let user_browsing = self.browsing || actively_scrolling;
        let just_exited_browsing = was_browsing && !user_browsing;
        let smooth_realign = just_exited_browsing || smooth_jump;
        let realign_policy = pos_y_spring_policy(
            true,
            snap.active_interlude.is_some(),
            interval_ms,
            snap.is_end_of_song,
        );
        let effective_y_params = if smooth_realign {
            SpringParams {
                stiffness: realign_policy.stiffness * s_scale,
                damping: realign_policy.damping * d_scale,
                mass: self.motion.spring_feel.mass(),
                soft: false,
            }
        } else {
            y_params
        };
        if !user_browsing {
            self.direct_scroll = false;
            self.scroll.reset(auto_scroll);
        }
        let direct_scroll = self.thumb_held || self.scroll.has_inertia() || self.direct_scroll;
        let scroll_offset = self.scroll.offset() as f32;

        if can_display_interlude
            && let (Some(anchor), Some(itop)) = (active_interlude_anchor, interlude_doc_top)
        {
            let next_idx = ((anchor + 1).max(0) as usize).min(self.lines.len() - 1);
            self.last_interlude_is_duet = self.lines[next_idx].is_duet;
            let inter_center_y = (itop - scroll_offset + total_interlude_h * 0.5) as f64;
            self.interlude_dots.set_transform(
                self.style.padding_x as f64,
                inter_center_y,
                hard_snap || !self.motion.enable_spring,
                effective_y_params,
            );
        }
        self.interlude_dots.update(dt_ms);

        // Sync structural text/word buffers in `out` ONLY when `doc_rev` changed.
        let sync_strings = out.doc_rev != self.doc_rev || out.rows.len() != self.lines.len();
        if sync_strings {
            out.rows.clear();
            out.rows.reserve(self.lines.len());
            for (i, line) in self.lines.iter().enumerate() {
                let words = line
                    .words
                    .iter()
                    .enumerate()
                    .map(|(wi, w)| WordRenderState {
                        word_index: wi,
                        text: w.word.clone(),
                        start_ms: w.start_time,
                        end_ms: w.end_time,
                        fill_progress: 0.0,
                        lift_em: 0.0,
                        scale: 1.0,
                        glow_alpha: 0.0,
                        glow_blur_em: 0.0,
                        char_emphasis: Vec::new(),
                    })
                    .collect();
                out.rows.push(RowRenderState {
                    index: i,
                    src_index: line.src_index,
                    start_ms: line.start_time,
                    end_ms: line.end_time,
                    y: 0.0,
                    height: 0.0,
                    scale: 1.0,
                    alpha: 0.0,
                    trans_alpha: 0.0,
                    blur_px: 0.0,
                    is_active: false,
                    is_passed: false,
                    is_duet: line.is_duet,
                    is_bg: line.is_bg,
                    word_timed: line.word_timed,
                    bg_expand: 0.0,
                    words,
                    translation: line.translated_lyric.clone(),
                    romanization: line.roman_lyric.clone(),
                });
            }
            out.credits.clone_from(&self.credits);
            out.doc_rev = self.doc_rev;
        }

        let trans_toggled =
            self.initialized && self.style.show_translation != self.prev_show_translation;
        let trans_target = if self.style.show_translation { 1.0 } else { 0.0 };
        if hard_snap || !self.motion.enable_spring {
            self.trans_reveal.set_position(trans_target);
        } else {
            self.trans_reveal.set_target_position(trans_target);
            self.trans_reveal.update(dt_secs);
        }
        let trans_reveal_raw = self.trans_reveal.position().clamp(0.0, 1.0) as f32;
        let trans_reveal_alpha = smoothstep01(trans_reveal_raw);
        let trans_animating = !self.trans_reveal.arrived();

        let mut any_spring_moving = self.scroll.is_interacting()
            || self.scroll.has_inertia()
            || self.interlude_dots.pending()
            || trans_animating;

        let moving_forward = if focal_changed {
            focal >= self.last_focal_index
        } else {
            overflow_shift >= self.last_overflow_shift
        };
        let can_shift_bg = self.initialized
            && !hard_snap
            && !smooth_realign
            && !focal_changed
            && !overflow_changed
            && !trans_toggled
            && !trans_animating
            && self.motion.enable_spring
            && !user_browsing
            && self.prev_doc_y.len() == self.scratch_doc_y.len()
            && (input.viewport_h - self.prev_viewport_h).abs() < 0.5;
        let scroll_bg_shift = if can_shift_bg {
            (scroll_offset - self.prev_scroll_offset) as f64
        } else {
            0.0
        };

        for (i, line) in self.lines.iter().enumerate() {
            let is_playing = self.timeline.is_playing(i);
            let is_highlighted = self.timeline.is_highlighted(i);
            let is_active = is_playing || is_highlighted;
            let parent_preview = line.is_bg
                && !is_active
                && self.rows[i]
                    .bg_parent
                    .is_some_and(|p| self.timeline.is_highlighted(p));
            let is_passed = !is_active && !parent_preview && (snap.is_end_of_song || i < focal);
            let raw_target_y = (self.scratch_doc_y[i] - scroll_offset) as f64;
            let dpr = self.style.dpi_scale.clamp(0.5, 4.0) as f64;
            let target_y = if direct_scroll {
                raw_target_y
            } else {
                (raw_target_y * dpr).round() / dpr
            };

            if is_time_jumped {
                self.rows[i].last_active_ms = if is_active {
                    Some(input.playhead_ms)
                } else {
                    None
                };
            } else if is_active {
                self.rows[i].last_active_ms = Some(input.playhead_ms);
            }
            let hold_ms = if snap.is_end_of_song { 260.0 } else { 140.0 };
            let outgoing_hold = !line.is_bg
                && !is_active
                && !is_time_jumped
                && self.rows[i].last_active_ms.is_some_and(|t_last| {
                    let since = input.playhead_ms - t_last;
                    (0.0..hold_ms).contains(&since)
                });

            let dist = i.abs_diff(focal) as f64;
            let delay_secs = if anchor_shifted
                && !user_browsing
                && !smooth_realign
                && self.motion.enable_spring
            {
                let on_leading_side =
                    (moving_forward && i < focal) || (!moving_forward && i > focal);
                if i == focal || is_active || parent_preview || on_leading_side {
                    0.0
                } else {
                    ((dist * eff_stagger_ms).min(self.motion.stagger_max_ms)) / 1000.0
                }
            } else {
                0.0
            };

            let target_blur = if !self.motion.enable_blur || is_active || parent_preview || user_browsing {
                0.0
            } else {
                // Measure blur distance from the active interlude slot (between `anchor` and `anchor + 1`),
                // or from before `focal` during a pre-intro gap where no row is highlighted yet.
                let (blur_dist, is_next) = if snap.focus_on_interlude
                    && let Some(inter) = snap.active_interlude
                {
                    let idx = i as isize;
                    if idx > inter.anchor_line_index {
                        ((idx - inter.anchor_line_index) as f64, true)
                    } else {
                        ((inter.anchor_line_index - idx + 1) as f64, false)
                    }
                } else if !is_passed && i >= focal && !self.timeline.is_highlighted(focal) {
                    ((i - focal + 1) as f64, true)
                } else {
                    (dist, i > focal)
                };
                let scale_factor = (self.motion.blur_max_px / 5.5).max(0.0);
                let raw = if blur_dist <= 1.0 {
                    if is_next {
                        (1.95 * self.motion.next_line_blur_scale) * scale_factor
                    } else {
                        1.20 * scale_factor
                    }
                } else if blur_dist <= 2.0 {
                    1.85 * scale_factor
                } else {
                    // Asymptotic depth-of-field curve so distant lines soften gracefully
                    // instead of washing out into an unreadable smear by line 4.
                    let extra = (blur_dist - 2.0).max(0.0) as f32;
                    (1.85 + 2.35 * (1.0 - (-extra * 0.34).exp())) * scale_factor
                };
                raw.min(self.motion.blur_max_px)
            } as f64;

            let dist_alpha_fade = if is_active || parent_preview {
                1.0
            } else {
                (1.0 - (dist - 1.0).max(0.0) as f32 * 0.08).clamp(0.68, 1.0)
            };
            let hide_passed =
                self.style.hide_passed_lines && input.is_playing && !user_browsing;
            let target_alpha = if is_active {
                if line.is_bg {
                    self.style.bg_lit_alpha()
                } else {
                    self.style.active_alpha
                }
            } else if parent_preview {
                self.style.bg_unlit_alpha()
            } else if outgoing_hold {
                let base_active = if line.is_bg {
                    self.style.bg_lit_alpha()
                } else {
                    self.style.active_alpha
                };
                let rest = if is_passed {
                    if hide_passed {
                        0.0
                    } else {
                        self.style.passed_alpha * dist_alpha_fade
                    }
                } else {
                    self.style.inactive_alpha * dist_alpha_fade
                };
                rest + (base_active - rest) * 0.72
            } else if is_passed {
                if hide_passed {
                    0.0
                } else {
                    self.style.passed_alpha * dist_alpha_fade
                }
            } else {
                self.style.inactive_alpha * dist_alpha_fade
            } as f64;

            let target_trans_alpha = if is_active {
                self.style.trans_active_alpha
            } else if parent_preview {
                (self.style.trans_inactive_alpha * 1.2).min(self.style.trans_active_alpha)
            } else if outgoing_hold {
                let rest = if is_passed && hide_passed {
                    0.0
                } else {
                    self.style.trans_inactive_alpha * dist_alpha_fade
                };
                rest + (self.style.trans_active_alpha - rest) * 0.72
            } else if is_passed && hide_passed {
                0.0
            } else {
                self.style.trans_inactive_alpha * dist_alpha_fade
            } as f64;

            let target_scale = if is_active {
                self.motion.active_line_scale as f64
            } else if input.is_playing {
                self.motion.inactive_line_scale as f64
            } else {
                1.0
            };

            let row_s = &mut self.rows[i];
            if hard_snap || !self.motion.enable_spring || direct_scroll {
                row_s.pos_y.update_params(effective_y_params);
                row_s.pos_y.set_position(target_y);
                row_s.last_scheduled_target_y = target_y;
                row_s.scale.set_position(target_scale);
                row_s.blur.set_position(target_blur);
                row_s.alpha.set_position(target_alpha);
                row_s.trans_alpha.set_position(target_trans_alpha);
            } else {
                if can_shift_bg {
                    let viewport_bg_shift =
                        (self.scratch_doc_y[i] - self.prev_doc_y[i]) as f64 - scroll_bg_shift;
                    if viewport_bg_shift.abs() > 1e-4 {
                        row_s.pos_y.shift_by(viewport_bg_shift);
                        row_s.last_scheduled_target_y += viewport_bg_shift;
                    }
                }
                if (anchor_shifted || smooth_realign) && !user_browsing {
                    if row_s.pos_y.params() != effective_y_params {
                        row_s.pos_y.update_params(effective_y_params);
                    }
                    if delay_secs > 0.0 {
                        row_s.pos_y.set_target_after(target_y, delay_secs);
                    } else {
                        row_s.pos_y.set_target_position(target_y);
                    }
                    row_s.last_scheduled_target_y = target_y;
                } else if (target_y - row_s.last_scheduled_target_y).abs() > 0.05 {
                    if user_browsing && row_s.pos_y.params() != effective_y_params {
                        row_s.pos_y.update_params(effective_y_params);
                    }
                    row_s.pos_y.set_target_position(target_y);
                    row_s.last_scheduled_target_y = target_y;
                } else if row_s.pos_y.params() != effective_y_params && row_s.pos_y.arrived() {
                    row_s.pos_y.update_params(effective_y_params);
                }

                row_s.scale.set_target_position(target_scale);
                row_s.blur.set_target_position(target_blur);
                row_s.alpha.set_target_position(target_alpha);
                row_s.trans_alpha.set_target_position(target_trans_alpha);

                row_s.pos_y.update(dt_secs);
                row_s.scale.update(dt_secs);
                row_s.blur.update(dt_secs);
                row_s.alpha.update(dt_secs);
                row_s.trans_alpha.update(dt_secs);
            }

            if !row_s.pos_y.arrived()
                || !row_s.scale.arrived()
                || !row_s.blur.arrived()
                || !row_s.alpha.arrived()
                || !row_s.trans_alpha.arrived()
                || !row_s.bg_expand.arrived()
            {
                any_spring_moving = true;
            }

            let row_out = &mut out.rows[i];
            if eval_row_words(
                line,
                row_s,
                self.motion.word_lift_scale,
                input.playhead_ms,
                is_active,
                is_passed,
                is_playing,
                &mut row_out.words,
            ) {
                any_spring_moving = true;
            }

            row_out.y = row_s.pos_y.position() as f32;
            row_out.height = self.scratch_eff_heights[i];
            row_out.scale = row_s.scale.position() as f32;
            row_out.alpha = row_s.alpha.position().clamp(0.0, 1.0) as f32;
            row_out.trans_alpha =
                (row_s.trans_alpha.position().clamp(0.0, 1.0) as f32) * trans_reveal_alpha;
            row_out.blur_px = row_s.blur.position().max(0.0) as f32;
            row_out.is_active = is_active;
            row_out.is_passed = is_passed;
            row_out.bg_expand = row_s.bg_expand.position().clamp(0.0, 1.0) as f32;
        }

        // Monotonic non-overlap invariant.
        let mut prev_floor: Option<f32> = None;
        for row in &mut out.rows {
            let collapsing_paired_bg = row.is_bg
                && self.rows[row.index].bg_parent.is_some()
                && !self.scratch_bg_target_open[row.index];
            if collapsing_paired_bg || (row.is_bg && row.bg_expand <= 0.001) || row.height <= 0.01 {
                continue;
            }
            if let Some(floor_y) = prev_floor
                && row.y < floor_y
            {
                row.y = floor_y;
            }
            let after_gap = if row.is_bg {
                self.style.line_gap * 0.16 * row.bg_expand
            } else {
                self.style.line_gap * 0.16
            };
            prev_floor = Some(row.y + row.height + after_gap);
        }

        self.display_scroll_offset = if user_browsing {
            self.scroll.offset()
        } else {
            (self.scratch_doc_y[focal] as f64 - self.rows[focal].pos_y.position())
                .clamp(self.scroll.min_offset(), self.scroll.max_offset())
        };
        std::mem::swap(&mut self.prev_doc_y, &mut self.scratch_doc_y);
        self.prev_scroll_offset = scroll_offset;
        self.prev_viewport_h = input.viewport_h;
        self.last_focal_index = focal;
        self.last_overflow_shift = overflow_shift;
        self.last_interlude_anchor = active_interlude_anchor;
        self.last_focus_on_interlude = snap.focus_on_interlude;
        self.prev_show_translation = self.style.show_translation;
        self.initialized = true;

        out.playhead_ms = input.playhead_ms;
        out.viewport_w = input.viewport_w;
        out.viewport_h = input.viewport_h;
        out.scroll_offset = scroll_offset;
        out.focal_index = focal;
        out.trans_reveal = trans_reveal_raw;
        out.interlude = self.interlude_dots.visible_snapshot().map(|(snapshot, _x, y)| {
            InterludeRenderState {
                anchor_line_index: active_interlude_anchor
                    .or_else(|| snap.active_interlude.map(|i| i.anchor_line_index))
                    .unwrap_or(-1),
                y: y as f32,
                is_duet: self.last_interlude_is_duet,
                snapshot,
            }
        });
        out.hovered_row = None;
        out.is_animating = input.is_playing || any_spring_moving;
    }

    /// Hit-test a viewport Y coordinate against the latest rendered frame, returning the row index.
    pub fn hit_test_row_index(frame: &LyricFrame, y: f32) -> Option<usize> {
        let mut best: Option<(usize, f32)> = None;
        for (i, r) in frame.rows.iter().enumerate() {
            if r.height <= 1.0 || r.alpha <= 0.01 || (r.is_bg && r.bg_expand <= 0.18) {
                continue;
            }
            let (pad_top, pad_bot) = if r.is_bg { (4.0, 6.0) } else { (6.0, 10.0) };
            if y >= r.y - pad_top && y <= r.y + r.height + pad_bot {
                // Prefer exact interior hits so a parent row's bottom padding never steals hover
                // from an adjacent harmony row.
                let dist = if y >= r.y && y <= r.y + r.height {
                    0.0
                } else {
                    (y - (r.y + r.height * 0.5)).abs()
                };
                if best.is_none_or(|(_, best_d)| dist < best_d) {
                    best = Some((i, dist));
                }
            }
        }
        best.map(|(i, _)| i)
    }

    /// Hit-test a viewport Y coordinate against the latest rendered frame.
    pub fn hit_test_row(frame: &LyricFrame, y: f32) -> Option<f64> {
        Self::hit_test_row_index(frame, y).map(|idx| frame.rows[idx].start_ms)
    }
}

#[allow(clippy::too_many_arguments)]
fn eval_row_words(
    line: &AmllLine,
    row_s: &RowSprings,
    word_lift_scale: f32,
    playhead_ms: f64,
    is_active: bool,
    is_passed: bool,
    is_playing: bool,
    words_out: &mut [WordRenderState],
) -> bool {
    let elapsed_line = playhead_ms - line.start_time;
    let line_settle = if playhead_ms <= line.end_time {
        1.0_f32
    } else {
        1.0 - smoothstep01(((playhead_ms - line.end_time) / 520.0) as f32)
    };
    let motion_live =
        line.word_timed && (is_active || line_settle > 0.001) && elapsed_line >= 0.0;
    let mut has_tail_motion = line.word_timed && !is_active && line_settle > 0.001 && elapsed_line >= 0.0;

    for (wi, (w, w_out)) in line.words.iter().zip(words_out.iter_mut()).enumerate() {
        let dur = (w.end_time - w.start_time).max(1) as f64;
        let fill_progress = if !is_active {
            if is_passed { 1.0 } else { 0.0 }
        } else if !is_playing || !line.word_timed {
            1.0
        } else {
            ((playhead_ms - w.start_time as f64) / dur).clamp(0.0, 1.0) as f32
        };

        let mut lift_em = 0.0_f32;
        let mut w_scale = 1.0_f32;
        let mut glow_alpha = 0.0_f32;
        let mut glow_blur_em = 0.0_f32;
        w_out.char_emphasis.clear();

        if motion_live {
            let g_idx = row_s.word_to_group[wi];
            let group = &row_s.word_groups[g_idx];
            let g_start = group.start_ms as f64;
            let g_end = group.end_ms as f64;
            let g_dur = (g_end - g_start).max(1000.0);
            let base_peak = if line.is_bg { 0.10 } else { 0.05 };
            let p = ((playhead_ms - g_start) / g_dur).clamp(0.0, 1.0) as f32;
            let buoyant = css_ease_out(p) * line_settle;
            lift_em = -base_peak * buoyant * word_lift_scale;
        }

        if let Some(emp) = &row_s.word_emphasis[wi] {
            if eval_syllable_emphasis(
                emp,
                playhead_ms,
                line.is_bg,
                word_lift_scale,
                &mut lift_em,
                &mut w_scale,
                &mut glow_alpha,
                &mut glow_blur_em,
                &mut w_out.char_emphasis,
            ) {
                has_tail_motion = true;
            }
        }

        w_out.fill_progress = fill_progress;
        w_out.lift_em = lift_em;
        w_out.scale = w_scale;
        w_out.glow_alpha = glow_alpha;
        w_out.glow_blur_em = glow_blur_em;
    }
    has_tail_motion
}
