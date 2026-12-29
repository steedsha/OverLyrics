//! The player view: one window, one frame, one GPU device.
//!
//! Everything the user sees is painted here, in this order: immersion
//! background, cover (still or motion), lyric rows, progress, toolbar, then the
//! glass panels on top. The panels are real glass: a paint hook copies the
//! region behind them out of the live render target, filters it, and composites
//! the panel back into its own texture in the same frame — no CPU readback and
//! no second renderer.
//!
//! Interaction is one state machine. The wheel, the touch pan and the scrollbar
//! thumb all move the same [`ScrollSurface`] offset, so the picture cannot drift
//! between two competing scroll positions, and the automatic follow only
//! resumes after the engine's debounce window has passed.

use std::path::PathBuf;
use std::sync::Arc;
use std::time::Instant;

use gpui::*;
use oly_contracts::lyrics::LyricDoc;
use oly_ui::glass_pass::{place_popover, Material, Rect as GlassRect, Side};
use oly_render::mask::position_at;

use crate::ui::controls::{Mode, ToolBarState};
use crate::ui::player::ScrollSurface;
use crate::ui::volume::{VolumePanel, VolumeSource, VolumeWrite, SLIDER_MAX, SLIDER_MIN};

#[path = "../translation_view.rs"]
mod translation_view;

use super::cadence::PresentCadence;
use super::chrome;
use super::{input,sync::SyncState};
use super::settings::{self,Settings,Control};
use super::icons::{self, Icon};
use oly_ui::panel_motion::PanelMotion;
use oly_ui::elastic::{Elastic,PressGesture};
use super::fonts;
use oly_ui::glass::GlassPanel;
use super::interaction::{Feedback, panel_pixels};
use super::model::{self as model, row_light, Box4, Display, Metrics, Row};
use super::paint::{self, RowLight};
use super::rows::{RowLines, Shaper};
use super::scene::{decode_cover_file, Cover, PlayerScene};

fn lyric_source_rank(config: &serde_json::Value, provider: &str) -> usize {
    let order = oly_engine::picker::SortPolicy::from_config(config)
        .display_source_order_with(true, oly_engine::apple_music::is_logged_in());
    order.iter().position(|s| s == provider).unwrap_or(order.len())
}


mod bridge_desktop;
mod bridge_tray;
mod bridge_wallpaper;
mod bridges;
mod classic_rows;
mod events;
mod frame_paint;
mod handlers;
mod ime;
mod live_poll;
#[cfg(feature = "qa-capture")]
mod qa_audit;
mod render;
mod render_overlays;
mod render_sync;
mod state;
mod surfaces;
#[cfg(test)]
mod tests;
mod types;
mod windows;

pub(super) use frame_paint::*;
use state::{ManualSearchState, MotionSurfaceState, PresenceState, QaState, TranslationSyncState, VolumeSyncState, WallpaperRuntimeState};
pub use types::*;

pub(super) fn effective_mode_for(wp_active: bool, tool_mode: Option<Mode>) -> Mode {
    if wp_active {
        Mode::Window
    } else {
        tool_mode.unwrap_or(Mode::Window)
    }
}

pub(super) fn profile_for_mode(mode: Mode, show_cover: bool) -> &'static str {
    if matches!(mode, Mode::Mini | Mode::Lyrics) {
        "mini"
    } else if show_cover {
        "cover"
    } else {
        "nocover"
    }
}

/// Handles, bridges, and pending-launch flags for standalone sidecar/child windows.
pub(super) struct ChildWindows {
    pub(super) settings_child: Option<AnyWindowHandle>,
    pub(super) settings_child_view: Option<WeakEntity<PlayerView>>,
    pub(super) pending_settings_window: Option<usize>,
    pub(super) pending_settings_after_mode: Option<usize>,
    pub(super) sync_settings_child_config: bool,
    pub(super) desktop_child: Option<AnyWindowHandle>,
    pub(super) desktop_child_view: Option<WeakEntity<super::desktop_lyrics::DesktopLyricsView>>,
    pub(super) desktop_bridge: Arc<super::desktop_lyrics::SharedDesktopBridge>,
    pub(super) editor_child: Option<AnyWindowHandle>,
    pub(super) editor_child_view: Option<WeakEntity<super::lyric_editor::LyricEditorView>>,
    pub(super) editor_bridge: Arc<super::lyric_editor::SharedEditorBridge>,
    pub(super) pending_editor_row: Option<usize>,
    pub(super) desktop_rows_cache: Arc<Vec<Row>>,
    pub(super) desktop_candidates_cache: Arc<Vec<PickerEntry>>,
    pub(super) desktop_manual_search_cache: Arc<Vec<PickerEntry>>,
    pub(super) desktop_candidates_next_ms: f64,
    pub(super) pending_desktop_lyrics: bool,
    pub(super) tray: Option<super::tray::TrayService>,
    pub(super) tray_menu: Option<AnyWindowHandle>,
    pub(super) tray_bridge: Arc<super::tray::SharedTrayBridge>,
    pub(super) close_dialog: Option<AnyWindowHandle>,
    pub(super) close_dialog_bridge: Arc<super::close_dialog::SharedCloseDialogBridge>,
    pub(super) pending_close_dialog: bool,
    pub(super) pending_minimize_to_tray: bool,
    pub(super) wallpaper_control_bar: Option<AnyWindowHandle>,
    pub(super) wallpaper_control_bar_view: Option<WeakEntity<super::wallpaper::control_bar::WallpaperControlBar>>,
    pub(super) wallpaper_bridge: Arc<super::wallpaper::SharedWallpaperBridge>,
}

/// The player.
pub struct PlayerView {
    cfg: ViewConfig,
    settings_host: Option<SettingsHost>,
    children: ChildWindows,
    main_hwnd: Option<isize>,
    aspect_resize_lock: Option<(Mode, u32)>,
    window_min_track_lock: Option<u32>,
    pending_lyrics_size_save: Option<((f32, f32), f64)>,
    pending_lyrics_size_reset: bool,
    window_shadow: oly_ui::window_shadow::WindowShadow,
    wp: WallpaperRuntimeState,
    last_local_scan_version: u64,
    pending_import_rx: Option<std::sync::mpsc::Receiver<Option<PathBuf>>>,
    pending_folder_rx: Option<std::sync::mpsc::Receiver<Option<PathBuf>>>,
    pending_data_dir_rx: Option<std::sync::mpsc::Receiver<Option<PathBuf>>>,
    pending_apple_login_rx: Option<std::sync::mpsc::Receiver<Result<(String, String), String>>>,
    native_background: Option<bool>,
    doc_auto_picked: bool,
    auto_pick_persisted: bool,
    trans: TranslationSyncState,
    pending_desktop_cfg_save: Option<(super::desktop_lyrics::DesktopLyricsConfig, f64)>,
    pressed_candidate: Option<(String,String,usize)>,
    focus: FocusHandle,
    scene: Option<PlayerScene>,
    bg_surface: Option<CustomSurfaceHandle>,
    bg_size: (u32, u32),
    bg_gen: u64,
    cover: Option<Cover>,
    cover_surface: Option<CustomSurfaceHandle>,
    prev_cover_surface: Option<CustomSurfaceHandle>,
    about_icon_surface: Option<CustomSurfaceHandle>,
    cover_size: (u32, u32),
    motion_surface: Option<CustomSurfaceHandle>,
    motion_size: (u32, u32),
    amll: super::amll_bridge::AmllLyricsBridge,
    amll_doc_rev: u64,
    amll_hidden_since_ms: Option<f64>,
    amll_release_timer_pending: bool,
    fusion_release_timer_pending: bool,
    memory_lifecycle: oly_core::MemoryLifecycle,
    memory_timer_pending: bool,
    last_phys_size: (u32, u32),
    last_resize_ms: f64,
    pending_resize_settle: bool,
    resize_settle_timer_pending: bool,
    paced_redraw_pending: bool,
    was_visible: bool,

    shaper: Shaper,
    display: Display,
    settings: Settings,
    sync:SyncState,
    pending_mode:Option<u8>,
    active_switch_rubber: Option<Hot>,
    switch_rubbers: Vec<(Hot, oly_ui::rubber::RubberStretch)>,
    segmented_drag: Option<(usize, &'static str, Box4, usize)>,
    source_reorder_drag: Option<usize>,
    pre_fullscreen_mode: u8,
    last_fullscreen: bool,
    always_on_top: bool,
    applied_always_on_top: Option<bool>,
    window_controls_alpha: f32,
    mode_bar_open: bool,
    mode_bar_expand: f32,
    more_dock_page: super::ui_v2::more_menu::MoreDockPage,
    more_dock_expand: f32,
    more_dock_width_spring: oly_core::scroll::Spring,
    more_dock_scroll_x: oly_core::scroll::Spring,
    more_dock_max_scroll_x: f32,
    more_dock_rect: Option<Box4>,
    more_dock_strip_rect: Option<Box4>,
    more_dock_strip_drag: Option<(f32, f32, bool)>,
    cover_bar_open: bool,
    cover_bar_anchor: (f32, f32),
    cover_bar_rect: Option<Box4>,
    cover_pill_alpha: f32,
    last_cover_rect: Box4,
    portrait_header_wake_ms: f64,
    portrait_fusion_header_alpha: f32,
    portrait_header_hide_pending: bool,
    pending_minimize: bool,
    pending_quit: bool,
    quitting: bool,
    picker_scroll_spring: oly_core::scroll::Spring,
    picker_capacity:usize,
    picker_kind: PickerKind,
    picker_locked: bool,
    cover_hover_enter_ms: Option<f64>,
    last_cover_sub_rect: Option<Box4>,
    hover_seek_enter_ms: Option<f64>,
    hover_seek_preview_ms: Option<f64>,
    fps_window_start_ms: f64,
    fps_window_frames: u32,
    fps_display: u32,
    manual_search: ManualSearchState,
    chrome_wake_ms:f64,
    cursor_idle_ms: f64,
    cursor_hide_pending: bool,
    slider_last_click: Option<(u8, f64)>,
    slider_fine_anchor: Option<(u8, f32, f64)>,
    toast: Option<(String, f64)>,
    toast_alpha: f32,
    tooltip_hover: Option<(Hot, f64)>,
    tooltip_last: Option<(String, Box4)>,
    tooltip_alpha: f32,
    tooltip_wake_pending: bool,
    browse_idle_ms: f64,
    lyrics_user_hidden: bool,
    lyrics_auto_hidden: bool,
    lyrics_user_force_shown: bool,
    lyrics_center: oly_core::scroll::Spring,
    lyrics_reveal_alpha: f32,
    staged_mode:Option<u8>,
    wide_size:Option<(f32,f32)>,
    last_window_bounds:Option<WindowBounds>,
    mode_transition:Option<super::transition::ModeTransition>,
    active_compact_morph: Option<CompactMorph>,
    geometry_memory:super::transition::WindowGeometryMemory,
    vol_sync: VolumeSyncState,
    motion_art: MotionSurfaceState,
    presence: PresenceState,
    cover_accent_hex: Option<u32>,
    island_wake_ms: f64,
    island_drop: f32,
    cover_gone_at_ms: Option<f64>,
    compact_chrome_alpha: f32,
    window_chrome_alpha: f32,
    window_chrome_hide_pending: bool,
    window_meta_glide: f32,
    window_meta_hide_since: Option<f64>,
    window_meta_wake_since: Option<f64>,
    album_meta_alpha: f32,
    cover_scale_spring: oly_core::scroll::Spring,
    cover_vis_spring: oly_core::scroll::Spring,
    fusion_mix_spring: oly_core::scroll::Spring,
    extended_mix_spring: oly_core::scroll::Spring,
    lyrics_fusion_morph: oly_core::scroll::Spring,
    portrait_morph: oly_core::scroll::Spring,
    portrait_target: f64,
    portrait_drag: Option<PortraitDrag>,
    cover_swipe_spring: oly_core::scroll::Spring,
    fonts: fonts::Registration,
    doc: Option<LyricDoc>,
    doc_provider:String,
    doc_identity:Option<(String,String)>,
    cached_artist_label: (String, String, String),
    title_marquee: MarqueeSlot,
    artist_marquee: MarqueeSlot,
    rows: Vec<Row>,
    lyric_timeline: super::playback::LyricTimeline,
    lines: Vec<oly_contracts::lyrics::AmllLine>,

    position_ms: f64,
    duration_ms: f64,
    playing: bool,
    source: Source,
    live: Option<crate::live::LiveSession>,
    cover_dirty: bool,
    live_poll_pending: bool,

    scroll: ScrollSurface,
    follow: model::FollowMotion,
    group_motion: Vec<model::RowMotion>,
    group_bg_slide: Vec<model::RowMotion>,
    group_bg_alpha: Vec<f32>,
    group_passed_alpha: Vec<f32>,
    main_scale: Vec<model::RowMotion>,
    bg_scale: Vec<model::RowMotion>,
    focus_controller: oly_core::timeline::FocusController,
    interlude_dots: oly_core::interlude::InterludeDots,
    bottom_text: String,
    bottom_motion: Option<model::RowMotion>,
    bottom_alpha: f32,
    bottom_target_alpha: f32,
    pos_y_params: oly_core::scroll::SpringParams,
    pending_seek: bool,
    seek_preview_ms: Option<f64>,
    prev_player_offset_ms: f64,
    prev_playing: bool,
    prev_viewport: (f32, f32),
    prev_display: Option<Display>,
    browse_state: Option<(usize, bool, bool)>,
    thumb_elastic: oly_ui::elastic::Elastic,
    tool: ToolBarState,
    volume: VolumePanel,

    chrome: Chrome,
    hot: Vec<(Hot, Box4)>,
    panel_bounds: Vec<Box4>,
    pressed: Option<Hot>,
    feedback: Vec<(Hot, Feedback)>,
    elastic: Vec<(Hot,Elastic)>,
    press_gesture: PressGesture,
    drag_thumb: Option<(f32, f64)>,
    dropdown_scroll_drag: Option<f32>,
    dropdown_scroll_press: f32,
    picked: usize,
    /// Whether the version list is showing inside the more panel. It is its own
    /// flag: a selected candidate index and "the list is open" are different
    /// facts, and overloading one integer made the first row click close the
    /// list it had just opened.
    picker_open: bool,

    panel_motion: [PanelMotion;4],
    settings_sheet_offset: [f32; 2],
    settings_sheet_drag: Option<(f32, f32, [f32; 2])>,
    text_drag: Option<(Box4, bool)>,
    picker_refresh_angle: f32,
    picker_refresh_spinning: bool,
    picker_refresh_active: bool,
    translation_motion: Feedback,
    lyric_hover: super::interaction::LyricHover,
    mode_lens: chrome::SegmentedLens,
    cover_lens: chrome::SegmentedLens,
    glass: GlassSlots,
    sync_repeat: oly_ui::interaction::StepperRepeat,
    play_morph: oly_ui::spring::Spring,

    /// The scripted interaction pass. `None` on every normal launch; the QA
    /// harness opts in so a recording can exercise the real entry points.
    scenario: Option<Scenario>,

    frames: u64,
    started: Instant,
    last_ms: f64,
    cadence: PresentCadence,
    cursor: Option<(f32, f32)>,
    qa: QaState,
    hdr_last_poll_ms: f64,
    hdr_applied: (bool, u32, u32),
}

impl PlayerView {
    pub fn new(cfg: ViewConfig, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let registration = if cfg.settings_only {
            fonts::Registration {
                all: Vec::new(),
                bundled: Vec::new(),
            }
        } else {
            match fonts::register(&cx.text_system()) {
                Ok(registration) => registration,
                Err(error) => {
                    log::warn!("font registration failed: {error:#}");
                    fonts::Registration {
                        all: cx.text_system().all_font_names(),
                        bundled: Vec::new(),
                    }
                }
            }
        };
        if !cfg.settings_only {
            fonts::init_system_font_catalog(&registration.all);
            let (latin, cjk) = fonts::requested_families();
            if !fonts::has_family(&registration.all, latin) {
                log::warn!("{latin:?} is not registered; text will fall back");
            }
            log::info!(
                "fonts registered ({}): CJK {}",
                registration.all.len(),
                fonts::cjk_status(&registration)
            );
            let cjk_present = fonts::has_family(&registration.all, cjk);
            if !cjk_present {
                log::warn!(
                    "{cjk:?} is not registered; CJK glyphs fall back to a platform face. \
                     The experiment records this instead of shipping a substitute."
                );
            }
        }

        let shaper = Shaper::new(
            cx.text_system().clone(),
            if cfg.settings_only { 0 } else { 128 },
        );
        let scenario = cfg.scenario.as_deref().and_then(Scenario::named);
        let sync=SyncState::new(cfg.source==Source::Live);
        let start_idle = cfg.source == Source::Live && !cfg.settings_only;
        let tray_bridge = super::tray::SharedTrayBridge::new();
        let tray = if cfg.source == Source::Live && !cfg.settings_only {
            Some(super::tray::TrayService::start(tray_bridge.clone()))
        } else {
            None
        };
        let children = ChildWindows {
            settings_child: None,
            settings_child_view: None,
            pending_settings_window: None,
            pending_settings_after_mode: None,
            sync_settings_child_config: false,
            desktop_child: None,
            desktop_child_view: None,
            desktop_bridge: super::desktop_lyrics::SharedDesktopBridge::new(),
            editor_child: None,
            editor_child_view: None,
            editor_bridge: super::lyric_editor::SharedEditorBridge::new(),
            pending_editor_row: None,
            desktop_rows_cache: Arc::new(Vec::new()),
            desktop_candidates_cache: Arc::new(Vec::new()),
            desktop_manual_search_cache: Arc::new(Vec::new()),
            desktop_candidates_next_ms: 0.0,
            pending_desktop_lyrics: false,
            tray,
            tray_menu: None,
            tray_bridge: tray_bridge.clone(),
            close_dialog: None,
            close_dialog_bridge: super::close_dialog::SharedCloseDialogBridge::new(),
            pending_close_dialog: false,
            pending_minimize_to_tray: false,
            wallpaper_control_bar: None,
            wallpaper_control_bar_view: None,
            wallpaper_bridge: super::wallpaper::SharedWallpaperBridge::new(),
        };
        let main_hwnd = if cfg.settings_only {
            None
        } else {
            oly_ui::win32_window::hwnd_from_window(window)
        };
        let mut this = Self {settings_host:None,children,main_hwnd,aspect_resize_lock:None,window_min_track_lock:None,pending_lyrics_size_save:None,pending_lyrics_size_reset:false,window_shadow:oly_ui::window_shadow::WindowShadow::new(),wp:WallpaperRuntimeState::default(),last_local_scan_version:0,pending_import_rx:None,pending_folder_rx:None,pending_data_dir_rx:None,pending_apple_login_rx:None,native_background:None,doc_auto_picked:false,auto_pick_persisted:false,trans:TranslationSyncState::default(),pending_desktop_cfg_save:None,pressed_candidate:None,
            cfg,
            focus: cx.focus_handle(),
            scene: None,
            bg_surface: None,
            bg_size: (0, 0),
            bg_gen: 0,
            cover: None,
            cover_surface: None,
            prev_cover_surface: None,
            about_icon_surface: None,
            cover_size: (0, 0),
            motion_surface: None,
            motion_size: (0, 0),
            amll: super::amll_bridge::AmllLyricsBridge::new(),
            amll_doc_rev: 0,
            amll_hidden_since_ms: None,
            amll_release_timer_pending: false,
            fusion_release_timer_pending: false,
            memory_lifecycle: oly_core::MemoryLifecycle::new(),
            memory_timer_pending: false,
            last_phys_size: (0, 0),
            last_resize_ms: -10_000.0,
            pending_resize_settle: false,
            resize_settle_timer_pending: false,
            paced_redraw_pending: false,
            was_visible: true,
            shaper,
            display: Display::default(),
            settings:Settings::default(),
            sync,pending_mode:None,active_switch_rubber:None,switch_rubbers:Vec::new(),segmented_drag:None,source_reorder_drag:None,pre_fullscreen_mode:2,last_fullscreen:false,always_on_top:false,applied_always_on_top:None,window_controls_alpha:0.0,mode_bar_open:false,mode_bar_expand:0.0,more_dock_page:super::ui_v2::more_menu::MoreDockPage::Root,more_dock_expand:0.0,more_dock_width_spring:{let mut s=oly_core::scroll::Spring::new(0.0);s.update_params(oly_core::scroll::SpringParams::new(280.0,33.5));s},more_dock_scroll_x:{let mut s=oly_core::scroll::Spring::new(0.0);s.update_params(oly_core::scroll::SpringParams::new(240.0,26.0));s},more_dock_max_scroll_x:0.0,more_dock_rect:None,more_dock_strip_rect:None,more_dock_strip_drag:None,cover_bar_open:false,cover_bar_anchor:(0.0,0.0),cover_bar_rect:None,cover_pill_alpha:0.0,last_cover_rect:Box4::default(),portrait_header_wake_ms:-10_000.0,portrait_fusion_header_alpha:0.0,portrait_header_hide_pending:false,pending_minimize:false,pending_quit:false,quitting:false,picker_scroll_spring:{let mut s=oly_core::scroll::Spring::new(0.0);s.update_params(oly_core::scroll::SpringParams::new(220.0,26.0));s},picker_capacity:4,picker_kind:PickerKind::Lyrics,picker_locked:false,cover_hover_enter_ms:None,last_cover_sub_rect:None,hover_seek_enter_ms:None,hover_seek_preview_ms:None,fps_window_start_ms:0.0,fps_window_frames:0,fps_display:0,manual_search:ManualSearchState::default(),chrome_wake_ms:0.,cursor_idle_ms:0.,cursor_hide_pending:false,slider_last_click:None,slider_fine_anchor:None,toast:None,toast_alpha:0.0,tooltip_hover:None,tooltip_last:None,tooltip_alpha:0.0,tooltip_wake_pending:false,browse_idle_ms:0.,lyrics_user_hidden:false,lyrics_auto_hidden:start_idle,lyrics_user_force_shown:false,lyrics_center:{let mut s=oly_core::scroll::Spring::new(if start_idle {1.0} else {0.0});s.update_params(oly_core::scroll::SpringParams::new(140.0,22.0));s},lyrics_reveal_alpha:if start_idle {0.0} else {1.0},staged_mode:None,wide_size:None,last_window_bounds:None,
            mode_transition:None,active_compact_morph:None,geometry_memory:Default::default(),
            vol_sync:VolumeSyncState::default(),
            motion_art:MotionSurfaceState::default(),
            presence: PresenceState::new(start_idle),
            cover_accent_hex:None,island_wake_ms:-10_000.0,island_drop:0.0,cover_gone_at_ms:None,compact_chrome_alpha:1.0,window_chrome_alpha:1.0,window_chrome_hide_pending:false,window_meta_glide:0.0,window_meta_hide_since:None,window_meta_wake_since:None,album_meta_alpha:1.0,
            cover_scale_spring: {
                let mut s = oly_core::scroll::Spring::new(1.0);
                s.update_params(oly_core::scroll::SpringParams::new(260.0, 24.0));
                s
            },
            cover_vis_spring: {
                let mut s = oly_core::scroll::Spring::new(1.0);
                s.update_params(oly_core::scroll::SpringParams::new(62.0, 15.8));
                s
            },
            fusion_mix_spring: {
                let mut s = oly_core::scroll::Spring::new(1.0);
                s.update_params(oly_core::scroll::SpringParams::new(72.0, 17.0));
                s
            },
            extended_mix_spring: {
                let mut s = oly_core::scroll::Spring::new(0.0);
                s.update_params(oly_core::scroll::SpringParams::new(72.0, 17.0));
                s
            },
            lyrics_fusion_morph: {
                let mut s = oly_core::scroll::Spring::new(if start_idle { 0.0 } else { 1.0 });
                s.update_params(oly_core::scroll::SpringParams::new(160.0, 24.0));
                s
            },
            portrait_morph: {
                let mut s = oly_core::scroll::Spring::new(1.0);
                s.update_params(oly_core::scroll::SpringParams::new(220.0, 26.0));
                s
            },
            portrait_target: 1.0,
            portrait_drag: None,
            cover_swipe_spring: {
                let mut s = oly_core::scroll::Spring::new(0.0);
                s.update_params(oly_core::scroll::SpringParams::new(320.0, 28.0));
                s
            },
            fonts: registration,
            doc: None,
            doc_provider:String::new(),doc_identity:None,
            cached_artist_label: (String::new(), String::new(), String::new()),
            title_marquee: MarqueeSlot::default(),
            artist_marquee: MarqueeSlot::default(),
            rows: Vec::new(),
            lines: Vec::new(),
            position_ms: 0.0,
            duration_ms: 0.0,
            playing: true,
            source: Source::Replay,
            live: None,
            cover_dirty: false,
            live_poll_pending: false,
            scroll: ScrollSurface::new(),
            follow: model::FollowMotion::default(),
            lyric_timeline: Default::default(),
            group_motion: Vec::new(),
            group_bg_slide: Vec::new(),
            group_bg_alpha: Vec::new(),
            group_passed_alpha: Vec::new(),
            main_scale: Vec::new(),
            bg_scale: Vec::new(),
            focus_controller: oly_core::timeline::FocusController::new(),
            interlude_dots: oly_core::interlude::InterludeDots::new(),
            bottom_text: String::new(),
            bottom_motion: None,
            bottom_alpha: 0.2,
            bottom_target_alpha: 0.2,
            pos_y_params: Display::default().spring_params(),
            pending_seek: false,
            seek_preview_ms: None,
            prev_player_offset_ms: 0.0,
            prev_playing: true,
            prev_viewport: (0.0, 0.0),
            prev_display: None,
            browse_state: None,
            thumb_elastic: Default::default(),
            tool: ToolBarState::new(Mode::Window),
            volume: VolumePanel::open("", None, VolumeSource::Internal),
            chrome: Chrome::default(),
            hot: Vec::new(),
            panel_bounds: Vec::new(),
            pressed: None,
            feedback: Vec::new(),
            elastic: Vec::new(),
            press_gesture: PressGesture::default(),
            drag_thumb: None,
            dropdown_scroll_drag: None,
            dropdown_scroll_press: 0.0,
            picked: 0,
            picker_open: false,
            panel_motion: std::array::from_fn(|_| PanelMotion::default()),
            settings_sheet_offset: [0.0, 0.0],
            settings_sheet_drag: None,
            text_drag: None,
            picker_refresh_angle: 0.0,
            picker_refresh_spinning: false,
            picker_refresh_active: false,
            lyric_hover: Default::default(),
            translation_motion: Feedback { hover: 1.0, press: 0.0, ..Default::default() },
            mode_lens: chrome::SegmentedLens::default(),
            cover_lens: chrome::SegmentedLens::default(),
            glass: GlassSlots::default(),
            sync_repeat: oly_ui::interaction::StepperRepeat::default(),
            play_morph: {
                super::interaction::state_icon_spring(1.0)
            },
            scenario,
            frames: 0,
            started: Instant::now(),
            last_ms: 0.0,
            cadence: PresentCadence::new(),
            cursor: None,
            qa: QaState::default(),
            hdr_last_poll_ms: -2000.0,
            hdr_applied: (false, 800, 100),
        };

        if this.cfg.start_mini {
            this.tool = ToolBarState::new(Mode::Mini);
            this.wide_size = Some((1272.0, 843.0));
        }
        match this.cfg.start_mode.as_deref() {
            Some("window") => {
                this.tool = ToolBarState::new(Mode::Window);
            }
            Some("album") => {
                this.tool = ToolBarState::new(Mode::Album);
                this.wide_size = Some((1272.0, 843.0));
            }
            Some("wallpaper") => {
                this.tool = ToolBarState::new(Mode::Window);
                this.wp.pending_enter = true;
            }
            Some("tray") => {
                this.children.pending_minimize_to_tray = true;
            }
            Some("desktop") => {
                this.children.pending_desktop_lyrics = true;
            }
            _ => {}
        }
        this.source = this.cfg.source.clone();
        if this.source == Source::Live {
            match crate::live::LiveSession::start() {
                Ok(live) => {this.settings=Settings::with_store(live.config.clone());this.live = Some(live);},
                Err(error) => log::error!("live startup failed: {error:#}"),
            }
            this.playing = false;
            #[cfg(windows)]
            {
                let ignore_browser = this
                    .settings
                    .config
                    .pointer("/window/ignoreBrowserSmtc")
                    .and_then(serde_json::Value::as_bool)
                    .unwrap_or(true);
                oly_platform_win::smtc::winrt::set_ignore_browser_smtc(ignore_browser);
                let proxy = this
                    .settings
                    .config
                    .pointer("/window/updateProxyUrl")
                    .and_then(serde_json::Value::as_str)
                    .unwrap_or("");
                oly_platform_win::http::set_update_proxy(proxy);
            }
        }
        this.sync_profile_display();
        if !this.cfg.settings_only {
            this.always_on_top = this
                .settings
                .config
                .pointer("/window/alwaysOnTop")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false);
            if let Some(lw) = this
                .settings
                .config
                .pointer("/window/lyricsWidth")
                .and_then(serde_json::Value::as_f64)
            {
                let clamped = super::transition::clamp_lyrics_size(lw as f32);
                if (clamped.0 - super::transition::MINI_WIDTH).abs() > 0.5 {
                    this.geometry_memory.lyrics_size = Some(clamped);
                }
            }
        }
        this.pos_y_params = this.display.spring_params();
        this.prev_playing = this.playing;
        this.play_morph = {
            super::interaction::state_icon_spring(if this.playing { 1.0 } else { 0.0 })
        };
        this.cover_scale_spring.set_position(if this.playing || this.display.uses_fusion() { 1.0 } else { 0.74 });
        this.cover_vis_spring.set_position(if this.display.show_cover { 1.0 } else { 0.0 });
        this.fusion_mix_spring.set_position(0.0);
        this.interlude_dots.set_playing(this.playing);
        if !this.cfg.settings_only {
            if let Some(device) = window.gpu_device_handle().ok() {
                this.scene = Some(PlayerScene::new(device.0, device.1));
            } else {
                log::error!("no GPU device handle: the background and motion cover stay dark");
            }
        }

        if let Some(path) = this.cfg.cover.clone() {
            match decode_cover_file(&path) {
                Ok(cover) => {
                    this.install_cover(cover, None, true);
                    if this.display.uses_fusion() {
                        this.fusion_mix_spring.set_position(1.0);
                    }
                }
                Err(error) => log::warn!("cover {}: {error:#}", path.display()),
            }
        }
        if let Some(path) = this.cfg.motion.clone() {
            if let Some(scene) = this.scene.as_mut() {
                match scene.open_motion(&path) {
                    Ok(()) => log::info!("motion cover opened: {}", path.display()),
                    Err(error) => log::warn!("motion cover {}: {error:#}", path.display()),
                }
            }
        }
        if let Some(path) = this.cfg.fixture.clone() {
            this.load_document(&path);
        }
        if this.rows.is_empty() {
            log::warn!(
                "no lyric document: run with --fixture <file> to replay one. \
                 The player still draws its background, chrome and panels."
            );
        }
        if this.children.tray.is_some() {
            let bridge = this.children.tray_bridge.clone();
            let scale_factor = window.scale_factor().max(0.5);
            cx.spawn(async move |weak, cx| {
                let mut wp_sleep_ticks = 0u8;
                loop {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(80))
                        .await;
                    let tray_pending = bridge.has_pending();
                    let alive = weak
                        .update(cx, |pv, cx| {
                            let mut changed = false;
                            if crate::updater::global().take_restart_ready() {
                                pv.quit_app(cx);
                                return;
                            }
                            if pv.children.tray.as_ref().is_some_and(|t| t.is_ready()) {
                                if let Some(ver) = crate::updater::global().take_tray_update_version() {
                                    if let Some(tray) = pv.children.tray.as_ref() {
                                        tray.show_balloon(
                                            "发现 OverLyrics 新版本",
                                            &format!("新版本 v{ver} 已发布，点击前往「设置 → 关于」更新"),
                                        );
                                    }
                                }
                            }
                            if tray_pending {
                                pv.handle_tray_pending(scale_factor, cx);
                                if pv.quitting {
                                    return;
                                }
                                changed = true;
                            }
                            if pv.wp.active || pv.wp.pending_exit {
                                let was_playing = pv.playing;
                                let now_ms = pv.now_ms();
                                let live_now_ms = Self::live_now_ms();
                                pv.poll_live(now_ms, live_now_ms);
                                pv.tick_wallpaper(cx);
                                if pv.wp.pending_exit {
                                    pv.wp.pending_exit = false;
                                    pv.exit_wallpaper_mode(cx, true);
                                    changed = true;
                                } else if pv.wp.sleeping {
                                    wp_sleep_ticks = wp_sleep_ticks.wrapping_add(1);
                                    // Wake immediately if playback resumed, otherwise check occlusion at ~2 Hz (480 ms)
                                    // instead of waking the full UI render pass at 12.5 Hz while sleeping.
                                    if (!was_playing && pv.playing) || wp_sleep_ticks % 6 == 0 {
                                        changed = true;
                                    }
                                } else {
                                    wp_sleep_ticks = 0;
                                }
                            } else {
                                wp_sleep_ticks = 0;
                            }
                            if changed {
                                cx.notify();
                            }
                        })
                        .is_ok();
                    if !alive {
                        break;
                    }
                }
            })
            .detach();
        }
        let owner=cx.weak_entity();
        window.on_window_should_close(cx,move|_,cx|{
            let Some(view)=owner.upgrade() else{return true;};
            if view.read(cx).settings_host.is_some(){view.update(cx,|v,cx|{v.settings.close_choice();v.settings.open=false;cx.notify();});return false;}
            if view.read(cx).quitting {
                return true;
            }
            let action = view
                .read(cx)
                .settings
                .value("window.closeAction")
                .as_str()
                .unwrap_or("ask")
                .to_string();
            match action.as_str() {
                "minimize" => {
                    view.update(cx, |v, cx| {
                        v.children.pending_minimize_to_tray = true;
                        cx.notify();
                    });
                    false
                }
                "quit" => {
                    view.update(cx, |v, cx| v.quit_app(cx));
                    true
                }
                _ => {
                    view.update(cx, |v, cx| {
                        v.children.pending_close_dialog = true;
                        cx.notify();
                    });
                    false
                }
            }
        });
        cx.observe_window_activation(window,|view,w,cx|{
            if w.is_window_active() {
                return;
            }
            let should_dismiss = view.settings_host.as_ref().is_some_and(|h| {
                if h.side.is_none() || view.settings.modal.is_some() {
                    return false;
                }
                let parent_busy = h.parent.upgrade().is_some_and(|p| {
                    let pv = p.read(cx);
                    pv.pending_folder_rx.is_some()
                        || pv.pending_data_dir_rx.is_some()
                        || pv.pending_apple_login_rx.is_some()
                        || pv.pending_import_rx.is_some()
                });
                !parent_busy
            });
            if should_dismiss {
                view.settings.close_choice();
                view.settings.open = false;
                cx.notify();
            }
        }).detach();
        if !this.cfg.settings_only {
            if let Some(notice) = oly_core::paths::AppPaths::global().fallback_notice() {
                this.show_toast(notice);
            }
            cx.observe_window_visibility(window, |view, visibility, w, cx| {
                view.step_memory_lifecycle(w, cx);
                if visibility.is_visible() {
                    cx.notify();
                }
            })
            .detach();
        }
        this
    }

    fn effective_mode(&self) -> Mode {
        effective_mode_for(self.wp.active, self.tool.mode())
    }

    fn active_profile_for(&self) -> &'static str {
        profile_for_mode(
            self.effective_mode(),
            self.settings.config["display"]["showCover"]
                .as_bool()
                .unwrap_or(true),
        )
    }

    fn sync_profile_display(&mut self) {
        if self.settings_host.is_none() {
            self.settings.profile = self.active_profile_for();
            let show_cover = self.settings.config["display"]["showCover"].as_bool().unwrap_or(true);
            self.settings.display_mode_label = Some(match self.effective_mode() {
                Mode::Lyrics => "歌词模式",
                Mode::Mini => "迷你模式",
                Mode::Album => "封面模式",
                _ if show_cover => "窗口模式",
                _ => "无封面模式",
            });
        }
        let profile = self.settings.active_profile();
        self.display = Display::from_config_for(&self.settings.config, profile);
        #[cfg(windows)]
        if self.settings_host.is_none() {
            let ignore_browser = self
                .settings
                .config
                .pointer("/window/ignoreBrowserSmtc")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(true);
            oly_platform_win::smtc::winrt::set_ignore_browser_smtc(ignore_browser);
            let proxy = self
                .settings
                .config
                .pointer("/window/updateProxyUrl")
                .and_then(serde_json::Value::as_str)
                .unwrap_or("");
            oly_platform_win::http::set_update_proxy(proxy);
        }
        let player_offset = self.player_base_offset_ms();
        if (player_offset - self.prev_player_offset_ms).abs() > 1e-3 {
            self.prev_player_offset_ms = player_offset;
            self.pending_seek = true;
        }
    }

    /// Loads one fixture and installs it as the replayed document.
    pub fn load_document(&mut self, path: &std::path::Path) {
        match load_fixture(path) {
            Ok((doc,provider)) => {self.doc_provider=provider;self.install_document(doc, true);},
            Err(error) => log::error!("fixture {}: {error:#}", path.display()),
        }
    }

    /// Live-previews an edited document from the standalone Lyric Editor without overwriting disk.
    pub fn apply_editor_live_preview(&mut self, doc: LyricDoc) {
        self.lyrics_auto_hidden = doc.instrumental;
        self.install_document(doc, false);
    }

    /// Persists an edited TTML document into `CustomLyricsStore` as highest priority and applies it.
    pub fn save_editor_ttml(&mut self, ttml_raw: String, fallback_doc: LyricDoc) {
        if let Some(live) = self.live.as_mut() {
            match live.save_edited_lyric(&ttml_raw) {
                Ok(entry) => {
                    let doc = entry.doc();
                    self.doc_auto_picked = false;
                    self.auto_pick_persisted = false;
                    self.doc_identity = Some(("custom".into(), entry.id));
                    self.doc_provider = "custom".into();
                    self.lyrics_auto_hidden = doc.instrumental;
                    self.install_document(doc, false);
                    self.show_toast("已保存本地编辑歌词");
                    return;
                }
                Err(err) => {
                    log::warn!("save edited lyric failed: {err}");
                    self.show_toast(&format!("保存失败: {err}"));
                }
            }
        }
        self.install_document(fallback_doc, false);
    }

    pub fn editor_toggle_play(&mut self) {
        if self.source == Source::Live {
            self.live_toggle();
        } else {
            self.playing = !self.playing;
        }
    }

    pub fn editor_seek_ms(&mut self, target_ms: f64) {
        if self.source == Source::Live {
            let _ = self.live_seek(target_ms);
        } else {
            self.position_ms = target_ms.clamp(0.0, self.duration_ms.max(target_ms));
            self.lyric_prepare_smooth_seek();
        }
    }

    fn install_document(&mut self, doc: LyricDoc, replay: bool) {
        if let Some(w)=&self.trans.worker{w.cancel();}
        self.trans.signature=None;self.trans.translated_rows.clear();
        self.lines = super::playback::prepare_lines(&doc);
        self.rows = model::rows_from(&self.lines);
        for row in &mut self.rows {
            row.word_timed = doc.lines.get(row.group).is_some_and(|line| {
                let words = if row.is_bg && !line.bg_words.is_empty() { &line.bg_words } else { &line.words };
                words.iter().any(|w| w.start.is_some() && w.end.is_some())
            });
        }
        self.children.desktop_rows_cache = Arc::new(self.rows.clone());
        self.trans.bump_rows_rev();
        self.amll_doc_rev = self.amll_doc_rev.wrapping_add(1);
        self.bottom_text = oly_contracts::credit_names(&doc);
        self.lyric_timeline = super::playback::LyricTimeline::new(&self.rows);
        self.follow = model::FollowMotion::default();
        self.focus_controller.reset();
        self.interlude_dots = oly_core::interlude::InterludeDots::new();
        self.interlude_dots.set_playing(self.playing);
        self.bottom_motion = None;
        self.bottom_alpha = 0.2;
        self.bottom_target_alpha = 0.2;
        self.browse_state = None;
        self.group_motion.clear();
        self.group_bg_slide.clear();
        self.group_bg_alpha.clear();
        self.group_passed_alpha.clear();
        self.main_scale.clear();
        self.bg_scale.clear();
        self.pos_y_params = self.display.spring_params();
        self.pending_seek = self.position_ms > 0.0;
        self.scroll = ScrollSurface::new();
        if replay {
            self.duration_ms = if doc.duration_sec > 0.0 { doc.duration_sec * 1000.0 }
                else { doc.lines.last().and_then(|l| l.end).unwrap_or(180_000) as f64 };
            self.position_ms = self.rows.first().map(|r| r.start_ms.max(0.0)).unwrap_or(0.0);
        }
        self.presence.pending_idle_lyrics_clear = false;
        if !replay && self.frames > 1 && self.cfg.capture_rgba.is_none() {
            // Smoothly fade in arriving or newly switched lyrics across both Wide and Portrait modes.
            self.lyrics_reveal_alpha = 0.0;
        }
        self.lyrics_auto_hidden = doc.instrumental;
        self.doc = Some(doc);
    }

    pub(super) fn amll_active(&self) -> bool {
        self.settings_host.is_none()
            && self.display.lyric_engine == model::LyricEngine::Amll
            && self.amll.is_available()
            && self.scene.is_some()
    }

    pub(super) fn lyric_scroll_metrics(&self) -> (f64, f64, f64) {
        if self.amll_active() {
            self.amll.scroll_classic_metrics()
        } else {
            let e = self.scroll.engine();
            (e.offset(), e.min_offset(), e.max_offset())
        }
    }

    pub(super) fn lyric_scroll_to(&mut self, offset: f64) {
        if self.amll_active() {
            self.amll.scroll_to_classic(offset);
        } else {
            self.scroll.move_to(offset);
        }
    }

    pub(super) fn lyric_set_thumb_held(&mut self, held: bool, now: f64) {
        if self.amll_active() {
            self.amll.set_thumb_held(held, now);
        } else {
            self.scroll.set_thumb_held(held);
        }
    }

    pub(super) fn lyric_note_pointer_activity(&mut self, now: f64) {
        if self.browse_state.is_some() {
            self.browse_idle_ms = now;
        }
        if self.amll_active() && self.amll.is_browsing() {
            self.browse_idle_ms = now;
            self.amll.note_pointer_activity(now);
        }
    }

    pub(super) fn lyric_row_start_ms(&self, idx: usize) -> Option<f64> {
        if self.amll_active() {
            self.amll.row_start_ms(idx)
        } else {
            self.rows.get(idx).map(|r| r.start_ms)
        }
    }

    pub(super) fn lyric_prepare_smooth_seek(&mut self) {
        if self.amll_active() {
            self.amll.prepare_smooth_seek();
        } else {
            self.browse_state = None;
            self.follow.resume_now();
            let cur = self.scroll.offset();
            self.scroll.engine_mut().reset(cur);
            self.scroll.set_thumb_held(false);
        }
    }

    pub(super) fn has_any_translation(&self) -> bool {
        self.lines
            .iter()
            .any(|l| !l.translated_lyric.trim().is_empty())
            || self.rows.iter().any(|r| !r.translation.trim().is_empty())
    }

    fn lyrics_hidden(&self) -> bool {
        self.lyrics_user_hidden || (self.lyrics_auto_hidden && !self.lyrics_user_force_shown)
    }

    fn record_cursor_activity(&mut self, now: f64) {
        self.cursor_idle_ms = now;
    }

    fn now_ms(&self) -> f64 {
        self.started.elapsed().as_secs_f64() * 1000.0
    }

    /// Wall-clock Unix milliseconds aligned with WinRT SMTC `last_updated_unix_ms`.
    fn live_now_ms() -> f64 {
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64() * 1000.0)
            .unwrap_or(0.0)
    }

    fn metrics(&self, window: &Window, cx: &App) -> Metrics {
        self.metrics_for_mode(self.tool.mode().unwrap_or(Mode::Window), window, cx)
    }

    pub(super) fn is_lyrics_fusion(&self, mode: Mode) -> bool {
        mode == Mode::Lyrics
            && !self.wp.active
            && self.settings_host.is_none()
            && self.display.immersion_background
            && self.display.immersion_compact
            && self.display.uses_fusion()
            && self.has_active_cover()
    }

    /// Returns the currently active main lyric text for the subtle 1-line peek strip in
    /// `Mode::Lyrics` portrait record state.
    pub(super) fn current_active_lyric_line(&self) -> Option<String> {
        if self.rows.is_empty() {
            return None;
        }
        let pos = self.lyric_time();
        self.rows
            .iter()
            .rev()
            .find(|r| {
                !r.is_bg
                    && !r.text.trim().is_empty()
                    && pos >= r.start_ms - 80.0
                    && pos <= r.end_ms + 260.0
            })
            .or_else(|| {
                self.rows
                    .iter()
                    .rev()
                    .find(|r| !r.is_bg && !r.text.trim().is_empty() && r.start_ms <= pos)
            })
            .or_else(|| self.rows.iter().find(|r| !r.is_bg && !r.text.trim().is_empty()))
            .map(|r| r.text.trim().to_string())
    }

    pub(super) fn set_portrait_record_state(&mut self, record: bool) {
        self.portrait_target = if record { 0.0 } else { 1.0 };
        self.portrait_morph.set_target_position(self.portrait_target);
    }

    pub(super) fn toggle_portrait_record_state(&mut self) {
        let want_record = self.portrait_target >= 0.5;
        self.set_portrait_record_state(want_record);
    }

    pub(super) fn dispatch_cover_swipe_skip(&mut self, next: bool) {
        if self.source == Source::Live {
            use oly_platform_win::smtc::control::Action;
            self.live_action(if next { Action::Next } else { Action::Prev });
        } else if next {
            self.position_ms = (self.position_ms + 5000.0).min(self.duration_ms.max(0.0));
            self.pending_seek = true;
        } else {
            self.position_ms = (self.position_ms - 5000.0).max(0.0);
            self.pending_seek = true;
        }
    }

    fn metrics_for_mode(&self, mode: Mode, window: &Window, cx: &App) -> Metrics {
        let size = window.viewport_size();
        let (w, h) = (f32::from(size.width), f32::from(size.height));
        // The display query lives on `App`, not on the window, and it is what
        // tells the layout whether the window is at its screen size (the
        // reference's `wideArtworkSize` scales with that ratio).
        let screen = cx
            .primary_display()
            .map(|d| {
                let b = d.bounds();
                (f32::from(b.size.width), f32::from(b.size.height))
            })
            .unwrap_or((w, h));
        let mut display_for_layout = self.display;
        if mode == Mode::Window && display_for_layout.uses_fusion() && !self.has_active_cover() {
            // When idle / fading out / no artwork is loaded, target the Classic square layout so
            // `fusion_mix_spring` glides smoothly back to the note-card placeholder.
            display_for_layout.cover_layout = model::CoverLayout::Classic;
        }
        let mut m = model::metrics(w, h, screen, window.is_fullscreen(), &display_for_layout);
        if matches!(mode, Mode::Mini | Mode::Album | Mode::Lyrics) {
            m = if self.is_lyrics_fusion(mode) {
                model::compact_lyrics_fusion_metrics(w, h, &self.display)
            } else {
                model::compact_metrics(w, h, mode == Mode::Lyrics, &self.display)
            };
            if mode == Mode::Album {
                m.cover = Box4::new(0.0, 0.0, w, h);
                m.art_height = h;
                m.cover_meta_top = h - 144.0;
                m.progress = Box4::new(16.0, h - 94.0, (w - 32.0).max(1.0), 16.0);
            }
        }
        let layout_w = if matches!(mode, Mode::Window) {
            w / m.ui_scale.max(0.25)
        } else {
            w
        };
        m.lyric_viewport = m.lyrics;
        m.lyrics = model::lyric_content(m.lyric_viewport, m.font, layout_w, &self.display);
        m
    }
}
