//! Tiered memory lifecycle state machine (`Active` -> `SoftIdle` -> `DeepIdle` -> `Hidden`).
//!
//! Pure, deterministic, zero-allocation state machine with hysteresis grace
//! periods so brief pauses, rapid track switches, or accidental minimize/restore
//! bounces never thrash GPU surfaces or video decoders, while sustained pause,
//! playback idle, and hidden/minimized states reclaim memory cleanly.

/// Default grace period (ms) before a visible paused window enters [`MemoryTier::SoftIdle`].
pub const SOFT_IDLE_DELAY_MS: f64 = 15_000.0;
/// Default grace period (ms) before a visible trackless window enters [`MemoryTier::DeepIdle`].
pub const DEEP_IDLE_DELAY_MS: f64 = 5_000.0;
/// Default grace period (ms) before an invisible/occluded window enters [`MemoryTier::Hidden`].
pub const HIDDEN_DELAY_MS: f64 = 2_000.0;
/// Additional settle time (ms) after entering `DeepIdle` or `Hidden` before trimming OS working set.
pub const WORKING_SET_TRIM_DELAY_MS: f64 = 3_000.0;
/// Total hidden duration (ms) before shrinking a hidden window's SwapChain to 1x1.
pub const SWAP_CHAIN_SUSPEND_DELAY_MS: f64 = 5_000.0;

/// Progressive reclamation tier ordered from hottest to coldest.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub enum MemoryTier {
    /// Active playback, UI interaction, or short pause within grace window.
    #[default]
    Active,
    /// Visible window paused continuously >= [`SOFT_IDLE_DELAY_MS`]: freeze last
    /// video frame, unload Media Foundation decoder, drop idle blur/bloom scratch.
    SoftIdle,
    /// Visible window with no active track (`UiEvent::Idle`) >= [`DEEP_IDLE_DELAY_MS`]:
    /// release track GPU targets, shrink background target to 1x1, clear shaper & cold caches.
    DeepIdle,
    /// Window hidden / minimized / cloaked / wallpaper-occluded >= [`HIDDEN_DELAY_MS`]:
    /// full hidden GPU/atlas/popover teardown + eventual 1x1 SwapChain suspension.
    Hidden,
}

/// Snapshot of runtime signals fed into [`MemoryLifecycle::step`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemoryInput {
    pub visible: bool,
    pub playing: bool,
    pub has_track: bool,
    pub interacting: bool,
    pub wallpaper_occluded: bool,
}

/// Edge-triggered actions emitted by [`MemoryLifecycle::step`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct MemoryActions {
    pub tier: MemoryTier,
    pub enter_soft_idle: bool,
    pub enter_deep_idle: bool,
    pub enter_hidden: bool,
    pub suspend_swap_chain: bool,
    pub trim_working_set: bool,
    pub woke_up: bool,
    /// Delay (ms) until the next scheduled transition, if any.
    pub next_wakeup_ms: Option<u64>,
}

/// Deterministic hysteresis controller for tiered memory reclamation.
#[derive(Clone, Debug, Default)]
pub struct MemoryLifecycle {
    tier: MemoryTier,
    hidden_since_ms: Option<f64>,
    no_track_since_ms: Option<f64>,
    paused_since_ms: Option<f64>,
    cold_entered_ms: Option<f64>,
    soft_applied: bool,
    deep_applied: bool,
    hidden_applied: bool,
    swap_chain_suspended: bool,
    working_set_trimmed: bool,
}

impl MemoryLifecycle {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn tier(&self) -> MemoryTier {
        self.tier
    }

    pub fn is_soft_idle_or_deeper(&self) -> bool {
        self.tier >= MemoryTier::SoftIdle
    }

    pub fn is_deep_idle_or_deeper(&self) -> bool {
        self.tier >= MemoryTier::DeepIdle
    }

    pub fn is_hidden(&self) -> bool {
        self.tier == MemoryTier::Hidden
    }

    /// Immediately marks the window as hidden (used by explicit `minimize_to_tray`,
    /// which synchronously releases resources before `SW_HIDE`) so subsequent timers
    /// still schedule SwapChain suspension and OS working-set trim cleanly.
    pub fn mark_hidden_immediate(&mut self, now_ms: f64) {
        let now = sanitize_now(now_ms);
        self.tier = MemoryTier::Hidden;
        self.hidden_since_ms = Some(now);
        self.no_track_since_ms = None;
        self.paused_since_ms = None;
        self.cold_entered_ms = Some(now);
        self.soft_applied = true;
        self.deep_applied = true;
        self.hidden_applied = true;
        self.swap_chain_suspended = false;
        self.working_set_trimmed = false;
    }

    /// Advances the state machine to `now_ms` and returns edge-triggered actions.
    pub fn step(&mut self, now_ms: f64, input: MemoryInput) -> MemoryActions {
        let now = sanitize_now(now_ms);
        let mut out = MemoryActions {
            tier: self.tier,
            ..Default::default()
        };

        let effectively_hidden = !input.visible || input.wallpaper_occluded;
        if effectively_hidden {
            let since = anchor_elapsed(&mut self.hidden_since_ms, now);
            self.no_track_since_ms = None;
            self.paused_since_ms = None;

            let hidden_elapsed = now - since;
            if hidden_elapsed >= HIDDEN_DELAY_MS {
                if self.tier != MemoryTier::Hidden {
                    self.tier = MemoryTier::Hidden;
                    self.cold_entered_ms.get_or_insert(now);
                }
                if !self.hidden_applied {
                    self.hidden_applied = true;
                    self.deep_applied = true;
                    self.soft_applied = true;
                    out.enter_hidden = true;
                }
                if !self.working_set_trimmed {
                    let cold_since = anchor_elapsed(&mut self.cold_entered_ms, now);
                    let cold_elapsed = now - cold_since;
                    if cold_elapsed >= WORKING_SET_TRIM_DELAY_MS {
                        self.working_set_trimmed = true;
                        out.trim_working_set = true;
                    } else {
                        out.next_wakeup_ms = min_opt(
                            out.next_wakeup_ms,
                            Some(ceil_wait_ms(WORKING_SET_TRIM_DELAY_MS - cold_elapsed)),
                        );
                    }
                }
                if !self.swap_chain_suspended {
                    if hidden_elapsed >= SWAP_CHAIN_SUSPEND_DELAY_MS {
                        self.swap_chain_suspended = true;
                        out.suspend_swap_chain = true;
                    } else {
                        out.next_wakeup_ms = min_opt(
                            out.next_wakeup_ms,
                            Some(ceil_wait_ms(SWAP_CHAIN_SUSPEND_DELAY_MS - hidden_elapsed)),
                        );
                    }
                }
            } else {
                out.next_wakeup_ms = Some(ceil_wait_ms(HIDDEN_DELAY_MS - hidden_elapsed));
            }
            out.tier = self.tier;
            return out;
        }

        // Window is visible and not occluded.
        self.hidden_since_ms = None;
        if self.tier == MemoryTier::Hidden {
            self.tier = MemoryTier::Active;
            self.hidden_applied = false;
            self.deep_applied = false;
            self.soft_applied = false;
            self.swap_chain_suspended = false;
            self.working_set_trimmed = false;
            self.cold_entered_ms = None;
            out.woke_up = true;
        }

        if input.playing || input.interacting {
            self.no_track_since_ms = None;
            self.paused_since_ms = None;
            if self.tier != MemoryTier::Active {
                self.tier = MemoryTier::Active;
                self.soft_applied = false;
                self.deep_applied = false;
                self.hidden_applied = false;
                self.swap_chain_suspended = false;
                self.working_set_trimmed = false;
                self.cold_entered_ms = None;
                out.woke_up = true;
            }
            out.tier = self.tier;
            return out;
        }

        // Visible, not playing, not interacting.
        if !input.has_track {
            self.paused_since_ms = None;
            let since = anchor_elapsed(&mut self.no_track_since_ms, now);
            let idle_elapsed = now - since;
            if idle_elapsed >= DEEP_IDLE_DELAY_MS {
                if self.tier < MemoryTier::DeepIdle {
                    self.tier = MemoryTier::DeepIdle;
                    self.cold_entered_ms = Some(now);
                    self.working_set_trimmed = false;
                }
                if !self.deep_applied {
                    self.deep_applied = true;
                    self.soft_applied = true;
                    out.enter_deep_idle = true;
                }
                if !self.working_set_trimmed {
                    let cold_since = anchor_elapsed(&mut self.cold_entered_ms, now);
                    let cold_elapsed = now - cold_since;
                    if cold_elapsed >= WORKING_SET_TRIM_DELAY_MS {
                        self.working_set_trimmed = true;
                        out.trim_working_set = true;
                    } else {
                        out.next_wakeup_ms =
                            Some(ceil_wait_ms(WORKING_SET_TRIM_DELAY_MS - cold_elapsed));
                    }
                }
            } else {
                out.next_wakeup_ms = Some(ceil_wait_ms(DEEP_IDLE_DELAY_MS - idle_elapsed));
            }
            out.tier = self.tier;
            return out;
        }

        // Visible, paused with an active track.
        self.no_track_since_ms = None;
        if self.tier >= MemoryTier::DeepIdle {
            // A track appeared while visible & paused: leave DeepIdle back to Active/SoftIdle.
            self.tier = MemoryTier::Active;
            self.deep_applied = false;
            self.soft_applied = false;
            self.working_set_trimmed = false;
            self.cold_entered_ms = None;
            out.woke_up = true;
        }
        let since = anchor_elapsed(&mut self.paused_since_ms, now);
        let paused_elapsed = now - since;
        if paused_elapsed >= SOFT_IDLE_DELAY_MS {
            if self.tier < MemoryTier::SoftIdle {
                self.tier = MemoryTier::SoftIdle;
            }
            if !self.soft_applied {
                self.soft_applied = true;
                out.enter_soft_idle = true;
            }
        } else {
            out.next_wakeup_ms = Some(ceil_wait_ms(SOFT_IDLE_DELAY_MS - paused_elapsed));
        }

        out.tier = self.tier;
        out
    }
}

#[inline]
fn anchor_elapsed(slot: &mut Option<f64>, now: f64) -> f64 {
    match slot {
        Some(prev) if *prev <= now => *prev,
        _ => {
            *slot = Some(now);
            now
        }
    }
}

#[inline]
fn sanitize_now(now_ms: f64) -> f64 {
    if now_ms.is_finite() {
        now_ms.max(0.0)
    } else {
        0.0
    }
}

#[inline]
fn ceil_wait_ms(rem_ms: f64) -> u64 {
    rem_ms.max(16.0).ceil().min(60_000.0) as u64
}

#[inline]
fn min_opt(a: Option<u64>, b: Option<u64>) -> Option<u64> {
    match (a, b) {
        (Some(x), Some(y)) => Some(x.min(y)),
        (Some(x), None) => Some(x),
        (None, Some(y)) => Some(y),
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn brief_pause_stays_active_and_sustained_pause_triggers_soft_idle_once() {
        let mut lc = MemoryLifecycle::new();
        let paused = MemoryInput {
            visible: true,
            playing: false,
            has_track: true,
            interacting: false,
            wallpaper_occluded: false,
        };
        let a = lc.step(1_000.0, paused);
        assert_eq!(a.tier, MemoryTier::Active);
        assert!(!a.enter_soft_idle);
        assert_eq!(a.next_wakeup_ms, Some(SOFT_IDLE_DELAY_MS as u64));

        // Still inside grace window at +14.9s.
        let b = lc.step(15_900.0, paused);
        assert_eq!(b.tier, MemoryTier::Active);
        assert!(!b.enter_soft_idle);

        // Crosses 15s -> fires SoftIdle exactly once.
        let c = lc.step(16_000.0, paused);
        assert_eq!(c.tier, MemoryTier::SoftIdle);
        assert!(c.enter_soft_idle);
        assert!(!c.enter_deep_idle);
        assert!(!c.trim_working_set);
        assert_eq!(c.next_wakeup_ms, None);

        // Repeated ticks while paused do not re-fire.
        let d = lc.step(40_000.0, paused);
        assert_eq!(d.tier, MemoryTier::SoftIdle);
        assert!(!d.enter_soft_idle);

        // Resuming playback wakes immediately.
        let e = lc.step(
            41_000.0,
            MemoryInput {
                playing: true,
                ..paused
            },
        );
        assert_eq!(e.tier, MemoryTier::Active);
        assert!(e.woke_up);
    }

    #[test]
    fn trackless_idle_enters_deep_idle_then_trims_working_set() {
        let mut lc = MemoryLifecycle::new();
        let idle = MemoryInput {
            visible: true,
            playing: false,
            has_track: false,
            interacting: false,
            wallpaper_occluded: false,
        };
        let a = lc.step(0.0, idle);
        assert_eq!(a.tier, MemoryTier::Active);
        assert_eq!(a.next_wakeup_ms, Some(DEEP_IDLE_DELAY_MS as u64));

        let b = lc.step(DEEP_IDLE_DELAY_MS, idle);
        assert_eq!(b.tier, MemoryTier::DeepIdle);
        assert!(b.enter_deep_idle);
        assert!(!b.trim_working_set);
        assert_eq!(b.next_wakeup_ms, Some(WORKING_SET_TRIM_DELAY_MS as u64));

        let c = lc.step(DEEP_IDLE_DELAY_MS + WORKING_SET_TRIM_DELAY_MS, idle);
        assert_eq!(c.tier, MemoryTier::DeepIdle);
        assert!(!c.enter_deep_idle);
        assert!(c.trim_working_set);
        assert_eq!(c.next_wakeup_ms, None);
    }

    #[test]
    fn hidden_window_debounces_then_releases_trims_and_suspends_swapchain() {
        let mut lc = MemoryLifecycle::new();
        let hidden = MemoryInput {
            visible: false,
            playing: true,
            has_track: true,
            interacting: false,
            wallpaper_occluded: false,
        };
        // Brief hide (<2s) then show again does not tear down GPU resources.
        assert!(!lc.step(1_000.0, hidden).enter_hidden);
        assert!(!lc.step(2_500.0, hidden).enter_hidden);
        let back = lc.step(
            2_600.0,
            MemoryInput {
                visible: true,
                ..hidden
            },
        );
        assert_eq!(back.tier, MemoryTier::Active);
        assert!(!back.woke_up);

        // Sustained hide progresses Hidden (2s) -> Trim+Suspend (5s).
        let t0 = 10_000.0;
        assert!(!lc.step(t0, hidden).enter_hidden);
        let h1 = lc.step(t0 + HIDDEN_DELAY_MS, hidden);
        assert_eq!(h1.tier, MemoryTier::Hidden);
        assert!(h1.enter_hidden);
        assert!(!h1.suspend_swap_chain);
        assert!(!h1.trim_working_set);

        let h2 = lc.step(t0 + SWAP_CHAIN_SUSPEND_DELAY_MS, hidden);
        assert!(h2.suspend_swap_chain);
        assert!(h2.trim_working_set);
        assert_eq!(h2.next_wakeup_ms, None);

        // Showing again wakes cleanly and resets one-shot flags.
        let woke = lc.step(
            t0 + 20_000.0,
            MemoryInput {
                visible: true,
                ..hidden
            },
        );
        assert_eq!(woke.tier, MemoryTier::Active);
        assert!(woke.woke_up);
    }

    #[test]
    fn immediate_tray_hide_still_schedules_trim_and_swapchain_suspend() {
        let mut lc = MemoryLifecycle::new();
        lc.mark_hidden_immediate(5_000.0);
        let hidden = MemoryInput {
            visible: false,
            playing: false,
            has_track: false,
            interacting: false,
            wallpaper_occluded: false,
        };
        let a = lc.step(5_100.0, hidden);
        assert_eq!(a.tier, MemoryTier::Hidden);
        assert!(!a.enter_hidden);
        assert!(a.next_wakeup_ms.is_some());

        let b = lc.step(5_000.0 + WORKING_SET_TRIM_DELAY_MS, hidden);
        assert!(b.trim_working_set);
        assert!(!b.suspend_swap_chain);

        let c = lc.step(5_000.0 + SWAP_CHAIN_SUSPEND_DELAY_MS, hidden);
        assert!(!c.trim_working_set);
        assert!(c.suspend_swap_chain);
        assert_eq!(c.next_wakeup_ms, None);
    }

    #[test]
    fn backward_clock_jump_reanchors_grace_window() {
        let mut lc = MemoryLifecycle::new();
        let hidden = MemoryInput {
            visible: false,
            playing: false,
            has_track: true,
            interacting: false,
            wallpaper_occluded: false,
        };
        let _ = lc.step(10_000.0, hidden);
        // Clock jumps backward to 1_000 ms; grace window must re-anchor to 1_000 ms.
        let a = lc.step(1_000.0, hidden);
        assert_eq!(a.tier, MemoryTier::Active);
        assert!(!a.enter_hidden);
        let b = lc.step(1_000.0 + HIDDEN_DELAY_MS, hidden);
        assert_eq!(b.tier, MemoryTier::Hidden);
        assert!(b.enter_hidden);
    }
}
