# OverLyrics Historical Bug & Regression Guard Ledger

> Established in Stage 1 (`baseline/pre-stage1` = `75eb598`). Every item below represents a verified historical fix or hard invariant that MUST NEVER regress across Stages 2–7.

## 1. Vendored GPUI 0.3.0 & Win32 Platform (`native/vendor/` + `oly-ui/src/win32_window/`)
| ID | Historical Issue / Patch | Guard / Verification | Must-Not-Delete Defense |
| :--- | :--- | :--- | :--- |
| `REG-01` | Transparent DWM frame 1px grey border & 8px Win11 corner mismatch (`OLY-04`, `97bb3ed`) | `visual_audit` scenes `05..19`, `31..62` | `configure_dwm_transparent_frame`, `accent_flags = 0` for `3\|4\|5`, `SharedHostBackdrop` |
| `REG-02` | Borderless resize edges & `HTCAPTION` hover flicker (`OLY-05`, `97bb3ed`) | `gpui_platform_windows/src/events.rs` `TME_LEAVE \| TME_NONCLIENT`, idle `WM_NCMOUSEMOVE` dedup | Zero-NC `WM_NCCALCSIZE` + paired 8-direction `WM_NCHITTEST` |
| `REG-03` | Closed window callbacks & IME OOM / unaligned `&[u16]` (`#858/#969/#988`, `bb5fe08`) | `closed.get() \|\| destroyed.get()` guard in `events.rs` | Skip `WM_MOUSELEAVE`/`WM_NCHITTEST` after close; check negative `ImmGetCompositionStringW` |
| `REG-04` | GPU VRAM retained on hidden/closed window (`#707`, `cd830d3`) | `DirectXRendererDevices` last field + `ClearState()`/`Flush()` in `Drop` | Field ordering & explicit D3D11 drop flush |
| `REG-05` | Sprite atlas edge bleed on scale/rotate (`#370/#473`, `f06c131`; `OLY-03`) | `oly-ui`/`amll-lyrics-d3d11` atlas tests | 2px gutter + texel-center clamp + `MAX_BLURRED_GLYPH_TILES = 2048` |
| `REG-06` | `ShadowCache` retired (`321cfbc`) | 240Hz A/B verified; do not reintroduce | Use native GPUI 0.3.0 Levien shadow + `OLY-07` TPDF dithering |
| `REG-07` | Win11 23H2 `AcquireNextFrame` black over `WDA_EXCLUDEFROMCAPTURE` | Known OS limitation (`docs/STATUS.md`); `DdaHub` `AcquireNextFrame(0)` non-blocking + reset on `OpenSharedResource` failure | Non-blocking DDA timeout & `hide_window` reset |

## 2. Rendering, Glass & Visual Fidelity (`oly-render`, `oly-ui`, `amll-lyrics-d3d11`)
| ID | Historical Issue | Guard / Verification | Must-Not-Delete Defense |
| :--- | :--- | :--- | :--- |
| `REG-08` | Dark-gradient 8-bit banding (`v1.2.8`) | `visual_audit` scenes `01..09`; `oly-render` parity tests | C¹ soft-knee luminance compression + TPDF IGN dithering |
| `REG-09` | HDR classic immersion overexposure (`v1.2.8`, `OLY-02`) | `oly-render` tests + HDR blit path | `DestBlendAlpha = INV_SRC_ALPHA` + `saturate(color.a)` + DSV unbind |
| `REG-10` | Light-theme `nocover_island` white-on-white controls (`v1.2.8`) | `visual_audit` light scenes + `oly-ui` glass tests | `chrome::set_light_theme(island_light)` |
| `REG-11` | 4K/Fusion `RowAtlas` overflow flicker (`v1.2.4`) | `amll-lyrics-d3d11` tests | `2048×2048 A8` atlas sizing + physical gutter |
| `REG-12` | Collapsed `WindowModeToggle` missing GPU liquid glass bubble (`75eb598`) | `lenses.rs` `is_more_dock_btn` gate (`cl.mode_bar.expand > 0.05`) + `surface_alpha: lens_alpha` | Do not multiply collapsed toggle lens opacity by `cl.mode_bar.expand` |

## 3. Window Modes, Layout & Interaction (`oly-gpui-app`)
| ID | Historical Issue | Guard / Verification | Must-Not-Delete Defense |
| :--- | :--- | :--- | :--- |
| `REG-13` | `Mini -> Wallpaper` clamped to `380×176` (`v1.2.6`, `v1.2.9`) | `wallpaper_mode_uses_window_profile_regardless_of_previous_mode` | Guard Mini clamp & `set_resizable` against `wp.active`; clear pending transitions |
| `REG-14` | Portrait mode vertical swipe conflict & non-draggable cover/empty area (`75eb598`) | `portrait_mode_drag_regions_cover_empty_space_and_exclude_lyric_rows` | Click-only toggle on `PortraitCover`/`PortraitLyricPeek`; drag > 5px -> `start_window_drag` (`is_left_mouse_down()` guard); `drag_metrics.lyric_viewport = Box4::default()` in `Mode::Lyrics` |
| `REG-15` | Taskbar lyrics hidden behind taskbar on click (`v1.2.8`) | `desktop_lyrics/view/mod.rs` | `is_taskbar_above` + `raise_above_taskbar` |
| `REG-16` | `About` settings page index drift (`4891412`) | `application_pages_resolves_about_dynamically` | Resolve `"关于"` dynamically, never hardcode index `6` |
| `REG-17` | `MoreDock` mid-expansion temporary scroll chevrons snap | `more_dock_expands_directionally_and_splits_tools_in_narrow_windows` | Compute overflow at target width, not mid-animation width |
| `REG-18` | `SetWindowPos` re-entering `Window::draw` (`WM_SIZE`/`WM_MOVE`) | `desktop_lyrics/view/geometry.rs` & `win32_window::start_window_drag` (`PostMessageW`) | Never synchronously trigger Win32 size/move modal loops inside GPUI callbacks |
| `REG-19` | `PickerOwner` isolation across Main / Desktop / Wallpaper (`v1.2.9`) | `oly-gpui-app` tests | Keep owner tagging so Wallpaper manual search works while Desktop Lyrics is open |
| `REG-20` | Outgoing motion cover lingering on track switch (`v1.2.9`) | `live_flow.rs` + `motion_worker.rs` generation check | Retire outgoing motion surface immediately on track change |

## 4. Lyrics Core, Matching, Translation & Security (`oly-contracts`, `oly-core`, `oly-engine`, `amll-lyrics-core`)
| ID | Historical Issue | Guard / Verification | Must-Not-Delete Defense |
| :--- | :--- | :--- | :--- |
| `REG-21` | `Timeline::sync` NaN/Inf poison & `playing ⊆ highlighted` | `oly-core/src/kani_proofs.rs` + unit tests | Finite guards before updating timeline state |
| `REG-22` | Paused / manual browsing unintended auto-return | `amll-lyrics-core/src/stage/tests.rs` | Never auto-return while paused; re-anchor visual offset on interrupt |
| `REG-23` | AMLL multi-line karaoke spring wave jump (`!overflow_changed`, `v1.2.8`) | `amll-lyrics-core/src/stage/tests.rs` | Keep `!overflow_changed` gate & non-overlapping row invariants |
| `REG-24` | Censored title match symmetry & duration guard (`992a4d0`, `77819f7`) | `oly-engine` property & matching tests | Duration guard + symmetric censored title matching |
| `REG-25` | Custom `aiBaseUrl` leaking built-in API credential | `oly-contracts/tests/translation_settings.rs` | Never forward official key to non-official endpoint; preserve key on disk |
| `REG-26` | `ConfigStore` compatibility & atomic write (`docs/gpui/CONFIG_COMPAT.md`) | `oly-core/tests/config_compat.rs` | Preserve unknown keys; non-boolean override must not shadow defaults |
| `REG-27` | QRC/KRC/YRC embedded bilingual merge & untrusted lyric fuzzing (`v1.2.4`, `ff08e2b`) | `native/fuzz/fuzz_targets/{krc_decrypt,lyric_parsers}.rs` | Bounded, panic-free decryption & parsing |

## 5. Round-2 Additions: v1.3.0 & Extended Fusion v4 (`137e221..be6eee1`)
| ID | Historical Issue / Milestone | Guard / Verification | Must-Not-Delete Defense |
| :--- | :--- | :--- | :--- |
| `REG-28` | `FigmaGlassSpec::lerp` field mismatch from v1.3.0 checkpoint (`575f2d0`) | `oly-ui` unit & glass tests | Interpolate every field of `FigmaGlassSpec` without drift |
| `REG-29` | Extended Fusion v4 optical archetypes (solid Brat green, Morandi white studio, black+cyan void, dark-top/light-bottom, night sky zero upward bleed, sticker/canopy rejection) (`2027242`, `3519a28`) | `oly-render` `extension::tests` + `fusion_gpu::tests` + `fusion_bench` 6-cover matrix | Keep per-row seam LUT semantics, W2 Morandi rules, and TPDF dithering |
| `REG-30` | Hinted CFF OTF font disk-mapping & 1x native DPI lyric rasterization (`d83fee2`) | `player/fonts.rs` tests + `amll-lyrics-d3d11` tests | Keep `materialize_embedded_font` + `MAPPED_FONT_PATHS` (prevents DirectWrite private-heap bloat) & stale hash pruning |
| `REG-31` | `MemoryLifecycle` 4-tier hysteresis (`Active -> SoftIdle -> DeepIdle -> Hidden`) (`f28316b`) | `oly-core/src/memory.rs` tests | Keep grace periods & `mark_hidden_immediate` swapchain/trim scheduling |
| `REG-32` | `AppPaths` legacy migration, custom root relocation & overlap blocking (`f28316b`) | `oly-core/src/paths.rs` tests | Keep overlap guard, writability probe, and atomic bootstrap write |
| `REG-33` | Aspect resize lock off-top height collapse (`f28316b`) | `oly-ui/src/win32_window/hooks.rs` `aspect_lock_rejects_off_top_height_collapse_and_preserves_width` | Keep `WM_NCLBUTTONDBLCLK`/`SC_MAXIMIZE` suppression & height-collapse guard |
| `REG-34` | Apple Music unauthenticated zero-HTTP & public AMP collision gate (`f28316b`) | `oly-engine/src/apple_music.rs` tests | Keep zero-HTTP shortcut when logged out, strict artist/album gate, and network cooldown |
| `REG-35` | Cross-lang rescue kana filter & NetEase/AMLL DB fallback (`f28316b`) | `oly-engine/src/service/search/rescue.rs` tests | Keep kana filter blocking Japanese kanji false positives |
| `REG-36` | `PresenceState` / `should_retire_motion` cross-track & mid-fade freeze guards (`3519a28`, `f28316b`) | `oly-gpui-app/src/player/view/state.rs` tests | Keep `track_gen` & frozen-switch retirement checks |
| `REG-37` | `FusionCacheKey` 1/1000 quantization preventing 239 Hz asymptotic creep redraws (`3519a28`) | `oly-gpui-app/src/player/scene/mod.rs` & `tick.rs` | Do not feed raw unquantized smoothed f32 into cache key |
| `REG-38` | `step_tooltip` test coupled to live OS `is_left_mouse_down()` (`be6eee1` baseline flake) | Logged as `BUG-R2-01` (fix in Stage 5 by injecting `mouse_down: bool`) | Keep tooltip dwell wait (500ms grace / 1100ms total) & sibling reset |
