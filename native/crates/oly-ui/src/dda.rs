//! Experimental real-time desktop capture via DXGI Desktop Duplication API (DDA).
//!
//! Uses a process-wide shared [`DdaHub`] so multiple windows (e.g. main player window +
//! sidecar Settings window) share a SINGLE `IDXGIOutputDuplication` per monitor instead of
//! evicting each other with `DXGI_ERROR_NOT_CURRENTLY_AVAILABLE` / `ACCESS_LOST`.
//!
//! Callers MUST set [`crate::win32_window::set_exclude_from_capture`] on the window
//! while DDA is active to prevent self-feedback recursion.

use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

use gpui::{CustomSurfaceHandle, Window};

#[cfg(target_os = "windows")]
use windows::{
    Win32::{
        Foundation::{HANDLE, HWND, POINT, RECT},
        Graphics::{
            Direct3D11::{
                D3D11_BIND_SHADER_RESOURCE, D3D11_BOX, D3D11_RESOURCE_MISC_SHARED,
                D3D11_TEXTURE2D_DESC, D3D11_USAGE_DEFAULT, ID3D11Device, ID3D11DeviceContext,
                ID3D11Texture2D,
            },
            Dxgi::{
                Common::{DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_SAMPLE_DESC},
                DXGI_ERROR_WAIT_TIMEOUT, DXGI_OUTDUPL_FRAME_INFO, IDXGIAdapter, IDXGIDevice,
                IDXGIOutput1, IDXGIOutputDuplication, IDXGIResource,
            },
            Gdi::ClientToScreen,
        },
    },
    core::Interface,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct CropRect {
    src_left: u32,
    src_top: u32,
    src_right: u32,
    src_bottom: u32,
    dst_x: u32,
    dst_y: u32,
}

/// Computes the clamped source box inside a monitor texture and destination offset inside the window texture.
fn compute_crop_rect(
    win_origin: (i32, i32),
    win_size: (u32, u32),
    desk_origin: (i32, i32),
    desk_size: (u32, u32),
) -> Option<CropRect> {
    if win_size.0 == 0 || win_size.1 == 0 || desk_size.0 == 0 || desk_size.1 == 0 {
        return None;
    }
    let desk_w = desk_size.0 as i32;
    let desk_h = desk_size.1 as i32;
    let rel_left = win_origin.0 - desk_origin.0;
    let rel_top = win_origin.1 - desk_origin.1;
    let rel_right = rel_left.saturating_add(win_size.0 as i32);
    let rel_bottom = rel_top.saturating_add(win_size.1 as i32);

    let src_left = rel_left.clamp(0, desk_w);
    let src_top = rel_top.clamp(0, desk_h);
    let src_right = rel_right.clamp(0, desk_w);
    let src_bottom = rel_bottom.clamp(0, desk_h);
    if src_right <= src_left || src_bottom <= src_top {
        return None;
    }
    let dst_x = (-rel_left).max(0) as u32;
    let dst_y = (-rel_top).max(0) as u32;
    Some(CropRect {
        src_left: src_left as u32,
        src_top: src_top as u32,
        src_right: src_right as u32,
        src_bottom: src_bottom as u32,
        dst_x,
        dst_y,
    })
}

#[cfg(target_os = "windows")]
struct SharedOutput {
    dupl: IDXGIOutputDuplication,
    owner_device: ID3D11Device,
    owner_context: ID3D11DeviceContext,
    desktop_copy: Option<ID3D11Texture2D>,
    shared_handle: Option<HANDLE>,
    desktop_size: (u32, u32),
    desktop_rect: RECT,
    has_frame: bool,
    frame_seq: u64,
    last_acquire: Option<Instant>,
    last_used: Instant,
}

#[cfg(target_os = "windows")]
struct DdaHub {
    outputs: Vec<SharedOutput>,
    retry_after: Option<Instant>,
    active_clients: usize,
}

#[cfg(target_os = "windows")]
// Safety: All access to COM interfaces inside `DdaHub` is serialized by `HUB`'s `Mutex`,
// and D3D11 devices / DXGI output duplication support free-threaded synchronized access.
unsafe impl Send for DdaHub {}

#[cfg(target_os = "windows")]
static HUB: OnceLock<Mutex<DdaHub>> = OnceLock::new();

#[cfg(target_os = "windows")]
fn hub() -> &'static Mutex<DdaHub> {
    HUB.get_or_init(|| {
        Mutex::new(DdaHub {
            outputs: Vec::new(),
            retry_after: None,
            active_clients: 0,
        })
    })
}

/// Result of a [`DdaBackdrop::update`] call.
#[derive(Clone, Copy)]
pub struct DdaFrame {
    pub surface: CustomSurfaceHandle,
    /// `true` if a new desktop frame arrived or the window moved/resized since the last update.
    pub changed: bool,
    /// `true` specifically if the window screen origin or pixel size changed (e.g. window drag/resize).
    pub origin_changed: bool,
}

/// Adaptive refresh cadence chosen by [`DdaIdlePacer`] to avoid idle 144Hz GPU spin.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum DdaCadence {
    /// Active UI animation, drag, window movement, or waiting for the initial desktop frame.
    Immediate,
    /// Idle desktop poll interval (33ms while background moves, 100ms → 250ms while static).
    PollAfter(Duration),
}

/// Pure state machine that paces DDA desktop polling when a window is otherwise idle.
#[derive(Clone, Debug, Default)]
pub struct DdaIdlePacer {
    still_polls: u8,
}

impl DdaIdlePacer {
    /// ~30 fps cap for tracking moving background video/animation when UI itself is idle.
    pub const VIDEO_POLL: Duration = Duration::from_millis(33);
    /// ~8 fps cap when the window is unfocused, unhovered, and not playing over a moving desktop.
    pub const UNFOCUSED_VIDEO_POLL: Duration = Duration::from_millis(125);
    /// Warm idle probe interval right after the desktop goes still.
    pub const IDLE_WARM_POLL: Duration = Duration::from_millis(100);
    /// Deep idle probe interval (4 Hz) once the desktop has stayed still for ~1 second.
    pub const IDLE_DEEP_POLL: Duration = Duration::from_millis(250);

    pub fn reset(&mut self) {
        self.still_polls = 0;
    }

    pub fn next(
        &mut self,
        animating: bool,
        awaiting_first_frame: bool,
        frame_changed: bool,
        origin_changed: bool,
    ) -> DdaCadence {
        self.next_with_focus(
            animating,
            awaiting_first_frame,
            frame_changed,
            origin_changed,
            true,
        )
    }

    pub fn next_with_focus(
        &mut self,
        animating: bool,
        awaiting_first_frame: bool,
        frame_changed: bool,
        origin_changed: bool,
        interactive: bool,
    ) -> DdaCadence {
        if animating || awaiting_first_frame || origin_changed {
            self.still_polls = 0;
            return DdaCadence::Immediate;
        }
        if frame_changed {
            self.still_polls = 0;
            return DdaCadence::PollAfter(if interactive {
                Self::VIDEO_POLL
            } else {
                Self::UNFOCUSED_VIDEO_POLL
            });
        }
        self.still_polls = self.still_polls.saturating_add(1);
        if self.still_polls <= 8 {
            DdaCadence::PollAfter(Self::IDLE_WARM_POLL)
        } else {
            DdaCadence::PollAfter(Self::IDLE_DEEP_POLL)
        }
    }
}

/// Manages a live DXGI DDA desktop capture cropped to a single GPUI window,
/// backed by the process-wide shared [`DdaHub`].
pub struct DdaBackdrop {
    surface: Option<CustomSurfaceHandle>,
    #[cfg(target_os = "windows")]
    output_texture: Option<ID3D11Texture2D>,
    #[cfg(target_os = "windows")]
    opened_shared: Option<(usize, ID3D11Texture2D)>,
    pixels: (u32, u32),
    last_origin: (i32, i32),
    last_seen_seq: u64,
    registered: bool,
}

impl Default for DdaBackdrop {
    fn default() -> Self {
        Self::new()
    }
}

impl Drop for DdaBackdrop {
    fn drop(&mut self) {
        self.unregister_client();
    }
}

impl DdaBackdrop {
    pub fn new() -> Self {
        Self {
            surface: None,
            #[cfg(target_os = "windows")]
            output_texture: None,
            #[cfg(target_os = "windows")]
            opened_shared: None,
            pixels: (0, 0),
            last_origin: (i32::MIN, i32::MIN),
            last_seen_seq: 0,
            registered: false,
        }
    }

    fn register_client(&mut self) {
        if !self.registered {
            self.registered = true;
            #[cfg(target_os = "windows")]
            if let Ok(mut h) = hub().lock() {
                h.active_clients = h.active_clients.saturating_add(1);
            }
        }
    }

    fn unregister_client(&mut self) {
        if self.registered {
            self.registered = false;
            #[cfg(target_os = "windows")]
            if let Ok(mut h) = hub().lock() {
                h.active_clients = h.active_clients.saturating_sub(1);
                if h.active_clients == 0 {
                    h.outputs.clear();
                    h.retry_after = None;
                }
            }
        }
    }

    /// Acquires the latest desktop frame from the shared per-monitor DXGI duplicator
    /// and crops this window's screen rect into a GPU surface. Returns `None` on
    /// unsupported GPU/HDR/session loss so the caller can cleanly fall back to DWM blur.
    pub fn update(
        &mut self,
        window: &Window,
        hwnd: isize,
        width: u32,
        height: u32,
    ) -> Option<DdaFrame> {
        self.update_subrect(window, hwnd, 0, 0, width, height)
    }

    /// Like [`Self::update`], but crops a client-relative sub-rectangle `(offset_x, offset_y, width, height)`
    /// in physical pixels so rounded pills/cards inset inside a transparent window get 1:1 aligned desktop refraction.
    pub fn update_subrect(
        &mut self,
        window: &Window,
        hwnd: isize,
        offset_x: i32,
        offset_y: i32,
        width: u32,
        height: u32,
    ) -> Option<DdaFrame> {
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (window, hwnd, offset_x, offset_y, width, height);
            None
        }
        #[cfg(target_os = "windows")]
        {
            if hwnd == 0 || width == 0 || height == 0 {
                return None;
            }
            self.register_client();

            let mut origin = POINT { x: offset_x, y: offset_y };
            if !unsafe { ClientToScreen(HWND(hwnd as *mut core::ffi::c_void), &mut origin) }
                .as_bool()
            {
                return None;
            }
            let center = (
                origin.x.saturating_add(width as i32 / 2),
                origin.y.saturating_add(height as i32 / 2),
            );

            let (device, context) = window.gpu_device_handle().ok()?;

            // Acquire or reuse the shared monitor texture under the hub lock.
            let (same_device_tex, shared_handle, desk_rect, desk_size, frame_seq) = {
                let mut h = hub().lock().ok()?;
                if let Some(until) = h.retry_after {
                    if Instant::now() < until {
                        return None;
                    }
                    h.retry_after = None;
                }

                // Find existing duplicator covering `center`.
                let mut idx = h.outputs.iter().position(|d| {
                    center.0 >= d.desktop_rect.left
                        && center.0 < d.desktop_rect.right
                        && center.1 >= d.desktop_rect.top
                        && center.1 < d.desktop_rect.bottom
                });

                if idx.is_none() {
                    match create_duplicator_for_point(&device, &context, center) {
                        Some(new_out) => {
                            // Deduplicate if fallback returned an already-tracked monitor rect.
                            if let Some(existing) = h
                                .outputs
                                .iter()
                                .position(|d| rect_eq(d.desktop_rect, new_out.desktop_rect))
                            {
                                idx = Some(existing);
                            } else {
                                h.outputs.push(new_out);
                                idx = Some(h.outputs.len() - 1);
                            }
                        }
                        None => {
                            h.retry_after = Some(Instant::now() + Duration::from_millis(1200));
                            return None;
                        }
                    }
                }

                let i = idx?;
                let now = Instant::now();
                h.outputs[i].last_used = now;
                let active_rect = h.outputs[i].desktop_rect;
                // Evict stale multi-monitor duplicators + full-monitor copies (8-33 MB each)
                // that no DDA client has touched for over 2 seconds.
                if h.outputs.len() > 1 {
                    h.outputs.retain(|o| {
                        rect_eq(o.desktop_rect, active_rect)
                            || now.duration_since(o.last_used) < Duration::from_secs(2)
                    });
                }
                let i = h
                    .outputs
                    .iter()
                    .position(|o| rect_eq(o.desktop_rect, active_rect))?;
                let out = &mut h.outputs[i];
                let should_poll = !out.has_frame
                    || out
                        .last_acquire
                        .is_none_or(|t| now.duration_since(t) >= Duration::from_millis(4));

                if should_poll {
                    let ok = acquire_latest_frame(out);
                    out.last_acquire = Some(now);
                    if !ok {
                        h.outputs.remove(i);
                        h.retry_after = Some(now + Duration::from_millis(600));
                        return None;
                    }
                }

                if !out.has_frame {
                    return None;
                }
                let same_dev = out.owner_device.as_raw() == device.as_raw();
                let same_tex = if same_dev {
                    out.desktop_copy.clone()
                } else {
                    // Cross-device shared textures require the producer context
                    // to flush before the consumer device copies from them.
                    unsafe { out.owner_context.Flush() };
                    None
                };
                (
                    same_tex,
                    out.shared_handle,
                    out.desktop_rect,
                    out.desktop_size,
                    out.frame_seq,
                )
            };

            // Ensure our window-sized GPU surface matches the current device pixel size.
            let origin_changed = (origin.x, origin.y) != self.last_origin
                || self.pixels != (width, height);
            let mut changed = frame_seq != self.last_seen_seq || origin_changed;
            if self.surface.is_none() || self.pixels != (width, height) {
                if let Some(old) = self.surface.take() {
                    window.destroy_custom_surface(old);
                }
                let tex = create_bgra_texture(&device, width, height, false)?;
                let handle = window.register_gpu_surface(&tex).ok()?;
                self.output_texture = Some(tex);
                self.surface = Some(handle);
                self.pixels = (width, height);
                changed = true;
            }

            if changed {
                // Resolve the readable texture on this window's D3D11 device.
                let src_tex: ID3D11Texture2D = if let Some(tex) = same_device_tex {
                    tex
                } else {
                    let handle = shared_handle?;
                    let key = handle.0 as usize;
                    let needs_open = self
                        .opened_shared
                        .as_ref()
                        .is_none_or(|(k, _)| *k != key);
                    if needs_open {
                        let mut opened: Option<ID3D11Texture2D> = None;
                        if unsafe { device.OpenSharedResource(handle, &mut opened) }.is_err()
                            || opened.is_none()
                        {
                            // Owner window's D3D11 device may have been destroyed (e.g. closed popover);
                            // drop stale shared outputs and force a fresh copy on the next frame.
                            self.opened_shared = None;
                            self.last_origin = (i32::MIN, i32::MIN);
                            self.last_seen_seq = 0;
                            if let Ok(mut h) = hub().lock() {
                                h.outputs.clear();
                                h.retry_after = None;
                            }
                            return None;
                        }
                        self.opened_shared = Some((key, opened?));
                    }
                    self.opened_shared.as_ref()?.1.clone()
                };

                let crop = compute_crop_rect(
                    (origin.x, origin.y),
                    (width, height),
                    (desk_rect.left, desk_rect.top),
                    desk_size,
                )?;

                let out_tex = self.output_texture.as_ref()?;
                let src_box = D3D11_BOX {
                    left: crop.src_left,
                    top: crop.src_top,
                    front: 0,
                    right: crop.src_right,
                    bottom: crop.src_bottom,
                    back: 1,
                };
                unsafe {
                    context.CopySubresourceRegion(
                        out_tex,
                        0,
                        crop.dst_x,
                        crop.dst_y,
                        0,
                        &src_tex,
                        0,
                        Some(&src_box),
                    );
                }
                self.last_origin = (origin.x, origin.y);
                self.last_seen_seq = frame_seq;
            }
            self.surface.map(|surface| DdaFrame {
                surface,
                changed,
                origin_changed,
            })
        }
    }

    /// Releases this window's GPUI custom surface and unregisters from the shared DDA hub.
    pub fn destroy(&mut self, window: &Window) {
        if let Some(old) = self.surface.take() {
            window.destroy_custom_surface(old);
        }
        self.pixels = (0, 0);
        self.last_origin = (i32::MIN, i32::MIN);
        self.last_seen_seq = 0;
        #[cfg(target_os = "windows")]
        {
            self.output_texture = None;
            self.opened_shared = None;
        }
        self.unregister_client();
    }
}

#[cfg(target_os = "windows")]
fn rect_eq(a: RECT, b: RECT) -> bool {
    a.left == b.left && a.top == b.top && a.right == b.right && a.bottom == b.bottom
}

#[cfg(target_os = "windows")]
fn create_bgra_texture(
    device: &ID3D11Device,
    width: u32,
    height: u32,
    shared: bool,
) -> Option<ID3D11Texture2D> {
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
        BindFlags: D3D11_BIND_SHADER_RESOURCE.0 as u32,
        CPUAccessFlags: 0,
        MiscFlags: if shared {
            D3D11_RESOURCE_MISC_SHARED.0 as u32
        } else {
            0
        },
    };
    let mut tex = None;
    unsafe { device.CreateTexture2D(&desc, None, Some(&mut tex)) }.ok()?;
    tex
}

#[cfg(target_os = "windows")]
fn create_duplicator_for_point(
    device: &ID3D11Device,
    context: &ID3D11DeviceContext,
    point: (i32, i32),
) -> Option<SharedOutput> {
    let dxgi_device: IDXGIDevice = device.cast().ok()?;
    let adapter: IDXGIAdapter = unsafe { dxgi_device.GetAdapter() }.ok()?;

    let mut fallback = None;
    let mut chosen = None;
    let mut idx = 0u32;
    while let Ok(output) = unsafe { adapter.EnumOutputs(idx) } {
        idx += 1;
        let Ok(desc) = (unsafe { output.GetDesc() }) else {
            continue;
        };
        let r = desc.DesktopCoordinates;
        if fallback.is_none() {
            fallback = Some((output.clone(), r));
        }
        if point.0 >= r.left && point.0 < r.right && point.1 >= r.top && point.1 < r.bottom {
            chosen = Some((output, r));
            break;
        }
    }

    let (output, desktop_rect) = chosen.or(fallback)?;
    let output1: IDXGIOutput1 = output.cast().ok()?;
    let dupl = unsafe { output1.DuplicateOutput(device) }.ok()?;
    Some(SharedOutput {
        dupl,
        owner_device: device.clone(),
        owner_context: context.clone(),
        desktop_copy: None,
        shared_handle: None,
        desktop_size: (0, 0),
        desktop_rect,
        has_frame: false,
        frame_seq: 0,
        last_acquire: None,
        last_used: Instant::now(),
    })
}

#[cfg(target_os = "windows")]
fn acquire_latest_frame(out: &mut SharedOutput) -> bool {
    // Non-blocking poll so the process-wide HUB mutex is never held across a 16ms OS wait;
    // `DdaIdlePacer` keeps polling immediately while awaiting the first frame.
    let mut info = DXGI_OUTDUPL_FRAME_INFO::default();
    let mut resource = None;
    match unsafe { out.dupl.AcquireNextFrame(0, &mut info, &mut resource) } {
        Ok(()) => {
            let mut ok = true;
            // DXGI can return S_OK with LastPresentTime == 0 && AccumulatedFrames == 0
            // (e.g. initial empty frame or cursor-only update) where `tex` is uninitialized/black.
            let has_image_update = info.LastPresentTime != 0 || info.AccumulatedFrames > 0;
            if has_image_update {
                if let Some(res) = resource {
                    if let Ok(tex) = res.cast::<ID3D11Texture2D>() {
                        let mut desc = D3D11_TEXTURE2D_DESC::default();
                        unsafe { tex.GetDesc(&mut desc) };
                        // shortcut: SDR BGRA8 only, add HDR FP16 tonemap pass when needed
                        if desc.Format != DXGI_FORMAT_B8G8R8A8_UNORM {
                            ok = false;
                        } else {
                            let size = (desc.Width, desc.Height);
                            if out.desktop_copy.is_none() || out.desktop_size != size {
                                out.desktop_copy =
                                    create_bgra_texture(&out.owner_device, size.0, size.1, true);
                                out.shared_handle = out.desktop_copy.as_ref().and_then(|t| {
                                    let dxgi_res: IDXGIResource = t.cast().ok()?;
                                    unsafe { dxgi_res.GetSharedHandle() }.ok()
                                });
                                out.desktop_size = size;
                            }
                            if let Some(copy) = out.desktop_copy.as_ref() {
                                unsafe {
                                    out.owner_context.CopyResource(copy, &tex);
                                }
                                out.has_frame = true;
                                out.frame_seq = out.frame_seq.wrapping_add(1);
                            } else {
                                ok = false;
                            }
                        }
                    } else {
                        ok = false;
                    }
                }
            }
            let _ = unsafe { out.dupl.ReleaseFrame() };
            ok
        }
        Err(err) if err.code() == DXGI_ERROR_WAIT_TIMEOUT => true,
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn crop_rect_clamps_partially_off_monitor_windows() {
        let crop = compute_crop_rect((-40, 100), (400, 300), (0, 0), (1920, 1080))
            .expect("visible intersection");
        assert_eq!(
            crop,
            CropRect {
                src_left: 0,
                src_top: 100,
                src_right: 360,
                src_bottom: 400,
                dst_x: 40,
                dst_y: 0,
            }
        );

        // Secondary monitor at x = 1920.
        let secondary = compute_crop_rect((2020, 50), (300, 200), (1920, 0), (2560, 1440))
            .expect("secondary monitor crop");
        assert_eq!(secondary.src_left, 100);
        assert_eq!(secondary.src_top, 50);
        assert_eq!(secondary.src_right, 400);
        assert_eq!(secondary.src_bottom, 250);
        assert_eq!((secondary.dst_x, secondary.dst_y), (0, 0));

        // Completely outside monitor returns None.
        assert!(compute_crop_rect((-500, 0), (300, 200), (0, 0), (1920, 1080)).is_none());
    }

    #[test]
    fn idle_pacer_backs_off_when_still_and_wakes_immediately_on_motion() {
        let mut pacer = DdaIdlePacer::default();
        assert_eq!(pacer.next(true, false, false, false), DdaCadence::Immediate);
        assert_eq!(pacer.next(false, true, false, false), DdaCadence::Immediate);
        assert_eq!(pacer.next(false, false, true, true), DdaCadence::Immediate);

        // Background video moves while UI is idle -> capped at ~30 fps.
        assert_eq!(
            pacer.next(false, false, true, false),
            DdaCadence::PollAfter(DdaIdlePacer::VIDEO_POLL)
        );

        // Static desktop steps down from 100ms to 250ms after 8 still polls.
        for _ in 0..8 {
            assert_eq!(
                pacer.next(false, false, false, false),
                DdaCadence::PollAfter(DdaIdlePacer::IDLE_WARM_POLL)
            );
        }
        assert_eq!(
            pacer.next(false, false, false, false),
            DdaCadence::PollAfter(DdaIdlePacer::IDLE_DEEP_POLL)
        );

        // Any new background frame resets backoff to 30 fps when interactive (or 8 fps unfocused);
        // window drag returns to full rate.
        assert_eq!(
            pacer.next(false, false, true, false),
            DdaCadence::PollAfter(DdaIdlePacer::VIDEO_POLL)
        );
        assert_eq!(
            pacer.next_with_focus(false, false, true, false, false),
            DdaCadence::PollAfter(DdaIdlePacer::UNFOCUSED_VIDEO_POLL)
        );
        assert_eq!(pacer.next(false, false, true, true), DdaCadence::Immediate);
    }
}
