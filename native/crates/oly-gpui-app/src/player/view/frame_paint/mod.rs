//! Main player window frame painting (background, cover, lyrics, transport, overlays).

mod chrome_stage;
mod overlays;
mod panels;
mod stage;

pub(in crate::player) use panels::paint_volume_pill_panel_contents;
pub(in crate::player::view) use panels::any_lyric_source_enabled;

use super::*;

/// One fixture file: the envelope keeps the document under `doc`.
pub(super) fn load_fixture(path: &std::path::Path) -> anyhow::Result<(LyricDoc, String)> {
    let value: serde_json::Value = serde_json::from_str(&std::fs::read_to_string(path)?)?;
    let doc = value.get("doc").unwrap_or(&value);
    let provider = doc
        .get("provider")
        .and_then(|p| p.as_str())
        .unwrap_or("fixture")
        .to_string();
    Ok((serde_json::from_value(doc.clone())?, provider))
}

pub(super) fn paint_frame(
    window: &mut Window,
    cx: &mut App,
    plan: &Plan,
    candidates: &[PickerEntry],
    _picked: usize,
    volume_value: f64,
) {
    let settings_light = plan.display.theme_mode == model::ThemeMode::Light;
    let overlay_theme_mode = if plan.settings_only {
        plan.display.theme_mode
    } else {
        plan.display.theme_mode.overlay_mode()
    };
    let light_panel = overlay_theme_mode == model::ThemeMode::Light;
    chrome::set_light_theme(plan.settings_only && settings_light);
    let feedback = |key: Hot| {
        plan.feedback
            .iter()
            .find(|(h, _)| *h == key)
            .map(|(_, f)| *f)
            .unwrap_or_default()
    };
    let win_radius = if plan.fullscreen || plan.wallpaper_mode {
        0.0
    } else {
        plan.display.corner_radius
    };
    let panel_radius = if plan.settings_only {
        crate::player::ui_v2::settings_corner_radius(plan.display.corner_radius)
    } else {
        plan.display.corner_radius.clamp(12.0, 24.0)
    };

    // Use grayscale antialiasing on dark immersion backdrops so bold white titles
    // (Mini / Lyrics headers) stay smooth and free of Windows ClearType colour fringing.
    let opaque_subpixel = false;
    if !plan.settings_only {
        stage::paint_backdrop(window, plan, win_radius);
    }
    window.with_opaque_surface_subpixel(opaque_subpixel, |window| {
        if !plan.settings_only {
            let fg_alpha = plan.content_alpha.clamp(0.0, 1.0);
            let cg_alpha = plan.chrome_alpha.clamp(0.0, 1.0);
            if fg_alpha > 0.005 {
                let cover_vis = if plan.mode == Mode::Window { plan.cover_vis } else { 1.0 };
                let cover_alpha = (fg_alpha * cover_vis).clamp(0.0, 1.0);
                let fusion_mix = if plan.mode == Mode::Window || plan.lyrics_fusion_morph > 0.001 {
                    plan.fusion_mix.clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let compact_cg_alpha = if plan.mode == Mode::Lyrics {
                    (cg_alpha * plan.compact_chrome_alpha.max(1.0 - plan.portrait_morph)).clamp(0.0, 1.0)
                } else if plan.mode == Mode::Album {
                    (cg_alpha * plan.compact_chrome_alpha).clamp(0.0, 1.0)
                } else {
                    cg_alpha
                };
                stage::paint_cover_stage(
                    window,
                    cx,
                    plan,
                    win_radius,
                    fg_alpha,
                    cover_alpha,
                    cover_vis,
                    fusion_mix,
                    feedback,
                );
                stage::paint_lyrics_column(window, plan, fg_alpha, cg_alpha);
                stage::paint_cover_meta(
                    window,
                    plan,
                    win_radius,
                    fg_alpha,
                    cg_alpha,
                    cover_alpha,
                    cover_vis,
                    fusion_mix,
                    feedback,
                );
                chrome_stage::paint_playbar_and_scrollbar(
                    window,
                    cx,
                    plan,
                    light_panel,
                    cg_alpha,
                    cover_alpha,
                    cover_vis,
                    compact_cg_alpha,
                    feedback,
                );
                chrome_stage::paint_transport(
                    window,
                    cx,
                    plan,
                    light_panel,
                    cg_alpha,
                    cover_alpha,
                    compact_cg_alpha,
                    feedback,
                );
                chrome_stage::paint_window_chrome(
                    window,
                    cx,
                    plan,
                    light_panel,
                    win_radius,
                    fg_alpha,
                    cg_alpha,
                    feedback,
                );
            }
        }

        let panel_theme = plan.display.theme_mode.to_ui();
        let overlay_theme = overlay_theme_mode.to_ui();
        overlays::paint_panels(
            window,
            cx,
            plan,
            candidates,
            volume_value,
            panel_radius,
            light_panel,
            panel_theme,
            overlay_theme,
            feedback,
        );
        overlays::paint_overlays_and_hud(
            window,
            plan,
            win_radius,
            if plan.settings_only { panel_theme } else { overlay_theme },
        );
    });
    chrome::set_light_theme(false);
}
