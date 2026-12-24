use std::{
    slice,
    sync::{Arc, OnceLock},
};

use anyhow::{Context, Result};
use gpui_util::ResultExt;
use windows::{
    Win32::{
        Foundation::HWND,
        Graphics::{
            Direct3D::*,
            Direct3D11::*,
            DirectComposition::*,
            DirectWrite::*,
            Dxgi::{Common::*, *},
        },
    },
    core::{HSTRING, Interface},
};

use crate::directx_renderer::shader_resources::{RawShaderBytes, ShaderModule, ShaderTarget};
use crate::*;
use gpui::*;

pub(crate) const DISABLE_DIRECT_COMPOSITION: &str = "GPUI_DISABLE_DIRECT_COMPOSITION";
const RENDER_TARGET_FORMAT: DXGI_FORMAT = DXGI_FORMAT_B8G8R8A8_UNORM;
const HDR_RENDER_TARGET_FORMAT: DXGI_FORMAT = DXGI_FORMAT_R16G16B16A16_FLOAT;
// This configuration is used for MSAA rendering on paths only, and it's guaranteed to be supported by DirectX 11.
const PATH_MULTISAMPLE_COUNT: u32 = 4;
const MAX_INSTANCE_BUFFER_SIZE: usize = 256 * 1024 * 1024;

pub(crate) struct FontInfo {
    pub gamma_ratios: [f32; 4],
    pub grayscale_enhanced_contrast: f32,
    pub subpixel_enhanced_contrast: f32,
    pub is_bgr: bool,
}

pub(crate) struct DirectXRenderer {
    hwnd: HWND,
    atlas: Arc<DirectXAtlas>,
    devices: Option<DirectXRendererDevices>,
    resources: Option<DirectXResources>,
    globals: DirectXGlobalElements,
    pipelines: DirectXRenderPipelines,
    direct_composition: Option<DirectComposition>,
    font_info: &'static FontInfo,

    width: u32,
    height: u32,

    /// Application-uploaded textures composited as [`PaintSurface`]s.
    ///
    /// Lives here rather than in the window so that the device-lost path can
    /// drop every texture it owns together with the rest of the GPU state.
    surfaces: SurfaceTextureRegistry,

    /// Whether we want to skip drwaing due to device lost events.
    ///
    /// In that case we want to discard the first frame that we draw as we got reset in the middle of a frame
    /// meaning we lost all the allocated gpu textures and scene resources.
    skip_draws: bool,

    /// Cached offscreen textures for blurred shadow batches.
    shadow_cache: ShadowCache,

    // Optional scRGB 16-bit floating-point HDR presentation state (opt-in per window).
    hdr_enabled: bool,
    hdr_sdr_white_scale: f32,
    hdr_peak_boost: f32,
    hdr_blit: Option<HdrBlitPipeline>,
}

/// Direct3D objects
#[derive(Clone)]
pub(crate) struct DirectXRendererDevices {
    pub(crate) adapter: IDXGIAdapter1,
    pub(crate) dxgi_factory: IDXGIFactory6,
    pub(crate) device: ID3D11Device,
    pub(crate) device_context: ID3D11DeviceContext,
    dxgi_device: Option<IDXGIDevice>,
    annotation: Option<ID3DUserDefinedAnnotation>,
}

struct PathIntermediateResources {
    texture: ID3D11Texture2D,
    srv: Option<ID3D11ShaderResourceView>,
    msaa_texture: ID3D11Texture2D,
    msaa_view: Option<ID3D11RenderTargetView>,
}

struct HdrBlitPipeline {
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    cb: ID3D11Buffer,
    sampler: ID3D11SamplerState,
}

struct DirectXResources {
    // Direct3D rendering objects
    swap_chain: IDXGISwapChain1,
    hdr_active: bool,
    render_target: Option<ID3D11Texture2D>,
    render_target_view: Option<ID3D11RenderTargetView>,
    // When `hdr_active` is true, GPUI renders into `render_target` (RGBA16F sRGB-encoded)
    // and `present()` converts it via `hdr_scene_srv` -> `hdr_backbuffer_rtv` (scRGB linear).
    hdr_scene_srv: Option<ID3D11ShaderResourceView>,
    hdr_backbuffer_rtv: Option<ID3D11RenderTargetView>,

    // Lazily allocated on first path draw so path-free windows (e.g. desktop lyrics)
    // avoid holding 20 bytes/px (1x + 4x MSAA) of unused VRAM.
    path_intermediate: Option<PathIntermediateResources>,

    // Cached viewport
    viewport: D3D11_VIEWPORT,
}

struct DirectXRenderPipelines {
    shadow_pipeline: PipelineState<Shadow>,
    quad_pipeline: PipelineState<Quad>,
    path_rasterization_pipeline: PipelineState<PathRasterizationSprite>,
    path_sprite_pipeline: PipelineState<PathSprite>,
    underline_pipeline: PipelineState<Underline>,
    mono_sprites: PipelineState<MonochromeSprite>,
    subpixel_sprites: PipelineState<SubpixelSprite>,
    poly_sprites: PipelineState<PolychromeSprite>,
    surface_pipeline: PipelineState<SurfaceInstance>,
}

struct DirectXGlobalElements {
    global_params_buffer: Option<ID3D11Buffer>,
    batch_params_buffer: Option<ID3D11Buffer>,
    sampler: Option<ID3D11SamplerState>,
    // Created once. A paint hook replaces the context's rasterizer state, and
    // D3D11 has no state blocks, so the frame pass restores this after it.
    rasterizer_state: Option<ID3D11RasterizerState>,
}

struct Annotation<'a>(&'a ID3DUserDefinedAnnotation);

impl<'a> Annotation<'a> {
    fn new(annotation: &'a ID3DUserDefinedAnnotation, label: HSTRING) -> Self {
        unsafe { annotation.BeginEvent(&label) };
        Self(annotation)
    }
}

impl Drop for Annotation<'_> {
    fn drop(&mut self) {
        unsafe { self.0.EndEvent() };
    }
}

struct DirectComposition {
    comp_device: IDCompositionDevice,
    comp_target: IDCompositionTarget,
    comp_visual: IDCompositionVisual,
}

impl DirectXRendererDevices {
    pub(crate) fn new(
        directx_devices: &DirectXDevices,
        disable_direct_composition: bool,
    ) -> Result<Self> {
        let DirectXDevices {
            adapter,
            dxgi_factory,
            device,
            device_context,
        } = directx_devices;
        let dxgi_device = if disable_direct_composition {
            None
        } else {
            Some(device.cast().context("Creating DXGI device")?)
        };
        let annotation = device_context.cast().ok();

        Ok(Self {
            adapter: adapter.clone(),
            dxgi_factory: dxgi_factory.clone(),
            device: device.clone(),
            device_context: device_context.clone(),
            dxgi_device,
            annotation,
        })
    }
}

impl DirectXRenderer {
    pub(crate) fn new(
        hwnd: HWND,
        directx_devices: &DirectXDevices,
        disable_direct_composition: bool,
    ) -> Result<Self> {
        if disable_direct_composition {
            log::info!("Direct Composition is disabled.");
        }

        let devices = DirectXRendererDevices::new(directx_devices, disable_direct_composition)
            .context("Creating DirectX devices")?;
        let atlas = Arc::new(DirectXAtlas::new(&devices.device, &devices.device_context));

        let resources =
            DirectXResources::new(&devices, 1, 1, hwnd, disable_direct_composition, false)
                .context("Creating DirectX resources")?;
        let globals = DirectXGlobalElements::new(&devices.device)
            .context("Creating DirectX global elements")?;
        let pipelines = DirectXRenderPipelines::new(&devices.device)
            .context("Creating DirectX render pipelines")?;

        let direct_composition = if disable_direct_composition {
            None
        } else {
            let composition = DirectComposition::new(devices.dxgi_device.as_ref().unwrap(), hwnd)
                .context("Creating DirectComposition")?;
            composition
                .set_swap_chain(&resources.swap_chain)
                .context("Setting swap chain for DirectComposition")?;
            Some(composition)
        };

        Ok(DirectXRenderer {
            hwnd,
            atlas,
            devices: Some(devices),
            resources: Some(resources),
            globals,
            pipelines,
            direct_composition,
            font_info: Self::get_font_info(),
            width: 1,
            height: 1,
            surfaces: SurfaceTextureRegistry::new(),
            shadow_cache: ShadowCache::new(),
            skip_draws: false,
            hdr_enabled: false,
            hdr_sdr_white_scale: 2.5,
            hdr_peak_boost: 1.35,
            hdr_blit: None,
        })
    }

    pub(crate) fn set_hdr_output(
        &mut self,
        enabled: bool,
        sdr_white_nits: f32,
        peak_boost: f32,
    ) -> Result<bool> {
        self.hdr_sdr_white_scale = (sdr_white_nits / 80.0).clamp(1.0, 12.0);
        self.hdr_peak_boost = peak_boost.clamp(1.0, 2.0);
        if enabled == self.hdr_enabled {
            return Ok(self.hdr_enabled);
        }
        let disable_dc = self.direct_composition.is_none();
        let Some(devices) = self.devices.as_ref() else {
            self.hdr_enabled = enabled;
            return Ok(self.hdr_enabled);
        };
        unsafe {
            devices.device_context.OMSetRenderTargets(None, None);
        }
        // Drop old swap chain before creating the replacement with the new DXGI format.
        self.resources.take();
        let new_res = match DirectXResources::new(
            devices,
            self.width.max(1),
            self.height.max(1),
            self.hwnd,
            disable_dc,
            enabled,
        ) {
            Ok(res) => {
                self.hdr_enabled = res.hdr_active;
                res
            }
            Err(err) => {
                log::warn!("HDR swap chain creation failed, falling back to SDR: {err:#}");
                self.hdr_enabled = false;
                DirectXResources::new(
                    devices,
                    self.width.max(1),
                    self.height.max(1),
                    self.hwnd,
                    disable_dc,
                    false,
                )
                .context("Recreating fallback SDR swap chain")?
            }
        };
        if let Some(comp) = self.direct_composition.as_ref() {
            comp.set_swap_chain(&new_res.swap_chain)
                .context("Rebinding swap chain to DirectComposition")?;
        }
        unsafe {
            devices
                .device_context
                .OMSetRenderTargets(Some(slice::from_ref(&new_res.render_target_view)), None);
        }
        self.resources = Some(new_res);
        Ok(self.hdr_enabled)
    }

    pub(crate) fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
        self.atlas.clone()
    }

    pub(crate) fn is_direct_composition_disabled(&self) -> bool {
        self.direct_composition.is_none()
    }

    fn current_global_params(&self, width: f32, height: f32) -> GlobalParams {
        GlobalParams {
            gamma_ratios: self.font_info.gamma_ratios,
            viewport_size: [width, height],
            grayscale_enhanced_contrast: self.font_info.grayscale_enhanced_contrast,
            subpixel_enhanced_contrast: self.font_info.subpixel_enhanced_contrast,
            is_bgr: self.font_info.is_bgr as u32,
            _pad: [0; 3],
        }
    }

    fn pre_draw(&self, clear_color: &[f32; 4]) -> Result<()> {
        let resources = self.resources.as_ref().expect("resources missing");
        let device_context = &self
            .devices
            .as_ref()
            .expect("devices missing")
            .device_context;
        update_buffer(
            device_context,
            self.globals.global_params_buffer.as_ref().unwrap(),
            &[self.current_global_params(resources.viewport.Width, resources.viewport.Height)],
        )?;
        unsafe {
            device_context.ClearRenderTargetView(
                resources
                    .render_target_view
                    .as_ref()
                    .context("missing render target view")?,
                clear_color,
            );
            device_context
                .OMSetRenderTargets(Some(slice::from_ref(&resources.render_target_view)), None);
            device_context.RSSetViewports(Some(slice::from_ref(&resources.viewport)));
            device_context
                .VSSetConstantBuffers(0, Some(slice::from_ref(&self.globals.global_params_buffer)));
            device_context
                .VSSetConstantBuffers(1, Some(slice::from_ref(&self.globals.batch_params_buffer)));
            device_context
                .PSSetConstantBuffers(0, Some(slice::from_ref(&self.globals.global_params_buffer)));
        }
        Ok(())
    }

    #[inline]
    fn present(&mut self) -> Result<()> {
        if self.resources.as_ref().is_some_and(|r| r.hdr_active) {
            self.blit_hdr_to_backbuffer()?;
        }
        let result = unsafe {
            self.resources
                .as_ref()
                .expect("resources missing")
                .swap_chain
                .Present(0, DXGI_PRESENT(0))
        };
        result.ok().context("Presenting swap chain failed")
    }

    fn blit_hdr_to_backbuffer(&mut self) -> Result<()> {
        let devices = self.devices.as_ref().context("devices missing")?;
        if self.hdr_blit.is_none() {
            self.hdr_blit = Some(create_hdr_blit_pipeline(&devices.device)?);
        }
        let blit = self.hdr_blit.as_ref().unwrap();
        let resources = self.resources.as_ref().context("resources missing")?;
        let (Some(src_srv), Some(dst_rtv)) = (
            resources.hdr_scene_srv.as_ref(),
            resources.hdr_backbuffer_rtv.as_ref(),
        ) else {
            return Ok(());
        };
        let params: [f32; 4] = [self.hdr_sdr_white_scale, self.hdr_peak_boost, 0.0, 0.0];
        update_buffer(&devices.device_context, &blit.cb, &params)?;
        let ctx = &devices.device_context;
        unsafe {
            ctx.OMSetRenderTargets(Some(&[Some(dst_rtv.clone())]), None);
            ctx.OMSetBlendState(None, None, u32::MAX);
            ctx.RSSetViewports(Some(slice::from_ref(&resources.viewport)));
            ctx.RSSetState(self.globals.rasterizer_state.as_ref());
            ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
            ctx.IASetInputLayout(None);
            ctx.VSSetShader(&blit.vs, None);
            ctx.PSSetShader(&blit.ps, None);
            ctx.PSSetConstantBuffers(0, Some(&[Some(blit.cb.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(blit.sampler.clone())]));
            ctx.PSSetShaderResources(0, Some(&[Some(src_srv.clone())]));
            ctx.Draw(3, 0);
            ctx.PSSetShaderResources(0, Some(&[None]));
            ctx.OMSetRenderTargets(Some(slice::from_ref(&resources.render_target_view)), None);
        }
        Ok(())
    }

    pub(crate) fn handle_device_lost(&mut self, directx_devices: &DirectXDevices) -> Result<()> {
        try_to_recover_from_device_lost(|| {
            self.handle_device_lost_impl(directx_devices)
                .context("DirectXRenderer handling device lost")
        })
    }

    fn handle_device_lost_impl(&mut self, directx_devices: &DirectXDevices) -> Result<()> {
        let disable_direct_composition = self.direct_composition.is_none();

        unsafe {
            #[cfg(debug_assertions)]
            if let Some(devices) = &self.devices {
                report_live_objects(&devices.device)
                    .context("Failed to report live objects after device lost")
                    .log_err();
            }

            self.resources.take();
            if let Some(devices) = &self.devices {
                devices.device_context.OMSetRenderTargets(None, None);
                devices.device_context.ClearState();
                devices.device_context.Flush();
                #[cfg(debug_assertions)]
                report_live_objects(&devices.device)
                    .context("Failed to report live objects after device lost")
                    .log_err();
            }

            self.direct_composition.take();
            // Every uploaded texture lived on the lost device.
            self.surfaces.clear();
            self.shadow_cache.clear();
            self.devices.take();
        }

        let devices = DirectXRendererDevices::new(directx_devices, disable_direct_composition)
            .context("Recreating DirectX devices")?;
        let resources = DirectXResources::new(
            &devices,
            self.width,
            self.height,
            self.hwnd,
            disable_direct_composition,
            self.hdr_enabled,
        )
        .context("Creating DirectX resources")?;
        self.hdr_blit = None;
        let globals = DirectXGlobalElements::new(&devices.device)
            .context("Creating DirectXGlobalElements")?;
        let pipelines = DirectXRenderPipelines::new(&devices.device)
            .context("Creating DirectXRenderPipelines")?;

        let direct_composition = if disable_direct_composition {
            None
        } else {
            let composition =
                DirectComposition::new(devices.dxgi_device.as_ref().unwrap(), self.hwnd)?;
            composition.set_swap_chain(&resources.swap_chain)?;
            Some(composition)
        };

        self.atlas
            .handle_device_lost(&devices.device, &devices.device_context);

        unsafe {
            devices
                .device_context
                .OMSetRenderTargets(Some(slice::from_ref(&resources.render_target_view)), None);
        }
        self.devices = Some(devices);
        self.resources = Some(resources);
        self.globals = globals;
        self.pipelines = pipelines;
        self.direct_composition = direct_composition;
        self.skip_draws = true;
        Ok(())
    }

    pub(crate) fn draw(
        &mut self,
        scene: &Scene,
        background_appearance: WindowBackgroundAppearance,
    ) -> Result<()> {
        if self.skip_draws {
            // skip drawing this frame, we just recovered from a device lost event
            // and so likely do not have the textures anymore that are required for drawing
            return Ok(());
        }
        self.render(scene, background_appearance)?;
        self.present()
    }

    /// Clear the render target for `background_appearance` and encode every
    /// primitive batch of `scene` into it, without presenting. Shared by
    /// [`draw`](Self::draw) (which then presents) and
    /// [`render_to_image`](Self::render_to_image) (which reads the target back
    /// instead), so the two cannot drift.
    fn render(
        &mut self,
        scene: &Scene,
        background_appearance: WindowBackgroundAppearance,
    ) -> Result<()> {
        self.pre_draw(&match background_appearance {
            WindowBackgroundAppearance::Opaque => [1.0f32; 4],
            _ => [0.0f32; 4],
        })?;
        self.upload_scene_buffers(scene)?;

        let annotation = self
            .devices
            .as_ref()
            .and_then(|devices| devices.annotation.clone())
            .filter(|annotation| unsafe { annotation.GetStatus().as_bool() });
        for batch in scene.batches() {
            let _annotation = annotation
                .as_ref()
                .map(|annotation| Annotation::new(annotation, HSTRING::from(batch.label())));
            match batch {
                PrimitiveBatch::Shadows(range) => {
                    let (start, len) = (range.start, range.len());
                    self.draw_shadows_cached(&scene.shadows[range], start, len)
                }
                PrimitiveBatch::Quads(range) => self.draw_quads(range.start, range.len()),
                PrimitiveBatch::Paths(range) => {
                    let paths = &scene.paths[range];
                    self.draw_paths_to_intermediate(paths)?;
                    self.draw_paths_from_intermediate(paths)
                }
                PrimitiveBatch::Underlines(range) => self.draw_underlines(range.start, range.len()),
                PrimitiveBatch::MonochromeSprites { texture_id, range } => {
                    self.draw_monochrome_sprites(texture_id, range.start, range.len())
                }
                PrimitiveBatch::SubpixelSprites { texture_id, range } => {
                    self.draw_subpixel_sprites(texture_id, range.start, range.len())
                }
                PrimitiveBatch::PolychromeSprites { texture_id, range } => {
                    self.draw_polychrome_sprites(texture_id, range.start, range.len())
                }
                PrimitiveBatch::Surfaces(range) => self.draw_surfaces(&scene.surfaces[range]),
            }
            .with_context(|| {
                format!(
                    "scene too large:\
                    {} paths, {} shadows, {} quads, {} underlines, {} mono, {} subpixel, {} poly, {} surfaces",
                    scene.paths.len(),
                    scene.shadows.len(),
                    scene.quads.len(),
                    scene.underlines.len(),
                    scene.monochrome_sprites.len(),
                    scene.subpixel_sprites.len(),
                    scene.polychrome_sprites.len(),
                    scene.surfaces.len(),
                )
            })?;
        }
        Ok(())
    }

    /// Render `scene` to an offscreen CPU image **without presenting** so
    /// the window need never be shown or visible (the macOS headless path
    /// goes through MetalRenderer; this is the Windows analogue). Draws into
    /// the existing render target, copies it into a `D3D11_USAGE_STAGING`
    /// texture, maps it, and converts BGRA to RGBA.
    #[cfg(feature = "test-support")]
    pub(crate) fn render_to_image(
        &mut self,
        scene: &Scene,
        background_appearance: WindowBackgroundAppearance,
    ) -> Result<image::RgbaImage> {
        // A pending device-lost recovery (`skip_draws`) leaves the atlas holding
        // tile references from the previous device; drawing before the forced
        // re-render rebuilds them panics in `DirectXAtlasTextures::texture`.
        anyhow::ensure!(
            !self.skip_draws,
            "render_to_image unavailable while recovering from a lost device"
        );
        self.render(scene, background_appearance)?;

        let devices = self.devices.as_ref().context("devices missing")?;
        let device = &devices.device;
        let context = &devices.device_context;
        let resources = self.resources.as_ref().context("resources missing")?;
        let render_target = resources
            .render_target
            .as_ref()
            .context("render target missing")?;

        // A CPU-readable copy of the render target.
        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { render_target.GetDesc(&mut desc) };
        let width = desc.Width;
        let height = desc.Height;
        let staging_desc = D3D11_TEXTURE2D_DESC {
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
            MipLevels: 1,
            ArraySize: 1,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            ..desc
        };
        let mut staging: Option<ID3D11Texture2D> = None;
        unsafe { device.CreateTexture2D(&staging_desc, None, Some(&mut staging))? };
        let staging = staging.context("creating staging texture")?;
        unsafe { context.CopyResource(&staging, render_target) };

        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe { context.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))? };
        let row_bytes = (width as usize) * 4;
        let mut pixels = vec![0u8; row_bytes * height as usize];
        // SAFETY: `Map` succeeded, so `pData` points at `RowPitch * height`
        // readable bytes for as long as the mapping is held, and `RowPitch >=
        // row_bytes` (it only ever adds trailing padding). `pixels` is sized
        // `row_bytes * height`, so every copy stays in bounds on both sides,
        // and the regions cannot overlap (`pixels` is a fresh allocation).
        unsafe {
            let src = mapped.pData as *const u8;
            for row in 0..height as usize {
                let s = src.add(row * mapped.RowPitch as usize);
                let d = pixels.as_mut_ptr().add(row * row_bytes);
                std::ptr::copy_nonoverlapping(s, d, row_bytes);
            }
            context.Unmap(&staging, 0);
        }
        // The render target is BGRA; image::RgbaImage expects RGBA.
        for px in pixels.chunks_exact_mut(4) {
            px.swap(0, 2);
        }
        image::RgbaImage::from_raw(width, height, pixels)
            .context("Failed to build RgbaImage from staging readback")
    }

    pub(crate) fn resize(&mut self, new_size: Size<DevicePixels>) -> Result<()> {
        let width = new_size.width.0.max(1) as u32;
        let height = new_size.height.0.max(1) as u32;
        if self.width == width && self.height == height {
            return Ok(());
        }
        self.width = width;
        self.height = height;

        // Clear the render target before resizing
        let devices = self.devices.as_ref().context("devices missing")?;
        unsafe { devices.device_context.OMSetRenderTargets(None, None) };
        let resources = self.resources.as_mut().context("resources missing")?;
        resources.render_target.take();
        resources.render_target_view.take();
        resources.hdr_scene_srv.take();
        resources.hdr_backbuffer_rtv.take();
        let sc_format = if resources.hdr_active {
            HDR_RENDER_TARGET_FORMAT
        } else {
            RENDER_TARGET_FORMAT
        };

        // Resizing the swap chain requires a call to the underlying DXGI adapter, which can return the device removed error.
        // The app might have moved to a monitor that's attached to a different graphics device.
        // When a graphics device is removed or reset, the desktop resolution often changes, resulting in a window size change.
        // But here we just return the error, because we are handling device lost scenarios elsewhere.
        unsafe {
            resources
                .swap_chain
                .ResizeBuffers(
                    BUFFER_COUNT as u32,
                    width,
                    height,
                    sc_format,
                    DXGI_SWAP_CHAIN_FLAG(0),
                )
                .context("Failed to resize swap chain")?;
        }

        resources.recreate_resources(devices, width, height)?;

        unsafe {
            devices
                .device_context
                .OMSetRenderTargets(Some(slice::from_ref(&resources.render_target_view)), None);
        }

        Ok(())
    }

    fn upload_scene_buffers(&mut self, scene: &Scene) -> Result<()> {
        let devices = self.devices.as_ref().context("devices missing")?;

        if !scene.shadows.is_empty() {
            self.pipelines.shadow_pipeline.update_buffer(
                &devices.device,
                &devices.device_context,
                &scene.shadows,
            )?;
        }

        if !scene.quads.is_empty() {
            self.pipelines.quad_pipeline.update_buffer(
                &devices.device,
                &devices.device_context,
                &scene.quads,
            )?;
        }

        if !scene.underlines.is_empty() {
            self.pipelines.underline_pipeline.update_buffer(
                &devices.device,
                &devices.device_context,
                &scene.underlines,
            )?;
        }

        if !scene.monochrome_sprites.is_empty() {
            self.pipelines.mono_sprites.update_buffer(
                &devices.device,
                &devices.device_context,
                &scene.monochrome_sprites,
            )?;
        }

        if !scene.subpixel_sprites.is_empty() {
            self.pipelines.subpixel_sprites.update_buffer(
                &devices.device,
                &devices.device_context,
                &scene.subpixel_sprites,
            )?;
        }

        if !scene.polychrome_sprites.is_empty() {
            self.pipelines.poly_sprites.update_buffer(
                &devices.device,
                &devices.device_context,
                &scene.polychrome_sprites,
            )?;
        }

        Ok(())
    }

    fn draw_shadows(&mut self, start: usize, len: usize) -> Result<()> {
        if len == 0 {
            return Ok(());
        }
        let devices = self.devices.as_ref().context("devices missing")?;
        self.pipelines.shadow_pipeline.draw_range(
            &devices.device_context,
            self.globals
                .batch_params_buffer
                .as_ref()
                .context("batch params buffer missing")?,
            start as u32,
            len as u32,
        )
    }

    fn draw_shadows_cached(
        &mut self,
        shadows: &[Shadow],
        start: usize,
        len: usize,
    ) -> Result<()> {
        if len == 0 {
            return Ok(());
        }
        let (vp_w, vp_h, format) = {
            let resources = self.resources.as_ref().context("resources missing")?;
            let format = if resources.hdr_active {
                HDR_RENDER_TARGET_FORMAT
            } else {
                RENDER_TARGET_FORMAT
            };
            (resources.viewport.Width, resources.viewport.Height, format)
        };
        let Some(plan) = build_shadow_cache_plan(shadows, vp_w, vp_h, format) else {
            return self.draw_shadows(start, len);
        };
        let main_global_params = self.current_global_params(vp_w, vp_h);
        let devices = self.devices.as_ref().context("devices missing")?;
        let resources = self.resources.as_ref().context("resources missing")?;
        let ctx = &devices.device_context;
        let batch_params = self
            .globals
            .batch_params_buffer
            .as_ref()
            .context("batch params buffer missing")?;
        let global_params = self
            .globals
            .global_params_buffer
            .as_ref()
            .context("global params buffer missing")?;

        let srv = if let Some(pos) = self
            .shadow_cache
            .entries
            .iter()
            .position(|entry| entry.key == plan.key)
        {
            let entry = self.shadow_cache.entries.remove(pos);
            let srv = entry.srv.clone();
            self.shadow_cache.entries.push(entry);
            srv
        } else {
            // Reuse an evicted texture when dimensions/format match.
            let reuse = if self.shadow_cache.entries.len() >= MAX_SHADOW_CACHE_ENTRIES {
                let evicted = self.shadow_cache.entries.remove(0);
                (evicted.key.width == plan.width
                    && evicted.key.height == plan.height
                    && evicted.key.format == plan.format)
                    .then_some((evicted.tex, evicted.rtv, evicted.srv))
            } else {
                None
            };
            let (tex, rtv, srv) = if let Some(existing) = reuse {
                existing
            } else {
                create_shadow_cache_target(&devices.device, plan.width, plan.height, format)?
            };
            let buf_srv = self.shadow_cache.upload_shadows(&devices.device, ctx, &plan.shifted)?;
            let offscreen_vp = D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: plan.width as f32,
                Height: plan.height as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            };
            let cache_global_params =
                GlobalParams {
                    gamma_ratios: main_global_params.gamma_ratios,
                    viewport_size: [plan.width as f32, plan.height as f32],
                    grayscale_enhanced_contrast: main_global_params.grayscale_enhanced_contrast,
                    subpixel_enhanced_contrast: main_global_params.subpixel_enhanced_contrast,
                    is_bgr: main_global_params.is_bgr,
                    _pad: [0; 3],
                };
            unsafe {
                ctx.ClearRenderTargetView(&rtv, &[0.0; 4]);
                ctx.OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
                ctx.RSSetViewports(Some(slice::from_ref(&offscreen_vp)));
            }
            update_buffer(ctx, global_params, &[cache_global_params])?;
            update_batch_start(ctx, batch_params, 0)?;
            set_pipeline_state(
                ctx,
                &[Some(buf_srv)],
                D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP,
                &self.pipelines.shadow_pipeline.vertex,
                &self.pipelines.shadow_pipeline.fragment,
                &self.pipelines.shadow_pipeline.blend_state,
            );
            unsafe {
                ctx.DrawInstanced(4, plan.shifted.len() as u32, 0, 0);
                // Restore main render target, viewport, and global params.
                ctx.OMSetRenderTargets(Some(slice::from_ref(&resources.render_target_view)), None);
                ctx.RSSetViewports(Some(slice::from_ref(&resources.viewport)));
            }
            update_buffer(ctx, global_params, &[main_global_params])?;
            let out_srv = srv.clone();
            self.shadow_cache.entries.push(ShadowCacheEntry {
                key: plan.key,
                tex,
                rtv,
                srv,
            });
            out_srv
        };

        let instance = SurfaceInstance {
            order: 0,
            corner_radius: 0.0,
            bounds: Bounds {
                origin: point(ScaledPixels(plan.ox as f32), ScaledPixels(plan.oy as f32)),
                size: size(ScaledPixels(plan.width as f32), ScaledPixels(plan.height as f32)),
            },
            content_mask: ContentMask {
                bounds: Bounds {
                    origin: point(ScaledPixels(0.0), ScaledPixels(0.0)),
                    size: size(ScaledPixels(vp_w), ScaledPixels(vp_h)),
                },
            },
            opacity: 1.0,
            _pad: 0.0,
        };
        self.pipelines
            .surface_pipeline
            .update_buffer(&devices.device, ctx, slice::from_ref(&instance))?;
        update_batch_start(ctx, batch_params, 0)?;
        // Cached shadow texture holds premultiplied RGBA from shadow_pipeline's blend state.
        set_pipeline_state(
            ctx,
            slice::from_ref(&self.pipelines.surface_pipeline.view),
            D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP,
            &self.pipelines.surface_pipeline.vertex,
            &self.pipelines.surface_pipeline.fragment,
            &self.pipelines.path_sprite_pipeline.blend_state,
        );
        unsafe {
            let srvs = [Some(srv)];
            let samplers = slice::from_ref(&self.globals.sampler);
            ctx.PSSetSamplers(0, Some(samplers));
            ctx.VSSetShaderResources(0, Some(&srvs));
            ctx.PSSetShaderResources(0, Some(&srvs));
            ctx.DrawInstanced(4, 1, 0, 0);
            ctx.PSSetShaderResources(0, Some(&[None]));
        }
        Ok(())
    }

    fn draw_quads(&mut self, start: usize, len: usize) -> Result<()> {
        if len == 0 {
            return Ok(());
        }
        let devices = self.devices.as_ref().context("devices missing")?;
        self.pipelines.quad_pipeline.draw_range(
            &devices.device_context,
            self.globals
                .batch_params_buffer
                .as_ref()
                .context("batch params buffer missing")?,
            start as u32,
            len as u32,
        )
    }

    fn draw_paths_to_intermediate(&mut self, paths: &[Path<ScaledPixels>]) -> Result<()> {
        if paths.is_empty() {
            return Ok(());
        }

        let devices = self.devices.as_ref().context("devices missing")?;
        let resources = self.resources.as_mut().context("resources missing")?;
        let path_intermediate =
            resources.ensure_path_intermediate(&devices.device, self.width, self.height)?;
        // Clear intermediate MSAA texture
        unsafe {
            devices.device_context.ClearRenderTargetView(
                path_intermediate.msaa_view.as_ref().unwrap(),
                &[0.0; 4],
            );
            // Set intermediate MSAA texture as render target
            devices.device_context.OMSetRenderTargets(
                Some(slice::from_ref(&path_intermediate.msaa_view)),
                None,
            );
        }

        // Collect all vertices and sprites for a single draw call
        let mut vertices = Vec::new();

        for path in paths {
            vertices.extend(path.vertices.iter().map(|v| PathRasterizationSprite {
                xy_position: v.xy_position,
                st_position: v.st_position,
                color: path.color,
                bounds: path.clipped_bounds(),
            }));
        }

        self.pipelines.path_rasterization_pipeline.update_buffer(
            &devices.device,
            &devices.device_context,
            &vertices,
        )?;

        self.pipelines.path_rasterization_pipeline.draw(
            &devices.device_context,
            D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST,
            vertices.len() as u32,
            1,
        )?;

        // Resolve MSAA to non-MSAA intermediate texture
        unsafe {
            devices.device_context.ResolveSubresource(
                &path_intermediate.texture,
                0,
                &path_intermediate.msaa_texture,
                0,
                RENDER_TARGET_FORMAT,
            );
            // Restore main render target
            devices
                .device_context
                .OMSetRenderTargets(Some(slice::from_ref(&resources.render_target_view)), None);
        }

        Ok(())
    }

    fn draw_paths_from_intermediate(&mut self, paths: &[Path<ScaledPixels>]) -> Result<()> {
        let Some(first_path) = paths.first() else {
            return Ok(());
        };

        // When copying paths from the intermediate texture to the drawable,
        // each pixel must only be copied once, in case of transparent paths.
        //
        // If all paths have the same draw order, then their bounds are all
        // disjoint, so we can copy each path's bounds individually. If this
        // batch combines different draw orders, we perform a single copy
        // for a minimal spanning rect.
        let sprites = if paths.last().unwrap().order == first_path.order {
            paths
                .iter()
                .map(|path| PathSprite {
                    bounds: path.clipped_bounds(),
                })
                .collect::<Vec<_>>()
        } else {
            let mut bounds = first_path.clipped_bounds();
            for path in paths.iter().skip(1) {
                bounds = bounds.union(&path.clipped_bounds());
            }
            vec![PathSprite { bounds }]
        };

        let devices = self.devices.as_ref().context("devices missing")?;
        let resources = self.resources.as_ref().context("resources missing")?;
        let path_intermediate = resources
            .path_intermediate
            .as_ref()
            .context("path intermediate missing")?;
        self.pipelines.path_sprite_pipeline.update_buffer(
            &devices.device,
            &devices.device_context,
            &sprites,
        )?;

        // Draw the sprites with the path texture
        self.pipelines.path_sprite_pipeline.draw_with_texture(
            &devices.device_context,
            slice::from_ref(&path_intermediate.srv),
            slice::from_ref(&self.globals.sampler),
            sprites.len() as u32,
        )
    }

    fn draw_underlines(&mut self, start: usize, len: usize) -> Result<()> {
        if len == 0 {
            return Ok(());
        }
        let devices = self.devices.as_ref().context("devices missing")?;
        self.pipelines.underline_pipeline.draw_range(
            &devices.device_context,
            self.globals
                .batch_params_buffer
                .as_ref()
                .context("batch params buffer missing")?,
            start as u32,
            len as u32,
        )
    }

    fn draw_monochrome_sprites(
        &mut self,
        texture_id: AtlasTextureId,
        start: usize,
        len: usize,
    ) -> Result<()> {
        if len == 0 {
            return Ok(());
        }
        let devices = self.devices.as_ref().context("devices missing")?;
        let Some(texture_view) = self.atlas.get_texture_view(texture_id) else {
            return Ok(());
        };
        self.pipelines.mono_sprites.draw_range_with_texture(
            &devices.device_context,
            &texture_view,
            self.globals
                .batch_params_buffer
                .as_ref()
                .context("batch params buffer missing")?,
            slice::from_ref(&self.globals.sampler),
            start as u32,
            len as u32,
        )
    }

    fn draw_subpixel_sprites(
        &mut self,
        texture_id: AtlasTextureId,
        start: usize,
        len: usize,
    ) -> Result<()> {
        if len == 0 {
            return Ok(());
        }
        let devices = self.devices.as_ref().context("devices missing")?;
        let Some(texture_view) = self.atlas.get_texture_view(texture_id) else {
            return Ok(());
        };
        self.pipelines.subpixel_sprites.draw_range_with_texture(
            &devices.device_context,
            &texture_view,
            self.globals
                .batch_params_buffer
                .as_ref()
                .context("batch params buffer missing")?,
            slice::from_ref(&self.globals.sampler),
            start as u32,
            len as u32,
        )
    }

    fn draw_polychrome_sprites(
        &mut self,
        texture_id: AtlasTextureId,
        start: usize,
        len: usize,
    ) -> Result<()> {
        if len == 0 {
            return Ok(());
        }
        let devices = self.devices.as_ref().context("devices missing")?;
        let Some(texture_view) = self.atlas.get_texture_view(texture_id) else {
            return Ok(());
        };
        self.pipelines.poly_sprites.draw_range_with_texture(
            &devices.device_context,
            &texture_view,
            self.globals
                .batch_params_buffer
                .as_ref()
                .context("batch params buffer missing")?,
            slice::from_ref(&self.globals.sampler),
            start as u32,
            len as u32,
        )
    }

    fn draw_surfaces(&mut self, surfaces: &[PaintSurface]) -> Result<()> {
        if surfaces.is_empty() {
            return Ok(());
        }

        // One instance per surface, in scene order. Consecutive surfaces that
        // share a texture are drawn as one run with that texture bound: a pixel
        // shader cannot index an array of arbitrary `Texture2D` objects, so the
        // texture identity stays here on the CPU side.
        let instances = surfaces
            .iter()
            .map(|surface| SurfaceInstance {
                order: surface.order,
                corner_radius: surface.corner_radius.0,
                bounds: surface.bounds,
                content_mask: surface.content_mask,
                opacity: surface.opacity,
                _pad: 0.0,
            })
            .collect::<Vec<_>>();

        let devices = self.devices.as_ref().context("devices missing")?;
        self.pipelines.surface_pipeline.update_buffer(
            &devices.device,
            &devices.device_context,
            &instances,
        )?;

        // The back buffer already holds everything drawn beneath these surfaces,
        // so a surface carrying a pre-draw hook can filter the real frame. The
        // hook writes into its own destination texture; nothing is read back.
        let render_target = self
            .resources
            .as_ref()
            .and_then(|resources| resources.render_target.clone());
        let device_context = devices.device_context.clone();

        let mut run_start = 0;
        while run_start < surfaces.len() {
            let id = surfaces[run_start].custom_surface.0;
            let mut run_end = run_start + 1;
            while run_end < surfaces.len() && surfaces[run_end].custom_surface.0 == id {
                run_end += 1;
            }
            for surface in &surfaces[run_start..run_end] {
                let Some(hook) = surface.pre_draw else {
                    continue;
                };
                let (Some(render_target), Some(target)) =
                    (render_target.as_ref(), self.surfaces.texture(id))
                else {
                    continue;
                };
                let snapshot = surface
                    .scene_snapshot
                    .and_then(|handle| self.surfaces.texture(handle.0));
                let mut context = HookContext {
                    render_target: render_target.as_raw(),
                    target: target.as_raw(),
                    x: surface.bounds.origin.x.0.round() as i32,
                    y: surface.bounds.origin.y.0.round() as i32,
                    width: surface.bounds.size.width.0.round().max(0.0) as u32,
                    height: surface.bounds.size.height.0.round().max(0.0) as u32,
                    snapshot: snapshot
                        .map(|texture| texture.as_raw())
                        .unwrap_or(core::ptr::null_mut()),
                };
                unsafe { (hook.callback)(hook.user_data, &mut context) };
                // The hook left its own targets, shaders, samplers, viewport,
                // rasterizer state and — critically — its own constant buffer
                // bound at slot b0 of both stages. A D3D11 context has no state
                // blocks, so every piece the frame pipeline relies on has to be
                // put back explicitly or every later primitive is transformed
                // with the hook's parameter layout.
                unsafe {
                    if let Some(resources) = self.resources.as_ref() {
                        if let Some(view) = resources.render_target_view.as_ref() {
                            device_context
                                .OMSetRenderTargets(Some(&[Some(view.clone())]), None);
                        }
                        device_context.RSSetViewports(Some(&[resources.viewport]));
                    }
                }
                unsafe {
                    device_context.VSSetConstantBuffers(
                        0,
                        Some(slice::from_ref(&self.globals.global_params_buffer)),
                    );
                    device_context.PSSetConstantBuffers(
                        0,
                        Some(slice::from_ref(&self.globals.global_params_buffer)),
                    );
                    device_context.VSSetConstantBuffers(
                        1,
                        Some(slice::from_ref(&self.globals.batch_params_buffer)),
                    );
                }
                if let Some(state) = self.globals.rasterizer_state.as_ref() {
                    unsafe { device_context.RSSetState(Some(state)) };
                }
            }
            let view = self
                .surfaces
                .view(id)
                .with_context(|| format!("surface {id} is not registered"))?
                .clone();
            self.pipelines.surface_pipeline.draw_range_with_texture(
                &devices.device_context,
                slice::from_ref(&view),
                self.globals
                    .batch_params_buffer
                    .as_ref()
                    .context("batch params buffer missing")?,
                slice::from_ref(&self.globals.sampler),
                run_start as u32,
                (run_end - run_start) as u32,
            )?;
            run_start = run_end;
        }
        Ok(())
    }

    pub(crate) fn gpu_specs(&self) -> Result<GpuSpecs> {
        let devices = self.devices.as_ref().context("devices missing")?;
        let desc = unsafe { devices.adapter.GetDesc1() }?;
        let is_software_emulated = (desc.Flags & DXGI_ADAPTER_FLAG_SOFTWARE.0 as u32) != 0;
        let device_name = String::from_utf16_lossy(&desc.Description)
            .trim_matches(char::from(0))
            .to_string();
        let driver_name = match desc.VendorId {
            0x10DE => "NVIDIA Corporation".to_string(),
            0x1002 => "AMD Corporation".to_string(),
            0x8086 => "Intel Corporation".to_string(),
            id => format!("Unknown Vendor (ID: {:#X})", id),
        };
        let driver_version = match desc.VendorId {
            0x10DE => nvidia::get_driver_version(),
            0x1002 => amd::get_driver_version(),
            // For Intel and other vendors, we use the DXGI API to get the driver version.
            _ => dxgi::get_driver_version(&devices.adapter),
        }
        .context("Failed to get gpu driver info")
        .log_err()
        .unwrap_or("Unknown Driver".to_string());
        Ok(GpuSpecs {
            is_software_emulated,
            device_name,
            driver_name,
            driver_info: driver_version,
        })
    }

    pub(crate) fn get_font_info() -> &'static FontInfo {
        static CACHED_FONT_INFO: OnceLock<FontInfo> = OnceLock::new();
        CACHED_FONT_INFO.get_or_init(|| unsafe {
            let factory: IDWriteFactory5 = DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED).unwrap();
            let render_params: IDWriteRenderingParams1 =
                factory.CreateRenderingParams().unwrap().cast().unwrap();
            FontInfo {
                gamma_ratios: gpui::get_gamma_correction_ratios(render_params.GetGamma()),
                grayscale_enhanced_contrast: render_params.GetGrayscaleEnhancedContrast(),
                subpixel_enhanced_contrast: render_params.GetEnhancedContrast(),
                is_bgr: render_params.GetPixelGeometry() == DWRITE_PIXEL_GEOMETRY_BGR,
            }
        })
    }

    pub(crate) fn mark_drawable(&mut self) {
        self.skip_draws = false;
    }

    /// Registers an application-owned RGBA8 texture on this renderer's device.
    pub(crate) fn create_surface_rgba8(
        &mut self,
        width: u32,
        height: u32,
        pixels: &[u8],
    ) -> Result<CustomSurfaceHandle> {
        let devices = self.devices.as_ref().context("devices missing")?;
        let id = self.surfaces.create_rgba8(
            &devices.device,
            &devices.device_context,
            width,
            height,
            pixels,
        )?;
        Ok(CustomSurfaceHandle(id))
    }

    /// Replaces an uploaded surface's pixels without reallocating its texture.
    pub(crate) fn update_surface_rgba8(
        &mut self,
        handle: CustomSurfaceHandle,
        pixels: &[u8],
    ) -> Result<()> {
        let devices = self.devices.as_ref().context("devices missing")?;
        self.surfaces
            .update_rgba8(&devices.device_context, handle.0, pixels)
    }

    /// Releases an uploaded surface. Unknown handles are ignored.
    pub(crate) fn destroy_surface(&mut self, handle: CustomSurfaceHandle) {
        self.surfaces.destroy(handle.0);
    }

    /// Number of uploaded surfaces currently live, for resource accounting.
    pub(crate) fn live_surfaces(&self) -> u64 {
        self.surfaces.live_textures()
    }

    /// Clones the renderer's D3D11 device and immediate context so a custom
    /// pass can produce GPU content on the same device. The context is the
    /// renderer's own immediate context; the caller must stay on the main
    /// thread and never record commands concurrently with rendering.
    pub(crate) fn device_handle(&self) -> Result<(ID3D11Device, ID3D11DeviceContext)> {
        let devices = self.devices.as_ref().context("devices missing")?;
        Ok((devices.device.clone(), devices.device_context.clone()))
    }

    /// Registers an application-owned GPU texture on this renderer's device
    /// for compositing as a [`PaintSurface`], without copying pixels. The
    /// texture identity is verified against the renderer device first; see
    /// [`SurfaceTextureRegistry::register_gpu`].
    pub(crate) fn register_surface_gpu(
        &mut self,
        texture: &ID3D11Texture2D,
    ) -> Result<CustomSurfaceHandle> {
        let devices = self.devices.as_ref().context("devices missing")?;
        let id = self.surfaces.register_gpu(&devices.device, texture)?;
        Ok(CustomSurfaceHandle(id))
    }

    /// Reads the swap chain's own present counters.
    ///
    /// `GetFrameStatistics` reports what the display stack observed, not what
    /// the application requested: `PresentCount` advances per accepted
    /// present and `PresentRefreshCount` per display refresh. A frame-cadence
    /// measurement samples the pair and takes deltas, which names missed
    /// vsyncs without trusting an application-side frame counter.
    ///
    /// DWM may return `DXGI_ERROR_FRAME_STATISTICS_DISJOINT` (or
    /// `DXGI_ERROR_INVALID_CALL` for a composition swap chain that has not
    /// presented yet); both are reported as an error so the caller skips the
    /// sample instead of recording a bogus zero.
    pub(crate) fn present_statistics(&self) -> Result<gpui::PresentStatistics> {
        let resources = self.resources.as_ref().context("resources missing")?;
        let mut stats = DXGI_FRAME_STATISTICS::default();
        unsafe { resources.swap_chain.GetFrameStatistics(&mut stats)? };
        Ok(gpui::PresentStatistics {
            present_count: stats.PresentCount as u64,
            refresh_count: stats.PresentRefreshCount as u64,
            sync_qpc_time: stats.SyncQPCTime,
            sync_gpu_time: stats.SyncGPUTime,
        })
    }
}

impl DirectXResources {
    pub fn new(
        devices: &DirectXRendererDevices,
        width: u32,
        height: u32,
        hwnd: HWND,
        disable_direct_composition: bool,
        hdr: bool,
    ) -> Result<Self> {
        let format = if hdr {
            HDR_RENDER_TARGET_FORMAT
        } else {
            RENDER_TARGET_FORMAT
        };
        let swap_chain = if disable_direct_composition {
            create_swap_chain(&devices.dxgi_factory, &devices.device, hwnd, width, height, format)?
        } else {
            create_swap_chain_for_composition(
                &devices.dxgi_factory,
                &devices.device,
                width,
                height,
                format,
            )?
        };

        let mut hdr_active = false;
        if hdr {
            if let Ok(sc3) = swap_chain.cast::<IDXGISwapChain3>() {
                unsafe {
                    if sc3
                        .SetColorSpace1(DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709)
                        .is_ok()
                    {
                        hdr_active = true;
                    }
                }
            }
            if !hdr_active {
                anyhow::bail!("SwapChain3 SetColorSpace1(scRGB) not supported on this output");
            }
        }

        let (render_target, render_target_view, hdr_scene_srv, hdr_backbuffer_rtv, viewport) =
            create_resources(devices, &swap_chain, width, height, hdr_active)?;
        let default_raster = create_rasterizer_state(&devices.device)?;
        unsafe { devices.device_context.RSSetState(Some(&default_raster)) };

        Ok(Self {
            swap_chain,
            hdr_active,
            render_target: Some(render_target),
            render_target_view,
            hdr_scene_srv,
            hdr_backbuffer_rtv,
            path_intermediate: None,
            viewport,
        })
    }

    fn ensure_path_intermediate(
        &mut self,
        device: &ID3D11Device,
        width: u32,
        height: u32,
    ) -> Result<&PathIntermediateResources> {
        if self.path_intermediate.is_none() {
            let (texture, srv) = create_path_intermediate_texture(device, width, height)?;
            let (msaa_texture, msaa_view) =
                create_path_intermediate_msaa_texture_and_view(device, width, height)?;
            self.path_intermediate = Some(PathIntermediateResources {
                texture,
                srv,
                msaa_texture,
                msaa_view,
            });
        }
        Ok(self.path_intermediate.as_ref().unwrap())
    }

    #[inline]
    fn recreate_resources(
        &mut self,
        devices: &DirectXRendererDevices,
        width: u32,
        height: u32,
    ) -> Result<()> {
        let (render_target, render_target_view, hdr_scene_srv, hdr_backbuffer_rtv, viewport) =
            create_resources(devices, &self.swap_chain, width, height, self.hdr_active)?;
        self.render_target = Some(render_target);
        self.render_target_view = render_target_view;
        self.hdr_scene_srv = hdr_scene_srv;
        self.hdr_backbuffer_rtv = hdr_backbuffer_rtv;
        self.path_intermediate = None;
        self.viewport = viewport;
        Ok(())
    }
}

impl DirectXRenderPipelines {
    pub fn new(device: &ID3D11Device) -> Result<Self> {
        let shadow_pipeline = PipelineState::new(
            device,
            "shadow_pipeline",
            ShaderModule::Shadow,
            4,
            create_blend_state(device)?,
        )?;
        let quad_pipeline = PipelineState::new(
            device,
            "quad_pipeline",
            ShaderModule::Quad,
            64,
            create_blend_state(device)?,
        )?;
        let path_rasterization_pipeline = PipelineState::new(
            device,
            "path_rasterization_pipeline",
            ShaderModule::PathRasterization,
            32,
            create_blend_state_for_path_rasterization(device)?,
        )?;
        let path_sprite_pipeline = PipelineState::new(
            device,
            "path_sprite_pipeline",
            ShaderModule::PathSprite,
            4,
            create_blend_state_for_path_sprite(device)?,
        )?;
        let underline_pipeline = PipelineState::new(
            device,
            "underline_pipeline",
            ShaderModule::Underline,
            4,
            create_blend_state(device)?,
        )?;
        let mono_sprites = PipelineState::new(
            device,
            "monochrome_sprite_pipeline",
            ShaderModule::MonochromeSprite,
            512,
            create_blend_state(device)?,
        )?;
        let subpixel_sprites = PipelineState::new(
            device,
            "subpixel_sprite_pipeline",
            ShaderModule::SubpixelSprite,
            512,
            create_blend_state_for_subpixel_rendering(device)?,
        )?;
        let poly_sprites = PipelineState::new(
            device,
            "polychrome_sprite_pipeline",
            ShaderModule::PolychromeSprite,
            16,
            create_blend_state(device)?,
        )?;
        let surface_pipeline = PipelineState::new(
            device,
            "surface_pipeline",
            ShaderModule::Surface,
            8,
            create_blend_state(device)?,
        )?;

        Ok(Self {
            shadow_pipeline,
            quad_pipeline,
            path_rasterization_pipeline,
            path_sprite_pipeline,
            underline_pipeline,
            mono_sprites,
            subpixel_sprites,
            poly_sprites,
            surface_pipeline,
        })
    }
}

impl DirectComposition {
    pub fn new(dxgi_device: &IDXGIDevice, hwnd: HWND) -> Result<Self> {
        let comp_device = get_comp_device(dxgi_device)?;
        let comp_target = unsafe { comp_device.CreateTargetForHwnd(hwnd, true) }?;
        let comp_visual = unsafe { comp_device.CreateVisual() }?;

        Ok(Self {
            comp_device,
            comp_target,
            comp_visual,
        })
    }

    pub fn set_swap_chain(&self, swap_chain: &IDXGISwapChain1) -> Result<()> {
        unsafe {
            self.comp_visual.SetContent(swap_chain)?;
            self.comp_target.SetRoot(&self.comp_visual)?;
            self.comp_device.Commit()?;
        }
        Ok(())
    }
}

impl DirectXGlobalElements {
    pub fn new(device: &ID3D11Device) -> Result<Self> {
        let global_params_buffer = create_constant_buffer::<GlobalParams>(device)?;
        let batch_params_buffer = create_constant_buffer::<BatchParams>(device)?;

        let sampler = unsafe {
            let desc = D3D11_SAMPLER_DESC {
                Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
                AddressU: D3D11_TEXTURE_ADDRESS_WRAP,
                AddressV: D3D11_TEXTURE_ADDRESS_WRAP,
                AddressW: D3D11_TEXTURE_ADDRESS_WRAP,
                MipLODBias: 0.0,
                MaxAnisotropy: 1,
                ComparisonFunc: D3D11_COMPARISON_ALWAYS,
                BorderColor: [0.0; 4],
                MinLOD: 0.0,
                MaxLOD: D3D11_FLOAT32_MAX,
            };
            let mut output = None;
            device.CreateSamplerState(&desc, Some(&mut output))?;
            output
        };

        Ok(Self {
            global_params_buffer,
            batch_params_buffer,
            sampler,
            rasterizer_state: Some(create_rasterizer_state(device)?),
        })
    }
}

#[derive(Debug, Default)]
#[repr(C)]
struct GlobalParams {
    gamma_ratios: [f32; 4],
    viewport_size: [f32; 2],
    grayscale_enhanced_contrast: f32,
    subpixel_enhanced_contrast: f32,
    is_bgr: u32,
    _pad: [u32; 3],
}

#[derive(Clone, Copy, Debug, Default)]
#[repr(C, align(16))]
struct BatchParams {
    start_index: u32,
    _padding: [u32; 3],
}

const _: () = assert!(std::mem::size_of::<BatchParams>() == 16);

struct PipelineState<T> {
    label: &'static str,
    vertex: ID3D11VertexShader,
    fragment: ID3D11PixelShader,
    buffer: ID3D11Buffer,
    buffer_size: usize,
    view: Option<ID3D11ShaderResourceView>,
    blend_state: ID3D11BlendState,
    _marker: std::marker::PhantomData<T>,
}

impl<T> PipelineState<T> {
    fn new(
        device: &ID3D11Device,
        label: &'static str,
        shader_module: ShaderModule,
        buffer_size: usize,
        blend_state: ID3D11BlendState,
    ) -> Result<Self> {
        let vertex = {
            let raw_shader = RawShaderBytes::new(shader_module, ShaderTarget::Vertex)?;
            create_vertex_shader(device, raw_shader.as_bytes())?
        };
        let fragment = {
            let raw_shader = RawShaderBytes::new(shader_module, ShaderTarget::Fragment)?;
            create_fragment_shader(device, raw_shader.as_bytes())?
        };
        let buffer = create_buffer(device, std::mem::size_of::<T>(), buffer_size)?;
        let view = create_buffer_view(device, &buffer)?;

        Ok(PipelineState {
            label,
            vertex,
            fragment,
            buffer,
            buffer_size,
            view,
            blend_state,
            _marker: std::marker::PhantomData,
        })
    }

    fn update_buffer(
        &mut self,
        device: &ID3D11Device,
        device_context: &ID3D11DeviceContext,
        data: &[T],
    ) -> Result<()> {
        if self.buffer_size < data.len() {
            let element_size = std::mem::size_of::<T>();
            let required_size = std::mem::size_of_val(data);
            anyhow::ensure!(
                required_size <= MAX_INSTANCE_BUFFER_SIZE,
                "{} buffer needs {required_size} bytes, above the maximum of {MAX_INSTANCE_BUFFER_SIZE}",
                self.label
            );
            let new_buffer_size = data
                .len()
                .next_power_of_two()
                .min(MAX_INSTANCE_BUFFER_SIZE / element_size);
            log::debug!(
                "Updating {} buffer size from {} to {}",
                self.label,
                self.buffer_size,
                new_buffer_size
            );
            let buffer = create_buffer(device, std::mem::size_of::<T>(), new_buffer_size)?;
            let view = create_buffer_view(device, &buffer)?;
            self.buffer = buffer;
            self.view = view;
            self.buffer_size = new_buffer_size;
        }
        update_buffer(device_context, &self.buffer, data)
    }

    fn draw(
        &self,
        device_context: &ID3D11DeviceContext,
        topology: D3D_PRIMITIVE_TOPOLOGY,
        vertex_count: u32,
        instance_count: u32,
    ) -> Result<()> {
        set_pipeline_state(
            device_context,
            slice::from_ref(&self.view),
            topology,
            &self.vertex,
            &self.fragment,
            &self.blend_state,
        );
        unsafe {
            device_context.DrawInstanced(vertex_count, instance_count, 0, 0);
        }
        Ok(())
    }

    fn draw_with_texture(
        &self,
        device_context: &ID3D11DeviceContext,
        texture: &[Option<ID3D11ShaderResourceView>],
        sampler: &[Option<ID3D11SamplerState>],
        instance_count: u32,
    ) -> Result<()> {
        set_pipeline_state(
            device_context,
            slice::from_ref(&self.view),
            D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP,
            &self.vertex,
            &self.fragment,
            &self.blend_state,
        );
        unsafe {
            device_context.PSSetSamplers(0, Some(sampler));
            device_context.VSSetShaderResources(0, Some(texture));
            device_context.PSSetShaderResources(0, Some(texture));

            device_context.DrawInstanced(4, instance_count, 0, 0);
        }
        Ok(())
    }

    fn draw_range(
        &self,
        device_context: &ID3D11DeviceContext,
        batch_params_buffer: &ID3D11Buffer,
        first_instance: u32,
        instance_count: u32,
    ) -> Result<()> {
        anyhow::ensure!(
            first_instance as usize + instance_count as usize <= self.buffer_size,
            "DirectX instance range exceeds the {} buffer",
            self.label
        );
        update_batch_start(device_context, batch_params_buffer, first_instance)?;
        set_pipeline_state(
            device_context,
            slice::from_ref(&self.view),
            D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP,
            &self.vertex,
            &self.fragment,
            &self.blend_state,
        );
        unsafe {
            device_context.DrawInstanced(4, instance_count, 0, 0);
        }
        Ok(())
    }

    fn draw_range_with_texture(
        &self,
        device_context: &ID3D11DeviceContext,
        texture: &[Option<ID3D11ShaderResourceView>],
        batch_params_buffer: &ID3D11Buffer,
        sampler: &[Option<ID3D11SamplerState>],
        first_instance: u32,
        instance_count: u32,
    ) -> Result<()> {
        anyhow::ensure!(
            first_instance as usize + instance_count as usize <= self.buffer_size,
            "DirectX instance range exceeds the {} buffer",
            self.label
        );
        update_batch_start(device_context, batch_params_buffer, first_instance)?;
        set_pipeline_state(
            device_context,
            slice::from_ref(&self.view),
            D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP,
            &self.vertex,
            &self.fragment,
            &self.blend_state,
        );
        unsafe {
            device_context.PSSetSamplers(0, Some(sampler));
            device_context.VSSetShaderResources(0, Some(texture));
            device_context.PSSetShaderResources(0, Some(texture));
            device_context.DrawInstanced(4, instance_count, 0, 0);
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
#[repr(C)]
struct PathRasterizationSprite {
    xy_position: Point<ScaledPixels>,
    st_position: Point<f32>,
    color: Background,
    bounds: Bounds<ScaledPixels>,
}

#[derive(Clone, Copy)]
#[repr(C)]
struct PathSprite {
    bounds: Bounds<ScaledPixels>,
}

/// Mirror of `SurfaceInstance` in `shaders.hlsl`; the field order and padding
/// must match the HLSL struct exactly, because the structured buffer stride is
/// this struct's size.
///
/// One scene batch can contain surfaces backed by different textures, so the
/// draw path splits the batch into runs of equal texture id and issues one draw
/// per run with that texture bound. The texture id therefore stays on the CPU
/// side and is deliberately absent here: a shader cannot index arbitrary
/// `Texture2D` objects anyway.
#[derive(Clone, Copy)]
#[repr(C)]
struct SurfaceInstance {
    order: u32,
    corner_radius: f32,
    bounds: Bounds<ScaledPixels>,
    content_mask: ContentMask<ScaledPixels>,
    opacity: f32,
    _pad: f32,
}

const MAX_SHADOW_CACHE_ENTRIES: usize = 4;
const MAX_SHADOW_CACHE_BATCH: usize = 8;
const MAX_SHADOW_CACHE_DIM: u32 = 4096;

#[derive(Clone, Debug, PartialEq, Eq)]
struct ShadowCacheKey {
    width: u32,
    height: u32,
    format: u32,
    data: Vec<u8>,
}

struct ShadowCacheEntry {
    key: ShadowCacheKey,
    tex: ID3D11Texture2D,
    rtv: ID3D11RenderTargetView,
    srv: ID3D11ShaderResourceView,
}

struct ShadowCache {
    entries: Vec<ShadowCacheEntry>,
    buffer: Option<(ID3D11Buffer, ID3D11ShaderResourceView, usize)>,
}

impl ShadowCache {
    fn new() -> Self {
        Self {
            entries: Vec::new(),
            buffer: None,
        }
    }

    fn clear(&mut self) {
        self.entries.clear();
        self.buffer = None;
    }

    fn upload_shadows(
        &mut self,
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        shadows: &[Shadow],
    ) -> Result<ID3D11ShaderResourceView> {
        let need = shadows.len();
        let realloc = self
            .buffer
            .as_ref()
            .is_none_or(|(_, _, cap)| *cap < need);
        if realloc {
            let cap = need.next_power_of_two().max(MAX_SHADOW_CACHE_BATCH);
            let buf = create_buffer(device, std::mem::size_of::<Shadow>(), cap)?;
            let srv = create_buffer_view(device, &buf)?
                .context("shadow cache buffer SRV missing")?;
            self.buffer = Some((buf, srv, cap));
        }
        let (buf, srv, _) = self.buffer.as_ref().unwrap();
        update_buffer(ctx, buf, shadows)?;
        Ok(srv.clone())
    }
}

struct ShadowCachePlan {
    key: ShadowCacheKey,
    ox: i32,
    oy: i32,
    width: u32,
    height: u32,
    format: u32,
    shifted: Vec<Shadow>,
}

fn push_f32_key(out: &mut Vec<u8>, v: f32) {
    let bits = if v == 0.0 { 0.0f32.to_bits() } else { v.to_bits() };
    out.extend_from_slice(&bits.to_le_bytes());
}

fn push_bounds_key(out: &mut Vec<u8>, b: Bounds<ScaledPixels>) {
    push_f32_key(out, b.origin.x.0);
    push_f32_key(out, b.origin.y.0);
    push_f32_key(out, b.size.width.0);
    push_f32_key(out, b.size.height.0);
}

fn push_corners_key(out: &mut Vec<u8>, c: Corners<ScaledPixels>) {
    push_f32_key(out, c.top_left.0);
    push_f32_key(out, c.top_right.0);
    push_f32_key(out, c.bottom_right.0);
    push_f32_key(out, c.bottom_left.0);
}

fn build_shadow_cache_plan(
    shadows: &[Shadow],
    vp_w: f32,
    vp_h: f32,
    format: DXGI_FORMAT,
) -> Option<ShadowCachePlan> {
    if shadows.is_empty() || shadows.len() > MAX_SHADOW_CACHE_BATCH {
        return None;
    }
    if !shadows.iter().any(|s| s.blur_radius.0 > 0.0) {
        return None;
    }
    let mut min_x = f32::INFINITY;
    let mut min_y = f32::INFINITY;
    let mut max_x = f32::NEG_INFINITY;
    let mut max_y = f32::NEG_INFINITY;
    for s in shadows {
        let (x0, y0, x1, y1) = if s.inset != 0 {
            (
                s.element_bounds.origin.x.0,
                s.element_bounds.origin.y.0,
                s.element_bounds.origin.x.0 + s.element_bounds.size.width.0,
                s.element_bounds.origin.y.0 + s.element_bounds.size.height.0,
            )
        } else {
            let margin = 3.0 * s.blur_radius.0.max(0.0);
            (
                s.bounds.origin.x.0 - margin,
                s.bounds.origin.y.0 - margin,
                s.bounds.origin.x.0 + s.bounds.size.width.0 + margin,
                s.bounds.origin.y.0 + s.bounds.size.height.0 + margin,
            )
        };
        let cx0 = s.content_mask.bounds.origin.x.0;
        let cy0 = s.content_mask.bounds.origin.y.0;
        let cx1 = cx0 + s.content_mask.bounds.size.width.0;
        let cy1 = cy0 + s.content_mask.bounds.size.height.0;
        let lx = x0.max(cx0);
        let ly = y0.max(cy0);
        let rx = x1.min(cx1);
        let ry = y1.min(cy1);
        if lx < rx && ly < ry {
            min_x = min_x.min(lx);
            min_y = min_y.min(ly);
            max_x = max_x.max(rx);
            max_y = max_y.max(ry);
        }
    }
    if !min_x.is_finite() || !min_y.is_finite() || !max_x.is_finite() || !max_y.is_finite() {
        return None;
    }
    let min_x = min_x.max(0.0);
    let min_y = min_y.max(0.0);
    let max_x = max_x.min(vp_w);
    let max_y = max_y.min(vp_h);
    if min_x >= max_x || min_y >= max_y {
        return None;
    }
    let ox = min_x.floor() as i32;
    let oy = min_y.floor() as i32;
    let width = (max_x.ceil() as i32 - ox).max(0) as u32;
    let height = (max_y.ceil() as i32 - oy).max(0) as u32;
    if width == 0 || height == 0 || width > MAX_SHADOW_CACHE_DIM || height > MAX_SHADOW_CACHE_DIM {
        return None;
    }
    let dx = ox as f32;
    let dy = oy as f32;
    let mut shifted = Vec::with_capacity(shadows.len());
    let mut data = Vec::with_capacity(shadows.len() * 96);
    for s in shadows {
        let mut t = *s;
        t.order = 0;
        t.pad = 0;
        t.bounds.origin.x.0 -= dx;
        t.bounds.origin.y.0 -= dy;
        t.content_mask.bounds.origin.x.0 -= dx;
        t.content_mask.bounds.origin.y.0 -= dy;
        push_f32_key(&mut data, t.blur_radius.0);
        push_bounds_key(&mut data, t.bounds);
        push_corners_key(&mut data, t.corner_radii);
        push_bounds_key(&mut data, t.content_mask.bounds);
        push_f32_key(&mut data, t.color.h);
        push_f32_key(&mut data, t.color.s);
        push_f32_key(&mut data, t.color.l);
        push_f32_key(&mut data, t.color.a);
        if t.inset != 0 {
            t.element_bounds.origin.x.0 -= dx;
            t.element_bounds.origin.y.0 -= dy;
            push_bounds_key(&mut data, t.element_bounds);
            push_corners_key(&mut data, t.element_corner_radii);
        }
        data.extend_from_slice(&t.inset.to_le_bytes());
        shifted.push(t);
    }
    let fmt = format.0 as u32;
    Some(ShadowCachePlan {
        key: ShadowCacheKey {
            width,
            height,
            format: fmt,
            data,
        },
        ox,
        oy,
        width,
        height,
        format: fmt,
        shifted,
    })
}

fn create_shadow_cache_target(
    device: &ID3D11Device,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
) -> Result<(ID3D11Texture2D, ID3D11RenderTargetView, ID3D11ShaderResourceView)> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width.max(1),
        Height: height.max(1),
        MipLevels: 1,
        ArraySize: 1,
        Format: format,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut tex = None;
    unsafe {
        device
            .CreateTexture2D(&desc, None, Some(&mut tex))
            .context("creating shadow cache texture")?;
    }
    let tex = tex.context("shadow cache texture missing")?;
    let mut rtv = None;
    let mut srv = None;
    unsafe {
        device
            .CreateRenderTargetView(&tex, None, Some(&mut rtv))
            .context("creating shadow cache RTV")?;
        device
            .CreateShaderResourceView(&tex, None, Some(&mut srv))
            .context("creating shadow cache SRV")?;
    }
    Ok((
        tex,
        rtv.context("shadow cache RTV missing")?,
        srv.context("shadow cache SRV missing")?,
    ))
}

#[cfg(test)]
mod shadow_cache_tests {
    use super::*;

    fn sample_shadow(x: f32, y: f32, blur: f32) -> Shadow {
        Shadow {
            order: 0,
            blur_radius: ScaledPixels(blur),
            bounds: Bounds {
                origin: point(ScaledPixels(x), ScaledPixels(y)),
                size: size(ScaledPixels(200.0), ScaledPixels(200.0)),
            },
            corner_radii: Corners::all(ScaledPixels(12.0)),
            content_mask: ContentMask {
                bounds: Bounds {
                    origin: point(ScaledPixels(0.0), ScaledPixels(0.0)),
                    size: size(ScaledPixels(1920.0), ScaledPixels(1080.0)),
                },
            },
            color: Hsla {
                h: 0.0,
                s: 0.0,
                l: 0.0,
                a: 0.4,
            },
            element_bounds: Bounds::default(),
            element_corner_radii: Corners::default(),
            inset: 0,
            pad: 0,
        }
    }

    #[core::prelude::v1::test]
    fn skips_zero_blur_and_empty_batches() {
        assert!(build_shadow_cache_plan(&[], 1920.0, 1080.0, RENDER_TARGET_FORMAT).is_none());
        let s = sample_shadow(100.0, 100.0, 0.0);
        assert!(build_shadow_cache_plan(&[s], 1920.0, 1080.0, RENDER_TARGET_FORMAT).is_none());
    }

    #[core::prelude::v1::test]
    fn integer_translation_reuses_cache_key_when_unclipped() {
        let mut s1 = sample_shadow(100.0, 100.0, 20.0);
        s1.content_mask.bounds.origin = point(ScaledPixels(10.0), ScaledPixels(20.0));
        let mut s2 = sample_shadow(140.0, 125.0, 20.0);
        s2.content_mask.bounds.origin = point(ScaledPixels(50.0), ScaledPixels(45.0));
        let p1 = build_shadow_cache_plan(&[s1], 1920.0, 1080.0, RENDER_TARGET_FORMAT).unwrap();
        let p2 = build_shadow_cache_plan(&[s2], 1920.0, 1080.0, RENDER_TARGET_FORMAT).unwrap();
        assert_eq!(p1.key, p2.key);
        assert_eq!(p2.ox - p1.ox, 40);
        assert_eq!(p2.oy - p1.oy, 25);
    }

    #[core::prelude::v1::test]
    fn subpixel_offset_changes_key_and_clamps_to_viewport() {
        let s1 = sample_shadow(-10.0, 100.0, 20.0);
        let s2 = sample_shadow(-9.5, 100.0, 20.0);
        let p1 = build_shadow_cache_plan(&[s1], 1920.0, 1080.0, RENDER_TARGET_FORMAT).unwrap();
        let p2 = build_shadow_cache_plan(&[s2], 1920.0, 1080.0, RENDER_TARGET_FORMAT).unwrap();
        assert_eq!(p1.ox, 0);
        assert_ne!(p1.key, p2.key);
    }
}

/// GPU textures uploaded by the application for compositing as surfaces.
///
/// Every texture here is created on the renderer's one `ID3D11Device`, so a
/// custom pass shares the device with GPUI instead of standing up a second
/// one. Ids are never reused, so a stale handle can never alias a new texture.
struct SurfaceTextureRegistry {
    textures: collections::HashMap<u64, SurfaceTexture>,
    next_id: u64,
}

struct SurfaceTexture {
    _texture: ID3D11Texture2D,
    view: Option<ID3D11ShaderResourceView>,
    width: u32,
    height: u32,
}

impl SurfaceTextureRegistry {
    fn new() -> Self {
        Self {
            textures: collections::HashMap::default(),
            next_id: 1,
        }
    }

    fn create_rgba8(
        &mut self,
        device: &ID3D11Device,
        device_context: &ID3D11DeviceContext,
        width: u32,
        height: u32,
        pixels: &[u8],
    ) -> Result<u64> {
        anyhow::ensure!(width > 0 && height > 0, "surface size must be nonzero");
        anyhow::ensure!(
            pixels.len() == width as usize * height as usize * 4,
            "surface pixels are {} bytes, expected {} for {width}x{height} RGBA8",
            pixels.len(),
            width as usize * height as usize * 4
        );

        let texture = unsafe {
            let mut output = None;
            let desc = D3D11_TEXTURE2D_DESC {
                Width: width,
                Height: height,
                MipLevels: 1,
                ArraySize: 1,
                Format: DXGI_FORMAT_R8G8B8A8_UNORM,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            };
            device.CreateTexture2D(&desc, None, Some(&mut output))?;
            output.unwrap()
        };
        upload_rgba8(device_context, &texture, width, height, pixels)?;

        let mut view = None;
        unsafe { device.CreateShaderResourceView(&texture, None, Some(&mut view))? };

        let id = self.next_id;
        self.next_id = self.next_id.checked_add(1).context("surface id overflow")?;
        self.textures.insert(
            id,
            SurfaceTexture {
                _texture: texture,
                view,
                width,
                height,
            },
        );
        Ok(id)
    }

    /// Registers an existing texture that already lives on `device`, taking
    /// only a view: the application keeps ownership of the texture itself.
    ///
    /// Device identity is verified through COM identity (`IUnknown` QI), not
    /// raw pointer equality: binding a foreign device's texture as a shader
    /// resource is undefined behavior, so registration fails loudly instead.
    fn register_gpu(&mut self, device: &ID3D11Device, texture: &ID3D11Texture2D) -> Result<u64> {
        let texture_device =
            unsafe { texture.GetDevice() }.context("querying GPU surface texture device")?;
        let texture_identity = texture_device
            .cast::<windows::core::IUnknown>()
            .context("casting texture device to IUnknown")?
            .as_raw();
        let device_identity = device
            .cast::<windows::core::IUnknown>()
            .context("casting renderer device to IUnknown")?
            .as_raw();
        anyhow::ensure!(
            texture_identity == device_identity,
            "GPU surface texture does not live on this window's D3D11 device"
        );

        let mut desc = D3D11_TEXTURE2D_DESC::default();
        unsafe { texture.GetDesc(&mut desc) };
        let mut view = None;
        unsafe { device.CreateShaderResourceView(texture, None, Some(&mut view))? };

        let id = self.next_id;
        self.next_id = self.next_id.checked_add(1).context("surface id overflow")?;
        self.textures.insert(
            id,
            SurfaceTexture {
                _texture: texture.clone(),
                view,
                width: desc.Width,
                height: desc.Height,
            },
        );
        Ok(id)
    }

    fn update_rgba8(
        &mut self,
        device_context: &ID3D11DeviceContext,
        id: u64,
        pixels: &[u8],
    ) -> Result<()> {
        let entry = self
            .textures
            .get(&id)
            .with_context(|| format!("unknown surface {id}"))?;
        anyhow::ensure!(
            pixels.len() == entry.width as usize * entry.height as usize * 4,
            "surface {id} pixels are {} bytes, expected {} for {}x{} RGBA8",
            pixels.len(),
            entry.width as usize * entry.height as usize * 4,
            entry.width,
            entry.height
        );
        upload_rgba8(
            device_context,
            &entry._texture,
            entry.width,
            entry.height,
            pixels,
        )
    }

    fn destroy(&mut self, id: u64) {
        self.textures.remove(&id);
    }

    fn live_textures(&self) -> u64 {
        self.textures.len() as u64
    }

    fn view(&self, id: u64) -> Option<&Option<ID3D11ShaderResourceView>> {
        self.textures.get(&id).map(|entry| &entry.view)
    }

    /// The texture behind a handle, for a paint hook that writes into it
    /// directly instead of sampling it.
    fn texture(&self, id: u64) -> Option<&ID3D11Texture2D> {
        self.textures.get(&id).map(|entry| &entry._texture)
    }

    fn clear(&mut self) {
        self.textures.clear();
    }
}

fn upload_rgba8(
    device_context: &ID3D11DeviceContext,
    texture: &ID3D11Texture2D,
    width: u32,
    height: u32,
    pixels: &[u8],
) -> Result<()> {
    unsafe {
        device_context.UpdateSubresource(
            texture,
            0,
            None,
            pixels.as_ptr() as *const _,
            width * 4,
            width * height * 4,
        );
    }
    Ok(())
}

impl Drop for DirectXRenderer {
    fn drop(&mut self) {
        #[cfg(debug_assertions)]
        if let Some(devices) = &self.devices {
            report_live_objects(&devices.device).ok();
        }
    }
}

#[inline]
fn get_comp_device(dxgi_device: &IDXGIDevice) -> Result<IDCompositionDevice> {
    Ok(unsafe { DCompositionCreateDevice(dxgi_device)? })
}

fn create_swap_chain_for_composition(
    dxgi_factory: &IDXGIFactory6,
    device: &ID3D11Device,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
) -> Result<IDXGISwapChain1> {
    let desc = DXGI_SWAP_CHAIN_DESC1 {
        Width: width,
        Height: height,
        Format: format,
        Stereo: false.into(),
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        BufferCount: BUFFER_COUNT as u32,
        // Composition SwapChains only support the DXGI_SCALING_STRETCH Scaling.
        Scaling: DXGI_SCALING_STRETCH,
        SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
        AlphaMode: DXGI_ALPHA_MODE_PREMULTIPLIED,
        Flags: 0,
    };
    Ok(unsafe { dxgi_factory.CreateSwapChainForComposition(device, &desc, None)? })
}

fn create_swap_chain(
    dxgi_factory: &IDXGIFactory6,
    device: &ID3D11Device,
    hwnd: HWND,
    width: u32,
    height: u32,
    format: DXGI_FORMAT,
) -> Result<IDXGISwapChain1> {
    use windows::Win32::Graphics::Dxgi::DXGI_MWA_NO_ALT_ENTER;

    let desc = DXGI_SWAP_CHAIN_DESC1 {
        Width: width,
        Height: height,
        Format: format,
        Stereo: false.into(),
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
        BufferCount: BUFFER_COUNT as u32,
        Scaling: DXGI_SCALING_NONE,
        SwapEffect: DXGI_SWAP_EFFECT_FLIP_SEQUENTIAL,
        AlphaMode: DXGI_ALPHA_MODE_IGNORE,
        Flags: 0,
    };
    let swap_chain =
        unsafe { dxgi_factory.CreateSwapChainForHwnd(device, hwnd, &desc, None, None) }?;
    unsafe { dxgi_factory.MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER) }?;
    Ok(swap_chain)
}

#[inline]
fn create_resources(
    devices: &DirectXRendererDevices,
    swap_chain: &IDXGISwapChain1,
    width: u32,
    height: u32,
    hdr_active: bool,
) -> Result<(
    ID3D11Texture2D,
    Option<ID3D11RenderTargetView>,
    Option<ID3D11ShaderResourceView>,
    Option<ID3D11RenderTargetView>,
    D3D11_VIEWPORT,
)> {
    let viewport = D3D11_VIEWPORT {
        TopLeftX: 0.0,
        TopLeftY: 0.0,
        Width: width as f32,
        Height: height as f32,
        MinDepth: 0.0,
        MaxDepth: 1.0,
    };
    if !hdr_active {
        let (render_target, render_target_view) =
            create_render_target_and_its_view(swap_chain, &devices.device)?;
        return Ok((render_target, render_target_view, None, None, viewport));
    }
    let (_, backbuffer_rtv) = create_render_target_and_its_view(swap_chain, &devices.device)?;
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width.max(1),
        Height: height.max(1),
        MipLevels: 1,
        ArraySize: 1,
        Format: HDR_RENDER_TARGET_FORMAT,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut scene_tex = None;
    unsafe {
        devices
            .device
            .CreateTexture2D(&desc, None, Some(&mut scene_tex))
            .context("creating HDR intermediate scene texture")?;
    }
    let scene_tex = scene_tex.context("no HDR scene texture")?;
    let mut scene_rtv = None;
    let mut scene_srv = None;
    unsafe {
        devices
            .device
            .CreateRenderTargetView(&scene_tex, None, Some(&mut scene_rtv))
            .context("creating HDR scene RTV")?;
        devices
            .device
            .CreateShaderResourceView(&scene_tex, None, Some(&mut scene_srv))
            .context("creating HDR scene SRV")?;
    }
    Ok((scene_tex, scene_rtv, scene_srv, backbuffer_rtv, viewport))
}

const HDR_BLIT_HLSL: &str = r#"
cbuffer HdrParams : register(b0) {
    float4 g_params; // x: sdr_white_scale (nits/80), y: peak_boost (1.0..2.0)
};
Texture2D t_scene : register(t0);
SamplerState s_point : register(s0);

struct VsOut {
    float4 pos : SV_POSITION;
    float2 uv  : TEXCOORD0;
};

VsOut vs_hdr(uint id : SV_VertexID) {
    VsOut o;
    o.uv = float2((id << 1) & 2, id & 2);
    o.pos = float4(o.uv * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
    return o;
}

float3 srgb_to_linear(float3 c) {
    float3 lo = c / 12.92;
    float3 hi = pow(max((c + 0.055) / 1.055, 0.0), 2.4);
    return lerp(lo, hi, step(0.04045, c));
}

float tpdf_ign(float2 px) {
    float ign = frac(52.9829189 * frac(dot(px, float2(0.06711056, 0.00583715))));
    float o = ign * 2.0 - 1.0;
    return sign(o) * (1.0 - sqrt(max(1.0 - abs(o), 0.0)));
}

float4 ps_hdr(VsOut i) : SV_TARGET {
    float4 premul = t_scene.SampleLevel(s_point, i.uv, 0.0);
    float a = saturate(premul.a);
    if (a <= 1e-4) {
        return float4(0.0, 0.0, 0.0, 0.0);
    }
    // Subtle 10-bit TPDF dither in perceptual sRGB space prevents dark banding on 10-bit / 8+FRC HDR panels.
    float3 srgb = saturate(premul.rgb / a + tpdf_ign(i.pos.xy) * (1.0 / 1023.0));
    float3 lin = srgb_to_linear(srgb);
    float luma = dot(lin, float3(0.2126, 0.7152, 0.0722));
    // Keep UI midtones/shadows strictly faithful to Windows SDR content brightness;
    // smoothly roll highlights (bright lyrics/glow/cover peaks) above 1.0 SDR white.
    float hi_w = smoothstep(0.68, 1.0, luma);
    float boost = 1.0 + hi_w * hi_w * max(g_params.y - 1.0, 0.0);
    float3 scrgb = lin * boost * g_params.x;
    return float4(scrgb * a, a);
}
"#;

fn create_hdr_blit_pipeline(device: &ID3D11Device) -> Result<HdrBlitPipeline> {
    use windows::Win32::Graphics::Direct3D::Fxc::{D3DCOMPILE_OPTIMIZATION_LEVEL3, D3DCompile};
    use windows::core::PCSTR;

    let compile = |entry: &std::ffi::CStr, target: &std::ffi::CStr| -> Result<Vec<u8>> {
        let mut blob = None;
        let mut err = None;
        let hr = unsafe {
            D3DCompile(
                HDR_BLIT_HLSL.as_ptr().cast(),
                HDR_BLIT_HLSL.len(),
                PCSTR(c"hdr_blit.hlsl".as_ptr().cast()),
                None,
                None,
                PCSTR(entry.as_ptr().cast()),
                PCSTR(target.as_ptr().cast()),
                D3DCOMPILE_OPTIMIZATION_LEVEL3,
                0,
                &mut blob,
                Some(&mut err),
            )
        };
        if let Err(e) = hr {
            let msg = err
                .map(|b| unsafe {
                    std::str::from_utf8(slice::from_raw_parts(
                        b.GetBufferPointer().cast(),
                        b.GetBufferSize(),
                    ))
                    .unwrap_or("")
                    .to_string()
                })
                .unwrap_or_default();
            anyhow::bail!("D3DCompile hdr_blit failed: {e}: {msg}");
        }
        let b = blob.context("D3DCompile returned null blob")?;
        let bytes = unsafe { slice::from_raw_parts(b.GetBufferPointer().cast(), b.GetBufferSize()) };
        Ok(bytes.to_vec())
    };
    let vs_bc = compile(c"vs_hdr", c"vs_4_1")?;
    let ps_bc = compile(c"ps_hdr", c"ps_4_1")?;
    let mut vs = None;
    let mut ps = None;
    unsafe {
        device.CreateVertexShader(&vs_bc, None, Some(&mut vs))?;
        device.CreatePixelShader(&ps_bc, None, Some(&mut ps))?;
    }
    let cb_desc = D3D11_BUFFER_DESC {
        ByteWidth: 16,
        Usage: D3D11_USAGE_DYNAMIC,
        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    let mut cb = None;
    unsafe {
        device.CreateBuffer(&cb_desc, None, Some(&mut cb))?;
    }
    let samp_desc = D3D11_SAMPLER_DESC {
        Filter: D3D11_FILTER_MIN_MAG_MIP_POINT,
        AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
        AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
        AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
        ComparisonFunc: D3D11_COMPARISON_ALWAYS,
        MaxLOD: f32::MAX,
        ..Default::default()
    };
    let mut sampler = None;
    unsafe {
        device.CreateSamplerState(&samp_desc, Some(&mut sampler))?;
    }
    Ok(HdrBlitPipeline {
        vs: vs.context("no hdr vs")?,
        ps: ps.context("no hdr ps")?,
        cb: cb.context("no hdr cb")?,
        sampler: sampler.context("no hdr sampler")?,
    })
}

#[inline]
fn create_render_target_and_its_view(
    swap_chain: &IDXGISwapChain1,
    device: &ID3D11Device,
) -> Result<(ID3D11Texture2D, Option<ID3D11RenderTargetView>)> {
    let render_target: ID3D11Texture2D = unsafe { swap_chain.GetBuffer(0) }?;
    let mut render_target_view = None;
    unsafe { device.CreateRenderTargetView(&render_target, None, Some(&mut render_target_view))? };
    Ok((render_target, render_target_view))
}

#[inline]
fn create_path_intermediate_texture(
    device: &ID3D11Device,
    width: u32,
    height: u32,
) -> Result<(ID3D11Texture2D, Option<ID3D11ShaderResourceView>)> {
    let texture = unsafe {
        let mut output = None;
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: RENDER_TARGET_FORMAT,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        device.CreateTexture2D(&desc, None, Some(&mut output))?;
        output.unwrap()
    };

    let mut shader_resource_view = None;
    unsafe { device.CreateShaderResourceView(&texture, None, Some(&mut shader_resource_view))? };

    Ok((texture, Some(shader_resource_view.unwrap())))
}

#[inline]
fn create_path_intermediate_msaa_texture_and_view(
    device: &ID3D11Device,
    width: u32,
    height: u32,
) -> Result<(ID3D11Texture2D, Option<ID3D11RenderTargetView>)> {
    let msaa_texture = unsafe {
        let mut output = None;
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: RENDER_TARGET_FORMAT,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: PATH_MULTISAMPLE_COUNT,
                Quality: D3D11_STANDARD_MULTISAMPLE_PATTERN.0 as u32,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        device.CreateTexture2D(&desc, None, Some(&mut output))?;
        output.unwrap()
    };
    let mut msaa_view = None;
    unsafe { device.CreateRenderTargetView(&msaa_texture, None, Some(&mut msaa_view))? };
    Ok((msaa_texture, Some(msaa_view.unwrap())))
}

#[inline]
fn create_rasterizer_state(device: &ID3D11Device) -> Result<ID3D11RasterizerState> {
    let desc = D3D11_RASTERIZER_DESC {
        FillMode: D3D11_FILL_SOLID,
        CullMode: D3D11_CULL_NONE,
        FrontCounterClockwise: false.into(),
        DepthBias: 0,
        DepthBiasClamp: 0.0,
        SlopeScaledDepthBias: 0.0,
        DepthClipEnable: true.into(),
        ScissorEnable: false.into(),
        MultisampleEnable: true.into(),
        AntialiasedLineEnable: false.into(),
    };
    let mut state = None;
    unsafe { device.CreateRasterizerState(&desc, Some(&mut state))? };
    Ok(state.unwrap())
}

// https://learn.microsoft.com/en-us/windows/win32/api/d3d11/ns-d3d11-d3d11_blend_desc
#[inline]
fn create_blend_state(device: &ID3D11Device) -> Result<ID3D11BlendState> {
    let mut desc = D3D11_BLEND_DESC::default();
    desc.RenderTarget[0].BlendEnable = true.into();
    desc.RenderTarget[0].BlendOp = D3D11_BLEND_OP_ADD;
    desc.RenderTarget[0].BlendOpAlpha = D3D11_BLEND_OP_ADD;
    desc.RenderTarget[0].SrcBlend = D3D11_BLEND_SRC_ALPHA;
    desc.RenderTarget[0].SrcBlendAlpha = D3D11_BLEND_ONE;
    desc.RenderTarget[0].DestBlend = D3D11_BLEND_INV_SRC_ALPHA;
    desc.RenderTarget[0].DestBlendAlpha = D3D11_BLEND_INV_SRC_ALPHA;
    desc.RenderTarget[0].RenderTargetWriteMask = D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8;
    unsafe {
        let mut state = None;
        device.CreateBlendState(&desc, Some(&mut state))?;
        Ok(state.unwrap())
    }
}

#[inline]
fn create_blend_state_for_subpixel_rendering(device: &ID3D11Device) -> Result<ID3D11BlendState> {
    let mut desc = D3D11_BLEND_DESC::default();
    desc.RenderTarget[0].BlendEnable = true.into();
    desc.RenderTarget[0].BlendOp = D3D11_BLEND_OP_ADD;
    desc.RenderTarget[0].BlendOpAlpha = D3D11_BLEND_OP_ADD;
    desc.RenderTarget[0].SrcBlend = D3D11_BLEND_SRC1_COLOR;
    desc.RenderTarget[0].DestBlend = D3D11_BLEND_INV_SRC1_COLOR;
    // It does not make sense to draw transparent subpixel-rendered text, since it cannot be meaningfully alpha-blended onto anything else.
    desc.RenderTarget[0].SrcBlendAlpha = D3D11_BLEND_ONE;
    desc.RenderTarget[0].DestBlendAlpha = D3D11_BLEND_ZERO;
    desc.RenderTarget[0].RenderTargetWriteMask =
        D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8 & !D3D11_COLOR_WRITE_ENABLE_ALPHA.0 as u8;

    unsafe {
        let mut state = None;
        device.CreateBlendState(&desc, Some(&mut state))?;
        Ok(state.unwrap())
    }
}

#[inline]
fn create_blend_state_for_path_rasterization(device: &ID3D11Device) -> Result<ID3D11BlendState> {
    // If the feature level is set to greater than D3D_FEATURE_LEVEL_9_3, the display
    // device performs the blend in linear space, which is ideal.
    let mut desc = D3D11_BLEND_DESC::default();
    desc.RenderTarget[0].BlendEnable = true.into();
    desc.RenderTarget[0].BlendOp = D3D11_BLEND_OP_ADD;
    desc.RenderTarget[0].BlendOpAlpha = D3D11_BLEND_OP_ADD;
    desc.RenderTarget[0].SrcBlend = D3D11_BLEND_ONE;
    desc.RenderTarget[0].SrcBlendAlpha = D3D11_BLEND_ONE;
    desc.RenderTarget[0].DestBlend = D3D11_BLEND_INV_SRC_ALPHA;
    desc.RenderTarget[0].DestBlendAlpha = D3D11_BLEND_INV_SRC_ALPHA;
    desc.RenderTarget[0].RenderTargetWriteMask = D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8;
    unsafe {
        let mut state = None;
        device.CreateBlendState(&desc, Some(&mut state))?;
        Ok(state.unwrap())
    }
}

#[inline]
fn create_blend_state_for_path_sprite(device: &ID3D11Device) -> Result<ID3D11BlendState> {
    // If the feature level is set to greater than D3D_FEATURE_LEVEL_9_3, the display
    // device performs the blend in linear space, which is ideal.
    let mut desc = D3D11_BLEND_DESC::default();
    desc.RenderTarget[0].BlendEnable = true.into();
    desc.RenderTarget[0].BlendOp = D3D11_BLEND_OP_ADD;
    desc.RenderTarget[0].BlendOpAlpha = D3D11_BLEND_OP_ADD;
    desc.RenderTarget[0].SrcBlend = D3D11_BLEND_ONE;
    desc.RenderTarget[0].SrcBlendAlpha = D3D11_BLEND_ONE;
    desc.RenderTarget[0].DestBlend = D3D11_BLEND_INV_SRC_ALPHA;
    desc.RenderTarget[0].DestBlendAlpha = D3D11_BLEND_INV_SRC_ALPHA;
    desc.RenderTarget[0].RenderTargetWriteMask = D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8;
    unsafe {
        let mut state = None;
        device.CreateBlendState(&desc, Some(&mut state))?;
        Ok(state.unwrap())
    }
}

#[inline]
fn create_vertex_shader(device: &ID3D11Device, bytes: &[u8]) -> Result<ID3D11VertexShader> {
    unsafe {
        let mut shader = None;
        device.CreateVertexShader(bytes, None, Some(&mut shader))?;
        Ok(shader.unwrap())
    }
}

#[inline]
fn create_fragment_shader(device: &ID3D11Device, bytes: &[u8]) -> Result<ID3D11PixelShader> {
    unsafe {
        let mut shader = None;
        device.CreatePixelShader(bytes, None, Some(&mut shader))?;
        Ok(shader.unwrap())
    }
}

#[inline]
fn create_constant_buffer<T>(device: &ID3D11Device) -> Result<Option<ID3D11Buffer>> {
    const { assert!(std::mem::size_of::<T>() != 0 && std::mem::size_of::<T>().is_multiple_of(16)) };
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: std::mem::size_of::<T>() as u32,
        Usage: D3D11_USAGE_DYNAMIC,
        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    let mut buffer = None;
    unsafe { device.CreateBuffer(&desc, None, Some(&mut buffer)) }?;
    Ok(buffer)
}

#[inline]
fn create_buffer(
    device: &ID3D11Device,
    element_size: usize,
    buffer_size: usize,
) -> Result<ID3D11Buffer> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: (element_size * buffer_size) as u32,
        Usage: D3D11_USAGE_DYNAMIC,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
        MiscFlags: D3D11_RESOURCE_MISC_BUFFER_STRUCTURED.0 as u32,
        StructureByteStride: element_size as u32,
    };
    let mut buffer = None;
    unsafe { device.CreateBuffer(&desc, None, Some(&mut buffer)) }?;
    Ok(buffer.unwrap())
}

#[inline]
fn create_buffer_view(
    device: &ID3D11Device,
    buffer: &ID3D11Buffer,
) -> Result<Option<ID3D11ShaderResourceView>> {
    let mut view = None;
    unsafe { device.CreateShaderResourceView(buffer, None, Some(&mut view)) }?;
    Ok(view)
}

#[inline]
fn update_buffer<T>(
    device_context: &ID3D11DeviceContext,
    buffer: &ID3D11Buffer,
    data: &[T],
) -> Result<()> {
    unsafe {
        let mut dest = std::mem::zeroed();
        device_context.Map(buffer, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut dest))?;
        std::ptr::copy_nonoverlapping(data.as_ptr(), dest.pData as _, data.len());
        device_context.Unmap(buffer, 0);
    }
    Ok(())
}

#[inline]
fn update_batch_start(
    device_context: &ID3D11DeviceContext,
    buffer: &ID3D11Buffer,
    first_instance: u32,
) -> Result<()> {
    update_buffer(
        device_context,
        buffer,
        &[BatchParams {
            start_index: first_instance,
            _padding: [0; 3],
        }],
    )
}

#[inline]
fn set_pipeline_state(
    device_context: &ID3D11DeviceContext,
    buffer_view: &[Option<ID3D11ShaderResourceView>],
    topology: D3D_PRIMITIVE_TOPOLOGY,
    vertex_shader: &ID3D11VertexShader,
    fragment_shader: &ID3D11PixelShader,
    blend_state: &ID3D11BlendState,
) {
    unsafe {
        device_context.VSSetShaderResources(1, Some(buffer_view));
        device_context.PSSetShaderResources(1, Some(buffer_view));
        device_context.IASetPrimitiveTopology(topology);
        device_context.VSSetShader(vertex_shader, None);
        device_context.PSSetShader(fragment_shader, None);
        device_context.OMSetBlendState(blend_state, None, 0xFFFFFFFF);
    }
}

#[cfg(debug_assertions)]
fn report_live_objects(device: &ID3D11Device) -> Result<()> {
    let debug_device: ID3D11Debug = device.cast()?;
    unsafe {
        debug_device.ReportLiveDeviceObjects(D3D11_RLDO_DETAIL)?;
    }
    Ok(())
}

const BUFFER_COUNT: usize = 3;

pub(crate) mod shader_resources {
    use anyhow::Result;

    #[cfg(debug_assertions)]
    use windows::{
        Win32::Graphics::Direct3D::{
            Fxc::{D3DCOMPILE_DEBUG, D3DCOMPILE_SKIP_OPTIMIZATION, D3DCompileFromFile},
            ID3DBlob,
        },
        core::{HSTRING, PCSTR},
    };

    #[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
    pub(crate) enum ShaderModule {
        Quad,
        Shadow,
        Underline,
        PathRasterization,
        PathSprite,
        MonochromeSprite,
        SubpixelSprite,
        PolychromeSprite,
        Surface,
    }

    #[derive(Copy, Clone, Debug, Eq, PartialEq, Hash)]
    pub(crate) enum ShaderTarget {
        Vertex,
        Fragment,
    }

    pub(crate) struct RawShaderBytes<'t> {
        inner: &'t [u8],
    }

    impl<'t> RawShaderBytes<'t> {
        pub(crate) fn new(module: ShaderModule, target: ShaderTarget) -> Result<Self> {
            #[cfg(not(debug_assertions))]
            {
                Ok(Self::from_bytes(module, target))
            }
            #[cfg(debug_assertions)]
            {
                // Process-wide cache: avoids re-running 18 D3DCompile calls (~300-500ms)
                // every time a popover/child window is opened in debug builds.
                static CACHE: std::sync::OnceLock<
                    std::sync::Mutex<std::collections::HashMap<(ShaderModule, ShaderTarget), &'static [u8]>>,
                > = std::sync::OnceLock::new();
                let cache = CACHE.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()));
                if let Some(&bytes) = cache.lock().unwrap().get(&(module, target)) {
                    return Ok(Self { inner: bytes });
                }
                let blob = build_shader_blob(module, target)?;
                let copied = unsafe {
                    std::slice::from_raw_parts(
                        blob.GetBufferPointer() as *const u8,
                        blob.GetBufferSize(),
                    )
                    .to_vec()
                };
                let leaked: &'static [u8] = Box::leak(copied.into_boxed_slice());
                cache.lock().unwrap().insert((module, target), leaked);
                Ok(Self { inner: leaked })
            }
        }

        pub(crate) fn as_bytes(&'t self) -> &'t [u8] {
            self.inner
        }

        #[cfg(not(debug_assertions))]
        fn from_bytes(module: ShaderModule, target: ShaderTarget) -> Self {
            let bytes = match module {
                ShaderModule::Quad => match target {
                    ShaderTarget::Vertex => QUAD_VERTEX_BYTES,
                    ShaderTarget::Fragment => QUAD_FRAGMENT_BYTES,
                },
                ShaderModule::Shadow => match target {
                    ShaderTarget::Vertex => SHADOW_VERTEX_BYTES,
                    ShaderTarget::Fragment => SHADOW_FRAGMENT_BYTES,
                },
                ShaderModule::Underline => match target {
                    ShaderTarget::Vertex => UNDERLINE_VERTEX_BYTES,
                    ShaderTarget::Fragment => UNDERLINE_FRAGMENT_BYTES,
                },
                ShaderModule::PathRasterization => match target {
                    ShaderTarget::Vertex => PATH_RASTERIZATION_VERTEX_BYTES,
                    ShaderTarget::Fragment => PATH_RASTERIZATION_FRAGMENT_BYTES,
                },
                ShaderModule::PathSprite => match target {
                    ShaderTarget::Vertex => PATH_SPRITE_VERTEX_BYTES,
                    ShaderTarget::Fragment => PATH_SPRITE_FRAGMENT_BYTES,
                },
                ShaderModule::MonochromeSprite => match target {
                    ShaderTarget::Vertex => MONOCHROME_SPRITE_VERTEX_BYTES,
                    ShaderTarget::Fragment => MONOCHROME_SPRITE_FRAGMENT_BYTES,
                },
                ShaderModule::SubpixelSprite => match target {
                    ShaderTarget::Vertex => SUBPIXEL_SPRITE_VERTEX_BYTES,
                    ShaderTarget::Fragment => SUBPIXEL_SPRITE_FRAGMENT_BYTES,
                },
                ShaderModule::PolychromeSprite => match target {
                    ShaderTarget::Vertex => POLYCHROME_SPRITE_VERTEX_BYTES,
                    ShaderTarget::Fragment => POLYCHROME_SPRITE_FRAGMENT_BYTES,
                },
                ShaderModule::Surface => match target {
                    ShaderTarget::Vertex => SURFACE_VERTEX_BYTES,
                    ShaderTarget::Fragment => SURFACE_FRAGMENT_BYTES,
                },
            };
            Self { inner: bytes }
        }
    }

    #[cfg(debug_assertions)]
    pub(super) fn build_shader_blob(entry: ShaderModule, target: ShaderTarget) -> Result<ID3DBlob> {
        unsafe {
            use windows::Win32::Graphics::{
                Direct3D::ID3DInclude, Hlsl::D3D_COMPILE_STANDARD_FILE_INCLUDE,
            };

            let entry = format!(
                "{}_{}\0",
                entry.as_str(),
                match target {
                    ShaderTarget::Vertex => "vertex",
                    ShaderTarget::Fragment => "fragment",
                }
            );
            let target = match target {
                ShaderTarget::Vertex => "vs_4_1\0",
                ShaderTarget::Fragment => "ps_4_1\0",
            };

            let mut compile_blob = None;
            let mut error_blob = None;
            let shader_path = std::path::PathBuf::from(env!("CARGO_MANIFEST_DIR"))
                .join("src/shaders.hlsl")
                .canonicalize()?;

            let entry_point = PCSTR::from_raw(entry.as_ptr());
            let target_cstr = PCSTR::from_raw(target.as_ptr());

            // really dirty trick because winapi bindings are unhappy otherwise
            let include_handler = &std::mem::transmute::<usize, ID3DInclude>(
                D3D_COMPILE_STANDARD_FILE_INCLUDE as usize,
            );

            let ret = D3DCompileFromFile(
                &HSTRING::from(shader_path.to_str().unwrap()),
                None,
                include_handler,
                entry_point,
                target_cstr,
                D3DCOMPILE_DEBUG | D3DCOMPILE_SKIP_OPTIMIZATION,
                0,
                &mut compile_blob,
                Some(&mut error_blob),
            );
            if ret.is_err() {
                let Some(error_blob) = error_blob else {
                    return Err(anyhow::anyhow!("{ret:?}"));
                };

                let error_string =
                    std::ffi::CStr::from_ptr(error_blob.GetBufferPointer() as *const i8)
                        .to_string_lossy();
                log::error!("Shader compile error: {}", error_string);
                return Err(anyhow::anyhow!("Compile error: {}", error_string));
            }
            Ok(compile_blob.unwrap())
        }
    }

    #[cfg(not(debug_assertions))]
    include!(concat!(env!("OUT_DIR"), "/shaders_bytes.rs"));

    #[cfg(debug_assertions)]
    impl ShaderModule {
        pub fn as_str(self) -> &'static str {
            match self {
                ShaderModule::Quad => "quad",
                ShaderModule::Shadow => "shadow",
                ShaderModule::Underline => "underline",
                ShaderModule::PathRasterization => "path_rasterization",
                ShaderModule::PathSprite => "path_sprite",
                ShaderModule::MonochromeSprite => "monochrome_sprite",
                ShaderModule::SubpixelSprite => "subpixel_sprite",
                ShaderModule::PolychromeSprite => "polychrome_sprite",
                ShaderModule::Surface => "surface",
            }
        }
    }
}

mod nvidia {
    use std::{
        ffi::CStr,
        os::raw::{c_char, c_int, c_uint},
    };

    use anyhow::Result;
    use windows::{Win32::System::LibraryLoader::GetProcAddress, core::s};

    use crate::with_dll_library;

    // https://github.com/NVIDIA/nvapi/blob/7cb76fce2f52de818b3da497af646af1ec16ce27/nvapi_lite_common.h#L180
    const NVAPI_SHORT_STRING_MAX: usize = 64;

    // https://github.com/NVIDIA/nvapi/blob/7cb76fce2f52de818b3da497af646af1ec16ce27/nvapi_lite_common.h#L235
    #[allow(non_camel_case_types)]
    type NvAPI_ShortString = [c_char; NVAPI_SHORT_STRING_MAX];

    // https://github.com/NVIDIA/nvapi/blob/7cb76fce2f52de818b3da497af646af1ec16ce27/nvapi_lite_common.h#L447
    #[allow(non_camel_case_types)]
    type NvAPI_SYS_GetDriverAndBranchVersion_t = unsafe extern "C" fn(
        driver_version: *mut c_uint,
        build_branch_string: *mut NvAPI_ShortString,
    ) -> c_int;

    pub(super) fn get_driver_version() -> Result<String> {
        #[cfg(target_pointer_width = "64")]
        let nvidia_dll_name = s!("nvapi64.dll");
        #[cfg(target_pointer_width = "32")]
        let nvidia_dll_name = s!("nvapi.dll");

        with_dll_library(nvidia_dll_name, |nvidia_dll| unsafe {
            let nvapi_query_addr = GetProcAddress(nvidia_dll, s!("nvapi_QueryInterface"))
                .ok_or_else(|| anyhow::anyhow!("Failed to get nvapi_QueryInterface address"))?;
            let nvapi_query: extern "C" fn(u32) -> *mut () = std::mem::transmute(nvapi_query_addr);

            // https://github.com/NVIDIA/nvapi/blob/7cb76fce2f52de818b3da497af646af1ec16ce27/nvapi_interface.h#L41
            let nvapi_get_driver_version_ptr = nvapi_query(0x2926aaad);
            if nvapi_get_driver_version_ptr.is_null() {
                anyhow::bail!("Failed to get NVIDIA driver version function pointer");
            }
            let nvapi_get_driver_version: NvAPI_SYS_GetDriverAndBranchVersion_t =
                std::mem::transmute(nvapi_get_driver_version_ptr);

            let mut driver_version: c_uint = 0;
            let mut build_branch_string: NvAPI_ShortString = [0; NVAPI_SHORT_STRING_MAX];
            let result = nvapi_get_driver_version(
                &mut driver_version as *mut c_uint,
                &mut build_branch_string as *mut NvAPI_ShortString,
            );

            if result != 0 {
                anyhow::bail!(
                    "Failed to get NVIDIA driver version, error code: {}",
                    result
                );
            }
            let major = driver_version / 100;
            let minor = driver_version % 100;
            let branch_string = CStr::from_ptr(build_branch_string.as_ptr());
            Ok(format!(
                "{}.{} {}",
                major,
                minor,
                branch_string.to_string_lossy()
            ))
        })
    }
}

mod amd {
    use std::os::raw::{c_char, c_int, c_void};

    use anyhow::Result;
    use windows::{Win32::System::LibraryLoader::GetProcAddress, core::s};

    use crate::with_dll_library;

    // https://github.com/GPUOpen-LibrariesAndSDKs/AGS_SDK/blob/5d8812d703d0335741b6f7ffc37838eeb8b967f7/ags_lib/inc/amd_ags.h#L145
    const AGS_CURRENT_VERSION: i32 = (6 << 22) | (3 << 12);

    // https://github.com/GPUOpen-LibrariesAndSDKs/AGS_SDK/blob/5d8812d703d0335741b6f7ffc37838eeb8b967f7/ags_lib/inc/amd_ags.h#L204
    // This is an opaque type, using struct to represent it properly for FFI
    #[repr(C)]
    struct AGSContext {
        _private: [u8; 0],
    }

    #[repr(C)]
    pub struct AGSGPUInfo {
        pub driver_version: *const c_char,
        pub radeon_software_version: *const c_char,
        pub num_devices: c_int,
        pub devices: *mut c_void,
    }

    // https://github.com/GPUOpen-LibrariesAndSDKs/AGS_SDK/blob/5d8812d703d0335741b6f7ffc37838eeb8b967f7/ags_lib/inc/amd_ags.h#L429
    #[allow(non_camel_case_types)]
    type agsInitialize_t = unsafe extern "C" fn(
        version: c_int,
        config: *const c_void,
        context: *mut *mut AGSContext,
        gpu_info: *mut AGSGPUInfo,
    ) -> c_int;

    // https://github.com/GPUOpen-LibrariesAndSDKs/AGS_SDK/blob/5d8812d703d0335741b6f7ffc37838eeb8b967f7/ags_lib/inc/amd_ags.h#L436
    #[allow(non_camel_case_types)]
    type agsDeInitialize_t = unsafe extern "C" fn(context: *mut AGSContext) -> c_int;

    pub(super) fn get_driver_version() -> Result<String> {
        #[cfg(target_pointer_width = "64")]
        let amd_dll_name = s!("amd_ags_x64.dll");
        #[cfg(target_pointer_width = "32")]
        let amd_dll_name = s!("amd_ags_x86.dll");

        with_dll_library(amd_dll_name, |amd_dll| unsafe {
            let ags_initialize_addr = GetProcAddress(amd_dll, s!("agsInitialize"))
                .ok_or_else(|| anyhow::anyhow!("Failed to get agsInitialize address"))?;
            let ags_deinitialize_addr = GetProcAddress(amd_dll, s!("agsDeInitialize"))
                .ok_or_else(|| anyhow::anyhow!("Failed to get agsDeInitialize address"))?;

            let ags_initialize: agsInitialize_t = std::mem::transmute(ags_initialize_addr);
            let ags_deinitialize: agsDeInitialize_t = std::mem::transmute(ags_deinitialize_addr);

            let mut context: *mut AGSContext = std::ptr::null_mut();
            let mut gpu_info: AGSGPUInfo = AGSGPUInfo {
                driver_version: std::ptr::null(),
                radeon_software_version: std::ptr::null(),
                num_devices: 0,
                devices: std::ptr::null_mut(),
            };

            let result = ags_initialize(
                AGS_CURRENT_VERSION,
                std::ptr::null(),
                &mut context,
                &mut gpu_info,
            );
            if result != 0 {
                anyhow::bail!("Failed to initialize AMD AGS, error code: {}", result);
            }

            // Vulkan actually returns this as the driver version
            let software_version = if !gpu_info.radeon_software_version.is_null() {
                std::ffi::CStr::from_ptr(gpu_info.radeon_software_version)
                    .to_string_lossy()
                    .into_owned()
            } else {
                "Unknown Radeon Software Version".to_string()
            };

            let driver_version = if !gpu_info.driver_version.is_null() {
                std::ffi::CStr::from_ptr(gpu_info.driver_version)
                    .to_string_lossy()
                    .into_owned()
            } else {
                "Unknown Radeon Driver Version".to_string()
            };

            ags_deinitialize(context);
            Ok(format!("{} ({})", software_version, driver_version))
        })
    }
}

mod dxgi {
    use windows::{
        Win32::Graphics::Dxgi::{IDXGIAdapter1, IDXGIDevice},
        core::Interface,
    };

    pub(super) fn get_driver_version(adapter: &IDXGIAdapter1) -> anyhow::Result<String> {
        let number = unsafe { adapter.CheckInterfaceSupport(&IDXGIDevice::IID as _) }?;
        Ok(format!(
            "{}.{}.{}.{}",
            number >> 48,
            (number >> 32) & 0xFFFF,
            (number >> 16) & 0xFFFF,
            number & 0xFFFF
        ))
    }
}
