//! SVG geometry reused from OverLyricsLite/src/windows/lyrics/icons.tsx.
use super::model::Box4;
use gpui::*;
#[derive(Clone, Copy)]
pub enum Icon {
    Play,
    Pause,
    Prev,
    Next,
    Volume,
    More,
    List,
    Sync,
    Settings,
    Close,
    Lyrics,
    Refresh,
    MotionCover,
    Minimize,
    Fullscreen,
    FullscreenExit,
    Plus,
    Search,
    ArrowLeft,
    CoverExpand,
    CoverCollapse,
    MusicNote,
    Pin,
    PinFilled,
    DesktopLyrics,
    Lock,
    Unlock,
    TranslateOn,
    TranslateOff,
    FontSize,
    Palette,
    CoverArt,
    FusionCover,
    Wallpaper,
    WindowLayout,
    MediaDevices,
    ChevronRight,
    BrandAmll,
    BrandAppleMusic,
    BrandQqMusic,
    BrandKugou,
    BrandNetease,
    BrandLrclib,
    BrandSpotify,
    BrandLocalLyric,
    BrandEditedLyric,
    Labs,
    Info,
    Eye,
    EyeOff,
}
pub fn paint(window: &mut Window, cx: &App, icon: Icon, r: Box4, color: Hsla) {
    paint_transformed(window, cx, icon, r, color, TransformationMatrix::unit());
}
fn paint_transformed(
    window: &mut Window,
    cx: &App,
    icon: Icon,
    r: Box4,
    color: Hsla,
    transform: TransformationMatrix,
) {
    let (name, data): (&str, &[u8]) = match icon {
        Icon::Play => (
            "legacy/play.svg",
            include_bytes!("../../assets/icons/play.svg"),
        ),
        Icon::Pause => (
            "legacy/pause.svg",
            include_bytes!("../../assets/icons/pause.svg"),
        ),
        Icon::Prev => (
            "legacy/prev.svg",
            include_bytes!("../../assets/icons/prev.svg"),
        ),
        Icon::Next => (
            "legacy/next.svg",
            include_bytes!("../../assets/icons/next.svg"),
        ),
        Icon::Volume => (
            "legacy/volume.svg",
            include_bytes!("../../assets/icons/volume.svg"),
        ),
        Icon::List => (
            "legacy/list.svg",
            include_bytes!("../../assets/icons/list.svg"),
        ),
        Icon::Sync => (
            "legacy/sync.svg",
            include_bytes!("../../assets/icons/sync.svg"),
        ),
        Icon::Settings => (
            "legacy/settings.svg",
            include_bytes!("../../assets/icons/settings.svg"),
        ),
        Icon::More => (
            "legacy/more.svg",
            include_bytes!("../../assets/icons/more.svg"),
        ),
        Icon::Close => (
            "legacy/close.svg",
            include_bytes!("../../assets/icons/close.svg"),
        ),
        Icon::Lyrics => (
            "legacy/lyrics.svg",
            include_bytes!("../../assets/icons/lyrics.svg"),
        ),
        Icon::Refresh => (
            "legacy/refresh.svg",
            include_bytes!("../../assets/icons/refresh.svg"),
        ),
        Icon::MotionCover => (
            "legacy/motion_cover.svg",
            include_bytes!("../../assets/icons/motion_cover.svg"),
        ),
        Icon::Minimize => (
            "legacy/minimize.svg",
            include_bytes!("../../assets/icons/minimize.svg"),
        ),
        Icon::Fullscreen => (
            "legacy/fullscreen.svg",
            include_bytes!("../../assets/icons/fullscreen.svg"),
        ),
        Icon::FullscreenExit => (
            "legacy/fullscreen_exit.svg",
            include_bytes!("../../assets/icons/fullscreen_exit.svg"),
        ),
        Icon::Plus => (
            "legacy/plus.svg",
            include_bytes!("../../assets/icons/plus.svg"),
        ),
        Icon::Search => (
            "legacy/search.svg",
            include_bytes!("../../assets/icons/search.svg"),
        ),
        Icon::ArrowLeft => (
            "legacy/arrow_left.svg",
            include_bytes!("../../assets/icons/arrow_left.svg"),
        ),
        Icon::CoverExpand => (
            "legacy/cover_expand.svg",
            include_bytes!("../../assets/icons/cover_expand.svg"),
        ),
        Icon::CoverCollapse => (
            "legacy/cover_collapse.svg",
            include_bytes!("../../assets/icons/cover_collapse.svg"),
        ),
        Icon::MusicNote => (
            "legacy/music_note.svg",
            include_bytes!("../../assets/icons/music_note.svg"),
        ),
        Icon::Pin => (
            "legacy/pin.svg",
            include_bytes!("../../assets/icons/pin.svg"),
        ),
        Icon::PinFilled => (
            "legacy/pin_filled.svg",
            include_bytes!("../../assets/icons/pin_filled.svg"),
        ),
        Icon::DesktopLyrics => (
            "legacy/desktop_lyrics.svg",
            include_bytes!("../../assets/icons/desktop_lyrics.svg"),
        ),
        Icon::Lock => (
            "legacy/lock.svg",
            include_bytes!("../../assets/icons/lock.svg"),
        ),
        Icon::Unlock => (
            "legacy/unlock.svg",
            include_bytes!("../../assets/icons/unlock.svg"),
        ),
        Icon::TranslateOn => (
            "legacy/translate_on.svg",
            include_bytes!("../../assets/icons/translate_on.svg"),
        ),
        Icon::TranslateOff => (
            "legacy/translate_off.svg",
            include_bytes!("../../assets/icons/translate_off.svg"),
        ),
        Icon::FontSize => (
            "legacy/font_size.svg",
            include_bytes!("../../assets/icons/font_size.svg"),
        ),
        Icon::Palette => (
            "legacy/palette.svg",
            include_bytes!("../../assets/icons/palette.svg"),
        ),
        Icon::CoverArt => (
            "legacy/cover_art.svg",
            include_bytes!("../../assets/icons/cover_art.svg"),
        ),
        Icon::FusionCover => (
            "legacy/fusion_cover.svg",
            include_bytes!("../../assets/icons/fusion_cover.svg"),
        ),
        Icon::Wallpaper => (
            "legacy/wallpaper.svg",
            include_bytes!("../../assets/icons/wallpaper.svg"),
        ),
        Icon::WindowLayout => (
            "legacy/window_layout.svg",
            include_bytes!("../../assets/icons/window_layout.svg"),
        ),
        Icon::MediaDevices => (
            "legacy/media_devices.svg",
            include_bytes!("../../assets/icons/media_devices.svg"),
        ),
        Icon::ChevronRight => (
            "legacy/chevron_right.svg",
            include_bytes!("../../assets/icons/chevron_right.svg"),
        ),
        Icon::BrandAmll => (
            "legacy/brand_amll.svg",
            include_bytes!("../../assets/icons/brand_amll.svg"),
        ),
        Icon::BrandAppleMusic => (
            "legacy/brand_apple_music.svg",
            include_bytes!("../../assets/icons/brand_apple_music.svg"),
        ),
        Icon::BrandQqMusic => (
            "legacy/brand_qq_music.svg",
            include_bytes!("../../assets/icons/brand_qq_music.svg"),
        ),
        Icon::BrandKugou => (
            "legacy/brand_kugou.svg",
            include_bytes!("../../assets/icons/brand_kugou.svg"),
        ),
        Icon::BrandNetease => (
            "legacy/brand_netease.svg",
            include_bytes!("../../assets/icons/brand_netease.svg"),
        ),
        Icon::BrandLrclib => (
            "legacy/brand_lrclib.svg",
            include_bytes!("../../assets/icons/brand_lrclib.svg"),
        ),
        Icon::BrandSpotify => (
            "legacy/brand_spotify.svg",
            include_bytes!("../../assets/icons/brand_spotify.svg"),
        ),
        Icon::BrandLocalLyric => (
            "legacy/brand_local_lyric.svg",
            include_bytes!("../../assets/icons/brand_local_lyric.svg"),
        ),
        Icon::BrandEditedLyric => (
            "legacy/brand_edited_lyric.svg",
            include_bytes!("../../assets/icons/brand_edited_lyric.svg"),
        ),
        Icon::Labs => (
            "legacy/flask.svg",
            include_bytes!("../../assets/icons/flask.svg"),
        ),
        Icon::Info => (
            "legacy/info.svg",
            include_bytes!("../../assets/icons/info.svg"),
        ),
        Icon::Eye => (
            "legacy/eye.svg",
            include_bytes!("../../assets/icons/eye.svg"),
        ),
        Icon::EyeOff => (
            "legacy/eye_off.svg",
            include_bytes!("../../assets/icons/eye_off.svg"),
        ),
    };
    if let Err(error) = window.paint_svg(
        bounds(point(px(r.x), px(r.y)), size(px(r.w), px(r.h))),
        name.into(),
        Some(data),
        transform,
        color,
        cx,
    ) {
        log::warn!("legacy icon {name}: {error:#}");
    }
}

fn affine_around(
    r: Box4,
    sx: f32,
    sy: f32,
    theta: f32,
    offset: [f32; 2],
    scale: f32,
) -> TransformationMatrix {
    let (cos, sin) = (theta.cos(), theta.sin());
    let a = sx * cos;
    let b = -sy * sin;
    let c = sx * sin;
    let d = sy * cos;
    let cx_d = (r.x + r.w * 0.5) * scale;
    let cy_d = (r.y + r.h * 0.5) * scale;
    TransformationMatrix {
        rotation_scale: [[a, b], [c, d]],
        translation: [
            cx_d - (a * cx_d + b * cy_d) + offset[0] * scale,
            cy_d - (c * cx_d + d * cy_d) + offset[1] * scale,
        ],
    }
}

pub fn paint_elastic(
    window: &mut Window,
    cx: &App,
    icon: Icon,
    r: Box4,
    color: Hsla,
    f: super::interaction::Feedback,
) {
    paint_elastic_scaled(window, cx, icon, r, 1.0, color, f);
}

/// Like [`paint_elastic`], applying an extra uniform GPU scale around `r`'s center
/// so animated icon size transitions reuse endpoint SVG atlas entries instead of
/// rasterizing intermediate fractional sizes.
pub fn paint_elastic_scaled(
    window: &mut Window,
    cx: &App,
    icon: Icon,
    r: Box4,
    extra_scale: f32,
    color: Hsla,
    f: super::interaction::Feedback,
) {
    paint_elastic_rotated_scaled(window, cx, icon, r, extra_scale, color, f, 0.0);
}

pub fn paint_elastic_rotated(
    window: &mut Window,
    cx: &App,
    icon: Icon,
    r: Box4,
    color: Hsla,
    f: super::interaction::Feedback,
    theta_rad: f32,
) {
    paint_elastic_rotated_scaled(window, cx, icon, r, 1.0, color, f, theta_rad);
}

#[allow(clippy::too_many_arguments)]
fn paint_elastic_rotated_scaled(
    window: &mut Window,
    cx: &App,
    icon: Icon,
    r: Box4,
    extra_scale: f32,
    color: Hsla,
    f: super::interaction::Feedback,
    theta_rad: f32,
) {
    // Deform the sprite, keeping SVG raster dimensions and atlas entries stable.
    let hop = f.hop.clamp(-0.08, 0.16);
    let es = extra_scale.clamp(0.25, 2.5);
    let sx = ((1.0 + f.squeeze[0] * 0.35 + hop * 0.72) * es).max(0.25);
    let sy = ((1.0 + f.squeeze[1] * 0.35 + hop * 0.72) * es).max(0.25);
    let lift_y = -hop * (r.h * es * 0.11).clamp(1.4, 3.6);
    let scale = window.scale_factor();
    let transform = affine_around(
        r,
        sx,
        sy,
        theta_rad,
        [f.pull[0] * 0.65, f.pull[1] * 0.65 + lift_y],
        scale,
    );
    paint_transformed(window, cx, icon, r, color, transform);
}

/// Gentle crossfade transition between two state icons (e.g., Play <-> Pause).
pub fn paint_toggle(
    window: &mut Window,
    cx: &App,
    off_icon: Icon,
    on_icon: Icon,
    r: Box4,
    color: Hsla,
    f: super::interaction::Feedback,
    morph: f32,
) {
    paint_toggle_scaled(window, cx, off_icon, on_icon, r, 1.0, color, f, morph);
}

/// Like [`paint_toggle`], applying an extra uniform GPU scale around `r`'s center.
#[allow(clippy::too_many_arguments)]
pub fn paint_toggle_scaled(
    window: &mut Window,
    cx: &App,
    off_icon: Icon,
    on_icon: Icon,
    r: Box4,
    extra_scale: f32,
    color: Hsla,
    f: super::interaction::Feedback,
    morph: f32,
) {
    // State changes should not multiply the ordinary hover hop.
    let f = super::interaction::Feedback { hop: f.hop * 0.35, ..f };
    let es = extra_scale.clamp(0.25, 2.5);
    if (morph - 0.0).abs() < 0.003 {
        paint_elastic_scaled(window, cx, off_icon, r, es, color, f);
        return;
    }
    if (morph - 1.0).abs() < 0.003 {
        paint_elastic_scaled(window, cx, on_icon, r, es, color, f);
        return;
    }
    let p = morph.clamp(0.0, 1.0);
    let over = (morph - p).clamp(-0.03, 0.03);
    let hop = f.hop.clamp(-0.08, 0.16);
    let lift_y = -hop * (r.h * es * 0.11).clamp(1.4, 3.6);
    let scale = window.scale_factor();

    let off_a = 1.0 - p;
    if off_a > 0.01 {
        let bounce = if over < 0.0 { -over * 0.2 } else { 0.0 };
        let base = (0.94 + 0.06 * (1.0 - p) + bounce + hop * 0.72).max(0.42);
        let sx = ((base * (1.0 + f.squeeze[0] * 0.35) + over.abs() * 0.12) * es).max(0.25);
        let sy = ((base * (1.0 + f.squeeze[1] * 0.35) - over.abs() * 0.08) * es).max(0.25);
        let theta = -0.08 * p - over * 0.1;
        let transform = affine_around(
            r,
            sx,
            sy,
            theta,
            [f.pull[0] * 0.65, f.pull[1] * 0.65 + lift_y],
            scale,
        );
        let c = Hsla {
            a: color.a * off_a,
            ..color
        };
        paint_transformed(window, cx, off_icon, r, c, transform);
    }

    let on_a = p;
    if on_a > 0.01 {
        let bounce = if over > 0.0 { over * 0.2 } else { 0.0 };
        let base = (0.94 + 0.06 * p + bounce + hop * 0.72).max(0.42);
        let sx = ((base * (1.0 + f.squeeze[0] * 0.35) - over.abs() * 0.08) * es).max(0.25);
        let sy = ((base * (1.0 + f.squeeze[1] * 0.35) + over.abs() * 0.12) * es).max(0.25);
        let theta = 0.08 * (1.0 - p) - over * 0.1;
        let transform = affine_around(
            r,
            sx,
            sy,
            theta,
            [f.pull[0] * 0.65, f.pull[1] * 0.65 + lift_y],
            scale,
        );
        let c = Hsla {
            a: color.a * on_a,
            ..color
        };
        paint_transformed(window, cx, on_icon, r, c, transform);
    }
}
