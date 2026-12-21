use super::*;

impl Render for LyricEditorView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if self.parent.upgrade().is_none() {
            window.remove_window();
            return div().into_any_element();
        }

        let vp = window.viewport_size();
        let vw = f32::from(vp.width).max(720.0);
        let vh = f32::from(vp.height).max(520.0);
        let play = self.bridge.read_play_state();

        let nle_h = NLE_H.min((vh - TOOLBAR_H - STATUS_H) * 0.52).max(196.0);
        let upper_h = (vh - TOOLBAR_H - STATUS_H - nle_h).max(180.0);
        let nle_y = TOOLBAR_H + upper_h;
        self.last_stage_h = upper_h;

        let insp_w = INSPECTOR_W.min(vw * 0.42).max(320.0);
        let insp_rect = Box4::new(0.0, TOOLBAR_H, insp_w, upper_h);
        let stage_rect = Box4::new(insp_w, TOOLBAR_H, (vw - insp_w).max(240.0), upper_h);
        let nle_rect = Box4::new(0.0, nle_y, vw, nle_h);

        // Clamp NLE horizontal scroll
        let song_ms = self.song_duration_ms();
        let nle_track_x = NLE_TRACK_LABEL_W;
        let nle_track_w = (vw - nle_track_x - 10.0).max(120.0);
        let visible_ms = (nle_track_w as f64 / self.nle_px_per_sec as f64) * 1000.0;
        let max_nle_scroll = (song_ms - visible_ms * 0.5).max(0.0);
        self.nle_scroll_ms = self.nle_scroll_ms.clamp(0.0, max_nle_scroll);

        // Compute NLE sub-regions
        let nle_bar_h = 28.0;
        let ruler_y = nle_y + nle_bar_h;
        let ruler_h = 22.0;
        let lead_track_y = ruler_y + ruler_h + 4.0;
        let lead_track_h = 34.0;
        let bg_track_y = lead_track_y + lead_track_h + 4.0;
        let bg_track_h = 28.0;
        let hscroll_y = bg_track_y + bg_track_h + 5.0;
        let hscroll_h = 8.0;
        let detail_y = hscroll_y + hscroll_h + 8.0;
        let detail_h = (nle_rect.bottom() - detail_y - 6.0).max(76.0);

        let nle_ruler_rect = Box4::new(nle_track_x, ruler_y, nle_track_w, ruler_h);
        let nle_tracks_rect = Box4::new(
            nle_track_x,
            lead_track_y - 2.0,
            nle_track_w,
            (bg_track_y + bg_track_h) - (lead_track_y - 2.0) + 2.0,
        );
        self.nle_track_rect = nle_tracks_rect;
        let hscroll_rect = Box4::new(nle_track_x, hscroll_y, nle_track_w, hscroll_h);
        let detail_rect = Box4::new(nle_track_x, detail_y, nle_track_w, detail_h);
        self.detail_rect = detail_rect;

        // Clear frame hit targets — push lower-layer scrollable content FIRST, chrome LAST!
        self.hot.clear();
        self.clip_rects.clear();
        self.word_rects.clear();
        self.seam_xs.clear();

        // 1) Right Lyric Stage rows (clipped to stage_rect)
        let mut visible_stage_rows: Vec<(usize, Box4, Option<Box4>)> = Vec::new();
        let mut float_actions: Option<(Box4, Box4, Box4)> = None;
        let mut cursor_y = STAGE_TOP_PAD;
        let stage_inner_x = stage_rect.x + 28.0;
        let stage_inner_w = (stage_rect.w - 56.0).max(160.0);
        for (i, row) in self.doc.rows.iter().enumerate() {
            let rh = if row.is_bg() { STAGE_BG_ROW_H } else { STAGE_ROW_H };
            let screen_y = stage_rect.y + cursor_y - self.stage_scroll_y;
            cursor_y += rh;
            if screen_y + rh <= stage_rect.y || screen_y >= stage_rect.bottom() {
                continue;
            }
            let indent = if row.is_bg() { 26.0 } else { 0.0 };
            let card = Box4::new(stage_inner_x + indent, screen_y + 4.0, stage_inner_w - indent, rh - 8.0);
            if let Some(cc) = clip_box(card, stage_rect) {
                self.hot.push((Hit::StageRow(i), cc));
            }
            let mut inline_box = None;
            if i == self.selected_row {
                if self.active_field == Some(ActiveField::InlineRowText) {
                    let ib = Box4::new(card.x + 12.0, card.y + 8.0, (card.w - 24.0).max(100.0), 30.0);
                    if let Some(cib) = clip_box(ib, stage_rect) {
                        self.hot.push((Hit::StageInlineEdit(i), cib));
                    }
                    inline_box = Some(ib);
                }
                // Floating quick action pills on top-right of selected box
                let pill_y = (card.y - 26.0).max(stage_rect.y + 4.0);
                let b_del = Box4::new(card.right() - 52.0, pill_y, 52.0, 22.0);
                let b_bg = Box4::new(b_del.x - 6.0 - 66.0, pill_y, 66.0, 22.0);
                let b_lead = Box4::new(b_bg.x - 6.0 - 66.0, pill_y, 66.0, 22.0);
                float_actions = Some((b_lead, b_bg, b_del));
            }
            visible_stage_rows.push((i, card, inline_box));
        }

        // 2) Bottom NLE full-song tracks (clipped to nle_tracks_rect)
        self.hot.push((Hit::NleTrackBg, nle_tracks_rect));
        let mut deferred_sel_clip: Option<(usize, Box4)> = None;
        for (i, row) in self.doc.rows.iter().enumerate() {
            let x0 = self.nle_ms_to_x(row.start_ms as f64);
            let x1 = self.nle_ms_to_x(row.end_ms as f64);
            if x1 < nle_tracks_rect.x - 4.0 || x0 > nle_tracks_rect.right() + 4.0 {
                continue;
            }
            let (ty, th) = if row.is_bg() {
                (bg_track_y, bg_track_h)
            } else {
                (lead_track_y, lead_track_h)
            };
            let cr = Box4::new(x0, ty, (x1 - x0).max(14.0), th);
            self.clip_rects.push((i, cr));
            if let Some(clipped) = clip_box(cr, nle_tracks_rect) {
                if i == self.selected_row {
                    deferred_sel_clip = Some((i, clipped));
                } else {
                    self.hot.push((Hit::NleClip(i), clipped));
                }
            }
        }
        if let Some((i, clipped)) = deferred_sel_clip {
            self.hot.push((Hit::NleClip(i), clipped));
        }
        self.hot.push((Hit::NleRuler, nle_ruler_rect));
        self.hot.push((Hit::NleScrollbar, hscroll_rect));

        // 3) Bottom word detail strip (clipped to detail_rect)
        let detail_clip = Box4::new(detail_rect.x + 1.0, detail_rect.y + 1.0, (detail_rect.w - 2.0).max(1.0), (detail_rect.h - 2.0).max(1.0));
        self.hot.push((Hit::DetailBg, detail_clip));
        if let Some(row) = self.doc.rows.get(self.selected_row) {
            let (t0, t1) = if let Some(drag) = self.word_drag {
                drag.locked_span
            } else {
                let mut min_t = row.start_ms;
                let mut max_t = row.end_ms;
                for w in &row.words {
                    min_t = min_t.min(w.start_ms);
                    max_t = max_t.max(w.end_ms);
                }
                let pad = ((max_t - min_t) / 14).clamp(100, 400);
                let lo = (min_t - pad).max(0);
                let hi = (max_t + pad).max(lo + 400);
                (lo, hi)
            };
            self.detail_span = (t0, t1);
            let span = (t1 - t0).max(1) as f32;
            let inner_x = detail_rect.x + 10.0;
            let inner_w = (detail_rect.w - 20.0).max(80.0);
            let word_y = detail_rect.y + 22.0;
            let word_h = (detail_rect.h - 28.0).max(40.0);

            let mut deferred_sel_w: Option<(usize, Box4)> = None;
            for (wi, w) in row.words.iter().enumerate() {
                let x0 = inner_x + ((w.start_ms - t0) as f32 / span) * inner_w;
                let x1 = inner_x + ((w.end_ms - t0) as f32 / span) * inner_w;
                let wr = Box4::new(x0, word_y, (x1 - x0).max(14.0), word_h);
                self.word_rects.push((wi, wr));
                if let Some(cwr) = clip_box(wr, detail_clip) {
                    if self.selected_word == Some(wi) {
                        deferred_sel_w = Some((wi, cwr));
                    } else {
                        self.hot.push((Hit::DetailWord(wi), cwr));
                    }
                }
            }
            if let Some((wi, cwr)) = deferred_sel_w {
                self.hot.push((Hit::DetailWord(wi), cwr));
            }
            // Push-pull seam hit targets between adjacent words (highest priority in detail strip)
            for wi in 0..row.words.len().saturating_sub(1) {
                let gap = (row.words[wi + 1].start_ms - row.words[wi].end_ms).abs();
                if gap <= 80 {
                    let seam_t = (row.words[wi].end_ms + row.words[wi + 1].start_ms) / 2;
                    let sx = inner_x + ((seam_t - t0) as f32 / span) * inner_w;
                    self.seam_xs.push((wi, sx));
                    let seam_r = Box4::new(sx - 5.0, word_y, 10.0, word_h);
                    if let Some(csr) = clip_box(seam_r, detail_clip) {
                        self.hot.push((Hit::DetailSeam(wi), csr));
                    }
                }
            }
        }

        // 4) Floating action pills on selected stage box (higher priority than stage rows)
        if let Some((b_lead, b_bg, b_del)) = float_actions {
            if let Some(r) = clip_box(b_lead, stage_rect) {
                self.hot.push((Hit::InsertLead, r));
            }
            if let Some(r) = clip_box(b_bg, stage_rect) {
                self.hot.push((Hit::InsertHarmony, r));
            }
            if let Some(r) = clip_box(b_del, stage_rect) {
                self.hot.push((Hit::DeleteRow, r));
            }
        }

        // 5) NLE toolbar controls
        let nle_tb_y = nle_y + 4.0;
        let b_zoom_out = Box4::new(vw - 264.0, nle_tb_y, 26.0, 20.0);
        let b_zoom_in = Box4::new(vw - 180.0, nle_tb_y, 26.0, 20.0);
        let b_snap = Box4::new(vw - 146.0, nle_tb_y, 64.0, 20.0);
        let b_follow = Box4::new(vw - 76.0, nle_tb_y, 66.0, 20.0);
        self.hot.push((Hit::NleZoomOut, b_zoom_out));
        self.hot.push((Hit::NleZoomIn, b_zoom_in));
        self.hot.push((Hit::NleSnapToggle, b_snap));
        self.hot.push((Hit::NleFollowToggle, b_follow));

        // 6) Upper-left Inspector controls
        let ix = 14.0_f32;
        let iw = insp_w - 28.0;
        let mut iy = TOOLBAR_H + 12.0;

        let role_w = ((iw - 46.0 - 12.0) / 3.0).max(70.0);
        let b_role_lead = Box4::new(ix + 46.0, iy, role_w, 24.0);
        let b_role_duet = Box4::new(b_role_lead.right() + 6.0, iy, role_w, 24.0);
        let b_role_bg = Box4::new(b_role_duet.right() + 6.0, iy, role_w, 24.0);
        self.hot.push((Hit::Role(EditorRole::Lead), b_role_lead));
        self.hot.push((Hit::Role(EditorRole::Duet), b_role_duet));
        self.hot.push((Hit::Role(EditorRole::Harmony), b_role_bg));
        iy += 32.0;

        let mut sx = ix + 40.0;
        let next_tbtn = |hot: &mut Vec<(Hit, Box4)>, x: &mut f32, hit: Hit, w: f32, y: f32| -> Box4 {
            let r = Box4::new(*x, y, w, 22.0);
            hot.push((hit, r));
            *x += w + 4.0;
            r
        };
        let b_s_m100 = next_tbtn(&mut self.hot, &mut sx, Hit::StartNudge(-100), 38.0, iy);
        let b_s_m20 = next_tbtn(&mut self.hot, &mut sx, Hit::StartNudge(-20), 34.0, iy);
        let s_val_x = sx;
        sx += 78.0;
        let b_s_now = next_tbtn(&mut self.hot, &mut sx, Hit::StartSetNow, 40.0, iy);
        let b_s_p20 = next_tbtn(&mut self.hot, &mut sx, Hit::StartNudge(20), 34.0, iy);
        let b_s_p100 = next_tbtn(&mut self.hot, &mut sx, Hit::StartNudge(100), 38.0, iy);
        iy += 28.0;

        sx = ix + 40.0;
        let b_e_m100 = next_tbtn(&mut self.hot, &mut sx, Hit::EndNudge(-100), 38.0, iy);
        let b_e_m20 = next_tbtn(&mut self.hot, &mut sx, Hit::EndNudge(-20), 34.0, iy);
        let e_val_x = sx;
        sx += 78.0;
        let b_e_now = next_tbtn(&mut self.hot, &mut sx, Hit::EndSetNow, 40.0, iy);
        let b_e_p20 = next_tbtn(&mut self.hot, &mut sx, Hit::EndNudge(20), 34.0, iy);
        let b_e_p100 = next_tbtn(&mut self.hot, &mut sx, Hit::EndNudge(100), 38.0, iy);
        iy += 32.0;

        let fx = ix + 40.0;
        let fw = (iw - 40.0).max(160.0);
        let r_field_text = Box4::new(fx, iy, fw, 28.0);
        let r_field_trans = Box4::new(fx, iy + 36.0, fw, 28.0);
        let r_field_roma = Box4::new(fx, iy + 72.0, fw, 28.0);
        self.hot.push((Hit::Field(ActiveField::RowText), r_field_text));
        self.hot.push((Hit::Field(ActiveField::RowTrans), r_field_trans));
        self.hot.push((Hit::Field(ActiveField::RowRoma), r_field_roma));
        iy += 110.0;

        // Word edit row inside inspector
        let word_field_r = Box4::new(fx, iy, (fw * 0.44).max(96.0), 26.0);
        self.hot.push((Hit::Field(ActiveField::WordText), word_field_r));
        let mut wx = word_field_r.right() + 6.0;
        let b_w_split = Box4::new(wx, iy + 1.0, 44.0, 24.0);
        wx += 48.0;
        let b_w_merge = Box4::new(wx, iy + 1.0, 56.0, 24.0);
        wx += 60.0;
        let b_auto_split = Box4::new(wx, iy + 1.0, (ix + iw - wx).max(66.0), 24.0);
        self.hot.push((Hit::WordSplit, b_w_split));
        self.hot.push((Hit::WordMerge, b_w_merge));
        self.hot.push((Hit::AutoSplit, b_auto_split));
        iy += 34.0;

        let b_w_sno = Box4::new(fx, iy, 68.0, 24.0);
        let b_w_eno = Box4::new(b_w_sno.right() + 6.0, iy, 68.0, 24.0);
        let b_ins_lead_insp = Box4::new(b_w_eno.right() + 10.0, iy, 66.0, 24.0);
        let b_ins_bg_insp = Box4::new(b_ins_lead_insp.right() + 6.0, iy, (ix + iw - (b_ins_lead_insp.right() + 6.0)).max(64.0), 24.0);
        self.hot.push((Hit::WordStartNow, b_w_sno));
        self.hot.push((Hit::WordEndNow, b_w_eno));
        self.hot.push((Hit::InsertLead, b_ins_lead_insp));
        self.hot.push((Hit::InsertHarmony, b_ins_bg_insp));

        // 7) Top toolbar buttons pushed LAST (highest hit priority)
        let btn_h = 28.0_f32;
        let tb_y = (TOOLBAR_H - btn_h) * 0.5;
        let mut lx = 14.0_f32;
        let push_btn = |hot: &mut Vec<(Hit, Box4)>, x: &mut f32, hit: Hit, w: f32| -> Box4 {
            let r = Box4::new(*x, tb_y, w, btn_h);
            hot.push((hit, r));
            *x += w + 6.0;
            r
        };
        let b_play = push_btn(&mut self.hot, &mut lx, Hit::PlayToggle, 58.0);
        let b_back = push_btn(&mut self.hot, &mut lx, Hit::SeekBack, 40.0);
        let b_fwd = push_btn(&mut self.hot, &mut lx, Hit::SeekFwd, 40.0);
        lx += 94.0;
        let b_tap = push_btn(&mut self.hot, &mut lx, Hit::TapSync, 94.0);
        let b_undo = push_btn(&mut self.hot, &mut lx, Hit::Undo, 44.0);
        let b_redo = push_btn(&mut self.hot, &mut lx, Hit::Redo, 44.0);
        let b_shift_m = push_btn(&mut self.hot, &mut lx, Hit::ShiftAllMinus, 74.0);
        let b_shift_p = push_btn(&mut self.hot, &mut lx, Hit::ShiftAllPlus, 74.0);

        let b_save = Box4::new(vw - 14.0 - 92.0, tb_y, 92.0, btn_h);
        let b_export = Box4::new(b_save.x - 8.0 - 98.0, tb_y, 98.0, btn_h);
        self.hot.push((Hit::Export, b_export));
        self.hot.push((Hit::Save, b_save));

        // Cursor style feedback
        let hovered_hit = self
            .cursor
            .and_then(|(cx_p, cy_p)| self.hot.iter().rev().find(|(_, r)| r.contains(cx_p, cy_p)).map(|(h, _)| *h));
        let active_cursor = if self.word_drag.is_some()
            || matches!(self.clip_drag.as_ref().map(|d| d.kind), Some(ClipDragKind::LeftEdge | ClipDragKind::RightEdge))
            || matches!(hovered_hit, Some(Hit::DetailSeam(_)))
        {
            CursorStyle::ResizeLeftRight
        } else if self.clip_drag.is_some() {
            CursorStyle::ClosedHand
        } else if let Some(Hit::NleClip(ci)) = hovered_hit {
            if let (Some((mx, _)), Some((_, cr))) = (self.cursor, self.clip_rects.iter().find(|(i, _)| *i == ci)) {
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
            if let (Some((mx, _)), Some((_, wr))) = (self.cursor, self.word_rects.iter().find(|(i, _)| *i == wi)) {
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
        };

        // Snapshot data for canvas paint
        let rows_snap = self.doc.rows.clone();
        let selected_row = self.selected_row;
        let selected_word = self.selected_word;
        let can_undo = self.doc.can_undo();
        let can_redo = self.doc.can_redo();
        let dirty = self.doc.dirty;
        let active_field = self.active_field;
        let f_text = self.field_text.clone();
        let f_trans = self.field_trans.clone();
        let f_roma = self.field_roma.clone();
        let f_word = self.field_word.clone();
        let nle_scroll_ms = self.nle_scroll_ms;
        let nle_px_per_sec = self.nle_px_per_sec;
        let nle_snap = self.nle_snap;
        let nle_follow = self.nle_follow;
        let clip_rects = self.clip_rects.clone();
        let detail_span = self.detail_span;
        let word_rects = self.word_rects.clone();
        let seam_xs = self.seam_xs.clone();
        let stage_scroll_y = self.stage_scroll_y;
        let total_stage_h = self.total_stage_height();
        let status_msg = self.status_msg.clone();
        let title_label = if self.doc.artist.is_empty() {
            self.doc.title.clone()
        } else {
            format!("{} — {}", self.doc.title, self.doc.artist)
        };
        let caret_blink = ((self.started.elapsed().as_millis() / 520) % 2) == 0;
        let entity_for_ime = cx.entity();
        let focus_for_ime = self.focus.clone();

        div()
            .id("lyric-editor-root")
            .size_full()
            .track_focus(&self.focus)
            .cursor(active_cursor)
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                let (mx, my) = (f32::from(ev.position.x), f32::from(ev.position.y));
                this.cursor = Some((mx, my));

                if this.nle_scrubbing {
                    let t = this.nle_x_to_ms(mx);
                    this.request_seek_ms(t, cx);
                    cx.notify();
                    return;
                }
                if let Some((start_x, orig_scroll)) = this.nle_scroll_drag {
                    let song_ms = this.song_duration_ms();
                    let dx = (mx - start_x) as f64;
                    let ratio = dx / this.nle_track_rect.w.max(80.0) as f64;
                    this.nle_scroll_ms = (orig_scroll + ratio * song_ms).max(0.0);
                    cx.notify();
                    return;
                }
                if let Some(drag) = this.clip_drag.clone() {
                    let dx_ms = (((mx - drag.start_x) as f64 / this.nle_px_per_sec as f64) * 1000.0).round() as i64;
                    match drag.kind {
                        ClipDragKind::LeftEdge => {
                            let target = this.snap_nle_ms(drag.orig_start_ms + dx_ms, drag.row_idx);
                            this.doc.resize_row_start_from_snapshot(
                                drag.row_idx,
                                &drag.orig_words,
                                drag.orig_end_ms,
                                target,
                            );
                        }
                        ClipDragKind::RightEdge => {
                            let target = this.snap_nle_ms(drag.orig_end_ms + dx_ms, drag.row_idx);
                            this.doc.resize_row_end_from_snapshot(
                                drag.row_idx,
                                &drag.orig_words,
                                drag.orig_start_ms,
                                target,
                            );
                        }
                        ClipDragKind::Move => {
                            let snapped_s = this.snap_nle_ms(drag.orig_start_ms + dx_ms, drag.row_idx);
                            let eff_delta = snapped_s - drag.orig_start_ms;
                            this.doc.move_row_from_snapshot(
                                drag.row_idx,
                                drag.orig_start_ms,
                                drag.orig_end_ms,
                                &drag.orig_words,
                                eff_delta,
                            );
                        }
                    }
                    this.push_live_preview(cx);
                    cx.notify();
                    return;
                }
                if let Some(drag) = this.word_drag {
                    let dx_ms = ((mx - drag.start_x) as f64 * drag.ms_per_px).round() as i64;
                    match drag.kind {
                        WordDragKind::Seam(left_wi) => {
                            let target = this.snap_detail_ms(drag.orig_start_ms + dx_ms);
                            this.doc.set_word_seam_live(drag.row_idx, left_wi, target);
                        }
                        WordDragKind::LeftEdge => {
                            let ns = this.snap_detail_ms(drag.orig_start_ms + dx_ms).min(drag.orig_end_ms - 20).max(0);
                            this.doc.set_word_timing_live(drag.row_idx, drag.word_idx, ns, drag.orig_end_ms);
                        }
                        WordDragKind::RightEdge => {
                            let ne = this.snap_detail_ms(drag.orig_end_ms + dx_ms).max(drag.orig_start_ms + 20);
                            this.doc.set_word_timing_live(drag.row_idx, drag.word_idx, drag.orig_start_ms, ne);
                        }
                        WordDragKind::Move => {
                            let dur = drag.orig_end_ms - drag.orig_start_ms;
                            let s = this.snap_detail_ms(drag.orig_start_ms + dx_ms).max(0);
                            this.doc.set_word_timing_live(drag.row_idx, drag.word_idx, s, s + dur);
                        }
                    }
                    this.push_live_preview(cx);
                    cx.notify();
                    return;
                }
                if let Some((af, rect)) = this.text_drag {
                    if ev.dragging() {
                        this.active_field = Some(af);
                        let (fs, bold) = if af == ActiveField::InlineRowText {
                            (17.0, true)
                        } else {
                            (13.0, false)
                        };
                        if let Some(field) = this.active_field_mut() {
                            let idx = field.hit_char_index(window, rect.x, rect.w, 10.0, 12.0, fs, bold, mx);
                            field.extend_selection(idx);
                            cx.notify();
                        }
                        return;
                    }
                }
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                    let (mx, my) = (f32::from(ev.position.x), f32::from(ev.position.y));
                    this.cursor = Some((mx, my));
                    if let Some((hit, _)) = this.hot.iter().rev().find(|(_, r)| r.contains(mx, my)).copied() {
                        this.handle_hit(hit, mx, window, cx);
                    } else {
                        this.active_field = None;
                    }
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _ev: &MouseUpEvent, _window, cx| {
                    this.nle_scrubbing = false;
                    this.nle_scroll_drag = None;
                    this.clip_drag = None;
                    this.word_drag = None;
                    this.text_drag = None;
                    cx.notify();
                }),
            )
            .on_scroll(cx.listener(move |this, ev: &ScrollEvent, _window, cx| {
                let (mx, my) = (f32::from(ev.position.x), f32::from(ev.position.y));
                let (dx, dy) = match ev.delta {
                    ScrollDelta::Lines(p) => (-p.x * 48.0, -p.y * 54.0),
                    ScrollDelta::Pixels(p) => (-f32::from(p.x), -f32::from(p.y)),
                };
                if my >= nle_y {
                    // Bottom NLE timeline: Ctrl+wheel zooms around cursor; wheel pans horizontally
                    if ev.modifiers.control || ev.modifiers.platform {
                        let anchor_ms = this.nle_x_to_ms(mx);
                        let factor = if dy < 0.0 { 1.18 } else { 0.85 };
                        this.nle_px_per_sec = (this.nle_px_per_sec * factor).clamp(24.0, 560.0);
                        let rel_px = (mx - this.nle_track_rect.x) as f64;
                        this.nle_scroll_ms = (anchor_ms - (rel_px / this.nle_px_per_sec as f64) * 1000.0).max(0.0);
                    } else {
                        let pan_px = if dx.abs() > 0.5 { dx } else { dy };
                        let pan_ms = (pan_px as f64 / this.nle_px_per_sec as f64) * 1000.0 * 1.4;
                        this.nle_scroll_ms = (this.nle_scroll_ms + pan_ms).max(0.0);
                    }
                    cx.notify();
                } else if mx >= insp_w && my >= TOOLBAR_H {
                    // Right lyric stage: spring-damped smooth scroll
                    let max_scroll = (this.total_stage_height() - this.last_stage_h).max(0.0);
                    this.stage_target_y = (this.stage_target_y + dy * 1.35).clamp(0.0, max_scroll);
                    cx.notify();
                }
            }))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _window, cx| {
                let key = ev.keystroke.key.as_str();
                let ctrl = ev.keystroke.modifiers.control || ev.keystroke.modifiers.platform;
                let shift = ev.keystroke.modifiers.shift;

                if this.active_field.is_some() {
                    if ctrl && key == "a" {
                        if let Some(f) = this.active_field_mut() {
                            f.select_all();
                        }
                        cx.notify();
                        return;
                    }
                    if ctrl && key == "c" {
                        if let Some(f) = this.active_field_mut() {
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
                        if let Some(f) = this.active_field_mut() {
                            if let Some((lo, hi)) = f.selection() {
                                let b0 = TextFieldState::char_to_utf8_offset(&f.text, lo);
                                let b1 = TextFieldState::char_to_utf8_offset(&f.text, hi);
                                cx.write_to_clipboard(gpui_kit::ClipboardItem::new_string(
                                    f.text[b0..b1].to_string(),
                                ));
                                f.backspace();
                            }
                        }
                        this.commit_active_field(cx);
                        cx.notify();
                        return;
                    }
                    if ctrl && key == "v" {
                        if let Some(txt) = cx.read_from_clipboard().and_then(|c| c.text()) {
                            if let Some(f) = this.active_field_mut() {
                                f.insert_text(&txt);
                            }
                            this.commit_active_field(cx);
                            cx.notify();
                        }
                        return;
                    }
                    match key {
                        "escape" | "enter" | "return" => {
                            this.active_field = None;
                            cx.notify();
                            return;
                        }
                        "backspace" => {
                            if let Some(f) = this.active_field_mut() {
                                f.backspace();
                            }
                            this.commit_active_field(cx);
                            cx.notify();
                            return;
                        }
                        "delete" => {
                            if let Some(f) = this.active_field_mut() {
                                f.delete();
                            }
                            this.commit_active_field(cx);
                            cx.notify();
                            return;
                        }
                        "left" => {
                            if let Some(f) = this.active_field_mut() {
                                f.move_left(shift);
                            }
                            cx.notify();
                            return;
                        }
                        "right" => {
                            if let Some(f) = this.active_field_mut() {
                                f.move_right(shift);
                            }
                            cx.notify();
                            return;
                        }
                        "home" => {
                            if let Some(f) = this.active_field_mut() {
                                f.move_home(shift);
                            }
                            cx.notify();
                            return;
                        }
                        "end" => {
                            if let Some(f) = this.active_field_mut() {
                                f.move_end(shift);
                            }
                            cx.notify();
                            return;
                        }
                        _ => return,
                    }
                }

                // Global editor shortcuts
                if ctrl && key == "z" {
                    if this.doc.undo() {
                        this.selected_row = this.selected_row.min(this.doc.rows.len().saturating_sub(1));
                        this.sync_fields_from_selection();
                        this.status_msg = "已撤销".into();
                        this.push_live_preview(cx);
                        cx.notify();
                    }
                } else if ctrl && (key == "y" || (shift && key == "z")) {
                    if this.doc.redo() {
                        this.selected_row = this.selected_row.min(this.doc.rows.len().saturating_sub(1));
                        this.sync_fields_from_selection();
                        this.status_msg = "已重做".into();
                        this.push_live_preview(cx);
                        cx.notify();
                    }
                } else if ctrl && key == "s" {
                    this.save_to_local_store(cx);
                    cx.notify();
                } else if key == "space" {
                    this.request_toggle_play(cx);
                } else if key == "f2" {
                    let now_ms = this.bridge.read_play_state().position_ms.round() as i64;
                    let (nr, nw) = this.doc.tap_sync(this.selected_row, this.selected_word, now_ms);
                    this.selected_row = nr;
                    this.selected_word = nw;
                    this.sync_fields_from_selection();
                    this.center_stage_on_selected();
                    this.ensure_nle_shows_selected();
                    this.status_msg = format!("已踩点 {} → 下一项", fmt_ms(now_ms));
                    this.push_live_preview(cx);
                    cx.notify();
                } else if key == "up" && this.selected_row > 0 {
                    this.selected_row -= 1;
                    this.sync_fields_from_selection();
                    this.center_stage_on_selected();
                    this.ensure_nle_shows_selected();
                    cx.notify();
                } else if key == "down" && this.selected_row + 1 < this.doc.rows.len() {
                    this.selected_row += 1;
                    this.sync_fields_from_selection();
                    this.center_stage_on_selected();
                    this.ensure_nle_shows_selected();
                    cx.notify();
                }
            }))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), window, cx| {
                        if active_field.is_some() {
                            window.handle_input(
                                &focus_for_ime,
                                gpui_kit::ElementInputHandler::new(bounds, entity_for_ime.clone()),
                                cx,
                            );
                        }

                        // Helper to paint compact flat-glass buttons
                        let draw_btn = |window: &mut Window, r: Box4, label: &str, hit: Hit, accent: Option<u32>, enabled: bool, fs: f32| {
                            let hov = hovered_hit == Some(hit) && enabled;
                            let (bg, alpha) = if let Some(c) = accent {
                                (c, if hov { 0.94 } else { 0.80 })
                            } else if hov {
                                (0xffffff, 0.16)
                            } else {
                                (0xffffff, 0.08)
                            };
                            draw_rect(window, r, 6.0, bg, alpha);
                            let txt_a = if !enabled { 0.35 } else if accent.is_some() { 1.0 } else { 0.90 };
                            draw_label_centered(window, r, label, fs, 0xffffff, txt_a, accent.is_some());
                        };

                        // 1. Base surfaces
                        draw_rect(window, Box4::new(0.0, 0.0, vw, vh), 0.0, 0x101319, 1.0);
                        draw_rect(window, insp_rect, 0.0, 0x141720, 1.0);
                        draw_rect(window, stage_rect, 0.0, 0x0e1118, 1.0);
                        draw_rect(window, nle_rect, 0.0, 0x13161f, 1.0);

                        // 2. Upper-Right Window-Style Lyric Stage (strictly clipped to stage_rect)
                        window.with_content_mask(Some(content_mask(stage_rect)), |window| {
                            let play_ms = play.position_ms as i64;
                            for (i, card, inline_box) in &visible_stage_rows {
                                let Some(row) = rows_snap.get(*i) else { continue; };
                                let is_sel = *i == selected_row;
                                let is_hov = hovered_hit == Some(Hit::StageRow(*i));
                                let is_playing = play_ms >= row.start_ms && play_ms <= row.end_ms;

                                // Window-like glass highlight box on hover / selection
                                if is_sel {
                                    let tint = match row.role {
                                        EditorRole::Lead => 0x2563eb,
                                        EditorRole::Duet => 0x059669,
                                        EditorRole::Harmony => 0x7c3aed,
                                    };
                                    draw_rect(window, *card, 12.0, tint, 0.18);
                                    draw_border(window, *card, 12.0, 0xffffff, 0.28, 1.25);
                                } else if is_hov {
                                    draw_rect(window, *card, 12.0, 0xffffff, 0.06);
                                    draw_border(window, *card, 12.0, 0xffffff, 0.10, 1.0);
                                }

                                // Subtle left connector bar for harmony rows
                                if row.is_bg() {
                                    draw_rect(window, Box4::new(card.x - 12.0, card.y + 8.0, 2.5, card.h - 16.0), 1.5, 0xa78bfa, 0.55);
                                }

                                // Playing indicator dot
                                if is_playing {
                                    draw_rect(window, Box4::new(card.x - 10.0, card.y + card.h * 0.5 - 3.0, 6.0, 6.0), 3.0, 0x60a5fa, 0.95);
                                }

                                // Inline double-click editor or regular stage lyric typography
                                if let Some(ib) = inline_box {
                                    chrome::paint_glass_input_selectable(
                                        window,
                                        *ib,
                                        "输入原歌词（Enter 完成）",
                                        &f_text.text,
                                        false,
                                        true,
                                        caret_blink,
                                        f_text.caret(),
                                        f_text.selection(),
                                        0x0a84ff,
                                        1.0,
                                    );
                                } else {
                                    let main_fs = if row.is_bg() { 14.5 } else { 19.0 };
                                    let main_alpha = if is_sel || is_playing { 0.98 } else if row.is_bg() { 0.68 } else { 0.78 };
                                    let txt = if row.text.trim().is_empty() { "(空行 · 双击输入)" } else { row.text.trim() };
                                    let txt_w = (card.w - 96.0).max(80.0);
                                    let txt_x = if row.is_duet() {
                                        card.right() - 14.0 - txt_w
                                    } else {
                                        card.x + 14.0
                                    };
                                    if row.is_duet() {
                                        draw_label_right(
                                            window,
                                            card.right() - 14.0,
                                            card.y + 10.0,
                                            txt_w,
                                            txt,
                                            main_fs,
                                            0xffffff,
                                            main_alpha,
                                            is_sel || is_playing,
                                        );
                                    } else {
                                        draw_label(
                                            window,
                                            txt_x,
                                            card.y + 10.0,
                                            txt_w,
                                            txt,
                                            main_fs,
                                            0xffffff,
                                            main_alpha,
                                            is_sel || is_playing,
                                        );
                                    }
                                }

                                // Translation line underneath
                                if !row.trans.trim().is_empty() {
                                    let ty = card.y + if row.is_bg() { 30.0 } else { 38.0 };
                                    let tw = (card.w - 96.0).max(80.0);
                                    if row.is_duet() {
                                        draw_label_right(
                                            window,
                                            card.right() - 14.0,
                                            ty,
                                            tw,
                                            row.trans.trim(),
                                            12.0,
                                            0x9ca3af,
                                            if is_sel { 0.92 } else { 0.65 },
                                            false,
                                        );
                                    } else {
                                        draw_label(window, card.x + 14.0, ty, tw, row.trans.trim(), 12.0, 0x9ca3af, if is_sel { 0.92 } else { 0.65 }, false);
                                    }
                                }

                                // Subtle role + time pill on opposite corner
                                let badge_col = match row.role {
                                    EditorRole::Lead => 0x3b82f6,
                                    EditorRole::Duet => 0x10b981,
                                    EditorRole::Harmony => 0x8b5cf6,
                                };
                                let meta_x = if row.is_duet() { card.x + 10.0 } else { card.right() - 78.0 };
                                let badge_r = Box4::new(meta_x, card.y + 10.0, 18.0, 16.0);
                                draw_rect(window, badge_r, 4.0, badge_col, 0.82);
                                draw_label_centered(window, badge_r, row.role.short_badge(), 10.0, 0xffffff, 1.0, true);
                                draw_label(window, badge_r.right() + 4.0, card.y + 11.0, 54.0, &fmt_ruler_short(row.start_ms), 10.5, 0x9ca3af, 0.80, false);
                                if !row.words.is_empty() {
                                    let wc = format!("{}词", row.words.len());
                                    draw_label(window, meta_x, card.y + 30.0, 60.0, &wc, 10.0, 0x60a5fa, 0.78, false);
                                }
                            }

                            // Floating quick-insert/delete pill bar on the selected box
                            if let Some((b_lead, b_bg, b_del)) = float_actions {
                                let bar_bg = Box4::new(b_lead.x - 4.0, b_lead.y - 3.0, (b_del.right() - b_lead.x) + 8.0, 28.0);
                                draw_rect(window, bar_bg, 8.0, 0x1a1e2a, 0.95);
                                draw_border(window, bar_bg, 8.0, 0xffffff, 0.14, 1.0);
                                draw_btn(window, b_lead, "+ 主句", Hit::InsertLead, None, true, 11.0);
                                draw_btn(window, b_bg, "+ 和声", Hit::InsertHarmony, Some(0x6d28d9), !rows_snap.is_empty(), 11.0);
                                draw_btn(window, b_del, "删除", Hit::DeleteRow, Some(0x991b1b), !rows_snap.is_empty(), 11.0);
                            }

                            // Stage scrollbar thumb
                            if total_stage_h > stage_rect.h + 1.0 {
                                let max_s = (total_stage_h - stage_rect.h).max(1.0);
                                let th = ((stage_rect.h / total_stage_h) * stage_rect.h).clamp(32.0, stage_rect.h - 16.0);
                                let frac = (stage_scroll_y / max_s).clamp(0.0, 1.0);
                                let ty = stage_rect.y + 6.0 + frac * (stage_rect.h - th - 12.0);
                                draw_rect(window, Box4::new(stage_rect.right() - 7.0, ty, 3.5, th), 2.0, 0xffffff, 0.22);
                            }
                        });

                        // 3. Upper-Left Inspector (strictly clipped to insp_rect)
                        window.with_content_mask(Some(content_mask(insp_rect)), |window| {
                            draw_label(window, ix, b_role_lead.y + 4.0, 42.0, "角色", 11.5, 0x9ca3af, 0.92, false);
                            if let Some(row) = rows_snap.get(selected_row) {
                                draw_btn(window, b_role_lead, EditorRole::Lead.label(), Hit::Role(EditorRole::Lead), (row.role == EditorRole::Lead).then_some(0x2563eb), true, 11.5);
                                draw_btn(window, b_role_duet, EditorRole::Duet.label(), Hit::Role(EditorRole::Duet), (row.role == EditorRole::Duet).then_some(0x059669), true, 11.5);
                                draw_btn(window, b_role_bg, EditorRole::Harmony.label(), Hit::Role(EditorRole::Harmony), (row.role == EditorRole::Harmony).then_some(0x7c3aed), true, 11.5);

                                draw_label(window, ix, b_s_m100.y + 4.0, 36.0, "开始", 11.5, 0x9ca3af, 0.92, false);
                                draw_btn(window, b_s_m100, "-100", Hit::StartNudge(-100), None, true, 11.0);
                                draw_btn(window, b_s_m20, "-20", Hit::StartNudge(-20), None, true, 11.0);
                                draw_label(window, s_val_x + 2.0, b_s_m100.y + 3.0, 74.0, &fmt_ms(row.start_ms), 12.0, 0xffffff, 0.96, true);
                                draw_btn(window, b_s_now, "当前", Hit::StartSetNow, None, true, 11.0);
                                draw_btn(window, b_s_p20, "+20", Hit::StartNudge(20), None, true, 11.0);
                                draw_btn(window, b_s_p100, "+100", Hit::StartNudge(100), None, true, 11.0);

                                draw_label(window, ix, b_e_m100.y + 4.0, 36.0, "结束", 11.5, 0x9ca3af, 0.92, false);
                                draw_btn(window, b_e_m100, "-100", Hit::EndNudge(-100), None, true, 11.0);
                                draw_btn(window, b_e_m20, "-20", Hit::EndNudge(-20), None, true, 11.0);
                                draw_label(window, e_val_x + 2.0, b_e_m100.y + 3.0, 74.0, &fmt_ms(row.end_ms), 12.0, 0xffffff, 0.96, true);
                                draw_btn(window, b_e_now, "当前", Hit::EndSetNow, None, true, 11.0);
                                draw_btn(window, b_e_p20, "+20", Hit::EndNudge(20), None, true, 11.0);
                                draw_btn(window, b_e_p100, "+100", Hit::EndNudge(100), None, true, 11.0);

                                draw_label(window, ix, r_field_text.y + 6.0, 36.0, "原文", 11.5, 0x9ca3af, 0.92, false);
                                chrome::paint_glass_input_selectable(
                                    window,
                                    r_field_text,
                                    "输入原歌词文本",
                                    &f_text.text,
                                    false,
                                    active_field == Some(ActiveField::RowText),
                                    caret_blink,
                                    f_text.caret(),
                                    f_text.selection(),
                                    0x0a84ff,
                                    1.0,
                                );

                                draw_label(window, ix, r_field_trans.y + 6.0, 36.0, "译文", 11.5, 0x9ca3af, 0.92, false);
                                chrome::paint_glass_input_selectable(
                                    window,
                                    r_field_trans,
                                    "输入翻译（可选）",
                                    &f_trans.text,
                                    false,
                                    active_field == Some(ActiveField::RowTrans),
                                    caret_blink,
                                    f_trans.caret(),
                                    f_trans.selection(),
                                    0x0a84ff,
                                    1.0,
                                );

                                draw_label(window, ix, r_field_roma.y + 6.0, 36.0, "音译", 11.5, 0x9ca3af, 0.92, false);
                                chrome::paint_glass_input_selectable(
                                    window,
                                    r_field_roma,
                                    "输入罗马音/注音（可选）",
                                    &f_roma.text,
                                    false,
                                    active_field == Some(ActiveField::RowRoma),
                                    caret_blink,
                                    f_roma.caret(),
                                    f_roma.selection(),
                                    0x0a84ff,
                                    1.0,
                                );

                                draw_label(window, ix, word_field_r.y + 5.0, 36.0, "词块", 11.5, 0x9ca3af, 0.92, false);
                                chrome::paint_glass_input_selectable(
                                    window,
                                    word_field_r,
                                    "选中词",
                                    &f_word.text,
                                    false,
                                    active_field == Some(ActiveField::WordText),
                                    caret_blink,
                                    f_word.caret(),
                                    f_word.selection(),
                                    0x0a84ff,
                                    1.0,
                                );
                                let has_w = selected_word.is_some() && !row.words.is_empty();
                                let can_merge = selected_word.is_some_and(|wi| wi + 1 < row.words.len());
                                draw_btn(window, b_w_split, "拆分", Hit::WordSplit, None, has_w, 11.0);
                                draw_btn(window, b_w_merge, "合并下词", Hit::WordMerge, None, can_merge, 11.0);
                                draw_btn(window, b_auto_split, "按语种拆词", Hit::AutoSplit, Some(0x1d4ed8), !row.text.trim().is_empty(), 11.0);
                                draw_btn(window, b_w_sno, "词起=当前", Hit::WordStartNow, None, has_w, 11.0);
                                draw_btn(window, b_w_eno, "词止=当前", Hit::WordEndNow, None, has_w, 11.0);
                                draw_btn(window, b_ins_lead_insp, "+ 主句", Hit::InsertLead, None, true, 11.0);
                                draw_btn(window, b_ins_bg_insp, "+ 和声", Hit::InsertHarmony, Some(0x6d28d9), !rows_snap.is_empty(), 11.0);
                            }
                        });

                        // 4. Bottom NLE Dual-Layer Timeline
                        // NLE top control strip
                        draw_rect(window, Box4::new(0.0, nle_y, vw, nle_bar_h), 0.0, 0x181c26, 1.0);
                        draw_label(window, 12.0, nle_tb_y + 2.0, 260.0, &format!("全曲时间轴 · {title_label}"), 11.5, 0xd1d5db, 0.92, true);
                        if let Some(row) = rows_snap.get(selected_row) {
                            let info = if let Some(w) = selected_word.and_then(|wi| row.words.get(wi)) {
                                format!("选中句 {:.2}s  |  选中词「{}」{} ~ {} ({}ms)", (row.end_ms - row.start_ms) as f64 / 1000.0, w.text.trim(), fmt_ms(w.start_ms), fmt_ms(w.end_ms), (w.end_ms - w.start_ms).max(0))
                            } else {
                                format!("选中句 {} ~ {} ({:.2}s)", fmt_ms(row.start_ms), fmt_ms(row.end_ms), (row.end_ms - row.start_ms) as f64 / 1000.0)
                            };
                            draw_label(window, 280.0, nle_tb_y + 2.0, (vw - 560.0).max(120.0), &info, 11.0, 0x60a5fa, 0.9, false);
                        }
                        draw_btn(window, b_zoom_out, "-", Hit::NleZoomOut, None, true, 12.0);
                        draw_label_centered(window, Box4::new(b_zoom_out.right(), nle_tb_y, 58.0, 20.0), &format!("{}px/s", nle_px_per_sec.round() as i32), 10.5, 0x9ca3af, 0.9, false);
                        draw_btn(window, b_zoom_in, "+", Hit::NleZoomIn, None, true, 12.0);
                        draw_btn(window, b_snap, if nle_snap { "🧲 磁吸" } else { "磁吸 关" }, Hit::NleSnapToggle, nle_snap.then_some(0x2563eb), true, 10.5);
                        draw_btn(window, b_follow, if nle_follow { "跟随 开" } else { "跟随 关" }, Hit::NleFollowToggle, nle_follow.then_some(0x059669), true, 10.5);

                        // Track labels column on far left of NLE
                        draw_rect(window, Box4::new(0.0, ruler_y, NLE_TRACK_LABEL_W, nle_h - nle_bar_h), 0.0, 0x161a24, 1.0);
                        draw_label_centered(window, Box4::new(0.0, lead_track_y, NLE_TRACK_LABEL_W, lead_track_h), "主唱/对", 10.5, 0x93c5fd, 0.9, true);
                        draw_label_centered(window, Box4::new(0.0, bg_track_y, NLE_TRACK_LABEL_W, bg_track_h), "和声轨", 10.5, 0xc4b5fd, 0.9, true);
                        draw_label_centered(window, Box4::new(0.0, detail_y, NLE_TRACK_LABEL_W, detail_h), "逐字\n精修", 10.5, 0x9ca3af, 0.9, true);

                        // Ruler + Full-song clip tracks (strictly clipped to track width)
                        let nle_body_clip = Box4::new(nle_track_x, ruler_y, nle_track_w, (bg_track_y + bg_track_h) - ruler_y + 2.0);
                        draw_rect(window, nle_ruler_rect, 0.0, 0x11141c, 1.0);
                        draw_rect(window, Box4::new(nle_track_x, lead_track_y, nle_track_w, lead_track_h), 4.0, 0x0d1017, 1.0);
                        draw_rect(window, Box4::new(nle_track_x, bg_track_y, nle_track_w, bg_track_h), 4.0, 0x0d1017, 1.0);

                        window.with_content_mask(Some(content_mask(nle_body_clip)), |window| {
                            // Adaptive ruler ticks
                            let step_ms = choose_ruler_step_ms(nle_px_per_sec);
                            let minor_ms = (step_ms / 5).max(50);
                            let first_minor = ((nle_scroll_ms as i64) / minor_ms) * minor_ms;
                            let end_ms = (nle_scroll_ms + visible_ms + step_ms as f64) as i64;
                            let mut t = first_minor;
                            while t <= end_ms {
                                let tx = nle_track_x + (((t as f64 - nle_scroll_ms) / 1000.0) * nle_px_per_sec as f64) as f32;
                                let is_major = t % step_ms == 0;
                                if is_major {
                                    draw_rect(window, Box4::new(tx, ruler_y + 6.0, 1.0, ruler_h - 6.0), 0.0, 0xffffff, 0.24);
                                    draw_rect(window, Box4::new(tx, lead_track_y, 1.0, (bg_track_y + bg_track_h) - lead_track_y), 0.0, 0xffffff, 0.05);
                                    draw_label(window, tx + 3.0, ruler_y + 2.0, 56.0, &fmt_ruler_short(t), 10.0, 0x9ca3af, 0.9, false);
                                } else {
                                    draw_rect(window, Box4::new(tx, ruler_y + 15.0, 1.0, 7.0), 0.0, 0xffffff, 0.12);
                                }
                                t += minor_ms;
                            }

                            // Paint clip boxes (selected clip painted last on top)
                            let paint_clip = |window: &mut Window, ci: usize, cr: Box4| {
                                let Some(row) = rows_snap.get(ci) else { return; };
                                let is_sel = ci == selected_row;
                                let is_hov = hovered_hit == Some(Hit::NleClip(ci));
                                let col = match row.role {
                                    EditorRole::Lead => 0x2563eb,
                                    EditorRole::Duet => 0x059669,
                                    EditorRole::Harmony => 0x7c3aed,
                                };
                                draw_rect(window, cr, 5.0, col, if is_sel { 0.80 } else if is_hov { 0.56 } else { 0.38 });
                                draw_border(
                                    window,
                                    cr,
                                    5.0,
                                    if is_sel { 0xffffff } else { col },
                                    if is_sel { 0.95 } else { 0.72 },
                                    if is_sel { 1.5 } else { 1.0 },
                                );
                                // NLE trim handles `||` on left/right edges
                                if cr.w >= 18.0 {
                                    let ha = if is_sel { 0.90 } else { 0.40 };
                                    draw_rect(window, Box4::new(cr.x + 2.5, cr.y + 6.0, 2.0, cr.h - 12.0), 1.0, 0xffffff, ha);
                                    draw_rect(window, Box4::new(cr.right() - 4.5, cr.y + 6.0, 2.0, cr.h - 12.0), 1.0, 0xffffff, ha);
                                }
                                if cr.w >= 34.0 {
                                    let lbl = if row.text.trim().is_empty() { "(空)" } else { row.text.trim() };
                                    draw_label(window, cr.x + 8.0, cr.y + (cr.h - 13.0) * 0.5 - 1.0, (cr.w - 16.0).max(12.0), lbl, 11.0, 0xffffff, 0.96, is_sel);
                                }
                            };
                            for (ci, cr) in &clip_rects {
                                if *ci != selected_row {
                                    paint_clip(window, *ci, *cr);
                                }
                            }
                            if let Some((_, cr)) = clip_rects.iter().find(|(i, _)| *i == selected_row) {
                                paint_clip(window, selected_row, *cr);
                            }

                            // Global Playhead line across ruler + tracks
                            let ph_x = nle_track_x + (((play.position_ms - nle_scroll_ms) / 1000.0) * nle_px_per_sec as f64) as f32;
                            if ph_x >= nle_track_x - 4.0 && ph_x <= nle_track_x + nle_track_w + 4.0 {
                                draw_rect(window, Box4::new(ph_x - 4.5, ruler_y + 1.0, 9.0, 8.0), 2.0, 0xffffff, 0.95);
                                draw_rect(window, Box4::new(ph_x - 0.8, ruler_y + 8.0, 1.6, nle_body_clip.h - 8.0), 0.0, 0xff453a, 0.95);
                            }
                        });

                        // Horizontal scrollbar under full-song tracks
                        draw_rect(window, hscroll_rect, 4.0, 0xffffff, 0.06);
                        let thumb_frac = (visible_ms / song_ms).clamp(0.06, 1.0) as f32;
                        let thumb_w = (hscroll_rect.w * thumb_frac).max(28.0);
                        let scroll_frac = if max_nle_scroll > 0.0 {
                            (nle_scroll_ms / max_nle_scroll).clamp(0.0, 1.0) as f32
                        } else {
                            0.0
                        };
                        let thumb_x = hscroll_rect.x + scroll_frac * (hscroll_rect.w - thumb_w);
                        draw_rect(window, Box4::new(thumb_x, hscroll_rect.y + 1.0, thumb_w, hscroll_rect.h - 2.0), 3.0, 0xffffff, 0.28);

                        // 5. Dedicated Word-Level Fine-Tuning Track (100ms major / 50ms minor, push-pull seams)
                        draw_rect(window, detail_rect, 8.0, 0x0c0f16, 1.0);
                        window.with_content_mask(Some(content_mask(detail_clip)), |window| {
                            if let Some(row) = rows_snap.get(selected_row) {
                                let (t0, t1) = detail_span;
                                let span = (t1 - t0).max(1) as f32;
                                let inner_x = detail_rect.x + 10.0;
                                let inner_w = (detail_rect.w - 20.0).max(80.0);

                                // 50ms minor / 100ms (or adaptive) major ticks
                                let px_per_100ms = (100.0 / span) * inner_w;
                                let major_step: i64 = if px_per_100ms >= 44.0 {
                                    100
                                } else if px_per_100ms * 2.0 >= 44.0 {
                                    200
                                } else if px_per_100ms * 5.0 >= 44.0 {
                                    500
                                } else {
                                    1000
                                };
                                let minor_step: i64 = if major_step == 100 { 50 } else { major_step / 2 };
                                let mut t = (t0 / minor_step) * minor_step;
                                while t <= t1 {
                                    if t >= t0 {
                                        let tx = inner_x + ((t - t0) as f32 / span) * inner_w;
                                        let is_major = t % major_step == 0;
                                        draw_rect(
                                            window,
                                            Box4::new(tx, detail_rect.y + if is_major { 16.0 } else { 19.0 }, 1.0, detail_rect.h - 20.0),
                                            0.0,
                                            0xffffff,
                                            if is_major { 0.08 } else { 0.035 },
                                        );
                                        if is_major {
                                            let lx_t = (tx - 24.0).clamp(detail_rect.x + 4.0, detail_rect.right() - 56.0);
                                            draw_label(window, lx_t, detail_rect.y + 3.0, 56.0, &fmt_ms(t), 9.5, 0x6b7280, 0.9, false);
                                        }
                                    }
                                    t += minor_step;
                                }

                                if row.words.is_empty() {
                                    draw_label_centered(
                                        window,
                                        detail_rect,
                                        "当前句为逐行歌词 · 点击左上「按语种拆词」即可在此细化每个字/词的 10ms~100ms 时长",
                                        12.0,
                                        0x9ca3af,
                                        0.85,
                                        false,
                                    );
                                } else {
                                    let base_col = match row.role {
                                        EditorRole::Lead => 0x2563eb,
                                        EditorRole::Duet => 0x059669,
                                        EditorRole::Harmony => 0x7c3aed,
                                    };
                                    let paint_w = |window: &mut Window, wi: usize, wr: Box4| {
                                        let Some(w) = row.words.get(wi) else { return; };
                                        let sel_w = selected_word == Some(wi);
                                        let hov_w = hovered_hit == Some(Hit::DetailWord(wi));
                                        draw_rect(window, wr, 5.0, base_col, if sel_w { 0.80 } else if hov_w { 0.52 } else { 0.34 });
                                        draw_border(window, wr, 5.0, if sel_w { 0xffffff } else { base_col }, if sel_w { 0.94 } else { 0.68 }, if sel_w { 1.5 } else { 1.0 });
                                        let disp = w.text.trim();
                                        let txt = if disp.is_empty() { "␣" } else { disp };
                                        if wr.w >= 28.0 {
                                            draw_label_centered(window, Box4::new(wr.x + 3.0, wr.y + 4.0, (wr.w - 6.0).max(8.0), 22.0), txt, 12.5, 0xffffff, 0.98, sel_w);
                                            let ms_lbl = format!("{}ms", (w.end_ms - w.start_ms).max(0));
                                            draw_label_centered(window, Box4::new(wr.x + 2.0, wr.y + 28.0, (wr.w - 4.0).max(8.0), 16.0), &ms_lbl, 9.5, 0xd1d5db, 0.85, false);
                                        } else {
                                            draw_label_centered(window, Box4::new(wr.x + 1.0, wr.y + 12.0, (wr.w - 2.0).max(6.0), 22.0), txt, 10.5, 0xffffff, 0.95, sel_w);
                                        }
                                    };
                                    for (wi, wr) in &word_rects {
                                        if selected_word != Some(*wi) {
                                            paint_w(window, *wi, *wr);
                                        }
                                    }
                                    if let Some(sw) = selected_word {
                                        if let Some((_, wr)) = word_rects.iter().find(|(i, _)| *i == sw) {
                                            paint_w(window, sw, *wr);
                                        }
                                    }
                                    // Highlight hovered push-pull seam divider
                                    for (left_wi, sx) in &seam_xs {
                                        if hovered_hit == Some(Hit::DetailSeam(*left_wi)) {
                                            draw_rect(window, Box4::new(*sx - 1.5, detail_rect.y + 20.0, 3.0, detail_rect.h - 24.0), 1.5, 0x38bdf8, 0.95);
                                        }
                                    }
                                }

                                // Detail strip playhead
                                let ph_ms = play.position_ms as f32;
                                if ph_ms >= t0 as f32 && ph_ms <= t1 as f32 {
                                    let px_x = inner_x + ((ph_ms - t0 as f32) / span) * inner_w;
                                    draw_rect(window, Box4::new(px_x - 1.0, detail_rect.y + 16.0, 2.0, detail_rect.h - 18.0), 1.0, 0xff453a, 0.95);
                                }
                            }
                        });
                        draw_border(window, detail_rect, 8.0, 0xffffff, 0.10, 1.0);

                        // 6. Chrome layers painted LAST (zero overlap / bleed-through)
                        // Top toolbar
                        draw_rect(window, Box4::new(0.0, 0.0, vw, TOOLBAR_H), 0.0, 0x181b24, 1.0);
                        draw_rect(window, Box4::new(0.0, TOOLBAR_H - 1.0, vw, 1.0), 0.0, 0xffffff, 0.08);
                        draw_btn(window, b_play, if play.playing { "⏸ 暂停" } else { "▶ 播放" }, Hit::PlayToggle, None, true, 12.0);
                        draw_btn(window, b_back, "-2s", Hit::SeekBack, None, true, 12.0);
                        draw_btn(window, b_fwd, "+2s", Hit::SeekFwd, None, true, 12.0);
                        draw_label(window, b_fwd.right() + 10.0, tb_y + 5.0, 86.0, &fmt_ms(play.position_ms.round() as i64), 13.0, 0x60a5fa, 0.96, true);
                        draw_btn(window, b_tap, "⏱ 踩点 (F2)", Hit::TapSync, Some(0x2563eb), true, 12.0);
                        draw_btn(window, b_undo, "撤销", Hit::Undo, None, can_undo, 12.0);
                        draw_btn(window, b_redo, "重做", Hit::Redo, None, can_redo, 12.0);
                        draw_btn(window, b_shift_m, "全局-0.1s", Hit::ShiftAllMinus, None, !rows_snap.is_empty(), 11.5);
                        draw_btn(window, b_shift_p, "全局+0.1s", Hit::ShiftAllPlus, None, !rows_snap.is_empty(), 11.5);
                        draw_btn(window, b_export, "导出 TTML/LRC", Hit::Export, None, !rows_snap.is_empty(), 11.5);
                        draw_btn(window, b_save, if dirty { "保存生效 *" } else { "保存生效" }, Hit::Save, Some(0x0a84ff), !rows_snap.is_empty(), 12.0);

                        // Dividers between inspector, stage, and NLE
                        draw_rect(window, Box4::new(insp_w, TOOLBAR_H, 1.0, upper_h), 0.0, 0xffffff, 0.08);
                        draw_rect(window, Box4::new(0.0, nle_y, vw, 1.0), 0.0, 0xffffff, 0.10);
                        draw_rect(window, Box4::new(NLE_TRACK_LABEL_W - 1.0, ruler_y, 1.0, nle_h - nle_bar_h), 0.0, 0xffffff, 0.06);

                        // Bottom status bar (vertically centered)
                        draw_rect(window, Box4::new(0.0, vh - STATUS_H, vw, STATUS_H), 0.0, 0x181b24, 1.0);
                        draw_rect(window, Box4::new(0.0, vh - STATUS_H, vw, 1.0), 0.0, 0xffffff, 0.08);
                        chrome::paint_text_fitted_vcentred(
                            window,
                            &status_msg,
                            12.0,
                            vh - STATUS_H * 0.5,
                            (vw - 380.0).max(160.0),
                            11.5,
                            400.0,
                            hex_hsla(0xd1d5db, 0.92),
                        );
                        chrome::paint_text_fitted_vcentred(
                            window,
                            "Space 播放 · F2 踩点 · Ctrl+滚轮缩放时间轴 · Ctrl+Z 撤销 · Ctrl+S 保存",
                            vw - 368.0,
                            vh - STATUS_H * 0.5,
                            356.0,
                            10.5,
                            400.0,
                            hex_hsla(0x6b7280, 0.92),
                        );
                    },
                )
                .size_full(),
            )
            .into_any_element()
    }
}
