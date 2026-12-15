//! Private, per-profile lists of local-library bookmarks. Each position is a
//! distinct slot, even when several slots name the same file. No audio is copied.

use crate::library::LocalLibrary;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
};

const FILE_NAME: &str = "local-playlists.json";
const VERSION: u32 = 1;
const MAX_BYTES: usize = 2 * 1024 * 1024;
const MAX_PLAYLISTS: usize = 64;
const MAX_SLOTS: usize = 1024;
const MAX_PATH_BYTES: usize = 4096;
const MAX_NAME_CHARS: usize = 72;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct LocalPlaylist {
    pub id: String,
    pub name: String,
    pub tracks: Vec<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Index {
    version: u32,
    playlists: Vec<LocalPlaylist>,
}

impl Default for Index {
    fn default() -> Self {
        Self {
            version: VERSION,
            playlists: Vec::new(),
        }
    }
}

pub struct LocalPlaylists {
    root: Option<PathBuf>,
    index: Index,
    // Distinguishes external changes from the initial pruning of removed bookmarks.
    disk: Option<Index>,
}

impl Default for LocalPlaylists {
    fn default() -> Self {
        Self::transient()
    }
}

impl LocalPlaylists {
    pub fn transient() -> Self {
        Self {
            root: None,
            index: Index::default(),
            disk: None,
        }
    }

    /// Pass the current profile's root and its LocalLibrary, never another profile's index.
    pub fn load_in(root: &Path, library: &LocalLibrary) -> Result<Self, String> {
        if !root.is_absolute() || !valid_root(root) {
            return Err("The profile’s local playlist directory is unavailable.".into());
        }
        let disk = read_index(&root.join(FILE_NAME))?;
        let mut index = disk.clone().unwrap_or_default();
        prune(&mut index, library);
        Ok(Self {
            root: Some(root.to_owned()),
            index,
            disk,
        })
    }

    pub fn entries(&self) -> &[LocalPlaylist] {
        &self.index.playlists
    }

    pub fn get(&self, id: &str) -> Option<&LocalPlaylist> {
        self.entries().iter().find(|playlist| playlist.id == id)
    }

    /// Recheck today's membership, preserving original slot indices and duplicates.
    pub fn track_slots(&self, id: &str, library: &LocalLibrary) -> Vec<(usize, PathBuf)> {
        let allowed = members(library);
        self.get(id)
            .map(|playlist| {
                playlist
                    .tracks
                    .iter()
                    .enumerate()
                    .filter(|(_, path)| allowed.contains(path.as_path()))
                    .map(|(slot, path)| (slot, path.clone()))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub fn create(&mut self, name: &str) -> Result<String, String> {
        if self.entries().len() >= MAX_PLAYLISTS {
            return Err(format!(
                "Keep up to {MAX_PLAYLISTS} local playlists per profile."
            ));
        }
        let name = checked_name(name)?.to_owned();
        let id = new_id(&self.index)?;
        let mut next = self.index.clone();
        next.playlists.push(LocalPlaylist {
            id: id.clone(),
            name,
            tracks: Vec::new(),
        });
        self.commit(next)?;
        Ok(id)
    }

    pub fn rename(&mut self, id: &str, name: &str) -> Result<(), String> {
        let name = checked_name(name)?;
        let mut next = self.index.clone();
        let playlist = edit(&mut next, id)?;
        if playlist.name != name {
            playlist.name = name.to_owned();
            self.commit(next)?;
        }
        Ok(())
    }

    /// Add one occurrence of an existing canonical bookmark. Duplicates are never folded.
    pub fn append(&mut self, id: &str, path: &Path, library: &LocalLibrary) -> Result<(), String> {
        if !valid_path(path) || !library.entries().iter().any(|entry| entry.path == path) {
            return Err("Add this file to the current profile’s local library first.".into());
        }
        let mut next = self.index.clone();
        let playlist = edit(&mut next, id)?;
        if playlist.tracks.len() >= MAX_SLOTS {
            return Err(format!(
                "A local playlist can hold up to {MAX_SLOTS} slots."
            ));
        }
        playlist.tracks.push(path.to_owned());
        self.commit(next)
    }

    /// Remove exactly one occurrence by its zero-based slot. Never deletes a file.
    pub fn remove_slot(&mut self, id: &str, slot: usize) -> Result<(), String> {
        let mut next = self.index.clone();
        let playlist = edit(&mut next, id)?;
        if slot >= playlist.tracks.len() {
            return Err("That playlist slot is no longer available.".into());
        }
        playlist.tracks.remove(slot);
        self.commit(next)
    }

    /// Prune removed library bookmarks. Only playlist references are affected.
    pub fn reconcile(&mut self, library: &LocalLibrary) -> Result<usize, String> {
        let mut next = self.index.clone();
        let removed = prune(&mut next, library);
        if removed > 0 {
            self.commit(next)?;
        }
        Ok(removed)
    }

    fn commit(&mut self, next: Index) -> Result<(), String> {
        let bytes =
            serde_json::to_vec(&next).map_err(|_| "Couldn’t encode the local playlists.")?;
        if bytes.len() > MAX_BYTES {
            return Err("The local playlists use too much storage.".into());
        }
        if let Some(root) = &self.root {
            let _lock = lock(root)?;
            let file = root.join(FILE_NAME);
            if read_index(&file)? != self.disk {
                return Err(
                    "Another window changed these playlists. Reload this profile before editing."
                        .into(),
                );
            }
            let mut temporary = tempfile::NamedTempFile::new_in(root)
                .map_err(|_| "Couldn’t save local playlists.")?;
            temporary
                .write_all(&bytes)
                .and_then(|()| temporary.as_file().sync_all())
                .map_err(|_| "Couldn’t save local playlists.")?;
            temporary
                .persist(file)
                .map_err(|_| "Couldn’t save local playlists.")?;
            self.disk = Some(next.clone());
        }
        self.index = next;
        Ok(())
    }
}

fn edit<'a>(index: &'a mut Index, id: &str) -> Result<&'a mut LocalPlaylist, String> {
    index
        .playlists
        .iter_mut()
        .find(|playlist| playlist.id == id)
        .ok_or_else(|| "This local playlist is no longer available.".into())
}

fn members(library: &LocalLibrary) -> HashSet<&Path> {
    library
        .entries()
        .iter()
        .map(|entry| entry.path.as_path())
        .collect()
}

fn prune(index: &mut Index, library: &LocalLibrary) -> usize {
    let allowed = members(library);
    index
        .playlists
        .iter_mut()
        .map(|playlist| {
            let before = playlist.tracks.len();
            playlist
                .tracks
                .retain(|path| allowed.contains(path.as_path()));
            before - playlist.tracks.len()
        })
        .sum()
}

fn valid_root(path: &Path) -> bool {
    match fs::symlink_metadata(path) {
        Ok(meta) => meta.is_dir(),
        Err(error) => error.kind() == ErrorKind::NotFound,
    }
}

fn lock(root: &Path) -> Result<File, String> {
    if !valid_root(root) {
        return Err("The profile’s local playlist directory is unavailable.".into());
    }
    fs::create_dir_all(root).map_err(|_| "Couldn’t create the playlist directory.")?;
    let path = root.join(".local-playlists.lock");
    match fs::symlink_metadata(&path) {
        Ok(meta) if !meta.is_file() => return Err("The local playlists lock is invalid.".into()),
        Ok(_) => {}
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(_) => return Err("Couldn’t open the local playlists lock.".into()),
    }
    let mut options = OpenOptions::new();
    options.read(true).write(true).create(true).truncate(false);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let lock = options
        .open(path)
        .map_err(|_| "Couldn’t open the local playlists lock.")?;
    lock.try_lock()
        .map_err(|_| "Another window is saving playlists. Try again in a moment.")?;
    Ok(lock)
}

fn read_index(path: &Path) -> Result<Option<Index>, String> {
    match fs::symlink_metadata(path) {
        Ok(meta) if !meta.is_file() || meta.len() > MAX_BYTES as u64 => {
            return Err("The local playlists file is not supported.".into());
        }
        Ok(_) => {}
        Err(error) if error.kind() == ErrorKind::NotFound => return Ok(None),
        Err(_) => return Err("Couldn’t read local playlists.".into()),
    }
    let file = File::open(path).map_err(|_| "Couldn’t read local playlists.")?;
    let mut bytes = Vec::new();
    file.take((MAX_BYTES + 1) as u64)
        .read_to_end(&mut bytes)
        .map_err(|_| "Couldn’t read local playlists.")?;
    if bytes.len() > MAX_BYTES {
        return Err("The local playlists use too much storage.".into());
    }
    let index: Index =
        serde_json::from_slice(&bytes).map_err(|_| "The local playlists file is invalid.")?;
    let mut ids = HashSet::new();
    if index.version != VERSION
        || index.playlists.len() > MAX_PLAYLISTS
        || index.playlists.iter().any(|playlist| {
            !valid_id(&playlist.id)
                || !ids.insert(playlist.id.as_str())
                || checked_name(&playlist.name).ok() != Some(playlist.name.as_str())
                || playlist.tracks.len() > MAX_SLOTS
                || playlist.tracks.iter().any(|track| !valid_path(track))
        })
    {
        return Err("The local playlists file contains unsupported data.".into());
    }
    Ok(Some(index))
}

fn checked_name(name: &str) -> Result<&str, String> {
    let trimmed = name.trim();
    if trimmed.is_empty()
        || trimmed.chars().count() > MAX_NAME_CHARS
        || name.chars().any(|ch| {
            ch.is_control() || matches!(ch, '\u{2028}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
        })
    {
        return Err(format!(
            "Use a playlist name of 1–{MAX_NAME_CHARS} visible characters."
        ));
    }
    Ok(trimmed)
}

fn valid_path(path: &Path) -> bool {
    path.is_absolute()
        && path
            .to_str()
            .is_some_and(|s| s.len() <= MAX_PATH_BYTES && !s.contains('\0'))
        && path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("mp3") || ext.eq_ignore_ascii_case("flac"))
}

fn valid_id(id: &str) -> bool {
    id.strip_prefix("lp-").is_some_and(|hex| {
        hex.len() == 32
            && hex
                .bytes()
                .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
    })
}

fn new_id(index: &Index) -> Result<String, String> {
    use std::fmt::Write as _;
    for _ in 0..4 {
        let mut bytes = [0; 16];
        openssl::rand::rand_bytes(&mut bytes)
            .map_err(|_| "Couldn’t create a unique local playlist ID.")?;
        let mut id = String::from("lp-");
        for byte in bytes {
            let _ = write!(id, "{byte:02x}");
        }
        if !index.playlists.iter().any(|playlist| playlist.id == id) {
            return Ok(id);
        }
    }
    Err("Couldn’t create a unique local playlist ID.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn audio(root: &Path, name: &str) -> PathBuf {
        let path = root.join(name);
        fs::write(&path, b"fixture audio").unwrap();
        fs::canonicalize(path).unwrap()
    }

    #[test]
    fn slots_survive_restart_and_removal_affects_only_one_occurrence() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("first");
        let a = audio(dir.path(), "a.mp3");
        let b = audio(dir.path(), "b.flac");
        let mut library = LocalLibrary::load_in(&root).unwrap();
        library.add_many([&a, &b]).unwrap();
        let mut lists = LocalPlaylists::load_in(&root, &library).unwrap();
        let id = lists.create("Road trip").unwrap();
        for path in [&a, &b, &a] {
            lists.append(&id, path, &library).unwrap();
        }
        lists.rename(&id, "Night drive").unwrap();

        let mut reopened = LocalPlaylists::load_in(&root, &library).unwrap();
        assert_eq!(reopened.get(&id).unwrap().name, "Night drive");
        assert_eq!(
            reopened.get(&id).unwrap().tracks,
            [a.clone(), b.clone(), a.clone()]
        );
        reopened.remove_slot(&id, 2).unwrap();
        assert_eq!(reopened.get(&id).unwrap().tracks, [a.clone(), b]);
        assert!(reopened.remove_slot(&id, 2).is_err());
        assert_eq!(fs::read(&a).unwrap(), b"fixture audio");
    }

    #[test]
    fn isolated_profile_and_membership_checks() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().join("first");
        let other = dir.path().join("second");
        let a = audio(dir.path(), "a.mp3");
        let b = audio(dir.path(), "b.flac");
        let mut library = LocalLibrary::load_in(&root).unwrap();
        library.add(&a).unwrap();
        let mut lists = LocalPlaylists::load_in(&root, &library).unwrap();
        let id = lists.create("Personal").unwrap();
        lists.append(&id, &a, &library).unwrap();
        lists.append(&id, &a, &library).unwrap();
        assert!(lists.append(&id, &b, &library).is_err());
        let other_library = LocalLibrary::load_in(&other).unwrap();
        assert!(
            LocalPlaylists::load_in(&other, &other_library)
                .unwrap()
                .entries()
                .is_empty()
        );
        library.remove(&a).unwrap();
        assert!(lists.track_slots(&id, &library).is_empty());
        assert!(
            LocalPlaylists::load_in(&root, &library)
                .unwrap()
                .get(&id)
                .unwrap()
                .tracks
                .is_empty()
        );
        assert_eq!(lists.reconcile(&library).unwrap(), 2);
        assert!(lists.get(&id).unwrap().tracks.is_empty());
        assert!(a.is_file());
    }

    #[test]
    fn stale_window_cannot_clobber_another_windows_playlist() {
        let dir = tempfile::tempdir().unwrap();
        let library = LocalLibrary::transient();
        let mut first = LocalPlaylists::load_in(dir.path(), &library).unwrap();
        let mut second = LocalPlaylists::load_in(dir.path(), &library).unwrap();
        let id = first.create("First").unwrap();
        assert!(second.create("Second").is_err());
        assert!(second.entries().is_empty());
        let reopened = LocalPlaylists::load_in(dir.path(), &library).unwrap();
        assert_eq!(reopened.get(&id).unwrap().name, "First");
    }

    #[test]
    fn invalid_index_is_not_replaced() {
        let dir = tempfile::tempdir().unwrap();
        let index = dir.path().join(FILE_NAME);
        fs::write(&index, b"{malformed").unwrap();
        assert!(LocalPlaylists::load_in(dir.path(), &LocalLibrary::transient()).is_err());
        assert_eq!(fs::read(index).unwrap(), b"{malformed");
    }
}
