//! Native Windows HTTP via WinHTTP (`winhttp.dll`), used exclusively by background workers.
//! Zero `reqwest`/`tokio`/`hyper`/`rustls`/`ring` footprint; uses OS Schannel TLS,
//! system proxy settings, HTTP/2, and native gzip/deflate decompression.

use oly_contracts::net::{
    DEFAULT_UA, HttpError, HttpRequest, HttpResponse, MIN_MOTION_ASSET_BYTES, Transport,
};
use std::{
    fs::File,
    io::Write,
    path::Path,
    sync::{Mutex, OnceLock},
};

const MAX_BODY: u64 = 8 * 1024 * 1024;
const MAX_MOTION_MP4: u64 = 64 * 1024 * 1024;
const MAX_UPDATE_EXE: u64 = 128 * 1024 * 1024;
const CONNECT_TIMEOUT_MS: i32 = 10_000;
const MAX_REDIRECTS: u32 = 8;

#[derive(Default)]
pub struct NativeHttp;

static UPDATE_PROXY: Mutex<String> = Mutex::new(String::new());

/// Configures an optional proxy URL (e.g. `http://127.0.0.1:7890`) used by the
/// self-updater endpoints. Pass an empty string to use system defaults.
pub fn set_update_proxy(proxy_url: &str) {
    let trimmed = proxy_url.trim().to_string();
    *UPDATE_PROXY.lock().unwrap_or_else(|e| e.into_inner()) = trimmed;
}

#[derive(Debug, PartialEq, Eq)]
struct ParsedUrl {
    https: bool,
    host: String,
    port: u16,
    target: String,
}

fn parse_url(raw: &str) -> Result<ParsedUrl, String> {
    let (https, rest) = if let Some(r) = raw.strip_prefix("https://") {
        (true, r)
    } else if let Some(r) = raw.strip_prefix("http://") {
        (false, r)
    } else {
        return Err("unsupported URL".into());
    };
    let rest = rest.split('#').next().unwrap_or(rest);
    let (authority, target) = match rest.find(['/', '?']) {
        Some(idx) => {
            let auth = &rest[..idx];
            let tail = &rest[idx..];
            if tail.starts_with('?') {
                (auth, format!("/{tail}"))
            } else {
                (auth, tail.to_string())
            }
        }
        None => (rest, "/".to_string()),
    };
    if authority.is_empty() || authority.contains('@') {
        return Err("unsupported URL".into());
    }
    let default_port = if https { 443 } else { 80 };
    let (host, port) = if let Some(after_open) = authority.strip_prefix('[') {
        let Some(close) = after_open.find(']') else {
            return Err("invalid IPv6 host".into());
        };
        let host = after_open[..close].to_string();
        let tail = &after_open[close + 1..];
        let port = if tail.is_empty() {
            default_port
        } else if let Some(p) = tail.strip_prefix(':') {
            p.parse::<u16>().map_err(|_| "invalid port".to_string())?
        } else {
            return Err("invalid host".into());
        };
        (host, port)
    } else if let Some((h, p)) = authority.rsplit_once(':') {
        let port = p.parse::<u16>().map_err(|_| "invalid port".to_string())?;
        (h.to_string(), port)
    } else {
        (authority.to_string(), default_port)
    };
    if host.is_empty() {
        return Err("empty host".into());
    }
    Ok(ParsedUrl {
        https,
        host,
        port,
        target,
    })
}

fn normalize_proxy(raw: &str) -> Result<String, String> {
    let s = raw.trim().trim_end_matches('/');
    if s.is_empty() {
        return Ok(String::new());
    }
    let stripped = s
        .strip_prefix("http://")
        .or_else(|| s.strip_prefix("https://"))
        .unwrap_or(s);
    if stripped.is_empty() || stripped.contains('@') || stripped.contains('/') {
        return Err(format!("代理地址无效：{raw}"));
    }
    Ok(stripped.to_string())
}

pub fn has_ftyp_box(header: &[u8]) -> bool {
    header.windows(4).any(|w| w == b"ftyp")
}

#[cfg(windows)]
#[allow(unsafe_code)]
mod winhttp {
    use super::*;
    use std::ffi::c_void;
    use windows::Win32::Networking::WinHttp::{
        WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_ACCESS_TYPE_NAMED_PROXY,
        WINHTTP_DECOMPRESSION_FLAG_DEFLATE, WINHTTP_DECOMPRESSION_FLAG_GZIP, WINHTTP_FLAG_SECURE,
        WINHTTP_OPEN_REQUEST_FLAGS, WINHTTP_OPTION_DECOMPRESSION,
        WINHTTP_OPTION_ENABLE_HTTP_PROTOCOL, WINHTTP_OPTION_MAX_HTTP_AUTOMATIC_REDIRECTS,
        WINHTTP_OPTION_REDIRECT_POLICY, WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP,
        WINHTTP_PROTOCOL_FLAG_HTTP2, WINHTTP_QUERY_CONTENT_LENGTH, WINHTTP_QUERY_CONTENT_TYPE,
        WINHTTP_QUERY_FLAG_NUMBER, WINHTTP_QUERY_STATUS_CODE, WinHttpAddRequestHeaders,
        WinHttpCloseHandle, WinHttpConnect, WinHttpOpen, WinHttpOpenRequest,
        WinHttpQueryDataAvailable, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
        WinHttpSendRequest, WinHttpSetOption, WinHttpSetTimeouts,
    };
    use windows::core::{HSTRING, PCWSTR};

    const WINHTTP_ADDREQ_FLAG_ADD: u32 = 0x2000_0000;
    const WINHTTP_ADDREQ_FLAG_REPLACE: u32 = 0x8000_0000;
    const ERROR_WINHTTP_TIMEOUT: u32 = 12002;

    struct Handle(*mut c_void);
    // WinHTTP handles are safe to share across threads for concurrent requests.
    unsafe impl Send for Handle {}
    unsafe impl Sync for Handle {}

    impl Drop for Handle {
        fn drop(&mut self) {
            if !self.0.is_null() {
                unsafe {
                    let _ = WinHttpCloseHandle(self.0);
                }
            }
        }
    }

    fn last_error_code() -> u32 {
        std::io::Error::last_os_error().raw_os_error().unwrap_or(0) as u32
    }

    fn map_win_err(context: &str) -> HttpError {
        let code = last_error_code();
        if code == ERROR_WINHTTP_TIMEOUT {
            HttpError::Timeout
        } else {
            HttpError::Transport(format!("{context} (WinHTTP error {code})"))
        }
    }

    fn open_session(proxy: Option<&str>) -> Result<Handle, String> {
        let ua = HSTRING::from(DEFAULT_UA);
        let (access_type, proxy_h) = match proxy.filter(|s| !s.is_empty()) {
            Some(p) => (
                WINHTTP_ACCESS_TYPE_NAMED_PROXY,
                Some(HSTRING::from(normalize_proxy(p)?)),
            ),
            None => (WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, None),
        };
        let ptr = unsafe {
            WinHttpOpen(
                &ua,
                access_type,
                proxy_h.as_ref().map_or(PCWSTR::null(), |h| PCWSTR(h.as_ptr())),
                PCWSTR::null(),
                0,
            )
        };
        if ptr.is_null() {
            return Err(format!("WinHttpOpen failed ({})", last_error_code()));
        }
        let handle = Handle(ptr);
        unsafe {
            let decomp = WINHTTP_DECOMPRESSION_FLAG_GZIP | WINHTTP_DECOMPRESSION_FLAG_DEFLATE;
            let _ = WinHttpSetOption(
                Some(handle.0),
                WINHTTP_OPTION_DECOMPRESSION,
                Some(std::slice::from_raw_parts(
                    &decomp as *const u32 as *const u8,
                    std::mem::size_of::<u32>(),
                )),
            );
            let http2 = WINHTTP_PROTOCOL_FLAG_HTTP2;
            let _ = WinHttpSetOption(
                Some(handle.0),
                WINHTTP_OPTION_ENABLE_HTTP_PROTOCOL,
                Some(std::slice::from_raw_parts(
                    &http2 as *const u32 as *const u8,
                    std::mem::size_of::<u32>(),
                )),
            );
            let max_redir = MAX_REDIRECTS;
            let _ = WinHttpSetOption(
                Some(handle.0),
                WINHTTP_OPTION_MAX_HTTP_AUTOMATIC_REDIRECTS,
                Some(std::slice::from_raw_parts(
                    &max_redir as *const u32 as *const u8,
                    std::mem::size_of::<u32>(),
                )),
            );
            let redir_policy = WINHTTP_OPTION_REDIRECT_POLICY_DISALLOW_HTTPS_TO_HTTP;
            let _ = WinHttpSetOption(
                Some(handle.0),
                WINHTTP_OPTION_REDIRECT_POLICY,
                Some(std::slice::from_raw_parts(
                    &redir_policy as *const u32 as *const u8,
                    std::mem::size_of::<u32>(),
                )),
            );
        }
        Ok(handle)
    }

    static SHARED_SESSION: OnceLock<Result<Handle, String>> = OnceLock::new();

    fn shared_session() -> Result<&'static Handle, String> {
        SHARED_SESSION
            .get_or_init(|| open_session(None))
            .as_ref()
            .map_err(Clone::clone)
    }

    pub struct OpenResponse {
        _conn: Handle,
        req: Handle,
        pub status: u16,
        pub content_type: String,
        pub content_length: Option<u64>,
    }

    impl OpenResponse {
        pub fn read_chunk(&self, buf: &mut [u8]) -> Result<usize, HttpError> {
            let mut avail: u32 = 0;
            unsafe {
                WinHttpQueryDataAvailable(self.req.0, &mut avail)
                    .map_err(|_| map_win_err("WinHttpQueryDataAvailable"))?;
            }
            if avail == 0 {
                return Ok(0);
            }
            let want = (avail as usize).min(buf.len()) as u32;
            let mut read: u32 = 0;
            unsafe {
                WinHttpReadData(self.req.0, buf.as_mut_ptr() as *mut c_void, want, &mut read)
                    .map_err(|_| map_win_err("WinHttpReadData"))?;
            }
            Ok(read as usize)
        }
    }

    pub fn send_open(
        url_str: &str,
        method: &str,
        headers: &[(String, String)],
        body: Option<&[u8]>,
        timeout_ms: u64,
        proxy_override: Option<&str>,
    ) -> Result<OpenResponse, HttpError> {
        let parsed = parse_url(url_str).map_err(HttpError::Transport)?;
        let temp_session;
        let session = match proxy_override.filter(|s| !s.is_empty()) {
            Some(p) => {
                temp_session = open_session(Some(p)).map_err(HttpError::Transport)?;
                &temp_session
            }
            None => shared_session().map_err(HttpError::Transport)?,
        };
        let host_h = HSTRING::from(parsed.host.as_str());
        let conn_ptr = unsafe { WinHttpConnect(session.0, &host_h, parsed.port, 0) };
        if conn_ptr.is_null() {
            return Err(map_win_err("WinHttpConnect"));
        }
        let conn = Handle(conn_ptr);

        let method_h = HSTRING::from(method);
        let target_h = HSTRING::from(parsed.target.as_str());
        let flags = if parsed.https {
            WINHTTP_FLAG_SECURE
        } else {
            WINHTTP_OPEN_REQUEST_FLAGS(0)
        };
        let req_ptr = unsafe {
            WinHttpOpenRequest(
                conn.0,
                &method_h,
                &target_h,
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                flags,
            )
        };
        if req_ptr.is_null() {
            return Err(map_win_err("WinHttpOpenRequest"));
        }
        let req = Handle(req_ptr);

        let t_ms = timeout_ms.clamp(1, i32::MAX as u64) as i32;
        let connect_ms = CONNECT_TIMEOUT_MS.min(t_ms);
        unsafe {
            let _ = WinHttpSetTimeouts(req.0, connect_ms, connect_ms, t_ms, t_ms);
        }

        let mut skip_accept_encoding = false;
        let mut header_block = String::new();
        for (k, v) in headers {
            if k.eq_ignore_ascii_case("accept-encoding") {
                skip_accept_encoding = true;
                continue;
            }
            header_block.push_str(k);
            header_block.push_str(": ");
            header_block.push_str(v);
            header_block.push_str("\r\n");
        }
        let _ = skip_accept_encoding;
        if !header_block.is_empty() {
            let hdrs_h = HSTRING::from(header_block.as_str());
            unsafe {
                WinHttpAddRequestHeaders(
                    req.0,
                    &hdrs_h,
                    WINHTTP_ADDREQ_FLAG_ADD | WINHTTP_ADDREQ_FLAG_REPLACE,
                )
                .map_err(|_| map_win_err("WinHttpAddRequestHeaders"))?;
            }
        }

        let (body_ptr, body_len) = match body {
            Some(b) if !b.is_empty() => (Some(b.as_ptr() as *const c_void), b.len() as u32),
            _ => (None, 0),
        };
        unsafe {
            WinHttpSendRequest(req.0, None, body_ptr, body_len, body_len, 0)
                .map_err(|_| map_win_err("WinHttpSendRequest"))?;
            WinHttpReceiveResponse(req.0, std::ptr::null_mut())
                .map_err(|_| map_win_err("WinHttpReceiveResponse"))?;
        }

        let mut status_code: u32 = 0;
        let mut status_len = std::mem::size_of::<u32>() as u32;
        unsafe {
            WinHttpQueryHeaders(
                req.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some(&mut status_code as *mut u32 as *mut c_void),
                &mut status_len,
                std::ptr::null_mut(),
            )
            .map_err(|_| map_win_err("WinHttpQueryHeaders(status)"))?;
        }

        let content_type = query_header_string(req.0, WINHTTP_QUERY_CONTENT_TYPE).unwrap_or_default();
        let content_length = query_header_string(req.0, WINHTTP_QUERY_CONTENT_LENGTH)
            .and_then(|s| s.trim().parse::<u64>().ok());

        Ok(OpenResponse {
            _conn: conn,
            req,
            status: status_code as u16,
            content_type,
            content_length,
        })
    }

    fn query_header_string(req: *mut c_void, info_level: u32) -> Option<String> {
        let mut byte_len: u32 = 0;
        let _ = unsafe {
            WinHttpQueryHeaders(
                req,
                info_level,
                PCWSTR::null(),
                None,
                &mut byte_len,
                std::ptr::null_mut(),
            )
        };
        if byte_len == 0 || byte_len > 16 * 1024 {
            return None;
        }
        let mut buf = vec![0u16; (byte_len as usize + 1) / 2];
        unsafe {
            WinHttpQueryHeaders(
                req,
                info_level,
                PCWSTR::null(),
                Some(buf.as_mut_ptr() as *mut c_void),
                &mut byte_len,
                std::ptr::null_mut(),
            )
            .ok()?;
        }
        let chars = (byte_len as usize) / 2;
        let slice = &buf[..chars.min(buf.len())];
        let end = slice.iter().position(|&c| c == 0).unwrap_or(slice.len());
        Some(String::from_utf16_lossy(&slice[..end]))
    }
}

fn current_update_proxy() -> Option<String> {
    let p = UPDATE_PROXY.lock().unwrap_or_else(|e| e.into_inner()).clone();
    (!p.is_empty()).then_some(p)
}

fn http_err_to_string(e: HttpError) -> String {
    match e {
        HttpError::Timeout => "request timed out".into(),
        HttpError::Transport(s) | HttpError::Json(s) => s,
        HttpError::Status(code) => format!("HTTP {code}"),
    }
}

/// Atomically downloads an Apple Music motion MP4 into `dest`, validating
/// size and `ftyp` header so half-written/corrupt files never reach the cache.
#[cfg(windows)]
pub fn download_motion_mp4(url: &str, dest: &Path, timeout_ms: u64) -> Result<u64, String> {
    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let resp = winhttp::send_open(url, "GET", &[], None, timeout_ms, None)
        .map_err(http_err_to_string)?;
    if !(200..300).contains(&resp.status) {
        return Err(format!("HTTP {}", resp.status));
    }
    let tmp = dest.with_extension("mp4.part");
    let write_result = (|| -> Result<u64, String> {
        let mut file = File::create(&tmp).map_err(|e| e.to_string())?;
        let mut buf = [0u8; 16 * 1024];
        let mut head = Vec::with_capacity(64);
        let mut total: u64 = 0;
        loop {
            let n = resp.read_chunk(&mut buf).map_err(http_err_to_string)?;
            if n == 0 {
                break;
            }
            if head.len() < 64 {
                let take = (64 - head.len()).min(n);
                head.extend_from_slice(&buf[..take]);
            }
            total += n as u64;
            if total > MAX_MOTION_MP4 {
                return Err("motion mp4 exceeds 64 MiB".into());
            }
            file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
        }
        if total < MIN_MOTION_ASSET_BYTES || !has_ftyp_box(&head) {
            return Err(format!("invalid motion mp4 ({total} bytes)"));
        }
        file.flush().map_err(|e| e.to_string())?;
        drop(file);
        std::fs::rename(&tmp, dest).map_err(|e| e.to_string())?;
        Ok(total)
    })();
    if write_result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    write_result
}

/// Performs a bounded HTTPS/HTTP GET and returns the UTF-8 body.
#[cfg(windows)]
pub fn get_text(url: &str, headers: &[(&str, &str)], timeout_ms: u64) -> Result<String, String> {
    let hdrs: Vec<(String, String)> = headers
        .iter()
        .map(|&(k, v)| (k.to_string(), v.to_string()))
        .collect();
    let proxy = current_update_proxy();
    let resp = winhttp::send_open(url, "GET", &hdrs, None, timeout_ms, proxy.as_deref())
        .map_err(http_err_to_string)?;
    if !(200..300).contains(&resp.status) {
        return Err(format!("HTTP {}", resp.status));
    }
    let mut bytes = Vec::new();
    let mut buf = [0u8; 16 * 1024];
    loop {
        let n = resp.read_chunk(&mut buf).map_err(http_err_to_string)?;
        if n == 0 {
            break;
        }
        if bytes.len() as u64 + n as u64 > MAX_BODY {
            return Err("response too large".into());
        }
        bytes.extend_from_slice(&buf[..n]);
    }
    String::from_utf8(bytes).map_err(|e| e.to_string())
}

/// Downloads a Windows PE executable into `dest`, verifying the `MZ` header
/// and an optional lowercase/uppercase hex SHA-256 digest before atomically
/// moving it into place.
#[cfg(windows)]
pub fn download_exe_verified(
    url: &str,
    dest: &Path,
    expected_sha256: Option<&str>,
    timeout_ms: u64,
) -> Result<u64, String> {
    download_exe_verified_with_progress(url, dest, expected_sha256, timeout_ms, |_, _| {})
}

#[cfg(windows)]
pub fn download_exe_verified_with_progress(
    url: &str,
    dest: &Path,
    expected_sha256: Option<&str>,
    timeout_ms: u64,
    mut on_progress: impl FnMut(u64, Option<u64>),
) -> Result<u64, String> {
    use sha2::{Digest, Sha256};

    if let Some(parent) = dest.parent() {
        std::fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let proxy = current_update_proxy();
    let resp = winhttp::send_open(url, "GET", &[], None, timeout_ms, proxy.as_deref())
        .map_err(http_err_to_string)?;
    if !(200..300).contains(&resp.status) {
        return Err(format!("HTTP {}", resp.status));
    }
    let content_length = resp.content_length;
    on_progress(0, content_length);
    let tmp = dest.with_extension("exe.part");
    let write_result = (|| -> Result<u64, String> {
        let mut file = File::create(&tmp).map_err(|e| e.to_string())?;
        let mut hasher = Sha256::new();
        let mut buf = [0u8; 32 * 1024];
        let mut head = [0u8; 2];
        let mut head_len = 0usize;
        let mut total: u64 = 0;
        loop {
            let n = resp.read_chunk(&mut buf).map_err(http_err_to_string)?;
            if n == 0 {
                break;
            }
            if head_len < 2 {
                let take = (2 - head_len).min(n);
                head[head_len..head_len + take].copy_from_slice(&buf[..take]);
                head_len += take;
            }
            total += n as u64;
            if total > MAX_UPDATE_EXE {
                return Err("安装包体积超出上限 (128 MiB)".into());
            }
            hasher.update(&buf[..n]);
            file.write_all(&buf[..n]).map_err(|e| e.to_string())?;
            on_progress(total, content_length);
        }
        if total < 64 * 1024 || head != *b"MZ" {
            return Err("下载文件不是有效的 Windows 可执行程序".into());
        }
        if let Some(expected) = expected_sha256.map(str::trim).filter(|s| !s.is_empty()) {
            let digest = hasher.finalize();
            let actual: String = digest.iter().map(|b| format!("{b:02x}")).collect();
            if !actual.eq_ignore_ascii_case(expected) {
                return Err("文件 SHA-256 校验失败，已中止更新".into());
            }
        }
        file.flush().map_err(|e| e.to_string())?;
        drop(file);
        std::fs::rename(&tmp, dest).map_err(|e| e.to_string())?;
        Ok(total)
    })();
    if write_result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    write_result
}

#[cfg(windows)]
impl Transport for NativeHttp {
    fn send(&self, req: &HttpRequest) -> Result<HttpResponse, HttpError> {
        let timeout_ms = req.timeout_ms.clamp(1, i32::MAX as u64);
        let timeout = std::time::Duration::from_millis(timeout_ms);
        let deadline = std::time::Instant::now() + timeout;
        let url = req.url.clone();
        let method = req.method.clone();
        let headers = req.headers.clone();
        let body_req = req.body.clone();
        // Enforce a true total deadline: synchronous WinHTTP timeouts are per-phase
        // and ignore sub-second values on stalled responses.
        let (tx, rx) = std::sync::mpsc::sync_channel(1);
        std::thread::spawn(move || {
            let res = (|| {
                let resp = winhttp::send_open(
                    &url,
                    &method,
                    &headers,
                    body_req.as_deref(),
                    timeout_ms,
                    None,
                )?;
                let mut body = Vec::new();
                let mut buf = [0u8; 16 * 1024];
                loop {
                    if std::time::Instant::now() >= deadline {
                        return Err(HttpError::Timeout);
                    }
                    let n = resp.read_chunk(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    if body.len() as u64 + n as u64 > MAX_BODY {
                        return Err(HttpError::Transport("response exceeds 8 MiB".into()));
                    }
                    body.extend_from_slice(&buf[..n]);
                }
                Ok(HttpResponse {
                    status: resp.status,
                    content_type: resp.content_type,
                    body,
                })
            })();
            let _ = tx.send(res);
        });
        match rx.recv_timeout(timeout) {
            Ok(res) => res,
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Err(HttpError::Timeout),
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => {
                Err(HttpError::Transport("http worker disconnected".into()))
            }
        }
    }
}

#[cfg(not(windows))]
pub fn download_motion_mp4(_url: &str, _dest: &Path, _timeout_ms: u64) -> Result<u64, String> {
    Err("WinHTTP is Windows-only".into())
}
#[cfg(not(windows))]
pub fn get_text(_url: &str, _headers: &[(&str, &str)], _timeout_ms: u64) -> Result<String, String> {
    Err("WinHTTP is Windows-only".into())
}
#[cfg(not(windows))]
pub fn download_exe_verified(
    _url: &str,
    _dest: &Path,
    _expected_sha256: Option<&str>,
    _timeout_ms: u64,
) -> Result<u64, String> {
    Err("WinHTTP is Windows-only".into())
}
#[cfg(not(windows))]
pub fn download_exe_verified_with_progress(
    _url: &str,
    _dest: &Path,
    _expected_sha256: Option<&str>,
    _timeout_ms: u64,
    _on_progress: impl FnMut(u64, Option<u64>),
) -> Result<u64, String> {
    Err("WinHTTP is Windows-only".into())
}
#[cfg(not(windows))]
impl Transport for NativeHttp {
    fn send(&self, _req: &HttpRequest) -> Result<HttpResponse, HttpError> {
        Err(HttpError::Transport("WinHTTP is Windows-only".into()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_url_handles_paths_ports_ipv6_and_rejects_userinfo() {
        let u = parse_url("https://c.y.qq.com/soso/fcgi-bin/client_search_cp?p=1&n=8#frag").unwrap();
        assert!(u.https);
        assert_eq!(u.host, "c.y.qq.com");
        assert_eq!(u.port, 443);
        assert_eq!(u.target, "/soso/fcgi-bin/client_search_cp?p=1&n=8");

        let v = parse_url("http://[::1]:8080/api").unwrap();
        assert!(!v.https);
        assert_eq!(v.host, "::1");
        assert_eq!(v.port, 8080);
        assert_eq!(v.target, "/api");

        assert!(parse_url("https://user:pass@example.com/").is_err());
        assert!(parse_url("ftp://example.com/file").is_err());
    }

    #[test]
    fn normalize_proxy_strips_scheme_and_rejects_invalid() {
        assert_eq!(normalize_proxy(" http://127.0.0.1:7890/ ").unwrap(), "127.0.0.1:7890");
        assert_eq!(normalize_proxy("127.0.0.1:7890").unwrap(), "127.0.0.1:7890");
        assert!(normalize_proxy("http://user:pass@127.0.0.1:7890").is_err());
    }
}
