//! D3D11 shader compilation, precompiled DXBC loading, blend/raster states,
//! and dynamic constant/structured-instance buffers.

#[cfg(any(test, not(amll_precompiled_shaders)))]
use std::ffi::c_void;

use anyhow::{Context, Result};
#[cfg(any(test, not(amll_precompiled_shaders)))]
use anyhow::anyhow;
#[cfg(any(test, not(amll_precompiled_shaders)))]
use windows::Win32::Graphics::Direct3D::Fxc::{
    D3DCompile, D3DCOMPILE_ENABLE_STRICTNESS, D3DCOMPILE_OPTIMIZATION_LEVEL3,
};
use windows::Win32::Graphics::Direct3D::D3D_SRV_DIMENSION_BUFFER;
#[cfg(any(test, not(amll_precompiled_shaders)))]
use windows::Win32::Graphics::Direct3D::ID3DBlob;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_CONSTANT_BUFFER, D3D11_BIND_SHADER_RESOURCE, D3D11_BLEND_DESC,
    D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_ONE, D3D11_BLEND_OP_ADD, D3D11_BLEND_SRC_ALPHA,
    D3D11_BUFFER_DESC, D3D11_COLOR_WRITE_ENABLE_ALL, D3D11_COMPARISON_NEVER,
    D3D11_CPU_ACCESS_WRITE, D3D11_CULL_NONE, D3D11_FILL_SOLID, D3D11_FILTER_MIN_MAG_MIP_LINEAR,
    D3D11_MAP_WRITE_DISCARD, D3D11_MAPPED_SUBRESOURCE, D3D11_RASTERIZER_DESC,
    D3D11_RENDER_TARGET_BLEND_DESC, D3D11_RESOURCE_MISC_BUFFER_STRUCTURED, D3D11_SAMPLER_DESC,
    D3D11_SHADER_RESOURCE_VIEW_DESC, D3D11_SHADER_RESOURCE_VIEW_DESC_0,
    D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_USAGE_DYNAMIC, ID3D11BlendState, ID3D11Buffer,
    ID3D11Device, ID3D11DeviceContext, ID3D11PixelShader, ID3D11RasterizerState,
    ID3D11SamplerState, ID3D11ShaderResourceView, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_UNKNOWN;
#[cfg(any(test, not(amll_precompiled_shaders)))]
use windows::core::PCSTR;

#[cfg(any(test, not(amll_precompiled_shaders)))]
pub(super) const KAWASE_HLSL: &str = include_str!("../../shaders/kawase_blur.hlsl");
#[cfg(any(test, not(amll_precompiled_shaders)))]
pub(super) const COMPOSITE_HLSL: &str = include_str!("../../shaders/lyric_composite.hlsl");
#[cfg(any(test, not(amll_precompiled_shaders)))]
pub(super) const QUAD_HLSL: &str = include_str!("../../shaders/lyric_quad.hlsl");

#[cfg(amll_precompiled_shaders)]
const VS_FULLSCREEN_DXBC: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/amll_vs_fullscreen.dxbc"));
#[cfg(amll_precompiled_shaders)]
const PS_KAWASE_DOWN_DXBC: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/amll_ps_kawase_down.dxbc"));
#[cfg(amll_precompiled_shaders)]
const PS_KAWASE_UP_DXBC: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/amll_ps_kawase_up.dxbc"));
#[cfg(amll_precompiled_shaders)]
const PS_COMPOSITE_DXBC: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/amll_ps_composite.dxbc"));
#[cfg(amll_precompiled_shaders)]
const VS_QUAD_DXBC: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/amll_vs_quad.dxbc"));
#[cfg(amll_precompiled_shaders)]
const PS_QUAD_DXBC: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/amll_ps_quad.dxbc"));

/// Compiled D3D11 shaders ready for instanced quad + Dual Kawase blur + composite passes.
pub struct ShaderBundle {
    pub vs_fullscreen: ID3D11VertexShader,
    pub ps_kawase_down: ID3D11PixelShader,
    pub ps_kawase_up: ID3D11PixelShader,
    pub ps_composite: ID3D11PixelShader,
    pub vs_quad: ID3D11VertexShader,
    pub ps_quad: ID3D11PixelShader,
}

#[cfg(any(test, not(amll_precompiled_shaders)))]
pub(super) fn compile_hlsl(source: &str, entry: &str, target: &str) -> Result<Vec<u8>> {
    let entry_c = std::ffi::CString::new(entry)?;
    let target_c = std::ffi::CString::new(target)?;
    let mut code: Option<ID3DBlob> = None;
    let mut err: Option<ID3DBlob> = None;
    let hr = unsafe {
        D3DCompile(
            source.as_ptr() as *const c_void,
            source.len(),
            PCSTR::null(),
            None,
            None,
            PCSTR(entry_c.as_ptr() as *const u8),
            PCSTR(target_c.as_ptr() as *const u8),
            D3DCOMPILE_ENABLE_STRICTNESS | D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut code,
            Some(&mut err),
        )
    };
    if let Err(e) = hr {
        let msg = err
            .map(|b| unsafe {
                let slice = std::slice::from_raw_parts(
                    b.GetBufferPointer() as *const u8,
                    b.GetBufferSize(),
                );
                String::from_utf8_lossy(slice).into_owned()
            })
            .unwrap_or_default();
        return Err(anyhow!("D3DCompile({entry}, {target}) failed: {e}: {msg}"));
    }
    let blob = code.ok_or_else(|| anyhow!("D3DCompile returned null bytecode for {entry}"))?;
    let bytes = unsafe {
        std::slice::from_raw_parts(blob.GetBufferPointer() as *const u8, blob.GetBufferSize())
            .to_vec()
    };
    Ok(bytes)
}

/// Compile and validate all built-in HLSL shaders on `device`.
pub fn compile_builtin_shaders(device: &ID3D11Device) -> Result<ShaderBundle> {
    #[cfg(amll_precompiled_shaders)]
    let (vs_bc, down_bc, up_bc, comp_bc, vs_q_bc, ps_q_bc): (
        &[u8],
        &[u8],
        &[u8],
        &[u8],
        &[u8],
        &[u8],
    ) = (
        VS_FULLSCREEN_DXBC,
        PS_KAWASE_DOWN_DXBC,
        PS_KAWASE_UP_DXBC,
        PS_COMPOSITE_DXBC,
        VS_QUAD_DXBC,
        PS_QUAD_DXBC,
    );
    #[cfg(not(amll_precompiled_shaders))]
    let (vs_bc, down_bc, up_bc, comp_bc, vs_q_bc, ps_q_bc) = (
        compile_hlsl(KAWASE_HLSL, "vs_fullscreen", "vs_5_0")?,
        compile_hlsl(KAWASE_HLSL, "ps_kawase_down", "ps_5_0")?,
        compile_hlsl(KAWASE_HLSL, "ps_kawase_up", "ps_5_0")?,
        compile_hlsl(COMPOSITE_HLSL, "ps_composite", "ps_5_0")?,
        compile_hlsl(QUAD_HLSL, "vs_quad", "vs_5_0")?,
        compile_hlsl(QUAD_HLSL, "ps_quad", "ps_5_0")?,
    );

    let mut vs_fullscreen = None;
    let mut ps_kawase_down = None;
    let mut ps_kawase_up = None;
    let mut ps_composite = None;
    let mut vs_quad = None;
    let mut ps_quad = None;
    unsafe {
        device.CreateVertexShader(&vs_bc, None, Some(&mut vs_fullscreen))?;
        device.CreatePixelShader(&down_bc, None, Some(&mut ps_kawase_down))?;
        device.CreatePixelShader(&up_bc, None, Some(&mut ps_kawase_up))?;
        device.CreatePixelShader(&comp_bc, None, Some(&mut ps_composite))?;
        device.CreateVertexShader(&vs_q_bc, None, Some(&mut vs_quad))?;
        device.CreatePixelShader(&ps_q_bc, None, Some(&mut ps_quad))?;
    }
    Ok(ShaderBundle {
        vs_fullscreen: vs_fullscreen.context("CreateVertexShader(fullscreen)")?,
        ps_kawase_down: ps_kawase_down.context("CreatePixelShader(down)")?,
        ps_kawase_up: ps_kawase_up.context("CreatePixelShader(up)")?,
        ps_composite: ps_composite.context("CreatePixelShader(composite)")?,
        vs_quad: vs_quad.context("CreateVertexShader(quad)")?,
        ps_quad: ps_quad.context("CreatePixelShader(quad)")?,
    })
}

/// Alpha encoding of the final `present` texture produced by [`super::LyricSurfaceRenderer::render`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum OutputAlphaMode {
    /// Premultiplied alpha (`rgb = color * alpha`). Ideal for Direct2D `DrawBitmap`
    /// and DXGI premultiplied composition surfaces.
    #[default]
    Premultiplied,
    /// Straight (un-premultiplied) alpha (`rgb = color`). Required when compositing
    /// through a host blend state with `SrcBlend = D3D11_BLEND_SRC_ALPHA` (such as
    /// OverLyrics's GPUI `surface_pipeline`), preventing dark fringes and `alpha^2` dimming.
    Straight,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct BlurParams {
    pub(super) texel_size: [f32; 2],
    pub(super) offset: f32,
    pub(super) _pad: f32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct CompositeParams {
    pub(super) viewport_size: [f32; 2],
    pub(super) edge_feather_px: f32,
    pub(super) bloom_strength: f32,
    pub(super) clear_rgba: [f32; 4],
    pub(super) text_rgb_pad: [f32; 4],
    pub(super) shadow_rgba: [f32; 4],
    pub(super) enable_blur: u32,
    pub(super) has_bloom: u32,
    pub(super) output_straight_alpha: u32,
    pub(super) has_sharp_tex: u32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct QuadGlobals {
    pub(super) viewport_size: [f32; 2],
    pub(super) inv_viewport: [f32; 2],
    pub(super) edge_feather_px: f32,
    pub(super) output_straight: u32,
    pub(super) mask_only: u32,
    pub(super) base_instance: u32,
    pub(super) bottom_fade_inset_px: f32,
    pub(super) enhanced_contrast: f32,
    pub(super) _pad_bot: [f32; 2],
    pub(super) gamma_ratios: [f32; 4],
}

/// DirectWrite polynomial alpha-correction coefficients for single-pass gamma blending
/// on linear `A8_UNORM` coverage (`gamma` clamped to `1.0..=2.2`, linearly interpolated).
pub(super) fn gamma_correction_ratios(gamma: f32) -> [f32; 4] {
    const TABLE: [[f32; 4]; 13] = [
        [0.0000, 0.0000, 0.0000, 0.0000],   // 1.0
        [0.0166, -0.0807, 0.2227, -0.0751], // 1.1
        [0.0350, -0.1760, 0.4325, -0.1370], // 1.2
        [0.0543, -0.2821, 0.6302, -0.1876], // 1.3
        [0.0739, -0.3963, 0.8167, -0.2287], // 1.4
        [0.0933, -0.5161, 0.9926, -0.2616], // 1.5
        [0.1121, -0.6395, 1.1588, -0.2877], // 1.6
        [0.1300, -0.7649, 1.3159, -0.3080], // 1.7
        [0.1469, -0.8911, 1.4644, -0.3234], // 1.8
        [0.1627, -1.0170, 1.6051, -0.3347], // 1.9
        [0.1773, -1.1420, 1.7385, -0.3426], // 2.0
        [0.1908, -1.2652, 1.8650, -0.3476], // 2.1
        [0.2031, -1.3864, 1.9851, -0.3501], // 2.2
    ];
    let pos = (gamma.clamp(1.0, 2.2) - 1.0) * 10.0;
    let lo = (pos.floor() as usize).min(12);
    let hi = (lo + 1).min(12);
    let t = (pos - lo as f32).clamp(0.0, 1.0);
    [
        TABLE[lo][0] + (TABLE[hi][0] - TABLE[lo][0]) * t,
        TABLE[lo][1] + (TABLE[hi][1] - TABLE[lo][1]) * t,
        TABLE[lo][2] + (TABLE[hi][2] - TABLE[lo][2]) * t,
        TABLE[lo][3] + (TABLE[hi][3] - TABLE[lo][3]) * t,
    ]
}

pub(super) const QUAD_MODE_MONO_A8: f32 = 0.0;
pub(super) const QUAD_MODE_COLOR_BGRA: f32 = 1.0;
pub(super) const QUAD_MODE_ROUNDED_PILL: f32 = 2.0;
pub(super) const QUAD_MODE_CIRCLE_DOT: f32 = 3.0;

/// One GPU-instanced lyric quad (112 bytes, 16-byte aligned, matches `QuadInstance` in HLSL).
#[repr(C)]
#[derive(Clone, Copy)]
pub(super) struct QuadInstance {
    pub(super) dst_rect: [f32; 4],
    pub(super) uv_rect: [f32; 4],
    pub(super) xform_row0: [f32; 4],
    pub(super) xform_row1: [f32; 4],
    pub(super) sweep: [f32; 4],
    pub(super) color_mode: [f32; 4],
    pub(super) clip_extra: [f32; 4],
}

pub(super) struct GpuPipeline {
    pub(super) shaders: ShaderBundle,
    pub(super) sampler_linear: ID3D11SamplerState,
    pub(super) rasterizer: ID3D11RasterizerState,
    pub(super) blend_disabled: ID3D11BlendState,
    pub(super) blend_premul: ID3D11BlendState,
    pub(super) blend_straight: ID3D11BlendState,
    pub(super) cb_blur: ID3D11Buffer,
    pub(super) cb_composite: ID3D11Buffer,
    pub(super) cb_quad: ID3D11Buffer,
    instance_buf: ID3D11Buffer,
    instance_srv: ID3D11ShaderResourceView,
    instance_cap: usize,
}

impl GpuPipeline {
    pub(super) fn new(device: &ID3D11Device) -> Result<Self> {
        let shaders = compile_builtin_shaders(device)?;

        let sampler_desc = D3D11_SAMPLER_DESC {
            Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
            ComparisonFunc: D3D11_COMPARISON_NEVER,
            MaxLOD: f32::MAX,
            ..Default::default()
        };
        let mut sampler = None;
        unsafe { device.CreateSamplerState(&sampler_desc, Some(&mut sampler)) }
            .context("CreateSamplerState")?;

        let rast_desc = D3D11_RASTERIZER_DESC {
            FillMode: D3D11_FILL_SOLID,
            CullMode: D3D11_CULL_NONE,
            DepthClipEnable: false.into(),
            ..Default::default()
        };
        let mut rasterizer = None;
        unsafe { device.CreateRasterizerState(&rast_desc, Some(&mut rasterizer)) }
            .context("CreateRasterizerState")?;

        let blend_disabled = create_blend(device, false, D3D11_BLEND_ONE, D3D11_BLEND_ONE)?;
        // Premultiplied SOURCE_OVER (also exact for R8_UNORM mask accumulation where Src.r == Src.a).
        let blend_premul =
            create_blend(device, true, D3D11_BLEND_ONE, D3D11_BLEND_INV_SRC_ALPHA)?;
        // Straight-alpha RGB blend with exact Porter-Duff alpha accumulation (`A_out = As + Ad*(1-As)`).
        let blend_straight =
            create_blend(device, true, D3D11_BLEND_SRC_ALPHA, D3D11_BLEND_INV_SRC_ALPHA)?;

        let cb_blur = create_dynamic_cbuffer(device, std::mem::size_of::<BlurParams>())?;
        let cb_composite = create_dynamic_cbuffer(device, std::mem::size_of::<CompositeParams>())?;
        let cb_quad = create_dynamic_cbuffer(device, std::mem::size_of::<QuadGlobals>())?;

        let initial_cap = 256usize;
        let (instance_buf, instance_srv) = create_instance_buffer(device, initial_cap)?;

        Ok(Self {
            shaders,
            sampler_linear: sampler.context("null sampler")?,
            rasterizer: rasterizer.context("null rasterizer")?,
            blend_disabled,
            blend_premul,
            blend_straight,
            cb_blur,
            cb_composite,
            cb_quad,
            instance_buf,
            instance_srv,
            instance_cap: initial_cap,
        })
    }

    /// Uploads `instances` into the dynamic structured buffer (growing capacity if needed)
    /// and returns its SRV ready to bind at `t0`.
    pub(super) fn upload_instances(
        &mut self,
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        instances: &[QuadInstance],
    ) -> Result<&ID3D11ShaderResourceView> {
        if instances.len() > self.instance_cap {
            let new_cap = instances.len().next_power_of_two().max(256);
            let (buf, srv) = create_instance_buffer(device, new_cap)?;
            self.instance_buf = buf;
            self.instance_srv = srv;
            self.instance_cap = new_cap;
        }
        if !instances.is_empty() {
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            unsafe {
                context
                    .Map(&self.instance_buf, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))
                    .context("Map(instances)")?;
                std::ptr::copy_nonoverlapping(
                    instances.as_ptr() as *const u8,
                    mapped.pData as *mut u8,
                    std::mem::size_of_val(instances),
                );
                context.Unmap(&self.instance_buf, 0);
            }
        }
        Ok(&self.instance_srv)
    }
}

fn create_blend(
    device: &ID3D11Device,
    enable: bool,
    src_color: windows::Win32::Graphics::Direct3D11::D3D11_BLEND,
    dst_color: windows::Win32::Graphics::Direct3D11::D3D11_BLEND,
) -> Result<ID3D11BlendState> {
    let mut desc = D3D11_BLEND_DESC::default();
    desc.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
        BlendEnable: enable.into(),
        SrcBlend: src_color,
        DestBlend: dst_color,
        BlendOp: D3D11_BLEND_OP_ADD,
        SrcBlendAlpha: D3D11_BLEND_ONE,
        DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
        BlendOpAlpha: D3D11_BLEND_OP_ADD,
        RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
    };
    let mut state = None;
    unsafe { device.CreateBlendState(&desc, Some(&mut state)) }.context("CreateBlendState")?;
    state.context("null blend state")
}

fn create_dynamic_cbuffer(device: &ID3D11Device, byte_width: usize) -> Result<ID3D11Buffer> {
    let aligned = ((byte_width + 15) & !15) as u32;
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: aligned,
        Usage: D3D11_USAGE_DYNAMIC,
        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
        ..Default::default()
    };
    let mut buf = None;
    unsafe { device.CreateBuffer(&desc, None, Some(&mut buf)) }.context("CreateBuffer(cbuffer)")?;
    buf.context("null cbuffer")
}

fn create_instance_buffer(
    device: &ID3D11Device,
    capacity: usize,
) -> Result<(ID3D11Buffer, ID3D11ShaderResourceView)> {
    let stride = std::mem::size_of::<QuadInstance>() as u32;
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: stride * capacity as u32,
        Usage: D3D11_USAGE_DYNAMIC,
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
        MiscFlags: D3D11_RESOURCE_MISC_BUFFER_STRUCTURED.0 as u32,
        StructureByteStride: stride,
    };
    let mut buf = None;
    unsafe { device.CreateBuffer(&desc, None, Some(&mut buf)) }.context("CreateBuffer(instances)")?;
    let buf = buf.context("null instance buffer")?;

    let mut srv_desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: DXGI_FORMAT_UNKNOWN,
        ViewDimension: D3D_SRV_DIMENSION_BUFFER,
        Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0::default(),
    };
    srv_desc.Anonymous.Buffer.Anonymous1.FirstElement = 0;
    srv_desc.Anonymous.Buffer.Anonymous2.NumElements = capacity as u32;

    let mut srv = None;
    unsafe { device.CreateShaderResourceView(&buf, Some(&srv_desc), Some(&mut srv)) }
        .context("CreateShaderResourceView(instances)")?;
    Ok((buf, srv.context("null instance srv")?))
}

pub(super) unsafe fn upload_cbuffer<T: Copy>(
    context: &ID3D11DeviceContext,
    buffer: &ID3D11Buffer,
    data: &T,
) -> Result<()> {
    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe {
        context
            .Map(buffer, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))
            .context("Map(cbuffer)")?;
        std::ptr::copy_nonoverlapping(
            data as *const T as *const u8,
            mapped.pData as *mut u8,
            std::mem::size_of::<T>(),
        );
        context.Unmap(buffer, 0);
    }
    Ok(())
}
