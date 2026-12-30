use super::*;

/// Where the experiment's playback numbers come from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Source {
    /// A frozen fixture replayed on the wall clock. Nothing is written to any
    /// real player, and the chrome says so.
    Replay,
    /// Real session, online lyrics and guarded user transport commands.
    Live,
}

/// Frame input that comes from the process arguments rather than the UI.
#[derive(Clone, Debug)]
pub struct ViewConfig {
    pub fixture: Option<PathBuf>,
    pub motion: Option<PathBuf>,
    pub cover: Option<PathBuf>,
    pub seconds: Option<u64>,
    pub evidence_dir: Option<PathBuf>,
    pub scale: f32,
    pub source: Source,
    /// Runs the scripted interaction pass instead of waiting for a pointer.
    /// Only the QA harness sets this; a normal run leaves it `None` and the
    /// player reacts to nothing but real input.
    pub scenario: Option<String>,
    /// An offscreen capture for viewports a screen grab cannot reach. The
    /// player freezes the replay clock at `capture_at_ms`, lets one full frame
    /// paint, then renders that frame's scene to a texture and writes a PNG
    /// here. Needs the `qa-capture` feature, which is what exposes
    /// `Window::render_to_image`.
    pub capture_rgba: Option<PathBuf>,
    pub capture_at_ms: Option<f64>,
    /// Pins the replay clock to this media time and pauses. The side-by-side
    /// stills compare the same song at the same instant, so the QA harness
    /// freezes instead of hoping two runs stop on the same frame.
    pub freeze_ms: Option<f64>,
    /// Starts the player directly in Mini mode (380x176) on normal launch.
    pub start_mini: bool,
    /// Optional autostart launch mode (`window`, `mini`, `album`, `wallpaper`, `tray`, `desktop`).
    pub start_mode: Option<String>,
    /// True for the child settings sidecar window (skips GPU background/font reload).
    pub settings_only: bool,
}

impl Default for ViewConfig {
    fn default() -> Self {
        Self {
            fixture: None,
            motion: None,
            cover: None,
            seconds: None,
            evidence_dir: None,
            scale: 1.0,
            source: Source::Replay,
            scenario: None,
            capture_rgba: None,
            capture_at_ms: None,
            freeze_ms: None,
            start_mini: false,
            start_mode: None,
            settings_only: false,
        }
    }
}

/// One scripted interaction step.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) enum Act {
    HoverLyric,
    SettingsShot(bool),BackgroundShot(u8),FocusAway,FrameSample,FrameRate,VersionProbe,
    LensDragStart(u8),LensDragMove(u8),LensDragEnd,LensShot(&'static str),
    DetailsMode,DetailsShortcut,DetailsProbe,DetailsDrag,DetailsColor,DetailsColorProbe,DetailsClose,DetailsClosed,
    SetMode(u8),
    ProbeBounds(bool, f32, f32),
    Wheel(i32),
    Pause,
    Resume,
    ThumbDrag(i32),
    ThumbDown,
    ThumbMove(i32),
    ThumbUp,
    OpenMore,
    MoreRow(u8),
    Pick(usize),
    OpenVolume,
    Volume(f64),
    ToggleTranslation,
    ToggleBreak,
    ClosePanels,
    Resize(u32, u32),
}

/// The scripted interaction pass.
///
/// The delivery recording has to show the real code paths reacting, so every
/// step calls the same entry point the pointer or keyboard listener calls
/// (`on_scroll`, `on_down`, `on_drag`, `on_key`) and hits the same rects the
/// frame paints. Setting state fields directly would produce a video that
/// proves nothing about the wiring.
#[derive(Default)]
pub(super) struct Scenario {
    pub(super) steps: Vec<(f64, Act)>,
    pub(super) next: usize,
    pub(super) last_step: Option<(f64,f64)>,
}

impl Scenario {
    // Preserve each scheduled gap even after slow startup/GPU warm-up. Never
    // batch a menu open and its hit-test into one unpainted frame.
    pub(super) fn take_due(&mut self, now:f64)->Option<Act>{
        let (at,act)=*self.steps.get(self.next)?;
        let (elapsed,gap)=self.last_step.map(|(prev,wall)|(now-wall,at-prev)).unwrap_or((now,at));
        if elapsed<gap{return None;}
        self.next+=1;self.last_step=Some((at,now));Some(act)
    }
    pub(super) fn elapsed(&self,now:f64)->f64{self.last_step.map(|(planned,real)|now-real+planned).unwrap_or(now)}
    pub(super) fn named(name: &str) -> Option<Self> {
        if name=="settings-split"{return Some(Self{steps:vec![(100.,Act::OpenMore),(300.,Act::MoreRow(3)),(850.,Act::SettingsShot(false)),(1000.,Act::OpenMore),(1200.,Act::MoreRow(4)),(1750.,Act::SettingsShot(true)),(1900.,Act::ClosePanels),(2100.,Act::OpenMore),(2300.,Act::MoreRow(3)),(2900.,Act::VersionProbe)],next:0,last_step:None});}
        if name=="lens-drag"{return Some(Self{steps:vec![(100.,Act::OpenMore),(450.,Act::LensDragStart(0)),(520.,Act::LensDragMove(0)),(720.,Act::LensShot("more-drag.png")),(780.,Act::LensDragEnd),(900.,Act::MoreRow(4)),(1400.,Act::LensDragStart(1)),(1460.,Act::LensDragMove(1)),(1680.,Act::LensShot("app-drag-translate.png")),(1740.,Act::LensDragEnd),(1900.,Act::LensShot("app-translate-rest.png"))],next:0,last_step:None});}
        if name=="background-focus"{return Some(Self{steps:vec![(600.,Act::BackgroundShot(1)),(1400.,Act::BackgroundShot(2)),(1600.,Act::FocusAway),(1900.,Act::FrameSample),(3100.,Act::FrameRate)],next:0,last_step:None});}
        if name=="lyric-hover" {return Some(Self{steps:vec![(0.,Act::HoverLyric)],next:0,last_step:None});}
        if name=="settings-corners"{return Some(Self{steps:vec![(100.,Act::DetailsMode),(250.,Act::OpenMore),(500.,Act::MoreRow(4)),(1200.,Act::DetailsProbe)],next:0,last_step:None});}
        if name=="fullscreen-roundtrip"{
            return Some(Self{steps:vec![
                (100.,Act::SetMode(3)),
                (600.,Act::ProbeBounds(true,0.,0.)),
                (700.,Act::SetMode(2)),
                (1200.,Act::ProbeBounds(false,1272.,843.)),
                (1300.,Act::SetMode(1)),
                (1900.,Act::ProbeBounds(false,380.,650.)),
                (2000.,Act::SetMode(3)),
                (2500.,Act::ProbeBounds(true,0.,0.)),
                (2600.,Act::SetMode(2)),
                (3200.,Act::ProbeBounds(false,1272.,843.)),
                (3300.,Act::SetMode(3)),
                (3700.,Act::ProbeBounds(true,0.,0.)),
                (3800.,Act::SetMode(1)),
                (4700.,Act::ProbeBounds(false,380.,650.)),
            ],next:0,last_step:None});
        }
        if name=="compact-details"{return Some(Self{steps:vec![(100.,Act::DetailsMode),(250.,Act::OpenMore),(500.,Act::MoreRow(4)),(1200.,Act::DetailsProbe),(1600.,Act::DetailsDrag),(1750.,Act::DetailsColor),(2050.,Act::DetailsColorProbe),(2300.,Act::DetailsClose),(3100.,Act::DetailsClosed),(3200.,Act::DetailsShortcut),(3800.,Act::DetailsProbe),(4000.,Act::DetailsClose),(4600.,Act::DetailsClosed)],next:0,last_step:None});}
        if name=="scrollbar" {return Some(Self{steps:vec![(100.,Act::Pause),(200.,Act::ThumbDown),(700.,Act::ThumbMove(45)),(12000.,Act::ThumbUp)],next:0,last_step:None});}
        if name == "liquid" {
            return Some(Self {steps:vec![
                (100.0,Act::Pause),(500.0,Act::OpenMore),(570.0,Act::OpenMore),(620.0,Act::OpenMore),
                (1100.0,Act::ToggleTranslation),(1160.0,Act::ToggleTranslation),(1600.0,Act::MoreRow(4)),
                (2300.0,Act::OpenVolume),(2700.0,Act::ClosePanels),(2780.0,Act::OpenVolume),
                (3500.0,Act::ClosePanels),(4100.0,Act::OpenMore),(4800.0,Act::ClosePanels),
            ],next:0,last_step:None});
        }
        if name != "interaction" {
            return None;
        }
        let mut steps = Vec::new();
        let mut at = |ms: f64, act: Act| steps.push((ms, act));
        // The automatic per-word sweep runs first, untouched.
        at(6_000.0, Act::Pause);
        at(8_000.0, Act::Resume);
        // A fast wheel burst in both directions. The engine's own debounce and
        // resume window decide what the picture does; nothing here forces it.
        for i in 0..10 {
            at(10_000.0 + i as f64 * 55.0, Act::Wheel(240));
        }
        for i in 0..10 {
            at(11_200.0 + i as f64 * 55.0, Act::Wheel(-240));
        }
        // One thumb drag each way, off the painted scrollbar thumb.
        at(13_000.0, Act::ThumbDrag(-220));
        at(13_900.0, Act::ThumbDrag(140));
        // Panels, in the order the report lists them.
        at(15_200.0, Act::OpenMore);
        at(16_000.0, Act::MoreRow(3));
        at(16_800.0, Act::Pick(1));
        at(17_600.0, Act::OpenVolume);
        at(18_200.0, Act::Volume(35.0));
        at(19_000.0, Act::ClosePanels);
        // Typography toggles, both back to their starting value so the end of
        // the clip is comparable with the start.
        at(19_400.0, Act::ToggleTranslation);
        at(20_400.0, Act::ToggleTranslation);
        at(21_200.0, Act::ToggleBreak);
        at(22_200.0, Act::ToggleBreak);
        // Resize pressure, then back.
        at(23_000.0, Act::Resize(800, 500));
        at(25_000.0, Act::Resize(1272, 843));
        Some(Self { steps, next: 0, last_step:None })
    }
}

/// A pointer target. Hit rects are computed once per frame by the same code
/// that paints them, so what looks clickable is clickable.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PickerKind {
    Lyrics,
    Media,
    Cover,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Hot {
    Prev,
    Play,
    Next,
    More,
    Volume,
    TranslateToggle,
    LyricsToggle,
    Fold,
    Progress,
    Thumb,
    MoreRow(u8),
    MoreDockClose,
    MoreDockBack,
    MoreDockItem(u8),
    MoreDockScrollPrev,
    MoreDockScrollNext,
    SyncReset,
    DockAiTranslate,
    VolumeTrack,
    Candidate(usize),
    SmartTranslation(usize),
    PickerRefresh,
    PickerImport,
    PickerSearchOpen,
    PickerPickFolder,
    ManualSearchInput,
    ManualSearchSubmit,
    ManualSearchCandidate(usize),
    AlbumEnter,
    AlbumReturn,
    SyncMinus,
    SyncPlus,
    MenuMode(u8),
    SettingsClose,
    SettingsPage(u8),
    SettingSlider(u8),
    SettingChoice(u8),
    DropdownOption(u8),
    ModalCancel,
    ModalSave,
    WindowModeToggle,
    WindowModeItem(u8),
    WindowModeDesktop,
    WindowModeWallpaper,
    WindowPin,
    WindowMinimize,
    WindowFullscreen,
    WindowClose,
    CoverQuickSeg(u8),
    CoverQuickMotion,
    IslandCoverRestore,
    LyricRow(usize),
    PortraitCover,
    PortraitLyricPeek,
    WideCover,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PortraitDragAxis {
    Undecided,
    HorizontalSwipe,
}

#[derive(Clone, Copy, Debug)]
pub(super) struct PortraitDrag {
    pub(super) origin_x: f32,
    pub(super) origin_y: f32,
    pub(super) down_ms: f64,
    pub(super) max_travel: f32,
    pub(super) cover_w: f32,
    pub(super) axis: PortraitDragAxis,
    pub(super) from_peek: bool,
    pub(super) wide_cover: bool,
}

pub(super) fn pointer_hit(hot: &[(Hot,Box4)], panels: &[Box4], x: f32, y: f32) -> Option<Hot> {
    let covered=panels.iter().any(|r| r.contains(x,y));
    hot.iter().rev().find(|(h,r)| r.contains(x,y) && (!covered || matches!(h,Hot::MoreRow(_) | Hot::MoreDockClose | Hot::MoreDockBack | Hot::MoreDockItem(_) | Hot::MoreDockScrollPrev | Hot::MoreDockScrollNext | Hot::SyncReset | Hot::DockAiTranslate | Hot::Candidate(_) | Hot::SmartTranslation(_) | Hot::PickerRefresh | Hot::PickerImport | Hot::PickerSearchOpen | Hot::PickerPickFolder | Hot::ManualSearchInput | Hot::ManualSearchSubmit | Hot::ManualSearchCandidate(_) | Hot::VolumeTrack | Hot::SettingsClose | Hot::SettingsPage(_) | Hot::SettingSlider(_) | Hot::SettingChoice(_) | Hot::DropdownOption(_) | Hot::ModalCancel | Hot::ModalSave | Hot::SyncMinus | Hot::SyncPlus | Hot::MenuMode(_)))).map(|(h,_)| *h)
}

/// The fixed chrome geometry for one frame.
#[derive(Clone, Debug, Default)]
pub(super) struct Chrome {
    pub(super) prev: Box4,
    pub(super) play: Box4,
    pub(super) next: Box4,
    pub(super) more: Box4,
    pub(super) volume: Box4,
    pub(super) translate_toggle: Box4,
    pub(super) lyrics_toggle: Box4,
    pub(super) progress: Box4,
    /// The lyric scrollbar: a thin track down the right edge of the lyric
    /// column and the thumb that reflects the shared scroll offset. It is not
    /// the song progress thumb above — the two measure different axes.
    pub(super) scroll_track: Box4,
    pub(super) scroll_thumb: Box4,
}

impl Chrome {
    /// `scroll` is `(offset, min, max)` from the shared [`ScrollSurface`]. The
    /// lyric scrollbar is the only chrome that depends on it; passing it here
    /// keeps the painted thumb and the draggable rect the same rectangle.
    pub(super) fn build(m: &Metrics, scroll: (f64, f64, f64)) -> Self {
        // Window / Fullscreen transport: symmetric 2 + 3 + 2 around cover center axis:
        // [Volume, More] — [Prev, Play, Next] — [TranslateToggle, LyricsToggle].
        let bar = m.toolbar;
        let s = m.ui_scale;
        let cy = |size: f32| bar.y + (bar.h - size) * 0.5;
        let cx_box = |cx: f32, size: f32| Box4::new(cx - size * 0.5, cy(size), size, size);
        let center_x = bar.x + bar.w * 0.5;
        let transport_step = (bar.w * 0.165).clamp(32.0 * s, 66.0 * s).min((bar.w * 0.24).max(28.0 * s));
        let play = cx_box(center_x, 56.0 * s);
        let prev = cx_box(center_x - transport_step, 44.0 * s);
        let next = cx_box(center_x + transport_step, 44.0 * s);
        let pair_step = (bar.w * 0.105).clamp(28.0 * s, 44.0 * s);
        let volume_cx = (bar.x + 18.0 * s).min(center_x - 32.0 * s);
        let volume = cx_box(volume_cx, 36.0 * s);
        let more_cx = (volume_cx + pair_step).min(center_x - 16.0 * s);
        let more = cx_box(more_cx, 36.0 * s);
        let lyrics_cx = (bar.right() - 18.0 * s).max(center_x + 32.0 * s);
        let lyrics_toggle = cx_box(lyrics_cx, 36.0 * s);
        let translate_cx = (lyrics_cx - pair_step).max(center_x + 16.0 * s);
        let translate_toggle = cx_box(translate_cx, 36.0 * s);

        let mut progress = m.progress;
        progress.h = (18.0 * s).max(12.0);
        if m.cover.w <= 56. && m.cover_meta_top == 22. && m.win_h < 300. {progress.x+=46.;progress.w=(progress.w-92.).max(1.);progress.y+=6.;}
        // The lyric scrollbar hugs the right edge of the lyric column. Its
        // thumb height is the visible fraction of the document, so it grows
        // when a window shows most of the song and shrinks on a long one.
        let scroll_track = Box4::new(
            (m.win_w - 18.0).max(0.0),
            m.lyric_viewport.y + 8.0,
            4.0,
            (m.lyric_viewport.h - 16.0).max(1.0),
        );
        let span = (scroll.2 - scroll.1).max(1.0);
        let view = (m.lyrics.h as f64).max(1.0);
        let track_h = scroll_track.h as f64;
        let thumb_max = (track_h * 0.65).max(16.0_f64.min(track_h));
        let thumb_h = ((view / (span + view)) * track_h)
            .clamp(16.0_f64.min(track_h), thumb_max) as f32;
        // A larger offset means earlier content, which is *up* the document,
        // so the thumb fraction runs from the bottom back to the top.
        let normalised = ((scroll.0 - scroll.1) / span).clamp(0.0, 1.0) as f32;
        let scroll_thumb = Box4::new(
            scroll_track.x - 2.0,
            scroll_track.y + (1.0 - normalised) * (scroll_track.h - thumb_h),
            8.0,
            thumb_h,
        );
        Self {
            prev,
            play,
            next,
            more,
            volume,
            translate_toggle,
            lyrics_toggle,
            progress,
            scroll_track,
            scroll_thumb,
        }
    }
}

/// One row ready to paint.
pub(super) struct PlanRow {
    pub(super) hover_region: Option<(usize, Box4)>,
    pub(super) lines: Arc<RowLines>,
    pub(super) bounds: Box4,
    pub(super) align: paint::LineAlign,
    pub(super) light: RowLight,
    pub(super) translation_alpha: f32,
    pub(super) roman_alpha: f32,
    pub(super) scale: f32,
    pub(super) wrapper: paint::WrapperTransform,
    pub(super) blur: f32,
    pub(super) top: f32,
}

/// Interlude three-dot indicator ready to paint.
pub(super) struct PlanInterlude {
    pub(super) x: f32,
    pub(super) y: f32,
    pub(super) dot_diameter: f32,
    pub(super) dot_gap: f32,
    pub(super) scale: f32,
    pub(super) opacity: f32,
    pub(super) dot_opacities: [f32; 3],
}

/// Bottom credits line ready to paint.
pub(super) struct PlanBottom {
    pub(super) lines: Arc<crate::player::rows::BottomLines>,
    pub(super) x_base: f32,
    pub(super) wrap_width: f32,
    pub(super) align: paint::LineAlign,
    pub(super) top: f32,
    pub(super) alpha: f32,
    pub(super) blur: f32,
}

/// One floating panel ready to paint (`glass: None` renders a DWM-harmonized card without double refraction).
pub(super) struct PlanPanel {
    pub(super) content_alpha: f32,
    pub(super) surface_alpha: f32,
    pub(super) kind: PanelKind,
    pub(super) rect: GlassRect,
    pub(super) glass: Option<crate::player::ui_v2::OverlayGlassHandle>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum PanelKind {
    More,
    MoreTools,
    Volume,
    Picker,
    Settings,
    Thumb,
    SliderLens,
    ButtonLens,
    SegmentedLens,
    TabLens,
    Dropdown,
    Island,
    ModeBar,
    CoverBar,
}

/// Everything the paint pass needs, computed before the closure is built so the
/// paint never reaches back into the entity.
#[derive(Clone, Debug)]
pub(in crate::player) struct PickerEntry {
    pub(in crate::player) title: String,
    pub(in crate::player) subtitle: String,
    pub(in crate::player) timing_badge: Option<&'static str>,
    pub(in crate::player) has_translation: bool,
    pub(in crate::player) language_mismatch: bool,
    pub(in crate::player) smart_translation: bool,
    pub(in crate::player) ai_translated: bool,
    pub(in crate::player) smart_translation_key: String,
    pub(in crate::player) path: PathBuf,
    pub(in crate::player) source: String,
    pub(in crate::player) id: String,
    pub(in crate::player) candidate_index: usize,
    pub(in crate::player) selected: bool,
}
pub(in crate::player) const VERSION_ROW: f32 = 64.0;

pub(super) fn album_return_rect() -> Box4 {
    Box4::new(10.0, 10.0, 22.0, 22.0)
}

/// Active compact shared-element morph state (`Mini <-> Lyrics`, `Mini <-> Album`, `Album <-> Lyrics`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct CompactMorph {
    pub(super) from: crate::player::transition::WindowShape,
    pub(super) to: crate::player::transition::WindowShape,
    /// Linear transition progress `0.0..=1.0`.
    pub(super) p: f32,
    /// Quintic-eased transition progress `0.0..=1.0`.
    pub(super) t: f32,
    /// `portrait_morph` (`0.0 = Record`, `1.0 = Lyrics`) captured when leaving `Mode::Lyrics`.
    pub(super) start_portrait_morph: f32,
}

impl CompactMorph {
    /// Canonical `0.0 = Mini, 1.0 = Lyrics` blend factor when morphing between Mini and Lyrics.
    pub(super) fn mini_lyrics_t(self) -> Option<f32> {
        use crate::player::transition::WindowShape;
        match (self.from, self.to) {
            (WindowShape::Mini, WindowShape::Lyrics) => Some(self.t),
            (WindowShape::Lyrics, WindowShape::Mini) => Some(1.0 - self.t),
            _ => None,
        }
    }

    /// Canonical `0.0 = Mini, 1.0 = Album` blend factor when morphing between Mini and Album.
    pub(super) fn mini_album_t(self) -> Option<f32> {
        use crate::player::transition::WindowShape;
        match (self.from, self.to) {
            (WindowShape::Mini, WindowShape::Album) => Some(self.t),
            (WindowShape::Album, WindowShape::Mini) => Some(1.0 - self.t),
            _ => None,
        }
    }

    /// Canonical `0.0 = Album, 1.0 = Lyrics` blend factor when morphing between Album and Lyrics.
    pub(super) fn album_lyrics_t(self) -> Option<f32> {
        use crate::player::transition::WindowShape;
        match (self.from, self.to) {
            (WindowShape::Album, WindowShape::Lyrics) => Some(self.t),
            (WindowShape::Lyrics, WindowShape::Album) => Some(1.0 - self.t),
            _ => None,
        }
    }
}

/// Shared title/artist geometry for compact modes (`Mini`, `Lyrics Classic`, `Lyrics Fusion`, `Portrait Record`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct CompactMetaPose {
    pub(super) x: f32,
    pub(super) title_y: f32,
    pub(super) artist_y: f32,
    pub(super) title_w: f32,
    pub(super) artist_w: f32,
    pub(super) title_base_size: f32,
    pub(super) title_scale: f32,
    pub(super) artist_base_size: f32,
    pub(super) artist_scale: f32,
    pub(super) title_weight: f32,
    pub(super) artist_opacity: f32,
    pub(super) shadow_mix: f32,
}

#[allow(clippy::too_many_arguments)]
pub(super) fn compute_compact_meta_pose(
    mode: Mode,
    win_w: f32,
    win_h: f32,
    display: &Display,
    lyrics_fusion_morph: f32,
    portrait_morph: f32,
    window_controls_alpha: f32,
    artist_empty: bool,
    compact_morph: Option<CompactMorph>,
) -> CompactMetaPose {
    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let s = (win_w / 380.0).clamp(0.84, 1.47);
    let lf = lyrics_fusion_morph.clamp(0.0, 1.0);
    let pm = if let Some(cm) = compact_morph {
        if cm.mini_lyrics_t().is_some() {
            cm.start_portrait_morph.clamp(0.0, 1.0)
        } else {
            portrait_morph.clamp(0.0, 1.0)
        }
    } else {
        portrait_morph.clamp(0.0, 1.0)
    };

    // Mini endpoint (fixed 1.0 scale, 56x56 cover at (16, 16)).
    let mini_x = 16.0 + 56.0 + 13.0;
    let mini_ty = 22.0 + if artist_empty { 11.0 } else { 0.0 };
    let mini_ay = 22.0 + 28.0;
    let mini_w = (win_w - mini_x - 16.0).max(60.0);

    // Lyrics Classic endpoint (lf = 0, pm = 1).
    let lyr_c_art = (56.0 * s).round();
    let lyr_c_x = 16.0 * s + lyr_c_art + 13.0 * s;
    let lyr_c_ty = 22.0 * s + if artist_empty { 11.0 * s } else { 0.0 };
    let lyr_c_ay = 22.0 * s + 28.0 * s;
    let lyr_c_w = (win_w - lyr_c_x - 16.0 * s).max(60.0);
    let lyr_c_ts = 19.0 * s;
    let lyr_c_as = 13.5 * s;

    // Lyrics Fusion endpoint (lf = 1, pm = 1).
    let pad_x = (20.0 * s).round();
    let lyr_f_x = pad_x;
    let lyr_f_ty = (14.0 * s).round();
    let lyr_f_ay = lyr_f_ty + 23.0 * s;
    let lyr_f_aw = (win_w - pad_x * 2.0).max(60.0);
    let lyr_f_tw = (lyr_f_aw - 106.0 * window_controls_alpha * pm).max(60.0);
    let lyr_f_ts = 17.5 * s;
    let lyr_f_as = 12.5 * s;

    // Blended Lyrics endpoint (lf = 0..1).
    let lyr_x = lerp(lyr_c_x, lyr_f_x, lf);
    let lyr_ty = lerp(lyr_c_ty, lyr_f_ty, lf);
    let lyr_ay = lerp(lyr_c_ay, lyr_f_ay, lf);
    let lyr_tw = lerp(lyr_c_w, lyr_f_tw, lf);
    let lyr_aw = lerp(lyr_c_w, lyr_f_aw, lf);
    let lyr_ts = lerp(lyr_c_ts, lyr_f_ts, lf);
    let lyr_as = lerp(lyr_c_as, lyr_f_as, lf);
    let lyr_aop = lerp(0.60, 0.78, lf);

    // Portrait Record endpoint (pm = 0).
    let m_rec = model::compact_lyrics_record_metrics(win_w, win_h, display);
    let rec_x = m_rec.wide_left;
    let rec_ty = m_rec.cover_meta_top;
    let rec_ay = rec_ty + 28.0 * s;
    let rec_w = (m_rec.column - render::PORTRAIT_RECORD_META_AUX_RESERVE * s).max(60.0);
    let rec_ts = 20.5 * s;
    let rec_as = 13.5 * s;

    // Blended Portrait (Record <-> Lyrics) endpoint.
    let port_x = lerp(rec_x, lyr_x, pm);
    let port_ty = lerp(rec_ty, lyr_ty, pm);
    let port_ay = lerp(rec_ay, lyr_ay, pm);
    let port_tw = lerp(rec_w, lyr_tw, pm);
    let port_aw = lerp(rec_w, lyr_aw, pm);
    let port_ts = lerp(rec_ts, lyr_ts, pm);
    let port_as = lerp(rec_as, lyr_as, pm);
    let port_aop = lerp(0.62, lyr_aop, pm);

    let (x, ty, ay, tw, aw, ts, asz, aop, shadow_mix, in_motion, base_ts, base_as) =
        if let Some(lt) = compact_morph.and_then(CompactMorph::mini_lyrics_t) {
            let x = lerp(mini_x, port_x, lt);
            let ty = lerp(mini_ty, port_ty, lt);
            let ay = lerp(mini_ay, port_ay, lt);
            let tw = lerp(mini_w, port_tw, lt);
            let aw = lerp(mini_w, port_aw, lt);
            let ts = lerp(19.0, port_ts, lt);
            let asz = lerp(13.5, port_as, lt);
            let aop = lerp(0.60, port_aop, lt);
            let sh = lf * pm * lt;
            (x, ty, ay, tw, aw, ts, asz, aop, sh, lt > 0.002 && lt < 0.998, 19.0, 13.5)
        } else if mode == Mode::Mini {
            (mini_x, mini_ty, mini_ay, mini_w, mini_w, 19.0, 13.5, 0.60, 0.0, false, 19.0, 13.5)
        } else {
            let moving = (pm > 0.005 && pm < 0.995) || (lf > 0.005 && lf < 0.995);
            let b_ts = if pm < 0.995 { rec_ts } else { lyr_c_ts };
            let b_as = if pm < 0.995 { rec_as } else { lyr_c_as };
            (port_x, port_ty, port_ay, port_tw, port_aw, port_ts, port_as, port_aop, lf * pm, moving, b_ts, b_as)
        };

    let (title_base_size, title_scale) = if in_motion {
        (base_ts, (ts / base_ts.max(1.0)).clamp(0.5, 2.0))
    } else {
        (ts, 1.0)
    };
    let (artist_base_size, artist_scale) = if in_motion {
        (base_as, (asz / base_as.max(1.0)).clamp(0.5, 2.0))
    } else {
        (asz, 1.0)
    };
    let title_weight = if shadow_mix > 0.5 { 680.0 } else { 650.0 };
    CompactMetaPose {
        x,
        title_y: ty,
        artist_y: ay,
        title_w: tw,
        artist_w: aw,
        title_base_size,
        title_scale,
        artist_base_size,
        artist_scale,
        title_weight,
        artist_opacity: aop,
        shadow_mix,
    }
}

pub(super) struct Plan {
    pub(super) settings_only: bool,
    pub(super) immersion: bool,
    pub(super) immersion_alpha: f32,
    pub(super) cover_presence: f32,
    pub(super) fusion_mix: f32,
    pub(super) lyrics_fusion_morph: f32,
    pub(super) compact_morph: Option<CompactMorph>,
    pub(super) prev_track_title: String,
    pub(super) prev_track_artist: String,
    pub(super) meta_fade: f32,
    pub(super) display_progress_frac: f32,
    pub(super) metrics: Metrics,
    pub(super) chrome: Chrome,
    pub(super) bg: Option<CustomSurfaceHandle>,
    pub(super) dda_backdrop: Option<CustomSurfaceHandle>,
    pub(super) dda_window_glass: Option<(crate::player::ui_v2::OverlayGlassHandle, f32, f32)>,
    pub(super) cover: Option<CustomSurfaceHandle>,
    pub(super) prev_cover: Option<CustomSurfaceHandle>,
    pub(super) cover_fade: f32,
    pub(super) motion: Option<CustomSurfaceHandle>,
    pub(super) motion_alpha: f32,
    pub(super) amll_lyrics: Option<(CustomSurfaceHandle, Box4)>,
    pub(super) rows: Vec<PlanRow>,
    pub(super) lyric_hover: Option<(Box4, f32)>,
    pub(super) interlude: Option<PlanInterlude>,
    pub(super) bottom: Option<PlanBottom>,
    pub(super) panels: Vec<PlanPanel>,
    pub(super) position_ms: f64,
    pub(super) duration_ms: f64,
    pub(super) play_morph: f32,
    pub(super) translation: bool,
    pub(super) has_translation: bool,
    pub(super) badge: Option<String>,
    pub(super) status: String,
    pub(super) track_title: String,
    pub(super) track_artist: String,
    pub(super) title_marquee: (f32, f32),
    pub(super) artist_marquee: (f32, f32),
    pub(super) cursor: Option<(f32, f32)>,
    pub(super) scroll_glass: Option<PlanPanel>,
    pub(super) scroll_line: Option<(Box4, f32)>,
    pub(super) slider_lens: Option<PlanPanel>,
    pub(super) button_lens: Option<(Hot, PlanPanel, Box4, Feedback)>,
    pub(super) window_controls_alpha: f32,
    pub(super) mode_bar: ModeBarLayout,
    pub(super) mode_bar_glass: Option<PlanPanel>,
    pub(super) mode_bar_lens: Option<(Box4, f32, Option<PlanPanel>)>,
    pub(super) cover_quick_pill: Option<CoverQuickPillLayout>,
    pub(super) cover_bar_glass: Option<PlanPanel>,
    pub(super) cover_bar_lens: Option<(Box4, f32, Option<PlanPanel>)>,
    pub(super) cover_bar_active: u8,
    pub(super) cover_pill_alpha: f32,
    pub(super) cover_pill_surface_alpha: f32,
    pub(super) cover_pill_scale: f32,
    pub(super) active_mode: Option<u8>,
    pub(super) portrait_fusion_header_alpha: f32,
    pub(super) feedback: Vec<(Hot, Feedback)>,
    pub(super) volume_enabled: bool,
    pub(super) lyric_position_ms: f64,
    pub(super) sync_enabled: bool,
    pub(super) sync_offset_ms: i64,
    pub(super) sync_label: String,
    pub(super) more_dock: Option<crate::player::ui_v2::more_menu::MoreDockLayout>,
    pub(super) compact_search: Option<crate::player::ui_v2::more_menu::CompactSearchLayout>,
    pub(super) more_dock_expand: f32,
    pub(super) more_dock_media_active: bool,
    pub(super) volume_label: String,
    pub(super) volume_available: bool,
    pub(super) mode: Mode,
    pub(super) fullscreen: bool,
    pub(super) always_on_top: bool,
    pub(super) chrome_visible: bool,
    pub(super) content_alpha: f32,
    pub(super) chrome_alpha: f32,
    pub(super) compact_chrome_alpha: f32,
    pub(super) window_chrome_alpha: f32,
    pub(super) window_meta_glide: f32,
    pub(super) album_meta_alpha: f32,
    pub(super) cover_scale: f32,
    pub(super) cover_vis: f32,
    pub(super) portrait_morph: f32,
    pub(super) cover_swipe_x: f32,
    pub(super) portrait_peek_line: Option<(String, Box4)>,
    pub(super) manual_search_open: bool,
    pub(super) manual_search_text: String,
    pub(super) manual_search_caret: usize,
    pub(super) manual_search_selection: Option<(usize, usize)>,
    pub(super) manual_search_focused: bool,
    pub(super) manual_search_searching: bool,
    pub(super) manual_search_submitted: bool,
    pub(super) manual_search_scroll_px: f32,
    pub(super) manual_search_candidates: Vec<PickerEntry>,
    pub(super) desktop_lyrics_active: bool,
    pub(super) wallpaper_mode: bool,
    pub(super) picker_refresh_angle: f32,
    pub(super) control_pending: bool,
    pub(super) lyrics_visible: bool,
    pub(super) lyrics_alpha: f32,
    pub(super) empty_notice: Option<String>,
    pub(super) island: Option<(Box4, f32)>,
    pub(super) island_glass_panel: Option<PlanPanel>,
    pub(super) display: Display,
    pub(super) settings_paint: Option<settings::Presentation>,
    pub(super) seek_preview_tip: Option<(String, Box4, f32)>,
    pub(super) tooltip: Option<(String, Box4, f32)>,
    pub(super) toast: Option<(String, f32)>,
    pub(super) fps_value: Option<u32>,
}


pub(super) struct SettingsHost {pub(super) parent:WeakEntity<PlayerView>,pub(super) side:Option<oly_ui::details::PanelSide>,pub(super) last_config:serde_json::Value}

pub(super) fn window_caption_rects(win_w: f32, compact: bool) -> (Box4, [Box4; 4]) {
    if compact {
        let zone = Box4::new((win_w - 170.0).max(0.0), 0.0, 170.0, 48.0);
        let pin_b = Box4::new(win_w - 110.0, 10.0, 22.0, 22.0);
        let min_b = Box4::new(win_w - 84.0, 10.0, 22.0, 22.0);
        let fs_b = Box4::new(win_w - 58.0, 10.0, 22.0, 22.0);
        let close_b = Box4::new(win_w - 32.0, 10.0, 22.0, 22.0);
        (zone, [pin_b, min_b, fs_b, close_b])
    } else {
        let zone = Box4::new((win_w - 232.0).max(0.0), 0.0, 232.0, 74.0);
        let pin_b = Box4::new(win_w - 144.0, 14.0, 28.0, 28.0);
        let min_b = Box4::new(win_w - 110.0, 14.0, 28.0, 28.0);
        let fs_b = Box4::new(win_w - 76.0, 14.0, 28.0, 28.0);
        let close_b = Box4::new(win_w - 42.0, 14.0, 28.0, 28.0);
        (zone, [pin_b, min_b, fs_b, close_b])
    }
}

pub(super) const MODE_BAR_LABELS: [&str; 3] = ["迷你", "竖屏", "宽屏"];
pub(super) const COVER_BAR_LABELS: [&str; 3] = ["经典", "融合", "隐藏"];

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct ModeBarLayout {
    pub(super) narrow: bool,
    pub(super) expand: f32,
    pub(super) bar: Box4,
    pub(super) toggle: Box4,
    pub(super) seg_well: Box4,
    pub(super) mode_rects: [Box4; 3],
    pub(super) divider_x: f32,
    pub(super) desktop: Box4,
    pub(super) wallpaper: Box4,
}

/// Computes the top-right window mode switcher geometry.
/// At rest (`expand == 0`) it is a single icon immediately left of `WindowPin`.
/// When expanded (`expand -> 1`) it grows strictly leftward (never extending right
/// over the 4 system caption buttons) into a floating glass capsule containing
/// `[迷你 | 竖屏 | 宽屏] | [桌词] [壁纸] [toggle]`.
pub(super) fn mode_bar_layout(win_w: f32, compact: bool, expand: f32) -> ModeBarLayout {
    let (_, [cap_pin, _, _, _]) = window_caption_rects(win_w, compact);
    let expand = expand.clamp(0.0, 1.0);
    let eased = crate::player::transition::quintic(expand);
    let narrow = compact || win_w <= 480.0;

    let (btn_sz, btn_y, toggle_rest_x) = if compact {
        (24.0_f32, 9.0_f32, cap_pin.x - 28.0)
    } else {
        (30.0_f32, 13.0_f32, cap_pin.x - 36.0)
    };
    let rest_right = toggle_rest_x + btn_sz;
    let right_edge = (rest_right + 2.0).min(cap_pin.x - 2.0);

    let collapsed_w = btn_sz + 4.0;
    let (bar_h, bar_y, full_w) = if narrow {
        let bar_h = 34.0_f32;
        let bar_y = 5.0_f32;
        let avail = (right_edge - 6.0).max(collapsed_w);
        let full_w = 274.0_f32.min(avail);
        (bar_h, bar_y, full_w)
    } else {
        let bar_h = 40.0_f32;
        let bar_y = 8.0_f32;
        let avail = (right_edge - 12.0).max(collapsed_w);
        let full_w = 360.0_f32.min(avail);
        (bar_h, bar_y, full_w)
    };

    let cur_w = collapsed_w + (full_w - collapsed_w) * eased;
    let bar = Box4::new((right_edge - cur_w).max(6.0), bar_y, cur_w, bar_h);
    let full_left = (right_edge - full_w).max(6.0);

    let toggle = if expand <= 0.005 {
        Box4::new(toggle_rest_x, btn_y, btn_sz, btn_sz)
    } else {
        let ts = if narrow { 28.0 } else { 32.0 };
        Box4::new(right_edge - ts - 3.0, bar_y + (bar_h - ts) * 0.5, ts, ts)
    };

    let pad_y = if narrow { 3.0_f32 } else { 4.0_f32 };
    let inner_y = bar_y + pad_y;
    let inner_h = (bar_h - pad_y * 2.0).max(18.0);
    let (ext_btn_w, ext_gap, div_pad, toggle_gap) = if narrow {
        (28.0_f32, 3.0_f32, 5.0_f32, 4.0_f32)
    } else {
        (54.0_f32, 4.0_f32, 6.5_f32, 5.0_f32)
    };
    let toggle_reserve = (if narrow { 31.0 } else { 35.0 }) + toggle_gap;
    let wallpaper_x = right_edge - toggle_reserve - ext_btn_w;
    let desktop_x = wallpaper_x - ext_gap - ext_btn_w;
    let divider_x = desktop_x - div_pad;
    let seg_x = full_left + 4.0;
    let seg_w = (divider_x - div_pad - seg_x).max(3.0);
    let seg_well = Box4::new(seg_x, inner_y, seg_w, inner_h);
    let cell_w = seg_w / 3.0;
    let mode_rects = [
        Box4::new(seg_x, inner_y, cell_w, inner_h),
        Box4::new(seg_x + cell_w, inner_y, cell_w, inner_h),
        Box4::new(seg_x + cell_w * 2.0, inner_y, seg_w - cell_w * 2.0, inner_h),
    ];
    let desktop = Box4::new(desktop_x, inner_y, ext_btn_w, inner_h);
    let wallpaper = Box4::new(wallpaper_x, inner_y, ext_btn_w, inner_h);

    ModeBarLayout {
        narrow,
        expand,
        bar,
        toggle,
        seg_well,
        mode_rects,
        divider_x,
        desktop,
        wallpaper,
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub(super) struct CoverQuickPillLayout {
    pub(super) pill: Box4,
    pub(super) seg_well: Box4,
    pub(super) seg_count: usize,
    pub(super) seg_rects: [Box4; 3],
    pub(super) div_x: f32,
    pub(super) motion: Box4,
}

/// Computes the right-click cover selector capsule anchored near `anchor`, clamped inside
/// the window: `[ 经典 | 融合 | 隐藏 ] | 动态` (Wide) or `[ 经典 | 融合 ] | 动态` (Portrait).
pub(super) fn cover_quick_pill_layout(
    anchor: (f32, f32),
    win_w: f32,
    win_h: f32,
    allow_hide: bool,
) -> CoverQuickPillLayout {
    let pill_h = 42.0_f32;
    let seg_count = if allow_hide { 3 } else { 2 };
    let desired_seg_w = if allow_hide { 186.0_f32 } else { 128.0_f32 };
    let motion_w = 58.0_f32;
    let div_gap = 14.0_f32;
    let desired_w = 5.0 + desired_seg_w + div_gap + motion_w + 5.0;
    let pill_w = desired_w.min((win_w - 16.0).max(176.0));
    let pill_x = (anchor.0 - pill_w * 0.5).clamp(8.0, (win_w - pill_w - 8.0).max(8.0));
    let pill_y = (anchor.1 - pill_h * 0.5).clamp(8.0, (win_h - pill_h - 8.0).max(8.0));
    let pill = Box4::new(pill_x, pill_y, pill_w, pill_h);

    let inner_y = pill_y + 4.0;
    let inner_h = pill_h - 8.0;
    let seg_w = (pill_w - 10.0 - div_gap - motion_w).max(96.0);
    let seg_well = Box4::new(pill_x + 5.0, inner_y, seg_w, inner_h);
    let cell_w = seg_w / seg_count as f32;
    let mut seg_rects = [Box4::default(); 3];
    for (i, slot) in seg_rects.iter_mut().enumerate().take(seg_count) {
        let sx = seg_well.x + cell_w * i as f32;
        let sw = if i + 1 == seg_count {
            seg_well.right() - sx
        } else {
            cell_w
        };
        *slot = Box4::new(sx, inner_y, sw, inner_h);
    }
    let div_x = seg_well.right() + div_gap * 0.5;
    let motion_x = seg_well.right() + div_gap;
    let motion = Box4::new(motion_x, inner_y, (pill.right() - 5.0 - motion_x).max(40.0), inner_h);

    CoverQuickPillLayout {
        pill,
        seg_well,
        seg_count,
        seg_rects,
        div_x,
        motion,
    }
}

/// Scales and vertically glides a [`CoverQuickPillLayout`] around its center during
/// spring enter/exit transitions while clamping strictly inside `[8, win - 8]`.
pub(super) fn cover_quick_pill_layout_animated(
    base: CoverQuickPillLayout,
    scale: f32,
    dy: f32,
    win_w: f32,
    win_h: f32,
) -> CoverQuickPillLayout {
    let s = scale.clamp(0.78, 1.08);
    let (cx, cy) = base.pill.centre();
    let raw_w = (base.pill.w * s).max(120.0);
    let raw_h = (base.pill.h * s).max(28.0);
    let pill_w = raw_w.min((win_w - 16.0).max(120.0));
    let pill_h = raw_h.min((win_h - 16.0).max(28.0));
    let pill_x = (cx - pill_w * 0.5).clamp(8.0, (win_w - pill_w - 8.0).max(8.0));
    let pill_y = (cy + dy - pill_h * 0.5).clamp(8.0, (win_h - pill_h - 8.0).max(8.0));
    let sx = if base.pill.w > 1.0 { pill_w / base.pill.w } else { s };
    let sy = if base.pill.h > 1.0 { pill_h / base.pill.h } else { s };
    let map_box = |r: Box4| {
        Box4::new(
            pill_x + (r.x - base.pill.x) * sx,
            pill_y + (r.y - base.pill.y) * sy,
            (r.w * sx).max(4.0),
            (r.h * sy).max(4.0),
        )
    };
    let mut seg_rects = [Box4::default(); 3];
    for i in 0..base.seg_count {
        seg_rects[i] = map_box(base.seg_rects[i]);
    }
    CoverQuickPillLayout {
        pill: Box4::new(pill_x, pill_y, pill_w, pill_h),
        seg_well: map_box(base.seg_well),
        seg_count: base.seg_count,
        seg_rects,
        div_x: pill_x + (base.div_x - base.pill.x) * sx,
        motion: map_box(base.motion),
    }
}


/// GPU liquid-glass panel slots and DDA desktop-refraction state owned by [`super::PlayerView`].
#[derive(Default)]
pub(super) struct GlassSlots {
    pub(super) thumb: Option<GlassPanel>,
    pub(super) more: Option<GlassPanel>,
    pub(super) more_tools: Option<GlassPanel>,
    pub(super) volume: Option<GlassPanel>,
    pub(super) picker: Option<GlassPanel>,
    pub(super) settings: Option<GlassPanel>,
    pub(super) slider_lens: Option<GlassPanel>,
    pub(super) button_lens: Option<GlassPanel>,
    pub(super) segmented_lens: Option<GlassPanel>,
    pub(super) tab_lens: Option<GlassPanel>,
    pub(super) dropdown: Option<GlassPanel>,
    pub(super) island: Option<GlassPanel>,
    pub(super) mode_bar: Option<GlassPanel>,
    pub(super) cover_bar: Option<GlassPanel>,
    pub(super) dda_backdrop: oly_ui::dda::DdaBackdrop,
    pub(super) dda_window: Option<GlassPanel>,
    pub(super) dda_exclude_applied: bool,
    pub(super) dda_reset_pending: bool,
    pub(super) dda_visible_frames: u8,
    pub(super) dda_pacer: oly_ui::dda::DdaIdlePacer,
    pub(super) dda_poll_pending: bool,
}

impl GlassSlots {
    pub(super) fn slot_mut(&mut self, kind: PanelKind) -> &mut Option<GlassPanel> {
        match kind {
            PanelKind::More => &mut self.more,
            PanelKind::MoreTools => &mut self.more_tools,
            PanelKind::Volume => &mut self.volume,
            PanelKind::Picker => &mut self.picker,
            PanelKind::Settings => &mut self.settings,
            PanelKind::Thumb => &mut self.thumb,
            PanelKind::SliderLens => &mut self.slider_lens,
            PanelKind::ButtonLens => &mut self.button_lens,
            PanelKind::SegmentedLens => &mut self.segmented_lens,
            PanelKind::TabLens => &mut self.tab_lens,
            PanelKind::Dropdown => &mut self.dropdown,
            PanelKind::Island => &mut self.island,
            PanelKind::ModeBar => &mut self.mode_bar,
            PanelKind::CoverBar => &mut self.cover_bar,
        }
    }

    /// Synchronously releases all cached glass panel GPU textures and the DDA desktop capture.
    pub(super) fn destroy_all(&mut self, window: &Window) {
        for slot in [
            &mut self.thumb,
            &mut self.more,
            &mut self.more_tools,
            &mut self.volume,
            &mut self.picker,
            &mut self.settings,
            &mut self.slider_lens,
            &mut self.button_lens,
            &mut self.segmented_lens,
            &mut self.tab_lens,
            &mut self.dropdown,
            &mut self.island,
            &mut self.mode_bar,
            &mut self.cover_bar,
            &mut self.dda_window,
        ] {
            if let Some(mut old) = slot.take() {
                old.destroy(window);
            }
        }
        self.dda_backdrop.destroy(window);
    }
}

#[derive(Default)]
pub(super) struct MarqueeSlot {
    text: String,
    offset: f32,
    hover_ms: f64,
}

impl MarqueeSlot {
    /// Steps seamless hover-triggered marquee. Returns `(offset_px, period_px, animating)`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn step(
        &mut self,
        text: &str,
        text_w: f32,
        max_w: f32,
        gap: f32,
        speed_px_s: f32,
        hovered: bool,
        dt_ms: f64,
    ) -> (f32, f32, bool) {
        if self.text != text {
            self.text.clear();
            self.text.push_str(text);
            self.offset = 0.0;
            self.hover_ms = 0.0;
        }
        if text_w <= max_w + 1.0 || max_w <= 1.0 {
            self.offset = 0.0;
            self.hover_ms = 0.0;
            return (0.0, 0.0, false);
        }
        let period = text_w + gap;
        if hovered {
            self.hover_ms += dt_ms;
            if self.hover_ms >= 180.0 {
                self.offset = (self.offset + speed_px_s * (dt_ms as f32 / 1000.0)) % period;
            }
            return (self.offset, period, true);
        }
        self.hover_ms = 0.0;
        if self.offset > 0.0 {
            let rate = 1.0 - (-(dt_ms as f32) / 110.0).exp();
            if self.offset > period * 0.5 {
                self.offset += (period - self.offset) * rate;
                if period - self.offset < 0.5 {
                    self.offset = 0.0;
                    return (0.0, period, false);
                }
            } else {
                self.offset -= self.offset * rate;
                if self.offset < 0.5 {
                    self.offset = 0.0;
                    return (0.0, period, false);
                }
            }
            return (self.offset, period, true);
        }
        (0.0, period, false)
    }
}

#[cfg(test)]
mod marquee_tests {
    use super::MarqueeSlot;

    #[test]
    fn marquee_waits_wraps_resets_and_clears_on_track_change() {
        let mut slot = MarqueeSlot::default();
        assert_eq!(slot.step("Short", 80.0, 200.0, 48.0, 48.0, true, 16.0), (0.0, 0.0, false));
        let (off0, period, anim0) = slot.step("Very Long Title", 300.0, 150.0, 48.0, 50.0, true, 100.0);
        assert_eq!(off0, 0.0);
        assert!((period - 348.0).abs() < 0.01);
        assert!(anim0);
        let (off1, _, anim1) = slot.step("Very Long Title", 300.0, 150.0, 48.0, 50.0, true, 100.0);
        assert!(off1 > 0.0 && anim1);
        let mut last = off1;
        for _ in 0..80 {
            let (o, _, anim) = slot.step("Very Long Title", 300.0, 150.0, 48.0, 50.0, false, 16.0);
            last = o;
            if !anim {
                break;
            }
        }
        assert_eq!(last, 0.0);
        let (o, _, _) = slot.step("Very Long Title", 300.0, 150.0, 48.0, 50.0, true, 300.0);
        assert!(o > 0.0);
        let (o2, _, _) = slot.step("Another Long Title", 300.0, 150.0, 48.0, 50.0, false, 16.0);
        assert_eq!(o2, 0.0);
    }
}
