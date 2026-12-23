//! Floating glass panels, slider lens, window contour, tooltip, toast, and FPS badge.

use super::panels::{
    paint_lyrics_picker_contents, paint_manual_search_panel_contents,
    paint_volume_pill_panel_contents,
};
use super::super::*;

#[allow(clippy::too_many_arguments)]
pub(super) fn paint_panels(
    window: &mut Window,
    cx: &mut App,
    plan: &Plan,
    candidates: &[PickerEntry],
    volume_value: f64,
    panel_radius: f32,
    light_panel: bool,
    panel_theme: oly_ui::theme::ThemeMode,
    feedback: impl Fn(Hot) -> Feedback,
) {
    let m = &plan.metrics;
    chrome::with_theme_mode(panel_theme, || {
        for panel in &plan.panels {
            let panel_box = Box4::new(
                panel.rect.left as f32,
                panel.rect.top as f32,
                panel.rect.width as f32,
                panel.rect.height as f32,
            );
            let bounds = gpui_kit::Bounds {
                origin: point(px(panel_box.x), px(panel_box.y)),
                size: gpui_kit::size(px(panel_box.w), px(panel_box.h)),
            };
            let role = if panel.kind == PanelKind::Settings {
                oly_ui::glass::GlassRole::Modal
            } else {
                oly_ui::glass::GlassRole::Popover
            };
            if plan.settings_only && panel.kind == PanelKind::Settings {
                if let Some(dda) = plan.dda_backdrop {
                    window.paint_custom_surface_rounded(
                        gpui_kit::Bounds {
                            origin: point(px(0.0), px(0.0)),
                            size: gpui_kit::size(px(m.win_w), px(m.win_h)),
                        },
                        px(8.0),
                        dda,
                    );
                }
            }
            if let Some(glass) = panel.glass {
                if plan.settings_only && panel.kind == PanelKind::Settings {
                    window.paint_custom_surface_with_scene(bounds, glass.surface, glass.snapshot, glass.hook);
                } else if matches!(panel.kind, PanelKind::More | PanelKind::Volume | PanelKind::Picker | PanelKind::Settings) {
                    crate::player::ui_v2::paint_overlay_glass(window, panel_box, glass);
                } else {
                    window.paint_custom_surface_with_scene(bounds, glass.surface, glass.snapshot, glass.hook);
                }
            } else if plan.settings_only && panel.kind == PanelKind::Settings {
                crate::player::ui_v2::paint_dwm_surface(window, panel_box, 8.0, role, panel_theme, panel.surface_alpha);
            } else {
                let card_radius = if matches!(panel.kind, PanelKind::More | PanelKind::Volume | PanelKind::Picker) {
                    (panel_box.h * 0.45).min(24.0)
                } else {
                    panel_radius
                };
                crate::player::ui_v2::paint_embedded_dwm_card(window, panel_box, card_radius, role, panel_theme, panel.surface_alpha);
            }
            let text = |alpha: f32| chrome::text(alpha * panel.content_alpha);
            match panel.kind {
                PanelKind::Thumb
                | PanelKind::SliderLens
                | PanelKind::ButtonLens
                | PanelKind::SegmentedLens
                | PanelKind::TabLens
                | PanelKind::Dropdown
                | PanelKind::Island => {}
                PanelKind::Settings => {
                    if let Some(s) = &plan.settings_paint {
                        settings::paint(
                            window,
                            cx,
                            s,
                            panel.content_alpha,
                            |i| feedback(Hot::SettingSlider(i)),
                            |i| feedback(Hot::SettingChoice(i)),
                            |i| feedback(Hot::SettingsPage(i)),
                            |i| feedback(Hot::DropdownOption(i)),
                            feedback(Hot::SettingsClose),
                            [feedback(Hot::ModalCancel), feedback(Hot::ModalSave)],
                        );
                    }
                }
                PanelKind::More => {
                    use crate::player::ui_v2::more_menu::{
                        paint_more_menu, ModeLensGlass, MoreMenuProps, MoreMenuTarget,
                    };
                    let props = MoreMenuProps {
                        rect: panel_box,
                        content_alpha: panel.content_alpha,
                        accent_hex: plan.display.accent_hex,
                        mode_well_rect: plan.mode_well_rect,
                        mode_lens_rect: plan.mode_lens_rect,
                        mode_swell: plan.mode_swell,
                        active_mode: plan.active_mode,
                        mode_lens_glass: plan.mode_lens_glass.as_ref().and_then(|p| {
                            let g = p.glass?;
                            Some(ModeLensGlass {
                                rect: p.rect,
                                surface: g.surface,
                                snapshot: g.snapshot,
                                hook: g.hook,
                            })
                        }),
                        has_tiles: plan.more_has_tiles,
                        desktop_active: plan.desktop_lyrics_active,
                        wallpaper_active: plan.wallpaper_mode,
                        show_cover_row: plan.show_cover_row,
                        show_wallpaper_row: plan.show_wallpaper_row,
                        show_media_row: plan.show_media_row,
                        sync_label: &plan.sync_label,
                        sync_enabled: plan.sync_enabled,
                        lyrics_summary: &plan.more_lyrics_summary,
                        cover_summary: &plan.more_cover_summary,
                    };
                    paint_more_menu(window, cx, &props, |target| match target {
                        MoreMenuTarget::Mode(i) => feedback(Hot::MenuMode(i)),
                        MoreMenuTarget::Tile(i) => feedback(Hot::MoreTile(i)),
                        MoreMenuTarget::Row(i) => feedback(Hot::MoreRow(i)),
                        MoreMenuTarget::SyncMinus => feedback(Hot::SyncMinus),
                        MoreMenuTarget::SyncPlus => feedback(Hot::SyncPlus),
                    });
                }
                PanelKind::Volume => {
                    paint_volume_pill_panel_contents(
                        window,
                        cx,
                        panel.rect,
                        volume_value,
                        plan.volume_enabled,
                        plan.status.as_str(),
                        plan.volume_label.as_str(),
                        plan.display.accent_hex,
                        light_panel,
                        feedback(Hot::VolumeTrack),
                        panel.content_alpha,
                    );
                }
                PanelKind::Picker => {
                    let picker_title = match plan.picker_kind {
                        PickerKind::Media => "媒体",
                        PickerKind::Cover => "封面状态",
                        PickerKind::Lyrics => "歌词版本",
                    };
                    if plan.picker_kind == PickerKind::Cover {
                        let cover_rows = [
                            ("显示封面", Icon::CoverArt, plan.display.show_cover, plan.cover_switch_fractions[0]),
                            ("动态封面", Icon::MotionCover, plan.display.motion_cover, plan.cover_switch_fractions[1]),
                            ("融合封面", Icon::FusionCover, plan.display.cover_layout != model::CoverLayout::Classic, plan.cover_switch_fractions[2]),
                        ];
                        for (idx, (label, icon, on, frac)) in cover_rows.into_iter().enumerate() {
                            let r = cover_switch_row_rect(
                                panel.rect.left as f32,
                                panel.rect.top as f32,
                                panel.rect.width as f32,
                                idx as u8,
                            );
                            let f = feedback(Hot::CoverSwitch(idx as u8));
                            if f.hover > 0.01 {
                                chrome::fill_round(window, r.x, r.y, r.w, r.h, 16.0, text(0.055 * f.hover));
                            }
                            icons::paint(
                                window,
                                cx,
                                icon,
                                Box4::new(r.x + 8.0, r.y + (r.h - 16.0) * 0.5, 16.0, 16.0),
                                text(if on { 0.78 + 0.16 * f.hover } else { 0.50 + 0.24 * f.hover }),
                            );
                            chrome::paint_text_vcentred(
                                window,
                                label,
                                r.x + 32.0,
                                r.centre().1,
                                12.5,
                                500.0,
                                text(if on { 0.94 } else { 0.78 + 0.14 * f.hover }),
                            );
                            let track = cover_switch_track_rect(r);
                            let sw_w = (track.w * (1.0 + f.squeeze[0])).max(22.0);
                            let sw_h = (track.h * (1.0 + f.squeeze[1])).max(14.0);
                            let sw_box = Box4::new(
                                track.x + (track.w - sw_w) * 0.5 + f.pull[0],
                                track.y + (track.h - sw_h) * 0.5 + f.pull[1],
                                sw_w,
                                sw_h,
                            );
                            let sw_fb = Feedback { pull: [0.0, 0.0], squeeze: [0.0, 0.0], ..f };
                            chrome::paint_pseudo3d_shadow(window, sw_box, sw_box.h * 0.5, f.pull, panel.content_alpha);
                            chrome::paint_switch_with_accent(
                                window,
                                sw_box.x,
                                sw_box.y,
                                sw_box.w,
                                sw_box.h,
                                on,
                                frac,
                                sw_fb,
                                plan.display.accent_hex,
                                panel.content_alpha,
                            );
                            chrome::paint_pseudo3d_tilt_sheen(window, sw_box, sw_box.h * 0.5, f.pull, panel.content_alpha);
                        }
                    } else if plan.picker_kind == PickerKind::Lyrics && plan.manual_search_open {
                        paint_manual_search_panel_contents(
                            window,
                            cx,
                            panel.rect,
                            plan.manual_search_text.as_str(),
                            plan.manual_search_caret,
                            plan.manual_search_selection,
                            plan.manual_search_focused,
                            plan.manual_search_searching,
                            plan.manual_search_submitted,
                            &plan.manual_search_candidates,
                            plan.manual_search_scroll_px,
                            plan.display.accent_hex,
                            light_panel,
                            panel.content_alpha,
                            feedback(Hot::ManualSearchBack),
                            feedback(Hot::ManualSearchSubmit),
                            |i| feedback(Hot::ManualSearchCandidate(i)),
                        );
                    } else {
                        paint_lyrics_picker_contents(
                            window,
                            cx,
                            panel.rect,
                            picker_title,
                            plan.picker_kind == PickerKind::Lyrics,
                            candidates,
                            plan.picker_scroll_px,
                            &plan.smart_switch_fractions,
                            plan.picker_refresh_angle,
                            plan.display.accent_hex,
                            light_panel,
                            panel.content_alpha,
                            plan.track_title.as_str(),
                            Some(feedback(Hot::PickerSearchOpen)),
                            feedback(Hot::PickerImport),
                            feedback(Hot::PickerRefresh),
                            |i| feedback(Hot::Candidate(i)),
                            |i| feedback(Hot::SmartTranslation(i)),
                        );
                    }
                }
            }
        }
    });
}

pub(super) fn paint_overlays_and_hud(
    window: &mut Window,
    plan: &Plan,
    win_radius: f32,
    panel_theme: oly_ui::theme::ThemeMode,
) {
    let m = &plan.metrics;
    if let Some(lens) = &plan.slider_lens {
        if let Some(g) = lens.glass {
            window.paint_custom_surface_with_scene(
                gpui_kit::Bounds {
                    origin: point(px(lens.rect.left as f32), px(lens.rect.top as f32)),
                    size: gpui_kit::size(px(lens.rect.width as f32), px(lens.rect.height as f32)),
                },
                g.surface,
                g.snapshot,
                g.hook,
            );
        }
    }
    if !plan.settings_only && !plan.fullscreen && win_radius > 0.5 && plan.dda_window_glass.is_none() {
        chrome::stroke_round(window, 0.0, 0.0, m.win_w.max(1.0), m.win_h.max(1.0), win_radius, 1.0, chrome::text(0.14));
    }

    if plan.tooltip.is_some() || plan.toast.is_some() {
        chrome::with_theme_mode(panel_theme, || {
            let win_bounds = Box4::new(0.0, 0.0, m.win_w, m.win_h);
            if let Some((ref tip, anchor, ta)) = plan.tooltip {
                chrome::paint_tooltip_pill(window, anchor, win_bounds, tip, ta);
            }
            if let Some((ref msg, ta)) = plan.toast {
                let bottom_margin = if matches!(plan.mode, Mode::Mini | Mode::Lyrics) { 14.0 } else { 26.0 };
                chrome::paint_toast_pill_in(window, win_bounds, bottom_margin, msg, plan.display.accent_hex, ta);
            }
        });
    }

    if let Some(fps_val) = plan.fps_value {
        let num_str = format!("{fps_val}");
        let (num_w, _) = chrome::measure(window, &num_str, 11.0, 650.0);
        let (unit_w, _) = chrome::measure(window, "FPS", 9.5, 500.0);
        let dot_sz = 5.5_f32;
        let pw = (10.0 + dot_sz + 6.0 + num_w + 4.0 + unit_w + 10.0).max(66.0);
        let ph = 22.0_f32;
        let px_x = (m.win_w - pw - 12.0).max(8.0);
        let py_y = if matches!(plan.mode, Mode::Window | Mode::Album) { 42.0 } else { 10.0 };
        let dot_rgb = if fps_val >= 50 {
            0x34C759
        } else if fps_val >= 30 {
            0xFF9F0A
        } else {
            0xFF453A
        };
        chrome::fill_round(window, px_x, py_y, pw, ph, ph * 0.5, Hsla::from(rgb(0x14161A)).opacity(0.62));
        chrome::stroke_round(window, px_x, py_y, pw, ph, ph * 0.5, 1.0, Hsla::from(rgb(0xFFFFFF)).opacity(0.16));
        let cy = py_y + ph * 0.5;
        let dot_x = px_x + 9.0;
        chrome::fill_round(window, dot_x, cy - dot_sz * 0.5, dot_sz, dot_sz, dot_sz * 0.5, Hsla::from(rgb(dot_rgb)).opacity(0.95));
        let num_x = dot_x + dot_sz + 6.0;
        chrome::paint_text_vcentred(window, &num_str, num_x, cy, 11.0, 650.0, Hsla::from(rgb(0xFFFFFF)).opacity(0.95));
        chrome::paint_text_vcentred(window, "FPS", num_x + num_w + 3.5, cy + 0.5, 9.5, 500.0, Hsla::from(rgb(0xFFFFFF)).opacity(0.55));
    }
}
