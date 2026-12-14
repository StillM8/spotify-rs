//! Private, opt-in listening totals and explainable on-device discovery.
//! The caller supplies opaque recording identities and transport observations, never media paths.

use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet},
    fs::{self, File},
    io::{self, Read, Write},
    path::{Path, PathBuf},
    time::{Duration, Instant},
};

const VERSION: u32 = 1;
const MAX_ENTRIES: usize = 2000;
const MAX_FILE: usize = 2 * 1024 * 1024;
const PLAY_MS: u32 = 30_000;
const MAX_GAP: Duration = Duration::from_secs(3);
const POSITION_JITTER_MS: u32 = 350;
const MAX_KEY: usize = 96;
const MAX_METADATA: usize = 250;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
pub struct PlayCount {
    pub key: String,
    pub title: String,
    pub artist: String,
    pub plays: u32,
    last_sequence: u64,
}

pub struct Observation<'a> {
    pub key: &'a str,
    pub title: &'a str,
    pub artist: &'a str,
    pub playing: bool,
    pub position_ms: u32,
    pub duration_ms: u32,
}

#[derive(Clone, Copy)]
pub struct Candidate<'a> {
    pub key: &'a str,
    pub title: &'a str,
    pub artist: &'a str,
    pub album: &'a str,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Recommendation {
    pub key: String,
    pub title: String,
    pub artist: String,
    pub album: String,
    pub reason: String,
}

#[derive(Serialize, Deserialize)]
struct Saved {
    version: u32,
    sequence: u64,
    counts: Vec<PlayCount>,
}

struct ObservationPoint {
    seen: Instant,
    playing: bool,
    position_ms: u32,
    duration_ms: u32,
}

struct Run {
    key: String,
    point: Option<ObservationPoint>,
    credited_ms: u32,
    counted: bool,
}

pub struct Listening {
    file: Option<PathBuf>,
    sequence: u64,
    counts: Vec<PlayCount>,
    active: Option<Run>,
    save_error: Option<String>,
}

impl Default for Listening {
    fn default() -> Self {
        Self::transient()
    }
}

impl Listening {
    pub fn transient() -> Self {
        Self {
            file: None,
            sequence: 0,
            counts: Vec::new(),
            active: None,
            save_error: None,
        }
    }

    pub fn load() -> Result<Self, String> {
        let dir = dirs::data_local_dir().ok_or("No private app data directory is available.")?;
        Self::load_in(&dir.join("spotify-rs"))
    }

    pub fn load_in(root: &Path) -> Result<Self, String> {
        Self::load_at(root.join("listening.json"))
    }

    fn load_at(file: PathBuf) -> Result<Self, String> {
        match fs::symlink_metadata(&file) {
            Ok(meta) if !meta.is_file() || meta.len() > MAX_FILE as u64 => {
                return Err("The listening history file is not a supported index.".into());
            }
            Ok(_) => {}
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                return Ok(Self {
                    file: Some(file),
                    ..Self::transient()
                });
            }
            Err(_) => return Err("Could not read private listening history.".into()),
        }
        let mut bytes = Vec::new();
        File::open(&file)
            .and_then(|file| file.take(MAX_FILE as u64 + 1).read_to_end(&mut bytes))
            .map_err(|_| "Could not read private listening history.")?;
        if bytes.len() > MAX_FILE {
            return Err("The listening history index is too large.".into());
        }
        let saved: Saved = serde_json::from_slice(&bytes)
            .map_err(|_| "The listening history index is invalid.")?;
        let mut keys = HashSet::with_capacity(saved.counts.len().min(MAX_ENTRIES));
        if saved.version != VERSION
            || saved.counts.len() > MAX_ENTRIES
            || saved.counts.iter().any(|entry| {
                !valid_key(&entry.key)
                    || entry.title.is_empty()
                    || entry.title != clean_metadata(&entry.title)
                    || entry.artist != clean_metadata(&entry.artist)
                    || entry.plays == 0
                    || entry.last_sequence == 0
                    || entry.last_sequence > saved.sequence
                    || !keys.insert(entry.key.as_str())
            })
        {
            return Err("The listening history index contains unsupported data.".into());
        }
        Ok(Self {
            file: Some(file),
            sequence: saved.sequence,
            counts: saved.counts,
            active: None,
            save_error: None,
        })
    }

    /// Stop the current run, for example when explicitly stopping or starting another recording.
    pub fn break_run(&mut self) {
        self.active = None;
    }

    /// Drop the time baseline after an explicit seek or gap without creating another play.
    pub fn discontinuity(&mut self) {
        if let Some(active) = &mut self.active {
            active.point = None;
        }
    }

    pub fn save_error(&self) -> Option<&str> {
        self.save_error.as_deref()
    }

    /// Return true only when a newly qualified play changes the local totals.
    /// Both samples must report playing and media position must move plausibly with wall time.
    pub fn observe(&mut self, observation: Observation<'_>, now: Instant) -> bool {
        if !valid_key(observation.key) {
            self.break_run();
            return false;
        }
        if self
            .active
            .as_ref()
            .is_none_or(|r| r.key != observation.key)
        {
            self.active = Some(Run {
                key: observation.key.to_owned(),
                point: None,
                credited_ms: 0,
                counted: false,
            });
        }

        let run = self.active.as_mut().expect("observation starts a run");
        let next = ObservationPoint {
            seen: now,
            playing: observation.playing,
            position_ms: if observation.duration_ms == 0 {
                observation.position_ms
            } else {
                observation.position_ms.min(observation.duration_ms)
            },
            duration_ms: observation.duration_ms,
        };
        if let Some(previous) = run.point.as_ref()
            && let Some(elapsed) = now.checked_duration_since(previous.seen)
            && elapsed > Duration::ZERO
            && elapsed <= MAX_GAP
            && previous.playing
            && next.playing
        {
            let wall = elapsed.as_millis() as u32;
            if let Some(delta) = next.position_ms.checked_sub(previous.position_ms) {
                if delta <= wall.saturating_add(POSITION_JITTER_MS) {
                    run.credited_ms = run.credited_ms.saturating_add(delta.min(wall));
                }
            } else if near_natural_repeat(previous, &next, wall) {
                // Treat only a plausible end-to-start playback wrap as a new iteration.
                // Never award the end-to-start discontinuity itself.
                run.credited_ms = 0;
                run.counted = false;
            }
        }
        run.point = Some(next);
        let needed_ms = if observation.duration_ms == 0 {
            PLAY_MS
        } else {
            observation.duration_ms.div_ceil(2).clamp(1, PLAY_MS)
        };
        if run.counted || run.credited_ms < needed_ms {
            return false;
        }
        run.counted = true;
        self.count(observation);
        true
    }

    fn count(&mut self, observation: Observation<'_>) {
        self.sequence = self.sequence.saturating_add(1);
        let title = clean_metadata(observation.title);
        let title = if title.is_empty() {
            "Untitled recording".into()
        } else {
            title
        };
        let artist = clean_metadata(observation.artist);
        if let Some(row) = self
            .counts
            .iter_mut()
            .find(|row| row.key == observation.key)
        {
            row.title = title;
            row.artist = artist;
            row.plays = row.plays.saturating_add(1);
            row.last_sequence = self.sequence;
        } else {
            if self.counts.len() >= MAX_ENTRIES
                && let Some((index, _)) = self
                    .counts
                    .iter()
                    .enumerate()
                    .min_by_key(|(_, row)| (row.plays, row.last_sequence, row.key.as_str()))
            {
                self.counts.swap_remove(index);
            }
            self.counts.push(PlayCount {
                key: observation.key.into(),
                title,
                artist,
                plays: 1,
                last_sequence: self.sequence,
            });
        }
        self.save_error = self.save().err();
    }

    pub fn most_played(&self) -> Vec<&PlayCount> {
        let mut result: Vec<_> = self.counts.iter().collect();
        result.sort_unstable_by(|a, b| {
            b.plays
                .cmp(&a.plays)
                .then_with(|| b.last_sequence.cmp(&a.last_sequence))
                .then_with(|| a.key.cmp(&b.key))
        });
        result
    }

    pub fn recommend(&self, catalog: &[Candidate<'_>], limit: usize) -> Vec<Recommendation> {
        let mut affinity = HashMap::<String, u32>::new();
        let mut listens = HashMap::<&str, u32>::new();
        for row in &self.counts {
            let artist = artist_key(&row.artist);
            if !artist.is_empty() {
                let score = affinity.entry(artist).or_default();
                *score = score.saturating_add(row.plays);
            }
            listens.insert(row.key.as_str(), row.plays);
        }
        let mut seen = HashSet::new();
        let mut ranked: Vec<_> = catalog
            .iter()
            .filter(|entry| valid_key(entry.key) && seen.insert(entry.key))
            .map(|entry| {
                let plays = listens.get(entry.key).copied().unwrap_or_default();
                let interest = affinity
                    .get(&artist_key(entry.artist))
                    .copied()
                    .unwrap_or_default();
                let group = match (plays, interest) {
                    (0, 1..) => 0,
                    (0, 0) => 1,
                    _ => 2,
                };
                (group, interest, plays, entry)
            })
            .collect();
        ranked.sort_unstable_by(|a, b| {
            a.0.cmp(&b.0)
                .then_with(|| b.1.cmp(&a.1))
                .then_with(|| a.2.cmp(&b.2))
                .then_with(|| a.3.title.cmp(b.3.title))
                .then_with(|| a.3.key.cmp(b.3.key))
        });
        ranked
            .into_iter()
            .take(limit)
            .map(|(group, _, _, entry)| {
                let artist = clean_metadata(entry.artist);
                let reason = match group {
                    0 => format!("More from {artist}, based on your local listening"),
                    2 => "From your listening history".to_owned(),
                    _ if listens.is_empty() => "A starting point from the catalog".to_owned(),
                    _ => "Something new from the catalog".to_owned(),
                };
                Recommendation {
                    key: entry.key.into(),
                    title: clean_metadata(entry.title),
                    album: clean_metadata(entry.album),
                    artist,
                    reason,
                }
            })
            .collect()
    }

    /// Clear only the history, never music or the library. The current play starts fresh.
    pub fn clear(&mut self) -> Result<(), String> {
        if let Some(path) = &self.file {
            match fs::remove_file(path) {
                Ok(()) => {}
                Err(error) if error.kind() == io::ErrorKind::NotFound => {}
                Err(_) => return Err("Could not clear private listening history.".into()),
            }
        }
        self.counts.clear();
        self.sequence = 0;
        self.active = None;
        self.save_error = None;
        Ok(())
    }

    fn save(&self) -> Result<(), String> {
        let Some(path) = &self.file else {
            return Ok(());
        };
        let content = serde_json::to_vec(&Saved {
            version: VERSION,
            sequence: self.sequence,
            counts: self.counts.clone(),
        })
        .map_err(|_| "Could not encode private listening history.")?;
        if content.len() > MAX_FILE {
            return Err("The listening history index is too large.".into());
        }
        write_atomic(path, &content)
    }
}

fn valid_key(key: &str) -> bool {
    !key.is_empty()
        && key.len() <= MAX_KEY
        && key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b':'))
}

fn clean_metadata(input: &str) -> String {
    let trimmed = input.trim();
    let lower = trimmed.to_ascii_lowercase();
    if trimmed.starts_with(['/', '\\'])
        || trimmed.starts_with("~/")
        || trimmed
            .as_bytes()
            .get(1..3)
            .is_some_and(|rest| matches!(rest, b":/" | b":\\"))
        || lower.starts_with("file:")
        || lower.starts_with("http://")
        || lower.starts_with("https://")
    {
        return String::new();
    }
    let mut cleaned = String::new();
    for ch in trimmed.chars().filter(|ch| !ch.is_control()) {
        if cleaned.len() + ch.len_utf8() > MAX_METADATA {
            break;
        }
        cleaned.push(ch);
    }
    cleaned.trim().to_owned()
}

fn artist_key(name: &str) -> String {
    clean_metadata(name)
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

fn near_natural_repeat(previous: &ObservationPoint, next: &ObservationPoint, wall: u32) -> bool {
    if previous.duration_ms < 1_000 || previous.duration_ms != next.duration_ms {
        return false;
    }
    let to_end = previous.duration_ms.saturating_sub(previous.position_ms);
    to_end <= MAX_GAP.as_millis() as u32
        && next.position_ms <= MAX_GAP.as_millis() as u32
        && to_end.saturating_add(next.position_ms) <= wall.saturating_add(POSITION_JITTER_MS)
}

fn write_atomic(path: &Path, data: &[u8]) -> Result<(), String> {
    let parent = path
        .parent()
        .ok_or("No private history directory is available.")?;
    fs::create_dir_all(parent).map_err(|_| "Could not create the history directory.")?;
    let mut staging = tempfile::NamedTempFile::new_in(parent)
        .map_err(|_| "Could not create the private history file.")?;
    staging
        .as_file_mut()
        .write_all(data)
        .and_then(|_| staging.as_file().sync_all())
        .map_err(|_| "Could not write private listening history.")?;
    staging
        .persist(path)
        .map_err(|_| "Could not save private listening history.")?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample<'a>(
        key: &'a str,
        title: &'a str,
        artist: &'a str,
        position_ms: u32,
        playing: bool,
        duration_ms: u32,
    ) -> Observation<'a> {
        Observation {
            key,
            title,
            artist,
            playing,
            duration_ms,
            position_ms,
        }
    }

    fn qualify(h: &mut Listening, key: &str, artist: &str, start: Instant) {
        for i in 0..=6 {
            h.observe(
                sample(key, key, artist, i * 1000, true, 12_000),
                start + Duration::from_secs(u64::from(i)),
            );
        }
    }

    #[test]
    fn only_forward_motion_close_to_wall_time_counts() {
        let mut h = Listening::transient();
        let t = Instant::now();
        let mut step = |seconds, position, playing| {
            h.observe(
                sample("track", "A song", "Artist", position, playing, 12_000),
                t + Duration::from_secs(seconds),
            )
        };
        assert!(!step(0, 0, true));
        assert!(!step(1, 1_000, true));
        assert!(!step(2, 10_000, true)); // large seek
        assert!(!step(3, 11_000, false));
        assert!(!step(4, 11_000, false));
        assert!(!step(10, 1_000, true)); // long observation gap and rewind
        for i in 1..=4 {
            assert!(!step(10 + i, 1_000 + 1_000 * i as u32, true));
        }
        assert!(step(15, 6_000, true));
        assert!(!step(16, 7_000, true));
        assert_eq!(h.most_played()[0].plays, 1);
    }

    #[test]
    fn long_or_unknown_recordings_use_thirty_seconds() {
        for duration in [0, 240_000, 60_000] {
            let mut h = Listening::transient();
            let t = Instant::now();
            for i in 0..=35 {
                assert_eq!(
                    h.observe(
                        sample("long", "Long song", "Artist", i * 1_000, true, duration),
                        t + Duration::from_secs(u64::from(i)),
                    ),
                    i == 30
                );
            }
            assert_eq!(h.most_played()[0].plays, 1);
        }
    }

    #[test]
    fn repeat_wrap_creates_one_more_qualified_run_not_a_seek() {
        let mut h = Listening::transient();
        let t = Instant::now();
        let mut step = |seconds, position| {
            h.observe(
                sample("track", "A song", "Artist", position, true, 6_000),
                t + Duration::from_secs(seconds),
            )
        };
        for i in 0..6 {
            assert_eq!(step(i, 1_000 * i as u32), i == 3);
        }
        assert!(!step(6, 0));
        assert!(!step(7, 1_000));
        assert!(!step(8, 2_000));
        assert!(step(9, 3_000));
        assert_eq!(h.most_played()[0].plays, 2);
    }

    #[test]
    fn recommendation_is_deterministic_and_explains_familiar_artist() {
        let mut h = Listening::transient();
        let t = Instant::now();
        qualify(&mut h, "played", "Favorite Artist", t);
        h.break_run();
        qualify(
            &mut h,
            "played",
            "Favorite Artist",
            t + Duration::from_secs(9),
        );
        h.break_run();
        qualify(&mut h, "less", "Other", t + Duration::from_secs(16));
        let catalog = [
            Candidate {
                key: "stranger",
                title: "A new one",
                artist: "Stranger",
                album: "New",
            },
            Candidate {
                key: "played",
                title: "Played",
                artist: "Favorite Artist",
                album: "One",
            },
            Candidate {
                key: "new",
                title: "A favorite's other track",
                artist: " favorite ARTIST ",
                album: "Two",
            },
        ];
        assert_eq!(h.most_played()[0].plays, 2);
        let recs = h.recommend(&catalog, 3);
        assert_eq!(
            recs.iter().map(|r| r.key.as_str()).collect::<Vec<_>>(),
            ["new", "stranger", "played"]
        );
        assert!(recs[0].reason.contains("favorite ARTIST"));
    }

    #[test]
    fn history_round_trips_with_no_paths_and_clear_removes_index() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("listening.json");
        let mut h = Listening::load_at(file.clone()).unwrap();
        let t = Instant::now();
        for i in 0..=4 {
            h.observe(
                sample(
                    "opaque",
                    "/private/file.mp3",
                    "Artist",
                    i * 1_000,
                    true,
                    8_000,
                ),
                t + Duration::from_secs(u64::from(i)),
            );
        }
        for i in 0..=4 {
            h.observe(
                sample(
                    "/private/file.mp3",
                    "Ignored",
                    "Artist",
                    i * 1_000,
                    true,
                    8_000,
                ),
                t + Duration::from_secs(u64::from(10 + i)),
            );
        }
        let written = fs::read_to_string(&file).unwrap();
        assert!(!written.contains("/private"));
        let mut h = Listening::load_at(file.clone()).unwrap();
        assert_eq!(h.most_played()[0].title, "Untitled recording");
        assert_eq!(h.most_played().len(), 1);
        h.clear().unwrap();
        assert!(h.most_played().is_empty());
        assert!(!file.exists());
    }

    #[test]
    fn explicit_break_counts_a_replay_but_seek_flush_keeps_single_run() {
        let mut h = Listening::transient();
        let t = Instant::now();
        qualify(&mut h, "played", "Artist", t);
        h.discontinuity();
        qualify(&mut h, "played", "Artist", t + Duration::from_secs(10));
        assert_eq!(h.most_played()[0].plays, 1);
        h.break_run();
        qualify(&mut h, "played", "Artist", t + Duration::from_secs(20));
        assert_eq!(h.most_played()[0].plays, 2);
    }
}
