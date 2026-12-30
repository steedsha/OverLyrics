//! Control hover/elastic feedback, liquid lenses, and glass slot reclamation.

use super::layout::ChromeLayout;
use super::panels::PanelFrameState;
use super::*;

pub(super) struct LensFrameState {
    pub(super) feedback_pending: bool,
    pub(super) chrome_visible: bool,
    pub(super) lyric_hover: Option<(Box4, f32)>,
    pub(super) scroll_line: Option<(Box4, f32)>,
    pub(super) button_lens: Option<(Hot, PlanPanel, Box4, Feedback)>,
    pub(super) slider_lens: Option<PlanPanel>,
    pub(super) mode_bar_lens: Option<(Box4, f32, Option<PlanPanel>)>,
    pub(super) cover_bar_lens: Option<(Box4, f32, Option<PlanPanel>)>,
}

impl PlayerView {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn step_feedback_and_lenses(
        &mut self,
        m: &model::Metrics,
        render_mode: Mode,
        chrome_alpha: f32,
        lyrics_alpha: f32,
        dt: f64,
        scale: f32,
        amll_out: Option<&crate::player::amll_bridge::AmllPaintOutput>,
        plan_rows: &[PlanRow],
        cl: &ChromeLayout,
        pf: &mut PanelFrameState,
        mut hot: Vec<(Hot, Box4)>,
        window: &mut Window,
    ) -> LensFrameState {
        let [cap_pin, cap_min, cap_fs, cap_close] = cl.cap_rects;
        if self.settings_host.is_some() {
            hot.retain(|(h, _)| {
                matches!(
                    h,
                    Hot::SettingsClose
                        | Hot::SettingsPage(_)
                        | Hot::SettingSlider(_)
                        | Hot::SettingChoice(_)
                        | Hot::DropdownOption(_)
                        | Hot::ModalCancel
                        | Hot::ModalSave
                )
            });
        }
        self.panel_bounds.clear();
        self.panel_bounds.extend(pf.panels.iter().map(|p| {
            Box4::new(
                p.rect.left as f32,
                p.rect.top as f32,
                p.rect.width as f32,
                p.rect.height as f32,
            )
        }));
        let hovered = self
            .cursor
            .and_then(|(x, y)| pointer_hit(&hot, &self.panel_bounds, x, y));
        self.feedback.retain(|(h, _)| hot.iter().any(|(key, _)| key == h));
        self.elastic.retain(|(h, _)| hot.iter().any(|(key, _)| key == h));
        let mut feedback_pending = false;
        let raw_delta = self.press_gesture.delta();
        for &(key, r) in &hot {
            let value = if let Some(idx) = self.feedback.iter().position(|(h, _)| *h == key) {
                &mut self.feedback[idx].1
            } else {
                self.feedback.push((key, Feedback::default()));
                &mut self.feedback.last_mut().expect("pushed feedback").1
            };
            let held = self.pressed == Some(key);
            feedback_pending |= value.step(hovered == Some(key), held, dt);
            let response = if let Some(idx) = self.elastic.iter().position(|(h, _)| *h == key) {
                &mut self.elastic[idx].1
            } else {
                self.elastic.push((key, Elastic::default()));
                &mut self.elastic.last_mut().expect("pushed elastic").1
            };
            response.step(raw_delta, held, dt);
            value.pull = response.pull();
            value.squeeze = response.squeeze();
            value.press = response.pressure();
            if let Some((x, y)) = self.cursor {
                value.focus = [
                    ((x - r.x) / r.w.max(1.0) * 2.0 - 1.0).clamp(-1.5, 1.5),
                    ((y - r.y) / r.h.max(1.0) * 2.0 - 1.0).clamp(-1.5, 1.5),
                ];
            }
            feedback_pending |= response.pending();
        }
        self.switch_rubbers
            .retain(|(h, _)| hot.iter().any(|(k, _)| k == h));
        for (key, rubber) in &mut self.switch_rubbers {
            feedback_pending |= rubber.step(dt);
            if let Some((_, row_r)) = hot.iter().find(|(h, _)| h == key) {
                let base_track = match *key {
                    Hot::SmartTranslation(_) => {
                        Box4::new(row_r.right() - 34.0, row_r.y + 1.5, 34.0, 19.0)
                    }
                    _ => oly_ui::details::switch_track(*row_r),
                };
                let container = self
                    .panel_bounds
                    .iter()
                    .rev()
                    .find(|b| b.contains(row_r.centre().0, row_r.centre().1))
                    .copied()
                    .map(|b| {
                        Box4::new(
                            b.x + 4.0,
                            b.y + 4.0,
                            (b.w - 8.0).max(8.0),
                            (b.h - 8.0).max(8.0),
                        )
                    })
                    .unwrap_or_else(|| {
                        Box4::new(
                            4.0,
                            4.0,
                            (m.win_w - 8.0).max(8.0),
                            (m.win_h - 8.0).max(8.0),
                        )
                    });
                let (clamped_pull, clamped_sq) = rubber.clamped_pull_squeeze(base_track, container);
                if let Some((_, fb)) = self.feedback.iter_mut().find(|(h, _)| h == key) {
                    fb.pull = clamped_pull;
                    fb.squeeze = clamped_sq;
                }
            }
        }
        let portrait_record_vis = render_mode == Mode::Lyrics
            && (1.0 - self.portrait_morph.position().clamp(0.0, 1.0) as f32) > 0.005;
        let chrome_visible = !self.wp.active
            && (!matches!(render_mode, Mode::Lyrics | Mode::Album)
                || self.compact_chrome_alpha > 0.005
                || portrait_record_vis);
        let lyrics_fusion = self.is_lyrics_fusion(render_mode);
        let hover_bottom = if render_mode == Mode::Lyrics && chrome_visible {
            if lyrics_fusion {
                (m.progress.y - 18.0 * m.ui_scale).min(m.lyric_viewport.bottom())
            } else {
                (m.lyric_viewport.bottom() - 164.0 * m.ui_scale).max(m.lyric_viewport.y)
            }
        } else {
            m.lyric_viewport.bottom()
        };
        let hover_viewport = Box4::new(
            m.lyric_viewport.x,
            m.lyric_viewport.y,
            m.lyric_viewport.w,
            (hover_bottom - m.lyric_viewport.y).max(0.),
        );
        let hovered_lyric = if amll_out.is_some()
            || lyrics_alpha <= 0.01
            || (self.source == Source::Live && !self.can_seek_live())
        {
            None
        } else {
            self.cursor
                .filter(|&(x, y)| {
                    hover_viewport.contains(x, y)
                        && hovered.is_none()
                        && !self.panel_bounds.iter().any(|b| b.contains(x, y))
                })
                .and_then(|(x, y)| {
                    plan_rows
                        .iter()
                        .rev()
                        .filter_map(|r| r.hover_region)
                        .find(|(_, b)| b.contains(x, y))
                        .map(|(i, _)| i)
                })
        };
        feedback_pending |= self.lyric_hover.step(hovered_lyric, dt);
        let lyric_hover = if amll_out.is_some() {
            None
        } else {
            self.lyric_hover.index.and_then(|i| {
                plan_rows
                    .iter()
                    .filter_map(|r| r.hover_region)
                    .find(|(j, _)| *j == i)
                    .map(|(_, b)| {
                        (
                            b,
                            self.lyric_hover.alpha
                                * self.display.hover_bg_alpha
                                * chrome_alpha
                                * lyrics_alpha,
                        )
                    })
            })
        };
        if lyrics_alpha > 0.01 {
            let orig_len = hot.len();
            if let Some(amll) = amll_out {
                for &(idx, b) in &amll.row_hits {
                    let x0 = b.x.max(hover_viewport.x);
                    let y0 = b.y.max(hover_viewport.y);
                    let x1 = b.right().min(hover_viewport.right());
                    let y1 = b.bottom().min(hover_viewport.bottom());
                    if x1 > x0 && y1 > y0 {
                        hot.push((Hot::LyricRow(idx), Box4::new(x0, y0, x1 - x0, y1 - y0)));
                    }
                }
            } else {
                for (idx, b) in plan_rows.iter().filter_map(|r| r.hover_region) {
                    let x0 = b.x.max(hover_viewport.x);
                    let y0 = b.y.max(hover_viewport.y);
                    let x1 = b.right().min(hover_viewport.right());
                    let y1 = b.bottom().min(hover_viewport.bottom());
                    if x1 > x0 && y1 > y0 {
                        hot.push((Hot::LyricRow(idx), Box4::new(x0, y0, x1 - x0, y1 - y0)));
                    }
                }
            }
            let added = hot.len() - orig_len;
            if added > 0 {
                hot.rotate_right(added);
            }
        }
        self.hot = hot;
        if !pf.panels.is_empty() {
            self.qa.panels_painted += 1;
        }

        let fb_of = |key: Hot| {
            self.feedback
                .iter()
                .find(|(h, _)| *h == key)
                .map(|(_, f)| *f)
                .unwrap_or_default()
        };
        let scroll_line = if cl.reveal {
            if cl.thumb_held || cl.pressure > 0.02 {
                let shape = oly_ui::scrollbar::held_shape(
                    cl.chrome.scroll_thumb.h,
                    cl.pressure,
                    self.thumb_elastic.pull(),
                );
                Some((
                    Box4::new(
                        cl.chrome.scroll_track.x - 14.0 + shape.x,
                        cl.chrome.scroll_thumb.y - 10.0 + shape.y,
                        shape.w,
                        shape.h,
                    ),
                    (0.32 - 0.12 * cl.pressure).max(0.16),
                ))
            } else {
                let hovered_thumb = hovered == Some(Hot::Thumb);
                Some((
                    oly_ui::scrollbar::rest_line(
                        cl.chrome.scroll_track,
                        cl.chrome.scroll_thumb,
                        hovered_thumb,
                    ),
                    if hovered_thumb { 0.56 } else { 0.26 } * lyrics_alpha,
                ))
            }
        } else {
            None
        };
        let close_box = pf
            .settings_paint
            .as_ref()
            .map(|sp| Settings::close_rect_for(sp.kind, sp.rect));
        let active_btn = if self.press_gesture.dragged() {
            self.pressed.and_then(|pressed_key| {
                let rect = match pressed_key {
                    Hot::Play if self.settings_host.is_none() && chrome_visible => Some(cl.chrome.play),
                    Hot::Prev if self.settings_host.is_none() && chrome_visible => Some(cl.chrome.prev),
                    Hot::Next if self.settings_host.is_none() && chrome_visible => Some(cl.chrome.next),
                    Hot::More if self.settings_host.is_none() && chrome_visible => Some(cl.chrome.more),
                    Hot::Volume
                        if self.settings_host.is_none()
                            && chrome_visible
                            && self.tool.mode() != Some(Mode::Mini) =>
                    {
                        Some(cl.chrome.volume)
                    }
                    Hot::TranslateToggle
                        if self.settings_host.is_none()
                            && chrome_visible
                            && cl.chrome.translate_toggle.w > 0.0
                            && cl.chrome.translate_toggle.h > 0.0 =>
                    {
                        Some(cl.chrome.translate_toggle)
                    }
                    Hot::LyricsToggle
                        if self.settings_host.is_none()
                            && chrome_visible
                            && cl.chrome.lyrics_toggle.w > 0.0
                            && cl.chrome.lyrics_toggle.h > 0.0 =>
                    {
                        Some(cl.chrome.lyrics_toggle)
                    }
                    Hot::SettingsClose => close_box,
                    Hot::WindowPin
                        if self.settings_host.is_none() && self.window_controls_alpha > 0.02 =>
                    {
                        Some(cap_pin)
                    }
                    Hot::WindowMinimize
                        if self.settings_host.is_none() && self.window_controls_alpha > 0.02 =>
                    {
                        Some(cap_min)
                    }
                    Hot::WindowFullscreen
                        if self.settings_host.is_none() && self.window_controls_alpha > 0.02 =>
                    {
                        Some(cap_fs)
                    }
                    Hot::WindowClose
                        if self.settings_host.is_none() && self.window_controls_alpha > 0.02 =>
                    {
                        Some(cap_close)
                    }
                    Hot::WindowModeToggle
                        if self.settings_host.is_none()
                            && self.window_controls_alpha > 0.02
                            && cl.mode_bar.expand <= 0.05 =>
                    {
                        Some(cl.mode_bar.toggle)
                    }
                    Hot::AlbumReturn
                        if self.settings_host.is_none()
                            && self.window_controls_alpha > 0.02
                            && render_mode == Mode::Album
                            && !self.mode_bar_open =>
                    {
                        Some(cl.album_ret)
                    }
                    _ => None,
                }?;
                if rect.w <= 0.0 || rect.h <= 0.0 {
                    return None;
                }
                let fb = fb_of(pressed_key);
                (fb.press > 0.02).then_some((pressed_key, rect, fb))
            })
        } else {
            None
        };
        let mut active_slider_knob: Option<(Box4, Feedback)> = None;
        if let Some(sp) = &pf.settings_paint {
            for (i, item, row) in &sp.rows {
                if let Some((min, max, _)) = item.control.slider_bounds() {
                    let sf = fb_of(Hot::SettingSlider(*i as u8));
                    if sf.press > 0.04 {
                        let v = sp.values[item.key].as_f64().unwrap_or(min);
                        let frac = ((v - min) / (max - min)).clamp(0.0, 1.0) as f32;
                        let (tx, ty, tw) = Settings::slider_track_geom(*item, *row);
                        let kr = chrome::slider_knob_rect(
                            tx,
                            ty,
                            tw,
                            frac,
                            sf,
                        );
                        active_slider_knob = Some((kr, sf));
                        break;
                    }
                }
            }
        }
        let active_page_fb = pf
            .settings_paint
            .as_ref()
            .map(|sp| fb_of(Hot::SettingsPage(sp.page as u8)))
            .unwrap_or_default();
        let close_fb = fb_of(Hot::WindowClose);
        let close_hover_lens = self.settings_host.is_none()
            && active_btn.is_none()
            && self.window_controls_alpha > 0.02
            && (close_fb.hover > 0.01 || close_fb.press > 0.01);
        let more_dock_gpu = self.settings_host.is_none()
            && self.more_dock_expand > 0.85
            && pf
                .panels
                .iter()
                .any(|p| p.kind == PanelKind::More && p.glass.is_some());
        let capsule_hover_lens = (active_btn.is_none() && !close_hover_lens && self.settings_host.is_none())
            .then(|| {
                let mode_bar_gpu = cl.mode_bar.expand > 0.85 && self.glass.mode_bar.is_some();
                let cover_bar_gpu =
                    self.cover_bar_motion.content_alpha() > 0.85 && self.glass.cover_bar.is_some();
                self.hot
                    .iter()
                    .filter_map(|&(hk, r)| {
                        let eligible = (more_dock_gpu
                            && matches!(
                                hk,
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
                            ))
                            || (mode_bar_gpu
                                && matches!(
                                    hk,
                                    Hot::WindowModeToggle
                                        | Hot::WindowModeDesktop
                                        | Hot::WindowModeWallpaper
                                ))
                            || (cover_bar_gpu && matches!(hk, Hot::CoverQuickMotion));
                        if !eligible || r.w <= 0.0 || r.h <= 0.0 {
                            return None;
                        }
                        let fb = fb_of(hk);
                        let level = fb.hover.max(fb.press);
                        (level > 0.01).then_some((hk, r, fb, level))
                    })
                    .max_by(|a, b| a.3.total_cmp(&b.3))
                    .map(|(hk, r, fb, _)| (hk, r, fb))
            })
            .flatten();
        let mut button_lens: Option<(Hot, PlanPanel, Box4, Feedback)> = None;
        let lens_target = active_btn
            .or_else(|| close_hover_lens.then_some((Hot::WindowClose, cap_close, close_fb)))
            .or(capsule_hover_lens);
        if let Some((hot_key, r, bf)) = lens_target {
            let is_close_btn = hot_key == Hot::WindowClose;
            let is_more_dock_btn = matches!(
                hot_key,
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
                    | Hot::WindowModeDesktop
                    | Hot::WindowModeWallpaper
                    | Hot::CoverQuickMotion
            ) || (hot_key == Hot::WindowModeToggle && cl.mode_bar.expand > 0.05);
            let press = bf.press.clamp(0.0, 1.0);
            let scale_btn = if is_close_btn && press <= 0.02 {
                1.0 + 0.06 * bf.hover
            } else if is_more_dock_btn {
                1.0 + 0.03 * bf.hover + 0.045 * press
            } else {
                (0.90 + 0.14 * press).max(0.85)
            };
            let squeeze_k = if is_more_dock_btn { 0.45 } else { 0.72 };
            let pull_k = if is_more_dock_btn { 0.35 } else { 0.55 };
            let lw = r.w * scale_btn * (1.0 + bf.squeeze[0] * squeeze_k);
            let lh = r.h * scale_btn * (1.0 + bf.squeeze[1] * squeeze_k);
            let cx_b = r.x + r.w * 0.5 + bf.pull[0] * pull_k;
            let cy_b = r.y + r.h * 0.5 + bf.pull[1] * pull_k;
            let lens_box = Box4::new(cx_b - lw * 0.5, cy_b - lh * 0.5, lw, lh);
            // Size the reusable ButtonLens from the button's static bounds quantized to
            // 32px buckets (min 128px) instead of elastic `lw`/`lh`, avoiding per-hover
            // destruction/recreation of the lens textures.
            let base_dim = (r.w.max(r.h) * 1.65 + 32.0).ceil().max(128.0);
            let backing_dim = ((base_dim as u32).next_multiple_of(32)) as f32;
            let lens_size = (backing_dim as f64, backing_dim as f64);
            if self.ensure_glass(window, PanelKind::ButtonLens, lens_size, scale) {
                let left = (cx_b - backing_dim * 0.5)
                    .round()
                    .clamp(0.0, (m.win_w - backing_dim).max(0.0));
                let top = (cy_b - backing_dim * 0.5)
                    .round()
                    .clamp(0.0, (m.win_h - backing_dim).max(0.0));
                if let Some(panel) = self.glass.button_lens.as_mut() {
                    let local_x = (lens_box.x - left).max(0.0) as f64 * scale as f64;
                    let local_y = (lens_box.y - top).max(0.0) as f64 * scale as f64;
                    let local_w = lw as f64 * scale as f64;
                    let local_h = lh as f64 * scale as f64;
                    let radius = lw.min(lh) as f64 * 0.5 * scale as f64;
                    panel.set_shape(
                        GlassRect {
                            left: local_x,
                            top: local_y,
                            width: local_w,
                            height: local_h,
                        },
                        radius,
                    );
                    let lens_alpha = if is_close_btn {
                        let ht = (bf.hover * 0.85 + press * 0.15).clamp(0.0, 1.0);
                        panel.set_tint(
                            [0.90, 0.17, 0.22],
                            (0.42 + 0.18 * ht) as f64,
                            [1.0, 0.76, 0.78, 0.62],
                            [0.55, 0.08, 0.10, 0.28],
                        );
                        let swell_c = (bf.hover * 0.45 + press * 0.48).clamp(0.0, 0.98);
                        let lens_alpha = (self.window_controls_alpha
                            * (0.90 * bf.hover).max(press * 1.15))
                        .clamp(0.0, 0.96);
                        panel.set_lens_liquid(scale, lens_alpha, swell_c, false);
                        lens_alpha
                    } else if is_more_dock_btn {
                        let light_overlay =
                            self.display.theme_mode.overlay_mode() == model::ThemeMode::Light;
                        panel.set_tint(
                            [0.98, 0.99, 1.0],
                            if light_overlay { 0.10 } else { 0.04 },
                            [1.0, 1.0, 1.0, 0.46],
                            [0.72, 0.80, 0.94, 0.16],
                        );
                        let swell_m = (bf.hover * 0.52 + press * 0.48).clamp(0.0, 1.0);
                        let owner_alpha = match hot_key {
                            Hot::WindowModeToggle
                            | Hot::WindowModeDesktop
                            | Hot::WindowModeWallpaper => {
                                self.window_controls_alpha * cl.mode_bar.expand
                            }
                            Hot::CoverQuickMotion => self.cover_bar_motion.content_alpha(),
                            _ => self.more_dock_expand,
                        };
                        let lens_alpha = (owner_alpha
                            * (bf.hover * 0.88).max(press * 1.10))
                        .clamp(0.0, 0.94);
                        panel.set_lens_liquid(scale, lens_alpha, swell_m, false);
                        lens_alpha
                    } else {
                        panel.set_tint(
                            [0.97, 0.985, 1.0],
                            0.04,
                            [1.0, 1.0, 1.0, 0.42],
                            [0.60, 0.68, 0.82, 0.16],
                        );
                        let swell_b = (press * 0.85).clamp(0.0, 1.0);
                        let lens_alpha = (press * 1.15).clamp(0.0, 0.96);
                        panel.set_lens_liquid(scale, lens_alpha, swell_b, false);
                        lens_alpha
                    };
                    panel.set_light([(0.38 + bf.focus[0] * 0.25).clamp(0.0, 1.0), 0.16, 0.92]);
                    let btn_glass = crate::player::ui_v2::OverlayGlassHandle {
                        surface: panel.surface(),
                        snapshot: panel.snapshot(),
                        hook: panel.hook(),
                        backing_size: None,
                    };
                    let p = PlanPanel {
                        content_alpha: 1.0,
                        surface_alpha: lens_alpha,
                        kind: PanelKind::ButtonLens,
                        rect: GlassRect {
                            left: left as f64,
                            top: top as f64,
                            width: lens_size.0,
                            height: lens_size.1,
                        },
                        glass: Some(btn_glass),
                    };
                    if hot_key == Hot::SettingsClose {
                        if let Some(sp) = pf.settings_paint.as_mut() {
                            sp.close_lens =
                                Some((p.rect, btn_glass.surface, btn_glass.snapshot, btn_glass.hook));
                        }
                    } else {
                        button_lens = Some((hot_key, p, lens_box, bf));
                    }
                }
            }
        }
        let mut slider_lens = None;
        if let Some((kr, sf)) = active_slider_knob {
            let lens_size = (40.0, 40.0);
            if self.ensure_glass(window, PanelKind::SliderLens, lens_size, scale) {
                let (cx, cy) = kr.centre();
                let left = (cx - 20.0).round();
                let top = (cy - 20.0).round();
                if let Some(panel) = self.glass.slider_lens.as_mut() {
                    let local_x = (kr.x - left).max(0.0) as f64 * scale as f64;
                    let local_y = (kr.y - top).max(0.0) as f64 * scale as f64;
                    let local_w = kr.w as f64 * scale as f64;
                    let local_h = kr.h as f64 * scale as f64;
                    let radius = kr.w.min(kr.h) as f64 * 0.5 * scale as f64;
                    panel.set_shape(
                        GlassRect {
                            left: local_x,
                            top: local_y,
                            width: local_w,
                            height: local_h,
                        },
                        radius,
                    );
                    let lens_alpha = (sf.press * 1.15).clamp(0.0, 0.92);
                    panel.set_liquid(scale * 1.25, lens_alpha, 1.0);
                    panel.set_light([
                        (0.35 + sf.focus[0] * 0.25).clamp(0.0, 1.0),
                        0.18,
                        0.88,
                    ]);
                    slider_lens = Some(PlanPanel {
                        content_alpha: 1.0,
                        surface_alpha: lens_alpha,
                        kind: PanelKind::SliderLens,
                        rect: GlassRect {
                            left: left as f64,
                            top: top as f64,
                            width: lens_size.0,
                            height: lens_size.1,
                        },
                        glass: Some(crate::player::ui_v2::OverlayGlassHandle {
                            surface: panel.surface(),
                            snapshot: panel.snapshot(),
                            hook: panel.hook(),
                            backing_size: None,
                        }),
                    });
                }
            }
        }

        let mut mode_bar_lens = None;
        if cl.mode_bar.expand > 0.01 && !self.wp.active && self.settings_host.is_none() {
            let track = cl.mode_bar.seg_well;
            let cell_w = track.w / 3.0;
            let pad = 1.5_f32;
            let slot_w = (cell_w - 2.0 * pad).max(16.0);
            let slot_idx = pf.active_mode_u8.unwrap_or(0) as usize;
            let slot_x = pad + slot_idx as f32 * cell_w;
            let held = matches!(self.pressed, Some(Hot::WindowModeItem(_)));
            if pf.active_mode_u8.is_some() || held || self.mode_lens.is_dragging() {
                self.mode_lens.step(slot_x, slot_w, held, dt);
                let mode_hot = if let Some(Hot::WindowModeItem(k)) = self.pressed {
                    Some(Hot::WindowModeItem(k))
                } else {
                    pf.active_mode_u8.map(Hot::WindowModeItem)
                };
                let mode_fb = mode_hot
                    .and_then(|key| self.feedback.iter().find(|(h, _)| *h == key).map(|(_, f)| *f))
                    .unwrap_or_default();
                // SegmentedLens tracks cursor_x directly; zeroing elastic pull/squeeze prevents
                // off-axis cursor drags from yanking the droplet out of the capsule or over the divider.
                let lens_fb = Feedback {
                    pull: [0.0, 0.0],
                    squeeze: [0.0, 0.0],
                    ..mode_fb
                };
                let raw_rect = self.mode_lens.rect(
                    track.x,
                    track.y + pad,
                    (track.h - 2.0 * pad).max(12.0),
                    lens_fb,
                );
                let lens_rect = chrome::SegmentedLens::clamp_horizontal_lens(
                    raw_rect,
                    track,
                    slot_w,
                    cl.mode_bar.bar.x - 4.0,
                    cl.mode_bar.desktop.x - 1.0,
                    cl.mode_bar.bar.h + 6.0,
                );
                let swell = self.mode_lens.swell();
                let lens_alpha = (self.window_controls_alpha
                    * ((cl.mode_bar.expand - 0.14) / 0.86).clamp(0.0, 1.0))
                .clamp(0.0, 1.0);
                let glass = if swell > 0.005 && lens_alpha > 0.05 {
                    self.build_segmented_lens_glass(
                        window,
                        PanelKind::SegmentedLens,
                        lens_rect,
                        swell,
                        lens_alpha,
                        lens_fb,
                        scale,
                        false,
                    )
                } else {
                    None
                };
                mode_bar_lens = Some((lens_rect, swell, glass));
            }
        }
        let mut cover_bar_lens = None;
        if let Some(g) = cl.cover_quick_pill {
            if !self.wp.active && self.settings_host.is_none() {
                let track = g.seg_well;
                let cell_w = track.w / g.seg_count.max(1) as f32;
                let pad = 1.5_f32;
                let slot_w = (cell_w - 2.0 * pad).max(16.0);
                let active_slot: usize = if !self.display.show_cover && g.seg_count >= 3 {
                    2
                } else if self.display.cover_layout == model::CoverLayout::Classic {
                    0
                } else {
                    1
                };
                let slot_x = pad + active_slot as f32 * cell_w;
                let held = matches!(self.pressed, Some(Hot::CoverQuickSeg(_)));
                self.cover_lens.step(slot_x, slot_w, held, dt);
                let cover_hot = if let Some(Hot::CoverQuickSeg(k)) = self.pressed {
                    Hot::CoverQuickSeg(k)
                } else {
                    Hot::CoverQuickSeg(active_slot as u8)
                };
                let cover_fb = self
                    .feedback
                    .iter()
                    .find(|(h, _)| *h == cover_hot)
                    .map(|(_, f)| *f)
                    .unwrap_or_default();
                let lens_fb = Feedback {
                    pull: [0.0, 0.0],
                    squeeze: [0.0, 0.0],
                    ..cover_fb
                };
                let raw_rect = self.cover_lens.rect(
                    track.x,
                    track.y + pad,
                    (track.h - 2.0 * pad).max(12.0),
                    lens_fb,
                );
                let lens_rect = chrome::SegmentedLens::clamp_horizontal_lens(
                    raw_rect,
                    track,
                    slot_w,
                    g.pill.x - 4.0,
                    g.motion.x - 1.0,
                    g.pill.h + 6.0,
                );
                let swell = self.cover_lens.swell();
                let lens_alpha = self.cover_bar_motion.content_alpha().clamp(0.0, 1.0);
                let glass = if swell > 0.005 && lens_alpha > 0.05 && mode_bar_lens.as_ref().is_none_or(|(_, _, g)| g.is_none()) {
                    self.build_segmented_lens_glass(
                        window,
                        PanelKind::SegmentedLens,
                        lens_rect,
                        swell,
                        lens_alpha,
                        lens_fb,
                        scale,
                        false,
                    )
                } else {
                    None
                };
                cover_bar_lens = Some((lens_rect, swell, glass));
            }
        }
        if let Some(sp) = pf.settings_paint.as_mut() {
            let settings_alpha = self.panel_motion[3].content_alpha();
            if sp.tab_swell > 0.005 {
                let vertical = sp.kind == settings::SettingsKind::Application;
                if let Some(panel) = self.build_segmented_lens_glass(
                    window,
                    PanelKind::TabLens,
                    sp.tab_lens_rect,
                    sp.tab_swell,
                    settings_alpha,
                    active_page_fb,
                    scale,
                    vertical,
                ) {
                    if let Some(g) = panel.glass {
                        sp.tab_lens_glass = Some((panel.rect, g.surface, g.snapshot, g.hook));
                    }
                }
            }
            if let Some((&seg_key, seg)) = sp
                .segmented
                .iter()
                .filter(|(_, s)| s.swell > 0.005)
                .max_by(|a, b| a.1.swell.total_cmp(&b.1.swell))
            {
                let lens_rect = seg.lens_rect;
                let swell = seg.swell;
                let seg_fb = sp
                    .rows
                    .iter()
                    .find(|(_, item, _)| item.key == seg_key)
                    .map(|(idx, _, _)| {
                        let key = Hot::SettingChoice(*idx as u8);
                        self.feedback
                            .iter()
                            .find(|(h, _)| *h == key)
                            .map(|(_, f)| *f)
                            .unwrap_or_default()
                    })
                    .unwrap_or_default();
                if let Some(panel) = self.build_segmented_lens_glass(
                    window,
                    PanelKind::SegmentedLens,
                    lens_rect,
                    swell,
                    settings_alpha,
                    seg_fb,
                    scale,
                    false,
                ) {
                    if let (Some(seg_mut), Some(g)) = (sp.segmented.get_mut(seg_key), panel.glass) {
                        seg_mut.glass = Some((panel.rect, g.surface, g.snapshot, g.hook));
                    }
                }
            }
        }

        LensFrameState {
            feedback_pending,
            chrome_visible,
            lyric_hover,
            scroll_line,
            button_lens,
            slider_lens,
            mode_bar_lens,
            cover_bar_lens,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn reclaim_unused_glass_slots(
        &mut self,
        window: &mut Window,
        island_glass_panel: Option<&PlanPanel>,
        mode_bar_glass: Option<&PlanPanel>,
        cover_bar_glass: Option<&PlanPanel>,
        scroll_glass: Option<&PlanPanel>,
        slider_lens: Option<&PlanPanel>,
        button_lens: Option<&(Hot, PlanPanel, Box4, Feedback)>,
        seg_lens_active: bool,
        settings_paint: Option<&settings::Presentation>,
    ) {
        if !self.panel_motion[0].visible() && self.more_dock_expand <= 0.01 {
            if let Some(mut old) = self.glass.more.take() {
                old.destroy(window);
            }
            if let Some(mut old) = self.glass.more_tools.take() {
                old.destroy(window);
            }
        } else if self.more_dock_page != crate::player::ui_v2::more_menu::MoreDockPage::Lyrics
            || self.manual_search.open
        {
            if let Some(mut old) = self.glass.more_tools.take() {
                old.destroy(window);
            }
        }
        if !self.panel_motion[1].visible() {
            if let Some(mut old) = self.glass.volume.take() {
                old.destroy(window);
            }
        }
        if !self.panel_motion[2].visible() {
            if let Some(mut old) = self.glass.picker.take() {
                old.destroy(window);
            }
        }
        if !self.panel_motion[3].visible() {
            if let Some(mut old) = self.glass.settings.take() {
                old.destroy(window);
            }
            if let Some(mut old) = self.glass.dropdown.take() {
                old.destroy(window);
            }
        } else if self.settings.open_choice.is_none() && self.settings.modal.is_none() {
            if let Some(mut old) = self.glass.dropdown.take() {
                old.destroy(window);
            }
        }
        if island_glass_panel.is_none() {
            if let Some(mut old) = self.glass.island.take() {
                old.destroy(window);
            }
        }
        if mode_bar_glass.is_none() {
            if let Some(mut old) = self.glass.mode_bar.take() {
                old.destroy(window);
            }
        }
        if cover_bar_glass.is_none() {
            if let Some(mut old) = self.glass.cover_bar.take() {
                old.destroy(window);
            }
        }
        if scroll_glass.is_none() {
            if let Some(mut old) = self.glass.thumb.take() {
                old.destroy(window);
            }
        }
        if slider_lens.is_none() {
            if let Some(mut old) = self.glass.slider_lens.take() {
                old.destroy(window);
            }
        }
        let idle_scratch_ttl = std::time::Duration::from_secs(2);
        let close_lens_used = settings_paint.is_some_and(|sp| sp.close_lens.is_some());
        if button_lens.is_none() && !close_lens_used {
            // Keep the compact bucketed ButtonLens BGRA8 surface reusable across button
            // hovers and release its RGBA16F blur scratch once idle for >2s.
            if let Some(panel) = self.glass.button_lens.as_mut() {
                panel.maybe_release_idle_scratch(idle_scratch_ttl);
            }
        }
        let seg_lens_used = seg_lens_active
            || self.panel_motion[0].visible()
            || self.panel_motion[3].visible()
            || settings_paint.is_some_and(|sp| sp.segmented.values().any(|s| s.glass.is_some()));
        if !seg_lens_used {
            if let Some(mut old) = self.glass.segmented_lens.take() {
                old.destroy(window);
            }
        } else if let Some(panel) = self.glass.segmented_lens.as_mut() {
            panel.maybe_release_idle_scratch(idle_scratch_ttl);
        }
        let tab_lens_used = self.panel_motion[3].visible()
            || settings_paint.is_some_and(|sp| sp.tab_lens_glass.is_some());
        if !tab_lens_used {
            if let Some(mut old) = self.glass.tab_lens.take() {
                old.destroy(window);
            }
        } else if let Some(panel) = self.glass.tab_lens.as_mut() {
            panel.maybe_release_idle_scratch(idle_scratch_ttl);
        }
    }
}
