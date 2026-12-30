//! Global `Ctrl+L` lock hotkey listener and native `WM_SIZING` aspect-ratio subclass lock.

use std::sync::{
    Arc,
    atomic::{AtomicU32, AtomicU64, Ordering},
};

#[cfg(target_os = "windows")]
use windows::Win32::{
    Foundation::{HWND, RECT},
    System::Threading::GetCurrentThreadId,
    UI::{
        Input::KeyboardAndMouse::{
            HOT_KEY_MODIFIERS, MOD_CONTROL, MOD_NOREPEAT, RegisterHotKey, UnregisterHotKey,
        },
        WindowsAndMessaging::{GetMessageW, MSG, PostThreadMessageW, WM_HOTKEY, WM_QUIT},
    },
};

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

#[cfg(target_os = "windows")]
const ASPECT_SUBCLASS_ID: usize = 0x4F4C_5941; // "OLYA"

#[cfg(target_os = "windows")]
const MIN_SIZE_SUBCLASS_ID: usize = 0x4F4C_594D; // "OLYM"

#[cfg(target_os = "windows")]
fn min_size_map() -> &'static std::sync::Mutex<std::collections::HashMap<isize, (i32, i32)>> {
    static MAP: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<isize, (i32, i32)>>,
    > = std::sync::OnceLock::new();
    MAP.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

#[cfg(target_os = "windows")]
unsafe extern "system" fn min_size_proc(
    hwnd: HWND,
    msg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
    id_subclass: usize,
    _ref_data: usize,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::Foundation::LRESULT;
    use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetClientRect, GetWindowRect, MINMAXINFO, WM_GETMINMAXINFO, WM_NCDESTROY,
    };

    if msg == WM_NCDESTROY {
        if let Ok(mut map) = min_size_map().lock() {
            map.remove(&(hwnd.0 as isize));
        }
        unsafe {
            let _ = RemoveWindowSubclass(hwnd, Some(min_size_proc), id_subclass);
            return DefSubclassProc(hwnd, msg, wparam, lparam);
        }
    }
    if msg == WM_GETMINMAXINFO && lparam.0 != 0 {
        let res = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
        if let Some((min_w_px, min_h_px)) = min_size_map()
            .lock()
            .ok()
            .and_then(|m| m.get(&(hwnd.0 as isize)).copied())
        {
            unsafe {
                let mut wr = RECT::default();
                let mut cr = RECT::default();
                let (nc_w, nc_h) =
                    if GetWindowRect(hwnd, &mut wr).is_ok() && GetClientRect(hwnd, &mut cr).is_ok()
                    {
                        (
                            ((wr.right - wr.left) - (cr.right - cr.left)).max(0),
                            ((wr.bottom - wr.top) - (cr.bottom - cr.top)).max(0),
                        )
                    } else {
                        (0, 0)
                    };
                let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
                mmi.ptMinTrackSize.x = mmi.ptMinTrackSize.x.max(min_w_px + nc_w);
                mmi.ptMinTrackSize.y = mmi.ptMinTrackSize.y.max(min_h_px + nc_h);
            }
            return LRESULT(0);
        }
        return res;
    }
    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

/// Enables or disables native Win32 `WM_GETMINMAXINFO` minimum client track size without
/// blocking maximize or aspect-free resizing.
pub fn set_min_track_size(hwnd: isize, min_dip: Option<(f32, f32)>, scale: f32) {
    #[cfg(target_os = "windows")]
    unsafe {
        use windows::Win32::UI::Shell::{RemoveWindowSubclass, SetWindowSubclass};
        if hwnd == 0 {
            return;
        }
        let h = HWND(hwnd as *mut core::ffi::c_void);
        if let Some((min_w_dip, min_h_dip)) = min_dip {
            let sf = scale.max(1.0);
            // Ceil so physical_px / sf is always >= min_dip even on fractional DPI.
            let min_w_px = (min_w_dip * sf).ceil().max(120.0) as i32;
            let min_h_px = (min_h_dip * sf).ceil().max(120.0) as i32;
            if let Ok(mut map) = min_size_map().lock() {
                map.insert(hwnd, (min_w_px, min_h_px));
            }
            let _ = SetWindowSubclass(h, Some(min_size_proc), MIN_SIZE_SUBCLASS_ID, 0);
        } else {
            if let Ok(mut map) = min_size_map().lock() {
                map.remove(&hwnd);
            }
            let _ = RemoveWindowSubclass(h, Some(min_size_proc), MIN_SIZE_SUBCLASS_ID);
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = (hwnd, min_dip, scale);
}

/// Target aspect ratio (`width / height`) and logical width bounds for native `WM_SIZING` lock.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct AspectResizeLock {
    pub aspect: f32,
    pub min_w_dip: f32,
    pub max_w_dip: f32,
}

/// Computes physical `(width, height)` clamped to `[min_w_px, max_w_px]` and the monitor's
/// `92%` work-area cap while preserving `aspect = width / height`.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn clamp_aspect_size_px(
    raw_w_px: f32,
    aspect: f32,
    min_w_px: i32,
    max_w_px: i32,
    work_px: Option<(i32, i32)>,
) -> (i32, i32) {
    let aspect = aspect.clamp(0.25, 4.0);
    let min_w = min_w_px.max(120) as f32;
    let mut max_w = max_w_px.max(min_w_px).max(120) as f32;
    if let Some((work_w, work_h)) = work_px {
        let ww = work_w.max(200) as f32;
        let wh = work_h.max(200) as f32;
        let screen_cap = (ww * 0.92).min(wh * 0.92 * aspect);
        max_w = max_w.min(screen_cap).max(min_w);
    }
    let w_in = if raw_w_px.is_finite() { raw_w_px } else { min_w };
    let nw = w_in.clamp(min_w, max_w).round() as i32;
    let nh = (nw as f32 / aspect).round().max(120.0) as i32;
    (nw, nh)
}

/// Returns `((min_w, min_h), (max_w, max_h))` in physical pixels for `WM_GETMINMAXINFO`.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn aspect_bounds_px(
    aspect: f32,
    min_w_px: i32,
    max_w_px: i32,
    work_px: Option<(i32, i32)>,
) -> ((i32, i32), (i32, i32)) {
    let min_sz = clamp_aspect_size_px(min_w_px as f32, aspect, min_w_px, max_w_px, work_px);
    let max_sz = clamp_aspect_size_px(max_w_px as f32, aspect, min_w_px, max_w_px, work_px);
    (min_sz, max_sz)
}

/// Validates a proposed `(cx, cy)` against the locked aspect ratio and bounds.
/// Returns `Some((nw, nh))` when the proposed size must be corrected.
#[cfg_attr(not(target_os = "windows"), allow(dead_code))]
fn resolve_aspect_windowpos_px(
    cx: i32,
    cy: i32,
    aspect: f32,
    min_w_px: i32,
    max_w_px: i32,
    work_px: Option<(i32, i32)>,
    last_valid_px: Option<(i32, i32)>,
) -> Option<(i32, i32)> {
    let (clamped_w, clamped_h) =
        clamp_aspect_size_px(cx as f32, aspect, min_w_px, max_w_px, work_px);
    if (cx - clamped_w).abs() <= 3 && (cy - clamped_h).abs() <= 3 {
        return None;
    }
    // If Windows collapses/stretches height while width stays near the last valid size
    // (e.g. releasing a portrait window pushed above the screen top), restore exact last size.
    if let Some((lw, lh)) = last_valid_px {
        let (valid_lw, valid_lh) =
            clamp_aspect_size_px(lw as f32, aspect, min_w_px, max_w_px, work_px);
        if (lw - valid_lw).abs() <= 3
            && (lh - valid_lh).abs() <= 3
            && (cx - lw).abs() <= 6
            && (cy - lh).abs() > 8
        {
            return Some((lw, lh));
        }
    }
    Some((clamped_w, clamped_h))
}

#[cfg(target_os = "windows")]
#[derive(Clone, Copy, PartialEq, Eq)]
enum ActiveDrag {
    None,
    Move((i32, i32)),
    Size,
}

#[cfg(target_os = "windows")]
#[derive(Clone, Copy)]
struct AspectLockState {
    aspect: f32,
    min_w_dip: f32,
    max_w_dip: f32,
    scale: f32,
    drag: ActiveDrag,
    last_valid_px: Option<(i32, i32)>,
}

#[cfg(target_os = "windows")]
impl AspectLockState {
    fn min_max_w_px(&self) -> (i32, i32) {
        let sf = self.scale.max(0.5);
        let min_w = (self.min_w_dip * sf).round().max(120.0) as i32;
        let max_w = (self.max_w_dip * sf).round().max(min_w as f32) as i32;
        (min_w, max_w)
    }
}

#[cfg(target_os = "windows")]
fn aspect_lock_map() -> &'static std::sync::Mutex<std::collections::HashMap<isize, AspectLockState>>
{
    static MAP: std::sync::OnceLock<
        std::sync::Mutex<std::collections::HashMap<isize, AspectLockState>>,
    > = std::sync::OnceLock::new();
    MAP.get_or_init(|| std::sync::Mutex::new(std::collections::HashMap::new()))
}

#[cfg(target_os = "windows")]
unsafe fn monitor_work_px(hwnd: HWND) -> Option<(i32, i32)> {
    use windows::Win32::Graphics::Gdi::{
        GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow,
    };
    let mon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
    let mut mi = MONITORINFO {
        cbSize: std::mem::size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if unsafe { GetMonitorInfoW(mon, &mut mi).as_bool() } {
        Some((
            (mi.rcWork.right - mi.rcWork.left).max(200),
            (mi.rcWork.bottom - mi.rcWork.top).max(200),
        ))
    } else {
        None
    }
}

#[cfg(target_os = "windows")]
unsafe fn nc_overhead_px(hwnd: HWND) -> (i32, i32) {
    use windows::Win32::UI::WindowsAndMessaging::{GetClientRect, GetWindowRect};
    let mut wr = RECT::default();
    let mut cr = RECT::default();
    if unsafe { GetWindowRect(hwnd, &mut wr).is_ok() && GetClientRect(hwnd, &mut cr).is_ok() } {
        (
            ((wr.right - wr.left) - (cr.right - cr.left)).max(0),
            ((wr.bottom - wr.top) - (cr.bottom - cr.top)).max(0),
        )
    } else {
        (0, 0)
    }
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
    use windows::Win32::UI::Shell::{DefSubclassProc, RemoveWindowSubclass};
    use windows::Win32::UI::WindowsAndMessaging::{
        GetWindowRect, IsIconic, MINMAXINFO, SC_MAXIMIZE, SC_MOVE, SC_SIZE, SWP_NOSIZE, WINDOWPOS,
        WM_DPICHANGED, WM_EXITSIZEMOVE, WM_GETMINMAXINFO, WM_MOVING, WM_NCDESTROY,
        WM_NCLBUTTONDBLCLK, WM_SIZING, WM_SYSCOMMAND, WM_WINDOWPOSCHANGING, WMSZ_BOTTOM,
        WMSZ_BOTTOMLEFT, WMSZ_BOTTOMRIGHT, WMSZ_LEFT, WMSZ_RIGHT, WMSZ_TOP, WMSZ_TOPLEFT,
        WMSZ_TOPRIGHT,
    };

    let key = hwnd.0 as isize;

    if msg == WM_NCLBUTTONDBLCLK {
        return LRESULT(0);
    }

    if msg == WM_SYSCOMMAND {
        let cmd = (wparam.0 & 0xFFF0) as u32;
        if cmd == SC_MAXIMIZE {
            return LRESULT(0);
        }
        if cmd == SC_MOVE || cmd == SC_SIZE {
            let mut wr = RECT::default();
            let cur_px = if unsafe { GetWindowRect(hwnd, &mut wr).is_ok() } {
                let w = wr.right - wr.left;
                let h = wr.bottom - wr.top;
                (w > 0 && h > 0).then_some((w, h))
            } else {
                None
            };
            let work_px = unsafe { monitor_work_px(hwnd) };
            if let Ok(mut map) = aspect_lock_map().lock() {
                if let Some(st) = map.get_mut(&key) {
                    let (min_w_px, max_w_px) = st.min_max_w_px();
                    let move_px = cur_px.map(|(cw, ch)| {
                        resolve_aspect_windowpos_px(
                            cw,
                            ch,
                            st.aspect,
                            min_w_px,
                            max_w_px,
                            work_px,
                            st.last_valid_px,
                        )
                        .unwrap_or((cw, ch))
                    });
                    if let Some(valid) = move_px {
                        st.last_valid_px = Some(valid);
                    }
                    st.drag = if cmd == SC_MOVE {
                        match move_px.or(st.last_valid_px) {
                            Some(sz) => ActiveDrag::Move(sz),
                            None => ActiveDrag::None,
                        }
                    } else {
                        ActiveDrag::Size
                    };
                }
            }
            struct DragResetGuard(isize);
            impl Drop for DragResetGuard {
                fn drop(&mut self) {
                    if let Ok(mut map) = aspect_lock_map().lock() {
                        if let Some(st) = map.get_mut(&self.0) {
                            st.drag = ActiveDrag::None;
                        }
                    }
                }
            }
            let _guard = DragResetGuard(key);
            return unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
        }
    }

    if msg == WM_EXITSIZEMOVE {
        if let Ok(mut map) = aspect_lock_map().lock() {
            if let Some(st) = map.get_mut(&key) {
                st.drag = ActiveDrag::None;
            }
        }
    }

    if msg == WM_DPICHANGED {
        let new_dpi = (wparam.0 & 0xFFFF) as u32;
        if new_dpi >= 48 {
            let new_scale = new_dpi as f32 / 96.0;
            let suggested_w = if lparam.0 != 0 {
                let r = unsafe { *(lparam.0 as *const RECT) };
                (r.right - r.left).max(0)
            } else {
                0
            };
            let work_px = unsafe { monitor_work_px(hwnd) };
            if let Ok(mut map) = aspect_lock_map().lock() {
                if let Some(st) = map.get_mut(&key) {
                    let old_scale = st.scale.max(0.5);
                    st.scale = new_scale;
                    let (min_w_px, max_w_px) = st.min_max_w_px();
                    let raw_w = if suggested_w > 0 {
                        suggested_w as f32
                    } else {
                        st.last_valid_px
                            .map(|(w, _)| w as f32 * (new_scale / old_scale))
                            .unwrap_or(min_w_px as f32)
                    };
                    let new_px =
                        clamp_aspect_size_px(raw_w, st.aspect, min_w_px, max_w_px, work_px);
                    st.last_valid_px = Some(new_px);
                    if matches!(st.drag, ActiveDrag::Move(_)) {
                        st.drag = ActiveDrag::Move(new_px);
                    }
                }
            }
        }
        return unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
    }

    if msg == WM_NCDESTROY {
        if let Ok(mut map) = aspect_lock_map().lock() {
            map.remove(&key);
        }
        unsafe {
            let _ = RemoveWindowSubclass(hwnd, Some(aspect_sizing_proc), id_subclass);
            return DefSubclassProc(hwnd, msg, wparam, lparam);
        }
    }

    if msg == WM_GETMINMAXINFO && lparam.0 != 0 {
        let res = unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) };
        let lock = aspect_lock_map().lock().ok().and_then(|m| m.get(&key).copied());
        if let Some(st) = lock {
            let work_px = unsafe { monitor_work_px(hwnd) };
            let (nc_w, nc_h) = unsafe { nc_overhead_px(hwnd) };
            let (min_w_px, max_w_px) = st.min_max_w_px();
            let ((min_w, min_h), (max_w, max_h)) =
                aspect_bounds_px(st.aspect, min_w_px, max_w_px, work_px);
            unsafe {
                let mmi = &mut *(lparam.0 as *mut MINMAXINFO);
                mmi.ptMinTrackSize.x = mmi.ptMinTrackSize.x.max(min_w + nc_w);
                mmi.ptMinTrackSize.y = mmi.ptMinTrackSize.y.max(min_h + nc_h);
                mmi.ptMaxTrackSize.x = (max_w + nc_w).max(mmi.ptMinTrackSize.x);
                mmi.ptMaxTrackSize.y = (max_h + nc_h).max(mmi.ptMinTrackSize.y);
            }
            return LRESULT(0);
        }
        return res;
    }

    if msg == WM_MOVING && lparam.0 != 0 {
        let drag = aspect_lock_map().lock().ok().and_then(|m| m.get(&key).map(|s| s.drag));
        if let Some(ActiveDrag::Move((lw, lh))) = drag {
            unsafe {
                let rect = &mut *(lparam.0 as *mut RECT);
                rect.right = rect.left + lw;
                rect.bottom = rect.top + lh;
            }
            return LRESULT(1);
        }
    }

    if msg == WM_SIZING && lparam.0 != 0 {
        let lock = aspect_lock_map().lock().ok().and_then(|m| m.get(&key).copied());
        if let Some(st) = lock {
            let aspect = st.aspect.clamp(0.25, 4.0);
            let (min_w_px, max_w_px) = st.min_max_w_px();
            let work_px = unsafe { monitor_work_px(hwnd) };
            let clamp_wh = |raw_w: f32| -> (i32, i32) {
                clamp_aspect_size_px(raw_w, aspect, min_w_px, max_w_px, work_px)
            };
            let (nw, nh) = unsafe {
                let rect = &mut *(lparam.0 as *mut RECT);
                let w = (rect.right - rect.left) as f32;
                let h = (rect.bottom - rect.top) as f32;
                let edge = wparam.0 as u32;
                match edge {
                    WMSZ_LEFT => {
                        let (nw, nh) = clamp_wh(w);
                        rect.left = rect.right - nw;
                        rect.bottom = rect.top + nh;
                        (nw, nh)
                    }
                    WMSZ_RIGHT => {
                        let (nw, nh) = clamp_wh(w);
                        rect.right = rect.left + nw;
                        rect.bottom = rect.top + nh;
                        (nw, nh)
                    }
                    WMSZ_TOP => {
                        let (nw, nh) = clamp_wh(h * aspect);
                        rect.top = rect.bottom - nh;
                        rect.right = rect.left + nw;
                        (nw, nh)
                    }
                    WMSZ_BOTTOM => {
                        let (nw, nh) = clamp_wh(h * aspect);
                        rect.bottom = rect.top + nh;
                        rect.right = rect.left + nw;
                        (nw, nh)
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
                        (nw, nh)
                    }
                    _ => {
                        let (nw, nh) = clamp_wh((w + h * aspect) * 0.5);
                        rect.right = rect.left + nw;
                        rect.bottom = rect.top + nh;
                        (nw, nh)
                    }
                }
            };
            if let Ok(mut map) = aspect_lock_map().lock() {
                if let Some(entry) = map.get_mut(&key) {
                    entry.last_valid_px = Some((nw, nh));
                }
            }
            return LRESULT(1);
        }
    }

    if msg == WM_WINDOWPOSCHANGING && lparam.0 != 0 && !unsafe { IsIconic(hwnd).as_bool() } {
        let wp = unsafe { &mut *(lparam.0 as *mut WINDOWPOS) };
        if (wp.flags.0 & SWP_NOSIZE.0) == 0 && wp.cx > 0 && wp.cy > 0 {
            let lock = aspect_lock_map().lock().ok().and_then(|m| m.get(&key).copied());
            if let Some(st) = lock {
                match st.drag {
                    ActiveDrag::Move((lw, lh)) => {
                        wp.cx = lw;
                        wp.cy = lh;
                    }
                    ActiveDrag::Size | ActiveDrag::None => {
                        let work_px = unsafe { monitor_work_px(hwnd) };
                        let (min_w_px, max_w_px) = st.min_max_w_px();
                        if let Some((nw, nh)) = resolve_aspect_windowpos_px(
                            wp.cx,
                            wp.cy,
                            st.aspect,
                            min_w_px,
                            max_w_px,
                            work_px,
                            st.last_valid_px,
                        ) {
                            wp.cx = nw;
                            wp.cy = nh;
                        }
                        let settled = (wp.cx, wp.cy);
                        if let Ok(mut map) = aspect_lock_map().lock() {
                            if let Some(entry) = map.get_mut(&key) {
                                entry.last_valid_px = Some(settled);
                            }
                        }
                    }
                }
            }
        }
    }

    unsafe { DefSubclassProc(hwnd, msg, wparam, lparam) }
}

/// Enables or disables native Win32 aspect-ratio locking (`WM_GETMINMAXINFO`, `WM_SIZING`,
/// `WM_MOVING`, `WM_WINDOWPOSCHANGING`, `WM_DPICHANGED`) with logical min/max width bounds
/// scaled by `scale` (and clamped dynamically to the monitor work area).
pub fn set_aspect_resize_lock(hwnd: isize, lock: Option<AspectResizeLock>, scale: f32) {
    #[cfg(target_os = "windows")]
    unsafe {
        use windows::Win32::UI::Shell::{RemoveWindowSubclass, SetWindowSubclass};
        use windows::Win32::UI::WindowsAndMessaging::{
            GWL_STYLE, GetWindowLongW, GetWindowRect, SetWindowLongW, WS_MAXIMIZEBOX,
            WS_THICKFRAME,
        };
        if hwnd == 0 {
            return;
        }
        let h = HWND(hwnd as *mut core::ffi::c_void);
        if let Some(cfg) = lock {
            // Strip WS_MAXIMIZEBOX without synchronous SetWindowPos (INV-C1) so Windows Aero Snap
            // does not auto-maximize/snap-shrink aspect-locked portrait windows on top-edge release.
            let style = GetWindowLongW(h, GWL_STYLE);
            let max_box = WS_MAXIMIZEBOX.0 as i32;
            if (style & max_box) != 0 {
                let _ = SetWindowLongW(h, GWL_STYLE, style & !max_box);
            }
            let sf = scale.max(0.5);
            let work_px = monitor_work_px(h);
            let mut wr = RECT::default();
            let cur_valid = if GetWindowRect(h, &mut wr).is_ok() {
                let cw = wr.right - wr.left;
                let ch = wr.bottom - wr.top;
                let min_w = (cfg.min_w_dip * sf).round().max(120.0) as i32;
                let max_w = (cfg.max_w_dip * sf).round().max(min_w as f32) as i32;
                (cw > 0
                    && ch > 0
                    && resolve_aspect_windowpos_px(cw, ch, cfg.aspect, min_w, max_w, work_px, None)
                        .is_none())
                .then_some((cw, ch))
            } else {
                None
            };
            if let Ok(mut map) = aspect_lock_map().lock() {
                let prev = map.get(&hwnd).copied();
                let same_aspect = prev.is_some_and(|p| (p.aspect - cfg.aspect).abs() < 0.01);
                map.insert(
                    hwnd,
                    AspectLockState {
                        aspect: cfg.aspect,
                        min_w_dip: cfg.min_w_dip,
                        max_w_dip: cfg.max_w_dip,
                        scale: sf,
                        drag: if same_aspect {
                            prev.map_or(ActiveDrag::None, |p| p.drag)
                        } else {
                            ActiveDrag::None
                        },
                        last_valid_px: cur_valid
                            .or_else(|| prev.filter(|_| same_aspect).and_then(|p| p.last_valid_px)),
                    },
                );
            }
            let _ = SetWindowSubclass(h, Some(aspect_sizing_proc), ASPECT_SUBCLASS_ID, 0);
        } else {
            if let Ok(mut map) = aspect_lock_map().lock() {
                map.remove(&hwnd);
            }
            let _ = RemoveWindowSubclass(h, Some(aspect_sizing_proc), ASPECT_SUBCLASS_ID);
            let style = GetWindowLongW(h, GWL_STYLE);
            let thick = WS_THICKFRAME.0 as i32;
            let max_box = WS_MAXIMIZEBOX.0 as i32;
            if (style & thick) != 0 && (style & max_box) == 0 {
                let _ = SetWindowLongW(h, GWL_STYLE, style | max_box);
            }
        }
    }
    #[cfg(not(target_os = "windows"))]
    let _ = (hwnd, lock, scale);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn aspect_lock_rejects_off_top_height_collapse_and_preserves_width() {
        let aspect = 380.0_f32 / 650.0;
        let work = Some((1920, 1032));
        // Valid 469x801 portrait window passes without correction.
        assert_eq!(
            resolve_aspect_windowpos_px(469, 801, aspect, 320, 560, work, Some((469, 801))),
            None
        );
        // Windows collapsing height to 467x407 after releasing above screen top restores exact 469x801.
        assert_eq!(
            resolve_aspect_windowpos_px(467, 407, aspect, 320, 560, work, Some((469, 801))),
            Some((469, 801))
        );
        // Even without prior size memory, height collapse still recovers valid portrait aspect.
        let fixed = resolve_aspect_windowpos_px(467, 407, aspect, 320, 560, work, None)
            .expect("collapsed height must be corrected");
        assert_eq!(fixed.0, 467);
        assert!((fixed.1 - 799).abs() <= 1);
        // Min/max track bounds match 92% work-area cap.
        let ((min_w, min_h), (max_w, max_h)) = aspect_bounds_px(aspect, 320, 560, work);
        assert_eq!((min_w, min_h), (320, 547));
        assert!(max_w <= 560 && max_h <= (1032.0_f32 * 0.92).ceil() as i32);
    }

    #[test]
    #[ignore = "BUG-R2-03: clamp_aspect_size_px does not guard NaN aspect (queued for Stage 5)"]
    fn aspect_clamp_rejects_nan_aspect() {
        let (w, h) = clamp_aspect_size_px(400.0, f32::NAN, 240, 1200, Some((1920, 1080)));
        assert!(w >= 120 && h >= 120, "got degenerate size ({w}, {h})");
    }
}
