//! Pure aspect-ratio window sizing math (Win32-free, suitable for formal proofs).

/// Target aspect ratio (`width / height`) and logical width bounds for native `WM_SIZING` lock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AspectResizeLock {
    pub aspect: f32,
    pub min_w_dip: f32,
    pub max_w_dip: f32,
}

/// Computes physical `(width, height)` clamped to `[min_w_px, max_w_px]` and the monitor's
/// `92%` work-area cap while preserving `aspect = width / height`.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(super) fn clamp_aspect_size_px(
    raw_w_px: f32,
    aspect: f32,
    min_w_px: i32,
    max_w_px: i32,
    work_px: Option<(i32, i32)>,
) -> (i32, i32) {
    let aspect = if aspect.is_finite() { aspect.clamp(0.25, 4.0) } else { 1.0 };
    let min_w = min_w_px.max(120) as f32;
    let mut max_w = max_w_px.max(min_w_px).max(120) as f32;
    if let Some((work_w, work_h)) = work_px {
        let ww = work_w.max(200) as f32;
        let wh = work_h.max(200) as f32;
        let screen_cap = (ww * 0.92).min(wh * 0.92 * aspect);
        max_w = max_w.min(screen_cap).max(min_w);
    }
    let w_in = if raw_w_px.is_finite() { raw_w_px } else { min_w };
    let nw = w_in.clamp(min_w, max_w).round() as i32;
    let nh = (nw as f32 / aspect).round().max(120.0) as i32;
    (nw, nh)
}

/// Returns `((min_w, min_h), (max_w, max_h))` in physical pixels for `WM_GETMINMAXINFO`.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(super) fn aspect_bounds_px(
    aspect: f32,
    min_w_px: i32,
    max_w_px: i32,
    work_px: Option<(i32, i32)>,
) -> ((i32, i32), (i32, i32)) {
    let min_sz = clamp_aspect_size_px(min_w_px as f32, aspect, min_w_px, max_w_px, work_px);
    let max_sz = clamp_aspect_size_px(max_w_px as f32, aspect, min_w_px, max_w_px, work_px);
    (min_sz, max_sz)
}

/// Validates a proposed `(cx, cy)` against the locked aspect ratio and bounds.
/// Returns `Some((nw, nh))` when the proposed size must be corrected.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
pub(super) fn resolve_aspect_windowpos_px(
    cx: i32,
    cy: i32,
    aspect: f32,
    min_w_px: i32,
    max_w_px: i32,
    work_px: Option<(i32, i32)>,
    last_valid_px: Option<(i32, i32)>,
) -> Option<(i32, i32)> {
    let (clamped_w, clamped_h) =
        clamp_aspect_size_px(cx as f32, aspect, min_w_px, max_w_px, work_px);
    if (cx - clamped_w).abs() <= 3 && (cy - clamped_h).abs() <= 3 {
        return None;
    }
    // If Windows collapses/stretches height while width stays near the last valid size
    // (e.g. releasing a portrait window pushed above the screen top), restore exact last size.
    if let Some((lw, lh)) = last_valid_px {
        let (valid_lw, valid_lh) =
            clamp_aspect_size_px(lw as f32, aspect, min_w_px, max_w_px, work_px);
        if (lw - valid_lw).abs() <= 3
            && (lh - valid_lh).abs() <= 3
            && (cx - lw).abs() <= 6
            && (cy - lh).abs() > 8
        {
            return Some((lw, lh));
        }
    }
    Some((clamped_w, clamped_h))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aspect_lock_rejects_off_top_height_collapse_and_preserves_width() {
        let aspect = 380.0_f32 / 650.0;
        let work = Some((1920, 1032));
        // Valid 469x801 portrait window passes without correction.
        assert_eq!(
            resolve_aspect_windowpos_px(469, 801, aspect, 320, 560, work, Some((469, 801))),
            None
        );
        // Windows collapsing height to 467x407 after releasing above screen top restores exact 469x801.
        assert_eq!(
            resolve_aspect_windowpos_px(467, 407, aspect, 320, 560, work, Some((469, 801))),
            Some((469, 801))
        );
        // Even without prior size memory, height collapse still recovers valid portrait aspect.
        let fixed = resolve_aspect_windowpos_px(467, 407, aspect, 320, 560, work, None)
            .expect("collapsed height must be corrected");
        assert_eq!(fixed.0, 467);
        assert!((fixed.1 - 799).abs() <= 1);
        // Min/max track bounds match 92% work-area cap.
        let ((min_w, min_h), (max_w, max_h)) = aspect_bounds_px(aspect, 320, 560, work);
        assert_eq!((min_w, min_h), (320, 547));
        assert!(max_w <= 560 && max_h <= (1032.0_f32 * 0.92).ceil() as i32);
    }

    #[test]
    fn aspect_clamp_rejects_nan_aspect() {
        let (w, h) = clamp_aspect_size_px(400.0, f32::NAN, 240, 1200, Some((1920, 1080)));
        assert!(w >= 120 && h >= 120, "got degenerate size ({w}, {h})");
    }
}

#[cfg(kani)]
mod kani_proofs {
    use super::*;

    #[kani::proof]
    fn prove_aspect_clamp_and_windowpos_non_collapse() {
        let raw_w: f32 = kani::any();
        let aspect: f32 = kani::any();
        let min_w: i32 = kani::any();
        let max_w: i32 = kani::any();
        kani::assume(min_w >= 120 && min_w <= 600);
        kani::assume(max_w >= min_w && max_w <= 2000);
        let (w, h) = clamp_aspect_size_px(raw_w, aspect, min_w, max_w, Some((1920, 1080)));
        assert!(w >= 120 && h >= 120);
        let _ = resolve_aspect_windowpos_px(w, h, aspect, min_w, max_w, Some((1920, 1080)), None);
    }
}
