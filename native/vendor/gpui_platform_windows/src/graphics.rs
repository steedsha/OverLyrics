#[cfg(feature = "d3d11")]
pub(crate) use gpui_renderer_d3d11::{
    D3D11Renderer as GraphicsRenderer, D3D11Session as GraphicsSession,
};

#[cfg(not(feature = "d3d11"))]
pub(crate) use unavailable::{GraphicsRenderer, GraphicsSession};

#[cfg(not(feature = "d3d11"))]
mod unavailable {
    use std::sync::Arc;

    use anyhow::Result;
    use gpui::{DevicePixels, GpuSpecs, PlatformAtlas, Scene, Size, WindowBackgroundAppearance};
    use windows::Win32::Foundation::HWND;

    #[derive(Clone, Copy)]
    pub(crate) enum GraphicsSession {}

    impl GraphicsSession {
        pub(crate) fn new(_disable_direct_composition: bool) -> Result<Self> {
            anyhow::bail!(crate::graphics::WINDOWING_REQUIRES_D3D11)
        }

        pub(crate) fn device_monitor(
            &self,
            _on_recovered: impl Fn(&Self) + Send + 'static,
        ) -> fn() -> Result<()> {
            match *self {}
        }

        pub(crate) fn uses_direct_composition(&self) -> bool {
            match *self {}
        }

        pub(crate) fn create_renderer(
            &self,
            _hwnd: HWND,
            _font_params: &crate::direct_write::FontRenderingParams,
        ) -> Result<GraphicsRenderer> {
            match *self {}
        }
    }

    pub(crate) enum GraphicsRenderer {}

    impl GraphicsRenderer {
        pub(crate) fn resize(&mut self, _size: Size<DevicePixels>) {
            match *self {}
        }

        pub(crate) fn mark_drawable(&mut self) {
            match *self {}
        }

        pub(crate) fn draw(
            &mut self,
            _scene: &Scene,
            _background_appearance: WindowBackgroundAppearance,
        ) -> Result<()> {
            match *self {}
        }

        #[cfg(feature = "test-support")]
        pub(crate) fn render_to_image(
            &mut self,
            _scene: &Scene,
            _background_appearance: WindowBackgroundAppearance,
        ) -> Result<image::RgbaImage> {
            match *self {}
        }

        pub(crate) fn sprite_atlas(&self) -> Arc<dyn PlatformAtlas> {
            match *self {}
        }

        pub(crate) fn gpu_specs(&self) -> Result<GpuSpecs> {
            match *self {}
        }

        // [OLY-PATCH: OLY-01/02/04]
        pub(crate) fn is_direct_composition_disabled(&self) -> bool {
            match *self {}
        }

        pub(crate) fn create_surface_rgba8(
            &mut self,
            _width: u32,
            _height: u32,
            _pixels: &[u8],
        ) -> Result<gpui::CustomSurfaceHandle> {
            match *self {}
        }

        pub(crate) fn update_surface_rgba8(
            &mut self,
            _handle: gpui::CustomSurfaceHandle,
            _pixels: &[u8],
        ) -> Result<()> {
            match *self {}
        }

        pub(crate) fn destroy_surface(&mut self, _handle: gpui::CustomSurfaceHandle) {
            match *self {}
        }

        pub(crate) fn live_surfaces(&self) -> u64 {
            match *self {}
        }

        pub(crate) fn present_statistics(&self) -> Result<gpui::PresentStatistics> {
            match *self {}
        }

        pub(crate) fn device_handle(
            &self,
        ) -> Result<(
            windows::Win32::Graphics::Direct3D11::ID3D11Device,
            windows::Win32::Graphics::Direct3D11::ID3D11DeviceContext,
        )> {
            match *self {}
        }

        pub(crate) fn register_surface_gpu(
            &mut self,
            _texture: &windows::Win32::Graphics::Direct3D11::ID3D11Texture2D,
        ) -> Result<gpui::CustomSurfaceHandle> {
            match *self {}
        }

        pub(crate) fn set_hdr_output(
            &mut self,
            _enabled: bool,
            _sdr_white_nits: f32,
            _peak_boost: f32,
        ) -> Result<bool> {
            match *self {}
        }

        // [OLY-PATCH: OLY-07]
        pub(crate) fn trim_gpu_memory(
            &mut self,
            _clear_all_atlas: bool,
            _suspend_swap_chain: bool,
        ) {
            match *self {}
        }
    }
}
pub(crate) const WINDOWING_REQUIRES_D3D11: &str = "Windows windowing requires the `d3d11` feature";
