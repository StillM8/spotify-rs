//! Per-profile timestamp markers for exact on-device files. A marker neither
//! edits nor moves audio, and a different file at the same path is a new key.

use openssl::sha::Sha256;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs::{self, File, Metadata, OpenOptions},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
    time::UNIX_EPOCH,
};

const FILE_NAME: &str = "playback-bookmarks.json";
const VERSION: u32 = 1;
const MAX_BYTES: usize = 2 * 1024 * 1024;
const MAX_TRACKS: usize = 512;
const MAX_PER_TRACK: usize = 64;
const MAX_TOTAL: usize = 4096;
const MAX_LABEL_CHARS: usize = 80;
// A storage sanity check only; the player must use the real seekable duration.
const MAX_TIMESTAMP_MS: u64 = 365 * 24 * 60 * 60 * 1000;

#[derive(Clone, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(transparent)]
pub struct TrackKey(String);

impl TrackKey {
    /// Identify the file currently at this path, without reading or decoding audio.
    pub fn identify(path: &Path) -> Result<Self, String> {
        let canonical =
            fs::canonicalize(path).map_err(|_| "The local audio file is unavailable.")?;
        let metadata =
            fs::metadata(&canonical).map_err(|_| "Couldn’t identify the local audio file.")?;
        Self::from_open_file(&canonical, &metadata)
    }

    /// The player should pass its already-canonical path and metadata taken
    /// from the exact file handle it opened to decode, not a second path lookup.
    pub fn from_open_file(canonical_path: &Path, metadata: &Metadata) -> Result<Self, String> {
        let supported = canonical_path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("mp3") || ext.eq_ignore_ascii_case("flac"));
        if !canonical_path.is_absolute() || !supported || !metadata.is_file() || metadata.len() == 0
        {
            return Err("Choose a nonempty on-device MP3 or FLAC file.".into());
        }

        let modified = metadata
            .modified()
            .map_err(|_| "This file does not report a modification time.")?;
        let (before_epoch, elapsed) = match modified.duration_since(UNIX_EPOCH) {
            Ok(elapsed) => (0, elapsed),
            Err(error) => (1, error.duration()),
        };
        let mut digest = Sha256::new();
        digest.update(b"rune-playback-bookmark-file-v1\0");
        #[cfg(unix)]
        {
            use std::os::unix::{ffi::OsStrExt, fs::MetadataExt};
            let bytes = canonical_path.as_os_str().as_bytes();
            digest.update(&(bytes.len() as u64).to_le_bytes());
            digest.update(bytes);
            digest.update(&metadata.dev().to_le_bytes());
            digest.update(&metadata.ino().to_le_bytes());
            digest.update(&metadata.ctime().to_le_bytes());
            digest.update(&metadata.ctime_nsec().to_le_bytes());
        }
        #[cfg(windows)]
        {
            use std::os::windows::{ffi::OsStrExt, fs::MetadataExt};
            let path = canonical_path.as_os_str();
            digest.update(&(path.encode_wide().count() as u64).to_le_bytes());
            for unit in path.encode_wide() {
                digest.update(&unit.to_le_bytes());
            }
            digest.update(&metadata.creation_time().to_le_bytes());
        }
        #[cfg(not(any(unix, windows)))]
        {
            let bytes = canonical_path.as_os_str().as_encoded_bytes();
            digest.update(&(bytes.len() as u64).to_le_bytes());
            digest.update(bytes);
        }
        digest.update(&metadata.len().to_le_bytes());
        digest.update(&[before_epoch]);
        digest.update(&elapsed.as_secs().to_le_bytes());
        digest.update(&elapsed.subsec_nanos().to_le_bytes());

        use std::fmt::Write as _;
        let mut key = String::with_capacity(64);
        for byte in digest.finish() {
            let _ = write!(key, "{byte:02x}");
        }
        Ok(Self(key))
    }

    fn valid(&self) -> bool {
        self.0.len() == 64
            && self
                .0
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    }
}

pub(crate) fn format_timestamp(ms: u64) -> String {
    let secs = ms / 1_000;
    if secs >= 3_600 {
        format!("{}:{:02}:{:02}", secs / 3_600, secs / 60 % 60, secs % 60)
    } else {
        format!("{}:{:02}", secs / 60, secs % 60)
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Bookmark {
    pub id: u64,
    pub at_ms: u64,
    pub label: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TrackMarks {
    key: TrackKey,
    markers: Vec<Bookmark>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Index {
    version: u32,
    next_id: u64,
    tracks: Vec<TrackMarks>,
}

impl Default for Index {
    fn default() -> Self {
        Self {
            version: VERSION,
            next_id: 1,
            tracks: Vec::new(),
        }
    }
}

#[derive(Clone, Default)]
pub struct PlaybackBookmarks {
    root: Option<PathBuf>,
    index: Index,
    disk: Option<Index>,
}

impl PlaybackBookmarks {
    pub fn transient() -> Self {
        Self::default()
    }

    /// Load only this profile's exact root, never a default profile fallback.
    pub fn load_in(root: &Path) -> Result<Self, String> {
        check_root(root)?;
        let disk = read_index(&root.join(FILE_NAME))?;
        Ok(Self {
            root: Some(root.to_owned()),
            index: disk.clone().unwrap_or_default(),
            disk,
        })
    }

    /// Save atomically. A store already scoped to one profile cannot be written
    /// to another, and a stale window cannot overwrite a more recent edit.
    pub fn save_in(&mut self, root: &Path) -> Result<(), String> {
        if self
            .root
            .as_deref()
            .is_some_and(|existing| existing != root)
        {
            return Err("These bookmarks belong to another profile.".into());
        }
        check_root(root)?;
        let bytes = serde_json::to_vec(&self.index)
            .map_err(|_| "Couldn’t encode the playback bookmarks.")?;
        if bytes.len() > MAX_BYTES {
            return Err("The playback bookmarks use too much storage.".into());
        }
        let _lock = lock(root)?;
        let path = root.join(FILE_NAME);
        if read_index(&path)? != self.disk {
            return Err(
                "Another window changed these bookmarks. Reload the profile before editing.".into(),
            );
        }
        let mut temporary = tempfile::NamedTempFile::new_in(root)
            .map_err(|_| "Couldn’t create a private playback bookmarks file.")?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            temporary
                .as_file()
                .set_permissions(fs::Permissions::from_mode(0o600))
                .map_err(|_| "Couldn’t make the playback bookmarks file private.")?;
        }
        temporary
            .write_all(&bytes)
            .and_then(|()| temporary.as_file().sync_all())
            .map_err(|_| "Couldn’t save the playback bookmarks.")?;
        temporary
            .persist(path)
            .map_err(|_| "Couldn’t save the playback bookmarks.")?;
        self.root = Some(root.to_owned());
        self.disk = Some(self.index.clone());
        Ok(())
    }

    /// Chronological, with insertion order as the tie-breaker at one position.
    pub fn list(&self, key: &TrackKey) -> &[Bookmark] {
        self.index
            .tracks
            .iter()
            .find(|marks| &marks.key == key)
            .map(|marks| marks.markers.as_slice())
            .unwrap_or_default()
    }

    /// Add a marker in memory. The caller validates seekability/duration and
    /// persists the successful edit with save_in when a profile root is available.
    pub fn add(&mut self, key: &TrackKey, at_ms: u64) -> Result<u64, String> {
        if !key.valid() {
            return Err("This local file identity is invalid.".into());
        }
        if at_ms > MAX_TIMESTAMP_MS {
            return Err("This bookmark timestamp is out of range.".into());
        }
        let track_index = self.index.tracks.iter().position(|marks| &marks.key == key);
        if track_index.is_some_and(|i| self.index.tracks[i].markers.len() >= MAX_PER_TRACK) {
            return Err(format!("Keep up to {MAX_PER_TRACK} bookmarks for a file."));
        }
        if track_index.is_none() && self.index.tracks.len() >= MAX_TRACKS {
            return Err(format!(
                "Keep bookmarks for up to {MAX_TRACKS} files per profile."
            ));
        }
        if self
            .index
            .tracks
            .iter()
            .map(|marks| marks.markers.len())
            .sum::<usize>()
            >= MAX_TOTAL
        {
            return Err(format!(
                "Keep up to {MAX_TOTAL} playback bookmarks per profile."
            ));
        }
        let id = self.index.next_id;
        self.index.next_id = id.checked_add(1).ok_or("No bookmark IDs are available.")?;
        let marker = Bookmark {
            id,
            at_ms,
            label: format!("Bookmark at {}", format_timestamp(at_ms)),
        };
        if let Some(i) = track_index {
            let markers = &mut self.index.tracks[i].markers;
            let position = markers.partition_point(|existing| existing.at_ms <= at_ms);
            markers.insert(position, marker);
        } else {
            self.index.tracks.push(TrackMarks {
                key: key.clone(),
                markers: vec![marker],
            });
        }
        Ok(id)
    }

    pub fn rename(&mut self, key: &TrackKey, id: u64, label: &str) -> Result<(), String> {
        let label = checked_label(label)?.to_owned();
        let marker = self
            .index
            .tracks
            .iter_mut()
            .find(|marks| &marks.key == key)
            .and_then(|marks| marks.markers.iter_mut().find(|marker| marker.id == id))
            .ok_or("This playback bookmark is no longer available.")?;
        marker.label = label;
        Ok(())
    }

    /// Remove only this marker and only for this file identity.
    pub fn remove(&mut self, key: &TrackKey, id: u64) -> Result<(), String> {
        let i = self
            .index
            .tracks
            .iter()
            .position(|marks| &marks.key == key)
            .ok_or("This playback bookmark is no longer available.")?;
        let markers = &mut self.index.tracks[i].markers;
        let position = markers
            .iter()
            .position(|marker| marker.id == id)
            .ok_or("This playback bookmark is no longer available.")?;
        markers.remove(position);
        if markers.is_empty() {
            self.index.tracks.remove(i);
        }
        Ok(())
    }
}

fn check_root(path: &Path) -> Result<(), String> {
    if path.is_absolute()
        && match fs::symlink_metadata(path) {
            Ok(meta) => meta.is_dir(),
            Err(error) => error.kind() == ErrorKind::NotFound,
        }
    {
        Ok(())
    } else {
        Err("The profile’s playback bookmarks directory is unavailable.".into())
    }
}

fn lock(root: &Path) -> Result<File, String> {
    fs::create_dir_all(root).map_err(|_| "Couldn’t create the playback bookmarks directory.")?;
    check_root(root)?;
    let path = root.join(".playback-bookmarks.lock");
    match fs::symlink_metadata(&path) {
        Ok(meta) if !meta.is_file() => return Err("The playback bookmarks lock is invalid.".into()),
        Ok(_) => {}
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(_) => return Err("Couldn’t open the playback bookmarks lock.".into()),
    }
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let file = options
        .open(path)
        .map_err(|_| "Couldn’t open the playback bookmarks lock.")?;
    file.try_lock()
        .map_err(|_| "Another window is saving playback bookmarks. Try again in a moment.")?;
    Ok(file)
}

fn read_index(path: &Path) -> Result<Option<Index>, String> {
    match fs::symlink_metadata(path) {
        Ok(meta) if !meta.is_file() || meta.len() > MAX_BYTES as u64 => {
            return Err("The playback bookmarks file is not supported.".into());
        }
        Ok(_) => {}
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("Couldn’t read the playback bookmarks.".into()),
    }
    let file = File::open(path).map_err(|_| "Couldn’t read the playback bookmarks.")?;
    let meta = file
        .metadata()
        .map_err(|_| "Couldn’t inspect the playback bookmarks.")?;
    if !meta.is_file() || meta.len() > MAX_BYTES as u64 {
        return Err("The playback bookmarks file is not supported.".into());
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if meta.permissions().mode() & 0o077 != 0 {
            return Err("The playback bookmarks file is not private.".into());
        }
    }
    let mut bytes = Vec::new();
    file.take((MAX_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| "Couldn’t read the playback bookmarks.")?;
    if bytes.len() > MAX_BYTES {
        return Err("The playback bookmarks use too much storage.".into());
    }
    let index: Index =
        serde_json::from_slice(&bytes).map_err(|_| "The playback bookmarks file is invalid.")?;
    validate(&index)?;
    Ok(Some(index))
}

fn validate(index: &Index) -> Result<(), String> {
    if index.version != VERSION || index.next_id == 0 || index.tracks.len() > MAX_TRACKS {
        return Err("The playback bookmarks file is not supported.".into());
    }
    let mut seen_keys = HashSet::new();
    let mut seen_ids = HashSet::new();
    for marks in &index.tracks {
        if !marks.key.valid()
            || !seen_keys.insert(&marks.key)
            || marks.markers.is_empty()
            || marks.markers.len() > MAX_PER_TRACK
        {
            return Err("The playback bookmarks file contains an invalid track record.".into());
        }
        let mut last = None;
        for marker in &marks.markers {
            let order = (marker.at_ms, marker.id);
            if marker.id == 0
                || marker.id >= index.next_id
                || !seen_ids.insert(marker.id)
                || seen_ids.len() > MAX_TOTAL
                || marker.at_ms > MAX_TIMESTAMP_MS
                || checked_label(&marker.label).ok() != Some(marker.label.as_str())
                || last.is_some_and(|last| order <= last)
            {
                return Err("The playback bookmarks file contains an invalid marker.".into());
            }
            last = Some(order);
        }
    }
    Ok(())
}

fn checked_label(label: &str) -> Result<&str, String> {
    let trimmed = label.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > MAX_LABEL_CHARS
        || label.chars().any(|ch| {
            ch.is_control() || matches!(ch, '\u{2028}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
        })
    {
        return Err(format!(
            "Use a bookmark label of 1–{MAX_LABEL_CHARS} visible characters."
        ));
    }
    Ok(trimmed)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn fixture(path: &Path, content: &[u8]) -> PathBuf {
        fs::create_dir_all(path.parent().unwrap()).unwrap();
        fs::write(path, content).unwrap();
        fs::canonicalize(path).unwrap()
    }

    #[test]
    fn names_never_decide_identity_and_exact_open_file_agrees() {
        let dir = tempfile::tempdir().unwrap();
        let one = fixture(&dir.path().join("one/mix.flac"), b"local file one");
        let two = fixture(&dir.path().join("two/mix.flac"), b"local file two");
        let key = TrackKey::identify(&one).unwrap();
        assert_eq!(
            key,
            TrackKey::from_open_file(&one, &File::open(&one).unwrap().metadata().unwrap()).unwrap()
        );
        let mut store = PlaybackBookmarks::transient();
        store.add(&key, 12_000).unwrap();
        assert!(store.list(&TrackKey::identify(&two).unwrap()).is_empty());
        assert_eq!(store.list(&key).len(), 1);
    }

    #[test]
    fn replacing_same_length_file_keeps_old_markers_unattached() {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(&dir.path().join("song.mp3"), b"original");
        let mut store = PlaybackBookmarks::transient();
        let old = TrackKey::identify(&path).unwrap();
        store.add(&old, 8000).unwrap();
        let replacement = fixture(&dir.path().join("replacement.mp3"), b"different");
        // Distinct directory entries and a different file identity even when
        // a filesystem reports coarse mtime and length alone could collide.
        fs::write(&replacement, b"replaced").unwrap();
        fs::rename(replacement, &path).unwrap();
        let new = TrackKey::identify(&path).unwrap();
        assert_ne!(old, new);
        assert!(store.list(&new).is_empty());
        assert_eq!(store.list(&old).len(), 1);
    }

    #[test]
    fn sorting_rename_remove_and_privacy_survive_reopen() {
        let dir = tempfile::tempdir().unwrap();
        let path = fixture(&dir.path().join("private-mix.mp3"), b"audio content");
        let key = TrackKey::identify(&path).unwrap();
        let a = dir.path().join("profile-a");
        let b = dir.path().join("profile-b");
        let mut store = PlaybackBookmarks::load_in(&a).unwrap();
        let later = store.add(&key, 30_000).unwrap();
        let earlier = store.add(&key, 1000).unwrap();
        let tied = store.add(&key, 30_000).unwrap();
        store.rename(&key, tied, " Chorus ").unwrap();
        store.save_in(&a).unwrap();
        assert!(store.save_in(&b).is_err());
        assert!(
            PlaybackBookmarks::load_in(&b)
                .unwrap()
                .list(&key)
                .is_empty()
        );

        let mut store = PlaybackBookmarks::load_in(&a).unwrap();
        let rows = store.list(&key);
        assert_eq!(
            rows.iter().map(|row| row.id).collect::<Vec<_>>(),
            [earlier, later, tied]
        );
        assert_eq!(rows[2].label, "Chorus");
        store.remove(&key, later).unwrap();
        store.save_in(&a).unwrap();
        assert_eq!(PlaybackBookmarks::load_in(&a).unwrap().list(&key).len(), 2);
        let saved = fs::read_to_string(a.join(FILE_NAME)).unwrap();
        assert!(!saved.contains("private-mix"));
        assert_eq!(fs::read(path).unwrap(), b"audio content");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(a.join(FILE_NAME))
                    .unwrap()
                    .permissions()
                    .mode()
                    & 0o777,
                0o600
            );
        }
    }

    #[cfg(unix)]
    #[test]
    fn refuses_symlink_settings_and_preserves_invalid_data() {
        use std::os::unix::{fs::PermissionsExt, fs::symlink};
        let dir = tempfile::tempdir().unwrap();
        let private = dir.path().join("outside");
        fs::write(&private, b"untouched").unwrap();
        let path = dir.path().join(FILE_NAME);
        symlink(&private, &path).unwrap();
        assert!(PlaybackBookmarks::load_in(dir.path()).is_err());
        assert!(PlaybackBookmarks::transient().save_in(dir.path()).is_err());
        assert_eq!(fs::read(&private).unwrap(), b"untouched");
        fs::remove_file(&path).unwrap();
        fs::write(&path, b"{bad").unwrap();
        fs::set_permissions(&path, fs::Permissions::from_mode(0o600)).unwrap();
        assert!(PlaybackBookmarks::load_in(dir.path()).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"{bad");
    }

    #[test]
    fn stale_windows_never_overwrite_and_bounds_are_checked() {
        let dir = tempfile::tempdir().unwrap();
        let key = TrackKey::identify(&fixture(&dir.path().join("clip.flac"), b"local")).unwrap();
        let mut first = PlaybackBookmarks::load_in(dir.path()).unwrap();
        let mut second = PlaybackBookmarks::load_in(dir.path()).unwrap();
        for i in 0..MAX_PER_TRACK {
            first.add(&key, i as u64).unwrap();
        }
        assert!(first.add(&key, 1000).is_err());
        assert!(first.rename(&key, 1, "bad\nlabel").is_err());
        first.save_in(dir.path()).unwrap();
        second.add(&key, 123).unwrap();
        assert!(second.save_in(dir.path()).is_err());
        assert_eq!(
            PlaybackBookmarks::load_in(dir.path())
                .unwrap()
                .list(&key)
                .len(),
            MAX_PER_TRACK
        );
    }
}
