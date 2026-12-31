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
    pub(super) const EXT_BLUR_H_PS: &'static [u8] =
        include_bytes!(concat!(env!("OUT_DIR"), "/fusion_ext_blur_h_ps.dxbc"));
    pub(super) const EXT_BLUR_V_PS: &'static [u8] =
        include_bytes!(concat!(env!("OUT_DIR"), "/fusion_ext_blur_v_ps.dxbc"));
    pub(super) const EXT_AMB_PREP_PS: &'static [u8] =
        include_bytes!(concat!(env!("OUT_DIR"), "/fusion_ext_amb_prep_ps.dxbc"));
    pub(super) const EXT_FIELD_GPU_PS: &'static [u8] =
        include_bytes!(concat!(env!("OUT_DIR"), "/fusion_ext_field_gpu_ps.dxbc"));
    pub(super) const EXT_FIELD_GPU_V_PS: &'static [u8] =
        include_bytes!(concat!(env!("OUT_DIR"), "/fusion_ext_field_gpu_v_ps.dxbc"));
    pub(super) const EXT_TEMPORAL_PS: &'static [u8] =
        include_bytes!(concat!(env!("OUT_DIR"), "/fusion_ext_temporal_ps.dxbc"));
    pub(super) const EXT_LEFT_EDGE_PS: &'static [u8] =
        include_bytes!(concat!(env!("OUT_DIR"), "/fusion_ext_left_edge_ps.dxbc"));
}

const EXT_BLUR_W: u32 = 192;
const EXT_BLUR_H: u32 = 108;
const EXT_AMB_DIM: u32 = 24;
const EXT_V_MID_W: u32 = 96;
const EXT_V_MID_H: u32 = 160;

/// Cache key for static-cover GPU extension passes (Passes 4–11), which depend
/// only on poster textures, seam LUT, and layout — never on `bg_srv` or `g_motion`.
#[derive(Clone, Copy, PartialEq, Eq)]
struct ExtFieldCacheKey {
    poster_a_ptr: usize,
    poster_b_ptr: usize,
    seam_lut_gen: u64,
    dims: [u32; 4],
    poster_b_dims: [u32; 2],
    layout: [u32; 3],
    inset: u32,
    ext_gpu: [u32; 2],
    ext_morandi: [u32; 4],
}

impl ExtFieldCacheKey {
    fn from_params(
        poster_a_ptr: usize,
        poster_b_ptr: usize,
        seam_lut_gen: u64,
        p: &PosterBlendParams,
    ) -> Self {
        Self {
            poster_a_ptr,
            poster_b_ptr,
            seam_lut_gen,
            dims: p.dims.map(f32::to_bits),
            poster_b_dims: [p.poster_b_dims[0].to_bits(), p.poster_b_dims[1].to_bits()],
            layout: [
                p.layout[0].to_bits(),
                p.layout[1].to_bits(),
                p.layout[2].to_bits(),
            ],
            inset: p.ext_style[2].to_bits(),
            ext_gpu: [p.ext_gpu[0].to_bits(), p.ext_gpu[1].to_bits()],
            ext_morandi: p.ext_morandi.map(f32::to_bits),
        }
    }
}

/// D3D11 Fusion compositor owning the full-res output target, zero-latency GPU
/// optical extension field + temporal history (shared by landscape & portrait),
/// static seam LUT hints, and medium optical bokeh targets.
pub struct FusionCompositor {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    vs: ID3D11VertexShader,
    ps_blend: ID3D11PixelShader,
    ps_ext_prep: ID3D11PixelShader,
    ps_ext_blur_h: ID3D11PixelShader,
    ps_ext_blur_v: ID3D11PixelShader,
    ps_ext_amb_prep: ID3D11PixelShader,
    ps_ext_field_gpu: ID3D11PixelShader,
    ps_ext_field_gpu_v: ID3D11PixelShader,
    ps_ext_temporal: ID3D11PixelShader,
    ps_ext_left_edge: ID3D11PixelShader,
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

    ext_amb_a_rtv: ID3D11RenderTargetView,
    ext_amb_a_srv: ID3D11ShaderResourceView,
    ext_amb_b_rtv: ID3D11RenderTargetView,
    ext_amb_b_srv: ID3D11ShaderResourceView,

    ext_gpu_a_tex: ID3D11Texture2D,
    ext_gpu_a_rtv: ID3D11RenderTargetView,
    ext_gpu_a_srv: ID3D11ShaderResourceView,
    ext_gpu_b_tex: ID3D11Texture2D,
    ext_gpu_b_rtv: ID3D11RenderTargetView,
    ext_gpu_b_srv: ID3D11ShaderResourceView,
    ext_gpu_hist_tex: ID3D11Texture2D,
    ext_gpu_hist_srv: ID3D11ShaderResourceView,
    ext_gpu_hist_valid: std::cell::Cell<bool>,
    ext_gpu_hist_vertical: std::cell::Cell<bool>,
    ext_gpu_left_rtv: ID3D11RenderTargetView,
    ext_gpu_left_srv: ID3D11ShaderResourceView,

    seam_lut_tex: ID3D11Texture2D,
    seam_lut_srv: ID3D11ShaderResourceView,
    seam_lut_gen: u64,
    has_extension: bool,
    last_ext_field_key: std::cell::Cell<Option<ExtFieldCacheKey>>,

    ext_v_mid_a_rtv: ID3D11RenderTargetView,
    ext_v_mid_a_srv: ID3D11ShaderResourceView,
    ext_v_mid_b_rtv: ID3D11RenderTargetView,
    ext_v_mid_b_srv: ID3D11ShaderResourceView,
}

impl FusionCompositor {
    pub fn new(
        device: ID3D11Device,
        context: ID3D11DeviceContext,
        width: u32,
        height: u32,
    ) -> Result<Self> {
        #[cfg(not(oly_precompiled_shaders))]
        let (
            vs_blob,
            ps_blob,
            ext_prep_blob,
            ext_h_blob,
            ext_v_blob,
            ext_amb_blob,
            ext_field_blob,
            ext_field_v_blob,
            ext_temp_blob,
            ext_left_blob,
        ) = (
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
                "ps_ext_blur_h",
                "ps_4_1",
            )?,
            crate::d3d::compile_hlsl(
                super::fusion::FUSION_SHADER_SOURCE,
                c"fusion.hlsl",
                "ps_ext_blur_v",
                "ps_4_1",
            )?,
            crate::d3d::compile_hlsl(
                super::fusion::FUSION_SHADER_SOURCE,
                c"fusion.hlsl",
                "ps_ext_amb_prep",
                "ps_4_1",
            )?,
            crate::d3d::compile_hlsl(
                super::fusion::FUSION_SHADER_SOURCE,
                c"fusion.hlsl",
                "ps_ext_field_gpu",
                "ps_4_1",
            )?,
            crate::d3d::compile_hlsl(
                super::fusion::FUSION_SHADER_SOURCE,
                c"fusion.hlsl",
                "ps_ext_field_gpu_v",
                "ps_4_1",
            )?,
            crate::d3d::compile_hlsl(
                super::fusion::FUSION_SHADER_SOURCE,
                c"fusion.hlsl",
                "ps_ext_temporal",
                "ps_4_1",
            )?,
            crate::d3d::compile_hlsl(
                super::fusion::FUSION_SHADER_SOURCE,
                c"fusion.hlsl",
                "ps_ext_left_edge",
                "ps_4_1",
            )?,
        );
        #[cfg(not(oly_precompiled_shaders))]
        let (
            vs_bc,
            ps_bc,
            ext_prep_bc,
            ext_h_bc,
            ext_v_bc,
            ext_amb_bc,
            ext_field_bc,
            ext_field_v_bc,
            ext_temp_bc,
            ext_left_bc,
        ) = (
            crate::d3d::blob_bytes(&vs_blob),
            crate::d3d::blob_bytes(&ps_blob),
            crate::d3d::blob_bytes(&ext_prep_blob),
            crate::d3d::blob_bytes(&ext_h_blob),
            crate::d3d::blob_bytes(&ext_v_blob),
            crate::d3d::blob_bytes(&ext_amb_blob),
            crate::d3d::blob_bytes(&ext_field_blob),
            crate::d3d::blob_bytes(&ext_field_v_blob),
            crate::d3d::blob_bytes(&ext_temp_blob),
            crate::d3d::blob_bytes(&ext_left_blob),
        );
        #[cfg(oly_precompiled_shaders)]
        let (
            vs_bc,
            ps_bc,
            ext_prep_bc,
            ext_h_bc,
            ext_v_bc,
            ext_amb_bc,
            ext_field_bc,
            ext_field_v_bc,
            ext_temp_bc,
            ext_left_bc,
        ) = (
            FusionBytecode::VS,
            FusionBytecode::PS,
            FusionBytecode::EXT_PREP_PS,
            FusionBytecode::EXT_BLUR_H_PS,
            FusionBytecode::EXT_BLUR_V_PS,
            FusionBytecode::EXT_AMB_PREP_PS,
            FusionBytecode::EXT_FIELD_GPU_PS,
            FusionBytecode::EXT_FIELD_GPU_V_PS,
            FusionBytecode::EXT_TEMPORAL_PS,
            FusionBytecode::EXT_LEFT_EDGE_PS,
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
        let ps_ext_blur_h = make_ps(ext_h_bc, "fusion ext blur H pixel shader")?;
        let ps_ext_blur_v = make_ps(ext_v_bc, "fusion ext blur V pixel shader")?;
        let ps_ext_amb_prep = make_ps(ext_amb_bc, "fusion ext ambient prep pixel shader")?;
        let ps_ext_field_gpu = make_ps(ext_field_bc, "fusion ext GPU field pixel shader")?;
        let ps_ext_field_gpu_v = make_ps(ext_field_v_bc, "fusion ext vertical GPU field pixel shader")?;
        let ps_ext_temporal = make_ps(ext_temp_bc, "fusion ext temporal pixel shader")?;
        let ps_ext_left_edge = make_ps(ext_left_bc, "fusion ext left edge pixel shader")?;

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
        let (_, ext_amb_a_rtv, ext_amb_a_srv) =
            create_rt_srv_rgba16f(&device, EXT_AMB_DIM, EXT_AMB_DIM)?;
        let (_, ext_amb_b_rtv, ext_amb_b_srv) =
            create_rt_srv_rgba16f(&device, EXT_AMB_DIM, EXT_AMB_DIM)?;
        let (ext_gpu_a_tex, ext_gpu_a_rtv, ext_gpu_a_srv) =
            create_rt_srv_rgba16f(&device, EXT_FIELD_W as u32, EXT_FIELD_H as u32)?;
        let (ext_gpu_b_tex, ext_gpu_b_rtv, ext_gpu_b_srv) =
            create_rt_srv_rgba16f(&device, EXT_FIELD_W as u32, EXT_FIELD_H as u32)?;
        let (ext_gpu_hist_tex, _, ext_gpu_hist_srv) =
            create_rt_srv_rgba16f(&device, EXT_FIELD_W as u32, EXT_FIELD_H as u32)?;
        let (_, ext_gpu_left_rtv, ext_gpu_left_srv) =
            create_rt_srv_rgba16f(&device, EXT_FIELD_W as u32, EXT_FIELD_H as u32)?;
        let (seam_lut_tex, seam_lut_srv) = create_rgba32f_srv(&device, EXT_FIELD_H as u32, 1)?;
        let default_lut = [[0.0f32, 0.105, 0.0, 0.36]; EXT_FIELD_H];
        unsafe {
            context.UpdateSubresource(
                &seam_lut_tex,
                0,
                None,
                default_lut.as_ptr() as *const c_void,
                (EXT_FIELD_H * 16) as u32,
                0,
            );
        }
        let (_, ext_v_mid_a_rtv, ext_v_mid_a_srv) =
            create_rt_srv_rgba16f(&device, EXT_V_MID_W, EXT_V_MID_H)?;
        let (_, ext_v_mid_b_rtv, ext_v_mid_b_srv) =
            create_rt_srv_rgba16f(&device, EXT_V_MID_W, EXT_V_MID_H)?;

        Ok(Self {
            device,
            context,
            vs,
            ps_blend,
            ps_ext_prep,
            ps_ext_blur_h,
            ps_ext_blur_v,
            ps_ext_amb_prep,
            ps_ext_field_gpu,
            ps_ext_field_gpu_v,
            ps_ext_temporal,
            ps_ext_left_edge,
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
            ext_amb_a_rtv,
            ext_amb_a_srv,
            ext_amb_b_rtv,
            ext_amb_b_srv,
            ext_gpu_a_tex,
            ext_gpu_a_rtv,
            ext_gpu_a_srv,
            ext_gpu_b_tex,
            ext_gpu_b_rtv,
            ext_gpu_b_srv,
            ext_gpu_hist_tex,
            ext_gpu_hist_srv,
            ext_gpu_hist_valid: std::cell::Cell::new(false),
            ext_gpu_hist_vertical: std::cell::Cell::new(false),
            ext_gpu_left_rtv,
            ext_gpu_left_srv,
            seam_lut_tex,
            seam_lut_srv,
            seam_lut_gen: 0,
            has_extension: false,
            last_ext_field_key: std::cell::Cell::new(None),
            ext_v_mid_a_rtv,
            ext_v_mid_a_srv,
            ext_v_mid_b_rtv,
            ext_v_mid_b_srv,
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

    pub fn reset_temporal_history(&self) {
        self.ext_gpu_hist_valid.set(false);
        self.last_ext_field_key.set(None);
    }

    pub fn has_extension(&self) -> bool {
        self.has_extension
    }

    pub fn upload_seam_lut(&mut self, lut: &[[f32; 4]; EXT_FIELD_H]) {
        unsafe {
            self.context.UpdateSubresource(
                &self.seam_lut_tex,
                0,
                None,
                lut.as_ptr() as *const c_void,
                (EXT_FIELD_H * 16) as u32,
                0,
            );
        }
        self.seam_lut_gen = self.seam_lut_gen.wrapping_add(1);
        self.has_extension = true;
        self.last_ext_field_key.set(None);
    }

    pub fn upload_seam_lut_blended(
        &mut self,
        a: &[[f32; 4]; EXT_FIELD_H],
        b: &[[f32; 4]; EXT_FIELD_H],
        alpha: f32,
    ) {
        let t = alpha.clamp(0.0, 1.0);
        if t <= 0.0005 {
            self.upload_seam_lut(a);
            return;
        }
        if t >= 0.9995 {
            self.upload_seam_lut(b);
            return;
        }
        let mut lut = [[0.0f32; 4]; EXT_FIELD_H];
        for r in 0..EXT_FIELD_H {
            for ch in 0..4 {
                lut[r][ch] = a[r][ch] + (b[r][ch] - a[r][ch]) * t;
            }
        }
        self.upload_seam_lut(&lut);
    }

    pub fn upload_extension(&mut self, ext: &ExtensionAnalysis) {
        self.upload_seam_lut(&ext.seam_lut);
    }

    pub fn upload_extension_blended(
        &mut self,
        a: &ExtensionAnalysis,
        b: &ExtensionAnalysis,
        alpha: f32,
    ) {
        self.upload_seam_lut_blended(&a.seam_lut, &b.seam_lut, alpha);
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
        // Reset temporal history cleanly if orientation changed between landscape & portrait.
        let hist_same_orient = self.ext_gpu_hist_valid.get()
            && self.ext_gpu_hist_vertical.get() == is_vertical;
        let use_temporal = hist_same_orient && params.ext_gpu[2].abs() < 0.999;
        if !use_temporal {
            params.ext_gpu[2] = 1.0;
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
        // Static-cover Passes 4–11 depend only on poster textures, seam LUT, and layout
        // (never `bg_srv` or `g_motion`), so cache them across 60 Hz background ticks.
        let static_field_key = if params.ext_gpu[3] <= 0.0005 && !use_temporal {
            use windows::core::Interface;
            Some(ExtFieldCacheKey::from_params(
                poster_a_srv.as_raw() as usize,
                b_srv.as_raw() as usize,
                self.seam_lut_gen,
                &params,
            ))
        } else {
            None
        };
        let reuse_static_field =
            static_field_key.is_some() && self.last_ext_field_key.get() == static_field_key;
        let mut final_gpu_field_is_b = false;
        unsafe {
            ctx.OMSetBlendState(None, None, u32::MAX);
            ctx.RSSetState(&self.raster);
            ctx.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            ctx.IASetInputLayout(None);
            ctx.VSSetShader(&self.vs, None);
            ctx.PSSetConstantBuffers(1, Some(&[Some(self.params_cb.clone())]));
            ctx.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));

            let mk_vp = |vw: u32, vh: u32| D3D11_VIEWPORT {
                    TopLeftX: 0.0,
                    TopLeftY: 0.0,
                    Width: vw as f32,
                    Height: vh as f32,
                    MinDepth: 0.0,
                    MaxDepth: 1.0,
                };
                let (mid_vp, mid_a_rtv, mid_a_srv, mid_b_rtv, mid_b_srv) = if is_vertical {
                    (
                        mk_vp(EXT_V_MID_W, EXT_V_MID_H),
                        &self.ext_v_mid_a_rtv,
                        &self.ext_v_mid_a_srv,
                        &self.ext_v_mid_b_rtv,
                        &self.ext_v_mid_b_srv,
                    )
                } else {
                    (
                        mk_vp(EXT_BLUR_W, EXT_BLUR_H),
                        &self.ext_blur_a_rtv,
                        &self.ext_blur_a_srv,
                        &self.ext_blur_b_rtv,
                        &self.ext_blur_b_srv,
                    )
                };
                let amb_vp = mk_vp(EXT_AMB_DIM, EXT_AMB_DIM);
                let field_vp = mk_vp(EXT_FIELD_W as u32, EXT_FIELD_H as u32);
                let blur_hv = |a_rtv: &ID3D11RenderTargetView,
                               a_srv: &ID3D11ShaderResourceView,
                               b_rtv: &ID3D11RenderTargetView,
                               b_srv: &ID3D11ShaderResourceView| {
                    ctx.OMSetRenderTargets(Some(&[Some(b_rtv.clone())]), None);
                    ctx.PSSetShader(&self.ps_ext_blur_h, None);
                    ctx.PSSetShaderResources(0, Some(&[Some(a_srv.clone())]));
                    ctx.Draw(4, 0);
                    ctx.PSSetShaderResources(0, Some(&[None]));
                    ctx.OMSetRenderTargets(Some(&[Some(a_rtv.clone())]), None);
                    ctx.PSSetShader(&self.ps_ext_blur_v, None);
                    ctx.PSSetShaderResources(0, Some(&[Some(b_srv.clone())]));
                    ctx.Draw(4, 0);
                    ctx.PSSetShaderResources(0, Some(&[None]));
                };

                // Pass 1-3: pixel-aligned medium optical bokeh for Stage 1 lens DoF -> mid_a
                ctx.RSSetViewports(Some(&[mid_vp]));
                ctx.OMSetRenderTargets(Some(&[Some(mid_a_rtv.clone())]), None);
                ctx.PSSetShader(&self.ps_ext_prep, None);
                ctx.PSSetShaderResources(
                    0,
                    Some(&[Some(poster_a_srv.clone()), None, Some(b_srv.clone())]),
                );
                ctx.Draw(4, 0);
                ctx.PSSetShaderResources(0, Some(&[None, None, None]));
                blur_hv(mid_a_rtv, mid_a_srv, mid_b_rtv, mid_b_srv);

                // Pass 4–11: ambient + 2D optical field + temporal + left-edge profile.
                // Skipped when unchanged on a static cover (output already resident in `ext_gpu_a`).
                if !reuse_static_field {
                    // Pass 4-6 (24x24, linear): zero-latency low-frequency cover ambient -> ext_amb_a
                    ctx.RSSetViewports(Some(&[amb_vp]));
                    ctx.OMSetRenderTargets(Some(&[Some(self.ext_amb_a_rtv.clone())]), None);
                    ctx.PSSetShader(&self.ps_ext_amb_prep, None);
                    ctx.PSSetShaderResources(
                        0,
                        Some(&[Some(poster_a_srv.clone()), None, Some(b_srv.clone())]),
                    );
                    ctx.Draw(4, 0);
                    ctx.PSSetShaderResources(0, Some(&[None, None, None]));
                    blur_hv(
                        &self.ext_amb_a_rtv,
                        &self.ext_amb_a_srv,
                        &self.ext_amb_b_rtv,
                        &self.ext_amb_b_srv,
                    );

                    // Pass 7 (64x64, linear): pure GPU zero-latency 2D optical field -> ext_gpu_a
                    ctx.RSSetViewports(Some(&[field_vp]));
                    ctx.OMSetRenderTargets(Some(&[Some(self.ext_gpu_a_rtv.clone())]), None);
                    ctx.PSSetShader(
                        if is_vertical {
                            &self.ps_ext_field_gpu_v
                        } else {
                            &self.ps_ext_field_gpu
                        },
                        None,
                    );
                    ctx.PSSetShaderResources(
                        0,
                        Some(&[
                            Some(poster_a_srv.clone()),
                            None,
                            Some(b_srv.clone()),
                            Some(self.ext_amb_a_srv.clone()),
                            None,
                            Some(self.seam_lut_srv.clone()),
                        ]),
                    );
                    ctx.Draw(4, 0);
                    ctx.PSSetShaderResources(0, Some(&[None, None, None, None, None, None]));

                    // Pass 8-9 (64x64, linear): silky C-inf optical blur H -> V -> ext_gpu_a
                    blur_hv(
                        &self.ext_gpu_a_rtv,
                        &self.ext_gpu_a_srv,
                        &self.ext_gpu_b_rtv,
                        &self.ext_gpu_b_srv,
                    );

                    // Pass 10 (64x64, linear): adaptive beat-locked GPU temporal smoothing -> ext_gpu_b + hist
                    if use_temporal {
                        ctx.OMSetRenderTargets(Some(&[Some(self.ext_gpu_b_rtv.clone())]), None);
                        ctx.PSSetShader(&self.ps_ext_temporal, None);
                        ctx.PSSetShaderResources(
                            0,
                            Some(&[
                                Some(self.ext_gpu_a_srv.clone()),
                                Some(self.ext_gpu_hist_srv.clone()),
                            ]),
                        );
                        ctx.Draw(4, 0);
                        ctx.PSSetShaderResources(0, Some(&[None, None]));
                        ctx.CopyResource(&self.ext_gpu_hist_tex, &self.ext_gpu_b_tex);
                        final_gpu_field_is_b = true;
                    } else {
                        ctx.CopyResource(&self.ext_gpu_hist_tex, &self.ext_gpu_a_tex);
                        self.ext_gpu_hist_valid.set(true);
                        self.ext_gpu_hist_vertical.set(is_vertical);
                    }

                    // Pass 11 (64x64, linear): real-time 2D symmetric left-edge optical field + blur
                    // (Centered landscape only; reuses `ext_gpu_b` as scratch since temporal output
                    // is already persisted in `ext_gpu_hist_tex`).
                    if !is_vertical && params.layout[1] > 0.001 {
                        ctx.RSSetViewports(Some(&[field_vp]));
                        ctx.OMSetRenderTargets(Some(&[Some(self.ext_gpu_left_rtv.clone())]), None);
                        ctx.PSSetShader(&self.ps_ext_left_edge, None);
                        ctx.PSSetShaderResources(
                            0,
                            Some(&[
                                Some(poster_a_srv.clone()),
                                None,
                                Some(b_srv.clone()),
                                Some(self.ext_amb_a_srv.clone()),
                            ]),
                        );
                        ctx.Draw(4, 0);
                        ctx.PSSetShaderResources(0, Some(&[None, None, None, None]));
                        blur_hv(
                            &self.ext_gpu_left_rtv,
                            &self.ext_gpu_left_srv,
                            &self.ext_gpu_b_rtv,
                            &self.ext_gpu_b_srv,
                        );
                    }
                    self.last_ext_field_key.set(static_field_key);
                }

            let ext_deep_srv = if final_gpu_field_is_b {
                &self.ext_gpu_hist_srv
            } else {
                &self.ext_gpu_a_srv
            };
            let ext_mid_srv = if is_vertical {
                &self.ext_v_mid_a_srv
            } else {
                &self.ext_blur_a_srv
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
                    Some(self.ext_gpu_left_srv.clone()),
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
                if extended_mix > 0.5 { 1.0 } else { 0.0 },
            ],
            ext_gpu: [1.0, ext.metrics.uniform_seam_fw, 1.0, 0.0],
            ext_morandi: [
                ext.metrics.morandi_rgb[0],
                ext.metrics.morandi_rgb[1],
                ext.metrics.morandi_rgb[2],
                ext.metrics.white_paper_conf,
            ],
        };
        comp.render(cover.srv(), bg_tex.srv(), None, params).unwrap();
        readback_bgra(device, ctx, comp.output_texture(), w, h)
    }

    #[test]
    fn extended_v4_gpu_solid_brat_white_black_split_and_motion_snap() {
        let (dev, ctx) = create_test_device();
        let luma = |c: [f32; 3]| 0.2126 * c[0] + 0.7152 * c[1] + 0.0722 * c[2];

        // 0. Solid neon brat green (#8ACE00): ZERO darkening wall, 100% seamless from left to right!
        let brat = make_img(128, 128, |x, y| {
            if (40..88).contains(&x) && (52..76).contains(&y) {
                [12, 18, 4, 255]
            } else {
                [138, 206, 0, 255]
            }
        });
        let out_brat = render_case(&dev, &ctx, &brat, 1.0, 0.0);
        let left_brat = pixel_rgb_f32(&out_brat, 320, 20, 90);
        let mid_brat = pixel_rgb_f32(&out_brat, 320, 175, 90);
        let right_brat = pixel_rgb_f32(&out_brat, 320, 280, 90);
        let max_diff = |a: [f32; 3], b: [f32; 3]| {
            (a[0] - b[0]).abs().max((a[1] - b[1]).abs()).max((a[2] - b[2]).abs())
        };
        assert!(
            max_diff(left_brat, mid_brat) < 0.03 && max_diff(left_brat, right_brat) < 0.03,
            "brat solid green had visible seam/darkening: left={left_brat:?} mid={mid_brat:?} right={right_brat:?}"
        );

        // 1. Pure white studio cover: right lyrics zone lands in deep reference Morandi
        //    gallery atmosphere (L ∈ [0.20, 0.36], low chroma) while cover interior white stays crisp.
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
        let mid_left_px = pixel_rgb_f32(&out_w, 320, 24, 90);
        let right_l = luma(right_px);
        let right_ch = right_px[0].max(right_px[1]).max(right_px[2])
            - right_px[0].min(right_px[1]).min(right_px[2]);
        assert!(
            (0.24..=0.42).contains(&right_l) && right_ch <= 0.08,
            "white studio right lyrics zone should land in deep gallery Morandi: {right_px:?} (L={right_l}, ch={right_ch})"
        );
        assert!(
            luma(mid_left_px) > 0.90,
            "white studio interior paper should stay crisp: {mid_left_px:?}"
        );

        // 1b. Motion white-paper cover (minor archetype) MUST also trigger Morandi gallery!
        let (w_m, h_m) = (320u32, 180u32);
        let mut comp_wm = FusionCompositor::new(dev.clone(), ctx.clone(), w_m, h_m).unwrap();
        let w_tex = StaticCoverTexture::from_rgba(&dev, &ctx, &white_studio).unwrap();
        let dark_bg_tex = StaticCoverTexture::from_rgba(
            &dev,
            &ctx,
            &make_img(16, 16, |_, _| [18, 22, 34, 255]),
        )
        .unwrap();
        let ext_w = analyze_extension(&white_studio);
        comp_wm.upload_extension(&ext_w);
        let wm_params = PosterBlendParams {
            dims: [w_m as f32, h_m as f32, 128.0, 128.0],
            motion: [0.0; 4],
            blend: [1.0, w_tex.avg_luma, 1.0, w_tex.bottom_luma],
            spill: [0.0; 4],
            layout: [0.52, 0.0, 0.0, 1.0],
            poster_b_dims: [128.0, 128.0, 1.0, 0.0],
            ext_style: [0.0, 0.0, 0.015, 1.0],
            ext_gpu: [1.0, 0.195, 1.0, 1.0],
            ext_morandi: [
                ext_w.metrics.morandi_rgb[0],
                ext_w.metrics.morandi_rgb[1],
                ext_w.metrics.morandi_rgb[2],
                ext_w.metrics.white_paper_conf,
            ],
        };
        comp_wm
            .render(w_tex.srv(), dark_bg_tex.srv(), None, wm_params)
            .unwrap();
        let out_wm = readback_bgra(&dev, &ctx, comp_wm.output_texture(), w_m, h_m);
        let wm_right_l = luma(pixel_rgb_f32(&out_wm, w_m, 260, 90));
        assert!(
            (0.24..=0.42).contains(&wm_right_l),
            "motion white-paper cover must trigger deep gallery Morandi: L={wm_right_l}"
        );

        // 1c. Dark charcoal cover (#16151B, luma=0.085) with symmetric thin white top/bottom
        //     decorative frame line (Between Two Lungs archetype): ZERO white streak on right!
        let framed_dark = make_img(128, 128, |x, y| {
            let is_top_line = (5..=8).contains(&y) && (2..126).contains(&x);
            let is_bot_line = (119..=122).contains(&y) && (2..126).contains(&x);
            let is_side_line = (x == 2 || x == 125) && (5..=122).contains(&y);
            if is_top_line || is_bot_line || is_side_line {
                [242, 240, 236, 255]
            } else {
                [22, 21, 27, 255]
            }
        });
        let out_fd = render_case(&dev, &ctx, &framed_dark, 1.0, 0.0);
        let top_streak_l = luma(pixel_rgb_f32(&out_fd, 320, 240, 10));
        let mid_dark_l = luma(pixel_rgb_f32(&out_fd, 320, 240, 90));
        assert!(
            top_streak_l < 0.14 && (top_streak_l - mid_dark_l).abs() < 0.04,
            "thin symmetric white frame line smeared into right dark backdrop: top={top_streak_l:.3} mid={mid_dark_l:.3}"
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

        // 3. Night sky top + bright cropped white glove lower edge (Future Nostalgia):
        //    BOTH upper-right AND lower-right lyrics stay clean dark night sky!
        let split = make_img(128, 128, |x, y| {
            if y < 51 {
                [3, 3, 4, 255]
            } else if x > 92 {
                [235, 230, 225, 255]
            } else {
                [215, 110, 145, 255]
            }
        });
        let out_s = render_case(&dev, &ctx, &split, 1.0, 0.0);
        let upper_r = pixel_rgb_f32(&out_s, 320, 260, 25);
        let lower_r = pixel_rgb_f32(&out_s, 320, 260, 130);
        assert!(
            luma(upper_r) < 0.05 && luma(lower_r) < 0.14,
            "white glove leaked smoke into dark night sky: upper={upper_r:?} lower={lower_r:?}"
        );

        // 3b. Vivid pink subject with dark-green right shadow corners (Pink Pony Club
        //     archetype): must NOT misfire `dark_void_conf` into dark-green void!
        let pink_dark_green = make_img(128, 128, |x, y| {
            if x > 92 && (y < 42 || y > 96) {
                [10, 38, 18, 255]
            } else {
                [235, 92, 162, 255]
            }
        });
        let out_ppc = render_case(&dev, &ctx, &pink_dark_green, 1.0, 0.0);
        let ppc_right = pixel_rgb_f32(&out_ppc, 320, 260, 90);
        assert!(
            ppc_right[0] > ppc_right[1] + 0.12 && luma(ppc_right) > 0.25,
            "pink cover with dark-green corners collapsed into dark green void: {ppc_right:?}"
        );

        // 4. Motion GPU zero-latency fast-cut test (Blinding Lights / Portraits archetype):
        //    small edge flutter stays damped while full-frame strobe snaps cleanly on next frame.
        let (w, h) = (320u32, 180u32);
        let comp = FusionCompositor::new(dev.clone(), ctx.clone(), w, h).unwrap();
        let pink_a = StaticCoverTexture::from_rgba(&dev, &ctx, &make_img(64, 64, |_, _| [205, 85, 145, 255])).unwrap();
        let pink_b = StaticCoverTexture::from_rgba(&dev, &ctx, &make_img(64, 64, |_, _| [178, 82, 130, 255])).unwrap();
        let blue_img = make_img(64, 64, |_, _| [18, 42, 165, 255]);
        let amber_img = make_img(64, 64, |_, _| [225, 130, 22, 255]);
        let blue_tex = StaticCoverTexture::from_rgba(&dev, &ctx, &blue_img).unwrap();
        let amber_tex = StaticCoverTexture::from_rgba(&dev, &ctx, &amber_img).unwrap();
        let bg_tex = StaticCoverTexture::from_rgba(&dev, &ctx, &make_img(16, 16, |_, _| [10, 10, 14, 255])).unwrap();
        let mk_motion = |temporal_a: f32| PosterBlendParams {
            dims: [w as f32, h as f32, 64.0, 64.0],
            motion: [0.0; 4],
            blend: [1.0, 0.35, 1.0, 0.35],
            spill: [0.0; 4],
            layout: [0.52, 0.0, 0.0, 1.0],
            poster_b_dims: [64.0, 64.0, 1.0, 0.0],
            ext_style: [0.0, 0.0, 0.015, 1.0],
            ext_gpu: [1.0, 0.115, temporal_a, 1.0],
            ext_morandi: [0.43, 0.44, 0.47, 0.0],
        };
        // Small delta (~0.12) stays smoothly damped rather than snapping.
        comp.render(pink_a.srv(), bg_tex.srv(), None, mk_motion(0.15)).unwrap();
        comp.render(pink_b.srv(), bg_tex.srv(), None, mk_motion(0.15)).unwrap();
        let out_flutter = readback_bgra(&dev, &ctx, comp.output_texture(), w, h);
        let flutter_r = pixel_rgb_f32(&out_flutter, w, 260, 90);
        assert!(
            flutter_r[0] > 0.76,
            "small edge flutter snapped instead of staying damped: {flutter_r:?}"
        );
        comp.reset_temporal_history();
        comp.render(blue_tex.srv(), bg_tex.srv(), None, mk_motion(0.22)).unwrap();
        comp.render(amber_tex.srv(), bg_tex.srv(), None, mk_motion(0.22)).unwrap();
        let out_m = readback_bgra(&dev, &ctx, comp.output_texture(), w, h);
        let cut_r = pixel_rgb_f32(&out_m, w, 260, 90);
        assert!(
            cut_r[0] > 0.70 && cut_r[0] > cut_r[2] * 3.0,
            "motion GPU fast-cut lagged behind amber flash: {cut_r:?}"
        );

        // 4b. Negative temporal_a suppresses snap during Static <-> Motion transition!
        comp.reset_temporal_history();
        comp.render(blue_tex.srv(), bg_tex.srv(), None, mk_motion(-0.15)).unwrap();
        comp.render(amber_tex.srv(), bg_tex.srv(), None, mk_motion(-0.15)).unwrap();
        let out_smooth = readback_bgra(&dev, &ctx, comp.output_texture(), w, h);
        let smooth_r = pixel_rgb_f32(&out_smooth, w, 260, 90);
        assert!(
            smooth_r[2] > smooth_r[0],
            "negative temporal_a snapped instead of damping smoothly: {smooth_r:?}"
        );

        // 4c. Cluttered zebra high-contrast cover (Fig 6/7 archetype): right wing suppresses
        //     blinding horizontal zebra banding without touching solid brat green above.
        let cluttered = make_img(128, 128, |x, y| {
            let band = (y / 16) % 4;
            if x > 76 && (band == 1 || band == 3) {
                if (x + y) % 2 == 0 { [248, 244, 238, 255] } else { [220, 212, 200, 255] }
            } else {
                [26, 28, 32, 255]
            }
        });
        let out_clut = render_case(&dev, &ctx, &cluttered, 1.0, 0.0);
        let c_hi = luma(pixel_rgb_f32(&out_clut, 320, 260, 45));
        let c_lo = luma(pixel_rgb_f32(&out_clut, 320, 260, 90));
        assert!(
            c_hi < 0.56 && (c_hi - c_lo).abs() < 0.22,
            "cluttered zebra cover glared on right wing: hi={c_hi:.3} lo={c_lo:.3}"
        );

        // 5. Centered Extended mode on white-paper cover fills both left & right wings
        //    with the deep Morandi gallery backdrop.
        let out_c = render_case(&dev, &ctx, &white_studio, 1.0, 1.0);
        let wing_l = luma(pixel_rgb_f32(&out_c, 320, 10, 90));
        assert!(
            (0.24..=0.42).contains(&wing_l),
            "centered extended left wing on white cover should use Morandi gallery: L={wing_l}"
        );

        // 6. Portrait Vertical Optical Extension (`layout[0] < 0`):
        //    - Solid neon brat extends 100% seamlessly downward without darkening wall!
        //    - Dark backdrop + bright centered torso dissolves torso cleanly downward!
        let render_portrait = |img: &RgbaImage| -> Vec<u8> {
            let (pw, ph) = (190u32, 325u32);
            let mut pcomp = FusionCompositor::new(dev.clone(), ctx.clone(), pw, ph).unwrap();
            let cov = StaticCoverTexture::from_rgba(&dev, &ctx, img).unwrap();
            let ext = analyze_extension(img);
            pcomp.upload_extension(&ext);
            let params = PosterBlendParams {
                dims: [pw as f32, ph as f32, img.width as f32, img.height as f32],
                motion: [0.0; 4],
                blend: [1.0, cov.avg_luma, 0.0, cov.bottom_luma],
                spill: [0.0; 4],
                layout: [-0.555, 0.0, 0.0, 1.0],
                poster_b_dims: [img.width as f32, img.height as f32, 1.0, 0.0],
                ext_style: [ext.metrics.grain_strength, ext.metrics.drift_allowance, ext.metrics.edge_inset_x, 1.0],
                ext_gpu: [1.0, ext.metrics.uniform_seam_fw, 1.0, 0.0],
                ext_morandi: [
                    ext.metrics.morandi_rgb[0],
                    ext.metrics.morandi_rgb[1],
                    ext.metrics.morandi_rgb[2],
                    ext.metrics.portrait_white_paper_conf,
                ],
            };
            pcomp.render(cov.srv(), bg_tex.srv(), None, params).unwrap();
            readback_bgra(&dev, &ctx, pcomp.output_texture(), pw, ph)
        };
        let out_p_white = render_portrait(&white_studio);
        let p_white_bot = luma(pixel_rgb_f32(&out_p_white, 190, 95, 290));
        assert!(
            (0.24..=0.42).contains(&p_white_bot),
            "portrait white cover should trigger deep gallery Morandi in lyrics zone: L={p_white_bot}"
        );
        let out_p_brat = render_portrait(&brat);
        let p_top = pixel_rgb_f32(&out_p_brat, 190, 95, 25);
        let p_bot = pixel_rgb_f32(&out_p_brat, 190, 95, 285);
        assert!(
            max_diff(p_top, p_bot) < 0.03,
            "portrait brat should extend seamlessly downward without darkening: top={p_top:?} bot={p_bot:?}"
        );
        let portrait_torso = make_img(128, 128, |x, y| {
            if y > 72 && (36..92).contains(&x) {
                [235, 228, 220, 255]
            } else {
                [10, 28, 72, 255]
            }
        });
        let out_p_torso = render_portrait(&portrait_torso);
        let p_torso_bot = pixel_rgb_f32(&out_p_torso, 190, 95, 290);
        assert!(
            p_torso_bot[2] > p_torso_bot[0] * 1.4 && luma(p_torso_bot) < 0.35,
            "portrait centered torso extruded bright stripe down blue backdrop: {p_torso_bot:?}"
        );
    }
}
