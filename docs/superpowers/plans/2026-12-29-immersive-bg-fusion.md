# Content-Aware Seamless Cover Extension & Adaptive Stage Polarity Implementation Plan

> **For agentic workers:** REQUIRED SUB-SKILL: Use superpowers:subagent-driven-development (recommended) or superpowers:executing-plans to implement this plan task-by-task. Steps use checkbox (`- [ ]`) syntax for tracking.

**Goal:** Replace landscape Extended Fusion's inward fold-back curtain and hard dark-clamping wall with content-aware outward background extension, organic per-row optical DoF seams, matched photographic grain, and 3-zone adaptive light/dark text polarity across static and motion covers.

**Architecture:** Split into three clean layers: (1) a pure-Rust, GPU-free `oly-render::background::extension` analyzer that extracts border-safe, sticker-free per-row backgrounds, foreground clutter scores, a `64×64` stratified linear extension field, film grain strength, and zone luminances; (2) a unified D3D11 `FusionCompositor` (`fusion.hlsl` + `fusion_gpu`) consuming that field, a `64×1` seam LUT, and a `192×108` medium optical bokeh pass for both static and live motion covers while retiring the legacy `16×9` fold-back blur pyramid; and (3) a hysteresis-damped `StagePolaritySmoother` wiring dark/light ink into AMLL lyrics (with dark-ink bloom gating), bottom-left/centered captions, smart bottom scrims, and hover chrome controls.

**Tech Stack:** Rust 2024 (`1.90+`), Windows D3D11 + HLSL (`vs_4_1` / `ps_4_1`, `fxc.exe` & `D3DCompile`), GPUI 0.3.0, `amll-lyrics-d3d11`.

**Spec:** `docs/superpowers/specs/2026-12-29-immersive-bg-fusion-design.md`

## Global Constraints

- Pure Rust + Windows D3D11 HLSL (`vs_4_1` / `ps_4_1`); zero external ML/ONNX/new crate dependencies.
- All HLSL entry points must compile under both `oly-render/build.rs` (`fxc.exe /O3 /Ges`) and runtime `D3DCompile` (`fusion_shader_compiles`).
- Static cover CPU analysis off UI thread in `decode_cover`: `<= 15 ms` on a `128×128` linear-RGB working grid; cached viewport-cut re-analysis `<= 2 ms`; motion `64×64` frame analysis `<= 1 ms`.
- Extra GPU VRAM for extension textures `<= 256 KB`; intermediate fields remain linear float (`DXGI_FORMAT_R32G32B32A32_FLOAT` / `R16G16B16A16_FLOAT`); preserve `hdr_16f` and 1-LSB TPDF IGN SDR dithering.
- Never veil/cover clean cover interiors (e.g., top-right Parental Advisory badges); zero new user-facing settings knobs.
- Portrait Lyrics Fusion (`is_vertical`), Classic mode (`coverLayout = "classic"`), Mini/Album compact modes, and Desktop Lyrics remain regression-free; `fusionStyle = "fusion"` uses `t_bg` (`am_bg` flow-light) in both side and centered modes.

## Review Focus

1. **Non-16:9 default window (`1272×843`) & `16:9` motion cover cut-column mismatch (`cut_x < 1.0`)**: When `poster_aspect > stage_aspect`, the visible cut column is `puv.x = cut_x < 1.0` rather than `1.0`; `ext_field(u=0)` must match `puv.x = cut_x` so no seam color jump occurs (`Task 1`, `Task 5`).
2. **Fast-cut motion video or rapid dark↔white track strobe**: Polarity and extension fields must damp smoothly with hysteresis so lyrics/controls never flicker or strobe (`Task 2`).
3. **240 Hz idle cache stability**: Asymptotic f32 smoothing in `StagePolarity` or `PosterBlendParams` must quantize cleanly (`1/255` / `1/1000`) and settle to exact steady-state values so idle frames never bust `FusionCacheKey` or AMLL `style_changed` (`Task 2`, `Task 4`).
4. **Degenerate cover inputs (`1×1`, extreme aspect ratios, fully transparent alpha=0 pixels)**: Must never panic, divide by zero, or emit `NaN`/`Inf` into float textures (`Task 1`).
5. **Mid-track switch from `Extended` to `Fusion` or `Classic` on a pure-white cover**: `StagePolarity` must gate on `fusion_mix * extended_mix` and smoothly return to pure white ink `[1.0, 1.0, 1.0]`, never leaving dark charcoal lyrics over a dark `am_bg` backdrop (`Task 2`, `Task 4`).

---

## File Map

- **Create** `native/crates/oly-render/src/background/extension.rs` — Pure-Rust content-aware edge analyzer, `ExtensionWorkingGrid`, `ExtensionAnalysis`, `ExtensionMetrics`, stratified 2D field builder, grain/drift estimator, cut-column geometry, unit tests.
- **Modify** `native/crates/oly-render/src/background/mod.rs` — Export `extension` module and re-export primary types.
- **Modify** `native/crates/oly-render/src/background/fusion.rs` — Expand `PosterBlendParams` to 112 bytes (`ext_style`), add `MotionExtensionSync`, `StagePolarity`, `StagePolaritySmoother`, and unit tests.
- **Modify** `native/crates/oly-render/shaders/fusion.hlsl` — Remove `extend_edge_uv` fold-back, legacy dark crushing (`knee=0.11`, `max_luma=0.22`), and Extended `bot_dissolve`; add per-row organic seam (`t_seam_lut`), `t_ext_field`, `t_ext_mid` optical bokeh bridge, `t_left_edge` centered wing, grain matching, and `drift_allowance`-gated subtle living light.
- **Modify** `native/crates/oly-render/src/background/fusion_gpu/support.rs` — Add `create_rgba32f_srv` helper for `64×64` linear field and `64×1` seam/left LUTs.
- **Modify** `native/crates/oly-render/src/background/fusion_gpu/mod.rs` — Remove `ext_mid`/`ext_tiny` legacy `16×9` pyramid; add `upload_extension` & `upload_extension_blended`; run lightweight 2-pass `192×108` medium bokeh for landscape Extended mode; bind `t3/t4/t5/t6`.
- **Modify** `native/crates/amll-lyrics-d3d11/shaders/lyric_composite.hlsl` — Gate lyric bloom by ink luminance (`dark_ink_bloom_gate`) so dark ink on light backgrounds has zero muddy halo.
- **Modify** `native/crates/oly-gpui-app/src/player/scene/mod.rs` — Store `ExtensionWorkingGrid` and default `ExtensionAnalysis` on `Cover`; cache `(cover_sig, cut_x_q)` extension & `StagePolaritySmoother` on `PlayerScene`; expose `stage_polarity()`.
- **Modify** `native/crates/oly-gpui-app/src/player/scene/tick.rs` — Compute visible `cut_x`, feed `MotionExtensionSync`, upload static/blended/motion extensions to `FusionCompositor`, step `StagePolaritySmoother`, update `FusionCacheKey::params_key` to `[u8; 112]`.
- **Modify** `native/crates/oly-gpui-app/src/player/amll_bridge.rs` — Accept `StagePolarity` in `sync_and_render` / `build_style_and_motion`, wire `text_rgb` and light-background alpha floor.
- **Modify** `native/crates/oly-gpui-app/src/player/view/types.rs` — Add `stage_polarity: StagePolarity` and `extended_mix: f32` to `Plan`.
- **Modify** `native/crates/oly-gpui-app/src/player/view/render/mod.rs` & `schedule.rs` — Pass `scene.stage_polarity()` to `amll.sync_and_render` and `Plan`; keep animation loop awake while `StagePolaritySmoother` is transitioning.
- **Modify** `native/crates/oly-gpui-app/src/player/view/frame_paint/mod.rs`, `stage.rs`, `chrome_stage.rs` — Wire adaptive bottom-left/centered caption ink, contrast-gated bottom scrim, hover playbar polarity, and top-right window caption button polarity.
- **Create** `native/crates/oly-gpui-app/examples/fusion_bench.rs` — Offline D3D11 visual verification & calibration renderer for real covers at `1920×1080` and `1272×843`.

---

### Task 1: Content-Aware Edge & Stratified Field Analyzer (`oly-render::background::extension`)

**Files:**
- Create: `native/crates/oly-render/src/background/extension.rs`
- Modify: `native/crates/oly-render/src/background/mod.rs:1-41`

**Interfaces:**
- Consumes: `oly_render::background::artwork::RgbaImage`
- Produces:
  - `pub const EXT_FIELD_W: usize = 64;`
  - `pub const EXT_FIELD_H: usize = 64;`
  - `pub const WORKING_GRID_DIM: usize = 128;`
  - `pub struct ExtensionWorkingGrid` with `pub fn from_rgba(img: &RgbaImage) -> Self`
  - `pub struct ExtensionMetrics` (`edge_inset_x`, `right_luma_srgb`, `right_ink_rgb: [f32; 3]`, `top_right_luma_srgb`, `bottom_left_luma_srgb`, `bottom_left_contrast`, `bottom_center_luma_srgb`, `bottom_center_contrast`, `grain_strength`, `drift_allowance`)
  - `pub struct ExtensionAnalysis` (`cut_x: f32`, `field: Vec<[f32; 4]>` len `64*64`, `left_edge_rgb: [[f32; 4]; 64]`, `seam_lut: [[f32; 4]; 64]`, `metrics: ExtensionMetrics`)
  - `pub fn quantize_cut_x(cut_x: f32) -> f32`
  - `pub fn compute_visible_cut_x(win_w: f32, win_h: f32, poster_w: f32, poster_h: f32, lyrics_x: f32) -> f32`
  - `pub fn analyze_extension_from_grid(grid: &ExtensionWorkingGrid, cut_x: f32) -> ExtensionAnalysis`
  - `pub fn analyze_extension(img: &RgbaImage) -> ExtensionAnalysis`
  - `pub fn analyze_extension_fast(img: &RgbaImage, cut_x: f32) -> ExtensionAnalysis`
  - `pub fn blend_extensions(a: &ExtensionAnalysis, b: &ExtensionAnalysis, t: f32) -> ExtensionAnalysis`

- [ ] **Step 1: Write the failing unit test suite in `native/crates/oly-render/src/background/extension.rs` and wire module export in `mod.rs`**

Add `pub mod extension;` and re-exports to `native/crates/oly-render/src/background/mod.rs`. Create `extension.rs` with stub signatures returning zeroed defaults and all 10 unit tests covering the 6 reference archetypes + Polaroid frame + split-polarity guard + interior `cut_x` + degenerate inputs:

```rust
#[cfg(test)]
mod tests {
    use super::*;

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
        // Archetype 1 (drop dead): bright sky blue (150, 180, 200) + high-contrast B/W
        // Parental Advisory badge at top-right (x in 82%..97%, y in 3%..12%).
        let img = make_img(128, 128, |x, y| {
            let in_badge = x >= 105 && x <= 124 && y >= 4 && y <= 15;
            if in_badge {
                if ((x / 2) + (y / 2)) % 2 == 0 { [12, 12, 12, 255] } else { [248, 248, 248, 255] }
            } else {
                [150, 180, 200, 255]
            }
        });
        let ext = analyze_extension(&img);
        for row in 2..8 {
            let c = ext.field[row * EXT_FIELD_W]; // u = 0
            // Linear sky blue: B > G > R, repaired cleanly without black/white badge contamination.
            assert!(c[2] > c[1] && c[1] > c[0], "row {row} not sky blue: {c:?}");
            assert!(ext.seam_lut[row][0] < 0.25, "badge row clutter too high: {}", ext.seam_lut[row][0]);
            assert!(ext.seam_lut[row][1] < 0.055, "badge row feather too wide: {}", ext.seam_lut[row][1]);
        }
        assert!(ext.metrics.right_luma_srgb > 0.60);
    }

    #[test]
    fn underwater_gradient_and_grain_preserved() {
        // Archetype 2 (Ride): dark blue top -> luminous pale blue bottom + photographic film grain.
        let mut seed = 0x1234_5678u32;
        let img = make_img(128, 128, |_x, y| {
            seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
            let n = (((seed >> 24) as i32 - 128) / 14) as i32; // ~±9 sRGB grain
            let t = y as f32 / 127.0;
            let r = (18.0 + 110.0 * t) as i32 + n;
            let g = (42.0 + 118.0 * t) as i32 + n;
            let b = (92.0 + 98.0 * t) as i32 + n;
            [r.clamp(0, 255) as u8, g.clamp(0, 255) as u8, b.clamp(0, 255) as u8, 255]
        });
        let ext = analyze_extension(&img);
        let top_luma = ext.field[4 * EXT_FIELD_W + 40][2];
        let bot_luma = ext.field[58 * EXT_FIELD_W + 40][2];
        assert!(bot_luma > top_luma * 2.5, "vertical gradient lost: top={top_luma} bot={bot_luma}");
        assert!(ext.metrics.grain_strength > 0.25, "grain not detected: {}", ext.metrics.grain_strength);
    }

    #[test]
    fn dark_top_light_bottom_stratification_preserved() {
        // Archetype 3 (Make It All Better): midnight blue top 65%, warm pale cream bottom 35%.
        let img = make_img(128, 128, |_x, y| {
            if y < 83 { [14, 34, 68, 255] } else { [135, 130, 118, 255] }
        });
        let ext = analyze_extension(&img);
        let top = ext.field[10 * EXT_FIELD_W + 48];
        let bot = ext.field[56 * EXT_FIELD_W + 48];
        assert!(top[2] > top[0] * 2.0, "top lost blue hue: {top:?}");
        assert!(bot[0] > top[0] * 4.0, "bottom lost warm lift: bot={bot:?} top={top:?}");
    }

    #[test]
    fn night_sky_zero_upward_bleed_with_cluttered_lower_edge() {
        // Archetype 4 (Don't Start Now): pure black sky y < 40%, busy pink/white/red foreground y >= 45%.
        let img = make_img(128, 128, |x, y| {
            if y < 51 {
                [3, 3, 4, 255]
            } else if x > 92 {
                // High-contrast white glove + wooden wheel + red seat hitting the right border.
                match (x + y) % 3 {
                    0 => [235, 230, 225, 255],
                    1 => [180, 65, 55, 255],
                    _ => [45, 20, 18, 255],
                }
            } else {
                [215, 110, 145, 255] // pink shirt in center
            }
        });
        let ext = analyze_extension(&img);
        for row in 0..22 {
            for u in [0, 20, 45, 63] {
                let c = ext.field[row * EXT_FIELD_W + u];
                assert!(c[0] < 0.03 && c[1] < 0.03 && c[2] < 0.03,
                    "upward bleed into black sky at row={row} u={u}: {c:?}");
            }
        }
        let lower_clutter_avg: f32 = (32..60).map(|r| ext.seam_lut[r][0]).sum::<f32>() / 28.0;
        let lower_bias_avg: f32 = (32..60).map(|r| ext.seam_lut[r][2]).sum::<f32>() / 28.0;
        assert!(lower_clutter_avg > 0.45, "lower foreground clutter missed: {lower_clutter_avg}");
        assert!(lower_bias_avg > 0.50, "lower seam_end_bias too low: {lower_bias_avg}");
    }

    #[test]
    fn pure_white_studio_no_brown_bleed_and_light_polarity() {
        // Archetype 5 (Blowing Smoke): pure white studio backdrop + centered brown portrait.
        let img = make_img(128, 128, |x, y| {
            let dx = x as f32 - 64.0;
            let dy = y as f32 - 72.0;
            if dx * dx + dy * dy < 32.0 * 32.0 {
                [85, 58, 42, 255]
            } else {
                [246, 245, 243, 255]
            }
        });
        let ext = analyze_extension(&img);
        for row in 0..EXT_FIELD_H {
            let c = ext.field[row * EXT_FIELD_W + 50];
            assert!(c[0] > 0.85 && c[1] > 0.85 && c[2] > 0.85, "white studio polluted at row {row}: {c:?}");
        }
        assert!(ext.metrics.right_luma_srgb > 0.88);
        assert!(ext.metrics.bottom_left_luma_srgb > 0.80);
        assert!(ext.metrics.bottom_left_contrast < 0.12);
        assert!(ext.metrics.drift_allowance < 0.10);
        assert!(ext.metrics.grain_strength < 0.08);
    }

    #[test]
    fn pure_black_with_center_cyan_glow_stays_jet_black() {
        // Archetype 6 (Bobby): pure black void + glowing cyan center face.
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
            assert!(px[0] < 0.015 && px[1] < 0.015 && px[2] < 0.015, "cyan leaked into black: {px:?}");
        }
        assert!(ext.metrics.drift_allowance < 0.05);
        assert!(ext.metrics.right_luma_srgb < 0.05);
    }

    #[test]
    fn polaroid_border_inset_vs_continuous_white_studio() {
        // 4% white frame around a dark navy photo must advance edge_inset_x past the frame.
        let framed = make_img(128, 128, |x, y| {
            if x < 5 || x >= 123 || y < 5 || y >= 123 { [250, 250, 250, 255] } else { [20, 36, 72, 255] }
        });
        let ext_framed = analyze_extension(&framed);
        assert!(ext_framed.metrics.edge_inset_x >= 0.038, "Polaroid frame missed: {}", ext_framed.metrics.edge_inset_x);
        assert!(ext_framed.metrics.right_luma_srgb < 0.35, "white frame bled into navy backdrop");

        // Continuous white studio with portrait inside must NOT trigger frame inset.
        let studio = make_img(128, 128, |x, y| {
            let dx = x as f32 - 64.0;
            let dy = y as f32 - 64.0;
            if dx * dx + dy * dy < 30.0 * 30.0 { [90, 60, 45, 255] } else { [248, 248, 248, 255] }
        });
        let ext_studio = analyze_extension(&studio);
        assert!(ext_studio.metrics.edge_inset_x <= 0.02, "false frame inset on white studio: {}", ext_studio.metrics.edge_inset_x);
    }

    #[test]
    fn extreme_split_polarity_far_right_safety_guard_preserves_seam() {
        // Top 50% pure black, bottom 50% pure white: uniform lyrics cannot read both unless
        // the far-right opposing band gently grounds/lifts while keeping u=0 seamless.
        let img = make_img(128, 128, |_x, y| {
            if y < 64 { [5, 5, 5, 255] } else { [245, 245, 245, 255] }
        });
        let ext = analyze_extension(&img);
        // u=0 seam must remain faithful to cover edge (zero cliff!).
        let seam_top = ext.field[8 * EXT_FIELD_W][0].powf(1.0 / 2.2);
        let seam_bot = ext.field[56 * EXT_FIELD_W][0].powf(1.0 / 2.2);
        assert!(seam_top < 0.12 && seam_bot > 0.85, "u=0 seam altered: top={seam_top} bot={seam_bot}");
        // Far-right (u=56) opposing band must be softly nudged into readable contrast range.
        let far_top = ext.field[8 * EXT_FIELD_W + 56][0].powf(1.0 / 2.2);
        let far_bot = ext.field[56 * EXT_FIELD_W + 56][0].powf(1.0 / 2.2);
        let light_lyrics = ext.metrics.right_luma_srgb <= 0.52;
        if light_lyrics {
            assert!(far_bot <= 0.64, "white lyrics unreadable on far-right white band: {far_bot}");
        } else {
            assert!(far_top >= 0.36, "dark ink unreadable on far-right black band: {far_top}");
        }
    }

    #[test]
    fn cut_x_interior_column_matches_exact_visible_pixels() {
        // Review Focus #1: left 85% blue, right 15% red. At cut_x = 0.80 (e.g. 1272x843 / 16:9 motion),
        // u=0 must match blue (not offscreen red at x=1.0).
        let img = make_img(128, 128, |x, _y| {
            if x < 109 { [25, 70, 180, 255] } else { [220, 30, 30, 255] }
        });
        let grid = ExtensionWorkingGrid::from_rgba(&img);
        let ext = analyze_extension_from_grid(&grid, quantize_cut_x(0.80));
        let seam = ext.field[32 * EXT_FIELD_W];
        assert!(seam[2] > seam[0] * 3.0, "cut_x=0.80 sampled offscreen red instead of blue: {seam:?}");
        let cut_1272 = compute_visible_cut_x(1272.0, 843.0, 1000.0, 1000.0, 0.52);
        assert!(cut_1272 > 0.82 && cut_1272 < 0.96, "unexpected 1272x843 cut_x: {cut_1272}");
        let cut_1080 = compute_visible_cut_x(1920.0, 1080.0, 1000.0, 1000.0, 0.52);
        assert!(quantize_cut_x(cut_1080) >= 0.999, "16:9 + 1:1 should snap to 1.0: {cut_1080}");
    }

    #[test]
    fn degenerate_tiny_and_transparent_covers_do_not_panic_or_nan() {
        // Review Focus #4: 1x1, extreme aspect, and alpha=0 inputs never panic or emit NaN/Inf.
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
}
```

- [ ] **Step 2: Run unit tests to verify they fail**

Run: `cargo test --manifest-path native/Cargo.toml -p oly-render background::extension::tests`
Expected: FAIL (stub returns zeroed defaults; assertions fail).

- [ ] **Step 3: Implement `oly-render/src/background/extension.rs`**

Implement the spec's 5-stage pure-Rust pipeline cleanly:
1. `ExtensionWorkingGrid::from_rgba` (128×128 box-downsampled linear RGB + sRGB grain residual measurement on `8×8` low-gradient tiles, storing `grain_strength` and `bottom_left` / `bottom_center` luma+contrast).
2. `detect_straight_border_inset` (only when `cut_x >= 0.96`; scans outer `2..8` columns for a straight vertical step spanning `>= 65%` of height; default `0.015`).
3. Per-row right-edge extraction (`64` bands across `[x_edge - 0.14, x_edge]`): compute central-difference gradient `g` + `5×5` bimodal sticker weight (`max_luma - min_luma > 0.55` with high local gradient density), gradient-suppressed weighted trimmed-mean `edge_rgb[y]`, row `clutter[y]`, and localized sticker-band repair (`<= 18%` height surrounded by clean `clutter < 0.20` rows). Also extract symmetric `left_edge_rgb[64]` for Centered Extended wings.
4. Directional stratified `64×64` field synthesis: lock clean rows (`clutter < 0.25`) to `edge_rgb[y]`; compute cluttered-row `anchor_rgb[y]` via low-gradient band sampling + **one-way clean→cluttered vertical diffusion** (zero bleed from cluttered rows into clean rows); populate `u = 0..63` relaxing toward `anchor_rgb[y]` faster on high clutter; apply distance-progressive anisotropic Gaussian blur (`sigma_v(u) <= 4.5 + 3.5 * clutter[y]` rows); apply mid-grey `[0.45, 0.55]` gentle nudge (`<= ±9%` over `u = 0.12..0.80`) and extreme split-polarity far-right guard (`u ∈ [0.14, 0.85]`, `0%` at `u = 0`, keeping readable `<= 0.60` for white lyrics or `>= 0.40` for dark ink).
5. Derive `seam_lut[y] = [clutter, feather_w, seam_end_bias, dof_mix]`, `right_ink_rgb` (cover-tinted deep charcoal clamped to `sRGB luma <= 0.14`), `drift_allowance`, `compute_visible_cut_x` (exact mirror of `fusion.hlsl` framing), `quantize_cut_x`, `analyze_extension_fast`, and `blend_extensions`.

- [ ] **Step 4: Run tests to verify all 10 extension tests pass**

Run: `cargo test --manifest-path native/Cargo.toml -p oly-render background::extension::tests`
Expected: PASS (10 passed, 0 failed).

- [ ] **Step 5: Commit**

```powershell
git add native/crates/oly-render/src/background/extension.rs native/crates/oly-render/src/background/mod.rs
git commit -m "feat(oly-render): add content-aware cover edge analyzer and stratified extension field"
```

---

### Task 2: Motion Extension Smoother, 112-Byte `PosterBlendParams`, & `StagePolaritySmoother`

**Files:**
- Modify: `native/crates/oly-render/src/background/fusion.rs:1-682`

**Interfaces:**
- Consumes: `ExtensionAnalysis`, `ExtensionMetrics`, `analyze_extension_fast` from `super::extension`
- Produces:
  - `PosterBlendParams` (`112` bytes, adds `pub ext_style: [f32; 4]`, `pub fn to_bytes(self) -> [u8; 112]`)
  - `pub struct MotionExtensionSync` (`reset()`, `ingest_frame(t_ms: f64, dt_ms: f64, frame: &RgbaImage, cut_x: f32) -> &ExtensionAnalysis`, `current(&self) -> Option<&ExtensionAnalysis>`)
  - `pub struct StagePolarity` (`lyrics_light_t: f32`, `lyrics_ink_rgb: [f32; 3]`, `bottom_light_t: f32`, `bottom_scrim_need: f32`, `top_right_light_t: f32`) with `Default` (dark stage / white ink) and `pub fn quantized(self) -> Self` (`1/255` quantization)
  - `pub struct StagePolaritySmoother` (`step(dt_ms: f64, is_motion: bool, extended_gate: f32, center_t: f32, metrics: Option<&ExtensionMetrics>) -> StagePolarity`, `is_animating(&self) -> bool`, `current(&self) -> StagePolarity`, `snap(&mut self, extended_gate: f32, center_t: f32, metrics: Option<&ExtensionMetrics>)`)

- [ ] **Step 1: Write failing unit tests in `native/crates/oly-render/src/background/fusion.rs`**

Update `poster_blend_params_is_16_byte_aligned` to assert `112` bytes, and add 4 focused tests:
- `stage_polarity_hysteresis_prevents_strobing_and_relaxes_when_disabled`: feed oscillating `right_luma_srgb` (`0.50 <-> 0.54`, inside `[0.46, 0.56]` hysteresis band) -> zero polarity flip; then push `0.90` -> smoothly transitions to `lyrics_light_t == 1.0` & dark ink (`luma <= 0.14`); then set `extended_gate = 0.0` (Review Focus #5: Classic / `fusionStyle = "fusion"` fallback) -> smoothly relaxes to `lyrics_light_t == 0.0` & pure white `[1.0, 1.0, 1.0]`.
- `stage_polarity_quantized_settles_to_exact_steady_state`: step `StagePolaritySmoother` for 2 seconds -> assert `is_animating() == false` and `quantized()` stabilizes to exact target (`0.0` or `1.0`) with zero drift (Review Focus #3).
- `stage_polarity_bottom_scrim_zero_on_clean_white_and_active_on_busy_bottom`: assert `bottom_scrim_need == 0.0` when `bottom_left_contrast = 0.05` and `> 0.7` when `0.30`; assert `center_t = 1.0` switches to `bottom_center_luma_srgb` / `bottom_center_contrast`.
- `motion_extension_sync_damps_fast_cuts_smoothly`: alternate black and white `64×64` motion frames every `120 ms` -> assert single-step field delta `< 0.30` (smooth liquid damping, Review Focus #2).

- [ ] **Step 2: Run tests to verify they fail**

Run: `cargo test --manifest-path native/Cargo.toml -p oly-render background::fusion::tests`
Expected: FAIL (missing `ext_style`, `StagePolarity`, `StagePolaritySmoother`, `MotionExtensionSync`).

- [ ] **Step 3: Implement `PosterBlendParams` expansion, `MotionExtensionSync`, `StagePolarity`, and `StagePolaritySmoother` in `fusion.rs`**

Use exact spec hysteresis thresholds (`right > 0.56 / < 0.46`, `bottom > 0.58 / < 0.48`, `top_right > 0.56 / < 0.46`), `tau = 260 ms` static / `600 ms` motion, snap-to-target epsilon `0.002` so `is_animating()` cleanly becomes `false` at rest, and `MotionExtensionSync` exponential smoothing (`tau_field = 500 ms`, `tau_lut = 650 ms`, `tau_metrics = 550 ms`). Also update any existing `PosterBlendParams` literal in `oly-gpui-app/src/player/scene/tick.rs` temporarily (or pass `ext_style: [0.0; 4]`) only if needed for workspace compilation—better: keep Task 2 strictly scoped to `oly-render` tests first.

- [ ] **Step 4: Run `oly-render` fusion tests**

Run: `cargo test --manifest-path native/Cargo.toml -p oly-render background::fusion::tests`
Expected: PASS (all existing + 4 new tests pass; note `fusion_shader_compiles` still passes because cbuffer growth happens in Task 3).

- [ ] **Step 5: Commit**

```powershell
git add native/crates/oly-render/src/background/fusion.rs
git commit -m "feat(oly-render): add StagePolaritySmoother, MotionExtensionSync, and 112-byte PosterBlendParams"
```

---

### Task 3: Unified GPU Compositor & Seamless Outward Extension Shader (`fusion.hlsl` + `fusion_gpu`)

**Files:**
- Modify: `native/crates/oly-render/shaders/fusion.hlsl:1-613`
- Modify: `native/crates/oly-render/src/background/fusion_gpu/support.rs:500-616`
- Modify: `native/crates/oly-render/src/background/fusion_gpu/mod.rs:1-467`
- Modify: `native/crates/oly-render/build.rs:45-70` (verify all compiled entry points match `fusion.hlsl`)

**Interfaces:**
- Consumes: `ExtensionAnalysis`, `blend_extensions`, `EXT_FIELD_W`, `EXT_FIELD_H`, `PosterBlendParams` (`112` bytes)
- Produces:
  - `FusionCompositor::upload_extension(&mut self, ext: &ExtensionAnalysis)`
  - `FusionCompositor::upload_extension_blended(&mut self, a: &ExtensionAnalysis, b: &ExtensionAnalysis, alpha: f32)`
  - `FusionCompositor::has_extension(&self) -> bool`
  - `FusionCompositor::render(...)` (same signature, now binds `t3 = ext_field`, `t4 = ext_mid (192x108 bokeh)`, `t5 = seam_lut`, `t6 = left_edge` in landscape Extended mode; portrait mode untouched; `fusionStyle = "fusion"` uses `t_bg` in both side and centered modes)

- [ ] **Step 1: Add GPU integration test in `native/crates/oly-render/src/background/fusion_gpu/mod.rs` verifying Extended v2 output pixels**

Add `#[cfg(all(test, target_os = "windows"))] mod tests` testing `FusionCompositor` end-to-end on a real D3D11 device (reusing `D3D11CreateDevice` pattern from `background/gpu/tests.rs`):
1. Upload a pure-white studio cover (Archetype 5) + `analyze_extension(&img)` -> render `320×180` Extended Fusion (`ext_v2_active = 1.0`, `extended_mix = 1.0`) -> read back staging texture -> assert right-side lyrics region (`x = 260, y = 90`) has sRGB luminance `> 0.85` (zero grey wall!) and bottom-left (`x = 40, y = 160`) has luminance `> 0.85` (zero `bot_dissolve` brown smudge!).
2. Upload pure-black + cyan center cover (Archetype 6) + `analyze_extension(&img)` -> render -> assert right-side (`x = 260, y = 90`) max RGB `< 0.03` (zero cyan ghost fog!).
3. Upload *Don't Start Now* archetype (black top + colorful bottom) -> assert upper-right (`x = 260, y = 25`) max RGB `< 0.04` (zero upward bleed!).
4. Render `fusionStyle = "fusion"` Centered mode (`extended_mix = 0.0`, `center_t = 1.0`, `ext_v2_active = 0.0`) -> succeeds cleanly using `t_bg` without legacy `16×9` pyramid.

- [ ] **Step 2: Run GPU test to verify it fails**

Run: `cargo test --manifest-path native/Cargo.toml -p oly-render background::fusion_gpu::tests`
Expected: FAIL (`upload_extension` does not exist yet).

- [ ] **Step 3: Implement `support.rs`, `fusion_gpu/mod.rs`, and `shaders/fusion.hlsl`**

1. In `support.rs`: add `create_rgba32f_srv(device, width, height) -> Result<(ID3D11Texture2D, ID3D11ShaderResourceView)>` (`DXGI_FORMAT_R32G32B32A32_FLOAT`, `D3D11_USAGE_DEFAULT`, `D3D11_BIND_SHADER_RESOURCE`), and update `SavedState::srvs` from `[Option<...>; 4]` to `[Option<...>; 7]` so `t0..t6` are cleanly saved & restored!
2. In `fusion_gpu/mod.rs`:
   - Delete `EXT_MID_W/H`, `EXT_TINY_W/H`, `ext_mid_rtv/srv`, `ext_tiny_rtv/srv` and the legacy 6-pass landscape blur chain.
   - Add `ext_field_tex/srv` (`64×64`), `seam_lut_tex/srv` (`64×1`), `left_edge_tex/srv` (`64×1`), `has_extension: bool`, plus `upload_extension` / `upload_extension_blended` via `UpdateSubresource` (reusing a scratch `Vec<[f32; 4]>` to avoid per-frame allocations during crossfades!).
   - In `render`: when `!is_vertical && ext_v2_active > 0.5`, run only 3 fast `192×108` passes (`ps_ext_prep` aligned cover → `ps_ext_blur_h` → `ps_ext_blur_v`) into `ext_blur_a_srv` as `t4` (`t_ext_mid` medium optical bokeh), bind `t3 = ext_field_srv`, `t4 = ext_blur_a_srv`, `t5 = seam_lut_srv`, `t6 = left_edge_srv`. When `!is_vertical && ext_v2_active <= 0.5` (`fusionStyle = "fusion"`), skip all landscape `ext_*` passes completely!
3. In `shaders/fusion.hlsl`:
   - Add `float4 g_ext_style;` (`x: grain_strength, y: drift_allowance, z: edge_inset, w: ext_v2_active`) to `PosterBlendParams`.
   - Add `Texture2D t_seam_lut : register(t5);` and `Texture2D t_left_edge : register(t6);`.
   - Delete `extend_edge_uv` fold-back; in `ps_ext_prep` landscape branch sample aligned cover directly with edge-safe clamp (`saturate` inside `[edge_inset, 1 - edge_inset]`) for the `192×108` medium bokeh texture. Keep `extend_edge_uv_v` & portrait `ps_v_glass_prep` untouched.
   - In `ps_poster_blend` landscape branch:
     - When `ext_v2_active > 0.5`:
       - Skip `bot_dissolve` (`bot_dissolve = 0.0`) so bright cover bottoms stay 100% intact.
       - Read `seam = t_seam_lut.SampleLevel(s_linear, float2(i.uv.y, 0.5), 0)`.
       - Compute per-row `x_end_clean = min(x_tex_max, lyrics_x + 0.035)`, `x_end_clutter = min(lyrics_x + 0.010, x_tex_max)`, `x_end_r_side = lerp(x_end_clean, x_end_clutter, seam.b)`, `feather_w = clamp(seam.g, 0.025, 0.16)`, cosine-eased `t_seam`.
       - Sample `ext_lin = sample_bicubic_bspline(t_ext_field, float2(field_u, i.uv.y))` + subtle `drift_allowance`-gated breathing wave (`±3.5%`), bridge cluttered seam bell-curve `sin(t_seam * PI) * seam.a` through `t_ext_mid` (linearized), blend into `poster_srgb` without ANY `knee = 0.11` / `max_luma = 0.22` clamping, and apply matched film grain `(tpdf_ign(i.pos.xy * 0.75 + 11.3) * 0.65 + tpdf_ign(i.pos.xy + 37.1) * 0.35) * (grain_strength * 3.2 / 255.0) * t_seam`.
       - For Centered Extended (`center_t > 0.01`): right wing uses `t_ext_field` (`u` increasing rightward from cover right edge), left wing uses `t_left_edge` (`SampleLevel(s_linear, float2(i.uv.y, 0.5), 0)`) with matched grain & zero dark crushing.
       - Blend smoothly between `bg_velvet` and the new extended composition via `ext_t` so `Fusion <-> Extended` toggling animates seamlessly.
     - When `ext_v2_active <= 0.5` (`fusionStyle = "fusion"`): compose `poster_srgb` over `bg_velvet` (`t_bg` + Ambilight spill) in both side and centered modes (no `ext_wing_mix` dark-blurred wings).

- [ ] **Step 4: Run `oly-render` tests (including `fusion_shader_compiles` & new GPU pixel readback tests)**

Run: `cargo test --manifest-path native/Cargo.toml -p oly-render`
Expected: PASS (both `build.rs` `fxc.exe` precompilation and all `oly-render` unit + D3D11 tests pass).

- [ ] **Step 5: Commit**

```powershell
git add native/crates/oly-render/shaders/fusion.hlsl native/crates/oly-render/src/background/fusion_gpu/ native/crates/oly-render/build.rs
git commit -m "feat(oly-render): implement unified seamless outward extension shader and GPU compositor"
```

---

### Task 4: Adaptive Light/Dark Stage Polarity Wiring (`amll-lyrics-d3d11` + `oly-gpui-app`)

**Files:**
- Modify: `native/crates/amll-lyrics-d3d11/shaders/lyric_composite.hlsl:54-90`
- Modify: `native/crates/oly-gpui-app/src/player/scene/mod.rs:40-265, 490-570`
- Modify: `native/crates/oly-gpui-app/src/player/scene/tick.rs:280-592`
- Modify: `native/crates/oly-gpui-app/src/player/amll_bridge.rs:175-260, 440-520, 580-656`
- Modify: `native/crates/oly-gpui-app/src/player/view/types.rs:645-700`
- Modify: `native/crates/oly-gpui-app/src/player/view/render/mod.rs:250-300, 560-605, 1060-1120`
- Modify: `native/crates/oly-gpui-app/src/player/view/render/schedule.rs:120-165`
- Modify: `native/crates/oly-gpui-app/src/player/view/frame_paint/mod.rs:60-150`
- Modify: `native/crates/oly-gpui-app/src/player/view/frame_paint/stage.rs:445-520, 775-895`
- Modify: `native/crates/oly-gpui-app/src/player/view/frame_paint/chrome_stage.rs:31-65, 185-230, 360-400, 860-925`

**Interfaces:**
- Consumes: `ExtensionWorkingGrid`, `ExtensionAnalysis`, `analyze_extension_from_grid`, `compute_visible_cut_x`, `quantize_cut_x`, `MotionExtensionSync`, `StagePolarity`, `StagePolaritySmoother`, `FusionCompositor::upload_extension(_blended)`
- Produces:
  - `Cover::ext_grid: Arc<ExtensionWorkingGrid>` and `Cover::ext_default: Arc<ExtensionAnalysis>` (computed in `decode_cover` off UI thread)
  - `PlayerScene::stage_polarity(&self) -> StagePolarity` and `PlayerScene::is_polarity_animating(&self) -> bool`
  - `Plan::stage_polarity: StagePolarity` and `Plan::extended_mix: f32`

- [ ] **Step 1: Add failing tests in `amll_bridge.rs` (and verify `amll-lyrics-d3d11` bloom test)**

In `native/crates/oly-gpui-app/src/player/amll_bridge.rs`:
- `build_style_and_motion_applies_dark_ink_and_alpha_floors_on_light_stage`: construct `StagePolarity { lyrics_light_t: 1.0, lyrics_ink_rgb: [0.11, 0.10, 0.12], .. }` -> assert `style.text_rgb == [0.11, 0.10, 0.12]`, `style.inactive_alpha >= 0.38`, `style.unlit_active_alpha >= 0.42`, `style.trans_inactive_alpha >= 0.36`.
- `build_style_and_motion_uses_white_ink_when_light_t_zero`: default `StagePolarity` -> assert `style.text_rgb == [1.0, 1.0, 1.0]` and exact original Display alphas (Review Focus #5).

- [ ] **Step 2: Run `oly-gpui-app` `amll_bridge` test to verify it fails**

Run: `cargo test --manifest-path native/Cargo.toml -p oly-gpui-app amll_bridge::tests`
Expected: FAIL (missing `StagePolarity` argument on `build_style_and_motion`).

- [ ] **Step 3: Wire AMLL dark-ink bloom gate, `PlayerScene` extension + polarity lifecycle, and GPUI paint stages**

1. **`amll-lyrics-d3d11/shaders/lyric_composite.hlsl`**: compute `float ink_luma = dot(base_rgb, float3(0.2126, 0.7152, 0.0722)); float dark_ink_bloom_gate = smoothstep(0.22, 0.58, ink_luma);` and multiply `ba` by `dark_ink_bloom_gate`.
2. **`scene/mod.rs` & `scene/tick.rs`**:
   - In `decode_cover`: compute `ext_grid = Arc::new(ExtensionWorkingGrid::from_rgba(&rgba))` and `ext_default = Arc::new(analyze_extension_from_grid(&ext_grid, 1.0))` on the worker thread.
   - On `PlayerScene`: store `static_ext_grid`, `static_ext_default`, `cached_cut_ext: Option<((usize, u64), u32, Arc<ExtensionAnalysis>)>`, `prev_ext_analysis: Option<Arc<ExtensionAnalysis>>`, `motion_ext_sync: MotionExtensionSync`, `polarity_smoother: StagePolaritySmoother`, `last_uploaded_ext_key`, and update `FusionCacheKey::params_key: [u8; 112]` (plus `ext_cut_q: u32` & `motion_ext_gen: u64`).
   - In `tick_video_color_sync`: feed `self.motion_ext_sync.ingest_frame(now_ms, dt, &frame_img, live_cut_x)`.
   - In `tick_fusion`:
     - Compute `cut_x_q = quantize_cut_x(compute_visible_cut_x(out_w, out_h, poster_a_w, poster_a_h, lyrics_x))`.
     - Resolve active `ExtensionAnalysis` (zero-work `ext_default` when `cut_x_q >= 0.999`, otherwise `~1.5 ms` cached `analyze_extension_from_grid`; during `cover_fade` or `motion_alpha` crossfade, call `comp.upload_extension_blended(...)`).
     - Set `params.ext_style = [metrics.grain_strength, metrics.drift_allowance, metrics.edge_inset_x, if is_landscape_extended { 1.0 } else { 0.0 }]`.
     - Step `self.polarity_smoother.step(dt_ms, is_motion, extended_gate, center_t, active_metrics)` where `extended_gate = if is_vertical { 0.0 } else { fusion_mix * extended_mix }` (snapping on frame 0 / `capture_rgba`).
     - In `tick_fusion`'s early return when `!fusion_cfg.enabled`: also step `polarity_smoother` with `extended_gate = 0.0` so Classic mode cleanly returns to white ink!
3. **`amll_bridge.rs` & `view/render/{mod.rs, schedule.rs}`**:
   - Pass `scene.stage_polarity().quantized()` into `amll.sync_and_render(...)` and `Plan`.
   - Apply `text_rgb` and light-background alpha floors (`inactive >= 0.38`, `unlit_active >= 0.42`, `trans_inactive >= 0.36`, lerped by `lyrics_light_t`) inside `build_style_and_motion`.
   - Keep `schedule.rs` waking frames while `scene.is_polarity_animating()`.
4. **`frame_paint/{mod.rs, stage.rs, chrome_stage.rs}`**:
   - `stage.rs` (`paint_cover_meta`):
     - In `Mode::Window` with `fusion_mix > 0.01`: blend between legacy black bottom scrim (when `extended_mix < 0.5`) and smart polarity-aware scrim (when `extended_mix >= 0.5`: gated by `bottom_scrim_need.max(win_ctrl_a * 0.45)`, capped `<= 0.26`, using `0xFFFFFF` mist when `bottom_light_t > 0.5` and `0x000000` veil otherwise).
     - Paint bottom-left / centered title & artist with `lerp(white, dark_charcoal, bottom_light_t)` and drop-shadow scaled by `(1.0 - bottom_light_t)`.
     - In `paint_lyrics_column` empty-notice & classic fallback path: tint using `plan.stage_polarity.lyrics_ink_rgb`.
   - `chrome_stage.rs`:
     - In `paint_playbar_and_scrollbar` & `paint_transport`: in `Mode::Window` Extended Fusion, pass `stage_bottom_light = plan.stage_polarity.bottom_light_t > 0.5` into `chrome::set_light_theme(stage_bottom_light)` for the bare hover playbar/progress icons (resetting cleanly afterwards so floating glass cards still use `light_panel`).
     - In `paint_window_chrome`: set `chrome::set_light_theme(plan.stage_polarity.top_right_light_t > 0.5)` around the bare top-right `Pin / Min / Fullscreen / Close` icons when in `Mode::Window` Extended Fusion (resetting cleanly before the glass `mode_bar` capsule).

- [ ] **Step 4: Run workspace build and tests across `amll-lyrics-d3d11`, `oly-render`, and `oly-gpui-app`**

Run: `cargo test --manifest-path native/Cargo.toml -p amll-lyrics-d3d11 -p oly-render -p oly-gpui-app`
Expected: PASS (all existing + new polarity tests compile cleanly and pass).

- [ ] **Step 5: Commit**

```powershell
git add native/crates/amll-lyrics-d3d11/shaders/lyric_composite.hlsl native/crates/oly-gpui-app/src/
git commit -m "feat(oly-gpui-app): wire seamless extension pipeline and 3-zone adaptive stage polarity"
```

---

### Task 5: Offline D3D11 Visual Experiment Harness (`fusion_bench.rs`) & Empirical 6-Cover Verification

**Files:**
- Create: `native/crates/oly-gpui-app/examples/fusion_bench.rs`

**Interfaces:**
- Consumes: `oly_gpui_app::player::scene::decode_cover`, `oly_render::background::{extension, fusion, fusion_gpu, gpu}`
- Produces: standalone CLI `fusion_bench` rendering `1920×1080` and `1272×843` Extended Fusion PNGs + printing `ExtensionMetrics` & `StagePolarity` diagnostics per input image.

- [ ] **Step 1: Write `native/crates/oly-gpui-app/examples/fusion_bench.rs`**

Implement a concise, zero-GUI D3D11 runner (`<= 220` lines):
- CLI: `fusion_bench <out_dir> [--crop-left-square] [--size WxH] <image1> [image2 ...]`
- For each input image: optionally crops the left square (`H × H`, handy for extracting artwork directly from 16:9 screenshots), runs `ExtensionWorkingGrid::from_rgba` + `compute_visible_cut_x` + `analyze_extension_from_grid`, warms `BackgroundRenderer`, uploads cover & extension to `FusionCompositor`, renders full resolution (`1920×1080` default, or `--size 1272x843`), reads back the BGRA8 output texture, overlays a small swatch bar/simulated lyric contrast lines in the exact `StagePolarity` ink color (if `--overlay-swatch` is set), saves `<name>_1920x1080.png`, and prints a clean one-line summary of `cut_x`, `edge_inset_x`, `right_luma_srgb`, `bottom_left_luma_srgb`, `bottom_left_contrast`, `grain_strength`, `drift_allowance`, `max_clutter`, and chosen `lyrics_ink` / `bottom_ink`.

- [ ] **Step 2: Run `fusion_bench` on all 6 user-uploaded reference covers (at `1920×1080` and `1272×843`)**

Run:
```powershell
cargo run --manifest-path native/Cargo.toml -p oly-gpui-app --example fusion_bench -- .tmp/fusion_bench --crop-left-square <6 uploaded jpg paths>
```
Expected: Exits 0, writes 6 rendered PNGs to `.tmp/fusion_bench/` (ignored by `.gitignore`), and prints metrics confirming:
- Image 1 (*drop dead*): badge row low clutter, sky extends cleanly, adaptive ink chosen;
- Image 2 (*Ride*): gradient + grain preserved;
- Image 3 (*Make It All Better*): dark-top / pale-bottom preserved;
- Image 4 (*Don't Start Now*): upper-right black sky pure black, lower-right smoothly softened;
- Image 5 (*Blowing Smoke*): clean white rightward extension + dark ink polarity + zero bottom-left smudge;
- Image 6 (*Bobby*): pure jet-black rightward extension + zero cyan fog.

- [ ] **Step 3: Inspect the rendered PNGs (via fresh image-inspection subagent or direct check within token budget) and calibrate any empirical threshold constants if visual artifacts appear**

If any of the 6 rendered outputs shows visible seam artifacts, sticker bleed, excessive/insufficient grain, or awkward ink threshold, tune the constants in `extension.rs` / `fusion.hlsl`, re-run `cargo test` + `fusion_bench`, and confirm clean visual parity.

- [ ] **Step 4: Run full verification suite and commit**

Run: `cargo test --manifest-path native/Cargo.toml -p oly-render -p amll-lyrics-d3d11 -p oly-gpui-app`
Expected: PASS (0 failures).

```powershell
git add native/crates/oly-gpui-app/examples/fusion_bench.rs
git commit -m "chore(oly-gpui-app): add offline D3D11 fusion_bench harness for real-cover visual experiments"
```
