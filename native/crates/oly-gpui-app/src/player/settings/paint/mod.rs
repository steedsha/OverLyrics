use super::*;

mod rows;
use rows::paint_page_rows;

pub struct DropdownPresentation {

    pub row_index: usize,
    pub option_count: usize,
    pub rect: Box4,
    pub options: Vec<(usize, String, String, Box4, bool, bool)>,
    pub lens_rect: Box4,
    pub lens_swell: f32,
    pub max_scroll: f32,
    pub scroll: f32,
    pub selected_idx: usize,
    pub is_color: bool,
    pub scrollbar_hovered: bool,
    pub scrollbar_press: f32,
    pub glass: Option<(
        oly_ui::glass_pass::Rect,
        gpui::CustomSurfaceHandle,
        gpui::CustomSurfaceHandle,
        gpui::PaintHook,
    )>,
}

impl DropdownPresentation {
    pub fn translate(&mut self, dx: f32, dy: f32) {
        if dx == 0.0 && dy == 0.0 {
            return;
        }
        self.rect.x += dx;
        self.rect.y += dy;
        self.lens_rect.x += dx;
        self.lens_rect.y += dy;
        for (_, _, _, opt_r, _, _) in &mut self.options {
            opt_r.x += dx;
            opt_r.y += dy;
        }
    }

    /// Returns `(track, thumb, track_hit)` when the dropdown exceeds its visible height.
    pub fn scrollbar_rects(&self) -> Option<(Box4, Box4, Box4)> {
        if self.max_scroll <= 0.5 {
            return None;
        }
        let track_h = (self.rect.h - 12.0).max(16.0);
        let track = Box4::new(self.rect.right() - 8.5, self.rect.y + 6.0, 4.0, track_h);
        let thumb_h = (track_h * track_h / (track_h + self.max_scroll))
            .clamp(20.0_f32.min(track_h), track_h);
        let frac = (self.scroll / self.max_scroll).clamp(0.0, 1.0);
        let thumb = Box4::new(
            track.x,
            track.y + frac * (track_h - thumb_h),
            track.w,
            thumb_h,
        );
        let track_hit = Box4::new(track.x - 8.0, track.y - 4.0, 16.0, track_h + 8.0);
        Some((track, thumb, track_hit))
    }
}

pub struct SegmentedPresentation {
    pub track_rect: Box4,
    pub well_rect: Box4,
    pub lens_rect: Box4,
    pub swell: f32,
    pub active_slot: usize,
    pub glass: Option<(
        oly_ui::glass_pass::Rect,
        gpui::CustomSurfaceHandle,
        gpui::CustomSurfaceHandle,
        gpui::PaintHook,
    )>,
}

pub struct TooltipPresentation {
    pub text: &'static str,
    pub anchor: Option<Box4>,
    pub cursor: (f32, f32),
    pub progress: f32,
    pub alpha: f32,
}

pub struct Presentation {
    pub kind: SettingsKind,
    pub pages: &'static [&'static str],
    pub editing_key: Option<&'static str>,
    pub editing_field: oly_ui::text_input::TextFieldState,
    pub caret_visible: bool,
    pub rect: Box4,
    pub page: usize,
    pub outgoing_page: Option<usize>,
    pub title: &'static str,
    pub rows: Vec<(usize, Item, Box4)>,
    pub outgoing_rows: Vec<(usize, Item, Box4)>,
    pub page_progress: f32,
    pub page_dir: i8,
    pub values: Value,
    pub status: String,
    pub scroll: f32,
    pub max_scroll: f32,
    pub custom_lyrics_dir: String,
    pub data_dir_summary: String,
    pub data_dir_is_custom: bool,
    pub about_icon: Option<gpui::CustomSurfaceHandle>,
    pub tab_well_rect: Box4,
    pub tab_lens_rect: Box4,
    pub tab_swell: f32,
    pub tab_lens_glass: Option<(
        oly_ui::glass_pass::Rect,
        gpui::CustomSurfaceHandle,
        gpui::CustomSurfaceHandle,
        gpui::PaintHook,
    )>,
    pub close_lens: Option<(
        oly_ui::glass_pass::Rect,
        gpui::CustomSurfaceHandle,
        gpui::CustomSurfaceHandle,
        gpui::PaintHook,
    )>,
    pub dropdown: Option<DropdownPresentation>,
    pub segmented: std::collections::HashMap<&'static str, SegmentedPresentation>,
    pub accent_hex: u32,
    pub switch_fractions: std::collections::HashMap<&'static str, f32>,
    pub active_player_bucket: String,
    pub active_profile: &'static str,
    pub active_mode_label: &'static str,
    pub artist_aliases: Vec<(String, String)>,
    pub custom_player_offsets: Vec<(String, f64)>,
    pub custom_models: Vec<String>,
    pub max_fps_label: String,
    pub modal: Option<SettingsModal>,
    pub modal_offset: [f32; 2],
    pub modal_glass: Option<(
        oly_ui::glass_pass::Rect,
        gpui::CustomSurfaceHandle,
        gpui::CustomSurfaceHandle,
        gpui::PaintHook,
    )>,
    pub status_alpha: f32,
    pub reset_armed: bool,
    pub dragging_source_row: Option<usize>,
    pub source_drag_swell: f32,
    pub source_drag_y: f32,
    pub source_row_offsets: std::collections::HashMap<&'static str, f32>,
    pub tooltip: Option<TooltipPresentation>,
    pub active_poll: Option<crate::poll::ActivePoll>,
    pub poll_selected_option: Option<String>,
    pub poll_voted_option: Option<String>,
    pub poll_submitting: bool,
}
impl Settings {
    pub fn presentation(&self, rect: Box4) -> Presentation {
        let accent_hex = Display::accent_hex_from_config(&self.config);
        let mut values = self.effective();
        for item in self.items() { values[item.key] = self.value(item.key); }
        let mut switch_fractions = std::collections::HashMap::new();
        for item in self.items() {
            if matches!(item.control, Control::Switch) {
                let fallback = if values
                    .get(item.key)
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                {
                    1.0
                } else {
                    0.0
                };
                let frac = self
                    .switch_fracs
                    .get(item.key)
                    .copied()
                    .unwrap_or(fallback);
                let frac=self.switch_preview.filter(|(key,_)|*key==item.key).map(|(_,f)|f).unwrap_or(frac);
                switch_fractions.insert(item.key, frac);
            }
        }
        let (tab_well_rect, tab_lens_rect) = if self.kind == SettingsKind::Application {
            let sw = Self::sidebar_width_for(self.kind, rect);
            let count = self.pages().len() as f32;
            let base_well = Box4::new(rect.x + 10.0, rect.y + 49.0, (sw - 18.0).max(48.0), count * 38.0 + 2.0);
            (
                self.tab_lens.well_rect_axis(base_well, true),
                self.tab_lens.v_rect(
                    rect.x + 12.0,
                    rect.y + 52.0,
                    (sw - 22.0).max(48.0),
                    crate::player::interaction::Feedback::default(),
                ),
            )
        } else {
            let base_well = Box4::new(rect.x + 10.0, rect.y + 52.0, rect.w - 20.0, 34.0);
            (
                self.tab_lens.well_rect_axis(base_well, false),
                self.tab_lens.rect(
                    rect.x + 12.0,
                    rect.y + 57.0,
                    24.0,
                    crate::player::interaction::Feedback::default(),
                ),
            )
        };
        let rows = self.row_rects_for(self.page, rect, self.scroll);
        let mut segmented = std::collections::HashMap::new();
        for (_, item, row) in &rows {
            if let Control::Segmented(options) = item.control {
                if Self::is_visual_card_key(item.key) {
                    continue;
                }
                let count = options.len().max(1);
                let track = Self::segmented_track_rect(*row, count);
                let selected = options
                    .iter()
                    .position(|(k, _)| Some(*k) == values.get(item.key).and_then(Value::as_str))
                    .unwrap_or(0);
                let (well_rect, lens_rect, swell, active_slot) =
                    if let Some(lens) = self.segmented_lenses.get(item.key) {
                        let cell_w = track.w / count as f32;
                        let lens_rect = lens.rect(
                            track.x,
                            track.y + 3.0,
                            (track.h - 6.0).max(16.0),
                            crate::player::interaction::Feedback::default(),
                        );
                        let well_rect = lens.well_rect_axis(track, false);
                        let swell = lens.swell();
                        let held = self.segmented_drag.is_some_and(|(k, _)| k == item.key);
                        let active_slot = if held || lens.pending() || swell > 0.02 {
                            (((lens_rect.centre().0 - track.x) / cell_w.max(1.0)).floor() as isize)
                                .clamp(0, count.saturating_sub(1) as isize) as usize
                        } else {
                            selected
                        };
                        (well_rect, lens_rect, swell, active_slot)
                    } else {
                        let cell_w = track.w / count as f32;
                        let lens_rect = Box4::new(
                            track.x + selected as f32 * cell_w + 2.0,
                            track.y + 3.0,
                            (cell_w - 4.0).max(16.0),
                            (track.h - 6.0).max(16.0),
                        );
                        (track, lens_rect, 0.0, selected)
                    };
                segmented.insert(
                    item.key,
                    SegmentedPresentation {
                        track_rect: track,
                        well_rect,
                        lens_rect,
                        swell,
                        active_slot,
                        glass: None,
                    },
                );
            }
        }
        let custom_lyrics_dir = self
            .value("lyrics.customLyricsDir")
            .as_str()
            .unwrap_or_default()
            .trim()
            .to_string();
        let paths = oly_core::paths::AppPaths::global();
        let data_dir_summary = paths.display_summary();
        let data_dir_is_custom = paths.is_custom();
        Presentation {
            kind: self.kind,
            pages: self.pages(),
            editing_key: self.editing_key,
            editing_field: self.editing_field.clone(),
            caret_visible: self.active_text_field().is_some()
                && ((self.last_tick_ms.unwrap_or(0.0) / 530.0) as u64).is_multiple_of(2),
            rect,
            page: self.page,
            outgoing_page: self.outgoing_page.filter(|_| self.page_anim < 1.0),
            title: self.title,
            rows,
            outgoing_rows: self
                .outgoing_page
                .filter(|_| self.page_anim < 1.0)
                .map(|prev| self.row_rects_for(prev, rect, self.outgoing_scroll))
                .unwrap_or_default(),
            page_progress: self.page_anim,
            page_dir: self.page_dir,
            values,
            status: self.status.clone(),
            scroll: self.scroll,
            max_scroll: self.max_scroll(rect),
            custom_lyrics_dir,
            data_dir_summary,
            data_dir_is_custom,
            about_icon: None,
            tab_well_rect,
            tab_lens_rect,
            tab_swell: self.tab_lens.swell(),
            tab_lens_glass: None,
            close_lens: None,
            dropdown: self.dropdown_layout(rect),
            segmented,
            accent_hex,
            switch_fractions,
            active_player_bucket: self.active_player_bucket(),
            active_profile: self.active_profile(),
            active_mode_label: self.display_mode_label.unwrap_or_else(|| match self.active_profile() {
                "nocover" => "无封面模式",
                "mini" => "迷你模式",
                _ => "窗口模式",
            }),
            artist_aliases: self.artist_aliases(),
            custom_player_offsets: self
                .saved_player_offsets()
                .into_iter()
                .map(|b| {
                    let val = self
                        .config
                        .pointer(&format!("/lyrics/playerSyncOffsets/{b}"))
                        .and_then(Value::as_f64)
                        .unwrap_or(0.0);
                    (b, val)
                })
                .collect(),
            custom_models: {
                let provider = self.value("lyrics.aiPreset").as_str().unwrap_or("deepseek").to_owned();
                self.custom_models_for(&provider)
            },
            max_fps_label: self.max_fps_display_label(),
            modal: self.modal.clone(),
            modal_offset: [0.0, 0.0],
            modal_glass: None,
            status_alpha: self.status_alpha,
            reset_armed: self
                .reset_confirm_until_ms
                .is_some_and(|t| self.last_tick_ms.unwrap_or(0.0) <= t),
            dragging_source_row: self.source_drag,
            source_drag_swell: self.source_drag_swell,
            source_drag_y: self.source_drag_y,
            source_row_offsets: self
                .source_row_offsets
                .iter()
                .map(|(&k, &(pos, _))| (k, pos))
                .collect(),
            tooltip: self.tooltip_target.and_then(|target| {
                let text = target.text()?;
                if self.tooltip_progress > 0.001 || self.tooltip_alpha > 0.005 {
                    Some(TooltipPresentation {
                        text,
                        anchor: self.tooltip_anchor,
                        cursor: self.tooltip_cursor,
                        progress: self.tooltip_progress,
                        alpha: self.tooltip_alpha,
                    })
                } else {
                    None
                }
            }),
            active_poll: crate::poll::global().active_poll(),
            poll_selected_option: {
                let cur = crate::poll::global().active_poll();
                match (cur.as_ref(), self.poll_selected_option.as_ref()) {
                    (Some(p), Some((pid, oid))) if pid == &p.id => Some(oid.clone()),
                    _ => None,
                }
            },
            poll_voted_option: crate::poll::global().active_poll().and_then(|p| {
                self.voted_poll_option(&p.id).map(str::to_string).or_else(|| {
                    matches!(
                        crate::poll::global().submit_state(),
                        crate::poll::PollSubmitState::Voted
                    )
                    .then(|| {
                        self.poll_selected_option
                            .as_ref()
                            .filter(|(pid, _)| pid == &p.id)
                            .map(|(_, oid)| oid.clone())
                            .unwrap_or_default()
                    })
                })
            }),
            poll_submitting: crate::poll::global().is_submitting(),
        }
    }
}
#[allow(clippy::too_many_arguments)]
pub fn paint(
    window: &mut gpui::Window,
    cx: &gpui::App,
    p: &Presentation,
    opacity: f32,
    feedback: impl Fn(u8) -> crate::player::interaction::Feedback,
    choice_feedback: impl Fn(u8) -> crate::player::interaction::Feedback,
    page_feedback: impl Fn(u8) -> crate::player::interaction::Feedback,
    dropdown_feedback: impl Fn(u8) -> crate::player::interaction::Feedback,
    close: crate::player::interaction::Feedback,
    modal_btns: [crate::player::interaction::Feedback; 2],
) {
    use crate::player::chrome;
    let r = p.rect;
    let c = Settings::content_for(p.kind, r);
    let color = |a| chrome::text(a * opacity);
    let close_box = Settings::close_rect_for(p.kind, r);
    let sw = Settings::sidebar_width_for(p.kind, r);
    if p.kind == SettingsKind::Application {
        let header_cy = close_box.centre().1;
        chrome::fill_round(window, r.x + sw - 1.0, r.y + 14.0, 0.85, (r.h - 28.0).max(16.0), 0.4, color(0.08));
        chrome::paint_text_box_centred(
            window,
            p.title,
            Box4::new(r.x + 12.0, header_cy - 10.0, (sw - 22.0).max(48.0), 20.0),
            13.,
            600.,
            color(0.55),
        );
        let page_label = p.pages.get(p.page).copied().unwrap_or(p.title);
        chrome::paint_text_vcentred(window, page_label, c.x + 2., header_cy, 17., 700., color(0.96));
        if p.page == 2 {
            let badge_label = p.active_mode_label;
            let title_w = chrome::measure(window, page_label, 17., 700.).0;
            let badge_w = chrome::measure(window, badge_label, 11., 580.).0 + 14.0;
            let bx = c.x + 2. + title_w + 10.;
            if bx + badge_w < close_box.x - 8.0 {
                let badge_r = Box4::new(bx, header_cy - 10.0, badge_w, 20.0);
                let fill_a = if chrome::is_light_theme() { 0.13 } else { 0.18 };
                let rim_a = if chrome::is_light_theme() { 0.32 } else { 0.40 };
                chrome::fill_round(
                    window,
                    badge_r.x,
                    badge_r.y,
                    badge_r.w,
                    badge_r.h,
                    6.,
                    chrome::accent_rgb(p.accent_hex, fill_a * opacity),
                );
                chrome::stroke_round(
                    window,
                    badge_r.x,
                    badge_r.y,
                    badge_r.w,
                    badge_r.h,
                    6.,
                    0.75,
                    chrome::accent_rgb(p.accent_hex, rim_a * opacity),
                );
                chrome::paint_text_box_centred(
                    window,
                    badge_label,
                    badge_r,
                    11.,
                    580.,
                    chrome::segmented_active_text(p.accent_hex, 0.96 * opacity),
                );
            }
        }
    } else {
        chrome::paint_text_vcentred(window, p.title, r.x + 18., close_box.centre().1, 17., 650., color(0.96));
    }
    if let Some((grect, surface, snapshot, hook)) = p.close_lens {
        window.paint_custom_surface_with_scene(
            gpui::Bounds {
                origin: gpui::point(gpui::px(grect.left as f32), gpui::px(grect.top as f32)),
                size: gpui::size(gpui::px(grect.width as f32), gpui::px(grect.height as f32)),
            },
            surface,
            snapshot,
            hook,
        );
    }
    chrome::paint_close_button_surface(window, close_box, close, 1.0);
    let icon_inset = if p.kind == SettingsKind::Application { 7. } else { 7. };
    let icon_sz = if p.kind == SettingsKind::Application { 14. } else { 16. };
    crate::player::icons::paint_elastic(
        window,
        cx,
        crate::player::icons::Icon::Close,
        Box4::new(close_box.x + icon_inset, close_box.y + icon_inset, icon_sz, icon_sz),
        color(0.78 + 0.22 * close.hover),
        close,
    );
    let swell = p.tab_swell.max(0.0);
    let is_app = p.kind == SettingsKind::Application;
    if !is_app {
        chrome::paint_segmented_well(
            window,
            p.tab_well_rect,
            11.0 + 1.5 * swell,
            opacity,
        );
    }
    let active_page_fb = page_feedback(p.page as u8);
    let lens_box = Box4::new(
        p.tab_lens_rect.x + active_page_fb.pull[0] * 0.35,
        p.tab_lens_rect.y + active_page_fb.pull[1] * 0.25,
        p.tab_lens_rect.w,
        p.tab_lens_rect.h,
    );
    let lens_radius = (lens_box.h * 0.5).max(if is_app { 10.0 } else { 9.5 } + 3.5 * swell);
    let (rest_alpha, _) = chrome::segmented_crossfade(swell);
    chrome::paint_segmented_rest_pill(window, lens_box, lens_radius, p.accent_hex, rest_alpha, opacity);
    let tab_font_sz = 13.0 * (1.0 + 0.08 * swell);
    let scaled_tab = |i: usize| {
        let b_base = Settings::tab_rect_for_kind(p.kind, r, i, p.pages.len());
        if is_app {
            let base_cy = r.y + 52.0 + (p.pages.len() as f32 * 38.0 - 4.0) * 0.5;
            let spread = p.tab_well_rect.h / (p.pages.len() as f32 * 38.0).max(1.0);
            let cy = base_cy + (b_base.centre().1 - base_cy) * spread;
            Box4::new(b_base.x, cy - b_base.h * 0.5, b_base.w, b_base.h)
        } else {
            let base_track_cx = r.x + r.w * 0.5;
            let spread = if r.w > 24.0 { p.tab_well_rect.w / (r.w - 20.0) } else { 1.0 };
            let cx = base_track_cx + (b_base.centre().0 - base_track_cx) * spread;
            Box4::new(cx - b_base.w * 0.5, b_base.y, b_base.w, b_base.h)
        }
    };
    let visual_page = if swell > 0.02 && !p.pages.is_empty() {
        let (lcx, lcy) = lens_box.centre();
        (0..p.pages.len())
            .min_by(|&a, &b| {
                let ta = scaled_tab(a).centre();
                let tb = scaled_tab(b).centre();
                let da = if is_app { (ta.1 - lcy).abs() } else { (ta.0 - lcx).abs() };
                let db = if is_app { (tb.1 - lcy).abs() } else { (tb.0 - lcx).abs() };
                da.total_cmp(&db)
            })
            .unwrap_or(p.page)
    } else {
        p.page
    };
    let canonical_tab_label_w = if is_app {
        chrome::measure(window, "外观", tab_font_sz, 600.).0
    } else {
        0.0
    };
    for (i, label) in p.pages.iter().enumerate() {
        let tab = scaled_tab(i);
        let tf = page_feedback(i as u8);
        if visual_page != i && (tf.hover > 0.01 || tf.press > 0.01) && swell < 0.1 {
            chrome::control_surface_alpha(window, tab, tf, false, opacity * 0.45);
        }
        let active_tab = visual_page == i;
        let text_color = if active_tab {
            chrome::segmented_active_text_blended(p.accent_hex, rest_alpha, 0.98 * opacity)
        } else {
            color(0.64 + 0.22 * tf.hover)
        };
        if is_app {
            let icon = match i {
                0 => crate::player::icons::Icon::Palette,
                1 => crate::player::icons::Icon::FusionCover,
                2 => crate::player::icons::Icon::Lyrics,
                3 => crate::player::icons::Icon::List,
                4 => crate::player::icons::Icon::TranslateOn,
                5 => crate::player::icons::Icon::WindowLayout,
                6 => crate::player::icons::Icon::Labs,
                _ => crate::player::icons::Icon::Info,
            };
            let icon_sz = (14.5 * (1.0 + 0.06 * swell)).round();
            let gap = 6.5_f32;
            let group_w = icon_sz + gap + canonical_tab_label_w;
            let group_x = (tab.x + (tab.w - group_w) * 0.5).round();
            let cy = tab.centre().1;
            let icon_r = Box4::new(
                group_x,
                (cy - icon_sz * 0.5).round(),
                icon_sz,
                icon_sz,
            );
            let icon_col = if active_tab {
                text_color
            } else {
                color(0.56 + 0.24 * tf.hover)
            };
            crate::player::icons::paint(window, cx, icon, icon_r, icon_col);
            chrome::paint_text_vcentred(
                window,
                label,
                group_x + icon_sz + gap,
                cy - 0.5,
                tab_font_sz,
                if active_tab { 600. } else { 520. },
                text_color,
            );
        } else {
            chrome::paint_text_box_centred(
                window,
                label,
                tab,
                tab_font_sz,
                if active_tab { 600. } else { 520. },
                text_color,
            );
        }
    }
    if swell > 0.005 {
        if let Some((grect, surface, snapshot, hook)) = p.tab_lens_glass {
            window.paint_custom_surface_with_scene(
                gpui::Bounds {
                    origin: gpui::point(gpui::px(grect.left as f32), gpui::px(grect.top as f32)),
                    size: gpui::size(gpui::px(grect.width as f32), gpui::px(grect.height as f32)),
                },
                surface,
                snapshot,
                hook,
            );
        } else {
            chrome::paint_segmented_lens(window, lens_box, lens_radius, p.tab_swell, active_page_fb, opacity);
        }
    }
    let page_mask = gpui::ContentMask {
        bounds: gpui::bounds(
            gpui::point(gpui::px(c.x - 4.0), gpui::px(c.y)),
            gpui::size(gpui::px(c.w + 8.0), gpui::px(c.h)),
        ),
    };
    let in_about = p.kind == SettingsKind::Application && p.page == 7;
    if p.outgoing_rows.is_empty() || p.page_progress >= 1.0 {
        window.with_content_mask(Some(page_mask), |window| {
            paint_page_rows(
                window,
                cx,
                p,
                &p.rows,
                in_about,
                c.y,
                c.bottom(),
                0.0,
                0.0,
                opacity,
                &feedback,
                &choice_feedback,
            );
        });
    } else {
        let t = 1.0 - (1.0 - p.page_progress.clamp(0.0, 1.0)).powi(3);
        let dir = p.page_dir as f32;
        let (dx_out, dy_out, dx_in, dy_in) = if p.kind == SettingsKind::Application {
            let travel = (c.h * 0.14).clamp(28.0, 64.0);
            (0.0, -dir * travel * t, 0.0, dir * travel * (1.0 - t))
        } else {
            let travel = (c.w * 0.28).clamp(48.0, 110.0);
            (-dir * travel * t, 0.0, dir * travel * (1.0 - t), 0.0)
        };
        let out_alpha = opacity * (1.0 - t * 1.15).clamp(0.0, 1.0);
        let in_alpha = opacity * t.clamp(0.0, 1.0);
        let out_about = p.kind == SettingsKind::Application && p.outgoing_page == Some(7);
        if out_alpha > 0.01 {
            window.with_content_mask(Some(page_mask.clone()), |window| {
                let no_fb = |_: u8| crate::player::interaction::Feedback::default();
                paint_page_rows(
                    window,
                    cx,
                    p,
                    &p.outgoing_rows,
                    out_about,
                    c.y,
                    c.bottom(),
                    dx_out,
                    dy_out,
                    out_alpha,
                    &no_fb,
                    &no_fb,
                );
            });
        }
        if in_alpha > 0.01 {
            window.with_content_mask(Some(page_mask), |window| {
                paint_page_rows(
                    window,
                    cx,
                    p,
                    &p.rows,
                    in_about,
                    c.y,
                    c.bottom(),
                    dx_in,
                    dy_in,
                    in_alpha,
                    &feedback,
                    &choice_feedback,
                );
            });
        }
    }
    if p.max_scroll > 0.5 {
        let fraction = (p.scroll / p.max_scroll).clamp(0.0, 1.0);
        let track_y = c.y + 4.0;
        let track_h = (c.h - 8.0).max(20.0);
        let thumb = (track_h * track_h / (track_h + p.max_scroll)).clamp(24.0, track_h);
        chrome::fill_round(
            window,
            r.right() - 7.0,
            track_y + fraction * (track_h - thumb),
            2.4,
            thumb,
            1.2,
            color(0.24),
        );
    }
    if !p.status.is_empty() && p.status_alpha > 0.005 {
        let ta = (p.status_alpha * opacity).clamp(0.0, 1.0);
        chrome::paint_toast_pill_in(window, r, 12.0, p.status.as_str(), p.accent_hex, ta);
    }
    if let Some(d) = &p.dropdown {
        if let Some((_grect, surface, snapshot, hook)) = d.glass {
            crate::player::ui_v2::paint_overlay_glass(
                window,
                d.rect,
                crate::player::ui_v2::OverlayGlassHandle {
                    surface,
                    snapshot,
                    hook,
                    backing_size: None,
                },
            );
        } else {
            crate::player::ui_v2::paint_embedded_dwm_card(
                window,
                d.rect,
                14.0,
                oly_ui::glass::GlassRole::Popover,
                chrome::theme_mode(),
                opacity,
            );
        }
        let inner_mask = gpui::ContentMask {
            bounds: gpui::Bounds {
                origin: gpui::point(gpui::px(d.rect.x + 2.0), gpui::px(d.rect.y + 4.0)),
                size: gpui::size(gpui::px((d.rect.w - 4.0).max(1.0)), gpui::px((d.rect.h - 8.0).max(1.0))),
            },
        };
        window.with_content_mask(Some(inner_mask), |window| {
            for (opt_i, key, label, opt_r, selected, _is_custom) in &d.options {
                if opt_r.bottom() < d.rect.y || opt_r.y > d.rect.bottom() {
                    continue;
                }
                let swatch_hex = if d.is_color {
                    key.strip_prefix('#').and_then(|h| u32::from_str_radix(h, 16).ok())
                } else {
                    None
                };
                let style = oly_ui::chrome::MenuRowStyle {
                    radius: 9.0,
                    font_size: 12.0,
                    icon_size: if swatch_hex.is_some() { 11.0 } else { 0.0 },
                    icon_inset: 10.0,
                    label_inset: if swatch_hex.is_some() { 27.0 } else { 10.0 },
                    interactive: true,
                    selected: false,
                    danger: false,
                    trailing: if *selected {
                        oly_ui::chrome::MenuRowTrailing::Checkmark
                    } else {
                        oly_ui::chrome::MenuRowTrailing::None
                    },
                };
                chrome::paint_menu_row(
                    window,
                    *opt_r,
                    label,
                    dropdown_feedback(*opt_i as u8),
                    p.accent_hex,
                    opacity,
                    style,
                    |window, icon_r, _| {
                        if let Some(hex) = swatch_hex {
                            chrome::fill_round(
                                window,
                                icon_r.x,
                                icon_r.y,
                                icon_r.w,
                                icon_r.h,
                                icon_r.h * 0.5,
                                chrome::accent_rgb(hex, 0.96 * opacity),
                            );
                        }
                    },
                );
            }
        });
        if let Some((track, thumb, _)) = d.scrollbar_rects() {
            let press = d.scrollbar_press.clamp(0.0, 1.0);
            let rest = oly_ui::scrollbar::rest_line(track, thumb, d.scrollbar_hovered);
            if press > 0.01 {
                let w = rest.w + (6.4 - rest.w) * press;
                let h = thumb.h + 3.0 * press;
                let x = track.x + (track.w - w) * 0.5;
                let y = (thumb.y - 1.5 * press).clamp(track.y, (track.bottom() - h).max(track.y));
                let r = w * 0.5;
                chrome::fill_round(window, x, y, w, h, r, color(0.32 + 0.24 * press));
                chrome::stroke_round(window, x, y, w, h, r, 0.75, color(0.42 * press));
            } else {
                let alpha = if d.scrollbar_hovered { 0.44 } else { 0.26 };
                chrome::fill_round(window, rest.x, rest.y, rest.w, rest.h, rest.w * 0.5, color(alpha));
            }
        }
    }
    if let Some(modal) = &p.modal {
        let (box_r, f1, f2, cancel, save) = Settings::modal_rects_with_offset(r, modal, p.modal_offset);
        if let Some((_grect, surface, snapshot, hook)) = p.modal_glass {
            crate::player::ui_v2::paint_overlay_glass(
                window,
                box_r,
                crate::player::ui_v2::OverlayGlassHandle {
                    surface,
                    snapshot,
                    hook,
                    backing_size: None,
                },
            );
        } else {
            crate::player::ui_v2::paint_embedded_dwm_card(
                window,
                box_r,
                16.0,
                oly_ui::glass::GlassRole::Modal,
                chrome::theme_mode(),
                opacity,
            );
        }
        if matches!(modal, SettingsModal::PrivacyPolicy) {
            chrome::paint_text(window, "隐私条款", box_r.x + 18.0, box_r.y + 15.0, 15.0, 650.0, color(0.95));
            let clauses = [
                ("1. 零遥测与本地存储", "本软件不含任何自有统计、埋点或数据上报服务器。所有设置、歌词与翻译缓存、偏移记录、自定义歌词及翻译 API Key 仅存储在本地（默认位于 AppData\\OverLyrics，可在设置中自定义目录）。"),
                ("2. 媒体信息与本地音频分析", "通过 Windows SMTC 读取当前播放曲目与进度，仅用于本地展示与匹配歌词；开启节拍律动时仅在内存中通过 WASAPI 环回分析实时振幅，不录音、不落盘、不上传。"),
                ("3. 第三方网络服务", "检索歌词与封面时会向您启用的公开词源（酷狗、网易云、QQ 音乐、LRCLIB、AMLL 等）发送曲目与歌手信息；启用翻译时会向您选定的翻译服务发送歌词文本。"),
                ("4. 控制权与开源透明", "您可随时在设置中关闭词源、清理缓存或删除本地配置目录。本项目完全开源，所有行为公开可审计。"),
            ];
            let max_w = (box_r.w - 36.0).max(120.0);
            let max_y = cancel.y - 10.0;
            let mut cy = box_r.y + 44.0;
            for (heading, body) in clauses {
                if cy + 14.0 > max_y { break; }
                chrome::paint_text(window, heading, box_r.x + 18.0, cy, 12.0, 650.0, color(0.92));
                cy += 17.0;
                for line in wrap_modal_lines(window, body, max_w, 11.2, 450.0) {
                    if cy + 13.0 > max_y { break; }
                    chrome::paint_text(window, &line, box_r.x + 18.0, cy, 11.2, 450.0, color(0.72));
                    cy += 15.0;
                }
                cy += 6.0;
            }
            chrome::paint_glass_button(window, cancel, "关闭", p.accent_hex, true, false, modal_btns[0], opacity);
            return;
        }
        let (title, l1, ph1, f1_field, f1_secret, f1_active, l2, ph2, f2_field, f2_active) = match modal {
            SettingsModal::CustomModel { draft, .. } => (
                "添加自定义模型",
                "模型 API 名称",
                "例如 gpt-5-mini",
                draft,
                false,
                true,
                "",
                "",
                None,
                false,
            ),
            SettingsModal::AppleMusicToken { draft } => (
                "手动连接 Apple Music",
                "Media-User-Token（music.apple.com Cookie）",
                "粘贴 media-user-token",
                draft,
                true,
                true,
                "",
                "",
                None,
                false,
            ),
            SettingsModal::ArtistAlias { from, to, focus } => (
                "添加歌手名映射",
                "原始歌手名（播放器显示）",
                "例如 Yanzi Sun",
                from,
                false,
                *focus == 0,
                "目标歌手名（用于匹配歌词）",
                "例如 孙燕姿",
                Some(to),
                *focus == 1,
            ),
            SettingsModal::PrivacyPolicy => unreachable!(),
        };
        chrome::paint_text(window, title, box_r.x + 16.0, box_r.y + 15.0, 14.5, 650.0, color(0.95));
        chrome::paint_text(window, l1, f1.x + 2.0, f1.y - 16.5, 11.5, 580.0, color(0.62));
        chrome::paint_glass_input_selectable(
            window,
            f1,
            ph1,
            &f1_field.text,
            f1_secret,
            f1_active,
            p.caret_visible,
            f1_field.caret(),
            f1_field.selection(),
            p.accent_hex,
            opacity,
        );
        if let (Some(f2_rect), Some(field2)) = (f2, f2_field) {
            chrome::paint_text(window, l2, f2_rect.x + 2.0, f2_rect.y - 16.5, 11.5, 580.0, color(0.62));
            chrome::paint_glass_input_selectable(
                window,
                f2_rect,
                ph2,
                &field2.text,
                false,
                f2_active,
                p.caret_visible,
                field2.caret(),
                field2.selection(),
                p.accent_hex,
                opacity,
            );
        }
        if matches!(modal, SettingsModal::AppleMusicToken { .. }) {
            chrome::paint_text(
                window,
                "不会获取？可前往官网查看教程",
                f1.x + 2.0,
                f1.bottom() + 9.0,
                11.0,
                450.0,
                color(0.58),
            );
        }
        chrome::paint_glass_button(window, cancel, "取消", p.accent_hex, false, false, modal_btns[0], opacity);
        chrome::paint_glass_button(window, save, "保存", p.accent_hex, true, false, modal_btns[1], opacity);
    }
    if p.modal.is_none() && p.dropdown.is_none() {
        if let Some(ref tip) = p.tooltip {
            paint_settings_tooltip(window, p.rect, tip, p.accent_hex, opacity);
        }
    }
}

fn paint_settings_tooltip(
    window: &mut gpui::Window,
    bounds: Box4,
    tip: &TooltipPresentation,
    accent_hex: u32,
    opacity: f32,
) {
    use crate::player::chrome;
    use gpui::{Hsla, PathBuilder, point, px, rgb};

    if tip.alpha < 0.5 && tip.progress > 0.001 {
        let ring_a = ((1.0 - tip.alpha * 2.0).clamp(0.0, 1.0)) * opacity;
        let radius = 7.5_f32;
        let cx = (tip.cursor.0 + 16.0).clamp(bounds.x + radius + 4.0, bounds.right() - radius - 4.0);
        let cy = (tip.cursor.1 + 16.0).clamp(bounds.y + radius + 4.0, bounds.bottom() - radius - 4.0);
        let segs = 32usize;
        let mut track = PathBuilder::stroke(px(2.0));
        for i in 0..=segs {
            let ang = -std::f32::consts::FRAC_PI_2 + (i as f32 / segs as f32) * std::f32::consts::TAU;
            let pt = point(px(cx + radius * ang.cos()), px(cy + radius * ang.sin()));
            if i == 0 {
                track.move_to(pt);
            } else {
                track.line_to(pt);
            }
        }
        if let Ok(path) = track.build() {
            window.paint_path(path, chrome::text(0.18 * ring_a));
        }
        let arc_segs = ((tip.progress * segs as f32).ceil() as usize).clamp(1, segs);
        let mut arc = PathBuilder::stroke(px(2.2));
        for i in 0..=arc_segs {
            let frac = (i as f32 / arc_segs as f32) * tip.progress;
            let ang = -std::f32::consts::FRAC_PI_2 + frac * std::f32::consts::TAU;
            let pt = point(px(cx + radius * ang.cos()), px(cy + radius * ang.sin()));
            if i == 0 {
                arc.move_to(pt);
            } else {
                arc.line_to(pt);
            }
        }
        if let Ok(path) = arc.build() {
            window.paint_path(path, Hsla::from(rgb(accent_hex)).opacity(0.95 * ring_a));
        }
    }

    if tip.alpha > 0.01 {
        let ta = tip.alpha * opacity;
        let max_text_w = 248.0_f32;
        let font_sz = 11.5_f32;
        let line_h = 16.5_f32;
        let lines = wrap_modal_lines(window, tip.text, max_text_w, font_sz, 450.0);
        if lines.is_empty() {
            return;
        }
        let widest = lines
            .iter()
            .map(|l| chrome::measure(window, l, font_sz, 450.0).0)
            .fold(0.0_f32, f32::max);
        let pad_x = 12.0_f32;
        let pad_y = 9.0_f32;
        let card_w = (widest + pad_x * 2.0).min(max_text_w + pad_x * 2.0);
        let card_h = lines.len() as f32 * line_h + pad_y * 2.0 - 2.0;
        let (mut x, mut y) = if let Some(anchor) = tip.anchor {
            let ax = anchor.centre().0 - card_w * 0.5;
            let above_y = anchor.y - card_h - 8.0;
            let ay = if above_y >= bounds.y + 10.0 {
                above_y
            } else {
                (anchor.bottom() + 8.0).min(bounds.bottom() - card_h - 10.0)
            };
            (ax, ay)
        } else {
            let ay = tip.cursor.1 - card_h - 14.0;
            (
                tip.cursor.0 + 12.0,
                if ay >= bounds.y + 10.0 {
                    ay
                } else {
                    (tip.cursor.1 + 18.0).min(bounds.bottom() - card_h - 10.0)
                },
            )
        };
        x = x.clamp(bounds.x + 10.0, (bounds.right() - card_w - 10.0).max(bounds.x + 10.0));
        y = y.clamp(bounds.y + 10.0, (bounds.bottom() - card_h - 10.0).max(bounds.y + 10.0));
        let light = chrome::is_light_theme();
        let bg = if light {
            Hsla::from(rgb(0xF6F7FA)).opacity(0.96 * ta)
        } else {
            Hsla::from(rgb(0x242428)).opacity(0.96 * ta)
        };
        let border = if light {
            Hsla::from(rgb(0x000000)).opacity(0.12 * ta)
        } else {
            Hsla::from(rgb(0xFFFFFF)).opacity(0.16 * ta)
        };
        let shadow = Hsla::from(rgb(0x000000)).opacity(if light { 0.14 } else { 0.36 } * ta);
        chrome::fill_round(window, x, y + 3.0, card_w, card_h, 10.0, shadow);
        chrome::fill_round(window, x, y, card_w, card_h, 10.0, bg);
        chrome::stroke_round(window, x, y, card_w, card_h, 10.0, 1.0, border);
        let text_col = chrome::text(0.90 * ta);
        for (i, line) in lines.iter().enumerate() {
            chrome::paint_text(
                window,
                line,
                x + pad_x,
                y + pad_y + i as f32 * line_h,
                font_sz,
                450.0,
                text_col,
            );
        }
    }
}

pub(super) fn wrap_modal_lines(window: &mut gpui::Window, text: &str, max_w: f32, size: f32, weight: f32) -> Vec<String> {
    let mut lines = Vec::new();
    let mut cur = String::new();
    for ch in text.chars() {
        cur.push(ch);
        if crate::player::chrome::measure(window, &cur, size, weight).0 > max_w && cur.chars().count() > 1 {
            if let Some(last) = cur.pop() {
                lines.push(cur);
                cur = String::from(last);
            }
        }
    }
    if !cur.is_empty() {
        lines.push(cur);
    }
    lines
}
