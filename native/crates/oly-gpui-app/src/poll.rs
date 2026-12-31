//! Remote community polls fetched from `https://overlyrics.steedsha.cn/notice.json`.
//!
//! Supports both legacy single `"poll": { ... }` and multi-poll `"polls": [ ... ]`,
//! with per-poll single-select (`"multiple": false`, default) or multi-select
//! (`"multiple": true`, optional `"maxSelect": N`; selecting 1 option is allowed).
//! Renders inside Settings -> 实验 when `enabled == true`, at least two valid
//! options are present, and `expiresAt` (if set) is in the future. Voting is
//! write-once per `(pollId, voterId)` using a local random UUID v4 with zero
//! hardware/account identifiers; no result percentages are displayed.

use oly_contracts::net::{HttpRequest, Transport};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::hash::{BuildHasher, Hasher};
use std::sync::{
    atomic::{AtomicBool, Ordering},
    Arc, Mutex, OnceLock,
};
use std::time::{SystemTime, UNIX_EPOCH};

pub const NOTICE_URL: &str = "https://overlyrics.steedsha.cn/notice.json";
const ALLOWED_HOST: &str = "overlyrics.steedsha.cn";
const MAX_OPTIONS: usize = 8;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PollOption {
    pub id: String,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ActivePoll {
    pub id: String,
    pub title: String,
    pub submit_url: String,
    pub multiple: bool,
    pub max_select: Option<usize>,
    pub options: Vec<PollOption>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub enum PollSubmitState {
    #[default]
    Idle,
    Submitting,
    Voted,
    Error(String),
}

struct Inner {
    polls: Vec<ActivePoll>,
    submitting_poll_id: Option<String>,
    voted_polls: HashMap<String, Vec<String>>,
    notice: Option<String>,
    completed_votes: Vec<(String, Vec<String>)>,
}

pub struct PollManager {
    inner: Mutex<Inner>,
    fetch_started: AtomicBool,
    submit_busy: AtomicBool,
}

impl PollManager {
    fn new() -> Self {
        Self {
            inner: Mutex::new(Inner {
                polls: Vec::new(),
                submitting_poll_id: None,
                voted_polls: HashMap::new(),
                notice: None,
                completed_votes: Vec::new(),
            }),
            fetch_started: AtomicBool::new(false),
            submit_busy: AtomicBool::new(false),
        }
    }

    pub fn active_polls(&self) -> Vec<ActivePoll> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .polls
            .clone()
    }

    pub fn is_submitting_poll(&self, poll_id: &str) -> bool {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .submitting_poll_id
            .as_deref()
            == Some(poll_id)
    }

    pub fn voted_options_in_memory(&self, poll_id: &str) -> Option<Vec<String>> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .voted_polls
            .get(poll_id)
            .cloned()
    }

    pub fn is_submitting(&self) -> bool {
        self.submit_busy.load(Ordering::SeqCst)
    }

    pub fn take_notice(&self) -> Option<String> {
        self.inner
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .notice
            .take()
    }

    pub fn has_pending_ui(&self) -> bool {
        let inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        inner.notice.is_some() || !inner.completed_votes.is_empty()
    }

    pub fn take_completed_votes(&self) -> Vec<(String, Vec<String>)> {
        let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
        std::mem::take(&mut inner.completed_votes)
    }

    pub fn start_silent_fetch_once(self: &Arc<Self>) {
        if self.fetch_started.swap(true, Ordering::SeqCst) {
            return;
        }
        let mgr = Arc::clone(self);
        let _ = std::thread::Builder::new()
            .name("oly-poll-fetch".into())
            .spawn(move || {
                let Ok(body) = oly_platform_win::http::get_text(NOTICE_URL, &[], 8_000) else {
                    return;
                };
                let parsed = parse_notice_polls(&body, unix_now_secs());
                let mut inner = mgr.inner.lock().unwrap_or_else(|e| e.into_inner());
                inner.polls = parsed;
            });
    }

    pub fn submit_vote(
        self: &Arc<Self>,
        poll: ActivePoll,
        option_ids: Vec<String>,
        voter_id: String,
    ) -> bool {
        if option_ids.is_empty() {
            return false;
        }
        if !is_allowed_submit_url(&poll.submit_url) {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            inner.notice = Some("投票接口地址无效".into());
            return false;
        }
        if self.submit_busy.swap(true, Ordering::SeqCst) {
            return false;
        }
        {
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            inner.submitting_poll_id = Some(poll.id.clone());
        }
        let mgr = Arc::clone(self);
        let spawned = std::thread::Builder::new()
            .name("oly-poll-vote".into())
            .spawn(move || {
                let res = send_vote_sync(&poll.submit_url, &poll.id, &option_ids, &voter_id);
                let mut inner = mgr.inner.lock().unwrap_or_else(|e| e.into_inner());
                inner.submitting_poll_id = None;
                match res {
                    Ok(()) => {
                        inner.voted_polls.insert(poll.id.clone(), option_ids.clone());
                        inner.completed_votes.push((poll.id, option_ids));
                        inner.notice = Some("投票成功，感谢参与".into());
                    }
                    Err(msg) => {
                        inner.notice = Some(msg);
                    }
                }
                mgr.submit_busy.store(false, Ordering::SeqCst);
            });
        if spawned.is_err() {
            self.submit_busy.store(false, Ordering::SeqCst);
            let mut inner = self.inner.lock().unwrap_or_else(|e| e.into_inner());
            inner.submitting_poll_id = None;
            inner.notice = Some("无法启动投票请求".into());
            return false;
        }
        true
    }
}

pub fn global() -> &'static Arc<PollManager> {
    static MANAGER: OnceLock<Arc<PollManager>> = OnceLock::new();
    MANAGER.get_or_init(|| Arc::new(PollManager::new()))
}

pub fn is_allowed_submit_url(raw: &str) -> bool {
    let Some(rest) = raw.trim().strip_prefix("https://") else {
        return false;
    };
    let authority = rest.split(['/', '?', '#']).next().unwrap_or("");
    !authority.is_empty() && authority.eq_ignore_ascii_case(ALLOWED_HOST)
}

pub fn generate_voter_id() -> String {
    let s1 = std::collections::hash_map::RandomState::new();
    let s2 = std::collections::hash_map::RandomState::new();
    let mut h1 = s1.build_hasher();
    let mut h2 = s2.build_hasher();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    h1.write_u128(nanos);
    h2.write_u128(nanos.rotate_left(37));
    let mut b = [0u8; 16];
    b[..8].copy_from_slice(&h1.finish().to_le_bytes());
    b[8..].copy_from_slice(&h2.finish().to_le_bytes());
    // RFC 4122 version 4 & variant 10xx bits.
    b[6] = (b[6] & 0x0F) | 0x40;
    b[8] = (b[8] & 0x3F) | 0x80;
    format!(
        "{:02x}{:02x}{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}-{:02x}{:02x}{:02x}{:02x}{:02x}{:02x}",
        b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7], b[8], b[9], b[10], b[11], b[12], b[13], b[14], b[15]
    )
}

fn unix_now_secs() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Minimal civil-date parser for RFC 3339 timestamps (`YYYY-MM-DDTHH:MM:SS[Z|±HH:MM]`).
fn parse_rfc3339_unix(s: &str) -> Option<i64> {
    let s = s.trim();
    if s.len() < 19 {
        return None;
    }
    let b = s.as_bytes();
    if b[4] != b'-' || b[7] != b'-' || !matches!(b[10], b'T' | b't' | b' ') || b[13] != b':' || b[16] != b':' {
        return None;
    }
    let y: i64 = s.get(0..4)?.parse().ok()?;
    let m: i64 = s.get(5..7)?.parse().ok()?;
    let d: i64 = s.get(8..10)?.parse().ok()?;
    let hh: i64 = s.get(11..13)?.parse().ok()?;
    let mm: i64 = s.get(14..16)?.parse().ok()?;
    let ss: i64 = s.get(17..19)?.parse().ok()?;
    if !(1..=12).contains(&m) || !(1..=31).contains(&d) || hh > 23 || mm > 59 || ss > 59 {
        return None;
    }
    let mut tz = s.get(19..)?;
    if let Some(after_dot) = tz.strip_prefix('.') {
        let end = after_dot
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(after_dot.len());
        tz = &after_dot[end..];
    }
    let offset_secs = if tz.is_empty() || tz.eq_ignore_ascii_case("Z") {
        0i64
    } else {
        let sign = if let Some(rest) = tz.strip_prefix('+') {
            tz = rest;
            1i64
        } else if let Some(rest) = tz.strip_prefix('-') {
            tz = rest;
            -1i64
        } else {
            return None;
        };
        if tz.len() != 5 || tz.as_bytes()[2] != b':' {
            return None;
        }
        let oh: i64 = tz.get(0..2)?.parse().ok()?;
        let om: i64 = tz.get(3..5)?.parse().ok()?;
        sign * (oh * 3600 + om * 60)
    };
    // Howard Hinnant's days-from-civil algorithm.
    let y_adj = y - i64::from(m <= 2);
    let era = y_adj.div_euclid(400);
    let yoe = y_adj - era * 400;
    let doy = (153 * (m + if m > 2 { -3 } else { 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + doe - 719_468;
    Some(days * 86_400 + hh * 3600 + mm * 60 + ss - offset_secs)
}

fn parse_poll_object(poll: &Value, now_unix_secs: i64) -> Option<ActivePoll> {
    if !poll.get("enabled").and_then(Value::as_bool).unwrap_or(false) {
        return None;
    }
    if let Some(exp) = poll.get("expiresAt") {
        let exp_unix = if let Some(n) = exp.as_i64() {
            Some(n)
        } else if let Some(s) = exp.as_str() {
            if s.trim().is_empty() {
                None
            } else {
                parse_rfc3339_unix(s)
            }
        } else {
            None
        };
        if let Some(ts) = exp_unix {
            if now_unix_secs >= ts {
                return None;
            }
        }
    }
    let id = poll.get("id").and_then(Value::as_str)?.trim();
    let title = poll.get("title").and_then(Value::as_str)?.trim();
    let submit_url = poll.get("submitUrl").and_then(Value::as_str)?.trim();
    if id.is_empty() || title.is_empty() || !is_allowed_submit_url(submit_url) {
        return None;
    }
    let multiple = poll
        .get("multiple")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let max_select = if multiple {
        poll.get("maxSelect")
            .and_then(Value::as_u64)
            .and_then(|n| usize::try_from(n).ok())
            .filter(|&n| n >= 1)
    } else {
        None
    };
    let raw_opts = poll.get("options")?.as_array()?;
    let mut seen = HashSet::new();
    let mut options = Vec::new();
    for opt in raw_opts {
        let oid = opt.get("id").and_then(Value::as_str).unwrap_or("").trim();
        let label = opt.get("label").and_then(Value::as_str).unwrap_or("").trim();
        if oid.is_empty() || label.is_empty() || !seen.insert(oid.to_string()) {
            continue;
        }
        options.push(PollOption {
            id: oid.to_string(),
            label: label.to_string(),
        });
        if options.len() >= MAX_OPTIONS {
            break;
        }
    }
    if options.len() < 2 {
        return None;
    }
    Some(ActivePoll {
        id: id.to_string(),
        title: title.to_string(),
        submit_url: submit_url.to_string(),
        multiple,
        max_select,
        options,
    })
}

pub fn parse_notice_polls(body: &str, now_unix_secs: i64) -> Vec<ActivePoll> {
    let Ok(val) = serde_json::from_str::<Value>(body) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    let mut seen_ids = HashSet::new();
    if let Some(arr) = val.get("polls").and_then(Value::as_array) {
        for item in arr {
            if let Some(p) = parse_poll_object(item, now_unix_secs) {
                if seen_ids.insert(p.id.clone()) {
                    out.push(p);
                }
            }
        }
    }
    if let Some(single) = val.get("poll") {
        if let Some(p) = parse_poll_object(single, now_unix_secs) {
            if seen_ids.insert(p.id.clone()) {
                out.push(p);
            }
        }
    }
    out
}

fn send_vote_sync(
    url: &str,
    poll_id: &str,
    option_ids: &[String],
    voter_id: &str,
) -> Result<(), String> {
    let first = option_ids.first().map(String::as_str).unwrap_or("");
    let payload = json!({
        "pollId": poll_id,
        "optionId": first,
        "optionIds": option_ids,
        "voterId": voter_id,
    });
    let req = HttpRequest::post(url, payload.to_string().into_bytes(), 10_000)
        .header("Content-Type", "application/json");
    let resp = oly_platform_win::http::NativeHttp
        .send(&req)
        .map_err(|e| format!("投票失败：{e}"))?;
    if !(200..300).contains(&resp.status) {
        return Err(format!("投票失败（HTTP {}）", resp.status));
    }
    let body: Value = serde_json::from_slice(&resp.body).unwrap_or(Value::Null);
    if body.get("ok").and_then(Value::as_bool) == Some(false) {
        return Err("投票未成功，请稍后重试".into());
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_notice_polls_validates_single_multi_expiry_and_host() {
        let valid = r#"{
            "poll": {
                "id": "p1",
                "enabled": true,
                "title": "下个版本优先做什么？",
                "expiresAt": "2027-01-15T00:00:00Z",
                "submitUrl": "https://overlyrics.steedsha.cn/api/vote",
                "options": [
                    { "id": "a", "label": "歌词编辑器" },
                    { "id": "b", "label": "桌面歌词样式" }
                ]
            }
        }"#;
        let now = parse_rfc3339_unix("2026-12-23T12:00:00Z").unwrap();
        let parsed = parse_notice_polls(valid, now);
        assert_eq!(parsed.len(), 1);
        assert_eq!(parsed[0].id, "p1");
        assert!(!parsed[0].multiple);
        assert_eq!(parsed[0].options.len(), 2);

        // Multiple concurrent polls with mixed single/multi-select and dedupe.
        let multi = r#"{
            "polls": [
                {
                    "id": "p1",
                    "enabled": true,
                    "title": "单选投票",
                    "submitUrl": "https://overlyrics.steedsha.cn/api/vote",
                    "options": [
                        { "id": "a", "label": "选项 A" },
                        { "id": "b", "label": "选项 B" }
                    ]
                },
                {
                    "id": "p2",
                    "enabled": true,
                    "multiple": true,
                    "maxSelect": 2,
                    "title": "多选投票",
                    "submitUrl": "https://overlyrics.steedsha.cn/api/vote",
                    "options": [
                        { "id": "x", "label": "功能 X" },
                        { "id": "y", "label": "功能 Y" },
                        { "id": "z", "label": "功能 Z" }
                    ]
                },
                {
                    "id": "p3",
                    "enabled": false,
                    "title": "已关闭投票",
                    "submitUrl": "https://overlyrics.steedsha.cn/api/vote",
                    "options": [
                        { "id": "a", "label": "A" },
                        { "id": "b", "label": "B" }
                    ]
                }
            ]
        }"#;
        let list = parse_notice_polls(multi, now);
        assert_eq!(list.len(), 2);
        assert_eq!(list[0].id, "p1");
        assert!(!list[0].multiple);
        assert_eq!(list[1].id, "p2");
        assert!(list[1].multiple);
        assert_eq!(list[1].max_select, Some(2));

        // Expired poll is hidden.
        let after = parse_rfc3339_unix("2027-01-15T00:00:00Z").unwrap();
        assert!(parse_notice_polls(valid, after).is_empty());

        // Foreign host or http:// is rejected.
        assert!(!is_allowed_submit_url("http://overlyrics.steedsha.cn/api/vote"));
        assert!(!is_allowed_submit_url("https://evil.example/api/vote"));
        assert!(!is_allowed_submit_url("https://overlyrics.steedsha.cn:8443/api/vote"));
        assert!(is_allowed_submit_url("https://overlyrics.steedsha.cn/api/vote"));

        // Disabled poll is hidden.
        let disabled = valid.replace("\"enabled\": true", "\"enabled\": false");
        assert!(parse_notice_polls(&disabled, now).is_empty());

        // Voter ID is UUID v4 format.
        let vid = generate_voter_id();
        assert_eq!(vid.len(), 36);
        assert_eq!(&vid[14..15], "4");
    }
}
