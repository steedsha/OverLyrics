//! Win32 native window helpers (always-on-top, overlay styling, click-through, visibility,
//! global hotkey, aspect-ratio sizing, taskbar & HDR monitor queries).

mod hooks;
mod monitor;
mod overlay;

pub use hooks::{AspectResizeLock, LockHotkeyListener, set_aspect_resize_lock, set_min_track_size};
pub use monitor::{
    MonitorHdrInfo, TaskbarMetrics, is_taskbar_above, monitor_scale_at_point,
    query_monitor_hdr_state, query_taskbar_metrics, raise_above_taskbar, system_uses_light_theme,
    window_monitor_work_rect_physical,
};
pub use overlay::{
    configure_blurred_popover, configure_blurred_popover_zorder, configure_desktop_overlay,
    configure_desktop_overlay_zorder, disable_background_power_throttling,
    disable_dwm_corners_and_border, set_click_through, set_exclude_from_capture,
};

#[cfg(target_os = "windows")]
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

#[cfg(target_os = "windows")]
use windows::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::Gdi::ScreenToClient,
    UI::{
        Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON, VK_SHIFT},
        WindowsAndMessaging::{
            GetCursorPos, GetWindowRect, HWND_NOTOPMOST, HWND_TOPMOST, IsIconic, IsWindowVisible,
            SW_HIDE, SW_RESTORE, SW_SHOW, SW_SHOWNOACTIVATE, SWP_NOACTIVATE, SWP_NOMOVE,
            SWP_NOSIZE, SWP_NOZORDER, SetForegroundWindow, SetWindowPos, ShowWindow,
        },
    },
};

pub fn hwnd_from_window(window: &gpui::Window) -> Option<isize> {
    #[cfg(target_os = "windows")]
    {
        let handle = HasWindowHandle::window_handle(window).ok()?;
        match handle.as_raw() {
            RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
            _ => None,
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = window;
        None
    }
}

/// Returns `true` only when the cursor is directly over `hwnd` and NOT occluded
/// by another window in front of it (e.g. Settings or another application).
pub fn is_cursor_directly_over_hwnd(hwnd: isize) -> bool {
    #[cfg(target_os = "windows")]
    unsafe {
        use windows::Win32::Foundation::POINT;
        use windows::Win32::UI::WindowsAndMessaging::{
            GA_ROOT, GetAncestor, GetCursorPos, WindowFromPoint,
        };
        if hwnd == 0 {
            return false;
        }
        let mut pt = POINT::default();
        if GetCursorPos(&mut pt).is_err() {
            return false;
        }
        let under = WindowFromPoint(pt);
        if under.0.is_null() {
            return false;
        }
        let root = GetAncestor(under, GA_ROOT);
        let top = if root.0.is_null() { under } else { root };
        top.0 as isize == hwnd
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = hwnd;
        false
    }
}

pub fn set_always_on_top(hwnd: isize, on_top: bool) {
    #[cfg(target_os = "windows")]
    unsafe {
        if hwnd == 0 {
            return;
        }
        let h = HWND(hwnd as *mut core::ffi::c_void);
        let insert_after = if on_top { HWND_TOPMOST } else { HWND_NOTOPMOST };
        let _ = SetWindowPos(
            h,
            Some(insert_after),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
        );
    }
    #[cfg(not(target_os = "windows"))]
    let _ = (hwnd, on_top);
}

pub fn set_window_visible(hwnd: isize, visible: bool) {
    #[cfg(target_os = "windows")]
    unsafe {
        if hwnd == 0 {
            return;
        }
        let h = HWND(hwnd as *mut core::ffi::c_void);
        if visible {
            let _ = ShowWindow(h, SW_RESTORE);
            let _ = ShowWindow(h, SW_SHOW);
            let _ = SetForegroundWindow(h);
        } else {
            let _ = ShowWindow(h, SW_HIDE);
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = (hwnd, visible);
}

/// Shows or hides a reusable standalone popover window without destroying its HWND/SwapChain.
/// When `focus` is false, shows with `SW_SHOWNOACTIVATE` + `HWND_TOPMOST` so child submenus
/// appear instantly without stealing OS focus from the parent menu.
pub fn set_popover_visible(hwnd: isize, visible: bool, focus: bool) {
    #[cfg(target_os = "windows")]
    unsafe {
        if hwnd == 0 {
            return;
        }
        let h = HWND(hwnd as *mut core::ffi::c_void);
        if visible {
            if focus {
                let _ = ShowWindow(h, SW_SHOW);
                let _ = SetForegroundWindow(h);
            } else {
                let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
                let _ = SetWindowPos(
                    h,
                    Some(HWND_TOPMOST),
                    0,
                    0,
                    0,
                    0,
                    SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                );
            }
        } else {
            let _ = ShowWindow(h, SW_HIDE);
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = (hwnd, visible, focus);
}

/// Returns true when the given Win32 window is currently visible and not minimized.
pub fn is_hwnd_visible(hwnd: isize) -> bool {
    #[cfg(target_os = "windows")]
    unsafe {
        if hwnd == 0 {
            return false;
        }
        let h = HWND(hwnd as *mut core::ffi::c_void);
        IsWindowVisible(h).as_bool() && !IsIconic(h).as_bool()
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = hwnd;
        false
    }
}

/// Returns current OS cursor position in physical screen pixels.
pub fn cursor_screen_pos() -> Option<(i32, i32)> {
    #[cfg(target_os = "windows")]
    unsafe {
        let mut pt = POINT::default();
        if GetCursorPos(&mut pt).is_ok() {
            return Some((pt.x, pt.y));
        }
        None
    }
    #[cfg(not(target_os = "windows"))]
    {
        None
    }
}

/// Returns true while the primary left mouse button is physically pressed.
pub fn is_left_mouse_down() -> bool {
    #[cfg(target_os = "windows")]
    unsafe {
        (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

/// Returns true while either Shift key is physically pressed.
pub fn is_shift_down() -> bool {
    #[cfg(target_os = "windows")]
    unsafe {
        (GetAsyncKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

/// Returns the current OS cursor position in `window`-local client logical pixels,
/// continuing to track smoothly even after the cursor leaves `window`'s bounds.
pub fn cursor_in_window_logical(window: &gpui::Window) -> Option<(f32, f32)> {
    #[cfg(target_os = "windows")]
    unsafe {
        let hwnd = hwnd_from_window(window)?;
        if hwnd == 0 {
            return None;
        }
        let mut pt = POINT::default();
        GetCursorPos(&mut pt).ok()?;
        let h = HWND(hwnd as *mut core::ffi::c_void);
        if !ScreenToClient(h, &mut pt).as_bool() {
            return None;
        }
        let sf = window.scale_factor().max(0.5);
        Some((pt.x as f32 / sf, pt.y as f32 / sf))
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = window;
        None
    }
}

/// Moves `hwnd` to physical screen coordinates `(x, y)` without changing size or Z-order.
pub fn move_window_physical(hwnd: isize, x: i32, y: i32) {
    #[cfg(target_os = "windows")]
    unsafe {
        if hwnd == 0 {
            return;
        }
        let h = HWND(hwnd as *mut core::ffi::c_void);
        let _ = SetWindowPos(
            h,
            None,
            x,
            y,
            0,
            0,
            SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
    #[cfg(not(target_os = "windows"))]
    let _ = (hwnd, x, y);
}

/// Moves and resizes `hwnd` in physical screen coordinates without changing Z-order or activation.
pub fn set_window_rect_physical(hwnd: isize, x: i32, y: i32, w: i32, h: i32) {
    #[cfg(target_os = "windows")]
    unsafe {
        if hwnd == 0 || w <= 0 || h <= 0 {
            return;
        }
        let handle = HWND(hwnd as *mut core::ffi::c_void);
        let _ = SetWindowPos(
            handle,
            None,
            x,
            y,
            w,
            h,
            SWP_NOZORDER | SWP_NOACTIVATE,
        );
    }
    #[cfg(not(target_os = "windows"))]
    let _ = (hwnd, x, y, w, h);
}

/// Returns `hwnd`'s current screen rectangle `(left, top, width, height)` in physical pixels.
pub fn window_rect_physical(hwnd: isize) -> Option<(i32, i32, i32, i32)> {
    #[cfg(target_os = "windows")]
    unsafe {
        if hwnd == 0 {
            return None;
        }
        let h = HWND(hwnd as *mut core::ffi::c_void);
        let mut rc = RECT::default();
        if GetWindowRect(h, &mut rc).is_ok() {
            Some((
                rc.left,
                rc.top,
                (rc.right - rc.left).max(1),
                (rc.bottom - rc.top).max(1),
            ))
        } else {
            None
        }
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = hwnd;
        None
    }
}

/// Returns true if the OS cursor is currently inside `hwnd`'s screen rectangle.
pub fn cursor_in_window(hwnd: isize) -> bool {
    #[cfg(target_os = "windows")]
    unsafe {
        if hwnd == 0 {
            return false;
        }
        let h = HWND(hwnd as *mut core::ffi::c_void);
        let mut pt = POINT::default();
        let mut rc = RECT::default();
        if GetCursorPos(&mut pt).is_ok() && GetWindowRect(h, &mut rc).is_ok() {
            return pt.x >= rc.left && pt.x < rc.right && pt.y >= rc.top && pt.y < rc.bottom;
        }
        false
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = hwnd;
        false
    }
}

/// Hands off an active left-button drag on a clickable client area to the native
/// Win32 move loop via a posted `WM_SYSCOMMAND(SC_MOVE | HTCAPTION)`.
pub fn start_window_drag(hwnd: isize) {
    #[cfg(target_os = "windows")]
    unsafe {
        use windows::Win32::{
            Foundation::{LPARAM, WPARAM},
            UI::{
                Input::KeyboardAndMouse::ReleaseCapture,
                WindowsAndMessaging::{HTCAPTION, PostMessageW, SC_MOVE, WM_SYSCOMMAND},
            },
        };
        if hwnd == 0 || !is_left_mouse_down() {
            return;
        }
        let h = HWND(hwnd as *mut core::ffi::c_void);
        let _ = ReleaseCapture();
        let _ = PostMessageW(
            Some(h),
            WM_SYSCOMMAND,
            WPARAM((SC_MOVE as usize) | (HTCAPTION as usize)),
            LPARAM(0),
        );
    }
    #[cfg(not(target_os = "windows"))]
    let _ = hwnd;
}
