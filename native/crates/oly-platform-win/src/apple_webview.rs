//! Native WebView2 popup window for official Apple Music sign-in.
//!
//! Opens `https://music.apple.com/login` inside the system's pre-installed
//! Microsoft Edge WebView2 Runtime (statically linked loader, zero extra DLLs),
//! polls the `media-user-token` cookie once the user signs in, and closes
//! automatically. OverLyrics never sees or handles the user's Apple ID password.

#![allow(unsafe_code)]

use std::path::{Path, PathBuf};
use std::sync::mpsc;

/// Error sentinel returned when Edge WebView2 Runtime is missing so the caller
/// can gracefully fall back to the manual token paste dialog.
pub const ERR_WEBVIEW2_UNAVAILABLE: &str = "WEBVIEW2_UNAVAILABLE";

fn default_webview_dir() -> PathBuf {
    std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("APPDATA"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir)
        .join("OverLyrics")
        .join("webview2-apple")
}

/// Clears the persisted WebView2 Apple Music session directory at `dir`.
pub fn clear_webview_session_at(dir: &Path) {
    let _ = std::fs::remove_dir_all(dir);
}

/// Clears the persisted WebView2 Apple Music session directory on logout so
/// subsequent logins prompt for a fresh sign-in instead of reusing old cookies.
pub fn clear_webview_session() {
    clear_webview_session_at(&default_webview_dir());
}

/// Spawns a dedicated STA thread hosting a WebView2 login popup with an explicit
/// user data directory and returns a receiver yielding `Ok(media_user_token)` or `Err(reason)`.
pub fn start_apple_music_login_at(user_data_dir: PathBuf) -> mpsc::Receiver<Result<String, String>> {
    let (tx, rx) = mpsc::channel();
    let _ = std::thread::Builder::new()
        .name("oly-apple-login".into())
        .spawn(move || {
            let res = run_login_window_blocking(user_data_dir);
            let _ = tx.send(res);
        });
    rx
}

/// Spawns a dedicated STA thread hosting a WebView2 login popup and returns a
/// receiver that yields either `Ok(media_user_token)` or `Err(reason)`.
pub fn start_apple_music_login() -> mpsc::Receiver<Result<String, String>> {
    start_apple_music_login_at(default_webview_dir())
}

#[cfg(not(target_os = "windows"))]
fn run_login_window_blocking(_user_data_dir: PathBuf) -> Result<String, String> {
    Err(ERR_WEBVIEW2_UNAVAILABLE.into())
}

#[cfg(target_os = "windows")]
fn run_login_window_blocking(user_data_dir: PathBuf) -> Result<String, String> {
    use std::cell::RefCell;
    use std::rc::Rc;

    use webview2_com::Microsoft::Web::WebView2::Win32::{
        CreateCoreWebView2EnvironmentWithOptions, ICoreWebView2, ICoreWebView2_2,
        ICoreWebView2Controller, ICoreWebView2CookieList, ICoreWebView2Environment,
    };
    use webview2_com::{
        CreateCoreWebView2ControllerCompletedHandler,
        CreateCoreWebView2EnvironmentCompletedHandler, GetCookiesCompletedHandler,
        pwstr_from_str, take_pwstr,
    };
    use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, RECT, WPARAM};
    use windows::Win32::Graphics::Gdi::{COLOR_WINDOW, HBRUSH};
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, CoUninitialize};
    use windows::Win32::System::LibraryLoader::GetModuleHandleW;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GetClientRect,
        GetMessageW, GetSystemMetrics, KillTimer, MSG, PostMessageW, PostQuitMessage,
        RegisterClassW, SM_CXSCREEN, SM_CYSCREEN, SW_SHOW, SetTimer, ShowWindow, TranslateMessage,
        WM_CLOSE, WM_DESTROY, WM_SIZE, WM_TIMER, WNDCLASSW, WS_OVERLAPPEDWINDOW, WS_VISIBLE,
    };
    use windows::core::{Interface, PCWSTR, PWSTR, w};

    struct LoginState {
        controller: Option<ICoreWebView2Controller>,
        webview: Option<ICoreWebView2>,
        result: Option<Result<String, String>>,
        polling: bool,
        closed: bool,
    }

    thread_local! {
        static LOGIN_STATE: RefCell<Option<Rc<RefCell<LoginState>>>> = const { RefCell::new(None) };
    }

    const POLL_TIMER_ID: usize = 101;
    const WIN_W: i32 = 520;
    const WIN_H: i32 = 680;

    unsafe extern "system" fn login_wnd_proc(
        hwnd: HWND,
        msg: u32,
        wparam: WPARAM,
        lparam: LPARAM,
    ) -> LRESULT {
        match msg {
            WM_SIZE => {
                LOGIN_STATE.with(|cell| {
                    if let Some(st) = cell.borrow().as_ref() {
                        if let Some(ctrl) = st.borrow().controller.as_ref() {
                            let mut rc = RECT::default();
                            if unsafe { GetClientRect(hwnd, &mut rc) }.is_ok() {
                                let _ = unsafe { ctrl.SetBounds(rc) };
                            }
                        }
                    }
                });
                LRESULT(0)
            }
            WM_TIMER if wparam.0 == POLL_TIMER_ID => {
                LOGIN_STATE.with(|cell| {
                    let Some(st_rc) = cell.borrow().as_ref().cloned() else {
                        return;
                    };
                    let wv2: Option<ICoreWebView2_2> = {
                        let mut st = st_rc.borrow_mut();
                        if st.result.is_some() || st.polling {
                            return;
                        }
                        st.polling = true;
                        st.webview.as_ref().and_then(|w| w.cast::<ICoreWebView2_2>().ok())
                    };
                    let Some(wv2) = wv2 else {
                        st_rc.borrow_mut().polling = false;
                        return;
                    };
                    let Ok(cookie_mgr) = (unsafe { wv2.CookieManager() }) else {
                        st_rc.borrow_mut().polling = false;
                        return;
                    };
                    let st_done = st_rc.clone();
                    let hwnd_raw = hwnd.0 as isize;
                    let handler = GetCookiesCompletedHandler::create(Box::new(
                        move |_hr, list: Option<ICoreWebView2CookieList>| {
                            let mut found_token: Option<String> = None;
                            if let Some(list) = list {
                                let mut count = 0u32;
                                if unsafe { list.Count(&mut count) }.is_ok() {
                                    for i in 0..count {
                                        if let Ok(cookie) = unsafe { list.GetValueAtIndex(i) } {
                                            let mut name_ptr = PWSTR::null();
                                            let mut val_ptr = PWSTR::null();
                                            let got_name = unsafe { cookie.Name(&mut name_ptr) }.is_ok();
                                            let got_val = got_name
                                                && unsafe { cookie.Value(&mut val_ptr) }.is_ok();
                                            let name = if !name_ptr.is_null() {
                                                take_pwstr(name_ptr)
                                            } else {
                                                String::new()
                                            };
                                            let val = if !val_ptr.is_null() {
                                                take_pwstr(val_ptr)
                                            } else {
                                                String::new()
                                            };
                                            if got_val
                                                && name == "media-user-token"
                                                && val.trim().len() >= 32
                                            {
                                                found_token = Some(val.trim().to_string());
                                                break;
                                            }
                                        }
                                    }
                                }
                            }
                            let mut st = st_done.borrow_mut();
                            st.polling = false;
                            if !st.closed {
                                if let Some(token) = found_token {
                                    st.result = Some(Ok(token));
                                    unsafe {
                                        let _ = PostMessageW(
                                            Some(HWND(hwnd_raw as *mut core::ffi::c_void)),
                                            WM_CLOSE,
                                            WPARAM(0),
                                            LPARAM(0),
                                        );
                                    }
                                }
                            }
                            Ok(())
                        },
                    ));
                    let uri = pwstr_from_str("https://music.apple.com");
                    if unsafe { cookie_mgr.GetCookies(uri, &handler) }.is_err() {
                        st_rc.borrow_mut().polling = false;
                    }
                    let _ = take_pwstr(uri);
                });
                LRESULT(0)
            }
            WM_CLOSE => {
                LOGIN_STATE.with(|cell| {
                    if let Some(st) = cell.borrow().as_ref() {
                        st.borrow_mut().closed = true;
                    }
                });
                unsafe {
                    let _ = KillTimer(Some(hwnd), POLL_TIMER_ID);
                    let _ = DestroyWindow(hwnd);
                }
                LRESULT(0)
            }
            WM_DESTROY => {
                LOGIN_STATE.with(|cell| {
                    if let Some(st) = cell.borrow().as_ref() {
                        let mut st = st.borrow_mut();
                        st.closed = true;
                        st.webview = None;
                        st.controller = None;
                    }
                });
                unsafe { PostQuitMessage(0) };
                LRESULT(0)
            }
            _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
        }
    }

    let owns_com = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) }.is_ok();

    let state = Rc::new(RefCell::new(LoginState {
        controller: None,
        webview: None,
        result: None,
        polling: false,
        closed: false,
    }));
    LOGIN_STATE.with(|cell| *cell.borrow_mut() = Some(state.clone()));

    let hinst = unsafe { GetModuleHandleW(None).unwrap_or_default() };
    let class_name = w!("OverLyricsAppleLoginWindow");
    let wc = WNDCLASSW {
        lpfnWndProc: Some(login_wnd_proc),
        hInstance: hinst.into(),
        lpszClassName: class_name,
        hbrBackground: HBRUSH((COLOR_WINDOW.0 + 1) as *mut core::ffi::c_void),
        ..Default::default()
    };
    unsafe {
        let _ = RegisterClassW(&wc);
    }

    let sx = unsafe { GetSystemMetrics(SM_CXSCREEN) };
    let sy = unsafe { GetSystemMetrics(SM_CYSCREEN) };
    let x = ((sx - WIN_W) / 2).max(40);
    let y = ((sy - WIN_H) / 2).max(40);

    let hwnd = match unsafe {
        CreateWindowExW(
            Default::default(),
            class_name,
            w!("登录 Apple Music · OverLyrics"),
            WS_OVERLAPPEDWINDOW | WS_VISIBLE,
            x,
            y,
            WIN_W,
            WIN_H,
            None,
            None,
            Some(hinst.into()),
            None,
        )
    } {
        Ok(h) => h,
        Err(e) => {
            LOGIN_STATE.with(|cell| *cell.borrow_mut() = None);
            if owns_com {
                unsafe { CoUninitialize() };
            }
            return Err(format!("创建登录窗口失败: {e}"));
        }
    };

    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOW);
        let _ = SetTimer(Some(hwnd), POLL_TIMER_ID, 800, None);
    }

    let _ = std::fs::create_dir_all(&user_data_dir);
    let user_data_w = pwstr_from_str(&user_data_dir.to_string_lossy());

    let state_env = state.clone();
    let hwnd_raw = hwnd.0 as isize;
    let env_handler = CreateCoreWebView2EnvironmentCompletedHandler::create(Box::new(
        move |hr, env: Option<ICoreWebView2Environment>| {
            if state_env.borrow().closed {
                return Ok(());
            }
            let Some(env) = env.filter(|_| hr.is_ok()) else {
                state_env.borrow_mut().result = Some(Err(ERR_WEBVIEW2_UNAVAILABLE.into()));
                unsafe {
                    let _ = PostMessageW(
                        Some(HWND(hwnd_raw as *mut core::ffi::c_void)),
                        WM_CLOSE,
                        WPARAM(0),
                        LPARAM(0),
                    );
                }
                return Ok(());
            };
            let state_ctrl = state_env.clone();
            let ctrl_handler = CreateCoreWebView2ControllerCompletedHandler::create(Box::new(
                move |hr, ctrl: Option<ICoreWebView2Controller>| {
                    if state_ctrl.borrow().closed {
                        return Ok(());
                    }
                    let Some(ctrl) = ctrl.filter(|_| hr.is_ok()) else {
                        state_ctrl.borrow_mut().result = Some(Err(ERR_WEBVIEW2_UNAVAILABLE.into()));
                        unsafe {
                            let _ = PostMessageW(
                                Some(HWND(hwnd_raw as *mut core::ffi::c_void)),
                                WM_CLOSE,
                                WPARAM(0),
                                LPARAM(0),
                            );
                        }
                        return Ok(());
                    };
                    let h = HWND(hwnd_raw as *mut core::ffi::c_void);
                    let mut rc = RECT::default();
                    if unsafe { GetClientRect(h, &mut rc) }.is_ok() {
                        let _ = unsafe { ctrl.SetBounds(rc) };
                    }
                    let _ = unsafe { ctrl.SetIsVisible(true) };
                    if let Ok(wv) = unsafe { ctrl.CoreWebView2() } {
                        let url = pwstr_from_str("https://music.apple.com/login");
                        let _ = unsafe { wv.Navigate(url) };
                        let _ = take_pwstr(url);
                        let mut st = state_ctrl.borrow_mut();
                        st.webview = Some(wv);
                        st.controller = Some(ctrl);
                    }
                    Ok(())
                },
            ));
            let wv_hwnd = HWND(hwnd_raw as *mut core::ffi::c_void);
            let _ = unsafe { env.CreateCoreWebView2Controller(wv_hwnd, &ctrl_handler) };
            Ok(())
        },
    ));

    let env_res = unsafe {
        CreateCoreWebView2EnvironmentWithOptions(
            PCWSTR::null(),
            user_data_w,
            None,
            &env_handler,
        )
    };
    let _ = take_pwstr(user_data_w);
    if env_res.is_err() {
        unsafe {
            let _ = KillTimer(Some(hwnd), POLL_TIMER_ID);
            let _ = DestroyWindow(hwnd);
        }
        LOGIN_STATE.with(|cell| *cell.borrow_mut() = None);
        if owns_com {
            unsafe { CoUninitialize() };
        }
        return Err(ERR_WEBVIEW2_UNAVAILABLE.into());
    }

    let mut msg = MSG::default();
    while unsafe { GetMessageW(&mut msg, None, 0, 0) }.0 > 0 {
        unsafe {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }

    let out = state
        .borrow_mut()
        .result
        .take()
        .unwrap_or_else(|| Err("已取消登录".into()));
    state.borrow_mut().webview = None;
    state.borrow_mut().controller = None;
    LOGIN_STATE.with(|cell| *cell.borrow_mut() = None);
    if owns_com {
        unsafe { CoUninitialize() };
    }
    out
}
