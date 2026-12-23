//! Input actions, settings mutations, lyric sync/import, and media session helpers.

mod keyboard;
mod pointer;

use super::*;

impl PlayerView {
    /// The picker's version list: every fixture beside the loaded one, so
    /// "choose a version" really swaps documents instead of faking a choice.
    pub(super) fn execute_settings_action(&mut self, action: &str) -> (String, Option<serde_json::Value>) {
        if action == "action.openWebsite" {
            let url = crate::updater::WEBSITE_URL;
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                let _ = std::process::Command::new("cmd")
                    .args(["/C", "start", "", url])
                    .creation_flags(0x0800_0000)
                    .spawn();
            }
            return ("已在浏览器中打开官方网站".into(), None);
        }
        if action == "action.checkUpdate" {
            let mgr = crate::updater::global();
            return match mgr.state() {
                crate::updater::UpdateState::Available(info) => {
                    if mgr.start_install(info) {
                        ("正在下载新版本…".into(), None)
                    } else {
                        ("正在处理更新，请稍候…".into(), None)
                    }
                }
                crate::updater::UpdateState::Checking
                | crate::updater::UpdateState::Downloading { .. }
                | crate::updater::UpdateState::ReadyToRestart { .. } => {
                    ("正在处理更新，请稍候…".into(), None)
                }
                _ => {
                    if mgr.start_check(false) {
                        ("正在检查更新…".into(), None)
                    } else {
                        ("正在处理更新，请稍候…".into(), None)
                    }
                }
            };
        }
        if action == "action.openRepo" {
            let url = "https://github.com/steedsha/OverLyrics";
            #[cfg(windows)]
            {
                use std::os::windows::process::CommandExt;
                let _ = std::process::Command::new("cmd")
                    .args(["/C", "start", "", url])
                    .creation_flags(0x0800_0000)
                    .spawn();
            }
            return ("已在浏览器中打开开源仓库".into(), None);
        }
        if action == "action.submitPollVote" {
            let Some(poll) = crate::poll::global().active_poll() else {
                return ("当前没有进行中的投票".into(), None);
            };
            if self.settings.voted_poll_option(&poll.id).is_some()
                || matches!(
                    crate::poll::global().submit_state(),
                    crate::poll::PollSubmitState::Voted
                )
            {
                return ("你已经投过票了".into(), None);
            }
            let Some(option_id) = self
                .settings
                .poll_selected_option
                .as_ref()
                .filter(|(pid, oid)| pid == &poll.id && poll.options.iter().any(|o| &o.id == oid))
                .map(|(_, oid)| oid.clone())
            else {
                return ("请先选择一个选项".into(), None);
            };
            let voter_id = match self
                .settings
                .config
                .pointer("/poll/voterId")
                .and_then(serde_json::Value::as_str)
                .filter(|s| !s.trim().is_empty())
            {
                Some(existing) => existing.to_string(),
                None => {
                    let id = crate::poll::generate_voter_id();
                    let patch = serde_json::json!({ "poll": { "voterId": id } });
                    if let Some(live) = self.live.as_ref() {
                        let _ = live.config.patch(patch.clone());
                    }
                    oly_core::config::merge(&mut self.settings.config, patch);
                    self.children.sync_settings_child_config = true;
                    id
                }
            };
            return if crate::poll::global().submit_vote(poll, option_id, voter_id) {
                ("正在提交投票…".into(), None)
            } else {
                ("投票提交中，请稍候…".into(), None)
            };
        }
        if action == "action.toggleWallpaperMode" {
            if self.wp.active {
                self.wp.pending_exit = true;
                return ("正在退出桌面壁纸模式…".into(), None);
            } else {
                self.wp.pending_enter = true;
                return ("正在进入桌面壁纸模式…".into(), None);
            }
        }
        if action == "action.appleMusicLogin" {
            if self.pending_apple_login_rx.is_some() {
                return ("Apple Music 登录正在进行中…".into(), None);
            }
            let (tx, rx) = std::sync::mpsc::channel();
            self.pending_apple_login_rx = Some(rx);
            std::thread::Builder::new()
                .name("oly-apple-auth".into())
                .spawn(move || {
                    let web_rx = oly_platform_win::apple_webview::start_apple_music_login();
                    let res = match web_rx.recv() {
                        Ok(Ok(token)) => {
                            let http = oly_platform_win::http::NativeHttp;
                            match oly_engine::apple_music::verify_token(&http, &token) {
                                Ok(storefront) => {
                                    let creds = oly_platform_win::apple_auth::AppleMusicCredentials {
                                        media_user_token: token.clone(),
                                        storefront: storefront.clone(),
                                    };
                                    match oly_platform_win::apple_auth::save_credentials(&creds) {
                                        Ok(()) => Ok((token, storefront)),
                                        Err(e) => Err(e),
                                    }
                                }
                                Err(e) => Err(e),
                            }
                        }
                        Ok(Err(e)) => Err(e),
                        Err(_) => Err("登录窗口异常关闭".into()),
                    };
                    let _ = tx.send(res);
                })
                .ok();
            return ("正在打开 Apple Music 登录窗口…（右键此行可手动粘贴 Token）".into(), None);
        }
        if action == "action.appleMusicLogout" {
            let _ = oly_platform_win::apple_auth::clear_credentials();
            oly_platform_win::apple_webview::clear_webview_session();
            oly_engine::apple_music::set_auth(None);
            let cur_order: Vec<String> = self
                .settings
                .config
                .pointer("/lyrics/sourceOrder")
                .and_then(|v| v.as_array())
                .map(|arr| {
                    arr.iter()
                        .filter_map(|v| v.as_str().map(str::to_string))
                        .collect()
                })
                .unwrap_or_default();
            let next_order = oly_engine::picker::SortPolicy::remove_apple_music_from_order(&cur_order);
            self.change_setting(
                "lyrics.sourceOrder",
                serde_json::Value::Array(next_order.into_iter().map(serde_json::Value::String).collect()),
            );
            if let Some(live) = self.live.as_ref() {
                live.search.clear_cache();
            }
            return ("已退出 Apple Music 登录".into(), Some(self.settings.config.clone()));
        }
        let Some(live) = self.live.as_ref() else {
            return (String::new(), None);
        };
        match action {
            "action.pickCustomLyricsDir" => {
                if self.pending_folder_rx.is_none() {
                    let (tx, rx) = std::sync::mpsc::channel();
                    self.pending_folder_rx = Some(rx);
                    std::thread::Builder::new()
                        .name("lyric-folder-dialog".into())
                        .spawn(move || {
                            let _ = tx.send(oly_platform_win::file_dialog::pick_lyrics_folder());
                        })
                        .ok();
                }
                ("正在打开目录选择器…".into(), None)
            }
            "action.clearCustomLyricsDir" => {
                if let Some(live) = self.live.as_ref() {
                    live.local_folder.set_dir(None);
                }
                self.change_setting(oly_core::config::keys::LYRICS_CUSTOM_DIR, serde_json::json!(""));
                ("已清除本地歌词扫描目录".into(), None)
            }
            "action.openCustomLyricsDir" => {
                let dir = live.custom_lyrics.root_dir().to_path_buf();
                let _ = std::fs::create_dir_all(&dir);
                #[cfg(windows)]
                {
                    let _ = std::process::Command::new("explorer.exe").arg(&dir).spawn();
                }
                ("已打开导入歌词保存目录".into(), None)
            }
            "action.clearLyricsCache" => {
                let n = live.clear_lyrics_cache();
                (format!("已清理 {n} 项歌词缓存"), None)
            }
            "action.clearCoverCache" => {
                let n = live.clear_cover_cache();
                (format!("已清理 {n} 项封面缓存"), None)
            }
            "action.resetTrackOffsets" => {
                let cleared = if self.sync.has_worker() {
                    self.sync.clear_all().is_ok()
                } else {
                    let _ = self.sync.clear_all();
                    live.reset_track_offsets().is_ok()
                };
                if cleared {
                    self.update_sync();
                    ("已重置全部单曲偏移".into(), None)
                } else {
                    (String::new(), None)
                }
            }
            "action.clearSourceMemory" => {
                let n = live.clear_source_memory();
                live.search.clear_cache();
                let current_track = live.track.clone();
                let generation = live.model.generation();
                if let Some(track) = current_track {
                    live.search.forget_track_cache_ref(&track);
                    live.search.request(generation, track, None);
                }
                self.auto_pick_persisted = false;
                self.doc_auto_picked = false;
                if let Some(live) = self.live.as_mut() {
                    if live.track.is_some() {
                        live.status = "正在按词源优先级重新选词…".into();
                    }
                }
                let msg = if n > 0 {
                    format!("已清除 {n} 条手动选词记录")
                } else {
                    "已清除手动选词记录".into()
                };
                (msg, None)
            }
            "action.resetLyricsSize" => {
                let (dw, dh) = (
                    crate::player::transition::MINI_WIDTH,
                    crate::player::transition::LYRICS_HEIGHT,
                );
                self.geometry_memory.lyrics_size = None;
                self.pending_lyrics_size_save = None;
                self.pending_lyrics_size_reset = true;
                let patch = serde_json::json!({
                    "window": { "lyricsWidth": dw as i32, "lyricsHeight": dh as i32 }
                });
                let _ = live.config.patch(patch.clone());
                oly_core::config::merge(&mut self.settings.config, patch);
                self.children.sync_settings_child_config = true;
                ("已恢复默认歌词窗口尺寸".into(), None)
            }
            "action.resetDefaults" => {
                if let Ok(fresh) = live.reset_all_settings() {
                    self.settings.config = fresh.clone();
                    self.pending_desktop_cfg_save = None;
                    self.pending_lyrics_size_save = None;
                    self.geometry_memory.lyrics_size = None;
                    self.pending_lyrics_size_reset = true;
                    self.children.desktop_bridge.set_cfg(
                        crate::player::desktop_lyrics::DesktopLyricsConfig::from_config(&fresh),
                    );
                    self.sync_profile_display();
                    self.update_sync();
                    ("已恢复默认设置".into(), Some(fresh))
                } else {
                    (String::new(), None)
                }
            }
            _ => (String::new(), None),
        }
    }

    pub(super) fn notify_artist_alias_changed(&mut self, changed_artist: &str) {
        if let Some(live) = self.live.as_mut() {
            live.search.clear_cache();
            if let Some(track) = live.track.clone() {
                let cur_artist = oly_engine::strings::primary_artist(&track);
                if cur_artist.trim().eq_ignore_ascii_case(changed_artist.trim()) {
                    live.search.request(live.model.generation(), track, None);
                    live.status = "正在重新搜索歌词…".into();
                }
            }
        }
    }

    pub(super) fn has_multiple_media_sessions(&self) -> bool {
        self.live.as_ref().is_some_and(|l| l.media_sessions.len() > 1)
    }

    pub(super) fn friendly_media_name(app: &str) -> String {
        let low = app.to_ascii_lowercase();
        if low.contains("applemusic") {
            "Apple Music".into()
        } else if low.contains("spotify") {
            "Spotify".into()
        } else if low.contains("qqmusic") {
            "QQ 音乐".into()
        } else if low.contains("cloudmusic") {
            "网易云音乐".into()
        } else if low.contains("kugou") {
            "酷狗音乐".into()
        } else if low.contains("msedge") {
            "Microsoft Edge".into()
        } else if low.contains("chrome") {
            "Google Chrome".into()
        } else if low.contains("foobar2000") {
            "foobar2000".into()
        } else if low.contains("potplayer") {
            "PotPlayer".into()
        } else {
            let trimmed = app.split('!').next().unwrap_or(app);
            trimmed
                .strip_suffix(".exe")
                .or_else(|| trimmed.strip_suffix(".EXE"))
                .unwrap_or(trimmed)
                .to_string()
        }
    }

    pub(super) fn candidates(&self) -> Vec<PickerEntry> {
        self.candidates_for(self.picker_kind)
    }

    pub(super) fn candidates_for(&self, kind: PickerKind) -> Vec<PickerEntry> {
        if kind == PickerKind::Media {
            let mut out = Vec::new();
            if let Some(live) = self.live.as_ref() {
                let pinned = live.pinned_media_app.as_deref();
                out.push(PickerEntry {
                    title: "自动跟随".into(),
                    subtitle: "自动选择正在播放的媒体".into(),
                    match_badge: String::new(),
                    timing_badge: None,
                    has_translation: false,
                    language_mismatch: false,
                    smart_translation: false,
                    smart_translation_key: String::new(),
                    path: PathBuf::new(),
                    source: "media-auto".into(),
                    id: String::new(),
                    candidate_index: 0,
                    selected: pinned.is_none(),
                });
                for s in &live.media_sessions {
                    let status_label = if s.status == 4 { "播放中" } else { "已暂停" };
                    let sub = if s.title.trim().is_empty() {
                        s.app.clone()
                    } else {
                        s.title.clone()
                    };
                    out.push(PickerEntry {
                        title: Self::friendly_media_name(&s.app),
                        subtitle: sub,
                        match_badge: String::new(),
                        timing_badge: Some(status_label),
                        has_translation: false,
                        language_mismatch: false,
                        smart_translation: false,
                        smart_translation_key: String::new(),
                        path: PathBuf::new(),
                        source: "media-pin".into(),
                        id: s.app.clone(),
                        candidate_index: 0,
                        selected: pinned == Some(s.app.as_str()),
                    });
                }
            }
            return out;
        }
        let qa_pool=if self.cfg.scenario.as_deref()==Some("settings-split"){
            use oly_engine::types::{Candidate,Verified};
            let c=|source:&str,id:&str,percent:Option<f64>,word:bool,trans:bool|Candidate{source:source.into(),id:id.into(),title:"Hard Times".into(),artist:Some("Paramore".into()),percent,duration_sec:Some(182.),verified:Some(Verified{word:Some(word),trans:Some(trans),timeline:Some(true),lines:Some(58),..Default::default()}),..Default::default()};
            Some(vec![c("amlldb","qa-amll",Some(98.4),true,true),c("kugou","qa-line",Some(70.),false,false),c("qq","qa-below",Some(69.9),true,true),c("lrclib","qa-unknown",None,false,false)])
        }else{None};
        if let Some(pool)=self.live.as_ref().map(|live|live.candidates.as_slice()).or(qa_pool.as_deref()) {
            let identity=if qa_pool.is_some(){Some(("amlldb","qa-amll"))}else{self.doc_identity.as_ref().map(|(s,i)|(s.as_str(),i.as_str()))};
            let track_key=self.live.as_ref().and_then(|live|live.model.packet.as_ref()).map(|p|p.track_key()).unwrap_or_else(||if qa_pool.is_some(){"qa-track".into()}else{String::new()});
            let mut out = Vec::new();
            let custom_enabled = self
                .settings
                .config
                .pointer("/lyrics/enabledSources/custom")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            let mut custom_rows = Vec::new();
            if custom_enabled {
                if let Some(live) = self.live.as_ref() {
                    for entry in live.custom_lyrics.entries_for(&track_key) {
                        let selected = identity.is_some_and(|(s, id)| s == "custom" && id == entry.id);
                        custom_rows.push(PickerEntry {
                            title: format!("{} · 本地导入", entry.file_name),
                            subtitle: format!("{} · {} 行（右键删除）", entry.ext.to_uppercase(), entry.line_count),
                            match_badge: String::new(),
                            timing_badge: entry.word_timed.then_some("逐字"),
                            has_translation: entry.has_translation,
                            language_mismatch: false,
                            smart_translation: false,
                            smart_translation_key: String::new(),
                            path: PathBuf::new(),
                            source: "custom".into(),
                            id: entry.id.clone(),
                            candidate_index: 0,
                            selected,
                        });
                    }
                    if let Some(track) = live.track.as_ref() {
                        let threshold = self
                            .settings
                            .config
                            .pointer("/lyrics/matchThreshold")
                            .and_then(|v| v.as_f64())
                            .unwrap_or(70.0);
                        for m in live.local_folder.matches_for(track, threshold) {
                            let selected = identity.is_some_and(|(s, id)| s == "custom" && id == m.id);
                            custom_rows.push(PickerEntry {
                                title: format!("{} · 本地目录", m.file_name),
                                subtitle: format!("{} · {} 行", m.ext.to_uppercase(), m.line_count),
                                match_badge: format!("{}%", m.percent.round() as i32),
                                timing_badge: m.word_timed.then_some("逐字"),
                                has_translation: m.has_translation,
                                language_mismatch: false,
                                smart_translation: false,
                                smart_translation_key: String::new(),
                                path: m.path,
                                source: "custom".into(),
                                id: m.id,
                                candidate_index: 0,
                                selected,
                            });
                        }
                    }
                }
            }
            let playing_title = self.live.as_ref().and_then(|l| l.track.as_ref()).map(|t| t.title.as_str());
            let online_rows: Vec<PickerEntry> = crate::player::versions::version_rows_for_track(pool,&self.settings.config,identity,playing_title).into_iter().map(|r|{
                let smart_translation_key=if track_key.is_empty(){String::new()}else{oly_contracts::config::candidate_translation_key(&track_key,&r.source,&r.id)};
                let smart_translation=!smart_translation_key.is_empty() && crate::player::translation::translation_enabled(&self.settings.config,&smart_translation_key);
                let match_badge = r.detail.strip_prefix("匹配 ").unwrap_or(&r.detail).to_owned();
                PickerEntry{title:r.title,subtitle:r.subtitle,match_badge,timing_badge:r.timing_badge,has_translation:r.has_translation,language_mismatch:r.language_mismatch,smart_translation,smart_translation_key,path:PathBuf::new(),source:r.source,id:r.id,candidate_index:r.candidate_index,selected:r.selected}}).collect();
            if custom_rows.is_empty() {
                out = online_rows;
            } else {
                let order = oly_engine::picker::SortPolicy::from_config(&self.settings.config)
                    .display_source_order(true);
                let custom_rank = order.iter().position(|s| s == "custom").unwrap_or(0);
                let mut inserted = false;
                for row in online_rows {
                    let row_rank = order.iter().position(|s| s == &row.source).unwrap_or(order.len());
                    if !inserted && custom_rank <= row_rank {
                        out.append(&mut custom_rows);
                        inserted = true;
                    }
                    out.push(row);
                }
                if !inserted {
                    out.append(&mut custom_rows);
                }
            }
            return out;
        }
        let Some(path)=self.cfg.fixture.as_ref() else{return Vec::new();};
        let Some(dir)=(if path.is_dir(){Some(path.as_path())}else{path.parent()}) else{return Vec::new();};
        let mut out=Vec::new();
        if let Ok(entries)=std::fs::read_dir(dir){for entry in entries.flatten(){
            let p=entry.path();if p.extension().and_then(|v|v.to_str())!=Some("json"){continue;}
            let name=p.file_stem().and_then(|v|v.to_str()).unwrap_or("?").to_string();
            out.push(PickerEntry{title:name,subtitle:"本地回放样例".into(),match_badge:String::new(),timing_badge:None,has_translation:true,language_mismatch:false,smart_translation:false,smart_translation_key:String::new(),selected:p==*path,path:p,source:"fixture".into(),id:String::new(),candidate_index:0});
        }}
        out.sort_by(|a,b|a.title.cmp(&b.title));out
    }

    /// Whether the picker is showing. The more panel hosts the entry that opens
    /// it, so both live under the same anchor.
    pub(super) fn more_open_sub(&self) -> bool {
        self.picker_open
    }

    pub(super) fn manual_search_input_active(&self) -> bool {
        self.picker_open
            && self.picker_kind == PickerKind::Lyrics
            && self.manual_search_open
            && self.manual_search_focused
    }

    pub(super) fn manual_search_entries(&self) -> Vec<PickerEntry> {
        let identity = self
            .doc_identity
            .as_ref()
            .map(|(s, i)| (s.as_str(), i.as_str()));
        crate::player::versions::raw_search_rows(&self.manual_search_candidates, identity)
            .into_iter()
            .map(|r| PickerEntry {
                title: r.title,
                subtitle: r.subtitle,
                match_badge: r.detail,
                timing_badge: r.timing_badge,
                has_translation: r.has_translation,
                language_mismatch: r.language_mismatch,
                smart_translation: false,
                smart_translation_key: String::new(),
                path: PathBuf::new(),
                source: r.source,
                id: r.id,
                candidate_index: r.candidate_index,
                selected: r.selected,
            })
            .collect()
    }

    pub(super) fn lyrics_menu_summary(&self) -> String {
        let timing = if self.rows.iter().any(|r| r.word_timed) {
            Some("逐字")
        } else if !self.rows.is_empty() {
            Some("逐行")
        } else {
            None
        };
        crate::player::versions::format_lyrics_summary(&self.doc_provider, timing)
    }

    pub(super) fn manual_search_prefill_query(&self) -> String {
        self.live
            .as_ref()
            .and_then(|l| l.track.as_ref())
            .map(|t| {
                let raw_a = t.artist.as_deref().unwrap_or("");
                let (clean_a, _) = oly_engine::motion_cover::split_smtc_artist_album(raw_a, "");
                [t.title.trim(), clean_a.trim()]
                    .into_iter()
                    .filter(|s| !s.is_empty())
                    .collect::<Vec<_>>()
                    .join(" ")
            })
            .or_else(|| {
                self.doc.as_ref().map(|d| {
                    [d.title.trim(), d.artist.trim()]
                        .into_iter()
                        .filter(|s| !s.is_empty())
                        .collect::<Vec<_>>()
                        .join(" ")
                })
            })
            .unwrap_or_default()
    }

    pub(super) fn open_manual_search_page(&mut self) {
        let prefill = self.manual_search_prefill_query();
        self.manual_search_open = true;
        self.manual_search_field = oly_ui::text_input::TextFieldState::new(prefill);
        self.manual_search_prefill_untouched = !self.manual_search_field.is_empty();
        self.manual_search_focused = false;
        self.manual_search_searching = false;
        self.manual_search_submitted = false;
        self.manual_search_candidates.clear();
        self.manual_search_scroll_spring.set_position(0.0);
        self.manual_search_scroll_spring.set_target_position(0.0);
    }

    pub(super) fn close_manual_search_page(&mut self) {
        self.manual_search_open = false;
        self.manual_search_focused = false;
        self.manual_search_searching = false;
        self.manual_search_prefill_untouched = false;
    }

    pub(super) fn submit_manual_search_query(&mut self, raw_query: String) {
        let query = raw_query.trim().to_string();
        if query.is_empty() {
            self.show_toast("请输入搜索关键词");
            return;
        }
        let Some(live) = self.live.as_mut() else {
            self.show_toast("当前无播放会话");
            return;
        };
        let Some(real_track) = live.track.clone() else {
            self.show_toast("当前未在播放");
            return;
        };
        self.manual_search_submitted = true;
        self.manual_search_searching = true;
        self.manual_search_candidates.clear();
        self.manual_search_scroll_spring.set_position(0.0);
        self.manual_search_scroll_spring.set_target_position(0.0);
        self.children.desktop_candidates_next_ms = 0.0;
        live.search
            .request_raw_search(live.model.generation(), real_track, query);
    }

    pub(super) fn submit_manual_search(&mut self) {
        let query = self.manual_search_field.text.clone();
        self.submit_manual_search_query(query);
    }

    pub(super) fn pick_manual_search_candidate_at(&mut self, i: usize) {
        let Some(candidate) = self.manual_search_candidates.get(i).cloned() else {
            return;
        };
        let Some(live) = self.live.as_mut() else {
            return;
        };
        if let Some(real_track) = live.track.clone() {
            live.search
                .request(live.model.generation(), real_track, Some(candidate));
            live.status = "正在加载歌词…".into();
            self.close_manual_search_page();
            self.picker_open = false;
            self.picker_locked = false;
            self.show_toast("正在切换歌词");
        }
    }

    pub(super) fn player_base_offset_ms(&self) -> f64 {
        if self.source != Source::Live {
            return 0.0;
        }
        let app = self
            .live
            .as_ref()
            .and_then(|l| l.model.packet.as_ref())
            .filter(|p| !p.idle)
            .map(|p| p.app.as_str());
        let bucket = oly_core::mapping::player_offset_key(app);
        let offsets = &self.settings.config["lyrics"]["playerSyncOffsets"];
        if bucket == "apple" || bucket == "default" {
            offsets.get(&bucket).and_then(serde_json::Value::as_f64).unwrap_or(0.0)
        } else {
            offsets
                .get(&bucket)
                .and_then(serde_json::Value::as_f64)
                .or_else(|| offsets.get("default").and_then(serde_json::Value::as_f64))
                .unwrap_or(0.0)
        }
    }

    pub(super) fn lyric_time(&self)->f64 {self.position_ms+self.player_base_offset_ms()+self.sync.offset_ms() as f64}
    pub(super) fn update_sync(&mut self) {
        use oly_core::offsets::{song_of_packet,SongRef};
        let song=if let Some(live)=self.live.as_ref(){song_of_packet(live.model.packet.as_ref())}else{self.doc.as_ref().map(|d|SongRef{title:d.title.clone(),artist:if d.artist.is_empty(){d.artists.join(" / ")}else{d.artist.clone()},album:d.album.clone(),album_artist:String::new(),duration_ms:self.duration_ms,app:"fixture".into()})};
        let provider=self.doc_provider.as_str();
        self.sync.select(song,provider);
        if let Some(error)=self.sync.poll(){log::warn!("{error}");if let Some(live)=self.live.as_mut(){live.status=error;}}
    }
    pub(super) fn nudge_sync(&mut self, delta: i64) {
        match self.sync.nudge(delta) {
            Ok(ms) => {
                log::info!("[lyric-sync] offset_ms={ms}");
                self.pending_seek = true;
            }
            Err(error) => {
                log::warn!("{error}");
                if let Some(live) = self.live.as_mut() {
                    live.status = error;
                }
            }
        }
    }
    pub(super) fn live_action(&mut self, action: oly_platform_win::smtc::control::Action) {
        let live_now = Self::live_now_ms();
        let Some(live) = self.live.as_mut() else { return; };
        let Some(request) = live.model.prepare_control(action, oly_platform_win::smtc::now_ms()) else {
            live.status = "当前播放器不支持此操作".into(); return;
        };
        let request_id=request.request_id;
        live.model.preview_control(action,live_now);
        if !live.host.dispatch(crate::commands::HostCommand::GuardedTransport(request)) {
            live.model.control_result(request_id,false);
            live.status = "无法连接到播放器".into();
        }
        log::info!("[control-preview] action={action:?} playing={} lyric_ms={:.1} media_ms={:.1}",live.model.effective_playing(),live.model.position(live_now),live.model.media_position(live_now));
    }
    pub(super) fn can_seek_live(&self) -> bool {
        if self.source != Source::Live {
            return self.duration_ms > 0.0;
        }
        self.live.as_ref().is_some_and(|l| l.model.can_seek())
    }

    pub(super) fn live_seek(&mut self, target_ms: f64) -> bool {
        let Some(live) = self.live.as_mut() else { return false; };
        let Some(request) = live.model.prepare_seek(target_ms, oly_platform_win::smtc::now_ms()) else {
            return false;
        };
        let request_id = request.request_id;
        if live.host.dispatch(crate::commands::HostCommand::Seek(request)) {
            let live_now = Self::live_now_ms();
            live.model.preview_seek(request_id, target_ms, live_now);
            self.position_ms = live.model.position(live_now);
            self.pending_seek = true;
            self.lyric_prepare_smooth_seek();
            return true;
        }
        false
    }

    pub(super) fn import_lyric_file(&mut self, path: &std::path::Path, open_picker: bool) {
        let Some(live) = self.live.as_mut() else {
            return;
        };
        match live.import_custom_lyric(path) {
            Ok(entry) => {
                let doc = entry.doc();
                self.doc_auto_picked = false;
                self.auto_pick_persisted = false;
                self.doc_identity = Some(("custom".into(), entry.id));
                self.doc_provider = "custom".into();
                self.lyrics_auto_hidden = doc.instrumental;
                self.install_document(doc, false);
                self.picker_scroll_spring.set_position(0.0);
                self.picker_scroll_spring.set_target_position(0.0);
                if open_picker {
                    self.settings.open = false;
                    self.settings.close_choice();
                    self.close_volume_panel();
                    self.tool.set_more_open(true);
                    self.picker_open = true;
                }
            }
            Err(err) => {
                log::warn!("custom lyric import failed: {err}");
            }
        }
    }

    pub(super) fn on_right_down(&mut self, x: f32, y: f32) {
        let hit = pointer_hit(&self.hot, &self.panel_bounds, x, y);
        if self.settings.open {
            match hit {
                Some(Hot::DropdownOption(opt_i)) => {
                    self.settings.delete_custom_model_option(opt_i as usize, self.now_ms());
                    return;
                }
                Some(Hot::SettingChoice(row_i)) => {
                    if let Some(item) = self.settings.items().get(row_i as usize).copied() {
                        if item.key == "action.pickCustomLyricsDir" {
                            let (msg, _) = self.execute_settings_action("action.clearCustomLyricsDir");
                            self.settings.status = msg;
                            return;
                        }
                        if item.key == "action.appleMusicLogin" {
                            self.settings.modal = Some(crate::player::settings::SettingsModal::AppleMusicToken {
                                draft: oly_ui::text_input::TextFieldState::default().with_max_chars(0),
                            });
                            return;
                        }
                        if let crate::player::settings::Control::AliasRow(alias_idx) = item.control {
                            if let Some((from, _)) = self.settings.artist_aliases().get(alias_idx).cloned() {
                                self.settings.remove_artist_alias(&from, self.now_ms());
                            }
                            return;
                        }
                    }
                }
                Some(Hot::SettingSlider(row_i)) => {
                    if self.settings.remove_player_offset(row_i as usize, self.now_ms()).is_some() {
                        self.sync_profile_display();
                        return;
                    }
                }
                _ => {
                    if let Some(pr) = self.panel_bounds.last().copied() {
                        if let Some((row_i, item, _)) = self
                            .settings
                            .rows(pr)
                            .into_iter()
                            .find(|(_, item, row)| {
                                (matches!(item.control, crate::player::settings::Control::PlayerOffset(_))
                                    || item.key == "action.pickCustomLyricsDir"
                                    || item.key == "action.appleMusicLogin")
                                    && row.contains(x, y)
                            })
                        {
                            if item.key == "action.pickCustomLyricsDir" {
                                let (msg, _) = self.execute_settings_action("action.clearCustomLyricsDir");
                                self.settings.status = msg;
                                return;
                            }
                            if item.key == "action.appleMusicLogin" {
                                self.settings.modal = Some(crate::player::settings::SettingsModal::AppleMusicToken {
                                    draft: oly_ui::text_input::TextFieldState::default().with_max_chars(0),
                                });
                                return;
                            }
                            if self.settings.remove_player_offset(row_i, self.now_ms()).is_some() {
                                self.sync_profile_display();
                                return;
                            }
                        }
                    }
                }
            }
        }
        if let Some(Hot::LyricRow(idx)) = hit {
            if self
                .settings
                .value("lyricEditorEnabled")
                .as_bool()
                .unwrap_or(false)
            {
                self.children.pending_editor_row = Some(idx);
                return;
            }
        }
        let Some(Hot::Candidate(i)) = hit else {
            return;
        };
        let list = self.candidates();
        let Some(entry) = list.get(i).filter(|e| e.source == "custom" && e.path.as_os_str().is_empty()) else {
            return;
        };
        let removed_id = entry.id.clone();
        if self.delete_custom_lyric_by_id(&removed_id) {
            self.show_toast("已删除本地导入歌词");
        }
    }

    pub(super) fn start_apple_music_token_verify(&mut self, token: String) -> String {
        if self.pending_apple_login_rx.is_some() {
            return "Apple Music 验证正在进行中…".into();
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.pending_apple_login_rx = Some(rx);
        std::thread::Builder::new()
            .name("oly-apple-verify".into())
            .spawn(move || {
                let http = oly_platform_win::http::NativeHttp;
                let res = match oly_engine::apple_music::verify_token(&http, &token) {
                    Ok(storefront) => {
                        let creds = oly_platform_win::apple_auth::AppleMusicCredentials {
                            media_user_token: token.clone(),
                            storefront: storefront.clone(),
                        };
                        match oly_platform_win::apple_auth::save_credentials(&creds) {
                            Ok(()) => Ok((token, storefront)),
                            Err(e) => Err(e),
                        }
                    }
                    Err(e) => Err(e),
                };
                let _ = tx.send(res);
            })
            .ok();
        "正在验证 Apple Music Token…".into()
    }

    pub(super) fn delete_custom_lyric_by_id(&mut self, removed_id: &str) -> bool {
        let was_selected = self
            .doc_identity
            .as_ref()
            .is_some_and(|(s, id)| s == "custom" && id == removed_id);
        let Some(live) = self.live.as_mut() else {
            return false;
        };
        if !live.remove_custom_lyric(removed_id) {
            return false;
        }
        if was_selected {
            let updated = self.candidates();
            if let Some(next_custom) = updated.iter().find(|e| e.source == "custom") {
                if let Some(doc) = self
                    .live
                    .as_ref()
                    .and_then(|l| l.custom_lyrics.get_doc(&next_custom.id))
                {
                    self.doc_identity = Some(("custom".into(), next_custom.id.clone()));
                    self.doc_provider = "custom".into();
                    self.lyrics_auto_hidden = doc.instrumental;
                    self.install_document(doc, false);
                    return true;
                }
            }
            if let Some(live) = self.live.as_mut() {
                if let (Some(track), Some(candidate)) = (live.track.clone(), live.candidates.first().cloned()) {
                    live.search.request(live.model.generation(), track, Some(candidate));
                    live.status = "正在加载歌词…".into();
                } else {
                    self.doc = None;
                    self.doc_identity = None;
                    self.doc_provider.clear();
                    self.lines.clear();
                    self.rows.clear();
                    self.trans.rows_rev = self.trans.rows_rev.wrapping_add(1);
                    self.amll_doc_rev = self.amll_doc_rev.wrapping_add(1);
                }
            }
        }
        true
    }

    pub(super) fn live_toggle(&mut self) {
        use oly_platform_win::smtc::control::Action;
        let playing = self
            .live
            .as_ref()
            .map_or(self.playing, |live| live.model.effective_playing());
        self.live_action(if playing { Action::Pause } else { Action::Play });
    }

    pub(super) fn menu_mode_track(&self) -> Option<(f32, f32)> {
        let r0 = self.hot.iter().find(|(h, _)| *h == Hot::MenuMode(0))?.1;
        let r3 = self.hot.iter().find(|(h, _)| *h == Hot::MenuMode(3))?.1;
        Some((r0.x - 1.0, (r3.right() - r0.x + 2.0).max(1.0)))
    }

    pub(super) fn settings_page_axis(&self) -> Option<(bool, f32, f32)> {
        let vertical = self.settings.kind == settings::SettingsKind::Application;
        let r0 = self.hot.iter().find(|(h, _)| *h == Hot::SettingsPage(0))?.1;
        let last = Hot::SettingsPage((self.settings.pages().len() - 1) as u8);
        let rn = self.hot.iter().find(|(h, _)| *h == last)?.1;
        if vertical {
            Some((true, r0.y - 2.0, (rn.bottom() - r0.y + 4.0).max(1.0)))
        } else {
            Some((false, r0.x - 2.0, (rn.right() - r0.x + 4.0).max(1.0)))
        }
    }

    pub(super) fn has_active_press(&self) -> bool {
        self.pressed.is_some()
            || self.drag_thumb.is_some()
            || self.active_switch_rubber.is_some()
            || self.text_drag.is_some()
            || self.source_reorder_drag.is_some()
            || self.segmented_drag.is_some()
    }

    fn begin_switch_rubber(&mut self, key: Hot, x: f32, y: f32) {
        if let Some((_, r)) = self.switch_rubbers.iter_mut().find(|(h, _)| *h == key) {
            r.begin(x, y);
        } else {
            let mut r = oly_ui::rubber::RubberStretch::default();
            r.begin(x, y);
            self.switch_rubbers.push((key, r));
        }
        self.active_switch_rubber = Some(key);
    }

    pub(super) fn build_segmented_lens_glass(
        &mut self,
        window: &mut Window,
        kind: PanelKind,
        lens_rect: Box4,
        swell: f32,
        content_alpha: f32,
        fb: Feedback,
        scale: f32,
        vertical: bool,
    ) -> Option<PlanPanel> {
        let swell = swell.max(0.0);
        if swell <= 0.005 {
            return None;
        }
        let lens_box = Box4::new(
            lens_rect.x + fb.pull[0] * 0.35,
            lens_rect.y + fb.pull[1] * 0.25,
            lens_rect.w,
            lens_rect.h,
        );
        let (_, glass_alpha) = crate::player::chrome::segmented_crossfade(swell);
        let lens_alpha = (content_alpha * glass_alpha * 0.96).clamp(0.0, 0.96);
        let bw = crate::player::ui_v2::PILL_BACKING_W;
        let bh = crate::player::ui_v2::PILL_BACKING_H;
        let (cx, cy) = lens_box.centre();
        let left = (cx - bw * 0.5).round().max(0.0);
        let top = (cy - bh * 0.5).round().max(0.0);
        let local_x = (lens_box.x - left).max(2.0);
        let local_y = (lens_box.y - top).max(2.0);
        let slot = match kind {
            PanelKind::TabLens => &mut self.glass.tab_lens,
            _ => &mut self.glass.segmented_lens,
        };
        let handle = crate::player::ui_v2::ensure_pill_glass(
            slot,
            window,
            local_x,
            local_y,
            lens_box.w,
            lens_box.h,
            scale,
            self.display.theme_mode.to_ui(),
            lens_alpha,
        )?;
        let _ = vertical;
        Some(PlanPanel {
            content_alpha,
            surface_alpha: lens_alpha,
            kind,
            rect: GlassRect {
                left: left as f64,
                top: top as f64,
                width: bw as f64,
                height: bh as f64,
            },
            glass: Some(handle),
        })
    }

}
