//! Automated visual audit capturing every OverLyrics window across playback states,
//! themes, background modes, and experimental DDA desktop refraction.
//!
//! Run with:
//! `cargo run -p oly-gpui-app --example visual_audit --features qa-capture -- <out_dir>`

use std::path::{Path, PathBuf};
use std::time::Duration;

use gpui::*;
use oly_contracts::lyrics::{BgField, LyricDoc, LyricLine, Word};
use oly_gpui_app::player::close_dialog::{CloseConfirmDialog, SharedCloseDialogBridge, dialog_bounds};
use oly_gpui_app::player::desktop_lyrics::{
    DesktopLyricsConfig, DesktopLyricsView, DesktopOrientation,
};
use oly_gpui_app::player::lyric_editor::{
    LyricEditorView, SharedEditorBridge, model::EditorDocState,
};
use oly_gpui_app::player::model::ThemeMode;
use oly_gpui_app::player::scene::{Cover, decode_cover};
use oly_gpui_app::player::tray::{SharedTrayBridge, TrayMenuPopover, TrayMenuSnapshot};
use oly_gpui_app::player::view::{PlayerView, Source, ViewConfig};
use oly_gpui_app::player::wallpaper::control_bar::{
    CONTROL_BAR_H, CONTROL_BAR_W, WallpaperControlBar,
};
use oly_gpui_app::ui::controls::Mode;
use serde::Serialize;

/// Clean vibrant wallpaper backdrop placed behind all test windows so Win11 DWM blur,
/// transparent overlays, and DXGI DDA refraction all show crisp, privacy-safe optical results.
struct AuditBackdrop;

impl Render for AuditBackdrop {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div().size_full().child(
            canvas(
                |_, _, _| {},
                |bounds, _, window, _| {
                    let w = f32::from(bounds.size.width);
                    let h = f32::from(bounds.size.height);
                    // Rich macOS-style deep twilight aurora gradient base.
                    window.paint_quad(quad(
                        bounds,
                        Corners::default(),
                        linear_gradient(
                            135.0,
                            linear_color_stop(Hsla::from(rgb(0x16_22_44)), 0.0),
                            linear_color_stop(Hsla::from(rgb(0x2A_16_3E)), 1.0),
                        ),
                        Edges::default(),
                        Hsla::default(),
                        BorderStyle::Solid,
                    ));
                    // Vivid luminous orbs & crisp diagonal ribbons so DWM blur and DDA
                    // glass refraction/dispersion show unmistakable optical detail.
                    let orbs: [(f32, f32, f32, u32, f32); 6] = [
                        (0.20, 0.25, 340.0, 0x3B_82_F6, 0.55),
                        (0.76, 0.28, 360.0, 0xEC_48_99, 0.50),
                        (0.50, 0.58, 420.0, 0x8B_5C_F6, 0.45),
                        (0.24, 0.78, 300.0, 0x10_B9_81, 0.48),
                        (0.80, 0.76, 320.0, 0xF5_9E_0B, 0.52),
                        (0.50, 0.20, 260.0, 0x38_BD_F8, 0.42),
                    ];
                    for (fx, fy, r, hex, a) in orbs {
                        let cx = w * fx;
                        let cy = h * fy;
                        for step in [1.0_f32, 0.72, 0.46, 0.25] {
                            let rad = r * step;
                            window.paint_quad(quad(
                                gpui::bounds(
                                    point(px(cx - rad), px(cy - rad)),
                                    size(px(rad * 2.0), px(rad * 2.0)),
                                ),
                                Corners::all(px(rad)),
                                Hsla::from(rgb(hex)).opacity(a * (1.1 - step * 0.65)),
                                Edges::default(),
                                Hsla::default(),
                                BorderStyle::Solid,
                            ));
                        }
                    }
                    // Subtle high-contrast grid & crisp accent bars for refraction verification.
                    let step = 96.0_f32;
                    let mut x = 0.0_f32;
                    while x < w {
                        window.paint_quad(quad(
                            gpui::bounds(point(px(x), px(0.0)), size(px(1.0), px(h))),
                            Corners::default(),
                            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.09),
                            Edges::default(),
                            Hsla::default(),
                            BorderStyle::Solid,
                        ));
                        x += step;
                    }
                    let mut y = 0.0_f32;
                    while y < h {
                        window.paint_quad(quad(
                            gpui::bounds(point(px(0.0), px(y)), size(px(w), px(1.0))),
                            Corners::default(),
                            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.09),
                            Edges::default(),
                            Hsla::default(),
                            BorderStyle::Solid,
                        ));
                        y += step;
                    }
                    // Bright crisp floating cards on the wallpaper so refraction bends visible edges.
                    for (rx, ry, rw, rh, hex) in [
                        (0.32_f32, 0.34_f32, 180.0_f32, 110.0_f32, 0xF4_3F_5E),
                        (0.56, 0.40, 210.0, 120.0, 0x38_BD_F8),
                        (0.42, 0.56, 240.0, 96.0, 0xFA_CC_15),
                    ] {
                        window.paint_quad(quad(
                            gpui::bounds(point(px(w * rx), px(h * ry)), size(px(rw), px(rh))),
                            Corners::all(px(24.0)),
                            Hsla::from(rgb(hex)).opacity(0.42),
                            Edges::all(px(2.0)),
                            Hsla::from(rgb(0xFF_FF_FF)).opacity(0.35),
                            BorderStyle::Solid,
                        ));
                    }
                },
            )
            .size_full(),
        )
    }
}

#[derive(Serialize)]
struct ShotRecord {
    id: String,
    section: String,
    window: String,
    playback: String,
    theme: String,
    background: String,
    dda_refraction: bool,
    capture_method: String,
    file: String,
    width: u32,
    height: u32,
    notes: String,
}

/// Synthesizes a high-res 600x600 twilight vinyl/eclipse album cover PNG in memory.
fn make_demo_cover() -> Cover {
    let size = 600u32;
    let mut img = image::RgbaImage::new(size, size);
    let fsize = size as f32;
    for y in 0..size {
        for x in 0..size {
            let u = x as f32 / fsize;
            let v = y as f32 / fsize;
            // Rich sunset-indigo to magenta-amber diagonal field
            let mut r = 24.0 + 185.0 * (1.0 - v).powf(1.4) * (0.35 + 0.65 * u) + 55.0 * (u * 3.14).sin().max(0.0);
            let mut g = 18.0 + 78.0 * (1.0 - v).powf(1.8) + 60.0 * (1.0 - (u - 0.35).abs() * 2.0).max(0.0);
            let mut b = 62.0 + 160.0 * (v * 0.8 + (1.0 - u) * 0.5).clamp(0.0, 1.0);

            // Warm luminous solar-eclipse orb off-center
            let dx = u - 0.52;
            let dy = v - 0.44;
            let dist = (dx * dx + dy * dy).sqrt();
            let halo = (-(dist - 0.21).powi(2) / 0.0085).exp();
            r += 220.0 * halo;
            g += 130.0 * halo;
            b += 65.0 * halo;
            if dist < 0.195 {
                let inner = ((0.195 - dist) / 0.195).clamp(0.0, 1.0);
                r = r * (1.0 - 0.72 * inner) + 18.0 * inner;
                g = g * (1.0 - 0.75 * inner) + 14.0 * inner;
                b = b * (1.0 - 0.62 * inner) + 42.0 * inner;
            }
            // Subtle bottom horizon reflection wave
            if v > 0.68 {
                let wave = ((u * 26.0 + v * 12.0).sin() * 0.5 + 0.5) * ((v - 0.68) / 0.32);
                r += 48.0 * wave;
                g += 24.0 * wave;
                b += 64.0 * wave;
            }
            img.put_pixel(
                x,
                y,
                image::Rgba([
                    r.clamp(0.0, 255.0) as u8,
                    g.clamp(0.0, 255.0) as u8,
                    b.clamp(0.0, 255.0) as u8,
                    255,
                ]),
            );
        }
    }
    let mut png_bytes = Vec::new();
    let mut cursor = std::io::Cursor::new(&mut png_bytes);
    image::DynamicImage::ImageRgba8(img)
        .write_to(&mut cursor, image::ImageFormat::Png)
        .expect("encode cover png");
    decode_cover(&png_bytes).expect("decode demo cover")
}

/// Builds a realistic word-by-word synced bilingual LyricDoc (English + Chinese + Harmony + Credits).
fn make_demo_doc() -> LyricDoc {
    let w = |start: i64, end: i64, text: &str| Word {
        start: Some(start),
        end: Some(end),
        text: text.to_string(),
    };
    LyricDoc {
        title: "Midnight Reverie".into(),
        artist: "Luna Echo".into(),
        artists: vec!["Luna Echo".into()],
        album: "Velvet Horizon".into(),
        duration_sec: 214.0,
        duet: false,
        instrumental: false,
        credits: vec!["词曲：Luna Echo · 制作：Velvet Studio".into()],
        lines: vec![
            LyricLine {
                start: Some(12_000),
                end: Some(18_500),
                text: "City lights dissolve into the silver rain".into(),
                trans: "城市的灯火融化在银色细雨之中".into(),
                roma: String::new(),
                words: vec![
                    w(12_000, 12_900, "City "),
                    w(12_900, 13_900, "lights "),
                    w(13_900, 15_100, "dissolve "),
                    w(15_100, 15_900, "into "),
                    w(15_900, 16_500, "the "),
                    w(16_500, 17_400, "silver "),
                    w(17_400, 18_500, "rain"),
                ],
                ..Default::default()
            },
            LyricLine {
                start: Some(19_000),
                end: Some(25_200),
                text: "Reflections shimmer softly on the windowpane".into(),
                trans: "倒影在窗棂上轻轻闪烁微光".into(),
                roma: String::new(),
                words: vec![
                    w(19_000, 20_300, "Reflections "),
                    w(20_300, 21_500, "shimmer "),
                    w(21_500, 22_600, "softly "),
                    w(22_600, 23_200, "on "),
                    w(23_200, 23_700, "the "),
                    w(23_700, 25_200, "windowpane"),
                ],
                ..Default::default()
            },
            LyricLine {
                start: Some(25_600),
                end: Some(32_400),
                text: "We drift across the velvet midnight sky".into(),
                trans: "我们漂浮着穿越天鹅绒般的午夜长空".into(),
                roma: String::new(),
                words: vec![
                    w(25_600, 26_300, "We "),
                    w(26_300, 27_400, "drift "),
                    w(27_400, 28_600, "across "),
                    w(28_600, 29_200, "the "),
                    w(29_200, 30_400, "velvet "),
                    w(30_400, 31_400, "midnight "),
                    w(31_400, 32_400, "sky"),
                ],
                bg: Some(BgField::Text("(drift away tonight)".into())),
                bg_words: vec![
                    w(29_800, 30_600, "(drift "),
                    w(30_600, 31_400, "away "),
                    w(31_400, 32_300, "tonight)"),
                ],
                bg_trans: Some("（今夜随风飘远）".into()),
                ..Default::default()
            },
            LyricLine {
                start: Some(33_000),
                end: Some(39_800),
                text: "Holding onto melodies that never die".into(),
                trans: "紧握着永不消逝的动人旋律".into(),
                roma: String::new(),
                words: vec![
                    w(33_000, 34_200, "Holding "),
                    w(34_200, 35_100, "onto "),
                    w(35_100, 36_600, "melodies "),
                    w(36_600, 37_300, "that "),
                    w(37_300, 38_400, "never "),
                    w(38_400, 39_800, "die"),
                ],
                ..Default::default()
            },
            LyricLine {
                start: Some(40_500),
                end: Some(47_200),
                text: "Every heartbeat echoes in the quiet glow".into(),
                trans: "每一次心跳都在静谧微光中回响".into(),
                roma: String::new(),
                words: vec![
                    w(40_500, 41_500, "Every "),
                    w(41_500, 42_900, "heartbeat "),
                    w(42_900, 44_100, "echoes "),
                    w(44_100, 44_700, "in "),
                    w(44_700, 45_200, "the "),
                    w(45_200, 46_200, "quiet "),
                    w(46_200, 47_200, "glow"),
                ],
                ..Default::default()
            },
            LyricLine {
                start: Some(48_000),
                end: Some(55_000),
                text: "Where the dreaming rivers softly overflow".into(),
                trans: "在梦境之河轻柔漫溢的彼岸".into(),
                roma: String::new(),
                words: vec![
                    w(48_000, 48_900, "Where "),
                    w(48_900, 49_500, "the "),
                    w(49_500, 50_900, "dreaming "),
                    w(50_900, 52_100, "rivers "),
                    w(52_100, 53_400, "softly "),
                    w(53_400, 55_000, "overflow"),
                ],
                ..Default::default()
            },
        ],
    }
}

#[cfg(target_os = "windows")]
fn capture_hwnd_bitblt(hwnd: isize, margin: i32, out_path: &Path) -> anyhow::Result<(u32, u32)> {
    use windows::Win32::Foundation::{HWND, RECT};
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BitBlt, CreateCompatibleBitmap, CreateCompatibleDC,
        DIB_RGB_COLORS, DeleteDC, DeleteObject, GetDC, GetDIBits, ReleaseDC, SRCCOPY, SelectObject,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        GetSystemMetrics, GetWindowRect, SM_CXSCREEN, SM_CYSCREEN,
    };
    unsafe {
        let mut rect = RECT::default();
        GetWindowRect(HWND(hwnd as *mut core::ffi::c_void), &mut rect)?;
        let scr_w = GetSystemMetrics(SM_CXSCREEN).max(1);
        let scr_h = GetSystemMetrics(SM_CYSCREEN).max(1);
        let x0 = (rect.left - margin).clamp(0, scr_w - 1);
        let y0 = (rect.top - margin).clamp(0, scr_h - 1);
        let x1 = (rect.right + margin).clamp(x0 + 1, scr_w);
        let y1 = (rect.bottom + margin).clamp(y0 + 1, scr_h);
        let w = (x1 - x0) as u32;
        let h = (y1 - y0) as u32;

        let hdc_screen = GetDC(None);
        anyhow::ensure!(!hdc_screen.is_invalid(), "GetDC(NULL) failed");
        let hdc_mem = CreateCompatibleDC(Some(hdc_screen));
        let hbm = CreateCompatibleBitmap(hdc_screen, w as i32, h as i32);
        let old = SelectObject(hdc_mem, hbm.into());
        let ok = BitBlt(
            hdc_mem,
            0,
            0,
            w as i32,
            h as i32,
            Some(hdc_screen),
            x0,
            y0,
            SRCCOPY,
        );
        let mut bmi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: w as i32,
                biHeight: -(h as i32), // top-down
                biPlanes: 1,
                biBitCount: 32,
                biCompression: BI_RGB.0,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut bgra = vec![0u8; (w as usize) * (h as usize) * 4];
        let lines = GetDIBits(
            hdc_mem,
            hbm,
            0,
            h,
            Some(bgra.as_mut_ptr() as *mut _),
            &mut bmi,
            DIB_RGB_COLORS,
        );
        SelectObject(hdc_mem, old);
        let _ = DeleteObject(hbm.into());
        let _ = DeleteDC(hdc_mem);
        let _ = ReleaseDC(None, hdc_screen);
        ok?;
        anyhow::ensure!(lines > 0, "GetDIBits returned 0");

        let mut rgb = vec![0u8; (w as usize) * (h as usize) * 3];
        for (dst, src) in rgb.chunks_exact_mut(3).zip(bgra.chunks_exact(4)) {
            dst[0] = src[2];
            dst[1] = src[1];
            dst[2] = src[0];
        }
        let img = image::RgbImage::from_raw(w, h, rgb)
            .ok_or_else(|| anyhow::anyhow!("RgbImage::from_raw failed"))?;
        img.save(out_path)?;
        Ok((w, h))
    }
}

#[cfg(target_os = "windows")]
fn send_hwnd_to_bottom_and_foreground_safe(hwnd: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        HWND_TOPMOST, HWND_NOTOPMOST, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
    };
    unsafe {
        let h = HWND(hwnd as *mut core::ffi::c_void);
        // Bring backdrop above other desktop apps first, then drop topmost so our test windows stay above it.
        let _ = SetWindowPos(h, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        let _ = SetWindowPos(h, Some(HWND_NOTOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
}

#[cfg(target_os = "windows")]
fn raise_hwnd_above_backdrop(hwnd: isize) {
    use windows::Win32::Foundation::HWND;
    use windows::Win32::UI::WindowsAndMessaging::{
        HWND_TOP, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
    };
    unsafe {
        let h = HWND(hwnd as *mut core::ffi::c_void);
        let _ = SetWindowPos(h, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    }
}

async fn pump_frames(cx: &mut AsyncApp, handle: AnyWindowHandle, steps: usize, step_ms: u64) {
    for _ in 0..steps {
        let _ = handle.update(cx, |_, w, _| {
            w.refresh();
        });
        cx.background_executor()
            .timer(Duration::from_millis(step_ms))
            .await;
    }
}

fn capture_d3d11(
    cx: &mut AsyncApp,
    handle: AnyWindowHandle,
    out_path: &Path,
) -> anyhow::Result<(u32, u32)> {
    let img = handle.update(cx, |_, w, _| w.render_to_image())??;
    let dims = (img.width(), img.height());
    img.save(out_path)?;
    Ok(dims)
}

fn main() {
    let out_dir = std::env::args()
        .nth(1)
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("visual_audit_out"));
    std::fs::create_dir_all(&out_dir).expect("create output dir");

    let cover = make_demo_cover();
    let doc = make_demo_doc();

    gpui_platform::application().run(move |cx| {
        // 1. Fullscreen vibrant wallpaper backdrop behind test windows.
        let screen_bounds = cx
            .primary_display()
            .map(|d| d.bounds())
            .unwrap_or_else(|| gpui::bounds(point(px(0.0), px(0.0)), size(px(1920.0), px(1080.0))));
        let backdrop_win = cx
            .open_window_sync(
                WindowOptions {
                    window_bounds: Some(WindowBounds::Windowed(screen_bounds)),
                    titlebar: Some(TitlebarOptions {
                        title: Some("OverLyrics Visual Audit Backdrop".into()),
                        appears_transparent: true,
                        traffic_light_position: None,
                    }),
                    window_background: WindowBackgroundAppearance::Opaque,
                    is_resizable: false,
                    focus: false,
                    ..Default::default()
                },
                |_, cx| cx.new(|_| AuditBackdrop),
            )
            .expect("open backdrop window");
        let backdrop_hwnd = backdrop_win
            .update(cx, |_, w, _| oly_ui::win32_window::hwnd_from_window(w))
            .ok()
            .flatten();
        if let Some(h) = backdrop_hwnd {
            oly_ui::win32_window::disable_dwm_corners_and_border(h);
            send_hwnd_to_bottom_and_foreground_safe(h);
        }

        // 2. Main PlayerView window.
        let main_opts = WindowOptions {
            inactive_frame_interval: None,
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1272.0), px(843.0)),
                cx,
            ))),
            titlebar: Some(TitlebarOptions {
                title: Some("OverLyrics".into()),
                appears_transparent: true,
                traffic_light_position: None,
            }),
            window_background: WindowBackgroundAppearance::Transparent,
            is_resizable: true,
            focus: true,
            ..Default::default()
        };
        let cfg = ViewConfig {
            source: Source::Replay,
            scenario: Some("visual-audit".into()),
            ..Default::default()
        };
        let player_win = cx
            .open_window_sync(main_opts, move |w, cx| {
                cx.new(|cx| PlayerView::new(cfg, w, cx))
            })
            .expect("open player window");
        let player_entity = player_win.entity(cx).expect("player entity");
        let player_any: AnyWindowHandle = player_win.into();

        let out_dir_task = out_dir.clone();
        cx.spawn(async move |cx| {
            let mut records: Vec<ShotRecord> = Vec::new();
            let mut log_shot = |id: &str,
                                section: &str,
                                window: &str,
                                playback: &str,
                                theme: &str,
                                background: &str,
                                dda: bool,
                                method: &str,
                                dims: (u32, u32),
                                notes: &str| {
                let file = format!("{id}.png");
                eprintln!("[audit] captured {file} ({}x{}) [{method}]", dims.0, dims.1);
                records.push(ShotRecord {
                    id: id.into(),
                    section: section.into(),
                    window: window.into(),
                    playback: playback.into(),
                    theme: theme.into(),
                    background: background.into(),
                    dda_refraction: dda,
                    capture_method: method.into(),
                    file,
                    width: dims.0,
                    height: dims.1,
                    notes: notes.into(),
                });
            };

            let main_hwnd = player_any
                .update(cx, |_, w, _| oly_ui::win32_window::hwnd_from_window(w))
                .ok()
                .flatten()
                .expect("main hwnd");

            // Warm up fonts, GPU background, and AMLL D3D11 renderer.
            let _ = player_any.update(cx, |_, w, cx| {
                player_entity.update(cx, |pv, cx| {
                    pv.qa_set_playing_track(doc.clone(), cover.clone(), 28_600.0);
                    pv.qa_set_mode(Mode::Window, false, w, cx);
                    cx.notify();
                });
                w.activate_window();
            });
            raise_hwnd_above_backdrop(main_hwnd);
            pump_frames(cx, player_any, 28, 25).await;

            // =================================================================
            // SECTION 1: 主窗口各形态 — 有播放 vs 无播放 × 沉浸 / 玻璃背景 (非折射)
            // =================================================================
            struct MainCase<'a> {
                id: &'a str,
                window: &'a str,
                mode: Mode,
                playing: bool,
                hover: bool,
                theme: &'a str,
                bg: &'a str,
                patch: serde_json::Value,
                notes: &'a str,
            }

            let main_cases = vec![
                MainCase {
                    id: "01_win_playing_immersion_extended",
                    window: "主窗口·窗口模式",
                    mode: Mode::Window,
                    playing: true,
                    hover: false,
                    theme: "dark",
                    bg: "immersion (extended)",
                    patch: serde_json::json!({
                        "display": {
                            "themeMode": "dark",
                            "desktopRefraction": false,
                            "windowBackground": "immersion",
                            "coverLayout": "fusion",
                            "fusionStyle": "extended",
                            "showCover": true
                        }
                    }),
                    notes: "默认形态：延伸融合封面 + 沉浸流光背景 + AMLL 逐字歌词",
                },
                MainCase {
                    id: "02_win_playing_immersion_fusion",
                    window: "主窗口·窗口模式",
                    mode: Mode::Window,
                    playing: true,
                    hover: false,
                    theme: "dark",
                    bg: "immersion (fusion)",
                    patch: serde_json::json!({
                        "display": {
                            "themeMode": "dark",
                            "desktopRefraction": false,
                            "windowBackground": "immersion",
                            "coverLayout": "fusion",
                            "fusionStyle": "fusion",
                            "showCover": true
                        }
                    }),
                    notes: "融合封面样式 (fusion)",
                },
                MainCase {
                    id: "03_win_playing_immersion_classic",
                    window: "主窗口·窗口模式",
                    mode: Mode::Window,
                    playing: true,
                    hover: false,
                    theme: "dark",
                    bg: "immersion (classic)",
                    patch: serde_json::json!({
                        "display": {
                            "themeMode": "dark",
                            "desktopRefraction": false,
                            "windowBackground": "immersion",
                            "coverLayout": "classic",
                            "showCover": true
                        }
                    }),
                    notes: "经典方封面 + 沉浸流光背景",
                },
                MainCase {
                    id: "04_win_playing_immersion_nocover",
                    window: "主窗口·窗口模式",
                    mode: Mode::Window,
                    playing: true,
                    hover: false,
                    theme: "dark",
                    bg: "immersion (nocover)",
                    patch: serde_json::json!({
                        "display": {
                            "themeMode": "dark",
                            "desktopRefraction": false,
                            "windowBackground": "immersion",
                            "showCover": false
                        }
                    }),
                    notes: "无封面纯歌词模式",
                },
                MainCase {
                    id: "05_win_playing_glass_dark",
                    window: "主窗口·窗口模式",
                    mode: Mode::Window,
                    playing: true,
                    hover: false,
                    theme: "dark",
                    bg: "glass (DWM Blurred)",
                    patch: serde_json::json!({
                        "display": {
                            "themeMode": "dark",
                            "desktopRefraction": false,
                            "windowBackground": "glass",
                            "coverLayout": "classic",
                            "showCover": true
                        }
                    }),
                    notes: "DWM 原生毛玻璃背景 · 深色主题",
                },
                MainCase {
                    id: "06_win_playing_glass_light",
                    window: "主窗口·窗口模式",
                    mode: Mode::Window,
                    playing: true,
                    hover: false,
                    theme: "light",
                    bg: "glass (DWM Blurred)",
                    patch: serde_json::json!({
                        "display": {
                            "themeMode": "light",
                            "desktopRefraction": false,
                            "windowBackground": "glass",
                            "coverLayout": "classic",
                            "showCover": true
                        }
                    }),
                    notes: "DWM 原生毛玻璃背景 · 浅色主题",
                },
                MainCase {
                    id: "07_win_idle_immersion",
                    window: "主窗口·窗口模式",
                    mode: Mode::Window,
                    playing: false,
                    hover: false,
                    theme: "dark",
                    bg: "immersion",
                    patch: serde_json::json!({
                        "display": {
                            "themeMode": "dark",
                            "desktopRefraction": false,
                            "windowBackground": "immersion",
                            "showCover": true
                        }
                    }),
                    notes: "无播放空闲态 · 沉浸背景（居中空封面+未在播放）",
                },
                MainCase {
                    id: "08_win_idle_glass_dark",
                    window: "主窗口·窗口模式",
                    mode: Mode::Window,
                    playing: false,
                    hover: false,
                    theme: "dark",
                    bg: "glass (DWM Blurred)",
                    patch: serde_json::json!({
                        "display": {
                            "themeMode": "dark",
                            "desktopRefraction": false,
                            "windowBackground": "glass",
                            "showCover": true
                        }
                    }),
                    notes: "无播放空闲态 · DWM 玻璃背景 · 深色主题",
                },
                MainCase {
                    id: "09_win_idle_glass_light",
                    window: "主窗口·窗口模式",
                    mode: Mode::Window,
                    playing: false,
                    hover: false,
                    theme: "light",
                    bg: "glass (DWM Blurred)",
                    patch: serde_json::json!({
                        "display": {
                            "themeMode": "light",
                            "desktopRefraction": false,
                            "windowBackground": "glass",
                            "showCover": true
                        }
                    }),
                    notes: "无播放空闲态 · DWM 玻璃背景 · 浅色主题",
                },
                // Lyrics mode (380x650)
                MainCase {
                    id: "10_lyrics_playing_immersion",
                    window: "主窗口·歌词模式",
                    mode: Mode::Lyrics,
                    playing: true,
                    hover: true,
                    theme: "dark",
                    bg: "immersion",
                    patch: serde_json::json!({
                        "display": {
                            "themeMode": "dark",
                            "desktopRefraction": false,
                            "windowBackground": "immersion",
                            "immersionCompact": true,
                            "showCover": true
                        }
                    }),
                    notes: "歌词模式有播放 · 沉浸背景 + 底部控制栏唤醒",
                },
                MainCase {
                    id: "11_lyrics_playing_glass_dark",
                    window: "主窗口·歌词模式",
                    mode: Mode::Lyrics,
                    playing: true,
                    hover: true,
                    theme: "dark",
                    bg: "glass (DWM Blurred)",
                    patch: serde_json::json!({
                        "display": {
                            "themeMode": "dark",
                            "desktopRefraction": false,
                            "windowBackground": "glass",
                            "immersionCompact": false,
                            "showCover": true
                        }
                    }),
                    notes: "歌词模式有播放 · DWM 玻璃背景 · 深色主题",
                },
                MainCase {
                    id: "12_lyrics_playing_glass_light",
                    window: "主窗口·歌词模式",
                    mode: Mode::Lyrics,
                    playing: true,
                    hover: true,
                    theme: "light",
                    bg: "glass (DWM Blurred)",
                    patch: serde_json::json!({
                        "display": {
                            "themeMode": "light",
                            "desktopRefraction": false,
                            "windowBackground": "glass",
                            "immersionCompact": false,
                            "showCover": true
                        }
                    }),
                    notes: "歌词模式有播放 · DWM 玻璃背景 · 浅色主题",
                },
                MainCase {
                    id: "13_lyrics_idle_immersion",
                    window: "主窗口·歌词模式",
                    mode: Mode::Lyrics,
                    playing: false,
                    hover: true,
                    theme: "dark",
                    bg: "immersion",
                    patch: serde_json::json!({
                        "display": {
                            "themeMode": "dark",
                            "desktopRefraction": false,
                            "windowBackground": "immersion",
                            "immersionCompact": true,
                            "showCover": true
                        }
                    }),
                    notes: "歌词模式无播放 · 沉浸背景",
                },
                MainCase {
                    id: "14_lyrics_idle_glass_dark",
                    window: "主窗口·歌词模式",
                    mode: Mode::Lyrics,
                    playing: false,
                    hover: true,
                    theme: "dark",
                    bg: "glass (DWM Blurred)",
                    patch: serde_json::json!({
                        "display": {
                            "themeMode": "dark",
                            "desktopRefraction": false,
                            "windowBackground": "glass",
                            "immersionCompact": false,
                            "showCover": true
                        }
                    }),
                    notes: "歌词模式无播放 · DWM 玻璃背景",
                },
                // Mini mode (380x176)
                MainCase {
                    id: "15_mini_playing_immersion",
                    window: "主窗口·迷你模式",
                    mode: Mode::Mini,
                    playing: true,
                    hover: true,
                    theme: "dark",
                    bg: "immersion",
                    patch: serde_json::json!({
                        "display": {
                            "themeMode": "dark",
                            "desktopRefraction": false,
                            "windowBackground": "immersion",
                            "immersionCompact": true
                        }
                    }),
                    notes: "迷你模式有播放 · 沉浸背景",
                },
                MainCase {
                    id: "16_mini_playing_glass_dark",
                    window: "主窗口·迷你模式",
                    mode: Mode::Mini,
                    playing: true,
                    hover: true,
                    theme: "dark",
                    bg: "glass (DWM Blurred)",
                    patch: serde_json::json!({
                        "display": {
                            "themeMode": "dark",
                            "desktopRefraction": false,
                            "windowBackground": "glass",
                            "immersionCompact": false
                        }
                    }),
                    notes: "迷你模式有播放 · DWM 玻璃背景 · 深色主题",
                },
                MainCase {
                    id: "17_mini_playing_glass_light",
                    window: "主窗口·迷你模式",
                    mode: Mode::Mini,
                    playing: true,
                    hover: true,
                    theme: "light",
                    bg: "glass (DWM Blurred)",
                    patch: serde_json::json!({
                        "display": {
                            "themeMode": "light",
                            "desktopRefraction": false,
                            "windowBackground": "glass",
                            "immersionCompact": false
                        }
                    }),
                    notes: "迷你模式有播放 · DWM 玻璃背景 · 浅色主题",
                },
                MainCase {
                    id: "18_mini_idle_immersion",
                    window: "主窗口·迷你模式",
                    mode: Mode::Mini,
                    playing: false,
                    hover: true,
                    theme: "dark",
                    bg: "immersion",
                    patch: serde_json::json!({
                        "display": {
                            "themeMode": "dark",
                            "desktopRefraction": false,
                            "windowBackground": "immersion",
                            "immersionCompact": true
                        }
                    }),
                    notes: "迷你模式无播放 · 沉浸背景",
                },
                MainCase {
                    id: "19_mini_idle_glass_dark",
                    window: "主窗口·迷你模式",
                    mode: Mode::Mini,
                    playing: false,
                    hover: true,
                    theme: "dark",
                    bg: "glass (DWM Blurred)",
                    patch: serde_json::json!({
                        "display": {
                            "themeMode": "dark",
                            "desktopRefraction": false,
                            "windowBackground": "glass",
                            "immersionCompact": false
                        }
                    }),
                    notes: "迷你模式无播放 · DWM 玻璃背景",
                },
                // Album mode (350x350)
                MainCase {
                    id: "20_album_playing_rest",
                    window: "主窗口·专辑模式",
                    mode: Mode::Album,
                    playing: true,
                    hover: false,
                    theme: "dark",
                    bg: "cover",
                    patch: serde_json::json!({
                        "display": {
                            "themeMode": "dark",
                            "desktopRefraction": false,
                            "windowBackground": "immersion"
                        }
                    }),
                    notes: "专辑模式有播放 · 静默纯封面态",
                },
                MainCase {
                    id: "21_album_playing_hover",
                    window: "主窗口·专辑模式",
                    mode: Mode::Album,
                    playing: true,
                    hover: true,
                    theme: "dark",
                    bg: "cover",
                    patch: serde_json::json!({
                        "display": {
                            "themeMode": "dark",
                            "desktopRefraction": false,
                            "windowBackground": "immersion"
                        }
                    }),
                    notes: "专辑模式有播放 · 悬停控制栏与歌名态",
                },
                MainCase {
                    id: "22_album_idle",
                    window: "主窗口·专辑模式",
                    mode: Mode::Album,
                    playing: false,
                    hover: true,
                    theme: "dark",
                    bg: "glass (DWM Blurred)",
                    patch: serde_json::json!({
                        "display": {
                            "themeMode": "dark",
                            "desktopRefraction": false,
                            "windowBackground": "glass",
                            "immersionCompact": false
                        }
                    }),
                    notes: "专辑模式无播放 · 空闲占位态",
                },
            ];

            for case in main_cases {
                let _ = player_any.update(cx, |_, w, cx| {
                    player_entity.update(cx, |pv, cx| {
                        pv.qa_set_overlay("none");
                        pv.qa_set_config_patch(case.patch);
                        if case.playing {
                            pv.qa_set_playing_track(doc.clone(), cover.clone(), 28_600.0);
                        } else {
                            pv.qa_set_idle();
                        }
                        pv.qa_set_mode(case.mode, case.hover, w, cx);
                        cx.notify();
                    });
                    w.activate_window();
                });
                oly_ui::win32_window::set_window_visible(main_hwnd, true);
                raise_hwnd_above_backdrop(main_hwnd);
                pump_frames(cx, player_any, 20, 24).await;
                if case.playing {
                    let _ = player_any.update(cx, |_, _, cx| {
                        player_entity.update(cx, |pv, cx| {
                            pv.qa_set_position_ms(28_600.0);
                            cx.notify();
                        });
                    });
                    pump_frames(cx, player_any, 4, 20).await;
                }
                let out_path = out_dir_task.join(format!("{}.png", case.id));
                if let Ok(dims) = capture_hwnd_bitblt(main_hwnd, 24, &out_path) {
                    log_shot(
                        case.id,
                        "1_主窗口各形态",
                        case.window,
                        if case.playing { "有播放" } else { "无播放" },
                        case.theme,
                        case.bg,
                        false,
                        "win32_bitblt",
                        dims,
                        case.notes,
                    );
                }
            }

            // Stage 2: Portrait Record State (380x650, portrait_morph = 0.0)
            let record_cases: [(&str, &str, &str, serde_json::Value, &str); 2] = [
                (
                    "10b_lyrics_record_immersion",
                    "dark",
                    "immersion",
                    serde_json::json!({
                        "display": {
                            "themeMode": "dark",
                            "desktopRefraction": false,
                            "windowBackground": "immersion",
                            "immersionCompact": true,
                            "showCover": true
                        }
                    }),
                    "歌词模式竖窗唱片态 · 沉浸背景 + 底部1行实时歌词微光条",
                ),
                (
                    "10c_lyrics_record_glass",
                    "dark",
                    "glass (DWM Blurred)",
                    serde_json::json!({
                        "display": {
                            "themeMode": "dark",
                            "desktopRefraction": false,
                            "windowBackground": "glass",
                            "immersionCompact": false,
                            "showCover": true
                        }
                    }),
                    "歌词模式竖窗唱片态 · DWM 玻璃背景 + 底部1行实时歌词微光条",
                ),
            ];
            for (id, theme, bg, patch, notes) in record_cases {
                let _ = player_any.update(cx, |_, w, cx| {
                    player_entity.update(cx, |pv, cx| {
                        pv.qa_set_overlay("none");
                        pv.qa_set_config_patch(patch);
                        pv.qa_set_playing_track(doc.clone(), cover.clone(), 28_600.0);
                        pv.qa_set_mode(Mode::Lyrics, false, w, cx);
                        pv.qa_set_portrait_record(true);
                        cx.notify();
                    });
                    w.activate_window();
                });
                oly_ui::win32_window::set_window_visible(main_hwnd, true);
                raise_hwnd_above_backdrop(main_hwnd);
                pump_frames(cx, player_any, 18, 24).await;
                let _ = player_any.update(cx, |_, _, cx| {
                    player_entity.update(cx, |pv, cx| {
                        pv.qa_set_position_ms(28_600.0);
                        cx.notify();
                    });
                });
                pump_frames(cx, player_any, 4, 20).await;
                let out_path = out_dir_task.join(format!("{id}.png"));
                if let Ok(dims) = capture_hwnd_bitblt(main_hwnd, 24, &out_path) {
                    log_shot(
                        id,
                        "1_主窗口各形态",
                        "主窗口·歌词唱片态",
                        "有播放",
                        theme,
                        bg,
                        false,
                        "win32_bitblt",
                        dims,
                        notes,
                    );
                }
            }

            // =================================================================
            // SECTION 2: 主窗口内嵌浮层 (More / 音量 / 歌词选择器) × 主题与背景
            // =================================================================
            let overlay_cases: [(&str, &str, &str, &str, &str, serde_json::Value); 8] = [
                (
                    "23_overlay_more_immersion_dark",
                    "more",
                    "dark",
                    "immersion",
                    "窗口沉浸背景 · More 菜单 (深色液态玻璃)",
                    serde_json::json!({"display": {"themeMode": "dark", "desktopRefraction": false, "windowBackground": "immersion", "coverLayout": "fusion", "fusionStyle": "extended", "showCover": true}}),
                ),
                (
                    "24_overlay_more_immersion_light",
                    "more",
                    "light",
                    "immersion",
                    "窗口沉浸背景 · More 菜单 (浅色主题)",
                    serde_json::json!({"display": {"themeMode": "light", "desktopRefraction": false, "windowBackground": "immersion", "coverLayout": "fusion", "fusionStyle": "extended", "showCover": true}}),
                ),
                (
                    "25_overlay_more_glass_dark",
                    "more",
                    "dark",
                    "glass (DWM Blurred)",
                    "窗口玻璃背景 · More 菜单 (深色嵌入式卡片)",
                    serde_json::json!({"display": {"themeMode": "dark", "desktopRefraction": false, "windowBackground": "glass", "coverLayout": "classic", "showCover": true}}),
                ),
                (
                    "26_overlay_more_glass_light",
                    "more",
                    "light",
                    "glass (DWM Blurred)",
                    "窗口玻璃背景 · More 菜单 (浅色嵌入式卡片)",
                    serde_json::json!({"display": {"themeMode": "light", "desktopRefraction": false, "windowBackground": "glass", "coverLayout": "classic", "showCover": true}}),
                ),
                (
                    "27_overlay_volume_dark",
                    "volume",
                    "dark",
                    "immersion",
                    "音量滑块浮层 · 深色主题",
                    serde_json::json!({"display": {"themeMode": "dark", "desktopRefraction": false, "windowBackground": "immersion", "coverLayout": "fusion", "fusionStyle": "extended", "showCover": true}}),
                ),
                (
                    "28_overlay_volume_light",
                    "volume",
                    "light",
                    "immersion",
                    "音量滑块浮层 · 浅色主题",
                    serde_json::json!({"display": {"themeMode": "light", "desktopRefraction": false, "windowBackground": "immersion", "coverLayout": "fusion", "fusionStyle": "extended", "showCover": true}}),
                ),
                (
                    "29_overlay_picker_dark",
                    "picker",
                    "dark",
                    "immersion",
                    "歌词版本选择器浮层 · 深色主题",
                    serde_json::json!({"display": {"themeMode": "dark", "desktopRefraction": false, "windowBackground": "immersion", "coverLayout": "fusion", "fusionStyle": "extended", "showCover": true}}),
                ),
                (
                    "30_overlay_picker_light",
                    "picker",
                    "light",
                    "immersion",
                    "歌词版本选择器浮层 · 浅色主题",
                    serde_json::json!({"display": {"themeMode": "light", "desktopRefraction": false, "windowBackground": "immersion", "coverLayout": "fusion", "fusionStyle": "extended", "showCover": true}}),
                ),
            ];
            for (id, ov, theme, bg, notes, patch) in overlay_cases {
                let _ = player_any.update(cx, |_, w, cx| {
                    player_entity.update(cx, |pv, cx| {
                        pv.qa_set_config_patch(patch);
                        pv.qa_set_playing_track(doc.clone(), cover.clone(), 28_600.0);
                        pv.qa_set_mode(Mode::Window, true, w, cx);
                        pv.qa_set_overlay(ov);
                        cx.notify();
                    });
                });
                raise_hwnd_above_backdrop(main_hwnd);
                pump_frames(cx, player_any, 16, 22).await;
                let out_path = out_dir_task.join(format!("{id}.png"));
                if let Ok(dims) = capture_hwnd_bitblt(main_hwnd, 20, &out_path) {
                    log_shot(
                        id,
                        "2_主窗口内嵌浮层",
                        &format!("内嵌浮层·{ov}"),
                        "有播放",
                        theme,
                        bg,
                        false,
                        "win32_bitblt",
                        dims,
                        notes,
                    );
                }
            }
            let _ = player_any.update(cx, |_, _, cx| {
                player_entity.update(cx, |pv, cx| {
                    pv.qa_set_overlay("none");
                    cx.notify();
                });
            });

            // Hide main window temporarily so standalone child windows sit cleanly centered over the backdrop.
            oly_ui::win32_window::set_window_visible(main_hwnd, false);
            cx.background_executor().timer(Duration::from_millis(80)).await;

            // =================================================================
            // SECTION 3: 独立窗口与弹窗 (设置 / 桌面歌词 / 关闭弹窗 / 托盘 / 壁纸条 / 歌词编辑器)
            // =================================================================

            // 3A. Standalone Settings window (632x496, DWM Blurred) across dark & light themes and key pages.
            let settings_cases: [(&str, &str, usize, &str); 6] = [
                ("31_settings_dark_appearance", "dark", 0, "设置窗口 · 深色 · 外观页"),
                ("32_settings_light_appearance", "light", 0, "设置窗口 · 浅色 · 外观页"),
                ("33_settings_dark_visual", "dark", 1, "设置窗口 · 深色 · 画面页"),
                ("34_settings_light_visual", "light", 1, "设置窗口 · 浅色 · 画面页"),
                ("35_settings_dark_lyrics", "dark", 2, "设置窗口 · 深色 · 歌词页"),
                ("36_settings_dark_experimental", "dark", 6, "设置窗口 · 深色 · 实验页"),
            ];
            for (id, theme, page, notes) in settings_cases {
                let _ = player_any.update(cx, |_, w, cx| {
                    player_entity.update(cx, |pv, cx| {
                        pv.qa_close_settings(cx);
                        pv.qa_set_config_patch(serde_json::json!({
                            "display": {
                                "themeMode": theme,
                                "desktopRefraction": false,
                                "windowBackground": "immersion"
                            }
                        }));
                        pv.qa_open_settings(page, w, cx);
                        cx.notify();
                    });
                });
                cx.background_executor().timer(Duration::from_millis(120)).await;
                let shandle = player_any
                    .update(cx, |_, _, cx| player_entity.read(cx).qa_settings_window())
                    .ok()
                    .flatten();
                if let Some(sh) = shandle {
                    let shwnd = sh
                        .update(cx, |_, w, cx| {
                            w.set_bounds(Bounds::centered(None, size(px(632.0), px(496.0)), cx));
                            w.activate_window();
                            oly_ui::win32_window::hwnd_from_window(w)
                        })
                        .ok()
                        .flatten();
                    if let Some(h) = shwnd {
                        raise_hwnd_above_backdrop(h);
                        pump_frames(cx, sh, 16, 22).await;
                        let out_path = out_dir_task.join(format!("{id}.png"));
                        if let Ok(dims) = capture_hwnd_bitblt(h, 24, &out_path) {
                            log_shot(
                                id,
                                "3_独立窗口与弹窗",
                                "设置窗口",
                                "通用",
                                theme,
                                "DWM Blurred",
                                false,
                                "win32_bitblt",
                                dims,
                                notes,
                            );
                        }
                    }
                }
            }
            let _ = player_any.update(cx, |_, _, cx| {
                player_entity.update(cx, |pv, cx| pv.qa_close_settings(cx));
            });

            // 3B. Desktop Lyrics window (Horizontal playing/hover/idle + Vertical playing/idle)
            let dl_bridge = player_any
                .update(cx, |_, _, cx| player_entity.read(cx).qa_desktop_bridge())
                .expect("desktop bridge");
            let dl_cases: [(&str, DesktopOrientation, bool, bool, &str, Option<f32>, &str); 7] = [
                ("37_desktop_horiz_playing_rest", DesktopOrientation::Horizontal, true, false, "dark", Some(160.0), "桌面歌词·横屏·有播放·静默态（含双语逐字）"),
                ("38_desktop_horiz_playing_hover_dark", DesktopOrientation::Horizontal, true, true, "dark", Some(160.0), "桌面歌词·横屏·下半区·悬停工具栏在上方（深色）"),
                ("38b_desktop_horiz_top_half_hover_dark", DesktopOrientation::Horizontal, true, true, "dark", Some(-200.0), "桌面歌词·横屏·上半区·悬停工具栏在下方（深色）"),
                ("39_desktop_horiz_playing_hover_light", DesktopOrientation::Horizontal, true, true, "light", Some(160.0), "桌面歌词·横屏·下半区·悬停工具栏（浅色）"),
                ("40_desktop_horiz_idle_hover", DesktopOrientation::Horizontal, false, true, "dark", Some(160.0), "桌面歌词·横屏·无播放空闲态"),
                ("41_desktop_vert_playing", DesktopOrientation::Vertical, true, true, "dark", None, "桌面歌词·竖屏·有播放"),
                ("42_desktop_vert_idle", DesktopOrientation::Vertical, false, true, "dark", None, "桌面歌词·竖屏·无播放"),
            ];
            for (id, orient, playing, hover, theme, y_off, notes) in dl_cases {
                let _ = player_any.update(cx, |_, _, cx| {
                    player_entity.update(cx, |pv, cx| {
                        pv.qa_set_config_patch(serde_json::json!({
                            "display": { "themeMode": theme, "desktopRefraction": false }
                        }));
                        if playing {
                            pv.qa_set_playing_track(doc.clone(), cover.clone(), 28_600.0);
                        } else {
                            pv.qa_set_idle();
                        }
                        pv.sync_desktop_bridge();
                        cx.notify();
                    });
                });
                let mut dcfg = DesktopLyricsConfig::default();
                dcfg.orientation = orient;
                dcfg.display_lines = 2;
                let (dw, dh) = dcfg.window_size();
                let parent_weak = player_entity.downgrade();
                let bridge_c = dl_bridge.clone();
                let dl_win = cx
                    .update(|cx| {
                        let mut b = Bounds::centered(None, size(px(dw), px(dh)), cx);
                        if let Some(dy) = y_off {
                            b.origin.y = px((f32::from(b.origin.y) + dy).max(40.0));
                        }
                        cx.open_window_sync(
                            WindowOptions {
                                inactive_frame_interval: None,
                                window_bounds: Some(WindowBounds::Windowed(b)),
                                titlebar: Some(TitlebarOptions {
                                    title: Some("OverLyrics Desktop Lyrics".into()),
                                    appears_transparent: true,
                                    traffic_light_position: None,
                                }),
                                window_background: WindowBackgroundAppearance::Transparent,
                                is_resizable: false,
                                focus: false,
                                ..Default::default()
                            },
                            move |w, cx| {
                                let ts = cx.text_system().clone();
                                cx.new(|cx| {
                                    let mut v = DesktopLyricsView::new(bridge_c, parent_weak, dcfg, ts, w, cx);
                                    v.qa_set_hover(hover);
                                    v
                                })
                            },
                        )
                    })
                    .expect("open desktop lyrics");
                let dl_any: AnyWindowHandle = dl_win.into();
                let dl_hwnd = dl_any
                    .update(cx, |_, w, _| oly_ui::win32_window::hwnd_from_window(w))
                    .ok()
                    .flatten();
                if let Some(h) = dl_hwnd {
                    raise_hwnd_above_backdrop(h);
                    pump_frames(cx, dl_any, 16, 22).await;
                    let out_path = out_dir_task.join(format!("{id}.png"));
                    if let Ok(dims) = capture_hwnd_bitblt(h, 20, &out_path) {
                        log_shot(
                            id,
                            "3_独立窗口与弹窗",
                            "桌面歌词",
                            if playing { "有播放" } else { "无播放" },
                            theme,
                            "Transparent Overlay",
                            false,
                            "win32_bitblt",
                            dims,
                            notes,
                        );
                    }
                }
                let _ = dl_any.update(cx, |_, w, _| w.remove_window());
                cx.background_executor().timer(Duration::from_millis(60)).await;
            }

            // 3C. Close Confirm Dialog (Dark & Light)
            for (id, theme_enum, theme_str, notes) in [
                ("43_close_dialog_dark", ThemeMode::Dark, "dark", "关闭确认弹窗 · 深色主题"),
                ("44_close_dialog_light", ThemeMode::Light, "light", "关闭确认弹窗 · 浅色主题"),
            ] {
                let bridge = SharedCloseDialogBridge::new();
                let bounds = dialog_bounds((780.0, 420.0), false);
                let dlg = cx
                    .update(|cx| {
                        cx.open_window_sync(
                            WindowOptions {
                                inactive_frame_interval: None,
                                window_bounds: Some(WindowBounds::Windowed(bounds)),
                                titlebar: Some(TitlebarOptions {
                                    title: Some("关闭窗口".into()),
                                    appears_transparent: true,
                                    traffic_light_position: None,
                                }),
                                window_background: WindowBackgroundAppearance::Blurred,
                                is_resizable: false,
                                focus: true,
                                ..Default::default()
                            },
                            move |_, cx| {
                                cx.new(|cx| CloseConfirmDialog::new(bridge, theme_enum, 0x0A84_FF, false, cx))
                            },
                        )
                    })
                    .expect("open close dialog");
                let dlg_any: AnyWindowHandle = dlg.into();
                let dlg_hwnd = dlg_any
                    .update(cx, |_, w, _| {
                        let h = oly_ui::win32_window::hwnd_from_window(w);
                        if let Some(hwnd) = h {
                            oly_ui::win32_window::configure_blurred_popover(hwnd);
                        }
                        h
                    })
                    .ok()
                    .flatten();
                if let Some(h) = dlg_hwnd {
                    raise_hwnd_above_backdrop(h);
                    pump_frames(cx, dlg_any, 16, 22).await;
                    let out_path = out_dir_task.join(format!("{id}.png"));
                    if let Ok(dims) = capture_hwnd_bitblt(h, 24, &out_path) {
                        log_shot(
                            id,
                            "3_独立窗口与弹窗",
                            "关闭确认弹窗",
                            "通用",
                            theme_str,
                            "DWM Blurred",
                            false,
                            "win32_bitblt",
                            dims,
                            notes,
                        );
                    }
                }
                let _ = dlg_any.update(cx, |_, w, _| w.remove_window());
                cx.background_executor().timer(Duration::from_millis(60)).await;
            }

            // 3D. Tray Menu Popover (Dark & Light)
            for (id, theme_enum, theme_str, notes) in [
                ("45_tray_menu_dark", ThemeMode::Dark, "dark", "托盘右键菜单 · 深色主题"),
                ("46_tray_menu_light", ThemeMode::Light, "light", "托盘右键菜单 · 浅色主题"),
            ] {
                let tbridge = SharedTrayBridge::new();
                tbridge.update_snapshot(TrayMenuSnapshot {
                    theme_mode: theme_enum,
                    corner_radius: 14.0,
                    accent_hex: 0x0A84_FF,
                    desktop_refraction: false,
                    desktop_open: true,
                    desktop_locked: false,
                    wallpaper_open: false,
                });
                let (tw, th) = TrayMenuPopover::window_size_for(true, false);
                let twin = cx
                    .update(|cx| {
                        cx.open_window_sync(
                            WindowOptions {
                                inactive_frame_interval: None,
                                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                                    None,
                                    size(px(tw), px(th)),
                                    cx,
                                ))),
                                titlebar: Some(TitlebarOptions {
                                    title: Some("OverLyrics Tray Menu".into()),
                                    appears_transparent: true,
                                    traffic_light_position: None,
                                }),
                                window_background: WindowBackgroundAppearance::Blurred,
                                is_resizable: false,
                                focus: true,
                                ..Default::default()
                            },
                            move |_, cx| cx.new(|cx| TrayMenuPopover::new(tbridge, cx)),
                        )
                    })
                    .expect("open tray menu");
                let t_any: AnyWindowHandle = twin.into();
                let t_hwnd = t_any
                    .update(cx, |_, w, _| {
                        let h = oly_ui::win32_window::hwnd_from_window(w);
                        if let Some(hwnd) = h {
                            oly_ui::win32_window::configure_blurred_popover(hwnd);
                        }
                        h
                    })
                    .ok()
                    .flatten();
                if let Some(h) = t_hwnd {
                    raise_hwnd_above_backdrop(h);
                    pump_frames(cx, t_any, 16, 22).await;
                    let out_path = out_dir_task.join(format!("{id}.png"));
                    if let Ok(dims) = capture_hwnd_bitblt(h, 16, &out_path) {
                        log_shot(
                            id,
                            "3_独立窗口与弹窗",
                            "托盘右键菜单",
                            "通用",
                            theme_str,
                            "Transparent Card",
                            false,
                            "win32_bitblt",
                            dims,
                            notes,
                        );
                    }
                }
                let _ = t_any.update(cx, |_, w, _| w.remove_window());
                cx.background_executor().timer(Duration::from_millis(60)).await;
            }

            // 3E. Wallpaper Control Bar (Collapsed & Expanded Dark/Light)
            let wp_bridge = player_any
                .update(cx, |_, _, cx| player_entity.read(cx).qa_wallpaper_bridge())
                .expect("wp bridge");
            for (id, expand, theme, notes) in [
                ("47_wallpaper_bar_collapsed_dark", false, "dark", "壁纸模式控制栏 · 收起态（进度胶囊）"),
                ("48_wallpaper_bar_expanded_dark", true, "dark", "壁纸模式控制栏 · 展开态（7按钮）· 深色"),
                ("49_wallpaper_bar_expanded_light", true, "light", "壁纸模式控制栏 · 展开态（7按钮）· 浅色"),
            ] {
                let _ = player_any.update(cx, |_, _, cx| {
                    player_entity.update(cx, |pv, cx| {
                        pv.qa_set_config_patch(serde_json::json!({
                            "display": { "themeMode": theme, "desktopRefraction": false }
                        }));
                        pv.qa_set_playing_track(doc.clone(), cover.clone(), 28_600.0);
                        pv.sync_desktop_bridge();
                        cx.notify();
                    });
                });
                let wb_c = wp_bridge.clone();
                let db_c = dl_bridge.clone();
                let bar_win = cx
                    .update(|cx| {
                        cx.open_window_sync(
                            WindowOptions {
                                inactive_frame_interval: None,
                                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                                    None,
                                    size(px(CONTROL_BAR_W), px(CONTROL_BAR_H)),
                                    cx,
                                ))),
                                titlebar: Some(TitlebarOptions {
                                    title: Some("OverLyrics Wallpaper Control".into()),
                                    appears_transparent: true,
                                    traffic_light_position: None,
                                }),
                                window_background: WindowBackgroundAppearance::Transparent,
                                is_resizable: false,
                                focus: false,
                                ..Default::default()
                            },
                            move |_, cx| {
                                cx.new(|_| {
                                    let mut b = WallpaperControlBar::new(wb_c, db_c);
                                    b.qa_set_expand(expand);
                                    b
                                })
                            },
                        )
                    })
                    .expect("open wallpaper bar");
                let bar_any: AnyWindowHandle = bar_win.into();
                let bar_hwnd = bar_any
                    .update(cx, |_, w, _| oly_ui::win32_window::hwnd_from_window(w))
                    .ok()
                    .flatten();
                if let Some(h) = bar_hwnd {
                    raise_hwnd_above_backdrop(h);
                    pump_frames(cx, bar_any, 16, 22).await;
                    let out_path = out_dir_task.join(format!("{id}.png"));
                    if let Ok(dims) = capture_hwnd_bitblt(h, 20, &out_path) {
                        log_shot(
                            id,
                            "3_独立窗口与弹窗",
                            "壁纸模式控制栏",
                            "有播放",
                            theme,
                            "Transparent Pill",
                            false,
                            "win32_bitblt",
                            dims,
                            notes,
                        );
                    }
                }
                let _ = bar_any.update(cx, |_, w, _| w.remove_window());
                cx.background_executor().timer(Duration::from_millis(60)).await;
            }

            // 3F. Lyric Editor window (With Lyrics & Empty)
            for (id, has_lyrics, notes) in [
                ("50_lyric_editor_playing", true, "独立歌词编辑器 · 有歌词编辑态"),
                ("51_lyric_editor_empty", false, "独立歌词编辑器 · 无歌词空态"),
            ] {
                let ebridge = SharedEditorBridge::new();
                ebridge.update_play_state(if has_lyrics { 28_600.0 } else { 0.0 }, has_lyrics);
                let edoc = if has_lyrics {
                    EditorDocState::from_lyric_doc(&doc)
                } else {
                    EditorDocState::empty_for_track("未在播放".into(), String::new(), String::new(), 0.0)
                };
                let parent_weak = player_entity.downgrade();
                let ewin = cx
                    .update(|cx| {
                        cx.open_window_sync(
                            WindowOptions {
                                inactive_frame_interval: None,
                                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                                    None,
                                    size(px(1160.0), px(720.0)),
                                    cx,
                                ))),
                                titlebar: Some(TitlebarOptions {
                                    title: Some("歌词编辑器 · OverLyrics".into()),
                                    appears_transparent: true,
                                    traffic_light_position: None,
                                }),
                                window_background: WindowBackgroundAppearance::Opaque,
                                is_resizable: true,
                                focus: true,
                                ..Default::default()
                            },
                            move |w, cx| {
                                cx.new(|cx| LyricEditorView::new(parent_weak, ebridge, edoc, 2, w, cx))
                            },
                        )
                    })
                    .expect("open lyric editor");
                let e_any: AnyWindowHandle = ewin.into();
                let e_hwnd = e_any
                    .update(cx, |_, w, _| oly_ui::win32_window::hwnd_from_window(w))
                    .ok()
                    .flatten();
                if let Some(h) = e_hwnd {
                    raise_hwnd_above_backdrop(h);
                    pump_frames(cx, e_any, 16, 22).await;
                    let out_path = out_dir_task.join(format!("{id}.png"));
                    if let Ok(dims) = capture_hwnd_bitblt(h, 16, &out_path) {
                        log_shot(
                            id,
                            "3_独立窗口与弹窗",
                            "歌词编辑器",
                            if has_lyrics { "有播放" } else { "无播放" },
                            "dark",
                            "Opaque",
                            false,
                            "win32_bitblt",
                            dims,
                            notes,
                        );
                    }
                }
                let _ = e_any.update(cx, |_, w, _| w.remove_window());
                cx.background_executor().timer(Duration::from_millis(60)).await;
            }

            // =================================================================
            // SECTION 4: 实时桌面折射 (desktopRefraction = true) — 单独区分!
            // 外部 Win32 BitBlt 因 WDA_EXCLUDEFROMCAPTURE 不可见；此处采用进程内
            // D3D11 render_to_image() 抓帧，并附一张外部 BitBlt 对照验证图。
            // =================================================================
            oly_ui::win32_window::set_window_visible(main_hwnd, true);
            raise_hwnd_above_backdrop(main_hwnd);

            let dda_main_cases: [(&str, &str, Mode, bool, &str, &str); 7] = [
                ("52_dda_win_clear_playing", "主窗口·窗口模式(折射)", Mode::Window, true, "clear", "实时桌面折射 · 清透 (clear) · 有播放 [D3D11进程内抓帧]"),
                ("53_dda_win_frost_playing", "主窗口·窗口模式(折射)", Mode::Window, true, "frost", "实时桌面折射 · 柔雾 (frost) · 有播放 [D3D11进程内抓帧]"),
                ("54_dda_win_lens_playing", "主窗口·窗口模式(折射)", Mode::Window, true, "lens", "实时桌面折射 · 透镜 (lens) · 有播放 [D3D11进程内抓帧]"),
                ("55_dda_win_prism_playing", "主窗口·窗口模式(折射)", Mode::Window, true, "prism", "实时桌面折射 · 棱镜 (prism) · 有播放 [D3D11进程内抓帧]"),
                ("56_dda_win_clear_idle", "主窗口·窗口模式(折射)", Mode::Window, false, "clear", "实时桌面折射 · 清透 (clear) · 无播放空闲态 [D3D11进程内抓帧]"),
                ("57_dda_mini_clear_playing", "主窗口·迷你模式(折射)", Mode::Mini, true, "clear", "迷你模式 · 实时桌面折射 · 清透 [D3D11进程内抓帧]"),
                ("58_dda_lyrics_clear_playing", "主窗口·歌词模式(折射)", Mode::Lyrics, true, "clear", "歌词模式 · 实时桌面折射 · 清透 [D3D11进程内抓帧]"),
            ];
            let mut verified_bitblt_invisible = false;
            for (id, win_name, mode, playing, glass_style, notes) in dda_main_cases {
                let _ = player_any.update(cx, |_, w, cx| {
                    player_entity.update(cx, |pv, cx| {
                        pv.qa_set_overlay("none");
                        pv.qa_set_config_patch(serde_json::json!({
                            "display": {
                                "themeMode": "glass",
                                "desktopRefraction": true,
                                "windowBackground": "glass",
                                "immersionCompact": false,
                                "ddaGlassStyle": glass_style,
                                "coverLayout": "classic",
                                "showCover": true
                            }
                        }));
                        if playing {
                            pv.qa_set_playing_track(doc.clone(), cover.clone(), 28_600.0);
                        } else {
                            pv.qa_set_idle();
                        }
                        pv.qa_set_mode(mode, true, w, cx);
                        cx.notify();
                    });
                });
                raise_hwnd_above_backdrop(main_hwnd);
                // Give DXGI DDA extra frames to acquire desktop backdrop after WDA_EXCLUDEFROMCAPTURE.
                pump_frames(cx, player_any, 24, 28).await;

                if !verified_bitblt_invisible {
                    verified_bitblt_invisible = true;
                    let verify_path = out_dir_task.join("59_dda_bitblt_invisible_proof.png");
                    if let Ok(dims) = capture_hwnd_bitblt(main_hwnd, 24, &verify_path) {
                        log_shot(
                            "59_dda_bitblt_invisible_proof",
                            "4_实时桌面折射",
                            "外部截屏对照验证",
                            "有播放",
                            "glass",
                            "DDA (clear)",
                            true,
                            "win32_bitblt",
                            dims,
                            "外部 BitBlt 实测对照：受 WDA_EXCLUDEFROMCAPTURE 保护，外部截屏只能看到后方桌面",
                        );
                    }
                }

                let out_path = out_dir_task.join(format!("{id}.png"));
                if let Ok(dims) = capture_d3d11(cx, player_any, &out_path) {
                    log_shot(
                        id,
                        "4_实时桌面折射",
                        win_name,
                        if playing { "有播放" } else { "无播放" },
                        "glass (LiquidGlass)",
                        &format!("DDA ({glass_style})"),
                        true,
                        "d3d11_render_to_image",
                        dims,
                        notes,
                    );
                }
            }

            // 4B. DDA standalone modals (Settings glass, Close Dialog glass, Tray Menu glass) via D3D11 readback
            oly_ui::win32_window::set_window_visible(main_hwnd, false);
            cx.background_executor().timer(Duration::from_millis(80)).await;

            // Settings (DDA glass)
            let _ = player_any.update(cx, |_, w, cx| {
                player_entity.update(cx, |pv, cx| {
                    pv.qa_close_settings(cx);
                    pv.qa_set_config_patch(serde_json::json!({
                        "display": {
                            "themeMode": "glass",
                            "desktopRefraction": true,
                            "ddaGlassStyle": "clear"
                        }
                    }));
                    pv.qa_open_settings(0, w, cx);
                    cx.notify();
                });
            });
            cx.background_executor().timer(Duration::from_millis(120)).await;
            if let Some(sh) = player_any
                .update(cx, |_, _, cx| player_entity.read(cx).qa_settings_window())
                .ok()
                .flatten()
            {
                let shwnd = sh
                    .update(cx, |_, w, cx| {
                        w.set_bounds(Bounds::centered(None, size(px(632.0), px(496.0)), cx));
                        w.activate_window();
                        oly_ui::win32_window::hwnd_from_window(w)
                    })
                    .ok()
                    .flatten();
                if let Some(h) = shwnd {
                    raise_hwnd_above_backdrop(h);
                    pump_frames(cx, sh, 24, 28).await;
                    let out_path = out_dir_task.join("60_dda_settings_glass.png");
                    if let Ok(dims) = capture_d3d11(cx, sh, &out_path) {
                        log_shot(
                            "60_dda_settings_glass",
                            "4_实时桌面折射",
                            "设置窗口(折射)",
                            "通用",
                            "glass (LiquidGlass)",
                            "DDA Liquid Glass",
                            true,
                            "d3d11_render_to_image",
                            dims,
                            "设置窗口 · 开启实时桌面折射 · 液态玻璃主题（含主窗口玻璃质感选项）[D3D11进程内抓帧]",
                        );
                    }
                }
            }
            let _ = player_any.update(cx, |_, _, cx| {
                player_entity.update(cx, |pv, cx| pv.qa_close_settings(cx));
            });

            // Close dialog (DDA glass)
            {
                let bridge = SharedCloseDialogBridge::new();
                let bounds = dialog_bounds((780.0, 420.0), true);
                let dlg = cx
                    .update(|cx| {
                        cx.open_window_sync(
                            WindowOptions {
                                inactive_frame_interval: None,
                                window_bounds: Some(WindowBounds::Windowed(bounds)),
                                titlebar: Some(TitlebarOptions {
                                    title: Some("关闭窗口".into()),
                                    appears_transparent: true,
                                    traffic_light_position: None,
                                }),
                                window_background: WindowBackgroundAppearance::Transparent,
                                is_resizable: false,
                                focus: true,
                                ..Default::default()
                            },
                            move |_, cx| {
                                cx.new(|cx| CloseConfirmDialog::new(bridge, ThemeMode::LiquidGlass, 0x0A84_FF, true, cx))
                            },
                        )
                    })
                    .expect("open dda close dialog");
                let dlg_any: AnyWindowHandle = dlg.into();
                let dlg_hwnd = dlg_any
                    .update(cx, |_, w, _| {
                        let h = oly_ui::win32_window::hwnd_from_window(w);
                        if let Some(hwnd) = h {
                            oly_ui::win32_window::configure_desktop_overlay(hwnd);
                        }
                        h
                    })
                    .ok()
                    .flatten();
                if let Some(h) = dlg_hwnd {
                    raise_hwnd_above_backdrop(h);
                    pump_frames(cx, dlg_any, 24, 28).await;
                    let out_path = out_dir_task.join("61_dda_close_dialog_glass.png");
                    if let Ok(dims) = capture_d3d11(cx, dlg_any, &out_path) {
                        log_shot(
                            "61_dda_close_dialog_glass",
                            "4_实时桌面折射",
                            "关闭确认弹窗(折射)",
                            "通用",
                            "glass (LiquidGlass)",
                            "DDA Liquid Glass",
                            true,
                            "d3d11_render_to_image",
                            dims,
                            "关闭确认弹窗 · 实时桌面折射 · 液态玻璃主题 [D3D11进程内抓帧]",
                        );
                    }
                }
                let _ = dlg_any.update(cx, |_, w, _| w.remove_window());
                cx.background_executor().timer(Duration::from_millis(60)).await;
            }

            // Tray menu (DDA glass)
            {
                let tbridge = SharedTrayBridge::new();
                tbridge.update_snapshot(TrayMenuSnapshot {
                    theme_mode: ThemeMode::LiquidGlass,
                    corner_radius: 14.0,
                    accent_hex: 0x0A84_FF,
                    desktop_refraction: true,
                    desktop_open: true,
                    desktop_locked: false,
                    wallpaper_open: false,
                });
                let (tw, th) = TrayMenuPopover::window_size(true);
                let twin = cx
                    .update(|cx| {
                        cx.open_window_sync(
                            WindowOptions {
                                inactive_frame_interval: None,
                                window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                                    None,
                                    size(px(tw), px(th)),
                                    cx,
                                ))),
                                titlebar: Some(TitlebarOptions {
                                    title: Some("OverLyrics Tray Menu".into()),
                                    appears_transparent: true,
                                    traffic_light_position: None,
                                }),
                                window_background: WindowBackgroundAppearance::Transparent,
                                is_resizable: false,
                                focus: true,
                                ..Default::default()
                            },
                            move |_, cx| cx.new(|cx| TrayMenuPopover::new(tbridge, cx)),
                        )
                    })
                    .expect("open dda tray menu");
                let t_any: AnyWindowHandle = twin.into();
                let t_hwnd = t_any
                    .update(cx, |_, w, _| {
                        let h = oly_ui::win32_window::hwnd_from_window(w);
                        if let Some(hwnd) = h {
                            oly_ui::win32_window::configure_desktop_overlay(hwnd);
                        }
                        h
                    })
                    .ok()
                    .flatten();
                if let Some(h) = t_hwnd {
                    raise_hwnd_above_backdrop(h);
                    pump_frames(cx, t_any, 24, 28).await;
                    let out_path = out_dir_task.join("62_dda_tray_menu_glass.png");
                    if let Ok(dims) = capture_d3d11(cx, t_any, &out_path) {
                        log_shot(
                            "62_dda_tray_menu_glass",
                            "4_实时桌面折射",
                            "托盘右键菜单(折射)",
                            "通用",
                            "glass (LiquidGlass)",
                            "DDA Liquid Glass",
                            true,
                            "d3d11_render_to_image",
                            dims,
                            "托盘右键菜单 · 实时桌面折射 · 液态玻璃主题 [D3D11进程内抓帧]",
                        );
                    }
                }
                let _ = t_any.update(cx, |_, w, _| w.remove_window());
            }

            // Save manifest.json
            let manifest_path = out_dir_task.join("manifest.json");
            let json = serde_json::to_string_pretty(&records).expect("serialize manifest");
            std::fs::write(&manifest_path, json).expect("write manifest.json");
            eprintln!("[audit] DONE! Saved {} screenshots to {}", records.len(), out_dir_task.display());
            let _ = cx.update(|cx| cx.quit());
        })
        .detach();
    });
}
