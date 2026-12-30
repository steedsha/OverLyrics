//! Property tests converting OverLyrics historical bug classes (Families 1, 2, 3, 4, 6)
//! and core mathematical invariants into automated shrinking checks.

use std::collections::{BTreeMap, BTreeSet};

use oly_contracts::{PlaybackStatus, PlayerPacket};
use oly_core::config::{self, ConfigStore, DataRoot};
use oly_core::{
    LineWindow, MemoryInput, MemoryLifecycle, MemoryTier, STALL_NOPKT_MS, ScrollEngine, Spring,
    SpringParams, TextureCache, Timeline, TransportClock, pos_y_spring_policy,
};
use proptest::prelude::*;

fn sorted_windows_strategy() -> impl Strategy<Value = Vec<LineWindow>> {
    prop::collection::vec((0u32..12_000, 0u32..8_000), 0..24).prop_map(|pairs| {
        let mut cursor = 0.0_f64;
        pairs
            .into_iter()
            .map(|(gap, dur)| {
                cursor += gap as f64;
                let start = cursor;
                let end = start + dur as f64;
                LineWindow::new(start, end)
            })
            .collect()
    })
}

// =========================================================================
// Family 1: Clock & TransportClock (pause freeze, jitter, stall, offsets)
// =========================================================================

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn transport_paused_never_advances_and_resume_does_not_fast_forward(
        initial_pos in 1_000.0f64..120_000.0,
        pause_elapsed in 500.0f64..60_000.0,
        duration in 180_000.0f64..300_000.0,
    ) {
        let mut tc = TransportClock::new();
        let play_pkt = PlayerPacket {
            app: "AppleMusic".into(),
            status: Some(PlaybackStatus::Name("Playing".into())),
            position_ms: initial_pos,
            duration_ms: duration,
            rate: 1.0,
            ..PlayerPacket::default()
        };
        tc.feed(Some(&play_pkt), 10_000.0);
        let at_pause_start = tc.local_pos_at(10_500.0);

        let pause_pkt = PlayerPacket {
            status: Some(PlaybackStatus::Name("Paused".into())),
            position_ms: at_pause_start,
            ..play_pkt.clone()
        };
        tc.feed(Some(&pause_pkt), 10_500.0);
        let pos_during_pause = tc.local_pos_at(10_500.0 + pause_elapsed);
        prop_assert!(
            (pos_during_pause - at_pause_start).abs() < 1e-6,
            "paused playhead drifted: {pos_during_pause} vs {at_pause_start}"
        );

        // Resuming with the frozen position must not jump forward by pause_elapsed.
        let resume_pkt = PlayerPacket {
            status: Some(PlaybackStatus::Name("Playing".into())),
            position_ms: at_pause_start,
            ..play_pkt
        };
        tc.feed(Some(&resume_pkt), 10_500.0 + pause_elapsed);
        let pos_right_after_resume = tc.local_pos_at(10_500.0 + pause_elapsed);
        prop_assert!(
            (pos_right_after_resume - at_pause_start).abs() < 10.0,
            "resume fast-forwarded: {pos_right_after_resume} vs {at_pause_start}"
        );
    }

    #[test]
    fn transport_silent_playing_stalls_after_timeout(
        initial_pos in 1_000.0f64..60_000.0,
        extra_silence in 50.0f64..10_000.0,
    ) {
        let mut tc = TransportClock::new();
        let pkt = PlayerPacket {
            app: "Spotify".into(),
            status: Some(PlaybackStatus::Name("Playing".into())),
            position_ms: initial_pos,
            duration_ms: 240_000.0,
            rate: 1.0,
            ..PlayerPacket::default()
        };
        tc.feed(Some(&pkt), 1_000.0);
        let _ = tc.tick(1_016.0, Some(1_000.0));
        let tick = tc.tick(1_000.0 + STALL_NOPKT_MS + extra_silence, Some(1_016.0));
        prop_assert!(tick.stalled, "expected stall after silent window");
    }

    #[test]
    fn transport_offset_roundtrip_is_exact(
        pos in 0.0f64..600_000.0,
        song_off in -10_000.0f64..10_000.0,
    ) {
        let mut tc = TransportClock::new();
        tc.set_song_offset(song_off);
        let lyric = tc.to_lyric_time(pos);
        let back = tc.from_lyric_time(lyric);
        prop_assert!((back - pos).abs() < 1e-6);
    }
}

// =========================================================================
// Family 2: Timeline invariants (playing ⊆ highlighted, interlude, NaN)
// =========================================================================

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn timeline_core_invariants_hold_under_arbitrary_play_seek_and_nan(
        bounds in sorted_windows_strategy(),
        steps in prop::collection::vec((prop::option::of(-5_000.0f64..200_000.0), any::<bool>()), 1..60),
    ) {
        let mut tl = Timeline::new(bounds.clone());
        for (maybe_t, force_seek) in steps {
            let t = maybe_t.unwrap_or(f64::NAN);
            let _diff = tl.sync(t, force_seek);
            let snap = tl.snapshot();

            // current_ms must never become NaN.
            prop_assert!(snap.current_ms.is_finite(), "current_ms became non-finite");

            // Invariant: playing ⊆ highlighted
            let hl: BTreeSet<usize> = snap.highlighted.iter().copied().collect();
            for &p in &snap.playing {
                prop_assert!(p < bounds.len(), "playing index out of range");
                prop_assert!(hl.contains(&p), "playing row {p} missing from highlighted");
                if t.is_finite() {
                    prop_assert!(
                        bounds[p].start_ms <= snap.current_ms && snap.current_ms < bounds[p].end_ms,
                        "playing row {p} does not contain current_ms"
                    );
                }
            }

            // Invariant: focus_on_interlude ⇒ highlighted.is_empty() && active_interlude.is_some()
            if snap.focus_on_interlude {
                prop_assert!(snap.highlighted.is_empty());
                prop_assert!(snap.active_interlude.is_some());
            }

            // Invariant: end of song clears highlights
            if snap.is_end_of_song {
                prop_assert!(snap.highlighted.is_empty());
            }
        }

        // After any NaN injection, normal forward playback/seek still works.
        tl.sync(f64::NAN, false);
        if let Some(first) = bounds.iter().enumerate().find(|(_, b)| b.end_ms > b.start_ms) {
            let mid = (first.1.start_ms + first.1.end_ms) * 0.5;
            tl.sync(mid, true);
            prop_assert!(tl.is_playing(first.0));
        }
    }
}

// =========================================================================
// Family 3: Spring physics (convergence, finite-diff parity, NaN/degenerate)
// =========================================================================

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn spring_converges_and_never_produces_nan(
        from in -5_000.0f64..5_000.0,
        to in -5_000.0f64..5_000.0,
        stiffness in 20.0f64..400.0,
        damping in 4.0f64..60.0,
        soft in any::<bool>(),
    ) {
        let mut s = Spring::new(from);
        s.update_params(SpringParams { stiffness, damping, mass: 1.0, soft });
        s.set_target_position(to);
        for _ in 0..600 {
            s.update(1.0 / 60.0);
            prop_assert!(s.position().is_finite(), "spring position became non-finite");
        }
        prop_assert!(
            (s.position() - to).abs() < 1.0,
            "spring failed to converge after 10s: pos={}, to={}",
            s.position(),
            to
        );
    }

    #[test]
    fn spring_survives_nan_and_degenerate_parameters(
        from in prop::num::f64::ANY,
        to in prop::num::f64::ANY,
        stiffness in prop::num::f64::ANY,
        damping in prop::num::f64::ANY,
        mass in prop::num::f64::ANY,
        dt in prop::num::f64::ANY,
        interval in prop::option::of(prop::num::f64::ANY),
    ) {
        let policy = pos_y_spring_policy(false, false, interval, false);
        prop_assert!(policy.stiffness.is_finite() && policy.stiffness > 0.0);
        prop_assert!(policy.damping.is_finite() && policy.damping >= 0.0);

        let mut s = Spring::new(from);
        s.update_params(SpringParams { stiffness, damping, mass, soft: false });
        s.set_target_position(to);
        s.update(dt);
        prop_assert!(s.position().is_finite(), "non-finite spring position under adversarial inputs");
    }

    #[test]
    fn scroll_engine_inertia_always_stops_and_stays_bounded(
        min_off in -2_000.0f64..0.0,
        max_off in 0.0f64..2_000.0,
        wheel_deltas in prop::collection::vec(-300.0f64..300.0, 1..20),
    ) {
        let mut engine = ScrollEngine::new();
        engine.update_boundary(min_off, max_off);
        let mut now = 0.0;
        for d in wheel_deltas {
            now += 16.0;
            engine.wheel(d, true, now);
            prop_assert!(engine.offset().is_finite());
            prop_assert!(engine.offset() >= min_off - 1e-6 && engine.offset() <= max_off + 1e-6);
        }
        for _ in 0..400 {
            now += 16.0;
            engine.tick(now);
        }
        prop_assert!(!engine.has_inertia());
    }
}

// =========================================================================
// Family 4: Config clamping, merge, and monotonic revision
// =========================================================================

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn config_store_revision_strictly_monotonic_and_clamped(
        font_scale_q in -100i32..1000,
        corner_radius_q in -500i32..5000,
        line_gap_q in -1000i32..5000,
    ) {
        use std::sync::atomic::{AtomicU64, Ordering};
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let font_scale = font_scale_q as f64 * 0.25;
        let corner_radius = corner_radius_q as f64 * 0.25;
        let line_gap = line_gap_q as f64 * 0.25;
        let unique = format!(
            "oly-prop-cfg-{}-{}",
            std::process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        );
        let dir = std::env::temp_dir().join(unique);
        let _ = std::fs::remove_dir_all(&dir);
        let root = DataRoot::new(dir.clone());
        let store = ConfigStore::load(&root).expect("load temp config store");
        let r0 = store.revision();
        let patched = store
            .patch(serde_json::json!({
                "display": {
                    "fontScale": font_scale,
                    "cornerRadius": corner_radius,
                    "lineGap": line_gap
                }
            }))
            .expect("patch config");
        let r1 = store.revision();
        prop_assert!(r1 > r0, "revision must strictly increase after patch");
        prop_assert_eq!(store.get(), patched.clone());

        // Reloading from disk must roundtrip cleanly.
        let reloaded = ConfigStore::load(&root).expect("reload config");
        prop_assert_eq!(reloaded.get(), patched);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn config_merge_never_loses_unrelated_default_keys(
        val in -1000i64..1000,
    ) {
        let mut base = config::default_config();
        config::merge(&mut base, serde_json::json!({ "customExtraKey": val }));
        prop_assert!(base.get("display").is_some());
        prop_assert!(base.get("lyrics").is_some());
        prop_assert_eq!(base.get("customExtraKey").and_then(|v| v.as_i64()), Some(val));
    }
}

// =========================================================================
// Family 6: TextureCache LRU & byte conservation state machine
// =========================================================================

#[derive(Clone, Debug)]
enum CacheOp {
    Insert(u64, u64),
    Touch(u64),
    Pin(u64),
    Unpin(u64),
    Remove(u64),
}

fn cache_op_strategy() -> impl Strategy<Value = CacheOp> {
    prop_oneof![
        (0u64..24, 1u64..120).prop_map(|(k, b)| CacheOp::Insert(k, b)),
        (0u64..24).prop_map(CacheOp::Touch),
        (0u64..24).prop_map(CacheOp::Pin),
        (0u64..24).prop_map(CacheOp::Unpin),
        (0u64..24).prop_map(CacheOp::Remove),
    ]
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    #[test]
    fn texture_cache_preserves_byte_and_item_conservation(
        max_items in 1usize..12,
        max_bytes in 64u64..512,
        ops in prop::collection::vec(cache_op_strategy(), 1..80),
    ) {
        let mut cache = TextureCache::new(max_items, max_bytes);
        let mut model: BTreeMap<u64, (u64, u32)> = BTreeMap::new();

        for op in ops {
            match op {
                CacheOp::Insert(k, b) => {
                    let ok = cache.insert(k, b);
                    if b > max_bytes {
                        prop_assert!(!ok, "oversized entry must be refused");
                        model.remove(&k);
                    } else {
                        prop_assert!(ok);
                        model.insert(k, (b, 0));
                        // Reconcile evicted keys from model.
                        model.retain(|mk, _| cache.contains(*mk));
                    }
                }
                CacheOp::Touch(k) => {
                    let got = cache.touch(k);
                    prop_assert_eq!(got, model.get(&k).map(|(b, _)| *b));
                }
                CacheOp::Pin(k) => {
                    let ok = cache.pin(k);
                    prop_assert_eq!(ok, model.contains_key(&k));
                    if let Some((_, pins)) = model.get_mut(&k) {
                        *pins += 1;
                    }
                }
                CacheOp::Unpin(k) => {
                    let ok = cache.unpin(k);
                    prop_assert_eq!(ok, model.contains_key(&k));
                    if let Some((_, pins)) = model.get_mut(&k) {
                        *pins = pins.saturating_sub(1);
                    }
                }
                CacheOp::Remove(k) => {
                    let got = cache.remove(k);
                    prop_assert_eq!(got, model.remove(&k).map(|(b, _)| b));
                }
            }

            let stats = cache.stats();
            let expected_bytes: u64 = model.values().map(|(b, _)| *b).sum();
            prop_assert_eq!(cache.len(), model.len());
            prop_assert_eq!(stats.items, model.len());
            prop_assert_eq!(cache.used_bytes(), expected_bytes);
            prop_assert_eq!(stats.bytes, expected_bytes);

            let any_pinned = model.values().any(|(_, p)| *p > 0);
            if !any_pinned {
                // `unpin` leaves eviction to the next `insert` or explicit `evict_to_budget`.
                cache.evict_to_budget();
                model.retain(|mk, _| cache.contains(*mk));
                let after_bytes: u64 = model.values().map(|(b, _)| *b).sum();
                prop_assert!(!cache.is_over_budget());
                prop_assert!(cache.len() <= max_items);
                prop_assert!(cache.used_bytes() <= max_bytes);
                prop_assert_eq!(cache.used_bytes(), after_bytes);
            }
        }
    }
}

// =========================================================================
// Family 7 (Round-2): MemoryLifecycle hysteresis, exclusivity, clock faults
// =========================================================================

proptest! {
    #![proptest_config(ProptestConfig::with_cases(256))]

    #[test]
    fn memory_lifecycle_exclusivity_and_no_zero_wakeup(
        steps in prop::collection::vec(
            (
                0.0f64..25_000.0,
                any::<bool>(),
                any::<bool>(),
                any::<bool>(),
                any::<bool>(),
                any::<bool>(),
            ),
            1..80,
        ),
    ) {
        let mut lc = MemoryLifecycle::new();
        let mut now = 0.0;
        let mut entered_soft = false;
        let mut entered_deep = false;
        let mut entered_hidden = false;
        let mut suspended = false;
        let mut trimmed = false;
        for (dt, visible, playing, has_track, interacting, occluded) in steps {
            now += dt;
            let a = lc.step(
                now,
                MemoryInput {
                    visible,
                    playing,
                    has_track,
                    interacting,
                    wallpaper_occluded: occluded,
                },
            );
            // next_wakeup_ms must never be Some(0) (busy-loop guard).
            prop_assert_ne!(a.next_wakeup_ms, Some(0));
            // woke_up and any cold-tier entry must be mutually exclusive.
            let any_enter = a.enter_soft_idle || a.enter_deep_idle || a.enter_hidden;
            prop_assert!(!(a.woke_up && any_enter), "woke_up coincided with cold entry: {a:?}");
            // Returned tier must match accessor.
            prop_assert_eq!(a.tier, lc.tier());

            if a.woke_up || a.tier == MemoryTier::Active {
                entered_soft = false;
                entered_deep = false;
                entered_hidden = false;
                suspended = false;
                trimmed = false;
            }
            if a.enter_soft_idle {
                prop_assert!(!entered_soft, "duplicate enter_soft_idle in same cold cycle");
                entered_soft = true;
            }
            if a.enter_deep_idle {
                prop_assert!(!entered_deep, "duplicate enter_deep_idle in same cold cycle");
                entered_deep = true;
            }
            if a.enter_hidden {
                prop_assert!(!entered_hidden, "duplicate enter_hidden in same cold cycle");
                entered_hidden = true;
            }
            if a.suspend_swap_chain {
                prop_assert!(!suspended, "duplicate suspend_swap_chain in same cold cycle");
                suspended = true;
            }
            if a.trim_working_set {
                prop_assert!(!trimmed, "duplicate trim_working_set in same cold cycle");
                trimmed = true;
            }
        }
    }

    #[test]
    fn memory_lifecycle_survives_nan_inf_and_backward_clocks(
        raw_ts in prop::collection::vec(prop::num::f64::ANY, 1..40),
    ) {
        let mut lc = MemoryLifecycle::new();
        for ts in raw_ts {
            let a = lc.step(
                ts,
                MemoryInput {
                    visible: false,
                    playing: false,
                    has_track: false,
                    interacting: false,
                    wallpaper_occluded: false,
                },
            );
            prop_assert_ne!(a.next_wakeup_ms, Some(0));
        }
    }
}
