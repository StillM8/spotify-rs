//! One source-aware transport shared by buttons, keyboard and app commands.

use crate::{
    backend::{Cmd, RepeatMode},
    model::PlaybackView,
    state::State,
};
use rune::{Key, KeyEvent, MediaKey};
use std::{
    path::{Path, PathBuf},
    time::{Duration, Instant, SystemTime, UNIX_EPOCH},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Action {
    Play,
    Pause,
    Toggle,
    Next,
    Previous,
    Seek(u32),
    SeekRelative(i32),
    Shuffle,
    Repeat,
    Stop,
}

#[derive(Clone, Copy, Default, PartialEq, Eq)]
enum Route {
    #[default]
    Auto,
    Local,
    Spotify,
    #[cfg(not(target_os = "android"))]
    Idle,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum LocalFinish {
    Stop,
    Replay,
    Advance { wrap: bool },
}

pub struct Transport {
    route: Route,
    autoplay: bool,
    crossfade_seconds: u8,
    local_shuffle: bool,
    local_repeat: RepeatMode,
    // Store the shuffled order for the current library so Previous reverses Next.
    shuffle_library: Vec<PathBuf>,
    shuffle_order: Vec<PathBuf>,
    random: u64,
    demo_cursor: Option<usize>,
    observed_local: Option<((u64, u64), PathBuf)>,
}

impl Default for Transport {
    fn default() -> Self {
        let random = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|t| t.as_nanos() as u64)
            .unwrap_or(0)
            ^ u64::from(std::process::id());
        Self {
            route: Route::Auto,
            autoplay: true,
            crossfade_seconds: 0,
            local_shuffle: false,
            local_repeat: RepeatMode::Off,
            shuffle_library: vec![],
            shuffle_order: vec![],
            random: random.max(1),
            demo_cursor: None,
            observed_local: None,
        }
    }
}

impl Transport {
    pub(crate) fn local_shuffle_enabled(&self) -> bool {
        self.local_shuffle
    }

    pub(crate) fn queue_modes(&self) -> crate::local_audio::QueueModes {
        use crate::local_audio::{QueueModes, QueueRepeat};
        QueueModes {
            repeat: match self.local_repeat {
                RepeatMode::Off => QueueRepeat::Off,
                RepeatMode::Track => QueueRepeat::One,
                RepeatMode::Context => QueueRepeat::All,
            },
            autoplay: self.autoplay,
            crossfade_seconds: self.crossfade_seconds,
        }
    }
    #[cfg(not(target_os = "android"))]
    pub(crate) fn use_idle(&mut self) {
        self.route = Route::Idle;
    }
    pub fn use_local(&mut self) {
        self.route = Route::Local;
    }

    pub fn use_spotify(&mut self) {
        self.route = Route::Spotify;
    }

    pub fn set_autoplay(&mut self, enabled: bool) {
        self.autoplay = enabled;
    }

    pub fn set_crossfade_seconds(&mut self, seconds: u8) {
        self.crossfade_seconds = seconds.min(12);
    }

    pub fn set_local_shuffle(&mut self, enabled: bool) {
        if self.local_shuffle != enabled {
            self.local_shuffle = enabled;
            self.shuffle_library.clear();
            self.shuffle_order.clear();
        }
    }

    fn local_finish(&self) -> LocalFinish {
        match self.local_repeat {
            RepeatMode::Track => LocalFinish::Replay,
            RepeatMode::Context => LocalFinish::Advance { wrap: true },
            RepeatMode::Off if self.autoplay => LocalFinish::Advance { wrap: false },
            RepeatMode::Off => LocalFinish::Stop,
        }
    }

    #[cfg(test)]
    fn neighbour(
        &mut self,
        files: Vec<PathBuf>,
        current: Option<&Path>,
        forward: bool,
        wrap: bool,
    ) -> Option<PathBuf> {
        ordered_candidates(self.ordered(&files, current), current, forward, wrap, false)
            .into_iter()
            .next()
    }

    fn ordered<'a>(&'a mut self, files: &'a [PathBuf], current: Option<&Path>) -> &'a [PathBuf] {
        if !self.local_shuffle {
            return files;
        }
        if self.shuffle_library != files {
            self.shuffle_library = files.to_vec();
            self.shuffle_order.clone_from(&self.shuffle_library);
            for to in (1..self.shuffle_order.len()).rev() {
                self.random ^= self.random << 13;
                self.random ^= self.random >> 7;
                self.random ^= self.random << 17;
                let from = (self.random % (to as u64 + 1)) as usize;
                self.shuffle_order.swap(from, to);
            }
            if let Some(current_index) = index_of(&self.shuffle_order, current) {
                self.shuffle_order.rotate_left(current_index);
            }
        }
        &self.shuffle_order
    }
}

#[derive(Debug)]
pub struct TransportInfo {
    pub source: &'static str,
    pub title: String,
    pub subtitle: String,
    pub playing: bool,
    pub position_ms: u32,
    pub duration_ms: u32,
    pub shuffle: bool,
    pub repeat: &'static str,
    pub can_play: bool,
    pub can_skip: bool,
    pub can_seek: bool,
    pub can_toggle_modes: bool,
}

impl State {
    fn active_route(&self) -> Route {
        let has_local = self.local_audio.snapshot().path.is_some();
        match self.transport.route {
            Route::Auto if has_local => Route::Local,
            Route::Auto if self.premium => Route::Spotify,
            route => route,
        }
    }

    pub(crate) fn is_on_device_route(&self) -> bool {
        self.active_route() == Route::Local
            && self.server_track_label.is_none()
            && self.server_stream_ui().is_none()
    }

    pub fn transport_info(&self) -> TransportInfo {
        if let Some(stream) = self.server_stream_ui() {
            return TransportInfo {
                source: "server",
                title: stream.title.to_owned(),
                subtitle: if stream.artist.is_empty() {
                    "Home server".into()
                } else {
                    format!("{} · Home server", stream.artist)
                },
                playing: stream.phase == crate::server_session::Phase::Playing,
                position_ms: stream.position_ms,
                duration_ms: stream.duration_ms.unwrap_or(0),
                can_play: stream.phase.can_toggle(),
                can_skip: false,
                can_seek: stream.seek_limit_ms.is_some(),
                can_toggle_modes: false,
                shuffle: false,
                repeat: "off",
            };
        }
        let local = self.local_audio.snapshot();
        let entries = self.library.entries();
        match self.active_route() {
            Route::Local => {
                let server = self.server_track_label.as_ref();
                let title = local
                    .path
                    .as_ref()
                    .and_then(|p| p.file_stem())
                    .map(|part| part.to_string_lossy().into_owned())
                    .unwrap_or_else(|| "Local audio".into());
                let subtitle = if local.loading {
                    "Opening file…".into()
                } else if local.error.is_some() {
                    "Playback unavailable".into()
                } else if local.format.is_empty() {
                    "On this device".into()
                } else {
                    format!("{} · On this device", local.format)
                };
                let (title, subtitle) = if let Some((title, artist)) = server {
                    (
                        title.clone(),
                        if artist.is_empty() {
                            "From your server".into()
                        } else {
                            artist.clone()
                        },
                    )
                } else if local.path.as_deref().is_some_and(crate::open_music::is_sample)
                    && !local.loading && local.error.is_none()
                {
                    (title, crate::open_music::ARTIST.into())
                } else {
                    (title, subtitle)
                };
                let duration = local.duration.map(ms).unwrap_or(0);
                let in_library = local
                    .path
                    .as_ref()
                    .is_some_and(|p| entries.iter().any(|entry| &entry.path == p));
                let worker_queue = self.local_audio.queue_owned();
                let can_toggle_modes = server.is_none() && (in_library || worker_queue);
                let queue_count = self.local_audio.queue_session().map_or(0, |q| q.paths().len());
                TransportInfo {
                    source: "local",
                    title,
                    subtitle,
                    playing: local.playing,
                    position_ms: ms(local.position),
                    duration_ms: duration,
                    shuffle: can_toggle_modes && self.transport.local_shuffle,
                    repeat: if can_toggle_modes {
                        mode(self.transport.local_repeat)
                    } else {
                        "off"
                    },
                    can_play: local.path.is_some() || (server.is_none() && !entries.is_empty()),
                    can_skip: server.is_none() && (if worker_queue {
                        queue_count > 1
                    } else {
                        entries.len() > 1 || (!entries.is_empty() && !in_library)
                    }),
                    can_seek: local.seekable && duration > 0,
                    can_toggle_modes,
                }
            }
            Route::Spotify if self.premium => {
                let playback = self.playback.as_ref();
                let has_track = playback.is_some_and(|p| !p.track_name.is_empty());
                let duration = playback.map(|p| p.duration_ms).unwrap_or(0);
                TransportInfo {
                    source: "spotify",
                    title: playback
                        .filter(|_| has_track)
                        .map(|p| p.track_name.clone())
                        .unwrap_or_else(|| "Nothing playing".into()),
                    subtitle: playback
                        .filter(|p| !p.artists.is_empty())
                        .map(|p| p.artists.clone())
                        .unwrap_or_else(|| "Spotify".into()),
                    playing: playback.is_some_and(|p| p.is_playing),
                    position_ms: playback.map(|p| progress(p, self.playback_at)).unwrap_or(0),
                    duration_ms: duration,
                    shuffle: self.shuffle,
                    repeat: mode(self.repeat),
                    can_play: has_track,
                    can_skip: has_track,
                    can_seek: has_track && duration > 0,
                    can_toggle_modes: has_track,
                }
            }
            _ => TransportInfo {
                source: "idle",
                title: "Nothing playing".into(),
                subtitle: "Pick a track to get started".into(),
                playing: false,
                position_ms: 0,
                duration_ms: 0,
                shuffle: self.transport.local_shuffle && self.transport.route != Route::Spotify,
                repeat: "off",
                can_play: self.transport.route != Route::Spotify && !entries.is_empty(),
                can_skip: false,
                can_seek: false,
                can_toggle_modes: self.transport.route != Route::Spotify && !entries.is_empty(),
            },
        }
    }

    pub fn apply_transport(&mut self, action: Action) -> bool {
        #[cfg(not(target_os = "android"))]
        if self.server_stream.is_some() {
            return self.stream_action(action);
        }
        let cancelled = action == Action::Stop && self.cancel_server_playback();
        let info = self.transport_info();
        if !match action {
            Action::Play | Action::Pause | Action::Toggle | Action::Stop => info.can_play,
            Action::Next | Action::Previous => info.can_skip,
            Action::Seek(_) | Action::SeekRelative(_) => info.can_seek,
            Action::Shuffle | Action::Repeat => info.can_toggle_modes,
        } {
            return cancelled;
        }
        match info.source {
            "local" => match action {
                Action::Play | Action::Toggle if self.local_audio.snapshot().path.is_none() => {
                    self.play_first_local()
                }
                Action::Play => {
                    self.local_audio.play();
                    true
                }
                Action::Pause => {
                    self.local_audio.pause();
                    true
                }
                Action::Toggle => {
                    self.local_audio.toggle();
                    true
                }
                Action::Stop => {
                    self.discovery.listens.break_run();
                    self.checkpoint_local_queue(true);
                    self.queue_panel_open = false;
                    self.local_audio.stop();
                    true
                }
                Action::Seek(pos) => {
                    self.discovery.listens.discontinuity();
                    self.local_audio
                        .seek(Duration::from_millis(u64::from(pos.min(info.duration_ms))));
                    true
                }
                Action::SeekRelative(offset) => {
                    self.discovery.listens.discontinuity();
                    self.local_audio.seek_relative(offset);
                    true
                }
                Action::Next | Action::Previous => {
                    let forward = action == Action::Next;
                    let wrap = self.transport.local_repeat != RepeatMode::Off;
                    let local = self.local_audio.snapshot();
                    if !forward && info.position_ms > 3_000 && local.seekable {
                        self.discovery.listens.discontinuity();
                        self.local_audio.seek(Duration::ZERO);
                        return true;
                    }
                    if self.local_audio.queue_owned() {
                        return if forward { self.local_audio.queue_next() } else { self.local_audio.queue_previous() };
                    }
                    self.skip_local(forward, wrap)
                }
                Action::Shuffle => {
                    self.transport
                        .set_local_shuffle(!self.transport.local_shuffle);
                    self.sync_local_queue_modes();
                    true
                }
                Action::Repeat => {
                    self.transport.local_repeat = self.transport.local_repeat.next();
                    self.sync_local_queue_modes();
                    true
                }
            },
            "spotify" => self.apply_spotify_action(action, &info),
            _ if matches!(action, Action::Play | Action::Toggle) => self.play_first_local(),
            _ if action == Action::Shuffle => {
                self.transport.set_local_shuffle(!self.transport.local_shuffle);
                true
            }
            _ => cancelled,
        }
    }

    pub fn transport_key(&mut self, event: &KeyEvent) -> bool {
        keyboard_action(event).is_some_and(|action| self.apply_transport(action))
    }

    /// Stage the next order before EOF, after draining the audio worker's events.
    /// The audio worker is the sole automatic advancement authority.
    pub fn poll_transport(&mut self) -> bool {
        if self.server_stream_ui().is_some() {
            return false;
        }
        if self.active_route() != Route::Local {
            return false;
        }
        let Some(current) = self.local_audio.snapshot().path.clone() else {
            return false;
        };
        if self.local_audio.snapshot().loading {
            return false;
        }
        let marker = (self.local_audio.track_key(), current.clone());
        let changed = self.transport.observed_local.as_ref() != Some(&marker);
        if changed {
            if self.server_track_label.is_none() {
                self.local_covers.request(&current);
            }
            self.transport.observed_local = Some(marker);
        }
        if self.local_audio.queue_owned() {
            self.sync_local_queue_modes();
        } else {
            self.stage_local_order(current);
        }
        changed
    }

    pub(crate) fn stage_local_order(&mut self, current: PathBuf) {
        if self.local_audio.queue_owned() {
            return;
        }
        if self.server_track_label.is_some()
            || !self
                .library
                .entries()
                .iter()
                .any(|entry| entry.path == current)
        {
            self.local_audio.stage_next(vec![], 0, false);
            return;
        }
        let (candidates, seconds, loop_order) = match self.transport.local_finish() {
            // A one-track repeat restarts cleanly instead of mixing a recording with itself.
            LocalFinish::Replay => (vec![current], 0, true),
            LocalFinish::Advance { wrap } => {
                let files = self.library_paths();
                let order = self.transport.ordered(&files, Some(current.as_path()));
                (
                    ordered_candidates(order, Some(current.as_path()), true, wrap, wrap),
                    self.transport.crossfade_seconds,
                    wrap,
                )
            }
            LocalFinish::Stop => (vec![], 0, false),
        };
        self.local_audio.stage_next(candidates, seconds, loop_order);
    }

    fn library_paths(&self) -> Vec<PathBuf> {
        self.library
            .entries()
            .iter()
            .map(|entry| entry.path.clone())
            .collect()
    }

    fn play_first_local(&mut self) -> bool {
        let files = self.library_paths();
        if files.is_empty() {
            return false;
        }
        let shuffle = self.transport.local_shuffle;
        self.begin_local_queue(files, if shuffle { None } else { Some(0) }, shuffle)
    }

    pub(crate) fn sync_local_queue_modes(&mut self) {
        let modes = self.transport.queue_modes();
        self.local_audio.set_queue_modes(
            self.transport.local_shuffle, modes.repeat, modes.autoplay, modes.crossfade_seconds,
        );
    }

    fn skip_local(&mut self, forward: bool, wrap: bool) -> bool {
        let current = self.local_audio.snapshot().path.clone();
        let files = self.library_paths();
        let order = self.transport.ordered(&files, current.as_deref());
        let candidates = ordered_candidates(order, current.as_deref(), forward, wrap, false);
        self.play_local_candidates(candidates)
    }

    fn play_local_candidates(&mut self, paths: Vec<PathBuf>) -> bool {
        let Some(first) = paths.first() else {
            return false;
        };
        if paths.len() == 1 {
            self.play_local(first.clone());
            return true;
        }
        // Same local handoff as State::play_local, followed by a bounded fallback order.
        self.cancel_server_playback();
        self.local_covers.request(first);
        if self.premium && self.playback.as_ref().is_some_and(|v| v.is_playing) {
            self.send(Cmd::Pause);
        }
        self.transport.use_local();
        self.discovery.listens.break_run();
        self.server_track_label = None;
        self.source.current_track = None;
        self.local_audio.open_candidates(paths);
        #[cfg(target_os = "android")]
        if let Some(current) = self.local_audio.snapshot().path.clone() { self.stage_local_order(current); }
        true
    }

    fn apply_spotify_action(&mut self, action: Action, info: &TransportInfo) -> bool {
        let cmd = match action {
            Action::Play if info.playing => return true,
            Action::Pause | Action::Stop if !info.playing => return true,
            Action::Play | Action::Pause | Action::Stop | Action::Toggle => {
                let play = action == Action::Play || (action == Action::Toggle && !info.playing);
                if let Some(playback) = &mut self.playback {
                    playback.progress_ms = info.position_ms;
                    playback.is_playing = play;
                }
                self.playback_at = Some(Instant::now());
                if play { Cmd::Resume } else { Cmd::Pause }
            }
            Action::Next | Action::Previous => {
                let forward = action == Action::Next;
                if let Some(cursor) = self.transport.demo_cursor {
                    let next = if forward {
                        (cursor + 1) % DEMO.len()
                    } else {
                        (cursor + DEMO.len() - 1) % DEMO.len()
                    };
                    self.set_demo_track(next, 0, info.playing);
                    return true;
                }
                if forward { Cmd::Next } else { Cmd::Prev }
            }
            Action::Seek(target) => {
                let target = target.min(info.duration_ms);
                if let Some(playback) = &mut self.playback {
                    playback.progress_ms = target;
                }
                self.playback_at = Some(Instant::now());
                Cmd::Seek(target)
            }
            Action::SeekRelative(delta) => {
                return self.apply_spotify_action(
                    Action::Seek(info.position_ms.saturating_add_signed(delta)),
                    info,
                );
            }
            Action::Shuffle => {
                self.shuffle = !self.shuffle;
                Cmd::Shuffle(self.shuffle)
            }
            Action::Repeat => {
                self.repeat = self.repeat.next();
                Cmd::Repeat(self.repeat)
            }
        };
        if !self.demo {
            self.send(cmd);
        }
        true
    }

    pub fn seed_transport_demo(&mut self) {
        self.seed();
        self.premium = true;
        self.transport.use_spotify();
        self.set_demo_track(0, 64_000, true);
    }

    fn set_demo_track(&mut self, at: usize, progress_ms: u32, playing: bool) {
        let (title, artist, duration_ms) = DEMO[at];
        self.transport.demo_cursor = Some(at);
        self.playback_at = Some(Instant::now());
        self.playback = Some(PlaybackView {
            is_playing: playing,
            track_name: title.into(),
            artists: artist.into(),
            progress_ms,
            duration_ms,
            device_name: "Sillypee demo player".into(),
            ..PlaybackView::default()
        });
    }
}

const DEMO: [(&str, &str, u32); 4] = [
    ("Midnight City", "M83", 244_000),
    ("Intro", "The xx", 127_000),
    ("A Real Hero", "College, Electric Youth", 267_000),
    ("Nightcall", "Kavinsky", 258_000),
];

fn index_of(files: &[PathBuf], current: Option<&Path>) -> Option<usize> {
    files
        .iter()
        .position(|file| Some(file.as_path()) == current)
}

#[cfg(test)]
fn neighbour(
    files: &[PathBuf],
    current: Option<&Path>,
    forward: bool,
    wrap: bool,
) -> Option<PathBuf> {
    ordered_candidates(files, current, forward, wrap, false)
        .into_iter()
        .next()
}

fn ordered_candidates(
    files: &[PathBuf],
    current: Option<&Path>,
    forward: bool,
    wrap: bool,
    include_self: bool,
) -> Vec<PathBuf> {
    let Some(index) = index_of(files, current) else {
        return if forward {
            files.to_vec()
        } else {
            files.iter().rev().cloned().collect()
        };
    };
    let mut result = if forward {
        files[index + 1..].to_vec()
    } else {
        files[..index].iter().rev().cloned().collect()
    };
    if wrap {
        if forward {
            result.extend_from_slice(&files[..index]);
        } else {
            result.extend(files[index + 1..].iter().rev().cloned());
        }
        if include_self {
            result.push(files[index].clone());
        }
    }
    result
}

fn ms(duration: Duration) -> u32 {
    duration.as_millis().min(u32::MAX as u128) as u32
}

fn progress(playback: &PlaybackView, at: Option<Instant>) -> u32 {
    let elapsed = if playback.is_playing {
        at.map(|t| ms(t.elapsed())).unwrap_or(0)
    } else {
        0
    };
    playback
        .progress_ms
        .saturating_add(elapsed)
        .min(playback.duration_ms)
}

fn mode(mode: RepeatMode) -> &'static str {
    match mode {
        RepeatMode::Off => "off",
        RepeatMode::Context => "all",
        RepeatMode::Track => "one",
    }
}

fn keyboard_action(event: &KeyEvent) -> Option<Action> {
    match event.key {
        Key::Media(media) => {
            return Some(match media {
                MediaKey::PlayPause => Action::Toggle,
                MediaKey::Play => Action::Play,
                MediaKey::Pause => Action::Pause,
                MediaKey::Next => Action::Next,
                MediaKey::Previous => Action::Previous,
                MediaKey::Stop => Action::Stop,
                MediaKey::FastForward => Action::SeekRelative(5_000),
                MediaKey::Rewind => Action::SeekRelative(-5_000),
                _ => return None,
            });
        }
        _ => {}
    }
    let m = event.mods;
    let plain_mod = (m.cmd || m.ctrl) && !m.alt && !(m.logo && m.ctrl);
    if !plain_mod {
        return None;
    }
    let space = event.is_command(' ') || matches!(&event.key, Key::Text(t) if t == " ");
    if space && !m.shift {
        return Some(Action::Toggle);
    }
    match (&event.key, m.shift) {
        (Key::Left, false) => Some(Action::Previous),
        (Key::Right, false) => Some(Action::Next),
        (Key::Left, true) => Some(Action::SeekRelative(-5_000)),
        (Key::Right, true) => Some(Action::SeekRelative(5_000)),
        (_, true) if event.is_command('s') => Some(Action::Shuffle),
        (_, true) if event.is_command('r') => Some(Action::Repeat),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rune::Mods;

    #[test]
    fn autoplay_off_stops_at_end_unless_repeat_is_explicit() {
        let mut t = Transport::default();
        assert_eq!(t.local_finish(), LocalFinish::Advance { wrap: false });
        t.set_autoplay(false);
        assert_eq!(t.local_finish(), LocalFinish::Stop);
        t.local_repeat = RepeatMode::Track;
        assert_eq!(t.local_finish(), LocalFinish::Replay);
        t.local_repeat = RepeatMode::Context;
        assert_eq!(t.local_finish(), LocalFinish::Advance { wrap: true });
    }

    #[test]
    fn shortcuts_ignore_typing_and_altgr() {
        let key = |key, mods| keyboard_action(&KeyEvent { key, mods });
        assert_eq!(key(Key::Text(" ".into()), Mods::NONE), None);
        assert_eq!(key(Key::Right, Mods::SHIFT), None);
        assert_eq!(key(Key::Text(" ".into()), Mods::CTRL), Some(Action::Toggle));
        assert_eq!(
            key(Key::Command(' '), Mods::CMD | Mods::CTRL),
            Some(Action::Toggle)
        );
        assert_eq!(
            key(Key::Command(' '), Mods::CMD | Mods::CTRL | Mods::ALT),
            None
        );
        assert_eq!(key(Key::Left, Mods::CMD), Some(Action::Previous));
        assert_eq!(
            key(Key::Right, Mods::CMD | Mods::SHIFT),
            Some(Action::SeekRelative(5_000))
        );
        assert_eq!(
            key(Key::Command('s'), Mods::CMD | Mods::SHIFT),
            Some(Action::Shuffle)
        );
        assert_eq!(
            key(Key::Media(MediaKey::Pause), Mods::NONE),
            Some(Action::Pause)
        );
    }

    #[test]
    fn ordered_and_shuffled_neighbors_are_reversible_and_respect_wrap() {
        let files: Vec<_> = ["1.mp3", "2.mp3", "3.flac"]
            .into_iter()
            .map(PathBuf::from)
            .collect();
        assert_eq!(
            neighbour(&files, Some(&files[1]), true, false),
            Some(files[2].clone())
        );
        assert_eq!(neighbour(&files, Some(&files[2]), true, false), None);
        assert_eq!(
            neighbour(&files, Some(&files[2]), true, true),
            Some(files[0].clone())
        );
        let mut t = Transport {
            local_shuffle: true,
            random: 123,
            ..Transport::default()
        };
        let next = t
            .neighbour(files.clone(), Some(&files[1]), true, false)
            .unwrap();
        assert_ne!(&next, &files[1]);
        assert_eq!(
            t.neighbour(files.clone(), Some(&next), false, false),
            Some(files[1].clone())
        );
    }

    #[test]
    fn transport_demo_has_idempotent_pause_and_live_controls() {
        let mut state = State::new();
        state.seed_transport_demo();
        assert!(state.apply_transport(Action::Pause));
        assert!(state.apply_transport(Action::Pause));
        assert!(!state.transport_info().playing);
        assert!(state.apply_transport(Action::Seek(12_000)));
        assert!(state.apply_transport(Action::SeekRelative(-5_000)));
        assert_eq!(state.transport_info().position_ms, 7_000);
        assert!(state.apply_transport(Action::Next));
        assert_eq!(state.transport_info().title, "Intro");
        assert!(state.apply_transport(Action::Repeat));
        assert_eq!(state.transport_info().repeat, "all");
        assert!(state.apply_transport(Action::Play));
        assert!(state.apply_transport(Action::Play));
        assert!(state.transport_info().playing);
    }

    #[test]
    fn locally_selected_source_never_resumes_paused_spotify() {
        let mut state = State::new();
        state.seed_transport_demo();
        assert!(state.apply_transport(Action::Pause));
        state.transport.use_local();
        assert_eq!(state.transport_info().source, "local");
        assert!(!state.apply_transport(Action::Play));
        assert!(!state.playback.unwrap().is_playing);
    }
}
