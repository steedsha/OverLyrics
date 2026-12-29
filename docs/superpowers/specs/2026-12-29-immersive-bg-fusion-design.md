# Design: Content-Aware Seamless Cover Extension & Adaptive Stage Polarity (Landscape Extended Fusion)

**Date:** 2026-12-29  
**Branch:** `exp/immersive-bg`  
**Status:** Draft (pending builder check & user approval)

## 1. Intent & Why

OverLyrics's landscape **Extended Fusion** mode (`coverLayout = "fusion"`, `fusionStyle = "extended"`) currently composites the album cover on the left half of the window and dissolves its right ~30% into a heavily blurred, luminance-crushed backdrop. On uniform dark/mid-tone covers (e.g. *Submarine*, *Make It All Better*) this looks cohesive, but on challenging covers it hits a hard visual ceiling:

1. **Inward fold-back sampling (`extend_edge_uv`)**: For `x > 1.0`, `fusion.hlsl` reflects UV inward to `x ≈ 0.42` and pulls `y` 38% toward `0.5`. This drags centered foreground subjects into clean right-edge backdrops (pulling a glowing cyan face into pure black on *Bobby*, pink shirt/red headrest into pitch-black night sky on *Don't Start Now*, and brown hair/skin into pure white studio paper on *Blowing Smoke*).
2. **Isotropic `16×9` blur mush & missing mid-scale transition**: Downsampling landscape extended buffers to `16×9` with a 13-tap Gaussian destroys vertical stratification (merging black sky with red car interior into maroon soup), and landscape mode binds the same over-blurred texture to both texture slots with no intermediate optical bokeh bridge.
3. **Hard right-side luminance crushing**: To guarantee white lyrics (`text_rgb = [1, 1, 1]`), `fusion.hlsl` applies `knee = 0.11` and `max_luma = 0.22` to the right canvas while leaving the left cover at 100% brightness—creating an unmistakable vertical grey wall on pure-white covers (*Blowing Smoke*) and dimming bright skies (*drop dead*).
4. **Curtain overlay eating into the artwork**: The feather mask starts ~28–30% inside the cover along a straight vertical line (`x_start_side`), literally draping translucent grey fog across artwork details like top-right Parental Advisory badges (*drop dead*). Additionally, `bot_dissolve` + an unconditional black bottom gradient in `stage.rs` paint a muddy brown/grey smudge across the bottom of white studio covers.

**Core principle:** **Never veil or cover the artwork ("不应该盖在上面，而是真正的融入").** Keep the cover crisp and intact, genuinely extend its real background outward from its right edge, preserve vertical structure and photographic texture, and adapt lyrics/caption/chrome text polarity to the actual rendered background.

## 2. Goals, Non-Goals & Anti-Goals

### Goals
- **Seamless outward spatial extension** for landscape Extended Fusion across all 6 reference archetypes:
  1. *Bright sky + top-right sticker* (*drop dead*): sticker stays 100% uncovered; sticker pixels are rejected from edge sampling; sky continues cleanly without a vertical dimming curtain.
  2. *Smooth atmospheric gradient + film grain* (*Ride*): vertical gradient and subtle photographic grain continue seamlessly.
  3. *Dark-top / light-bottom portrait* (*Make It All Better*): vertical stratification preserved; soft lower-right transition.
  4. *Cropped foreground subject + high-contrast vertical stratification* (*Don't Start Now*): upper pitch-black sky continues pure black with zero upward bleed; only the cluttered lower foreground segment gets a localized, organic optical-bokeh dissolution into dark ambient tone.
  5. *Pure white studio backdrop* (*Blowing Smoke*): clean white studio backdrop extends seamlessly rightward; lyrics, bottom-left title/artist, and hover controls switch to crisp dark ink; zero grey wall and zero bottom-left smudge.
  6. *Pure black void + glowing center subject* (*Bobby*): pure deep black continues cleanly rightward with zero cyan fog dragged from the center.
- **Unified GPU compositor** shared by both static covers (high-precision off-thread CPU edge/field analysis) and live motion covers (real-time lightweight updates from the existing 64×64 async `VideoFrameSampler`).
- **Zero external ML/ONNX dependencies** and zero UI-thread stalls during track switching.

### Non-Goals
- Generative AI outpainting (inventing missing car doors, limbs, or scene geometry).
- Redesigning Classic rounded-card layout (`coverLayout = "classic"`), Portrait Lyrics Fusion (`is_vertical`), `fusionStyle = "fusion"` (the `am_bg` flow-light style), Mini/Album compact modes, or Desktop Lyrics.
- Adding new user-facing settings toggles for internal extension parameters (existing `coverLayout` / `fusionStyle` controls remain unchanged).

### Anti-Goals (Failure Modes)
- Any grey curtain or dimming veil eating into clean parts of the cover interior (e.g., half-covering corner stickers).
- Horizontal barcoding/streaking across the right half when a bright foreground object (e.g., white glove) touches the right border.
- Upward chromatic bleed from lower foreground subjects into clean dark skies above.
- Muddy dark bloom halos around dark-ink lyrics on bright backgrounds.
- Polarity strobing/flickering on fast-cut motion covers or rapid track changes.
- 8-bit gradient banding on smooth extended backdrops.
- Breaking 240 Hz idle cache stability (`FusionCacheKey` must not bust when nothing visibly changed).

## 3. Constraints

- **Platform & Shaders**: Pure Rust + Windows D3D11 (`vs_4_1` / `ps_4_1`). Every new/edited HLSL entry point must compile under both `build.rs` (`fxc.exe /O3 /Ges`) and runtime `D3DCompile`.
- **Performance Budgets**:
  - Static cover CPU analysis inside `decode_cover` (off UI thread in `artwork-live` / `hd-cover-live`): target `<= 15 ms` on a `128×128` linear-RGB working grid.
  - Motion cover periodic update (inside the existing `120 ms` `VideoFrameSampler` cadence, `64×64` frame): target `<= 1 ms` CPU.
  - Extra GPU VRAM: `<= 256 KB` (two tiny `64×64` RGBA16F field textures + `64×1` RGBA32F seam LUTs for current/previous cover crossfade, plus reusing existing `192×108` `ext_blur_a/b` targets for the medium optical bokeh bridge).
- **Color Precision**: Intermediate extension fields stay in linear `R16G16B16A16_FLOAT`; final output honors both SDR BGRA8 (with 1-LSB TPDF IGN dither) and HDR RGBA16F (`hdr_16f` skips 8-bit dither).
- **Compatibility**: Must support static↔motion fade (`motion_alpha`), track-to-track crossfade (`poster_b_alpha`), Classic↔Fusion transitions (`fusion_mix`), Extended↔Fusion style transitions (`extended_mix`), and Centered mode (`center_t -> 1`).

## 4. Approaches Considered

| Approach | Summary | Trade-offs | Decision |
|---|---|---|---|
| **1. Pure Real-Time GPU Extension** | Replace `extend_edge_uv` fold-back with direct right-edge sampling + anisotropic blur pyramid + adaptive ink polarity. | Zero CPU analysis; unified for static & motion. Weak at rejecting high-contrast corner stickers (Parental Advisory) and separating cropped foreground objects (glove/car) from clean sky rows. | Used as the real-time GPU foundation inside Approach 2. |
| **2. Hybrid Content-Aware Modeling + Unified GPU Optical Base** | Off-thread Rust analyzer extracts border-safe, sticker-free per-row background, foreground clutter score, 2D stratified extension field, film grain level, and zone polarities; feeds a unified GPU compositor (static gets full `128×128` analysis, motion streams fast `64×64` updates into the same GPU textures). | Zero ML deps/bloat, `<15 ms` async analysis, solves all 6 archetypes cleanly including stickers, pure white/black, grain matching, and localized foreground DoF; does not hallucinate missing object geometry. | **Selected** (explicitly chosen by user). |
| **3. Generative AI Outpainting** | Local diffusion model or cloud API extends 1:1 artwork to 16:9. | Only way to literally draw missing car parts on *Don't Start Now*, but requires GB-scale weights/VRAM or network cost, multi-second track latency, no motion cover support, and unstable artifacts. | Rejected. |
| **4. Foreground Cutout + Backdrop Fill** | Local ONNX segmentation separates subject from background. | Fragile on underwater hair (*Ride*) and glowing motion blur (*Bobby*), fails when subject touches border (*Don't Start Now*), adds heavy runtime deps. | Rejected. |

## 5. Architecture & Design

The system splits cleanly into three decoupled layers plus a visual verification harness:

```
Static Cover Bytes (artwork-live)          Motion Cover Frame (120ms VideoFrameSampler)
        │                                                  │
        ▼ (~5–15ms, 128×128 grid)                          ▼ (~0.3ms, 64×64 grid + EMA)
  oly-render::background::extension::analyze_extension  (pure Rust, GPU-free, unit-tested)
        │                                                  │
        ├─► ext_field  (64×64 R16G16B16A16_FLOAT linear RGB extended canvas)
        ├─► seam_lut   (64×1  R32G32B32A32_FLOAT per-row clutter/feather/bias/dof)
        └─► ExtensionMetrics (right/top-right/bottom-left luma, contrast, ink RGB, grain, drift)
                 │                                                  │
                 ▼                                                  ▼
     FusionCompositor (fusion_gpu + fusion.hlsl)       StagePolaritySmoother (PlayerScene)
       • Sharp cover untouched on clean rows             • Hysteresis + temporal damping
       • Organic per-row seam & mid-bokeh on clutter     • AMLL LyricStyle.text_rgb + bloom gate
       • Anisotropic field + matched film grain          • Bottom-left caption ink & smart scrim
       • Zero hard luma cliff / zero bot_dissolve        • Top-right chrome light_panel flag
```

### 5.1 Module A: Content-Aware Edge & Field Analyzer (`oly-render/src/background/extension.rs`)

Pure Rust, zero Win32/D3D11 dependencies, fully unit-testable.

#### Data Structures
- **`ExtensionWorkingGrid`**:
  - Compact `128×128` box-downsampled linear-RGB cover (`~192 KB`), stored on `Cover` alongside the default `cut_x = 1.0` `ExtensionAnalysis` computed off-thread in `decode_cover`.
  - Why: On `16:9` / ultrawide windows with `1:1` covers (`cut_x >= 0.96`), `PlayerScene` uses the `decode_cover` analysis directly with zero extra work. On narrower windows (e.g., default `1272×843`, where a full-height `1:1` cover reaches `x_tex_max ≈ 0.62 > lyrics_x`) or `16:9` widescreen covers (`x_tex_max ≈ 0.78`), the actual visible cut column at `min(x_tex_max, lyrics_x + 0.03)` lies at `puv.x = cut_x < 1.0`. `PlayerScene` quantizes `cut_x` to `0.04` steps in `[0.56, 1.0]` and runs `analyze_extension_from_grid(&working_grid, cut_x_q)` in `~1.5 ms` once per `(cover_sig, cut_x_q)`, caching the result—guaranteeing **zero color jump** at `u = 0` without cropping/letterboxing cover framing and without re-running on every resize pixel.
- **`ExtensionAnalysis`**:
  - `cut_x: f32` (the cover UV column `∈ [0.56, 1.0]` from which the right extension was synthesized)
  - `field_w: u32` (`64`), `field_h: u32` (`64`)
  - `field_rgba16f: Vec<[f32; 4]>` — linear-RGB extended right canvas covering `u ∈ [0, 1]` (distance rightward from `cut_x`) × `y ∈ [0, 1]`. Channel `a` stores local vertical stability / clean-background confidence.
  - `left_edge_rgb: [[f32; 4]; 64]` — symmetric left-edge linear-RGB profile (with left-side border/sticker rejection) used for the left wing only when `center_t > 0` in Centered Extended mode.
  - `seam_lut: [[f32; 4]; 64]` — indexed by `y ∈ [0, 1]`:
    - `[0]`: `clutter[y] ∈ [0.0, 1.0]`
    - `[1]`: `feather_w[y]` (normalized window-UV width of transition: `0.025..0.04` when `clutter ≈ 0`, up to `0.11..0.14` when `clutter → 1`)
    - `[2]`: `seam_end_bias[y] ∈ [0.0, 1.0]` (`0.0` ends at `min(x_tex_max, lyrics_x + 0.035)` so clean rows and top-right badges stay uncovered without colliding with lyrics; `1.0` pulls end inward to `min(lyrics_x + 0.010, x_tex_max)` so sharp foreground subjects clear the lyrics column)
    - `[3]`: `dof_mix[y] ∈ [0.0, 1.0]` (strength of the mid-scale `192×108` optical bokeh bridge across the seam)
  - `metrics: ExtensionMetrics`:
    - `edge_inset_x: f32` (`0.01..0.06`, applied only when `cut_x >= 0.96` so interior cuts never inset artificially)
    - `right_luma_srgb: f32` (mean perceived sRGB luminance of `field` in lyrics zone `u ∈ [0.15, 0.92], y ∈ [0.15, 0.85]`)
    - `right_ink_rgb: [f32; 3]` (refined sRGB dark ink color for light backgrounds: deep charcoal `[0.10, 0.10, 0.12]` tinted ~15% toward the cover's darkened dominant hue, clamped to `luma <= 0.14` for crisp WCAG contrast)
    - `top_right_luma_srgb: f32` (`u ∈ [0.45, 0.98], y ∈ [0.0, 0.14]`)
    - `bottom_left_luma_srgb: f32` (perceived sRGB luminance in the cover's lower-left title region `x ∈ [0.05, 0.45], y ∈ [0.74, 0.96]`)
    - `bottom_left_contrast: f32` (local luminance standard deviation + p90-p10 spread in that same lower-left title region, `0.0..1.0`)
    - `bottom_center_luma_srgb: f32` & `bottom_center_contrast: f32` (lower-center caption region `x ∈ [0.25, 0.75], y ∈ [0.74, 0.96]`, used when `center_t -> 1`)
    - `grain_strength: f32` (`0.0..1.0`, measured high-frequency noise floor inside low-gradient background regions)
    - `drift_allowance: f32` (`0.0..1.0`, near `0.0` on solid pure-black or pure-white backdrops, up to `1.0` on chromatic/textured atmospheric backdrops)

#### Analysis Pipeline (`analyze_extension_from_grid(grid: &ExtensionWorkingGrid, cut_x: f32) -> ExtensionAnalysis`)
1. **Working Grid**: Box-downsample `img` once to `128×128` linear RGB (`ExtensionWorkingGrid`); for `64×64` motion frames, operate directly at `64×64` in `analyze_extension_fast(img, cut_x)` using the live frame's exact `cut_x`.
2. **Straight Outer Frame / Border Detection (`edge_inset_x`)**:
   - When `cut_x >= 0.96`, inspect columns `x = W-1` inward to `W - 8` (`~6%`). Compute column-wise horizontal step gradient `|\bar{I}(x) - \bar{I}(x-1)|` and fraction of rows sharing a sharp vertical step.
   - Advance `edge_inset_x` past a detected frame ONLY when a straight step spans `>= 65%` of cover height (catches Polaroid frames / black pillarboxes while leaving continuous white/black studio backdrops at the minimal `~1.5%` JPEG-ringing inset). Effective sampling edge is `x_edge = cut_x - edge_inset_x` (with `edge_inset_x = 0` when `cut_x < 0.96`).
3. **Sticker / Badge / Text Outlier Rejection & Per-Row Edge Extraction (`64` vertical bands)**:
   - Sampling band: right interior strip `[x_edge - 0.14, x_edge]` (width ~18 px on 128).
   - Compute per-pixel gradient magnitude `g(x, y)` and local 5×5 patch contrast `bimodal(x, y)` (flags high-contrast micro-patterns like black-and-white Parental Advisory labels where local `max_luma - min_luma > 0.55` and local gradient density is extreme).
   - Weight each pixel in row `y` by `w = exp(-k_g * g) * (1 - sticker_weight) * edge_proximity`.
   - Compute weighted trimmed-mean linear RGB `edge_rgb[y]` and row clutter score `clutter[y]`:
     - `clutter[y]` combines edge-column gradient energy, edge-band color variance, and horizontal discontinuity across `[x_edge - 0.10, x_edge]`.
   - **Localized Sticker Band Repair**: If a narrow vertical span (`<= 18%` of height) has high `sticker_weight` while adjacent rows immediately above and/or below are clean (`clutter < 0.20`), repair `edge_rgb[y]` by smooth interpolation from the adjacent clean rows and suppress `clutter[y]` on that span so the badge stays 100% crisp and never pollutes the sky beside it.
4. **Directional Stratified 2D Field Synthesis (`64×64` linear RGB)**:
   - Compute clean per-row far-right target `anchor_rgb[y]`:
     - On clean rows (`clutter[y] < 0.25`): `anchor_rgb[y] = edge_rgb[y]` (locked! Guarantees pure black sky stays pure black and pure white studio stays pure white).
     - On cluttered rows (`clutter[y] >= 0.25`, e.g., *Don't Start Now* lower right): compute a **clutter-suppressed ambient anchor** from the lowest-gradient / mid-dark background pixels in that vertical band (`x ∈ [max(0.50, x_edge - 0.35), x_edge]`) blended via **one-way clean-to-cluttered vertical diffusion** (clean neighboring rows diffuse into cluttered rows, while cluttered rows have near-zero diffusion weight *into* clean rows!). This prevents lower red/pink subjects from bleeding upward into a clean black night sky.
   - Fill `field(u, y)` for `u = 0..63`:
     - At `u = 0`: exact `edge_rgb[y]` (eliminates seam step).
     - Across `u ∈ (0, 1]`: smoothly relax from `edge_rgb[y]` toward `anchor_rgb[y]` (faster relaxation when `clutter[y]` is high so cropped bright gloves/objects dissolve quickly without horizontal streaking).
   - Apply **distance-progressive anisotropic Gaussian diffusion** across `field`:
     - Horizontal blur radius grows wide with `u` (eradicating vertical artifacts);
     - Vertical blur radius stays strictly bounded (`sigma_v(u) ∈ [0.8, 4.5 + 3.5 * clutter[y]]` rows on the 64-row grid, i.e., `<= 12%` of height), preserving horizon & sky/ground stratification.
   - **Localized Contrast Safety Guard (Zero Seam Cliff, Supports Uniform `LyricStyle.text_rgb`)**:
     - Because `amll-lyrics-d3d11` tints its `R8_UNORM` defocus pyramid with a single uniform `LyricStyle.text_rgb`, first determine the lyrics column's chosen polarity from mean `right_luma_srgb` (`light_bg = right_luma_srgb > 0.52`).
     - **Normal covers** (uniform dark, uniform bright/white, moderate gradient like *Ride* / *Make It All Better*): **zero luminance clamping**.
     - **Mid-grey dead-zone (`right_luma_srgb ∈ [0.45, 0.55]`)**: apply a gentle wide-area exposure nudge (`<= ±9%` linear multiplier ramping smoothly over `u = 0.12..0.80`, strictly `1.0` at `u = 0`).
     - **Extreme vertically split-polarity covers** (e.g., pure black top `sRGB < 0.20` + pure white bottom `sRGB > 0.78` on the right edge): softly ground/lift *only* the opposing-polarity vertical band gradually across `u ∈ [0.14, 0.85]` (strictly `0%` modification at `u = 0` so the cover seam stays seamless!) toward a soft readable ceiling/floor (`sRGB <= 0.60` when lyrics are white; `sRGB >= 0.40` when lyrics are dark ink) so scrolling lyrics never disappear in either half while keeping `amll-lyrics-d3d11`'s single-channel `R8_UNORM` pipeline unchanged.
5. **Grain & Drift Estimation**:
   - `grain_strength`: across clean low-gradient `8×8` tiles of the cover, compute median absolute deviation of high-pass residual `I - box3x3(I)` in sRGB; map `[0.003, 0.024] -> [0.0, 1.0]`. Digital solid white/black produces `0.0`.
   - `drift_allowance`: smoothstep on `(chroma_or_tonal_variance_of_right_field)` gated by `1 - is_pure_black_or_white`, so solid black (*Bobby*) and solid white (*Blowing Smoke*) stay dead-clean with zero phantom clouds, while atmospheric covers (*drop dead*, *Ride*, *Make It All Better*) retain subtle living movement.

### 5.2 Module B: Unified GPU Compositor (`oly-render/src/background/fusion_gpu` & `shaders/fusion.hlsl`)

#### Texture Slots & Resources
`FusionCompositor` owns two double-slot sets (current `A` and crossfade `B`) of tiny GPU textures:
- `ext_field_a / ext_field_b`: `64×64` `DXGI_FORMAT_R16G16B16A16_FLOAT` (`32 KB` each)
- `seam_lut_a / seam_lut_b`: `64×1` `DXGI_FORMAT_R32G32B32A32_FLOAT` (`1 KB` each)

Bindings in `ps_poster_blend`:
- `t0`: primary poster (`poster_a`)
- `t1`: live `BackgroundRenderer` present SRV (`t_bg`, still used by `fusionStyle = "fusion"` and smooth Classic↔Fusion transitions)
- `t2`: secondary crossfade poster (`poster_b`)
- `t3`: blended/active extended field (`t_ext_field` — in landscape Extended mode, this is the `64×64` synthesized linear field; in Portrait mode, retains `ext_v_deep_b_srv`)
- `t4`: mid-scale aligned optical bokeh (`t_ext_mid` — in landscape Extended mode, a lightweight `192×108` 2-pass H+V blur of the aligned cover **without** inward fold-back; in Portrait mode, retains `ext_v_mid_a_srv`)
- `t5`: `t_seam_lut` (`64×1` per-row seam parameters, blended smoothly during `poster_b_alpha` crossfade via a tiny extra bind or CPU-side lerp when uploading during crossfade; *builder call: bind `t_ext_field_b` / `t_seam_lut_b` or blend `A/B` in a tiny `64×64` GPU pass only while `poster_b_alpha ∈ (0.001, 0.999)` so track transitions stay 100% smooth and shader SRV slots stay clean*)

#### Constant Buffer Extension (`PosterBlendParams`)
Expand `PosterBlendParams` cleanly (keeping 16-byte alignment, e.g., `96 -> 112` bytes by adding one `float4 g_ext_style`):
- `g_ext_style = (grain_strength, drift_allowance, right_edge_inset, ext_v2_active)`
  - When `ext_v2_active > 0.5` (landscape Extended mode with valid analysis): runs the new seamless outward extension composer.
  - When `ext_v2_active <= 0.5` (`fusionStyle = "fusion"`, or Portrait mode): preserves existing behavior unchanged.

#### Landscape Extended Shader Path (`ps_poster_blend`, `!is_vertical && ext_t > 0.001`)
1. **Cover Framing (`puv_a`, `puv_b`)**:
   - Keep natural full-height framing (`stage_frac`), with `x_tex_max` as the true right boundary of the cover.
   - **Remove `bot_dissolve` completely when `ext_t > 0.5`** (no longer punching blurry brown holes into the bottom of bright covers!).
2. **Per-Row Organic Seam Mask**:
   - Sample `seam = t_seam_lut.SampleLevel(s_linear, float2(i.uv.y, 0.5), 0)`.
   - Compute row-local transition end & width:
     - `x_end_r(y) = lerp(x_tex_max, min(lyrics_x + 0.015, x_tex_max), seam.b)`
     - `feather_w(y) = clamp(seam.g, 0.025, 0.16)`
     - `t_raw = saturate((i.uv.x - (x_end_r(y) - feather_w(y))) / feather_w(y))`
     - `t_seam = 0.5 - 0.5 * cos(t_raw * PI)`
   - Notice: on clean rows (`seam.b ≈ 0, seam.g ≈ 0.03`), the cover stays **100% crisp and untouched up to `x_tex_max - 0.03`** (well to the right of top-right badges like Parental Advisory!). On cluttered foreground rows (`seam.b → 1, seam.g ≈ 0.12`), the transition gently curves inward to clear `lyrics_x`.
3. **Extended Field Sampling & Mid-Scale Optical Bokeh Bridge**:
   - Map window `i.uv.x` rightward from the seam start into `field_u = saturate((i.uv.x - seam_start_x) / max(1.0 - seam_start_x, 0.10))`.
   - Sample `ext_lin = sample_bicubic_bspline(t_ext_field, float2(field_u, i.uv.y))` (C2 smooth, zero bilinear Mach bands).
   - On cluttered rows (`seam.a > 0.01`), blend through `mid_lin` (`t_ext_mid`, pixel-aligned ~12px optical soft-focus) across the mid-transition bell curve `sin(t_seam * PI) * seam.a` so truncated foreground edges melt optically rather than hard-fading.
4. **Subtle Living Drift & Matched Film Grain**:
   - Multiply `ext_lin` by a subtle, slow drifting illumination wave (`±4%` max) + gentle audio beat breathing **gated by `drift_allowance`** (`0` on solid black/white).
   - Convert to sRGB, blend `lerp(poster_srgb, ext_srgb, t_seam * poster_vis_t)` (and blend with `bg_velvet` smoothly via `ext_t` so switching `Fusion <-> Extended` animates cleanly!).
   - Add fine photographic grain: `(tpdf_ign(i.pos.xy * 0.75 + 11.3) * 0.65 + tpdf_ign(i.pos.xy + 37.1) * 0.35) * (grain_strength * 3.2 / 255.0) * t_seam`, giving right-side extended space the same analog texture as left-side photography.
   - Apply final 1-LSB TPDF IGN dither on 8-bit SDR targets (skipped when `hdr_16f >= 0.5`).
5. **Centered Mode (`center_t -> 1`) & Clean Removal of Legacy `16×9` Landscape Blur Pyramid**:
   - In **`fusionStyle = "extended"`** (`extended_mix > 0.5`): when `center_t > 0.01` exposes left/right side wings, extend the right wing from `t_ext_field` and the left wing from the symmetric `left_edge_rgb` profile (zero fold-back, zero dark crushing), and drive bottom caption polarity from `lerp(bottom_left_luma_srgb, bottom_center_luma_srgb, center_t)`.
   - In **`fusionStyle = "fusion"`** (`extended_mix <= 0.5`): both side mode AND Centered mode fill the surrounding space with the live `am_bg` flow-light (`t_bg`), keeping dark-stage white controls consistent with the `"fusion"` ("融合流光") style identity. This lets us **completely remove** the legacy 6-pass `192→48→16→48→192` fold-back landscape blur pyramid (`ext_mid`, `ext_tiny`, `extend_edge_uv`) from `FusionCompositor` and `fusion.hlsl` while retaining `ext_blur_a/b` (`192×108`) solely for the lightweight 2-pass medium optical bokeh bridge!

#### Motion Cover Integration (`tick.rs` & `fusion.rs`)
- Extend `VideoColorSync` (or a sibling `MotionExtensionSync` inside `oly-render/src/background/fusion.rs`) to consume the existing `120 ms` `64×64` RGBA8 frames from `VideoFrameSampler`:
  - Run `analyze_extension_fast` (~0.3 ms) on each sampled frame.
  - Exponentially smooth the `64×64` linear field (`tau ≈ 500 ms`), `64×1` seam LUT (`tau ≈ 650 ms`), and `ExtensionMetrics` (`tau ≈ 550 ms`) so fast video cuts turn into liquid transitions without strobing.
  - Upload updated textures to `FusionCompositor` only when quantized delta exceeds threshold (preserving `FusionCacheKey` idle stability).

### 5.3 Module C: Adaptive Light / Dark Stage Polarity (`oly-gpui-app` + `amll-lyrics-d3d11`)

#### Polarity State & Hysteresis (`StagePolarity` in `PlayerScene`)
Computed per frame in `PlayerScene::tick` from the active cover's `ExtensionMetrics` (interpolated during `cover_fade` / `motion_alpha`, gated by `fusion_mix * extended_mix` so Classic mode and `fusionStyle = "fusion"` always relax cleanly to dark-stage / white-text `0.0`):

| Zone | Input Metric | Enter Light-Bg (Dark Ink) | Exit Light-Bg (White Ink) | Smoothing `tau` |
|---|---|---|---|---|
| **Right Lyrics** | `right_luma_srgb` | `> 0.56` | `< 0.46` | 260 ms static / 600 ms motion |
| **Bottom-Left Caption & Playbar** | `bottom_left_luma_srgb` | `> 0.58` | `< 0.48` | 260 ms static / 600 ms motion |
| **Top-Right Window Controls** | `top_right_luma_srgb` | `> 0.56` | `< 0.46` | 260 ms static / 600 ms motion |

Also expose:
- `lyrics_light_t: f32` (`0.0..1.0` smoothly eased from the hysteresis boolean)
- `lyrics_ink_rgb: [f32; 3]` (`lerp([1.0, 1.0, 1.0], right_ink_rgb, lyrics_light_t)`)
- `bottom_light_t: f32` (`0.0..1.0`)
- `bottom_scrim_need: f32` (`smoothstep(0.10, 0.28, bottom_left_contrast)` — `0.0` on clean white/black studio bottoms, `>0` only when high-contrast busy detail sits directly behind the title/artist)
- `top_right_light: bool` (`top_right_light_t > 0.5`)

Quantize `lyrics_light_t` and `lyrics_ink_rgb` to `1/255` before feeding `LyricStyle` so AMLL doesn't re-composite unnecessarily on idle frames.

#### Consumer Wiring
1. **AMLL Lyrics (`amll_bridge.rs` + `amll-lyrics-d3d11/shaders/lyric_composite.hlsl`)**:
   - `build_style_and_motion` accepts `StagePolarity` and sets:
     - `text_rgb = polarity.lyrics_ink_rgb`
     - Adjusts inactive/unlit/translation alphas slightly upward when `lyrics_light_t > 0.0` (e.g., `inactive_alpha` floor `0.38`, `unlit_active_alpha` floor `0.42`, `trans_inactive_alpha` floor `0.36` blended by `lyrics_light_t`) so light-background typography retains clear hierarchy without looking faint.
   - In `lyric_composite.hlsl`, gate bloom by ink brightness:
     `float ink_luma = dot(base_rgb, float3(0.2126, 0.7152, 0.0722));`
     `float dark_ink_bloom_gate = smoothstep(0.22, 0.58, ink_luma);`
     Multiply `ba` by `dark_ink_bloom_gate` so dark ink on white paper never gets a muddy dark shadow aura.
   - Classic GPUI fallback lyric text (when AMLL is disabled) uses the same `lyrics_ink_rgb` color.
2. **Bottom-Left Caption & Bottom Scrim (`frame_paint/stage.rs`)**:
   - Replace the unconditional dark bottom gradient scrim (`scrim_peak = 0.34..0.50`) in Extended Fusion mode:
     - On clean white or dark studio covers (`bottom_scrim_need ≈ 0`): **scrim alpha = 0** (clean edge-to-edge poster!).
     - Only when `bottom_scrim_need > 0.01` OR hover controls are visible over busy cover detail (`win_ctrl_a > 0.01`): paint a subtle localized bottom scrim matching polarity (soft dark veil for white ink, soft translucent light veil `0xFFFFFF` for dark ink, capped gently at `<= 0.26`).
   - Paint bottom-left title & artist using interpolated ink color (`lerp(white, dark_charcoal, bottom_light_t)`), fading drop-shadow alpha by `(1.0 - bottom_light_t)` so dark ink on white paper stays razor-crisp with zero dirty black shadow.
3. **Hover Playbar, Progress Bar & Top-Right Window Controls (`frame_paint/chrome_stage.rs`)**:
   - Pass `bottom_light_t > 0.5` into hover playbar/progress rendering (`chrome::set_light_theme(...)`).
   - Pass `top_right_light` into window caption controls (`pin / min / fullscreen / close`) so icons stay clearly visible against bright white/sky top-right backgrounds.

### 5.4 Visual Experiment & Verification Harness

1. **Deterministic Unit Tests (`oly-render/src/background/extension.rs`)**:
   - Synthetic test covers representing all 6 archetypes + Polaroid border:
     - Assert Parental Advisory sticker row is repaired to sky color with `clutter < 0.25` and `feather_w < 0.05`.
     - Assert *Bobby* (pure black + glowing cyan center) keeps `field` max RGB `< 0.02` across the entire right canvas (`drift_allowance < 0.05`).
     - Assert *Blowing Smoke* (pure white + center portrait) keeps `field` luminance `> 0.85`, `right_luma_srgb > 0.85`, `bottom_left_contrast < 0.10`, and zero brown bleed.
     - Assert *Don't Start Now* (black upper 40% + colorful cluttered lower 60% right edge) keeps upper-right `field` (`y < 0.35`) `< 0.03` (zero upward pink/red bleed!) while `clutter[y > 0.45] > 0.45` and `seam_end_bias[y > 0.45] > 0.5`.
     - Assert *Ride* (noisy underwater gradient) measures `grain_strength > 0.25` and preserves vertical dark-to-light gradient.
     - Assert Polaroid white border (`4%` frame) advances `edge_inset_x` cleanly past the frame without misclassifying a continuous white studio backdrop.
2. **Offline D3D11 Visual Render Example (`native/crates/oly-render/examples/fusion_bench.rs`)**:
   - Reads one or more cover images from CLI args, runs `analyze_extension` + real D3D11 `FusionCompositor`, and writes `1920×1080` PNG previews (plus prints computed `ExtensionMetrics` & polarity decisions) so we can iterate visually on real album covers in seconds without launching the full player.
3. **Existing Test & Shader Suite**:
   - Verify `fusion_shader_compiles`, `oly-render` tests, `amll-lyrics-d3d11` tests, and `oly-gpui-app` tests remain green.

## 6. Explicit Design Calls Made Here (For User Review)

- **Scope & style separation**: `fusionStyle = "fusion"` stays purely `am_bg` flow-light in both side and centered modes (allowing us to delete the legacy `16×9` fold-back landscape blur pyramid cleanly); `fusionStyle = "extended"` runs the new seamless outward extension + adaptive polarity in both side and centered modes. Portrait Lyrics Fusion (`is_vertical`) and Classic mode stay untouched.
- **Non-16:9 windows & widescreen motion covers (`x_tex_max > lyrics_x`)**: Keep full-bleed cover framing (never shrink/letterbox the cover) and synthesize `ext_field` from the actual quantized visible cut column `cut_x_q` (`~1.5 ms` cached from a `128×128` grid on `Cover`; zero work on `16:9` + `1:1` covers where `cut_x >= 0.96`), eliminating seam jumps on `1272×843` default windows and `16:9` motion covers.
- **Extreme vertically split-luminance covers**: Keep one coherent `LyricStyle.text_rgb` (no jarring half-white / half-black text and zero churn to `amll-lyrics-d3d11`'s `R8_UNORM` pyramid), adding only a gradual far-right (`u ∈ [0.14, 0.85]`, `0%` at seam) safety lift/ground on extreme opposing-polarity vertical bands.
- **Zero new settings knobs**: Drive all intelligence (sticker rejection, foreground clutter DoF, grain matching, ink polarity) automatically with zero extra settings clutter.
- **Tinted dark ink vs pure black**: Use refined cover-tinted deep charcoal (`luma <= 0.14`) rather than harsh `#000000` for dark lyrics on bright covers.
- **No generative AI**: Stay 100% pure Rust + D3D11 HLSL so static & motion covers share one instant, zero-bloat pipeline.

## 7. Left to Builder / Implementation Plan

- Exact constants for Sobel/sticker thresholds, diffusion iteration counts, and anisotropic sigma curves (calibrated empirically against real covers using `fusion_bench` during implementation).
- Exact `PosterBlendParams` byte layout packing and `FusionCacheKey` quantization details.
- Handling `prev_cover` crossfade blending of `ext_field_a/b` and `seam_lut_a/b` (either dual SRV slots or a tiny 64×64 blend pass).
