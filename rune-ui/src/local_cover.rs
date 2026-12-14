//! Optional, local-only cover art for audio the listener has already linked or opened.

use rune::{ImageLimits, Pixels, raster_rgba_cover};
use std::{
    collections::VecDeque,
    fs::{self, File, Metadata},
    io::Read,
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver, TryRecvError},
    thread,
    time::{Duration, Instant},
};

const CANDIDATES: [&str; 5] = [
    "cover.jpg",
    "cover.jpeg",
    "cover.png",
    "folder.jpg",
    "folder.png",
];
const MAX_BYTES: u64 = 2 * 1024 * 1024;
const MAX_SOURCE_SIDE: u32 = 2048;
const COVER_SIDE: u32 = 256;
const CACHE_CAPACITY: usize = 12;
const QUEUE_CAPACITY: usize = 4;
const MISS_TTL: Duration = Duration::from_secs(25);

#[derive(Default)]
pub struct LocalCovers {
    files: VecDeque<Pending>,
    cache: VecDeque<Cached>,
    worker: Option<Worker>,
}

struct Pending {
    directory: PathBuf,
    audio: PathBuf,
}

struct Cached {
    directory: PathBuf,
    pixels: Option<Pixels>,
    checked_at: Instant,
}

struct Worker {
    directory: PathBuf,
    result: Receiver<Option<Vec<u8>>>,
}

impl LocalCovers {
    /// Enqueue an already user-selected, local audio file. No disk I/O happens here.
    pub fn request(&mut self, audio: &Path) {
        let Some(directory) = directory_of(audio) else {
            return;
        };
        if let Some(index) = self.cache.iter().position(|hit| hit.directory == directory) {
            let hit = self.cache.remove(index).expect("known index");
            if hit.pixels.is_some() || hit.checked_at.elapsed() < MISS_TTL {
                self.cache.push_back(hit);
                return;
            }
        }
        if self
            .worker
            .as_ref()
            .is_some_and(|active| active.directory == directory)
            || self.files.iter().any(|file| file.directory == directory)
        {
            return;
        }
        if self.files.len() >= QUEUE_CAPACITY {
            self.files.pop_front();
        }
        self.files.push_back(Pending {
            directory: directory.to_owned(),
            audio: audio.to_owned(),
        });
        self.start_next();
    }

    /// Whether the caller should keep scheduling polls.
    pub fn pending(&self) -> bool {
        self.worker.is_some() || !self.files.is_empty()
    }

    /// Apply a completed decode on the UI thread. This never waits for the worker.
    pub fn poll(&mut self) -> bool {
        let Some(worker) = &self.worker else {
            self.start_next();
            return false;
        };
        let bytes = match worker.result.try_recv() {
            Ok(bytes) => bytes,
            Err(TryRecvError::Empty) => return false,
            Err(TryRecvError::Disconnected) => None,
        };
        let worker = self.worker.take().expect("active worker");
        let pixels = bytes.map(|bytes| {
            let pixels = Pixels::new();
            pixels.replace(COVER_SIDE, COVER_SIDE, bytes);
            pixels
        });
        self.remember(worker.directory, pixels);
        self.start_next();
        true
    }

    /// Return cached folder artwork for this file without accessing disk.
    pub fn get(&self, audio: &Path) -> Option<&Pixels> {
        let directory = directory_of(audio)?;
        self.cache
            .iter()
            .find(|hit| hit.directory == directory)
            .and_then(|hit| hit.pixels.as_ref())
    }

    fn start_next(&mut self) {
        while self.worker.is_none() {
            let Some(Pending { directory, audio }) = self.files.pop_front() else {
                return;
            };
            let (tx, result) = mpsc::sync_channel(1);
            match thread::Builder::new()
                .name("rune-local-cover".into())
                .spawn(move || {
                    let _ = tx.send(read_cover(&audio));
                }) {
                Ok(_) => self.worker = Some(Worker { directory, result }),
                Err(_) => self.remember(directory, None),
            }
        }
    }

    fn remember(&mut self, directory: PathBuf, pixels: Option<Pixels>) {
        if self.cache.len() >= CACHE_CAPACITY {
            self.cache.pop_front();
        }
        self.cache.push_back(Cached {
            directory,
            pixels,
            checked_at: Instant::now(),
        });
    }
}

fn directory_of(audio: &Path) -> Option<&Path> {
    let extension = audio.extension()?.to_str()?;
    if !extension.eq_ignore_ascii_case("flac") && !extension.eq_ignore_ascii_case("mp3") {
        return None;
    }
    let dir = audio.parent()?;
    Some(if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    })
}

fn read_cover(audio: &Path) -> Option<Vec<u8>> {
    // Never treat a directory or a final-component symlink as an opened song. Resolve only
    // the already selected parent directory; every candidate is fixed and has no path separators.
    if !fs::symlink_metadata(audio).ok()?.is_file() {
        return None;
    }
    let directory = directory_of(audio)?.canonicalize().ok()?;
    let limits = ImageLimits::new()
        .with_max_side(MAX_SOURCE_SIDE)
        .with_max_pixels(u64::from(MAX_SOURCE_SIDE) * u64::from(MAX_SOURCE_SIDE))
        .with_max_alloc(16 * 1024 * 1024);
    CANDIDATES.into_iter().find_map(|name| {
        let candidate = directory.join(name);
        let bytes = read_regular_image(&candidate)?;
        // Explicitly admit only PNG and JPEG, irrespective of suffix or a mislabeled local file.
        if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") && !bytes.starts_with(&[0xff, 0xd8, 0xff]) {
            return None;
        }
        raster_rgba_cover(&bytes, COVER_SIDE, limits).ok()
    })
}

fn read_regular_image(candidate: &Path) -> Option<Vec<u8>> {
    let before = fs::symlink_metadata(candidate).ok()?;
    if !before.is_file()
        || before.len() == 0
        || before.len() > MAX_BYTES
        || candidate.canonicalize().ok()? != candidate
    {
        return None;
    }
    let file = File::open(candidate).ok()?;
    let actual = file.metadata().ok()?;
    let after = fs::symlink_metadata(candidate).ok()?;
    if !actual.is_file()
        || !after.is_file()
        || actual.len() > MAX_BYTES
        || after.len() != actual.len()
        || !same_file(&before, &actual)
        || !same_file(&after, &actual)
        || candidate.canonicalize().ok()? != candidate
    {
        return None;
    }
    let mut bytes = Vec::with_capacity(actual.len() as usize);
    file.take(MAX_BYTES + 1).read_to_end(&mut bytes).ok()?;
    (bytes.len() as u64 <= MAX_BYTES).then_some(bytes)
}

#[cfg(unix)]
fn same_file(first: &Metadata, second: &Metadata) -> bool {
    use std::os::unix::fs::MetadataExt;
    first.dev() == second.dev() && first.ino() == second.ino()
}

#[cfg(not(unix))]
fn same_file(first: &Metadata, second: &Metadata) -> bool {
    first.len() == second.len() && first.modified().ok() == second.modified().ok()
}

#[cfg(test)]
mod tests {
    use super::*;

    // A generated opaque 1 × 1 RGBA red PNG, not third-party or official artwork.
    const PNG: &[u8] = &[
        137, 80, 78, 71, 13, 10, 26, 10, 0, 0, 0, 13, 73, 72, 68, 82, 0, 0, 0, 1, 0, 0, 0, 1, 8, 6,
        0, 0, 0, 31, 21, 196, 137, 0, 0, 0, 13, 73, 68, 65, 84, 120, 156, 99, 248, 207, 192, 240,
        31, 0, 5, 0, 1, 255, 137, 153, 61, 29, 0, 0, 0, 0, 73, 69, 78, 68, 174, 66, 96, 130,
    ];

    #[test]
    fn bounded_worker_loads_cover_and_reuses_folder_pixels() {
        let tmp = tempfile::tempdir().unwrap();
        let audio = tmp.path().join("music.flac");
        fs::write(&audio, b"fixture").unwrap();
        fs::write(tmp.path().join("cover.png"), PNG).unwrap();
        let mut covers = LocalCovers::default();
        covers.request(&audio);
        let deadline = Instant::now() + Duration::from_secs(2);
        while covers.pending() && Instant::now() < deadline {
            covers.poll();
            thread::sleep(Duration::from_millis(3));
        }
        assert!(!covers.pending());
        let next_audio = tmp.path().join("next.mp3");
        let pixels = covers.get(&next_audio).unwrap();
        assert!(
            pixels
                .with_rgba(|w, h, bytes| {
                    (w, h) == (COVER_SIDE, COVER_SIDE) && bytes[..4] == [255, 0, 0, 255]
                })
                .unwrap()
        );
    }

    #[test]
    fn ignores_arbitrary_or_oversized_files() {
        let tmp = tempfile::tempdir().unwrap();
        let audio = tmp.path().join("music.mp3");
        fs::write(&audio, b"fixture").unwrap();
        fs::write(tmp.path().join("artwork.png"), PNG).unwrap();
        fs::write(tmp.path().join("folder.png"), b"<svg/>").unwrap();
        let oversized = File::create(tmp.path().join("cover.png")).unwrap();
        oversized.set_len(MAX_BYTES + 1).unwrap();
        assert!(read_cover(&audio).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn ignores_symbolic_link_cover_and_audio() {
        use std::os::unix::fs::symlink;
        let first = tempfile::tempdir().unwrap();
        let second = tempfile::tempdir().unwrap();
        let audio = first.path().join("music.mp3");
        let art = second.path().join("cover.png");
        fs::write(&audio, b"fixture").unwrap();
        fs::write(&art, PNG).unwrap();
        symlink(&art, first.path().join("folder.png")).unwrap();
        symlink(&audio, second.path().join("symlink.mp3")).unwrap();
        assert!(read_cover(&audio).is_none());
        assert!(read_cover(&second.path().join("symlink.mp3")).is_none());
    }
}
