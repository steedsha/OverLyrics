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

use anyhow::{anyhow, Context, Result};
use windows::core::PCSTR;
use windows::Win32::Foundation::HMODULE;
use windows::Win32::Graphics::Direct3D::Fxc::{
    D3DCompile, D3DCOMPILE_ENABLE_STRICTNESS, D3DCOMPILE_OPTIMIZATION_LEVEL3,
};
use windows::Win32::Graphics::Direct3D::{
    ID3DBlob, ID3DInclude, D3D_DRIVER_TYPE_HARDWARE, D3D_FEATURE_LEVEL, D3D_FEATURE_LEVEL_10_1,
    D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1, D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11CreateDevice, ID3D11BlendState, ID3D11Buffer, ID3D11Device, ID3D11DeviceContext,
    ID3D11PixelShader, ID3D11RasterizerState, ID3D11RenderTargetView, ID3D11SamplerState,
    ID3D11ShaderResourceView, ID3D11Texture2D, ID3D11VertexShader, D3D11_BIND_CONSTANT_BUFFER,
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_BLEND_DESC, D3D11_BLEND_ONE,
    D3D11_BLEND_OP_ADD, D3D11_BLEND_ZERO, D3D11_BUFFER_DESC, D3D11_COLOR_WRITE_ENABLE_ALL,
    D3D11_COMPARISON_ALWAYS, D3D11_CPU_ACCESS_READ, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
    D3D11_CULL_NONE, D3D11_FILL_SOLID, D3D11_FILTER_MIN_MAG_MIP_LINEAR, D3D11_MAP_READ,
    D3D11_RASTERIZER_DESC, D3D11_RENDER_TARGET_BLEND_DESC, D3D11_SAMPLER_DESC, D3D11_SDK_VERSION,
    D3D11_SUBRESOURCE_DATA, D3D11_TEXTURE2D_DESC, D3D11_TEXTURE_ADDRESS_CLAMP, D3D11_USAGE_DEFAULT,
    D3D11_USAGE_STAGING, D3D11_VIEWPORT,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_FORMAT_R8G8B8A8_UNORM, DXGI_SAMPLE_DESC,
};

use super::{Material, Rect};

/// The shader source is compiled at runtime with `D3DCompile` (see the module
/// documentation of `background::gpu` for why).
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

/// Physical Liquid Glass parameters matching Figma's native `GLASS` effect
/// plus layered stroke, inner shadows, and drop shadows.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FigmaGlassSpec {
    pub corner_radius: f32,
    pub corner_smoothing: f32,
    pub frost_radius: f32,
    pub refraction: f32,
    pub depth: f32,
    pub dispersion: f32,
    pub splay: f32,
    pub light_angle_deg: f32,
    pub light_intensity: f32,
    pub fill_alpha: f32,
    pub stroke_weight: f32,
    pub stroke_top_alpha: f32,
    pub stroke_mid_alpha: f32,
    pub stroke_bot_alpha: f32,
    pub inner_top_y: f32,
    pub inner_top_blur: f32,
    pub inner_top_alpha: f32,
    pub inner_bot_y: f32,
    pub inner_bot_blur: f32,
    pub inner_bot_alpha: f32,
    pub drop1_y: f32,
    pub drop1_blur: f32,
    pub drop1_alpha: f32,
    pub drop2_y: f32,
    pub drop2_blur: f32,
    pub drop2_alpha: f32,
    pub opacity: f32,
}

impl FigmaGlassSpec {
    /// Figma Community-X `frost veil` (`1:53`): zero refraction, 31px frost, 100px bevel, dual inner/drop shadows.
    pub const fn frost_veil() -> Self {
        Self {
            corner_radius: 74.0,
            corner_smoothing: 0.6,
            frost_radius: 31.0,
            refraction: 0.0,
            depth: 100.0,
            dispersion: 1.0,
            splay: 0.0,
            light_angle_deg: -60.0,
            light_intensity: 1.0,
            fill_alpha: 0.06,
            stroke_weight: 2.5,
            stroke_top_alpha: 1.0,
            stroke_mid_alpha: 0.5,
            stroke_bot_alpha: 1.0,
            inner_top_y: 3.0,
            inner_top_blur: 5.0,
            inner_top_alpha: 1.0,
            inner_bot_y: -6.0,
            inner_bot_blur: 10.0,
            inner_bot_alpha: 0.6,
            drop1_y: 40.0,
            drop1_blur: 70.0,
            drop1_alpha: 0.18,
            drop2_y: 8.0,
            drop2_blur: 14.0,
            drop2_alpha: 0.12,
            opacity: 1.0,
        }
    }

    /// Figma Community-X `clear crystal` (`1:39`): zero blur, full refraction, 60px bevel, subtle dispersion.
    pub const fn clear_crystal() -> Self {
        Self {
            frost_radius: 0.0,
            refraction: 1.0,
            depth: 60.0,
            dispersion: 0.08,
            ..Self::frost_veil()
        }
    }

    /// Figma Community-X `lens bulge` (`1:25`): 74px frost + full refraction, 60px bevel.
    pub const fn lens_bulge() -> Self {
        Self {
            frost_radius: 74.0,
            refraction: 1.0,
            depth: 60.0,
            dispersion: 0.08,
            drop1_alpha: 0.16,
            drop2_alpha: 0.0,
            ..Self::frost_veil()
        }
    }

    /// Figma Community-X `prism warp` (`1:11`): 6px frost, full refraction + full dispersion + splay, 100px bevel.
    pub const fn prism_warp() -> Self {
        Self {
            corner_radius: 74.0,
            corner_smoothing: 0.0,
            frost_radius: 6.0,
            refraction: 1.0,
            depth: 100.0,
            dispersion: 1.0,
            splay: 1.0,
            light_angle_deg: 213.0,
            light_intensity: 0.35,
            fill_alpha: 0.0,
            stroke_weight: 1.0,
            stroke_top_alpha: 0.65,
            stroke_mid_alpha: 0.65,
            stroke_bot_alpha: 0.65,
            inner_top_y: 1.8,
            inner_top_blur: 1.8,
            inner_top_alpha: 1.0,
            inner_bot_y: 0.0,
            inner_bot_blur: 0.0,
            inner_bot_alpha: 0.0,
            drop1_y: 40.0,
            drop1_blur: 170.0,
            drop1_alpha: 0.17,
            drop2_y: 0.0,
            drop2_blur: 0.0,
            drop2_alpha: 0.0,
            opacity: 1.0,
        }
    }

    /// Adapts any of the 4 Figma Liquid Glass presets for dark-style smoked glass controls & panels:
    /// clean obsidian tint that preserves optical refraction, tight hairline rim (no wide white inner fog),
    /// and grounded drop shadow over either light or neutral canvases.
    pub fn for_dark(mut self) -> Self {
        let dark_fill = if self.fill_alpha <= 0.01 {
            0.40 // prism_warp: clearer smoked crystal
        } else if self.frost_radius <= 1.0 {
            0.48 // clear_crystal: transparent smoked glass
        } else {
            0.56 // frost_veil / lens_bulge: luminous smoked glass matching oly-ui-lab
        };
        self.fill_alpha = -dark_fill;
        self.stroke_weight = self.stroke_weight.min(1.25);
        self.stroke_top_alpha *= 0.34;
        self.stroke_mid_alpha *= 0.10;
        self.stroke_bot_alpha *= 0.18;
        // Replace the wide 35-42px light-mode white inner fog with a tight 3-4px glass edge lip.
        self.inner_top_y = self.inner_top_y.min(2.0);
        self.inner_top_blur = self.inner_top_blur.min(4.0);
        self.inner_top_alpha *= 0.18;
        self.inner_bot_y = self.inner_bot_y.clamp(-2.0, 2.0);
        self.inner_bot_blur = self.inner_bot_blur.min(4.0);
        self.inner_bot_alpha *= 0.08;
        self.light_intensity *= 0.78;
        self.drop1_alpha = (self.drop1_alpha * 1.35).clamp(0.18, 0.32);
        self.drop2_alpha = (self.drop2_alpha * 1.45).clamp(0.0, 0.22);
        self
    }

    /// Adapts any of the 4 Figma Liquid Glass presets for the Pure Liquid Glass (`Clear`) theme:
    /// delicate hairline specular rim (never a thick white plastic shell), preserved preset optical
    /// character, and subtle smoked veil for crisp white ink over dark immersive backdrops.
    pub fn for_clear(mut self) -> Self {
        self.fill_alpha = -0.16;
        self.frost_radius = (self.frost_radius * 0.35).clamp(0.0, 18.0);
        self.refraction = self.refraction.max(0.85);
        self.dispersion = self.dispersion.max(0.14);
        self.stroke_weight = self.stroke_weight.min(1.0);
        self.stroke_top_alpha = 0.36;
        self.stroke_mid_alpha = 0.10;
        self.stroke_bot_alpha = 0.20;
        self.inner_top_y = self.inner_top_y.min(1.8);
        self.inner_top_blur = self.inner_top_blur.min(3.5);
        self.inner_top_alpha *= 0.16;
        self.inner_bot_y = self.inner_bot_y.clamp(-1.8, 1.8);
        self.inner_bot_blur = self.inner_bot_blur.min(3.5);
        self.inner_bot_alpha *= 0.08;
        self.light_intensity = (self.light_intensity * 0.72).min(0.45);
        self.drop1_alpha = (self.drop1_alpha * 1.10).clamp(0.14, 0.24);
        self.drop2_alpha = (self.drop2_alpha * 1.05).clamp(0.0, 0.14);
        self
    }

    /// Adapts this preset to any [`crate::theme::ThemeMode`].
    pub fn for_theme(self, mode: crate::theme::ThemeMode) -> Self {
        match mode {
            crate::theme::ThemeMode::Light => self,
            crate::theme::ThemeMode::Dark => self.for_dark(),
            crate::theme::ThemeMode::Clear => self.for_clear(),
        }
    }

    /// Adapts an already-themed spec for secondary overlays (menus/dropdowns vs modal dialogs),
    /// preserving the active preset's optical character (`frost_radius`, `refraction`, `dispersion`,
    /// `splay`, `corner_smoothing`) while scaling bevel depth & drop shadow for smaller overlays.
    pub fn for_overlay(mut self, mode: crate::theme::ThemeMode, is_modal: bool) -> Self {
        self.depth = if is_modal {
            (self.depth * 0.72).clamp(22.0, 56.0)
        } else {
            (self.depth * 0.48).clamp(16.0, 40.0)
        };
        match mode {
            crate::theme::ThemeMode::Light => {
                // Keep ClearCrystal / PrismWarp genuinely transparent in Light mode (like oly-ui-lab),
                // while frosted presets carry enough luminous veil for crisp dark text even over dark covers.
                if self.frost_radius <= 8.0 {
                    self.fill_alpha = (self.fill_alpha + if is_modal { 0.08 } else { 0.06 })
                        .clamp(0.06, 0.16);
                } else if is_modal {
                    self.fill_alpha = (self.fill_alpha + 0.44).clamp(0.48, 0.56);
                } else {
                    self.fill_alpha = (self.fill_alpha + 0.32).clamp(0.36, 0.44);
                }
                self.stroke_weight = self.stroke_weight.min(1.5);
                self.stroke_top_alpha *= 0.82;
                self.stroke_mid_alpha *= 0.50;
                self.stroke_bot_alpha *= 0.72;
                self.inner_top_y = self.inner_top_y.min(2.2);
                self.inner_top_blur = self.inner_top_blur.min(4.5);
                self.inner_top_alpha *= 0.42;
                self.inner_bot_y = self.inner_bot_y.clamp(-2.5, 2.5);
                self.inner_bot_blur = self.inner_bot_blur.min(5.5);
                self.inner_bot_alpha *= 0.28;
            }
            crate::theme::ThemeMode::Dark => {
                let mag = self.fill_alpha.abs() + if is_modal { 0.08 } else { 0.04 };
                self.fill_alpha = -mag.min(0.64);
            }
            crate::theme::ThemeMode::Clear => {
                self.fill_alpha = if is_modal { -0.14 } else { -0.10 };
            }
        }
        self.drop1_y = if is_modal { 18.0 } else { 14.0 };
        self.drop1_blur = if is_modal { 32.0 } else { 24.0 };
        self.drop2_y = 4.0;
        self.drop2_blur = 10.0;
        self
    }

    /// Adapts an already-themed spec for compact pill/circle glass surfaces (floating search bars,
    /// circular action buttons, or dragging segmented lenses). Uses true Euclidean circle/pill SDF
    /// (`corner_smoothing = 0.0`) so circles never look like rounded squares.
    pub fn for_pill(mut self, min_dim: f32, is_lens: bool, opacity: f32) -> Self {
        self.corner_radius = (min_dim * 0.5).max(3.0);
        self.corner_smoothing = 0.0;
        self.frost_radius = (self.frost_radius * 0.08).clamp(0.0, 2.2);
        self.refraction = self.refraction.max(0.32);
        self.depth = (self.depth * 0.35).clamp(3.0, (min_dim * 0.42).max(3.0));
        self.fill_alpha = if self.fill_alpha < 0.0 {
            let cap = if is_lens { 0.18 } else { 0.56 };
            -self.fill_alpha.abs().min(cap)
        } else {
            self.fill_alpha.min(0.10)
        };
        self.stroke_weight = if min_dim < 14.0 { 1.0 } else { 1.4 };
        self.inner_top_alpha *= 0.38;
        self.inner_bot_alpha *= 0.25;
        self.drop1_y = if min_dim < 14.0 { 3.0 } else { 6.0 };
        self.drop1_blur = if min_dim < 14.0 { 8.0 } else { 14.0 };
        self.drop1_alpha *= 0.58;
        self.drop2_y = if min_dim < 14.0 { 1.0 } else { 2.0 };
        self.drop2_blur = if min_dim < 14.0 { 3.0 } else { 4.0 };
        self.drop2_alpha *= 0.58;
        self.opacity = opacity.clamp(0.0, 1.0);
        self
    }
}

/// Named Figma Community-X Liquid Glass material presets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum FigmaGlassPreset {
    #[default]
    FrostVeil,
    ClearCrystal,
    LensBulge,
    PrismWarp,
}

impl FigmaGlassPreset {
    pub const ALL: [Self; 4] = [
        Self::FrostVeil,
        Self::ClearCrystal,
        Self::LensBulge,
        Self::PrismWarp,
    ];

    pub const fn label(self) -> &'static str {
        match self {
            Self::FrostVeil => "Frost Veil",
            Self::ClearCrystal => "Clear Crystal",
            Self::LensBulge => "Lens Bulge",
            Self::PrismWarp => "Prism Warp",
        }
    }

    pub const fn spec(self) -> FigmaGlassSpec {
        match self {
            Self::FrostVeil => FigmaGlassSpec::frost_veil(),
            Self::ClearCrystal => FigmaGlassSpec::clear_crystal(),
            Self::LensBulge => FigmaGlassSpec::lens_bulge(),
            Self::PrismWarp => FigmaGlassSpec::prism_warp(),
        }
    }

    pub fn spec_for(self, mode: crate::theme::ThemeMode) -> FigmaGlassSpec {
        self.spec().for_theme(mode)
    }

    pub fn from_config_str(s: &str) -> Self {
        match s {
            "clear_crystal" | "clear" => Self::ClearCrystal,
            "lens_bulge" | "lens" => Self::LensBulge,
            "prism_warp" | "prism" => Self::PrismWarp,
            _ => Self::FrostVeil,
        }
    }

    pub const fn as_config_str(self) -> &'static str {
        match self {
            Self::ClearCrystal => "clear_crystal",
            Self::FrostVeil => "frost_veil",
            Self::LensBulge => "lens_bulge",
            Self::PrismWarp => "prism_warp",
        }
    }
}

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

/// Pipelines and vertex data shared by every panel render.
struct Pipelines {
    quad_vs: ID3D11VertexShader,
    glass_ps: ID3D11PixelShader,
}

/// The glass pass renderer. Owns its own D3D11 device when built with
/// [`GlassRenderer::new_own`] (tests, offline QA) or borrows an external one
/// with [`GlassRenderer::from_device`] (the eventual GPUI integration).
pub struct GlassRenderer {
    device: ID3D11Device,
    context: ID3D11DeviceContext,
    pipelines: Pipelines,
    params: ID3D11Buffer,
    sampler: ID3D11SamplerState,
    liquid: [f32; 4],
    light: [f32; 4],
    figma: [[f32; 4]; 7],
    blend_opaque: ID3D11BlendState,
    raster: ID3D11RasterizerState,
    /// Region-sized intermediates, recreated when the region size changes.
    /// The two blur intermediates are RGBA16F so the separable kernel is
    /// quantised once (at the composite) exactly like the CPU reference; the
    /// output is RGBA8, the format the caller consumes.
    scratch: [Option<Target>; 2],
    output: Option<(ID3D11Texture2D, ID3D11RenderTargetView)>,
    scratch_size: (u32, u32),
}

impl Drop for GlassRenderer {
    fn drop(&mut self) {
        // Release the scratch targets before the device goes away.
        self.scratch = [None, None];
        self.output = None;
    }
}

/// Cached DXBC bytecode for the glass vertex and pixel shaders so `D3DCompile`
/// runs at most once per process instead of stalling the UI thread on every `GlassPanel::create`.
fn cached_shader_bytecode() -> Result<&'static (Vec<u8>, Vec<u8>)> {
    static BYTECODE: std::sync::OnceLock<std::result::Result<(Vec<u8>, Vec<u8>), String>> =
        std::sync::OnceLock::new();
    let res = BYTECODE.get_or_init(|| {
        let vs = compile("quad_vertex", "vs_4_1").map_err(|e| format!("{e:#}"))?;
        let ps = compile("glass_fragment", "ps_4_1").map_err(|e| format!("{e:#}"))?;
        Ok((blob_bytes(&vs).to_vec(), blob_bytes(&ps).to_vec()))
    });
    match res {
        Ok(pair) => Ok(pair),
        Err(msg) => Err(anyhow!("{msg}")),
    }
}

/// Creates the D3D11 shader objects from the cached DXBC bytecode.
fn make_pipelines(device: &ID3D11Device) -> Result<Pipelines> {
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
    Ok(Pipelines {
        quad_vs: quad_vs.context("no glass vertex shader")?,
        glass_ps: glass_ps.context("no glass pixel shader")?,
    })
}

fn blob_bytes(blob: &ID3DBlob) -> &[u8] {
    unsafe {
        std::slice::from_raw_parts(blob.GetBufferPointer() as *const u8, blob.GetBufferSize())
    }
}

impl GlassRenderer {
    /// Builds a renderer on its own hardware D3D11 device (tests, QA).
    pub fn new_own() -> Result<Self> {
        let mut device = None;
        let mut context = None;
        let levels = [
            D3D_FEATURE_LEVEL_11_1,
            D3D_FEATURE_LEVEL_11_0,
            D3D_FEATURE_LEVEL_10_1,
        ];
        unsafe {
            D3D11CreateDevice(
                None,
                D3D_DRIVER_TYPE_HARDWARE,
                HMODULE::default(),
                D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                Some(&levels),
                D3D11_SDK_VERSION,
                Some(&mut device),
                None::<*mut D3D_FEATURE_LEVEL>,
                Some(&mut context),
            )
            .context("creating a D3D11 device for the glass pass")?;
        }
        let device = device.context("D3D11CreateDevice returned no device")?;
        let context = context.context("D3D11CreateDevice returned no context")?;
        Ok(Self::from_device_inner(device, context))
    }

    /// Builds a renderer over an existing device/context pair.
    pub fn from_device(device: ID3D11Device, context: ID3D11DeviceContext) -> Self {
        Self::from_device_inner(device, context)
    }

    fn from_device_inner(device: ID3D11Device, context: ID3D11DeviceContext) -> Self {
        let pipelines = make_pipelines(&device).expect("creating the glass pipelines");
        let params = create_params(&device).expect("creating the glass constant buffer");
        let sampler = create_sampler(&device).expect("creating the glass sampler");
        let blend_opaque = create_blend(&device).expect("creating the glass blend state");
        let raster = create_rasterizer(&device).expect("creating the glass rasterizer");
        Self {
            device,
            context,
            pipelines,
            params,
            sampler,
            liquid: [0.0, 12.0, 0.0, 1.0],
            light: [0.25, 0.05, 0.0, 0.0],
            figma: [[0.0; 4]; 7],
            blend_opaque,
            raster,
            scratch: [None, None],
            output: None,
            scratch_size: (0, 0),
        }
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
        self.ensure_scratch(request.region)?;

        let params = self.params_for(request, 0.0, 1.0);
        // Pass 0: horizontal blur into scratch[0].
        self.run_pass(
            &params,
            [1.0, 0.0],
            0.0,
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
            [0.0, 1.0],
            1.0,
            Some(&scratch0_srv),
            &self.scratch[1].as_ref().unwrap().rtv,
        )?;
        // Pass 2: composite. `pass.w` carries the capture's channel order, which
        // survives the per-channel blur. A caller-supplied target is written
        // directly so a composited window panel needs no extra copy.
        let pass2 = Params {
            pass: [0.0, 0.0, 2.0, if source_bgra { 1.0 } else { 0.0 }],
            ..params
        };
        let scratch1_srv = self.scratch[1].as_ref().unwrap().srv.clone();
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
        let result = self.run_pass(&pass2, [0.0, 0.0], 2.0, Some(&scratch1_srv), output_rtv);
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
        let staging = create_staging(&self.device, region.0, region.1)?;
        unsafe {
            self.context.CopyResource(&staging, target);
            let mut mapped = Default::default();
            self.context
                .Map(&staging, 0, D3D11_MAP_READ, 0, Some(&mut mapped))
                .context("mapping the glass staging texture")?;
            let mut pixels = vec![0u8; (region.0 * region.1 * 4) as usize];
            for y in 0..region.1 {
                let src = (mapped.pData as *const u8).add((y * mapped.RowPitch) as usize);
                let dst =
                    &mut pixels[(y * region.0 * 4) as usize..((y + 1) * region.0 * 4) as usize];
                std::ptr::copy_nonoverlapping(src, dst.as_mut_ptr(), dst.len());
            }
            self.context.Unmap(&staging, 0);
            Ok(pixels)
        }
    }

    /// Uploads the scene capture into a scratch-sized texture and returns its
    /// SRV. The texture lives for this call only (the upload is per render).
    fn upload_scene(&self, request: &GlassRequest<'_>) -> Result<Option<ID3D11ShaderResourceView>> {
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
        Ok(Some(view.context("no scene SRV")?))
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

    /// Runs one pass into `target`, binding `source` (or none for pass 0's
    /// special case of an uploaded scene).
    fn run_pass(
        &self,
        params: &Params,
        _direction: [f32; 2],
        pass_index: f64,
        source: Option<&ID3D11ShaderResourceView>,
        target: &ID3D11RenderTargetView,
    ) -> Result<()> {
        let (w, h) = (self.scratch_size.0, self.scratch_size.1);
        unsafe {
            self.context
                .OMSetRenderTargets(Some(&[Some(target.clone())]), None);
            self.context
                .ClearRenderTargetView(target, &[0.0, 0.0, 0.0, 1.0]);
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
                .OMSetBlendState(&self.blend_opaque, None, u32::MAX);
            self.upload(params)?;

            self.context.VSSetShader(&self.pipelines.quad_vs, None);
            self.context.PSSetShader(&self.pipelines.glass_ps, None);
            self.context
                .IASetPrimitiveTopology(D3D_PRIMITIVE_TOPOLOGY_TRIANGLESTRIP);
            if let Some(view) = source {
                self.context
                    .PSSetShaderResources(0, Some(&[Some(view.clone())]));
            }
            self.context
                .PSSetSamplers(0, Some(&[Some(self.sampler.clone())]));
            self.context.Draw(4, 0);
            // Unbind to avoid a feedback loop on the next pass.
            self.context.PSSetShaderResources(0, Some(&[None]));
        }
        let _ = pass_index;
        Ok(())
    }

    fn upload(&self, params: &Params) -> Result<()> {
        let bytes = params.to_bytes();
        unsafe {
            self.context.UpdateSubresource(
                &self.params,
                0,
                None,
                bytes.as_ptr() as *const c_void,
                0,
                0,
            );
            self.context
                .VSSetConstantBuffers(0, Some(&[Some(self.params.clone())]));
            self.context
                .PSSetConstantBuffers(0, Some(&[Some(self.params.clone())]));
        }
        Ok(())
    }

    fn ensure_output(&mut self, region: (u32, u32)) -> Result<()> {
        if self.output.is_none() || self.scratch_size != region {
            let (texture, rtv) = create_output_target(&self.device, region.0, region.1)?;
            self.output = Some((texture, rtv));
        }
        Ok(())
    }

    fn ensure_scratch(&mut self, region: (u32, u32)) -> Result<()> {
        if self.scratch_size != region {
            let a = create_target(&self.device, region.0, region.1)?;
            let b = create_target(&self.device, region.0, region.1)?;
            let out = create_target_rgba8(&self.device, region.0, region.1)?;
            self.scratch = [Some(a), Some(b)];
            self.output = Some(out);
            self.scratch_size = region;
        }
        Ok(())
    }
}

// ------------------------------------------------------------------ helpers

fn create_target(device: &ID3D11Device, width: u32, height: u32) -> Result<Target> {
    // RGBA16F: the blur intermediates must not quantise between the two
    // passes (the CPU reference keeps full precision until the final store).
    let desc = D3D11_TEXTURE2D_DESC {
        Width: width,
        Height: height,
        MipLevels: 1,
        ArraySize: 1,
        Format: DXGI_FORMAT_R16G16B16A16_FLOAT,
        SampleDesc: DXGI_SAMPLE_DESC {
            Count: 1,
            Quality: 0,
        },
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut texture = None;
    unsafe {
        device
            .CreateTexture2D(&desc, None, Some(&mut texture))
            .context("creating a glass scratch target")?;
    }
    let texture = texture.context("CreateTexture2D returned no target")?;
    let mut view = None;
    unsafe {
        device
            .CreateShaderResourceView(&texture, None, Some(&mut view))
            .context("creating the scratch SRV")?;
    }
    let srv = view.context("no scratch SRV")?;
    let mut rtv = None;
    unsafe {
        device
            .CreateRenderTargetView(&texture, None, Some(&mut rtv))
            .context("creating the scratch RTV")?;
    }
    Ok(Target {
        _texture: texture,
        srv,
        rtv: rtv.context("no scratch RTV")?,
    })
}

fn create_target_rgba8(
    device: &ID3D11Device,
    width: u32,
    height: u32,
) -> Result<(ID3D11Texture2D, ID3D11RenderTargetView)> {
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
        BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut texture = None;
    unsafe {
        device
            .CreateTexture2D(&desc, None, Some(&mut texture))
            .context("creating the glass output target")?;
    }
    let texture = texture.context("CreateTexture2D returned no output")?;
    let mut rtv = None;
    unsafe {
        device
            .CreateRenderTargetView(&texture, None, Some(&mut rtv))
            .context("creating the glass output RTV")?;
    }
    Ok((texture, rtv.context("no glass output RTV")?))
}

/// The final RGBA8 output target for the composite pass.
fn create_output_target(
    device: &ID3D11Device,
    width: u32,
    height: u32,
) -> Result<(ID3D11Texture2D, ID3D11RenderTargetView)> {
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
        BindFlags: D3D11_BIND_RENDER_TARGET.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
    };
    let mut texture = None;
    unsafe {
        device
            .CreateTexture2D(&desc, None, Some(&mut texture))
            .context("creating the glass output target")?;
    }
    let texture = texture.context("CreateTexture2D returned no output texture")?;
    let mut rtv = None;
    unsafe {
        device
            .CreateRenderTargetView(&texture, None, Some(&mut rtv))
            .context("creating the glass output RTV")?;
    }
    Ok((texture, rtv.context("no output RTV")?))
}

fn create_staging(device: &ID3D11Device, width: u32, height: u32) -> Result<ID3D11Texture2D> {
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
        Usage: D3D11_USAGE_STAGING,
        BindFlags: 0,
        CPUAccessFlags: D3D11_CPU_ACCESS_READ.0 as u32,
        MiscFlags: 0,
    };
    let mut texture = None;
    unsafe {
        device
            .CreateTexture2D(&desc, None, Some(&mut texture))
            .context("creating the glass staging texture")?;
    }
    texture.context("CreateTexture2D returned no staging texture")
}

fn create_params(device: &ID3D11Device) -> Result<ID3D11Buffer> {
    let desc = D3D11_BUFFER_DESC {
        ByteWidth: (PARAMS_BYTES.div_ceil(16) * 16) as u32,
        Usage: D3D11_USAGE_DEFAULT,
        BindFlags: D3D11_BIND_CONSTANT_BUFFER.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: 0,
        StructureByteStride: 0,
    };
    let mut buffer = None;
    unsafe {
        device
            .CreateBuffer(&desc, None, Some(&mut buffer))
            .context("creating the glass constant buffer")?;
    }
    buffer.context("CreateBuffer returned no constant buffer")
}

fn create_sampler(device: &ID3D11Device) -> Result<ID3D11SamplerState> {
    let desc = D3D11_SAMPLER_DESC {
        Filter: D3D11_FILTER_MIN_MAG_MIP_LINEAR,
        AddressU: D3D11_TEXTURE_ADDRESS_CLAMP,
        AddressV: D3D11_TEXTURE_ADDRESS_CLAMP,
        AddressW: D3D11_TEXTURE_ADDRESS_CLAMP,
        MipLODBias: 0.0,
        MaxAnisotropy: 1,
        ComparisonFunc: D3D11_COMPARISON_ALWAYS,
        BorderColor: [0.0; 4],
        MinLOD: 0.0,
        MaxLOD: f32::MAX,
    };
    let mut sampler = None;
    unsafe {
        device
            .CreateSamplerState(&desc, Some(&mut sampler))
            .context("creating the glass sampler")?;
    }
    sampler.context("CreateSamplerState returned no sampler")
}

fn create_blend(device: &ID3D11Device) -> Result<ID3D11BlendState> {
    let rt = D3D11_RENDER_TARGET_BLEND_DESC {
        BlendEnable: false.into(),
        SrcBlend: D3D11_BLEND_ONE,
        DestBlend: D3D11_BLEND_ZERO,
        BlendOp: D3D11_BLEND_OP_ADD,
        SrcBlendAlpha: D3D11_BLEND_ONE,
        DestBlendAlpha: D3D11_BLEND_ONE,
        BlendOpAlpha: D3D11_BLEND_OP_ADD,
        RenderTargetWriteMask: D3D11_COLOR_WRITE_ENABLE_ALL.0 as u8,
    };
    let mut desc = D3D11_BLEND_DESC::default();
    desc.RenderTarget[0] = rt;
    let mut state = None;
    unsafe {
        device
            .CreateBlendState(&desc, Some(&mut state))
            .context("creating the glass blend state")?;
    }
    state.context("CreateBlendState returned no state")
}

fn create_rasterizer(device: &ID3D11Device) -> Result<ID3D11RasterizerState> {
    let desc = D3D11_RASTERIZER_DESC {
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
    let mut state = None;
    unsafe {
        device
            .CreateRasterizerState(&desc, Some(&mut state))
            .context("creating the glass rasterizer")?;
    }
    state.context("CreateRasterizerState returned no rasterizer")
}

fn compile(entry: &str, target: &str) -> Result<ID3DBlob> {
    let mut entry_z = Vec::with_capacity(entry.len() + 1);
    entry_z.extend_from_slice(entry.as_bytes());
    entry_z.push(0);
    let mut target_z = Vec::with_capacity(target.len() + 1);
    target_z.extend_from_slice(target.as_bytes());
    target_z.push(0);

    let mut blob: Option<ID3DBlob> = None;
    let mut errors: Option<ID3DBlob> = None;
    let hr = unsafe {
        D3DCompile(
            SHADER_SRC.as_ptr() as *const c_void,
            SHADER_SRC.len(),
            PCSTR::from_raw(c"glass.hlsl".as_ptr() as *const u8),
            None,
            None::<&ID3DInclude>,
            PCSTR::from_raw(entry_z.as_ptr()),
            PCSTR::from_raw(target_z.as_ptr()),
            D3DCOMPILE_ENABLE_STRICTNESS | D3DCOMPILE_OPTIMIZATION_LEVEL3,
            0,
            &mut blob,
            Some(&mut errors),
        )
    };
    if hr.is_err() {
        let detail = errors
            .map(|e| unsafe {
                String::from_utf8_lossy(std::slice::from_raw_parts(
                    e.GetBufferPointer() as *const u8,
                    e.GetBufferSize(),
                ))
                .into_owned()
            })
            .unwrap_or_else(|| format!("{hr:?}"));
        return Err(anyhow!("compiling {entry} ({target}): {detail}"));
    }
    blob.context("D3DCompile returned no bytecode")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_params_block_is_sixteen_floating_point_vec4s() {
        assert_eq!(PARAMS_BYTES, 256);
        assert_eq!(PARAMS_BYTES % 16, 0);
    }

    #[test]
    fn figma_all_four_presets_compile_and_render_distinctly() {
        let mut renderer = GlassRenderer::new_own().expect("D3D11 device + glass.hlsl compile");
        let region = (200u32, 200u32);
        // Synthetic high-contrast vertical black bar over #E8E8E9 near the left bevel.
        let mut scene = vec![0xE8u8; (region.0 * region.1 * 4) as usize];
        for y in 0..region.1 {
            for x in 0..region.0 {
                let idx = ((y * region.0 + x) * 4) as usize;
                let dark = (68..92).contains(&x) && (60..140).contains(&y);
                let v = if dark { 0u8 } else { 0xE8u8 };
                scene[idx] = v;
                scene[idx + 1] = v;
                scene[idx + 2] = v;
                scene[idx + 3] = 255;
            }
        }
        let panel = Rect {
            left: 40.0,
            top: 40.0,
            width: 120.0,
            height: 120.0,
        };
        let presets = [
            FigmaGlassSpec::frost_veil(),
            FigmaGlassSpec::clear_crystal(),
            FigmaGlassSpec::lens_bulge(),
            FigmaGlassSpec::prism_warp(),
        ];
        let mut outputs = Vec::new();
        for spec in presets {
            renderer.set_figma_glass(Some(spec), 1.0);
            let mut mat = Material::popover_clear();
            mat.blur_px = spec.frost_radius as f64;
            mat.radius = 28.0;
            let req = GlassRequest {
                material: &mat,
                panel,
                region,
                scene: &scene,
            };
            renderer.render(&req).expect("render figma preset");
            let out = renderer.read_output(region).expect("read output");
            // Panel center should be opaque and outer drop shadow should be visible.
            let center_idx = ((100 * region.0 + 100) * 4) as usize;
            assert!(out[center_idx + 3] > 240);
            let shadow_idx = ((172 * region.0 + 100) * 4) as usize;
            assert!(out[shadow_idx + 3] > 3);
            outputs.push(out);
        }
        // Prism Warp (index 3) should exhibit real chromatic dispersion (R != B) along the refracted edge.
        let prism = &outputs[3];
        let max_rb_diff = (44..84)
            .map(|x| {
                let idx = ((100 * region.0 + x) * 4) as usize;
                prism[idx].abs_diff(prism[idx + 2])
            })
            .max()
            .unwrap_or(0);
        assert!(
            max_rb_diff >= 8,
            "expected visible prism chromatic dispersion (R vs B diff), got {max_rb_diff}"
        );
    }

    #[test]
    fn the_params_block_serialises_in_declaration_order() {
        let params = Params {
            region: [1.0, 2.0, 3.0, 4.0],
            panel: [5.0, 6.0, 7.0, 8.0],
            tint: [9.0, 10.0, 11.0, 12.0],
            rim_hi: [13.0, 14.0, 15.0, 16.0],
            rim_lo: [17.0, 18.0, 19.0, 20.0],
            tuning: [21.0, 22.0, 23.0, 24.0],
            pass: [25.0, 0.0, 1.0, 2.0],
            liquid: [3.0, 12.0, 0.16, 1.0],
            light: [0.25, 0.05, 0.8, 0.0],
            ..Params::default()
        };
        let bytes = params.to_bytes();
        for (index, value) in [
            1.0f32, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0, 13.0, 14.0, 15.0,
            16.0, 17.0, 18.0, 19.0, 20.0, 21.0, 22.0, 23.0, 24.0, 25.0, 0.0, 1.0, 2.0, 3.0, 12.0,
            0.16, 1.0, 0.25, 0.05, 0.8, 0.0,
        ]
        .iter()
        .enumerate()
        {
            let stored = f32::from_le_bytes(bytes[index * 4..index * 4 + 4].try_into().unwrap());
            assert_eq!(stored, *value, "slot {index}");
        }
    }

    #[test]
    fn figma_presets_preserve_optical_identity_across_themes_overlays_and_pills() {
        use crate::theme::ThemeMode;

        // Clear Crystal stays 0px frost in Light, Dark, Clear, and Overlays.
        for mode in [ThemeMode::Light, ThemeMode::Dark, ThemeMode::Clear] {
            let base = FigmaGlassPreset::ClearCrystal.spec_for(mode);
            assert_eq!(base.frost_radius, 0.0);
            let menu = base.for_overlay(mode, false);
            assert_eq!(menu.frost_radius, 0.0);
            assert!(menu.depth < base.depth);
            let modal = base.for_overlay(mode, true);
            assert_eq!(modal.frost_radius, 0.0);
            assert!(modal.depth > menu.depth);
        }

        // Dark uses negative smoked fill_alpha; Clear uses near-zero fill_alpha.
        assert!(FigmaGlassPreset::FrostVeil.spec_for(ThemeMode::Dark).fill_alpha < -0.5);
        assert!(FigmaGlassPreset::FrostVeil.spec_for(ThemeMode::Clear).fill_alpha <= 0.03);
        // Light ClearCrystal stays crystal-clear on overlays, while FrostVeil carries a frosted veil.
        assert!(
            FigmaGlassPreset::ClearCrystal
                .spec_for(ThemeMode::Light)
                .for_overlay(ThemeMode::Light, true)
                .fill_alpha
                <= 0.18
        );
        assert!(
            FigmaGlassPreset::FrostVeil
                .spec_for(ThemeMode::Light)
                .for_overlay(ThemeMode::Light, true)
                .fill_alpha
                >= 0.24
        );

        // Pills force true Euclidean circle/pill SDF (corner_smoothing == 0.0) and cap dark lens opacity.
        let dark_lens = FigmaGlassPreset::PrismWarp
            .spec_for(ThemeMode::Dark)
            .for_pill(36.0, true, 0.75);
        assert_eq!(dark_lens.corner_smoothing, 0.0);
        assert!((dark_lens.corner_radius - 18.0).abs() < 0.01);
        assert!(dark_lens.fill_alpha.abs() <= 0.18 + 0.001);
        assert!((dark_lens.opacity - 0.75).abs() < 0.001);
    }

    #[test]
    fn figma_glass_preserves_translucency_over_semi_transparent_dwm_backdrop() {
        let mut renderer = GlassRenderer::new_own().expect("d3d11 device");
        let region = (128u32, 128u32);
        // Simulated Lyrics-mode DWM tint: premultiplied dark grey at alpha = 0.29 (~74/255).
        let mut scene = vec![0u8; (region.0 * region.1 * 4) as usize];
        for px in scene.chunks_exact_mut(4) {
            px[0] = 7;
            px[1] = 7;
            px[2] = 8;
            px[3] = 74;
        }
        let mut spec = FigmaGlassPreset::FrostVeil
            .spec_for(crate::theme::ThemeMode::Clear)
            .for_overlay(crate::theme::ThemeMode::Clear, false);
        spec.fill_alpha = -0.18;
        renderer.set_figma_glass(Some(spec), 1.0);
        let request = GlassRequest {
            material: &Material::popover_clear(),
            panel: Rect {
                left: 20.0,
                top: 20.0,
                width: 88.0,
                height: 88.0,
            },
            region,
            scene: &scene,
        };
        renderer
            .render(&request)
            .expect("semi-transparent glass render");
        let out = renderer.read_output(region).expect("read output");
        let center_idx = ((64 * region.0 + 64) * 4) as usize;
        let center_a = out[center_idx + 3];
        // Must remain genuinely translucent (not an opaque black brick at alpha ~255).
        assert!(
            (80..=160).contains(&center_a),
            "expected translucent alpha over DWM backdrop, got {center_a}"
        );
    }
}
