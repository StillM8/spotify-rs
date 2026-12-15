//! Local-only queue session and explicit profile-scoped persistence.
//! Restore loads a selected occurrence and position; it never enables playback.

use crate::queue_order::{Direction, MAX_OCCURRENCES, Plan, QueueOrder, Selection, StoredOrder};
use serde::{Deserialize, Serialize};
use std::{
    fs::{self, File, OpenOptions},
    io::{self, Read, Write},
    path::{Component, Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
};

const VERSION: u32 = 1;
const ENTRY_LIMIT: usize = 4096;
const BYTE_LIMIT: usize = 2 * 1024 * 1024;
const NAME: &str = "local-queue.json";
static TEMP: AtomicU64 = AtomicU64::new(0);

#[derive(Clone, Debug)]
pub struct QueueSession {
    paths: Arc<[PathBuf]>,
    order: QueueOrder,
    position_ms: u32,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct DiskOrder {
    seed: u64,
    shuffle: bool,
    cycle: i64,
    slot: usize,
    ordering: Vec<usize>,
}
#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct DiskQueue<P> {
    version: u32,
    paths: P,
    order: DiskOrder,
    position_ms: u32,
}

impl QueueSession {
    pub fn new(
        paths: Vec<PathBuf>,
        selected: Option<usize>,
        shuffle: bool,
        seed: u64,
    ) -> Option<Self> {
        let order = QueueOrder::new(paths.len(), selected, shuffle, seed)?;
        if !paths.iter().all(|p| valid_path(p)) {
            return None;
        }
        Some(Self {
            paths: paths.into(),
            order,
            position_ms: 0,
        })
    }

    pub fn paths(&self) -> &[PathBuf] {
        &self.paths
    }
    pub fn current(&self) -> Option<Selection> {
        self.order.current()
    }
    pub fn path(&self, selection: Selection) -> Option<&Path> {
        self.paths.get(selection.slot).map(PathBuf::as_path)
    }
    pub fn position_ms(&self) -> u32 {
        self.position_ms
    }
    pub fn shuffle(&self) -> bool {
        self.order.shuffle()
    }
    pub fn set_shuffle(&mut self, enabled: bool) -> bool {
        self.order.set_shuffle(enabled)
    }
    pub fn start_plan(&self) -> Plan {
        self.order.start_plan()
    }
    pub fn plan(&self, direction: Direction, wrap: bool, replay_single: bool) -> Plan {
        self.order.plan(direction, wrap, replay_single)
    }
    pub fn commit(&mut self, plan: &Plan, selection: Selection) -> bool {
        if !self.order.commit(plan, selection) {
            return false;
        }
        self.position_ms = 0;
        true
    }

    /// Only the active profile's known local-library bookmarks may be loaded.
    /// Keep absent media entries when they are still present in the index so slot
    /// identity is preserved. Do not consult the network or open the audio here.
    pub fn load_in(
        root: &Path,
        mut allowed: impl FnMut(&Path) -> bool,
    ) -> Result<Option<Self>, String> {
        let path = root.join(NAME);
        let meta = match fs::symlink_metadata(root) {
            Ok(meta) if meta.is_dir() => fs::symlink_metadata(&path),
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            _ => return Err("The local queue profile directory is unavailable.".into()),
        };
        match meta {
            Ok(meta) if meta.is_file() && meta.len() <= BYTE_LIMIT as u64 => {}
            Err(err) if err.kind() == io::ErrorKind::NotFound => return Ok(None),
            _ => return Err("The local queue file is not a supported regular file.".into()),
        }
        let mut bytes = Vec::new();
        File::open(&path)
            .and_then(|f| f.take(BYTE_LIMIT as u64 + 1).read_to_end(&mut bytes))
            .map_err(|_| "Couldn’t read the local queue.")?;
        if bytes.len() > BYTE_LIMIT {
            return Err("The local queue is too large.".into());
        }
        let disk: DiskQueue<Vec<PathBuf>> =
            serde_json::from_slice(&bytes).map_err(|_| "The local queue is invalid.")?;
        if disk.version != VERSION
            || disk.paths.len() > MAX_OCCURRENCES
            || disk.paths.iter().any(|p| !valid_path(p) || !allowed(p))
        {
            return Err("The local queue refers to unsupported entries or paths outside this profile’s library.".into());
        }
        let d = disk.order;
        let order = QueueOrder::restore(
            StoredOrder {
                seed: d.seed,
                shuffle: d.shuffle,
                current: Selection {
                    cycle: d.cycle,
                    slot: d.slot,
                },
                order: d.ordering,
            },
            disk.paths.len(),
        )
        .ok_or("The local queue order is invalid.")?;
        Ok(Some(Self {
            paths: disk.paths.into(),
            order,
            position_ms: disk.position_ms,
        }))
    }

    /// Save only local references and a cursor. Callers clamp position from the
    /// actual player, and decide when to checkpoint rather than write per tick.
    pub fn save_in(&self, root: &Path, position_ms: u32) -> Result<(), String> {
        let order = self
            .order
            .stored()
            .ok_or("There is no selected local queue item to save.")?;
        let disk = DiskQueue {
            version: VERSION,
            paths: self.paths(),
            order: DiskOrder {
                seed: order.seed,
                shuffle: order.shuffle,
                cycle: order.current.cycle,
                slot: order.current.slot,
                ordering: order.order,
            },
            position_ms,
        };
        let bytes = serde_json::to_vec(&disk).map_err(|_| "Couldn’t encode the local queue.")?;
        if bytes.len() > BYTE_LIMIT {
            return Err("The local queue is too large.".into());
        }
        if let Err(err) = fs::symlink_metadata(root) {
            if err.kind() != io::ErrorKind::NotFound {
                return Err("The local queue profile directory is unavailable.".into());
            }
            fs::create_dir_all(root).map_err(|_| "Couldn’t create the local queue directory.")?;
        }
        if !fs::symlink_metadata(root).is_ok_and(|m| m.is_dir()) {
            return Err("The local queue profile directory is unavailable.".into());
        }
        let path = root.join(NAME);
        if !safe_target(&path) {
            return Err("The local queue file is not a regular file.".into());
        }
        for _ in 0..16 {
            let id = TEMP.fetch_add(1, Ordering::Relaxed);
            let temporary = root.join(format!(".local-queue.{}.{id}.tmp", std::process::id()));
            let mut options = OpenOptions::new();
            options.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = match options.open(&temporary) {
                Ok(f) => f,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(_) => return Err("Couldn’t open the temporary local queue file.".into()),
            };
            let written = file.write_all(&bytes).and_then(|()| file.sync_all());
            drop(file);
            if written.is_ok() && safe_target(&path) && fs::rename(&temporary, &path).is_ok() {
                #[cfg(unix)]
                {
                    let _ = File::open(root).and_then(|f| f.sync_all());
                }
                return Ok(());
            }
            let _ = fs::remove_file(&temporary);
            return Err("Couldn’t replace the local queue file.".into());
        }
        Err("Couldn’t create a unique temporary local queue file.".into())
    }
}

fn safe_target(path: &Path) -> bool {
    match fs::symlink_metadata(path) {
        Ok(meta) => meta.is_file(),
        Err(e) => e.kind() == io::ErrorKind::NotFound,
    }
}

fn valid_path(path: &Path) -> bool {
    path.is_absolute()
        && !path
            .components()
            .any(|c| matches!(c, Component::ParentDir | Component::CurDir))
        && path
            .to_str()
            .is_some_and(|s| s.len() <= ENTRY_LIMIT && !s.contains('\0'))
        && path
            .extension()
            .and_then(|ext| ext.to_str())
            .is_some_and(|ext| ext.eq_ignore_ascii_case("mp3") || ext.eq_ignore_ascii_case("flac"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn path(root: &Path, name: &str) -> PathBuf {
        root.join(name)
    }

    #[test]
    fn two_profiles_restore_independent_duplicate_occurrences_and_positions() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let a = path(root, "A.flac");
        let b = path(root, "B.mp3");
        let files = vec![a.clone(), b.clone(), a.clone()];
        let one = QueueSession::new(files.clone(), Some(2), false, 1).unwrap();
        let two = QueueSession::new(files.clone(), Some(0), false, 2).unwrap();
        one.save_in(&root.join("profile1"), 720).unwrap();
        two.save_in(&root.join("profile2"), 31).unwrap();
        let loaded = QueueSession::load_in(&root.join("profile1"), |p| p == a || p == b)
            .unwrap()
            .unwrap();
        assert_eq!(loaded.paths(), files);
        assert_eq!(loaded.current().unwrap().slot, 2);
        assert_eq!(loaded.position_ms(), 720);
        assert_eq!(
            loaded.plan(Direction::Previous, false, false).candidates()[0].slot,
            1
        );
        let other = QueueSession::load_in(&root.join("profile2"), |_| true)
            .unwrap()
            .unwrap();
        assert_eq!(other.current().unwrap().slot, 0);
        assert_eq!(other.position_ms(), 31);
        assert!(QueueSession::load_in(&root.join("profile1"), |p| p == a).is_err());
    }

    #[test]
    fn replaces_snapshot_under_same_profile_and_rejects_invalid_input() {
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        assert!(QueueSession::load_in(root, |_| true).unwrap().is_none());
        let p = path(root, "one.flac");
        let q = QueueSession::new(vec![p], Some(0), true, 5).unwrap();
        q.save_in(root, 1).unwrap();
        q.save_in(root, 2).unwrap();
        let restored = QueueSession::load_in(root, |_| true).unwrap().unwrap();
        assert_eq!(restored.position_ms(), 2);
        assert!(restored.shuffle());
        assert!(QueueSession::new(vec!["relative.mp3".into()], Some(0), true, 5).is_none());
        fs::write(root.join(NAME), vec![0; BYTE_LIMIT + 1]).unwrap();
        assert!(QueueSession::load_in(root, |_| true).is_err());
    }

    #[cfg(unix)]
    #[test]
    fn private_permissions_and_no_symlink_reads_or_overwrite() {
        use std::os::unix::fs::{PermissionsExt, symlink};
        let directory = tempfile::tempdir().unwrap();
        let root = directory.path();
        let q = QueueSession::new(vec![path(root, "a.mp3")], Some(0), false, 3).unwrap();
        q.save_in(root, 0).unwrap();
        let disk = root.join(NAME);
        assert_eq!(
            fs::metadata(&disk).unwrap().permissions().mode() & 0o777,
            0o600
        );
        fs::rename(&disk, root.join("protected.json")).unwrap();
        symlink("protected.json", disk).unwrap();
        assert!(q.save_in(root, 1).is_err());
        assert!(QueueSession::load_in(root, |_| true).is_err());
    }
}
