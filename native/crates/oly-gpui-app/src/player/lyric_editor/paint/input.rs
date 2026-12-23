use super::super::*;

impl LyricEditorView {
    pub(super) fn resolve_cursor(&self, hovered_hit: Option<Hit>) -> CursorStyle {
        if self.word_drag.is_some()
            || matches!(
                self.clip_drag.as_ref().map(|d| d.kind),
                Some(ClipDragKind::LeftEdge | ClipDragKind::RightEdge)
            )
            || matches!(hovered_hit, Some(Hit::DetailSeam(_)))
        {
            CursorStyle::ResizeLeftRight
        } else if self.clip_drag.is_some() {
            CursorStyle::ClosedHand
        } else if let Some(Hit::NleClip(ci)) = hovered_hit {
            if let (Some((mx, _)), Some((_, cr))) = (
                self.cursor,
                self.clip_rects.iter().find(|(i, _)| *i == ci),
            ) {
                let edge = 9.0_f32.min(cr.w * 0.3);
                if mx <= cr.x + edge || mx >= cr.right() - edge {
                    CursorStyle::ResizeLeftRight
                } else {
                    CursorStyle::OpenHand
                }
            } else {
                CursorStyle::PointingHand
            }
        } else if let Some(Hit::DetailWord(wi)) = hovered_hit {
            if let (Some((mx, _)), Some((_, wr))) = (
                self.cursor,
                self.word_rects.iter().find(|(i, _)| *i == wi),
            ) {
                let edge = 8.0_f32.min(wr.w * 0.28);
                if mx <= wr.x + edge || mx >= wr.right() - edge {
                    CursorStyle::ResizeLeftRight
                } else {
                    CursorStyle::OpenHand
                }
            } else {
                CursorStyle::PointingHand
            }
        } else if matches!(hovered_hit, Some(Hit::Field(_) | Hit::StageInlineEdit(_))) {
            CursorStyle::IBeam
        } else if hovered_hit.is_some() {
            CursorStyle::PointingHand
        } else {
            CursorStyle::Arrow
        }
    }

    pub(super) fn handle_mouse_move(
        &mut self,
        ev: &MouseMoveEvent,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let (mx, my) = (f32::from(ev.position.x), f32::from(ev.position.y));
        self.cursor = Some((mx, my));

        if self.nle_scrubbing {
            let t = self.nle_x_to_ms(mx);
            self.request_seek_ms(t, cx);
            cx.notify();
            return;
        }
        if let Some((start_x, orig_scroll)) = self.nle_scroll_drag {
            let song_ms = self.song_duration_ms();
            let dx = (mx - start_x) as f64;
            let ratio = dx / self.nle_track_rect.w.max(80.0) as f64;
            self.nle_scroll_ms = (orig_scroll + ratio * song_ms).max(0.0);
            cx.notify();
            return;
        }
        if let Some(drag) = self.clip_drag.clone() {
            let dx_ms =
                (((mx - drag.start_x) as f64 / self.nle_px_per_sec as f64) * 1000.0).round() as i64;
            match drag.kind {
                ClipDragKind::LeftEdge => {
                    let target = self.snap_nle_ms(drag.orig_start_ms + dx_ms, drag.row_idx);
                    self.doc.resize_row_start_from_snapshot(
                        drag.row_idx,
                        &drag.orig_words,
                        drag.orig_end_ms,
                        target,
                    );
                }
                ClipDragKind::RightEdge => {
                    let target = self.snap_nle_ms(drag.orig_end_ms + dx_ms, drag.row_idx);
                    self.doc.resize_row_end_from_snapshot(
                        drag.row_idx,
                        &drag.orig_words,
                        drag.orig_start_ms,
                        target,
                    );
                }
                ClipDragKind::Move => {
                    let snapped_s = self.snap_nle_ms(drag.orig_start_ms + dx_ms, drag.row_idx);
                    let eff_delta = snapped_s - drag.orig_start_ms;
                    self.doc.move_row_from_snapshot(
                        drag.row_idx,
                        drag.orig_start_ms,
                        drag.orig_end_ms,
                        &drag.orig_words,
                        eff_delta,
                    );
                }
            }
            self.push_live_preview(cx);
            cx.notify();
            return;
        }
        if let Some(drag) = self.word_drag {
            let dx_ms = ((mx - drag.start_x) as f64 * drag.ms_per_px).round() as i64;
            match drag.kind {
                WordDragKind::Seam(left_wi) => {
                    let target = self.snap_detail_ms(drag.orig_start_ms + dx_ms);
                    self.doc.set_word_seam_live(drag.row_idx, left_wi, target);
                }
                WordDragKind::LeftEdge => {
                    let ns = self
                        .snap_detail_ms(drag.orig_start_ms + dx_ms)
                        .min(drag.orig_end_ms - 20)
                        .max(0);
                    self.doc
                        .set_word_timing_live(drag.row_idx, drag.word_idx, ns, drag.orig_end_ms);
                }
                WordDragKind::RightEdge => {
                    let ne = self
                        .snap_detail_ms(drag.orig_end_ms + dx_ms)
                        .max(drag.orig_start_ms + 20);
                    self.doc
                        .set_word_timing_live(drag.row_idx, drag.word_idx, drag.orig_start_ms, ne);
                }
                WordDragKind::Move => {
                    let dur = drag.orig_end_ms - drag.orig_start_ms;
                    let s = self.snap_detail_ms(drag.orig_start_ms + dx_ms).max(0);
                    self.doc
                        .set_word_timing_live(drag.row_idx, drag.word_idx, s, s + dur);
                }
            }
            self.push_live_preview(cx);
            cx.notify();
            return;
        }
        if let Some((af, rect)) = self.text_drag {
            if ev.dragging() {
                self.active_field = Some(af);
                let (fs, bold) = if af == ActiveField::InlineRowText {
                    (17.0, true)
                } else {
                    (13.0, false)
                };
                if let Some(field) = self.active_field_mut() {
                    let idx = field.hit_char_index(window, rect.x, rect.w, 10.0, 12.0, fs, bold, mx);
                    field.extend_selection(idx);
                    cx.notify();
                }
                return;
            }
        }
        cx.notify();
    }

    pub(super) fn handle_scroll(
        &mut self,
        ev: &ScrollEvent,
        nle_y: f32,
        insp_w: f32,
        cx: &mut Context<Self>,
    ) {
        let (mx, my) = (f32::from(ev.position.x), f32::from(ev.position.y));
        let (dx, dy) = match ev.delta {
            ScrollDelta::Lines(p) => (-p.x * 48.0, -p.y * 54.0),
            ScrollDelta::Pixels(p) => (-f32::from(p.x), -f32::from(p.y)),
        };
        if my >= nle_y {
            if ev.modifiers.control || ev.modifiers.platform {
                let anchor_ms = self.nle_x_to_ms(mx);
                let factor = if dy < 0.0 { 1.18 } else { 0.85 };
                self.nle_px_per_sec = (self.nle_px_per_sec * factor).clamp(24.0, 560.0);
                let rel_px = (mx - self.nle_track_rect.x) as f64;
                self.nle_scroll_ms =
                    (anchor_ms - (rel_px / self.nle_px_per_sec as f64) * 1000.0).max(0.0);
            } else {
                let pan_px = if dx.abs() > 0.5 { dx } else { dy };
                let pan_ms = (pan_px as f64 / self.nle_px_per_sec as f64) * 1000.0 * 1.4;
                self.nle_scroll_ms = (self.nle_scroll_ms + pan_ms).max(0.0);
            }
            cx.notify();
        } else if mx >= insp_w && my >= TOOLBAR_H {
            let max_scroll = (self.total_stage_height() - self.last_stage_h).max(0.0);
            self.stage_target_y = (self.stage_target_y + dy * 1.35).clamp(0.0, max_scroll);
            cx.notify();
        }
    }

    pub(super) fn handle_key_down(&mut self, ev: &KeyDownEvent, cx: &mut Context<Self>) {
        let key = ev.keystroke.key.as_str();
        let ctrl = ev.keystroke.modifiers.control || ev.keystroke.modifiers.platform;
        let shift = ev.keystroke.modifiers.shift;

        if self.active_field.is_some() {
            if ctrl && key == "a" {
                if let Some(f) = self.active_field_mut() {
                    f.select_all();
                }
                cx.notify();
                return;
            }
            if ctrl && key == "c" {
                if let Some(f) = self.active_field_mut() {
                    if let Some((lo, hi)) = f.selection() {
                        let b0 = TextFieldState::char_to_utf8_offset(&f.text, lo);
                        let b1 = TextFieldState::char_to_utf8_offset(&f.text, hi);
                        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
                            f.text[b0..b1].to_string(),
                        ));
                    }
                }
                return;
            }
            if ctrl && key == "x" {
                if let Some(f) = self.active_field_mut() {
                    if let Some((lo, hi)) = f.selection() {
                        let b0 = TextFieldState::char_to_utf8_offset(&f.text, lo);
                        let b1 = TextFieldState::char_to_utf8_offset(&f.text, hi);
                        cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
                            f.text[b0..b1].to_string(),
                        ));
                        f.backspace();
                    }
                }
                self.commit_active_field(cx);
                cx.notify();
                return;
            }
            if ctrl && key == "v" {
                if let Some(txt) = cx.read_from_clipboard().and_then(|c| c.text()) {
                    if let Some(f) = self.active_field_mut() {
                        f.insert_text(&txt);
                    }
                    self.commit_active_field(cx);
                    cx.notify();
                }
                return;
            }
            match key {
                "escape" | "enter" | "return" => {
                    self.active_field = None;
                    cx.notify();
                    return;
                }
                "backspace" => {
                    if let Some(f) = self.active_field_mut() {
                        f.backspace();
                    }
                    self.commit_active_field(cx);
                    cx.notify();
                    return;
                }
                "delete" => {
                    if let Some(f) = self.active_field_mut() {
                        f.delete();
                    }
                    self.commit_active_field(cx);
                    cx.notify();
                    return;
                }
                "left" => {
                    if let Some(f) = self.active_field_mut() {
                        f.move_left(shift);
                    }
                    cx.notify();
                    return;
                }
                "right" => {
                    if let Some(f) = self.active_field_mut() {
                        f.move_right(shift);
                    }
                    cx.notify();
                    return;
                }
                "home" => {
                    if let Some(f) = self.active_field_mut() {
                        f.move_home(shift);
                    }
                    cx.notify();
                    return;
                }
                "end" => {
                    if let Some(f) = self.active_field_mut() {
                        f.move_end(shift);
                    }
                    cx.notify();
                    return;
                }
                _ => return,
            }
        }

        if ctrl && key == "z" {
            if self.doc.undo() {
                self.selected_row = self.selected_row.min(self.doc.rows.len().saturating_sub(1));
                self.sync_fields_from_selection();
                self.status_msg = "已撤销".into();
                self.push_live_preview(cx);
                cx.notify();
            }
        } else if ctrl && (key == "y" || (shift && key == "z")) {
            if self.doc.redo() {
                self.selected_row = self.selected_row.min(self.doc.rows.len().saturating_sub(1));
                self.sync_fields_from_selection();
                self.status_msg = "已重做".into();
                self.push_live_preview(cx);
                cx.notify();
            }
        } else if ctrl && key == "s" {
            self.save_to_local_store(cx);
            cx.notify();
        } else if key == "space" {
            self.request_toggle_play(cx);
        } else if key == "f2" {
            let now_ms = self.bridge.read_play_state().position_ms.round() as i64;
            let (nr, nw) = self.doc.tap_sync(self.selected_row, self.selected_word, now_ms);
            self.selected_row = nr;
            self.selected_word = nw;
            self.sync_fields_from_selection();
            self.center_stage_on_selected();
            self.ensure_nle_shows_selected();
            self.status_msg = format!("已踩点 {} → 下一项", fmt_ms(now_ms));
            self.push_live_preview(cx);
            cx.notify();
        } else if key == "up" && self.selected_row > 0 {
            self.selected_row -= 1;
            self.sync_fields_from_selection();
            self.center_stage_on_selected();
            self.ensure_nle_shows_selected();
            cx.notify();
        } else if key == "down" && self.selected_row + 1 < self.doc.rows.len() {
            self.selected_row += 1;
            self.sync_fields_from_selection();
            self.center_stage_on_selected();
            self.ensure_nle_shows_selected();
            cx.notify();
        }
    }
}
