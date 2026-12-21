use super::*;

// ---------------------------------------------------------------------------
// Layout anchor and bounds
// ---------------------------------------------------------------------------

/// Where the anchored row's top edge sits, as a fraction of the container.
///
/// The adapter installs `alignAnchor = Top` and expresses the old row-count
/// anchor as a position fraction, so `anchorOffset` is zero in the shipped
/// configuration. The enum stays because a future mode may anchor by centre.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AlignAnchor {
    Top,
    Center,
    Bottom,
}

impl AlignAnchor {
    pub fn offset(self, target_height: f64) -> f64 {
        if target_height <= 0.0 {
            return 0.0;
        }
        match self {
            AlignAnchor::Top => 0.0,
            AlignAnchor::Center => target_height / 2.0,
            AlignAnchor::Bottom => target_height,
        }
    }
}

/// `computeAlignFrac`: the anchored row's top edge as a fraction of the height.
///
/// An explicit `playingLineTopOffset` wins. Otherwise the mode's anchor row
/// count is converted from "row centres" to "top edge", half a row up. Both are
/// clamped: 0 would park the row against the very top with no context above it,
/// and 1 would push it off the bottom.
pub fn align_fraction(
    playing_line_top_offset: Option<f64>,
    anchor_rows: Option<f64>,
    visible_rows: Option<f64>,
) -> Option<f64> {
    let explicit = playing_line_top_offset.filter(|v| v.is_finite());
    if explicit.is_none() && anchor_rows.is_some() {
        // A row count without a measurable container is the one case that must
        // return nothing: guessing 42 % here would silently override the mode's
        // anchor on the first frame, before the window has its final height.
        let rows = visible_rows?;
        let anchor = anchor_rows?;
        return Some(((anchor - 0.5) / rows.max(1.0)).clamp(0.02, 0.95));
    }
    // Unset means the in-mode default of 42 % — never 0, which parks the row at
    // the very top with no context above it.
    let top = explicit.unwrap_or(42.0);
    Some((top / 100.0).clamp(0.05, 0.95))
}

/// One frame's layout metrics, in the reference's own terms.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayoutFrame {
    /// Top of the focal row in content coordinates.
    pub focal_top: f64,
    /// Height of the focal row.
    pub target_height: f64,
    /// Total height of all rows, including harmony rows.
    pub total_height: f64,
    /// Height of the interlude dots block, zero when none is displayed.
    pub interlude_height: f64,
    /// Container height.
    pub container_height: f64,
    /// Anchored position as a fraction of the container height.
    pub align_position: f64,
    pub align_anchor: AlignAnchor,
}

/// The closed scroll range and the offset that puts the focal row on its anchor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollBounds {
    pub min: f64,
    pub max: f64,
    /// Offset the playing line would have with no user displacement.
    pub resting: f64,
}

impl ScrollBounds {
    pub fn compute(frame: &LayoutFrame) -> Self {
        if frame.container_height <= 0.0 || frame.total_height <= 0.0 {
            return Self {
                min: 0.0,
                max: 0.0,
                resting: 0.0,
            };
        }
        let anchor_offset = frame.align_anchor.offset(frame.target_height);
        let min = (-frame.focal_top).min(0.0);
        let base = -frame.focal_top + frame.container_height * frame.align_position - anchor_offset;
        let total = frame.total_height + frame.interlude_height;
        // The reference stops at `base + total - containerHeight / 2`, i.e. the
        // last row may rise to the middle of the view, not to its top. That is
        // what leaves the "next line" preview visible at the end of a song.
        let raw_max = base + total - frame.container_height / 2.0;
        Self {
            min,
            max: raw_max.max(0.0),
            resting: 0.0,
        }
    }

    /// Resting offset is the zero-offset baseline: the layout already places
    /// the focal row on its anchor, so "no user displacement" is zero, not
    /// `base`. Exposed separately for tests and for the scrollbar percentage.
    pub fn span(&self) -> f64 {
        (self.max - self.min).max(0.0)
    }
}

/// Scrollbar state, computed from the same offset the content uses.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollMetrics {
    pub has_overflow: bool,
    /// Fraction 0..=1.
    pub p: f64,
    pub span: f64,
}

impl ScrollEngine {
    pub fn metrics(&self) -> ScrollMetrics {
        let span = self.span();
        ScrollMetrics {
            has_overflow: span > 1.0,
            p: if span > 0.0 {
                ((self.offset - self.min_offset) / span).clamp(0.0, 1.0)
            } else {
                0.0
            },
            span,
        }
    }
}

/// Device-pixel snap for a row that has stopped.
///
/// Only call this when the spring reports `arrived()`. Snapping a moving row
/// quantises its trajectory into whole-pixel steps, which on a 239 Hz display
/// reads as a low-frame-rate judder — far worse than a locked subpixel phase.
pub fn snap_settled(y: f64, scale_factor: f64) -> f64 {
    if !(scale_factor > 0.0) {
        return y;
    }
    (y * scale_factor).round() / scale_factor
}

/// Scale applied to a row, or `None` when it is the identity.
///
/// Returning `None` for 1.0 lets the renderer skip the transform entirely
/// instead of composing a no-op matrix, which matters for glyph rasterisation:
/// any non-identity matrix pushes the glyph through a resample.
pub fn line_scale(is_active: bool, is_playing: bool, enable_scale: bool) -> Option<f64> {
    if !enable_scale || is_active || !is_playing {
        return None;
    }
    Some(0.97)
}

/// Harmony rows shrink further than the main row when they are not active.
pub fn harmony_scale(is_active: bool, is_playing: bool) -> Option<f64> {
    if is_active || !is_playing {
        return None;
    }
    Some(0.75)
}

// ---------------------------------------------------------------------------
// Browsing and return
// ---------------------------------------------------------------------------

/// The eased return that runs after browsing ends.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ScrollReturn {
    pub from: f64,
    pub started: f64,
    pub duration: f64,
    pub offset: f64,
    pub baseline: f64,
}

impl ScrollReturn {
    pub fn new(from: f64, now: f64, baseline: f64) -> Self {
        Self {
            from,
            started: now,
            duration: RETURN_DURATION_MS,
            offset: from,
            // The reference stores the focal row's spring position *plus* the
            // offset it just wrote, so the first frame's shift is zero when the
            // row has not moved since the return was armed.
            baseline: baseline + from,
        }
    }

    /// One frame of the return.
    ///
    /// `baseline_now` is the focal row's current spring position. If the
    /// playing row advanced while the return was running, the eased distance
    /// must be measured from the new baseline, otherwise the row would land
    /// where it used to be. The reference compensates and restarts the clock
    /// with the remaining duration.
    pub fn update(&mut self, now: f64, baseline_now: f64) -> bool {
        // The reference restores the previous offset before measuring, so the
        // comparable baseline is "row position + offset", not the row alone.
        // Dropping this term makes a still row look like it drifted by exactly
        // its own offset and the return restarts forever.
        let shift = (baseline_now + self.offset) - self.baseline;
        if shift.abs() > 0.5 {
            self.from += shift;
            self.duration = (self.duration - (now - self.started)).max(120.0);
            self.started = now;
        }
        let t = ((now - self.started) / self.duration).clamp(0.0, 1.0);
        self.offset = self.from * (1.0 - t).powi(3);
        self.baseline = baseline_now + self.offset;
        t >= 1.0
    }
}

/// The adapter's browsing state, separate from the offset itself.
#[derive(Debug, Default)]
pub struct Browsing {
    /// The user is browsing: auto-align is suspended and passed lines stay lit.
    active: bool,
    /// A scrollbar thumb is held down.
    interaction_active: bool,
    idle_deadline: Option<f64>,
    return_: Option<ScrollReturn>,
}

impl Browsing {
    pub fn is_active(&self) -> bool {
        self.active
    }

    pub fn is_returning(&self) -> bool {
        self.return_.is_some()
    }

    pub fn return_state(&self) -> Option<&ScrollReturn> {
        self.return_.as_ref()
    }

    pub fn idle_deadline(&self) -> Option<f64> {
        self.idle_deadline
    }

    /// Enter browsing. While a thumb is held the deadline is disabled: the
    /// user may hold still for minutes without the view snapping away.
    pub fn begin(&mut self, now: f64) {
        self.return_ = None;
        self.active = true;
        self.idle_deadline = if self.interaction_active {
            None
        } else {
            Some(now + SCROLL_IDLE_TIMEOUT_MS)
        };
    }

    pub fn set_interaction_active(&mut self, active: bool, now: f64) {
        self.interaction_active = active;
        if active || self.active {
            self.begin(now);
        }
    }

    /// Clear browsing. Returns true when a return animation should start.
    pub fn end(&mut self, animate: bool) -> bool {
        self.idle_deadline = None;
        self.active = false;
        self.interaction_active = false;
        self.return_ = None;
        animate
    }

    pub fn expire(&mut self, now: f64) -> bool {
        match self.idle_deadline {
            Some(deadline) if now >= deadline => {
                self.idle_deadline = None;
                true
            }
            _ => false,
        }
    }

    pub fn start_return(&mut self, from: f64, now: f64, baseline: f64) -> &ScrollReturn {
        self.return_ = Some(ScrollReturn::new(from, now, baseline));
        self.return_.as_ref().expect("just set")
    }

    /// Advance the return. Returns true when it finished this frame.
    pub fn update_return(&mut self, now: f64, baseline_now: f64) -> bool {
        let Some(ret) = self.return_.as_mut() else {
            return false;
        };
        let finished = ret.update(now, baseline_now);
        if finished {
            self.return_ = None;
        }
        finished
    }

    pub fn clear(&mut self) {
        self.active = false;
        self.interaction_active = false;
        self.idle_deadline = None;
        self.return_ = None;
    }
}

// ---------------------------------------------------------------------------
// Cache generation
// ---------------------------------------------------------------------------

/// A generation counter for layout geometry.
///
/// A font or width change invalidates every measured row at once. Frames must
/// only ever apply the newest generation: a slow row that comes back after a
/// newer generation started would otherwise paint at an old position, which
/// shows up as a row that jumps twice.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct GeometryGeneration(pub u64);

impl GeometryGeneration {
    pub fn next(self) -> Self {
        Self(self.0 + 1)
    }

    pub fn accepts(self, measured: Self) -> bool {
        measured == self
    }
}

/// Rows outside the drawn window, with the overscan the reference uses.
///
/// The buffer is deliberately larger than the viewport: a row that enters the
/// screen already has its glyphs, so a fast scroll does not show a blank line
/// for a frame. Rows outside are neither measured nor painted, but a long note
/// that spans the boundary is still *timed* — virtualisation trims drawing, not
/// the timeline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct VisibleRange {
    pub first: usize,
    pub last: usize,
}

impl VisibleRange {
    pub fn compute(
        row_tops: &[f64],
        row_heights: &[f64],
        offset: f64,
        container_height: f64,
        overscan_px: f64,
    ) -> Self {
        if row_tops.is_empty() {
            return Self { first: 0, last: 0 };
        }
        // The motion buffer is 40% of the container on each side: the reference
        // keeps rows alive while they are still visibly sliding in.
        let motion = container_height * 0.4;
        // A positive offset moves the content up, so a row's viewport
        // position is row_top - offset and the visible band in row coordinates
        // is [offset - motion - overscan, offset + container + motion + overscan].
        let top = -overscan_px - motion + offset;
        let bottom = container_height + overscan_px + motion + offset;
        let upper = row_tops.partition_point(|&row_top| row_top <= bottom);
        let mut start = row_tops[..upper]
            .partition_point(|&row_top| row_top < top)
            .saturating_sub(1);
        while start > 0 && row_tops[start - 1] + row_heights[start - 1] >= top {
            start -= 1;
        }
        let mut first = row_tops.len();
        let mut last = 0;
        for index in start..upper {
            let row_top = row_tops[index];
            let row_bottom = row_top + row_heights[index];
            if row_top <= bottom && row_bottom >= top {
                first = first.min(index);
                last = index.max(last);
            }
        }
        if first == row_tops.len() {
            // Nothing intersects: collapse to the row nearest the viewport so
            // the caller still has something to anchor to.
            // Content moves up as the offset grows, so the row under the
            // middle of the viewport is at row_top = offset + container/2.
            // Scrolling past the end must land on the last row, not the first.
            let centre = offset + container_height / 2.0;
            let nearest = row_tops
                .iter()
                .enumerate()
                .min_by(|a, b| {
                    let da = (a.1 + row_heights[a.0] / 2.0 - centre).abs();
                    let db = (b.1 + row_heights[b.0] / 2.0 - centre).abs();
                    da.partial_cmp(&db).unwrap_or(std::cmp::Ordering::Equal)
                })
                .map(|(index, _)| index)
                .unwrap_or(0);
            return Self {
                first: nearest,
                last: nearest,
            };
        }
        Self { first, last }
    }

    pub fn len(&self) -> usize {
        self.last.saturating_sub(self.first) + 1
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
}
