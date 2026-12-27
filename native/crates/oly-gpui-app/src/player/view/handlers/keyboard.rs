//! Keyboard shortcut handlers for playback, navigation, and modal text input.

use super::super::*;

impl PlayerView {
    pub(in crate::player::view) fn on_key(&mut self, key: &str) {
        self.on_key_with_mods(key, false, false);
    }

    pub(in crate::player::view) fn on_key_with_mods(&mut self, key: &str, ctrl: bool, shift: bool) {
        if self.settings.handle_modal_key(key, self.now_ms()) {
            return;
        }
        if self.settings.edit_key(key,self.now_ms()){return;}
        // Never leak transport shortcuts while the Settings sheet or sidecar is open.
        if self.settings.open || self.settings_host.is_some() {
            if key == "escape" {
                if self.settings.open_choice.is_some() {
                    self.settings.close_choice();
                } else {
                    self.settings.open = false;
                }
            }
            return;
        }
        if self.source == Source::Live {
            use oly_platform_win::smtc::control::Action;
            match key {
                "space" => {
                    self.live_toggle();
                    return;
                }
                "left" if ctrl => {
                    self.live_action(Action::Prev);
                    self.show_toast("上一曲");
                    return;
                }
                "right" if ctrl => {
                    self.live_action(Action::Next);
                    self.show_toast("下一曲");
                    return;
                }
                "left" | "right" => {
                    if self.can_seek_live() && self.duration_ms > 0.0 {
                        let live_now = Self::live_now_ms();
                        let cur = self
                            .live
                            .as_ref()
                            .map(|l| l.model.media_position(live_now))
                            .unwrap_or(self.position_ms);
                        let delta = if key == "right" { 5000.0 } else { -5000.0 };
                        let target = (cur + delta).clamp(0.0, self.duration_ms);
                        self.live_seek(target);
                        let dir = if key == "right" { "快进 5s" } else { "快退 5s" };
                        self.show_toast(format!("{dir} · {}", chrome::format_time_mmss(target)));
                    }
                    return;
                }
                "up" | "down" => {
                    let step = if shift { 1.0 } else { 5.0 };
                    let delta = if key == "up" { step } else { -step };
                    self.nudge_volume(delta, true);
                    return;
                }
                _ => {}
            }
        }
        match key {
            "escape" => {
                // Escape unwinds one level at a time: the version list is a
                // child of the more panel, so it goes first and the panel stays
                // up. A second Escape closes the panel itself.
                if self.manual_search.open && self.picker_open && self.tool.panels().more_open {
                    self.close_manual_search_page();
                    self.picker_open = false;
                } else if self.tool.panels().more_open
                    && self.more_dock_page != crate::player::ui_v2::more_menu::MoreDockPage::Root
                {
                    self.more_dock_page = crate::player::ui_v2::more_menu::MoreDockPage::Root;
                    self.picker_open = false;
                    self.picker_locked = false;
                    self.more_dock_scroll_x.set_target_position(0.0);
                } else if self.tool.panels().more_open || self.tool.panels().volume_open {
                    self.tool.set_more_open(false);
                    self.close_volume_panel();
                } else if self.cover_bar_open {
                    self.cover_bar_open = false;
                } else if self.mode_bar_open {
                    self.mode_bar_open = false;
                } else if self.last_fullscreen && self.settings_host.is_none() {
                    self.activate(Some(Hot::WindowFullscreen), 0.0, 0.0);
                }
            }
            "f11" => {
                if self.settings_host.is_none() {
                    self.activate(Some(Hot::WindowFullscreen), 0.0, 0.0);
                }
            }
            "space" => {
                self.playing = !self.playing;
            }
            "left" => {
                self.position_ms = (self.position_ms - 5000.0).max(0.0);
                self.pending_seek = true;
            }
            "right" => {
                self.position_ms = (self.position_ms + 5000.0).min(self.duration_ms.max(0.0));
                self.pending_seek = true;
            }
            "up" | "down" => {
                let step = if shift { 1.0 } else { 5.0 };
                let delta = if key == "up" { step } else { -step };
                self.nudge_volume(delta, true);
            }
            _ => {}
        }
    }
}
