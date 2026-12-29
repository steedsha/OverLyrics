//! GPU surface synchronization (background, motion cover, zero-copy static cover) and popover glass.

use super::*;

impl PlayerView {
    /// Decodes the embedded OverLyrics application icon (`128×128` PNG entry inside
    /// `assets/icon.ico`) once per process and uploads it as a reusable custom surface.
    pub(super) fn ensure_about_icon_surface(
        &mut self,
        window: &mut Window,
    ) -> Option<CustomSurfaceHandle> {
        if let Some(handle) = self.about_icon_surface {
            return Some(handle);
        }
        static ICON_RGBA: std::sync::OnceLock<Option<(u32, u32, Vec<u8>)>> =
            std::sync::OnceLock::new();
        let decoded = ICON_RGBA.get_or_init(|| {
            const ICO: &[u8] = include_bytes!("../../../assets/icon.ico");
            if ICO.len() < 6 {
                return None;
            }
            let count = u16::from_le_bytes([ICO[4], ICO[5]]) as usize;
            let mut best: Option<(u32, &[u8])> = None;
            for i in 0..count {
                let base = 6 + i * 16;
                if base + 16 > ICO.len() {
                    break;
                }
                let w = if ICO[base] == 0 { 256u32 } else { ICO[base] as u32 };
                let sz = u32::from_le_bytes([ICO[base + 8], ICO[base + 9], ICO[base + 10], ICO[base + 11]]) as usize;
                let off = u32::from_le_bytes([ICO[base + 12], ICO[base + 13], ICO[base + 14], ICO[base + 15]]) as usize;
                let Some(slice) = ICO.get(off..off.saturating_add(sz)) else {
                    continue;
                };
                if !slice.starts_with(&[0x89, b'P', b'N', b'G']) {
                    continue;
                }
                // Prefer 128px (sharp at 1x–3x DPI for a 40px icon), falling back to largest PNG frame.
                let prefer = match best {
                    None => true,
                    Some((bw, _)) => w == 128 || (bw != 128 && w > bw),
                };
                if prefer {
                    best = Some((w, slice));
                }
            }
            let (_, png) = best?;
            let img = image::load_from_memory_with_format(png, image::ImageFormat::Png).ok()?;
            let rgba = img.to_rgba8();
            Some((rgba.width(), rgba.height(), rgba.into_raw()))
        });
        let (w, h, bytes) = decoded.as_ref()?;
        match window.create_custom_surface(*w, *h, bytes) {
            Ok(handle) => {
                self.about_icon_surface = Some(handle);
                Some(handle)
            }
            Err(error) => {
                log::warn!("about icon surface: {error:#}");
                None
            }
        }
    }

    /// Re-registers the background surface when the renderer rebuilt its
    /// target. Handles stay valid until the texture behind them is replaced,
    /// which `resize` does.
    pub(super) fn sync_background(&mut self, window: &mut Window, scale: f32, immersion: bool) {
        if !immersion {
            if let Some(old) = self.bg_surface.take() {
                window.destroy_custom_surface(old);
                self.bg_size = (0, 0);
                self.bg_gen = 0;
            }
            return;
        }
        let Some(scene) = self.scene.as_mut() else {
            return;
        };
        let Some(texture) = scene.background_texture() else {
            return;
        };
        let size = scene.background_size();
        let tex_gen = scene.background_texture_gen();
        if self.bg_surface.is_none() || self.bg_size != size || self.bg_gen != tex_gen {
            if let Some(old) = self.bg_surface.take() {
                window.destroy_custom_surface(old);
            }
            match window.register_gpu_surface(texture) {
                Ok(handle) => {
                    self.bg_surface = Some(handle);
                    self.bg_size = size;
                    self.bg_gen = tex_gen;
                    log::debug!("background surface registered at {size:?} (gen={tex_gen})");
                }
                Err(error) => log::warn!("background surface: {error:#}"),
            }
        }
        let _ = scale;
    }

    pub(super) fn sync_motion(&mut self, window: &mut Window) {
        let Some(scene) = self.scene.as_mut() else {
            return;
        };
        if !scene.has_motion() {
            if let Some(old) = self.motion_surface.take() {
                window.destroy_custom_surface(old);
            }
            self.motion_size = (0, 0);
            return;
        }
        let Some(texture) = scene.motion_texture() else {
            return;
        };
        let size = scene.motion_size();
        if self.motion_surface.is_none() || self.motion_size != size {
            if let Some(old) = self.motion_surface.take() {
                window.destroy_custom_surface(old);
            }
            match window.register_gpu_surface(&texture) {
                Ok(handle) => {
                    self.motion_surface = Some(handle);
                    self.motion_size = size;
                }
                Err(error) => log::warn!("motion surface: {error:#}"),
            }
        }
    }

    pub(super) fn sync_cover_surface(&mut self, window: &mut Window, dt_ms: f64) {
        if self.cover_dirty {
            self.cover_dirty = false;
            if let Some(cover) = self.cover.take() {
                // Prefer zero-copy registration of `PlayerScene`'s BGRA8 StaticCoverTexture
                // so Classic and Fusion share ONE GPU texture (~50% less cover VRAM and upload).
                let shared_tex = self
                    .scene
                    .as_ref()
                    .and_then(PlayerScene::static_cover_texture)
                    .cloned();
                let shared_prev_tex = self
                    .scene
                    .as_ref()
                    .and_then(PlayerScene::prev_cover_texture)
                    .cloned();
                if let Some(tex) = shared_tex {
                    if let Some(old_prev) = self.prev_cover_surface.take() {
                        window.destroy_custom_surface(old_prev);
                    }
                    if self.motion_art.cover_fade < 1.0 {
                        if let Some(prev_tex) = shared_prev_tex {
                            if let Some(old_cur) = self.cover_surface.take() {
                                window.destroy_custom_surface(old_cur);
                            }
                            if let Ok(prev_handle) = window.register_gpu_surface(&prev_tex) {
                                self.prev_cover_surface = Some(prev_handle);
                            }
                        } else {
                            self.prev_cover_surface = self.cover_surface.take();
                        }
                    } else if let Some(old_cur) = self.cover_surface.take() {
                        window.destroy_custom_surface(old_cur);
                    }
                    match window.register_gpu_surface(&tex) {
                        Ok(handle) => {
                            self.cover_surface = Some(handle);
                            self.cover_size = (cover.width, cover.height);
                        }
                        Err(error) => {
                            log::warn!("zero-copy cover surface: {error:#}");
                            self.motion_art.cover_fade = 1.0;
                        }
                    }
                } else {
                    // Fallback when no shared GPU scene exists.
                    let bytes = cover.rgba.pixels.as_slice();
                    if self.motion_art.cover_fade < 1.0 {
                        if let Some(old_prev) = self.prev_cover_surface.take() {
                            window.destroy_custom_surface(old_prev);
                        }
                        self.prev_cover_surface = self.cover_surface.take();
                    } else if let Some(old) = self.cover_surface.take() {
                        if self.cover_size == (cover.width, cover.height) {
                            if let Err(error) = window.update_custom_surface(old, bytes) {
                                log::warn!("cover surface update: {error:#}");
                            }
                            self.cover_surface = Some(old);
                            return;
                        }
                        window.destroy_custom_surface(old);
                    }
                    match window.create_custom_surface(cover.width, cover.height, bytes) {
                        Ok(handle) => {
                            self.cover_surface = Some(handle);
                            self.cover_size = (cover.width, cover.height);
                        }
                        Err(error) => {
                            log::warn!("cover surface: {error:#}");
                            self.motion_art.cover_fade = 1.0;
                        }
                    }
                }
            } else {
                if let Some(old) = self.cover_surface.take() {
                    window.destroy_custom_surface(old);
                }
                if let Some(old) = self.prev_cover_surface.take() {
                    window.destroy_custom_surface(old);
                }
                self.cover_size = (0, 0);
                self.motion_art.cover_fade = 1.0;
                return;
            }
        }
        if self.motion_art.cover_fade < 1.0 {
            self.motion_art.cover_fade = (self.motion_art.cover_fade + (dt_ms.clamp(0.0, 100.0) as f32 / 550.0)).min(1.0);
        }
        if self.motion_art.cover_fade >= 1.0 {
            if let Some(old_prev) = self.prev_cover_surface.take() {
                window.destroy_custom_surface(old_prev);
            }
        }
    }

    pub(super) fn open_panels(&self) -> (bool, bool) {
        let panels = self.tool.panels();
        (panels.more_open, panels.volume_open)
    }

    pub(super) fn ensure_glass(&mut self, window: &mut Window, kind: PanelKind, size: (f64, f64), scale: f32) -> bool {
        let slot = self.glass.slot_mut(kind);
        let (w, h) = panel_pixels(size, scale);
        let reusable_lens = matches!(
            kind,
            PanelKind::SegmentedLens | PanelKind::TabLens | PanelKind::ButtonLens
        );
        if slot.as_ref().is_some_and(|panel| {
            let (pw, ph) = panel.pixels();
            if reusable_lens {
                pw >= w && ph >= h
            } else {
                (pw, ph) == (w, h)
            }
        }) {
            return true;
        }
        if let Some(mut old) = slot.take() {
            old.destroy(window);
        }
        let mut material = Material::popover_clear();
        material.blur_px = if kind == PanelKind::More {8.0} else {12.0};
        material.tint_opacity = if kind == PanelKind::More {0.14} else {0.17};
        material.saturation = 1.24;
        material.radius = 16.0;
        if kind==PanelKind::Thumb {material.blur_px=5.0;material.tint=[1.0;3];material.tint_opacity=0.22;material.saturation=1.25;material.rim_hi=[1.0,1.0,1.0,0.72];material.rim_lo=[1.0,1.0,1.0,0.12];}
        if kind == PanelKind::SliderLens {
            material.blur_px = 3.5;
            material.tint = [1.0; 3];
            material.tint_opacity = 0.14;
            material.saturation = 1.32;
            material.rim_hi = [1.0, 1.0, 1.0, 0.85];
            material.rim_lo = [1.0, 1.0, 1.0, 0.22];
        }
        if matches!(kind, PanelKind::SegmentedLens | PanelKind::TabLens | PanelKind::ButtonLens) {
            material.blur_px = 3.2;
            material.tint = [0.97, 0.985, 1.0];
            material.tint_opacity = 0.03;
            material.saturation = 1.28;
            material.contrast = 1.03;
            material.rim_hi = [1.0, 1.0, 1.0, 0.34];
            material.rim_lo = [0.60, 0.68, 0.82, 0.14];
        }
        if kind == PanelKind::Dropdown {material.radius=12.0;}
        material.blur_px *= scale as f64;
        match GlassPanel::create(window, w, h, material, scale as f64) {
            Ok(mut panel) => {
                if let Some(error) = panel.take_error() {
                    log::warn!("glass {kind:?}: {error}");
                }
                log::debug!("glass {kind:?} created at {w}x{h}");
                *slot = Some(panel);
                true
            }
            Err(error) => {
                log::warn!("glass {kind:?}: {error:#}");
                false
            }
        }
    }
}
