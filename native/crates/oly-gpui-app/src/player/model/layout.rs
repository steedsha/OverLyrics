//! Window, Fusion, and compact-mode layout metrics and lyric viewport calculation.

use super::*;

pub use oly_ui::geometry::Box4;

/// `wideArtworkSize` from `src/windows/lyrics/wide-artwork.ts`.
/// Blink lays out in 1/64 px `LayoutUnit`s, and the frozen region dump was
/// taken from the real browser: `5vw` at 1272 px is 63.59375, not 63.6. Any
/// CSS-derived length in this module goes through the same snap so the
/// predicted boxes land on the recorded numbers instead of 0.01 px away.
pub fn snap_layout_unit(value: f32) -> f32 {
    (value * 64.0).round() / 64.0
}

pub fn window_ui_scale(w: f32, h: f32, screen_w: f32, screen_h: f32, fullscreen: bool) -> f32 {
    if fullscreen {
        1.0
    } else {
        (w / screen_w.max(1.0))
            .min(h / screen_h.max(1.0))
            .clamp(0.25, 1.0)
    }
}

pub fn wide_artwork_size(w: f32, h: f32, screen_w: f32, screen_h: f32, fullscreen: bool) -> f32 {
    if fullscreen {
        (600.0_f32)
            .min(w / 2.0 - 56.0)
            .min(h - 216.0)
            .max(0.0)
    } else {
        let w_scale = (w / screen_w.max(1.0)).clamp(0.25, 1.0);
        let h_scale = (h / screen_h.max(1.0)).clamp(0.25, 1.0);
        let screen_col = (600.0_f32)
            .min(screen_w / 2.0 - 56.0)
            .min(screen_h - 216.0)
            .max(0.0);
        let wide_left = (snap_layout_unit((0.05 * screen_w).clamp(24.0, 96.0)) + 24.0) * w_scale;
        let gap = snap_layout_unit((0.06 * screen_w).clamp(32.0, 104.0)) * w_scale;
        let lyrics_right =
            (snap_layout_unit((0.05 * screen_w).clamp(24.0, 96.0)) - 24.0 - 18.0).max(16.0) * w_scale;
        let avail_w = (w - wide_left - gap - 18.0 * w_scale - lyrics_right).max(1.0);
        (screen_col * h_scale)
            .min(avail_w * 0.41)
            .min(h - 216.0 * h_scale)
            .max(0.0)
    }
}

/// The current adapter applies fontSize as a percentage of AMLL's viewport size.
pub fn font_px(w: f32, h: f32, font_size: f64) -> f32 {
    let chain = (0.05 * h).max(0.025 * w).max(12.0);
    chain * (font_size / BASE_FONT as f64) as f32
}

/// Every pixel measurement the view needs for one window size.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Metrics {
    pub win_w: f32,
    pub win_h: f32,
    pub font: f32,
    pub line_height: f32,
    pub trans_font: f32,
    pub trans_height: f32,
    pub lyrics: Box4,
    pub lyric_viewport: Box4,
    pub cover: Box4,
    /// `--wide-column`: the artwork column, and the width the transport and
    /// the progress bar use. It does **not** collapse when the cover is
    /// hidden — only `art_height` does.
    pub column: f32,
    /// `--wide-art-height`: `--wide-column` while the cover is shown, `0` when
    /// `showCover` is off.
    pub art_height: f32,
    /// Top of the `.cover-meta` line box (title ink starts here).
    pub cover_meta_top: f32,
    pub feather_px: f32,
    pub anchor_px: f32,
    pub wide_left: f32,
    pub toolbar: Box4,
    pub progress: Box4,
    pub ui_scale: f32,
}

/// The shipped window-mode geometry, derived from the CSS custom properties:
/// `--wide-left`, `--wide-gap`, `--wide-column`, `--wide-top`.
///
/// `showCover` only zeroes `--wide-art-height`; `--wide-column` and
/// `--wide-top` keep their values, so the lyric column, the progress bar and
/// the transport all stay where they are and only the artwork slot collapses.
pub fn metrics(w: f32, h: f32, screen: (f32, f32), fullscreen: bool, d: &Display) -> Metrics {
    if d.uses_fusion() {
        let h_scale = if fullscreen {
            1.0
        } else {
            (h / screen.1.max(1.0)).clamp(0.25, 1.0)
        };
        let ui_scale = ((w / 1920.0).min(h / 1080.0)).clamp(0.45, 1.35);
        let ctrl_w = (w * 0.34)
            .min((h * 0.60).max(200.0))
            .max(200.0)
            .min((w * 0.42).max(160.0));
        let cover_cx = w * 0.238;
        let ctrl_x = (cover_cx - ctrl_w * 0.5).max(w * 0.042);
        let bottom_pad = (h * 0.036).clamp(16.0, 44.0);

        let toolbar_h = 56.0 * ui_scale;
        let toolbar = Box4::new(
            ctrl_x,
            (h - bottom_pad - toolbar_h).max(0.0),
            ctrl_w,
            toolbar_h,
        );
        let progress_h = 34.0 * ui_scale;
        let progress = Box4::new(
            ctrl_x,
            (toolbar.y - 10.0 * ui_scale - progress_h).max(0.0),
            ctrl_w,
            progress_h,
        );
        let cover_meta_top = (progress.y - 70.0 * ui_scale).max(0.0);
        let cover = Box4::new(ctrl_x, 0.0, ctrl_w, (cover_meta_top - 12.0 * ui_scale).max(80.0));

        let top = h * 0.075;
        let bottom = h * 0.075;
        let lyrics_x = (w * 0.520).max(ctrl_x + ctrl_w + 18.0 * ui_scale);
        let lyrics_right = (w * 0.042).clamp(16.0, 72.0);
        let lyrics_w = (w - lyrics_x - lyrics_right).max(120.0);
        let lyrics = Box4::new(lyrics_x, top, lyrics_w, (h - top - bottom).max(1.0));

        let base_font = if fullscreen {
            font_px(w, h, d.font_size)
        } else {
            let ref_h = if screen.1 <= 1.0 { h } else { h.min(screen.1) };
            (0.05 * ref_h).max(12.0) * (d.font_size / BASE_FONT as f64) as f32
        };
        let width_cap = (lyrics_w * 0.095).max(12.0) * (d.font_size / BASE_FONT as f64) as f32;
        let font = base_font.min(width_cap).max(12.0);
        return Metrics {
            win_w: w,
            win_h: h,
            font,
            line_height: font * d.line_height_em,
            trans_font: (font * 0.5).max(10.0) * (d.trans_font_size as f32 / 100.0),
            trans_height: ((font * 0.5).max(10.0) * (d.trans_font_size as f32 / 100.0) * 1.5)
                .max((font * 0.5).max(10.0)),
            lyrics,
            lyric_viewport: lyrics,
            cover,
            column: ctrl_w,
            art_height: cover.h,
            cover_meta_top,
            feather_px: d.edge_feather * h_scale,
            anchor_px: lyrics.h * (d.top_offset / 100.0),
            wide_left: ctrl_x,
            toolbar,
            progress,
            ui_scale,
        };
    }

    let (wide_left, gap, shift_x, lyrics_right, column, h_scale, ui_scale) = if fullscreen {
        let wide_left = snap_layout_unit((0.05 * w).clamp(24.0, 96.0)) + 24.0;
        let gap = snap_layout_unit((0.06 * w).clamp(32.0, 104.0));
        let lyrics_right = (wide_left - 2.0 * 24.0 - 18.0).max(16.0);
        let column = wide_artwork_size(w, h, screen.0, screen.1, true);
        (wide_left, gap, 18.0, lyrics_right, column, 1.0, 1.0)
    } else {
        let w_scale = (w / screen.0.max(1.0)).clamp(0.25, 1.0);
        let h_scale = (h / screen.1.max(1.0)).clamp(0.25, 1.0);
        let wide_left_fs = snap_layout_unit((0.05 * screen.0).clamp(24.0, 96.0)) + 24.0;
        let gap_fs = snap_layout_unit((0.06 * screen.0).clamp(32.0, 104.0));
        let lyrics_right_fs = (wide_left_fs - 2.0 * 24.0 - 18.0).max(16.0);
        let screen_col = (600.0_f32)
            .min(screen.0 / 2.0 - 56.0)
            .min(screen.1 - 216.0)
            .max(0.0);
        let wide_left = wide_left_fs * w_scale;
        let gap = gap_fs * w_scale;
        let shift_x = 18.0 * w_scale;
        let lyrics_right = lyrics_right_fs * w_scale;
        let avail_w = (w - wide_left - gap - shift_x - lyrics_right).max(1.0);
        let column = (screen_col * h_scale)
            .min(avail_w * 0.41)
            .min(h - 216.0 * h_scale)
            .max(0.0);
        let ui_scale = if screen_col > 1.0 {
            (column / screen_col).clamp(0.25, 1.0)
        } else {
            h_scale
        };
        (wide_left, gap, shift_x, lyrics_right, column, h_scale, ui_scale)
    };
    let art_height = if d.show_cover { column } else { 0.0 };
    let lyrics_left = wide_left + column + gap + shift_x;
    let top = h * 0.08;
    let bottom = h * 0.08;
    let lyrics = if d.show_cover {
        Box4::new(
            lyrics_left,
            top,
            (w - lyrics_left - lyrics_right).max(1.0),
            (h - top - bottom).max(1.0),
        )
    } else {
        let reading_w = (w * 0.80).clamp(360.0, 1080.0).min((w - 64.0).max(1.0));
        let centered_x = ((w - reading_w) * 0.5).max(32.0);
        Box4::new(centered_x, top, reading_w, (h - top - bottom).max(1.0))
    };
    let wide_top = ((h - column - 220.0 * ui_scale) / 2.0).max(20.0 * ui_scale);
    let cover_top = if d.show_cover { wide_top } else { wide_top + 20.0 * ui_scale };
    let cover = Box4::new(wide_left, cover_top, column, art_height);
    let progress = Box4::new(
        wide_left,
        (wide_top + art_height + 102.0 * ui_scale).max(0.0),
        column,
        36.0 * ui_scale,
    );
    let toolbar = Box4::new(
        wide_left,
        (wide_top + art_height + 156.0 * ui_scale).max(0.0),
        column,
        64.0 * ui_scale,
    );
    let cover_meta_top = if d.show_cover {
        cover.bottom() + 24.0 * ui_scale
    } else {
        cover.bottom() + 12.0 * ui_scale
    };
    let font = if fullscreen {
        font_px(w, h, d.font_size)
    } else {
        let ref_h = if screen.1 <= 1.0 { h } else { h.min(screen.1) };
        (0.05 * ref_h).max(12.0) * (d.font_size / BASE_FONT as f64) as f32
    };
    Metrics {
        win_w: w,
        win_h: h,
        font,
        line_height: font * d.line_height_em,
        // `--ol-trans-size: calc(<pct> * max(.5em, 10px))`: a translation is
        // half the base size before the user's multiplier, and never under
        // 10 px.
        trans_font: (font * 0.5).max(10.0) * (d.trans_font_size as f32 / 100.0),
        trans_height: ((font * 0.5).max(10.0) * (d.trans_font_size as f32 / 100.0) * 1.5)
            .max((font * 0.5).max(10.0)),
        lyrics,
        lyric_viewport: lyrics,
        cover,
        column,
        art_height,
        cover_meta_top,
        feather_px: d.edge_feather * h_scale,
        anchor_px: lyrics.h * (d.top_offset / 100.0),
        wide_left,
        toolbar,
        progress,
        ui_scale,
    }
}

/// Host owns clipping/gestures; text padding and width never resize the host.
pub fn lyric_content(viewport:Box4,font:f32,window_width:f32,d:&Display)->Box4 {
 let pad=(font*d.line_padding_x.unwrap_or(if window_width<=768.{0.}else{1.})).min(((viewport.w-1.)*0.5).max(0.));
 let available=(viewport.w-2.*pad).max(1.);let width=(available*d.line_width_aspect).max(1.).min(available);
 Box4::new(viewport.x+pad.min(viewport.w*0.5)+if d.align_right{available-width}else{0.},viewport.y,width,viewport.h)
}

/// The two compact layouts from lyrics.css; window height never moves the header.
pub fn compact_metrics(w:f32,h:f32,lyrics:bool,d:&Display)->Metrics {
 let mut m=metrics(w,h,(w,h),false,d);
 m.column=(w-32.).max(1.);m.wide_left=16.;m.art_height=56.;
 m.cover=Box4::new(16.,16.,m.art_height,m.art_height);m.cover_meta_top=22.;
 m.toolbar=if lyrics{Box4::new((w-296.)/2.,h-106.,296.,52.)}else{Box4::new((w-192.)/2.,86.,192.,44.)};
 m.progress=Box4::new(27.,if lyrics{h-160.}else{137.},(w-54.).max(1.),24.);
 m.lyrics=Box4::new(12.,104.,(w-24.).max(1.),(h-132.).max(1.));m.lyric_viewport=m.lyrics;
 m.font=font_px(w,if lyrics{h}else{650.},d.font_size);m.line_height=m.font*d.line_height_em;
 m.trans_font=(m.font*0.5).max(10.)*d.trans_font_size as f32/100.;m.trans_height=m.trans_font*1.5;
 m.anchor_px=m.lyrics.h*d.top_offset/100.;m.feather_px=40.;m
}
