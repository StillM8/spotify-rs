//! Player-facing bookmark decisions. The audio worker owns seek and identity acknowledgement.
use crate::{
    playback_bookmarks::{Bookmark, PlaybackBookmarks, TrackKey},
    state::State,
};
use rune::TextEdit;
use std::time::{Duration, Instant};

#[derive(Default)]
pub(crate) struct BookmarkUi {
    pub open: bool,
    pub menu_id: Option<u64>,
    pub rename_id: Option<u64>,
    pub remove_id: Option<u64>,
    pub feedback_id: Option<u64>,
    pub rename_text: TextEdit,
    pub notice: String,
    pub(crate) just_saved: bool,
    track: Option<(u64, u64)>,
    expires: Option<Instant>,
    jump: Option<PendingJump>,
}

struct PendingJump {
    request: u64,
    id: u64,
    at_ms: u64,
    until: Instant,
}

pub(crate) use crate::playback_bookmarks::format_timestamp as bookmark_time;

impl State {
    pub(crate) fn load_playback_bookmarks(&mut self) {
        self.bookmarks_ui = BookmarkUi::default();
        self.playback_bookmarks = self.profile_root().and_then(|root| {
            match PlaybackBookmarks::load_in(&root) {
                Ok(bookmarks) => Some(bookmarks),
                Err(error) => {
                    self.bookmarks_ui.notice = error;
                    None
                }
            }
        });
    }

    fn active_bookmark_key(&self) -> Option<&TrackKey> {
        let local = self.local_audio.snapshot();
        if !self.is_on_device_route()
            || local.loading
            || !local.seekable
            || local.duration.is_none_or(|duration| duration.is_zero())
        {
            return None;
        }
        local.bookmark_key.as_ref()
    }

    pub(crate) fn bookmark_available(&self) -> bool {
        self.playback_bookmarks.is_some() && self.active_bookmark_key().is_some()
    }

    pub(crate) fn bookmark_entries(&self) -> &[Bookmark] {
        self.active_bookmark_key()
            .and_then(|key| self.playback_bookmarks.as_ref().map(|store| store.list(key)))
            .unwrap_or_default()
    }

    pub(crate) fn open_bookmarks(&mut self) {
        self.sync_bookmark_track();
        if self.bookmark_available() {
            self.row_menu = None;
            self.queue_panel_open = false;
            self.shortcuts_open = false;
            self.bookmarks_ui.open = !self.bookmarks_ui.open;
            self.bookmarks_ui.menu_id = None;
            self.bookmarks_ui.rename_id = None;
            self.bookmarks_ui.remove_id = None;
        }
    }

    fn verified_bookmark_key(&self) -> Result<TrackKey, String> {
        let active = self.active_bookmark_key().ok_or("This local track can’t be bookmarked.")?;
        let path = self.local_audio.snapshot().path.as_deref().ok_or("No local track is loaded.")?;
        if &TrackKey::identify(path)? != active {
            return Err("This file changed. Reopen it before using bookmarks.".into());
        }
        Ok(active.clone())
    }

    fn change_bookmarks<T>(
        &mut self,
        change: impl FnOnce(&mut PlaybackBookmarks) -> Result<T, String>,
    ) -> Result<T, String> {
        let root = self.profile_root().ok_or("This profile’s bookmark storage isn’t available.")?;
        let mut candidate = self.playback_bookmarks.clone().ok_or("Bookmarks couldn’t be opened for this profile.")?;
        let result = change(&mut candidate)?;
        candidate.save_in(&root)?;
        self.playback_bookmarks = Some(candidate);
        Ok(result)
    }

    fn bookmark_notice(&mut self, message: String, saved: bool, flash: bool) {
        self.bookmarks_ui.notice = message;
        self.bookmarks_ui.just_saved = saved;
        self.bookmarks_ui.expires = flash.then(|| Instant::now() + Duration::from_secs(3));
    }

    pub(crate) fn add_playback_bookmark(&mut self) {
        self.sync_bookmark_track();
        if self.bookmarks_ui.jump.is_some() || self.scrub.is_some() {
            return;
        }
        let local = self.local_audio.snapshot();
        let end = local.duration.map(duration_ms).unwrap_or(0);
        let at_ms = duration_ms(local.position).min(end.saturating_sub(1));
        let result = self.verified_bookmark_key().and_then(|track| {
            self.change_bookmarks(|store| store.add(&track, at_ms))
        });
        match result {
            Ok(id) => {
                self.bookmarks_ui.feedback_id = Some(id);
                self.bookmark_notice(format!("Saved {}", bookmark_time(at_ms)), true, true);
            }
            Err(error) => self.bookmark_notice(error, false, false),
        }
    }

    pub(crate) fn jump_playback_bookmark(&mut self, id: u64) {
        self.sync_bookmark_track();
        if self.bookmarks_ui.jump.is_some() {
            return;
        }
        let result = self.verified_bookmark_key().and_then(|track| {
            let at_ms = self
                .bookmark_entries()
                .iter()
                .find(|mark| mark.id == id)
                .ok_or("This bookmark is no longer on the current track.")?
                .at_ms;
            let duration = self.local_audio.snapshot().duration.map(duration_ms).unwrap_or(0);
            if at_ms >= duration {
                return Err("This bookmark is outside the current track.".into());
            }
            let request = self
                .local_audio
                .seek_bookmark(&track, Duration::from_millis(at_ms))
                .ok_or("Couldn’t request the bookmark jump.")?;
            Ok((request, at_ms))
        });
        self.bookmarks_ui.menu_id = None;
        match result {
            Ok((request, at_ms)) => {
                self.discovery.listens.discontinuity();
                self.scrub = None;
                self.bookmarks_ui.jump = Some(PendingJump {
                    request,
                    id,
                    at_ms,
                    until: Instant::now() + Duration::from_secs(8),
                });
                self.bookmark_notice(format!("Jumping to {}…", bookmark_time(at_ms)), false, false);
            }
            Err(error) => self.bookmark_notice(error, false, false),
        }
    }

    pub(crate) fn rename_playback_bookmark(&mut self, id: u64, label: &str) {
        self.sync_bookmark_track();
        match self.verified_bookmark_key().and_then(|track| {
            self.change_bookmarks(|store| store.rename(&track, id, label))
        }) {
            Ok(()) => {
                self.bookmarks_ui.rename_id = None;
                self.bookmarks_ui.menu_id = None;
                self.bookmark_notice("Bookmark renamed.".into(), false, true);
            }
            Err(error) => self.bookmark_notice(error, false, false),
        }
    }

    pub(crate) fn remove_playback_bookmark(&mut self, id: u64) {
        self.sync_bookmark_track();
        match self.verified_bookmark_key().and_then(|track| {
            self.change_bookmarks(|store| store.remove(&track, id))
        }) {
            Ok(()) => {
                self.bookmarks_ui.remove_id = None;
                self.bookmarks_ui.menu_id = None;
                self.bookmarks_ui.feedback_id = None;
                self.bookmark_notice("Bookmark removed.".into(), false, true);
            }
            Err(error) => self.bookmark_notice(error, false, false),
        }
    }

    fn sync_bookmark_track(&mut self) -> bool {
        let track = self.bookmark_available().then(|| self.local_audio.track_key());
        if track == self.bookmarks_ui.track {
            return false;
        }
        self.bookmarks_ui = BookmarkUi { track, ..BookmarkUi::default() };
        true
    }

    pub(crate) fn poll_bookmarks(&mut self) -> bool {
        let mut changed = self.sync_bookmark_track();
        while let Some((id, result)) = self.local_audio.take_bookmark_seek_result() {
            if self.bookmarks_ui.jump.as_ref().is_none_or(|jump| jump.request != id) {
                continue;
            }
            let pending = self.bookmarks_ui.jump.take().expect("matched bookmark request");
            match result {
                Ok(()) => {
                    self.bookmarks_ui.feedback_id = Some(pending.id);
                    let paused = if self.local_audio.snapshot().playing { "" } else { " · Paused" };
                    self.bookmark_notice(format!("Back at {}{paused}", bookmark_time(pending.at_ms)), false, true);
                    self.checkpoint_local_queue(true);
                }
                Err(error) => self.bookmark_notice(error, false, false),
            }
            changed = true;
        }
        let now = Instant::now();
        if self.bookmarks_ui.jump.as_ref().is_some_and(|jump| jump.until <= now) {
            self.bookmarks_ui.jump = None;
            self.bookmark_notice("The jump is taking longer than expected.".into(), false, false);
            changed = true;
        }
        if self.bookmarks_ui.expires.is_some_and(|until| until <= now) {
            self.bookmarks_ui.expires = None;
            self.bookmarks_ui.notice.clear();
            self.bookmarks_ui.just_saved = false;
            changed = true;
        }
        changed
    }

    pub(crate) fn bookmark_poll_after(&self) -> Option<Duration> {
        if self.bookmarks_ui.jump.is_some() {
            Some(Duration::from_millis(50))
        } else {
            let now = Instant::now();
            self.bookmarks_ui.expires.map(|until| until.saturating_duration_since(now))
        }
    }
}

fn duration_ms(t: Duration) -> u64 {
    t.as_millis().try_into().unwrap_or(u64::MAX)
}
