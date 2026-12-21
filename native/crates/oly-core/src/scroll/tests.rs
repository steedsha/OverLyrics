use super::*;

    #[test]
    fn the_spring_policy_is_slow_when_seeking_and_stiff_for_fast_songs() {
        let slow = pos_y_spring_policy(true, false, Some(100.0), false);
        assert_eq!(slow, SpringParams::new(SLOW_STIFFNESS, SLOW_DAMPING));

        let interlude = pos_y_spring_policy(false, true, Some(100.0), false);
        assert_eq!(interlude, slow);

        let ended = pos_y_spring_policy(false, false, Some(100.0), true);
        assert_eq!(ended, SpringParams::new(MEDIUM_STIFFNESS, MEDIUM_DAMPING));

        let fast = pos_y_spring_policy(false, false, Some(MIN_INTERVAL_MS), false);
        assert!((fast.stiffness - 220.0).abs() < 1e-9, "{}", fast.stiffness);
        assert!((fast.damping - 220.0_f64.sqrt() * DAMPING_MULTIPLIER).abs() < 1e-9);

        let slow_song = pos_y_spring_policy(false, false, Some(MAX_INTERVAL_MS), false);
        assert!((slow_song.stiffness - 170.0).abs() < 1e-9);

        // Interval unknown: the reference falls back to the slow pair rather
        // than guessing.
        assert_eq!(
            pos_y_spring_policy(false, false, None, false),
            SpringParams::new(SLOW_STIFFNESS, SLOW_DAMPING)
        );
    }

    #[test]
    fn the_spring_lands_on_target_and_reports_arrival() {
        let mut spring = Spring::new(0.0);
        spring.update_params(SpringParams::new(200.0, 26.0));
        spring.set_target_position(100.0);
        assert!(!spring.arrived());
        for _ in 0..600 {
            spring.update(1.0 / 240.0);
            if spring.arrived() {
                break;
            }
        }
        assert!(spring.arrived(), "spring never settled: {}", spring.position());
        assert_eq!(spring.position(), 100.0);
    }

    #[test]
    fn arrival_requires_low_acceleration_not_just_position() {
        // A critically damped spring leaving the origin has zero velocity but
        // maximum acceleration; the reference's `arrived` must not fire there.
        let mut spring = Spring::new(0.0);
        spring.update_params(SpringParams::new(170.0, 170.0_f64.sqrt() * 2.2));
        spring.set_target_position(50.0);
        spring.update(0.001);
        assert!(!spring.arrived());
    }

    #[test]
    fn a_delayed_target_starts_moving_after_the_delay() {
        let mut spring = Spring::new(0.0);
        spring.update_params(SpringParams::new(170.0, 40.0));
        spring.set_target_after(30.0, 0.5);
        spring.update(0.25);
        assert_eq!(spring.position(), 0.0);
        spring.update(0.3);
        // The reference samples the solver before it applies a due queue entry,
        // so the frame that releases the delay still paints the old position.
        assert_eq!(spring.position(), 0.0);
        spring.update(1.0 / 240.0);
        assert!(spring.position() > 0.0);
    }

    #[test]
    fn a_target_inside_the_deadband_does_not_restart_the_solver() {
        let mut spring = Spring::new(10.0);
        spring.update_params(SpringParams::new(200.0, 20.0));
        spring.set_target_position(10.000_5);
        spring.update(1.0 / 60.0);
        // Still at rest: the reference ignores sub-0.001 target changes.
        assert_eq!(spring.position(), 10.0);
    }

    #[test]
    fn the_engine_clamps_to_the_boundary_and_keeps_zero_reachable() {
        let mut engine = ScrollEngine::new();
        engine.update_boundary(-40.0, 900.0);
        assert_eq!(engine.offset(), 0.0);
        engine.scroll_by(-10_000.0);
        assert_eq!(engine.offset(), 900.0);
        engine.scroll_by(10_000.0);
        assert_eq!(engine.offset(), -40.0);

        // A short song reports max below zero; zero must remain reachable.
        engine.update_boundary(-40.0, -10.0);
        assert_eq!(engine.max_offset(), 0.0);
    }

    #[test]
    fn a_wheel_burst_is_one_gesture_and_ends_after_the_debounce() {
        let mut engine = ScrollEngine::new();
        engine.update_boundary(-100.0, 100.0);
        assert!(engine.wheel(10.0, true, 0.0), "first event starts the gesture");
        assert!(!engine.wheel(10.0, true, 50.0), "second event is the same gesture");
        assert!(engine.is_interacting());
        assert_eq!(engine.offset(), 20.0);
        assert!(!engine.can_resume_auto_align(150.0));
        engine.tick(200.0);
        assert!(!engine.is_interacting(), "debounce expired");
        assert!(!engine.can_resume_auto_align(200.0));
        assert!(engine.can_resume_auto_align(700.0));
        assert_eq!(engine.stats().wheel_events, 2);
    }

    #[test]
    fn line_mode_wheels_are_scaled() {
        let mut engine = ScrollEngine::new();
        engine.update_boundary(-1_000.0, 1_000.0);
        engine.wheel(3.0, false, 0.0);
        assert_eq!(engine.offset(), 3.0 * WHEEL_LINE_PX);
    }

    #[test]
    fn touch_ignores_taps_and_follows_a_drag_one_to_one() {
        let mut engine = ScrollEngine::new();
        engine.update_boundary(-500.0, 500.0);
        engine.touch_start(100.0, 100.0, 0.0);
        assert!(!engine.touch_move(104.0, 100.0, 16.0), "below intent threshold");
        assert_eq!(engine.offset(), 0.0);
        assert!(engine.touch_move(100.0, 130.0, 32.0), "horizontal intent still scrolls");
        assert!(engine.touch_move(80.0, 130.0, 48.0));
        assert_eq!(engine.offset(), 20.0);
    }

    #[test]
    fn a_flick_starts_inertia_that_decays_and_stops() {
        let mut engine = ScrollEngine::new();
        engine.update_boundary(-10_000.0, 10_000.0);
        engine.touch_start(500.0, 0.0, 0.0);
        engine.touch_move(400.0, 0.0, 16.0);
        engine.touch_move(300.0, 0.0, 32.0);
        // Two samples 100 px apart in 16 ms each: 6.25 px/ms.
        engine.touch_end(32.0);
        assert!(engine.has_inertia());
        let mut now = 32.0;
        let mut frames = 0;
        while engine.has_inertia() && frames < 1_000 {
            now += BASE_FRAME_DURATION_MS;
            engine.tick(now);
            frames += 1;
        }
        assert!(!engine.has_inertia());
        assert!(frames > 10, "inertia ended after {frames} frames");
        assert!(engine.offset() > 100.0);
        assert!(engine.stats().inertia_frames >= 10);
    }

    #[test]
    fn a_stalled_frame_does_not_teleport_the_content() {
        let mut engine = ScrollEngine::new();
        engine.update_boundary(-10_000.0, 10_000.0);
        engine.touch_start(500.0, 0.0, 0.0);
        engine.touch_move(400.0, 0.0, 16.0);
        engine.touch_move(300.0, 0.0, 32.0);
        engine.touch_end(32.0);
        let before = engine.offset();
        engine.tick(1_000.0); // 968 ms frame
        assert_eq!(engine.offset(), before, "a stalled frame must be dropped");
        assert!(engine.has_inertia(), "and inertia must continue");
    }

    #[test]
    fn the_scrollbar_shares_the_content_offset() {
        let mut engine = ScrollEngine::new();
        engine.update_boundary(-200.0, 800.0);
        assert_eq!(
            engine.metrics(),
            ScrollMetrics {
                has_overflow: true,
                p: 0.2,
                span: 1_000.0
            }
        );
        engine.scroll_by(-500.0);
        assert_eq!(engine.offset(), 500.0);
        assert!((engine.metrics().p - 0.7).abs() < 1e-12);
    }

    #[test]
    fn a_thumb_drag_moves_exactly_the_pixels_it_was_given() {
        let mut engine = ScrollEngine::new();
        engine.update_boundary(-100.0, 100.0);
        engine.scroll_by(37.5);
        assert_eq!(engine.offset(), -37.5);
        engine.scroll_by(-37.5);
        assert_eq!(engine.offset(), 0.0);
    }

    #[test]
    fn the_anchor_fraction_prefers_an_explicit_offset() {
        assert_eq!(align_fraction(Some(28.0), Some(1.5), Some(10.0)), Some(0.28));
        assert_eq!(align_fraction(Some(0.0), None, None), Some(0.05));
        assert_eq!(align_fraction(Some(200.0), None, None), Some(0.95));
        // No explicit offset: anchor rows are centres, so subtract half a row.
        assert_eq!(align_fraction(None, Some(1.5), Some(10.0)), Some(0.1));
        assert_eq!(align_fraction(None, None, Some(10.0)), Some(0.42));
        assert_eq!(align_fraction(None, Some(2.0), None), None);
    }

    #[test]
    fn the_bounds_match_the_reference_formula() {
        let frame = LayoutFrame {
            focal_top: 1_000.0,
            target_height: 100.0,
            total_height: 4_000.0,
            interlude_height: 0.0,
            container_height: 800.0,
            align_position: 0.28,
            align_anchor: AlignAnchor::Top,
        };
        let bounds = ScrollBounds::compute(&frame);
        assert_eq!(bounds.min, -1_000.0);
        // base = -1000 + 800*0.28 - 0 = -776; max = -776 + 4000 - 400 = 2824
        assert!((bounds.max - 2824.0).abs() < 1e-9);
    }

    #[test]
    fn an_empty_layout_has_no_bounds() {
        let frame = LayoutFrame {
            focal_top: 0.0,
            target_height: 0.0,
            total_height: 0.0,
            interlude_height: 0.0,
            container_height: 800.0,
            align_position: 0.28,
            align_anchor: AlignAnchor::Top,
        };
        assert_eq!(
            ScrollBounds::compute(&frame),
            ScrollBounds {
                min: 0.0,
                max: 0.0,
                resting: 0.0
            }
        );
    }

    #[test]
    fn the_return_eases_to_zero_and_compensates_a_advanced_row() {
        let mut ret = ScrollReturn::new(200.0, 0.0, 0.0);
        assert!(!ret.update(300.0, 0.0));
        assert!(ret.offset < 200.0 && ret.offset > 0.0);
        assert!(ret.update(600.0, 0.0), "600 ms completes the return");
        assert_eq!(ret.offset, 0.0);

        // The playing row moved up by 50 px mid-return: the distance is
        // re-measured from the new baseline, so the row does not land at the
        // position it used to occupy.
        let mut ret = ScrollReturn::new(200.0, 0.0, 0.0);
        ret.update(300.0, 50.0);
        assert!((ret.from - 250.0).abs() < 1e-9, "from = {}", ret.from);
        assert!(ret.baseline >= 50.0);
    }

    #[test]
    fn browsing_suspends_the_idle_timeout_while_a_thumb_is_held() {
        let mut browsing = Browsing::default();
        browsing.set_interaction_active(true, 0.0);
        assert!(browsing.is_active());
        assert_eq!(browsing.idle_deadline(), None);
        assert!(!browsing.expire(10_000.0), "a held thumb never expires");

        browsing.set_interaction_active(false, 10_000.0);
        assert_eq!(browsing.idle_deadline(), Some(14_000.0));
        assert!(!browsing.expire(13_999.0));
        assert!(browsing.expire(14_000.0));
    }

    #[test]
    fn settled_rows_snap_to_the_device_grid_but_moving_ones_do_not() {
        assert_eq!(snap_settled(10.4, 1.0), 10.0);
        assert_eq!(snap_settled(10.6, 1.0), 11.0);
        // At 1.5x a device pixel is 2/3 of a logical pixel.
        // 10.4 logical px at 1.5x is 15.6 device px, which rounds to 16.
        assert!((snap_settled(10.4, 1.5) - 10.666_666_667).abs() < 1e-6);
        assert_eq!(snap_settled(10.4, 0.0), 10.4, "bad scale must not divide");
    }

    #[test]
    fn identity_scale_is_omitted_and_ninety_seven_percent_is_kept() {
        assert_eq!(line_scale(true, true, true), None);
        assert_eq!(line_scale(false, false, true), None);
        assert_eq!(line_scale(false, true, false), None);
        assert_eq!(line_scale(false, true, true), Some(0.97));
        assert_eq!(harmony_scale(false, true), Some(0.75));
        assert_eq!(harmony_scale(true, true), None);
    }

    #[test]
    fn virtualization_keeps_the_buffer_and_never_trims_a_long_row() {
        // 100 rows of 50 px. At offset 0 the viewport shows 0..800 plus 40% of
        // the container of motion buffer on each side.
        let tops: Vec<f64> = (0..100).map(|i| i as f64 * 50.0).collect();
        let heights = vec![50.0; 100];
        let range = VisibleRange::compute(&tops, &heights, 0.0, 800.0, 240.0);
        assert_eq!(range.first, 0);
        // 800 + 240 + 320 = 1360 px of bottom buffer -> row 27 (1350..1400)
        assert_eq!(range.last, 27);
        assert_eq!(range.len(), 28);

        // A 2 000 px row that starts far above the viewport is still visible.
        let mut tall = vec![50.0; 100];
        tall[0] = 2_000.0;
        let tops: Vec<f64> = std::iter::once(0.0)
            .chain((1..100).map(|i| 2_000.0 + (i as f64 - 1.0) * 50.0))
            .collect();
        let range = VisibleRange::compute(&tops, &tall, 0.0, 800.0, 240.0);
        assert_eq!(range.first, 0, "the tall row must stay drawn");
    }

    #[test]
    fn virtualization_centres_on_the_nearest_row_when_nothing_intersects() {
        let tops = vec![0.0, 100.0, 200.0];
        let heights = vec![50.0, 50.0, 50.0];
        // Scrolled far above the first row: anchor to the first one.
        let range = VisibleRange::compute(&tops, &heights, -5_000.0, 800.0, 0.0);
        assert_eq!(range.first, 0);
        assert_eq!(range.last, 0);
        // ...and far past the last row: anchor to the last one. A sign error
        // here is invisible in the middle of a song and wrong at both ends.
        let range = VisibleRange::compute(&tops, &heights, 5_000.0, 800.0, 0.0);
        assert_eq!(range.first, 2);
        assert_eq!(range.last, 2);
    }

    #[test]
    fn an_old_geometry_generation_is_rejected() {
        let first = GeometryGeneration::default();
        let second = first.next();
        assert!(second.accepts(second));
        assert!(!second.accepts(first), "a stale measurement must not paint");
        assert_eq!(first.next(), second);
    }

    #[test]
    fn a_reset_clears_inertia_and_returns_to_the_target() {
        let mut engine = ScrollEngine::new();
        engine.update_boundary(-100.0, 100.0);
        engine.touch_start(100.0, 0.0, 0.0);
        engine.touch_move(0.0, 0.0, 16.0);
        engine.touch_end(16.0);
        assert!(engine.has_inertia());
        engine.reset(0.0);
        assert!(!engine.has_inertia());
        assert_eq!(engine.offset(), 0.0);
        assert!(!engine.is_interacting());
    }
