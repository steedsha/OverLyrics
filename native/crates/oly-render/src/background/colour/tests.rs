use super::*;


    /// A flat 32x32 sample of one colour, as `CoverSample`.
    fn flat_sample(rgb: [u8; 3]) -> [u8; SAMPLE_SIZE * SAMPLE_SIZE * 4] {
        let mut out = [0u8; SAMPLE_SIZE * SAMPLE_SIZE * 4];
        for px in out.chunks_exact_mut(4) {
            px[0] = rgb[0];
            px[1] = rgb[1];
            px[2] = rgb[2];
            px[3] = 255;
        }
        out
    }

    fn flat_scene(rgb: [u8; 3]) -> Vec<u8> {
        let mut out = vec![0u8; SIZE * SIZE * 4];
        for px in out.chunks_exact_mut(4) {
            px[0] = rgb[0];
            px[1] = rgb[1];
            px[2] = rgb[2];
            px[3] = 255;
        }
        out
    }

    #[test]
    fn hue_conversion_round_trips_primaries() {
        for (rgb, expect) in [
            ([1.0, 0.0, 0.0], 0.0),
            ([0.0, 1.0, 0.0], 1.0 / 3.0),
            ([0.0, 0.0, 1.0], 2.0 / 3.0),
        ] {
            let hsv = rgb_to_hsv(rgb[0], rgb[1], rgb[2]);
            assert!((hsv[0] - expect).abs() < 1e-12, "{rgb:?} → {hsv:?}");
            assert!((hsv[1] - 1.0).abs() < 1e-12);
            assert!((hsv[2] - 1.0).abs() < 1e-12);
            let back = hsv_to_rgb(hsv[0], hsv[1], hsv[2]);
            for k in 0..3 {
                assert!((back[k] - rgb[k]).abs() < 1e-12);
            }
        }
    }

    #[test]
    fn a_grey_cover_has_no_hue() {
        let hsv = rgb_to_hsv(0.35, 0.35, 0.35);
        assert_eq!(hsv, [0.0, 0.0, 0.35]);
    }

    #[test]
    fn the_gain_is_clamped_to_the_documented_range() {
        // Near-black cover: the exposure target would need a huge multiplier.
        let sample = flat_sample([1, 1, 1]);
        let mut scene = flat_scene([1, 1, 1]);
        let mut params = ColourParams::for_inner(800);
        let gain = colour_artwork(&mut scene, CoverSample::new(&sample), &mut params);
        assert!((0.35..=2.40).contains(&gain), "gain {gain} out of range");
        assert_eq!(gain, params.gain);
    }

    #[test]
    fn a_bright_cover_never_exceeds_the_exposure_target() {
        let sample = flat_sample([220, 210, 170]);
        let mut scene = flat_scene([220, 210, 170]);
        let mut params = ColourParams::for_inner(800);
        let gain = colour_artwork(&mut scene, CoverSample::new(&sample), &mut params);
        assert!(gain <= 2.40);
        // The policy keeps highlights from blowing out: the field stays under
        // 0.80 after the gain multiply.
        let field = scene[0] as f64 / 255.0 * gain;
        assert!(field <= 0.80 + 1e-9, "field {field}");
    }

    #[test]
    fn the_light_branch_lifts_the_top_left_most() {
        let sample = flat_sample([60, 60, 60]);
        let mut scene = flat_scene([60, 60, 60]);
        let mut params = ColourParams::for_inner(800);
        params.light = 0.5;
        params.auto = false;
        colour_artwork(&mut scene, CoverSample::new(&sample), &mut params);
        let top_left = scene[0] as i32;
        let bottom_right = scene[(SIZE * SIZE - 1) * 4] as i32;
        assert!(
            top_left > bottom_right + 20,
            "top-left {top_left} should be much lighter than bottom-right {bottom_right}"
        );
    }

    #[test]
    fn alpha_is_forced_opaque() {
        let sample = flat_sample([90, 40, 20]);
        let mut scene = flat_scene([90, 40, 20]);
        for px in scene.chunks_exact_mut(4) {
            px[3] = 0;
        }
        let mut params = ColourParams::for_inner(400);
        colour_artwork(&mut scene, CoverSample::new(&sample), &mut params);
        assert!(scene.chunks_exact(4).all(|px| px[3] == 255));
    }

    #[test]
    fn a_warm_cream_cover_stays_clean_charcoal_with_depth() {
        // Warm ivory/cream backdrop (like Rumours / As It Was) should darken into
        // clean low-chroma charcoal with Chiaroscuro depth, never saturated olive mud.
        let sample = flat_sample([238, 232, 212]);
        let mut scene = flat_scene([238, 232, 212]);
        let mut params = ColourParams::for_inner(800);
        colour_artwork(&mut scene, CoverSample::new(&sample), &mut params);

        let mut c_sum = 0.0;
        let mut l_min = 1.0f64;
        let mut l_max = 0.0f64;
        for px in scene.chunks_exact(4) {
            let lab = linear_to_oklab(
                srgb_to_linear(px[0] as f64 / 255.0),
                srgb_to_linear(px[1] as f64 / 255.0),
                srgb_to_linear(px[2] as f64 / 255.0),
            );
            c_sum += (lab[1] * lab[1] + lab[2] * lab[2]).sqrt();
            l_min = l_min.min(lab[0]);
            l_max = l_max.max(lab[0]);
        }
        let mean_c = c_sum / (SIZE * SIZE) as f64;
        assert!(
            mean_c < 0.028,
            "warm cream backdrop turned overly chromatic/olive: mean_c={mean_c:.4}"
        );
        assert!(
            l_max - l_min > 0.10,
            "warm cream backdrop lost velvet depth: spread={:.4}",
            l_max - l_min
        );
    }

    #[test]
    fn cool_off_white_paper_does_not_inflate_into_teal() {
        // Slightly cool-tinted white paper (e.g. cyan-white scan) must stay calm
        // charcoal instead of getting inflated to C > 0.03 teal by cmin/bright_comp.
        let sample = flat_sample([238, 248, 249]);
        let mut scene = flat_scene([238, 248, 249]);
        let mut params = ColourParams::for_inner(800);
        colour_artwork(&mut scene, CoverSample::new(&sample), &mut params);

        let mut c_sum = 0.0;
        let mut l_min = 1.0f64;
        let mut l_max = 0.0f64;
        for px in scene.chunks_exact(4) {
            let lab = linear_to_oklab(
                srgb_to_linear(px[0] as f64 / 255.0),
                srgb_to_linear(px[1] as f64 / 255.0),
                srgb_to_linear(px[2] as f64 / 255.0),
            );
            c_sum += (lab[1] * lab[1] + lab[2] * lab[2]).sqrt();
            l_min = l_min.min(lab[0]);
            l_max = l_max.max(lab[0]);
        }
        let mean_c = c_sum / (SIZE * SIZE) as f64;
        assert!(
            mean_c < 0.015,
            "cool off-white inflated into chromatic teal: mean_c={mean_c:.4}"
        );
        assert!(
            (0.30..=0.45).contains(&l_min) && l_max - l_min > 0.10,
            "cool off-white should sit in lifted Morandi velvet band with smooth depth: l_min={l_min:.3}, spread={:.3}",
            l_max - l_min
        );
    }

    #[test]
    fn wide_white_border_follows_inner_dark_and_fire_content() {
        // Simulate a white-matted cover like Heroes & Villains: wide pure white border,
        // deep black interior, and a vivid orange fire accent inside.
        let mut sample = flat_sample([250, 250, 250]);
        for y in 6..26 {
            for x in 6..26 {
                let i = (y * SAMPLE_SIZE + x) * 4;
                if (12..18).contains(&x) && (10..20).contains(&y) {
                    sample[i] = 245;
                    sample[i + 1] = 125;
                    sample[i + 2] = 20;
                } else {
                    sample[i] = 12;
                    sample[i + 1] = 12;
                    sample[i + 2] = 14;
                }
            }
        }
        let mut scene = flat_scene([160, 160, 160]);
        let mut params = ColourParams::for_inner(800);
        colour_artwork(&mut scene, CoverSample::new(&sample), &mut params);

        let mut l_min = 1.0f64;
        let mut c_max = 0.0f64;
        for px in scene.chunks_exact(4) {
            let lab = linear_to_oklab(
                srgb_to_linear(px[0] as f64 / 255.0),
                srgb_to_linear(px[1] as f64 / 255.0),
                srgb_to_linear(px[2] as f64 / 255.0),
            );
            l_min = l_min.min(lab[0]);
            c_max = c_max.max((lab[1] * lab[1] + lab[2] * lab[2]).sqrt());
        }
        assert!(
            l_min < 0.20,
            "white-bordered dark cover stayed washed out: l_min={l_min:.3}"
        );
        assert!(
            c_max > 0.055,
            "white-bordered cover lost inner fire chroma: c_max={c_max:.4}"
        );
    }

    #[test]
    fn tiny_colored_mark_on_white_paper_does_not_hijack_whole_canvas() {
        // 96% warm cream paper + 4% dark burgundy figures (like Mumford & Sons Delta).
        let mut sample = flat_sample([242, 238, 224]);
        for y in 13..19 {
            for x in 13..19 {
                let i = (y * SAMPLE_SIZE + x) * 4;
                sample[i] = 115;
                sample[i + 1] = 28;
                sample[i + 2] = 52;
            }
        }
        let mut scene = flat_scene([242, 238, 224]);
        let mut params = ColourParams::for_inner(800);
        colour_artwork(&mut scene, CoverSample::new(&sample), &mut params);

        let mut c_sum = 0.0;
        for px in scene.chunks_exact(4) {
            let lab = linear_to_oklab(
                srgb_to_linear(px[0] as f64 / 255.0),
                srgb_to_linear(px[1] as f64 / 255.0),
                srgb_to_linear(px[2] as f64 / 255.0),
            );
            c_sum += (lab[1] * lab[1] + lab[2] * lab[2]).sqrt();
        }
        let mean_c = c_sum / (SIZE * SIZE) as f64;
        assert!(
            mean_c < 0.025,
            "tiny 3-4% burgundy mark hijacked whole paper canvas: mean_c={mean_c:.4}"
        );
    }

    #[test]
    fn white_portrait_with_dark_brown_hair_and_yellow_title_stays_clean() {
        // Simulates a studio white-backdrop portrait with dark brown hair, warm skin,
        // and a bright yellow title (e.g. Gracie Abrams - The Secret of Us): must stay
        // clean airy warm-taupe velvet instead of murky olive/brown mud.
        let mut sample = flat_sample([248, 248, 246]);
        for y in 8..32 {
            for x in 4..28 {
                let i = (y * SAMPLE_SIZE + x) * 4;
                if y < 12 && (6..26).contains(&x) {
                    // Bright yellow lettering across upper portrait.
                    sample[i] = 242;
                    sample[i + 1] = 220;
                    sample[i + 2] = 98;
                } else if (10..22).contains(&x) && y >= 14 {
                    // Warm portrait skin.
                    sample[i] = 198;
                    sample[i + 1] = 152;
                    sample[i + 2] = 124;
                } else {
                    // Deep warm-brown hair.
                    sample[i] = 48;
                    sample[i + 1] = 34;
                    sample[i + 2] = 24;
                }
            }
        }
        let mut scene = flat_scene([145, 118, 92]);
        let mut params = ColourParams::for_inner(800);
        colour_artwork(&mut scene, CoverSample::new(&sample), &mut params);

        let mut c_sum = 0.0;
        let mut l_sum = 0.0;
        for px in scene.chunks_exact(4) {
            let lab = linear_to_oklab(
                srgb_to_linear(px[0] as f64 / 255.0),
                srgb_to_linear(px[1] as f64 / 255.0),
                srgb_to_linear(px[2] as f64 / 255.0),
            );
            l_sum += lab[0];
            c_sum += (lab[1] * lab[1] + lab[2] * lab[2]).sqrt();
        }
        let n = (SIZE * SIZE) as f64;
        let mean_c = c_sum / n;
        let mean_l = l_sum / n;
        assert!(
            mean_c < 0.026,
            "white portrait with brown hair + yellow title turned muddy: mean_c={mean_c:.4}"
        );
        assert!(
            mean_l > 0.40,
            "white portrait backdrop got overly dark/muddy: mean_l={mean_l:.3}"
        );
    }
