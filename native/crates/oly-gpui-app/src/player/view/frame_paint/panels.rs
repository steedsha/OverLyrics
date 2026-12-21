//! Volume popover and lyrics/media/cover/wallpaper picker content painters.

use super::super::*;

/// Apple Control Center style thick liquid-pill Volume popover for the main player window.
#[allow(clippy::too_many_arguments)]
pub(in crate::player) fn paint_volume_pill_panel_contents(
    window: &mut Window,
    cx: &App,
    panel_rect: GlassRect,
    volume_value: f64,
    volume_enabled: bool,
    status_str: &str,
    volume_label: &str,
    accent_hex: u32,
    light_panel: bool,
    track_feedback: Feedback,
    content_alpha: f32,
) {
    let text = |alpha: f32| chrome::text(alpha * content_alpha);
    let accent = |alpha: f32| chrome::accent_rgb(accent_hex, alpha * content_alpha);
    let left = panel_rect.left as f32;
    let top = panel_rect.top as f32;
    let width = panel_rect.width as f32;

    let swell_h = if volume_enabled {
        3.0 * track_feedback.press + 1.0 * track_feedback.hover
    } else {
        0.0
    };
    let base_h = 30.0_f32;
    let pill_h = base_h + swell_h;
    let track_x = left + 10.0;
    let track_w = (width - 20.0).max(40.0);
    let track_cy = top + 10.0 + base_h * 0.5;
    let track_y = track_cy - pill_h * 0.5;
    let pill_r = pill_h * 0.5;

    let clear = chrome::is_clear_glass();
    let well_bg = if clear {
        Hsla::from(rgb(0xFF_FF_FF)).opacity(0.11 * content_alpha)
    } else if light_panel {
        Hsla::from(rgb(0x14_1A_26)).opacity(0.085 * content_alpha)
    } else {
        Hsla::from(rgb(0xFF_FF_FF)).opacity(0.12 * content_alpha)
    };
    let well_rim = if clear {
        Hsla::from(rgb(0xFF_FF_FF)).opacity(0.24 * content_alpha)
    } else if light_panel {
        Hsla::from(rgb(0x14_1A_26)).opacity(0.10 * content_alpha)
    } else {
        Hsla::from(rgb(0xFF_FF_FF)).opacity(0.15 * content_alpha)
    };
    chrome::fill_round(window, track_x, track_y, track_w, pill_h, pill_r, well_bg);

    let f = (volume_value / 100.0).clamp(0.0, 1.0) as f32;
    if f > 0.005 {
        let fill_w = (pill_h + (track_w - pill_h) * f).clamp(pill_h, track_w);
        let fill_col = if !volume_enabled {
            text(0.24)
        } else if light_panel {
            accent(0.90)
        } else {
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.88 * content_alpha)
        };
        chrome::fill_round(window, track_x, track_y, fill_w, pill_h, pill_r, fill_col);
    }
    chrome::stroke_round(window, track_x, track_y, track_w, pill_h, pill_r, 0.85, well_rim);

    let icon_on_fill = volume_enabled && f > 0.005;
    let icon_col = if icon_on_fill {
        if light_panel {
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.96 * content_alpha)
        } else {
            Hsla::from(rgb(0x16_1A_22)).opacity(0.90 * content_alpha)
        }
    } else {
        text(if volume_enabled { 0.78 } else { 0.40 })
    };
    icons::paint(
        window,
        cx,
        Icon::Volume,
        Box4::new(track_x + 9.0, track_cy - 7.5, 15.0, 15.0),
        icon_col,
    );

    let pct_w = chrome::measure(window, status_str, 12.0, 650.0).0.min(72.0);
    let pct_on_fill = volume_enabled && f > 0.78;
    let pct_col = if pct_on_fill {
        if light_panel {
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.96 * content_alpha)
        } else {
            Hsla::from(rgb(0x16_1A_22)).opacity(0.90 * content_alpha)
        }
    } else {
        text(if volume_enabled { 0.86 } else { 0.45 })
    };
    chrome::paint_text_fitted_vcentred(
        window,
        status_str,
        (track_x + track_w - 11.0 - pct_w).max(track_x + 30.0),
        track_cy,
        72.0,
        12.0,
        650.0,
        pct_col,
    );

    let meta_cy = top + 56.0;
    let hint = if volume_enabled { "滚轮调节" } else { "不可调节" };
    let hint_w = chrome::measure(window, hint, 10.5, 450.0).0;
    let label_max = (width - 28.0 - hint_w - 8.0).max(40.0);
    chrome::paint_text_fitted_vcentred(
        window,
        volume_label,
        left + 14.0,
        meta_cy,
        label_max,
        11.5,
        500.0,
        text(0.58),
    );
    chrome::paint_text_vcentred(
        window,
        hint,
        left + width - 14.0 - hint_w,
        meta_cy,
        10.5,
        450.0,
        text(0.38),
    );
}

#[allow(clippy::too_many_arguments)]
pub(in crate::player) fn paint_lyrics_picker_contents(
    window: &mut Window,
    cx: &App,
    panel_rect: GlassRect,
    picker_title: &str,
    show_lyrics_actions: bool,
    candidates: &[PickerEntry],
    picker_scroll_px: f32,
    smart_switch_fractions: &[(String, f32)],
    picker_refresh_angle: f32,
    accent_hex: u32,
    light_panel: bool,
    content_alpha: f32,
    track_title: &str,
    search_fb: Option<Feedback>,
    import_fb: Feedback,
    refresh_fb: Feedback,
    candidate_fb: impl Fn(usize) -> Feedback,
    smart_fb: impl Fn(usize) -> Feedback,
) {
    let text = |alpha: f32| chrome::text(alpha * content_alpha);
    let accent = |alpha: f32| chrome::accent_rgb(accent_hex, alpha * content_alpha);
    let x = panel_rect.left as f32 + 16.0;
    let top = panel_rect.top as f32;
    chrome::paint_text(window, picker_title, x, top + 13.0, 13.5, 650.0, text(0.95));
    if show_lyrics_actions {
        let s_box = picker_search_rect(panel_rect);
        let r_box = picker_refresh_rect(panel_rect);
        let group_x = (if search_fb.is_some() { s_box.x } else { picker_import_rect(panel_rect).x }) - 3.0;
        let group_w = (r_box.right() - group_x + 3.0).max(32.0);
        let group_y = r_box.y - 2.0;
        let group_h = r_box.h + 4.0;
        chrome::fill_round(window, group_x, group_y, group_w, group_h, group_h * 0.5, text(0.065));
        chrome::stroke_round(window, group_x, group_y, group_w, group_h, group_h * 0.5, 0.75, text(0.10));
        let paint_icon_lens = |window: &mut Window, box_r: Box4, fb: Feedback| {
            let swell = (fb.press * 0.95 + fb.hover * 0.30).clamp(0.0, 1.15);
            if swell > 0.01 {
                let sx = (1.0 + fb.squeeze[0] * 0.45).max(0.75);
                let sy = (1.0 + fb.squeeze[1] * 0.45).max(0.75);
                let lw = box_r.w * sx;
                let lh = box_r.h * sy;
                let (rcx, rcy) = box_r.centre();
                let lens_r = Box4::new(
                    rcx - lw * 0.5 + fb.pull[0] * 0.65,
                    rcy - lh * 0.5 + fb.pull[1] * 0.65,
                    lw,
                    lh,
                );
                chrome::paint_segmented_lens(
                    window,
                    lens_r,
                    lens_r.w.min(lens_r.h) * 0.5,
                    swell,
                    fb,
                    content_alpha,
                );
            }
        };
        if let Some(search_fb) = search_fb {
            let search_box = picker_search_rect(panel_rect);
            paint_icon_lens(window, search_box, search_fb);
            let (scx, scy) = search_box.centre();
            icons::paint_elastic(
                window,
                cx,
                Icon::Search,
                Box4::new(scx - 7.5, scy - 7.5, 15.0, 15.0),
                text(0.78 + 0.22 * search_fb.hover),
                search_fb,
            );
        }
        let import_box = picker_import_rect(panel_rect);
        paint_icon_lens(window, import_box, import_fb);
        let (icx, icy) = import_box.centre();
        icons::paint_elastic(
            window,
            cx,
            Icon::Plus,
            Box4::new(icx - 8.0, icy - 8.0, 16.0, 16.0),
            text(0.78 + 0.22 * import_fb.hover),
            import_fb,
        );
        let refresh_box = picker_refresh_rect(panel_rect);
        paint_icon_lens(window, refresh_box, refresh_fb);
        let (rcx, rcy) = refresh_box.centre();
        icons::paint_elastic_rotated(
            window,
            cx,
            Icon::Refresh,
            Box4::new(rcx - 8.0, rcy - 8.0, 16.0, 16.0),
            text(0.78 + 0.22 * refresh_fb.hover),
            refresh_fb,
            picker_refresh_angle,
        );
    }
    let capacity = (((panel_rect.height as f32 - VERSION_HEADER) / VERSION_ROW).floor() as usize).min(4);
    let paint_badge = |window: &mut Window, bx: f32, cy: f32, label: &str, bg: Hsla, border: Hsla, fg: Hsla| -> f32 {
        let tw = chrome::measure(window, label, 10.5, 600.0).0;
        let bw = tw + 14.0;
        let by = cy - 9.0;
        chrome::fill_round(window, bx, by, bw, 18.0, 9.0, bg);
        chrome::stroke_round(window, bx, by, bw, 18.0, 9.0, 0.85, border);
        chrome::paint_text_vcentred(window, label, bx + 7.0, cy, 10.5, 600.0, fg);
        bw + 5.0
    };
    let list_top = top + VERSION_HEADER;
    let list_h = (capacity as f32 * VERSION_ROW).max(0.0);
    let list_bot = list_top + list_h;
    let max_scroll_px = (candidates.len().saturating_sub(capacity) as f32 * VERSION_ROW).max(0.0);
    let scroll_px = picker_scroll_px.clamp(0.0, max_scroll_px);
    window.with_content_mask(
        Some(ContentMask {
            bounds: gpui_kit::bounds(
                point(px(panel_rect.left as f32), px(list_top)),
                gpui_kit::size(px(panel_rect.width as f32), px(list_h)),
            ),
        }),
        |window| {
    for (i, entry) in candidates.iter().enumerate() {
        let y = list_top + i as f32 * VERSION_ROW - scroll_px;
        if y + VERSION_ROW < list_top - 4.0 || y > list_bot + 4.0 {
            continue;
        }
        let r = Box4::new(
            panel_rect.left as f32 + 8.0,
            y,
            panel_rect.width as f32 - 16.0,
            VERSION_ROW - 4.0,
        );
        let f = candidate_fb(i);
        if entry.selected {
            chrome::fill_round(window, r.x, r.y, r.w, r.h, 16.0, accent(0.12));
            chrome::stroke_round(window, r.x, r.y, r.w, r.h, 16.0, 1.25, accent(0.84));
        } else if f.hover > 0.01 {
            chrome::fill_round(window, r.x, r.y, r.w, r.h, 16.0, text(0.055 * f.hover));
        }
        let ry = y;
        let top_cy = ry + 16.5;
        let title_alpha = if entry.selected { 0.98 } else { 0.88 + 0.12 * f.hover };
        let sub_alpha = 0.54 + 0.18 * f.hover;
        let has_smart_btn = !entry.has_translation && !entry.smart_translation_key.is_empty();
        let check_w = if entry.selected { 22.0 } else { 0.0 };
        let match_w = if entry.match_badge.is_empty() {
            0.0
        } else {
            chrome::measure(window, &entry.match_badge, 11.5, 550.0).0 + 6.0
        };
        let top_right_reserve = check_w + match_w + 8.0;
        let bot_right_reserve = if has_smart_btn { 104.0 } else { 8.0 };
        let row_mask = ContentMask {
            bounds: gpui_kit::bounds(
                point(px(r.x + 3.0), px(r.y + 3.0)),
                size(px((r.w - 6.0).max(20.0)), px(r.h - 6.0)),
            ),
        };
        window.with_content_mask(Some(row_mask), |window| {
            let tx = x + 3.0;
            let title_max = (r.right() - top_right_reserve - tx).max(40.0);
            let title_w = chrome::measure(window, &entry.title, 13.5, 650.0).0.min(title_max);
            chrome::paint_text_fitted_vcentred(window, &entry.title, tx, top_cy, title_max, 13.5, 650.0, text(title_alpha));
            let mut bx = tx + title_w + 8.0;
            if entry.source == "custom" {
                let badge_label = if entry.id.starts_with("edited-") { "已编辑" } else { "本地" };
                bx += paint_badge(window, bx, top_cy, badge_label, accent(0.18), accent(0.45), text(0.92));
            }
            if let Some(badge) = entry.timing_badge {
                let (bg, border, fg) = if badge == "逐字" {
                    (accent(0.24), accent(0.58), text(0.96))
                } else if badge == "逐行" {
                    (text(0.12), text(0.26), text(0.86))
                } else {
                    (text(0.08), text(0.18), text(0.66))
                };
                bx += paint_badge(window, bx, top_cy, badge, bg, border, fg);
            }
            if entry.has_translation {
                let green = Hsla::from(rgb(0x30D158)).opacity((if light_panel { 0.14 } else { 0.20 }) * content_alpha);
                let green_border = Hsla::from(rgb(0x30D158)).opacity((if light_panel { 0.38 } else { 0.52 }) * content_alpha);
                let green_text = Hsla::from(rgb(if light_panel { 0x15692C } else { 0x7CE89A })).opacity(0.94 * content_alpha);
                bx += paint_badge(window, bx, top_cy, "翻译", green, green_border, green_text);
            }
            if entry.language_mismatch {
                paint_badge(window, bx, top_cy, "语种差异", text(0.06), text(0.18), text(0.56));
            }
            let sub_max_w = (r.right() - bot_right_reserve - tx - 4.0).max(40.0);
            chrome::paint_text_fitted_vcentred(window, &entry.subtitle, tx, ry + 40.0, sub_max_w, 11.0, 450.0, text(sub_alpha));
        });
        if !entry.match_badge.is_empty() {
            let mx = r.right() - 8.0 - check_w - (match_w - 6.0);
            chrome::paint_text_vcentred(window, &entry.match_badge, mx, top_cy, 11.5, 550.0, text(0.58));
        }
        if entry.selected {
            let cx_chk = r.right() - 22.0;
            let cy_chk = top_cy - 8.0;
            chrome::fill_round(window, cx_chk, cy_chk, 16.0, 16.0, 8.0, accent(0.95));
            chrome::paint_text_box_centred(window, "✓", Box4::new(cx_chk, cy_chk, 16.0, 16.0), 11.0, 700.0, Hsla::from(rgb(0xFFFFFF)).opacity(0.98 * content_alpha));
        }
        if has_smart_btn {
            let btn = picker_smart_btn_rect(r);
            let sf = smart_fb(i);
            let on = entry.smart_translation;
            let frac = smart_switch_fractions
                .iter()
                .find(|(k, _)| k == &entry.smart_translation_key)
                .map(|(_, v)| *v)
                .unwrap_or(if on { 1.0 } else { 0.0 });
            let label_alpha = if on { 0.88 } else { 0.56 + 0.20 * sf.hover };
            chrome::paint_text(window, "智能翻译", btn.x, btn.y + 3.5, 11.0, 500.0, text(label_alpha));
            let track = Box4::new(btn.right() - 34.0, btn.y + 1.5, 34.0, 19.0);
            let sw_w = (track.w * (1.0 + sf.squeeze[0])).max(22.0);
            let sw_h = (track.h * (1.0 + sf.squeeze[1])).max(14.0);
            let sw_box = Box4::new(
                track.x + (track.w - sw_w) * 0.5 + sf.pull[0],
                track.y + (track.h - sw_h) * 0.5 + sf.pull[1],
                sw_w,
                sw_h,
            );
            let sw_fb = Feedback { pull: [0.0, 0.0], squeeze: [0.0, 0.0], ..sf };
            chrome::paint_pseudo3d_shadow(window, sw_box, sw_box.h * 0.5, sf.pull, content_alpha);
            chrome::paint_switch_with_accent(
                window,
                sw_box.x,
                sw_box.y,
                sw_box.w,
                sw_box.h,
                on,
                frac,
                sw_fb,
                accent_hex,
                content_alpha,
            );
            chrome::paint_pseudo3d_tilt_sheen(window, sw_box, sw_box.h * 0.5, sf.pull, content_alpha);
        }
    }
        },
    );
    if capacity > 0 && candidates.len() > capacity {
        let track_x = panel_rect.left as f32 + panel_rect.width as f32 - 7.0;
        let track_y = top + VERSION_HEADER + 4.0;
        let track_h = (capacity as f32 * VERSION_ROW - 12.0).max(16.0);
        let thumb_h = ((capacity as f32 / candidates.len() as f32) * track_h).clamp(20.0, track_h);
        let frac = if max_scroll_px > 0.5 {
            (scroll_px / max_scroll_px).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let thumb_y = track_y + (track_h - thumb_h) * frac;
        chrome::fill_round(window, track_x, thumb_y, 2.4, thumb_h, 1.2, text(0.26));
    }
    if capacity == 0 && !candidates.is_empty() {
        chrome::paint_text(window, "当前空间不足，请调大窗口或切换模式", x, top + VERSION_HEADER + 5.0, 11.0, 500.0, text(0.55));
    }
    if candidates.is_empty() {
        let idle = track_title.trim().is_empty() || track_title == "未在播放";
        if show_lyrics_actions && !idle {
            let row_y = top + VERSION_HEADER + 6.0;
            let row_h = 34.0_f32;
            chrome::paint_text_vcentred(
                window,
                "本地歌词扫描目录",
                x,
                row_y + row_h * 0.5,
                12.5,
                500.0,
                text(0.82),
            );
            let btn = picker_offline_folder_btn_rect(panel_rect);
            chrome::fill_round(window, btn.x, btn.y, btn.w, btn.h, btn.h * 0.5, text(0.09));
            chrome::stroke_round(window, btn.x, btn.y, btn.w, btn.h, btn.h * 0.5, 0.9, text(0.22));
            let lbl = "选择目录";
            let (lw, _) = chrome::measure(window, lbl, 11.5, 550.0);
            chrome::paint_text_vcentred(
                window,
                lbl,
                btn.x + (btn.w - lw) * 0.5,
                btn.centre().1,
                11.5,
                550.0,
                text(0.90),
            );
        } else {
            let empty_msg = if idle { "未在播放" } else { "暂无匹配歌词" };
            chrome::paint_text(window, empty_msg, x, top + VERSION_HEADER + 12.0, 12.0, 500.0, text(0.55));
        }
    }
}


#[allow(clippy::too_many_arguments)]
pub(in crate::player) fn paint_manual_search_panel_contents(
    window: &mut Window,
    cx: &App,
    panel_rect: GlassRect,
    query_text: &str,
    caret_char: usize,
    selection: Option<(usize, usize)>,
    focused: bool,
    searching: bool,
    submitted: bool,
    candidates: &[PickerEntry],
    scroll_px: f32,
    accent_hex: u32,
    light_panel: bool,
    content_alpha: f32,
    back_fb: Feedback,
    submit_fb: Feedback,
    candidate_fb: impl Fn(usize) -> Feedback,
) {
    let text = |alpha: f32| chrome::text(alpha * content_alpha);
    let accent = |alpha: f32| chrome::accent_rgb(accent_hex, alpha * content_alpha);
    let top = panel_rect.top as f32;
    let back_box = manual_search_back_rect(panel_rect);
    let back_swell = (back_fb.press * 0.95 + back_fb.hover * 0.30).clamp(0.0, 1.15);
    if back_swell > 0.01 {
        chrome::paint_segmented_lens(
            window,
            back_box,
            back_box.w.min(back_box.h) * 0.5,
            back_swell,
            back_fb,
            content_alpha,
        );
    }
    let (bcx, bcy) = back_box.centre();
    icons::paint_elastic(
        window,
        cx,
        Icon::ArrowLeft,
        Box4::new(bcx - 8.0, bcy - 8.0, 16.0, 16.0),
        text(0.80 + 0.20 * back_fb.hover),
        back_fb,
    );
    chrome::paint_text(
        window,
        "手动搜索歌词",
        back_box.right() + 6.0,
        top + 12.0,
        13.5,
        650.0,
        text(0.95),
    );
    if searching {
        let lbl = "搜索中…";
        let lw = chrome::measure(window, lbl, 11.0, 500.0).0;
        chrome::paint_text(
            window,
            lbl,
            panel_rect.left as f32 + panel_rect.width as f32 - lw - 14.0,
            top + 14.0,
            11.0,
            500.0,
            text(0.58),
        );
    }

    let input_box = manual_search_input_rect(panel_rect);
    chrome::paint_glass_input_selectable(
        window,
        input_box,
        "输入歌名 歌手名 或 歌名 专辑名",
        query_text,
        false,
        focused,
        focused,
        caret_char,
        selection,
        accent_hex,
        content_alpha,
    );
    let submit_box = manual_search_submit_rect(panel_rect);
    let submit_bg = if submit_fb.press > 0.01 {
        accent(0.75)
    } else {
        accent(0.86 + 0.12 * submit_fb.hover)
    };
    chrome::fill_round(
        window,
        submit_box.x,
        submit_box.y,
        submit_box.w,
        submit_box.h,
        submit_box.h * 0.5,
        submit_bg,
    );
    chrome::paint_text_box_centred(
        window,
        "搜索",
        submit_box,
        12.0,
        600.0,
        Hsla::from(rgb(0xFFFFFF)).opacity(0.98 * content_alpha),
    );

    let list_top = top + MANUAL_SEARCH_HEADER;
    let capacity = (((panel_rect.height as f32 - MANUAL_SEARCH_HEADER) / VERSION_ROW).floor() as usize).clamp(1, 5);
    let list_h = (capacity as f32 * VERSION_ROW).max(0.0);
    let list_bot = list_top + list_h;
    let max_scroll_px = (candidates.len().saturating_sub(capacity) as f32 * VERSION_ROW).max(0.0);
    let scroll_px = scroll_px.clamp(0.0, max_scroll_px);
    let x = panel_rect.left as f32 + 14.0;
    let paint_badge = |window: &mut Window, bx: f32, cy: f32, label: &str, bg: Hsla, border: Hsla, fg: Hsla| -> f32 {
        let tw = chrome::measure(window, label, 10.0, 600.0).0;
        let bw = tw + 12.0;
        let by = cy - 8.5;
        chrome::fill_round(window, bx, by, bw, 17.0, 8.5, bg);
        chrome::stroke_round(window, bx, by, bw, 17.0, 8.5, 0.85, border);
        chrome::paint_text_vcentred(window, label, bx + 6.0, cy, 10.0, 600.0, fg);
        bw + 4.0
    };

    window.with_content_mask(
        Some(ContentMask {
            bounds: gpui_kit::bounds(
                point(px(panel_rect.left as f32), px(list_top)),
                gpui_kit::size(px(panel_rect.width as f32), px(list_h)),
            ),
        }),
        |window| {
            for (i, entry) in candidates.iter().enumerate() {
                let y = list_top + i as f32 * VERSION_ROW - scroll_px;
                if y + VERSION_ROW < list_top - 4.0 || y > list_bot + 4.0 {
                    continue;
                }
                let r = Box4::new(
                    panel_rect.left as f32 + 8.0,
                    y,
                    panel_rect.width as f32 - 16.0,
                    VERSION_ROW - 4.0,
                );
                let f = candidate_fb(i);
                if entry.selected {
                    chrome::fill_round(window, r.x, r.y, r.w, r.h, 16.0, accent(0.12));
                    chrome::stroke_round(window, r.x, r.y, r.w, r.h, 16.0, 1.25, accent(0.84));
                } else if f.hover > 0.01 {
                    chrome::fill_round(window, r.x, r.y, r.w, r.h, 16.0, text(0.055 * f.hover));
                }
                let top_cy = y + 17.5;
                let tx = x + 2.0;
                let src_w = if entry.match_badge.is_empty() {
                    0.0
                } else {
                    chrome::measure(window, &entry.match_badge, 10.5, 550.0).0 + 12.0
                };
                let title_max = (r.right() - src_w - 10.0 - tx).max(40.0);
                chrome::paint_text_fitted_vcentred(
                    window,
                    &entry.title,
                    tx,
                    top_cy,
                    title_max,
                    13.0,
                    650.0,
                    text(if entry.selected { 0.98 } else { 0.90 + 0.10 * f.hover }),
                );
                if !entry.match_badge.is_empty() {
                    let sx = r.right() - 8.0 - (src_w - 6.0);
                    chrome::paint_text_vcentred(
                        window,
                        &entry.match_badge,
                        sx,
                        top_cy,
                        10.5,
                        550.0,
                        text(0.58),
                    );
                }
                let mut bx = tx;
                if let Some(badge) = entry.timing_badge {
                    let (bg, border, fg) = if badge == "逐字" {
                        (accent(0.24), accent(0.58), text(0.96))
                    } else {
                        (text(0.12), text(0.26), text(0.86))
                    };
                    bx += paint_badge(window, bx, y + 42.0, badge, bg, border, fg);
                }
                if entry.has_translation {
                    let green = Hsla::from(rgb(0x30D158)).opacity((if light_panel { 0.14 } else { 0.20 }) * content_alpha);
                    let green_border = Hsla::from(rgb(0x30D158)).opacity((if light_panel { 0.38 } else { 0.52 }) * content_alpha);
                    let green_text = Hsla::from(rgb(if light_panel { 0x15692C } else { 0x7CE89A })).opacity(0.94 * content_alpha);
                    bx += paint_badge(window, bx, y + 42.0, "翻译", green, green_border, green_text);
                }
                let sub_max_w = (r.right() - 10.0 - bx).max(40.0);
                chrome::paint_text_fitted_vcentred(
                    window,
                    &entry.subtitle,
                    bx,
                    y + 42.0,
                    sub_max_w,
                    11.0,
                    450.0,
                    text(0.58 + 0.16 * f.hover),
                );
            }
        },
    );
    if candidates.len() > capacity {
        let track_x = panel_rect.left as f32 + panel_rect.width as f32 - 7.0;
        let track_y = list_top + 4.0;
        let track_h = (capacity as f32 * VERSION_ROW - 12.0).max(16.0);
        let thumb_h = ((capacity as f32 / candidates.len() as f32) * track_h).clamp(20.0, track_h);
        let frac = if max_scroll_px > 0.5 {
            (scroll_px / max_scroll_px).clamp(0.0, 1.0)
        } else {
            0.0
        };
        let thumb_y = track_y + (track_h - thumb_h) * frac;
        chrome::fill_round(window, track_x, thumb_y, 2.4, thumb_h, 1.2, text(0.26));
    }
    if candidates.is_empty() {
        let msg = if searching {
            "正在全词源搜索…"
        } else if submitted {
            "未找到相关结果，试试换个关键词"
        } else {
            "直接点「搜索」查找当前歌曲，或点输入框清空重输"
        };
        chrome::paint_text(window, msg, x, list_top + 14.0, 11.5, 500.0, text(0.55));
    }
}

pub(in crate::player) fn offset_label(ms: i64) -> String {
    if ms > 0 {
        format!("+{ms}ms")
    } else {
        format!("{ms}ms")
    }
}

pub(in crate::player::view) fn any_lyric_source_enabled(config: &serde_json::Value) -> bool {
    config
        .pointer("/lyrics/enabledSources")
        .and_then(serde_json::Value::as_object)
        .is_none_or(|sources| sources.values().any(|v| v.as_bool().unwrap_or(true)))
}
