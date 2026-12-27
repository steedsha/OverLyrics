//! Hover seek-preview, button tooltips, and toast lifecycle computed per frame.

use super::*;

pub(super) struct FrameOverlays {
    pub(super) seek_preview_tip: Option<(String, Box4, f32)>,
    pub(super) tooltip: Option<(String, Box4, f32)>,
    pub(super) toast: Option<(String, f32)>,
    pub(super) tooltip_wait_ms: Option<u64>,
    pub(super) tooltip_animating: bool,
    pub(super) toast_animating: bool,
}

impl PlayerView {
    pub(super) fn compute_frame_overlays(
        &mut self,
        render_mode: Mode,
        chrome: &Chrome,
        dock_candidates: &[PickerEntry],
        now: f64,
        dt: f64,
    ) -> FrameOverlays {
        // Progress bar hover/drag time preview bubble + delayed lyric preview (400ms)
        let mut hover_seek_wait_ms: Option<u64> = None;
        let seek_preview_tip = if !self.wp.active
            && self.settings_host.is_none()
            && !self.settings.open
            && !self.tool.panels().any_open()
            && self.duration_ms > 0.0
            && chrome.progress.w > 20.0
        {
            let prog_fb = self
                .feedback
                .iter()
                .find(|(k, _)| *k == Hot::Progress)
                .map(|(_, f)| *f)
                .unwrap_or_default();
            let dragging = self.pressed == Some(Hot::Progress);
            let hovered = self
                .cursor
                .is_some_and(|(mx, my)| chrome.progress.contains(mx, my));
            if dragging || hovered {
                let frac = if dragging {
                    (self.seek_preview_ms.unwrap_or(self.position_ms) / self.duration_ms)
                        .clamp(0.0, 1.0) as f32
                } else {
                    let mx = self.cursor.map(|(x, _)| x).unwrap_or(chrome.progress.x);
                    ((mx - chrome.progress.x) / chrome.progress.w.max(1.0)).clamp(0.0, 1.0)
                };
                let target_ms = frac as f64 * self.duration_ms;
                if dragging {
                    self.hover_seek_enter_ms = Some(now);
                    self.hover_seek_preview_ms = Some(target_ms);
                } else {
                    let entered = *self.hover_seek_enter_ms.get_or_insert(now);
                    if now - entered >= 400.0 {
                        self.hover_seek_preview_ms = Some(target_ms);
                    } else {
                        self.hover_seek_preview_ms = None;
                        hover_seek_wait_ms = Some(((410.0 - (now - entered)).clamp(20.0, 410.0)) as u64);
                    }
                }
                let tip_a = if dragging { 1.0 } else { prog_fb.hover.clamp(0.0, 1.0) };
                if tip_a > 0.04 {
                    let ax = chrome.progress.x + chrome.progress.w * frac;
                    Some((
                        chrome::format_time_mmss(target_ms),
                        Box4::new(ax - 1.0, chrome.progress.y - 2.0, 2.0, chrome.progress.h),
                        tip_a,
                    ))
                } else {
                    None
                }
            } else {
                self.hover_seek_enter_ms = None;
                self.hover_seek_preview_ms = None;
                None
            }
        } else {
            self.hover_seek_enter_ms = None;
            self.hover_seek_preview_ms = None;
            None
        };

        // Unified icon-only / secondary-hint hover tooltip (450ms dwell delay + smooth fade
        // so quick sweeps across buttons never flicker).
        let dock_tip_mode = self.tool.panels().more_open
            && !self.manual_search.open
            && !self.settings.open
            && self.more_dock_expand > 0.85
            && self.more_dock_strip_drag.is_none();
        let tip_hit = if !self.wp.active
            && self.settings_host.is_none()
            && !self.settings.open
            && self.pressed.is_none()
            && (!self.tool.panels().any_open() || dock_tip_mode)
        {
            self.cursor
                .and_then(|(mx, my)| pointer_hit(&self.hot, &self.panel_bounds, mx, my))
                .filter(|h| {
                    if dock_tip_mode {
                        match h {
                            Hot::PickerSearchOpen
                            | Hot::PickerImport
                            | Hot::PickerRefresh
                            | Hot::SyncReset => true,
                            Hot::Candidate(i) => {
                                let is_media = self.more_dock_page
                                    == crate::player::ui_v2::more_menu::MoreDockPage::Media;
                                dock_candidates
                                    .get(*i)
                                    .and_then(|e| {
                                        crate::player::ui_v2::more_menu::entry_tooltip_text(
                                            e, is_media,
                                        )
                                    })
                                    .is_some()
                            }
                            _ => false,
                        }
                    } else {
                        matches!(
                            h,
                            Hot::WindowModeToggle
                                | Hot::WindowModeDesktop
                                | Hot::WindowModeWallpaper
                                | Hot::WindowPin
                                | Hot::AlbumReturn
                                | Hot::TranslateToggle
                                | Hot::LyricsToggle
                                | Hot::IslandCoverRestore
                                | Hot::Fold
                        )
                    }
                })
        } else {
            None
        };
        let mut tooltip_wait_ms: Option<u64> = hover_seek_wait_ms;
        let tip_ready = match tip_hit {
            Some(h) => {
                let since = match self.tooltip_hover {
                    Some((prev, t)) if prev == h => t,
                    _ => {
                        self.tooltip_hover = Some((h, now));
                        self.tooltip_alpha = 0.0;
                        self.tooltip_last = None;
                        now
                    }
                };
                if now - since >= 450.0 {
                    true
                } else {
                    let w = ((460.0 - (now - since)).clamp(30.0, 460.0)) as u64;
                    tooltip_wait_ms = Some(tooltip_wait_ms.map_or(w, |cur| cur.min(w)));
                    false
                }
            }
            None => {
                self.tooltip_hover = None;
                false
            }
        };
        let tip_target = if tip_ready { 1.0 } else { 0.0 };
        self.tooltip_alpha = model::step_opacity(
            self.tooltip_alpha,
            tip_target,
            dt,
            if tip_target > 0.5 { 140.0 } else { 100.0 },
            false,
        );
        if self.tooltip_alpha <= 0.008 && !tip_ready {
            self.tooltip_last = None;
        }
        let tooltip_animating = (self.tooltip_alpha - tip_target).abs() > 0.005;
        if let Some(h) = tip_hit.filter(|_| tip_ready) {
            if let Some(rect) = self.hot.iter().find(|(k, _)| *k == h).map(|(_, r)| *r) {
                let label: Option<String> = match h {
                    Hot::WindowModeToggle => Some(if self.mode_bar_open { "收起形态条" } else { "窗口形态" }.into()),
                    Hot::WindowModeDesktop => Some(if self.children.desktop_child.is_some() { "关闭桌面歌词" } else { "开启桌面歌词" }.into()),
                    Hot::WindowModeWallpaper => Some(if self.wp.active { "退出壁纸模式" } else { "进入壁纸模式" }.into()),
                    Hot::WindowPin => Some(if self.always_on_top { "取消置顶" } else { "窗口置顶" }.into()),
                    Hot::AlbumReturn => Some("回到迷你".into()),
                    Hot::IslandCoverRestore => Some("显示封面".into()),
                    Hot::TranslateToggle => Some(
                        if !self.has_any_translation() {
                            "当前歌词暂无译文"
                        } else if self.display.show_translation {
                            "隐藏译文"
                        } else {
                            "显示译文"
                        }
                        .into(),
                    ),
                    Hot::LyricsToggle => Some(if self.lyrics_hidden() { "显示歌词" } else { "隐藏歌词" }.into()),
                    Hot::Fold => Some(if render_mode == Mode::Mini { "展开歌词" } else { "收起为迷你模式" }.into()),
                    Hot::PickerSearchOpen => Some("手动搜索歌词".into()),
                    Hot::PickerImport => Some("导入本地歌词".into()),
                    Hot::PickerRefresh => Some("重新匹配词源".into()),
                    Hot::SyncReset => Some("点击归零".into()),
                    Hot::Candidate(i) => {
                        let is_media = self.more_dock_page
                            == crate::player::ui_v2::more_menu::MoreDockPage::Media;
                        dock_candidates.get(i).and_then(|e| {
                            crate::player::ui_v2::more_menu::entry_tooltip_text(e, is_media)
                        })
                    }
                    _ => None,
                };
                if let Some(lbl) = label {
                    self.tooltip_last = Some((lbl, rect));
                }
            }
        }
        let tooltip = if self.tooltip_alpha > 0.01 {
            self.tooltip_last
                .as_ref()
                .map(|(lbl, rect)| (lbl.clone(), *rect, self.tooltip_alpha))
        } else {
            None
        };

        // Main-window refined toast lifecycle
        let toast_active = self.toast.as_ref().is_some_and(|(_, until)| now < *until);
        let toast_target = if toast_active { 1.0 } else { 0.0 };
        self.toast_alpha = model::step_opacity(
            self.toast_alpha,
            toast_target,
            dt,
            if toast_target > 0.5 { 140.0 } else { 240.0 },
            false,
        );
        if !toast_active && self.toast_alpha <= 0.004 {
            self.toast = None;
        }
        let toast_animating = (self.toast_alpha - toast_target).abs() > 0.004 || toast_active;
        let toast = self
            .toast
            .as_ref()
            .filter(|_| self.toast_alpha > 0.008 && !self.wp.active && self.settings_host.is_none())
            .map(|(msg, _)| (msg.clone(), self.toast_alpha));

        FrameOverlays {
            seek_preview_tip,
            tooltip,
            toast,
            tooltip_wait_ms,
            tooltip_animating,
            toast_animating,
        }
    }
}
