//! Validated, metadata-only catalog snapshots. Loading and matching never open a playable source.

use serde::Deserialize;
use std::{
    collections::HashMap,
    fs::{self, File},
    io::Read,
    path::Path,
};

const MAX_BYTES: u64 = 2 * 1024 * 1024;
const MAX_ENTRIES: usize = 4096;

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MediaKind {
    Music,
    Audiobook,
}

impl MediaKind {
    pub fn label(self) -> &'static str {
        match self {
            Self::Music => "Music",
            Self::Audiobook => "Audiobook",
        }
    }
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Credit {
    pub role: String,
    pub name: String,
}

/// An instruction for Stillwave to draw a local, illustrated sleeve. Not a URL or an image file.
#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Cover {
    pub palette: usize,
    pub description: String,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct Recording {
    pub id: String,
    pub title: String,
    /// Primary performance credit for music; primary creator (typically author) for audiobooks.
    pub artist: String,
    /// Release title for a song, or book/series title for an audiobook.
    pub album: String,
    pub edition: Option<String>,
    /// The date of this edition; partial dates preserve source precision.
    pub release_date: Option<String>,
    /// One-based ordinal within this edition (across all discs).
    pub track_position: Option<u16>,
    pub kind: MediaKind,
    /// Credit for this metadata entry only; never implies ownership or that audio was uploaded.
    pub contributor: String,
    #[serde(default)]
    pub credits: Vec<Credit>,
    pub cover: Option<Cover>,
    /// A MusicBrainz *recording* MBID, never a work or release MBID.
    pub mbid: Option<String>,
    pub isrc: Option<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Snapshot {
    version: u32,
    name: String,
    #[serde(default)]
    illustrative: bool,
    entries: Vec<Recording>,
}

#[derive(Clone, Debug, Default)]
pub struct Catalog {
    name: String,
    illustrative: bool,
    entries: Vec<Recording>,
    ids: HashMap<String, usize>,
    mbids: HashMap<String, Vec<usize>>,
    isrcs: HashMap<String, Vec<usize>>,
    titles: HashMap<(String, String), Vec<usize>>,
    search: Vec<SearchText>,
}

#[derive(Clone, Debug)]
struct SearchText {
    title: String,
    artist: String,
    album: String,
    all: String,
}

/// Only Exact is an identity claim. A name suggestion is never an automatic link.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Match<'a> {
    Exact(&'a Recording),
    Suggested(&'a Recording),
    Ambiguous,
    Missing,
}

impl Catalog {
    pub fn bundled() -> Result<Self, String> {
        Self::from_json(include_str!("../../catalog/index.json"))
    }

    /// Read an explicitly selected local snapshot; neither URLs nor embedded artwork are supported.
    pub fn load(path: &Path) -> Result<Self, String> {
        if !fs::metadata(path).is_ok_and(|m| m.is_file() && m.len() <= MAX_BYTES) {
            return Err("Choose a regular catalog JSON file under 2 MiB.".into());
        }
        let file = File::open(path).map_err(|_| "Couldn’t open the catalog file.".to_string())?;
        if !file
            .metadata()
            .is_ok_and(|m| m.is_file() && m.len() <= MAX_BYTES)
        {
            return Err("Choose a regular catalog JSON file under 2 MiB.".into());
        }
        let mut raw = String::new();
        file.take(MAX_BYTES + 1)
            .read_to_string(&mut raw)
            .map_err(|_| "The catalog must be UTF-8 JSON.".to_string())?;
        Self::from_json(&raw)
    }

    pub fn from_json(raw: &str) -> Result<Self, String> {
        if raw.len() as u64 > MAX_BYTES {
            return Err("The catalog exceeds the 2 MiB limit.".into());
        }
        let doc: Snapshot = serde_json::from_str(raw).map_err(|error| {
            format!(
                "Catalog JSON does not match the schema (line {}, column {}).",
                error.line(),
                error.column()
            )
        })?;
        if doc.version != 1 {
            return Err("Stillwave supports catalog format version 1.".into());
        }
        if !valid_text(&doc.name, 100) || doc.entries.len() > MAX_ENTRIES {
            return Err("Use a catalog name and at most 4096 entries.".into());
        }

        let mut catalog = Self {
            name: doc.name.trim().to_owned(),
            illustrative: doc.illustrative,
            entries: doc.entries,
            ..Self::default()
        };
        for (i, entry) in catalog.entries.iter_mut().enumerate() {
            let bad_entry = || format!("Invalid metadata in catalog entry {}.", i + 1);
            if !valid_id(&entry.id)
                || !valid_text(&entry.title, 200)
                || !valid_text(&entry.artist, 160)
                || !valid_text(&entry.album, 200)
                || !valid_text(&entry.contributor, 100)
                || entry.edition.as_ref().is_some_and(|v| !valid_text(v, 160))
                || entry
                    .release_date
                    .as_deref()
                    .is_some_and(|v| !valid_release_date(v))
                || entry.track_position.is_some_and(|n| n == 0 || n > 4096)
                || entry.credits.len() > 24
                || entry
                    .credits
                    .iter()
                    .any(|credit| !valid_text(&credit.role, 48) || !valid_text(&credit.name, 160))
                || entry
                    .cover
                    .as_ref()
                    .is_some_and(|cover| cover.palette > 4 || !valid_text(&cover.description, 200))
            {
                return Err(bad_entry());
            }
            if catalog.ids.insert(entry.id.clone(), i).is_some() {
                return Err(format!("Duplicate catalog ID in entry {}.", i + 1));
            }
            if let Some(mbid) = &mut entry.mbid {
                *mbid = normalized_mbid(mbid).ok_or_else(bad_entry)?;
                catalog.mbids.entry(mbid.clone()).or_default().push(i);
            }
            if let Some(isrc) = &mut entry.isrc {
                *isrc = normalized_isrc(isrc).ok_or_else(bad_entry)?;
                catalog.isrcs.entry(isrc.clone()).or_default().push(i);
            }
            let title = normalized_name(&entry.title);
            let artist = normalized_name(&entry.artist);
            let album = normalized_name(&entry.album);
            catalog
                .titles
                .entry((title.clone(), artist.clone()))
                .or_default()
                .push(i);
            let mut all = format!("{title} {artist} {album} {}", entry.kind.label());
            for field in std::iter::once(entry.contributor.as_str())
                .chain(std::iter::once(entry.id.as_str()))
                .chain(entry.mbid.as_deref())
                .chain(entry.isrc.as_deref())
                .chain(entry.edition.as_deref())
                .chain(
                    entry
                        .credits
                        .iter()
                        .flat_map(|credit| [credit.role.as_str(), credit.name.as_str()]),
                )
            {
                all.push(' ');
                all.push_str(&normalized_name(field));
            }
            catalog.search.push(SearchText {
                title,
                artist,
                album,
                all: all.to_lowercase(),
            });
        }
        Ok(catalog)
    }

    pub fn name(&self) -> &str {
        &self.name
    }

    pub fn is_illustrative(&self) -> bool {
        self.illustrative
    }

    pub fn entries(&self) -> &[Recording] {
        &self.entries
    }

    pub fn get(&self, id: &str) -> Option<&Recording> {
        self.ids.get(id).map(|&index| &self.entries[index])
    }

    pub fn search(&self, query: &str) -> Vec<&Recording> {
        // Query fields in imported metadata are separately bounded; don’t allocate unbounded
        // search strings on paste, and require all search terms to be visible somewhere.
        let bounded = query.chars().take(240).collect::<String>();
        let query = normalized_name(&bounded);
        if query.is_empty() {
            return self.entries.iter().collect();
        }
        let terms = query.split_whitespace().collect::<Vec<_>>();
        let mut results = self
            .search
            .iter()
            .enumerate()
            .filter_map(|(i, entry)| {
                if !terms.iter().all(|term| entry.all.contains(term)) {
                    return None;
                }
                let rank = if entry.title == query {
                    0
                } else if entry.title.starts_with(&query) {
                    1
                } else if entry.artist.starts_with(&query) {
                    2
                } else if entry.album.starts_with(&query) {
                    3
                } else {
                    4
                };
                Some((rank, i))
            })
            .collect::<Vec<_>>();
        results.sort_unstable();
        results.into_iter().map(|(_, i)| &self.entries[i]).collect()
    }

    /// Reconcile trusted recording identifiers first. Unknown IDs are not rescued by display names,
    /// and contradictory or duplicate IDs never force a selection.
    pub fn resolve(
        &self,
        id: Option<&str>,
        mbid: Option<&str>,
        isrc: Option<&str>,
        title: &str,
        artist: &str,
    ) -> Match<'_> {
        if id.is_some() || mbid.is_some() || isrc.is_some() {
            let normalized_mbid = mbid.and_then(normalized_mbid);
            let normalized_isrc = isrc.and_then(normalized_isrc);
            if id.is_some_and(|value| !valid_id(value))
                || (mbid.is_some() && normalized_mbid.is_none())
                || (isrc.is_some() && normalized_isrc.is_none())
            {
                return Match::Missing;
            }
            let id_match = id
                .and_then(|value| self.ids.get(value))
                .map(std::slice::from_ref);
            let by_mbid = normalized_mbid
                .as_ref()
                .and_then(|value| self.mbids.get(value))
                .map(Vec::as_slice);
            let by_isrc = normalized_isrc
                .as_ref()
                .and_then(|value| self.isrcs.get(value))
                .map(Vec::as_slice);
            let mut evidence = [id_match, by_mbid, by_isrc].into_iter().flatten();
            let Some(first) = evidence.next() else {
                return Match::Missing;
            };
            // Evidence lists are appended in entry order, so intersect them without quadratic
            // scans even when a community snapshot repeats the same industry IDs many times.
            let mut candidates = first.to_vec();
            for other in evidence {
                candidates.retain(|i| other.binary_search(i).is_ok());
            }
            let [index] = candidates.as_slice() else {
                return Match::Ambiguous;
            };
            let entry = &self.entries[*index];
            if id.is_some_and(|given| entry.id != given)
                || normalized_mbid
                    .as_ref()
                    .zip(entry.mbid.as_ref())
                    .is_some_and(|(given, known)| given != known)
                || normalized_isrc
                    .as_ref()
                    .zip(entry.isrc.as_ref())
                    .is_some_and(|(given, known)| given != known)
            {
                return Match::Ambiguous;
            }
            return Match::Exact(entry);
        }
        let title = normalized_name(title);
        let artist = normalized_name(artist);
        if title.is_empty() || artist.is_empty() {
            return Match::Missing;
        }
        match self.titles.get(&(title, artist)).map(Vec::as_slice) {
            Some([i]) => Match::Suggested(&self.entries[*i]),
            Some(_) => Match::Ambiguous,
            None => Match::Missing,
        }
    }
}

pub fn valid_id(s: &str) -> bool {
    (1..=96).contains(&s.len())
        && s.bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !s.starts_with('-')
        && !s.ends_with('-')
        && !s.contains("--")
}

fn valid_text(s: &str, limit: usize) -> bool {
    !s.trim().is_empty() && s.chars().count() <= limit && !s.chars().any(char::is_control)
}

fn normalized_name(s: &str) -> String {
    let mut out = String::new();
    let mut boundary = false;
    for ch in s.chars() {
        if ch.is_alphanumeric() {
            if boundary && !out.is_empty() {
                out.push(' ');
            }
            out.extend(ch.to_lowercase());
            boundary = false;
        } else {
            boundary = true;
        }
    }
    out
}

pub(crate) fn normalized_mbid(s: &str) -> Option<String> {
    let s = s.trim();
    let mut bytes = s.bytes();
    if s.len() != 36
        || !bytes.by_ref().enumerate().all(|(i, b)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                b == b'-'
            } else {
                b.is_ascii_hexdigit()
            }
        })
        || s.bytes().all(|b| b == b'0' || b == b'-')
    {
        return None;
    }
    Some(s.to_ascii_lowercase())
}

pub(crate) fn normalized_isrc(s: &str) -> Option<String> {
    let s = s.trim().to_ascii_uppercase();
    let s = s.strip_prefix("ISRC ").unwrap_or(&s);
    let standard = if s.len() == 15 && [2, 6, 9].iter().all(|&i| s.as_bytes()[i] == b'-') {
        s.replace('-', "")
    } else {
        s.to_owned()
    };
    let bytes = standard.as_bytes();
    if bytes.len() == 12
        && bytes[..2].iter().all(u8::is_ascii_uppercase)
        && bytes[2..5].iter().all(u8::is_ascii_alphanumeric)
        && bytes[5..].iter().all(u8::is_ascii_digit)
    {
        Some(standard)
    } else {
        None
    }
}

fn valid_release_date(date: &str) -> bool {
    let bytes = date.as_bytes();
    if !matches!(bytes.len(), 4 | 7 | 10)
        || !bytes.iter().enumerate().all(|(i, b)| {
            if matches!(i, 4 | 7) {
                *b == b'-'
            } else {
                b.is_ascii_digit()
            }
        })
    {
        return false;
    }
    let year: i32 = date[..4].parse().unwrap_or(0);
    let month: u32 = if bytes.len() >= 7 {
        date[5..7].parse().unwrap_or(0)
    } else {
        1
    };
    let day: u32 = if bytes.len() == 10 {
        date[8..10].parse().unwrap_or(0)
    } else {
        1
    };
    year > 0 && chrono::NaiveDate::from_ymd_opt(year, month, day).is_some()
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    const MBID: &str = "01234567-89ab-4cde-8f01-23456789abcd";
    const ISRC: &str = "ZZZZZ2500123";

    fn fixture() -> Value {
        json!({"version":1, "name":"Test index", "entries":[{
            "id":"recording-one", "title":"A Night, Under Stars!", "artist":"Áster",
            "album":"An Album", "contributor":"Fixture", "kind":"music", "mbid":MBID,
            "isrc":ISRC, "credits":[{"role":"vocalist","name":"Avery"}],
            "cover":{"palette":2,"description":"Local geometric illustration"}
        }]})
    }

    #[test]
    fn accepts_partial_release_dates_and_rejects_invalid_metadata() {
        for date in ["1972", "1972-02", "1972-02-29"] {
            let mut data = fixture();
            data["entries"][0]["release_date"] = json!(date);
            data["entries"][0]["track_position"] = json!(1);
            let catalog = Catalog::from_json(&data.to_string()).unwrap();
            assert_eq!(catalog.entries()[0].release_date.as_deref(), Some(date));
            assert_eq!(catalog.entries()[0].track_position, Some(1));
        }
        for date in [
            "0000",
            "1973-02-29",
            "1972-13",
            "2019-01-00",
            "1972-2",
            "๒๐๒๖",
        ] {
            let mut data = fixture();
            data["entries"][0]["release_date"] = json!(date);
            assert!(Catalog::from_json(&data.to_string()).is_err(), "{date}");
        }
        let mut data = fixture();
        data["entries"][0]["track_position"] = json!(0);
        assert!(Catalog::from_json(&data.to_string()).is_err());
    }

    #[test]
    fn bundled_examples_are_valid_and_searchable() {
        let catalog = Catalog::bundled().unwrap();
        assert!(catalog.is_illustrative());
        assert_eq!(catalog.name(), "Stillwave Sample Catalog");
        assert!(catalog.entries().len() >= 8);
        assert_eq!(catalog.search("audiobook").len(), 3);
        assert!(catalog.entries().iter().all(|e| e.cover.is_some()));
    }

    #[test]
    fn normalized_text_requires_both_fields_and_stays_a_suggestion() {
        let catalog = Catalog::from_json(&fixture().to_string()).unwrap();
        assert!(
            matches!(catalog.resolve(None, None, None, "a NIGHT under-stars", "áster"), Match::Suggested(e) if e.id == "recording-one")
        );
        assert_eq!(
            catalog.resolve(None, None, None, "A Night, Under Stars!", ""),
            Match::Missing
        );
        assert_eq!(
            catalog.resolve(None, None, None, "A Night, Under Stars!", "aster"),
            Match::Missing
        );
        assert_eq!(catalog.search("Avery album")[0].id, "recording-one");
    }

    #[test]
    fn ids_are_exact_and_conflicts_are_not_overridden_by_text() {
        let catalog = Catalog::from_json(&fixture().to_string()).unwrap();
        assert!(matches!(
            catalog.resolve(
                Some("recording-one"),
                Some(&MBID.to_uppercase()),
                Some("ISRC ZZ-ZZZ-25-00123"),
                "Different title",
                ""
            ),
            Match::Exact(_)
        ));
        assert_eq!(
            catalog.resolve(Some("recording-two"), Some(MBID), None, "", ""),
            Match::Ambiguous
        );
        assert_eq!(
            catalog.resolve(
                None,
                None,
                Some("ZZZZZ2500111"),
                "A Night, Under Stars!",
                "áster"
            ),
            Match::Missing
        );
    }

    #[test]
    fn common_recordings_or_editions_are_not_guessed() {
        let mut doc = fixture();
        let mut second = doc["entries"][0].clone();
        second["id"] = json!("recording-two");
        second["edition"] = json!("A live version");
        second["isrc"] = json!("ZZZZZ2500124");
        doc["entries"].as_array_mut().unwrap().push(second);
        let catalog = Catalog::from_json(&doc.to_string()).unwrap();
        assert_eq!(
            catalog.resolve(None, None, None, "A Night, Under Stars!", "áster"),
            Match::Ambiguous
        );
        assert_eq!(
            catalog.resolve(None, Some(MBID), None, "", ""),
            Match::Ambiguous
        );
        assert!(
            matches!(catalog.resolve(None, Some(MBID), Some(ISRC), "", ""), Match::Exact(e) if e.id == "recording-one")
        );
    }

    #[test]
    fn rejects_playable_sources_duplicate_slugs_and_insecure_file_types() {
        let mut doc = fixture();
        doc["entries"][0]["stream_url"] = json!("https://example.com/source");
        assert!(Catalog::from_json(&doc.to_string()).is_err());
        let mut doc = fixture();
        let second = doc["entries"][0].clone();
        doc["entries"].as_array_mut().unwrap().push(second);
        assert!(Catalog::from_json(&doc.to_string()).is_err());
        let tmp = tempfile::tempdir().unwrap();
        assert!(Catalog::load(tmp.path()).is_err());
        let path = tmp.path().join("index.json");
        fs::write(&path, fixture().to_string()).unwrap();
        assert!(Catalog::load(&path).unwrap().get("recording-one").is_some());
    }
}
