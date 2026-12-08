use super::*;

impl DesktopLyricsView {
    fn close_color_popover(&mut self, cx: &mut App) {
        self.bridge.color_popover_open.store(false, Ordering::SeqCst);
        self.bridge.color_popover_side.store(0, Ordering::SeqCst);
        if let Some(h) = self.color_popover.take() {
            let _ = h.update(cx, |_, w, _| w.remove_window());
        }
    }

    fn close_lines_popover(&mut self, cx: &mut App) {
        self.bridge.lines_popover_open.store(false, Ordering::SeqCst);
        self.bridge.lines_popover_side.store(0, Ordering::SeqCst);
        if let Some(h) = self.lines_popover.take() {
            let _ = h.update(cx, |_, w, _| w.remove_window());
        }
    }

    fn close_display_popover(&mut self, cx: &mut App) {
        self.close_color_popover(cx);
        self.close_lines_popover(cx);
        self.bridge.display_popover_open.store(false, Ordering::SeqCst);
        self.bridge.display_popover_side.store(0, Ordering::SeqCst);
        if let Some(h) = self.display_popover.take() {
            let _ = h.update(cx, |_, w, _| w.remove_window());
        }
    }

    fn close_orient_popover(&mut self, cx: &mut App) {
        self.bridge.orient_popover_open.store(false, Ordering::SeqCst);
        self.bridge.orient_popover_side.store(0, Ordering::SeqCst);
        if let Some(h) = self.orient_popover.take() {
            let _ = h.update(cx, |_, w, _| w.remove_window());
        }
    }

    pub(crate) fn close_popovers(&mut self, cx: &mut App) {
        self.close_orient_popover(cx);
        self.close_display_popover(cx);
        self.bridge.mark_volume_closed();
        if let Some(h) = self.volume_popover.take() {
            let _ = h.update(cx, |_, w, _| w.remove_window());
        }
        self.bridge.mark_more_closed();
        if let Some(h) = self.more_popover.take() {
            let _ = h.update(cx, |_, w, _| w.remove_window());
        }
        if let Some(h) = self.picker_popover.take() {
            let _ = h.update(cx, |_, w, _| w.remove_window());
        }
    }


    fn open_popover_rect(
        &self,
        anchor: Box4,
        pop_w: f32,
        pop_h: f32,
        window: &Window,
        cx: &App,
    ) -> (f32, f32) {
        let wb = window.bounds();
        let wx = f32::from(wb.origin.x);
        let wy = f32::from(wb.origin.y);
        let win_w = f32::from(wb.size.width).max(1.0);
        let win_h = f32::from(wb.size.height).max(1.0);
        let effective_anchor = if anchor.w > 1.0 && anchor.h > 1.0 {
            anchor
        } else if self.bar_rect.w > 1.0 && self.bar_rect.h > 1.0 {
            self.bar_rect
        } else {
            Box4::new(win_w * 0.5 - 16.0, win_h - 32.0, 32.0, 28.0)
        };
        let ax = wx + effective_anchor.x;
        let ay = wy + effective_anchor.y;
        let (dx, dy, dw, dh) = window
            .display(cx)
            .map(|d| {
                let b = d.visible_bounds();
                (
                    f32::from(b.origin.x),
                    f32::from(b.origin.y),
                    f32::from(b.size.width),
                    f32::from(b.size.height),
                )
            })
            .unwrap_or((0.0, 0.0, 1920.0, 1080.0));
        let gap = 8.0;
        let (raw_x, raw_y) = match self.cfg.orientation {
            DesktopOrientation::Horizontal => {
                let cx_a = ax + effective_anchor.w * 0.5 - pop_w * 0.5;
                let below_y = wy + win_h + gap;
                let above_y = wy - pop_h - gap;
                let space_below = (dy + dh - 8.0) - below_y;
                let space_above = wy - gap - (dy + 8.0);
                // Prefer below the lyrics window when room allows so the popover never covers lyrics;
                // flip above the entire lyrics window when near the bottom edge.
                let py = if space_below >= pop_h || space_below >= space_above {
                    below_y
                } else {
                    above_y
                };
                (cx_a, py)
            }
            DesktopOrientation::Vertical => {
                let cy_a = ay + effective_anchor.h * 0.5 - pop_h * 0.5;
                let right_x = wx + win_w + gap;
                let left_x = wx - pop_w - gap;
                let space_right = (dx + dw - 8.0) - right_x;
                let space_left = wx - gap - (dx + 8.0);
                let px_v = if space_right >= pop_w || space_right >= space_left {
                    right_x
                } else {
                    left_x
                };
                (px_v, cy_a)
            }
        };
        (
            raw_x.clamp(dx + 8.0, (dx + dw - pop_w - 8.0).max(dx + 8.0)),
            raw_y.clamp(dy + 8.0, (dy + dh - pop_h - 8.0).max(dy + 8.0)),
        )
    }

    pub(crate) fn spawn_glass_popover<V: 'static + Render>(
        title: &'static str,
        pos: (f32, f32),
        size_px: (f32, f32),
        dda_transparent: bool,
        clear_theme: bool,
        window: &Window,
        cx: &mut App,
        build: impl FnOnce(&mut Window, &mut Context<V>) -> V + 'static,
    ) -> Option<AnyWindowHandle> {
        let transparent_window = dda_transparent || clear_theme;
        let (win_pos, win_size, bg_appearance) = if dda_transparent {
            (
                (
                    pos.0 - crate::player::ui_v2::OVERLAY_PAD_X,
                    pos.1 - crate::player::ui_v2::OVERLAY_PAD_TOP,
                ),
                (
                    size_px.0 + crate::player::ui_v2::OVERLAY_PAD_X * 2.0,
                    size_px.1
                        + crate::player::ui_v2::OVERLAY_PAD_TOP
                        + crate::player::ui_v2::OVERLAY_PAD_BOT,
                ),
                WindowBackgroundAppearance::Transparent,
            )
        } else if clear_theme {
            (pos, size_px, WindowBackgroundAppearance::Transparent)
        } else {
            (pos, size_px, WindowBackgroundAppearance::Blurred)
        };
        let options = WindowOptions {
            inactive_frame_interval: None,
            window_bounds: Some(WindowBounds::Windowed(gpui_kit::bounds(
                point(px(win_pos.0), px(win_pos.1)),
                size(px(win_size.0), px(win_size.1)),
            ))),
            titlebar: Some(TitlebarOptions {
                title: Some(title.into()),
                appears_transparent: true,
                traffic_light_position: None,
            }),
            window_background: bg_appearance,
            is_resizable: false,
            is_minimizable: false,
            focus: true,
            display_id: window.display(cx).map(|d| d.id()),
            ..Default::default()
        };
        if let Ok((child, _)) =
            gpui_kit::open_window(options, cx, move |w, cx| cx.new(|cx| build(w, cx)))
        {
            if let Some(root) = child.downcast::<gpui_kit::base::Root>() {
                let _ = root.update(cx, |r, w, cx| {
                    r.style().background = Some(gpui_kit::transparent_black().into());
                    if let Some(h) = win32_window::hwnd_from_window(w) {
                        if transparent_window {
                            win32_window::configure_desktop_overlay(h);
                        } else {
                            win32_window::configure_blurred_popover(h);
                        }
                    }
                    cx.notify();
                });
            }
            Some(child)
        } else {
            None
        }
    }

    pub(super) fn toggle_volume_popover(&mut self, anchor: Box4, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(h) = self.volume_popover.take() {
            if h.update(cx, |_, w, _| w.remove_window()).is_ok() {
                return;
            }
        }
        if self.bridge.was_volume_recently_closed() {
            return;
        }
        self.close_popovers(cx);
        self.bridge.push(DesktopCommand::OpenVolume);
        let (pw, ph) = (VOLUME_POPOVER_W, VOLUME_POPOVER_H);
        let pos = self.open_popover_rect(anchor, pw, ph, window, cx);
        let snap = self.bridge.read_snapshot();
        let dda = snap.display.desktop_refraction;
        let clear = snap.display.theme_mode == ThemeMode::LiquidGlass;
        let bridge = self.bridge.clone();
        self.volume_popover = Self::spawn_glass_popover(
            "OverLyrics Desktop Volume",
            pos,
            (pw, ph),
            dda,
            clear,
            window,
            cx,
            move |_, cx| DesktopVolumePopover::new(bridge, cx),
        );
    }

    pub(super) fn toggle_more_popover(&mut self, anchor: Box4, window: &mut Window, cx: &mut Context<Self>) {
        self.last_more_anchor = anchor;
        if let Some(h) = self.more_popover.take() {
            self.close_display_popover(cx);
            if h.update(cx, |_, w, _| w.remove_window()).is_ok() {
                return;
            }
        }
        if self.bridge.was_more_recently_closed() {
            self.close_display_popover(cx);
            return;
        }
        self.close_popovers(cx);
        let (pw, ph) = (252.0_f32 + POPOVER_ELASTIC_PAD * 2.0, 212.0_f32 + POPOVER_ELASTIC_PAD * 2.0);
        let pos = self.open_popover_rect(anchor, pw, ph, window, cx);
        let snap = self.bridge.read_snapshot();
        let dda = snap.display.desktop_refraction;
        let clear = snap.display.theme_mode == ThemeMode::LiquidGlass;
        let bridge = self.bridge.clone();
        self.more_popover = Self::spawn_glass_popover(
            "OverLyrics Desktop Settings",
            pos,
            (pw, ph),
            dda,
            clear,
            window,
            cx,
            move |_, cx| DesktopMorePopover::new(bridge, cx),
        );
    }

    fn side_popover_origin(
        parent_card_screen: Box4,
        row_center_y_screen: f32,
        card_w: f32,
        card_h: f32,
        align_y_in_card: f32,
        preferred_side: i8,
        window: &Window,
        cx: &App,
    ) -> ((f32, f32), i8) {
        let (dx, dy, dw, dh) = window
            .display(cx)
            .map(|d| {
                let b = d.visible_bounds();
                (
                    f32::from(b.origin.x),
                    f32::from(b.origin.y),
                    f32::from(b.size.width),
                    f32::from(b.size.height),
                )
            })
            .unwrap_or((0.0, 0.0, 1920.0, 1080.0));
        let pw = card_w + POPOVER_ELASTIC_PAD * 2.0;
        let ph = card_h + POPOVER_ELASTIC_PAD * 2.0;
        let gap = 8.0_f32;
        let right_x = parent_card_screen.right() + gap - POPOVER_ELASTIC_PAD;
        let left_x = parent_card_screen.x - gap - card_w - POPOVER_ELASTIC_PAD;
        let min_x = dx + 6.0;
        let max_x = (dx + dw - pw - 6.0).max(min_x);
        let right_fits = right_x + pw <= dx + dw - 6.0;
        let left_fits = left_x >= min_x;
        let (px_c, side): (f32, i8) = match preferred_side {
            -1 => {
                if left_fits {
                    (left_x, -1)
                } else if right_fits {
                    (right_x, 1)
                } else {
                    (left_x.clamp(min_x, max_x), -1)
                }
            }
            1 => {
                if right_fits {
                    (right_x, 1)
                } else if left_fits {
                    (left_x, -1)
                } else {
                    (right_x.clamp(min_x, max_x), 1)
                }
            }
            _ => {
                if right_fits {
                    (right_x, 1)
                } else if left_fits {
                    (left_x, -1)
                } else {
                    let space_right = (dx + dw) - parent_card_screen.right();
                    let space_left = parent_card_screen.x - dx;
                    if space_right >= space_left {
                        (right_x.clamp(min_x, max_x), 1)
                    } else {
                        (left_x.clamp(min_x, max_x), -1)
                    }
                }
            }
        };
        let py_c = (row_center_y_screen - align_y_in_card - POPOVER_ELASTIC_PAD)
            .clamp(dy + 6.0, (dy + dh - ph - 6.0).max(dy + 6.0));
        ((px_c, py_c), side)
    }

    fn open_orient_popover(
        &mut self,
        more_card_screen: Box4,
        row_center_y_screen: f32,
        toggle: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_display_popover(cx);
        if let Some(h) = self.orient_popover {
            if !toggle {
                if h.update(cx, |_, _, _| ()).is_ok() {
                    return;
                }
            }
            if let Some(h) = self.orient_popover.take() {
                self.bridge.orient_popover_open.store(false, Ordering::SeqCst);
                self.bridge.orient_popover_side.store(0, Ordering::SeqCst);
                if h.update(cx, |_, w, _| w.remove_window()).is_ok() && toggle {
                    return;
                }
            }
        }
        if toggle && self.bridge.was_orient_recently_closed() {
            return;
        }
        let card_w = 132.0_f32;
        let card_h = 82.0_f32;
        let pw = card_w + POPOVER_ELASTIC_PAD * 2.0;
        let ph = card_h + POPOVER_ELASTIC_PAD * 2.0;
        let sel_idx = match self.cfg.orientation {
            DesktopOrientation::Horizontal => 0.0_f32,
            DesktopOrientation::Vertical => 1.0_f32,
        };
        let align_y = 8.0 + sel_idx * 32.0 + 16.0;
        let (pos, side) = Self::side_popover_origin(
            more_card_screen,
            row_center_y_screen,
            card_w,
            card_h,
            align_y,
            1,
            window,
            cx,
        );
        self.bridge.orient_popover_open.store(true, Ordering::SeqCst);
        self.bridge.orient_popover_side.store(side, Ordering::SeqCst);
        let snap = self.bridge.read_snapshot();
        let dda = snap.display.desktop_refraction;
        let clear = snap.display.theme_mode == ThemeMode::LiquidGlass;
        let bridge = self.bridge.clone();
        self.orient_popover = Self::spawn_glass_popover(
            "OverLyrics Desktop Orientation",
            pos,
            (pw, ph),
            dda,
            clear,
            window,
            cx,
            move |_, cx| DesktopOrientPopover::new(bridge, cx),
        );
    }

    fn open_display_popover(
        &mut self,
        more_card_screen: Box4,
        row_center_y_screen: f32,
        toggle: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_orient_popover(cx);
        if let Some(h) = self.display_popover {
            if !toggle {
                if h.update(cx, |_, _, _| ()).is_ok() {
                    return;
                }
            }
            if let Some(h) = self.display_popover.take() {
                self.close_color_popover(cx);
                self.close_lines_popover(cx);
                self.bridge.display_popover_open.store(false, Ordering::SeqCst);
                self.bridge.display_popover_side.store(0, Ordering::SeqCst);
                if h.update(cx, |_, w, _| w.remove_window()).is_ok() && toggle {
                    return;
                }
            }
        }
        if toggle && self.bridge.was_display_recently_closed() {
            return;
        }
        let card_w = 252.0_f32;
        let card_h = 160.0_f32;
        let pw = card_w + POPOVER_ELASTIC_PAD * 2.0;
        let ph = card_h + POPOVER_ELASTIC_PAD * 2.0;
        let pref_l2: i8 = window
            .display(cx)
            .map(|d| {
                let b = d.visible_bounds();
                let dl = f32::from(b.origin.x);
                let dr = dl + f32::from(b.size.width);
                let right_room = dr - more_card_screen.right();
                let left_room = more_card_screen.x - dl;
                // Reserve space for both L2 (252) and L3 (240) so cascading doesn't hit the right edge.
                if right_room < card_w + 256.0 && left_room > right_room {
                    -1
                } else {
                    0
                }
            })
            .unwrap_or(0);
        let (pos, side) = Self::side_popover_origin(
            more_card_screen,
            row_center_y_screen,
            card_w,
            card_h,
            26.0,
            pref_l2,
            window,
            cx,
        );
        self.bridge.display_popover_open.store(true, Ordering::SeqCst);
        self.bridge.display_popover_side.store(side, Ordering::SeqCst);
        let snap = self.bridge.read_snapshot();
        let dda = snap.display.desktop_refraction;
        let clear = snap.display.theme_mode == ThemeMode::LiquidGlass;
        let bridge = self.bridge.clone();
        self.display_popover = Self::spawn_glass_popover(
            "OverLyrics Desktop Display",
            pos,
            (pw, ph),
            dda,
            clear,
            window,
            cx,
            move |_, cx| DesktopDisplayPopover::new(bridge, cx),
        );
    }

    fn open_color_popover(
        &mut self,
        parent_card_screen: Box4,
        color_row_center_y_screen: f32,
        toggle: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_lines_popover(cx);
        if let Some(h) = self.color_popover {
            if !toggle {
                if h.update(cx, |_, _, _| ()).is_ok() {
                    return;
                }
            }
            if let Some(h) = self.color_popover.take() {
                self.bridge.color_popover_open.store(false, Ordering::SeqCst);
                self.bridge.color_popover_side.store(0, Ordering::SeqCst);
                if h.update(cx, |_, w, _| w.remove_window()).is_ok() && toggle {
                    return;
                }
            }
        }
        if toggle && self.bridge.was_color_recently_closed() {
            return;
        }
        let card_w = 240.0_f32;
        let card_h = 214.0_f32;
        let pw = card_w + POPOVER_ELASTIC_PAD * 2.0;
        let ph = card_h + POPOVER_ELASTIC_PAD * 2.0;
        let list_top_in_card = 8.0_f32;
        let item_h = 32.0_f32;
        let selected_row_center_in_card = if let Some(idx) = COLOR_PRESETS
            .iter()
            .position(|&(rgb_v, _)| rgb_v == self.cfg.text_color)
        {
            list_top_in_card + idx as f32 * item_h + item_h * 0.5
        } else {
            list_top_in_card + COLOR_PRESETS.len() as f32 * item_h + 6.0 + item_h * 0.5
        };
        let preferred_side = self.bridge.display_popover_side.load(Ordering::SeqCst);
        let (pos, side) = Self::side_popover_origin(
            parent_card_screen,
            color_row_center_y_screen,
            card_w,
            card_h,
            selected_row_center_in_card,
            preferred_side,
            window,
            cx,
        );
        self.bridge.color_popover_open.store(true, Ordering::SeqCst);
        self.bridge.color_popover_side.store(side, Ordering::SeqCst);
        let snap = self.bridge.read_snapshot();
        let dda = snap.display.desktop_refraction;
        let clear = snap.display.theme_mode == ThemeMode::LiquidGlass;
        let bridge = self.bridge.clone();
        self.color_popover = Self::spawn_glass_popover(
            "OverLyrics Desktop Color",
            pos,
            (pw, ph),
            dda,
            clear,
            window,
            cx,
            move |_, cx| DesktopColorPopover::new(bridge, cx),
        );
    }

    fn open_lines_popover(
        &mut self,
        parent_card_screen: Box4,
        row_center_y_screen: f32,
        toggle: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.close_color_popover(cx);
        if let Some(h) = self.lines_popover {
            if !toggle {
                if h.update(cx, |_, _, _| ()).is_ok() {
                    return;
                }
            }
            if let Some(h) = self.lines_popover.take() {
                self.bridge.lines_popover_open.store(false, Ordering::SeqCst);
                self.bridge.lines_popover_side.store(0, Ordering::SeqCst);
                if h.update(cx, |_, w, _| w.remove_window()).is_ok() && toggle {
                    return;
                }
            }
        }
        if toggle && self.bridge.was_lines_recently_closed() {
            return;
        }
        let card_w = 132.0_f32;
        let card_h = 114.0_f32;
        let pw = card_w + POPOVER_ELASTIC_PAD * 2.0;
        let ph = card_h + POPOVER_ELASTIC_PAD * 2.0;
        let sel_idx = self.cfg.display_lines.clamp(1, 3).saturating_sub(1) as f32;
        let align_y = 8.0 + sel_idx * 32.0 + 16.0;
        let preferred_side = self.bridge.display_popover_side.load(Ordering::SeqCst);
        let (pos, side) = Self::side_popover_origin(
            parent_card_screen,
            row_center_y_screen,
            card_w,
            card_h,
            align_y,
            preferred_side,
            window,
            cx,
        );
        self.bridge.lines_popover_open.store(true, Ordering::SeqCst);
        self.bridge.lines_popover_side.store(side, Ordering::SeqCst);
        let snap = self.bridge.read_snapshot();
        let dda = snap.display.desktop_refraction;
        let clear = snap.display.theme_mode == ThemeMode::LiquidGlass;
        let bridge = self.bridge.clone();
        self.lines_popover = Self::spawn_glass_popover(
            "OverLyrics Desktop Lines",
            pos,
            (pw, ph),
            dda,
            clear,
            window,
            cx,
            move |_, cx| DesktopLinesPopover::new(bridge, cx),
        );
    }

    fn open_lyrics_picker_popover(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.close_popovers(cx);
        let snap = self.bridge.read_snapshot();
        let visible_rows = snap.candidates.len().clamp(1, 4);
        let pad = popovers::PICKER_PAD;
        let pw = 420.0_f32 + pad * 2.0;
        let ph = VERSION_HEADER + visible_rows as f32 * VERSION_ROW + 8.0 + pad * 2.0;
        let anchor = if self.last_more_anchor.w > 0.0 {
            self.last_more_anchor
        } else {
            self.bar_rect
        };
        let pos = self.open_popover_rect(anchor, pw, ph, window, cx);
        let dda = snap.display.desktop_refraction;
        let clear = snap.display.theme_mode == ThemeMode::LiquidGlass;
        let bridge = self.bridge.clone();
        self.picker_popover = Self::spawn_glass_popover(
            "OverLyrics Desktop Lyrics Picker",
            pos,
            (pw, ph),
            dda,
            clear,
            window,
            cx,
            move |_, cx| DesktopLyricsPickerPopover::new(bridge, cx),
        );
    }

    /// Drains queued popover actions. Returns 	rue when the desktop lyrics window
    /// has closed itself to return to the main window.
    pub(super) fn drain_popover_actions(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        for act in self.bridge.drain_popover() {
            match act {
                PopoverAction::SetOrientation(orient) => {
                    self.close_popovers(cx);
                    self.set_orientation(orient, window, cx);
                    break;
                }
                PopoverAction::FontDelta(delta) => {
                    self.cfg.font_size = (self.cfg.font_size + delta).clamp(MIN_FONT, MAX_FONT);
                    self.bridge.set_cfg(self.cfg.clone());
                    self.bridge
                        .push(DesktopCommand::SaveConfig(self.cfg.clone()));
                }
                PopoverAction::SetColor(rgb) => {
                    self.cfg.text_color = rgb & 0x00FF_FFFF;
                    self.bridge.set_cfg(self.cfg.clone());
                    self.bridge
                        .push(DesktopCommand::SaveConfig(self.cfg.clone()));
                }
                PopoverAction::ToggleAutoScroll => {
                    self.cfg.auto_scroll = !self.cfg.auto_scroll;
                    self.bridge.set_cfg(self.cfg.clone());
                    self.bridge
                        .push(DesktopCommand::SaveConfig(self.cfg.clone()));
                }
                PopoverAction::SetDisplayLines(n) => {
                    self.cfg.display_lines = n.clamp(1, 3);
                    self.bridge.set_cfg(self.cfg.clone());
                    self.bridge
                        .push(DesktopCommand::SaveConfig(self.cfg.clone()));
                }
                PopoverAction::OpenOrientPopover(more_card_screen, row_center_y, toggle) => {
                    self.open_orient_popover(more_card_screen, row_center_y, toggle, window, cx);
                }
                PopoverAction::CloseOrientPopover => {
                    self.close_orient_popover(cx);
                }
                PopoverAction::OpenDisplayPopover(more_card_screen, row_center_y, toggle) => {
                    self.open_display_popover(more_card_screen, row_center_y, toggle, window, cx);
                }
                PopoverAction::CloseDisplayPopover => {
                    self.close_display_popover(cx);
                }
                PopoverAction::OpenColorPopover(parent_card_screen, color_row_center_y, toggle) => {
                    self.open_color_popover(parent_card_screen, color_row_center_y, toggle, window, cx);
                }
                PopoverAction::CloseColorPopover => {
                    self.close_color_popover(cx);
                }
                PopoverAction::OpenLinesPopover(parent_card_screen, row_center_y, toggle) => {
                    self.open_lines_popover(parent_card_screen, row_center_y, toggle, window, cx);
                }
                PopoverAction::CloseLinesPopover => {
                    self.close_lines_popover(cx);
                }
                PopoverAction::OpenLyricsPicker => {
                    self.open_lyrics_picker_popover(window, cx);
                }
                PopoverAction::DismissCascadeIfInactive => {
                    let any_active = [
                        self.more_popover,
                        self.orient_popover,
                        self.display_popover,
                        self.color_popover,
                        self.lines_popover,
                    ]
                    .into_iter()
                    .flatten()
                    .any(|h| h.update(cx, |_, w, _| w.is_window_active()).unwrap_or(false));
                    if !any_active {
                        self.close_popovers(cx);
                    }
                }
                PopoverAction::ReturnToMain => {
                    let wb = window.bounds();
                    self.cfg
                        .set_pos(f32::from(wb.origin.x), f32::from(wb.origin.y));
                    self.cfg
                        .set_size(f32::from(wb.size.width), f32::from(wb.size.height));
                    self.bridge.set_cfg(self.cfg.clone());
                    let saved_cfg = self.cfg.clone();
                    self.close_popovers(cx);
                    let parent = self.parent.clone();
                    let _ = parent.update(cx, |pv, cx| {
                        pv.save_desktop_lyrics_cfg(&saved_cfg);
                        pv.restore_from_desktop_lyrics();
                        cx.notify();
                    });
                    window.remove_window();
                    return true;
                }
            }
        }
        false
    }

    pub(super) fn prune_closed_popovers(&mut self, cx: &mut App) -> bool {
        // Prune closed popover handles so hover state never sticks.
        let open_wins = cx.windows();
        if let Some(h) = self.volume_popover {
            if !open_wins.contains(&h) {
                self.volume_popover = None;
            }
        }
        if let Some(h) = self.more_popover {
            if !open_wins.contains(&h) {
                self.more_popover = None;
                self.close_display_popover(cx);
            }
        }
        if let Some(h) = self.display_popover {
            if !open_wins.contains(&h) {
                self.display_popover = None;
                self.bridge.display_popover_open.store(false, Ordering::SeqCst);
                self.bridge.display_popover_side.store(0, Ordering::SeqCst);
                self.close_color_popover(cx);
                self.close_lines_popover(cx);
            }
        }
        if let Some(h) = self.color_popover {
            if !open_wins.contains(&h) {
                self.color_popover = None;
                self.bridge.color_popover_open.store(false, Ordering::SeqCst);
                self.bridge.color_popover_side.store(0, Ordering::SeqCst);
            }
        }
        if let Some(h) = self.lines_popover {
            if !open_wins.contains(&h) {
                self.lines_popover = None;
                self.bridge.lines_popover_open.store(false, Ordering::SeqCst);
                self.bridge.lines_popover_side.store(0, Ordering::SeqCst);
            }
        }
        if let Some(h) = self.picker_popover {
            if !open_wins.contains(&h) {
                self.picker_popover = None;
            }
        }
        let any_popover_open = self.volume_popover.is_some()
            || self.more_popover.is_some()
            || self.display_popover.is_some()
            || self.color_popover.is_some()
            || self.lines_popover.is_some()
            || self.picker_popover.is_some();
        any_popover_open
    }
}
