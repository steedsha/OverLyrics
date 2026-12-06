//! Redrawn main-window More Menu (`PanelKind::More`) aligned with `oly-ui-lab`.
//!
//! Uses `oly-ui` `FigmaGlassSpec` surface (composited by caller with `paint_overlay_glass`),
//! `paint_segmented_*` for the 4-mode bar, `paint_menu_row` for uniform hover/chevron rows,
//! and `paint_stepper` for the lyric sync offset row. Zero `panel_elastic` wobble.

use gpui_kit::{point, px, size, App, Bounds, CustomSurfaceHandle, PaintHook, Window};
use oly_ui::chrome::{self, MenuRowStyle, MenuRowTrailing};
use oly_ui::geometry::Box4;
use oly_ui::glass_pass::Rect as GlassRect;
use oly_ui::interaction::Feedback;

use crate::player::icons::{self, Icon};
use crate::player::input;

#[derive(Clone, Copy)]
pub struct ModeLensGlass {
    pub rect: GlassRect,
    pub surface: CustomSurfaceHandle,
    pub snapshot: CustomSurfaceHandle,
    pub hook: PaintHook,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MoreMenuTarget {
    Mode(u8),
    Row(u8),
    SyncMinus,
    SyncPlus,
}

pub struct MoreMenuProps<'a> {
    pub rect: Box4,
    pub content_alpha: f32,
    pub accent_hex: u32,
    pub mode_well_rect: Box4,
    pub mode_lens_rect: Box4,
    pub mode_swell: f32,
    pub active_mode: u8,
    pub mode_lens_glass: Option<ModeLensGlass>,
    pub show_cover_row: bool,
    pub show_wallpaper_row: bool,
    pub show_media_row: bool,
    pub sync_label: &'a str,
    pub sync_enabled: bool,
}

/// Paints the main-window More Menu contents inside `props.rect`.
pub fn paint_more_menu(
    window: &mut Window,
    cx: &App,
    props: &MoreMenuProps<'_>,
    mut feedback: impl FnMut(MoreMenuTarget) -> Feedback,
) {
    let r = props.rect;
    let alpha = props.content_alpha.clamp(0.0, 1.0);
    if alpha <= 0.01 {
        return;
    }

    // 1. Top 4-mode segmented selector ("迷你 / 歌词 / 窗口 / 全屏")
    let swell = props.mode_swell.max(0.0);
    chrome::paint_segmented_well(
        window,
        props.mode_well_rect,
        props.mode_well_rect.h * 0.5,
        alpha,
    );

    let active_fb = feedback(MoreMenuTarget::Mode(props.active_mode));
    let lens_box = Box4::new(
        props.mode_lens_rect.x + active_fb.pull[0] * 0.35,
        props.mode_lens_rect.y + active_fb.pull[1] * 0.25,
        props.mode_lens_rect.w,
        props.mode_lens_rect.h,
    );
    let lens_radius = lens_box.h * 0.5;
    let (rest_alpha, _) = chrome::segmented_crossfade(swell);
    chrome::paint_segmented_rest_pill(
        window,
        lens_box,
        lens_radius,
        props.accent_hex,
        rest_alpha,
        alpha,
    );

    let mode_font_sz = 12.0 * (1.0 + 0.08 * swell);
    let base_track_cx = r.x + r.w * 0.5;
    let spread = if r.w > 20.0 {
        props.mode_well_rect.w / (r.w - 12.0)
    } else {
        1.0
    };
    let scaled_mode_slot = |i: u8| {
        let b_base = input::mode_rect(r, i);
        let cx_slot = base_track_cx + (b_base.centre().0 - base_track_cx) * spread;
        Box4::new(cx_slot - b_base.w * 0.5, b_base.y, b_base.w, b_base.h)
    };

    for i in 0..4u8 {
        let b = scaled_mode_slot(i);
        let selected = i == props.active_mode;
        let mf = feedback(MoreMenuTarget::Mode(i));
        if !selected && (mf.hover > 0.01 || mf.press > 0.01) && swell < 0.1 {
            chrome::control_surface_alpha(window, b, mf, false, alpha * 0.45);
        }
        chrome::paint_text_box_centred(
            window,
            input::MODE_LABELS[i as usize],
            b,
            mode_font_sz,
            if selected { 650.0 } else { 520.0 },
            if selected {
                chrome::segmented_active_text_blended(props.accent_hex, rest_alpha, 0.96 * alpha)
            } else {
                chrome::text((0.66 + 0.22 * mf.hover) * alpha)
            },
        );
    }

    if swell > 0.005 {
        if let Some(lens_glass) = props.mode_lens_glass {
            window.paint_custom_surface_with_scene(
                Bounds {
                    origin: point(
                        px(lens_glass.rect.left as f32),
                        px(lens_glass.rect.top as f32),
                    ),
                    size: size(
                        px(lens_glass.rect.width as f32),
                        px(lens_glass.rect.height as f32),
                    ),
                },
                lens_glass.surface,
                lens_glass.snapshot,
                lens_glass.hook,
            );
        } else {
            chrome::paint_segmented_lens(window, lens_box, lens_radius, swell, active_fb, alpha);
        }
    }

    // 2. Menu rows using oly-ui's unified `paint_menu_row`
    let mut rows: Vec<(&str, Icon)> = vec![
        (input::MORE_LABELS[0], Icon::Sync),
        (input::MORE_LABELS[1], Icon::List),
    ];
    if props.show_cover_row {
        rows.push((input::MORE_LABELS[2], Icon::MotionCover));
    }
    rows.push((input::MORE_DESKTOP_LABEL, Icon::DesktopLyrics));
    if props.show_wallpaper_row {
        rows.push((input::MORE_WALLPAPER_LABEL, Icon::Wallpaper));
    }
    if props.show_media_row {
        rows.push((input::MORE_MEDIA_LABEL, Icon::Play));
    }
    rows.push((input::MORE_LABELS[3], Icon::Settings));

    let row_count = rows.len();
    for (i, (label, icon)) in rows.into_iter().enumerate() {
        let b = input::row_rect_count(r, i as u8, row_count);
        let f = feedback(MoreMenuTarget::Row(i as u8));

        // Hairline dividers before first row and before Settings row
        if i == 0 || i == row_count - 1 {
            chrome::fill_round(
                window,
                r.x + 12.0,
                b.y - 2.5,
                (r.w - 24.0).max(20.0),
                0.75,
                0.35,
                chrome::text(0.10 * alpha),
            );
        }

        let is_sync_row = i == 0;
        let style = MenuRowStyle {
            radius: 11.0,
            font_size: 12.0,
            icon_size: 15.0,
            icon_inset: 9.0,
            label_inset: 32.0,
            interactive: !is_sync_row,
            selected: false,
            danger: false,
            trailing: if is_sync_row {
                MenuRowTrailing::None
            } else {
                MenuRowTrailing::Chevron
            },
        };
        chrome::paint_menu_row(
            window,
            b,
            label,
            f,
            props.accent_hex,
            alpha,
            style,
            |window, icon_rect, col| {
                icons::paint(window, cx, icon, icon_rect, col);
            },
        );

        if is_sync_row {
            let minus_b = input::sync_rect_count(r, false, row_count);
            let plus_b = input::sync_rect_count(r, true, row_count);
            chrome::paint_stepper(
                window,
                minus_b,
                plus_b,
                feedback(MoreMenuTarget::SyncMinus),
                feedback(MoreMenuTarget::SyncPlus),
                props.sync_label,
                props.sync_enabled,
                alpha,
            );
        }
    }
}
