use super::*;

#[cfg(test)]
mod live_clock_tests {
    use super::*;

    #[::std::prelude::v1::test]
    fn live_now_ms_uses_unix_epoch_scale_aligned_with_smtc_timestamps() {
        let live_now = PlayerView::live_now_ms();
        assert!(
            live_now > 1_700_000_000_000.0,
            "live_now_ms must be Unix epoch ms so ProgressClock preserves (now - last_updated_unix_ms), got {live_now}"
        );
        #[cfg(windows)]
        {
            let smtc_now = oly_platform_win::smtc::now_ms() as f64;
            assert!(
                (live_now - smtc_now).abs() < 5_000.0,
                "live_now_ms ({live_now}) must stay in the same clock domain as smtc::now_ms ({smtc_now})"
            );
        }
    }
}

#[cfg(test)]
mod liquid_hit_tests {
    use super::*;
    #[::std::prelude::v1::test]
    fn panel_padding_blocks_controls_behind_it() {
        let panel=Box4::new(0.0,0.0,100.0,100.0);
        let hot=[(Hot::Play,panel),(Hot::MoreRow(0),Box4::new(10.0,10.0,80.0,30.0))];
        assert_eq!(pointer_hit(&hot,&[panel],4.0,4.0),None);
        assert_eq!(pointer_hit(&hot,&[panel],20.0,20.0),Some(Hot::MoreRow(0)));
        assert_eq!(pointer_hit(&hot,&[],4.0,4.0),Some(Hot::Play));
    }
}

#[cfg(test)]mod input_timeline_tests {
 use super::*;
 #[::std::prelude::v1::test]fn fixture_source_survives_the_render_document_projection(){let path=std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../tests/fixtures/lyrics/hard-times.json");if !path.is_file(){return;}let(doc,provider)=load_fixture(&path).unwrap();assert_eq!(provider,"kugou");assert!(!doc.lines.is_empty());}
 #[::std::prelude::v1::test]fn sync_labels_follow_the_original_direction(){assert_eq!(crate::player::model::offset_label(0),"0ms");assert_eq!(crate::player::model::offset_label(200),"+200ms");assert_eq!(crate::player::model::offset_label(-200),"-200ms");}
}

#[cfg(test)] mod compact_regression_tests {
 use super::*;
 #[::std::prelude::v1::test] fn a_hidden_lyric_column_has_a_bounded_scroll_thumb() {
 let mut m=model::metrics(380.,176.,(1920.,1080.),false,&Default::default());
 m.lyrics=Box4::new(20.,190.,340.,1.);
 let chrome=Chrome::build(&m,(0.,0.,0.));
 assert!(chrome.scroll_thumb.h>0. && chrome.scroll_thumb.h<=chrome.scroll_track.h);
 }
 #[::std::prelude::v1::test] fn scroll_thumb_does_not_span_full_track_and_fold_area_stays_out_of_drag_regions() {
 let m=model::compact_metrics(380.,650.,true,&Default::default());
 let chrome=Chrome::build(&m,(0.,0.,10.));
 assert!(chrome.scroll_thumb.h<=chrome.scroll_track.h*0.66);
 let fb=oly_ui::details::fold_hit_box(m.win_w,m.win_h);
 let rs=input::drag_regions(&m,[fb]);
 assert!(!rs.iter().any(|r|r.contains(m.win_w*0.5,m.win_h-6.)));
 }
 #[::std::prelude::v1::test] fn settings_general_page_keeps_accent_index_and_wires_motion_cover() {
  let general = settings::items(4);
  assert_eq!(general.get(4).map(|i| i.key), Some("uiAccentColor"));
  let mut app=Settings::default();app.set_kind(settings::SettingsKind::Application);app.page=0;
  assert!(app.items().iter().all(|i| !matches!(i.key, "showCover" | "coverLayout" | "motionCover")));
  app.page=1;
  assert!(app.items().iter().any(|i| i.key == "motionUltraHevc"));
  app.page=5;
  assert!(app.items().iter().any(|i| i.key == "motionCoverCacheMB"));
  let cfg = serde_json::json!({"display": {"motionCover": false, "motionCoverCacheMB": 1200}});
  let d = Display::from_config(&cfg);
  assert!(!d.motion_cover);
  assert_eq!(d.motion_cache_mb, 1200);
 }
}

#[cfg(test)]
mod scenario_clock_tests {
    use super::*;
    #[::std::prelude::v1::test]
    fn slow_startup_preserves_a_painted_gap_before_a_menu_hit() {
        let mut s=Scenario{steps:vec![(100.,Act::OpenMore),(300.,Act::MoreRow(1)),(850.,Act::SettingsShot(false))],..Default::default()};
        assert_eq!(s.take_due(1200.),Some(Act::OpenMore));
        assert_eq!(s.take_due(1200.),None);
        assert_eq!(s.take_due(1399.),None);
        assert_eq!(s.take_due(1400.),Some(Act::MoreRow(1)));
        assert_eq!(s.take_due(1949.),None);
        assert_eq!(s.take_due(1950.),Some(Act::SettingsShot(false)));
        assert_eq!(s.elapsed(5100.),4000.);
    }
}

#[cfg(test)]
mod window_lyrics_toggle_tests {
    use super::*;

    #[::std::prelude::v1::test]
    fn window_toolbar_orders_controls_left_to_right() {
        let m = model::metrics(1272.0, 843.0, (1920.0, 1080.0), false, &Default::default());
        let c6 = Chrome::build(&m, (0.0, 0.0, 0.0));
        assert!(c6.volume.x < c6.more.x);
        assert!(c6.more.x < c6.prev.x);
        assert!(c6.prev.x < c6.play.x);
        assert!(c6.play.x < c6.next.x);
        assert!(c6.next.x < c6.translate_toggle.x);
        assert!(c6.translate_toggle.x < c6.lyrics_toggle.x);
        assert!((c6.play.centre().0 - m.cover.centre().0).abs() < 0.01);
        assert!((c6.volume.x - m.toolbar.x).abs() < 0.01);
        assert!((c6.lyrics_toggle.right() - m.toolbar.right()).abs() < 0.01);
        let left_pair = c6.more.centre().0 - c6.volume.centre().0;
        let right_pair = c6.lyrics_toggle.centre().0 - c6.translate_toggle.centre().0;
        assert!((left_pair - right_pair).abs() < 0.01);
    }

    #[::std::prelude::v1::test]
    fn portrait_record_places_aux_beside_meta_and_enlarges_transport() {
        let d = Display::default();
        for (w, h) in [(380.0_f32, 650.0_f32), (380.0, 540.0), (460.0, 760.0)] {
            let m_rec = model::compact_lyrics_record_metrics(w, h, &d);
            let (vol, prev, play, next, more) = render::portrait_lyrics_controls(&m_rec, 0.0);
            assert!(vol.right() < more.x, "volume must sit left of more at {w}x{h}");
            assert!((more.right() - (m_rec.cover.right() + 6.0 * m_rec.ui_scale)).abs() < 0.5);
            assert!(more.right() <= w - 12.0, "more optical shift must stay inside window at {w}x{h}");
            assert!(vol.bottom() < m_rec.progress.y && more.bottom() < m_rec.progress.y);
            let text_right = m_rec.wide_left
                + (m_rec.column - render::PORTRAIT_RECORD_META_AUX_RESERVE * m_rec.ui_scale);
            assert!(text_right <= vol.x + 0.01, "title/artist text must clear volume at {w}x{h}");
            assert!(prev.right() < play.x && play.right() < next.x);
            assert!((play.centre().0 - m_rec.cover.centre().0).abs() < 0.5);

            let m_lyr = model::compact_metrics(w, h, true, &d);
            let (l_vol, l_prev, l_play, l_next, l_more) =
                render::portrait_lyrics_controls(&m_lyr, 1.0);
            assert!(l_vol.x < l_prev.x && l_prev.x < l_play.x && l_play.x < l_next.x && l_next.x < l_more.x);
            assert!(play.w > l_play.w && prev.w > l_prev.w, "record transport must be enlarged");
        }
    }

    #[::std::prelude::v1::test]
    fn lyric_source_enabled_helper_detects_all_disabled() {
        assert!(any_lyric_source_enabled(&serde_json::json!({})));
        assert!(any_lyric_source_enabled(&serde_json::json!({
            "lyrics": { "enabledSources": { "qq": false, "kugou": true } }
        })));
        assert!(!any_lyric_source_enabled(&serde_json::json!({
            "lyrics": { "enabledSources": { "qq": false, "kugou": false, "netease": false } }
        })));
    }

    #[::std::prelude::v1::test]
    fn caption_rects_fit_window_and_compact_modes() {
        let (w_zone, [w_pin, w_min, w_fs, w_close]) = window_caption_rects(1280.0, false);
        assert!(w_pin.x < w_min.x && w_min.x < w_fs.x && w_fs.x < w_close.x);
        assert!(w_close.right() <= 1280.0 && w_zone.contains(w_pin.centre().0, w_pin.centre().1) && w_zone.contains(w_close.centre().0, w_close.centre().1));
        assert_eq!(w_min.w, 28.0);

        let (c_zone, [c_pin, c_min, c_fs, c_close]) = window_caption_rects(380.0, true);
        assert!(c_pin.x < c_min.x && c_min.x < c_fs.x && c_fs.x < c_close.x);
        assert!(c_close.right() <= 380.0 && c_zone.contains(c_pin.centre().0, c_pin.centre().1) && c_zone.contains(c_close.centre().0, c_close.centre().1));
        assert!(c_min.w < w_min.w && c_min.h < w_min.h);
    }

    #[::std::prelude::v1::test]
    fn wallpaper_mode_uses_window_profile_regardless_of_previous_mode() {
        for prev in [Mode::Mini, Mode::Lyrics, Mode::Album, Mode::Window] {
            let eff = effective_mode_for(true, Some(prev));
            assert_eq!(eff, Mode::Window);
            assert_eq!(profile_for_mode(eff, true), "cover");
            assert_eq!(profile_for_mode(eff, false), "nocover");
        }
        assert_eq!(profile_for_mode(effective_mode_for(false, Some(Mode::Mini)), true), "mini");
        assert_eq!(profile_for_mode(effective_mode_for(false, Some(Mode::Lyrics)), true), "mini");
        assert_eq!(profile_for_mode(effective_mode_for(false, Some(Mode::Album)), true), "cover");
    }

    #[::std::prelude::v1::test]
    fn application_pages_resolves_about_dynamically() {
        let idx = settings::APPLICATION_PAGES
            .iter()
            .position(|&p| p == "关于")
            .expect("APPLICATION_PAGES must contain 关于");
        assert_eq!(settings::APPLICATION_PAGES[idx], "关于");
        assert_ne!(
            settings::APPLICATION_PAGES[6], "关于",
            "index 6 is 实验; update notification must resolve 关于 dynamically"
        );
    }

    #[::std::prelude::v1::test]
    fn mode_bar_expands_strictly_leftward_without_overlapping_system_buttons() {
        let (_, [w_pin, ..]) = window_caption_rects(1280.0, false);
        let wide_rest = mode_bar_layout(1280.0, false, 0.0);
        let wide_open = mode_bar_layout(1280.0, false, 1.0);
        assert!(wide_rest.toggle.right() < w_pin.x);
        assert!(wide_open.bar.x >= 6.0 && wide_open.bar.right() < w_pin.x);
        for pair in wide_open.mode_rects.windows(2) {
            assert!(pair[0].right() <= pair[1].x + 0.01);
        }
        assert!(wide_open.mode_rects[2].right() < wide_open.desktop.x);
        assert!(wide_open.desktop.right() < wide_open.wallpaper.x);
        assert!(wide_open.wallpaper.right() < wide_open.toggle.x);

        let (_, [c_pin, ..]) = window_caption_rects(380.0, true);
        let narrow_open = mode_bar_layout(380.0, true, 1.0);
        assert!(narrow_open.narrow);
        assert!(narrow_open.bar.x >= 6.0 && narrow_open.bar.right() < c_pin.x);
        assert!(narrow_open.wallpaper.right() < narrow_open.toggle.x);

        // Regression guard for BUG-S2-06 (proptest counterexample: win_w=320, compact=false).
        let (_, [tiny_pin, ..]) = window_caption_rects(320.0, false);
        let tiny_open = mode_bar_layout(320.0, false, 0.88137823);
        assert!(tiny_open.bar.x >= 6.0 && tiny_open.bar.right() <= tiny_pin.x);
    }

    #[::std::prelude::v1::test]
    fn cover_right_click_bar_clamps_to_window_and_omits_hide_in_portrait() {
        let wide = cover_quick_pill_layout((20.0, 12.0), 1280.0, 840.0, true);
        assert_eq!(wide.seg_count, 3);
        assert!(wide.pill.x >= 8.0 && wide.pill.y >= 8.0 && wide.pill.right() <= 1272.0);
        assert!(wide.seg_rects[0].right() <= wide.seg_rects[1].x + 0.01);
        assert!(wide.seg_rects[1].right() <= wide.seg_rects[2].x + 0.01);
        assert!(wide.seg_rects[2].right() < wide.motion.x);
        assert!(wide.motion.right() <= wide.pill.right());

        let portrait = cover_quick_pill_layout((370.0, 640.0), 380.0, 650.0, false);
        assert_eq!(portrait.seg_count, 2);
        assert!(portrait.pill.x >= 8.0 && portrait.pill.right() <= 372.0 && portrait.pill.bottom() <= 642.0);
        assert!(portrait.seg_rects[0].right() <= portrait.seg_rects[1].x + 0.01);
        assert!(portrait.seg_rects[1].right() < portrait.motion.x);
    }

    #[::std::prelude::v1::test]
    fn more_dock_expands_directionally_and_splits_tools_in_narrow_windows() {
        use crate::player::ui_v2::more_menu::{
            compute_compact_search_layout, compute_more_dock_layout, MoreDockPage,
            COMPACT_SEARCH_BAR_H,
        };

        // Wide: left-side More button floats above and expands rightward, Lyrics tools stay inline.
        let wide_anchor = Box4::new(108.0, 720.0, 36.0, 36.0);
        let wide_root = compute_more_dock_layout(
            MoreDockPage::Root,
            wide_anchor,
            1280.0,
            840.0,
            1.0,
            None,
            true,
            4,
            true,
            false,
            false,
            0.0,
        );
        assert!(wide_root.expand_right);
        assert!(wide_root.bar.bottom() <= wide_anchor.y);
        assert_eq!(wide_root.root_items.len(), 4);
        assert!(wide_root.close_or_back.right() < wide_root.root_items[0].1.x);

        // When active lyric already has native translation (`show_ai_btn = false`), AI button is omitted.
        let wide_lyrics_native = compute_more_dock_layout(
            MoreDockPage::Lyrics,
            wide_anchor,
            1280.0,
            840.0,
            1.0,
            None,
            false,
            4,
            true,
            false,
            false,
            0.0,
        );
        assert!(!wide_lyrics_native.narrow_split);
        assert!(wide_lyrics_native.tools_bar.is_none());
        assert!(wide_lyrics_native.ai_btn.is_none() && wide_lyrics_native.search_btn.is_some());

        // Mid-expansion animated width on a 5-candidate dock that fits at target width must NOT
        // spawn temporary scroll chevrons or scrollbar (prevents final-frame snap).
        let mid_anim = compute_more_dock_layout(
            MoreDockPage::Lyrics,
            wide_anchor,
            1280.0,
            840.0,
            1.0,
            Some(280.0),
            false,
            5,
            true,
            false,
            false,
            0.0,
        );
        assert!(mid_anim.scroll_prev_btn.is_none() && mid_anim.scroll_next_btn.is_none());
        assert_eq!(mid_anim.max_scroll_x, 0.0);

        // When active lyric lacks native translation (`show_ai_btn = true`), AI button is shown.
        let wide_lyrics_ai = compute_more_dock_layout(
            MoreDockPage::Lyrics,
            wide_anchor,
            1280.0,
            840.0,
            1.0,
            None,
            false,
            4,
            true,
            true,
            false,
            0.0,
        );
        assert!(wide_lyrics_ai.ai_btn.is_some());
        assert!(wide_lyrics_ai.full_width > wide_lyrics_native.full_width);

        // Portrait: right-side More button floats above and expands leftward, Lyrics tools split above.
        let port_anchor = Box4::new(334.0, 420.0, 34.0, 34.0);
        let port_root = compute_more_dock_layout(
            MoreDockPage::Root,
            port_anchor,
            380.0,
            650.0,
            1.0,
            None,
            false,
            4,
            true,
            false,
            false,
            0.0,
        );
        assert!(!port_root.expand_right);
        assert!(port_root.bar.bottom() <= port_anchor.y);
        assert_eq!(port_root.root_items.len(), 3);
        assert!(port_root.bar.x >= 8.0 && port_root.bar.right() <= 376.0);
        assert!(port_root.root_items.last().unwrap().1.right() < port_root.close_or_back.x);

        let port_lyrics = compute_more_dock_layout(
            MoreDockPage::Lyrics,
            port_anchor,
            380.0,
            650.0,
            1.0,
            None,
            false,
            7,
            true,
            false,
            false,
            0.0,
        );
        assert!(port_lyrics.narrow_split);
        let tb = port_lyrics.tools_bar.expect("narrow Lyrics dock splits tools above");
        assert!(tb.bottom() <= port_lyrics.bar.y);
        assert!(tb.x >= 8.0 && tb.right() <= 372.0);
        assert!(port_lyrics.ai_btn.is_none());
        assert!(port_lyrics.max_scroll_x > 0.0);
        assert!(port_lyrics.scroll_next_btn.is_some() && port_lyrics.can_scroll_next);
        assert!(port_lyrics.scroll_prev_btn.is_some() && !port_lyrics.can_scroll_prev);
        // Strip clip stays well inside the right R=31px capsule end-cap (inset >= 16px).
        assert!(port_lyrics.bar.right() - port_lyrics.strip_clip.right() >= 16.0);

        // Compact search starts as a single 46px full-pill capsule and expands only when results arrive.
        let cs_idle = compute_compact_search_layout(
            port_lyrics.bar,
            false,
            port_lyrics.opens_below,
            380.0,
            650.0,
            0,
            false,
            false,
        );
        assert_eq!(cs_idle.rect.h, COMPACT_SEARCH_BAR_H);
        assert_eq!(cs_idle.radius, COMPACT_SEARCH_BAR_H * 0.5);
        assert!(cs_idle.list_rect.is_none());
        let cs_results = compute_compact_search_layout(
            port_lyrics.bar,
            false,
            port_lyrics.opens_below,
            380.0,
            650.0,
            3,
            false,
            true,
        );
        assert!(cs_results.rect.h > COMPACT_SEARCH_BAR_H + 120.0);
        assert!(cs_results.list_rect.is_some());

        // Top Dynamic Island: MoreDock floats cleanly below the island, and both CompactSearch
        // and split tools bars drop below MoreDock so they never overlap the island.
        let island_anchor = Box4::new(620.0, 14.0, 28.0, 56.0);
        let top_lyrics = compute_more_dock_layout(
            MoreDockPage::Lyrics,
            island_anchor,
            900.0,
            560.0,
            1.0,
            None,
            false,
            4,
            true,
            false,
            false,
            0.0,
        );
        assert!(top_lyrics.opens_below);
        assert!(top_lyrics.bar.y >= island_anchor.bottom() + 8.0);
        let cs_top_idle = compute_compact_search_layout(
            top_lyrics.bar,
            top_lyrics.expand_right,
            top_lyrics.opens_below,
            900.0,
            560.0,
            0,
            false,
            false,
        );
        assert!(cs_top_idle.rect.y >= top_lyrics.bar.bottom() + 6.0);
        let cs_top_results = compute_compact_search_layout(
            top_lyrics.bar,
            top_lyrics.expand_right,
            top_lyrics.opens_below,
            900.0,
            560.0,
            3,
            false,
            true,
        );
        assert!(cs_top_results.rect.y >= top_lyrics.bar.bottom() + 6.0);
        assert!(cs_top_results.rect.bottom() <= 560.0);

        let top_narrow = compute_more_dock_layout(
            MoreDockPage::Lyrics,
            Box4::new(380.0, 14.0, 28.0, 56.0),
            460.0,
            560.0,
            1.0,
            None,
            false,
            6,
            true,
            false,
            false,
            0.0,
        );
        assert!(top_narrow.opens_below && top_narrow.narrow_split);
        let top_tb = top_narrow.tools_bar.expect("narrow top-island Lyrics dock splits tools");
        assert!(top_tb.y >= top_narrow.bar.bottom() + 6.0);
    }

    #[::std::prelude::v1::test]
    fn compact_meta_pose_interpolates_continuously_between_mini_and_lyrics_fusion() {
        let d = Display::default();
        let mini = compute_compact_meta_pose(Mode::Mini, 380.0, 176.0, &d, 1.0, 1.0, 0.0, false, None);
        let lyr = compute_compact_meta_pose(Mode::Lyrics, 380.0, 650.0, &d, 1.0, 1.0, 0.0, false, None);
        assert!((mini.x - 85.0).abs() < 0.01);
        assert!((lyr.x - 20.0).abs() < 0.01);

        let cm_start = CompactMorph {
            from: crate::player::transition::WindowShape::Mini,
            to: crate::player::transition::WindowShape::Lyrics,
            p: 0.0,
            t: 0.0,
            start_portrait_morph: 1.0,
        };
        let cm_mid = CompactMorph { p: 0.5, t: 0.5, ..cm_start };
        let cm_end = CompactMorph { p: 1.0, t: 1.0, ..cm_start };

        let p0 = compute_compact_meta_pose(Mode::Mini, 380.0, 176.0, &d, 1.0, 1.0, 0.0, false, Some(cm_start));
        let pm = compute_compact_meta_pose(Mode::Lyrics, 380.0, 413.0, &d, 1.0, 1.0, 0.0, false, Some(cm_mid));
        let p1 = compute_compact_meta_pose(Mode::Lyrics, 380.0, 650.0, &d, 1.0, 1.0, 0.0, false, Some(cm_end));
        assert!((p0.x - mini.x).abs() < 0.01 && (p0.title_y - mini.title_y).abs() < 0.01);
        assert!((p1.x - lyr.x).abs() < 0.01 && (p1.title_y - lyr.title_y).abs() < 0.01);
        assert!((pm.x - (mini.x + lyr.x) * 0.5).abs() < 0.01);
        // Mid-morph keeps base_size fixed and uses GPU scale_ratio to avoid glyph cache churn.
        assert_eq!(pm.title_base_size, 19.0);
        assert!(pm.title_scale < 1.0 && pm.title_scale > 0.85);
    }

    #[::std::prelude::v1::test]
    fn portrait_mode_drag_regions_cover_empty_space_and_exclude_lyric_rows() {
        let d = Display::default();
        let mut m = model::compact_lyrics_fusion_metrics(380.0, 650.0, &d);
        let row0 = Box4::new(m.lyrics.x, m.lyrics.y + 10.0, m.lyrics.w, 34.0);
        let row1 = Box4::new(m.lyrics.x, m.lyrics.y + 68.0, m.lyrics.w, 34.0);
        let fold = oly_ui::details::fold_hit_box(m.win_w, m.win_h);
        // Portrait mode clears whole-viewport lyric blocking so only actual visible lyric rows
        // and interactive controls block window dragging.
        m.lyric_viewport = Box4::default();
        let rs = input::drag_regions(&m, [row0, row1, fold]);
        // Top header, outer margins, inter-line gap, and empty space below rows are draggable.
        assert!(rs.iter().any(|r| r.contains(190.0, 24.0)), "top header must stay draggable");
        assert!(rs.iter().any(|r| r.contains(6.0, row0.centre().1)), "left outer margin must stay draggable");
        assert!(rs.iter().any(|r| r.contains(190.0, row0.bottom() + 8.0)), "gap between rows must stay draggable");
        assert!(rs.iter().any(|r| r.contains(190.0, row1.bottom() + 30.0)), "empty space below rows must stay draggable");
        // Every visible lyric row and fold zone must stay strictly outside drag_regions.
        for obs in [row0, row1, fold] {
            for r in &rs {
                let overlap_x = r.right().min(obs.right()) - r.x.max(obs.x);
                let overlap_y = r.bottom().min(obs.bottom()) - r.y.max(obs.y);
                assert!(
                    overlap_x <= 0.01 || overlap_y <= 0.01,
                    "drag region {r:?} must never overlap obstacle {obs:?}"
                );
            }
        }
    }
}

#[cfg(test)]
mod stage2_invariant_proptests {
    use super::*;
    use proptest::prelude::*;

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(128))]

        #[::std::prelude::v1::test]
        fn mode_bar_layout_never_overlaps_caption_pin_or_escapes_window(
            win_w in 320.0f32..=2560.0,
            compact in any::<bool>(),
            expand in 0.0f32..=1.0,
        ) {
            let (_, [cap_pin, ..]) = window_caption_rects(win_w, compact);
            let mb = mode_bar_layout(win_w, compact, expand);
            prop_assert!(mb.bar.x >= 0.0 && mb.bar.w > 0.0 && mb.bar.h > 0.0);
            prop_assert!(mb.bar.right() <= cap_pin.x + 0.01, "bar {:?} overlapped pin {:?}", mb.bar, cap_pin);
            prop_assert!(mb.toggle.right() <= cap_pin.x + 0.01);
            if expand >= 0.99 {
                for pair in mb.mode_rects.windows(2) {
                    prop_assert!(pair[0].right() <= pair[1].x + 0.02);
                }
                prop_assert!(mb.mode_rects[2].right() <= mb.desktop.x + 0.02);
                prop_assert!(mb.desktop.right() <= mb.wallpaper.x + 0.02);
                prop_assert!(mb.wallpaper.right() <= mb.toggle.x + 0.02);
            }
        }

        #[::std::prelude::v1::test]
        fn cover_quick_pill_layout_stays_clamped_and_ordered(
            win_w in 240.0f32..=2560.0,
            win_h in 160.0f32..=1440.0,
            ax in -100.0f32..=2700.0,
            ay in -100.0f32..=1600.0,
            allow_hide in any::<bool>(),
        ) {
            let g = cover_quick_pill_layout((ax, ay), win_w, win_h, allow_hide);
            prop_assert!(g.pill.x >= 7.9 && g.pill.y >= 7.9);
            prop_assert!(g.pill.right() <= win_w - 7.9 + 0.01);
            prop_assert!(g.pill.bottom() <= win_h - 7.9 + 0.01);
            for i in 0..g.seg_count {
                prop_assert!(g.seg_rects[i].w > 0.0);
                if i + 1 < g.seg_count {
                    prop_assert!(g.seg_rects[i].right() <= g.seg_rects[i + 1].x + 0.02);
                }
            }
            prop_assert!(g.seg_rects[g.seg_count - 1].right() < g.motion.x);
            prop_assert!(g.motion.right() <= g.pill.right() + 0.01);
        }
    }
}
