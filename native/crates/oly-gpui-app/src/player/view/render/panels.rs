//! Embedded popover and settings panel layout, glass surface setup, and hit registration.

use super::*;

pub(super) struct PanelFrameState {
    pub(super) panels: Vec<PlanPanel>,
    pub(super) settings_paint: Option<settings::Presentation>,
    pub(super) picker_candidates: Vec<PickerEntry>,
    pub(super) manual_search_entries: Vec<PickerEntry>,
    pub(super) more_dock: Option<crate::player::ui_v2::more_menu::MoreDockLayout>,
    pub(super) compact_search: Option<crate::player::ui_v2::more_menu::CompactSearchLayout>,
    pub(super) active_mode_u8: Option<u8>,
    pub(super) translation_pending: bool,
}

impl PlayerView {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn build_frame_panels(
        &mut self,
        m: &model::Metrics,
        chrome: &Chrome,
        island_plan: Option<(Box4, f32)>,
        render_mode: Mode,
        render_fullscreen: bool,
        overlay_uses_gpu_glass: bool,
        now: f64,
        dt: f64,
        scale: f32,
        hot: &mut Vec<(Hot, Box4)>,
        window: &mut Window,
    ) -> PanelFrameState {
        let (more_open, volume_open) = self.open_panels();
        if !self.tool.panels().more_open {
            self.picker_open = false;
            self.picker_locked = false;
            self.cover_hover_enter_ms = None;
            self.more_dock_page = crate::player::ui_v2::more_menu::MoreDockPage::Root;
            self.more_dock_scroll_x.set_position(0.0);
            self.more_dock_scroll_x.set_target_position(0.0);
            self.more_dock_max_scroll_x = 0.0;
            self.close_manual_search_page();
        }
        let picker_open = self.tool.panels().more_open
            && self.more_open_sub()
            && self.manual_search.open
            && self.picker_kind == PickerKind::Lyrics;
        if more_open || picker_open {
            self.panel_motion[1] = PanelMotion::default();
        }
        if volume_open {
            self.panel_motion[0] = PanelMotion::default();
            self.panel_motion[2] = PanelMotion::default();
        }
        self.panel_motion[0].step(more_open, dt);
        self.panel_motion[1].step(volume_open, dt);
        self.panel_motion[2].step(picker_open, dt);
        self.panel_motion[3].step(self.settings.open, dt);
        self.more_dock_expand = model::step_opacity(
            self.more_dock_expand,
            if more_open { 1.0 } else { 0.0 },
            dt,
            if more_open { 210.0 } else { 170.0 },
            false,
        );
        if !more_open && self.more_dock_expand <= 0.01 {
            self.more_dock_width_spring.set_position(0.0);
            self.more_dock_width_spring.set_target_position(0.0);
            self.more_dock_rect = None;
            self.more_dock_strip_rect = None;
            self.more_dock_strip_drag = None;
        }
        if let Some(grab) = self.dropdown_scroll_drag {
            if !oly_ui::win32_window::is_left_mouse_down() {
                self.dropdown_scroll_drag = None;
            } else if let Some((lx, ly)) = oly_ui::win32_window::cursor_in_window_logical(window) {
                self.cursor = Some((lx, ly));
                if let Some(panel_r) = self.panel_bounds.last().copied() {
                    if let Some(d) = self.settings.dropdown_layout(panel_r) {
                        if let Some((track, thumb, _)) = d.scrollbar_rects() {
                            let travel = (track.h - thumb.h).max(1.0);
                            let frac = ((ly - grab - track.y) / travel).clamp(0.0, 1.0);
                            self.settings.set_choice_scroll(frac * d.max_scroll, d.max_scroll);
                        }
                    }
                }
            }
        }
        let d_press_target = if self.dropdown_scroll_drag.is_some() { 1.0_f32 } else { 0.0 };
        let d_press_step = (dt as f32 / 110.0).clamp(0.0, 1.0);
        self.dropdown_scroll_press +=
            (d_press_target - self.dropdown_scroll_press) * (1.0 - (1.0 - d_press_step).powi(2));
        if (d_press_target - self.dropdown_scroll_press).abs() < 0.005 {
            self.dropdown_scroll_press = d_press_target;
        }
        let refresh_searching = self.picker_refresh_active
            || self.live.as_ref().is_some_and(|l| l.status == "正在搜索歌词…");
        let lyrics_dock_visible = self.more_dock_expand > 0.01
            && self.more_dock_page == crate::player::ui_v2::more_menu::MoreDockPage::Lyrics;
        crate::player::ui_v2::more_menu::step_refresh_spinner(
            refresh_searching,
            picker_open || lyrics_dock_visible,
            dt,
            &mut self.picker_refresh_spinning,
            &mut self.picker_refresh_angle,
        );
        let translation_pending =
            self.translation_motion.step(self.display.show_translation, false, dt);

        log::trace!(
            "panels more={more_open} volume={volume_open} picker={picker_open} glass={}/{}/{}",
            self.glass.more.is_some(),
            self.glass.volume.is_some(),
            self.glass.picker.is_some()
        );

        let mut panels: Vec<PlanPanel> = Vec::new();
        let panel_radius = if self.settings_host.is_some() {
            crate::player::ui_v2::settings_corner_radius(self.display.corner_radius)
        } else {
            self.display.corner_radius.clamp(12.0, 24.0)
        };
        let viewport = (m.win_w as f64, m.win_h as f64);
        let active_mode_u8: Option<u8> = match render_mode {
            Mode::Mini => Some(0),
            Mode::Lyrics => Some(1),
            Mode::Window => Some(2),
            Mode::Album => None,
        };
        let _ = render_fullscreen;
        if self.picker_open && self.picker_kind == PickerKind::Cover {
            self.picker_open = false;
        }
        let show_media = self.has_multiple_media_sessions();
        if !show_media
            && self.more_dock_page == crate::player::ui_v2::more_menu::MoreDockPage::Media
        {
            self.more_dock_page = crate::player::ui_v2::more_menu::MoreDockPage::Root;
            self.picker_kind = PickerKind::Lyrics;
        }
        let dock_visible = self.more_dock_expand > 0.01 && chrome.more.w > 0.0 && chrome.more.h > 0.0;
        let picker_candidates = if dock_visible {
            if self.more_dock_page == crate::player::ui_v2::more_menu::MoreDockPage::Media {
                self.candidates_for(PickerKind::Media)
            } else {
                self.candidates_for(PickerKind::Lyrics)
            }
        } else {
            Vec::new()
        };
        let has_track = self.live.as_ref().is_some_and(|l| l.model.packet.is_some())
            || self.doc.is_some();
        let mut more_anchor_rect: Option<GlassRect> = None;
        let mut more_dock: Option<crate::player::ui_v2::more_menu::MoreDockLayout> = None;
        let mut compact_search: Option<crate::player::ui_v2::more_menu::CompactSearchLayout> = None;
        let dock_show_ai = self.more_dock_page
            == crate::player::ui_v2::more_menu::MoreDockPage::Lyrics
            && picker_candidates
                .iter()
                .find(|c| c.selected)
                .is_some_and(|c| !c.has_translation && !c.smart_translation_key.is_empty());
        let more_dock_anchor = if let Some((ir, _)) = island_plan {
            Box4::new(chrome.more.x, ir.y, chrome.more.w, ir.h)
        } else {
            chrome.more
        };
        if dock_visible {
            use crate::player::ui_v2::more_menu::{compute_more_dock_layout, MoreDockPage};
            let target_layout = compute_more_dock_layout(
                self.more_dock_page,
                more_dock_anchor,
                m.win_w,
                m.win_h,
                self.more_dock_expand,
                None,
                show_media,
                picker_candidates.len(),
                has_track,
                dock_show_ai,
                self.manual_search.open,
                self.more_dock_scroll_x.position() as f32,
            );
            if self.more_dock_width_spring.position() <= 1.0 {
                self.more_dock_width_spring
                    .set_position(target_layout.full_width as f64);
                self.more_dock_width_spring
                    .set_target_position(target_layout.full_width as f64);
            } else {
                self.more_dock_width_spring
                    .set_target_position(target_layout.full_width as f64);
                self.more_dock_width_spring.update(dt / 1000.0);
            }
            let clamped_scroll_t = (self.more_dock_scroll_x.target() as f32)
                .clamp(0.0, target_layout.max_scroll_x);
            self.more_dock_scroll_x
                .set_target_position(clamped_scroll_t as f64);
            self.more_dock_scroll_x.update(dt / 1000.0);
            let scroll_x = (self.more_dock_scroll_x.position() as f32)
                .clamp(0.0, target_layout.max_scroll_x);
            let layout = compute_more_dock_layout(
                self.more_dock_page,
                more_dock_anchor,
                m.win_w,
                m.win_h,
                self.more_dock_expand,
                Some(self.more_dock_width_spring.position() as f32),
                show_media,
                picker_candidates.len(),
                has_track,
                dock_show_ai,
                self.manual_search.open,
                scroll_x,
            );
            self.more_dock_max_scroll_x = layout.max_scroll_x;
            self.more_dock_rect = Some(layout.bar);
            self.more_dock_strip_rect =
                matches!(layout.page, MoreDockPage::Lyrics | MoreDockPage::Media)
                    .then_some(layout.strip_clip);
            let rect = GlassRect {
                left: layout.bar.x as f64,
                top: layout.bar.y as f64,
                width: layout.bar.w as f64,
                height: layout.bar.h as f64,
            };
            more_anchor_rect = Some(rect);
            let surface_alpha = (self.more_dock_expand * 1.65).clamp(0.0, 1.0);
            let content_alpha = ((self.more_dock_expand - 0.14) / 0.86).clamp(0.0, 1.0);
            let more_radius = layout.bar.h * 0.5;
            let more_glass = if overlay_uses_gpu_glass {
                crate::player::ui_v2::ensure_overlay_glass_bucketed(
                    &mut self.glass.more,
                    window,
                    layout.bar.w,
                    layout.bar.h,
                    layout.full_width.max(layout.bar.w),
                    layout.bar.h.max(62.0),
                    more_radius,
                    scale,
                    oly_ui::glass::GlassRole::Popover,
                    self.display.theme_mode.overlay_mode().to_ui(),
                    surface_alpha,
                )
            } else {
                if let Some(mut old) = self.glass.more.take() {
                    old.destroy(window);
                }
                None
            };
            if !overlay_uses_gpu_glass || more_glass.is_some() {
                panels.push(PlanPanel {
                    content_alpha,
                    surface_alpha,
                    kind: PanelKind::More,
                    rect,
                    glass: more_glass,
                });
            }
            if let Some(tb) = layout.tools_bar {
                let tb_rect = GlassRect {
                    left: tb.x as f64,
                    top: tb.y as f64,
                    width: tb.w as f64,
                    height: tb.h as f64,
                };
                let tools_glass = if overlay_uses_gpu_glass {
                    crate::player::ui_v2::ensure_overlay_glass_bucketed(
                        &mut self.glass.more_tools,
                        window,
                        tb.w,
                        tb.h,
                        tb.w,
                        tb.h,
                        tb.h * 0.5,
                        scale,
                        oly_ui::glass::GlassRole::Popover,
                        self.display.theme_mode.overlay_mode().to_ui(),
                        surface_alpha,
                    )
                } else {
                    if let Some(mut old) = self.glass.more_tools.take() {
                        old.destroy(window);
                    }
                    None
                };
                if !overlay_uses_gpu_glass || tools_glass.is_some() {
                    panels.push(PlanPanel {
                        content_alpha,
                        surface_alpha,
                        kind: PanelKind::MoreTools,
                        rect: tb_rect,
                        glass: tools_glass,
                    });
                }
            }
            if more_open && self.more_dock_expand > 0.45 {
                if layout.page == MoreDockPage::Root {
                    hot.push((Hot::MoreDockClose, layout.close_or_back));
                    for &(id, r) in &layout.root_items {
                        if id == 0 && !self.sync.enabled() {
                            continue;
                        }
                        hot.push((Hot::MoreDockItem(id), r));
                    }
                } else {
                    hot.push((Hot::MoreDockBack, layout.close_or_back));
                    match layout.page {
                        MoreDockPage::Sync => {
                            if self.sync.enabled() {
                                hot.push((Hot::SyncMinus, layout.sync_minus));
                                hot.push((Hot::SyncPlus, layout.sync_plus));
                                if self.sync.offset_ms() != 0 {
                                    hot.push((Hot::SyncReset, layout.sync_value));
                                }
                            }
                        }
                        MoreDockPage::Lyrics | MoreDockPage::Media => {
                            let clip = layout.strip_clip;
                            for (i, &r) in layout.strip_items.iter().enumerate() {
                                let x0 = r.x.max(clip.x);
                                let x1 = r.right().min(clip.right());
                                if x1 - x0 >= 8.0 {
                                    hot.push((
                                        Hot::Candidate(i),
                                        Box4::new(x0, r.y, x1 - x0, r.h),
                                    ));
                                }
                            }
                            if layout.can_scroll_prev {
                                if let Some(pb) = layout.scroll_prev_btn {
                                    hot.push((Hot::MoreDockScrollPrev, pb));
                                }
                            }
                            if layout.can_scroll_next {
                                if let Some(nb) = layout.scroll_next_btn {
                                    hot.push((Hot::MoreDockScrollNext, nb));
                                }
                            }
                            if let Some(fb) = layout.empty_folder_btn {
                                hot.push((Hot::PickerPickFolder, fb));
                            }
                            if let Some(ab) = layout.ai_btn {
                                hot.push((Hot::DockAiTranslate, ab));
                            }
                            if let Some(sb) = layout.search_btn {
                                hot.push((Hot::PickerSearchOpen, sb));
                            }
                            if let Some(ib) = layout.import_btn {
                                hot.push((Hot::PickerImport, ib));
                            }
                            if let Some(rb) = layout.refresh_btn {
                                hot.push((Hot::PickerRefresh, rb));
                            }
                        }
                        MoreDockPage::Root => {}
                    }
                }
            }
            more_dock = Some(layout);
        }
        if self.panel_motion[1].visible() {
            let size = (264.0, 72.0);
            // When anchored to the top no-cover island (or near the top edge), drop the volume
            // popover cleanly below the island instead of forcing `Side::Above` and clamping onto it.
            let (vol_anchor, vol_side) = if let Some((ir, _)) = island_plan {
                (
                    GlassRect {
                        left: chrome.volume.x as f64,
                        top: ir.y as f64,
                        width: chrome.volume.w as f64,
                        height: ir.h as f64,
                    },
                    Some(Side::Below),
                )
            } else {
                let fits_above = (chrome.volume.y as f64) - 8.0 - size.1 >= 8.0;
                (
                    GlassRect {
                        left: chrome.volume.x as f64,
                        top: chrome.volume.y as f64,
                        width: chrome.volume.w as f64,
                        height: chrome.volume.h as f64,
                    },
                    Some(if fits_above { Side::Above } else { Side::Below }),
                )
            };
            let (mut rect, side) = place_popover(vol_anchor, size, viewport, vol_side);
            let presentation = &self.panel_motion[1];
            rect.top +=
                (if side == Side::Above { 1.0 } else { -1.0 }) * presentation.offset() as f64;
            let content_alpha = presentation.content_alpha();
            let surface_alpha = presentation.surface_alpha();
            let vol_radius = crate::player::ui_v2::popover_radius_for_height(
                size.1 as f32,
                crate::player::ui_v2::MAIN_POPOVER_RADIUS,
            );
            let vol_glass = if overlay_uses_gpu_glass {
                crate::player::ui_v2::ensure_overlay_glass(
                    &mut self.glass.volume,
                    window,
                    size.0 as f32,
                    size.1 as f32,
                    vol_radius,
                    scale,
                    oly_ui::glass::GlassRole::Popover,
                    self.display.theme_mode.overlay_mode().to_ui(),
                    surface_alpha,
                )
            } else {
                if let Some(mut old) = self.glass.volume.take() {
                    old.destroy(window);
                }
                None
            };
            if !overlay_uses_gpu_glass || vol_glass.is_some() {
                panels.push(PlanPanel {
                    content_alpha,
                    surface_alpha,
                    kind: PanelKind::Volume,
                    rect,
                    glass: vol_glass,
                });
                if volume_open {
                    hot.push((
                        Hot::VolumeTrack,
                        Box4::new(
                            rect.left as f32 + 10.0,
                            rect.top as f32 + 8.0,
                            rect.width as f32 - 20.0,
                            34.0,
                        ),
                    ));
                }
            }
        }
        let manual_search_entries = if self.panel_motion[2].visible() {
            self.manual_search_entries()
        } else {
            Vec::new()
        };
        if self.panel_motion[2].visible() {
            use crate::player::ui_v2::more_menu::{
                compute_compact_search_layout, COMPACT_SEARCH_ROW_H,
            };
            let presentation = &self.panel_motion[2];
            let content_alpha = presentation.content_alpha();
            let surface_alpha = presentation.surface_alpha();
            let anchor_box = more_anchor_rect
                .map(|a| Box4::new(a.left as f32, a.top as f32, a.width as f32, a.height as f32))
                .unwrap_or(more_dock_anchor);
            let expand_right = more_dock
                .as_ref()
                .map(|d| d.expand_right)
                .unwrap_or_else(|| chrome.more.centre().0 < m.win_w * 0.5);
            let prefer_below = more_dock
                .as_ref()
                .map(|d| d.opens_below)
                .unwrap_or_else(|| island_plan.is_some());
            let mut cs = compute_compact_search_layout(
                anchor_box,
                expand_right,
                prefer_below,
                m.win_w,
                m.win_h,
                manual_search_entries.len(),
                self.manual_search.searching,
                self.manual_search.submitted,
            );
            let dy = if cs.rect.y < anchor_box.y {
                presentation.offset()
            } else {
                -presentation.offset()
            };
            cs.rect.y += dy;
            cs.input_rect.y += dy;
            cs.submit_rect.y += dy;
            if let Some(lr) = cs.list_rect.as_mut() {
                lr.y += dy;
            }
            compact_search = Some(cs);
            let rect = GlassRect {
                left: cs.rect.x as f64,
                top: cs.rect.y as f64,
                width: cs.rect.w as f64,
                height: cs.rect.h as f64,
            };
            self.last_cover_sub_rect = None;
            let picker_glass = if overlay_uses_gpu_glass {
                crate::player::ui_v2::ensure_overlay_glass_bucketed(
                    &mut self.glass.picker,
                    window,
                    cs.rect.w,
                    cs.rect.h,
                    cs.rect.w,
                    cs.rect.h,
                    cs.radius,
                    scale,
                    oly_ui::glass::GlassRole::Popover,
                    self.display.theme_mode.overlay_mode().to_ui(),
                    surface_alpha,
                )
            } else {
                if let Some(mut old) = self.glass.picker.take() {
                    old.destroy(window);
                }
                None
            };
            if !overlay_uses_gpu_glass || picker_glass.is_some() {
                panels.push(PlanPanel {
                    content_alpha,
                    surface_alpha,
                    kind: PanelKind::Picker,
                    rect,
                    glass: picker_glass,
                });
                let max_ms = manual_search_entries.len().saturating_sub(cs.capacity) as f32
                    * COMPACT_SEARCH_ROW_H;
                let clamped_t =
                    (self.manual_search.scroll_spring.target() as f32).clamp(0.0, max_ms);
                self.manual_search
                    .scroll_spring
                    .set_target_position(clamped_t as f64);
                self.manual_search.scroll_spring.update(dt / 1000.0);
                let ms_scroll_px =
                    (self.manual_search.scroll_spring.position() as f32).clamp(0.0, max_ms);
                if picker_open {
                    hot.push((Hot::ManualSearchInput, cs.input_rect));
                    hot.push((Hot::ManualSearchSubmit, cs.submit_rect));
                    if let Some(lr) = cs.list_rect {
                        let list_top = lr.y + 6.0;
                        let list_bot = lr.bottom() - 6.0;
                        for (i, _) in manual_search_entries.iter().enumerate() {
                            let y = list_top + i as f32 * COMPACT_SEARCH_ROW_H - ms_scroll_px;
                            let row_r = Box4::new(
                                lr.x + 6.0,
                                y + 1.0,
                                (lr.w - 12.0).max(40.0),
                                COMPACT_SEARCH_ROW_H - 2.0,
                            );
                            if row_r.bottom() <= list_top + 2.0 || row_r.y >= list_bot - 2.0 {
                                continue;
                            }
                            hot.push((Hot::ManualSearchCandidate(i), row_r));
                        }
                    }
                }
            }
        }
        let mut settings_paint = None;
        if !self.settings.open && !self.panel_motion[3].visible() {
            self.settings_sheet_offset = [0.0, 0.0];
            self.settings_sheet_drag = None;
        }
        if self.panel_motion[3].visible() {
            const SETTINGS_SIDECAR_PAD: f32 = 0.0;
            let base_r = if self.settings_host.is_some() {
                Box4::new(
                    SETTINGS_SIDECAR_PAD,
                    SETTINGS_SIDECAR_PAD,
                    (m.win_w - SETTINGS_SIDECAR_PAD * 2.0).max(320.0),
                    (m.win_h - SETTINGS_SIDECAR_PAD * 2.0).max(280.0),
                )
            } else {
                let mut pr = self.settings.panel_rect(m.win_w, m.win_h);
                let min_x = 8.0_f32;
                let max_x = (m.win_w - pr.w - 8.0).max(min_x);
                let min_y = 8.0_f32;
                let max_y = (m.win_h - pr.h - 8.0).max(min_y);
                let target_x = (pr.x + self.settings_sheet_offset[0]).clamp(min_x, max_x);
                let target_y = (pr.y + self.settings_sheet_offset[1]).clamp(min_y, max_y);
                self.settings_sheet_offset = [target_x - pr.x, target_y - pr.y];
                pr.x = target_x;
                pr.y = target_y;
                pr
            };
            self.settings.clamp_scroll(self.settings.max_scroll(base_r));
            let motion = &self.panel_motion[3];
            let content_alpha = motion.content_alpha();
            let surface_alpha = motion.surface_alpha();
            let offset = motion.offset();
            let r = if self.settings_host.is_none() {
                let displacement =
                    (base_r.x + base_r.w + 16.0) * (offset / 14.0).clamp(0.0, 1.0);
                Box4::new(
                    (base_r.x - displacement).round(),
                    base_r.y.round(),
                    base_r.w.round(),
                    base_r.h.round(),
                )
            } else {
                let frac = (offset / 14.0).clamp(0.0, 1.0);
                match self.settings_host.as_ref().and_then(|h| h.side) {
                    Some(side) => {
                        let displacement = base_r.w * frac;
                        let direction = match side {
                            oly_ui::details::PanelSide::Left => 1.,
                            oly_ui::details::PanelSide::Right => -1.,
                        };
                        Box4::new(
                            (base_r.x + direction * displacement).round(),
                            base_r.y.round(),
                            base_r.w.round(),
                            base_r.h.round(),
                        )
                    }
                    None => {
                        let rise = 14.0 * frac;
                        Box4::new(
                            base_r.x.round(),
                            (base_r.y + rise).round(),
                            base_r.w.round(),
                            base_r.h.round(),
                        )
                    }
                }
            };
            let tab_held = matches!(self.pressed, Some(Hot::SettingsPage(_)));
            self.settings.step_tabs(r, tab_held, dt);
            self.settings.step_segmented(r, dt);
            let rect = GlassRect {
                left: r.x as f64,
                top: r.y as f64,
                width: r.w as f64,
                height: r.h as f64,
            };
            let settings_handle = if !overlay_uses_gpu_glass {
                if let Some(mut old) = self.glass.settings.take() {
                    old.destroy(window);
                }
                None
            } else if self.settings_host.is_some() {
                crate::player::ui_v2::ensure_window_glass(
                    &mut self.glass.settings,
                    window,
                    r.w,
                    r.h,
                    panel_radius,
                    scale,
                    oly_ui::glass::GlassRole::Modal,
                    self.display.theme_mode.to_ui(),
                    false,
                    surface_alpha,
                )
                .map(|(h, _, _)| h)
            } else {
                crate::player::ui_v2::ensure_overlay_glass(
                    &mut self.glass.settings,
                    window,
                    r.w,
                    r.h,
                    panel_radius,
                    scale,
                    oly_ui::glass::GlassRole::Modal,
                    self.display.theme_mode.to_ui(),
                    surface_alpha,
                )
            };
            if !overlay_uses_gpu_glass || settings_handle.is_some() {
                panels.push(PlanPanel {
                    content_alpha,
                    surface_alpha,
                    kind: PanelKind::Settings,
                    rect,
                    glass: settings_handle,
                });
                if self.settings.open {
                    if let Some(modal) = &self.settings.modal {
                        let (_, _, _, cancel, save) =
                            Settings::modal_rects_with_offset(r, modal, [0.0, 0.0]);
                        hot.push((Hot::ModalCancel, cancel));
                        if save.w > 0.0 {
                            hot.push((Hot::ModalSave, save));
                        }
                    } else {
                        hot.push((
                            Hot::SettingsClose,
                            Settings::close_rect_for(self.settings.kind, r),
                        ));
                        for i in 0..self.settings.pages().len() as u8 {
                            hot.push((
                                Hot::SettingsPage(i),
                                self.settings.tab_rect_for(r, i as usize),
                            ));
                        }
                        let drop_layout = self.settings.dropdown_layout(r);
                        let hovered_opt = drop_layout.as_ref().and_then(|d| {
                            self.cursor.and_then(|(cx, cy)| {
                                if !d.rect.contains(cx, cy) || d.options.is_empty() {
                                    return None;
                                }
                                let idx =
                                    ((cy - (d.rect.y + 5.0) + d.scroll) / 31.0).floor() as isize;
                                Some(idx.clamp(0, d.options.len() as isize - 1) as usize)
                            })
                        });
                        if drop_layout.is_some() {
                            let held = matches!(self.pressed, Some(Hot::DropdownOption(_)));
                            self.settings.step_dropdown(r, hovered_opt, held, dt);
                        }
                        for (i, item, row) in self.settings.rows(r) {
                            let hit_opt = if item.control.slider_bounds().is_some() {
                                let (tx, ty, tw) = Settings::slider_track_geom(item, row);
                                Some((
                                    Hot::SettingSlider(i as u8),
                                    Box4::new(tx, ty - 12.0, tw, 26.0),
                                ))
                            } else {
                                let rect = match item.control {
                                    Control::Switch => {
                                        if item.key.starts_with("lyrics.enabledSources.") {
                                            Some(row)
                                        } else {
                                            Some(oly_ui::details::switch_track(row))
                                        }
                                    }
                                    Control::Segmented(options) => {
                                        if Settings::is_visual_card_key(item.key) {
                                            Some(Settings::visual_card_area(row))
                                        } else {
                                            Some(Settings::segmented_track_rect(row, options.len()))
                                        }
                                    }
                                    Control::Choice(_) | Control::Text { .. } => {
                                        Some(Settings::choice_pill_rect(row))
                                    }
                                    Control::Action { button, .. } => {
                                        let dyn_btn = if item.key == "action.checkUpdate" {
                                            Some(crate::updater::global().button_label())
                                        } else {
                                            None
                                        };
                                        let btn_text = if item.key == "action.resetDefaults"
                                            && self
                                                .settings
                                                .reset_confirm_until_ms
                                                .is_some_and(|t| now <= t)
                                        {
                                            "再次点击确认"
                                        } else if let Some(ref d) = dyn_btn {
                                            d.as_str()
                                        } else {
                                            button
                                        };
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
                                            (chrome::measure(window, btn_text, 12.0, 580.0).0
                                                + 24.0)
                                                .clamp(64.0, 184.0)
                                        };
                                        Some(Box4::new(
                                            row.right() - 8.0 - btn_w,
                                            row.y + (row.h - 28.0) * 0.5,
                                            btn_w,
                                            28.0,
                                        ))
                                    }
                                    Control::AliasRow(_) => Some(Box4::new(
                                        row.right() - 8.0 - 50.0,
                                        row.y + (row.h - 26.0) * 0.5,
                                        50.0,
                                        26.0,
                                    )),
                                    Control::PollOption(_, _) => Some(row),
                                    Control::PollSubmit(_) => Some(Box4::new(
                                        row.right() - 8.0 - 76.0,
                                        row.y + (row.h - 28.0) * 0.5,
                                        76.0,
                                        28.0,
                                    )),
                                    Control::Info(_)
                                    | Control::PollQuestion(_)
                                    | Control::Slider { .. }
                                    | Control::PlayerOffset(_) => None,
                                };
                                rect.map(|rect| (Hot::SettingChoice(i as u8), rect))
                            };
                            if let Some(entry) = hit_opt {
                                hot.push(entry);
                            }
                        }
                        if let Some(d) = drop_layout {
                            let opt_count = d.options.len();
                            for (opt_i, _, _, opt_r, _, _) in &d.options {
                                let full_h = if *opt_i + 1 < opt_count {
                                    opt_r.h + 2.0
                                } else {
                                    opt_r.h
                                };
                                let top = opt_r.y.max(d.rect.y + 4.0);
                                let bot = (opt_r.y + full_h).min(d.rect.bottom() - 4.0);
                                if bot > top + 2.0 {
                                    hot.push((
                                        Hot::DropdownOption(*opt_i as u8),
                                        Box4::new(opt_r.x, top, opt_r.w, bot - top),
                                    ));
                                }
                            }
                        }
                    }
                }
                self.settings.step_tooltip(
                    r,
                    self.cursor,
                    now,
                    dt,
                    oly_ui::win32_window::is_left_mouse_down(),
                );
                settings_paint = Some(self.settings.presentation(r));
                if let Some(sp) = settings_paint.as_mut() {
                    let is_about = settings::APPLICATION_PAGES.get(sp.page).copied() == Some("关于")
                        || sp
                            .outgoing_page
                            .and_then(|i| settings::APPLICATION_PAGES.get(i).copied())
                            == Some("关于");
                    if sp.kind == settings::SettingsKind::Application && is_about {
                        sp.about_icon = self.ensure_about_icon_surface(window);
                    }
                    if let Some(modal) = &sp.modal {
                        sp.modal_offset = [0.0, 0.0];
                        let modal_box =
                            Settings::modal_rects_with_offset(r, modal, [0.0, 0.0]).0;
                        if overlay_uses_gpu_glass {
                            if let Some(dh) = crate::player::ui_v2::ensure_overlay_glass(
                                &mut self.glass.dropdown,
                                window,
                                modal_box.w,
                                modal_box.h,
                                16.0,
                                scale,
                                oly_ui::glass::GlassRole::Modal,
                                self.display.theme_mode.to_ui(),
                                content_alpha,
                            ) {
                                sp.modal_glass = Some((
                                    GlassRect {
                                        left: modal_box.x as f64,
                                        top: modal_box.y as f64,
                                        width: modal_box.w as f64,
                                        height: modal_box.h as f64,
                                    },
                                    dh.surface,
                                    dh.snapshot,
                                    dh.hook,
                                ));
                            }
                        } else if let Some(mut old) = self.glass.dropdown.take() {
                            old.destroy(window);
                        }
                    }
                    if let Some(d) = sp.dropdown.as_mut() {
                        d.scrollbar_hovered = self.dropdown_scroll_drag.is_some()
                            || d.scrollbar_rects().is_some_and(|(_, _, hit)| {
                                self.cursor.is_some_and(|(cx, cy)| hit.contains(cx, cy))
                            });
                        d.scrollbar_press = self.dropdown_scroll_press;
                        if overlay_uses_gpu_glass {
                            if let Some(dh) = crate::player::ui_v2::ensure_overlay_glass(
                                &mut self.glass.dropdown,
                                window,
                                d.rect.w,
                                d.rect.h,
                                14.0,
                                scale,
                                oly_ui::glass::GlassRole::Popover,
                                self.display.theme_mode.to_ui(),
                                content_alpha,
                            ) {
                                d.glass = Some((
                                    GlassRect {
                                        left: d.rect.x as f64,
                                        top: d.rect.y as f64,
                                        width: d.rect.w as f64,
                                        height: d.rect.h as f64,
                                    },
                                    dh.surface,
                                    dh.snapshot,
                                    dh.hook,
                                ));
                            }
                        } else if let Some(mut old) = self.glass.dropdown.take() {
                            old.destroy(window);
                        }
                    }
                }
            }
        }

        PanelFrameState {
            panels,
            settings_paint,
            picker_candidates,
            manual_search_entries,
            more_dock,
            compact_search,
            active_mode_u8,
            translation_pending,
        }
    }
}
