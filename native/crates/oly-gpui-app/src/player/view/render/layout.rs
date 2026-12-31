//! Per-frame springs, layout interpolation, chrome geometry, and base hit rects.

use super::*;

pub(super) struct FrameSprings {
    pub(super) metrics: model::Metrics,
    pub(super) fusion_lyrics_x: f32,
    pub(super) cover_vis: f32,
    pub(super) cover_scale: f32,
    pub(super) fusion_mix_raw: f32,
    pub(super) lyrics_fusion_morph: f32,
    pub(super) center_t: f32,
    pub(super) lyrics_alpha: f32,
    pub(super) portrait_morph: f32,
    pub(super) cover_swipe_x: f32,
}

pub(super) struct ChromeLayout {
    pub(super) chrome: Chrome,
    pub(super) hot: Vec<(Hot, Box4)>,
    pub(super) window_auto_hide: bool,
    pub(super) nocover_island: bool,
    pub(super) island_plan: Option<(Box4, f32)>,
    pub(super) reveal: bool,
    pub(super) thumb_held: bool,
    pub(super) pressure: f32,
    pub(super) scroll_glass: Option<PlanPanel>,
    pub(super) fold_box: Box4,
    pub(super) compact_fold_allowed: bool,
    pub(super) cap_allowed: bool,
    pub(super) cap_hovered: bool,
    pub(super) cap_rects: [Box4; 4],
    pub(super) mode_bar: ModeBarLayout,
    pub(super) cover_quick_pill: Option<CoverQuickPillLayout>,
    pub(super) album_ret: Box4,
}

/// Horizontal space reserved on the right of Title/Artist in Portrait Record state
/// (`34px` Volume + `4px` gap + `34px` More − `6px` optical right overhang + `10px` text gap).
pub(in crate::player::view) const PORTRAIT_RECORD_META_AUX_RESERVE: f32 = 76.0;
pub(in crate::player::view) const PORTRAIT_RECORD_AUX_OPTICAL_SHIFT: f32 = 6.0;

pub(in crate::player::view) fn portrait_lyrics_controls(
    m: &model::Metrics,
    portrait_morph: f32,
) -> (Box4, Box4, Box4, Box4, Box4) {
    let s = m.ui_scale;
    let tb = m.toolbar;
    let t = portrait_morph.clamp(0.0, 1.0);
    let lerp = |a: f32, b: f32| a + (b - a) * t;
    let lerp_box = |a: Box4, b: Box4| {
        Box4::new(
            lerp(a.x, b.x),
            lerp(a.y, b.y),
            lerp(a.w, b.w),
            lerp(a.h, b.h),
        )
    };

    let cy = tb.y + tb.h * 0.5;
    let cx_mid = tb.x + tb.w * 0.5;

    let meta_cy = m.cover_meta_top + 22.0 * s;
    let rec_aux = 34.0 * s;
    let rec_aux_gap = 4.0 * s;
    // Shift More slightly past cover.right() so the 3-dot glyph aligns optically with cover & timestamp right edge.
    let more_rec = Box4::new(
        m.wide_left + m.column + PORTRAIT_RECORD_AUX_OPTICAL_SHIFT * s - rec_aux,
        meta_cy - rec_aux * 0.5,
        rec_aux,
        rec_aux,
    );
    let vol_rec = Box4::new(
        more_rec.x - rec_aux_gap - rec_aux,
        meta_cy - rec_aux * 0.5,
        rec_aux,
        rec_aux,
    );

    let lyr_aux = 36.0 * s;
    let edge_pad = 4.0 * s;
    let vol_lyr = Box4::new(tb.x + edge_pad, cy - lyr_aux * 0.5, lyr_aux, lyr_aux);
    let more_lyr = Box4::new(
        tb.right() - edge_pad - lyr_aux,
        cy - lyr_aux * 0.5,
        lyr_aux,
        lyr_aux,
    );

    let rec_step = (tb.w * 0.29).clamp(68.0 * s, 96.0 * s);
    let step = lerp(rec_step, 66.0 * s);
    let play_w = lerp(66.0 * s, 56.0 * s);
    let play_h = lerp(60.0 * s, 52.0 * s);
    let skip_w = lerp(58.0 * s, 44.0 * s);
    let skip_h = lerp(52.0 * s, 44.0 * s);

    let volume = lerp_box(vol_rec, vol_lyr);
    let prev = Box4::new(cx_mid - step - skip_w * 0.5, cy - skip_h * 0.5, skip_w, skip_h);
    let play = Box4::new(cx_mid - play_w * 0.5, cy - play_h * 0.5, play_w, play_h);
    let next = Box4::new(cx_mid + step - skip_w * 0.5, cy - skip_h * 0.5, skip_w, skip_h);
    let more = lerp_box(more_rec, more_lyr);
    (volume, prev, play, next, more)
}

impl PlayerView {
    pub(super) fn forward_pending_settings_actions(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.motion_art.needs_clear {
            self.motion_art.needs_clear = false;
            self.clear_motion_surface(window);
        }
        if self.settings.open
            && (self.settings.modal.is_some() || self.settings.editing_key.is_some())
            && !self.focus.is_focused(window)
        {
            window.focus(&self.focus, cx);
        }
        if self.settings_host.is_none()
            && (self.settings.open || self.children.settings_child.is_some())
        {
            self.settings.current_track_artist = self
                .live
                .as_ref()
                .and_then(|l| l.track.as_ref())
                .map(oly_engine::strings::primary_artist)
                .unwrap_or_default();
        }
        if let Some(action) = self.settings.pending_action.take() {
            let child_poll_sels = self.settings.poll_selections.clone();
            let child_poll_target = self.settings.poll_submit_target.take();
            if let Some(host) = self.settings_host.as_mut() {
                let parent = host.parent.clone();
                if let Ok((status, reset_cfg)) = parent.update(cx, |p, cx| {
                    if action == "action.submitPollVote" {
                        p.settings.poll_selections = child_poll_sels;
                        p.settings.poll_submit_target = child_poll_target;
                    }
                    let res = p.execute_settings_action(action);
                    cx.notify();
                    res
                }) {
                    if let Some(fresh) = reset_cfg {
                        self.settings.config = fresh.clone();
                        host.last_config = fresh;
                        self.sync_profile_display();
                    }
                    if !status.is_empty() {
                        self.settings.status = status;
                    }
                }
            } else {
                let (status, _) = self.execute_settings_action(action);
                if !status.is_empty() {
                    self.settings.status = status;
                }
            }
        }
        if let Some(token) = self.settings.pending_apple_token.take() {
            if let Some(host) = self.settings_host.as_mut() {
                let parent = host.parent.clone();
                if let Ok(status) = parent.update(cx, |p, cx| {
                    let s = p.start_apple_music_token_verify(token);
                    cx.notify();
                    s
                }) {
                    self.settings.status = status;
                }
            } else {
                self.settings.status = self.start_apple_music_token_verify(token);
            }
        }
        if let Some(changed_artist) = self.settings.alias_changed_artist.take() {
            if let Some(host) = self.settings_host.as_ref() {
                let _ = host.parent.update(cx, |p, cx| {
                    p.notify_artist_alias_changed(&changed_artist);
                    cx.notify();
                });
            } else {
                self.notify_artist_alias_changed(&changed_artist);
            }
        }
    }

    pub(super) fn step_cover_and_fusion_springs(
        &mut self,
        render_mode: Mode,
        dt: f64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> FrameSprings {
        let has_active_cover = self.has_active_cover();
        let effective_fusion = self.display.uses_fusion() && has_active_cover;
        let target_morph = if self.playing { 1.0 } else { 0.0 };
        let target_cover_scale = if !has_active_cover {
            // Keep idle placeholder flush with title, progress rail, and transport bar.
            1.0
        } else if render_mode == Mode::Lyrics {
            if self.playing { 1.0 } else { 0.84 }
        } else if self.playing || effective_fusion {
            1.0
        } else {
            0.74
        };
        let target_cover_vis = if self.display.show_cover { 1.0 } else { 0.0 };
        let target_fusion_mix = if effective_fusion { 1.0 } else { 0.0 };
        let target_lyrics_fusion = if self.is_lyrics_fusion(Mode::Lyrics) { 1.0 } else { 0.0 };
        let in_compact_lyrics_morph = self
            .active_compact_morph
            .is_some_and(|cm| cm.mini_lyrics_t().is_some() || cm.album_lyrics_t().is_some());
        let snap_springs = self.frames <= 1 || self.cfg.capture_rgba.is_some();
        if snap_springs || (self.cfg.capture_rgba.is_some() && !self.playing) {
            self.play_morph = crate::player::interaction::state_icon_spring(target_morph);
            self.cover_scale_spring.set_position(target_cover_scale);
            self.cover_vis_spring.set_position(target_cover_vis);
            self.fusion_mix_spring.set_position(target_fusion_mix);
            self.lyrics_fusion_morph.set_position(target_lyrics_fusion);
            self.lyrics_fusion_morph.set_target_position(target_lyrics_fusion);
            if render_mode != Mode::Lyrics && !in_compact_lyrics_morph {
                self.portrait_target = 1.0;
                self.portrait_morph.set_position(1.0);
                self.portrait_morph.set_target_position(1.0);
            }
            self.cover_swipe_spring.set_position(0.0);
            self.cover_swipe_spring.set_target_position(0.0);
        } else {
            self.play_morph.set_target_position(target_morph);
            self.play_morph.update(dt / 1000.0);
            self.cover_scale_spring.set_target_position(target_cover_scale);
            self.cover_scale_spring.update(dt / 1000.0);
            self.cover_vis_spring.set_target_position(target_cover_vis);
            self.cover_vis_spring.update(dt / 1000.0);
            self.fusion_mix_spring.set_target_position(target_fusion_mix);
            self.fusion_mix_spring.update(dt / 1000.0);
            if render_mode == Mode::Lyrics || in_compact_lyrics_morph {
                self.lyrics_fusion_morph.set_target_position(target_lyrics_fusion);
                self.lyrics_fusion_morph.update(dt / 1000.0);
            } else {
                self.lyrics_fusion_morph.set_position(target_lyrics_fusion);
                self.lyrics_fusion_morph.set_target_position(target_lyrics_fusion);
            }
            if render_mode == Mode::Lyrics {
                self.portrait_morph.set_target_position(self.portrait_target);
                self.portrait_morph.update(dt / 1000.0);
            } else if !in_compact_lyrics_morph {
                self.portrait_target = 1.0;
                self.portrait_morph.set_position(1.0);
                self.portrait_morph.set_target_position(1.0);
            }
            if !matches!(
                self.portrait_drag.map(|d| d.axis),
                Some(PortraitDragAxis::HorizontalSwipe)
            ) {
                self.cover_swipe_spring.set_target_position(0.0);
                self.cover_swipe_spring.update(dt / 1000.0);
            }
        }

        let lyrics_fusion_morph = self.lyrics_fusion_morph.position().clamp(0.0, 1.0) as f32;
        let portrait_morph = if render_mode == Mode::Lyrics {
            self.portrait_morph.position().clamp(0.0, 1.0) as f32
        } else {
            1.0
        };
        let cover_swipe_x = if render_mode == Mode::Window {
            self.cover_swipe_spring.position().clamp(-180.0, 180.0) as f32
        } else {
            0.0
        };

        let mut m = self.metrics_for_mode(render_mode, window, cx);
        let cover_vis = if render_mode == Mode::Window {
            self.cover_vis_spring.position().clamp(0.0, 1.0) as f32
        } else if self.display.show_cover {
            1.0
        } else {
            0.0
        };
        let cover_scale = if render_mode == Mode::Window {
            self.cover_scale_spring.position().clamp(0.5, 1.15) as f32
        } else if render_mode == Mode::Lyrics {
            let s = self.cover_scale_spring.position().clamp(0.5, 1.15) as f32;
            1.0 + (s - 1.0) * (1.0 - portrait_morph)
        } else {
            1.0
        };
        let fusion_mix_raw = if render_mode == Mode::Window {
            self.fusion_mix_spring.position().clamp(0.0, 1.0) as f32
        } else if render_mode == Mode::Lyrics && lyrics_fusion_morph > 0.001 {
            let pm_fade = oly_ui::color::smoothstep01(((portrait_morph - 0.20) / 0.75).clamp(0.0, 1.0));
            lyrics_fusion_morph * pm_fade
        } else {
            0.0
        };
        if render_mode == Mode::Lyrics && lyrics_fusion_morph > 0.001 && lyrics_fusion_morph < 0.999 {
            let m_c = model::compact_metrics(m.win_w, m.win_h, true, &self.display);
            let m_f = model::compact_lyrics_fusion_metrics(m.win_w, m.win_h, &self.display);
            let t = lyrics_fusion_morph;
            let lerp_f = |a: f32, b: f32| a + (b - a) * t;
            let lerp_box = |a: Box4, b: Box4| {
                Box4::new(
                    lerp_f(a.x, b.x),
                    lerp_f(a.y, b.y),
                    lerp_f(a.w, b.w),
                    lerp_f(a.h, b.h),
                )
            };
            m.wide_left = lerp_f(m_c.wide_left, m_f.wide_left);
            m.column = lerp_f(m_c.column, m_f.column);
            m.cover_meta_top = lerp_f(m_c.cover_meta_top, m_f.cover_meta_top);
            m.progress = lerp_box(m_c.progress, m_f.progress);
            m.toolbar = lerp_box(m_c.toolbar, m_f.toolbar);
            m.lyric_viewport = lerp_box(m_c.lyric_viewport, m_f.lyric_viewport);
            m.lyrics = model::lyric_content(m.lyric_viewport, m.font, m.win_w, &self.display);
            m.feather_px = lerp_f(m_c.feather_px, m_f.feather_px);
            m.anchor_px = lerp_f(m_c.anchor_px, m_f.anchor_px);
            // Keep the 56px Classic cover card alive while `fusion_mix_raw` crossfades it out.
            m.cover = m_c.cover;
            m.art_height = m_c.art_height;
        }
        if render_mode == Mode::Lyrics && portrait_morph < 0.999 {
            let m_rec = model::compact_lyrics_record_metrics(m.win_w, m.win_h, &self.display);
            let t = portrait_morph;
            let lerp_f = |a: f32, b: f32| a + (b - a) * t;
            let lerp_box = |a: Box4, b: Box4| {
                Box4::new(
                    lerp_f(a.x, b.x),
                    lerp_f(a.y, b.y),
                    lerp_f(a.w, b.w),
                    lerp_f(a.h, b.h),
                )
            };
            m.wide_left = lerp_f(m_rec.wide_left, m.wide_left);
            m.column = lerp_f(m_rec.column, m.column);
            m.cover_meta_top = lerp_f(m_rec.cover_meta_top, m.cover_meta_top);
            m.progress = lerp_box(m_rec.progress, m.progress);
            m.toolbar = lerp_box(m_rec.toolbar, m.toolbar);
            if lyrics_fusion_morph > 0.5 {
                // In Fusion Lyrics state the full-bleed GPU pass takes over the cover; keep the
                // centered square card anchored while it crossfades out into the Fusion poster.
                m.cover = m_rec.cover;
                m.art_height = m_rec.art_height;
            } else {
                m.cover = lerp_box(m_rec.cover, m.cover);
                m.art_height = m.cover.h;
            }
        }
        let mut fusion_lyrics_x = m.lyric_viewport.x;
        if render_mode == Mode::Window
            && fusion_mix_raw > 0.001
            && fusion_mix_raw < 0.999
            && self.display.show_cover
        {
            let vp_size = window.viewport_size();
            let (vw, vh) = (f32::from(vp_size.width), f32::from(vp_size.height));
            let screen = cx
                .primary_display()
                .map(|d| {
                    let b = d.bounds();
                    (f32::from(b.size.width), f32::from(b.size.height))
                })
                .unwrap_or((vw, vh));
            let mut d_classic = self.display;
            d_classic.cover_layout = model::CoverLayout::Classic;
            let mut d_fusion = self.display;
            d_fusion.cover_layout = model::CoverLayout::Fusion;
            let mc = model::metrics(vw, vh, screen, window.is_fullscreen(), &d_classic);
            let mf = model::metrics(vw, vh, screen, window.is_fullscreen(), &d_fusion);
            // Keep Fusion's optical extension cut anchored to the target Fusion layout so
            // Classic <-> Fusion gliding never sweeps `live_cut_x` across the cover and flickers.
            fusion_lyrics_x = mf.lyric_viewport.x;
            let t = fusion_mix_raw;
            let lerp_f = |a: f32, b: f32| a + (b - a) * t;
            let lerp_box = |a: Box4, b: Box4| {
                Box4::new(
                    lerp_f(a.x, b.x),
                    lerp_f(a.y, b.y),
                    lerp_f(a.w, b.w),
                    lerp_f(a.h, b.h),
                )
            };
            // Smoothly glide controls and lyrics between Classic and Fusion while
            // keeping the Classic cover card square and keeping target wrap width steady.
            m.wide_left = lerp_f(mc.wide_left, mf.wide_left);
            m.column = lerp_f(mc.column, mf.column);
            m.ui_scale = lerp_f(mc.ui_scale, mf.ui_scale);
            let card_drift_x = (mf.wide_left - mc.wide_left) * 0.35 * t;
            m.cover = Box4::new(mc.cover.x + card_drift_x, mc.cover.y, mc.cover.w, mc.cover.h);
            m.art_height = mc.art_height;
            m.cover_meta_top = lerp_f(mc.cover_meta_top, mf.cover_meta_top);
            m.progress = lerp_box(mc.progress, mf.progress);
            m.toolbar = lerp_box(mc.toolbar, mf.toolbar);
            let target_lx = if effective_fusion { mf.lyrics.x } else { mc.lyrics.x };
            let cur_lx = lerp_f(mc.lyrics.x, mf.lyrics.x);
            let dx = cur_lx - target_lx;
            m.lyric_viewport.x += dx;
            m.lyrics.x += dx;
        }
        if render_mode == Mode::Window && cover_vis > 0.001 && cover_vis < 0.999 {
            let vp_size = window.viewport_size();
            let (vw, vh) = (f32::from(vp_size.width), f32::from(vp_size.height));
            let screen = cx
                .primary_display()
                .map(|d| {
                    let b = d.bounds();
                    (f32::from(b.size.width), f32::from(b.size.height))
                })
                .unwrap_or((vw, vh));
            let mut d_on = self.display;
            d_on.show_cover = true;
            let mut d_off = self.display;
            d_off.show_cover = false;
            let m_on = model::metrics(vw, vh, screen, window.is_fullscreen(), &d_on);
            let m_off = model::metrics(vw, vh, screen, window.is_fullscreen(), &d_off);
            let lx = m_off.lyrics.x + (m_on.lyrics.x - m_off.lyrics.x) * cover_vis;
            let lw = m_off.lyrics.w + (m_on.lyrics.w - m_off.lyrics.w) * cover_vis;
            m.lyric_viewport = Box4::new(lx, m_on.lyrics.y, lw, m_on.lyrics.h);
            m.lyrics = model::lyric_content(
                m.lyric_viewport,
                m.font,
                vw / m.ui_scale.max(0.25),
                &self.display,
            );
            m.art_height = m_on.art_height;
            let slide_left = -(1.0 - cover_vis) * (m_on.cover.w * 0.48 + m_on.wide_left);
            let col_slide = slide_left;
            m.cover = Box4::new(
                m_on.cover.x + slide_left,
                m_on.cover.y,
                m_on.cover.w,
                m_on.cover.h,
            );
            m.cover_meta_top = m_on.cover_meta_top;
            m.progress = Box4::new(
                m_on.progress.x + col_slide,
                m_on.progress.y,
                m_on.progress.w,
                m_on.progress.h,
            );
            m.toolbar = Box4::new(
                m_on.toolbar.x + col_slide,
                m_on.toolbar.y,
                m_on.toolbar.w,
                m_on.toolbar.h,
            );
        }
        let center_target = if render_mode == Mode::Window && self.lyrics_hidden() {
            1.0
        } else {
            0.0
        };
        if snap_springs {
            self.lyrics_center.set_position(center_target);
            self.lyrics_reveal_alpha = if (render_mode == Mode::Window && self.lyrics_hidden())
                || (render_mode == Mode::Lyrics && (self.lyrics_hidden() || self.rows.is_empty()))
            {
                0.0
            } else {
                1.0
            };
        } else {
            self.lyrics_center.set_target_position(center_target);
            self.lyrics_center.update(dt / 1000.0);
        }
        let center_t = if render_mode == Mode::Window {
            self.lyrics_center.position().clamp(0.0, 1.0) as f32
        } else {
            0.0
        };
        if !snap_springs && matches!(render_mode, Mode::Window | Mode::Lyrics) {
            let reveal_target = if render_mode == Mode::Window {
                if !self.lyrics_hidden()
                    && !self.presence.pending_idle_lyrics_clear
                    && center_t <= 0.03
                {
                    1.0
                } else {
                    0.0
                }
            } else if !self.lyrics_hidden()
                && !self.presence.pending_idle_lyrics_clear
                && !self.rows.is_empty()
            {
                1.0
            } else {
                0.0
            };
            let duration_ms = if reveal_target > 0.5 { 240.0 } else { 180.0 };
            self.lyrics_reveal_alpha = model::step_opacity(
                self.lyrics_reveal_alpha,
                reveal_target,
                dt,
                duration_ms,
                false,
            );
        } else if !matches!(render_mode, Mode::Window | Mode::Lyrics) {
            self.lyrics_reveal_alpha = if self.presence.pending_idle_lyrics_clear { 0.0 } else { 1.0 };
        }
        if self.presence.pending_idle_lyrics_clear && self.lyrics_reveal_alpha <= 0.005 {
            self.presence.pending_idle_lyrics_clear = false;
            self.clear_lyrics_document_state(true);
        }
        let lyrics_alpha = if render_mode == Mode::Window {
            crate::player::transition::quintic(self.lyrics_reveal_alpha)
        } else if render_mode == Mode::Lyrics {
            crate::player::transition::quintic(self.lyrics_reveal_alpha)
                * oly_ui::color::smoothstep01(((portrait_morph - 0.35) / 0.65).clamp(0.0, 1.0))
        } else {
            1.0
        };

        FrameSprings {
            metrics: m,
            fusion_lyrics_x,
            cover_vis,
            cover_scale,
            fusion_mix_raw,
            lyrics_fusion_morph,
            center_t,
            lyrics_alpha,
            portrait_morph,
            cover_swipe_x,
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(super) fn resolve_chrome_and_hits(
        &mut self,
        m: &mut model::Metrics,
        render_mode: Mode,
        chrome_alpha: f32,
        cover_vis: f32,
        center_t: f32,
        lyrics_alpha: f32,
        portrait_morph: f32,
        scroll_tuple: (f64, f64, f64),
        now: f64,
        dt: f64,
        scale: f32,
        window: &mut Window,
    ) -> ChromeLayout {
        let mut chrome = Chrome::build(m, scroll_tuple);
        self.settings.viewport_h = m.win_h;
        match render_mode {
            Mode::Mini => {
                chrome.prev = Box4::new(m.win_w / 2. - 96., 88., 40., 40.);
                chrome.play = Box4::new(m.win_w / 2. - 24., 86., 48., 44.);
                chrome.next = Box4::new(m.win_w / 2. + 56., 88., 40., 40.);
                chrome.more = Box4::new(0., 0., 0., 0.);
                chrome.volume = Box4::new(0., 0., 0., 0.);
                chrome.translate_toggle = Box4::new(0., 0., 0., 0.);
                chrome.lyrics_toggle = Box4::new(0., 0., 0., 0.);
            }
            Mode::Album => {
                let x = (m.win_w - 296.) / 2.;
                let y = m.win_h - 56.;
                chrome.volume = Box4::new(x + 4., y + 4., 34., 34.);
                chrome.prev = Box4::new(x + 60., y + 2., 38., 38.);
                chrome.play = Box4::new(x + 124., y, 48., 42.);
                chrome.next = Box4::new(x + 196., y + 2., 38., 38.);
                chrome.more = Box4::new(x + 258., y + 4., 34., 34.);
                chrome.translate_toggle = Box4::new(0., 0., 0., 0.);
                chrome.lyrics_toggle = Box4::new(0., 0., 0., 0.);
            }
            Mode::Lyrics => {
                let (volume, prev, play, next, more) =
                    portrait_lyrics_controls(m, portrait_morph);
                chrome.volume = volume;
                chrome.prev = prev;
                chrome.play = play;
                chrome.next = next;
                chrome.more = more;
                chrome.translate_toggle = Box4::new(0., 0., 0., 0.);
                chrome.lyrics_toggle = Box4::new(0., 0., 0., 0.);
            }
            _ => {}
        }
        if render_mode == Mode::Window && center_t > 0.0001 {
            let center_left = ((m.win_w - m.column) * 0.5).max(16.0);
            let shift_x = (center_left - m.wide_left) * center_t;
            m.wide_left += shift_x;
            m.cover.x += shift_x;
            m.progress.x += shift_x;
            m.toolbar.x += shift_x;
            chrome.progress.x += shift_x;
            chrome.volume.x += shift_x;
            chrome.more.x += shift_x;
            chrome.prev.x += shift_x;
            chrome.play.x += shift_x;
            chrome.next.x += shift_x;
            chrome.translate_toggle.x += shift_x;
            chrome.lyrics_toggle.x += shift_x;
        }
        let press_keeps_chrome_awake = matches!(
            self.pressed,
            Some(
                Hot::Prev
                    | Hot::Play
                    | Hot::Next
                    | Hot::More
                    | Hot::Volume
                    | Hot::TranslateToggle
                    | Hot::LyricsToggle
                    | Hot::Progress
                    | Hot::VolumeTrack
                    | Hot::MoreRow(_)
                    | Hot::MoreDockClose
                    | Hot::MoreDockBack
                    | Hot::MoreDockItem(_)
                    | Hot::SyncReset
                    | Hot::DockAiTranslate
                    | Hot::SyncMinus
                    | Hot::SyncPlus
                    | Hot::Candidate(_)
                    | Hot::SmartTranslation(_)
                    | Hot::IslandCoverRestore
            )
        );
        let compact_auto_hide = matches!(render_mode, Mode::Lyrics | Mode::Album);
        let compact_wake = (now - self.chrome_wake_ms < 3000.0)
            || self.tool.panels().any_open()
            || self.settings.open
            || press_keeps_chrome_awake;
        let album_meta_wake = (now - self.chrome_wake_ms < 5200.0)
            || self.tool.panels().any_open()
            || self.settings.open
            || press_keeps_chrome_awake;
        if compact_auto_hide {
            if chrome_alpha <= 0.01 && self.mode_transition.is_some() {
                self.compact_chrome_alpha = if compact_wake { 1.0 } else { 0.0 };
                self.album_meta_alpha = if album_meta_wake { 1.0 } else { 0.0 };
            } else {
                self.album_meta_alpha = model::step_opacity(
                    self.album_meta_alpha,
                    if album_meta_wake { 1.0 } else { 0.0 },
                    dt,
                    if album_meta_wake { 150.0 } else { 360.0 },
                    false,
                );
                self.compact_chrome_alpha = model::step_opacity(
                    self.compact_chrome_alpha,
                    if compact_wake { 1.0 } else { 0.0 },
                    dt,
                    if compact_wake { 240.0 } else { 300.0 },
                    false,
                );
            }
        } else {
            self.compact_chrome_alpha = 1.0;
            self.album_meta_alpha = 1.0;
        }
        let nocover_island = render_mode == Mode::Window
            && !self.display.show_cover
            && self.settings_host.is_none()
            && !self.wp.active;
        // No-cover floating island owns its own top wake/drop lifecycle (`island_drop`);
        // never let the bottom-bar `window_auto_hide` timer strip its hit targets.
        let window_auto_hide = render_mode == Mode::Window
            && !nocover_island
            && self.display.auto_hide_window_controls
            && !self.wp.active
            && self.settings_host.is_none();
        let window_wake = (now - self.chrome_wake_ms < 3000.0)
            || self.tool.panels().any_open()
            || self.settings.open
            || press_keeps_chrome_awake
            || self.hover_seek_preview_ms.is_some();
        if window_auto_hide {
            self.window_chrome_alpha = model::step_opacity(
                self.window_chrome_alpha,
                if window_wake { 1.0 } else { 0.0 },
                dt,
                if window_wake { 220.0 } else { 380.0 },
                false,
            );
            if window_wake {
                self.window_meta_hide_since = None;
                let ready = if self.window_meta_glide > 0.005 {
                    let since = *self.window_meta_wake_since.get_or_insert(now);
                    now - since >= 160.0
                } else {
                    self.window_meta_wake_since = None;
                    true
                };
                if ready {
                    self.window_meta_glide = model::step_opacity(
                        self.window_meta_glide,
                        0.0,
                        dt,
                        360.0,
                        false,
                    );
                    if self.window_meta_glide <= 0.002 {
                        self.window_meta_glide = 0.0;
                        self.window_meta_wake_since = None;
                    }
                }
            } else {
                self.window_meta_wake_since = None;
                if self.window_chrome_alpha <= 0.01 {
                    let since = *self.window_meta_hide_since.get_or_insert(now);
                    if now - since >= 200.0 {
                        self.window_meta_glide = model::step_opacity(
                            self.window_meta_glide,
                            1.0,
                            dt,
                            420.0,
                            false,
                        );
                    }
                } else {
                    self.window_meta_hide_since = None;
                    self.window_meta_glide = model::step_opacity(
                        self.window_meta_glide,
                        0.0,
                        dt,
                        280.0,
                        false,
                    );
                }
            }
        } else {
            self.window_chrome_alpha = 1.0;
            self.window_meta_hide_since = None;
            self.window_meta_wake_since = None;
            self.window_meta_glide = 0.0;
        }
        let eff_compact_alpha = if render_mode == Mode::Lyrics {
            self.compact_chrome_alpha.max(1.0 - portrait_morph)
        } else {
            self.compact_chrome_alpha
        };
        let compact_eased = crate::player::transition::quintic(eff_compact_alpha);
        if render_mode == Mode::Album {
            m.cover_meta_top = m.win_h - 72.0 - 72.0 * compact_eased;
        }
        if compact_auto_hide {
            let slide_y = (1.0 - compact_eased) * 14.0;
            chrome.prev.y += slide_y;
            chrome.play.y += slide_y;
            chrome.next.y += slide_y;
            chrome.volume.y += slide_y;
            chrome.more.y += slide_y;
            chrome.progress.y += slide_y;
        }
        if nocover_island && cover_vis <= 0.01 {
            if self.cover_gone_at_ms.is_none() {
                self.cover_gone_at_ms = Some(now);
            }
        } else {
            self.cover_gone_at_ms = None;
        }
        let island_ready = nocover_island
            && cover_vis <= 0.01
            && self.cover_gone_at_ms.is_some_and(|t| now - t >= 200.0);
        let island_w = 604.0_f32
            .min((m.win_w - 140.0).max(360.0))
            .min((m.win_w - 24.0).max(280.0));
        let island_h = 56.0_f32;
        let island_x = (m.win_w - island_w) * 0.5;
        let island_wake_zone = Box4::new(island_x - 24.0, 0.0, island_w + 48.0, 80.0);
        let island_awake = island_ready
            && ((now - self.island_wake_ms < 3600.0)
                || self.cursor.is_some_and(|(cx, cy)| island_wake_zone.contains(cx, cy))
                || self.tool.panels().any_open()
                || self.settings.open
                || press_keeps_chrome_awake
                || self.hover_seek_preview_ms.is_some());
        self.island_drop = model::step_opacity(
            self.island_drop,
            if island_awake { 1.0 } else { 0.0 },
            dt,
            if island_awake { 280.0 } else { 220.0 },
            false,
        );
        let island_plan = if nocover_island && self.island_drop > 0.005 {
            let eased = crate::player::transition::quintic(self.island_drop);
            let iy = -island_h + (island_h + 14.0) * eased;
            let ir = Box4::new(island_x, iy, island_w, island_h);
            // Zone 3 (right): grouped transport [Prev|Play|Next] | [Translate|Volume|More].
            chrome.more = Box4::new(ir.right() - 40.0, iy + 14.0, 28.0, 28.0);
            chrome.volume = Box4::new(chrome.more.x - 30.0, iy + 14.0, 28.0, 28.0);
            chrome.translate_toggle = Box4::new(chrome.volume.x - 30.0, iy + 14.0, 28.0, 28.0);
            chrome.next = Box4::new(chrome.translate_toggle.x - 42.0, iy + 14.0, 28.0, 28.0);
            chrome.play = Box4::new(chrome.next.x - 35.0, iy + 11.0, 34.0, 34.0);
            chrome.prev = Box4::new(chrome.play.x - 29.0, iy + 14.0, 28.0, 28.0);
            chrome.lyrics_toggle = Box4::default();
            // Zone 2 (center): track title·artist above a dedicated 5px interactive progress rail.
            let center_x = if self.cover_surface.is_some() {
                ir.x + 60.0
            } else {
                ir.x + 22.0
            };
            let center_right = chrome.prev.x - 14.0;
            let center_w = (center_right - center_x).max(40.0);
            let (left_slot, right_slot) = if self.duration_ms >= 3_600_000.0 {
                (48.0, 54.0)
            } else {
                (35.0, 41.0)
            };
            chrome.progress = if center_w >= 170.0 {
                Box4::new(
                    center_x + left_slot,
                    iy + 35.0,
                    (center_w - left_slot - right_slot).max(40.0),
                    5.0,
                )
            } else {
                Box4::new(center_x, iy + 35.0, center_w, 5.0)
            };
            Some((ir, eased))
        } else {
            if nocover_island && cover_vis <= 0.01 {
                chrome.prev = Box4::default();
                chrome.play = Box4::default();
                chrome.next = Box4::default();
                chrome.volume = Box4::default();
                chrome.more = Box4::default();
                chrome.translate_toggle = Box4::default();
                chrome.lyrics_toggle = Box4::default();
                chrome.progress = Box4::default();
            }
            None
        };
        self.chrome = chrome.clone();

        let span = (scroll_tuple.2 - scroll_tuple.1).max(0.0);
        let scrollable = !self.rows.is_empty()
            && !matches!(render_mode, Mode::Mini | Mode::Album)
            && !(render_mode == Mode::Window && self.lyrics_hidden())
            && lyrics_alpha > 0.01
            && span > 2.0
            && m.lyrics.h > 20.0;
        let thumb_held = scrollable && self.drag_thumb.is_some();
        let pull = if thumb_held {
            self.press_gesture.delta()
        } else {
            [0.0; 2]
        };
        self.thumb_elastic.step(pull, thumb_held, dt);
        let pressure = self.thumb_elastic.pressure().clamp(0.0, 1.0);
        let reveal = scrollable
            && (thumb_held
                || self.thumb_elastic.pending()
                || self.cursor.is_some_and(|(x, y)| {
                    m.lyric_viewport.contains(x, y) || x >= m.win_w - 36.0
                }));
        let mut scroll_glass = None;
        if reveal && (thumb_held || pressure > 0.02) {
            let size = (32.0, (chrome.scroll_thumb.h + 20.0).ceil().max(24.0) as f64);
            if self.ensure_glass(window, PanelKind::Thumb, size, scale) {
                let shape = oly_ui::scrollbar::held_shape(
                    chrome.scroll_thumb.h,
                    pressure,
                    self.thumb_elastic.pull(),
                );
                if let Some(panel) = self.glass.thumb.as_mut() {
                    panel.set_shape(
                        GlassRect {
                            left: shape.x as f64 * scale as f64,
                            top: shape.y as f64 * scale as f64,
                            width: shape.w as f64 * scale as f64,
                            height: shape.h as f64 * scale as f64,
                        },
                        shape.w as f64 * 0.5 * scale as f64,
                    );
                    panel.set_liquid(scale, (0.85 * pressure).clamp(0.15, 0.92), pressure);
                    panel.set_light([0.15, 0.1, 0.8]);
                    scroll_glass = Some(PlanPanel {
                        kind: PanelKind::Thumb,
                        content_alpha: 1.0,
                        surface_alpha: pressure,
                        rect: GlassRect {
                            left: chrome.scroll_track.x as f64 - 14.0,
                            top: chrome.scroll_thumb.y as f64 - 10.0,
                            width: size.0,
                            height: size.1,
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
        let prog_h = if island_plan.is_some() { 16.0 } else { chrome.progress.h.clamp(14.0, 18.0) };
        let prog_y = chrome.progress.y + (chrome.progress.h - prog_h) * 0.5;
        let prog_overhang = if island_plan.is_some() { 6.0 } else { 13.0 };
        let mut hot: Vec<(Hot, Box4)> = vec![
            (Hot::Prev, chrome.prev),
            (Hot::Play, chrome.play),
            (Hot::Next, chrome.next),
            // The rail overhangs on each side to keep scrub endpoints comfortable.
            (
                Hot::Progress,
                Box4::new(
                    chrome.progress.x - prog_overhang,
                    prog_y,
                    chrome.progress.w + prog_overhang * 2.0,
                    prog_h,
                ),
            ),
        ];
        if chrome.more.w > 0.0 && chrome.more.h > 0.0 {
            hot.push((Hot::More, chrome.more));
        }
        if chrome.volume.w > 0.0 && chrome.volume.h > 0.0 {
            hot.push((Hot::Volume, chrome.volume));
        }
        if chrome.translate_toggle.w > 0.0 && chrome.translate_toggle.h > 0.0 {
            hot.push((Hot::TranslateToggle, chrome.translate_toggle));
        }
        if chrome.lyrics_toggle.w > 0.0 && chrome.lyrics_toggle.h > 0.0 {
            hot.push((Hot::LyricsToggle, chrome.lyrics_toggle));
        }
        if scrollable {
            hot.push((
                Hot::Thumb,
                oly_ui::scrollbar::hit(chrome.scroll_track, chrome.scroll_thumb),
            ));
        }

        if matches!(render_mode, Mode::Lyrics | Mode::Album) && eff_compact_alpha < 0.08 {
            hot.retain(|(h, _)| {
                !matches!(
                    h,
                    Hot::Prev
                        | Hot::Play
                        | Hot::Next
                        | Hot::Volume
                        | Hot::More
                        | Hot::TranslateToggle
                        | Hot::LyricsToggle
                        | Hot::Progress
                )
            });
        }
        if window_auto_hide && self.window_chrome_alpha < 0.08 {
            hot.retain(|(h, _)| {
                !matches!(
                    h,
                    Hot::Prev
                        | Hot::Play
                        | Hot::Next
                        | Hot::Volume
                        | Hot::More
                        | Hot::TranslateToggle
                        | Hot::LyricsToggle
                        | Hot::Progress
                )
            });
        }
        if nocover_island && self.island_drop < 0.08 {
            hot.retain(|(h, _)| {
                !matches!(
                    h,
                    Hot::Prev
                        | Hot::Play
                        | Hot::Next
                        | Hot::Volume
                        | Hot::More
                        | Hot::TranslateToggle
                        | Hot::LyricsToggle
                        | Hot::Progress
                )
            });
        }
        if render_mode == Mode::Mini && m.art_height > 0.0 {
            hot.push((Hot::AlbumEnter, m.cover));
        }
        if render_mode == Mode::Lyrics && self.settings_host.is_none() && !self.wp.active {
            if portrait_morph < 0.5 {
                if m.art_height > 0.0 {
                    hot.push((Hot::PortraitCover, m.cover));
                }
                hot.push((
                    Hot::PortraitLyricPeek,
                    model::portrait_lyric_peek_rect(m.win_w, m.win_h),
                ));
            } else if self.is_lyrics_fusion(render_mode) {
                // Keep the top 64px title/artist header natively draggable; clicking the
                // artwork body toggles Record/Lyrics and dragging it moves the window.
                let header_h = (64.0 * m.ui_scale).round();
                let cover_h = (m.lyrics.y - header_h).max(40.0);
                hot.push((Hot::PortraitCover, Box4::new(0.0, header_h, m.win_w, cover_h)));
            } else if m.art_height > 0.0 {
                // Keep only the compact cover thumbnail as PortraitCover so the entire title/artist
                // header band beside it stays freely draggable to move the window.
                hot.push((Hot::PortraitCover, m.cover));
            }
        }
        if let Some((ir, ia)) = island_plan {
            if ia >= 0.08 && self.cover_surface.is_some() {
                hot.push((
                    Hot::IslandCoverRestore,
                    Box4::new(ir.x + 12.0, ir.y + 10.0, 36.0, 36.0),
                ));
            }
        }
        if render_mode == Mode::Window
            && self.settings_host.is_none()
            && !self.wp.active
            && self.display.show_cover
            && !self.display.uses_fusion()
            && m.art_height > 0.0
            && cover_vis > 0.5
        {
            hot.push((Hot::WideCover, m.cover));
        }
        self.last_cover_rect = if render_mode == Mode::Window && self.display.show_cover && cover_vis > 0.5 {
            m.cover
        } else if render_mode == Mode::Lyrics {
            if portrait_morph < 0.5 {
                m.cover
            } else if self.is_lyrics_fusion(render_mode) {
                Box4::new(0.0, 0.0, m.win_w, m.lyrics.y.max(40.0))
            } else {
                m.cover
            }
        } else {
            Box4::default()
        };
        let cover_bar_eligible = self.settings_host.is_none()
            && !self.wp.active
            && self.display.show_cover
            && !self.tool.panels().any_open()
            && !self.settings.open
            && !self.picker_open
            && !self.mode_bar_open
            && ((render_mode == Mode::Window && cover_vis > 0.5)
                || render_mode == Mode::Lyrics);
        if !cover_bar_eligible {
            self.cover_bar_open = false;
        }
        let cover_bar_target_open = self.cover_bar_open && cover_bar_eligible;
        if cover_bar_target_open {
            self.cover_bar_allow_hide = render_mode == Mode::Window;
        }
        if self.wp.active || self.settings_host.is_some() {
            self.cover_bar_motion = PanelMotion::default();
        } else {
            let was_visible = self.cover_bar_motion.visible();
            self.cover_bar_motion.step(cover_bar_target_open, dt);
            if cover_bar_target_open && !was_visible {
                // Start the segment highlight cleanly on the active slot without sweeping from x=0.
                self.cover_lens = chrome::SegmentedLens::default();
            }
        }
        let cover_quick_pill = (!self.wp.active
            && self.settings_host.is_none()
            && self.cover_bar_motion.visible())
        .then(|| {
            let base = cover_quick_pill_layout(
                self.cover_bar_anchor,
                m.win_w,
                m.win_h,
                self.cover_bar_allow_hide,
            );
            let p = self.cover_bar_motion.progress() as f32;
            let dy = 8.0 * (1.0 - p);
            cover_quick_pill_layout_animated(
                base,
                self.cover_bar_motion.scale(),
                dy,
                m.win_w,
                m.win_h,
            )
        });
        self.cover_bar_rect = cover_quick_pill.map(|g| g.pill);
        if let Some(g) = cover_quick_pill {
            if cover_bar_target_open && self.cover_bar_motion.content_alpha() > 0.20 {
                for i in 0..g.seg_count {
                    hot.push((Hot::CoverQuickSeg(i as u8), g.seg_rects[i]));
                }
                hot.push((Hot::CoverQuickMotion, g.motion));
            }
        }
        let fold_box = oly_ui::details::fold_hit_box(m.win_w, m.win_h);
        let compact_fold_allowed = self.settings_host.is_none()
            && !self.wp.active
            && matches!(self.tool.mode(), Some(Mode::Mini | Mode::Lyrics));
        if compact_fold_allowed && oly_ui::details::fold_visible(self.cursor, m.win_w, m.win_h) {
            hot.push((Hot::Fold, fold_box));
        }
        let cap_allowed = self.settings_host.is_none();
        let cap_compact = matches!(render_mode, Mode::Mini | Mode::Album | Mode::Lyrics);
        if !cap_allowed || self.wp.active {
            self.mode_bar_open = false;
        }
        self.mode_bar_expand = model::step_opacity(
            self.mode_bar_expand,
            if self.mode_bar_open { 1.0 } else { 0.0 },
            dt,
            if self.mode_bar_open { 220.0 } else { 180.0 },
            false,
        );
        let mode_bar = mode_bar_layout(m.win_w, cap_compact, self.mode_bar_expand);
        let (cap_zone, cap_rects) = window_caption_rects(m.win_w, cap_compact);
        let [cap_pin, cap_min, cap_fs, cap_close] = cap_rects;
        let album_ret = album_return_rect();
        let album_ret_zone = Box4::new(0.0, 0.0, 52.0, 48.0);
        let cap_hovered = cap_allowed
            && (self.mode_bar_open
                || self.mode_bar_expand > 0.01
                || self.cursor.is_some_and(|(cx, cy)| {
                    (cap_zone.contains(cx, cy)
                        || (self.mode_bar_expand > 0.01 && mode_bar.bar.contains(cx, cy))
                        || (render_mode == Mode::Album && album_ret_zone.contains(cx, cy)))
                        && !self.panel_bounds.iter().any(|b| b.contains(cx, cy))
                })
                || matches!(
                    self.pressed,
                    Some(
                        Hot::WindowModeToggle
                            | Hot::WindowModeItem(_)
                            | Hot::WindowModeDesktop
                            | Hot::WindowModeWallpaper
                            | Hot::WindowPin
                            | Hot::WindowMinimize
                            | Hot::WindowFullscreen
                            | Hot::WindowClose
                            | Hot::AlbumReturn
                    )
                ));
        if cap_allowed {
            self.window_controls_alpha = model::step_opacity(
                self.window_controls_alpha,
                if cap_hovered { 1.0 } else { 0.0 },
                dt,
                160.0,
                false,
            );
        } else {
            self.window_controls_alpha = 0.0;
        }
        if render_mode == Mode::Lyrics
            && self.is_lyrics_fusion(render_mode)
            && self.settings_host.is_none()
            && !self.wp.active
            && self.active_compact_morph.is_none()
        {
            let top_hover = self.cursor.is_some_and(|(_, cy)| cy <= 88.0 * m.ui_scale);
            let header_wake = (now - self.portrait_header_wake_ms < 3000.0)
                || top_hover
                || self.window_controls_alpha > 0.08
                || self.compact_chrome_alpha > 0.08
                || self.mode_bar_open
                || self.cover_bar_open
                || self.tool.panels().any_open()
                || self.settings.open;
            self.portrait_fusion_header_alpha = model::step_opacity(
                self.portrait_fusion_header_alpha,
                if header_wake { 1.0 } else { 0.0 },
                dt,
                if header_wake { 180.0 } else { 340.0 },
                false,
            );
        } else {
            self.portrait_fusion_header_alpha = 1.0;
        }
        if cap_allowed && (cap_hovered || self.window_controls_alpha > 0.05) {
            hot.push((Hot::WindowPin, cap_pin));
            hot.push((Hot::WindowMinimize, cap_min));
            hot.push((Hot::WindowFullscreen, cap_fs));
            hot.push((Hot::WindowClose, cap_close));
            hot.push((Hot::WindowModeToggle, mode_bar.toggle));
            if self.mode_bar_expand > 0.5 {
                for i in 0..3u8 {
                    hot.push((Hot::WindowModeItem(i), mode_bar.mode_rects[i as usize]));
                }
                hot.push((Hot::WindowModeDesktop, mode_bar.desktop));
                hot.push((Hot::WindowModeWallpaper, mode_bar.wallpaper));
            }
            if render_mode == Mode::Album && !self.mode_bar_open {
                hot.push((Hot::AlbumReturn, album_ret));
            }
        }
        if !self.display.show_progress || !self.can_seek_live() {
            hot.retain(|(h, _)| *h != Hot::Progress);
        }

        ChromeLayout {
            chrome,
            hot,
            window_auto_hide,
            nocover_island,
            island_plan,
            reveal,
            thumb_held,
            pressure,
            scroll_glass,
            fold_box,
            compact_fold_allowed,
            cap_allowed,
            cap_hovered,
            cap_rects,
            mode_bar,
            cover_quick_pill,
            album_ret,
        }
    }
}
