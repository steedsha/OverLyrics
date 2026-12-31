//! Settings switch, slider, segmented control, dropdown, and tab animations/actions.

use super::*;

impl Settings {
    pub fn activate_row(&mut self, index: usize, now: f64) -> bool {
        let Some(item) = self.items().get(index).copied() else {
            return false;
        };
        match item.control {
            Control::Switch => {
                self.close_choice();
                self.cycle(index, now);
                true
            }
            Control::Segmented(_) => {
                self.close_choice();
                self.cycle(index, now);
                true
            }
            Control::Choice(_) => {
                self.finish_edit(now, true);
                if self.open_choice == Some(index) {
                    self.close_choice();
                } else {
                    self.open_choice = Some(index);
                    self.set_choice_scroll_immediate(0.0);
                    self.choice_hover=None;
                }
                false
            }
            Control::Text { .. } => self.begin_edit(index),
            Control::Slider { .. } | Control::PlayerOffset(_) | Control::Info(_) | Control::PollQuestion(_) => false,
            Control::Action { .. } => {
                self.finish_edit(now, true);
                self.close_choice();
                match item.key {
                    "lyrics.addArtistAlias" => {
                        let prefill = self.current_track_artist.trim().to_string();
                        let focus = if prefill.is_empty() { 0 } else { 1 };
                        self.modal = Some(SettingsModal::ArtistAlias {
                            from: new_text_field(prefill),
                            to: new_text_field(""),
                            focus,
                        });
                    }
                    "action.privacyPolicy" => {
                        self.modal = Some(SettingsModal::PrivacyPolicy);
                    }
                    "action.resetDefaults" => {
                        if self.reset_confirm_until_ms.is_some_and(|t| now <= t) {
                            self.reset_confirm_until_ms = None;
                            self.pending_action = Some("action.resetDefaults");
                        } else {
                            self.reset_confirm_until_ms = Some(now + 3000.0);
                            self.status = "再次点击「恢复默认」以确认重置".to_string();
                        }
                    }
                    _ => {
                        self.pending_action = Some(item.key);
                    }
                }
                true
            }
            Control::AliasRow(alias_idx) => {
                self.close_choice();
                if let Some((from, _)) = self.artist_aliases().get(alias_idx).cloned() {
                    self.remove_artist_alias(&from, now);
                }
                true
            }
            Control::PollOption(p_idx, idx) => {
                self.close_choice();
                let polls = crate::poll::global().active_polls();
                if let Some(poll) = polls.get(p_idx) {
                    let already_voted = self.voted_poll_options(&poll.id).is_some()
                        || crate::poll::global().voted_options_in_memory(&poll.id).is_some();
                    if !already_voted && !crate::poll::global().is_submitting_poll(&poll.id) {
                        if let Some(opt) = poll.options.get(idx) {
                            let entry = self.poll_selections.entry(poll.id.clone()).or_default();
                            if poll.multiple {
                                if let Some(pos) = entry.iter().position(|id| id == &opt.id) {
                                    entry.remove(pos);
                                } else if let Some(max) = poll.max_select && entry.len() >= max {
                                    self.status = format!("最多可选择 {max} 个选项");
                                    self.status_at_ms = Some(now);
                                } else {
                                    entry.push(opt.id.clone());
                                }
                            } else {
                                entry.clear();
                                entry.push(opt.id.clone());
                            }
                        }
                    }
                }
                false
            }
            Control::PollSubmit(p_idx) => {
                self.close_choice();
                let polls = crate::poll::global().active_polls();
                if let Some(poll) = polls.get(p_idx) {
                    let already_voted = self.voted_poll_options(&poll.id).is_some()
                        || crate::poll::global().voted_options_in_memory(&poll.id).is_some();
                    if already_voted || crate::poll::global().is_submitting() {
                        return false;
                    }
                    let has_sel = self
                        .poll_selections
                        .get(&poll.id)
                        .is_some_and(|ids| {
                            !ids.is_empty()
                                && ids.iter().all(|oid| poll.options.iter().any(|o| &o.id == oid))
                        });
                    if !has_sel {
                        self.status = "请先选择至少一个选项".into();
                        self.status_at_ms = Some(now);
                        return false;
                    }
                    self.poll_submit_target = Some(poll.id.clone());
                    self.pending_action = Some("action.submitPollVote");
                    return true;
                }
                false
            }
        }
    }
    pub fn select_choice_option(&mut self, opt_index: usize, now: f64) -> bool {
        let Some(row_idx) = self.open_choice else {
            return false;
        };
        let Some(item) = self.items().get(row_idx).copied() else {
            self.close_choice();
            return false;
        };
        let Control::Choice(options) = item.control else {
            self.close_choice();
            return false;
        };
        if item.key == "lyrics.aiModel" {
            let provider = self.value("lyrics.aiPreset").as_str().unwrap_or("deepseek").to_owned();
            let opts = self.model_options_for(&provider);
            let Some((key, _, _)) = opts.get(opt_index).cloned() else {
                self.close_choice();
                return false;
            };
            self.close_choice();
            if key == "__custom_add__" {
                self.finish_edit(now, true);
                self.modal = Some(SettingsModal::CustomModel {
                    provider,
                    draft: new_text_field(""),
                });
                return false;
            }
            self.set(item.key, json!(key), now, false);
            return true;
        }
        if item.key == "maxFps" {
            let opts = self.max_fps_options();
            let Some((key, _, _)) = opts.get(opt_index).cloned() else {
                self.close_choice();
                return false;
            };
            self.set(item.key, json!(key), now, false);
            self.close_choice();
            return true;
        }
        let Some((key, _)) = options.get(opt_index).copied() else {
            self.close_choice();
            return false;
        };
        self.set(item.key, json!(key), now, false);
        self.close_choice();
        true
    }
    pub fn dropdown_layout(&self, panel_rect: Box4) -> Option<DropdownPresentation> {
        let row_idx = self.open_choice?;
        let item = self.items().get(row_idx).copied()?;
        let Control::Choice(opts) = item.control else {
            return None;
        };
        let dynamic_opts: Vec<(String, String, bool)> = if item.key == "lyrics.aiModel" {
            let provider = self.value("lyrics.aiPreset").as_str().unwrap_or("deepseek").to_owned();
            self.model_options_for(&provider)
        } else if item.key == "maxFps" {
            self.max_fps_options()
        } else {
            opts.iter().map(|&(k, l)| (k.to_string(), l.to_string(), false)).collect()
        };
        let c = Self::content_for(self.kind, panel_rect);
        let (_, _, row) = self.row_rects(panel_rect).into_iter().find(|(i, _, _)| *i == row_idx)?;
        if row.bottom() < c.y || row.y > c.bottom() {
            return None;
        }
        let pill = Self::choice_pill_rect(row);
        const OPT_H: f32 = 31.0;
        const PAD: f32 = 5.0;
        const MAX_VISIBLE_OPTIONS: usize = 8;
        let total_h = dynamic_opts.len() as f32 * OPT_H + PAD * 2.0;
        let window_bottom = if self.viewport_h > panel_rect.bottom() + 8.0 {
            self.viewport_h - 8.0
        } else {
            panel_rect.bottom() - 8.0
        };
        let min_top = if self.viewport_h > panel_rect.bottom() + 8.0 {
            8.0
        } else {
            c.y
        };
        let max_span = (window_bottom - min_top).max(72.0);
        let max_threshold_h = MAX_VISIBLE_OPTIONS as f32 * OPT_H + PAD * 2.0;
        let list_h = total_h.min(max_span).min(max_threshold_h);
        let below_y = pill.bottom() + 4.0;
        let above_y = pill.y - 4.0 - list_h;
        let list_y = if below_y + list_h <= window_bottom {
            below_y
        } else if above_y >= min_top {
            above_y
        } else {
            (window_bottom - list_h).max(min_top)
        };
        let list_w = pill.w;
        let list_x = pill.x;
        let rect = Box4::new(list_x, list_y, list_w, list_h);
        let max_scroll = (total_h - list_h).max(0.0);
        let scroll = self.choice_scroll.clamp(0.0, max_scroll);
        let current_val = self.value(item.key);
        let selected_idx = if item.key == "maxFps" {
            self.max_fps_selected_index(&dynamic_opts)
        } else {
            dynamic_opts
                .iter()
                .position(|(k, _, _)| Some(k.as_str()) == current_val.as_str())
                .unwrap_or(0)
        };
        let is_color = item.key == "uiAccentColor";
        let right_inset = if max_scroll > 0.5 { 12.0 } else { PAD };
        let opt_w = (rect.w - PAD - right_inset).max(20.0);
        let options = dynamic_opts
            .iter()
            .enumerate()
            .map(|(i, (k, label, is_custom))| {
                let opt_r = Box4::new(
                    rect.x + PAD,
                    rect.y + PAD + i as f32 * OPT_H - scroll,
                    opt_w,
                    OPT_H - 2.0,
                );
                (i, k.clone(), label.clone(), opt_r, i == selected_idx, *is_custom)
            })
            .collect();
        let active=self.choice_hover.unwrap_or(selected_idx).min(dynamic_opts.len().saturating_sub(1));
        let lens_rect=Box4::new(rect.x+PAD,rect.y+PAD+active as f32*OPT_H-scroll+1.,opt_w,OPT_H-2.);
        Some(DropdownPresentation {
            row_index: row_idx,
            option_count: dynamic_opts.len(),
            rect,
            options,
            lens_rect,
            lens_swell:0.,
            max_scroll,
            scroll,
            selected_idx,
            is_color,
            scrollbar_hovered: false,
            scrollbar_press: 0.0,
            glass: None,
        })
    }
    pub fn step_dropdown(&mut self,_panel_rect:Box4,hovered_opt:Option<usize>,_held:bool,_dt_ms:f64){self.choice_hover=hovered_opt;}
    pub fn shared_store(&self)->Option<Arc<ConfigStore>>{self.store.clone()}
    pub fn preview_switch(&mut self,index:usize,fraction:f32){
        if let Some(item)=self.items().get(index).filter(|i|matches!(i.control,Control::Switch)){
            let f = fraction.clamp(0.,1.);
            self.switch_preview=Some((item.key,f));
            self.switch_fracs.insert(item.key, f);
        }
    }
    pub fn finish_switch(&mut self,index:usize,fraction:f32,moved:bool,now:f64){
        self.switch_preview=None;
        if let Some(item)=self.items().get(index).filter(|i|matches!(i.control,Control::Switch)){
            let on=if moved{fraction>=0.5}else{!self.value(item.key).as_bool().unwrap_or(false)};
            self.set(item.key,json!(on),now,false);
        }
    }
    pub fn slider_value(&self, index: usize) -> Option<f64> {
        let item = self.items().get(index).copied()?;
        let (min, _, _) = item.control.slider_bounds()?;
        if let Control::PlayerOffset(idx) = item.control {
            let bucket = self.saved_player_offsets().get(idx).cloned()?;
            let key = format!("lyrics.playerSyncOffsets.{bucket}");
            return Some(self.value(&key).as_f64().unwrap_or(0.0));
        }
        Some(self.value(item.key).as_f64().unwrap_or(min))
    }
    pub fn slide_value(&mut self, index: usize, raw: f64, now: f64) {
        if let Some(item) = self.items().get(index).copied() {
            if let Some((min, max, step)) = item.control.slider_bounds() {
                let rounded = ((raw / step).round() * step).clamp(min, max);
                let v = if rounded.abs() < 1e-6 { 0.0 } else { (rounded * 1e6).round() / 1e6 };
                if let Control::PlayerOffset(idx) = item.control {
                    if let Some(bucket) = self.saved_player_offsets().get(idx).cloned() {
                        let key = format!("lyrics.playerSyncOffsets.{bucket}");
                        self.set(&key, json!(v), now, true);
                    }
                } else {
                    self.set(item.key, json!(v), now, true);
                }
            }
        }
    }
    pub fn slide(&mut self, index: usize, fraction: f32, now: f64) {
        if let Some(item) = self.items().get(index).copied() {
            if let Some((min, max, _)) = item.control.slider_bounds() {
                let raw = min + (max - min) * fraction.clamp(0., 1.) as f64;
                self.slide_value(index, raw, now);
            }
        }
    }
    /// Restores a single slider setting back to its shipped default value (respecting active profile).
    pub fn reset_slider_to_default(&mut self, index: usize, now: f64) -> Option<String> {
        let item = self.items().get(index).copied()?;
        let (min, max, step) = item.control.slider_bounds()?;
        let defaults = oly_core::config::default_config();
        let val = if let Control::PlayerOffset(idx) = item.control {
            let bucket = self.saved_player_offsets().get(idx).cloned()?;
            let key = format!("lyrics.playerSyncOffsets.{bucket}");
            self.set(&key, json!(0.0), now, false);
            0.0
        } else {
            let resolved = self.resolve_key(item.key);
            let raw = match config_path(&resolved) {
                ConfigPath::Document(path) => path
                    .split('.')
                    .try_fold(&defaults, |v, seg| v.get(seg))
                    .and_then(Value::as_f64),
                ConfigPath::Display(field) => defaults["display"].get(field).and_then(Value::as_f64),
                ConfigPath::Profile(field) => {
                    Display::effective_field_for(&defaults, Some(self.active_profile()), field).as_f64()
                }
            };
            let target = raw
                .map(|v| ((v / step).round() * step).clamp(min, max))
                .unwrap_or_else(|| if resolved.starts_with("lyrics.playerSyncOffsets.") { 0.0 } else { min });
            let v = if target.abs() < 1e-6 { 0.0 } else { (target * 1e6).round() / 1e6 };
            self.set(item.key, json!(v), now, false);
            v
        };
        let shown = if (val.fract()).abs() < 1e-4 {
            format!("{}", val.round() as i64)
        } else {
            format!("{val:.2}")
        };
        let msg = format!("已恢复默认：{} ({shown})", item.label);
        self.status = msg.clone();
        Some(msg)
    }
    pub fn cycle(&mut self, index: usize, now: f64) {
        if let Some(item) = self.items().get(index) {
            let v = self.value(item.key);
            match item.control {
                Control::Switch => {
                    self.set(item.key, json!(!v.as_bool().unwrap_or(false)), now, false)
                }
                Control::Choice(_) if item.key == "maxFps" => {
                    let opts = self.max_fps_options();
                    if !opts.is_empty() {
                        let current = self.max_fps_selected_index(&opts);
                        let next_key = opts[(current + 1) % opts.len()].0.clone();
                        self.set(item.key, json!(next_key), now, false);
                    }
                }
                Control::Segmented(options) | Control::Choice(options) => {
                    let current = options
                        .iter()
                        .position(|(k, _)| Some(*k) == v.as_str())
                        .unwrap_or(0);
                    self.set(
                        item.key,
                        json!(options[(current + 1) % options.len()].0),
                        now,
                        false,
                    );
                }
                _ => {}
            }
        }
    }
    pub fn tick(&mut self, now: f64) {
        let dt_ms = self
            .last_tick_ms
            .map(|prev| (now - prev).clamp(0.0, 100.0))
            .unwrap_or(16.0);
        self.last_tick_ms = Some(now);
        self.scroll_spring.update(dt_ms / 1000.0);
        self.scroll = self.scroll_spring.position().max(0.0) as f32;
        self.choice_scroll_spring.update(dt_ms / 1000.0);
        self.choice_scroll = self.choice_scroll_spring.position().max(0.0) as f32;
        if self.status != self.last_status {
            self.last_status = self.status.clone();
            if self.status.is_empty() {
                self.status_at_ms = None;
            } else {
                self.status_at_ms = Some(now);
            }
        }
        let toast_target = if self.status_at_ms.is_some_and(|t| now - t < 2600.0) {
            1.0
        } else {
            0.0
        };
        self.status_alpha = crate::player::model::step_opacity(
            self.status_alpha,
            toast_target,
            dt_ms,
            if toast_target > 0.5 { 160.0 } else { 260.0 },
            false,
        );
        if toast_target == 0.0 && self.status_alpha <= 0.002 && !self.status.is_empty() {
            self.status.clear();
            self.last_status.clear();
            self.status_at_ms = None;
        }
        let sw_rate = 1.0 - (-dt_ms as f32 / 55.0).exp();
        if self.open || self.switches_moving {
            self.switches_moving = false;
            for page_idx in 0..self.pages().len() {
                for item in self.items_on(page_idx) {
                    if matches!(item.control, Control::Switch) {
                        let on = self.value(item.key).as_bool().unwrap_or(false);
                        let target = self
                            .switch_preview
                            .filter(|(key, _)| *key == item.key)
                            .map(|(_, f)| f)
                            .unwrap_or(if on { 1.0 } else { 0.0 });
                        let frac = self.switch_fracs.entry(item.key).or_insert(target);
                        *frac += (target - *frac) * sw_rate;
                        if (target - *frac).abs() < 0.002 {
                            *frac = target;
                        } else {
                            self.switches_moving = true;
                        }
                    }
                }
            }
        }
        if self.outgoing_page.is_some() {
            let step = (dt_ms as f32 / 240.0).max(0.0);
            self.page_anim = (self.page_anim + step).min(1.0);
            if self.page_anim >= 1.0 {
                self.outgoing_page = None;
            }
        }
        let drag_target = if self.source_drag.is_some() { 1.0 } else { 0.0 };
        self.source_drag_swell = crate::player::model::step_opacity(
            self.source_drag_swell,
            drag_target,
            dt_ms,
            if drag_target > 0.5 { 150.0 } else { 200.0 },
            false,
        );
        if !self.source_row_offsets.is_empty() {
            let dt_s = (dt_ms as f32 / 1000.0).clamp(0.0, 0.05);
            let stiffness = 145.0_f32;
            let damping = 23.0_f32;
            self.source_row_offsets.retain(|_, (pos, vel)| {
                let acc = -stiffness * *pos - damping * *vel;
                *vel += acc * dt_s;
                *pos += *vel * dt_s;
                pos.abs() > 0.12 || vel.abs() > 0.5
            });
        }
        if self.pending() && now >= self.deadline {
            let patch = std::mem::replace(&mut self.pending, json!({}));
            self.status = match &self.store {
                Some(store) => match store.patch(patch) {
                    Ok(_) => String::new(),
                    Err(e) => format!("保存失败：{e}"),
                },
                None => "回放预览 · 本次会话生效".into(),
            };
        }
    }
    pub fn select_visual_card_at(&mut self, index: usize, x: f32, row: Box4, now: f64) -> bool {
        let Some(item) = self.items().get(index).copied() else {
            return false;
        };
        let Control::Segmented(options) = item.control else {
            return false;
        };
        if options.is_empty() {
            return false;
        }
        let cards = Self::visual_card_rects(row, options.len());
        let slot = cards
            .iter()
            .enumerate()
            .min_by(|(_, a), (_, b)| {
                let da = (x - a.centre().0).abs();
                let db = (x - b.centre().0).abs();
                da.total_cmp(&db)
            })
            .map(|(i, _)| i)
            .unwrap_or(0);
        if let Some((key, _)) = options.get(slot).copied() {
            self.close_choice();
            self.set(item.key, json!(key), now, false);
            return true;
        }
        false
    }

    pub fn step_segmented(&mut self, rect: Box4, dt_ms: f64) {
        for (_, item, row) in self.row_rects(rect) {
            if let Control::Segmented(options) = item.control {
                if Self::is_visual_card_key(item.key) {
                    continue;
                }
                let count = options.len().max(1);
                let track = Self::segmented_track_rect(row, count);
                let val = self.value(item.key);
                let selected = options
                    .iter()
                    .position(|(k, _)| Some(*k) == val.as_str())
                    .unwrap_or(0);
                let held = self.segmented_drag.is_some_and(|(k, _)| k == item.key);
                let target_slot = self
                    .segmented_drag
                    .filter(|(k, _)| *k == item.key)
                    .map(|(_, s)| s)
                    .unwrap_or(selected)
                    .min(count.saturating_sub(1));
                let cell_w = track.w / count as f32;
                let slot_x = target_slot as f32 * cell_w + 2.0;
                let slot_w = (cell_w - 4.0).max(16.0);
                let lens = self.segmented_lenses.entry(item.key).or_default();
                lens.step(slot_x, slot_w, held, dt_ms);
            }
        }
    }
    pub fn segmented_track_rect(row: Box4, count: usize) -> Box4 {
        let count = count.max(1);
        let cell_w = match count {
            1 => 72.0,
            2 | 3 => 60.0,
            _ => 56.0,
        };
        let preferred = (count as f32 * cell_w + 8.0).min(row.w * 0.72);
        let min_label = if count >= 4 { 72.0 } else { 96.0 };
        let w = preferred.min((row.w - min_label).max(108.0));
        Box4::new(row.right() - 8.0 - w, row.y + (row.h - 34.0) * 0.5, w, 34.0)
    }
    pub fn begin_segmented_drag(&mut self, key: &'static str, x: f32, track: Box4, count: usize) {
        let lens = self.segmented_lenses.entry(key).or_default();
        lens.update_drag(x, track.x, track.w, count, 2.0);
        let slot = lens.slot_at(track.x, track.w, count, x);
        self.segmented_drag = Some((key, slot));
    }
    pub fn update_segmented_drag(&mut self, key: &'static str, x: f32, track: Box4, count: usize) {
        let lens = self.segmented_lenses.entry(key).or_default();
        lens.update_drag(x, track.x, track.w, count, 2.0);
        let slot = lens.slot_at(track.x, track.w, count, x);
        self.segmented_drag = Some((key, slot));
    }
    pub fn finish_segmented_drag(
        &mut self,
        index: usize,
        x: f32,
        track: Box4,
        count: usize,
        now: f64,
    ) -> bool {
        self.segmented_drag = None;
        let Some(item) = self.items().get(index).copied() else {
            return false;
        };
        let Control::Segmented(options) = item.control else {
            return false;
        };
        let slot = if let Some(lens) = self.segmented_lenses.get_mut(item.key) {
            let s = lens.slot_at_release(track.x, track.w, count, x);
            lens.end_drag();
            s
        } else {
            0
        };
        if let Some((k, _)) = options.get(slot).copied() {
            self.set(item.key, json!(k), now, false);
            return true;
        }
        false
    }
    pub fn cancel_segmented_drag(&mut self) {
        if let Some((key, _)) = self.segmented_drag.take() {
            if let Some(lens) = self.segmented_lenses.get_mut(key) {
                lens.end_drag();
            }
        }
    }
    pub fn step_tabs(&mut self, rect: Box4, held: bool, dt_ms: f64) {
        let count = self.pages().len() as f32;
        if self.kind == SettingsKind::Application {
            let cell_h = 38.0;
            let slot_y = self.page as f32 * cell_h + 1.0;
            self.tab_lens.step(slot_y, 32.0, held, dt_ms);
        } else {
            let track_w = rect.w - 24.0;
            let cell_w = track_w / count;
            let slot_x = self.page as f32 * cell_w + 5.0;
            let slot_w = (cell_w - 10.0).max(20.0);
            self.tab_lens.step(slot_x, slot_w, held, dt_ms);
        }
    }
}
