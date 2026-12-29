//! Directional-expanding Liquid Glass More Dock (PanelKind::More + optional PanelKind::MoreTools).
//! Decoupled into pure layout (layout), shared visual primitives (primitives), and composite painters (paint).

mod layout;
mod paint;
mod primitives;

use oly_ui::geometry::Box4;
use crate::player::view::PickerEntry;

pub use layout::{compute_compact_search_layout, compute_more_dock_layout};
pub(in crate::player) use layout::{
    compute_dock_stepper_rects, scroll_delta_to_strip_px, standalone_lyrics_card_width,
    standalone_lyrics_flags, step_dock_hits_feedback, step_dock_segmented_lens_3,
    step_refresh_spinner, step_standalone_lyrics_layout,
};
pub(in crate::player) use paint::{
    paint_compact_search_panel, paint_more_dock, paint_more_dock_tools,
};
pub use primitives::format_sync_short;
pub(in crate::player) use primitives::{
    entry_brand_visual, entry_tooltip_text, paint_brand_app_icon, paint_dock_anchor_and_div,
    paint_dock_pill_toggle, paint_dock_root_tile, paint_dock_segmented_3, paint_dock_stepper_well,
    paint_liquid_bubble_shell, source_brand_visual,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum MoreDockPage {
    #[default]
    Root,
    Sync,
    Lyrics,
    Media,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoreDockTarget {
    Close,
    Back,
    RootItem(u8),
    SyncMinus,
    SyncPlus,
    SyncReset,
    Candidate(usize),
    ScrollPrev,
    ScrollNext,
    AiTranslate,
    Search,
    Import,
    Refresh,
    PickFolder,
}

#[derive(Clone, Debug, Default)]
pub struct MoreDockLayout {
    pub page: MoreDockPage,
    pub expand_right: bool,
    pub opens_below: bool,
    pub narrow_split: bool,
    pub full_width: f32,
    pub bar: Box4,
    pub tools_bar: Option<Box4>,
    pub close_or_back: Box4,
    pub anchor_div_x: f32,
    pub root_items: Vec<(u8, Box4)>,
    pub sync_well: Box4,
    pub sync_minus: Box4,
    pub sync_value: Box4,
    pub sync_plus: Box4,
    pub strip_clip: Box4,
    pub strip_items: Vec<Box4>,
    pub strip_scroll_x: f32,
    pub max_scroll_x: f32,
    pub scroll_prev_btn: Option<Box4>,
    pub scroll_next_btn: Option<Box4>,
    pub can_scroll_prev: bool,
    pub can_scroll_next: bool,
    pub empty_folder_btn: Option<Box4>,
    pub tools_div_x: Option<f32>,
    pub ai_btn: Option<Box4>,
    pub tools_inner_div_x: Option<f32>,
    pub search_btn: Option<Box4>,
    pub import_btn: Option<Box4>,
    pub refresh_btn: Option<Box4>,
}

pub(in crate::player) struct MoreDockPaintProps<'a> {
    pub layout: &'a MoreDockLayout,
    pub expand: f32,
    pub content_alpha: f32,
    pub accent_hex: u32,
    pub light_panel: bool,
    pub sync_offset_ms: i64,
    pub sync_label: &'a str,
    pub sync_enabled: bool,
    pub candidates: &'a [PickerEntry],
    pub media_pinned: bool,
    pub manual_search_open: bool,
    pub refresh_angle: f32,
}


pub const COMPACT_SEARCH_BAR_H: f32 = 46.0;
pub const COMPACT_SEARCH_ROW_H: f32 = 48.0;

#[derive(Clone, Copy, Debug)]
pub struct CompactSearchLayout {
    pub rect: Box4,
    pub radius: f32,
    pub input_rect: Box4,
    pub submit_rect: Box4,
    pub list_rect: Option<Box4>,
    pub capacity: usize,
}
