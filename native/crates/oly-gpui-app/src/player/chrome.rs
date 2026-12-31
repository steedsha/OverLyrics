//! Generic chrome primitives are re-exported from `oly-ui`; player-specific helpers live here.

use gpui::*;

pub use oly_ui::chrome::*;

/// Default transparent cover placeholder: rounded outline + centered music-note icon only.
pub fn cover_blank(
    window: &mut Window,
    cx: &App,
    r: super::model::Box4,
    radius: f32,
    alpha: f32,
    draw_border: bool,
) {
    cover_blank_ex(window, cx, r, radius, alpha, draw_border, 0.36, 0.0);
}

/// Cover placeholder with explicit icon scale ratio and vertical center offset (used by
/// `Mode::Album` idle so the note sits cleanly above the "未在播放" caption).
#[allow(clippy::too_many_arguments)]
pub fn cover_blank_ex(
    window: &mut Window,
    cx: &App,
    r: super::model::Box4,
    radius: f32,
    alpha: f32,
    draw_border: bool,
    icon_ratio: f32,
    offset_y: f32,
) {
    let a = alpha.clamp(0.0, 1.0);
    if a <= 0.005 {
        return;
    }
    let light = is_light_theme();
    let (top_fill, bot_fill, sheen, border, note) = if light {
        (
            Hsla::from(rgb(0x14_18_1F)).opacity(0.075 * a),
            Hsla::from(rgb(0x14_18_1F)).opacity(0.035 * a),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.22 * a),
            themed_border(0.18 * a),
            Hsla::from(rgb(0x1C_1E_22)).opacity(0.46 * a),
        )
    } else {
        (
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.105 * a),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.045 * a),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.14 * a),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.18 * a),
            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.56 * a),
        )
    };
    window.paint_quad(quad(
        bounds(point(px(r.x), px(r.y)), size(px(r.w), px(r.h))),
        Corners::all(px(radius)),
        linear_gradient(
            180.0,
            linear_color_stop(top_fill, 0.0),
            linear_color_stop(bot_fill, 1.0),
        ),
        Edges::all(px(if draw_border { 1.0 } else { 0.0 })),
        if draw_border { border } else { transparent_black() },
        BorderStyle::Solid,
    ));
    if r.w > 8.0 && r.h > 8.0 {
        window.paint_quad(quad(
            bounds(
                point(px(r.x + 1.0), px(r.y + 1.0)),
                size(px((r.w - 2.0).max(0.0)), px((r.h - 2.0).max(0.0))),
            ),
            Corners::all(px((radius - 1.0).max(0.0))),
            linear_gradient(
                180.0,
                linear_color_stop(sheen, 0.0),
                linear_color_stop(Hsla::from(rgb(0xFF_FF_FF)).opacity(0.0), 0.38),
            ),
            Edges::default(),
            Hsla::default(),
            BorderStyle::Solid,
        ));
    }
    let icon_sz = (r.w.min(r.h) * icon_ratio).clamp(16.0, 96.0);
    let (cx_r, cy_r) = r.centre();
    let cy_eff = cy_r + offset_y;
    super::icons::paint(
        window,
        cx,
        super::icons::Icon::MusicNote,
        super::model::Box4::new(cx_r - icon_sz * 0.5, cy_eff - icon_sz * 0.5, icon_sz, icon_sz),
        note,
    );
}

pub(crate) const IDLE_PLACEHOLDER_DEFAULT: &str = "未在播放";

/// Returns a seasonal greeting for major Chinese solar & lunar holidays (2025–2035),
/// or `None` on regular days.
pub(crate) fn holiday_greeting_for(year: u16, month: u16, day: u16) -> Option<&'static str> {
    // 2025–2035 lunar festival Gregorian dates: (year, eve, spring, lantern, dragon_boat, mid_autumn).
    const LUNAR_DATES: &[(u16, (u16, u16), (u16, u16), (u16, u16), (u16, u16), (u16, u16))] = &[
        (2025, (1, 28), (1, 29), (2, 12), (5, 31), (10, 6)),
        (2026, (2, 16), (2, 17), (3, 3), (6, 19), (9, 25)),
        (2027, (2, 5), (2, 6), (2, 20), (6, 9), (9, 15)),
        (2028, (1, 25), (1, 26), (2, 9), (5, 28), (10, 3)),
        (2029, (2, 12), (2, 13), (2, 27), (6, 16), (9, 22)),
        (2030, (2, 2), (2, 3), (2, 17), (6, 5), (9, 12)),
        (2031, (1, 22), (1, 23), (2, 6), (6, 24), (10, 1)),
        (2032, (2, 10), (2, 11), (2, 25), (6, 12), (9, 19)),
        (2033, (1, 30), (1, 31), (2, 14), (6, 1), (9, 8)),
        (2034, (2, 18), (2, 19), (3, 5), (6, 20), (9, 27)),
        (2035, (2, 7), (2, 8), (2, 22), (6, 10), (9, 16)),
    ];
    let md = (month, day);
    let lunar = LUNAR_DATES.iter().find(|entry| entry.0 == year).and_then(
        |&(_, eve, spring, lantern, dragon_boat, mid_autumn)| {
            if md == eve {
                Some("除夕快乐")
            } else if md == spring {
                Some("新春快乐")
            } else if md == lantern {
                Some("元宵快乐")
            } else if md == dragon_boat {
                Some("端午安康")
            } else if md == mid_autumn {
                Some("中秋快乐")
            } else {
                None
            }
        },
    );
    let solar = match md {
        (1, 1) => Some("新年快乐"),
        (5, 1) => Some("劳动节快乐"),
        (10, 1) => Some("国庆快乐"),
        (12, 25) => Some("圣诞快乐"),
        _ => None,
    };
    match (lunar, solar) {
        (Some("中秋快乐"), Some("国庆快乐")) => Some("中秋国庆快乐"),
        (Some(l), _) => Some(l),
        (None, Some(s)) => Some(s),
        (None, None) => None,
    }
}

/// Returns the local calendar `(year, month, day)`.
#[cfg(target_os = "windows")]
fn local_ymd() -> Option<(u16, u16, u16)> {
    #[repr(C)]
    struct SystemTime {
        year: u16,
        month: u16,
        day_of_week: u16,
        day: u16,
        hour: u16,
        minute: u16,
        second: u16,
        milliseconds: u16,
    }
    unsafe extern "system" {
        fn GetLocalTime(lp_system_time: *mut SystemTime);
    }
    let mut st = SystemTime {
        year: 0,
        month: 0,
        day_of_week: 0,
        day: 0,
        hour: 0,
        minute: 0,
        second: 0,
        milliseconds: 0,
    };
    unsafe { GetLocalTime(&mut st) };
    Some((st.year, st.month, st.day))
}

#[cfg(not(target_os = "windows"))]
fn local_ymd() -> Option<(u16, u16, u16)> {
    None
}

/// Idle title/notice shown when no track is playing (holiday greeting on festival days).
pub(crate) fn idle_placeholder_text() -> &'static str {
    local_ymd()
        .and_then(|(y, m, d)| holiday_greeting_for(y, m, d))
        .unwrap_or(IDLE_PLACEHOLDER_DEFAULT)
}

/// True when `title` is empty, `"未在播放"`, or any built-in holiday idle placeholder.
pub(crate) fn is_idle_placeholder(title: &str) -> bool {
    matches!(
        title.trim(),
        "" | "未在播放"
            | "新年快乐"
            | "劳动节快乐"
            | "国庆快乐"
            | "圣诞快乐"
            | "除夕快乐"
            | "新春快乐"
            | "元宵快乐"
            | "端午安康"
            | "中秋快乐"
            | "中秋国庆快乐"
    )
}

#[cfg(test)]
mod tests {
    use super::{holiday_greeting_for, is_idle_placeholder};

    #[test]
    fn holiday_greetings_cover_solar_lunar_and_overlap() {
        assert_eq!(holiday_greeting_for(2027, 1, 1), Some("新年快乐"));
        assert_eq!(holiday_greeting_for(2026, 5, 1), Some("劳动节快乐"));
        assert_eq!(holiday_greeting_for(2026, 10, 1), Some("国庆快乐"));
        assert_eq!(holiday_greeting_for(2026, 12, 25), Some("圣诞快乐"));
        assert_eq!(holiday_greeting_for(2026, 2, 16), Some("除夕快乐"));
        assert_eq!(holiday_greeting_for(2026, 2, 17), Some("新春快乐"));
        assert_eq!(holiday_greeting_for(2026, 3, 3), Some("元宵快乐"));
        assert_eq!(holiday_greeting_for(2026, 6, 19), Some("端午安康"));
        assert_eq!(holiday_greeting_for(2026, 9, 25), Some("中秋快乐"));
        assert_eq!(holiday_greeting_for(2031, 10, 1), Some("中秋国庆快乐"));
        // Excluded optional holidays & regular days stay None.
        assert_eq!(holiday_greeting_for(2026, 2, 14), None);
        assert_eq!(holiday_greeting_for(2026, 12, 31), None);
        assert_eq!(holiday_greeting_for(2026, 8, 19), None);
        assert!(is_idle_placeholder("未在播放"));
        assert!(is_idle_placeholder("新年快乐"));
        assert!(!is_idle_placeholder("晴天"));
    }
}
