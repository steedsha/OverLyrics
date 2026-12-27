//! The D3D11 side of the local glass pass.
//!
//! [`super::composite_glass`] is the software reference: it computes the exact
//! chain (blur → saturate → contrast → tint → rim → shape) that the CSS
//! backdrop-filter stack produces. This module runs the same chain on the GPU
//! as three passes over an intermediate texture:
//!
//! 1. horizontal Gaussian (sigma from the material),
//! 2. vertical Gaussian,
//! 3. composite: saturate → contrast → tint → rim → rounded shape.
//!
//! The panel is drawn into an offscreen RGBA8 texture sized to the *region*
//! (panel + sample margin). Reading the region back and cropping the panel
//! rect yields the same bytes the software reference produces; the parity test
//! (`glass_pass.rs`) does exactly that against `composite_glass` on synthetic
//! scenes.
//!
//! Like the background GPU module, this is one file holding all unsafe calls
//! for the glass pass.

#![allow(unsafe_code)]

use std::ffi::c_void;
use std::sync::{Arc, Mutex, OnceLock, Weak};

use anyhow::{anyhow, Context, Result};
use windows::core::Interface;
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP;
use windows::Win32::Graphics::Direct3D11::{
    ID3D11BlendState, ID3D11Buffer, ID3D11Device, ID3D11DeviceContext,
    ID3D11PixelShader, ID3D11RasterizerState, ID3D11RenderTargetView, ID3D11SamplerState,
    ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11VertexShader,
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BLEND_DESC, D3D11_BLEND_ONE,
    D3D11_BLEND_OP_ADD, D3D11_BLEND_ZERO, D3D11_COLOR_WRITE_ENABLE_ALL,
    D3D11_COMPARISON_ALWAYS, D3D11_CPU_ACCESS_READ,
    D3D11_FILTER_MIN_MAG_MIP_LINEAR, D3D11_MAP_READ,
    D3D11_RENDER_TARGET_BLEND_DESC, D3D11_SAMPLER_DESC,
    D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC, D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_USAGE_DEFAULT,
    D3D11_USAGE_STAGING, D3D11_VIEWPORT,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC,
};

use super::{Material, Rect};

/// The shader source is compiled at runtime with `D3DCompile` (see the module
/// documentation of `background::gpu` for why).
#[cfg(not(oly_precompiled_shaders))]
const SHADER_SRC: &str = include_str!("../../shaders/glass.hlsl");

/// One panel render request: the material, the panel rect in scene px, and the
/// scene capture (already cropped to the region: panel + sample margin,
/// clamped to scene bounds).
pub struct GlassRequest<'a> {
    pub material: &'a Material,
    pub panel: Rect,
    pub region: (u32, u32),
    pub scene: &'a [u8],
}

impl<'a> GlassRequest<'a> {
    /// The expected byte length of `scene`.
    pub fn scene_len(&self) -> usize {
        (self.region.0 * self.region.1 * 4) as usize
    }
}

mod resources;
mod spec;
#[cfg(test)]
mod tests;

use resources::*;
pub use spec::{FigmaGlassSpec, GlassRole, WindowGlassStyle};

/// GPU constants, `#[repr(C)]`, 256 bytes (16 × float4).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct Params {
    region: [f32; 4],
    panel: [f32; 4],
    tint: [f32; 4],
    rim_hi: [f32; 4],
    rim_lo: [f32; 4],
    tuning: [f32; 4],
    pass: [f32; 4],
    liquid: [f32; 4],
    light: [f32; 4],
    figma0: [f32; 4],
    figma1: [f32; 4],
    figma2: [f32; 4],
    figma3: [f32; 4],
    figma4: [f32; 4],
    figma5: [f32; 4],
    figma6: [f32; 4],
}

const PARAMS_BYTES: usize = std::mem::size_of::<Params>();

impl Params {
    fn to_bytes(self) -> [u8; PARAMS_BYTES] {
        let mut out = [0u8; PARAMS_BYTES];
        for (group, slot) in [
            self.region,
            self.panel,
            self.tint,
            self.rim_hi,
            self.rim_lo,
            self.tuning,
            self.pass,
            self.liquid,
            self.light,
            self.figma0,
            self.figma1,
            self.figma2,
            self.figma3,
            self.figma4,
            self.figma5,
            self.figma6,
        ]
        .iter()
        .enumerate()
        {
            for (c, value) in slot.iter().enumerate() {
                out[group * 16 + c * 4..group * 16 + c * 4 + 4]
                    .copy_from_slice(&value.to_le_bytes());
            }
        }
        out
    }
}

/// One intermediate texture with its views.
struct Target {
    _texture: ID3D11Texture2D,
    srv: ID3D11ShaderResourceView,
    rtv: ID3D11RenderTargetView,
}

/// Device-wide immutable shaders and pipeline states shared by every `GlassRenderer`
/// on the same `ID3D11Device`, avoiding per-panel COM shader/state duplication.
struct GlassPipelineCache {
    quad_vs: ID3D11VertexShader,
    glass_ps: ID3D11PixelShader,
    params: ID3D11Buffer,
    sampler: ID3D11SamplerState,
    blend_opaque: ID3D11BlendState,
    raster: ID3D11RasterizerState,
}

// D3D11 immutable shaders/states/buffers created on a device are safe to share across
// panels on that device (synchronized with the immediate context on the render thread).
unsafe impl Send for GlassPipelineCache {}
unsafe impl Sync for GlassPipelineCache {}

fn shared_pipeline_cache(device: &ID3D11Device) -> Result<Arc<GlassPipelineCache>> {
    static CACHE: OnceLock<Mutex<Vec<(usize, Weak<GlassPipelineCache>)>>> = OnceLock::new();
    let key = device.as_raw() as usize;
    let map = CACHE.get_or_init(|| Mutex::new(Vec::new()));
    {
        let mut guard = map.lock().unwrap_or_else(|e| e.into_inner());
        guard.retain(|(_, w)| w.strong_count() > 0);
        if let Some((_, weak)) = guard.iter().find(|(k, _)| *k == key)
            && let Some(hit) = weak.upgrade()
        {
            return Ok(hit);
        }
    }
    let (quad_vs_bytes, glass_ps_bytes) = cached_shader_bytecode()?;
    let mut quad_vs = None;
    unsafe {
        device
            .CreateVertexShader(quad_vs_bytes, None, Some(&mut quad_vs))
            .context("creating the glass vertex shader")?;
    }
    let mut glass_ps = None;
    unsafe {
        device
            .CreatePixelShader(glass_ps_bytes, None, Some(&mut glass_ps))
            .context("creating the glass pixel shader")?;
    }
    let created = Arc::new(GlassPipelineCache {
        quad_vs: quad_vs.context("no glass vertex shader")?,
        glass_ps: glass_ps.context("no glass pixel shader")?,
        params: create_params(device).context("creating the glass constant buffer")?,
        sampler: create_sampler(device).context("creating the glass sampler")?,
        blend_opaque: create_blend(device).context("creating the glass blend state")?,
        raster: create_rasterizer(device).context("creating the glass rasterizer")?,
    });
    let mut guard = map.lock().unwrap_or_else(|e| e.into_inner());
    guard.retain(|(_, w)| w.strong_count() > 0);
    if let Some((_, weak)) = guard.iter().find(|(k, _)| *k == key)
        && let Some(hit) = weak.upgrade()
    {
        return Ok(hit);
    }
    guard.push((key, Arc::downgrade(&created)));
    Ok(created)
}

/// The glass pass renderer. Owns its own D3D11 device when built with
/// [`GlassRenderer::new_own`] (tests, offline QA) or borrows an external one
/// with [`GlassRenderer::from_device`] (the eventual GPUI integration).
pub struct GlassRenderer {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    shared: Arc<GlassPipelineCache>,
    liquid: [f32; 4],
    light: [f32; 4],
    figma: [[f32; 4]; 7],
    /// Region-sized intermediates, recreated when the region size changes.
    /// The two blur intermediates are RGBA16F so the separable kernel is
    /// quantised once (at the composite) exactly like the CPU reference; the
    /// output is RGBA8, the format the caller consumes.
    scratch: [Option<Target>; 2],
    output: Option<(ID3D11Texture2D, ID3D11RenderTargetView)>,
    scratch_size: (u32, u32),
    output_size: (u32, u32),
    scene_cache: Option<(ID3D11Texture2D, ID3D11ShaderResourceView, (u32, u32))>,
    staging_cache: Option<(ID3D11Texture2D, (u32, u32))>,
}

impl Drop for GlassRenderer {
    fn drop(&mut self) {
        // Release the scratch targets before the device goes away.
        self.scratch = [None, None];
        self.output = None;
        self.scene_cache = None;
        self.staging_cache = None;
    }
}

/// Precompiled (or cached) DXBC bytecode for the glass vertex and pixel shaders.
#[cfg(oly_precompiled_shaders)]
fn cached_shader_bytecode() -> Result<(&'static [u8], &'static [u8])> {
    Ok((
        include_bytes!(concat!(env!("OUT_DIR"), "/glass_quad_vs.dxbc")),
        include_bytes!(concat!(env!("OUT_DIR"), "/glass_ps.dxbc")),
    ))
}

#[cfg(not(oly_precompiled_shaders))]
fn cached_shader_bytecode() -> Result<(&'static [u8], &'static [u8])> {
    static BYTECODE: std::sync::OnceLock<std::result::Result<(Vec<u8>, Vec<u8>), String>> =
        std::sync::OnceLock::new();
    let res = BYTECODE.get_or_init(|| {
        let vs = crate::d3d::compile_hlsl(SHADER_SRC, c"glass.hlsl", "quad_vertex", "vs_4_1")
            .map_err(|e| format!("{e:#}"))?;
        let ps = crate::d3d::compile_hlsl(SHADER_SRC, c"glass.hlsl", "glass_fragment", "ps_4_1")
            .map_err(|e| format!("{e:#}"))?;
        Ok((
            crate::d3d::blob_bytes(&vs).to_vec(),
            crate::d3d::blob_bytes(&ps).to_vec(),
        ))
    });
    match res {
        Ok((vs, ps)) => Ok((vs.as_slice(), ps.as_slice())),
        Err(msg) => Err(anyhow!("{msg}")),
    }
}

impl GlassRenderer {
    /// Builds a renderer on its own hardware D3D11 device (tests, QA).
    pub fn new_own() -> Result<Self> {
        let (device, context) = crate::d3d::create_own_device("the glass pass")?;
        Self::from_device_inner(device, context)
    }

    /// Builds a renderer over an existing device/context pair.
    pub fn from_device(device: ID3D11Device, context: ID3D11DeviceContext) -> Result<Self> {
        Self::from_device_inner(device, context)
    }

    fn from_device_inner(device: ID3D11Device, context: ID3D11DeviceContext) -> Result<Self> {
        let shared = shared_pipeline_cache(&device).context("creating the glass pipelines")?;
        Ok(Self {
            device,
            context,
            shared,
            liquid: [0.0, 12.0, 0.0, 1.0],
            light: [0.25, 0.05, 0.0, 0.0],
            figma: [[0.0; 4]; 7],
            scratch: [None, None],
            output: None,
            scratch_size: (0, 0),
            output_size: (0, 0),
            scene_cache: None,
            staging_cache: None,
        })
    }

    /// Drops the two RGBA16F blur scratch targets immediately to reclaim VRAM while idle.
    /// Returns `true` if scratch targets were allocated.
    pub fn release_scratch(&mut self) -> bool {
        let had = self.scratch[0].is_some() || self.scratch[1].is_some();
        self.scratch = [None, None];
        self.scratch_size = (0, 0);
        had
    }

    /// A normalized local light position and its energy.
    pub fn set_light(&mut self, x: f32, y: f32, energy: f32) {
        self.light = [
            x.clamp(-0.25, 1.25),
            y.clamp(-0.25, 1.25),
            energy.clamp(0.0, 1.0),
            self.light[3],
        ];
    }

    /// Selects liquid optical mode (`0` = panel glass, `1` = horizontal selector droplet, `2` = vertical selector droplet).
    pub fn set_lens_mode(&mut self, mode: f32) {
        self.light[3] = mode;
    }

    /// Enables or clears the Figma Liquid Glass physical optical model (scaled by `scale` for DPI).
    pub fn set_figma_glass(&mut self, spec: Option<FigmaGlassSpec>, scale: f32) {
        let Some(s) = spec else {
            self.figma = [[0.0; 4]; 7];
            return;
        };
        let sc = scale.max(0.25);
        self.figma = [
            [1.0, s.corner_smoothing.clamp(0.0, 1.0), s.depth * sc, s.refraction.clamp(0.0, 1.0)],
            [
                s.dispersion.clamp(0.0, 1.0),
                s.splay.clamp(0.0, 1.0),
                s.light_angle_deg.to_radians(),
                s.light_intensity.clamp(0.0, 2.0),
            ],
            [
                s.stroke_weight * sc,
                s.stroke_top_alpha,
                s.stroke_mid_alpha,
                s.stroke_bot_alpha,
            ],
            [
                s.inner_top_y * sc,
                s.inner_top_blur * sc,
                s.inner_top_alpha,
                s.inner_bot_alpha,
            ],
            [
                s.inner_bot_y * sc,
                s.inner_bot_blur * sc,
                s.fill_alpha,
                s.opacity.clamp(0.0, 1.0),
            ],
            [
                s.drop1_y * sc,
                s.drop1_blur * sc,
                s.drop1_alpha,
                s.drop2_alpha,
            ],
            [s.drop2_y * sc, s.drop2_blur * sc, 0.0, 0.0],
        ];
    }

    /// Configure scene refraction in physical pixels. Zero depth keeps the legacy pass.
    pub fn set_liquid(&mut self, depth: f32, band: f32, shine: f32, opacity: f32) {
        self.liquid = [
            depth.clamp(0.0, 24.0),
            band.clamp(1.0, 64.0),
            shine.clamp(0.0, 0.5),
            opacity.clamp(0.0, 1.0),
        ];
    }

    /// Renders one panel. Returns nothing; call [`GlassRenderer::read_output`]
    /// to fetch the composited region.
    pub fn render(&mut self, request: &GlassRequest<'_>) -> Result<()> {
        if request.scene.len() != request.scene_len() {
            return Err(anyhow!(
                "scene capture is {} bytes, expected {} for {:?}",
                request.scene.len(),
                request.scene_len(),
                request.region
            ));
        }
        let scene = self.upload_scene(request)?;
        self.render_source(request, scene.as_ref(), false)
    }

    /// Renders one panel from a texture that already holds the scene capture.
    ///
    /// A live window produces its backdrop as a GPU texture, so a panel can
    /// filter the frame it is drawn over with no CPU readback. `source_bgra`
    /// marks the texture as `B8G8R8A8` (the swap chain's format) so the
    /// composite pass restores channel order before computing luma.
    pub fn render_from_scene_texture(
        &mut self,
        request: &GlassRequest<'_>,
        scene: &ID3D11ShaderResourceView,
        source_bgra: bool,
    ) -> Result<()> {
        self.render_source(request, Some(scene), source_bgra)
    }

    /// Renders one panel into a caller-owned render target.
    ///
    /// A live window composites its panels through the custom-surface pass,
    /// which samples the panel's texture verbatim. That texture lives on the
    /// swap chain's format (`B8G8R8A8`), so the caller owns the target and the
    /// composite pass writes straight into it — no CPU round trip, and no
    /// extra copy from an RGBA8 intermediate.
    pub fn render_from_scene_texture_into(
        &mut self,
        request: &GlassRequest<'_>,
        scene: &ID3D11ShaderResourceView,
        source_bgra: bool,
        output: &ID3D11RenderTargetView,
    ) -> Result<()> {
        self.render_passes(request, Some(scene), source_bgra, Some(output))
    }

    fn render_source(
        &mut self,
        request: &GlassRequest<'_>,
        scene: Option<&ID3D11ShaderResourceView>,
        source_bgra: bool,
    ) -> Result<()> {
        self.render_passes(request, scene, source_bgra, None)
    }

    fn render_passes(
        &mut self,
        request: &GlassRequest<'_>,
        scene: Option<&ID3D11ShaderResourceView>,
        source_bgra: bool,
        output: Option<&ID3D11RenderTargetView>,
    ) -> Result<()> {
        let params = self.params_for(request, 0.0, 1.0);
        // ClearCrystal (frost sigma < 0.35) samples the sharp scene directly in
        // Pass 2 and never reads the blurred scratch, so skip both blur passes.
        // Frosted panels run the separable Gaussian at full native resolution so
        // desktop text and sharp borders never suffer half-res downsampling aliasing.
        let needs_blur = params.tuning[2] >= 0.35;
        let frosted_srv = if needs_blur {
            let blur_size = request.region;
            self.ensure_scratch(blur_size)?;
            // Pass 0: horizontal blur into scratch[0].
            self.run_pass(
                &params,
                blur_size,
                scene,
                &self.scratch[0].as_ref().unwrap().rtv,
            )?;
            // Pass 1: vertical blur into scratch[1].
            let pass1 = Params {
                pass: [0.0, 1.0, 0.0, 1.0],
                ..params
            };
            let scratch0_srv = self.scratch[0].as_ref().unwrap().srv.clone();
            self.run_pass(
                &pass1,
                blur_size,
                Some(&scratch0_srv),
                &self.scratch[1].as_ref().unwrap().rtv,
            )?;
            Some(self.scratch[1].as_ref().unwrap().srv.clone())
        } else {
            // Release both RGBA16F blur scratch targets immediately whenever blur is off
            // (e.g. ClearCrystal), even if the panel region stayed unchanged.
            self.scratch = [None, None];
            self.scratch_size = (0, 0);
            scene.cloned()
        };
        // Pass 2: composite. `pass.w` carries the capture's channel order, which
        // survives the per-channel blur. A caller-supplied target is written
        // directly so a composited window panel needs no extra copy.
        let pass2 = Params {
            pass: [0.0, 0.0, 2.0, if source_bgra { 1.0 } else { 0.0 }],
            ..params
        };
        let owned;
        let output_rtv = match output {
            Some(target) => target,
            None => {
                self.ensure_output(request.region)?;
                owned = self.output.as_ref().unwrap().1.clone();
                &owned
            }
        };
        // The edge lens samples the actual unblurred scene as well as the
        // frosted buffer. It never samples foreground text painted afterward.
        unsafe {
            self.context
                .PSSetShaderResources(1, Some(&[scene.cloned()]));
        }
        let result = self.run_pass(
            &pass2,
            request.region,
            frosted_srv.as_ref(),
            output_rtv,
        );
        unsafe {
            self.context.PSSetShaderResources(1, Some(&[None]));
        }
        result?;
        Ok(())
    }

    /// The composited panel texture, so a caller can composite it directly
    /// instead of reading the region back.
    pub fn output_texture(&self) -> Option<&ID3D11Texture2D> {
        self.output.as_ref().map(|(texture, _)| texture)
    }

    /// Reads the composited region (row 0 at the top) as RGBA8.
    pub fn read_output(&mut self, region: (u32, u32)) -> Result<Vec<u8>> {
        let target = &self
            .output
            .as_ref()
            .context("no rendered output to read")?
            .0;
        let need_new = self
            .staging_cache
            .as_ref()
            .is_none_or(|(_, sz)| *sz != region);
        if need_new {
            let staging = create_staging(&self.device, region.0, region.1)?;
            self.staging_cache = Some((staging, region));
        }
        let staging = &self.staging_cache.as_ref().unwrap().0;
        unsafe {
            self.context.CopyResource(staging, target);
            let mut mapped = Default::default();
            self.context
                .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .context("mapping the glass staging texture")?;
            let mut pixels = vec![0u8; (region.0 * region.1 * 4) as usize];
            for y in 0..region.1 {
                let src = (mapped.pData as *const u8).add((y * mapped.RowPitch) as usize);
                let dst =
                    &mut pixels[(y * region.0 * 4) as usize..((y + 1) * region.0 * 4) as usize];
                std::ptr::copy_nonoverlapping(src, dst.as_mut_ptr(), dst.len());
            }
            self.context.Unmap(staging, 0);
            Ok(pixels)
        }
    }

    /// Uploads the scene capture into a cached region-sized texture (recreated
    /// only when the region size changes) and returns its SRV.
    fn upload_scene(&mut self, request: &GlassRequest<'_>) -> Result<Option<ID3D11ShaderResourceView>> {
        if let Some((texture, view, size)) = self.scene_cache.as_ref()
            && *size == request.region
        {
            unsafe {
                self.context.UpdateSubresource(
                    texture,
                    0,
                    None,
                    request.scene.as_ptr() as *const c_void,
                    request.region.0 * 4,
                    0,
                );
            }
            return Ok(Some(view.clone()));
        }
        let desc = D3D11_TEXTURE2D_DESC {
            Width: request.region.0,
            Height: request.region.1,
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
        let data = D3D11_SUBRESOURCE_DATA {
            pSysMem: request.scene.as_ptr() as *const c_void,
            SysMemPitch: request.region.0 * 4,
            SysMemSlicePitch: 0,
        };
        let mut texture = None;
        unsafe {
            self.device
                .CreateTexture2D(&desc, Some(&data), Some(&mut texture))
                .context("uploading the glass scene capture")?;
        }
        let texture = texture.context("CreateTexture2D returned no scene texture")?;
        let mut view = None;
        unsafe {
            self.device
                .CreateShaderResourceView(&texture, None, Some(&mut view))
                .context("creating the scene SRV")?;
        }
        let view = view.context("no scene SRV")?;
        self.scene_cache = Some((texture, view.clone(), request.region));
        Ok(Some(view))
    }

    fn params_for(&self, request: &GlassRequest<'_>, _elapsed: f64, _opacity: f64) -> Params {
        let material = request.material;
        Params {
            region: [request.region.0 as f32, request.region.1 as f32, 0.0, 0.0],
            panel: [
                request.panel.left as f32,
                request.panel.top as f32,
                request.panel.width as f32,
                request.panel.height as f32,
            ],
            tint: [
                material.tint[0] as f32,
                material.tint[1] as f32,
                material.tint[2] as f32,
                material.tint_opacity as f32,
            ],
            rim_hi: [
                material.rim_hi[0] as f32,
                material.rim_hi[1] as f32,
                material.rim_hi[2] as f32,
                material.rim_hi[3] as f32,
            ],
            rim_lo: [
                material.rim_lo[0] as f32,
                material.rim_lo[1] as f32,
                material.rim_lo[2] as f32,
                material.rim_lo[3] as f32,
            ],
            tuning: [
                material.saturation as f32,
                material.contrast as f32,
                material.blur_sigma() as f32,
                material.radius as f32,
            ],
            pass: [1.0, 0.0, 0.0, 0.0],
            liquid: self.liquid,
            light: self.light,
            figma0: self.figma[0],
            figma1: self.figma[1],
            figma2: self.figma[2],
            figma3: self.figma[3],
            figma4: self.figma[4],
            figma5: self.figma[5],
            figma6: self.figma[6],
        }
    }

    /// Runs one pass into `target`, binding `source`.
    fn run_pass(
        &self,
        params: &Params,
        viewport: (u32, u32),
        source: Option<&ID3D11ShaderResourceView>,
        target: &ID3D11RenderTargetView,
    ) -> Result<()> {
        let (w, h) = viewport;
        unsafe {
            self.context
                .OMSetRenderTargets(Some(&[Some(target.clone())]), None);
            self.context.RSSetViewports(Some(&[D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: w as f32,
                Height: h as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            }]));
            self.context.RSSetState(&self.shared.raster);
            self.context
                .OMSetBlendState(&self.shared.blend_opaque, None, u32::MAX);
            self.upload(params)?;

            self.context.VSSetShader(&self.shared.quad_vs, None);
            self.context.PSSetShader(&self.shared.glass_ps, None);
            self.context
                .IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            if let Some(view) = source {
                self.context
                    .PSSetShaderResources(0, Some(&[Some(view.clone())]));
            }
            self.context
                .PSSetSamplers(0, Some(&[Some(self.shared.sampler.clone())]));
            self.context.Draw(4, 0);
            // Unbind to avoid a feedback loop on the next pass.
            self.context.PSSetShaderResources(0, Some(&[None]));
        }
        Ok(())
    }

    fn upload(&self, params: &Params) -> Result<()> {
        let bytes = params.to_bytes();
        unsafe {
            self.context.UpdateSubresource(
                &self.shared.params,
                0,
                None,
                bytes.as_ptr() as *const c_void,
                0,
                0,
            );
            self.context
                .VSSetConstantBuffers(0, Some(&[Some(self.shared.params.clone())]));
            self.context
                .PSSetConstantBuffers(0, Some(&[Some(self.shared.params.clone())]));
        }
        Ok(())
    }

    fn ensure_output(&mut self, region: (u32, u32)) -> Result<()> {
        if self.output.is_none() || self.output_size != region {
            let (texture, rtv) = create_output_target(&self.device, region.0, region.1)?;
            self.output = Some((texture, rtv));
            self.output_size = region;
        }
        Ok(())
    }

    fn ensure_scratch(&mut self, size: (u32, u32)) -> Result<()> {
        if self.scratch_size != size || self.scratch[0].is_none() || self.scratch[1].is_none() {
            let a = create_target(&self.device, size.0, size.1)?;
            let b = create_target(&self.device, size.0, size.1)?;
            self.scratch = [Some(a), Some(b)];
            self.scratch_size = size;
        }
        Ok(())
    }
}
