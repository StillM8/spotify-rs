//! Local playback reads only a user-selected MP3 or FLAC from disk.
//! It neither starts the Spotify backend nor opens a network stream.

#[path = "local_eq.rs"]
mod local_eq;
pub use local_eq::EqPreset;
use local_eq::{EqControl, Equalized};
use rodio::{Decoder, OutputStream, OutputStreamBuilder, Sink, Source};
use std::{
    fs::{self, File},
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
    ended: bool,
    pub error: Option<String>,
}

#[derive(Default)]
pub struct LocalAudio {
    snapshot: AudioSnapshot,
    worker: Option<Worker>,
    file_revision: u64,
    equalizer: EqControl,
}

struct Worker {
    commands: Sender<Command>,
    updates: Receiver<(u64, AudioSnapshot)>,
}

enum Command {
    Open(u64, PathBuf),
    SetPlaying(bool),
    Toggle,
    Stop,
    Seek(Duration),
    SeekRelative(i32),
}

impl LocalAudio {
    /// Apply the EQ to future samples without reopening or restarting playback.
    pub fn configure_eq(&self, preset: EqPreset, bypass_flac: bool) {
        self.equalizer.set(preset, bypass_flac);
    }

    pub fn open(&mut self, path: impl Into<PathBuf>) {
        let path = path.into();
        self.file_revision = self.file_revision.wrapping_add(1);
        self.snapshot = AudioSnapshot {
            format: format_for(&path).unwrap_or_default().into(),
            path: Some(path.clone()),
            loading: true,
            ..AudioSnapshot::default()
        };
        self.send(Command::Open(self.file_revision, path));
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
            self.send(Command::Seek(position));
        }
    }

    pub fn seek_relative(&mut self, offset_ms: i32) {
        if self.snapshot.seekable {
            self.send(Command::SeekRelative(offset_ms));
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

struct PlayingFile {
    // The sink must be dropped before closing its device.
    sink: Sink,
    _stream: OutputStream,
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

fn start_file(
    snapshot: &mut AudioSnapshot,
    path: &Path,
    eq: &EqControl,
) -> Result<PlayingFile, String> {
    let format = format_for(path).ok_or("Choose an MP3 or FLAC file.")?;
    let metadata = fs::metadata(path).map_err(|e| format!("Couldn’t read the file: {e}"))?;
    if !metadata.is_file() {
        return Err("Choose a regular MP3 or FLAC file.".into());
    }
    let file = File::open(path).map_err(|e| format!("Couldn’t open the file: {e}"))?;
    let source = Decoder::try_from(file).map_err(|e| format!("Couldn’t decode the file: {e}"))?;
    snapshot.format = format.into();
    snapshot.bytes = metadata.len();
    snapshot.sample_rate = source.sample_rate();
    snapshot.channels = source.channels();
    snapshot.duration = source.total_duration();
    let mut stream = OutputStreamBuilder::open_default_stream()
        .map_err(|e| format!("Couldn’t open a local audio output: {e}"))?;
    stream.log_on_drop(false);
    let sink = Sink::connect_new(stream.mixer());
    sink.append(Equalized::new(source, eq.clone(), format == "FLAC"));
    snapshot.playing = true;
    snapshot.seekable = true;
    snapshot.ended = false;
    Ok(PlayingFile {
        sink,
        _stream: stream,
    })
}

fn audio_worker(commands: Receiver<Command>, updates: Sender<(u64, AudioSnapshot)>, eq: EqControl) {
    let mut revision = 0;
    let mut snap = AudioSnapshot::default();
    let mut player: Option<PlayingFile> = None;
    loop {
        let command = if snap.playing {
            commands.recv_timeout(Duration::from_millis(90))
        } else {
            commands.recv().map_err(|_| RecvTimeoutError::Disconnected)
        };
        match command {
            Ok(Command::Open(id, path)) => {
                revision = id;
                player = None;
                snap = AudioSnapshot {
                    format: format_for(&path).unwrap_or_default().into(),
                    path: Some(path.clone()),
                    ..AudioSnapshot::default()
                };
                match start_file(&mut snap, &path, &eq) {
                    Ok(p) => player = Some(p),
                    Err(e) => snap.error = Some(e),
                }
            }
            Ok(command @ (Command::Toggle | Command::SetPlaying(_))) => {
                let play = match command {
                    Command::SetPlaying(play) => play,
                    _ => !snap.playing,
                };
                if play == snap.playing {
                    continue;
                }
                snap.ended = false;
                snap.error = None;
                if let Some(p) = &player {
                    snap.position = p.sink.get_pos();
                    if play {
                        p.sink.play();
                    } else {
                        p.sink.pause();
                    }
                    snap.playing = play;
                } else if play && let Some(path) = snap.path.clone() {
                    snap.position = Duration::ZERO;
                    match start_file(&mut snap, &path, &eq) {
                        Ok(p) => player = Some(p),
                        Err(e) => snap.error = Some(e),
                    }
                }
            }
            Ok(Command::Stop) => {
                player = None;
                snap.position = Duration::ZERO;
                snap.playing = false;
                snap.seekable = false;
                snap.ended = false;
                snap.error = None;
            }
            Ok(command @ (Command::Seek(_) | Command::SeekRelative(_))) => {
                if let Some(p) = &player {
                    let position = match command {
                        Command::Seek(position) => position,
                        Command::SeekRelative(delta) => {
                            let current = p.sink.get_pos();
                            let offset = Duration::from_millis(u64::from(delta.unsigned_abs()));
                            if delta.is_negative() {
                                current.saturating_sub(offset)
                            } else {
                                current.saturating_add(offset)
                            }
                        }
                        _ => unreachable!(),
                    };
                    let target = snap.duration.map_or(position, |end| {
                        position.min(end.saturating_sub(Duration::from_millis(1)))
                    });
                    if let Err(e) = p.sink.try_seek(target) {
                        snap.error = Some(format!("Couldn’t seek this file: {e}"));
                    } else {
                        snap.position = target;
                        snap.error = None;
                    }
                }
            }
            Err(RecvTimeoutError::Timeout) => {
                if let Some(p) = &player {
                    let position = p.sink.get_pos();
                    if p.sink.empty() {
                        snap.position = snap.duration.unwrap_or(snap.position.max(position));
                        snap.playing = false;
                        snap.seekable = false;
                        snap.ended = true;
                        player = None;
                    } else {
                        snap.position = snap.duration.map_or(position, |end| position.min(end));
                    }
                }
            }
            Err(RecvTimeoutError::Disconnected) => return,
        }
        if updates.send((revision, snap.clone())).is_err() {
            return;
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
