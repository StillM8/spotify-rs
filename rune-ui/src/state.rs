use crate::backend::{Backend, Cmd, Ev, RepeatMode};
use crate::config::{AppConfig, SpotifyQuality, usable_client_id};
use crate::model::*;
use rune::TextEdit;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Home,
    Explore,
    SpotifyConnect,
    SpotifyLibrary,
    Search,
    Playlist,
    Liked,
    Queue,
    Local,
    Sources,
    Catalog,
    Profile,
    Settings,
}

pub struct State {
    pub backend: Option<Backend>,
    pub profiles: crate::profiles::Profiles,
    pub preferences: crate::preferences::Preferences,
    pub settings_tab: crate::settings_view::SettingsTab,
    pub profile_panel: crate::profile_runtime::ProfilePanel,
    pub profile_persistence: bool,
    pub worker_wake: Option<rune::Waker>,
    pub parked_sources: std::collections::HashMap<String, crate::server::Source>,
    pub profile_downloads_bytes: u64,
    pub proxy_draft: TextEdit,
    pub preferences_status: String,
    pub applied_bitrate: Option<SpotifyQuality>,
    pub applied_shuffle: Option<bool>,
    pub spotify_shelf: crate::spotify_shelf::Shelf,
    pub spotify_search_query: Option<String>,
    pub spotify_artist_uri: Option<String>,
    provider_search: Option<(String, String)>,

    pub demo: bool,
    pub local_only: bool,
    pub transport: crate::transport::Transport,
    pub island_open: bool,
    pub(crate) sleep_timer_open: bool,
    pub(crate) playback_rate_open: Option<crate::playback_rate_view::Scope>,
    pub(crate) playback_bookmarks: Option<crate::playback_bookmarks::PlaybackBookmarks>,
    pub(crate) bookmarks_ui: crate::bookmark_runtime::BookmarkUi,
    pub shortcuts_open: bool,
    pub row_menu: Option<String>,
    pub control_api: Option<crate::control_api::ControlApi>,
    pub server_track_label: Option<(String, String)>,
    #[cfg(not(target_os = "android"))]
    pub(crate) server_stream: Option<crate::server_session::Session>,
    pub discovery: crate::discovery::Discovery,
    pub page: Page,
    pub account: Option<String>,
    pub logging_in: bool,
    pub advanced: bool,
    pub client_id: TextEdit,
    pub redirect: TextEdit,
    pub login_url: Option<String>,
    pub query: TextEdit,
    pub searched: bool,
    pub pending: bool,
    pub status: String,
    pub playlists: Vec<PlaylistView>,
    pub selected: Option<PlaylistView>,
    pub tracks: Vec<TrackView>,
    pub tracks_total: u32,
    pub liked: Vec<TrackView>,
    pub liked_total: u32,
    pub results: SearchResults,
    pub current: Option<TrackView>,
    pub queue: Vec<TrackView>,
    pub playback: Option<PlaybackView>,
    pub playback_at: Option<std::time::Instant>,
    pub scrub: Option<(&'static str, u32)>,
    pub(crate) signal_scrub: Option<crate::signal_deck::Scrub>,
    pub devices: Vec<DeviceView>,
    pub devices_open: bool,
    pub premium: bool,
    pub refresh_at: f64,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub last_uri: Option<String>,
    pub local_audio: crate::local_audio::LocalAudio,
    pub(crate) local_playlists: crate::local_playlists::LocalPlaylists,
    pub(crate) local_playlist_selected: Option<String>,
    pub(crate) local_playlist_name: TextEdit,
    pub(crate) queue_panel_open: bool,
    pub(crate) queue_focus_return: Option<&'static str>,
    pub(crate) queue_checkpoint: crate::queue_runtime::Checkpoint,
    pub local_covers: crate::local_cover::LocalCovers,
    pub local_path: TextEdit,
    pub library: crate::library::LocalLibrary,
    pub library_rail: crate::library_rail::LibraryRail,
    pub library_rail_expanded: bool,
    pub library_drawer_open: bool,
    pub explore_server: bool,
    pub library_status: String,
    pub open_music_import: Option<crate::open_music::Import>,
    pub open_music_status: String,
    #[cfg(target_os = "android")]
    pub android_import: Option<crate::android_import::Import>,
    pub source: crate::server::Source,
    pub server_audio: Option<tempfile::NamedTempFile>,
}

impl State {
    pub fn new() -> Self {
        let cfg = AppConfig::default();
        Self {
            backend: None,
            profiles: crate::profiles::Profiles::transient(),
            preferences: Default::default(),
            settings_tab: Default::default(),
            profile_panel: Default::default(),
            profile_persistence: false,
            worker_wake: None,
            parked_sources: Default::default(),
            profile_downloads_bytes: 0,
            proxy_draft: TextEdit::new(""),
            preferences_status: String::new(),
            applied_bitrate: None,
            applied_shuffle: None,
            spotify_shelf: crate::spotify_shelf::Shelf::initial(),
            spotify_search_query: None,
            spotify_artist_uri: None,
            provider_search: None,
            demo: false,
            local_only: false,
            transport: Default::default(),
            island_open: false,
            sleep_timer_open: false,
            playback_rate_open: None,
            playback_bookmarks: None,
            bookmarks_ui: Default::default(),
            shortcuts_open: false,
            row_menu: None,
            control_api: None,
            server_track_label: None,
            #[cfg(not(target_os = "android"))]
            server_stream: None,
            discovery: Default::default(),
            page: Page::Home,
            account: None,
            logging_in: false,
            advanced: false,
            client_id: TextEdit::new(cfg.client_id),
            redirect: TextEdit::new(cfg.redirect_uri),
            login_url: None,
            query: TextEdit::new(""),
            searched: false,
            pending: false,
            status: String::new(),
            playlists: vec![],
            selected: None,
            tracks: vec![],
            tracks_total: 0,
            liked: vec![],
            liked_total: 0,
            results: SearchResults::default(),
            current: None,
            queue: vec![],
            playback: None,
            playback_at: None,
            scrub: None,
            signal_scrub: None,
            devices: vec![],
            devices_open: false,
            premium: false,
            refresh_at: 0.,
            shuffle: false,
            repeat: RepeatMode::Off,
            last_uri: None,
            local_audio: crate::local_audio::LocalAudio::default(),
            local_playlists: crate::local_playlists::LocalPlaylists::transient(),
            local_playlist_selected: None,
            local_playlist_name: TextEdit::new(""),
            queue_panel_open: false,
            queue_focus_return: None,
            queue_checkpoint: Default::default(),
            local_covers: Default::default(),
            local_path: TextEdit::new(""),
            library: crate::library::LocalLibrary::transient(),
            library_rail: Default::default(),
            library_rail_expanded: false,
            library_drawer_open: false,
            explore_server: false,
            library_status: String::new(),
            open_music_import: None,
            open_music_status: String::new(),
            #[cfg(target_os = "android")]
            android_import: None,
            source: crate::server::Source::default(),
            server_audio: None,
        }
    }

    pub fn control_snapshot(&self) -> serde_json::Value {
        let info = self.transport_info();
        // Integration clients get only Sillypee-owned playback, not Spotify account or catalog data.
        if info.source == "spotify" {
            return serde_json::json!({
                "version": 1, "source": "idle", "title": "", "subtitle": "",
                "playing": false, "position_ms": 0, "duration_ms": 0,
                "shuffle": false, "repeat": "off", "can_play": false,
                "can_skip": false, "can_seek": false, "can_toggle_modes": false,
            });
        }
        serde_json::json!({
            "version": 1,
            "source": if info.source == "server" { "local" } else { info.source },
            "title": info.title.chars().take(320).collect::<String>(),
            "subtitle": info.subtitle.chars().take(320).collect::<String>(),
            "playing": info.playing,
            "position_ms": info.position_ms,
            "duration_ms": info.duration_ms,
            "shuffle": info.shuffle,
            "repeat": info.repeat,
            "can_play": info.can_play,
            "can_skip": info.can_skip,
            "can_seek": info.can_seek,
            "can_toggle_modes": info.can_toggle_modes,
        })
    }

    pub fn send(&self, cmd: Cmd) {
        if let Some(backend) = &self.backend {
            backend.send(cmd);
        }
    }

    pub fn add_open_music(&mut self) {
        if self.open_music_import.is_some() {
            return;
        }
        let Some(root) = self.profiles.active().root().filter(|_| self.profile_persistence) else {
            self.open_music_status = "This profile’s private storage isn’t available.".into();
            return;
        };
        let profile = self.profiles.active().id.clone();
        match crate::open_music::start(root, profile, self.worker_wake.clone()) {
            Ok(work) => {
                self.open_music_import = Some(work);
                self.open_music_status = "Adding the recordings…".into();
            }
            Err(error) => self.open_music_status = error,
        }
    }

    pub fn poll_open_music(&mut self) -> bool {
        let Some(work) = self.open_music_import.as_ref() else { return false };
        if work.profile != self.profiles.active().id {
            self.open_music_import = None;
            return false;
        }
        let reply = match work.result.try_recv() {
            Ok(reply) => reply,
            Err(std::sync::mpsc::TryRecvError::Empty) => return false,
            Err(std::sync::mpsc::TryRecvError::Disconnected) => Err("The sample import stopped.".into()),
        };
        self.open_music_import = None;
        self.open_music_status = match reply.and_then(|paths| self.library.add_many(paths)) {
            Ok(0) => "These recordings are already saved.".into(),
            Ok(_) => "Kimiko Ishizaka’s recordings are ready to play offline.".into(),
            Err(error) => error,
        };
        true
    }

    pub fn add_local_paths(&mut self, paths: &[std::path::PathBuf]) {
        self.library_status = match self.library.add_many(paths) {
            Ok(0) => "Already in your library.".into(),
            Ok(1) => "Added to your library.".into(),
            Ok(n) => format!("Added {n} files to your library."),
            Err(e) => e,
        };
    }

    pub fn add_typed_path(&mut self) {
        let raw = self.local_path.text.trim();
        if !raw.is_empty() {
            self.library_status = match self.library.add(std::path::Path::new(raw)) {
                Ok(true) => "Added to your library.".into(),
                Ok(false) => "Already in your library.".into(),
                Err(error) => error,
            };
        }
    }

    pub fn remove_local(&mut self, path: &std::path::Path) {
        self.library_status = match self.library.remove(path) {
            Ok(true) => match self.local_playlists.reconcile(&self.library) {
                Ok(_) => "Removed from the library. The audio file is still on disk.".into(),
                Err(error) => format!("Removed the library entry, but couldn't update playlists: {error}"),
            },
            Ok(false) => "That file is not in your library.".into(),
            Err(e) => e,
        };
    }

    pub fn poll_source(&mut self) -> bool {
        use crate::server::Reply;
        let Some(result) = self.source.poll() else {
            return false;
        };
        match result {
            Ok(Reply::Connected) => {
                self.source.connected = true;
                self.source.status = "Connected. Search for a song on your server.".into();
                if !self.demo && self.source.remember_settings().is_err() {
                    self.source.status =
                        "Connected. Couldn’t save the server address for next time.".into();
                }
            }
            Ok(Reply::Browse(tracks)) => {
                self.source.finish_browse(tracks);
            }
            Ok(Reply::Tracks(tracks)) => {
                self.source.status = if tracks.is_empty() {
                    "No matching MP3 or FLAC tracks.".into()
                } else {
                    format!("{} matching tracks", tracks.len())
                };
                self.source.tracks = tracks;
            }
            Ok(Reply::Audio(file, false, track)) => {
                let path = file.path().to_owned();
                self.play_local_inner(path, crate::local_audio::FileOrigin::ServerBuffer);
                self.server_audio = Some(file);
                self.source.current_track = Some(track.id().to_owned());
                #[cfg(target_os = "android")]
                self.local_audio.label(track.title.clone());
                self.server_track_label = Some((track.title, track.artist));
                self.source.status.clear();
            }
            #[cfg(not(target_os = "android"))]
            Ok(Reply::Stream(stream, track)) => self.accept_server_stream(stream, track),
            Ok(Reply::Audio(file, true, _)) => match crate::server::keep_download(file) {
                Ok(path) => {
                    self.profile_downloads_bytes = self.source.downloads_bytes();
                    self.add_local_paths(&[path]);
                    self.source.status =
                        format!("Downloaded to this device. {}", self.library_status);
                }
                Err(error) => self.source.report_error(error),
            },
            Err(error) => {
                #[cfg(not(target_os = "android"))]
                self.server_stream_start_failed();
                self.source.status = error;
            }
        }
        true
    }

    pub fn open_local_path(&mut self) {
        let raw = self.local_path.text.trim();
        if !raw.is_empty() {
            self.play_local(std::path::PathBuf::from(raw));
        }
    }

    pub fn play_local(&mut self, path: std::path::PathBuf) {
        self.play_local_inner(path, crate::local_audio::FileOrigin::OnDevice);
    }

    fn play_local_inner(&mut self, path: std::path::PathBuf, origin: crate::local_audio::FileOrigin) {
        let look_for_cover = origin == crate::local_audio::FileOrigin::OnDevice;
        self.drop_queued_restore();
        self.checkpoint_local_queue(true);
        self.queue_panel_open = false;
        if look_for_cover {
            self.cancel_server_playback();
            self.local_covers.request(&path);
        }
        if self.premium && self.playback.as_ref().is_some_and(|v| v.is_playing) {
            self.send(Cmd::Pause);
        }
        self.transport.use_local();
        self.discovery.listens.break_run();
        self.server_track_label = None;
        self.source.current_track = None;
        match origin {
            crate::local_audio::FileOrigin::OnDevice => self.local_audio.open(path),
            crate::local_audio::FileOrigin::ServerBuffer => self.local_audio.open_server_buffer(path),
        }
        #[cfg(target_os = "android")]
        if look_for_cover && let Some(current) = self.local_audio.snapshot().path.clone() {
            self.stage_local_order(current);
        }
    }

    pub fn login(&mut self) {
        if self.local_only {
            self.status = "Relaunch Sillypee without --local-file to sign in to Spotify.".into();
            return;
        }
        if self.logging_in || self.demo {
            return;
        }
        let client_id = self.client_id.text.trim().to_owned();
        let redirect_uri = self.redirect.text.trim().to_owned();
        if !usable_client_id(&client_id) {
            self.advanced = true;
            self.status = "Add your Spotify app client ID in Connection settings first.".into();
            return;
        }
        let valid = url::Url::parse(&redirect_uri).is_ok_and(|u| {
            u.scheme() == "http"
                && u.host_str() == Some("127.0.0.1")
                && u.port().is_some()
                && u.username().is_empty()
                && u.password().is_none()
                && u.query().is_none()
                && u.fragment().is_none()
                && u.path() != "/"
        });
        if !valid {
            self.status = "Use a registered 127.0.0.1 callback with a port and path.".into();
            return;
        }
        self.logging_in = true;
        self.login_url = None;
        self.status = "Continue on Spotify’s sign-in page.".into();
        self.send(Cmd::Login {
            client_id,
            redirect_uri,
        });
    }

    pub fn navigate(&mut self, page: Page) {
        if self.page == Page::SpotifyLibrary && page != Page::SpotifyLibrary && self.spotify_shelf.pending() {
            self.spotify_shelf.cancel();
        }
        self.row_menu = None;
        self.library_drawer_open = false;
        self.scrub = None;
        self.signal_scrub = None;
        self.page = page;
        self.pending = false;
        if page == Page::Explore && self.explore_server {
            self.source.browse(false);
        }
        if self.demo {
            if page == Page::Liked {
                self.liked = demo_tracks();
                self.liked_total = self.liked.len() as u32;
            }
            if page == Page::Queue {
                let t = demo_tracks();
                self.current = t.first().cloned();
                self.queue = t.into_iter().skip(1).collect();
            }
            return;
        }
        match page {
            Page::Liked if self.liked.is_empty() => {
                self.pending = true;
                self.send(Cmd::LoadLiked { offset: 0 });
            }
            Page::Queue => {
                self.pending = true;
                self.send(Cmd::LoadQueue);
            }
            _ => {}
        }
    }

    pub fn search(&mut self) {
        self.row_menu = None;
        self.spotify_artist_uri = None;
        let query = self.query.text.trim().chars().take(200).collect::<String>();
        let request = query.clone();
        self.search_with(query, request);
    }

    pub fn search_spotify_artist(&mut self, name: String, uri: String) {
        let name: String = name
            .chars()
            .filter(|ch| !ch.is_control() && *ch != '"')
            .take(120)
            .collect();
        if name.is_empty() || !uri.starts_with("spotify:artist:") {
            return;
        }
        self.query = TextEdit::new(&name);
        self.spotify_artist_uri = Some(uri);
        self.search_with(name.clone(), format!("artist:\"{name}\""));
    }

    fn search_with(&mut self, display: String, request: String) {
        self.library_drawer_open = false;
        self.page = Page::Search;
        self.pending = false;
        self.searched = !display.is_empty();
        self.spotify_search_query = None;
        self.provider_search = None;
        self.results = SearchResults::default();
        if display.is_empty() {
            return;
        }
        if self.demo && self.account.is_some() {
            let artist = self.spotify_artist_uri.is_some();
            let tracks = demo_tracks()
                .into_iter()
                .filter(|track| !artist || track.artists.eq_ignore_ascii_case(&display))
                .collect();
            self.results = SearchResults {
                tracks,
                albums: vec![AlbumView {
                    name: "Hurry Up, We're Dreaming".into(),
                    artists: "M83".into(),
                    uri: "spotify:album:6EB14IXV5oyOiItGBv7uI9".into(),
                }],
                artists: vec![ArtistView {
                    name: "M83".into(),
                    uri: "spotify:artist:63MQldklfxkjYDoUE4Tppz".into(),
                }],
            };
            self.spotify_search_query = Some(display);
        } else if self.account.is_some() && self.backend.is_some() {
            self.pending = true;
            self.provider_search = Some((request.clone(), display));
            self.send(Cmd::Search(request));
        }
    }

    pub fn select_playlist(&mut self, playlist: PlaylistView) {
        self.row_menu = None;
        self.library_drawer_open = false;
        let id = playlist.id.clone();
        self.tracks_total = playlist.track_count;
        self.selected = Some(playlist);
        self.page = Page::Playlist;
        if self.demo {
            self.tracks = demo_tracks();
            self.tracks_total = self.tracks.len() as u32;
        } else {
            self.tracks.clear();
            self.pending = true;
            self.send(Cmd::LoadPlaylist { id, offset: 0 });
        }
    }

    pub fn more(&mut self) {
        if self.pending || self.demo {
            return;
        }
        let cmd = match self.page {
            Page::Liked if (self.liked.len() as u32) < self.liked_total => Cmd::LoadLiked {
                offset: self.liked.len() as u32,
            },
            Page::Playlist if (self.tracks.len() as u32) < self.tracks_total => {
                let Some(p) = &self.selected else {
                    return;
                };
                Cmd::LoadPlaylist {
                    id: p.id.clone(),
                    offset: self.tracks.len() as u32,
                }
            }
            _ => return,
        };
        self.pending = true;
        self.send(cmd);
    }

    pub fn open(&mut self, uri: String) {
        self.drop_queued_restore();
        self.library_drawer_open = false;
        self.cancel_server_playback();
        self.checkpoint_local_queue(true);
        self.queue_panel_open = false;
        self.local_audio.stop();
        self.transport.use_spotify();
        self.last_uri = Some(uri);
        self.open_web();
    }

    pub fn open_web(&mut self) {
        let uri = self.last_uri.clone().unwrap_or_else(|| "spotify:".into());
        if self.demo {
            self.status = "In the live app this opens Spotify Web Player.".into();
        } else if let Some(b) = &self.backend {
            b.open_spotify_web(&uri);
        }
    }

    pub fn play_selection(&mut self, index: usize) {
        let list = match self.page {
            Page::Search => &self.results.tracks,
            Page::Playlist => &self.tracks,
            Page::Liked => &self.liked,
            Page::Queue => &self.queue,
            _ => return,
        };
        let Some(item) = list.get(index) else {
            return;
        };
        let uri = item.uri.clone();
        if self.premium && !self.demo {
            let uris = list.iter().map(|t| t.uri.clone()).collect();
            self.drop_queued_restore();
            self.checkpoint_local_queue(true);
            self.queue_panel_open = false;
            self.cancel_server_playback();
            self.local_audio.stop();
            self.transport.use_spotify();
            self.last_uri = Some(uri.clone());
            self.send(Cmd::PlayUris {
                uris,
                offset_uri: Some(uri),
            });
        } else {
            self.open(uri);
        }
    }

    pub fn play_context(&mut self, uri: String) {
        self.library_drawer_open = false;
        if self.premium && !self.demo {
            self.drop_queued_restore();
            self.checkpoint_local_queue(true);
            self.queue_panel_open = false;
            self.cancel_server_playback();
            self.local_audio.stop();
            self.transport.use_spotify();
            self.last_uri = Some(uri.clone());
            self.send(Cmd::PlayContext(uri));
        } else {
            self.open(uri);
        }
    }

    pub fn receive(&mut self) -> bool {
        let mut changed = false;
        while let Some(ev) = self.backend.as_mut().and_then(|b| b.rx.try_recv().ok()) {
            changed = true;
            match ev {
                Ev::AuthUrl(url) => self.login_url = Some(url),
                Ev::LoggedIn(name) => {
                    self.account = Some(name);
                    self.logging_in = false;
                    self.login_url = None;
                    self.status.clear();
                }
                Ev::LoggedOut => {
                    self.account = None;
                    self.logging_in = false;
                    self.login_url = None;
                    self.premium = false;
                    self.playback = None;
                    self.playback_at = None;
                    self.playlists.clear();
                    self.tracks.clear();
                    self.tracks_total = 0;
                    self.selected = None;
                    self.liked.clear();
                    self.liked_total = 0;
                    self.current = None;
                    self.queue.clear();
                    self.results = SearchResults::default();
                    self.spotify_search_query = None;
                    self.spotify_artist_uri = None;
                    self.provider_search = None;
                    self.last_uri = None;
                    self.devices.clear();
                    self.devices_open = false;
                    self.pending = false;
                    self.page = Page::Profile;
                    self.profile_panel.message = "Signed out of Spotify for this profile.".into();
                }
                Ev::PlayerReady => self.premium = true,
                Ev::NeedsPremium => self.premium = false,
                Ev::RateLimited => self.advanced = true,
                Ev::Playlists(list) => self.playlists = list,
                Ev::PlaylistTracks {
                    playlist_id,
                    tracks,
                    total,
                    offset,
                } => {
                    if self.selected.as_ref().is_some_and(|p| p.id == playlist_id) {
                        if offset == 0 {
                            self.tracks = tracks;
                        } else {
                            self.tracks.extend(tracks);
                        }
                        self.tracks_total = total;
                        if self.page == Page::Playlist {
                            self.pending = false;
                        }
                    }
                }
                Ev::Liked {
                    tracks,
                    total,
                    offset,
                } => {
                    if offset == 0 {
                        self.liked = tracks;
                    } else {
                        self.liked.extend(tracks);
                    }
                    self.liked_total = total;
                    if self.page == Page::Liked {
                        self.pending = false;
                    }
                }
                Ev::Queue { current, upcoming } => {
                    self.current = current;
                    self.queue = upcoming;
                    if self.page == Page::Queue {
                        self.pending = false;
                    }
                }
                Ev::SearchDone { query, results } => {
                    if let Some((expected, display)) = &self.provider_search
                        && query == *expected
                    {
                        self.spotify_search_query = Some(display.clone());
                        self.results = results;
                        self.provider_search = None;
                        if self.page == Page::Search {
                            self.pending = false;
                        }
                    }
                }
                Ev::Playback(playback) => {
                    self.playback = playback;
                    self.playback_at = Some(std::time::Instant::now());
                }
                Ev::Devices(devices) => self.devices = devices,
                Ev::Status(message) => self.status = message,
                Ev::Error(message) => {
                    self.status = message;
                    self.pending = false;
                    self.logging_in = false;
                }
            }
        }
        changed
    }

    pub fn seed(&mut self) {
        self.demo = true;
        self.account = Some("Demo account".into());
        self.playlists = [
            ("Late Night Mix", "4wNEecnVDip4K7EYi9CqPS"),
            ("Deep Focus", "37i9dQZF1DWZeKCadgRdKQ"),
            ("Weekend Favorites", "37i9dQZF1DXcBWIGoYBM5M"),
            ("Long Drive", "37i9dQZF1DX1dBlCSu3br8"),
        ]
        .iter()
        .map(|(name, id)| PlaylistView {
            id: id.to_string(),
            uri: format!("spotify:playlist:{id}"),
            name: name.to_string(),
            owner: "Demo account".into(),
            track_count: 4,
        })
        .collect();
    }
}

fn demo_tracks() -> Vec<TrackView> {
    [
        (
            "Midnight City",
            "M83",
            "Hurry Up, We're Dreaming",
            244000,
            "1eyzqe2QqGZUmfcPZtrIyt",
        ),
        ("Intro", "The xx", "xx", 127000, "2UsrT8Diz2dyJk8oUju0Kq"),
        (
            "A Real Hero",
            "College, Electric Youth",
            "A Real Hero",
            267000,
            "4URvLmGeKUV3Q69fTanNHs",
        ),
        (
            "Nightcall",
            "Kavinsky",
            "OutRun",
            258000,
            "0U0ldCRmgCqhVvD6ksG63j",
        ),
    ]
    .iter()
    .map(|(name, artists, album, duration_ms, id)| TrackView {
        name: name.to_string(),
        artists: artists.to_string(),
        album: album.to_string(),
        duration_ms: *duration_ms,
        uri: format!("spotify:track:{id}"),
    })
    .collect()
}
