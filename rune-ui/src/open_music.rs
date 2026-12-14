//! Deliberately separate from Spotify, server credentials, and the metadata catalog.
use std::{
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    sync::mpsc::{self, Receiver},
};

include!(concat!(env!("OUT_DIR"), "/open_music.rs"));

const FOLDER: &str = "rune-open-music-bwv846-v1";
const NAMES: [&str; 2] = [
    "Prelude in C major, BWV 846.mp3",
    "Fugue in C major, BWV 846.mp3",
];
pub const ARTIST: &str = "Kimiko Ishizaka";
pub const LICENSE_URL: &str = "https://creativecommons.org/licenses/by/3.0/";

pub struct Import {
    pub profile: String,
    pub result: Receiver<Result<Vec<PathBuf>, String>>,
}

pub fn available() -> bool {
    PACK.is_some()
}

pub fn is_sample(path: &Path) -> bool {
    path.parent()
        .and_then(Path::file_name)
        .is_some_and(|name| name == FOLDER)
        && path
            .file_name()
            .and_then(|name| name.to_str())
            .is_some_and(|name| NAMES.contains(&name))
}

pub fn start(root: PathBuf, profile: String, wake: Option<rune::Waker>) -> Result<Import, String> {
    let pack = PACK.ok_or("This build doesn’t include the offline sample recordings.")?;
    let (send, result) = mpsc::channel();
    std::thread::Builder::new()
        .name("open-music-import".into())
        .spawn(move || {
            let _ = send.send(save(&root, pack));
            if let Some(wake) = wake {
                wake();
            }
        })
        .map_err(|_| "Couldn’t start the sample import.".to_owned())?;
    Ok(Import { profile, result })
}

fn save(root: &Path, pack: [&[u8]; 2]) -> Result<Vec<PathBuf>, String> {
    let save_error = |_| "Couldn’t save the sample music in this profile.".to_owned();
    // A fresh profile can be valid before its data directory has been created.
    fs::create_dir_all(root).map_err(save_error)?;
    if !fs::symlink_metadata(root).map_err(save_error)?.is_dir() {
        return Err("Private storage isn’t a real directory.".into());
    }
    let root = root.canonicalize().map_err(save_error)?;
    if !root.is_dir() {
        return Err("Private storage isn’t a directory.".into());
    }
    let folder = root.join(FOLDER);
    match fs::create_dir(&folder) {
        Ok(()) => {}
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => {}
        Err(e) => return Err(save_error(e)),
    }
    if !fs::symlink_metadata(&folder).map_err(save_error)?.is_dir()
        || folder.canonicalize().map_err(save_error)? != folder
    {
        return Err("The sample folder is not a private profile directory.".into());
    }
    let mut paths = Vec::with_capacity(NAMES.len());
    for (name, audio) in NAMES.into_iter().zip(pack) {
        let target = folder.join(name);
        match fs::symlink_metadata(&target) {
            Ok(meta) if meta.is_file() && meta.len() == audio.len() as u64 => {
                let mut existing = Vec::with_capacity(audio.len());
                fs::File::open(&target)
                    .map_err(save_error)?
                    .take(audio.len() as u64 + 1)
                    .read_to_end(&mut existing)
                    .map_err(save_error)?;
                if existing != audio {
                    return Err(
                        "A different file already uses a sample name. It was not replaced.".into(),
                    );
                }
            }
            Ok(_) => {
                return Err(
                    "A different file already uses a sample name. It was not replaced.".into(),
                );
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let mut file = tempfile::NamedTempFile::new_in(&folder).map_err(save_error)?;
                file.write_all(audio).map_err(save_error)?;
                file.persist_noclobber(&target)
                    .map_err(|e| save_error(e.error))?;
            }
            Err(e) => return Err(save_error(e)),
        }
        paths.push(target);
    }
    Ok(paths)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_are_idempotent_isolated_and_never_replaced() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let bytes = [b"ID3demo prelude".as_slice(), b"ID3demo fugue".as_slice()];
        let new_profile = a.path().join("brand-new-profile");
        let first = save(&new_profile, bytes).unwrap();
        assert_eq!(save(&new_profile, bytes).unwrap(), first);
        assert_ne!(save(b.path(), bytes).unwrap(), first);
        assert!(first.iter().all(|path| is_sample(path)));
        fs::write(&first[0], b"someone else's file").unwrap();
        assert!(save(&new_profile, bytes).is_err());
        assert_eq!(fs::read(&first[0]).unwrap(), b"someone else's file");
    }

    #[test]
    fn bundled_music_decodes_to_non_silent_real_audio_when_present() {
        if let Some(pack) = PACK {
            use rodio::{Decoder, Source};
            use std::time::Duration;
            for (audio, min_len) in pack.into_iter().zip([160, 114]) {
                let decoder = Decoder::try_from(std::io::Cursor::new(audio)).unwrap();
                assert_eq!(decoder.sample_rate(), 44_100);
                assert!(decoder.total_duration().unwrap() > Duration::from_secs(min_len));
                assert!(decoder.take(44_100 * 4).any(|sample| sample.abs() > 0.015));
            }
        }
    }
}
