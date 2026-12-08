//! Small paint helpers shared by the player's window chrome: text, vector
//! icons, buttons and sliders.
//!
//! Everything here draws into the window's own scene through the public paint
//! API, so the chrome shares one GPU device and one frame with the lyrics
//! instead of standing up a second surface.

mod controls;
mod panels;
mod primitives;
mod segmented;
mod text;
mod theme;

pub use controls::*;
pub use panels::*;
pub use primitives::*;
pub use segmented::*;
pub use text::*;
pub use theme::*;
