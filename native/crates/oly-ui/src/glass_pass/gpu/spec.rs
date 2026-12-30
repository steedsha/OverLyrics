use crate::theme::ThemeMode;

/// Semantic UI surface role driving OverLyrics's unified Liquid Glass material calibration.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum GlassRole {
    /// Full non-immersion window or floating control bar backed by DDA desktop capture.
    Window,
    /// Secondary menu, dropdown, volume, or lyrics picker floating over a backdrop.
    #[default]
    Popover,
    /// Dense settings sheet or confirmation modal prioritizing long-form legibility.
    Modal,
}

/// Main-window Liquid Glass optical finish selectable when DDA real-time desktop refraction is on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum WindowGlassStyle {
    /// Crisp transparent Liquid Glass with sharp bevel refraction.
    #[default]
    Clear,
    /// Soft frosted glass with stronger diffusion and quieter refraction.
    Frost,
    /// Deep convex bevel lens magnification around the edges.
    Lens,
    /// High chromatic dispersion prism edge refraction.
    Prism,
}

impl WindowGlassStyle {
    pub fn from_config_str(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "frost" | "frost_veil" => Self::Frost,
            "lens" | "lens_bulge" => Self::Lens,
            "prism" | "prism_warp" => Self::Prism,
            _ => Self::Clear,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Clear => "clear",
            Self::Frost => "frost",
            Self::Lens => "lens",
            Self::Prism => "prism",
        }
    }
}

/// Physical Liquid Glass parameters for the D3D11 optical glass shader (`shaders/glass.hlsl`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FigmaGlassSpec {
    pub corner_radius: f32,
    pub corner_smoothing: f32,
    pub frost_radius: f32,
    pub refraction: f32,
    pub depth: f32,
    pub dispersion: f32,
    pub splay: f32,
    pub light_angle_deg: f32,
    pub light_intensity: f32,
    pub fill_alpha: f32,
    pub stroke_weight: f32,
    pub stroke_top_alpha: f32,
    pub stroke_mid_alpha: f32,
    pub stroke_bot_alpha: f32,
    pub inner_top_y: f32,
    pub inner_top_blur: f32,
    pub inner_top_alpha: f32,
    pub inner_bot_y: f32,
    pub inner_bot_blur: f32,
    pub inner_bot_alpha: f32,
    pub drop1_y: f32,
    pub drop1_blur: f32,
    pub drop1_alpha: f32,
    pub drop2_y: f32,
    pub drop2_blur: f32,
    pub drop2_alpha: f32,
    pub opacity: f32,
}

impl FigmaGlassSpec {
    const fn base() -> Self {
        Self {
            corner_radius: 18.0,
            corner_smoothing: 0.6,
            frost_radius: 22.0,
            refraction: 0.40,
            depth: 28.0,
            dispersion: 0.06,
            splay: 0.0,
            light_angle_deg: -60.0,
            light_intensity: 0.75,
            fill_alpha: -0.56,
            stroke_weight: 1.0,
            stroke_top_alpha: 0.34,
            stroke_mid_alpha: 0.10,
            stroke_bot_alpha: 0.18,
            inner_top_y: 1.8,
            inner_top_blur: 3.5,
            inner_top_alpha: 0.18,
            inner_bot_y: -1.8,
            inner_bot_blur: 3.5,
            inner_bot_alpha: 0.08,
            drop1_y: 14.0,
            drop1_blur: 24.0,
            drop1_alpha: 0.24,
            drop2_y: 4.0,
            drop2_blur: 10.0,
            drop2_alpha: 0.14,
            opacity: 1.0,
        }
    }

    /// Returns the single signature Liquid Glass material calibrated for `(role, mode)`.
    ///
    /// - `Dark`: smoked obsidian glass with crisp white specular rim.
    /// - `Light`: Apple-style Vibrancy-lifted luminous porcelain glass (shader lifts dark covers
    ///   while preserving hue) with a delicate cool-slate outer hairline + bright inner top lip.
    /// - `Clear`: pure transparent Liquid Glass (only active when DDA desktop refraction is on)
    ///   with crisp bevel refraction and minimal smoked veil.
    pub const fn for_role(role: GlassRole, mode: ThemeMode) -> Self {
        let base = Self::base();
        match (role, mode) {
            // --- Window (DDA full window / floating control bar) ---
            (GlassRole::Window, ThemeMode::Light) => Self {
                frost_radius: 18.0,
                refraction: 0.50,
                depth: 40.0,
                dispersion: 0.06,
                light_intensity: 0.34,
                fill_alpha: 0.36,
                stroke_weight: 1.0,
                stroke_top_alpha: 0.22,
                stroke_mid_alpha: 0.12,
                stroke_bot_alpha: 0.18,
                inner_top_y: 1.2,
                inner_top_blur: 2.0,
                inner_top_alpha: 0.36,
                inner_bot_y: -1.2,
                inner_bot_blur: 2.0,
                inner_bot_alpha: 0.12,
                drop1_alpha: 0.0,
                drop2_alpha: 0.0,
                ..base
            },
            (GlassRole::Window, ThemeMode::Dark) => Self {
                frost_radius: 20.0,
                refraction: 0.48,
                depth: 40.0,
                dispersion: 0.06,
                light_intensity: 0.62,
                fill_alpha: -0.28,
                stroke_top_alpha: 0.30,
                stroke_mid_alpha: 0.12,
                stroke_bot_alpha: 0.18,
                inner_top_alpha: 0.16,
                inner_bot_alpha: 0.07,
                drop1_alpha: 0.0,
                drop2_alpha: 0.0,
                ..base
            },
            (GlassRole::Window, ThemeMode::Clear) => Self {
                frost_radius: 0.0,
                refraction: 0.90,
                depth: 52.0,
                dispersion: 0.06,
                light_intensity: 0.48,
                fill_alpha: -0.22,
                stroke_weight: 1.0,
                stroke_top_alpha: 0.38,
                stroke_mid_alpha: 0.13,
                stroke_bot_alpha: 0.22,
                inner_top_alpha: 0.18,
                inner_bot_alpha: 0.08,
                drop1_alpha: 0.0,
                drop2_alpha: 0.0,
                ..base
            },

            // --- Popover / Menu (More, Volume, Picker, Dropdown, Tray, Desktop Lyrics popovers) ---
            (GlassRole::Popover, ThemeMode::Light) => Self {
                frost_radius: 26.0,
                refraction: 0.42,
                depth: 26.0,
                dispersion: 0.05,
                light_intensity: 0.36,
                fill_alpha: 0.44,
                stroke_weight: 1.0,
                stroke_top_alpha: 0.20,
                stroke_mid_alpha: 0.12,
                stroke_bot_alpha: 0.16,
                inner_top_y: 1.2,
                inner_top_blur: 2.0,
                inner_top_alpha: 0.36,
                inner_bot_y: -1.2,
                inner_bot_blur: 2.0,
                inner_bot_alpha: 0.12,
                drop1_y: 14.0,
                drop1_blur: 26.0,
                drop1_alpha: 0.22,
                drop2_y: 4.0,
                drop2_blur: 10.0,
                drop2_alpha: 0.12,
                ..base
            },
            (GlassRole::Popover, ThemeMode::Dark) => Self {
                frost_radius: 24.0,
                refraction: 0.44,
                depth: 28.0,
                dispersion: 0.06,
                light_intensity: 0.64,
                fill_alpha: -0.32,
                stroke_top_alpha: 0.30,
                stroke_mid_alpha: 0.11,
                stroke_bot_alpha: 0.18,
                inner_top_alpha: 0.16,
                inner_bot_alpha: 0.07,
                drop1_y: 14.0,
                drop1_blur: 24.0,
                drop1_alpha: 0.22,
                drop2_y: 4.0,
                drop2_blur: 10.0,
                drop2_alpha: 0.12,
                ..base
            },
            (GlassRole::Popover, ThemeMode::Clear) => Self {
                frost_radius: 10.0,
                refraction: 0.88,
                depth: 32.0,
                dispersion: 0.15,
                light_intensity: 0.48,
                fill_alpha: -0.16,
                stroke_weight: 1.0,
                stroke_top_alpha: 0.40,
                stroke_mid_alpha: 0.12,
                stroke_bot_alpha: 0.22,
                inner_top_alpha: 0.18,
                inner_bot_alpha: 0.08,
                drop1_y: 14.0,
                drop1_blur: 24.0,
                drop1_alpha: 0.18,
                drop2_y: 4.0,
                drop2_blur: 10.0,
                drop2_alpha: 0.10,
                ..base
            },

            // --- Modal / Sheet (Settings, Close Dialog, Sub-modals) ---
            (GlassRole::Modal, ThemeMode::Light) => Self {
                frost_radius: 36.0,
                refraction: 0.24,
                depth: 32.0,
                dispersion: 0.03,
                light_intensity: 0.26,
                fill_alpha: 0.68,
                stroke_weight: 1.0,
                stroke_top_alpha: 0.14,
                stroke_mid_alpha: 0.12,
                stroke_bot_alpha: 0.16,
                inner_top_y: 1.0,
                inner_top_blur: 1.5,
                inner_top_alpha: 0.30,
                inner_bot_y: -1.0,
                inner_bot_blur: 1.5,
                inner_bot_alpha: 0.10,
                drop1_y: 18.0,
                drop1_blur: 34.0,
                drop1_alpha: 0.26,
                drop2_y: 4.0,
                drop2_blur: 10.0,
                drop2_alpha: 0.14,
                ..base
            },
            (GlassRole::Modal, ThemeMode::Dark) => Self {
                frost_radius: 30.0,
                refraction: 0.28,
                depth: 34.0,
                dispersion: 0.04,
                light_intensity: 0.58,
                fill_alpha: -0.58,
                stroke_top_alpha: 0.26,
                stroke_mid_alpha: 0.10,
                stroke_bot_alpha: 0.15,
                inner_top_alpha: 0.14,
                inner_bot_alpha: 0.06,
                drop1_y: 18.0,
                drop1_blur: 32.0,
                drop1_alpha: 0.26,
                drop2_y: 4.0,
                drop2_blur: 10.0,
                drop2_alpha: 0.14,
                ..base
            },
            (GlassRole::Modal, ThemeMode::Clear) => Self {
                frost_radius: 14.0,
                refraction: 0.82,
                depth: 38.0,
                dispersion: 0.14,
                light_intensity: 0.44,
                fill_alpha: -0.24,
                stroke_weight: 1.0,
                stroke_top_alpha: 0.36,
                stroke_mid_alpha: 0.10,
                stroke_bot_alpha: 0.20,
                inner_top_alpha: 0.16,
                inner_bot_alpha: 0.08,
                drop1_y: 18.0,
                drop1_blur: 32.0,
                drop1_alpha: 0.22,
                drop2_y: 4.0,
                drop2_blur: 10.0,
                drop2_alpha: 0.13,
                ..base
            },
        }
    }

    /// Calibrates the DDA main-window Liquid Glass optical finish (`Clear`/`Frost`/`Lens`/`Prism`),
    /// decoupled from floating-panel `ThemeMode` so Light/Dark never tint the main window.
    /// Uses `corner_smoothing = 0.0` so the glass contour matches GPUI's rounded backdrop 1:1.
    pub const fn for_window_dda(style: WindowGlassStyle) -> Self {
        let mut spec = Self::for_role(GlassRole::Window, ThemeMode::Clear);
        spec.corner_smoothing = 0.0;
        match style {
            // Clear: zero blur with crisp bevel refraction and a gentle readability veil.
            WindowGlassStyle::Clear => {
                spec.frost_radius = 0.0;
                spec.refraction = 0.90;
                spec.depth = 52.0;
                spec.dispersion = 0.06;
                spec.splay = 0.0;
                spec.fill_alpha = -0.30;
            }
            // Frost: velvety frosted diffusion with quiet edge refraction for maximum legibility.
            WindowGlassStyle::Frost => {
                spec.frost_radius = 38.0;
                spec.refraction = 0.12;
                spec.depth = 36.0;
                spec.dispersion = 0.0;
                spec.splay = 0.0;
                spec.fill_alpha = -0.26;
            }
            // Lens: clear low-blur glass with deep convex bevel magnification around the perimeter.
            WindowGlassStyle::Lens => {
                spec.frost_radius = 8.0;
                spec.refraction = 1.0;
                spec.depth = 84.0;
                spec.dispersion = 0.14;
                spec.splay = 0.0;
                spec.fill_alpha = -0.20;
            }
            // Prism: crisp light blur + full bevel refraction + vivid chromatic dispersion.
            WindowGlassStyle::Prism => {
                spec.frost_radius = 5.0;
                spec.refraction = 1.0;
                spec.depth = 76.0;
                spec.dispersion = 0.85;
                spec.splay = 0.75;
                spec.light_angle_deg = 213.0;
                spec.light_intensity = 0.38;
                spec.fill_alpha = -0.18;
            }
        }
        spec
    }

    /// Linearly interpolates optical glass parameters between two styles for smooth style transitions.
    pub fn lerp(a: Self, b: Self, t: f32) -> Self {
        let t = t.clamp(0.0, 1.0);
        let m = |x: f32, y: f32| x + (y - x) * t;
        Self {
            corner_radius: m(a.corner_radius, b.corner_radius),
            corner_smoothing: m(a.corner_smoothing, b.corner_smoothing),
            frost_radius: m(a.frost_radius, b.frost_radius),
            refraction: m(a.refraction, b.refraction),
            depth: m(a.depth, b.depth),
            dispersion: m(a.dispersion, b.dispersion),
            splay: m(a.splay, b.splay),
            light_angle_deg: m(a.light_angle_deg, b.light_angle_deg),
            light_intensity: m(a.light_intensity, b.light_intensity),
            fill_alpha: m(a.fill_alpha, b.fill_alpha),
            stroke_weight: m(a.stroke_weight, b.stroke_weight),
            stroke_top_alpha: m(a.stroke_top_alpha, b.stroke_top_alpha),
            stroke_mid_alpha: m(a.stroke_mid_alpha, b.stroke_mid_alpha),
            stroke_bot_alpha: m(a.stroke_bot_alpha, b.stroke_bot_alpha),
            inner_top_y: m(a.inner_top_y, b.inner_top_y),
            inner_top_blur: m(a.inner_top_blur, b.inner_top_blur),
            inner_top_alpha: m(a.inner_top_alpha, b.inner_top_alpha),
            inner_bot_y: m(a.inner_bot_y, b.inner_bot_y),
            inner_bot_blur: m(a.inner_bot_blur, b.inner_bot_blur),
            inner_bot_alpha: m(a.inner_bot_alpha, b.inner_bot_alpha),
            drop1_y: m(a.drop1_y, b.drop1_y),
            drop1_blur: m(a.drop1_blur, b.drop1_blur),
            drop1_alpha: m(a.drop1_alpha, b.drop1_alpha),
            drop2_y: m(a.drop2_y, b.drop2_y),
            drop2_blur: m(a.drop2_blur, b.drop2_blur),
            drop2_alpha: m(a.drop2_alpha, b.drop2_alpha),
            opacity: m(a.opacity, b.opacity),
        }
    }

    /// Approximate equality check so exponential smoothing terminates cleanly with zero idle wakeup.
    pub fn approx_eq(&self, other: &Self) -> bool {
        (self.frost_radius - other.frost_radius).abs() < 0.08
            && (self.refraction - other.refraction).abs() < 0.004
            && (self.depth - other.depth).abs() < 0.15
            && (self.dispersion - other.dispersion).abs() < 0.004
            && (self.splay - other.splay).abs() < 0.004
            && (self.light_angle_deg - other.light_angle_deg).abs() < 0.2
            && (self.light_intensity - other.light_intensity).abs() < 0.004
            && (self.fill_alpha - other.fill_alpha).abs() < 0.003
    }

    /// Signature high-refraction Liquid Glass water droplet for interactive pills & segmented lenses.
    /// Uses true Euclidean pill SDF (`corner_smoothing = 0.0`) and minimal fill so labels underneath
    /// stay sharp and optically magnified while dragging.
    pub fn for_lens(mode: ThemeMode, min_dim: f32, opacity: f32) -> Self {
        let fill_alpha = match mode {
            ThemeMode::Light => 0.06,
            ThemeMode::Dark => -0.16,
            ThemeMode::Clear => -0.12,
        };
        let (st_top, st_mid, st_bot) = match mode {
            ThemeMode::Light => (0.68, 0.32, 0.54),
            ThemeMode::Dark => (0.36, 0.12, 0.22),
            ThemeMode::Clear => (0.42, 0.14, 0.26),
        };
        Self {
            corner_radius: (min_dim * 0.5).max(3.0),
            corner_smoothing: 0.0,
            frost_radius: 1.2,
            refraction: 0.85,
            depth: (min_dim * 0.38).clamp(3.0, 18.0),
            dispersion: 0.14,
            splay: 0.0,
            light_angle_deg: -60.0,
            light_intensity: if mode == ThemeMode::Light { 0.85 } else { 0.65 },
            fill_alpha,
            stroke_weight: if min_dim < 14.0 { 1.0 } else { 1.35 },
            stroke_top_alpha: st_top,
            stroke_mid_alpha: st_mid,
            stroke_bot_alpha: st_bot,
            inner_top_y: 1.5,
            inner_top_blur: 3.0,
            inner_top_alpha: if mode == ThemeMode::Light { 0.36 } else { 0.18 },
            inner_bot_y: -1.5,
            inner_bot_blur: 3.0,
            inner_bot_alpha: if mode == ThemeMode::Light { 0.18 } else { 0.08 },
            drop1_y: if min_dim < 14.0 { 3.0 } else { 6.0 },
            drop1_blur: if min_dim < 14.0 { 8.0 } else { 14.0 },
            drop1_alpha: 0.14,
            drop2_y: if min_dim < 14.0 { 1.0 } else { 2.0 },
            drop2_blur: if min_dim < 14.0 { 3.0 } else { 4.0 },
            drop2_alpha: 0.08,
            opacity: opacity.clamp(0.0, 1.0),
        }
    }
}
