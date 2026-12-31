use super::*;

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn edits_target_the_active_shape_and_keep_base_values() {
        let mut s = Settings::default();
        let base = s.config["display"]["fontSize"].clone();
        s.set("fontSize", json!(125), 0., true);
        assert_eq!(s.config["display"]["fontSize"], base);
        assert_eq!(s.effective()["fontSize"], 125);
        s.config["display"]["showCover"] = json!(false);
        s.set("fontSize", json!(75), 1., true);
        assert_eq!(s.effective()["fontSize"], 75);
        assert_eq!(
            s.config["display"]["typeProfiles"]["cover"]["fontSize"],
            125
        );
    }
    #[test]
    fn draft_updates_immediately_and_settles_without_writing_replay() {
        let mut s = Settings::default();
        s.slide(0, 1.5, 0.);
        assert_eq!(s.effective()["fontSize"], 200.);
        assert!(s.pending());
        s.tick(119.);
        assert!(s.pending());
        s.tick(120.);
        assert!(!s.pending());
        assert!(s.status.contains("回放"));
    }
}

#[cfg(test)]
mod persistence_tests {
    use super::*;
    #[test]
    fn closing_before_settle_flushes_the_last_draft_to_the_isolated_store() {
        let root = oly_core::config::DataRoot::new(
            std::env::temp_dir().join(format!(
                "oly-display-{}-{}",
                std::process::id(),
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .unwrap()
                    .as_nanos()
            )),
        );
        let store = Arc::new(ConfigStore::load(&root).unwrap());
        {
            let mut s = Settings::with_store(store);
            s.set("fontSize", json!(123), 0., true);
            s.set("lyrics.enabledSources.netease", json!(false), 0., true);
            s.set("lyrics.matchThreshold", json!(84), 0., true);
            s.set("windowBackground", json!("glass"), 0., true);
        }
        let restored = ConfigStore::load(&root).unwrap();
        assert_eq!(Display::effective_json(&restored.get())["fontSize"], 123);
        assert_eq!(restored.get()["lyrics"]["enabledSources"]["netease"], false);
        assert_eq!(restored.get()["lyrics"]["matchThreshold"], 84);
        assert_eq!(restored.get()["display"]["windowBackground"], "glass");
    }
}

#[cfg(test)] mod sidebar_parity_tests {
 use super::*;
 #[test] fn lyrics_and_application_use_floating_left_edge_panels_in_wide_window() {
  let wide = Settings::panel(1272., 843.);
  assert_eq!(wide.x, 12.);
  assert!(wide.y > 0. && wide.h < 843.);
  assert_eq!(wide.w, 380.);
  let sidecar_lyrics = Settings::panel(380., 650.);
  assert_eq!(sidecar_lyrics.x, 0.); assert_eq!(sidecar_lyrics.y, 0.);
  assert_eq!(sidecar_lyrics.w, 380.); assert_eq!(sidecar_lyrics.h, 650.);
  let app_r = Settings::panel_for(SettingsKind::Application, 1272., 843.);
  assert_eq!(app_r.x, 12.);
  assert!(app_r.y > 0.);
  assert!(app_r.w < 1272. && app_r.h < 843.);
  let sidecar = Settings::panel_for(SettingsKind::Application, 540., 440.);
  assert_eq!(sidecar.x, 0.); assert_eq!(sidecar.y, 0.);
  assert_eq!(sidecar.w, 540.); assert_eq!(sidecar.h, 440.);
  let mut app = Settings::default();
  app.set_kind(SettingsKind::Application);
  let tab0 = app.tab_rect_for(app_r, 0);
  let tab1 = app.tab_rect_for(app_r, 1);
  assert_eq!(tab0.x, tab1.x);
  assert!(tab1.y > tab0.y);
  assert!(app.content_box(app_r).x >= tab0.right());
 }

 #[test] fn mini_and_cover_profiles_persist_separately() {
  let mut s = Settings::default();
  s.profile = "cover";
  s.set("fontSize", serde_json::json!(42), 0.0, false);
  s.profile = "mini";
  s.set("fontSize", serde_json::json!(18), 0.0, false);
  assert_eq!(s.value("fontSize"), serde_json::json!(18));
  s.profile = "cover";
  assert_eq!(s.value("fontSize"), serde_json::json!(42));
 }
}

#[cfg(test)] mod direct_list_tests {
 use super::*;
 #[test] fn list_follows_hover_without_waiting_for_a_spring_frame(){
 let mut s=Settings::default();s.page=1;s.open_choice=items(1).iter().position(|item|matches!(item.control,Control::Choice(_)));
 let panel=Settings::panel(380.,650.);let d=s.dropdown_layout(panel).unwrap();let last=d.option_count-1;
 s.step_dropdown(panel,Some(0),false,16.);
 s.step_dropdown(panel,Some(last),true,0.);
 let d=s.dropdown_layout(panel).unwrap();let row=d.options.iter().find(|(i,..)|*i==last).unwrap().3;
 assert_eq!(d.lens_rect.y,row.y+1.);assert_eq!(d.lens_rect.h,row.h);assert_eq!(d.lens_swell,0.);
 }
 #[test] fn choices_with_under_four_options_use_segmented_selectors(){
  let mut s=Settings::default();
  for kind in [SettingsKind::Lyrics, SettingsKind::Application] {
   s.set_kind(kind);
   for p in 0..s.pages().len() {
    s.set_page(p);
    for item in s.items() {
     if let Control::Choice(opts) = item.control {
      assert!(opts.len() >= 4 || item.key == "lyrics.aiModel", "{} should use Control::Segmented", item.key);
     }
    }
   }
  }
 }
}

#[cfg(test)]mod switch_drag_tests{
 use super::*;
 #[test]fn dragging_previews_then_commits_only_on_release(){
 let mut s=Settings::default();let index=items(0).iter().position(|i|matches!(i.control,Control::Switch)).unwrap();let key=items(0)[index].key;
 let before=s.value(key);let destination=if before.as_bool()==Some(true){0.}else{1.};
 s.preview_switch(index,destination);assert_eq!(s.value(key),before);assert!(!s.pending());
 s.finish_switch(index,destination,true,10.);assert_eq!(s.value(key).as_bool(),Some(destination>=0.5));assert!(s.pending());
 }
 #[test]fn cancelling_drag_does_not_change_the_setting(){let mut s=Settings::default();let index=items(0).iter().position(|i|matches!(i.control,Control::Switch)).unwrap();let key=items(0)[index].key;let before=s.value(key);s.preview_switch(index,0.4);s.switch_preview=None;assert_eq!(s.value(key),before);assert!(!s.pending());}
}

#[cfg(test)]
mod separation_tests {
    use super::*;

    #[test]
    fn advanced_parameters_are_hidden_from_every_basic_lyric_page() {
        let mut settings = Settings::default();
        let advanced = ["lineWidthAspect", "linePaddingX", "letterSpacing", "longSyllableThreshold", "wordFadeWidth", "edgeFeather"];
        for page in 0..4 {
            settings.page = page;
            assert!(settings.items().iter().all(|item| !advanced.contains(&item.key)));
        }
        settings.page = 4;
        assert_eq!(settings.items().iter().map(|i| i.key).collect::<Vec<_>>(), advanced);
        settings.page = 3;
        assert!(settings.items().iter().any(|i| i.key == "lineRadius"));
        assert!(settings.items().iter().any(|i| i.key == "hoverBgAlpha"));
    }

    #[test]
    fn application_panel_owns_appearance_and_sources_and_keeps_accent_qa_position() {
        let mut settings = Settings::default();
        for page in 0..settings.pages().len() {
            assert!(settings.items_on(page).iter().all(|i| !matches!(i.key, "showCover" | "motionCover" | "uiAccentColor")));
        }
        settings.set_kind(SettingsKind::Application);
        assert_eq!(settings.title, "设置");
        assert_eq!(settings.items()[0].key, "themeMode");
        assert_eq!(settings.items()[1].key, "uiAccentColor");
        assert_eq!(settings.items()[2].key, "autoHideWindowControls");
        assert_eq!(settings.items()[3].key, "cornerRadius");
        assert!(!settings.items().iter().any(|i| matches!(i.key, "glassPreset" | "panelGlassPreset")));
        settings.page = 1;
        assert_eq!(settings.items().last().map(|i| i.key), Some("coverRadius"));
        settings.page = 6;
        assert!(settings.items().iter().any(|i| i.key == "desktopRefraction"));
        assert!(settings.items().iter().any(|i| i.key == "showLyricFps"));
        settings.page = 3;
        assert_eq!(settings.items()[0].key, "lyrics.enabledSources.amlldb");
        assert!(settings.move_source_order(0, 2, 0.0));
        assert_eq!(settings.source_order()[0], "qq");
        assert_eq!(settings.source_order()[2], "amlldb");
        assert!(settings.items().iter().any(|i| i.key == "lyrics.tierPreference"));
        settings.page = 4;
        settings.set("lyrics.translateEngine", json!("ai"), 0., false);
        assert!(settings.items().iter().any(|i| i.key == "lyrics.aiModel"));
        assert!(settings.items().iter().any(|i| i.key == "lyrics.aiBaseUrl"));
        assert!(settings.items().iter().any(|i| i.key == "lyrics.aiKey"));
        assert!(settings.items().iter().any(|i| i.key == "lyrics.aiFallback"));
    }

    #[test]
    fn edits_route_to_document_global_display_and_active_profile_independently() {
        let mut settings = Settings::default();
        let before_other_source = settings.value("lyrics.enabledSources.qq");
        settings.set("lyrics.enabledSources.kugou", json!(false), 0., false);
        settings.set("lyrics.matchThreshold", json!(82), 0., false);
        settings.set("lyrics.autoTranslate", json!(false), 0., false);
        settings.set("windowBackground", json!("glass"), 0., false);
        settings.set("immersionCompact", json!(true), 0., false);
        settings.set("lineRadius", json!(0.75), 0., false);
        settings.set("hoverBgAlpha", json!(12), 0., false);
        assert_eq!(settings.config["lyrics"]["enabledSources"]["kugou"], false);
        assert_eq!(settings.value("lyrics.enabledSources.qq"), before_other_source);
        assert_eq!(settings.config["lyrics"]["matchThreshold"], 82);
        assert_eq!(settings.config["lyrics"]["autoTranslate"], false);
        assert_eq!(settings.config["display"]["windowBackground"], "glass");
        assert_eq!(settings.config["display"]["immersionCompact"], true);
        assert_eq!(settings.effective()["lineRadius"], 0.75);
        assert_eq!(settings.effective()["hoverBgAlpha"], 12);
        let profile = &settings.config["display"]["typeProfiles"]["cover"];
        assert!(profile.get("lyrics.matchThreshold").is_none());
        assert!(profile.get("windowBackground").is_none());
        settings.set_kind(SettingsKind::Application);
        settings.page = 3;
        let presentation = settings.presentation(Settings::panel(380., 650.));
        assert_eq!(presentation.values["lyrics.enabledSources.kugou"], false);
    }

    #[test]
    fn translation_credentials_are_editable_and_cancel_does_not_persist() {
        let mut settings = Settings::default();
        settings.set_kind(SettingsKind::Application);
        settings.page = 4;
        assert!(!settings.items().iter().any(|i| i.key == "lyrics.libreUrl"));
        settings.set("lyrics.translateEngine", json!("ai"), 0., false);
        assert!(!settings.items().iter().any(|i| i.key == "lyrics.libreUrl"));
        assert!(settings.items().iter().any(|item| item.key == "lyrics.aiBaseUrl"));
        assert!(settings.items().iter().any(|item| item.key == "lyrics.aiModel"));
        let key_row = settings.items().iter().position(|i| i.key == "lyrics.aiKey").unwrap();
        assert!(settings.begin_edit(key_row));
        settings.insert_text("Key-大写\n");
        assert_eq!(settings.editing_field.text, "Key-大写");
        // Cursor navigation and Shift-selection replace only the selected slice.
        settings.edit_key_with_shift("left", true, 0.5);
        settings.edit_key_with_shift("left", true, 0.6);
        assert_eq!(settings.selected_text().as_deref(), Some("大写"));
        settings.insert_text("小写");
        assert_eq!(settings.editing_field.text, "Key-小写");
        settings.edit_key("escape", 1.);
        assert_eq!(settings.value("lyrics.aiKey"), "");
        assert!(settings.begin_edit(key_row));
        settings.insert_text("SecretKey");
        settings.edit_key("enter", 2.);
        assert_eq!(settings.value("lyrics.aiKey"), "SecretKey");
        settings.set("lyrics.aiPreset", json!("openai"), 3., false);
        assert_eq!(settings.value("lyrics.aiBaseUrl"), "https://api.openai.com/v1");
        assert_eq!(settings.value("lyrics.aiModel"), "gpt-4o-mini");
        assert_eq!(settings.value("lyrics.aiKey"), "");
    }

    #[test]
    fn player_sync_offsets_route_by_player_and_remove_cleanly() {
        let mut settings = Settings::default();
        settings.set_kind(SettingsKind::Application);
        settings.set_page(5);
        // No saved non-zero offsets and no active player -> sync section hidden completely.
        assert!(!settings.items().iter().any(|i| i.key.starts_with("lyrics.playerSyncOffsets.")));

        settings.active_player = "AppleMusic.exe".into();
        assert!(settings.items().iter().any(|i| i.key == ACTIVE_PLAYER_OFFSET_KEY));
        settings.set(ACTIVE_PLAYER_OFFSET_KEY, json!(-600), 0., false);
        assert_eq!(settings.config["lyrics"]["playerSyncOffsets"]["apple"], -600);
        assert!(settings.saved_player_offsets().contains(&"apple".to_string()));

        settings.active_player = "QQMusic.exe".into();
        let keys: Vec<_> = settings.items().into_iter().map(|i| i.key).collect();
        assert!(keys.contains(&ACTIVE_PLAYER_OFFSET_KEY));
        assert!(keys.contains(&CUSTOM_PLAYER_OFFSET_KEY));
        settings.set(ACTIVE_PLAYER_OFFSET_KEY, json!(350), 2., false);
        assert_eq!(settings.config["lyrics"]["playerSyncOffsets"]["qqmusic"], 350);
        assert_eq!(settings.config["lyrics"]["playerSyncOffsets"]["apple"], -600);
        assert!(settings.saved_player_offsets().contains(&"qqmusic".to_string()));

        let qq_idx = settings
            .saved_player_offsets()
            .iter()
            .position(|b| b == "qqmusic")
            .expect("qqmusic saved");
        let row_idx = settings
            .items()
            .iter()
            .position(|i| matches!(i.control, Control::PlayerOffset(idx) if idx == qq_idx))
            .expect("saved custom player row");
        assert_eq!(settings.remove_player_offset(row_idx, 3.), Some("qqmusic".to_string()));
        assert!(!settings.saved_player_offsets().contains(&"qqmusic".to_string()));
    }

    #[test]
    fn custom_models_and_artist_aliases_add_and_remove_cleanly() {
        let mut settings = Settings::default();
        settings.set_kind(SettingsKind::Application);
        settings.set_page(4);
        settings.set("lyrics.translateEngine", json!("ai"), 0., false);
        assert!(settings.add_custom_model("deepseek", "deepseek-v4-custom", 1.));
        assert_eq!(settings.value("lyrics.aiModel"), "deepseek-v4-custom");
        assert!(settings.custom_models_for("deepseek").contains(&"deepseek-v4-custom".to_string()));

        let model_row = settings.items().iter().position(|i| i.key == "lyrics.aiModel").unwrap();
        settings.open_choice = Some(model_row);
        let opts = settings.model_options_for("deepseek");
        let custom_idx = opts.iter().position(|(k, _, c)| *c && k == "deepseek-v4-custom").unwrap();
        assert!(settings.delete_custom_model_option(custom_idx, 2.));
        assert!(!settings.custom_models_for("deepseek").contains(&"deepseek-v4-custom".to_string()));

        settings.set_page(3);
        assert!(settings.add_artist_alias("Yanzi Sun", "孙燕姿", 3.));
        assert_eq!(settings.artist_aliases(), vec![("Yanzi Sun".to_string(), "孙燕姿".to_string())]);
        let track = oly_engine::types::Track {
            title: "天黑黑".into(),
            artist: Some("yanzi sun".into()),
            ..Default::default()
        };
        let resolved = crate::live::resolve_track_artist_alias(&settings.config, &track);
        assert_eq!(resolved.artist.as_deref(), Some("孙燕姿"));
        assert!(settings.remove_artist_alias("Yanzi Sun", 4.));
        assert!(settings.artist_aliases().is_empty());
    }

    #[test]
    fn beat_sliders_appear_only_when_beat_follow_switch_is_on() {
        let mut settings = Settings::default();
        settings.set_kind(SettingsKind::Application);
        settings.page = 1; // 画面

        assert_eq!(settings.value("beatFollow"), json!(true));
        let keys_default: Vec<_> = settings.items().into_iter().map(|i| i.key).collect();
        let follow_pos = keys_default
            .iter()
            .position(|&k| k == "beatFollow")
            .expect("beatFollow switch on appearance page");
        assert_eq!(
            &keys_default[follow_pos + 1..follow_pos + 6],
            &[
                "beatFlashThreshold",
                "beatFlashStrength",
                "beatWobbleThreshold",
                "beatWobbleStrength",
                "posterBeatWobble",
            ]
        );
        assert_eq!(settings.value("beatFlashThreshold"), json!(1.08));
        assert_eq!(settings.value("beatFlashStrength"), json!(1.15));
        assert_eq!(settings.value("beatWobbleThreshold"), json!(1.1));
        assert_eq!(settings.value("beatWobbleStrength"), json!(1.2));

        settings.set("beatFlashThreshold", json!(1.35), 1., false);
        settings.set("beatWobbleStrength", json!(2.0), 2., false);
        let parsed_on = Display::from_config(&settings.config);
        assert!(parsed_on.beat_follow);
        assert!((parsed_on.beat_flash_threshold - 1.35).abs() < 1e-6);
        assert!((parsed_on.beat_wobble_strength - 2.0).abs() < 1e-6);

        settings.set("beatFollow", json!(false), 3., false);
        let keys_off: Vec<_> = settings.items().into_iter().map(|i| i.key).collect();
        assert!(keys_off.contains(&"beatFollow"));
        for hidden in [
            "beatFlashThreshold",
            "beatFlashStrength",
            "beatWobbleThreshold",
            "beatWobbleStrength",
            "posterBeatWobble",
        ] {
            assert!(!keys_off.contains(&hidden), "{hidden} should be hidden when beatFollow is off");
        }
        assert!(!Display::from_config(&settings.config).beat_follow);

        settings.set("beatFollow", json!(true), 4., false);
        let keys_re_on: Vec<_> = settings.items().into_iter().map(|i| i.key).collect();
        let re_pos = keys_re_on
            .iter()
            .position(|&k| k == "beatFollow")
            .expect("beatFollow switch on appearance page");
        assert_eq!(
            &keys_re_on[re_pos + 1..re_pos + 6],
            &[
                "beatFlashThreshold",
                "beatFlashStrength",
                "beatWobbleThreshold",
                "beatWobbleStrength",
                "posterBeatWobble",
            ]
        );
    }

    #[test]
    fn reset_slider_to_default_restores_single_item_without_touching_siblings() {
        let mut settings = Settings::default();
        settings.set_kind(SettingsKind::Application);
        settings.page = 2; // 歌词
        let items = settings.items();
        let font_idx = items
            .iter()
            .position(|i| i.key == "fontSize")
            .expect("fontSize slider on typography page");
        let orig_font = settings.slider_value(font_idx).expect("fontSize numeric value");
        settings.slide_value(font_idx, orig_font + 20.0, 1.0);
        settings.set("align", json!("center"), 2.0, false);
        assert!((settings.slider_value(font_idx).unwrap() - (orig_font + 20.0)).abs() < 1e-3);

        let toast = settings
            .reset_slider_to_default(font_idx, 3.0)
            .expect("reset should return toast message");
        assert!(toast.contains("已恢复默认"));
        assert!((settings.slider_value(font_idx).unwrap() - orig_font).abs() < 1e-3);
        assert_eq!(settings.value("align"), json!("center"));
    }

    #[test]
    fn about_page_exposes_author_version_repo_and_privacy_modal() {
        let mut settings = Settings::default();
        settings.set_kind(SettingsKind::Application);
        assert_eq!(settings.pages().last().copied(), Some("关于"));
        settings.page = settings.pages().len() - 1;
        let keys: Vec<_> = settings.items().into_iter().map(|i| i.key).collect();
        assert_eq!(
            keys,
            vec![
                "about.author",
                "about.version",
                "action.openWebsite",
                "action.openRepo",
                "action.checkUpdate",
                "action.privacyPolicy",
            ]
        );
        let privacy_idx = keys.iter().position(|&k| k == "action.privacyPolicy").unwrap();
        assert!(settings.activate_row(privacy_idx, 1.0));
        assert_eq!(settings.modal, Some(SettingsModal::PrivacyPolicy));
        assert!(settings.handle_modal_key("escape", 2.0));
        assert!(settings.modal.is_none());
    }

    #[test]
    fn appearance_page_exposes_theme_mode_gating_without_redundant_glass_presets() {
        let mut settings = Settings::default();
        settings.set_kind(SettingsKind::Application);
        assert_eq!(settings.pages(), &["外观", "画面", "歌词", "词源", "翻译", "程序", "实验", "关于"]);
        settings.page = 0;
        let items_off = settings.items();
        assert_eq!(
            items_off.iter().map(|i| i.key).collect::<Vec<_>>(),
            vec!["themeMode", "uiAccentColor", "autoHideWindowControls", "cornerRadius"]
        );
        let Control::Segmented(opts_off) = items_off[0].control else {
            panic!("themeMode should be a segmented control");
        };
        assert_eq!(
            opts_off.iter().map(|(k, _)| *k).collect::<Vec<_>>(),
            vec!["light", "dark"]
        );

        settings.set("desktopRefraction", json!(true), 0., false);
        let items = settings.items();
        assert_eq!(
            items.iter().map(|i| i.key).collect::<Vec<_>>(),
            vec!["themeMode", "ddaGlassStyle", "uiAccentColor", "autoHideWindowControls", "cornerRadius"]
        );
        assert!(items.iter().all(|i| !matches!(i.key, "showCover" | "coverLayout" | "motionCover")));
        let Control::Segmented(opts_on) = items[0].control else {
            panic!("themeMode should be a segmented control");
        };
        assert_eq!(
            opts_on.iter().map(|(k, _)| *k).collect::<Vec<_>>(),
            vec!["glass", "light", "dark"]
        );
        let Control::Segmented(dda_opts) = items[1].control else {
            panic!("ddaGlassStyle should be a segmented control");
        };
        assert_eq!(
            dda_opts.iter().map(|(k, _)| *k).collect::<Vec<_>>(),
            vec!["clear", "frost", "lens", "prism"]
        );
        assert_eq!(settings.value("ddaGlassStyle"), json!("clear"));

        // Multi-display wallpaper selector belongs under Global (page 5) right after closeAction.
        settings.display_count = 2;
        assert!(!settings.items().iter().any(|i| i.key == "window.wallpaperDisplay"));
        settings.page = 5;
        let global_items = settings.items();
        let global_keys: Vec<&str> = global_items.iter().map(|i| i.key).collect();
        let close_idx = global_keys.iter().position(|&k| k == "window.closeAction").unwrap();
        let wp_disp_idx = global_keys.iter().position(|&k| k == "window.wallpaperDisplay").unwrap();
        let wp_pause_idx = global_keys.iter().position(|&k| k == "window.wallpaperPauseOnOcclude").unwrap();
        assert_eq!(wp_disp_idx, close_idx + 1);
        assert_eq!(wp_pause_idx, wp_disp_idx + 1);
        let auto_item = global_items.iter().find(|i| i.key == "window.autoStartMode").unwrap();
        let Control::Choice(auto_opts) = auto_item.control else {
            panic!("window.autoStartMode should be a choice control");
        };
        assert_eq!(
            auto_opts,
            &[
                ("off", "关闭"),
                ("tray", "托盘模式"),
                ("mini", "迷你模式"),
                ("album", "专辑模式"),
                ("window", "窗口模式"),
                ("wallpaper", "壁纸模式"),
                ("desktop", "桌面歌词"),
            ]
        );
        settings.page = 0;

        // Tooltip ring waits 500ms before spinning and finishes at 1100ms, only on narrow targets.
        let rect = Box4::new(0.0, 0.0, 620.0, 480.0);
        let first_row = settings.rows(rect)[0].2;
        let cards = Settings::visual_card_rects(first_row, 2);
        let pos0 = Some(cards[0].centre());
        settings.step_tooltip(rect, pos0, 100.0, 16.0, false);
        settings.step_tooltip(rect, pos0, 599.0, 16.0, false);
        assert_eq!(settings.tooltip_progress, 0.0);
        settings.step_tooltip(rect, pos0, 900.0, 16.0, false);
        assert!((settings.tooltip_progress - 0.5).abs() < 0.01);
        settings.step_tooltip(rect, pos0, 1200.0, 16.0, false);
        assert_eq!(settings.tooltip_progress, 1.0);
        assert!(settings.tooltip_alpha > 0.0);

        // Mouse-down suppresses tooltip cleanly without querying global OS state.
        settings.step_tooltip(rect, pos0, 1220.0, 16.0, true);
        assert_eq!(settings.tooltip_progress, 0.0);
        assert_eq!(settings.tooltip_alpha, 0.0);

        // Switching directly to the sibling option card resets dwell progress (re-wait) and target.
        settings.step_tooltip(rect, pos0, 1230.0, 16.0, false);
        let prev_target = settings.tooltip_target;
        let pos1 = Some(cards[1].centre());
        settings.step_tooltip(rect, pos1, 1250.0, 16.0, false);
        assert_ne!(settings.tooltip_target, prev_target);
        assert_eq!(settings.tooltip_progress, 0.0);
        assert_eq!(settings.tooltip_alpha, 0.0);

        // Hovering empty whitespace in a toggle row does not trigger a tooltip.
        let (_, auto_hide_item, auto_hide_row) = settings
            .rows(rect)
            .into_iter()
            .find(|(_, i, _)| i.key == "autoHideWindowControls")
            .unwrap();
        assert!(
            Settings::tooltip_hit_for_row(
                auto_hide_item,
                auto_hide_row,
                auto_hide_row.x + auto_hide_row.w * 0.65,
                auto_hide_row.centre().1,
            )
            .is_none()
        );
        // Hovering near the row label DOES trigger the row tooltip.
        assert_eq!(
            Settings::tooltip_hit_for_row(
                auto_hide_item,
                auto_hide_row,
                auto_hide_row.x + 20.0,
                auto_hide_row.centre().1,
            )
            .map(|(t, _)| t),
            Some(TooltipTarget::Row("autoHideWindowControls"))
        );

        let row = Box4::new(100.0, 40.0, 380.0, 40.0);
        let track = Settings::segmented_track_rect(row, 4);
        assert!(
            (220.0..=248.0).contains(&track.w),
            "4-option segmented track should stay compact: {}",
            track.w
        );
    }

    #[test]
    fn v130_settings_sections_visual_cards_and_preview_geometry() {
        let mut settings = Settings::default();
        settings.set_kind(SettingsKind::Application);
        let panel = Settings::panel_for(SettingsKind::Application, 1280.0, 800.0);
        assert_eq!(panel.w, 660.0);
        assert_eq!(panel.h, 520.0);

        // Visual card slot selection on Appearance page (`themeMode` with DDA enabled -> 3 cards).
        settings.set("desktopRefraction", json!(true), 0.0, false);
        settings.page = 0;
        let (_, theme_item, theme_row) = settings.rows(panel)[0];
        assert!(Settings::is_visual_card_key(theme_item.key));
        let cards = Settings::visual_card_rects(theme_row, 3);
        assert_eq!(cards.len(), 3);
        assert!(cards[1].x > cards[0].right());
        assert!(settings.select_visual_card_at(0, cards[0].centre().0, theme_row, 1.0));
        assert_eq!(settings.value("themeMode"), json!("glass"));
        assert!(settings.select_visual_card_at(0, cards[2].centre().0, theme_row, 2.0));
        assert_eq!(settings.value("themeMode"), json!("dark"));

        // Dependent sub-items indent cleanly and keep right knob bounds strictly inside the row.
        settings.page = 1;
        let page1 = settings.row_rects(panel);
        let (_, beat_item, beat_row) = page1.iter().find(|(_, i, _)| i.key == "beatFlashThreshold").copied().unwrap();
        let (_, rad_item, rad_row) = page1.iter().find(|(_, i, _)| i.key == "coverRadius").copied().unwrap();
        let (beat_tx, _, beat_tw) = Settings::slider_track_geom(beat_item, beat_row);
        let (rad_tx, _, _) = Settings::slider_track_geom(rad_item, rad_row);
        assert!(beat_tx > rad_tx);
        // Max knob outer edge (radius 8px) must stay strictly inside the card right margin.
        assert!(beat_tx + beat_tw + 8.0 <= beat_row.right() - 8.0);

        // Theme mode visual cards provide distinct per-card tooltips and reject the gap between cards.
        settings.page = 0;
        let page0 = settings.row_rects(panel);
        let (_, theme_item, theme_row) = page0.iter().find(|(_, i, _)| i.key == "themeMode").copied().unwrap();
        let tcards = Settings::visual_card_rects(theme_row, 3);
        let t0 = Settings::tooltip_hit_for_row(theme_item, theme_row, tcards[0].centre().0, tcards[0].centre().1);
        let t1 = Settings::tooltip_hit_for_row(theme_item, theme_row, tcards[1].centre().0, tcards[1].centre().1);
        let t2 = Settings::tooltip_hit_for_row(theme_item, theme_row, tcards[2].centre().0, tcards[2].centre().1);
        let gap_x = (tcards[0].right() + tcards[1].x) * 0.5;
        assert_eq!(t0.map(|(t, _)| t), Some(TooltipTarget::Option("themeMode", "glass")));
        assert_eq!(t1.map(|(t, _)| t), Some(TooltipTarget::Option("themeMode", "light")));
        assert_eq!(t2.map(|(t, _)| t), Some(TooltipTarget::Option("themeMode", "dark")));
        assert!(Settings::tooltip_hit_for_row(theme_item, theme_row, gap_x, tcards[0].centre().1).is_none());

        // Lyrics page uses the full content viewport directly (pinned preview removed).
        settings.set_page_immediate(2);
        let c_lyrics = Settings::content_for(SettingsKind::Application, panel);
        assert!(settings.row_rects(panel)[0].2.y < c_lyrics.y + 40.0);

        // Program page splits `播放器同步` and `存储与重置` into distinct section headers.
        assert_eq!(Settings::section_label("lyrics.playerSyncOffsets.apple"), Some("播放器同步"));
        assert_eq!(Settings::section_label("lyrics.lyricsCacheMB"), Some("存储与重置"));

        // About page reserves top hero space above the first item.
        settings.set_page_immediate(7);
        let about_rows = settings.row_rects(panel);
        let c_about = Settings::content_for(SettingsKind::Application, panel);
        assert!(about_rows[0].2.y >= c_about.y + Settings::ABOUT_HERO_H);
    }

    #[test]
    fn max_fps_choice_lists_descending_numeric_options_and_persists_to_display() {
        let mut settings = Settings::default();
        settings.set_kind(SettingsKind::Application);
        settings.page = 5;
        let fps_item = settings
            .items()
            .into_iter()
            .find(|i| i.key == "maxFps")
            .expect("maxFps choice should live on Program page");
        let Control::Choice(opts) = fps_item.control else {
            panic!("maxFps should be a choice control");
        };
        let parsed: Vec<u32> = opts
            .iter()
            .map(|(k, _)| k.parse::<u32>().expect("numeric fps option"))
            .collect();
        assert!(parsed.windows(2).all(|w| w[0] > w[1]));
        assert_eq!(settings.value("maxFps"), json!("600"));

        // On a 144Hz monitor, default 600 displays as 144 FPS and only shows <=144 options.
        settings.max_display_hz = Some(144);
        assert_eq!(settings.max_fps_display_label(), "144 FPS");
        let shown: Vec<String> = settings.max_fps_options().into_iter().map(|(k, _, _)| k).collect();
        assert_eq!(shown, vec!["144", "120", "90", "75", "60", "30"]);
        let fps_row = settings.items().iter().position(|i| i.key == "maxFps").unwrap();
        settings.open_choice = Some(fps_row);
        assert!(settings.select_choice_option(4, 0.));
        assert_eq!(settings.config["display"]["maxFps"], json!("60"));
        assert_eq!(settings.max_fps_display_label(), "60 FPS");
        assert_eq!(crate::player::model::Display::from_config(&settings.config).max_fps, 60);
    }
}
