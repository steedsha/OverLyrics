//! Data model, editing operations, undo/redo history, and LyricDoc conversion
//! for the standalone Lyric Editor window.

use oly_contracts::{BgField, LyricDoc, LyricLine, Word};

const MAX_UNDO_STEPS: usize = 64;
const MIN_WORD_MS: i64 = 20;
const MIN_ROW_MS: i64 = 100;

/// Vocal role of an editor row.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum EditorRole {
    /// Primary lead vocal (left-aligned).
    Lead,
    /// Secondary duet vocal (`ttm:agent="v2"`, right-aligned).
    Duet,
    /// Background harmony vocal (`ttm:role="x-bg"`, indented under its lead row).
    Harmony,
}

impl EditorRole {
    pub fn short_badge(self) -> &'static str {
        match self {
            Self::Lead => "主",
            Self::Duet => "对",
            Self::Harmony => "和",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            Self::Lead => "主唱 (左)",
            Self::Duet => "对唱 (右)",
            Self::Harmony => "和声 (BG)",
        }
    }
}

/// One editable word/syllable timing span inside a row.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditorWord {
    pub start_ms: i64,
    pub end_ms: i64,
    pub text: String,
}

/// One editable row in the flattened editor list.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditorRow {
    pub start_ms: i64,
    pub end_ms: i64,
    pub role: EditorRole,
    pub text: String,
    pub trans: String,
    pub roma: String,
    pub words: Vec<EditorWord>,
}

impl EditorRow {
    pub fn is_bg(&self) -> bool {
        self.role == EditorRole::Harmony
    }

    pub fn is_duet(&self) -> bool {
        self.role == EditorRole::Duet
    }

    /// Recomputes `text` from `words` when `words` is non-empty.
    pub fn sync_text_from_words(&mut self) {
        if !self.words.is_empty() {
            let mut joined = String::new();
            for w in &self.words {
                joined.push_str(&w.text);
            }
            self.text = joined;
        }
    }

    /// Ensures row `[start_ms, end_ms]` covers all inner words cleanly.
    pub fn normalize_bounds(&mut self) {
        self.start_ms = self.start_ms.max(0);
        self.end_ms = self.end_ms.max(self.start_ms + MIN_ROW_MS);
        let mut min_s = i64::MAX;
        let mut max_e = i64::MIN;
        for w in &mut self.words {
            w.start_ms = w.start_ms.max(0);
            w.end_ms = w.end_ms.max(w.start_ms + MIN_WORD_MS);
            min_s = min_s.min(w.start_ms);
            max_e = max_e.max(w.end_ms);
        }
        if !self.words.is_empty() {
            if min_s < self.start_ms {
                self.start_ms = min_s;
            }
            if max_e > self.end_ms {
                self.end_ms = max_e;
            }
        }
    }

    /// Proportionally remaps all inner words into `[self.start_ms, self.end_ms]`
    /// while preserving order and minimum word duration.
    fn remap_words_into_row(&mut self, old_start: i64, old_end: i64) {
        if self.words.is_empty() {
            return;
        }
        let new_s = self.start_ms;
        let new_e = self.end_ms;
        let old_min = self.words.iter().map(|w| w.start_ms).min().unwrap_or(old_start).min(old_start);
        let old_max = self.words.iter().map(|w| w.end_ms).max().unwrap_or(old_end).max(old_end);
        let old_span = (old_max - old_min).max(1) as f64;
        let new_span = (new_e - new_s).max(MIN_ROW_MS) as f64;
        let n = self.words.len();
        let mut prev_start = new_s;
        for (i, w) in self.words.iter_mut().enumerate() {
            let fs = ((w.start_ms - old_min) as f64 / old_span).clamp(0.0, 1.0);
            let fe = ((w.end_ms - old_min) as f64 / old_span).clamp(fs, 1.0);
            let mut ws = new_s + (fs * new_span).round() as i64;
            let mut we = new_s + (fe * new_span).round() as i64;
            if i == 0 {
                ws = ws.max(new_s);
            } else {
                ws = ws.max(prev_start);
            }
            if we < ws + MIN_WORD_MS {
                we = ws + MIN_WORD_MS;
            }
            if we > new_e {
                we = new_e;
                ws = ws.min((new_e - MIN_WORD_MS).max(new_s));
            }
            if i + 1 == n && we > new_e {
                we = new_e;
            }
            w.start_ms = ws;
            w.end_ms = we.max(ws + 1);
            prev_start = ws;
        }
    }
}

/// Mutable document state owned by the lyric editor window.
#[derive(Clone, Debug)]
pub struct EditorDocState {
    pub title: String,
    pub artist: String,
    pub album: String,
    pub duration_sec: f64,
    pub credits: Vec<String>,
    pub rows: Vec<EditorRow>,
    undo_stack: Vec<Vec<EditorRow>>,
    redo_stack: Vec<Vec<EditorRow>>,
    pub dirty: bool,
}

impl EditorDocState {
    pub fn from_lyric_doc(doc: &LyricDoc) -> Self {
        let mut rows = Vec::with_capacity(doc.lines.len());
        for (i, line) in doc.lines.iter().enumerate() {
            let next_start = doc.lines.get(i + 1).and_then(|n| n.start);
            let start = line
                .start
                .or_else(|| line.words.first().and_then(|w| w.start))
                .unwrap_or(0)
                .max(0);
            let end = line
                .end
                .or_else(|| line.words.last().and_then(|w| w.end))
                .or(next_start)
                .unwrap_or(start + 3000)
                .max(start + MIN_ROW_MS);

            let is_flag_bg = line.bg.as_ref().is_some_and(BgField::is_flag);
            let role = if is_flag_bg {
                EditorRole::Harmony
            } else if line.singer.as_deref() == Some("v2") {
                EditorRole::Duet
            } else {
                EditorRole::Lead
            };

            let words = convert_words(&line.words, start, end);
            let mut row = EditorRow {
                start_ms: start,
                end_ms: end,
                role,
                text: line.text.clone(),
                trans: line.trans.clone(),
                roma: line.roma.clone(),
                words,
            };
            row.normalize_bounds();
            rows.push(row);

            // Unpack inline harmony (`BgField::Text(...)`) into its own indented Harmony row
            // so the user can edit its words, timing, and translation identically to lead rows.
            if let Some(bg_text) = line.bg.as_ref().and_then(BgField::harmony_text) {
                let bs = line
                    .bg_words
                    .first()
                    .and_then(|w| w.start)
                    .unwrap_or(start)
                    .max(0);
                let be = line
                    .bg_words
                    .last()
                    .and_then(|w| w.end)
                    .unwrap_or(end)
                    .max(bs + MIN_ROW_MS);
                let bg_words = convert_words(&line.bg_words, bs, be);
                let mut bg_row = EditorRow {
                    start_ms: bs,
                    end_ms: be,
                    role: EditorRole::Harmony,
                    text: bg_text.to_string(),
                    trans: line.bg_trans.clone().unwrap_or_default(),
                    roma: String::new(),
                    words: bg_words,
                };
                bg_row.normalize_bounds();
                rows.push(bg_row);
            }
        }

        Self {
            title: doc.title.clone(),
            artist: doc.artist.clone(),
            album: doc.album.clone(),
            duration_sec: doc.duration_sec,
            credits: doc.credits.clone(),
            rows,
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            dirty: false,
        }
    }

    pub fn empty_for_track(title: String, artist: String, album: String, duration_sec: f64) -> Self {
        Self {
            title,
            artist,
            album,
            duration_sec,
            credits: Vec::new(),
            rows: vec![EditorRow {
                start_ms: 0,
                end_ms: 3000,
                role: EditorRole::Lead,
                text: "在此输入第一句歌词".into(),
                trans: String::new(),
                roma: String::new(),
                words: Vec::new(),
            }],
            undo_stack: Vec::new(),
            redo_stack: Vec::new(),
            dirty: false,
        }
    }

    /// Reconstructs a full [`LyricDoc`] suitable for live preview, TTML export, or saving.
    pub fn to_lyric_doc(&self) -> LyricDoc {
        let mut lines = Vec::with_capacity(self.rows.len());
        let mut has_duet = false;
        for row in &self.rows {
            if row.role == EditorRole::Duet {
                has_duet = true;
            }
            let words: Vec<Word> = row
                .words
                .iter()
                .map(|w| Word {
                    start: Some(w.start_ms),
                    end: Some(w.end_ms),
                    text: w.text.clone(),
                })
                .collect();
            let text = if !row.text.is_empty() {
                row.text.clone()
            } else {
                row.words.iter().map(|w| w.text.as_str()).collect()
            };
            lines.push(LyricLine {
                start: Some(row.start_ms),
                end: Some(row.end_ms),
                text,
                trans: row.trans.clone(),
                roma: row.roma.clone(),
                words,
                bg: if row.role == EditorRole::Harmony {
                    Some(BgField::Flag(true))
                } else {
                    None
                },
                bg_words: Vec::new(),
                bg_trans: None,
                singer: Some(if row.role == EditorRole::Duet { "v2" } else { "v1" }.into()),
            });
        }
        LyricDoc {
            title: self.title.clone(),
            artist: self.artist.clone(),
            artists: if self.artist.trim().is_empty() {
                Vec::new()
            } else {
                vec![self.artist.clone()]
            },
            album: self.album.clone(),
            duration_sec: self.duration_sec,
            lines,
            credits: self.credits.clone(),
            duet: has_duet,
            instrumental: false,
        }
    }

    pub fn push_undo(&mut self) {
        self.undo_stack.push(self.rows.clone());
        if self.undo_stack.len() > MAX_UNDO_STEPS {
            self.undo_stack.remove(0);
        }
        self.redo_stack.clear();
        self.dirty = true;
    }

    pub fn can_undo(&self) -> bool {
        !self.undo_stack.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo_stack.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        if let Some(prev) = self.undo_stack.pop() {
            self.redo_stack.push(std::mem::replace(&mut self.rows, prev));
            self.dirty = true;
            true
        } else {
            false
        }
    }

    pub fn redo(&mut self) -> bool {
        if let Some(next) = self.redo_stack.pop() {
            self.undo_stack.push(std::mem::replace(&mut self.rows, next));
            self.dirty = true;
            true
        } else {
            false
        }
    }

    /// Inserts a new lead row after `after_idx`, returning the new row index.
    pub fn insert_lead_after(&mut self, after_idx: Option<usize>, playhead_ms: i64) -> usize {
        self.push_undo();
        let insert_at = after_idx
            .map(|i| (i + 1).min(self.rows.len()))
            .unwrap_or(self.rows.len());
        let start = if let Some(prev) = insert_at.checked_sub(1).and_then(|i| self.rows.get(i)) {
            prev.end_ms
        } else {
            playhead_ms.max(0)
        };
        let end = self
            .rows
            .get(insert_at)
            .map(|n| n.start_ms.max(start + 1500))
            .unwrap_or(start + 3000)
            .min(start + 4000);
        self.rows.insert(
            insert_at,
            EditorRow {
                start_ms: start,
                end_ms: end.max(start + 500),
                role: EditorRole::Lead,
                text: "新歌词行".into(),
                trans: String::new(),
                roma: String::new(),
                words: Vec::new(),
            },
        );
        insert_at
    }

    /// Inserts a harmony (`bg`) row directly beneath `parent_idx`, returning the new row index.
    pub fn insert_harmony_after(&mut self, parent_idx: usize) -> usize {
        self.push_undo();
        let clamped = parent_idx.min(self.rows.len().saturating_sub(1));
        let (start, end) = self
            .rows
            .get(clamped)
            .map(|p| (p.start_ms, p.end_ms))
            .unwrap_or((0, 3000));
        let insert_at = (clamped + 1).min(self.rows.len());
        let text = "和声内容".to_string();
        let words = split_to_editor_words(&text, start, end);
        self.rows.insert(
            insert_at,
            EditorRow {
                start_ms: start,
                end_ms: end.max(start + 500),
                role: EditorRole::Harmony,
                text,
                trans: String::new(),
                roma: String::new(),
                words,
            },
        );
        insert_at
    }

    pub fn delete_row(&mut self, idx: usize) -> Option<usize> {
        if idx >= self.rows.len() {
            return None;
        }
        self.push_undo();
        self.rows.remove(idx);
        if self.rows.is_empty() {
            None
        } else {
            Some(idx.min(self.rows.len() - 1))
        }
    }

    pub fn set_role(&mut self, idx: usize, role: EditorRole) {
        let Some(row) = self.rows.get(idx) else {
            return;
        };
        if row.role == role {
            return;
        }
        self.push_undo();
        self.rows[idx].role = role;
    }

    pub fn shift_row_time(&mut self, idx: usize, delta_ms: i64) {
        if idx >= self.rows.len() || delta_ms == 0 {
            return;
        }
        self.push_undo();
        let row = &mut self.rows[idx];
        let eff = if row.start_ms + delta_ms < 0 {
            -row.start_ms
        } else {
            delta_ms
        };
        row.start_ms += eff;
        row.end_ms = (row.end_ms + eff).max(row.start_ms + MIN_ROW_MS);
        for w in &mut row.words {
            w.start_ms = (w.start_ms + eff).max(0);
            w.end_ms = (w.end_ms + eff).max(w.start_ms + MIN_WORD_MS);
        }
    }

    pub fn set_row_start(&mut self, idx: usize, new_start: i64) {
        if idx >= self.rows.len() {
            return;
        }
        self.push_undo();
        let row = &mut self.rows[idx];
        let old_s = row.start_ms;
        let old_e = row.end_ms;
        let s = new_start.max(0);
        row.start_ms = s;
        if row.end_ms < s + MIN_ROW_MS {
            row.end_ms = s + MIN_ROW_MS;
        }
        if row.words.iter().any(|w| w.start_ms < s || w.end_ms > row.end_ms) {
            row.remap_words_into_row(old_s, old_e);
        }
    }

    pub fn set_row_end(&mut self, idx: usize, new_end: i64) {
        if idx >= self.rows.len() {
            return;
        }
        self.push_undo();
        let row = &mut self.rows[idx];
        let old_s = row.start_ms;
        let old_e = row.end_ms;
        let e = new_end.max(row.start_ms + MIN_ROW_MS);
        row.end_ms = e;
        if row.words.iter().any(|w| w.end_ms > e || w.start_ms < row.start_ms) {
            row.remap_words_into_row(old_s, old_e);
        }
    }

    pub fn shift_all_times(&mut self, delta_ms: i64) {
        if delta_ms == 0 || self.rows.is_empty() {
            return;
        }
        self.push_undo();
        for row in &mut self.rows {
            row.start_ms = (row.start_ms + delta_ms).max(0);
            row.end_ms = (row.end_ms + delta_ms).max(row.start_ms + MIN_ROW_MS);
            for w in &mut row.words {
                w.start_ms = (w.start_ms + delta_ms).max(0);
                w.end_ms = (w.end_ms + delta_ms).max(w.start_ms + MIN_WORD_MS);
            }
        }
    }

    /// Splits a row's `text` into script-aware timed word blocks across `[start_ms, end_ms]`.
    pub fn auto_split_row_words(&mut self, idx: usize) {
        let Some(row) = self.rows.get(idx) else {
            return;
        };
        let words = split_to_editor_words(&row.text, row.start_ms, row.end_ms);
        if words.is_empty() {
            return;
        }
        self.push_undo();
        self.rows[idx].words = words;
        self.rows[idx].normalize_bounds();
    }

    /// Splits `words[word_idx]` into two halves (by character count and time).
    pub fn split_word(&mut self, row_idx: usize, word_idx: usize) -> bool {
        let Some(w) = self.rows.get(row_idx).and_then(|r| r.words.get(word_idx)) else {
            return false;
        };
        let chars: Vec<char> = w.text.chars().collect();
        if chars.len() < 2 {
            return false;
        }
        let mid_c = chars.len() / 2;
        let left_txt: String = chars[..mid_c].iter().collect();
        let right_txt: String = chars[mid_c..].iter().collect();
        let mid_t = ((w.start_ms + w.end_ms) / 2).max(w.start_ms + MIN_WORD_MS);
        let right_end = w.end_ms.max(mid_t + MIN_WORD_MS);
        let left_w = EditorWord {
            start_ms: w.start_ms,
            end_ms: mid_t,
            text: left_txt,
        };
        let right_w = EditorWord {
            start_ms: mid_t,
            end_ms: right_end,
            text: right_txt,
        };
        self.push_undo();
        let row = &mut self.rows[row_idx];
        row.words[word_idx] = left_w;
        row.words.insert(word_idx + 1, right_w);
        row.sync_text_from_words();
        row.normalize_bounds();
        true
    }

    /// Merges `words[word_idx]` with `words[word_idx + 1]`.
    pub fn merge_word_with_next(&mut self, row_idx: usize, word_idx: usize) -> bool {
        let can = self
            .rows
            .get(row_idx)
            .is_some_and(|r| word_idx + 1 < r.words.len());
        if !can {
            return false;
        }
        self.push_undo();
        let row = &mut self.rows[row_idx];
        let next = row.words.remove(word_idx + 1);
        let cur = &mut row.words[word_idx];
        cur.text.push_str(&next.text);
        cur.end_ms = cur.end_ms.max(next.end_ms);
        row.sync_text_from_words();
        row.normalize_bounds();
        true
    }

    /// Option B edge resize: adjusts only the leading edge (and first word),
    /// cascading into following words only if squeezed below `MIN_WORD_MS`.
    pub fn resize_row_start_from_snapshot(
        &mut self,
        idx: usize,
        orig_words: &[EditorWord],
        orig_end: i64,
        new_start: i64,
    ) {
        let Some(row) = self.rows.get_mut(idx) else {
            return;
        };
        let s = new_start.max(0).min(orig_end - MIN_ROW_MS);
        row.start_ms = s;
        row.end_ms = orig_end.max(s + MIN_ROW_MS);
        if orig_words.is_empty() {
            return;
        }
        row.words = orig_words.to_vec();
        let mut cursor = s;
        let last_i = row.words.len() - 1;
        for (i, w) in row.words.iter_mut().enumerate() {
            if i == 0 {
                w.start_ms = s;
                w.end_ms = w.end_ms.max(w.start_ms + MIN_WORD_MS).min(row.end_ms);
                cursor = w.end_ms;
            } else if w.start_ms < cursor {
                let dur = (w.end_ms - w.start_ms).max(MIN_WORD_MS);
                w.start_ms = cursor;
                w.end_ms = (cursor + dur).min(row.end_ms).max(w.start_ms + MIN_WORD_MS);
                cursor = w.end_ms;
            } else {
                break;
            }
            if i == last_i && w.end_ms > row.end_ms {
                row.end_ms = w.end_ms;
            }
        }
        row.normalize_bounds();
    }

    /// Option B edge resize: adjusts only the trailing edge (and last word),
    /// cascading backwards only if squeezed below `MIN_WORD_MS`.
    pub fn resize_row_end_from_snapshot(
        &mut self,
        idx: usize,
        orig_words: &[EditorWord],
        orig_start: i64,
        new_end: i64,
    ) {
        let Some(row) = self.rows.get_mut(idx) else {
            return;
        };
        let e = new_end.max(orig_start + MIN_ROW_MS);
        row.start_ms = orig_start.max(0);
        row.end_ms = e;
        if orig_words.is_empty() {
            return;
        }
        row.words = orig_words.to_vec();
        let mut cursor = e;
        let last_i = row.words.len() - 1;
        for i in (0..=last_i).rev() {
            let w = &mut row.words[i];
            if i == last_i {
                w.end_ms = e;
                w.start_ms = w.start_ms.min(e - MIN_WORD_MS).max(row.start_ms);
                cursor = w.start_ms;
            } else if w.end_ms > cursor {
                let dur = (w.end_ms - w.start_ms).max(MIN_WORD_MS);
                w.end_ms = cursor;
                w.start_ms = (cursor - dur).max(row.start_ms).min(w.end_ms - MIN_WORD_MS);
                cursor = w.start_ms;
            } else {
                break;
            }
        }
        row.normalize_bounds();
    }

    /// Live-moves an entire row and all its words from a drag-start snapshot.
    pub fn move_row_from_snapshot(
        &mut self,
        idx: usize,
        orig_start: i64,
        orig_end: i64,
        orig_words: &[EditorWord],
        delta_ms: i64,
    ) {
        let Some(row) = self.rows.get_mut(idx) else {
            return;
        };
        let eff = if orig_start + delta_ms < 0 {
            -orig_start
        } else {
            delta_ms
        };
        row.start_ms = orig_start + eff;
        row.end_ms = (orig_end + eff).max(row.start_ms + MIN_ROW_MS);
        row.words = orig_words
            .iter()
            .map(|w| EditorWord {
                start_ms: (w.start_ms + eff).max(0),
                end_ms: (w.end_ms + eff).max((w.start_ms + eff).max(0) + MIN_WORD_MS),
                text: w.text.clone(),
            })
            .collect();
    }

    /// Push-pull seam drag between `words[left_idx]` and `words[left_idx + 1]`.
    pub fn set_word_seam_live(&mut self, row_idx: usize, left_idx: usize, new_seam_ms: i64) {
        let Some(row) = self.rows.get_mut(row_idx) else {
            return;
        };
        if left_idx + 1 >= row.words.len() {
            return;
        }
        let min_t = row.words[left_idx].start_ms + MIN_WORD_MS;
        let max_t = row.words[left_idx + 1].end_ms - MIN_WORD_MS;
        if min_t > max_t {
            return;
        }
        let t = new_seam_ms.clamp(min_t, max_t);
        row.words[left_idx].end_ms = t;
        row.words[left_idx + 1].start_ms = t;
    }

    /// Adjusts one word's start/end without pushing undo (caller pushes undo on drag start).
    pub fn set_word_timing_live(
        &mut self,
        row_idx: usize,
        word_idx: usize,
        new_start: i64,
        new_end: i64,
    ) {
        let Some(row) = self.rows.get_mut(row_idx) else {
            return;
        };
        let Some(w) = row.words.get_mut(word_idx) else {
            return;
        };
        let s = new_start.max(0);
        let e = new_end.max(s + MIN_WORD_MS);
        w.start_ms = s;
        w.end_ms = e;
        row.normalize_bounds();
    }

    /// Tap-to-Sync: stamps `now_ms` onto the current word (or row if no words),
    /// returning the next `(row_idx, Option<word_idx>)` to focus.
    pub fn tap_sync(
        &mut self,
        row_idx: usize,
        word_idx: Option<usize>,
        now_ms: i64,
    ) -> (usize, Option<usize>) {
        let t = now_ms.max(0);
        let Some(words_empty) = self.rows.get(row_idx).map(|r| r.words.is_empty()) else {
            return (row_idx, word_idx);
        };
        self.push_undo();
        if words_empty {
            // Line-level tap: stamp this row's start (or end if already stamped earlier) and advance.
            let r = &mut self.rows[row_idx];
            r.start_ms = t;
            if r.end_ms <= t + MIN_ROW_MS {
                r.end_ms = t + 2500;
            }
            if row_idx > 0 {
                let prev = &mut self.rows[row_idx - 1];
                if !prev.is_bg() && prev.end_ms > t && t > prev.start_ms + MIN_ROW_MS {
                    prev.end_ms = t;
                }
            }
            let next_r = (row_idx + 1).min(self.rows.len().saturating_sub(1));
            return (next_r, None);
        }

        let wi = word_idx.unwrap_or(0).min(self.rows[row_idx].words.len() - 1);
        let wlen = self.rows[row_idx].words.len();
        {
            let r = &mut self.rows[row_idx];
            if wi == 0 {
                r.start_ms = t;
                r.words[0].start_ms = t;
                r.words[0].end_ms = r.words[0].end_ms.max(t + 250);
            } else {
                r.words[wi - 1].end_ms = t.max(r.words[wi - 1].start_ms + MIN_WORD_MS);
                r.words[wi].start_ms = t;
                r.words[wi].end_ms = r.words[wi].end_ms.max(t + 250);
            }
            if wi + 1 == wlen {
                r.end_ms = r.words[wi].end_ms;
            }
            r.normalize_bounds();
        }
        if wi + 1 < wlen {
            (row_idx, Some(wi + 1))
        } else {
            let next_r = (row_idx + 1).min(self.rows.len().saturating_sub(1));
            let next_w = if next_r != row_idx && !self.rows[next_r].words.is_empty() {
                Some(0)
            } else {
                None
            };
            (next_r, next_w)
        }
    }

    pub fn update_row_text(&mut self, idx: usize, text: String) {
        let Some(row) = self.rows.get(idx) else {
            return;
        };
        if row.text == text {
            return;
        }
        self.push_undo();
        self.rows[idx].text = text;
    }

    pub fn update_row_trans(&mut self, idx: usize, trans: String) {
        let Some(row) = self.rows.get(idx) else {
            return;
        };
        if row.trans == trans {
            return;
        }
        self.push_undo();
        self.rows[idx].trans = trans;
    }

    pub fn update_row_roma(&mut self, idx: usize, roma: String) {
        let Some(row) = self.rows.get(idx) else {
            return;
        };
        if row.roma == roma {
            return;
        }
        self.push_undo();
        self.rows[idx].roma = roma;
    }

    pub fn update_word_text(&mut self, row_idx: usize, word_idx: usize, text: String) {
        let Some(w) = self.rows.get(row_idx).and_then(|r| r.words.get(word_idx)) else {
            return;
        };
        if w.text == text {
            return;
        }
        self.push_undo();
        self.rows[row_idx].words[word_idx].text = text;
        self.rows[row_idx].sync_text_from_words();
    }
}

fn convert_words(words: &[Word], line_start: i64, line_end: i64) -> Vec<EditorWord> {
    let mut out = Vec::with_capacity(words.len());
    for (i, w) in words.iter().enumerate() {
        let ws = w.start.unwrap_or(line_start).max(0);
        let we = w
            .end
            .or_else(|| words.get(i + 1).and_then(|n| n.start))
            .unwrap_or(line_end)
            .max(ws + MIN_WORD_MS);
        out.push(EditorWord {
            start_ms: ws,
            end_ms: we,
            text: w.text.clone(),
        });
    }
    out
}

fn split_to_editor_words(text: &str, start_ms: i64, end_ms: i64) -> Vec<EditorWord> {
    oly_engine::export::split_text_to_words(text, start_ms, end_ms)
        .into_iter()
        .map(|w| EditorWord {
            start_ms: w.start.unwrap_or(start_ms),
            end_ms: w.end.unwrap_or(end_ms),
            text: w.text,
        })
        .collect()
}

/// Formats milliseconds as `MM:SS.mmm` for editor display.
pub fn fmt_ms(ms: i64) -> String {
    let c = ms.max(0);
    let m = c / 60_000;
    let s = (c % 60_000) / 1_000;
    let rem = c % 1_000;
    format!("{m:02}:{s:02}.{rem:03}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn editor_insert_harmony_duet_split_undo_and_export_roundtrip() {
        let doc = LyricDoc {
            title: "Track".into(),
            artist: "Singer".into(),
            duration_sec: 10.0,
            lines: vec![LyricLine {
                start: Some(1000),
                end: Some(4000),
                text: "Hello world".into(),
                trans: "你好世界".into(),
                ..Default::default()
            }],
            ..Default::default()
        };

        let mut ed = EditorDocState::from_lyric_doc(&doc);
        assert_eq!(ed.rows.len(), 1);
        ed.auto_split_row_words(0);
        assert_eq!(ed.rows[0].words.len(), 2);

        let bg_i = ed.insert_harmony_after(0);
        assert_eq!(bg_i, 1);
        assert_eq!(ed.rows[1].role, EditorRole::Harmony);

        let lead2 = ed.insert_lead_after(Some(1), 4500);
        ed.set_role(lead2, EditorRole::Duet);
        assert_eq!(ed.rows[lead2].role, EditorRole::Duet);

        assert!(ed.split_word(0, 0));
        assert_eq!(ed.rows[0].words.len(), 3);
        assert!(ed.merge_word_with_next(0, 0));
        assert_eq!(ed.rows[0].words.len(), 2);

        let exported_doc = ed.to_lyric_doc();
        assert!(exported_doc.duet);
        let ttml = oly_engine::export::export_ttml(&exported_doc);
        let parsed = oly_engine::parsers::parse_ttml(&ttml).expect("valid TTML");
        assert_eq!(parsed.lines.len(), 2);
        assert!(parsed.lines[0].bg.is_some());
        assert_eq!(parsed.lines[1].singer.as_deref(), Some("v2"));

        assert!(ed.can_undo());
        assert!(ed.undo());
        assert!(ed.can_redo());
        assert!(ed.redo());
    }

    #[test]
    fn shrinking_row_bounds_remaps_all_words_inside_and_in_order() {
        let doc = LyricDoc {
            title: "Track".into(),
            lines: vec![LyricLine {
                start: Some(1000),
                end: Some(5000),
                text: "I'm the same I'm the same".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut ed = EditorDocState::from_lyric_doc(&doc);
        ed.auto_split_row_words(0);
        assert_eq!(ed.rows[0].words.len(), 6);

        ed.set_row_start(0, 3000);
        ed.set_row_end(0, 4500);
        let r = &ed.rows[0];
        assert_eq!(r.start_ms, 3000);
        assert_eq!(r.end_ms, 4500);
        for w in &r.words {
            assert!(w.start_ms >= r.start_ms && w.end_ms <= r.end_ms, "word out of bounds: {w:?}");
            assert!(w.end_ms > w.start_ms);
        }
        for pair in r.words.windows(2) {
            assert!(pair[0].start_ms <= pair[1].start_ms);
        }
    }

    #[test]
    fn nle_edge_resize_preserves_middle_words_and_seam_drag_links_neighbors() {
        let doc = LyricDoc {
            title: "Track".into(),
            lines: vec![LyricLine {
                start: Some(1000),
                end: Some(4000),
                text: "one two three".into(),
                ..Default::default()
            }],
            ..Default::default()
        };
        let mut ed = EditorDocState::from_lyric_doc(&doc);
        ed.auto_split_row_words(0);
        assert_eq!(ed.rows[0].words.len(), 3);
        let orig_words = ed.rows[0].words.clone();
        let mid_before = orig_words[1].clone();

        // Extend right edge by +1000ms -> only last word extends, middle word untouched.
        ed.resize_row_end_from_snapshot(0, &orig_words, 1000, 5000);
        assert_eq!(ed.rows[0].end_ms, 5000);
        assert_eq!(ed.rows[0].words[1], mid_before);
        assert_eq!(ed.rows[0].words[2].end_ms, 5000);

        // Push-pull seam between word 0 and word 1.
        let seam_t = ed.rows[0].words[0].start_ms + 400;
        ed.set_word_seam_live(0, 0, seam_t);
        assert_eq!(ed.rows[0].words[0].end_ms, seam_t);
        assert_eq!(ed.rows[0].words[1].start_ms, seam_t);
    }
}
