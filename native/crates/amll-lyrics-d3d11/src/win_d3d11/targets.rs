//! Offscreen D3D11 render targets with lazy R8_UNORM blur & bloom pools.
//!
//! Only `present` (BGRA8, shared with GPUI) is allocated eagerly on resize.
//! The 6-texture DoF blur pyramid (3.3 MB @ 1080p in R8_UNORM vs 15.0 MB BGRA8)
//! and 4-texture bloom pyramid (0.8 MB @ 1080p in R8_UNORM vs 3.1 MB BGRA8) are
//! allocated on first use and released cleanly when disabled or hidden.

use anyhow::{Context, Result};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_CPU_ACCESS_WRITE,
    D3D11_MAP_WRITE_DISCARD, D3D11_MAPPED_SUBRESOURCE, D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT,
    D3D11_USAGE_DYNAMIC, ID3D11Device, ID3D11DeviceContext, ID3D11RenderTargetView,
    ID3D11ShaderResourceView, ID3D11Texture2D,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R8_UNORM, DXGI_SAMPLE_DESC,
};

pub(super) const BLUR_LUT_HEIGHT: usize = 256;

pub(super) struct TexTarget {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) texture: ID3D11Texture2D,
    pub(super) rtv: ID3D11RenderTargetView,
    pub(super) srv: ID3D11ShaderResourceView,
}

impl TexTarget {
    pub(super) fn new_format(
        device: &ID3D11Device,
        width: u32,
        height: u32,
        format: DXGI_FORMAT,
        label: &str,
    ) -> Result<Self> {
        let width = width.max(1);
        let height = height.max(1);
        let desc = D3D11_TEXTURE2D_DESC {
            Width: width,
            Height: height,
            MipLevels: 1,
            ArraySize: 1,
            Format: format,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DEFAULT,
            BindFlags: (D3D11_BIND_RENDER_TARGET.0 | D3D11_BIND_SHADER_RESOURCE.0) as u32,
            CPUAccessFlags: 0,
            MiscFlags: 0,
        };
        let mut tex = None;
        unsafe { device.CreateTexture2D(&desc, None, Some(&mut tex)) }
            .with_context(|| format!("CreateTexture2D({label})"))?;
        let texture = tex.with_context(|| format!("null texture ({label})"))?;

        let mut rtv = None;
        let mut srv = None;
        unsafe {
            device.CreateRenderTargetView(&texture, None, Some(&mut rtv))?;
            device.CreateShaderResourceView(&texture, None, Some(&mut srv))?;
        }
        Ok(Self {
            width,
            height,
            texture,
            rtv: rtv.context("RTV")?,
            srv: srv.context("SRV")?,
        })
    }

    pub(super) fn new_bgra(
        device: &ID3D11Device,
        width: u32,
        height: u32,
        label: &str,
    ) -> Result<Self> {
        Self::new_format(device, width, height, DXGI_FORMAT_B8G8R8A8_UNORM, label)
    }

    pub(super) fn new_r8(
        device: &ID3D11Device,
        width: u32,
        height: u32,
        label: &str,
    ) -> Result<Self> {
        Self::new_format(device, width, height, DXGI_FORMAT_R8_UNORM, label)
    }
}

/// 1x256 dynamic R8_UNORM texture encoding `eval_blur_norm(y)` for O(1) per-pixel lookup.
pub(super) struct BlurLutTexture {
    texture: ID3D11Texture2D,
    pub(super) srv: ID3D11ShaderResourceView,
}

impl BlurLutTexture {
    pub(super) fn new(device: &ID3D11Device) -> Result<Self> {
        let desc = D3D11_TEXTURE2D_DESC {
            Width: 1,
            Height: BLUR_LUT_HEIGHT as u32,
            MipLevels: 1,
            ArraySize: 1,
            Format: DXGI_FORMAT_R8_UNORM,
            SampleDesc: DXGI_SAMPLE_DESC { Count: 1, Quality: 0 },
            Usage: D3D11_USAGE_DYNAMIC,
            BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
            CPUAccessFlags: D3D11_CPU_ACCESS_WRITE.0 as u32,
            MiscFlags: 0,
        };
        let mut tex = None;
        unsafe { device.CreateTexture2D(&desc, None, Some(&mut tex)) }
            .context("CreateTexture2D(blur lut)")?;
        let texture = tex.context("null blur lut texture")?;
        let mut srv = None;
        unsafe { device.CreateShaderResourceView(&texture, None, Some(&mut srv)) }
            .context("CreateShaderResourceView(blur lut)")?;
        Ok(Self {
            texture,
            srv: srv.context("null blur lut srv")?,
        })
    }

    pub(super) fn upload(
        &self,
        context: &ID3D11DeviceContext,
        lut: &[u8; BLUR_LUT_HEIGHT],
    ) -> Result<()> {
        let mut mapped = D3D11_MAPPED_SUBRESOURCE::default();
        unsafe {
            context
                .Map(&self.texture, 0, D3D11_MAP_WRITE_DISCARD, 0, Some(&mut mapped))
                .context("Map(blur lut)")?;
            let pitch = mapped.RowPitch as usize;
            let dst = mapped.pData as *mut u8;
            for (y, &val) in lut.iter().enumerate() {
                *dst.add(y * pitch) = val;
            }
            context.Unmap(&self.texture, 0);
        }
        Ok(())
    }
}

/// Lazily allocated single-channel R8_UNORM Dual Kawase DoF pyramid.
pub(super) struct BlurTargets {
    pub(super) defocus: TexTarget,
    pub(super) blur_half_a: TexTarget,
    pub(super) blur_quarter_mid: TexTarget,
    pub(super) blur_quarter: TexTarget,
    pub(super) blur_eighth: TexTarget,
    pub(super) blur_half_b: TexTarget,
    pub(super) lut: BlurLutTexture,
}

impl BlurTargets {
    pub(super) fn new(device: &ID3D11Device, width: u32, height: u32) -> Result<Self> {
        let half_w = (width / 2).max(1);
        let half_h = (height / 2).max(1);
        let quarter_w = (width / 4).max(1);
        let quarter_h = (height / 4).max(1);
        let eighth_w = (width / 8).max(1);
        let eighth_h = (height / 8).max(1);
        Ok(Self {
            defocus: TexTarget::new_r8(device, width, height, "lyric defocus r8")?,
            blur_half_a: TexTarget::new_r8(device, half_w, half_h, "blur half a r8")?,
            blur_quarter_mid: TexTarget::new_r8(device, quarter_w, quarter_h, "blur quarter mid r8")?,
            blur_quarter: TexTarget::new_r8(device, quarter_w, quarter_h, "blur quarter r8")?,
            blur_eighth: TexTarget::new_r8(device, eighth_w, eighth_h, "blur eighth r8")?,
            blur_half_b: TexTarget::new_r8(device, half_w, half_h, "blur half b r8")?,
            lut: BlurLutTexture::new(device)?,
        })
    }
}

/// Lazily allocated single-channel R8_UNORM Dual Kawase bloom pyramid.
pub(super) struct BloomTargets {
    pub(super) bloom_half: TexTarget,
    pub(super) bloom_core: TexTarget,
    pub(super) bloom_quarter: TexTarget,
    pub(super) bloom_eighth: TexTarget,
}

impl BloomTargets {
    pub(super) fn new(device: &ID3D11Device, width: u32, height: u32) -> Result<Self> {
        let half_w = (width / 2).max(1);
        let half_h = (height / 2).max(1);
        let quarter_w = (width / 4).max(1);
        let quarter_h = (height / 4).max(1);
        let eighth_w = (width / 8).max(1);
        let eighth_h = (height / 8).max(1);
        Ok(Self {
            bloom_half: TexTarget::new_r8(device, half_w, half_h, "bloom half r8")?,
            bloom_core: TexTarget::new_r8(device, quarter_w, quarter_h, "bloom core r8")?,
            bloom_quarter: TexTarget::new_r8(device, quarter_w, quarter_h, "bloom quarter r8")?,
            bloom_eighth: TexTarget::new_r8(device, eighth_w, eighth_h, "bloom eighth r8")?,
        })
    }
}

/// Lazily allocated half-res R8_UNORM Dual-Kawase pyramid for silky ~16px Gaussian
/// ambient lyric shadows on seamless bright covers (`brat`, `honeybee`). Zero VRAM on dark covers.
pub(super) struct AmbientShadowTargets {
    pub(super) half_a: TexTarget,
    pub(super) quarter_a: TexTarget,
    pub(super) eighth: TexTarget,
    pub(super) quarter_b: TexTarget,
    pub(super) half_b: TexTarget,
}

impl AmbientShadowTargets {
    pub(super) fn new(device: &ID3D11Device, width: u32, height: u32) -> Result<Self> {
        let half_w = (width / 2).max(1);
        let half_h = (height / 2).max(1);
        let quarter_w = (width / 4).max(1);
        let quarter_h = (height / 4).max(1);
        let eighth_w = (width / 8).max(1);
        let eighth_h = (height / 8).max(1);
        Ok(Self {
            half_a: TexTarget::new_r8(device, half_w, half_h, "ambient shadow half a r8")?,
            quarter_a: TexTarget::new_r8(device, quarter_w, quarter_h, "ambient shadow quarter a r8")?,
            eighth: TexTarget::new_r8(device, eighth_w, eighth_h, "ambient shadow eighth r8")?,
            quarter_b: TexTarget::new_r8(device, quarter_w, quarter_h, "ambient shadow quarter b r8")?,
            half_b: TexTarget::new_r8(device, half_w, half_h, "ambient shadow half b r8")?,
        })
    }
}

pub(super) struct SurfaceTargets {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) active_width: u32,
    pub(super) active_height: u32,
    pub(super) dpi_scale: f32,
    pub(super) present: TexTarget,
    pub(super) sharp_premul: Option<TexTarget>,
    pub(super) blur: Option<BlurTargets>,
    pub(super) bloom: Option<BloomTargets>,
    pub(super) ambient_shadow: Option<AmbientShadowTargets>,
}

impl SurfaceTargets {
    pub(super) fn new(device: &ID3D11Device, width: u32, height: u32, dpi_scale: f32) -> Result<Self> {
        let present = TexTarget::new_bgra(device, width, height, "lyric present")?;
        Ok(Self {
            width,
            height,
            active_width: width,
            active_height: height,
            dpi_scale,
            present,
            sharp_premul: None,
            blur: None,
            bloom: None,
            ambient_shadow: None,
        })
    }

    pub(super) fn ensure_sharp_premul(&mut self, device: &ID3D11Device) -> Result<&TexTarget> {
        if self.sharp_premul.is_none() {
            self.sharp_premul = Some(TexTarget::new_bgra(
                device,
                self.width,
                self.height,
                "lyric sharp premul",
            )?);
        }
        Ok(self.sharp_premul.as_ref().expect("ensured"))
    }

    pub(super) fn ensure_blur(&mut self, device: &ID3D11Device) -> Result<&BlurTargets> {
        if self.blur.is_none() {
            self.blur = Some(BlurTargets::new(device, self.width, self.height)?);
        }
        Ok(self.blur.as_ref().expect("ensured"))
    }

    pub(super) fn ensure_bloom(&mut self, device: &ID3D11Device) -> Result<&BloomTargets> {
        if self.bloom.is_none() {
            self.bloom = Some(BloomTargets::new(device, self.width, self.height)?);
        }
        Ok(self.bloom.as_ref().expect("ensured"))
    }

    pub(super) fn ensure_ambient_shadow(
        &mut self,
        device: &ID3D11Device,
    ) -> Result<&AmbientShadowTargets> {
        if self.ambient_shadow.is_none() {
            self.ambient_shadow = Some(AmbientShadowTargets::new(device, self.width, self.height)?);
        }
        Ok(self.ambient_shadow.as_ref().expect("ensured"))
    }

    pub(super) fn release_sharp_premul(&mut self) {
        self.sharp_premul = None;
    }

    pub(super) fn release_blur(&mut self) {
        self.blur = None;
    }

    pub(super) fn release_bloom(&mut self) {
        self.bloom = None;
    }

    pub(super) fn release_ambient_shadow(&mut self) {
        self.ambient_shadow = None;
    }
}

/// Evaluates the piecewise-linear vertical blur factor into a 256-entry `u8` LUT.
pub(super) fn fill_blur_lut(vh: f32, bands: &[[f32; 4]], out: &mut [u8; BLUR_LUT_HEIGHT]) {
    if bands.is_empty() || vh <= 1.0 {
        out.fill(0);
        return;
    }
    let last = bands.len() - 1;
    for (idx, slot) in out.iter_mut().enumerate() {
        let y_px = ((idx as f32 + 0.5) / BLUR_LUT_HEIGHT as f32) * vh;
        let b = if bands.len() == 1 || y_px <= bands[0][1] {
            bands[0][2]
        } else if y_px >= bands[last][0] {
            bands[last][2]
        } else {
            let mut res = bands[last][2];
            for bi in 0..last {
                let a = bands[bi];
                let n = bands[bi + 1];
                if y_px <= n[1] {
                    if y_px <= a[1] {
                        res = a[2];
                    } else if y_px >= n[0] {
                        res = n[2];
                    } else {
                        let span = (n[0] - a[1]).max(1.0);
                        let t = ((y_px - a[1]) / span).clamp(0.0, 1.0);
                        res = a[2] + (n[2] - a[2]) * t;
                    }
                    break;
                }
            }
            res
        };
        *slot = (b.clamp(0.0, 1.0) * 255.0).round() as u8;
    }
}
