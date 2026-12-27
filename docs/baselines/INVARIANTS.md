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

| Defect ID | Location | Invariant Violated | Minimal Counterexample / Mechanism | Severity |
| :--- | :--- | :--- | :--- | :--- |
| `BUG-S2-01` | `oly-core/src/cache.rs:189,216` | `INV-C3` | `TextureCache::pin` uses unchecked `node.pins += 1` (can wrap to `0` in release) and `TextureCache::insert` uses unchecked `self.used_bytes += bytes` (panics in debug / wraps in release when `max_bytes == 0` and sum exceeds `u64::MAX`, or when pinned entries accumulate over budget). | Medium |
| `BUG-S2-02` | `oly-gpui-app/src/player/view/handlers/mod.rs:308` | `INV-A6` | `has_active_press()` omits `more_dock_strip_drag`, `dropdown_scroll_drag`, and `settings_sheet_drag` (all of which `cancel_press()` clears). Dragging any of these past window edge loses cursor tracking and drops `self.cursor`. | High |
| `BUG-S2-03` | `oly-core/src/kani_proofs.rs:55-82` | `INV-C3` / Formal CI | `prove_texture_cache_byte_conservation_and_bounds` calls obsolete generic `TextureCache<u8, u8>` / `get` / `remove` / `stats.pinned` API; `cargo kani -p oly-core` will fail to compile until updated to the current arena-LRU `TextureCache` API. | High |
| `BUG-S2-04` | `oly-gpui-app/src/player/ui_v2/more_menu.rs:432` | Lint/Correctness | `0xF9_73_16` fails `-D clippy::correctness` (`clippy::mistyped_literal_suffixes`); should be `0xF97316` or `0x00F9_7316`. | Low |
| `BUG-S2-05` | `oly-gpui-app/src/player/input.rs:43,59` | `INV-A1` | If `m.win_w` or `m.win_h` is `<= 1.0` or non-finite (`NaN`), or an obstacle contains `NaN`, `subtract()` fails to filter non-finite rects cleanly, emitting degenerate `NaN` boxes into `WindowControlArea::Drag`. | Medium |
| `PROBE-OK` | `mode_bar_layout` & `cover_quick_pill_layout` | `INV-A3`, `INV-A4` | Verified across 128 randomized `proptest` cases each (`win_w ∈ [320, 2560]`, `expand ∈ [0, 1]`, arbitrary anchors): 0 counterexamples found. | Verified |
