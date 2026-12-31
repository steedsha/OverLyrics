//! Rounded outer drop shadow for borderless transparent Windows (`WS_EX_NOREDIRECTIONBITMAP`).
//!
//! Windows 11 DWM only renders its native outer drop shadow when `DWMWCP_ROUND` (fixed 8px radius)
//! is active. Transparent windows with custom corner radii (`cornerRadius = 0..36px`) use
//! `DWMWCP_DONOTROUND` so DWM does not clip or bleed an 8px corner behind transparent pixels,
//! which also disables DWM's shadow. This module attaches a lightweight click-through layered
//! shadow window (`WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW`)
//! directly behind the owner HWND and keeps it locked in sync via `WM_WINDOWPOSCHANGED`.

/// Shadow padding in logical DIPs on each side of the owner window.
const SHADOW_PAD_DIP: f32 = 22.0;

/// Computes the physical pixel padding for the layered shadow window.
pub fn shadow_pad_px(dpi_scale: f32) -> u32 {
    (SHADOW_PAD_DIP * dpi_scale.clamp(0.75, 4.0))
        .round()
        .clamp(16.0, 96.0) as u32
}

#[inline]
fn sd_rounded_box(px: f32, py: f32, half_w: f32, half_h: f32, radius: f32) -> f32 {
    let qx = px.abs() - (half_w - radius);
    let qy = py.abs() - (half_h - radius);
    let out_len = qx.max(0.0).hypot(qy.max(0.0));
    out_len + qx.max(qy).min(0.0) - radius
}

#[inline]
fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let denom = edge1 - edge0;
    if denom.abs() < 1e-6 {
        return if x >= edge1 { 1.0 } else { 0.0 };
    }
    let t = ((x - edge0) / denom).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// 1D Gaussian edge integral `0.5 * erfc(d / (sqrt(2) * sigma))` (Abramowitz & Stegun 7.1.25).
/// Models a blurred window edge cleanly instead of leaving a flat dark plateau around `d = 0`.
#[inline]
fn gaussian_edge_falloff(d: f32, inv_sqrt2_sigma: f32) -> f32 {
    let x = d * inv_sqrt2_sigma;
    let ax = x.abs();
    let p = 1.0 + ax * (0.278393 + ax * (0.230389 + ax * (0.000972 + ax * 0.078108)));
    let p2 = p * p;
    let half_erfc = 0.5 / (p2 * p2);
    if x >= 0.0 { half_erfc } else { 1.0 - half_erfc }
}

/// Rasterizes a top-down premultiplied BGRA outer shadow matching an arbitrary rounded window.
///
/// Pixels strictly inside the owner's rounded rectangle remain fully transparent (`alpha = 0`)
/// so the shadow never tints translucent window interiors or leaks at custom corners.
pub fn rasterize_rounded_shadow(
    win_w: u32,
    win_h: u32,
    pad: u32,
    radius_px: f32,
    dpi_scale: f32,
    active: bool,
) -> (u32, u32, Vec<u8>) {
    let total_w = win_w.saturating_add(pad.saturating_mul(2));
    let total_h = win_h.saturating_add(pad.saturating_mul(2));
    let mut buf = vec![0u8; (total_w as usize) * (total_h as usize) * 4];
    rasterize_rounded_shadow_into(win_w, win_h, pad, radius_px, dpi_scale, active, &mut buf);
    (total_w, total_h, buf)
}

/// 9-slice direct-into-buffer shadow rasterizer (zero heap `Vec` allocation on live resize):
/// computes exact SDF+Gaussian shading for the 4 corners and 1D edge profiles, then fills
/// the straight top/bottom/left/right edge spans directly into a zero-initialized BGRA buffer.
pub fn rasterize_rounded_shadow_into(
    win_w: u32,
    win_h: u32,
    pad: u32,
    radius_px: f32,
    dpi_scale: f32,
    active: bool,
    buf: &mut [u8],
) {
    let total_w = win_w.saturating_add(pad.saturating_mul(2));
    let total_h = win_h.saturating_add(pad.saturating_mul(2));
    let expected = (total_w as usize)
        .saturating_mul(total_h as usize)
        .saturating_mul(4);
    if win_w == 0 || win_h == 0 || pad == 0 || buf.len() < expected {
        return;
    }

    let scale = dpi_scale.clamp(0.75, 4.0);
    let pad_f = pad as f32;
    let hw = win_w as f32 * 0.5;
    let hh = win_h as f32 * 0.5;
    let cx = pad_f + hw;
    let cy = pad_f + hh;
    let r = radius_px.clamp(0.0, hw.min(hh));

    let amb_off_y = 4.0 * scale;
    let con_off_y = 1.0 * scale;
    let inv_s_amb = 1.0 / (std::f32::consts::SQRT_2 * 7.5 * scale);
    let inv_s_con = 1.0 / (std::f32::consts::SQRT_2 * 1.8 * scale);
    let (amb_peak, con_peak) = if active {
        (0.24_f32, 0.14_f32)
    } else {
        (0.13_f32, 0.08_f32)
    };

    let r_ceil = r.ceil() as u32 + 1;
    let inner_x0 = (pad + r_ceil).min(total_w);
    let inner_x1 = pad
        .saturating_add(win_w.saturating_sub(r_ceil))
        .max(inner_x0)
        .min(total_w);
    let inner_y0 = (pad + r_ceil).min(total_h);
    let inner_y1 = pad
        .saturating_add(win_h.saturating_sub(r_ceil))
        .max(inner_y0)
        .min(total_h);

    let fade_start = pad_f * 0.72;
    let eval_alpha = |x: u32, y: u32| -> u8 {
        let px = x as f32 + 0.5 - cx;
        let py = y as f32 + 0.5 - cy;
        let d_win = sd_rounded_box(px, py, hw, hh, r);
        if d_win <= 0.0 || d_win >= pad_f {
            return 0;
        }
        let edge_fade = 1.0 - smoothstep(fade_start, pad_f, d_win);
        if edge_fade <= 1e-4 {
            return 0;
        }
        // Soft 1px outer ramp so the boundary against the window's 1px edge stays crisp.
        let inner_ramp = smoothstep(0.0, 0.75, d_win);
        let d_amb = sd_rounded_box(px, py - amb_off_y, hw, hh, r);
        let d_con = sd_rounded_box(px, py - con_off_y, hw, hh, r);
        let a_amb = amb_peak * gaussian_edge_falloff(d_amb, inv_s_amb);
        let a_con = con_peak * gaussian_edge_falloff(d_con, inv_s_con);
        let alpha = (1.0 - (1.0 - a_amb) * (1.0 - a_con)) * edge_fade * inner_ramp;
        (alpha * 255.0 + 0.5).clamp(0.0, 255.0) as u8
    };

    let row_bytes = (total_w as usize) * 4;
    let write_px = |buf: &mut [u8], x: u32, y: u32| {
        let a = eval_alpha(x, y);
        if a > 0 {
            let idx = (y as usize) * row_bytes + (x as usize) * 4;
            // Pure black premultiplied BGRA is `(0, 0, 0, a)`.
            buf[idx + 3] = a;
        }
    };

    // 1. Top & bottom bands: exact 4 corners + 1D constant horizontal edge fills.
    let mid_x = total_w / 2;
    for y in (0..inner_y0).chain(inner_y1..total_h) {
        for x in 0..inner_x0 {
            write_px(buf, x, y);
        }
        if inner_x1 > inner_x0 {
            let edge_a = eval_alpha(mid_x, y);
            if edge_a > 0 {
                let row_start = (y as usize) * row_bytes;
                for x in inner_x0..inner_x1 {
                    buf[row_start + (x as usize) * 4 + 3] = edge_a;
                }
            }
        }
        for x in inner_x1..total_w {
            write_px(buf, x, y);
        }
    }

    // 2. Left & right straight vertical strips: evaluate 1 representative row (when tall
    // enough that vertical light offset no longer bends the straight vertical edge) and
    // copy directly into each row; fall back to exact eval near the vertical light seam.
    let safe_y0 = inner_y0.saturating_add(amb_off_y.ceil() as u32 + 2).min(inner_y1);
    let safe_y1 = inner_y1.saturating_sub(amb_off_y.ceil() as u32 + 2).max(safe_y0);
    for y in inner_y0..safe_y0 {
        for x in 0..inner_x0 {
            write_px(buf, x, y);
        }
        for x in inner_x1..total_w {
            write_px(buf, x, y);
        }
    }
    if safe_y1 > safe_y0 {
        // Compute one reference row inside the vertical straight span, then memcpy it.
        let ref_y = safe_y0;
        for x in 0..inner_x0 {
            write_px(buf, x, ref_y);
        }
        for x in inner_x1..total_w {
            write_px(buf, x, ref_y);
        }
        let ref_row_start = (ref_y as usize) * row_bytes;
        let left_bytes = (inner_x0 as usize) * 4;
        let right_off = (inner_x1 as usize) * 4;
        let right_bytes = row_bytes.saturating_sub(right_off);
        for y in (safe_y0 + 1)..safe_y1 {
            let dst_row_start = (y as usize) * row_bytes;
            if left_bytes > 0 {
                buf.copy_within(ref_row_start..ref_row_start + left_bytes, dst_row_start);
            }
            if right_bytes > 0 {
                buf.copy_within(
                    ref_row_start + right_off..ref_row_start + right_off + right_bytes,
                    dst_row_start + right_off,
                );
            }
        }
    }
    for y in safe_y1..inner_y1 {
        for x in 0..inner_x0 {
            write_px(buf, x, y);
        }
        for x in inner_x1..total_w {
            write_px(buf, x, y);
        }
    }
}

/// Manages a click-through layered outer drop shadow attached to a single owner HWND.
pub struct WindowShadow {
    #[cfg(target_os = "windows")]
    owner_hwnd: isize,
    #[cfg(target_os = "windows")]
    last_enabled: bool,
    #[cfg(target_os = "windows")]
    last_radius_q: i32,
    #[cfg(target_os = "windows")]
    last_dpi_q: i32,
}

impl Default for WindowShadow {
    fn default() -> Self {
        Self {
            #[cfg(target_os = "windows")]
            owner_hwnd: 0,
            #[cfg(target_os = "windows")]
            last_enabled: false,
            #[cfg(target_os = "windows")]
            last_radius_q: -1,
            #[cfg(target_os = "windows")]
            last_dpi_q: -1,
        }
    }
}

impl WindowShadow {
    pub fn new() -> Self {
        Self::default()
    }

    /// Synchronizes visibility, corner radius, DPI scale, and geometry with `owner_hwnd`.
    pub fn sync(&mut self, owner_hwnd: isize, enabled: bool, corner_radius_dip: f32, dpi_scale: f32) {
        #[cfg(target_os = "windows")]
        win::sync_shadow(self, owner_hwnd, enabled, corner_radius_dip, dpi_scale);
        #[cfg(not(target_os = "windows"))]
        let _ = (owner_hwnd, enabled, corner_radius_dip, dpi_scale);
    }

    /// Detaches and destroys the layered shadow window if currently attached.
    pub fn detach(&mut self) {
        #[cfg(target_os = "windows")]
        win::detach_shadow(self);
    }
}

impl Drop for WindowShadow {
    fn drop(&mut self) {
        self.detach();
    }
}

#[cfg(target_os = "windows")]
mod win {
    use std::collections::HashMap;
    use std::sync::{Mutex, Once, OnceLock};

    use windows::Win32::{
        Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, SIZE, WPARAM},
        Graphics::Gdi::{
            AC_SRC_ALPHA, AC_SRC_OVER, BI_RGB, BITMAPINFO, BITMAPINFOHEADER, BLENDFUNCTION,
            CreateCompatibleDC, CreateDIBSection, DIB_RGB_COLORS, DeleteDC, DeleteObject,
            SelectObject,
        },
        UI::Shell::{DefSubclassProc, RemoveWindowSubclass, SetWindowSubclass},
        UI::WindowsAndMessaging::{
            CreateWindowExW, DefWindowProcW, DestroyWindow, GWL_EXSTYLE, GetForegroundWindow,
            GetWindowLongW, GetWindowRect, HWND_NOTOPMOST, HWND_TOPMOST, IsIconic, IsWindowVisible,
            IsZoomed, RegisterClassExW, SW_HIDE, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSENDCHANGING,
            SWP_NOSIZE, SWP_SHOWWINDOW, SetWindowPos, ShowWindow, ULW_ALPHA, UpdateLayeredWindow,
            WM_ACTIVATE, WM_DESTROY, WM_SHOWWINDOW, WM_WINDOWPOSCHANGED, WNDCLASSEXW,
            WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_EX_TOPMOST, WS_EX_TRANSPARENT,
            WS_POPUP,
        },
    };
    use windows::core::PCWSTR;

    use super::{WindowShadow, rasterize_rounded_shadow_into, shadow_pad_px};

    static SHADOW_CLASS_UTF16: &[u16] = &[
        b'O' as u16, b'l' as u16, b'y' as u16, b'W' as u16, b'i' as u16, b'n' as u16,
        b'd' as u16, b'o' as u16, b'w' as u16, b'S' as u16, b'h' as u16, b'a' as u16,
        b'd' as u16, b'o' as u16, b'w' as u16, 0,
    ];

    const SHADOW_SUBCLASS_ID: usize = 0x4F4C_5953;
    const INACTIVE_SHADOW_ALPHA: u8 = 146;

    #[derive(Clone, Copy)]
    struct HookState {
        shadow_hwnd: isize,
        enabled: bool,
        active: bool,
        radius_dip: f32,
        dpi_scale: f32,
        rendered_w: i32,
        rendered_h: i32,
        rendered_pad: i32,
        rendered_radius_q: i32,
        shown: bool,
    }

    fn hooks() -> &'static Mutex<HashMap<isize, HookState>> {
        static HOOKS: OnceLock<Mutex<HashMap<isize, HookState>>> = OnceLock::new();
        HOOKS.get_or_init(|| Mutex::new(HashMap::new()))
    }

    fn ensure_shadow_class() {
        static REGISTER: Once = Once::new();
        REGISTER.call_once(|| unsafe {
            let wc = WNDCLASSEXW {
                cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
                lpfnWndProc: Some(shadow_wndproc),
                lpszClassName: PCWSTR::from_raw(SHADOW_CLASS_UTF16.as_ptr()),
                ..Default::default()
            };
            let _ = RegisterClassExW(&wc);
        });
    }

    unsafe extern "system" fn shadow_wndproc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) }
    }

    unsafe extern "system" fn owner_subclass_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
        uidsubclass: usize,
        _dwrefdata: usize,
    ) -> LRESULT {
        let key = hwnd.0 as isize;
        if msg == WM_DESTROY {
            let shadow_hwnd = {
                hooks()
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .remove(&key)
                    .map(|s| s.shadow_hwnd)
            };
            unsafe {
                let _ = RemoveWindowSubclass(hwnd, Some(owner_subclass_proc), uidsubclass);
                if let Some(sh) = shadow_hwnd.filter(|&h| h != 0) {
                    let _ = DestroyWindow(HWND(sh as *mut core::ffi::c_void));
                }
            }
            return unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
        }

        let res = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };

        match msg {
            WM_WINDOWPOSCHANGED => {
                sync_geometry_for_owner(key);
            }
            WM_SHOWWINDOW => {
                if wparam.0 == 0 {
                    hide_shadow_for_owner(key);
                } else {
                    sync_geometry_for_owner(key);
                }
            }
            WM_ACTIVATE => {
                let active = (wparam.0 & 0xFFFF) != 0;
                let update_target = {
                    let mut map = hooks().lock().unwrap_or_else(|p| p.into_inner());
                    if let Some(st) = map.get_mut(&key) {
                        let diff = st.active != active;
                        st.active = active;
                        (diff && st.enabled && st.shown && st.shadow_hwnd != 0)
                            .then_some(st.shadow_hwnd)
                    } else {
                        None
                    }
                };
                if let Some(sh) = update_target {
                    update_shadow_alpha(HWND(sh as *mut core::ffi::c_void), active);
                }
            }
            _ => {}
        }

        res
    }

    fn update_shadow_alpha(shadow_hwnd: HWND, active: bool) {
        let blend = BLENDFUNCTION {
            BlendOp: AC_SRC_OVER as u8,
            BlendFlags: 0,
            SourceConstantAlpha: if active { 255 } else { INACTIVE_SHADOW_ALPHA },
            AlphaFormat: AC_SRC_ALPHA as u8,
        };
        unsafe {
            let _ = UpdateLayeredWindow(
                shadow_hwnd,
                None,
                None,
                None,
                None,
                None,
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            );
        }
    }

    fn hide_shadow_for_owner(owner_key: isize) {
        let (shadow_hwnd, had_surface) = {
            let mut map = hooks().lock().unwrap_or_else(|p| p.into_inner());
            let Some(st) = map.get_mut(&owner_key) else {
                return;
            };
            let had_surface = st.rendered_w > 0 || st.rendered_h > 0;
            if !st.shown && !had_surface {
                return;
            }
            st.shown = false;
            st.rendered_w = 0;
            st.rendered_h = 0;
            st.rendered_pad = 0;
            st.rendered_radius_q = -1;
            (st.shadow_hwnd, had_surface)
        };
        if shadow_hwnd != 0 {
            let sh = HWND(shadow_hwnd as *mut core::ffi::c_void);
            unsafe {
                let _ = ShowWindow(sh, SW_HIDE);
            }
            if had_surface {
                // Shrink DWM's layered redirection surface from full-window (5-16 MB) to 1x1.
                let _ = upload_layered_with(sh, 0, 0, 1, 1, false, |buf| {
                    buf[..4].copy_from_slice(&[0, 0, 0, 0]);
                });
            }
        }
    }

    fn upload_layered_with(
        shadow_hwnd: HWND,
        dst_x: i32,
        dst_y: i32,
        total_w: u32,
        total_h: u32,
        active: bool,
        fill_dib: impl FnOnce(&mut [u8]),
    ) -> bool {
        unsafe {
            let mem_dc = CreateCompatibleDC(None);
            if mem_dc.is_invalid() {
                return false;
            }
            let bmi = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: std::mem::size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: total_w as i32,
                    biHeight: -(total_h as i32), // Top-down DIB.
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bits: *mut core::ffi::c_void = core::ptr::null_mut();
            let Ok(hbm) = CreateDIBSection(Some(mem_dc), &bmi, DIB_RGB_COLORS, &mut bits, None, 0)
            else {
                let _ = DeleteDC(mem_dc);
                return false;
            };
            if bits.is_null() {
                let _ = DeleteObject(hbm.into());
                let _ = DeleteDC(mem_dc);
                return false;
            }
            let byte_len = (total_w as usize)
                .saturating_mul(total_h as usize)
                .saturating_mul(4);
            let dib_slice = core::slice::from_raw_parts_mut(bits.cast::<u8>(), byte_len);
            fill_dib(dib_slice);
            let old = SelectObject(mem_dc, hbm.into());
            let dst_pt = POINT { x: dst_x, y: dst_y };
            let wnd_size = SIZE {
                cx: total_w as i32,
                cy: total_h as i32,
            };
            let src_pt = POINT { x: 0, y: 0 };
            let blend = BLENDFUNCTION {
                BlendOp: AC_SRC_OVER as u8,
                BlendFlags: 0,
                SourceConstantAlpha: if active { 255 } else { INACTIVE_SHADOW_ALPHA },
                AlphaFormat: AC_SRC_ALPHA as u8,
            };
            let ok = UpdateLayeredWindow(
                shadow_hwnd,
                None,
                Some(&dst_pt),
                Some(&wnd_size),
                Some(mem_dc),
                Some(&src_pt),
                COLORREF(0),
                Some(&blend),
                ULW_ALPHA,
            )
            .is_ok();
            SelectObject(mem_dc, old);
            let _ = DeleteObject(hbm.into());
            let _ = DeleteDC(mem_dc);
            ok
        }
    }

    fn sync_geometry_for_owner(owner_key: isize) {
        let Some(st) = ({
            hooks()
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get(&owner_key)
                .copied()
        }) else {
            return;
        };
        if st.shadow_hwnd == 0 {
            return;
        }
        let owner = HWND(owner_key as *mut core::ffi::c_void);
        let shadow = HWND(st.shadow_hwnd as *mut core::ffi::c_void);
        let visible_and_normal = st.enabled
            && unsafe {
                IsWindowVisible(owner).as_bool()
                    && !IsIconic(owner).as_bool()
                    && !IsZoomed(owner).as_bool()
            };
        if !visible_and_normal {
            hide_shadow_for_owner(owner_key);
            return;
        }
        let mut rect = RECT::default();
        if unsafe { GetWindowRect(owner, &mut rect) }.is_err() {
            return;
        }
        let w = (rect.right - rect.left).max(0);
        let h = (rect.bottom - rect.top).max(0);
        if w <= 0 || h <= 0 {
            hide_shadow_for_owner(owner_key);
            return;
        }

        let pad = shadow_pad_px(st.dpi_scale) as i32;
        let radius_px = (st.radius_dip * st.dpi_scale.clamp(0.75, 4.0)).max(0.0);
        let radius_q = (radius_px * 4.0).round() as i32;
        let dst_x = rect.left - pad;
        let dst_y = rect.top - pad;
        let total_w = w + pad * 2;
        let total_h = h + pad * 2;

        let needs_redraw = st.rendered_w != w
            || st.rendered_h != h
            || st.rendered_pad != pad
            || st.rendered_radius_q != radius_q;

        if needs_redraw {
            let bw = (w as u32).saturating_add((pad as u32).saturating_mul(2));
            let bh = (h as u32).saturating_add((pad as u32).saturating_mul(2));
            if upload_layered_with(shadow, dst_x, dst_y, bw, bh, st.active, |dib| {
                rasterize_rounded_shadow_into(
                    w as u32,
                    h as u32,
                    pad as u32,
                    radius_px,
                    st.dpi_scale,
                    true,
                    dib,
                );
            }) {
                let mut map = hooks().lock().unwrap_or_else(|p| p.into_inner());
                if let Some(entry) = map.get_mut(&owner_key) {
                    entry.rendered_w = w;
                    entry.rendered_h = h;
                    entry.rendered_pad = pad;
                    entry.rendered_radius_q = radius_q;
                }
            }
        }

        unsafe {
            let owner_topmost = (GetWindowLongW(owner, GWL_EXSTYLE) & WS_EX_TOPMOST.0 as i32) != 0;
            let shadow_topmost = (GetWindowLongW(shadow, GWL_EXSTYLE) & WS_EX_TOPMOST.0 as i32) != 0;
            if owner_topmost != shadow_topmost {
                let z = if owner_topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
                let _ = SetWindowPos(
                    shadow,
                    Some(z),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOSENDCHANGING,
                );
            }
            let _ = SetWindowPos(
                shadow,
                Some(owner),
                dst_x,
                dst_y,
                total_w,
                total_h,
                SWP_NOACTIVATE | SWP_NOSENDCHANGING | SWP_SHOWWINDOW,
            );
        }
        let mut map = hooks().lock().unwrap_or_else(|p| p.into_inner());
        if let Some(entry) = map.get_mut(&owner_key) {
            entry.shown = true;
        }
    }

    fn attach_owner(owner_key: isize, corner_radius_dip: f32, dpi_scale: f32) -> bool {
        if owner_key == 0 {
            return false;
        }
        ensure_shadow_class();
        let owner = HWND(owner_key as *mut core::ffi::c_void);
        let shadow = unsafe {
            CreateWindowExW(
                WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_NOACTIVATE | WS_EX_TOOLWINDOW,
                PCWSTR::from_raw(SHADOW_CLASS_UTF16.as_ptr()),
                PCWSTR::null(),
                WS_POPUP,
                0,
                0,
                1,
                1,
                None,
                None,
                None,
                None,
            )
        };
        let Ok(shadow_hwnd) = shadow else {
            return false;
        };
        let active = unsafe { GetForegroundWindow() == owner };
        {
            let mut map = hooks().lock().unwrap_or_else(|p| p.into_inner());
            map.insert(
                owner_key,
                HookState {
                    shadow_hwnd: shadow_hwnd.0 as isize,
                    enabled: true,
                    active,
                    radius_dip: corner_radius_dip,
                    dpi_scale,
                    rendered_w: 0,
                    rendered_h: 0,
                    rendered_pad: 0,
                    rendered_radius_q: -1,
                    shown: false,
                },
            );
        }
        let installed = unsafe {
            SetWindowSubclass(owner, Some(owner_subclass_proc), SHADOW_SUBCLASS_ID, 0).as_bool()
        };
        if !installed {
            hooks()
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .remove(&owner_key);
            unsafe {
                let _ = DestroyWindow(shadow_hwnd);
            }
            return false;
        }
        true
    }

    pub(super) fn sync_shadow(
        this: &mut WindowShadow,
        owner_hwnd: isize,
        enabled: bool,
        corner_radius_dip: f32,
        dpi_scale: f32,
    ) {
        if owner_hwnd == 0 {
            return;
        }
        let radius_q = (corner_radius_dip * 10.0).round() as i32;
        let dpi_q = (dpi_scale * 100.0).round() as i32;
        if this.owner_hwnd == owner_hwnd
            && this.last_enabled == enabled
            && this.last_radius_q == radius_q
            && this.last_dpi_q == dpi_q
        {
            if !enabled {
                return;
            }
            let already_shown = hooks()
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .get(&owner_hwnd)
                .is_some_and(|st| st.shown);
            if already_shown {
                return;
            }
        }
        if this.owner_hwnd != 0 && this.owner_hwnd != owner_hwnd {
            detach_shadow(this);
        }
        if this.owner_hwnd == 0 {
            if !enabled {
                this.last_enabled = false;
                return;
            }
            if !attach_owner(owner_hwnd, corner_radius_dip, dpi_scale) {
                return;
            }
            this.owner_hwnd = owner_hwnd;
            this.last_enabled = true;
            this.last_radius_q = radius_q;
            this.last_dpi_q = dpi_q;
            sync_geometry_for_owner(owner_hwnd);
            return;
        }

        let needs_sync = {
            let mut map = hooks().lock().unwrap_or_else(|p| p.into_inner());
            if let Some(st) = map.get_mut(&owner_hwnd) {
                let changed = st.enabled != enabled
                    || (st.radius_dip - corner_radius_dip).abs() > 0.1
                    || (st.dpi_scale - dpi_scale).abs() > 0.01
                    || (enabled && !st.shown);
                st.enabled = enabled;
                st.radius_dip = corner_radius_dip;
                st.dpi_scale = dpi_scale;
                changed
            } else {
                false
            }
        };
        this.last_enabled = enabled;
        this.last_radius_q = radius_q;
        this.last_dpi_q = dpi_q;
        if needs_sync {
            if enabled {
                sync_geometry_for_owner(owner_hwnd);
            } else {
                hide_shadow_for_owner(owner_hwnd);
            }
        }
    }

    pub(super) fn detach_shadow(this: &mut WindowShadow) {
        let owner_key = std::mem::take(&mut this.owner_hwnd);
        this.last_enabled = false;
        this.last_radius_q = -1;
        this.last_dpi_q = -1;
        if owner_key == 0 {
            return;
        }
        let state = hooks()
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .remove(&owner_key);
        if let Some(st) = state {
            unsafe {
                let owner = HWND(owner_key as *mut core::ffi::c_void);
                let _ = RemoveWindowSubclass(owner, Some(owner_subclass_proc), SHADOW_SUBCLASS_ID);
                if st.shadow_hwnd != 0 {
                    let _ = DestroyWindow(HWND(st.shadow_hwnd as *mut core::ffi::c_void));
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rounded_shadow_is_hollow_inside_fades_to_zero_at_edges_and_respects_radius() {
        let pad = shadow_pad_px(1.0);
        let (tw, th, bgra) = rasterize_rounded_shadow(120, 80, pad, 20.0, 1.0, true);
        assert_eq!(tw, 120 + pad * 2);
        assert_eq!(th, 80 + pad * 2);

        let alpha_at = |x: u32, y: u32| -> u8 {
            bgra[((y as usize) * (tw as usize) + (x as usize)) * 4 + 3]
        };

        // Window interior must stay strictly transparent (0).
        assert_eq!(alpha_at(pad + 60, pad + 40), 0);
        assert_eq!(alpha_at(pad + 20, pad + 20), 0);

        // Just outside the bottom & top edges must have visible shadow, stronger underneath.
        let bottom_near = alpha_at(pad + 60, pad + 80 + 3);
        let top_near = alpha_at(pad + 60, pad - 3);
        assert!(bottom_near > 30, "expected visible bottom shadow, got {bottom_near}");
        assert!(top_near > 10, "expected visible top shadow, got {top_near}");
        assert!(
            bottom_near > top_near,
            "downward light offset should make bottom shadow deeper than top ({bottom_near} vs {top_near})"
        );

        // Outer border of the shadow canvas must fade cleanly to 0 (no clipped box edge).
        assert_eq!(alpha_at(0, th / 2), 0);
        assert_eq!(alpha_at(tw - 1, th / 2), 0);
        assert_eq!(alpha_at(tw / 2, 0), 0);
        assert_eq!(alpha_at(tw / 2, th - 1), 0);

        // Inactive shadow should be softer than active shadow.
        let (_, _, inactive) = rasterize_rounded_shadow(120, 80, pad, 20.0, 1.0, false);
        let inactive_bottom =
            inactive[((pad + 83) as usize * (tw as usize) + (pad + 60) as usize) * 4 + 3];
        assert!(inactive_bottom > 0 && inactive_bottom < bottom_near);
    }

    #[test]
    fn nine_slice_shadow_matches_symmetric_straight_edges() {
        let pad = shadow_pad_px(1.5);
        let (tw, th, bgra) = rasterize_rounded_shadow(320, 540, pad, 24.0, 1.5, true);
        let alpha_at = |x: u32, y: u32| -> u8 {
            bgra[((y as usize) * (tw as usize) + (x as usize)) * 4 + 3]
        };
        // Straight horizontal edge pixels along top/bottom must be uniform across the span.
        let mid_top_a = alpha_at(tw / 2, pad - 4);
        assert_eq!(alpha_at(tw / 2 - 40, pad - 4), mid_top_a);
        assert_eq!(alpha_at(tw / 2 + 40, pad - 4), mid_top_a);
        // Straight vertical edge pixels along left/right must be uniform and symmetric.
        let mid_left_a = alpha_at(pad - 4, th / 2);
        let mid_right_a = alpha_at(tw - pad + 3, th / 2);
        assert!(mid_left_a > 10);
        assert_eq!(mid_left_a, mid_right_a);
        assert_eq!(alpha_at(pad - 4, th / 2 - 80), mid_left_a);
        assert_eq!(alpha_at(pad - 4, th / 2 + 80), mid_left_a);
    }
}
