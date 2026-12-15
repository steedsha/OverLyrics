//! Windows DirectWrite + D3D11 shared-surface lyric renderer.
//!
//! Integration contract with OverLyrics (matches `oly-render::background::gpu`):
//! - Construct with [`LyricSurfaceRenderer::from_device_with_fonts`] (passing the
//!   host's embedded/decompressed font bytes) or [`LyricSurfaceRenderer::from_device`]
//!   using GPUI's shared `ID3D11Device` / `ID3D11DeviceContext`.
//! - Call [`LyricSurfaceRenderer::set_output_alpha_mode`] with
//!   [`OutputAlphaMode::Straight`] when compositing through GPUI's
//!   `surface_pipeline` (`SrcBlend = SRC_ALPHA`), or leave the default
//!   [`OutputAlphaMode::Premultiplied`] for Direct2D / DXGI premultiplied blits.
//! - Call [`LyricSurfaceRenderer::resize_scaled`] on viewport or DPI changes
//!   (keeping [`LyricFrame`] and [`LyricStyle`] in logical DIPs while rendering
//!   at native physical pixel resolution).
//! - Call [`LyricSurfaceRenderer::render`] with `clear_rgba = [0.0; 4]` for a
//!   transparent overlay.
//! - Hand [`LyricSurfaceRenderer::present_texture_handle`] (`&ID3D11Texture2D`,
//!   `DXGI_FORMAT_B8G8R8A8_UNORM`) directly to OverLyrics's `register_gpu_surface`.
//! - Call [`LyricSurfaceRenderer::release_targets`] when switching back to the
//!   classic renderer or hiding the window to reclaim GPU VRAM immediately.

#![allow(unsafe_code)]

#[cfg(target_os = "windows")]
mod win_d3d11;

#[cfg(target_os = "windows")]
pub use win_d3d11::{
    DesktopFallback, DesktopHorizRow, DesktopInterlude, DesktopLyricScene, DesktopShadow,
    DesktopVertCol, DesktopVertToken, LyricSurfaceRenderer, OutputAlphaMode, ShaderBundle,
    compile_builtin_shaders,
};
