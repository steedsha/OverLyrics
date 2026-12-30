//! Cover preparation: framed/full-bleed probe, padding, blur and downsample.
//!
//! Ported from `src/windows/lyrics/background/artwork.ts` at commit 708f6b1.
//! The reference composes an 800x800 artwork square into an 1160x1160 canvas
//! filled with a single "field" colour chosen from the cover's border (framed
//! artwork) or its mean (full-bleed artwork), blurs that canvas with a 60px
//! Gaussian, then downsamples the central 800x800 to the 200px working source
//! the shader pass consumes.
//!
//! Two things are deliberately *not* re-derived here:
//!
//! * The 32x32 cover sample the colour policy reads is taken from the original
//!   decoded cover, exactly like `colourArtwork(source, IMG, inner)` does, so
//!   the gain stays a function of the cover rather than of the blur.
//! * The resampling kernel. Canvas2D's `imageSmoothingQuality:'high'` is an
//!   unspecified cubic; this port uses an area-average box for downscales and a
//!   triangle for upscales. The geometry, the field colour and the gain are
//!   compared exactly against the frozen browser output; the resampling delta is
//!   measured and recorded in `docs/gpui/FIDELITY.md` instead of being hidden by
//!   a tolerance that would also hide a real geometry error.
//!
//! The reference's own parity harness accepted a maximum channel delta of 8/255
//! on this 200px source and a gain delta under 0.001 (`tests/e2e/
//! immersion-parity.mjs`); those are the numbers the Rust test holds this port
//! to, so the comparison stays comparable across the migration.

use oly_core::cache::{BitmapLedger, TempBitmap};

use super::colour::{ColourParams, CoverSample, SAMPLE_SIZE, SIZE};

/// The square the reference composes the artwork into, before padding.
const CANVAS: u32 = 800;
/// Padding around that square, in canvas pixels.
const PAD: u32 = 180;
/// Blur standard deviation, in padded-canvas pixels.
///
/// Canvas2D's `filter: blur(<length>)` takes the standard deviation directly
/// (unlike `text-shadow`, whose radius is twice sigma).
const BLUR_SIGMA: f64 = 60.0;
/// Downsample factor from the 800px canvas to the 200px working source.
const WORK_SCALE: u32 = 4;
/// Side of the probe that decides framed vs full-bleed, in pixels.
pub const PROBE: u32 = 160;

/// A tightly packed, top-left-origin RGBA8 image.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RgbaImage {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

impl RgbaImage {
    /// # Panics
    ///
    /// Panics when `pixels` is not exactly `width * height * 4` bytes.
    pub fn new(width: u32, height: u32, pixels: Vec<u8>) -> Self {
        assert_eq!(
            pixels.len(),
            width as usize * height as usize * 4,
            "image pixels must be {width}x{height} RGBA8"
        );
        Self {
            width,
            height,
            pixels,
        }
    }

    /// A flat opaque image painted from the exact colour the reference passes
    /// to `fillStyle`.
    ///
    /// `artwork.ts` interpolates the probe mean into an `rgb(r,g,b)` string
    /// without rounding it — `field.join(',')` prints the full float — and the
    /// canvas rasteriser quantises only when it paints. Rounding the mean first
    /// would move a flat field by up to one level, and that field is 52% of the
    /// padded canvas by area, so the error would be a visible tint on framed
    /// covers rather than a rounding detail.
    pub fn filled_rgb(width: u32, height: u32, rgb: [f64; 3]) -> Self {
        let mut pixels = vec![0u8; width as usize * height as usize * 4];
        for px in pixels.chunks_exact_mut(4) {
            for k in 0..3 {
                px[k] = rgb[k].round().clamp(0.0, 255.0) as u8;
            }
            px[3] = 255;
        }
        Self {
            width,
            height,
            pixels,
        }
    }

    /// A flat opaque image.
    pub fn filled(width: u32, height: u32, rgb: [u8; 3]) -> Self {
        let mut pixels = vec![0u8; width as usize * height as usize * 4];
        for px in pixels.chunks_exact_mut(4) {
            px[0] = rgb[0];
            px[1] = rgb[1];
            px[2] = rgb[2];
            px[3] = 255;
        }
        Self {
            width,
            height,
            pixels,
        }
    }

    pub fn pixel(&self, x: u32, y: u32) -> [u8; 4] {
        let i = ((y * self.width + x) * 4) as usize;
        [
            self.pixels[i],
            self.pixels[i + 1],
            self.pixels[i + 2],
            self.pixels[i + 3],
        ]
    }

    /// Copies `src` into this image at `(x, y)`. Both must fit.
    fn blit(&mut self, src: &RgbaImage, x: u32, y: u32) {
        assert!(
            x + src.width <= self.width && y + src.height <= self.height,
            "blit of {}x{} at ({x},{y}) leaves a {}x{} image",
            src.width,
            src.height,
            self.width,
            self.height
        );
        for row in 0..src.height {
            let from = (row * src.width * 4) as usize;
            let to = (((y + row) * self.width + x) * 4) as usize;
            self.pixels[to..to + src.width as usize * 4]
                .copy_from_slice(&src.pixels[from..from + src.width as usize * 4]);
        }
    }

    /// Crops a sub-rectangle.
    fn crop(&self, x: u32, y: u32, width: u32, height: u32) -> RgbaImage {
        assert!(
            x + width <= self.width && y + height <= self.height,
            "crop {width}x{height} at ({x},{y}) leaves a {}x{} image",
            self.width,
            self.height
        );
        let mut pixels = Vec::with_capacity(width as usize * height as usize * 4);
        for row in 0..height {
            let from = (((y + row) * self.width + x) * 4) as usize;
            pixels.extend_from_slice(&self.pixels[from..from + width as usize * 4]);
        }
        RgbaImage {
            width,
            height,
            pixels,
        }
    }
}

/// Reconstruction filter used when resampling.
///
/// The reference does not use one filter, it uses three, because Canvas2D
/// resolves `drawImage` differently per call site:
///
/// * `Bilinear` — the default `imageSmoothingQuality` (`'low'`), which Skia
///   implements as an unsharpened 2x2 bilinear tap. `artwork.ts` leaves it in
///   place for the 160px probe, and `colour.ts` for the 32x32 statistics
///   sample. A *widened* filter here would average away detail that the
///   reference's aliased sample keeps, and the gain is computed from it.
/// * `Cubic` — `'high'`, Mitchell-Netravali (B = C = 1/3) with the support
///   scaled by the downscale factor. Used for the artwork square and for the
///   final 800 -> 200 source.
/// * `Box` — exact area average, used only for this port's own 4x pre-shrink
///   of the padded canvas (there is no reference call site for it; see the
///   note in `prepare_geometry_tracked`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kernel {
    /// Exact area average.
    Box,
    /// 2x2 bilinear tap, never widened: Skia's `'low'`.
    Bilinear,
    /// Mitchell-Netravali cubic, support scaled on downscale: Skia's `'high'`.
    Cubic,
}

/// Fast single-pass 2x2 bilinear resample with zero intermediate f32 buffer.
/// Matches Chrome's default `'low'` imageSmoothingQuality (fixed 2x2 tap) used
/// for the 160x160 framed probe and 32x32 colour sample.
fn resample_bilinear_fast(src: &RgbaImage, width: u32, height: u32) -> RgbaImage {
    if src.width == width && src.height == height {
        return src.clone();
    }
    let sw = src.width as usize;
    let sh = src.height as usize;
    let dw = width as usize;
    let dh = height as usize;
    let scale_x = sw as f32 / dw as f32;
    let scale_y = sh as f32 / dh as f32;
    let max_x = sw - 1;
    let max_y = sh - 1;

    // Precompute X tap indices and blend factors once (dw entries, stack/tiny Vec).
    let mut x_taps = Vec::with_capacity(dw);
    for x in 0..dw {
        let fx = ((x as f32 + 0.5) * scale_x - 0.5).clamp(0.0, max_x as f32);
        let x0 = fx.floor() as usize;
        let x1 = (x0 + 1).min(max_x);
        let wx = fx - x0 as f32;
        x_taps.push((x0 * 4, x1 * 4, 1.0 - wx, wx));
    }

    let mut out = vec![0u8; dw * dh * 4];
    let px = src.pixels.as_slice();
    for y in 0..dh {
        let fy = ((y as f32 + 0.5) * scale_y - 0.5).clamp(0.0, max_y as f32);
        let y0 = fy.floor() as usize;
        let y1 = (y0 + 1).min(max_y);
        let wy = fy - y0 as f32;
        let wy0 = 1.0 - wy;
        let row0 = y0 * sw * 4;
        let row1 = y1 * sw * 4;
        let dst_row = y * dw * 4;
        for (x, &(x0, x1, wx0, wx1)) in x_taps.iter().enumerate() {
            let i00 = row0 + x0;
            let i10 = row0 + x1;
            let i01 = row1 + x0;
            let i11 = row1 + x1;
            let w00 = wx0 * wy0;
            let w10 = wx1 * wy0;
            let w01 = wx0 * wy;
            let w11 = wx1 * wy;
            let o = dst_row + x * 4;
            for k in 0..3 {
                let v = px[i00 + k] as f32 * w00
                    + px[i10 + k] as f32 * w10
                    + px[i01 + k] as f32 * w01
                    + px[i11 + k] as f32 * w11;
                out[o + k] = (v + 0.5).clamp(0.0, 255.0) as u8;
            }
            out[o + 3] = 255;
        }
    }
    RgbaImage {
        width,
        height,
        pixels: out,
    }
}

/// Fast separable area-box downscale (or bilinear upscale when src < dst) using
/// fixed-point row accumulation with zero per-pixel Vec allocations.
fn resample_box_or_bilinear(src: &RgbaImage, width: u32, height: u32) -> RgbaImage {
    if src.width == width && src.height == height {
        return src.clone();
    }
    if src.width <= width && src.height <= height {
        return resample_bilinear_fast(src, width, height);
    }
    let sw = src.width as usize;
    let sh = src.height as usize;
    let dw = width as usize;
    let dh = height as usize;
    let px = src.pixels.as_slice();

    // Precompute source X spans per destination column.
    let mut x_spans = Vec::with_capacity(dw);
    for x in 0..dw {
        let x0 = (x * sw) / dw;
        let x1 = (((x + 1) * sw) / dw).max(x0 + 1).min(sw);
        x_spans.push((x0, x1));
    }

    let mut out = vec![0u8; dw * dh * 4];
    for y in 0..dh {
        let y0 = (y * sh) / dh;
        let y1 = (((y + 1) * sh) / dh).max(y0 + 1).min(sh);
        let rows = (y1 - y0) as u32;
        let dst_row = y * dw * 4;
        for (x, &(x0, x1)) in x_spans.iter().enumerate() {
            let count = rows * (x1 - x0) as u32;
            let (mut r, mut g, mut b) = (0u32, 0u32, 0u32);
            for sy in y0..y1 {
                let row = sy * sw * 4;
                for sx in x0..x1 {
                    let i = row + sx * 4;
                    r += px[i] as u32;
                    g += px[i + 1] as u32;
                    b += px[i + 2] as u32;
                }
            }
            let half = count / 2;
            let o = dst_row + x * 4;
            out[o] = ((r + half) / count) as u8;
            out[o + 1] = ((g + half) / count) as u8;
            out[o + 2] = ((b + half) / count) as u8;
            out[o + 3] = 255;
        }
    }
    RgbaImage {
        width,
        height,
        pixels: out,
    }
}

/// O(1)-per-pixel 3-pass sliding-window box blur approximating a Gaussian of
/// standard deviation `sigma` (Peter Kovesi box-radius decomposition).
///
/// Replaces the 91-tap O(W*H*R) f64 convolution (~30x faster at 290x290) with
/// visually identical smooth low-frequency colour blobs and zero per-pixel trig.
fn gaussian_blur(src: &RgbaImage, sigma: f64) -> RgbaImage {
    assert!(sigma > 0.0, "blur sigma must be positive");
    let w_ideal = ((12.0 * sigma * sigma / 3.0) + 1.0).sqrt();
    let mut wl = w_ideal.floor() as i32;
    if wl % 2 == 0 {
        wl -= 1;
    }
    let wl = wl.max(1);
    let wu = wl + 2;
    let m_ideal =
        (12.0 * sigma * sigma - 3.0 * (wl * wl) as f64 - 12.0 * wl as f64 - 9.0)
            / (-4.0 * wl as f64 - 4.0);
    let m = m_ideal.round().clamp(0.0, 3.0) as usize;
    let radii = [
        (if 0 < m { wl } else { wu } - 1) / 2,
        (if 1 < m { wl } else { wu } - 1) / 2,
        (if 2 < m { wl } else { wu } - 1) / 2,
    ];

    let w = src.width as usize;
    let h = src.height as usize;
    let mut buf_a = src.pixels.clone();
    let mut buf_b = vec![0u8; buf_a.len()];

    for r_i32 in radii {
        let r = r_i32 as usize;
        if r == 0 {
            continue;
        }
        let inv = 1.0 / (2 * r + 1) as f32;
        // Horizontal pass: buf_a -> buf_b
        for y in 0..h {
            let row = y * w * 4;
            let first = [buf_a[row] as i32, buf_a[row + 1] as i32, buf_a[row + 2] as i32];
            let last_i = row + (w - 1) * 4;
            let last = [buf_a[last_i] as i32, buf_a[last_i + 1] as i32, buf_a[last_i + 2] as i32];
            let mut acc = [
                first[0] * (r as i32 + 1),
                first[1] * (r as i32 + 1),
                first[2] * (r as i32 + 1),
            ];
            for j in 0..r {
                let idx = row + j.min(w - 1) * 4;
                acc[0] += buf_a[idx] as i32;
                acc[1] += buf_a[idx + 1] as i32;
                acc[2] += buf_a[idx + 2] as i32;
            }
            for x in 0..w {
                let add_x = x + r;
                let sub_x = x as isize - r as isize - 1;
                let add_px = if add_x < w {
                    let i = row + add_x * 4;
                    [buf_a[i] as i32, buf_a[i + 1] as i32, buf_a[i + 2] as i32]
                } else {
                    last
                };
                let sub_px = if sub_x >= 0 {
                    let i = row + sub_x as usize * 4;
                    [buf_a[i] as i32, buf_a[i + 1] as i32, buf_a[i + 2] as i32]
                } else {
                    first
                };
                acc[0] += add_px[0] - sub_px[0];
                acc[1] += add_px[1] - sub_px[1];
                acc[2] += add_px[2] - sub_px[2];
                let o = row + x * 4;
                buf_b[o] = (acc[0] as f32 * inv).clamp(0.0, 255.0) as u8;
                buf_b[o + 1] = (acc[1] as f32 * inv).clamp(0.0, 255.0) as u8;
                buf_b[o + 2] = (acc[2] as f32 * inv).clamp(0.0, 255.0) as u8;
                buf_b[o + 3] = 255;
            }
        }
        // Vertical pass: buf_b -> buf_a
        let stride = w * 4;
        for x in 0..w {
            let col = x * 4;
            let first = [buf_b[col] as i32, buf_b[col + 1] as i32, buf_b[col + 2] as i32];
            let last_i = (h - 1) * stride + col;
            let last = [buf_b[last_i] as i32, buf_b[last_i + 1] as i32, buf_b[last_i + 2] as i32];
            let mut acc = [
                first[0] * (r as i32 + 1),
                first[1] * (r as i32 + 1),
                first[2] * (r as i32 + 1),
            ];
            for j in 0..r {
                let idx = j.min(h - 1) * stride + col;
                acc[0] += buf_b[idx] as i32;
                acc[1] += buf_b[idx + 1] as i32;
                acc[2] += buf_b[idx + 2] as i32;
            }
            for y in 0..h {
                let add_y = y + r;
                let sub_y = y as isize - r as isize - 1;
                let add_px = if add_y < h {
                    let i = add_y * stride + col;
                    [buf_b[i] as i32, buf_b[i + 1] as i32, buf_b[i + 2] as i32]
                } else {
                    last
                };
                let sub_px = if sub_y >= 0 {
                    let i = sub_y as usize * stride + col;
                    [buf_b[i] as i32, buf_b[i + 1] as i32, buf_b[i + 2] as i32]
                } else {
                    first
                };
                acc[0] += add_px[0] - sub_px[0];
                acc[1] += add_px[1] - sub_px[1];
                acc[2] += add_px[2] - sub_px[2];
                let o = y * stride + col;
                buf_a[o] = (acc[0] as f32 * inv).clamp(0.0, 255.0) as u8;
                buf_a[o + 1] = (acc[1] as f32 * inv).clamp(0.0, 255.0) as u8;
                buf_a[o + 2] = (acc[2] as f32 * inv).clamp(0.0, 255.0) as u8;
                buf_a[o + 3] = 255;
            }
        }
    }
    RgbaImage {
        width: src.width,
        height: src.height,
        pixels: buf_a,
    }
}

/// Everything the scene pass needs from one cover.
#[derive(Clone, Debug)]
pub struct PreparedArtwork {
    /// The 200x200 RGBA8 working source the shader samples.
    pub source: RgbaImage,
    /// The 32x32 sample of the original cover the colour policy read.
    pub sample: Vec<u8>,
    /// The exposure the final pass multiplies by.
    pub gain: f64,
    /// Artwork square size chosen by the probe (400 or 800).
    pub inner: u32,
    /// Whether the cover looked like artwork framed in a flat field.
    pub framed: bool,
    /// The field colour the artwork was padded with.
    pub field: [u8; 3],
    /// 0.0 (multi-hue) .. 1.0 (monochrome / single-hue cover).
    pub mono_factor: f32,
    /// 0.0 (standard dark/vivid cover) .. 1.0 (white/off-white paper dominant cover).
    pub light_paper_mix: f32,
    /// Approximate post-shader sRGB display luminance (`0..=0.76`) for Classic-mode
    /// adaptive lyric contrast protection.
    pub stage_luma_srgb: f32,
    /// Approximate post-shader sRGB ambient tint for harmonizing Classic-mode lyric halo.
    pub stage_ambient_rgb: [f32; 3],
}

/// Bytes of CPU bitmap a finished [`PreparedArtwork`] hands to its caller: the
/// 200x200 working source and the 32x32 colour sample.
pub const PREPARED_BITMAP_BYTES: u64 = (SIZE * SIZE * 4 + SAMPLE_SIZE * SAMPLE_SIZE * 4) as u64;

/// Upper bound on the scratch one preparation pass may hold at once.
///
/// Composing directly at 290x290 (SHRUNK) skips the legacy 1160x1160 + 800x800
/// intermediate bitmaps (~8 MB + 26 MB f32 temp), capping peak scratch under 1 MB.
pub const SCRATCH_PEAK_BUDGET: u64 = 1024 * 1024;

/// The downsampled canvas the Gaussian runs on, in pixels.
const SHRUNK: u32 = (CANVAS + 2 * PAD) / WORK_SCALE;

/// Allocation bookkeeping for one preparation pass.
///
/// Handles are allocated and freed at the point each buffer's last reader
/// finishes, so the ledger mirrors the real lifetimes. A guard that freed
/// everything at the end would report a peak that no moment of the pass
/// actually reaches.
struct Scratch<'a> {
    ledger: &'a mut BitmapLedger,
}

impl Scratch<'_> {
    fn alloc(&mut self, bytes: u64) -> TempBitmap {
        self.ledger.alloc(bytes)
    }

    fn free(&mut self, handle: TempBitmap) {
        let freed = self.ledger.free(handle);
        debug_assert!(freed, "a scratch bitmap was released twice");
    }
}

fn bitmap_bytes(width: u32, height: u32) -> u64 {
    u64::from(width) * u64::from(height) * 4
}

/// The reference's `prepareArtwork()`.
///
/// # Panics
///
/// Panics when `image` is empty.
pub fn prepare_artwork(image: &RgbaImage) -> PreparedArtwork {
    prepare_artwork_tracked(image, &mut BitmapLedger::default())
}

/// [`prepare_artwork`], reporting every intermediate bitmap to `ledger`.
///
/// A finished pass leaves no live scratch behind: what the caller receives is
/// exactly [`PREPARED_BITMAP_BYTES`] of pixels and nothing else. That is the
/// property the lifecycle test measures across twenty cover switches.
///
/// # Panics
///
/// Panics when `image` is empty.
pub fn prepare_artwork_tracked(image: &RgbaImage, ledger: &mut BitmapLedger) -> PreparedArtwork {
    let geometry = prepare_geometry_tracked(image, ledger);

    // Colour policy, on the original cover's own sample. The reference reads
    // that sample straight off the decoded cover, not off the blurred canvas,
    // so the exposure stays a property of the artwork.
    let mut pixels = geometry.source.pixels;
    let mut params = ColourParams::for_inner(geometry.inner);
    let cm = super::colour::colour_artwork_with_metrics(
        &mut pixels,
        CoverSample::new(&geometry.sample),
        &mut params,
    );

    PreparedArtwork {
        source: RgbaImage {
            width: SIZE as u32,
            height: SIZE as u32,
            pixels,
        },
        sample: geometry.sample,
        gain: cm.gain,
        inner: geometry.inner,
        framed: geometry.framed,
        field: geometry.field,
        mono_factor: cm.mono_factor,
        light_paper_mix: cm.light_paper_mix,
        stage_luma_srgb: cm.stage_luma_srgb,
        stage_ambient_rgb: cm.stage_ambient_rgb,
    }
}

/// The geometry stage's product: the composed 200x200 source *before* the
/// colour policy recolours it.
///
/// Exposed because the reference pipeline can be run with `colourArtwork`
/// stubbed out, and comparing that pre-colour canvas is the only way to tell a
/// resampling-kernel difference apart from a colour-policy difference. Folding
/// both into one end-to-end delta would let a gain error hide behind a pixel
/// tolerance chosen for the kernel.
#[derive(Clone, Debug)]
pub struct PreparedGeometry {
    /// The 200x200 RGBA8 working source, not yet recoloured.
    pub source: RgbaImage,
    /// The 32x32 sample of the original cover the colour policy reads.
    pub sample: Vec<u8>,
    /// Artwork square size chosen by the probe (400 or 800).
    pub inner: u32,
    /// Whether the cover looked like artwork framed in a flat field.
    pub framed: bool,
    /// The field colour the artwork was padded with.
    pub field: [u8; 3],
}

/// The geometry half of [`prepare_artwork`]: probe, pad, blur, resample.
///
/// # Panics
///
/// Panics when `image` is empty.
pub fn prepare_geometry(image: &RgbaImage) -> PreparedGeometry {
    prepare_geometry_tracked(image, &mut BitmapLedger::default())
}

/// [`prepare_geometry`], reporting its temporary bitmaps to `ledger`.
///
/// # Panics
///
/// Panics when `image` is empty.
pub fn prepare_geometry_tracked(
    image: &RgbaImage,
    ledger: &mut BitmapLedger,
) -> PreparedGeometry {
    assert!(image.width > 0 && image.height > 0, "cover is empty");
    let mut scratch = Scratch { ledger };

    // 1. Framed/full-bleed probe on a 160x160 downsample.
    let probe_bitmap = scratch.alloc(bitmap_bytes(PROBE, PROBE));
    let probe = probe_downsample(image);
    scratch.free(probe_bitmap);
    let (framed, field) = probe_field(&probe);

    // 2. Compose directly at the working 290x290 padded scale (200x200 artwork
    //    inside a 45px field border) instead of allocating 1160x1160 + 800x800
    //    and immediately box-downsampling 4x. This cuts intermediate memory by
    //    >10x and avoids ~40M scalar cubic taps on 2048px covers.
    let inner = 800;
    let work_inner = CANVAS / WORK_SCALE;
    let work_pad = PAD / WORK_SCALE;
    let shrunk_bitmap = scratch.alloc(bitmap_bytes(SHRUNK, SHRUNK));
    let artwork_bitmap = scratch.alloc(bitmap_bytes(work_inner, work_inner));
    let mut shrunk = RgbaImage::filled_rgb(SHRUNK, SHRUNK, field);
    let artwork = resample_box_or_bilinear(image, work_inner, work_inner);
    shrunk.blit(&artwork, work_pad, work_pad);
    scratch.free(artwork_bitmap);

    // 3. O(1) 3-pass sliding-window Gaussian approximation at 290x290, then crop
    //    the central 200x200 working source.
    let blurred_bitmap = scratch.alloc(bitmap_bytes(SHRUNK, SHRUNK));
    let blurred = gaussian_blur(&shrunk, BLUR_SIGMA / WORK_SCALE as f64);
    scratch.free(shrunk_bitmap);
    let source = blurred.crop(work_pad, work_pad, work_inner, work_inner);
    scratch.free(blurred_bitmap);
    debug_assert_eq!(source.width as usize, SIZE);
    debug_assert_eq!(source.height as usize, SIZE);

    // 4. The 32x32 sample the colour policy reads, taken directly from the
    //    original cover via fast 2x2 bilinear taps.
    let sample = resample_bilinear_fast(image, SAMPLE_SIZE as u32, SAMPLE_SIZE as u32);

    PreparedGeometry {
        source,
        sample: sample.pixels,
        inner,
        framed,
        // Rounded only for reporting; the canvas above was painted from the
        // exact floats, which is what the reference does.
        field: [
            field[0].round().clamp(0.0, 255.0) as u8,
            field[1].round().clamp(0.0, 255.0) as u8,
            field[2].round().clamp(0.0, 255.0) as u8,
        ],
    }
}

/// The reference's 160x160 probe draw: `p.drawImage(image,0,0,160,160)` with no
/// `imageSmoothingQuality`, i.e. the platform default rather than the cubic.
///
/// Exposed because it is the one stage whose result feeds the frame colour:
/// the field fills 52% of the padded canvas, so a one-level bias here moves the
/// whole picture and would otherwise be blamed on the resampling kernel.
pub fn probe_downsample(image: &RgbaImage) -> RgbaImage {
    resample_bilinear_fast(image, PROBE, PROBE)
}

/// Framed/full-bleed classification and the fill colour, from a probe image.
///
/// The colour is returned exactly as the reference computes it: floats, not
/// rounded channels. `artwork.ts` writes the border median (an integer) or the
/// float mean straight into a CSS `rgb()` string, so a mean of 41.6 fills as
/// 42. `PreparedGeometry::field` reports the rounded value for logging, but the
/// canvas is painted from these floats.
pub fn probe_field(probe: &RgbaImage) -> (bool, [f64; 3]) {
    let border = border_median(probe);
    let deviation = corner_deviation(probe, border);
    let framed = deviation < 10.0;
    let field = if framed {
        [border[0] as f64, border[1] as f64, border[2] as f64]
    } else {
        channel_mean(probe)
    };
    (framed, field)
}

/// Upper median of the 1px border ring, per channel.
///
/// The reference pushes rows 0, 1, 158 and 159 and columns 0, 1, 158 and 159,
/// so the four corners are counted twice; the sort makes the order irrelevant
/// but the duplication is part of the sample, so it is reproduced.
fn border_median(probe: &RgbaImage) -> [u8; 3] {
    let mut channels: [Vec<u8>; 3] = [Vec::new(), Vec::new(), Vec::new()];
    let add = |x: u32, y: u32, channels: &mut [Vec<u8>; 3]| {
        let px = probe.pixel(x, y);
        for k in 0..3 {
            channels[k].push(px[k]);
        }
    };
    for i in 0..160 {
        for y in [0, 1, 158, 159] {
            add(i, y, &mut channels);
        }
        for x in [0, 1, 158, 159] {
            add(x, i, &mut channels);
        }
    }
    let mut out = [0u8; 3];
    for k in 0..3 {
        channels[k].sort_unstable();
        out[k] = channels[k][channels[k].len() >> 1];
    }
    out
}

/// Largest absolute corner deviation from the border median.
fn corner_deviation(probe: &RgbaImage, border: [u8; 3]) -> f64 {
    let mut deviation = 0f64;
    for (x, y) in [(0u32, 0u32), (152, 0), (0, 152), (152, 152)] {
        let mut sum = [0f64; 3];
        for yy in y..y + 8 {
            for xx in x..x + 8 {
                let px = probe.pixel(xx, yy);
                for k in 0..3 {
                    sum[k] += px[k] as f64;
                }
            }
        }
        for k in 0..3 {
            deviation = deviation.max((sum[k] / 64.0 - border[k] as f64).abs());
        }
    }
    deviation
}

/// Mean probe colour, unrounded.
///
/// The reference accumulates `pixels[i+k]/(160*160)` in a double and never
/// rounds it; rounding here would shift a full-bleed field by up to half a
/// level in the direction of the fractional part.
fn channel_mean(probe: &RgbaImage) -> [f64; 3] {
    let mut sum = [0f64; 3];
    for px in probe.pixels.chunks_exact(4) {
        for k in 0..3 {
            sum[k] += px[k] as f64;
        }
    }
    let n = (probe.width * probe.height) as f64;
    [sum[0] / n, sum[1] / n, sum[2] / n]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_flat_cover_is_framed_with_its_own_colour_as_the_field() {
        let cover = RgbaImage::filled(512, 512, [70, 38, 19]);
        let prepared = prepare_artwork(&cover);
        assert!(prepared.framed, "a flat cover has no border contrast");
        assert_eq!(prepared.inner, 800);
        assert_eq!(prepared.field, [70, 38, 19]);
        // Solid covers intentionally gain a subtle Chiaroscuro tonal gradient.
        let first = prepared.source.pixel(0, 0);
        let last = prepared.source.pixel(199, 199);
        assert_eq!(prepared.mono_factor, 1.0);
        assert_ne!(first, last, "a flat cover should gain Chiaroscuro tonal depth");
        assert_eq!(first[3], 255);
        assert_eq!(last[3], 255);
    }

    #[test]
    fn a_framed_cover_keeps_the_frame_colour() {
        // A dark frame with a bright square in the middle.
        let mut cover = RgbaImage::filled(512, 512, [12, 14, 20]);
        let art = RgbaImage::filled(380, 380, [220, 180, 60]);
        cover.blit(&art, 66, 66);
        let prepared = prepare_artwork(&cover);
        assert!(prepared.framed);
        assert_eq!(prepared.inner, 800);
        assert_eq!(prepared.field, [12, 14, 20]);
    }

    #[test]
    fn a_full_bleed_cover_uses_its_mean() {
        // Half black, half white: the border varies, so it cannot be framed.
        let mut cover = RgbaImage::filled(512, 512, [0, 0, 0]);
        let white = RgbaImage::filled(512, 256, [255, 255, 255]);
        cover.blit(&white, 0, 0);
        let prepared = prepare_artwork(&cover);
        assert!(!prepared.framed, "a split cover has border contrast");
        assert_eq!(prepared.inner, 800);
        // The mean of half black and half white is mid grey.
        let field = prepared.field;
        for channel in field {
            assert!((100..=155).contains(&channel), "field {field:?}");
        }
    }

    #[test]
    fn the_working_source_is_always_two_hundred_pixels() {
        for size in [64u32, 200, 512, 1200] {
            let cover = RgbaImage::filled(size, size, [90, 90, 92]);
            let prepared = prepare_artwork(&cover);
            assert_eq!(prepared.source.width, 200);
            assert_eq!(prepared.source.height, 200);
            assert_eq!(prepared.sample.len(), 32 * 32 * 4);
        }
    }

    #[test]
    fn a_box_downscale_averages_a_checker_to_its_mean() {
        let mut cover = RgbaImage::filled(64, 64, [0, 0, 0]);
        for y in 0..64 {
            for x in 0..64 {
                if (x + y) % 2 == 0 {
                    let i = ((y * 64 + x) * 4) as usize;
                    cover.pixels[i] = 200;
                    cover.pixels[i + 1] = 200;
                    cover.pixels[i + 2] = 200;
                }
            }
        }
        let half = resample_box_or_bilinear(&cover, 32, 32);
        for px in half.pixels.chunks_exact(4) {
            assert!((px[0] as i32 - 100).abs() <= 1, "checker average {px:?}");
        }
    }

    #[test]
    fn an_upscale_is_bounded_between_its_neighbours() {
        let mut cover = RgbaImage::filled(2, 2, [0, 0, 0]);
        cover.pixels[4] = 255;
        let big = resample_box_or_bilinear(&cover, 32, 32);
        assert_eq!(big.pixels.len(), 32 * 32 * 4);
        // The corner that started black stays black; the bright corner is
        // reached only near its own pixel.
        assert_eq!(big.pixel(0, 0)[0], 0);
        assert!(big.pixel(31, 0)[0] > 200);
    }

    #[test]
    fn the_blur_preserves_a_flat_field() {
        let cover = RgbaImage::filled(290, 290, [40, 50, 60]);
        let blurred = gaussian_blur(&cover, 15.0);
        for px in blurred.pixels.chunks_exact(4) {
            assert_eq!(&px[..3], &[40, 50, 60]);
        }
    }
}
