//! Round-2 Stage 2 property tests probing `oly-ui` glass spec interpolation.

use oly_ui::glass_pass::gpu::{FigmaGlassSpec, GlassRole, WindowGlassStyle};
use oly_ui::theme::ThemeMode;
use proptest::prelude::*;

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn figma_glass_spec_lerp_endpoints_and_finiteness(t in -0.5f32..1.5) {
        let a = FigmaGlassSpec::for_role(GlassRole::Window, ThemeMode::Dark);
        let b = FigmaGlassSpec::for_window_dda(WindowGlassStyle::Prism);
        let l0 = FigmaGlassSpec::lerp(a, b, 0.0);
        let l1 = FigmaGlassSpec::lerp(a, b, 1.0);
        prop_assert_eq!(l0, a);
        prop_assert_eq!(l1, b);
        let mid = FigmaGlassSpec::lerp(a, b, t);
        prop_assert!(mid.corner_radius.is_finite());
        prop_assert!(mid.frost_radius.is_finite());
        prop_assert!(mid.refraction.is_finite());
        prop_assert!(mid.dispersion.is_finite());
        prop_assert!(mid.opacity.is_finite());
    }
}
