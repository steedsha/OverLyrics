//! Shared video colour-space contracts between platform decoders and GPU render passes.

/// Maximum number of decoded-but-unpresented video samples the decoder may hold.
pub const VIDEO_MAX_PENDING_SAMPLES: usize = 3;

/// NV12 is planar Y followed by a packed interleaved UV plane at half
/// resolution: `w*h + (w/2)*(h/2)*2`.
pub fn video_nv12_bytes(width: u32, height: u32) -> u64 {
    let w = width as u64;
    let h = height as u64;
    w * h + (w / 2) * (h / 2) * 2
}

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
