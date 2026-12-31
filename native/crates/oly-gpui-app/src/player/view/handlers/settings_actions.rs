use super::*;

fn open_external_url(url: &str) {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let _ = std::process::Command::new("cmd")
            .args(["/C", "start", "", url])
            .creation_flags(0x0800_0000)
            .spawn();
    }
    #[cfg(not(windows))]
    let _ = url;
}

fn verify_and_save_apple_token(token: String) -> Result<(String, String), String> {
    let http = oly_platform_win::http::NativeHttp;
    let storefront = oly_engine::apple_music::verify_token(&http, &token)?;
    let creds = oly_platform_win::apple_auth::AppleMusicCredentials {
        media_user_token: token.clone(),
        storefront: storefront.clone(),
    };
    oly_platform_win::apple_auth::save_credentials_at(
        &oly_core::paths::AppPaths::global().apple_auth_file(),
        &creds,
    )?;
    Ok((token, storefront))
}

impl PlayerView {
    pub(in crate::player::view) fn execute_settings_action(
        &mut self,
        action: &str,
    ) -> (String, Option<serde_json::Value>) {
        if action == "action.openWebsite" {
            open_external_url(crate::updater::WEBSITE_URL);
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
            open_external_url("https://github.com/steedsha/OverLyrics");
            return ("已在浏览器中打开开源仓库".into(), None);
        }
        if action == "action.submitPollVote" {
            let polls = crate::poll::global().active_polls();
            let target_id = self.settings.poll_submit_target.take();
            let Some(poll) = target_id
                .as_deref()
                .and_then(|tid| polls.iter().find(|p| p.id == tid).cloned())
                .or_else(|| polls.into_iter().next())
            else {
                return ("当前没有进行中的投票".into(), None);
            };
            if self.settings.voted_poll_options(&poll.id).is_some()
                || crate::poll::global().voted_options_in_memory(&poll.id).is_some()
            {
                return ("你已经投过票了".into(), None);
            }
            let mut option_ids: Vec<String> = self
                .settings
                .poll_selections
                .get(&poll.id)
                .cloned()
                .unwrap_or_default()
                .into_iter()
                .filter(|oid| poll.options.iter().any(|o| &o.id == oid))
                .collect();
            if !poll.multiple {
                option_ids.truncate(1);
            } else if let Some(max) = poll.max_select {
                option_ids.truncate(max);
            }
            if option_ids.is_empty() {
                return ("请先选择至少一个选项".into(), None);
            }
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
            return if crate::poll::global().submit_vote(poll, option_ids, voter_id) {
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
            let wv_dir = oly_core::paths::AppPaths::global().webview2_apple_dir();
            std::thread::Builder::new()
                .name("oly-apple-auth".into())
                .spawn(move || {
                    let web_rx = oly_platform_win::apple_webview::start_apple_music_login_at(wv_dir);
                    let res = match web_rx.recv() {
                        Ok(Ok(token)) => verify_and_save_apple_token(token),
                        Ok(Err(e)) => Err(e),
                        Err(_) => Err("登录窗口异常关闭".into()),
                    };
                    let _ = tx.send(res);
                })
                .ok();
            return ("正在打开 Apple Music 登录窗口…（右键此行可手动粘贴 Token）".into(), None);
        }
        if action == "action.appleMusicLogout" {
            let paths = oly_core::paths::AppPaths::global();
            let _ = oly_platform_win::apple_auth::clear_credentials_at(&paths.apple_auth_file());
            oly_platform_win::apple_webview::clear_webview_session_at(&paths.webview2_apple_dir());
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
            let next_order =
                oly_engine::picker::SortPolicy::remove_apple_music_from_order(&cur_order);
            self.change_setting(
                "lyrics.sourceOrder",
                serde_json::Value::Array(
                    next_order.into_iter().map(serde_json::Value::String).collect(),
                ),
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
            "action.pickDataDir" => {
                if self.pending_data_dir_rx.is_none() {
                    let (tx, rx) = std::sync::mpsc::channel();
                    self.pending_data_dir_rx = Some(rx);
                    std::thread::Builder::new()
                        .name("data-dir-dialog".into())
                        .spawn(move || {
                            let _ = tx.send(oly_platform_win::file_dialog::pick_folder(
                                "选择数据与缓存存储目录",
                            ));
                        })
                        .ok();
                }
                ("正在打开目录选择器…".into(), None)
            }
            "action.resetDataDir" => (self.relocate_data_dir(None), None),
            "action.openDataDir" => {
                let dir = live.paths.data_dir().to_path_buf();
                let _ = std::fs::create_dir_all(&dir);
                #[cfg(windows)]
                {
                    let _ = std::process::Command::new("explorer.exe").arg(&dir).spawn();
                }
                ("已打开数据存储目录".into(), None)
            }
            "action.clearLyricsCache" => {
                let n = live.clear_lyrics_cache();
                if let Some(worker) = self.trans.worker.as_ref() {
                    worker.clear_all_memory();
                }
                (format!("已清理 {n} 项歌词与翻译缓存"), None)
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

    pub(in crate::player::view) fn notify_artist_alias_changed(&mut self, changed_artist: &str) {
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

    pub(in crate::player::view) fn relocate_data_dir(&mut self, target: Option<&std::path::Path>) -> String {
        let Some(live) = self.live.as_ref() else {
            return "当前非实时会话，无法迁移数据目录".into();
        };
        match live.paths.relocate(target) {
            Ok(oly_core::paths::RelocateOutcome::Unchanged) => {
                if target.is_none() {
                    "当前已处于默认数据目录".into()
                } else {
                    "目标目录与当前数据目录相同".into()
                }
            }
            Ok(oly_core::paths::RelocateOutcome::Migrated { target }) => {
                match crate::updater::request_relaunch() {
                    Ok(()) => format!("已迁移至 {}，正在重启生效…", target.display()),
                    Err(err) => format!("已迁移至 {}，请手动重启生效（{err}）", target.display()),
                }
            }
            Err(err) => err,
        }
    }

    pub(in crate::player::view) fn start_apple_music_token_verify(
        &mut self,
        token: String,
    ) -> String {
        if self.pending_apple_login_rx.is_some() {
            return "Apple Music 验证正在进行中…".into();
        }
        let (tx, rx) = std::sync::mpsc::channel();
        self.pending_apple_login_rx = Some(rx);
        std::thread::Builder::new()
            .name("oly-apple-verify".into())
            .spawn(move || {
                let _ = tx.send(verify_and_save_apple_token(token));
            })
            .ok();
        "正在验证 Apple Music Token…".into()
    }
}
