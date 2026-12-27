//! Native drag exclusions and picker capacity helpers.
use super::model::{Box4, Metrics};
#[inline]
fn subtract_into(r: Box4, b: Box4, out: &mut Vec<Box4>) {
    let l = r.x.max(b.x);
    let t = r.y.max(b.y);
    let right = r.right().min(b.right());
    let bottom = r.bottom().min(b.bottom());
    if l >= right || t >= bottom {
        out.push(r);
        return;
    }
    let candidates = [
        Box4::new(r.x, r.y, r.w, t - r.y),
        Box4::new(r.x, bottom, r.w, r.bottom() - bottom),
        Box4::new(r.x, t, l - r.x, bottom - t),
        Box4::new(right, t, r.right() - right, bottom - t),
    ];
    for c in candidates {
        if c.w > 1.0 && c.h > 1.0 {
            out.push(c);
        }
    }
}

pub fn drag_regions(m: &Metrics, obstacles: impl IntoIterator<Item = Box4>) -> Vec<Box4> {
    if !m.win_w.is_finite() || !m.win_h.is_finite() || m.win_w <= 1.0 || m.win_h <= 1.0 {
        return Vec::new();
    }
    let mut regions = Vec::with_capacity(32);
    let mut next = Vec::with_capacity(32);
    regions.push(Box4::new(0., 0., m.win_w, m.win_h));
    for obstacle in std::iter::once(m.lyric_viewport).chain(obstacles) {
        if !obstacle.x.is_finite()
            || !obstacle.y.is_finite()
            || !obstacle.w.is_finite()
            || !obstacle.h.is_finite()
            || obstacle.w <= 0.0
            || obstacle.h <= 0.0
            || obstacle.right() <= 0.0
            || obstacle.bottom() <= 0.0
            || obstacle.x >= m.win_w
            || obstacle.y >= m.win_h
        {
            continue;
        }
        next.clear();
        for &r in &regions {
            subtract_into(r, obstacle, &mut next);
        }
        std::mem::swap(&mut regions, &mut next);
        if regions.is_empty() {
            break;
        }
    }
    regions
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn native_drag_preserves_controls_lyrics_and_popup_input() {
        let m =
            super::super::model::metrics(1272., 843., (1920., 1080.), false, &Default::default());
        let button = Box4::new(250., 660., 56., 56.);
        let popup = Box4::new(210., 450., 252., 192.);
        let rs = drag_regions(&m, [button, popup]);
        assert!(rs.iter().any(|r| r.contains(600., 20.)));
        assert!(rs.iter().any(|r| r.contains(m.cover.centre().0, m.cover.centre().1)));
        for (x, y) in [
            (280., 680.),
            (220., 460.),
            m.lyrics.centre(),
        ] {
            assert!(!rs.iter().any(|r| r.contains(x, y)));
        }
    }

    #[test]
    fn drag_regions_ignores_non_finite_obstacles_and_degenerate_windows() {
        let mut m =
            super::super::model::metrics(400., 600., (1920., 1080.), false, &Default::default());
        m.lyric_viewport = Box4::default();
        let nan_obs = Box4::new(f32::NAN, 10.0, 50.0, 50.0);
        let rs = drag_regions(&m, [nan_obs]);
        assert_eq!(rs.len(), 1);
        assert!(rs[0].x.is_finite() && rs[0].w == 400.0 && rs[0].h == 600.0);
        m.win_w = f32::NAN;
        assert!(drag_regions(&m, []).is_empty());
    }
}

pub fn picker_capacity(panel_height:f64)->usize {(((panel_height-16.)/64.).floor() as usize).clamp(1,4)}
#[cfg(test)] mod picker_tests {
 #[test]fn short_mini_list_can_reach_its_last_candidate(){let visible=super::picker_capacity(160.);assert_eq!(visible,2);let total=4usize;let last_start=total.saturating_sub(visible);assert_eq!(last_start+visible,total);assert_eq!(super::picker_capacity(272.),4);}
}

#[cfg(test)]
mod invariant_proptests {
    use super::*;
    use proptest::prelude::*;

    fn box4_in(max_w: f32, max_h: f32) -> impl Strategy<Value = Box4> {
        (0.0f32..=max_w, 0.0f32..=max_h, 0.0f32..=max_w, 0.0f32..=max_h)
            .prop_map(|(x, y, w, h)| Box4::new(x, y, w, h))
    }

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(128))]

        #[test]
        fn drag_regions_stay_within_window_and_disjoint_from_all_obstacles(
            win_w in 64.0f32..=2560.0,
            win_h in 64.0f32..=1440.0,
            viewport in box4_in(2560.0, 1440.0),
            obstacles in prop::collection::vec(box4_in(2560.0, 1440.0), 0..8),
        ) {
            let mut m = super::super::model::metrics(win_w, win_h, (1920., 1080.), false, &Default::default());
            m.win_w = win_w;
            m.win_h = win_h;
            m.lyric_viewport = viewport;
            let rs = drag_regions(&m, obstacles.iter().copied());
            for r in &rs {
                prop_assert!(r.w > 1.0 && r.h > 1.0);
                prop_assert!(r.x >= -0.01 && r.y >= -0.01);
                prop_assert!(r.right() <= win_w + 0.01 && r.bottom() <= win_h + 0.01);
                for obs in std::iter::once(viewport).chain(obstacles.iter().copied()) {
                    if obs.w <= 0.0 || obs.h <= 0.0 {
                        continue;
                    }
                    let ox = r.right().min(obs.right()) - r.x.max(obs.x);
                    let oy = r.bottom().min(obs.bottom()) - r.y.max(obs.y);
                    prop_assert!(ox <= 0.01 || oy <= 0.01, "overlap ({ox}, {oy}) between {r:?} and {obs:?}");
                }
            }
        }
    }
}
