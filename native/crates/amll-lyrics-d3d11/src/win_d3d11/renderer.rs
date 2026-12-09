//! Shared-device D3D11 + DirectWrite lyric surface renderer powered by a
//! shelf-packed `A8_UNORM` RowAtlas, GPU-instanced quad shader, and lazy
//! `R8_UNORM` Dual Kawase DoF & Bloom pyramids.

use std::path::PathBuf;

use amll_lyrics_core::{
    AmllLine, FontCrispness, LineAlign, LyricFrame, LyricStyle, MotionConfig, RowRenderState,
    position_at,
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
use windows_numerics::Matrix3x2;

use super::atlas::{AtlasKey, RasterJob, RowAtlas};
use super::fonts::{
    load_bundled_dwrite_fonts, load_dwrite_font_files, load_dwrite_fonts_from_memory,
};
use super::layout_cache::{
    LayoutCache, resolve_row_align, row_origin_x, row_pivot_x, shared_word_center,
    word_rect_vertical_bounds,
};
use super::shaders::{
    BlurParams, CompositeParams, GpuPipeline, OutputAlphaMode, QUAD_MODE_CIRCLE_DOT,
    QUAD_MODE_COLOR_BGRA, QUAD_MODE_MONO_A8, QUAD_MODE_ROUNDED_PILL, QuadGlobals, QuadInstance,
    upload_cbuffer,
};
use super::targets::{BLUR_LUT_HEIGHT, SurfaceTargets, TexTarget, fill_blur_lut};

/// Horizontal padding (DIPs) baked into each main/trans/roma atlas strip for italic overhang.
const STRIP_PAD_X: f32 = 14.0;
/// Minimum vertical padding (DIPs) baked into each atlas strip for ascender/descender overhang.
const STRIP_MIN_PAD_Y: f32 = 8.0;
/// Padding (DIPs) around unclipped single-character held-syllable wave cells.
const CHAR_CELL_PAD: f32 = 8.0;

struct TaggedQuad {
    page_idx: Option<usize>,
    inst: QuadInstance,
}

/// Shared-device D3D11 + DirectWrite lyric surface renderer.
pub struct LyricSurfaceRenderer {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    d2d_factory: ID2D1Factory,
    pub(super) dwrite_factory: IDWriteFactory,
    pipeline: GpuPipeline,
    targets: Option<SurfaceTargets>,
    atlas: RowAtlas,
    pub(super) layout_cache: LayoutCache,
    in_memory_font_loader: Option<IDWriteInMemoryFontFileLoader>,
    rendering_params: Option<IDWriteRenderingParams>,
    outline_rendering_params: Option<IDWriteRenderingParams>,
    applied_crispness: Option<FontCrispness>,
    output_alpha_mode: OutputAlphaMode,
    defocus_cache_key: Option<u64>,
    blur_lut_scratch: [u8; BLUR_LUT_HEIGHT],
    /// Reusable per-frame CPU staging buffers (zero per-frame Vec reallocations).
    sharp_indices: Vec<usize>,
    defocus_indices: Vec<usize>,
    blur_bands: Vec<[f32; 4]>,
    pending_jobs: Vec<RasterJob>,
    quad_scratch: Vec<TaggedQuad>,
    upload_scratch: Vec<QuadInstance>,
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
        Self::build_with_fonts(device, context, None, None)
    }

    /// Share an existing D3D11 device & immediate context and register font files on disk
    /// so DirectWrite memory-maps them directly with zero heap duplication.
    pub fn from_device_with_font_files(
        device: ID3D11Device,
        context: ID3D11DeviceContext,
        font_files: &[PathBuf],
    ) -> Result<Self> {
        Self::build_with_fonts(device, context, None, Some(font_files))
    }

    /// Share an existing D3D11 device & immediate context and register embedded
    /// TrueType/OpenType font bytes directly into DirectWrite's in-memory font collection.
    pub fn from_device_with_fonts(
        device: ID3D11Device,
        context: ID3D11DeviceContext,
        font_blobs: &[&[u8]],
    ) -> Result<Self> {
        Self::build_with_fonts(device, context, Some(font_blobs), None)
    }

    fn build_with_fonts(
        device: ID3D11Device,
        context: ID3D11DeviceContext,
        font_blobs: Option<&[&[u8]]>,
        font_files: Option<&[PathBuf]>,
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
            in_memory_font_loader,
            rendering_params: None,
            outline_rendering_params: None,
            applied_crispness: None,
            output_alpha_mode: OutputAlphaMode::Premultiplied,
            defocus_cache_key: None,
            blur_lut_scratch: [0u8; BLUR_LUT_HEIGHT],
            sharp_indices: Vec::with_capacity(16),
            defocus_indices: Vec::with_capacity(24),
            blur_bands: Vec::with_capacity(24),
            pending_jobs: Vec::with_capacity(32),
            quad_scratch: Vec::with_capacity(128),
            upload_scratch: Vec::with_capacity(128),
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

    /// Current GPU VRAM occupied by cached row-atlas pages (in bytes).
    pub fn atlas_vram_bytes(&self) -> u64 {
        self.atlas.vram_bytes()
    }

    /// Clear cached DirectWrite row layouts and atlas slots (e.g., on track switch).
    pub fn clear_layout_cache(&mut self) {
        self.layout_cache.clear();
        self.atlas.clear_slots();
        self.defocus_cache_key = None;
    }

    /// Release all offscreen GPU render targets and atlas pages to reclaim VRAM immediately.
    pub fn release_targets(&mut self) {
        unsafe { self.unbind_shader_io() };
        self.targets = None;
        self.atlas.release_gpu();
        self.defocus_cache_key = None;
        self.applied_crispness = None;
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
        if let Some(t) = &self.targets
            && t.width == width
            && t.height == height
            && (t.dpi_scale - dpi_scale).abs() < 1e-3
        {
            return Ok(());
        }
        let logical_w = (width as f32 / dpi_scale).max(1.0);
        self.atlas.configure(dpi_scale, logical_w);
        self.targets = Some(SurfaceTargets::new(&self.device, width, height, dpi_scale)?);
        self.defocus_cache_key = None;
        Ok(())
    }

    pub fn dpi_scale(&self) -> f32 {
        self.targets.as_ref().map(|t| t.dpi_scale).unwrap_or(1.0)
    }

    pub fn logical_size(&self) -> (f32, f32) {
        self.targets
            .as_ref()
            .map(|t| (t.width as f32 / t.dpi_scale, t.height as f32 / t.dpi_scale))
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

    fn ensure_rendering_params(&mut self, style: &LyricStyle) {
        if self.applied_crispness == Some(style.font_crispness) {
            return;
        }
        let (gamma, enhanced_contrast) = style.font_crispness.dwrite_params();
        if let Ok(params) = unsafe {
            self.dwrite_factory.CreateCustomRenderingParams(
                gamma,
                enhanced_contrast,
                0.0,
                DWRITE_PIXEL_GEOMETRY_FLAT,
                DWRITE_RENDERING_MODE_NATURAL_SYMMETRIC,
            )
        } {
            self.rendering_params = Some(params);
        }
        if let Ok(outline_params) = unsafe {
            self.dwrite_factory.CreateCustomRenderingParams(
                gamma,
                enhanced_contrast,
                0.0,
                DWRITE_PIXEL_GEOMETRY_FLAT,
                DWRITE_RENDERING_MODE_OUTLINE,
            )
        } {
            self.outline_rendering_params = Some(outline_params);
        }
        self.applied_crispness = Some(style.font_crispness);
        self.atlas.clear_slots();
        self.defocus_cache_key = None;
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
        let Some((vw, vh, phys_w, phys_h)) = self.targets.as_ref().map(|t| {
            (
                t.width as f32 / t.dpi_scale,
                t.height as f32 / t.dpi_scale,
                t.width,
                t.height,
            )
        }) else {
            return Ok(());
        };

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
        let credits_key_hash = self.ensure_visible_atlas_slots(
            frame,
            style,
            motion,
            vw,
            credits_y.is_some(),
        )?;
        if self.layout_cache.rebuilds != prev_rebuilds {
            self.defocus_cache_key = None;
        }

        // Compute defocus signature to skip DoF redraw & 5-pass Kawase when defocused rows are stationary.
        let defocus_dirty = if has_defocus {
            let sig = defocus_signature(
                vw,
                vh,
                self.layout_cache.rebuilds as u64,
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

        // Pass 1: Defocus R8 instanced render + 5-pass Dual Kawase (ONLY when blur is active & dirty).
        if has_defocus {
            let mut lut_buf = self.blur_lut_scratch;
            fill_blur_lut(vh, &self.blur_bands, &mut lut_buf);
            self.blur_lut_scratch = lut_buf;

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

            if defocus_dirty {
                self.quad_scratch.clear();
                let indices: Vec<usize> = self.defocus_indices.clone();
                for ri in indices {
                    self.emit_row_quads(
                        frame.playhead_ms,
                        &frame.rows[ri],
                        style,
                        motion,
                        vw,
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
                    vw,
                    vh,
                    0.0,
                    false,
                    true,
                )?;
                unsafe { self.run_defocus_kawase()? };
            }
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
            let all_vis: Vec<usize> = self
                .sharp_indices
                .iter()
                .chain(self.defocus_indices.iter())
                .copied()
                .collect();
            for ri in all_vis {
                if frame.rows[ri].words.iter().any(|w| w.glow_alpha > 0.005) {
                    self.emit_bloom_quads(frame.playhead_ms, &frame.rows[ri], style, motion, vw);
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
                vw,
                vh,
                0.0,
                false,
                true,
            )?;
            unsafe { self.run_bloom_kawase()? };
        }

        // Pass 3: Prepare `present` (background + defocus pyramid + bloom under-glow).
        let straight = self.output_alpha_mode == OutputAlphaMode::Straight;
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

        // Pass 4: Sharp foreground instanced quads directly onto `present` (1 DrawInstanced for page 0!).
        self.quad_scratch.clear();
        let sharp_list: Vec<usize> = self.sharp_indices.clone();
        for ri in sharp_list {
            self.emit_row_quads(
                frame.playhead_ms,
                &frame.rows[ri],
                style,
                motion,
                vw,
                true,
                frame.hovered_row == Some(ri),
            );
        }

        // Credits quad below final row.
        if let (Some(cy), Some(ckey)) = (credits_y, credits_key_hash)
            && let Some(slot) = self.atlas.get(&AtlasKey::Credits(ckey)).copied()
        {
            let col = tint_rgb(style.text_rgb, [0.94, 0.96, 1.0]);
            self.quad_scratch.push(TaggedQuad {
                page_idx: Some(slot.page_idx),
                inst: QuadInstance {
                    dst_rect: [
                        style.padding_x + slot.dip_x0,
                        cy + slot.dip_y0,
                        slot.dip_w,
                        slot.dip_h,
                    ],
                    uv_rect: [slot.u0, slot.v0, slot.du, slot.dv],
                    xform_row0: [1.0, 0.0, 0.0, 0.0],
                    xform_row1: [0.0, 1.0, 0.0, 0.0],
                    sweep: [0.0, 0.0, 0.42, 0.42],
                    color_mode: [
                        col[0],
                        col[1],
                        col[2],
                        if slot.is_color_bgra {
                            QUAD_MODE_COLOR_BGRA
                        } else {
                            QUAD_MODE_MONO_A8
                        },
                    ],
                    clip_extra: [-1e6, 1e6, 0.0, 1.0],
                },
            });
        }

        // Interlude 3-dot SDF circles (zero D2D1 calls).
        if let Some(inter) = &frame.interlude {
            let scale =
                (inter.snapshot.scale as f32 * style.dot_scale.clamp(0.3, 2.5)).clamp(0.0, 3.0);
            let dot_d = style.font_size * 0.27 * scale;
            let dot_g = style.font_size * 0.18 * scale;
            let r = dot_d * 0.5;
            if r > 0.25 {
                let span = dot_d * 3.0 + dot_g * 2.0;
                let left_x = match resolve_row_align(style.align, inter.is_duet) {
                    LineAlign::Left => style.padding_x,
                    LineAlign::Center => (vw - span) * 0.5,
                    LineAlign::Right => vw - style.padding_x - span,
                };
                let col = tint_rgb(style.text_rgb, [0.98, 0.99, 1.0]);
                for (di, dot_alpha) in inter.snapshot.dot_opacities.iter().enumerate() {
                    let a = (*dot_alpha as f32 * inter.snapshot.opacity as f32).clamp(0.0, 1.0);
                    if a <= 0.01 {
                        continue;
                    }
                    let cx = left_x + r + di as f32 * (dot_d + dot_g);
                    let cy = inter.y;
                    self.quad_scratch.push(TaggedQuad {
                        page_idx: None,
                        inst: QuadInstance {
                            dst_rect: [cx - r, cy - r, dot_d, dot_d],
                            uv_rect: [0.0; 4],
                            xform_row0: [1.0, 0.0, 0.0, 0.0],
                            xform_row1: [0.0, 1.0, 0.0, 0.0],
                            sweep: [0.0, 0.0, a, a],
                            color_mode: [col[0], col[1], col[2], QUAD_MODE_CIRCLE_DOT],
                            clip_extra: [-1e6, 1e6, 0.0, 1.0],
                        },
                    });
                }
            }
        }

        self.draw_tagged_quads(
            &present_rtv,
            phys_w,
            phys_h,
            vw,
            vh,
            style.edge_feather_px.max(0.0),
            straight,
            false,
        )?;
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
    ) -> Result<Option<u64>> {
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
            if row.word_timed && (row.is_active || row.words.iter().any(|w| w.glow_alpha > 0.005)) {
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
        for _attempt in 0..2 {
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
            )?;
            if !recycled {
                break;
            }
        }
        Ok(credits_hash)
    }

    #[allow(clippy::too_many_arguments)]
    fn emit_row_quads(
        &mut self,
        playhead_ms: f64,
        row: &RowRenderState,
        style: &LyricStyle,
        _motion: &MotionConfig,
        vw: f32,
        is_sharp_target: bool,
        is_hovered: bool,
    ) {
        let bg_vis = if row.is_bg {
            row.bg_expand.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let bg_alpha_vis = if row.is_bg {
            smoothstep01((bg_vis - 0.18) / 0.74)
        } else {
            1.0
        };
        if bg_alpha_vis <= 0.01 {
            return;
        }
        let Some(cached) = self.layout_cache.rows.get(row.index).and_then(|o| o.as_ref()) else {
            return;
        };

        let max_w = cached.max_w;
        let font_size = cached.font_size;
        let row_align = resolve_row_align(style.align, row.is_duet);
        let col_origin_x = row_origin_x(row_align, vw, style.padding_x, max_w);
        let origin_x = col_origin_x + cached.main_offset_x;

        let (clip_top, clip_bottom) = if row.is_bg && bg_vis < 0.995 {
            (row.y - 4.0, row.y + row.height + 4.0 * bg_vis)
        } else {
            (-1e6, 1e6)
        };
        let feather_flag = if is_sharp_target { 1.0 } else { 0.0 };

        let visual_scale = row.scale * if row.is_bg { 0.88 + 0.12 * bg_vis } else { 1.0 };
        let bg_slide_y = if row.is_bg {
            -(1.0 - bg_vis) * font_size * 0.22
        } else {
            0.0
        };
        let pivot_x = row_pivot_x(row_align, col_origin_x, max_w);
        let pivot_y = row.y + row.height * 0.5;
        let row_xform = if (visual_scale - 1.0).abs() > 0.0005 || bg_slide_y.abs() > 0.05 {
            scale_and_translate_about(visual_scale, pivot_x, pivot_y, 0.0, bg_slide_y)
        } else {
            Matrix3x2::identity()
        };

        let base_alpha = (row.alpha * bg_alpha_vis).clamp(0.0, 1.0);

        // Hover rounded highlight pill (pure GPU SDF, zero D2D1 calls).
        if is_hovered && is_sharp_target && !row.is_bg && style.hover_bg_alpha > 0.001 {
            let pad_x = (style.font_size * 0.34).clamp(10.0, 18.0);
            let pad_y = (style.font_size * 0.22).clamp(6.0, 12.0);
            let radius = style.hover_radius_px.clamp(0.0, 48.0);
            let left = (col_origin_x - pad_x).max(4.0);
            let right = (col_origin_x + max_w + pad_x).min(vw - 4.0);
            let top = row.y - pad_y;
            let bottom = row.y + row.height + pad_y;
            let col = tint_rgb(style.text_rgb, [1.0, 1.0, 1.0]);
            self.quad_scratch.push(TaggedQuad {
                page_idx: None,
                inst: QuadInstance {
                    dst_rect: [left, top, (right - left).max(1.0), (bottom - top).max(1.0)],
                    uv_rect: [0.0; 4],
                    xform_row0: [1.0, 0.0, 0.0, 0.0],
                    xform_row1: [0.0, 1.0, 0.0, 0.0],
                    sweep: [0.0, 0.0, style.hover_bg_alpha, style.hover_bg_alpha],
                    color_mode: [col[0], col[1], col[2], QUAD_MODE_ROUNDED_PILL],
                    clip_extra: [-1e6, 1e6, radius, 1.0],
                },
            });
        }

        // Main lyric line.
        if let Some(main_slot) = self.atlas.get(&AtlasKey::RowMain(row.index)).copied() {
            let (pw, ph) = self.atlas.page_size(main_slot.page_idx);
            let main_mode = if main_slot.is_color_bgra {
                QUAD_MODE_COLOR_BGRA
            } else {
                QUAD_MODE_MONO_A8
            };
            if row.is_active
                && row.word_timed
                && !cached.word_geoms.is_empty()
                && cached.word_geoms.len() == row.words.len()
                && let Some(masks) = &cached.word_masks
            {
                let line_offset = ((playhead_ms - cached.line_start_ms) / cached.line_duration_ms)
                    .clamp(0.0, 1.0) as f32;
                let lit_rgb = tint_rgb(style.text_rgb, [1.0, 1.0, 1.0]);
                let unlit_a = if row.is_bg {
                    (style.bg_unlit_alpha() * bg_alpha_vis)
                        .min(base_alpha)
                        .clamp(0.0, 1.0)
                } else {
                    (style.unlit_active_alpha * bg_alpha_vis)
                        .min(base_alpha * 0.85)
                        .clamp(0.0, 1.0)
                };

                let mut unlit_clips: Vec<[f32; 4]> = Vec::new();
                let mut lit_batches: Vec<(i32, f32, Vec<[f32; 4]>)> = Vec::new();

                for (wi, geom) in cached.word_geoms.iter().enumerate() {
                    if geom.is_whitespace || geom.rects.is_empty() {
                        continue;
                    }
                    let word = &row.words[wi];
                    let spec = masks.specs[wi];
                    let mask_pos = position_at(&masks.keyframes[wi], line_offset);
                    let mask_width = spec.total_aspect() * spec.total_width();
                    let band_start_local = mask_pos + spec.left_percent() / 100.0 * mask_width;

                    let lift_px = word.lift_em * font_size;
                    let word_scale = word.scale.clamp(0.85, 1.35);
                    let has_scale = (word_scale - 1.0).abs() > 0.0005;
                    let has_lift = lift_px.abs() > 0.05;

                    // Unclipped per-character held-note wave from cached 1-char outline atlas cells.
                    if !word.char_emphasis.is_empty() {
                        for ce in &word.char_emphasis {
                            let ckey = (geom.utf16_start + ce.utf16_offset, ce.utf16_len);
                            let Some(ce_entry) = cached.char_entries.get(&ckey) else {
                                continue;
                            };
                            let Some(cslot) =
                                self.atlas.get(&AtlasKey::RowChar(row.index, ckey.0, ckey.1)).copied()
                            else {
                                continue;
                            };
                            let cmode = if cslot.is_color_bgra {
                                QUAD_MODE_COLOR_BGRA
                            } else {
                                QUAD_MODE_MONO_A8
                            };
                            for m in &ce_entry.metrics {
                                if m.width <= 0.01 {
                                    continue;
                                }
                                let parent = geom
                                    .rects
                                    .iter()
                                    .find(|r| (r.top - m.top).abs() < 2.0)
                                    .unwrap_or(&geom.rects[0]);
                                let char_left = origin_x + m.left;
                                let char_right = char_left + m.width;
                                let char_top = row.y + m.top;
                                let char_cx = char_left + m.width * 0.5;
                                let char_cy = char_top + m.height * 0.5;
                                let char_xform = scale_and_translate_about(
                                    ce.scale.clamp(0.95, 1.12),
                                    char_cx,
                                    char_cy,
                                    ce.shift_x_em * font_size,
                                    ce.lift_em * font_size,
                                );
                                let total_xform = mul_matrix(char_xform, row_xform);
                                let grad_start_x = (origin_x + parent.left) - spec.padding
                                    + (band_start_local - parent.offset_in_word);
                                let grad_end_x = grad_start_x + spec.fade_width;
                                let sweep = make_sweep(
                                    grad_start_x,
                                    grad_end_x,
                                    char_left,
                                    char_right,
                                    base_alpha,
                                    unlit_a,
                                );
                                self.quad_scratch.push(TaggedQuad {
                                    page_idx: Some(cslot.page_idx),
                                    inst: QuadInstance {
                                        dst_rect: [
                                            char_left + cslot.dip_x0,
                                            char_top + cslot.dip_y0,
                                            cslot.dip_w,
                                            cslot.dip_h,
                                        ],
                                        uv_rect: [cslot.u0, cslot.v0, cslot.du, cslot.dv],
                                        xform_row0: mat_row0(total_xform),
                                        xform_row1: mat_row1(total_xform),
                                        sweep,
                                        color_mode: [lit_rgb[0], lit_rgb[1], lit_rgb[2], cmode],
                                        clip_extra: [clip_top, clip_bottom, 0.0, feather_flag],
                                    },
                                });
                            }
                        }
                        continue;
                    }

                    // Batch contiguous stationary unlit or uniformly-lifted fully-lit word spans.
                    if !has_scale {
                        let mut all_unlit = !has_lift;
                        let mut all_lit = true;
                        for rect in &geom.rects {
                            if rect.width <= 0.01 {
                                continue;
                            }
                            let rect_left = origin_x + rect.left;
                            let rect_right = rect_left + rect.width;
                            let grad_start_x =
                                rect_left - spec.padding + (band_start_local - rect.offset_in_word);
                            let grad_end_x = grad_start_x + spec.fade_width;
                            if grad_end_x > rect_left - 0.5 {
                                all_unlit = false;
                            }
                            if grad_start_x < rect_right + 0.5 {
                                all_lit = false;
                            }
                        }
                        if all_unlit {
                            for rect in &geom.rects {
                                if rect.width <= 0.01 {
                                    continue;
                                }
                                let (ct, cb) = word_rect_vertical_bounds(rect, 0.0, font_size);
                                let lx0 = rect.left - if rect.is_line_start { 12.0 } else { 0.0 };
                                let lx1 = rect.left + rect.width
                                    + if rect.is_line_end { 12.0 } else { 0.0 };
                                push_merged_local(&mut unlit_clips, [lx0, ct, lx1, cb]);
                            }
                            continue;
                        }
                        if all_lit {
                            let lift_q = (lift_px * 32.0).round() as i32;
                            let entry = match lit_batches.last_mut() {
                                Some(last) if last.0 == lift_q => last,
                                _ => {
                                    lit_batches.push((lift_q, lift_px, Vec::new()));
                                    lit_batches.last_mut().expect("just pushed")
                                }
                            };
                            for rect in &geom.rects {
                                if rect.width <= 0.01 {
                                    continue;
                                }
                                let (ct, cb) = word_rect_vertical_bounds(rect, 0.0, font_size);
                                let lx0 = rect.left - if rect.is_line_start { 12.0 } else { 0.0 };
                                let lx1 = rect.left + rect.width
                                    + if rect.is_line_end { 12.0 } else { 0.0 };
                                push_merged_local(&mut entry.2, [lx0, ct, lx1, cb]);
                            }
                            continue;
                        }
                    }

                    // Active sweeping / scaled word rects.
                    let word_xform = if has_scale || has_lift {
                        let (pivot_cx, pivot_cy) = if has_scale {
                            shared_word_center(&cached.word_geoms, &row.words, wi)
                        } else {
                            (geom.center_x, geom.center_y)
                        };
                        scale_and_translate_about(
                            word_scale,
                            origin_x + pivot_cx,
                            row.y + pivot_cy,
                            0.0,
                            lift_px,
                        )
                    } else {
                        Matrix3x2::identity()
                    };
                    let total_xform = mul_matrix(word_xform, row_xform);

                    for rect in &geom.rects {
                        if rect.width <= 0.01 {
                            continue;
                        }
                        let rect_left = origin_x + rect.left;
                        let rect_right = rect_left + rect.width;
                        let lx0 = rect.left - if rect.is_line_start { 12.0 } else { 0.0 };
                        let lx1 = rect.left + rect.width + if rect.is_line_end { 12.0 } else { 0.0 };
                        let (ly0, ly1) = word_rect_vertical_bounds(rect, 0.0, font_size);
                        let grad_start_x =
                            rect_left - spec.padding + (band_start_local - rect.offset_in_word);
                        let grad_end_x = grad_start_x + spec.fade_width;
                        let sweep = make_sweep(
                            grad_start_x,
                            grad_end_x,
                            rect_left,
                            rect_right,
                            base_alpha,
                            unlit_a,
                        );
                        let uv = main_slot.sub_uv(lx0, ly0, lx1, ly1, pw, ph);
                        self.quad_scratch.push(TaggedQuad {
                            page_idx: Some(main_slot.page_idx),
                            inst: QuadInstance {
                                dst_rect: [
                                    origin_x + lx0,
                                    row.y + ly0,
                                    (lx1 - lx0).max(0.1),
                                    (ly1 - ly0).max(0.1),
                                ],
                                uv_rect: uv,
                                xform_row0: mat_row0(total_xform),
                                xform_row1: mat_row1(total_xform),
                                sweep,
                                color_mode: [lit_rgb[0], lit_rgb[1], lit_rgb[2], main_mode],
                                clip_extra: [clip_top, clip_bottom, 0.0, feather_flag],
                            },
                        });
                    }
                }

                // Flush batched stationary unlit spans.
                let unlit_rgb = tint_rgb(style.text_rgb, [0.97, 0.98, 1.0]);
                for &[lx0, ly0, lx1, ly1] in &unlit_clips {
                    let uv = main_slot.sub_uv(lx0, ly0, lx1, ly1, pw, ph);
                    self.quad_scratch.push(TaggedQuad {
                        page_idx: Some(main_slot.page_idx),
                        inst: QuadInstance {
                            dst_rect: [
                                origin_x + lx0,
                                row.y + ly0,
                                (lx1 - lx0).max(0.1),
                                (ly1 - ly0).max(0.1),
                            ],
                            uv_rect: uv,
                            xform_row0: mat_row0(row_xform),
                            xform_row1: mat_row1(row_xform),
                            sweep: [0.0, 0.0, unlit_a, unlit_a],
                            color_mode: [unlit_rgb[0], unlit_rgb[1], unlit_rgb[2], main_mode],
                            clip_extra: [clip_top, clip_bottom, 0.0, feather_flag],
                        },
                    });
                }

                // Flush batched uniformly-lifted fully-lit spans.
                for (_, lift_px, clips) in &lit_batches {
                    let lift_xform = if lift_px.abs() > 0.05 {
                        mul_matrix(
                            Matrix3x2 {
                                M11: 1.0,
                                M12: 0.0,
                                M21: 0.0,
                                M22: 1.0,
                                M31: 0.0,
                                M32: *lift_px,
                            },
                            row_xform,
                        )
                    } else {
                        row_xform
                    };
                    for &[lx0, ly0, lx1, ly1] in clips {
                        let uv = main_slot.sub_uv(lx0, ly0, lx1, ly1, pw, ph);
                        self.quad_scratch.push(TaggedQuad {
                            page_idx: Some(main_slot.page_idx),
                            inst: QuadInstance {
                                dst_rect: [
                                    origin_x + lx0,
                                    row.y + ly0,
                                    (lx1 - lx0).max(0.1),
                                    (ly1 - ly0).max(0.1),
                                ],
                                uv_rect: uv,
                                xform_row0: mat_row0(lift_xform),
                                xform_row1: mat_row1(lift_xform),
                                sweep: [0.0, 0.0, base_alpha, base_alpha],
                                color_mode: [lit_rgb[0], lit_rgb[1], lit_rgb[2], main_mode],
                                clip_extra: [clip_top, clip_bottom, 0.0, feather_flag],
                            },
                        });
                    }
                }
            } else {
                // Inactive / line-timed row: 1 single quad for the entire main text!
                let col = if row.is_active {
                    tint_rgb(style.text_rgb, [1.0, 1.0, 1.0])
                } else {
                    tint_rgb(style.text_rgb, [0.97, 0.98, 1.0])
                };
                self.quad_scratch.push(TaggedQuad {
                    page_idx: Some(main_slot.page_idx),
                    inst: QuadInstance {
                        dst_rect: [
                            origin_x + main_slot.dip_x0,
                            row.y + main_slot.dip_y0,
                            main_slot.dip_w,
                            main_slot.dip_h,
                        ],
                        uv_rect: [main_slot.u0, main_slot.v0, main_slot.du, main_slot.dv],
                        xform_row0: mat_row0(row_xform),
                        xform_row1: mat_row1(row_xform),
                        sweep: [0.0, 0.0, base_alpha, base_alpha],
                        color_mode: [col[0], col[1], col[2], main_mode],
                        clip_extra: [clip_top, clip_bottom, 0.0, feather_flag],
                    },
                });
            }
        }

        // Translation sub-line (1 quad).
        let mut sub_y = row.y + cached.main_height;
        if cached.trans_layout.is_some() {
            sub_y += style.trans_gap;
            let ta = (row.trans_alpha * bg_alpha_vis).clamp(0.0, 1.0);
            if ta > 0.005
                && let Some(tslot) = self.atlas.get(&AtlasKey::RowTrans(row.index)).copied()
            {
                let col = tint_rgb(style.text_rgb, [0.95, 0.97, 1.0]);
                let mode = if tslot.is_color_bgra {
                    QUAD_MODE_COLOR_BGRA
                } else {
                    QUAD_MODE_MONO_A8
                };
                self.quad_scratch.push(TaggedQuad {
                    page_idx: Some(tslot.page_idx),
                    inst: QuadInstance {
                        dst_rect: [
                            col_origin_x + tslot.dip_x0,
                            sub_y + tslot.dip_y0,
                            tslot.dip_w,
                            tslot.dip_h,
                        ],
                        uv_rect: [tslot.u0, tslot.v0, tslot.du, tslot.dv],
                        xform_row0: mat_row0(row_xform),
                        xform_row1: mat_row1(row_xform),
                        sweep: [0.0, 0.0, ta, ta],
                        color_mode: [col[0], col[1], col[2], mode],
                        clip_extra: [clip_top, clip_bottom, 0.0, feather_flag],
                    },
                });
            }
            sub_y += cached.trans_height;
        }

        // Romanization sub-line (1 quad).
        if cached.roma_layout.is_some() {
            sub_y += style.trans_gap * 0.6;
            let pass_fade = if row.is_passed {
                (row.alpha / style.passed_alpha.max(0.05)).clamp(0.0, 1.0)
            } else {
                1.0
            };
            let ra = (style.roman_alpha.clamp(0.0, 1.0) * pass_fade * bg_alpha_vis).clamp(0.0, 1.0);
            if ra > 0.005
                && let Some(rslot) = self.atlas.get(&AtlasKey::RowRoma(row.index)).copied()
            {
                let col = tint_rgb(style.text_rgb, [0.92, 0.95, 1.0]);
                let mode = if rslot.is_color_bgra {
                    QUAD_MODE_COLOR_BGRA
                } else {
                    QUAD_MODE_MONO_A8
                };
                self.quad_scratch.push(TaggedQuad {
                    page_idx: Some(rslot.page_idx),
                    inst: QuadInstance {
                        dst_rect: [
                            col_origin_x + rslot.dip_x0,
                            sub_y + rslot.dip_y0,
                            rslot.dip_w,
                            rslot.dip_h,
                        ],
                        uv_rect: [rslot.u0, rslot.v0, rslot.du, rslot.dv],
                        xform_row0: mat_row0(row_xform),
                        xform_row1: mat_row1(row_xform),
                        sweep: [0.0, 0.0, ra, ra],
                        color_mode: [col[0], col[1], col[2], mode],
                        clip_extra: [clip_top, clip_bottom, 0.0, feather_flag],
                    },
                });
            }
        }
    }

    fn emit_bloom_quads(
        &mut self,
        playhead_ms: f64,
        row: &RowRenderState,
        style: &LyricStyle,
        _motion: &MotionConfig,
        vw: f32,
    ) {
        let bg_vis = if row.is_bg {
            row.bg_expand.clamp(0.0, 1.0)
        } else {
            1.0
        };
        let bg_alpha_vis = if row.is_bg {
            smoothstep01((bg_vis - 0.18) / 0.74)
        } else {
            1.0
        };
        if bg_alpha_vis <= 0.01 {
            return;
        }
        if !row.word_timed {
            return;
        }
        let Some(cached) = self.layout_cache.rows.get(row.index).and_then(|o| o.as_ref()) else {
            return;
        };
        if cached.word_geoms.len() != row.words.len() {
            return;
        }
        let Some(masks) = &cached.word_masks else {
            return;
        };
        let Some(main_slot) = self.atlas.get(&AtlasKey::RowMain(row.index)).copied() else {
            return;
        };
        let (pw, ph) = self.atlas.page_size(main_slot.page_idx);
        let main_mode = if main_slot.is_color_bgra {
            QUAD_MODE_COLOR_BGRA
        } else {
            QUAD_MODE_MONO_A8
        };

        let line_offset = if !row.is_active && row.is_passed {
            1.0_f32
        } else {
            ((playhead_ms - cached.line_start_ms) / cached.line_duration_ms).clamp(0.0, 1.0) as f32
        };
        let row_alpha_norm = if row.is_bg {
            (row.alpha / style.bg_lit_alpha().max(0.05)).clamp(0.0, 1.0)
        } else {
            (row.alpha / style.active_alpha.max(0.05)).clamp(0.0, 1.0)
        };

        let max_w = cached.max_w;
        let font_size = cached.font_size;
        let row_align = resolve_row_align(style.align, row.is_duet);
        let col_origin_x = row_origin_x(row_align, vw, style.padding_x, max_w);
        let origin_x = col_origin_x + cached.main_offset_x;
        let visual_scale = row.scale * if row.is_bg { 0.88 + 0.12 * bg_vis } else { 1.0 };
        let bg_slide_y = if row.is_bg {
            -(1.0 - bg_vis) * font_size * 0.22
        } else {
            0.0
        };
        let pivot_x = row_pivot_x(row_align, col_origin_x, max_w);
        let pivot_y = row.y + row.height * 0.5;
        let row_xform = if (visual_scale - 1.0).abs() > 0.0005 || bg_slide_y.abs() > 0.05 {
            scale_and_translate_about(visual_scale, pivot_x, pivot_y, 0.0, bg_slide_y)
        } else {
            Matrix3x2::identity()
        };
        let (clip_top, clip_bottom) = if row.is_bg && bg_vis < 0.995 {
            (row.y - 4.0, row.y + row.height + 4.0)
        } else {
            (-1e6, 1e6)
        };

        for (wi, geom) in cached.word_geoms.iter().enumerate() {
            let word = &row.words[wi];
            if geom.is_whitespace || geom.rects.is_empty() || word.glow_alpha <= 0.005 {
                continue;
            }
            let spec = masks.specs[wi];
            let mask_pos = position_at(&masks.keyframes[wi], line_offset);
            let mask_width = spec.total_aspect() * spec.total_width();
            let band_start_local = mask_pos + spec.left_percent() / 100.0 * mask_width;

            if !word.char_emphasis.is_empty() {
                for ce in &word.char_emphasis {
                    if ce.glow_alpha <= 0.005 {
                        continue;
                    }
                    let ckey = (geom.utf16_start + ce.utf16_offset, ce.utf16_len);
                    let Some(ce_entry) = cached.char_entries.get(&ckey) else {
                        continue;
                    };
                    let Some(cslot) =
                        self.atlas.get(&AtlasKey::RowChar(row.index, ckey.0, ckey.1)).copied()
                    else {
                        continue;
                    };
                    let glow_a = (ce.glow_alpha * row_alpha_norm * bg_alpha_vis * 0.90).clamp(0.0, 1.0);
                    if glow_a <= 0.004 {
                        continue;
                    }
                    let cmode = if cslot.is_color_bgra {
                        QUAD_MODE_COLOR_BGRA
                    } else {
                        QUAD_MODE_MONO_A8
                    };
                    for m in &ce_entry.metrics {
                        if m.width <= 0.01 {
                            continue;
                        }
                        let parent = geom
                            .rects
                            .iter()
                            .find(|r| (r.top - m.top).abs() < 2.0)
                            .unwrap_or(&geom.rects[0]);
                        let char_left = origin_x + m.left;
                        let char_right = char_left + m.width;
                        let char_top = row.y + m.top;
                        let char_cx = char_left + m.width * 0.5;
                        let char_cy = char_top + m.height * 0.5;
                        let char_xform = scale_and_translate_about(
                            ce.scale.clamp(0.95, 1.12),
                            char_cx,
                            char_cy,
                            ce.shift_x_em * font_size,
                            ce.lift_em * font_size,
                        );
                        let total_xform = mul_matrix(char_xform, row_xform);
                        let grad_start_x = (origin_x + parent.left) - spec.padding
                            + (band_start_local - parent.offset_in_word);
                        let grad_end_x = grad_start_x + spec.fade_width;
                        if grad_end_x <= char_left - 0.5 {
                            continue;
                        }
                        let sweep =
                            make_sweep(grad_start_x, grad_end_x, char_left, char_right, glow_a, 0.0);
                        self.quad_scratch.push(TaggedQuad {
                            page_idx: Some(cslot.page_idx),
                            inst: QuadInstance {
                                dst_rect: [
                                    char_left + cslot.dip_x0,
                                    char_top + cslot.dip_y0,
                                    cslot.dip_w,
                                    cslot.dip_h,
                                ],
                                uv_rect: [cslot.u0, cslot.v0, cslot.du, cslot.dv],
                                xform_row0: mat_row0(total_xform),
                                xform_row1: mat_row1(total_xform),
                                sweep,
                                color_mode: [1.0, 1.0, 1.0, cmode],
                                clip_extra: [clip_top, clip_bottom, 0.0, 0.0],
                            },
                        });
                    }
                }
                continue;
            }

            let lift_px = word.lift_em * font_size;
            let word_scale = word.scale.clamp(0.85, 1.35);
            let (pivot_cx, pivot_cy) = shared_word_center(&cached.word_geoms, &row.words, wi);
            let word_xform = if (word_scale - 1.0).abs() > 0.0005 || lift_px.abs() > 0.05 {
                scale_and_translate_about(
                    word_scale,
                    origin_x + pivot_cx,
                    row.y + pivot_cy,
                    0.0,
                    lift_px,
                )
            } else {
                Matrix3x2::identity()
            };
            let total_xform = mul_matrix(word_xform, row_xform);
            let glow_a = (word.glow_alpha * row_alpha_norm * bg_alpha_vis * 0.88).clamp(0.0, 1.0);
            if glow_a <= 0.004 {
                continue;
            }

            for rect in &geom.rects {
                if rect.width <= 0.01 {
                    continue;
                }
                let rect_left = origin_x + rect.left;
                let rect_right = rect_left + rect.width;
                let grad_start_x =
                    rect_left - spec.padding + (band_start_local - rect.offset_in_word);
                let grad_end_x = grad_start_x + spec.fade_width;
                if grad_end_x <= rect_left - 0.5 {
                    continue;
                }
                let lx0 = rect.left - if rect.is_line_start { 12.0 } else { 0.0 };
                let lx1 = rect.left + rect.width + if rect.is_line_end { 12.0 } else { 0.0 };
                let (ly0, ly1) = word_rect_vertical_bounds(rect, 0.0, font_size);
                let sweep = make_sweep(grad_start_x, grad_end_x, rect_left, rect_right, glow_a, 0.0);
                let uv = main_slot.sub_uv(lx0, ly0, lx1, ly1, pw, ph);
                self.quad_scratch.push(TaggedQuad {
                    page_idx: Some(main_slot.page_idx),
                    inst: QuadInstance {
                        dst_rect: [
                            origin_x + lx0,
                            row.y + ly0,
                            (lx1 - lx0).max(0.1),
                            (ly1 - ly0).max(0.1),
                        ],
                        uv_rect: uv,
                        xform_row0: mat_row0(total_xform),
                        xform_row1: mat_row1(total_xform),
                        sweep,
                        color_mode: [1.0, 1.0, 1.0, main_mode],
                        clip_extra: [clip_top, clip_bottom, 0.0, 0.0],
                    },
                });
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn draw_tagged_quads(
        &mut self,
        rtv: &ID3D11RenderTargetView,
        rt_w: u32,
        rt_h: u32,
        vw: f32,
        vh: f32,
        edge_feather_px: f32,
        output_straight: bool,
        mask_only: bool,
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

        let blend: &ID3D11BlendState = if mask_only || !output_straight {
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
            let globals = QuadGlobals {
                viewport_size: [vw, vh],
                inv_viewport: [1.0 / vw.max(1.0), 1.0 / vh.max(1.0)],
                edge_feather_px,
                output_straight: u32::from(output_straight),
                mask_only: u32::from(mask_only),
                base_instance: i as u32,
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
            self.run_kawase_pass(&pipe.shaders.ps_kawase_down, &blur.defocus, &blur.blur_half_a, 0.5)?;
            self.run_kawase_pass(&pipe.shaders.ps_kawase_down, &blur.blur_half_a, &blur.blur_quarter_mid, 0.6)?;
            self.run_kawase_pass(&pipe.shaders.ps_kawase_down, &blur.blur_quarter_mid, &blur.blur_eighth, 0.65)?;
            self.run_kawase_pass(&pipe.shaders.ps_kawase_up, &blur.blur_eighth, &blur.blur_quarter, 0.65)?;
            self.run_kawase_pass(&pipe.shaders.ps_kawase_up, &blur.blur_quarter, &blur.blur_half_b, 0.65)?;
        }
        Ok(())
    }

    unsafe fn run_bloom_kawase(&self) -> Result<()> {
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

    unsafe fn run_composite_base(
        &self,
        style: &LyricStyle,
        clear_rgba: [f32; 4],
        has_defocus: bool,
        has_bloom: bool,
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
        let comp = CompositeParams {
            viewport_size: [
                targets.width as f32 / targets.dpi_scale,
                targets.height as f32 / targets.dpi_scale,
            ],
            edge_feather_px: style.edge_feather_px.max(0.0),
            bloom_strength,
            clear_rgba,
            text_rgb_pad: [style.text_rgb[0], style.text_rgb[1], style.text_rgb[2], 0.0],
            enable_blur: u32::from(has_defocus),
            has_bloom: u32::from(has_bloom),
            output_straight_alpha: u32::from(self.output_alpha_mode == OutputAlphaMode::Straight),
            _pad0: 0,
        };
        let blur = if has_defocus { targets.blur.as_ref() } else { None };
        let bloom = if has_bloom { targets.bloom.as_ref() } else { None };
        let srvs = [
            blur.map(|b| b.defocus.srv.clone()),
            blur.map(|b| b.blur_half_a.srv.clone()),
            blur.map(|b| b.blur_quarter_mid.srv.clone()),
            blur.map(|b| b.blur_half_b.srv.clone()),
            bloom.map(|b| b.bloom_half.srv.clone()),
            bloom.map(|b| b.bloom_core.srv.clone()),
            blur.map(|b| b.lut.srv.clone()),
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

    unsafe fn unbind_shader_io(&self) {
        let null_srvs: [Option<ID3D11ShaderResourceView>; 7] =
            [None, None, None, None, None, None, None];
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
        let clear_srvs: [Option<ID3D11ShaderResourceView>; 7] =
            [None, None, None, None, None, None, None];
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

fn tint_rgb(base: [f32; 3], scale: [f32; 3]) -> [f32; 3] {
    [
        (base[0] * scale[0]).clamp(0.0, 1.0),
        (base[1] * scale[1]).clamp(0.0, 1.0),
        (base[2] * scale[2]).clamp(0.0, 1.0),
    ]
}

fn make_sweep(
    grad_start_x: f32,
    grad_end_x: f32,
    left: f32,
    right: f32,
    lit_a: f32,
    unlit_a: f32,
) -> [f32; 4] {
    if grad_start_x >= right + 0.5 {
        [0.0, 0.0, lit_a, lit_a]
    } else if grad_end_x <= left - 0.5 {
        [0.0, 0.0, unlit_a, unlit_a]
    } else {
        let fade_w = (grad_end_x - grad_start_x).max(1.0);
        [grad_start_x, 1.0 / fade_w, lit_a, unlit_a]
    }
}

fn push_merged_local(list: &mut Vec<[f32; 4]>, rect: [f32; 4]) {
    if let Some(last) = list.last_mut()
        && (last[1] - rect[1]).abs() < 2.0
        && (last[3] - rect[3]).abs() < 2.0
        && rect[0] <= last[2] + 4.0
        && rect[2] >= last[0] - 4.0
    {
        last[0] = last[0].min(rect[0]);
        last[2] = last[2].max(rect[2]);
        return;
    }
    list.push(rect);
}

fn defocus_signature(
    vw: f32,
    vh: f32,
    layout_rebuilds: u64,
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
    mix(layout_rebuilds);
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
        mix((r.bg_expand * 512.0).round() as i32 as u32 as u64);
        mix(u64::from(r.is_active));
    }
    h
}

fn smoothstep01(x: f32) -> f32 {
    let t = x.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn scale_and_translate_about(
    scale: f32,
    pivot_x: f32,
    pivot_y: f32,
    dx: f32,
    dy: f32,
) -> Matrix3x2 {
    Matrix3x2 {
        M11: scale,
        M12: 0.0,
        M21: 0.0,
        M22: scale,
        M31: pivot_x * (1.0 - scale) + dx,
        M32: pivot_y * (1.0 - scale) + dy,
    }
}

fn mul_matrix(a: Matrix3x2, b: Matrix3x2) -> Matrix3x2 {
    Matrix3x2 {
        M11: a.M11 * b.M11 + a.M12 * b.M21,
        M12: a.M11 * b.M12 + a.M12 * b.M22,
        M21: a.M21 * b.M11 + a.M22 * b.M21,
        M22: a.M21 * b.M12 + a.M22 * b.M22,
        M31: a.M31 * b.M11 + a.M32 * b.M21 + b.M31,
        M32: a.M31 * b.M12 + a.M32 * b.M22 + b.M32,
    }
}

fn mat_row0(m: Matrix3x2) -> [f32; 4] {
    [m.M11, m.M21, m.M31, 0.0]
}

fn mat_row1(m: Matrix3x2) -> [f32; 4] {
    [m.M12, m.M22, m.M32, 0.0]
}
