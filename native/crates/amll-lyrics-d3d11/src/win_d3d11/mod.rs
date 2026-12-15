//! Modular Windows DirectWrite + D3D11 lyric surface renderer.

mod atlas;
mod desktop;
mod fonts;
mod layout_cache;
mod quads;
mod renderer;
mod shaders;
mod targets;

#[cfg(test)]
mod tests;

pub use desktop::{
    DesktopFallback, DesktopHorizRow, DesktopInterlude, DesktopLyricScene, DesktopShadow,
    DesktopVertCol, DesktopVertToken,
};
pub use renderer::LyricSurfaceRenderer;
pub use shaders::{OutputAlphaMode, ShaderBundle, compile_builtin_shaders};
