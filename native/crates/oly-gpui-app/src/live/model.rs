use oly_contracts::PlayerPacket;
use oly_core::transport::TransportClock;
use oly_engine::types::Track;

const CONTROL_PREVIEW_MS: f64 = 15_000.0;
const SEEK_PREVIEW_TIMEOUT_MS: f64 = 1800.0;

struct SeekPreview {
    id: i64,
    generation: u64,
    target_media: f64,
    origin_media: f64,
    lyric_offset: f64,
    playing: bool,
    rate: f64,
    duration: f64,
    at: f64,
    accepted: bool,
}
impl SeekPreview {
    fn position(&self, now: f64) -> f64 {
        let elapsed = if self.playing {
            (now - self.at).max(0.0) * self.rate
        } else {
            0.0
        };
        let position = (self.target_media + elapsed).max(0.0);
        if self.duration > 0.0 {
            position.min(self.duration + 4000.0)
        } else {
            position
        }
    }
}

/// Display-only prediction. Raw packets and the source clock remain available
/// for rollback when dispatch fails, the player refuses, or confirmation expires.
struct ControlPreview {
    id: i64,
    generation: u64,
    playing: bool,
    media: f64,
    lyric_offset: f64,
    at: f64,
    rate: f64,
    duration: f64,
    source: String,
    accepted: bool,
    saw_opposite: bool,
    confirmed: bool,
}
impl ControlPreview {
    fn position(&self, now: f64) -> f64 {
        let elapsed = if self.playing { (now - self.at).max(0.0) * self.rate } else { 0.0 };
        let position = (self.media + elapsed).max(0.0);
        if self.duration > 0.0 { position.min(self.duration + 4000.0) } else { position }
    }
}

/// Keep the source's duplicate-sample identity after a continuous preview
/// handoff. A repeated coarse position must not look like a backward seek
/// merely because the display was rebased ahead of that position.
struct ConfirmedSample {
    raw: f64,
    displayed: f64,
    source: String,
    status: Option<oly_contracts::PlaybackStatus>,
}

#[derive(Default)]
pub struct LiveModel {
    pub packet: Option<PlayerPacket>,
    clock: TransportClock,
    generation: u64,
    search_key: String,
    next_control_id: i64,
    pending_control: Option<(i64, u64)>,
    preview: Option<ControlPreview>,
    seek_preview: Option<SeekPreview>,
    seek_timed_out: bool,
    confirmed_sample: Option<ConfirmedSample>,
    last_now: f64,
    song_started_at: f64,
    initial_zero_reanchored: bool,
    apple_initial_advance_anchored: bool,
    apple_steady_anchored: bool,
    apple_vernier_locked: bool,
    apple_steady_prev: bool,
    apple_last_tick: Option<(f64, f64)>,
    apple_slew: Option<(f64, f64)>,
}
impl LiveModel {
    /// Call after `prepare_control` succeeds, before dispatch, using the same
    /// monotonic millisecond base as feed/tick. A failed dispatch must report
    /// `control_result(request_id, false)` just like a player refusal.
    pub fn preview_control(&mut self, action: oly_platform_win::smtc::control::Action, now: f64) {
        use oly_platform_win::smtc::control::Action;
        self.expire_preview(now);
        let playing = match action {
            Action::Play => true,
            Action::Pause => false,
            _ => return,
        };
        let Some((id, generation)) = self.pending_control else { return; };
        if !self.accepts(generation) { return; }
        let Some(packet) = self.packet.as_ref() else { return; };
        let media = self.media_position(now);
        let lyric_offset = self.position(now) - media;
        // On a quick pause/play, a still-Playing packet belongs to the old
        // state. Wait for the opposite state before accepting it as confirmation.
        let saw_opposite = packet.is_playing() != playing || self.preview.is_none();
        if let Some(sp) = self.seek_preview.as_mut() {
            sp.target_media = sp.position(now);
            sp.at = now;
            sp.playing = playing;
        }
        self.preview = Some(ControlPreview {
            id, generation, playing, media, lyric_offset, at: now,
            rate: if packet.rate.is_finite() && packet.rate > 0.0 { packet.rate } else { 1.0 },
            duration: packet.duration_ms,
            source: packet.timeline_source.clone(), accepted: false,
            saw_opposite, confirmed: false,
        });
    }
    pub fn effective_playing(&self) -> bool {
        self.preview.as_ref().map_or_else(
            || self.packet.as_ref().is_some_and(PlayerPacket::is_playing),
            |preview| preview.playing,
        )
    }
    fn expire_preview(&mut self, now: f64) {
        self.last_now = now;
        if self.preview.as_ref().is_some_and(|p| {
            p.generation != self.generation || now - p.at >= CONTROL_PREVIEW_MS
        }) {
            let expired = self.preview.take().expect("preview expired");
            if self.pending_control.is_some_and(|(id, _)| id == expired.id) {
                self.pending_control = None;
            }
        }
        if let Some(sp) = self.seek_preview.as_ref() {
            if sp.generation != self.generation {
                self.seek_preview = None;
            } else if now - sp.at >= SEEK_PREVIEW_TIMEOUT_MS {
                self.seek_preview = None;
                self.seek_timed_out = true;
            }
        }
    }
    fn finish_preview(&mut self, now: f64) {
        let ready = self.preview.as_ref().is_some_and(|p| p.accepted && p.confirmed);
        if !ready { return; }
        let preview = self.preview.take().expect("preview was ready");
        if let Some(mut packet) = self.packet.clone() {
            // Rebase only the display clock. Never rewrite source metadata.
            let displayed = preview.position(now);
            self.confirmed_sample = Some(ConfirmedSample {
                raw: packet.position_ms,
                displayed,
                source: packet.timeline_source.clone(),
                status: packet.status.clone(),
            });
            packet.position_ms = displayed;
            packet.last_updated_unix_ms = now;
            packet.track_changed = false;
            packet.position_discontinuity = false;
            let offset = self.clock.song_offset_ms();
            self.clock = TransportClock::new();
            self.clock.set_song_offset(offset);
            self.clock.feed(Some(&packet), now);
        }
    }

    pub fn prepare_control(
        &mut self,
        action: oly_platform_win::smtc::control::Action,
        now: i64,
    ) -> Option<oly_platform_win::smtc::control::ControlRequest> {
        use oly_platform_win::smtc::control::{Action, ControlRequest, SeekGuard};
        let packet = self.packet.as_ref()?;
        let enabled = match action {
            Action::Next => packet.ctrl.next,
            Action::Prev => packet.ctrl.prev,
            _ => packet.ctrl.playpause,
        };
        if !enabled || packet.title.is_empty() || packet.app.is_empty() {
            return None;
        }
        self.next_control_id = self.next_control_id.saturating_add(1);
        self.pending_control = Some((self.next_control_id, self.generation));
        Some(ControlRequest {
            action,
            request_id: self.next_control_id,
            identity: SeekGuard {
                app: packet.app.clone(),
                title: packet.title.clone(),
                artist: packet.artist.clone(),
                album: packet.album.clone(),
            },
            deadline_unix_ms: now.saturating_add(1500),
        })
    }
    pub fn can_seek(&self) -> bool {
        self.packet
            .as_ref()
            .is_some_and(|p| !p.idle && p.can_seek && p.duration_ms > 0.0)
    }
    pub fn prepare_seek(
        &mut self,
        ms: f64,
        now_unix_ms: i64,
    ) -> Option<oly_platform_win::smtc::control::SeekRequest> {
        use oly_platform_win::smtc::control::SeekRequest;
        let packet = self.packet.as_ref()?;
        if packet.idle
            || !packet.can_seek
            || packet.title.is_empty()
            || packet.app.is_empty()
            || !ms.is_finite()
        {
            return None;
        }
        let target_ms = if packet.duration_ms > 0.0 {
            ms.clamp(0.0, packet.duration_ms)
        } else {
            ms.max(0.0)
        };
        self.next_control_id = self.next_control_id.saturating_add(1);
        Some(SeekRequest {
            request_id: self.next_control_id,
            ms: target_ms.round() as i64,
            app: packet.app.clone(),
            title: packet.title.clone(),
            artist: packet.artist.clone(),
            album: packet.album.clone(),
            deadline_unix_ms: now_unix_ms.saturating_add(2500),
        })
    }
    /// Optimistically lock the display clock to the seek target so stale SMTC packets
    /// cannot yank lyrics back to the old line while waiting for the player to settle.
    pub fn preview_seek(&mut self, request_id: i64, target_ms: f64, now: f64) {
        self.expire_preview(now);
        let Some(packet) = self.packet.as_ref() else {
            return;
        };
        if packet.idle || !target_ms.is_finite() {
            return;
        }
        let origin_media = self.media_position(now);
        let lyric_offset = self.position(now) - origin_media;
        let playing = self.effective_playing();
        let rate = if packet.rate.is_finite() && packet.rate > 0.0 {
            packet.rate
        } else {
            1.0
        };
        let duration = packet.duration_ms;
        let target_media = if duration > 0.0 {
            target_ms.clamp(0.0, duration)
        } else {
            target_ms.max(0.0)
        };
        self.seek_timed_out = false;
        self.seek_preview = Some(SeekPreview {
            id: request_id,
            generation: self.generation,
            target_media,
            origin_media,
            lyric_offset,
            playing,
            rate,
            duration,
            at: now,
            accepted: false,
        });
    }
    /// Resolve an SMTC receipt matching an active seek preview.
    pub fn seek_result(&mut self, id: i64, accepted: bool) -> Option<bool> {
        let matches = self.seek_preview.as_ref().is_some_and(|sp| sp.id == id);
        if !matches {
            return None;
        }
        let generation = self.seek_preview.as_ref().expect("seek_preview exists").generation;
        if !self.accepts(generation) {
            self.seek_preview = None;
            return None;
        }
        if accepted {
            if let Some(sp) = self.seek_preview.as_mut() {
                sp.accepted = true;
            }
            Some(true)
        } else {
            self.seek_preview = None;
            Some(false)
        }
    }
    /// Returns `true` once when a seek preview expired without player confirmation.
    pub fn take_seek_timed_out(&mut self) -> bool {
        std::mem::take(&mut self.seek_timed_out)
    }
    pub fn control_result(&mut self, id: i64, accepted: bool) -> Option<bool> {
        let (pending, generation) = self.pending_control?;
        if id != pending {
            return None;
        }
        self.pending_control = None;
        if !self.accepts(generation) { return None; }
        if self.preview.as_ref().is_some_and(|preview| preview.id == id) {
            if accepted {
                self.preview.as_mut().expect("preview exists").accepted = true;
                self.finish_preview(self.last_now);
            } else {
                self.preview = None;
            }
        }
        Some(accepted)
    }
    /// Whether a dispatched transport action is awaiting its receipt.
    pub fn control_pending(&self) -> bool {
        self.pending_control.is_some_and(|(_, generation)| self.accepts(generation))
    }
    fn apple_slew_offset_at(&self, now: f64) -> f64 {
        const SLEW_RATE_PER_MS: f64 = 0.15;
        let Some((rem, at)) = self.apple_slew else {
            return 0.0;
        };
        let step = (now - at).max(0.0) * SLEW_RATE_PER_MS;
        if rem.abs() <= step {
            0.0
        } else {
            rem - rem.signum() * step
        }
    }
    fn advance_apple_slew(&mut self, now: f64) {
        if self.apple_slew.is_some() {
            let next = self.apple_slew_offset_at(now);
            if next.abs() <= 1e-3 {
                self.apple_slew = None;
            } else {
                self.apple_slew = Some((next, now));
            }
        }
    }
    /// Media time before lyric synchronization or manual delay offsets.
    pub fn media_position(&self, now: f64) -> f64 {
        if let Some(sp) = self.seek_preview.as_ref() {
            return sp.position(now);
        }
        self.preview.as_ref().map_or_else(
            || (self.clock.local_pos_at(now) + self.apple_slew_offset_at(now)).max(0.0),
            |p| p.position(now),
        )
    }
    pub fn generation(&self) -> u64 {
        self.generation
    }
    pub fn accepts(&self, generation: u64) -> bool {
        self.packet.is_some() && self.generation == generation
    }
    pub fn feed(&mut self, mut packet: PlayerPacket, now: f64) -> Option<Track> {
        self.expire_preview(now);
        if packet.is_idle_state() {
            self.idle();
            return None;
        }
        let duration = if packet.duration_ms.is_finite() {
            (packet.duration_ms.max(0.0) / 1000.0).round() as u64
        } else {
            0
        };
        let key = format!(
            "{}\u{1}{}\u{1}{}\u{1}{}",
            packet.track_key(),
            packet.album,
            packet.album_artist,
            duration
        );
        let changed = key != self.search_key;
        let song_changed = self
            .packet
            .as_ref()
            .is_none_or(|old| old.track_key() != packet.track_key());
        if !song_changed
            && !packet.track_changed
            && !packet.cover_updated
            && packet.cover.is_none()
            && packet.cover_bytes.is_none()
        {
            if let Some(old) = self.packet.as_mut() {
                packet.cover = old.cover.take();
                packet.cover_bytes = old.cover_bytes.take();
            }
        }
        if changed || packet.track_changed || packet.position_available == Some(false) {
            self.preview = None;
            self.seek_preview = None;
            self.seek_timed_out = false;
            self.pending_control = None;
            self.confirmed_sample = None;
        }
        let had_prev_song = self.packet.is_some();
        let prev_positions = self
            .packet
            .as_ref()
            .filter(|_| song_changed)
            .map(|p| (p.position_ms, self.clock.local_pos_at(now)));
        if song_changed {
            self.clock = TransportClock::new();
            self.song_started_at = now;
            self.initial_zero_reanchored = false;
            self.apple_initial_advance_anchored = false;
            self.apple_steady_anchored = false;
            self.apple_vernier_locked = false;
            self.apple_steady_prev = false;
            self.apple_last_tick = None;
            self.apple_slew = None;
        }
        // Guard against stale SMTC timeline metadata when a new track starts:
        // players frequently keep the previous track's `last_updated_unix_ms`
        // (or momentarily still carry its high `position_ms`) right at track swap.
        let effective_start = if self.song_started_at > 0.0 {
            self.song_started_at
        } else {
            now
        };
        let mut apple_vernier_pos: Option<f64> = None;
        if song_changed || packet.track_changed {
            let mut clamped_prev_pos = false;
            if let Some((prev_raw, prev_clock)) = prev_positions {
                let matches_prev = |prev: f64| {
                    prev > 5000.0 && (packet.position_ms - prev).abs() < 2500.0
                };
                if packet.position_ms > 5000.0
                    && (matches_prev(prev_raw) || matches_prev(prev_clock))
                {
                    packet.position_ms = 0.0;
                    packet.position_discontinuity = true;
                    clamped_prev_pos = true;
                }
            }
            let age_ms = now - packet.last_updated_unix_ms;
            let stale_ts = clamped_prev_pos
                || packet.last_updated_unix_ms <= 0.0
                || (had_prev_song
                    && (age_ms > 1500.0 || (packet.position_ms <= 500.0 && age_ms > 150.0)))
                || (!had_prev_song && packet.position_ms <= 500.0 && age_ms > 2500.0);
            if stale_ts {
                packet.last_updated_unix_ms = now;
            }
            if !packet.timeline_normalized
                && oly_core::mapping::player_offset_key(Some(packet.app.as_str())) == "apple"
                && packet.is_playing()
                && packet.position_ms > 250.0
                && packet.last_updated_unix_ms > 0.0
            {
                self.apple_last_tick = Some((packet.position_ms, packet.last_updated_unix_ms));
            }
        } else {
            let is_apple = !packet.timeline_normalized
                && oly_core::mapping::player_offset_key(Some(packet.app.as_str())) == "apple";
            if packet.timeline_normalized {
                self.apple_last_tick = None;
                self.apple_steady_prev = false;
                self.apple_slew = None;
            }
            if packet.position_ms <= 1000.0
                && packet.last_updated_unix_ms > 0.0
                && packet.last_updated_unix_ms < effective_start - 1500.0
            {
                packet.last_updated_unix_ms = effective_start;
            }
            if is_apple {
                // Apple Music quantizes SMTC Position to whole seconds and often emits
                // a premature pos=1000..3000 tick right at startup before stalling ~1 s
                // and settling into its steady ~1020 ms cadence. Anchor once on first
                // 0->N advance, then confirm once against the first clean ~1 s step
                // within 15 s so a premature tick cannot lock the whole track ahead.
                if !self.apple_initial_advance_anchored && packet.position_ms > 250.0 {
                    if packet.is_playing()
                        && (now - effective_start) <= 10_000.0
                        && self.packet.as_ref().is_some_and(|old| old.position_ms <= 250.0)
                    {
                        packet.position_discontinuity = true;
                    }
                    self.apple_initial_advance_anchored = true;
                }
                if !packet.is_playing() {
                    self.apple_last_tick = None;
                    self.apple_steady_prev = false;
                    self.apple_slew = None;
                } else {
                    let upd = packet.last_updated_unix_ms;
                    if upd > 0.0 {
                        let is_new_pub = self
                            .apple_last_tick
                            .is_none_or(|(_, prev_upd)| upd > prev_upd + 5.0);
                        if is_new_pub {
                            let mut steady_now = false;
                            if let Some((prev_pos, prev_upd)) = self.apple_last_tick {
                                let d_pos = packet.position_ms - prev_pos;
                                let d_upd = upd - prev_upd;
                                let rate = if packet.rate.is_finite() && packet.rate > 0.0 {
                                    packet.rate
                                } else {
                                    1.0
                                };
                                let in_tick_window = (850.0..=1250.0).contains(&d_upd);
                                if prev_pos > 250.0
                                    && (850.0..=1150.0).contains(&d_pos)
                                    && in_tick_window
                                {
                                    steady_now = true;
                                    if !self.apple_steady_anchored
                                        && (now - effective_start) <= 15_000.0
                                    {
                                        let incoming =
                                            packet.position_ms + (now - now.min(upd)) * rate;
                                        if (incoming - self.clock.local_pos_at(now)).abs() > 250.0
                                        {
                                            packet.position_discontinuity = true;
                                        }
                                        self.apple_steady_anchored = true;
                                    }
                                } else if !self.apple_vernier_locked
                                    && self.apple_steady_prev
                                    && prev_pos > 250.0
                                    && (1850.0..=2150.0).contains(&d_pos)
                                    && in_tick_window
                                {
                                    // Vernier edge: Apple's ~1021 ms timer just crossed a whole-second
                                    // boundary (+2000 ms in one tick), collapsing truncation loss from
                                    // 0..999 ms down to ~20 ms. Base edge lag (~1000 ms) vs APPLE_PROFILE
                                    // (1400 ms) is -400 ms.
                                    const APPLE_VERNIER_EDGE_SHIFT_MS: f64 = -400.0;
                                    let target_pos =
                                        (packet.position_ms + APPLE_VERNIER_EDGE_SHIFT_MS).max(0.0);
                                    let incoming = target_pos + (now - now.min(upd)) * rate;
                                    if (incoming - self.clock.local_pos_at(now)).abs() > 150.0 {
                                        apple_vernier_pos = Some(target_pos);
                                        packet.position_discontinuity = true;
                                    }
                                    self.apple_steady_anchored = true;
                                    self.apple_vernier_locked = true;
                                } else if d_pos < 0.0 || d_pos > 2500.0 {
                                    // Real user seek: allow Vernier calibration to re-verify once settled.
                                    self.apple_vernier_locked = false;
                                    self.apple_slew = None;
                                }
                            }
                            self.apple_steady_prev = steady_now;
                            self.apple_last_tick = Some((packet.position_ms, upd));
                        }
                    }
                }
            } else if packet.position_ms > 250.0 {
                self.initial_zero_reanchored = true;
            } else if !self.initial_zero_reanchored && (now - effective_start) <= 6000.0 {
                let incoming_now =
                    packet.position_ms + (now - packet.last_updated_unix_ms).max(0.0);
                if self.clock.local_pos_at(now) > incoming_now + 150.0
                    && self.packet.as_ref().is_some_and(|old| {
                        old.position_ms <= 250.0
                            && packet.last_updated_unix_ms > old.last_updated_unix_ms
                    })
                {
                    packet.position_discontinuity = true;
                }
            }
        }
        let seek_confirmed = self.seek_preview.as_ref().is_some_and(|sp| {
            let expected = sp.position(now);
            let rate = if packet.rate.is_finite() && packet.rate > 0.0 {
                packet.rate
            } else {
                1.0
            };
            let incoming = if packet.is_playing() && packet.last_updated_unix_ms > 0.0 {
                packet.position_ms + (now - packet.last_updated_unix_ms).clamp(0.0, 2000.0) * rate
            } else {
                packet.position_ms
            };
            let near_target = (incoming - expected).abs() <= 2500.0;
            let far_from_origin = (sp.target_media - sp.origin_media).abs() > 2500.0;
            near_target && (far_from_origin || sp.accepted || now - sp.at >= 180.0)
        });
        if seek_confirmed {
            self.seek_preview = None;
            self.confirmed_sample = None;
            self.apple_slew = None;
            self.apple_last_tick = None;
            packet.position_discontinuity = true;
        }
        let display_packet = if let Some(vernier_pos) = apple_vernier_pos {
            let mut display = packet.clone();
            display.position_ms = vernier_pos;
            Some(display)
        } else {
            self.confirmed_sample.as_ref().and_then(|sample| {
                (packet.position_ms == sample.raw
                    && packet.timeline_source == sample.source
                    && packet.status == sample.status
                    && !packet.position_discontinuity)
                    .then(|| {
                        let mut display = packet.clone();
                        display.position_ms = sample.displayed;
                        display
                    })
            })
        };
        if apple_vernier_pos.is_some() || display_packet.is_none() {
            self.confirmed_sample = None;
        }
        let vernier_before = apple_vernier_pos.map(|_| {
            self.advance_apple_slew(now);
            self.clock.local_pos_at(now) + self.apple_slew_offset_at(now)
        });
        self.clock.feed(Some(display_packet.as_ref().unwrap_or(&packet)), now);
        if let Some(before) = vernier_before {
            let rem = before - self.clock.local_pos_at(now);
            if rem.abs() > 1e-3 && rem.abs() <= 1500.0 {
                self.apple_slew = Some((rem, now));
                let _ = self.clock.take_seek_pending();
            } else {
                self.apple_slew = None;
            }
        }
        let track = Track {
            title: packet.title.clone(),
            artist: Some(packet.artist.clone()),
            album: Some(packet.album.clone()),
            album_artists: Some(vec![packet.album_artist.clone()]),
            duration_ms: Some(packet.duration_ms),
            ..Default::default()
        };
        if let Some(preview) = self.preview.as_mut() {
            preview.confirmed = false;
            if packet.timeline_source == preview.source && packet.status.is_some() {
                let matching = packet.is_playing() == preview.playing;
                preview.saw_opposite |= !matching;
                // Settle coalesced back-to-back toggles that land back on the same state.
                preview.confirmed =
                    matching && (preview.saw_opposite || now - preview.at >= 2000.0);
            }
        }
        self.packet = Some(packet);
        self.finish_preview(now);
        if changed {
            self.search_key = key;
            self.generation += 1;
            Some(track)
        } else {
            None
        }
    }
    pub fn idle(&mut self) {
        self.confirmed_sample = None;
        self.preview = None;
        self.seek_preview = None;
        self.seek_timed_out = false;
        self.pending_control = None;
        if self.packet.is_some() {
            self.generation += 1;
        }
        self.packet = None;
        self.search_key.clear();
        self.song_started_at = 0.0;
        self.initial_zero_reanchored = false;
        self.apple_initial_advance_anchored = false;
        self.apple_steady_anchored = false;
        self.apple_vernier_locked = false;
        self.apple_steady_prev = false;
        self.apple_last_tick = None;
        self.apple_slew = None;
        self.clock = TransportClock::new();
    }
    pub fn tick(&mut self, now: f64) {
        self.expire_preview(now);
        self.advance_apple_slew(now);
        self.clock.tick(now, None);
    }
    pub fn position(&self, now: f64) -> f64 {
        if let Some(sp) = self.seek_preview.as_ref() {
            return (sp.position(now) + sp.lyric_offset).max(0.0);
        }
        self.preview.as_ref().map_or_else(
            || (self.clock.lyric_position(now) + self.apple_slew_offset_at(now)).max(0.0),
            |p| p.position(now) + p.lyric_offset,
        )
    }
}

#[cfg(test)]
mod control_preview_tests {
    use super::*;
    use oly_contracts::{PlaybackStatus, TransportControls};
    use oly_platform_win::smtc::control::Action;
    fn packet(playing: bool, position_ms: f64) -> PlayerPacket {
        PlayerPacket { app: "AppleMusic".into(), title: "Song".into(),
            position_ms, duration_ms: 180_000.0, rate: 1.0,
            status: Some(PlaybackStatus::Code(if playing {4} else {5})),
            ctrl: TransportControls {playpause: true, ..Default::default()}, ..Default::default() }
    }
    fn click(m: &mut LiveModel, action: Action, now: f64) -> i64 {
        let request = m.prepare_control(action, 1000).unwrap();
        m.preview_control(action, now);
        request.request_id
    }
    #[test]
    fn pause_freezes_both_clocks_through_ten_seconds_of_stale_packets() {
        let mut m = LiveModel::default();
        m.feed(packet(true, 1000.0), 1.0);
        click(&mut m, Action::Pause, 501.0);
        let media = m.media_position(501.0);
        let lyric = m.position(501.0);
        for now in [1001.0, 5001.0, 10501.0] {
            m.feed(packet(true, now + 999.0), now); m.tick(now);
            assert!(!m.effective_playing());
            assert_eq!(m.media_position(now), media);
            assert_eq!(m.position(now), lyric);
            assert!(m.packet.as_ref().unwrap().is_playing());
        }
    }
    #[test]
    fn resume_advances_without_replaying_pause_or_jumping_on_confirmation() {
        let mut m = LiveModel::default();
        m.feed(packet(true, 1000.0), 1.0);
        let pause = click(&mut m, Action::Pause, 501.0);
        m.control_result(pause, true);
        m.feed(packet(false, 1500.0), 10501.0);
        let frozen = m.media_position(10501.0);
        let play = click(&mut m, Action::Play, 11001.0);
        m.control_result(play, true);
        m.feed(packet(false, 1500.0), 11501.0);
        assert_eq!(m.media_position(11501.0), frozen + 500.0);
        m.feed(packet(true, 1500.0), 12001.0);
        assert_eq!(m.media_position(12001.0), frozen + 1000.0);
        assert_eq!(m.media_position(12101.0), frozen + 1100.0);
        m.feed(packet(true, 1500.0), 12201.0);
        assert_eq!(m.media_position(12201.0), frozen + 1200.0);
        let mut seek = packet(true, 1500.0);
        seek.position_discontinuity = true;
        m.feed(seek, 12301.0);
        assert_eq!(m.media_position(12301.0), 1500.0);
    }
    #[test]
    fn refusal_and_timeout_restore_source() {
        let mut m = LiveModel::default(); m.feed(packet(true, 1000.0), 1.0);
        let id = click(&mut m, Action::Pause, 501.0);
        assert_eq!(m.control_result(id, false), Some(false));
        assert!(m.effective_playing()); assert_eq!(m.media_position(601.0), 1600.0);
        click(&mut m, Action::Pause, 601.0);
        m.feed(packet(true, 16000.0), 15001.0); m.tick(15601.0);
        assert!(m.effective_playing()); assert!(!m.control_pending());
    }
    #[test]
    fn track_change_and_idle_invalidate_preview_and_receipt() {
        let mut m = LiveModel::default(); m.feed(packet(true, 1000.0), 1.0);
        let id = click(&mut m, Action::Pause, 501.0);
        let mut next = packet(true, 0.0); next.title = "Next".into();
        m.feed(next, 1001.0);
        assert!(m.effective_playing()); assert_eq!(m.control_result(id, false), None);
        click(&mut m, Action::Pause, 1101.0); m.idle();
        assert!(!m.effective_playing()); assert!(!m.control_pending());
    }
    #[test]
    fn rapid_toggle_ignores_old_receipt_and_old_matching_status() {
        let mut m = LiveModel::default(); m.feed(packet(true, 1000.0), 1.0);
        let pause = click(&mut m, Action::Pause, 501.0);
        let play = click(&mut m, Action::Play, 1001.0);
        assert_eq!(m.control_result(pause, false), None); m.control_result(play, true);
        m.feed(packet(true, 3000.0), 1501.0);
        assert_eq!(m.media_position(1501.0), 2000.0);
        m.feed(packet(false, 1500.0), 2001.0);
        assert!(m.effective_playing()); assert_eq!(m.media_position(2001.0), 2500.0);
        m.feed(packet(true, 1500.0), 2501.0);
        assert_eq!(m.media_position(2501.0), 3000.0);
    }
    #[test]
    fn only_matching_source_and_accepted_receipt_confirm_preview() {
        let mut m = LiveModel::default(); m.feed(packet(true, 1000.0), 1.0);
        let id = click(&mut m, Action::Pause, 501.0);
        m.feed(packet(false, 1500.0), 1001.0);
        assert!(m.preview.is_some());
        let mut other = packet(false, 6000.0); other.timeline_source = "another timeline".into();
        m.feed(other, 1501.0); m.control_result(id, true);
        assert!(m.preview.is_some()); assert_eq!(m.media_position(1501.0), 1500.0);
        m.feed(packet(false, 1500.0), 2001.0);
        assert!(m.preview.is_none()); assert_eq!(m.media_position(2001.0), 1500.0);
    }
    #[test]
    fn new_click_after_expired_preview_keeps_its_own_receipt() {
        let mut m = LiveModel::default(); m.feed(packet(true, 1000.0), 1.0);
        click(&mut m, Action::Pause, 501.0);
        let id = click(&mut m, Action::Pause, 16001.0);
        assert!(!m.effective_playing());
        assert_eq!(m.control_result(id, false), Some(false));
        assert!(m.effective_playing());
    }
    #[test]
    fn seek_preview_holds_target_through_stale_packets_and_hands_off_cleanly() {
        let mut m = LiveModel::default();
        let mut p0 = packet(true, 10_000.0);
        p0.can_seek = true;
        p0.last_updated_unix_ms = 1_000.0;
        m.feed(p0, 1_000.0);

        let req = m.prepare_seek(60_000.0, 1_100).unwrap();
        m.preview_seek(req.request_id, 60_000.0, 1_100.0);
        assert_eq!(m.media_position(1_100.0), 60_000.0);

        // Stale packet from before the player applied seek must NOT yank back to 10s.
        let mut stale = packet(true, 10_250.0);
        stale.can_seek = true;
        stale.last_updated_unix_ms = 1_250.0;
        m.feed(stale, 1_250.0);
        assert!((m.media_position(1_250.0) - 60_150.0).abs() < 1.0);

        assert_eq!(m.seek_result(req.request_id, true), Some(true));
        // Player confirms new position near 60.4s -> handoff clears seek_preview seamlessly.
        let mut confirmed = packet(true, 60_400.0);
        confirmed.can_seek = true;
        confirmed.last_updated_unix_ms = 1_500.0;
        m.feed(confirmed, 1_500.0);
        assert!(m.seek_preview.is_none());
        assert!((m.media_position(1_500.0) - 60_400.0).abs() < 20.0);
        assert!(!m.take_seek_timed_out());
    }
    #[test]
    fn seek_preview_rolls_back_on_rejection_and_timeout() {
        let mut m = LiveModel::default();
        let mut p0 = packet(true, 10_000.0);
        p0.can_seek = true;
        p0.last_updated_unix_ms = 1_000.0;
        m.feed(p0, 1_000.0);

        // Case 1: player rejects seek -> immediate rollback.
        let req1 = m.prepare_seek(50_000.0, 1_100).unwrap();
        m.preview_seek(req1.request_id, 50_000.0, 1_100.0);
        assert_eq!(m.seek_result(req1.request_id, false), Some(false));
        assert!(m.media_position(1_200.0) < 15_000.0);
        assert!(!m.take_seek_timed_out());

        // Case 2: player silently ignores seek -> rolls back after 1.8s timeout.
        let req2 = m.prepare_seek(70_000.0, 1_300).unwrap();
        m.preview_seek(req2.request_id, 70_000.0, 1_300.0);
        m.tick(2_500.0);
        assert!((m.media_position(2_500.0) - 71_200.0).abs() < 1.0);
        assert!(!m.take_seek_timed_out());
        m.tick(3_200.0);
        assert!(m.take_seek_timed_out());
        assert!(!m.take_seek_timed_out());
        assert!(m.media_position(3_200.0) < 20_000.0);
    }
    #[test]
    fn track_change_clamps_stale_timestamp_and_reanchors_buffering_zero() {
        // Non-Apple players still re-anchor on post-buffer pos=0 updates.
        let mut m = LiveModel::default();
        let mut p1 = packet(true, 5_000.0);
        p1.app = "Spotify.exe".into();
        m.feed(p1, 10_000.0);

        let mut next = packet(true, 115_000.0);
        next.app = "Spotify.exe".into();
        next.title = "Song B".into();
        next.last_updated_unix_ms = 119_400.0;
        m.feed(next, 120_000.0);
        assert_eq!(m.media_position(120_000.0), 0.0);

        let mut cover_tick = packet(true, 0.0);
        cover_tick.app = "Spotify.exe".into();
        cover_tick.title = "Song B".into();
        cover_tick.last_updated_unix_ms = 120_400.0;
        m.feed(cover_tick, 120_400.0);

        let mut buffered = packet(true, 0.0);
        buffered.app = "Spotify.exe".into();
        buffered.title = "Song B".into();
        buffered.last_updated_unix_ms = 120_650.0;
        m.feed(buffered, 120_650.0);
        assert_eq!(m.media_position(120_650.0), 0.0);
        assert_eq!(m.media_position(121_650.0), 1_000.0);

        // Apple Music clamps stale prev-track pos, ignores pos=0 timestamp churn,
        // and anchors once when pos first advances from 0 to 1000ms.
        let mut am = LiveModel::default();
        am.feed(packet(true, 5_000.0), 10_000.0);
        let mut am_next = packet(true, 115_000.0);
        am_next.title = "Song B".into();
        am_next.last_updated_unix_ms = 119_400.0;
        am.feed(am_next, 120_000.0);
        assert_eq!(am.media_position(120_000.0), 0.0);

        let mut am_zero = packet(true, 0.0);
        am_zero.title = "Song B".into();
        am_zero.last_updated_unix_ms = 120_650.0;
        am.feed(am_zero, 120_650.0);
        assert_eq!(am.media_position(120_650.0), 650.0);

        let mut am_adv = packet(true, 1_000.0);
        am_adv.title = "Song B".into();
        am_adv.last_updated_unix_ms = 121_600.0;
        am.feed(am_adv, 121_650.0);
        assert_eq!(am.media_position(121_650.0), 1_050.0);
    }
    #[test]
    fn idle_placeholder_titles_and_closed_status_never_request_lyrics() {
        let mut m = LiveModel::default();
        let mut placeholder = packet(false, 0.0);
        placeholder.title = "未在播放".into();
        placeholder.artist = String::new();
        assert!(m.feed(placeholder, 100.0).is_none());
        assert!(m.packet.is_none());

        let mut en = packet(false, 0.0);
        en.title = "Not Playing".into();
        assert!(m.feed(en, 200.0).is_none());

        let mut closed = packet(false, 0.0);
        closed.status = Some(oly_contracts::PlaybackStatus::Code(0));
        assert!(m.feed(closed, 300.0).is_none());
    }

}

#[cfg(test)] mod progressive_selection_tests {
 use crate::live::search_worker::prefer_progressive_pick;
 use oly_engine::types::{Candidate, Track, Verified};
 fn candidate(source:&str,id:&str,word:bool,trans:bool,bg:bool)->Candidate{Candidate{source:source.into(),id:id.into(),verified:Some(Verified{word:Some(word),trans:Some(trans),bg:Some(bg),..Default::default()}),..Default::default()}}
 #[test] fn final_collection_only_upgrades_across_tiers_and_holds_same_tier(){
 let track = Track::default();
 assert_eq!(prefer_progressive_pick(Some(candidate("amlldb","word",true,false,false)),Some(candidate("lrclib","trans",false,true,false)),&track,0.72).unwrap().id,"trans");
 assert_eq!(prefer_progressive_pick(Some(candidate("amlldb","trans",false,true,false)),Some(candidate("lrclib","both",true,true,false)),&track,0.72).unwrap().id,"both");
 assert_eq!(prefer_progressive_pick(Some(candidate("qq","both",true,true,false)),Some(candidate("amlldb","both_bg",true,true,true)),&track,0.72).unwrap().id,"both_bg");
 assert_eq!(prefer_progressive_pick(Some(candidate("netease","n",true,true,false)),Some(candidate("qq","q",true,true,false)),&track,0.72).unwrap().id,"q");
 assert_eq!(prefer_progressive_pick(Some(candidate("qq","first",true,true,false)),Some(candidate("qq","second",true,true,false)),&track,0.72).unwrap().id,"first");

 let song = Track {
  title: "Young and Beautiful".into(),
  artist: Some("Lana Del Rey".into()),
  duration_ms: Some(235_000.0),
  ..Default::default()
 };
 let mut bad_word = candidate("kugou", "short-317", true, true, false);
 bad_word.percent = Some(30.0);
 bad_word.duration_ms = Some(197_000.0);
 let mut good_line = candidate("lrclib", "full-358", false, false, false);
 good_line.percent = Some(95.0);
 good_line.duration_ms = Some(238_000.0);
 assert_eq!(
  prefer_progressive_pick(Some(bad_word.clone()), Some(good_line.clone()), &song, 70.0)
   .unwrap()
   .id,
  "full-358",
  "qualified match must always replace an unqualified 30%/wrong-duration pick even with lower badges"
 );
 assert_eq!(
  prefer_progressive_pick(Some(good_line), Some(bad_word), &song, 70.0)
   .unwrap()
   .id,
  "full-358",
  "unqualified 30% pick must never replace a qualified pick"
 );
 }
}
