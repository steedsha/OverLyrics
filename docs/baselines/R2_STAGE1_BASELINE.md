# OverLyrics Round-2 Stage 1 Baseline Report

- **Anchor Commit / Tag**: `be6eee1` (`baseline/r2-pre-stage1`, branch `chore/r2-7stage-governance`)
- **Toolchain**: `rustc 1.100.0 (0ef1bc386 2026-11-09)`, `cargo 1.100.0`, `clippy 0.1.100`, VS Build Tools 2022 (`14.44.35207`, `D:\tools\VSBuildTools2022`), Cargo home `D:\tools\rust\cargo`
- **Workspace Tests (`cargo test --workspace --no-fail-fast`)**: **47 suites: 871 passed / 1 failed / 14 ignored**
  - Pre-existing failure: `player::settings::tests::separation_tests::appearance_page_exposes_theme_mode_gating_without_redundant_glass_presets` (`settings/tests.rs:506`) — `step_tooltip` reads live OS `is_left_mouse_down()` directly instead of taking an injected `mouse_down: bool`. Logged as `REG-38` / `BUG-R2-01` (queued for Stage 5).
- **Clippy (`-A clippy::all -D clippy::correctness -D clippy::suspicious -D warnings`)**: **0 errors, 0 warnings**
- **Release Binary**: `native/target/release/overlyrics.exe` = **25,862,656 bytes** (24.66 MiB)
- **Live Memory Observation** (running user instance, PID 30880, untouched): WorkingSet = **277,934,080 bytes (265.1 MiB)**, Private Commit = **284,291,072 bytes (271.1 MiB)**
- **Visual Golden Baseline**:
  - `visual_audit --release --features qa-capture`: **64 PNGs** captured in `.tmp/r2_baselines/visual_stage1/`
  - `fusion_bench --release`: **6 PNGs** (1920×1080) captured in `.tmp/r2_baselines/fusion_stage1/` from deterministic synthetic 512×512 archetypes in `.tmp/r2_baselines/fusion_inputs/`
  - SHA256 + resolution manifest committed at [r2_stage1_golden_manifest.json](r2_stage1_golden_manifest.json)

## 1. Codebase Size Baseline (`.rs` + `.hlsl`)

Total `native/crates/**/{*.rs,*.hlsl}`: **347 files / 147,916 LOC** (+13,474 LOC vs Round-1 Stage 1 `134,442`)

| Crate | Files | LOC | Share |
| :--- | ---: | ---: | ---: |
| `oly-gpui-app` | 127 | 66,609 | 45.0% |
| `oly-engine` | 58 | 21,356 | 14.4% |
| `oly-render` | 32 | 14,828 | 10.0% |
| `oly-ui` | 39 | 13,379 | 9.0% |
| `oly-core` | 27 | 9,199 | 6.2% |
| `amll-lyrics-d3d11` | 16 | 7,831 | 5.3% |
| `oly-platform-win` | 28 | 6,808 | 4.6% |
| `amll-lyrics-core` | 6 | 4,411 | 3.0% |
| `oly-contracts` | 9 | 2,748 | 1.9% |
| `oly-qa` | 5 | 747 | 0.5% |

## 2. Release Microbenchmark Baseline (Mean / P50 / P95 / P99)

### `oly-core` (`cargo bench -p oly-core --bench hotpaths`)
| Benchmark | Mean | P50 | P95 | P99 |
| :--- | ---: | ---: | ---: | ---: |
| `timeline_sync_steady_120rows` | 12.9 ns/op | 12.8 ns | 12.9 ns | 14.9 ns |
| `timeline_sync_step_16ms` | 14.2 ns/op | 14.1 ns | 14.2 ns | 36.2 ns |
| `timeline_sync_seek_120rows` | 162.1 ns/op | 160.5 ns | 173.3 ns | 207.8 ns |
| `texture_cache_churn_1024` | 49.6 ns/op | 47.0 ns | 62.4 ns | 137.8 ns |
| `spring_update_120rows` | 841.4 ns/op | 836.0 ns | 868.0 ns | 1,010.5 ns |
| `memory_lifecycle_step_steady` | 0.4 ns/op | 0.4 ns | 0.4 ns | 0.5 ns |
| `memory_lifecycle_step_cycle` | 15.7 ns/op | 15.7 ns | 15.8 ns | 17.8 ns |

### `oly-engine` (`cargo bench -p oly-engine --bench hotpaths`)
| Benchmark | Mean | P50 | P95 | P99 |
| :--- | ---: | ---: | ---: | ---: |
| `parse_lrc_time` | 43.5 ns/op | 43.4 ns | 46.7 ns | 58.0 ns |
| `parse_ttml_time` | 56.3 ns/op | 56.1 ns | 56.2 ns | 67.2 ns |
| `is_placeholder` | 5.0 ns/op | 5.0 ns | 5.0 ns | 5.0 ns |
| `parse_lrc_80lines` | 32.68 µs/op | 31.91 µs | 44.40 µs | 51.50 µs |
| `parse_ttml_60lines` | 62.70 µs/op | 62.60 µs | 68.50 µs | 93.67 µs |
| `to_simplified_26chars` | 505.5 ns/op | 503.8 ns | 517.2 ns | 555.2 ns |
| `compare_track` | 3.68 µs/op | 3.64 µs | 4.01 µs | 4.55 µs |

### `oly-render` (`cargo bench -p oly-render --bench hotpaths`)
| Benchmark | Mean | P50 | P95 | P99 |
| :--- | ---: | ---: | ---: | ---: |
| `extension_working_grid_1024` | 4.98 ms/op | 4.94 ms | 5.39 ms | 5.54 ms |
| `extension_working_grid_2048` | 4.99 ms/op | 4.94 ms | 5.41 ms | 5.41 ms |
| `analyze_extension_from_grid` | 3.12 ms/op | 3.11 ms | 3.24 ms | 3.32 ms |
| `analyze_extension_cut_072` | 3.12 ms/op | 3.10 ms | 3.35 ms | 3.37 ms |
| `prepare_artwork_1024` | 17.79 ms/op | 17.70 ms | 18.05 ms | 20.12 ms |
| `video_color_sync_ingest_64` | 187.88 µs/op | 191.47 µs | 212.76 µs | 232.52 µs |

## 3. `fusion_bench` 6-Archetype Baseline Metrics (`1920×1080`)
| Cover | `cut` | `inset` | `right_L` | `topR_L` | `white_p` | `grain` | `drift` | `max_clutter` |
| :--- | ---: | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| `01_sky_sticker` | 1.00 | 0.015 | 0.71 | 0.64 | 0.00 | 0.00 | 0.78 | 1.00 |
| `02_grad_grain` | 1.00 | 0.015 | 0.30 | 0.40 | 0.00 | 0.56 | 1.00 | 0.00 |
| `03_dark_top_light_bot` | 1.00 | 0.015 | 0.33 | 0.09 | 0.00 | 0.00 | 0.70 | 0.00 |
| `04_night_clutter` | 1.00 | 0.015 | 0.03 | 0.03 | 0.00 | 0.00 | 0.00 | 0.00 |
| `05_white_studio` | 1.00 | 0.015 | 0.31 | 0.33 | 1.00 | 0.00 | 0.22 | 0.00 |
| `06_black_cyan` | 1.00 | 0.015 | 0.02 | 0.02 | 0.00 | 0.00 | 0.00 | 0.00 |

## 4. Note on Cold-Start & Multi-State Memory Probes
- A live `overlyrics.exe` process (PID 30880) was active during Stage 1, so we recorded its live steady memory (265.1 MiB WS / 271.1 MiB Private) without killing it or touching `%APPDATA%`.
- Detailed 5-state VRAM/alloc profiling will be run in an isolated QA harness (no `%APPDATA%` mutation, no single-instance mutex) during Stage 6A.
