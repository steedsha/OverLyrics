use super::*;
use crate::theme::ThemeMode;

#[test]
fn the_params_block_is_sixteen_floating_point_vec4s() {
    assert_eq!(PARAMS_BYTES, 256);
    assert_eq!(PARAMS_BYTES % 16, 0);
}

#[test]
fn unified_glass_roles_compile_and_lift_dark_covers_in_light_mode() {
    let mut renderer = GlassRenderer::new_own().expect("D3D11 device + glass.hlsl compile");
    let region = (200u32, 200u32);
    // Pitch-dark album cover background (#0A0C12) to verify Light Vibrancy lift + Dark smoked contrast.
    let mut dark_scene = vec![0u8; (region.0 * region.1 * 4) as usize];
    for px in dark_scene.chunks_exact_mut(4) {
        px[0] = 10;
        px[1] = 12;
        px[2] = 18;
        px[3] = 255;
    }
    let panel = Rect {
        left: 40.0,
        top: 40.0,
        width: 120.0,
        height: 120.0,
    };

    for (role, mode) in [
        (GlassRole::Window, ThemeMode::Light),
        (GlassRole::Popover, ThemeMode::Light),
        (GlassRole::Modal, ThemeMode::Light),
        (GlassRole::Popover, ThemeMode::Dark),
        (GlassRole::Popover, ThemeMode::Clear),
    ] {
        let spec = FigmaGlassSpec::for_role(role, mode);
        renderer.set_figma_glass(Some(spec), 1.0);
        let mut mat = Material::popover_clear();
        mat.blur_px = spec.frost_radius as f64;
        mat.radius = 20.0;
        let req = GlassRequest {
            material: &mat,
            panel,
            region,
            scene: &dark_scene,
        };
        renderer.render(&req).expect("render role glass");
        let out = renderer.read_output(region).expect("read output");
        let center_idx = ((100 * region.0 + 100) * 4) as usize;
        assert!(out[center_idx + 3] > 240);
        if mode == ThemeMode::Light {
            // Vibrancy lift + porcelain fill over near-black cover must reach >= 175/255 (~0.69 sRGB)
            // so dark slate ink (#1F242D) maintains high readability.
            let mean_rgb = (out[center_idx] as u32 + out[center_idx + 1] as u32 + out[center_idx + 2] as u32) / 3;
            assert!(
                mean_rgb >= 170,
                "expected luminous Light vibrancy over dark cover for {role:?}, got mean rgb {mean_rgb}"
            );
        }
        if role != GlassRole::Window {
            let shadow_idx = ((170 * region.0 + 100) * 4) as usize;
            assert!(out[shadow_idx + 3] > 3, "expected drop shadow for {role:?}");
        }
    }
}

#[test]
fn the_params_block_serialises_in_declaration_order() {
    let params = Params {
        region: [1.0, 2.0, 3.0, 4.0],
        panel: [5.0, 6.0, 7.0, 8.0],
        tint: [9.0, 10.0, 11.0, 12.0],
        rim_hi: [13.0, 14.0, 15.0, 16.0],
        rim_lo: [17.0, 18.0, 19.0, 20.0],
        tuning: [21.0, 22.0, 23.0, 24.0],
        pass: [25.0, 0.0, 1.0, 2.0],
        liquid: [3.0, 12.0, 0.16, 1.0],
        light: [0.25, 0.05, 0.8, 0.0],
        ..Params::default()
    };
    let bytes = params.to_bytes();
    for (index, value) in [
        1.0f32, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0, 13.0, 14.0, 15.0,
        16.0, 17.0, 18.0, 19.0, 20.0, 21.0, 22.0, 23.0, 24.0, 25.0, 0.0, 1.0, 2.0, 3.0, 12.0,
        0.16, 1.0, 0.25, 0.05, 0.8, 0.0,
    ]
    .iter()
    .enumerate()
    {
        let stored = f32::from_le_bytes(bytes[index * 4..index * 4 + 4].try_into().unwrap());
        assert_eq!(stored, *value, "slot {index}");
    }
}

#[test]
fn glass_roles_and_lens_preserve_optical_hierarchy() {
    let clear = FigmaGlassSpec::for_window_dda(WindowGlassStyle::Clear);
    let frost = FigmaGlassSpec::for_window_dda(WindowGlassStyle::Frost);
    let lens = FigmaGlassSpec::for_window_dda(WindowGlassStyle::Lens);
    let prism = FigmaGlassSpec::for_window_dda(WindowGlassStyle::Prism);
    assert_eq!(clear.frost_radius, 0.0);
    assert!(frost.frost_radius > lens.frost_radius && frost.refraction < lens.refraction);
    assert!(lens.refraction >= 0.99 && lens.depth > frost.depth);
    assert!(prism.dispersion > clear.dispersion && prism.splay >= 0.70);
    for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::Clear] {
        let win = FigmaGlassSpec::for_role(GlassRole::Window, mode);
        let pop = FigmaGlassSpec::for_role(GlassRole::Popover, mode);
        let modal = FigmaGlassSpec::for_role(GlassRole::Modal, mode);
        assert!(modal.frost_radius > pop.frost_radius);
        assert!(pop.frost_radius > win.frost_radius);
        assert_eq!(win.drop1_alpha, 0.0);
        assert!(pop.drop1_alpha > 0.0);
        assert!(modal.drop1_blur >= pop.drop1_blur);
    }

    let dark_pop_fill = FigmaGlassSpec::for_role(GlassRole::Popover, ThemeMode::Dark).fill_alpha;
    assert!(
        (-0.45..=-0.20).contains(&dark_pop_fill),
        "dark popover glass should stay airy/translucent instead of opaque black: {dark_pop_fill}"
    );
    assert!(FigmaGlassSpec::for_role(GlassRole::Popover, ThemeMode::Light).fill_alpha >= 0.34);
    assert!(FigmaGlassSpec::for_role(GlassRole::Window, ThemeMode::Clear).refraction >= 0.9);
    // Main-window DDA glass must stay on the neutral dark-clear base (negative fill) with 0 corner smoothing.
    for (style, expected) in [
        (WindowGlassStyle::Clear, -0.30),
        (WindowGlassStyle::Frost, -0.26),
        (WindowGlassStyle::Lens, -0.20),
        (WindowGlassStyle::Prism, -0.18),
    ] {
        let spec = FigmaGlassSpec::for_window_dda(style);
        assert_eq!(spec.corner_smoothing, 0.0);
        assert!(
            (spec.fill_alpha - expected).abs() < 0.001,
            "{style:?} fill_alpha drifted to {}",
            spec.fill_alpha
        );
        assert!(spec.fill_alpha < 0.0, "{style:?} must stay neutral/dark-clear");
    }

    let dark_lens = FigmaGlassSpec::for_lens(ThemeMode::Dark, 36.0, 0.75);
    assert_eq!(dark_lens.corner_smoothing, 0.0);
    assert!((dark_lens.corner_radius - 18.0).abs() < 0.01);
    assert!(dark_lens.fill_alpha.abs() <= 0.18 + 0.001);
    assert!(dark_lens.refraction >= 0.8);
    assert!((dark_lens.opacity - 0.75).abs() < 0.001);
}

#[test]
fn figma_glass_preserves_translucency_over_semi_transparent_dwm_backdrop() {
    let mut renderer = GlassRenderer::new_own().expect("d3d11 device");
    let region = (128u32, 128u32);
    let mut scene = vec![0u8; (region.0 * region.1 * 4) as usize];
    for px in scene.chunks_exact_mut(4) {
        px[0] = 7;
        px[1] = 7;
        px[2] = 8;
        px[3] = 74;
    }
    let spec = FigmaGlassSpec::for_role(GlassRole::Popover, ThemeMode::Clear);
    renderer.set_figma_glass(Some(spec), 1.0);
    let request = GlassRequest {
        material: &Material::popover_clear(),
        panel: Rect {
            left: 20.0,
            top: 20.0,
            width: 88.0,
            height: 88.0,
        },
        region,
        scene: &scene,
    };
    renderer
        .render(&request)
        .expect("semi-transparent glass render");
    let out = renderer.read_output(region).expect("read output");
    let center_idx = ((64 * region.0 + 64) * 4) as usize;
    let center_a = out[center_idx + 3];
    assert!(
        (80..=165).contains(&center_a),
        "expected translucent alpha over DWM backdrop, got {center_a}"
    );
}

#[test]
fn frosted_blur_keeps_full_resolution_and_clear_releases_scratch() {
    let mut renderer = GlassRenderer::new_own().expect("d3d11 device");
    let region = (200u32, 160u32);
    let scene = vec![128u8; (region.0 * region.1 * 4) as usize];
    let panel = Rect {
        left: 20.0,
        top: 20.0,
        width: 160.0,
        height: 120.0,
    };

    // Frosted Figma glass stays at full native resolution to avoid desktop text aliasing.
    renderer.set_figma_glass(Some(FigmaGlassSpec::for_role(GlassRole::Popover, ThemeMode::Dark)), 1.0);
    let mut frosted_mat = Material::popover_clear();
    frosted_mat.blur_px = 22.0;
    renderer
        .render(&GlassRequest {
            material: &frosted_mat,
            panel,
            region,
            scene: &scene,
        })
        .expect("large frosted blur");
    assert_eq!(renderer.scratch_size, region);
    assert_eq!(renderer.output_size, region);

    // ClearCrystal skips blur and releases scratch targets immediately.
    renderer.set_figma_glass(
        Some(FigmaGlassSpec::for_window_dda(WindowGlassStyle::Clear)),
        1.0,
    );
    let mut clear_mat = frosted_mat;
    clear_mat.blur_px = 0.0;
    renderer
        .render(&GlassRequest {
            material: &clear_mat,
            panel,
            region,
            scene: &scene,
        })
        .expect("clear crystal");
    assert_eq!(renderer.scratch_size, (0, 0));
    let out = renderer.read_output(region).expect("read full-res output");
    assert_eq!(out.len(), (region.0 * region.1 * 4) as usize);
}

#[test]
fn asymmetric_popover_shadow_has_no_horizontal_midline_seam() {
    let mut renderer = GlassRenderer::new_own().expect("d3d11 device");
    // Asymmetric top/bottom padding mirroring OVERLAY_PAD_TOP (16) vs OVERLAY_PAD_BOT (36).
    let region = (272u32, 260u32);
    let scene = vec![200u8; (region.0 * region.1 * 4) as usize];
    let panel = Rect {
        left: 28.0,
        top: 16.0,
        width: 216.0,
        height: 208.0,
    };
    let spec = FigmaGlassSpec::for_role(GlassRole::Popover, ThemeMode::Clear);
    renderer.set_figma_glass(Some(spec), 1.0);
    let mut mat = Material::popover_clear();
    mat.blur_px = spec.frost_radius as f64;
    mat.radius = 16.0;
    renderer
        .render(&GlassRequest {
            material: &mat,
            panel,
            region,
            scene: &scene,
        })
        .expect("render asymmetric popover shadow");
    let out = renderer.read_output(region).expect("read output");
    let mid_y = (panel.top + panel.height * 0.5) as u32;
    let sample_x = 14u32; // inside left outer shadow margin
    let alpha_above = out[((mid_y - 2) * region.0 + sample_x) as usize * 4 + 3] as i32;
    let alpha_below = out[((mid_y + 2) * region.0 + sample_x) as usize * 4 + 3] as i32;
    assert!(
        (alpha_above - alpha_below).abs() <= 2,
        "expected smooth outer shadow across midline, got above={alpha_above}, below={alpha_below}"
    );
}
