use super::*;

mod input;
mod sections;

pub(super) struct EditorLayout {
    pub vw: f32,
    pub vh: f32,
    pub insp_w: f32,
    pub upper_h: f32,
    pub nle_y: f32,
    pub nle_h: f32,
    pub nle_bar_h: f32,
    pub nle_tb_y: f32,
    pub ruler_y: f32,
    pub ruler_h: f32,
    pub lead_track_y: f32,
    pub lead_track_h: f32,
    pub bg_track_y: f32,
    pub bg_track_h: f32,
    pub nle_track_x: f32,
    pub nle_track_w: f32,
    pub visible_ms: f64,
    pub max_nle_scroll: f64,
    pub song_ms: f64,
    pub insp_rect: Box4,
    pub stage_rect: Box4,
    pub nle_rect: Box4,
    pub nle_ruler_rect: Box4,
    pub hscroll_rect: Box4,
    pub detail_rect: Box4,
    pub detail_clip: Box4,
    pub ix: f32,
    pub s_val_x: f32,
    pub e_val_x: f32,
    pub tb_y: f32,
    pub b_role_lead: Box4,
    pub b_role_duet: Box4,
    pub b_role_bg: Box4,
    pub b_s_m100: Box4,
    pub b_s_m20: Box4,
    pub b_s_now: Box4,
    pub b_s_p20: Box4,
    pub b_s_p100: Box4,
    pub b_e_m100: Box4,
    pub b_e_m20: Box4,
    pub b_e_now: Box4,
    pub b_e_p20: Box4,
    pub b_e_p100: Box4,
    pub r_field_text: Box4,
    pub r_field_trans: Box4,
    pub r_field_roma: Box4,
    pub word_field_r: Box4,
    pub b_w_split: Box4,
    pub b_w_merge: Box4,
    pub b_auto_split: Box4,
    pub b_w_sno: Box4,
    pub b_w_eno: Box4,
    pub b_ins_lead_insp: Box4,
    pub b_ins_bg_insp: Box4,
    pub b_zoom_out: Box4,
    pub b_zoom_in: Box4,
    pub b_snap: Box4,
    pub b_follow: Box4,
    pub b_play: Box4,
    pub b_back: Box4,
    pub b_fwd: Box4,
    pub b_tap: Box4,
    pub b_undo: Box4,
    pub b_redo: Box4,
    pub b_shift_m: Box4,
    pub b_shift_p: Box4,
    pub b_export: Box4,
    pub b_save: Box4,
    pub b_win_min: Box4,
    pub b_win_max: Box4,
    pub b_win_close: Box4,
    pub is_maximized: bool,
    pub visible_stage_rows: Vec<(usize, Box4, Option<Box4>)>,
    pub float_actions: Option<(Box4, Box4, Box4)>,
}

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

        let song_ms = self.song_duration_ms();
        let nle_track_x = NLE_TRACK_LABEL_W;
        let nle_track_w = (vw - nle_track_x - 10.0).max(120.0);
        let visible_ms = (nle_track_w as f64 / self.nle_px_per_sec as f64) * 1000.0;
        let max_nle_scroll = (song_ms - visible_ms * 0.5).max(0.0);
        self.nle_scroll_ms = self.nle_scroll_ms.clamp(0.0, max_nle_scroll);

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
        let detail_clip = Box4::new(
            detail_rect.x + 1.0,
            detail_rect.y + 1.0,
            (detail_rect.w - 2.0).max(1.0),
            (detail_rect.h - 2.0).max(1.0),
        );

        // Clear frame hit targets — push lower-layer scrollable content FIRST, chrome LAST.
        self.hot.clear();
        self.clip_rects.clear();
        self.word_rects.clear();
        self.seam_xs.clear();

        // 1) Right Lyric Stage rows
        let mut visible_stage_rows: Vec<(usize, Box4, Option<Box4>)> = Vec::new();
        let mut float_actions: Option<(Box4, Box4, Box4)> = None;
        let mut cursor_y = STAGE_TOP_PAD;
        let stage_inner_x = stage_rect.x + 28.0;
        let stage_inner_w = (stage_rect.w - 56.0).max(160.0);
        for (i, row) in self.doc.rows.iter().enumerate() {
            let rh = if row.is_bg() {
                STAGE_BG_ROW_H
            } else {
                STAGE_ROW_H
            };
            let screen_y = stage_rect.y + cursor_y - self.stage_scroll_y;
            cursor_y += rh;
            if screen_y + rh <= stage_rect.y || screen_y >= stage_rect.bottom() {
                continue;
            }
            let indent = if row.is_bg() { 26.0 } else { 0.0 };
            let card = Box4::new(
                stage_inner_x + indent,
                screen_y + 4.0,
                stage_inner_w - indent,
                rh - 8.0,
            );
            if let Some(cc) = clip_box(card, stage_rect) {
                self.hot.push((Hit::StageRow(i), cc));
            }
            let mut inline_box = None;
            if i == self.selected_row {
                if self.active_field == Some(ActiveField::InlineRowText) {
                    let ib = Box4::new(
                        card.x + 12.0,
                        card.y + 8.0,
                        (card.w - 24.0).max(100.0),
                        30.0,
                    );
                    if let Some(cib) = clip_box(ib, stage_rect) {
                        self.hot.push((Hit::StageInlineEdit(i), cib));
                    }
                    inline_box = Some(ib);
                }
                let pill_y = (card.y - 26.0).max(stage_rect.y + 4.0);
                let b_del = Box4::new(card.right() - 52.0, pill_y, 52.0, 22.0);
                let b_bg = Box4::new(b_del.x - 6.0 - 66.0, pill_y, 66.0, 22.0);
                let b_lead = Box4::new(b_bg.x - 6.0 - 66.0, pill_y, 66.0, 22.0);
                float_actions = Some((b_lead, b_bg, b_del));
            }
            visible_stage_rows.push((i, card, inline_box));
        }

        // 2) Bottom NLE full-song tracks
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

        // 3) Bottom word detail strip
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

        // 4) Floating action pills on selected stage box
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

        let next_tbtn = |hot: &mut Vec<(Hit, Box4)>, x: &mut f32, hit: Hit, w: f32, y: f32| -> Box4 {
            let r = Box4::new(*x, y, w, 22.0);
            hot.push((hit, r));
            *x += w + 4.0;
            r
        };
        let mut sx = ix + 40.0;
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
        let b_ins_bg_insp = Box4::new(
            b_ins_lead_insp.right() + 6.0,
            iy,
            (ix + iw - (b_ins_lead_insp.right() + 6.0)).max(64.0),
            24.0,
        );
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

        let win_btn_s = 28.0_f32;
        let win_gap = 4.0_f32;
        let b_win_close = Box4::new(vw - 10.0 - win_btn_s, tb_y, win_btn_s, win_btn_s);
        let b_win_max = Box4::new(b_win_close.x - win_gap - win_btn_s, tb_y, win_btn_s, win_btn_s);
        let b_win_min = Box4::new(b_win_max.x - win_gap - win_btn_s, tb_y, win_btn_s, win_btn_s);
        let b_save = Box4::new(b_win_min.x - 16.0 - 92.0, tb_y, 92.0, btn_h);
        let b_export = Box4::new(b_save.x - 8.0 - 98.0, tb_y, 98.0, btn_h);
        self.hot.push((Hit::Export, b_export));
        self.hot.push((Hit::Save, b_save));
        self.hot.push((Hit::WinMin, b_win_min));
        self.hot.push((Hit::WinMax, b_win_max));
        self.hot.push((Hit::WinClose, b_win_close));
        let is_maximized = window.is_maximized();
        let drag_x = b_shift_p.right() + 6.0;
        let drag_w = (b_export.x - 6.0 - drag_x).max(0.0);

        let hovered_hit = self.cursor.and_then(|(cx_p, cy_p)| {
            self.hot
                .iter()
                .rev()
                .find(|(_, r)| r.contains(cx_p, cy_p))
                .map(|(h, _)| *h)
        });
        let active_cursor = self.resolve_cursor(hovered_hit);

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

        let layout = EditorLayout {
            vw,
            vh,
            insp_w,
            upper_h,
            nle_y,
            nle_h,
            nle_bar_h,
            nle_tb_y,
            ruler_y,
            ruler_h,
            lead_track_y,
            lead_track_h,
            bg_track_y,
            bg_track_h,
            nle_track_x,
            nle_track_w,
            visible_ms,
            max_nle_scroll,
            song_ms,
            insp_rect,
            stage_rect,
            nle_rect,
            nle_ruler_rect,
            hscroll_rect,
            detail_rect,
            detail_clip,
            ix,
            s_val_x,
            e_val_x,
            tb_y,
            b_role_lead,
            b_role_duet,
            b_role_bg,
            b_s_m100,
            b_s_m20,
            b_s_now,
            b_s_p20,
            b_s_p100,
            b_e_m100,
            b_e_m20,
            b_e_now,
            b_e_p20,
            b_e_p100,
            r_field_text,
            r_field_trans,
            r_field_roma,
            word_field_r,
            b_w_split,
            b_w_merge,
            b_auto_split,
            b_w_sno,
            b_w_eno,
            b_ins_lead_insp,
            b_ins_bg_insp,
            b_zoom_out,
            b_zoom_in,
            b_snap,
            b_follow,
            b_play,
            b_back,
            b_fwd,
            b_tap,
            b_undo,
            b_redo,
            b_shift_m,
            b_shift_p,
            b_export,
            b_save,
            b_win_min,
            b_win_max,
            b_win_close,
            is_maximized,
            visible_stage_rows,
            float_actions,
        };

        div()
            .id("lyric-editor-root")
            .size_full()
            .track_focus(&self.focus)
            .cursor(active_cursor)
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                this.handle_mouse_move(ev, window, cx);
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    window.focus(&this.focus, cx);
                    let (mx, my) = (f32::from(ev.position.x), f32::from(ev.position.y));
                    this.cursor = Some((mx, my));
                    if let Some((hit, _)) = this
                        .hot
                        .iter()
                        .rev()
                        .find(|(_, r)| r.contains(mx, my))
                        .copied()
                    {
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
                this.handle_scroll(ev, nle_y, insp_w, cx);
            }))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _window, cx| {
                this.handle_key_down(ev, cx);
            }))
            .child(
                canvas(
                    |_, _, _| (),
                    move |bounds, (), window, cx| {
                        if active_field.is_some() {
                            window.handle_input(
                                &focus_for_ime,
                                gpui::ElementInputHandler::new(bounds, entity_for_ime.clone()),
                                cx,
                            );
                        }
                        sections::paint_editor(
                            window,
                            cx,
                            &layout,
                            &play,
                            &rows_snap,
                            selected_row,
                            selected_word,
                            hovered_hit,
                            can_undo,
                            can_redo,
                            dirty,
                            active_field,
                            &f_text,
                            &f_trans,
                            &f_roma,
                            &f_word,
                            caret_blink,
                            nle_scroll_ms,
                            nle_px_per_sec,
                            nle_snap,
                            nle_follow,
                            &clip_rects,
                            detail_span,
                            &word_rects,
                            &seam_xs,
                            stage_scroll_y,
                            total_stage_h,
                            &status_msg,
                            &title_label,
                        );
                    },
                )
                .size_full(),
            )
            .children((drag_w > 12.0).then(|| {
                div()
                    .absolute()
                    .left(px(drag_x))
                    .top(px(0.0))
                    .w(px(drag_w))
                    .h(px(TOOLBAR_H))
                    .window_control_area(WindowControlArea::Drag)
            }))
            .into_any_element()
    }
}
