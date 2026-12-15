//! Explicitly exported listening cards. This is a portable JSON document, not an account or feed.
//! Callers supply only the public alias and selected aggregate highlights. There is no networking.

use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{ErrorKind, Read, Write},
    path::Path,
};

const KIND: &str = "rune-profile-card";
const VERSION: u32 = 1;
const MAX_BYTES: usize = 32 * 1024;
const MAX_NAME: usize = 80;
const MAX_TITLE: usize = 160;
const MAX_HIGHLIGHTS: usize = 10;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProfileHighlight {
    pub title: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub play_count: Option<u32>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct CardWire {
    kind: String,
    version: u32,
    display_name: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    top_artists: Vec<ProfileHighlight>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    top_tracks: Vec<ProfileHighlight>,
}

/// A recipient can read this file without signing in or connecting to Stillwave or Spotify.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ProfileCard(CardWire);

impl ProfileCard {
    /// Does not include listening data or play counts. Add only highlights chosen in the preview.
    pub fn new(display_name: &str) -> Result<Self, String> {
        Ok(Self(CardWire {
            kind: KIND.into(),
            version: VERSION,
            display_name: display_text(display_name, MAX_NAME, "display name")?,
            top_artists: Vec::new(),
            top_tracks: Vec::new(),
        }))
    }

    pub fn display_name(&self) -> &str {
        &self.0.display_name
    }

    pub fn top_artists(&self) -> &[ProfileHighlight] {
        &self.0.top_artists
    }

    pub fn top_tracks(&self) -> &[ProfileHighlight] {
        &self.0.top_tracks
    }

    /// `None` is the anonymous-count default. Supply `Some` only after explicit count sharing.
    pub fn add_artist(&mut self, title: &str, play_count: Option<u32>) -> Result<bool, String> {
        add(&mut self.0.top_artists, title, play_count)
    }

    /// `None` is the anonymous-count default. Supply `Some` only after explicit count sharing.
    pub fn add_track(&mut self, title: &str, play_count: Option<u32>) -> Result<bool, String> {
        add(&mut self.0.top_tracks, title, play_count)
    }

    pub fn clear_counts(&mut self) {
        for row in self.0.top_artists.iter_mut().chain(&mut self.0.top_tracks) {
            row.play_count = None;
        }
    }

    pub fn to_json(&self) -> Result<String, String> {
        let encoded = serde_json::to_string_pretty(&self.0)
            .map_err(|_| "Couldn’t encode the listening card.".to_owned())?;
        if encoded.len() > MAX_BYTES {
            return Err("A listening card cannot exceed 32 KiB.".into());
        }
        Ok(encoded)
    }

    pub fn from_json(encoded: &str) -> Result<Self, String> {
        if encoded.len() > MAX_BYTES {
            return Err("A listening card cannot exceed 32 KiB.".into());
        }
        // Parser errors may contain a fragment of untrusted pasted text; never echo it.
        let wire: CardWire = serde_json::from_str(encoded)
            .map_err(|_| "This is not a valid Stillwave listening card.".to_owned())?;
        if wire.kind != KIND || wire.version != VERSION {
            return Err("This Stillwave listening card version isn’t supported.".into());
        }
        if wire.top_artists.len() > MAX_HIGHLIGHTS || wire.top_tracks.len() > MAX_HIGHLIGHTS {
            return Err(format!(
                "A listening card can contain up to {MAX_HIGHLIGHTS} artists and {MAX_HIGHLIGHTS} tracks."
            ));
        }
        let mut card = Self::new(&wire.display_name)?;
        for artist in &wire.top_artists {
            if !card.add_artist(&artist.title, artist.play_count)? {
                return Err("The listening card repeats an artist.".into());
            }
        }
        for track in &wire.top_tracks {
            if !card.add_track(&track.title, track.play_count)? {
                return Err("The listening card repeats a track.".into());
            }
        }
        Ok(card)
    }

    /// Reads only the user-selected regular file. Opening a card never follows any card contents.
    pub fn read_file(path: &Path) -> Result<Self, String> {
        let metadata = fs::symlink_metadata(path)
            .map_err(|_| "Couldn’t open the selected listening card.".to_owned())?;
        if !metadata.is_file() {
            return Err("Choose a regular JSON listening card file.".into());
        }
        let file = File::open(path).map_err(|_| "Couldn’t open the selected listening card.")?;
        let metadata = file
            .metadata()
            .map_err(|_| "Couldn’t inspect the listening card.")?;
        if !metadata.is_file() {
            return Err("Choose a regular JSON listening card file.".into());
        }
        if metadata.len() > MAX_BYTES as u64 {
            return Err("A listening card cannot exceed 32 KiB.".into());
        }
        let mut encoded = String::new();
        file.take((MAX_BYTES + 1) as u64)
            .read_to_string(&mut encoded)
            .map_err(|_| "The listening card could not be read as UTF-8 text.")?;
        Self::from_json(&encoded)
    }

    /// Creates exactly the requested file, refusing to replace even an existing link.
    pub fn export_file(&self, path: &Path) -> Result<(), String> {
        let encoded = self.to_json()?;
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(path)
            .map_err(|error| match error.kind() {
                ErrorKind::AlreadyExists => "A file already exists there. Choose a new filename.",
                _ => "Couldn’t create the listening card at that location.",
            })?;
        file.write_all(encoded.as_bytes())
            .and_then(|_| file.flush())
            .map_err(|_| "Couldn’t finish writing the listening card.".to_owned())
    }
}

fn add(
    rows: &mut Vec<ProfileHighlight>,
    title: &str,
    play_count: Option<u32>,
) -> Result<bool, String> {
    let title = display_text(title, MAX_TITLE, "highlight")?;
    let folded = title.to_lowercase();
    if rows.iter().any(|row| row.title.to_lowercase() == folded) {
        return Ok(false);
    }
    if rows.len() >= MAX_HIGHLIGHTS {
        return Err(format!(
            "Choose up to {MAX_HIGHLIGHTS} items in each highlight list."
        ));
    }
    rows.push(ProfileHighlight { title, play_count });
    Ok(true)
}

fn display_text(raw: &str, max: usize, field: &str) -> Result<String, String> {
    let text = raw.trim();
    if raw.len() > max
        || text.is_empty()
        || raw.chars().any(|ch| {
            ch.is_control() || matches!(ch, '\u{2028}'..='\u{202E}' | '\u{2066}'..='\u{2069}')
        })
    {
        return Err(format!("Choose a short, plain-text {field}."));
    }
    if looks_private(text) {
        return Err(format!(
            "Use a {field} without a link, file path, contact information, or token."
        ));
    }
    Ok(text.to_owned())
}

/// This is an accidental-disclosure guard, not a claim to recognize all private free text.
/// The UI must preview the exact chosen text before the user shares it.
fn looks_private(text: &str) -> bool {
    let lower = text.to_ascii_lowercase();
    let bytes = lower.as_bytes();
    if lower.contains("://")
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
            "mailto:",
            "tel:",
        ]
        .iter()
        .any(|prefix| lower.contains(prefix))
        || (bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && matches!(bytes[2], b'/' | b'\\'))
    {
        return true;
    }
    // Standalone phone-like input. Digits inside ordinary recording titles are supported.
    let digits = bytes.iter().filter(|b| b.is_ascii_digit()).count();
    if digits >= 7
        && bytes
            .iter()
            .all(|b| b.is_ascii_digit() || b" +()-.".contains(b))
    {
        return true;
    }
    for word in lower.split_whitespace() {
        let word = word.trim_matches(|ch: char| matches!(ch, '<' | '>' | ',' | ';' | '(' | ')'));
        if word.starts_with("www.")
            || word.starts_with('@') && word[1..].chars().any(char::is_alphanumeric)
            || word.split_once('@').is_some_and(|(local, domain)| {
                !local.is_empty()
                    && domain.contains('.')
                    && domain.chars().any(char::is_alphanumeric)
            })
        {
            return true;
        }
        if (32..=128).contains(&word.len())
            && word
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
            && word.bytes().any(|b| b.is_ascii_digit())
        {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn new_card_keeps_everything_private_until_selected() {
        let card = ProfileCard::new(" Listener ").unwrap();
        assert_eq!(card.display_name(), "Listener");
        assert!(card.top_artists().is_empty());
        let encoded = card.to_json().unwrap();
        assert!(!encoded.contains("top_tracks"));
        assert!(!encoded.contains("play_count"));
        assert_eq!(card, ProfileCard::from_json(&encoded).unwrap());
    }

    #[test]
    fn highlights_are_ordered_and_counts_are_opt_in() {
        let mut card = ProfileCard::new("Library Owl").unwrap();
        assert!(card.add_artist("Okay Kaya", None).unwrap());
        assert!(!card.add_artist("okay kaya", Some(100)).unwrap());
        assert!(card.add_artist("AC/DC", Some(3)).unwrap());
        assert!(card.add_track("Written on Water", None).unwrap());
        assert!(card.add_track("Paper Boats", Some(2)).unwrap());
        let parsed = ProfileCard::from_json(&card.to_json().unwrap()).unwrap();
        assert_eq!(parsed.top_artists()[0].play_count, None);
        assert_eq!(parsed.top_tracks()[1].play_count, Some(2));
        card.clear_counts();
        assert!(!card.to_json().unwrap().contains("play_count"));
    }

    #[test]
    fn rejects_hidden_extra_and_contact_fields() {
        for input in [
            r#"{"kind":"rune-profile-card","version":1,"display_name":"Owl","spotify_id":"secret"}"#,
            r#"{"kind":"rune-profile-card","version":1,"display_name":"Owl","top_tracks":[{"title":"A song","path":"private"}]}"#,
            r#"{"kind":"rune-profile-card","version":1,"display_name":"Owl","top_tracks":[{"title":"A song","play_count":-1}]}"#,
            r#"{"kind":"rune-profile-card","version":2,"display_name":"Owl"}"#,
            r#"{"kind":"rune-profile-card","version":1,"display_name":"Owl","top_tracks":[{"title":"A Song"},{"title":"a song"}]}"#,
        ] {
            assert!(ProfileCard::from_json(input).is_err());
        }
        for text in [
            "@contact",
            "contact@example.test",
            "+1 (555) 555-1212",
            "https://example.test",
            "/home/user/song.mp3",
            "C:\\Users\\user\\song.mp3",
            "42bb71ba4e32c0f5e4b6445dbeab1a27",
            "Hidden\u{202E}name",
            "Private\nContact",
        ] {
            assert!(ProfileCard::new(text).is_err(), "accepted {text}");
        }
    }

    #[test]
    fn count_and_size_limits_are_enforced() {
        assert!(ProfileCard::from_json(&" ".repeat(MAX_BYTES + 1)).is_err());
        assert!(ProfileCard::new(&"a".repeat(MAX_NAME + 1)).is_err());
        let mut card = ProfileCard::new("Quiet listener").unwrap();
        for i in 0..MAX_HIGHLIGHTS {
            assert!(card.add_track(&format!("Track {i}"), None).unwrap());
        }
        assert!(card.add_track("One more", None).is_err());
        assert_eq!(card.top_tracks().len(), MAX_HIGHLIGHTS);
    }

    #[test]
    fn file_export_refuses_to_overwrite_and_load_is_read_only() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("profile.json");
        let first = ProfileCard::new("First alias").unwrap();
        let second = ProfileCard::new("Second alias").unwrap();
        first.export_file(&path).unwrap();
        let before = fs::read(&path).unwrap();
        assert!(second.export_file(&path).is_err());
        assert_eq!(ProfileCard::read_file(&path).unwrap(), first);
        assert_eq!(fs::read(&path).unwrap(), before);
    }
}
