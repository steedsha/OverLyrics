# OverLyrics System Invariants Map & Stage 2 Probe Findings

> Established in Stage 2 before any slimming, refactoring, or bugfixes.
> Every invariant below is either backed by automated assertions/property tests, queued for Stage 5 remediation, or targeted for Stage 7 formal proof (`cargo kani`) / fuzzing.

---

## 1. Core System Invariants (6 Domains)

### Domain A: Window Modes, Geometry & Hit-Testing
- **`INV-A1` (Drag-Region Obstacle Disjointness)**: For every `r ∈ input::drag_regions(m, obstacles)` and every `o ∈ {m.lyric_viewport} ∪ obstacles`, `area(r ∩ o) == 0`, `r ⊆ [0, m.win_w] × [0, m.win_h]`, and `r.w > 1.0 && r.h > 1.0`.
- **`INV-A2` (Portrait Drag Semantics)**: In `Mode::Lyrics`, `drag_metrics.lyric_viewport` is empty so ONLY visible `Hot::LyricRow` rectangles and interactive controls/panels block window dragging. Clicking `PortraitCover` toggles Record/Lyrics; dragging `> 5px` hands off to Win32 native move (`start_window_drag`), guarded by `is_left_mouse_down() && !last_fullscreen`.
- **`INV-A3` (Mode Bar Non-Overlap)**: For all `win_w >= 320`, `compact ∈ {false, true}`, `expand ∈ [0, 1]`, `mode_bar_layout`: `bar.right() <= cap_pin.x`, `bar.x >= 0`, mode segments are non-overlapping and strictly left of `desktop < wallpaper < toggle`.
- **`INV-A4` (Cover Quick Pill Bounds)**: For any anchor `(x, y)` and window `(w >= 200, h >= 120)`, `cover_quick_pill_layout` stays inside `[8, w-8] × [8, h-8]` with non-overlapping segments left of `motion`.
- **`INV-A5` (Wallpaper Profile Isolation)**: When `wp.active == true`, effective mode is `Mode::Window` (`cover`/`nocover`), immune to Mini `380×176` size clamp and `set_resizable(false)`.
- **`INV-A6` (Active Drag/Press Tracking Completeness)**: `PlayerView::has_active_press()` MUST return `true` for EVERY drag state cleared by `cancel_press()` so out-of-window mouse moves continue tracking and `on_hover(false)` never prematurely drops `self.cursor`.

### Domain B: Timeline, Springs & Lyric Stage
- **`INV-B1` (Timeline Containment & NaN Immunity)**: `Timeline::sync(t, _)` never panics on `NaN`/`±Inf`/negative `t`; `playing ⊆ highlighted`; `focus_on_interlude => highlighted.is_empty()`; a valid finite `t2` after `NaN` always recovers finite `current_ms`.
- **`INV-B2` (Spring Finiteness)**: `Spring::update(dt)` always yields finite `position()` and `velocity()` regardless of `NaN`/`Inf`/huge `dt` or degenerate parameters.
- **`INV-B3` (AMLL Stage Row Non-Overlap & Zero Steady-State Realloc)**: Adjacent visible rows never vertically collapse or overlap; paused playback or manual browsing never auto-returns; steady-state stepping with unchanged `doc_rev` performs zero string reallocations on row/word/translation/credit buffers.
- **`INV-B4` (Emphasis Boundary)**: Line-timed rows and trailing punctuation never trigger long-syllable bloom/scale.

### Domain C: GPU / D3D11 / Win32 Lifecycle
- **`INV-C1` (Zero Re-Entrancy in `Window::draw`)**: No synchronous `SetWindowPos`, `SendMessageW(WM_NCLBUTTONDOWN)`, or modal move loop inside GPUI `render()` or event listeners; handoffs use posted `WM_SYSCOMMAND(SC_MOVE | HTCAPTION)` or deferred updates.
- **`INV-C2` (VRAM Conservation & Drop Order)**: `DirectXRendererDevices` stays last field of `D3D11Renderer` (`#707`); hidden/closed windows and mode transitions destroy or release unused `GlassSlots`, `motion_surface`, and offscreen AMLL/fusion targets.
- **`INV-C3` (Cache Byte Conservation)**: `TextureCache::used_bytes` equals the exact sum of resident node bytes without integer overflow (`checked`/`saturating`); when `pinned == 0`, `!is_over_budget()`.
- **`INV-C4` (Collapsed Toggle Glass Lens)**: `Hot::WindowModeToggle` uses standard caption button lens alpha when `cl.mode_bar.expand <= 0.05` and capsule hover lens alpha (`window_controls_alpha * expand`) only when expanded.

### Domain D: Concurrency & Generation/Epoch Monotonicity
- **`INV-D1` (Stale-Generation Rejection)**: Search, artwork, HD cover, and motion cover worker outputs MUST match current `live.model.generation()` before mutating view state.
- **`INV-D2` (UI Thread Non-Blocking)**: UI thread never blocks on network I/O, disk directory walks, or DXGI `AcquireNextFrame` (always timeout `0`).
- **`INV-D3` (Pending Timer Self-Clearing)**: Every `*_pending: bool` timer guard clears itself unconditionally on timer callback execution so timers cannot lock permanently.

### Domain E: Configuration, Security & Untrusted Input
- **`INV-E1` (Credential Non-Forwarding)**: Custom `aiBaseUrl` never receives built-in official API credentials, while preserving stored credentials on disk.
- **`INV-E2` (Transactional Config Compatibility)**: `ConfigStore::patch`/`reset` persists atomically before swapping memory; unknown keys survive; malformed/wrong-typed overrides never crash startup or shadow defaults.
- **`INV-E3` (Untrusted Parser Safety)**: All lyric parsers (LRC/QRC/KRC/YRC/TTML/JSON) are panic-free and memory-bounded on arbitrary byte sequences.

---

## 2. Must-Not-Delete Regression Defenses (Stage 3 Guardrail List)

The following code blocks look redundant/unusual at a glance but enforce hard OS/GPU/historical invariants and **MUST NOT be removed** during Stage 3 slimming:
1. `native/vendor/**` `// [OLY-PATCH: OLY-01..07]` and `// [UPSTREAM-CHERRY-PICK: #370/#473/#707/#858/#969/#988]`.
2. `oly-ui/src/win32_window/hooks.rs`: `WM_NCLBUTTONDBLCLK` & `SC_MAXIMIZE` suppression inside `aspect_sizing_proc`.
3. `oly-ui/src/win32_window/mod.rs`: `is_left_mouse_down()` guard inside `start_window_drag` (prevents sticky Win32 `SC_MOVE` mode on release race).
4. `oly-gpui-app/src/player/desktop_lyrics/view/mod.rs`: `is_taskbar_above` + `raise_above_taskbar` guard.
5. `oly-gpui-app/src/player/view/events.rs`: `ev.click_count >= 2` double-click interception for non-`Mode::Window` modes.
6. `amll-lyrics-core/src/stage/mod.rs`: `!overflow_changed` gate for multi-line karaoke wave scrolling.
7. `oly-gpui-app/src/player/view/render/lenses.rs`: 32px quantized `ButtonLens` backing size (`next_multiple_of(32).max(128)`), preventing per-hover GPU texture churn.
8. `oly-gpui-app/src/player/view/render/panels.rs` & `lenses.rs`: `is_more_dock_btn` gate on `cl.mode_bar.expand > 0.05` for `Hot::WindowModeToggle`.
9. `oly-gpui-app/src/player/settings/`: dynamic `"关于"` page index lookup (never hardcoded `6`).

---

## 3. Stage 2 Counterexample & Hidden Defect Queue (For Stage 5)

| Defect ID | Location | Invariant Violated | Minimal Counterexample / Mechanism | Status |
| :--- | :--- | :--- | :--- | :--- |
| `BUG-S2-01` | `oly-core/src/cache.rs:189,216` | `INV-C3` | Unchecked `node.pins += 1` and `used_bytes += bytes` overflow. | **Fixed in Stage 5** (`saturating_add` / `checked_add` + unit test) |
| `BUG-S2-02` | `oly-gpui-app/src/player/view/handlers/mod.rs:308` | `INV-A6` | `has_active_press()` omitted `more_dock_strip_drag`, `dropdown_scroll_drag`, `settings_sheet_drag`. | **Fixed in Stage 5** |
| `BUG-S2-03` | `oly-core/src/kani_proofs.rs:55-82` | `INV-C3` / Formal CI | Kani proof drifted from arena-LRU `TextureCache` API. | **Fixed in Stage 5** |
| `BUG-S2-04` | `oly-gpui-app/src/player/ui_v2/more_menu/primitives.rs` | Lint/Correctness | `0xF9_73_16` failed `-D clippy::correctness`. | **Fixed in Stage 3** |
| `BUG-S2-05` | `oly-gpui-app/src/player/input.rs:43,59` | `INV-A1` | Non-finite / degenerate `win_w`/`win_h` or `NaN` obstacles leaked into `drag_regions`. | **Fixed in Stage 5** (+ unit test) |
| `BUG-S2-06` | `oly-gpui-app/src/player/view/types.rs` (`mode_bar_layout`) | `INV-A3` | Caught live by Stage 2 `proptest` (`win_w=320, compact=false, expand=0.88`): hardcoded `.max(188.0)` / `.max(78.0)` overlapped `WindowPin`. | **Fixed in Stage 5** (+ regression test) |

---

## 4. Round-2 Extensions (`be6eee1`, v1.3.0 & Extended Fusion v4)

### New Invariants
- **`INV-A7` (Aspect Resize Lock Bounds & NaN Immunity)**: `clamp_aspect_size_px` and `resolve_aspect_windowpos_px` always yield finite sizes `>= 120px`, respect `[min, max]` and `92%` work-area cap, and prevent off-top height collapse (`oly-ui/src/win32_window/hooks.rs`).
- **`INV-A8` (Settings Layout & Tooltip Purity)**: Setting row rectangles are finite, non-negative, strictly monotonic in Y, and tooltip dwell logic does not depend on live OS mouse queries in unit tests (`oly-gpui-app/src/player/settings/`).
- **`INV-B5` (1x Native DPI Rasterization & Atlas UV Bounds)**: `LyricSurfaceRenderer` avoids division-by-zero across `dpi_scale ∈ [1.0, 3.0]` and 0×0/minimized transitions (`amll-lyrics-d3d11`).
- **`INV-C5` (`MemoryLifecycle` Hysteresis, Exclusivity & Clock Faults)**: `woke_up` is strictly mutually exclusive with cold-tier entry; each edge-triggered flag fires at most once per cold cycle; `next_wakeup_ms != Some(0)`; `NaN`/`±Inf`/backward timestamps never panic or stall permanently (`oly-core/src/memory.rs`).
- **`INV-C6` (Optical Extension Degenerate-Input Safety)**: For any `RgbaImage` dimensions (`0×0`, `1×1`, `1×N`, `N×1`) and any `cut_x` (including `NaN`/`±Inf`), `ExtensionWorkingGrid::from_rgba` and `analyze_extension_from_grid` are panic-free and emit finite `ExtensionMetrics` and `seam_lut` (`oly-render/src/background/extension.rs`).
- **`INV-C7` (`FusionSmoother` & `VideoColorSync` Finiteness)**: Arbitrary `dt_ms`, target values, odd/zero frame dimensions, and strobe sequences never poison smoothed luma/spill or Morandi metrics with `NaN`/`Inf` (`oly-render/src/background/fusion.rs`).
- **`INV-D4..D6` (Worker Cancellation, HWND Map Cleanup & Trim Throttling)**: `TranslationWorker` fences stale generations; `WM_NCDESTROY` removes `HWND` entries from `min_size_map`/`aspect_lock_map`; `request_process_working_set_trim` rate-limits concurrent trim calls.
- **`INV-E4` (`AppPaths` Relocation Overlap Safety)**: `paths_overlap` blocks self/parent/child overlap across case differences, trailing slashes, and Windows verbatim `\\?\` prefixes; copy failure never deletes source data (`oly-core/src/paths.rs`).
- **`INV-E5` (Apple Music & Cross-Lang Rescue Privacy/Safety)**: Unauthenticated `AppleMusicSource` makes zero HTTP calls; public AMP cooldown is atomic; rescue kana filtering blocks kanji artist collisions without leaking credentials.

### Additional Must-Not-Delete Defenses (10–16)
10. `oly-gpui-app/src/player/scene/mod.rs`: `FusionCacheKey` 1/1000 quantization (prevents 239 Hz asymptotic redraws).
11. `oly-gpui-app/src/player/fonts.rs`: `materialize_embedded_font` + `MAPPED_FONT_PATHS` (prevents DirectWrite copying tens of MiB into private heap).
12. `oly-ui/src/win32_window/hooks.rs`: `aspect_sizing_proc` off-top height-collapse protection + `WM_NCLBUTTONDBLCLK`/`SC_MAXIMIZE` suppression.
13. `oly-core/src/memory.rs`: 4-tier hysteresis grace constants (prevents GPU/decoder thrashing on brief pauses).
14. `amll-lyrics-d3d11/src/win_d3d11/renderer.rs`: 1x native DPI rasterization + `defocus_signature` cache gate.
15. `oly-gpui-app/src/player/view/state.rs`: `should_retire_motion` frozen-switch & stale `video_gen` checks.
16. `oly-engine/src/apple_music.rs`: unauthenticated zero-HTTP shortcut & strict public AMP artist/album gate.

### Round-2 Counterexample & Hidden Defect Queue (Queued for Stage 5)
| Defect ID | Location | Invariant Violated | Minimal Counterexample / Mechanism | Status |
| :--- | :--- | :--- | :--- | :--- |
| `BUG-R2-01` | `oly-gpui-app/src/player/settings/mod.rs:599` | `INV-A8` / Test Purity | `step_tooltip` calls live Win32 `is_left_mouse_down()` directly; clicking during `cargo test` fails `appearance_page_exposes_theme_mode_gating_without_redundant_glass_presets`. | **Fixed in Stage 5** (+ regression test) |
| `BUG-R2-02` | `oly-render/src/background/fusion.rs:116-132` | `INV-C7` | `FusionSmoother::step` computes `(-NaN / tau).exp().clamp(...) == NaN` and accepts non-finite targets, permanently poisoning `avg_luma`/`bottom_luma`/`spill_*`. | **Fixed in Stage 5** (+ un-ignored test) |
| `BUG-R2-03` | `oly-ui/src/win32_window/hooks/aspect_math.rs` | `INV-A7` | `f32::NAN.clamp(0.25, 4.0)` returns `NaN`, producing degenerate `(400, 0)` height in `clamp_aspect_size_px`. | **Fixed in Stage 5** (+ un-ignored test) |
| `BUG-R2-04` | `oly-core/src/paths.rs:493-516` | `INV-E4` | `norm_key` does not strip Windows verbatim `\\?\` prefix, so `D:\OverLyricsData` and `\\?\D:\OverLyricsData\sub` falsely pass `paths_overlap`. | **Fixed in Stage 5** (+ un-ignored test + atomic probe name) |
| `BUG-R2-05` | `oly-gpui-app/src/player/view/state.rs:58-70` | `INV-C5` / `INV-D1` | `WallpaperRuntimeState::update_sleep_state` stores `Some(NaN)` into `paused_since_ms`, permanently blocking sleep transitions afterward. | **Fixed in Stage 5** (+ un-ignored test) |
| `BUG-R2-06` | `oly-core/src/memory.rs:127,199,239` | `INV-C5` | Backward clock jump leaves `*_since_ms` in the future, stretching grace window by the jump delta. | **Fixed in Stage 5** (`anchor_elapsed` + regression test) |
