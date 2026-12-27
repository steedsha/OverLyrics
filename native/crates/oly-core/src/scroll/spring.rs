// ---------------------------------------------------------------------------
// Spring
// ---------------------------------------------------------------------------

/// Spring constants. `mass` is present because the reference's solver uses it
/// even though the adapter never changes it from 1.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpringParams {
    pub stiffness: f64,
    pub damping: f64,
    pub mass: f64,
    /// Forces the critically-damped closed form. The reference exposes it but
    /// the adapter never sets it.
    pub soft: bool,
}

impl Default for SpringParams {
    fn default() -> Self {
        // `solveSpring`'s own defaults.
        Self {
            stiffness: 100.0,
            damping: 10.0,
            mass: 1.0,
            soft: false,
        }
    }
}

impl SpringParams {
    pub fn new(stiffness: f64, damping: f64) -> Self {
        Self {
            stiffness,
            damping,
            ..Self::default()
        }
    }
}

/// Slower, steadier parameters used while seeking and during an interlude.
pub const SLOW_STIFFNESS: f64 = 90.0;
pub const SLOW_DAMPING: f64 = 15.0;

/// Medium parameters used once the song has ended.
pub const MEDIUM_STIFFNESS: f64 = 140.0;
pub const MEDIUM_DAMPING: f64 = 22.0;

pub(super) const MIN_INTERVAL_MS: f64 = 100.0;
pub(super) const MAX_INTERVAL_MS: f64 = 800.0;
const MIN_STIFFNESS: f64 = 170.0;
pub(super) const DAMPING_MULTIPLIER: f64 = 2.2;
const INTERVAL_EXPONENT: f64 = 0.2;

/// `getPosYSpringPolicy`.
///
/// Faster songs get a stiffer spring so a row still lands before the next one
/// starts. The exponent flattens the curve: without it, 100 ms and 800 ms rows
/// would need wildly different stiffness and the motion would read as two
/// different animations.
pub fn pos_y_spring_policy(
    is_seeking: bool,
    is_interlude_active: bool,
    interval_ms: Option<f64>,
    is_end_of_song: bool,
) -> SpringParams {
    if is_seeking || is_interlude_active {
        return SpringParams::new(SLOW_STIFFNESS, SLOW_DAMPING);
    }
    if is_end_of_song {
        return SpringParams::new(MEDIUM_STIFFNESS, MEDIUM_DAMPING);
    }
    let Some(interval_ms) = interval_ms.filter(|v| v.is_finite()) else {
        return SpringParams::new(SLOW_STIFFNESS, SLOW_DAMPING);
    };
    let clamped = interval_ms.clamp(MIN_INTERVAL_MS, MAX_INTERVAL_MS);
    let ratio = (1.0 - (clamped - MIN_INTERVAL_MS) / 700.0).powf(INTERVAL_EXPONENT);
    let stiffness = MIN_STIFFNESS + ratio * 50.0;
    SpringParams::new(stiffness, stiffness.sqrt() * DAMPING_MULTIPLIER)
}

/// The closed form the reference solves for. Keeping the three cases separate
/// (rather than integrating numerically) is what reproduces its exact
/// trajectories: a frame-rate-independent integrator would not.
#[derive(Clone, Copy, Debug)]
enum Solver {
    Constant(f64),
    /// Critically damped or softer: `to - (delta + t*leftover) * e^(t*w)`.
    Soft {
        from: f64,
        to: f64,
        delta: f64,
        leftover: f64,
        angular_frequency: f64,
    },
    /// Under-damped: a decaying cosine with a sine correction for velocity.
    Underdamped {
        from: f64,
        to: f64,
        delta: f64,
        leftover: f64,
        damping_frequency: f64,
        decay: f64,
    },
}

impl Solver {
    fn sample(&self, t: f64) -> f64 {
        match *self {
            Solver::Constant(value) => value,
            Solver::Soft {
                from,
                to,
                delta,
                leftover,
                angular_frequency,
            } => {
                if t < 0.0 {
                    return from;
                }
                let res = to - (delta + t * leftover) * (t * angular_frequency).exp();
                if res.is_finite() { res } else { to }
            }
            Solver::Underdamped {
                from,
                to,
                delta,
                leftover,
                damping_frequency,
                decay,
            } => {
                if t < 0.0 {
                    return from;
                }
                let angle = t * damping_frequency;
                let res = to - (angle.cos() * delta + angle.sin() * leftover) * (t * decay).exp();
                if res.is_finite() { res } else { to }
            }
        }
    }

    /// Exact first and second derivatives `(velocity, acceleration)` in one
    /// pass (at most one `exp()` + one `sin`/`cos` instead of 7 `sample()`
    /// numerical-difference calls = 21 transcendentals per row per frame).
    fn velocity_and_acceleration(&self, t: f64) -> (f64, f64) {
        match *self {
            Solver::Constant(_) => (0.0, 0.0),
            Solver::Soft {
                delta,
                leftover,
                angular_frequency: w,
                ..
            } => {
                if t < 0.0 {
                    return (0.0, 0.0);
                }
                let e = (t * w).exp();
                let p = delta + t * leftover;
                let v = -(leftover + w * p) * e;
                let a = -(2.0 * w * leftover + w * w * p) * e;
                (
                    if v.is_finite() { v } else { 0.0 },
                    if a.is_finite() { a } else { 0.0 },
                )
            }
            Solver::Underdamped {
                delta,
                leftover,
                damping_frequency: w,
                decay: d,
                ..
            } => {
                if t < 0.0 {
                    return (0.0, 0.0);
                }
                let (s, c) = (t * w).sin_cos();
                let e = (t * d).exp();
                let amp = c * delta + s * leftover;
                let damp = w * (-s * delta + c * leftover);
                let v = -(damp + d * amp) * e;
                let a = -((d * d - w * w) * amp + 2.0 * d * damp) * e;
                (
                    if v.is_finite() { v } else { 0.0 },
                    if a.is_finite() { a } else { 0.0 },
                )
            }
        }
    }

    /// Evaluates `(position, arrived)` in a single pass so `Spring::update`
    /// never recomputes `exp()`/`sin_cos()` when checking arrival near rest.
    #[inline]
    fn sample_and_check_arrived(&self, t: f64, target: f64) -> (f64, bool) {
        match *self {
            Solver::Constant(value) => (value, (target - value).abs() < 0.01),
            Solver::Soft {
                from,
                to,
                delta,
                leftover,
                angular_frequency: w,
            } => {
                if t < 0.0 {
                    return (from, false);
                }
                let e = (t * w).exp();
                let p = delta + t * leftover;
                let res = to - p * e;
                let pos = if res.is_finite() { res } else { to };
                if (target - pos).abs() >= 0.01 {
                    return (pos, false);
                }
                let v = -(leftover + w * p) * e;
                let a = -(2.0 * w * leftover + w * w * p) * e;
                let v = if v.is_finite() { v } else { 0.0 };
                let a = if a.is_finite() { a } else { 0.0 };
                (pos, v.abs() < 0.01 && a.abs() < 0.01)
            }
            Solver::Underdamped {
                from,
                to,
                delta,
                leftover,
                damping_frequency: w,
                decay: d,
            } => {
                if t < 0.0 {
                    return (from, false);
                }
                let (s, c) = (t * w).sin_cos();
                let e = (t * d).exp();
                let amp = c * delta + s * leftover;
                let res = to - amp * e;
                let pos = if res.is_finite() { res } else { to };
                if (target - pos).abs() >= 0.01 {
                    return (pos, false);
                }
                let damp = w * (-s * delta + c * leftover);
                let v = -(damp + d * amp) * e;
                let a = -((d * d - w * w) * amp + 2.0 * d * damp) * e;
                let v = if v.is_finite() { v } else { 0.0 };
                let a = if a.is_finite() { a } else { 0.0 };
                (pos, v.abs() < 0.01 && a.abs() < 0.01)
            }
        }
    }

    fn shift(&mut self, offset: f64) {
        match self {
            Solver::Constant(value) => *value += offset,
            Solver::Soft { from, to, .. } | Solver::Underdamped { from, to, .. } => {
                *from += offset;
                *to += offset;
            }
        }
    }
}

fn solve_spring(from: f64, velocity: f64, to: f64, params: SpringParams) -> Solver {
    if !to.is_finite() {
        return Solver::Constant(if from.is_finite() { from } else { 0.0 });
    }
    if !from.is_finite() {
        return Solver::Constant(to);
    }
    let velocity = if velocity.is_finite() { velocity } else { 0.0 };
    let SpringParams {
        stiffness,
        damping,
        mass,
        soft,
    } = params;
    if !stiffness.is_finite()
        || stiffness <= 0.0
        || !mass.is_finite()
        || mass <= 0.0
        || !damping.is_finite()
        || damping < 0.0
    {
        return Solver::Constant(to);
    }
    let delta = to - from;
    let stiffness_mass = stiffness * mass;
    let disc = 4.0 * stiffness_mass - damping * damping;
    if !delta.is_finite() || !stiffness_mass.is_finite() || !disc.is_finite() {
        return Solver::Constant(to);
    }
    // `1 <= damping / (2 * sqrt(stiffness * mass))` (equivalently `disc <= 0`)
    // is the critical-damping threshold; above it the oscillating form would
    // produce a negative discriminant or divide by zero.
    if soft || disc <= 0.0 || 1.0 <= damping / (2.0 * stiffness_mass.sqrt()) {
        let angular_frequency = -(stiffness / mass).sqrt();
        let leftover = -angular_frequency * delta - velocity;
        if !angular_frequency.is_finite() || !leftover.is_finite() {
            return Solver::Constant(to);
        }
        Solver::Soft {
            from,
            to,
            delta,
            leftover,
            angular_frequency,
        }
    } else {
        let damping_frequency_raw = disc.sqrt();
        let leftover = (damping * delta - 2.0 * mass * velocity) / damping_frequency_raw;
        let damping_frequency = 0.5 * damping_frequency_raw / mass;
        let decay = -(0.5 * damping) / mass;
        if !damping_frequency.is_finite() || !decay.is_finite() || !leftover.is_finite() {
            return Solver::Constant(to);
        }
        Solver::Underdamped {
            from,
            to,
            delta,
            leftover,
            damping_frequency,
            decay,
        }
    }
}

/// A scalar spring with the reference's queueing semantics.
///
/// Two delayed queues exist because the adapter uses both: a row can be given a
/// new target with a stagger delay, and the parameters can be swapped with a
/// delay as well. Dropping either would change which frame a row starts moving
/// on, which is visible as rows moving in lockstep during a seek.
#[derive(Clone, Debug)]
pub struct Spring {
    current_position: f64,
    target_position: f64,
    current_time: f64,
    params: SpringParams,
    solver: Solver,
    queued_params: Option<(SpringParams, f64)>,
    queued_position: Option<(f64, f64)>,
}

impl Spring {
    pub fn new(initial: f64) -> Self {
        let initial = if initial.is_finite() { initial } else { 0.0 };
        Self {
            current_position: initial,
            target_position: initial,
            current_time: 0.0,
            params: SpringParams::default(),
            solver: Solver::Constant(initial),
            queued_params: None,
            queued_position: None,
        }
    }

    pub fn position(&self) -> f64 {
        self.current_position
    }

    pub fn target(&self) -> f64 {
        self.target_position
    }

    pub fn params(&self) -> SpringParams {
        self.params
    }

    fn reset_solver(&mut self) {
        let velocity = self.velocity(self.current_time);
        self.current_time = 0.0;
        self.solver = solve_spring(
            self.current_position,
            velocity,
            self.target_position,
            self.params,
        );
    }

    fn velocity(&self, t: f64) -> f64 {
        self.solver.velocity_and_acceleration(t).0
    }

    /// The reference's rest test: position, velocity and acceleration all
    /// within 0.01, and nothing queued. The acceleration term is what stops the
    /// spring from being declared arrived at the top of its arc.
    pub fn arrived(&self) -> bool {
        if self.queued_params.is_some() || self.queued_position.is_some() {
            return false;
        }
        if (self.target_position - self.current_position).abs() >= 0.01 {
            return false;
        }
        if matches!(self.solver, Solver::Constant(_)) {
            return true;
        }
        let (v, a) = self.solver.velocity_and_acceleration(self.current_time);
        v.abs() < 0.01 && a.abs() < 0.01
    }

    pub fn set_position(&mut self, target: f64) {
        if !target.is_finite() {
            return;
        }
        self.target_position = target;
        self.current_position = target;
        self.solver = Solver::Constant(target);
    }

    /// Translate current position, target, queued target, and active solver by
    /// `delta` without altering velocity, acceleration, or stagger timers.
    pub fn shift_by(&mut self, delta: f64) {
        if !delta.is_finite() || delta.abs() < 1e-9 {
            return;
        }
        self.current_position += delta;
        self.target_position += delta;
        self.solver.shift(delta);
        if let Some((pos, _)) = self.queued_position.as_mut() {
            *pos += delta;
        }
    }

    pub fn update(&mut self, delta_secs: f64) {
        if !delta_secs.is_finite() || delta_secs < 0.0 {
            return;
        }
        if matches!(self.solver, Solver::Constant(_))
            && self.queued_params.is_none()
            && self.queued_position.is_none()
        {
            return;
        }
        self.current_time += delta_secs;
        if self.queued_params.is_none() && self.queued_position.is_none() {
            let (pos, arrived) = self
                .solver
                .sample_and_check_arrived(self.current_time, self.target_position);
            self.current_position = pos;
            if arrived {
                self.set_position(self.target_position);
            }
            return;
        }
        self.current_position = self.solver.sample(self.current_time);

        if let Some((params, remaining)) = self.queued_params.as_mut() {
            *remaining -= delta_secs;
            if *remaining <= 0.0 {
                let params = *params;
                self.queued_params = None;
                self.update_params(params);
            }
        }
        if let Some((position, remaining)) = self.queued_position.as_mut() {
            *remaining -= delta_secs;
            if *remaining <= 0.0 {
                let position = *position;
                self.queued_position = None;
                self.set_target_position(position);
            }
        }
        if self.arrived() {
            self.set_position(self.target_position);
        }
    }

    pub fn update_params(&mut self, params: SpringParams) {
        self.queued_position = None;
        self.params = params;
        self.reset_solver();
    }

    pub fn update_params_after(&mut self, params: SpringParams, delay_secs: f64) {
        if delay_secs > 0.0 {
            self.queued_params = Some((params, delay_secs));
        } else {
            self.update_params(params);
        }
    }

    pub fn set_target_position(&mut self, target: f64) {
        if !target.is_finite() {
            return;
        }
        if (self.target_position - target).abs() < 0.001 {
            self.queued_position = None;
            return;
        }
        self.queued_position = None;
        self.target_position = target;
        self.reset_solver();
    }

    pub fn set_target_after(&mut self, target: f64, delay_secs: f64) {
        if !target.is_finite() {
            return;
        }
        if delay_secs.is_finite() && delay_secs > 0.0 {
            self.queued_position = Some((target, delay_secs));
        } else {
            self.set_target_position(target);
        }
    }
}
