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
        SC_MAXIMIZE, WM_NCDESTROY, WM_NCLBUTTONDBLCLK, WM_SIZING, WM_SYSCOMMAND, WMSZ_BOTTOM,
        WMSZ_BOTTOMLEFT, WMSZ_BOTTOMRIGHT, WMSZ_LEFT, WMSZ_RIGHT, WMSZ_TOP, WMSZ_TOPLEFT,
        WMSZ_TOPRIGHT,
    };

    if msg == WM_NCLBUTTONDBLCLK
        || (msg == WM_SYSCOMMAND && (wparam.0 & 0xFFF0) == SC_MAXIMIZE as usize)
    {
        return LRESULT(0);
    }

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
