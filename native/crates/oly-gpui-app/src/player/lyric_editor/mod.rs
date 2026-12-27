//! Standalone Lyric Editor window:
//! - Top toolbar (playback, live timecode, tap-to-sync, undo/redo, global shift, export, save)
//! - Upper-left inspector (role, start/end nudge, original/trans/roma fields, word split/merge)
//! - Upper-right window-style lyric stage (spring-damped scrolling, glass highlight box,
//!   inline double-click text editing, quick insert/delete pills)
//! - Bottom full-width NLE dual-layer timeline (song-wide lead/duet + harmony clip tracks
//!   with edge-resize handles, snap toggle, playhead scrub, plus a dedicated word-level
//!   fine-tuning track with push-pull seams).

pub mod model;
mod actions;
mod draw;
mod paint;

use draw::*;

use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui::{
    App, Context, CursorStyle, EntityInputHandler, FocusHandle, Focusable, IntoElement,
    InteractiveElement, KeyDownEvent, MouseButton, MouseDownEvent, MouseMoveEvent, MouseUpEvent,
    ParentElement, Render, ScrollDelta, ScrollEvent, Styled, WeakEntity, Window,
    WindowControlArea, canvas, div, point, px, size,
};
use oly_contracts::LyricDoc;
use oly_engine::export::LyricExportFormat;
use oly_ui::chrome;
use oly_ui::text_input::TextFieldState;

use super::model::Box4;
use super::view::PlayerView;
use model::{EditorDocState, EditorRole, EditorWord, fmt_ms};

const TOOLBAR_H: f32 = 46.0;
const STATUS_H: f32 = 26.0;
const NLE_H: f32 = 248.0;
const INSPECTOR_W: f32 = 376.0;
const STAGE_ROW_H: f32 = 72.0;
const STAGE_BG_ROW_H: f32 = 54.0;
const STAGE_TOP_PAD: f32 = 24.0;
const NLE_TRACK_LABEL_W: f32 = 86.0;


/// Lightweight live playback snapshot shared from [`PlayerView`] to the editor window.
#[derive(Clone, Copy, Debug, Default)]
pub struct EditorPlayState {
    pub position_ms: f64,
    pub playing: bool,
}

#[derive(Default)]
pub struct SharedEditorBridge {
    state: Mutex<EditorPlayState>,
}

impl SharedEditorBridge {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn update_play_state(&self, position_ms: f64, playing: bool) {
        let mut g = self.state.lock().unwrap_or_else(|e| e.into_inner());
        g.position_ms = position_ms;
        g.playing = playing;
    }

    pub fn read_play_state(&self) -> EditorPlayState {
        *self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ActiveField {
    RowText,
    InlineRowText,
    RowTrans,
    RowRoma,
    WordText,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum ClipDragKind {
    LeftEdge,
    RightEdge,
    Move,
}

#[derive(Clone, Debug)]
struct ClipDragState {
    row_idx: usize,
    kind: ClipDragKind,
    start_x: f32,
    orig_start_ms: i64,
    orig_end_ms: i64,
    orig_words: Vec<EditorWord>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum WordDragKind {
    LeftEdge,
    RightEdge,
    Move,
    Seam(usize),
}

#[derive(Clone, Copy, Debug)]
struct WordDragState {
    row_idx: usize,
    word_idx: usize,
    kind: WordDragKind,
    start_x: f32,
    orig_start_ms: i64,
    orig_end_ms: i64,
    ms_per_px: f64,
    locked_span: (i64, i64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Hit {
    PlayToggle,
    SeekBack,
    SeekFwd,
    TapSync,
    Undo,
    Redo,
    ShiftAllMinus,
    ShiftAllPlus,
    Export,
    Save,
    WinMin,
    WinMax,
    WinClose,
    // Right stage
    StageRow(usize),
    StageInlineEdit(usize),
    InsertLead,
    InsertHarmony,
    DeleteRow,
    // Left inspector
    Role(EditorRole),
    StartNudge(i64),
    StartSetNow,
    EndNudge(i64),
    EndSetNow,
    AutoSplit,
    WordSplit,
    WordMerge,
    WordStartNow,
    WordEndNow,
    Field(ActiveField),
    // Bottom NLE toolbar & tracks
    NleZoomOut,
    NleZoomIn,
    NleSnapToggle,
    NleFollowToggle,
    NleRuler,
    NleTrackBg,
    NleClip(usize),
    NleScrollbar,
    // Bottom word detail strip
    DetailBg,
    DetailWord(usize),
    DetailSeam(usize),
}

pub struct LyricEditorView {
    parent: WeakEntity<PlayerView>,
    bridge: Arc<SharedEditorBridge>,
    focus: FocusHandle,
    pub doc: EditorDocState,
    selected_row: usize,
    selected_word: Option<usize>,

    // Right stage spring-damped scroll state
    stage_scroll_y: f32,
    stage_target_y: f32,
    stage_vel_y: f32,
    last_stage_h: f32,
    last_stage_click: Option<(usize, Instant)>,

    // Bottom NLE timeline state
    nle_scroll_ms: f64,
    nle_px_per_sec: f32,
    nle_snap: bool,
    nle_follow: bool,
    nle_track_rect: Box4,
    nle_scrubbing: bool,
    nle_scroll_drag: Option<(f32, f64)>,
    clip_rects: Vec<(usize, Box4)>,
    clip_drag: Option<ClipDragState>,

    // Word detail strip state
    detail_rect: Box4,
    detail_span: (i64, i64),
    word_rects: Vec<(usize, Box4)>,
    seam_xs: Vec<(usize, f32)>,
    word_drag: Option<WordDragState>,

    // Text editing fields
    active_field: Option<ActiveField>,
    field_text: TextFieldState,
    field_trans: TextFieldState,
    field_roma: TextFieldState,
    field_word: TextFieldState,
    text_drag: Option<(ActiveField, Box4)>,

    cursor: Option<(f32, f32)>,
    hot: Vec<(Hit, Box4)>,
    status_msg: String,
    export_rx: Option<std::sync::mpsc::Receiver<Option<(std::path::PathBuf, u32)>>>,
    started: Instant,
    last_tick: Instant,
}


impl Focusable for LyricEditorView {
    fn focus_handle(&self, _cx: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl EntityInputHandler for LyricEditorView {
    fn text_for_range(
        &mut self,
        range: std::ops::Range<usize>,
        adjusted: &mut Option<std::ops::Range<usize>>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<String> {
        let field = self.active_field_mut()?;
        let (txt, adj) = field.text_for_utf16_range(range);
        *adjusted = Some(adj);
        Some(txt)
    }

    fn selected_text_range(
        &mut self,
        _ignore_disabled_input: bool,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<gpui::UTF16Selection> {
        let field = self.active_field_mut()?;
        Some(gpui::UTF16Selection {
            range: field.selected_utf16_range(),
            reversed: field.head < field.anchor,
        })
    }

    fn marked_text_range(
        &self,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<std::ops::Range<usize>> {
        match self.active_field? {
            ActiveField::RowText | ActiveField::InlineRowText => self.field_text.marked_utf16_range(),
            ActiveField::RowTrans => self.field_trans.marked_utf16_range(),
            ActiveField::RowRoma => self.field_roma.marked_utf16_range(),
            ActiveField::WordText => self.field_word.marked_utf16_range(),
        }
    }

    fn unmark_text(&mut self, _window: &mut Window, cx: &mut Context<Self>) {
        if let Some(field) = self.active_field_mut() {
            field.unmark();
            cx.notify();
        }
    }

    fn replace_text_in_range(
        &mut self,
        range: Option<std::ops::Range<usize>>,
        text: &str,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(field) = self.active_field_mut() {
            field.replace_text_in_utf16_range(range, text);
            self.commit_active_field(cx);
            cx.notify();
        }
    }

    fn replace_and_mark_text_in_range(
        &mut self,
        range: Option<std::ops::Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<std::ops::Range<usize>>,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(field) = self.active_field_mut() {
            field.replace_and_mark_text_in_utf16_range(range, new_text, new_selected_range_utf16);
            self.commit_active_field(cx);
            cx.notify();
        }
    }

    fn bounds_for_range(
        &mut self,
        _range_utf16: std::ops::Range<usize>,
        bounds: gpui::Bounds<gpui::Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<gpui::Bounds<gpui::Pixels>> {
        let af = self.active_field?;
        let rect = if af == ActiveField::InlineRowText {
            self.hot
                .iter()
                .rev()
                .find(|(h, _)| matches!(h, Hit::StageInlineEdit(_)))
                .map(|(_, r)| *r)
        } else {
            self.hot
                .iter()
                .rev()
                .find(|(h, _)| *h == Hit::Field(af))
                .map(|(_, r)| *r)
        }?;
        Some(gpui::bounds(
            point(bounds.origin.x + px(rect.x + 12.0), bounds.origin.y + px(rect.y + 4.0)),
            size(px(2.0), px((rect.h - 8.0).max(16.0))),
        ))
    }

    fn character_index_for_point(
        &mut self,
        _point: gpui::Point<gpui::Pixels>,
        _window: &mut Window,
        _cx: &mut Context<Self>,
    ) -> Option<usize> {
        None
    }
}

