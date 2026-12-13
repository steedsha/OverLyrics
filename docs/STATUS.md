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

- **AMLL D3D11 Lyrics Engine (Default) & Smooth Seek/Return**: Dedicated DirectWrite + D2D1 `RowAtlas` + D3D11 Dual Kawase DoF/Bloom lyric renderer enabled by default, with smooth seek/return transitions, word-first tier preference (`word`), and `Clear Crystal` window glass + `Frost Veil` panel defaults.
- **Native Rounded Outer Window Shadow**: Lightweight click-through layered Win32 shadow (`SetWindowSubclass`) matching arbitrary custom `cornerRadius`, with zero-rasterization focus alpha transitions and 1×1 surface reclamation on hide/wallpaper entry.
- **Deep Memory, VRAM & Power Optimizations**: Disk-mapped bundled fonts, lazy MSAA path buffers, precompiled DXBC shaders, dynamic constant buffers, automatic GPU/video/atlas reclamation during wallpaper sleep / hidden / no-cover states, ABA-free cover hash fast-path, and idle 60–240 Hz spin fixes.
- **Hardened Matching, Caching & Verification**: Tighter title matching & duration guards, atomic sequence-fenced lyric disk cache, WASAPI `WAVEFORMATEXTENSIBLE` PCM/Float format safety, plus Kani proof harnesses, `cargo-fuzz` targets, and 730+ workspace tests.

## Reference Docs

- [docs/gpui/CONFIG_COMPAT.md](gpui/CONFIG_COMPAT.md) — `ConfigStore`, profile keys, AI presets, and atomic write semantics
- [docs/gpui/UPSTREAM.md](gpui/UPSTREAM.md) — `gpui-pre` / `gpui-pre-windows` fork inventory
- [docs/gpui/design-scene-snapshot.md](gpui/design-scene-snapshot.md) — D3D11 `scene_snapshot` + `PaintHook` glass pipeline
