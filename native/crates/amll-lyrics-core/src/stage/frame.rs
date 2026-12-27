//! Renderer-agnostic per-frame lyric state produced by [`super::LyricStage`].

use crate::interlude::InterludeSnapshot;

/// Per-frame external input fed by the host (playground or OverLyrics).
#[derive(Clone, Copy, Debug)]
pub struct FrameInput {
    pub playhead_ms: f64,
    pub wall_ms: f64,
    pub dt_ms: f64,
    pub is_playing: bool,
    pub viewport_w: f32,
    pub viewport_h: f32,
    pub force_seek: bool,
}

/// Per-character evaluated emphasis state for genuine held syllables (`>= long_syllable_ms`).
///
/// Ordinary words leave `WordRenderState::char_emphasis` empty so zero per-character
/// work happens on non-held syllables.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct CharEmphasisState {
    /// UTF-16 offset relative to the start of this word.
    pub utf16_offset: u32,
    /// UTF-16 length of this grapheme cluster.
    pub utf16_len: u32,
    /// Horizontal breathing fan-out offset in `em` (left chars shift left, right shift right).
    pub shift_x_em: f32,
    /// Vertical lift in `em` (negative moves upward).
    pub lift_em: f32,
    /// Character swell scale (`1.0` at rest, ~`1.09–1.11` on climactic held notes).
    pub scale: f32,
    /// Luminous tight halo alpha in `[0.0, 1.0]`.
    pub glow_alpha: f32,
}

/// Per-word evaluated karaoke + emphasis motion state for the current frame.
#[derive(Clone, Debug, PartialEq)]
pub struct WordRenderState {
    pub word_index: usize,
    pub text: String,
    pub start_ms: i64,
    pub end_ms: i64,
    /// Normalized fill progress in `[0.0, 1.0]` for soft karaoke sweep.
    pub fill_progress: f32,
    /// Vertical lift in `em` (negative moves upward).
    pub lift_em: f32,
    /// Word emphasis scale (`1.0` at rest).
    pub scale: f32,
    /// Long-syllable glow alpha in `[0.0, 1.0]`.
    pub glow_alpha: f32,
    /// Long-syllable glow blur radius in `em`.
    pub glow_blur_em: f32,
    /// Non-empty only when this syllable has active per-character long-note emphasis.
    pub char_emphasis: Vec<CharEmphasisState>,
}

/// Per-row evaluated geometry, blur, opacity, and word states.
#[derive(Clone, Debug, PartialEq)]
pub struct RowRenderState {
    pub index: usize,
    pub src_index: usize,
    pub start_ms: f64,
    pub end_ms: f64,
    pub y: f32,
    pub height: f32,
    pub scale: f32,
    pub alpha: f32,
    pub trans_alpha: f32,
    /// Continuous blur radius in DIPs (`0.0` = razor sharp).
    pub blur_px: f32,
    pub is_active: bool,
    pub is_passed: bool,
    pub is_duet: bool,
    pub is_bg: bool,
    pub word_timed: bool,
    /// Smooth expansion factor in `[0.0, 1.0]` for `is_bg` harmony rows.
    pub bg_expand: f32,
    pub words: Vec<WordRenderState>,
    pub translation: String,
    pub romanization: String,
}

/// Interlude indicator evaluated state.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct InterludeRenderState {
    pub anchor_line_index: isize,
    pub y: f32,
    pub is_duet: bool,
    pub snapshot: InterludeSnapshot,
}

/// Complete renderer-agnostic lyric frame.
///
/// Hosts that render at high refresh rates (60–240 Hz) should retain a single
/// `LyricFrame` across frames and pass it to [`super::LyricStage::step_into`]
/// so steady playback performs zero per-frame string or vector allocations.
#[derive(Clone, Debug)]
pub struct LyricFrame {
    /// Monotonic revision of the stage's loaded lyric text/credits, enabling
    /// O(1) cache validation in both [`super::LyricStage::step_into`] and GPU renderers.
    pub doc_rev: u64,
    pub playhead_ms: f64,
    pub viewport_w: f32,
    pub viewport_h: f32,
    pub scroll_offset: f32,
    pub focal_index: usize,
    pub rows: Vec<RowRenderState>,
    pub interlude: Option<InterludeRenderState>,
    pub credits: String,
    /// Optional row index currently hovered by the pointer for subtle Apple Music pill feedback.
    pub hovered_row: Option<usize>,
    /// Smooth translation reveal factor in `[0.0, 1.0]` driven by `LyricStyle::show_translation`.
    pub trans_reveal: f32,
    /// False when all springs have settled and playback is paused, allowing the
    /// host to skip GPU work to save power.
    pub is_animating: bool,
}

impl Default for LyricFrame {
    fn default() -> Self {
        Self {
            doc_rev: 0,
            playhead_ms: 0.0,
            viewport_w: 0.0,
            viewport_h: 0.0,
            scroll_offset: 0.0,
            focal_index: 0,
            rows: Vec::new(),
            interlude: None,
            credits: String::new(),
            hovered_row: None,
            trans_reveal: 1.0,
            is_animating: false,
        }
    }
}
