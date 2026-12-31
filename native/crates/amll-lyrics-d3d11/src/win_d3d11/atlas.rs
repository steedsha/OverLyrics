//! Shelf-packed GPU Row & Glyph Atlas backed by 1-Bpp `DXGI_FORMAT_A8_UNORM`
//! (with automatic BGRA8 fallback and lazy BGRA8 color-emoji page).
//!
//! Each visible lyric row (main, translation, romanization, credits, or held
//! long-syllable character) is rasterized by DirectWrite/Direct2D ONCE at
//! `dpi_scale.max(2.0)` into a tight padded slot; steady playback frames perform
//! ZERO Direct2D `BeginDraw`/`EndDraw` calls.

use std::collections::HashMap;

use anyhow::{Context, Result};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_COLOR_F, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, D2D1_DRAW_TEXT_OPTIONS,
    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT, D2D1_DRAW_TEXT_OPTIONS_NO_SNAP,
    D2D1_RENDER_TARGET_PROPERTIES, D2D1_RENDER_TARGET_TYPE_DEFAULT,
    D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE, ID2D1Factory, ID2D1RenderTarget, ID2D1SolidColorBrush,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_BIND_RENDER_TARGET, D3D11_BIND_SHADER_RESOURCE, D3D11_TEXTURE2D_DESC,
    D3D11_USAGE_DEFAULT, ID3D11Device, ID3D11ShaderResourceView, ID3D11Texture2D,
};
use windows::Win32::Graphics::DirectWrite::{IDWriteRenderingParams, IDWriteTextLayout};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT, DXGI_FORMAT_A8_UNORM, DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::IDXGISurface;
use windows::core::Interface;
use windows_numerics::{Matrix3x2, Vector2};

/// Gutter in physical pixels between adjacent atlas slots so 4-tap area filters never bleed.
const SLOT_GUTTER_PX: u32 = 2;
/// Maximum mono pages before recycling (up to 4 × 4 MB = 16 MB worst-case lazy VRAM cap
/// so dense wrapped lyrics at 2x–3x DPI never overflow within a single visible frame).
const MAX_MONO_PAGES: usize = 4;

const DRAW_TEXT_OPTS_MONO: D2D1_DRAW_TEXT_OPTIONS = D2D1_DRAW_TEXT_OPTIONS_NO_SNAP;
const DRAW_TEXT_OPTS_COLOR: D2D1_DRAW_TEXT_OPTIONS = D2D1_DRAW_TEXT_OPTIONS(
    D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT.0 | D2D1_DRAW_TEXT_OPTIONS_NO_SNAP.0,
);

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) enum AtlasKey {
    RowMain(usize),
    RowTrans(usize),
    RowRoma(usize),
    RowChar(usize, u32, u32),
    Credits(u64),
    DesktopText(u64),
    DesktopChar(u64, u32, u32),
}

/// Allocated region inside an atlas page.
#[derive(Clone, Copy, Debug)]
pub(super) struct AtlasSlot {
    /// Page index in `RowAtlas::pages`.
    pub(super) page_idx: usize,
    /// True when stored in premultiplied BGRA8 (color emoji or fallback); false for A8_UNORM.
    pub(super) is_color_bgra: bool,
    /// Physical top-left origin inside the atlas texture (pixels).
    pub(super) px_x: u32,
    pub(super) px_y: u32,
    /// Physical size of the padded slot (pixels).
    pub(super) px_w: u32,
    pub(super) px_h: u32,
    /// Normalized UVs of the full padded slot.
    pub(super) u0: f32,
    pub(super) v0: f32,
    pub(super) du: f32,
    pub(super) dv: f32,
    /// Layout-local DIP coordinate corresponding to `(px_x, px_y)` (includes left/top padding).
    pub(super) dip_x0: f32,
    pub(super) dip_y0: f32,
    /// Logical DIP width & height covered by `(px_w, px_h)`.
    pub(super) dip_w: f32,
    pub(super) dip_h: f32,
    /// Rasterization scale (`px / dip`) used for this slot.
    pub(super) scale: f32,
}

impl AtlasSlot {
    /// Computes normalized sub-UVs `(u0, v0, du, dv)` for a layout-local DIP rectangle
    /// `[x0..x1, y0..y1]` inside this slot, clamped safely to the slot's bounds.
    pub(super) fn sub_uv(
        &self,
        local_x0: f32,
        local_y0: f32,
        local_x1: f32,
        local_y1: f32,
        page_w: u32,
        page_h: u32,
    ) -> [f32; 4] {
        let rx0 = ((local_x0 - self.dip_x0) * self.scale).clamp(0.0, self.px_w as f32);
        let ry0 = ((local_y0 - self.dip_y0) * self.scale).clamp(0.0, self.px_h as f32);
        let rx1 = ((local_x1 - self.dip_x0) * self.scale).clamp(rx0, self.px_w as f32);
        let ry1 = ((local_y1 - self.dip_y0) * self.scale).clamp(ry0, self.px_h as f32);
        let inv_w = 1.0 / page_w.max(1) as f32;
        let inv_h = 1.0 / page_h.max(1) as f32;
        let u0 = (self.px_x as f32 + rx0) * inv_w;
        let v0 = (self.px_y as f32 + ry0) * inv_h;
        let du = (rx1 - rx0) * inv_w;
        let dv = (ry1 - ry0) * inv_h;
        [u0, v0, du, dv]
    }
}

pub(super) struct AtlasPage {
    pub(super) width: u32,
    pub(super) height: u32,
    pub(super) is_color_bgra: bool,
    pub(super) _texture: ID3D11Texture2D,
    pub(super) srv: ID3D11ShaderResourceView,
    pub(super) d2d_target: ID2D1RenderTarget,
    pub(super) brush: ID2D1SolidColorBrush,
    cursor_x: u32,
    cursor_y: u32,
    shelf_h: u32,
    needs_clear: bool,
}

impl AtlasPage {
    fn new(
        device: &ID3D11Device,
        d2d_factory: &ID2D1Factory,
        width: u32,
        height: u32,
        prefer_a8: bool,
    ) -> Result<Self> {
        if prefer_a8
            && let Ok(page) = Self::create_with_format(
                device,
                d2d_factory,
                width,
                height,
                DXGI_FORMAT_A8_UNORM,
                false,
            )
        {
            return Ok(page);
        }
        Self::create_with_format(
            device,
            d2d_factory,
            width,
            height,
            DXGI_FORMAT_B8G8R8A8_UNORM,
            true,
        )
    }

    fn create_with_format(
        device: &ID3D11Device,
        d2d_factory: &ID2D1Factory,
        width: u32,
        height: u32,
        format: DXGI_FORMAT,
        is_color_bgra: bool,
    ) -> Result<Self> {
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
            .context("CreateTexture2D(atlas)")?;
        let texture = tex.context("null atlas texture")?;
        let mut srv = None;
        unsafe { device.CreateShaderResourceView(&texture, None, Some(&mut srv)) }
            .context("CreateShaderResourceView(atlas)")?;
        let srv = srv.context("null atlas srv")?;

        let dxgi_surface: IDXGISurface = texture.cast().context("atlas IDXGISurface")?;
        // Use 96 DPI so D2D coordinates map 1:1 to physical atlas pixels; scale is applied via transform.
        let props = D2D1_RENDER_TARGET_PROPERTIES {
            r#type: D2D1_RENDER_TARGET_TYPE_DEFAULT,
            pixelFormat: D2D1_PIXEL_FORMAT {
                format,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            ..Default::default()
        };
        let d2d_target = unsafe {
            d2d_factory.CreateDxgiSurfaceRenderTarget(&dxgi_surface, &props)
        }
        .context("CreateDxgiSurfaceRenderTarget(atlas)")?;
        unsafe {
            d2d_target.SetTextAntialiasMode(D2D1_TEXT_ANTIALIAS_MODE_GRAYSCALE);
        }
        let brush = unsafe {
            d2d_target.CreateSolidColorBrush(
                &D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 1.0 },
                None,
            )
        }
        .context("CreateSolidColorBrush(atlas)")?;

        Ok(Self {
            width,
            height,
            is_color_bgra,
            _texture: texture,
            srv,
            d2d_target,
            brush,
            cursor_x: SLOT_GUTTER_PX,
            cursor_y: SLOT_GUTTER_PX,
            shelf_h: 0,
            needs_clear: true,
        })
    }

    fn reset(&mut self) {
        self.cursor_x = SLOT_GUTTER_PX;
        self.cursor_y = SLOT_GUTTER_PX;
        self.shelf_h = 0;
        self.needs_clear = true;
    }

    fn try_alloc(&mut self, w: u32, h: u32) -> Option<(u32, u32)> {
        let req_w = w.saturating_add(SLOT_GUTTER_PX);
        let req_h = h.saturating_add(SLOT_GUTTER_PX);
        if req_w + SLOT_GUTTER_PX > self.width || req_h + SLOT_GUTTER_PX > self.height {
            return None;
        }
        if self.cursor_x + req_w > self.width {
            let next_y = self.cursor_y + self.shelf_h + SLOT_GUTTER_PX;
            if next_y + req_h > self.height {
                return None;
            }
            self.cursor_x = SLOT_GUTTER_PX;
            self.cursor_y = next_y;
            self.shelf_h = 0;
        }
        if self.cursor_y + req_h > self.height {
            return None;
        }
        let pos = (self.cursor_x, self.cursor_y);
        self.cursor_x += req_w;
        self.shelf_h = self.shelf_h.max(h);
        Some(pos)
    }
}

pub(super) struct RasterJob {
    pub(super) key: AtlasKey,
    pub(super) layout: IDWriteTextLayout,
    pub(super) dip_x0: f32,
    pub(super) dip_y0: f32,
    pub(super) dip_w: f32,
    pub(super) dip_h: f32,
    pub(super) is_color: bool,
    pub(super) use_outline: bool,
    /// Rasterize at native `dpi_scale` (1x on 100% DPI) with integer-pixel origin
    /// snapping so hinted CFF stems align 1:1 to screen pixels without 2x box-blur.
    pub(super) native_1x: bool,
}

pub(super) struct RowAtlas {
    pub(super) pages: Vec<AtlasPage>,
    slots: HashMap<AtlasKey, AtlasSlot>,
    dpi_scale: f32,
    raster_scale: f32,
    page_w: u32,
    page_h: u32,
    pub(super) total_d2d_batches: u64,
    pub(super) total_rasterized_strips: u64,
}

impl RowAtlas {
    pub(super) fn new() -> Self {
        Self {
            pages: Vec::new(),
            slots: HashMap::new(),
            dpi_scale: 1.0,
            raster_scale: 2.0,
            page_w: 2048,
            page_h: 2048,
            total_d2d_batches: 0,
            total_rasterized_strips: 0,
        }
    }

    pub(super) fn raster_scale(&self) -> f32 {
        self.raster_scale
    }

    /// Updates target supersampling scale & page dimensions (4096×2048 A8 for 4K wide lines,
    /// 2048×2048 A8 for standard/Fusion lyric columns so dense wrapped verses never thrash).
    pub(super) fn configure(&mut self, dpi_scale: f32, logical_w: f32) {
        let clamped_dpi = dpi_scale.clamp(1.0, 3.0);
        let target_scale = clamped_dpi.max(2.0);
        let max_line_px = (logical_w * target_scale).ceil() as u32 + 64;
        let (pw, ph) = if max_line_px > 2048 {
            (4096, 2048)
        } else {
            (2048, 2048)
        };
        if (self.dpi_scale - clamped_dpi).abs() > 1e-3
            || (self.raster_scale - target_scale).abs() > 1e-3
            || self.page_w != pw
            || self.page_h != ph
        {
            self.dpi_scale = clamped_dpi;
            self.raster_scale = target_scale;
            self.page_w = pw;
            self.page_h = ph;
            self.pages.clear();
            self.slots.clear();
        }
    }

    /// Clears slot mappings while retaining at most one mono GPU page for reuse,
    /// dropping extra mono overflow pages and optional 8 MB BGRA8 color emoji pages.
    pub(super) fn clear_slots(&mut self) {
        self.slots.clear();
        self.pages.retain(|p| !p.is_color_bgra);
        self.pages.truncate(1);
        for p in &mut self.pages {
            p.reset();
        }
    }

    /// Releases all GPU atlas page textures immediately (called on `release_targets`).
    pub(super) fn release_gpu(&mut self) {
        self.slots.clear();
        self.pages.clear();
    }

    pub(super) fn get(&self, key: &AtlasKey) -> Option<&AtlasSlot> {
        self.slots.get(key)
    }

    pub(super) fn page_size(&self, page_idx: usize) -> (u32, u32) {
        self.pages
            .get(page_idx)
            .map(|p| (p.width, p.height))
            .unwrap_or((1, 1))
    }

    pub(super) fn page_srv(&self, page_idx: usize) -> Option<&ID3D11ShaderResourceView> {
        self.pages.get(page_idx).map(|p| &p.srv)
    }

    pub(super) fn vram_bytes(&self) -> u64 {
        self.pages
            .iter()
            .map(|p| {
                let bpp = if p.is_color_bgra { 4u64 } else { 1u64 };
                p.width as u64 * p.height as u64 * bpp
            })
            .sum()
    }

    /// Rasterizes every pending job in `jobs`, grouping writes into at most ONE
    /// Direct2D `BeginDraw`/`EndDraw` call per touched atlas page.
    ///
    /// When `allow_recycle` is true and the atlas runs out of room, clears all
    /// pages and returns `Ok(true)` so the caller retries once with only the
    /// currently visible rows. On the retry pass (`allow_recycle == false`), an
    /// extreme overflow keeps every already-scheduled slot instead of wiping
    /// the frame blank.
    pub(super) fn rasterize_jobs(
        &mut self,
        device: &ID3D11Device,
        d2d_factory: &ID2D1Factory,
        normal_params: Option<&IDWriteRenderingParams>,
        outline_params: Option<&IDWriteRenderingParams>,
        jobs: &[RasterJob],
        allow_recycle: bool,
    ) -> Result<bool> {
        if jobs.is_empty() {
            return Ok(false);
        }

        // Phase A: allocate slots for all jobs; signal recycle on first-pass overflow.
        let mut scheduled: Vec<(usize, usize, AtlasSlot)> = Vec::with_capacity(jobs.len());
        for (ji, job) in jobs.iter().enumerate() {
            if self.slots.contains_key(&job.key) {
                continue;
            }
            let target_pw = if job.is_color {
                2048.min(self.page_w)
            } else {
                self.page_w
            };
            let max_w = target_pw.saturating_sub(SLOT_GUTTER_PX * 2).max(64);
            let max_h = self.page_h.saturating_sub(SLOT_GUTTER_PX * 2).max(64);
            let use_native = job.native_1x && !job.use_outline && self.dpi_scale < 1.5;
            let mut scale = if use_native {
                self.dpi_scale
            } else {
                self.raster_scale
            };
            let (dip_x0, dip_y0, dip_w, dip_h) = if use_native {
                let x0 = (job.dip_x0 * scale).floor() / scale;
                let y0 = (job.dip_y0 * scale).floor() / scale;
                let w = (job.dip_x0 + job.dip_w - x0).max(1.0);
                let h = (job.dip_y0 + job.dip_h - y0).max(1.0);
                (x0, y0, w, h)
            } else {
                (job.dip_x0, job.dip_y0, job.dip_w, job.dip_h)
            };
            let raw_w = (dip_w * scale).ceil().max(1.0);
            if raw_w > max_w as f32 {
                scale *= max_w as f32 / raw_w;
            }
            if (dip_h * scale).ceil() > max_h as f32 {
                scale *= max_h as f32 / (dip_h * scale).ceil();
            }
            let px_w = (dip_w * scale).ceil().clamp(1.0, max_w as f32) as u32;
            let px_h = (dip_h * scale).ceil().clamp(1.0, max_h as f32) as u32;

            let alloc = self.alloc_slot(device, d2d_factory, px_w, px_h, job.is_color)?;
            let Some((page_idx, px_x, px_y)) = alloc else {
                if allow_recycle {
                    self.clear_slots();
                    return Ok(true);
                }
                break;
            };
            let page = &self.pages[page_idx];
            let inv_w = 1.0 / page.width as f32;
            let inv_h = 1.0 / page.height as f32;
            let slot = AtlasSlot {
                page_idx,
                is_color_bgra: page.is_color_bgra,
                px_x,
                px_y,
                px_w,
                px_h,
                u0: px_x as f32 * inv_w,
                v0: px_y as f32 * inv_h,
                du: px_w as f32 * inv_w,
                dv: px_h as f32 * inv_h,
                dip_x0,
                dip_y0,
                dip_w,
                dip_h,
                scale,
            };
            scheduled.push((page_idx, ji, slot));
        }

        if scheduled.is_empty() {
            return Ok(false);
        }

        // Phase B: group by page so each touched page runs ONE BeginDraw..EndDraw batch.
        scheduled.sort_by_key(|&(page_idx, _, _)| page_idx);
        let transparent = D2D1_COLOR_F { r: 0.0, g: 0.0, b: 0.0, a: 0.0 };
        let white = D2D1_COLOR_F { r: 1.0, g: 1.0, b: 1.0, a: 1.0 };

        let mut i = 0;
        while i < scheduled.len() {
            let page_idx = scheduled[i].0;
            let mut end = i + 1;
            while end < scheduled.len() && scheduled[end].0 == page_idx {
                end += 1;
            }

            let page = &mut self.pages[page_idx];
            let rt = &page.d2d_target;
            let brush = &page.brush;
            let opts = if page.is_color_bgra {
                DRAW_TEXT_OPTS_COLOR
            } else {
                DRAW_TEXT_OPTS_MONO
            };
            unsafe {
                rt.BeginDraw();
                rt.SetTransform(&Matrix3x2::identity());
                if page.needs_clear {
                    rt.Clear(Some(&transparent));
                    page.needs_clear = false;
                }
                brush.SetColor(&white);
                let mut cur_outline = false;
                if let Some(np) = normal_params {
                    rt.SetTextRenderingParams(np);
                }

                for &(_, ji, slot) in &scheduled[i..end] {
                    let job = &jobs[ji];
                    if job.use_outline != cur_outline {
                        cur_outline = job.use_outline;
                        if cur_outline {
                            if let Some(op) = outline_params {
                                rt.SetTextRenderingParams(op);
                            }
                        } else if let Some(np) = normal_params {
                            rt.SetTextRenderingParams(np);
                        }
                    }
                    let clip = D2D_RECT_F {
                        left: slot.px_x as f32,
                        top: slot.px_y as f32,
                        right: (slot.px_x + slot.px_w) as f32,
                        bottom: (slot.px_y + slot.px_h) as f32,
                    };
                    rt.SetTransform(&Matrix3x2::identity());
                    rt.PushAxisAlignedClip(&clip, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
                    let xform = Matrix3x2 {
                        M11: slot.scale,
                        M12: 0.0,
                        M21: 0.0,
                        M22: slot.scale,
                        M31: slot.px_x as f32 - slot.dip_x0 * slot.scale,
                        M32: slot.px_y as f32 - slot.dip_y0 * slot.scale,
                    };
                    rt.SetTransform(&xform);
                    rt.DrawTextLayout(Vector2 { X: 0.0, Y: 0.0 }, &job.layout, brush, opts);
                    rt.SetTransform(&Matrix3x2::identity());
                    rt.PopAxisAlignedClip();
                }

                if cur_outline && let Some(np) = normal_params {
                    rt.SetTextRenderingParams(np);
                }
                rt.SetTransform(&Matrix3x2::identity());
                rt.EndDraw(None, None).context("D2D1 EndDraw(atlas)")?;
            }
            self.total_d2d_batches += 1;
            self.total_rasterized_strips += (end - i) as u64;

            for &(_, ji, slot) in &scheduled[i..end] {
                self.slots.insert(jobs[ji].key, slot);
            }
            i = end;
        }

        Ok(false)
    }

    fn alloc_slot(
        &mut self,
        device: &ID3D11Device,
        d2d_factory: &ID2D1Factory,
        px_w: u32,
        px_h: u32,
        want_color: bool,
    ) -> Result<Option<(usize, u32, u32)>> {
        let has_mono = self.pages.iter().any(|p| !p.is_color_bgra);
        for (idx, page) in self.pages.iter_mut().enumerate() {
            if want_color && !page.is_color_bgra {
                continue;
            }
            if !want_color && page.is_color_bgra && has_mono {
                continue;
            }
            if let Some((x, y)) = page.try_alloc(px_w, px_h) {
                return Ok(Some((idx, x, y)));
            }
        }
        let mono_count = self.pages.iter().filter(|p| !p.is_color_bgra).count();
        let color_count = self.pages.iter().filter(|p| p.is_color_bgra).count();
        if want_color {
            if color_count >= 1 {
                return Ok(None);
            }
            let mut page = AtlasPage::new(device, d2d_factory, 2048.min(self.page_w), 2048, false)?;
            let Some((x, y)) = page.try_alloc(px_w, px_h) else {
                return Ok(None);
            };
            let idx = self.pages.len();
            self.pages.push(page);
            return Ok(Some((idx, x, y)));
        }
        if mono_count >= MAX_MONO_PAGES || (mono_count == 0 && color_count >= MAX_MONO_PAGES) {
            return Ok(None);
        }
        let mut page = AtlasPage::new(device, d2d_factory, self.page_w, self.page_h, true)?;
        let Some((x, y)) = page.try_alloc(px_w, px_h) else {
            return Ok(None);
        };
        let idx = self.pages.len();
        self.pages.push(page);
        Ok(Some((idx, x, y)))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn configure_preserves_full_2048_page_height_for_fusion_and_4k_viewports() {
        let mut atlas = RowAtlas::new();
        atlas.configure(1.0, 820.0);
        assert_eq!((atlas.page_w, atlas.page_h), (2048, 2048));
        assert!((atlas.dpi_scale - 1.0).abs() < 1e-4);
        atlas.configure(2.0, 1280.0);
        assert_eq!((atlas.page_w, atlas.page_h), (4096, 2048));
        assert!((atlas.dpi_scale - 2.0).abs() < 1e-4);
        assert!(MAX_MONO_PAGES >= 4);
    }
}
