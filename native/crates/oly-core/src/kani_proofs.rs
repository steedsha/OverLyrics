//! Bounded model-checking proofs (`cargo kani -p oly-core`) for core
//! panic-freedom, finiteness, set containment, and cache accounting invariants.

use crate::cache::TextureCache;
use crate::memory::{MemoryInput, MemoryLifecycle, MemoryTier};
use crate::paths::paths_overlap;
use crate::scroll::{Spring, SpringParams};
use crate::timeline::{LineWindow, Timeline};
use std::path::Path;

#[kani::proof]
#[kani::unwind(6)]
fn prove_timeline_set_and_nan_invariants() {
    let s0: f64 = kani::any();
    let e0: f64 = kani::any();
    let s1: f64 = kani::any();
    let e1: f64 = kani::any();
    let windows = vec![
        LineWindow {
            start_ms: s0,
            end_ms: e0,
            is_bg: false,
            text: String::new(),
        },
        LineWindow {
            start_ms: s1,
            end_ms: e1,
            is_bg: false,
            text: String::new(),
        },
    ];
    let mut tl = Timeline::new(windows);

    let t1: f64 = kani::any();
    let diff1 = tl.sync(t1, false);
    for idx in &diff1.snapshot.playing {
        assert!(diff1.snapshot.highlighted.contains(idx));
    }
    if diff1.snapshot.focus_on_interlude {
        assert!(diff1.snapshot.highlighted.is_empty());
    }

    // Even if `t1` was NaN/Inf, a subsequent valid finite timestamp must never
    // freeze or poison the timeline snapshot.
    let t2: f64 = kani::any();
    kani::assume(t2.is_finite() && t2 >= 0.0 && t2 <= 600_000.0);
    let diff2 = tl.sync(t2, false);
    assert!(diff2.snapshot.current_ms.is_finite());
    for idx in &diff2.snapshot.playing {
        assert!(diff2.snapshot.highlighted.contains(idx));
    }
}

#[kani::proof]
#[kani::unwind(8)]
fn prove_texture_cache_byte_conservation_and_bounds() {
    let max_items: usize = kani::any();
    let max_bytes: u64 = kani::any();
    kani::assume(max_items >= 1 && max_items <= 4);
    kani::assume(max_bytes >= 64 && max_bytes <= 1024);

    let mut cache = TextureCache::new(max_items, max_bytes);
    let mut pinned_keys = [0u32; 4];
    for _ in 0..4 {
        let op: u8 = kani::any();
        let k: u64 = kani::any();
        kani::assume(k < 4);
        let ki = k as usize;
        match op % 5 {
            0 => {
                let bytes: u64 = kani::any();
                kani::assume(bytes <= 512);
                let inserted = cache.insert(k, bytes);
                if inserted {
                    pinned_keys[ki] = 0;
                }
            }
            1 => {
                let _ = cache.touch(k);
            }
            2 => {
                if cache.pin(k) {
                    pinned_keys[ki] = pinned_keys[ki].saturating_add(1);
                }
            }
            3 => {
                if cache.unpin(k) {
                    pinned_keys[ki] = pinned_keys[ki].saturating_sub(1);
                }
                cache.evict_to_budget();
            }
            _ => {
                if cache.remove(k).is_some() {
                    pinned_keys[ki] = 0;
                }
            }
        }
        let stats = cache.stats();
        assert_eq!(cache.len(), stats.items);
        assert_eq!(cache.used_bytes(), stats.bytes);
        let any_pinned = pinned_keys.iter().any(|&p| p > 0);
        if !any_pinned {
            assert!(!cache.is_over_budget());
        }
    }
}

#[kani::proof]
#[kani::unwind(4)]
fn prove_spring_always_finite() {
    let from: f64 = kani::any();
    let to: f64 = kani::any();
    let stiffness: f64 = kani::any();
    let damping: f64 = kani::any();
    let mass: f64 = kani::any();
    let dt: f64 = kani::any();

    let mut spring = Spring::new(from);
    spring.update_params(SpringParams {
        mass,
        stiffness,
        damping,
        soft: kani::any(),
    });
    spring.set_target_position(to);
    spring.update(dt);

    assert!(spring.position().is_finite());
    assert!(spring.velocity().is_finite());
}

#[kani::proof]
#[kani::unwind(4)]
fn prove_texture_cache_overflow_refusal_preserves_accounting() {
    let mut cache = TextureCache::new(0, 0);
    let b1: u64 = kani::any();
    let b2: u64 = kani::any();
    assert!(cache.insert(1, b1));
    let before = cache.used_bytes();
    let ok = cache.insert(2, b2);
    if b1.checked_add(b2).is_none() {
        assert!(!ok);
        assert_eq!(cache.used_bytes(), before);
        assert_eq!(cache.len(), 1);
    } else {
        assert!(ok);
        assert_eq!(cache.used_bytes(), b1 + b2);
        assert_eq!(cache.len(), 2);
    }
}

#[kani::proof]
#[kani::unwind(6)]
fn prove_memory_lifecycle_hysteresis_and_exclusivity() {
    let mut lc = MemoryLifecycle::new();
    let mut now = 0.0_f64;
    let mut entered_soft = false;
    let mut entered_deep = false;
    let mut entered_hidden = false;
    for _ in 0..4 {
        let dt: f64 = kani::any();
        kani::assume(dt.is_finite() && dt >= 0.0 && dt <= 25_000.0);
        now += dt;
        let a = lc.step(
            now,
            MemoryInput {
                visible: kani::any(),
                playing: kani::any(),
                has_track: kani::any(),
                interacting: kani::any(),
                wallpaper_occluded: kani::any(),
            },
        );
        assert_ne!(a.next_wakeup_ms, Some(0));
        assert_eq!(a.tier, lc.tier());
        let any_enter = a.enter_soft_idle || a.enter_deep_idle || a.enter_hidden;
        assert!(!(a.woke_up && any_enter));
        if a.woke_up || a.tier == MemoryTier::Active {
            entered_soft = false;
            entered_deep = false;
            entered_hidden = false;
        }
        if a.enter_soft_idle {
            assert!(!entered_soft);
            entered_soft = true;
        }
        if a.enter_deep_idle {
            assert!(!entered_deep);
            entered_deep = true;
        }
        if a.enter_hidden {
            assert!(!entered_hidden);
            entered_hidden = true;
        }
    }
}

#[kani::proof]
#[kani::unwind(4)]
fn prove_memory_lifecycle_clock_fault_immunity() {
    let mut lc = MemoryLifecycle::new();
    let input = MemoryInput {
        visible: false,
        playing: false,
        has_track: false,
        interacting: false,
        wallpaper_occluded: false,
    };
    let t1: f64 = kani::any();
    let t2: f64 = kani::any();
    let a1 = lc.step(t1, input);
    let a2 = lc.step(t2, input);
    assert_ne!(a1.next_wakeup_ms, Some(0));
    assert_ne!(a2.next_wakeup_ms, Some(0));
    assert_eq!(a2.tier, lc.tier());
}

#[kani::proof]
fn prove_paths_overlap_safety() {
    let root = Path::new(r"D:\OverLyricsData");
    let child = Path::new(r"\\?\D:\OverLyricsData\cache");
    let sibling = Path::new(r"D:\OverLyricsData2");
    assert!(paths_overlap(root, root));
    assert!(paths_overlap(root, child));
    assert!(paths_overlap(child, root));
    assert!(!paths_overlap(root, sibling));
}
