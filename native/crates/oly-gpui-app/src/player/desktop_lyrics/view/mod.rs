use super::*;

mod geometry;
mod paint_helpers;
mod popovers;
mod render;
mod taskbar;

pub(crate) use geometry::snap_and_clamp_drag;
pub use geometry::{
    clamp_origin, default_origin_for, resolve_restored_origin, resolve_restored_origin_cx,
    taskbar_target_rect_logical,
};
pub use paint_helpers::compute_vertical_scroll_target;
pub(in crate::player::desktop_lyrics) use paint_helpers::word_progress;

use super::amll_bridge::{DesktopAmllBridge, build_desktop_vert_col, rgb_u32_to_f32};

use geometry::{DragState, ResizeEdges, ResizeState};
use paint_helpers::{
    VertMeasureCache, desktop_spring_params, measure_vertical_steps, paint_horiz_translation,
    paint_vertical_text_column, select_interlude_multi_indices,
};
pub(super) use paint_helpers::select_amll_multi_indices;
#[cfg(test)]
pub(super) use geometry::snap_axis;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Btn {
    Lock,
    Volume,
    Prev,
    Play,
    Next,
    Translate,
    More,
}

impl Btn {
    const COUNT: usize = 7;

    fn index(self) -> usize {
        match self {
            Btn::Lock => 0,
            Btn::Volume => 1,
            Btn::Prev => 2,
            Btn::Play => 3,
            Btn::Next => 4,
            Btn::Translate => 5,
            Btn::More => 6,
        }
    }
}

pub struct DesktopLyricsView {
    bridge: Arc<SharedDesktopBridge>,
    parent: WeakEntity<crate::player::view::PlayerView>,
    cfg: DesktopLyricsConfig,
    shaper: Shaper,
    amll: DesktopAmllBridge,
    interlude_dots: InterludeDots,
    last_interlude: Option<(f64, f64)>,
    hotkey: LockHotkeyListener,
    last_hotkey_count: u64,
    configured_hwnd: bool,
    applied_click_through: Option<bool>,
    cursor: Option<(f32, f32)>,
    pressed_btn: Option<Btn>,
    btn_feedback: [Feedback; Btn::COUNT],
    btn_elastic: [Elastic; Btn::COUNT],
    press_gesture: PressGesture,
    play_morph: oly_ui::spring::Spring,
    drag: Option<DragState>,
    resize: Option<ResizeState>,
    hover_alpha: f32,
    bar_side_blend: f32,
    bar_side_inited: bool,
    trans_right_blend: f32,
    trans_side_inited: bool,
    vert_main_scroll: f32,
    vert_trans_scroll: f32,
    horiz_main_scroll: f32,
    horiz_trans_scroll: f32,
    vert_main_cache: Option<VertMeasureCache>,
    vert_trans_cache: Option<VertMeasureCache>,
    pending_rect_phys: Arc<Mutex<Option<(isize, i32, i32, Option<(i32, i32)>)>>>,
    rect_apply_scheduled: Arc<AtomicBool>,
    leave_at_ms: Option<f64>,
    toast: Option<(String, f64)>,
    last_row_idx: Option<usize>,
    last_live_pos_ms: Option<f64>,
    last_track_title: String,
    last_track_artist: String,
    amll_row_springs: HashMap<usize, crate::player::model::RowMotion>,
    amll_bg_alpha: HashMap<usize, f32>,
    amll_row_scales: HashMap<usize, crate::player::model::RowMotion>,
    amll_prev_rows: Vec<(usize, Arc<RowLines>, f32, f32)>,
    amll_exiting: Vec<(usize, Arc<Row>, Arc<RowLines>, f32, f32, f32)>,
    vert_col_springs: HashMap<usize, crate::player::model::RowMotion>,
    vert_col_alpha: HashMap<usize, f32>,
    vert_col_scrolls: HashMap<usize, f32>,
    vert_multi_cache: HashMap<
        usize,
        (
            u32,
            u32,
            Arc<(Vec<VerticalToken>, Vec<f32>, f32)>,
            Option<(u32, Arc<(Vec<VerticalToken>, Vec<f32>, f32)>)>,
        ),
    >,
    vert_prev_cols: Vec<(usize, f32, f32, f32, f32, f32, Arc<(Vec<VerticalToken>, Vec<f32>, f32)>)>,
    vert_exiting_cols: Vec<(
        usize,
        Arc<Row>,
        f32,
        f32,
        f32,
        f32,
        f32,
        f32,
        Arc<(Vec<VerticalToken>, Vec<f32>, f32)>,
    )>,
    last_parent_tick_ms: f64,
    line_fade_start_ms: f64,
    last_origin: Option<(f32, f32)>,
    last_size: Option<(f32, f32)>,
    started: Instant,
    last_ms: f64,
    buttons: Vec<(Btn, Box4)>,
    volume_popover: crate::player::ui_v2::ReusablePopover,
    more_popover: crate::player::ui_v2::ReusablePopover,
    color_popover: crate::player::ui_v2::ReusablePopover,
    picker_popover: crate::player::ui_v2::ReusablePopover,
    last_picker_more_rect: Box4,
    last_more_anchor: Box4,
    bar_rect: Box4,
    tooltip_hover: Option<(Btn, f64)>,
    tooltip_alpha: f32,
    idle_poll_pending: bool,
    trackless_since_ms: Option<f64>,
    idle_gpu_released: bool,
    // Taskbar docking & show/hide animation state.
    taskbar_vis: f32,
    taskbar_target_vis: f32,
    taskbar_hwnd_hidden: bool,
    taskbar_hwnd: Arc<std::sync::atomic::AtomicIsize>,
    taskbar_mode_active: Arc<std::sync::atomic::AtomicBool>,
    last_taskbar_poll_ms: f64,
    last_taskbar_rect_phys: Option<(i32, i32, i32, i32)>,
    #[cfg(feature = "qa-capture")]
    qa_force_hover: bool,
}

impl DesktopLyricsView {
    pub fn new(
        bridge: Arc<SharedDesktopBridge>,
        parent: WeakEntity<crate::player::view::PlayerView>,
        cfg: DesktopLyricsConfig,
        text_system: Arc<TextSystem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        bridge.set_cfg(cfg.clone());
        bridge.set_owner(cx.weak_entity());
        let hotkey = LockHotkeyListener::start();
        let last_hotkey_count = hotkey.counter.load(Ordering::SeqCst);
        let owner = cx.weak_entity();
        window.on_window_should_close(cx, move |w, cx| {
            if let Some(view) = owner.upgrade() {
                view.update(cx, |dl, cx| {
                    let wb = w.bounds();
                    dl.cfg
                        .set_pos(f32::from(wb.origin.x), f32::from(wb.origin.y));
                    dl.cfg
                        .set_size(f32::from(wb.size.width), f32::from(wb.size.height));
                    dl.bridge.set_cfg(dl.cfg.clone());
                    let saved_cfg = dl.cfg.clone();
                    dl.close_popovers(cx);
                    dl.amll.release_gpu(w);
                    if let Some(parent) = dl.parent.upgrade() {
                        parent.update(cx, |pv, cx| {
                            pv.save_desktop_lyrics_cfg(&saved_cfg);
                            pv.clear_desktop_child_state();
                            cx.notify();
                        });
                    }
                });
            }
            true
        });
        let taskbar_hwnd = Arc::new(std::sync::atomic::AtomicIsize::new(
            win32_window::hwnd_from_window(window).unwrap_or(0),
        ));
        let taskbar_mode_active = Arc::new(std::sync::atomic::AtomicBool::new(
            cfg.orientation.is_taskbar(),
        ));
        // Independent watcher so an SW_HIDE'd taskbar lyrics window still wakes
        // up when the auto-hidden Windows taskbar slides back into view.
        {
            let owner_tb = cx.weak_entity();
            let tb_hwnd = taskbar_hwnd.clone();
            let tb_active = taskbar_mode_active.clone();
            cx.spawn(async move |_this, cx| {
                loop {
                    let is_tb = tb_active.load(Ordering::Relaxed);
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(if is_tb { 33 } else { 250 }))
                        .await;
                    let Some(view) = owner_tb.upgrade() else {
                        break;
                    };
                    if !tb_active.load(Ordering::Relaxed) {
                        continue;
                    }
                    let hwnd = tb_hwnd.load(Ordering::Relaxed);
                    if hwnd == 0 {
                        continue;
                    }
                    view.update(cx, |dl, cx| {
                        if !dl.cfg.orientation.is_taskbar() {
                            return;
                        }
                        if let Some(m) = win32_window::query_taskbar_metrics(hwnd) {
                            let prev = dl.taskbar_target_vis;
                            dl.taskbar_target_vis = m.visible_ratio;
                            if m.visible && dl.taskbar_hwnd_hidden {
                                dl.taskbar_hwnd_hidden = false;
                                win32_window::set_window_visible(hwnd, true);
                                win32_window::raise_above_taskbar(hwnd);
                                cx.notify();
                            } else if m.visible && win32_window::is_taskbar_above(hwnd) {
                                win32_window::raise_above_taskbar(hwnd);
                            } else if (m.visible_ratio - prev).abs() > 0.005 {
                                cx.notify();
                            }
                        }
                    });
                }
            })
            .detach();
        }
        cx.observe_window_visibility(window, |dl, visibility, w, cx| {
            if !visibility.is_visible() {
                dl.amll.release_gpu(w);
                dl.shaper.clear_and_shrink();
                w.trim_gpu_memory(true, false);
            } else {
                cx.notify();
            }
        })
        .detach();
        Self {
            bridge,
            parent,
            cfg,
            shaper: Shaper::new(text_system, 32),
            amll: DesktopAmllBridge::new(),
            interlude_dots: InterludeDots::new(),
            last_interlude: None,
            hotkey,
            last_hotkey_count,
            configured_hwnd: false,
            applied_click_through: None,
            cursor: None,
            pressed_btn: None,
            btn_feedback: [Feedback::default(); Btn::COUNT],
            btn_elastic: std::array::from_fn(|_| Elastic::default()),
            press_gesture: PressGesture::default(),
            play_morph: state_icon_spring(0.0),
            drag: None,
            resize: None,
            hover_alpha: 0.0,
            bar_side_blend: 0.0,
            bar_side_inited: false,
            trans_right_blend: 0.0,
            trans_side_inited: false,
            vert_main_scroll: 0.0,
            vert_trans_scroll: 0.0,
            horiz_main_scroll: 0.0,
            horiz_trans_scroll: 0.0,
            vert_main_cache: None,
            vert_trans_cache: None,
            pending_rect_phys: Arc::new(Mutex::new(None)),
            rect_apply_scheduled: Arc::new(AtomicBool::new(false)),
            leave_at_ms: None,
            toast: None,
            last_row_idx: None,
            last_live_pos_ms: None,
            last_track_title: String::new(),
            last_track_artist: String::new(),
            amll_row_springs: HashMap::new(),
            amll_bg_alpha: HashMap::new(),
            amll_row_scales: HashMap::new(),
            amll_prev_rows: Vec::new(),
            amll_exiting: Vec::new(),
            vert_col_springs: HashMap::new(),
            vert_col_alpha: HashMap::new(),
            vert_col_scrolls: HashMap::new(),
            vert_multi_cache: HashMap::new(),
            vert_prev_cols: Vec::new(),
            vert_exiting_cols: Vec::new(),
            last_parent_tick_ms: -1000.0,
            line_fade_start_ms: 0.0,
            last_origin: None,
            last_size: None,
            started: Instant::now(),
            last_ms: 0.0,
            buttons: Vec::new(),
            volume_popover: crate::player::ui_v2::ReusablePopover::default(),
            more_popover: crate::player::ui_v2::ReusablePopover::default(),
            color_popover: crate::player::ui_v2::ReusablePopover::default(),
            picker_popover: crate::player::ui_v2::ReusablePopover::default(),
            last_picker_more_rect: Box4::default(),
            last_more_anchor: Box4::default(),
            bar_rect: Box4::default(),
            tooltip_hover: None,
            tooltip_alpha: 0.0,
            idle_poll_pending: false,
            trackless_since_ms: None,
            idle_gpu_released: false,
            taskbar_vis: 1.0,
            taskbar_target_vis: 1.0,
            taskbar_hwnd_hidden: false,
            taskbar_hwnd,
            taskbar_mode_active,
            last_taskbar_poll_ms: -1000.0,
            last_taskbar_rect_phys: None,
            #[cfg(feature = "qa-capture")]
            qa_force_hover: false,
        }
    }

    #[cfg(feature = "qa-capture")]
    pub fn qa_set_hover(&mut self, hover: bool) {
        self.qa_force_hover = hover;
        self.hover_alpha = if hover { 1.0 } else { 0.0 };
        self.leave_at_ms = None;
    }

    fn now_ms(&self) -> f64 {
        self.started.elapsed().as_secs_f64() * 1000.0
    }


    fn set_locked(&mut self, locked: bool, now: f64, cx: &mut App) {
        if locked {
            self.hide_popovers(cx);
        }
        self.cfg.locked = locked;
        self.bridge.set_cfg(self.cfg.clone());
        self.toast = Some((
            if locked {
                "已锁定穿透 · Ctrl+L 解锁".into()
            } else {
                "已解锁桌面歌词".into()
            },
            now + 2000.0,
        ));
        self.bridge
            .push(DesktopCommand::SaveConfig(self.cfg.clone()));
    }

    fn set_orientation(
        &mut self,
        orient: DesktopOrientation,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.cfg.orientation == orient {
            return;
        }
        let b = window.bounds();
        self.cfg
            .set_pos(f32::from(b.origin.x), f32::from(b.origin.y));
        self.cfg
            .set_size(f32::from(b.size.width), f32::from(b.size.height));
        self.cfg.orientation = orient;
        self.bridge.set_cfg(self.cfg.clone());
        let sf = window.scale_factor().max(0.5);
        let hwnd = win32_window::hwnd_from_window(window).unwrap_or(0);
        let (clamped, (w, h)) = if orient.is_taskbar() {
            if let Some((tx, ty, tw, th, vis)) =
                taskbar_target_rect_logical(self.cfg.taskbar_x, self.cfg.taskbar_w, sf, hwnd)
            {
                self.taskbar_target_vis = if vis { 1.0 } else { 0.0 };
                self.taskbar_vis = self.taskbar_target_vis;
                self.last_taskbar_poll_ms = -1000.0;
                self.last_taskbar_rect_phys = None;
                ((tx, ty), (tw, th))
            } else {
                let (rw, rh) = self.cfg.window_size();
                let (c, _) = resolve_restored_origin(self.cfg.saved_pos(), rw, rh, orient, window, cx);
                (c, (rw, rh))
            }
        } else {
            if self.taskbar_hwnd_hidden && hwnd != 0 {
                self.taskbar_hwnd_hidden = false;
                win32_window::set_window_visible(hwnd, true);
            }
            self.taskbar_target_vis = 1.0;
            self.taskbar_vis = 1.0;
            let (raw_w, raw_h) = self.cfg.window_size();
            let (disp_w, disp_h) = window
                .display(cx)
                .map(|d| {
                    let b = d.visible_bounds();
                    (f32::from(b.size.width), f32::from(b.size.height))
                })
                .unwrap_or((1920.0, 1080.0));
            let (min_w, min_h) = orient.min_window_size();
            let (max_w, max_h) = orient.max_window_size_for_display(disp_w, disp_h);
            let (w, h) = (raw_w.clamp(min_w, max_w), raw_h.clamp(min_h, max_h));
            let (c, _) = resolve_restored_origin(self.cfg.saved_pos(), w, h, orient, window, cx);
            (c, (w, h))
        };
        window.set_bounds(gpui::bounds(
            point(px(clamped.0), px(clamped.1)),
            size(px(w), px(h)),
        ));
        if orient.is_taskbar() && hwnd != 0 {
            window.defer(cx, move |_, _| {
                win32_window::raise_above_taskbar(hwnd);
            });
        }
        self.last_origin = Some(clamped);
        self.last_size = Some((w, h));
        self.trans_side_inited = false;
        self.bar_side_inited = false;
        self.cfg.set_pos(clamped.0, clamped.1);
        self.cfg.set_size(w, h);
        self.bridge.set_cfg(self.cfg.clone());
        self.bridge
            .push(DesktopCommand::SaveConfig(self.cfg.clone()));
    }


    fn hit_button(&self, x: f32, y: f32) -> Option<(Btn, Box4)> {
        self.buttons
            .iter()
            .find(|(_, r)| r.contains(x, y))
            .copied()
    }

    fn handle_button(&mut self, btn: Btn, rect: Box4, window: &mut Window, cx: &mut Context<Self>) {
        self.btn_feedback[btn.index()].trigger_hop(1.5);
        match btn {
            Btn::Volume => self.toggle_volume_popover(rect, window, cx),
            Btn::Prev => self.bridge.push(DesktopCommand::Prev),
            Btn::Play => self.bridge.push(DesktopCommand::PlayPause),
            Btn::Next => self.bridge.push(DesktopCommand::Next),
            Btn::Translate => {
                self.cfg.show_translation = !self.cfg.show_translation;
                self.bridge.set_cfg(self.cfg.clone());
                self.bridge
                    .push(DesktopCommand::SaveConfig(self.cfg.clone()));
            }
            Btn::Lock => {
                let now = self.now_ms();
                self.set_locked(true, now, cx);
            }
            Btn::More => self.toggle_more_popover(rect, window, cx),
        }
    }
}

#[cfg(test)]
mod property_tests {
    // Explicit imports only: never `use super::*;` here because `gpui::*` shadows `#[test]`.
    use super::geometry::snap_axis;
    use super::paint_helpers::word_progress;
    use proptest::prelude::*;

    proptest! {
        #![proptest_config(ProptestConfig::with_cases(128))]

        #[test]
        fn snap_axis_handles_negative_secondary_monitors_and_tiny_displays_without_panic(
            raw in -6000.0f32..6000.0,
            win_len in 10.0f32..2400.0,
            disp_origin in -4000.0f32..4000.0,
            disp_len in 16.0f32..4000.0,
            was_snapped in any::<bool>(),
        ) {
            let (out, _snapped) = snap_axis(raw, win_len, disp_origin, disp_len, was_snapped);
            prop_assert!(out.is_finite());
        }

        #[test]
        fn word_progress_is_monotonic_and_clamped_in_unit_interval(
            start in -10_000.0f64..300_000.0,
            dur in -500.0f64..20_000.0,
            t1 in -10_000.0f64..320_000.0,
            dt in 0.0f64..20_000.0,
        ) {
            let end = start + dur;
            let p1 = word_progress(t1, start, end);
            let p2 = word_progress(t1 + dt, start, end);
            prop_assert!(p1.is_finite() && (0.0..=1.0).contains(&p1));
            prop_assert!(p2.is_finite() && (0.0..=1.0).contains(&p2));
            prop_assert!(p2 >= p1, "word_progress decreased: {p1} -> {p2}");
            prop_assert_eq!(word_progress(f64::NAN, start, end), 0.0);
        }
    }
}
