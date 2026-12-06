# `oly-ui` — Self-Contained Liquid Glass GPUI Component Toolkit

`oly-ui` is a self-contained GPUI desktop UI toolkit implementing Apple iOS 26 / Figma Liquid Glass optics on D3D11, tactile spring & jelly rubber-band physics, GPU cursor specular lighting, native Windows CJK IME text input, and Win32 transparent overlay utilities.

It has **zero dependency** on OverLyrics business crates (`oly-engine`, `oly-contracts`, `oly-core`, `oly-render`, `oly-platform-win`) and keeps **100% public API compatibility** with OverLyrics's existing `oly-ui` surface so it can be plugged back into OverLyrics cleanly.

## Modules

| Module | Contents |
| :--- | :--- |
| `theme` | Three-state `ThemeMode` (`Light` / `Dark` / `Clear`, mapping directly to OverLyrics's `"light" | "dark" | "glass"` config), plus explicit `Theme` value object |
| `glass` / `glass_pass` | `GlassPanel` D3D11 scene-sampling hook (with edge-clipped backdrop alignment), `FigmaGlassPreset` (`FrostVeil`, `ClearCrystal`, `LensBulge`, `PrismWarp`), `FigmaGlassSpec::{for_theme, for_dark, for_clear, for_overlay, for_pill}`, HLSL `shaders/glass.hlsl` |
| `specular` | GPU cursor-tracked radial sheen & proximity rim lighting (`SpecularLayer`, `SpecularItem`, HLSL `shaders/specular.hlsl`) |
| `chrome` | Liquid Glass controls & vector icons: `paint_slider`, `paint_switch_with_accent`, `SegmentedLens` + `lens_slot_magnification`, `paint_stepper`, `paint_choice_pill*`, `paint_menu_row`, `paint_list_item`, `paint_glass_button`, `paint_glass_input_selectable`, `paint_hsv_palette`, `paint_sidecar_glass_frame`, `paint_badge`, `paint_toast_pill`, `paint_scrollbar_capsule`, pseudo-3D perspective boxes (`paint_perspective_round_box`), `with_theme_mode` / `with_light_theme` |
| `text_input` | `TextFieldState` single-line editor with drag selection, keyboard navigation, and UTF-16 ↔ UTF-8 Windows IME bridge for GPUI `EntityInputHandler` |
| `rubber` | `RubberStretch` damped jelly drag-stretch with safe-bounds clamping and subtle Z-lift |
| `elastic` | `Elastic` rubber-band pointer deformation & `PressGesture` drag-out cancellation |
| `interaction` | `Feedback` (hover/press/flash/hop), `StepperRepeat` (hold auto-repeat + Shift 10x), `panel_pixels`, `state_icon_spring` |
| `panel_motion` | Frame-rate-independent (60–240Hz) `PanelMotion` spring & specular light tracking |
| `details` | Compact control geometry (`SwitchDrag`, `switch_knob`, `side_panel_sized`) |
| `scrollbar` | Scrollbar hit-test & capsule geometry helpers |
| `spring` | Standalone damped harmonic spring solver (`Spring`, `SpringParams`) |
| `geometry` | `Box4` 2D rectangle primitive |
| `color` | `rgb_to_hsv`, `hsv_to_rgb`, `is_dark_color`, `smoothstep01` |
| `win32_window` | Borderless transparent overlay setup (`DWMWCP_DONOTROUND`, `DWMWA_COLOR_NONE`), click-through toggle, physical-pixel move/resize, global cursor polling & hotkey listener |

## OverLyrics Re-Integration Checklist

When plugging `oly-ui-lab/crates/oly-ui` back into `OverLyrics/native/crates/oly-ui`:

1. **Drop-in API Parity**: Every public symbol used by `OverLyrics/native/crates/oly-gpui-app` is preserved; `oly-ui` no longer needs `oly-core` or `oly-render` dependencies (self-contained `spring` + `glass_pass`).
2. **Switch Theme Scoping**: Replace `chrome::with_light_theme(light, ...)` with `chrome::with_theme_mode(ThemeMode::from_config_str(...), ...)` to unlock the unified three-state `Light / Dark / Clear` styling across Settings, Desktop Lyrics popovers, Close Dialog, and Wallpaper Control Bar.
3. **Deduplicate Local OverLyrics Helpers**:
   - Delete local `paint_hsv_palette` in `desktop_lyrics/popovers/more.rs` → call `oly_ui::chrome::paint_hsv_palette`.
   - Delete local `paint_sidecar_glass_frame` in `view/frame_paint.rs` → call `oly_ui::chrome::paint_sidecar_glass_frame` (or upgrade popovers to `GlassPanel` + `FigmaGlassSpec::for_overlay`).
   - Replace hand-rolled status badges / toast pills / 2-size scrollbar paint with `chrome::{paint_badge, paint_toast_pill, paint_scrollbar_capsule}`.
   - Hook `TextFieldState` into Settings inputs (`Control::Text`, `CustomModel`, `ArtistAlias`) for native Chinese IME + drag selection.
   - Hook `StepperRepeat` into Desktop Lyrics / Wallpaper offset steppers for hold-to-repeat + Shift-10x.
4. **Optional Shader Sync**: If `oly-render` still keeps its own `glass/gpu.rs` for non-UI callers, either sync `shaders/glass.hlsl` + `FigmaGlassSpec` or re-export `oly_ui::glass_pass`.
