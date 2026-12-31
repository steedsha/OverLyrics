# GPUI 上游版本与最小 fork 记录

更新时间：2026-12-25（迁移至官方独立仓库 `zed-industries/gpui` `0.3.0`，去 `gpui-kit` 化）

## 1. 版本钉死

| 组件 | 版本 | 来源 |
| --- | --- | --- |
| `gpui` | `=0.3.0`（精确钉死，tag `v0.3.0` / `531fd5df2f`） | crates.io（本地 `native/vendor/gpui` 覆写） |
| `gpui_platform` | `=0.3.0` | crates.io（未修改） |
| `gpui_platform_windows` | `=0.3.0` | crates.io（本地 `native/vendor/gpui_platform_windows` 覆写） |
| `gpui_renderer_d3d11` | `=0.3.0` | crates.io（本地 `native/vendor/gpui_renderer_d3d11` 覆写） |
| Rust toolchain | `rustc 1.100.0 (0ef1bc386 2026-11-09)` | 与上游 `zed-industries/gpui` 一致 |

原 `gpui-kit` / `gpui-pre` / `gpui-fast` 传递依赖已完全移除；`Cargo.lock` 与 `cargo tree` 中 `gpui`、`gpui_platform_windows`、`gpui_renderer_d3d11` 各仅存在唯一一份实例，确保 `ID3D11Device` 与 GPUI 类型不分裂。

## 2. 重定向方式与差异审计

`native/Cargo.toml`：

```toml
[patch.crates-io]
gpui = { path = "vendor/gpui" }
gpui_platform_windows = { path = "vendor/gpui_platform_windows" }
gpui_renderer_d3d11 = { path = "vendor/gpui_renderer_d3d11" }
```

纯净上游 crates.io `0.3.0` 源码作为独立基准提交 `c2c910f` 入库。任意时刻均可执行下列命令查看精确的本地差异：

```bash
git diff c2c910f..HEAD --stat -- native/vendor/gpui native/vendor/gpui_platform_windows native/vendor/gpui_renderer_d3d11
```

## 3. 本地扩展清单（`OLY-01..08`）

所有本地改动均在源码中标注 `// [OLY-PATCH: OLY-0X]`，按职责分为 8 项：

| 编号 | 模块 | 范围 | 说明 |
| --- | --- | --- | --- |
| `OLY-01` | Windows Custom Surface、GPU 直通、`present_statistics`、`open_window_sync` | `gpui`, `gpui_platform_windows`, `gpui_renderer_d3d11` | 补齐上游仍为空实现的 Windows `draw_surfaces`，支持圆角/透明度/`pre_draw` 帧快照钩子、同设备 `ID3D11Device` 借出与零拷贝纹理注册、DXGI `GetFrameStatistics` 帧时统计；`surface_pipeline` 使用 `D3D11_DEPTH_WRITE_MASK_ZERO` 与上游深度缓冲协作，hook 后精确恢复含 depth range 的 viewport 与 DSV；公开 `App::open_window_sync` 保持 Win32 弹窗同步生命周期。 |
| `OLY-02` | HDR scRGB 16F 输出（`HdrBlitPipeline` + `set_hdr_output`） | `gpui`, `gpui_platform_windows`, `gpui_renderer_d3d11` | 支持可选 `DXGI_FORMAT_R16G16B16A16_FLOAT` scRGB 输出与 10-bit TPDF 抖动高光平滑提亮，驱动不支持时自动回落 SDR；blit 阶段解绑 DSV 避免与深度缓冲冲突。 |
| `OLY-03` | 歌词专用字形通路与亚像素 Quad | `gpui`, `gpui_renderer_d3d11` | `paint_lyric_glyph`、`lyric_raster.rs`（2px 透明护边 + 1 texel 内缩）、`AtlasKey::BlurredGlyph` 与 `MAX_BLURRED_GLYPH_TILES = 2048` LRU 上限、`MonochromeSprite`/`SubpixelSprite` 32B 歌词遮罩/羽化 ABI 与 4-tap 缩小时区域滤波、`paint_subpixel_quad`。 |
| `OLY-04` | WinRT `SharedHostBackdrop` 自定义圆角毛玻璃与透明 DWM 去框 | `gpui`, `gpui_platform_windows`, `gpui_renderer_d3d11` | 跨窗口共享 `Compositor` 与 `HostBackdropBrush`，新增 `Window::set_corner_radius` 与 Win11 `DirectComposition` 顶层组合链（`CreateSwapChainForComposition` + `GaussianBlurEffect` / `CompositionRoundedRectangleGeometry` 裁剪），使透明毛玻璃窗口在任意自定义圆角（如 `16–22px`）下保持圆角内背景模糊且与沉浸/DDA 圆角完全一致；`configure_dwm_transparent_frame` 关闭 Win11 默认 1px 灰边与 8px 系统圆角，`accent_flags` 对 `3|4|5` 清零。 |
| `OLY-05` | Windows 窗口控制与无边框交互增强 | `gpui`, `gpui_platform_windows` | 全屏任务栏隐藏增强（清理 `WS_MAXIMIZE` + `ITaskbarList2::MarkFullscreenWindow`）、`Window::set_bounds`、`Window::set_resizable`、`Window::hide_cursor_until_mouse_moves`；零非客户区 `WM_NCCALCSIZE` + 成对 8 方向 `WM_NCHITTEST` 缩放、`HTCAPTION` 跨界 hover 防闪烁、静止鼠标去重与初始焦点激活。 |
| `OLY-06` | 磁盘映射字体加载（`add_font_files`） | `gpui`, `gpui_platform_windows` | 通过 DirectWrite `CreateFontFileReference` 直接磁盘映射内置字体缓存，避免常驻私有堆拷贝。 |
| `OLY-07` | 阴影 8-bit TPDF 抖动 | `gpui_renderer_d3d11` | 在上游新 Levien `shadow_fragment` 输出 alpha 前叠加轻量 TPDF 抖动，消除深色阴影在灰底上的 8-bit 色带。 |
| `OLY-08` | 无损裁剪未用图像解码器特性 | `gpui`, `gpui_platform_windows` | 将 `image` 特性裁剪为 `bmp/gif/ico/jpeg/png/webp`（移除 `exr/tiff/dds/hdr/pnm/qoi/ff/tga/rayon`），关闭 `resvg` 未用的 `raster-images`，在不影响功能前提下缩减 Release 体积。 |

**本次升级已清理的旧补丁**：
- 懒分配 MSAA 路径缓冲：上游 `0.3.0` 已彻底移除 MSAA 离屏路径缓冲，改用解析曲线 `PathTile` 渲染，无需再维护。
- `ShadowCache`（~480 行）：上游 `0.3.0` 已切换至高性能 Levien 阴影近似 + 深度缓冲；经 1920×1080 @ 240 Hz 三层封面大阴影实机 A/B 压测确认帧时与 GPU 负载零退化（Missed VSync 反而降低），已正式永久废弃。

## 4. 上游 12 月修复 Cherry-Pick 清单（`UPSTREAM-CHERRY-PICK`）

在 crates.io `0.3.0`（2026-12-09）基础上，按独立 commit 合入了 `zed-industries/gpui@main` 12 月下旬的 3 组高价值 Windows 修复：

| 上游 PR / Commit | 目标 crate | 说明 |
| --- | --- | --- |
| `#707` (`7d6e258c`) | `gpui_renderer_d3d11` | `DirectXRendererDevices` 置为 `D3D11Renderer` 末字段并在 `Drop` 中执行 `ClearState()` + `Flush()`，关窗/隐藏到托盘立即归还 GPU 显存，不等下一帧；`pre_draw` 每次重绑 `rasterizer_state`。 |
| `#370` (`d3d0489b`) + `#473` (`16d33806`) | `gpui_renderer_d3d11` | `PolychromeSprite` 与 `SubpixelSprite` 纹理采样钳位至 atlas tile 最外层 texel 中心，消除放大/旋转边缘串色。 |
| `#858` (`dcda1819`) + `#969` (`b0a2d07d`) + `#988` (`7e1c85da`) | `gpui_platform_windows` | 关闭窗口后跳过残留 `WM_MOUSELEAVE` / `WM_NCHITTEST` 回调；`ImmGetCompositionStringW` 返回负错误码时安全返回 `None` 避免 OOM 崩溃与未对齐 `&[u16]` 读取。 |

## 5. 着色器编译

`gpui_renderer_d3d11/build.rs` 在 `SHADER_MODULES` 中追加了 `"surface"`（共 9 个模块）。Windows 本地和 CI 构建会自动通过 `fxc.exe` 编译 `src/shaders.hlsl`（Debug 用 `/Od /Zi`，Release 用 `/O3`）并嵌入二进制。

## 6. 实测差异统计（相对纯净 `0.3.0` 提交 `c2c910f`）

```text
native/vendor/gpui/Cargo.toml                              +1    -0
native/vendor/gpui/src/app.rs                              +3    -1
native/vendor/gpui/src/gpui.rs                             +3    -0
native/vendor/gpui/src/lyric_raster.rs                   +111    -0
native/vendor/gpui/src/platform.rs                       +106    -2
native/vendor/gpui/src/scene.rs                           +63    -0
native/vendor/gpui/src/text_system.rs                     +10    -0
native/vendor/gpui/src/window.rs                         +318    -0
native/vendor/gpui_platform_windows/Cargo.toml             +9    -0
native/vendor/gpui_platform_windows/src/direct_write.rs   +27    -0
native/vendor/gpui_platform_windows/src/events.rs        +115   -73
native/vendor/gpui_platform_windows/src/graphics.rs       +59    -0
native/vendor/gpui_platform_windows/src/window.rs        +592   -27
native/vendor/gpui_renderer_d3d11/Cargo.toml               +2    -0
native/vendor/gpui_renderer_d3d11/build.rs                 +3    -1
native/vendor/gpui_renderer_d3d11/src/directx_atlas.rs    +33    -8
native/vendor/gpui_renderer_d3d11/src/directx_renderer.rs +829  -38
native/vendor/gpui_renderer_d3d11/src/shaders.hlsl       +142    -5
```

## 7. 许可证与回滚锚点

- `native/vendor/gpui/LICENSE-APACHE`、`native/vendor/gpui_platform_windows/LICENSE-APACHE`、`native/vendor/gpui_renderer_d3d11/LICENSE-APACHE` 均原样保留（Apache-2.0）。
- 升级前基线标签：`pre-gpui-0.3.0-baseline`（`main` `992a4d0`）。
