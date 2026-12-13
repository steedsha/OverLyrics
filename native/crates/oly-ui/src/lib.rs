//! Reusable Liquid Glass GPUI component, motion, geometry, color, and Win32 overlay toolkit.
//!
//! This crate intentionally has zero dependency on music/lyrics business logic
//! (`oly-engine`, `oly-contracts`, `oly-platform-win`) so any GPUI desktop app can reuse it.

pub mod chrome;
pub mod color;
#[cfg(windows)]
pub(crate) mod d3d;
pub mod dda;
pub mod details;
pub mod elastic;
pub mod geometry;
pub mod glass;
pub mod glass_pass;
pub mod interaction;
pub mod panel_motion;
pub mod rubber;
pub mod scrollbar;
pub mod specular;
pub mod spring;
pub mod text_input;
pub mod theme;
pub mod win32_window;
pub mod window_shadow;
