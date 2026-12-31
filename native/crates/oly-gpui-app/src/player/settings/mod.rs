//! Live display drafts with isolated persistence and legacy profile keys.
use super::model::{Box4, Display};
use oly_core::config::{merge, ConfigStore};
use serde_json::{json, Value};
use std::sync::Arc;

mod paint;
mod schema;
#[cfg(test)]
mod tests;

mod controls;
mod layout;
mod modals;
pub use paint::*;
pub use schema::*;

fn new_text_field(initial: impl Into<String>) -> oly_ui::text_input::TextFieldState {
    oly_ui::text_input::TextFieldState::new(initial).with_max_chars(0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TooltipTarget {
    Row(&'static str),
    Option(&'static str, &'static str),
}

impl TooltipTarget {
    pub fn text(self) -> Option<&'static str> {
        match self {
            TooltipTarget::Row(key) => schema::item_tooltip(key),
            TooltipTarget::Option(key, opt) => schema::option_tooltip(key, opt),
        }
    }
}

pub struct Settings {
    pub kind: SettingsKind,
    pub profile: &'static str,
    pub display_mode_label: Option<&'static str>,
    pub editing_key: Option<&'static str>,
    pub editing_field: oly_ui::text_input::TextFieldState,
    pub config: Value,
    pub open: bool,
    pub page: usize,
    pub title: &'static str,
    pub scroll: f32,
    scroll_spring: oly_core::scroll::Spring,
    pub status: String,
    store: Option<Arc<ConfigStore>>,
    pending: Value,
    deadline: f64,
    switch_fracs: std::collections::HashMap<&'static str, f32>,
    switches_moving: bool,
    pub segmented_lenses: std::collections::HashMap<&'static str, super::chrome::SegmentedLens>,
    pub segmented_drag: Option<(&'static str, usize)>,
    pub tab_lens: super::chrome::SegmentedLens,
    pub open_choice: Option<usize>,
    pub choice_scroll: f32,
    choice_scroll_spring: oly_core::scroll::Spring,
    pub choice_hover: Option<usize>,
    pub switch_preview:Option<(&'static str,f32)>,
    pub active_player: String,
    pub viewport_h: f32,
    outgoing_page: Option<usize>,
    outgoing_scroll: f32,
    page_anim: f32,
    page_dir: i8,
    last_tick_ms: Option<f64>,
    pub modal: Option<SettingsModal>,
    pub reset_confirm_until_ms: Option<f64>,
    pub pending_action: Option<&'static str>,
    pub pending_apple_token: Option<String>,
    pub current_track_artist: String,
    pub alias_changed_artist: Option<String>,
    pub poll_selections: std::collections::HashMap<String, Vec<String>>,
    pub poll_submit_target: Option<String>,
    pub status_alpha: f32,
    status_at_ms: Option<f64>,
    last_status: String,
    pub source_drag: Option<usize>,
    pub source_drag_swell: f32,
    pub source_drag_y: f32,
    pub source_drag_grab_y: f32,
    pub source_row_offsets: std::collections::HashMap<&'static str, (f32, f32)>,
    pub has_local_lyrics: bool,
    pub display_count: usize,
    pub max_display_hz: Option<u32>,
    pub tooltip_target: Option<TooltipTarget>,
    pub tooltip_anchor: Option<Box4>,
    pub tooltip_enter_ms: f64,
    pub tooltip_cursor: (f32, f32),
    pub tooltip_progress: f32,
    pub tooltip_alpha: f32,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            kind: SettingsKind::Lyrics,
            profile: "cover",
            display_mode_label: None,
            editing_key: None,
            editing_field: new_text_field(""),
            config: oly_core::config::default_config(),
            open: false,
            page: 0,
            title: "歌词设置",
            scroll: 0.,
            scroll_spring: {
                let mut s = oly_core::scroll::Spring::new(0.0);
                s.update_params(oly_core::scroll::SpringParams::new(220.0, 26.0));
                s
            },
            status: String::new(),
            store: None,
            pending: json!({}),
            deadline: 0.,
            switch_fracs: std::collections::HashMap::new(),
            switches_moving: false,
            segmented_lenses: std::collections::HashMap::new(),
            segmented_drag: None,
            tab_lens: super::chrome::SegmentedLens::default(),
            open_choice: None,
            choice_scroll: 0.,
            choice_scroll_spring: {
                let mut s = oly_core::scroll::Spring::new(0.0);
                s.update_params(oly_core::scroll::SpringParams::new(220.0, 26.0));
                s
            },
            choice_hover:None,switch_preview:None,
            active_player: String::new(),
            viewport_h: 0.,
            outgoing_page: None,
            outgoing_scroll: 0.0,
            page_anim: 1.0,
            page_dir: 1,
            last_tick_ms: None,
            modal: None,
            reset_confirm_until_ms: None,
            pending_action: None,
            pending_apple_token: None,
            current_track_artist: String::new(),
            alias_changed_artist: None,
            poll_selections: std::collections::HashMap::new(),
            poll_submit_target: None,
            status_alpha: 0.0,
            status_at_ms: None,
            last_status: String::new(),
            source_drag: None,
            source_drag_swell: 0.0,
            source_drag_y: 0.0,
            source_drag_grab_y: 0.0,
            source_row_offsets: std::collections::HashMap::new(),
            has_local_lyrics: false,
            display_count: 1,
            max_display_hz: None,
            tooltip_target: None,
            tooltip_anchor: None,
            tooltip_enter_ms: 0.0,
            tooltip_cursor: (0.0, 0.0),
            tooltip_progress: 0.0,
            tooltip_alpha: 0.0,
        }
    }
}
impl Settings {
    pub fn set_kind(&mut self, kind: SettingsKind) {
        self.editing_key = None;
        self.editing_field.clear();
        self.kind = kind;
        self.title = match kind { SettingsKind::Application => "设置", SettingsKind::Lyrics => "歌词设置" };
        self.page = 0;
        self.set_scroll_immediate(0.0);
        self.outgoing_page = None;
        self.outgoing_scroll = 0.0;
        self.page_anim = 1.0;
        self.page_dir = 1;
        self.close_choice();
        self.switch_preview = None;
        self.segmented_drag = None;
        self.tab_lens = super::chrome::SegmentedLens::default();
    }
    pub fn set_scroll_immediate(&mut self, y: f32) {
        let y = y.max(0.0);
        self.scroll = y;
        self.scroll_spring.set_position(y as f64);
        self.scroll_spring.set_target_position(y as f64);
    }
    pub fn set_choice_scroll_immediate(&mut self, y: f32) {
        let y = y.max(0.0);
        self.choice_scroll = y;
        self.choice_scroll_spring.set_position(y as f64);
        self.choice_scroll_spring.set_target_position(y as f64);
    }
    pub fn wheel_scroll(&mut self, delta: f32, max_scroll: f32) {
        let next = ((self.scroll_spring.target() as f32) - delta).clamp(0.0, max_scroll.max(0.0));
        self.scroll_spring.set_target_position(next as f64);
    }
    pub fn wheel_choice_scroll(&mut self, delta: f32, max_scroll: f32) {
        let next = ((self.choice_scroll_spring.target() as f32) - delta).clamp(0.0, max_scroll.max(0.0));
        self.choice_scroll_spring.set_target_position(next as f64);
    }
    pub fn set_choice_scroll(&mut self, scroll: f32, max_scroll: f32) {
        let next = scroll.clamp(0.0, max_scroll.max(0.0));
        self.choice_scroll = next;
        self.choice_scroll_spring.set_position(next as f64);
    }
    pub fn clamp_scroll(&mut self, max_scroll: f32) {
        let max_s = max_scroll.max(0.0);
        let target = (self.scroll_spring.target() as f32).clamp(0.0, max_s);
        self.scroll_spring.set_target_position(target as f64);
        self.scroll = (self.scroll_spring.position() as f32).clamp(0.0, max_s);
    }
    pub fn set_page(&mut self, page: usize) {
        let page = page.min(self.pages().len().saturating_sub(1));
        if self.page == page {
            return;
        }
        self.close_choice();
        self.segmented_drag = None;
        self.outgoing_page = Some(self.page);
        self.outgoing_scroll = self.scroll;
        self.page_dir = if page > self.page { 1 } else { -1 };
        self.page_anim = 0.0;
        self.page = page;
        self.set_scroll_immediate(0.0);
    }
    pub fn set_page_immediate(&mut self, page: usize) {
        let page = page.min(self.pages().len().saturating_sub(1));
        if self.page == page {
            return;
        }
        self.close_choice();
        self.segmented_drag = None;
        self.outgoing_page = None;
        self.page_anim = 1.0;
        self.page = page;
        self.set_scroll_immediate(0.0);
    }
    /// Switches pages during a sidebar drag: keeps the smooth vertical scroll
    /// transition on normal drags, and skips double-page overlap during rapid scrubbing.
    pub fn set_page_drag(&mut self, page: usize) {
        if self.page_anim < 0.35 {
            self.set_page_immediate(page);
        } else {
            self.set_page(page);
        }
    }
    pub fn pages(&self) -> &'static [&'static str] {
        match self.kind { SettingsKind::Application => APPLICATION_PAGES, SettingsKind::Lyrics => PAGES }
    }
    pub fn items(&self) -> Vec<Item> { self.items_on(self.page) }
    fn items_on(&self, page: usize) -> Vec<Item> {
        let mut rows = match self.kind { SettingsKind::Application => application_items(page), SettingsKind::Lyrics => lyric_items(page) };
        if self.kind == SettingsKind::Application && page == 0 {
            if self.value("desktopRefraction").as_bool().unwrap_or(false) {
                if let Some(pos) = rows.iter().position(|item| item.key == "themeMode") {
                    rows.insert(
                        pos + 1,
                        segmented(
                            "ddaGlassStyle",
                            "主窗口玻璃质感",
                            &[
                                ("clear", "清透"),
                                ("frost", "柔雾"),
                                ("lens", "透镜"),
                                ("prism", "棱镜"),
                            ],
                        ),
                    );
                }
            } else if let Some(theme_item) = rows.iter_mut().find(|item| item.key == "themeMode") {
                theme_item.control = Control::Segmented(&[("light", "浅色"), ("dark", "深色")]);
            }
        }
        if self.kind == SettingsKind::Application && page == 1 {
            if self.value("beatFollow").as_bool().unwrap_or(true) {
                if let Some(pos) = rows.iter().position(|item| item.key == "beatFollow") {
                    let beat_rows = [
                        slider("beatFlashThreshold", "鼓点闪光阈值", 1.02, 1.60, 0.01),
                        slider("beatFlashStrength", "鼓点闪光强度", 0.00, 2.50, 0.05),
                        slider("beatWobbleThreshold", "色团律动阈值", 1.05, 1.80, 0.01),
                        slider("beatWobbleStrength", "色团律动强度", 0.00, 2.50, 0.05),
                        slider("posterBeatWobble", "封面鼓点微缩放", 0.00, 2.00, 0.05),
                    ];
                    rows.splice(pos + 1..pos + 1, beat_rows);
                }
            }
        }
        if self.kind == SettingsKind::Application && page == 5 && self.display_count > 1 {
            if let Some(pos) = rows.iter().position(|item| item.key == "window.closeAction") {
                static DISPLAY_OPTS: &[(&str, &str)] = &[
                    ("primary", "主显示器"),
                    ("display:0", "显示器 1"),
                    ("display:1", "显示器 2"),
                    ("display:2", "显示器 3"),
                ];
                let limit = (1 + self.display_count).min(DISPLAY_OPTS.len());
                rows.insert(
                    pos + 1,
                    choice("window.wallpaperDisplay", "壁纸显示屏幕", &DISPLAY_OPTS[..limit]),
                );
            }
        }
        if self.kind == SettingsKind::Application && page == 3 {
            let logged_in = oly_engine::apple_music::is_logged_in();
            let expired = oly_engine::apple_music::is_expired();
            let mut source_rows: Vec<Item> = self
                .source_order()
                .iter()
                .filter_map(|id| Self::source_item_for(id))
                .collect();
            if !logged_in {
                source_rows.push(action("action.appleMusicLogin", "Apple Music", "登录", false));
            } else if expired {
                source_rows.push(action("action.appleMusicLogin", "Apple Music 账号", "重登", false));
            } else {
                source_rows.push(action("action.appleMusicLogout", "Apple Music 账号", "退出", false));
            }
            rows.splice(0..0, source_rows);
            if let Some(pos) = rows.iter().position(|item| item.key == "lyrics.matchThreshold") {
                let mut insert_at = pos + 1;
                let has_custom_dir = self
                    .value("lyrics.customLyricsDir")
                    .as_str()
                    .is_some_and(|s| !s.trim().is_empty());
                rows.insert(
                    insert_at,
                    action(
                        "action.pickCustomLyricsDir",
                        "本地歌词扫描目录",
                        if has_custom_dir { "更改目录" } else { "选择目录" },
                        false,
                    ),
                );
                insert_at += 1;
                if self.has_local_lyrics {
                    rows.insert(
                        insert_at,
                        action("action.openCustomLyricsDir", "导入歌词保存路径", "打开目录", false),
                    );
                }
            }
            let aliases = self.artist_aliases();
            if !aliases.is_empty() {
                let insert_at = rows.len().saturating_sub(1);
                let alias_rows: Vec<Item> = (0..aliases.len())
                    .map(|idx| Item {
                        key: "lyrics.artistAliases",
                        label: "",
                        control: Control::AliasRow(idx),
                    })
                    .collect();
                rows.splice(insert_at..insert_at, alias_rows);
            }
        }
        if self.kind == SettingsKind::Application && page == 4 {
            if matches!(self.value("lyrics.translateEngine").as_str(), Some("ai" | "ai-first")) {
                static PROVIDERS: std::sync::LazyLock<Vec<(&'static str, &'static str)>> = std::sync::LazyLock::new(|| {
                    oly_contracts::config::AI_PRESETS.iter().map(|p| (p.provider, p.name)).collect()
                });
                let provider = self.value("lyrics.aiPreset").as_str().unwrap_or("deepseek").to_owned();
                let mut ai_rows = vec![
                    choice("lyrics.aiPreset", "AI 服务商", PROVIDERS.as_slice()),
                    choice("lyrics.aiModel", "AI 模型", ai_models_for(&provider)),
                    text("lyrics.aiBaseUrl", "API 地址", false),
                    text("lyrics.aiKey", "API 密钥", true),
                    toggle("lyrics.aiFallback", "AI 失败时回退至免费翻译"),
                ];
                rows.append(&mut ai_rows);
            }
        }
        if self.kind == SettingsKind::Application && page == 5 {
            let saved = self.saved_player_offsets();
            let mut insert_pos = rows
                .iter()
                .position(|item| item.key == "lyrics.lyricsCacheMB")
                .unwrap_or(rows.len());
            for (idx, _) in saved.iter().enumerate() {
                rows.insert(
                    insert_pos,
                    Item {
                        key: CUSTOM_PLAYER_OFFSET_KEY,
                        label: "",
                        control: Control::PlayerOffset(idx),
                    },
                );
                insert_pos += 1;
            }
            let bucket = self.active_player_bucket();
            if !bucket.is_empty()
                && bucket != "default"
                && !saved.iter().any(|b| b == &bucket)
            {
                rows.insert(
                    insert_pos,
                    slider(ACTIVE_PLAYER_OFFSET_KEY, "当前播放器同步偏移", -2000., 2000., 50.),
                );
            }
        }
        if self.kind == SettingsKind::Application && page == 6 {
            if !self.value("hdrOutput").as_bool().unwrap_or(false) {
                rows.retain(|item| item.key != "hdrPeakBoost");
            }
        }
        if self.kind == SettingsKind::Application && page == 6 {
            for (p_idx, poll) in crate::poll::global().active_polls().iter().enumerate() {
                rows.push(Item {
                    key: "poll.question",
                    label: "",
                    control: Control::PollQuestion(p_idx),
                });
                for idx in 0..poll.options.len() {
                    rows.push(Item {
                        key: "poll.option",
                        label: "",
                        control: Control::PollOption(p_idx, idx),
                    });
                }
                rows.push(Item {
                    key: "poll.submit",
                    label: "",
                    control: Control::PollSubmit(p_idx),
                });
            }
        }
        rows
    }
    pub fn voted_poll_options(&self, poll_id: &str) -> Option<Vec<String>> {
        let val = self
            .config
            .pointer("/poll/votedPolls")
            .and_then(Value::as_object)
            .and_then(|m| m.get(poll_id))?;
        match val {
            Value::String(s) if !s.trim().is_empty() => Some(vec![s.clone()]),
            Value::Array(arr) => {
                let list: Vec<String> = arr
                    .iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(str::to_string)
                    .collect();
                (!list.is_empty()).then_some(list)
            }
            _ => None,
        }
    }
    pub fn source_order(&self) -> Vec<String> {
        oly_engine::picker::SortPolicy::from_config(&self.config)
            .display_source_order_with(self.has_local_lyrics, oly_engine::apple_music::is_logged_in())
    }
    pub fn move_source_order(&mut self, from: usize, to: usize, now: f64) -> bool {
        let mut order = self.source_order();
        if from >= order.len() || to >= order.len() || from == to {
            return false;
        }
        let stride = 40.0_f32;
        if to < from {
            for idx in to..from {
                if let Some(item) = Self::source_item_for(&order[idx]) {
                    let entry = self.source_row_offsets.entry(item.key).or_insert((0.0, 0.0));
                    entry.0 -= stride;
                }
            }
        } else {
            for idx in (from + 1)..=to {
                if let Some(item) = Self::source_item_for(&order[idx]) {
                    let entry = self.source_row_offsets.entry(item.key).or_insert((0.0, 0.0));
                    entry.0 += stride;
                }
            }
        }
        let item = order.remove(from);
        order.insert(to, item);
        let val = Value::Array(order.into_iter().map(Value::String).collect());
        self.set("lyrics.sourceOrder", val, now, true);
        true
    }
    pub fn finish_source_drag(&mut self) {
        if let Some(idx) = self.source_drag.take() {
            if let Some(id) = self.source_order().get(idx).cloned() {
                if let Some(item) = Self::source_item_for(&id) {
                    if self.source_drag_y.abs() > 0.2 {
                        let entry = self.source_row_offsets.entry(item.key).or_insert((0.0, 0.0));
                        entry.0 += self.source_drag_y;
                    }
                }
            }
        }
        self.source_drag_y = 0.0;
        self.source_drag_grab_y = 0.0;
    }
    fn source_item_for(id: &str) -> Option<Item> {
        match id {
            "custom" => Some(toggle("lyrics.enabledSources.custom", "本地歌词")),
            "amlldb" => Some(toggle("lyrics.enabledSources.amlldb", "AMLL 歌词库")),
            "applemusic" => Some(toggle("lyrics.enabledSources.applemusic", "Apple Music")),
            "qq" => Some(toggle("lyrics.enabledSources.qq", "QQ 音乐")),
            "kugou" => Some(toggle("lyrics.enabledSources.kugou", "酷狗音乐")),
            "netease" => Some(toggle("lyrics.enabledSources.netease", "网易云音乐")),
            "lrclib" => Some(toggle("lyrics.enabledSources.lrclib", "LRCLIB")),
            _ => None,
        }
    }
    pub fn source_switch_track(row: Box4) -> Box4 {
        oly_ui::details::switch_track(row)
    }
    pub fn saved_player_offsets(&self) -> Vec<String> {
        let mut out: Vec<String> = self
            .config
            .pointer("/lyrics/playerSyncOffsets")
            .and_then(Value::as_object)
            .map(|obj| {
                obj.iter()
                    .filter(|(k, v)| {
                        k.as_str() != "default"
                            && v.as_f64()
                                .is_some_and(|n| k.as_str() != "apple" || n.abs() > 0.5)
                    })
                    .map(|(k, _)| k.clone())
                    .collect()
            })
            .unwrap_or_default();
        out.sort();
        out
    }
    pub fn remove_player_offset(&mut self, row_index: usize, now: f64) -> Option<String> {
        let item = self.items().get(row_index).copied()?;
        let Control::PlayerOffset(idx) = item.control else {
            return None;
        };
        let bucket = self.saved_player_offsets().get(idx).cloned()?;
        if let Some(obj) = self
            .config
            .get_mut("lyrics")
            .and_then(|l| l.get_mut("playerSyncOffsets"))
            .and_then(|v| v.as_object_mut())
        {
            obj.remove(&bucket);
        }
        let mut null_map = serde_json::Map::new();
        null_map.insert(bucket.clone(), Value::Null);
        let patch = nested_patch("lyrics.playerSyncOffsets", Value::Object(null_map));
        merge(&mut self.pending, patch);
        self.deadline = now + 120.0;
        if let Some(store) = self.store.as_ref() {
            let pending = std::mem::replace(&mut self.pending, json!({}));
            if let Err(err) = store.patch(pending) {
                log::warn!("settings player offset remove failed: {err}");
            }
        }
        let name = oly_core::mapping::player_display_name(&bucket);
        self.status = format!("已删除 {name} 同步偏移");
        Some(bucket)
    }
    pub fn active_player_bucket(&self) -> String {
        oly_core::mapping::player_offset_key(Some(&self.active_player))
    }
    fn resolve_key<'a>(&self, key: &'a str) -> std::borrow::Cow<'a, str> {
        if key == ACTIVE_PLAYER_OFFSET_KEY {
            std::borrow::Cow::Owned(format!(
                "lyrics.playerSyncOffsets.{}",
                self.active_player_bucket()
            ))
        } else {
            std::borrow::Cow::Borrowed(key)
        }
    }
    pub fn with_store(store: Arc<ConfigStore>) -> Self {
        let mut settings = Self::default();
        settings.config = store.get();
        settings.store = Some(store);
        settings
    }
    pub fn active_profile(&self) -> &'static str {
        if self.profile == "mini" {
            "mini"
        } else if self.config["display"]["showCover"]
            .as_bool()
            .unwrap_or(true)
        {
            "cover"
        } else {
            "nocover"
        }
    }
    pub fn effective(&self) -> Value {
        Display::effective_json_for(&self.config, Some(self.active_profile()))
    }
    pub fn pending(&self) -> bool {
        self.pending.as_object().is_some_and(|p| !p.is_empty())
    }
    pub fn animating(&self) -> bool {
        self.pending()
            || self.editing_key.is_some()
            || self.modal.is_some()
            || self.tab_lens.pending()
            || self.segmented_lenses.values().any(super::chrome::SegmentedLens::pending)
            || self.outgoing_page.is_some()
            || self.switches_moving
            || !self.scroll_spring.arrived()
            || !self.choice_scroll_spring.arrived()
            || self.source_drag.is_some()
            || self.source_drag_swell > 0.004
            || !self.source_row_offsets.is_empty()
            || (self.tooltip_target.is_some() && (self.tooltip_progress < 1.0 || self.tooltip_alpha < 0.99))
    }

    /// Updates the 1-second circular-progress hover tooltip state for technical settings.
    pub fn step_tooltip(
        &mut self,
        rect: Box4,
        cursor: Option<(f32, f32)>,
        now: f64,
        dt_ms: f64,
        mouse_down: bool,
    ) {
        let suppressed = self.open_choice.is_some()
            || self.modal.is_some()
            || self.segmented_drag.is_some()
            || self.source_drag.is_some()
            || mouse_down;
        let hit = if suppressed {
            None
        } else {
            cursor.and_then(|(mx, my)| {
                let c = Self::content_for(self.kind, rect);
                if !c.contains(mx, my) {
                    return None;
                }
                self.rows(rect).into_iter().find_map(|(_, item, row)| {
                    Self::tooltip_hit_for_row(item, row, mx, my)
                        .map(|(target, anchor)| (target, anchor, (mx, my)))
                })
            })
        };
        match hit {
            Some((target, anchor, pos)) => {
                self.tooltip_cursor = pos;
                self.tooltip_anchor = Some(anchor);
                if self.tooltip_target == Some(target) {
                    let elapsed = (now - self.tooltip_enter_ms).max(0.0);
                    const GRACE_MS: f64 = 500.0;
                    const TOTAL_MS: f64 = 1100.0;
                    if elapsed <= GRACE_MS {
                        self.tooltip_progress = 0.0;
                        self.tooltip_alpha = 0.0;
                    } else if elapsed < TOTAL_MS {
                        self.tooltip_progress =
                            ((elapsed - GRACE_MS) / (TOTAL_MS - GRACE_MS)).clamp(0.0, 1.0) as f32;
                        self.tooltip_alpha = 0.0;
                    } else {
                        self.tooltip_progress = 1.0;
                        let step = (dt_ms as f32 / 160.0).clamp(0.0, 1.0);
                        self.tooltip_alpha = (self.tooltip_alpha + step).min(1.0);
                    }
                } else {
                    self.tooltip_target = Some(target);
                    self.tooltip_enter_ms = now;
                    self.tooltip_progress = 0.0;
                    self.tooltip_alpha = 0.0;
                }
            }
            None => {
                self.tooltip_target = None;
                self.tooltip_anchor = None;
                self.tooltip_progress = 0.0;
                self.tooltip_alpha = 0.0;
            }
        }
    }
    pub fn value(&self, key: &str) -> Value {
        let resolved = self.resolve_key(key);
        let raw = match config_path(&resolved) {
            ConfigPath::Document(path) => path
                .split('.')
                .try_fold(&self.config, |value, segment| value.get(segment))
                .cloned()
                .unwrap_or(Value::Null),
            ConfigPath::Display(field) => self.config["display"].get(field).cloned().unwrap_or(Value::Null),
            ConfigPath::Profile(field) => {
                Display::effective_field_for(&self.config, Some(self.active_profile()), field)
            }
        };
        if raw.is_null() {
            if resolved == "bgTransLineScale" {
                return self.value("bgLineScale");
            }
            match resolved.as_ref() {
                "beatFollow" => return json!(true),
                "beatFlashThreshold" => return json!(1.08),
                "beatFlashStrength" => return json!(1.15),
                "beatWobbleThreshold" => return json!(1.1),
                "beatWobbleStrength" => return json!(1.20),
                "posterBeatWobble" => return json!(0.4),
                "coverLayout" => return json!("fusion"),
                "motionUltraHevc" => return json!(false),
                "desktopRefraction" => return json!(false),
                "ddaGlassStyle" => return json!("clear"),
                "autoHideWindowControls" => return json!(false),
                _ => {}
            }
        }
        if resolved == "themeMode" {
            let dda = self.config["display"]
                .get("desktopRefraction")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let cur = raw.as_str().unwrap_or("").trim();
            if cur.is_empty() || (!dda && cur.eq_ignore_ascii_case("glass")) {
                let sys = if oly_ui::win32_window::system_uses_light_theme() {
                    "light"
                } else {
                    "dark"
                };
                return json!(sys);
            }
        }
        if raw.is_null() && resolved.starts_with("lyrics.playerSyncOffsets.") {
            let bucket = resolved.trim_start_matches("lyrics.playerSyncOffsets.");
            if bucket != "apple" && bucket != "default" {
                let fallback = &self.config["lyrics"]["playerSyncOffsets"]["default"];
                if !fallback.is_null() {
                    return fallback.clone();
                }
            }
            return json!(0);
        }
        raw
    }
    pub fn set(&mut self, key: &str, value: Value, now: f64, settle: bool) {
        let resolved = self.resolve_key(key);
        let shape = self.active_profile();
        let mut patch = match config_path(&resolved) {
            ConfigPath::Document(path) => nested_patch(path, value),
            ConfigPath::Display(field) => json!({ "display": { field: value } }),
            ConfigPath::Profile(field) => json!({ "display": { "typeProfiles": { shape: { field: value } } } }),
        };
        if resolved == "lyrics.aiPreset" {
            if let Some(selection) = patch.pointer("/lyrics/aiPreset").and_then(Value::as_str).and_then(oly_contracts::config::select_ai_provider) {
                merge(&mut patch, json!({"lyrics": {"aiBaseUrl": selection.ai_base_url, "aiModel": selection.ai_model, "aiKey": selection.ai_key}}));
            }
        }
        #[cfg(windows)]
        match resolved.as_ref() {
            "window.ignoreBrowserSmtc" => {
                if let Some(b) = patch.pointer("/window/ignoreBrowserSmtc").and_then(Value::as_bool) {
                    oly_platform_win::smtc::winrt::set_ignore_browser_smtc(b);
                }
            }
            "window.updateProxyUrl" => {
                if let Some(u) = patch.pointer("/window/updateProxyUrl").and_then(Value::as_str) {
                    oly_platform_win::http::set_update_proxy(u);
                }
            }
            "window.autoStartMode" => {
                if let Some(mode) = patch.pointer("/window/autoStartMode").and_then(Value::as_str) {
                    sync_autostart_registry(mode);
                }
            }
            _ => {}
        }
        merge(&mut self.config, patch.clone());
        merge(&mut self.pending, patch);
        self.deadline = now + if settle { 120. } else { 0. };
    }
    pub fn close_choice(&mut self) {
        self.open_choice = None;
        self.set_choice_scroll_immediate(0.0);
        self.choice_hover=None;
    }
    pub fn custom_models_for(&self, provider: &str) -> Vec<String> {
        self.config
            .get("lyrics")
            .and_then(|l| l.get("aiCustomModels"))
            .and_then(|m| m.get(provider))
            .and_then(|v| v.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|v| v.as_str().map(str::trim).filter(|s| !s.is_empty()))
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default()
    }
    pub fn model_options_for(&self, provider: &str) -> Vec<(String, String, bool)> {
        let mut out: Vec<(String, String, bool)> = ai_models_for(provider)
            .iter()
            .map(|&(v, l)| (v.to_string(), l.to_string(), false))
            .collect();
        for m in self.custom_models_for(provider) {
            if !out.iter().any(|(v, _, _)| v == &m) {
                out.push((m.clone(), m, true));
            }
        }
        out.push(("__custom_add__".to_string(), "+ 自定义模型...".to_string(), false));
        out
    }
    pub fn max_fps_options(&self) -> Vec<(String, String, bool)> {
        crate::player::model::max_fps_options_for_display(self.max_display_hz)
            .into_iter()
            .map(|(k, l)| (k, l, false))
            .collect()
    }
    pub fn max_fps_selected_index(&self, opts: &[(String, String, bool)]) -> usize {
        let current = crate::player::model::parse_max_fps(Some(&self.value("maxFps")));
        let top = opts
            .first()
            .and_then(|(k, _, _)| k.parse::<u32>().ok())
            .unwrap_or(crate::player::model::DEFAULT_MAX_FPS);
        if current >= top {
            return 0;
        }
        opts.iter()
            .position(|(k, _, _)| k.parse::<u32>().ok() == Some(current))
            .unwrap_or(0)
    }
    pub fn max_fps_display_label(&self) -> String {
        let opts = self.max_fps_options();
        let current = crate::player::model::parse_max_fps(Some(&self.value("maxFps")));
        let top = opts
            .first()
            .and_then(|(k, _, _)| k.parse::<u32>().ok())
            .unwrap_or(crate::player::model::DEFAULT_MAX_FPS);
        if current >= top {
            opts.first()
                .map(|(_, l, _)| l.clone())
                .unwrap_or_else(|| format!("{top} FPS"))
        } else {
            opts.iter()
                .find(|(k, _, _)| k.parse::<u32>().ok() == Some(current))
                .map(|(_, l, _)| l.clone())
                .unwrap_or_else(|| format!("{current} FPS"))
        }
    }
    pub fn add_custom_model(&mut self, provider: &str, model: &str, now: f64) -> bool {
        let model = model.trim();
        if model.is_empty() {
            return false;
        }
        let mut list = self.custom_models_for(provider);
        if !ai_models_for(provider).iter().any(|&(v, _)| v == model)
            && !list.iter().any(|v| v == model)
        {
            list.push(model.to_string());
            let mut map = serde_json::Map::new();
            map.insert(provider.to_string(), json!(list));
            self.set("lyrics.aiCustomModels", Value::Object(map), now, false);
        }
        self.set("lyrics.aiModel", json!(model), now, false);
        self.status = format!("已添加模型 {model}");
        true
    }
    pub fn delete_custom_model_option(&mut self, opt_index: usize, now: f64) -> bool {
        let Some(row_idx) = self.open_choice else {
            return false;
        };
        let Some(item) = self.items().get(row_idx).copied() else {
            return false;
        };
        if item.key != "lyrics.aiModel" {
            return false;
        }
        let provider = self.value("lyrics.aiPreset").as_str().unwrap_or("deepseek").to_owned();
        let opts = self.model_options_for(&provider);
        let Some((key, _, is_custom)) = opts.get(opt_index).cloned() else {
            return false;
        };
        if !is_custom {
            return false;
        }
        let mut list = self.custom_models_for(&provider);
        list.retain(|m| m != &key);
        let mut map = serde_json::Map::new();
        map.insert(provider.clone(), json!(list));
        self.set("lyrics.aiCustomModels", Value::Object(map), now, false);
        if self.value("lyrics.aiModel").as_str() == Some(key.as_str()) {
            let fallback = oly_contracts::config::AI_PRESETS
                .iter()
                .find(|p| p.provider == provider)
                .map(|p| p.default_model)
                .unwrap_or("deepseek-flash");
            self.set("lyrics.aiModel", json!(fallback), now, false);
        }
        self.status = format!("已删除自定义模型 {key}");
        true
    }
    pub fn artist_aliases(&self) -> Vec<(String, String)> {
        let mut out: Vec<(String, String)> = self
            .config
            .get("lyrics")
            .and_then(|l| l.get("artistAliases"))
            .and_then(|v| v.as_object())
            .map(|obj| {
                obj.iter()
                    .filter_map(|(k, v)| {
                        let key = k.trim();
                        let val = v.as_str().unwrap_or("").trim();
                        if !key.is_empty() && !val.is_empty() {
                            Some((key.to_string(), val.to_string()))
                        } else {
                            None
                        }
                    })
                    .collect()
            })
            .unwrap_or_default();
        out.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
        out
    }
    pub fn add_artist_alias(&mut self, from: &str, to: &str, now: f64) -> bool {
        let from = from.trim();
        let to = to.trim();
        if from.is_empty() || to.is_empty() {
            return false;
        }
        let mut obj = self
            .config
            .get("lyrics")
            .and_then(|l| l.get("artistAliases"))
            .and_then(|v| v.as_object())
            .cloned()
            .unwrap_or_default();
        obj.retain(|k, _| !k.trim().eq_ignore_ascii_case(from));
        obj.insert(from.to_string(), json!(to));
        self.set_exact("lyrics.artistAliases", Value::Object(obj), now);
        self.alias_changed_artist = Some(from.to_string());
        self.status = format!("已添加映射：{from} → {to}");
        true
    }
    pub fn remove_artist_alias(&mut self, from: &str, now: f64) -> bool {
        let Some(obj) = self
            .config
            .get_mut("lyrics")
            .and_then(|l| l.get_mut("artistAliases"))
            .and_then(|v| v.as_object_mut())
        else {
            return false;
        };
        let keys_to_remove: Vec<String> = obj
            .keys()
            .filter(|k| k.trim() == from.trim())
            .cloned()
            .collect();
        if keys_to_remove.is_empty() {
            return false;
        }
        let mut null_map = serde_json::Map::new();
        for k in &keys_to_remove {
            obj.remove(k);
            null_map.insert(k.clone(), Value::Null);
        }
        let patch = nested_patch("lyrics.artistAliases", Value::Object(null_map));
        merge(&mut self.pending, patch);
        self.deadline = now + 120.0;
        if let Some(store) = self.store.as_ref() {
            let pending = std::mem::replace(&mut self.pending, json!({}));
            if let Err(err) = store.patch(pending) {
                log::warn!("settings alias remove failed: {err}");
            }
        }
        self.alias_changed_artist = Some(from.to_string());
        self.status = format!("已移除映射：{from}");
        true
    }
    fn set_exact(&mut self, key: &str, value: Value, now: f64) {
        let patch = nested_patch(key, value);
        merge(&mut self.config, patch.clone());
        merge(&mut self.pending, patch);
        self.deadline = now + 120.0;
        if let Some(store) = self.store.as_ref() {
            let pending = std::mem::replace(&mut self.pending, json!({}));
            if let Err(err) = store.patch(pending) {
                log::warn!("settings exact save failed: {err}");
            }
        }
    }
}

impl Drop for Settings {
    fn drop(&mut self) {
        if self.pending() {
            if let Some(store) = &self.store {
                if let Err(error) = store.patch(self.pending.clone()) {
                    log::warn!("display draft save on close: {error}");
                }
            }
        }
    }
}

#[cfg(windows)]
fn sync_autostart_registry(mode: &str) {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const RUN_KEY: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
    const APP_NAME: &str = "OverLyrics";
    let mode = mode.trim();
    let result = if mode.is_empty() || mode == "off" {
        std::process::Command::new("reg")
            .args(["delete", RUN_KEY, "/v", APP_NAME, "/f"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
    } else if let Ok(exe) = std::env::current_exe() {
        let valid = matches!(
            mode,
            "window" | "mini" | "album" | "wallpaper" | "tray" | "desktop"
        );
        if !valid {
            return;
        }
        let cmd_val = format!("\"{}\" --start-mode={mode}", exe.display());
        std::process::Command::new("reg")
            .args(["add", RUN_KEY, "/v", APP_NAME, "/t", "REG_SZ", "/d", &cmd_val, "/f"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
    } else {
        return;
    };
    if let Err(err) = result {
        log::warn!("autostart registry update failed: {err}");
    }
}
