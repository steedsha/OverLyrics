//! The D3D11 side of the am_bg v36 background.
//!
//! [`super::scene`] decides *what* to draw (warm-up steps, swap, cross-fade);
//! this module owns the device objects and runs [`shaders/background.hlsl`]
//! against them. The split keeps the ordering rules testable without a GPU and
//! keeps every unsafe call in one file.
//!
//! ## Resource shape
//!
//! One cover is one [`GpuScene`]: a 200x200 `R8G8B8A8_UNORM` source plus four
//! 200x200 `R16G16B16A16_FLOAT` targets (`acc`, `msh`, `b1`, `b2`). The
//! reference keeps at most three scenes alive (current, previous, pending), and
//! so does this renderer — [`BackgroundRenderer::live_textures`] derives the
//! live count from those slots, so the lifecycle test measures the scenes that
//! actually exist rather than a bookkeeping number that can drift.
//!
//! `acc` is never cleared between steps. That is the feedback: the layer pass
//! discards outside its rotated footprint, so those pixels keep the previous
//! step's value. Clearing it would turn the slow smear into a spinning decal,
//! which is the single easiest way to break this effect while looking plausible.
//!
//! ## Where the pixels go
//!
//! The final pass renders into an offscreen `R8G8B8A8_UNORM` target the size of
//! the window. [`BackgroundRenderer::read_present`] copies it to a staging
//! texture and maps it, which is both the QA path and the current integration
//! path: the bytes feed `create_custom_surface`/`update_custom_surface` in the
//! vendored GPUI fork. Handing the SRV straight to the compositor would avoid
//! the round trip; that is a later optimisation, and the readback keeps this
//! step honest about what the finished frame actually contains.

#![allow(unsafe_code)]

use std::ffi::c_void;

use anyhow::{Context, Result};
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_11_0,
    D3D_FEATURE_LEVEL_11_1, D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST, D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_INDEX_BUFFER, D3D11_BIND_RENDER_TARGET,
    D3D11_BIND_SHADER_RESOURCE, D3D11_BIND_VERTEX_BUFFER, D3D11_BLEND_DESC,
    D3D11_BLEND_INV_SRC_ALPHA, D3D11_BLEND_ONE, D3D11_BLEND_OP_ADD, D3D11_BLEND_SRC_ALPHA,
    D3D11_BUFFER_DESC, D3D11_COLOR_WRITE_ENABLE_ALL,
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_CULL_NONE, D3D11_FILL_SOLID,
    D3D11_FILTER_MIN_MAG_MIP_LINEAR, D3D11_INPUT_ELEMENT_DESC, D3D11_INPUT_PER_VERTEX_DATA,
    D3D11_MAP_READ, D3D11_RASTERIZER_DESC, D3D11_RENDER_TARGET_BLEND_DESC, D3D11_SAMPLER_DESC,
    D3D11_SDK_VERSION, D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC,
    D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_USAGE_DEFAULT, D3D11_USAGE_STAGING, D3D11_VIEWPORT,
    D3D11CreateDevice, ID3D11BlendState, ID3D11Buffer, ID3D11Device, ID3D11DeviceContext,
    ID3D11InputLayout, ID3D11PixelShader, ID3D11RasterizerState, ID3D11RenderTargetView,
    ID3D11SamplerState, ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11VertexShader,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R16_UINT,
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R32G32_FLOAT, DXGI_FORMAT_R8G8B8A8_UNORM,
    DXGI_SAMPLE_DESC,
};
use windows::core::PCSTR;

use super::artwork::RgbaImage;
use super::scene::{BackgroundScene, FramePlan, PresentPlan};

/// The working resolution of the whole pass chain, from `renderer.ts`.
const SIZE: u32 = 200;

/// Vertex stride of the mesh grid: position, uv, from, to.
const MESH_STRIDE: u32 = 32;

/// The shader source is compiled at runtime with `D3DCompile`.
///
/// `build.rs` in the GPUI fork precompiles its own modules with `fxc` in
/// release; this crate cannot assume an SDK is installed, and
/// `d3dcompiler_47.dll` ships with Windows, so `D3DCompile` is the portable
/// choice. Compilation happens once per device (a few milliseconds); the
/// bytecode is then reused for every frame.
#[cfg(not(oly_precompiled_shaders))]
const SHADER_SRC: &str = include_str!("../../shaders/background.hlsl");

/// `renderer.ts` step parameters: omega (deg/s), rotation centre, scale.
const LAYERS: [(f32, f32, f32, f32); 3] = [
    (8.3333333, 0.5, 0.5, 1.0),
    (16.6666667, 0.0, 0.0, 0.82),
    (4.1666667, 0.75, 0.75, 1.0),
];

/// `blurX`/`blurY` sigma, in 200px texels.
const BLUR_SIGMA: f32 = 16.0;

mod resources;
#[cfg(test)]
mod tests;

use resources::*;

/// Sampling window for the final pass, in source-field uv space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sampling {
    pub sample_y: f32,
    pub sample_height: f32,
    pub scrim: [f32; 3],
    /// Dynamic brightness breathing multiplier (1.0 = normal, <1.0 paused, >1.0 bass pulse).
    pub breath: f32,
    /// Optional drum-beat onset flash intensity (`0.0..=1.0`, `0.0` when disabled).
    pub beat_flash: f32,
    /// Elastic subwoofer spring displacement (`-0.35..=1.0`, `0.0` when disabled).
    pub beat_wobble: f32,
}

impl Default for Sampling {
    fn default() -> Self {
        // `renderer.ts`'s default `sampling`.
        Self {
            sample_y: 0.21875,
            sample_height: 0.5625,
            scrim: [0.0, 0.0, 0.0],
            breath: 1.0,
            beat_flash: 0.0,
            beat_wobble: 0.0,
        }
    }
}

/// Which of a scene's four intermediates to read back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Slot {
    Acc,
    Mesh,
    BlurX,
    BlurY,
}

/// A 200x200 RGBA float field, row 0 at the top.
#[derive(Clone, Debug, PartialEq)]
pub struct Field {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<f32>,
}

impl Field {
    pub fn pixel(&self, x: u32, y: u32) -> [f32; 4] {
        let i = ((y * self.width + x) * 4) as usize;
        [
            self.rgba[i],
            self.rgba[i + 1],
            self.rgba[i + 2],
            self.rgba[i + 3],
        ]
    }
}

/// The constant block, laid out to match `cbuffer BackgroundParams`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
struct Params {
    layer: [f32; 4],
    final_: [f32; 4],
    final2: [f32; 4],
    scrim: [f32; 4],
    dir: [f32; 2],
    sigma: f32,
    mesh: f32,
    swap: f32,
    alpha: f32,
    target: [f32; 2],
}

/// 96 bytes, which is `size_of::<Params>()` and a multiple of 16.
const PARAMS_BYTES: usize = 96;

impl Params {
    fn to_bytes(self) -> [u8; PARAMS_BYTES] {
        let mut out = [0u8; PARAMS_BYTES];
        let mut at = 0;
        let mut put = |v: f32| {
            out[at..at + 4].copy_from_slice(&v.to_le_bytes());
            at += 4;
        };
        for v in self.layer {
            put(v);
        }
        for v in self.final_ {
            put(v);
        }
        for v in self.final2 {
            put(v);
        }
        for v in self.scrim {
            put(v);
        }
        for v in self.dir {
            put(v);
        }
        put(self.sigma);
        put(self.mesh);
        put(self.swap);
        put(self.alpha);
        for v in self.target {
            put(v);
        }
        debug_assert_eq!(at, PARAMS_BYTES);
        out
    }
}

struct Target {
    _texture: ID3D11Texture2D,
    srv: ID3D11ShaderResourceView,
    rtv: ID3D11RenderTargetView,
}

/// One cover's textures and its exposure.
struct GpuScene {
    _source: ID3D11Texture2D,
    source_view: ID3D11ShaderResourceView,
    acc: Target,
    mesh: Target,
    blur_x: Target,
    blur_y: Target,
    gain: f32,
    scrim: f32,
    mono_factor: f32,
    light_paper_mix: f32,
}

impl GpuScene {
    fn target(&self, slot: Slot) -> &Target {
        match slot {
            Slot::Acc => &self.acc,
            Slot::Mesh => &self.mesh,
            Slot::BlurX => &self.blur_x,
            Slot::BlurY => &self.blur_y,
        }
    }
}

struct Pipelines {
    quad_vs: ID3D11VertexShader,
    final_vs: ID3D11VertexShader,
    mesh_vs: ID3D11VertexShader,
    layer_ps: ID3D11PixelShader,
    blur_ps: ID3D11PixelShader,
    mix_ps: ID3D11PixelShader,
    final_ps: ID3D11PixelShader,
    copy_ps: ID3D11PixelShader,
    mesh_layout: ID3D11InputLayout,
    mesh_vertices: ID3D11Buffer,
    mesh_indices: ID3D11Buffer,
    index_count: u32,
}

/// The am_bg v36 renderer.
pub struct BackgroundRenderer {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    owns_device: bool,
    pipelines: Pipelines,
    params: ID3D11Buffer,
    sampler: ID3D11SamplerState,
    blend_opaque: ID3D11BlendState,
    blend_alpha: ID3D11BlendState,
    raster: ID3D11RasterizerState,

    scene: BackgroundScene,
    current: Option<GpuScene>,
    previous: Option<GpuScene>,
    pending: Option<GpuScene>,

    present_texture: ID3D11Texture2D,
    present_rtv: ID3D11RenderTargetView,
    present_srv: ID3D11ShaderResourceView,
    present_size: (u32, u32),
    hdr_16f: bool,
    needs_present: bool,
    last_present: Option<(PresentPlan, Sampling)>,
    present_epoch: u64,
    field_staging: Option<ID3D11Texture2D>,
    present_staging: Option<(ID3D11Texture2D, (u32, u32))>,
}

impl BackgroundRenderer {
    /// Creates a private device. The QA tests use this; the application will use
    /// [`Self::from_device`] with the device GPUI already owns, so there is
    /// exactly one `ID3D11Device` in the process.
    pub fn new_own() -> Result<Self> {
        let mut device: Option<ID3D11Device> = None;
        let mut context: Option<ID3D11DeviceContext> = None;
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&[
                    D3D_FEATURE_LEVEL_11_1,
                    D3D_FEATURE_LEVEL_11_0,
                    D3D_FEATURE_LEVEL_10_1,
                ]),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None::<*mut D3D_FEATURE_LEVEL>,
                Some(&mut context),
            )
            .context("creating a D3D11 device for the background renderer")?;
        }
        let device = device.context("D3D11CreateDevice returned no device")?;
        let context = context.context("D3D11CreateDevice returned no context")?;
        let mut renderer = Self::from_device(device, context)?;
        renderer.owns_device = true;
        Ok(renderer)
    }

    /// Builds the renderer on an existing device.
    pub fn from_device(device: ID3D11Device, context: ID3D11DeviceContext) -> Result<Self> {
        let pipelines = Pipelines::new(&device)?;
        let sampler = create_sampler(&device)?;
        let params = create_params(&device)?;
        let blend_opaque = create_blend(&device, false)?;
        let blend_alpha = create_blend(&device, true)?;
        let raster = create_rasterizer(&device)?;
        let (present_texture, present_rtv) = create_target_present(&device, 1272, 843, false)?;
        let present_srv = create_srv(&device, &present_texture)?;
        Ok(Self {
            device,
            context,
            owns_device: false,
            pipelines,
            params,
            sampler,
            blend_opaque,
            blend_alpha,
            raster,
            scene: BackgroundScene::new(),
            current: None,
            previous: None,
            pending: None,
            present_texture,
            present_rtv,
            present_srv,
            present_size: (1272, 843),
            hdr_16f: false,
            needs_present: false,
            last_present: None,
            present_epoch: 0,
            field_staging: None,
            present_staging: None,
        })
    }

    pub fn is_hdr_precision(&self) -> bool {
        self.hdr_16f
    }

    /// Switches the present target between BGRA8 (SDR) and RGBA16F (HDR / lossless Fusion input).
    pub fn set_hdr_precision(&mut self, hdr_16f: bool) -> Result<()> {
        if self.hdr_16f == hdr_16f {
            return Ok(());
        }
        let (width, height) = self.present_size;
        let (texture, rtv) = create_target_present(&self.device, width, height, hdr_16f)?;
        let srv = create_srv(&self.device, &texture)?;
        self.present_texture = texture;
        self.present_rtv = rtv;
        self.present_srv = srv;
        self.hdr_16f = hdr_16f;
        self.present_staging = None;
        self.needs_present = self.current.is_some();
        Ok(())
    }

    /// Resizes the offscreen present target. Called when the window resizes.
    pub fn resize(&mut self, width: u32, height: u32) -> Result<()> {
        let width = width.max(1);
        let height = height.max(1);
        if (width, height) == self.present_size {
            return Ok(());
        }
        let (texture, rtv) = create_target_present(&self.device, width, height, self.hdr_16f)?;
        let srv = create_srv(&self.device, &texture)?;
        self.present_texture = texture;
        self.present_rtv = rtv;
        self.present_srv = srv;
        self.present_size = (width, height);
        self.needs_present = self.current.is_some();
        Ok(())
    }

    /// Grows the offscreen present target in 256px buckets during interactive resizes
    /// or mode transitions so rapid bounds changes never reallocate every frame.
    pub fn resize_bucketed(&mut self, width: u32, height: u32) -> Result<()> {
        let need_w = width.max(1);
        let need_h = height.max(1);
        if self.present_size.0 >= need_w && self.present_size.1 >= need_h {
            return Ok(());
        }
        let alloc_w = need_w.next_multiple_of(256);
        let alloc_h = need_h.next_multiple_of(256);
        self.resize(alloc_w, alloc_h)
    }

    pub fn present_size(&self) -> (u32, u32) {
        self.present_size
    }

    /// The GPU texture the final background pass renders into (BGRA8, same
    /// device, `present_size` pixels). The shell registers it once with the
    /// fork as a GPU custom surface and repaints the scene over it per frame —
    /// no CPU readback on this path. Re-register after device loss (the fork
    /// clears registered surfaces when its device is rebuilt).
    pub fn present_texture_handle(&self) -> &ID3D11Texture2D {
        &self.present_texture
    }

    /// Cached SRV of [`Self::present_texture_handle`] for zero-copy shader sampling
    /// (e.g. `FusionCompositor`).
    pub fn present_srv(&self) -> &ID3D11ShaderResourceView {
        &self.present_srv
    }

    /// Installs a cover. Any earlier pending cover is released, exactly as
    /// `setArtwork` drops `pending` before building the new scene.
    pub fn set_artwork(&mut self, prepared: &super::artwork::PreparedArtwork) -> Result<()> {
        self.pending = None;
        let scene = GpuScene::new(
            &self.device,
            &prepared.source,
            prepared.gain as f32,
            prepared.mono_factor,
            prepared.light_paper_mix,
        )?;
        // `setArtwork` clears `acc` to opaque black once, right after the four
        // targets exist. D3D11 leaves a fresh texture's contents undefined, so
        // without this the first warm-up steps would blend three layer copies
        // onto whatever the driver happened to hand back.
        unsafe {
            self.context
                .ClearRenderTargetView(&scene.acc.rtv, &[0.0, 0.0, 0.0, 1.0]);
        }
        self.pending = Some(scene);
        self.scene.set_artwork(self.scene.time());
        Ok(())
    }

    /// Monotonically incremented each time `present` actually redraws `present_texture`.
    pub fn present_epoch(&self) -> u64 {
        self.present_epoch
    }

    /// Drops every scene, as `renderer.clear()` does.
    pub fn clear(&mut self) {
        self.scene.clear();
        self.current = None;
        self.previous = None;
        self.pending = None;
        self.needs_present = false;
        self.last_present = None;
    }

    /// How many scene textures are alive right now.
    ///
    /// Derived from the slots rather than incremented by hand. The reference
    /// keeps a `Set` of textures and deletes them on drop; a counter here would
    /// have to be decremented on every drop path, and the first path that
    /// forgets turns the lifecycle test into a check of the counter instead of
    /// the textures. One live scene owns five (source, acc, msh, b1, b2) and at
    /// most three scenes are resident (current, previous, pending), so the
    /// ceiling this can report is 15.
    pub fn live_textures(&self) -> u64 {
        let alive = [
            self.current.is_some(),
            self.previous.is_some(),
            self.pending.is_some(),
        ];
        5 * alive.iter().filter(|slot| **slot).count() as u64
    }

    pub fn is_ready(&self) -> bool {
        self.scene.is_ready()
    }

    pub fn has_work(&self) -> bool {
        self.scene.has_work()
    }

    /// Advances one display frame and renders it.
    ///
    /// `times` are the 60 Hz simulation steps this frame earned; `now` is the
    /// display timestamp used for the 550 ms cross-fade.
    pub fn tick(&mut self, times: &[f64], now: f64, sampling: Sampling) -> Result<()> {
        let plan = self.scene.tick(times, now);
        self.run_plan(&plan, now, sampling)
    }

    fn run_plan(&mut self, plan: &FramePlan, now: f64, sampling: Sampling) -> Result<()> {
        // Destructure so the disjoint field borrows below are explicit: the
        // step helper needs `&mut GpuScene` while every device object is
        // borrowed immutably.
        let Self {
            context,
            pipelines,
            params,
            sampler,
            blend_opaque,
            raster,
            pending,
            ..
        } = self;

        if let Some((start, count)) = plan.warmup {
            let scene = pending
                .as_mut()
                .context("a warm-up plan without a pending scene")?;
            for k in 0..count {
                // `renderer.ts` decrements `warm` inside the loop, so each step
                // advances by one 60 Hz tick.
                let at = start + f64::from(k) / 60.0;
                run_step(context, pipelines, params, sampler, blend_opaque, raster, scene, at)?;
            }
        }

        if plan.swapped {
            // `previous = current; current = pending; pending = None`, dropping
            // the scene that was fading out.
            self.previous = self.current.take();
            self.current = self.pending.take();
        }

        {
            let Self {
                context,
                pipelines,
                params,
                sampler,
                blend_opaque,
                raster,
                current,
                ..
            } = self;
            if let Some(scene) = current.as_mut() {
                for &t in &plan.steps {
                    run_step(context, pipelines, params, sampler, blend_opaque, raster, scene, t)?;
                }
            }
        }

        if let Some(present) = plan.present {
            // Skip redundant full-res final passes on high-refresh displays (e.g. 239 Hz)
            // when neither the 60 Hz simulation field, cross-fade plan, nor sampling changed.
            let dirty = !plan.steps.is_empty()
                || plan.swapped
                || self.needs_present
                || self.last_present != Some((present, sampling));
            if dirty {
                self.present(present, sampling)?;
                self.last_present = Some((present, sampling));
                self.present_epoch = self.present_epoch.wrapping_add(1);
                self.needs_present = false;
            }
        } else if self.needs_present && self.current.is_some() {
            let present = self.scene.present_plan(now).unwrap_or(PresentPlan {
                previous: None,
                current: 1.0,
            });
            self.present(present, sampling)?;
            self.last_present = Some((present, sampling));
            self.present_epoch = self.present_epoch.wrapping_add(1);
            self.needs_present = false;
        }

        if !self.scene.has_work() {
            self.previous = None;
        }
        Ok(())
    }

    fn present(&mut self, plan: PresentPlan, sampling: Sampling) -> Result<()> {
        let (width, height) = self.present_size;
        unsafe {
            self.context
                .OMSetRenderTargets(Some(&[Some(self.present_rtv.clone())]), None);
            self.context
                .ClearRenderTargetView(&self.present_rtv, &[0.0, 0.0, 0.0, 1.0]);
            self.context.RSSetViewports(Some(&[D3D11_VIEWPORT {
                TopLeftX: 0.0,
                TopLeftY: 0.0,
                Width: width as f32,
                Height: height as f32,
                MinDepth: 0.0,
                MaxDepth: 1.0,
            }]));
        }

        if let Some(previous_opacity) = plan.previous {
            unsafe {
                self.context.OMSetBlendState(&self.blend_opaque, None, u32::MAX);
            }
            let scene = self
                .previous
                .as_ref()
                .context("a cross-fade plan without a previous scene")?;
            self.present_one(scene, previous_opacity, sampling)?;
        }

        unsafe {
            self.context.OMSetBlendState(&self.blend_alpha, None, u32::MAX);
        }
        {
            let scene = self
                .current
                .as_ref()
                .context("a present plan without a current scene")?;
            self.present_one(scene, plan.current, sampling)?;
        }
        unsafe {
            self.context.OMSetBlendState(&self.blend_opaque, None, u32::MAX);
        }
        Ok(())
    }

    fn present_one(&self, scene: &GpuScene, opacity: f64, sampling: Sampling) -> Result<()> {
        let s = scene.scrim;
        let params = Params {
            layer: [
                self.scene.time() as f32,
                scene.mono_factor,
                sampling.beat_flash.clamp(0.0, 2.5),
                sampling.beat_wobble.clamp(-1.25, 2.5),
            ],
            final_: [if self.hdr_16f { 2.0 } else { 1.0 }, 0.0, 1.0, scene.gain],
            final2: [
                sampling.sample_y * SIZE as f32,
                sampling.sample_height * SIZE as f32,
                SIZE as f32,
                opacity as f32,
            ],
            scrim: [s * 0.6, s * 0.85, s, sampling.breath.max(0.05)],
            mesh: scene.light_paper_mix,
            target: [self.present_size.0 as f32, self.present_size.1 as f32],
            ..Params::default()
        };
        self.upload(&params)?;

        unsafe {
            self.context.VSSetShader(&self.pipelines.final_vs, None);
            self.context.PSSetShader(&self.pipelines.final_ps, None);
            self.context.IASetInputLayout(None::<&ID3D11InputLayout>);
            self.context
                .IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            self.context
                .PSSetShaderResources(0, Some(&[Some(scene.blur_y.srv.clone())]));
            self.context.PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            self.context.Draw(4, 0);
        }
        Ok(())
    }

    /// Reads one of the four intermediates back as float.
    ///
    /// Row 0 is the top of the field. WebGL's `readPixels` on the same target
    /// returns row 0 at the bottom, so the parity test flips before comparing.
    pub fn read_field(&mut self, slot: Slot) -> Result<Field> {
        let scene = self
            .current
            .as_ref()
            .or(self.pending.as_ref())
            .context("no scene to read")?;
        let target = scene.target(slot);
        if self.field_staging.is_none() {
            let staging = create_staging(&self.device, SIZE, SIZE, DXGI_FORMAT_R16G16B16A16_FLOAT)?;
            self.field_staging = Some(staging);
        }
        let staging = self.field_staging.as_ref().unwrap();
        unsafe {
            self.context.CopyResource(staging, &target._texture);
            let mut mapped = Default::default();
            self.context
                .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .context("mapping the field staging texture")?;
            let mut rgba = Vec::with_capacity((SIZE * SIZE * 4) as usize);
            for y in 0..SIZE {
                let row = (mapped.pData as *const u8).add((y * mapped.RowPitch) as usize);
                let halves = std::slice::from_raw_parts(row as *const u16, (SIZE * 4) as usize);
                for &h in halves {
                    rgba.push(half_to_f32(h));
                }
            }
            self.context.Unmap(staging, 0);
            Ok(Field {
                width: SIZE,
                height: SIZE,
                rgba,
            })
        }
    }

    /// Reads the composed frame as RGBA8, row 0 at the top.
    ///
    /// The present target is BGRA8 so the window can register it verbatim as a
    /// swap-chain-ordered surface. This readback keeps the QA contract in RGB
    /// order: the staging copy is BGRA8 and the two colour channels are
    /// swapped while the rows are copied out.
    pub fn read_present(&mut self) -> Result<RgbaImage> {
        anyhow::ensure!(!self.hdr_16f, "read_present only supports BGRA8 SDR targets");
        let (width, height) = self.present_size;
        let need_new = self
            .present_staging
            .as_ref()
            .is_none_or(|(_, sz)| *sz != (width, height));
        if need_new {
            let staging = create_staging(&self.device, width, height, DXGI_FORMAT_B8G8R8A8_UNORM)?;
            self.present_staging = Some((staging, (width, height)));
        }
        let staging = &self.present_staging.as_ref().unwrap().0;
        unsafe {
            self.context.CopyResource(staging, &self.present_texture);
            let mut mapped = Default::default();
            self.context
                .Map(staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .context("mapping the present staging texture")?;
            let mut pixels = vec![0u8; (width * height * 4) as usize];
            for y in 0..height {
                let src = (mapped.pData as *const u8).add((y * mapped.RowPitch) as usize);
                let dst = &mut pixels[(y * width * 4) as usize..((y + 1) * width * 4) as usize];
                for x in 0..width as usize {
                    let s = src.add(x * 4);
                    dst[x * 4] = *s.add(2);
                    dst[x * 4 + 1] = *s.add(1);
                    dst[x * 4 + 2] = *s.add(0);
                    dst[x * 4 + 3] = *s.add(3);
                }
            }
            self.context.Unmap(staging, 0);
            Ok(RgbaImage::new(width, height, pixels))
        }
    }

    fn upload(&self, params: &Params) -> Result<()> {
        let bytes = params.to_bytes();
        crate::d3d::upload_dynamic_cbuffer(&self.context, &self.params, &bytes)?;
        unsafe {
            self.context
                .VSSetConstantBuffers(0, Some(&[Some(self.params.clone())]));
            self.context
                .PSSetConstantBuffers(0, Some(&[Some(self.params.clone())]));
        }
        Ok(())
    }
}

impl Drop for BackgroundRenderer {
    fn drop(&mut self) {
        self.clear();
        self.field_staging = None;
        self.present_staging = None;
        if self.owns_device {
            // Nothing else to do: the COM references below drop with the struct.
        }
    }
}

/// Runs one simulation step: three layer draws, mesh, blurX, blurY, mix.
///
/// The blend and rasterizer states are owned by [`BackgroundRenderer`] and
/// passed in rather than created here: a warm-up tick runs this up to
/// [`MAX_WARM_PER_TICK`] times, and creating a state object per pass would
/// churn COM objects on the frame that matters most.
///
/// The rasterizer state is `CULL_NONE` because WebGL starts with `CULL_FACE`
/// disabled, and D3D11 does not: the default state culls back faces, which
/// would silently drop one of the two triangles of every mesh quad.
fn run_step(
    context: &ID3D11DeviceContext,
    pipelines: &Pipelines,
    params: &ID3D11Buffer,
    sampler: &ID3D11SamplerState,
    blend_opaque: &ID3D11BlendState,
    raster: &ID3D11RasterizerState,
    scene: &mut GpuScene,
    t: f64,
) -> Result<()> {
    unsafe {
        context.VSSetConstantBuffers(0, Some(&[Some(params.clone())]));
        context.PSSetConstantBuffers(0, Some(&[Some(params.clone())]));
    }
    let upload = |p: &Params| -> Result<()> {
        let bytes = p.to_bytes();
        crate::d3d::upload_dynamic_cbuffer(context, params, &bytes)
    };
    let bind = |target: &Target| unsafe {
        context.OMSetRenderTargets(Some(&[Some(target.rtv.clone())]), None);
        context.RSSetState(raster);
        context.RSSetViewports(Some(&[D3D11_VIEWPORT {
            TopLeftX: 0.0,
            TopLeftY: 0.0,
            Width: SIZE as f32,
            Height: SIZE as f32,
            MinDepth: 0.0,
            MaxDepth: 1.0,
        }]));
    };
    let quad = |srv: &ID3D11ShaderResourceView| unsafe {
        context.VSSetShader(&pipelines.quad_vs, None);
        context.IASetInputLayout(None::<&ID3D11InputLayout>);
        context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
        context.PSSetShaderResources(0, Some(&[Some(srv.clone())]));
        context.PSSetSamplers(0, Some(&[Some(sampler.clone())]));
        context.Draw(4, 0);
    };

    // ---- layer: three rotated copies straight into `acc`, no clear.
    bind(&scene.acc);
    unsafe {
        context.OMSetBlendState(blend_opaque, None, u32::MAX);
    }
    unsafe { context.PSSetShader(&pipelines.layer_ps, None) };
    for (omega, cx, cy, scale) in LAYERS {
        // `uAng = -omega * (t + 28) * PI / 180`, with the +28 s phase from the
        // reference. The HLSL shader evaluates `cos(-p_layer.x)` and
        // `sin(-p_layer.x)` like the GLSL does, so the sign has to arrive
        // here already negated: passing a positive angle flips the rotation
        // direction, which a symmetric field would hide.
        let angle = -omega * (t as f32 + 28.0) * std::f32::consts::PI / 180.0;
        upload(&Params {
            layer: [angle, cx, cy, scale],
            swap: 0.0,
            ..Params::default()
        })?;
        quad(&scene.source_view);
    }

    // ---- mesh: clear `msh` to opaque black, then deform `acc` into it.
    bind(&scene.mesh);
    unsafe {
        context.ClearRenderTargetView(&scene.mesh.rtv, &[0.0, 0.0, 0.0, 1.0]);
        context.OMSetBlendState(blend_opaque, None, u32::MAX);
        context.VSSetShader(&pipelines.mesh_vs, None);
        context.PSSetShader(&pipelines.copy_ps, None);
        context.PSSetShaderResources(0, Some(&[Some(scene.acc.srv.clone())]));
        context.PSSetSamplers(0, Some(&[Some(sampler.clone())]));
        context.IASetInputLayout(&pipelines.mesh_layout);
        context.IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLELIST);
        let buffers = [Some(pipelines.mesh_vertices.clone())];
        let strides = [MESH_STRIDE];
        let offsets = [0u32];
        context.IASetVertexBuffers(
            0,
            1,
            Some(buffers.as_ptr()),
            Some(strides.as_ptr()),
            Some(offsets.as_ptr()),
        );
        context.IASetIndexBuffer(&pipelines.mesh_indices, DXGI_FORMAT_R16_UINT, 0);
    }
    let u = t as f32 + 28.0;
    let morph = 0.5 * ((0.897598 * u).sin().asin() + 0.35 * (0.371 * u).sin()) / 1.25;
    upload(&Params {
        mesh: morph,
        ..Params::default()
    })?;
    unsafe { context.DrawIndexed(pipelines.index_count, 0, 0) };

    // ---- blurX, then blurY.
    bind(&scene.blur_x);
    unsafe {
        context.OMSetBlendState(blend_opaque, None, u32::MAX);
        context.PSSetShader(&pipelines.blur_ps, None);
    }
    upload(&Params {
        dir: [1.0 / SIZE as f32, 0.0],
        sigma: BLUR_SIGMA,
        ..Params::default()
    })?;
    quad(&scene.mesh.srv);

    bind(&scene.blur_y);
    unsafe { context.PSSetShader(&pipelines.blur_ps, None) };
    upload(&Params {
        dir: [0.0, 1.0 / SIZE as f32],
        sigma: BLUR_SIGMA,
        ..Params::default()
    })?;
    quad(&scene.blur_x.srv);

    // ---- mix back into `acc` with alpha 1 (an overwrite, but the reference
    // uses the alpha blend state here and the result must match if it changes).
    bind(&scene.acc);
    unsafe {
        context.PSSetShader(&pipelines.mix_ps, None);
    }
    upload(&Params {
        alpha: 1.0,
        ..Params::default()
    })?;
    quad(&scene.blur_y.srv);

    Ok(())
}

impl GpuScene {
    fn new(
        device: &ID3D11Device,
        source: &RgbaImage,
        gain: f32,
        mono_factor: f32,
        light_paper_mix: f32,
    ) -> Result<Self> {
        let source_texture = create_texture_rgba8(device, SIZE, SIZE, &source.pixels)?;
        let source_view = create_srv(device, &source_texture)?;
        let n = (source.width * source.height).max(1) as f32;
        let mean_y: f32 = source
            .pixels
            .chunks_exact(4)
            .map(|px| (0.3 * px[0] as f32 + 0.59 * px[1] as f32 + 0.11 * px[2] as f32) / 255.0)
            .sum::<f32>()
            / n;
        let light_paper_mix = light_paper_mix.clamp(0.0, 1.0);
        let scrim = ((mean_y - 0.18) * 0.45).clamp(0.04, 0.18) * (1.0 - 0.58 * light_paper_mix);
        Ok(Self {
            _source: source_texture,
            source_view,
            acc: create_target_float(device)?,
            mesh: create_target_float(device)?,
            blur_x: create_target_float(device)?,
            blur_y: create_target_float(device)?,
            gain,
            scrim,
            mono_factor,
            light_paper_mix,
        })
    }
}
