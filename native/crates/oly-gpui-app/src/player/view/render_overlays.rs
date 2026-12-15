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
        now: f64,
        dt: f64,
    ) -> FrameOverlays {
        // Progress bar hover/drag time preview bubble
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
                let tip_a = if dragging { 1.0 } else { prog_fb.hover.clamp(0.0, 1.0) };
                if tip_a > 0.04 {
                    let ax = chrome.progress.x + chrome.progress.w * frac;
                    Some((
                        chrome::format_time_mmss(frac as f64 * self.duration_ms),
                        Box4::new(ax - 1.0, chrome.progress.y - 2.0, 2.0, chrome.progress.h),
                        tip_a,
                    ))
                } else {
                    None
                }
            } else {
                None
            }
        } else {
            None
        };

        // Main-window icon-only button hover tooltip (450ms delay, smooth fade)
        let tip_hit = if !self.wp.active
            && self.settings_host.is_none()
            && !self.settings.open
            && !self.tool.panels().any_open()
            && self.pressed.is_none()
        {
            self.cursor
                .and_then(|(mx, my)| pointer_hit(&self.hot, &self.panel_bounds, mx, my))
                .filter(|h| {
                    matches!(
                        h,
                        Hot::WindowPin
                            | Hot::AlbumReturn
                            | Hot::LyricsToggle
                            | Hot::Fold
                    )
                })
        } else {
            None
        };
        let mut tooltip_wait_ms: Option<u64> = None;
        let tip_ready = match tip_hit {
            Some(h) => {
                let since = match self.tooltip_hover {
                    Some((prev, t)) if prev == h => t,
                    _ => {
                        self.tooltip_hover = Some((h, now));
                        now
                    }
                };
                if now - since >= 450.0 {
                    true
                } else {
                    tooltip_wait_ms = Some(((460.0 - (now - since)).clamp(30.0, 460.0)) as u64);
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
        let tooltip_animating = (self.tooltip_alpha - tip_target).abs() > 0.005;
        let tooltip = if self.tooltip_alpha > 0.01 {
            tip_hit.and_then(|h| {
                let rect = self.hot.iter().find(|(k, _)| *k == h).map(|(_, r)| *r)?;
                let label = match h {
                    Hot::WindowPin => if self.always_on_top { "取消置顶" } else { "窗口置顶" },
                    Hot::AlbumReturn => "返回歌词",
                    Hot::LyricsToggle => if self.lyrics_hidden() { "显示歌词" } else { "隐藏歌词" },
                    Hot::Fold => if render_mode == Mode::Mini { "展开歌词" } else { "收起为迷你模式" },
                    _ => return None,
                };
                Some((label.to_string(), rect, self.tooltip_alpha))
            })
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
