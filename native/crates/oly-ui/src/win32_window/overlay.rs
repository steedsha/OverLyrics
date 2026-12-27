//! Overlay window styling, DWM corner/border attributes, capture exclusion, click-through,
//! and process EcoQoS opt-out.

#[cfg(target_os = "windows")]
use windows::Win32::{
    Foundation::HWND,
    Graphics::Dwm::{
        DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DWMWA_WINDOW_CORNER_PREFERENCE,
        DWMWCP_DONOTROUND, DWMWCP_ROUND, DwmSetWindowAttribute,
    },
    UI::WindowsAndMessaging::{
        GWL_EXSTYLE, GetWindowLongW, HWND_NOTOPMOST, HWND_TOPMOST, SWP_FRAMECHANGED,
        SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER, SetWindowLongW, SetWindowPos,
        WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
    },
};

/// Disables Windows 11 DWM default 8px rounded corners and border stroke so custom-rounded transparent windows have crisp corners.
pub fn disable_dwm_corners_and_border(hwnd: isize) {
    #[cfg(target_os = "windows")]
    unsafe {
        if hwnd == 0 {
            return;
        }
        let h = HWND(hwnd as *mut core::ffi::c_void);
        let corner = DWMWCP_DONOTROUND;
        let _ = DwmSetWindowAttribute(
            h,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&corner as *const _) as *const core::ffi::c_void,
            std::mem::size_of_val(&corner) as u32,
        );
        let border = DWMWA_COLOR_NONE;
        let _ = DwmSetWindowAttribute(
            h,
            DWMWA_BORDER_COLOR,
            (&border as *const _) as *const core::ffi::c_void,
            std::mem::size_of_val(&border) as u32,
        );
        let _ = SetWindowPos(
            h,
            None,
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER | SWP_FRAMECHANGED,
        );
    }
    #[cfg(not(target_os = "windows"))]
    let _ = hwnd;
}

/// Configures a GPUI transparent window as a borderless, taskbar-hidden, topmost desktop lyrics overlay.
pub fn configure_desktop_overlay(hwnd: isize) {
    configure_desktop_overlay_zorder(hwnd, true);
}

/// Opts this process out of Windows 11 background EcoQoS and timer-resolution coalescing
/// so borderless transparent overlays (desktop lyrics, wallpaper bar) keep native VSync
/// smoothness even when the main window is hidden and the cursor is outside the overlay.
pub fn disable_background_power_throttling() {
    #[cfg(target_os = "windows")]
    {
        use std::sync::Once;
        static ONCE: Once = Once::new();
        ONCE.call_once(|| unsafe {
            use windows::Win32::System::Threading::{
                GetCurrentProcess, PROCESS_POWER_THROTTLING_CURRENT_VERSION,
                PROCESS_POWER_THROTTLING_EXECUTION_SPEED,
                PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
                PROCESS_POWER_THROTTLING_STATE, ProcessPowerThrottling, SetProcessInformation,
            };
            let state = PROCESS_POWER_THROTTLING_STATE {
                Version: PROCESS_POWER_THROTTLING_CURRENT_VERSION,
                ControlMask: PROCESS_POWER_THROTTLING_EXECUTION_SPEED
                    | PROCESS_POWER_THROTTLING_IGNORE_TIMER_RESOLUTION,
                StateMask: 0,
            };
            let _ = SetProcessInformation(
                GetCurrentProcess(),
                ProcessPowerThrottling,
                (&state as *const PROCESS_POWER_THROTTLING_STATE).cast(),
                std::mem::size_of::<PROCESS_POWER_THROTTLING_STATE>() as u32,
            );
        });
    }
}

/// Configures a GPUI transparent window as a borderless, taskbar-hidden overlay with configurable Z-order.
pub fn configure_desktop_overlay_zorder(hwnd: isize, topmost: bool) {
    configure_overlay_impl(hwnd, topmost, false);
}

/// Configures a GPUI `WindowBackgroundAppearance::Blurred` floating popover or sidecar window:
/// hides it from the taskbar (`WS_EX_TOOLWINDOW`), suppresses the default DWM border stroke,
/// and disables Win11's fixed 8px corner mask so `HostBackdropBrush`'s custom rounded clip matches.
pub fn configure_blurred_popover(hwnd: isize) {
    configure_overlay_impl(hwnd, true, false);
}

/// Like [`configure_blurred_popover`] with configurable Z-order (e.g. Settings sidecar).
pub fn configure_blurred_popover_zorder(hwnd: isize, topmost: bool) {
    configure_overlay_impl(hwnd, topmost, false);
}

/// Excludes or re-includes a top-level window from desktop capture (DDA / WGC / screenshots).
/// Used when experimental DDA desktop refraction is active so the window does not refract itself.
pub fn set_exclude_from_capture(hwnd: isize, exclude: bool) {
    #[cfg(target_os = "windows")]
    unsafe {
        if hwnd == 0 {
            return;
        }
        use windows::Win32::UI::WindowsAndMessaging::{
            SetWindowDisplayAffinity, WDA_EXCLUDEFROMCAPTURE, WDA_NONE,
        };
        let affinity = if exclude {
            WDA_EXCLUDEFROMCAPTURE
        } else {
            WDA_NONE
        };
        let _ = SetWindowDisplayAffinity(HWND(hwnd as *mut core::ffi::c_void), affinity);
    }
    #[cfg(not(target_os = "windows"))]
    let _ = (hwnd, exclude);
}

fn configure_overlay_impl(hwnd: isize, topmost: bool, round_corners: bool) {
    disable_background_power_throttling();
    #[cfg(target_os = "windows")]
    unsafe {
        if hwnd == 0 {
            return;
        }
        let h = HWND(hwnd as *mut core::ffi::c_void);
        let ex = GetWindowLongW(h, GWL_EXSTYLE);
        let next = (ex | WS_EX_TOOLWINDOW.0 as i32) & !(WS_EX_APPWINDOW.0 as i32);
        let _ = SetWindowLongW(h, GWL_EXSTYLE, next);

        let corner = if round_corners {
            DWMWCP_ROUND
        } else {
            DWMWCP_DONOTROUND
        };
        let _ = DwmSetWindowAttribute(
            h,
            DWMWA_WINDOW_CORNER_PREFERENCE,
            (&corner as *const _) as *const core::ffi::c_void,
            std::mem::size_of_val(&corner) as u32,
        );
        let border = DWMWA_COLOR_NONE;
        let _ = DwmSetWindowAttribute(
            h,
            DWMWA_BORDER_COLOR,
            (&border as *const _) as *const core::ffi::c_void,
            std::mem::size_of_val(&border) as u32,
        );

        let insert_after = if topmost { HWND_TOPMOST } else { HWND_NOTOPMOST };
        let _ = SetWindowPos(
            h,
            Some(insert_after),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_FRAMECHANGED,
        );
    }
    #[cfg(not(target_os = "windows"))]
    let _ = (hwnd, topmost, round_corners);
}

/// Enables or disables Win32 cross-process mouse click-through (`WS_EX_LAYERED | WS_EX_TRANSPARENT`).
pub fn set_click_through(hwnd: isize, click_through: bool) {
    #[cfg(target_os = "windows")]
    unsafe {
        if hwnd == 0 {
            return;
        }
        let h = HWND(hwnd as *mut core::ffi::c_void);
        let ex = GetWindowLongW(h, GWL_EXSTYLE);
        let flags = (WS_EX_LAYERED.0 | WS_EX_TRANSPARENT.0) as i32;
        let next = if click_through {
            ex | flags
        } else {
            ex & !flags
        };
        if next != ex {
            let _ = SetWindowLongW(h, GWL_EXSTYLE, next);
            let _ = SetWindowPos(
                h,
                None,
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOZORDER | SWP_FRAMECHANGED,
            );
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = (hwnd, click_through);
}
