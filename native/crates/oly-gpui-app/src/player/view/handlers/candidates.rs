use super::*;

impl PlayerView {
    pub(in crate::player::view) fn has_multiple_media_sessions(&self) -> bool {
        self.live.as_ref().is_some_and(|l| l.media_sessions.len() > 1)
    }

    pub(in crate::player::view) fn friendly_media_name(app: &str) -> String {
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

    pub(in crate::player::view) fn candidates(&self) -> Vec<PickerEntry> {
        self.candidates_for(self.picker_kind)
    }

    pub(in crate::player::view) fn candidates_for(&self, kind: PickerKind) -> Vec<PickerEntry> {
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
        let qa_pool = if self.cfg.scenario.as_deref() == Some("settings-split")
            || self.cfg.scenario.as_deref() == Some("visual-audit")
        {
            use oly_engine::types::{Candidate, Verified};
            let audit = self.cfg.scenario.as_deref() == Some("visual-audit");
            let title = if audit { "Midnight Reverie" } else { "Hard Times" };
            let artist = if audit { "Luna Echo" } else { "Paramore" };
            let c = |source: &str, id: &str, percent: Option<f64>, word: bool, trans: bool| Candidate {
                source: source.into(),
                id: id.into(),
                title: title.into(),
                artist: Some(artist.into()),
                percent,
                duration_sec: Some(182.),
                verified: Some(Verified {
                    word: Some(word),
                    trans: Some(trans),
                    timeline: Some(true),
                    lines: Some(58),
                    ..Default::default()
                }),
                ..Default::default()
            };
            if audit {
                Some(vec![
                    c("amlldb", "qa-amll", Some(98.4), true, true),
                    c("qq", "qa-qq", Some(94.0), true, false),
                    c("kugou", "qa-line", Some(82.0), false, false),
                ])
            } else {
                Some(vec![
                    c("amlldb", "qa-amll", Some(98.4), true, true),
                    c("kugou", "qa-line", Some(70.), false, false),
                    c("qq", "qa-below", Some(69.9), true, true),
                    c("lrclib", "qa-unknown", None, false, false),
                ])
            }
        } else {
            None
        };
        if let Some(pool) = self
            .live
            .as_ref()
            .map(|live| live.candidates.as_slice())
            .or(qa_pool.as_deref())
        {
            let identity = if qa_pool.is_some() {
                Some(("amlldb", "qa-amll"))
            } else {
                self.doc_identity.as_ref().map(|(s, i)| (s.as_str(), i.as_str()))
            };
            let track_key = self
                .live
                .as_ref()
                .and_then(|live| live.model.packet.as_ref())
                .map(|p| p.track_key())
                .unwrap_or_else(|| {
                    if qa_pool.is_some() {
                        "qa-track".into()
                    } else {
                        String::new()
                    }
                });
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
                            subtitle: format!(
                                "{} · {} 行（右键删除）",
                                entry.ext.to_uppercase(),
                                entry.line_count
                            ),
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
            let playing_title = self
                .live
                .as_ref()
                .and_then(|l| l.track.as_ref())
                .map(|t| t.title.as_str());
            let online_rows: Vec<PickerEntry> = crate::player::versions::version_rows_for_track(
                pool,
                &self.settings.config,
                identity,
                playing_title,
            )
            .into_iter()
            .map(|r| {
                let smart_translation_key = if track_key.is_empty() {
                    String::new()
                } else {
                    oly_contracts::config::candidate_translation_key(&track_key, &r.source, &r.id)
                };
                let smart_translation = !smart_translation_key.is_empty()
                    && crate::player::translation::translation_enabled(
                        &self.settings.config,
                        &smart_translation_key,
                    );
                let match_badge = r.detail.strip_prefix("匹配 ").unwrap_or(&r.detail).to_owned();
                PickerEntry {
                    title: r.title,
                    subtitle: r.subtitle,
                    match_badge,
                    timing_badge: r.timing_badge,
                    has_translation: r.has_translation,
                    language_mismatch: r.language_mismatch,
                    smart_translation,
                    smart_translation_key,
                    path: PathBuf::new(),
                    source: r.source,
                    id: r.id,
                    candidate_index: r.candidate_index,
                    selected: r.selected,
                }
            })
            .collect();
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
        let Some(path) = self.cfg.fixture.as_ref() else {
            return Vec::new();
        };
        let Some(dir) = (if path.is_dir() {
            Some(path.as_path())
        } else {
            path.parent()
        }) else {
            return Vec::new();
        };
        let mut out = Vec::new();
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.extension().and_then(|v| v.to_str()) != Some("json") {
                    continue;
                }
                let name = p.file_stem().and_then(|v| v.to_str()).unwrap_or("?").to_string();
                out.push(PickerEntry {
                    title: name,
                    subtitle: "本地回放样例".into(),
                    match_badge: String::new(),
                    timing_badge: None,
                    has_translation: true,
                    language_mismatch: false,
                    smart_translation: false,
                    smart_translation_key: String::new(),
                    selected: p == *path,
                    path: p,
                    source: "fixture".into(),
                    id: String::new(),
                    candidate_index: 0,
                });
            }
        }
        out.sort_by(|a, b| a.title.cmp(&b.title));
        out
    }

    pub(in crate::player::view) fn manual_search_input_active(&self) -> bool {
        self.picker_open
            && self.picker_kind == PickerKind::Lyrics
            && self.manual_search.open
            && self.manual_search.focused
    }

    pub(in crate::player::view) fn manual_search_entries(&self) -> Vec<PickerEntry> {
        let identity = self
            .doc_identity
            .as_ref()
            .map(|(s, i)| (s.as_str(), i.as_str()));
        crate::player::versions::raw_search_rows(&self.manual_search.candidates, identity)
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

    pub(in crate::player::view) fn lyrics_menu_summary(&self) -> String {
        let timing = if self.rows.iter().any(|r| r.word_timed) {
            Some("逐字")
        } else if !self.rows.is_empty() {
            Some("逐行")
        } else {
            None
        };
        crate::player::versions::format_lyrics_summary(&self.doc_provider, timing)
    }

    pub(in crate::player::view) fn manual_search_prefill_query(&self) -> String {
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

    pub(in crate::player::view) fn open_manual_search_page(&mut self) {
        let prefill = self.manual_search_prefill_query();
        self.manual_search.open_with_prefill(prefill);
    }

    pub(in crate::player::view) fn close_manual_search_page(&mut self) {
        self.manual_search.close();
    }

    pub(in crate::player::view) fn submit_manual_search_query(&mut self, raw_query: String) {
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
        self.manual_search.submitted = true;
        self.manual_search.searching = true;
        self.manual_search.candidates.clear();
        self.manual_search.reset_scroll();
        self.children.desktop_candidates_next_ms = 0.0;
        live.search
            .request_raw_search(live.model.generation(), real_track, query);
    }

    pub(in crate::player::view) fn submit_manual_search(&mut self) {
        let query = self.manual_search.field.text.clone();
        self.submit_manual_search_query(query);
    }

    pub(in crate::player::view) fn pick_manual_search_candidate_at(&mut self, i: usize) {
        let Some(candidate) = self.manual_search.candidates.get(i).cloned() else {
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

    pub(in crate::player::view) fn import_lyric_file(
        &mut self,
        path: &std::path::Path,
        open_picker: bool,
    ) {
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

    pub(in crate::player::view) fn delete_custom_lyric_by_id(&mut self, removed_id: &str) -> bool {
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
                if let (Some(track), Some(candidate)) =
                    (live.track.clone(), live.candidates.first().cloned())
                {
                    live.search
                        .request(live.model.generation(), track, Some(candidate));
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
}
