//! The WinRT half of the SMTC bridge.
//!
//! Everything that needs a live player lives here: one dedicated MTA thread owns
//! the session manager, polls it, and turns the followed session into
//! [`PlayerState`] packets. The arithmetic it uses — selection, throttling, the
//! seek guard — is in the sibling modules and is tested without a player.
//!
//! Two rules shape the loop:
//!
//! * exactly one worker exists per process, regardless of how many windows the
//!   shell opens (the reference bridge had the same constraint, expressed as a
//!   single Tauri app handle);
//! * every WinRT call happens on this thread. Core Audio and SMTC objects are
//!   apartment-affine, and touching one from a renderer thread yields
//!   `RPC_E_WRONG_THREAD`.
//!
//! Polling replaces the reference's `CurrentSessionChanged` / `SessionsChanged`
//! subscriptions. The reference already sampled every 200 ms as its fallback,
//! and transport requests interrupt that wait through the command queue.
//! Dropping subscriptions removes callbacks that can outlive their window.

// COM apartment entry has no safe binding: `CoInitializeEx`/`CoUninitialize`
// are process-global state changes that `windows` exposes raw. Everything else
// in this module is safe WinRT calls.
#![allow(unsafe_code)]

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use windows::Foundation::{IReference, TypedEventHandler};
use windows::Media::Control::{
    GlobalSystemMediaTransportControlsSession,
    GlobalSystemMediaTransportControlsSessionManager as SessionManager,
    GlobalSystemMediaTransportControlsSessionPlaybackInfo,
    GlobalSystemMediaTransportControlsSessionPlaybackStatus,
    GlobalSystemMediaTransportControlsSessionTimelineProperties,
    MediaPropertiesChangedEventArgs,
    PlaybackInfoChangedEventArgs,
};
use windows::Win32::System::Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize};

use super::control::{Action, SeekRequest, apply, seek_by_manager};
use super::cover;
use super::events::{Controls, Dedup, PlayerState};
use super::session::{self, Candidate, IDLE_KEY, key_of};
use super::timeline::{
    POLL_FALLBACK_MS, POSITION_INTERVAL_MS, filetime_to_unix_ms, is_available, ticks_to_ms,
};
use super::{EventSink, Queue, VolumeEvent, now_ms};

/// One queued request for the worker.
pub enum Cmd {
    /// Apply a transport command; the sender receives the player's answer.
    Send(Action, Sender<bool>),
    Guarded(super::control::ControlRequest, Instant),
    /// Apply a guarded seek.
    Seek(SeekRequest),
    /// Force the next poll to bypass throttling and re-read the cover.
    Refresh,
    /// Pin (or unpin when `None`) a specific SMTC `SourceAppUserModelId`.
    SetPinned(Option<String>),
}

/// The shell's handle to the worker.
pub struct SmtcHandle {
    queue: Arc<Queue<Cmd>>,
    shutdown: Arc<AtomicBool>,
    join: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl SmtcHandle {
    /// Starts the worker. Returns immediately; a machine with no media service
    /// simply never emits, which is the same state as "no player running".
    pub fn spawn(sink: Arc<dyn EventSink>) -> Self {
        let queue = Arc::new(Queue::with_capacity(32));
        let shutdown = Arc::new(AtomicBool::new(false));
        let work = queue.clone();
        let stop = shutdown.clone();
        let join = std::thread::Builder::new()
            .name("smtc-worker".into())
            .spawn(move || worker_loop(sink, work, stop))
            .ok();
        Self {
            queue,
            shutdown,
            join: Mutex::new(join),
        }
    }

    /// Applies a transport command, waiting briefly for the player's answer.
    pub fn send(&self, action: Action) -> bool {
        let (tx, rx) = channel();
        self.queue.push(Cmd::Send(action, tx));
        rx.recv_timeout(Duration::from_millis(500)).unwrap_or(false)
    }

    /// Queue only: the UI thread never waits for a media player.
    pub fn send_guarded(&self, request: super::control::ControlRequest) {
        let queued_at = Instant::now();
        log::info!("[smtc-control] phase=enqueue request_id={} action={:?}", request.request_id, request.action);
        self.queue.push(Cmd::Guarded(request, queued_at));
    }

    pub fn seek(&self, request: SeekRequest) {
        self.queue.push(Cmd::Seek(request));
    }

    /// Re-reads the followed session now instead of waiting for the next poll.
    pub fn refresh(&self) {
        self.queue.push(Cmd::Refresh);
    }

    /// Pins (or clears with `None`) the followed SMTC session by app ID.
    pub fn set_pinned(&self, app: Option<String>) {
        self.queue.push(Cmd::SetPinned(app));
    }

    pub fn shutdown(&mut self) {
        self.shutdown.store(true, Ordering::SeqCst);
        // Wake `pop_wait` immediately so app exit never stalls up to 800 ms.
        self.queue.push(Cmd::Refresh);
        if let Some(handle) = self
            .join
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take()
        {
            let _ = handle.join();
        }
    }
}

impl Drop for SmtcHandle {
    fn drop(&mut self) {
        self.shutdown();
    }
}

/// Initialises this thread's apartment. Returns `Some(true)` if this thread
/// owns the COM init (must call `CoUninitialize`), `Some(false)` for
/// `RPC_E_CHANGED_MODE`, or `None` on failure.
fn init_mta() -> Option<bool> {
    const RPC_E_CHANGED_MODE: i32 = 0x8001_0106u32 as i32;
    let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
    if hr.is_ok() {
        return Some(true);
    }
    (hr.0 == RPC_E_CHANGED_MODE).then_some(false)
}

static IGNORE_BROWSER_SMTC: AtomicBool = AtomicBool::new(true);

pub fn set_ignore_browser_smtc(ignore: bool) {
    IGNORE_BROWSER_SMTC.store(ignore, Ordering::Relaxed);
}

pub fn is_browser_app(app_id: &str) -> bool {
    let low = app_id.to_lowercase();
    [
        "chrome",
        "msedge",
        "microsoftedge",
        "firefox",
        "brave",
        "opera",
        "vivaldi",
        "arc.",
        "chromium",
        "360chrome",
        "qqbrowser",
        "sogouexplorer",
    ]
    .iter()
    .any(|tok| low.contains(tok))
}

/// True when AMSMTCFix signals `Local\AMSMTCFix_Active` in the current session.
pub fn is_amsmtcfix_active() -> bool {
    use windows::Win32::Foundation::{CloseHandle, WAIT_OBJECT_0};
    use windows::Win32::System::Threading::{
        OpenEventW, SYNCHRONIZATION_SYNCHRONIZE, WaitForSingleObject,
    };
    use windows::core::w;

    let Ok(handle) =
        (unsafe { OpenEventW(SYNCHRONIZATION_SYNCHRONIZE, false, w!("Local\\AMSMTCFix_Active")) })
    else {
        return false;
    };
    let signaled = unsafe { WaitForSingleObject(handle, 0) } == WAIT_OBJECT_0;
    let _ = unsafe { CloseHandle(handle) };
    signaled
}

enum Tick {
    Emit(Box<PlayerState>),
    Idle,
    Skip,
}

fn worker_loop(sink: Arc<dyn EventSink>, queue: Arc<Queue<Cmd>>, shutdown: Arc<AtomicBool>) {
    let Some(owns_com) = init_mta() else {
        log::error!("[smtc] COM apartment initialization failed");
        return;
    };
    let mut manager: Option<SessionManager> = None;
    let mut sticky: Option<String> = None;
    let mut pinned: Option<String> = None;
    let mut session_titles: std::collections::HashMap<String, String> = std::collections::HashMap::new();
    let mut last_sessions: Vec<super::MediaSessionInfo> = Vec::new();
    let mut sampled: Vec<String> = Vec::new();
    let mut dedup = Dedup::default();
    let mut cover_key = String::new();
    let mut cover: Option<(u64, Arc<[u8]>)> = None;
    let mut previous_cover_hash: Option<u64> = None;
    let mut cover_retry_until_ms: i64 = 0;
    let mut cover_retries_left: u8 = 0;
    let mut last_cover_retry_ms: i64 = 0;
    let mut amsmtc_cache: (i64, bool) = (0, false);
    let cover_dirty = Arc::new(AtomicBool::new(false));
    let mut subscribed: Option<(String, GlobalSystemMediaTransportControlsSession, i64, Option<i64>)> = None;
    let mut force = true;
    let mut was_idle = false;
    let mut fail_streak = 0u32;
    let mut control_sample: Option<(i64, Instant)> = None;
    let mut pending = None;

    while !shutdown.load(Ordering::SeqCst) {
        while let Some(cmd) = pending.take().or_else(|| queue.pop()) {
            match cmd {
                Cmd::Send(action, reply) => {
                    let answer = manager
                        .as_ref()
                        .and_then(|m| m.GetCurrentSession().ok())
                        .is_some_and(|session| apply(&session, action));
                    let _ = reply.send(answer);
                    force = true;
                }
                Cmd::Guarded(mut request, mut queued_at) => {
                    let mut superseded_ids = Vec::new();
                    if matches!(
                        request.action,
                        super::control::Action::Play | super::control::Action::Pause
                    ) {
                        while let Some(next_cmd) = queue.pop() {
                            match next_cmd {
                                Cmd::Guarded(next_req, next_at)
                                    if matches!(
                                        next_req.action,
                                        super::control::Action::Play
                                            | super::control::Action::Pause
                                    ) =>
                                {
                                    superseded_ids.push(request.request_id);
                                    request = next_req;
                                    queued_at = next_at;
                                }
                                other => {
                                    pending = Some(other);
                                    break;
                                }
                            }
                        }
                    }
                    log::info!(
                        "[smtc-control] phase=start request_id={} action={:?} queue_ms={} coalesced={}",
                        request.request_id,
                        request.action,
                        queued_at.elapsed().as_millis(),
                        superseded_ids.len()
                    );
                    let started = Instant::now();
                    let accepted = manager
                        .as_ref()
                        .is_some_and(|m| super::control::apply_guarded(m, &request));
                    for id in superseded_ids {
                        sink.control_result(super::ControlResult {
                            request_id: id,
                            accepted,
                        });
                    }
                    sink.control_result(super::ControlResult {
                        request_id: request.request_id,
                        accepted,
                    });
                    log::info!(
                        "[smtc-control] phase=receipt request_id={} accepted={} worker_ms={} total_ms={}",
                        request.request_id,
                        accepted,
                        started.elapsed().as_millis(),
                        queued_at.elapsed().as_millis()
                    );
                    control_sample = Some((request.request_id, queued_at));
                    force = true;
                }
                Cmd::Seek(request) => {
                    let accepted = manager
                        .as_ref()
                        .is_some_and(|m| seek_by_manager(m, &request));
                    sink.control_result(super::ControlResult {
                        request_id: request.request_id,
                        accepted,
                    });
                    force = true;
                }
                Cmd::Refresh => force = true,
                Cmd::SetPinned(app) => {
                    pinned = app;
                    force = true;
                }
            }
        }

        if manager.is_none() {
            match super::manager::request() {
                Ok(found) => {
                    manager = Some(found);
                    fail_streak = 0;
                    force = true;
                }
                Err(error) => {
                    log::warn!("[smtc] manager unavailable: {error}");
                    fail_streak = fail_streak.saturating_add(1);
                    sleep(super::manager::backoff_ms(fail_streak));
                    continue;
                }
            }
        }

        let tick = manager.as_ref().map(|m| {
            poll_once(
                m,
                &mut sticky,
                pinned.as_deref(),
                &mut session_titles,
                &mut last_sessions,
                &sink,
                &mut sampled,
                &mut dedup,
                &mut cover_key,
                &mut cover,
                &mut previous_cover_hash,
                &mut cover_retry_until_ms,
                &mut cover_retries_left,
                &mut last_cover_retry_ms,
                &mut amsmtc_cache,
                &cover_dirty,
                &mut subscribed,
                &queue,
                force,
            )
        });
        force = false;
        match tick {
            Some(Tick::Emit(state)) => {
                was_idle = false;
                sink.state(state.into_packet(false));
                if let Some((request_id, queued_at)) = control_sample.take() {
                    log::info!("[smtc-control] phase=emit request_id={} total_ms={}", request_id, queued_at.elapsed().as_millis());
                }
            }
            Some(Tick::Idle) => {
                if !was_idle {
                    was_idle = true;
                    cover_key.clear();
                    cover = None;
                    previous_cover_hash = None;
                    cover_retry_until_ms = 0;
                    cover_retries_left = 0;
                    last_cover_retry_ms = 0;
                    dedup.clear();
                    if let Some((_, old_session, token, pb_token)) = subscribed.take() {
                        let _ = old_session.RemoveMediaPropertiesChanged(token);
                        if let Some(t) = pb_token {
                            let _ = old_session.RemovePlaybackInfoChanged(t);
                        }
                    }
                    sink.idle();
                }
            }
            Some(Tick::Skip) => {}
            None => {}
        }
        // Back off fallback polling when paused or idle; WinRT event callbacks
        // and UI commands still wake `pop_wait` immediately.
        let poll_ms = if was_idle || dedup.last_status != Some(session::PLAYING) {
            800
        } else {
            POLL_FALLBACK_MS
        };
        pending = queue.pop_wait(Duration::from_millis(poll_ms));
    }

    if let Some((_, old_session, token, pb_token)) = subscribed.take() {
        let _ = old_session.RemoveMediaPropertiesChanged(token);
        if let Some(t) = pb_token {
            let _ = old_session.RemovePlaybackInfoChanged(t);
        }
    }
    sink.idle();
    if owns_com {
        unsafe { CoUninitialize() };
    }
}

fn sleep(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

/// Reads the session list with synchronous getters only, then samples the
/// followed session's metadata.
#[allow(clippy::too_many_arguments)]
fn poll_once(
    manager: &SessionManager,
    sticky: &mut Option<String>,
    pinned: Option<&str>,
    session_titles: &mut std::collections::HashMap<String, String>,
    last_sessions: &mut Vec<super::MediaSessionInfo>,
    sink: &Arc<dyn EventSink>,
    sampled: &mut Vec<String>,
    dedup: &mut Dedup,
    cover_key: &mut String,
    cover: &mut Option<(u64, Arc<[u8]>)>,
    previous_cover_hash: &mut Option<u64>,
    cover_retry_until_ms: &mut i64,
    cover_retries_left: &mut u8,
    last_cover_retry_ms: &mut i64,
    amsmtc_cache: &mut (i64, bool),
    cover_dirty: &Arc<AtomicBool>,
    subscribed: &mut Option<(String, GlobalSystemMediaTransportControlsSession, i64, Option<i64>)>,
    queue: &Arc<Queue<Cmd>>,
    force: bool,
) -> Tick {
    let Ok(sessions) = manager.GetSessions() else {
        return Tick::Skip;
    };
    let Ok(count) = sessions.Size() else {
        return Tick::Skip;
    };
    let mut candidates: Vec<Candidate> = Vec::new();
    let mut handles: Vec<(
        GlobalSystemMediaTransportControlsSession,
        Option<GlobalSystemMediaTransportControlsSessionPlaybackInfo>,
        Option<GlobalSystemMediaTransportControlsSessionTimelineProperties>,
    )> = Vec::new();
    for index in 0..count {
        let Ok(session) = sessions.GetAt(index) else {
            continue;
        };
        let app = session
            .SourceAppUserModelId()
            .map(|id| id.to_string())
            .unwrap_or_default();
        let playback = session.GetPlaybackInfo().ok();
        let status = playback
            .as_ref()
            .and_then(|info| info.PlaybackStatus().ok())
            .map(|status| status.0)
            .unwrap_or(0);
        let timeline = session.GetTimelineProperties().ok();
        let last_updated_ms = timeline
            .as_ref()
            .and_then(|tl| tl.LastUpdatedTime().ok())
            .map(|time| filetime_to_unix_ms(time.UniversalTime))
            .unwrap_or(0);
        let known_title = sampled.iter().any(|seen| seen == &app);
        candidates.push(Candidate {
            app,
            status,
            last_updated_ms,
            known_title,
        });
        handles.push((session, playback, timeline));
    }

    let ignore_browsers = IGNORE_BROWSER_SMTC.load(Ordering::Relaxed);
    let active_indices: Vec<usize> = candidates
        .iter()
        .enumerate()
        .filter(|(_, c)| {
            c.status != session::CLOSED
                && !c.app.is_empty()
                && (!ignore_browsers || !is_browser_app(&c.app))
        })
        .map(|(i, _)| i)
        .collect();
    // Drop cached titles for closed sessions so the map stays bounded.
    session_titles.retain(|app, _| active_indices.iter().any(|&i| candidates[i].app == *app));
    let mut sessions_info: Vec<super::MediaSessionInfo> = Vec::with_capacity(active_indices.len());
    for &idx in &active_indices {
        let c = &candidates[idx];
        if active_indices.len() > 1 && !session_titles.contains_key(&c.app) {
            let title = handles[idx]
                .0
                .TryGetMediaPropertiesAsync()
                .and_then(|op| op.join())
                .ok()
                .and_then(|props| props.Title().ok())
                .map(|t| t.to_string())
                .unwrap_or_default();
            // Cache even empty titles for idle background sessions so they do not
            // trigger blocking cross-process WinRT IPC on every 200 ms poll tick.
            session_titles.insert(c.app.clone(), title);
        }
        sessions_info.push(super::MediaSessionInfo {
            app: c.app.clone(),
            status: c.status,
            title: session_titles.get(&c.app).cloned().unwrap_or_default(),
        });
    }
    if &sessions_info != last_sessions {
        *last_sessions = sessions_info.clone();
        sink.sessions(sessions_info);
    }

    let filtered_candidates: Vec<Candidate> = if ignore_browsers {
        candidates
            .iter()
            .map(|c| {
                if is_browser_app(&c.app) {
                    Candidate {
                        app: String::new(),
                        status: session::CLOSED,
                        last_updated_ms: 0,
                        known_title: false,
                    }
                } else {
                    c.clone()
                }
            })
            .collect()
    } else {
        candidates.clone()
    };
    let Some(index) = session::pick_with_pin(&filtered_candidates, sticky.as_deref(), pinned) else {
        return Tick::Idle;
    };
    let (session, playback, timeline) = &handles[index];
    let app = candidates[index].app.clone();
    if sticky.as_deref() != Some(app.as_str()) {
        *sticky = Some(app.as_str().to_string());
    }
    if subscribed.as_ref().is_none_or(|(sub_app, _, _, _)| sub_app != &app) {
        if let Some((_, old_session, token, pb_token)) = subscribed.take() {
            let _ = old_session.RemoveMediaPropertiesChanged(token);
            if let Some(t) = pb_token {
                let _ = old_session.RemovePlaybackInfoChanged(t);
            }
        }
        let signal = cover_dirty.clone();
        let wake_queue = queue.clone();
        let handler = TypedEventHandler::<
            GlobalSystemMediaTransportControlsSession,
            MediaPropertiesChangedEventArgs,
        >::new(move |_, _| {
            if !signal.swap(true, Ordering::SeqCst) {
                wake_queue.push(Cmd::Refresh);
            }
            Ok(())
        });
        let pb_wake = queue.clone();
        let pb_handler = TypedEventHandler::<
            GlobalSystemMediaTransportControlsSession,
            PlaybackInfoChangedEventArgs,
        >::new(move |_, _| {
            pb_wake.push(Cmd::Refresh);
            Ok(())
        });
        if let Ok(token) = session.MediaPropertiesChanged(&handler) {
            let pb_token = session.PlaybackInfoChanged(&pb_handler).ok();
            *subscribed = Some((app.clone(), session.clone(), token, pb_token));
        }
    }
    if !sampled.iter().any(|seen| seen == &app) {
        sampled.push(app.clone());
        if sampled.len() > 16 {
            sampled.remove(0);
        }
    }

    let Ok(props) = session.TryGetMediaPropertiesAsync().and_then(|op| op.join()) else {
        return Tick::Skip;
    };
    let title = props.Title().map(|t| t.to_string()).unwrap_or_default();
    if !title.trim().is_empty() {
        session_titles.insert(app.clone(), title.clone());
    }
    let artist = props.Artist().map(|a| a.to_string()).unwrap_or_default();
    let album = props.AlbumTitle().map(|a| a.to_string()).unwrap_or_default();
    let album_artist = props.AlbumArtist().map(|a| a.to_string()).unwrap_or_default();
    let track_number = props.TrackNumber().unwrap_or(0);

    // A session with no title has been observed before its metadata lands. Do
    // not overwrite a good packet with an empty one.
    if title.trim().is_empty() && artist.trim().is_empty() && !dedup.last_key.is_empty() {
        return Tick::Skip;
    }

    let status = playback
        .as_ref()
        .and_then(|info| info.PlaybackStatus().ok())
        .map(|status| status.0)
        .unwrap_or(0);
    if status == 0 || oly_contracts::is_idle_track_title(&title) {
        return Tick::Idle;
    }
    let rate = playback
        .as_ref()
        .and_then(|info| info.PlaybackRate().ok())
        .and_then(|rate: IReference<f64>| rate.Value().ok())
        .filter(|rate| *rate > 0.0)
        .unwrap_or(1.0);

    let position_ms = timeline
        .as_ref()
        .and_then(|tl| tl.Position().ok())
        .map(|span| ticks_to_ms(span.Duration))
        .unwrap_or(0);
    let duration_ms = timeline
        .as_ref()
        .and_then(|tl| tl.EndTime().ok())
        .map(|span| ticks_to_ms(span.Duration))
        .unwrap_or(0);
    let start_ms = timeline
        .as_ref()
        .and_then(|tl| tl.StartTime().ok())
        .map(|span| ticks_to_ms(span.Duration))
        .unwrap_or(0);
    let updated_ms = timeline
        .as_ref()
        .and_then(|tl| tl.LastUpdatedTime().ok())
        .map(|time| filetime_to_unix_ms(time.UniversalTime))
        .unwrap_or(0);

    let available = is_available(position_ms, duration_ms, updated_ms);
    let (position_ms, updated_ms) = if available {
        (position_ms, updated_ms)
    } else {
        (0, 0)
    };
    let now = now_ms();
    let key = key_of(&app, &title, &artist, &album);
    let track_changed = dedup.last_key != key && !dedup.last_key.is_empty();
    let timeline_normalized = if available && app.to_ascii_lowercase().contains("apple") {
        if track_changed || now - amsmtc_cache.0 >= 2000 {
            amsmtc_cache.0 = now;
            amsmtc_cache.1 = is_amsmtcfix_active();
        }
        amsmtc_cache.1
    } else {
        false
    };
    let normalized_changed = timeline_normalized != dedup.last_timeline_normalized;
    if normalized_changed {
        log::info!(
            "[smtc] AMSMTCFix active={} for {}",
            timeline_normalized,
            app
        );
    }

    let controls = playback.as_ref().and_then(|info| info.Controls().ok());
    let can_seek = available
        && controls
            .as_ref()
            .and_then(|c| c.IsPlaybackPositionEnabled().ok())
            .unwrap_or(false);
    let ctrl = Controls {
        next: controls
            .as_ref()
            .and_then(|c| c.IsNextEnabled().ok())
            .unwrap_or(false),
        prev: controls
            .as_ref()
            .and_then(|c| c.IsPreviousEnabled().ok())
            .unwrap_or(false),
        playpause: controls
            .as_ref()
            .and_then(|c| c.IsPlayPauseToggleEnabled().ok())
            .unwrap_or(false),
    };

    let status_changed = dedup.last_status != Some(status);
    if status_changed { log::info!("[smtc-state] status={} app={}", status, app); }

    let dirty = cover_dirty.swap(false, Ordering::SeqCst);
    let key_changed = key != *cover_key;
    let read_hashed = |p: &windows::Media::Control::GlobalSystemMediaTransportControlsSessionMediaProperties| {
        cover::read_cover_bytes(p).map(|bytes| (cover::cover_hash(&bytes), bytes))
    };
    if key_changed {
        *previous_cover_hash = cover.as_ref().map(|(h, _)| *h);
        *cover_retry_until_ms = now + 8000;
        *cover_retries_left = 20;
        *last_cover_retry_ms = now;
        *cover = read_hashed(&props);
        *cover_key = key.clone();
        if cover.as_ref().map(|(h, _)| *h).is_some_and(|h| Some(h) != *previous_cover_hash) {
            *cover_retry_until_ms = 0;
            *cover_retries_left = 0;
            *previous_cover_hash = None;
        }
    } else if dirty
        || (*cover_retries_left > 0
            && now < *cover_retry_until_ms
            && now - *last_cover_retry_ms >= 350
            && (cover.is_none() || cover.as_ref().map(|(h, _)| *h) == *previous_cover_hash))
    {
        if !dirty {
            *cover_retries_left = cover_retries_left.saturating_sub(1);
            *last_cover_retry_ms = now;
        }
        let fresh = read_hashed(&props);
        let fresh_hash = fresh.as_ref().map(|(h, _)| *h);
        let cur_hash = cover.as_ref().map(|(h, _)| *h);
        if fresh.is_some() && (cover.is_none() || fresh_hash != cur_hash) {
            *cover = fresh;
        } else if dirty && fresh.is_none() && cover.is_some() && *cover_retries_left == 0 {
            // Transient empty thumbnail on MediaPropertiesChanged: re-arm a short retry
            // window instead of immediately wiping a valid cover.
            *cover_retry_until_ms = now + 3000;
            *cover_retries_left = 8;
            *last_cover_retry_ms = now;
        }
        if cover.as_ref().map(|(h, _)| *h).is_some_and(|h| Some(h) != *previous_cover_hash) {
            *cover_retry_until_ms = 0;
            *cover_retries_left = 0;
            *previous_cover_hash = None;
        }
    } else if *cover_retry_until_ms > 0 && (now >= *cover_retry_until_ms || *cover_retries_left == 0) {
        *cover_retry_until_ms = 0;
        *cover_retries_left = 0;
        *previous_cover_hash = None;
    }
    let cur_cover_hash = cover.as_ref().map(|(h, _)| *h);
    let cover_changed = cur_cover_hash != dedup.last_sent_cover_hash;
    let cover_field = if track_changed || force || status_changed || cover_changed {
        Some(cover.as_ref().map(|(_, bytes)| Arc::clone(bytes)))
    } else {
        None
    };

    if dedup.should_throttle(
        force || normalized_changed,
        track_changed,
        status_changed,
        cover_changed,
        now,
        POSITION_INTERVAL_MS,
    ) {
        return Tick::Skip;
    }

    let state = PlayerState {
        app,
        title,
        artist,
        album,
        album_artist,
        track_number,
        status,
        rate,
        duration_ms,
        position_ms,
        start_ms,
        last_updated_unix_ms: updated_ms,
        position_available: available,
        timeline_normalized,
        can_seek,
        ctrl,
        track_changed,
        cover: cover_field,
    };
    dedup.last_key = key;
    dedup.last_status = Some(status);
    dedup.last_emit_tick = now_ms();
    dedup.last_sent_cover_hash = cur_cover_hash;
    dedup.last_timeline_normalized = timeline_normalized;
    Tick::Emit(Box::new(state))
}

/// Status names are part of the wire contract; exposed for the debug HUD.
pub fn status_label(status: GlobalSystemMediaTransportControlsSessionPlaybackStatus) -> &'static str {
    session::status_name(status.0)
}

/// Unused today, but keeps the idle sentinel referenced on this path so a
/// future "manager went away" branch cannot forget it.
pub const IDLE: &str = IDLE_KEY;

/// Volume answers produced by this module's sibling worker are emitted through
/// the same sink; this helper exists so a test can construct one without
/// reaching into the internal fields.
pub fn volume_event(app: &str, value: Option<f32>, request_id: i64) -> VolumeEvent {
    VolumeEvent {
        app: app.to_string(),
        available: value.is_some(),
        value,
        mode: "mixer".into(),
        request_id,
        reason: None,
    }
}
