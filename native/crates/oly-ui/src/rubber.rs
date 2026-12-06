//! High-amplitude, volume-preserving rubber-band ("jelly") deformation for tactile controls.
//!
//! Unlike subtle hover jitter, `RubberStretch` keeps normal clicks (< 4px deadzone)
//! completely still, stretches dramatically along the drag axis with area-preserving
//! perpendicular compression when pulled, and snaps back with an underdamped jelly bounce.

use crate::geometry::Box4;
use crate::spring::{Spring, SpringParams};

const DEADZONE_PX: f32 = 4.0;
const CANCEL_CLICK_PX: f32 = 10.0;
const MAX_PULL_PX: f32 = 11.0;
const PULL_RESISTANCE_PX: f32 = 42.0;

fn hold_params() -> SpringParams {
    SpringParams::new(920.0, 46.0)
}

// Lively underdamped jelly snap-back (zeta ~= 0.36 -> 1–2 playful bounces).
fn jelly_params() -> SpringParams {
    SpringParams::new(380.0, 14.0)
}

/// Per-control jelly rubber-band state.
#[derive(Clone, Debug)]
pub struct RubberStretch {
    anchor: Option<(f32, f32)>,
    raw_delta: [f32; 2],
    max_drag: f32,
    was_held: bool,
    pull_x: Spring,
    pull_y: Spring,
    stretch_x: Spring,
    stretch_y: Spring,
}

impl Default for RubberStretch {
    fn default() -> Self {
        let mut pull_x = Spring::new(0.0);
        let mut pull_y = Spring::new(0.0);
        let mut stretch_x = Spring::new(0.0);
        let mut stretch_y = Spring::new(0.0);
        let p = jelly_params();
        pull_x.update_params(p);
        pull_y.update_params(p);
        stretch_x.update_params(p);
        stretch_y.update_params(p);
        Self {
            anchor: None,
            raw_delta: [0.0, 0.0],
            max_drag: 0.0,
            was_held: false,
            pull_x,
            pull_y,
            stretch_x,
            stretch_y,
        }
    }
}

impl RubberStretch {
    /// Begins tracking a pointer press at `(x, y)`.
    pub fn begin(&mut self, x: f32, y: f32) {
        self.anchor = Some((x, y));
        self.raw_delta = [0.0, 0.0];
        self.max_drag = 0.0;
    }

    /// Updates pointer position while pressed.
    pub fn update(&mut self, x: f32, y: f32) {
        if let Some((ax, ay)) = self.anchor {
            let dx = x - ax;
            let dy = y - ay;
            self.raw_delta = [dx, dy];
            self.max_drag = self.max_drag.max(dx.hypot(dy));
        }
    }

    /// Ends the press and returns `true` if the gesture stayed within click tolerance
    /// (i.e. was NOT pulled into a rubber drag).
    pub fn release(&mut self) -> bool {
        let was_click = self.max_drag <= CANCEL_CLICK_PX;
        self.anchor = None;
        self.raw_delta = [0.0, 0.0];
        self.max_drag = 0.0;
        was_click
    }

    /// Cancels an active press without treating it as a click.
    pub fn cancel(&mut self) {
        self.anchor = None;
        self.raw_delta = [0.0, 0.0];
        self.max_drag = 0.0;
    }

    /// Returns true while the user is actively holding this control.
    pub fn is_held(&self) -> bool {
        self.anchor.is_some()
    }

    /// Advances the jelly springs by `dt_ms`. Returns `true` while still animating.
    pub fn step(&mut self, dt_ms: f64) -> bool {
        let held = self.anchor.is_some();
        if held != self.was_held {
            let params = if held { hold_params() } else { jelly_params() };
            self.pull_x.update_params(params);
            self.pull_y.update_params(params);
            self.stretch_x.update_params(params);
            self.stretch_y.update_params(params);
            self.was_held = held;
        }

        let (tx, ty, sx, sy) = if held {
            let dist = self.raw_delta[0].hypot(self.raw_delta[1]);
            if dist <= DEADZONE_PX {
                (0.0, 0.0, 0.0, 0.0)
            } else {
                let eff = dist - DEADZONE_PX;
                let nx = self.raw_delta[0] / dist;
                let ny = self.raw_delta[1] / dist;
                // Smooth asymptotic rubber resistance: large tactile pull that stiffens naturally.
                let mag = MAX_PULL_PX * (eff / PULL_RESISTANCE_PX).tanh();
                let pull_x = nx * mag;
                let pull_y = ny * mag;
                // Volume-preserving squash & stretch along the pull axis (scaled x100 for Spring precision).
                let strain = (mag / MAX_PULL_PX).clamp(0.0, 1.0);
                let ax = nx.abs();
                let ay = ny.abs();
                let sx = (ax * 0.12 - ay * 0.06) * strain * 100.0;
                let sy = (ay * 0.12 - ax * 0.06) * strain * 100.0;
                (pull_x, pull_y, sx, sy)
            }
        } else {
            (0.0, 0.0, 0.0, 0.0)
        };

        if (self.pull_x.target() - tx as f64).abs() > 1e-4 {
            self.pull_x.set_target_position(tx as f64);
        }
        if (self.pull_y.target() - ty as f64).abs() > 1e-4 {
            self.pull_y.set_target_position(ty as f64);
        }
        if (self.stretch_x.target() - sx as f64).abs() > 1e-4 {
            self.stretch_x.set_target_position(sx as f64);
        }
        if (self.stretch_y.target() - sy as f64).abs() > 1e-4 {
            self.stretch_y.set_target_position(sy as f64);
        }

        let dt_secs = dt_ms.clamp(0.5, 80.0) / 1000.0;
        self.pull_x.update(dt_secs);
        self.pull_y.update(dt_secs);
        self.stretch_x.update(dt_secs);
        self.stretch_y.update(dt_secs);
        self.pending()
    }

    pub fn pull(&self) -> [f32; 2] {
        [self.pull_x.position() as f32, self.pull_y.position() as f32]
    }

    pub fn squeeze(&self) -> [f32; 2] {
        [
            (self.stretch_x.position() / 100.0) as f32,
            (self.stretch_y.position() / 100.0) as f32,
        ]
    }

    /// Computes the live deformed rectangle for both control rendering and synced GPU lighting,
    /// including a subtle Z-axis lift scale as the control is pulled toward the user.
    pub fn deform(&self, base: Box4) -> Box4 {
        let [px, py] = self.pull();
        let [sx, sy] = self.squeeze();
        let lift = 1.0 + 0.032 * (px.hypot(py) / MAX_PULL_PX).clamp(0.0, 1.2);
        let w = (base.w * (1.0 + sx) * lift).max(8.0);
        let h = (base.h * (1.0 + sy) * lift).max(8.0);
        Box4::new(
            base.x + (base.w - w) * 0.5 + px,
            base.y + (base.h - h) * 0.5 + py,
            w,
            h,
        )
    }

    /// Computes the live deformed rectangle, strictly clamped inside `container`
    /// so a stretched control never escapes its parent glass panel.
    pub fn deform_clamped(&self, base: Box4, container: Box4) -> Box4 {
        let raw = self.deform(base);
        let w = raw.w.min(container.w.max(8.0));
        let h = raw.h.min(container.h.max(8.0));
        let max_x = (container.right() - w).max(container.x);
        let max_y = (container.bottom() - h).max(container.y);
        Box4::new(raw.x.clamp(container.x, max_x), raw.y.clamp(container.y, max_y), w, h)
    }

    /// Returns `(pull, squeeze)` corresponding to [`Self::deform_clamped`], so painters
    /// that apply `Feedback.pull/squeeze` stay strictly inside `container`.
    pub fn clamped_pull_squeeze(&self, base: Box4, container: Box4) -> ([f32; 2], [f32; 2]) {
        let d = self.deform_clamped(base, container);
        let sx = if base.w > 1.0 { d.w / base.w - 1.0 } else { 0.0 };
        let sy = if base.h > 1.0 { d.h / base.h - 1.0 } else { 0.0 };
        let px = d.x - (base.x + (base.w - d.w) * 0.5);
        let py = d.y - (base.y + (base.h - d.h) * 0.5);
        ([px, py], [sx, sy])
    }

    pub fn pending(&self) -> bool {
        self.anchor.is_some()
            || !self.pull_x.arrived()
            || !self.pull_y.arrived()
            || !self.stretch_x.arrived()
            || !self.stretch_y.arrived()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn small_tap_stays_in_deadzone_and_registers_click() {
        let mut r = RubberStretch::default();
        r.begin(100.0, 100.0);
        r.update(102.0, 101.0);
        r.step(16.0);
        assert_eq!(r.pull(), [0.0, 0.0]);
        assert!(r.release());
    }

    #[test]
    fn large_pull_stretches_along_axis_compresses_perpendicular_and_bounces_back() {
        let mut r = RubberStretch::default();
        r.begin(100.0, 100.0);
        r.update(190.0, 100.0);
        for _ in 0..20 {
            r.step(16.0);
        }
        assert!(r.pull()[0] > 7.0 && r.pull()[0] <= MAX_PULL_PX + 0.5, "expected refined pull, got {:?}", r.pull());
        assert!(r.squeeze()[0] > 0.06, "expected horizontal stretch");
        assert!(r.squeeze()[1] < -0.03, "expected vertical squash");
        // Container clamping must keep the deformed rect strictly inside the panel.
        let base = Box4::new(100.0, 40.0, 120.0, 36.0);
        let panel = Box4::new(20.0, 20.0, 206.0, 100.0);
        let clamped = r.deform_clamped(base, panel);
        assert!(clamped.x >= panel.x && clamped.right() <= panel.right() + 0.01);
        assert!(clamped.y >= panel.y && clamped.bottom() <= panel.bottom() + 0.01);
        // Dragging far cancels click.
        assert!(!r.release());

        // Underdamped jelly bounce should overshoot negative x before settling near 0.
        let mut min_x = f32::MAX;
        for _ in 0..45 {
            r.step(16.0);
            min_x = min_x.min(r.pull()[0]);
        }
        assert!(min_x < -0.5, "expected jelly overshoot < -0.5px, got {min_x}");
        for _ in 0..60 {
            r.step(16.0);
        }
        assert!(r.pull()[0].abs() < 0.15, "expected settled near 0, got {:?}", r.pull());
    }
}
