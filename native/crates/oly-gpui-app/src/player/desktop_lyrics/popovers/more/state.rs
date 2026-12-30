use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::player::desktop_lyrics) enum PaletteDrag {
    Sv,
    Hue,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) enum DesktopDockPage {
    #[default]
    Root,
    Orient,
    Sync,
    Style,
    Lyrics,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum DockHit {
    Close,
    Back,
    RootOrient,
    RootSync,
    RootStyle,
    RootLyrics,
    RootCloseDesktop,
    OrientSeg(usize),
    SyncMinus,
    SyncReset,
    SyncPlus,
    FontMinus,
    FontPlus,
    LinesSeg(usize),
    AutoScroll,
    ColorPill,
    Candidate(usize),
    ScrollPrev,
    ScrollNext,
    PickFolder,
    AiTranslate,
    Search,
    Import,
    Refresh,
}

/// Concentric Liquid Glass capsule dock for Desktop Lyrics, unified 1:1 with Main Window `MoreDock`:
/// - `Root`: `[ × | 方向 | 同步 | 样式 | 词源 | 退出 ]`
/// - `Orient`: `[ < | [ 横排 | 竖排 | 任务栏 ] ]` (`SegmentedLens`)
/// - `Sync`: `[ < | [ −  0ms  + ] ]`
/// - `Style`: `[ < | [ − 42px + ] | [ 1行 | 2行 | 3行 ] | 长句滚动 | ● 颜色 ]`
/// - `Lyrics`: `[ < | QQ | 酷狗 | Apple | 网易云 | LRCLIB | (✦智译) | 🔍 + ↻ ]`
pub(in crate::player::desktop_lyrics) struct DesktopMorePopover {
    pub(super) bridge: Arc<SharedDesktopBridge>,
    pub(super) host: crate::player::ui_v2::SidecarPopoverHost,
    pub(super) page: DesktopDockPage,
    pub(super) orient_lens: chrome::SegmentedLens,
    pub(super) lines_lens: chrome::SegmentedLens,
    pub(super) orient_track: Box4,
    pub(super) lines_track: Box4,
    pub(super) lyrics_scroll_x: Spring,
    pub(super) lyrics_max_scroll_x: f32,
    pub(super) lyrics_strip_rect: Option<Box4>,
    pub(super) lyrics_strip_drag: Option<(f32, f32, bool)>,
    pub(super) refresh_angle: f32,
    pub(super) refresh_spinning: bool,
    pub(super) feedback: HashMap<DockHit, Feedback>,
    pub(super) elastics: HashMap<DockHit, Elastic>,
    pub(super) press_gesture: PressGesture,
    pub(super) pressed_hit: Option<DockHit>,
    pub(super) pressed_candidate: Option<(String, String, usize)>,
    pub(super) sync_repeat: oly_ui::interaction::StepperRepeat,
    pub(super) font_repeat: oly_ui::interaction::StepperRepeat,
    pub(super) keep_open_for_dialog: bool,
    pub(super) card_rect: Box4,
    pub(super) cursor: Option<(f32, f32)>,
    pub(super) hits: Vec<(DockHit, Box4)>,
}

impl DesktopMorePopover {
    pub(in crate::player::desktop_lyrics) fn new(
        bridge: Arc<SharedDesktopBridge>,
        cx: &mut Context<Self>,
    ) -> Self {
        let snap = bridge.read_snapshot();
        let host = crate::player::ui_v2::SidecarPopoverHost::new(
            snap.display.desktop_refraction,
            cx.focus_handle(),
        );
        let mut lyrics_scroll_x = Spring::new(0.0);
        lyrics_scroll_x.update_params(SpringParams::new(240.0, 26.0));
        let mut font_repeat = oly_ui::interaction::StepperRepeat::default();
        font_repeat.shift_multiplier = 3;
        Self {
            bridge,
            host,
            page: DesktopDockPage::Root,
            orient_lens: chrome::SegmentedLens::default(),
            lines_lens: chrome::SegmentedLens::default(),
            orient_track: Box4::default(),
            lines_track: Box4::default(),
            lyrics_scroll_x,
            lyrics_max_scroll_x: 0.0,
            lyrics_strip_rect: None,
            lyrics_strip_drag: None,
            refresh_angle: 0.0,
            refresh_spinning: false,
            feedback: HashMap::new(),
            elastics: HashMap::new(),
            press_gesture: PressGesture::default(),
            pressed_hit: None,
            pressed_candidate: None,
            sync_repeat: oly_ui::interaction::StepperRepeat::default(),
            font_repeat,
            keep_open_for_dialog: false,
            card_rect: Box4::new(0.0, 0.0, DESKTOP_MORE_ROOT_W, DESKTOP_MORE_ROOT_H),
            cursor: None,
            hits: Vec::new(),
        }
    }

    pub(super) fn desired_card_size(&self, snap: &DesktopSnapshot, cfg: &DesktopLyricsConfig) -> (f32, f32) {
        match self.page {
            DesktopDockPage::Root => (DESKTOP_MORE_ROOT_W, DESKTOP_MORE_ROOT_H),
            DesktopDockPage::Orient => (ORIENT_W, COMPACT_H),
            DesktopDockPage::Sync => (SYNC_W, COMPACT_H),
            DesktopDockPage::Style => (
                if cfg.orientation == DesktopOrientation::Taskbar {
                    TASKBAR_STYLE_W
                } else {
                    STYLE_W
                },
                COMPACT_H,
            ),
            DesktopDockPage::Lyrics => {
                let (has_track, show_ai) =
                    standalone_lyrics_flags(&snap.track_title, &snap.candidates);
                let w = standalone_lyrics_card_width(snap.candidates.len(), has_track, show_ai);
                (w, LYRICS_H)
            }
        }
    }

    pub(super) fn clear_press(&mut self) {
        self.pressed_hit = None;
        self.pressed_candidate = None;
        self.lyrics_strip_drag = None;
        self.sync_repeat.cancel();
        self.font_repeat.cancel();
        self.orient_lens.end_drag();
        self.lines_lens.end_drag();
        self.press_gesture.cancel();
    }

    pub(super) fn set_page(&mut self, next: DesktopDockPage, window: &mut Window, cx: &mut Context<Self>) {
        if self.page == next {
            return;
        }
        if self.page == DesktopDockPage::Style {
            self.bridge.dispatch_popover(PopoverAction::CloseColorPopover, window, cx);
        }
        if self.page == DesktopDockPage::Lyrics {
            self.bridge.dispatch_popover(PopoverAction::CloseLyricsPicker, window, cx);
        }
        self.page = next;
        self.lyrics_scroll_x.set_position(0.0);
        self.lyrics_scroll_x.set_target_position(0.0);
        self.orient_lens.reset();
        self.lines_lens.reset();
        self.clear_press();
        let snap = self.bridge.read_snapshot();
        let cfg = self.bridge.read_cfg();
        let (cw, ch) = self.desired_card_size(&snap, &cfg);
        self.host.resize_anchored(window, cx, cw, ch, DockAnchorAlign::Center);
    }

    pub(super) fn commit_segmented_release(
        &mut self,
        x: f32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match self.pressed_hit {
            Some(DockHit::OrientSeg(initial)) => {
                self.pressed_hit = None;
                let slot = if self.orient_track.w > 1.0 {
                    self.orient_lens
                        .slot_at_release(self.orient_track.x, self.orient_track.w, 3, x)
                } else {
                    initial
                };
                self.orient_lens.end_drag();
                self.press_gesture.cancel();
                let orient = match slot {
                    0 => DesktopOrientation::Horizontal,
                    1 => DesktopOrientation::Vertical,
                    _ => DesktopOrientation::Taskbar,
                };
                if self.bridge.read_cfg().orientation != orient {
                    self.bridge
                        .dispatch_popover(PopoverAction::SetOrientation(orient), window, cx);
                }
                true
            }
            Some(DockHit::LinesSeg(initial)) => {
                self.pressed_hit = None;
                let slot = if self.lines_track.w > 1.0 {
                    self.lines_lens
                        .slot_at_release(self.lines_track.x, self.lines_track.w, 3, x)
                } else {
                    initial
                };
                self.lines_lens.end_drag();
                self.press_gesture.cancel();
                self.bridge.dispatch_popover(
                    PopoverAction::SetDisplayLines((slot + 1) as u8),
                    window,
                    cx,
                );
                true
            }
            _ => false,
        }
    }

    pub(super) fn card_screen_rect(&self, window: &Window) -> Box4 {
        let wb = window.bounds();
        Box4::new(
            f32::from(wb.origin.x) + self.card_rect.x,
            f32::from(wb.origin.y) + self.card_rect.y,
            self.card_rect.w,
            self.card_rect.h,
        )
    }
}

