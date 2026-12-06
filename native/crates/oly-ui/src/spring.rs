//! Analytical damped harmonic spring used by elastic controls and panels.

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SpringParams {
    pub stiffness: f64,
    pub damping: f64,
    pub mass: f64,
    pub soft: bool,
}

impl Default for SpringParams {
    fn default() -> Self {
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

#[derive(Clone, Copy, Debug)]
enum Solver {
    Constant(f64),
    Soft {
        from: f64,
        to: f64,
        delta: f64,
        leftover: f64,
        angular_frequency: f64,
    },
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
                to - (delta + t * leftover) * (t * angular_frequency).exp()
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
                to - (angle.cos() * delta + angle.sin() * leftover) * (t * decay).exp()
            }
        }
    }
}

fn solve_spring(from: f64, velocity: f64, to: f64, params: SpringParams) -> Solver {
    let SpringParams {
        stiffness,
        damping,
        mass,
        soft,
    } = params;
    let delta = to - from;
    if soft || 1.0 <= damping / (2.0 * (stiffness * mass).sqrt()) {
        let angular_frequency = -(stiffness / mass).sqrt();
        let leftover = -angular_frequency * delta - velocity;
        Solver::Soft {
            from,
            to,
            delta,
            leftover,
            angular_frequency,
        }
    } else {
        let damping_frequency = (4.0 * mass * stiffness - damping * damping).sqrt();
        let leftover = (damping * delta - 2.0 * mass * velocity) / damping_frequency;
        Solver::Underdamped {
            from,
            to,
            delta,
            leftover,
            damping_frequency: 0.5 * damping_frequency / mass,
            decay: -(0.5 * damping) / mass,
        }
    }
}

fn derivative<F: Fn(f64) -> f64>(f: F, x: f64) -> f64 {
    const H: f64 = 0.001;
    (f(x + H) - f(x - H)) / (2.0 * H)
}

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
        derivative(|x| self.solver.sample(x), t)
    }

    fn acceleration(&self, t: f64) -> f64 {
        let solver = self.solver;
        derivative(move |x| derivative(|y| solver.sample(y), x), t)
    }

    pub fn arrived(&self) -> bool {
        (self.target_position - self.current_position).abs() < 0.01
            && self.velocity(self.current_time).abs() < 0.01
            && self.acceleration(self.current_time).abs() < 0.01
            && self.queued_params.is_none()
            && self.queued_position.is_none()
    }

    pub fn set_position(&mut self, target: f64) {
        self.target_position = target;
        self.current_position = target;
        self.solver = Solver::Constant(target);
    }

    pub fn update(&mut self, delta_secs: f64) {
        self.current_time += delta_secs;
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
        if (self.target_position - target).abs() < 0.001 {
            self.queued_position = None;
            return;
        }
        self.queued_position = None;
        self.target_position = target;
        self.reset_solver();
    }

    pub fn set_target_after(&mut self, target: f64, delay_secs: f64) {
        if delay_secs > 0.0 {
            self.queued_position = Some((target, delay_secs));
        } else {
            self.set_target_position(target);
        }
    }
}
