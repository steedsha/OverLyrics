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
    D3D11_VIEWPORT, ID3D11Buffer, ID3D11Device, ID3D11DeviceContext, ID3D11PixelShader,
    ID3D11RasterizerState, ID3D11RenderTargetView, ID3D11SamplerState, ID3D11ShaderResourceView,
    ID3D11Texture2D, ID3D11VertexShader,
};

use super::extension::{EXT_FIELD_H, EXT_FIELD_W, ExtensionAnalysis};
use super::fusion::PosterBlendParams;

mod support;

pub use support::{StaticCoverTexture, VideoFrameSampler};
use support::{
    SavedState, create_linear_clamp_sampler, create_output_target, create_rgba32f_srv,
    create_rt_srv_rgba16f, create_solid_nocull_rasterizer,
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
const EXT_V_MID_W: u32 = 96;
const EXT_V_MID_H: u32 = 160;
const EXT_V_DEEP_W: u32 = 36;
const EXT_V_DEEP_H: u32 = 60;

/// D3D11 Fusion compositor owning the full-res output target, seamless extension
/// field/seam LUT textures, medium optical bokeh target, and portrait glass targets.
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

    ext_field_tex: ID3D11Texture2D,
    ext_field_srv: ID3D11ShaderResourceView,
    seam_lut_tex: ID3D11Texture2D,
    seam_lut_srv: ID3D11ShaderResourceView,
    left_edge_tex: ID3D11Texture2D,
    left_edge_srv: ID3D11ShaderResourceView,
    has_extension: bool,
    blend_scratch: Vec<[f32; 4]>,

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
        let (ext_field_tex, ext_field_srv) =
            create_rgba32f_srv(&device, EXT_FIELD_W as u32, EXT_FIELD_H as u32)?;
        let (seam_lut_tex, seam_lut_srv) = create_rgba32f_srv(&device, EXT_FIELD_H as u32, 1)?;
        let (left_edge_tex, left_edge_srv) = create_rgba32f_srv(&device, EXT_FIELD_H as u32, 1)?;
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
            ext_field_tex,
            ext_field_srv,
            seam_lut_tex,
            seam_lut_srv,
            left_edge_tex,
            left_edge_srv,
            has_extension: false,
            blend_scratch: vec![[0.0; 4]; EXT_FIELD_W * EXT_FIELD_H],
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

    pub fn has_extension(&self) -> bool {
        self.has_extension
    }

    pub fn upload_extension(&mut self, ext: &ExtensionAnalysis) {
        if ext.field.len() < EXT_FIELD_W * EXT_FIELD_H {
            return;
        }
        unsafe {
            self.context.UpdateSubresource(
                &self.ext_field_tex,
                0,
                None,
                ext.field.as_ptr() as *const c_void,
                (EXT_FIELD_W * 16) as u32,
                0,
            );
            self.context.UpdateSubresource(
                &self.seam_lut_tex,
                0,
                None,
                ext.seam_lut.as_ptr() as *const c_void,
                (EXT_FIELD_H * 16) as u32,
                0,
            );
            self.context.UpdateSubresource(
                &self.left_edge_tex,
                0,
                None,
                ext.left_edge_rgb.as_ptr() as *const c_void,
                (EXT_FIELD_H * 16) as u32,
                0,
            );
        }
        self.has_extension = true;
    }

    pub fn upload_extension_blended(
        &mut self,
        a: &ExtensionAnalysis,
        b: &ExtensionAnalysis,
        alpha: f32,
    ) {
        let t = alpha.clamp(0.0, 1.0);
        if t <= 0.0005 {
            self.upload_extension(a);
            return;
        }
        if t >= 0.9995 {
            self.upload_extension(b);
            return;
        }
        if a.field.len() < EXT_FIELD_W * EXT_FIELD_H || b.field.len() < EXT_FIELD_W * EXT_FIELD_H {
            return;
        }
        if self.blend_scratch.len() != EXT_FIELD_W * EXT_FIELD_H {
            self.blend_scratch.resize(EXT_FIELD_W * EXT_FIELD_H, [0.0; 4]);
        }
        for (dst, (pa, pb)) in self
            .blend_scratch
            .iter_mut()
            .zip(a.field.iter().zip(b.field.iter()))
        {
            for ch in 0..4 {
                dst[ch] = pa[ch] + (pb[ch] - pa[ch]) * t;
            }
        }
        let mut lut = [[0.0f32; 4]; EXT_FIELD_H];
        let mut left = [[0.0f32; 4]; EXT_FIELD_H];
        for r in 0..EXT_FIELD_H {
            for ch in 0..4 {
                lut[r][ch] = a.seam_lut[r][ch] + (b.seam_lut[r][ch] - a.seam_lut[r][ch]) * t;
                left[r][ch] =
                    a.left_edge_rgb[r][ch] + (b.left_edge_rgb[r][ch] - a.left_edge_rgb[r][ch]) * t;
            }
        }
        unsafe {
            self.context.UpdateSubresource(
                &self.ext_field_tex,
                0,
                None,
                self.blend_scratch.as_ptr() as *const c_void,
                (EXT_FIELD_W * 16) as u32,
                0,
            );
            self.context.UpdateSubresource(
                &self.seam_lut_tex,
                0,
                None,
                lut.as_ptr() as *const c_void,
                (EXT_FIELD_H * 16) as u32,
                0,
            );
            self.context.UpdateSubresource(
                &self.left_edge_tex,
                0,
                None,
                left.as_ptr() as *const c_void,
                (EXT_FIELD_H * 16) as u32,
                0,
            );
        }
        self.has_extension = true;
    }

    /// Renders the Fusion composite into `self.output_tex`.
    pub fn render(
        &self,
        poster_a_srv: &ID3D11ShaderResourceView,
        bg_srv: &ID3D11ShaderResourceView,
        poster_b_srv: Option<&ID3D11ShaderResourceView>,
        mut params: PosterBlendParams,
    ) -> Result<()> {
        let is_vertical = params.layout[0] < 0.0;
        let run_landscape_bokeh = !is_vertical && params.ext_style[3] > 0.5 && self.has_extension;
        if !is_vertical && !self.has_extension {
            params.ext_style[3] = 0.0;
        }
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
        unsafe {
            ctx.OMSetBlendState(None, None, u32::MAX);
            ctx.RSSetState(&self.raster);
            ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            ctx.IASetInputLayout(None);
            ctx.VSSetShader(&self.vs, None);
            ctx.PSSetConstantBuffers(1, Some(&[Some(self.params_cb.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));

            if is_vertical || run_landscape_bokeh {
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
                    // Passes 5-9 (36x60): frosted glass bokeh -> v_deep_b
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
                    // Pass 1 (192x108): aligned cover without fold-back -> blur_a
                    ctx.RSSetViewports(Some(&[full_vp]));
                    ctx.OMSetRenderTargets(Some(&[Some(self.ext_blur_a_rtv.clone())]), None);
                    ctx.PSSetShader(&self.ps_ext_prep, None);
                    ctx.PSSetShaderResources(
                        0,
                        Some(&[Some(poster_a_srv.clone()), None, Some(b_srv.clone())]),
                    );
                    ctx.Draw(4, 0);
                    // Passes 2-3 (192x108): gentle ~12px optical bokeh bridge for cluttered seams -> blur_a
                    ctx.PSSetShaderResources(0, Some(&[None, None, None]));
                    ctx.OMSetRenderTargets(Some(&[Some(self.ext_blur_b_rtv.clone())]), None);
                    ctx.PSSetShader(&self.ps_ext_blur_h, None);
                    ctx.PSSetShaderResources(0, Some(&[Some(self.ext_blur_a_srv.clone())]));
                    ctx.Draw(4, 0);
                    ctx.PSSetShaderResources(0, Some(&[None]));
                    ctx.OMSetRenderTargets(Some(&[Some(self.ext_blur_a_rtv.clone())]), None);
                    ctx.PSSetShader(&self.ps_ext_blur_v, None);
                    ctx.PSSetShaderResources(0, Some(&[Some(self.ext_blur_b_srv.clone())]));
                    ctx.Draw(4, 0);
                    ctx.PSSetShaderResources(0, Some(&[None]));
                }
            }

            let (ext_deep_srv, ext_mid_srv) = if is_vertical {
                (&self.ext_v_deep_b_srv, &self.ext_v_mid_a_srv)
            } else {
                (&self.ext_field_srv, &self.ext_blur_a_srv)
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
                    Some(self.seam_lut_srv.clone()),
                    Some(self.left_edge_srv.clone()),
                ]),
            );
            ctx.Draw(4, 0);
            ctx.PSSetShaderResources(0, Some(&[None, None, None, None, None, None, None]));
        }
        state.restore(ctx);
        Ok(())
    }
}

#[cfg(all(test, target_os = "windows"))]
mod tests {
    use super::*;
    use crate::background::artwork::RgbaImage;
    use crate::background::extension::analyze_extension;
    use windows::Win32::Foundation::HMODULE;
    use windows::Win32::Graphics::Direct3D::{
        D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP, D3D_FEATURE_LEVEL_10_1,
        D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
    };
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_MAP_READ,
        D3D11_MAPPED_SUBRESOURCE, D3D11_SDK_VERSION, D3D11_TEXTURE2D_DESC, D3D11_USAGE_STAGING,
        D3D11CreateDevice,
    };
    use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};

    fn create_test_device() -> (ID3D11Device, ID3D11DeviceContext) {
        let levels = [
            D3D_FEATURE_LEVEL_11_1,
            D3D_FEATURE_LEVEL_11_0,
            D3D_FEATURE_LEVEL_10_1,
        ];
        for driver in [D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_WARP] {
            let mut dev = None;
            let mut ctx = None;
            let hr = unsafe {
                D3D11CreateDevice(
                    None,
                    driver,
                    HMODULE::default(),
                    D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                    Some(&levels),
                    D3D11_SDK_VERSION,
                    Some(&mut dev),
                    None,
                    Some(&mut ctx),
                )
            };
            if hr.is_ok() {
                return (dev.unwrap(), ctx.unwrap());
            }
        }
        panic!("D3D11CreateDevice failed on both hardware and WARP");
    }

    fn make_img(w: u32, h: u32, mut f: impl FnMut(u32, u32) -> [u8; 4]) -> RgbaImage {
        let mut px = vec![0u8; (w * h * 4) as usize];
        for y in 0..h {
            for x in 0..w {
                let off = ((y * w + x) * 4) as usize;
                px[off..off + 4].copy_from_slice(&f(x, y));
            }
        }
        RgbaImage::new(w, h, px)
    }

    fn readback_bgra(
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        tex: &ID3D11Texture2D,
        w: u32,
        h: u32,
    ) -> Vec<u8> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_B8G8R8A8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_STAGING,
            BindFlags: 0,
            CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
            MiscFlags: 0,
        };
        let mut staging = None;
        unsafe {
            device
                .CreateTexture2D(&desc, None, Some(&mut staging))
                .expect("staging tex");
            let staging = staging.unwrap();
            ctx.CopyResource(&staging, tex);
            let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
            ctx.Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .expect("map staging");
            let mut out = vec![0u8; (w * h * 4) as usize];
            let src = mapped.pData as *const u8;
            let pitch = mapped.RowPitch as usize;
            for y in 0..h as usize {
                let s = std::slice::from_raw_parts(src.add(y * pitch), w as usize * 4);
                out[y * w as usize * 4..(y + 1) * w as usize * 4].copy_from_slice(s);
            }
            ctx.Unmap(&staging, 0);
            out
        }
    }

    fn pixel_rgb_f32(bgra: &[u8], w: u32, x: u32, y: u32) -> [f32; 3] {
        let off = ((y * w + x) * 4) as usize;
        [
            bgra[off + 2] as f32 / 255.0,
            bgra[off + 1] as f32 / 255.0,
            bgra[off] as f32 / 255.0,
        ]
    }

    fn render_case(
        device: &ID3D11Device,
        ctx: &ID3D11DeviceContext,
        img: &RgbaImage,
        extended_mix: f32,
        center_t: f32,
    ) -> Vec<u8> {
        let (w, h) = (320u32, 180u32);
        let mut comp = FusionCompositor::new(device.clone(), ctx.clone(), w, h).unwrap();
        let cover = StaticCoverTexture::from_rgba(device, ctx, img).unwrap();
        // Dark contrasting `t_bg` texture to prove Extended mode doesn't leak dark bg
        // and Fusion mode properly displays `t_bg`.
        let dark_bg_img = make_img(16, 16, |_, _| [18, 22, 34, 255]);
        let bg_tex = StaticCoverTexture::from_rgba(device, ctx, &dark_bg_img).unwrap();
        let ext = analyze_extension(img);
        comp.upload_extension(&ext);
        let params = PosterBlendParams {
            dims: [w as f32, h as f32, img.width as f32, img.height as f32],
            motion: [0.0, 0.0, 0.0, 0.0],
            blend: [1.0, cover.avg_luma, 0.0, cover.bottom_luma],
            spill: [0.0; 4],
            layout: [0.52, center_t, 0.0, 1.0],
            poster_b_dims: [img.width as f32, img.height as f32, extended_mix, 0.0],
            ext_style: [
                ext.metrics.grain_strength,
                ext.metrics.drift_allowance,
                ext.metrics.edge_inset_x,
                if extended_mix > 0.5 && comp.has_extension() { 1.0 } else { 0.0 },
            ],
        };
        comp.render(cover.srv(), bg_tex.srv(), None, params).unwrap();
        readback_bgra(device, ctx, comp.output_texture(), w, h)
    }

    #[test]
    fn extended_v2_white_black_and_split_horizon_gpu_pixels() {
        let (dev, ctx) = create_test_device();

        // 1. Pure white studio cover (W2): right lyrics zone transitions to warm luminous
        //    Morandi atmosphere (L in [0.30, 0.56], white lyrics friendly) while bottom-left
        //    white paper stays crisp (L > 0.85, zero bot_dissolve smudge).
        let white_studio = make_img(128, 128, |x, y| {
            let dx = x as f32 - 64.0;
            let dy = y as f32 - 70.0;
            if dx * dx + dy * dy < 28.0 * 28.0 {
                [150, 72, 58, 255]
            } else {
                [246, 245, 243, 255]
            }
        });
        let out_w = render_case(&dev, &ctx, &white_studio, 1.0, 0.0);
        let right_px = pixel_rgb_f32(&out_w, 320, 260, 90);
        let bot_left_px = pixel_rgb_f32(&out_w, 320, 40, 160);
        let luma = |c: [f32; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];
        let right_l = luma(right_px);
        assert!(
            (0.30..=0.56).contains(&right_l) && right_px[0] > right_px[2] + 0.04,
            "white studio right lyrics zone should be warm Morandi atmosphere: {right_px:?} (L={right_l})"
        );
        assert!(
            luma(bot_left_px) > 0.85,
            "white studio bottom-left punched by bot_dissolve: {bot_left_px:?}"
        );

        // 2. Pure black + glowing cyan center (Archetype 6): zero cyan fog on right.
        let black_cyan = make_img(128, 128, |x, y| {
            let dx = x as f32 - 60.0;
            let dy = y as f32 - 64.0;
            if dx * dx + dy * dy < 26.0 * 26.0 {
                [60, 235, 225, 255]
            } else {
                [0, 0, 0, 255]
            }
        });
        let out_b = render_case(&dev, &ctx, &black_cyan, 1.0, 0.0);
        let right_b = pixel_rgb_f32(&out_b, 320, 260, 90);
        assert!(
            right_b[0] < 0.03 && right_b[1] < 0.03 && right_b[2] < 0.03,
            "cyan leaked into pure black right side: {right_b:?}"
        );

        // 3. Night sky top + colorful lower edge (Archetype 4): upper-right stays pitch black.
        let split = make_img(128, 128, |x, y| {
            if y < 51 {
                [3, 3, 4, 255]
            } else if x > 92 {
                match (x + y) % 3 {
                    0 => [235, 230, 225, 255],
                    1 => [180, 65, 55, 255],
                    _ => [45, 20, 18, 255],
                }
            } else {
                [215, 110, 145, 255]
            }
        });
        let out_s = render_case(&dev, &ctx, &split, 1.0, 0.0);
        let upper_r = pixel_rgb_f32(&out_s, 320, 260, 25);
        assert!(
            upper_r[0] < 0.04 && upper_r[1] < 0.04 && upper_r[2] < 0.04,
            "lower red/pink bled upward into black night sky: {upper_r:?}"
        );

        // 4. Fusion style (`extended_mix = 0.0`) centered mode uses `t_bg` dark navy wings.
        let out_f = render_case(&dev, &ctx, &white_studio, 0.0, 1.0);
        let wing_f = pixel_rgb_f32(&out_f, 320, 10, 90);
        assert!(
            luma(wing_f) < 0.25,
            "fusionStyle=fusion centered wing should use t_bg (dark navy), got: {wing_f:?}"
        );
    }
}
