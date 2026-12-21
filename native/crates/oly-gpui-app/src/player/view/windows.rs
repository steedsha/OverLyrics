//! Child windows (settings, desktop lyrics), picker actions, QA scenarios, and evidence reports.

use super::*;

impl PlayerView {
    /// Renders the last painted frame to an offscreen texture and writes it as
    /// a PNG. Nothing is presented, so a viewport larger than the free space on
    /// the screen can still be captured.
    pub(super) fn take_offscreen_capture(&mut self, window: &mut Window) {
        #[cfg(feature = "qa-capture")]
        {
            let Some(path) = self.cfg.capture_rgba.clone() else {
                return;
            };
            match window.render_to_image() {
                Ok(image) => {
                    if let Some(parent) = path.parent() {
                        if let Err(error) = std::fs::create_dir_all(parent) {
                            log::warn!("{}: {error:#}", parent.display());
                        }
                    }
                    match image.save(&path) {
                        Ok(()) => log::info!(
                            "offscreen capture: {} ({}x{}) at {:.0}ms",
                            path.display(),
                            image.width(),
                            image.height(),
                            self.position_ms
                        ),
                        Err(error) => log::warn!("{}: {error:#}", path.display()),
                    }
                }
                Err(error) => log::warn!("offscreen capture failed: {error:#}"),
            }
        }
        #[cfg(not(feature = "qa-capture"))]
        {
            let _ = window;
            log::warn!("--capture-rgba needs the qa-capture feature");
        }
    }

    /// Writes the run's evidence: the swap chain's own cadence series and a
    /// summary naming what was actually on screen (fonts, rows, frames).
    pub(super) fn write_reports(&mut self) {
        let Some(dir) = self.cfg.evidence_dir.as_ref() else {
            return;
        };
        if let Err(error) = std::fs::create_dir_all(dir) {
            log::warn!("evidence dir {}: {error:#}", dir.display());
            return;
        }
        let cadence = dir.join("present-report.json");
        if let Err(error) = std::fs::write(&cadence, self.cadence.report()) {
            log::warn!("{}: {error:#}", cadence.display());
        }
        let (latin,cjk)=(self.display.font_family,self.display.trans_font_family);
        let _=std::fs::write(dir.join("display-report.json"),serde_json::to_vec_pretty(&self.settings.effective()).unwrap());
        let summary = format!(
            concat!(
                "{{
",
                "  \"frames\": {},
",
                "  \"rows\": {},
",
                "  \"durationMs\": {:.0},
",
                "  \"positionMs\": {:.0},
",
                "  \"playing\": {},
",
                "  \"latinFamily\": \"{}\",
",
                "  \"latinRegistered\": {},
",
                "  \"cjkFamily\": \"{}\",
",
                "  \"cjkRegistered\": {},
",
                "  \"cjkStatus\": \"{}\",
",
                "  \"shapedRows\": {},
",
                "  \"shapeHits\": {},
",
                "  \"shapeMisses\": {},
",
                "  \"glassError\": {}
",
                "}}
"
            ),
            self.frames,
            self.rows.len(),
            self.duration_ms,
            self.position_ms,
            self.playing,
            latin,
            fonts::has_family(&self.fonts.all, latin),
            cjk,
            fonts::has_family(&self.fonts.all, cjk),
            fonts::cjk_status(&self.fonts),
            self.shaper.shaped_rows,
            self.shaper.hits,
            self.shaper.misses,
            match self.glass.more.as_mut().and_then(|g| g.take_error()) {
                Some(e) => format!("{e:?}"),
                None => "null".to_string(),
            }
        );
        let live_now = Self::live_now_ms();
        let input_state=serde_json::json!({"offsetMs":self.sync.offset_ms(),"lyricTimeMs":self.lyric_time(),"mediaTimeMs":self.live.as_ref().map(|l|l.model.media_position(live_now)).unwrap_or(self.position_ms),"offsetEnabled":self.sync.enabled(),"scope":self.sync.scope_label(),"bounds":format!("{:?}",self.last_window_bounds),"mode":format!("{:?}",self.tool.mode())});
        let _=std::fs::write(dir.join("input-report.json"),serde_json::to_vec_pretty(&input_state).unwrap());
        let path = dir.join("player-report.json");
        if let Some(live) = self.live.as_ref() {
            let state = serde_json::json!({
                "mode": "live-experiment", "generation": live.model.generation(),
                "packet": live.model.packet.as_ref().map(|p| serde_json::json!({
                    "app": p.app, "title": p.title, "artist": p.artist,
                    "durationMs": p.duration_ms, "positionMs": p.position_ms,
                    "playing": p.is_playing(), "artworkPresent": p.cover.is_some(),
                })), "candidates": live.candidates.len(),
                "status": live.status, "rows": self.rows.len(),
            });
            let _ = std::fs::write(dir.join("live-report.json"), serde_json::to_vec_pretty(&state).unwrap());
        }
        if let Err(error) = std::fs::write(&path, summary) {
            log::warn!("{}: {error:#}", path.display());
        }

        // The panel path is what decides whether the glass work reaches the
        // screen, so the run states it directly instead of leaving it to be
        // inferred from pixels: which panels were open, how many surfaces were
        // stacked, and which scripted steps actually fired.
        let more_probe = self.glass.more.as_mut().map(|g| g.probe());
        let volume_probe = self.glass.volume.as_mut().map(|g| g.probe());
        let picker_probe = self.glass.picker.as_mut().map(|g| g.probe());
        let panels = serde_json::json!({
            "panelsPainted": self.panels_painted,
            "moreOpen": self.tool.panels().more_open,
            "volumeOpen": self.tool.panels().volume_open,
            "pickerOpen": self.picker_open,
            "hotRects": self.hot.len(),
            "moreGlass": self.glass.more.is_some(),
            "volumeGlass": self.glass.volume.is_some(),
            "pickerGlass": self.glass.picker.is_some(),
            "moreProbe": more_probe,
            "volumeProbe": volume_probe,
            "pickerProbe": picker_probe,
            "scenarioNext": self.scenario.as_ref().map(|s| s.next).unwrap_or(0),
            "scenarioTotal": self.scenario.as_ref().map(|s| s.steps.len()).unwrap_or(0),
            "acts": self.acts,
        });
        let path = dir.join("panel-report.json");
        if let Err(error) = std::fs::write(&path, panels.to_string()) {
            log::warn!("{}: {error:#}", path.display());
        }
        log::info!(
            "run complete: {} frames, {} rows, cadence p50 {:.3} ms",
            self.frames,
            self.rows.len(),
            self.cadence.percentiles().0
        );
    }

    /// Runs at most one due step after input geometry exists. Each arm reaches the same
    /// function a real input event would (`on_scroll`, `on_down`, `on_drag`,
    /// `on_key`) so nothing here can pass while the listener path is broken.
    pub(super) fn apply_scenario(&mut self, now: f64, window: &mut Window, cx:&mut Context<Self>) {
        // GPU/asset startup may exceed the first action time. Never consume a
        // pointer action before the first painted hit map has been installed.
        if self.hot.is_empty() { return; }
        let Some(scenario) = self.scenario.as_mut() else {
            return;
        };
        let due:Vec<Act>=scenario.take_due(now).into_iter().collect();
        self.acts += due.len() as u64;
        for act in due {
            log::info!("[scenario] act={act:?} now={now:.1} frames={} mode={:?} settings={} more={} hot={}",self.frames,self.tool.mode(),self.settings.open,self.tool.panels().more_open,self.hot.len());
            match act {
                Act::DetailsMode=>{self.pending_mode=Some(1);}
                Act::SetMode(m)=>{self.pending_mode=Some(m);}
                Act::ProbeBounds(expect_fs, expect_w, expect_h)=>{
                    let b=window.bounds();
                    let w=f32::from(b.size.width);
                    let h=f32::from(b.size.height);
                    log::info!("[fullscreen-roundtrip] fs={} bounds={:?} resizable={}",window.is_fullscreen(),b,window.is_resizable());
                    assert_eq!(window.is_fullscreen(), expect_fs, "fullscreen state mismatch: bounds={b:?}");
                    if !expect_fs {
                        assert!((w-expect_w).abs()<=2. && (h-expect_h).abs()<=2., "expected size ({expect_w}x{expect_h}), got ({w}x{h}) bounds={b:?}");
                    }
                }
                Act::VersionProbe=>{
                    let rows=self.candidates();assert_eq!(rows.len(),2);assert_eq!(rows[0].timing_badge,Some("逐字"));assert!(rows[0].has_translation);assert_eq!(rows[1].timing_badge,Some("逐行"));assert!(!rows[1].has_translation);
                    assert!(rows.iter().all(|r|!r.id.contains("below") && !r.id.contains("unknown")));
                    let before=rows[1].smart_translation;let (_,r)=self.hot.iter().find(|(h,_)|*h==Hot::SmartTranslation(1)).copied().expect("row translation button");let(x,y)=r.centre();self.click_at(x,y);
                    assert_ne!(before,self.candidates()[1].smart_translation);
                    #[cfg(feature="qa-capture")]
                    if let Some(dir)=&self.cfg.evidence_dir{window.render_to_image().unwrap().save(dir.join("versions.png")).unwrap();}
                }
                Act::SettingsShot(app)=>{
                    assert_eq!(self.settings.kind,if app{settings::SettingsKind::Application}else{settings::SettingsKind::Lyrics});
                    assert!(self.settings.open,"settings kind={:?} mode={:?} pending={:?} hot={:?}",self.settings.kind,self.tool.mode(),self.children.pending_settings_window,self.hot);
                    #[cfg(feature="qa-capture")]
                    if let Some(dir)=&self.cfg.evidence_dir{let _=std::fs::create_dir_all(dir);window.render_to_image().unwrap().save(dir.join(if app{"application.png"}else{"lyrics.png"})).unwrap();}
                }
                Act::LensDragStart(which)=>{
                    let target = if which==0 {
                        self.hot.iter().find(|(h,_)|*h==Hot::MenuMode(2)).map(|(_,r)|r.centre())
                    } else {
                        self.hot.iter().find(|(h,_)|*h==Hot::SettingsPage(0)).map(|(_,r)|r.centre())
                    }.expect("lens drag start target");
                    self.cursor=Some(target);self.on_down(target.0,target.1,true);
                }
                Act::LensDragMove(which)=>{
                    let target = if which==0 {
                        let a=self.hot.iter().find(|(h,_)|*h==Hot::MenuMode(1)).unwrap().1.centre();
                        let b=self.hot.iter().find(|(h,_)|*h==Hot::MenuMode(2)).unwrap().1.centre();
                        ((a.0+b.0)*0.5,a.1)
                    } else {
                        self.hot.iter().find(|(h,_)|*h==Hot::SettingsPage(1)).unwrap().1.centre()
                    };
                    self.cursor=Some(target);self.on_drag(target.0,target.1);
                }
                Act::LensDragEnd=>{
                    let target=self.cursor.unwrap_or((0.,0.));self.on_up(target.0,target.1);
                }
                Act::LensShot(_name)=>{
                    #[cfg(feature="qa-capture")]
                    if let Some(dir)=&self.cfg.evidence_dir{let _=std::fs::create_dir_all(dir);window.render_to_image().unwrap().save(dir.join(_name)).unwrap();}
                }
                Act::BackgroundShot(_i)=>{
                    #[cfg(feature="qa-capture")]
                    if let Some(dir)=&self.cfg.evidence_dir{let _=std::fs::create_dir_all(dir);window.render_to_image().unwrap().save(dir.join(format!("frame-{_i}.png"))).unwrap();}
                }
                Act::FocusAway=>{
                    log::info!("[focus-qa] creating auxiliary window at {now:.1}ms");
                    #[cfg(feature="qa-capture")]
                    {let _=gpui_kit::open_window(WindowOptions{window_bounds:Some(WindowBounds::Windowed(gpui_kit::bounds(point(px(0.),px(0.)),size(px(100.),px(100.))))),titlebar:Some(TitlebarOptions{title:Some("Focus QA".into()),..Default::default()}),..Default::default()},cx,|_,cx|cx.new(|_|CornerBackdrop));}
                    log::info!("[focus-qa] auxiliary window opened at {now:.1}ms");
                }
                Act::FrameSample=>{assert!(!window.is_window_active());self.qa_frame_sample=Some((self.frames,now));}
                Act::FrameRate=>{
                    assert!(!window.is_window_active());let (frames,start)=self.qa_frame_sample.take().unwrap();let fps=(self.frames-frames) as f64*1000./(now-start);
                    log::info!("[focus-qa] inactive_fps={fps:.2}");assert!(fps>45.,"inactive cadence unexpectedly low: {fps}");
                    if let Some(dir)=&self.cfg.evidence_dir{let _=std::fs::write(dir.join("inactive-fps.txt"),format!("fps={fps:.2}\nactive=false\n"));}
                }
                Act::HoverLyric=>{
                    let m=self.metrics(window, cx);
                    self.cursor=Some((m.lyrics.x+30.,m.lyrics.y+m.lyrics.h*0.42));
                }
                Act::DetailsShortcut=>{self.activate(Some(Hot::MoreRow(4)),0.,0.);self.on_key("s");assert!(!self.settings.open,"external lyrics settings replace the inset sheet");}
                Act::DetailsProbe=>{
                    let child=self.children.settings_child.expect("settings sidecar must be created");
                    let host=window.bounds();let area=window.display(cx).unwrap().visible_bounds();
                    let b=|b:gpui_kit::Bounds<Pixels>|Box4::new(b.origin.x.into(),b.origin.y.into(),b.size.width.into(),b.size.height.into());
                    let (expected,side)=oly_ui::details::side_panel(b(host),b(area),380.);
                    let actual=child.update(cx,|_,w,_|b(w.bounds())).expect("settings sidecar must remain open");
                    #[cfg(feature="qa-capture")]
                    child.update(cx,|_,w,_|{
                        let image=w.render_to_image().expect("sidecar alpha capture");
                        // Empty footer, away from text, controls and edge shadows.
                        let pixel=image.get_pixel(image.width()/2,image.height()-30).0;
                        assert!(pixel[3]>20 && pixel[3]<110,"desktop backdrop must remain visible through sheet: {pixel:?}");
                        if let Some(dir)=&self.cfg.evidence_dir{
                            let _=std::fs::create_dir_all(dir);
                            image.save(dir.join("sidecar-alpha.png")).expect("save sidecar alpha");
                            std::fs::write(dir.join("backdrop.txt"),format!("native=Blurred footer_rgba={pixel:?}\n")).expect("save alpha evidence");
                        }
                    }).expect("sidecar capture window");
                    assert!((actual.x-expected.x).abs()<=1. && (actual.y-expected.y).abs()<=1. && (actual.w-expected.w).abs()<=1. && (actual.h-expected.h).abs()<=1.);
                    if let Some(dir)=&self.cfg.evidence_dir{let _=std::fs::create_dir_all(dir);let _=std::fs::write(dir.join("sidecar.txt"),format!("side={side:?} host={host:?} actual={actual:?} expected={expected:?}\n"));}
                }
                Act::DetailsColor=>{let _=self.children.settings_child_view.clone().unwrap().update(cx,|child,cx|{child.settings.set_kind(settings::SettingsKind::Application);child.settings.page=4;child.settings.scroll=0.;child.settings.open_choice=Some(4);cx.notify();});}
                Act::DetailsColorProbe=>{
                    #[cfg(feature="qa-capture")]
                    {
                        let d=self.children.settings_child_view.clone().unwrap().update(cx,|child,_|child.settings.dropdown_layout(Settings::panel_for(settings::SettingsKind::Application,380.,650.)).expect("accent list")).unwrap();
                        assert!(d.is_color);
                        self.children.settings_child.unwrap().update(cx,|_,w,_|{
                            let image=w.render_to_image().expect("accent list capture");let scale=w.scale_factor();
                            let pixel=image.get_pixel(((d.rect.right()-12.)*scale) as u32,((d.rect.bottom()-12.)*scale) as u32).0;
                            assert!(pixel[3]>90 && pixel[3]<160,"accent list must not accumulate dark shadows: {pixel:?}");
                            if let Some(dir)=&self.cfg.evidence_dir{image.save(dir.join("accent-alpha.png")).unwrap();std::fs::write(dir.join("accent.txt"),format!("rgba={pixel:?}\n")).unwrap();}
                        }).unwrap();
                    }
                }
                Act::DetailsDrag=>{
                    let (key,before,after)=self.children.settings_child_view.clone().unwrap().update(cx,|child,cx|{
                        let panel=child.panel_bounds.last().copied().expect("settings panel");
                        if !child.settings.rows(panel).iter().any(|(_,item,_)|matches!(item.control,Control::Switch)) {
                            child.settings.set_scroll_immediate(child.settings.max_scroll(panel));
                            child.hot.retain(|(h,_)|!matches!(h,Hot::SettingSlider(_)|Hot::SettingChoice(_)));
                            for (i,item,row) in child.settings.rows(panel) {
                                child.hot.push((match item.control.slider_bounds() {Some(_)=>Hot::SettingSlider(i as u8),None=>Hot::SettingChoice(i as u8)},match item.control.slider_bounds(){Some(_)=>Box4::new(row.x+8.0,row.y+26.0,row.w-16.0,27.0),None=>row}));
                            }
                        }
                        let (index,item,row)=child.settings.rows(panel).into_iter().find(|(_,item,_)|matches!(item.control,Control::Switch)).expect("visible switch");
                        let before=child.settings.value(item.key).as_bool().unwrap();let track=oly_ui::details::switch_track(row);
                        let centre=track.centre();
                        // Large rubber pull (>10px) stretches like a jelly band and cancels click without toggling.
                        child.on_down(centre.0,centre.1,true);child.on_drag(centre.0+28.0,centre.1);
                        assert_eq!(child.settings.value(item.key).as_bool(),Some(before));
                        child.on_up(centre.0+28.0,centre.1);
                        assert_eq!(child.settings.value(item.key).as_bool(),Some(before));
                        assert!(child.active_switch_rubber.is_none());
                        // Normal click within 10px toggles the switch.
                        child.on_down(centre.0,centre.1,true);child.on_up(centre.0,centre.1);
                        let after=child.settings.value(item.key).as_bool().unwrap();assert_ne!(before,after);assert!(child.active_switch_rubber.is_none());
                        let _=index;cx.notify();(item.key,before,after)
                    }).expect("sidecar drag");
                    if let Some(dir)=&self.cfg.evidence_dir{let _=std::fs::write(dir.join("switch.txt"),format!("key={key} before={before} after={after} preview_did_not_commit=true\n"));}
                }
                Act::DetailsClose=>{assert_eq!(self.settings.value(oly_core::config::keys::SHOW_TRANSLATION).as_bool(),Some(false),"sidecar drafts must reach player");let _=self.children.settings_child_view.clone().unwrap().update(cx,|child,cx|{child.activate(Some(Hot::SettingsClose),0.,0.);cx.notify();});}
                Act::DetailsClosed=>{
                    assert!(self.children.settings_child.unwrap().update(cx,|_,_,_|()).is_err(),"settings close must remove only the sidecar");
                    assert_eq!(self.tool.mode(),Some(Mode::Lyrics));
                    if let Some(dir)=&self.cfg.evidence_dir{let _=std::fs::write(dir.join("close.txt"),"sidecar_closed=true player_still_running=true\n");}
                }
                Act::Pause => self.playing = false,
                Act::Resume => self.playing = true,
                Act::Wheel(dy) => {
                    let ev = ScrollEvent {
                        position: point(px(0.0), px(0.0)),
                        delta: ScrollDelta::Pixels(point(px(0.0), px(dy as f32))),
                        modifiers: Modifiers::default(),
                        touch_phase: TouchPhase::Moved,
                        source: ScrollSource::Pointer,
                    };
                    self.scroll.on_scroll(&ev, now);
                }
                Act::ThumbDown=>{let(x,y)=self.chrome.scroll_thumb.centre();self.cursor=Some((x,y));self.on_down(x,y,true);},
                Act::ThumbMove(dy)=>{if let Some((y,_))=self.drag_thumb{let x=self.chrome.scroll_thumb.centre().0+8.;self.cursor=Some((x,y+dy as f32));self.on_drag(x,y+dy as f32);}},
                Act::ThumbUp=>{let(x,y)=self.cursor.unwrap_or(self.chrome.scroll_thumb.centre());self.on_up(x,y);},
                Act::ThumbDrag(dy) => {
                    let (x, y) = self.chrome.scroll_thumb.centre();
                    self.on_down(x,y,true);
                    self.on_drag(x, y + dy as f32);
                    self.cancel_press();
                }
                Act::OpenMore => {
                    let (x, y) = self.chrome.more.centre();
                    self.click_at(x, y);
                }
                Act::MoreRow(i) => {
                    if let Some(rect) = self.hot.iter().find(|(h, _)| *h == Hot::MoreRow(i)).map(|(_, r)| *r) {
                        let (x, y) = rect.centre();
                        log::info!("[scenario] menu row={i} hit={:?} rect={rect:?}",pointer_hit(&self.hot,&self.panel_bounds,x,y));
                        self.click_at(x, y);
                    }
                }
                Act::Pick(i) => {
                    // Pick the row the picker paints, through the same arm the
                    // pointer uses.
                    if let Some((_, rect)) = self
                        .hot
                        .iter()
                        .find(|(h, _)| *h == Hot::Candidate(i))
                    {
                        let (cx, cy) = rect.centre();
                        self.click_at(cx, cy);
                    }
                }
                Act::OpenVolume => {
                    let (x, y) = self.chrome.volume.centre();
                    self.click_at(x, y);
                }
                Act::Volume(v) => {
                    if let Some((_, rect)) = self
                        .hot
                        .iter()
                        .find(|(h, _)| *h == Hot::VolumeTrack)
                    {
                        let f = ((v - SLIDER_MIN) / (SLIDER_MAX - SLIDER_MIN)).clamp(0.0, 1.0) as f32;
                        self.click_at(rect.x + rect.w * f, rect.centre().1);
                    }
                }
                Act::ToggleTranslation => {
                    self.on_key("t");
                }
                Act::ToggleBreak => {
                    self.on_key("b");
                }
                Act::ClosePanels => {
                    self.on_key("escape");
                }
                Act::Resize(w, h) => {
                    window.resize(size(px(w as f32), px(h as f32)));
                }
            }
        }
    }

    pub(super) fn open_settings_window(&mut self, page: usize, window: &mut Window, cx: &mut Context<Self>) {
        self.cursor = None;
        let (sw, sh) = (632.0_f32, 496.0_f32);
        let host = window.bounds();
        let area = window.display(cx).map(|d| d.visible_bounds()).unwrap_or(host);
        let b = |b: gpui_kit::Bounds<Pixels>| {
            Box4::new(
                b.origin.x.into(),
                b.origin.y.into(),
                b.size.width.into(),
                b.size.height.into(),
            )
        };
        let (rect, side) = oly_ui::details::side_panel_sized(b(host), b(area), sw, sh);
        #[cfg(feature = "qa-capture")]
        if self.cfg.scenario.as_deref() == Some("settings-corners") {
            let _ = gpui_kit::open_window(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(gpui_kit::bounds(
                        point(px(rect.x - 8.), px(rect.y - 8.)),
                        size(px(rect.w + 16.), px(rect.h + 16.)),
                    ))),
                    titlebar: Some(TitlebarOptions {
                        title: Some("Corner QA background".into()),
                        appears_transparent: true,
                        ..Default::default()
                    }),
                    focus: false,
                    is_resizable: false,
                    ..Default::default()
                },
                cx,
                |_, cx| cx.new(|_| CornerBackdrop),
            );
        }
        self.open_settings_window_at(rect, Some(side), window.display(cx).map(|d| d.id()), page, true, cx);
    }

    /// Single unified entry point for all independent Settings windows (sidecar next
    /// to compact modes, or centered on screen from tray / wallpaper mode).
    pub(super) fn open_settings_window_at(
        &mut self,
        rect: Box4,
        side: Option<oly_ui::details::PanelSide>,
        display_id: Option<gpui_kit::DisplayId>,
        page: usize,
        reposition_existing: bool,
        cx: &mut Context<Self>,
    ) {
        let kind = settings::SettingsKind::Application;
        let sheet_title = "设置";
        let win_title = "设置 · OverLyrics";
        let page = page.min(settings::APPLICATION_PAGES.len().saturating_sub(1));
        let profile = self.settings.active_profile();
        let active_player = self.settings.active_player.clone();
        let has_local_lyrics = self
            .live
            .as_ref()
            .is_some_and(|l| l.custom_lyrics.has_any() || l.local_folder.has_any());
        if let Some(child) = self.children.settings_child {
            if child
                .update(cx, |_, w, _| {
                    w.set_window_title(win_title);
                    if reposition_existing {
                        w.set_bounds(gpui_kit::bounds(
                            point(px(rect.x), px(rect.y)),
                            size(px(rect.w), px(rect.h)),
                        ));
                    }
                    w.activate_window();
                })
                .is_ok()
            {
                if let Some(view) = &self.children.settings_child_view {
                    let _ = view.update(cx, |v, cx| {
                        if let Some(host) = v.settings_host.as_mut() {
                            host.side = side;
                        }
                        v.settings.profile = profile;
                        v.settings.active_player = active_player;
                        v.settings.has_local_lyrics = has_local_lyrics;
                        v.settings.set_kind(kind);
                        v.settings.open = true;
                        v.settings.page = page;
                        v.settings.title = sheet_title;
                        v.settings.set_scroll_immediate(0.0);
                        v.settings.close_choice();
                        v.sync_profile_display();
                        cx.notify();
                    });
                }
                return;
            }
            self.children.settings_child = None;
        }
        let parent = cx.weak_entity();
        let config = self.settings.config.clone();
        let store = self.settings.shared_store();
        let display_mode_label = self.settings.display_mode_label;
        let options = WindowOptions {
            inactive_frame_interval: None,
            window_bounds: Some(WindowBounds::Windowed(gpui_kit::bounds(
                point(px(rect.x), px(rect.y)),
                size(px(rect.w), px(rect.h)),
            ))),
            titlebar: Some(TitlebarOptions {
                title: Some(win_title.into()),
                appears_transparent: true,
                ..Default::default()
            }),
            window_background: WindowBackgroundAppearance::Blurred,
            is_resizable: false,
            is_minimizable: false,
            display_id,
            ..Default::default()
        };
        match gpui_kit::open_window(options, cx, move |w, cx| {
            cx.new(|cx| {
                let mut view = Self::new(
                    ViewConfig {
                        freeze_ms: Some(0.),
                        settings_only: true,
                        ..Default::default()
                    },
                    w,
                    cx,
                );
                view.settings = store.map(Settings::with_store).unwrap_or_default();
                view.settings.config = config.clone();
                view.settings.profile = profile;
                view.settings.display_mode_label = display_mode_label;
                view.settings.active_player = active_player;
                view.settings.has_local_lyrics = has_local_lyrics;
                view.settings.set_kind(kind);
                view.settings.open = true;
                view.settings.page = page;
                view.settings.title = sheet_title;
                view.settings_host = Some(SettingsHost {
                    parent,
                    side,
                    last_config: config,
                });
                view.playing = false;
                view.sync_profile_display();
                view.play_morph.set_target_position(0.0);
                view.play_morph.update(10.0);
                view
            })
        }) {
            Ok((child, view)) => {
                self.children.settings_child_view = Some(view.downgrade());
                if let Some(root) = child.downcast::<gpui_kit::base::Root>() {
                    let always_on_top = self.always_on_top;
                    let _ = root.update(cx, |r, w, cx| {
                        r.style().background = Some(gpui_kit::transparent_black().into());
                        if let Some(h) = oly_ui::win32_window::hwnd_from_window(w) {
                            oly_ui::win32_window::configure_blurred_popover_zorder(h, always_on_top);
                        }
                        cx.notify();
                    });
                }
                self.children.settings_child = Some(child);
                log::info!("[settings-window] side={side:?} bounds={rect:?}");
            }
            Err(error) => {
                log::warn!("settings window: {error}");
                self.settings_sheet_offset = [0.0, 0.0];
                self.settings_sheet_drag = None;
                self.settings.open = true;
            }
        }
    }


    pub(super) fn toggle_smart_translation_at(&mut self, i: usize) {
        if let Some(entry) = self.candidates().get(i) {
            let key = entry.smart_translation_key.clone();
            if !key.is_empty() {
                let on = !entry.smart_translation;
                let mut overrides = self.settings.config["lyrics"]["translationOverrides"]
                    .as_object()
                    .cloned()
                    .unwrap_or_default();
                overrides.insert(key, serde_json::json!(on));
                self.change_setting(
                    "lyrics.translationOverrides",
                    serde_json::Value::Object(overrides),
                );
            }
        }
    }

    pub(super) fn trigger_picker_import(&mut self) {
        if self.pending_import_rx.is_none() {
            let (tx, rx) = std::sync::mpsc::channel();
            self.pending_import_rx = Some(rx);
            std::thread::Builder::new()
                .name("lyric-file-dialog".into())
                .spawn(move || {
                    let _ = tx.send(oly_platform_win::file_dialog::pick_lyric_file());
                })
                .ok();
        }
    }

    pub(super) fn trigger_picker_refresh(&mut self) {
        self.picker_refresh_spinning = true;
        let locked_rows = self.candidates().len().clamp(1, 4);
        if let Some(live) = self.live.as_mut() {
            live.search.clear_cache();
            self.picker_scroll_spring.set_position(0.0);
            self.picker_scroll_spring.set_target_position(0.0);
            let valid_track = !live
                .model
                .packet
                .as_ref()
                .is_none_or(oly_contracts::PlayerPacket::is_idle_state);
            if let Some(track) = live.track.clone().filter(|_| valid_track) {
                self.picker_refresh_active = true;
                self.picker_locked_rows = Some(locked_rows);
                live.search.request(live.model.generation(), track, None);
                live.status = "正在搜索歌词…".into();
            }
        }
    }

    pub(super) fn pick_lyric_candidate_at(&mut self, i: usize) {
        let visible = self.candidates();
        if self.picker_kind == PickerKind::Media {
            if let Some(entry) = visible.get(i) {
                if let Some(live) = self.live.as_mut() {
                    let target = if entry.source == "media-auto" {
                        None
                    } else {
                        Some(entry.id.clone())
                    };
                    live.pinned_media_app = target.clone();
                    let _ = live
                        .host
                        .dispatch(crate::commands::HostCommand::SetPinnedSession(target));
                }
            }
            return;
        }
        if let Some(custom_entry) = visible.get(i).filter(|r| r.source == "custom") {
            if let Some(doc) = self.live.as_ref().and_then(|l| {
                l.custom_lyrics
                    .get_doc(&custom_entry.id)
                    .or_else(|| l.local_folder.get_doc(&custom_entry.id))
            }) {
                self.doc_auto_picked = false;
                self.auto_pick_persisted = false;
                self.doc_identity = Some(("custom".into(), custom_entry.id.clone()));
                self.doc_provider = "custom".into();
                self.lyrics_auto_hidden = doc.instrumental;
                self.install_document(doc, false);
            }
            return;
        }
        let wanted = self
            .pressed_candidate
            .clone()
            .or_else(|| {
                visible
                    .get(i)
                    .map(|r| (r.source.clone(), r.id.clone(), r.candidate_index))
            })
            .filter(|(source, id, _)| visible.iter().any(|r| &r.source == source && &r.id == id));
        if let Some(live) = self.live.as_mut() {
            let selected = wanted.and_then(|(source, id, index)| {
                live.candidates
                    .get(index)
                    .filter(|c| c.source == source && c.id == id)
                    .or_else(|| {
                        live.candidates
                            .iter()
                            .find(|c| c.source == source && c.id == id)
                    })
                    .cloned()
            });
            if let (Some(track), Some(candidate)) = (live.track.clone(), selected) {
                live.search
                    .request(live.model.generation(), track, Some(candidate));
                live.status = "正在加载歌词…".into();
            }
            return;
        }
        let list = self.candidates();
        if let Some(entry) = list.get(i) {
            let path = entry.path.clone();
            self.load_document(&path);
        }
    }

    pub(super) fn open_desktop_lyrics_window(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.children.desktop_child.is_some() {
            if !self.wp.active {
                self.release_hidden_main_window_resources(window);
                if let Some(h) = self.main_hwnd {
                    oly_ui::win32_window::set_window_visible(h, false);
                }
            }
            return;
        }
        if let Some(child) = self.children.settings_child.take() {
            let _ = child.update(cx, |_, w, _| w.remove_window());
        }
        let mut cfg = crate::player::desktop_lyrics::DesktopLyricsConfig::from_config(&self.settings.config);
        cfg.locked = false;
        let (w, h) = cfg.window_size();
        let ((x, y), display_id) = crate::player::desktop_lyrics::resolve_restored_origin(
            cfg.saved_pos(),
            w,
            h,
            cfg.orientation,
            window,
            cx,
        );
        let options = WindowOptions {
            inactive_frame_interval: None,
            window_bounds: Some(WindowBounds::Windowed(gpui_kit::bounds(
                point(px(x), px(y)),
                size(px(w), px(h)),
            ))),
            titlebar: Some(TitlebarOptions {
                title: Some("OverLyrics Desktop Lyrics".into()),
                appears_transparent: true,
                traffic_light_position: None,
            }),
            window_background: WindowBackgroundAppearance::Transparent,
            is_resizable: false,
            is_minimizable: false,
            focus: false,
            display_id,
            ..Default::default()
        };
        let bridge = self.children.desktop_bridge.clone();
        let parent = cx.entity().downgrade();
        self.tick_live_for_desktop();
        match gpui_kit::open_window(options, cx, move |w, cx| {
            let text_system = cx.text_system().clone();
            cx.new(|cx| {
                crate::player::desktop_lyrics::DesktopLyricsView::new(bridge, parent, cfg, text_system, w, cx)
            })
        }) {
            Ok((child, view)) => {
                if let Some(root) = child.downcast::<gpui_kit::base::Root>() {
                    let _ = root.update(cx, |r, _, cx| {
                        r.style().background = Some(gpui_kit::transparent_black().into());
                        cx.notify();
                    });
                }
                self.children.desktop_child = Some(child);
                self.children.desktop_child_view = Some(view.downgrade());
                if !self.wp.active {
                    self.release_hidden_main_window_resources(window);
                    if let Some(hwnd) = self.main_hwnd {
                        cx.defer(move |_| {
                            oly_ui::win32_window::set_window_visible(hwnd, false);
                        });
                    }
                }
            }
            Err(error) => log::warn!("desktop lyrics window: {error}"),
        }
    }

    pub(super) fn open_lyric_editor_window(
        &mut self,
        initial_row: usize,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.children
            .editor_bridge
            .update_play_state(self.lyric_time(), self.playing);

        let editor_doc = if let Some(doc) = self.doc.as_ref() {
            crate::player::lyric_editor::model::EditorDocState::from_lyric_doc(doc)
        } else {
            let (title, artist, album, dur) = self
                .live
                .as_ref()
                .and_then(|l| l.model.packet.as_ref())
                .map(|p| (p.title.clone(), p.artist.clone(), p.album.clone(), p.duration_ms / 1000.0))
                .unwrap_or_else(|| (String::new(), String::new(), String::new(), self.duration_ms / 1000.0));
            crate::player::lyric_editor::model::EditorDocState::empty_for_track(title, artist, album, dur)
        };

        // Map visual `rows[initial_row]` index cleanly onto the flattened editor row index.
        let target_row = self
            .rows
            .get(initial_row)
            .and_then(|r| {
                let want_start = r.start_ms.round() as i64;
                let want_bg = r.is_bg;
                editor_doc
                    .rows
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, er)| {
                        let dt = (er.start_ms - want_start).abs();
                        let bg_pen = if er.is_bg() == want_bg { 0 } else { 500 };
                        dt + bg_pen
                    })
                    .map(|(i, _)| i)
            })
            .unwrap_or(initial_row.min(editor_doc.rows.len().saturating_sub(1)));

        if let Some(child) = self.children.editor_child {
            if let Some(view) = self.children.editor_child_view.as_ref().and_then(WeakEntity::upgrade) {
                let same_track = view.read(cx).doc.title == editor_doc.title
                    && view.read(cx).doc.artist == editor_doc.artist;
                let _ = child.update(cx, |_, w, cx| {
                    w.activate_window();
                    view.update(cx, |ed, cx| {
                        if same_track {
                            ed.focus_row(target_row, cx);
                        } else {
                            ed.load_doc(editor_doc.clone(), target_row, cx);
                        }
                    });
                });
                return;
            }
            self.children.editor_child = None;
            self.children.editor_child_view = None;
        }

        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(gpui_kit::bounds(
                point(px(120.0), px(90.0)),
                size(px(1080.0), px(680.0)),
            ))),
            window_min_size: Some(size(px(820.0), px(520.0))),
            titlebar: Some(TitlebarOptions {
                title: Some("OverLyrics 歌词编辑器".into()),
                ..Default::default()
            }),
            is_resizable: true,
            is_minimizable: true,
            focus: true,
            ..Default::default()
        };
        let parent = cx.entity().downgrade();
        let parent_close = parent.clone();
        let bridge = self.children.editor_bridge.clone();
        match gpui_kit::open_window(options, cx, move |w, cx| {
            w.on_window_should_close(cx, move |_, cx| {
                if let Some(pv) = parent_close.upgrade() {
                    pv.update(cx, |v, _| {
                        v.children.editor_child = None;
                        v.children.editor_child_view = None;
                    });
                }
                true
            });
            cx.new(|cx| {
                crate::player::lyric_editor::LyricEditorView::new(
                    parent,
                    bridge,
                    editor_doc,
                    target_row,
                    w,
                    cx,
                )
            })
        }) {
            Ok((child, view)) => {
                self.children.editor_child = Some(child);
                self.children.editor_child_view = Some(view.downgrade());
            }
            Err(error) => log::warn!("lyric editor window: {error}"),
        }
    }
}
