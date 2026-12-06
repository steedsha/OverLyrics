use super::*;

pub(crate) const PICKER_PAD: f32 = 0.0;

#[derive(Clone, Copy, PartialEq, Eq)]
enum PickerDown {
    Import,
    Refresh,
    PickFolder,
    Smart(usize),
    Candidate(usize),
}

/// Independent Liquid Glass Lyrics Version Picker popover — reuses `paint_lyrics_picker_contents`!
pub(crate) struct DesktopLyricsPickerPopover {
    bridge: Arc<SharedDesktopBridge>,
    focus: gpui_kit::FocusHandle,
    motion: PanelMotion,
    cursor: Option<(f32, f32)>,
    scroll_spring: Spring,
    refresh_angle: f32,
    import_fb: Feedback,
    refresh_fb: Feedback,
    cand_fb: HashMap<usize, Feedback>,
    smart_fb: HashMap<usize, Feedback>,
    smart_springs: HashMap<String, oly_ui::spring::Spring>,
    press_gesture: PressGesture,
    panel_dragging: bool,
    pressed_down: Option<PickerDown>,
    card_rect: Box4,
    was_active: bool,
    keep_open_for_dialog: bool,
    configured: bool,
    dda_window: bool,
    clear_transparent: bool,
    dda_glass: crate::player::ui_v2::SidecarDdaGlass,
    started: Instant,
    last_ms: f64,
}

impl DesktopLyricsPickerPopover {
    pub(crate) fn new(bridge: Arc<SharedDesktopBridge>, cx: &mut Context<Self>) -> Self {
        let mut scroll_spring = Spring::new(0.0);
        scroll_spring.update_params(SpringParams::new(220.0, 26.0));
        let snap = bridge.read_snapshot();
        let dda_window = snap.display.desktop_refraction;
        let clear_transparent = !dda_window && snap.display.theme_mode == ThemeMode::LiquidGlass;
        Self {
            bridge,
            focus: cx.focus_handle(),
            motion: PanelMotion::default(),
            cursor: None,
            scroll_spring,
            refresh_angle: 0.0,
            import_fb: Feedback::default(),
            refresh_fb: Feedback::default(),
            cand_fb: HashMap::new(),
            smart_fb: HashMap::new(),
            smart_springs: HashMap::new(),
            press_gesture: PressGesture::default(),
            panel_dragging: false,
            pressed_down: None,
            card_rect: Box4::new(PICKER_PAD, PICKER_PAD, 420.0, 240.0),
            was_active: false,
            keep_open_for_dialog: false,
            configured: false,
            dda_window,
            clear_transparent,
            dda_glass: crate::player::ui_v2::SidecarDdaGlass::default(),
            started: Instant::now(),
            last_ms: 0.0,
        }
    }
}

impl Render for DesktopLyricsPickerPopover {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let just_configured = !self.configured;
        if let Some(hwnd) = win32_window::hwnd_from_window(window) {
            if !self.configured {
                self.configured = true;
                window.focus(&self.focus, cx);
                let transparent = self.dda_window || self.clear_transparent;
                window.defer(cx, move |_, _| {
                    if transparent {
                        win32_window::configure_desktop_overlay(hwnd);
                    } else {
                        win32_window::configure_blurred_popover(hwnd);
                    }
                });
            }
        }
        if window.is_window_active() {
            self.was_active = true;
            self.keep_open_for_dialog = false;
        } else if self.was_active && !self.keep_open_for_dialog && !self.panel_dragging {
            window.remove_window();
            return div().into_any_element();
        }
        if !win32_window::is_left_mouse_down() {
            if self.panel_dragging || self.pressed_down.is_some() {
                self.panel_dragging = false;
                self.pressed_down = None;
                self.press_gesture.cancel();
            }
        } else if self.panel_dragging || self.pressed_down.is_some() {
            if let Some((lx, ly)) = win32_window::cursor_in_window_logical(window) {
                self.cursor = Some((lx, ly));
                self.press_gesture.update(lx, ly);
            }
        }

        let now = self.started.elapsed().as_secs_f64() * 1000.0;
        let dt = (now - self.last_ms).clamp(1.0, 80.0);
        self.last_ms = now;
        self.motion.step(true, dt);

        let snap = self.bridge.read_snapshot();
        let vp = window.viewport_size();
        let w = f32::from(vp.width).max(1.0);
        let h = f32::from(vp.height).max(1.0);
        let (pad_x, pad_top, pad_bot) = if self.dda_window {
            (
                crate::player::ui_v2::OVERLAY_PAD_X,
                crate::player::ui_v2::OVERLAY_PAD_TOP,
                crate::player::ui_v2::OVERLAY_PAD_BOT,
            )
        } else {
            (PICKER_PAD, PICKER_PAD, PICKER_PAD)
        };
        let card_w = (w - pad_x * 2.0).max(120.0);
        let card_h = (h - pad_top - pad_bot).max(80.0);
        let card = Box4::new(pad_x, pad_top, card_w, card_h);
        self.card_rect = card;
        let panel_rect = GlassRect {
            left: card.x as f64,
            top: card.y as f64,
            width: card.w as f64,
            height: card.h as f64,
        };
        let capacity = (((card.h - VERSION_HEADER) / VERSION_ROW).floor() as usize).clamp(1, 4);
        let max_scroll_px = snap.candidates.len().saturating_sub(capacity) as f32 * VERSION_ROW;
        let clamped_t = (self.scroll_spring.target() as f32).clamp(0.0, max_scroll_px);
        self.scroll_spring.set_target_position(clamped_t as f64);
        self.scroll_spring.update(dt / 1000.0);
        let scroll_px = (self.scroll_spring.position() as f32).clamp(0.0, max_scroll_px);

        if snap.refresh_searching {
            self.refresh_angle = (self.refresh_angle
                + std::f32::consts::TAU * 1.45 * (dt as f32 / 1000.0))
                % std::f32::consts::TAU;
        } else if self.refresh_angle > 0.0 {
            let next = self.refresh_angle + std::f32::consts::TAU * 1.45 * (dt as f32 / 1000.0);
            self.refresh_angle = if next >= std::f32::consts::TAU { 0.0 } else { next };
        }

        let import_box = picker_import_rect(panel_rect);
        let refresh_box = picker_refresh_rect(panel_rect);
        self.import_fb.step(
            self.cursor.is_some_and(|(mx, my)| import_box.contains(mx, my)),
            self.pressed_down == Some(PickerDown::Import),
            dt,
        );
        self.refresh_fb.step(
            self.cursor.is_some_and(|(mx, my)| refresh_box.contains(mx, my)),
            self.pressed_down == Some(PickerDown::Refresh),
            dt,
        );

        let list_top = card.y + VERSION_HEADER;
        let list_bot = list_top + capacity as f32 * VERSION_ROW;
        let mut smart_fractions = Vec::new();
        let mut fb_pending = false;
        let mut smart_pending = false;
        for (i, entry) in snap.candidates.iter().enumerate() {
            let y = list_top + i as f32 * VERSION_ROW - scroll_px;
            let row_rect = if y + VERSION_ROW > list_top + 2.0 && y < list_bot - 2.0 {
                Some(Box4::new(card.x + 8.0, y, card.w - 16.0, VERSION_ROW - 4.0))
            } else {
                None
            };
            let smart_rect = row_rect.map(picker_smart_btn_rect);
            let smart_hot = smart_rect
                .is_some_and(|sr| self.cursor.is_some_and(|(mx, my)| sr.contains(mx, my)));
            let row_hot = !smart_hot
                && row_rect
                    .is_some_and(|rr| self.cursor.is_some_and(|(mx, my)| rr.contains(mx, my)));
            fb_pending |= self.cand_fb
                .entry(i)
                .or_default()
                .step(row_hot, self.pressed_down == Some(PickerDown::Candidate(i)), dt);
            fb_pending |= self.smart_fb
                .entry(i)
                .or_default()
                .step(smart_hot, self.pressed_down == Some(PickerDown::Smart(i)), dt);

            if !entry.has_translation && !entry.smart_translation_key.is_empty() {
                let target = if entry.smart_translation { 1.0 } else { 0.0 };
                let sp = self
                    .smart_springs
                    .entry(entry.smart_translation_key.clone())
                    .or_insert_with(|| state_icon_spring(target));
                sp.set_target_position(target);
                sp.update(dt / 1000.0);
                smart_pending |= !sp.arrived();
                smart_fractions.push((
                    entry.smart_translation_key.clone(),
                    sp.position().clamp(0.0, 1.0) as f32,
                ));
            }
        }
        self.smart_springs
            .retain(|k, _| snap.candidates.iter().any(|c| c.smart_translation_key == *k));

        let surf_a = self.motion.surface_alpha();
        let cont_a = self.motion.content_alpha();
        let theme_mode = snap.display.theme_mode;
        let light_panel = theme_mode == ThemeMode::Light;
        let panel_radius = snap.display.corner_radius.clamp(12.0, 22.0);
        let dda_enabled = self.dda_window && snap.display.desktop_refraction;
        let dda_frame = self.dda_glass.prepare_popover(
            window,
            dda_enabled,
            card,
            16.0,
            snap.display.panel_glass_preset,
            theme_mode.to_ui(),
            surf_a,
        );
        let animating = just_configured
            || self.motion.pending()
            || fb_pending
            || smart_pending
            || !self.scroll_spring.arrived()
            || self.refresh_angle > 0.0
            || self.pressed_down.is_some()
            || self.panel_dragging;
        crate::player::ui_v2::SidecarDdaGlass::schedule_popover_refresh(
            window,
            cx,
            animating,
            dda_enabled,
            dda_frame.as_ref(),
            Some(std::time::Duration::from_millis(120)),
            |v| &mut v.dda_glass,
            &mut self.dda_glass,
        );
        let refresh_angle = self.refresh_angle;
        let import_fb = self.import_fb;
        let refresh_fb = self.refresh_fb;
        let cand_fb = self.cand_fb.clone();
        let smart_fb = self.smart_fb.clone();
        let clear_transparent = self.clear_transparent;
        let candidates_for_click = snap.candidates.clone();
        let candidates_for_rclick = snap.candidates.clone();
        let can_pick_folder = snap.candidates.is_empty()
            && !snap.track_title.trim().is_empty()
            && snap.track_title != "未在播放";

        div()
            .size_full()
            .track_focus(&self.focus)
            .bg(gpui_kit::transparent_black())
            .on_key_down(cx.listener(|_this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key.as_str() == "escape" {
                    window.remove_window();
                    cx.stop_propagation();
                }
            }))
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
                    let c = this.card_rect;
                    let cur_scroll = (this.scroll_spring.position() as f32).clamp(0.0, max_scroll_px);
                    let lt = c.y + VERSION_HEADER;
                    let lb = lt + capacity as f32 * VERSION_ROW;
                    for (i, entry) in candidates_for_rclick.iter().enumerate() {
                        let ry = lt + i as f32 * VERSION_ROW - cur_scroll;
                        if ry + VERSION_ROW <= lt + 2.0 || ry >= lb - 2.0 {
                            continue;
                        }
                        let r = Box4::new(c.x + 8.0, ry, c.w - 16.0, VERSION_ROW - 4.0);
                        if r.contains(x, y)
                            && entry.source == "custom"
                            && entry.path.as_os_str().is_empty()
                        {
                            this.bridge
                                .push(DesktopCommand::DeleteCustomLyric(entry.id.clone()));
                            cx.notify();
                            return;
                        }
                    }
                }),
            )
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
                this.cursor = Some((x, y));
                if this.panel_dragging || this.pressed_down.is_some() {
                    this.press_gesture.update(x, y);
                }
                cx.notify();
            }))
            .on_scroll(cx.listener(move |this, ev: &ScrollEvent, _, cx| {
                let dy = match ev.delta {
                    ScrollDelta::Lines(p) => p.y * VERSION_ROW * 0.85,
                    ScrollDelta::Pixels(p) => f32::from(p.y),
                };
                let next = ((this.scroll_spring.target() as f32) - dy).clamp(0.0, max_scroll_px);
                this.scroll_spring.set_target_position(next as f64);
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
                    this.cursor = Some((x, y));
                    let c = this.card_rect;
                    let pr = GlassRect {
                        left: c.x as f64,
                        top: c.y as f64,
                        width: c.w as f64,
                        height: c.h as f64,
                    };
                    if picker_import_rect(pr).contains(x, y) {
                        this.pressed_down = Some(PickerDown::Import);
                        this.press_gesture.begin(x, y);
                        cx.notify();
                        return;
                    }
                    if picker_refresh_rect(pr).contains(x, y) {
                        this.pressed_down = Some(PickerDown::Refresh);
                        this.press_gesture.begin(x, y);
                        cx.notify();
                        return;
                    }
                    if can_pick_folder && picker_offline_folder_btn_rect(pr).contains(x, y) {
                        this.pressed_down = Some(PickerDown::PickFolder);
                        this.press_gesture.begin(x, y);
                        cx.notify();
                        return;
                    }
                    let cur_scroll = (this.scroll_spring.position() as f32).clamp(0.0, max_scroll_px);
                    let lt = c.y + VERSION_HEADER;
                    let lb = lt + capacity as f32 * VERSION_ROW;
                    for (i, entry) in candidates_for_click.iter().enumerate() {
                        let ry = lt + i as f32 * VERSION_ROW - cur_scroll;
                        if ry + VERSION_ROW <= lt + 2.0 || ry >= lb - 2.0 {
                            continue;
                        }
                        let r = Box4::new(c.x + 8.0, ry, c.w - 16.0, VERSION_ROW - 4.0);
                        if !entry.has_translation
                            && !entry.smart_translation_key.is_empty()
                            && picker_smart_btn_rect(r).contains(x, y)
                        {
                            this.pressed_down = Some(PickerDown::Smart(i));
                            this.press_gesture.begin(x, y);
                            cx.notify();
                            return;
                        }
                        if r.contains(x, y) {
                            this.pressed_down = Some(PickerDown::Candidate(i));
                            this.press_gesture.begin(x, y);
                            cx.notify();
                            return;
                        }
                    }
                    if c.contains(x, y) {
                        this.panel_dragging = true;
                        this.press_gesture.begin(x, y);
                    }
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(move |this, _, _, cx| {
                    let dragged = this.press_gesture.dragged();
                    this.press_gesture.cancel();
                    this.panel_dragging = false;
                    let down = this.pressed_down.take();
                    if dragged {
                        cx.notify();
                        return;
                    }
                    match down {
                        Some(PickerDown::Import) => {
                            this.keep_open_for_dialog = true;
                            this.bridge.push(DesktopCommand::ImportLyrics);
                        }
                        Some(PickerDown::Refresh) => {
                            this.refresh_fb.trigger_hop(1.8);
                            this.bridge.push(DesktopCommand::RefreshLyrics);
                        }
                        Some(PickerDown::PickFolder) => {
                            this.keep_open_for_dialog = true;
                            this.bridge.push(DesktopCommand::PickLyricsFolder);
                        }
                        Some(PickerDown::Smart(i)) => {
                            this.bridge.push(DesktopCommand::ToggleSmartTranslation(i));
                        }
                        Some(PickerDown::Candidate(i)) => {
                            this.bridge.push(DesktopCommand::PickCandidate(i));
                        }
                        None => {}
                    }
                    cx.notify();
                }),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, _, window, cx| {
                        chrome::with_theme_mode(theme_mode.to_ui(), || {
                            if let Some(frame) = dda_frame {
                                crate::player::ui_v2::paint_sidecar_dda_glass(window, frame);
                            } else {
                                crate::player::ui_v2::paint_popover_fallback(
                                    window,
                                    card,
                                    8.0,
                                    panel_radius,
                                    theme_mode.to_ui(),
                                    surf_a,
                                    clear_transparent,
                                );
                            }
                            paint_lyrics_picker_contents(
                                window,
                                cx,
                                panel_rect,
                                "歌词版本",
                                true,
                                &snap.candidates,
                                scroll_px,
                                &smart_fractions,
                                refresh_angle,
                                snap.display.accent_hex,
                                light_panel,
                                cont_a,
                                snap.track_title.as_str(),
                                import_fb,
                                refresh_fb,
                                |i| cand_fb.get(&i).copied().unwrap_or_default(),
                                |i| smart_fb.get(&i).copied().unwrap_or_default(),
                            );
                        });
                    },
                )
                .size_full(),
            )
            .into_any_element()
    }
}

