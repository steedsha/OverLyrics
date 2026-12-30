#[inline]
pub(super) fn srgb_to_linear(v: f32) -> f32 {
    v.clamp(0.0, 1.0).powf(2.2)
}

/// Exact 256-entry lookup table avoiding ~786k `powf(2.2)` calls per cover decode.
#[inline]
pub(crate) fn srgb_u8_to_linear(v: u8) -> f32 {
    static LUT: std::sync::OnceLock<[f32; 256]> = std::sync::OnceLock::new();
    let table = LUT.get_or_init(|| std::array::from_fn(|i| (i as f32 / 255.0).powf(2.2)));
    table[v as usize]
}

#[inline]
pub(super) fn linear_to_srgb(v: f32) -> f32 {
    v.clamp(0.0, 1.0).powf(1.0 / 2.2)
}

#[inline]
pub(super) fn rgb_luma(c: [f32; 3]) -> f32 {
    0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2]
}

#[inline]
pub(super) fn linear_to_srgb_rgb(c: [f32; 3]) -> [f32; 3] {
    [
        linear_to_srgb(c[0]),
        linear_to_srgb(c[1]),
        linear_to_srgb(c[2]),
    ]
}

#[inline]
pub(super) fn srgb_to_linear_rgb(c: [f32; 3]) -> [f32; 3] {
    [
        srgb_to_linear(c[0]),
        srgb_to_linear(c[1]),
        srgb_to_linear(c[2]),
    ]
}

#[inline]
pub(super) fn srgb_luma_of_linear(c: [f32; 3]) -> f32 {
    rgb_luma(linear_to_srgb_rgb(c))
}

#[inline]
pub(super) fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0).max(1e-5)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[inline]
pub(super) fn rgb_dist(a: [f32; 3], b: [f32; 3]) -> f32 {
    let dr = a[0] - b[0];
    let dg = a[1] - b[1];
    let db = a[2] - b[2];
    (dr * dr + dg * dg + db * db).sqrt()
}

#[inline]
pub(super) fn lerp_rgb(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    let t = t.clamp(0.0, 1.0);
    [
        a[0] + (b[0] - a[0]) * t,
        a[1] + (b[1] - a[1]) * t,
        a[2] + (b[2] - a[2]) * t,
    ]
}

