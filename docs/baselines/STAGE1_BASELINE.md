# Stage 1 Quantitative Baseline Report

- **Anchor Commit / Tag**: `75eb598` (`baseline/pre-stage1`)
- **Toolchain**: `rustc 1.100.0 (0ef1bc386 2026-11-09)`, `cargo 1.100.0`, VS Build Tools 2022 (`14.44.35207`), Windows x64
- **Workspace Tests**: **820 passed / 0 failed / 0 ignored** across 47 test suites (`41s` debug build + run)
- **Clippy Correctness/Suspicious Baseline**:
  - 1 pre-existing error: `crates/oly-gpui-app/src/player/ui_v2/more_menu.rs:432` (`0xF9_73_16` -> `clippy::mistyped_literal_suffixes`)
  - 20 pre-existing `dead_code` warnings in `oly-gpui-app` (`surfaces.rs`, `types.rs`, `desktop_lyrics/bridge.rs`) — queued for Stage 3
- **Existing Release Binary**: `native/target/release/overlyrics.exe` = **25,291,776 bytes** (24.12 MiB)
- **Visual Golden Baseline**: **65 screenshots** captured via `cargo run -p oly-gpui-app --example visual_audit --features qa-capture` (covering `Window`, `Lyrics`, `Record`, `Mini`, `Album`, `More`/`Volume`/`Picker` overlays, `Settings`, `DesktopLyrics` H/V, `CloseDialog`, `TrayMenu`, `WallpaperBar`, `LyricEditor`, `DDA Liquid Glass` across Dark & Light themes).

## 1. Codebase Size Baseline (LOC by Crate)

Total `native/crates/**/*.rs`: **329 files / 134,442 LOC**

| Crate | Files | LOC | Share |
| :--- | ---: | ---: | ---: |
| `oly-gpui-app` | 121 | 62,446 | 46.4% |
| `oly-engine` | 58 | 20,058 | 14.9% |
| `oly-ui` | 37 | 12,166 | 9.0% |
| `oly-render` | 28 | 10,087 | 7.5% |
| `oly-core` | 25 | 7,984 | 5.9% |
| `amll-lyrics-d3d11` | 13 | 7,121 | 5.3% |
| `oly-platform-win` | 27 | 6,680 | 5.0% |
| `amll-lyrics-core` | 6 | 4,405 | 3.3% |
| `oly-contracts` | 9 | 2,748 | 2.0% |
| `oly-qa` | 5 | 747 | 0.6% |

### Top 15 Production God Files (> 900 LOC, excluding test-only files)
1. `oly-gpui-app/src/player/ui_v2/more_menu.rs` — 1,962
2. `oly-gpui-app/src/player/view/render/mod.rs` — 1,299
3. `oly-gpui-app/src/player/desktop_lyrics/popovers/more.rs` — 1,284
4. `amll-lyrics-core/src/stage/mod.rs` — 1,264
5. `amll-lyrics-d3d11/src/win_d3d11/renderer.rs` — 1,246
6. `oly-gpui-app/src/player/view/handlers/pointer.rs` — 1,188
7. `oly-gpui-app/src/player/lyric_editor/paint/sections.rs` — 1,170
8. `amll-lyrics-d3d11/src/win_d3d11/layout_cache.rs` — 1,134
9. `oly-gpui-app/src/player/view/mod.rs` — 1,102
10. `oly-contracts/src/lyrics.rs` — 1,094
11. `oly-gpui-app/src/player/view/render/layout.rs` — 1,074
12. `oly-gpui-app/src/player/wallpaper/more_popover.rs` — 1,043
13. `oly-gpui-app/src/player/view/frame_paint/chrome_stage.rs` — 977
14. `oly-engine/src/motion_cover/resolver/amp.rs` — 963
15. `oly-gpui-app/src/live/model.rs` — 942

## 2. Core Microbenchmark Baseline (`cargo bench -p oly-core --bench hotpaths`, release)

| Benchmark | Stage 1 Baseline | Iterations | Total |
| :--- | ---: | ---: | ---: |
| `timeline_sync_steady_120rows` | **13.7 ns/op** | 200,000 | 2.74 ms |
| `timeline_sync_step_16ms` | **14.4 ns/op** | 100,000 | 1.44 ms |
| `timeline_sync_seek_120rows` | **166.0 ns/op** | 100,000 | 16.60 ms |
| `texture_cache_churn_1024` | **48.1 ns/op** | 50,000 | 2.40 ms |
| `spring_update_120rows` | **909.8 ns/op** | 20,000 | 18.20 ms |

## 3. Formal & Fuzzing Baseline
- `oly-core/src/kani_proofs.rs`: 3 bounded model-checking proofs (`Timeline`, `TextureCache`, `Spring`).
- `native/fuzz/fuzz_targets/`: 2 targets (`krc_decrypt.rs`, `lyric_parsers.rs`).
- WSL2 `Ubuntu` detected on host (available for Stage 7 Linux/Kani/Fuzz check if toolchain is present).
