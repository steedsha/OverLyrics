use super::*;
use crate::player::ui_v2::more_menu::{paint_brand_app_icon, source_brand_visual};

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_page_rows(
    window: &mut gpui::Window,
    cx: &gpui::App,
    p: &Presentation,
    rows: &[(usize, Item, Box4)],
    is_about_page: bool,
    clip_top: f32,
    clip_bot: f32,
    dx: f32,
    dy: f32,
    opacity: f32,
    feedback: &impl Fn(u8) -> crate::player::interaction::Feedback,
    choice_feedback: &impl Fn(u8) -> crate::player::interaction::Feedback,
) {
    use crate::player::chrome;
    let color = |a| chrome::text(a * opacity);
    if is_about_page {
        if let Some((_, _, first)) = rows.first() {
            let hero = Box4::new(
                first.x + dx - 2.0,
                first.y + dy - 24.0 - Settings::ABOUT_HERO_H + 4.0,
                first.w + 4.0,
                62.0,
            );
            if hero.bottom() >= clip_top - 4.0 && hero.y <= clip_bot + 4.0 {
                paint_about_hero_card(window, cx, hero, p.about_icon, p.accent_hex, opacity);
            }
        }
    }
    let mut section_starts: Vec<usize> = Vec::new();
    let mut has_sources = false;
    let mut has_sync = false;
    let mut has_alias = false;
    for (idx, (_, item, _)) in rows.iter().enumerate() {
        let label = if item.key.starts_with("lyrics.enabledSources.") {
            if !has_sources {
                has_sources = true;
                Some("歌词来源")
            } else {
                None
            }
        } else if matches!(item.key, "lyrics.playerSyncOffsets.apple")
            || item.key == ACTIVE_PLAYER_OFFSET_KEY
            || item.key == CUSTOM_PLAYER_OFFSET_KEY
        {
            if !has_sync {
                has_sync = true;
                Some("播放器同步")
            } else {
                None
            }
        } else if item.key == "lyrics.artistAliases" {
            if !has_alias {
                has_alias = true;
                Some("歌手名映射")
            } else {
                None
            }
        } else if item.key == "lyrics.addArtistAlias" && !has_alias {
            has_alias = true;
            Some("歌手名映射")
        } else {
            Settings::section_label(item.key)
        };
        if idx == 0 || label.is_some() {
            section_starts.push(idx);
        }
    }
    let mut painted_poll_header = false;
    for (g_idx, &start) in section_starts.iter().enumerate() {
        let end = section_starts.get(g_idx + 1).copied().unwrap_or(rows.len());
        let (_, first_item, first) = &rows[start];
        let (_, _, last) = &rows[end - 1];
        let header = if first_item.key.starts_with("lyrics.enabledSources.") {
            Some("歌词来源")
        } else if first_item.key == "lyrics.playerSyncOffsets.apple"
            || first_item.key == ACTIVE_PLAYER_OFFSET_KEY
            || first_item.key == CUSTOM_PLAYER_OFFSET_KEY
        {
            Some("播放器同步")
        } else if matches!(first_item.key, "lyrics.artistAliases" | "lyrics.addArtistAlias") {
            Some("歌手名映射")
        } else if first_item.key == "poll.question" {
            if !painted_poll_header {
                painted_poll_header = true;
                Some("社区投票")
            } else {
                None
            }
        } else {
            Settings::section_label(first_item.key)
        };
        let group_box = Box4::new(
            first.x + dx - 2.0,
            first.y + dy - 3.0,
            first.w + 4.0,
            (last.bottom() - first.y) + 6.0,
        );
        if group_box.bottom() < clip_top - 26.0 || group_box.y > clip_bot + 26.0 {
            continue;
        }
        if let Some(title) = header {
            let title_y = first.y + dy - 20.5;
            if title_y + 18.0 >= clip_top && title_y <= clip_bot {
                chrome::paint_text(
                    window,
                    title,
                    first.x + dx + 6.0,
                    title_y,
                    12.0,
                    650.0,
                    color(0.78),
                );
            }
        }
        paint_section_card_shell(window, group_box, opacity);
    }
    // Paint a single restrained vertical guide rail beside indented dependent sub-items
    // (beat-follow 5 sliders and HDR peak boost) without nested box-in-box clutter.
    let mut sub_idx = 0;
    while sub_idx < rows.len() {
        if Settings::is_sub_item(rows[sub_idx].1.key) {
            let run_start = sub_idx;
            while sub_idx + 1 < rows.len() && Settings::is_sub_item(rows[sub_idx + 1].1.key) {
                sub_idx += 1;
            }
            let first = &rows[run_start].2;
            let last = &rows[sub_idx].2;
            let rail_y = first.y + dy + 6.0;
            let rail_h = ((last.bottom() - first.y) - 12.0).max(8.0);
            if rail_y + rail_h >= clip_top && rail_y <= clip_bot {
                let rail_a = if chrome::is_light_theme() { 0.48 } else { 0.56 };
                chrome::fill_round(
                    window,
                    first.x + dx + 13.0,
                    rail_y,
                    2.0,
                    rail_h,
                    1.0,
                    chrome::accent_rgb(p.accent_hex, rail_a * opacity),
                );
            }
        }
        sub_idx += 1;
    }
    for (row_pos, (i, item, raw_row)) in rows.iter().enumerate() {
        let row = Box4::new(raw_row.x + dx, raw_row.y + dy, raw_row.w, raw_row.h);
        if row.bottom() < clip_top - 6.0 || row.y > clip_bot + 6.0 {
            continue;
        }
        let is_sub = Settings::is_sub_item(item.key);
        if row_pos > 0 && !section_starts.contains(&row_pos) {
            let div_l = if is_sub { 24.0 } else { 8.0 };
            let div_r = if is_sub { 10.0 } else { 8.0 };
            chrome::fill_round(
                window,
                row.x + div_l,
                row.y - 2.0,
                (row.w - div_l - div_r).max(20.0),
                0.75,
                0.35,
                color(0.065),
            );
        }
        let value = &p.values[item.key];
        match item.control {
            Control::Slider { min, max, .. } => {
                let label: std::borrow::Cow<'_, str> = if item.key == ACTIVE_PLAYER_OFFSET_KEY {
                    std::borrow::Cow::Owned(format!(
                        "{} 同步偏移",
                        oly_core::mapping::player_display_name(&p.active_player_bucket)
                    ))
                } else {
                    std::borrow::Cow::Borrowed(item.label)
                };
                let label_left = if is_sub { row.x + 24.0 } else { row.x + 8.0 };
                let val_right = if is_sub { row.right() - 10.0 } else { row.right() - 8.0 };
                let slider_top_cy = row.y + 11.0;
                chrome::paint_text_vcentred(
                    window,
                    &label,
                    label_left,
                    slider_top_cy,
                    if is_sub { 12.0 } else { 12.5 },
                    500.,
                    color(if is_sub { 0.78 } else { 0.84 }),
                );
                let v = value.as_f64().unwrap_or(min);
                let text = if item.key.starts_with("lyrics.playerSyncOffsets.") {
                    let iv = v.round() as i64;
                    if iv == 0 {
                        "0 ms".to_string()
                    } else {
                        format!("{iv:+} ms")
                    }
                } else if item.key == "letterSpacing" {
                    format!("{v:.3} em")
                } else if matches!(item.key, "lineGap" | "innerGap" | "linePaddingX" | "lineRadius") {
                    format!("{v:.2} em")
                } else if matches!(item.key, "coverRadius" | "cornerRadius" | "edgeFeather") {
                    format!("{v:.0} px")
                } else if matches!(item.key, "motionCoverCacheMB" | "lyrics.lyricsCacheMB") {
                    format!("{v:.0} MB")
                } else if matches!(
                    item.key,
                    "fontSize"
                        | "transFontSize"
                        | "playingLineTopOffset"
                        | "romanFontScale"
                        | "bgLineScale"
                        | "bgTransLineScale"
                        | "idleLineOpacity"
                        | "unplayedOriginalOpacity"
                        | "brightAlpha"
                        | "translatedLyricsOpacity"
                        | "transCurrentAlpha"
                        | "bgLineOpacity"
                        | "phoneticLyricsOpacity"
                        | "blurStrength"
                        | "lyrics.matchThreshold"
                ) {
                    format!("{v:.0}%")
                } else if matches!(
                    item.key,
                    "beatFlashThreshold"
                        | "beatFlashStrength"
                        | "beatWobbleThreshold"
                        | "beatWobbleStrength"
                        | "hdrPeakBoost"
                ) {
                    format!("{v:.2}x")
                } else if max <= 4. {
                    format!("{v:.2}")
                } else {
                    format!("{v:.0}")
                };
                let vw = chrome::measure(window, &text, 12., 550.).0;
                chrome::paint_text_vcentred(
                    window,
                    &text,
                    (val_right - vw).max(label_left + 110.),
                    slider_top_cy,
                    12.,
                    550.,
                    color(0.9),
                );
                let (tx, ty, tw) = Settings::slider_track_geom(*item, row);
                chrome::paint_slider(
                    window,
                    tx,
                    ty,
                    tw,
                    ((v - min) / (max - min)) as f32,
                    chrome::accent_rgb(p.accent_hex, 0.9 * opacity),
                    color(0.18),
                    feedback(*i as u8),
                    opacity,
                );
            }
            Control::PlayerOffset(idx) => {
                if let Some((bucket, v)) = p.custom_player_offsets.get(idx) {
                    let label = format!(
                        "{} 同步偏移",
                        oly_core::mapping::player_display_name(bucket)
                    );
                    let slider_top_cy = row.y + 11.0;
                    chrome::paint_text_vcentred(
                        window,
                        &label,
                        row.x + 8.,
                        slider_top_cy,
                        12.5,
                        500.,
                        color(0.84),
                    );
                    let iv = v.round() as i64;
                    let text = if iv == 0 {
                        "0 ms".to_string()
                    } else {
                        format!("{iv:+} ms")
                    };
                    let vw = chrome::measure(window, &text, 12., 550.).0;
                    chrome::paint_text_vcentred(
                        window,
                        &text,
                        (row.right() - 8. - vw).max(row.x + 120.),
                        slider_top_cy,
                        12.,
                        550.,
                        color(0.9),
                    );
                    let (tx, ty, tw) = Settings::slider_track_geom(*item, row);
                    chrome::paint_slider(
                        window,
                        tx,
                        ty,
                        tw,
                        ((*v - (-2000.0)) / 4000.0) as f32,
                        chrome::accent_rgb(p.accent_hex, 0.9 * opacity),
                        color(0.18),
                        feedback(*i as u8),
                        opacity,
                    );
                }
            }
            Control::Switch => {
                let is_source_row = item.key.starts_with("lyrics.enabledSources.");
                let is_dragging = is_source_row && p.dragging_source_row == Some(*i);
                if is_dragging {
                    // Paint the dragged source row in a second pass on top of sliding neighbors.
                    continue;
                }
                let row_dy = if is_source_row {
                    p.source_row_offsets.get(item.key).copied().unwrap_or(0.0)
                } else {
                    0.0
                };
                let draw_row = Box4::new(row.x, row.y + row_dy, row.w, row.h);
                let track = if is_source_row {
                    Settings::source_switch_track(draw_row)
                } else {
                    oly_ui::details::switch_track(draw_row)
                };
                let grip_x = track.x - 24.0;
                let label_right = if is_source_row { grip_x - 10.0 } else { track.x - 8.0 };
                let source_brand = is_source_row
                    .then(|| item.key.strip_prefix("lyrics.enabledSources."))
                    .flatten()
                    .and_then(source_brand_visual);
                let label_x = if let Some((top_rgb, bot_rgb, icon)) = source_brand {
                    let icon_sz = 22.0_f32;
                    paint_brand_app_icon(
                        window,
                        cx,
                        draw_row.x + 8.0,
                        draw_row.centre().1 - icon_sz * 0.5,
                        icon_sz,
                        top_rgb,
                        bot_rgb,
                        icon,
                        opacity,
                    );
                    draw_row.x + 8.0 + icon_sz + 10.0
                } else {
                    draw_row.x + 8.0
                };
                let label_w = (label_right - label_x).max(40.0);
                chrome::paint_text_fitted_vcentred(
                    window,
                    item.label,
                    label_x,
                    draw_row.centre().1,
                    label_w,
                    12.5,
                    500.0,
                    color(0.84),
                );
                if is_source_row {
                    let cy = draw_row.centre().1;
                    let grip_color = color(0.34);
                    for dy_bar in [-4.2f32, 0.0, 4.2] {
                        chrome::fill_round(window, grip_x, cy + dy_bar - 0.75, 12.5, 1.5, 0.75, grip_color);
                    }
                }
                let on = value.as_bool().unwrap_or(false);
                let frac = p
                    .switch_fractions
                    .get(item.key)
                    .copied()
                    .unwrap_or(if on { 1.0 } else { 0.0 });
                let sf = choice_feedback(*i as u8);
                let sw_w = (track.w * (1.0 + sf.squeeze[0])).max(24.0);
                let sw_h = (track.h * (1.0 + sf.squeeze[1])).max(16.0);
                let sw_box = Box4::new(
                    track.x + (track.w - sw_w) * 0.5 + sf.pull[0],
                    track.y + (track.h - sw_h) * 0.5 + sf.pull[1],
                    sw_w,
                    sw_h,
                );
                let sw_fb = crate::player::interaction::Feedback {
                    pull: [0.0, 0.0],
                    squeeze: [0.0, 0.0],
                    ..sf
                };
                chrome::paint_pseudo3d_shadow(window, sw_box, sw_box.h * 0.5, sf.pull, opacity);
                chrome::paint_switch_with_accent(
                    window,
                    sw_box.x,
                    sw_box.y,
                    sw_box.w,
                    sw_box.h,
                    on,
                    frac,
                    sw_fb,
                    p.accent_hex,
                    opacity,
                );
                chrome::paint_pseudo3d_tilt_sheen(window, sw_box, sw_box.h * 0.5, sf.pull, opacity);
            }
            Control::Text { secret } => {
                let field = Settings::choice_pill_rect(row);
                let label_w = (field.x - row.x - 16.).max(40.);
                chrome::paint_text_fitted_vcentred(
                    window,
                    item.label,
                    row.x + 8.,
                    row.centre().1,
                    label_w,
                    12.5,
                    500.,
                    color(0.84),
                );
                let active = p.editing_key == Some(item.key);
                let raw = if active { p.editing_field.text.as_str() } else { value.as_str().unwrap_or_default() };
                let caret_char = if active { p.editing_field.caret() } else { raw.chars().count() };
                let selection = if active { p.editing_field.selection() } else { None };
                let placeholder = if active { "输入后按回车确认" } else { "点击输入" };
                chrome::paint_glass_input_selectable(
                    window,
                    field,
                    placeholder,
                    raw,
                    secret,
                    active,
                    p.caret_visible,
                    caret_char,
                    selection,
                    p.accent_hex,
                    opacity,
                );
            }
            Control::Segmented(options) => {
                if Settings::is_visual_card_key(item.key) {
                    paint_visual_card_row(
                        window,
                        row,
                        *item,
                        options,
                        value.as_str(),
                        choice_feedback(*i as u8),
                        p.accent_hex,
                        opacity,
                    );
                    continue;
                }
                let count = options.len().max(1);
                let fallback_track = Settings::segmented_track_rect(*raw_row, count);
                let seg = p.segmented.get(item.key);
                let base_track = seg.map(|s| s.track_rect).unwrap_or(fallback_track);
                let well = seg.map(|s| s.well_rect).unwrap_or(base_track);
                let lens = seg.map(|s| s.lens_rect).unwrap_or(base_track);
                let swell = seg.map(|s| s.swell).unwrap_or(0.0).max(0.0);
                let active_slot = seg.map(|s| s.active_slot).unwrap_or(0);
                let fb = choice_feedback(*i as u8);
                let track = Box4::new(base_track.x + dx, base_track.y + dy, base_track.w, base_track.h);
                let well_d = Box4::new(well.x + dx, well.y + dy, well.w, well.h);
                let lens_d = Box4::new(
                    lens.x + dx + fb.pull[0] * 0.35,
                    lens.y + dy + fb.pull[1] * 0.25,
                    lens.w,
                    lens.h,
                );
                let label_w = (track.x - row.x - 16.).max(40.);
                chrome::paint_text_fitted_vcentred(
                    window,
                    item.label,
                    row.x + 8.,
                    row.centre().1,
                    label_w,
                    12.5,
                    500.,
                    color(0.84),
                );
                chrome::paint_segmented_well(window, well_d, well_d.h * 0.5, opacity);
                let pill_radius = lens_d.h * 0.5;
                let (rest_alpha, _) = chrome::segmented_crossfade(swell);
                chrome::paint_segmented_rest_pill(
                    window,
                    lens_d,
                    pill_radius,
                    p.accent_hex,
                    rest_alpha,
                    opacity,
                );
                let cell_w = track.w / count as f32;
                let base_cx = track.centre().0;
                let spread = if track.w > 2.0 { well_d.w / track.w } else { 1.0 };
                let font_sz = 13.0 * (1.0 + 0.08 * swell);
                for (slot_i, (_, opt_label)) in options.iter().enumerate() {
                    let slot_cx = base_cx + ((track.x + (slot_i as f32 + 0.5) * cell_w) - base_cx) * spread;
                    let sb = Box4::new(slot_cx - cell_w * 0.5, track.y, cell_w, track.h);
                    let selected = slot_i == active_slot;
                    chrome::paint_text_box_centred(
                        window,
                        opt_label,
                        sb,
                        font_sz,
                        if selected { 600.0 } else { 500.0 },
                        if selected {
                            chrome::segmented_active_text_blended(p.accent_hex, rest_alpha, 0.98 * opacity)
                        } else {
                            color(0.66 + 0.20 * fb.hover)
                        },
                    );
                }
                if dx.abs() < 0.5 && dy.abs() < 0.5 && swell > 0.005 {
                    if let Some((grect, surface, snapshot, hook)) = seg.and_then(|s| s.glass) {
                        window.paint_custom_surface_with_scene(
                            gpui::Bounds {
                                origin: gpui::point(
                                    gpui::px(grect.left as f32),
                                    gpui::px(grect.top as f32),
                                ),
                                size: gpui::size(
                                    gpui::px(grect.width as f32),
                                    gpui::px(grect.height as f32),
                                ),
                            },
                            surface,
                            snapshot,
                            hook,
                        );
                    } else {
                        chrome::paint_segmented_lens(window, lens_d, pill_radius, swell, fb, opacity);
                    }
                }
            }
            Control::Choice(options) => {
                let pill = Settings::choice_pill_rect(row);
                let label_w = (pill.x - row.x - 16.).max(40.);
                chrome::paint_text_fitted_vcentred(
                    window,
                    item.label,
                    row.x + 8.,
                    row.centre().1,
                    label_w,
                    12.5,
                    500.0,
                    color(0.84),
                );
                let label = if item.key == "maxFps" {
                    p.max_fps_label.as_str()
                } else {
                    options
                        .iter()
                        .find(|(k, _)| Some(*k) == value.as_str())
                        .map(|(_, v)| *v)
                        .or_else(|| {
                            if item.key == "lyrics.aiModel" {
                                value
                                    .as_str()
                                    .and_then(|cur| p.custom_models.iter().find(|m| m.as_str() == cur).map(String::as_str))
                            } else {
                                None
                            }
                        })
                        .unwrap_or("默认")
                };
                let is_open = p.dropdown.as_ref().is_some_and(|d| d.row_index == *i);
                chrome::paint_choice_pill_state(
                    window,
                    pill,
                    label,
                    is_open,
                    p.accent_hex,
                    choice_feedback(*i as u8),
                    opacity,
                );
            }
            Control::Action { button, danger } => {
                let fb = choice_feedback(*i as u8);
                let dynamic_btn: Option<String> = if item.key == "action.checkUpdate" {
                    Some(crate::updater::global().button_label())
                } else {
                    None
                };
                let btn_text = if item.key == "action.resetDefaults" && p.reset_armed {
                    "再次点击确认"
                } else if let Some(ref dyn_label) = dynamic_btn {
                    dyn_label.as_str()
                } else {
                    button
                };
                let primary = item.key == "action.checkUpdate"
                    && crate::updater::global().is_update_available();
                let is_about_btn = matches!(
                    item.key,
                    "action.openWebsite"
                        | "action.openRepo"
                        | "action.checkUpdate"
                        | "action.privacyPolicy"
                );
                let btn_w = if is_about_btn {
                    64.0
                } else {
                    (chrome::measure(window, btn_text, 12.0, 580.0).0 + 24.0).clamp(64.0, 184.0)
                };
                let btn = Box4::new(row.right() - 8.0 - btn_w, row.y + (row.h - 28.0) * 0.5, btn_w, 28.0);
                let action_brand = matches!(
                    item.key,
                    "action.appleMusicLogin" | "action.appleMusicLogout"
                )
                .then(|| source_brand_visual("applemusic"))
                .flatten();
                let label_x = if let Some((top_rgb, bot_rgb, icon)) = action_brand {
                    let icon_sz = 22.0_f32;
                    paint_brand_app_icon(
                        window,
                        cx,
                        row.x + 8.0,
                        row.centre().1 - icon_sz * 0.5,
                        icon_sz,
                        top_rgb,
                        bot_rgb,
                        icon,
                        opacity,
                    );
                    row.x + 8.0 + icon_sz + 10.0
                } else {
                    row.x + 8.0
                };
                let label_w = (btn.x - label_x - 8.0).max(40.0);
                let dynamic_row_label: Option<String> = match item.key {
                    "action.appleMusicLogin" => {
                        if oly_engine::apple_music::is_expired() {
                            Some("Apple Music · 登录已过期".into())
                        } else {
                            Some("Apple Music（需订阅，右键可粘贴 Token）".into())
                        }
                    }
                    "action.appleMusicLogout" => {
                        let sf = oly_engine::apple_music::get_auth()
                            .map(|a| oly_engine::apple_music::storefront_label(&a.storefront))
                            .unwrap_or_else(|| "已连接".into());
                        Some(format!("Apple Music · 已登录（{sf}）"))
                    }
                    _ => None,
                };
                let row_label = dynamic_row_label.as_deref().unwrap_or(item.label);
                let dynamic_sub: Option<String> = if item.key == "action.pickCustomLyricsDir" {
                    if p.custom_lyrics_dir.is_empty() {
                        Some("未设置目录 · 设置后自动扫描本地歌词".into())
                    } else {
                        Some(format!("{} · 右键清空目录", p.custom_lyrics_dir))
                    }
                } else if item.key == "action.pickDataDir" {
                    if p.data_dir_is_custom {
                        Some(format!("{} · 右键恢复默认并重启", p.data_dir_summary))
                    } else {
                        Some(format!("{} · 切换后自动迁移并重启", p.data_dir_summary))
                    }
                } else {
                    None
                };
                paint_row_label_with_sub(
                    window,
                    row_label,
                    dynamic_sub.as_deref(),
                    label_x,
                    row.centre().1,
                    label_w,
                    opacity,
                );
                chrome::paint_glass_button(
                    window,
                    btn,
                    btn_text,
                    p.accent_hex,
                    primary,
                    danger,
                    fb,
                    opacity,
                );
            }
            Control::Info(val) => {
                let dynamic_val = if item.key == "about.version" {
                    Some(crate::updater::global().version_badge(val))
                } else {
                    None
                };
                let val_str = dynamic_val.as_deref().unwrap_or(val);
                let val_w = chrome::measure(window, val_str, 12.5, 500.0).0;
                let label_w = (row.w - val_w - 28.0).max(40.0);
                chrome::paint_text_fitted_vcentred(
                    window,
                    item.label,
                    row.x + 8.,
                    row.centre().1,
                    label_w,
                    12.5,
                    500.,
                    color(0.84),
                );
                chrome::paint_text_vcentred(
                    window,
                    val_str,
                    row.right() - 8. - val_w,
                    row.centre().1,
                    12.5,
                    500.,
                    color(0.60),
                );
            }
            Control::AliasRow(alias_idx) => {
                if let Some((from, to)) = p.artist_aliases.get(alias_idx) {
                    let fb = choice_feedback(*i as u8);
                    let del_w = 50.0;
                    let del_r = Box4::new(row.right() - 8.0 - del_w, row.y + (row.h - 26.0) * 0.5, del_w, 26.0);
                    let text_w = (del_r.x - row.x - 16.0).max(40.0);
                    let display = format!("{from}  →  {to}");
                    chrome::paint_text_fitted_vcentred(
                        window,
                        &display,
                        row.x + 8.0,
                        row.centre().1,
                        text_w,
                        12.5,
                        500.0,
                        color(0.88),
                    );
                    chrome::paint_glass_button(
                        window,
                        del_r,
                        "删除",
                        p.accent_hex,
                        false,
                        false,
                        fb,
                        opacity,
                    );
                }
            }
            Control::PollQuestion(p_idx) => {
                if let Some(poll) = p.active_polls.get(p_idx) {
                    let display_title: std::borrow::Cow<'_, str> = if poll.multiple {
                        if let Some(max) = poll.max_select {
                            std::borrow::Cow::Owned(format!("{}（多选，最多 {} 项）", poll.title, max))
                        } else {
                            std::borrow::Cow::Owned(format!("{}（多选）", poll.title))
                        }
                    } else {
                        std::borrow::Cow::Borrowed(&poll.title)
                    };
                    let text_w = (row.w - 16.0).max(40.0);
                    let mut lines = super::wrap_modal_lines(window, &display_title, text_w, 12.5, 560.0);
                    if lines.len() > 2 {
                        lines.truncate(2);
                    }
                    let line_h = 18.0;
                    let total_h = lines.len() as f32 * line_h;
                    let start_y = row.centre().1 - total_h * 0.5 + line_h * 0.5;
                    for (li, line) in lines.iter().enumerate() {
                        chrome::paint_text_fitted_vcentred(
                            window,
                            line,
                            row.x + 8.0,
                            start_y + li as f32 * line_h,
                            text_w,
                            12.5,
                            560.0,
                            color(0.92),
                        );
                    }
                }
            }
            Control::PollOption(p_idx, idx) => {
                if let Some(poll) = p.active_polls.get(p_idx)
                    && let Some(opt) = poll.options.get(idx)
                {
                    let voted_ids = p.poll_voted.get(&poll.id);
                    let is_voted = voted_ids.is_some();
                    let selected = voted_ids
                        .map(|vs| vs.iter().any(|v| v == &opt.id))
                        .unwrap_or_else(|| {
                            p.poll_selections
                                .get(&poll.id)
                                .is_some_and(|vs| vs.iter().any(|v| v == &opt.id))
                        });
                    let fb = choice_feedback(*i as u8);
                    let r = 8.0;
                    let cx_d = row.x + 18.0;
                    let cy_d = row.centre().1;
                    let ring_alpha = if selected {
                        0.95
                    } else if is_voted {
                        0.28
                    } else {
                        0.45 + 0.20 * fb.hover
                    };
                    let ring_color = if selected {
                        gpui::Hsla::from(gpui::rgb(p.accent_hex)).opacity(ring_alpha * opacity)
                    } else {
                        color(ring_alpha)
                    };
                    let outer_radius = if poll.multiple { 4.5 } else { r };
                    chrome::stroke_round(
                        window,
                        cx_d - r,
                        cy_d - r,
                        r * 2.0,
                        r * 2.0,
                        outer_radius,
                        1.5,
                        ring_color,
                    );
                    if selected {
                        let ir = if poll.multiple { 4.5 } else { 4.2 };
                        let inner_radius = if poll.multiple { 2.2 } else { ir };
                        chrome::fill_round(
                            window,
                            cx_d - ir,
                            cy_d - ir,
                            ir * 2.0,
                            ir * 2.0,
                            inner_radius,
                            gpui::Hsla::from(gpui::rgb(p.accent_hex)).opacity(0.98 * opacity),
                        );
                    }
                    let label_alpha = if selected {
                        0.96
                    } else if is_voted {
                        0.48
                    } else {
                        0.84 + 0.10 * fb.hover
                    };
                    let label_x = cx_d + r + 10.0;
                    let label_w = (row.right() - 10.0 - label_x).max(40.0);
                    chrome::paint_text_fitted_vcentred(
                        window,
                        &opt.label,
                        label_x,
                        cy_d,
                        label_w,
                        12.5,
                        if selected { 580.0 } else { 500.0 },
                        color(label_alpha),
                    );
                }
            }
            Control::PollSubmit(p_idx) => {
                if let Some(poll) = p.active_polls.get(p_idx) {
                    let fb = choice_feedback(*i as u8);
                    let is_voted = p.poll_voted.contains_key(&poll.id);
                    let is_submitting = p.poll_submitting_id.as_deref() == Some(poll.id.as_str());
                    let has_sel = p
                        .poll_selections
                        .get(&poll.id)
                        .is_some_and(|vs| !vs.is_empty());
                    let btn_text = if is_voted {
                        "已投票"
                    } else if is_submitting {
                        "提交中…"
                    } else {
                        "提交"
                    };
                    let hint = if is_voted {
                        "每个问题仅可投票一次，感谢参与"
                    } else if has_sel {
                        "提交后不可修改"
                    } else if poll.multiple {
                        "可单选或多选后提交"
                    } else {
                        "请选择一个选项后提交"
                    };
                    let btn_w = 76.0;
                    let btn = Box4::new(row.right() - 8.0 - btn_w, row.y + (row.h - 28.0) * 0.5, btn_w, 28.0);
                    let hint_w = (btn.x - row.x - 16.0).max(40.0);
                    chrome::paint_text_fitted_vcentred(
                        window,
                        hint,
                        row.x + 8.0,
                        row.centre().1,
                        hint_w,
                        11.5,
                        480.0,
                        color(0.55),
                    );
                    let primary = !is_voted && !is_submitting && has_sel;
                    let btn_opacity = if is_voted || is_submitting || !has_sel {
                        opacity * 0.72
                    } else {
                        opacity
                    };
                    chrome::paint_glass_button(
                        window,
                        btn,
                        btn_text,
                        p.accent_hex,
                        primary,
                        false,
                        fb,
                        btn_opacity,
                    );
                }
            }
        }
    }
    if let Some(drag_idx) = p.dragging_source_row {
        if let Some((i, item, raw_row)) = rows
            .iter()
            .find(|(idx, item, _)| *idx == drag_idx && item.key.starts_with("lyrics.enabledSources."))
        {
            let swell = p.source_drag_swell.clamp(0.0, 1.0);
            let scale = 1.0 + 0.028 * swell;
            let expand_x = 4.0 * swell;
            let expand_y = 2.0 * swell;
            let base_row = Box4::new(
                raw_row.x + dx,
                raw_row.y + dy + p.source_drag_y,
                raw_row.w,
                raw_row.h,
            );
            let card = Box4::new(
                base_row.x - expand_x,
                base_row.y - expand_y,
                base_row.w + expand_x * 2.0,
                base_row.h + expand_y * 2.0,
            );
            chrome::elevation(window, card, 10.5, 0.14 * swell * opacity);
            let fill = if chrome::is_light_theme() {
                gpui::Hsla::from(gpui::rgb(0xFF_FF_FF))
                    .opacity((0.86 + 0.08 * swell) * opacity)
            } else {
                color(0.075 + 0.045 * swell)
            };
            chrome::fill_round(window, card.x, card.y, card.w, card.h, 10.5, fill);
            chrome::stroke_round(
                window,
                card.x,
                card.y,
                card.w,
                card.h,
                10.5,
                0.75,
                if chrome::is_light_theme() {
                    chrome::themed_border((0.10 + 0.06 * swell) * opacity)
                } else {
                    color(0.14 + 0.08 * swell)
                },
            );
            let base_track = Settings::source_switch_track(base_row);
            let sw = base_track.w * scale;
            let sh = base_track.h * scale;
            let track = Box4::new(
                base_track.centre().0 - sw * 0.5 + expand_x * 0.45,
                base_track.centre().1 - sh * 0.5,
                sw,
                sh,
            );
            let grip_w = 12.5 * scale;
            let grip_h = 1.5 * scale;
            let grip_gap = 4.2 * scale;
            let grip_x = track.x - 24.0 * scale;
            let base_label_x = base_row.x + 8.0 - expand_x * 0.35;
            let label_x = if let Some((top_rgb, bot_rgb, icon)) = item
                .key
                .strip_prefix("lyrics.enabledSources.")
                .and_then(source_brand_visual)
            {
                let icon_sz = 22.0 * scale;
                paint_brand_app_icon(
                    window,
                    cx,
                    base_label_x,
                    base_row.centre().1 - icon_sz * 0.5,
                    icon_sz,
                    top_rgb,
                    bot_rgb,
                    icon,
                    opacity,
                );
                base_label_x + icon_sz + 10.0 * scale
            } else {
                base_label_x
            };
            let label_w = (grip_x - 10.0 - label_x).max(40.0);
            chrome::paint_text_fitted_vcentred(
                window,
                item.label,
                label_x,
                base_row.centre().1,
                label_w,
                12.5 * scale,
                550.,
                color(0.95),
            );
            let cy = base_row.centre().1;
            let grip_color = color(0.66 + 0.18 * swell);
            for dy_bar in [-grip_gap, 0.0, grip_gap] {
                chrome::fill_round(
                    window,
                    grip_x,
                    cy + dy_bar - grip_h * 0.5,
                    grip_w,
                    grip_h,
                    grip_h * 0.5,
                    grip_color,
                );
            }
            let value = &p.values[item.key];
            let on = value.as_bool().unwrap_or(false);
            let frac = p
                .switch_fractions
                .get(item.key)
                .copied()
                .unwrap_or(if on { 1.0 } else { 0.0 });
            let sf = choice_feedback(*i as u8);
            let sw_w = (track.w * (1.0 + sf.squeeze[0])).max(24.0);
            let sw_h = (track.h * (1.0 + sf.squeeze[1])).max(16.0);
            let sw_box = Box4::new(
                track.x + (track.w - sw_w) * 0.5 + sf.pull[0],
                track.y + (track.h - sw_h) * 0.5 + sf.pull[1],
                sw_w,
                sw_h,
            );
            let sw_fb = crate::player::interaction::Feedback {
                pull: [0.0, 0.0],
                squeeze: [0.0, 0.0],
                ..sf
            };
            chrome::paint_pseudo3d_shadow(window, sw_box, sw_box.h * 0.5, sf.pull, opacity);
            chrome::paint_switch_with_accent(
                window,
                sw_box.x,
                sw_box.y,
                sw_box.w,
                sw_box.h,
                on,
                frac,
                sw_fb,
                p.accent_hex,
                opacity,
            );
            chrome::paint_pseudo3d_tilt_sheen(window, sw_box, sw_box.h * 0.5, sf.pull, opacity);
        }
    }
}

fn paint_section_card_shell(window: &mut gpui::Window, group_box: Box4, opacity: f32) {
    use crate::player::chrome;
    if chrome::is_light_theme() {
        chrome::fill_round(
            window,
            group_box.x,
            group_box.y,
            group_box.w,
            group_box.h,
            12.0,
            gpui::Hsla::from(gpui::rgb(0xFF_FF_FF)).opacity(0.78 * opacity),
        );
        chrome::stroke_round(
            window,
            group_box.x,
            group_box.y,
            group_box.w,
            group_box.h,
            12.0,
            0.75,
            gpui::Hsla::from(gpui::rgb(0x0F_17_2A)).opacity(0.095 * opacity),
        );
    } else if chrome::is_clear_glass() {
        chrome::fill_round(
            window,
            group_box.x,
            group_box.y,
            group_box.w,
            group_box.h,
            12.0,
            gpui::Hsla::from(gpui::rgb(0xFF_FF_FF)).opacity(0.08 * opacity),
        );
        chrome::stroke_round(
            window,
            group_box.x,
            group_box.y,
            group_box.w,
            group_box.h,
            12.0,
            0.75,
            gpui::Hsla::from(gpui::rgb(0xFF_FF_FF)).opacity(0.17 * opacity),
        );
    } else {
        chrome::fill_round(
            window,
            group_box.x,
            group_box.y,
            group_box.w,
            group_box.h,
            12.0,
            gpui::Hsla::from(gpui::rgb(0xFF_FF_FF)).opacity(0.055 * opacity),
        );
        chrome::stroke_round(
            window,
            group_box.x,
            group_box.y,
            group_box.w,
            group_box.h,
            12.0,
            0.75,
            gpui::Hsla::from(gpui::rgb(0xFF_FF_FF)).opacity(0.095 * opacity),
        );
    }
}

fn paint_row_label_with_sub(
    window: &mut gpui::Window,
    label: &str,
    sub: Option<&str>,
    x: f32,
    cy: f32,
    max_w: f32,
    opacity: f32,
) {
    use crate::player::chrome;
    if let Some(sub_text) = sub {
        chrome::paint_text_fitted_vcentred(
            window,
            label,
            x,
            cy - 7.5,
            max_w,
            12.5,
            500.0,
            chrome::text(0.86 * opacity),
        );
        chrome::paint_text_fitted_vcentred(
            window,
            sub_text,
            x,
            cy + 8.5,
            max_w,
            10.5,
            450.0,
            chrome::text(0.48 * opacity),
        );
    } else {
        chrome::paint_text_fitted_vcentred(
            window,
            label,
            x,
            cy,
            max_w,
            12.5,
            500.0,
            chrome::text(0.84 * opacity),
        );
    }
}

fn paint_about_hero_card(
    window: &mut gpui::Window,
    cx: &gpui::App,
    hero: Box4,
    about_icon: Option<gpui::CustomSurfaceHandle>,
    accent_hex: u32,
    opacity: f32,
) {
    use crate::player::chrome;
    use gpui::{BorderStyle, Corners, Edges, Hsla, bounds, linear_color_stop, linear_gradient, point, px, quad, rgb, size};

    paint_section_card_shell(window, hero, opacity);
    let icon_sz = 40.0_f32;
    let ix = hero.x + 14.0;
    let iy = hero.centre().1 - icon_sz * 0.5;
    if let Some(handle) = about_icon {
        let icon_bounds = bounds(point(px(ix), px(iy)), size(px(icon_sz), px(icon_sz)));
        if opacity < 0.995 {
            window.paint_custom_surface_rounded_opacity(icon_bounds, px(0.0), handle, opacity);
        } else {
            window.paint_custom_surface_rounded(icon_bounds, px(0.0), handle);
        }
    } else {
        window.paint_quad(quad(
            bounds(point(px(ix), px(iy)), size(px(icon_sz), px(icon_sz))),
            Corners::all(px(10.0)),
            linear_gradient(
                135.0,
                linear_color_stop(Hsla::from(rgb(0x38_BD_F8)).opacity(opacity), 0.0),
                linear_color_stop(Hsla::from(rgb(0x4F_46_E5)).opacity(opacity), 1.0),
            ),
            Edges::all(px(0.8)),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.28 * opacity),
            BorderStyle::Solid,
        ));
        crate::player::icons::paint(
            window,
            cx,
            crate::player::icons::Icon::MusicNote,
            Box4::new(ix + 10.0, iy + 10.0, 20.0, 20.0),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.96 * opacity),
        );
    }
    let tx = ix + icon_sz + 14.0;
    let title_y = hero.centre().1;
    chrome::paint_text_vcentred(
        window,
        "OverLyrics",
        tx,
        title_y,
        16.0,
        700.0,
        chrome::text(0.95 * opacity),
    );
    let title_w = chrome::measure(window, "OverLyrics", 16.0, 700.0).0;
    let ver = concat!("v", env!("CARGO_PKG_VERSION"));
    let ver_w = chrome::measure(window, ver, 10.5, 600.0).0 + 12.0;
    let badge = Box4::new(tx + title_w + 8.0, title_y - 9.0, ver_w, 18.0);
    let fill_a = if chrome::is_light_theme() { 0.13 } else { 0.20 };
    chrome::fill_round(
        window,
        badge.x,
        badge.y,
        badge.w,
        badge.h,
        6.0,
        chrome::accent_rgb(accent_hex, fill_a * opacity),
    );
    chrome::stroke_round(
        window,
        badge.x,
        badge.y,
        badge.w,
        badge.h,
        6.0,
        0.75,
        chrome::accent_rgb(accent_hex, 0.36 * opacity),
    );
    chrome::paint_text_box_centred(
        window,
        ver,
        badge,
        10.5,
        600.0,
        chrome::segmented_active_text(accent_hex, 0.96 * opacity),
    );
}

#[allow(clippy::too_many_arguments)]
fn paint_visual_card_row(
    window: &mut gpui::Window,
    row: Box4,
    item: Item,
    options: &[(&str, &str)],
    current: Option<&str>,
    fb: crate::player::interaction::Feedback,
    accent_hex: u32,
    opacity: f32,
) {
    use crate::player::chrome;
    use gpui::{BorderStyle, Corners, Edges, Hsla, bounds, linear_color_stop, linear_gradient, point, px, quad, rgb, size};

    chrome::paint_text_fitted_vcentred(
        window,
        item.label,
        row.x + 8.0,
        row.y + 13.0,
        (row.w - 16.0).max(60.0),
        12.5,
        520.0,
        chrome::text(0.88 * opacity),
    );
    let count = options.len().max(1);
    let cards = Settings::visual_card_rects(row, count);
    let hovered_slot = if fb.hover > 0.02 {
        let norm = ((fb.focus[0] + 1.0) * 0.5).clamp(0.0, 0.999);
        Some((norm * count as f32) as usize)
    } else {
        None
    };
    let light = chrome::is_light_theme();
    for (idx, (&(opt_key, opt_label), card)) in options.iter().zip(cards).enumerate() {
        let selected = current == Some(opt_key);
        let hovered = hovered_slot == Some(idx);
        let fill = if selected {
            chrome::accent_rgb(accent_hex, (if light { 0.12 } else { 0.18 }) * opacity)
        } else if hovered {
            chrome::text((if light { 0.055 } else { 0.085 }) * opacity)
        } else {
            chrome::text((if light { 0.028 } else { 0.035 }) * opacity)
        };
        let border = if selected {
            chrome::accent_rgb(accent_hex, 0.85 * opacity)
        } else if hovered {
            chrome::text(0.24 * opacity)
        } else {
            chrome::text(0.11 * opacity)
        };
        chrome::fill_round(window, card.x, card.y, card.w, card.h, 10.0, fill);
        chrome::stroke_round(
            window,
            card.x,
            card.y,
            card.w,
            card.h,
            10.0,
            if selected { 1.4 } else { 0.85 },
            border,
        );
        let thumb = Box4::new(card.x + 5.0, card.y + 5.0, (card.w - 10.0).max(20.0), (card.h - 27.0).max(24.0));
        let (c0, c1, inner_fill, inner_rim): (u32, u32, Option<(u32, f32)>, u32) = match (item.key, opt_key) {
            ("themeMode", "glass") => (0x0E_A5_E9, 0x63_66_F1, Some((0xFF_FF_FF, 0.24)), 0xFF_FF_FF),
            ("themeMode", "light") => (0xD8_E6_F8, 0xF3_F6_FB, Some((0xFF_FF_FF, 0.92)), 0x0F_17_2A),
            ("themeMode", _) => (0x15_18_21, 0x26_2B_38, Some((0x2B_2E_39, 0.90)), 0xFF_FF_FF),
            ("ddaGlassStyle", "clear") => (0x38_BD_F8, 0x63_66_F1, Some((0xFF_FF_FF, 0.16)), 0xFF_FF_FF),
            ("ddaGlassStyle", "frost") => (0x94_A3_B8, 0x47_55_69, Some((0xFF_FF_FF, 0.30)), 0xFF_FF_FF),
            ("ddaGlassStyle", "lens") => (0x60_A5_FA, 0x1E_29_3B, Some((0xFF_FF_FF, 0.22)), 0xFF_FF_FF),
            ("ddaGlassStyle", _) => (0xF4_72_B6, 0x38_BD_F8, Some((0xFF_FF_FF, 0.22)), 0xFF_FF_FF),
            _ => (0x24_28_34, 0x18_1B_24, None, 0xFF_FF_FF),
        };
        let angle = 135.0;
        window.paint_quad(quad(
            bounds(point(px(thumb.x), px(thumb.y)), size(px(thumb.w), px(thumb.h))),
            Corners::all(px(6.5)),
            linear_gradient(
                angle,
                linear_color_stop(Hsla::from(rgb(c0)).opacity(0.95 * opacity), 0.0),
                linear_color_stop(Hsla::from(rgb(c1)).opacity(0.95 * opacity), 1.0),
            ),
            Edges::all(px(0.65)),
            Hsla::from(rgb(inner_rim)).opacity((if opt_key == "light" { 0.12 } else { 0.24 }) * opacity),
            BorderStyle::Solid,
        ));
        if let Some((fill_rgb, fill_a)) = inner_fill {
            let inset = Box4::new(thumb.x + 6.0, thumb.y + 6.0, (thumb.w - 12.0).max(8.0), (thumb.h - 12.0).max(8.0));
            chrome::fill_round(
                window,
                inset.x,
                inset.y,
                inset.w,
                inset.h,
                4.5,
                Hsla::from(rgb(fill_rgb)).opacity(fill_a * opacity),
            );
            chrome::stroke_round(
                window,
                inset.x,
                inset.y,
                inset.w,
                inset.h,
                4.5,
                0.65,
                Hsla::from(rgb(inner_rim)).opacity((if opt_key == "light" { 0.14 } else { 0.36 }) * opacity),
            );
        }
        let label_r = Box4::new(card.x + 2.0, thumb.bottom() + 1.0, (card.w - 4.0).max(16.0), (card.bottom() - thumb.bottom() - 2.0).max(14.0));
        chrome::paint_text_box_centred(
            window,
            opt_label,
            label_r,
            11.0,
            if selected { 620.0 } else { 500.0 },
            if selected {
                chrome::segmented_active_text(accent_hex, 0.98 * opacity)
            } else {
                chrome::text((0.72 + 0.18 * if hovered { 1.0 } else { 0.0 }) * opacity)
            },
        );
    }
}
