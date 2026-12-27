//! Automated visual-audit hooks compiled only under `--features qa-capture`.

use super::*;

impl PlayerView {
    /// Replaces config fields from a partial JSON patch and snaps visual springs immediately.
    pub fn qa_set_config_patch(&mut self, patch: serde_json::Value) {
        let mut base = oly_core::config::default_config();
        oly_core::config::merge(&mut base, patch);
        self.settings.config = base;
        self.sync_profile_display();
        self.pos_y_params = self.display.spring_params();
        let has_cover = self.has_any_cover();
        let want_fusion = self.display.uses_fusion() && has_cover;
        self.fusion_mix_spring
            .set_position(if want_fusion { 1.0 } else { 0.0 });
        self.fusion_mix_spring
            .set_target_position(if want_fusion { 1.0 } else { 0.0 });
        let want_ext = self.display.uses_extended_glass() && has_cover;
        self.extended_mix_spring
            .set_position(if want_ext { 1.0 } else { 0.0 });
        self.extended_mix_spring
            .set_target_position(if want_ext { 1.0 } else { 0.0 });
        let want_cov = if self.display.show_cover { 1.0 } else { 0.0 };
        self.cover_vis_spring.set_position(want_cov);
        self.cover_vis_spring.set_target_position(want_cov);
        self.cover_scale_spring
            .set_position(if self.playing || want_fusion { 1.0 } else { 0.74 });
        self.cover_scale_spring
            .set_target_position(if self.playing || want_fusion { 1.0 } else { 0.74 });
        self.glass.dda_reset_pending = true;
        self.children.sync_settings_child_config = true;
    }

    /// Installs a playing track with synced lyrics and cover art at a deterministic playhead.
    pub fn qa_set_playing_track(
        &mut self,
        doc: LyricDoc,
        cover: Cover,
        position_ms: f64,
    ) {
        self.source = Source::Replay;
        self.doc_provider = "amlldb".into();
        self.doc_identity = Some(("amlldb".into(), "qa-midnight-reverie".into()));
        self.install_cover(cover, Some(1), true);
        self.motion_art.cover_fade = 1.0;
        self.install_document(doc, true);
        self.playing = true;
        self.prev_playing = true;
        self.position_ms = position_ms;
        self.lyrics_auto_hidden = false;
        self.lyrics_user_hidden = false;
        self.lyrics_center.set_position(0.0);
        self.lyrics_center.set_target_position(0.0);
        self.lyrics_reveal_alpha = 1.0;
        self.play_morph.set_position(1.0);
        self.play_morph.set_target_position(1.0);
        self.pending_seek = true;
        self.sync_profile_display();
        let want_fusion = self.display.uses_fusion();
        self.fusion_mix_spring
            .set_position(if want_fusion { 1.0 } else { 0.0 });
        self.fusion_mix_spring
            .set_target_position(if want_fusion { 1.0 } else { 0.0 });
        let want_ext = self.display.uses_extended_glass();
        self.extended_mix_spring
            .set_position(if want_ext { 1.0 } else { 0.0 });
        self.extended_mix_spring
            .set_target_position(if want_ext { 1.0 } else { 0.0 });
        self.cover_scale_spring.set_position(1.0);
        self.cover_scale_spring.set_target_position(1.0);
        self.sync_desktop_bridge();
    }

    /// Switches into the authentic idle ("未在播放") state with no track, cover, or lyrics.
    pub fn qa_set_idle(&mut self) {
        self.source = Source::Live;
        self.live = None;
        self.doc = None;
        self.doc_provider.clear();
        self.doc_identity = None;
        self.rows.clear();
        self.lines.clear();
        self.bottom_text.clear();
        self.children.desktop_rows_cache = Arc::new(Vec::new());
        self.amll_doc_rev = self.amll_doc_rev.wrapping_add(1);
        self.clear_stale_cover();
        self.playing = false;
        self.prev_playing = false;
        self.position_ms = 0.0;
        self.duration_ms = 0.0;
        self.lyrics_auto_hidden = true;
        self.lyrics_user_hidden = false;
        self.lyrics_center.set_position(1.0);
        self.lyrics_center.set_target_position(1.0);
        self.lyrics_reveal_alpha = 0.0;
        self.play_morph.set_position(0.0);
        self.play_morph.set_target_position(0.0);
        self.fusion_mix_spring.set_position(0.0);
        self.fusion_mix_spring.set_target_position(0.0);
        self.extended_mix_spring.set_position(0.0);
        self.extended_mix_spring.set_target_position(0.0);
        self.cover_scale_spring.set_position(0.74);
        self.cover_scale_spring.set_target_position(0.74);
        self.sync_profile_display();
        self.sync_desktop_bridge();
    }

    /// Snaps the main window immediately to a given mode, size, and chrome visibility.
    pub fn qa_set_mode(
        &mut self,
        mode: Mode,
        hover_chrome: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.pending_mode = None;
        self.mode_transition = None;
        self.tool.on_mode_changed(mode);
        self.portrait_target = 1.0;
        self.portrait_morph.set_position(1.0);
        self.portrait_morph.set_target_position(1.0);
        self.portrait_drag = None;
        self.cover_swipe_spring.set_position(0.0);
        self.cover_swipe_spring.set_target_position(0.0);
        self.sync_profile_display();
        let (w, h) = match mode {
            Mode::Mini => (380.0_f32, 176.0_f32),
            Mode::Lyrics => (380.0_f32, 650.0_f32),
            Mode::Album => (350.0_f32, 350.0_f32),
            Mode::Window => (1272.0_f32, 843.0_f32),
        };
        let bounds = Bounds::centered(None, size(px(w), px(h)), cx);
        window.set_bounds(bounds);
        let now = self.now_ms();
        self.cursor_idle_ms = now;
        if hover_chrome {
            self.chrome_wake_ms = now;
            self.compact_chrome_alpha = 1.0;
            self.album_meta_alpha = 1.0;
            self.window_chrome_alpha = 1.0;
            self.window_controls_alpha = 1.0;
            self.cursor = if mode == Mode::Lyrics {
                Some((w * 0.5, (h - 24.0).max(0.0)))
            } else {
                Some((w * 0.5, h * 0.5))
            };
        } else {
            self.chrome_wake_ms = -10_000.0;
            self.compact_chrome_alpha = if matches!(mode, Mode::Lyrics | Mode::Album) {
                0.0
            } else {
                1.0
            };
            self.album_meta_alpha = 0.0;
            self.window_chrome_alpha = 1.0;
            self.window_controls_alpha = 0.0;
            self.cursor = None;
        }
        self.glass.dda_reset_pending = true;
    }

    /// Opens or closes an in-window floating overlay (`"none"`, `"more"`, `"volume"`, `"picker"`).
    pub fn qa_set_overlay(&mut self, which: &str) {
        self.tool.set_more_open(false);
        self.tool.set_volume_open(false);
        self.picker_open = false;
        self.picker_kind = PickerKind::Lyrics;
        self.manual_search.open = false;
        self.settings.open = false;
        for m in &mut self.panel_motion {
            m.step(false, 2000.0);
        }
        match which {
            "more" => {
                self.tool.set_more_open(true);
                self.panel_motion[0].step(true, 2000.0);
            }
            "volume" => {
                self.volume = VolumePanel::open("AppleMusic.exe", Some(68.0), VolumeSource::Internal);
                self.volume.on_read(Some(68.0), VolumeSource::Internal);
                self.tool.set_volume_open(true);
                self.panel_motion[1].step(true, 2000.0);
            }
            "picker" => {
                self.tool.set_more_open(true);
                self.picker_open = true;
                self.picker_kind = PickerKind::Lyrics;
                self.panel_motion[0].step(true, 2000.0);
                self.panel_motion[2].step(true, 2000.0);
            }
            _ => {}
        }
    }

    pub fn qa_open_settings(&mut self, page: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.open_settings_window(page, window, cx);
    }

    pub fn qa_close_settings(&mut self, cx: &mut Context<Self>) {
        if let Some(child) = self.children.settings_child.take() {
            let _ = child.update(cx, |_, w, _| w.remove_window());
        }
        self.children.settings_child_view = None;
    }

    pub fn qa_settings_window(&self) -> Option<AnyWindowHandle> {
        self.children.settings_child
    }

    pub fn qa_desktop_bridge(&self) -> Arc<super::super::desktop_lyrics::SharedDesktopBridge> {
        self.children.desktop_bridge.clone()
    }

    pub fn qa_wallpaper_bridge(&self) -> Arc<super::super::wallpaper::SharedWallpaperBridge> {
        self.children.wallpaper_bridge.clone()
    }

    pub fn qa_display(&self) -> Display {
        self.display
    }

    pub fn qa_set_position_ms(&mut self, ms: f64) {
        self.position_ms = ms;
        self.sync_desktop_bridge();
    }

    pub fn qa_set_portrait_record(&mut self, record: bool) {
        let target = if record { 0.0 } else { 1.0 };
        self.portrait_target = target;
        self.portrait_morph.set_position(target);
        self.portrait_morph.set_target_position(target);
        if record {
            self.compact_chrome_alpha = 1.0;
        }
    }
}
