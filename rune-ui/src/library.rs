//! A bounded on-disk index of user-selected local audio files, not a file store.
//! Import remembers the existing canonical path; removing an entry never touches the audio.

use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicUsize, Ordering},
};

const VERSION: u32 = 1;
const MAX_ENTRIES: usize = 1024;
const MAX_INDEX_BYTES: usize = 2 * 1024 * 1024;
const MAX_PATH_BYTES: usize = 4096;
static TEMP_COUNTER: AtomicUsize = AtomicUsize::new(0);

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LibraryEntry {
    pub path: PathBuf,
    pub bytes: u64,
}

impl LibraryEntry {
    pub fn name(&self) -> String {
        self.path
            .file_name()
            .unwrap_or(self.path.as_os_str())
            .to_string_lossy()
            .into_owned()
    }

    pub fn format(&self) -> &'static str {
        format_for(&self.path).unwrap_or("Audio")
    }
}

#[derive(Serialize, Deserialize)]
struct Index {
    version: u32,
    entries: Vec<LibraryEntry>,
}

pub struct LocalLibrary {
    index: Option<PathBuf>,
    entries: Vec<LibraryEntry>,
}

impl LocalLibrary {
    pub fn load() -> Result<Self, String> {
        let directory =
            dirs::data_local_dir().ok_or("No local app data directory is available.")?;
        Self::load_in(&directory.join("spotify-rs"))
    }

    pub fn load_in(root: &Path) -> Result<Self, String> {
        Self::load_at(root.join("local-library.json"))
    }

    pub fn transient() -> Self {
        Self {
            index: None,
            entries: Vec::new(),
        }
    }

    pub fn entries(&self) -> &[LibraryEntry] {
        &self.entries
    }

    /// Return true for a new entry or a refreshed file size.
    pub fn add(&mut self, path: impl AsRef<Path>) -> Result<bool, String> {
        self.add_many([path]).map(|count| count != 0)
    }

    /// Import several files in one write. An invalid path leaves the whole index unchanged.
    pub fn add_many<I, P>(&mut self, paths: I) -> Result<usize, String>
    where
        I: IntoIterator<Item = P>,
        P: AsRef<Path>,
    {
        let mut next = self.entries.clone();
        let mut changed = 0;
        for (i, path) in paths.into_iter().enumerate() {
            if i >= MAX_ENTRIES {
                return Err(format!("Import up to {MAX_ENTRIES} files at a time."));
            }
            let path = path.as_ref();
            let wanted = format_for(path).ok_or("Choose an MP3 or FLAC file.")?;
            let normalized = fs::canonicalize(path)
                .map_err(|err| format!("Couldn’t find the selected file: {err}"))?;
            if !valid_path(&normalized) || format_for(&normalized) != Some(wanted) {
                return Err("The selected path does not resolve to a supported audio file.".into());
            }
            let meta = fs::metadata(&normalized)
                .map_err(|err| format!("Couldn’t read the selected file: {err}"))?;
            if !meta.is_file() || meta.len() == 0 {
                return Err("Choose a nonempty regular MP3 or FLAC file.".into());
            }
            if let Some(old) = next.iter_mut().find(|entry| entry.path == normalized) {
                if old.bytes != meta.len() {
                    old.bytes = meta.len();
                    changed += 1;
                }
                continue;
            }
            if next.len() >= MAX_ENTRIES {
                return Err(format!("This library can hold up to {MAX_ENTRIES} files."));
            }
            next.insert(
                0,
                LibraryEntry {
                    path: normalized,
                    bytes: meta.len(),
                },
            );
            changed += 1;
        }
        if changed > 0 {
            self.commit(next)?;
        }
        Ok(changed)
    }

    /// Remove only the library bookmark, including one for a missing/moved file.
    pub fn remove(&mut self, path: impl AsRef<Path>) -> Result<bool, String> {
        let path = path.as_ref();
        let exact = self.entries.iter().position(|entry| entry.path == path);
        let index = exact.or_else(|| {
            let canonical = fs::canonicalize(path).ok()?;
            self.entries
                .iter()
                .position(|entry| entry.path == canonical)
        });
        let Some(index) = index else { return Ok(false) };
        let mut next = self.entries.clone();
        next.remove(index);
        self.commit(next)?;
        Ok(true)
    }

    fn load_at(path: PathBuf) -> Result<Self, String> {
        match fs::symlink_metadata(&path) {
            Ok(meta) if !meta.is_file() => {
                return Err("The local library index is not a regular file.".into());
            }
            Ok(meta) if meta.len() > MAX_INDEX_BYTES as u64 => {
                return Err("The local library index is too large.".into());
            }
            Ok(_) => {}
            Err(e) if e.kind() == ErrorKind::NotFound => {
                return Ok(Self {
                    index: Some(path),
                    entries: vec![],
                });
            }
            Err(e) => return Err(format!("Couldn’t read the local library: {e}")),
        }
        let file =
            File::open(&path).map_err(|e| format!("Couldn’t read the local library: {e}"))?;
        let mut bytes = Vec::new();
        file.take((MAX_INDEX_BYTES + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|e| format!("Couldn’t read the local library: {e}"))?;
        if bytes.len() > MAX_INDEX_BYTES {
            return Err("The local library index is too large.".into());
        }
        let index: Index = serde_json::from_slice(&bytes)
            .map_err(|e| format!("The local library index is invalid: {e}"))?;
        let mut seen = HashSet::with_capacity(index.entries.len().min(MAX_ENTRIES));
        if index.version != VERSION
            || index.entries.len() > MAX_ENTRIES
            || index
                .entries
                .iter()
                .any(|entry| !valid_path(&entry.path) || !seen.insert(entry.path.as_path()))
        {
            return Err("The local library index contains unsupported data.".into());
        }
        Ok(Self {
            index: Some(path),
            entries: index.entries,
        })
    }

    fn commit(&mut self, entries: Vec<LibraryEntry>) -> Result<(), String> {
        if let Some(path) = &self.index {
            save_index(path, &entries)?;
        }
        self.entries = entries;
        Ok(())
    }
}

fn format_for(path: &Path) -> Option<&'static str> {
    let ext = path.extension()?.to_str()?;
    if ext.eq_ignore_ascii_case("mp3") {
        Some("MP3")
    } else if ext.eq_ignore_ascii_case("flac") {
        Some("FLAC")
    } else {
        None
    }
}

fn valid_path(path: &Path) -> bool {
    path.is_absolute()
        && format_for(path).is_some()
        && path
            .to_str()
            .is_some_and(|s| s.len() <= MAX_PATH_BYTES && !s.contains('\0'))
}

fn save_index(path: &Path, entries: &[LibraryEntry]) -> Result<(), String> {
    #[derive(Serialize)]
    struct IndexRef<'a> {
        version: u32,
        entries: &'a [LibraryEntry],
    }
    let encoded = serde_json::to_vec(&IndexRef {
        version: VERSION,
        entries,
    })
    .map_err(|e| format!("Couldn’t encode the local library: {e}"))?;
    if encoded.len() > MAX_INDEX_BYTES {
        return Err("The local library index is too large.".into());
    }
    let parent = path
        .parent()
        .ok_or("The local library index has no data directory.")?;
    fs::create_dir_all(parent)
        .map_err(|e| format!("Couldn’t make the local library directory: {e}"))?;
    for _ in 0..20 {
        let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let temp = parent.join(format!(
            ".local-library-{}-{counter}.tmp",
            std::process::id()
        ));
        let mut options = OpenOptions::new();
        options.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = match options.open(&temp) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(format!("Couldn’t write the local library: {e}")),
        };
        let written = file.write_all(&encoded).and_then(|()| file.sync_all());
        drop(file);
        match written.and_then(|()| fs::rename(&temp, path)) {
            Ok(()) => return Ok(()),
            Err(e) => {
                let _ = fs::remove_file(&temp);
                return Err(format!("Couldn’t save the local library: {e}"));
            }
        }
    }
    Err("Couldn’t create a temporary local library index.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct TestDir(PathBuf);

    impl TestDir {
        fn new() -> Self {
            let counter = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir().join(format!(
                "spotify-rune-library-test-{}-{counter}",
                std::process::id()
            ));
            fs::create_dir(&path).unwrap();
            Self(path)
        }
    }

    impl Drop for TestDir {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn indexes_without_copying_and_removes_without_deleting() {
        let dir = TestDir::new();
        let audio = dir.0.join("My reference.FLAC");
        let index = dir.0.join("config").join("bookmarks.json");
        let content = b"fixture bytes";
        fs::write(&audio, content).unwrap();
        let mut library = LocalLibrary::load_at(index.clone()).unwrap();
        assert!(library.add(&audio).unwrap());
        assert!(!library.add(&audio).unwrap());
        let mut reopened = LocalLibrary::load_at(index.clone()).unwrap();
        assert_eq!(reopened.entries(), library.entries());
        assert_eq!(reopened.entries()[0].name(), "My reference.FLAC");
        assert_eq!(reopened.entries()[0].format(), "FLAC");
        assert_eq!(reopened.entries()[0].bytes, content.len() as u64);
        assert!(reopened.remove(&audio).unwrap());
        assert!(!reopened.remove(&audio).unwrap());
        assert_eq!(fs::read(&audio).unwrap(), content);
        assert!(LocalLibrary::load_at(index).unwrap().entries().is_empty());
    }

    #[test]
    fn missing_file_entry_is_still_removable() {
        let dir = TestDir::new();
        let audio = dir.0.join("moving.mp3");
        let index = dir.0.join("library.json");
        fs::write(&audio, b"fixture").unwrap();
        let mut library = LocalLibrary::load_at(index.clone()).unwrap();
        library.add(&audio).unwrap();
        fs::rename(&audio, dir.0.join("elsewhere.mp3")).unwrap();
        let mut reopened = LocalLibrary::load_at(index).unwrap();
        let remembered_path = reopened.entries()[0].path.clone();
        assert!(reopened.remove(&remembered_path).unwrap());
        assert_eq!(fs::read(dir.0.join("elsewhere.mp3")).unwrap(), b"fixture");
    }

    #[test]
    fn invalid_import_does_not_commit_half_a_batch() {
        let dir = TestDir::new();
        let ok = dir.0.join("data.mp3");
        let bad = dir.0.join("data.exe");
        fs::write(&ok, b"fixture").unwrap();
        fs::write(&bad, b"fixture").unwrap();
        let mut library = LocalLibrary::transient();
        assert!(library.add_many([&ok, &bad]).is_err());
        assert!(library.entries().is_empty());
        assert!(library.add(ok).unwrap());
    }

    #[test]
    fn refuses_malformed_or_oversized_index() {
        let dir = TestDir::new();
        let path = dir.0.join("library.json");
        fs::write(&path, b"{bad").unwrap();
        assert!(LocalLibrary::load_at(path.clone()).is_err());
        assert_eq!(fs::read(&path).unwrap(), b"{bad");
        File::create(&path)
            .unwrap()
            .set_len(MAX_INDEX_BYTES as u64 + 1)
            .unwrap();
        assert!(LocalLibrary::load_at(path).is_err());
    }
}
