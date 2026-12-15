//! Local playback reads only a user-selected MP3 or FLAC from disk.
//! It neither starts the Spotify backend nor opens a network stream.

#[path = "local_eq.rs"]
mod local_eq;
#[path = "local_gapless.rs"]
mod local_gapless;
#[path = "local_speed.rs"]
mod local_speed;
#[cfg(target_os = "android")]
use crate::android_output::Output as OutputStream;
use crate::{
    playback_bookmarks::TrackKey,
    queue_order::{Direction, Plan, Selection},
    queue_session::QueueSession,
    replay_gain::{self, Mode, Tags},
};
pub use local_eq::EqPreset;
use local_eq::{EqControl, Equalized};
pub(crate) use local_speed::PlaybackRate;
use rodio::{Decoder, Sink, Source};
#[cfg(not(target_os = "android"))]
use rodio::{OutputStream, OutputStreamBuilder};
use std::{
    collections::VecDeque,
    fs::{self, File},
    io::BufReader,
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU8, AtomicU64, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread,
    time::{Duration, Instant},
};

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct AudioSnapshot {
    pub path: Option<PathBuf>,
    pub format: String,
    #[cfg(target_os = "android")]
    pub(crate) display_title: String,
    pub bytes: u64,
    pub sample_rate: u32,
    pub channels: u16,
    pub duration: Option<Duration>,
    pub position: Duration,
    pub playing: bool,
    pub loading: bool,
    pub seekable: bool,
    pub(crate) playback_rate: PlaybackRate,
    pub(crate) playback_rate_eligible: bool,
    playback_rate_ack: u64,
    pub(crate) sleep_timer_eligible: bool,
    pub(crate) sleep_timer: SleepTimerState,
    pub(crate) bookmark_key: Option<TrackKey>,
    pub(crate) sequence: u64,
    pub(crate) occurrence: Option<Selection>,
    pub(crate) crossfading: bool,
    ended: bool,
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SleepTimerMode {
    Minutes(u8),
    EndOfTrack,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum SleepTimerState {
    #[default]
    Off,
    Countdown {
        remaining_secs: u32,
    },
    EndOfTrack,
    Finished,
}

#[derive(Clone, Copy, Debug, Default)]
enum SleepTimer {
    #[default]
    Off,
    Deadline(SleepDeadline),
    EndOfTrack((u64, u64)),
    Finished,
}

#[derive(Clone, Copy, Debug)]
struct SleepDeadline {
    fallback: Instant,
    #[cfg(target_os = "android")]
    since_boot: Option<Duration>,
}

impl SleepDeadline {
    fn new(now: Instant, length: Duration) -> Self {
        Self {
            fallback: now + length,
            #[cfg(target_os = "android")]
            since_boot: android_boot_elapsed().and_then(|clock| clock.checked_add(length)),
        }
    }

    fn left(self, now: Instant) -> Duration {
        #[cfg(target_os = "android")]
        if let Some(deadline) = self.since_boot
            && let Some(clock) = android_boot_elapsed()
        {
            return deadline.saturating_sub(clock);
        }
        self.fallback.saturating_duration_since(now)
    }
}

#[cfg(target_os = "android")]
fn android_boot_elapsed() -> Option<Duration> {
    let mut time = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    // CLOCK_BOOTTIME includes suspend but does not create a timer or wake the
    // device; the kernel writes a timespec to this valid local address.
    if unsafe { libc::clock_gettime(libc::CLOCK_BOOTTIME, &mut time) } != 0 {
        return None;
    }
    let seconds = u64::try_from(time.tv_sec).ok()?;
    let nanos = u32::try_from(time.tv_nsec).ok()?;
    (nanos < 1_000_000_000).then(|| Duration::new(seconds, nanos))
}

impl SleepTimer {
    fn expires(self, now: Instant) -> bool {
        matches!(self, Self::Deadline(deadline) if deadline.left(now).is_zero())
    }

    fn pins(self, key: (u64, u64)) -> bool {
        matches!(self, Self::EndOfTrack(track) if track == key)
    }

    fn wait(self, now: Instant, visible: bool) -> Option<Duration> {
        let Self::Deadline(deadline) = self else {
            return None;
        };
        let left = deadline.left(now);
        if visible {
            // Wake only when the whole-second label changes (or it expires).
            Some(Duration::from_nanos(u64::from(left.subsec_nanos())).max(
                if left.subsec_nanos() == 0 {
                    left.min(Duration::from_secs(1))
                } else {
                    Duration::ZERO
                },
            ))
        } else {
            Some(left)
        }
    }

    fn state(self, now: Instant) -> SleepTimerState {
        match self {
            Self::Off => SleepTimerState::Off,
            Self::Finished => SleepTimerState::Finished,
            Self::EndOfTrack(_) => SleepTimerState::EndOfTrack,
            Self::Deadline(deadline) => {
                let left = deadline.left(now);
                SleepTimerState::Countdown {
                    remaining_secs: left
                        .as_secs()
                        .saturating_add(u64::from(left.subsec_nanos() != 0))
                        .min(u64::from(u32::MAX)) as u32,
                }
            }
        }
    }
}

#[derive(Default)]
pub struct LocalAudio {
    snapshot: AudioSnapshot,
    worker: Option<Worker>,
    file_revision: u64,
    equalizer: EqControl,
    replay_gain: ReplayControl,
    sent_plan: Option<NextPlan>,
    queue_owned: bool,
    confirmed_queue: Option<Arc<QueueSession>>,
    sent_queue_modes: Option<(bool, QueueModes)>,
    rate_request_id: u64,
    rate_requested: Option<((u64, u64), u64, PlaybackRate)>,
    bookmark_request_id: u64,
    bookmark_result: Option<(u64, Receiver<Result<(), String>>)>,
    gapless_enabled: bool,
    handoff_epoch: Arc<AtomicU64>,
    requested_revision: Arc<AtomicU64>,
    #[cfg(target_os = "android")]
    pub(crate) wake: Option<rune::Waker>,
}

struct Worker {
    commands: Sender<Command>,
    #[cfg(not(target_os = "android"))]
    updates: Receiver<WorkerUpdate>,
    #[cfg(target_os = "android")]
    updates: std::sync::Arc<std::sync::Mutex<Option<WorkerUpdate>>>,
}

type WorkerUpdate = (u64, AudioSnapshot, Option<Arc<QueueSession>>);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum QueueRepeat {
    #[default]
    Off,
    All,
    One,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct QueueModes {
    pub repeat: QueueRepeat,
    pub autoplay: bool,
    pub crossfade_seconds: u8,
}

impl Default for QueueModes {
    fn default() -> Self {
        Self {
            repeat: QueueRepeat::Off,
            autoplay: true,
            crossfade_seconds: 0,
        }
    }
}
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NextPlan {
    key: (u64, u64),
    current: PathBuf,
    candidates: Vec<PathBuf>,
    seconds: u8,
    loop_order: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum FileOrigin {
    #[default]
    OnDevice,
    ServerBuffer,
}

pub(crate) enum Command {
    Open(u64, Vec<PathBuf>, FileOrigin),
    OpenQueue(u64, QueueSession, bool, QueueModes),
    QueueSettings(u64, bool, QueueModes),
    MoveQueue(u64, Direction),
    Gapless(bool),
    SetPlaybackRate((u64, u64), u64, PlaybackRate),
    StartSleepTimer((u64, u64), SleepTimerMode),
    CancelSleepTimer,
    #[cfg(test)]
    TestSleepDeadline(Duration),
    #[cfg(target_os = "android")]
    RefreshSleepTimer,
    Stamped(u64, Box<Command>),
    StopGeneration(u64),
    Plan(NextPlan),
    #[cfg(target_os = "android")]
    SeekCurrent(Duration),
    #[cfg(target_os = "android")]
    Label(u64, String),
    #[cfg(target_os = "android")]
    Retire,
    SetPlaying(bool),
    Toggle,
    #[cfg(target_os = "android")]
    Stop,
    Seek((u64, u64), Duration),
    SeekBookmark((u64, u64), TrackKey, Duration, Sender<Result<(), String>>),
    SeekRelative((u64, u64), i32),
}

impl LocalAudio {
    /// Apply the EQ to future samples without reopening or restarting playback.
    pub fn configure_eq(&self, preset: EqPreset, bypass_flac: bool) {
        self.equalizer.set(preset, bypass_flac);
    }

    /// Only compatible worker-owned local FLAC occurrences can be joined.
    /// A nonzero crossfade takes precedence, and an already playing ordinary
    /// source is never restarted just to enable the next boundary.
    pub(crate) fn set_gapless(&mut self, enabled: bool) {
        if self.gapless_enabled == enabled {
            return;
        }
        self.gapless_enabled = enabled;
        if self.worker.is_some() {
            self.send(Command::Gapless(enabled));
        }
    }

    /// ReplayGain is frozen for each playing occurrence, not a live volume
    /// change. Store only the desired mode; no worker is opened for settings.
    pub(crate) fn set_replay_gain(&self, mode: Mode) {
        self.replay_gain.set(mode);
    }

    pub(crate) fn open_server_buffer(&mut self, path: PathBuf) {
        self.open_files(vec![path], FileOrigin::ServerBuffer);
    }

    pub fn open(&mut self, path: impl Into<PathBuf>) {
        self.open_candidates(vec![path.into()]);
    }

    /// Try the first selection, then skip unreadable files in the requested order.
    pub fn open_candidates(&mut self, paths: Vec<PathBuf>) {
        self.open_files(paths, FileOrigin::OnDevice);
    }

    fn open_files(&mut self, paths: Vec<PathBuf>, origin: FileOrigin) {
        let Some(path) = paths.first().cloned() else {
            return;
        };
        self.file_revision = self.file_revision.wrapping_add(1);
        self.sent_plan = None;
        self.queue_owned = false;
        self.confirmed_queue = None;
        self.sent_queue_modes = None;
        self.snapshot = initial_snapshot(path);
        self.snapshot.loading = true;
        self.send(Command::Open(self.file_revision, paths, origin));
    }

    pub(crate) fn open_queue(&mut self, session: QueueSession, start_paused: bool) {
        self.open_queue_with_modes(session, start_paused, QueueModes::default());
    }

    pub(crate) fn open_queue_with_modes(
        &mut self,
        session: QueueSession,
        start_paused: bool,
        modes: QueueModes,
    ) {
        let plan = session.start_plan();
        let Some(first) = plan
            .candidates()
            .first()
            .and_then(|selection| session.path(*selection))
        else {
            return;
        };
        self.file_revision = self.file_revision.wrapping_add(1);
        self.sent_plan = None;
        self.queue_owned = true;
        self.confirmed_queue = None;
        self.snapshot = initial_snapshot(first.to_owned());
        self.snapshot.loading = true;
        self.sent_queue_modes = Some((session.shuffle(), modes));
        self.send(Command::OpenQueue(
            self.file_revision,
            session,
            start_paused,
            modes,
        ));
    }

    pub(crate) fn queue_owned(&self) -> bool {
        self.queue_owned
    }

    pub(crate) fn queue_session(&self) -> Option<&QueueSession> {
        self.confirmed_queue.as_deref()
    }

    pub(crate) fn queue_ack(&self) -> Option<Arc<QueueSession>> {
        self.confirmed_queue.clone()
    }

    pub(crate) fn set_queue_modes(
        &mut self,
        shuffle: bool,
        repeat: QueueRepeat,
        autoplay: bool,
        crossfade_seconds: u8,
    ) {
        let modes = QueueModes {
            repeat,
            autoplay,
            crossfade_seconds: crossfade_seconds.min(12),
        };
        if self.queue_owned && self.sent_queue_modes != Some((shuffle, modes)) {
            self.sent_queue_modes = Some((shuffle, modes));
            self.send(Command::QueueSettings(self.file_revision, shuffle, modes));
        }
    }

    fn queue_move(&mut self, direction: Direction) -> bool {
        if !self.queue_owned {
            return false;
        }
        self.send(Command::MoveQueue(self.file_revision, direction));
        true
    }

    pub(crate) fn queue_next(&mut self) -> bool {
        self.queue_move(Direction::Next)
    }

    pub(crate) fn queue_previous(&mut self) -> bool {
        self.queue_move(Direction::Previous)
    }

    pub(crate) fn track_key(&self) -> (u64, u64) {
        (self.file_revision, self.snapshot.sequence)
    }

    /// stage a follow-on order only for the exact track this snapshot describes.
    pub(crate) fn stage_next(&mut self, candidates: Vec<PathBuf>, seconds: u8, loop_order: bool) {
        let Some(current) = self.snapshot.path.clone() else {
            return;
        };
        if self.worker.is_none() || self.queue_owned {
            return;
        }
        let plan = NextPlan {
            key: self.track_key(),
            current,
            candidates,
            seconds: seconds.min(12),
            loop_order,
        };
        if self.sent_plan.as_ref() != Some(&plan) {
            self.sent_plan = Some(plan.clone());
            self.send(Command::Plan(plan));
        }
    }

    #[cfg(target_os = "android")]
    pub(crate) fn label(&mut self, title: String) {
        self.send(Command::Label(self.file_revision, title));
    }

    pub fn toggle(&mut self) {
        if self.snapshot.path.is_some() {
            self.send(Command::Toggle);
        }
    }

    pub fn play(&mut self) {
        if self.snapshot.path.is_some() {
            self.send(Command::SetPlaying(true));
        }
    }

    pub fn pause(&mut self) {
        if self.snapshot.path.is_some() {
            self.send(Command::SetPlaying(false));
        }
    }

    pub fn stop(&mut self) {
        if self.worker.is_some() {
            self.file_revision = self.file_revision.wrapping_add(1);
            self.sent_plan = None;
            self.queue_owned = false;
            self.confirmed_queue = None;
            self.sent_queue_modes = None;
            self.snapshot.occurrence = None;
            self.snapshot.bookmark_key = None;
            self.snapshot.playback_rate = PlaybackRate::X100;
            self.snapshot.playback_rate_eligible = false;
            self.snapshot.sleep_timer = SleepTimerState::Off;
            self.snapshot.sleep_timer_eligible = false;
            self.send(Command::StopGeneration(self.file_revision));
        }
    }

    pub(crate) fn start_sleep_timer(&mut self, mode: SleepTimerMode) -> bool {
        if !self.snapshot.sleep_timer_eligible || self.snapshot.loading || self.worker.is_none() {
            return false;
        }
        if matches!(mode, SleepTimerMode::Minutes(minutes) if !matches!(minutes, 15 | 30 | 45 | 60))
        {
            return false;
        }
        self.send(Command::StartSleepTimer(self.track_key(), mode));
        true
    }

    pub(crate) fn cancel_sleep_timer(&mut self) {
        if self.worker.is_some() {
            self.send(Command::CancelSleepTimer);
        }
    }

    pub(crate) fn set_playback_rate(&mut self, rate: PlaybackRate) -> bool {
        if !self.snapshot.playback_rate_eligible || self.snapshot.loading || self.worker.is_none() {
            return false;
        }
        let key = self.track_key();
        let chosen = self
            .rate_requested
            .filter(|(track, _, _)| *track == key)
            .map_or(self.snapshot.playback_rate, |(_, _, pending)| pending);
        if chosen == rate {
            return true; // Do not invalidate an existing gapless linkage.
        }
        self.rate_request_id = self.rate_request_id.wrapping_add(1).max(1);
        let request = self.rate_request_id;
        self.rate_requested = Some((key, request, rate));
        self.send(Command::SetPlaybackRate(key, request, rate));
        true
    }

    pub fn seek(&mut self, position: Duration) {
        if self.snapshot.seekable {
            self.send(Command::Seek(self.track_key(), position));
        }
    }

    /// The caller polls for explicit decoder acknowledgment. This entry
    /// point never asks Android to resume a paused output to execute a seek.
    pub(crate) fn seek_bookmark(&mut self, identity: &TrackKey, position: Duration) -> Option<u64> {
        if self.worker.is_none()
            || self.snapshot.loading
            || !self.snapshot.seekable
            || self.snapshot.bookmark_key.as_ref() != Some(identity)
            || self.bookmark_result.is_some()
        {
            return None;
        }
        self.bookmark_request_id = self.bookmark_request_id.wrapping_add(1);
        let id = self.bookmark_request_id;
        let (send, receive) = mpsc::channel();
        self.bookmark_result = Some((id, receive));
        self.send(Command::SeekBookmark(
            self.track_key(),
            identity.clone(),
            position,
            send,
        ));
        Some(id)
    }

    pub(crate) fn take_bookmark_seek_result(&mut self) -> Option<(u64, Result<(), String>)> {
        let (id, result) = self.bookmark_result.as_ref()?;
        let result = match result.try_recv() {
            Ok(value) => value,
            Err(mpsc::TryRecvError::Empty) => return None,
            Err(mpsc::TryRecvError::Disconnected) => Err("The bookmark jump was cancelled.".into()),
        };
        let id = *id;
        self.bookmark_result = None;
        Some((id, result))
    }

    pub fn seek_relative(&mut self, offset_ms: i32) {
        if self.snapshot.seekable {
            self.send(Command::SeekRelative(self.track_key(), offset_ms));
        }
    }

    pub fn take_ended(&mut self) -> bool {
        std::mem::take(&mut self.snapshot.ended)
    }

    pub fn snapshot(&self) -> &AudioSnapshot {
        &self.snapshot
    }

    pub fn poll(&mut self) -> bool {
        let Some(worker) = self.worker.as_ref() else {
            return false;
        };
        #[cfg(target_os = "android")]
        {
            let mut slot = worker.updates.lock().unwrap();
            if let Some((id, snapshot, queue)) = slot.take()
                && id == self.file_revision
            {
                let changed =
                    snapshot != self.snapshot || queue_changed(&self.confirmed_queue, &queue);
                self.queue_owned = queue.is_some() || (snapshot.loading && self.queue_owned);
                if self.rate_requested.is_some_and(|(key, request, _)| {
                    key != (id, snapshot.sequence) || request == snapshot.playback_rate_ack
                }) {
                    self.rate_requested = None;
                }
                self.snapshot = snapshot;
                self.confirmed_queue = queue;
                return changed;
            }
            return false;
        }
        #[cfg(not(target_os = "android"))]
        let mut changed = false;
        #[cfg(not(target_os = "android"))]
        loop {
            match worker.updates.try_recv() {
                Ok((revision, snapshot, queue)) if revision == self.file_revision => {
                    changed |=
                        snapshot != self.snapshot || queue_changed(&self.confirmed_queue, &queue);
                    self.queue_owned = queue.is_some() || (snapshot.loading && self.queue_owned);
                    if self.rate_requested.is_some_and(|(key, request, _)| {
                        key != (revision, snapshot.sequence)
                            || request == snapshot.playback_rate_ack
                    }) {
                        self.rate_requested = None;
                    }
                    self.snapshot = snapshot;
                    self.confirmed_queue = queue;
                }
                Ok(_) => {}
                Err(mpsc::TryRecvError::Empty) => return changed,
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.worker = None;
                    self.failed("The local audio worker stopped unexpectedly.".into());
                    return true;
                }
            }
        }
    }

    fn send(&mut self, command: Command) {
        if let Command::Open(id, ..) | Command::OpenQueue(id, ..) | Command::StopGeneration(id) =
            &command
        {
            self.requested_revision.store(*id, Ordering::Release);
        }
        // Invalidate at request time, not when the audio worker eventually
        // dequeues the command. The sample source can be ahead of the UI.
        let command = if matches!(
            &command,
            Command::Open(..)
                | Command::OpenQueue(..)
                | Command::QueueSettings(..)
                | Command::MoveQueue(..)
                | Command::Gapless(..)
                | Command::SetPlaybackRate(..)
                | Command::StartSleepTimer(_, SleepTimerMode::EndOfTrack)
                | Command::StopGeneration(..)
                | Command::Seek(..)
                | Command::SeekRelative(..)
                | Command::SeekBookmark(..)
        ) {
            let epoch = self
                .handoff_epoch
                .fetch_add(1, Ordering::AcqRel)
                .wrapping_add(1);
            Command::Stamped(epoch, Box::new(command))
        } else {
            command
        };
        if self.worker.is_none() {
            let (commands, rx) = mpsc::channel();
            #[cfg(not(target_os = "android"))]
            let (tx, updates) = mpsc::channel();
            #[cfg(target_os = "android")]
            let updates = std::sync::Arc::new(std::sync::Mutex::new(None));
            #[cfg(target_os = "android")]
            let tx = std::sync::Arc::clone(&updates);
            #[cfg(target_os = "android")]
            let session = crate::android_playback::Session::register(commands.clone());
            #[cfg(target_os = "android")]
            let wake = self.wake.clone();
            let eq = self.equalizer.clone();
            let replay_gain = self.replay_gain.clone();
            let gapless = self.gapless_enabled;
            let epoch = Arc::clone(&self.handoff_epoch);
            let requested_revision = Arc::clone(&self.requested_revision);
            if let Err(e) = thread::Builder::new()
                .name("local-audio".into())
                .spawn(move || {
                    #[cfg(target_os = "android")]
                    audio_worker(
                        rx,
                        tx,
                        eq,
                        replay_gain,
                        gapless,
                        epoch,
                        requested_revision,
                        session,
                        wake,
                    );
                    #[cfg(not(target_os = "android"))]
                    audio_worker(rx, tx, eq, replay_gain, gapless, epoch, requested_revision);
                })
            {
                self.failed(format!("Couldn’t start local audio: {e}"));
                return;
            }
            self.worker = Some(Worker { commands, updates });
        }
        if let Some(worker) = &self.worker
            && worker.commands.send(command).is_err()
        {
            self.worker = None;
            self.failed("The local audio worker is no longer available.".into());
        }
    }

    fn failed(&mut self, error: String) {
        self.rate_requested = None;
        self.queue_owned = false;
        self.confirmed_queue = None;
        self.sent_queue_modes = None;
        self.snapshot.loading = false;
        self.snapshot.playing = false;
        self.snapshot.seekable = false;
        self.snapshot.bookmark_key = None;
        self.snapshot.playback_rate = PlaybackRate::X100;
        self.snapshot.playback_rate_eligible = false;
        self.snapshot.sleep_timer = SleepTimerState::Off;
        self.snapshot.sleep_timer_eligible = false;
        self.snapshot.ended = false;
        self.snapshot.error = Some(error);
    }
}

impl Drop for LocalAudio {
    fn drop(&mut self) {
        // Dropping or parking a profile cancels file preparation even before
        // the old worker observes its channel closing or Android retires it.
        self.handoff_epoch.fetch_add(1, Ordering::AcqRel);
        self.requested_revision.fetch_add(1, Ordering::AcqRel);
    }
}

fn queue_changed(a: &Option<Arc<QueueSession>>, b: &Option<Arc<QueueSession>>) -> bool {
    match (a, b) {
        (Some(a), Some(b)) => !Arc::ptr_eq(a, b),
        (None, None) => false,
        _ => true,
    }
}

#[cfg(target_os = "android")]
impl Drop for Worker {
    fn drop(&mut self) {
        let _ = self.commands.send(Command::Retire);
    }
}

#[derive(Clone, Default)]
struct ReplayControl(Arc<AtomicU8>);

impl ReplayControl {
    fn set(&self, mode: Mode) {
        let value = match mode {
            Mode::Off => 0,
            Mode::Track => 1,
            Mode::Album => 2,
        };
        self.0.store(value, Ordering::Release);
    }

    fn factor(&self, values: ReplayFactors) -> f32 {
        match self.0.load(Ordering::Acquire) {
            1 => values.track,
            2 => values.album,
            _ => 1.0,
        }
    }
}

/// Prepared on the disk/decoder worker. The callback reads an atomic choice
/// but never parses a FLAC tag or calculates a dB conversion.
#[derive(Clone, Copy, Debug)]
struct ReplayFactors {
    track: f32,
    album: f32,
}

impl Default for ReplayFactors {
    fn default() -> Self {
        Self {
            track: 1.0,
            album: 1.0,
        }
    }
}

impl ReplayFactors {
    fn from_tags(tags: Tags) -> Self {
        Self {
            track: tags.multiplier(Mode::Track),
            album: tags.multiplier(Mode::Album),
        }
    }

    fn from_file(file: &mut File) -> Self {
        Self::from_tags(replay_gain::read_flac_file(file))
    }
}

fn apply_replay_gain(sample: f32, factor: f32) -> f32 {
    if factor == 1.0 {
        sample
    } else {
        sample * factor
    }
}

// Keep normalization inside the source, separate from the outgoing/incoming
// sink volumes used for crossfade and from the downstream EQ and mixer.
struct TrackGain<S> {
    source: S,
    factor: f32,
}

impl<S: Source> Iterator for TrackGain<S> {
    type Item = f32;
    fn next(&mut self) -> Option<f32> {
        self.source
            .next()
            .map(|sample| apply_replay_gain(sample, self.factor))
    }
    fn size_hint(&self) -> (usize, Option<usize>) {
        self.source.size_hint()
    }
}

impl<S: Source> Source for TrackGain<S> {
    fn current_span_len(&self) -> Option<usize> {
        self.source.current_span_len()
    }
    fn channels(&self) -> u16 {
        self.source.channels()
    }
    fn sample_rate(&self) -> u32 {
        self.source.sample_rate()
    }
    fn total_duration(&self) -> Option<Duration> {
        self.source.total_duration()
    }
    fn try_seek(&mut self, pos: Duration) -> Result<(), rodio::source::SeekError> {
        self.source.try_seek(pos)
    }
}

struct Prepared {
    source: Decoder<BufReader<File>>,
    replay_factors: ReplayFactors,
    fixed_replay_gain: Option<f32>,
    info: AudioSnapshot,
    offset: Duration,
}

struct Deck {
    sink: Sink,
    info: AudioSnapshot,
    offset: Duration,
    gapless: Option<Arc<local_gapless::Segment>>,
    replay_gain: f32,
    tempo: Option<local_speed::TempoClock>,
    gapless_spare: Option<Arc<local_gapless::Segment>>,
}

impl Deck {
    fn position(&self) -> Duration {
        if let Some(tempo) = &self.tempo {
            return self.offset.saturating_add(tempo.elapsed());
        }
        self.gapless.as_ref().map_or_else(
            || self.offset.saturating_add(self.sink.get_pos()),
            |segment| segment.position(),
        )
    }
}

struct Blend {
    next: Deck,
    start: Duration,
    length: Duration,
}

struct GaplessJob {
    epoch: u64,
    info: AudioSnapshot,
    ready: Receiver<Option<Arc<local_gapless::Segment>>>,
}

struct GaplessPending {
    info: AudioSnapshot,
    segment: Arc<local_gapless::Segment>,
}

struct GaplessOpen {
    queue: QueueSession,
    deadline: Instant,
    paused: bool,
    modes: QueueModes,
    selected: Selection,
    epoch: u64,
    ready: Receiver<Option<Arc<local_gapless::Segment>>>,
}

#[derive(Default)]
struct Engine {
    revision: u64,
    snap: AudioSnapshot,
    origin: FileOrigin,
    sleep_timer: SleepTimer,
    #[cfg(target_os = "android")]
    sleep_end_drain: Option<Instant>,
    replay_gain: ReplayControl,
    active: Option<Deck>,
    blend: Option<Blend>,
    prepared: Option<Prepared>,
    queued: VecDeque<PathBuf>,
    queue: Option<QueueSession>,
    queue_ack: Option<Arc<QueueSession>>,
    queue_modes: QueueModes,
    queue_plan: Option<Plan>,
    queue_candidates: VecDeque<Selection>,
    gapless_enabled: bool,
    handoff_epoch: Arc<AtomicU64>,
    requested_revision: Arc<AtomicU64>,
    plan_epoch: u64,
    opening: Option<GaplessOpen>,
    gapless_attempted: bool,
    gapless_job: Option<GaplessJob>,
    gapless_pending: Option<GaplessPending>,
    gapless_ready: Option<GaplessPending>,
    gapless_busy: Arc<AtomicBool>,
    // Ensure the callback never owns the last reference during a seek/stop.
    retired_pcm: Vec<Arc<local_gapless::Segment>>,
    #[cfg(target_os = "android")]
    loop_order: Vec<PathBuf>,
    fade_for: Duration,
    skipped: bool,
    suppress_fade: bool,
    // Dropping the decks before the device keeps their lifetime tied to this shared mixer.
    stream: Option<OutputStream>,
    #[cfg(target_os = "android")]
    deferred_seek: Option<Duration>,
}

fn format_for(path: &Path) -> Option<&'static str> {
    let extension = path.extension()?.to_str()?;
    if extension.eq_ignore_ascii_case("flac") {
        Some("FLAC")
    } else if extension.eq_ignore_ascii_case("mp3") {
        Some("MP3")
    } else {
        None
    }
}

fn initial_snapshot(path: PathBuf) -> AudioSnapshot {
    AudioSnapshot {
        format: format_for(&path).unwrap_or_default().into(),
        #[cfg(target_os = "android")]
        display_title: path
            .file_stem()
            .and_then(|s| s.to_str())
            .unwrap_or("Audio track")
            .chars()
            .filter(|c| !c.is_control())
            .take(120)
            .collect(),
        path: Some(path),
        ..AudioSnapshot::default()
    }
}

fn prepare(path: PathBuf, origin: FileOrigin) -> Result<Prepared, String> {
    let format = format_for(&path).ok_or("Choose an MP3 or FLAC file.")?;
    // Typed and drag/drop paths share one identity with the canonical library index.
    let path = fs::canonicalize(path).map_err(|e| format!("Couldn’t find the file: {e}"))?;
    let metadata = fs::metadata(&path).map_err(|e| format!("Couldn’t read the file: {e}"))?;
    if !metadata.is_file() {
        return Err("Choose a regular MP3 or FLAC file.".into());
    }
    let mut file = File::open(&path).map_err(|e| format!("Couldn’t open the file: {e}"))?;
    let opened = file
        .metadata()
        .map_err(|e| format!("Couldn’t read the open file: {e}"))?;
    if !opened.is_file() {
        return Err("Choose a regular MP3 or FLAC file.".into());
    }
    let bookmark_key = if origin == FileOrigin::OnDevice {
        TrackKey::from_open_file(&path, &opened).ok()
    } else {
        None
    };
    let replay_factors = if format == "FLAC" && origin == FileOrigin::OnDevice {
        ReplayFactors::from_file(&mut file)
    } else {
        ReplayFactors::default()
    };
    let source = Decoder::try_from(file).map_err(|e| format!("Couldn’t decode the file: {e}"))?;
    let mut info = initial_snapshot(path);
    info.format = format.into();
    info.bytes = opened.len();
    info.bookmark_key = bookmark_key;
    info.sample_rate = source.sample_rate();
    info.channels = source.channels();
    info.duration = source.total_duration();
    Ok(Prepared {
        info,
        source,
        replay_factors,
        fixed_replay_gain: None,
        offset: Duration::ZERO,
    })
}

impl Engine {
    fn key(&self) -> (u64, u64) {
        (self.revision, self.snap.sequence)
    }

    fn deck(&mut self, p: Prepared, eq: &EqControl, gain: f32) -> Result<Deck, String> {
        self.deck_with_pcm(p, eq, gain, None)
    }

    fn deck_with_pcm(
        &mut self,
        p: Prepared,
        eq: &EqControl,
        gain: f32,
        gapless: Option<Arc<local_gapless::Segment>>,
    ) -> Result<Deck, String> {
        self.deck_at_rate(p, eq, gain, gapless, PlaybackRate::X100)
    }

    fn deck_at_rate(
        &mut self,
        p: Prepared,
        eq: &EqControl,
        gain: f32,
        gapless: Option<Arc<local_gapless::Segment>>,
        rate: PlaybackRate,
    ) -> Result<Deck, String> {
        if self.stream.is_none() {
            #[cfg(target_os = "android")]
            let stream = OutputStream::open()?;
            #[cfg(not(target_os = "android"))]
            let stream = {
                let mut stream = OutputStreamBuilder::open_default_stream()
                    .map_err(|e| format!("Couldn’t open a local audio output: {e}"))?;
                stream.log_on_drop(false);
                stream
            };
            self.stream = Some(stream);
        }
        let sink = Sink::connect_new(self.stream.as_ref().expect("open device").mixer());
        // A staged/restored deck must not emit a sample before successful
        // occurrence commit and the caller's initial play/pause decision.
        sink.pause();
        sink.set_volume(gain);
        let mut info = p.info;
        info.playback_rate = rate;
        let mut tempo = None;
        let replay_gain = p
            .fixed_replay_gain
            .unwrap_or_else(|| self.replay_gain.factor(p.replay_factors));
        if rate != PlaybackRate::X100 {
            let normalized = TrackGain {
                source: p.source,
                factor: replay_gain,
            };
            let (ready, clock) = local_speed::start(normalized, rate)?;
            sink.append(Equalized::new(ready, eq.clone(), info.format == "FLAC"));
            tempo = Some(clock);
        } else if let Some(segment) = &gapless {
            info.duration = Some(segment.duration());
            info.bookmark_key = segment.bookmark_key().cloned();
            let continuous = local_gapless::Continuous::new(
                Arc::clone(segment),
                p.offset,
                Arc::clone(&self.handoff_epoch),
                self.replay_gain.clone(),
            );
            sink.append(Equalized::new(continuous, eq.clone(), true));
        } else {
            let is_flac = info.format == "FLAC";
            let normalized = TrackGain {
                source: p.source,
                factor: replay_gain,
            };
            sink.append(Equalized::new(normalized, eq.clone(), is_flac));
        }
        Ok(Deck {
            sink,
            info,
            offset: p.offset,
            gapless,
            replay_gain,
            tempo,
            gapless_spare: None,
        })
    }

    fn activate(&mut self, deck: Deck, sequence: u64, playing: bool) {
        self.retire_active_pcm();
        self.discard_gapless();

        self.snap = deck.info.clone();
        self.snap.sequence = sequence;
        self.snap.position = deck.position();
        self.snap.playing = playing;
        self.snap.seekable = true;
        self.snap.playback_rate_eligible = self.origin == FileOrigin::OnDevice
            && self.snap.bookmark_key.is_some()
            && self.snap.duration.is_some()
            && local_speed::supports(self.snap.sample_rate, self.snap.channels);
        self.snap.sleep_timer_eligible = self.origin == FileOrigin::OnDevice;
        #[cfg(target_os = "android")]
        {
            // A paused scrub belongs to the previous occurrence, even when
            // the next occurrence points at the exact same file.
            self.deferred_seek = None;
        }
        self.active = Some(deck);
        self.blend = None;
        self.prepared = None;
        self.skipped = false;
        self.suppress_fade = false;
        if playing {
            let deck = self.active.as_ref().expect("active deck");
            if let Some(tempo) = &deck.tempo {
                tempo.running(true);
            }
            deck.sink.play();
        }
    }

    fn cancel_blend(&mut self, retry: bool) {
        if let Some(blend) = self.blend.take() {
            if retry {
                if let Some(selection) = blend.next.info.occurrence {
                    self.queue_candidates.push_front(selection);
                } else if let Some(path) = blend.next.info.path.clone() {
                    self.queued.push_front(path);
                }
            }
            if let Some(current) = &self.active {
                current.sink.set_volume(1.);
            }
        }
        self.snap.crossfading = false;
    }

    fn open(
        &mut self,
        revision: u64,
        candidates: Vec<PathBuf>,
        origin: FileOrigin,
        eq: &EqControl,
    ) {
        if self.requested_revision.load(Ordering::Acquire) != revision {
            return;
        }
        #[cfg(target_os = "android")]
        let resume_device = self.stream.is_some() && !self.snap.playing;
        self.retire_active_pcm();
        self.discard_gapless();
        self.active = None;
        self.blend = None;
        self.prepared = None;
        #[cfg(target_os = "android")]
        {
            self.deferred_seek = None;
            self.loop_order.clear();
        }
        self.queued.clear();
        self.clear_queue();
        self.skipped = false;
        self.suppress_fade = false;
        self.fade_for = Duration::ZERO;
        let Some(first) = candidates.first().cloned() else {
            return;
        };
        self.revision = revision;
        self.origin = origin;
        self.sleep_timer = SleepTimer::Off;
        self.snap = initial_snapshot(first);
        let mut last_error = None;
        for path in candidates {
            match prepare(path, self.origin) {
                Ok(p) => match self.deck(p, eq, 1.) {
                    Ok(deck) => {
                        if self.requested_revision.load(Ordering::Acquire) != revision {
                            return;
                        }
                        #[cfg(target_os = "android")]
                        if resume_device
                            && !self
                                .stream
                                .as_ref()
                                .is_some_and(|stream| stream.running(true))
                        {
                            last_error = Some("Android audio output could not start.".into());
                            break;
                        }
                        self.activate(deck, 0, true);
                        return;
                    }
                    Err(e) => {
                        last_error = Some(e);
                        break;
                    }
                },
                Err(e) => last_error = Some(e),
            }
        }
        self.snap.error = last_error;
        self.stream = None;
    }

    fn plan(&mut self, plan: NextPlan, eq: &EqControl) {
        if self.queue.is_some()
            || self.key() != plan.key
            || self.snap.path.as_ref() != Some(&plan.current)
        {
            return;
        }
        let keep_blend = plan.seconds != 0
            && self
                .blend
                .as_ref()
                .is_some_and(|overlap| overlap.next.info.path.as_ref() == plan.candidates.first());
        if !keep_blend {
            self.cancel_blend(false);
        }
        let ready_for_same = self
            .prepared
            .as_ref()
            .is_some_and(|p| p.info.path.as_ref() == plan.candidates.first());
        if !ready_for_same {
            self.prepared = None;
        }
        #[cfg(target_os = "android")]
        {
            self.loop_order = if plan.loop_order {
                plan.candidates.clone()
            } else {
                Vec::new()
            };
        }
        self.queued = plan
            .candidates
            .into_iter()
            .skip(usize::from(keep_blend || ready_for_same))
            .collect();
        self.skipped = false;
        self.fade_for = Duration::from_secs(u64::from(plan.seconds));
        if self.snap.ended {
            // The UI can first see a very short clip after it has already reached EOF.
            self.advance(eq);
        } else if !keep_blend && self.fade_for != Duration::ZERO {
            self.prefetch();
        }
    }

    fn clear_queue(&mut self) {
        self.queue = None;
        self.queue_ack = None;
        self.queue_plan = None;
        self.queue_candidates.clear();
    }

    fn confirm_queue(&mut self) {
        self.queue_ack = self.queue.as_ref().map(|session| Arc::new(session.clone()));
    }

    fn queue_prepared(&self, selection: Selection) -> Result<Prepared, String> {
        let path = self
            .queue
            .as_ref()
            .and_then(|queue| queue.path(selection))
            .ok_or("This occurrence no longer belongs to the local queue.")?;
        let mut prepared = prepare(path.to_owned(), FileOrigin::OnDevice)?;
        prepared.info.occurrence = Some(selection);
        Ok(prepared)
    }

    fn apply_queue_plan(&mut self) {
        self.discard_gapless();
        self.cancel_blend(false);
        self.prepared = None;
        self.queue_plan = None;
        self.queue_candidates.clear();
        self.skipped = false;
        self.fade_for = Duration::ZERO;
        let Some(queue) = self.queue.as_ref() else {
            return;
        };
        self.fade_for = Duration::from_secs(u64::from(self.queue_modes.crossfade_seconds.min(12)));
        match self.queue_modes.repeat {
            QueueRepeat::One => {
                self.queue_candidates.extend(queue.current());
                self.fade_for = Duration::ZERO; // no self-mix
            }
            QueueRepeat::Off if !self.queue_modes.autoplay => self.fade_for = Duration::ZERO,
            QueueRepeat::All | QueueRepeat::Off => {
                let plan = queue.plan(
                    Direction::Next,
                    self.queue_modes.repeat == QueueRepeat::All,
                    self.queue_modes.repeat == QueueRepeat::All,
                );
                self.queue_candidates
                    .extend(plan.candidates().iter().copied());
                self.queue_plan = Some(plan);
            }
        }
        if !self.fade_for.is_zero() && self.snap.playing {
            self.prefetch();
        }
    }

    fn queue_settings(&mut self, revision: u64, shuffle: bool, modes: QueueModes) {
        if self.revision != revision {
            return;
        }
        if let Some(open) = self.opening.as_mut() {
            open.queue.set_shuffle(shuffle);
            open.modes = modes;
            return;
        }
        let Some(queue) = self.queue.as_mut() else {
            return;
        };
        let changed = queue.set_shuffle(shuffle);
        if changed {
            self.confirm_queue();
        }
        if changed || modes != self.queue_modes {
            self.queue_modes = modes;
            self.apply_queue_plan();
        }
    }

    fn open_queue(
        &mut self,
        revision: u64,
        queue: QueueSession,
        paused: bool,
        modes: QueueModes,
        eq: &EqControl,
    ) {
        if self.requested_revision.load(Ordering::Acquire) != revision {
            return;
        }
        let deadline = Instant::now() + Duration::from_secs(2);
        if self.gapless_enabled
            && !paused
            && modes.crossfade_seconds == 0
            && self.plan_epoch == self.handoff_epoch.load(Ordering::Acquire)
        {
            let plan = queue.start_plan();
            if let Some((&selected, path)) = plan
                .candidates()
                .first()
                .and_then(|slot| queue.path(*slot).map(|path| (slot, path)))
                && format_for(path) == Some("FLAC")
                && let Some(ready) = self.launch_gapless(path.to_owned(), self.plan_epoch, deadline)
            {
                let snapshot = initial_snapshot(path.to_owned());
                self.stop();
                self.revision = revision;
                self.snap = snapshot;
                self.snap.loading = true;
                self.opening = Some(GaplessOpen {
                    queue,
                    deadline,
                    paused,
                    modes,
                    selected,
                    epoch: self.plan_epoch,
                    ready,
                });
                return;
            }
        }
        self.start_queue(revision, queue, paused, modes, true, None, eq);
    }

    fn poll_gapless_open(&mut self, eq: &EqControl) {
        let Some(open) = self.opening.as_ref() else {
            return;
        };
        // A newer command may be in flight. Do not let an old start briefly
        // activate just before its replacement is read from the command channel.
        if self.plan_epoch != self.handoff_epoch.load(Ordering::Acquire)
            || self.revision != self.requested_revision.load(Ordering::Acquire)
        {
            return;
        }
        let pcm = if open.epoch != self.plan_epoch
            || !self.gapless_enabled
            || open.paused
            || Instant::now() >= open.deadline
            || open.modes.crossfade_seconds != 0
        {
            None
        } else {
            match open.ready.try_recv() {
                Ok(pcm) => pcm,
                Err(mpsc::TryRecvError::Empty) => return,
                Err(mpsc::TryRecvError::Disconnected) => None,
            }
        };
        let open = self.opening.take().expect("pending local queue");
        self.start_queue(
            self.revision,
            open.queue,
            open.paused,
            open.modes,
            true,
            pcm.map(|segment| (open.selected, segment)),
            eq,
        );
    }

    fn start_queue(
        &mut self,
        revision: u64,
        queue: QueueSession,
        paused: bool,
        modes: QueueModes,
        use_saved_position: bool,
        pcm: Option<(Selection, Arc<local_gapless::Segment>)>,
        eq: &EqControl,
    ) {
        if self.requested_revision.load(Ordering::Acquire) != revision {
            return;
        }
        self.stop();
        self.revision = revision;
        self.origin = FileOrigin::OnDevice;
        let plan = queue.start_plan();
        let restore = queue.current();
        let restore_position = if use_saved_position {
            Duration::from_millis(u64::from(queue.position_ms()))
        } else {
            Duration::ZERO
        };
        self.snap = plan
            .candidates()
            .first()
            .and_then(|selection| queue.path(*selection))
            .map(|path| initial_snapshot(path.to_owned()))
            .unwrap_or_default();
        self.queue = Some(queue);
        self.queue_modes = modes;
        // Do not acknowledge an unplayed/synthetic occurrence until decoding
        // and output creation have succeeded.
        let mut failure = None;
        for &selection in plan.candidates() {
            let mut prepared = match self.queue_prepared(selection) {
                Ok(prepared) => prepared,
                Err(error) => {
                    failure = Some(error);
                    continue;
                }
            };
            let mut restore_error = None;
            if restore == Some(selection) && !restore_position.is_zero() {
                let target = prepared.info.duration.map_or(restore_position, |end| {
                    restore_position.min(end.saturating_sub(Duration::from_millis(1)))
                });
                match prepared.source.try_seek(target) {
                    Ok(()) => prepared.offset = target,
                    Err(_) => {
                        match self.queue_prepared(selection) {
                            Ok(fresh) => {
                                prepared = fresh;
                                restore_error = Some("Couldn’t restore the saved position; the file is at its start.".into());
                            }
                            Err(error) => {
                                failure = Some(error);
                                continue;
                            }
                        }
                    }
                }
            }
            let segment = pcm
                .as_ref()
                .filter(|(slot, segment)| {
                    *slot == selection
                        && segment.rate == prepared.info.sample_rate
                        && segment.channels == prepared.info.channels
                })
                .map(|(_, segment)| Arc::clone(segment));
            match self.deck_with_pcm(prepared, eq, 1., segment) {
                Ok(deck) => {
                    if self.requested_revision.load(Ordering::Acquire) != revision {
                        return;
                    }
                    if self.commit_queue(Some(&plan), selection) {
                        self.activate(deck, 0, !paused);
                        self.snap.error = restore_error;
                        #[cfg(target_os = "android")]
                        if paused {
                            self.pause_new_android_queue_device();
                        }
                        self.apply_queue_plan();
                        return;
                    }
                    failure = Some("The saved local queue changed before playback.".into());
                    break;
                }
                Err(error) => {
                    failure = Some(error);
                    break;
                }
            }
        }
        self.snap.error =
            failure.or_else(|| Some("No readable file remains in this local queue.".into()));
        self.confirm_queue(); // retain the pre-existing order for repair or manual navigation
        self.stream = None;
    }

    #[cfg(target_os = "android")]
    fn pause_new_android_queue_device(&mut self) {
        if self
            .stream
            .as_ref()
            .is_some_and(|stream| !stream.running(false))
        {
            self.stop();
            self.snap.error = Some("Android audio output could not change state.".into());
        }
    }

    fn commit_queue(&mut self, plan: Option<&Plan>, selection: Selection) -> bool {
        let Some(queue) = self.queue.as_mut() else {
            return false;
        };
        let valid = match plan {
            Some(plan) => queue.commit(plan, selection),
            None => queue.current() == Some(selection),
        };
        if valid {
            self.confirm_queue();
        }
        valid
    }

    fn queue_move(&mut self, revision: u64, direction: Direction, eq: &EqControl) {
        if self.revision != revision {
            return;
        }
        if matches!(
            self.sleep_timer,
            SleepTimer::EndOfTrack(_) | SleepTimer::Finished
        ) {
            self.cancel_sleep_timer();
        }
        let Some(queue) = self.queue.as_ref() else {
            return;
        };
        let plan = queue.plan(
            direction,
            self.queue_modes.repeat == QueueRepeat::All,
            false,
        );
        let mut failed = false;
        for &selection in plan.candidates() {
            let prepared = match self.queue_prepared(selection) {
                Ok(prepared) => prepared,
                Err(_) => {
                    failed = true;
                    continue;
                }
            };
            #[cfg(target_os = "android")]
            let new_device = self.stream.is_none();
            match self.deck(prepared, eq, 1.) {
                Ok(deck) => {
                    let play = self.snap.playing;
                    if self.commit_queue(Some(&plan), selection) {
                        self.activate(deck, self.snap.sequence.wrapping_add(1), play);
                        #[cfg(target_os = "android")]
                        if !play && new_device {
                            self.pause_new_android_queue_device();
                        }
                        self.apply_queue_plan();
                    }
                    return;
                }
                Err(error) => {
                    self.snap.error = Some(error);
                    return;
                }
            }
        }
        if failed {
            self.snap.error = Some("No readable file remains in that queue direction.".into());
        }
    }

    fn retire_active_pcm(&mut self) {
        if let Some(segment) = self.active.as_mut().and_then(|deck| deck.gapless.take()) {
            self.retired_pcm.push(segment);
        }
    }

    fn discard_gapless(&mut self) {
        self.gapless_pending = None;
        self.gapless_ready = None;
        self.gapless_job = None;
        self.gapless_attempted = false;
    }

    fn keep_pcm_off_callback(&mut self) {
        self.retired_pcm
            .retain(|segment| Arc::strong_count(segment) > 1);
    }

    fn set_gapless(&mut self, enabled: bool) {
        if self.gapless_enabled != enabled {
            self.gapless_enabled = enabled;
            self.discard_gapless();
        }
    }

    fn launch_gapless(
        &self,
        path: PathBuf,
        epoch: u64,
        deadline: Instant,
    ) -> Option<Receiver<Option<Arc<local_gapless::Segment>>>> {
        if self
            .gapless_busy
            .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
            .is_err()
        {
            return None; // at most one background file preparation per worker
        }
        let clock = Arc::clone(&self.handoff_epoch);
        let busy = Arc::clone(&self.gapless_busy);
        let (send, ready) = mpsc::sync_channel(1);
        if thread::Builder::new()
            .name("gapless-flac-prepare".into())
            .spawn(move || {
                struct Release(Arc<AtomicBool>);
                impl Drop for Release {
                    fn drop(&mut self) {
                        self.0.store(false, Ordering::Release);
                    }
                }
                let _slot = Release(busy);
                let pcm = local_gapless::prepare(&path, &clock, epoch, deadline);
                let _ = send.send(pcm);
            })
            .is_ok()
        {
            Some(ready)
        } else {
            self.gapless_busy.store(false, Ordering::Release);
            None
        }
    }

    /// Arm a single prepared successor without changing the queue cursor.
    /// If preparation cannot finish before EOF the normal deck path wins.
    fn stage_gapless(&mut self) {
        if !self.gapless_enabled
            || self.snap.playback_rate != PlaybackRate::X100
            || self.queue_modes.crossfade_seconds != 0
            || self.gapless_pending.is_some()
            || self.gapless_ready.is_some()
            || !self.snap.playing
            || self.queue.is_none()
            || self.plan_epoch != self.handoff_epoch.load(Ordering::Acquire)
        {
            return;
        }
        let current = self.active.as_ref().and_then(|deck| deck.gapless.clone());
        if let Some(job) = &self.gapless_job {
            match job.ready.try_recv() {
                Ok(result) => {
                    let job = self.gapless_job.take().expect("gapless job");
                    if let Some(segment) = result
                        && self.plan_epoch == job.epoch
                    {
                        let linked = current
                            .as_ref()
                            .is_some_and(|current| current.link(Arc::clone(&segment), job.epoch));
                        let pending = GaplessPending {
                            info: job.info,
                            segment,
                        };
                        if linked {
                            self.gapless_pending = Some(pending);
                        } else {
                            self.gapless_ready = Some(pending);
                        }
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.gapless_job = None;
                }
            }
            return;
        }
        if self.gapless_attempted || self.gapless_busy.load(Ordering::Acquire) {
            return;
        }
        self.gapless_attempted = true;
        self.prefetch();
        let Some(next) = self.prepared.as_ref() else {
            return;
        };
        if next.info.format != "FLAC" || next.info.occurrence.is_none() {
            return;
        }
        let Some(path) = next.info.path.clone() else {
            return;
        };
        if let Some(ready) = self.launch_gapless(
            path,
            self.plan_epoch,
            Instant::now() + Duration::from_secs(4),
        ) {
            self.gapless_job = Some(GaplessJob {
                info: next.info.clone(),
                epoch: self.plan_epoch,
                ready,
            });
        }
    }

    /// Observe the real first source sample, not the worker's prepared state.
    /// Handoff never replaces/restarts the already playing device sink.
    fn reconcile_gapless(&mut self, cancel: bool) {
        if !self.gapless_pending.as_ref().is_some_and(|pending| {
            if cancel {
                pending.segment.cancel_or_claimed()
            } else {
                pending.segment.started()
            }
        }) {
            return;
        }
        let pending = self.gapless_pending.take().expect("played gapless segment");
        let plan = self.queue_plan.take();
        let Some(selection) = pending.info.occurrence else {
            return;
        };
        if !self.commit_queue(plan.as_ref(), selection) {
            // Should be unreachable: invalidation and reconcile run on the
            // same controlling worker, with an epoch gate in the source.
            self.stop();
            self.snap.error = Some("The prepared local transition is no longer valid.".into());
            return;
        }
        let Some(mut deck) = self.active.take() else {
            return;
        };
        if let Some(segment) = deck.gapless.replace(pending.segment) {
            self.retired_pcm.push(segment);
        }
        deck.info = pending.info;
        deck.info.duration = deck.gapless.as_ref().map(|segment| segment.duration());
        deck.info.bookmark_key = deck
            .gapless
            .as_ref()
            .and_then(|segment| segment.bookmark_key().cloned());
        let playing = self.snap.playing;
        self.activate(deck, self.snap.sequence.wrapping_add(1), playing);
        self.apply_queue_plan();
    }

    fn prefetch(&mut self) {
        if self.prepared.is_some() {
            return;
        }
        if self.queue.is_some() {
            while let Some(selection) = self.queue_candidates.pop_front() {
                match self.queue_prepared(selection) {
                    Ok(prepared) => {
                        self.prepared = Some(prepared);
                        break;
                    }
                    Err(_) => self.skipped = true,
                }
            }
            return;
        }
        while let Some(path) = self.queued.pop_front() {
            match prepare(path, self.origin) {
                Ok(p) => {
                    self.prepared = Some(p);
                    break;
                }
                Err(_) => self.skipped = true,
            }
        }
    }

    fn advance(&mut self, eq: &EqControl) {
        let buffered = self
            .gapless_ready
            .take()
            .or_else(|| self.gapless_pending.take());
        self.retire_active_pcm();
        self.discard_gapless();
        self.active = None;
        self.snap.playing = false;
        self.snap.seekable = false;
        self.snap.playback_rate = PlaybackRate::X100;
        self.snap.playback_rate_eligible = false;
        self.snap.sleep_timer_eligible = false;
        self.snap.bookmark_key = None;
        self.snap.ended = true;
        self.snap.crossfading = false;
        self.prefetch();
        if let Some(p) = self.prepared.take() {
            #[cfg(target_os = "android")]
            if self.queued.is_empty() {
                self.queued.extend(self.loop_order.iter().cloned());
            }
            let pcm = buffered
                .filter(|ready| {
                    ready.info.occurrence.is_some()
                        && ready.info.occurrence == p.info.occurrence
                        && ready.info.path == p.info.path
                })
                .map(|ready| ready.segment);
            match self.deck_with_pcm(p, eq, 1., pcm) {
                Ok(deck) => {
                    // Remaining planned candidates provide a fallback if tiny clips complete before
                    // the UI has delivered the next generation's order.
                    if self.promote(deck) {
                        return;
                    }
                    self.snap.error = Some("The next local occurrence is no longer valid.".into());
                }
                Err(e) => self.snap.error = Some(e),
            }
        } else if self.skipped {
            self.snap.error =
                Some("Couldn’t play any remaining file in this library order.".into());
        }
        self.stream = None;
    }

    /// The same final promotion is used by both EOF and a completed blend.
    fn promote(&mut self, deck: Deck) -> bool {
        if let Some(selection) = deck.info.occurrence {
            let plan = self.queue_plan.take();
            if !self.commit_queue(plan.as_ref(), selection) {
                return false;
            }
        }
        self.activate(deck, self.snap.sequence.wrapping_add(1), true);
        if self.queue.is_some() {
            self.apply_queue_plan();
        }
        true
    }

    fn set_playing(&mut self, play: bool, eq: &EqControl) {
        if let Some(open) = self.opening.as_mut() {
            open.paused = !play;
            return;
        }
        if play == self.snap.playing {
            return;
        }
        if play && matches!(self.sleep_timer, SleepTimer::Finished) {
            self.sleep_timer = SleepTimer::Off;
        }
        self.snap.ended = false;
        self.snap.error = None;
        #[cfg(target_os = "android")]
        if self.stream.is_some() {
            if !self
                .stream
                .as_ref()
                .is_none_or(|stream| stream.running(play))
            {
                self.stop();
                self.snap.error = Some("Android audio output could not change state.".into());
                return;
            }
            if play && let Some(target) = self.deferred_seek.take() {
                self.snap.playing = true;
                self.seek(self.key(), target, eq);
                self.snap.playing = false;
            }
        }
        if let Some(deck) = &self.active {
            self.snap.position = deck.position();
            if let Some(tempo) = &deck.tempo {
                tempo.running(play);
            }
            if play {
                deck.sink.play();
                if let Some(blend) = &self.blend {
                    blend.next.sink.play();
                }
            } else {
                deck.sink.pause();
                if let Some(blend) = &self.blend {
                    blend.next.sink.pause();
                }
            }
            self.snap.playing = play;
            if play && self.queue.is_some() && !self.fade_for.is_zero() {
                self.prefetch();
            }
        } else if play && self.queue.is_some() {
            let session = self.queue.take().expect("queue");
            let sequence = self.snap.sequence.wrapping_add(1);
            self.start_queue(
                self.revision,
                session,
                false,
                self.queue_modes,
                false,
                None,
                eq,
            );
            self.snap.sequence = sequence;
        } else if play && let Some(path) = self.snap.path.clone() {
            self.snap.position = Duration::ZERO;
            match prepare(path, self.origin).and_then(|p| self.deck(p, eq, 1.)) {
                Ok(deck) => self.activate(deck, self.snap.sequence.wrapping_add(1), true),
                Err(e) => self.snap.error = Some(e),
            }
        }
    }

    fn seek(&mut self, key: (u64, u64), position: Duration, eq: &EqControl) {
        if self.key() != key || self.active.is_none() {
            return;
        }
        if self.snap.playback_rate != PlaybackRate::X100 {
            let target = self.snap.duration.map_or(position, |end| {
                position.min(end.saturating_sub(Duration::from_millis(1)))
            });
            let result = self
                .snap
                .bookmark_key
                .clone()
                .ok_or("The active file is unavailable.".into())
                .and_then(|identity| self.seek_bookmark(key, &identity, target, eq));
            self.snap.error = result.err();
            return;
        }
        self.discard_gapless();
        self.cancel_blend(true);
        let deck = self.active.as_mut().expect("active file");
        let target = self.snap.duration.map_or(position, |end| {
            position.min(end.saturating_sub(Duration::from_millis(1)))
        });
        #[cfg(target_os = "android")]
        if !self.snap.playing {
            self.deferred_seek = Some(target);
            self.snap.position = target;
            return;
        }
        if let Err(e) = deck.sink.try_seek(target) {
            self.snap.error = Some(format!("Couldn’t seek this file: {e}"));
        } else {
            deck.offset = Duration::ZERO; // Sink::try_seek now provides the absolute clock.
            self.snap.position = target;
            // Scrubbing right into a transition should first play the chosen ending by itself.
            self.suppress_fade = self
                .snap
                .duration
                .is_some_and(|end| end.saturating_sub(target) <= self.fade_for);
            self.snap.error = None;
        }
    }

    fn seek_bookmark(
        &mut self,
        key: (u64, u64),
        identity: &TrackKey,
        target: Duration,
        eq: &EqControl,
    ) -> Result<(), String> {
        self.restart_at_rate(key, identity, target, self.snap.playback_rate, eq)
    }

    fn set_playback_rate(&mut self, key: (u64, u64), rate: PlaybackRate, eq: &EqControl) {
        if self.key() != key || !self.snap.playback_rate_eligible || self.snap.playback_rate == rate
        {
            return;
        }
        let Some(active) = self.active.as_ref() else {
            return;
        };
        let Some(identity) = self.snap.bookmark_key.clone() else {
            return;
        };
        // Freeze the old deck while preparing the replacement. Otherwise a
        // slow file seek would let it play ahead of the captured cursor and
        // repeat that audio after switching rates.
        let was_playing = self.snap.playing;
        active.sink.pause();
        if let Some(tempo) = &active.tempo {
            tempo.running(false);
        }
        let raw = active.position();
        #[cfg(target_os = "android")]
        let raw = self
            .deferred_seek
            .filter(|_| !self.snap.playing)
            .unwrap_or(raw);
        let target = self.snap.duration.map_or(raw, |end| {
            raw.min(end.saturating_sub(Duration::from_millis(1)))
        });
        self.cancel_blend(true);
        self.suppress_fade = true;
        let result = self.restart_at_rate(key, &identity, target, rate, eq);
        if result.is_err()
            && was_playing
            && self.key() == key
            && self.requested_revision.load(Ordering::Acquire) == key.0
            && let Some(active) = &self.active
        {
            if let Some(tempo) = &active.tempo {
                tempo.running(true);
            }
            active.sink.play();
        }
        if self.key() == key
            && self.requested_revision.load(Ordering::Acquire) == key.0
            && self.plan_epoch == self.handoff_epoch.load(Ordering::Acquire)
        {
            self.snap.error = result.err();
        }
    }

    fn restart_at_rate(
        &mut self,
        key: (u64, u64),
        identity: &TrackKey,
        target: Duration,
        rate: PlaybackRate,
        eq: &EqControl,
    ) -> Result<(), String> {
        let same_occurrence = |this: &Self| {
            this.key() == key
                && this.revision == this.requested_revision.load(Ordering::Acquire)
                && this.plan_epoch == this.handoff_epoch.load(Ordering::Acquire)
                && this.snap.seekable
                && this.snap.bookmark_key.as_ref() == Some(identity)
        };
        if !same_occurrence(self) {
            return Err("This track is no longer active.".into());
        }
        let path = self
            .snap
            .path
            .clone()
            .ok_or("This track is no longer available.")?;
        let mut candidate = prepare(path.clone(), FileOrigin::OnDevice)?;
        if candidate.info.bookmark_key.as_ref() != Some(identity) {
            return Err("The local file changed since this bookmark was saved.".into());
        }
        let Some(active) = &self.active else {
            return Err("This track is no longer active.".into());
        };
        let backing = active
            .gapless
            .as_ref()
            .map(|segment| segment.restart())
            .or_else(|| {
                active.gapless_spare.as_ref().map(|segment| {
                    let latched = active.tempo.as_ref().and_then(|clock| {
                        (!clock.elapsed().is_zero()).then_some(active.replay_gain)
                    });
                    segment.restart_with_gain(latched.or_else(|| segment.played_gain()))
                })
            });
        let gapless = if rate == PlaybackRate::X100 {
            backing.clone()
        } else {
            None
        };
        let duration = gapless
            .as_ref()
            .map(|segment| segment.duration())
            .or(candidate.info.duration);
        if duration.is_some_and(|duration| target >= duration) {
            return Err("This bookmark is outside the track duration.".into());
        }
        if gapless.is_none() {
            // Seek on the decoder itself. A suspended Android device never
            // wakes for feedback; continuous decks instead index their PCM.
            candidate
                .source
                .try_seek(target)
                .map_err(|e| format!("Couldn’t jump to this bookmark: {e}"))?;
            candidate.fixed_replay_gain = active
                .gapless
                .as_ref()
                .map_or(Some(active.replay_gain), |segment| segment.played_gain());
        }
        if TrackKey::identify(&path).ok().as_ref() != Some(identity) {
            return Err("The local file changed during this bookmark jump.".into());
        }
        candidate.offset = target;
        candidate.info.occurrence = self.snap.occurrence;
        let mut deck = self.deck_at_rate(candidate, eq, 1., gapless, rate)?;
        if rate != PlaybackRate::X100 {
            deck.gapless_spare = backing;
        }
        if !same_occurrence(self) {
            return Err("This track is no longer active.".into());
        }
        self.discard_gapless();
        self.cancel_blend(true);
        let legacy_prepared = if self.queue.is_none() {
            self.prepared.take()
        } else {
            None
        };
        self.activate(deck, key.1, self.snap.playing);
        if self.queue.is_some() {
            self.apply_queue_plan();
        } else {
            self.prepared = legacy_prepared;
        }
        self.suppress_fade = self
            .snap
            .duration
            .is_some_and(|end| end.saturating_sub(target) <= self.fade_for);
        Ok(())
    }

    fn start_sleep_timer(&mut self, key: (u64, u64), mode: SleepTimerMode, now: Instant) {
        if self.origin != FileOrigin::OnDevice
            || self.revision != self.requested_revision.load(Ordering::Acquire)
            || self.revision != key.0
            || (matches!(mode, SleepTimerMode::EndOfTrack) && self.key() != key)
            || self.active.is_none()
            || !self.snap.sleep_timer_eligible
        {
            return;
        }
        if matches!(self.sleep_timer, SleepTimer::EndOfTrack(_)) {
            self.cancel_sleep_timer();
        }
        match mode {
            SleepTimerMode::Minutes(minutes) if matches!(minutes, 15 | 30 | 45 | 60) => {
                self.sleep_timer = SleepTimer::Deadline(SleepDeadline::new(
                    now,
                    Duration::from_secs(u64::from(minutes) * 60),
                ));
            }
            SleepTimerMode::EndOfTrack => {
                self.discard_gapless();
                self.cancel_blend(true);
                self.sleep_timer = SleepTimer::EndOfTrack(key);
            }
            _ => {}
        }
    }

    fn cancel_sleep_timer(&mut self) {
        let old = std::mem::take(&mut self.sleep_timer);
        #[cfg(target_os = "android")]
        {
            self.sleep_end_drain = None;
        }
        if matches!(old, SleepTimer::EndOfTrack(_)) && self.queue.is_some() {
            self.apply_queue_plan();
        }
    }

    fn finish_sleep_timer(&mut self, eq: &EqControl) {
        // Same quiet pause path as the regular transport; no new audio
        // session, wake lock, seek, next track, or automatic resume.
        self.sleep_timer = SleepTimer::Off;
        self.set_playing(false, eq);
        if self.active.is_some() {
            self.sleep_timer = SleepTimer::Finished;
        }
        #[cfg(target_os = "android")]
        {
            self.sleep_end_drain = None;
        }
    }

    fn stop(&mut self) {
        self.opening = None;
        self.sleep_timer = SleepTimer::Off;
        #[cfg(target_os = "android")]
        {
            self.sleep_end_drain = None;
        }
        self.retire_active_pcm();
        self.discard_gapless();
        #[cfg(target_os = "android")]
        {
            self.deferred_seek = None;
            self.loop_order.clear();
        }
        self.active = None;
        self.cancel_blend(false);
        self.prepared = None;
        self.queued.clear();
        self.clear_queue();
        self.stream = None;
        self.keep_pcm_off_callback();
        self.snap.occurrence = None;
        self.snap.bookmark_key = None;
        self.snap.loading = false;
        self.snap.position = Duration::ZERO;
        self.snap.playing = false;
        self.snap.seekable = false;
        self.snap.playback_rate = PlaybackRate::X100;
        self.snap.playback_rate_eligible = false;
        self.snap.sleep_timer_eligible = false;
        self.snap.ended = false;
        self.snap.error = None;
    }

    fn render_tick(&mut self, eq: &EqControl) {
        self.reconcile_gapless(false);
        if !self.sleep_timer.pins(self.key()) {
            self.stage_gapless();
            self.reconcile_gapless(false);
        }
        if !self.snap.playing {
            return;
        }
        let Some(current) = &self.active else { return };
        let elapsed = current.position();
        let ended = current.sink.empty();
        self.snap.position = self.snap.duration.map_or(elapsed, |end| elapsed.min(end));

        if self.sleep_timer.pins(self.key()) {
            if ended {
                #[cfg(target_os = "android")]
                {
                    // The source reached EOF in the mixer before the final
                    // Android device buffer played. Keep it running briefly;
                    // the handoff is pinned, so only the tail can play.
                    let until = *self
                        .sleep_end_drain
                        .get_or_insert_with(|| Instant::now() + Duration::from_millis(100));
                    if Instant::now() < until {
                        return;
                    }
                }
                self.finish_sleep_timer(eq);
                self.snap.position = self.snap.duration.unwrap_or(elapsed);
                self.snap.sleep_timer_eligible = false;
                self.snap.ended = false;
            } else {
                #[cfg(target_os = "android")]
                {
                    self.sleep_end_drain = None;
                }
            }
            return;
        }

        if let Some(blend) = &self.blend {
            if blend.next.sink.empty() {
                self.cancel_blend(false);
                self.skipped = true;
            } else {
                let t =
                    elapsed.saturating_sub(blend.start).as_secs_f32() / blend.length.as_secs_f32();
                let (out, incoming) = blend_gains(t);
                current.sink.set_volume(out);
                blend.next.sink.set_volume(incoming);
                if ended || t >= 1. {
                    let next = self.blend.take().expect("active crossfade").next;
                    #[cfg(target_os = "android")]
                    if self.queued.is_empty() {
                        self.queued.extend(self.loop_order.iter().cloned());
                    }
                    next.sink.set_volume(1.);
                    if !self.promote(next) {
                        self.snap.crossfading = false;
                        if let Some(current) = &self.active {
                            current.sink.set_volume(1.);
                        }
                    }
                }
                return;
            }
        }
        if ended {
            self.snap.position = self.snap.duration.unwrap_or(self.snap.position);
            self.advance(eq);
            return;
        }

        if self.snap.playback_rate == PlaybackRate::X100
            && self.fade_for != Duration::ZERO
            && !self.suppress_fade
        {
            self.prefetch();
            let Some(next) = self.prepared.as_ref() else {
                return;
            };
            if next.info.path == self.snap.path {
                return; // A one-file repeat must not mix the recording with itself.
            }
            let Some(total) = self.snap.duration else {
                return;
            };
            let Some(next_total) = next.info.duration else {
                return;
            };
            let length = fade_span(self.fade_for, total, next_total);
            let remaining = total.saturating_sub(elapsed);
            if !length.is_zero() && remaining <= length && remaining >= Duration::from_millis(40) {
                let prepared = self.prepared.take().expect("prefetched file");
                match self.deck(prepared, eq, 0.) {
                    Ok(next) => {
                        next.sink.play();
                        self.blend = Some(Blend {
                            next,
                            start: elapsed,
                            length: remaining,
                        });
                        self.snap.crossfading = true;
                    }
                    Err(_) => self.skipped = true,
                }
            }
        }
    }
}

fn blend_gains(progress: f32) -> (f32, f32) {
    let upcoming = progress.clamp(0., 1.);
    // Constant sum leaves headroom even with full-scale correlated audio.
    (1. - upcoming, upcoming)
}

fn fade_span(configured: Duration, outgoing: Duration, incoming: Duration) -> Duration {
    let span = configured.min(outgoing / 2).min(incoming / 2);
    if span < Duration::from_millis(60) {
        Duration::ZERO
    } else {
        span
    }
}

/// Back off the control worker between track boundaries. The OS audio callback, not
/// this timeout, supplies PCM. Near a blend/end keep the envelope and handoff responsive.
#[cfg(any(test, target_os = "android"))]
fn android_audio_interval(
    remaining: Option<Duration>,
    fade: Duration,
    blending: bool,
    visible: bool,
) -> u64 {
    let boundary = remaining.map(|remaining| remaining.saturating_sub(fade).as_millis());
    if blending || boundary.is_some_and(|ms| ms <= 350) {
        16
    } else if visible {
        250
    } else {
        boundary.map_or(250, |ms| ms.saturating_sub(320).clamp(32, 1_000) as u64)
    }
}

fn audio_worker(
    commands: Receiver<Command>,
    #[cfg(not(target_os = "android"))] updates: Sender<WorkerUpdate>,
    #[cfg(target_os = "android")] updates: std::sync::Arc<std::sync::Mutex<Option<WorkerUpdate>>>,
    eq: EqControl,
    replay_gain: ReplayControl,
    gapless_enabled: bool,
    handoff_epoch: Arc<AtomicU64>,
    requested_revision: Arc<AtomicU64>,
    #[cfg(target_os = "android")] session: crate::android_playback::Session,
    #[cfg(target_os = "android")] wake: Option<rune::Waker>,
) {
    let mut e = Engine {
        replay_gain,
        gapless_enabled,
        handoff_epoch,
        requested_revision,
        ..Engine::default()
    };
    let mut last_sent = None;
    loop {
        let wait = if e.opening.is_some() {
            Some(Duration::from_millis(12))
        } else if e.snap.playing {
            #[cfg(not(target_os = "android"))]
            let interval = if e.fade_for != Duration::ZERO || e.gapless_job.is_some() {
                12
            } else {
                70
            };
            #[cfg(target_os = "android")]
            let interval = if e.gapless_job.is_some() {
                32
            } else {
                android_audio_interval(
                    e.snap.duration.map(|end| {
                        end.saturating_sub(e.snap.position)
                            .div_f32(e.snap.playback_rate.as_f32())
                    }),
                    if e.snap.playback_rate != PlaybackRate::X100
                        || e.suppress_fade
                        || e.prepared.is_none()
                    {
                        Duration::ZERO
                    } else {
                        e.fade_for
                    },
                    e.snap.crossfading,
                    crate::android_playback::visible(),
                )
            };
            Some(Duration::from_millis(interval))
        } else {
            None
        };
        #[cfg(target_os = "android")]
        let visible = crate::android_playback::visible();
        #[cfg(not(target_os = "android"))]
        let visible = true;
        let wait = match (wait, e.sleep_timer.wait(Instant::now(), visible)) {
            (Some(a), Some(b)) => Some(a.min(b)),
            (a, b) => a.or(b),
        };
        let command = wait.map_or_else(
            || commands.recv().map_err(|_| RecvTimeoutError::Disconnected),
            |duration| commands.recv_timeout(duration),
        );
        if e.sleep_timer.expires(Instant::now()) {
            e.finish_sleep_timer(&eq);
        }
        let (command, invalidate) = match command {
            Ok(Command::Stamped(epoch, command)) => {
                e.plan_epoch = e.plan_epoch.max(epoch);
                (Ok(*command), true)
            }
            #[cfg(target_os = "android")]
            Ok(command @ (Command::SeekCurrent(..) | Command::Stop | Command::Retire)) => {
                e.plan_epoch = e
                    .handoff_epoch
                    .fetch_add(1, Ordering::AcqRel)
                    .wrapping_add(1);
                (Ok(command), true)
            }
            other => (other, false),
        };
        e.reconcile_gapless(invalidate);
        e.keep_pcm_off_callback();
        if matches!(&command, Ok(Command::Open(id, ..) | Command::OpenQueue(id, ..))
            if *id != e.requested_revision.load(Ordering::Acquire))
        {
            continue;
        }
        #[cfg(target_os = "android")]
        let explicit_seek = matches!(
            command,
            Ok(Command::Seek(..)
                | Command::SeekCurrent(..)
                | Command::SeekRelative(..)
                | Command::SeekBookmark(..))
        );
        #[cfg(target_os = "android")]
        let command = match command {
            Ok(Command::Open(id, ref paths, origin)) if !session.begin() => {
                e.stop();
                e.revision = id;
                e.origin = origin;
                e.snap = paths
                    .first()
                    .cloned()
                    .map(initial_snapshot)
                    .unwrap_or_default();
                e.snap.error =
                    Some("Open Sillypee and try again. Android did not grant audio focus.".into());
                Ok(Command::SetPlaying(false))
            }
            Ok(Command::OpenQueue(id, ref queue, false, _)) if !session.begin() => {
                e.stop();
                e.revision = id;
                e.snap = queue
                    .start_plan()
                    .candidates()
                    .first()
                    .and_then(|selection| queue.path(*selection))
                    .map(|path| initial_snapshot(path.to_owned()))
                    .unwrap_or_default();
                e.snap.error =
                    Some("Open Sillypee and try again. Android did not grant audio focus.".into());
                Ok(Command::SetPlaying(false))
            }
            Ok(command @ (Command::SetPlaying(true) | Command::Toggle))
                if !e.snap.playing
                    && e.snap.path.is_some()
                    && (!matches!(command, Command::Toggle)
                        || e.opening.as_ref().is_none_or(|open| open.paused))
                    && !session.begin() =>
            {
                e.snap.error = Some("Android did not grant audio focus.".into());
                Ok(Command::SetPlaying(false))
            }
            other => other,
        };
        let mut bookmark_ack = None;
        match command {
            #[cfg(target_os = "android")]
            Ok(Command::Retire) => {
                e.stop();
                return;
            }
            #[cfg(target_os = "android")]
            Ok(Command::Label(id, title)) => {
                if id == e.revision {
                    let title: String = title
                        .chars()
                        .filter(|c| !c.is_control())
                        .take(120)
                        .collect();
                    if !title.is_empty() {
                        e.snap.display_title = title.clone();
                        if let Some(active) = &mut e.active {
                            active.info.display_title = title;
                        }
                    }
                }
            }
            #[cfg(target_os = "android")]
            Ok(Command::SeekCurrent(target)) => e.seek(e.key(), target, &eq),
            Ok(Command::Open(id, paths, origin)) => e.open(id, paths, origin, &eq),
            Ok(Command::OpenQueue(id, queue, paused, modes)) => {
                e.open_queue(id, queue, paused, modes, &eq)
            }
            Ok(Command::QueueSettings(id, shuffle, modes)) => e.queue_settings(id, shuffle, modes),
            Ok(Command::MoveQueue(id, direction)) => e.queue_move(id, direction, &eq),
            Ok(Command::Gapless(enabled)) => e.set_gapless(enabled),
            Ok(Command::SetPlaybackRate(key, request, rate)) => {
                e.set_playback_rate(key, rate, &eq);
                e.snap.playback_rate_ack = request;
            }
            Ok(Command::StartSleepTimer(key, mode)) => {
                e.start_sleep_timer(key, mode, Instant::now())
            }
            Ok(Command::CancelSleepTimer) => e.cancel_sleep_timer(),
            #[cfg(test)]
            Ok(Command::TestSleepDeadline(after)) => {
                e.sleep_timer = SleepTimer::Deadline(SleepDeadline::new(Instant::now(), after));
            }
            #[cfg(target_os = "android")]
            Ok(Command::RefreshSleepTimer) => {}
            Ok(Command::StopGeneration(id)) => {
                e.stop();
                e.revision = id;
            }
            Ok(Command::Plan(plan)) => e.plan(plan, &eq),
            Ok(Command::Toggle) => {
                let play = e
                    .opening
                    .as_ref()
                    .map_or(!e.snap.playing, |open| open.paused);
                e.set_playing(play, &eq);
            }
            Ok(Command::SetPlaying(play)) => e.set_playing(play, &eq),
            #[cfg(target_os = "android")]
            Ok(Command::Stop) => e.stop(),
            Ok(Command::Seek(key, target)) => e.seek(key, target, &eq),
            Ok(Command::SeekBookmark(key, identity, target, reply)) => {
                let result = e.seek_bookmark(key, &identity, target, &eq);
                bookmark_ack = Some((reply, result));
            }
            Ok(Command::SeekRelative(key, delta)) => {
                let current = e.active.as_ref().map(Deck::position).unwrap_or_default();
                let offset = Duration::from_millis(u64::from(delta.unsigned_abs()));
                let target = if delta.is_negative() {
                    current.saturating_sub(offset)
                } else {
                    current.saturating_add(offset)
                };
                e.seek(key, target, &eq);
            }
            Ok(Command::Stamped(..)) => unreachable!("only one frontend command stamp"),
            Err(RecvTimeoutError::Timeout) => {
                e.poll_gapless_open(&eq);
                if e.plan_epoch == e.handoff_epoch.load(Ordering::Acquire) {
                    e.render_tick(&eq);
                }
            }
            Err(RecvTimeoutError::Disconnected) => {
                e.stop();
                return;
            }
        }
        #[cfg(target_os = "android")]
        if e.stream.as_ref().is_some_and(|stream| stream.failed()) {
            e.stop();
            e.snap.error = Some("Android audio output was disconnected.".into());
        }
        e.keep_pcm_off_callback();
        e.snap.sleep_timer = e.sleep_timer.state(Instant::now());
        let update = (e.revision, e.snap.clone(), e.queue_ack.clone());
        if last_sent
            .as_ref()
            .is_none_or(|(revision, snapshot, queue): &WorkerUpdate| {
                *revision != update.0 || snapshot != &update.1 || queue_changed(queue, &update.2)
            })
        {
            #[cfg(target_os = "android")]
            {
                let transition =
                    last_sent
                        .as_ref()
                        .is_none_or(|(revision, prev, queue): &WorkerUpdate| {
                            *revision != e.revision
                                || prev.playback_rate != e.snap.playback_rate
                                || prev.playback_rate_ack != e.snap.playback_rate_ack
                                || prev.playing != e.snap.playing
                                || prev.loading != e.snap.loading
                                || prev.seekable != e.snap.seekable
                                || prev.path != e.snap.path
                                || prev.sequence != e.snap.sequence
                                || prev.occurrence != e.snap.occurrence
                                || queue_changed(queue, &update.2)
                                || prev.error != e.snap.error
                                || prev.display_title != e.snap.display_title
                        });
                // A foreground service already owns focus after OpenQueue.
                // Do not map brief background PCM preparation to mode 0
                // (finishPlayback). Startup prepares for at most two
                // seconds; any pause/stop or finished open is synced normally.
                if e.opening.is_none() {
                    session.sync(&e.snap, transition || explicit_seek);
                }
                // Conflate time updates: no queue growth while the window is suspended.
                if transition || explicit_seek || crate::android_playback::visible() {
                    *updates.lock().unwrap() = Some(update.clone());
                }
                let sleep_changed = last_sent
                    .as_ref()
                    .is_none_or(|(_, prev, _)| prev.sleep_timer != e.snap.sleep_timer);
                if (transition || explicit_seek || sleep_changed)
                    && crate::android_playback::visible()
                    && let Some(wake) = &wake
                {
                    wake();
                }
            }
            last_sent = Some(update.clone());
            #[cfg(not(target_os = "android"))]
            if updates.send(update).is_err() {
                e.stop();
                return;
            }
        }
        if let Some((reply, result)) = bookmark_ack {
            let _ = reply.send(result);
            #[cfg(target_os = "android")]
            if crate::android_playback::visible()
                && let Some(wake) = &wake
            {
                wake();
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(not(target_os = "android"))]
    #[test]
    fn sleep_deadline_uses_elapsed_time_and_no_hidden_display_wake() {
        let base = Instant::now();
        let timer = SleepTimer::Deadline(SleepDeadline::new(base, Duration::from_secs(90)));
        let now = base + Duration::from_millis(81_250);
        assert_eq!(
            timer.state(now),
            SleepTimerState::Countdown { remaining_secs: 9 }
        );
        assert_eq!(timer.wait(now, true), Some(Duration::from_millis(750)));
        assert_eq!(timer.wait(now, false), Some(Duration::from_millis(8750)));
        assert!(!timer.expires(now));
        assert!(timer.expires(base + Duration::from_secs(90)));
        assert!(SleepTimer::EndOfTrack((5, 2)).pins((5, 2)));
        assert!(!SleepTimer::EndOfTrack((5, 2)).pins((5, 3)));
        assert!(SleepTimer::EndOfTrack((5, 2)).wait(now, false).is_none());
        // A deadline firing with no active device must not repeatedly wake.
        let mut empty = Engine {
            sleep_timer: timer,
            ..Engine::default()
        };
        empty.finish_sleep_timer(&EqControl::default());
        assert!(empty.sleep_timer.wait(now, false).is_none());
    }

    #[cfg(not(target_os = "android"))]
    #[test]
    fn choosing_active_speed_is_true_noop_but_pending_rate_can_be_reverted() {
        let (commands, receive) = mpsc::channel();
        let (_updates, updates) = mpsc::channel();
        let mut audio = LocalAudio::default();
        audio.worker = Some(Worker { commands, updates });
        audio.snapshot.playback_rate_eligible = true;
        assert!(audio.set_playback_rate(PlaybackRate::X100));
        assert_eq!(audio.handoff_epoch.load(Ordering::Acquire), 0);
        assert!(matches!(receive.try_recv(), Err(mpsc::TryRecvError::Empty)));
        assert!(audio.set_playback_rate(PlaybackRate::X150));
        assert!(audio.set_playback_rate(PlaybackRate::X150));
        assert!(
            matches!(receive.try_recv(), Ok(Command::Stamped(1, cmd)) if matches!(*cmd, Command::SetPlaybackRate(_,1,PlaybackRate::X150)))
        );
        assert!(matches!(receive.try_recv(), Err(mpsc::TryRecvError::Empty)));
        assert!(audio.set_playback_rate(PlaybackRate::X100));
        assert!(
            matches!(receive.try_recv(), Ok(Command::Stamped(2, cmd)) if matches!(*cmd, Command::SetPlaybackRate(_,2,PlaybackRate::X100)))
        );
    }

    #[test]
    #[ignore = "requires generated FLAC fixtures and a paced silent ALSA device"]
    fn speed_device_preserves_source_seek_paused_queue_and_resets_next() {
        let a = PathBuf::from(std::env::var_os("RUNE_CROSSFADE_FIRST").unwrap());
        let b = PathBuf::from(std::env::var_os("RUNE_CROSSFADE_SECOND").unwrap());
        let mut player = LocalAudio::default();
        let queue = QueueSession::new(vec![a.clone(), b], Some(0), false, 91).unwrap();
        player.open_queue_with_modes(
            queue,
            true,
            QueueModes {
                crossfade_seconds: 1,
                ..Default::default()
            },
        );
        spin(&mut player, |s| s.seekable && s.playback_rate_eligible);
        let key = player.track_key();
        let duration = player.snapshot().duration;
        assert!(player.start_sleep_timer(SleepTimerMode::Minutes(15)));
        assert!(player.set_playback_rate(PlaybackRate::X150));
        spin(&mut player, |s| s.playback_rate == PlaybackRate::X150);
        assert!(!player.snapshot().playing);
        assert_eq!(player.track_key(), key);
        assert_eq!(player.snapshot().duration, duration);
        assert!(matches!(
            player.snapshot().sleep_timer,
            SleepTimerState::Countdown { .. }
        ));

        let target = Duration::from_millis(450);
        player.seek(target);
        spin(&mut player, |s| s.position == target);
        assert!(!player.snapshot().playing);
        let id = player.snapshot().bookmark_key.clone().unwrap();
        let bookmark = Duration::from_millis(330);
        let request = player.seek_bookmark(&id, bookmark).unwrap();
        spin(&mut player, |s| s.position == bookmark);
        let deadline = Instant::now() + Duration::from_secs(2);
        loop {
            if let Some((id, result)) = player.take_bookmark_seek_result() {
                assert_eq!(id, request);
                result.unwrap();
                break;
            }
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(3));
        }
        assert!(!player.snapshot().playing);
        assert_eq!(player.track_key(), key);
        assert_eq!(player.snapshot().playback_rate, PlaybackRate::X150);
        player.play();
        spin(&mut player, |s| s.playing && s.position > bookmark);
        loop {
            player.poll();
            assert!(!player.snapshot().crossfading);
            if player.snapshot().occurrence.is_some_and(|o| o.slot == 1) {
                break;
            }
            assert!(Instant::now() < deadline);
            thread::sleep(Duration::from_millis(3));
        }
        assert_eq!(player.snapshot().playback_rate, PlaybackRate::X100);
        assert!(matches!(
            player.snapshot().sleep_timer,
            SleepTimerState::Countdown { .. }
        ));
        assert!(player.set_playback_rate(PlaybackRate::X150));
        assert!(player.set_playback_rate(PlaybackRate::X100));
        let final_rate = player.rate_request_id;
        spin(&mut player, |s| s.playback_rate_ack == final_rate);
        let reverted_at = player.snapshot().position;
        spin(&mut player, |s| {
            s.playback_rate == PlaybackRate::X100 && s.playing && s.position > reverted_at
        });

        player.open_server_buffer(a);
        spin(&mut player, |s| s.playing && !s.playback_rate_eligible);
        assert!(!player.set_playback_rate(PlaybackRate::X200));
        assert_eq!(player.snapshot().playback_rate, PlaybackRate::X100);
    }

    #[test]
    #[ignore = "requires generated FLAC fixtures and a paced silent ALSA device"]
    fn sleep_timer_device_does_not_advance_and_cancels_without_pausing() {
        let a = PathBuf::from(std::env::var_os("RUNE_CROSSFADE_FIRST").unwrap());
        let b = PathBuf::from(std::env::var_os("RUNE_CROSSFADE_SECOND").unwrap());
        for (gapless, crossfade_seconds) in [(true, 0), (false, 1)] {
            let mut player = LocalAudio::default();
            player.set_gapless(gapless);
            let queue = QueueSession::new(vec![a.clone(), b.clone()], Some(0), false, 13).unwrap();
            player.open_queue_with_modes(
                queue,
                false,
                QueueModes {
                    repeat: QueueRepeat::All,
                    autoplay: true,
                    crossfade_seconds,
                },
            );
            spin(&mut player, |snap| {
                snap.playing && snap.sleep_timer_eligible
            });
            assert!(player.start_sleep_timer(SleepTimerMode::Minutes(15)));
            spin(&mut player, |s| {
                matches!(s.sleep_timer, SleepTimerState::Countdown { .. })
            });
            player.cancel_sleep_timer();
            spin(&mut player, |s| s.sleep_timer == SleepTimerState::Off);
            assert!(player.snapshot().playing);
            assert!(player.start_sleep_timer(SleepTimerMode::EndOfTrack));
            spin(&mut player, |s| s.sleep_timer == SleepTimerState::Finished);
            assert!(!player.snapshot().playing);
            assert!(!player.snapshot().crossfading);
            assert_eq!(player.snapshot().occurrence.unwrap().slot, 0);
            assert_eq!(
                player.snapshot().position,
                player.snapshot().duration.unwrap()
            );
            assert!(!player.take_ended());
            player.stop();
            spin(&mut player, |s| {
                s.sleep_timer == SleepTimerState::Off && !s.sleep_timer_eligible
            });
        }
        let mut player = LocalAudio::default();
        let queue = QueueSession::new(vec![a.clone(), b], Some(0), false, 13).unwrap();
        player.open_queue(queue, false);
        spin(&mut player, |snap| {
            snap.playing && snap.sleep_timer_eligible
        });
        player.send(Command::TestSleepDeadline(Duration::from_millis(60)));
        spin(&mut player, |s| s.sleep_timer == SleepTimerState::Finished);
        assert!(!player.snapshot().playing && player.snapshot().seekable);
        assert_eq!(player.snapshot().occurrence.unwrap().slot, 0);
        assert!(player.snapshot().position < player.snapshot().duration.unwrap());
        player.open_server_buffer(a);
        spin(&mut player, |s| s.playing && !s.sleep_timer_eligible);
        assert!(!player.start_sleep_timer(SleepTimerMode::Minutes(15)));
        assert_eq!(player.snapshot().sleep_timer, SleepTimerState::Off);
    }

    #[test]
    #[ignore = "requires generated FLAC fixtures and a paced silent ALSA device"]
    fn sleep_timer_end_cancel_and_manual_next_restore_local_order() {
        let a = PathBuf::from(std::env::var_os("RUNE_CROSSFADE_FIRST").unwrap());
        let b = PathBuf::from(std::env::var_os("RUNE_CROSSFADE_SECOND").unwrap());
        for manual in [false, true] {
            let mut player = LocalAudio::default();
            player.set_gapless(true);
            let queue = QueueSession::new(vec![a.clone(), b.clone()], Some(0), false, 29).unwrap();
            player.open_queue(queue, false);
            spin(&mut player, |s| s.playing && s.sleep_timer_eligible);
            assert!(player.start_sleep_timer(SleepTimerMode::EndOfTrack));
            spin(&mut player, |s| {
                s.sleep_timer == SleepTimerState::EndOfTrack
            });
            if manual {
                assert!(player.queue_next());
            } else {
                player.cancel_sleep_timer();
            }
            spin(&mut player, |s| {
                s.occurrence.is_some_and(|slot| slot.slot == 1)
            });
            assert!(player.snapshot().playing);
            assert_eq!(player.snapshot().sleep_timer, SleepTimerState::Off);
        }
    }

    #[test]
    fn android_polls_less_offscreen_until_a_transition_nears() {
        let sec = Duration::from_secs;
        let ms = Duration::from_millis;
        assert_eq!(
            android_audio_interval(Some(sec(90)), sec(5), false, false),
            1000
        );
        assert_eq!(
            android_audio_interval(Some(sec(90)), sec(5), false, true),
            250
        );
        assert_eq!(
            android_audio_interval(Some(ms(5_500)), sec(5), false, false),
            180
        );
        assert_eq!(
            android_audio_interval(Some(ms(5_100)), sec(5), false, false),
            16
        );
        assert_eq!(
            android_audio_interval(Some(sec(2)), sec(0), true, false),
            16
        );
        assert_eq!(android_audio_interval(None, sec(0), false, false), 250);
    }

    #[test]
    fn replay_gain_unity_is_exact_and_fixed_gain_seeks_without_changing_it() {
        use rodio::buffer::SamplesBuffer;
        let mut off = TrackGain {
            source: SamplesBuffer::new(1, 1_000, vec![-0.0, 0.125, -0.25, 0.5]),
            factor: 1.0,
        };
        assert_eq!(off.next().unwrap().to_bits(), (-0.0_f32).to_bits());
        assert_eq!(off.next(), Some(0.125));
        let mut attenuated = TrackGain {
            source: SamplesBuffer::new(1, 1_000, vec![-0.5, 0.125, -0.25, 0.5]),
            factor: 0.5,
        };
        assert_eq!(attenuated.next(), Some(-0.25));
        attenuated.try_seek(Duration::from_millis(2)).unwrap();
        assert_eq!(attenuated.next(), Some(-0.125));
    }

    #[test]
    #[ignore = "requires a generated -6 dB ReplayGain-tagged FLAC"]
    fn only_local_origin_uses_the_tagged_descriptor() {
        let path = PathBuf::from(std::env::var_os("RUNE_TEST_REPLAYGAIN_FLAC").unwrap());
        let local = prepare(path.clone(), FileOrigin::OnDevice).unwrap();
        let remote = prepare(path, FileOrigin::ServerBuffer).unwrap();
        let mode = ReplayControl::default();
        assert_eq!(mode.factor(local.replay_factors), 1.0);
        mode.set(Mode::Track);
        assert!((mode.factor(local.replay_factors) - 0.501_187).abs() < 0.000_01);
        assert_eq!(mode.factor(remote.replay_factors), 1.0);
    }

    #[test]
    fn admits_only_supported_local_formats() {
        assert_eq!(format_for(Path::new("clip.FLAC")), Some("FLAC"));
        assert_eq!(format_for(Path::new("clip.mp3")), Some("MP3"));
        assert_eq!(format_for(Path::new("clip.mp3.exe")), None);
        assert_eq!(format_for(Path::new("clip.wav")), None);
    }

    #[test]
    fn bad_input_reports_error_without_opening_a_device() {
        let mut player = LocalAudio::default();
        player.open("unsupported.wav");
        for _ in 0..50 {
            if player.poll() && !player.snapshot().loading {
                break;
            }
            thread::sleep(Duration::from_millis(10));
        }
        assert!(!player.snapshot().playing);
        assert_eq!(
            player.snapshot().error.as_deref(),
            Some("Choose an MP3 or FLAC file.")
        );
    }

    #[test]
    fn crossfade_is_bounded_and_has_constant_gain_sum() {
        let secs = Duration::from_secs;
        assert_eq!(fade_span(secs(5), secs(30), secs(40)), secs(5));
        assert_eq!(fade_span(secs(12), secs(8), secs(4)), secs(2));
        assert_eq!(
            fade_span(secs(5), secs(8), Duration::from_millis(75)),
            Duration::ZERO
        );
        for fraction in [-1., 0., 0.1, 0.5, 0.7, 1., 2.] {
            let (a, b) = blend_gains(fraction);
            assert!((a + b - 1.).abs() < 1e-6);
            assert!((0. ..=1.).contains(&a));
            assert!((0. ..=1.).contains(&b));
        }
    }

    fn spin(player: &mut LocalAudio, predicate: impl Fn(&AudioSnapshot) -> bool) {
        let end = std::time::Instant::now() + Duration::from_secs(12);
        loop {
            player.poll();
            let snap = player.snapshot();
            assert!(snap.error.is_none(), "{:?}", snap.error);
            if predicate(snap) {
                return;
            }
            assert!(std::time::Instant::now() < end, "{snap:?}");
            thread::sleep(Duration::from_millis(3));
        }
    }

    #[test]
    #[ignore = "requires generated FLAC and VBR MP3 files and a local audio device"]
    fn bookmark_jump_acknowledges_a_paused_exact_file_and_rejects_replacement() {
        for env in ["RUNE_TEST_FLAC", "RUNE_TEST_MP3"] {
            let fixture = PathBuf::from(std::env::var_os(env).unwrap());
            let temp = tempfile::tempdir().unwrap();
            let path = temp.path().join(fixture.file_name().unwrap());
            fs::copy(&fixture, &path).unwrap();
            let mut audio = LocalAudio::default();
            let queue =
                QueueSession::new(vec![path.clone(), path.clone()], Some(1), false, 17).unwrap();
            audio.open_queue(queue, true);
            spin(&mut audio, |s| s.seekable && !s.playing);
            let identity = audio.snapshot().bookmark_key.clone().unwrap();
            let target = Duration::from_millis(620);
            let first = audio.seek_bookmark(&identity, target).unwrap();
            fn await_ack(audio: &mut LocalAudio, expected: u64) -> Result<(), String> {
                let until = std::time::Instant::now() + Duration::from_secs(4);
                loop {
                    audio.poll();
                    if let Some((id, result)) = audio.take_bookmark_seek_result() {
                        assert_eq!(id, expected);
                        return result;
                    }
                    assert!(std::time::Instant::now() < until);
                    thread::sleep(Duration::from_millis(5));
                }
            }
            await_ack(&mut audio, first).unwrap();
            assert!(!audio.snapshot().playing);
            assert_eq!(audio.snapshot().position, target);
            assert_eq!(audio.snapshot().occurrence.unwrap().slot, 1);
            // Replace the pathname, but retain the still-open old file.
            let replacement = temp.path().join("replacement-audio");
            fs::copy(&fixture, &replacement).unwrap();
            #[cfg(windows)]
            fs::remove_file(&path).unwrap();
            fs::rename(&replacement, &path).unwrap();
            let second = audio
                .seek_bookmark(&identity, Duration::from_millis(300))
                .unwrap();
            assert!(await_ack(&mut audio, second).is_err());
            assert!(!audio.snapshot().playing);
            assert_eq!(audio.snapshot().position, target);
            assert_eq!(audio.snapshot().occurrence.unwrap().slot, 1);
        }
    }

    #[test]
    #[ignore = "requires two distinct playable FLAC fixtures and a local audio device"]
    fn worker_queue_restores_duplicate_paused_then_advances_without_ui_plans() {
        let a = fs::canonicalize(std::env::var_os("RUNE_CROSSFADE_FIRST").unwrap()).unwrap();
        let b = fs::canonicalize(std::env::var_os("RUNE_CROSSFADE_SECOND").unwrap()).unwrap();
        let missing = a.with_file_name("missing-local-queue-fixture.flac");
        let paths = vec![a.clone(), missing, b.clone(), a.clone()];
        let profile = tempfile::tempdir().unwrap();
        QueueSession::new(paths.clone(), Some(3), false, 11)
            .unwrap()
            .save_in(profile.path(), 150)
            .unwrap();
        let queue = QueueSession::load_in(profile.path(), |p| paths.iter().any(|entry| entry == p))
            .unwrap()
            .unwrap();
        let mut player = LocalAudio::default();
        player.open_queue(queue, true);
        spin(&mut player, |s| !s.loading && s.seekable);
        let s = player.snapshot();
        assert!(!s.playing);
        assert_eq!(s.position, Duration::from_millis(150));
        assert_eq!(s.path.as_ref(), Some(&a));
        assert_eq!(s.occurrence.unwrap().slot, 3);

        assert!(player.queue_previous());
        spin(&mut player, |s| s.occurrence.is_some_and(|o| o.slot == 2));
        assert!(!player.snapshot().playing);
        assert_eq!(player.snapshot().path.as_ref(), Some(&b));
        assert!(player.queue_previous());
        spin(&mut player, |s| s.occurrence.is_some_and(|o| o.slot == 0));
        assert_eq!(player.snapshot().path.as_ref(), Some(&a));

        player.play();
        // No call to stage_next or any transport/UI policy. The worker skips
        // the missing row, commits B, and later plays the second A occurrence.
        spin(&mut player, |s| s.occurrence.is_some_and(|o| o.slot == 2));
        spin(&mut player, |s| s.occurrence.is_some_and(|o| o.slot == 3));
        assert_eq!(
            player.queue_session().unwrap().current(),
            player.snapshot().occurrence
        );
        player.stop();
        spin(&mut player, |s| !s.playing && !s.seekable);
        assert!(!player.queue_owned());
        assert!(player.snapshot().occurrence.is_none());
    }

    #[test]
    #[ignore = "requires two distinct playable FLAC fixtures and a local audio device"]
    fn queue_crossfade_commits_one_occurrence_and_order_changes_do_not_resurrect_old_plans() {
        let a = fs::canonicalize(std::env::var_os("RUNE_CROSSFADE_FIRST").unwrap()).unwrap();
        let b = fs::canonicalize(std::env::var_os("RUNE_CROSSFADE_SECOND").unwrap()).unwrap();
        let mut player = LocalAudio::default();
        let queue = QueueSession::new(vec![a.clone(), b, a.clone()], Some(0), false, 2).unwrap();
        player.open_queue_with_modes(
            queue,
            false,
            QueueModes {
                repeat: QueueRepeat::Off,
                autoplay: true,
                crossfade_seconds: 1,
            },
        );
        spin(&mut player, |s| s.crossfading);
        assert_eq!(player.snapshot().occurrence.unwrap().slot, 0); // incoming deck has not committed
        spin(&mut player, |s| s.occurrence.is_some_and(|o| o.slot == 1));
        assert_eq!(player.snapshot().sequence, 1);
        player.set_queue_modes(true, QueueRepeat::One, true, 1);
        spin(&mut player, |s| s.sequence >= 2);
        assert_eq!(player.snapshot().occurrence.unwrap().slot, 1);
        assert!(!player.snapshot().crossfading);
        assert!(player.queue_session().unwrap().shuffle());
        assert!(player.queue_next());
        spin(&mut player, |s| s.occurrence.is_some_and(|o| o.slot != 1));
        player.open(a);
        spin(&mut player, |s| s.playing && s.occurrence.is_none());
        assert!(!player.queue_owned());
        assert!(!player.queue_next());
    }

    #[test]
    #[ignore = "requires two distinct long FLAC fixtures and a local audio device"]
    fn crossfade_overlaps_real_files_and_promotes_once() {
        let first = PathBuf::from(std::env::var_os("RUNE_CROSSFADE_FIRST").unwrap());
        let second = fs::canonicalize(std::env::var_os("RUNE_CROSSFADE_SECOND").unwrap()).unwrap();
        let mut player = LocalAudio::default();
        player.open(first);
        spin(&mut player, |snap| snap.playing);
        player.stage_next(
            vec![second.with_file_name("missing-file.flac"), second.clone()],
            5,
            false,
        );
        spin(&mut player, |snap| snap.crossfading);
        player.pause();
        spin(&mut player, |snap| !snap.playing && snap.crossfading);
        let paused = player.snapshot().position;
        thread::sleep(Duration::from_millis(35));
        player.poll();
        assert_eq!(player.snapshot().position, paused);
        player.play();
        spin(&mut player, |snap| snap.sequence == 1 && snap.playing);
        assert_eq!(player.snapshot().path.as_ref(), Some(&second));
        assert!(!player.snapshot().crossfading);
        assert!(player.snapshot().position > Duration::ZERO);
        player.stage_next(vec![], 5, false);
        player.stop();
        spin(&mut player, |snap| !snap.playing && !snap.seekable);
        assert_eq!(player.snapshot().sequence, 1);
    }

    #[test]
    #[ignore = "requires two FLAC fixtures and a local audio device"]
    fn hard_eof_skips_a_missing_bookmark_without_restarting() {
        let first = PathBuf::from(std::env::var_os("RUNE_CROSSFADE_FIRST").unwrap());
        let second = fs::canonicalize(std::env::var_os("RUNE_CROSSFADE_SECOND").unwrap()).unwrap();
        let mut player = LocalAudio::default();
        player.open(first);
        spin(&mut player, |snap| snap.playing);
        player.stage_next(
            vec![second.with_file_name("missing-file.flac"), second.clone()],
            0,
            false,
        );
        spin(&mut player, |snap| snap.sequence == 1 && snap.playing);
        assert_eq!(player.snapshot().path.as_ref(), Some(&second));
        assert!(!player.snapshot().crossfading);
        player.stop();
        spin(&mut player, |snap| !snap.playing && !snap.seekable);
    }

    #[test]
    #[ignore = "requires two distinct long FLAC fixtures and a local audio device"]
    fn seeking_during_overlap_discards_the_old_incoming_cursor() {
        let first = fs::canonicalize(std::env::var_os("RUNE_CROSSFADE_FIRST").unwrap()).unwrap();
        let second = fs::canonicalize(std::env::var_os("RUNE_CROSSFADE_SECOND").unwrap()).unwrap();
        let mut player = LocalAudio::default();
        player.open(first.clone());
        spin(&mut player, |snap| snap.playing);
        player.stage_next(vec![second], 5, false);
        spin(&mut player, |snap| snap.crossfading);
        player.pause();
        spin(&mut player, |snap| !snap.playing && snap.crossfading);
        player.seek(Duration::from_secs(1));
        spin(&mut player, |snap| !snap.crossfading);
        assert_eq!(player.snapshot().path.as_ref(), Some(&first));
        assert_eq!(player.snapshot().sequence, 0);
        assert_eq!(player.snapshot().position, Duration::from_secs(1));
        assert!(!player.snapshot().playing);
        player.stop();
        spin(&mut player, |snap| !snap.seekable);
    }

    #[test]
    #[ignore = "requires a FLAC fixture and a local audio device"]
    fn repeating_a_single_recording_does_not_mix_it_with_itself() {
        let first = fs::canonicalize(std::env::var_os("RUNE_CROSSFADE_FIRST").unwrap()).unwrap();
        let mut player = LocalAudio::default();
        player.open(first.clone());
        spin(&mut player, |snap| snap.playing);
        player.stage_next(vec![first.clone()], 12, true);
        let deadline = std::time::Instant::now() + Duration::from_secs(12);
        while player.snapshot().sequence == 0 {
            player.poll();
            assert!(!player.snapshot().crossfading);
            assert!(std::time::Instant::now() < deadline);
            thread::sleep(Duration::from_millis(3));
        }
        assert_eq!(player.snapshot().path.as_ref(), Some(&first));
        player.stop();
        spin(&mut player, |snap| !snap.seekable);
    }

    #[test]
    #[ignore = "requires MP3/FLAC fixture paths and an audio output device"]
    fn sends_real_fixtures_to_the_audio_output() {
        for (env, format) in [("RUNE_TEST_FLAC", "FLAC"), ("RUNE_TEST_MP3", "MP3")] {
            let mut player = LocalAudio::default();
            player.open(std::env::var_os(env).expect(env));
            let mut started = false;
            for _ in 0..300 {
                player.poll();
                let s = player.snapshot();
                assert!(s.error.is_none(), "{:?}", s.error);
                started |= s.playing;
                if started && s.position > Duration::ZERO {
                    assert_eq!(s.format, format);
                    assert!(s.sample_rate >= 44_100 && s.channels > 0);
                    assert!(s.bytes > 0 && s.duration.is_some());
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
            assert!(started && player.snapshot().position > Duration::ZERO);
            player.stop();
            for _ in 0..50 {
                if player.poll() && player.snapshot().position == Duration::ZERO {
                    break;
                }
                thread::sleep(Duration::from_millis(10));
            }
            assert!(!player.snapshot().playing);
            assert_eq!(player.snapshot().position, Duration::ZERO);
        }
    }
}
