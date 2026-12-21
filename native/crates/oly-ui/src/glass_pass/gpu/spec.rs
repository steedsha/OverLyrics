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
                frost_radius: 16.0,
                refraction: 0.42,
                depth: 42.0,
                dispersion: 0.06,
                light_intensity: 0.26,
                fill_alpha: 0.56,
                stroke_weight: 1.0,
                stroke_top_alpha: 0.11,
                stroke_mid_alpha: 0.10,
                stroke_bot_alpha: 0.14,
                inner_top_y: 1.0,
                inner_top_blur: 1.0,
                inner_top_alpha: 0.28,
                inner_bot_y: -1.0,
                inner_bot_blur: 1.0,
                inner_bot_alpha: 0.08,
                drop1_alpha: 0.0,
                drop2_alpha: 0.0,
                ..base
            },
            (GlassRole::Window, ThemeMode::Dark) => Self {
                frost_radius: 16.0,
                refraction: 0.45,
                depth: 42.0,
                dispersion: 0.08,
                light_intensity: 0.72,
                fill_alpha: -0.44,
                drop1_alpha: 0.0,
                drop2_alpha: 0.0,
                ..base
            },
            (GlassRole::Window, ThemeMode::Clear) => Self {
                frost_radius: 0.0,
                refraction: 1.0,
                depth: 60.0,
                dispersion: 0.08,
                light_intensity: 0.48,
                fill_alpha: -0.10,
                stroke_weight: 1.0,
                stroke_top_alpha: 0.38,
                stroke_mid_alpha: 0.12,
                stroke_bot_alpha: 0.22,
                inner_top_alpha: 0.18,
                inner_bot_alpha: 0.09,
                drop1_alpha: 0.0,
                drop2_alpha: 0.0,
                ..base
            },

            // --- Popover / Menu (More, Volume, Picker, Dropdown, Tray, Desktop Lyrics popovers) ---
            (GlassRole::Popover, ThemeMode::Light) => Self {
                frost_radius: 34.0,
                refraction: 0.28,
                depth: 26.0,
                dispersion: 0.04,
                light_intensity: 0.24,
                fill_alpha: 0.70,
                stroke_weight: 1.0,
                stroke_top_alpha: 0.12,
                stroke_mid_alpha: 0.11,
                stroke_bot_alpha: 0.14,
                inner_top_y: 1.0,
                inner_top_blur: 1.0,
                inner_top_alpha: 0.26,
                inner_bot_y: -1.0,
                inner_bot_blur: 1.0,
                inner_bot_alpha: 0.08,
                drop1_y: 14.0,
                drop1_blur: 26.0,
                drop1_alpha: 0.26,
                drop2_y: 4.0,
                drop2_blur: 10.0,
                drop2_alpha: 0.15,
                ..base
            },
            (GlassRole::Popover, ThemeMode::Dark) => Self {
                frost_radius: 22.0,
                refraction: 0.40,
                depth: 28.0,
                dispersion: 0.06,
                light_intensity: 0.78,
                fill_alpha: -0.56,
                ..base
            },
            (GlassRole::Popover, ThemeMode::Clear) => Self {
                frost_radius: 10.0,
                refraction: 0.88,
                depth: 32.0,
                dispersion: 0.15,
                light_intensity: 0.46,
                fill_alpha: -0.20,
                stroke_weight: 1.0,
                stroke_top_alpha: 0.38,
                stroke_mid_alpha: 0.11,
                stroke_bot_alpha: 0.21,
                inner_top_alpha: 0.17,
                inner_bot_alpha: 0.08,
                drop1_y: 14.0,
                drop1_blur: 24.0,
                drop1_alpha: 0.20,
                drop2_y: 4.0,
                drop2_blur: 10.0,
                drop2_alpha: 0.12,
                ..base
            },

            // --- Modal / Sheet (Settings, Close Dialog, Sub-modals) ---
            (GlassRole::Modal, ThemeMode::Light) => Self {
                frost_radius: 40.0,
                refraction: 0.22,
                depth: 32.0,
                dispersion: 0.03,
                light_intensity: 0.22,
                fill_alpha: 0.78,
                stroke_weight: 1.0,
                stroke_top_alpha: 0.13,
                stroke_mid_alpha: 0.12,
                stroke_bot_alpha: 0.15,
                inner_top_y: 1.0,
                inner_top_blur: 1.0,
                inner_top_alpha: 0.28,
                inner_bot_y: -1.0,
                inner_bot_blur: 1.0,
                inner_bot_alpha: 0.08,
                drop1_y: 18.0,
                drop1_blur: 34.0,
                drop1_alpha: 0.28,
                drop2_y: 4.0,
                drop2_blur: 10.0,
                drop2_alpha: 0.16,
                ..base
            },
            (GlassRole::Modal, ThemeMode::Dark) => Self {
                frost_radius: 28.0,
                refraction: 0.30,
                depth: 34.0,
                dispersion: 0.05,
                light_intensity: 0.74,
                fill_alpha: -0.62,
                drop1_y: 18.0,
                drop1_blur: 32.0,
                drop1_alpha: 0.28,
                drop2_y: 4.0,
                drop2_blur: 10.0,
                drop2_alpha: 0.16,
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

    /// Calibrates the DDA main-window Liquid Glass optical finish (`Clear`/`Frost`/`Lens`/`Prism`)
    /// aligned to `oly-ui-lab`'s 4 native Figma presets (`clear_crystal`, `frost_veil`, `lens_bulge`,
    /// `prism_warp`), while preserving `mode`'s rim and legibility tint.
    pub const fn for_window_dda(style: WindowGlassStyle, mode: ThemeMode) -> Self {
        let mut spec = Self::for_role(GlassRole::Window, mode);
        match (style, mode) {
            // ClearCrystal: zero blur (`use_clear = true`), full optical bevel refraction.
            (WindowGlassStyle::Clear, ThemeMode::Clear) => {
                spec.frost_radius = 0.0;
                spec.refraction = 1.0;
                spec.depth = 60.0;
                spec.dispersion = 0.08;
                spec.splay = 0.0;
                spec.fill_alpha = -0.10;
            }
            (WindowGlassStyle::Clear, ThemeMode::Dark) => {
                spec.frost_radius = 0.0;
                spec.refraction = 1.0;
                spec.depth = 60.0;
                spec.dispersion = 0.08;
                spec.splay = 0.0;
                spec.fill_alpha = -0.32;
            }
            (WindowGlassStyle::Clear, ThemeMode::Light) => {
                spec.frost_radius = 0.0;
                spec.refraction = 1.0;
                spec.depth = 60.0;
                spec.dispersion = 0.08;
                spec.splay = 0.0;
                spec.fill_alpha = 0.22;
            }
            // FrostVeil: smooth 31px frost with zero edge warp (`refraction = 0.0`).
            (WindowGlassStyle::Frost, ThemeMode::Clear) => {
                spec.frost_radius = 31.0;
                spec.refraction = 0.0;
                spec.depth = 100.0;
                spec.dispersion = 0.0;
                spec.splay = 0.0;
                spec.fill_alpha = -0.18;
            }
            (WindowGlassStyle::Frost, ThemeMode::Dark) => {
                spec.frost_radius = 31.0;
                spec.refraction = 0.0;
                spec.depth = 100.0;
                spec.dispersion = 0.0;
                spec.splay = 0.0;
                spec.fill_alpha = -0.46;
            }
            (WindowGlassStyle::Frost, ThemeMode::Light) => {
                spec.frost_radius = 31.0;
                spec.refraction = 0.0;
                spec.depth = 100.0;
                spec.dispersion = 0.0;
                spec.splay = 0.0;
                spec.fill_alpha = 0.34;
            }
            // LensBulge: velvety large-radius frost (64px) + full convex bevel refraction.
            (WindowGlassStyle::Lens, ThemeMode::Clear) => {
                spec.frost_radius = 64.0;
                spec.refraction = 1.0;
                spec.depth = 60.0;
                spec.dispersion = 0.08;
                spec.splay = 0.0;
                spec.fill_alpha = -0.14;
            }
            (WindowGlassStyle::Lens, ThemeMode::Dark) => {
                spec.frost_radius = 64.0;
                spec.refraction = 1.0;
                spec.depth = 60.0;
                spec.dispersion = 0.08;
                spec.splay = 0.0;
                spec.fill_alpha = -0.38;
            }
            (WindowGlassStyle::Lens, ThemeMode::Light) => {
                spec.frost_radius = 64.0;
                spec.refraction = 1.0;
                spec.depth = 60.0;
                spec.dispersion = 0.08;
                spec.splay = 0.0;
                spec.fill_alpha = 0.28;
            }
            // PrismWarp: 6px frost + full refraction + full chromatic dispersion & splay.
            (WindowGlassStyle::Prism, ThemeMode::Clear) => {
                spec.corner_smoothing = 0.0;
                spec.frost_radius = 6.0;
                spec.refraction = 1.0;
                spec.depth = 100.0;
                spec.dispersion = 1.0;
                spec.splay = 1.0;
                spec.light_angle_deg = 213.0;
                spec.light_intensity = 0.35;
                spec.fill_alpha = -0.08;
            }
            (WindowGlassStyle::Prism, ThemeMode::Dark) => {
                spec.corner_smoothing = 0.0;
                spec.frost_radius = 6.0;
                spec.refraction = 1.0;
                spec.depth = 100.0;
                spec.dispersion = 1.0;
                spec.splay = 1.0;
                spec.light_angle_deg = 213.0;
                spec.light_intensity = 0.35;
                spec.fill_alpha = -0.32;
            }
            (WindowGlassStyle::Prism, ThemeMode::Light) => {
                spec.corner_smoothing = 0.0;
                spec.frost_radius = 6.0;
                spec.refraction = 1.0;
                spec.depth = 100.0;
                spec.dispersion = 1.0;
                spec.splay = 1.0;
                spec.light_angle_deg = 213.0;
                spec.light_intensity = 0.35;
                spec.fill_alpha = 0.22;
            }
        }
        spec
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
