//! Win32 native window helpers (always-on-top, overlay styling, click-through, visibility, global hotkey).

use std::sync::{
    Arc,
    atomic::{AtomicU32, AtomicU64, Ordering},
};

#[cfg(target_os = "windows")]
use raw_window_handle::{HasWindowHandle, RawWindowHandle};

#[cfg(target_os = "windows")]
use windows::Win32::{
    Foundation::{HWND, POINT, RECT},
    Graphics::{
        Dwm::{
            DWMWA_BORDER_COLOR, DWMWA_COLOR_NONE, DWMWA_WINDOW_CORNER_PREFERENCE,
            DWMWCP_DONOTROUND, DWMWCP_ROUND, DwmSetWindowAttribute,
        },
        Gdi::ScreenToClient,
    },
    System::Threading::GetCurrentThreadId,
    UI::{
        Input::KeyboardAndMouse::{
            GetAsyncKeyState, HOT_KEY_MODIFIERS, MOD_CONTROL, MOD_NOREPEAT,
            RegisterHotKey, UnregisterHotKey, VK_LBUTTON, VK_SHIFT,
        },
        WindowsAndMessaging::{
            GWL_EXSTYLE, GetCursorPos, GetMessageW, GetWindowLongW, GetWindowRect, HWND_NOTOPMOST,
            HWND_TOPMOST, IsIconic, IsWindowVisible, MSG, PostThreadMessageW, SW_HIDE, SW_RESTORE,
            SW_SHOW, SW_SHOWNOACTIVATE, SWP_FRAMECHANGED, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SWP_NOZORDER,
            SetForegroundWindow, SetWindowLongW, SetWindowPos, ShowWindow, WM_HOTKEY, WM_QUIT,
            WS_EX_APPWINDOW, WS_EX_LAYERED, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
        },
    },
};

pub fn hwnd_from_window(window: &gpui_kit::Window) -> Option<isize> {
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
/// and preserves `DWMWCP_ROUND` so Windows 11 native `HostBackdropBrush` rounded blur stays active.
pub fn configure_blurred_popover(hwnd: isize) {
    configure_overlay_impl(hwnd, true, true);
}

/// Like [`configure_blurred_popover`] with configurable Z-order (e.g. Settings sidecar).
pub fn configure_blurred_popover_zorder(hwnd: isize, topmost: bool) {
    configure_overlay_impl(hwnd, topmost, true);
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
pub fn cursor_in_window_logical(window: &gpui_kit::Window) -> Option<(f32, f32)> {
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
            Some((rc.left, rc.top, (rc.right - rc.left).max(1), (rc.bottom - rc.top).max(1)))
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

/// Background Win32 message loop listening for `Ctrl+L` to toggle desktop lyrics lock.
pub struct LockHotkeyListener {
    pub counter: Arc<AtomicU64>,
    thread_id: Arc<AtomicU32>,
    join: Option<std::thread::JoinHandle<()>>,
}

impl LockHotkeyListener {
    pub fn start() -> Self {
        let counter = Arc::new(AtomicU64::new(0));
        let thread_id = Arc::new(AtomicU32::new(0));
        let c = counter.clone();
        let tid = thread_id.clone();
        let join = std::thread::Builder::new()
            .name("desktop-lyrics-hotkey".into())
            .spawn(move || {
                #[cfg(target_os = "windows")]
                unsafe {
                    tid.store(GetCurrentThreadId(), Ordering::SeqCst);
                    const HOTKEY_ID: i32 = 0x4F4C; // "OL"
                    const VK_L: u32 = 0x4C;
                    let mods: HOT_KEY_MODIFIERS = MOD_CONTROL | MOD_NOREPEAT;
                    let registered = RegisterHotKey(None, HOTKEY_ID, mods, VK_L).is_ok();
                    if !registered {
                        log::warn!("[desktop-lyrics] RegisterHotKey Ctrl+L failed (may be in use)");
                        return;
                    }
                    let mut msg = MSG::default();
                    while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                        if msg.message == WM_HOTKEY && msg.wParam.0 as i32 == HOTKEY_ID {
                            c.fetch_add(1, Ordering::SeqCst);
                        }
                    }
                    let _ = UnregisterHotKey(None, HOTKEY_ID);
                }
                #[cfg(not(target_os = "windows"))]
                let _ = (c, tid);
            })
            .ok();
        Self {
            counter,
            thread_id,
            join,
        }
    }
}

impl Drop for LockHotkeyListener {
    fn drop(&mut self) {
        #[cfg(target_os = "windows")]
        unsafe {
            let tid = self.thread_id.load(Ordering::SeqCst);
            if tid != 0 {
                let _ = PostThreadMessageW(tid, WM_QUIT, Default::default(), Default::default());
            }
        }
        if let Some(handle) = self.join.take() {
            let _ = handle.join();
        }
    }
}

const ASPECT_SUBCLASS_ID: usize = 0x4F4C_5953; // "OLYS"

/// Target aspect ratio (`width / height`) and logical width bounds for native `WM_SIZING` lock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AspectResizeLock {
    pub aspect: f32,
    pub min_w_dip: f32,
    pub max_w_dip: f32,
}

#[cfg(target_os = "windows")]
#[derive(Clone, Copy)]
struct AspectLockPx {
    aspect: f32,
    min_w_px: i32,
    max_w_px: i32,
}

#[cfg(target_os = "windows")]
fn aspect_lock_map() -> &'static std::sync::Mutex<std::collections::HashMap<isize, AspectLockPx>> {
    static MAP: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<isize, AspectLockPx>>,
    > = std::sync::OnceLock::new();
    MAP.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

#[cfg(target_os = "windows")]
unsafe extern "system" fn aspect_sizing_proc(
    hwnd: HWND,
    msg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
    id_subclass: usize,
    _ref_data: usize,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::Foundation::LRESULT;
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{
        WM_NCDESTROY, WM_SIZING, WMSZ_BOTTOM, WMSZ_BOTTOMLEFT, WMSZ_BOTTOMRIGHT, WMSZ_LEFT,
        WMSZ_RIGHT, WMSZ_TOP, WMSZ_TOPLEFT, WMSZ_TOPRIGHT,
    };

    if msg == WM_NCDESTROY {
        if let Ok(mut map) = aspect_lock_map().lock() {
            map.remove(&(hwnd.0 as isize));
        }
        unsafe {
            let _ = RemoveWindowSubclass(hwnd, Some(aspect_sizing_proc), id_subclass);
            return DefSubclassProc(hwnd, msg, wparam, lparam);
        }
    }
    if msg == WM_SIZING && lparam.0 != 0 {
        let lock = aspect_lock_map()
            .lock()
            .ok()
            .and_then(|m| m.get(&(hwnd.0 as isize)).copied());
        if let Some(lock) = lock {
            let aspect = lock.aspect.clamp(0.25, 4.0);
            let min_w = lock.min_w_px.max(120) as f32;
            let mut max_w = (lock.max_w_px.max(lock.min_w_px)) as f32;
            unsafe {
                let mon = MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST);
                let mut mi = MONITORINFO {
                    cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                    ..Default::default()
                };
                if GetMonitorInfoW(mon, &mut mi).as_bool() {
                    let work_w = (mi.rcWork.right - mi.rcWork.left).max(200) as f32;
                    let work_h = (mi.rcWork.bottom - mi.rcWork.top).max(200) as f32;
                    let screen_cap = (work_w * 0.92).min(work_h * 0.92 * aspect);
                    max_w = max_w.min(screen_cap).max(min_w);
                }
                let rect = &mut *(lparam.0 as *mut RECT);
                let w = (rect.right - rect.left) as f32;
                let h = (rect.bottom - rect.top) as f32;
                let clamp_wh = |raw_w: f32| -> (i32, i32) {
                    let nw = raw_w.clamp(min_w, max_w).round() as i32;
                    let nh = (nw as f32 / aspect).round().max(120.0) as i32;
                    (nw, nh)
                };
                let edge = wparam.0 as u32;
                match edge {
                    WMSZ_LEFT => {
                        let (nw, nh) = clamp_wh(w);
                        rect.left = rect.right - nw;
                        rect.bottom = rect.top + nh;
                    }
                    WMSZ_RIGHT => {
                        let (nw, nh) = clamp_wh(w);
                        rect.right = rect.left + nw;
                        rect.bottom = rect.top + nh;
                    }
                    WMSZ_TOP => {
                        let (nw, nh) = clamp_wh(h * aspect);
                        rect.top = rect.bottom - nh;
                        rect.right = rect.left + nw;
                    }
                    WMSZ_BOTTOM => {
                        let (nw, nh) = clamp_wh(h * aspect);
                        rect.bottom = rect.top + nh;
                        rect.right = rect.left + nw;
                    }
                    WMSZ_TOPLEFT | WMSZ_TOPRIGHT | WMSZ_BOTTOMLEFT | WMSZ_BOTTOMRIGHT => {
                        // Project corner drag onto the aspect diagonal so resizing never oscillates.
                        let (nw, nh) = clamp_wh((w + h * aspect) * 0.5);
                        match edge {
                            WMSZ_TOPLEFT => {
                                rect.left = rect.right - nw;
                                rect.top = rect.bottom - nh;
                            }
                            WMSZ_TOPRIGHT => {
                                rect.right = rect.left + nw;
                                rect.top = rect.bottom - nh;
                            }
                            WMSZ_BOTTOMLEFT => {
                                rect.left = rect.right - nw;
                                rect.bottom = rect.top + nh;
                            }
                            _ => {
                                rect.right = rect.left + nw;
                                rect.bottom = rect.top + nh;
                            }
                        }
                    }
                    _ => {}
                }
                return LRESULT(1);
            }
        }
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

/// Enables or disables native Win32 `WM_SIZING` aspect-ratio resizing with logical min/max
/// width bounds scaled by `scale` (and clamped dynamically to the monitor work area).
pub fn set_aspect_resize_lock(hwnd: isize, lock: Option<AspectResizeLock>, scale: f32) {
    #[cfg(target_os = "windows")]
    unsafe {
        use windows::Win32::UI::Shell::{RemoveWindowSubclass, SetWindowSubclass};
        if hwnd == 0 {
            return;
        }
        let h = HWND(hwnd as *mut core::ffi::c_void);
        if let Some(cfg) = lock {
            let sf = scale.max(1.0);
            let min_w_px = (cfg.min_w_dip * sf).round().max(120.0) as i32;
            let max_w_px = (cfg.max_w_dip * sf).round().max(min_w_px as f32) as i32;
            if let Ok(mut map) = aspect_lock_map().lock() {
                map.insert(
                    hwnd,
                    AspectLockPx {
                        aspect: cfg.aspect,
                        min_w_px,
                        max_w_px,
                    },
                );
            }
            let _ = SetWindowSubclass(h, Some(aspect_sizing_proc), ASPECT_SUBCLASS_ID, 0);
        } else {
            if let Ok(mut map) = aspect_lock_map().lock() {
                map.remove(&hwnd);
            }
            let _ = RemoveWindowSubclass(h, Some(aspect_sizing_proc), ASPECT_SUBCLASS_ID);
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = (hwnd, lock, scale);
}

/// Returns `true` when Windows Apps theme is set to Light (`AppsUseLightTheme == 1`).
/// Falls back to `false` (dark) if the registry key cannot be read.
pub fn system_uses_light_theme() -> bool {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::System::Registry::{RegGetValueW, HKEY_CURRENT_USER, RRF_RT_REG_DWORD};
        use windows::core::w;
        let mut data: u32 = 0;
        let mut size = std::mem::size_of::<u32>() as u32;
        let rc = unsafe {
            RegGetValueW(
                HKEY_CURRENT_USER,
                w!(r"Software\Microsoft\Windows\CurrentVersion\Themes\Personalize"),
                w!("AppsUseLightTheme"),
                RRF_RT_REG_DWORD,
                None,
                Some((&mut data as *mut u32).cast()),
                Some(&mut size),
            )
        };
        rc.is_ok() && data != 0
    }
    #[cfg(not(target_os = "windows"))]
    {
        false
    }
}

/// Live geometry and visibility snapshot of the primary Windows taskbar (`Shell_TrayWnd`).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TaskbarMetrics {
    /// Physical bounding rectangle `(x, y, width, height)` in screen pixels.
    pub rect_phys: (i32, i32, i32, i32),
    /// Whether the taskbar is currently visible (not auto-hidden off-screen and not occluded
    /// by a fullscreen window on the same monitor).
    pub visible: bool,
    /// Continuous visibility ratio in `0.0..=1.0` tracking the taskbar's on-screen slide progress.
    pub visible_ratio: f32,
    /// `true` when Windows 11 taskbar icons are centered (`TaskbarAl == 1`);
    /// `false` when left-aligned (so the middle area of the taskbar is open).
    pub centered_icons: bool,
}

/// Queries the primary Windows taskbar geometry, visibility, and icon alignment.
pub fn query_taskbar_metrics(self_hwnd: isize) -> Option<TaskbarMetrics> {
    #[cfg(target_os = "windows")]
    unsafe {
        use windows::Win32::Foundation::{HWND, RECT};
        use windows::Win32::Graphics::Gdi::{
            GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
        };
        use windows::Win32::System::Registry::{
            HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, RRF_RT_REG_DWORD, RRF_RT_REG_SZ, RegGetValueW,
        };
        use windows::Win32::UI::Shell::{ABM_GETSTATE, ABS_AUTOHIDE, APPBARDATA, SHAppBarMessage};
        use windows::Win32::UI::WindowsAndMessaging::{
            FindWindowW, GetClassNameW, GetForegroundWindow, GetWindowRect, IsWindowVisible,
        };
        use windows::core::{PCWSTR, w};

        let tray = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()).ok()?;
        if tray.0.is_null() {
            return None;
        }
        let mut tr = RECT::default();
        GetWindowRect(tray, &mut tr).ok()?;
        let tw = (tr.right - tr.left).max(0);
        let th = (tr.bottom - tr.top).max(0);
        if tw <= 0 || th <= 0 {
            return None;
        }

        let mon = MonitorFromWindow(tray, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        let has_mon = GetMonitorInfoW(mon, &mut mi).as_bool();

        let mut visible = IsWindowVisible(tray).as_bool();
        let mut visible_ratio = if visible { 1.0_f32 } else { 0.0_f32 };
        if visible {
            let mut abd = APPBARDATA {
                cbSize: std::mem::size_of::<APPBARDATA>() as u32,
                hWnd: tray,
                ..Default::default()
            };
            let state = SHAppBarMessage(ABM_GETSTATE, &mut abd);
            if (state as u32 & ABS_AUTOHIDE) != 0 && has_mon {
                // Auto-hidden taskbar slides outside the monitor work rect leaving only a 1-2px strip.
                let mr = mi.rcMonitor;
                let vis_w = (tr.right.min(mr.right) - tr.left.max(mr.left)).max(0);
                let vis_h = (tr.bottom.min(mr.bottom) - tr.top.max(mr.top)).max(0);
                let ratio = if tw >= th {
                    (vis_h as f32 / th as f32).clamp(0.0, 1.0)
                } else {
                    (vis_w as f32 / tw as f32).clamp(0.0, 1.0)
                };
                if vis_h <= 6 || vis_w <= 6 {
                    visible = false;
                    visible_ratio = 0.0;
                } else {
                    visible_ratio = ratio;
                }
            }
        }

        // Hide when a fullscreen window (games, fullscreen video, etc.) covers the taskbar's monitor.
        if visible && has_mon {
            let fg = GetForegroundWindow();
            let self_h = HWND(self_hwnd as *mut core::ffi::c_void);
            if !fg.0.is_null() && fg != tray && fg != self_h && IsWindowVisible(fg).as_bool() {
                let mut cls = [0u16; 64];
                let len = GetClassNameW(fg, &mut cls) as usize;
                let cls_name = String::from_utf16_lossy(&cls[..len]);
                let is_desktop = matches!(
                    cls_name.as_str(),
                    "Progman" | "WorkerW" | "Shell_TrayWnd" | "Shell_SecondaryTrayWnd"
                );
                if !is_desktop {
                    let mut fr = RECT::default();
                    if GetWindowRect(fg, &mut fr).is_ok() {
                        let mr = mi.rcMonitor;
                        if fr.left <= mr.left + 2
                            && fr.top <= mr.top + 2
                            && fr.right >= mr.right - 2
                            && fr.bottom >= mr.bottom - 2
                        {
                            visible = false;
                            visible_ratio = 0.0;
                        }
                    }
                }
            }
        }

        // Detect Windows 11 centered vs left-aligned taskbar icons (`TaskbarAl`).
        let mut al_data: u32 = 0;
        let mut al_size = std::mem::size_of::<u32>() as u32;
        let centered_icons = if RegGetValueW(
            HKEY_CURRENT_USER,
            w!(r"Software\Microsoft\Windows\CurrentVersion\Explorer\Advanced"),
            w!("TaskbarAl"),
            RRF_RT_REG_DWORD,
            None,
            Some((&mut al_data as *mut u32).cast()),
            Some(&mut al_size),
        )
        .is_ok()
        {
            al_data != 0
        } else {
            // Default on Win11 (build >= 22000) is centered; Win10 is left-aligned.
            let mut build_buf = [0u16; 32];
            let mut build_bytes = (build_buf.len() * 2) as u32;
            if RegGetValueW(
                HKEY_LOCAL_MACHINE,
                w!(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion"),
                w!("CurrentBuildNumber"),
                RRF_RT_REG_SZ,
                None,
                Some(build_buf.as_mut_ptr().cast()),
                Some(&mut build_bytes),
            )
            .is_ok()
            {
                let nul = build_buf.iter().position(|&c| c == 0).unwrap_or(build_buf.len());
                let s = String::from_utf16_lossy(&build_buf[..nul]);
                s.trim().parse::<u32>().unwrap_or(0) >= 22000
            } else {
                false
            }
        };

        Some(TaskbarMetrics {
            rect_phys: (tr.left, tr.top, tw, th),
            visible,
            visible_ratio,
            centered_icons,
        })
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = self_hwnd;
        None
    }
}

/// Returns `true` when `Shell_TrayWnd` sits above `hwnd` in the Win32 Z-order
/// (for example right after the user single-clicks the taskbar).
pub fn is_taskbar_above(hwnd: isize) -> bool {
    #[cfg(target_os = "windows")]
    unsafe {
        if hwnd == 0 {
            return false;
        }
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, GW_HWNDPREV, GetWindow};
        use windows::core::{PCWSTR, w};
        let Ok(tray) = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null()) else {
            return false;
        };
        if tray.0.is_null() {
            return false;
        }
        let mut cur = HWND(hwnd as *mut core::ffi::c_void);
        for _ in 0..64 {
            let Ok(prev) = GetWindow(cur, GW_HWNDPREV) else {
                break;
            };
            if prev.0.is_null() {
                break;
            }
            if prev == tray {
                return true;
            }
            cur = prev;
        }
        false
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = hwnd;
        false
    }
}

/// Keeps taskbar lyrics immediately above `Shell_TrayWnd` without activating or
/// covering system popups (Start menu, notifications, context menus) above it.
pub fn raise_above_taskbar(hwnd: isize) {
    #[cfg(target_os = "windows")]
    unsafe {
        if hwnd == 0 {
            return;
        }
        use windows::Win32::Foundation::HWND;
        use windows::Win32::UI::WindowsAndMessaging::{
            FindWindowW, GW_HWNDPREV, GetWindow, HWND_TOPMOST, SWP_NOACTIVATE, SWP_NOMOVE,
            SWP_NOOWNERZORDER, SWP_NOSIZE, SetWindowPos,
        };
        use windows::core::{PCWSTR, w};
        let self_h = HWND(hwnd as *mut core::ffi::c_void);
        let insert_after = FindWindowW(w!("Shell_TrayWnd"), PCWSTR::null())
            .ok()
            .filter(|t| !t.0.is_null())
            .and_then(|tray| GetWindow(tray, GW_HWNDPREV).ok())
            .filter(|prev| !prev.0.is_null() && *prev != self_h)
            .unwrap_or(HWND_TOPMOST);
        let _ = SetWindowPos(
            self_h,
            Some(insert_after),
            0,
            0,
            0,
            0,
            SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER,
        );
    }
    #[cfg(not(target_os = "windows"))]
    let _ = hwnd;
}

/// Windows HDR capability & SDR content brightness snapshot for the monitor hosting a window.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct MonitorHdrInfo {
    /// `true` when Windows HDR (Advanced Color / ST.2084 PQ) is actively enabled on this monitor.
    pub hdr_active: bool,
    /// User-configured Windows "SDR content brightness" in nits (80..600, default 200.0 when HDR is on).
    pub sdr_white_nits: f32,
    /// Reported monitor peak luminance in nits (0.0 if unknown).
    pub max_luminance_nits: f32,
}

impl Default for MonitorHdrInfo {
    fn default() -> Self {
        Self {
            hdr_active: false,
            sdr_white_nits: 80.0,
            max_luminance_nits: 0.0,
        }
    }
}

/// Returns the Windows DPI scale factor (`dpi / 96.0`) of the monitor hosting
/// the physical screen point `(phys_x, phys_y)`.
pub fn monitor_scale_at_point(phys_x: i32, phys_y: i32) -> Option<f32> {
    #[cfg(target_os = "windows")]
    unsafe {
        use windows::Win32::Foundation::POINT;
        use windows::Win32::Graphics::Gdi::{HMONITOR, MONITOR_DEFAULTTONEAREST, MonitorFromPoint};
        #[link(name = "shcore")]
        unsafe extern "system" {
            fn GetDpiForMonitor(
                hmonitor: HMONITOR,
                dpi_type: i32,
                dpi_x: *mut u32,
                dpi_y: *mut u32,
            ) -> i32;
        }
        let hmon = MonitorFromPoint(POINT { x: phys_x, y: phys_y }, MONITOR_DEFAULTTONEAREST);
        if hmon.0.is_null() {
            return None;
        }
        let (mut dx, mut dy) = (0u32, 0u32);
        if GetDpiForMonitor(hmon, 0 /* MDT_EFFECTIVE_DPI */, &mut dx, &mut dy) == 0 && dx > 0 {
            return Some((dx as f32 / 96.0).max(0.5));
        }
        None
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (phys_x, phys_y);
        None
    }
}

/// Queries whether the monitor currently hosting `hwnd` has Windows HDR enabled,
/// along with its Windows SDR content white level (`DISPLAYCONFIG_SDR_WHITE_LEVEL`).
pub fn query_monitor_hdr_state(hwnd: isize) -> MonitorHdrInfo {
    #[cfg(target_os = "windows")]
    unsafe {
        use windows::Win32::Devices::Display::{
            DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL, DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
            DISPLAYCONFIG_DEVICE_INFO_HEADER, DISPLAYCONFIG_MODE_INFO, DISPLAYCONFIG_PATH_INFO,
            DISPLAYCONFIG_SDR_WHITE_LEVEL, DISPLAYCONFIG_SOURCE_DEVICE_NAME,
            DisplayConfigGetDeviceInfo, GetDisplayConfigBufferSizes, QDC_ONLY_ACTIVE_PATHS,
            QueryDisplayConfig,
        };
        use windows::Win32::Foundation::HWND;
        use windows::Win32::Graphics::Dxgi::Common::DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020;
        use windows::Win32::Graphics::Dxgi::{CreateDXGIFactory1, IDXGIFactory1, IDXGIOutput6};
        use windows::Win32::Graphics::Gdi::{
            GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFOEXW, MonitorFromWindow,
        };
        use windows::core::Interface;

        let mut info = MonitorHdrInfo::default();
        if hwnd == 0 {
            return info;
        }
        let hmon = MonitorFromWindow(
            HWND(hwnd as *mut core::ffi::c_void),
            MONITOR_DEFAULTTONEAREST,
        );
        if hmon.0.is_null() {
            return info;
        }

        // 1. Check DXGIOutput6 color space for the target HMONITOR.
        if let Ok(factory) = CreateDXGIFactory1::<IDXGIFactory1>() {
            let mut ai = 0u32;
            'adapters: while let Ok(adapter) = factory.EnumAdapters1(ai) {
                ai += 1;
                let mut oi = 0u32;
                while let Ok(output) = adapter.EnumOutputs(oi) {
                    oi += 1;
                    if let Ok(out6) = output.cast::<IDXGIOutput6>() {
                        if let Ok(desc) = out6.GetDesc1() {
                            if desc.Monitor == hmon {
                                info.hdr_active =
                                    desc.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020;
                                info.max_luminance_nits = desc.MaxLuminance;
                                break 'adapters;
                            }
                        }
                    }
                }
            }
        }
        if !info.hdr_active {
            return info;
        }

        // 2. Query Windows "SDR content brightness" slider (nits) for this monitor's GDI device name.
        info.sdr_white_nits = 200.0;
        let mut mi = MONITORINFOEXW::default();
        mi.monitorInfo.cbSize = std::mem::size_of::<MONITORINFOEXW>() as u32;
        if !GetMonitorInfoW(hmon, &mut mi.monitorInfo).as_bool() {
            return info;
        }
        let mut path_count = 0u32;
        let mut mode_count = 0u32;
        if GetDisplayConfigBufferSizes(QDC_ONLY_ACTIVE_PATHS, &mut path_count, &mut mode_count).is_err()
            || path_count == 0
        {
            return info;
        }
        let mut paths = vec![DISPLAYCONFIG_PATH_INFO::default(); path_count as usize];
        let mut modes = vec![DISPLAYCONFIG_MODE_INFO::default(); mode_count as usize];
        if QueryDisplayConfig(
            QDC_ONLY_ACTIVE_PATHS,
            &mut path_count,
            paths.as_mut_ptr(),
            &mut mode_count,
            modes.as_mut_ptr(),
            None,
        )
        .is_err()
        {
            return info;
        }
        for path in &paths[..path_count as usize] {
            let mut src_name = DISPLAYCONFIG_SOURCE_DEVICE_NAME {
                header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                    r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SOURCE_NAME,
                    size: std::mem::size_of::<DISPLAYCONFIG_SOURCE_DEVICE_NAME>() as u32,
                    adapterId: path.sourceInfo.adapterId,
                    id: path.sourceInfo.id,
                },
                ..Default::default()
            };
            if DisplayConfigGetDeviceInfo(&mut src_name.header) != 0 {
                continue;
            }
            if src_name.viewGdiDeviceName == mi.szDevice {
                let mut white = DISPLAYCONFIG_SDR_WHITE_LEVEL {
                    header: DISPLAYCONFIG_DEVICE_INFO_HEADER {
                        r#type: DISPLAYCONFIG_DEVICE_INFO_GET_SDR_WHITE_LEVEL,
                        size: std::mem::size_of::<DISPLAYCONFIG_SDR_WHITE_LEVEL>() as u32,
                        adapterId: path.targetInfo.adapterId,
                        id: path.targetInfo.id,
                    },
                    SDRWhiteLevel: 0,
                };
                if DisplayConfigGetDeviceInfo(&mut white.header) == 0 && white.SDRWhiteLevel > 0 {
                    // Windows reports SDRWhiteLevel in units of 1/1000 of 80 nits (1000 == 80 nits).
                    info.sdr_white_nits =
                        ((white.SDRWhiteLevel as f32) * 80.0 / 1000.0).clamp(80.0, 600.0);
                }
                break;
            }
        }
        info
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = hwnd;
        MonitorHdrInfo::default()
    }
}
