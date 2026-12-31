//! Windows system tray icon and Liquid Glass context menu.
//!
//! - Left click: restore / focus the main window.
//! - Right click: open a compact Liquid Glass menu following the active theme
//!   (`Light` / `Dark` / `LiquidGlass`), grouped as:
//!   `显示主界面` / `桌面歌词` / `锁定桌面歌词` — `设置` / `检查更新` — `退出`.

use std::collections::HashMap;
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicBool, AtomicIsize, Ordering},
};
use std::time::Instant;

use gpui::*;

use super::chrome;
use super::icons::{self, Icon};
use super::interaction::Feedback;
use super::model::{Box4, ThemeMode};
use super::ui_v2;
use oly_ui::panel_motion::PanelMotion;
use oly_ui::win32_window;

const TRAY_PAD_X: f32 = ui_v2::OVERLAY_PAD_X;
const TRAY_PAD_TOP: f32 = ui_v2::OVERLAY_PAD_TOP;
const TRAY_PAD_BOT: f32 = ui_v2::OVERLAY_PAD_BOT;
pub const TRAY_MENU_CARD_W: f32 = 216.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TrayEvent {
    ShowMain,
    ActivateInstance,
    ContextMenu(i32, i32),
    BalloonClicked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TrayAction {
    ShowMain,
    ToggleDesktopLyrics,
    ToggleDesktopLock,
    ToggleWallpaper,
    ShowWallpaperBar,
    OpenSettings,
    Quit,
}

#[derive(Clone, Debug)]
pub struct TrayMenuSnapshot {
    pub theme_mode: ThemeMode,
    pub corner_radius: f32,
    pub accent_hex: u32,
    pub desktop_refraction: bool,
    pub desktop_open: bool,
    pub desktop_locked: bool,
    pub wallpaper_open: bool,
    pub wallpaper_bar_hidden: bool,
}

impl Default for TrayMenuSnapshot {
    fn default() -> Self {
        Self {
            theme_mode: crate::player::model::Display::system_default_theme_mode(),
            corner_radius: 16.0,
            accent_hex: 0x0A84FF,
            desktop_refraction: false,
            desktop_open: false,
            desktop_locked: false,
            wallpaper_open: false,
            wallpaper_bar_hidden: false,
        }
    }
}

#[derive(Default)]
struct TrayQueues {
    events: Vec<TrayEvent>,
    actions: Vec<TrayAction>,
}

#[derive(Default)]
pub struct SharedTrayBridge {
    queues: Mutex<TrayQueues>,
    snapshot: Mutex<TrayMenuSnapshot>,
    pending: AtomicBool,
}

impl SharedTrayBridge {
    pub fn new() -> Arc<Self> {
        Arc::new(Self::default())
    }

    pub fn push_event(&self, ev: TrayEvent) {
        let mut q = self.queues.lock().unwrap_or_else(|e| e.into_inner());
        q.events.push(ev);
        self.pending.store(true, Ordering::Release);
    }

    pub fn push_action(&self, act: TrayAction) {
        let mut q = self.queues.lock().unwrap_or_else(|e| e.into_inner());
        q.actions.push(act);
        self.pending.store(true, Ordering::Release);
    }

    pub fn has_pending(&self) -> bool {
        self.pending.load(Ordering::Acquire)
    }

    pub fn drain_events(&self) -> Vec<TrayEvent> {
        let mut q = self.queues.lock().unwrap_or_else(|e| e.into_inner());
        let out = std::mem::take(&mut q.events);
        self.pending.store(!q.actions.is_empty(), Ordering::Release);
        out
    }

    pub fn drain_actions(&self) -> Vec<TrayAction> {
        let mut q = self.queues.lock().unwrap_or_else(|e| e.into_inner());
        let out = std::mem::take(&mut q.actions);
        self.pending.store(!q.events.is_empty(), Ordering::Release);
        out
    }

    pub fn update_snapshot(&self, snap: TrayMenuSnapshot) {
        *self.snapshot.lock().unwrap_or_else(|e| e.into_inner()) = snap;
    }

    pub fn read_snapshot(&self) -> TrayMenuSnapshot {
        self.snapshot.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

pub struct TrayService {
    hwnd: Arc<AtomicIsize>,
    join: Option<std::thread::JoinHandle<()>>,
}

#[cfg(target_os = "windows")]
struct TrayWindowState {
    bridge: Arc<SharedTrayBridge>,
    taskbar_msg: u32,
}

#[cfg(target_os = "windows")]
const WM_TRAYICON: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 1;
#[cfg(target_os = "windows")]
const WM_ACTIVATE_INSTANCE: u32 = windows::Win32::UI::WindowsAndMessaging::WM_APP + 2;
#[cfg(target_os = "windows")]
const TRAY_UID: u32 = 1;

#[cfg(target_os = "windows")]
unsafe fn register_tray_icon(hwnd: windows::Win32::Foundation::HWND) {
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::Shell::{
        NIF_ICON, NIF_MESSAGE, NIF_TIP, NIM_ADD, NOTIFYICONDATAW, Shell_NotifyIconW,
    };
    use windows::Win32::UI::WindowsAndMessaging::{IDI_APPLICATION, LoadIconW};
    use windows::core::PCWSTR;

    unsafe {
        let hinst = GetModuleHandleW(None).unwrap_or_default();
        let hicon = LoadIconW(Some(hinst.into()), PCWSTR(1usize as *const u16))
            .or_else(|_| LoadIconW(None, IDI_APPLICATION))
            .unwrap_or_default();

        let mut nid = NOTIFYICONDATAW {
            cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
            hWnd: hwnd,
            uID: TRAY_UID,
            uFlags: NIF_ICON | NIF_MESSAGE | NIF_TIP,
            uCallbackMessage: WM_TRAYICON,
            hIcon: hicon,
            ..Default::default()
        };
        let tip: Vec<u16> = "OverLyrics".encode_utf16().chain(std::iter::once(0)).collect();
        let len = tip.len().min(nid.szTip.len());
        nid.szTip[..len].copy_from_slice(&tip[..len]);
        let _ = Shell_NotifyIconW(NIM_ADD, &nid);
    }
}

#[cfg(target_os = "windows")]
unsafe fn unregister_tray_icon(hwnd: windows::Win32::Foundation::HWND) {
    use windows::Win32::UI::Shell::{NIM_DELETE, NOTIFYICONDATAW, Shell_NotifyIconW};
    let nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_UID,
        ..Default::default()
    };
    unsafe {
        let _ = Shell_NotifyIconW(NIM_DELETE, &nid);
    }
}

#[cfg(target_os = "windows")]
fn write_utf16_fixed(dst: &mut [u16], text: &str) {
    if dst.is_empty() {
        return;
    }
    dst.fill(0);
    let max_units = dst.len() - 1;
    let mut written = 0;
    for unit in text.encode_utf16() {
        if written >= max_units {
            break;
        }
        dst[written] = unit;
        written += 1;
    }
}

#[cfg(target_os = "windows")]
unsafe fn show_tray_balloon(hwnd: windows::Win32::Foundation::HWND, title: &str, body: &str) {
    use windows::Win32::UI::Shell::{
        NIF_INFO, NIIF_INFO, NIIF_RESPECT_QUIET_TIME, NIM_MODIFY, NOTIFYICONDATAW,
        Shell_NotifyIconW,
    };
    let mut nid = NOTIFYICONDATAW {
        cbSize: std::mem::size_of::<NOTIFYICONDATAW>() as u32,
        hWnd: hwnd,
        uID: TRAY_UID,
        uFlags: NIF_INFO,
        dwInfoFlags: NIIF_INFO | NIIF_RESPECT_QUIET_TIME,
        ..Default::default()
    };
    write_utf16_fixed(&mut nid.szInfoTitle, title);
    write_utf16_fixed(&mut nid.szInfo, body);
    unsafe {
        let _ = Shell_NotifyIconW(NIM_MODIFY, &nid);
    }
}

#[cfg(target_os = "windows")]
unsafe extern "system" fn tray_wnd_proc(
    hwnd: windows::Win32::Foundation::HWND,
    msg: u32,
    wparam: windows::Win32::Foundation::WPARAM,
    lparam: windows::Win32::Foundation::LPARAM,
) -> windows::Win32::Foundation::LRESULT {
    use windows::Win32::Foundation::{LRESULT, POINT};
    use windows::Win32::UI::Shell::NIN_BALLOONUSERCLICK;
    use windows::Win32::UI::WindowsAndMessaging::{
        DefWindowProcW, DestroyWindow, GWLP_USERDATA, GetCursorPos, GetWindowLongPtrW,
        PostQuitMessage, WM_CLOSE, WM_CONTEXTMENU, WM_DESTROY, WM_LBUTTONDBLCLK, WM_LBUTTONUP,
        WM_RBUTTONUP,
    };

    unsafe {
        let state_ptr = GetWindowLongPtrW(hwnd, GWLP_USERDATA) as *const TrayWindowState;
        let state = (!state_ptr.is_null()).then(|| &*state_ptr);
        if let Some(st) = state
            && st.taskbar_msg != 0
            && msg == st.taskbar_msg
        {
            register_tray_icon(hwnd);
            return LRESULT(0);
        }

        match msg {
            WM_TRAYICON => {
                let ev = (lparam.0 & 0xFFFF) as u32;
                match ev {
                    WM_LBUTTONUP | WM_LBUTTONDBLCLK => {
                        if let Some(st) = state {
                            st.bridge.push_event(TrayEvent::ShowMain);
                        }
                    }
                    WM_RBUTTONUP | WM_CONTEXTMENU => {
                        let mut pt = POINT::default();
                        let _ = GetCursorPos(&mut pt);
                        if let Some(st) = state {
                            st.bridge.push_event(TrayEvent::ContextMenu(pt.x, pt.y));
                        }
                    }
                    NIN_BALLOONUSERCLICK => {
                        if let Some(st) = state {
                            st.bridge.push_event(TrayEvent::BalloonClicked);
                        }
                    }
                    _ => {}
                }
                LRESULT(0)
            }
            WM_ACTIVATE_INSTANCE => {
                if let Some(st) = state {
                    st.bridge.push_event(TrayEvent::ActivateInstance);
                }
                LRESULT(0)
            }
            WM_CLOSE => {
                unregister_tray_icon(hwnd);
                let _ = DestroyWindow(hwnd);
                LRESULT(0)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(hwnd, msg, wparam, lparam),
        }
    }
}

impl TrayService {
    pub fn start(bridge: Arc<SharedTrayBridge>) -> Self {
        let hwnd_slot = Arc::new(AtomicIsize::new(0));
        let hwnd_bg = hwnd_slot.clone();

        #[cfg(not(target_os = "windows"))]
        let _ = bridge;

        let join = std::thread::Builder::new()
            .name("overlyrics-tray".into())
            .spawn(move || {
                #[cfg(target_os = "windows")]
                unsafe {
                    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
                    use windows::Win32::UI::WindowsAndMessaging::{
                        CW_USEDEFAULT, CreateWindowExW, DispatchMessageW, GWLP_USERDATA,
                        GetMessageW, MSG, RegisterClassW, RegisterWindowMessageW,
                        SetWindowLongPtrW, TranslateMessage, WNDCLASSW, WS_OVERLAPPED,
                    };
                    use windows::core::w;

                    let hinst = GetModuleHandleW(None).unwrap_or_default();
                    let class_name = w!("OverLyricsTrayHiddenWindow");
                    let wc = WNDCLASSW {
                        lpfnWndProc: Some(tray_wnd_proc),
                        hInstance: hinst.into(),
                        lpszClassName: class_name,
                        ..Default::default()
                    };
                    let _ = RegisterClassW(&wc);
                    let tb_msg = RegisterWindowMessageW(w!("TaskbarCreated"));

                    let Ok(hwnd) = CreateWindowExW(
                        Default::default(),
                        class_name,
                        w!("OverLyrics Tray"),
                        WS_OVERLAPPED,
                        CW_USEDEFAULT,
                        CW_USEDEFAULT,
                        0,
                        0,
                        None,
                        None,
                        Some(hinst.into()),
                        None,
                    ) else {
                        return;
                    };
                    let state_ptr = Box::into_raw(Box::new(TrayWindowState {
                        bridge,
                        taskbar_msg: tb_msg,
                    }));
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, state_ptr as isize);
                    hwnd_bg.store(hwnd.0 as isize, Ordering::SeqCst);
                    register_tray_icon(hwnd);

                    let mut msg = MSG::default();
                    while GetMessageW(&mut msg, None, 0, 0).0 > 0 {
                        let _ = TranslateMessage(&msg);
                        DispatchMessageW(&msg);
                    }
                    SetWindowLongPtrW(hwnd, GWLP_USERDATA, 0);
                    drop(Box::from_raw(state_ptr));
                    hwnd_bg.store(0, Ordering::SeqCst);
                }
                #[cfg(not(target_os = "windows"))]
                let _ = hwnd_bg;
            })
            .ok();

        Self {
            hwnd: hwnd_slot,
            join,
        }
    }

    pub fn is_ready(&self) -> bool {
        self.hwnd.load(Ordering::SeqCst) != 0
    }

    pub fn show_balloon(&self, title: &str, body: &str) -> bool {
        #[cfg(target_os = "windows")]
        {
            let raw = self.hwnd.load(Ordering::SeqCst);
            if raw == 0 {
                return false;
            }
            let hwnd = windows::Win32::Foundation::HWND(raw as *mut std::ffi::c_void);
            unsafe {
                show_tray_balloon(hwnd, title, body);
            }
            true
        }
        #[cfg(not(target_os = "windows"))]
        {
            let _ = (title, body);
            false
        }
    }
}

impl Drop for TrayService {
    fn drop(&mut self) {
        #[cfg(target_os = "windows")]
        unsafe {
            let raw = self.hwnd.swap(0, Ordering::SeqCst);
            if raw != 0 {
                let hwnd = windows::Win32::Foundation::HWND(raw as *mut std::ffi::c_void);
                let _ = windows::Win32::UI::WindowsAndMessaging::PostMessageW(
                    Some(hwnd),
                    windows::Win32::UI::WindowsAndMessaging::WM_CLOSE,
                    Default::default(),
                    Default::default(),
                );
            }
        }
        if let Some(h) = self.join.take() {
            let _ = h.join();
        }
    }
}

/// Bring a Win32 window to the foreground, restoring it if minimized or hidden.
pub fn focus_main_hwnd(raw_hwnd: isize) {
    oly_ui::win32_window::set_window_visible(raw_hwnd, true);
}

/// Returns true when the given Win32 window is currently visible and not minimized.
pub fn is_hwnd_visible(raw_hwnd: isize) -> bool {
    oly_ui::win32_window::is_hwnd_visible(raw_hwnd)
}

/// Process-wide single-instance mutex guard.
///
/// When another live instance already holds the mutex, this wakes that instance
/// via its hidden tray IPC window and returns `None` so the duplicate exits cleanly.
pub struct SingleInstanceGuard {
    #[cfg(target_os = "windows")]
    handle: windows::Win32::Foundation::HANDLE,
}

impl SingleInstanceGuard {
    pub fn try_acquire_or_activate() -> Option<Self> {
        #[cfg(target_os = "windows")]
        unsafe {
            use windows::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, LPARAM, WPARAM};
            use windows::Win32::System::Threading::CreateMutexW;
            use windows::Win32::UI::WindowsAndMessaging::{
                AllowSetForegroundWindow, FindWindowW, GetWindowThreadProcessId, PostMessageW,
            };
            use windows::core::w;

            let Ok(handle) = CreateMutexW(None, false, w!("Local\\OverLyrics_SingleInstance_v1")) else {
                return Some(Self {
                    handle: windows::Win32::Foundation::HANDLE(std::ptr::null_mut()),
                });
            };
            if GetLastError() == ERROR_ALREADY_EXISTS {
                let _ = CloseHandle(handle);
                if let Ok(tray_hwnd) = FindWindowW(w!("OverLyricsTrayHiddenWindow"), w!("OverLyrics Tray")) {
                    if !tray_hwnd.0.is_null() {
                        let mut pid: u32 = 0;
                        let _ = GetWindowThreadProcessId(tray_hwnd, Some(&mut pid));
                        if pid != 0 {
                            let _ = AllowSetForegroundWindow(pid);
                        }
                        let _ = PostMessageW(Some(tray_hwnd), WM_ACTIVATE_INSTANCE, WPARAM(0), LPARAM(0));
                    }
                }
                return None;
            }
            Some(Self { handle })
        }
        #[cfg(not(target_os = "windows"))]
        {
            Some(Self {})
        }
    }
}

impl Drop for SingleInstanceGuard {
    fn drop(&mut self) {
        #[cfg(target_os = "windows")]
        unsafe {
            if !self.handle.0.is_null() {
                let _ = windows::Win32::Foundation::CloseHandle(self.handle);
                self.handle = windows::Win32::Foundation::HANDLE(std::ptr::null_mut());
            }
        }
    }
}

/// When waking a hidden or off-screen (e.g. disconnected monitor) main window from
/// a second-instance launch, moves it onto the monitor currently under the mouse cursor.
pub fn ensure_hwnd_on_cursor_monitor_if_hidden_or_offscreen(raw_hwnd: isize) {
    #[cfg(target_os = "windows")]
    unsafe {
        use windows::Win32::Foundation::{HWND, POINT, RECT};
        use windows::Win32::Graphics::Gdi::{
            GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITOR_DEFAULTTONULL, MONITORINFO,
            MonitorFromPoint, MonitorFromRect,
        };
        use windows::Win32::UI::WindowsAndMessaging::{
            GetCursorPos, GetWindowRect, SWP_NOACTIVATE, SWP_NOSIZE, SWP_NOZORDER, SetWindowPos,
        };

        if raw_hwnd == 0 {
            return;
        }
        let h = HWND(raw_hwnd as *mut std::ffi::c_void);
        let mut rect = RECT::default();
        if GetWindowRect(h, &mut rect).is_err() {
            return;
        }
        let visible = is_hwnd_visible(raw_hwnd);
        let on_any_monitor = !MonitorFromRect(&rect, MONITOR_DEFAULTTONULL).is_invalid();
        if visible && on_any_monitor {
            return;
        }
        let mut pt = POINT::default();
        if GetCursorPos(&mut pt).is_err() {
            return;
        }
        let hmon = MonitorFromPoint(pt, MONITOR_DEFAULTTONEAREST);
        let mut mi = MONITORINFO {
            cbSize: std::mem::size_of::<MONITORINFO>() as u32,
            ..Default::default()
        };
        if !GetMonitorInfoW(hmon, &mut mi).as_bool() {
            return;
        }
        let work = mi.rcWork;
        let w = (rect.right - rect.left).max(1);
        let h_px = (rect.bottom - rect.top).max(1);
        let work_w = (work.right - work.left).max(1);
        let work_h = (work.bottom - work.top).max(1);
        let x = work.left + ((work_w - w) / 2).max(0);
        let y = work.top + ((work_h - h_px) / 2).max(0);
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
    let _ = raw_hwnd;
}

/// Compact Liquid Glass tray context menu aligned with `oly-ui` and experimental DDA glass.
pub struct TrayMenuPopover {
    bridge: Arc<SharedTrayBridge>,
    focus: gpui::FocusHandle,
    motion: PanelMotion,
    feedback: HashMap<TrayAction, Feedback>,
    pressed: Option<TrayAction>,
    card_rect: Box4,
    dda_window: bool,
    dda_glass: ui_v2::SidecarDdaGlass,
    window_shadow: oly_ui::window_shadow::WindowShadow,
    was_active: bool,
    configured: bool,
    cursor: Option<(f32, f32)>,
    hits: Vec<(TrayAction, Box4)>,
    started: Instant,
    last_ms: f64,
}

impl TrayMenuPopover {
    pub fn new(bridge: Arc<SharedTrayBridge>, cx: &mut Context<Self>) -> Self {
        let dda_window = bridge.read_snapshot().desktop_refraction;
        Self {
            bridge,
            focus: cx.focus_handle(),
            motion: PanelMotion::default(),
            feedback: HashMap::new(),
            pressed: None,
            card_rect: Box4::default(),
            dda_window,
            dda_glass: ui_v2::SidecarDdaGlass::default(),
            window_shadow: oly_ui::window_shadow::WindowShadow::new(),
            was_active: false,
            configured: false,
            cursor: None,
            hits: Vec::new(),
            started: Instant::now(),
            last_ms: 0.0,
        }
    }

    pub fn window_size(desktop_open: bool) -> (f32, f32) {
        Self::window_size_for(desktop_open, false, true)
    }

    pub fn window_size_for(desktop_open: bool, show_bar_row: bool, dda: bool) -> (f32, f32) {
        let mut card_h = 213.0;
        if desktop_open {
            card_h += 36.0;
        }
        if show_bar_row {
            card_h += 36.0;
        }
        if dda {
            (
                TRAY_MENU_CARD_W + TRAY_PAD_X * 2.0,
                card_h + TRAY_PAD_TOP + TRAY_PAD_BOT,
            )
        } else {
            (TRAY_MENU_CARD_W, card_h)
        }
    }
}

impl Render for TrayMenuPopover {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let just_configured = !self.configured;
        if !self.configured {
            window.focus(&self.focus, cx);
            if let Some(hwnd) = win32_window::hwnd_from_window(window) {
                self.configured = true;
                let dda_win = self.dda_window;
                window.defer(cx, move |_, _| {
                    if dda_win {
                        win32_window::configure_desktop_overlay(hwnd);
                    } else {
                        win32_window::configure_blurred_popover(hwnd);
                    }
                });
            }
        }
        if window.is_window_active() {
            self.was_active = true;
        } else if self.was_active {
            window.remove_window();
            return div().into_any_element();
        }
        if !win32_window::is_left_mouse_down() {
            self.pressed = None;
        }

        let now = self.started.elapsed().as_secs_f64() * 1000.0;
        let dt = (now - self.last_ms).clamp(1.0, 80.0);
        self.last_ms = now;
        self.motion.step(true, dt);

        let snap = self.bridge.read_snapshot();
        let vp = window.viewport_size();
        let win_w = f32::from(vp.width).max(1.0);
        let win_h = f32::from(vp.height).max(1.0);

        let (pad_x, pad_top, pad_bot) = if self.dda_window {
            (TRAY_PAD_X, TRAY_PAD_TOP, TRAY_PAD_BOT)
        } else {
            (0.0, 0.0, 0.0)
        };
        let card_w = (win_w - pad_x * 2.0).max(120.0);
        let card_h = (win_h - pad_top - pad_bot).max(100.0);
        let card = Box4::new(pad_x, pad_top, card_w, card_h);
        self.card_rect = card;

        let row_x = card.x + 6.0;
        let row_w = (card.w - 12.0).max(40.0);
        let row_h = 35.0_f32;
        let r_show = Box4::new(row_x, card.y + 8.0, row_w, row_h);
        let r_desk = Box4::new(row_x, card.y + 44.0, row_w, row_h);
        let r_lock = snap
            .desktop_open
            .then(|| Box4::new(row_x, card.y + 80.0, row_w, row_h));
        let wall_y = if snap.desktop_open {
            card.y + 116.0
        } else {
            card.y + 80.0
        };
        let r_wall = Box4::new(row_x, wall_y, row_w, row_h);
        let r_show_bar = (snap.wallpaper_open && snap.wallpaper_bar_hidden)
            .then(|| Box4::new(row_x, r_wall.bottom() + 1.0, row_w, row_h));
        let div1_y = r_show_bar.unwrap_or(r_wall).bottom() + 4.0;
        let r_settings = Box4::new(row_x, div1_y + 6.0, row_w, row_h);
        let div2_y = r_settings.bottom() + 4.0;
        let r_quit = Box4::new(row_x, div2_y + 6.0, row_w, row_h);

        let mut hits = vec![
            (TrayAction::ShowMain, r_show),
            (TrayAction::ToggleDesktopLyrics, r_desk),
        ];
        if let Some(rl) = r_lock {
            hits.push((TrayAction::ToggleDesktopLock, rl));
        }
        hits.push((TrayAction::ToggleWallpaper, r_wall));
        if let Some(rsb) = r_show_bar {
            hits.push((TrayAction::ShowWallpaperBar, rsb));
        }
        hits.push((TrayAction::OpenSettings, r_settings));
        hits.push((TrayAction::Quit, r_quit));
        self.hits = hits.clone();

        let mut fb_pending = false;
        for (act, rect) in &hits {
            let hot = self.cursor.is_some_and(|(mx, my)| rect.contains(mx, my));
            let held = self.pressed == Some(*act);
            let fb = self.feedback.entry(*act).or_default();
            fb_pending |= fb.step(hot, held, dt);
        }

        let fb_map = self.feedback.clone();
        let surf_a = self.motion.surface_alpha();
        let cont_a = self.motion.content_alpha();
        let accent_hex = snap.accent_hex;
        let theme_ui = snap.theme_mode.to_ui();
        let menu_r = ui_v2::TRAY_MENU_RADIUS;
        if !self.dda_window {
            window.set_backdrop_corner_radius(menu_r);
            if let Some(hwnd) = win32_window::hwnd_from_window(window) {
                self.window_shadow.sync(
                    hwnd,
                    window.is_visible(),
                    menu_r,
                    window.scale_factor().max(1.0),
                );
            }
        }
        let dda_frame = self.dda_glass.prepare_popover(
            window,
            self.dda_window && snap.desktop_refraction,
            card,
            menu_r,
            oly_ui::glass::GlassRole::Popover,
            theme_ui,
            surf_a,
        );
        let animating = just_configured
            || self.motion.pending()
            || fb_pending
            || self.pressed.is_some();
        ui_v2::SidecarDdaGlass::schedule_popover_refresh(
            window,
            cx,
            animating,
            snap.desktop_refraction,
            dda_frame.as_ref(),
            Some(std::time::Duration::from_millis(120)),
            |v| &mut v.dda_glass,
            &mut self.dda_glass,
        );

        div()
            .size_full()
            .track_focus(&self.focus)
            .bg(gpui::transparent_black())
            .on_key_down(cx.listener(|_this, ev: &KeyDownEvent, window, cx| {
                if ev.keystroke.key.as_str() == "escape" {
                    window.remove_window();
                    cx.stop_propagation();
                }
            }))
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
                this.cursor = Some((x, y));
                cx.notify();
            }))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseDownEvent, _, cx| {
                    let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
                    this.cursor = Some((x, y));
                    let hit = this
                        .hits
                        .iter()
                        .find(|(_, r)| r.contains(x, y))
                        .map(|(a, _)| *a);
                    this.pressed = hit;
                    cx.notify();
                }),
            )
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, ev: &MouseUpEvent, window, cx| {
                    let (x, y) = (f32::from(ev.position.x), f32::from(ev.position.y));
                    let pressed = this.pressed.take();
                    let cur = this
                        .hits
                        .iter()
                        .find(|(_, r)| r.contains(x, y))
                        .map(|(a, _)| *a);
                    if pressed.is_some() && cur == pressed {
                        if let Some(act) = pressed {
                            this.bridge.push_action(act);
                            if act != TrayAction::ToggleDesktopLock {
                                window.remove_window();
                            }
                        }
                    }
                    cx.notify();
                }),
            )
            .child(
                canvas(
                    |_, _, _| (),
                    move |_, _, window, cx| {
                        chrome::with_theme_mode(theme_ui, || {
                            if let Some(frame) = dda_frame {
                                ui_v2::paint_sidecar_dda_glass(window, frame);
                            } else {
                                ui_v2::paint_dwm_surface(
                                    window,
                                    card,
                                    menu_r,
                                    oly_ui::glass::GlassRole::Popover,
                                    theme_ui,
                                    surf_a,
                                );
                            }

                            let paint_row = |window: &mut Window,
                                             cx: &mut App,
                                             act: TrayAction,
                                             r: Box4,
                                             icon: Icon,
                                             label: &str,
                                             checked: bool,
                                             danger: bool| {
                                let f = fb_map.get(&act).copied().unwrap_or_default();
                                chrome::paint_menu_row(
                                    window,
                                    r,
                                    label,
                                    f,
                                    accent_hex,
                                    cont_a,
                                    chrome::MenuRowStyle {
                                        radius: 10.0,
                                        font_size: 12.5,
                                        icon_size: 16.0,
                                        icon_inset: card.x + 14.0 - r.x,
                                        label_inset: card.x + 38.0 - r.x,
                                        interactive: true,
                                        selected: false,
                                        danger,
                                        trailing: if checked {
                                            chrome::MenuRowTrailing::Checkmark
                                        } else {
                                            chrome::MenuRowTrailing::None
                                        },
                                    },
                                    |window, icon_r, icon_col| {
                                        icons::paint(window, cx, icon, icon_r, icon_col);
                                    },
                                );
                            };

                            paint_row(window, cx, TrayAction::ShowMain, r_show, Icon::CoverExpand, "显示界面", false, false);
                            paint_row(window, cx, TrayAction::ToggleDesktopLyrics, r_desk, Icon::DesktopLyrics, "桌面歌词", snap.desktop_open, false);

                            if let Some(rl) = r_lock {
                                paint_row(
                                    window,
                                    cx,
                                    TrayAction::ToggleDesktopLock,
                                    rl,
                                    if snap.desktop_locked { Icon::Lock } else { Icon::Unlock },
                                    "锁定歌词",
                                    snap.desktop_locked,
                                    false,
                                );
                            }

                            paint_row(
                                window,
                                cx,
                                TrayAction::ToggleWallpaper,
                                r_wall,
                                Icon::Wallpaper,
                                "桌面壁纸",
                                snap.wallpaper_open,
                                false,
                            );
                            if let Some(rsb) = r_show_bar {
                                paint_row(
                                    window,
                                    cx,
                                    TrayAction::ShowWallpaperBar,
                                    rsb,
                                    Icon::Eye,
                                    "显示浮条",
                                    false,
                                    false,
                                );
                            }
                            paint_row(window, cx, TrayAction::OpenSettings, r_settings, Icon::Settings, "设置", false, false);
                            paint_row(window, cx, TrayAction::Quit, r_quit, Icon::Close, "退出", false, true);

                            for dy in [div1_y, div2_y] {
                                chrome::paint_menu_divider(
                                    window,
                                    card.x + 10.0,
                                    dy,
                                    (card.w - 20.0).max(20.0),
                                    cont_a,
                                );
                            }
                        });
                    },
                )
                .size_full(),
            )
            .into_any_element()
    }
}
