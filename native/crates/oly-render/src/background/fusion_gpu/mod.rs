//! D3D11 GPU compositor for Fusion poster-to-background mode (`shaders/fusion.hlsl`).
//!
//! Renders the full-bleed static or motion cover seamlessly blended into the
//! live `BackgroundRenderer` present texture at native window physical
//! resolution, producing a BGRA8 texture directly consumable by GPUI's
//! `register_gpu_surface` without any CPU readback.

#![allow(unsafe_code)]

use anyhow::{Context, Result};
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_VIEWPORT, ID3D11Buffer, ID3D11Device, ID3D11DeviceContext, ID3D11PixelShader,
    ID3D11RasterizerState, ID3D11RenderTargetView, ID3D11SamplerState, ID3D11ShaderResourceView,
    ID3D11Texture2D, ID3D11VertexShader,
};

use super::fusion::PosterBlendParams;

mod support;

pub use support::{StaticCoverTexture, VideoFrameSampler};
use support::{
    SavedState, create_linear_clamp_sampler, create_output_target, create_rt_srv_rgba16f,
    create_solid_nocull_rasterizer,
};

#[cfg(oly_precompiled_shaders)]
pub(super) struct FusionBytecode;

#[cfg(oly_precompiled_shaders)]
impl FusionBytecode {
    pub(super) const VS: &'static [u8] = include_bytes!(concat!(env!("OUT_DIR"), "/fusion_vs.dxbc"));
    pub(super) const PS: &'static [u8] = include_bytes!(concat!(env!("OUT_DIR"), "/fusion_ps.dxbc"));
    pub(super) const COPY_PS: &'static [u8] =
        include_bytes!(concat!(env!("OUT_DIR"), "/fusion_copy_ps.dxbc"));
    pub(super) const EXT_PREP_PS: &'static [u8] =
        include_bytes!(concat!(env!("OUT_DIR"), "/fusion_ext_prep_ps.dxbc"));
    pub(super) const V_GLASS_PREP_PS: &'static [u8] =
        include_bytes!(concat!(env!("OUT_DIR"), "/fusion_v_glass_prep_ps.dxbc"));
    pub(super) const EXT_BLUR_H_PS: &'static [u8] =
        include_bytes!(concat!(env!("OUT_DIR"), "/fusion_ext_blur_h_ps.dxbc"));
    pub(super) const EXT_BLUR_V_PS: &'static [u8] =
        include_bytes!(concat!(env!("OUT_DIR"), "/fusion_ext_blur_v_ps.dxbc"));
}

const EXT_BLUR_W: u32 = 192;
const EXT_BLUR_H: u32 = 108;
const EXT_MID_W: u32 = 48;
const EXT_MID_H: u32 = 27;
const EXT_TINY_W: u32 = 16;
const EXT_TINY_H: u32 = 9;
const EXT_V_MID_W: u32 = 96;
const EXT_V_MID_H: u32 = 160;
const EXT_V_DEEP_W: u32 = 36;
const EXT_V_DEEP_H: u32 = 60;

/// D3D11 Fusion compositor owning the full-res output target and extended blur pyramid.
pub struct FusionCompositor {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    vs: ID3D11VertexShader,
    ps_blend: ID3D11PixelShader,
    ps_ext_prep: ID3D11PixelShader,
    ps_v_glass_prep: ID3D11PixelShader,
    ps_ext_blur_h: ID3D11PixelShader,
    ps_ext_blur_v: ID3D11PixelShader,
    params_cb: ID3D11Buffer,
    sampler: ID3D11SamplerState,
    raster: ID3D11RasterizerState,

    output_tex: ID3D11Texture2D,
    output_rtv: ID3D11RenderTargetView,
    output_size: (u32, u32),
    hdr_16f: bool,

    ext_blur_a_rtv: ID3D11RenderTargetView,
    ext_blur_a_srv: ID3D11ShaderResourceView,
    ext_blur_b_rtv: ID3D11RenderTargetView,
    ext_blur_b_srv: ID3D11ShaderResourceView,
    ext_mid_rtv: ID3D11RenderTargetView,
    ext_mid_srv: ID3D11ShaderResourceView,
    ext_tiny_rtv: ID3D11RenderTargetView,
    ext_tiny_srv: ID3D11ShaderResourceView,
    ext_v_mid_a_rtv: ID3D11RenderTargetView,
    ext_v_mid_a_srv: ID3D11ShaderResourceView,
    ext_v_mid_b_rtv: ID3D11RenderTargetView,
    ext_v_mid_b_srv: ID3D11ShaderResourceView,
    ext_v_deep_a_rtv: ID3D11RenderTargetView,
    ext_v_deep_a_srv: ID3D11ShaderResourceView,
    ext_v_deep_b_rtv: ID3D11RenderTargetView,
    ext_v_deep_b_srv: ID3D11ShaderResourceView,
}

impl FusionCompositor {
    pub fn new(
        device: ID3D11Device,
        context: ID3D11DeviceContext,
        width: u32,
        height: u32,
    ) -> Result<Self> {
        #[cfg(not(oly_precompiled_shaders))]
        let (vs_blob, ps_blob, ext_prep_blob, v_glass_prep_blob, ext_h_blob, ext_v_blob) = (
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
                "ps_ext_prep",
                "ps_4_1",
            )?,
            crate::d3d::compile_hlsl(
                super::fusion::FUSION_SHADER_SOURCE,
                c"fusion.hlsl",
                "ps_v_glass_prep",
                "ps_4_1",
            )?,
            crate::d3d::compile_hlsl(
                super::fusion::FUSION_SHADER_SOURCE,
                c"fusion.hlsl",
                "ps_ext_blur_h",
                "ps_4_1",
            )?,
            crate::d3d::compile_hlsl(
                super::fusion::FUSION_SHADER_SOURCE,
                c"fusion.hlsl",
                "ps_ext_blur_v",
                "ps_4_1",
            )?,
        );
        #[cfg(not(oly_precompiled_shaders))]
        let (vs_bc, ps_bc, ext_prep_bc, v_glass_prep_bc, ext_h_bc, ext_v_bc) = (
            crate::d3d::blob_bytes(&vs_blob),
            crate::d3d::blob_bytes(&ps_blob),
            crate::d3d::blob_bytes(&ext_prep_blob),
            crate::d3d::blob_bytes(&v_glass_prep_blob),
            crate::d3d::blob_bytes(&ext_h_blob),
            crate::d3d::blob_bytes(&ext_v_blob),
        );
        #[cfg(oly_precompiled_shaders)]
        let (vs_bc, ps_bc, ext_prep_bc, v_glass_prep_bc, ext_h_bc, ext_v_bc) = (
            FusionBytecode::VS,
            FusionBytecode::PS,
            FusionBytecode::EXT_PREP_PS,
            FusionBytecode::V_GLASS_PREP_PS,
            FusionBytecode::EXT_BLUR_H_PS,
            FusionBytecode::EXT_BLUR_V_PS,
        );

        let make_ps = |bc: &[u8], label: &str| -> Result<ID3D11PixelShader> {
            let mut s = None;
            unsafe {
                device
                    .CreatePixelShader(bc, None, Some(&mut s))
                    .with_context(|| format!("creating {label}"))?;
            }
            s.with_context(|| format!("no {label}"))
        };
        let vs = {
            let mut s = None;
            unsafe {
                device
                    .CreateVertexShader(vs_bc, None, Some(&mut s))
                    .context("creating fusion vertex shader")?;
            }
            s.context("no fusion vertex shader")?
        };
        let ps_blend = make_ps(ps_bc, "fusion pixel shader")?;
        let ps_ext_prep = make_ps(ext_prep_bc, "fusion ext prep pixel shader")?;
        let ps_v_glass_prep = make_ps(v_glass_prep_bc, "fusion vertical glass prep pixel shader")?;
        let ps_ext_blur_h = make_ps(ext_h_bc, "fusion ext blur H pixel shader")?;
        let ps_ext_blur_v = make_ps(ext_v_bc, "fusion ext blur V pixel shader")?;

        let params_cb = crate::d3d::create_dynamic_constant_buffer(
            &device,
            std::mem::size_of::<PosterBlendParams>() as u32,
            "fusion constant buffer",
        )?;
        let sampler = create_linear_clamp_sampler(&device)?;
        let raster = create_solid_nocull_rasterizer(&device)?;

        let w = width.max(1);
        let h = height.max(1);
        let (output_tex, output_rtv) = create_output_target(&device, w, h, false)?;
        let (_, ext_blur_a_rtv, ext_blur_a_srv) =
            create_rt_srv_rgba16f(&device, EXT_BLUR_W, EXT_BLUR_H)?;
        let (_, ext_blur_b_rtv, ext_blur_b_srv) =
            create_rt_srv_rgba16f(&device, EXT_BLUR_W, EXT_BLUR_H)?;
        let (_, ext_mid_rtv, ext_mid_srv) = create_rt_srv_rgba16f(&device, EXT_MID_W, EXT_MID_H)?;
        let (_, ext_tiny_rtv, ext_tiny_srv) =
            create_rt_srv_rgba16f(&device, EXT_TINY_W, EXT_TINY_H)?;
        let (_, ext_v_mid_a_rtv, ext_v_mid_a_srv) =
            create_rt_srv_rgba16f(&device, EXT_V_MID_W, EXT_V_MID_H)?;
        let (_, ext_v_mid_b_rtv, ext_v_mid_b_srv) =
            create_rt_srv_rgba16f(&device, EXT_V_MID_W, EXT_V_MID_H)?;
        let (_, ext_v_deep_a_rtv, ext_v_deep_a_srv) =
            create_rt_srv_rgba16f(&device, EXT_V_DEEP_W, EXT_V_DEEP_H)?;
        let (_, ext_v_deep_b_rtv, ext_v_deep_b_srv) =
            create_rt_srv_rgba16f(&device, EXT_V_DEEP_W, EXT_V_DEEP_H)?;

        Ok(Self {
            device,
            context,
            vs,
            ps_blend,
            ps_ext_prep,
            ps_v_glass_prep,
            ps_ext_blur_h,
            ps_ext_blur_v,
            params_cb,
            sampler,
            raster,
            output_tex,
            output_rtv,
            output_size: (w, h),
            hdr_16f: false,
            ext_blur_a_rtv,
            ext_blur_a_srv,
            ext_blur_b_rtv,
            ext_blur_b_srv,
            ext_mid_rtv,
            ext_mid_srv,
            ext_tiny_rtv,
            ext_tiny_srv,
            ext_v_mid_a_rtv,
            ext_v_mid_a_srv,
            ext_v_mid_b_rtv,
            ext_v_mid_b_srv,
            ext_v_deep_a_rtv,
            ext_v_deep_a_srv,
            ext_v_deep_b_rtv,
            ext_v_deep_b_srv,
        })
    }

    pub fn set_hdr_precision(&mut self, hdr_16f: bool) -> Result<()> {
        if self.hdr_16f == hdr_16f {
            return Ok(());
        }
        let (w, h) = self.output_size;
        let (tex, rtv) = create_output_target(&self.device, w, h, hdr_16f)?;
        self.output_tex = tex;
        self.output_rtv = rtv;
        self.hdr_16f = hdr_16f;
        Ok(())
    }

    pub fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        let w = width.max(1);
        let h = height.max(1);
        if (w, h) == self.output_size {
            return Ok(());
        }
        let (tex, rtv) = create_output_target(&self.device, w, h, self.hdr_16f)?;
        self.output_tex = tex;
        self.output_rtv = rtv;
        self.output_size = (w, h);
        Ok(())
    }

    /// Grows the Fusion output target in 256px buckets during interactive resizes
    /// or mode transitions so rapid bounds changes never reallocate every frame.
    pub fn resize_bucketed(&mut self, width: u32, height: u32) -> Result<()> {
        let need_w = width.max(1);
        let need_h = height.max(1);
        if self.output_size.0 >= need_w && self.output_size.1 >= need_h {
            return Ok(());
        }
        let alloc_w = need_w.next_multiple_of(256);
        let alloc_h = need_h.next_multiple_of(256);
        self.resize(alloc_w, alloc_h)
    }

    pub fn output_texture(&self) -> &ID3D11Texture2D {
        &self.output_tex
    }

    pub fn output_size(&self) -> (u32, u32) {
        self.output_size
    }

    /// Renders the Fusion composite into `self.output_tex`.
    pub fn render(
        &self,
        poster_a_srv: &ID3D11ShaderResourceView,
        bg_srv: &ID3D11ShaderResourceView,
        poster_b_srv: Option<&ID3D11ShaderResourceView>,
        mut params: PosterBlendParams,
    ) -> Result<()> {
        params.poster_b_dims[3] = if self.hdr_16f { 1.0 } else { 0.0 };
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
        let is_vertical = params.layout[0] < 0.0;
        let use_ext = is_vertical || params.poster_b_dims[2] > 0.001 || params.layout[1] > 0.001;
        unsafe {
            ctx.OMSetBlendState(None, None, u32::MAX);
            ctx.RSSetState(&self.raster);
            ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            ctx.IASetInputLayout(None);
            ctx.VSSetShader(&self.vs, None);
            ctx.PSSetConstantBuffers(1, Some(&[Some(self.params_cb.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));

            if use_ext {
                let mk_vp = |vw: u32, vh: u32| D3D11_VIEWPORT {
                    TopLeftX: 0.0,
                    TopLeftY: 0.0,
                    Width: vw as f32,
                    Height: vh as f32,
                    MinDepth: 0.0,
                    MaxDepth: 1.0,
                };
                if is_vertical {
                    let v_mid_vp = mk_vp(EXT_V_MID_W, EXT_V_MID_H);
                    let v_deep_vp = mk_vp(EXT_V_DEEP_W, EXT_V_DEEP_H);
                    // Pass 1 (96x160): seamless vertical cover extension -> v_mid_a
                    ctx.RSSetViewports(Some(&[v_mid_vp]));
                    ctx.OMSetRenderTargets(Some(&[Some(self.ext_v_mid_a_rtv.clone())]), None);
                    ctx.PSSetShader(&self.ps_ext_prep, None);
                    ctx.PSSetShaderResources(
                        0,
                        Some(&[Some(poster_a_srv.clone()), None, Some(b_srv.clone())]),
                    );
                    ctx.Draw(4, 0);
                    // Passes 2-3 (96x160): isotropic medium optical bokeh -> v_mid_a
                    ctx.PSSetShaderResources(0, Some(&[None, None, None]));
                    ctx.OMSetRenderTargets(Some(&[Some(self.ext_v_mid_b_rtv.clone())]), None);
                    ctx.PSSetShader(&self.ps_ext_blur_h, None);
                    ctx.PSSetShaderResources(0, Some(&[Some(self.ext_v_mid_a_srv.clone())]));
                    ctx.Draw(4, 0);
                    ctx.PSSetShaderResources(0, Some(&[None]));
                    ctx.OMSetRenderTargets(Some(&[Some(self.ext_v_mid_a_rtv.clone())]), None);
                    ctx.PSSetShader(&self.ps_ext_blur_v, None);
                    ctx.PSSetShaderResources(0, Some(&[Some(self.ext_v_mid_b_srv.clone())]));
                    ctx.Draw(4, 0);
                    // Pass 4 (36x60): full-cover reflected interior backdrop -> v_deep_a
                    // Preserves rich highlights & color depth across the entire cover so the
                    // frosted glass stays luminous and translucent rather than flat matte fog.
                    ctx.PSSetShaderResources(0, Some(&[None]));
                    ctx.RSSetViewports(Some(&[v_deep_vp]));
                    ctx.OMSetRenderTargets(Some(&[Some(self.ext_v_deep_a_rtv.clone())]), None);
                    ctx.PSSetShader(&self.ps_v_glass_prep, None);
                    ctx.PSSetShaderResources(
                        0,
                        Some(&[Some(poster_a_srv.clone()), None, Some(b_srv.clone())]),
                    );
                    ctx.Draw(4, 0);
                    ctx.PSSetShaderResources(0, Some(&[None, None, None]));
                    // Passes 5-9 (36x60): 2x H/V + gentle extra H polish softening isolated
                    // center spots while keeping luminous multi-color bokeh pools -> v_deep_b
                    for _ in 0..2 {
                        ctx.OMSetRenderTargets(Some(&[Some(self.ext_v_deep_b_rtv.clone())]), None);
                        ctx.PSSetShader(&self.ps_ext_blur_h, None);
                        ctx.PSSetShaderResources(0, Some(&[Some(self.ext_v_deep_a_srv.clone())]));
                        ctx.Draw(4, 0);
                        ctx.PSSetShaderResources(0, Some(&[None]));
                        ctx.OMSetRenderTargets(Some(&[Some(self.ext_v_deep_a_rtv.clone())]), None);
                        ctx.PSSetShader(&self.ps_ext_blur_v, None);
                        ctx.PSSetShaderResources(0, Some(&[Some(self.ext_v_deep_b_srv.clone())]));
                        ctx.Draw(4, 0);
                        ctx.PSSetShaderResources(0, Some(&[None]));
                    }
                    ctx.OMSetRenderTargets(Some(&[Some(self.ext_v_deep_b_rtv.clone())]), None);
                    ctx.PSSetShader(&self.ps_ext_blur_h, None);
                    ctx.PSSetShaderResources(0, Some(&[Some(self.ext_v_deep_a_srv.clone())]));
                    ctx.Draw(4, 0);
                    ctx.PSSetShaderResources(0, Some(&[None]));
                } else {
                    let full_vp = mk_vp(EXT_BLUR_W, EXT_BLUR_H);
                    let mid_vp = mk_vp(EXT_MID_W, EXT_MID_H);
                    let tiny_vp = mk_vp(EXT_TINY_W, EXT_TINY_H);

                    // Pass 1 (192x108): pre-filtered seamless interior extension -> blur_a
                    ctx.RSSetViewports(Some(&[full_vp]));
                    ctx.OMSetRenderTargets(Some(&[Some(self.ext_blur_a_rtv.clone())]), None);
                    ctx.PSSetShader(&self.ps_ext_prep, None);
                    ctx.PSSetShaderResources(
                        0,
                        Some(&[Some(poster_a_srv.clone()), None, Some(b_srv.clone())]),
                    );
                    ctx.Draw(4, 0);
                    // Pass 2 (48x27): horizontal blur + 4x downsample blur_a -> mid
                    ctx.PSSetShaderResources(0, Some(&[None, None, None]));
                    ctx.RSSetViewports(Some(&[mid_vp]));
                    ctx.OMSetRenderTargets(Some(&[Some(self.ext_mid_rtv.clone())]), None);
                    ctx.PSSetShader(&self.ps_ext_blur_h, None);
                    ctx.PSSetShaderResources(0, Some(&[Some(self.ext_blur_a_srv.clone())]));
                    ctx.Draw(4, 0);
                    // Pass 3 (16x9): vertical blur + 3x downsample mid -> tiny (dissolves stickers/stripes)
                    ctx.PSSetShaderResources(0, Some(&[None]));
                    ctx.RSSetViewports(Some(&[tiny_vp]));
                    ctx.OMSetRenderTargets(Some(&[Some(self.ext_tiny_rtv.clone())]), None);
                    ctx.PSSetShader(&self.ps_ext_blur_v, None);
                    ctx.PSSetShaderResources(0, Some(&[Some(self.ext_mid_srv.clone())]));
                    ctx.Draw(4, 0);
                    // Pass 4 (48x27): horizontal upsample blur tiny -> mid
                    ctx.PSSetShaderResources(0, Some(&[None]));
                    ctx.RSSetViewports(Some(&[mid_vp]));
                    ctx.OMSetRenderTargets(Some(&[Some(self.ext_mid_rtv.clone())]), None);
                    ctx.PSSetShader(&self.ps_ext_blur_h, None);
                    ctx.PSSetShaderResources(0, Some(&[Some(self.ext_tiny_srv.clone())]));
                    ctx.Draw(4, 0);
                    // Pass 5 (192x108): vertical upsample blur mid -> blur_b
                    ctx.PSSetShaderResources(0, Some(&[None]));
                    ctx.RSSetViewports(Some(&[full_vp]));
                    ctx.OMSetRenderTargets(Some(&[Some(self.ext_blur_b_rtv.clone())]), None);
                    ctx.PSSetShader(&self.ps_ext_blur_v, None);
                    ctx.PSSetShaderResources(0, Some(&[Some(self.ext_mid_srv.clone())]));
                    ctx.Draw(4, 0);
                    // Pass 6 (192x108): final horizontal polish blur_b -> blur_a
                    ctx.PSSetShaderResources(0, Some(&[None]));
                    ctx.OMSetRenderTargets(Some(&[Some(self.ext_blur_a_rtv.clone())]), None);
                    ctx.PSSetShader(&self.ps_ext_blur_h, None);
                    ctx.PSSetShaderResources(0, Some(&[Some(self.ext_blur_b_srv.clone())]));
                    ctx.Draw(4, 0);
                    ctx.PSSetShaderResources(0, Some(&[None]));
                }
            }

            let (ext_deep_srv, ext_mid_srv) = if is_vertical {
                (&self.ext_v_deep_b_srv, &self.ext_v_mid_a_srv)
            } else {
                (&self.ext_blur_a_srv, &self.ext_blur_a_srv)
            };
            ctx.OMSetRenderTargets(Some(&[Some(self.output_rtv.clone())]), None);
            ctx.RSSetViewports(Some(&[vp]));
            ctx.PSSetShader(&self.ps_blend, None);
            ctx.PSSetShaderResources(
                0,
                Some(&[
                    Some(poster_a_srv.clone()),
                    Some(bg_srv.clone()),
                    Some(b_srv.clone()),
                    Some(ext_deep_srv.clone()),
                    Some(ext_mid_srv.clone()),
                ]),
            );
            ctx.Draw(4, 0);
            ctx.PSSetShaderResources(0, Some(&[None, None, None, None, None]));
        }
        state.restore(ctx);
        Ok(())
    }
}
