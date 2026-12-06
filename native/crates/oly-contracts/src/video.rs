//! Shared video colour-space contracts between platform decoders and GPU render passes.

/// The YCbCr matrix the stream declares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColourMatrix {
    /// ITU-R BT.601 (SD, `smpte170m`).
    Bt601,
    /// ITU-R BT.709 (HD).
    Bt709,
}

/// The nominal range the stream declares.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ColourRange {
    /// Studio swing: Y 16..235, C 16..240.
    Limited,
    /// PC swing: 0..255.
    Full,
}

/// The colour facts a stream declares, straight from the media type.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ColourSpace {
    pub matrix: ColourMatrix,
    pub range: ColourRange,
    /// Transfer characteristic as a raw string ("bt709", "smpte170m", ...).
    pub transfer: String,
}
