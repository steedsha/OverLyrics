    use super::*;
    use super::color::srgb_luma_of_linear;

    fn make_img(w: u32, h: u32, mut f: impl FnMut(u32, u32) -> [u8; 4]) -> RgbaImage {
        let mut pixels = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let off = ((y * w + x) * 4) as usize;
                pixels[off..off + 4].copy_from_slice(&f(x, y));
            }
        }
        RgbaImage::new(w, h, pixels)
    }

    #[test]
    fn sticker_row_repaired_to_sky_and_low_clutter() {
        let img = make_img(128, 128, |x, y| {
            let in_badge = (105..=124).contains(&x) && (4..=15).contains(&y);
            if in_badge {
                if ((x / 2) + (y / 2)) % 2 == 0 {
                    [12, 12, 12, 255]
                } else {
                    [248, 248, 248, 255]
                }
            } else {
                [150, 180, 200, 255]
            }
        });
        let ext = analyze_extension(&img);
        for row in 2..8 {
            let c = ext.field[row * EXT_FIELD_W];
            assert!(c[2] > c[1] && c[1] > c[0], "row {row} not sky blue: {c:?}");
            assert!(
                ext.seam_lut[row][0] > 0.5,
                "badge row sticker_mask not set: {}",
                ext.seam_lut[row][0]
            );
            assert!(
                ext.seam_lut[row][1] < 0.04,
                "badge row feather too wide: {}",
                ext.seam_lut[row][1]
            );
        }
        // Bright chromatic sky stays 100% seamless & luminous (zero darkening curtain!).
        assert!(
            ext.metrics.right_luma_srgb > 0.62,
            "bright sky should stay luminous without artificial darkening wall: {}",
            ext.metrics.right_luma_srgb
        );
        let far_sky = ext.field[4 * EXT_FIELD_W + 48];
        assert!(far_sky[2] > far_sky[1] && far_sky[1] > far_sky[0], "sky hue lost: {far_sky:?}");
    }

    #[test]
    fn solid_neon_brat_green_is_pixel_exact_seamless_without_darkening_wall() {
        let img = make_img(128, 128, |x, y| {
            // Centered blurred black text ("brat") on pure #8ACE00 neon lime green.
            if (40..88).contains(&x) && (52..76).contains(&y) {
                [12, 18, 4, 255]
            } else {
                [138, 206, 0, 255]
            }
        });
        let ext = analyze_extension(&img);
        let target_srgb = [138.0 / 255.0, 206.0 / 255.0, 0.0];
        for row in [4, 32, 60] {
            for u in [0, 16, 48, 63] {
                let c = linear_to_srgb_rgb([
                    ext.field[row * EXT_FIELD_W + u][0],
                    ext.field[row * EXT_FIELD_W + u][1],
                    ext.field[row * EXT_FIELD_W + u][2],
                ]);
                assert!(
                    rgb_dist(c, target_srgb) < 0.02,
                    "solid brat green darkened or shifted at row={row} u={u}: got={c:?} expected={target_srgb:?}"
                );
            }
        }
        assert!(ext.metrics.right_luma_srgb > 0.66);
        assert!(ext.metrics.drift_allowance < 0.05);
    }

    #[test]
    fn underwater_gradient_and_grain_preserved() {
        let mut seed = 0x1234_5678u32;
        let img = make_img(128, 128, |_x, y| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let n = ((seed >> 24) as i32 - 128) / 14;
            let t = y as f32 / 127.0;
            let r = (18.0 + 110.0 * t) as i32 + n;
            let g = (42.0 + 118.0 * t) as i32 + n;
            let b = (92.0 + 98.0 * t) as i32 + n;
            [
                r.clamp(0, 255) as u8,
                g.clamp(0, 255) as u8,
                b.clamp(0, 255) as u8,
                255,
            ]
        });
        let ext = analyze_extension(&img);
        let top_luma = ext.field[4 * EXT_FIELD_W + 40][2];
        let bot_luma = ext.field[58 * EXT_FIELD_W + 40][2];
        assert!(
            bot_luma > top_luma * 2.5,
            "vertical gradient lost: top={top_luma} bot={bot_luma}"
        );
        assert!(
            ext.metrics.grain_strength > 0.25,
            "grain not detected: {}",
            ext.metrics.grain_strength
        );
    }

    #[test]
    fn dark_top_light_bottom_stratification_preserved() {
        let img = make_img(128, 128, |_x, y| {
            if y < 83 {
                [14, 34, 68, 255]
            } else {
                [135, 130, 118, 255]
            }
        });
        let ext = analyze_extension(&img);
        let top = ext.field[10 * EXT_FIELD_W + 48];
        let bot = ext.field[56 * EXT_FIELD_W + 48];
        assert!(top[2] > top[0] * 2.0, "top lost blue hue: {top:?}");
        assert!(
            bot[0] > top[0] * 4.0,
            "bottom lost warm lift: bot={bot:?} top={top:?}"
        );
    }

    #[test]
    fn night_sky_zero_upward_bleed_with_cluttered_lower_edge() {
        let img = make_img(128, 128, |x, y| {
            if y < 51 {
                [3, 3, 4, 255]
            } else if x > 92 {
                match (x + y) % 3 {
                    0 => [235, 230, 225, 255],
                    1 => [180, 65, 55, 255],
                    _ => [45, 20, 18, 255],
                }
            } else {
                [215, 110, 145, 255]
            }
        });
        let ext = analyze_extension(&img);
        for row in 0..22 {
            for u in [0, 20, 45, 63] {
                let c = ext.field[row * EXT_FIELD_W + u];
                assert!(
                    c[0] < 0.03 && c[1] < 0.03 && c[2] < 0.03,
                    "upward bleed into black sky at row={row} u={u}: {c:?}"
                );
            }
        }
        // Seam LUT stays row-invariant (zero jagged per-row black-hole chewing) while
        // widening the smooth macro cinema feather & DoF cleanly.
        let fw_top = ext.seam_lut[10][1];
        let fw_bot = ext.seam_lut[44][1];
        assert!(
            (fw_top - fw_bot).abs() < 0.002 && fw_bot >= 0.095,
            "seam feather should be row-invariant and smooth: top={fw_top} bot={fw_bot}"
        );
        assert!(
            ext.seam_lut[44][0] < 0.01,
            "foreground glove must not be tagged as a corner sticker: {}",
            ext.seam_lut[44][0]
        );
    }

    #[test]
    fn pure_white_studio_uses_curated_morandi_gallery_atmosphere() {
        let img = make_img(128, 128, |x, y| {
            let dx = x as f32 - 64.0;
            let dy = y as f32 - 72.0;
            if dx * dx + dy * dy < 32.0 * 32.0 {
                [145, 72, 58, 255]
            } else {
                [246, 245, 243, 255]
            }
        });
        let ext = analyze_extension(&img);
        for row in 0..EXT_FIELD_H {
            let c = ext.field[row * EXT_FIELD_W + 50];
            let s = linear_to_srgb_rgb([c[0], c[1], c[2]]);
            let l = rgb_luma(s);
            let chroma = s[0].max(s[1]).max(s[2]) - s[0].min(s[1]).min(s[2]);
            assert!(
                (0.24..=0.42).contains(&l) && chroma <= 0.08,
                "white studio right wing should land in deep reference Morandi band at row {row}: luma={l} chroma={chroma} srgb={s:?}"
            );
        }
        assert!(ext.metrics.white_paper_conf > 0.85);
        assert!(ext.metrics.portrait_white_paper_conf > 0.85);
        assert!((0.22..=0.36).contains(&ext.metrics.right_luma_srgb));
        assert!(ext.metrics.portrait_top_right_luma_srgb > 0.88);
        assert!(ext.metrics.grain_strength < 0.08);
    }

    #[test]
    fn canopy_sky_gaps_do_not_false_trigger_sticker_notch() {
        // Simulates Don't Delete the Kisses: dark green tree foliage with bright sunlit sky
        // gaps along the upper-right edge — must NOT false-trigger corner sticker repair.
        let mut seed = 0x9988_7766u32;
        let img = make_img(128, 128, |x, y| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let n = (seed >> 24) as u8;
            if y < 28 && x > 86 {
                if n > 190 {
                    [235, 242, 250, 255]
                } else {
                    [18, 28, 16, 255]
                }
            } else {
                [22 + (n % 24), 28 + (n % 28), 18 + (n % 16), 255]
            }
        });
        let ext = analyze_extension(&img);
        let fw_min = ext.seam_lut.iter().map(|r| r[1]).fold(f32::MAX, f32::min);
        let fw_max = ext.seam_lut.iter().map(|r| r[1]).fold(0.0f32, f32::max);
        assert!(
            fw_max - fw_min < 0.015,
            "tree canopy sky gaps caused discontinuous seam notch: min={fw_min} max={fw_max}"
        );
    }

    #[test]
    fn pure_black_with_center_cyan_glow_stays_jet_black() {
        let img = make_img(128, 128, |x, y| {
            let dx = x as f32 - 60.0;
            let dy = y as f32 - 64.0;
            if dx * dx + dy * dy < 28.0 * 28.0 {
                [60, 235, 225, 255]
            } else {
                [0, 0, 0, 255]
            }
        });
        let ext = analyze_extension(&img);
        for px in &ext.field {
            assert!(
                px[0] < 0.015 && px[1] < 0.015 && px[2] < 0.015,
                "cyan leaked into black: {px:?}"
            );
        }
        assert!(ext.metrics.drift_allowance < 0.05);
        assert!(ext.metrics.right_luma_srgb < 0.05);
    }

    #[test]
    fn polaroid_border_inset_vs_continuous_white_studio() {
        let framed = make_img(128, 128, |x, y| {
            if x < 5 || x >= 123 || y < 5 || y >= 123 {
                [250, 250, 250, 255]
            } else {
                [20, 36, 72, 255]
            }
        });
        let ext_framed = analyze_extension(&framed);
        assert!(
            ext_framed.metrics.edge_inset_x >= 0.038,
            "Polaroid frame missed: {}",
            ext_framed.metrics.edge_inset_x
        );
        assert!(
            ext_framed.metrics.right_luma_srgb < 0.35,
            "white frame bled into navy backdrop: {}",
            ext_framed.metrics.right_luma_srgb
        );

        let studio = make_img(128, 128, |x, y| {
            let dx = x as f32 - 64.0;
            let dy = y as f32 - 64.0;
            if dx * dx + dy * dy < 30.0 * 30.0 {
                [90, 60, 45, 255]
            } else {
                [248, 248, 248, 255]
            }
        });
        let ext_studio = analyze_extension(&studio);
        assert!(
            ext_studio.metrics.edge_inset_x <= 0.02,
            "false frame inset on white studio: {}",
            ext_studio.metrics.edge_inset_x
        );
    }

    #[test]
    fn extreme_split_polarity_preserves_top_black_and_bottom_white_seam() {
        let img = make_img(128, 128, |_x, y| {
            if y < 64 {
                [5, 5, 5, 255]
            } else {
                [245, 245, 245, 255]
            }
        });
        let ext = analyze_extension(&img);
        let seam_top = ext.field[8 * EXT_FIELD_W][0].powf(1.0 / 2.2);
        let seam_bot = ext.field[56 * EXT_FIELD_W][0].powf(1.0 / 2.2);
        assert!(
            seam_top < 0.12 && seam_bot > 0.85,
            "u=0 seam altered: top={seam_top} bot={seam_bot}"
        );
    }

    #[test]
    fn cut_x_interior_column_matches_exact_visible_pixels() {
        let img = make_img(128, 128, |x, _y| {
            if x < 109 {
                [25, 70, 180, 255]
            } else {
                [220, 30, 30, 255]
            }
        });
        let grid = ExtensionWorkingGrid::from_rgba(&img);
        let ext = analyze_extension_from_grid(&grid, quantize_cut_x(0.80));
        let seam = ext.field[32 * EXT_FIELD_W];
        assert!(
            seam[2] > seam[0] * 3.0,
            "cut_x=0.80 sampled offscreen red instead of blue: {seam:?}"
        );
        let cut_1272 = compute_visible_cut_x(1272.0, 843.0, 1000.0, 1000.0, 0.52);
        assert!(
            cut_1272 > 0.82 && cut_1272 < 0.96,
            "unexpected 1272x843 cut_x: {cut_1272}"
        );
        let cut_1080 = compute_visible_cut_x(1920.0, 1080.0, 1000.0, 1000.0, 0.52);
        assert!(
            quantize_cut_x(cut_1080) >= 0.999,
            "16:9 + 1:1 should snap to 1.0: {cut_1080}"
        );
    }

    #[test]
    fn degenerate_tiny_and_transparent_covers_do_not_panic_or_nan() {
        for img in [
            RgbaImage::new(1, 1, vec![0, 0, 0, 0]),
            RgbaImage::new(16, 1, vec![200u8; 16 * 4]),
            RgbaImage::new(1, 16, vec![128u8; 16 * 4]),
        ] {
            let ext = analyze_extension(&img);
            assert_eq!(ext.field.len(), EXT_FIELD_W * EXT_FIELD_H);
            assert!(ext.field.iter().all(|p| p.iter().all(|v| v.is_finite())));
            assert!(ext.seam_lut.iter().all(|p| p.iter().all(|v| v.is_finite())));
            assert!(ext.metrics.right_luma_srgb.is_finite());
        }
    }

    #[test]
    fn smooth_foreground_stripes_at_right_edge_do_not_barcode() {
        let img = make_img(128, 128, |x, y| {
            if y < 52 {
                [3, 3, 4, 255]
            } else if x < 24 {
                [18, 14, 16, 255]
            } else if y < 64 {
                [115, 32, 30, 255]
            } else if y < 78 {
                [205, 210, 218, 255]
            } else if y < 94 {
                [238, 232, 224, 255]
            } else if y < 108 {
                [175, 88, 38, 255]
            } else {
                [12, 10, 12, 255]
            }
        });
        let ext = analyze_extension(&img);
        for row in 0..22 {
            let c = ext.field[row * EXT_FIELD_W + 48];
            assert!(
                c[0] < 0.03 && c[1] < 0.03 && c[2] < 0.03,
                "sky polluted at row {row}: {c:?}"
            );
        }
        let mut max_lower_srgb = 0.0f32;
        for row in 28..58 {
            let l = srgb_luma_of_linear([
                ext.field[row * EXT_FIELD_W + 48][0],
                ext.field[row * EXT_FIELD_W + 48][1],
                ext.field[row * EXT_FIELD_W + 48][2],
            ]);
            max_lower_srgb = max_lower_srgb.max(l);
        }
        assert!(
            max_lower_srgb < 0.45,
            "smooth white glove/silver trim barcoded across far-right lyrics zone: max_lower_srgb={max_lower_srgb}"
        );
    }

    #[test]
    fn uniform_white_studio_with_hair_and_text_at_edge_uses_morandi_gallery() {
        let img = make_img(128, 128, |x, y| {
            if x >= 88 && (28..42).contains(&y) {
                [235, 205, 55, 255]
            } else if x >= 92 && (42..112).contains(&y) {
                [72, 48, 36, 255]
            } else {
                [247, 246, 244, 255]
            }
        });
        let ext = analyze_extension(&img);
        assert!(ext.metrics.white_paper_conf > 0.65);
        for row in 10..56 {
            let c = ext.field[row * EXT_FIELD_W + 48];
            let l = srgb_luma_of_linear([c[0], c[1], c[2]]);
            assert!(
                (0.20..=0.40).contains(&l),
                "white studio right field outside deep Morandi band at row {row}: luma={l} rgb={c:?}"
            );
            assert!(
                ext.seam_lut[row][1] >= 0.085,
                "white studio feather too abrupt at row {row}: {}",
                ext.seam_lut[row][1]
            );
        }
        assert!((0.22..=0.38).contains(&ext.metrics.right_luma_srgb));
    }

    #[test]
    fn cropped_glove_keeps_u0_dark_and_row_invariant_seam() {
        // 1. Cropped white glove on pure black night sky: u=0 must NOT extrude white smoke,
        //    and seam_lut stays row-invariant (zero jagged bite across glove/wheel).
        let glove = make_img(128, 128, |x, y| {
            if y < 52 || y >= 114 {
                [4, 4, 5, 255]
            } else if x > 92 {
                [230, 226, 222, 255]
            } else {
                [200, 100, 130, 255]
            }
        });
        let ext_g = analyze_extension(&glove);
        let u0_glove = srgb_luma_of_linear([
            ext_g.field[40 * EXT_FIELD_W][0],
            ext_g.field[40 * EXT_FIELD_W][1],
            ext_g.field[40 * EXT_FIELD_W][2],
        ]);
        assert!(u0_glove < 0.12, "white glove extruded bright smoke at u=0: {u0_glove}");
        assert!(
            (ext_g.seam_lut[10][1] - ext_g.seam_lut[40][1]).abs() < 0.002,
            "seam feather jumped across glove rows: top={:?} mid={:?}",
            ext_g.seam_lut[10],
            ext_g.seam_lut[40]
        );
        assert!(ext_g.seam_lut[40][1] >= 0.095, "cinema feather too narrow: {:?}", ext_g.seam_lut[40]);

        // 2. Textured crimson desert (Kyoto archetype): vibrant red preserved at u=0, wider lens DoF.
        let mut seed = 0x55aa_1234u32;
        let desert = make_img(128, 128, |_x, y| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let n = ((seed >> 24) as i32 - 128) / 3;
            if y < 74 {
                [10, 26, 48, 255]
            } else {
                [(125 + n).clamp(15, 220) as u8, (28 + n / 3).clamp(5, 80) as u8, (32 + n / 3).clamp(5, 80) as u8, 255]
            }
        });
        let ext_d = analyze_extension(&desert);
        let u0_red = ext_d.field[50 * EXT_FIELD_W];
        assert!(u0_red[0] > u0_red[2] * 3.0, "crimson desert hue lost at u=0: {u0_red:?}");
        assert!(ext_d.seam_lut[50][1] >= 0.085, "textured desert feather too narrow: {:?}", ext_d.seam_lut[50]);
        assert!(ext_d.seam_lut[50][3] >= 0.25, "textured desert lens DoF too weak: {:?}", ext_d.seam_lut[50]);
    }

    #[test]
    fn asymmetric_car_left_seat_never_bleeds_to_far_right_and_wide_bump_dissolves() {
        // Reproduces Archetype 4 (Don't Start Now): giant bright blue moon in top-left
        // (lowering perimeter uniformity below 0.5), black night sky top-right,
        // maroon leather car seat on LEFT edge, broad silver trim + white glove
        // touching RIGHT edge, dark shadow at bottom.
        let img = make_img(128, 128, |x, y| {
            let dx = x as f32 - 14.0;
            let dy = y as f32 - 14.0;
            if dx * dx + dy * dy < 36.0 * 36.0 {
                [125, 173, 203, 255]
            } else if y < 54 {
                [6, 6, 7, 255]
            } else if y >= 114 {
                if x < 92 {
                    [210, 118, 150, 255]
                } else {
                    [18, 11, 12, 255]
                }
            } else if x < 38 {
                if y < 76 {
                    [64, 79, 82, 255]
                } else {
                    [104, 30, 22, 255]
                }
            } else if y < 78 {
                [132, 140, 148, 255]
            } else {
                [185, 182, 185, 255]
            }
        });
        let ext = analyze_extension(&img);
        for row in 0..22 {
            let c = ext.field[row * EXT_FIELD_W + 56];
            assert!(
                c[0] < 0.03 && c[1] < 0.03 && c[2] < 0.03,
                "night sky polluted at row {row}: {c:?}"
            );
        }
        for row in 28..56 {
            let far = linear_to_srgb_rgb([
                ext.field[row * EXT_FIELD_W + 63][0],
                ext.field[row * EXT_FIELD_W + 63][1],
                ext.field[row * EXT_FIELD_W + 63][2],
            ]);
            let mid = linear_to_srgb_rgb([
                ext.field[row * EXT_FIELD_W + 40][0],
                ext.field[row * EXT_FIELD_W + 40][1],
                ext.field[row * EXT_FIELD_W + 40][2],
            ]);
            assert!(
                rgb_luma(far) < 0.24,
                "wide silver/glove foreground barcoded to far right at row {row}: srgb={far:?}"
            );
            assert!(
                far[0] - far[1] < 0.06,
                "left-edge maroon car seat bled into far-right at row {row}: srgb={far:?}"
            );
            assert!(
                rgb_luma(far) <= rgb_luma(mid) + 0.02,
                "right-border rebound at row {row}: mid={mid:?} far={far:?}"
            );
        }
    }

    #[test]
    fn underwater_pale_pool_floor_preserved_despite_dark_bottom_left_foreground() {
        // Reproduces Archetype 2 (Ride): deep navy upper water, dark jeans in bottom-left,
        // dark shoe bump at y=68..76% on right, smooth pale underwater pool floor at bottom-right.
        let img = make_img(128, 128, |x, y| {
            let t = (y as f32 / 127.0).clamp(0.0, 1.0);
            if y < 86 {
                let r = (24.0 + 12.0 * t) as u8;
                let g = (54.0 + 18.0 * t) as u8;
                let b = (99.0 + 22.0 * t) as u8;
                [r, g, b, 255]
            } else if x < 42 {
                [10, 12, 48, 255]
            } else if y < 96 && x > 92 {
                [22, 38, 96, 255]
            } else {
                let ft = (y.saturating_sub(92) as f32 / 35.0).clamp(0.0, 1.0);
                let r = (82.0 + 36.0 * ft) as u8;
                let g = (100.0 + 30.0 * ft) as u8;
                let b = (138.0 + 24.0 * ft) as u8;
                [r, g, b, 255]
            }
        });
        let ext = analyze_extension(&img);
        let top_luma = srgb_luma_of_linear([
            ext.field[10 * EXT_FIELD_W + 52][0],
            ext.field[10 * EXT_FIELD_W + 52][1],
            ext.field[10 * EXT_FIELD_W + 52][2],
        ]);
        let floor_luma = srgb_luma_of_linear([
            ext.field[58 * EXT_FIELD_W + 52][0],
            ext.field[58 * EXT_FIELD_W + 52][1],
            ext.field[58 * EXT_FIELD_W + 52][2],
        ]);
        assert!(
            floor_luma > top_luma + 0.14 && floor_luma > 0.36,
            "pale pool floor collapsed into navy: top_luma={top_luma:.3} floor_luma={floor_luma:.3}"
        );
    }

    #[test]
    fn dim_cyan_bump_in_jet_black_void_dissolves_without_right_rebound() {
        // Reproduces Archetype 6 (Bobby) when a faint cyan halo reaches the right cut edge.
        let img = make_img(128, 128, |x, y| {
            if (42..64).contains(&y) && x > 24 {
                if x > 106 {
                    [4, 18, 21, 255]
                } else {
                    [50, 210, 205, 255]
                }
            } else {
                [0, 0, 0, 255]
            }
        });
        let ext = analyze_extension(&img);
        for row in 20..34 {
            let mid = ext.field[row * EXT_FIELD_W + 36];
            let far = ext.field[row * EXT_FIELD_W + 63];
            let far_srgb = linear_to_srgb_rgb([far[0], far[1], far[2]]);
            assert!(
                far_srgb[1] < 0.035 && far_srgb[2] < 0.035,
                "cyan haze persisted to far right at row {row}: srgb={far_srgb:?}"
            );
            assert!(
                far[2] <= mid[2] + 0.0005,
                "far-right cyan rebound at row {row}: mid={mid:?} far={far:?}"
            );
        }
    }
