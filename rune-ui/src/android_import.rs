use crate::state::State;
use rune::{FileDialogOptions, FileHandle, Tx};
use std::{
    fs,
    io::{self, Read, Write},
    path::PathBuf,
    sync::mpsc,
    thread,
};
use tempfile::TempDir;

const LIMIT: u64 = 256 * 1024 * 1024;
pub struct Import(mpsc::Receiver<Result<(TempDir, PathBuf), &'static str>>);

pub fn pick(s: &mut State, tx: &mut Tx) {
    if s.android_import.is_some() {
        return;
    }
    tx.pick_file(
        FileDialogOptions {
            title: "Choose MP3 or FLAC".into(),
            filters: vec![("Audio".into(), vec!["mp3".into(), "flac".into()])],
            ..Default::default()
        },
        |s: &mut State, answer, tx| {
            let handle = match answer {
                Ok(Some(handle)) => handle,
                Ok(None) => return,
                Err(_) => {
                    s.library_status = "Couldn’t open Android’s file picker.".into();
                    return;
                }
            };
            let Some(root) = s.profiles.active().root() else {
                s.library_status = "Private library storage isn’t available.".into();
                return;
            };
            let (send, receive) = mpsc::sync_channel(1);
            if thread::Builder::new()
                .name("audio-import".into())
                .spawn(move || {
                    let _ = send.send(copy(handle, root));
                })
                .is_err()
            {
                s.library_status = "Couldn’t start the import.".into();
                return;
            }
            s.android_import = Some(Import(receive));
            s.library_status = "Copying the audio into your private library…".into();
            tx.wake_after(std::time::Duration::from_millis(80));
        },
    );
}

fn copy(handle: FileHandle, root: PathBuf) -> Result<(TempDir, PathBuf), &'static str> {
    let name = handle.name();
    let extension = name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase());
    if !matches!(extension.as_deref(), Some("mp3" | "flac")) {
        return Err("Choose a file ending in .mp3 or .flac.");
    }
    if name.len() > 220 || name.contains(['/', '\\']) || name.chars().any(char::is_control) {
        return Err("This file name isn’t supported.");
    }
    if handle.size().is_some_and(|size| size > LIMIT) {
        return Err("Choose an audio file under 256 MiB.");
    }
    let base = root.join("imports");
    let error = "Couldn’t copy the audio to this device.";
    fs::create_dir_all(&base).map_err(|_| error)?;
    let tmp = tempfile::Builder::new()
        .prefix("audio-")
        .tempdir_in(base)
        .map_err(|_| error)?;
    let path = tmp.path().join(name);
    let mut input = handle
        .reader()
        .map_err(|_| "Couldn’t read the selected file.")?
        .take(LIMIT + 1);
    let mut output = fs::OpenOptions::new()
        .write(true)
        .create_new(true)
        .open(&path)
        .map_err(|_| error)?;
    let length = io::copy(&mut input, &mut output).map_err(|_| error)?;
    if length == 0 || length > LIMIT {
        return Err("Choose a nonempty audio file under 256 MiB.");
    }
    output.flush().map_err(|_| error)?;
    Ok((tmp, path))
}

pub fn poll(s: &mut State) -> bool {
    let Some(work) = &s.android_import else {
        return false;
    };
    let reply = match work.0.try_recv() {
        Ok(reply) => reply,
        Err(mpsc::TryRecvError::Empty) => return false,
        Err(mpsc::TryRecvError::Disconnected) => Err("The audio import did not finish."),
    };
    s.android_import = None;
    match reply {
        Ok((dir, path)) => {
            if s.library.add(&path).is_ok() {
                let _ = dir.keep();
                s.library_status = "Copied to your library for offline playback.".into();
                s.play_local(path);
            } else {
                s.library_status = "Couldn’t save the imported audio to your library.".into();
            }
        }
        Err(error) => s.library_status = error.into(),
    }
    true
}
