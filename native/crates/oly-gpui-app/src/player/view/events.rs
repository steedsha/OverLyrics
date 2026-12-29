use super::*;

impl PlayerView {
    pub(super) fn build_root_element(
        &self,
        canvas: impl IntoElement,
        drag_regions: Vec<Box4>,
        fold_obstacle: bool,
        fold_box: Box4,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let mut root = div()
            .id("player-root")
            .track_focus(&self.focus)
            .on_hover(cx.listener(|this, hovered: &bool, _window, cx| {
                if !*hovered && !this.has_active_press() { this.cursor = None; cx.notify(); }
            }))
            .size_full()
            .relative()
            .on_scroll(cx.listener(|this, ev: &ScrollEvent, _window, cx| {
                let now = this.now_ms();
                this.record_cursor_activity(now);
                let p=ev.position;
                let px_f: f32 = p.x.into();
                let py_f: f32 = p.y.into();
                if this.tool.panels().volume_open
                    && this.panel_bounds.iter().any(|r| r.contains(px_f, py_f))
                {
                    let dy = match ev.delta {
                        ScrollDelta::Lines(d) => d.y,
                        ScrollDelta::Pixels(d) => f32::from(d.y) / 24.0,
                    };
                    if dy.abs() >= 0.01 && this.volume.status().is_editable() {
                        let step = if oly_ui::win32_window::is_shift_down() { 1.0 } else { 5.0 };
                        let dir = if dy > 0.0 { 1.0 } else { -1.0 };
                        this.nudge_volume(dir * step, false);
                        cx.notify();
                    }
                    return;
                }
                // Direct scroll wheel on the main window Volume icon adjusts volume with Toast feedback.
                if !this.tool.panels().any_open()
                    && !this.settings.open
                    && this
                        .hot
                        .iter()
                        .any(|(h, r)| *h == Hot::Volume && r.contains(px_f, py_f))
                {
                    let dy = match ev.delta {
                        ScrollDelta::Lines(d) => d.y,
                        ScrollDelta::Pixels(d) => f32::from(d.y) / 24.0,
                    };
                    if dy.abs() >= 0.01 {
                        let step = if oly_ui::win32_window::is_shift_down() { 1.0 } else { 5.0 };
                        let dir = if dy > 0.0 { 1.0 } else { -1.0 };
                        this.nudge_volume(dir * step, true);
                        cx.notify();
                    }
                    return;
                }
                if this.tool.panels().more_open
                    && !this.picker_open
                    && this.more_dock_rect.is_some_and(|r| r.contains(px_f, py_f))
                {
                    use crate::player::ui_v2::more_menu::MoreDockPage;
                    let dy = match ev.delta {
                        ScrollDelta::Lines(d) => d.y,
                        ScrollDelta::Pixels(d) => f32::from(d.y) / 24.0,
                    };
                    if this.more_dock_page == MoreDockPage::Sync && this.sync.enabled() {
                        if dy.abs() >= 0.01 {
                            let mult = if oly_ui::win32_window::is_shift_down() { 10 } else { 1 };
                            let dir = if dy > 0.0 { 1 } else { -1 };
                            this.nudge_sync(dir * mult * 200);
                            cx.notify();
                        }
                        return;
                    }
                    if matches!(this.more_dock_page, MoreDockPage::Lyrics | MoreDockPage::Media)
                        && this.more_dock_max_scroll_x > 0.5
                    {
                        let delta_px = crate::player::ui_v2::more_menu::scroll_delta_to_strip_px(ev.delta);
                        if delta_px.abs() >= 0.5 {
                            let next = (this.more_dock_scroll_x.target() as f32 + delta_px)
                                .clamp(0.0, this.more_dock_max_scroll_x);
                            this.more_dock_scroll_x.set_target_position(next as f64);
                            cx.notify();
                        }
                        return;
                    }
                }
                if this.picker_open && this.panel_bounds.iter().any(|r|r.contains(p.x.into(),p.y.into())) {
                    if this.manual_search.open && this.picker_kind == PickerKind::Lyrics {
                        let px_f: f32 = p.x.into();
                        let py_f: f32 = p.y.into();
                        if this.panel_bounds.get(1).is_some_and(|r| r.contains(px_f, py_f))
                            || this.panel_bounds.first().is_some_and(|r| r.contains(px_f, py_f))
                        {
                            let row_h = crate::player::ui_v2::more_menu::COMPACT_SEARCH_ROW_H;
                            let delta=match ev.delta{ScrollDelta::Pixels(d)=>f32::from(d.y),ScrollDelta::Lines(d)=>d.y*row_h*0.85};
                            let cap = 4usize;
                            let max_px=this.manual_search.candidates.len().saturating_sub(cap) as f32 * row_h;
                            let next=((this.manual_search.scroll_spring.target() as f32) - delta).clamp(0.0, max_px);
                            this.manual_search.scroll_spring.set_target_position(next as f64);
                            cx.notify();return;
                        }
                    }
                    let delta=match ev.delta{ScrollDelta::Pixels(d)=>f32::from(d.y),ScrollDelta::Lines(d)=>d.y*VERSION_ROW*0.85};
                    let max_px=this.candidates().len().saturating_sub(this.picker_capacity) as f32 * VERSION_ROW;
                    let next=((this.picker_scroll_spring.target() as f32) - delta).clamp(0.0, max_px);
                    this.picker_scroll_spring.set_target_position(next as f64);
                    cx.notify();return;
                }
                if this.settings.open {
                    if this.settings.modal.is_some() {
                        return;
                    }
                    let delta=match ev.delta {ScrollDelta::Pixels(d)=>f32::from(d.y),ScrollDelta::Lines(d)=>d.y*48.0};
                    if let Some(panel_r) = this.panel_bounds.last().copied() {
                        if let Some(d) = this.settings.dropdown_layout(panel_r) {
                            if d.rect.contains(p.x.into(), p.y.into()) {
                                this.settings.wheel_choice_scroll(delta, d.max_scroll);
                                cx.notify();
                                return;
                            }
                        }
                    }
                    if let Some(panel_r) = this.panel_bounds.last().copied().filter(|r| r.contains(p.x.into(), p.y.into())) {
                        this.settings.close_choice();
                        let max_s = this.settings.max_scroll(panel_r);
                        this.settings.wheel_scroll(delta, max_s);
                        cx.notify();return;
                    }
                }
                let x=f32::from(p.x);let y=f32::from(p.y);
                let viewport=this.metrics(_window,cx).lyric_viewport;
                if this.tool.mode()==Some(Mode::Mini)
                    || (this.tool.mode()==Some(Mode::Lyrics) && this.portrait_target < 0.5)
                    || (this.tool.mode()==Some(Mode::Window) && this.lyrics_hidden())
                    || !viewport.contains(x,y)
                    || this.panel_bounds.iter().any(|r|r.contains(x,y))
                {return;}
                let scrolled = if this.amll_active() {
                    let (delta_y, pixel_mode) = match ev.delta {
                        ScrollDelta::Pixels(d) => (-f32::from(d.y) as f64, true),
                        ScrollDelta::Lines(d) => (-d.y as f64, false),
                    };
                    this.amll.on_wheel(delta_y, pixel_mode, now)
                } else {
                    this.scroll.on_scroll(ev, now)
                };
                if scrolled {
                    this.browse_idle_ms = now;
                    cx.notify();
                }
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    let now = this.now_ms();
                    this.record_cursor_activity(now);
                    window.focus(&this.focus, cx);
                    let mx: f32 = ev.position.x.into();
                    let my: f32 = ev.position.y.into();
                    // Intercept all OS caption double-clicks so compact/other modes never maximize,
                    // and Mode::Window toggles true GPUI fullscreen (matching F11) on blank drag areas.
                    if ev.click_count >= 2 {
                        cx.stop_propagation();
                        if this.settings_host.is_none()
                            && !this.wp.active
                            && this.tool.mode() == Some(Mode::Window)
                            && !this.tool.panels().any_open()
                            && !this.settings.open
                            && !this.picker_open
                            && !this.panel_bounds.iter().any(|r| r.contains(mx, my))
                            && pointer_hit(&this.hot, &this.panel_bounds, mx, my).is_none()
                            && (this.lyrics_hidden()
                                || !this.metrics(window, cx).lyric_viewport.contains(mx, my))
                        {
                            this.activate(Some(Hot::WindowFullscreen), mx, my);
                            cx.notify();
                            return;
                        }
                    }
                    this.on_down(mx, my, window.is_window_active());
                    if this.manual_search.open && this.picker_open && this.picker_kind == PickerKind::Lyrics {
                        if let Some((_, rect)) = this.hot.iter().find(|(h, _)| *h == Hot::ManualSearchInput).copied() {
                            if rect.contains(mx, my) {
                                this.manual_search.focused = true;
                                if this.manual_search.prefill_untouched {
                                    this.manual_search.field.clear();
                                    this.manual_search.prefill_untouched = false;
                                } else {
                                    let idx = this.manual_search.field.hit_char_index(
                                        window, rect.x, rect.w, 10.0, 12.0, 12.0, false, mx,
                                    );
                                    if ev.modifiers.shift {
                                        this.manual_search.field.extend_selection(idx);
                                    } else {
                                        this.manual_search.field.set_cursor(idx);
                                    }
                                    this.text_drag = Some((rect, false));
                                }
                            }
                        }
                    }
                    if this.settings.open {
                        let panel_r = this
                            .panel_bounds
                            .last()
                            .copied()
                            .unwrap_or(Box4::new(0.0, 0.0, 540.0, 440.0));
                        if let Some((rect, secret)) = this.settings.active_text_rect(panel_r) {
                            if rect.contains(mx, my) {
                                if let Some(field) = this.settings.active_text_field_mut() {
                                    let idx = field.hit_char_index(
                                        window, rect.x, rect.w, 10.0, 12.0, 12.0, secret, mx,
                                    );
                                    if ev.modifiers.shift {
                                        field.extend_selection(idx);
                                    } else {
                                        field.set_cursor(idx);
                                    }
                                    this.text_drag = Some((rect, secret));
                                }
                            }
                        }
                    }
                    cx.notify();
                }),
            )
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                    let now = this.now_ms();
                    this.record_cursor_activity(now);
                    window.focus(&this.focus, cx);
                    this.on_right_down(ev.position.x.into(), ev.position.y.into());
                    cx.notify();
                }),
            )
            .on_drop::<gpui::ExternalPaths>(cx.listener(|this, paths: &gpui::ExternalPaths, _window, cx| {
                if let Some(dir) = paths.0.iter().find(|p| p.is_dir()) {
                    let dir_str = dir.to_string_lossy().to_string();
                    this.change_setting(oly_core::config::keys::LYRICS_CUSTOM_DIR, serde_json::json!(dir_str));
                    if let Some(live) = this.live.as_mut() {
                        live.local_folder.set_dir(Some(dir.clone()));
                        live.status = "已添加本地歌词目录，正在后台扫描匹配…".into();
                    }
                    this.settings.status = "已设置本地歌词扫描目录，正在后台建立索引…".into();
                    cx.notify();
                } else if let Some(path) = paths
                    .0
                    .iter()
                    .find(|p| oly_engine::custom_lyrics::is_supported_lyric_file(p))
                {
                    this.import_lyric_file(path, true);
                    cx.notify();
                }
            }))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, window, cx| {
                let next_pos = (f32::from(ev.position.x), f32::from(ev.position.y));
                let moved = this.cursor.is_none_or(|(px, py)| {
                    (px - next_pos.0).abs() > 0.5 || (py - next_pos.1).abs() > 0.5
                });
                this.cursor = Some(next_pos);
                let now = this.now_ms();
                if moved {
                    this.record_cursor_activity(now);
                    this.lyric_note_pointer_activity(now);
                }
                if moved && this.mode_transition.is_none() {
                    let vp = window.viewport_size();
                    let vp_w = f32::from(vp.width);
                    let vp_h = f32::from(vp.height);
                    let cur_mode = this.tool.mode();
                    let wake_band = if matches!(cur_mode, Some(Mode::Lyrics | Mode::Album)) {
                        let s = if cur_mode == Some(Mode::Lyrics) {
                            (vp_w / 380.0).clamp(0.84, 1.47)
                        } else {
                            1.0
                        };
                        // Hysteresis: narrow bottom strip wakes the playbar without accidental
                        // triggers while browsing lyrics; once open, the full playbar band
                        // keeps it awake while operating progress & buttons.
                        if this.compact_chrome_alpha > 0.08 {
                            166.0 * s
                        } else {
                            44.0 * s
                        }
                    } else if this.window_chrome_alpha > 0.08 {
                        190.0
                    } else {
                        82.0
                    };
                    let over_wide_controls = cur_mode == Some(Mode::Window)
                        && this.chrome.progress.w > 1.0
                        && next_pos.0 >= this.chrome.progress.x - 40.0
                        && next_pos.0 <= this.chrome.progress.right() + 48.0
                        && next_pos.1 >= this.chrome.progress.y - 26.0
                        && next_pos.1 <= this.chrome.play.bottom() + 26.0;
                    if next_pos.1 > vp_h - wake_band || over_wide_controls {
                        this.chrome_wake_ms = now;
                    }
                }
                if ev.dragging() {
                    if let Some((rect, secret)) = this.text_drag {
                        if this.manual_search_input_active() {
                            let idx = this.manual_search.field.hit_char_index(
                                window, rect.x, rect.w, 10.0, 12.0, 12.0, secret, next_pos.0,
                            );
                            this.manual_search.field.extend_selection(idx);
                        } else if let Some(field) = this.settings.active_text_field_mut() {
                            let idx = field.hit_char_index(
                                window, rect.x, rect.w, 10.0, 12.0, 12.0, secret, next_pos.0,
                            );
                            field.extend_selection(idx);
                        }
                    } else {
                        this.on_drag(next_pos.0, next_pos.1);
                    }
                }
                cx.notify();
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseUpEvent, _window, cx| {
                    let now = this.now_ms();
                    this.record_cursor_activity(now);
                    this.on_up(ev.position.x.into(),ev.position.y.into());
                    cx.notify();
                }),
            )
            .on_mouse_up_out(MouseButton::Left, cx.listener(|this, ev: &MouseUpEvent, _window, cx| {
                let now = this.now_ms();
                this.record_cursor_activity(now);
                this.on_up(ev.position.x.into(), ev.position.y.into());
                cx.notify();
            }))
            .on_key_down(cx.listener(|this, ev: &KeyDownEvent, _window, cx| {
                let now = this.now_ms();
                this.record_cursor_activity(now);
                let key = ev.keystroke.key.as_str();
                let ctrl = ev.keystroke.modifiers.control;
                let shift = ev.keystroke.modifiers.shift;
                if this.settings.open && matches!(this.settings.modal, Some(settings::SettingsModal::PrivacyPolicy)) {
                    if matches!(key, "escape" | "enter" | "return") {
                        this.settings.handle_modal_key(key, now);
                    }
                    cx.stop_propagation();
                    cx.notify();
                    return;
                }
                if this.manual_search_input_active() {
                    match this.manual_search.field.handle_key_event(key, ctrl, shift, cx) {
                        oly_ui::text_input::TextKeyOutcome::Submit => {
                            this.submit_manual_search();
                            cx.stop_propagation();
                            cx.notify();
                        }
                        oly_ui::text_input::TextKeyOutcome::Cancel => {
                            this.close_manual_search_page();
                            cx.stop_propagation();
                            cx.notify();
                        }
                        oly_ui::text_input::TextKeyOutcome::Edited => {
                            this.manual_search.prefill_untouched = false;
                            cx.stop_propagation();
                            cx.notify();
                        }
                        oly_ui::text_input::TextKeyOutcome::Handled => {
                            if matches!(key, "left" | "right" | "home" | "end") {
                                this.manual_search.prefill_untouched = false;
                            }
                            cx.stop_propagation();
                            cx.notify();
                        }
                        oly_ui::text_input::TextKeyOutcome::Ignored => {}
                    }
                    return;
                }
                if this.settings.open && this.settings.active_text_field().is_some() {
                    let is_modal = this.settings.modal.is_some();
                    if ctrl && key == "a" {
                        if let Some(field) = this.settings.active_text_field_mut() {
                            field.select_all();
                        }
                        cx.stop_propagation();
                        cx.notify();
                    } else if ctrl && key == "c" {
                        if !this.settings.active_text_is_secret() {
                            if let Some(sel) = this.settings.selected_text() {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(sel));
                            }
                        }
                        cx.stop_propagation();
                    } else if ctrl && key == "x" {
                        if !this.settings.active_text_is_secret() {
                            if let Some(sel) = this.settings.selected_text() {
                                cx.write_to_clipboard(gpui::ClipboardItem::new_string(sel));
                                if let Some(field) = this.settings.active_text_field_mut() {
                                    field.backspace();
                                }
                                cx.notify();
                            }
                        }
                        cx.stop_propagation();
                    } else if ctrl && key == "v" {
                        if let Some(text) = cx.read_from_clipboard().and_then(|c| c.text()) {
                            if let Some(field) = this.settings.active_text_field_mut() {
                                field.insert_text(&text);
                            }
                            cx.notify();
                        }
                        cx.stop_propagation();
                    } else if matches!(
                        key,
                        "enter" | "return" | "escape" | "backspace" | "delete" | "tab"
                            | "left" | "right" | "home" | "end"
                    ) {
                        if is_modal {
                            this.settings.handle_modal_key_with_shift(key, shift, now);
                        } else {
                            this.settings.edit_key_with_shift(key, shift, now);
                        }
                        cx.stop_propagation();
                        cx.notify();
                    }
                    // Printable characters fall through to TranslateMessage -> WM_CHAR / IME
                    // so EntityInputHandler handles both direct typing and CJK composition cleanly.
                    return;
                }
                this.on_key_with_mods(key, ctrl, shift);
                cx.notify();
            }))
            .child(canvas)
            .children(drag_regions.into_iter().map(|r|div().absolute().left(px(r.x)).top(px(r.y)).w(px(r.w)).h(px(r.h)).window_control_area(WindowControlArea::Drag)))
            .children(fold_obstacle.then(|| {
                div()
                    .id("fold-hit")
                    .absolute()
                    .left(px(fold_box.x))
                    .top(px(fold_box.y))
                    .w(px(fold_box.w))
                    .h(px(fold_box.h))
                    .cursor_pointer()
            }));

        // Leaving the window drops hover feedback.
        root = root.on_mouse_down_out(cx.listener(|this, _ev, _window, cx| {
            this.cursor = None;
            this.cancel_press();
            cx.notify();
        }));
        root.into_any_element()
    }
}
