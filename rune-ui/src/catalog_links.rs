//! Private device-only connections between catalog recording IDs and selected local audio files.
//! This store is deliberately separate from catalog export and does not move or delete media.

use serde::{
    Deserialize, Deserializer, Serialize,
    de::{self, MapAccess, Visitor},
};
use std::{
    collections::BTreeMap,
    fmt,
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Read, Write},
    path::{Path, PathBuf},
    sync::atomic::{AtomicU64, Ordering},
};

const VERSION: u32 = 1;
const MAX_LINKS: usize = 1_024;
const MAX_BYTES: usize = 2 * 1024 * 1024;
const MAX_PATH_BYTES: usize = 4_096;
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

#[derive(Deserialize)]
struct Disk {
    version: u32,
    #[serde(deserialize_with = "read_unique_ids")]
    links: BTreeMap<String, PathBuf>,
}

#[derive(Serialize)]
struct DiskRef<'a> {
    version: u32,
    links: &'a BTreeMap<String, PathBuf>,
}

#[derive(Default)]
pub struct CatalogLinks {
    index: Option<PathBuf>,
    by_id: BTreeMap<String, PathBuf>,
    by_path: BTreeMap<PathBuf, String>,
}

impl CatalogLinks {
    pub fn transient() -> Self {
        Self::default()
    }

    pub fn load() -> Result<Self, String> {
        let dir = dirs::data_local_dir().ok_or("No private app data directory is available.")?;
        Self::load_in(&dir.join("spotify-rs"))
    }

    pub fn load_in(root: &Path) -> Result<Self, String> {
        Self::load_at(root.join("catalog-links.json"))
    }

    /// The selected file on this device, even if it was later moved or disconnected.
    pub fn get(&self, id: &str) -> Option<&Path> {
        self.by_id.get(id).map(PathBuf::as_path)
    }

    /// Look up a selected path. Exact lookups also work for missing files.
    pub fn id_for_path(&self, path: &Path) -> Option<&str> {
        if let Some(id) = self.by_path.get(path) {
            return Some(id);
        }
        if self.by_path.is_empty() {
            return None;
        }
        let canonical = fs::canonicalize(path).ok()?;
        self.by_path.get(&canonical).map(String::as_str)
    }

    /// Attach only after the owner picks a local file. Repeat attach to the same pair is harmless.
    /// A different file or different recording requires explicitly removing the old link first.
    pub fn attach(&mut self, id: &str, path: &Path) -> Result<(), String> {
        if !valid_id(id) {
            return Err("This recording ID is not valid.".into());
        }
        let canonical =
            fs::canonicalize(path).map_err(|_| "Couldn’t find the selected audio file.")?;
        if !valid_path(&canonical)
            || !fs::metadata(&canonical).is_ok_and(|m| m.is_file() && m.len() > 0)
        {
            return Err("Choose a nonempty local MP3 or FLAC file.".into());
        }
        if let Some(existing) = self.by_id.get(id) {
            return if *existing == canonical {
                Ok(())
            } else {
                Err(
                    "This recording already has a file. Remove its link before attaching another."
                        .into(),
                )
            };
        }
        if self.by_path.contains_key(&canonical) {
            return Err("That file is already linked to a different recording.".into());
        }
        if self.by_id.len() >= MAX_LINKS {
            return Err(format!(
                "This device can remember up to {MAX_LINKS} recording links."
            ));
        }

        let mut next = self.by_id.clone();
        next.insert(id.to_owned(), canonical.clone());
        self.commit(&next)?;
        self.by_id = next;
        self.by_path.insert(canonical, id.to_owned());
        Ok(())
    }

    /// Remove the link from this device without changing the selected music file.
    pub fn remove(&mut self, id: &str) -> Result<bool, String> {
        let Some(path) = self.by_id.get(id) else {
            return Ok(false);
        };
        let mut next = self.by_id.clone();
        next.remove(id);
        self.commit(&next)?;
        self.by_path.remove(path);
        self.by_id = next;
        Ok(true)
    }

    fn load_at(path: PathBuf) -> Result<Self, String> {
        let metadata = match fs::symlink_metadata(&path) {
            Ok(metadata) => metadata,
            Err(e) if e.kind() == ErrorKind::NotFound => {
                return Ok(Self {
                    index: Some(path),
                    ..Self::default()
                });
            }
            Err(_) => return Err("Couldn’t read this device’s recording links.".into()),
        };
        if !metadata.is_file() || metadata.len() > MAX_BYTES as u64 {
            return Err("The private recording link index is invalid or too large.".into());
        }

        let file = File::open(&path).map_err(|_| "Couldn’t open this device’s recording links.")?;
        let mut bytes = Vec::new();
        file.take((MAX_BYTES + 1) as u64)
            .read_to_end(&mut bytes)
            .map_err(|_| "Couldn’t read this device’s recording links.")?;
        if bytes.len() > MAX_BYTES {
            return Err("The private recording link index is too large.".into());
        }
        let disk: Disk = serde_json::from_slice(&bytes)
            .map_err(|_| "The private recording link index isn’t valid JSON.")?;
        if disk.version != VERSION || disk.links.len() > MAX_LINKS {
            return Err("This private recording link index isn’t supported.".into());
        }

        let mut by_path = BTreeMap::new();
        for (id, local_file) in &disk.links {
            if !valid_id(id)
                || !valid_path(local_file)
                || by_path.insert(local_file.clone(), id.clone()).is_some()
            {
                return Err(
                    "The private recording link index contains conflicting or invalid links."
                        .into(),
                );
            }
        }
        Ok(Self {
            index: Some(path),
            by_id: disk.links,
            by_path,
        })
    }

    fn commit(&self, next: &BTreeMap<String, PathBuf>) -> Result<(), String> {
        if let Some(path) = &self.index {
            save(path, next)?;
        }
        Ok(())
    }
}

fn valid_id(id: &str) -> bool {
    (1..=96).contains(&id.len())
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !id.starts_with('-')
        && !id.ends_with('-')
        && !id.contains("--")
}

fn read_unique_ids<'de, D>(deserializer: D) -> Result<BTreeMap<String, PathBuf>, D::Error>
where
    D: Deserializer<'de>,
{
    struct LinkMap;

    impl<'de> Visitor<'de> for LinkMap {
        type Value = BTreeMap<String, PathBuf>;

        fn expecting(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
            f.write_str("bounded links with distinct recording IDs")
        }

        fn visit_map<A: MapAccess<'de>>(self, mut values: A) -> Result<Self::Value, A::Error> {
            let mut links = BTreeMap::new();
            while let Some((id, path)) = values.next_entry()? {
                if links.len() >= MAX_LINKS || links.insert(id, path).is_some() {
                    return Err(de::Error::custom("duplicate ID or too many links"));
                }
            }
            Ok(links)
        }
    }

    deserializer.deserialize_map(LinkMap)
}

fn valid_path(path: &Path) -> bool {
    path.is_absolute()
        && path
            .to_str()
            .is_some_and(|s| s.len() <= MAX_PATH_BYTES && !s.contains('\0'))
        && path
            .extension()
            .and_then(|s| s.to_str())
            .is_some_and(|s| s.eq_ignore_ascii_case("mp3") || s.eq_ignore_ascii_case("flac"))
}

fn save(path: &Path, links: &BTreeMap<String, PathBuf>) -> Result<(), String> {
    let raw = serde_json::to_vec(&DiskRef {
        version: VERSION,
        links,
    })
    .map_err(|_| "Couldn’t encode this device’s recording links.")?;
    if raw.len() > MAX_BYTES {
        return Err("The private recording link index is too large.".into());
    }
    let parent = path
        .parent()
        .ok_or("The recording link index has no local data directory.")?;
    fs::create_dir_all(parent)
        .map_err(|_| "Couldn’t create this device’s recording link directory.")?;

    // Same-directory atomic replace. Never open an existing temp file or touch media files.
    for _ in 0..20 {
        let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
        let tmp = parent.join(format!(".catalog-links-{}-{seq}.tmp", std::process::id()));
        let mut opts = OpenOptions::new();
        opts.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opts.mode(0o600);
        }
        let mut file = match opts.open(&tmp) {
            Ok(file) => file,
            Err(e) if e.kind() == ErrorKind::AlreadyExists => continue,
            Err(_) => return Err("Couldn’t open a private recording link file for writing.".into()),
        };
        let flush = file.write_all(&raw).and_then(|()| file.sync_all());
        drop(file);
        if flush.and_then(|()| fs::rename(&tmp, path)).is_ok() {
            return Ok(());
        }
        let _ = fs::remove_file(&tmp);
        return Err("Couldn’t save this device’s recording links.".into());
    }
    Err("Couldn’t create a temporary recording link file.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Temp(PathBuf);

    impl Temp {
        fn new() -> Self {
            let seq = TEMP_COUNTER.fetch_add(1, Ordering::Relaxed);
            let path = std::env::temp_dir()
                .join(format!("rune-catalog-link-{}-{seq}", std::process::id()));
            fs::create_dir(&path).unwrap();
            Self(path)
        }

        fn file(&self, name: &str) -> PathBuf {
            let file = self.0.join(name);
            fs::write(&file, b"fixture").unwrap();
            file
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn persists_bidirectional_links_and_unlinks_without_deleting_media() {
        let temp = Temp::new();
        let index = temp.0.join("private").join("catalog-links.json");
        let audio = temp.file("Recording.FLAC");
        let canonical = fs::canonicalize(&audio).unwrap();
        let mut links = CatalogLinks::load_at(index.clone()).unwrap();
        links.attach("recording-1", &audio).unwrap();
        links.attach("recording-1", &audio).unwrap();
        assert_eq!(links.get("recording-1"), Some(canonical.as_path()));
        assert_eq!(links.id_for_path(&audio), Some("recording-1"));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(
                fs::metadata(&index).unwrap().permissions().mode() & 0o777,
                0o600
            );
        }

        let mut links = CatalogLinks::load_at(index.clone()).unwrap();
        assert_eq!(links.id_for_path(&canonical), Some("recording-1"));
        assert!(links.remove("recording-1").unwrap());
        assert!(!links.remove("recording-1").unwrap());
        assert!(
            CatalogLinks::load_at(index)
                .unwrap()
                .get("recording-1")
                .is_none()
        );
        assert_eq!(fs::read(audio).unwrap(), b"fixture");
    }

    #[test]
    fn conflicts_do_not_replace_existing_links() {
        let temp = Temp::new();
        let first = temp.file("one.mp3");
        let second = temp.file("two.mp3");
        let mut links = CatalogLinks::transient();
        links.attach("recording-a", &first).unwrap();
        assert!(links.attach("recording-a", &second).is_err());
        assert!(links.attach("recording-b", &first).is_err());
        assert_eq!(links.id_for_path(&first), Some("recording-a"));
        assert!(links.get("recording-b").is_none());
        assert!(links.remove("recording-a").unwrap());
        links.attach("recording-b", &first).unwrap();
        assert_eq!(links.id_for_path(&first), Some("recording-b"));
    }

    #[test]
    fn reject_bad_slugs_and_paths() {
        let temp = Temp::new();
        let good = temp.file("one.mp3");
        let bad = temp.file("bad.mov");
        let dir = temp.0.join("directory.flac");
        fs::create_dir(&dir).unwrap();
        let empty = temp.0.join("empty.flac");
        File::create(&empty).unwrap();

        let mut links = CatalogLinks::transient();
        for id in [
            "",
            "../outside",
            "A",
            "a--b",
            "-starts",
            "ends-",
            "slash/label",
            "not ascii ☂",
            &"a".repeat(97),
        ] {
            assert!(links.attach(id, &good).is_err());
        }
        for path in [&bad, &dir, &empty, &temp.0.join("missing.flac")] {
            assert!(links.attach("recording", path).is_err());
        }
        assert!(links.get("recording").is_none());
    }

    #[test]
    fn bad_indexes_and_failed_writes_do_not_change_existing_data() {
        let temp = Temp::new();
        let input = temp.0.join("index.json");
        fs::write(&input, b"{not-json").unwrap();
        assert!(CatalogLinks::load_at(input.clone()).is_err());
        assert_eq!(fs::read(&input).unwrap(), b"{not-json");
        File::create(&input)
            .unwrap()
            .set_len(MAX_BYTES as u64 + 1)
            .unwrap();
        assert!(CatalogLinks::load_at(input).is_err());

        let nonexistent = temp.0.join("parent");
        let mut links = CatalogLinks::load_at(nonexistent.join("links.json")).unwrap();
        fs::write(nonexistent, b"I am not a folder").unwrap();
        assert!(links.attach("recording", &temp.file("one.mp3")).is_err());
        assert!(links.get("recording").is_none());
    }

    #[test]
    fn moved_file_can_still_be_unlinked_by_recording_id() {
        let temp = Temp::new();
        let index = temp.0.join("catalog-links.json");
        let file = temp.file("old.mp3");
        let canonical = fs::canonicalize(&file).unwrap();
        let mut links = CatalogLinks::load_at(index.clone()).unwrap();
        links.attach("recording", &file).unwrap();
        let moved = temp.0.join("new.mp3");
        fs::rename(file, &moved).unwrap();
        let mut links = CatalogLinks::load_at(index).unwrap();
        assert_eq!(links.id_for_path(&canonical), Some("recording"));
        assert!(links.remove("recording").unwrap());
        assert_eq!(fs::read(moved).unwrap(), b"fixture");
    }

    #[test]
    fn refuses_hand_edited_conflicting_indexes() {
        let temp = Temp::new();
        let index = temp.0.join("catalog-links.json");
        let path = fs::canonicalize(temp.file("a.flac")).unwrap();
        let path = serde_json::to_string(&path).unwrap();
        fs::write(
            &index,
            format!(r#"{{"version":1,"links":{{"rec":{path},"rec":{path}}}}}"#),
        )
        .unwrap();
        assert!(CatalogLinks::load_at(index.clone()).is_err());
        fs::write(
            &index,
            format!(r#"{{"version":1,"links":{{"one":{path},"two":{path}}}}}"#),
        )
        .unwrap();
        assert!(CatalogLinks::load_at(index).is_err());
    }
}
