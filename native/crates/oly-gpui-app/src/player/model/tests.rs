//! Unit tests for Display profiles, Fusion/Classic/compact layout, and row/follow motion.

use super::*;

#[cfg(test)]
mod profile_and_bg_tests {
    use super::*;
    use oly_contracts::AmllWord;

    #[test]
    fn strip_outer_parens_on_bg_rows_preserves_inner_and_paired_groups() {
        let amll = vec![
            AmllLine {
                words: vec![
                    AmllWord { word: "(".into(), start_time: 100, end_time: 120 },
                    AmllWord { word: "Ooh".into(), start_time: 120, end_time: 400 },
                    AmllWord { word: ")".into(), start_time: 400, end_time: 420 },
                ],
                start_time: 100.0,
                end_time: 420.0,
                translated_lyric: "（喔）".into(),
                roman_lyric: String::new(),
                is_bg: true,
                is_duet: false,
                src_index: 0,
                word_timed: true,
            },
            AmllLine {
                words: vec![
                    AmllWord { word: "(A) ".into(), start_time: 500, end_time: 700 },
                    AmllWord { word: "(B)".into(), start_time: 700, end_time: 900 },
                ],
                start_time: 500.0,
                end_time: 900.0,
                translated_lyric: String::new(),
                roman_lyric: String::new(),
                is_bg: true,
                is_duet: false,
                src_index: 1,
                word_timed: true,
            },
            AmllLine {
                words: vec![
                    AmllWord { word: "(Main line)".into(), start_time: 1000, end_time: 1500 },
                ],
                start_time: 1000.0,
                end_time: 1500.0,
                translated_lyric: "(主唱)".into(),
                roman_lyric: String::new(),
                is_bg: false,
                is_duet: false,
                src_index: 2,
                word_timed: true,
            },
        ];
        let rows = rows_from(&amll);
        assert_eq!(rows.len(), 3);
        assert_eq!(rows[0].text, "Ooh");
        assert_eq!(rows[0].words, vec![("Ooh".into(), 120, 400)]);
        assert_eq!(rows[0].translation, "喔");
        assert_eq!(rows[1].text, "(A) (B)");
        assert_eq!(rows[2].text, "(Main line)");
        assert_eq!(rows[2].translation, "(主唱)");
    }

    #[test]
    fn from_config_for_keeps_cover_and_mini_profiles_separate() {
        let cfg = serde_json::json!({
            "display": {
                "showCover": true,
                "fontSize": 32,
                "typeProfiles": {
                    "cover": { "fontSize": 40, "playingLineTopOffset": 42 },
                    "mini": { "fontSize": 18, "playingLineTopOffset": 50 }
                }
            }
        });
        let win_d = Display::from_config_for(&cfg, "cover");
        let mini_d = Display::from_config_for(&cfg, "mini");
        assert_eq!(win_d.font_size, 40.0);
        assert_eq!(mini_d.font_size, 18.0);
        assert_eq!(win_d.top_offset, 42.0);
        assert_eq!(mini_d.top_offset, 50.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn display() -> Display {
        let mut d = Display::default();
        d.cover_layout = CoverLayout::Classic;
        d
    }

    #[test]
    fn fusion_layout_enlarges_poster_lowers_controls_and_keeps_lyrics_clear() {
        let d = Display::default();
        assert_eq!(d.cover_layout, CoverLayout::Fusion);
        assert!(d.uses_fusion());
        let m = metrics(1920.0, 1080.0, (1920.0, 1080.0), true, &d);
        assert!(
            m.lyrics.x >= 1920.0 * 0.50 && m.lyrics.x <= 1920.0 * 0.535,
            "lyrics_x={}",
            m.lyrics.x
        );
        assert!(m.lyrics.w >= 1920.0 * 0.42, "lyrics_w={}", m.lyrics.w);
        assert!(m.toolbar.bottom() <= 1080.0 && m.toolbar.y >= 1080.0 * 0.85);
        assert!(m.cover_meta_top >= 1080.0 * 0.72 && m.cover_meta_top < m.progress.y);
        assert!(m.progress.right() < m.lyrics.x);

        // Narrow window guard: controls and lyrics must never overlap.
        let narrow = metrics(760.0, 500.0, (1920.0, 1080.0), false, &d);
        assert!(narrow.progress.right() < narrow.lyrics.x);
        assert!(narrow.lyrics.w >= 120.0);
    }

    #[test]
    fn extended_layout_parses_and_enables_fusion_pipeline() {
        let cfg = serde_json::json!({
            "display": {
                "coverLayout": "fusion",
                "fusionStyle": "extended",
                "windowBackground": "immersion",
                "showCover": true
            }
        });
        let d = Display::from_config(&cfg);
        assert_eq!(d.fusion_style, FusionStyle::Extended);
        assert!(d.uses_fusion());
        assert!(d.uses_extended_glass());
        // Turning off fusion cover (classic) disables extended glass while keeping fusionStyle preference.
        let classic = Display::from_config(&serde_json::json!({
            "display": { "coverLayout": "classic", "fusionStyle": "extended" }
        }));
        assert_eq!(classic.fusion_style, FusionStyle::Extended);
        assert!(!classic.uses_extended_glass());
        let fusion_only = Display::from_config(&serde_json::json!({
            "display": { "coverLayout": "fusion", "fusionStyle": "fusion" }
        }));
        assert!(!fusion_only.uses_extended_glass());
        let legacy_override = Display::from_config(&serde_json::json!({
            "display": { "coverLayout": "extended", "fusionStyle": "fusion" }
        }));
        assert_eq!(legacy_override.fusion_style, FusionStyle::Fusion);
        assert!(!legacy_override.uses_extended_glass());
        assert!(Display::default().uses_extended_glass());
    }

    #[test]
    fn extreme_numeric_config_values_clamp_to_finite_ranges() {
        let d = Display::from_config(&serde_json::json!({
            "display": {
                "lineRadius": 1e300,
                "fontWeight": 1e300,
                "letterSpacing": -1e300,
                "edgeFeather": 1e300,
                "playingLineTopOffset": 1e300,
                "innerGap": 1e300,
                "longSyllableThreshold": 1e300
            }
        }));
        assert!(d.line_radius.is_finite() && d.line_radius <= 64.0);
        assert!(d.weight.is_finite() && (100.0..=900.0).contains(&d.weight));
        assert!(d.letter_spacing_em.is_finite() && (-0.2..=1.0).contains(&d.letter_spacing_em));
        assert!(d.edge_feather.is_finite() && d.edge_feather <= 512.0);
        assert!(d.top_offset.is_finite() && (-200.0..=400.0).contains(&d.top_offset));
        assert!(d.inner_gap.is_finite() && d.inner_gap <= 4.0);
        assert!((0..=60_000).contains(&d.long_syllable));
    }

    #[test]
    fn romanization_visibility_and_font_scale_control_row_geometry() {
        let mut d = Display::from_config(&serde_json::json!({"showRomanization": false, "romanFontScale": 75, "phoneticLyricsOpacity": 65, "blurMax": true}));
        let m = metrics(1920.0,1080.0,(1920.0,1080.0),true,&d);
        assert_eq!(roman_height(true,&m,&d,false),0.0);
        d.show_romanization = true;
        assert!((roman_height(true,&m,&d,false) - m.font*0.75*1.5).abs() < 0.001);
        assert_eq!(roman_height(false,&m,&d,false),0.0);
        assert_eq!(d.phonetic_opacity,0.65);
        assert!(d.blur_max);
    }

    #[test]
    fn config_uses_active_profile_and_legacy_font_inheritance() {
        let config: serde_json::Value = oly_core::config::default_config();
        let cover = Display::from_config(&config);
        assert_eq!((cover.font_size, cover.top_offset, cover.weight), (100.0, 30.0, 650.0));
        assert_eq!((cover.line_gap, cover.inner_gap), (0.02, 0.2));
        let mut no_cover = config;
        no_cover["display"]["showCover"] = serde_json::json!(false);
        let no_cover = Display::from_config(&no_cover);
        assert_eq!((no_cover.font_size, no_cover.top_offset, no_cover.trans_font_size), (100.0, 18.0, 90.0));
        assert!(!no_cover.enable_scale && no_cover.hide_passed_lines);
        let inherited = Display::from_config(&serde_json::json!({"display": {"fontFamily": "宋体", "transFontFamily": "", "playingLineTopOffset": 1}}));
        assert_eq!(inherited.font_family, "宋体");
        assert_eq!(inherited.trans_font_family, "宋体");
        assert_eq!(inherited.top_offset, 42.0);
    }

    #[test]
    fn hiding_the_cover_only_collapses_the_artwork_slot() {
        // `[data-show-cover='false']` zeroes `--wide-art-height` only. The
        // column, the lyric column, the progress bar and the transport keep
        // their widths; the cover box keeps its width but loses its height and
        // moves down by the 20px flex gap.
        let with = metrics(1272.0, 843.0, (1920.0, 1080.0), false, &display());
        let mut d = display();
        d.show_cover = false;
        let without = metrics(1272.0, 843.0, (1920.0, 1080.0), false, &d);
        assert!(with.art_height > 0.0);
        assert_eq!(without.art_height, 0.0);
        assert!((without.column - with.column).abs() < 0.01);
        assert!((without.lyrics.x - (1272.0 - without.lyrics.right())).abs() < 0.01);
        assert!(without.lyrics.x > 60.0 && without.lyrics.w <= 1080.0);
        assert!((without.progress.w - with.progress.w).abs() < 0.01);
        assert!((without.toolbar.w - with.toolbar.w).abs() < 0.01);
        assert!((without.cover.w - with.cover.w).abs() < 0.01);
        assert_eq!(without.cover.h, 0.0);
        assert!((without.cover.y - (with.cover.y + 20.0 * with.ui_scale)).abs() < 0.01);
        assert!((without.progress.y - (with.cover.y + 102.0 * with.ui_scale)).abs() < 0.01);
        assert!((without.toolbar.y - (with.cover.y + 156.0 * with.ui_scale)).abs() < 0.01);
        assert!((without.cover_meta_top - (without.cover.y + 12.0 * with.ui_scale)).abs() < 0.01);
        assert!((with.cover_meta_top - (with.cover.bottom() + 24.0 * with.ui_scale)).abs() < 0.01);
    }

    #[test]
    fn extract_cover_accent_picks_saturated_color() {
        let mut rgba = vec![0u8; 16 * 16 * 4];
        for px in rgba.chunks_exact_mut(4) {
            px[0] = 240;
            px[1] = 110;
            px[2] = 30;
            px[3] = 255;
        }
        let hex = extract_cover_accent(&rgba, 16, 16).expect("accent");
        assert_ne!(hex, 0);
    }

    #[test]
    fn each_spring_feel_matches_the_adapter_constants_without_compounding() {
        for (name, mass, damping, stiffness) in [("soft",0.99,21.75,55.8),("standard",0.9,15.0,90.0),("lively",0.9,10.8,135.0)] {
            let d = Display::from_config(&serde_json::json!({"springFeel": name}));
            let p = d.spring_params();
            assert_eq!((p.mass,p.damping,p.stiffness), (mass,damping,stiffness));
            assert_eq!(p, d.spring_params());
        }
    }

    #[test]
    fn disabled_spring_preserves_manual_browsing_before_snapping_to_follow() {
        let mut follow = FollowMotion::default();
        let params = Display::default().spring_params();
        assert_eq!(follow.step_configured(0.0, 100.0, false, 4.0, None, false, params), 100.0);
        assert_eq!(follow.step_configured(-200.0, 100.0, true, 4.0, None, false, params), -200.0);
        assert_eq!(follow.step_configured(-200.0, 100.0, false, 400.0, None, false, params), -200.0);
        assert_eq!(follow.step_configured(-200.0, 100.0, false, 200.0, None, false, params), 100.0);
    }

    #[test]
    fn live_font_percent_and_em_spacing_follow_adapter_css() {
        assert!((font_px(1920.0, 1080.0, 100.0) - 54.0).abs() < 0.001);
        let mut d = display();
        d.line_gap = 0.1;
        d.inner_gap = 0.4;
        let m = metrics(1920.0, 1080.0, (1920.0, 1080.0), true, &d);
        let expected = m.line_height + m.font * 1.3 + m.trans_height + m.trans_font * 0.4;
        assert!((row_height(1, true, &m, &d, false) - expected).abs() < 0.001);
    }
    #[test]
    fn the_frozen_region_table_is_reproduced() {
        let full = metrics(1920.0, 1080.0, (1920.0, 1080.0), true, &display());
        assert!((full.cover.x - 120.0).abs() < 0.01);
        assert!((full.cover.w - 600.0).abs() < 0.01);
        assert!((full.lyrics.x - 842.0).abs() < 0.01);
        assert!((full.lyrics.w - 1024.0).abs() < 0.01);
        assert!((full.lyrics.y - 86.390625).abs() < 0.01);

        let win_med = metrics(1272.0, 843.0, (1920.0, 1080.0), false, &display());
        assert!(win_med.cover.w > 420.0 && win_med.cover.w < 470.0);
        assert!(((win_med.lyrics.h / win_med.font) - (full.lyrics.h / full.font)).abs() < 0.01);
        assert!(win_med.toolbar.bottom() <= 843.0);

        let win_small = metrics(800.0, 500.0, (1920.0, 1080.0), false, &display());
        assert!(win_small.cover.w < win_med.cover.w);
        assert!(((win_small.lyrics.h / win_small.font) - (full.lyrics.h / full.font)).abs() < 0.01);
        assert!(win_small.toolbar.bottom() <= 500.0);
    }

    #[test]
    fn the_font_chain_matches_the_three_measured_sizes() {
        assert!((font_px(1920.0, 1080.0, 95.0) - 51.3).abs() < 0.01);
        assert!((font_px(1272.0, 843.0, 95.0) - 40.0425).abs() < 0.02);
        assert!((font_px(800.0, 500.0, 95.0) - 23.75).abs() < 0.01);
    }

    #[test]
    fn a_smaller_settings_font_scales_the_chain_rather_than_the_window() {
        let full = font_px(1920.0, 1080.0, 68.0);
        let half = font_px(1920.0, 1080.0, 34.0);
        assert!((half - full * 0.5).abs() < 0.01);
    }

    #[test]
    fn the_mask_fade_is_half_the_line_height() {
        let d = display();
        let m = metrics(1920.0, 1080.0, (1920.0, 1080.0), true, &d);
        assert!((m.line_height * d.word_fade - 54.0 * 1.2 * 0.5).abs() < 0.01);
    }

    #[test]
    fn glow_only_fires_for_held_notes_and_peaks_in_the_middle() {
        assert_eq!(glow_alpha(999, 0.5), 0.0);
        let mid = glow_alpha(1500, 0.5);
        assert!(mid > 0.7 && mid <= 0.75, "{mid}");
        assert!(glow_alpha(1500, 0.0) < 0.01);
        assert!(glow_alpha(1500, 1.0) < 0.01);
    }

    #[test]
    fn a_playing_row_sweeps_and_a_passed_row_does_not() {
        let rows = vec![Row {
            text: "All".into(),
            words: vec![("All".into(), 0, 1000)],
            start_ms: 0.0,
            end_ms: 1000.0,
            is_bg: false,
            word_timed: true,
            is_duet: false,
            group: 0,
            translation: String::new(),
            romanization: String::new(),
        }];
        let d = display();
        let light = row_light(&rows[0], 500.0, true, false, &d);
        assert_eq!(light.sweep.as_deref(), Some(&[0.5f32][..]));
        let passed = row_light(&rows[0], 1500.0, false, false, &d);
        assert!(passed.sweep.is_none());
        assert_eq!(passed.dark, passed.bright);
    }

    #[test]
    fn the_active_row_stays_on_the_last_started_row_between_lines() {
        let mk = |start: f64, end: f64| Row {
            text: "x".into(),
            words: vec![("x".into(), start as i64, end as i64)],
            start_ms: start,
            end_ms: end,
            is_bg: false,
            word_timed: true,
            is_duet: false,
            group: 0,
            translation: String::new(),
            romanization: String::new(),
        };
        let rows = vec![mk(0.0, 100.0), mk(200.0, 300.0)];
        assert_eq!(active_row(&rows, 50.0), Some(0));
        assert_eq!(active_row(&rows, 150.0), Some(0));
        assert_eq!(active_row(&rows, 250.0), Some(1));
        assert_eq!(active_row(&rows, 999.0), Some(1));
    }

    #[test]
    fn each_row_keeps_its_own_translation_and_harmony_retains_bg_trans() {
        let lines = vec![
            AmllLine {
                words: vec![oly_contracts::AmllWord {
                    start_time: 0,
                    end_time: 100,
                    word: "a".into(),
                }],
                translated_lyric: "主译".into(),
                roman_lyric: "pinyin".into(),
                start_time: 0.0,
                end_time: 100.0,
                is_bg: false,
                is_duet: false,
                src_index: 3,
                word_timed: true,
            },
            AmllLine {
                words: vec![oly_contracts::AmllWord {
                    start_time: 0,
                    end_time: 100,
                    word: "b".into(),
                }],
                translated_lyric: "和声译".into(),
                roman_lyric: String::new(),
                start_time: 0.0,
                end_time: 100.0,
                is_bg: true,
                is_duet: false,
                src_index: 3,
                word_timed: true,
            },
        ];
        let rows = rows_from(&lines);
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].romanization, "pinyin");
        assert_eq!(rows[0].translation, "主译");
        assert_eq!(rows[1].translation, "和声译");
    }

    #[test]
    fn group_geometry_inserts_interlude_and_reaches_bottom_credits() {
        use oly_core::timeline::FocalTarget;
        let heights = [60.0f32, 80.0];
        let g = group_geometry(&heights, FocalTarget::Interlude(0), 200.0, Some((0, 40.0)), true);
        assert_eq!(g.tops, vec![0.0, 100.0]);
        assert_eq!(g.interlude_top, Some(60.0));
        assert_eq!(g.bottom_top, 180.0);
        assert_eq!(g.focal_top, 60.0);
        assert_eq!(g.tops[1] + g.follow_target(), 240.0);

        let end = group_geometry(&heights, FocalTarget::Bottom, 200.0, None, true);
        assert_eq!(end.focal_top, 140.0);
        assert!(end.follow_target() >= end.min && end.follow_target() <= end.max);
    }

    #[test]
    fn the_scroll_range_keeps_the_focal_row_reachable() {
        let heights = [100.0f32; 10];
        let g = row_geometry(&heights, 5, 200.0, 600.0);
        assert_eq!(g.total, 1000.0);
        assert_eq!(g.focal_top, 500.0);
        assert!(g.max > 0.0);
        // With no user displacement the focal row sits on the anchor.
        let focal_screen = g.tops[5] - g.focal_top + 200.0;
        assert!((focal_screen - 200.0).abs() < 0.01);
    }
    #[test]
    fn browsing_bounds_do_not_move_when_the_current_line_changes() {
        let a = row_geometry(&[100.0; 10], 0, 200.0, 600.0);
        let b = row_geometry(&[100.0; 10], 7, 200.0, 600.0);
        assert_eq!((a.min, a.max), (b.min, b.max));
        assert!(a.min <= -700.0 && a.max >= 200.0);
    }

    #[test]
    fn automatic_target_moves_up_by_the_height_of_each_passed_row() {
        let a = row_geometry(&[100.0; 10], 0, 200.0, 600.0);
        let b = row_geometry(&[100.0; 10], 5, 200.0, 600.0);
        assert_eq!(a.follow_target(), 200.0);
        assert_eq!(b.follow_target(), -300.0);
        assert_eq!(b.tops[5] + b.follow_target(), 200.0);
    }

    #[test]
    fn following_never_fights_a_gesture_and_waits_before_returning() {
        let mut f = FollowMotion::default();
        assert_eq!(f.step(0.0, 200.0, false, 4.0, None), 200.0);
        for _ in 0..200 { assert_eq!(f.step(-400.0, 100.0, true, 4.0, None), -400.0); }
        for _ in 0..100 { assert_eq!(f.step(-400.0, 100.0, false, 4.0, None), -400.0); }
        for _ in 0..600 { f.step(-400.0, 100.0, false, 4.0, None); }
        assert!((f.spring.unwrap().position() - 100.0).abs() < 0.1);
    }

    #[test]
    fn row_cascade_waits_while_manual_motion_is_immediate() {
        let params = oly_core::scroll::SpringParams::new(170.0,28.0);
        let mut a = RowMotion::new(0.0);
        let mut b = RowMotion::new(0.0);
        for _ in 0..8 {
            a.step(-100.0,false,0.0,4.0,params);
            b.step(-100.0,false,0.05,4.0,params);
        }
        assert!(a.spring.position() < -1.0);
        assert_eq!(b.spring.position(),0.0);
        assert_eq!(b.step(80.0,true,0.05,4.0,params),80.0);
    }

    #[test]
    fn delayed_rows_keep_frames_alive_and_direct_motion_cancels_the_queue() {
        let mut row = RowMotion::new(0.0);
        assert!(!row.pending());
        row.step(100.0,false,0.1,4.0,oly_core::scroll::SpringParams::default());
        assert!(row.pending());
        row.step(30.0,true,0.0,4.0,oly_core::scroll::SpringParams::default());
        assert!(!row.pending());
        assert_eq!(row.step(30.0,false,0.0,500.0,oly_core::scroll::SpringParams::default()),30.0);
    }

    #[test]
    fn paused_and_active_rows_are_full_size_while_playing_neighbors_recede() {
        assert_eq!(line_scale_target(true,true,false),100.0);
        assert_eq!(line_scale_target(false,true,false),97.0);
        assert_eq!(line_scale_target(false,true,true),75.0);
        assert_eq!(line_scale_target(false,false,true),100.0);
    }

}

#[cfg(test)] mod viewport_tests {
 use super::*;
 #[test] fn text_width_and_padding_stay_inside_the_legacy_host(){let host=Box4::new(580.,67.,660.,709.);let mut d=Display::default();d.line_padding_x=Some(1.);d.line_width_aspect=0.7;let a=lyric_content(host,40.,1272.,&d);d.align_right=true;let b=lyric_content(host,40.,1272.,&d);assert_eq!(a.y,host.y);assert_eq!(a.h,host.h);assert_eq!(a.w,b.w);assert!(a.x>=host.x&&b.right()<=host.right());assert!(b.x>a.x);}
}

#[cfg(test)] mod compact_parity_tests {
 use super::*;
 #[test] fn compact_header_and_transport_follow_reference_css() {
 let d=Display::default();let mini=compact_metrics(380.,176.,false,&d);let lyrics=compact_metrics(380.,650.,true,&d);
 assert_eq!(mini.cover,Box4::new(16.,16.,56.,56.));assert_eq!(mini.cover,lyrics.cover);
 assert_eq!(mini.toolbar.y,86.);assert_eq!(mini.progress.y,137.);
 assert_eq!(lyrics.lyric_viewport,Box4::new(12.,104.,356.,518.));
 assert_eq!(lyrics.toolbar.bottom(),596.);assert_eq!(lyrics.progress.y,490.);
 }

 #[test] fn effective_field_matches_effective_json_for_all_profiles() {
  let cfg = serde_json::json!({
   "display": {
    "showCover": false,
    "fontSize": 100,
    "playingLineTopOffset": 12.0,
    "typeProfiles": {
     "cover": { "fontSize": 125, "playingLineTopOffset": 44.0 },
     "nocover": { "fontSize": 88 },
     "mini": { "fontSize": 72, "lineGap": 1.4 }
    }
   }
  });
  for profile in [None, Some("cover"), Some("nocover"), Some("mini")] {
   let full = Display::effective_json_for(&cfg, profile);
   for field in ["showCover", "fontSize", "playingLineTopOffset", "lineGap", "missingField"] {
    let expected = full.get(field).cloned().unwrap_or(serde_json::Value::Null);
    assert_eq!(Display::effective_field_for(&cfg, profile, field), expected, "profile={profile:?} field={field}");
   }
  }
 }

 #[test] fn font_size_and_trans_font_size_scale_independently() {
  for layout in [CoverLayout::Classic, CoverLayout::Fusion] {
   let base = Display { cover_layout: layout, font_size: 100.0, trans_font_size: 100.0, ..Default::default() };
   let bigger_orig = Display { font_size: 160.0, ..base };
   let bigger_trans = Display { trans_font_size: 150.0, ..base };
   let m0 = metrics(1280.0, 840.0, (1920.0, 1080.0), false, &base);
   let m1 = metrics(1280.0, 840.0, (1920.0, 1080.0), false, &bigger_orig);
   let m2 = metrics(1280.0, 840.0, (1920.0, 1080.0), false, &bigger_trans);
   assert!(m1.font > m0.font);
   assert!((m1.trans_font - m0.trans_font).abs() < 1e-4, "layout={layout:?}");
   assert!((m2.font - m0.font).abs() < 1e-4, "layout={layout:?}");
   assert!(m2.trans_font > m0.trans_font);
  }
  let base = Display { font_size: 100.0, trans_font_size: 100.0, ..Default::default() };
  let bigger_orig = Display { font_size: 160.0, ..base };
  let c0 = compact_metrics(380.0, 650.0, true, &base);
  let c1 = compact_metrics(380.0, 650.0, true, &bigger_orig);
  assert!(c1.font > c0.font);
  assert!((c1.trans_font - c0.trans_font).abs() < 1e-4);
 }

 #[test]
 fn max_fps_parsing_and_effective_interval_respect_display_refresh() {
  assert_eq!(Display::default().max_fps, DEFAULT_MAX_FPS);
  assert_eq!(parse_max_fps(Some(&serde_json::json!("60"))), 60);
  assert_eq!(parse_max_fps(Some(&serde_json::json!(144))), 144);
  assert_eq!(parse_max_fps(Some(&serde_json::json!("bad"))), DEFAULT_MAX_FPS);
  assert_eq!(parse_max_fps(Some(&serde_json::json!(5))), 15);

  let hz_60 = Some(std::time::Duration::from_secs_f64(1.0 / 60.0));
  let hz_144 = Some(std::time::Duration::from_secs_f64(1.0 / 144.0));
  let hz_240 = Some(std::time::Duration::from_secs_f64(1.0 / 240.0));
  let hz_600 = Some(std::time::Duration::from_secs_f64(1.0 / 600.0));
  // Caps at or above native refresh (including 59.94/60 drift) defer to DWM VSync.
  assert!(effective_frame_interval(600, hz_60).is_none());
  assert!(effective_frame_interval(60, hz_60).is_none());
  assert!(effective_frame_interval(144, hz_144).is_none());
  assert!(effective_frame_interval(240, hz_240).is_none());
  assert!(effective_frame_interval(600, hz_600).is_none());
  // Caps genuinely below native refresh return the target interval.
  let iv_360_on_600 = effective_frame_interval(360, hz_600).expect("360 on 600Hz caps");
  assert!((iv_360_on_600.as_secs_f64() - 1.0 / 360.0).abs() < 1e-6);
  let iv_60_on_144 = effective_frame_interval(60, hz_144).expect("60 on 144Hz caps");
  assert!((iv_60_on_144.as_secs_f64() - 1.0 / 60.0).abs() < 1e-6);
  let iv_30_on_60 = effective_frame_interval(30, hz_60).expect("30 on 60Hz caps");
  assert!((iv_30_on_60.as_secs_f64() - 1.0 / 30.0).abs() < 1e-6);
  // Unknown display refresh still applies explicit cap.
  assert!(effective_frame_interval(120, None).is_some());

  // Display-filtered FPS options normalize Windows 59/143/239 Hz and include non-standard tops.
  assert_eq!(normalize_display_hz(59), 60);
  assert_eq!(normalize_display_hz(239), 240);
  assert_eq!(normalize_display_hz(170), 170);
  let opts_60: Vec<String> = max_fps_options_for_display(Some(59))
   .into_iter()
   .map(|(k, _)| k)
   .collect();
  assert_eq!(opts_60, vec!["60", "30"]);
  let opts_144: Vec<String> = max_fps_options_for_display(Some(144))
   .into_iter()
   .map(|(k, _)| k)
   .collect();
  assert_eq!(opts_144, vec!["144", "120", "90", "75", "60", "30"]);
  let opts_170: Vec<String> = max_fps_options_for_display(Some(170))
   .into_iter()
   .map(|(k, _)| k)
   .collect();
  assert_eq!(opts_170[0], "170");
  assert_eq!(opts_170[1], "165");
 }
}
