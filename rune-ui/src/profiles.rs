//! Device-local profile names and selection. A profile separates app state, not OS permissions.

use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
};

pub const DEFAULT_ID: &str = "default";
const VERSION: u32 = 1;
const MAX_PROFILES: usize = 16;
const MAX_BYTES: u64 = 16 * 1024;
const MAX_NAME: usize = 40;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub id: String,
    pub name: String,
    #[serde(skip)]
    base: Option<PathBuf>,
}

impl Profile {
    /// The default profile preserves existing data. Names never become path components.
    pub fn root(&self) -> Option<PathBuf> {
        let base = self.base.as_ref()?;
        if !valid_id(&self.id) || !real_directory_or_absent(base) {
            return None;
        }
        if self.id == DEFAULT_ID {
            return Some(base.clone());
        }
        let group = base.join("profiles");
        let root = group.join(&self.id);
        if !real_directory_or_absent(&group) || !real_directory_or_absent(&root) {
            return None;
        }
        Some(root)
    }
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Index {
    version: u32,
    active: String,
    profiles: Vec<Profile>,
}

impl Index {
    fn new(base: Option<&Path>) -> Self {
        Self {
            version: VERSION,
            active: DEFAULT_ID.into(),
            profiles: vec![Profile {
                id: DEFAULT_ID.into(),
                name: "Default".into(),
                base: base.map(Path::to_owned),
            }],
        }
    }

    fn validate(&mut self, base: &Path) -> Result<(), String> {
        if self.version != VERSION || self.profiles.is_empty() || self.profiles.len() > MAX_PROFILES
        {
            return Err("The local profiles index is not supported.".into());
        }
        let mut seen_ids = HashSet::new();
        let mut seen_names = HashSet::new();
        for profile in &mut self.profiles {
            if !valid_id(&profile.id)
                || checked_name(&profile.name).ok() != Some(profile.name.as_str())
                || !seen_ids.insert(profile.id.as_str())
                || !seen_names.insert(normalized_name(&profile.name))
            {
                return Err(
                    "The local profiles index contains invalid or duplicate entries.".into(),
                );
            }
            profile.base = Some(base.to_owned());
        }
        if !seen_ids.contains(DEFAULT_ID) || !seen_ids.contains(self.active.as_str()) {
            return Err("The local profiles index has no valid active or default profile.".into());
        }
        Ok(())
    }
}

pub struct Profiles {
    base: Option<PathBuf>,
    index: Index,
}

impl Default for Profiles {
    fn default() -> Self {
        Self::transient()
    }
}

impl Profiles {
    pub fn transient() -> Self {
        Self {
            base: None,
            index: Index::new(None),
        }
    }

    pub fn load() -> Result<Self, String> {
        #[cfg(target_os = "android")]
        let data = rune::android::files_dir();
        #[cfg(not(target_os = "android"))]
        let data = dirs::data_local_dir();
        let base = data
            .ok_or("No local profile data directory is available.")?
            .join("spotify-rs");
        Self::load_in(&base)
    }

    fn load_in(base: &Path) -> Result<Self, String> {
        if !base.is_absolute() || !real_directory_or_absent(base) {
            return Err("The local profile directory is not available.".into());
        }
        Ok(Self {
            base: Some(base.to_owned()),
            index: load_index(base)?,
        })
    }

    pub fn entries(&self) -> &[Profile] {
        &self.index.profiles
    }

    pub fn active(&self) -> &Profile {
        self.entries()
            .iter()
            .find(|profile| profile.id == self.index.active)
            .expect("validated active profile")
    }

    /// Add a new profile without switching this window to it.
    pub fn create(&mut self, name: &str) -> Result<String, String> {
        let name = checked_name(name)?.to_owned();
        self.change(false, move |index, base| {
            if index.profiles.len() >= MAX_PROFILES {
                return Err(format!(
                    "Stillwave supports up to {MAX_PROFILES} local profiles."
                ));
            }
            if name_exists(index, &name, None) {
                return Err("There is already a profile with that name.".into());
            }
            let id = new_id(index)?;
            index.profiles.push(Profile {
                id: id.clone(),
                name,
                base: base.map(Path::to_owned),
            });
            Ok(id)
        })
    }

    pub fn select(&mut self, id: &str) -> Result<(), String> {
        if !valid_id(id) {
            return Err("Choose a valid local profile.".into());
        }
        let id = id.to_owned();
        self.change(true, move |index, base| {
            let target = index
                .profiles
                .iter()
                .find(|profile| profile.id == id)
                .ok_or("That local profile was not found.")?;
            if base.is_some() && target.root().is_none() {
                return Err("That local profile’s data directory is not available.".into());
            }
            index.active = id;
            Ok(())
        })
    }

    pub fn rename_active(&mut self, name: &str) -> Result<(), String> {
        let name = checked_name(name)?.to_owned();
        let active_id = self.active().id.clone();
        self.change(false, move |index, _| {
            if name_exists(index, &name, Some(&active_id)) {
                return Err("There is already a profile with that name.".into());
            }
            let active = index
                .profiles
                .iter_mut()
                .find(|profile| profile.id == active_id)
                .ok_or("The active local profile was not found.")?;
            active.name = name;
            Ok(())
        })
    }

    /// Merge changes while holding a file lock, so simultaneous windows do not lose updates.
    fn change<T>(
        &mut self,
        select: bool,
        apply: impl FnOnce(&mut Index, Option<&Path>) -> Result<T, String>,
    ) -> Result<T, String> {
        let Some(base) = self.base.as_ref() else {
            return apply(&mut self.index, None);
        };
        let previous = self.active().id.clone();
        let _guard = index_lock(base)?;
        let mut next = load_index(base)?;
        if !select && !next.profiles.iter().any(|p| p.id == previous) {
            return Err("The active local profile changed outside this window.".into());
        }
        let result = apply(&mut next, Some(base))?;
        save_index(base, &next)?;
        // Creating or renaming never changes this window's in-memory profile.
        if !select {
            next.active = previous;
        }
        self.index = next;
        Ok(result)
    }
}

/// The default profile or an app-generated 128-bit lowercase hexadecimal ID.
pub fn valid_id(id: &str) -> bool {
    id == DEFAULT_ID
        || id.strip_prefix("p-").is_some_and(|hex| {
            hex.len() == 32
                && hex
                    .bytes()
                    .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        })
}

fn checked_name(name: &str) -> Result<&str, String> {
    let name = name.trim();
    if name.is_empty()
        || name.chars().count() > MAX_NAME
        || name.chars().any(|c| {
            c.is_control() || matches!(c, '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}')
        })
    {
        return Err(format!(
            "Use a profile name of 1–{MAX_NAME} visible characters."
        ));
    }
    Ok(name)
}

fn normalized_name(name: &str) -> String {
    name.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn name_exists(index: &Index, name: &str, except: Option<&str>) -> bool {
    let name = normalized_name(name);
    index.profiles.iter().any(|profile| {
        except != Some(profile.id.as_str()) && normalized_name(&profile.name) == name
    })
}

fn new_id(index: &Index) -> Result<String, String> {
    use std::fmt::Write as _;
    for _ in 0..4 {
        let mut random = [0u8; 16];
        openssl::rand::rand_bytes(&mut random)
            .map_err(|_| "Couldn’t create a unique profile ID.")?;
        let mut id = String::from("p-");
        for byte in random {
            let _ = write!(id, "{byte:02x}");
        }
        if !index.profiles.iter().any(|profile| profile.id == id) {
            return Ok(id);
        }
    }
    Err("Couldn’t create a unique profile ID.".into())
}

fn real_directory_or_absent(path: &Path) -> bool {
    match fs::symlink_metadata(path) {
        Ok(meta) => meta.is_dir(),
        Err(error) => error.kind() == ErrorKind::NotFound,
    }
}

fn load_index(base: &Path) -> Result<Index, String> {
    let path = base.join("profiles.json");
    match fs::symlink_metadata(&path) {
        Ok(meta) if !meta.is_file() || meta.len() > MAX_BYTES => {
            return Err("The local profiles file is not a supported index.".into());
        }
        Ok(_) => {}
        Err(err) if err.kind() == ErrorKind::NotFound => return Ok(Index::new(Some(base))),
        Err(_) => return Err("Couldn’t read the local profiles list.".into()),
    }
    let file = File::open(path).map_err(|_| "Couldn’t read the local profiles list.")?;
    let mut bytes = Vec::new();
    file.take(MAX_BYTES + 1)
        .read_to_end(&mut bytes)
        .map_err(|_| "Couldn’t read the local profiles list.")?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("The local profiles file is too large.".into());
    }
    let mut index: Index =
        serde_json::from_slice(&bytes).map_err(|_| "The local profiles file is invalid.")?;
    index.validate(base)?;
    Ok(index)
}

fn index_lock(base: &Path) -> Result<File, String> {
    if !real_directory_or_absent(base) {
        return Err("The local profile directory is not available.".into());
    }
    fs::create_dir_all(base).map_err(|_| "Couldn’t make a local profile directory.")?;
    let path = base.join(".profiles.lock");
    match fs::symlink_metadata(&path) {
        Ok(meta) if !meta.is_file() => return Err("The local profile lock is not a file.".into()),
        Ok(_) => {}
        Err(error) if error.kind() == ErrorKind::NotFound => {}
        Err(_) => return Err("Couldn’t open the local profile lock.".into()),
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
        .map_err(|_| "Couldn’t open the local profile lock.")?;
    lock.try_lock()
        .map_err(|_| "Another window is updating local profiles. Try again.")?;
    Ok(lock)
}

fn save_index(base: &Path, index: &Index) -> Result<(), String> {
    let bytes = serde_json::to_vec(index).map_err(|_| "Couldn’t encode the profiles list.")?;
    if bytes.len() as u64 > MAX_BYTES {
        return Err("The local profiles file is too large.".into());
    }
    let mut file = tempfile::NamedTempFile::new_in(base)
        .map_err(|_| "Couldn’t write the local profiles list.")?;
    file.write_all(&bytes)
        .and_then(|()| file.as_file().sync_all())
        .map_err(|_| "Couldn’t write the local profiles list.")?;
    file.persist(base.join("profiles.json"))
        .map_err(|_| "Couldn’t save the local profiles list.")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{discovery::Discovery, library::LocalLibrary, listening::Observation};
    use std::time::{Duration, Instant};

    #[test]
    fn selection_and_names_persist_without_moving_profile_data() {
        let root = tempfile::tempdir().unwrap();
        let mut profiles = Profiles::load_in(root.path()).unwrap();
        let id = profiles.create(" Second listener ").unwrap();
        assert_eq!(profiles.active().root().unwrap(), root.path());
        assert_eq!(profiles.active().id, DEFAULT_ID);
        assert!(valid_id(&id));
        assert!(profiles.create("SECOND   listener").is_err());
        assert!(profiles.select("../../private").is_err());
        profiles.select(&id).unwrap();
        profiles.rename_active("At night").unwrap();
        let saved = Profiles::load_in(root.path()).unwrap();
        assert_eq!(saved.active().id, id);
        assert_eq!(saved.active().name, "At night");
        assert_eq!(
            saved.active().root().unwrap(),
            root.path().join("profiles").join(&id)
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let metadata = fs::metadata(root.path().join("profiles.json")).unwrap();
            assert_eq!(metadata.permissions().mode() & 0o077, 0);
        }
    }

    #[test]
    fn second_window_does_not_overwrite_record_or_change_current_scope() {
        let root = tempfile::tempdir().unwrap();
        let mut first = Profiles::load_in(root.path()).unwrap();
        let mut second = Profiles::load_in(root.path()).unwrap();
        let id = second.create("Second").unwrap();
        second.select(&id).unwrap();
        first.rename_active("First").unwrap();
        let third = Profiles::load_in(root.path()).unwrap();
        assert_eq!(first.active().name, "First");
        assert_eq!(third.active().id, id);
        assert_eq!(third.entries().len(), 2);
    }

    #[cfg(unix)]
    #[test]
    fn profile_selection_refuses_symlink_redirection() {
        use std::os::unix::fs::symlink;
        let root = tempfile::tempdir().unwrap();
        let redirect = tempfile::tempdir().unwrap();
        let mut profiles = Profiles::load_in(root.path()).unwrap();
        let id = profiles.create("Second").unwrap();
        let group = root.path().join("profiles");
        fs::create_dir(&group).unwrap();
        symlink(redirect.path(), group.join(&id)).unwrap();
        assert!(profiles.entries()[1].root().is_none());
        assert!(profiles.select(&id).is_err());
        assert_eq!(profiles.active().id, DEFAULT_ID);
        assert_eq!(
            Profiles::load_in(root.path()).unwrap().active().id,
            DEFAULT_ID
        );
    }

    #[test]
    fn two_profile_roots_isolate_library_preferences_links_and_history() {
        let directory = tempfile::tempdir().unwrap();
        let mut profiles = Profiles::load_in(directory.path()).unwrap();
        let default = profiles.active().root().unwrap();
        let second = profiles.create("Second").unwrap();
        profiles.select(&second).unwrap();
        let alternate = profiles.active().root().unwrap();
        let track = directory.path().join("fixture.flac");
        fs::write(&track, b"fixture").unwrap();
        LocalLibrary::load_in(&default)
            .unwrap()
            .add(&track)
            .unwrap();
        assert!(
            LocalLibrary::load_in(&alternate)
                .unwrap()
                .entries()
                .is_empty()
        );

        let mut discovery = Discovery::default();
        discovery.load_private_in(&default);
        discovery.toggle_tracking();
        assert!(discovery.tracking);
        discovery.links.attach("example-track", &track).unwrap();
        let start = Instant::now();
        for t in 0..=35 {
            discovery.listens.observe(
                Observation {
                    key: "example-track",
                    title: "Test",
                    artist: "Artist",
                    playing: true,
                    position_ms: t * 1000,
                    duration_ms: 150_000,
                },
                start + Duration::from_secs(u64::from(t)),
            );
        }
        assert_eq!(discovery.listens.most_played().len(), 1);

        discovery.load_private_in(&alternate);
        assert!(discovery.links.get("example-track").is_none());
        assert!(discovery.listens.most_played().is_empty());
        assert!(!discovery.tracking);

        let mut restored = Discovery::default();
        restored.load_private_in(&default);
        assert!(restored.tracking);
        assert!(restored.links.get("example-track").is_some());
        assert_eq!(restored.listens.most_played().len(), 1);
    }
}
