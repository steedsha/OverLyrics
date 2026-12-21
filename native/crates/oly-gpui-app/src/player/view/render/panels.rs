//! Embedded popover and settings panel layout, glass surface setup, and hit registration.

use super::*;

pub(super) struct PanelFrameState {
    pub(super) panels: Vec<PlanPanel>,
    pub(super) settings_paint: Option<settings::Presentation>,
    pub(super) picker_candidates: Vec<PickerEntry>,
    pub(super) manual_search_entries: Vec<PickerEntry>,
    pub(super) more_has_tiles: bool,
    pub(super) more_lyrics_summary: String,
    pub(super) more_cover_summary: String,
    pub(super) show_cover_row: bool,
    pub(super) show_media: bool,
    pub(super) show_wallpaper: bool,
    pub(super) active_mode_u8: u8,
    pub(super) mode_well_rect: Box4,
    pub(super) mode_lens_rect: Box4,
    pub(super) mode_swell: f32,
    pub(super) mode_content_alpha: f32,
    pub(super) hover_wait_cover: bool,
    pub(super) translation_pending: bool,
}

impl PlayerView {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn build_frame_panels(
        &mut self,
        m: &model::Metrics,
        chrome: &Chrome,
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
            self.close_manual_search_page();
        }
        let picker_open = self.tool.panels().more_open && self.more_open_sub();
        // Side-by-side layout: keep the More menu visible next to its secondary panel.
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
        if refresh_searching {
            self.picker_refresh_spinning = true;
        }
        if !picker_open && !refresh_searching {
            self.picker_refresh_angle = 0.0;
            self.picker_refresh_spinning = false;
        } else if self.picker_refresh_spinning || self.picker_refresh_angle > 0.0 {
            let step = std::f32::consts::TAU * 1.45 * (dt.clamp(0.0, 100.0) as f32 / 1000.0);
            let next = self.picker_refresh_angle + step;
            if next >= std::f32::consts::TAU {
                if refresh_searching {
                    self.picker_refresh_angle = next % std::f32::consts::TAU;
                } else {
                    self.picker_refresh_angle = 0.0;
                    self.picker_refresh_spinning = false;
                }
            } else {
                self.picker_refresh_angle = next;
            }
        }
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
            self.display.corner_radius.clamp(12.0, 22.0)
        } else {
            self.display.corner_radius.clamp(8.0, 28.0)
        };
        let viewport = (m.win_w as f64, m.win_h as f64);
        let current_window_mode: u8 = if window.is_fullscreen() {
            3
        } else {
            match self.tool.mode().unwrap_or(Mode::Window) {
                Mode::Mini | Mode::Album => 0,
                Mode::Lyrics => 1,
                _ => 2,
            }
        };
        let mut active_mode_u8 = self.staged_mode.unwrap_or(current_window_mode);
        let mut mode_well_rect = Box4::default();
        let mut mode_lens_rect = Box4::default();
        let mut mode_swell = 0.0;
        let mut mode_content_alpha = 1.0_f32;
        let show_cover_row = !matches!(render_mode, Mode::Lyrics | Mode::Album);
        if !show_cover_row && self.picker_open && self.picker_kind == PickerKind::Cover {
            self.picker_open = false;
        }
        let show_media = self.has_multiple_media_sessions();
        let show_wallpaper = self.settings_host.is_none()
            && (render_mode == Mode::Window || render_fullscreen);
        let more_has_tiles = show_wallpaper && m.win_h >= 360.0;
        let more_row_count = if more_has_tiles {
            3 + usize::from(show_cover_row) + usize::from(show_media)
        } else {
            4 + usize::from(show_cover_row) + usize::from(show_wallpaper) + usize::from(show_media)
        };
        let (more_lyrics_summary, more_cover_summary) = if self.panel_motion[0].visible() {
            let prov = match self.doc_provider.trim().to_ascii_lowercase().as_str() {
                "qq" | "qqmusic" => "QQ",
                "netease" | "ncm" => "网易云",
                "amll" | "amll-ttml-db" => "AMLL",
                "apple" | "applemusic" => "Apple",
                "kugou" => "酷狗",
                "musixmatch" => "MXM",
                "lrclib" => "LRCLIB",
                "custom" => "本地",
                _ => "",
            };
            let timing = if self.rows.iter().any(|r| r.word_timed) {
                "逐字"
            } else if !self.rows.is_empty() {
                "逐行"
            } else {
                ""
            };
            let lyr = match (prov.is_empty(), timing.is_empty()) {
                (false, false) => format!("{prov} · {timing}"),
                (false, true) => prov.to_string(),
                (true, false) => timing.to_string(),
                (true, true) => String::new(),
            };
            let cov = if !self.display.show_cover {
                "已隐藏".to_string()
            } else {
                format!(
                    "{} · {}",
                    if self.display.motion_cover { "动态" } else { "静态" },
                    if self.display.cover_layout == model::CoverLayout::Classic {
                        "经典"
                    } else {
                        "融合"
                    }
                )
            };
            (lyr, cov)
        } else {
            (String::new(), String::new())
        };
        let mut more_anchor_rect: Option<GlassRect> = None;
        let mut cover_row_center_y: f64 = 0.0;
        let mut hover_wait_cover = false;
        if self.panel_motion[0].visible() {
            let size = input::more_size_layout(m.win_h, more_row_count, more_has_tiles);
            let (mut rect, side) = self.panel_rect(chrome.more, size, viewport);
            if side == Side::Above && self.display.show_progress && chrome.progress.h > 0.0 {
                let max_bot = chrome.progress.y as f64 - 10.0;
                if rect.top + rect.height > max_bot {
                    rect.top = (max_bot - rect.height).max(8.0);
                }
            }
            let presentation = &self.panel_motion[0];
            rect.top +=
                (if side == Side::Above { 1.0 } else { -1.0 }) * presentation.offset() as f64;
            more_anchor_rect = Some(rect);
            if show_cover_row {
                let r = Box4::new(
                    rect.left as f32,
                    rect.top as f32,
                    rect.width as f32,
                    rect.height as f32,
                );
                let cover_r = input::more_row_rect(r, 2, more_row_count, more_has_tiles);
                cover_row_center_y = cover_r.centre().1 as f64;
                if more_open && !self.picker_locked {
                    let over_cover = self.cursor.is_some_and(|(mx, my)| cover_r.contains(mx, my));
                    let over_sub = self
                        .last_cover_sub_rect
                        .zip(self.cursor)
                        .is_some_and(|(sub, (mx, my))| sub.contains(mx, my));
                    // Safe bridge corridor spanning the gap between the trigger row and submenu.
                    let in_corridor = self
                        .last_cover_sub_rect
                        .zip(self.cursor)
                        .is_some_and(|(sub, (mx, my))| {
                            let gx0 = r.right().min(sub.right()) - 2.0;
                            let gx1 = r.x.max(sub.x) + 2.0;
                            let (cx0, cx1) = (gx0.min(gx1), gx0.max(gx1));
                            let cy0 = cover_r.y.min(sub.y) - 6.0;
                            let cy1 = cover_r.bottom().max(sub.bottom()) + 6.0;
                            mx >= cx0 && mx <= cx1 && my >= cy0 && my <= cy1
                        });
                    let cover_open = self.picker_open && self.picker_kind == PickerKind::Cover;
                    if over_cover {
                        self.cover_hover_leave_ms = None;
                        let entered = *self.cover_hover_enter_ms.get_or_insert(now);
                        if now - entered >= 90.0 {
                            if !cover_open {
                                self.picker_kind = PickerKind::Cover;
                                self.picker_open = true;
                            }
                        } else {
                            hover_wait_cover = true;
                        }
                    } else if cover_open && (over_sub || in_corridor) {
                        self.cover_hover_enter_ms = None;
                        self.cover_hover_leave_ms = None;
                    } else {
                        self.cover_hover_enter_ms = None;
                        if cover_open {
                            let left_at = *self.cover_hover_leave_ms.get_or_insert(now);
                            if now - left_at >= 220.0 {
                                self.picker_open = false;
                                self.cover_hover_leave_ms = None;
                                self.last_cover_sub_rect = None;
                            } else {
                                hover_wait_cover = true;
                            }
                        } else {
                            self.cover_hover_leave_ms = None;
                        }
                    }
                } else {
                    self.cover_hover_leave_ms = None;
                }
            }
            let content_alpha = presentation.content_alpha();
            let surface_alpha = presentation.surface_alpha();
            mode_content_alpha = content_alpha;
            let cell_w = (size.0 as f32 - 16.0) / 4.0;
            let mode_held = matches!(self.pressed, Some(Hot::MenuMode(_)));
            let target_mode_u8 = if mode_held {
                current_window_mode
            } else {
                self.staged_mode.unwrap_or(current_window_mode)
            };
            self.mode_lens.step(
                target_mode_u8 as f32 * cell_w + 4.0,
                (cell_w - 8.0).max(16.0),
                mode_held,
                dt,
            );
            if !mode_held {
                if let Some(staged) = self.staged_mode {
                    if self.mode_lens.settled_near_target() {
                        self.staged_mode = None;
                        if staged != current_window_mode {
                            self.pending_mode = Some(staged);
                        }
                    }
                }
            }
            let base_well = Box4::new(
                rect.left as f32 + 8.0,
                rect.top as f32 + 8.0,
                rect.width as f32 - 16.0,
                34.0,
            );
            mode_well_rect = self.mode_lens.well_rect(base_well);
            mode_lens_rect = self.mode_lens.rect(
                rect.left as f32 + 8.0,
                rect.top as f32 + 11.0,
                28.0,
                Feedback::default(),
            );
            mode_swell = self.mode_lens.swell();
            let track_x = rect.left as f32 + 8.0;
            let visual_slot = (((mode_lens_rect.centre().0 - track_x) / cell_w).floor() as i32)
                .clamp(0, 3) as u8;
            active_mode_u8 = if mode_held || self.mode_lens.pending() || self.staged_mode.is_some()
            {
                visual_slot
            } else {
                current_window_mode
            };
            let more_radius = (size.1 as f32 * 0.45).min(24.0);
            let more_glass = if overlay_uses_gpu_glass {
                crate::player::ui_v2::ensure_overlay_glass(
                    &mut self.glass.more,
                    window,
                    size.0 as f32,
                    size.1 as f32,
                    more_radius,
                    scale,
                    oly_ui::glass::GlassRole::Popover,
                    self.display.theme_mode.to_ui(),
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
                if more_open {
                    let r = Box4::new(
                        rect.left as f32,
                        rect.top as f32,
                        rect.width as f32,
                        rect.height as f32,
                    );
                    let row_count = more_row_count;
                    for i in 0..4 {
                        hot.push((Hot::MenuMode(i), input::mode_rect(r, i)));
                    }
                    if more_has_tiles {
                        hot.push((Hot::MoreTile(0), input::more_tile_rect(r, 0)));
                        hot.push((Hot::MoreTile(1), input::more_tile_rect(r, 1)));
                    }
                    for i in 1..row_count {
                        hot.push((
                            Hot::MoreRow(i as u8),
                            input::more_row_rect(r, i as u8, row_count, more_has_tiles),
                        ));
                    }
                    if self.sync.enabled() {
                        hot.push((
                            Hot::SyncMinus,
                            input::more_sync_rect(r, false, row_count, more_has_tiles),
                        ));
                        hot.push((
                            Hot::SyncPlus,
                            input::more_sync_rect(r, true, row_count, more_has_tiles),
                        ));
                    }
                }
            }
        } else if let Some(staged) = self.staged_mode.take() {
            if staged != current_window_mode {
                self.pending_mode = Some(staged);
            }
        }
        if self.panel_motion[1].visible() {
            let size = (264.0, 72.0);
            let (mut rect, side) = place_popover(
                GlassRect {
                    left: chrome.volume.x as f64,
                    top: chrome.volume.y as f64,
                    width: chrome.volume.w as f64,
                    height: chrome.volume.h as f64,
                },
                size,
                viewport,
                Some(Side::Above),
            );
            let presentation = &self.panel_motion[1];
            rect.top +=
                (if side == Side::Above { 1.0 } else { -1.0 }) * presentation.offset() as f64;
            let content_alpha = presentation.content_alpha();
            let surface_alpha = presentation.surface_alpha();
            let vol_radius = (size.1 as f32 * 0.45).min(24.0);
            let vol_glass = if overlay_uses_gpu_glass {
                crate::player::ui_v2::ensure_overlay_glass(
                    &mut self.glass.volume,
                    window,
                    size.0 as f32,
                    size.1 as f32,
                    vol_radius,
                    scale,
                    oly_ui::glass::GlassRole::Popover,
                    self.display.theme_mode.to_ui(),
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
        let picker_candidates = if self.panel_motion[2].visible()
            && self.picker_kind != PickerKind::Cover
            && !(self.picker_kind == PickerKind::Lyrics && self.manual_search_open)
        {
            self.candidates()
        } else {
            Vec::new()
        };
        let manual_search_entries = if self.panel_motion[2].visible()
            && self.picker_kind == PickerKind::Lyrics
            && self.manual_search_open
        {
            self.manual_search_entries()
        } else {
            Vec::new()
        };
        if self.panel_motion[2].visible() {
            let is_cover = self.picker_kind == PickerKind::Cover;
            let is_manual_search =
                self.picker_kind == PickerKind::Lyrics && self.manual_search_open;
            let list = &picker_candidates;
            let visible_rows = if is_manual_search {
                manual_search_entries.len().clamp(1, 4)
            } else {
                self.picker_locked_rows
                    .filter(|_| self.picker_refresh_active)
                    .unwrap_or_else(|| list.len().clamp(1, 4))
            };
            let size = if is_cover {
                (
                    268.0_f64.min(viewport.0 - 16.0),
                    (VERSION_HEADER as f64 + 3.0 * COVER_SWITCH_ROW as f64 + 8.0)
                        .min(viewport.1 - 16.0),
                )
            } else if is_manual_search {
                (
                    420.0_f64.min(viewport.0 - 16.0),
                    (MANUAL_SEARCH_HEADER as f64 + visible_rows as f64 * VERSION_ROW as f64 + 8.0)
                        .min(viewport.1 - 16.0),
                )
            } else {
                (
                    420.0_f64.min(viewport.0 - 16.0),
                    (VERSION_HEADER as f64 + visible_rows as f64 * VERSION_ROW as f64 + 8.0)
                        .min(viewport.1 - 16.0),
                )
            };
            let (mut rect, side) = if let Some(anchor) = more_anchor_rect {
                (
                    Self::side_panel_rect(anchor, size, viewport, cover_row_center_y, !is_cover),
                    Side::Above,
                )
            } else {
                self.panel_rect(chrome.more, size, viewport)
            };
            let presentation = &self.panel_motion[2];
            rect.top +=
                (if side == Side::Above { 1.0 } else { -1.0 }) * presentation.offset() as f64;
            if is_cover {
                self.last_cover_sub_rect = Some(Box4::new(
                    rect.left as f32,
                    rect.top as f32,
                    rect.width as f32,
                    rect.height as f32,
                ));
            } else {
                self.last_cover_sub_rect = None;
            }
            let content_alpha = presentation.content_alpha();
            let surface_alpha = presentation.surface_alpha();
            let picker_radius = (size.1 as f32 * 0.45).min(24.0);
            let picker_glass = if overlay_uses_gpu_glass {
                crate::player::ui_v2::ensure_overlay_glass(
                    &mut self.glass.picker,
                    window,
                    size.0 as f32,
                    size.1 as f32,
                    picker_radius,
                    scale,
                    oly_ui::glass::GlassRole::Popover,
                    self.display.theme_mode.to_ui(),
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
                let ms_cap = (((rect.height as f32 - MANUAL_SEARCH_HEADER) / VERSION_ROW).floor()
                    as usize)
                    .clamp(1, 5);
                if is_manual_search {
                    let max_ms =
                        manual_search_entries.len().saturating_sub(ms_cap) as f32 * VERSION_ROW;
                    let clamped_t =
                        (self.manual_search_scroll_spring.target() as f32).clamp(0.0, max_ms);
                    self.manual_search_scroll_spring
                        .set_target_position(clamped_t as f64);
                    self.manual_search_scroll_spring.update(dt / 1000.0);
                } else if !is_cover {
                    self.picker_capacity = (((rect.height as f32 - VERSION_HEADER) / VERSION_ROW)
                        .floor() as usize)
                        .min(4);
                    let max_scroll_px =
                        list.len().saturating_sub(self.picker_capacity) as f32 * VERSION_ROW;
                    let clamped_t =
                        (self.picker_scroll_spring.target() as f32).clamp(0.0, max_scroll_px);
                    self.picker_scroll_spring
                        .set_target_position(clamped_t as f64);
                    self.picker_scroll_spring.update(dt / 1000.0);
                }
                let picker_scroll_px = (self.picker_scroll_spring.position() as f32).clamp(
                    0.0,
                    list.len().saturating_sub(self.picker_capacity) as f32 * VERSION_ROW,
                );
                let ms_scroll_px = (self.manual_search_scroll_spring.position() as f32).clamp(
                    0.0,
                    manual_search_entries.len().saturating_sub(ms_cap) as f32 * VERSION_ROW,
                );
                if picker_open {
                    if is_cover {
                        for i in 0..3u8 {
                            hot.push((
                                Hot::CoverSwitch(i),
                                cover_switch_row_rect(
                                    rect.left as f32,
                                    rect.top as f32,
                                    rect.width as f32,
                                    i,
                                ),
                            ));
                        }
                    } else if is_manual_search {
                        hot.push((Hot::ManualSearchBack, manual_search_back_rect(rect)));
                        hot.push((Hot::ManualSearchInput, manual_search_input_rect(rect)));
                        hot.push((Hot::ManualSearchSubmit, manual_search_submit_rect(rect)));
                        let list_top = rect.top as f32 + MANUAL_SEARCH_HEADER;
                        let list_bot = list_top + ms_cap as f32 * VERSION_ROW;
                        for (i, _) in manual_search_entries.iter().enumerate() {
                            let y = list_top + i as f32 * VERSION_ROW - ms_scroll_px;
                            let row_r = Box4::new(
                                rect.left as f32 + 8.,
                                y,
                                rect.width as f32 - 16.,
                                VERSION_ROW - 4.,
                            );
                            if row_r.bottom() <= list_top + 2.0 || row_r.y >= list_bot - 2.0 {
                                continue;
                            }
                            hot.push((Hot::ManualSearchCandidate(i), row_r));
                        }
                    } else {
                        if self.picker_kind == PickerKind::Lyrics {
                            hot.push((Hot::PickerSearchOpen, picker_search_rect(rect)));
                            hot.push((Hot::PickerImport, picker_import_rect(rect)));
                            hot.push((Hot::PickerRefresh, picker_refresh_rect(rect)));
                            let has_track =
                                self.live.as_ref().is_some_and(|l| l.model.packet.is_some())
                                    || self.doc.is_some();
                            if list.is_empty() && has_track {
                                hot.push((
                                    Hot::PickerPickFolder,
                                    picker_offline_folder_btn_rect(rect),
                                ));
                            }
                        }
                        let list_top = rect.top as f32 + VERSION_HEADER;
                        let list_bot = list_top + self.picker_capacity as f32 * VERSION_ROW;
                        for (i, entry) in list.iter().enumerate() {
                            let y = list_top + i as f32 * VERSION_ROW - picker_scroll_px;
                            let row_r = Box4::new(
                                rect.left as f32 + 8.,
                                y,
                                rect.width as f32 - 16.,
                                VERSION_ROW - 4.,
                            );
                            if row_r.bottom() <= list_top + 2.0 || row_r.y >= list_bot - 2.0 {
                                continue;
                            }
                            hot.push((Hot::Candidate(i), row_r));
                            if !entry.has_translation && !entry.smart_translation_key.is_empty() {
                                hot.push((Hot::SmartTranslation(i), picker_smart_btn_rect(row_r)));
                            }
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
                    8.0,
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
                                Some((
                                    Hot::SettingSlider(i as u8),
                                    Box4::new(row.x + 8.0, row.y + 22.0, row.w - 16.0, 26.0),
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
                                        Some(Settings::segmented_track_rect(row, options.len()))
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
                                    Control::Info(_)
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
                self.settings.step_tooltip(r, self.cursor, now, dt);
                settings_paint = Some(self.settings.presentation(r));
                if let Some(sp) = settings_paint.as_mut() {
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
            more_has_tiles,
            more_lyrics_summary,
            more_cover_summary,
            show_cover_row,
            show_media,
            show_wallpaper,
            active_mode_u8,
            mode_well_rect,
            mode_lens_rect,
            mode_swell,
            mode_content_alpha,
            hover_wait_cover,
            translation_pending,
        }
    }
}
