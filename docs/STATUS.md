# Project Status & Architecture Notes (v1.2.3)

## Current State

- **Active workspace**: `native/` (Rust edition 2024, 10 crates + vendored `gpui-pre` / `gpui-pre-windows`).
- **Crate boundaries**:
  - `oly-contracts`: shared data & unit types (`MonoMs`, `MediaMs`, `Epoch`, lyric/net/video contracts).
  - `oly-core`: config store, timeline/scroll/spring/mask math, caches, offsets.
  - `oly-engine`: lyric providers (AMLL TTML, QQ, Kugou, NetEase, LRCLIB), local folder scan, matching, translation.
  - `oly-platform-win`: Windows SMTC, WASAPI loopback beat detector, Win32 media/file dialogs.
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

## Highlights in v1.2.3

- **Liquid Glass UI v2 & Four Material Presets**: `Clear Crystal`, `Frost Veil`, `Lens Bulge`, and `Prism Warp` presets for main windows and popovers, optional real-time Desktop Duplication (DDA) refraction with idle pacing, `Light` / `Dark` / `Liquid Glass` themes, and rubber-band jelly switches.
- **Immersion Background & WASAPI Beat Response**: Linear-light D3D11 6-pass shader pipeline with OKLCH/Oklab palette flow, drifting light clouds, adaptive scrim, dual-frequency IGN dithering, motion cover playback, and optional WASAPI loopback beat flash & blob wobble.
- **Multi-Mode Experience**: `Mini`, `Album`, `Lyrics`, and `Window` (including fullscreen) modes, immersive **Wallpaper Mode** (`WorkerW` integration with floating control bar and occlusion sleep), and borderless **Desktop Lyrics** (horizontal/vertical, click-through lock `Ctrl+L`).
- **Lyrics Engine & Self-Update**: Multi-source aggregation + local folder scan + drag-and-drop import, free & configurable AI translation, built-in self-updater with one-shot tray update notifications.

## Reference Docs

- [docs/gpui/CONFIG_COMPAT.md](gpui/CONFIG_COMPAT.md) — `ConfigStore`, profile keys, AI presets, and atomic write semantics
- [docs/gpui/UPSTREAM.md](gpui/UPSTREAM.md) — `gpui-pre` / `gpui-pre-windows` fork inventory
- [docs/gpui/design-scene-snapshot.md](gpui/design-scene-snapshot.md) — D3D11 `scene_snapshot` + `PaintHook` glass pipeline
