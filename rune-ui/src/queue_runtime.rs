//! App wiring for the shared local queue. File writes are coalesced and never
//! run on the audio worker, host playback callback, or UI render path.
use crate::{
    backend::Cmd, queue_order::MAX_OCCURRENCES, queue_session::QueueSession, state::State,
};
use std::{
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex},
    thread::{self, JoinHandle},
    time::{SystemTime, UNIX_EPOCH},
};

type Job = (Arc<QueueSession>, u32);
#[derive(Default)]
struct Shared {
    state: Mutex<(Option<Job>, bool)>,
    notified: Condvar,
    error: Mutex<Option<String>>,
}
struct Writer {
    shared: Arc<Shared>,
    thread: Option<JoinHandle<()>>,
}
impl Writer {
    fn start(root: PathBuf) -> std::io::Result<Self> {
        let shared = Arc::new(Shared::default());
        let worker = Arc::clone(&shared);
        let thread = thread::Builder::new().name("local-queue-checkpoint".into()).spawn(move || loop {
            let mut state = worker.state.lock().unwrap_or_else(|e| e.into_inner());
            while state.0.is_none() && !state.1 {
                state = worker.notified.wait(state).unwrap_or_else(|e| e.into_inner());
            }
            let Some((queue, ms)) = state.0.take() else { break };
            drop(state);
            if let Err(error) = queue.save_in(&root, ms) {
                *worker.error.lock().unwrap_or_else(|e| e.into_inner()) = Some(error);
            }
        })?;
        Ok(Self { shared, thread: Some(thread) })
    }
    fn write(&self, job: Job) {
        self.shared.state.lock().unwrap_or_else(|e| e.into_inner()).0 = Some(job);
        self.shared.notified.notify_one();
    }
}
impl Drop for Writer {
    fn drop(&mut self) {
        self.shared.state.lock().unwrap_or_else(|e| e.into_inner()).1 = true;
        self.shared.notified.notify_one();
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[derive(Default)]
pub(crate) struct Checkpoint {
    writer: Option<Writer>,
    last: Option<(Arc<QueueSession>, u32, bool)>,
    restore: Option<QueueSession>,
}

impl State {
    fn queue_profile_root(&self) -> Option<PathBuf> {
        // Android uses local_only to disable the desktop Spotify backend.
        // Only desktop --local-file is a transient invocation for the queue.
        self.profile_root().filter(|_| !self.demo && (!self.local_only || cfg!(target_os = "android")))
    }

    pub(crate) fn drop_queued_restore(&mut self) {
        self.queue_checkpoint.restore = None;
    }

    pub(crate) fn restore_local_queue(&mut self) {
        let Some(root) = self.queue_profile_root() else { return };
        let paths: std::collections::HashSet<_> = self.library.entries().iter()
            .map(|entry| entry.path.as_path()).collect();
        match QueueSession::load_in(&root, |path| paths.contains(path)) {
            Ok(session) => self.queue_checkpoint.restore = session,
            Err(error) => self.library_status = error,
        }
    }

    pub(crate) fn restore_queued_if_ready(&mut self) -> bool {
        let Some(session) = self.queue_checkpoint.restore.take() else { return false };
        if self.queue_profile_root().is_none() {
            return false;
        }
        #[cfg(target_os = "android")]
        { self.local_audio.wake = self.worker_wake.clone(); }
        self.transport.use_local();
        self.transport.set_local_shuffle(session.shuffle());
        self.local_audio.open_queue_with_modes(session, true, self.transport.queue_modes());
        true
    }

    pub(crate) fn checkpoint_local_queue(&mut self, force: bool) -> bool {
        let mut changed = false;
        if let Some(writer) = &self.queue_checkpoint.writer
            && let Some(error) = writer.shared.error.lock().unwrap_or_else(|e| e.into_inner()).take()
        {
            self.library_status = error;
            changed = true;
        }
        let Some(root) = self.queue_profile_root() else { return changed };
        let Some(ack) = self.local_audio.queue_ack() else { return changed };
        let audio = self.local_audio.snapshot();
        if audio.loading || audio.error.is_some() || audio.occurrence != ack.current() || ack.current().is_none() {
            return changed;
        }
        let position = audio.position.as_millis().min(u128::from(u32::MAX)) as u32;
        let playing = audio.playing;
        if !force && self.queue_checkpoint.last.as_ref().is_some_and(|(previous, ms, was_playing)| {
            Arc::ptr_eq(previous, &ack) && *was_playing == playing && position.abs_diff(*ms) < 3_000
        }) {
            return changed;
        }
        if self.queue_checkpoint.writer.is_none() {
            match Writer::start(root) {
                Ok(writer) => self.queue_checkpoint.writer = Some(writer),
                Err(_) => {
                    self.library_status = "Couldn’t start the local queue save worker.".into();
                    return true;
                }
            }
        }
        if let Some(writer) = &self.queue_checkpoint.writer {
            writer.write((Arc::clone(&ack), position));
            self.queue_checkpoint.last = Some((ack, position, playing));
        }
        changed
    }

    pub(crate) fn create_local_playlist(&mut self) {
        match self.local_playlists.create(self.local_playlist_name.text.trim()) {
            Ok(id) => {
                self.local_playlist_selected = Some(id);
                self.local_playlist_name = rune::TextEdit::new("");
                self.library_status = "Playlist created. Add tracks from the local library.".into();
            }
            Err(error) => self.library_status = error,
        }
    }

    pub(crate) fn add_to_local_playlist(&mut self, id: &str, path: &Path) {
        self.library_status = match self.local_playlists.append(id, path, &self.library) {
            Ok(()) => "Added a new slot to the playlist.".into(),
            Err(error) => error,
        };
    }

    pub(crate) fn play_selected_collection(&mut self, shuffle: bool) {
        let paths = if let Some(id) = self.local_playlist_selected.as_deref() {
            self.local_playlists.track_slots(id, &self.library).into_iter().map(|(_, path)| path).collect()
        } else {
            self.library.entries().iter().map(|entry| entry.path.clone()).collect()
        };
        self.begin_local_queue(paths, if shuffle { None } else { Some(0) }, shuffle);
    }

    pub(crate) fn play_library_occurrence(&mut self, path: &Path) {
        let paths: Vec<_> = self.library.entries().iter().map(|entry| entry.path.clone()).collect();
        if let Some(slot) = paths.iter().position(|item| item == path) {
            self.begin_local_queue(paths, Some(slot), self.transport.local_shuffle_enabled());
        }
    }

    pub(crate) fn play_playlist_occurrence(&mut self, id: &str, original_slot: usize) {
        let entries = self.local_playlists.track_slots(id, &self.library);
        if let Some(slot) = entries.iter().position(|(slot, _)| *slot == original_slot) {
            self.begin_local_queue(entries.into_iter().map(|(_, path)| path).collect(),
                Some(slot), self.transport.local_shuffle_enabled());
        }
    }

    pub(crate) fn begin_local_queue(&mut self, paths: Vec<PathBuf>, selected: Option<usize>, shuffle: bool) -> bool {
        if paths.is_empty() || paths.len() > MAX_OCCURRENCES {
            self.library_status = "Choose a non-empty local collection with at most 4,096 tracks.".into();
            return false;
        }
        let seed = SystemTime::now().duration_since(UNIX_EPOCH).map_or(1, |t| t.as_nanos() as u64);
        let Some(session) = QueueSession::new(paths, selected, shuffle, seed) else {
            self.library_status = "Couldn’t open the local queue.".into();
            return false;
        };
        self.drop_queued_restore();
        self.checkpoint_local_queue(true);
        self.cancel_server_playback();
        if self.premium && self.playback.as_ref().is_some_and(|v| v.is_playing) {
            self.send(Cmd::Pause);
        }
        self.discovery.listens.break_run();
        self.transport.use_local();
        self.transport.set_local_shuffle(shuffle);
        self.server_track_label = None;
        self.source.current_track = None;
        self.local_audio.open_queue_with_modes(session, false, self.transport.queue_modes());
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shuffle_toggle_without_a_live_queue_does_not_start_audio() {
        let mut state = State::new();
        let root = tempfile::tempdir().unwrap();
        let marker = root.path().join("file.flac");
        std::fs::write(&marker, b"not audio, but never opened").unwrap();
        assert!(state.library.add(&marker).unwrap());
        assert!(state.apply_transport(crate::transport::Action::Shuffle));
        let info = state.transport_info();
        assert!(info.shuffle);
        assert_eq!(info.source, "idle");
        assert!(!info.playing);
        assert!(state.local_audio.snapshot().path.is_none());
    }
}
