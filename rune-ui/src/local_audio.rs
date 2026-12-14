//! Local playback reads only a user-selected MP3 or FLAC from disk.
//! It neither starts the Spotify backend nor opens a network stream.

#[path = "local_eq.rs"]
mod local_eq;
pub use local_eq::EqPreset;
use local_eq::{EqControl, Equalized};
use rodio::{Decoder, OutputStream, OutputStreamBuilder, Sink, Source};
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
}

struct Worker {
    commands: Sender<Command>,
    updates: Receiver<(u64, AudioSnapshot)>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
struct NextPlan {
    key: (u64, u64),
    current: PathBuf,
    candidates: Vec<PathBuf>,
    seconds: u8,
}

enum Command {
    Open(u64, Vec<PathBuf>),
    Plan(NextPlan),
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
    pub(crate) fn stage_next(&mut self, candidates: Vec<PathBuf>, seconds: u8) {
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
        };
        if self.sent_plan.as_ref() != Some(&plan) {
            self.sent_plan = Some(plan.clone());
            self.send(Command::Plan(plan));
        }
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
        let mut changed = false;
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
            let (tx, updates) = mpsc::channel();
            let eq = self.equalizer.clone();
            if let Err(e) = thread::Builder::new()
                .name("local-audio".into())
                .spawn(move || audio_worker(rx, tx, eq))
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
    fade_for: Duration,
    skipped: bool,
    suppress_fade: bool,
    // Dropping the decks before the device keeps their lifetime tied to this shared mixer.
    stream: Option<OutputStream>,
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
            let mut stream = OutputStreamBuilder::open_default_stream()
                .map_err(|e| format!("Couldn’t open a local audio output: {e}"))?;
            stream.log_on_drop(false);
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
        self.active = None;
        self.blend = None;
        self.prepared = None;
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

fn audio_worker(commands: Receiver<Command>, updates: Sender<(u64, AudioSnapshot)>, eq: EqControl) {
    let mut e = Engine::default();
    let mut last_sent = None;
    loop {
        let command = if e.snap.playing {
            let interval = if e.fade_for != Duration::ZERO { 12 } else { 70 };
            commands.recv_timeout(Duration::from_millis(interval))
        } else {
            commands.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        match command {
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
        let update = (e.revision, e.snap.clone());
        if last_sent.as_ref() != Some(&update) {
            last_sent = Some(update.clone());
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
            5,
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
        player.stage_next(vec![], 5);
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
        player.stage_next(vec![second], 5);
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
        player.stage_next(vec![first.clone()], 12);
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
