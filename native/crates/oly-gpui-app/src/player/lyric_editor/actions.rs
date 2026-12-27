use super::*;

impl LyricEditorView {
    pub fn new(
        parent: WeakEntity<PlayerView>,
        bridge: Arc<SharedEditorBridge>,
        doc: EditorDocState,
        initial_row: usize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let focus = cx.focus_handle();
        window.focus(&focus, cx);
        let clamped_row = initial_row.min(doc.rows.len().saturating_sub(1));
        let initial_nle_ms = doc
            .rows
            .get(clamped_row)
            .map(|r| (r.start_ms as f64 - 2000.0).max(0.0))
            .unwrap_or(0.0);

        let mut view = Self {
            parent,
            bridge,
            focus,
            doc,
            selected_row: clamped_row,
            selected_word: None,
            stage_scroll_y: 0.0,
            stage_target_y: 0.0,
            stage_vel_y: 0.0,
            last_stage_h: 340.0,
            last_stage_click: None,
            nle_scroll_ms: initial_nle_ms,
            nle_px_per_sec: 96.0,
            nle_snap: true,
            nle_follow: false,
            nle_track_rect: Box4::default(),
            nle_scrubbing: false,
            nle_scroll_drag: None,
            clip_rects: Vec::new(),
            clip_drag: None,
            detail_rect: Box4::default(),
            detail_span: (0, 3000),
            word_rects: Vec::new(),
            seam_xs: Vec::new(),
            word_drag: None,
            active_field: None,
            field_text: TextFieldState::default().with_max_chars(240),
            field_trans: TextFieldState::default().with_max_chars(240),
            field_roma: TextFieldState::default().with_max_chars(240),
            field_word: TextFieldState::default().with_max_chars(80),
            text_drag: None,
            cursor: None,
            hot: Vec::with_capacity(160),
            status_msg: "双击右侧歌词盒子可原地打字 · 底部拖动 Clip 把手改句长，下方细化轨拖动词缝调字长".into(),
            export_rx: None,
            started: Instant::now(),
            last_tick: Instant::now(),
        };
        let row_y = view.row_y_offset(clamped_row);
        view.stage_scroll_y = (row_y - 110.0).max(0.0);
        view.stage_target_y = view.stage_scroll_y;
        view.sync_fields_from_selection();

        // ~60Hz tick for smooth spring scrolling, playhead tracking, and export polling.
        let owner = cx.weak_entity();
        cx.spawn(async move |_this, cx| {
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(16))
                    .await;
                let Some(v) = owner.upgrade() else {
                    break;
                };
                v.update(cx, |ed, cx| {
                    ed.tick_animation();
                    ed.poll_export_dialog();
                    cx.notify();
                });
            }
        })
        .detach();

        view
    }

    pub(super) fn row_height(&self, idx: usize) -> f32 {
        match self.doc.rows.get(idx) {
            Some(r) if r.is_bg() => STAGE_BG_ROW_H,
            _ => STAGE_ROW_H,
        }
    }

    pub(super) fn row_y_offset(&self, target_idx: usize) -> f32 {
        let mut y = STAGE_TOP_PAD;
        for i in 0..target_idx.min(self.doc.rows.len()) {
            y += self.row_height(i);
        }
        y
    }

    pub(super) fn total_stage_height(&self) -> f32 {
        let mut h = STAGE_TOP_PAD + 80.0;
        for i in 0..self.doc.rows.len() {
            h += self.row_height(i);
        }
        h
    }

    pub(super) fn song_duration_ms(&self) -> f64 {
        let from_meta = (self.doc.duration_sec * 1000.0).max(0.0);
        let from_rows = self
            .doc
            .rows
            .iter()
            .map(|r| r.end_ms as f64)
            .fold(0.0_f64, f64::max);
        from_meta.max(from_rows + 8000.0).max(30_000.0)
    }

    pub(super) fn tick_animation(&mut self) {
        let now = Instant::now();
        let dt = now.duration_since(self.last_tick).as_secs_f32().clamp(0.004, 0.05);
        self.last_tick = now;

        // Critically damped spring for window-like lyric stage scrolling
        let max_scroll = (self.total_stage_height() - self.last_stage_h).max(0.0);
        self.stage_target_y = self.stage_target_y.clamp(0.0, max_scroll);
        let omega = 15.0_f32;
        let x = self.stage_scroll_y - self.stage_target_y;
        if x.abs() > 0.15 || self.stage_vel_y.abs() > 0.5 {
            let exp = (-omega * dt).exp();
            let v = self.stage_vel_y;
            let next_x = (x + (v + omega * x) * dt) * exp;
            let next_v = (v - (v + omega * x) * omega * dt) * exp;
            self.stage_scroll_y = self.stage_target_y + next_x;
            self.stage_vel_y = next_v;
        } else {
            self.stage_scroll_y = self.stage_target_y;
            self.stage_vel_y = 0.0;
        }

        // Follow playhead on NLE track when enabled
        if self.nle_follow && self.clip_drag.is_none() && !self.nle_scrubbing {
            let play = self.bridge.read_play_state();
            if play.playing && self.nle_track_rect.w > 40.0 {
                let visible_ms = (self.nle_track_rect.w as f64 / self.nle_px_per_sec as f64) * 1000.0;
                if play.position_ms < self.nle_scroll_ms + visible_ms * 0.12
                    || play.position_ms > self.nle_scroll_ms + visible_ms * 0.82
                {
                    let target = (play.position_ms - visible_ms * 0.25).max(0.0);
                    self.nle_scroll_ms += (target - self.nle_scroll_ms) * 0.18;
                }
            }
        }
    }

    pub(super) fn center_stage_on_selected(&mut self) {
        let ry = self.row_y_offset(self.selected_row);
        let rh = self.row_height(self.selected_row);
        let max_scroll = (self.total_stage_height() - self.last_stage_h).max(0.0);
        self.stage_target_y = (ry + rh * 0.5 - self.last_stage_h * 0.42).clamp(0.0, max_scroll);
    }

    pub(super) fn ensure_nle_shows_selected(&mut self) {
        let Some(row) = self.doc.rows.get(self.selected_row) else {
            return;
        };
        if self.nle_track_rect.w <= 40.0 {
            return;
        }
        let visible_ms = (self.nle_track_rect.w as f64 / self.nle_px_per_sec as f64) * 1000.0;
        let rs = row.start_ms as f64;
        let re = row.end_ms as f64;
        if rs < self.nle_scroll_ms + 300.0 || re > self.nle_scroll_ms + visible_ms - 300.0 {
            self.nle_scroll_ms = (rs - visible_ms * 0.22).max(0.0);
        }
    }

    /// Jumps selection to a specific row (called when user right-clicks another lyric row while editor is already open).
    pub fn focus_row(&mut self, row_idx: usize, cx: &mut Context<Self>) {
        if self.doc.rows.is_empty() {
            return;
        }
        self.selected_row = row_idx.min(self.doc.rows.len() - 1);
        self.selected_word = self
            .doc
            .rows
            .get(self.selected_row)
            .and_then(|r| (!r.words.is_empty()).then_some(0));
        self.active_field = None;
        self.sync_fields_from_selection();
        self.center_stage_on_selected();
        self.ensure_nle_shows_selected();
        cx.notify();
    }

    /// Reloads a new document when track switches and user re-opens editor.
    pub fn load_doc(&mut self, doc: EditorDocState, initial_row: usize, cx: &mut Context<Self>) {
        self.doc = doc;
        self.focus_row(initial_row, cx);
    }

    pub(super) fn sync_fields_from_selection(&mut self) {
        if let Some(row) = self.doc.rows.get(self.selected_row) {
            self.field_text = TextFieldState::new(row.text.clone()).with_max_chars(240);
            self.field_trans = TextFieldState::new(row.trans.clone()).with_max_chars(240);
            self.field_roma = TextFieldState::new(row.roma.clone()).with_max_chars(240);
            if let Some(wi) = self.selected_word {
                if let Some(w) = row.words.get(wi) {
                    self.field_word = TextFieldState::new(w.text.clone()).with_max_chars(80);
                } else {
                    self.selected_word = (!row.words.is_empty()).then_some(0);
                    self.field_word = row
                        .words
                        .first()
                        .map(|w| TextFieldState::new(w.text.clone()).with_max_chars(80))
                        .unwrap_or_else(|| TextFieldState::default().with_max_chars(80));
                }
            } else if let Some(first) = row.words.first() {
                self.selected_word = Some(0);
                self.field_word = TextFieldState::new(first.text.clone()).with_max_chars(80);
            } else {
                self.field_word = TextFieldState::default().with_max_chars(80);
            }
        } else {
            self.field_text.clear();
            self.field_trans.clear();
            self.field_roma.clear();
            self.field_word.clear();
            self.selected_word = None;
        }
    }

    pub(super) fn active_field_mut(&mut self) -> Option<&mut TextFieldState> {
        match self.active_field? {
            ActiveField::RowText | ActiveField::InlineRowText => Some(&mut self.field_text),
            ActiveField::RowTrans => Some(&mut self.field_trans),
            ActiveField::RowRoma => Some(&mut self.field_roma),
            ActiveField::WordText => Some(&mut self.field_word),
        }
    }

    pub(super) fn commit_active_field(&mut self, cx: &mut Context<Self>) {
        let Some(af) = self.active_field else {
            return;
        };
        let row_idx = self.selected_row;
        match af {
            ActiveField::RowText | ActiveField::InlineRowText => {
                self.doc.update_row_text(row_idx, self.field_text.text.clone());
            }
            ActiveField::RowTrans => {
                self.doc.update_row_trans(row_idx, self.field_trans.text.clone());
            }
            ActiveField::RowRoma => {
                self.doc.update_row_roma(row_idx, self.field_roma.text.clone());
            }
            ActiveField::WordText => {
                if let Some(wi) = self.selected_word {
                    self.doc.update_word_text(row_idx, wi, self.field_word.text.clone());
                    if let Some(r) = self.doc.rows.get(row_idx) {
                        self.field_text = TextFieldState::new(r.text.clone()).with_max_chars(240);
                    }
                }
            }
        }
        self.push_live_preview(cx);
    }

    pub(super) fn push_live_preview(&self, cx: &mut Context<Self>) {
        let preview_doc: LyricDoc = self.doc.to_lyric_doc();
        let parent = self.parent.clone();
        cx.defer(move |cx| {
            if let Some(pv) = parent.upgrade() {
                pv.update(cx, |v, cx| {
                    v.apply_editor_live_preview(preview_doc);
                    cx.notify();
                });
            }
        });
    }

    pub(super) fn save_to_local_store(&mut self, cx: &mut Context<Self>) {
        let preview_doc = self.doc.to_lyric_doc();
        let ttml = oly_engine::export::export_ttml(&preview_doc);
        let parent = self.parent.clone();
        self.doc.dirty = false;
        self.status_msg = "已保存为本地编辑版 TTML，并设为当前曲目最高优先级".into();
        cx.defer(move |cx| {
            if let Some(pv) = parent.upgrade() {
                pv.update(cx, |v, cx| {
                    v.save_editor_ttml(ttml, preview_doc);
                    cx.notify();
                });
            }
        });
    }

    pub(super) fn trigger_export(&mut self) {
        if self.export_rx.is_some() {
            return;
        }
        let stem = if self.doc.title.trim().is_empty() {
            "lyrics".to_string()
        } else if self.doc.artist.trim().is_empty() {
            self.doc.title.trim().to_string()
        } else {
            format!("{} - {}", self.doc.title.trim(), self.doc.artist.trim())
        };
        let (tx, rx) = std::sync::mpsc::channel();
        self.export_rx = Some(rx);
        self.status_msg = "正在打开保存对话框…".into();
        std::thread::Builder::new()
            .name("lyric-export-dialog".into())
            .spawn(move || {
                let _ = tx.send(oly_platform_win::file_dialog::save_lyric_file(&stem));
            })
            .ok();
    }

    pub(super) fn poll_export_dialog(&mut self) {
        let Some(rx) = self.export_rx.as_ref() else {
            return;
        };
        match rx.try_recv() {
            Ok(Some((path, filter_idx))) => {
                self.export_rx = None;
                let fmt = LyricExportFormat::from_filter_index(filter_idx);
                let content = fmt.serialize(&self.doc.to_lyric_doc());
                match std::fs::write(&path, content.as_bytes()) {
                    Ok(()) => {
                        let name = path.file_name().and_then(|s| s.to_str()).unwrap_or("文件");
                        self.status_msg = format!("已导出为 {name}");
                    }
                    Err(err) => {
                        self.status_msg = format!("导出失败: {err}");
                    }
                }
            }
            Ok(None) => {
                self.export_rx = None;
                self.status_msg = "已取消导出".into();
            }
            Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                self.export_rx = None;
            }
            Err(std::sync::mpsc::TryRecvError::Empty) => {}
        }
    }

    pub(super) fn request_toggle_play(&self, cx: &mut Context<Self>) {
        let parent = self.parent.clone();
        cx.defer(move |cx| {
            if let Some(pv) = parent.upgrade() {
                pv.update(cx, |v, cx| {
                    v.editor_toggle_play();
                    cx.notify();
                });
            }
        });
    }

    pub(super) fn request_seek_ms(&self, ms: f64, cx: &mut Context<Self>) {
        let parent = self.parent.clone();
        cx.defer(move |cx| {
            if let Some(pv) = parent.upgrade() {
                pv.update(cx, |v, cx| {
                    v.editor_seek_ms(ms.max(0.0));
                    cx.notify();
                });
            }
        });
    }

    pub(super) fn nle_x_to_ms(&self, x: f32) -> f64 {
        let dx = (x - self.nle_track_rect.x) as f64;
        (self.nle_scroll_ms + (dx / self.nle_px_per_sec as f64) * 1000.0).max(0.0)
    }

    pub(super) fn nle_ms_to_x(&self, ms: f64) -> f32 {
        self.nle_track_rect.x + (((ms - self.nle_scroll_ms) / 1000.0) * self.nle_px_per_sec as f64) as f32
    }

    pub(super) fn snap_nle_ms(&self, raw_ms: i64, ignore_row: usize) -> i64 {
        if !self.nle_snap {
            return (raw_ms / 10) * 10;
        }
        let thresh = ((9.0 / self.nle_px_per_sec) * 1000.0).round().clamp(15.0, 120.0) as i64;
        let mut best: Option<(i64, i64)> = None;
        // Snap to neighboring clip edges first
        for (i, r) in self.doc.rows.iter().enumerate() {
            if i == ignore_row {
                continue;
            }
            for edge in [r.start_ms, r.end_ms] {
                let d = (raw_ms - edge).abs();
                if d <= thresh && best.is_none_or(|(bd, _)| d < bd) {
                    best = Some((d, edge));
                }
            }
        }
        if let Some((_, snapped)) = best {
            return snapped;
        }
        // Snap to playhead
        let ph = self.bridge.read_play_state().position_ms.round() as i64;
        if (raw_ms - ph).abs() <= thresh {
            return ph;
        }
        // Snap to 100ms grid
        if let Some(grid) = snap_to_step(raw_ms, 100, thresh.min(30)) {
            return grid;
        }
        (raw_ms / 10) * 10
    }

    pub(super) fn snap_detail_ms(&self, raw_ms: i64) -> i64 {
        let rounded = ((raw_ms + 5) / 10) * 10;
        if !self.nle_snap {
            return rounded.max(0);
        }
        if let Some(grid) = snap_to_step(rounded, 50, 16) {
            return grid;
        }
        rounded.max(0)
    }

    pub(super) fn handle_hit(&mut self, hit: Hit, x: f32, window: &mut Window, cx: &mut Context<Self>) {
        let play = self.bridge.read_play_state();
        let now_ms = play.position_ms.round() as i64;
        match hit {
            Hit::PlayToggle => self.request_toggle_play(cx),
            Hit::SeekBack => self.request_seek_ms((play.position_ms - 2000.0).max(0.0), cx),
            Hit::SeekFwd => self.request_seek_ms(play.position_ms + 2000.0, cx),
            Hit::TapSync => {
                let (nr, nw) = self.doc.tap_sync(self.selected_row, self.selected_word, now_ms);
                self.selected_row = nr;
                self.selected_word = nw;
                self.sync_fields_from_selection();
                self.center_stage_on_selected();
                self.ensure_nle_shows_selected();
                self.status_msg = format!("已踩点 {} → 下一项", fmt_ms(now_ms));
                self.push_live_preview(cx);
            }
            Hit::Undo => {
                if self.doc.undo() {
                    self.selected_row = self.selected_row.min(self.doc.rows.len().saturating_sub(1));
                    self.sync_fields_from_selection();
                    self.status_msg = "已撤销".into();
                    self.push_live_preview(cx);
                }
            }
            Hit::Redo => {
                if self.doc.redo() {
                    self.selected_row = self.selected_row.min(self.doc.rows.len().saturating_sub(1));
                    self.sync_fields_from_selection();
                    self.status_msg = "已重做".into();
                    self.push_live_preview(cx);
                }
            }
            Hit::ShiftAllMinus => {
                self.doc.shift_all_times(-100);
                self.status_msg = "整首歌词时间已提前 100ms".into();
                self.push_live_preview(cx);
            }
            Hit::ShiftAllPlus => {
                self.doc.shift_all_times(100);
                self.status_msg = "整首歌词时间已延后 100ms".into();
                self.push_live_preview(cx);
            }
            Hit::Export => self.trigger_export(),
            Hit::Save => self.save_to_local_store(cx),
            Hit::WinMin => window.minimize_window(),
            Hit::WinMax => window.zoom_window(),
            Hit::WinClose => window.remove_window(),

            Hit::StageRow(i) => {
                let now = Instant::now();
                let is_double = self
                    .last_stage_click
                    .is_some_and(|(prev_i, t)| prev_i == i && now.duration_since(t) <= Duration::from_millis(380));
                self.last_stage_click = Some((i, now));
                self.selected_row = i.min(self.doc.rows.len().saturating_sub(1));
                self.selected_word = self
                    .doc
                    .rows
                    .get(self.selected_row)
                    .and_then(|r| (!r.words.is_empty()).then_some(0));
                self.sync_fields_from_selection();
                self.ensure_nle_shows_selected();
                if is_double {
                    self.active_field = Some(ActiveField::InlineRowText);
                    self.field_text.select_all();
                    self.status_msg = "原地编辑模式 · 输入完成后按 Enter 确认，Esc 退出".into();
                } else {
                    self.active_field = None;
                }
            }
            Hit::StageInlineEdit(i) => {
                self.selected_row = i.min(self.doc.rows.len().saturating_sub(1));
                self.active_field = Some(ActiveField::InlineRowText);
                if let Some((_, rect)) = self
                    .hot
                    .iter()
                    .rev()
                    .find(|(h, _)| *h == Hit::StageInlineEdit(i))
                    .copied()
                {
                    let idx = self
                        .field_text
                        .hit_char_index(window, rect.x, rect.w, 10.0, 12.0, 17.0, true, x);
                    self.field_text.set_cursor(idx);
                    self.text_drag = Some((ActiveField::InlineRowText, rect));
                }
            }

            Hit::InsertLead => {
                let after = (!self.doc.rows.is_empty()).then_some(self.selected_row);
                let ni = self.doc.insert_lead_after(after, now_ms);
                self.selected_row = ni;
                self.selected_word = None;
                self.active_field = Some(ActiveField::InlineRowText);
                self.sync_fields_from_selection();
                self.field_text.select_all();
                self.center_stage_on_selected();
                self.ensure_nle_shows_selected();
                self.status_msg = format!("已在第 {} 行插入新主句盒子，可直接打字", ni + 1);
                self.push_live_preview(cx);
            }
            Hit::InsertHarmony => {
                if self.doc.rows.is_empty() {
                    return;
                }
                let ni = self.doc.insert_harmony_after(self.selected_row);
                self.selected_row = ni;
                self.selected_word = Some(0);
                self.active_field = Some(ActiveField::InlineRowText);
                self.sync_fields_from_selection();
                self.field_text.select_all();
                self.center_stage_on_selected();
                self.ensure_nle_shows_selected();
                self.status_msg = "已插入和声盒子（同步生成下方和声轨 Clip）".into();
                self.push_live_preview(cx);
            }
            Hit::DeleteRow => {
                if let Some(next_i) = self.doc.delete_row(self.selected_row) {
                    self.selected_row = next_i;
                } else {
                    self.selected_row = 0;
                }
                self.active_field = None;
                self.sync_fields_from_selection();
                self.status_msg = "已删除该行".into();
                self.push_live_preview(cx);
            }

            Hit::Role(role) => {
                self.doc.set_role(self.selected_row, role);
                self.status_msg = format!("已切换为 {}", role.label());
                self.push_live_preview(cx);
            }
            Hit::StartNudge(d) => {
                if let Some(r) = self.doc.rows.get(self.selected_row).cloned() {
                    self.doc.push_undo();
                    self.doc.resize_row_start_from_snapshot(
                        self.selected_row,
                        &r.words,
                        r.end_ms,
                        (r.start_ms + d).max(0),
                    );
                    self.push_live_preview(cx);
                }
            }
            Hit::StartSetNow => {
                if let Some(r) = self.doc.rows.get(self.selected_row).cloned() {
                    self.doc.push_undo();
                    self.doc.resize_row_start_from_snapshot(
                        self.selected_row,
                        &r.words,
                        r.end_ms,
                        now_ms,
                    );
                    self.status_msg = format!("起始时间已设为 {}", fmt_ms(now_ms));
                    self.push_live_preview(cx);
                }
            }
            Hit::EndNudge(d) => {
                if let Some(r) = self.doc.rows.get(self.selected_row).cloned() {
                    self.doc.push_undo();
                    self.doc.resize_row_end_from_snapshot(
                        self.selected_row,
                        &r.words,
                        r.start_ms,
                        r.end_ms + d,
                    );
                    self.push_live_preview(cx);
                }
            }
            Hit::EndSetNow => {
                if let Some(r) = self.doc.rows.get(self.selected_row).cloned() {
                    self.doc.push_undo();
                    self.doc.resize_row_end_from_snapshot(
                        self.selected_row,
                        &r.words,
                        r.start_ms,
                        now_ms,
                    );
                    self.status_msg = format!("结束时间已设为 {}", fmt_ms(now_ms));
                    self.push_live_preview(cx);
                }
            }
            Hit::AutoSplit => {
                self.doc.auto_split_row_words(self.selected_row);
                let n = self.doc.rows.get(self.selected_row).map_or(0, |r| r.words.len());
                self.selected_word = (n > 0).then_some(0);
                self.sync_fields_from_selection();
                self.status_msg = format!("已按语种拆分为 {n} 个逐字时间块，可在底部精修轨微调");
                self.push_live_preview(cx);
            }
            Hit::WordSplit => {
                if let Some(wi) = self.selected_word {
                    if self.doc.split_word(self.selected_row, wi) {
                        self.sync_fields_from_selection();
                        self.status_msg = "已将该词拆分为两段".into();
                        self.push_live_preview(cx);
                    } else {
                        self.status_msg = "单字符词块无法继续拆分".into();
                    }
                }
            }
            Hit::WordMerge => {
                if let Some(wi) = self.selected_word {
                    if self.doc.merge_word_with_next(self.selected_row, wi) {
                        self.sync_fields_from_selection();
                        self.status_msg = "已与下一个词块合并".into();
                        self.push_live_preview(cx);
                    }
                }
            }
            Hit::WordStartNow => {
                if let Some(wi) = self.selected_word {
                    if let Some(w) = self.doc.rows.get(self.selected_row).and_then(|r| r.words.get(wi)) {
                        let e = w.end_ms.max(now_ms + 40);
                        self.doc.push_undo();
                        self.doc.set_word_timing_live(self.selected_row, wi, now_ms, e);
                        self.push_live_preview(cx);
                    }
                }
            }
            Hit::WordEndNow => {
                if let Some(wi) = self.selected_word {
                    if let Some(w) = self.doc.rows.get(self.selected_row).and_then(|r| r.words.get(wi)) {
                        let s = w.start_ms.min(now_ms - 40).max(0);
                        self.doc.push_undo();
                        self.doc.set_word_timing_live(self.selected_row, wi, s, now_ms);
                        self.push_live_preview(cx);
                    }
                }
            }
            Hit::Field(af) => {
                self.active_field = Some(af);
                if let Some((_, rect)) = self.hot.iter().rev().find(|(h, _)| *h == Hit::Field(af)).copied() {
                    if let Some(field) = self.active_field_mut() {
                        let idx = field.hit_char_index(window, rect.x, rect.w, 10.0, 12.0, 13.0, false, x);
                        field.set_cursor(idx);
                    }
                    self.text_drag = Some((af, rect));
                }
            }

            // Bottom NLE toolbar & tracks
            Hit::NleZoomOut => {
                let center_ms = self.nle_x_to_ms(self.nle_track_rect.x + self.nle_track_rect.w * 0.5);
                self.nle_px_per_sec = (self.nle_px_per_sec * 0.78).clamp(24.0, 560.0);
                self.nle_scroll_ms = (center_ms - (self.nle_track_rect.w as f64 * 0.5 / self.nle_px_per_sec as f64) * 1000.0).max(0.0);
            }
            Hit::NleZoomIn => {
                let center_ms = self.nle_x_to_ms(self.nle_track_rect.x + self.nle_track_rect.w * 0.5);
                self.nle_px_per_sec = (self.nle_px_per_sec * 1.28).clamp(24.0, 560.0);
                self.nle_scroll_ms = (center_ms - (self.nle_track_rect.w as f64 * 0.5 / self.nle_px_per_sec as f64) * 1000.0).max(0.0);
            }
            Hit::NleSnapToggle => {
                self.nle_snap = !self.nle_snap;
                self.status_msg = if self.nle_snap { "时间轴磁吸已开启（自动贴合相邻句与 100ms 刻度）" } else { "时间轴磁吸已关闭（自由 10ms 微调）" }.into();
            }
            Hit::NleFollowToggle => {
                self.nle_follow = !self.nle_follow;
                self.status_msg = if self.nle_follow { "时间轴已开启跟随播放头" } else { "时间轴已关闭跟随播放头" }.into();
            }
            Hit::NleRuler | Hit::NleTrackBg => {
                self.active_field = None;
                let t = self.nle_x_to_ms(x);
                self.nle_scrubbing = true;
                self.request_seek_ms(t, cx);
                self.status_msg = format!("已跳转到 {}", fmt_ms(t.round() as i64));
            }
            Hit::NleScrollbar => {
                self.nle_scroll_drag = Some((x, self.nle_scroll_ms));
            }
            Hit::NleClip(ri) => {
                self.active_field = None;
                self.selected_row = ri.min(self.doc.rows.len().saturating_sub(1));
                self.selected_word = self
                    .doc
                    .rows
                    .get(self.selected_row)
                    .and_then(|r| (!r.words.is_empty()).then_some(0));
                self.sync_fields_from_selection();
                self.center_stage_on_selected();

                if let (Some(row), Some((_, rect))) = (
                    self.doc.rows.get(ri).cloned(),
                    self.clip_rects.iter().find(|(i, _)| *i == ri).copied(),
                ) {
                    let edge = 9.0_f32.min(rect.w * 0.3);
                    let kind = if x <= rect.x + edge {
                        ClipDragKind::LeftEdge
                    } else if x >= rect.right() - edge {
                        ClipDragKind::RightEdge
                    } else {
                        ClipDragKind::Move
                    };
                    self.doc.push_undo();
                    self.clip_drag = Some(ClipDragState {
                        row_idx: ri,
                        kind,
                        start_x: x,
                        orig_start_ms: row.start_ms,
                        orig_end_ms: row.end_ms,
                        orig_words: row.words,
                    });
                }
            }

            // Bottom word detail strip
            Hit::DetailBg => {
                self.active_field = None;
                let inner_x = self.detail_rect.x + 10.0;
                let inner_w = (self.detail_rect.w - 20.0).max(80.0);
                let frac = ((x - inner_x) / inner_w).clamp(0.0, 1.0) as f64;
                let (t0, t1) = self.detail_span;
                let target_ms = t0 as f64 + frac * (t1 - t0).max(1) as f64;
                self.request_seek_ms(target_ms, cx);
                self.status_msg = format!("已跳转到 {}", fmt_ms(target_ms.round() as i64));
            }
            Hit::DetailSeam(left_wi) => {
                self.active_field = None;
                self.selected_word = Some(left_wi);
                if let Some(w) = self.doc.rows.get(self.selected_row).and_then(|r| r.words.get(left_wi)) {
                    let seam_t = w.end_ms;
                    let span_ms = (self.detail_span.1 - self.detail_span.0).max(200) as f64;
                    let inner_w = (self.detail_rect.w - 20.0).max(80.0) as f64;
                    self.doc.push_undo();
                    self.word_drag = Some(WordDragState {
                        row_idx: self.selected_row,
                        word_idx: left_wi,
                        kind: WordDragKind::Seam(left_wi),
                        start_x: x,
                        orig_start_ms: seam_t,
                        orig_end_ms: seam_t,
                        ms_per_px: span_ms / inner_w,
                        locked_span: self.detail_span,
                    });
                }
            }
            Hit::DetailWord(wi) => {
                self.active_field = None;
                self.selected_word = Some(wi);
                let picked = self
                    .doc
                    .rows
                    .get(self.selected_row)
                    .and_then(|r| r.words.get(wi))
                    .map(|w| (w.text.clone(), w.start_ms, w.end_ms));
                if let Some((w_text, orig_start_ms, orig_end_ms)) = picked {
                    self.field_word = TextFieldState::new(w_text).with_max_chars(80);
                    if let Some((_, rect)) = self.word_rects.iter().find(|(i, _)| *i == wi).copied() {
                        let edge = 8.0_f32.min(rect.w * 0.28);
                        let kind = if x <= rect.x + edge {
                            WordDragKind::LeftEdge
                        } else if x >= rect.right() - edge {
                            WordDragKind::RightEdge
                        } else {
                            WordDragKind::Move
                        };
                        let span_ms = (self.detail_span.1 - self.detail_span.0).max(200) as f64;
                        let inner_w = (self.detail_rect.w - 20.0).max(80.0) as f64;
                        self.doc.push_undo();
                        self.word_drag = Some(WordDragState {
                            row_idx: self.selected_row,
                            word_idx: wi,
                            kind,
                            start_x: x,
                            orig_start_ms,
                            orig_end_ms,
                            ms_per_px: span_ms / inner_w,
                            locked_span: self.detail_span,
                        });
                    }
                }
            }
        }
    }
}

