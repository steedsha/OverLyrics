use super::*;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PickerOwner {
    Desktop,
    Wallpaper,
}

#[derive(Clone, Debug, Default)]
pub struct ManualSearchUiState {
    pub open: bool,
    pub owner: Option<PickerOwner>,
    pub field: oly_ui::text_input::TextFieldState,
    pub prefill_untouched: bool,
    pub focused: bool,
    pub track_key: String,
}

#[derive(Clone, Debug)]
pub(in crate::player) struct DesktopSnapshot {
    pub playing: bool,
    pub track_key: String,
    pub track_title: String,
    pub track_artist: String,
    pub display: Display,
    pub position_ms: f64,
    pub duration_ms: f64,
    pub sampled_at: Instant,
    pub active_row: Option<Row>,
    pub active_row_index: Option<usize>,
    pub rows: Arc<Vec<Row>>,
    pub doc_rev: u64,
    pub rows_rev: u64,
    pub interlude_range: Option<(f64, f64)>,
    pub sync_offset_ms: i64,
    pub volume_pct: f64,
    pub volume_enabled: bool,
    pub volume_status: String,
    pub volume_label: String,
    pub candidates: Arc<Vec<PickerEntry>>,
    pub refresh_searching: bool,
    pub manual_search_prefill: String,
    pub manual_search_entries: Arc<Vec<PickerEntry>>,
    pub manual_search_searching: bool,
    pub manual_search_submitted: bool,
    pub desktop_lyrics_active: bool,
}

impl Default for DesktopSnapshot {
    fn default() -> Self {
        Self {
            playing: false,
            track_key: String::new(),
            track_title: String::new(),
            track_artist: String::new(),
            display: Display::default(),
            position_ms: 0.0,
            duration_ms: 0.0,
            sampled_at: Instant::now(),
            active_row: None,
            active_row_index: None,
            rows: Arc::new(Vec::new()),
            doc_rev: 0,
            rows_rev: 0,
            interlude_range: None,
            sync_offset_ms: 0,
            volume_pct: 100.0,
            volume_enabled: true,
            volume_status: "100%".into(),
            volume_label: "播放器内部音量".into(),
            candidates: Arc::new(Vec::new()),
            refresh_searching: false,
            manual_search_prefill: String::new(),
            manual_search_entries: Arc::new(Vec::new()),
            manual_search_searching: false,
            manual_search_submitted: false,
            desktop_lyrics_active: false,
        }
    }
}

#[derive(Clone, Debug)]
pub enum DesktopCommand {
    Prev,
    PlayPause,
    Next,
    SeekMs(f64),
    SyncNudge(i64),
    OpenVolume,
    SetVolumePct(f64),
    PickCandidate {
        source: String,
        id: String,
        candidate_index: usize,
        fallback_index: usize,
    },
    ToggleSmartTranslation {
        key: String,
        fallback_index: usize,
    },
    ClearSmartTranslation,
    RefreshLyrics,
    ImportLyrics,
    ImportLyricPath(std::path::PathBuf),
    PickLyricsFolder,
    SetLyricsFolder(std::path::PathBuf),
    DeleteCustomLyric(String),
    SubmitManualSearch(String),
    PickManualSearchCandidate {
        source: String,
        id: String,
        fallback_index: usize,
    },
    ClearManualSearch,
    Close,
    SaveConfig(DesktopLyricsConfig),
    SetLyricEngine(crate::player::model::LyricEngine),
}

#[derive(Clone, Debug)]
pub enum PopoverAction {
    SetOrientation(DesktopOrientation),
    FontDelta(f32),
    SetColor(u32),
    ToggleAutoScroll,
    SetDisplayLines(u8),
    OpenOrientPopover(Box4, f32, bool),
    CloseOrientPopover,
    OpenDisplayPopover(Box4, f32, bool),
    CloseDisplayPopover,
    OpenColorPopover(Box4, f32, bool),
    CloseColorPopover,
    SetLyricEngine(crate::player::model::LyricEngine),
    OpenLyricsPicker(Box4),
    ResizeLyricsPicker { focus: bool },
    CloseLyricsPicker,
    DismissCascadeIfInactive,
    CloseDesktop,
}

#[derive(Default)]
pub struct SharedDesktopBridge {
    snapshot: Mutex<Arc<DesktopSnapshot>>,
    commands: Mutex<Vec<DesktopCommand>>,
    cfg: Mutex<DesktopLyricsConfig>,
    manual_search_ui: Mutex<ManualSearchUiState>,
    popover_actions: Mutex<Vec<PopoverAction>>,
    owner: Mutex<Option<WeakEntity<DesktopLyricsView>>>,
    pub orient_popover_open: AtomicBool,
    pub orient_popover_side: AtomicI8,
    pub display_popover_open: AtomicBool,
    pub display_popover_side: AtomicI8,
    pub color_popover_open: AtomicBool,
    /// `0` = closed, `1` = opened on right side, `-1` = opened on left side.
    pub color_popover_side: AtomicI8,
    pub picker_popover_open: AtomicBool,
    volume_closed_ms: std::sync::atomic::AtomicU64,
    more_closed_ms: std::sync::atomic::AtomicU64,
    orient_closed_ms: std::sync::atomic::AtomicU64,
    display_closed_ms: std::sync::atomic::AtomicU64,
    color_closed_ms: std::sync::atomic::AtomicU64,
    picker_closed_ms: std::sync::atomic::AtomicU64,
    wallpaper_more_closed_ms: std::sync::atomic::AtomicU64,
}

fn monotonic_ms() -> u64 {
    static START: std::sync::OnceLock<Instant> = std::sync::OnceLock::new();
    START.get_or_init(Instant::now).elapsed().as_millis() as u64 + 1
}

impl SharedDesktopBridge {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    fn mark_closed(slot: &std::sync::atomic::AtomicU64) {
        slot.store(monotonic_ms(), Ordering::SeqCst);
    }

    fn clear_closed(slot: &std::sync::atomic::AtomicU64) {
        slot.store(0, Ordering::SeqCst);
    }

    fn take_recently_closed(slot: &std::sync::atomic::AtomicU64, window_ms: u64) -> bool {
        let stamped = slot.load(Ordering::SeqCst);
        if stamped == 0 {
            return false;
        }
        let recent = monotonic_ms().saturating_sub(stamped) <= window_ms;
        if recent {
            slot.store(0, Ordering::SeqCst);
        }
        recent
    }

    pub fn mark_volume_closed(&self) {
        Self::mark_closed(&self.volume_closed_ms);
    }

    pub fn clear_volume_closed(&self) {
        Self::clear_closed(&self.volume_closed_ms);
    }

    pub fn mark_more_closed(&self) {
        Self::mark_closed(&self.more_closed_ms);
    }

    pub fn clear_more_closed(&self) {
        Self::clear_closed(&self.more_closed_ms);
    }

    pub fn mark_orient_closed(&self) {
        self.orient_popover_open.store(false, Ordering::SeqCst);
        self.orient_popover_side.store(0, Ordering::SeqCst);
        Self::mark_closed(&self.orient_closed_ms);
    }

    pub fn mark_display_closed(&self) {
        self.display_popover_open.store(false, Ordering::SeqCst);
        self.display_popover_side.store(0, Ordering::SeqCst);
        Self::mark_closed(&self.display_closed_ms);
    }

    pub fn mark_color_closed(&self) {
        self.color_popover_open.store(false, Ordering::SeqCst);
        self.color_popover_side.store(0, Ordering::SeqCst);
        Self::mark_closed(&self.color_closed_ms);
    }

    pub fn clear_color_closed(&self) {
        self.color_popover_open.store(false, Ordering::SeqCst);
        self.color_popover_side.store(0, Ordering::SeqCst);
        Self::clear_closed(&self.color_closed_ms);
    }

    pub fn mark_picker_closed(&self) {
        self.picker_popover_open.store(false, Ordering::SeqCst);
        Self::mark_closed(&self.picker_closed_ms);
    }

    pub fn clear_picker_closed(&self) {
        self.picker_popover_open.store(false, Ordering::SeqCst);
        Self::clear_closed(&self.picker_closed_ms);
    }

    pub fn mark_wallpaper_more_closed(&self) {
        Self::mark_closed(&self.wallpaper_more_closed_ms);
    }

    pub fn clear_wallpaper_more_closed(&self) {
        Self::clear_closed(&self.wallpaper_more_closed_ms);
    }

    pub fn was_volume_recently_closed(&self) -> bool {
        Self::take_recently_closed(&self.volume_closed_ms, 260)
    }

    pub fn was_more_recently_closed(&self) -> bool {
        Self::take_recently_closed(&self.more_closed_ms, 260)
    }

    pub fn was_orient_recently_closed(&self) -> bool {
        Self::take_recently_closed(&self.orient_closed_ms, 260)
    }

    pub fn was_display_recently_closed(&self) -> bool {
        Self::take_recently_closed(&self.display_closed_ms, 260)
    }

    pub fn was_color_recently_closed(&self) -> bool {
        Self::take_recently_closed(&self.color_closed_ms, 260)
    }

    pub fn was_picker_recently_closed(&self) -> bool {
        Self::take_recently_closed(&self.picker_closed_ms, 260)
    }

    pub fn was_wallpaper_more_recently_closed(&self) -> bool {
        Self::take_recently_closed(&self.wallpaper_more_closed_ms, 260)
    }

    pub fn push(&self, cmd: DesktopCommand) {
        self.commands
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(cmd);
    }

    pub fn has_pending(&self) -> bool {
        !self.commands.lock().unwrap_or_else(|e| e.into_inner()).is_empty()
            || !self
                .popover_actions
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .is_empty()
    }

    pub fn drain_commands(&self) -> Vec<DesktopCommand> {
        let mut q = self.commands.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *q)
    }

    pub fn set_owner(&self, owner: WeakEntity<DesktopLyricsView>) {
        *self.owner.lock().unwrap_or_else(|e| e.into_inner()) = Some(owner);
    }

    pub fn push_popover(&self, act: PopoverAction) {
        self.popover_actions
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(act);
    }

    /// Queues a popover action and immediately wakes `DesktopLyricsView` via `window.defer`
    /// so cascading menus never wait on the 120ms idle poll timer.
    pub fn dispatch_popover(&self, act: PopoverAction, window: &mut Window, cx: &mut App) {
        self.push_popover(act);
        let owner = self.owner.lock().unwrap_or_else(|e| e.into_inner()).clone();
        if let Some(owner) = owner {
            window.defer(cx, move |_, cx| {
                if let Some(view) = owner.upgrade() {
                    view.update(cx, |_, cx| cx.notify());
                }
            });
        }
    }

    pub fn drain_popover(&self) -> Vec<PopoverAction> {
        let mut q = self
            .popover_actions
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut *q)
    }

    pub fn set_cfg(&self, cfg: DesktopLyricsConfig) {
        *self.cfg.lock().unwrap_or_else(|e| e.into_inner()) = cfg;
    }

    pub fn read_cfg(&self) -> DesktopLyricsConfig {
        self.cfg.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub(in crate::player) fn update_snapshot(&self, snap: DesktopSnapshot) {
        *self.snapshot.lock().unwrap_or_else(|e| e.into_inner()) = Arc::new(snap);
    }

    pub(in crate::player) fn read_snapshot(&self) -> Arc<DesktopSnapshot> {
        Arc::clone(&self.snapshot.lock().unwrap_or_else(|e| e.into_inner()))
    }

    pub fn with_manual_search<R>(&self, f: impl FnOnce(&ManualSearchUiState) -> R) -> R {
        let g = self.manual_search_ui.lock().unwrap_or_else(|e| e.into_inner());
        f(&g)
    }

    pub fn with_manual_search_mut<R>(&self, f: impl FnOnce(&mut ManualSearchUiState) -> R) -> R {
        let mut g = self.manual_search_ui.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut g)
    }

    pub fn is_manual_search_open(&self) -> bool {
        self.with_manual_search(|ms| ms.open)
    }

    pub fn reset_manual_search_ui(&self) {
        self.with_manual_search_mut(|ms| {
            ms.open = false;
            ms.owner = None;
            ms.focused = false;
            ms.prefill_untouched = false;
            ms.field.clear();
        });
    }

    pub fn reset_manual_search_ui_if_owned(&self, owner: PickerOwner) -> bool {
        self.with_manual_search_mut(|ms| {
            if !ms.open || ms.owner != Some(owner) {
                return false;
            }
            ms.open = false;
            ms.owner = None;
            ms.focused = false;
            ms.prefill_untouched = false;
            ms.field.clear();
            true
        })
    }
}
