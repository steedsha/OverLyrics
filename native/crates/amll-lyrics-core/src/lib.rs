//! Pure Rust AMLL lyric data contract, timeline, wave-spring physics,
//! layout/wrapping helpers, karaoke mask, emphasis curves, and frame stage.

#![forbid(unsafe_code)]

pub mod config;
pub mod stage;

pub use oly_contracts::lyrics;
pub use oly_core::{easing, interlude, mask, scroll, timeline};

pub use config::{FontCrispness, LineAlign, LyricStyle, MotionConfig, SpringFeel};
pub use easing::BezierEasing;
pub use interlude::{InterludeDots, InterludeSnapshot};
pub use lyrics::{
    AmllLine, AmllWord, BgField, LineDisplayOptions, LyricDoc, LyricLine, Word, credit_names,
    doc_to_lines, is_cjk,
};
pub use mask::{MaskKeyframe, MaskSpec, MaskWord, alpha_at_x, position_at, word_keyframes};
pub use scroll::{
    AlignAnchor, Browsing, GeometryGeneration, InteractionKind, LayoutFrame, ScrollBounds,
    ScrollEngine, ScrollMetrics, ScrollReturn, ScrollStats, Spring, SpringParams, VisibleRange,
    align_fraction, pos_y_spring_policy, snap_settled,
};
pub use stage::{
    CharEmphasisState, FrameInput, InterludeRenderState, LyricFrame, LyricStage, RowRenderState,
    WordRenderState,
};
pub use timeline::{
    FocalTarget, FocusController, Interlude, LineWindow, MIN_INTERLUDE_GAP_MS, SeekDetector,
    Timeline, TimelineDiff, TimelineSnapshot,
};
