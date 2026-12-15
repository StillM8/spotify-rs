//! UI and lifecycle for a single progress-decoded home-server track.
//! Streamed playback is separate from the buffered copy and local library.

use crate::{server::Track, state::State};
#[cfg(not(target_os = "android"))]
use crate::{
    backend::Cmd,
    progressive_http::StreamSource,
    progressive_output::{OutputPhase, ProgressiveOutput},
    transport::Action,
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    Starting,
    Playing,
    Buffering,
    Paused,
    Failed,
}

impl Phase {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Self::Starting => "Starting…",
            Self::Playing => "Streaming",
            Self::Buffering => "Buffering…",
            Self::Paused => "Paused",
            Self::Failed => "Stream interrupted",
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
}

#[cfg(not(target_os = "android"))]
pub(crate) struct Session {
    track: Track,
    phase: Phase,
    position_ms: u32,
    duration_ms: Option<u32>,
    error: Option<String>,
    output: Option<ProgressiveOutput>,
}

#[cfg(not(target_os = "android"))]
impl Session {
    fn starting(track: Track) -> Self {
        Self {
            track, phase: Phase::Starting, position_ms: 0, duration_ms: None,
            error: None, output: None,
        }
    }
}

impl State {
    pub(crate) fn play_server_track(&mut self, track: Track) {
        if !self.source.connected || (self.source.busy && !self.source.is_buffering()) {
            return;
        }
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
        if let Some(track) = self.server_stream.as_ref().filter(|s| s.phase == Phase::Failed)
            .map(|s| s.track.clone())
        {
            self.play_server_track(track);
        }
    }

    #[cfg(not(target_os = "android"))]
    pub(crate) fn accept_server_stream(&mut self, stream: StreamSource, track: Track) {
        // Only a currently selected, pending request may open a device.
        let Some(session) = self.server_stream.as_mut().filter(|s| {
            s.track.id() == track.id() && s.phase == Phase::Starting && s.output.is_none()
        }) else { return };
        self.server_audio = None;
        self.source.current_track = Some(track.id().to_owned());
        self.source.status.clear();
        session.output = Some(ProgressiveOutput::start(stream, 1.0));
    }

    #[cfg(not(target_os = "android"))]
    pub(crate) fn server_stream_start_failed(&mut self) {
        if let Some(session) = self.server_stream.as_mut()
            .filter(|s| s.phase == Phase::Starting && s.output.is_none())
        {
            session.phase = Phase::Failed;
            session.error = Some("The server didn’t deliver a playable FLAC stream.".into());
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
        let changed = session.phase != phase || session.position_ms != report.position_ms
            || session.duration_ms != report.duration_ms;
        session.phase = phase;
        session.position_ms = report.position_ms;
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
        let Some(session) = self.server_stream.as_mut().filter(|s| s.phase.can_toggle()) else {
            return false;
        };
        if let Some(output) = session.output.as_ref() {
            let pause = match action {
                Action::Play => false,
                Action::Pause => true,
                Action::Toggle => session.phase != Phase::Paused,
                _ => return false,
            };
            output.set_paused(pause);
            return true;
        }
        false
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
}
