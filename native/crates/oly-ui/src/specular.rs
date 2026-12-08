//! GPU-accelerated cursor-driven specular lighting layer for `oly-ui` controls.
//!
//! Renders true 2D radial surface sheen and rounded-rect SDF rim catchlights
//! with near-field proximity reveal in a single instanced D3D11 draw call.

#![allow(unsafe_code)]

use std::ffi::c_void;

use anyhow::{Context as _, Result};
use gpui_kit::{CustomSurfaceHandle, Window};
use windows::Win32::Graphics::Direct3D::D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP;
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE,
    D3D11_BLEND_DESC, D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_ONE, D3D11_BLEND_OP_ADD,
    D3D11_BLEND_SRC_ALPHA, D3D11_COLOR_WRITE_ENABLE_ALL,
    D3D11_RENDER_TARGET_BLEND_DESC,
    D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, D3D11_VIEWPORT,
    ID3D11BlendState, ID3D11Buffer, ID3D11Device, ID3D11DeviceContext,
    ID3D11PixelShader, ID3D11RasterizerState, ID3D11RenderTargetView, ID3D11Texture2D,
    ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC};

use crate::geometry::Box4;

#[cfg(not(oly_precompiled_shaders))]
const SHADER_SRC: &str = include_str!("../shaders/specular.hlsl");
pub const MAX_SPECULAR_ITEMS: usize = 64;

/// One control receiving cursor-driven specular lighting (64 bytes, 16-byte aligned).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct SpecularItem {
    /// `[x, y, w, h]` in physical pixels.
    pub rect: [f32; 4],
    /// `[corner_radius_px, rim_width_px, sheen_strength, rim_strength]`
    pub shape: [f32; 4],
    /// `[tint_r, tint_g, tint_b, press_boost]`
    pub color: [f32; 4],
    /// `[sheen_radius_px, proximity_px, mode, intensity_gate]`
    pub style: [f32; 4],
}

impl SpecularItem {
    #[allow(clippy::too_many_arguments)]
    fn from_logical(
        r: Box4,
        scale: f32,
        radius: f32,
        rim_w: f32,
        sheen: f32,
        rim: f32,
        tint: [f32; 3],
        press: f32,
        sheen_rad: f32,
        prox: f32,
        mode: f32,
        gate: f32,
    ) -> Self {
        let sc = scale.max(0.5);
        Self {
            rect: [r.x * sc, r.y * sc, r.w * sc, r.h * sc],
            shape: [radius * sc, rim_w * sc, sheen, rim],
            color: [tint[0], tint[1], tint[2], press.clamp(0.0, 1.0)],
            style: [sheen_rad * sc, prox * sc, mode, gate.clamp(0.0, 1.0)],
        }
    }

    /// Primary colored button: crisp cool-white radial luster + luminous rim catchlight.
    pub fn button_primary(r: Box4, scale: f32, press: f32) -> Self {
        let radius = (r.h * 0.34).clamp(7.0, 10.0);
        let rad = (r.w * 0.62).clamp(48.0, 96.0);
        Self::from_logical(
            r, scale, radius, 1.35, 0.26, 0.58, [0.94, 0.98, 1.0], press, rad, 34.0, 0.0, 1.0,
        )
    }

    /// Secondary light glass button / stepper / choice pill: crisp white rim catchlight + subtle surface sheen.
    pub fn button_secondary(r: Box4, radius: f32, scale: f32, press: f32) -> Self {
        let rad = (r.w * 0.65).clamp(42.0, 92.0);
        Self::from_logical(
            r, scale, radius, 1.45, 0.24, 0.78, [1.0, 1.0, 1.0], press, rad, 34.0, 0.0, 1.0,
        )
    }

    /// Danger button: soft rose-white luster preserving the danger hue.
    pub fn button_danger(r: Box4, scale: f32, press: f32) -> Self {
        let radius = (r.h * 0.34).clamp(7.0, 10.0);
        let rad = (r.w * 0.62).clamp(48.0, 96.0);
        Self::from_logical(
            r, scale, radius, 1.35, 0.20, 0.52, [1.0, 0.84, 0.82], press, rad, 32.0, 0.0, 1.0,
        )
    }

    /// Recessed segmented selector bed (well): soft bottom glow + inner edge catchlight.
    pub fn segmented_well(r: Box4, scale: f32) -> Self {
        let rad = (r.h * 1.9).clamp(52.0, 88.0);
        Self::from_logical(
            r, scale, r.h * 0.5, 1.25, 0.24, 0.58, [1.0, 1.0, 1.0], 0.0, rad, 28.0, 1.0, 1.0,
        )
    }

    /// Floating segmented capsule lens: luminous rim glint following cursor.
    pub fn segmented_lens(r: Box4, scale: f32, press: f32) -> Self {
        let rad = (r.w * 0.72).clamp(44.0, 84.0);
        Self::from_logical(
            r, scale, r.h * 0.5, 1.35, 0.22, 0.68, [1.0, 1.0, 1.0], press, rad, 22.0, 0.0, 1.0,
        )
    }

    /// Hovered list/menu row: only lights up when hovered (`gate = hover`).
    pub fn menu_row(r: Box4, radius: f32, scale: f32, hover: f32, press: f32, danger: bool) -> Self {
        let rad = (r.w * 0.55).clamp(56.0, 120.0);
        let tint = if danger { [1.0, 0.82, 0.80] } else { [1.0, 1.0, 1.0] };
        Self::from_logical(
            r, scale, radius, 1.35, 0.24, 0.72, tint, press, rad, 18.0, 0.0, hover,
        )
    }

    /// Circular slider knob: focused off-center specular glint.
    pub fn slider_knob(r: Box4, scale: f32, press: f32) -> Self {
        let rad = (r.w * 0.95).clamp(20.0, 36.0);
        Self::from_logical(
            r, scale, r.h * 0.5, 1.3, 0.30, 0.75, [1.0, 1.0, 1.0], press, rad, 28.0, 2.0, 1.0,
        )
    }

    /// Recessed glass text input: delicate rim catchlight with gentle sheen so text stays crisp.
    pub fn glass_input(r: Box4, scale: f32, active: bool) -> Self {
        let radius = (r.h * 0.28).clamp(7.0, 9.5);
        Self::glass_input_radius(r, radius, scale, active)
    }

    /// Recessed or pill glass text input with an explicit corner radius (e.g. `r.h * 0.5` for pill search bars).
    pub fn glass_input_radius(r: Box4, radius: f32, scale: f32, active: bool) -> Self {
        let rad = (r.w * 0.52).clamp(52.0, 110.0);
        let tint = if active { [0.86, 0.94, 1.0] } else { [1.0, 1.0, 1.0] };
        Self::from_logical(
            r, scale, radius, 1.30, 0.14, 0.56, tint, if active { 0.25 } else { 0.0 }, rad, 26.0, 0.0, 1.0,
        )
    }
}

#[repr(C)]
#[derive(Clone, Copy, Default)]
struct FrameConstants {
    viewport: [f32; 4],
    cursor: [f32; 4],
}

#[repr(C)]
#[derive(Clone, Copy)]
struct BatchConstants {
    items: [SpecularItem; MAX_SPECULAR_ITEMS],
}

impl Default for BatchConstants {
    fn default() -> Self {
        Self {
            items: [SpecularItem::default(); MAX_SPECULAR_ITEMS],
        }
    }
}

/// Low-level D3D11 renderer for the specular lighting pass.
pub struct SpecularRenderer {
    #[allow(dead_code)]
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    vs: ID3D11VertexShader,
    ps: ID3D11PixelShader,
    frame_cb: ID3D11Buffer,
    batch_cb: ID3D11Buffer,
    blend: ID3D11BlendState,
    raster: ID3D11RasterizerState,
}

impl SpecularRenderer {
    pub fn new_own() -> Result<Self> {
        let (device, context) = crate::d3d::create_own_device("specular layer")?;
        Self::from_device(device, context)
    }

    pub fn from_device(device: ID3D11Device, context: ID3D11DeviceContext) -> Result<Self> {
        #[cfg(not(oly_precompiled_shaders))]
        let (vs_blob, ps_blob) = (
            crate::d3d::compile_hlsl(SHADER_SRC, c"specular.hlsl", "specular_vs", "vs_4_1")?,
            crate::d3d::compile_hlsl(SHADER_SRC, c"specular.hlsl", "specular_ps", "ps_4_1")?,
        );
        #[cfg(not(oly_precompiled_shaders))]
        let (vs_bytes, ps_bytes) = (
            crate::d3d::blob_bytes(&vs_blob),
            crate::d3d::blob_bytes(&ps_blob),
        );
        #[cfg(oly_precompiled_shaders)]
        let (vs_bytes, ps_bytes): (&[u8], &[u8]) = (
            include_bytes!(concat!(env!("OUT_DIR"), "/specular_vs.dxbc")),
            include_bytes!(concat!(env!("OUT_DIR"), "/specular_ps.dxbc")),
        );
        let mut vs = None;
        let mut ps = None;
        unsafe {
            device
                .CreateVertexShader(vs_bytes, None, Some(&mut vs))
                .context("creating specular vertex shader")?;
            device
                .CreatePixelShader(ps_bytes, None, Some(&mut ps))
                .context("creating specular pixel shader")?;
        }
        let frame_cb = crate::d3d::create_cbuffer(
            &device,
            std::mem::size_of::<FrameConstants>() as u32,
            "specular constant buffer",
        )?;
        let batch_cb = crate::d3d::create_cbuffer(
            &device,
            std::mem::size_of::<BatchConstants>() as u32,
            "specular constant buffer",
        )?;
        let blend = create_blend(&device)?;
        let raster = crate::d3d::create_rasterizer(&device, "specular rasterizer")?;
        Ok(Self {
            device,
            context,
            vs: vs.context("no specular VS")?,
            ps: ps.context("no specular PS")?,
            frame_cb,
            batch_cb,
            blend,
            raster,
        })
    }

    pub fn render_into(
        &self,
        rtv: &ID3D11RenderTargetView,
        size: (u32, u32),
        cursor_px: [f32; 2],
        energy: f32,
        scale: f32,
        items: &[SpecularItem],
    ) {
        let (w, h) = size;
        if w == 0 || h == 0 {
            return;
        }
        unsafe {
            self.context
                .OMSetRenderTargets(Some(&[Some(rtv.clone())]), None);
            self.context
                .ClearRenderTargetView(rtv, &[0.0, 0.0, 0.0, 0.0]);
            if items.is_empty() || energy <= 0.001 {
                return;
            }
            self.context.RSSetViewports(Some(&[D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: w as f32,
                Height: h as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            }]));
            self.context.RSSetState(&self.raster);
            self.context
                .OMSetBlendState(&self.blend, None, u32::MAX);
            self.context.VSSetShader(&self.vs, None);
            self.context.PSSetShader(&self.ps, None);
            self.context
                .IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);

            let frame = FrameConstants {
                viewport: [w as f32, h as f32, 0.0, 0.0],
                cursor: [cursor_px[0], cursor_px[1], energy.clamp(0.0, 1.0), scale],
            };
            self.context.UpdateSubresource(
                &self.frame_cb,
                0,
                None,
                &frame as *const FrameConstants as *const c_void,
                0,
                0,
            );
            let cbs = [Some(self.frame_cb.clone()), Some(self.batch_cb.clone())];
            self.context.VSSetConstantBuffers(0, Some(&cbs));
            self.context.PSSetConstantBuffers(0, Some(&cbs));

            for chunk in items.chunks(MAX_SPECULAR_ITEMS) {
                let mut batch = BatchConstants::default();
                batch.items[..chunk.len()].copy_from_slice(chunk);
                self.context.UpdateSubresource(
                    &self.batch_cb,
                    0,
                    None,
                    &batch as *const BatchConstants as *const c_void,
                    0,
                    0,
                );
                self.context.DrawInstanced(4, chunk.len() as u32, 0, 0);
            }
        }
    }
}

/// Window-integrated specular lighting overlay surface.
///
/// Register once per window (automatically resizes with viewport) and paint over
/// controls via `window.paint_custom_surface(bounds, layer.surface())`.
pub struct SpecularLayer {
    renderer: SpecularRenderer,
    texture: ID3D11Texture2D,
    rtv: ID3D11RenderTargetView,
    surface: CustomSurfaceHandle,
    pixels: (u32, u32),
}

impl SpecularLayer {
    pub fn create(window: &Window, width: u32, height: u32) -> Result<Self> {
        anyhow::ensure!(width > 0 && height > 0, "specular layer must be nonzero");
        let (device, context) = window.gpu_device_handle()?;
        let renderer = SpecularRenderer::from_device(device.clone(), context)?;
        let texture = create_rt_texture(&device, width, height)?;
        let mut rtv = None;
        unsafe { device.CreateRenderTargetView(&texture, None, Some(&mut rtv)) }
            .context("creating specular RTV")?;
        let rtv = rtv.context("no specular RTV")?;
        let surface = window.register_gpu_surface(&texture)?;
        Ok(Self {
            renderer,
            texture,
            rtv,
            surface,
            pixels: (width, height),
        })
    }

    pub fn pixels(&self) -> (u32, u32) {
        self.pixels
    }

    pub fn surface(&self) -> CustomSurfaceHandle {
        self.surface
    }

    pub fn render(&self, cursor_logical: [f32; 2], energy: f32, scale: f32, items: &[SpecularItem]) {
        let sc = scale.max(0.5);
        self.renderer.render_into(
            &self.rtv,
            self.pixels,
            [cursor_logical[0] * sc, cursor_logical[1] * sc],
            energy,
            sc,
            items,
        );
    }

    pub fn destroy(&mut self, window: &Window) {
        window.destroy_custom_surface(self.surface);
    }

    pub fn texture(&self) -> &ID3D11Texture2D {
        &self.texture
    }
}

fn create_blend(device: &ID3D11Device) -> Result<ID3D11BlendState> {
    let mut desc = D3D11_BLEND_DESC::default();
    desc.RenderTarget[0] = D3D11_RENDER_TARGET_BLEND_DESC {
        BlendEnable: true.into(),
        SrcBlend: D3D11_BLEND_SRC_ALPHA,
        DestBlend: D3D11_BLEND_INV_SRC_ALPHA,
        BlendOp: D3D11_BLEND_OP_ADD,
        SrcBlendAlpha: D3D11_BLEND_ONE,
        DestBlendAlpha: D3D11_BLEND_INV_SRC_ALPHA,
        BlendOpAlpha: D3D11_BLEND_OP_ADD,
        RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
    };
    let mut state = None;
    unsafe { device.CreateBlendState(&desc, Some(&mut state)) }
        .context("creating specular blend state")?;
    state.context("no specular blend state")
}

fn create_rt_texture(device: &ID3D11Device, width: u32, height: u32) -> Result<ID3D11Texture2D> {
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
        BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut tex = None;
    unsafe { device.CreateTexture2D(&desc, None, Some(&mut tex)) }
        .context("creating specular render texture")?;
    tex.context("no specular render texture")
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::Graphics::Direct3D11::{
        D3D11_CPU_ACCESS_READ, D3D11_MAP_READ, D3D11_USAGE_STAGING,
    };

    #[test]
    fn specular_shader_compiles_and_renders_radial_sheen_and_proximity_rim() {
        let renderer = SpecularRenderer::new_own().expect("D3D11 device + specular.hlsl compile");
        let size = (200u32, 120u32);
        let tex = create_rt_texture(&renderer.device, size.0, size.1).expect("rt tex");
        let mut rtv = None;
        unsafe {
            renderer
                .device
                .CreateRenderTargetView(&tex, None, Some(&mut rtv))
                .expect("rtv");
        }
        let rtv = rtv.unwrap();

        let btn = Box4::new(40.0, 30.0, 120.0, 44.0);
        let item = SpecularItem::button_secondary(btn, 10.0, 1.0, 0.0);
        // Cursor near the left edge inside the button -> should produce bright rim & radial sheen.
        renderer.render_into(&rtv, size, [48.0, 52.0], 1.0, 1.0, &[item]);

        let staging_desc = D3D11_TEXTURE2D_DESC {
            Width: size.0,
            Height: size.1,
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
            renderer
                .device
                .CreateTexture2D(&staging_desc, None, Some(&mut staging))
                .expect("staging");
        }
        let staging = staging.unwrap();
        let mut pixels = vec![0u8; (size.0 * size.1 * 4) as usize];
        unsafe {
            renderer.context.CopyResource(&staging, &tex);
            let mut mapped = Default::default();
            renderer
                .context
                .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .expect("map");
            for y in 0..size.1 {
                let src = (mapped.pData as *const u8).add((y * mapped.RowPitch) as usize);
                let dst = &mut pixels[(y * size.0 * 4) as usize..((y + 1) * size.0 * 4) as usize];
                std::ptr::copy_nonoverlapping(src, dst.as_mut_ptr(), dst.len());
            }
            renderer.context.Unmap(&staging, 0);
        }
        // Left rim pixel (x=41, y=52) should be visibly lit, far outside (x=5, y=5) should be transparent.
        let rim_a = pixels[((52 * size.0 + 41) * 4 + 3) as usize];
        let sheen_a = pixels[((52 * size.0 + 50) * 4 + 3) as usize];
        let outside_a = pixels[((5 * size.0 + 5) * 4 + 3) as usize];
        assert!(rim_a > 40, "expected bright specular rim near cursor, got {rim_a}");
        assert!(sheen_a > 20, "expected radial surface sheen under cursor, got {sheen_a}");
        assert_eq!(outside_a, 0, "expected transparent outside control");
    }
}
