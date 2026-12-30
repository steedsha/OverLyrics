//! Round-2 Stage 2 property tests probing `oly-render` optical extension,
//! cut quantization, `FusionSmoother`, and `VideoColorSync` invariants.

use oly_render::background::artwork::RgbaImage;
use oly_render::background::extension::{
    ExtensionWorkingGrid, analyze_extension_from_grid, compute_visible_cut_x, quantize_cut_x,
};
use oly_render::background::fusion::{FusionSmoother, VideoColorSync};
use proptest::prelude::*;

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn cut_x_helpers_always_finite_and_bounded(
        win_w in prop::num::f32::ANY,
        win_h in prop::num::f32::ANY,
        poster_w in prop::num::f32::ANY,
        poster_h in prop::num::f32::ANY,
        lyrics_x in prop::num::f32::ANY,
        raw_cut in prop::num::f32::ANY,
    ) {
        let cut = compute_visible_cut_x(win_w, win_h, poster_w, poster_h, lyrics_x);
        prop_assert!(cut.is_finite() && (0.56..=1.0).contains(&cut));
        let q = quantize_cut_x(raw_cut);
        prop_assert!(q.is_finite() && (0.56..=1.0).contains(&q));
    }

    #[test]
    fn extension_analysis_finite_on_degenerate_dimensions_and_cut_x(
        w in 0u32..32,
        h in 0u32..32,
        cut_x in prop::num::f32::ANY,
        fill in any::<u8>(),
    ) {
        let px = vec![fill; (w as usize) * (h as usize) * 4];
        let img = RgbaImage::new(w, h, px);
        let grid = ExtensionWorkingGrid::from_rgba(&img);
        let ext = analyze_extension_from_grid(&grid, cut_x);
        prop_assert!(ext.cut_x.is_finite());
        prop_assert!(ext.metrics.edge_inset_x.is_finite());
        prop_assert!(ext.metrics.right_luma_srgb.is_finite());
        prop_assert!(ext.metrics.top_right_luma_srgb.is_finite());
        prop_assert!(ext.metrics.bottom_field_luma_srgb.is_finite());
        prop_assert!(ext.metrics.grain_strength.is_finite());
        prop_assert!(ext.metrics.white_paper_conf.is_finite());
        prop_assert!(ext.seam_lut.iter().all(|row| row.iter().all(|v| v.is_finite())));
    }

    #[test]
    fn video_color_sync_survives_arbitrary_frames_and_clocks(
        w in prop_oneof![Just(0u32), Just(1u32), Just(3u32), Just(8u32), Just(64u32)],
        h in prop_oneof![Just(0u32), Just(1u32), Just(5u32), Just(8u32), Just(64u32)],
        fill in any::<u8>(),
        avg in prop::num::f32::ANY,
        bot in prop::num::f32::ANY,
    ) {
        let px = vec![fill; (w as usize) * (h as usize) * 4];
        let frame = RgbaImage::new(w, h, px);
        let mut vcs = VideoColorSync::default();
        let _ = vcs.ingest_frame(120.0, &frame, avg, bot);
        let _ = vcs.ingest_frame(5000.0, &frame, avg, bot);
        let m = vcs.motion_stage_metrics();
        prop_assert!(m.morandi_rgb.iter().all(|v| v.is_finite()));
        prop_assert!(m.white_paper_conf.is_finite());
    }
}

#[test]
#[ignore = "BUG-R2-02: FusionSmoother::step propagates NaN dt_ms/targets (queued for Stage 5)"]
fn fusion_smoother_rejects_nan_dt_and_targets() {
    let mut s = FusionSmoother::new(0.35, 0.35);
    s.step(f64::NAN, true, false, 0.5, 0.4, [0.2, 0.3, 0.4], 0.5);
    assert!(s.avg_luma.is_finite());
    assert!(s.bottom_luma.is_finite());
    assert!(s.spill_strength.is_finite());
    assert!(s.spill_rgb.iter().all(|v| v.is_finite()));

    s.step(16.0, false, false, f32::NAN, f32::INFINITY, [f32::NAN; 3], f32::NAN);
    assert!(s.avg_luma.is_finite());
    assert!(s.bottom_luma.is_finite());
    assert!(s.spill_strength.is_finite());
    assert!(s.spill_rgb.iter().all(|v| v.is_finite()));
}
