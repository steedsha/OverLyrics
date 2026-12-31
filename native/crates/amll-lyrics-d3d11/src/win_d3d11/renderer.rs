//! Shared-device D3D11 + DirectWrite lyric surface renderer powered by a
//! shelf-packed `A8_UNORM` RowAtlas, GPU-instanced quad shader, and lazy
//! `R8_UNORM` Dual Kawase DoF & Bloom pyramids.

use std::path::PathBuf;

use amll_lyrics_core::{
    AmllLine, FontCrispness, LyricFrame, LyricStyle, MotionConfig, RowRenderState,
};
use anyhow::{Context, Result};
use windows::Win32::Graphics::Direct2D::{
    D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1CreateFactory, ID2D1Factory,
};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
    D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11_VIEWPORT, D3D11CreateDevice,
    ID3D11BlendState, ID3D11Buffer, ID3D11Device, ID3D11DeviceContext, ID3D11PixelShader,
    ID3D11RenderTargetView, ID3D11ShaderResourceView, ID3D11Texture2D,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWRITE_PIXEL_GEOMETRY_FLAT,
    DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC, DWRITE_RENDERING_MODE_OUTLINE, DWriteCreateFactory,
    IDWriteFactory, IDWriteFactory5, IDWriteFontCollection, IDWriteFontFallback,
    IDWriteFontFileLoader, IDWriteInMemoryFontFileLoader, IDWriteRenderingParams,
};
use windows::core::Interface;

use super::atlas::{AtlasKey, RasterJob, RowAtlas};
use super::desktop::DesktopRenderCache;
use super::fonts::{
    load_bundled_dwrite_fonts, load_dwrite_font_files, load_dwrite_fonts_from_memory,
};
use super::layout_cache::LayoutCache;
use super::quads::{
    TaggedQuad, emit_bloom_quads, emit_credits_quad, emit_interlude_quads, emit_row_quads,
    row_has_word_motion,
};
use super::shaders::{
    BlurParams, CompositeParams, GpuPipeline, OutputAlphaMode, QuadGlobals, QuadInstance,
    gamma_correction_ratios, upload_cbuffer,
};
use super::targets::{BLUR_LUT_HEIGHT, SurfaceTargets, TexTarget, fill_blur_lut};

/// Horizontal padding (DIPs) baked into each main/trans/roma atlas strip for italic overhang.
const STRIP_PAD_X: f32 = 14.0;
/// Minimum vertical padding (DIPs) baked into each atlas strip for ascender/descender overhang.
const STRIP_MIN_PAD_Y: f32 = 8.0;
/// Padding (DIPs) around unclipped single-character held-syllable wave cells.
const CHAR_CELL_PAD: f32 = 8.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum QuadMaskMode {
    Color = 0,
    LinearMask = 1,
    GammaMask = 2,
}

/// Shared-device D3D11 + DirectWrite lyric surface renderer.
pub struct LyricSurfaceRenderer {
    pub(super) device: ID3D11Device,
    pub(super) context: ID3D11DeviceContext,
    pub(super) d2d_factory: ID2D1Factory,
    pub(super) dwrite_factory: IDWriteFactory,
    pipeline: GpuPipeline,
    pub(super) targets: Option<SurfaceTargets>,
    pub(super) atlas: RowAtlas,
    pub(super) layout_cache: LayoutCache,
    pub(super) desktop_cache: DesktopRenderCache,
    in_memory_font_loader: Option<IDWriteInMemoryFontFileLoader>,
    pub(super) rendering_params: Option<IDWriteRenderingParams>,
    pub(super) outline_rendering_params: Option<IDWriteRenderingParams>,
    applied_crispness: Option<FontCrispness>,
    output_alpha_mode: OutputAlphaMode,
    defocus_cache_key: Option<u64>,
    defocus_redraws: u64,
    pub(super) bloom_idle_frames: u32,
    blur_lut_scratch: [u8; BLUR_LUT_HEIGHT],
    /// Reusable per-frame CPU staging buffers (zero per-frame Vec reallocations).
    sharp_indices: Vec<usize>,
    defocus_indices: Vec<usize>,
    blur_bands: Vec<[f32; 4]>,
    pub(super) pending_jobs: Vec<RasterJob>,
    pub(super) quad_scratch: Vec<TaggedQuad>,
    upload_scratch: Vec<QuadInstance>,
    /// Keeps in-memory DirectWrite font buffers alive for the lifetime of the renderer.
    /// Declared last so `layout_cache` and `in_memory_font_loader` drop first.
    _owned_font_blobs: Vec<Vec<u8>>,
}

impl Drop for LyricSurfaceRenderer {
    fn drop(&mut self) {
        if let Some(loader) = self.in_memory_font_loader.take()
            && let Ok(factory5) = self.dwrite_factory.cast::<IDWriteFactory5>()
            && let Ok(loader_base) = loader.cast::<IDWriteFontFileLoader>()
        {
            let _ = unsafe { factory5.UnregisterFontFileLoader(&loader_base) };
        }
    }
}

impl LyricSurfaceRenderer {
    /// Create a standalone D3D11 hardware device with BGRA support for Direct2D interop.
    pub fn new_own() -> Result<Self> {
        let levels = [D3D_FEATURE_LEVEL_11_1, D3D_FEATURE_LEVEL_11_0];
        let mut device = None;
        let mut context = None;
        let mut out_level = D3D_FEATURE_LEVEL::default();
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                windows::Win32::Foundation::HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                Some(&mut out_level),
                Some(&mut context),
            )
            .context("D3D11CreateDevice")?;
        }
        let device = device.context("null ID3D11Device")?;
        let context = context.context("null ID3D11DeviceContext")?;
        Self::from_device(device, context)
    }

    /// Share an existing D3D11 device & immediate context (e.g. OverLyrics GPUI's device).
    pub fn from_device(device: ID3D11Device, context: ID3D11DeviceContext) -> Result<Self> {
        Self::build_with_fonts(device, context, None, None, Vec::new())
    }

    /// Share an existing D3D11 device & immediate context and register font files on disk
    /// so DirectWrite memory-maps them directly with zero heap duplication.
    pub fn from_device_with_font_files(
        device: ID3D11Device,
        context: ID3D11DeviceContext,
        font_files: &[PathBuf],
    ) -> Result<Self> {
        Self::build_with_fonts(device, context, None, Some(font_files), Vec::new())
    }

    /// Share an existing D3D11 device & immediate context and register embedded
    /// TrueType/OpenType font bytes directly into DirectWrite's in-memory font collection.
    pub fn from_device_with_fonts(
        device: ID3D11Device,
        context: ID3D11DeviceContext,
        font_blobs: &[&[u8]],
    ) -> Result<Self> {
        Self::build_with_fonts(device, context, Some(font_blobs), None, Vec::new())
    }

    /// Same as [`Self::from_device_with_fonts`], taking ownership of `font_blobs` so
    /// DirectWrite's zero-copy in-memory font references remain valid until drop.
    pub fn from_device_with_owned_fonts(
        device: ID3D11Device,
        context: ID3D11DeviceContext,
        font_blobs: Vec<Vec<u8>>,
    ) -> Result<Self> {
        Self::build_with_fonts(device, context, None, None, font_blobs)
    }

    fn build_with_fonts(
        device: ID3D11Device,
        context: ID3D11DeviceContext,
        font_blobs: Option<&[&[u8]]>,
        font_files: Option<&[PathBuf]>,
        owned_font_blobs: Vec<Vec<u8>>,
    ) -> Result<Self> {
        let d2d_factory: ID2D1Factory =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None) }
                .context("D2D1CreateFactory")?;
        let dwrite_factory: IDWriteFactory =
            unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }
                .context("DWriteCreateFactory")?;
        let pipeline = GpuPipeline::new(&device)?;
        let (font_collection, font_fallback, in_memory_font_loader) = if let Some(paths) =
            font_files.filter(|p| !p.is_empty())
        {
            let (col, fb) = load_dwrite_font_files(&dwrite_factory, paths);
            if col.is_some() {
                (col, fb, None)
            } else {
                let (c2, f2) = load_bundled_dwrite_fonts(&dwrite_factory);
                (c2, f2, None)
            }
        } else if !owned_font_blobs.is_empty() {
            let refs: Vec<&[u8]> = owned_font_blobs.iter().map(Vec::as_slice).collect();
            let (col, fb, loader) = load_dwrite_fonts_from_memory(&dwrite_factory, &refs);
            if col.is_some() {
                (col, fb, loader)
            } else {
                let (c2, f2) = load_bundled_dwrite_fonts(&dwrite_factory);
                (c2, f2, None)
            }
        } else if let Some(blobs) = font_blobs.filter(|b| !b.is_empty()) {
            let (col, fb, loader) = load_dwrite_fonts_from_memory(&dwrite_factory, blobs);
            if col.is_some() {
                (col, fb, loader)
            } else {
                let (c2, f2) = load_bundled_dwrite_fonts(&dwrite_factory);
                (c2, f2, None)
            }
        } else {
            let (col, fb) = load_bundled_dwrite_fonts(&dwrite_factory);
            (col, fb, None)
        };
        let layout_cache = LayoutCache::new(font_collection, font_fallback);
        Ok(Self {
            device,
            context,
            d2d_factory,
            dwrite_factory,
            pipeline,
            targets: None,
            atlas: RowAtlas::new(),
            layout_cache,
            desktop_cache: DesktopRenderCache::default(),
            in_memory_font_loader,
            rendering_params: None,
            outline_rendering_params: None,
            applied_crispness: None,
            output_alpha_mode: OutputAlphaMode::Premultiplied,
            defocus_cache_key: None,
            defocus_redraws: 0,
            bloom_idle_frames: 0,
            blur_lut_scratch: [0u8; BLUR_LUT_HEIGHT],
            sharp_indices: Vec::with_capacity(16),
            defocus_indices: Vec::with_capacity(24),
            blur_bands: Vec::with_capacity(24),
            pending_jobs: Vec::with_capacity(32),
            quad_scratch: Vec::with_capacity(128),
            upload_scratch: Vec::with_capacity(128),
            _owned_font_blobs: owned_font_blobs,
        })
    }

    pub fn output_alpha_mode(&self) -> OutputAlphaMode {
        self.output_alpha_mode
    }

    pub fn set_output_alpha_mode(&mut self, mode: OutputAlphaMode) {
        self.output_alpha_mode = mode;
    }

    pub fn device(&self) -> &ID3D11Device {
        &self.device
    }

    pub fn font_collection(&self) -> Option<&IDWriteFontCollection> {
        self.layout_cache.font_collection.as_ref()
    }

    pub fn font_fallback(&self) -> Option<&IDWriteFontFallback> {
        self.layout_cache.font_fallback.as_ref()
    }

    pub fn rendering_params(&self) -> Option<&IDWriteRenderingParams> {
        self.rendering_params.as_ref()
    }

    pub fn context(&self) -> &ID3D11DeviceContext {
        &self.context
    }

    /// Number of Direct2D `BeginDraw`/`EndDraw` atlas raster batches executed so far.
    /// Steady playback frames perform `0` batches once visible rows are cached.
    pub fn atlas_d2d_batches(&self) -> u64 {
        self.atlas.total_d2d_batches
    }

    /// Number of Defocus + Kawase blur pyramid redraws executed so far.
    pub fn defocus_redraws(&self) -> u64 {
        self.defocus_redraws
    }

    /// Current GPU VRAM occupied by cached row-atlas pages (in bytes).
    pub fn atlas_vram_bytes(&self) -> u64 {
        self.atlas.vram_bytes()
    }

    /// Clear cached DirectWrite row layouts and atlas slots (e.g., on track switch).
    pub fn clear_layout_cache(&mut self) {
        self.layout_cache.clear();
        self.desktop_cache.clear();
        self.atlas.clear_slots();
        self.defocus_cache_key = None;
    }

    /// Release all offscreen GPU render targets and atlas pages to reclaim VRAM immediately.
    pub fn release_targets(&mut self) {
        unsafe { self.unbind_shader_io() };
        self.targets = None;
        self.atlas.release_gpu();
        self.defocus_cache_key = None;
        self.bloom_idle_frames = 0;
        self.applied_crispness = None;
    }

    /// Releases DoF blur, bloom, ambient shadow, and `sharp_premul` scratch targets
    /// while keeping `present` intact on screen for zero-flicker sustained pause reclamation.
    pub fn release_idle_scratch(&mut self) -> bool {
        let released = self.targets.as_ref().is_some_and(|t| {
            t.sharp_premul.is_some()
                || t.blur.is_some()
                || t.bloom.is_some()
                || t.ambient_shadow.is_some()
        });
        if released {
            unsafe { self.unbind_shader_io() };
            if let Some(targets) = self.targets.as_mut() {
                targets.release_sharp_premul();
                targets.release_blur();
                targets.release_bloom();
                targets.release_ambient_shadow();
            }
            self.defocus_cache_key = None;
            self.bloom_idle_frames = 0;
        }
        released
    }

    /// Ensure offscreen targets exist for `(width, height)` at 1.0x DPI scale.
    pub fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        self.resize_scaled(width, height, 1.0)
    }

    /// Ensure offscreen targets exist for physical pixel size `(physical_w, physical_h)`
    /// at display scale `dpi_scale` (e.g. `1.5` for 150%, `2.0` for 200%).
    pub fn resize_scaled(&mut self, physical_w: u32, physical_h: u32, dpi_scale: f32) -> Result<()> {
        let width = physical_w.max(1);
        let height = physical_h.max(1);
        let dpi_scale = dpi_scale.clamp(0.5, 4.0);
        if let Some(t) = &mut self.targets
            && t.width == width
            && t.height == height
            && (t.dpi_scale - dpi_scale).abs() < 1e-3
        {
            if t.active_width != width || t.active_height != height {
                t.active_width = width;
                t.active_height = height;
                self.defocus_cache_key = None;
            }
            return Ok(());
        }
        let logical_w = (width as f32 / dpi_scale).max(1.0);
        self.atlas.configure(dpi_scale, logical_w);
        self.targets = Some(SurfaceTargets::new(&self.device, width, height, dpi_scale)?);
        self.defocus_cache_key = None;
        Ok(())
    }

    /// Bucketed variant of [`Self::resize_scaled`] for active drag-resizes: grows backing
    /// textures in 256px steps and updates only the logical active region when shrinking or
    /// resizing within the current bucket, avoiding per-frame RT/blur reallocation.
    pub fn resize_scaled_bucketed(
        &mut self,
        physical_w: u32,
        physical_h: u32,
        dpi_scale: f32,
    ) -> Result<()> {
        let active_w = physical_w.max(1);
        let active_h = physical_h.max(1);
        let dpi_scale = dpi_scale.clamp(0.5, 4.0);
        if let Some(t) = &mut self.targets
            && t.width >= active_w
            && t.height >= active_h
            && (t.dpi_scale - dpi_scale).abs() < 1e-3
        {
            if t.active_width != active_w || t.active_height != active_h {
                t.active_width = active_w;
                t.active_height = active_h;
                self.defocus_cache_key = None;
            }
            return Ok(());
        }
        let alloc_w = active_w.next_multiple_of(256);
        let alloc_h = active_h.next_multiple_of(256);
        let logical_w = (alloc_w as f32 / dpi_scale).max(1.0);
        self.atlas.configure(dpi_scale, logical_w);
        let mut t = SurfaceTargets::new(&self.device, alloc_w, alloc_h, dpi_scale)?;
        t.active_width = active_w;
        t.active_height = active_h;
        self.targets = Some(t);
        self.defocus_cache_key = None;
        Ok(())
    }

    pub fn dpi_scale(&self) -> f32 {
        self.targets.as_ref().map(|t| t.dpi_scale).unwrap_or(1.0)
    }

    pub fn logical_size(&self) -> (f32, f32) {
        self.targets
            .as_ref()
            .map(|t| {
                (
                    t.active_width as f32 / t.dpi_scale,
                    t.active_height as f32 / t.dpi_scale,
                )
            })
            .unwrap_or((0.0, 0.0))
    }

    pub fn present_size(&self) -> (u32, u32) {
        self.targets
            .as_ref()
            .map(|t| (t.width, t.height))
            .unwrap_or((0, 0))
    }

    /// Effective supersampled raster resolution of sharp lyrics (at least 2x logical DPI).
    pub fn sharp_size(&self) -> (u32, u32) {
        self.targets
            .as_ref()
            .map(|t| {
                let lw = (t.width as f32 / t.dpi_scale).max(1.0);
                let lh = (t.height as f32 / t.dpi_scale).max(1.0);
                let s = self.atlas.raster_scale();
                ((lw * s).round() as u32, (lh * s).round() as u32)
            })
            .unwrap_or((0, 0))
    }

    /// The rendered BGRA8 texture handle for zero-copy composition into GPUI or a SwapChain.
    pub fn present_texture_handle(&self) -> Option<&ID3D11Texture2D> {
        self.targets.as_ref().map(|t| &t.present.texture)
    }

    /// Measure exact DirectWrite-shaped row heights for `lines` at `viewport_w`,
    /// returning a borrowed cached slice in O(1) whenever `(doc_rev, style, viewport_w)` matches.
    pub fn measure_row_heights_cached(
        &mut self,
        doc_rev: u64,
        lines: &[AmllLine],
        style: &LyricStyle,
        viewport_w: f32,
    ) -> Result<&[f32]> {
        let style_invalidated =
            self.layout_cache
                .sync_style(&self.dwrite_factory, style, viewport_w);
        if style_invalidated {
            self.atlas.clear_slots();
            self.defocus_cache_key = None;
        }
        if doc_rev != 0
            && self.layout_cache.doc_rev_bound == Some(doc_rev)
            && self.layout_cache.cached_heights_show_trans == Some(style.show_translation)
            && self.layout_cache.cached_heights.len() == lines.len()
        {
            return Ok(&self.layout_cache.cached_heights);
        }
        if self.layout_cache.rows.len() > lines.len() {
            self.layout_cache.rows.truncate(lines.len());
        }
        let prev_rebuilds = self.layout_cache.rebuilds;
        let mut heights = std::mem::take(&mut self.layout_cache.cached_heights);
        heights.clear();
        heights.reserve(lines.len());
        for (idx, line) in lines.iter().enumerate() {
            let cached = self.layout_cache.ensure_amll_row(
                &self.dwrite_factory,
                idx,
                line,
                style,
                viewport_w,
            )?;
            heights.push(cached.total_height);
        }
        if self.layout_cache.rebuilds != prev_rebuilds {
            self.atlas.clear_slots();
            self.defocus_cache_key = None;
        }
        self.layout_cache.cached_heights = heights;
        self.layout_cache.cached_heights_show_trans = Some(style.show_translation);
        self.layout_cache.doc_rev_bound = if doc_rev != 0 { Some(doc_rev) } else { None };
        Ok(&self.layout_cache.cached_heights)
    }

    /// Convenience wrapper returning an owned `Vec<f32>` of row heights.
    pub fn measure_row_heights(
        &mut self,
        lines: &[AmllLine],
        style: &LyricStyle,
        viewport_w: f32,
    ) -> Result<Vec<f32>> {
        Ok(self
            .measure_row_heights_cached(0, lines, style, viewport_w)?
            .to_vec())
    }

    pub(super) fn ensure_rendering_params(&mut self, style: &LyricStyle) {
        self.applied_crispness = Some(style.font_crispness);
        if self.rendering_params.is_some() && self.outline_rendering_params.is_some() {
            return;
        }
        // Rasterize pure linear coverage (gamma=1.0, contrast=0.0) into A8_UNORM so
        // `sample_atlas_filtered` averages linear area coverage and `lyric_quad.hlsl`
        // applies single-pass calibrated gamma without double-boosting AA edges.
        if self.rendering_params.is_none()
            && let Ok(params) = unsafe {
                self.dwrite_factory.CreateCustomRenderingParams(
                    1.0,
                    0.0,
                    0.0,
                    DWRITE_PIXEL_GEOMETRY_FLAT,
                    DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC,
                )
            }
        {
            self.rendering_params = Some(params);
        }
        if self.outline_rendering_params.is_none()
            && let Ok(outline_params) = unsafe {
                self.dwrite_factory.CreateCustomRenderingParams(
                    1.0,
                    0.0,
                    0.0,
                    DWRITE_PIXEL_GEOMETRY_FLAT,
                    DWRITE_RENDERING_MODE_OUTLINE,
                )
            }
        {
            self.outline_rendering_params = Some(outline_params);
        }
    }

    #[cfg(test)]
    pub(super) fn atlas_slot(&self, key: super::atlas::AtlasKey) -> Option<super::atlas::AtlasSlot> {
        self.atlas.get(&key).copied()
    }

    /// Render the lyric frame into the offscreen BGRA8 `present` texture using the
    /// cached `A8_UNORM` RowAtlas + instanced GPU quad shader + lazy `R8_UNORM`
    /// Dual Kawase depth-of-field blur & long-syllable bloom pyramids.
    pub fn render(
        &mut self,
        frame: &LyricFrame,
        style: &LyricStyle,
        motion: &MotionConfig,
        clear_rgba: [f32; 4],
    ) -> Result<()> {
        let Some((vw, vh, rt_vw, rt_vh, phys_w, phys_h)) = self.targets.as_ref().map(|t| {
            (
                t.active_width as f32 / t.dpi_scale,
                t.active_height as f32 / t.dpi_scale,
                t.width as f32 / t.dpi_scale,
                t.height as f32 / t.dpi_scale,
                t.width,
                t.height,
            )
        }) else {
            return Ok(());
        };
        let bucket_bot_pad = (rt_vh - vh).max(0.0);

        let style_invalidated = self.layout_cache.sync_style(&self.dwrite_factory, style, vw);
        if style_invalidated {
            self.atlas.clear_slots();
            self.defocus_cache_key = None;
        }
        self.ensure_rendering_params(style);

        // Partition visible rows into sharp vs defocused and detect active bloom.
        let blur_max = motion.blur_max_px.max(0.5);
        self.sharp_indices.clear();
        self.defocus_indices.clear();
        self.blur_bands.clear();
        let mut has_bloom = false;

        for (ri, row) in frame.rows.iter().enumerate() {
            if row.height <= 0.5
                || (row.is_bg && row.bg_expand <= 0.18)
                || row.y + row.height < -96.0
                || row.y > vh + 96.0
            {
                continue;
            }
            if row.words.iter().any(|w| w.glow_alpha > 0.005) {
                has_bloom = true;
            }
            if motion.enable_blur && row.blur_px > 0.05 {
                self.defocus_indices.push(ri);
                let y_top = row.y - 6.0;
                let y_bottom = row.y + row.height + 6.0;
                let cy = row.y + row.height * 0.5;
                let blur_norm = (row.blur_px / blur_max).clamp(0.0, 1.0);
                self.blur_bands.push([y_top, y_bottom, blur_norm, cy]);
            } else {
                self.sharp_indices.push(ri);
            }
        }
        self.blur_bands.sort_by(|a, b| a[3].total_cmp(&b[3]));
        let has_defocus = motion.enable_blur && !self.defocus_indices.is_empty();
        if !motion.enable_blur {
            if let Some(targets) = self.targets.as_mut() {
                targets.release_blur();
            }
        }
        if has_bloom {
            self.bloom_idle_frames = 0;
        } else {
            self.bloom_idle_frames = self.bloom_idle_frames.saturating_add(1);
            if self.bloom_idle_frames >= 180 {
                if let Some(targets) = self.targets.as_mut() {
                    targets.release_bloom();
                }
            }
        }

        // Check if credits are visible below the last row.
        let credits_y = if style.show_credits && !frame.credits.trim().is_empty() {
            frame
                .rows
                .iter()
                .rev()
                .find(|r| r.height > 1.0)
                .map(|last| last.y + last.height + style.line_gap * 1.15)
                .filter(|&y| y < vh + 48.0 && y > -96.0)
        } else {
            None
        };

        // Pass 0: Ensure all visible rows/chars/credits are cached in `RowAtlas`.
        // On steady playback frames this collects 0 jobs and invokes ZERO D2D1 calls.
        let prev_rebuilds = self.layout_cache.rebuilds;
        let (credits_key_hash, atlas_recycled) = self.ensure_visible_atlas_slots(
            frame,
            style,
            motion,
            vw,
            credits_y.is_some(),
        )?;
        if self.layout_cache.rebuilds != prev_rebuilds || atlas_recycled {
            self.defocus_cache_key = None;
        }

        // Compute defocus signature to skip LUT upload, DoF redraw & 5-pass Kawase when defocused rows are stationary.
        let defocus_dirty = if has_defocus {
            let sig = defocus_signature(
                vw,
                vh,
                frame.doc_rev,
                self.layout_cache.rebuilds as u64,
                blur_max,
                style.roman_alpha,
                frame.trans_reveal,
                &self.defocus_indices,
                &frame.rows,
            );
            if self.defocus_cache_key == Some(sig) {
                false
            } else {
                self.defocus_cache_key = Some(sig);
                true
            }
        } else {
            self.defocus_cache_key = None;
            false
        };

        // Pass 1: Defocus LUT + R8 instanced render + 5-pass Dual Kawase (ONLY when blur is active & dirty).
        if has_defocus && defocus_dirty {
            fill_blur_lut(rt_vh, &self.blur_bands, &mut self.blur_lut_scratch);
            let blur_rtv_and_size = {
                let targets = self.targets.as_mut().expect("checked");
                let blur = targets.ensure_blur(&self.device)?;
                blur.lut.upload(&self.context, &self.blur_lut_scratch)?;
                (
                    blur.defocus.rtv.clone(),
                    blur.defocus.width,
                    blur.defocus.height,
                )
            };
            let dpi_scale = self.dpi_scale();
            self.quad_scratch.clear();
            for &ri in &self.defocus_indices {
                emit_row_quads(
                    &self.layout_cache,
                    &self.atlas,
                    &mut self.quad_scratch,
                    frame.playhead_ms,
                    &frame.rows[ri],
                    frame.trans_reveal,
                    style,
                    motion,
                    vw,
                    dpi_scale,
                    false,
                    false,
                );
            }
            unsafe {
                self.unbind_shader_io();
                self.context
                    .ClearRenderTargetView(&blur_rtv_and_size.0, &[0.0, 0.0, 0.0, 0.0]);
            }
            self.draw_tagged_quads(
                &blur_rtv_and_size.0,
                blur_rtv_and_size.1,
                blur_rtv_and_size.2,
                rt_vw,
                rt_vh,
                0.0,
                0.0,
                false,
                QuadMaskMode::GammaMask,
            )?;
            unsafe { self.run_defocus_kawase()? };
            self.defocus_redraws += 1;
        }

        // Pass 2: Half-res R8 Bloom instanced render + 4-pass Dual Kawase (ONLY when a word glows).
        if has_bloom {
            let bloom_rtv_and_size = {
                let targets = self.targets.as_mut().expect("checked");
                let bloom = targets.ensure_bloom(&self.device)?;
                (
                    bloom.bloom_half.rtv.clone(),
                    bloom.bloom_half.width,
                    bloom.bloom_half.height,
                )
            };
            self.quad_scratch.clear();
            for &ri in self.sharp_indices.iter().chain(self.defocus_indices.iter()) {
                if frame.rows[ri].words.iter().any(|w| w.glow_alpha > 0.005) {
                    emit_bloom_quads(
                        &self.layout_cache,
                        &self.atlas,
                        &mut self.quad_scratch,
                        frame.playhead_ms,
                        &frame.rows[ri],
                        style,
                        motion,
                        vw,
                    );
                }
            }
            unsafe {
                self.unbind_shader_io();
                self.context
                    .ClearRenderTargetView(&bloom_rtv_and_size.0, &[0.0, 0.0, 0.0, 0.0]);
            }
            self.draw_tagged_quads(
                &bloom_rtv_and_size.0,
                bloom_rtv_and_size.1,
                bloom_rtv_and_size.2,
                rt_vw,
                rt_vh,
                0.0,
                0.0,
                false,
                QuadMaskMode::LinearMask,
            )?;
            unsafe { self.run_bloom_kawase()? };
        }

        let has_ambient_shadow = style.text_shadow_rgba[3] > 0.005;
        if !has_ambient_shadow {
            if let Some(targets) = self.targets.as_mut() {
                targets.release_ambient_shadow();
            }
        }
        let dpi_scale = self.dpi_scale();

        // Pass 2b: Optional half-res R8 Kawase ambient soft shadow behind white lyrics
        // on bright seamless covers (`brat`, `honeybee`). Zero work when alpha <= 0.005.
        if has_ambient_shadow {
            let shadow_rtv_and_size = {
                let targets = self.targets.as_mut().expect("checked");
                let sh = targets.ensure_ambient_shadow(&self.device)?;
                (sh.half_a.rtv.clone(), sh.half_a.width, sh.half_a.height)
            };
            self.quad_scratch.clear();
            for &ri in self.sharp_indices.iter().chain(self.defocus_indices.iter()) {
                emit_row_quads(
                    &self.layout_cache,
                    &self.atlas,
                    &mut self.quad_scratch,
                    frame.playhead_ms,
                    &frame.rows[ri],
                    frame.trans_reveal,
                    style,
                    motion,
                    vw,
                    dpi_scale,
                    false,
                    false,
                );
            }
            if let (Some(cy), Some(ckey)) = (credits_y, credits_key_hash) {
                emit_credits_quad(&self.atlas, &mut self.quad_scratch, style, cy, ckey);
            }
            if let Some(inter) = &frame.interlude {
                emit_interlude_quads(&mut self.quad_scratch, inter, style, vw);
            }
            for q in &mut self.quad_scratch {
                q.inst.xform_row1[2] += 1.5;
            }
            unsafe {
                self.unbind_shader_io();
                self.context
                    .ClearRenderTargetView(&shadow_rtv_and_size.0, &[0.0, 0.0, 0.0, 0.0]);
            }
            self.draw_tagged_quads(
                &shadow_rtv_and_size.0,
                shadow_rtv_and_size.1,
                shadow_rtv_and_size.2,
                rt_vw,
                rt_vh,
                0.0,
                0.0,
                false,
                QuadMaskMode::LinearMask,
            )?;
            unsafe { self.run_ambient_shadow_kawase()? };
        }

        // Pass 3 & 4: When ambient shadow is active, render sharp foreground quads in exact
        // premultiplied RGBA (`sharp_premul`) and composite OVER `ambient_shadow + defocus + bloom`
        // before un-premultiplying to straight alpha (zero darkened translucent fringes!).
        // On dark/mid covers (`!has_ambient_shadow`), keep the zero-extra-RT fast path.
        let straight = self.output_alpha_mode == OutputAlphaMode::Straight;
        self.quad_scratch.clear();
        for &ri in &self.sharp_indices {
            emit_row_quads(
                &self.layout_cache,
                &self.atlas,
                &mut self.quad_scratch,
                frame.playhead_ms,
                &frame.rows[ri],
                frame.trans_reveal,
                style,
                motion,
                vw,
                dpi_scale,
                true,
                frame.hovered_row == Some(ri),
            );
        }
        if let (Some(cy), Some(ckey)) = (credits_y, credits_key_hash) {
            emit_credits_quad(&self.atlas, &mut self.quad_scratch, style, cy, ckey);
        }
        if let Some(inter) = &frame.interlude {
            emit_interlude_quads(&mut self.quad_scratch, inter, style, vw);
        }

        if has_ambient_shadow {
            let sharp_rtv = {
                let targets = self.targets.as_mut().expect("checked");
                targets.ensure_sharp_premul(&self.device)?.rtv.clone()
            };
            unsafe {
                self.unbind_shader_io();
                self.context
                    .ClearRenderTargetView(&sharp_rtv, &[0.0, 0.0, 0.0, 0.0]);
            }
            self.draw_tagged_quads(
                &sharp_rtv,
                phys_w,
                phys_h,
                rt_vw,
                rt_vh,
                style.edge_feather_px.max(0.0),
                style.bottom_fade_inset_px.max(0.0) + bucket_bot_pad,
                false,
                QuadMaskMode::Color,
            )?;
            unsafe {
                self.run_composite_base_ex(style, clear_rgba, has_defocus, has_bloom, true)?;
            }
        } else {
            let present_rtv = self.targets.as_ref().expect("checked").present.rtv.clone();
            if has_defocus || has_bloom {
                unsafe {
                    self.run_composite_base(style, clear_rgba, has_defocus, has_bloom)?;
                }
            } else {
                // Fast path: 0 fullscreen shader passes when neither blur nor bloom is active.
                let clear_col = if straight && clear_rgba[3] <= 1e-4 {
                    // Seed transparent pixels with `text_rgb` for fringe-free straight-alpha blending.
                    [style.text_rgb[0], style.text_rgb[1], style.text_rgb[2], 0.0]
                } else if straight {
                    clear_rgba
                } else {
                    [
                        clear_rgba[0] * clear_rgba[3],
                        clear_rgba[1] * clear_rgba[3],
                        clear_rgba[2] * clear_rgba[3],
                        clear_rgba[3],
                    ]
                };
                unsafe {
                    self.unbind_shader_io();
                    self.context.ClearRenderTargetView(&present_rtv, &clear_col);
                }
            }
            self.draw_tagged_quads(
                &present_rtv,
                phys_w,
                phys_h,
                rt_vw,
                rt_vh,
                style.edge_feather_px.max(0.0),
                style.bottom_fade_inset_px.max(0.0) + bucket_bot_pad,
                straight,
                QuadMaskMode::Color,
            )?;
        }
        unsafe { self.unbind_shader_io() };
        Ok(())
    }

    fn ensure_visible_atlas_slots(
        &mut self,
        frame: &LyricFrame,
        style: &LyricStyle,
        motion: &MotionConfig,
        vw: f32,
        need_credits: bool,
    ) -> Result<(Option<u64>, bool)> {
        let credits_hash = if need_credits {
            self.layout_cache
                .ensure_credits(&self.dwrite_factory, &frame.credits, style, vw)?
                .map(|c| c.key_hash)
        } else {
            None
        };

        // Ensure layout cache entries & char entries exist for every visible row.
        for &ri in self.sharp_indices.iter().chain(self.defocus_indices.iter()) {
            let row = &frame.rows[ri];
            let cached = self.layout_cache.ensure_render_row(
                &self.dwrite_factory,
                row,
                frame.doc_rev,
                style,
                vw,
            )?;
            if row.word_timed && (row.is_active || row_has_word_motion(row)) {
                if cached.word_geoms.len() == row.words.len() {
                    for wi in 0..row.words.len() {
                        let word = &row.words[wi];
                        if word.char_emphasis.is_empty() {
                            continue;
                        }
                        let base_start = cached.word_geoms[wi].utf16_start;
                        for ce in &word.char_emphasis {
                            let _ = cached.ensure_char_entry(
                                &self.dwrite_factory,
                                style,
                                base_start + ce.utf16_offset,
                                ce.utf16_len,
                            );
                        }
                    }
                }
                cached.ensure_word_masks(motion.word_fade_width);
            }
        }

        // Collect missing atlas jobs; retry once if the atlas recycled pages on overflow.
        let mut any_recycled = false;
        for attempt in 0..2 {
            self.pending_jobs.clear();
            for &ri in self.sharp_indices.iter().chain(self.defocus_indices.iter()) {
                let row = &frame.rows[ri];
                let Some(cached) = self.layout_cache.rows.get(row.index).and_then(|o| o.as_ref())
                else {
                    continue;
                };
                let pad_y = (cached.font_size * 0.48).max(STRIP_MIN_PAD_Y);
                let main_key = AtlasKey::RowMain(row.index);
                if self.atlas.get(&main_key).is_none() {
                    let x0 = cached.main_tight_x0 - STRIP_PAD_X;
                    let x1 = cached.main_tight_x1 + STRIP_PAD_X;
                    self.pending_jobs.push(RasterJob {
                        key: main_key,
                        layout: cached.main_layout.clone(),
                        dip_x0: x0,
                        dip_y0: -pad_y,
                        dip_w: (x1 - x0).max(1.0),
                        dip_h: (cached.main_height + pad_y * 2.0).max(1.0),
                        is_color: cached.main_is_color,
                        use_outline: false,
                        native_1x: cached.font_size <= 16.0,
                    });
                }
                if let Some(tlayout) = &cached.trans_layout {
                    let tkey = AtlasKey::RowTrans(row.index);
                    if self.atlas.get(&tkey).is_none() {
                        let x0 = cached.trans_tight_x0 - STRIP_PAD_X;
                        let x1 = cached.trans_tight_x1 + STRIP_PAD_X;
                        self.pending_jobs.push(RasterJob {
                            key: tkey,
                            layout: tlayout.clone(),
                            dip_x0: x0,
                            dip_y0: -STRIP_MIN_PAD_Y,
                            dip_w: (x1 - x0).max(1.0),
                            dip_h: (cached.trans_height + STRIP_MIN_PAD_Y * 2.0).max(1.0),
                            is_color: cached.trans_is_color,
                            use_outline: false,
                            native_1x: style.trans_font_size <= 18.0,
                        });
                    }
                }
                if let Some(rlayout) = &cached.roma_layout {
                    let rkey = AtlasKey::RowRoma(row.index);
                    if self.atlas.get(&rkey).is_none() {
                        let x0 = cached.roma_tight_x0 - STRIP_PAD_X;
                        let x1 = cached.roma_tight_x1 + STRIP_PAD_X;
                        self.pending_jobs.push(RasterJob {
                            key: rkey,
                            layout: rlayout.clone(),
                            dip_x0: x0,
                            dip_y0: -STRIP_MIN_PAD_Y,
                            dip_w: (x1 - x0).max(1.0),
                            dip_h: (cached.roma_height + STRIP_MIN_PAD_Y * 2.0).max(1.0),
                            is_color: cached.roma_is_color,
                            use_outline: false,
                            native_1x: true,
                        });
                    }
                }
                if cached.word_geoms.len() == row.words.len() {
                    for (wi, word) in row.words.iter().enumerate() {
                        if word.char_emphasis.is_empty() {
                            continue;
                        }
                        let base_start = cached.word_geoms[wi].utf16_start;
                        for ce in &word.char_emphasis {
                            let cstart = base_start + ce.utf16_offset;
                            let clen = ce.utf16_len;
                            let ckey = AtlasKey::RowChar(row.index, cstart, clen);
                            if self.atlas.get(&ckey).is_none()
                                && let Some(ce_entry) = cached.char_entries.get(&(cstart, clen))
                            {
                                self.pending_jobs.push(RasterJob {
                                    key: ckey,
                                    layout: ce_entry.layout.clone(),
                                    dip_x0: -CHAR_CELL_PAD,
                                    dip_y0: -CHAR_CELL_PAD,
                                    dip_w: ce_entry.layout_w + CHAR_CELL_PAD * 2.0,
                                    dip_h: ce_entry.layout_h + CHAR_CELL_PAD * 2.0,
                                    is_color: ce_entry.is_color,
                                    use_outline: true,
                                    native_1x: false,
                                });
                            }
                        }
                    }
                }
            }
            if let Some(ckey_hash) = credits_hash
                && self.atlas.get(&AtlasKey::Credits(ckey_hash)).is_none()
                && let Some(cred) = &self.layout_cache.credits
            {
                let x0 = cred.tight_x0 - STRIP_PAD_X;
                let x1 = cred.tight_x1 + STRIP_PAD_X;
                self.pending_jobs.push(RasterJob {
                    key: AtlasKey::Credits(ckey_hash),
                    layout: cred.layout.clone(),
                    dip_x0: x0,
                    dip_y0: -STRIP_MIN_PAD_Y,
                    dip_w: (x1 - x0).max(1.0),
                    dip_h: (cred.height + STRIP_MIN_PAD_Y * 2.0).max(1.0),
                    is_color: cred.is_color,
                    use_outline: false,
                    native_1x: true,
                });
            }

            if self.pending_jobs.is_empty() {
                break;
            }
            // Unbind SRVs before D2D1 writes to atlas texture to avoid D3D11 resource hazards.
            unsafe { self.unbind_shader_io() };
            let recycled = self.atlas.rasterize_jobs(
                &self.device,
                &self.d2d_factory,
                self.rendering_params.as_ref(),
                self.outline_rendering_params.as_ref(),
                &self.pending_jobs,
                attempt == 0,
            )?;
            if recycled {
                any_recycled = true;
            } else {
                break;
            }
        }
        Ok((credits_hash, any_recycled))
    }

        #[allow(clippy::too_many_arguments)]
    pub(super) fn draw_tagged_quads(
        &mut self,
        rtv: &ID3D11RenderTargetView,
        rt_w: u32,
        rt_h: u32,
        vw: f32,
        vh: f32,
        edge_feather_px: f32,
        bottom_fade_inset_px: f32,
        output_straight: bool,
        mask_mode: QuadMaskMode,
    ) -> Result<()> {
        if self.quad_scratch.is_empty() {
            return Ok(());
        }
        self.upload_scratch.clear();
        self.upload_scratch.extend(self.quad_scratch.iter().map(|q| q.inst));

        let inst_srv = self
            .pipeline
            .upload_instances(&self.device, &self.context, &self.upload_scratch)?
            .clone();

        let is_mask = mask_mode != QuadMaskMode::Color;
        let blend: &ID3D11BlendState = if is_mask || !output_straight {
            &self.pipeline.blend_premul
        } else {
            &self.pipeline.blend_straight
        };

        let ctx = &self.context;
        let pipe = &self.pipeline;
        let vp = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: rt_w as f32,
            Height: rt_h as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        let samplers = [Some(pipe.sampler_linear.clone())];
        let cbs = [Some(pipe.cb_quad.clone())];
        let rtvs = [Some(rtv.clone())];

        unsafe {
            ctx.IASetInputLayout(None);
            ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.VSSetShader(&pipe.shaders.vs_quad, None);
            ctx.PSSetShader(&pipe.shaders.ps_quad, None);
            ctx.RSSetState(&pipe.rasterizer);
            ctx.RSSetViewports(Some(&[vp]));
            ctx.OMSetBlendState(blend, None, 0xFFFF_FFFF);
            ctx.OMSetDepthStencilState(None, 0);
            ctx.OMSetRenderTargets(Some(&rtvs), None);
            ctx.VSSetConstantBuffers(0, Some(&cbs));
            ctx.PSSetConstantBuffers(0, Some(&cbs));
            ctx.PSSetSamplers(0, Some(&samplers));
            let vs_srvs = [Some(inst_srv)];
            ctx.VSSetShaderResources(0, Some(&vs_srvs));
        }

        // Batch consecutive quads sharing a compatible atlas page (page_idx == None merges into current run).
        let n = self.quad_scratch.len();
        let mut i = 0usize;
        while i < n {
            let mut cur_page = self.quad_scratch[i].page_idx;
            let mut end = i + 1;
            while end < n {
                match (cur_page, self.quad_scratch[end].page_idx) {
                    (_, None) => end += 1,
                    (None, Some(p)) => {
                        cur_page = Some(p);
                        end += 1;
                    }
                    (Some(a), Some(b)) if a == b => end += 1,
                    _ => break,
                }
            }
            let (gamma, enhanced_contrast) = self
                .applied_crispness
                .unwrap_or(FontCrispness::Balanced)
                .dwrite_params();
            let globals = QuadGlobals {
                viewport_size: [vw, vh],
                inv_viewport: [1.0 / vw.max(1.0), 1.0 / vh.max(1.0)],
                edge_feather_px,
                output_straight: u32::from(output_straight),
                mask_only: mask_mode as u32,
                base_instance: i as u32,
                bottom_fade_inset_px,
                enhanced_contrast,
                _pad_bot: [0.0; 2],
                gamma_ratios: gamma_correction_ratios(gamma),
            };
            let atlas_srv = cur_page.and_then(|p| self.atlas.page_srv(p).cloned());
            let ps_srvs = [atlas_srv];
            unsafe {
                upload_cbuffer(ctx, &pipe.cb_quad, &globals)?;
                ctx.PSSetShaderResources(1, Some(&ps_srvs));
                ctx.DrawInstanced(6, (end - i) as u32, 0, 0);
            }
            i = end;
        }
        Ok(())
    }

    unsafe fn run_defocus_kawase(&self) -> Result<()> {
        let Some(blur) = self.targets.as_ref().and_then(|t| t.blur.as_ref()) else {
            return Ok(());
        };
        let pipe = &self.pipeline;
        unsafe {
            self.setup_fullscreen_state();
            self.run_kawase_pass(&pipe.shaders.ps_kawase_down, &blur.defocus, &blur.blur_half_a, 0.48)?;
            self.run_kawase_pass(&pipe.shaders.ps_kawase_down, &blur.blur_half_a, &blur.blur_quarter_mid, 0.52)?;
            self.run_kawase_pass(&pipe.shaders.ps_kawase_down, &blur.blur_quarter_mid, &blur.blur_eighth, 0.45)?;
            self.run_kawase_pass(&pipe.shaders.ps_kawase_up, &blur.blur_eighth, &blur.blur_quarter, 0.48)?;
            self.run_kawase_pass(&pipe.shaders.ps_kawase_up, &blur.blur_quarter, &blur.blur_half_b, 0.48)?;
        }
        Ok(())
    }

    pub(super) unsafe fn run_bloom_kawase(&self) -> Result<()> {
        let Some(bloom) = self.targets.as_ref().and_then(|t| t.bloom.as_ref()) else {
            return Ok(());
        };
        let pipe = &self.pipeline;
        unsafe {
            self.setup_fullscreen_state();
            self.run_kawase_pass(&pipe.shaders.ps_kawase_down, &bloom.bloom_half, &bloom.bloom_core, 0.45)?;
            self.run_kawase_pass(&pipe.shaders.ps_kawase_down, &bloom.bloom_core, &bloom.bloom_eighth, 0.55)?;
            self.run_kawase_pass(&pipe.shaders.ps_kawase_up, &bloom.bloom_eighth, &bloom.bloom_quarter, 0.55)?;
            self.run_kawase_pass(&pipe.shaders.ps_kawase_up, &bloom.bloom_quarter, &bloom.bloom_half, 0.60)?;
        }
        Ok(())
    }

    unsafe fn run_ambient_shadow_kawase(&self) -> Result<()> {
        let Some(sh) = self
            .targets
            .as_ref()
            .and_then(|t| t.ambient_shadow.as_ref())
        else {
            return Ok(());
        };
        let pipe = &self.pipeline;
        unsafe {
            self.setup_fullscreen_state();
            self.run_kawase_pass(&pipe.shaders.ps_kawase_down, &sh.half_a, &sh.quarter_a, 0.75)?;
            self.run_kawase_pass(&pipe.shaders.ps_kawase_down, &sh.quarter_a, &sh.eighth, 0.85)?;
            self.run_kawase_pass(&pipe.shaders.ps_kawase_up, &sh.eighth, &sh.quarter_b, 0.85)?;
            self.run_kawase_pass(&pipe.shaders.ps_kawase_up, &sh.quarter_b, &sh.half_b, 0.95)?;
        }
        Ok(())
    }

    unsafe fn run_composite_base(
        &self,
        style: &LyricStyle,
        clear_rgba: [f32; 4],
        has_defocus: bool,
        has_bloom: bool,
    ) -> Result<()> {
        unsafe {
            self.run_composite_base_ex(style, clear_rgba, has_defocus, has_bloom, false)
        }
    }

    pub(super) unsafe fn run_composite_base_ex(
        &self,
        style: &LyricStyle,
        clear_rgba: [f32; 4],
        has_defocus: bool,
        has_bloom: bool,
        has_sharp_tex: bool,
    ) -> Result<()> {
        let Some(targets) = &self.targets else {
            return Ok(());
        };
        let pipe = &self.pipeline;
        let luma = (0.2126 * style.text_rgb[0]
            + 0.7152 * style.text_rgb[1]
            + 0.0722 * style.text_rgb[2])
            .clamp(0.0, 1.0);
        let bloom_strength = 1.05 * (0.35 + 0.65 * luma);
        let rt_vh = targets.height as f32 / targets.dpi_scale;
        let active_vh = targets.active_height as f32 / targets.dpi_scale;
        let bucket_bot_pad = (rt_vh - active_vh).max(0.0);
        let has_ambient_shadow = style.text_shadow_rgba[3] > 0.005
            && targets.ambient_shadow.is_some();
        let comp = CompositeParams {
            viewport_size: [
                targets.width as f32 / targets.dpi_scale,
                rt_vh,
            ],
            edge_feather_px: style.edge_feather_px.max(0.0),
            bloom_strength,
            clear_rgba,
            text_rgb_pad: [
                style.text_rgb[0],
                style.text_rgb[1],
                style.text_rgb[2],
                style.bottom_fade_inset_px.max(0.0) + bucket_bot_pad,
            ],
            shadow_rgba: if has_ambient_shadow {
                style.text_shadow_rgba
            } else {
                [0.0; 4]
            },
            enable_blur: u32::from(has_defocus),
            has_bloom: u32::from(has_bloom),
            output_straight_alpha: u32::from(self.output_alpha_mode == OutputAlphaMode::Straight),
            has_sharp_tex: u32::from(has_sharp_tex),
        };
        let blur = if has_defocus { targets.blur.as_ref() } else { None };
        let bloom = if has_bloom { targets.bloom.as_ref() } else { None };
        let sharp = if has_sharp_tex {
            targets.sharp_premul.as_ref()
        } else {
            None
        };
        let shadow = if has_ambient_shadow {
            targets.ambient_shadow.as_ref()
        } else {
            None
        };
        let srvs = [
            blur.map(|b| b.defocus.srv.clone()),
            blur.map(|b| b.blur_half_a.srv.clone()),
            blur.map(|b| b.blur_quarter_mid.srv.clone()),
            blur.map(|b| b.blur_half_b.srv.clone()),
            bloom.map(|b| b.bloom_half.srv.clone()),
            bloom.map(|b| b.bloom_core.srv.clone()),
            blur.map(|b| b.lut.srv.clone()),
            sharp.map(|s| s.srv.clone()),
            shadow.map(|s| s.half_b.srv.clone()),
        ];
        unsafe {
            self.setup_fullscreen_state();
            upload_cbuffer(&self.context, &pipe.cb_composite, &comp)?;
            self.run_fullscreen_pass(
                &pipe.shaders.ps_composite,
                &targets.present.rtv,
                targets.present.width,
                targets.present.height,
                &srvs,
                &pipe.cb_composite,
            );
            self.unbind_shader_io();
        }
        Ok(())
    }

    unsafe fn setup_fullscreen_state(&self) {
        let ctx = &self.context;
        let pipe = &self.pipeline;
        let samplers = [Some(pipe.sampler_linear.clone())];
        unsafe {
            ctx.IASetInputLayout(None);
            ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.VSSetShader(&pipe.shaders.vs_fullscreen, None);
            ctx.RSSetState(&pipe.rasterizer);
            ctx.OMSetBlendState(&pipe.blend_disabled, None, 0xFFFF_FFFF);
            ctx.OMSetDepthStencilState(None, 0);
            ctx.PSSetSamplers(0, Some(&samplers));
        }
    }

    pub(super) unsafe fn unbind_shader_io(&self) {
        let null_srvs: [Option<ID3D11ShaderResourceView>; 9] =
            [None, None, None, None, None, None, None, None, None];
        let null_vs: [Option<ID3D11ShaderResourceView>; 1] = [None];
        unsafe {
            self.context.VSSetShaderResources(0, Some(&null_vs));
            self.context.PSSetShaderResources(0, Some(&null_srvs));
            self.context.OMSetRenderTargets(Some(&[]), None);
        }
    }

    unsafe fn run_kawase_pass(
        &self,
        ps: &ID3D11PixelShader,
        src: &TexTarget,
        dst: &TexTarget,
        offset: f32,
    ) -> Result<()> {
        let params = BlurParams {
            texel_size: [1.0 / src.width.max(1) as f32, 1.0 / src.height.max(1) as f32],
            offset,
            _pad: 0.0,
        };
        let srvs = [Some(src.srv.clone())];
        unsafe {
            upload_cbuffer(&self.context, &self.pipeline.cb_blur, &params)?;
            self.run_fullscreen_pass(ps, &dst.rtv, dst.width, dst.height, &srvs, &self.pipeline.cb_blur);
        }
        Ok(())
    }

    unsafe fn run_fullscreen_pass(
        &self,
        ps: &ID3D11PixelShader,
        rtv: &ID3D11RenderTargetView,
        width: u32,
        height: u32,
        srvs: &[Option<ID3D11ShaderResourceView>],
        cb: &ID3D11Buffer,
    ) {
        let ctx = &self.context;
        let vp = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: width as f32,
            Height: height as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        let rtvs = [Some(rtv.clone())];
        let cbs = [Some(cb.clone())];
        let clear_srvs: [Option<ID3D11ShaderResourceView>; 9] =
            [None, None, None, None, None, None, None, None, None];
        unsafe {
            ctx.PSSetShaderResources(0, Some(&clear_srvs));
            ctx.OMSetRenderTargets(Some(&rtvs), None);
            ctx.RSSetViewports(Some(&[vp]));
            ctx.PSSetShader(ps, None);
            ctx.PSSetConstantBuffers(0, Some(&cbs));
            ctx.PSSetShaderResources(0, Some(srvs));
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&clear_srvs));
            ctx.OMSetRenderTargets(Some(&[]), None);
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn defocus_signature(
    vw: f32,
    vh: f32,
    doc_rev: u64,
    layout_rebuilds: u64,
    blur_max: f32,
    roman_alpha: f32,
    trans_reveal: f32,
    indices: &[usize],
    rows: &[RowRenderState],
) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut mix = |v: u64| {
        h ^= v;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    };
    mix(vw.to_bits() as u64);
    mix(vh.to_bits() as u64);
    mix(doc_rev);
    mix(layout_rebuilds);
    mix((blur_max * 64.0).round() as i32 as u32 as u64);
    mix((roman_alpha * 512.0).round() as i32 as u32 as u64);
    mix((trans_reveal * 512.0).round() as i32 as u32 as u64);
    mix(indices.len() as u64);
    for &ri in indices {
        let r = &rows[ri];
        mix(r.index as u64);
        mix(r.src_index as u64);
        mix((r.y * 16.0).round() as i32 as u32 as u64);
        mix((r.height * 16.0).round() as i32 as u32 as u64);
        mix((r.scale * 1000.0).round() as i32 as u32 as u64);
        mix((r.alpha * 512.0).round() as i32 as u32 as u64);
        mix((r.trans_alpha * 512.0).round() as i32 as u32 as u64);
        mix((r.blur_px * 64.0).round() as i32 as u32 as u64);
        mix((r.bg_expand * 512.0).round() as i32 as u32 as u64);
        mix(u64::from(r.is_active));
        if row_has_word_motion(r) {
            mix(1);
            for w in &r.words {
                mix((w.lift_em * 512.0).round() as i32 as u32 as u64);
                mix((w.scale * 512.0).round() as i32 as u32 as u64);
                mix(w.char_emphasis.len() as u64);
                for ce in &w.char_emphasis {
                    mix((ce.lift_em * 256.0).round() as i32 as u32 as u64);
                    mix((ce.scale * 256.0).round() as i32 as u32 as u64);
                }
            }
        }
    }
    h
}
