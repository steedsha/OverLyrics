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
        } else {
            accent(if light_panel { 0.90 } else { 0.88 })
        };
        chrome::fill_round(window, track_x, track_y, fill_w, pill_h, pill_r, fill_col);
    }
    chrome::stroke_round(window, track_x, track_y, track_w, pill_h, pill_r, 0.85, well_rim);

    let on_fill_col = chrome::accent_contrast_text(accent_hex, 0.96 * content_alpha);
    let icon_on_fill = volume_enabled && f > 0.005;
    let icon_col = if icon_on_fill {
        on_fill_col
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
        on_fill_col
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
    let hint = if volume_enabled { "" } else { "不可调节" };
    let hint_w = if hint.is_empty() {
        0.0
    } else {
        chrome::measure(window, hint, 10.5, 450.0).0
    };
    let label_max = (width - 28.0 - if hint_w > 0.0 { hint_w + 8.0 } else { 0.0 }).max(40.0);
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
    if !hint.is_empty() {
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
}

pub(in crate::player::view) fn any_lyric_source_enabled(config: &serde_json::Value) -> bool {
    config
        .pointer("/lyrics/enabledSources")
        .and_then(serde_json::Value::as_object)
        .is_none_or(|sources| sources.values().any(|v| v.as_bool().unwrap_or(true)))
}
