//! Property tests for updater SHA-256 verification (Family 8) and UI interaction bounds (Family 7).

use oly_gpui_app::updater::{normalize_version, parse_sha256sums_for_asset};
use oly_ui::interaction::Feedback;
use proptest::prelude::*;

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn sha256sums_parser_only_accepts_exact_64_hex_for_matching_asset(
        hex in "[0-9a-fA-F]{64}",
        asset in "[a-zA-Z0-9._-]{1,24}\\.exe",
        star in any::<bool>(),
        prefix in prop::option::of("[a-zA-Z0-9_-]{1,8}/"),
    ) {
        let path = match &prefix {
            Some(p) => format!("{p}{asset}"),
            None => asset.clone(),
        };
        let marker = if star { "*" } else { "" };
        let body = format!("# comment\nnotahash {asset}\n{hex}  {marker}{path}\n");
        let parsed = parse_sha256sums_for_asset(&body, &asset);
        prop_assert_eq!(parsed, Some(hex.to_ascii_lowercase()));

        // Truncated hash must never be accepted.
        let short = &hex[..63];
        let bad_body = format!("{short}  {asset}\n");
        prop_assert_eq!(parse_sha256sums_for_asset(&bad_body, &asset), None);
    }

    #[test]
    fn normalize_version_is_idempotent(raw in "[vV ]{0,3}[0-9]{1,2}\\.[0-9]{1,2}\\.[0-9]{1,2}") {
        let once = normalize_version(&raw);
        let twice = normalize_version(once);
        prop_assert_eq!(once, twice);
    }

    #[test]
    fn ui_feedback_step_remains_finite_across_arbitrary_cadence(
        steps in prop::collection::vec((any::<bool>(), any::<bool>(), 0.0f64..300.0), 1..60),
    ) {
        let mut fb = Feedback::default();
        for (hovered, pressed, dt) in steps {
            let _ = fb.step(hovered, pressed, dt);
            prop_assert!(fb.hover.is_finite() && (0.0..=1.0).contains(&fb.hover));
            prop_assert!(fb.press.is_finite() && (0.0..=1.0).contains(&fb.press));
            prop_assert!(fb.flash.is_finite() && (0.0..=1.0).contains(&fb.flash));
            prop_assert!(fb.hop.is_finite() && fb.hop_vel.is_finite());
        }
    }
}
