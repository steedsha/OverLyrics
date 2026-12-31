use std::path::PathBuf;

use amll_lyrics_core::{
    AmllLine, AmllWord, FrameInput, LineAlign, LyricDoc, LyricLine, LyricStage, LyricStyle,
    MotionConfig, Word, position_at,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_MAPPED_SUBRESOURCE, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_STAGING,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWriteCreateFactory, IDWriteFactory,
};
use windows::core::HSTRING;

use super::layout_cache::{LayoutCache, word_rect_vertical_bounds};
use super::renderer::LyricSurfaceRenderer;
use super::shaders::{COMPOSITE_HLSL, KAWASE_HLSL, OutputAlphaMode, QUAD_HLSL, compile_hlsl};

fn make_line(text: &str, trans: &str, is_bg: bool, is_duet: bool) -> AmllLine {
    AmllLine {
        words: vec![AmllWord {
            start_time: 0,
            end_time: 2000,
            word: text.to_string(),
        }],
        translated_lyric: trans.to_string(),
        roman_lyric: String::new(),
        start_time: 0.0,
        end_time: 2000.0,
        is_bg,
        is_duet,
        src_index: 0,
        word_timed: true,
    }
}

#[test]
fn builtin_hlsl_shaders_compile() {
    let vs = compile_hlsl(KAWASE_HLSL, "vs_fullscreen", "vs_5_0").expect("vs_fullscreen");
    let down = compile_hlsl(KAWASE_HLSL, "ps_kawase_down", "ps_5_0").expect("ps_kawase_down");
    let up = compile_hlsl(KAWASE_HLSL, "ps_kawase_up", "ps_5_0").expect("ps_kawase_up");
    let comp = compile_hlsl(COMPOSITE_HLSL, "ps_composite", "ps_5_0").expect("ps_composite");
    let vs_q = compile_hlsl(QUAD_HLSL, "vs_quad", "vs_5_0").expect("vs_quad");
    let ps_q = compile_hlsl(QUAD_HLSL, "ps_quad", "ps_5_0").expect("ps_quad");
    assert!(
        !vs.is_empty()
            && !down.is_empty()
            && !up.is_empty()
            && !comp.is_empty()
            && !vs_q.is_empty()
            && !ps_q.is_empty()
    );
}

#[test]
fn directwrite_layout_cache_measures_wrap_translation_bg_and_reuses_layouts() {
    let dwrite: IDWriteFactory =
        unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }.expect("DWriteCreateFactory");
    let mut cache = LayoutCache::new(None, None);
    let style = LyricStyle::default();
    let lines = [
        make_line(
            "I was supposed to be sent away but they forgot to come and get me",
            "我本该被送走 但他们忘了来接我",
            false,
            false,
        ),
        make_line("I love you", "", false, false),
        make_line("I love you", "", true, false),
    ];

    let measure = |cache: &mut LayoutCache, s: &LyricStyle, vw: f32| -> Vec<f32> {
        cache.sync_style(&dwrite, s, vw);
        lines
            .iter()
            .enumerate()
            .map(|(i, l)| {
                cache
                    .ensure_amll_row(&dwrite, i, l, s, vw)
                    .expect("ensure_amll_row")
                    .total_height
            })
            .collect()
    };

    let wide = measure(&mut cache, &style, 1400.0);
    assert_eq!(wide.len(), 3);
    assert!(wide.iter().all(|&h| h > 10.0));
    assert!(wide[0] > wide[1]);
    assert!(wide[2] < wide[1]);
    let rebuilds_after_first = cache.rebuilds;
    assert_eq!(rebuilds_after_first, 3);

    let wide_again = measure(&mut cache, &style, 1400.0);
    assert_eq!(wide, wide_again);
    assert_eq!(cache.rebuilds, rebuilds_after_first);

    let narrow = measure(&mut cache, &style, 460.0);
    assert!(narrow[0] > wide[0]);
    assert!(cache.rebuilds > rebuilds_after_first);

    let mut no_trans = style.clone();
    no_trans.show_translation = false;
    let wide_no_trans = measure(&mut cache, &no_trans, 1400.0);
    assert!(wide_no_trans[0] < wide[0]);
}

#[test]
fn per_word_hit_test_and_mask_sweep_progress_across_words() {
    let dwrite: IDWriteFactory =
        unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }.expect("DWriteCreateFactory");
    let mut cache = LayoutCache::new(None, None);
    let style = LyricStyle::default();
    let line = AmllLine {
        words: vec![
            AmllWord { start_time: 1000, end_time: 1600, word: "I ".into() },
            AmllWord { start_time: 1600, end_time: 2400, word: "love ".into() },
            AmllWord { start_time: 2400, end_time: 3600, word: "fortnight".into() },
        ],
        translated_lyric: String::new(),
        roman_lyric: String::new(),
        start_time: 1000.0,
        end_time: 3600.0,
        is_bg: false,
        is_duet: false,
        src_index: 0,
        word_timed: true,
    };

    cache.sync_style(&dwrite, &style, 1120.0);
    let row = cache
        .ensure_amll_row(&dwrite, 0, &line, &style, 1120.0)
        .expect("ensure_amll_row");
    assert_eq!(row.word_geoms.len(), 3);
    assert!(row.word_geoms[0].rects[0].is_line_start);
    assert!(row.word_geoms[2].rects.last().unwrap().is_line_end);
    assert!(row.word_geoms[1].rects[0].left >= row.word_geoms[0].rects[0].width - 0.5);

    row.ensure_word_masks(0.62);
    let masks = row.word_masks.as_ref().expect("ensured");
    let grad_band = |wi: usize, offset: f32| -> (f32, f32) {
        let spec = masks.specs[wi];
        let pos = position_at(&masks.keyframes[wi], offset);
        let band_start_local =
            pos + spec.left_percent() / 100.0 * spec.total_aspect() * spec.total_width();
        let rect = row.word_geoms[wi].rects[0];
        let gs = rect.left - spec.padding + band_start_local;
        (gs, gs + spec.fade_width)
    };

    for (wi, geom) in row.word_geoms.iter().enumerate() {
        let (_, ge) = grad_band(wi, 0.0);
        assert!(ge <= geom.rects[0].left + 0.5);
    }

    let mid_offset = (2000.0 - 1000.0) / (3600.0 - 1000.0);
    let (gs1, ge1) = grad_band(1, mid_offset);
    let r1 = row.word_geoms[1].rects[0];
    assert!(gs1 < r1.left + r1.width && ge1 > r1.left);

    for (wi, geom) in row.word_geoms.iter().enumerate() {
        let (gs, _) = grad_band(wi, 1.0);
        let r = geom.rects[0];
        assert!(gs >= r.left + r.width - 0.5);
    }
}

#[test]
fn wrapped_visual_lines_have_non_overlapping_vertical_clips() {
    let Ok(mut renderer) = LyricSurfaceRenderer::new_own() else {
        return;
    };
    let style = LyricStyle::default();
    let line = AmllLine {
        words: [
            "Thought", " ", "of", " ", "calling", " ", "ya,", " ", "but", " ", "you", " ",
            "won't", " ", "pick", " ", "up",
        ]
        .iter()
        .enumerate()
        .map(|(i, w)| AmllWord {
            word: (*w).to_string(),
            start_time: 1000 + i as i64 * 120,
            end_time: 1000 + (i as i64 + 1) * 120,
        })
        .collect(),
        translated_lyric: String::new(),
        roman_lyric: String::new(),
        start_time: 1000.0,
        end_time: 3200.0,
        is_bg: false,
        is_duet: true,
        src_index: 0,
        word_timed: true,
    };
    renderer.layout_cache.sync_style(&renderer.dwrite_factory, &style, 700.0);
    let cached = renderer
        .layout_cache
        .ensure_amll_row(&renderer.dwrite_factory, 0, &line, &style, 700.0)
        .expect("layout wrapped duet line");

    let mut line0_bottom = f32::NEG_INFINITY;
    let mut line1_top = f32::INFINITY;
    let mut has_line0 = false;
    let mut has_line1 = false;
    for g in &cached.word_geoms {
        for r in &g.rects {
            if r.width <= 0.01 {
                continue;
            }
            let (ct, cb) = word_rect_vertical_bounds(r, 100.0, cached.font_size);
            if r.is_first_line {
                assert!(!r.is_last_line, "wrapped line should have at least 2 visual lines");
                has_line0 = true;
                line0_bottom = line0_bottom.max(cb);
            } else {
                assert!(r.is_last_line);
                has_line1 = true;
                line1_top = line1_top.min(ct);
            }
        }
    }
    assert!(has_line0 && has_line1, "expected 2 wrapped visual lines");
    assert!(
        line0_bottom <= line1_top + 0.01,
        "wrapped visual line clips must not overlap vertically: line0_bottom={line0_bottom}, line1_top={line1_top}"
    );
}

fn read_test_font(font_dir: &std::path::Path, filename: &str) -> Vec<u8> {
    let plain = font_dir.join(filename);
    if let Ok(bytes) = std::fs::read(&plain) {
        return bytes;
    }
    let br = font_dir.join(format!("{filename}.br"));
    if let Ok(raw) = std::fs::read(&br) {
        use std::io::Read;
        let mut dec = brotli_decompressor::Decompressor::new(raw.as_slice(), 64 * 1024);
        let mut out = Vec::with_capacity(raw.len() * 2);
        dec.read_to_end(&mut out).expect("decompress test font .br");
        return out;
    }
    let gz = font_dir.join(format!("{filename}.gz"));
    let raw = std::fs::read(&gz).unwrap_or_else(|e| {
        panic!("read {}, {}, or {}: {e}", plain.display(), br.display(), gz.display())
    });
    use std::io::Read;
    let mut dec = flate2::read::GzDecoder::new(raw.as_slice());
    let mut out = Vec::with_capacity(raw.len() * 2);
    dec.read_to_end(&mut out).expect("decompress test font .gz");
    out
}

#[test]
fn bundled_pretendard_and_yahei_fonts_resolve() {
    let Ok(base) = LyricSurfaceRenderer::new_own() else {
        return;
    };
    let font_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("assets")
        .join("fonts");
    let tmp_dir = std::env::temp_dir().join(format!(
        "amll-font-files-test-{}",
        std::process::id()
    ));
    let _ = std::fs::create_dir_all(&tmp_dir);
    let p_path = tmp_dir.join("Pretendard-Regular.otf");
    std::fs::write(&p_path, read_test_font(&font_dir, "Pretendard-Regular.otf"))
        .expect("write temp Pretendard-Regular.otf");

    let renderer = LyricSurfaceRenderer::from_device_with_font_files(
        base.device().clone(),
        base.context().clone(),
        &[p_path.clone()],
    )
    .expect("from_device_with_font_files");
    let collection = renderer
        .font_collection()
        .expect("file-mapped assets/fonts collection should load");
    for family in ["Pretendard", "微软雅黑"] {
        let mut idx = 0u32;
        let mut exists = windows::core::BOOL(0);
        unsafe {
            collection
                .FindFamilyName(&HSTRING::from(family), &mut idx, &mut exists)
                .expect("FindFamilyName");
        }
        assert!(
            exists.as_bool(),
            "expected bundled font family '{family}' to resolve in DirectWrite collection"
        );
    }
    drop(renderer);
    let _ = std::fs::remove_dir_all(&tmp_dir);
}

fn readback_present_rgba(renderer: &LyricSurfaceRenderer) -> Vec<u8> {
    let tex = renderer.present_texture_handle().expect("present texture");
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { tex.GetDesc(&mut desc) };
    let staging_desc = D3D11_TEXTURE2D_DESC {
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: 0,
        ..desc
    };
    let mut staging = None;
    unsafe {
        renderer
            .device()
            .CreateTexture2D(&staging_desc, None, Some(&mut staging))
            .expect("create staging");
    }
    let staging = staging.expect("staging tex");
    unsafe {
        renderer.context().CopyResource(&staging, tex);
    }
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe {
        renderer
            .context()
            .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .expect("map staging");
    }
    let row_bytes = desc.Width as usize * 4;
    let mut out = Vec::with_capacity(row_bytes * desc.Height as usize);
    for y in 0..desc.Height as usize {
        let row = unsafe {
            std::slice::from_raw_parts(
                (mapped.pData as *const u8).add(y * mapped.RowPitch as usize),
                row_bytes,
            )
        };
        out.extend_from_slice(row);
    }
    unsafe {
        renderer.context().Unmap(&staging, 0);
    }
    out
}

fn count_visible_alpha_pixels(renderer: &LyricSurfaceRenderer) -> usize {
    readback_present_rgba(renderer)
        .chunks_exact(4)
        .filter(|px| px[3] > 20)
        .count()
}

#[test]
fn gpu_pipeline_renders_blur_and_bloom_with_zero_steady_d2d_draws() {
    let Ok(mut renderer) = LyricSurfaceRenderer::new_own() else {
        return;
    };
    renderer.resize(640, 360).expect("resize");

    let doc = LyricDoc {
        title: "GPU Test".into(),
        duet: true,
        lines: vec![
            LyricLine {
                start: Some(0),
                end: Some(2500),
                text: "Had it all".into(),
                trans: "本可拥有一切".into(),
                words: vec![
                    Word { start: Some(0), end: Some(900), text: "Had it ".into() },
                    Word { start: Some(900), end: Some(2500), text: "all".into() },
                ],
                ..Default::default()
            },
            LyricLine {
                start: Some(2700),
                end: Some(5000),
                text: "Lost in America".into(),
                singer: Some("v2".into()),
                ..Default::default()
            },
            LyricLine {
                start: Some(5200),
                end: Some(7500),
                text: "Move to Florida".into(),
                ..Default::default()
            },
        ],
        ..Default::default()
    };

    let style = LyricStyle::default();
    let mut motion = MotionConfig {
        enable_blur: true,
        ..MotionConfig::default()
    };
    let mut stage = LyricStage::new(style.clone(), motion);
    stage.load_doc(&doc);
    let heights = renderer
        .measure_row_heights_cached(stage.doc_rev(), stage.lines(), &style, 640.0)
        .expect("measure_row_heights_cached")
        .to_vec();

    // Mid long syllable ("all", 1600ms) so both GPU blur and bloom run.
    let frame1 = stage.step(
        FrameInput {
            playhead_ms: 1700.0,
            wall_ms: 1700.0,
            dt_ms: 16.0,
            is_playing: true,
            viewport_w: 640.0,
            viewport_h: 360.0,
            force_seek: true,
        },
        Some(&heights),
    );
    assert!(frame1.rows[0].words[1].glow_alpha > 0.01);
    assert!(frame1.rows[2].blur_px > 0.5);

    renderer.set_output_alpha_mode(OutputAlphaMode::Straight);
    renderer
        .render(&frame1, &style, &motion, [0.0, 0.0, 0.0, 0.0])
        .expect("render transparent overlay");
    let lit_pixels = count_visible_alpha_pixels(&renderer);
    assert!(
        lit_pixels > 500,
        "RowAtlas + instanced quad shader must render visible lyric pixels (got {lit_pixels})"
    );
    let batches_after_first = renderer.atlas_d2d_batches();
    assert!(batches_after_first >= 1);

    // Next steady frame at playhead + 30ms must perform ZERO D2D1 atlas redraws!
    let frame2 = stage.step(
        FrameInput {
            playhead_ms: 1730.0,
            wall_ms: 1730.0,
            dt_ms: 16.0,
            is_playing: true,
            viewport_w: 640.0,
            viewport_h: 360.0,
            force_seek: false,
        },
        Some(&heights),
    );
    let defocus_after_first = renderer.defocus_redraws();
    renderer
        .render(&frame2, &style, &motion, [0.0, 0.0, 0.0, 0.0])
        .expect("render steady frame");
    assert_eq!(
        renderer.atlas_d2d_batches(),
        batches_after_first,
        "steady playback frame must perform ZERO D2D1 rasterization batches"
    );
    assert_eq!(
        renderer.defocus_redraws(),
        defocus_after_first,
        "steady playback frame with stationary defocused rows must skip Defocus+Kawase+LUT"
    );

    // Premultiplied opaque background + blur disabled fast path.
    renderer.set_output_alpha_mode(OutputAlphaMode::Premultiplied);
    renderer
        .render(&frame2, &style, &motion, [0.16, 0.16, 0.17, 1.0])
        .expect("render opaque premul");
    motion.enable_blur = false;
    renderer
        .render(&frame2, &style, &motion, [0.0, 0.0, 0.0, 0.0])
        .expect("render blur disabled");
    assert!(renderer.present_texture_handle().is_some());
    assert_eq!(renderer.present_size(), (640, 360));
    assert_eq!(renderer.sharp_size(), (1280, 720));
    // Verify compact A8 atlas VRAM stays tiny (2 MB for <=900 DIP width).
    assert!(
        renderer.atlas_vram_bytes() <= 4 * 1024 * 1024,
        "expected compact A8 atlas <= 4MB, got {} bytes",
        renderer.atlas_vram_bytes()
    );
}

#[test]
fn overlyrics_shared_device_straight_alpha_hidpi_and_memory_fonts_contract() {
    let base = LyricSurfaceRenderer::new_own().expect("create D3D11 device");
    let font_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("assets")
        .join("fonts");
    let pretendard = read_test_font(&font_dir, "Pretendard-Regular.otf");
    let blobs: [&[u8]; 1] = [&pretendard];

    let mut renderer = LyricSurfaceRenderer::from_device_with_fonts(
        base.device().clone(),
        base.context().clone(),
        &blobs,
    )
    .expect("from_device_with_fonts");
    assert!(renderer.font_collection().is_some());
    assert!(renderer.font_fallback().is_some());

    renderer.set_output_alpha_mode(OutputAlphaMode::Straight);
    assert_eq!(renderer.output_alpha_mode(), OutputAlphaMode::Straight);
    renderer.resize_scaled(1280, 720, 2.0).expect("resize_scaled 2x");
    assert_eq!(renderer.present_size(), (1280, 720));
    assert!((renderer.dpi_scale() - 2.0).abs() < 1e-4);
    assert_eq!(renderer.logical_size(), (640.0, 360.0));

    let doc = LyricDoc {
        title: "OverLyrics Contract".into(),
        duet: true,
        lines: vec![
            LyricLine {
                start: Some(0),
                end: Some(2400),
                text: "We could've had it all".into(),
                trans: "我们本该拥有一切".into(),
                roma: "wi kʊdəv hæd ɪt ɔːl".into(),
                words: vec![
                    Word { start: Some(0), end: Some(900), text: "We could've had it ".into() },
                    Word { start: Some(900), end: Some(2400), text: "all".into() },
                ],
                ..Default::default()
            },
            LyricLine {
                start: Some(2600),
                end: Some(4600),
                text: "Rolling in the deep".into(),
                singer: Some("v2".into()),
                ..Default::default()
            },
        ],
        ..Default::default()
    };

    let mut style = LyricStyle {
        show_romanization: true,
        align: LineAlign::Center,
        text_rgb: [0.08, 0.09, 0.11],
        ..LyricStyle::default()
    };
    let motion = MotionConfig {
        enable_blur: true,
        ..MotionConfig::default()
    };
    let mut stage = LyricStage::new(style.clone(), motion);
    stage.load_doc(&doc);

    let (lw, lh) = renderer.logical_size();
    let heights = renderer
        .measure_row_heights(stage.lines(), &style, lw)
        .expect("measure_row_heights in logical DIPs");
    let frame = stage.step(
        FrameInput {
            playhead_ms: 1500.0,
            wall_ms: 1500.0,
            dt_ms: 16.0,
            is_playing: true,
            viewport_w: lw,
            viewport_h: lh,
            force_seek: true,
        },
        Some(&heights),
    );
    renderer
        .render(&frame, &style, &motion, [0.0; 4])
        .expect("render straight-alpha HiDPI Light-theme centered frame");

    style.align = LineAlign::Right;
    style.text_rgb = [1.0, 1.0, 1.0];
    renderer
        .render(&frame, &style, &motion, [0.0; 4])
        .expect("render right-aligned dark-theme frame");
    assert!(renderer.present_texture_handle().is_some());

    renderer.clear_layout_cache();
    renderer.release_targets();
    assert!(renderer.present_texture_handle().is_none());
    assert_eq!(renderer.present_size(), (0, 0));
    assert_eq!(renderer.atlas_vram_bytes(), 0);
}

#[test]
fn desktop_renderer_draws_horizontal_single_word_karaoke_and_vertical_mixed_script() {
    let Ok(mut renderer) = LyricSurfaceRenderer::new_own() else {
        return;
    };
    renderer.set_output_alpha_mode(OutputAlphaMode::Straight);
    renderer
        .resize_scaled(800, 144, 1.0)
        .expect("resize horizontal desktop surface");

    let doc = LyricDoc {
        lines: vec![LyricLine {
            start: Some(0),
            end: Some(2400),
            text: "Yeah".into(),
            trans: "耶".into(),
            words: vec![Word {
                start: Some(200),
                end: Some(2000),
                text: "Yeah".into(),
            }],
            ..Default::default()
        }],
        ..Default::default()
    };
    let style = LyricStyle::default();
    let motion = MotionConfig::default();
    let mut stage = LyricStage::new(style.clone(), motion);
    stage.load_doc(&doc);

    let row_state = stage
        .build_row_render_state(0, 1100.0, true, false, true)
        .expect("single-word row render state");
    assert!(row_state.word_timed);
    assert_eq!(row_state.words.len(), 1);
    assert!(
        row_state.words[0].fill_progress > 0.2 && row_state.words[0].fill_progress < 0.8,
        "single-word line must progress smoothly mid-word, got {}",
        row_state.words[0].fill_progress
    );

    let horiz_scene = super::DesktopLyricScene {
        doc_rev: 1,
        playhead_ms: 1100.0,
        text_rgb: [1.0, 1.0, 1.0],
        shadow: super::DesktopShadow::default(),
        horiz_rows: vec![super::DesktopHorizRow {
            row_id: 0,
            row: row_state,
            y: 36.0,
            scale: 1.0,
            alpha: 1.0,
            unlit_alpha: 0.52,
            trans_alpha: 0.85,
            font_size: 36.0,
            trans_font_size: 20.0,
            align: LineAlign::Center,
            origin_x: 24.0,
            avail_w: 752.0,
            scroll_x: 0.0,
            trans_scroll_x: 0.0,
            clip_x: None,
            trans_clip_x: None,
        }],
        vert_cols: Vec::new(),
        interlude: None,
        fallback: None,
    };
    renderer
        .render_desktop(&horiz_scene, &style, &motion)
        .expect("render horizontal desktop scene");
    let lit_horiz = count_visible_alpha_pixels(&renderer);
    assert!(lit_horiz > 100, "horizontal desktop scene produced {lit_horiz} visible pixels");

    let batches_after_first = renderer.atlas_d2d_batches();
    renderer
        .render_desktop(&horiz_scene, &style, &motion)
        .expect("steady-state horizontal desktop re-render");
    assert_eq!(
        renderer.atlas_d2d_batches(),
        batches_after_first,
        "steady desktop playback should perform 0 D2D1 draws"
    );

    renderer
        .resize_scaled(160, 600, 1.0)
        .expect("resize vertical desktop surface");
    let vert_scene = super::DesktopLyricScene {
        doc_rev: 1,
        playhead_ms: 1100.0,
        text_rgb: [0.8, 0.92, 1.0],
        shadow: super::DesktopShadow::default(),
        horiz_rows: Vec::new(),
        vert_cols: vec![super::DesktopVertCol {
            col_cx: 80.0,
            clip_left: 0.0,
            clip_right: 160.0,
            vis_top: 18.0,
            vis_bottom: 582.0,
            overflowing: false,
            alpha: 1.0,
            unlit_alpha: 0.52,
            weight: 600,
            tokens: vec![
                super::DesktopVertToken {
                    text: "爱".into(),
                    rotated: false,
                    cy: 120.0,
                    font_size: 36.0,
                    sweep_progress: 0.5,
                    word_timed: true,
                    scale: 1.05,
                    lift_px: -2.0,
                    glow_alpha: 0.6,
                    edge_alpha: 1.0,
                },
                super::DesktopVertToken {
                    text: "Yeah".into(),
                    rotated: true,
                    cy: 240.0,
                    font_size: 33.0,
                    sweep_progress: 0.5,
                    word_timed: true,
                    scale: 1.0,
                    lift_px: 0.0,
                    glow_alpha: 0.0,
                    edge_alpha: 1.0,
                },
            ],
        }],
        interlude: Some(super::DesktopInterlude {
            cx: 80.0,
            cy: 420.0,
            dot_d: 10.0,
            dot_g: 7.0,
            dot_opacities: [1.0, 0.6, 0.3],
            opacity: 1.0,
            vertical: true,
        }),
        fallback: None,
    };
    renderer
        .render_desktop(&vert_scene, &style, &motion)
        .expect("render vertical desktop scene");
    let lit_vert = count_visible_alpha_pixels(&renderer);
    assert!(lit_vert > 100, "vertical desktop scene produced {lit_vert} visible pixels");
}

#[test]
fn intermediate_weight_650_matches_bold_700_for_cjk() {
    use amll_lyrics_core::{LyricStyle, MotionConfig};
    let font_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("assets")
        .join("fonts");
    let base = LyricSurfaceRenderer::new_own().expect("device");
    let pretendard = read_test_font(&font_dir, "Pretendard-Bold.otf");
    let mut renderer = LyricSurfaceRenderer::from_device_with_fonts(
        base.device().clone(),
        base.context().clone(),
        &[&pretendard],
    )
    .expect("renderer");
    renderer.resize_scaled(800, 200, 1.0).unwrap();
    let doc = LyricDoc {
        lines: vec![LyricLine {
            start: Some(0),
            end: Some(5000),
            text: "期待着一个幸运和一个冲击".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let motion = MotionConfig::default();
    let mut counts = Vec::new();
    for fw in [650u32, 700u32] {
        let mut style = LyricStyle::default();
        style.font_family = "Pretendard".into();
        style.font_weight = fw;
        style.cjk_font_weight = fw;
        style.font_size = 48.0;
        let mut stage = amll_lyrics_core::LyricStage::new(style.clone(), motion.clone());
        stage.load_doc(&doc);
        let frame = stage.step(
            amll_lyrics_core::FrameInput {
                playhead_ms: 1000.0,
                wall_ms: 1000.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 800.0,
                viewport_h: 200.0,
                force_seek: true,
            },
            None,
        );
        renderer.render(&frame, &style, &motion, [0.0; 4]).unwrap();
        counts.push(count_visible_alpha_pixels(&renderer));
    }
    assert_eq!(
        counts[0], counts[1],
        "weight 650 ({}) should match bold 700 ({}) via DWRITE_FONT_WEIGHT",
        counts[0], counts[1]
    );
}

#[test]
fn linear_a8_rendering_params_avoid_double_gamma_and_shader_ratios_are_monotonic() {
    let Ok(mut renderer) = LyricSurfaceRenderer::new_own() else {
        return;
    };
    let style = LyricStyle::default();
    renderer.ensure_rendering_params(&style);
    let params = renderer
        .rendering_params()
        .expect("ensure_rendering_params must populate linear A8 params");
    unsafe {
        assert!((params.GetGamma() - 1.0).abs() < 1e-4, "A8 atlas must store linear gamma=1.0");
        assert!(
            params.GetEnhancedContrast().abs() < 1e-4,
            "A8 atlas must store linear enhanced_contrast=0.0"
        );
    }

    let g = super::shaders::gamma_correction_ratios(1.85);
    let eval = |cov: f32, brightness: f32| -> f32 {
        let corr = (g[0] * brightness + g[1]) * cov + (g[2] * brightness + g[3]);
        (cov + cov * (1.0 - cov) * corr).clamp(0.0, 1.0)
    };
    let mut prev = 0.0f32;
    for step in 1..=10 {
        let c = step as f32 / 10.0;
        let out = eval(c, 1.0);
        assert!(out >= prev, "white-on-dark curve must be monotonic at cov={c}");
        prev = out;
    }
    // Single-pass gamma=1.85 lifts 50% white coverage near 0.5^(1/1.85) ~= 0.69 (never double-boosted >0.75).
    let mid = eval(0.5, 1.0);
    assert!(
        (0.64..=0.73).contains(&mid),
        "expected single-pass 50% white lift in 0.64..=0.73, got {mid}"
    );
}

#[test]
fn native_1x_snaps_small_lines_to_integer_atlas_pixels_at_100_dpi() {
    let Ok(base) = LyricSurfaceRenderer::new_own() else {
        return;
    };
    let font_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .join("..")
        .join("..")
        .join("assets")
        .join("fonts");
    let p_reg = read_test_font(&font_dir, "Pretendard-Regular.otf");
    let p_bld = read_test_font(&font_dir, "Pretendard-Bold.otf");
    let mut renderer = LyricSurfaceRenderer::from_device_with_fonts(
        base.device().clone(),
        base.context().clone(),
        &[&p_reg, &p_bld],
    )
    .expect("CFF OTF renderer");
    renderer.resize_scaled(400, 200, 1.0).unwrap();

    let mut style = LyricStyle::default();
    style.font_family = "Pretendard".into();
    style.trans_font_family = "微软雅黑".into();
    style.font_size = 22.0;
    style.trans_font_size = 12.0;
    style.show_translation = true;
    let motion = MotionConfig::default();
    let doc = LyricDoc {
        lines: vec![LyricLine {
            start: Some(0),
            end: Some(5000),
            text: "Keep ya head up".into(),
            trans: "把你脑袋从裤裆里抬起来".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut stage = LyricStage::new(style.clone(), motion.clone());
    stage.load_doc(&doc);
    let frame = stage.step(
        FrameInput {
            playhead_ms: 1000.0,
            wall_ms: 1000.0,
            dt_ms: 16.0,
            is_playing: true,
            viewport_w: 400.0,
            viewport_h: 200.0,
            force_seek: true,
        },
        None,
    );
    renderer.render(&frame, &style, &motion, [0.0; 4]).unwrap();
    let main_slot = renderer
        .atlas_slot(super::atlas::AtlasKey::RowMain(0))
        .expect("main slot");
    let trans_slot = renderer
        .atlas_slot(super::atlas::AtlasKey::RowTrans(0))
        .expect("trans slot");
    assert!((main_slot.scale - 2.0).abs() < 1e-4, "22px bold main should use 2x supersampling, got {}", main_slot.scale);
    assert!((trans_slot.scale - 1.0).abs() < 1e-4, "12px trans at 100% DPI should use 1x, got {}", trans_slot.scale);
    assert!((trans_slot.dip_x0.fract()).abs() < 1e-4 && (trans_slot.dip_y0.fract()).abs() < 1e-4);
    assert!((trans_slot.dip_x0.fract()).abs() < 1e-4 && (trans_slot.dip_y0.fract()).abs() < 1e-4);
    assert!(count_visible_alpha_pixels(&renderer) > 100);
}

#[test]
fn defocus_to_sharp_boundary_is_continuous_without_gamma_or_snap_pop() {
    let Ok(mut renderer) = LyricSurfaceRenderer::new_own() else {
        return;
    };
    renderer.resize_scaled(400, 160, 1.0).unwrap();
    let mut style = LyricStyle::default();
    style.font_size = 24.0;
    style.trans_font_size = 14.0;
    style.edge_feather_px = 0.0;
    let motion = MotionConfig {
        enable_blur: true,
        blur_max_px: 5.5,
        ..MotionConfig::default()
    };
    let doc = LyricDoc {
        lines: vec![LyricLine {
            start: Some(0),
            end: Some(5000),
            text: "Pretty".into(),
            trans: "求求你啦 宝贝".into(),
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut stage = LyricStage::new(style.clone(), motion.clone());
    stage.load_doc(&doc);
    let mut frame_sharp = stage.step(
        FrameInput {
            playhead_ms: 1000.0,
            wall_ms: 1000.0,
            dt_ms: 16.0,
            is_playing: true,
            viewport_w: 400.0,
            viewport_h: 160.0,
            force_seek: true,
        },
        None,
    );
    frame_sharp.rows[0].blur_px = 0.0;
    renderer.render(&frame_sharp, &style, &motion, [0.0; 4]).unwrap();
    let sharp_px = readback_present_rgba(&renderer);

    let mut frame_defocus = frame_sharp.clone();
    frame_defocus.rows[0].blur_px = 0.055;
    renderer.render(&frame_defocus, &style, &motion, [0.0; 4]).unwrap();
    let defocus_px = readback_present_rgba(&renderer);

    assert_eq!(sharp_px.len(), defocus_px.len());
    let max_alpha_diff = sharp_px
        .chunks_exact(4)
        .zip(defocus_px.chunks_exact(4))
        .map(|(a, b)| a[3].abs_diff(b[3]))
        .max()
        .unwrap_or(0);
    assert!(
        max_alpha_diff <= 4,
        "defocus->sharp handoff should have no gamma/snap pop (max_alpha_diff={max_alpha_diff})"
    );
}

#[test]
fn settled_row_y_snaps_to_physical_pixel_grid() {
    for dpi in [1.0_f32, 1.25_f32] {
        let mut style = LyricStyle::default();
        style.dpi_scale = dpi;
        style.anchor_fraction = 0.337;
        let motion = MotionConfig::default();
        let doc = LyricDoc {
            lines: vec![
                LyricLine {
                    start: Some(0),
                    end: Some(4000),
                    text: "Line one".into(),
                    ..Default::default()
                },
                LyricLine {
                    start: Some(4000),
                    end: Some(8000),
                    text: "Line two".into(),
                    ..Default::default()
                },
            ],
            ..Default::default()
        };
        let mut stage = LyricStage::new(style, motion);
        stage.load_doc(&doc);
        let frame = stage.step(
            FrameInput {
                playhead_ms: 500.0,
                wall_ms: 500.0,
                dt_ms: 16.0,
                is_playing: true,
                viewport_w: 380.0,
                viewport_h: 277.0,
                force_seek: true,
            },
            None,
        );
        for row in &frame.rows {
            let phys_y = row.y * dpi;
            assert!(
                (phys_y - phys_y.round()).abs() < 1e-3,
                "settled row.y={} should snap to physical pixel at dpi={dpi} (phys_y={phys_y})",
                row.y
            );
        }
    }
}

#[test]
fn script_font_routing_applies_cjk_and_latin_families_independently() {
    let dwrite: IDWriteFactory =
        unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }.expect("DWriteCreateFactory");
    let mut cache = LayoutCache::new(None, None);
    let mut style = LyricStyle::default();
    // Even when `font_family` is a CJK-capable system font (微软雅黑), Chinese runs must
    // explicitly follow `trans_font_family` (楷体), and Latin runs in translations must
    // follow `font_family` (微软雅黑).
    style.font_family = "微软雅黑".into();
    style.trans_font_family = "楷体".into();
    cache.sync_style(&dwrite, &style, 600.0);
    let line = make_line("Hello 你好", "世界 World", false, false);
    let row = cache
        .ensure_amll_row(&dwrite, 0, &line, &style, 600.0)
        .expect("ensure_amll_row");

    let read_family = |layout: &windows::Win32::Graphics::DirectWrite::IDWriteTextLayout, pos: u32| -> String {
        let mut len = 0u32;
        unsafe { layout.GetFontFamilyNameLength(pos, &mut len, None).expect("len") };
        let mut buf = vec![0u16; len as usize + 1];
        unsafe { layout.GetFontFamilyName(pos, &mut buf, None).expect("name") };
        String::from_utf16_lossy(&buf[..len as usize])
    };

    // Main line: "Hello " (0..6) -> 微软雅黑, "你好" (6..8) -> 楷体
    assert_eq!(read_family(&row.main_layout, 0), "微软雅黑");
    assert_eq!(read_family(&row.main_layout, 6), "楷体");

    // Translation line: "世界" (0..2) -> 楷体, " World" (2..8) -> 微软雅黑
    let trans_layout = row.trans_layout.as_ref().expect("trans_layout");
    assert_eq!(read_family(trans_layout, 0), "楷体");
    assert_eq!(read_family(trans_layout, 3), "微软雅黑");
}
