//! Portable metadata-only playlists. A manifest names catalog records, not playback locations.

use serde::{Deserialize, Serialize};
use std::{
    collections::HashSet,
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Read, Write},
    path::Path,
};

const VERSION: u32 = 1;
const MAX_PAYLOAD: usize = 256 * 1024;
const MAX_ENTRIES: usize = 250;
const MAX_LABEL: usize = 120;
const MAX_HINT: usize = 160;
const MAX_ID: usize = 96;
const DEFAULT_TITLE: &str = "Shared playlist";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct PlaylistEntry {
    pub id: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub artist: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mbid: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub isrc: Option<String>,
}

// Keep serde on the wire type so external callers cannot construct an unchecked manifest.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Wire {
    version: u32,
    #[serde(default = "default_title")]
    title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    group: Option<String>,
    entries: Vec<PlaylistEntry>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct PlaylistManifest(Wire);

impl Default for PlaylistManifest {
    fn default() -> Self {
        Self(Wire {
            version: VERSION,
            title: default_title(),
            group: None,
            entries: Vec::new(),
        })
    }
}

impl PlaylistManifest {
    pub fn new(title: &str, group: Option<&str>) -> Result<Self, String> {
        let mut result = Self::default();
        result.set_labels(title, group)?;
        Ok(result)
    }

    pub fn title(&self) -> &str {
        &self.0.title
    }

    pub fn group(&self) -> Option<&str> {
        self.0.group.as_deref()
    }

    pub fn entries(&self) -> &[PlaylistEntry] {
        &self.0.entries
    }

    /// Change optional display labels without changing either label if validation fails.
    pub fn set_labels(&mut self, title: &str, group: Option<&str>) -> Result<(), String> {
        let title =
            normalize(Some(title), MAX_LABEL, "playlist title")?.unwrap_or_else(default_title);
        let group = normalize(group, MAX_LABEL, "group label")?;
        self.0.title = title;
        self.0.group = group;
        Ok(())
    }

    /// Append a unique catalog ID. Optional hints are display text, never playback references.
    #[cfg(test)]
    pub fn push(
        &mut self,
        id: &str,
        title: Option<&str>,
        artist: Option<&str>,
    ) -> Result<bool, String> {
        self.push_with_ids(id, title, artist, None, None)
    }

    pub fn push_with_ids(
        &mut self,
        id: &str,
        title: Option<&str>,
        artist: Option<&str>,
        mbid: Option<&str>,
        isrc: Option<&str>,
    ) -> Result<bool, String> {
        if !valid_id(id) {
            return Err("A recording ID must be a lowercase catalog slug.".into());
        }
        if self.0.entries.iter().any(|entry| entry.id == id) {
            return Ok(false);
        }
        if self.0.entries.len() >= MAX_ENTRIES {
            return Err(format!(
                "A shared playlist can contain up to {MAX_ENTRIES} recordings."
            ));
        }
        let title = normalize(title, MAX_HINT, "recording title")?;
        let artist = normalize(artist, MAX_HINT, "artist name")?;
        let mbid = mbid
            .map(|name| {
                crate::catalog::normalized_mbid(name).ok_or("Invalid MusicBrainz recording ID.")
            })
            .transpose()?;
        let isrc = isrc
            .map(|name| crate::catalog::normalized_isrc(name).ok_or("Invalid ISRC."))
            .transpose()?;
        self.0.entries.push(PlaylistEntry {
            id: id.to_owned(),
            title,
            artist,
            mbid,
            isrc,
        });
        Ok(true)
    }

    pub fn remove(&mut self, id: &str) -> bool {
        if let Some(index) = self.0.entries.iter().position(|entry| entry.id == id) {
            self.0.entries.remove(index);
            true
        } else {
            false
        }
    }

    /// Serialize the manifest for manual clipboard, file, or chat sharing.
    pub fn to_json(&self) -> Result<String, String> {
        let json = serde_json::to_string_pretty(&self.0)
            .map_err(|_| "Couldn’t encode the shared playlist.".to_owned())?;
        if json.len() > MAX_PAYLOAD {
            return Err("The shared playlist exceeds 256 KiB.".into());
        }
        Ok(json)
    }

    /// Parse a complete, bounded manifest. An unknown catalog ID is kept, never fetched.
    pub fn from_json(json: &str) -> Result<Self, String> {
        if json.len() > MAX_PAYLOAD {
            return Err("The shared playlist exceeds 256 KiB.".into());
        }
        // Do not include serde’s free-form error in the UI; it can echo pasted data.
        let wire: Wire = serde_json::from_str(json)
            .map_err(|_| "This is not a valid Stillwave playlist manifest.".to_owned())?;
        if wire.version != VERSION {
            return Err("This Stillwave playlist manifest version isn’t supported.".into());
        }
        if wire.entries.len() > MAX_ENTRIES {
            return Err(format!(
                "A shared playlist can contain up to {MAX_ENTRIES} recordings."
            ));
        }
        let mut result = Self::new(&wire.title, wire.group.as_deref())?;
        let mut seen = HashSet::with_capacity(wire.entries.len());
        for entry in &wire.entries {
            if !seen.insert(entry.id.as_str()) {
                return Err("The shared playlist contains a repeated recording ID.".into());
            }
            result.push_with_ids(
                &entry.id,
                entry.title.as_deref(),
                entry.artist.as_deref(),
                entry.mbid.as_deref(),
                entry.isrc.as_deref(),
            )?;
        }
        Ok(result)
    }

    /// Load only the regular file the user selected; it is never modified.
    pub fn read_file(path: &Path) -> Result<Self, String> {
        let before = fs::symlink_metadata(path)
            .map_err(|_| "Couldn’t open the selected playlist file.".to_owned())?;
        if !before.is_file() {
            return Err("Choose a regular JSON playlist file.".into());
        }
        let file = File::open(path).map_err(|_| "Couldn’t open the selected playlist file.")?;
        let meta = file
            .metadata()
            .map_err(|_| "Couldn’t inspect the selected playlist file.")?;
        if !meta.is_file() {
            return Err("Choose a regular JSON playlist file.".into());
        }
        if meta.len() > MAX_PAYLOAD as u64 {
            return Err("The shared playlist exceeds 256 KiB.".into());
        }
        let mut json = String::new();
        file.take((MAX_PAYLOAD + 1) as u64)
            .read_to_string(&mut json)
            .map_err(|_| "The playlist file could not be read as UTF-8 text.".to_owned())?;
        Self::from_json(&json)
    }

    /// Create a new file at the user's chosen path. Existing files are never replaced.
    pub fn export_file(&self, path: &Path) -> Result<(), String> {
        let json = self.to_json()?;
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|err| match err.kind() {
                ErrorKind::AlreadyExists => "A file already exists there. Choose a new filename.",
                _ => "Couldn’t create the playlist file at that location.",
            })?;
        file.write_all(json.as_bytes())
            .and_then(|_| file.flush())
            .map_err(|_| "Couldn’t finish writing the playlist file.".to_owned())
    }
}

fn default_title() -> String {
    DEFAULT_TITLE.to_owned()
}

fn valid_id(id: &str) -> bool {
    if id.is_empty() || id.len() > MAX_ID {
        return false;
    }
    id.split('-').all(|part| {
        !part.is_empty()
            && part
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit())
    })
}

fn normalize(value: Option<&str>, max: usize, field: &str) -> Result<Option<String>, String> {
    let Some(raw) = value else { return Ok(None) };
    // Reject controls before trimming; importing must not turn hidden data into trusted text.
    if raw.len() > max
        || raw.chars().any(|ch| {
            ch.is_control()
                || matches!(ch, '\u{2028}' | '\u{2029}' | '\u{202A}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
        })
    {
        return Err(format!("The {field} contains unsupported text or is too long."));
    }
    let value = raw.trim();
    if value.is_empty() {
        return Ok(None);
    }
    if looks_like_locator(value) {
        return Err(format!(
            "The {field} must be display text, not a link or file path."
        ));
    }
    Ok(Some(value.to_owned()))
}

fn looks_like_locator(value: &str) -> bool {
    let lower = value.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    lower.contains("://")
        || ["/", "\\", "~/", "~\\", "./", "../", ".\\", "..\\"]
            .iter()
            .any(|prefix| lower.starts_with(prefix))
        || [
            "file:",
            "http:",
            "https:",
            "spotify:",
            "magnet:",
            "data:",
            "javascript:",
        ]
        .iter()
        .any(|prefix| lower.starts_with(prefix))
        || (bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && matches!(bytes[2], b'/' | b'\\'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn matching_ids_round_trip_without_any_playback_locator() {
        let mbid = "97324f45-fbf7-4e82-832b-286edcfb64ba";
        let mut share = PlaylistManifest::default();
        share
            .push_with_ids(
                "record-one",
                Some("A Record"),
                None,
                Some(mbid),
                Some("USAAA2600001"),
            )
            .unwrap();
        let manifest = PlaylistManifest::from_json(&share.to_json().unwrap()).unwrap();
        assert_eq!(manifest.entries()[0].mbid.as_deref(), Some(mbid));
        assert_eq!(manifest.entries()[0].isrc.as_deref(), Some("USAAA2600001"));
        assert!(
            share
                .push_with_ids(
                    "record-two",
                    None,
                    None,
                    Some("https://malformed.test/"),
                    None
                )
                .is_err()
        );
    }

    #[test]
    fn metadata_round_trip_retains_order_and_unresolved_recording() {
        let mut source = PlaylistManifest::new("Piano night", Some("Book club")).unwrap();
        assert!(
            source
                .push("quiet-piano", Some("Prelude"), Some("First Artist"))
                .unwrap()
        );
        assert!(
            source
                .push("not-in-my-catalog", Some("Unlisted work"), None)
                .unwrap()
        );
        assert!(!source.push("quiet-piano", None, None).unwrap());

        let encoded = source.to_json().unwrap();
        let decoded = PlaylistManifest::from_json(&encoded).unwrap();
        assert_eq!(decoded, source);
        assert_eq!(decoded.title(), "Piano night");
        assert_eq!(decoded.group(), Some("Book club"));
        assert_eq!(decoded.entries()[1].id, "not-in-my-catalog");
        assert!(!encoded.contains("path"));
        assert!(!encoded.contains("url"));
    }

    #[test]
    fn optional_labels_and_removal_do_not_change_other_recordings() {
        let mut manifest =
            PlaylistManifest::from_json(r#"{"version":1,"entries":[{"id":"one"},{"id":"two"}]}"#)
                .unwrap();
        assert_eq!(manifest.title(), DEFAULT_TITLE);
        assert_eq!(manifest.group(), None);
        assert!(manifest.remove("one"));
        assert!(!manifest.remove("one"));
        assert_eq!(manifest.entries()[0].id, "two");
        assert!(
            manifest
                .set_labels("Clean title", Some("https://example.test"))
                .is_err()
        );
        assert_eq!(manifest.title(), DEFAULT_TITLE);
    }

    #[test]
    fn rejects_bad_schema_references_and_duplicates() {
        for bad in [
            r#"{"version":2,"title":"Mix","entries":[]}"#,
            r#"{"version":1,"title":"Mix","entries":[{"id":"../local"}]}"#,
            r#"{"version":1,"title":"Mix","entries":[{"id":"invalid--recording"}]}"#,
            r#"{"version":1,"title":"Mix","entries":[{"id":"BadSlug"}]}"#,
            r#"{"version":1,"title":"Mix","entries":[{"id":"two","title":"C:\\Users\\sample\\song.flac"}]}"#,
            r#"{"version":1,"title":"file:///private/song.flac","entries":[]}"#,
            r#"{"version":1,"title":"Mix","entries":[{"id":"two","artist":"Example\u000aName"}]}"#,
            r#"{"version":1,"title":"Mix","entries":[{"id":"two","url":"https://example.test/song.mp3"}]}"#,
            r#"{"version":1,"title":"Mix","entries":[{"id":"two"},{"id":"two"}]}"#,
            r#"{"version":1,"title":"Mix","entries":[],"account":"sample"}"#,
        ] {
            assert!(PlaylistManifest::from_json(bad).is_err(), "accepted {bad}");
        }
    }

    #[test]
    fn limits_bytes_counts_and_label_sizes() {
        let oversized = " ".repeat(MAX_PAYLOAD + 1);
        assert!(PlaylistManifest::from_json(&oversized).is_err());
        assert!(PlaylistManifest::new(&"a".repeat(MAX_LABEL + 1), None).is_err());
        let mut draft = PlaylistManifest::default();
        for i in 0..MAX_ENTRIES {
            assert!(draft.push(&format!("track-{i}"), None, None).unwrap());
        }
        assert!(draft.push("over-limit", None, None).is_err());
        assert_eq!(draft.entries().len(), MAX_ENTRIES);
    }

    #[test]
    fn export_never_overwrites_and_import_does_not_modify_file() {
        let directory = tempfile::tempdir().unwrap();
        let file = directory.path().join("share.json");
        let mut manifest = PlaylistManifest::new("Friends", None).unwrap();
        manifest.push("a-recording", Some("Track"), None).unwrap();
        assert!(manifest.export_file(&file).is_ok());
        let original = fs::read(&file).unwrap();
        assert_eq!(PlaylistManifest::read_file(&file).unwrap(), manifest);
        let another = PlaylistManifest::default();
        assert!(another.export_file(&file).is_err());
        assert_eq!(fs::read(&file).unwrap(), original);
    }
}
