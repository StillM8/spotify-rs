//! UI and lifecycle for a single progress-decoded home-server track.
//! Streamed playback is separate from the buffered copy and local library.

use crate::{server::Track, state::State};
#[cfg(not(target_os = "android"))]
use crate::{
    backend::Cmd,
    progressive_decode::FlacIdentity,
    progressive_http::StreamSource,
    progressive_output::{OutputPhase, ProgressiveOutput},
    transport::Action,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    Starting,
    Seeking,
    Playing,
    Buffering,
    Paused,
    Failed,
    SeekFailed,
}

impl Phase {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Starting => "Starting…",
            Self::Seeking => "Seeking…",
            Self::Playing => "Streaming",
            Self::Buffering => "Buffering…",
            Self::Paused => "Paused",
            Self::Failed => "Stream interrupted",
            Self::SeekFailed => "Couldn’t seek",
        }
    }

    pub(crate) fn can_toggle(self) -> bool {
        matches!(self, Self::Playing | Self::Buffering | Self::Paused)
    }
}

pub(crate) struct StreamUi<'a> {
    pub title: &'a str,
    pub artist: &'a str,
    pub id: &'a str,
    pub phase: Phase,
    pub position_ms: u32,
    pub duration_ms: Option<u32>,
    pub error: Option<&'a str>,
    pub seek_limit_ms: Option<u32>,
    pub seek_target_ms: Option<u32>,
    pub seek_available: bool,
}

#[cfg(not(target_os = "android"))]
pub(crate) struct Session {
    track: Track,
    phase: Phase,
    position_ms: u32,
    duration_ms: Option<u32>,
    error: Option<String>,
    output: Option<ProgressiveOutput>,
    identity: Option<FlacIdentity>,
    seek: Option<PendingSeek>,
    base_ms: u32,
    paused_requested: bool,
}

#[cfg(not(target_os = "android"))]
#[derive(Clone, Copy)]
struct PendingSeek {
    target_ms: u32,
    was_paused: bool,
}

#[cfg(not(target_os = "android"))]
impl Session {
    fn starting(track: Track) -> Self {
        Self {
            track, phase: Phase::Starting, position_ms: 0, duration_ms: None,
            error: None, output: None,
            identity: None, seek: None, base_ms: 0, paused_requested: false,
        }
    }

    fn seek_limit(&self) -> Option<u32> {
        if !self.phase.can_toggle() {
            return None;
        }
        let duration = self.duration_ms?;
        let max = self.identity?.max_seek_ms();
        // Do not put an interactive slider on a file whose far end is beyond
        // this implementation's scan cap. Near EOF allow whole-frame rounding.
        (max > 0 && max.saturating_add(2) >= duration).then_some(max)
    }
}

impl State {
    pub(crate) fn play_server_track(&mut self, track: Track) {
        if !self.source.connected || (self.source.busy && !self.source.is_buffering()) {
            return;
        }
        self.checkpoint_local_queue(true);
        self.drop_queued_restore();
        self.queue_panel_open = false;
        self.cancel_server_playback();
        #[cfg(not(target_os = "android"))]
        if track.can_stream() {
            self.local_audio.stop();
            self.server_track_label = None;
            self.source.current_track = None;
            self.scrub = None;
            self.transport.use_idle();
            self.discovery.listens.break_run();
            if self.premium && self.playback.as_ref().is_some_and(|v| v.is_playing) {
                self.send(Cmd::Pause);
            }
            self.source.request(track.clone(), false);
            if self.source.is_buffering() {
                self.server_stream = Some(Session::starting(track));
                self.source.status = "Starting stream…".into();
            }
            return;
        }
        self.source.request(track, false);
    }

    pub(crate) fn server_stream_ui(&self) -> Option<StreamUi<'_>> {
        #[cfg(not(target_os = "android"))]
        {
            self.server_stream.as_ref().map(|s| StreamUi {
                title: &s.track.title,
                artist: &s.track.artist,
                id: s.track.id(),
                phase: s.phase,
                position_ms: s.position_ms,
                duration_ms: s.duration_ms,
                error: s.error.as_deref(),
                seek_limit_ms: s.seek_limit().filter(|_| self.source.connected && !self.source.busy),
                seek_target_ms: s.seek.map(|seek| seek.target_ms),
                seek_available: s.seek_limit().is_some(),
            })
        }
        #[cfg(target_os = "android")]
        {
            None
        }
    }

    pub(crate) fn cancel_server_playback(&mut self) -> bool {
        let cancelled = self.source.cancel_playback();
        #[cfg(not(target_os = "android"))]
        if let Some(mut stream) = self.server_stream.take() {
            if self.scrub.is_some_and(|(key, _)| key == "stream-seek") {
                self.scrub = None;
            }
            if let Some(mut output) = stream.output.take() {
                output.stop();
            }
            self.source.current_track = None;
            if !self.source.busy {
                self.source.status.clear();
            }
            return true;
        }
        cancelled
    }

    pub(crate) fn disconnect_server(&mut self) {
        self.cancel_server_playback();
        if self.server_track_label.take().is_some() {
            self.local_audio.stop();
        }
        self.source.disconnect();
    }

    pub(crate) fn retry_server_stream(&mut self) {
        #[cfg(not(target_os = "android"))]
        if let Some(track) = self.server_stream.as_ref()
            .filter(|s| matches!(s.phase, Phase::Failed | Phase::SeekFailed))
            .map(|s| s.track.clone())
        {
            self.play_server_track(track);
        }
    }

    #[cfg(not(target_os = "android"))]
    pub(crate) fn accept_server_stream(&mut self, stream: StreamSource, track: Track) {
        // Only a currently selected, pending request may open a device.
        let Some(session) = self.server_stream.as_mut().filter(|s| {
            s.track.id() == track.id() && matches!(s.phase, Phase::Starting | Phase::Seeking)
                && s.output.is_none()
        }) else { return };
        if let Some(seek) = session.seek {
            let expected = u64::from(seek.target_ms) * u64::from(stream.info.sample_rate) / 1_000;
            if stream.start_frame != expected || stream.identity.is_none() || stream.identity != session.identity {
                session.seek = None;
                session.phase = Phase::SeekFailed;
                session.error = Some("The new position couldn’t be verified.".into());
                self.source.current_track = None;
                return;
            }
        }
        self.server_audio = None;
        self.source.current_track = Some(track.id().to_owned());
        self.source.status.clear();
        let paused = session.seek.is_some_and(|seek| seek.was_paused);
        session.base_ms = (stream.start_frame.saturating_mul(1000)
            / u64::from(stream.info.sample_rate.max(1))).min(u64::from(u32::MAX)) as u32;
        session.identity = stream.identity;
        session.output = Some(if paused {
            ProgressiveOutput::start_paused(stream, 1.0, true)
        } else {
            ProgressiveOutput::start(stream, 1.0)
        });
    }

    #[cfg(not(target_os = "android"))]
    pub(crate) fn server_stream_start_failed(&mut self) {
        if let Some(session) = self.server_stream.as_mut()
            .filter(|s| matches!(s.phase, Phase::Starting | Phase::Seeking) && s.output.is_none())
        {
            let seek = session.seek.take().is_some();
            session.phase = if seek { Phase::SeekFailed } else { Phase::Failed };
            session.error = Some(if seek {
                "The new position couldn’t be verified."
            } else {
                "The server didn’t deliver a playable FLAC stream."
            }.into());
            self.source.current_track = None;
        }
    }

    #[cfg(not(target_os = "android"))]
    pub(crate) fn server_stream_needs_poll(&self) -> bool {
        self.server_stream.as_ref().is_some_and(|s| s.output.is_some())
    }

    #[cfg(not(target_os = "android"))]
    pub(crate) fn poll_server_stream(&mut self) -> bool {
        let Some(session) = self.server_stream.as_mut() else { return false };
        let Some(output) = session.output.as_mut() else { return false };
        let report = output.snapshot();
        let resolving_seek = session.seek.is_some();
        if let Some(seek) = session.seek {
            match report.phase {
                OutputPhase::Failed | OutputPhase::Ended | OutputPhase::Stopped => {
                    // Keep the last played timestamp if the attempt fails before
                    // the new deck was ready. Never silently retry at byte zero.
                    session.seek = None;
                    session.phase = Phase::SeekFailed;
                    session.error = report.error.or_else(|| Some("No audio arrived at the requested time.".into()));
                    session.output = None;
                    self.source.current_track = None;
                    return true;
                }
                _ if seek.was_paused && report.device_ready && report.primed => {
                    session.seek = None;
                }
                _ if !seek.was_paused && report.first_pcm => {
                    session.seek = None;
                }
                _ => return false,
            }
        }
        if matches!(report.phase, OutputPhase::Ended | OutputPhase::Stopped) {
            self.cancel_server_playback();
            return true;
        }
        let phase = match report.phase {
            OutputPhase::Playing => Phase::Playing,
            OutputPhase::Buffering if session.phase == Phase::Starting && report.position_ms == 0 => Phase::Starting,
            OutputPhase::Buffering => Phase::Buffering,
            OutputPhase::Paused => Phase::Paused,
            OutputPhase::Failed => Phase::Failed,
            OutputPhase::Ended | OutputPhase::Stopped => unreachable!(),
        };
        let position = session.base_ms.saturating_add(report.position_ms);
        let changed = resolving_seek || session.phase != phase || session.position_ms != position
            || session.duration_ms != report.duration_ms;
        session.phase = phase;
        session.position_ms = position;
        session.duration_ms = report.duration_ms;
        if phase == Phase::Failed {
            // Output errors are built only from constant UI strings and format
            // facts, never network URLs or credentials.
            session.error = report.error.or_else(|| Some("Playback stopped unexpectedly.".into()));
            session.output = None;
            self.source.current_track = None;
        }
        changed
    }

    #[cfg(not(target_os = "android"))]
    pub(crate) fn stream_action(&mut self, action: Action) -> bool {
        if action == Action::Stop {
            return self.cancel_server_playback();
        }
        if matches!(action, Action::Seek(_) | Action::SeekRelative(_)) {
            let pos = self.server_stream.as_ref().map_or(0, |s| s.position_ms);
            let target = match action {
                Action::Seek(at) => at,
                Action::SeekRelative(offset) => pos.saturating_add_signed(offset),
                _ => unreachable!(),
            };
            return self.seek_server_stream(target);
        }
        let Some(session) = self.server_stream.as_mut().filter(|s| s.phase.can_toggle()) else {
            return false;
        };
        if let Some(output) = session.output.as_ref() {
            let pause = match action {
                Action::Play => false,
                Action::Pause => true,
                Action::Toggle => !session.paused_requested,
                _ => return false,
            };
            output.set_paused(pause);
            session.paused_requested = pause;
            return true;
        }
        false
    }

    pub(crate) fn commit_stream_seek(&mut self, target: u32) {
        #[cfg(not(target_os = "android"))]
        self.seek_server_stream(target);
        #[cfg(target_os = "android")]
        let _ = target;
    }

    #[cfg(not(target_os = "android"))]
    fn seek_server_stream(&mut self, target: u32) -> bool {
        let Some(session) = self.server_stream.as_mut() else { return false };
        let (Some(limit), Some(identity)) = (session.seek_limit(), session.identity) else {
            return false;
        };
        if self.source.busy || !self.source.connected {
            return false;
        }
        let target_ms = target.min(limit);
        if target_ms == session.position_ms {
            return false;
        }
        let was_paused = session.paused_requested;
        if let Err(message) = self.source.request_seek(session.track.clone(), target_ms, identity) {
            self.source.status = message;
            return false;
        }
        let Some(mut prior) = session.output.take() else {
            self.source.cancel_playback();
            return false;
        };
        prior.stop();
        session.phase = Phase::Seeking;
        session.seek = Some(PendingSeek { target_ms, was_paused });
        session.error = None;
        self.scrub = None;
        true
    }
}

#[cfg(all(test, not(target_os = "android")))]
mod tests {
    use super::*;
    use rune::{Env, Runtime};

    fn session(phase: Phase) -> Session {
        let track = serde_json::from_str(r#"{"id":"a","title":"Glass Tide","artist":"Low Aster","suffix":"flac"}"#)
            .unwrap();
        let mut session = Session::starting(track);
        session.phase = phase;
        session.duration_ms = Some(75_000);
        session.position_ms = if phase == Phase::Starting { 0 } else { 23_000 };
        session
    }

    #[test]
    fn progress_control_visibility_and_truthful_transport_on_phone() {
        let mut state = State::new();
        state.page = crate::state::Page::Sources;
        state.server_stream = Some(session(Phase::Starting));
        let mut rt = Runtime::new(state, crate::view::render, (390., 844.), Env::new(true, 1.));
        rt.frame(0.);
        assert!(rt.find("stream-cancel").is_some());
        assert!(rt.find("stream-retry").is_none());
        assert!(!rt.state.apply_transport(Action::Seek(12_000)));
        assert!(rt.state.apply_transport(Action::Stop));
        assert!(rt.state.server_stream_ui().is_none());
        for phase in [Phase::Playing, Phase::Buffering, Phase::Failed] {
            let mut state = State::new();
            state.page = crate::state::Page::Sources;
            state.server_stream = Some(session(phase));
            let mut rt = Runtime::new(state, crate::view::render, (390., 844.), Env::new(true, 1.));
            rt.frame(0.);
            let info = rt.state.transport_info();
            assert_eq!(info.source, "server");
            assert_eq!(info.playing, phase == Phase::Playing);
            assert!(!info.can_seek && !info.can_skip && !info.can_toggle_modes);
            assert_eq!(info.position_ms, 23_000);
            assert_eq!(rt.find("stream-stop").is_some(), phase != Phase::Failed);
            assert_eq!(rt.find("stream-retry").is_some(), phase == Phase::Failed);
        }
    }

    #[test]
    fn disconnect_clears_failed_stream_and_never_retries_automatically() {
        let mut state = State::new();
        state.server_stream = Some(session(Phase::Failed));
        assert!(!state.poll_server_stream());
        assert!(!state.source.busy);
        state.disconnect_server();
        assert!(state.server_stream_ui().is_none());
        assert!(!state.source.busy);
    }

    #[test]
    fn pending_seek_does_not_announce_a_position_or_offer_another_seek() {
        let mut state = State::new();
        let mut pending = session(Phase::Seeking);
        pending.seek = Some(PendingSeek {
            target_ms: 41_000,
            was_paused: true,
        });
        state.server_stream = Some(pending);
        assert_eq!(state.transport_info().position_ms, 23_000);
        let ui = state.server_stream_ui().unwrap();
        assert_eq!(ui.seek_target_ms, Some(41_000));
        assert!(!state.transport_info().can_seek);
        assert!(!state.apply_transport(Action::Seek(12_000)));
        assert!(state.apply_transport(Action::Stop));
        assert!(state.server_stream_ui().is_none());
    }
}
