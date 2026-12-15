//! Only the selected profile owns the live player and public loopback control surface.
use crate::{
    backend::{Backend, Cmd},
    config::{AppConfig, BUILTIN_CLIENT_ID, SpotifyQuality, usable_client_id},
    local_audio::EqPreset,
    preferences::{EqualizerPreset, Preferences, StartupPage},
    profile_card::ProfileCard,
    profiles::Profiles,
    state::{Page, State},
};
use rune::TextEdit;
use std::{
    collections::BTreeMap,
    path::{Path, PathBuf},
};

pub struct ProfilePanel {
    pub create_name: TextEdit,
    pub rename_name: TextEdit,
    pub public_name: TextEdit,
    pub card_path: TextEdit,
    pub share_artists: bool,
    pub share_tracks: bool,
    pub manage_open: bool,
    pub share_open: bool,
    pub share_counts: bool,
    pub preview: Option<ProfileCard>,
    pub received: Option<ProfileCard>,
    pub message: String,
}
impl Default for ProfilePanel {
    fn default() -> Self {
        Self {
            create_name: TextEdit::new(""),
            rename_name: TextEdit::new(""),
            public_name: TextEdit::new(""),
            card_path: TextEdit::new(""),
            share_artists: false,
            share_tracks: false,
            manage_open: false,
            share_open: false,
            share_counts: false,
            preview: None,
            received: None,
            message: String::new(),
        }
    }
}

pub fn startup_dimensions() -> (f32, f32) {
    if std::env::args_os().any(|arg| arg == "--demo" || arg == "--scene") {
        return (1140., 760.);
    }
    Profiles::load()
        .ok()
        .and_then(|p| p.active().root())
        .and_then(|path| Preferences::load_in(&path).ok())
        .unwrap_or_default()
        .window_mode
        .dimensions()
}

impl State {
    pub fn initialize_profiles(&mut self) {
        match Profiles::load() {
            Ok(profiles) => {
                self.profiles = profiles;
                self.profile_persistence = true;
                self.load_selected_profile();
            }
            Err(error) => {
                self.profile_persistence = false;
                self.status = format!(
                    "Couldn’t open saved profiles. This session won’t change them. {error}"
                );
            }
        }
        self.explore_server = false;
        self.page = match self.preferences.startup_page {
            StartupPage::Home => Page::Home,
            StartupPage::Local => Page::Local,
            StartupPage::Catalog => Page::Catalog,
        };
    }

    pub(crate) fn profile_root(&self) -> Option<PathBuf> {
        self.profile_persistence
            .then(|| self.profiles.active().root())
            .flatten()
    }

    fn spotify_root(&self) -> Option<PathBuf> {
        (self.profiles.active().id != "default")
            .then(|| self.profile_root())
            .flatten()
    }

    fn load_selected_profile(&mut self) {
        self.spotify_shelf = crate::spotify_shelf::Shelf::initial();
        self.open_music_import = None;
        self.open_music_status.clear();
        self.load_playback_bookmarks();
        if let Some(root) = self.profile_root() {
            self.spotify_shelf.restore_client(&root);
            let legacy = self.profiles.active().id == "default";
            let scoped = self.spotify_root();
            let config = AppConfig::load_for(scoped.as_deref());
            self.client_id = TextEdit::new(if usable_client_id(&config.client_id) {
                config.client_id
            } else {
                BUILTIN_CLIENT_ID.into()
            });
            self.redirect = TextEdit::new(config.redirect_uri);
            match Preferences::load_in(&root) {
                Ok(preferences) => self.preferences = preferences,
                Err(error) => self.preferences_status = error,
            }
            match crate::library::LocalLibrary::load_in(&root) {
                Ok(library) => self.library = library,
                Err(error) => self.library_status = error,
            }
            match crate::local_playlists::LocalPlaylists::load_in(&root, &self.library) {
                Ok(playlists) => self.local_playlists = playlists,
                Err(error) => self.library_status = error,
            }
            match crate::library_rail::LibraryRail::load_in(&root) {
                Ok(rail) => self.library_rail = rail,
                Err(err) => self.library_status = err,
            }
            self.discovery.load_private_in(&root);
            self.source.scope(Some(&root), legacy && !cfg!(target_os = "android"));
            self.source.load_settings();
            self.profile_downloads_bytes = self.source.downloads_bytes();
        }
        self.proxy_draft = TextEdit::new(self.preferences.proxy_url.as_deref().unwrap_or_default());
        self.profile_panel.rename_name = TextEdit::new(&self.profiles.active().name);
        self.apply_preferences();
        self.restore_local_queue();
    }

    fn quality(&self) -> SpotifyQuality {
        match self.preferences.bitrate.kbps() {
            96 => SpotifyQuality::Low96,
            320 => SpotifyQuality::High320,
            _ => SpotifyQuality::Standard160,
        }
    }

    pub fn restart_backend(&mut self) {
        if self.demo || self.local_only || !self.profile_persistence {
            return;
        }
        if self.profile_root().is_none() {
            self.profile_panel.message =
                "This profile’s storage isn’t available. Spotify wasn’t started.".into();
            return;
        }
        if let Some(wake) = self.worker_wake.clone() {
            let quality = self.quality();
            self.backend = Some(Backend::spawn_for_profile(
                self.spotify_root(),
                quality,
                move || wake(),
            ));
            self.applied_bitrate = Some(quality);
        }
    }

    pub fn save_preferences(&mut self) {
        self.apply_preferences();
        let language = self.preferences.language;
        self.preferences_status = match self.profile_root() {
            Some(root) => self
                .preferences
                .save_in(&root)
                .map(|_| {
                    language
                        .tr("Saved for this profile.", "Guardado para este perfil.")
                        .into()
                })
                .unwrap_or_else(|err| err),
            None => language
                .tr(
                    "Changed for this session only.",
                    "Cambiado solo para esta sesión.",
                )
                .into(),
        };
    }

    pub fn save_library_rail(&mut self) {
        if let Some(root) = self.profile_root()
            && let Err(err) = self.library_rail.save_in(&root)
        {
            self.library_status = err;
        }
    }

    pub fn apply_preferences(&mut self) {
        let eq = match self.preferences.equalizer {
            EqualizerPreset::Flat => EqPreset::Flat,
            EqualizerPreset::Warm => EqPreset::Warm,
            EqualizerPreset::Bright => EqPreset::Bright,
            EqualizerPreset::Vocal => EqPreset::Vocal,
        };
        self.local_audio
            .configure_eq(eq, self.preferences.lossless_bypass);
        self.local_audio.set_replay_gain(self.preferences.replay_gain);
        self.transport.set_autoplay(self.preferences.autoplay);
        self.transport
            .set_crossfade_seconds(self.preferences.active_crossfade_seconds());
        let gapless = self.preferences.transition_mode() == crate::preferences::TransitionMode::Gapless;
        if !gapless {
            self.local_audio.set_gapless(false);
        }
        if self.applied_shuffle != Some(self.preferences.shuffle_on_library) {
            self.transport
                .set_local_shuffle(self.preferences.shuffle_on_library);
            self.applied_shuffle = Some(self.preferences.shuffle_on_library);
        }
        self.sync_local_queue_modes();
        if gapless {
            self.local_audio.set_gapless(true);
        }
        let was_connected = self.source.connected;
        self.source.set_https_proxy(self.preferences.proxy_url.as_deref());
        if was_connected && !self.source.connected {
            let status = self.source.status.clone();
            self.cancel_server_playback();
            if self.server_track_label.take().is_some() {
                self.local_audio.stop();
            }
            self.source.status = status;
        }
        let quality = self.quality();
        if self.applied_bitrate != Some(quality) && self.backend.is_some() {
            self.send(Cmd::Quality(quality));
            self.applied_bitrate = Some(quality);
        }
    }

    pub fn create_profile(&mut self) {
        match self.profiles.create(&self.profile_panel.create_name.text) {
            Ok(id) => self.activate_profile(&id),
            Err(err) => self.profile_panel.message = err,
        }
    }

    pub fn rename_profile(&mut self) {
        self.profile_panel.message = match self
            .profiles
            .rename_active(&self.profile_panel.rename_name.text)
        {
            Ok(()) => "Profile name updated on this device.".into(),
            Err(err) => err,
        };
    }

    pub fn activate_profile(&mut self, id: &str) {
        let previous = self.profiles.active().id.clone();
        if previous == id {
            return;
        }
        // A first save may allocate its writer here. Bind it to the old
        // profile before changing which profile supplies the storage path.
        self.checkpoint_local_queue(true);
        if let Err(err) = self.profiles.select(id) {
            self.profile_panel.message = err;
            return;
        }
        // Do not logout: that would revoke the previous profile's locally saved session.
        // Drop the old receiver before starting the new backend to prevent cross-profile replies.
        self.local_audio.stop();
        self.row_menu = None;
        self.server_track_label = None;
        self.cancel_server_playback();
        self.source.current_track = None;
        self.backend = None;
        let mut parked = std::mem::take(&mut self.parked_sources);
        parked.insert(previous, std::mem::take(&mut self.source));
        let resumed_source = parked.remove(id);
        let profiles = std::mem::replace(&mut self.profiles, Profiles::transient());
        let persistent = self.profile_persistence;
        let demo = self.demo;
        let local_only = self.local_only;
        let wake = self.worker_wake.take();
        // A loopback token enabled for the first profile is not carried across accounts.
        *self = Self::new();
        self.profiles = profiles;
        self.profile_persistence = persistent;
        self.demo = demo;
        self.local_only = local_only;
        self.worker_wake = wake;
        self.parked_sources = parked;
        self.load_selected_profile();
        if let Some(source) = resumed_source {
            self.source = source;
            self.source
                .set_https_proxy(self.preferences.proxy_url.as_deref());
        }
        self.page = Page::Profile;
        self.profile_panel.message = format!("Switched to {}.", self.profiles.active().name);
        self.restart_backend();
    }

    pub fn preview_public_profile(&mut self) {
        self.profile_panel.preview = None;
        match self.build_public_profile() {
            Ok(card) => {
                self.profile_panel.preview = Some(card);
                self.profile_panel.message = "Preview only. Nothing has been shared.".into();
            }
            Err(error) => self.profile_panel.message = error,
        }
    }

    fn build_public_profile(&self) -> Result<ProfileCard, String> {
        let panel = &self.profile_panel;
        let mut card = ProfileCard::new(panel.public_name.text.trim())?;
        let listens = self.discovery.listens.most_played();
        if panel.share_tracks {
            for entry in listens.iter().take(5) {
                card.add_track(&entry.title, panel.share_counts.then_some(entry.plays))?;
            }
        }
        if panel.share_artists {
            let mut artists = BTreeMap::<&str, u32>::new();
            for entry in listens {
                if !entry.artist.is_empty() {
                    let n = artists.entry(&entry.artist).or_default();
                    *n = n.saturating_add(entry.plays);
                }
            }
            let mut ordered = artists.into_iter().collect::<Vec<_>>();
            ordered.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(b.0)));
            for (artist, n) in ordered.into_iter().take(5) {
                card.add_artist(artist, panel.share_counts.then_some(n))?;
            }
        }
        Ok(card)
    }

    pub fn save_public_profile(&mut self) {
        let result = self.build_public_profile().and_then(|card| {
            if self.profile_panel.preview.as_ref() != Some(&card) {
                return Err("Preview the current card before saving it.".into());
            }
            let path = self.profile_panel.card_path.text.trim();
            if path.is_empty() {
                return Err("Enter a new .json file path for the card.".into());
            }
            card.export_file(Path::new(path))
        });
        self.profile_panel.message = match result {
            Ok(()) => "Saved a portable profile card. Nothing was uploaded.".into(),
            Err(err) => err,
        };
    }

    pub fn open_public_profile(&mut self) {
        match ProfileCard::read_file(Path::new(self.profile_panel.card_path.text.trim())) {
            Ok(card) => {
                self.profile_panel.received = Some(card);
                self.profile_panel.message = "Opened the profile card on this device.".into();
            }
            Err(err) => self.profile_panel.message = err,
        }
    }
}
