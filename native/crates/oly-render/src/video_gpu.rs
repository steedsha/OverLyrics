//! Task 10: the GPU NV12 → BGRA8 video pass.
//!
//! [`VideoRenderer`] converts one NV12 frame into a BGRA8 texture **on the
//! render device**, so the fork's `register_gpu_surface` can composite it into
//! the GPUI scene without any CPU readback. The conversion maths comes from
//! [`VideoColour::shader_constants`], which the Task 9 CPU tests already prove
//! against the media type's declared matrix and range; this pass only wires
//! the same constants into `shaders/video.hlsl` on the GPU.
//!
//! This is the *decode-to-composite* half of the motion cover. The decode
//! half lives in `oly-platform-win` and is proven bit-exact against FFmpeg.

#![allow(unsafe_code)]

use std::sync::Mutex;
#[cfg(not(oly_precompiled_shaders))]
use std::sync::OnceLock;

use anyhow::{Context, Result};
use windows::Win32::Graphics::Direct3D::{
    D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP, D3D_SRV_DIMENSION_TEXTURE2D,
};
use windows::Win32::Graphics::Direct3D11::*;
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R8G8_UNORM, DXGI_FORMAT_R8_UNORM, DXGI_SAMPLE_DESC,
};

use super::video::{ColourSpace, VideoColour};

#[cfg(not(oly_precompiled_shaders))]
const VIDEO_SHADER: &str = include_str!("../shaders/video.hlsl");

/// The D3D11 handle types this module hands out, re-exported so the
/// application crate can name them without a second `windows` dependency
/// version. They are the same types GPUI's platform window returns from
/// `gpu_device_handle` (both crates resolve to windows 0.62 in this graph).
pub use windows::Win32::Graphics::Direct3D11::{
    ID3D11Device as VideoDevice, ID3D11DeviceContext as VideoContext,
    ID3D11Texture2D as VideoTexture,
};

/// GPU NV12 → BGRA8 pass on one device.
///
/// The renderer keeps the input/output textures and the pipeline alive between
/// frames; nothing is allocated per frame. [`VideoRenderer::render`] saves and
/// restores the pipeline state it touches, so the pass can run between GPUI
/// draws without corrupting the scene pipeline.
pub struct VideoRenderer {
    width: u32,
    height: u32,

    /// Lazily allocated only if the CPU `upload_nv12` path is invoked; zero-copy
    /// `render_nv12_texture` keeps this `None` and saves two textures + SRVs.
    planes: Mutex<Option<(ID3D11Texture2D, ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11ShaderResourceView)>>,
    /// Cached `(raw_tex_ptr, luma_srv, chroma_srv)` for pooled NV12 textures so
    /// steady playback performs zero `CreateShaderResourceView` COM calls/sec.
    nv12_srv_cache: Mutex<Vec<(usize, ID3D11ShaderResourceView, ID3D11ShaderResourceView)>>,

    output: ID3D11Texture2D,
    output_rtv: ID3D11RenderTargetView,
    output_srv: ID3D11ShaderResourceView,

    vertex: ID3D11VertexShader,
    fragment: ID3D11PixelShader,
    sampler: ID3D11SamplerState,
    constants: ID3D11Buffer,
}

impl VideoRenderer {
    /// Creates the pass for a `width × height` stream. The declared colour
    /// facts select the conversion constants — never a fixed BT.601
    /// assumption.
    pub fn new(
        device: &ID3D11Device,
        _context: &ID3D11DeviceContext,
        width: u32,
        height: u32,
        space: &ColourSpace,
    ) -> Result<Self> {
        anyhow::ensure!(
            width > 0 && height > 0 && width % 2 == 0 && height % 2 == 0,
            "video size {width}x{height} must be nonzero and even (NV12)"
        );

        // NV12 planes: luma R8 full size, chroma R8G8 half size.
        let plane_desc = |format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT,
                          w: u32,
                          h: u32|
         -> D3D11_TEXTURE2D_DESC {
            D3D11_TEXTURE2D_DESC {
                Width: w,
                Height: h,
                MipLevels: 1,
                ArraySize: 1,
                Format: format,
                SampleDesc: DXGI_SAMPLE_DESC {
                    Count: 1,
                    Quality: 0,
                },
                Usage: D3D11_USAGE_DEFAULT,
                BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
                CPUAccessFlags: 0,
                MiscFlags: 0,
            }
        };
        // The composite target the fork's surface pipeline samples: BGRA8
        // (the window render target's family), bindable both as a surface
        // source and as this pass's render target.
        let mut output_desc = plane_desc(DXGI_FORMAT_B8G8R8A8_UNORM, width, height);
        output_desc.BindFlags =
            (D3D11_BIND_SHADER_RESOURCE | D3D11_BIND_RENDER_TARGET).0 as u32;
        let output = create_texture(device, &output_desc)?;

        let output_rtv = {
            let mut rtv: Option<ID3D11RenderTargetView> = None;
            unsafe {
                device
                    .CreateRenderTargetView(&output, None, Some(&mut rtv))
                    .context("creating the video output render target view")?;
            }
            rtv.context("CreateRenderTargetView returned no view")?
        };
        let output_srv = {
            let mut srv: Option<ID3D11ShaderResourceView> = None;
            unsafe {
                device
                    .CreateShaderResourceView(&output, None, Some(&mut srv))
                    .context("creating the video output shader resource view")?;
            }
            srv.context("CreateShaderResourceView returned no view")?
        };

        // video.hlsl: cached DXBC bytecode (compiled once per process).
        let (vertex_bc, fragment_bc) = video_shader_bytecode()?;
        let vertex = {
            let mut s: Option<ID3D11VertexShader> = None;
            unsafe {
                device
                    .CreateVertexShader(vertex_bc, None, Some(&mut s))
                    .context("creating the video vertex shader")?;
            }
            s.context("CreateVertexShader returned no shader")?
        };
        let fragment = {
            let mut s: Option<ID3D11PixelShader> = None;
            unsafe {
                device
                    .CreatePixelShader(fragment_bc, None, Some(&mut s))
                    .context("creating the video pixel shader")?;
            }
            s.context("CreatePixelShader returned no shader")?
        };

        // Clamp-to-edge, nearest: the frame is 1:1 with the target, so
        // nearest preserves the studio values exactly.
        let sampler_desc = D3D11_SAMPLER_DESC {
            Filter: D3D11_FILTER_MIN_MAG_MIP_POINT,
            AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
            AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
            MipLODBias: 0.0,
            MaxAnisotropy: 1,
            ComparisonFunc: D3D11_COMPARISON_NEVER,
            BorderColor: [0.0; 4],
            MinLOD: 0.0,
            MaxLOD: f32::MAX,
        };
        let sampler = {
            let mut s: Option<ID3D11SamplerState> = None;
            unsafe {
                device
                    .CreateSamplerState(&sampler_desc, Some(&mut s))
                    .context("creating the video sampler")?;
            }
            s.context("CreateSamplerState returned no state")?
        };

        // One 16-float constant buffer, filled by set_colour_space.
        let constants = create_constant_buffer(device)?;

        let mut renderer = Self {
            width,
            height,
            planes: Mutex::new(None),
            nv12_srv_cache: Mutex::new(Vec::with_capacity(8)),
            output,
            output_rtv,
            output_srv,
            vertex,
            fragment,
            sampler,
            constants,
        };
        renderer.set_colour_space(space)?;
        Ok(renderer)
    }

    fn ensure_cpu_planes(
        &self,
    ) -> Result<(ID3D11Texture2D, ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11ShaderResourceView)> {
        let mut guard = self.planes.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(cached) = guard.as_ref() {
            return Ok(cached.clone());
        }
        let device =
            unsafe { self.output.GetDevice() }.context("video output texture lost its device")?;
        let plane_desc = |format, w, h| D3D11_TEXTURE2D_DESC {
            Width: w,
            Height: h,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let luma = create_texture(&device, &plane_desc(DXGI_FORMAT_R8_UNORM, self.width, self.height))?;
        let chroma = create_texture(
            &device,
            &plane_desc(DXGI_FORMAT_R8G8_UNORM, self.width / 2, self.height / 2),
        )?;
        let luma_srv = create_srv(&device, &luma, DXGI_FORMAT_R8_UNORM)?;
        let chroma_srv = create_srv(&device, &chroma, DXGI_FORMAT_R8G8_UNORM)?;
        let entry = (luma, luma_srv, chroma, chroma_srv);
        *guard = Some(entry.clone());
        Ok(entry)
    }

    /// The stream's colour facts changed (new source): update the constant
    /// block. Everything derives from Kr/Kb and the nominal range.
    pub fn set_colour_space(&mut self, space: &ColourSpace) -> Result<()> {
        let constants = VideoColour::new(space).shader_constants();
        let device = unsafe { self.output.GetDevice() }
            .context("video output texture lost its device")?;
        let context = unsafe { device.GetImmediateContext() }
            .context("no immediate context from the video device")?;
        unsafe {
            context.UpdateSubresource(
                &self.constants,
                0,
                None,
                constants.as_ptr() as *const _,
                0,
                0,
            );
        }
        Ok(())
    }

    /// Uploads one NV12 frame from tightly packed rows (no pitch padding):
    /// `luma` must be `w*h` bytes, `chroma` `(w/2)*(h/2)*2`.
    pub fn upload_nv12(
        &self,
        context: &ID3D11DeviceContext,
        luma: &[u8],
        chroma: &[u8],
    ) -> Result<()> {
        let luma_expected = self.width as usize * self.height as usize;
        let chroma_expected = (self.width as usize / 2) * (self.height as usize / 2) * 2;
        anyhow::ensure!(
            luma.len() == luma_expected,
            "luma plane is {} bytes, expected {luma_expected}",
            luma.len()
        );
        anyhow::ensure!(
            chroma.len() == chroma_expected,
            "chroma plane is {} bytes, expected {chroma_expected}",
            chroma.len()
        );
        let (luma_tex, _, chroma_tex, _) = self.ensure_cpu_planes()?;
        unsafe {
            context.UpdateSubresource(
                &luma_tex,
                0,
                None,
                luma.as_ptr() as *const _,
                self.width,
                0,
            );
            context.UpdateSubresource(
                &chroma_tex,
                0,
                None,
                chroma.as_ptr() as *const _,
                self.width / 2 * 2, // row pitch: one UV pair per chroma texel
                0,
            );
        }
        Ok(())
    }

    /// Renders the uploaded frame to the BGRA8 output texture and returns a
    /// clone of its handle (the texture stays owned here).
    ///
    /// State hygiene: the previous render target, viewport and PS SRV slots
    /// are saved and restored, because this pass may run between GPUI draws
    /// (via the fork's paint hook) or inside a QA harness.
    pub fn render(&self, context: &ID3D11DeviceContext) -> Result<ID3D11Texture2D> {
        let (_, luma_srv, _, chroma_srv) = self.ensure_cpu_planes()?;
        self.draw(context, &[luma_srv, chroma_srv])?;
        Ok(self.output.clone())
    }

    /// Renders a decoder-owned NV12 texture (Task 9's `VideoSample.texture`,
    /// same device, same size) straight to the output: the two plane views
    /// are cached per pooled texture handle, so steady playback allocates zero
    /// COM SRVs per frame.
    pub fn render_nv12_texture(
        &self,
        context: &ID3D11DeviceContext,
        nv12: &ID3D11Texture2D,
    ) -> Result<ID3D11Texture2D> {
        use windows::core::Interface;
        let key = nv12.as_raw() as usize;
        let cached = {
            let cache = self.nv12_srv_cache.lock().unwrap_or_else(|e| e.into_inner());
            cache
                .iter()
                .find(|(k, _, _)| *k == key)
                .map(|(_, l, c)| (l.clone(), c.clone()))
        };
        let (luma_srv, chroma_srv) = if let Some(pair) = cached {
            pair
        } else {
            let device =
                unsafe { self.output.GetDevice() }.context("video output texture lost its device")?;
            let mut desc = D3D11_TEXTURE2D_DESC::default();
            unsafe { nv12.GetDesc(&mut desc) };
            anyhow::ensure!(
                desc.Format == windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT_NV12,
                "sample texture format is {:?}, expected NV12",
                desc.Format
            );
            anyhow::ensure!(
                desc.Width == self.width && desc.Height == self.height,
                "sample texture is {}x{}, renderer built for {}x{}",
                desc.Width,
                desc.Height,
                self.width,
                self.height
            );
            let luma_srv = create_srv(&device, nv12, DXGI_FORMAT_R8_UNORM)?;
            let chroma_srv = create_srv(&device, nv12, DXGI_FORMAT_R8G8_UNORM)?;
            let mut cache = self.nv12_srv_cache.lock().unwrap_or_else(|e| e.into_inner());
            if cache.len() >= 8 {
                cache.remove(0);
            }
            cache.push((key, luma_srv.clone(), chroma_srv.clone()));
            (luma_srv, chroma_srv)
        };
        self.draw(context, &[luma_srv, chroma_srv])?;
        Ok(self.output.clone())
    }

    /// The shared full-screen draw: save the pipeline state the pass touches,
    /// bind the given plane SRVs, draw, restore.
    fn draw(
        &self,
        context: &ID3D11DeviceContext,
        srvs: &[ID3D11ShaderResourceView],
    ) -> Result<()> {
        let mut prev_rtv: [Option<ID3D11RenderTargetView>; 1] = [None];
        let mut prev_depth: Option<ID3D11DepthStencilView> = None;
        let mut prev_viewports = [D3D11_VIEWPORT::default(); 16];
        let mut vp_count: u32 = 16;
        let mut prev_srvs: [Option<ID3D11ShaderResourceView>; 2] = [None, None];
        let mut prev_blend: Option<ID3D11BlendState> = None;
        let mut prev_blend_factor = [0.0f32; 4];
        let mut prev_sample_mask = 0u32;
        unsafe {
            context.OMGetRenderTargets(Some(&mut prev_rtv), Some(&mut prev_depth));
            context.OMGetBlendState(
                Some(&mut prev_blend),
                Some(&mut prev_blend_factor),
                Some(&mut prev_sample_mask),
            );
            let prev_raster = context.RSGetState().ok();
            let prev_input_layout = context.IAGetInputLayout().ok();
            context.RSGetViewports(&mut vp_count, Some(prev_viewports.as_mut_ptr()));
            context.PSGetShaderResources(0, Some(&mut prev_srvs));

            context.OMSetRenderTargets(Some(&[Some(self.output_rtv.clone())]), None);
            context.OMSetBlendState(None, None, 0xffff_ffff);
            context.RSSetState(None);
            context.IASetInputLayout(None);
            context.RSSetViewports(Some(&[D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: self.width as f32,
                Height: self.height as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            }]));

            context.VSSetShader(&self.vertex, None);
            context.PSSetShader(&self.fragment, None);
            context.PSSetConstantBuffers(0, Some(&[Some(self.constants.clone())]));
            context.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            let bound: [Option<ID3D11ShaderResourceView>; 2] =
                [Some(srvs[0].clone()), Some(srvs[1].clone())];
            context.PSSetShaderResources(0, Some(&bound));
            context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            context.Draw(4, 0);

            // Restore what the caller had.
            context.PSSetShaderResources(0, Some(&prev_srvs));
            context.IASetInputLayout(prev_input_layout.as_ref());
            context.RSSetState(prev_raster.as_ref());
            context.OMSetBlendState(prev_blend.as_ref(), Some(&prev_blend_factor), prev_sample_mask);
            context.RSSetViewports(Some(&prev_viewports[..vp_count as usize]));
            context.OMSetRenderTargets(Some(&prev_rtv), prev_depth.as_ref());
        }
        Ok(())
    }

    /// The BGRA8 output texture, for `register_gpu_surface` on the window's
    /// device. Stable for the renderer's lifetime; re-register after device
    /// loss (the fork clears its registry then).
    pub fn output_texture(&self) -> ID3D11Texture2D {
        self.output.clone()
    }

    /// Cached SRV of [`Self::output_texture`] for zero-copy sampling in Fusion mode.
    pub fn output_srv(&self) -> &ID3D11ShaderResourceView {
        &self.output_srv
    }

    /// The output texture's dimensions (equals the stream size).
    pub fn size(&self) -> (u32, u32) {
        (self.width, self.height)
    }

    /// Drops cached NV12 plane SRVs so a suspended decoder's NV12 textures are
    /// released from VRAM immediately while `output` keeps the frozen frame.
    pub fn clear_nv12_srv_cache(&self) {
        self.nv12_srv_cache
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clear();
    }
}

/// Reads a BGRA8 texture back to tightly packed rows (staging copy + Map).
/// QA/capture helper: never on the production present path.
pub fn readback_bgra8(texture: &ID3D11Texture2D) -> Result<(Vec<u8>, u32, u32)> {
    let device = unsafe { texture.GetDevice() }.context("texture lost its device")?;
    let context = unsafe { device.GetImmediateContext() }.context("no immediate context")?;
    let mut desc = D3D11_TEXTURE2D_DESC::default();
    unsafe { texture.GetDesc(&mut desc) };

    let staging_desc = D3D11_TEXTURE2D_DESC {
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: 0,
        ..desc.clone()
    };
    let mut staging: Option<ID3D11Texture2D> = None;
    unsafe {
        device
            .CreateTexture2D(&staging_desc, None, Some(&mut staging))
            .context("creating the readback staging texture")?;
    }
    let staging = staging.context("CreateTexture2D returned no staging texture")?;
    unsafe { context.CopyResource(&staging, texture) };

    let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
    unsafe {
        context
            .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
            .context("mapping the staging texture")?;
    }
    let row_bytes = desc.Width as usize * 4;
    let mut out = Vec::with_capacity(row_bytes * desc.Height as usize);
    let src = mapped.pData as *const u8;
    for y in 0..desc.Height as usize {
        let row =
            unsafe { std::slice::from_raw_parts(src.add(y * mapped.RowPitch as usize), row_bytes) };
        out.extend_from_slice(row);
    }
    unsafe { context.Unmap(&staging, 0) };
    Ok((out, desc.Width, desc.Height))
}

fn create_texture(device: &ID3D11Device, desc: &D3D11_TEXTURE2D_DESC) -> Result<ID3D11Texture2D> {
    let mut texture: Option<ID3D11Texture2D> = None;
    unsafe {
        device
            .CreateTexture2D(desc, None, Some(&mut texture))
            .context("creating a video texture")?;
    }
    texture.context("CreateTexture2D returned no texture")
}

fn create_srv(
    device: &ID3D11Device,
    texture: &ID3D11Texture2D,
    format: windows::Win32::Graphics::Dxgi::Common::DXGI_FORMAT,
) -> Result<ID3D11ShaderResourceView> {
    let desc = D3D11_SHADER_RESOURCE_VIEW_DESC {
        Format: format,
        ViewDimension: D3D_SRV_DIMENSION_TEXTURE2D,
        Anonymous: D3D11_SHADER_RESOURCE_VIEW_DESC_0 {
            Texture2D: D3D11_TEX2D_SRV {
                MostDetailedMip: 0,
                MipLevels: 1,
            },
        },
    };
    let mut srv: Option<ID3D11ShaderResourceView> = None;
    unsafe {
        device
            .CreateShaderResourceView(texture, Some(&desc), Some(&mut srv))
            .context("creating a video SRV")?;
    }
    srv.context("CreateShaderResourceView returned no view")
}

fn create_constant_buffer(device: &ID3D11Device) -> Result<ID3D11Buffer> {
    crate::d3d::create_constant_buffer(device, 16 * 4, "video constant buffer")
}

#[cfg(oly_precompiled_shaders)]
fn video_shader_bytecode() -> Result<(&'static [u8], &'static [u8])> {
    Ok((
        include_bytes!(concat!(env!("OUT_DIR"), "/video_vs.dxbc")),
        include_bytes!(concat!(env!("OUT_DIR"), "/video_ps.dxbc")),
    ))
}

#[cfg(not(oly_precompiled_shaders))]
fn video_shader_bytecode() -> Result<(&'static [u8], &'static [u8])> {
    static CACHE: OnceLock<std::result::Result<(Vec<u8>, Vec<u8>), String>> = OnceLock::new();
    let res = CACHE.get_or_init(|| {
        let vs = crate::d3d::compile_hlsl(VIDEO_SHADER, c"video.hlsl", "video_vertex", "vs_4_0")
            .map_err(|e| format!("{e:#}"))?;
        let ps = crate::d3d::compile_hlsl(VIDEO_SHADER, c"video.hlsl", "video_fragment", "ps_4_0")
            .map_err(|e| format!("{e:#}"))?;
        Ok((
            crate::d3d::blob_bytes(&vs).to_vec(),
            crate::d3d::blob_bytes(&ps).to_vec(),
        ))
    });
    match res {
        Ok((vs, ps)) => Ok((vs.as_slice(), ps.as_slice())),
        Err(err) => anyhow::bail!("{err}"),
    }
}
