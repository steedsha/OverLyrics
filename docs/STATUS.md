# Project Status & Architecture Notes (v1.3.0)

## Current State

- **Active workspace**: `native/` (Rust edition 2024, 10 crates + vendored official `gpui` / `gpui_platform_windows` / `gpui_renderer_d3d11` `0.3.0`).
- **Crate boundaries**:
  - `oly-contracts`: shared data & unit types (`MonoMs`, `MediaMs`, `Epoch`, lyric/net/video contracts).
  - `oly-core`: config store, timeline/scroll/spring/mask math, caches, offsets.
  - `oly-engine`: lyric providers (AMLL TTML, Apple Music, QQ, Kugou, NetEase, LRCLIB), local folder scan, matching, translation.
  - `oly-platform-win`: Windows SMTC, WASAPI loopback beat detector, Win32 media/file dialogs, DPAPI + WebView2 Apple Music sign-in.
  - `oly-render`: D3D11 immersion background, artwork palette, motion cover video.
  - `oly-ui`: self-contained Liquid Glass GPUI toolkit (D3D11 glass/specular shaders, DDA refraction, `RubberStretch`, `TextFieldState`, chrome controls).
  - `amll-lyrics-core`: AMLL lyric stage, emphasis curves, and typography/motion config (reusing `oly-contracts` & `oly-core`).
  - `amll-lyrics-d3d11`: DirectWrite + D2D1 RowAtlas + D3D11 Dual Kawase lyric renderer.
  - `oly-gpui-app`: main application (`overlyrics.exe`), desktop lyrics, wallpaper mode, tray service, self-updater.
  - `oly-qa`: acceptance/replay QA tooling.
- **Release Binary**: Standalone zero-dependency `overlyrics.exe` (statically linked CRT, embedded Win32 icon & compressed Pretendard + 檎风黑体 CHS fonts, no external runtime assets required).
- **Build & Verification**:
  - `cargo clippy --workspace --all-targets -- -A clippy::all -D clippy::correctness -D clippy::suspicious -D warnings`: 0 errors, 0 warnings.
  - `cargo test --workspace`: all unit & integration tests pass.
  - `cargo build --release -p oly-gpui-app --bin overlyrics`: 0 warnings.

## Highlights in v1.3.0

- **Official GPUI 0.3.0 Migration**: Replaced legacy `gpui-kit` / `gpui-pre` with official standalone `gpui 0.3.0` (`OLY-01..08` minimal Windows patchset + upstream D3D11/Win32 fixes for immediate GPU memory reclamation on window hide/close, sprite atlas clamping, and IME/close-callback safety); retired legacy `ShadowCache` in favor of GPUI 0.3.0 analytic shadows + TPDF dithering.
- **Redesigned Cover Fusion Backdrop**: Rebuilt the GPU optical cover-extension pipeline for static, portrait, and motion covers with seamless outward extension, adaptive stage polarity, and ambient lyric halo.
- **Interaction, Matching & Typography**: Reworked UI interactions, settings panel, wallpaper control bar tray restore, and custom data directory; improved album/motion cover and multi-source lyric matching; switched bundled fonts to hinted CFF OTF (Brotli-compressed, streamed to disk for DirectWrite memory-mapping) with native 1x DPI lyric rasterization.
- **Memory, Performance & Stability**: Added unified memory lifecycle management (`oly-core/memory.rs`), eliminated per-frame hot-path heap allocations, accelerated cover palette/tone-map paths with LUTs, trimmed unused GPUI image decoders, and completed two rounds of invariant/property/Kani verification.

## Highlights in v1.2.9

- **Wallpaper Profile, Shadow & UI Polish**: Fixed entering Wallpaper Mode from Mini/Lyrics/Album mode via tray so profile and label match Window/No-Cover mode; added alpha TPDF dithering and higher sample cap in the GPUI shadow shader with refined 2-layer artwork shadows; removed the redundant cover-state submenu header and tightened vertical padding.
- **Desktop Lyrics, Lyrics Mode & Motion Cover**: Opening Desktop Lyrics no longer hides the main window and works from the tray while minimized; replaced "Return to Main" with neutral "Exit Desktop Lyrics"; isolated `PickerOwner` so Wallpaper Mode manual search works while Desktop Lyrics is open; retired outgoing motion covers immediately on track switch; unified Lyrics Mode progress timestamps below the bar; refined vertical fusion frosted glass and synced `immersionCompact` / `mini` defaults.
- **Picker Unification, WinHTTP & Architecture Refactor**: Unified the lyric picker and manual search flow across Desktop Lyrics, Wallpaper Mode, and main window; migrated networking to native WinHTTP (fat LTO, `panic = "abort"`, release binary ~22.00 MiB); hardened `DdaHub` (`AcquireNextFrame(0)`, reset on `OpenSharedResource` failure, `hide_window` state reset) and `http.rs` total deadline; split oversized modules across `oly-gpui-app`, `oly-engine`, `oly-ui`, and `oly-render` (790 tests pass, clippy 0 warnings).
- **Known Deferred Item**: On Win11 23H2 (`22631`), `IDXGIOutputDuplication::AcquireNextFrame` returns opaque black over `WDA_EXCLUDEFROMCAPTURE` + DirectComposition transparent popovers when live desktop refraction (DDA) is enabled (deferred for future investigation).

## Highlights in v1.2.8

- **Rendering & Glass Polish**: Eliminated dark-gradient banding via C¹ soft-knee luminance compression and single-sample TPDF IGN dithering; fixed HDR classic immersion overexposure (`DestBlendAlpha = INV_SRC_ALPHA` and `saturate(color.a)`); upgraded cover shadow to 3 physical layers with dark hairline rim; refined Light-theme glass contrast and ink density; fixed Light-theme `nocover_island` progress/transport icons rendering white-on-white; tuned Extended Fusion feather range.
- **Lyrics & Interaction Polish**: Fixed AMLL multi-line karaoke spring wave scrolling (`!overflow_changed`), unified Apple Music long-syllable emphasis across hyphen-free Latin words, fixed taskbar lyrics disappearing on taskbar clicks (`is_taskbar_above`), delayed window metadata glide on control auto-hide, added custom `FusionCover` icon, and synced default config parameters (keeping `themeMode` following the OS theme when unset).

## Highlights in v1.2.6

- **Apple Music Word-by-Word Lyrics Source**: Added `AppleMusicSource` (`amp-api` `syllable-lyrics` / `lyrics` TTML), Windows DPAPI encrypted credential storage (`%APPDATA%\OverLyrics\apple_music_auth.bin`), built-in WebView2 official sign-in popup with manual `media-user-token` paste fallback, and dynamic Lyrics Sources integration (pending row at bottom before login; auto-inserted below AMLL on default order or at end on custom order once logged in, with full drag-to-reorder support).
- **Single-Instance & Multi-Monitor Safe Activation**: Enforced single live instance via `Local\OverLyrics_SingleInstance_v1` mutex; relaunching wakes the existing window via tray IPC and safely repositions hidden or disconnected-monitor windows onto the cursor's current monitor.
- **Mini-to-Wallpaper Fix**: Guarded Mini-mode `380×176` size clamp and `set_resizable` against `wp.active` and cleared pending mode transitions on wallpaper entry so entering wallpaper mode from Mini mode via tray renders full-screen cleanly.
- **Motion Cover Catalog API Upgrade**: Upgraded `MotionCoverResolver` to query `amp-api.music.apple.com` with the shared anonymous Web Developer JWT (`types=albums` first for named albums, preferring editions with `motionDetailSquare`, immune to cross-storefront `302` redirects, curly-apostrophe normalization), keeping the legacy iTunes + SSR HTML path as automatic fallback.
- **Free Translation Completeness Fix**: Inherited song-level `"en"` for Latin-only lines missing short stopword heuristics, normalized typographic punctuation, binary-split mismatched multi-line translation batches, and fell back to Youdao per-line when MyMemory echoes untranslated text.

## Highlights in v1.2.4

- **Immersion Background & Cover Fusion (Default)**: Ported full `immersion-bg-lab` GPU pipeline with `coverLayout = "fusion"` default, smooth classic/fusion hot-switching, Morandi white-studio palette tuning, HD static cover upgrades (`< 1000px` threshold + adaptive CAS sharpening), HEVC → H.264 motion cover fallback, and zero-copy BGRA8 shared cover textures.
- **Desktop Lyrics AMLL D3D11 Engine & Karaoke Fixes**: Brought AMLL D3D11 engine (1–3 horizontal lines / vertical columns) to desktop lyrics with `classic`/`amll` hot-switch, fixed 4K/Fusion `RowAtlas` overflow flicker, preserved single-word karaoke timings, and enabled embedded bilingual merge for QRC/KRC/YRC lyrics.
- **Performance, Memory & Updater Polish**: Direct `290×290` O(1) box-blur palette pipeline, async double-buffered GPU color readback, live download percentage (`0%`–`100%`) on the self-updater button, fixed seek-bubble width clamping, and modularized `player/view`, `player/model`, and `player/settings` submodules.

## Reference Docs

- [docs/gpui/CONFIG_COMPAT.md](gpui/CONFIG_COMPAT.md) — `ConfigStore`, profile keys, AI presets, and atomic write semantics
- [docs/gpui/UPSTREAM.md](gpui/UPSTREAM.md) — official `gpui 0.3.0` fork inventory (`OLY-01..08`)
- [docs/gpui/design-scene-snapshot.md](gpui/design-scene-snapshot.md) — D3D11 `scene_snapshot` + `PaintHook` glass pipeline
