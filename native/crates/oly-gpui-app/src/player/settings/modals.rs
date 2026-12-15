//! Settings text-field editing and custom-model / artist-alias modal dialogs.

use super::*;

impl Settings {
    pub fn active_text_field(&self) -> Option<&oly_ui::text_input::TextFieldState> {
        match self.modal.as_ref() {
            Some(SettingsModal::CustomModel { draft, .. })
            | Some(SettingsModal::AppleMusicToken { draft }) => Some(draft),
            Some(SettingsModal::ArtistAlias { from, to, focus }) => {
                Some(if *focus == 0 { from } else { to })
            }
            Some(SettingsModal::PrivacyPolicy) => None,
            None => self.editing_key.map(|_| &self.editing_field),
        }
    }
    pub fn active_text_field_mut(&mut self) -> Option<&mut oly_ui::text_input::TextFieldState> {
        match self.modal.as_mut() {
            Some(SettingsModal::CustomModel { draft, .. })
            | Some(SettingsModal::AppleMusicToken { draft }) => Some(draft),
            Some(SettingsModal::ArtistAlias { from, to, focus }) => {
                Some(if *focus == 0 { from } else { to })
            }
            Some(SettingsModal::PrivacyPolicy) => None,
            None => self.editing_key.map(|_| &mut self.editing_field),
        }
    }
    pub fn active_text_is_secret(&self) -> bool {
        if let Some(modal) = &self.modal {
            return matches!(modal, SettingsModal::AppleMusicToken { .. });
        }
        let Some(key) = self.editing_key else {
            return false;
        };
        self.items()
            .into_iter()
            .find(|i| i.key == key)
            .is_some_and(|i| matches!(i.control, Control::Text { secret: true }))
    }
    pub fn active_text_rect(&self, panel_rect: Box4) -> Option<(Box4, bool)> {
        if let Some(modal) = &self.modal {
            let (_, f1, f2, _, _) = Self::modal_rects(panel_rect, modal);
            return match modal {
                SettingsModal::CustomModel { .. } => Some((f1, false)),
                SettingsModal::AppleMusicToken { .. } => Some((f1, true)),
                SettingsModal::ArtistAlias { focus, .. } => {
                    Some((if *focus == 1 { f2.unwrap_or(f1) } else { f1 }, false))
                }
                SettingsModal::PrivacyPolicy => None,
            };
        }
        let key = self.editing_key?;
        self.rows(panel_rect).into_iter().find_map(|(_, item, row)| {
            if item.key == key {
                if let Control::Text { secret } = item.control {
                    return Some((Self::choice_pill_rect(row), secret));
                }
            }
            None
        })
    }
    pub fn selected_text(&self) -> Option<String> {
        let field = self.active_text_field()?;
        let (lo, hi) = field.selection()?;
        let b0 = oly_ui::text_input::TextFieldState::char_to_utf8_offset(&field.text, lo);
        let b1 = oly_ui::text_input::TextFieldState::char_to_utf8_offset(&field.text, hi);
        Some(field.text[b0..b1].to_owned())
    }
    pub fn begin_edit(&mut self, index: usize) -> bool {
        let Some(item) = self.items().get(index).copied() else { return false; };
        if !matches!(item.control, Control::Text { .. }) { return false; }
        self.close_choice();
        self.editing_key = Some(item.key);
        self.editing_field = new_text_field(self.value(item.key).as_str().unwrap_or_default());
        true
    }
    pub fn insert_text(&mut self, text: &str) -> bool {
        if self.editing_key.is_none() { return false; }
        self.editing_field.insert_text(text)
    }
    pub fn finish_edit(&mut self, now: f64, commit: bool) {
        if let Some(key) = self.editing_key.take() {
            let draft = std::mem::replace(&mut self.editing_field, new_text_field("")).text;
            if commit { self.set(key, json!(draft), now, false); }
        }
    }
    /// Physical key names are accepted for commands; pass actual typed text to
    /// insert_text so keyboard layout, case and pasted credentials are preserved.
    pub fn edit_key(&mut self, key: &str, now: f64) -> bool {
        self.edit_key_with_shift(key, false, now)
    }
    pub fn edit_key_with_shift(&mut self, key: &str, shift: bool, now: f64) -> bool {
        if self.editing_key.is_none() { return false; }
        match key {
            "enter" | "return" => self.finish_edit(now, true),
            "escape" => self.finish_edit(now, false),
            "backspace" => { self.editing_field.backspace(); },
            "delete" => { self.editing_field.delete(); },
            "left" => self.editing_field.move_left(shift),
            "right" => self.editing_field.move_right(shift),
            "home" => self.editing_field.move_home(shift),
            "end" => self.editing_field.move_end(shift),
            "space" => { self.insert_text(" "); },
            _ if key.chars().count() == 1 => { self.insert_text(key); },
            _ => {},
        }
        true
    }

    pub fn modal_rects(panel_rect: Box4, modal: &SettingsModal) -> (Box4, Box4, Option<Box4>, Box4, Box4) {
        Self::modal_rects_with_offset(panel_rect, modal, [0.0, 0.0])
    }
    pub fn modal_rects_with_offset(
        panel_rect: Box4,
        modal: &SettingsModal,
        offset: [f32; 2],
    ) -> (Box4, Box4, Option<Box4>, Box4, Box4) {
        let mw = match modal {
            SettingsModal::PrivacyPolicy => 400.0_f32.min((panel_rect.w - 28.0).max(260.0)),
            _ => 310.0_f32.min((panel_rect.w - 36.0).max(220.0)),
        };
        let mh = match modal {
            SettingsModal::CustomModel { .. } => 148.0,
            SettingsModal::AppleMusicToken { .. } => 172.0,
            SettingsModal::ArtistAlias { .. } => 204.0,
            SettingsModal::PrivacyPolicy => 364.0_f32.min((panel_rect.h - 28.0).max(240.0)),
        };
        let box_r = Box4::new(
            panel_rect.x + (panel_rect.w - mw) * 0.5 + offset[0],
            panel_rect.y + (panel_rect.h - mh) * 0.5 + offset[1],
            mw,
            mh,
        );
        let (f1, f2, cancel, save) = match modal {
            SettingsModal::PrivacyPolicy => (
                Box4::new(0.0, 0.0, 0.0, 0.0),
                None,
                Box4::new(box_r.right() - 80.0, box_r.bottom() - 40.0, 64.0, 28.0),
                Box4::new(0.0, 0.0, 0.0, 0.0),
            ),
            _ => {
                let f1 = Box4::new(box_r.x + 16.0, box_r.y + 62.0, mw - 32.0, 30.0);
                let f2 = match modal {
                    SettingsModal::ArtistAlias { .. } => {
                        Some(Box4::new(box_r.x + 16.0, box_r.y + 118.0, mw - 32.0, 30.0))
                    }
                    _ => None,
                };
                let btn_y = box_r.bottom() - 42.0;
                let cancel = Box4::new(box_r.right() - 152.0, btn_y, 64.0, 28.0);
                let save = Box4::new(box_r.right() - 80.0, btn_y, 64.0, 28.0);
                (f1, f2, cancel, save)
            }
        };
        (box_r, f1, f2, cancel, save)
    }
    pub fn handle_modal_click(&mut self, x: f32, y: f32, panel_rect: Box4, offset: [f32; 2], now: f64) -> bool {
        let Some(modal) = self.modal.clone() else {
            return false;
        };
        let (box_r, f1, f2, cancel, save) = Self::modal_rects_with_offset(panel_rect, &modal, offset);
        if !box_r.contains(x, y) || cancel.contains(x, y) {
            self.modal = None;
            return true;
        }
        if save.contains(x, y) {
            self.commit_modal(now);
            return true;
        }
        if f1.contains(x, y) {
            if let Some(SettingsModal::ArtistAlias { focus, .. }) = self.modal.as_mut() {
                *focus = 0;
            }
            return true;
        }
        if f2.is_some_and(|r| r.contains(x, y)) {
            if let Some(SettingsModal::ArtistAlias { focus, .. }) = self.modal.as_mut() {
                *focus = 1;
            }
            return true;
        }
        false
    }
    pub fn commit_modal(&mut self, now: f64) -> bool {
        let Some(modal) = self.modal.take() else {
            return false;
        };
        match modal {
            SettingsModal::CustomModel { provider, draft } => {
                self.add_custom_model(&provider, &draft.text, now)
            }
            SettingsModal::ArtistAlias { from, to, .. } => {
                self.add_artist_alias(&from.text, &to.text, now)
            }
            SettingsModal::AppleMusicToken { draft } => {
                let token = draft.text.trim().to_string();
                if token.is_empty() {
                    false
                } else {
                    self.pending_apple_token = Some(token);
                    true
                }
            }
            SettingsModal::PrivacyPolicy => false,
        }
    }
    pub fn handle_modal_key(&mut self, key: &str, now: f64) -> bool {
        self.handle_modal_key_with_shift(key, false, now)
    }
    pub fn handle_modal_key_with_shift(&mut self, key: &str, shift: bool, now: f64) -> bool {
        if self.modal.is_none() {
            return false;
        }
        match key {
            "escape" => {
                self.modal = None;
                true
            }
            "enter" | "return" => {
                if let Some(SettingsModal::ArtistAlias { focus, .. }) = self.modal.as_mut() {
                    if *focus == 0 {
                        *focus = 1;
                        return true;
                    }
                }
                self.commit_modal(now);
                true
            }
            "tab" => {
                if let Some(SettingsModal::ArtistAlias { focus, .. }) = self.modal.as_mut() {
                    *focus = if *focus == 0 { 1 } else { 0 };
                }
                true
            }
            "backspace" => {
                if let Some(field) = self.active_text_field_mut() {
                    field.backspace();
                }
                true
            }
            "delete" => {
                if let Some(field) = self.active_text_field_mut() {
                    field.delete();
                }
                true
            }
            "left" => {
                if let Some(field) = self.active_text_field_mut() {
                    field.move_left(shift);
                }
                true
            }
            "right" => {
                if let Some(field) = self.active_text_field_mut() {
                    field.move_right(shift);
                }
                true
            }
            "home" => {
                if let Some(field) = self.active_text_field_mut() {
                    field.move_home(shift);
                }
                true
            }
            "end" => {
                if let Some(field) = self.active_text_field_mut() {
                    field.move_end(shift);
                }
                true
            }
            "space" => {
                self.insert_modal_text(" ");
                true
            }
            _ if key.chars().count() == 1 => {
                self.insert_modal_text(key);
                true
            }
            _ => false,
        }
    }
    pub fn insert_modal_text(&mut self, text: &str) -> bool {
        let Some(field) = self.active_text_field_mut() else {
            return false;
        };
        field.insert_text(text)
    }
}
