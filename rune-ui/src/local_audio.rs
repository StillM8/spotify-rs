//! Local playback reads only a user-selected MP3 or FLAC from disk.
//! It neither starts the Spotify backend nor opens a network stream.

#[path = "local_eq.rs"]
mod local_eq;
pub use local_eq::EqPreset;
use local_eq::{EqControl, Equalized};
use rodio::{Decoder, Sink, Source};
#[cfg(not(target_os = "android"))]
use rodio::{OutputStream, OutputStreamBuilder};
#[cfg(target_os = "android")]
use crate::android_output::Output as OutputStream;
use std::{
    collections::VecDeque,
    fs::{self, File},
    io::BufReader,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, RecvTimeoutError, Sender},
    thread,
    time::Duration,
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
    pub(crate) sequence: u64,
    pub(crate) crossfading: bool,
    ended: bool,
    pub error: Option<String>,
}

#[derive(Default)]
pub struct LocalAudio {
    snapshot: AudioSnapshot,
    worker: Option<Worker>,
    file_revision: u64,
    equalizer: EqControl,
    sent_plan: Option<NextPlan>,
    #[cfg(target_os = "android")]
    pub(crate) wake: Option<rune::Waker>,
}

struct Worker {
    commands: Sender<Command>,
    #[cfg(not(target_os = "android"))]
    updates: Receiver<(u64, AudioSnapshot)>,
    #[cfg(target_os = "android")]
    updates: std::sync::Arc<std::sync::Mutex<Option<(u64, AudioSnapshot)>>> ,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct NextPlan {
    key: (u64, u64),
    current: PathBuf,
    candidates: Vec<PathBuf>,
    seconds: u8,
    loop_order: bool,
}

pub(crate) enum Command {
    Open(u64, Vec<PathBuf>),
    Plan(NextPlan),
    #[cfg(target_os = "android")]
    SeekCurrent(Duration),
    #[cfg(target_os = "android")]
    Label(u64, String),
    #[cfg(target_os = "android")]
    Retire,
    SetPlaying(bool),
    Toggle,
    Stop,
    Seek((u64, u64), Duration),
    SeekRelative((u64, u64), i32),
}

impl LocalAudio {
    /// Apply the EQ to future samples without reopening or restarting playback.
    pub fn configure_eq(&self, preset: EqPreset, bypass_flac: bool) {
        self.equalizer.set(preset, bypass_flac);
    }

    pub fn open(&mut self, path: impl Into<PathBuf>) {
        self.open_candidates(vec![path.into()]);
    }

    /// Try the first selection, then skip unreadable files in the requested order.
    pub fn open_candidates(&mut self, paths: Vec<PathBuf>) {
        let Some(path) = paths.first().cloned() else {
            return;
        };
        self.file_revision = self.file_revision.wrapping_add(1);
        self.sent_plan = None;
        self.snapshot = initial_snapshot(path);
        self.snapshot.loading = true;
        self.send(Command::Open(self.file_revision, paths));
    }

    pub(crate) fn track_key(&self) -> (u64, u64) {
        (self.file_revision, self.snapshot.sequence)
    }

    /// stage a follow-on order only for the exact track this snapshot describes.
    pub(crate) fn stage_next(&mut self, candidates: Vec<PathBuf>, seconds: u8, loop_order: bool) {
        let Some(current) = self.snapshot.path.clone() else {
            return;
        };
        if self.worker.is_none() {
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
            self.send(Command::Stop);
        }
    }

    pub fn seek(&mut self, position: Duration) {
        if self.snapshot.seekable {
            self.send(Command::Seek(self.track_key(), position));
        }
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
            if let Some((id, snapshot)) = slot.take()
                && id == self.file_revision && snapshot != self.snapshot
            {
                self.snapshot = snapshot;
                return true;
            }
            return false;
        }
        #[cfg(not(target_os = "android"))]
        let mut changed = false;
        #[cfg(not(target_os = "android"))]
        loop {
            match worker.updates.try_recv() {
                Ok((revision, snapshot)) if revision == self.file_revision => {
                    if snapshot != self.snapshot {
                        self.snapshot = snapshot;
                        changed = true;
                    }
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
            if let Err(e) = thread::Builder::new()
                .name("local-audio".into())
                .spawn(move || {
                    #[cfg(target_os = "android")]
                    audio_worker(rx, tx, eq, session, wake);
                    #[cfg(not(target_os = "android"))]
                    audio_worker(rx, tx, eq);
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
        self.snapshot.loading = false;
        self.snapshot.playing = false;
        self.snapshot.seekable = false;
        self.snapshot.ended = false;
        self.snapshot.error = Some(error);
    }
}

#[cfg(target_os = "android")]
impl Drop for Worker {
    fn drop(&mut self) { let _ = self.commands.send(Command::Retire); }
}

struct Prepared {
    source: Decoder<BufReader<File>>,
    info: AudioSnapshot,
}

struct Deck {
    sink: Sink,
    info: AudioSnapshot,
}

struct Blend {
    next: Deck,
    start: Duration,
    length: Duration,
}

#[derive(Default)]
struct Engine {
    revision: u64,
    snap: AudioSnapshot,
    active: Option<Deck>,
    blend: Option<Blend>,
    prepared: Option<Prepared>,
    queued: VecDeque<PathBuf>,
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
        display_title: path.file_stem().and_then(|s| s.to_str()).unwrap_or("Audio track")
            .chars().filter(|c| !c.is_control()).take(120).collect(),
        path: Some(path),
        ..AudioSnapshot::default()
    }
}

fn prepare(path: PathBuf) -> Result<Prepared, String> {
    let format = format_for(&path).ok_or("Choose an MP3 or FLAC file.")?;
    // Typed and drag/drop paths share one identity with the canonical library index.
    let path = fs::canonicalize(path).map_err(|e| format!("Couldn’t find the file: {e}"))?;
    let metadata = fs::metadata(&path).map_err(|e| format!("Couldn’t read the file: {e}"))?;
    if !metadata.is_file() {
        return Err("Choose a regular MP3 or FLAC file.".into());
    }
    let file = File::open(&path).map_err(|e| format!("Couldn’t open the file: {e}"))?;
    let source = Decoder::try_from(file).map_err(|e| format!("Couldn’t decode the file: {e}"))?;
    let mut info = initial_snapshot(path);
    info.format = format.into();
    info.bytes = metadata.len();
    info.sample_rate = source.sample_rate();
    info.channels = source.channels();
    info.duration = source.total_duration();
    Ok(Prepared { info, source })
}

impl Engine {
    fn key(&self) -> (u64, u64) {
        (self.revision, self.snap.sequence)
    }

    fn deck(&mut self, p: Prepared, eq: &EqControl, gain: f32) -> Result<Deck, String> {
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
        sink.set_volume(gain);
        sink.append(Equalized::new(
            p.source,
            eq.clone(),
            p.info.format == "FLAC",
        ));
        Ok(Deck { sink, info: p.info })
    }

    fn activate(&mut self, deck: Deck, sequence: u64) {
        self.snap = deck.info.clone();
        self.snap.sequence = sequence;
        self.snap.position = deck.sink.get_pos();
        self.snap.playing = true;
        self.snap.seekable = true;
        self.active = Some(deck);
        self.blend = None;
        self.prepared = None;
        self.skipped = false;
        self.suppress_fade = false;
    }

    fn cancel_blend(&mut self, retry: bool) {
        if let Some(blend) = self.blend.take() {
            if retry && let Some(path) = blend.next.info.path.clone() {
                self.queued.push_front(path);
            }
            if let Some(current) = &self.active {
                current.sink.set_volume(1.);
            }
        }
        self.snap.crossfading = false;
    }

    fn open(&mut self, revision: u64, candidates: Vec<PathBuf>, eq: &EqControl) {
        #[cfg(target_os = "android")]
        let resume_device = self.stream.is_some() && !self.snap.playing;
        self.active = None;
        self.blend = None;
        self.prepared = None;
        #[cfg(target_os = "android")]
        { self.deferred_seek = None; self.loop_order.clear(); }
        self.queued.clear();
        self.skipped = false;
        self.suppress_fade = false;
        self.fade_for = Duration::ZERO;
        let Some(first) = candidates.first().cloned() else {
            return;
        };
        self.revision = revision;
        self.snap = initial_snapshot(first);
        let mut last_error = None;
        for path in candidates {
            match prepare(path) {
                Ok(p) => match self.deck(p, eq, 1.) {
                    Ok(deck) => {
                        #[cfg(target_os = "android")]
                        if resume_device && !self.stream.as_ref().is_some_and(|stream| stream.running(true)) {
                            last_error = Some("Android audio output could not start.".into());
                            break;
                        }
                        self.activate(deck, 0);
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
        if self.key() != plan.key || self.snap.path.as_ref() != Some(&plan.current) {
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
        { self.loop_order = if plan.loop_order { plan.candidates.clone() } else { Vec::new() }; }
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

    fn prefetch(&mut self) {
        if self.prepared.is_some() {
            return;
        }
        while let Some(path) = self.queued.pop_front() {
            match prepare(path) {
                Ok(p) => {
                    self.prepared = Some(p);
                    break;
                }
                Err(_) => self.skipped = true,
            }
        }
    }

    fn advance(&mut self, eq: &EqControl) {
        self.active = None;
        self.snap.playing = false;
        self.snap.seekable = false;
        self.snap.ended = true;
        self.snap.crossfading = false;
        self.prefetch();
        if let Some(p) = self.prepared.take() {
            #[cfg(target_os = "android")]
            if self.queued.is_empty() { self.queued.extend(self.loop_order.iter().cloned()); }
            match self.deck(p, eq, 1.) {
                Ok(deck) => {
                    // Remaining planned candidates provide a fallback if tiny clips complete before
                    // the UI has delivered the next generation's order.
                    self.activate(deck, self.snap.sequence.wrapping_add(1));
                    return;
                }
                Err(e) => self.snap.error = Some(e),
            }
        } else if self.skipped {
            self.snap.error =
                Some("Couldn’t play any remaining file in this library order.".into());
        }
        self.stream = None;
    }

    fn set_playing(&mut self, play: bool, eq: &EqControl) {
        if play == self.snap.playing {
            return;
        }
        self.snap.ended = false;
        self.snap.error = None;
        #[cfg(target_os = "android")]
        if self.stream.is_some() {
            if !self.stream.as_ref().is_none_or(|stream| stream.running(play)) {
                self.stop();
                self.snap.error = Some("Android audio output could not change state.".into());
                return;
            }
            if play && let Some(target) = self.deferred_seek.take() {
                self.snap.playing = true;
                self.seek(self.key(), target);
                self.snap.playing = false;
            }
        }
        if let Some(deck) = &self.active {
            self.snap.position = deck.sink.get_pos();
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
        } else if play && let Some(path) = self.snap.path.clone() {
            self.snap.position = Duration::ZERO;
            match prepare(path).and_then(|p| self.deck(p, eq, 1.)) {
                Ok(deck) => self.activate(deck, self.snap.sequence.wrapping_add(1)),
                Err(e) => self.snap.error = Some(e),
            }
        }
    }

    fn seek(&mut self, key: (u64, u64), position: Duration) {
        if self.key() != key || self.active.is_none() {
            return;
        }
        self.cancel_blend(true);
        let deck = self.active.as_ref().expect("active file");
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
            self.snap.position = target;
            // Scrubbing right into a transition should first play the chosen ending by itself.
            self.suppress_fade = self
                .snap
                .duration
                .is_some_and(|end| end.saturating_sub(target) <= self.fade_for);
            self.snap.error = None;
        }
    }

    fn stop(&mut self) {
        #[cfg(target_os = "android")]
        { self.deferred_seek = None; self.loop_order.clear(); }
        self.active = None;
        self.cancel_blend(false);
        self.prepared = None;
        self.queued.clear();
        self.stream = None;
        self.snap.position = Duration::ZERO;
        self.snap.playing = false;
        self.snap.seekable = false;
        self.snap.ended = false;
        self.snap.error = None;
    }

    fn render_tick(&mut self, eq: &EqControl) {
        if !self.snap.playing {
            return;
        }
        let Some(current) = &self.active else { return };
        let elapsed = current.sink.get_pos();
        let ended = current.sink.empty();
        self.snap.position = self.snap.duration.map_or(elapsed, |end| elapsed.min(end));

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
                    if self.queued.is_empty() { self.queued.extend(self.loop_order.iter().cloned()); }
                    next.sink.set_volume(1.);
                    self.activate(next, self.snap.sequence.wrapping_add(1));
                }
                return;
            }
        }
        if ended {
            self.snap.position = self.snap.duration.unwrap_or(self.snap.position);
            self.advance(eq);
            return;
        }

        if self.fade_for != Duration::ZERO && !self.suppress_fade {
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
fn android_audio_interval(remaining: Option<Duration>, fade: Duration, blending: bool, visible: bool) -> u64 {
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
    #[cfg(not(target_os = "android"))] updates: Sender<(u64, AudioSnapshot)>,
    #[cfg(target_os = "android")] updates: std::sync::Arc<std::sync::Mutex<Option<(u64, AudioSnapshot)>>>,
    eq: EqControl,
    #[cfg(target_os = "android")] session: crate::android_playback::Session,
    #[cfg(target_os = "android")] wake: Option<rune::Waker>,
) {
    let mut e = Engine::default();
    let mut last_sent = None;
    loop {
        let command = if e.snap.playing {
            #[cfg(not(target_os = "android"))]
            let interval = if e.fade_for != Duration::ZERO { 12 } else { 70 };
            #[cfg(target_os = "android")]
            let interval = android_audio_interval(
                e.snap.duration.map(|end| end.saturating_sub(e.snap.position)),
                if e.suppress_fade || e.prepared.is_none() { Duration::ZERO } else { e.fade_for },
                e.snap.crossfading,
                crate::android_playback::visible(),
            );
            commands.recv_timeout(Duration::from_millis(interval))
        } else {
            commands.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        #[cfg(target_os = "android")]
        let explicit_seek = matches!(command, Ok(Command::Seek(..) | Command::SeekCurrent(..) | Command::SeekRelative(..)));
        #[cfg(target_os = "android")]
        let command = match command {
            Ok(Command::Open(id, ref paths)) if !session.begin() => {
                e.stop();
                e.revision = id;
                e.snap = paths.first().cloned().map(initial_snapshot).unwrap_or_default();
                e.snap.error = Some("Open Stillwave and try again. Android did not grant audio focus.".into());
                Ok(Command::SetPlaying(false))
            }
            Ok(Command::SetPlaying(true) | Command::Toggle)
                if !e.snap.playing && e.snap.path.is_some() && !session.begin() => {
                e.snap.error = Some("Android did not grant audio focus.".into());
                Ok(Command::SetPlaying(false))
            }
            other => other,
        };
        match command {
            #[cfg(target_os = "android")]
            Ok(Command::Retire) => return,
            #[cfg(target_os = "android")]
            Ok(Command::Label(id, title)) => {
                if id == e.revision {
                    let title: String = title.chars().filter(|c| !c.is_control()).take(120).collect();
                    if !title.is_empty() {
                        e.snap.display_title = title.clone();
                        if let Some(active) = &mut e.active { active.info.display_title = title; }
                    }
                }
            }
            #[cfg(target_os = "android")]
            Ok(Command::SeekCurrent(target)) => e.seek(e.key(), target),
            Ok(Command::Open(id, paths)) => e.open(id, paths, &eq),
            Ok(Command::Plan(plan)) => e.plan(plan, &eq),
            Ok(Command::Toggle) => e.set_playing(!e.snap.playing, &eq),
            Ok(Command::SetPlaying(play)) => e.set_playing(play, &eq),
            Ok(Command::Stop) => e.stop(),
            Ok(Command::Seek(key, target)) => e.seek(key, target),
            Ok(Command::SeekRelative(key, delta)) => {
                let current = e
                    .active
                    .as_ref()
                    .map(|d| d.sink.get_pos())
                    .unwrap_or_default();
                let offset = Duration::from_millis(u64::from(delta.unsigned_abs()));
                let target = if delta.is_negative() {
                    current.saturating_sub(offset)
                } else {
                    current.saturating_add(offset)
                };
                e.seek(key, target);
            }
            Err(RecvTimeoutError::Timeout) => e.render_tick(&eq),
            Err(RecvTimeoutError::Disconnected) => return,
        }
        #[cfg(target_os = "android")]
        if e.stream.as_ref().is_some_and(|stream| stream.failed()) {
            e.stop();
            e.snap.error = Some("Android audio output was disconnected.".into());
        }
        let update = (e.revision, e.snap.clone());
        if last_sent.as_ref() != Some(&update) {
            #[cfg(target_os = "android")]
            {
                let transition = last_sent.as_ref().is_none_or(|(revision, prev): &(u64, AudioSnapshot)| {
                    *revision != e.revision || prev.playing != e.snap.playing || prev.seekable != e.snap.seekable
                        || prev.path != e.snap.path || prev.sequence != e.snap.sequence
                        || prev.error != e.snap.error || prev.display_title != e.snap.display_title
                });
                session.sync(&e.snap, transition || explicit_seek);
                // Conflate time updates: no queue growth while the window is suspended.
                if transition || explicit_seek || crate::android_playback::visible() {
                    *updates.lock().unwrap() = Some(update.clone());
                }
                if (transition || explicit_seek) && crate::android_playback::visible()
                    && let Some(wake) = &wake { wake(); }

            }
            last_sent = Some(update.clone());
            #[cfg(not(target_os = "android"))]
            if updates.send(update).is_err() {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn android_polls_less_offscreen_until_a_transition_nears() {
        let sec = Duration::from_secs;
        let ms = Duration::from_millis;
        assert_eq!(android_audio_interval(Some(sec(90)), sec(5), false, false), 1000);
        assert_eq!(android_audio_interval(Some(sec(90)), sec(5), false, true), 250);
        assert_eq!(android_audio_interval(Some(ms(5_500)), sec(5), false, false), 180);
        assert_eq!(android_audio_interval(Some(ms(5_100)), sec(5), false, false), 16);
        assert_eq!(android_audio_interval(Some(sec(2)), sec(0), true, false), 16);
        assert_eq!(android_audio_interval(None, sec(0), false, false), 250);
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
    #[ignore = "requires two distinct long FLAC fixtures and a local audio device"]
    fn crossfade_overlaps_real_files_and_promotes_once() {
        let first = PathBuf::from(std::env::var_os("RUNE_CROSSFADE_FIRST").unwrap());
        let second = fs::canonicalize(std::env::var_os("RUNE_CROSSFADE_SECOND").unwrap()).unwrap();
        let mut player = LocalAudio::default();
        player.open(first);
        spin(&mut player, |snap| snap.playing);
        player.stage_next(
            vec![second.with_file_name("missing-file.flac"), second.clone()],
            5, false,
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
            0, false,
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
