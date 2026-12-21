//! Spring scroll, manual browsing and the return to the current line.
//!
//! Two mechanisms in the reference are easy to conflate and must not be:
//!
//!   * the **spring** (`posY`) moves each lyric row towards its layout target,
//!     with parameters chosen per playback situation;
//!   * the **scroll offset** is the user's displacement on top of that layout.
//!
//! The spring never sees user input. The offset never springs. A thumb drag is
//! one-to-one with the pixels the pointer travelled, which is why the reference
//! dispatches a synthetic `wheel` event for it instead of driving a second
//! animation. Wrapping the drag in a spring would make the thumb lag the
//! pointer, and the scrollbar position is computed from the same offset, so the
//! two would visibly disagree.
//!
//! Everything here is a pure function of `(inputs, now)`. The reference reads
//! `performance.now()` in five places; taking the timestamp as an argument is
//! what makes the replay tests deterministic, and it is the same substitution
//! the transport port already makes.

/// How long the offset must sit still before automatic alignment may resume.
/// A scroll that ended 400 ms ago is still "the user is looking at something";
/// one that ended a second ago is not.
pub const AUTO_ALIGN_RESUME_DELAY_MS: f64 = 500.0;

/// Debounce that ends a wheel gesture. Continuous wheel events keep pushing it
/// out; this is why a long flick does not return mid-gesture.
pub const WHEEL_IDLE_TIMEOUT_MS: f64 = 150.0;

/// The reference integrates inertia in 60 Hz steps, so the decay factor is
/// expressed per 1/60 s and raised to the number of steps a frame covered.
pub const BASE_FRAME_DURATION_MS: f64 = 1000.0 / 60.0;

/// A frame longer than this is a stall or a tab switch, not motion: drop the
/// step rather than teleporting the content by a quarter second of inertia.
pub const MAX_INERTIA_FRAME_DELTA_MS: f64 = 100.0;

/// Adapter-level browsing timeout. After four seconds without input the view
/// returns to the playing line by itself.
pub const SCROLL_IDLE_TIMEOUT_MS: f64 = 4000.0;

/// Duration of the eased return after browsing ends.
pub const RETURN_DURATION_MS: f64 = 600.0;

/// Touch gestures below this travel are taps, not scrolls.
pub const TOUCH_INTENT_PX: f64 = 10.0;

/// `WheelEvent.DOM_DELTA_LINE` is converted with this factor. The reference
/// hard-codes 50 px, which is close to one lyric row and deliberately coarse.
pub const WHEEL_LINE_PX: f64 = 50.0;

/// Inertia stops below this speed; a slower flick is treated as a stop.
pub const INERTIA_STOP_SPEED: f64 = 0.1;

/// ...and does not start below this one.
pub const INERTIA_START_SPEED: f64 = 0.05;

/// Per-1/60 s velocity decay.
pub const INERTIA_DECAY: f64 = 0.95;

mod layout;
mod spring;
#[cfg(test)]
mod tests;

pub use layout::*;
pub use spring::*;

// ---------------------------------------------------------------------------
// Scroll offset
// ---------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum InteractionKind {
    Wheel,
    Touch,
}

/// Touch bookkeeping, kept because inertia depends on the last two samples
/// rather than on the gesture as a whole.
#[derive(Clone, Copy, Debug, Default)]
struct TouchState {
    start_y: f64,
    start_x: f64,
    last_y: f64,
    start_offset: f64,
    speed: f64,
    last_timestamp: f64,
    intent_confirmed: bool,
}

/// Counters that make "this scroll did not rebuild the world" checkable.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ScrollStats {
    pub wheel_events: u64,
    pub touch_starts: u64,
    pub touch_moves: u64,
    /// Times the reference's `onInteractionStart` hook fired. Only a gesture
    /// that begins while none is running announces itself; a second wheel notch
    /// inside the debounce is the same gesture and stays silent.
    pub start_events: u64,
    /// Times `onScrollUpdate` fired.
    pub update_events: u64,
    /// The subset of updates flagged continuous: touch drags and inertia
    /// frames, which keep the browsing state alive until they stop.
    pub continuous_updates: u64,
    pub inertia_frames: u64,
    pub inertia_started: u64,
    pub boundary_updates: u64,
    pub returns_started: u64,
    pub returns_finished: u64,
    pub resets: u64,
}

/// The single offset model shared by the content and the scrollbar.
///
/// `offset` is added to every row's layout position. Negative means the content
/// is dragged down (the user is looking at earlier lines); positive means it is
/// dragged up.
#[derive(Debug)]
pub struct ScrollEngine {
    offset: f64,
    min_offset: f64,
    max_offset: f64,
    interacting: bool,
    scroll_end_time: Option<f64>,
    wheel_deadline: Option<f64>,
    touch: TouchState,
    inertia_speed: f64,
    inertia_last_frame: Option<f64>,
    stats: ScrollStats,
}

impl Default for ScrollEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl ScrollEngine {
    pub fn new() -> Self {
        Self {
            offset: 0.0,
            min_offset: 0.0,
            max_offset: 0.0,
            interacting: false,
            scroll_end_time: None,
            wheel_deadline: None,
            touch: TouchState::default(),
            inertia_speed: 0.0,
            inertia_last_frame: None,
            stats: ScrollStats::default(),
        }
    }

    pub fn offset(&self) -> f64 {
        self.offset
    }

    pub fn min_offset(&self) -> f64 {
        self.min_offset
    }

    pub fn max_offset(&self) -> f64 {
        self.max_offset
    }

    pub fn span(&self) -> f64 {
        self.max_offset - self.min_offset
    }

    pub fn stats(&self) -> ScrollStats {
        self.stats
    }

    pub fn is_interacting(&self) -> bool {
        self.interacting
    }

    pub fn has_inertia(&self) -> bool {
        self.inertia_last_frame.is_some()
    }

    fn clamp(&self, value: f64) -> f64 {
        let lo = self.min_offset.min(self.max_offset);
        let hi = self.min_offset.max(self.max_offset);
        value.clamp(lo, hi)
    }

    /// Set the reachable range and clamp into it.
    ///
    /// `min` is clamped to at most zero and `max` to at least zero, so the
    /// playing position is always reachable even when the content is shorter
    /// than the viewport.
    pub fn update_boundary(&mut self, min: f64, max: f64) -> f64 {
        self.min_offset = min.min(0.0);
        self.max_offset = max.max(0.0);
        self.offset = self.clamp(self.offset);
        self.stats.boundary_updates += 1;
        self.offset
    }

    /// 1:1 displacement, used by the scrollbar thumb. Positive `px` scrolls
    /// towards earlier lines, matching the reference `scrollBy`, whose adapter
    /// turns `px` into `deltaY: -px` before AMLL adds it to the offset.
    /// `Scrollbar.tsx` confirms it: a thumb dragged downwards sends
    /// `-(pointer travel)`, i.e. a negative `px`.
    pub fn scroll_by(&mut self, px: f64) -> f64 {
        if !px.is_finite() || px == 0.0 {
            return self.offset;
        }
        self.offset = self.clamp(self.offset - px);
        self.offset
    }

    fn begin_interaction(&mut self, _kind: InteractionKind) {
        self.scroll_end_time = None;
        if !self.interacting {
            self.interacting = true;
            self.stats.start_events += 1;
        }
    }

    fn end_interaction(&mut self, now: f64) {
        self.interacting = false;
        self.wheel_deadline = None;
        self.scroll_end_time = Some(now);
    }

    /// True once the offset has been still for long enough to resume alignment.
    pub fn can_resume_auto_align(&self, now: f64) -> bool {
        self.scroll_end_time
            .is_some_and(|ended| now - ended >= AUTO_ALIGN_RESUME_DELAY_MS)
    }

    /// A wheel step. `pixel_mode` mirrors `WheelEvent.DOM_DELTA_PIXEL`; other
    /// modes are multiplied by [`WHEEL_LINE_PX`].
    ///
    /// Returns true when this event started a new gesture, which is what the
    /// browsing layer needs in order to clear a running return.
    pub fn wheel(&mut self, delta_y: f64, pixel_mode: bool, now: f64) -> bool {
        let was_interacting = self.interacting;
        self.begin_interaction(InteractionKind::Wheel);
        self.inertia_last_frame = None;
        self.inertia_speed = 0.0;
        let step = if pixel_mode {
            delta_y
        } else {
            delta_y * WHEEL_LINE_PX
        };
        self.offset = self.clamp(self.offset + step);
        self.wheel_deadline = Some(now + WHEEL_IDLE_TIMEOUT_MS);
        self.stats.wheel_events += 1;
        // The reference calls onScrollUpdate(false) for a discrete wheel step.
        self.stats.update_events += 1;
        !was_interacting
    }

    /// First touch sample. Returns whether an inertia run or wheel timeout was
    /// interrupted, which the caller only needs for telemetry.
    pub fn touch_start(&mut self, y: f64, x: f64, now: f64) -> bool {
        let had_inertia = self.inertia_last_frame.is_some();
        let had_timer = self.wheel_deadline.is_some();
        self.inertia_last_frame = None;
        self.inertia_speed = 0.0;
        self.wheel_deadline = None;
        self.touch = TouchState {
            start_y: y,
            start_x: x,
            last_y: y,
            start_offset: self.offset,
            speed: 0.0,
            last_timestamp: now,
            intent_confirmed: false,
        };
        self.stats.touch_starts += 1;
        had_inertia || had_timer
    }

    /// A touch move. Below [`TOUCH_INTENT_PX`] of travel it is not a scroll yet
    /// and nothing moves; that is what lets a tap on a line seek without
    /// nudging the view.
    pub fn touch_move(&mut self, y: f64, x: f64, now: f64) -> bool {
        // Read the gesture state out before calling anything on `self`: the
        // interaction hook borrows the whole engine, so holding a `&mut` into
        // one field would alias it.
        let (start_y, start_x, start_offset, last_y, last_timestamp) = {
            let state = &self.touch;
            (
                state.start_y,
                state.start_x,
                state.start_offset,
                state.last_y,
                state.last_timestamp,
            )
        };
        let delta_y = y - start_y;
        let delta_x = x - start_x;
        if !self.touch.intent_confirmed {
            if delta_y.abs() > TOUCH_INTENT_PX || delta_x.abs() > TOUCH_INTENT_PX {
                self.touch.intent_confirmed = true;
                self.begin_interaction(InteractionKind::Touch);
            } else {
                return false;
            }
        }
        self.offset = self.clamp(start_offset - (y - start_y));
        let dt = now - last_timestamp;
        if dt > 0.0 {
            self.touch.speed = (y - last_y) / dt;
        }
        self.touch.last_y = y;
        self.touch.last_timestamp = now;
        self.stats.touch_moves += 1;
        // A drag is a continuous update: the adapter keeps browsing alive.
        self.stats.update_events += 1;
        self.stats.continuous_updates += 1;
        true
    }

    /// Touch release. Starts inertia when the last sampled speed is above the
    /// start threshold; otherwise the gesture simply ends.
    pub fn touch_end(&mut self, now: f64) {
        if !self.touch.intent_confirmed {
            return;
        }
        self.touch.intent_confirmed = false;
        if self.touch.speed.abs() < INERTIA_STOP_SPEED {
            self.touch.speed = 0.0;
        }
        if self.touch.speed.abs() > INERTIA_START_SPEED {
            self.inertia_speed = self.touch.speed;
            self.inertia_last_frame = Some(now);
            self.stats.inertia_started += 1;
        } else {
            self.end_interaction(now);
        }
    }

    /// Advance inertia and expire the wheel debounce.
    ///
    /// Returns true when the offset changed, so the caller knows whether a
    /// repaint is needed.
    pub fn tick(&mut self, now: f64) -> bool {
        self.poll_timers(now);
        let mut moved = false;

        if let Some(last) = self.inertia_last_frame {
            let dt = now - last;
            if dt <= 0.0 || dt > MAX_INERTIA_FRAME_DELTA_MS {
                // Keep the frame clock current but drop the step: a hitch must
                // not translate into a jump of a quarter second's inertia.
                self.inertia_last_frame = Some(now);
                return moved;
            }
            if self.inertia_speed.abs() > INERTIA_START_SPEED {
                self.offset = self.clamp(self.offset - self.inertia_speed * dt);
                let steps = dt / BASE_FRAME_DURATION_MS;
                self.inertia_speed *= INERTIA_DECAY.powf(steps);
                self.inertia_last_frame = Some(now);
                self.stats.inertia_frames += 1;
                self.stats.update_events += 1;
                self.stats.continuous_updates += 1;
                moved = true;
            } else {
                self.inertia_last_frame = None;
                self.end_interaction(now);
            }
        }
        moved
    }

    /// Expire the wheel debounce if it is due.
    ///
    /// Split out of [`Self::tick`] so the replay can advance the clock without
    /// also stepping inertia: the reference fires the debounce from a
    /// `setTimeout` macrotask and inertia from `requestAnimationFrame`, which
    /// are two different queues.
    ///
    /// The end is stamped with `now`, not with the scheduled deadline, because
    /// the reference calls `performance.now()` inside the callback — that is,
    /// when it actually runs.
    pub fn poll_timers(&mut self, now: f64) {
        if let Some(deadline) = self.wheel_deadline {
            if now >= deadline {
                self.end_interaction(now);
            }
        }
    }

    /// Drop every transient: inertia, debounce, touch state and the offset
    /// itself. Used when the song changes or the view rebuilds.
    pub fn reset(&mut self, target: f64) {
        self.wheel_deadline = None;
        self.scroll_end_time = None;
        self.interacting = false;
        self.inertia_last_frame = None;
        self.inertia_speed = 0.0;
        self.touch = TouchState::default();
        self.offset = self.clamp(target);
        self.stats.resets += 1;
    }
}
