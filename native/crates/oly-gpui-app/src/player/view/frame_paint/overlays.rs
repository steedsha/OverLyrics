//! Floating glass panels, slider lens, window contour, tooltip, toast, and FPS badge.

use super::panels::paint_volume_pill_panel_contents;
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
    overlay_theme: oly_ui::theme::ThemeMode,
    feedback: impl Fn(Hot) -> Feedback,
) {
    let m = &plan.metrics;
    for panel in &plan.panels {
        let eff_theme = if panel.kind == PanelKind::Settings {
            panel_theme
        } else {
            overlay_theme
        };
        let eff_light = if panel.kind == PanelKind::Settings {
            panel_theme == oly_ui::theme::ThemeMode::Light
        } else {
            light_panel
        };
        chrome::with_theme_mode(eff_theme, || {
            let panel_box = Box4::new(
                panel.rect.left as f32,
                panel.rect.top as f32,
                panel.rect.width as f32,
                panel.rect.height as f32,
            );
            let bounds = gpui::Bounds {
                origin: point(px(panel_box.x), px(panel_box.y)),
                size: gpui::size(px(panel_box.w), px(panel_box.h)),
            };
            let role = if panel.kind == PanelKind::Settings {
                oly_ui::glass::GlassRole::Modal
            } else {
                oly_ui::glass::GlassRole::Popover
            };
            if plan.settings_only && panel.kind == PanelKind::Settings {
                if let Some(dda) = plan.dda_backdrop {
                    window.paint_custom_surface_rounded(
                        gpui::Bounds {
                            origin: point(px(0.0), px(0.0)),
                            size: gpui::size(px(m.win_w), px(m.win_h)),
                        },
                        px(panel_radius),
                        dda,
                    );
                }
            }
            if let Some(glass) = panel.glass {
                if plan.settings_only && panel.kind == PanelKind::Settings {
                    window.paint_custom_surface_with_scene(bounds, glass.surface, glass.snapshot, glass.hook);
                } else if matches!(
                    panel.kind,
                    PanelKind::More
                        | PanelKind::MoreTools
                        | PanelKind::Volume
                        | PanelKind::Picker
                        | PanelKind::Settings
                ) {
                    crate::player::ui_v2::paint_overlay_glass(window, panel_box, glass);
                } else {
                    window.paint_custom_surface_with_scene(bounds, glass.surface, glass.snapshot, glass.hook);
                }
            } else if plan.settings_only && panel.kind == PanelKind::Settings {
                crate::player::ui_v2::paint_dwm_surface(window, panel_box, panel_radius, role, eff_theme, panel.surface_alpha);
            } else {
                let card_radius = if matches!(panel.kind, PanelKind::More | PanelKind::MoreTools) {
                    panel_box.h * 0.5
                } else if panel.kind == PanelKind::Picker {
                    plan.compact_search
                        .map(|cs| cs.radius)
                        .unwrap_or_else(|| {
                            crate::player::ui_v2::popover_radius_for_height(
                                panel_box.h,
                                crate::player::ui_v2::MAIN_POPOVER_RADIUS,
                            )
                        })
                } else if panel.kind == PanelKind::Volume {
                    crate::player::ui_v2::popover_radius_for_height(
                        panel_box.h,
                        crate::player::ui_v2::MAIN_POPOVER_RADIUS,
                    )
                } else {
                    panel_radius
                };
                crate::player::ui_v2::paint_embedded_dwm_card(window, panel_box, card_radius, role, eff_theme, panel.surface_alpha);
            }
            if panel.glass.is_none()
                && matches!(panel.kind, PanelKind::More | PanelKind::MoreTools)
            {
                chrome::stroke_round(
                    window,
                    panel_box.x,
                    panel_box.y,
                    panel_box.w,
                    panel_box.h,
                    panel_box.h * 0.5,
                    0.85,
                    chrome::text(0.14 * panel.surface_alpha),
                );
            }
            let _ = panel.content_alpha;
            match panel.kind {
                PanelKind::Thumb
                | PanelKind::SliderLens
                | PanelKind::ButtonLens
                | PanelKind::SegmentedLens
                | PanelKind::TabLens
                | PanelKind::Dropdown
                | PanelKind::Island
                | PanelKind::ModeBar
                | PanelKind::CoverBar => {}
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
                PanelKind::More | PanelKind::MoreTools => {
                    if let Some(dock) = &plan.more_dock {
                        use crate::player::ui_v2::more_menu::{
                            paint_more_dock, paint_more_dock_tools, MoreDockPaintProps,
                            MoreDockTarget,
                        };
                        let props = MoreDockPaintProps {
                            layout: dock,
                            expand: plan.more_dock_expand,
                            content_alpha: panel.content_alpha,
                            accent_hex: plan.display.accent_hex,
                            light_panel: eff_light,
                            sync_offset_ms: plan.sync_offset_ms,
                            sync_label: &plan.sync_label,
                            sync_enabled: plan.sync_enabled,
                            candidates,
                            media_pinned: plan.more_dock_media_active,
                            manual_search_open: plan.manual_search_open,
                            refresh_angle: plan.picker_refresh_angle,
                        };
                        let fb = |target: MoreDockTarget| match target {
                            MoreDockTarget::Close => feedback(Hot::MoreDockClose),
                            MoreDockTarget::Back => feedback(Hot::MoreDockBack),
                            MoreDockTarget::RootItem(id) => feedback(Hot::MoreDockItem(id)),
                            MoreDockTarget::SyncMinus => feedback(Hot::SyncMinus),
                            MoreDockTarget::SyncPlus => feedback(Hot::SyncPlus),
                            MoreDockTarget::SyncReset => feedback(Hot::SyncReset),
                            MoreDockTarget::Candidate(i) => feedback(Hot::Candidate(i)),
                            MoreDockTarget::ScrollPrev => feedback(Hot::MoreDockScrollPrev),
                            MoreDockTarget::ScrollNext => feedback(Hot::MoreDockScrollNext),
                            MoreDockTarget::AiTranslate => feedback(Hot::DockAiTranslate),
                            MoreDockTarget::Search => feedback(Hot::PickerSearchOpen),
                            MoreDockTarget::Import => feedback(Hot::PickerImport),
                            MoreDockTarget::Refresh => feedback(Hot::PickerRefresh),
                            MoreDockTarget::PickFolder => feedback(Hot::PickerPickFolder),
                        };
                        if let Some((hot, lens_panel, lens_box, _)) = &plan.button_lens {
                            let in_this_panel = panel_box.contains(lens_box.centre().0, lens_box.centre().1)
                                && matches!(
                                    hot,
                                    Hot::MoreDockClose
                                        | Hot::MoreDockBack
                                        | Hot::MoreDockItem(_)
                                        | Hot::Candidate(_)
                                        | Hot::SyncMinus
                                        | Hot::SyncPlus
                                        | Hot::SyncReset
                                        | Hot::MoreDockScrollPrev
                                        | Hot::MoreDockScrollNext
                                        | Hot::DockAiTranslate
                                        | Hot::PickerPickFolder
                                        | Hot::PickerSearchOpen
                                        | Hot::PickerImport
                                        | Hot::PickerRefresh
                                );
                            if in_this_panel {
                                if let Some(g) = lens_panel.glass {
                                    window.paint_custom_surface_with_scene(
                                        gpui::Bounds {
                                            origin: point(
                                                px(lens_panel.rect.left as f32),
                                                px(lens_panel.rect.top as f32),
                                            ),
                                            size: gpui::size(
                                                px(lens_panel.rect.width as f32),
                                                px(lens_panel.rect.height as f32),
                                            ),
                                        },
                                        g.surface,
                                        g.snapshot,
                                        g.hook,
                                    );
                                }
                            }
                        }
                        if panel.kind == PanelKind::More {
                            paint_more_dock(window, cx, &props, fb);
                        } else {
                            paint_more_dock_tools(window, cx, &props, fb);
                        }
                    }
                }
                PanelKind::Volume => {
                    paint_volume_pill_panel_contents(
                        window,
                        cx,
                        panel.rect,
                        volume_value,
                        plan.volume_enabled,
                        plan.status.as_str(),
                        plan.volume_label,
                        plan.display.accent_hex,
                        eff_light,
                        feedback(Hot::VolumeTrack),
                        panel.content_alpha,
                    );
                }
                PanelKind::Picker => {
                    if let Some(cs) = plan.compact_search {
                        crate::player::ui_v2::more_menu::paint_compact_search_panel(
                            window,
                            cx,
                            cs,
                            plan.manual_search_text.as_str(),
                            plan.manual_search_caret,
                            plan.manual_search_selection,
                            plan.manual_search_focused,
                            plan.manual_search_searching,
                            plan.manual_search_submitted,
                            &plan.manual_search_candidates,
                            plan.manual_search_scroll_px,
                            plan.display.accent_hex,
                            eff_light,
                            panel.content_alpha,
                            feedback(Hot::ManualSearchSubmit),
                            |i| feedback(Hot::ManualSearchCandidate(i)),
                        );
                    }
                }
            }
        });
    }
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
                gpui::Bounds {
                    origin: point(px(lens.rect.left as f32), px(lens.rect.top as f32)),
                    size: gpui::size(px(lens.rect.width as f32), px(lens.rect.height as f32)),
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
                let bottom_margin = if plan.wallpaper_mode {
                    76.0
                } else if matches!(plan.mode, Mode::Mini | Mode::Lyrics) {
                    14.0
                } else {
                    26.0
                };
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
        chrome::fill_round(window, px_x, py_y, pw, ph, ph * 0.5, Hsla::from(rgb(0x1C1C1F)).opacity(0.76));
        chrome::stroke_round(window, px_x, py_y, pw, ph, ph * 0.5, 1.0, Hsla::from(rgb(0xFFFFFF)).opacity(0.16));
        let cy = py_y + ph * 0.5;
        let dot_x = px_x + 9.0;
        chrome::fill_round(window, dot_x, cy - dot_sz * 0.5, dot_sz, dot_sz, dot_sz * 0.5, Hsla::from(rgb(dot_rgb)).opacity(0.95));
        let num_x = dot_x + dot_sz + 6.0;
        chrome::paint_text_vcentred(window, &num_str, num_x, cy, 11.0, 650.0, Hsla::from(rgb(0xFFFFFF)).opacity(0.95));
        chrome::paint_text_vcentred(window, "FPS", num_x + num_w + 3.5, cy + 0.5, 9.5, 500.0, Hsla::from(rgb(0xFFFFFF)).opacity(0.55));
    }
}
