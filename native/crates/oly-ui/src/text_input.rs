//! Single-line text field state with drag selection and UTF-16 Windows/macOS IME bridge.
//!
//! Designed to pair directly with GPUI's `EntityInputHandler` and
//! [`crate::chrome::paint_glass_input_selectable`] so applications like OverLyrics
//! get full CJK IME composition, drag-to-select, and keyboard editing without
//! duplicating UTF-16 ↔ UTF-8 offset conversion logic.

use std::ops::Range;

use gpui_kit::{App, ClipboardItem, Window};

use crate::chrome;

/// Result of handling a single-line keyboard shortcut on [`TextFieldState`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TextKeyOutcome {
    Ignored,
    Handled,
    Edited,
    Submit,
    Cancel,
}

/// Reusable single-line text editing buffer with character-indexed selection and IME preedit range.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TextFieldState {
    pub text: String,
    /// Selection anchor as a Unicode scalar (`char`) index.
    pub anchor: usize,
    /// Active caret / selection head as a Unicode scalar (`char`) index.
    pub head: usize,
    /// Active IME marked (preedit) range as UTF-8 byte indices into `text`.
    pub marked: Option<Range<usize>>,
    /// Maximum allowed Unicode scalar count (0 = unlimited).
    pub max_chars: usize,
}

impl Default for TextFieldState {
    fn default() -> Self {
        Self::new("")
    }
}

impl TextFieldState {
    pub fn new(initial: impl Into<String>) -> Self {
        let text = initial.into();
        let end = text.chars().count();
        Self {
            text,
            anchor: end,
            head: end,
            marked: None,
            max_chars: 96,
        }
    }

    pub fn with_max_chars(mut self, max_chars: usize) -> Self {
        self.max_chars = max_chars;
        self
    }

    pub fn is_empty(&self) -> bool {
        self.text.is_empty()
    }

    pub fn char_len(&self) -> usize {
        self.text.chars().count()
    }

    pub fn clamp_indices(&mut self) {
        let len = self.char_len();
        self.anchor = self.anchor.min(len);
        self.head = self.head.min(len);
    }

    /// Current caret position as a clamped `char` index.
    pub fn caret(&self) -> usize {
        self.head.min(self.char_len())
    }

    /// Active non-empty selection as `(start_char, end_char)` with `start < end`.
    pub fn selection(&self) -> Option<(usize, usize)> {
        let len = self.char_len();
        let a = self.anchor.min(len);
        let b = self.head.min(len);
        (a != b).then(|| (a.min(b), a.max(b)))
    }

    /// Returns the currently selected substring, if any.
    pub fn selected_text(&self) -> Option<String> {
        let (lo, hi) = self.selection()?;
        let b0 = Self::char_to_utf8_offset(&self.text, lo);
        let b1 = Self::char_to_utf8_offset(&self.text, hi);
        Some(self.text[b0..b1].to_string())
    }

    /// Handles common single-line editing shortcuts (`Ctrl+A/C/X/V`, `Enter`, `Escape`,
    /// `Backspace`, `Delete`, arrows, `Home`/`End`). Printable characters are intentionally
    /// left unhandled so GPUI `EntityInputHandler` / OS IME processes them cleanly.
    pub fn handle_key_event(
        &mut self,
        key: &str,
        ctrl: bool,
        shift: bool,
        cx: &mut App,
    ) -> TextKeyOutcome {
        if ctrl && key == "a" {
            self.select_all();
            return TextKeyOutcome::Handled;
        }
        if ctrl && key == "c" {
            if let Some(sel) = self.selected_text() {
                cx.write_to_clipboard(ClipboardItem::new_string(sel));
            }
            return TextKeyOutcome::Handled;
        }
        if ctrl && key == "x" {
            if let Some(sel) = self.selected_text() {
                cx.write_to_clipboard(ClipboardItem::new_string(sel));
                self.backspace();
                return TextKeyOutcome::Edited;
            }
            return TextKeyOutcome::Handled;
        }
        if ctrl && key == "v" {
            if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                self.insert_text(&text);
                return TextKeyOutcome::Edited;
            }
            return TextKeyOutcome::Handled;
        }
        match key {
            "enter" | "return" => TextKeyOutcome::Submit,
            "escape" => TextKeyOutcome::Cancel,
            "backspace" => {
                self.backspace();
                TextKeyOutcome::Edited
            }
            "delete" => {
                self.delete();
                TextKeyOutcome::Edited
            }
            "left" => {
                self.move_left(shift);
                TextKeyOutcome::Handled
            }
            "right" => {
                self.move_right(shift);
                TextKeyOutcome::Handled
            }
            "home" => {
                self.move_home(shift);
                TextKeyOutcome::Handled
            }
            "end" => {
                self.move_end(shift);
                TextKeyOutcome::Handled
            }
            _ => TextKeyOutcome::Ignored,
        }
    }

    pub fn set_cursor(&mut self, char_idx: usize) {
        let c = char_idx.min(self.char_len());
        self.anchor = c;
        self.head = c;
    }

    pub fn extend_selection(&mut self, char_idx: usize) {
        let len = self.char_len();
        self.anchor = self.anchor.min(len);
        self.head = char_idx.min(len);
    }

    pub fn select_all(&mut self) {
        self.anchor = 0;
        self.head = self.char_len();
    }

    pub fn clear(&mut self) {
        self.text.clear();
        self.anchor = 0;
        self.head = 0;
        self.marked = None;
    }

    pub fn set_text(&mut self, new_text: impl Into<String>) {
        self.text = new_text.into();
        let end = self.char_len();
        self.anchor = end;
        self.head = end;
        self.marked = None;
    }

    pub fn move_left(&mut self, extend: bool) {
        self.clamp_indices();
        if !extend && self.anchor != self.head {
            let lo = self.anchor.min(self.head);
            self.anchor = lo;
            self.head = lo;
        } else {
            self.head = self.head.saturating_sub(1);
            if !extend {
                self.anchor = self.head;
            }
        }
    }

    pub fn move_right(&mut self, extend: bool) {
        self.clamp_indices();
        let len = self.char_len();
        if !extend && self.anchor != self.head {
            let hi = self.anchor.max(self.head);
            self.anchor = hi;
            self.head = hi;
        } else {
            self.head = (self.head + 1).min(len);
            if !extend {
                self.anchor = self.head;
            }
        }
    }

    pub fn move_home(&mut self, extend: bool) {
        self.clamp_indices();
        self.head = 0;
        if !extend {
            self.anchor = 0;
        }
    }

    pub fn move_end(&mut self, extend: bool) {
        self.clamp_indices();
        let len = self.char_len();
        self.head = len;
        if !extend {
            self.anchor = len;
        }
    }

    pub fn backspace(&mut self) -> bool {
        self.clamp_indices();
        if let Some((lo, hi)) = self.selection() {
            let b0 = Self::char_to_utf8_offset(&self.text, lo);
            let b1 = Self::char_to_utf8_offset(&self.text, hi);
            self.text.replace_range(b0..b1, "");
            self.anchor = lo;
            self.head = lo;
            self.marked = None;
            return true;
        }
        if self.head > 0 {
            let prev = self.head - 1;
            let b0 = Self::char_to_utf8_offset(&self.text, prev);
            let b1 = Self::char_to_utf8_offset(&self.text, self.head);
            self.text.replace_range(b0..b1, "");
            self.anchor = prev;
            self.head = prev;
            self.marked = None;
            return true;
        }
        false
    }

    pub fn delete(&mut self) -> bool {
        self.clamp_indices();
        if self.selection().is_some() {
            return self.backspace();
        }
        let len = self.char_len();
        if self.head < len {
            let b0 = Self::char_to_utf8_offset(&self.text, self.head);
            let b1 = Self::char_to_utf8_offset(&self.text, self.head + 1);
            self.text.replace_range(b0..b1, "");
            self.marked = None;
            return true;
        }
        false
    }

    pub fn insert_text(&mut self, new_text: &str) -> bool {
        self.clamp_indices();
        let (lo, hi) = self.selection().unwrap_or((self.head, self.head));
        let remaining = if self.max_chars == 0 {
            usize::MAX
        } else {
            self.max_chars
                .saturating_sub(self.char_len().saturating_sub(hi - lo))
        };
        let filtered: String = new_text
            .chars()
            .filter(|c| !c.is_control())
            .take(remaining)
            .collect();
        if filtered.is_empty() && lo == hi {
            return false;
        }
        let b0 = Self::char_to_utf8_offset(&self.text, lo);
        let b1 = Self::char_to_utf8_offset(&self.text, hi);
        let added = filtered.chars().count();
        self.text.replace_range(b0..b1, &filtered);
        self.anchor = lo + added;
        self.head = lo + added;
        self.marked = None;
        true
    }

    pub fn utf16_to_utf8_offset(s: &str, utf16_idx: usize) -> usize {
        let mut u16_acc = 0usize;
        for (byte_idx, ch) in s.char_indices() {
            if u16_acc >= utf16_idx {
                return byte_idx;
            }
            u16_acc += ch.len_utf16();
        }
        s.len()
    }

    pub fn utf8_to_utf16_offset(s: &str, utf8_idx: usize) -> usize {
        let clamped = utf8_idx.min(s.len());
        let mut u16_acc = 0usize;
        for (byte_idx, ch) in s.char_indices() {
            if byte_idx >= clamped {
                break;
            }
            u16_acc += ch.len_utf16();
        }
        u16_acc
    }

    pub fn char_to_utf8_offset(s: &str, char_idx: usize) -> usize {
        s.char_indices()
            .nth(char_idx)
            .map(|(i, _)| i)
            .unwrap_or(s.len())
    }

    pub fn utf8_to_char_offset(s: &str, utf8_idx: usize) -> usize {
        let clamped = utf8_idx.min(s.len());
        s[..clamped].chars().count()
    }

    /// Selection range in UTF-16 code units (for GPUI `EntityInputHandler::selected_text_range`).
    pub fn selected_utf16_range(&self) -> Range<usize> {
        let len = self.char_len();
        let lo = self.anchor.min(self.head).min(len);
        let hi = self.anchor.max(self.head).min(len);
        let b0 = Self::char_to_utf8_offset(&self.text, lo);
        let b1 = Self::char_to_utf8_offset(&self.text, hi);
        Self::utf8_to_utf16_offset(&self.text, b0)..Self::utf8_to_utf16_offset(&self.text, b1)
    }

    /// Marked IME preedit range in UTF-16 code units (for `EntityInputHandler::marked_text_range`).
    pub fn marked_utf16_range(&self) -> Option<Range<usize>> {
        let r = self.marked.as_ref()?;
        let s = Self::utf8_to_utf16_offset(&self.text, r.start);
        let e = Self::utf8_to_utf16_offset(&self.text, r.end);
        Some(s..e)
    }

    /// Reads text in a UTF-16 range and returns `(substring, clamped_utf16_range)`.
    pub fn text_for_utf16_range(&self, range_utf16: Range<usize>) -> (String, Range<usize>) {
        let start = Self::utf16_to_utf8_offset(&self.text, range_utf16.start);
        let end = Self::utf16_to_utf8_offset(&self.text, range_utf16.end);
        let lo = start.min(end);
        let hi = start.max(end);
        let adjusted = Self::utf8_to_utf16_offset(&self.text, lo)
            ..Self::utf8_to_utf16_offset(&self.text, hi);
        (self.text[lo..hi].to_string(), adjusted)
    }

    /// Implements `EntityInputHandler::replace_text_in_range`.
    pub fn replace_text_in_utf16_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
    ) {
        let byte_range = self.resolve_ime_byte_range(range_utf16);
        let filtered: String = new_text.chars().filter(|c| !c.is_control()).collect();
        let replaced_chars = self.text[byte_range.clone()].chars().count();
        let limit = if self.max_chars == 0 {
            usize::MAX
        } else {
            self.max_chars
                .saturating_sub(self.char_len().saturating_sub(replaced_chars))
        };
        let clamped: String = filtered.chars().take(limit).collect();
        let insert_start = byte_range.start;
        self.text.replace_range(byte_range, &clamped);
        let new_caret = Self::utf8_to_char_offset(&self.text, insert_start + clamped.len());
        self.anchor = new_caret;
        self.head = new_caret;
        self.marked = None;
    }

    /// Implements `EntityInputHandler::replace_and_mark_text_in_range`.
    pub fn replace_and_mark_text_in_utf16_range(
        &mut self,
        range_utf16: Option<Range<usize>>,
        new_text: &str,
        new_selected_range_utf16: Option<Range<usize>>,
    ) {
        let byte_range = self.resolve_ime_byte_range(range_utf16);
        let filtered: String = new_text.chars().filter(|c| !c.is_control()).collect();
        let start = byte_range.start;
        self.text.replace_range(byte_range, &filtered);
        if filtered.is_empty() {
            self.marked = None;
            let c = Self::utf8_to_char_offset(&self.text, start);
            self.anchor = c;
            self.head = c;
        } else {
            let end = start + filtered.len();
            self.marked = Some(start..end);
            if let Some(sel) = new_selected_range_utf16 {
                let s_off = Self::utf16_to_utf8_offset(&filtered, sel.start);
                let e_off = Self::utf16_to_utf8_offset(&filtered, sel.end);
                self.anchor = Self::utf8_to_char_offset(&self.text, start + s_off);
                self.head = Self::utf8_to_char_offset(&self.text, start + e_off);
            } else {
                let c = Self::utf8_to_char_offset(&self.text, end);
                self.anchor = c;
                self.head = c;
            }
        }
    }

    pub fn unmark(&mut self) {
        self.marked = None;
    }

    fn resolve_ime_byte_range(&self, range_utf16: Option<Range<usize>>) -> Range<usize> {
        if let Some(r) = range_utf16 {
            let a = Self::utf16_to_utf8_offset(&self.text, r.start);
            let b = Self::utf16_to_utf8_offset(&self.text, r.end);
            a.min(b)..a.max(b)
        } else if let Some(m) = self.marked.clone() {
            m.start.min(self.text.len())..m.end.min(self.text.len())
        } else {
            let len = self.char_len();
            let lo = self.anchor.min(self.head).min(len);
            let hi = self.anchor.max(self.head).min(len);
            Self::char_to_utf8_offset(&self.text, lo)..Self::char_to_utf8_offset(&self.text, hi)
        }
    }

    /// Maps a horizontal pointer coordinate `mouse_x` inside a single-line input box to the
    /// nearest Unicode scalar (`char`) boundary index.
    #[allow(clippy::too_many_arguments)]
    pub fn hit_char_index(
        &self,
        window: &Window,
        rect_x: f32,
        rect_w: f32,
        inset_left: f32,
        inset_right: f32,
        font_size: f32,
        secret: bool,
        mouse_x: f32,
    ) -> usize {
        let shown = if secret && !self.text.is_empty() {
            "•".repeat(self.text.chars().count().min(48))
        } else {
            self.text.clone()
        };
        let char_count = shown.chars().count();
        if char_count == 0 {
            return 0;
        }
        let text_x = rect_x + inset_left;
        let max_w = (rect_w - inset_left - inset_right).max(14.0);
        let full_w = chrome::measure(window, &shown, font_size, 500.0).0;
        let draw_x = if full_w > max_w {
            text_x - (full_w - max_w)
        } else {
            text_x
        };
        let rel_x = mouse_x - draw_x;
        if rel_x <= 0.0 {
            return 0;
        }
        let mut prev_w = 0.0_f32;
        let mut prefix = String::new();
        for (i, ch) in shown.chars().enumerate() {
            prefix.push(ch);
            let w = chrome::measure(window, &prefix, font_size, 500.0).0;
            if rel_x < (prev_w + w) * 0.5 {
                return i;
            }
            prev_w = w;
        }
        char_count
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selection_and_editing_handle_cjk_and_emoji_utf16_correctly() {
        let mut field = TextFieldState::new("你好😀World");
        assert_eq!(field.char_len(), 8);
        assert_eq!(field.caret(), 8);

        // Emoji 😀 is 2 UTF-16 code units; "你好" = 2, "😀" = 2, "World" = 5 -> total 9 UTF-16 units.
        assert_eq!(field.selected_utf16_range(), 9..9);

        // Select "😀" via UTF-16 range 2..4 and replace with "液体玻璃".
        field.replace_text_in_utf16_range(Some(2..4), "液体玻璃");
        assert_eq!(field.text, "你好液体玻璃World");
        assert_eq!(field.caret(), 6);

        // IME preedit composition then commit replaces only the marked range.
        field.replace_and_mark_text_in_utf16_range(None, "shuru", None);
        assert_eq!(field.text, "你好液体玻璃shuruWorld");
        assert!(field.marked_utf16_range().is_some());

        field.replace_text_in_utf16_range(None, "输入");
        assert_eq!(field.text, "你好液体玻璃输入World");
        assert!(field.marked.is_none());

        // Select all + Backspace clears cleanly.
        field.select_all();
        assert_eq!(field.selection(), Some((0, field.char_len())));
        assert!(field.backspace());
        assert!(field.is_empty());
        assert_eq!(field.caret(), 0);
    }

    #[test]
    fn keyboard_cursor_and_shift_selection_clamp_bounds() {
        let mut field = TextFieldState::new("abc");
        field.move_left(true);
        field.move_left(true);
        assert_eq!(field.selection(), Some((1, 3)));
        assert_eq!(field.selected_text().as_deref(), Some("bc"));
        assert!(field.insert_text("XYZ"));
        assert_eq!(field.text, "aXYZ");
        assert_eq!(field.caret(), 4);

        field.move_home(false);
        assert_eq!(field.caret(), 0);
        assert!(field.delete());
        assert_eq!(field.text, "XYZ");
    }
}
