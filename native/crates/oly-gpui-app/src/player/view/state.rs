//! Cohesive sub-state structs grouped out of `PlayerView` so domain logic
//! (wallpaper lifecycle, translation sync, volume polling, motion cover fade)
//! stays self-contained and independently testable.

use std::path::PathBuf;

/// Runtime state for Windows `WorkerW` wallpaper mode and sleep/occlusion gating.
pub(super) struct WallpaperRuntimeState {
    pub(super) active: bool,
    pub(super) taskbar_listener: Option<crate::player::wallpaper::win32_workerw::TaskbarCreatedListener>,
    pub(super) saved_win: Option<crate::player::wallpaper::win32_workerw::SavedWindowState>,
    pub(super) target_phys: (i32, i32, i32, i32),
    pub(super) attached_gen: u64,
    pub(super) attach_seq: u64,
    pub(super) paused_since_ms: Option<f64>,
    pub(super) last_occlusion_ms: f64,
    pub(super) occluded: bool,
    pub(super) pause_idle: bool,
    pub(super) sleeping: bool,
    pub(super) pending_enter: bool,
    pub(super) pending_exit: bool,
    pub(super) pending_reattach: bool,
    pub(super) last_display: String,
}

impl Default for WallpaperRuntimeState {
    fn default() -> Self {
        Self {
            active: false,
            taskbar_listener: None,
            saved_win: None,
            target_phys: (0, 0, 1, 1),
            attached_gen: u64::MAX,
            attach_seq: 0,
            paused_since_ms: None,
            last_occlusion_ms: -1000.0,
            occluded: false,
            pause_idle: false,
            sleeping: false,
            pending_enter: false,
            pending_exit: false,
            pending_reattach: false,
            last_display: String::new(),
        }
    }
}

impl WallpaperRuntimeState {
    /// Pause-to-sleep grace window in wallpaper mode (30 seconds).
    pub(super) const PAUSE_SLEEP_DELAY_MS: f64 = 30_000.0;

    /// Updates pause timestamp and recomputes `pause_idle` (static-frame low-power while visible)
    /// and `sleeping` (either occluded or pause-idle). Returns the new `sleeping` flag.
    pub(super) fn update_sleep_state(&mut self, playing: bool, now: f64) -> bool {
        if !self.active {
            self.paused_since_ms = None;
            self.pause_idle = false;
            self.sleeping = false;
            return false;
        }
        if playing {
            self.paused_since_ms = None;
        } else if self.paused_since_ms.is_none() {
            self.paused_since_ms = Some(now);
        }
        self.pause_idle = self
            .paused_since_ms
            .is_some_and(|t| now - t >= Self::PAUSE_SLEEP_DELAY_MS);
        self.sleeping = self.occluded || self.pause_idle;
        self.sleeping
    }

    /// True only when the wallpaper surface is actually hidden behind an occluding/locked screen
    /// and safe to tear down GPU backing textures. Sustained pause keeps the static frame visible.
    pub(super) fn should_release_gpu(&self) -> bool {
        self.active && self.occluded
    }
}

/// Smart-translation worker, patch buffer, and revision-based fast-path caches.
#[derive(Default)]
pub(super) struct TranslationSyncState {
    pub(super) worker: Option<crate::player::translation::TranslationWorker>,
    pub(super) signature: Option<(u64, String, serde_json::Value)>,
    pub(super) translated_rows: Vec<crate::player::translation::TranslationPatch>,
    pub(super) search_config: Option<serde_json::Value>,
    pub(super) priority_config: Option<serde_json::Value>,
    pub(super) last_search_cfg_rev: Option<u64>,
    pub(super) last_priority_cfg_rev: Option<u64>,
    pub(super) last_fast_key: Option<(u64, u64, u64)>,
    pub(super) rows_rev: u64,
    pub(super) last_error_toast_ms: Option<f64>,
    pub(super) last_error_toast_gen: Option<u64>,
}

impl TranslationSyncState {
    pub(super) fn bump_rows_rev(&mut self) {
        self.rows_rev = self.rows_rev.wrapping_add(1);
    }

    pub(super) fn fast_path_matches(&self, key: (u64, u64, u64)) -> bool {
        self.last_fast_key == Some(key)
    }
}

/// Main window inline manual lyric search input, results, and scroll spring.
pub(super) struct ManualSearchState {
    pub(super) open: bool,
    pub(super) field: oly_ui::text_input::TextFieldState,
    pub(super) prefill_untouched: bool,
    pub(super) focused: bool,
    pub(super) searching: bool,
    pub(super) submitted: bool,
    pub(super) candidates: Vec<oly_engine::types::Candidate>,
    pub(super) scroll_spring: oly_core::scroll::Spring,
}

impl Default for ManualSearchState {
    fn default() -> Self {
        let mut scroll_spring = oly_core::scroll::Spring::new(0.0);
        scroll_spring.update_params(oly_core::scroll::SpringParams::new(220.0, 26.0));
        Self {
            open: false,
            field: oly_ui::text_input::TextFieldState::default(),
            prefill_untouched: false,
            focused: false,
            searching: false,
            submitted: false,
            candidates: Vec::new(),
            scroll_spring,
        }
    }
}

impl ManualSearchState {
    pub(super) fn reset_scroll(&mut self) {
        self.scroll_spring.set_position(0.0);
        self.scroll_spring.set_target_position(0.0);
    }

    pub(super) fn open_with_prefill(&mut self, prefill: String) {
        self.open = true;
        self.field = oly_ui::text_input::TextFieldState::new(prefill);
        self.prefill_untouched = !self.field.is_empty();
        self.focused = false;
        self.searching = false;
        self.submitted = false;
        self.candidates.clear();
        self.reset_scroll();
    }

    pub(super) fn close(&mut self) {
        self.open = false;
        self.focused = false;
        self.searching = false;
        self.prefill_untouched = false;
    }
}

/// QA harness / offscreen capture / evidence reporting counters.
#[derive(Default)]
pub(super) struct QaState {
    pub(super) frame_sample: Option<(u64, f64)>,
    pub(super) reported: bool,
    pub(super) panels_painted: u64,
    pub(super) acts: u64,
    pub(super) captured: bool,
    pub(super) capture_ready: bool,
}

/// Live volume IPC request tracking and per-player cached reading.
#[derive(Default)]
pub(super) struct VolumeSyncState {
    pub(super) req_id: i64,
    pub(super) read_id: Option<i64>,
    pub(super) read_deadline_ms: Option<f64>,
    pub(super) cached: Option<(String, f64)>,
}

impl VolumeSyncState {
    pub(super) fn next_req_id(&mut self) -> i64 {
        self.req_id = self.req_id.wrapping_add(1).max(1);
        self.req_id
    }

    pub(super) fn is_read_timed_out(&self, now: f64) -> bool {
        self.read_id.is_some() && self.read_deadline_ms.is_some_and(|d| now >= d)
    }

    pub(super) fn clear_read(&mut self) {
        self.read_id = None;
        self.read_deadline_ms = None;
    }
}

/// Motion cover scheduling, debounce, and cover crossfade state.
pub(super) struct MotionSurfaceState {
    pub(super) pending_path: Option<(u64, PathBuf)>,
    pub(super) debounce_deadline_ms: Option<(u64, f64)>,
    pub(super) dispatched: Option<(u64, String, String, bool)>,
    pub(super) dispatched_with_cover: bool,
    pub(super) retry_on_cover_gen: Option<u64>,
    pub(super) needs_clear: bool,
    pub(super) frozen_for_switch: bool,
    pub(super) frozen_since_ms: Option<f64>,
    pub(super) video_gen: Option<u64>,
    pub(super) last_enabled: bool,
    pub(super) last_ultra_hevc: bool,
    pub(super) fade: f32,
    pub(super) bg_cover_hash: Option<(usize, u64)>,
    pub(super) bg_cover_gen: Option<u64>,
    pub(super) cover_fade: f32,
}

impl Default for MotionSurfaceState {
    fn default() -> Self {
        Self {
            pending_path: None,
            debounce_deadline_ms: None,
            dispatched: None,
            dispatched_with_cover: false,
            retry_on_cover_gen: None,
            needs_clear: false,
            frozen_for_switch: false,
            frozen_since_ms: None,
            video_gen: None,
            last_enabled: true,
            last_ultra_hevc: false,
            fade: 0.0,
            bg_cover_hash: None,
            bg_cover_gen: None,
            cover_fade: 1.0,
        }
    }
}

pub(super) fn should_retire_motion(
    update_background: bool,
    frozen_for_switch: bool,
    video_gen: Option<u64>,
    track_gen: Option<u64>,
) -> bool {
    let stale_motion = video_gen.is_some_and(|g| track_gen.is_some() && Some(g) != track_gen);
    (update_background && frozen_for_switch) || stale_motion
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn retire_motion_catches_frozen_switch_and_stale_video_gen() {
        // Same-tick switch: frozen_for_switch already set -> retire immediately.
        assert!(should_retire_motion(true, true, Some(1), Some(2)));
        // Even if frozen_for_switch was missed or update_background is false, stale gen retires.
        assert!(should_retire_motion(false, false, Some(1), Some(2)));
        assert!(should_retire_motion(true, false, Some(1), Some(2)));
        // Same-track HD upgrade keeps the active motion cover alive.
        assert!(!should_retire_motion(false, false, Some(2), Some(2)));
        assert!(!should_retire_motion(true, false, Some(2), Some(2)));
        assert!(!should_retire_motion(false, false, None, Some(2)));
    }

    #[test]
    fn cover_overlap_invariants_prevent_cross_track_and_mid_fade_freeze() {
        // Never blend Track A's static cover underneath Track B's motion cover.
        assert!(!crate::player::scene::can_blend_static_under_motion(Some(10), Some(11)));
        assert!(!crate::player::scene::can_blend_static_under_motion(None, Some(11)));
        assert!(crate::player::scene::can_blend_static_under_motion(Some(11), Some(11)));
    }

    #[test]
    fn wallpaper_sleep_waits_30s_after_pause_and_wakes_on_play() {
        let mut wp = WallpaperRuntimeState::default();
        // Inactive wallpaper never sleeps even when paused or occluded.
        wp.occluded = true;
        assert!(!wp.update_sleep_state(false, 1000.0));

        wp.active = true;
        wp.occluded = false;
        assert!(!wp.update_sleep_state(true, 1000.0));
        assert!(wp.paused_since_ms.is_none());

        // First paused tick anchors the grace window without sleeping immediately.
        assert!(!wp.update_sleep_state(false, 2000.0));
        assert_eq!(wp.paused_since_ms, Some(2000.0));
        assert!(!wp.update_sleep_state(false, 31_999.0));
        assert!(wp.update_sleep_state(false, 32_000.0));
        assert!(wp.pause_idle);
        // Pause-idle freezes animation for power saving but never tears down visible GPU surfaces.
        assert!(!wp.should_release_gpu());

        // Resuming playback clears pause anchor and wakes immediately.
        assert!(!wp.update_sleep_state(true, 33_000.0));
        assert!(wp.paused_since_ms.is_none());
        assert!(!wp.pause_idle);
    }

    #[test]
    fn wallpaper_occlusion_sleeps_immediately_even_while_playing() {
        let mut wp = WallpaperRuntimeState {
            active: true,
            occluded: true,
            ..Default::default()
        };
        assert!(wp.update_sleep_state(true, 500.0));
        assert!(wp.should_release_gpu());
        wp.occluded = false;
        assert!(!wp.update_sleep_state(true, 800.0));
        assert!(!wp.should_release_gpu());
    }

    #[test]
    fn translation_sync_fast_path_invalidates_on_rows_rev_or_cfg_rev() {
        let mut trans = TranslationSyncState::default();
        assert!(!trans.fast_path_matches((1, 2, 0)));
        trans.last_fast_key = Some((1, 2, trans.rows_rev));
        assert!(trans.fast_path_matches((1, 2, 0)));
        trans.bump_rows_rev();
        assert_eq!(trans.rows_rev, 1);
        assert!(!trans.fast_path_matches((1, 2, trans.rows_rev)));
    }

    #[test]
    fn volume_sync_req_ids_stay_positive_and_timeout_clears_cleanly() {
        let mut vol = VolumeSyncState::default();
        assert_eq!(vol.next_req_id(), 1);
        assert_eq!(vol.next_req_id(), 2);
        vol.read_id = Some(2);
        vol.read_deadline_ms = Some(5000.0);
        assert!(!vol.is_read_timed_out(4999.0));
        assert!(vol.is_read_timed_out(5000.0));
        vol.clear_read();
        assert!(!vol.is_read_timed_out(9999.0));
        assert!(vol.read_id.is_none());
    }
}
