//! Win32 `WorkerW` desktop attachment, `TaskbarCreated` auto-reattach, and
//! occlusion / lockscreen detection for temporary immersive wallpaper mode.
//!
//! Never modifies any Windows wallpaper registry key or `SPI_SETDESKWALLPAPER`.

#![allow(unsafe_code)]

use std::sync::Arc;

use super::SharedWallpaperBridge;

#[cfg(target_os = "windows")]
unsafe fn locate_existing_workerw(
    progman: windows::Win32::Foundation::HWND,
) -> (
    Option<(windows::Win32::Foundation::HWND, Option<windows::Win32::Foundation::HWND>)>,
    windows::Win32::Foundation::HWND,
) {
    use windows::Win32::Foundation::{HWND, LPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, FindWindowExW, SWP_NOACTIVATE, SWP_NOMOVE, SWP_NOSIZE, SetWindowPos,
    };
    use windows::core::{BOOL, w};

    // 1. Classic Win10 / Win11 23H2: EnumWindows to find top-level window hosting SHELLDLL_DefView,
    //    then take the next top-level WorkerW sibling.
    struct EnumState {
        workerw: HWND,
        defview: HWND,
    }
    unsafe extern "system" fn enum_proc(top: HWND, lparam: LPARAM) -> BOOL {
        let state = unsafe { &mut *(lparam.0 as *mut EnumState) };
        let def = unsafe { FindWindowExW(Some(top), None, w!("SHELLDLL_DefView"), None) };
        if let Ok(d) = def {
            if !d.0.is_null() {
                state.defview = d;
                if let Ok(w) = unsafe { FindWindowExW(None, Some(top), w!("WorkerW"), None) } {
                    if !w.0.is_null() {
                        state.workerw = w;
                    }
                }
                return BOOL(0);
            }
        }
        BOOL(1)
    }

    let mut st = EnumState {
        workerw: HWND(std::ptr::null_mut()),
        defview: HWND(std::ptr::null_mut()),
    };
    let _ = unsafe { EnumWindows(Some(enum_proc), LPARAM(&mut st as *mut EnumState as isize)) };
    if !st.workerw.0.is_null() {
        return (Some((st.workerw, None)), st.defview);
    }

    // 2. Win11 24H2+: SHELLDLL_DefView is directly under Progman, and WorkerW is a child of Progman.
    if let Ok(child_w) = unsafe { FindWindowExW(Some(progman), None, w!("WorkerW"), None) } {
        if !child_w.0.is_null() {
            if !st.defview.0.is_null() {
                let _ = unsafe {
                    SetWindowPos(
                        child_w,
                        Some(st.defview),
                        0,
                        0,
                        0,
                        0,
                        SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE,
                    )
                };
            }
            return (Some((child_w, None)), st.defview);
        }
    }
    (None, st.defview)
}

/// Finds the desktop `WorkerW` host window below desktop icons, supporting both:
/// - Windows 10 / Windows 11 23H2 (sibling `WorkerW` after `SHELLDLL_DefView`'s parent)
/// - Windows 11 24H2+ (child `WorkerW` inside `Progman` beneath `SHELLDLL_DefView`)
///
/// Checks existing `WorkerW` layers first and only sends `0x052C` to `Progman` when
/// `spawn_if_missing` is true and no `WorkerW` exists yet, avoiding unnecessary UI-thread
/// stalls on shells with taskbar/desktop hooks.
#[cfg(target_os = "windows")]
unsafe fn find_workerw(
    spawn_if_missing: bool,
) -> Option<(windows::Win32::Foundation::HWND, Option<windows::Win32::Foundation::HWND>)> {
    use windows::Win32::Foundation::{LPARAM, WPARAM};
    use windows::Win32::UI::WindowsAndMessaging::{
        FindWindowW, SMTO_ABORTIFHUNG, SendMessageTimeoutW,
    };
    use windows::core::w;

    let progman = unsafe { FindWindowW(w!("Progman"), None).ok()? };
    if progman.0.is_null() {
        return None;
    }

    let (found, mut defview) = unsafe { locate_existing_workerw(progman) };
    if found.is_some() {
        return found;
    }

    if spawn_if_missing {
        // Ask Explorer to spawn/ensure the desktop WorkerW layer behind SHELLDLL_DefView.
        let mut _res: usize = 0;
        let _ = unsafe {
            SendMessageTimeoutW(
                progman,
                0x052C,
                WPARAM(0x0D),
                LPARAM(0x01),
                SMTO_ABORTIFHUNG,
                300,
                Some(&mut _res),
            )
        };
        let _ = unsafe {
            SendMessageTimeoutW(
                progman,
                0x052C,
                WPARAM(0),
                LPARAM(0),
                SMTO_ABORTIFHUNG,
                300,
                Some(&mut _res),
            )
        };
        let (found_after, dv) = unsafe { locate_existing_workerw(progman) };
        if found_after.is_some() {
            return found_after;
        }
        if !dv.0.is_null() {
            defview = dv;
        }
    }

    if !defview.0.is_null() {
        return Some((progman, Some(defview)));
    }
    Some((progman, None))
}

/// Strips `WS_VISIBLE` (`0x1000_0000`) so restoring `GWL_STYLE` never implicitly
/// shows a hidden window behind `ShowWindow(SW_SHOW)`'s back.
const fn strip_visible_style(style: i32) -> i32 {
    style & !(0x1000_0000u32 as i32)
}

/// Saved Win32 style and physical screen rect captured before attaching the
/// main window into `WorkerW`, so exiting wallpaper mode restores it cleanly.
#[derive(Clone, Copy, Debug)]
pub struct SavedWindowState {
    pub style: i32,
    pub ex_style: i32,
    pub rect: (i32, i32, i32, i32),
}

/// Captures `hwnd`'s current Win32 style, extended style, and physical screen rect.
pub fn capture_window_state(hwnd: isize) -> Option<SavedWindowState> {
    #[cfg(target_os = "windows")]
    unsafe {
        use windows::Win32::Foundation::{HWND, RECT};
        use windows::Win32::UI::WindowsAndMessaging::{
            GWL_EXSTYLE, GWL_STYLE, GetWindowLongW, GetWindowRect,
        };
        if hwnd == 0 {
            return None;
        }
        let h = HWND(hwnd as *mut core::ffi::c_void);
        let style = strip_visible_style(GetWindowLongW(h, GWL_STYLE));
        let ex_style = GetWindowLongW(h, GWL_EXSTYLE);
        let mut r = RECT::default();
        if GetWindowRect(h, &mut r).is_err() {
            return None;
        }
        Some(SavedWindowState {
            style,
            ex_style,
            rect: (r.left, r.top, (r.right - r.left).max(1), (r.bottom - r.top).max(1)),
        })
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = hwnd;
        None
    }
}

/// Attaches `hwnd` under the desktop `WorkerW` layer at physical screen rect `(x, y, w, h)`.
pub fn attach_to_workerw(hwnd: isize, x_phys: i32, y_phys: i32, w_phys: i32, h_phys: i32) -> bool {
    #[cfg(target_os = "windows")]
    unsafe {
        use windows::Win32::Foundation::{HWND, RECT};
        use windows::Win32::UI::WindowsAndMessaging::{
            GWL_EXSTYLE, GWL_STYLE, GetSystemMetrics, GetWindowLongW, GetWindowRect, HWND_TOP,
            SM_XVIRTUALSCREEN, SM_YVIRTUALSCREEN, SW_SHOWNOACTIVATE, SWP_FRAMECHANGED,
            SWP_NOACTIVATE, SWP_SHOWWINDOW, SetParent, SetWindowLongW, SetWindowPos, ShowWindow,
            WS_CAPTION, WS_CHILD, WS_EX_APPWINDOW, WS_EX_NOACTIVATE, WS_EX_TOOLWINDOW, WS_POPUP,
            WS_THICKFRAME, WS_VISIBLE,
        };

        if hwnd == 0 {
            return false;
        }
        let Some((parent, defview_above)) = find_workerw(true) else {
            log::warn!("[wallpaper] find_workerw returned None");
            return false;
        };
        let h = HWND(hwnd as *mut core::ffi::c_void);

        let style = GetWindowLongW(h, GWL_STYLE);
        let new_style = (style
            & !((WS_POPUP.0 | WS_CAPTION.0 | WS_THICKFRAME.0) as i32))
            | (WS_CHILD.0 | WS_VISIBLE.0) as i32;
        let _ = SetWindowLongW(h, GWL_STYLE, new_style);

        let ex = GetWindowLongW(h, GWL_EXSTYLE);
        let new_ex = (ex | (WS_EX_TOOLWINDOW.0 | WS_EX_NOACTIVATE.0) as i32)
            & !(WS_EX_APPWINDOW.0 as i32);
        let _ = SetWindowLongW(h, GWL_EXSTYLE, new_ex);

        let _ = SetParent(h, Some(parent));

        let mut parent_rect = RECT::default();
        let (origin_x, origin_y) = if GetWindowRect(parent, &mut parent_rect).is_ok() {
            (parent_rect.left, parent_rect.top)
        } else {
            (
                GetSystemMetrics(SM_XVIRTUALSCREEN),
                GetSystemMetrics(SM_YVIRTUALSCREEN),
            )
        };
        let rel_x = x_phys - origin_x;
        let rel_y = y_phys - origin_y;

        // Place at HWND_TOP inside WorkerW so we sit ABOVE Wallpaper Engine's child window
        // while remaining strictly BELOW SHELLDLL_DefView (desktop icons).
        let insert_after = defview_above.unwrap_or(HWND_TOP);
        let _ = SetWindowPos(
            h,
            Some(insert_after),
            rel_x,
            rel_y,
            w_phys.max(1),
            h_phys.max(1),
            SWP_NOACTIVATE | SWP_FRAMECHANGED | SWP_SHOWWINDOW,
        );
        let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
        log::info!(
            "[wallpaper] attached hwnd={hwnd:#x} parent={:#x} rel=({rel_x},{rel_y}) phys=({w_phys}x{h_phys})",
            parent.0 as isize
        );
        true
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (hwnd, x_phys, y_phys, w_phys, h_phys);
        false
    }
}

/// Detaches `hwnd` from `WorkerW`, restores its saved Win32 style/rect if provided,
/// and forces Explorer to repaint the original wallpaper.
pub fn detach_from_workerw_and_refresh(
    hwnd: isize,
    saved: Option<SavedWindowState>,
    show_visible: bool,
) {
    #[cfg(target_os = "windows")]
    unsafe {
        use windows::Win32::Foundation::HWND;
        use windows::Win32::Graphics::Gdi::{
            RDW_ALLCHILDREN, RDW_ERASE, RDW_FRAME, RDW_INVALIDATE, RDW_UPDATENOW, RedrawWindow,
        };
        use windows::Win32::UI::WindowsAndMessaging::{
            FindWindowW, GWL_EXSTYLE, GWL_STYLE, HWND_NOTOPMOST, SW_HIDE, SW_SHOW,
            SWP_FRAMECHANGED, SWP_HIDEWINDOW, SWP_NOACTIVATE, SetParent, SetWindowLongW,
            SetWindowPos, ShowWindow,
        };
        use windows::core::w;

        if hwnd != 0 {
            let h = HWND(hwnd as *mut core::ffi::c_void);
            let _ = ShowWindow(h, SW_HIDE);
            let _ = SetParent(h, None);
            if let Some(st) = saved {
                let _ = SetWindowLongW(h, GWL_STYLE, strip_visible_style(st.style));
                let _ = SetWindowLongW(h, GWL_EXSTYLE, st.ex_style);
                let (x, y, w, h_px) = st.rect;
                let flags = if show_visible {
                    SWP_FRAMECHANGED | SWP_NOACTIVATE
                } else {
                    SWP_FRAMECHANGED | SWP_NOACTIVATE | SWP_HIDEWINDOW
                };
                let _ = SetWindowPos(
                    h,
                    Some(HWND_NOTOPMOST),
                    x,
                    y,
                    w.max(1),
                    h_px.max(1),
                    flags,
                );
            }
            if show_visible {
                let _ = ShowWindow(h, SW_SHOW);
            }
        }
        if let Some((workerw, _)) = find_workerw(false) {
            let _ = RedrawWindow(
                Some(workerw),
                None,
                None,
                RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN | RDW_FRAME | RDW_UPDATENOW,
            );
        }
        if let Ok(progman) = FindWindowW(w!("Progman"), None) {
            if !progman.0.is_null() {
                let _ = RedrawWindow(
                    Some(progman),
                    None,
                    None,
                    RDW_INVALIDATE | RDW_ERASE | RDW_ALLCHILDREN | RDW_UPDATENOW,
                );
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = (hwnd, saved, show_visible);
}

/// Built-in lowercase process basenames for desktop replacement renderers,
/// wallpaper engines, and desktop shell overlays that should never trigger
/// wallpaper occlusion sleep. Note: `explorer.exe` is intentionally excluded
/// here (desktop shell windows are filtered by class name so maximized File
/// Explorer windows still occlude the wallpaper).
const WALLPAPER_MODE_IGNORE_PROCESSES: &[&str] = &[
    "sapphire.exe",
    "wallpaper32.exe",
    "wallpaper64.exe",
    "webwallpaper32.exe",
    "lively.exe",
    "sucrose.exe",
    "sucrose.livewallpaper.exe",
    "rainmeter.exe",
    "seelen-ui.exe",
    "mydockfinder.exe",
    "dock_64.exe",
    "fences.exe",
    "desktophut.exe",
    "translucenttb.exe",
    "live2dviewerex.exe",
];

fn normalize_process_basename(raw: &str) -> String {
    let trimmed = raw.trim();
    let base = trimmed
        .rsplit(|c| c == '\\' || c == '/')
        .next()
        .unwrap_or(trimmed);
    base.to_ascii_lowercase()
}

fn is_ignored_process_name(proc_path_or_name: &str, extra_ignore: &[String]) -> bool {
    let name = normalize_process_basename(proc_path_or_name);
    if name.is_empty() {
        return false;
    }
    if WALLPAPER_MODE_IGNORE_PROCESSES.contains(&name.as_str()) {
        return true;
    }
    let stem = name.strip_suffix(".exe").unwrap_or(&name);
    extra_ignore.iter().any(|entry| {
        let e = normalize_process_basename(entry);
        !e.is_empty() && (e == name || e == stem)
    })
}

/// Pure geometry tracker for single-window and 4×4 interior-grid occlusion over
/// a target monitor rectangle `(tx, ty, tw, th)` in physical screen pixels.
#[derive(Debug, Clone)]
struct OcclusionTracker {
    tx: i32,
    ty: i32,
    tw: i32,
    th: i32,
    covered_mask: u16,
}

impl OcclusionTracker {
    fn new(target_rect_phys: (i32, i32, i32, i32)) -> Option<Self> {
        let (tx, ty, tw, th) = target_rect_phys;
        if tw <= 0 || th <= 0 {
            return None;
        }
        Some(Self {
            tx,
            ty,
            tw,
            th,
            covered_mask: 0,
        })
    }

    fn coverage_ratio(&self, left: i32, top: i32, right: i32, bottom: i32) -> f64 {
        let ix = (right.min(self.tx + self.tw) - left.max(self.tx)).max(0) as i64;
        let iy = (bottom.min(self.ty + self.th) - top.max(self.ty)).max(0) as i64;
        if ix <= 0 || iy <= 0 {
            return 0.0;
        }
        (ix * iy) as f64 / (self.tw as i64 * self.th as i64) as f64
    }

    fn intersects_significantly(&self, left: i32, top: i32, right: i32, bottom: i32) -> bool {
        self.coverage_ratio(left, top, right, bottom) >= 0.01
    }

    fn is_single_window_occluding(
        &self,
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
        zoomed: bool,
    ) -> bool {
        let cov = self.coverage_ratio(left, top, right, bottom);
        (zoomed && cov >= 0.85) || cov >= 0.96
    }

    fn grid_mask_for_rect(&self, left: i32, top: i32, right: i32, bottom: i32) -> u16 {
        // 4×4 sample points in percent of target monitor: 3% margin on top/left/right
        // avoids false positives on large centered non-fullscreen windows, while 91%
        // bottom stays above standard and high-DPI taskbars for snapped multi-window layouts.
        const XS: [i64; 4] = [3, 34, 66, 97];
        const YS: [i64; 4] = [3, 33, 63, 91];
        let mut mask = 0u16;
        for (gy, &yp) in YS.iter().enumerate() {
            let py = self.ty + ((yp * self.th as i64) / 100) as i32;
            if py < top || py >= bottom {
                continue;
            }
            for (gx, &xp) in XS.iter().enumerate() {
                let px = self.tx + ((xp * self.tw as i64) / 100) as i32;
                if px >= left && px < right {
                    mask |= 1u16 << (gy * 4 + gx);
                }
            }
        }
        mask
    }

    fn would_contribute(
        &self,
        left: i32,
        top: i32,
        right: i32,
        bottom: i32,
        zoomed: bool,
    ) -> bool {
        if self.is_single_window_occluding(left, top, right, bottom, zoomed) {
            return true;
        }
        (self.grid_mask_for_rect(left, top, right, bottom) & !self.covered_mask) != 0
    }

    fn record(&mut self, left: i32, top: i32, right: i32, bottom: i32, zoomed: bool) -> bool {
        if self.is_single_window_occluding(left, top, right, bottom, zoomed) {
            self.covered_mask = u16::MAX;
            return true;
        }
        self.covered_mask |= self.grid_mask_for_rect(left, top, right, bottom);
        self.covered_mask == u16::MAX
    }
}

#[cfg(target_os = "windows")]
unsafe fn window_class_name(hwnd: windows::Win32::Foundation::HWND) -> String {
    use windows::Win32::UI::WindowsAndMessaging::GetClassNameW;
    let mut cls_buf = [0u16; 64];
    let n = unsafe { GetClassNameW(hwnd, &mut cls_buf) } as usize;
    String::from_utf16_lossy(&cls_buf[..n])
}

#[cfg(target_os = "windows")]
unsafe fn is_shell_or_wallpaper_class(cls: &str) -> bool {
    matches!(
        cls,
        "Progman"
            | "WorkerW"
            | "Shell_TrayWnd"
            | "Shell_SecondaryTrayWnd"
            | "NotifyIconOverflowWindow"
            | "Windows.UI.Core.CoreWindow"
            | "DummyDWMListenerWindow"
            | "EdgeUiInputTopWndClass"
            | "ApplicationManager_DesktopShellWindow"
    ) || cls.starts_with("wp_")
        || cls.contains("Wallpaper")
}

#[cfg(target_os = "windows")]
unsafe fn has_desktop_ancestor(hwnd: windows::Win32::Foundation::HWND) -> bool {
    use windows::Win32::UI::WindowsAndMessaging::{GA_ROOT, GetAncestor, GetParent};
    let mut cur = hwnd;
    for _ in 0..4 {
        let Ok(parent) = (unsafe { GetParent(cur) }) else {
            break;
        };
        if parent.0.is_null() || parent == cur {
            break;
        }
        let pcls = unsafe { window_class_name(parent) };
        if matches!(pcls.as_str(), "Progman" | "WorkerW") {
            return true;
        }
        cur = parent;
    }
    let root = unsafe { GetAncestor(hwnd, GA_ROOT) };
    if !root.0.is_null() && root != hwnd {
        let rcls = unsafe { window_class_name(root) };
        if matches!(rcls.as_str(), "Progman" | "WorkerW") {
            return true;
        }
    }
    false
}

#[cfg(target_os = "windows")]
unsafe fn query_window_process_name(hwnd: windows::Win32::Foundation::HWND) -> Option<String> {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_FORMAT, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
    use windows::core::PWSTR;

    let mut pid: u32 = 0;
    let _ = unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    if pid == 0 {
        return None;
    }
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let mut buf = [0u16; 260];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_FORMAT(0),
            PWSTR(buf.as_mut_ptr()),
            &mut len,
        )
    }
    .is_ok();
    let _ = unsafe { CloseHandle(handle) };
    if !ok || len == 0 {
        return None;
    }
    Some(String::from_utf16_lossy(&buf[..len as usize]))
}

/// Returns `true` when the desktop is locked / on a secure desktop, OR (when
/// `check_window_occlusion` is `true`) when one or more visible, opaque,
/// non-desktop application windows completely occlude `target_rect_phys`
/// (`(x, y, w, h)` in physical screen coordinates).
pub fn is_desktop_occluded_or_locked(
    target_rect_phys: (i32, i32, i32, i32),
    own_hwnds: &[isize],
    check_window_occlusion: bool,
    extra_ignore_processes: &[String],
) -> bool {
    #[cfg(target_os = "windows")]
    unsafe {
        use windows::Win32::Foundation::{HWND, LPARAM, RECT};
        use windows::Win32::Graphics::Dwm::{
            DWMWA_CLOAKED, DWMWA_EXTENDED_FRAME_BOUNDS, DwmGetWindowAttribute,
        };
        use windows::Win32::System::StationsAndDesktops::{
            CloseDesktop, DESKTOP_ACCESS_FLAGS, DESKTOP_CONTROL_FLAGS, OpenInputDesktop,
        };
        use windows::Win32::UI::WindowsAndMessaging::{
            EnumWindows, FindWindowExW, FindWindowW, GWL_EXSTYLE, GetLayeredWindowAttributes,
            GetWindowLongW, GetWindowRect, IsIconic, IsWindowVisible, IsZoomed,
            LAYERED_WINDOW_ATTRIBUTES_FLAGS, LWA_ALPHA, LWA_COLORKEY, WS_EX_APPWINDOW,
            WS_EX_LAYERED, WS_EX_NOACTIVATE, WS_EX_NOREDIRECTIONBITMAP, WS_EX_TOOLWINDOW,
            WS_EX_TRANSPARENT,
        };
        use windows::core::{BOOL, w};

        // 1. Lockscreen / UAC / screensaver check: always active even when window occlusion sleep is disabled.
        const DESKTOP_READOBJECTS: u32 = 0x0001;
        match OpenInputDesktop(
            DESKTOP_CONTROL_FLAGS(0),
            false,
            DESKTOP_ACCESS_FLAGS(DESKTOP_READOBJECTS),
        ) {
            Ok(desk) => {
                let _ = CloseDesktop(desk);
            }
            Err(_) => return true,
        }

        if !check_window_occlusion {
            return false;
        }
        let Some(tracker) = OcclusionTracker::new(target_rect_phys) else {
            return false;
        };

        // Locate the actual desktop icon layer boundary so EnumWindows stops there
        // without aborting prematurely on unrelated top-level WorkerW helper windows.
        let progman = FindWindowW(w!("Progman"), None).unwrap_or(HWND(std::ptr::null_mut()));
        let mut defview_host = HWND(std::ptr::null_mut());
        if !progman.0.is_null()
            && FindWindowExW(Some(progman), None, w!("SHELLDLL_DefView"), None)
                .is_ok_and(|h| !h.0.is_null())
        {
            defview_host = progman;
        } else {
            let mut cur = HWND(std::ptr::null_mut());
            while let Ok(w) = FindWindowExW(
                None,
                if cur.0.is_null() { None } else { Some(cur) },
                w!("WorkerW"),
                None,
            ) {
                if w.0.is_null() {
                    break;
                }
                if FindWindowExW(Some(w), None, w!("SHELLDLL_DefView"), None)
                    .is_ok_and(|h| !h.0.is_null())
                {
                    defview_host = w;
                    break;
                }
                cur = w;
            }
        }

        struct ScanState<'a> {
            tracker: OcclusionTracker,
            own_hwnds: &'a [isize],
            extra_ignore: &'a [String],
            progman: HWND,
            defview_host: HWND,
            occluded: bool,
        }

        unsafe extern "system" fn scan_proc(hwnd: HWND, lparam: LPARAM) -> BOOL {
            let st = unsafe { &mut *(lparam.0 as *mut ScanState<'_>) };
            if (!st.defview_host.0.is_null() && hwnd == st.defview_host)
                || (!st.progman.0.is_null() && hwnd == st.progman)
            {
                return BOOL(0);
            }
            if !unsafe { IsWindowVisible(hwnd) }.as_bool() || unsafe { IsIconic(hwnd) }.as_bool() {
                return BOOL(1);
            }
            if st.own_hwnds.contains(&(hwnd.0 as isize)) {
                return BOOL(1);
            }

            // Cheap local ex-style filter for click-through, tool, and translucent layered overlays.
            let ex = unsafe { GetWindowLongW(hwnd, GWL_EXSTYLE) } as u32;
            if (ex & WS_EX_TRANSPARENT.0) != 0 {
                return BOOL(1);
            }
            if (ex & WS_EX_TOOLWINDOW.0) != 0 && (ex & WS_EX_APPWINDOW.0) == 0 {
                return BOOL(1);
            }
            if (ex & WS_EX_NOREDIRECTIONBITMAP.0) != 0 && (ex & WS_EX_NOACTIVATE.0) != 0 {
                return BOOL(1);
            }
            if (ex & WS_EX_LAYERED.0) != 0 {
                let mut alpha: u8 = 255;
                let mut flags = LAYERED_WINDOW_ATTRIBUTES_FLAGS(0);
                let ok = unsafe {
                    GetLayeredWindowAttributes(hwnd, None, Some(&mut alpha), Some(&mut flags))
                }
                .is_ok();
                if !ok
                    || (flags.0 & LWA_COLORKEY.0) != 0
                    || ((flags.0 & LWA_ALPHA.0) != 0 && alpha < 250)
                {
                    return BOOL(1);
                }
            }

            // Coarse AABB reject before any DWM IPC or process query.
            let mut r = RECT::default();
            if unsafe { GetWindowRect(hwnd, &mut r) }.is_err()
                || !st
                    .tracker
                    .intersects_significantly(r.left, r.top, r.right, r.bottom)
            {
                return BOOL(1);
            }

            let cls = unsafe { window_class_name(hwnd) };
            if unsafe { is_shell_or_wallpaper_class(&cls) }
                || unsafe { has_desktop_ancestor(hwnd) }
            {
                return BOOL(1);
            }

            // DWM cloaked check (other virtual desktops, suspended UWP apps, hidden shell frames).
            let mut cloaked: u32 = 0;
            if unsafe {
                DwmGetWindowAttribute(
                    hwnd,
                    DWMWA_CLOAKED,
                    &mut cloaked as *mut u32 as *mut core::ffi::c_void,
                    core::mem::size_of::<u32>() as u32,
                )
            }
            .is_ok()
                && cloaked != 0
            {
                return BOOL(1);
            }

            // Exact visible frame bounds (excludes Win10/11 invisible resize shadow).
            let mut frame = RECT::default();
            let rect = if unsafe {
                DwmGetWindowAttribute(
                    hwnd,
                    DWMWA_EXTENDED_FRAME_BOUNDS,
                    &mut frame as *mut RECT as *mut core::ffi::c_void,
                    core::mem::size_of::<RECT>() as u32,
                )
            }
            .is_ok()
            {
                frame
            } else {
                r
            };

            let zoomed = unsafe { IsZoomed(hwnd) }.as_bool();
            if !st
                .tracker
                .would_contribute(rect.left, rect.top, rect.right, rect.bottom, zoomed)
            {
                return BOOL(1);
            }

            // Lazy process-name ignore list (only queried when a window actually contributes).
            if let Some(proc_name) = unsafe { query_window_process_name(hwnd) } {
                if is_ignored_process_name(&proc_name, st.extra_ignore) {
                    return BOOL(1);
                }
            }

            if st
                .tracker
                .record(rect.left, rect.top, rect.right, rect.bottom, zoomed)
            {
                st.occluded = true;
                return BOOL(0);
            }
            BOOL(1)
        }

        let mut state = ScanState {
            tracker,
            own_hwnds,
            extra_ignore: extra_ignore_processes,
            progman,
            defview_host,
            occluded: false,
        };
        let _ = EnumWindows(
            Some(scan_proc),
            LPARAM(&mut state as *mut ScanState<'_> as isize),
        );
        state.occluded
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = (
            target_rect_phys,
            own_hwnds,
            check_window_occlusion,
            extra_ignore_processes,
        );
        false
    }
}

/// Lightweight hidden Win32 message window that listens for Explorer's `TaskbarCreated`
/// broadcast and bumps `bridge.taskbar_recreated_gen` so wallpaper windows auto-reattach.
pub struct TaskbarCreatedListener {
    #[cfg(target_os = "windows")]
    hwnd: Arc<std::sync::atomic::AtomicIsize>,
}

#[cfg(target_os = "windows")]
struct ListenerState {
    bridge: Arc<SharedWallpaperBridge>,
    taskbar_msg: u32,
}

#[cfg(target_os = "windows")]
unsafe extern "system" fn listener_wnd_proc(
    hwnd: windows::Win32::Foundation::HWND,
    msg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::Foundation::LRESULT;
    use windows::Win32::UI::WindowsAndMessaging::{
        DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetWindowLongPtrW, PostQuitMessage, WM_CLOSE,
        WM_DESTROY,
    };

    let ptr = unsafe { GetWindowLongPtrW(hwnd, GWLP_USERDATA) } as *const ListenerState;
    if !ptr.is_null() {
        let st = unsafe { &*ptr };
        if st.taskbar_msg != 0 && msg == st.taskbar_msg {
            st.bridge.notify_taskbar_created();
        }
    }
    match msg {
        WM_CLOSE => {
            let _ = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_DESTROY => {
            unsafe { PostQuitMessage(0) };
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}

impl TaskbarCreatedListener {
    pub fn start(bridge: Arc<SharedWallpaperBridge>) -> Self {
        #[cfg(target_os = "windows")]
        {
            use std::sync::atomic::{AtomicIsize, Ordering};
            let hwnd_slot = Arc::new(AtomicIsize::new(0));
            let hwnd_bg = hwnd_slot.clone();
            let _ = std::thread::Builder::new()
                .name("wallpaper-taskbar-watch".into())
                .spawn(move || unsafe {
                    use windows::Win32::Foundation::{HINSTANCE, HWND, LPARAM, WPARAM};
                    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
                    use windows::Win32::UI::WindowsAndMessaging::{
                        CreateWindowExW, DispatchMessageW, GWLP_USERDATA, GetMessageW, MSG,
                        PostMessageW, RegisterClassW, RegisterWindowMessageW, SetWindowLongPtrW,
                        TranslateMessage, WINDOW_EX_STYLE, WINDOW_STYLE, WM_CLOSE, WNDCLASSW,
                    };
                    use windows::core::w;

                    let hinst: HINSTANCE = GetModuleHandleW(None).unwrap_or_default().into();
                    let cls_name = w!("OverLyricsWallpaperWatch");
                    let wc = WNDCLASSW {
                        lpfnWndProc: Some(listener_wnd_proc),
                        hInstance: hinst,
                        lpszClassName: cls_name,
                        ..Default::default()
                    };
                    let _ = RegisterClassW(&wc);
                    let hwnd = CreateWindowExW(
                        WINDOW_EX_STYLE(0),
                        cls_name,
                        w!(""),
                        WINDOW_STYLE(0),
                        0,
                        0,
                        0,
                        0,
                        None,
                        None,
                        Some(hinst),
                        None,
                    )
                    .unwrap_or(HWND(std::ptr::null_mut()));
                    if hwnd.0.is_null() {
                        return;
                    }
                    let taskbar_msg = RegisterWindowMessageW(w!("TaskbarCreated"));
                    let state = Box::new(ListenerState {
                        bridge,
                        taskbar_msg,
                    });
                    let state_ptr = Box::into_raw(state);
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);
                    // If Drop ran before creation finished, swap(-1) signals immediate teardown.
                    if hwnd_bg.swap(hwnd.0 as isize, Ordering::SeqCst) == -1 {
                        let _ = PostMessageW(Some(hwnd), WM_CLOSE, WPARAM(0), LPARAM(0));
                    }

                    let mut msg = MSG::default();
                    while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    drop(Box::from_raw(state_ptr));
                    hwnd_bg.store(0, Ordering::SeqCst);
                });
            Self { hwnd: hwnd_slot }
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = bridge;
            Self {}
        }
    }
}

impl Drop for TaskbarCreatedListener {
    fn drop(&mut self) {
        #[cfg(target_os = "windows")]
        unsafe {
            use std::sync::atomic::Ordering;
            use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
            use windows::Win32::UI::WindowsAndMessaging::{PostMessageW, WM_CLOSE};
            let raw = self.hwnd.swap(-1, Ordering::SeqCst);
            if raw > 0 {
                let _ = PostMessageW(
                    Some(HWND(raw as *mut core::ffi::c_void)),
                    WM_CLOSE,
                    WPARAM(0),
                    LPARAM(0),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[::std::prelude::v1::test]
    fn single_window_occlusion_thresholds() {
        let mut t = OcclusionTracker::new((0, 0, 1920, 1080)).unwrap();
        // Maximized window leaving 48px taskbar (~95.5% coverage) occludes.
        assert!(t.record(0, 0, 1920, 1032, true));

        // Non-maximized 90% window does not occlude by itself.
        let mut t2 = OcclusionTracker::new((0, 0, 1920, 1080)).unwrap();
        assert!(!t2.record(96, 54, 1824, 1026, false));

        // Borderless fullscreen (>=96%) occludes even when not zoomed.
        let mut t3 = OcclusionTracker::new((0, 0, 1920, 1080)).unwrap();
        assert!(t3.record(0, 0, 1920, 1080, false));
    }

    #[::std::prelude::v1::test]
    fn split_screen_grid_and_negative_monitor_coords() {
        // Secondary monitor to the left of primary with a 48px taskbar at bottom.
        let mut t = OcclusionTracker::new((-1920, 0, 1920, 1080)).unwrap();
        // Left half snapped window alone must not occlude.
        assert!(!t.record(-1920, 0, -960, 1032, false));
        // Right half snapped window completes full coverage of the 4x4 interior grid.
        assert!(t.record(-960, 0, 0, 1032, false));
    }

    #[::std::prelude::v1::test]
    fn ignored_process_name_matching() {
        let extra = vec!["MyCustomDesktop".to_string(), "D:\\Apps\\FancyShell.exe".to_string()];
        assert!(is_ignored_process_name(r"C:\Program Files\Sapphire\Sapphire.EXE", &extra));
        assert!(is_ignored_process_name("wallpaper64.exe", &extra));
        assert!(is_ignored_process_name("mycustomdesktop.exe", &extra));
        assert!(is_ignored_process_name("fancyshell.exe", &extra));
        assert!(!is_ignored_process_name("explorer.exe", &extra));
        assert!(!is_ignored_process_name("chrome.exe", &extra));
    }

    #[::std::prelude::v1::test]
    fn strip_visible_style_clears_ws_visible_only() {
        let with_vis = (0x1000_0000u32 | 0x00C0_0000u32 | 0x0004_0000u32) as i32;
        let stripped = strip_visible_style(with_vis);
        assert_eq!(stripped & (0x1000_0000u32 as i32), 0);
        assert_eq!(stripped, (0x00C0_0000u32 | 0x0004_0000u32) as i32);
    }
}
