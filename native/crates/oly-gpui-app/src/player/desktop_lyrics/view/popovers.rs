use super::*;

impl DesktopLyricsView {
    fn hide_side_slot(
        slot: &mut crate::player::ui_v2::ReusablePopover,
        open_flag: &AtomicBool,
        side_flag: Option<&AtomicI8>,
        cx: &mut App,
    ) {
        open_flag.store(false, Ordering::SeqCst);
        if let Some(s) = side_flag {
            s.store(0, Ordering::SeqCst);
        }
        slot.hide(cx);
    }

    fn close_color_popover(&mut self, cx: &mut App) {
        Self::hide_side_slot(
            &mut self.color_popover,
            &self.bridge.color_popover_open,
            Some(&self.bridge.color_popover_side),
            cx,
        );
    }

    fn close_display_popover(&mut self, cx: &mut App) {
        self.close_color_popover(cx);
        Self::hide_side_slot(
            &mut self.display_popover,
            &self.bridge.display_popover_open,
            Some(&self.bridge.display_popover_side),
            cx,
        );
    }

    fn close_orient_popover(&mut self, cx: &mut App) {
        Self::hide_side_slot(
            &mut self.orient_popover,
            &self.bridge.orient_popover_open,
            Some(&self.bridge.orient_popover_side),
            cx,
        );
    }

    fn close_picker_popover(&mut self, cx: &mut App) {
        if self.bridge.reset_manual_search_ui_if_owned(PickerOwner::Desktop) {
            self.bridge.push(DesktopCommand::ClearManualSearch);
        }
        Self::hide_side_slot(
            &mut self.picker_popover,
            &self.bridge.picker_popover_open,
            None,
            cx,
        );
    }

    /// Hides all pooled popovers (`SW_HIDE`) for instant reuse on next open.
    pub(crate) fn hide_popovers(&mut self, cx: &mut App) {
        self.close_orient_popover(cx);
        self.close_display_popover(cx);
        self.close_picker_popover(cx);
        self.bridge.mark_volume_closed();
        self.volume_popover.hide(cx);
        self.bridge.mark_more_closed();
        self.more_popover.hide(cx);
    }

    /// Destroys all pooled popover windows permanently (called when leaving desktop lyrics).
    pub(crate) fn close_popovers(&mut self, cx: &mut App) {
        self.bridge.orient_popover_open.store(false, Ordering::SeqCst);
        self.bridge.orient_popover_side.store(0, Ordering::SeqCst);
        self.bridge.display_popover_open.store(false, Ordering::SeqCst);
        self.bridge.display_popover_side.store(0, Ordering::SeqCst);
        self.bridge.color_popover_open.store(false, Ordering::SeqCst);
        self.bridge.color_popover_side.store(0, Ordering::SeqCst);
        self.bridge.picker_popover_open.store(false, Ordering::SeqCst);
        if self.bridge.reset_manual_search_ui_if_owned(PickerOwner::Desktop) {
            self.bridge.push(DesktopCommand::ClearManualSearch);
        }
        self.bridge.mark_volume_closed();
        self.bridge.mark_more_closed();
        self.color_popover.destroy(cx);
        self.display_popover.destroy(cx);
        self.orient_popover.destroy(cx);
        self.picker_popover.destroy(cx);
        self.volume_popover.destroy(cx);
        self.more_popover.destroy(cx);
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
            DesktopOrientation::Taskbar => {
                let cx_a = ax + effective_anchor.w * 0.5 - pop_w * 0.5;
                let above_y = wy - pop_h - gap;
                let below_y = wy + win_h + gap;
                let py = if above_y >= dy + 8.0 { above_y } else { below_y };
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

    pub(super) fn toggle_volume_popover(&mut self, anchor: Box4, window: &mut Window, cx: &mut Context<Self>) {
        if self.volume_popover.is_visible(cx) {
            self.volume_popover.hide(cx);
            return;
        }
        if self.bridge.was_volume_recently_closed() {
            return;
        }
        self.hide_popovers(cx);
        self.bridge.push(DesktopCommand::OpenVolume);
        let (pw, ph) = (VOLUME_POPOVER_W, VOLUME_POPOVER_H);
        let pos = self.open_popover_rect(anchor, pw, ph, window, cx);
        let dda = self.bridge.read_snapshot().display.desktop_refraction;
        let bridge = self.bridge.clone();
        self.volume_popover.show_or_spawn(
            "OverLyrics Desktop Volume",
            pos,
            (pw, ph),
            dda,
            true,
            window,
            cx,
            move |_, cx| DesktopVolumePopover::new(bridge, cx),
        );
    }

    pub(super) fn toggle_more_popover(&mut self, anchor: Box4, window: &mut Window, cx: &mut Context<Self>) {
        self.last_more_anchor = anchor;
        if self.more_popover.is_visible(cx) {
            self.close_orient_popover(cx);
            self.close_display_popover(cx);
            self.close_picker_popover(cx);
            self.more_popover.hide(cx);
            return;
        }
        if self.bridge.was_more_recently_closed() {
            self.close_orient_popover(cx);
            self.close_display_popover(cx);
            self.close_picker_popover(cx);
            return;
        }
        self.hide_popovers(cx);
        let (pw, ph) = (264.0_f32 + POPOVER_ELASTIC_PAD * 2.0, 214.0_f32 + POPOVER_ELASTIC_PAD * 2.0);
        let pos = self.open_popover_rect(anchor, pw, ph, window, cx);
        let dda = self.bridge.read_snapshot().display.desktop_refraction;
        let bridge = self.bridge.clone();
        self.more_popover.show_or_spawn(
            "OverLyrics Desktop Settings",
            pos,
            (pw, ph),
            dda,
            true,
            window,
            cx,
            move |_, cx| DesktopMorePopover::new(bridge, cx),
        );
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
        self.close_picker_popover(cx);
        if self.orient_popover.is_visible(cx) {
            if !toggle {
                return;
            }
            self.close_orient_popover(cx);
            return;
        }
        if toggle && self.bridge.was_orient_recently_closed() {
            return;
        }
        let (card_w, card_h) = (132.0_f32, 114.0_f32);
        let (pw, ph) = (card_w + POPOVER_ELASTIC_PAD * 2.0, card_h + POPOVER_ELASTIC_PAD * 2.0);
        let sel_idx = match self.cfg.orientation {
            DesktopOrientation::Horizontal => 0.0_f32,
            DesktopOrientation::Vertical => 1.0_f32,
            DesktopOrientation::Taskbar => 2.0_f32,
        };
        let (pos, side) = crate::player::ui_v2::side_popover_origin(
            more_card_screen,
            row_center_y_screen,
            card_w,
            card_h,
            POPOVER_ELASTIC_PAD,
            8.0 + sel_idx * 32.0 + 16.0,
            false,
            1,
            window,
            cx,
        );
        self.bridge.orient_popover_open.store(true, Ordering::SeqCst);
        self.bridge.orient_popover_side.store(side, Ordering::SeqCst);
        let dda = self.bridge.read_snapshot().display.desktop_refraction;
        let bridge = self.bridge.clone();
        self.orient_popover.show_or_spawn(
            "OverLyrics Desktop Orientation",
            pos,
            (pw, ph),
            dda,
            false,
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
        self.close_picker_popover(cx);
        if self.display_popover.is_visible(cx) {
            if !toggle {
                return;
            }
            self.close_display_popover(cx);
            return;
        }
        if toggle && self.bridge.was_display_recently_closed() {
            return;
        }
        let (card_w, card_h) = (252.0_f32, 160.0_f32);
        let (pw, ph) = (card_w + POPOVER_ELASTIC_PAD * 2.0, card_h + POPOVER_ELASTIC_PAD * 2.0);
        let pref_l2: i8 = window
            .display(cx)
            .map(|d| {
                let b = d.visible_bounds();
                let dl = f32::from(b.origin.x);
                let dr = dl + f32::from(b.size.width);
                let right_room = dr - more_card_screen.right();
                let left_room = more_card_screen.x - dl;
                if right_room < card_w + 256.0 && left_room > right_room { -1 } else { 1 }
            })
            .unwrap_or(1);
        let (pos, side) = crate::player::ui_v2::side_popover_origin(
            more_card_screen,
            row_center_y_screen,
            card_w,
            card_h,
            POPOVER_ELASTIC_PAD,
            26.0,
            false,
            pref_l2,
            window,
            cx,
        );
        self.bridge.display_popover_open.store(true, Ordering::SeqCst);
        self.bridge.display_popover_side.store(side, Ordering::SeqCst);
        let dda = self.bridge.read_snapshot().display.desktop_refraction;
        let bridge = self.bridge.clone();
        self.display_popover.show_or_spawn(
            "OverLyrics Desktop Display",
            pos,
            (pw, ph),
            dda,
            false,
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
        if self.color_popover.is_visible(cx) {
            if !toggle {
                return;
            }
            self.close_color_popover(cx);
            return;
        }
        if toggle && self.bridge.was_color_recently_closed() {
            return;
        }
        let (card_w, card_h) = (240.0_f32, 214.0_f32);
        let (pw, ph) = (card_w + POPOVER_ELASTIC_PAD * 2.0, card_h + POPOVER_ELASTIC_PAD * 2.0);
        let selected_row_center_in_card = if let Some(idx) = COLOR_PRESETS
            .iter()
            .position(|&(rgb_v, _)| rgb_v == self.cfg.text_color)
        {
            8.0 + idx as f32 * 32.0 + 16.0
        } else {
            8.0 + COLOR_PRESETS.len() as f32 * 32.0 + 6.0 + 16.0
        };
        let preferred_side = self.bridge.display_popover_side.load(Ordering::SeqCst);
        let (pos, side) = crate::player::ui_v2::side_popover_origin(
            parent_card_screen,
            color_row_center_y_screen,
            card_w,
            card_h,
            POPOVER_ELASTIC_PAD,
            selected_row_center_in_card,
            false,
            preferred_side,
            window,
            cx,
        );
        self.bridge.color_popover_open.store(true, Ordering::SeqCst);
        self.bridge.color_popover_side.store(side, Ordering::SeqCst);
        let dda = self.bridge.read_snapshot().display.desktop_refraction;
        let bridge = self.bridge.clone();
        self.color_popover.show_or_spawn(
            "OverLyrics Desktop Color",
            pos,
            (pw, ph),
            dda,
            false,
            window,
            cx,
            move |_, cx| DesktopColorPopover::new(bridge, cx),
        );
    }

    fn toggle_lyrics_picker_popover(
        &mut self,
        more_card_screen: Box4,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.picker_popover.is_visible(cx) {
            self.close_picker_popover(cx);
            return;
        }
        self.close_orient_popover(cx);
        self.close_display_popover(cx);
        self.last_picker_more_rect = more_card_screen;
        self.bridge.reset_manual_search_ui();
        self.bridge.picker_popover_open.store(true, Ordering::SeqCst);
        open_or_resize_lyrics_picker(
            &mut self.picker_popover,
            "OverLyrics Desktop Lyrics Picker",
            &self.bridge,
            PickerHostTarget::Desktop,
            more_card_screen,
            false,
            window,
            cx,
        );
    }

    fn resize_lyrics_picker_popover(
        &mut self,
        focus: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.picker_popover.is_visible(cx) || self.last_picker_more_rect.w <= 1.0 {
            return;
        }
        self.bridge.picker_popover_open.store(true, Ordering::SeqCst);
        open_or_resize_lyrics_picker(
            &mut self.picker_popover,
            "OverLyrics Desktop Lyrics Picker",
            &self.bridge,
            PickerHostTarget::Desktop,
            self.last_picker_more_rect,
            focus,
            window,
            cx,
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
                    self.hide_popovers(cx);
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
                PopoverAction::SetLyricEngine(engine) => {
                    self.bridge.push(DesktopCommand::SetLyricEngine(engine));
                }
                PopoverAction::OpenLyricsPicker(more_card_screen) => {
                    self.toggle_lyrics_picker_popover(more_card_screen, window, cx);
                }
                PopoverAction::ResizeLyricsPicker { focus } => {
                    self.resize_lyrics_picker_popover(focus, window, cx);
                }
                PopoverAction::CloseLyricsPicker => {
                    self.close_picker_popover(cx);
                }
                PopoverAction::DismissCascadeIfInactive => {
                    let any_active = self.more_popover.is_active(cx)
                        || self.orient_popover.is_active(cx)
                        || self.display_popover.is_active(cx)
                        || self.color_popover.is_active(cx)
                        || self.picker_popover.is_active(cx);
                    if !any_active {
                        self.hide_popovers(cx);
                    }
                }
                PopoverAction::CloseDesktop => {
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
                        pv.clear_desktop_child_state();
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
        let vol_vis = self.volume_popover.is_visible(cx);
        let more_vis = self.more_popover.is_visible(cx);
        if !more_vis {
            self.close_orient_popover(cx);
            self.close_display_popover(cx);
            self.close_picker_popover(cx);
        }
        let orient_vis = self.orient_popover.is_visible(cx);
        if !orient_vis {
            self.bridge.orient_popover_open.store(false, Ordering::SeqCst);
            self.bridge.orient_popover_side.store(0, Ordering::SeqCst);
        }
        let disp_vis = self.display_popover.is_visible(cx);
        if !disp_vis {
            self.bridge.display_popover_open.store(false, Ordering::SeqCst);
            self.bridge.display_popover_side.store(0, Ordering::SeqCst);
            self.close_color_popover(cx);
        }
        let color_vis = self.color_popover.is_visible(cx);
        if !color_vis {
            self.bridge.color_popover_open.store(false, Ordering::SeqCst);
            self.bridge.color_popover_side.store(0, Ordering::SeqCst);
        }
        let picker_vis = self.picker_popover.is_visible(cx);
        if !picker_vis {
            self.bridge.picker_popover_open.store(false, Ordering::SeqCst);
        }
        vol_vis || more_vis || orient_vis || disp_vis || color_vis || picker_vis
    }
}
