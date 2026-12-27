//! System theme, Windows taskbar metrics/Z-order, monitor DPI, and HDR state queries.

/// Returns `true` when Windows Apps theme is set to Light (`AppsUseLightTheme == 1`).
/// Falls back to `false` (dark) if the registry key cannot be read.
pub fn system_uses_light_theme() -> bool {
    #[cfg(target_os = "windows")]
    {
        use windows::Win32::System::Registry::{HKEY_CURRENT_USER, RRF_RT_REG_DWORD, RegGetValueW};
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

/// Returns `((win_left, win_top, win_right, win_bottom), (work_left, work_top, work_right, work_bottom))`
/// in physical screen pixels for `hwnd` and its nearest hosting monitor's work area.
pub fn window_monitor_work_rect_physical(
    hwnd: isize,
) -> Option<((i32, i32, i32, i32), (i32, i32, i32, i32))> {
    #[cfg(target_os = "windows")]
    unsafe {
        use windows::Win32::Foundation::{HWND, RECT};
        use windows::Win32::Graphics::Gdi::{
            GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
        };
        use windows::Win32::UI::WindowsAndMessaging::GetWindowRect;
        if hwnd == 0 {
            return None;
        }
        let h = HWND(hwnd as *mut core::ffi::c_void);
        let mut wr = RECT::default();
        if GetWindowRect(h, &mut wr).is_err() {
            return None;
        }
        let hmon = MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST);
        if hmon.0.is_null() {
            return None;
        }
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(hmon, &mut mi).as_bool() {
            return None;
        }
        let rk = mi.rcWork;
        Some((
            (wr.left, wr.top, wr.right, wr.bottom),
            (rk.left, rk.top, rk.right, rk.bottom),
        ))
    }
    #[cfg(not(target_os = "windows"))]
    {
        let _ = hwnd;
        None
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
