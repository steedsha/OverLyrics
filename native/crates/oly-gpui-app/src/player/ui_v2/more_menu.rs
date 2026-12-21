//! Redrawn main-window More Menu (`PanelKind::More`) aligned with `oly-ui-lab`.
//!
//! Uses `oly-ui` `FigmaGlassSpec` surface (composited by caller with `paint_overlay_glass`),
//! `paint_segmented_*` for the 4-mode bar, `paint_menu_row` for uniform hover/chevron rows,
//! and `paint_stepper` for the lyric sync offset row. Zero `panel_elastic` wobble.

use gpui_kit::{point, px, size, App, BorderStyle, Bounds, Corners, CustomSurfaceHandle, Edges, Hsla, PaintHook, Window, bounds, quad, rgb};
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
    Tile(u8),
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
    pub has_tiles: bool,
    pub desktop_active: bool,
    pub wallpaper_active: bool,
    pub show_cover_row: bool,
    pub show_wallpaper_row: bool,
    pub show_media_row: bool,
    pub sync_label: &'a str,
    pub sync_enabled: bool,
    pub lyrics_summary: &'a str,
    pub cover_summary: &'a str,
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
    let spread = if r.w > 24.0 {
        props.mode_well_rect.w / (r.w - 16.0)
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

    // 2. Control Center Quick Tiles ("桌面歌词" | "壁纸模式") in Bento mode
    if props.has_tiles {
        let light = chrome::is_light_theme();
        let clear = chrome::is_clear_glass();
        let tiles = [
            (0u8, input::MORE_DESKTOP_LABEL, Icon::DesktopLyrics, props.desktop_active),
            (1u8, input::MORE_WALLPAPER_LABEL, Icon::Wallpaper, props.wallpaper_active),
        ];
        for (idx, label, icon, active) in tiles {
            let tb = input::more_tile_rect(r, idx);
            let tf = feedback(MoreMenuTarget::Tile(idx));
            let press = tf.press.max(0.0);
            let scale = 1.0 - 0.025 * press + 0.008 * tf.hover;
            let tw = tb.w * scale;
            let th = tb.h * scale;
            let tx = tb.x + (tb.w - tw) * 0.5 + tf.pull[0] * 0.25;
            let ty = tb.y + (tb.h - th) * 0.5 + tf.pull[1] * 0.25;
            let tile_r = 16.0_f32;
            let bg = if active {
                chrome::accent_rgb(props.accent_hex, (0.24 + 0.08 * tf.hover) * alpha)
            } else if clear {
                Hsla::from(rgb(0xFF_FF_FF)).opacity((0.08 + 0.09 * tf.hover + 0.04 * press) * alpha)
            } else if light {
                Hsla::from(rgb(0x14_1A_26)).opacity((0.068 + 0.052 * tf.hover + 0.03 * press) * alpha)
            } else {
                Hsla::from(rgb(0xFF_FF_FF)).opacity((0.065 + 0.055 * tf.hover + 0.03 * press) * alpha)
            };
            let border = if active {
                chrome::accent_rgb(props.accent_hex, (0.48 + 0.14 * tf.hover) * alpha)
            } else if clear {
                Hsla::from(rgb(0xFF_FF_FF)).opacity((0.20 + 0.14 * tf.hover) * alpha)
            } else if light {
                Hsla::from(rgb(0x14_1A_26)).opacity((0.11 + 0.07 * tf.hover) * alpha)
            } else {
                Hsla::from(rgb(0xFF_FF_FF)).opacity((0.10 + 0.08 * tf.hover) * alpha)
            };
            window.paint_quad(quad(
                bounds(point(px(tx), px(ty)), size(px(tw), px(th))),
                Corners::all(px(tile_r)),
                bg,
                Edges::all(px(0.85)),
                border,
                BorderStyle::Solid,
            ));
            let icon_col = if active {
                chrome::accent_rgb(props.accent_hex, 0.96 * alpha)
            } else {
                chrome::text((0.72 + 0.22 * tf.hover) * alpha)
            };
            icons::paint(window, cx, icon, Box4::new(tx + 12.0, ty + 10.0, 16.0, 16.0), icon_col);
            let dot_col = if active {
                chrome::accent_rgb(props.accent_hex, 0.96 * alpha)
            } else {
                chrome::text(0.20 * alpha)
            };
            chrome::fill_round(window, tx + tw - 17.0, ty + 14.0, 6.0, 6.0, 3.0, dot_col);
            chrome::paint_text(
                window,
                label,
                tx + 12.0,
                ty + th - 21.0,
                12.0,
                if active { 620.0 } else { 540.0 },
                chrome::text((if active { 0.98 } else { 0.88 + 0.10 * tf.hover }) * alpha),
            );
        }
    }

    // 3. Concentric menu rows using oly-ui's unified `paint_menu_row`
    let mut rows: Vec<(&str, Icon, &str)> = vec![
        (input::MORE_LABELS[0], Icon::Sync, ""),
        (input::MORE_LABELS[1], Icon::List, props.lyrics_summary),
    ];
    if props.show_cover_row {
        rows.push((input::MORE_LABELS[2], Icon::MotionCover, props.cover_summary));
    }
    if !props.has_tiles {
        rows.push((input::MORE_DESKTOP_LABEL, Icon::DesktopLyrics, ""));
        if props.show_wallpaper_row {
            rows.push((input::MORE_WALLPAPER_LABEL, Icon::Wallpaper, ""));
        }
    }
    if props.show_media_row {
        rows.push((input::MORE_MEDIA_LABEL, Icon::Play, ""));
    }
    rows.push((input::MORE_LABELS[3], Icon::Settings, ""));

    let row_count = rows.len();
    for (i, (label, icon, summary)) in rows.into_iter().enumerate() {
        let b = input::more_row_rect(r, i as u8, row_count, props.has_tiles);
        let f = feedback(MoreMenuTarget::Row(i as u8));

        // Indented hairline divider above the Settings row (and above first row in compact mode)
        if (!props.has_tiles && i == 0) || (i > 0 && i == row_count - 1) {
            let inset = if i == row_count - 1 { 16.0 } else { 14.0 };
            chrome::fill_round(
                window,
                r.x + inset,
                b.y - 4.0,
                (r.w - inset * 2.0).max(20.0),
                0.75,
                0.35,
                chrome::text(0.09 * alpha),
            );
        }

        let is_sync_row = i == 0;
        let row_radius = (b.h * 0.45).min(16.0);
        let style = MenuRowStyle {
            radius: row_radius,
            font_size: 12.0,
            icon_size: 15.0,
            icon_inset: 10.0,
            label_inset: 33.0,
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

        if !summary.is_empty() {
            let max_w = (b.w - 118.0).max(24.0);
            let sw = chrome::measure(window, summary, 11.0, 500.0).0.min(max_w);
            chrome::paint_text_fitted_vcentred(
                window,
                summary,
                b.right() - 22.0 - sw,
                b.centre().1,
                max_w,
                11.0,
                500.0,
                chrome::text((if chrome::is_light_theme() { 0.62 } else { 0.46 } + 0.14 * f.hover) * alpha),
            );
        }

        if is_sync_row {
            let minus_b = input::more_sync_rect(r, false, row_count, props.has_tiles);
            let plus_b = input::more_sync_rect(r, true, row_count, props.has_tiles);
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
