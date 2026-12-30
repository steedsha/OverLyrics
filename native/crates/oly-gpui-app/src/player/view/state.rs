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
        if !now.is_finite() {
            return self.sleeping;
        }
        if playing {
            self.paused_since_ms = None;
        } else {
            let needs_anchor = self
                .paused_since_ms
                .is_none_or(|t| !t.is_finite() || now < t);
            if needs_anchor {
                self.paused_since_ms = Some(now);
            }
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

/// Continuous presence, backdrop dissolve, track metadata crossfade, progress decay,
/// and accent color smoothing for idle <-> playing and immersion <-> glass transitions.
pub(super) struct PresenceState {
    /// `0.0` = glass/DDA/idle dark backdrop, `1.0` = immersion/fusion fully opaque.
    pub(super) immersion_alpha: f32,
    /// `0.0` = blank note placeholder, `1.0` = real cover artwork visible.
    pub(super) cover_presence: f32,
    /// True while playing -> idle cover/background teardown waits for fade-out to reach 0.
    pub(super) pending_cover_clear: bool,
    /// True while playing -> idle lyric teardown waits for `lyrics_reveal_alpha` to reach 0.
    pub(super) pending_idle_lyrics_clear: bool,
    /// Crossfade progress (`0.0..=1.0`) for track title / artist swaps.
    pub(super) meta_fade: f32,
    pub(super) prev_meta: (String, String),
    pub(super) last_meta: (String, String),
    pub(super) meta_initialized: bool,
    /// Smoothed `[0..=1]` progress fraction so stopping playback glides back to 0 cleanly.
    pub(super) display_progress_frac: f32,
    /// Smoothed `[r, g, b]` in `0..=1` for auto/manual accent transitions.
    pub(super) smoothed_accent: Option<[f32; 3]>,
}

impl PresenceState {
    pub(super) fn new(start_idle: bool) -> Self {
        Self {
            immersion_alpha: if start_idle { 0.0 } else { 1.0 },
            cover_presence: if start_idle { 0.0 } else { 1.0 },
            pending_cover_clear: false,
            pending_idle_lyrics_clear: false,
            meta_fade: 1.0,
            prev_meta: (String::new(), String::new()),
            last_meta: (String::new(), String::new()),
            meta_initialized: false,
            display_progress_frac: 0.0,
            smoothed_accent: None,
        }
    }

    pub(super) fn step_immersion(&mut self, want_visual: bool, dt_ms: f64, snap: bool) {
        let target = if want_visual { 1.0 } else { 0.0 };
        if snap {
            self.immersion_alpha = target;
            return;
        }
        let duration = if want_visual { 420.0 } else { 360.0 };
        self.immersion_alpha = crate::player::model::step_opacity(
            self.immersion_alpha,
            target,
            dt_ms,
            duration,
            false,
        );
    }

    pub(super) fn step_cover_presence(&mut self, want_cover: bool, dt_ms: f64, snap: bool) {
        let target = if want_cover { 1.0 } else { 0.0 };
        if snap {
            self.cover_presence = target;
            return;
        }
        let duration = if want_cover { 380.0 } else { 320.0 };
        self.cover_presence = crate::player::model::step_opacity(
            self.cover_presence,
            target,
            dt_ms,
            duration,
            false,
        );
    }

    /// True once a deferred playing -> idle cover/background fade-out has finished
    /// and GPU resources are safe to release without a visual snap.
    pub(super) fn ready_to_finalize_cover_clear(&self) -> bool {
        self.pending_cover_clear
            && self.immersion_alpha <= 0.002
            && self.cover_presence <= 0.002
    }

    pub(super) fn step_meta(&mut self, title: &str, artist: &str, dt_ms: f64, snap: bool) {
        if !self.meta_initialized || snap {
            self.last_meta.0.clear();
            self.last_meta.0.push_str(title);
            self.last_meta.1.clear();
            self.last_meta.1.push_str(artist);
            self.prev_meta.0.clear();
            self.prev_meta.1.clear();
            self.meta_fade = 1.0;
            self.meta_initialized = true;
            return;
        }
        if self.last_meta.0 != title || self.last_meta.1 != artist {
            self.prev_meta = std::mem::take(&mut self.last_meta);
            self.last_meta = (title.to_string(), artist.to_string());
            self.meta_fade = 0.0;
        }
        if self.meta_fade < 1.0 {
            self.meta_fade =
                crate::player::model::step_opacity(self.meta_fade, 1.0, dt_ms, 240.0, false);
        }
    }

    pub(super) fn step_progress_frac(
        &mut self,
        duration_ms: f64,
        position_ms: f64,
        dt_ms: f64,
        snap: bool,
    ) -> f32 {
        if duration_ms > 0.0 {
            let live = (position_ms / duration_ms).clamp(0.0, 1.0) as f32;
            self.display_progress_frac = live;
        } else if snap || self.display_progress_frac <= 0.002 {
            self.display_progress_frac = 0.0;
        } else {
            let k = 1.0 - (-(dt_ms.clamp(0.0, 100.0) as f32) / 85.0).exp();
            self.display_progress_frac *= (1.0 - k).max(0.0);
            if self.display_progress_frac <= 0.002 {
                self.display_progress_frac = 0.0;
            }
        }
        self.display_progress_frac
    }

    pub(super) fn step_accent(&mut self, target_hex: u32, dt_ms: f64, snap: bool) -> u32 {
        let tr = ((target_hex >> 16) & 0xFF) as f32 / 255.0;
        let tg = ((target_hex >> 8) & 0xFF) as f32 / 255.0;
        let tb = (target_hex & 0xFF) as f32 / 255.0;
        let cur = match self.smoothed_accent {
            Some(c) if !snap => {
                let k = 1.0 - (-(dt_ms.clamp(0.0, 100.0) as f32) / 95.0).exp();
                let mut next = [
                    c[0] + (tr - c[0]) * k,
                    c[1] + (tg - c[1]) * k,
                    c[2] + (tb - c[2]) * k,
                ];
                if (next[0] - tr).abs() < 0.002
                    && (next[1] - tg).abs() < 0.002
                    && (next[2] - tb).abs() < 0.002
                {
                    next = [tr, tg, tb];
                }
                next
            }
            _ => [tr, tg, tb],
        };
        self.smoothed_accent = Some(cur);
        let r = (cur[0].clamp(0.0, 1.0) * 255.0).round() as u32;
        let g = (cur[1].clamp(0.0, 1.0) * 255.0).round() as u32;
        let b = (cur[2].clamp(0.0, 1.0) * 255.0).round() as u32;
        (r << 16) | (g << 8) | b
    }

    pub(super) fn accent_animating(&self, target_hex: u32) -> bool {
        let Some(c) = self.smoothed_accent else {
            return false;
        };
        let tr = ((target_hex >> 16) & 0xFF) as f32 / 255.0;
        let tg = ((target_hex >> 8) & 0xFF) as f32 / 255.0;
        let tb = (target_hex & 0xFF) as f32 / 255.0;
        (c[0] - tr).abs() >= 0.002 || (c[1] - tg).abs() >= 0.002 || (c[2] - tb).abs() >= 0.002
    }

    pub(super) fn is_animating(&self, target_accent_hex: u32, duration_ms: f64) -> bool {
        self.pending_cover_clear
            || self.pending_idle_lyrics_clear
            || (self.immersion_alpha > 0.001 && self.immersion_alpha < 0.999)
            || (self.cover_presence > 0.001 && self.cover_presence < 0.999)
            || self.meta_fade < 0.999
            || (duration_ms <= 0.0 && self.display_progress_frac > 0.002)
            || self.accent_animating(target_accent_hex)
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

    #[test]
    fn presence_state_defers_clear_and_supports_midflight_reversal() {
        let mut p = PresenceState::new(false);
        assert_eq!(p.immersion_alpha, 1.0);
        assert_eq!(p.cover_presence, 1.0);

        // Playing -> Idle: defers GPU clear while fading out smoothly.
        p.pending_cover_clear = true;
        p.step_immersion(false, 180.0, false);
        p.step_cover_presence(false, 180.0, false);
        assert!(p.immersion_alpha > 0.2 && p.immersion_alpha < 0.8);
        assert!(p.cover_presence > 0.2 && p.cover_presence < 0.8);
        assert!(!p.ready_to_finalize_cover_clear());

        // Mid-flight reversal (user re-opens player): cancels clear and rises seamlessly.
        let mid_imm = p.immersion_alpha;
        p.pending_cover_clear = false;
        p.step_immersion(true, 100.0, false);
        assert!(p.immersion_alpha > mid_imm);

        // Full fade-out reaches finalization gate cleanly.
        p.pending_cover_clear = true;
        for _ in 0..30 {
            p.step_immersion(false, 30.0, false);
            p.step_cover_presence(false, 30.0, false);
        }
        assert!(p.ready_to_finalize_cover_clear());
        assert_eq!(p.immersion_alpha, 0.0);
        assert_eq!(p.cover_presence, 0.0);

        // Idle -> Playing fade-in rises monotonically from 0 -> 1.
        p.pending_cover_clear = false;
        p.step_immersion(true, 210.0, false);
        p.step_cover_presence(true, 190.0, false);
        assert!(p.immersion_alpha > 0.4 && p.immersion_alpha < 0.6);
        assert!(p.cover_presence > 0.4 && p.cover_presence < 0.6);
    }

    #[test]
    fn presence_meta_progress_and_accent_converge_to_zero_steady_wakeup() {
        let mut p = PresenceState::new(true);
        p.step_meta("Song A", "Artist A", 16.0, false);
        assert_eq!(p.meta_fade, 1.0);
        p.step_meta("未在播放", "", 16.0, false);
        assert_eq!(p.prev_meta, ("Song A".into(), "Artist A".into()));
        assert!(p.meta_fade < 0.2);
        for _ in 0..20 {
            p.step_meta("未在播放", "", 20.0, false);
        }
        assert_eq!(p.meta_fade, 1.0);

        assert!((p.step_progress_frac(100_000.0, 50_000.0, 16.0, false) - 0.5).abs() < 1e-4);
        let mid = p.step_progress_frac(0.0, 0.0, 60.0, false);
        assert!(mid > 0.1 && mid < 0.45);
        for _ in 0..30 {
            p.step_progress_frac(0.0, 0.0, 30.0, false);
        }
        assert_eq!(p.display_progress_frac, 0.0);

        let _ = p.step_accent(0x00_7A_FF, 16.0, true);
        let mid_col = p.step_accent(0xFF_6A_2B, 50.0, false);
        assert_ne!(mid_col, 0x00_7A_FF);
        assert_ne!(mid_col, 0xFF_6A_2B);
        for _ in 0..40 {
            p.step_accent(0xFF_6A_2B, 30.0, false);
        }
        assert!(!p.is_animating(0xFF_6A_2B, 0.0));
    }

    #[test]
    fn wallpaper_sleep_state_recovers_from_nan_timestamp() {
        let mut wp = WallpaperRuntimeState {
            active: true,
            ..Default::default()
        };
        assert!(!wp.update_sleep_state(false, f64::NAN));
        assert!(!wp.update_sleep_state(false, 1_000.0));
        assert!(wp.update_sleep_state(false, 32_000.0));
    }

    #[test]
    fn presence_state_survives_sleep_resume_dt_and_nan() {
        let mut p = PresenceState::new(false);
        p.step_immersion(false, 3_600_000.0, false);
        p.step_cover_presence(false, 3_600_000.0, false);
        assert!(p.immersion_alpha.is_finite() && (0.0..=1.0).contains(&p.immersion_alpha));
        assert!(p.cover_presence.is_finite() && (0.0..=1.0).contains(&p.cover_presence));
        p.step_immersion(true, f64::NAN, false);
        p.step_cover_presence(true, f64::NAN, false);
        assert!(p.immersion_alpha.is_finite() && (0.0..=1.0).contains(&p.immersion_alpha));
        assert!(p.cover_presence.is_finite() && (0.0..=1.0).contains(&p.cover_presence));
    }
}
