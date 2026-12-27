//! Settings panel, sidebar, tab bar, content viewport, and row hit geometry.

use super::*;

impl Settings {
    pub fn sidebar_width_for(kind: SettingsKind, r: Box4) -> f32 {
        match kind {
            SettingsKind::Lyrics => 0.0,
            SettingsKind::Application => (r.w * 0.24).clamp(96.0, 126.0),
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
                    let pw = 632.0_f32.min((w - 24.0).max(320.0)).min(w);
                    let ph = 496.0_f32.min((h - 24.0).max(280.0)).min(h);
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
                    r.x + 14.0,
                    r.y + 52.0 + i as f32 * 38.0,
                    (sw - 24.0).max(40.0),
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
        if item.control.slider_bounds().is_some() {
            56.0
        } else if matches!(item.control, Control::Segmented(_)) {
            50.0
        } else if matches!(item.control, Control::PollQuestion) {
            52.0
        } else if matches!(item.control, Control::PollOption(_)) {
            40.0
        } else if matches!(item.control, Control::PollSubmit) {
            46.0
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
            "lyrics.playerSyncOffsets.apple" => Some("存储与重置"),
            "desktopRefraction" => Some("实验性功能"),
            "poll.question" => Some("社区投票"),
            "about.author" => Some("关于 OverLyrics"),
            "action.privacyPolicy" => Some("法律与隐私"),
            _ => None,
        }
    }
    pub(super) fn row_rects_for(&self, page: usize, rect: Box4, scroll: f32) -> Vec<(usize, Item, Box4)> {
        let c = self.content_box(rect);
        let mut y = c.y - scroll;
        let items = self.items_on(page);
        let mut out = Vec::with_capacity(items.len());
        let mut has_sources_header = false;
        let mut has_sync_header = false;
        let mut has_alias_header = false;
        for (i, item) in items.into_iter().enumerate() {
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
                    Some("存储与重置")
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
            } else {
                Self::section_label(item.key)
            };
            if header.is_some() {
                if i > 0 {
                    y += 16.0;
                }
                y += 24.0;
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
        let c = self.content_box(rect);
        self.row_rects_for(page, rect, scroll)
            .into_iter()
            .filter(|(_, _, r)| r.bottom() > c.y && r.y < c.bottom())
            .collect()
    }
    pub fn max_scroll(&self, rect: Box4) -> f32 {
        let c = self.content_box(rect);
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
