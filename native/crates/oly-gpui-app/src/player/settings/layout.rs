//! Settings panel, sidebar, tab bar, content viewport, and row hit geometry.

use super::*;

impl Settings {
    pub const ABOUT_HERO_H: f32 = 76.0;

    pub fn is_visual_card_key(key: &str) -> bool {
        matches!(key, "themeMode" | "ddaGlassStyle")
    }

    pub fn is_sub_item(key: &str) -> bool {
        matches!(
            key,
            "beatFlashThreshold"
                | "beatFlashStrength"
                | "beatWobbleThreshold"
                | "beatWobbleStrength"
                | "posterBeatWobble"
                | "hdrPeakBoost"
        )
    }

    pub fn row_has_subtitle(item: Item) -> bool {
        matches!(item.key, "action.pickCustomLyricsDir" | "action.pickDataDir")
    }

    pub fn visual_card_area(row: Box4) -> Box4 {
        Box4::new(
            row.x + 8.0,
            row.y + 28.0,
            (row.w - 16.0).max(80.0),
            (row.h - 34.0).max(52.0),
        )
    }

    pub fn visual_card_rects(row: Box4, count: usize) -> Vec<Box4> {
        let count = count.max(1);
        let area = Self::visual_card_area(row);
        let gap = 8.0_f32;
        let card_w = ((area.w - gap * (count - 1) as f32) / count as f32).max(40.0);
        (0..count)
            .map(|i| Box4::new(area.x + i as f32 * (card_w + gap), area.y, card_w, area.h))
            .collect()
    }

    pub fn slider_track_geom(item: Item, row: Box4) -> (f32, f32, f32) {
        let (left, right) = if Self::is_sub_item(item.key) {
            (32.0, 18.0)
        } else {
            (16.0, 16.0)
        };
        let y = if Self::row_has_subtitle(item) {
            row.y + 44.0
        } else {
            row.y + 34.0
        };
        (row.x + left, y, (row.w - left - right).max(20.0))
    }

    /// Estimates visible width of a setting title without requiring a GPU window handle.
    fn estimate_label_width(label: &str, font_sz: f32) -> f32 {
        label
            .chars()
            .map(|ch| if ch as u32 > 0x7F { font_sz } else { font_sz * 0.56 })
            .sum::<f32>()
    }

    /// Narrow tooltip hit-test: triggers only on an individual visual card / segmented option,
    /// near the row title text, or over the actual interactive control — never on empty row space.
    pub fn tooltip_hit_for_row(item: Item, row: Box4, mx: f32, my: f32) -> Option<(TooltipTarget, Box4)> {
        if !row.contains(mx, my) {
            return None;
        }
        // 1. Visual card options: each card shows its own tooltip; gaps between cards do not trigger.
        if let Control::Segmented(options) = item.control {
            if Self::is_visual_card_key(item.key) {
                for (&(opt_key, _), card) in
                    options.iter().zip(Self::visual_card_rects(row, options.len()))
                {
                    if card.contains(mx, my) {
                        return schema::option_tooltip(item.key, opt_key)
                            .map(|_| (TooltipTarget::Option(item.key, opt_key), card));
                    }
                }
            } else {
                let track = Self::segmented_track_rect(row, options.len());
                if track.contains(mx, my) {
                    let count = options.len().max(1);
                    let cell_w = track.w / count as f32;
                    let slot = (((mx - track.x) / cell_w.max(1.0)).floor() as isize)
                        .clamp(0, count.saturating_sub(1) as isize) as usize;
                    if let Some(&(opt_key, _)) = options.get(slot) {
                        let slot_rect = Box4::new(
                            track.x + slot as f32 * cell_w,
                            track.y,
                            cell_w,
                            track.h,
                        );
                        if schema::option_tooltip(item.key, opt_key).is_some() {
                            return Some((TooltipTarget::Option(item.key, opt_key), slot_rect));
                        }
                    }
                    if schema::item_tooltip(item.key).is_some() {
                        return Some((TooltipTarget::Row(item.key), track));
                    }
                    return None;
                }
            }
        }

        if schema::item_tooltip(item.key).is_none() {
            return None;
        }

        // 2. Tight label area near the setting name.
        let is_sub = Self::is_sub_item(item.key);
        let has_brand_icon = item.key.starts_with("lyrics.enabledSources.")
            || matches!(item.key, "action.appleMusicLogin" | "action.appleMusicLogout");
        let label_x = row.x + if is_sub { 24.0 } else if has_brand_icon { 40.0 } else { 8.0 };
        let font_sz = if is_sub { 12.0 } else { 12.5 };
        let max_label_w = match item.control {
            Control::Segmented(opts) if !Self::is_visual_card_key(item.key) => {
                (Self::segmented_track_rect(row, opts.len()).x - label_x - 8.0).max(40.0)
            }
            Control::Choice(_) | Control::Text { .. } => {
                (Self::choice_pill_rect(row).x - label_x - 8.0).max(40.0)
            }
            Control::Switch => {
                let tr = if item.key.starts_with("lyrics.enabledSources.") {
                    Self::source_switch_track(row)
                } else {
                    oly_ui::details::switch_track(row)
                };
                (tr.x - label_x - 8.0).max(40.0)
            }
            _ => (row.right() - 16.0 - label_x).max(40.0),
        };
        let label_w = Self::estimate_label_width(item.label, font_sz).min(max_label_w);
        let label_rect = if Self::is_visual_card_key(item.key) {
            Box4::new(label_x - 4.0, row.y + 3.0, label_w + 14.0, 20.0)
        } else if item.control.slider_bounds().is_some() {
            Box4::new(label_x - 4.0, row.y + 2.0, label_w + 14.0, 20.0)
        } else {
            Box4::new(label_x - 4.0, row.y + 8.0, label_w + 14.0, (row.h - 16.0).max(20.0))
        };
        if label_rect.contains(mx, my) {
            return Some((TooltipTarget::Row(item.key), label_rect));
        }

        // 3. Actual interactive control hit area only (no empty middle whitespace).
        let ctrl_rect = if item.control.slider_bounds().is_some() {
            let (tx, ty, tw) = Self::slider_track_geom(item, row);
            Some(Box4::new(tx - 8.0, ty - 11.0, tw + 16.0, 22.0))
        } else {
            match item.control {
                Control::Switch => Some(if item.key.starts_with("lyrics.enabledSources.") {
                    Self::source_switch_track(row)
                } else {
                    oly_ui::details::switch_track(row)
                }),
                Control::Choice(_) | Control::Text { .. } => Some(Self::choice_pill_rect(row)),
                Control::Action { .. } => Some(Box4::new(
                    row.right() - 8.0 - 92.0,
                    row.y + (row.h - 28.0) * 0.5,
                    92.0,
                    28.0,
                )),
                _ => None,
            }
        };
        ctrl_rect
            .filter(|r| r.contains(mx, my))
            .map(|r| (TooltipTarget::Row(item.key), r))
    }

    pub fn sidebar_width_for(kind: SettingsKind, r: Box4) -> f32 {
        match kind {
            SettingsKind::Lyrics => 0.0,
            SettingsKind::Application => (r.w * 0.20).clamp(104.0, 116.0),
        }
    }
    pub fn panel_for(kind: SettingsKind, w: f32, h: f32) -> Box4 {
        match kind {
            SettingsKind::Lyrics => {
                if w <= 580.0 {
                    Box4::new(0., 0., 380f32.min(w), h)
                } else {
                    let pw = 380.0_f32.min((w - 24.0).max(300.0)).min(w);
                    let ph = 520.0_f32.min((h - 24.0).max(320.0)).min(h);
                    Box4::new(12.0, ((h - ph) * 0.5).max(12.0), pw, ph)
                }
            }
            SettingsKind::Application => {
                if w <= 580.0 {
                    Box4::new(0., 0., w, h)
                } else {
                    let pw = 660.0_f32.min((w - 24.0).max(320.0)).min(w);
                    let ph = 520.0_f32.min((h - 24.0).max(280.0)).min(h);
                    Box4::new(12.0, ((h - ph) * 0.5).max(12.0), pw, ph)
                }
            }
        }
    }
    pub fn panel(w: f32, h: f32) -> Box4 {
        Self::panel_for(SettingsKind::Lyrics, w, h)
    }
    pub fn panel_rect(&self, w: f32, h: f32) -> Box4 {
        Self::panel_for(self.kind, w, h)
    }
    pub fn close_rect_for(kind: SettingsKind, r: Box4) -> Box4 {
        match kind {
            SettingsKind::Lyrics => Box4::new(r.right() - 44., r.y + 10., 30., 30.),
            SettingsKind::Application => Box4::new(r.right() - 40., r.y + 12., 28., 28.),
        }
    }
    pub fn tab_rect(r: Box4, i: usize) -> Box4 {
        Self::tab_rect_for_kind(SettingsKind::Lyrics, r, i, PAGES.len())
    }
    pub fn tab_rect_for(&self, r: Box4, i: usize) -> Box4 {
        Self::tab_rect_for_kind(self.kind, r, i, self.pages().len())
    }
    pub(super) fn tab_rect_for_kind(kind: SettingsKind, r: Box4, i: usize, count: usize) -> Box4 {
        match kind {
            SettingsKind::Lyrics => {
                let cell_w = (r.w - 24.0) / count.max(1) as f32;
                Box4::new(
                    r.x + 12.0 + i as f32 * cell_w + 2.0,
                    r.y + 54.0,
                    (cell_w - 4.0).max(24.0),
                    30.0,
                )
            }
            SettingsKind::Application => {
                let sw = Self::sidebar_width_for(kind, r);
                Box4::new(
                    r.x + 12.0,
                    r.y + 52.0 + i as f32 * 38.0,
                    (sw - 22.0).max(48.0),
                    34.0,
                )
            }
        }
    }
    pub fn content_for(kind: SettingsKind, rect: Box4) -> Box4 {
        match kind {
            SettingsKind::Lyrics => Box4::new(
                rect.x + 12.,
                rect.y + 96.,
                rect.w - 24.,
                (rect.h - 110.).max(10.),
            ),
            SettingsKind::Application => {
                let sw = Self::sidebar_width_for(kind, rect);
                Box4::new(
                    rect.x + sw + 14.,
                    rect.y + 52.,
                    (rect.w - sw - 28.).max(120.),
                    (rect.h - 66.).max(40.),
                )
            }
        }
    }
    pub fn content(rect: Box4) -> Box4 {
        Self::content_for(SettingsKind::Lyrics, rect)
    }
    pub fn content_box(&self, rect: Box4) -> Box4 {
        Self::content_for(self.kind, rect)
    }
    pub fn row_height(item: Item) -> f32 {
        if Self::is_visual_card_key(item.key) {
            104.0
        } else if item.control.slider_bounds().is_some() {
            if Self::row_has_subtitle(item) {
                66.0
            } else {
                56.0
            }
        } else if matches!(item.control, Control::Segmented(_)) {
            50.0
        } else if matches!(item.control, Control::PollQuestion(_)) {
            52.0
        } else if matches!(item.control, Control::PollOption(_, _)) {
            40.0
        } else if matches!(item.control, Control::PollSubmit(_)) {
            46.0
        } else if Self::row_has_subtitle(item) {
            54.0
        } else {
            44.0
        }
    }
    pub fn choice_pill_rect(row: Box4) -> Box4 {
        let pill_w = (row.w * 0.46).clamp(112.0, 186.0).min((row.w - 92.0).max(80.0));
        Box4::new(row.right() - 8.0 - pill_w, row.y + (row.h - 28.0) * 0.5, pill_w, 28.0)
    }
    pub(super) fn section_label(key: &str) -> Option<&'static str> {
        match key {
            "themeMode" => Some("窗口与主题"),
            "windowBackground" => Some("背景"),
            "hdCoverUpgrade" => Some("封面"),
            "lyricEngine" => Some("渲染与动效"),
            "fontFamily" => Some("字体与排版"),
            "idleLineOpacity" => Some("亮度"),
            "lyrics.enabledSources.kugou" => Some("歌词来源"),
            "lyrics.tierPreference" => Some("匹配策略"),
            "lyrics.autoTranslate" => Some("基础设置"),
            "lyrics.aiPreset" => Some("AI 服务配置"),
            "window.closeAction" => Some("运行与行为"),
            "lyrics.playerSyncOffsets.apple" => Some("播放器同步"),
            "lyrics.lyricsCacheMB" => Some("存储与重置"),
            "desktopRefraction" => Some("实验性功能"),
            "poll.question" => Some("社区投票"),
            "about.author" => Some("关于 OverLyrics"),
            "action.privacyPolicy" => Some("法律与隐私"),
            _ => None,
        }
    }
    pub(super) fn row_rects_for(&self, page: usize, rect: Box4, scroll: f32) -> Vec<(usize, Item, Box4)> {
        let c = Self::content_for(self.kind, rect);
        let mut y = c.y - scroll;
        if self.kind == SettingsKind::Application && page == 7 {
            y += Self::ABOUT_HERO_H;
        }
        let items = self.items_on(page);
        let mut out = Vec::with_capacity(items.len());
        let mut has_sources_header = false;
        let mut has_sync_header = false;
        let mut has_alias_header = false;
        let mut has_poll_header = false;
        for (i, item) in items.into_iter().enumerate() {
            let mut extra_card_gap = false;
            let header = if item.key.starts_with("lyrics.enabledSources.") {
                if !has_sources_header {
                    has_sources_header = true;
                    Some("歌词来源")
                } else {
                    None
                }
            } else if matches!(item.key, "lyrics.playerSyncOffsets.apple")
                || item.key == ACTIVE_PLAYER_OFFSET_KEY
                || item.key == CUSTOM_PLAYER_OFFSET_KEY
            {
                if !has_sync_header {
                    has_sync_header = true;
                    Some("播放器同步")
                } else {
                    None
                }
            } else if item.key == "lyrics.artistAliases" {
                if !has_alias_header {
                    has_alias_header = true;
                    Some("歌手名映射")
                } else {
                    None
                }
            } else if item.key == "lyrics.addArtistAlias" && !has_alias_header {
                has_alias_header = true;
                Some("歌手名映射")
            } else if item.key == "poll.question" {
                if !has_poll_header {
                    has_poll_header = true;
                    Some("社区投票")
                } else {
                    extra_card_gap = true;
                    None
                }
            } else {
                Self::section_label(item.key)
            };
            if header.is_some() {
                if i > 0 {
                    y += 16.0;
                }
                y += 24.0;
            } else if extra_card_gap && i > 0 {
                y += 12.0;
            }
            let h = Self::row_height(item);
            let r = Box4::new(c.x + 2.0, y, (c.w - 4.0).max(40.0), h);
            y += h + 4.0;
            out.push((i, item, r));
        }
        out
    }
    pub(super) fn row_rects(&self, rect: Box4) -> Vec<(usize, Item, Box4)> {
        self.row_rects_for(self.page, rect, self.scroll)
    }
    pub(super) fn rows_for(&self, page: usize, rect: Box4, scroll: f32) -> Vec<(usize, Item, Box4)> {
        let c = Self::content_for(self.kind, rect);
        self.row_rects_for(page, rect, scroll)
            .into_iter()
            .filter(|(_, _, r)| r.bottom() > c.y && r.y < c.bottom())
            .collect()
    }
    pub fn max_scroll(&self, rect: Box4) -> f32 {
        let c = Self::content_for(self.kind, rect);
        let rects = self.row_rects_for(self.page, rect, 0.0);
        let total_bottom = rects.last().map(|(_, _, r)| r.bottom() + 18.0).unwrap_or(c.y);
        (total_bottom - c.y - c.h).max(0.0)
    }
    pub fn rows(&self, rect: Box4) -> Vec<(usize, Item, Box4)> {
        self.rows_for(self.page, rect, self.scroll)
    }
    pub fn numeric(&self, item: Item) -> f64 {
        self.value(item.key).as_f64().unwrap_or(match item.key {
            "fontSize" | "transFontSize" | "brightAlpha" => 100.0,
            "innerGap" => 0.3,
            "romanFontScale" => 50.0,
            "fontWeight" => 800.0,
            "transFontWeight" => 500.0,
            "letterSpacing" => 0.005,
            "unplayedOriginalOpacity" | "translatedLyricsOpacity" => 60.0,
            "transCurrentAlpha" => 85.0,
            "bgLineScale" | "bgTransLineScale" => 70.0,
            "bgLineOpacity" => 40.0,
            "idleLineOpacity" => 20.0,
            _ => 0.0,
        })
    }
}
