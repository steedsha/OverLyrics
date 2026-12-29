//! Version check and single-executable self-updater.
//!
//! Update source order:
//! 1. Official website manifest (`https://overlyrics.steedsha.cn/latest.json`)
//! 2. GitHub Releases API fallback (`steedsha/OverLyrics`)
//!
//! When an update is installed, the new executable is downloaded to
//! `<exe_dir>/overlyrics.exe.new`, verified (Windows PE `MZ` header + optional
//! SHA-256), and swapped in by a hidden helper script once the current process
//! exits. The previous binary is backed up as `.old` and cleaned up on the next
//! launch. If the install directory is not writable or no portable `.exe` asset
//! is available, the user is guided to open the official website instead.

use std::path::{Path, PathBuf};
use std::sync::{
    Arc, Mutex, OnceLock,
    atomic::{AtomicBool, Ordering},
};

pub const WEBSITE_URL: &str = "https://overlyrics.steedsha.cn";
pub const WEBSITE_MANIFEST_URL: &str = "https://overlyrics.steedsha.cn/latest.json";
pub const GITHUB_LATEST_API: &str =
    "https://api.github.com/repos/steedsha/OverLyrics/releases/latest";
pub const CURRENT_VERSION: &str = env!("CARGO_PKG_VERSION");

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ReleaseInfo {
    pub version: String,
    pub notes: String,
    pub download_url: Option<String>,
    pub sha256: Option<String>,
    pub sha256sums_url: Option<String>,
    pub release_url: String,
    pub source: &'static str,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub enum UpdateState {
    #[default]
    Idle,
    Checking,
    UpToDate,
    Available(ReleaseInfo),
    Downloading {
        version: String,
        progress: Option<u8>,
    },
    ReadyToRestart {
        version: String,
    },
    Error(String),
}

pub struct UpdateManager {
    state: Mutex<UpdateState>,
    notice: Mutex<Option<String>>,
    pending_tray_version: Mutex<Option<String>>,
    tray_notified: AtomicBool,
    busy: AtomicBool,
    restart_ready: AtomicBool,
    silent_checked: AtomicBool,
}

impl UpdateManager {
    fn new() -> Self {
        Self {
            state: Mutex::new(UpdateState::Idle),
            notice: Mutex::new(None),
            pending_tray_version: Mutex::new(None),
            tray_notified: AtomicBool::new(false),
            busy: AtomicBool::new(false),
            restart_ready: AtomicBool::new(false),
            silent_checked: AtomicBool::new(false),
        }
    }

    pub fn state(&self) -> UpdateState {
        self.state.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }

    pub fn take_notice(&self) -> Option<String> {
        self.notice.lock().unwrap_or_else(|e| e.into_inner()).take()
    }

    /// Returns the newly discovered version once per process lifetime for a tray balloon notification.
    pub fn take_tray_update_version(&self) -> Option<String> {
        self.pending_tray_version
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
    }

    fn queue_tray_update_once(&self, version: &str) {
        if !self.tray_notified.swap(true, Ordering::SeqCst) {
            *self.pending_tray_version.lock().unwrap_or_else(|e| e.into_inner()) =
                Some(normalize_version(version).to_string());
        }
    }

    pub fn take_restart_ready(&self) -> bool {
        self.restart_ready.swap(false, Ordering::SeqCst)
    }

    pub fn version_badge(&self, base_version: &str) -> String {
        match self.state() {
            UpdateState::Available(info) => {
                format!("{base_version} · 新版本 v{}", normalize_version(&info.version))
            }
            UpdateState::Downloading { version, progress } => match progress {
                Some(pct) => format!("{base_version} · 下载 v{} ({pct}%)", normalize_version(&version)),
                None => format!("{base_version} · 下载 v{}…", normalize_version(&version)),
            },
            UpdateState::ReadyToRestart { version } => {
                format!("{base_version} · 即将重启至 v{}", normalize_version(&version))
            }
            _ => base_version.to_string(),
        }
    }

    pub fn button_label(&self) -> String {
        match self.state() {
            UpdateState::Idle | UpdateState::UpToDate => "最新".into(),
            UpdateState::Checking | UpdateState::ReadyToRestart { .. } => "…".into(),
            UpdateState::Downloading { progress, .. } => match progress {
                Some(pct) => format!("{pct}%"),
                None => "0%".into(),
            },
            UpdateState::Available(_) => "更新".into(),
            UpdateState::Error(_) => "重试".into(),
        }
    }

    pub fn is_busy(&self) -> bool {
        self.busy.load(Ordering::SeqCst)
    }

    pub fn is_update_available(&self) -> bool {
        matches!(self.state(), UpdateState::Available(_))
    }

    /// Triggers a single background silent update check per process lifetime.
    pub fn start_silent_check_once(self: &Arc<Self>) {
        if self.silent_checked.swap(true, Ordering::SeqCst) {
            return;
        }
        self.start_check(true);
    }

    pub fn start_check(self: &Arc<Self>, silent: bool) -> bool {
        if self.busy.swap(true, Ordering::SeqCst) {
            return false;
        }
        if !silent {
            *self.state.lock().unwrap_or_else(|e| e.into_inner()) = UpdateState::Checking;
        }
        let mgr = Arc::clone(self);
        if let Err(err) = std::thread::Builder::new()
            .name("oly-update-check".into())
            .spawn(move || {
                let res = check_latest_sync();
                match res {
                    Ok(Some(info)) => {
                        let ver = normalize_version(&info.version).to_string();
                        *mgr.state.lock().unwrap_or_else(|e| e.into_inner()) =
                            UpdateState::Available(info);
                        mgr.queue_tray_update_once(&ver);
                        if !silent {
                            *mgr.notice.lock().unwrap_or_else(|e| e.into_inner()) =
                                Some(format!("发现新版本 v{ver}，点击按钮即可更新或前往官网下载"));
                        }
                    }
                    Ok(None) => {
                        *mgr.state.lock().unwrap_or_else(|e| e.into_inner()) =
                            UpdateState::UpToDate;
                        if !silent {
                            *mgr.notice.lock().unwrap_or_else(|e| e.into_inner()) =
                                Some(format!("当前 v{CURRENT_VERSION} 已是最新版本"));
                        }
                    }
                    Err(err) => {
                        log::warn!("[updater] check failed: {err}");
                        if !silent {
                            *mgr.state.lock().unwrap_or_else(|e| e.into_inner()) =
                                UpdateState::Error(err);
                            *mgr.notice.lock().unwrap_or_else(|e| e.into_inner()) =
                                Some("检查更新失败，可点击「官网」查看最新版本".into());
                        }
                    }
                }
                mgr.busy.store(false, Ordering::SeqCst);
            })
        {
            log::warn!("[updater] spawn check thread failed: {err}");
            if !silent {
                *self.state.lock().unwrap_or_else(|e| e.into_inner()) =
                    UpdateState::Error(err.to_string());
            }
            self.busy.store(false, Ordering::SeqCst);
            return false;
        }
        true
    }

    pub fn start_install(self: &Arc<Self>, info: ReleaseInfo) -> bool {
        if self.busy.swap(true, Ordering::SeqCst) {
            return false;
        }
        let ver = normalize_version(&info.version).to_string();
        *self.state.lock().unwrap_or_else(|e| e.into_inner()) = UpdateState::Downloading {
            version: ver.clone(),
            progress: Some(0),
        };
        let mgr = Arc::clone(self);
        let fallback_info = info.clone();
        if let Err(err) = std::thread::Builder::new()
            .name("oly-update-install".into())
            .spawn(move || {
                let mut last_pct: Option<u8> = Some(0);
                let res = download_and_apply_sync(&info, |downloaded, total| {
                    let next_pct = total
                        .filter(|&t| t > 0)
                        .map(|t| ((downloaded.saturating_mul(100)) / t).min(100) as u8);
                    if next_pct != last_pct {
                        last_pct = next_pct;
                        *mgr.state.lock().unwrap_or_else(|e| e.into_inner()) =
                            UpdateState::Downloading {
                                version: ver.clone(),
                                progress: next_pct,
                            };
                    }
                });
                match res {
                    Ok(()) => {
                        *mgr.state.lock().unwrap_or_else(|e| e.into_inner()) =
                            UpdateState::ReadyToRestart { version: ver };
                        *mgr.notice.lock().unwrap_or_else(|e| e.into_inner()) =
                            Some("新版本已就绪，正在重启更新…".into());
                        mgr.restart_ready.store(true, Ordering::SeqCst);
                    }
                    Err(err) => {
                        log::warn!("[updater] install failed: {err}");
                        *mgr.state.lock().unwrap_or_else(|e| e.into_inner()) =
                            UpdateState::Available(info);
                        *mgr.notice.lock().unwrap_or_else(|e| e.into_inner()) = Some(err);
                    }
                }
                mgr.busy.store(false, Ordering::SeqCst);
            })
        {
            log::warn!("[updater] spawn install thread failed: {err}");
            *self.state.lock().unwrap_or_else(|e| e.into_inner()) =
                UpdateState::Available(fallback_info);
            self.busy.store(false, Ordering::SeqCst);
            return false;
        }
        true
    }
}

static GLOBAL_UPDATER: OnceLock<Arc<UpdateManager>> = OnceLock::new();

pub fn global() -> &'static Arc<UpdateManager> {
    GLOBAL_UPDATER.get_or_init(|| Arc::new(UpdateManager::new()))
}

/// Removes any `.old` backup left over from a previous self-update.
pub fn cleanup_old_binary() {
    let Ok(exe) = std::env::current_exe() else {
        return;
    };
    let old = PathBuf::from(format!("{}.old", exe.display()));
    if old.is_file() {
        let _ = std::fs::remove_file(&old);
    }
    let staged = PathBuf::from(format!("{}.new", exe.display()));
    if staged.is_file() {
        let _ = std::fs::remove_file(&staged);
    }
}

pub fn normalize_version(raw: &str) -> &str {
    raw.trim()
        .trim_start_matches(|c: char| matches!(c, 'v' | 'V') || c.is_whitespace())
}

/// Parses `MAJOR.MINOR.PATCH` (ignoring leading `v` and any `-prerelease`/`+build`).
pub fn parse_semver(raw: &str) -> Option<(u64, u64, u64)> {
    let core = normalize_version(raw)
        .split(['-', '+'])
        .next()
        .unwrap_or("")
        .trim();
    if core.is_empty() {
        return None;
    }
    let mut parts = core.split('.');
    let major = parts.next()?.parse::<u64>().ok()?;
    let minor = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    let patch = parts.next().unwrap_or("0").parse::<u64>().ok()?;
    Some((major, minor, patch))
}

pub fn is_newer(remote: &str, current: &str) -> bool {
    match (parse_semver(remote), parse_semver(current)) {
        (Some(r), Some(c)) => r > c,
        _ => false,
    }
}

pub fn parse_website_manifest(body: &str) -> Option<ReleaseInfo> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    let version = v.get("version")?.as_str()?.trim().to_string();
    parse_semver(&version)?;
    let notes = v
        .get("notes")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let download_url = v
        .get("download_url")
        .or_else(|| v.get("downloadUrl"))
        .or_else(|| v.get("url"))
        .and_then(|x| x.as_str())
        .map(str::trim)
        .filter(|s| s.starts_with("https://"))
        .map(str::to_string);
    let sha256 = v
        .get("sha256")
        .and_then(|x| x.as_str())
        .map(str::trim)
        .filter(|s| s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit()))
        .map(str::to_string);
    let release_url = v
        .get("release_url")
        .or_else(|| v.get("releaseUrl"))
        .and_then(|x| x.as_str())
        .map(str::trim)
        .filter(|s| s.starts_with("https://") || s.starts_with("http://"))
        .unwrap_or(WEBSITE_URL)
        .to_string();
    Some(ReleaseInfo {
        version,
        notes,
        download_url,
        sha256,
        sha256sums_url: None,
        release_url,
        source: "website",
    })
}

pub fn parse_github_release(body: &str) -> Option<ReleaseInfo> {
    let v: serde_json::Value = serde_json::from_str(body).ok()?;
    if v.get("draft").and_then(|x| x.as_bool()).unwrap_or(false) {
        return None;
    }
    let version = v.get("tag_name")?.as_str()?.trim().to_string();
    parse_semver(&version)?;
    let notes = v
        .get("body")
        .and_then(|x| x.as_str())
        .unwrap_or("")
        .trim()
        .to_string();
    let release_url = v
        .get("html_url")
        .and_then(|x| x.as_str())
        .map(str::trim)
        .filter(|s| s.starts_with("https://"))
        .unwrap_or(WEBSITE_URL)
        .to_string();
    let mut best_exe: Option<(i32, String)> = None;
    let mut sha256sums_url: Option<String> = None;
    if let Some(assets) = v.get("assets").and_then(|x| x.as_array()) {
        for asset in assets {
            let Some(name) = asset.get("name").and_then(|x| x.as_str()) else {
                continue;
            };
            let Some(url) = asset
                .get("browser_download_url")
                .and_then(|x| x.as_str())
                .filter(|s| s.starts_with("https://"))
            else {
                continue;
            };
            let low = name.to_ascii_lowercase();
            if low == "sha256sums.txt" || low.ends_with("sha256sums.txt") {
                sha256sums_url = Some(url.to_string());
                continue;
            }
            if !low.ends_with(".exe") {
                continue;
            }
            let score = if low == "overlyrics.exe" {
                100
            } else if low.contains("overlyrics") && !low.contains("setup") && !low.contains("installer") {
                80
            } else if !low.contains("setup") && !low.contains("installer") {
                40
            } else {
                10
            };
            if best_exe.as_ref().is_none_or(|(s, _)| score > *s) {
                best_exe = Some((score, url.to_string()));
            }
        }
    }
    Some(ReleaseInfo {
        version,
        notes,
        download_url: best_exe.map(|(_, u)| u),
        sha256: None,
        sha256sums_url,
        release_url,
        source: "github",
    })
}

/// Parses a `SHA256SUMS.txt` file and returns the 64-hex SHA-256 digest matching `asset_name`.
pub fn parse_sha256sums_for_asset(body: &str, asset_name: &str) -> Option<String> {
    let wanted = asset_name
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(asset_name)
        .trim()
        .to_ascii_lowercase();
    if wanted.is_empty() {
        return None;
    }
    for line in body.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let mut parts = trimmed.split_whitespace();
        let Some(hash) = parts.next() else { continue };
        let Some(file_raw) = parts.next() else { continue };
        if hash.len() != 64 || !hash.chars().all(|c| c.is_ascii_hexdigit()) {
            continue;
        }
        let file = file_raw
            .trim_start_matches('*')
            .rsplit(['/', '\\'])
            .next()
            .unwrap_or(file_raw)
            .to_ascii_lowercase();
        if file == wanted {
            return Some(hash.to_ascii_lowercase());
        }
    }
    None
}

pub fn check_latest_sync() -> Result<Option<ReleaseInfo>, String> {
    let website_err = match oly_platform_win::http::get_text(
        WEBSITE_MANIFEST_URL,
        &[("Accept", "application/json")],
        5_000,
    ) {
        Ok(body) => {
            if let Some(info) = parse_website_manifest(&body) {
                return Ok(is_newer(&info.version, CURRENT_VERSION).then_some(info));
            }
            "invalid website manifest".to_string()
        }
        Err(e) => e,
    };
    let lower = website_err.to_ascii_lowercase();
    if lower.contains("dns")
        || lower.contains("no such host")
        || lower.contains("unreachable")
        || lower.contains("network")
        || lower.contains("connection refused")
    {
        return Err("当前无网络，请稍后重试".to_string());
    }
    log::info!("[updater] website check unavailable ({website_err}), falling back to GitHub");
    let gh_body = oly_platform_win::http::get_text(
        GITHUB_LATEST_API,
        &[
            ("Accept", "application/vnd.github+json"),
            ("User-Agent", concat!("OverLyrics/", env!("CARGO_PKG_VERSION"))),
        ],
        6_000,
    )
    .map_err(|e| format!("官网({website_err}) / GitHub({e})"))?;
    let info = parse_github_release(&gh_body).ok_or_else(|| "GitHub 发布信息解析失败".to_string())?;
    Ok(is_newer(&info.version, CURRENT_VERSION).then_some(info))
}

fn dir_is_writable(dir: &Path) -> bool {
    let probe = dir.join(format!(".oly-write-probe-{}", std::process::id()));
    match std::fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .open(&probe)
    {
        Ok(_) => {
            let _ = std::fs::remove_file(&probe);
            true
        }
        Err(_) => false,
    }
}

pub fn download_and_apply_sync(
    info: &ReleaseInfo,
    on_progress: impl FnMut(u64, Option<u64>),
) -> Result<(), String> {
    let Some(download_url) = info.download_url.as_deref() else {
        return Err("当前版本未提供自动更新包，请点击「官网」手动下载".into());
    };
    let current_exe =
        std::env::current_exe().map_err(|_| "无法定位当前程序路径，请前往官网下载".to_string())?;
    let exe_dir = current_exe
        .parent()
        .ok_or_else(|| "无法定位程序目录，请前往官网下载".to_string())?;
    if !dir_is_writable(exe_dir) {
        return Err("当前目录无写入权限，请点击「官网」手动下载更新".into());
    }

    let expected_sha256 = if let Some(hash) = info.sha256.clone() {
        Some(hash)
    } else if info.source == "github" {
        let sums_url = info
            .sha256sums_url
            .as_deref()
            .ok_or_else(|| "GitHub 发布缺少 SHA256SUMS.txt 校验文件，请前往官网手动下载".to_string())?;
        let sums_body = oly_platform_win::http::get_text(
            sums_url,
            &[("User-Agent", concat!("OverLyrics/", env!("CARGO_PKG_VERSION")))],
            10_000,
        )
        .map_err(|e| format!("无法获取校验文件({e})，请前往官网手动下载"))?;
        let asset_name = download_url
            .split('?')
            .next()
            .unwrap_or(download_url)
            .rsplit('/')
            .next()
            .unwrap_or("overlyrics.exe");
        let hash = parse_sha256sums_for_asset(&sums_body, asset_name)
            .or_else(|| parse_sha256sums_for_asset(&sums_body, "overlyrics.exe"))
            .ok_or_else(|| "校验文件中未找到目标程序哈希，请前往官网手动下载".to_string())?;
        Some(hash)
    } else {
        None
    };

    let staged = PathBuf::from(format!("{}.new", current_exe.display()));
    oly_platform_win::http::download_exe_verified_with_progress(
        download_url,
        &staged,
        expected_sha256.as_deref(),
        120_000,
        on_progress,
    )
    .map_err(|e| format!("下载失败({e})，可点击「官网」手动下载"))?;

    #[cfg(windows)]
    {
        spawn_windows_replacer(&current_exe, &staged)?;
        Ok(())
    }
    #[cfg(not(windows))]
    {
        let _ = staged;
        Err("当前平台暂不支持自动替换，请前往官网下载".into())
    }
}

fn escape_cmd_arg(arg: &str) -> String {
    let clean: String = arg
        .chars()
        .filter(|&c| c != '\r' && c != '\n' && c != '\0' && c != '"')
        .collect();
    let escaped = clean.replace('%', "%%");
    let needs_quote = escaped.is_empty()
        || escaped.chars().any(|c| {
            c.is_whitespace() || matches!(c, '&' | '|' | '<' | '>' | '^' | '(' | ')' | '!' | ';')
        });
    if needs_quote {
        format!("\"{escaped}\"")
    } else {
        escaped
    }
}

fn escape_batch_var(value: &str) -> String {
    value
        .chars()
        .filter(|&c| c != '\r' && c != '\n' && c != '\0' && c != '"')
        .collect::<String>()
        .replace('%', "%%")
}

#[cfg(windows)]
fn spawn_windows_replacer(current_exe: &Path, staged_exe: &Path) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;

    let pid = std::process::id();
    let backup_exe = PathBuf::from(format!("{}.old", current_exe.display()));
    let script_path = std::env::temp_dir().join(format!("overlyrics-update-{pid}.cmd"));

    let cur_s = escape_batch_var(&current_exe.display().to_string());
    let new_s = escape_batch_var(&staged_exe.display().to_string());
    let old_s = escape_batch_var(&backup_exe.display().to_string());
    let logs_s = escape_batch_var(&oly_core::paths::AppPaths::global().logs_dir().display().to_string());
    let args: Vec<String> = std::env::args().skip(1).collect();
    let relaunch_args = args
        .iter()
        .map(|a| escape_cmd_arg(a))
        .collect::<Vec<_>>()
        .join(" ");

    // Switch cmd.exe to UTF-8 (CP65001) so non-ASCII / CJK install paths work on GBK/ANSI Windows.
    let script = format!(
        "@echo off\r\n\
         chcp 65001 >NUL\r\n\
         setlocal\r\n\
         set \"CUR={cur_s}\"\r\n\
         set \"NEW={new_s}\"\r\n\
         set \"OLD={old_s}\"\r\n\
         set \"LOGS={logs_s}\"\r\n\
         for /L %%i in (1,1,60) do (\r\n\
           tasklist /FO CSV /NH /FI \"PID eq {pid}\" 2>NUL | find \"\\\"{pid}\\\"\" >NUL\r\n\
           if errorlevel 1 goto replace\r\n\
           ping -n 2 127.0.0.1 >NUL\r\n\
         )\r\n\
         goto timeout\r\n\
         :replace\r\n\
         if exist \"%OLD%\" del /F /Q \"%OLD%\" >NUL 2>&1\r\n\
         move /Y \"%CUR%\" \"%OLD%\" >NUL 2>&1\r\n\
         if errorlevel 1 goto failed\r\n\
         move /Y \"%NEW%\" \"%CUR%\" >NUL 2>&1\r\n\
         if errorlevel 1 (\r\n\
           move /Y \"%OLD%\" \"%CUR%\" >NUL 2>&1\r\n\
           goto failed\r\n\
         )\r\n\
         start \"\" \"%CUR%\" {relaunch_args}\r\n\
         goto cleanup\r\n\
         :timeout\r\n\
         if not exist \"%LOGS%\" mkdir \"%LOGS%\" >NUL 2>&1\r\n\
         echo updater timed out waiting for pid {pid} to exit>\"%LOGS%\\update-failed.txt\"\r\n\
         goto cleanup\r\n\
         :failed\r\n\
         if not exist \"%LOGS%\" mkdir \"%LOGS%\" >NUL 2>&1\r\n\
         echo updater failed to replace executable>\"%LOGS%\\update-failed.txt\"\r\n\
         :cleanup\r\n\
         del /F /Q \"%~f0\" >NUL 2>&1\r\n"
    );

    std::fs::write(&script_path, script.as_bytes())
        .map_err(|e| format!("无法生成更新脚本({e})，请前往官网下载"))?;

    std::process::Command::new("cmd")
        .args(["/C", &script_path.display().to_string()])
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()
        .map_err(|e| format!("无法启动更新器({e})，请前往官网下载"))?;
    Ok(())
}

/// Schedules a clean relaunch of the current executable once this process exits
/// (so single-instance mutex and file handles are fully released) and marks the
/// app ready to quit.
pub fn request_relaunch() -> Result<(), String> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;

        let current_exe =
            std::env::current_exe().map_err(|e| format!("无法定位当前程序路径：{e}"))?;
        let pid = std::process::id();
        let script_path = std::env::temp_dir().join(format!("overlyrics-relaunch-{pid}.cmd"));
        let cur_s = escape_batch_var(&current_exe.display().to_string());
        let args: Vec<String> = std::env::args().skip(1).collect();
        let relaunch_args = args
            .iter()
            .map(|a| escape_cmd_arg(a))
            .collect::<Vec<_>>()
            .join(" ");

        let script = format!(
            "@echo off\r\n\
             chcp 65001 >NUL\r\n\
             setlocal\r\n\
             set \"CUR={cur_s}\"\r\n\
             for /L %%i in (1,1,45) do (\r\n\
               tasklist /FO CSV /NH /FI \"PID eq {pid}\" 2>NUL | find \"\\\"{pid}\\\"\" >NUL\r\n\
               if errorlevel 1 goto launch\r\n\
               ping -n 2 127.0.0.1 >NUL\r\n\
             )\r\n\
             :launch\r\n\
             start \"\" \"%CUR%\" {relaunch_args}\r\n\
             del /F /Q \"%~f0\" >NUL 2>&1\r\n"
        );
        std::fs::write(&script_path, script.as_bytes())
            .map_err(|e| format!("无法生成重启脚本：{e}"))?;
        std::process::Command::new("cmd")
            .args(["/C", &script_path.display().to_string()])
            .creation_flags(CREATE_NO_WINDOW)
            .spawn()
            .map_err(|e| format!("无法触发自动重启：{e}"))?;
        global().restart_ready.store(true, Ordering::SeqCst);
        Ok(())
    }
    #[cfg(not(windows))]
    {
        Err("当前平台暂不支持自动重启，请手动重启应用".into())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn semver_comparison_handles_v_prefix_and_prerelease() {
        assert!(is_newer("1.2.0", "1.1.0"));
        assert!(is_newer("v2.0.0", "1.1.0"));
        assert!(is_newer("v1.1.1", "1.1.0"));
        assert!(!is_newer("1.1.0", "1.1.0"));
        assert!(!is_newer("1.0.9", "1.1.0"));
        assert!(is_newer("1.2.0-beta.1", "1.1.0"));
    }

    #[test]
    fn parses_website_manifest_fields() {
        let json = r#"{
            "version": "1.2.0",
            "notes": "Fix volume and desktop lyrics",
            "download_url": "https://overlyrics.steedsha.cn/releases/overlyrics.exe",
            "sha256": "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef",
            "release_url": "https://overlyrics.steedsha.cn"
        }"#;
        let info = parse_website_manifest(json).expect("manifest should parse");
        assert_eq!(info.version, "1.2.0");
        assert_eq!(info.source, "website");
        assert_eq!(
            info.download_url.as_deref(),
            Some("https://overlyrics.steedsha.cn/releases/overlyrics.exe")
        );
        assert!(info.sha256.is_some());
    }

    #[test]
    fn parses_github_release_and_prefers_portable_exe() {
        let json = r#"{
            "tag_name": "v1.2.3",
            "body": "Release notes",
            "html_url": "https://github.com/steedsha/OverLyrics/releases/tag/v1.2.3",
            "assets": [
                {
                    "name": "OverLyrics-Setup-1.2.3.exe",
                    "browser_download_url": "https://github.com/steedsha/OverLyrics/releases/download/v1.2.3/OverLyrics-Setup-1.2.3.exe"
                },
                {
                    "name": "overlyrics.exe",
                    "browser_download_url": "https://github.com/steedsha/OverLyrics/releases/download/v1.2.3/overlyrics.exe"
                },
                {
                    "name": "SHA256SUMS.txt",
                    "browser_download_url": "https://github.com/steedsha/OverLyrics/releases/download/v1.2.3/SHA256SUMS.txt"
                }
            ]
        }"#;
        let info = parse_github_release(json).expect("github release should parse");
        assert_eq!(info.version, "v1.2.3");
        assert_eq!(info.source, "github");
        assert_eq!(
            info.download_url.as_deref(),
            Some("https://github.com/steedsha/OverLyrics/releases/download/v1.2.3/overlyrics.exe")
        );
        assert_eq!(
            info.sha256sums_url.as_deref(),
            Some("https://github.com/steedsha/OverLyrics/releases/download/v1.2.3/SHA256SUMS.txt")
        );
    }

    #[test]
    fn parses_sha256sums_and_escapes_cmd_args() {
        let sums = "0123456789ABCDEF0123456789abcdef0123456789abcdef0123456789abcdef  *overlyrics.exe\n";
        assert_eq!(
            parse_sha256sums_for_asset(sums, "overlyrics.exe").as_deref(),
            Some("0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef")
        );
        assert_eq!(parse_sha256sums_for_asset(sums, "other.exe"), None);
        assert_eq!(escape_cmd_arg("--live"), "--live");
        assert_eq!(escape_cmd_arg("a&b%PATH%"), "\"a&b%%PATH%%\"");
        assert_eq!(escape_batch_var(r"D:\软件\100%\overlyrics.exe"), r"D:\软件\100%%\overlyrics.exe");
        let insecure = r#"{"version":"1.3.0","download_url":"http://example.com/overlyrics.exe"}"#;
        assert_eq!(parse_website_manifest(insecure).and_then(|i| i.download_url), None);
    }

    #[test]
    fn tray_update_notification_fires_once_per_manager() {
        let mgr = UpdateManager::new();
        assert_eq!(mgr.take_tray_update_version(), None);
        mgr.queue_tray_update_once("v1.2.3");
        mgr.queue_tray_update_once("v1.2.4");
        assert_eq!(mgr.take_tray_update_version().as_deref(), Some("1.2.3"));
        assert_eq!(mgr.take_tray_update_version(), None);
    }

    #[test]
    fn downloading_button_label_shows_percentage() {
        let mgr = UpdateManager::new();
        *mgr.state.lock().unwrap() = UpdateState::Downloading {
            version: "1.2.4".into(),
            progress: Some(42),
        };
        assert_eq!(mgr.button_label(), "42%");
        assert_eq!(mgr.version_badge("v1.2.3"), "v1.2.3 · 下载 v1.2.4 (42%)");
        *mgr.state.lock().unwrap() = UpdateState::Downloading {
            version: "1.2.4".into(),
            progress: Some(100),
        };
        assert_eq!(mgr.button_label(), "100%");
    }
}
