use super::*;
use crate::lyrics::{AmllWord, LyricLine, Word};

    fn sample_doc() -> LyricDoc {
        LyricDoc {
            title: "Sample".into(),
            artist: "Artist".into(),
            duet: true,
            lines: vec![
                LyricLine {
                    start: Some(0),
                    end: Some(3000),
                    text: "I love you".into(),
                    trans: "我爱你".into(),
                    words: vec![
                        Word { start: Some(0), end: Some(800), text: "I ".into() },
                        Word { start: Some(800), end: Some(1800), text: "love ".into() },
                        Word { start: Some(1800), end: Some(3000), text: "you".into() },
                    ],
                    ..Default::default()
                },
                LyricLine {
                    start: Some(2600),
                    end: Some(5500),
                    text: "It's ruining my life".into(),
                    trans: "这毁了我的生活".into(),
                    singer: Some("v2".into()),
                    words: vec![
                        Word { start: Some(2600), end: Some(3500), text: "It's ".into() },
                        Word { start: Some(3500), end: Some(4500), text: "ruining ".into() },
                        Word { start: Some(4500), end: Some(5500), text: "my life".into() },
                    ],
                    ..Default::default()
                },
                LyricLine {
                    start: Some(6000),
                    end: Some(9000),
                    text: "I touched you for only a fortnight".into(),
                    trans: "我轻触你才不过两周".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        }
    }

    #[test]
    fn overlapping_duet_rows_stay_clear_while_distant_rows_blur_continuously() {
        let motion = MotionConfig {
            enable_blur: true,
            ..MotionConfig::default()
        };
        let mut stage = LyricStage::new(LyricStyle::default(), motion);
        stage.load_doc(&sample_doc());

        // Jump into the overlap between row 0 (0..3000) and row 1 (2600..5500).
        let frame = stage.step(
            FrameInput {
                playhead_ms: 2800.0,
                wall_ms: 2800.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1280.0,
                viewport_h: 720.0,
                force_seek: true,
            },
            None,
        );

        assert_eq!(frame.rows.len(), 3);
        assert!(frame.rows[0].is_active, "row 0 still active in overlap");
        assert!(frame.rows[1].is_active, "row 1 already active in overlap");
        assert_eq!(frame.rows[0].blur_px, 0.0);
        assert_eq!(frame.rows[1].blur_px, 0.0);
        assert!(frame.rows[2].blur_px > 0.0, "upcoming non-active row blurs");
        assert!(frame.rows[0].words[2].fill_progress > 0.5);
    }

    #[test]
    fn paused_settled_stage_reports_idle() {
        let mut stage = LyricStage::new(LyricStyle::default(), MotionConfig::default());
        stage.load_doc(&sample_doc());
        let frame = stage.step(
            FrameInput {
                playhead_ms: 0.0,
                wall_ms: 100.0,
                dt_ms: 16.0,
                is_playing: false,
                viewport_w: 1280.0,
                viewport_h: 720.0,
                force_seek: true,
            },
            None,
        );
        assert!(!frame.is_animating);
    }

    #[test]
    fn staggered_wave_delay_survives_subsequent_frames() {
        let doc = LyricDoc {
            title: "Wave".into(),
            lines: (0..6)
                .map(|i| LyricLine {
                    start: Some(i * 2500),
                    end: Some((i + 1) * 2500 - 100),
                    text: format!("Line {i}"),
                    ..Default::default()
                })
                .collect(),
            ..Default::default()
        };
        let mut stage = LyricStage::new(LyricStyle::default(), MotionConfig::default());
        stage.load_doc(&doc);

        // Settle at row 0.
        let init = stage.step(
            FrameInput {
                playhead_ms: 100.0,
                wall_ms: 100.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1120.0,
                viewport_h: 720.0,
                force_seek: true,
            },
            None,
        );
        let y1_before = init.rows[1].y;
        let y5_before = init.rows[5].y;

        // Advance smoothly across boundary into row 1 (playhead 2510ms).
        let _ = stage.step(
            FrameInput {
                playhead_ms: 2490.0,
                wall_ms: 2490.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1120.0,
                viewport_h: 720.0,
                force_seek: false,
            },
            None,
        );
        let f1 = stage.step(
            FrameInput {
                playhead_ms: 2510.0,
                wall_ms: 2510.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1120.0,
                viewport_h: 720.0,
                force_seek: false,
            },
            None,
        );
        // Step two more frames (total 48ms after transition < row 5's ~112ms stagger delay).
        let _ = stage.step(
            FrameInput {
                playhead_ms: 2526.0,
                wall_ms: 2526.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1120.0,
                viewport_h: 720.0,
                force_seek: false,
            },
            None,
        );
        let f3 = stage.step(
            FrameInput {
                playhead_ms: 2542.0,
                wall_ms: 2542.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1120.0,
                viewport_h: 720.0,
                force_seek: false,
            },
            None,
        );

        assert_eq!(f1.focal_index, 1);
        let moved_focal = (f3.rows[1].y - y1_before).abs();
        let moved_far = (f3.rows[5].y - y5_before).abs();
        assert!(
            moved_focal > 5.0,
            "focal row should already be gliding toward anchor (moved={moved_focal})"
        );
        assert!(
            moved_far < 0.05,
            "distant row 5 should still be in its stagger delay queue (moved={moved_far})"
        );

        // Step 60 more frames (~960ms) so every staggered row actually fires and
        // converges cleanly without rows ever freezing or stacking on top of each other.
        let mut last = f3;
        for step in 1..=60 {
            let t = 2542.0 + step as f64 * 16.0;
            last = stage.step(
                FrameInput {
                    playhead_ms: t,
                    wall_ms: t,
                    dt_ms: 16.0,
                    is_playing: true,
                    viewport_w: 1120.0,
                    viewport_h: 720.0,
                    force_seek: false,
                },
                None,
            );
        }
        let moved_far_settled = (last.rows[5].y - y5_before).abs();
        assert!(
            moved_far_settled > 40.0,
            "distant row 5 must fire after stagger delay and glide to new target (moved={moved_far_settled})"
        );
        for pair in last.rows.windows(2) {
            assert!(
                pair[1].y > pair[0].y + pair[0].height,
                "rows must never collapse or overlap (row {} y={} h={}, row {} y={})",
                pair[0].index,
                pair[0].y,
                pair[0].height,
                pair[1].index,
                pair[1].y
            );
        }
    }

    #[test]
    fn rapid_chorus_uses_stiffer_spring_than_slow_verse() {
        let make_stage = |step_ms: i64| {
            let doc = LyricDoc {
                title: "Cadence".into(),
                lines: (0..4)
                    .map(|i| LyricLine {
                        start: Some(i * step_ms),
                        end: Some((i + 1) * step_ms - 50),
                        text: format!("Chorus {i}"),
                        ..Default::default()
                    })
                    .collect(),
                ..Default::default()
            };
            let mut stage = LyricStage::new(LyricStyle::default(), MotionConfig::default());
            stage.load_doc(&doc);
            let _ = stage.step(
                FrameInput {
                    playhead_ms: 10.0,
                    wall_ms: 10.0,
                    dt_ms: 16.0,
                    is_playing: true,
                    viewport_w: 1120.0,
                    viewport_h: 720.0,
                    force_seek: true,
                },
                None,
            );
            let before = stage.step(
                FrameInput {
                    playhead_ms: (step_ms - 10) as f64,
                    wall_ms: (step_ms - 10) as f64,
                    dt_ms: 16.0,
                    is_playing: true,
                    viewport_w: 1120.0,
                    viewport_h: 720.0,
                    force_seek: false,
                },
                None,
            );
            let after = stage.step(
                FrameInput {
                    playhead_ms: (step_ms + 40) as f64,
                    wall_ms: (step_ms + 40) as f64,
                    dt_ms: 50.0,
                    is_playing: true,
                    viewport_w: 1120.0,
                    viewport_h: 720.0,
                    force_seek: false,
                },
                None,
            );
            (before.rows[1].y - after.rows[1].y).abs()
        };

        let fast_travel = make_stage(300);
        let slow_travel = make_stage(2400);
        assert!(
            fast_travel > slow_travel,
            "rapid chorus should converge faster than slow verse (fast={fast_travel}, slow={slow_travel})"
        );
    }

    #[test]
    fn lingering_highlight_stays_clear_across_short_gap_and_duet_tail() {
        let mut stage = LyricStage::new(LyricStyle::default(), MotionConfig::default());
        stage.load_doc(&sample_doc());

        // Inside row 0..row 1 duet overlap (2800ms), then after row 0 ends (3500ms) while row 1 continues.
        let _ = stage.step(
            FrameInput {
                playhead_ms: 2800.0,
                wall_ms: 2800.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1280.0,
                viewport_h: 720.0,
                force_seek: true,
            },
            None,
        );
        let duet_tail = stage.step(
            FrameInput {
                playhead_ms: 3500.0,
                wall_ms: 3500.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1280.0,
                viewport_h: 720.0,
                force_seek: false,
            },
            None,
        );
        assert!(duet_tail.rows[0].is_active, "lead row stays lit during duet tail");
        assert!(duet_tail.rows[1].is_active, "duet row is singing");
        assert_eq!(duet_tail.rows[0].blur_px, 0.0);
        assert!((duet_tail.rows[0].words[2].fill_progress - 1.0).abs() < 1e-4);

        // Short 500ms gap between row 1 (ends 5500) and row 2 (starts 6000): must NOT dim all lines.
        let gap = stage.step(
            FrameInput {
                playhead_ms: 5750.0,
                wall_ms: 5750.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1280.0,
                viewport_h: 720.0,
                force_seek: false,
            },
            None,
        );
        assert!(gap.rows[1].is_active, "finished row stays highlighted through short gap");
        assert_eq!(gap.rows[1].blur_px, 0.0);
    }

    #[test]
    fn held_syllable_emits_visible_bloom_alpha() {
        let motion = MotionConfig {
            long_syllable_ms: 1000,
            ..MotionConfig::default()
        };
        let mut stage = LyricStage::new(LyricStyle::default(), motion);
        stage.load_doc(&sample_doc());

        // Ordinary 800ms word ("I ") stays clean: zero bloom, zero scale jump.
        let ordinary_frame = stage.step(
            FrameInput {
                playhead_ms: 400.0,
                wall_ms: 400.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1280.0,
                viewport_h: 720.0,
                force_seek: true,
            },
            None,
        );
        let ordinary = &ordinary_frame.rows[0].words[0];
        assert_eq!(ordinary.glow_alpha, 0.0, "ordinary word should not bloom");
        assert!((ordinary.scale - 1.0).abs() < 1e-5, "ordinary word should not swell");

        // Midpoint of "you" (1800..3000ms, 1200ms single sustained syllable >= 1100ms).
        let frame = stage.step(
            FrameInput {
                playhead_ms: 2400.0,
                wall_ms: 2400.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1280.0,
                viewport_h: 720.0,
                force_seek: true,
            },
            None,
        );
        let held = &frame.rows[0].words[2];
        assert!(
            held.glow_alpha >= 0.15 && held.glow_alpha <= 0.52,
            "1200ms held syllable should emit smooth Apple Music bloom (got {})",
            held.glow_alpha
        );
        assert!(
            held.scale > 1.005 && held.scale <= 1.030,
            "1200ms held syllable should swell gracefully without distorting letters (got {})",
            held.scale
        );
        assert!(
            held.char_emphasis.len() == 3,
            "held 3-letter word 'you' should emit silky per-character wave states (got {})",
            held.char_emphasis.len()
        );
        // Step past row 0's end (3120ms): glow should decay smoothly past line_end.
        let tail = stage.step(
            FrameInput {
                playhead_ms: 3120.0,
                wall_ms: 3120.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1280.0,
                viewport_h: 720.0,
                force_seek: false,
            },
            None,
        );
        assert!(
            tail.rows[0].words[2].glow_alpha > 0.04
                && tail.rows[0].words[2].glow_alpha < held.glow_alpha,
            "last-word held note should decay smoothly past line_end (peak={}, tail={})",
            held.glow_alpha,
            tail.rows[0].words[2].glow_alpha
        );
    }

    #[test]
    fn rolling_in_the_deep_dwell_density_rejects_long_spoken_words_and_scales_monotonically() {
        let doc = LyricDoc {
            title: "RITD".into(),
            lines: vec![
                LyricLine {
                    start: Some(0),
                    end: Some(4000),
                    text: "Don't underestimate breathless".into(),
                    words: vec![
                        Word { start: Some(0), end: Some(400), text: "Don't ".into() },
                        Word { start: Some(400), end: Some(1961), text: "underestimate ".into() },
                        Word { start: Some(1961), end: Some(3030), text: "breathless".into() },
                    ],
                    ..Default::default()
                },
                LyricLine {
                    start: Some(3500),
                    end: Some(5000),
                    text: "I can't help feeling".into(),
                    words: vec![
                        Word { start: Some(3500), end: Some(3750), text: "I ".into() },
                        Word { start: Some(3750), end: Some(4050), text: "can't help ".into() },
                        Word { start: Some(4050), end: Some(4971), text: "feeling".into() },
                    ],
                    ..Default::default()
                },
                LyricLine {
                    start: Some(5200),
                    end: Some(7700),
                    text: "the beat".into(),
                    words: vec![
                        Word { start: Some(5200), end: Some(6200), text: "the ".into() },
                        Word { start: Some(6200), end: Some(7700), text: "beat".into() },
                    ],
                    ..Default::default()
                },
                LyricLine {
                    start: Some(8000),
                    end: Some(11500),
                    text: "had it all".into(),
                    words: vec![
                        Word { start: Some(8000), end: Some(8500), text: "had ".into() },
                        Word { start: Some(8500), end: Some(9000), text: "it ".into() },
                        Word { start: Some(9000), end: Some(11500), text: "all".into() },
                    ],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let mut stage = LyricStage::new(LyricStyle::default(), MotionConfig::default());
        stage.load_doc(&doc);

        let f_under = stage.step(
            FrameInput {
                playhead_ms: 1180.0,
                wall_ms: 1180.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1280.0,
                viewport_h: 720.0,
                force_seek: true,
            },
            None,
        );
        assert_eq!(f_under.rows[0].words[1].glow_alpha, 0.0, "underestimate (13ch) must not bloom");

        let f_breath = stage.step(
            FrameInput {
                playhead_ms: 2500.0,
                wall_ms: 2500.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1280.0,
                viewport_h: 720.0,
                force_seek: true,
            },
            None,
        );
        assert_eq!(f_breath.rows[0].words[2].glow_alpha, 0.0, "breathless (10ch) must not bloom");

        let f_feeling = stage.step(
            FrameInput {
                playhead_ms: 4520.0,
                wall_ms: 4520.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1280.0,
                viewport_h: 720.0,
                force_seek: true,
            },
            None,
        );
        let feeling_w = &f_feeling.rows[1].words[2];
        assert!(
            feeling_w.glow_alpha >= 0.14 && feeling_w.char_emphasis.len() == 7,
            "held 'feeling' (921ms, 7ch) should trigger gentle wave & bloom (glow={}, chars={})",
            feeling_w.glow_alpha,
            feeling_w.char_emphasis.len()
        );

        let f_beat = stage.step(
            FrameInput {
                playhead_ms: 6950.0,
                wall_ms: 6950.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1280.0,
                viewport_h: 720.0,
                force_seek: true,
            },
            None,
        );
        let beat_glow = f_beat.rows[2].words[1].glow_alpha;

        let f_all = stage.step(
            FrameInput {
                playhead_ms: 10250.0,
                wall_ms: 10250.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1280.0,
                viewport_h: 720.0,
                force_seek: true,
            },
            None,
        );
        let all_glow = f_all.rows[3].words[2].glow_alpha;
        assert!(
            beat_glow > feeling_w.glow_alpha + 0.10
                && all_glow > beat_glow + 0.20
                && all_glow <= 0.96,
            "held bloom should scale smoothly from feeling ({}) -> beat ({beat_glow}) -> all ({all_glow})",
            feeling_w.glow_alpha
        );
    }

    #[test]
    fn held_syllable_emits_progressive_left_to_right_character_wave_and_calms_punctuation() {
        let doc = LyricDoc {
            title: "Wave".into(),
            lines: vec![
                LyricLine {
                    start: Some(0),
                    end: Some(3000),
                    text: "in the deep".into(),
                    words: vec![
                        Word { start: Some(0), end: Some(400), text: "in ".into() },
                        Word { start: Some(400), end: Some(800), text: "the ".into() },
                        Word { start: Some(800), end: Some(3000), text: "deep".into() },
                    ],
                    ..Default::default()
                },
                LyricLine {
                    start: Some(3500),
                    end: Some(5500),
                    text: "for me)".into(),
                    words: vec![
                        Word { start: Some(3500), end: Some(3900), text: "for ".into() },
                        Word { start: Some(3900), end: Some(5500), text: "me)".into() },
                    ],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let mut stage = LyricStage::new(LyricStyle::default(), MotionConfig::default());
        stage.load_doc(&doc);

        // Early in "deep" (800..3000ms): at 1200ms, leading 'd' has risen visibly ahead of 'p'.
        let early = stage.step(
            FrameInput {
                playhead_ms: 1200.0,
                wall_ms: 1200.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1280.0,
                viewport_h: 720.0,
                force_seek: true,
            },
            None,
        );
        let deep = &early.rows[0].words[2];
        assert_eq!(deep.char_emphasis.len(), 4);
        assert!(
            deep.char_emphasis[0].lift_em < deep.char_emphasis[3].lift_em - 0.015,
            "leading 'd' ({}) should crest ahead of trailing 'p' ({})",
            deep.char_emphasis[0].lift_em,
            deep.char_emphasis[3].lift_em
        );
        assert!(
            deep.char_emphasis[0].scale <= 1.05,
            "per-char swell must remain restrained (got {})",
            deep.char_emphasis[0].scale
        );

        // In "me)", trailing ')' must stay completely calm (scale=1.0, glow=0.0).
        let punct = stage.step(
            FrameInput {
                playhead_ms: 4600.0,
                wall_ms: 4600.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1280.0,
                viewport_h: 720.0,
                force_seek: true,
            },
            None,
        );
        let me_p = &punct.rows[1].words[1];
        assert_eq!(me_p.char_emphasis.len(), 3);
        let paren = me_p.char_emphasis[2];
        assert!((paren.scale - 1.0).abs() < 1e-5, "trailing ')' must not scale");
        assert_eq!(paren.glow_alpha, 0.0, "trailing ')' must not glow");
    }

    #[test]
    fn traveling_wave_overlaps_adjacent_letters_continuously_without_stutter_or_clamping() {
        let doc = LyricDoc {
            title: "SmoothWave".into(),
            lines: vec![LyricLine {
                start: Some(0),
                end: Some(3300),
                text: "in the deep".into(),
                words: vec![
                    Word { start: Some(0), end: Some(400), text: "in ".into() },
                    Word { start: Some(400), end: Some(800), text: "the ".into() },
                    Word { start: Some(800), end: Some(3272), text: "deep".into() },
                ],
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut stage = LyricStage::new(LyricStyle::default(), MotionConfig::default());
        stage.load_doc(&doc);

        // At +500ms into "deep", all 4 letters should be simultaneously riding a smooth
        // left-to-right ascending slope (no domino waiting).
        let slope = stage.step(
            FrameInput {
                playhead_ms: 1300.0,
                wall_ms: 1300.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1280.0,
                viewport_h: 720.0,
                force_seek: true,
            },
            None,
        );
        let deep = &slope.rows[0].words[2];
        assert_eq!(deep.char_emphasis.len(), 4);
        assert!(
            deep.char_emphasis[0].lift_em < deep.char_emphasis[1].lift_em
                && deep.char_emphasis[1].lift_em < deep.char_emphasis[2].lift_em
                && deep.char_emphasis[2].lift_em < deep.char_emphasis[3].lift_em,
            "all 4 letters should form a continuous ascending slope: {:?}",
            deep.char_emphasis.iter().map(|c| c.lift_em).collect::<Vec<_>>()
        );

        // Step frame-by-frame across the full wave + tail at 60fps: verify zero jump/step
        // discontinuities (every 16ms delta in lift_em stays silky smooth).
        let mut prev_lifts: Option<Vec<f32>> = None;
        for step_idx in 0..=200 {
            let t = 784.0 + step_idx as f64 * 16.0;
            let f = stage.step(
                FrameInput {
                    playhead_ms: t,
                    wall_ms: t,
                    dt_ms: 16.0,
                    is_playing: true,
                    viewport_w: 1280.0,
                    viewport_h: 720.0,
                    force_seek: false,
                },
                None,
            );
            let w = &f.rows[0].words[2];
            let cur_lifts: Vec<f32> = if w.char_emphasis.len() == 4 {
                w.char_emphasis.iter().map(|c| c.lift_em).collect()
            } else {
                vec![w.lift_em; 4]
            };
            if let Some(prev) = &prev_lifts {
                for i in 0..4 {
                    let delta = (cur_lifts[i] - prev[i]).abs();
                    assert!(
                        delta < 0.006,
                        "frame jump too steep at t={t}ms char {i}: prev={} cur={} delta={delta}",
                        prev[i],
                        cur_lifts[i]
                    );
                }
            }
            prev_lifts = Some(cur_lifts);
        }
    }

    #[test]
    fn multi_syllable_spoken_word_does_not_falsely_trigger_long_note_glow() {
        let doc = LyricDoc {
            title: "Spoken".into(),
            lines: vec![LyricLine {
                start: Some(0),
                end: Some(2500),
                text: "America".into(),
                words: vec![
                    Word { start: Some(0), end: Some(300), text: "A".into() },
                    Word { start: Some(300), end: Some(900), text: "me".into() },
                    Word { start: Some(900), end: Some(1200), text: "ri".into() },
                    Word { start: Some(1200), end: Some(1600), text: "ca".into() },
                ],
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut stage = LyricStage::new(LyricStyle::default(), MotionConfig::default());
        stage.load_doc(&doc);

        let frame = stage.step(
            FrameInput {
                playhead_ms: 800.0,
                wall_ms: 800.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1280.0,
                viewport_h: 720.0,
                force_seek: true,
            },
            None,
        );
        for w in &frame.rows[0].words {
            assert_eq!(w.glow_alpha, 0.0, "multi-syllable spoken word should stay clean without bloom");
            assert!((w.scale - 1.0).abs() < 1e-5, "multi-syllable spoken word should not swell");
        }
    }

    #[test]
    fn split_syllable_word_lifts_and_scales_cohesively() {
        let doc = LyricDoc {
            title: "Syllables".into(),
            lines: vec![LyricLine {
                start: Some(0),
                end: Some(2500),
                text: "Move to Florida,".into(),
                words: vec![
                    Word { start: Some(0), end: Some(300), text: "Move ".into() },
                    Word { start: Some(300), end: Some(600), text: "to ".into() },
                    Word { start: Some(600), end: Some(1200), text: "Flo".into() },
                    Word { start: Some(1200), end: Some(1600), text: "ri".into() },
                    Word { start: Some(1600), end: Some(2200), text: "da,".into() },
                ],
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut stage = LyricStage::new(LyricStyle::default(), MotionConfig::default());
        stage.load_doc(&doc);

        let frame = stage.step(
            FrameInput {
                playhead_ms: 1400.0,
                wall_ms: 1400.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1280.0,
                viewport_h: 720.0,
                force_seek: true,
            },
            None,
        );
        let words = &frame.rows[0].words;
        // Karaoke sweep stays strictly per-syllable: Flo=1.0, ri=0.5, da,=0.0.
        assert!((words[2].fill_progress - 1.0).abs() < 1e-4);
        assert!((words[3].fill_progress - 0.5).abs() < 1e-4);
        assert!(words[4].fill_progress < 1e-4);
        // Motion (lift & scale) is unified across the whole word "Florida,".
        assert!((words[2].lift_em - words[3].lift_em).abs() < 1e-5);
        assert!((words[3].lift_em - words[4].lift_em).abs() < 1e-5);
        assert!((words[2].scale - words[3].scale).abs() < 1e-5);
        assert!((words[3].scale - words[4].scale).abs() < 1e-5);
    }

    #[test]
    fn expanding_bg_row_and_pause_never_overlap_next_row() {
        let doc = LyricDoc {
            title: "BgPush".into(),
            lines: vec![
                LyricLine {
                    start: Some(0),
                    end: Some(2000),
                    text: "Line zero".into(),
                    ..Default::default()
                },
                LyricLine {
                    start: Some(2000),
                    end: Some(5000),
                    text: "Move to Florida".into(),
                    bg: Some(crate::lyrics::BgField::Text("(Florida)".into())),
                    ..Default::default()
                },
                LyricLine {
                    start: Some(5000),
                    end: Some(8000),
                    text: "Next line below".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let mut stage = LyricStage::new(LyricStyle::default(), MotionConfig::default());
        stage.load_doc(&doc);

        // Start at line 0 (bg row collapsed), then step smoothly across line 1 + bg expansion.
        let mut t = 1800.0;
        let _ = stage.step(
            FrameInput {
                playhead_ms: t,
                wall_ms: t,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1280.0,
                viewport_h: 720.0,
                force_seek: true,
            },
            None,
        );
        for _ in 0..50 {
            t += 16.0;
            let f = stage.step(
                FrameInput {
                    playhead_ms: t,
                    wall_ms: t,
                    dt_ms: 16.0,
                    is_playing: true,
                    viewport_w: 1280.0,
                    viewport_h: 720.0,
                    force_seek: false,
                },
                None,
            );
            let visible: Vec<&RowRenderState> = f.rows.iter().filter(|r| r.height > 0.5).collect();
            for pair in visible.windows(2) {
                assert!(
                    pair[1].y >= pair[0].y + pair[0].height,
                    "overlap at t={t}: row {} (y={} h={}) vs row {} (y={})",
                    pair[0].index,
                    pair[0].y,
                    pair[0].height,
                    pair[1].index,
                    pair[1].y
                );
            }
        }
    }

    #[test]
    fn mid_line_bg_expand_and_collapse_moves_neighbors_continuously() {
        let lines = vec![
            AmllLine {
                src_index: 0,
                words: vec![crate::lyrics::AmllWord {
                    word: "Move to Florida, buy the car you want".into(),
                    start_time: 1000,
                    end_time: 5000,
                }],
                start_time: 1000.0,
                end_time: 5000.0,
                translated_lyric: "前往佛罗里达".into(),
                roman_lyric: String::new(),
                is_bg: false,
                is_duet: false,
                word_timed: true,
            },
            AmllLine {
                src_index: 0,
                words: vec![crate::lyrics::AmllWord {
                    word: "(Buy the car you want)".into(),
                    start_time: 2600,
                    end_time: 5000,
                }],
                start_time: 2600.0,
                end_time: 5000.0,
                translated_lyric: "买下你想要的车".into(),
                roman_lyric: String::new(),
                is_bg: true,
                is_duet: false,
                word_timed: true,
            },
            AmllLine {
                src_index: 1,
                words: vec![crate::lyrics::AmllWord {
                    word: "But it won't start up till you touch".into(),
                    start_time: 5200,
                    end_time: 9000,
                }],
                start_time: 5200.0,
                end_time: 9000.0,
                translated_lyric: "但它不会启动".into(),
                roman_lyric: String::new(),
                is_bg: false,
                is_duet: false,
                word_timed: true,
            },
            AmllLine {
                src_index: 2,
                words: vec![crate::lyrics::AmllWord {
                    word: "Thought of calling ya".into(),
                    start_time: 9200,
                    end_time: 13000,
                }],
                start_time: 9200.0,
                end_time: 13000.0,
                translated_lyric: String::new(),
                roman_lyric: String::new(),
                is_bg: false,
                is_duet: false,
                word_timed: true,
            },
        ];

        let mut stage = LyricStage::new(LyricStyle::default(), MotionConfig::default());
        stage.load_lines(lines);
        let heights = vec![96.0, 74.0, 96.0, 64.0];

        // Settle on row 0 before harmony row 1 begins at 2600ms.
        let mut t = 2400.0;
        let mut prev = stage.step(
            FrameInput {
                playhead_ms: t,
                wall_ms: t,
                dt_ms: 7.0,
                is_playing: true,
                viewport_w: 1280.0,
                viewport_h: 720.0,
                force_seek: true,
            },
            Some(&heights),
        );

        let mut max_step_jump = 0.0_f32;
        // Step at 144Hz across mid-line harmony insertion (2600..3600ms).
        for _ in 0..170 {
            t += 7.0;
            let curr = stage.step(
                FrameInput {
                    playhead_ms: t,
                    wall_ms: t,
                    dt_ms: 7.0,
                    is_playing: true,
                    viewport_w: 1280.0,
                    viewport_h: 720.0,
                    force_seek: false,
                },
                Some(&heights),
            );
            let dy = (curr.rows[2].y - prev.rows[2].y).abs();
            max_step_jump = max_step_jump.max(dy);
            assert!(
                curr.rows[2].y >= curr.rows[1].y + curr.rows[1].height - 0.01,
                "row 2 overlapped expanding bg row 1 at t={t}"
            );
            prev = curr;
        }
        assert!(
            max_step_jump < 4.0,
            "mid-line bg expansion must push row 2 smoothly without a single-frame jump, got {max_step_jump}px"
        );
        assert!(
            prev.rows[1].bg_expand > 0.95,
            "bg row should be expanded, got {}",
            prev.rows[1].bg_expand
        );

        // Now advance across row 2 start (5200ms) so bg row 1 collapses ABOVE focal=2.
        t = 5150.0;
        let mut prev_c = stage.step(
            FrameInput {
                playhead_ms: t,
                wall_ms: t,
                dt_ms: 7.0,
                is_playing: true,
                viewport_w: 1280.0,
                viewport_h: 720.0,
                force_seek: false,
            },
            Some(&heights),
        );
        let mut max_collapse_jump = 0.0_f32;
        for _ in 0..180 {
            t += 7.0;
            let curr = stage.step(
                FrameInput {
                    playhead_ms: t,
                    wall_ms: t,
                    dt_ms: 7.0,
                    is_playing: true,
                    viewport_w: 1280.0,
                    viewport_h: 720.0,
                    force_seek: false,
                },
                Some(&heights),
            );
            let dy = (curr.rows[2].y - prev_c.rows[2].y).abs();
            max_collapse_jump = max_collapse_jump.max(dy);
            prev_c = curr;
        }
        assert!(
            max_collapse_jump < 12.0,
            "collapsing bg row above focal should not cause a sudden jump on focal row, got {max_collapse_jump}px"
        );
    }

    #[test]
    fn interlude_dots_push_surrounding_rows_apart_and_fade_gracefully() {
        let doc = LyricDoc {
            title: "Interlude".into(),
            lines: vec![
                LyricLine {
                    start: Some(0),
                    end: Some(3000),
                    text: "Before instrumental break".into(),
                    ..Default::default()
                },
                LyricLine {
                    start: Some(15000),
                    end: Some(18000),
                    text: "After instrumental break".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let mut stage = LyricStage::new(LyricStyle::default(), MotionConfig::default());
        stage.load_doc(&doc);
        let heights = [60.0_f32, 60.0_f32];

        // During line 0 (no interlude): row 0 and row 1 sit at normal `height + line_gap`.
        let normal = stage.step(
            FrameInput {
                playhead_ms: 1500.0,
                wall_ms: 1500.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1280.0,
                viewport_h: 720.0,
                force_seek: true,
            },
            Some(&heights),
        );
        let normal_gap = normal.rows[1].y - (normal.rows[0].y + normal.rows[0].height);

        // Step well into the 12s interlude (3000..15000ms) so dots appear and rows separate.
        let mut t = 3000.0;
        let mut mid = normal;
        while t < 7500.0 {
            t += 16.0;
            mid = stage.step(
                FrameInput {
                    playhead_ms: t,
                    wall_ms: t,
                    dt_ms: 16.0,
                    is_playing: true,
                    viewport_w: 1280.0,
                    viewport_h: 720.0,
                    force_seek: false,
                },
                Some(&heights),
            );
        }
        let inter = mid.interlude.expect("interlude dots should be visible mid-break");
        let pushed_gap = mid.rows[1].y - (mid.rows[0].y + mid.rows[0].height);
        assert!(
            pushed_gap > normal_gap + 45.0,
            "interlude must push surrounding rows apart (normal_gap={normal_gap}, pushed_gap={pushed_gap})"
        );
        assert!(
            inter.y > mid.rows[0].y + mid.rows[0].height && inter.y < mid.rows[1].y,
            "interlude dots (y={}) must sit cleanly between row 0 bottom ({}) and row 1 top ({})",
            inter.y,
            mid.rows[0].y + mid.rows[0].height,
            mid.rows[1].y
        );
    }

    #[test]
    fn hide_passed_lines_fades_completed_rows_while_keeping_active_and_upcoming_visible() {
        let style = LyricStyle {
            hide_passed_lines: true,
            ..LyricStyle::default()
        };
        let mut stage = LyricStage::new(style, MotionConfig::default());
        stage.load_lines(vec![
            AmllLine {
                words: vec![AmllWord { start_time: 0, end_time: 1000, word: "First".into() }],
                translated_lyric: "第一行".into(),
                roman_lyric: String::new(),
                start_time: 0.0,
                end_time: 1000.0,
                is_bg: false,
                is_duet: false,
                src_index: 0,
                word_timed: true,
            },
            AmllLine {
                words: vec![AmllWord { start_time: 1200, end_time: 2600, word: "Second".into() }],
                translated_lyric: "第二行".into(),
                roman_lyric: String::new(),
                start_time: 1200.0,
                end_time: 2600.0,
                is_bg: false,
                is_duet: false,
                src_index: 1,
                word_timed: true,
            },
            AmllLine {
                words: vec![AmllWord { start_time: 2800, end_time: 4000, word: "Third".into() }],
                translated_lyric: "第三行".into(),
                roman_lyric: String::new(),
                start_time: 2800.0,
                end_time: 4000.0,
                is_bg: false,
                is_duet: false,
                src_index: 2,
                word_timed: true,
            },
        ]);
        let heights = vec![60.0, 60.0, 60.0];
        let frame = stage.step(
            FrameInput {
                playhead_ms: 1800.0,
                wall_ms: 1800.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1000.0,
                viewport_h: 700.0,
                force_seek: true,
            },
            Some(&heights),
        );
        assert!(frame.rows[0].is_passed);
        assert!(frame.rows[0].alpha < 0.01, "passed row should hide when hide_passed_lines=true");
        assert!(frame.rows[0].trans_alpha < 0.01, "passed translation should hide too");
        assert!(frame.rows[1].is_active && frame.rows[1].alpha > 0.9);
        assert!(!frame.rows[2].is_passed && frame.rows[2].alpha > 0.2);
    }

    #[test]
    fn live_long_syllable_threshold_and_lifecycle_controls_work() {
        let mut stage = LyricStage::new(LyricStyle::default(), MotionConfig::default());
        stage.load_lines(vec![AmllLine {
            words: vec![
                AmllWord { start_time: 0, end_time: 400, word: "Feel ".into() },
                AmllWord { start_time: 400, end_time: 1500, word: "deep".into() },
            ],
            translated_lyric: String::new(),
            roman_lyric: String::new(),
            start_time: 0.0,
            end_time: 1500.0,
            is_bg: false,
            is_duet: false,
            src_index: 0,
            word_timed: true,
        }]);
        stage.set_credits("Adele");
        assert_eq!(stage.row_count(), 1);
        assert!(!stage.is_empty());

        let heights = vec![54.0];
        let f_default = stage.step(
            FrameInput {
                playhead_ms: 950.0,
                wall_ms: 950.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1000.0,
                viewport_h: 700.0,
                force_seek: true,
            },
            Some(&heights),
        );
        assert_eq!(f_default.credits, "Adele");
        assert!(
            !f_default.rows[0].words[1].char_emphasis.is_empty(),
            "1100ms line-final word should emphasize at default 1000ms threshold"
        );

        // Raise threshold live from Settings without reloading lines.
        stage.motion.long_syllable_ms = 2400;
        let f_raised = stage.step(
            FrameInput {
                playhead_ms: 966.0,
                wall_ms: 966.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1000.0,
                viewport_h: 700.0,
                force_seek: false,
            },
            Some(&heights),
        );
        assert!(
            f_raised.rows[0].words[1].char_emphasis.is_empty(),
            "live threshold increase must suppress emphasis on the very next step"
        );

        stage.on_wheel(120.0, false, 1000.0);
        assert!(stage.is_browsing());
        stage.resume_auto_scroll();
        assert!(!stage.browsing);

        stage.clear();
        assert!(stage.is_empty());
        assert_eq!(stage.row_count(), 0);
    }

    #[test]
    fn spring_feel_matches_classic_constants() {
        use crate::config::SpringFeel;
        let soft = SpringFeel::Soft.base_params();
        let std_p = SpringFeel::Standard.base_params();
        let lively = SpringFeel::Lively.base_params();
        assert!((soft.mass - 0.99).abs() < 1e-6);
        assert!((soft.stiffness - 55.8).abs() < 1e-6);
        assert!((soft.damping - 21.75).abs() < 1e-6);
        assert!((std_p.mass - 0.90).abs() < 1e-6);
        assert!((std_p.stiffness - 90.0).abs() < 1e-6);
        assert!((std_p.damping - 15.0).abs() < 1e-6);
        assert!((lively.mass - 0.90).abs() < 1e-6);
        assert!((lively.stiffness - 135.0).abs() < 1e-6);
        assert!((lively.damping - 10.8).abs() < 1e-6);
    }

    #[test]
    fn lowered_threshold_triggers_bloom_and_line_timed_stays_calm() {
        let mut motion = MotionConfig::default();
        motion.long_syllable_ms = 600;
        let mut stage = LyricStage::new(LyricStyle::default(), motion);
        stage.load_lines(vec![
            AmllLine {
                words: vec![
                    AmllWord { start_time: 0, end_time: 200, word: "I ".into() },
                    AmllWord { start_time: 200, end_time: 820, word: "stay".into() },
                ],
                translated_lyric: String::new(),
                roman_lyric: String::new(),
                start_time: 0.0,
                end_time: 820.0,
                is_bg: false,
                is_duet: false,
                src_index: 0,
                word_timed: true,
            },
            AmllLine {
                words: vec![AmllWord { start_time: 1000, end_time: 3000, word: "Line".into() }],
                translated_lyric: String::new(),
                roman_lyric: String::new(),
                start_time: 1000.0,
                end_time: 3000.0,
                is_bg: false,
                is_duet: false,
                src_index: 1,
                word_timed: false,
            },
        ]);
        let heights = vec![60.0, 60.0];
        let f0 = stage.step(
            FrameInput {
                playhead_ms: 500.0,
                wall_ms: 500.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1000.0,
                viewport_h: 700.0,
                force_seek: true,
            },
            Some(&heights),
        );
        assert!(
            f0.rows[0].words[1].glow_alpha > 0.20,
            "620ms final word must bloom at 600ms threshold (got {})",
            f0.rows[0].words[1].glow_alpha
        );
        let f1 = stage.step(
            FrameInput {
                playhead_ms: 2000.0,
                wall_ms: 2000.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1000.0,
                viewport_h: 700.0,
                force_seek: true,
            },
            Some(&heights),
        );
        assert_eq!(
            f1.rows[1].words[0].glow_alpha, 0.0,
            "line-timed rows must not trigger long-syllable bloom"
        );
    }

    #[test]
    fn browse_idle_matches_classic_pause_keepalive_and_3s_auto_return() {
        let style = LyricStyle {
            hide_passed_lines: true,
            ..LyricStyle::default()
        };
        let mut stage = LyricStage::new(style, MotionConfig::default());
        let lines: Vec<AmllLine> = (0..12)
            .map(|i| AmllLine {
                words: vec![AmllWord {
                    start_time: i as i64 * 4000,
                    end_time: i as i64 * 4000 + 3800,
                    word: format!("Line {i}"),
                }],
                translated_lyric: String::new(),
                roman_lyric: String::new(),
                start_time: i as f64 * 4000.0,
                end_time: i as f64 * 4000.0 + 3800.0,
                is_bg: false,
                is_duet: false,
                src_index: i,
                word_timed: true,
            })
            .collect();
        let heights = vec![80.0; lines.len()];
        stage.load_lines(lines);

        // Settle playing on line 4 (17000ms).
        let _ = stage.step(
            FrameInput {
                playhead_ms: 17000.0,
                wall_ms: 1000.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1000.0,
                viewport_h: 600.0,
                force_seek: true,
            },
            Some(&heights),
        );

        // Scroll far away from focal line 4.
        stage.scroll_to(0.0);
        let f_browse = stage.step(
            FrameInput {
                playhead_ms: 17100.0,
                wall_ms: 1100.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1000.0,
                viewport_h: 600.0,
                force_seek: false,
            },
            Some(&heights),
        );
        assert!(stage.is_browsing());
        assert!(
            f_browse.rows[0].alpha > 0.2,
            "passed rows must stay visible while user is browsing"
        );

        // Moving pointer at 3500ms keeps browsing alive past 3000ms from scroll.
        stage.note_pointer_activity(3500.0);
        let _ = stage.step(
            FrameInput {
                playhead_ms: 17500.0,
                wall_ms: 4500.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1000.0,
                viewport_h: 600.0,
                force_seek: false,
            },
            Some(&heights),
        );
        assert!(
            stage.is_browsing(),
            "pointer keepalive at 3500ms must prevent auto-return at 4500ms"
        );

        // Pausing must never auto-return even after 10 seconds idle.
        let f_paused = stage.step(
            FrameInput {
                playhead_ms: 17500.0,
                wall_ms: 14500.0,
                dt_ms: 16.0,
                is_playing: false,
                viewport_w: 1000.0,
                viewport_h: 600.0,
                force_seek: false,
            },
            Some(&heights),
        );
        assert!(stage.is_browsing(), "paused playback must never auto-return");
        assert!(
            f_paused.rows[0].alpha > 0.2,
            "passed rows must remain visible when paused"
        );

        // Resuming play refreshes grace timer; 1s later still browsing, 3.1s later returns.
        let _ = stage.step(
            FrameInput {
                playhead_ms: 17600.0,
                wall_ms: 15000.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1000.0,
                viewport_h: 600.0,
                force_seek: false,
            },
            Some(&heights),
        );
        assert!(stage.is_browsing());
        let _ = stage.step(
            FrameInput {
                playhead_ms: 17700.0,
                wall_ms: 16000.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1000.0,
                viewport_h: 600.0,
                force_seek: false,
            },
            Some(&heights),
        );
        assert!(stage.is_browsing(), "still within 3s grace window after resume");
        let _ = stage.step(
            FrameInput {
                playhead_ms: 17800.0,
                wall_ms: 18100.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1000.0,
                viewport_h: 600.0,
                force_seek: false,
            },
            Some(&heights),
        );
        assert!(
            !stage.is_browsing(),
            "idle cursor for >=3000ms while playing must auto-return"
        );
    }

    #[test]
    fn wheel_scroll_uses_spring_and_plain_lift_matches_classic_ease_out() {
        let mut stage = LyricStage::new(LyricStyle::default(), MotionConfig::default());
        let lines = vec![
            AmllLine {
                words: vec![
                    AmllWord { start_time: 0, end_time: 300, word: "Quick ".into() },
                    AmllWord { start_time: 300, end_time: 800, word: "word".into() },
                ],
                translated_lyric: String::new(),
                roman_lyric: String::new(),
                start_time: 0.0,
                end_time: 2000.0,
                is_bg: false,
                is_duet: false,
                src_index: 0,
                word_timed: true,
            },
            AmllLine {
                words: vec![AmllWord { start_time: 2000, end_time: 4000, word: "Second".into() }],
                translated_lyric: String::new(),
                roman_lyric: String::new(),
                start_time: 2000.0,
                end_time: 4000.0,
                is_bg: false,
                is_duet: false,
                src_index: 1,
                word_timed: true,
            },
            AmllLine {
                words: vec![AmllWord { start_time: 4000, end_time: 6000, word: "Third".into() }],
                translated_lyric: String::new(),
                roman_lyric: String::new(),
                start_time: 4000.0,
                end_time: 6000.0,
                is_bg: false,
                is_duet: false,
                src_index: 2,
                word_timed: true,
            },
        ];
        let heights = vec![60.0, 60.0, 60.0];
        stage.load_lines(lines);

        // Settle at t=150ms and verify PlainFloat monotonic rise over >=1000ms (never snaps back at 300ms).
        let f0 = stage.step(
            FrameInput {
                playhead_ms: 150.0,
                wall_ms: 150.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1000.0,
                viewport_h: 600.0,
                force_seek: true,
            },
            Some(&heights),
        );
        let f_later = stage.step(
            FrameInput {
                playhead_ms: 900.0,
                wall_ms: 900.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1000.0,
                viewport_h: 600.0,
                force_seek: false,
            },
            Some(&heights),
        );
        assert!(
            f_later.rows[0].words[0].lift_em < f0.rows[0].words[0].lift_em,
            "plain word should continue easing upward smoothly toward -0.05em instead of dropping after 300ms"
        );
        assert!(
            (f_later.rows[0].words[0].lift_em + 0.05).abs() < 0.01,
            "expected near -0.05em at 900ms, got {}",
            f_later.rows[0].words[0].lift_em
        );

        // Wheel scroll should animate via spring rather than snapping on the first frame.
        let y_before = f_later.rows[0].y;
        assert!(stage.on_wheel(3.0, false, 916.0));
        let f_w1 = stage.step(
            FrameInput {
                playhead_ms: 916.0,
                wall_ms: 916.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1000.0,
                viewport_h: 600.0,
                force_seek: false,
            },
            Some(&heights),
        );
        let moved_first = (f_w1.rows[0].y - y_before).abs();
        assert!(
            moved_first > 0.5 && moved_first < 120.0,
            "wheel scroll should glide via spring instead of snapping 150px in 1 frame (moved {moved_first}px)"
        );
        assert!(f_w1.is_animating);
    }

    #[test]
    fn step_into_reuses_strings_and_matches_step_output() {
        let doc = sample_doc();
        let style = LyricStyle::default();
        let motion = MotionConfig::default();
        let mut s1 = LyricStage::new(style.clone(), motion);
        let mut s2 = LyricStage::new(style, motion);
        s1.load_doc(&doc);
        s2.load_doc(&doc);

        let mut buf = LyricFrame::default();
        let inp0 = FrameInput {
            playhead_ms: 400.0,
            wall_ms: 400.0,
            dt_ms: 16.0,
            is_playing: true,
            viewport_w: 1000.0,
            viewport_h: 600.0,
            force_seek: true,
        };
        let f0 = s1.step(inp0, None);
        s2.step_into(inp0, None, &mut buf);
        assert_eq!(f0.rows, buf.rows);
        assert_eq!(f0.credits, buf.credits);

        let word_ptr = buf.rows[0].words[0].text.as_ptr();
        let trans_ptr = buf.rows[0].translation.as_ptr();
        let credits_ptr = buf.credits.as_ptr();

        let inp1 = FrameInput {
            playhead_ms: 800.0,
            wall_ms: 800.0,
            dt_ms: 16.0,
            is_playing: true,
            viewport_w: 1000.0,
            viewport_h: 600.0,
            force_seek: false,
        };
        let f1 = s1.step(inp1, None);
        s2.step_into(inp1, None, &mut buf);
        assert_eq!(f1.rows, buf.rows);
        assert_eq!(buf.rows[0].words[0].text.as_ptr(), word_ptr, "word text must not reallocate");
        assert_eq!(buf.rows[0].translation.as_ptr(), trans_ptr, "translation must not reallocate");
        assert_eq!(buf.credits.as_ptr(), credits_ptr, "credits must not reallocate");
    }

    #[test]
    fn line_timed_row_sets_word_timed_false_and_lights_whole_line() {
        let mut stage = LyricStage::new(LyricStyle::default(), MotionConfig::default());
        stage.load_lines(vec![AmllLine {
            words: vec![AmllWord {
                start_time: 1000,
                end_time: 5000,
                word: "Plain LRC line".into(),
            }],
            translated_lyric: String::new(),
            roman_lyric: String::new(),
            start_time: 1000.0,
            end_time: 5000.0,
            is_bg: false,
            is_duet: false,
            src_index: 0,
            word_timed: false,
        }]);
        let f = stage.step(
            FrameInput {
                playhead_ms: 1500.0,
                wall_ms: 1500.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1000.0,
                viewport_h: 600.0,
                force_seek: true,
            },
            Some(&[60.0]),
        );
        assert!(f.rows[0].is_active);
        assert!(!f.rows[0].word_timed);
        assert!((f.rows[0].words[0].fill_progress - 1.0).abs() < 1e-5);
        assert_eq!(f.rows[0].words[0].lift_em, 0.0);
        assert_eq!(f.rows[0].words[0].glow_alpha, 0.0);
    }

    #[test]
    fn auto_return_after_browsing_animates_smoothly_without_snapping() {
        let mut stage = LyricStage::new(LyricStyle::default(), MotionConfig::default());
        let lines: Vec<AmllLine> = (0..12)
            .map(|i| AmllLine {
                words: vec![AmllWord {
                    start_time: (i as i64) * 4000,
                    end_time: (i as i64 + 1) * 4000,
                    word: format!("Line {i}"),
                }],
                translated_lyric: String::new(),
                roman_lyric: String::new(),
                start_time: (i as f64) * 4000.0,
                end_time: (i as f64 + 1.0) * 4000.0,
                is_bg: false,
                is_duet: false,
                src_index: i,
                word_timed: false,
            })
            .collect();
        let heights = vec![70.0; lines.len()];
        stage.load_lines(lines);

        let f0 = stage.step(
            FrameInput {
                playhead_ms: 100.0,
                wall_ms: 100.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1000.0,
                viewport_h: 600.0,
                force_seek: true,
            },
            Some(&heights),
        );
        let anchor_y = f0.rows[0].y;

        // Scroll far away with wheel and let inertia settle while browsing.
        stage.on_wheel(480.0, true, 200.0);
        let mut t = 216.0;
        let mut browsed_y = anchor_y;
        for _ in 0..40 {
            let f = stage.step(
                FrameInput {
                    playhead_ms: t,
                    wall_ms: t,
                    dt_ms: 16.0,
                    is_playing: true,
                    viewport_w: 1000.0,
                    viewport_h: 600.0,
                    force_seek: false,
                },
                Some(&heights),
            );
            browsed_y = f.rows[0].y;
            t += 16.0;
        }
        assert!(
            (browsed_y - anchor_y).abs() > 150.0,
            "should have scrolled well away from anchor (browsed_y={browsed_y}, anchor_y={anchor_y})"
        );

        // Wait past 3s idle to trigger auto-return.
        t += 3100.0;
        let first_return = stage.step(
            FrameInput {
                playhead_ms: 1000.0,
                wall_ms: t,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1000.0,
                viewport_h: 600.0,
                force_seek: false,
            },
            Some(&heights),
        );
        // Must NOT snap straight back to anchor_y on the first return frame!
        assert!(
            (first_return.rows[0].y - anchor_y).abs() > 80.0,
            "auto-return must animate smoothly instead of snapping (y={}, anchor={anchor_y})",
            first_return.rows[0].y
        );
        let first_bar = stage.scroll_metrics().0;
        assert!(
            first_bar > 80.0,
            "scrollbar visual offset must track the smooth return (got {first_bar})"
        );

        // Advance ~1s and confirm smooth convergence back to anchor_y.
        let mut settled_y = first_return.rows[0].y;
        for _ in 0..70 {
            t += 16.0;
            let f = stage.step(
                FrameInput {
                    playhead_ms: 1500.0,
                    wall_ms: t,
                    dt_ms: 16.0,
                    is_playing: true,
                    viewport_w: 1000.0,
                    viewport_h: 600.0,
                    force_seek: false,
                },
                Some(&heights),
            );
            settled_y = f.rows[0].y;
        }
        assert!(
            (settled_y - anchor_y).abs() < 2.0,
            "auto-return should converge cleanly to anchor (settled={settled_y}, anchor={anchor_y})"
        );
    }

    #[test]
    fn prepare_smooth_seek_glides_clicked_row_without_snapping() {
        let mut stage = LyricStage::new(LyricStyle::default(), MotionConfig::default());
        let lines: Vec<AmllLine> = (0..8)
            .map(|i| AmllLine {
                words: vec![AmllWord {
                    start_time: (i as i64) * 3000,
                    end_time: (i as i64 + 1) * 3000,
                    word: format!("Row {i}"),
                }],
                translated_lyric: String::new(),
                roman_lyric: String::new(),
                start_time: (i as f64) * 3000.0,
                end_time: (i as f64 + 1.0) * 3000.0,
                is_bg: false,
                is_duet: false,
                src_index: i,
                word_timed: false,
            })
            .collect();
        let heights = vec![70.0; lines.len()];
        stage.load_lines(lines);

        let f0 = stage.step(
            FrameInput {
                playhead_ms: 100.0,
                wall_ms: 100.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1000.0,
                viewport_h: 600.0,
                force_seek: true,
            },
            Some(&heights),
        );
        let anchor_y = f0.rows[0].y;
        let row5_before = f0.rows[5].y;
        assert!(row5_before > anchor_y + 300.0);

        stage.prepare_smooth_seek();
        let f1 = stage.step(
            FrameInput {
                playhead_ms: 15_000.0,
                wall_ms: 116.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1000.0,
                viewport_h: 600.0,
                force_seek: true,
            },
            Some(&heights),
        );
        assert_eq!(f1.focal_index, 5);
        assert!(f1.rows[5].is_active);
        assert!(
            f1.rows[5].y > anchor_y + 100.0 && f1.rows[5].y < row5_before,
            "clicked row should start gliding smoothly toward anchor (before={row5_before}, f1={}, anchor={anchor_y})",
            f1.rows[5].y
        );

        let mut y = f1.rows[5].y;
        let mut t = 132.0;
        for _ in 0..70 {
            let f = stage.step(
                FrameInput {
                    playhead_ms: 15_000.0 + (t - 116.0),
                    wall_ms: t,
                    dt_ms: 16.0,
                    is_playing: true,
                    viewport_w: 1000.0,
                    viewport_h: 600.0,
                    force_seek: false,
                },
                Some(&heights),
            );
            y = f.rows[5].y;
            t += 16.0;
        }
        assert!(
            (y - anchor_y).abs() < 2.0,
            "clicked row should converge to anchor (y={y}, anchor={anchor_y})"
        );
    }

    #[test]
    fn mid_song_interlude_dots_sit_equidistant_between_surrounding_rows() {
        let mut style = LyricStyle::default();
        style.line_gap = 40.0;
        let mut stage = LyricStage::new(style, MotionConfig::default());
        stage.load_lines(vec![
            AmllLine {
                words: vec![AmllWord { start_time: 1_000, end_time: 3_000, word: "Before".into() }],
                translated_lyric: String::new(),
                roman_lyric: String::new(),
                start_time: 1_000.0,
                end_time: 3_000.0,
                is_bg: false,
                is_duet: false,
                src_index: 0,
                word_timed: true,
            },
            AmllLine {
                words: vec![AmllWord { start_time: 15_000, end_time: 18_000, word: "After".into() }],
                translated_lyric: String::new(),
                roman_lyric: String::new(),
                start_time: 15_000.0,
                end_time: 18_000.0,
                is_bg: false,
                is_duet: false,
                src_index: 1,
                word_timed: true,
            },
        ]);
        let heights = [60.0_f32, 60.0_f32];
        let mut frame = stage.step(
            FrameInput {
                playhead_ms: 1_500.0,
                wall_ms: 1_500.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1000.0,
                viewport_h: 600.0,
                force_seek: true,
            },
            Some(&heights),
        );
        let mut t = 3_000.0;
        while t < 8_000.0 {
            t += 16.0;
            frame = stage.step(
                FrameInput {
                    playhead_ms: t,
                    wall_ms: t,
                    dt_ms: 16.0,
                    is_playing: true,
                    viewport_w: 1000.0,
                    viewport_h: 600.0,
                    force_seek: false,
                },
                Some(&heights),
            );
        }
        let inter = frame.interlude.expect("mid-song interlude visible");
        let prev_bottom = frame.rows[0].y + frame.rows[0].height;
        let next_top = frame.rows[1].y;
        let gap_above = inter.y - prev_bottom;
        let gap_below = next_top - inter.y;
        assert!(
            (gap_above - gap_below).abs() < 0.5,
            "interlude dots should be vertically centered between rows (above={gap_above}, below={gap_below})"
        );
    }

    #[test]
    fn harmony_row_keeps_full_gap_below_and_wins_interior_hit_test() {
        let mut style = LyricStyle::default();
        style.line_gap = 40.0;
        let mut stage = LyricStage::new(style, MotionConfig::default());
        stage.load_lines(vec![
            AmllLine {
                words: vec![AmllWord { start_time: 1_000, end_time: 5_000, word: "Main line".into() }],
                translated_lyric: String::new(),
                roman_lyric: String::new(),
                start_time: 1_000.0,
                end_time: 5_000.0,
                is_bg: false,
                is_duet: false,
                src_index: 0,
                word_timed: true,
            },
            AmllLine {
                words: vec![AmllWord { start_time: 2_000, end_time: 5_000, word: "Harmony line".into() }],
                translated_lyric: String::new(),
                roman_lyric: String::new(),
                start_time: 2_000.0,
                end_time: 5_000.0,
                is_bg: true,
                is_duet: false,
                src_index: 0,
                word_timed: true,
            },
            AmllLine {
                words: vec![AmllWord { start_time: 5_500, end_time: 9_000, word: "Next main line".into() }],
                translated_lyric: String::new(),
                roman_lyric: String::new(),
                start_time: 5_500.0,
                end_time: 9_000.0,
                is_bg: false,
                is_duet: false,
                src_index: 1,
                word_timed: true,
            },
        ]);
        let heights = [48.0_f32, 34.0_f32, 48.0_f32];
        let frame = stage.step(
            FrameInput {
                playhead_ms: 2_500.0,
                wall_ms: 2_500.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1000.0,
                viewport_h: 600.0,
                force_seek: true,
            },
            Some(&heights),
        );
        let gap_above = frame.rows[1].y - (frame.rows[0].y + frame.rows[0].height);
        let gap_below = frame.rows[2].y - (frame.rows[1].y + frame.rows[1].height);
        assert!(
            (10.0..=18.0).contains(&gap_above),
            "expected harmony top gap in 10..=18px, got {gap_above}"
        );
        assert!(
            (gap_below - 40.0).abs() < 0.5,
            "expected full line_gap below harmony row, got {gap_below}"
        );
        let bg_top_inside = frame.rows[1].y + 2.0;
        assert_eq!(
            LyricStage::hit_test_row_index(&frame, bg_top_inside),
            Some(1),
            "hovering inside harmony row must hit harmony row rather than parent padding"
        );
    }

    #[test]
    fn multi_line_overlap_shifts_scroll_up_to_keep_newest_active_line_visible() {
        let mut style = LyricStyle::default();
        style.anchor_fraction = 0.34;
        style.line_gap = 40.0;
        let mut stage = LyricStage::new(style, MotionConfig::default());
        let mk = |start: f64, end: f64, text: &str, idx: usize| AmllLine {
            words: vec![AmllWord { start_time: start as i64, end_time: end as i64, word: text.into() }],
            translated_lyric: String::new(),
            roman_lyric: String::new(),
            start_time: start,
            end_time: end,
            is_bg: false,
            is_duet: false,
            src_index: idx,
            word_timed: true,
        };
        stage.load_lines(vec![
            mk(1_000.0, 9_000.0, "Line 1", 0),
            mk(2_000.0, 9_000.0, "Line 2", 1),
            mk(3_000.0, 9_000.0, "Line 3", 2),
        ]);
        let heights = [120.0_f32, 120.0, 120.0];
        let f_single = stage.step(
            FrameInput {
                playhead_ms: 1_500.0,
                wall_ms: 1_500.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 800.0,
                viewport_h: 500.0,
                force_seek: true,
            },
            Some(&heights),
        );
        let f_multi = stage.step(
            FrameInput {
                playhead_ms: 3_500.0,
                wall_ms: 3_500.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 800.0,
                viewport_h: 500.0,
                force_seek: true,
            },
            Some(&heights),
        );
        assert!(
            f_multi.scroll_offset > f_single.scroll_offset + 50.0,
            "expected overflow shift: single={} multi={}",
            f_single.scroll_offset,
            f_multi.scroll_offset
        );
    }

    #[test]
    fn multi_line_overlap_uses_spring_wave_without_teleport() {
        let mut style = LyricStyle::default();
        style.anchor_fraction = 0.34;
        style.line_gap = 40.0;
        let mut stage = LyricStage::new(style, MotionConfig::default());
        let mk = |start: f64, end: f64, text: &str, idx: usize| AmllLine {
            words: vec![AmllWord { start_time: start as i64, end_time: end as i64, word: text.into() }],
            translated_lyric: String::new(),
            roman_lyric: String::new(),
            start_time: start,
            end_time: end,
            is_bg: false,
            is_duet: false,
            src_index: idx,
            word_timed: true,
        };
        stage.load_lines(vec![
            mk(1_000.0, 9_000.0, "Line 1", 0),
            mk(2_000.0, 9_000.0, "Line 2", 1),
            mk(3_000.0, 9_000.0, "Line 3", 2),
            mk(12_000.0, 15_000.0, "Upcoming 4", 3),
            mk(15_000.0, 18_000.0, "Upcoming 5", 4),
        ]);
        let heights = [120.0_f32; 5];
        let step_at = |stage: &mut LyricStage, ms: f64, force_seek: bool| {
            stage.step(
                FrameInput {
                    playhead_ms: ms,
                    wall_ms: ms,
                    dt_ms: 16.0,
                    is_playing: true,
                    viewport_w: 800.0,
                    viewport_h: 500.0,
                    force_seek,
                },
                Some(&heights),
            )
        };
        let f_single = step_at(&mut stage, 1_500.0, true);
        let y0_start = f_single.rows[0].y;
        let y4_start = f_single.rows[4].y;

        // First frame after overlap begins (normal playback, NO force_seek):
        // scroll_offset updates immediately, while row Y must spring smoothly instead of teleporting.
        let f1 = step_at(&mut stage, 3_016.0, false);
        let scroll_delta = (f1.scroll_offset - f_single.scroll_offset) as f32;
        assert!(scroll_delta > 50.0, "expected overlap scroll delta, got {scroll_delta}");
        let moved_f1 = y0_start - f1.rows[0].y;
        assert!(
            moved_f1 < scroll_delta * 0.25,
            "row 0 teleported on overlap frame 1: moved={moved_f1} scroll_delta={scroll_delta}"
        );
        // Trailing unlit row lags behind active row via stagger delay.
        let moved_y4_f1 = y4_start - f1.rows[4].y;
        assert!(moved_y4_f1 < moved_f1 + 0.5, "trailing row moved ahead of active row");

        let mut prev_y0 = f1.rows[0].y;
        let mut t = 3_016.0;
        let mut mid_moved_y0 = 0.0;
        let mut mid_moved_y4 = 0.0;
        for step in 0..50 {
            t += 16.0;
            let f = step_at(&mut stage, t, false);
            if step == 4 {
                mid_moved_y0 = y0_start - f.rows[0].y;
                mid_moved_y4 = y4_start - f.rows[4].y;
            }
            prev_y0 = f.rows[0].y;
        }
        assert!(
            mid_moved_y0 > mid_moved_y4 + 1.0,
            "expected wave stagger lag at +80ms: active={mid_moved_y0} trailing={mid_moved_y4}"
        );
        let total_moved = y0_start - prev_y0;
        assert!(
            (total_moved - scroll_delta).abs() < 4.0,
            "expected spring to converge to scroll delta: total_moved={total_moved} scroll_delta={scroll_delta}"
        );
    }

    #[test]
    fn partial_held_syllable_promotes_entire_latin_word_emphasis() {
        let mut split_stage = LyricStage::new(LyricStyle::default(), MotionConfig::default());
        split_stage.load_lines(vec![AmllLine {
            words: vec![
                AmllWord { start_time: 1_000, end_time: 1_120, word: "e".into() },
                AmllWord { start_time: 1_120, end_time: 2_300, word: "nou".into() },
                AmllWord { start_time: 2_300, end_time: 2_480, word: "gh?".into() },
            ],
            translated_lyric: String::new(),
            roman_lyric: String::new(),
            start_time: 1_000.0,
            end_time: 2_480.0,
            is_bg: false,
            is_duet: false,
            src_index: 0,
            word_timed: true,
        }]);

        let mut single_stage = LyricStage::new(LyricStyle::default(), MotionConfig::default());
        single_stage.load_lines(vec![AmllLine {
            words: vec![AmllWord { start_time: 1_000, end_time: 2_480, word: "enough?".into() }],
            translated_lyric: String::new(),
            roman_lyric: String::new(),
            start_time: 1_000.0,
            end_time: 2_480.0,
            is_bg: false,
            is_duet: false,
            src_index: 0,
            word_timed: true,
        }]);

        let input = FrameInput {
            playhead_ms: 1_750.0,
            wall_ms: 1_750.0,
            dt_ms: 16.0,
            is_playing: true,
            viewport_w: 800.0,
            viewport_h: 500.0,
            force_seek: true,
        };
        let split_frame = split_stage.step(input, Some(&[120.0]));
        let single_frame = single_stage.step(input, Some(&[120.0]));

        let ws = &split_frame.rows[0].words;
        assert_eq!(ws.len(), 3);
        assert_eq!(ws[0].char_emphasis.len(), 1);
        assert_eq!(ws[1].char_emphasis.len(), 3);
        assert_eq!(ws[2].char_emphasis.len(), 3);

        // Concatenated per-character emphasis across `e`+`nou`+`gh?` must match
        // single-token `"enough?"` identically (same wave, spread, lift, scale, glow).
        let split_chars: Vec<_> = ws.iter().flat_map(|w| w.char_emphasis.iter()).collect();
        let single_chars = &single_frame.rows[0].words[0].char_emphasis;
        assert_eq!(split_chars.len(), single_chars.len());
        for (a, b) in split_chars.iter().zip(single_chars.iter()) {
            assert!((a.shift_x_em - b.shift_x_em).abs() < 1e-5);
            assert!((a.lift_em - b.lift_em).abs() < 1e-5);
            assert!((a.scale - b.scale).abs() < 1e-5);
            assert!((a.glow_alpha - b.glow_alpha).abs() < 1e-5);
        }
        // Trailing `?` stays calm.
        assert_eq!(split_chars.last().unwrap().glow_alpha, 0.0);
    }

    #[test]
    fn interlude_blur_increases_monotonically_away_from_breathing_dots() {
        let doc = LyricDoc {
            title: "Interlude Blur".into(),
            lines: vec![
                LyricLine { start: Some(10_000), end: Some(13_000), text: "Line 0".into(), ..Default::default() },
                LyricLine { start: Some(13_000), end: Some(16_000), text: "Line 1".into(), ..Default::default() },
                LyricLine { start: Some(26_000), end: Some(29_000), text: "Line 2".into(), ..Default::default() },
                LyricLine { start: Some(29_000), end: Some(32_000), text: "Line 3".into(), ..Default::default() },
                LyricLine { start: Some(32_000), end: Some(35_000), text: "Line 4".into(), ..Default::default() },
            ],
            ..Default::default()
        };
        let motion = MotionConfig {
            enable_blur: true,
            ..MotionConfig::default()
        };
        let mut stage = LyricStage::new(LyricStyle::default(), motion);
        stage.load_doc(&doc);

        // Intro interlude before row 0 (`anchor = -1`): step a few frames so dots fade in
        // and blur springs settle; row 0 must be clearer than row 1 < row 2.
        let mut intro = stage.step(
            FrameInput {
                playhead_ms: 4_000.0,
                wall_ms: 4_000.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1280.0,
                viewport_h: 720.0,
                force_seek: true,
            },
            None,
        );
        for step in 1..=60 {
            let t = 4_000.0 + step as f64 * 16.0;
            intro = stage.step(
                FrameInput {
                    playhead_ms: t,
                    wall_ms: t,
                    dt_ms: 16.0,
                    is_playing: true,
                    viewport_w: 1280.0,
                    viewport_h: 720.0,
                    force_seek: false,
                },
                None,
            );
        }
        assert!(intro.interlude.is_some());
        assert!(
            intro.rows[0].blur_px < intro.rows[1].blur_px
                && intro.rows[1].blur_px < intro.rows[2].blur_px,
            "intro blur must increase away from breathing dots: {:?}",
            [intro.rows[0].blur_px, intro.rows[1].blur_px, intro.rows[2].blur_px]
        );

        // Mid-song interlude between row 1 and row 2 (`anchor = 1`):
        // below dots: row 2 < row 3 < row 4; above dots: row 1 < row 0.
        let mut mid = stage.step(
            FrameInput {
                playhead_ms: 20_000.0,
                wall_ms: 20_000.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1280.0,
                viewport_h: 720.0,
                force_seek: true,
            },
            None,
        );
        for step in 1..=60 {
            let t = 20_000.0 + step as f64 * 16.0;
            mid = stage.step(
                FrameInput {
                    playhead_ms: t,
                    wall_ms: t,
                    dt_ms: 16.0,
                    is_playing: true,
                    viewport_w: 1280.0,
                    viewport_h: 720.0,
                    force_seek: false,
                },
                None,
            );
        }
        assert!(mid.interlude.is_some());
        assert!(
            mid.rows[2].blur_px < mid.rows[3].blur_px
                && mid.rows[3].blur_px < mid.rows[4].blur_px,
            "upcoming blur below mid-song dots must increase monotonically: {:?}",
            [mid.rows[2].blur_px, mid.rows[3].blur_px, mid.rows[4].blur_px]
        );
        assert!(
            mid.rows[1].blur_px < mid.rows[0].blur_px,
            "passed blur above mid-song dots must increase monotonically: {:?}",
            [mid.rows[1].blur_px, mid.rows[0].blur_px]
        );
    }

    #[test]
    fn long_syllable_emphasis_finishes_naturally_after_row_is_pushed_out() {
        let doc = LyricDoc {
            title: "LongTail".into(),
            lines: vec![
                LyricLine {
                    start: Some(0),
                    end: Some(2000),
                    text: "Hold forever".into(),
                    words: vec![
                        Word { start: Some(0), end: Some(400), text: "Hold ".into() },
                        Word { start: Some(400), end: Some(2000), text: "forever".into() },
                    ],
                    ..Default::default()
                },
                LyricLine {
                    start: Some(2000),
                    end: Some(4000),
                    text: "Next line".into(),
                    words: vec![
                        Word { start: Some(2000), end: Some(4000), text: "Next line".into() },
                    ],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let mut stage = LyricStage::new(LyricStyle::default(), MotionConfig::default());
        stage.load_doc(&doc);

        // Advance past row 0's end (`2000ms`) into row 1 (`2300ms`) so row 0 is pushed out
        // (`is_active == false`), while its last held syllable (`400..2000`, tail `640ms`)
        // still has 340ms of natural settle remaining.
        let mut frame = stage.step(
            FrameInput {
                playhead_ms: 1900.0,
                wall_ms: 1900.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1280.0,
                viewport_h: 720.0,
                force_seek: true,
            },
            None,
        );
        for step in 1..=25 {
            let t = 1900.0 + step as f64 * 16.0;
            frame = stage.step(
                FrameInput {
                    playhead_ms: t,
                    wall_ms: t,
                    dt_ms: 16.0,
                    is_playing: true,
                    viewport_w: 1280.0,
                    viewport_h: 720.0,
                    force_seek: false,
                },
                None,
            );
        }
        assert!(!frame.rows[0].is_active, "row 0 should already be pushed out");
        let w = &frame.rows[0].words[1];
        assert!(
            w.scale > 1.001 && w.lift_em < -0.001 && !w.char_emphasis.is_empty(),
            "held syllable should still be smoothly settling after line end: scale={} lift={} chars={}",
            w.scale,
            w.lift_em,
            w.char_emphasis.len()
        );

        // After the full tail (`2640ms+`), emphasis settles cleanly back to rest.
        let settled = stage.step(
            FrameInput {
                playhead_ms: 2800.0,
                wall_ms: 2800.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 1280.0,
                viewport_h: 720.0,
                force_seek: false,
            },
            None,
        );
        let ws = &settled.rows[0].words[1];
        assert!((ws.scale - 1.0).abs() < 1e-4 && ws.char_emphasis.is_empty());
    }

    #[test]
    fn toggling_show_translation_animates_row_positions_and_opacity_smoothly() {
        let doc = LyricDoc {
            title: "TransAnim".into(),
            lines: vec![
                LyricLine {
                    start: Some(0),
                    end: Some(4000),
                    text: "Hello world".into(),
                    trans: "你好世界".into(),
                    words: vec![Word { start: Some(0), end: Some(4000), text: "Hello world".into() }],
                    ..Default::default()
                },
                LyricLine {
                    start: Some(4000),
                    end: Some(8000),
                    text: "Second line".into(),
                    trans: "第二行".into(),
                    words: vec![Word { start: Some(4000), end: Some(8000), text: "Second line".into() }],
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let mut stage = LyricStage::new(LyricStyle::default(), MotionConfig::default());
        stage.load_doc(&doc);

        let initial = stage.step(
            FrameInput {
                playhead_ms: 1000.0,
                wall_ms: 1000.0,
                dt_ms: 16.0,
                is_playing: false,
                viewport_w: 1280.0,
                viewport_h: 720.0,
                force_seek: true,
            },
            None,
        );
        let y1_with_trans = initial.rows[1].y;
        assert!(initial.trans_reveal > 0.99);
        assert!(initial.rows[0].trans_alpha > 0.5);

        // Toggle translation OFF and step 2 frames: row 1 must move smoothly (not teleport)
        // and translation opacity must fade partway rather than snapping straight to 0.
        stage.style.show_translation = false;
        let mid = stage.step(
            FrameInput {
                playhead_ms: 1000.0,
                wall_ms: 1032.0,
                dt_ms: 32.0,
                is_playing: false,
                viewport_w: 1280.0,
                viewport_h: 720.0,
                force_seek: false,
            },
            None,
        );
        assert!(mid.is_animating);
        assert!(mid.trans_reveal > 0.05 && mid.trans_reveal < 0.99);
        assert!(mid.rows[0].trans_alpha > 0.02);

        let mut end = mid.clone();
        for step in 1..=60 {
            end = stage.step(
                FrameInput {
                    playhead_ms: 1000.0,
                    wall_ms: 1032.0 + step as f64 * 16.0,
                    dt_ms: 16.0,
                    is_playing: false,
                    viewport_w: 1280.0,
                    viewport_h: 720.0,
                    force_seek: false,
                },
                None,
            );
        }
        assert!(end.rows[1].y < y1_with_trans - 5.0, "row 1 should collapse upward");
        assert!(
            mid.rows[1].y > end.rows[1].y + 1.0 && mid.rows[1].y < y1_with_trans,
            "row 1 should animate partway rather than teleporting: start={y1_with_trans} mid={} end={}",
            mid.rows[1].y,
            end.rows[1].y
        );
        assert!(end.rows[0].trans_alpha < 0.01);
    }
