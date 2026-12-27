//! Native drag exclusions and the legacy more-menu geometry.
use super::model::{Box4, Metrics};
pub const MORE_LABELS: [&str; 4] = ["歌词同步", "歌词版本", "封面状态", "设置"];
pub const MORE_MEDIA_LABEL: &str = "媒体";
pub fn more_size_slim(view_height: f32, row_count: usize) -> (f64, f64) {
    let rows = row_count.max(1) as f32;
    let divider_gap = if row_count > 1 { 6.0 } else { 0.0 };
    let base = 16.0 + rows * 38.0 + divider_gap;
    (248.0, base.min((view_height - 16.0).max(112.0)) as f64)
}
pub fn more_slim_row_rect(r: Box4, i: u8, count: usize) -> Box4 {
    let count = count.max(1);
    let top_y = 8.0_f32;
    let bot_pad = 8.0_f32;
    let divider_gap = if count > 1 && r.h >= 120.0 { 6.0 } else { 0.0 };
    let avail_h = (r.h - top_y - bot_pad - divider_gap).max(count as f32 * 20.0);
    let pitch = avail_h / count as f32;
    let extra = if divider_gap > 0.0 && (i as usize) + 1 == count {
        divider_gap
    } else {
        0.0
    };
    Box4::new(
        r.x + 8.0,
        r.y + top_y + i as f32 * pitch + extra,
        (r.w - 16.0).max(40.0),
        (pitch - 2.0).max(18.0),
    )
}
pub fn more_slim_sync_rect(r: Box4, plus: bool, count: usize) -> Box4 {
    let row = more_slim_row_rect(r, 0, count);
    let btn_h = (row.h - 10.0).clamp(18.0, 25.0);
    let btn_y = row.y + (row.h - btn_h) * 0.5;
    Box4::new(
        row.right() - if plus { 28.0 } else { 115.0 },
        btn_y,
        24.0,
        btn_h,
    )
}
fn subtract(r: Box4, b: Box4) -> Vec<Box4> {
    let l = r.x.max(b.x);
    let t = r.y.max(b.y);
    let right = r.right().min(b.right());
    let bottom = r.bottom().min(b.bottom());
    if l >= right || t >= bottom {
        return vec![r];
    }
    [
        Box4::new(r.x, r.y, r.w, t - r.y),
        Box4::new(r.x, bottom, r.w, r.bottom() - bottom),
        Box4::new(r.x, t, l - r.x, bottom - t),
        Box4::new(right, t, r.right() - right, bottom - t),
    ]
    .into_iter()
    .filter(|r| r.w > 1. && r.h > 1.)
    .collect()
}
pub fn drag_regions(m: &Metrics, obstacles: impl IntoIterator<Item = Box4>) -> Vec<Box4> {
    let mut regions = vec![Box4::new(0., 0., m.win_w, m.win_h)];
    for obstacle in std::iter::once(m.lyric_viewport).chain(obstacles) {
        regions = regions
            .into_iter()
            .flat_map(|r| subtract(r, obstacle))
            .collect();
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
    fn menu_sync_and_rows_have_distinct_hits_even_in_short_windows() {
        let size = more_size_slim(176., 3);
        let r = Box4::new(0., 0., size.0 as f32, size.1 as f32);
        assert!(more_slim_row_rect(r, 2, 3).bottom() <= r.bottom());
        assert!(more_slim_row_rect(r, 0, 3).bottom() < more_slim_row_rect(r, 1, 3).y);
        assert!(more_slim_sync_rect(r, false, 3).right() < more_slim_sync_rect(r, true, 3).x);
        let with_media = more_size_slim(800., 4);
        let mr = Box4::new(0., 0., with_media.0 as f32, with_media.1 as f32);
        assert!(more_slim_sync_rect(mr, false, 4).h <= 25.0);
        assert!(more_slim_row_rect(mr, 3, 4).bottom() <= mr.bottom() - 6.0);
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
