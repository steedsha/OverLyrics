//! GPU surface synchronization (background, motion cover, zero-copy static cover) and popover glass.

use super::*;

impl PlayerView {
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

    pub(super) fn style_popover_glass(panel: &mut GlassPanel, kind: PanelKind, immersion: bool, theme_mode: model::ThemeMode) {
        match theme_mode {
            model::ThemeMode::Light => {
                panel.set_tint(
                    [0.98, 0.99, 1.0],
                    if kind == PanelKind::More { 0.80 } else { 0.86 },
                    [1.0, 1.0, 1.0, 0.85],
                    [0.0, 0.0, 0.0, 0.12],
                );
            }
            model::ThemeMode::Dark => {
                panel.set_tint(
                    [0.06, 0.07, 0.09],
                    if kind == PanelKind::More { 0.86 } else { 0.92 },
                    [1.0, 1.0, 1.0, 0.42],
                    [0.0, 0.0, 0.0, 0.32],
                );
            }
            model::ThemeMode::LiquidGlass => {
                if immersion {
                    panel.set_tint(
                        [0.20, 0.22, 0.26],
                        if kind == PanelKind::More { 0.14 } else { 0.17 },
                        [1.0, 1.0, 1.0, 0.62],
                        [1.0, 1.0, 1.0, 0.14],
                    );
                } else {
                    panel.set_tint(
                        [0.18, 0.20, 0.24],
                        if kind == PanelKind::More { 0.16 } else { 0.20 },
                        [1.0, 1.0, 1.0, 0.64],
                        [1.0, 1.0, 1.0, 0.14],
                    );
                }
            }
        }
    }

    pub(super) fn panel_rect(&self, anchor: Box4, size: (f64, f64), viewport: (f64, f64)) -> (GlassRect, Side) {
        let valid_anchor = anchor.w > 1.0 && anchor.h > 1.0;
        let anchor = if valid_anchor {
            anchor
        } else {
            let aw = 34.0_f32;
            let ah = 34.0_f32;
            if self.tool.mode() == Some(Mode::Window) && !self.display.show_cover {
                Box4::new((viewport.0 as f32) * 0.5 + 180.0, 24.0, aw, ah)
            } else {
                Box4::new(
                    ((viewport.0 as f32) * 0.5 - aw * 0.5).max(16.0),
                    ((viewport.1 as f32) - 72.0).max(24.0),
                    aw,
                    ah,
                )
            }
        };
        let space_below = viewport.1 - (anchor.bottom() as f64) - 16.0;
        let space_above = (anchor.y as f64) - 16.0;
        let preferred = if (anchor.y as f64) < viewport.1 * 0.32 && space_below >= size.1 {
            Some(Side::Below)
        } else if space_above >= size.1 || space_above >= space_below {
            Some(Side::Above)
        } else {
            Some(Side::Below)
        };
        place_popover(
            GlassRect {
                left: anchor.x as f64,
                top: anchor.y as f64,
                width: anchor.w as f64,
                height: anchor.h as f64,
            },
            size,
            viewport,
            preferred,
        )
    }

    /// Places a secondary submenu panel side-by-side next to the More menu with
    /// an 8px gap so the two glass surfaces never overlap or compound tint.
    /// Prefers opening to the right and flips left only when the right side lacks room.
    pub(super) fn side_panel_rect(
        anchor: GlassRect,
        size: (f64, f64),
        viewport: (f64, f64),
        align_center_y: f64,
        align_bottom: bool,
    ) -> GlassRect {
        let gap = 8.0;
        let margin = 8.0;
        let right_x = anchor.left + anchor.width + gap;
        let left_x = anchor.left - size.0 - gap;
        let fits_right = right_x + size.0 <= viewport.0 - margin;
        let fits_left = left_x >= margin;
        if !fits_right && !fits_left && !align_bottom && anchor.top - size.1 - gap >= margin {
            // Narrow viewports (e.g. Mode::Lyrics): stack Cover submenu cleanly above More.
            let left = anchor
                .left
                .clamp(margin, (viewport.0 - size.0 - margin).max(margin));
            return GlassRect {
                left,
                top: anchor.top - size.1 - gap,
                width: size.0,
                height: size.1,
            };
        }
        let left = if fits_right {
            right_x
        } else if fits_left {
            left_x
        } else {
            (viewport.0 - size.0 - margin).max(margin)
        };
        let raw_top = if align_bottom {
            anchor.top + anchor.height - size.1
        } else {
            align_center_y - size.1 * 0.5
        };
        let top = raw_top.clamp(margin, (viewport.1 - size.1 - margin).max(margin));
        GlassRect {
            left,
            top,
            width: size.0,
            height: size.1,
        }
    }
}
