//! D3D11 GPU compositor for Fusion poster-to-background mode (`shaders/fusion.hlsl`).
//!
//! Renders the full-bleed static or motion cover seamlessly blended into the
//! live `BackgroundRenderer` present texture at native window physical
//! resolution, producing a BGRA8 texture directly consumable by GPUI's
//! `register_gpu_surface` without any CPU readback.

#![allow(unsafe_code)]

use std::ffi::c_void;

use anyhow::{Context, Result};
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_READ, D3D11_CULL_NONE,
    D3D11_FILL_SOLID, D3D11_FILTER_MIN_MAG_MIP_LINEAR, D3D11_MAP_FLAG_DO_NOT_WAIT, D3D11_MAP_READ,
    D3D11_MAPPED_SUBRESOURCE, D3D11_RASTERIZER_DESC, D3D11_SAMPLER_DESC, D3D11_SUBRESOURCE_DATA,
    D3D11_TEXTURE2D_DESC, D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_USAGE_DEFAULT, D3D11_USAGE_IMMUTABLE,
    D3D11_USAGE_STAGING, D3D11_VIEWPORT, ID3D11BlendState, ID3D11Buffer, ID3D11DepthStencilView,
    ID3D11Device, ID3D11DeviceContext, ID3D11PixelShader, ID3D11RasterizerState,
    ID3D11RenderTargetView, ID3D11SamplerState, ID3D11ShaderResourceView, ID3D11Texture2D,
    ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC,
};

use super::artwork::RgbaImage;
use super::fusion::{PosterBlendParams, VIDEO_SAMPLE_DIM, analyze_cover_luma};

#[cfg(oly_precompiled_shaders)]
struct FusionBytecode;

#[cfg(oly_precompiled_shaders)]
impl FusionBytecode {
    const VS: &'static [u8] = include_bytes!(concat!(env!("OUT_DIR"), "/fusion_vs.dxbc"));
    const PS: &'static [u8] = include_bytes!(concat!(env!("OUT_DIR"), "/fusion_ps.dxbc"));
    const COPY_PS: &'static [u8] = include_bytes!(concat!(env!("OUT_DIR"), "/fusion_copy_ps.dxbc"));
}

/// GPU-resident static cover uploaded once per track change.
pub struct StaticCoverTexture {
    texture: ID3D11Texture2D,
    srv: ID3D11ShaderResourceView,
    pub size: (u32, u32),
    pub avg_luma: f32,
    pub bottom_luma: f32,
}

impl StaticCoverTexture {
    pub fn from_rgba(device: &ID3D11Device, img: &RgbaImage) -> Result<Self> {
        let width = img.width.max(1);
        let height = img.height.max(1);
        let (avg_luma, bottom_luma) = analyze_cover_luma(&img.pixels, width, height);
        // Upload in BGRA8 so both HLSL sampling (hardware swizzled to RGB) and
        // GPUI's `register_gpu_surface` share this single GPU texture zero-copy,
        // cutting static cover VRAM and upload cost in half.
        let mut bgra = vec![0u8; img.pixels.len()];
        for (src, dst) in img.pixels.chunks_exact(4).zip(bgra.chunks_exact_mut(4)) {
            dst[0] = src[2];
            dst[1] = src[1];
            dst[2] = src[0];
            dst[3] = src[3];
        }
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_IMMUTABLE,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let init = D3D11_SUBRESOURCE_DATA {
            pSysMem: bgra.as_ptr() as *const c_void,
            SysMemPitch: width * 4,
            SysMemSlicePitch: 0,
        };
        let mut tex = None;
        unsafe {
            device
                .CreateTexture2D(&desc, Some(&init), Some(&mut tex))
                .context("creating fusion static cover texture")?;
        }
        let tex = tex.context("CreateTexture2D returned no static cover texture")?;
        let mut srv = None;
        unsafe {
            device
                .CreateShaderResourceView(&tex, None, Some(&mut srv))
                .context("creating fusion static cover SRV")?;
        }
        let srv = srv.context("CreateShaderResourceView returned no static cover SRV")?;
        Ok(Self {
            texture: tex,
            srv,
            size: (width, height),
            avg_luma,
            bottom_luma,
        })
    }

    /// Snapshots an existing GPU texture (e.g. the last motion cover frame) via a
    /// zero-CPU `CopyResource` so track changes crossfade out of the live motion
    /// frame instead of flashing back to the previous track's static cover.
    pub fn from_texture_copy(
        device: &ID3D11Device,
        context: &ID3D11DeviceContext,
        src: &ID3D11Texture2D,
        avg_luma: f32,
        bottom_luma: f32,
    ) -> Result<Self> {
        let mut src_desc = D3D11_TEXTURE2D_DESC::default();
        unsafe {
            src.GetDesc(&mut src_desc);
        }
        let desc = D3D11_TEXTURE2D_DESC {
            Width: src_desc.Width.max(1),
            Height: src_desc.Height.max(1),
            MipLevels: 1,
            ArraySize: 1,
            Format: src_desc.Format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut tex = None;
        unsafe {
            device
                .CreateTexture2D(&desc, None, Some(&mut tex))
                .context("creating fusion snapshot cover texture")?;
        }
        let tex = tex.context("CreateTexture2D returned no snapshot cover texture")?;
        unsafe {
            context.CopyResource(&tex, src);
        }
        let mut srv = None;
        unsafe {
            device
                .CreateShaderResourceView(&tex, None, Some(&mut srv))
                .context("creating fusion snapshot cover SRV")?;
        }
        let srv = srv.context("CreateShaderResourceView returned no snapshot cover SRV")?;
        Ok(Self {
            texture: tex,
            srv,
            size: (desc.Width, desc.Height),
            avg_luma,
            bottom_luma,
        })
    }

    pub fn texture(&self) -> &ID3D11Texture2D {
        &self.texture
    }

    pub fn srv(&self) -> &ID3D11ShaderResourceView {
        &self.srv
    }
}

/// D3D11 Fusion compositor owning the full-res output target and the 64x64
/// video colour sampler.
pub struct FusionCompositor {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    vs: ID3D11VertexShader,
    ps_blend: ID3D11PixelShader,
    ps_copy: ID3D11PixelShader,
    params_cb: ID3D11Buffer,
    sampler: ID3D11SamplerState,
    raster: ID3D11RasterizerState,

    output_tex: ID3D11Texture2D,
    output_rtv: ID3D11RenderTargetView,
    output_size: (u32, u32),

    sample_tex: ID3D11Texture2D,
    sample_rtv: ID3D11RenderTargetView,
    /// Double-buffered staging textures for non-blocking ping-pong GPU readback
    /// (`D3D11_MAP_FLAG_DO_NOT_WAIT`), eliminating 120ms main-thread GPU stalls.
    sample_staging: [ID3D11Texture2D; 2],
    sample_write_idx: usize,
    sample_pending: [bool; 2],
}

impl FusionCompositor {
    pub fn new(device: ID3D11Device, context: ID3D11DeviceContext, width: u32, height: u32) -> Result<Self> {
        #[cfg(not(oly_precompiled_shaders))]
        let (vs_blob, ps_blob, copy_blob) = (
            crate::d3d::compile_hlsl(
                super::fusion::FUSION_SHADER_SOURCE,
                c"fusion.hlsl",
                "vs_main",
                "vs_4_1",
            )?,
            crate::d3d::compile_hlsl(
                super::fusion::FUSION_SHADER_SOURCE,
                c"fusion.hlsl",
                "ps_poster_blend",
                "ps_4_1",
            )?,
            crate::d3d::compile_hlsl(
                super::fusion::FUSION_SHADER_SOURCE,
                c"fusion.hlsl",
                "ps_copy",
                "ps_4_1",
            )?,
        );
        #[cfg(not(oly_precompiled_shaders))]
        let (vs_bc, ps_bc, copy_bc) = (
            crate::d3d::blob_bytes(&vs_blob),
            crate::d3d::blob_bytes(&ps_blob),
            crate::d3d::blob_bytes(&copy_blob),
        );
        #[cfg(oly_precompiled_shaders)]
        let (vs_bc, ps_bc, copy_bc) = (
            FusionBytecode::VS,
            FusionBytecode::PS,
            FusionBytecode::COPY_PS,
        );

        let vs = {
            let mut s = None;
            unsafe {
                device
                    .CreateVertexShader(vs_bc, None, Some(&mut s))
                    .context("creating fusion vertex shader")?;
            }
            s.context("no fusion vertex shader")?
        };
        let ps_blend = {
            let mut s = None;
            unsafe {
                device
                    .CreatePixelShader(ps_bc, None, Some(&mut s))
                    .context("creating fusion pixel shader")?;
            }
            s.context("no fusion pixel shader")?
        };
        let ps_copy = {
            let mut s = None;
            unsafe {
                device
                    .CreatePixelShader(copy_bc, None, Some(&mut s))
                    .context("creating fusion copy pixel shader")?;
            }
            s.context("no fusion copy pixel shader")?
        };

        let params_cb = crate::d3d::create_dynamic_constant_buffer(
            &device,
            std::mem::size_of::<PosterBlendParams>() as u32,
            "fusion constant buffer",
        )?;

        let sampler_desc = D3D11_SAMPLER_DESC {
            Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
            AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
            MipLODBias: 0.0,
            MaxAnisotropy: 1,
            ComparisonFunc: windows::Win32::Graphics::Direct3D11::D3D11_COMPARISON_ALWAYS,
            BorderColor: [0.0; 4],
            MinLOD: 0.0,
            MaxLOD: f32::MAX,
        };
        let sampler = {
            let mut s = None;
            unsafe {
                device
                    .CreateSamplerState(&sampler_desc, Some(&mut s))
                    .context("creating fusion sampler")?;
            }
            s.context("no fusion sampler")?
        };

        let raster_desc = D3D11_RASTERIZER_DESC {
            FillMode: D3D11_FILL_SOLID,
            CullMode: D3D11_CULL_NONE,
            FrontCounterClockwise: false.into(),
            DepthBias: 0,
            DepthBiasClamp: 0.0,
            SlopeScaledDepthBias: 0.0,
            DepthClipEnable: true.into(),
            ScissorEnable: false.into(),
            MultisampleEnable: false.into(),
            AntialiasedLineEnable: false.into(),
        };
        let raster = {
            let mut r = None;
            unsafe {
                device
                    .CreateRasterizerState(&raster_desc, Some(&mut r))
                    .context("creating fusion rasterizer")?;
            }
            r.context("no fusion rasterizer")?
        };

        let w = width.max(1);
        let h = height.max(1);
        let (output_tex, output_rtv) = create_output_bgra8(&device, w, h)?;

        let sample_desc = D3D11_TEXTURE2D_DESC {
            Width: VIDEO_SAMPLE_DIM,
            Height: VIDEO_SAMPLE_DIM,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R8G8B8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET | D3D11_BIND_SHADER_RESOURCE).0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let sample_tex = {
            let mut t = None;
            unsafe {
                device
                    .CreateTexture2D(&sample_desc, None, Some(&mut t))
                    .context("creating 64x64 video sample RT")?;
            }
            t.context("no video sample RT")?
        };
        let sample_rtv = {
            let mut rtv = None;
            unsafe {
                device
                    .CreateRenderTargetView(&sample_tex, None, Some(&mut rtv))
                    .context("creating 64x64 video sample RTV")?;
            }
            rtv.context("no video sample RTV")?
        };
        let staging_desc = D3D11_TEXTURE2D_DESC {
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            ..sample_desc
        };
        let make_staging = || -> Result<ID3D11Texture2D> {
            let mut t = None;
            unsafe {
                device
                    .CreateTexture2D(&staging_desc, None, Some(&mut t))
                    .context("creating 64x64 video sample staging")?;
            }
            t.context("no video sample staging")
        };
        let sample_staging = [make_staging()?, make_staging()?];

        Ok(Self {
            device,
            context,
            vs,
            ps_blend,
            ps_copy,
            params_cb,
            sampler,
            raster,
            output_tex,
            output_rtv,
            output_size: (w, h),
            sample_tex,
            sample_rtv,
            sample_staging,
            sample_write_idx: 0,
            sample_pending: [false, false],
        })
    }

    pub fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        let w = width.max(1);
        let h = height.max(1);
        if (w, h) == self.output_size {
            return Ok(());
        }
        let (tex, rtv) = create_output_bgra8(&self.device, w, h)?;
        self.output_tex = tex;
        self.output_rtv = rtv;
        self.output_size = (w, h);
        Ok(())
    }

    pub fn output_texture(&self) -> &ID3D11Texture2D {
        &self.output_tex
    }

    pub fn output_size(&self) -> (u32, u32) {
        self.output_size
    }

    /// Resets ping-pong async readback state when switching to a new motion clip.
    pub fn reset_video_sampler(&mut self) {
        self.sample_pending = [false, false];
    }

    /// Asynchronously downsamples a live GPU texture (e.g. decoded motion cover frame)
    /// into a 64x64 RGBA8 `RgbaImage` + `(avg_luma, bottom_luma)` via double-buffered
    /// non-blocking `Map(D3D11_MAP_FLAG_DO_NOT_WAIT)`, eliminating main-thread GPU stalls.
    /// Returns `Ok(None)` on the very first prime frame or while the previous copy is
    /// still in flight on the GPU.
    pub fn sample_srv_64x64(
        &mut self,
        srv: &ID3D11ShaderResourceView,
    ) -> Result<Option<(RgbaImage, f32, f32)>> {
        let ctx = &self.context;
        let write_idx = self.sample_write_idx;
        let read_idx = write_idx ^ 1;

        // 1. Read back the previous cycle's staging texture without stalling the CPU.
        let mut ready_sample = None;
        if self.sample_pending[read_idx] {
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            let map_res = unsafe {
                ctx.Map(
                    &self.sample_staging[read_idx],
                    0,
                    D3D11_MAP_READ,
                    D3D11_MAP_FLAG_DO_NOT_WAIT.0 as u32,
                    Some(&mut mapped),
                )
            };
            if map_res.is_ok() {
                self.sample_pending[read_idx] = false;
                let dim = VIDEO_SAMPLE_DIM as usize;
                let mut pixels = vec![0u8; dim * dim * 4];
                let src_ptr = mapped.pData as *const u8;
                let pitch = mapped.RowPitch as usize;
                unsafe {
                    for y in 0..dim {
                        let src_row = std::slice::from_raw_parts(src_ptr.add(y * pitch), dim * 4);
                        let dst_row = &mut pixels[y * dim * 4..(y + 1) * dim * 4];
                        dst_row.copy_from_slice(src_row);
                    }
                    ctx.Unmap(&self.sample_staging[read_idx], 0);
                }
                let (avg_luma, bottom_luma) =
                    analyze_cover_luma(&pixels, VIDEO_SAMPLE_DIM, VIDEO_SAMPLE_DIM);
                ready_sample = Some((
                    RgbaImage {
                        width: VIDEO_SAMPLE_DIM,
                        height: VIDEO_SAMPLE_DIM,
                        pixels,
                    },
                    avg_luma,
                    bottom_luma,
                ));
            }
        }

        // 2. Enqueue a fresh 64x64 downsample + async CopyResource into `write_idx`.
        let state = SavedState::capture(ctx);
        let vp = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: VIDEO_SAMPLE_DIM as f32,
            Height: VIDEO_SAMPLE_DIM as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        unsafe {
            ctx.OMSetRenderTargets(Some(&[Some(self.sample_rtv.clone())]), None);
            ctx.OMSetBlendState(None, None, u32::MAX);
            ctx.RSSetState(&self.raster);
            ctx.RSSetViewports(Some(&[vp]));
            ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            ctx.IASetInputLayout(None);
            ctx.VSSetShader(&self.vs, None);
            ctx.PSSetShader(&self.ps_copy, None);
            ctx.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            ctx.PSSetShaderResources(0, Some(&[Some(srv.clone())]));
            ctx.Draw(4, 0);
            ctx.PSSetShaderResources(0, Some(&[None]));
            ctx.OMSetRenderTargets(None, None);
            ctx.CopyResource(&self.sample_staging[write_idx], &self.sample_tex);
        }
        state.restore(ctx);
        self.sample_pending[write_idx] = true;
        self.sample_write_idx = read_idx;
        Ok(ready_sample)
    }

    /// Renders the Fusion composite into `self.output_tex`.
    pub fn render(
        &self,
        poster_a_srv: &ID3D11ShaderResourceView,
        bg_srv: &ID3D11ShaderResourceView,
        poster_b_srv: Option<&ID3D11ShaderResourceView>,
        params: PosterBlendParams,
    ) -> Result<()> {
        let bytes = params.to_bytes();
        crate::d3d::upload_dynamic_cbuffer(&self.context, &self.params_cb, &bytes)?;

        let ctx = &self.context;
        let state = SavedState::capture(ctx);
        let (w, h) = self.output_size;
        let vp = D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: w as f32,
            Height: h as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        };
        let b_srv = poster_b_srv.unwrap_or(poster_a_srv);
        unsafe {
            ctx.OMSetRenderTargets(Some(&[Some(self.output_rtv.clone())]), None);
            ctx.OMSetBlendState(None, None, u32::MAX);
            ctx.RSSetState(&self.raster);
            ctx.RSSetViewports(Some(&[vp]));
            ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            ctx.IASetInputLayout(None);
            ctx.VSSetShader(&self.vs, None);
            ctx.PSSetShader(&self.ps_blend, None);
            ctx.PSSetConstantBuffers(1, Some(&[Some(self.params_cb.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(poster_a_srv.clone()),
                    Some(bg_srv.clone()),
                    Some(b_srv.clone()),
                ]),
            );
            ctx.Draw(4, 0);
            ctx.PSSetShaderResources(0, Some(&[None, None, None]));
        }
        state.restore(ctx);
        Ok(())
    }
}

fn create_output_bgra8(
    device: &ID3D11Device,
    width: u32,
    height: u32,
) -> Result<(ID3D11Texture2D, ID3D11RenderTargetView)> {
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_B8G8R8A8_UNORM,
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
            .context("creating fusion output texture")?;
    }
    let tex = tex.context("no fusion output texture")?;
    let mut rtv = None;
    unsafe {
        device
            .CreateRenderTargetView(&tex, None, Some(&mut rtv))
            .context("creating fusion output RTV")?;
    }
    Ok((tex, rtv.context("no fusion output RTV")?))
}

struct SavedState {
    rtv: [Option<ID3D11RenderTargetView>; 1],
    depth: Option<ID3D11DepthStencilView>,
    viewports: [D3D11_VIEWPORT; 16],
    vp_count: u32,
    srvs: [Option<ID3D11ShaderResourceView>; 3],
    blend: Option<ID3D11BlendState>,
    blend_factor: [f32; 4],
    sample_mask: u32,
    raster: Option<ID3D11RasterizerState>,
    input_layout: Option<windows::Win32::Graphics::Direct3D11::ID3D11InputLayout>,
}

impl SavedState {
    fn capture(ctx: &ID3D11DeviceContext) -> Self {
        let mut rtv: [Option<ID3D11RenderTargetView>; 1] = [None];
        let mut depth: Option<ID3D11DepthStencilView> = None;
        let mut viewports = [D3D11_VIEWPORT::default(); 16];
        let mut vp_count: u32 = 16;
        let mut srvs: [Option<ID3D11ShaderResourceView>; 3] = [None, None, None];
        let mut blend: Option<ID3D11BlendState> = None;
        let mut blend_factor = [0.0f32; 4];
        let mut sample_mask = 0u32;
        let (raster, input_layout) = unsafe {
            ctx.OMGetRenderTargets(Some(&mut rtv), Some(&mut depth));
            ctx.OMGetBlendState(Some(&mut blend), Some(&mut blend_factor), Some(&mut sample_mask));
            let raster = ctx.RSGetState().ok();
            let input_layout = ctx.IAGetInputLayout().ok();
            ctx.RSGetViewports(&mut vp_count, Some(viewports.as_mut_ptr()));
            ctx.PSGetShaderResources(0, Some(&mut srvs));
            (raster, input_layout)
        };
        Self {
            rtv,
            depth,
            viewports,
            vp_count,
            srvs,
            blend,
            blend_factor,
            sample_mask,
            raster,
            input_layout,
        }
    }

    fn restore(self, ctx: &ID3D11DeviceContext) {
        unsafe {
            ctx.PSSetShaderResources(0, Some(&self.srvs));
            ctx.IASetInputLayout(self.input_layout.as_ref());
            ctx.RSSetState(self.raster.as_ref());
            ctx.OMSetBlendState(self.blend.as_ref(), Some(&self.blend_factor), self.sample_mask);
            ctx.RSSetViewports(Some(&self.viewports[..self.vp_count as usize]));
            ctx.OMSetRenderTargets(Some(&self.rtv), self.depth.as_ref());
        }
    }
}
