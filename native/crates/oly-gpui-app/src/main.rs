//! OverLyrics desktop entry point.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

use std::path::PathBuf;

use gpui_kit::*;

/// Parsed launch parameters (live player by default; replay/capture flags for QA).
#[derive(Clone, Debug)]
struct LaunchArgs {
    fixture: Option<PathBuf>,
    capture_at_ms: Option<u64>,
    viewport: (f32, f32),
    scale: f32,
    evidence_dir: Option<PathBuf>,
    seconds: Option<u64>,
    scenario: Option<String>,
    live: bool,
    replay: bool,
    cover: Option<PathBuf>,
    motion: Option<PathBuf>,
    capture_rgba: Option<PathBuf>,
    freeze_ms: Option<f64>,
    explicit_viewport: bool,
    start_mode: Option<String>,
}

fn parse_args() -> LaunchArgs {
    let mut args = LaunchArgs {
        fixture: None,
        capture_at_ms: None,
        viewport: (1272.0, 843.0),
        scale: 1.0,
        evidence_dir: None,
        seconds: None,
        scenario: None,
        live: false,
        replay: false,
        cover: None,
        motion: None,
        capture_rgba: None,
        freeze_ms: None,
        explicit_viewport: false,
        start_mode: None,
    };
    let mut argv = std::env::args().skip(1);
    while let Some(arg) = argv.next() {
        let mut take = |what: &str| {
            argv.next()
                .unwrap_or_else(|| panic!("missing value for {what}"))
        };
        match arg.as_str() {
            "--fixture" => args.fixture = Some(PathBuf::from(take("--fixture"))),
            "--capture-at-ms" => {
                args.capture_at_ms = Some(take("--capture-at-ms").parse().expect("capture-at-ms"))
            }
            "--viewport" => {
                let v = take("--viewport");
                let (w, h) = v
                    .split_once('x')
                    .unwrap_or_else(|| panic!("viewport must be WxH, got {v}"));
                args.viewport = (w.parse().expect("viewport w"), h.parse().expect("viewport h"));
                args.explicit_viewport = true;
            }
            "--scale" => args.scale = take("--scale").parse().expect("scale"),
            "--evidence-dir" => args.evidence_dir = Some(PathBuf::from(take("--evidence-dir"))),
            "--seconds" => args.seconds = Some(take("--seconds").parse().expect("seconds")),
            "--scenario" => args.scenario = Some(take("--scenario")),
            "--live" => args.live = true,
            "--replay" => args.replay = true,
            "--cover" => args.cover = Some(PathBuf::from(take("--cover"))),
            "--motion" => args.motion = Some(PathBuf::from(take("--motion"))),
            "--capture-rgba" => args.capture_rgba = Some(PathBuf::from(take("--capture-rgba"))),
            "--freeze-ms" => {
                args.freeze_ms = Some(take("--freeze-ms").parse().expect("freeze-ms"))
            }
            "--start-mode" => args.start_mode = Some(take("--start-mode")),
            s if s.starts_with("--start-mode=") => {
                args.start_mode = Some(s["--start-mode=".len()..].to_string());
            }
            other => eprintln!("ignoring unknown argument: {other}"),
        }
    }
    let force_replay = args.replay
        || args.fixture.is_some()
        || args.scenario.is_some()
        || args.capture_at_ms.is_some()
        || args.capture_rgba.is_some()
        || args.freeze_ms.is_some()
        || args.cover.is_some()
        || args.motion.is_some();
    if !args.live && !force_replay {
        args.live = true;
    }
    args
}

/// Optional demo assets resolved beside the executable for replay mode.
fn demo_assets() -> (Option<PathBuf>, Option<PathBuf>, Option<PathBuf>) {
    let mut dirs = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        if let Some(dir) = exe.parent() {
            dirs.push(dir.join("assets").join("demo"));
            dirs.push(dir.join("..").join("..").join("assets").join("demo"));
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        dirs.push(cwd.join("assets").join("demo"));
        dirs.push(cwd.join("native").join("assets").join("demo"));
    }
    let pick = |name: &str| {
        dirs.iter()
            .map(|dir| dir.join(name))
            .find(|path| path.is_file())
    };
    (
        pick("hard-times.json"),
        pick("cover-600.png"),
        pick("motion-a.mp4"),
    )
}

fn make_root_transparent(window_handle: gpui_kit::AnyWindowHandle, cx: &mut App) {
    if let Some(root_win) = window_handle.downcast::<gpui_kit::base::Root>() {
        let _ = root_win.update(cx, |root, _window, cx| {
            root.style().background = Some(gpui_kit::transparent_black().into());
            cx.notify();
        });
    }
}

fn logs_dir() -> Option<PathBuf> {
    let base = std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("APPDATA"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    let dir = base.join("OverLyrics").join("logs");
    std::fs::create_dir_all(&dir).ok()?;
    Some(dir)
}

fn install_panic_hook() {
    let prev = std::panic::take_hook();
    std::panic::set_hook(Box::new(move |info| {
        // Write crash report directly without touching the logger mutex so a panic
        // while logging can never deadlock or double-panic.
        if let Some(dir) = logs_dir() {
            let ts = std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs())
                .unwrap_or(0);
            let thread_name = std::thread::current()
                .name()
                .unwrap_or("unnamed")
                .to_string();
            let loc = info
                .location()
                .map(|l| format!("{}:{}:{}", l.file(), l.line(), l.column()))
                .unwrap_or_else(|| "<unknown>".to_string());
            let payload = if let Some(s) = info.payload().downcast_ref::<&str>() {
                (*s).to_string()
            } else if let Some(s) = info.payload().downcast_ref::<String>() {
                s.clone()
            } else {
                "<non-string panic payload>".to_string()
            };
            let bt = std::backtrace::Backtrace::force_capture();
            let body = format!(
                "OverLyrics v{} crash report\nunix_secs: {ts}\nthread: {thread_name}\nlocation: {loc}\npayload: {payload}\n\nbacktrace:\n{bt}\n",
                env!("CARGO_PKG_VERSION")
            );
            let _ = std::fs::write(dir.join(format!("crash-{ts}.log")), body);
        }
        prev(info);
    }));
}

struct AppLogger {
    tx: Option<std::sync::mpsc::SyncSender<String>>,
    max_level: log::LevelFilter,
    mirror_stderr: bool,
}

impl AppLogger {
    fn init() {
        const MAX_LOG_BYTES: u64 = 2 * 1024 * 1024;
        let rust_log = std::env::var("RUST_LOG").ok();
        let max_level = match rust_log.as_deref().map(str::to_ascii_lowercase).as_deref() {
            Some("trace") => log::LevelFilter::Trace,
            Some("debug") => log::LevelFilter::Debug,
            Some("warn") => log::LevelFilter::Warn,
            Some("error") => log::LevelFilter::Error,
            Some("off") => log::LevelFilter::Off,
            _ => log::LevelFilter::Info,
        };
        let log_path = logs_dir().map(|d| d.join("overlyrics.log"));
        let tx = log_path.map(|path| {
            let (tx, rx) = std::sync::mpsc::sync_channel::<String>(1024);
            let _ = std::thread::Builder::new()
                .name("oly-logger".into())
                .spawn(move || {
                    use std::io::Write;
                    if std::fs::metadata(&path).map(|m| m.len()).unwrap_or(0) > MAX_LOG_BYTES {
                        let old = path.with_extension("log.old");
                        let _ = std::fs::remove_file(&old);
                        let _ = std::fs::rename(&path, &old);
                    }
                    let mut writer = std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(&path)
                        .ok()
                        .map(|f| std::io::BufWriter::with_capacity(16 * 1024, f));
                    while let Ok(first) = rx.recv() {
                        if writer.is_none() {
                            writer = std::fs::OpenOptions::new()
                                .create(true)
                                .append(true)
                                .open(&path)
                                .ok()
                                .map(|f| std::io::BufWriter::with_capacity(16 * 1024, f));
                        }
                        if let Some(w) = writer.as_mut() {
                            let _ = w.write_all(first.as_bytes());
                            while let Ok(more) = rx.try_recv() {
                                let _ = w.write_all(more.as_bytes());
                            }
                            let _ = w.flush();
                        }
                    }
                });
            tx
        });
        let logger = Box::new(Self {
            tx,
            max_level,
            mirror_stderr: cfg!(debug_assertions) || rust_log.is_some(),
        });
        if log::set_boxed_logger(logger).is_ok() {
            log::set_max_level(max_level);
        }
    }
}

impl log::Log for AppLogger {
    fn enabled(&self, metadata: &log::Metadata<'_>) -> bool {
        if metadata.level() > self.max_level {
            return false;
        }
        let target = metadata.target();
        if target.starts_with("oly_") || target.starts_with("overlyrics") {
            true
        } else {
            metadata.level() <= log::Level::Warn
        }
    }

    fn log(&self, record: &log::Record<'_>) {
        use std::io::Write;
        if !self.enabled(record.metadata()) {
            return;
        }
        let ts = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let line = format!(
            "[{ts}] [{}] [{}] {}\n",
            record.level(),
            record.target(),
            record.args()
        );
        if self.mirror_stderr {
            let _ = std::io::stderr().write_all(line.as_bytes());
        }
        if let Some(tx) = self.tx.as_ref() {
            let _ = tx.try_send(line);
        }
    }

    fn flush(&self) {}
}

fn main() {
    install_panic_hook();
    AppLogger::init();
    if let Some(creds) = oly_platform_win::apple_auth::load_credentials() {
        oly_engine::apple_music::set_auth(Some(oly_engine::apple_music::AppleMusicAuth {
            media_user_token: creds.media_user_token,
            storefront: creds.storefront,
            expired: false,
        }));
    }
    let mut args = parse_args();
    let _single_instance = if args.live {
        match oly_gpui_app::player::tray::SingleInstanceGuard::try_acquire_or_activate() {
            Some(guard) => Some(guard),
            None => return,
        }
    } else {
        None
    };

    gpui_kit::application().run(move |cx| {
        gpui_kit::init(cx);
        if cx.has_global::<gpui_kit::base::Theme>() {
            let theme = gpui_kit::base::Theme::global_mut(cx);
            theme.tokens.colors.background = gpui_kit::transparent_black();
        }

        let start_mini = match args.start_mode.as_deref() {
            Some("mini") => true,
            Some("window" | "album" | "wallpaper" | "tray" | "desktop") => false,
            _ => {
                !args.explicit_viewport
                    && args.scenario.is_none()
                    && args.capture_at_ms.is_none()
                    && args.capture_rgba.is_none()
            }
        };
        let start_album = matches!(args.start_mode.as_deref(), Some("album"));
        let hide_on_start = matches!(
            args.start_mode.as_deref(),
            Some("tray" | "desktop" | "wallpaper")
        );
        if start_mini {
            args.viewport = (380.0, 176.0);
        } else if start_album {
            args.viewport = (350.0, 350.0);
        }

        let options = WindowOptions {
            inactive_frame_interval: None,
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(args.viewport.0), px(args.viewport.1)),
                cx,
            ))),
            titlebar: Some(TitlebarOptions {
                title: Some("OverLyrics".into()),
                appears_transparent: true,
                traffic_light_position: None,
            }),
            window_background: if start_mini || start_album {
                WindowBackgroundAppearance::Blurred
            } else {
                WindowBackgroundAppearance::Transparent
            },
            is_resizable: !start_mini && !start_album,
            focus: !hide_on_start,
            ..Default::default()
        };

        let demo = if args.live {
            (None, None, None)
        } else {
            demo_assets()
        };
        let fixture = args.fixture.clone().or(demo.0);
        let cover = args.cover.clone().or(demo.1);
        let motion = args.motion.clone().or(demo.2);
        if args.fixture.is_none() && fixture.is_some() {
            log::info!("no --fixture: replaying the demo document beside the executable");
        }
        let cfg = oly_gpui_app::player::view::ViewConfig {
            fixture: fixture.clone(),
            motion,
            cover,
            seconds: args.seconds,
            evidence_dir: args.evidence_dir.clone(),
            scale: args.scale,
            source: if args.live {
                oly_gpui_app::player::view::Source::Live
            } else {
                oly_gpui_app::player::view::Source::Replay
            },
            scenario: args.scenario.clone(),
            capture_rgba: args.capture_rgba.clone(),
            capture_at_ms: args.capture_at_ms.map(|at| at as f64),
            freeze_ms: args.freeze_ms,
            start_mini,
            start_mode: args.start_mode.clone(),
            settings_only: false,
        };
        let log_fixture = cfg.fixture.clone();
        let log_evidence = cfg.evidence_dir.clone();
        let (player_window, _view) = gpui_kit::open_window(options, cx, move |window, cx| {
            cx.new(|cx| oly_gpui_app::player::view::PlayerView::new(cfg, window, cx))
        })
        .expect("failed to open the player window");
        make_root_transparent(player_window, cx);
        let _ = player_window.update(cx, |_, window, _| {
            if !hide_on_start {
                window.activate_window();
            }
            window.refresh();
        });
        log::info!(
            "player opened: viewport {}x{} scale {} fixture {:?} evidence {:?}",
            args.viewport.0,
            args.viewport.1,
            args.scale,
            log_fixture,
            log_evidence
        );
    });
}
