use crate::backend::{Backend, Cmd, Ev, RepeatMode};
use crate::config::{AppConfig, BUILTIN_CLIENT_ID, usable_client_id};
use crate::model::*;
use rune::TextEdit;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Page {
    #[default]
    Home,
    Search,
    Playlist,
    Liked,
    Queue,
    Local,
    Sources,
    Catalog,
}

pub struct State {
    pub backend: Option<Backend>,
    pub demo: bool,
    pub local_only: bool,
    pub transport: crate::transport::Transport,
    pub island_open: bool,
    pub shortcuts_open: bool,
    pub control_api: Option<crate::control_api::ControlApi>,
    pub server_track_label: Option<(String, String)>,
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
    pub devices: Vec<DeviceView>,
    pub devices_open: bool,
    pub premium: bool,
    pub refresh_at: f64,
    pub shuffle: bool,
    pub repeat: RepeatMode,
    pub last_uri: Option<String>,
    pub local_audio: crate::local_audio::LocalAudio,
    pub local_covers: crate::local_cover::LocalCovers,
    pub local_path: TextEdit,
    pub library: crate::library::LocalLibrary,
    pub library_status: String,
    pub source: crate::server::Source,
    pub server_audio: Option<tempfile::NamedTempFile>,
}

impl State {
    pub fn new() -> Self {
        let cfg = AppConfig::load();
        Self {
            backend: None,
            demo: false,
            local_only: false,
            transport: Default::default(),
            island_open: false,
            shortcuts_open: false,
            control_api: None,
            server_track_label: None,
            discovery: Default::default(),
            page: Page::Home,
            account: None,
            logging_in: false,
            advanced: false,
            client_id: TextEdit::new(if !usable_client_id(&cfg.client_id) {
                BUILTIN_CLIENT_ID.into()
            } else {
                cfg.client_id
            }),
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
            devices: vec![],
            devices_open: false,
            premium: false,
            refresh_at: 0.,
            shuffle: false,
            repeat: RepeatMode::Off,
            last_uri: None,
            local_audio: crate::local_audio::LocalAudio::default(),
            local_covers: Default::default(),
            local_path: TextEdit::new(""),
            library: crate::library::LocalLibrary::transient(),
            library_status: String::new(),
            source: crate::server::Source::default(),
            server_audio: None,
        }
    }

    pub fn control_snapshot(&self) -> serde_json::Value {
        let info = self.transport_info();
        // Integration clients get only Rune-owned playback, not Spotify account or catalog data.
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
            "source": info.source,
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

    pub fn load_local_library(&mut self) {
        match crate::library::LocalLibrary::load() {
            Ok(library) => self.library = library,
            Err(e) => self.library_status = format!("{e} Changes will not be saved this session."),
        }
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
            Ok(true) => "Removed from the library. The audio file is still on disk.".into(),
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
                self.play_local_inner(path, false);
                self.server_audio = Some(file);
                self.server_track_label = Some((track.title, track.artist));
                self.source.status = "Buffered. Playback controls are in Local audio.".into();
            }
            Ok(Reply::Audio(file, true, _)) => match crate::server::keep_download(file) {
                Ok(path) => {
                    self.add_local_paths(&[path]);
                    self.source.status =
                        format!("Downloaded to this device. {}", self.library_status);
                }
                Err(error) => self.source.status = error,
            },
            Err(error) => self.source.status = error,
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
        self.play_local_inner(path, true);
    }

    fn play_local_inner(&mut self, path: std::path::PathBuf, look_for_cover: bool) {
        if look_for_cover {
            self.local_covers.request(&path);
        }
        if self.premium && self.playback.as_ref().is_some_and(|v| v.is_playing) {
            self.send(Cmd::Pause);
        }
        self.transport.use_local();
        self.discovery.listens.break_run();
        self.server_track_label = None;
        self.local_audio.open(path);
    }

    pub fn login(&mut self) {
        if self.local_only {
            self.status = "Relaunch Rune without --local-file to sign in to Spotify.".into();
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
        self.scrub = None;
        self.page = page;
        self.pending = false;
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
        let query = self.query.text.trim().to_owned();
        if query.is_empty() {
            return;
        }
        self.page = Page::Search;
        self.searched = true;
        if self.demo {
            self.results = SearchResults {
                tracks: demo_tracks(),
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
        } else {
            self.pending = true;
            self.send(Cmd::Search(query));
        }
    }

    pub fn select_playlist(&mut self, playlist: PlaylistView) {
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
            self.local_audio.stop();
            self.transport.use_spotify();
            let uris = list.iter().map(|t| t.uri.clone()).collect();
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
        if self.premium && !self.demo {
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
                    self.page = Page::Home;
                    self.status.clear();
                }
                Ev::LoggedOut => {
                    let backend = self.backend.take();
                    let local_audio = std::mem::take(&mut self.local_audio);
                    let local_covers = std::mem::take(&mut self.local_covers);
                    let source = std::mem::take(&mut self.source);
                    let server_audio = self.server_audio.take();
                    let server_track_label = self.server_track_label.take();
                    let control_api = self.control_api.take();
                    let transport = std::mem::take(&mut self.transport);
                    let discovery = std::mem::take(&mut self.discovery);
                    let library = std::mem::replace(
                        &mut self.library,
                        crate::library::LocalLibrary::transient(),
                    );
                    let library_status = std::mem::take(&mut self.library_status);
                    let local_path = std::mem::replace(&mut self.local_path, TextEdit::new(""));
                    *self = Self::new();
                    self.backend = backend;
                    self.local_audio = local_audio;
                    self.local_covers = local_covers;
                    self.source = source;
                    self.server_audio = server_audio;
                    self.server_track_label = server_track_label;
                    self.control_api = control_api;
                    self.transport = transport;
                    self.discovery = discovery;
                    self.library = library;
                    self.library_status = library_status;
                    self.local_path = local_path;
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
                Ev::Search(results) => {
                    self.results = results;
                    if self.page == Page::Search {
                        self.pending = false;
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
