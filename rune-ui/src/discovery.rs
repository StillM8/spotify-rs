//! Local orchestration for the catalog, playback links, listening history and share files.
use crate::{
    catalog::{Catalog, Match, Recording},
    catalog_links::CatalogLinks,
    listening::{Listening, Observation},
    playlist_share::PlaylistManifest,
    state::{Page, State},
};
use rune::TextEdit;
use std::{
    collections::HashMap,
    fs,
    io::{Read, Write},
    path::{Path, PathBuf},
    time::Instant,
};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum CatalogTab {
    #[default]
    Recordings,
    Albums,
    Artists,
    Listening,
    Share,
}

pub struct Discovery {
    pub catalog: Catalog,
    pub links: CatalogLinks,
    link_keys: HashMap<String, String>,
    pub listens: Listening,
    pub playlist: PlaylistManifest,
    pub tab: CatalogTab,
    pub query: TextEdit,
    pub import_path: TextEdit,
    pub playlist_path: TextEdit,
    pub playlist_title: TextEdit,
    pub playlist_group: TextEdit,
    pub selected: Option<String>,
    pub group: Option<(CatalogTab, String)>,
    album_artist_scope: Option<String>,
    pub notice: String,
    pub show_catalog_file: bool,
    pub tracking: bool,
    tracking_path: Option<PathBuf>,
    pub confirm_clear: bool,
}

impl Default for Discovery {
    fn default() -> Self {
        let (catalog, notice) = match Catalog::bundled() {
            Ok(catalog) => (catalog, String::new()),
            Err(err) => (Catalog::default(), err),
        };
        let link_keys = catalog
            .entries()
            .iter()
            .map(|r| (recording_link_key(r), r.id.clone()))
            .collect();
        Self {
            catalog,
            link_keys,
            links: CatalogLinks::transient(),
            listens: Listening::transient(),
            playlist: PlaylistManifest::default(),
            tab: CatalogTab::Recordings,
            query: TextEdit::new(""),
            import_path: TextEdit::new(""),
            playlist_path: TextEdit::new(""),
            playlist_title: TextEdit::new("Listening together"),
            playlist_group: TextEdit::new(""),
            selected: None,
            group: None,
            album_artist_scope: None,
            notice,
            show_catalog_file: false,
            tracking: false,
            tracking_path: None,
            confirm_clear: false,
        }
    }
}

fn tracking_enabled(path: &Path) -> bool {
    if !fs::symlink_metadata(path).is_ok_and(|meta| meta.is_file() && meta.len() == 1) {
        return false;
    }
    let mut bytes = Vec::with_capacity(2);
    fs::File::open(path)
        .and_then(|file| file.take(2).read_to_end(&mut bytes))
        .is_ok()
        && bytes == b"1"
}

fn save_tracking_marker(path: &Path) -> std::io::Result<()> {
    let parent = path.parent().ok_or(std::io::ErrorKind::InvalidInput)?;
    fs::create_dir_all(parent)?;
    let mut file = tempfile::NamedTempFile::new_in(parent)?;
    file.write_all(b"1")?;
    file.as_file().sync_all()?;
    file.persist(path).map_err(|err| err.error)?;
    Ok(())
}

impl Discovery {
    pub fn load_private(&mut self) {
        if let Some(dir) = dirs::data_local_dir() {
            self.load_private_in(&dir.join("spotify-rs"));
        }
    }

    /// Switch the private storage scope without retaining the previous profile's records.
    pub fn load_private_in(&mut self, root: &Path) {
        self.links = CatalogLinks::transient();
        self.listens = Listening::transient();
        self.tracking = false;
        self.tracking_path = None;
        self.confirm_clear = false;
        self.notice.clear();
        match CatalogLinks::load_in(root) {
            Ok(links) => self.links = links,
            Err(err) => self.notice = err,
        }
        match Listening::load_in(root) {
            Ok(history) => {
                self.listens = history;
                let path = root.join("listen-on-this-device");
                self.tracking = tracking_enabled(&path);
                self.tracking_path = Some(path);
            }
            Err(err) => self.notice = err,
        }
    }

    pub fn seed_insights(&mut self) {
        let origin = Instant::now();
        for (run, id) in [
            "demo-glass-tide",
            "demo-faint-transmitter",
            "demo-glass-tide",
        ]
        .iter()
        .enumerate()
        {
            let Some(recording) = self.catalog.get(id) else {
                continue;
            };
            let key = recording_link_key(recording);
            self.listens.break_run();
            for second in 0..=35 {
                self.listens.observe(
                    Observation {
                        key: &key,
                        title: &recording.title,
                        artist: &recording.artist,
                        playing: true,
                        position_ms: second * 1000,
                        duration_ms: 185_000,
                    },
                    origin + std::time::Duration::from_secs(run as u64 * 40 + u64::from(second)),
                );
            }
        }
    }

    pub fn tab(&mut self, tab: CatalogTab) {
        self.tab = tab;
        self.group = None;
        self.album_artist_scope = None;
        self.selected = None;
        self.confirm_clear = false;
        self.notice.clear();
    }

    pub fn choose(&mut self, id: String) {
        self.tab(CatalogTab::Recordings);
        self.selected = Some(id);
    }

    pub fn group(&mut self, kind: CatalogTab, name: String) {
        self.tab(CatalogTab::Recordings);
        self.query = TextEdit::new("");
        self.group = Some((kind, name));
    }

    /// Album links in an artist's discography cannot pull in another artist's
    /// similarly named album from a legacy snapshot without release IDs.
    pub fn group_artist_album(&mut self, artist: String, album: String) {
        self.group(CatalogTab::Albums, album);
        self.album_artist_scope = Some(artist);
    }

    pub fn entries(&self) -> Vec<&Recording> {
        self.catalog
            .search(&self.query.text)
            .into_iter()
            .filter(|r| {
                self.group.as_ref().is_none_or(|(kind, name)| {
                    if *kind == CatalogTab::Albums {
                        &r.album == name
                            && self
                                .album_artist_scope
                                .as_ref()
                                .is_none_or(|a| &r.artist == a)
                    } else {
                        &r.artist == name
                    }
                })
            })
            .collect()
    }

    pub fn import_catalog(&mut self) {
        match Catalog::load(Path::new(self.import_path.text.trim())) {
            Ok(catalog) => self.use_catalog(catalog),
            Err(err) => self.notice = err,
        }
    }

    pub fn use_bundled(&mut self) {
        match Catalog::bundled() {
            Ok(catalog) => self.use_catalog(catalog),
            Err(err) => self.notice = err,
        }
    }

    fn use_catalog(&mut self, catalog: Catalog) {
        self.tab(CatalogTab::Recordings);
        self.query = TextEdit::new("");
        self.notice = format!(
            "Loaded {} metadata records. No audio was imported.",
            catalog.entries().len()
        );
        self.link_keys = catalog
            .entries()
            .iter()
            .map(|r| (recording_link_key(r), r.id.clone()))
            .collect();
        self.catalog = catalog;
    }

    pub fn linked_path(&self, id: &str) -> Option<&Path> {
        let key = recording_link_key(self.catalog.get(id)?);
        self.links.get(&key)
    }

    pub fn unlink(&mut self, id: &str) -> Result<bool, String> {
        let key = recording_link_key(
            self.catalog
                .get(id)
                .ok_or("Recording is no longer in this catalog.")?,
        );
        self.links.remove(&key)
    }

    fn linked_id(&self, path: &Path) -> Option<&str> {
        self.link_keys
            .get(self.links.id_for_path(path)?)
            .map(String::as_str)
    }

    pub fn recording_for_link_key(&self, key: &str) -> Option<&Recording> {
        self.link_keys.get(key).and_then(|id| self.catalog.get(id))
    }

    pub fn add_share(&mut self, id: &str) {
        if let Some(r) = self.catalog.get(id) {
            self.notice = match self.playlist.push_with_ids(
                id,
                Some(&r.title),
                Some(&r.artist),
                r.mbid.as_deref(),
                r.isrc.as_deref(),
            ) {
                Ok(true) => "Added a recording reference to your share list.".into(),
                Ok(false) => "That recording is already in the share list.".into(),
                Err(err) => err,
            };
        }
    }

    pub fn export_share(&mut self) {
        if self.playlist.entries().is_empty() {
            self.notice = "Add at least one recording to your share list.".into();
            return;
        }
        let path = self.playlist_path.text.trim();
        if path.is_empty() {
            self.notice = "Choose a new .json file path first.".into();
            return;
        }
        let group = self.playlist_group.text.trim();
        let result = self
            .playlist
            .set_labels(
                self.playlist_title.text.trim(),
                (!group.is_empty()).then_some(group),
            )
            .and_then(|_| self.playlist.export_file(Path::new(path)));
        self.notice = match result {
            Ok(()) => {
                "Saved the playlist file. Send it to your group using any app you choose.".into()
            }
            Err(err) => err,
        };
    }

    pub fn import_share(&mut self) {
        match PlaylistManifest::read_file(Path::new(self.playlist_path.text.trim())) {
            Ok(manifest) => {
                self.playlist_title = TextEdit::new(manifest.title());
                self.playlist_group = TextEdit::new(manifest.group().unwrap_or_default());
                self.notice = format!(
                    "Opened {} recording references. No music files were imported.",
                    manifest.entries().len()
                );
                self.playlist = manifest;
            }
            Err(err) => self.notice = err,
        }
    }

    pub fn toggle_tracking(&mut self) {
        let enable = !self.tracking;
        let Some(path) = self.tracking_path.as_deref() else {
            self.notice = "This device does not have a local app data folder.".into();
            return;
        };
        let result = if enable {
            save_tracking_marker(path)
        } else {
            match fs::remove_file(path) {
                Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(()),
                other => other,
            }
        };
        if result.is_err() {
            self.notice = "Couldn’t save your tracking preference.".into();
            return;
        }
        self.tracking = enable;
        self.listens.break_run();
        self.notice = if enable {
            "Play counts are now kept on this device only.".into()
        } else {
            "Play counting is off. Existing history stays on this device until you clear it.".into()
        };
    }

    pub fn clear_history(&mut self) {
        if !self.confirm_clear {
            self.confirm_clear = true;
            return;
        }
        self.confirm_clear = false;
        self.notice = match self.listens.clear() {
            Ok(()) => "Local listening history cleared.".into(),
            Err(err) => err,
        };
    }
}

// A slug alone isn't global across independently edited catalogs. Bind the local path
// to recording evidence so another catalog cannot silently inherit a private link.
pub fn recording_link_key(r: &Recording) -> String {
    let parts = match (&r.mbid, &r.isrc) {
        (Some(mbid), _) => vec![r.id.as_str(), "mbid", mbid],
        (None, Some(isrc)) => vec![r.id.as_str(), "isrc", isrc],
        _ => vec![
            &r.id,
            "metadata",
            &r.title,
            &r.artist,
            &r.album,
            r.edition.as_deref().unwrap_or_default(),
        ],
    };
    let mut key = String::from("rec-");
    use std::fmt::Write as _;
    for byte in openssl::sha::sha256(parts.join("\x1f").as_bytes()) {
        let _ = write!(key, "{byte:02x}");
    }
    key
}

impl State {
    pub fn choose_catalog(&mut self, id: String) {
        self.row_menu = None;
        if let Some(path) = self.discovery.linked_path(&id) {
            self.local_covers.request(path);
        }
        self.discovery.choose(id);
    }

    pub fn link_current_to_catalog(&mut self, id: &str) {
        let audio = self.local_audio.snapshot();
        if self.server_track_label.is_some() || audio.path.is_none() {
            self.discovery.notice =
                "Open a local MP3 or FLAC first. A buffered server track isn’t a file link.".into();
            return;
        }
        let Some(recording) = self.discovery.catalog.get(id) else {
            return;
        };
        let key = recording_link_key(recording);
        self.discovery.notice = match self
            .discovery
            .links
            .attach(&key, audio.path.as_deref().expect("path checked"))
        {
            Ok(()) => "Linked on this device. The original file wasn’t copied or uploaded.".into(),
            Err(err) => err,
        };
    }

    pub fn play_catalog_link(&mut self, id: &str) {
        if let Some(path) = self.discovery.linked_path(id).map(Path::to_owned) {
            self.play_local(path);
        }
    }

    pub fn find_catalog_on_server(&mut self, title: &str) {
        self.source.query = TextEdit::new(title);
        self.navigate(Page::Sources);
        if self.source.connected && !self.demo {
            self.source.search();
        }
    }

    /// Suggest a match from name evidence without automatically binding or playing anything.
    pub fn current_catalog_match(&self) -> Match<'_> {
        let audio = self.local_audio.snapshot();
        let path = audio.path.as_deref();
        let linked = path.and_then(|p| self.discovery.linked_id(p));
        if let Some((title, artist)) = &self.server_track_label {
            return self
                .discovery
                .catalog
                .resolve(None, None, None, title, artist);
        }
        let stem = path
            .and_then(Path::file_stem)
            .and_then(|p| p.to_str())
            .unwrap_or_default();
        let (artist, title) = stem.split_once(" - ").unwrap_or(("", stem));
        self.discovery
            .catalog
            .resolve(linked, None, None, title, artist)
    }

    pub fn observe_listening(&mut self) -> bool {
        if self.demo || !self.discovery.tracking || self.transport_info().source != "local" {
            return false;
        }
        let audio = self.local_audio.snapshot();
        if audio.sample_rate == 0 || audio.error.is_some() {
            self.discovery.listens.break_run();
            return false;
        }
        let Some(path) = audio.path.as_deref() else {
            self.discovery.listens.break_run();
            return false;
        };
        let info = self.transport_info();
        let linked = self.discovery.linked_id(path);
        let metadata = linked.and_then(|id| self.discovery.catalog.get(id));
        let title = metadata.map(|r| r.title.clone()).unwrap_or(info.title);
        let artist = metadata
            .map(|r| r.artist.as_str())
            .or(self
                .server_track_label
                .as_ref()
                .map(|(_, artist)| artist.as_str()))
            .or_else(|| crate::open_music::is_sample(path).then_some(crate::open_music::ARTIST))
            .unwrap_or_default()
            .to_owned();
        let fallback;
        let key = if let Some(recording) = metadata {
            fallback = recording_link_key(recording);
            &fallback
        } else {
            let identity = if self.server_track_label.is_some() {
                format!("server:{artist}:{title}:{}", info.duration_ms)
            } else {
                path.to_string_lossy().into_owned()
            };
            fallback = openssl::sha::sha256(identity.as_bytes())
                .iter()
                .map(|byte| format!("{byte:02x}"))
                .collect::<String>();
            &fallback
        };
        self.discovery.listens.observe(
            Observation {
                key,
                title: &title,
                artist: &artist,
                playing: info.playing,
                position_ms: info.position_ms,
                duration_ms: info.duration_ms,
            },
            Instant::now(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn foreign_slug_cannot_inherit_another_recording_link() {
        let catalog = Catalog::bundled().unwrap();
        let first = catalog.get("demo-glass-tide").unwrap();
        let mut different = first.clone();
        different.title.push_str(" (different take)");
        assert_ne!(recording_link_key(first), recording_link_key(&different));
    }
}
