//! Translation updates patch row text without replacing the playback scene.
use super::*;
use crate::player::translation::{self, TranslationPatch, TranslationWorker};
use serde_json::{Value, json};

fn remove_generated(doc: &mut oly_contracts::lyrics::LyricDoc, patches: &[TranslationPatch]) -> bool {
    let mut changed = false;
    for patch in patches {
        if let Some(line) = doc.lines.get_mut(patch.line_index) {
            if patch.is_bg {
                let matches_bg = line
                    .bg
                    .as_ref()
                    .and_then(|b| b.harmony_text())
                    .is_some_and(|t| t == patch.original_text);
                if matches_bg && line.bg_trans.as_deref() == Some(patch.translation.as_str()) {
                    line.bg_trans = None;
                    changed = true;
                }
            } else if line.text == patch.original_text && line.trans == patch.translation {
                line.trans.clear();
                changed = true;
            }
        }
    }
    changed
}

fn is_translation_config_error(err: &str) -> bool {
    err.contains("未填写 API Key") || err.contains("未填写 AI 接口地址")
}

/// Decides whether a failed translation job should surface a toast pill.
/// Suppresses transient blips during lyric search, already-mostly-translated docs,
/// cancelled runs, and repeated non-config failures within a 30s cooldown.
fn should_toast_translation_error(
    err: &str,
    doc: Option<&oly_contracts::lyrics::LyricDoc>,
    search_in_flight: bool,
    generation: u64,
    last_gen: Option<u64>,
    last_ms: Option<f64>,
    now_ms: f64,
) -> Option<String> {
    let trimmed = err.trim();
    if trimmed.is_empty()
        || trimmed.contains("cancelled")
        || trimmed.contains("已取消")
        || search_in_flight
    {
        return None;
    }
    if is_translation_config_error(trimmed) {
        if last_gen == Some(generation) {
            return None;
        }
        return Some(format!("翻译失败：{trimmed}"));
    }
    if let Some(doc) = doc {
        let mut translated = 0usize;
        let mut missing = 0usize;
        for line in &doc.lines {
            if !line.trans.trim().is_empty() {
                translated += 1;
            } else if oly_engine::translate::needs_translation(&line.text) {
                missing += 1;
            }
        }
        if translated > 0 && (translated >= missing || (translated >= 2 && missing <= 3)) {
            return None;
        }
    }
    if last_gen == Some(generation) || last_ms.is_some_and(|t| now_ms - t < 30_000.0) {
        return None;
    }
    Some("翻译服务暂不可用，稍后自动重试".to_string())
}

impl PlayerView {
    fn maybe_toast_translation_error(&mut self, generation: u64, err: &str) {
        let search_in_flight = self
            .live
            .as_ref()
            .is_some_and(|l| l.status == "正在搜索歌词…");
        let now = self.now_ms();
        let msg = should_toast_translation_error(
            err,
            self.doc.as_ref(),
            search_in_flight,
            generation,
            self.trans.last_error_toast_gen,
            self.trans.last_error_toast_ms,
            now,
        );
        if let Some(msg) = msg {
            self.trans.last_error_toast_gen = Some(generation);
            self.trans.last_error_toast_ms = Some(now);
            self.show_toast(msg);
        }
    }

    pub(super) fn translation_preference_key(&self) -> String {
        let track_key = self.live.as_ref().and_then(|live| live.model.packet.as_ref())
            .map(|packet| packet.track_key()).unwrap_or_default();
        let (source, id) = self
            .doc_identity
            .as_ref()
            .map(|(s, id)| (s.as_str(), id.as_str()))
            .unwrap_or((self.doc_provider.as_str(), ""));
        oly_contracts::config::candidate_translation_key(&track_key, source, id)
    }

    pub(super) fn refresh_translated_rows(&mut self) {
        let Some(doc) = self.doc.as_ref() else { return; };
        self.lines = crate::player::playback::prepare_lines(doc);
        let updated = model::rows_from(&self.lines);
        for (row, replacement) in self.rows.iter_mut().zip(updated) {
            // Original row identity, timing, geometry and animation stay installed.
            if row.group == replacement.group && row.is_bg == replacement.is_bg && row.text == replacement.text {
                row.translation = replacement.translation;
            }
        }
        self.children.desktop_rows_cache = std::sync::Arc::new(self.rows.clone());
        self.children.desktop_candidates_next_ms = 0.0;
        self.trans.rows_rev = self.trans.rows_rev.wrapping_add(1);
        self.shaper.clear();
    }

    pub(super) fn sync_smart_translation(&mut self) {
        let live_cfg_rev = self.live.as_ref().map(|live| live.config.revision());
        let on_sources_page = self.settings.open
            && self.settings.kind == super::settings::SettingsKind::Application
            && self.settings.page == 3;
        let check_search = live_cfg_rev.is_none() || self.trans.last_search_cfg_rev != live_cfg_rev;
        let check_priority =
            live_cfg_rev.is_none() || (!on_sources_page && self.trans.last_priority_cfg_rev != live_cfg_rev);

        let mut search_changed = false;
        if check_search {
            // Search workers read this same persisted snapshot. A settled change
            // invalidates old results without discarding the currently installed doc.
            let search_config = if let Some(live) = self.live.as_ref() {
                let cfg = live.config.get_arc();
                json!({
                    "enabledSources": cfg.pointer("/lyrics/enabledSources"),
                    "matchThreshold": cfg.pointer("/lyrics/matchThreshold"),
                })
            } else {
                json!({
                    "enabledSources": self.settings.config.pointer("/lyrics/enabledSources"),
                    "matchThreshold": self.settings.config.pointer("/lyrics/matchThreshold"),
                })
            };
            self.trans.last_search_cfg_rev = live_cfg_rev;
            search_changed = self.trans.search_config.as_ref().is_some_and(|old| old != &search_config);
            self.trans.search_config = Some(search_config);
            if search_changed {
                if let Some(live) = self.live.as_mut() {
                    live.search.clear_cache();
                    live.candidates.clear();
                    self.picked = usize::MAX;
                    self.picker_scroll_spring.set_position(0.0);
                    self.picker_scroll_spring.set_target_position(0.0);
                    if let Some(track) = live.track.clone() {
                        live.search.request(live.model.generation(), track, None);
                        live.status = "搜索歌词中".into();
                    } else {
                        live.search.cancel();
                    }
                }
            }
        }
        if check_priority {
            // Defer automatic re-selection for sourceOrder / tierPreference until the
            // user closes settings or leaves the Sources page, so dragging rows never
            // thrashes playback; manual selections always retain highest priority.
            let priority_config = if let Some(live) = self.live.as_ref() {
                let cfg = live.config.get_arc();
                json!({
                    "sourceOrder": cfg.pointer("/lyrics/sourceOrder"),
                    "tierPreference": cfg.pointer("/lyrics/tierPreference"),
                })
            } else {
                json!({
                    "sourceOrder": self.settings.config.pointer("/lyrics/sourceOrder"),
                    "tierPreference": self.settings.config.pointer("/lyrics/tierPreference"),
                })
            };
            self.trans.last_priority_cfg_rev = live_cfg_rev;
            if self.trans.priority_config.is_none() {
                self.trans.priority_config = Some(priority_config);
            } else if !on_sources_page && self.trans.priority_config.as_ref() != Some(&priority_config) {
                self.trans.priority_config = Some(priority_config);
                if !search_changed && self.doc_auto_picked && self.doc_provider != "custom" {
                    if let Some(live) = self.live.as_mut() {
                        if let Some(track) = live.track.clone() {
                            live.search.request(live.model.generation(), track, None);
                        }
                    }
                }
            }
        }
        let Some(_) = self.doc.as_ref() else {
            self.trans.signature = None;
            self.trans.last_fast_key = None;
            if let Some(worker) = self.trans.worker.as_ref() { worker.cancel(); }
            self.trans.translated_rows.clear();
            return;
        };
        let generation = self.live.as_ref().map(|live| live.model.generation()).unwrap_or(0);
        // Fast path: during steady playback with Settings and Picker closed,
        // `settings.config["lyrics"]` cannot change without bumping `ConfigStore::revision()`.
        let fast_key = live_cfg_rev.map(|rev| (rev, generation, self.trans.rows_rev));
        if fast_key.is_some_and(|k| self.trans.fast_path_matches(k))
            && !self.settings.open
            && !self.panel_motion[2].visible()
        {
            let result = self.trans.worker.as_ref().and_then(TranslationWorker::take);
            if let Some(result) = result {
                let expected_id = self
                    .trans
                    .signature
                    .as_ref()
                    .map(|(_, id, _)| id.as_str())
                    .unwrap_or("");
                if result.generation == generation && result.identity == expected_id {
                    let preference_key = self.translation_preference_key();
                    if translation::translation_enabled(&self.settings.config, &preference_key) {
                        if let Some(err) = result.error.as_deref() {
                            if result.patches.is_empty() {
                                self.maybe_toast_translation_error(generation, err);
                            }
                        }
                        if let Some(doc) = self.doc.as_mut() {
                            let applied: Vec<_> = result.patches.into_iter().filter(|patch| {
                                doc.lines.get(patch.line_index).is_some_and(|line| {
                                    if patch.is_bg {
                                        line.bg.as_ref().and_then(|b| b.harmony_text()).is_some_and(|t| t == patch.original_text)
                                            && line.bg_trans.as_deref().unwrap_or("").trim().is_empty()
                                            && !patch.translation.trim().is_empty()
                                    } else {
                                        line.text == patch.original_text
                                            && line.trans.trim().is_empty()
                                            && !patch.translation.trim().is_empty()
                                    }
                                })
                            }).collect();
                            if translation::apply_patches(doc, &applied) > 0 {
                                self.trans.translated_rows.extend(applied);
                                self.refresh_translated_rows();
                                self.trans.last_fast_key = live_cfg_rev.map(|rev| (rev, generation, self.trans.rows_rev));
                            }
                        }
                    }
                }
            }
            return;
        }
        let identity = serde_json::to_string(&(&self.doc_identity, &self.doc_provider)).unwrap_or_default();
        let lyrics = self.settings.config.get("lyrics").cloned().unwrap_or(Value::Null);
        let signature = (generation, identity.clone(), lyrics);
        let preference_key = self.translation_preference_key();
        let enabled = translation::translation_enabled(&self.settings.config, &preference_key);
        if self.trans.signature.as_ref() != Some(&signature) {
            // Only text that this view actually generated may be removed. A new
            // target/engine must see the original missing rows when requesting.
            let patches = std::mem::take(&mut self.trans.translated_rows);
            if let Some(doc) = self.doc.as_mut() {
                if remove_generated(doc, &patches) {
                    self.refresh_translated_rows();
                }
            }
            if enabled || self.trans.worker.is_some() {
                if let Some(doc) = self.doc.as_ref() {
                    let config = self.settings.config.clone();
                    let cache_dir = self
                        .live
                        .as_ref()
                        .map(|l| l.paths.translations_cache_dir());
                    let worker = self
                        .trans
                        .worker
                        .get_or_insert_with(|| TranslationWorker::new_with_cache_dir(cache_dir));
                    worker.request(generation, identity.clone(), preference_key, doc.clone(), config);
                }
            }
            self.trans.signature = Some(signature);
        }
        self.trans.last_fast_key = live_cfg_rev.map(|rev| (rev, generation, self.trans.rows_rev));
        // Request first: an edited setting fences an old completed result before
        // take can return it, including disable/re-enable and version changes.
        let result = self.trans.worker.as_ref().and_then(TranslationWorker::take);
        let Some(result) = result.filter(|result| enabled && result.generation == generation && result.identity == identity) else { return; };
        if let Some(err) = result.error.as_deref() {
            if result.patches.is_empty() {
                self.maybe_toast_translation_error(generation, err);
            }
        }
        let Some(doc) = self.doc.as_mut() else { return; };
        let applied: Vec<_> = result.patches.into_iter().filter(|patch| {
            doc.lines.get(patch.line_index).is_some_and(|line| {
                if patch.is_bg {
                    line.bg.as_ref().and_then(|b| b.harmony_text()).is_some_and(|t| t == patch.original_text)
                        && line.bg_trans.as_deref().unwrap_or("").trim().is_empty()
                        && !patch.translation.trim().is_empty()
                } else {
                    line.text == patch.original_text
                        && line.trans.trim().is_empty()
                        && !patch.translation.trim().is_empty()
                }
            })
        }).collect();
        if translation::apply_patches(doc, &applied) > 0 {
            self.trans.translated_rows.extend(applied);
            self.refresh_translated_rows();
            self.trans.last_fast_key = live_cfg_rev.map(|rev| (rev, generation, self.trans.rows_rev));
        }
    }

    /// Clears persisted & in-memory smart translations for the active lyric version.
    /// If smart translation is currently enabled, immediately re-requests a fresh copy;
    /// if disabled, leaves it cleared.
    pub(in crate::player::view) fn clear_smart_translation_current(&mut self) {
        let list = self.candidates_for(PickerKind::Lyrics);
        if let Some(entry) = list.iter().find(|e| e.selected) {
            if entry.has_translation {
                self.show_toast("当前词源已自带原生翻译");
                return;
            }
        }
        let pref_key = self.translation_preference_key();
        if pref_key.is_empty() {
            return;
        }
        let target = self
            .settings
            .config
            .pointer("/lyrics/translateTarget")
            .and_then(Value::as_str)
            .unwrap_or("zh-CHS")
            .to_string();
        if let Some(live) = self.live.as_ref() {
            translation::delete_disk_cache_for(
                &live.paths.translations_cache_dir(),
                &pref_key,
                &target,
            );
        }
        if let Some(worker) = self.trans.worker.as_ref() {
            worker.clear_preference(&pref_key, &target);
        }
        let patches = std::mem::take(&mut self.trans.translated_rows);
        if let Some(doc) = self.doc.as_mut() {
            if remove_generated(doc, &patches) {
                self.refresh_translated_rows();
            }
        }
        self.trans.signature = None;
        self.trans.last_fast_key = None;
        self.trans.last_error_toast_gen = None;
        let enabled = translation::translation_enabled(&self.settings.config, &pref_key);
        self.sync_smart_translation();
        if enabled {
            self.show_toast("已清除当前译文，正在重新翻译…");
        } else {
            self.show_toast("已清除当前翻译缓存");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use oly_contracts::lyrics::{LyricDoc, LyricLine};

    #[::std::prelude::v1::test]
    fn disabling_only_removes_unchanged_generated_translations() {
        let patch = |line_index, original_text: &str| TranslationPatch {
            line_index, is_bg: false, original_text: original_text.into(), translation: "generated".into(),
        };
        let mut doc = LyricDoc { lines: vec![
            LyricLine { text: "one".into(), trans: "generated".into(), ..Default::default() },
            LyricLine { text: "two".into(), trans: "provider".into(), ..Default::default() },
            LyricLine { text: "changed version".into(), trans: "generated".into(), ..Default::default() },
        ], ..Default::default() };
        assert!(remove_generated(&mut doc, &[patch(0, "one"), patch(1, "two"), patch(2, "old version")]));
        assert_eq!(doc.lines[0].trans, "");
        assert_eq!(doc.lines[1].trans, "provider");
        assert_eq!(doc.lines[2].trans, "generated");
    }

    #[::std::prelude::v1::test]
    fn translation_error_toast_suppresses_noise_and_keeps_config_errors() {
        let mostly_translated = LyricDoc {
            lines: vec![
                LyricLine { text: "Hello".into(), trans: "你好".into(), ..Default::default() },
                LyricLine { text: "World".into(), trans: "世界".into(), ..Default::default() },
                LyricLine { text: "Gloria".into(), trans: String::new(), ..Default::default() },
            ],
            ..Default::default()
        };
        let untranslated = LyricDoc {
            lines: vec![LyricLine { text: "Hello world".into(), ..Default::default() }],
            ..Default::default()
        };
        // Mostly translated song with 1 leftover foreign line stays quiet.
        assert!(should_toast_translation_error("MyMemory: 429", Some(&mostly_translated), false, 1, None, None, 1000.0).is_none());
        // Still searching for lyrics stays quiet.
        assert!(should_toast_translation_error("timeout", Some(&untranslated), true, 1, None, None, 1000.0).is_none());
        // Cancelled run stays quiet.
        assert!(should_toast_translation_error("translation cancelled", Some(&untranslated), false, 1, None, None, 1000.0).is_none());
        // First real failure shows concise message; repeat within 30s stays quiet.
        assert_eq!(
            should_toast_translation_error("MyMemory: 429", Some(&untranslated), false, 1, None, None, 5000.0).as_deref(),
            Some("翻译服务暂不可用，稍后自动重试")
        );
        assert!(should_toast_translation_error("MyMemory: 429", Some(&untranslated), false, 2, Some(1), Some(5000.0), 15_000.0).is_none());
        assert!(should_toast_translation_error("MyMemory: 429", Some(&untranslated), false, 2, Some(1), Some(5000.0), 40_000.0).is_some());
        // Missing API key bypasses cooldown and shows actionable error.
        assert_eq!(
            should_toast_translation_error("未填写 API Key", Some(&untranslated), false, 2, Some(1), Some(5000.0), 6000.0).as_deref(),
            Some("翻译失败：未填写 API Key")
        );
    }
}
