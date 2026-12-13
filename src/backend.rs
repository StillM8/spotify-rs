//! Spotify backend running on its own tokio runtime.
//!
//! The UI sends [`Cmd`]s over a channel and receives [`Ev`]s. All network
//! calls, OAuth handling and token caching happen here, never on the UI thread.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Result, anyhow, bail};
use librespot::{
    connect::{ConnectConfig, Spirc},
    core::{
        authentication::Credentials as ConnectCredentials,
        config::{DeviceType, SessionConfig},
        session::Session,
    },
    playback::{
        audio_backend,
        config::{AudioFormat, PlayerConfig},
        mixer::{self, MixerConfig},
        player::Player,
    },
};
use rspotify::{
    AuthCodePkceSpotify, Config, Credentials, OAuth,
    model::{
        AdditionalType, Id, Offset, PlayContextId, PlayableId, PlayableItem, PlaylistId,
        RepeatState, SearchType, TrackId,
    },
    prelude::*,
    scopes,
};
use tokio::sync::{mpsc, oneshot};
use url::Url;

use crate::config::AppConfig;
use crate::model::{
    AlbumView, ArtistView, DeviceView, PlaybackView, PlaylistView, SearchResults, TrackView,
};

type Wake = Arc<dyn Fn() + Send + Sync>;

/// Repeat mode, cycled by the UI.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum RepeatMode {
    Off,
    Context,
    Track,
}

impl RepeatMode {
    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::Context,
            Self::Context => Self::Track,
            Self::Track => Self::Off,
        }
    }
}

/// Requests from the UI to the backend.
#[derive(Debug)]
pub enum Cmd {
    Login {
        client_id: String,
        redirect_uri: String,
    },
    Logout,
    Search(String),
    LoadPlaylists,
    LoadPlaylist {
        id: String,
        offset: u32,
    },
    LoadLiked {
        offset: u32,
    },
    LoadQueue,
    PlayUris {
        uris: Vec<String>,
        offset_uri: Option<String>,
    },
    PlayContext(String),
    EnablePlayer,
    Resume,
    Pause,
    Next,
    Prev,
    SetVolume(u8),
    Seek(u32),
    Shuffle(bool),
    Repeat(RepeatMode),
    Transfer(String),
    RefreshPlayback,
    LoadDevices,
}

/// Notifications from the backend to the UI.
#[derive(Debug)]
pub enum Ev {
    AuthUrl(String),
    LoggedIn(String),
    LoggedOut,
    PlayerReady,
    /// Spotify refused playback because the account lacks Premium.
    NeedsPremium,
    /// Spotify is throttling the app (shared public client quota).
    RateLimited,
    Playlists(Vec<PlaylistView>),
    PlaylistTracks {
        playlist_id: String,
        tracks: Vec<TrackView>,
        total: u32,
        offset: u32,
    },
    Liked {
        tracks: Vec<TrackView>,
        total: u32,
        offset: u32,
    },
    Queue {
        current: Option<TrackView>,
        upcoming: Vec<TrackView>,
    },
    Search(SearchResults),
    Playback(Option<PlaybackView>),
    Devices(Vec<DeviceView>),
    Status(String),
    Error(String),
}

pub struct Backend {
    tx: mpsc::UnboundedSender<Cmd>,
    pub rx: mpsc::UnboundedReceiver<Ev>,
    events: mpsc::UnboundedSender<Ev>,
    wake: Wake,
}

impl Backend {
    /// Starts the backend thread and restores a cached session if possible.
    pub fn spawn(wake: impl Fn() + Send + Sync + 'static) -> Self {
        let wake: Wake = Arc::new(wake);
        if let Some(parent) = AppConfig::token_cache_path().parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        let (tx, mut cmd_rx) = mpsc::unbounded_channel();
        let (ev_tx, ev_rx) = mpsc::unbounded_channel();

        let events = ev_tx.clone();
        let worker_wake = wake.clone();
        std::thread::Builder::new()
            .name("spotify-backend".into())
            .spawn(move || {
                let runtime = tokio::runtime::Builder::new_multi_thread()
                    .worker_threads(2)
                    .enable_all()
                    .build()
                    .expect("failed to build tokio runtime");
                runtime.block_on(async move {
                    let mut worker = Worker {
                        spotify: None,
                        device_id: None,
                        player: None,
                        evs: ev_tx,
                        wake: worker_wake,
                    };
                    worker.restore_session().await;
                    while let Some(cmd) = cmd_rx.recv().await {
                        worker.handle(cmd).await;
                    }
                });
            })
            .expect("failed to spawn backend thread");

        Self {
            tx,
            rx: ev_rx,
            events,
            wake,
        }
    }

    pub fn send(&self, cmd: Cmd) {
        let _ = self.tx.send(cmd);
    }
    pub fn open_spotify(&self, uri: &str) {
        self.launch_spotify(uri, crate::spotify_link::open);
    }

    #[allow(dead_code)]
    pub fn open_spotify_web(&self, uri: &str) {
        self.launch_spotify(uri, crate::spotify_link::open_web);
    }

    fn launch_spotify(&self, uri: &str, opener: fn(&str) -> std::io::Result<()>) {
        let (uri, events, wake) = (uri.to_owned(), self.events.clone(), self.wake.clone());
        std::thread::spawn(move || {
            if opener(&uri).is_err() {
                let _ = events.send(Ev::Error(
                    "Couldn't open Spotify. Check your browser or desktop app.".into(),
                ));
                wake();
            }
        });
    }
}

struct Worker {
    spotify: Option<AuthCodePkceSpotify>,
    device_id: Option<String>,
    player: Option<PlayerHandle>,
    evs: mpsc::UnboundedSender<Ev>,
    wake: Wake,
}

/// The in-app Spotify Connect device powered by librespot.
struct PlayerHandle {
    spirc: Spirc,
}

impl Worker {
    fn emit(&self, ev: Ev) {
        let _ = self.evs.send(ev);
        (self.wake)();
    }

    fn client(&self) -> Result<&AuthCodePkceSpotify> {
        self.spotify
            .as_ref()
            .ok_or_else(|| anyhow!("Not logged in"))
    }

    async fn handle(&mut self, cmd: Cmd) {
        let playback_command = matches!(
            &cmd,
            Cmd::EnablePlayer
                | Cmd::PlayUris { .. }
                | Cmd::PlayContext(_)
                | Cmd::Resume
                | Cmd::Pause
                | Cmd::Next
                | Cmd::Prev
                | Cmd::SetVolume(_)
                | Cmd::Seek(_)
                | Cmd::Shuffle(_)
                | Cmd::Repeat(_)
                | Cmd::Transfer(_)
        );
        if let Err(err) = self.dispatch(cmd).await {
            let message = format!("{err:#}");
            let lower = message.to_lowercase();
            if lower.contains("429") || lower.contains("rate limit") {
                self.emit(Ev::RateLimited);
                self.emit(Ev::Error(
                    "Spotify is rate limiting this app - retry shortly, or use your own Client ID"
                        .into(),
                ));
            } else if playback_command
                && (lower.contains("premium")
                    || lower.contains("restriction violated")
                    || lower.contains("403"))
            {
                self.emit(Ev::NeedsPremium);
                self.emit(Ev::Error(
                    "Spotify didn't allow that action. Playback can continue in the official Spotify app.".into(),
                ));
            } else {
                self.emit(Ev::Error(message));
            }
        }
    }

    async fn dispatch(&mut self, cmd: Cmd) -> Result<()> {
        match cmd {
            Cmd::Login {
                client_id,
                redirect_uri,
            } => self.login(client_id, redirect_uri).await,
            Cmd::Logout => self.logout().await,
            Cmd::Search(query) => self.search(query).await,
            Cmd::LoadPlaylists => self.load_playlists().await,
            Cmd::LoadPlaylist { id, offset } => self.load_playlist(id, offset).await,
            Cmd::LoadLiked { offset } => self.load_liked(offset).await,
            Cmd::LoadQueue => self.load_queue().await,
            Cmd::PlayUris { uris, offset_uri } => self.play_uris(uris, offset_uri).await,
            Cmd::PlayContext(uri) => self.play_context(uri).await,
            Cmd::EnablePlayer => {
                self.start_player().await?;
                self.emit(Ev::PlayerReady);
                let _ = self.refresh_playback().await;
                let _ = self.load_devices().await;
                Ok(())
            }
            Cmd::Resume => self.resume().await,
            Cmd::Pause => self.pause().await,
            Cmd::Next => self.next().await,
            Cmd::Prev => self.prev().await,
            Cmd::SetVolume(volume) => self.set_volume(volume).await,
            Cmd::Seek(position) => self.seek(position).await,
            Cmd::Shuffle(state) => self.shuffle(state).await,
            Cmd::Repeat(mode) => self.repeat(mode).await,
            Cmd::Transfer(device) => self.transfer(device).await,
            Cmd::RefreshPlayback => self.refresh_playback().await,
            Cmd::LoadDevices => self.load_devices().await,
        }
    }

    // ---------------------------------------------------------------- session

    async fn restore_session(&mut self) {
        let cfg = AppConfig::load();
        if cfg.client_id.trim().is_empty() {
            return;
        }
        let spotify = build_client(&cfg);
        let Ok(Some(token)) = spotify.read_token_cache(true).await else {
            return;
        };
        *spotify.token.lock().await.unwrap() = Some(token);

        match spotify.me().await {
            Ok(user) => {
                self.spotify = Some(spotify);
                self.emit(Ev::LoggedIn(display_name(&user)));
                if let Err(err) = self.load_playlists().await {
                    self.emit(Ev::Error(format!("{err:#}")));
                }
            }
            Err(err) => {
                self.emit(Ev::Error(format!("Could not restore session: {err}")));
            }
        }
    }

    async fn login(&mut self, client_id: String, redirect_uri: String) -> Result<()> {
        let client_id = client_id.trim().to_string();
        if client_id.is_empty() {
            bail!("Enter your Spotify Client ID first");
        }
        let cfg = AppConfig {
            client_id,
            redirect_uri: redirect_uri.trim().to_string(),
        };
        cfg.save()?;

        let mut spotify = build_client(&cfg);
        let url = spotify.get_authorize_url(None)?;
        self.emit(Ev::AuthUrl(url.clone()));
        if webbrowser::open(&url).is_err() {
            self.emit(Ev::Status(
                "Couldn't open a browser automatically - use the link shown".into(),
            ));
        }
        self.emit(Ev::Status(
            "Waiting for authorization in the browser…".into(),
        ));

        let (tx, rx) = oneshot::channel();
        spawn_callback_listener(cfg.redirect_uri.clone(), tx);

        let (code, state) = match tokio::time::timeout(Duration::from_secs(300), rx).await {
            Ok(Ok(Ok(pair))) => pair,
            Ok(Ok(Err(msg))) => bail!(msg),
            Ok(Err(_)) => bail!("Login listener stopped unexpectedly"),
            Err(_) => bail!("Login timed out after 5 minutes"),
        };
        if state != spotify.oauth.state {
            bail!("OAuth state mismatch - login aborted");
        }

        spotify.request_token(&code).await?;
        let user = spotify.me().await?;
        self.spotify = Some(spotify);
        self.emit(Ev::LoggedIn(display_name(&user)));
        self.emit(Ev::Status("Logged in to Spotify".into()));

        self.load_playlists().await?;
        Ok(())
    }

    async fn logout(&mut self) -> Result<()> {
        if let Some(player) = self.player.take() {
            let _ = player.spirc.shutdown();
        }
        let _ = std::fs::remove_file(AppConfig::token_cache_path());
        self.spotify = None;
        self.device_id = None;
        self.emit(Ev::LoggedOut);
        Ok(())
    }

    /// Starts librespot in Connect mode so this app is itself a playback device.
    async fn start_player(&mut self) -> Result<()> {
        if self.player.is_some() {
            return Ok(());
        }
        let (token, client_id) = {
            let spotify = self.client()?;
            let guard = spotify.token.lock().await.unwrap();
            let token = guard
                .as_ref()
                .ok_or_else(|| anyhow!("No access token available"))?
                .access_token
                .clone();
            (token, spotify.creds.id.clone())
        };

        let session = Session::new(
            SessionConfig {
                client_id,
                ..Default::default()
            },
            None,
        );
        let credentials = ConnectCredentials::with_access_token(token);

        let mixer_fn = mixer::find(None).ok_or_else(|| anyhow!("No audio mixer available"))?;
        let mixer =
            mixer_fn(MixerConfig::default()).map_err(|e| anyhow!("Audio mixer failed: {e}"))?;

        let backend =
            audio_backend::find(None).ok_or_else(|| anyhow!("No audio backend available"))?;
        let audio_format = AudioFormat::default();
        let player = Player::new(
            PlayerConfig::default(),
            session.clone(),
            mixer.get_soft_volume(),
            move || backend(None, audio_format),
        );

        let connect_config = ConnectConfig {
            name: "Spotify-rs".to_string(),
            device_type: DeviceType::Computer,
            ..Default::default()
        };

        let connect = Spirc::new(connect_config, session, credentials, player, mixer);
        let (spirc, task) = tokio::time::timeout(Duration::from_secs(30), connect)
            .await
            .map_err(|_| anyhow!("Timed out starting the in-app player"))?
            .map_err(|e| anyhow!("Could not start in-app player: {e}"))?;
        tokio::spawn(task);
        self.player = Some(PlayerHandle { spirc });
        self.emit(Ev::Status(
            "Spotify-rs is now a playback device on this machine".into(),
        ));
        Ok(())
    }

    // ----------------------------------------------------------------- browse

    async fn load_playlists(&mut self) -> Result<()> {
        let page = {
            let spotify = self.client()?;
            spotify
                .current_user_playlists_manual(Some(50), None)
                .await?
        };
        let playlists = page
            .items
            .iter()
            .map(|p| PlaylistView {
                id: p.id.id().to_string(),
                uri: p.id.uri(),
                name: p.name.clone(),
                owner: p
                    .owner
                    .display_name
                    .clone()
                    .unwrap_or_else(|| p.owner.id.id().to_string()),
                track_count: p.items.total,
            })
            .collect();
        self.emit(Ev::Playlists(playlists));
        Ok(())
    }

    async fn load_playlist(&mut self, playlist_id: String, offset: u32) -> Result<()> {
        let page = {
            let spotify = self.client()?;
            let id = PlaylistId::from_id(&playlist_id)?;
            spotify
                .playlist_items_manual(id, None, None, Some(100), Some(offset))
                .await?
        };
        let tracks = page
            .items
            .iter()
            .filter_map(|item| match &item.item {
                Some(PlayableItem::Track(track)) => track_view(track),
                _ => None,
            })
            .collect();
        self.emit(Ev::PlaylistTracks {
            playlist_id,
            tracks,
            total: page.total,
            offset,
        });
        Ok(())
    }

    async fn load_liked(&mut self, offset: u32) -> Result<()> {
        let page = {
            let spotify = self.client()?;
            spotify
                .current_user_saved_tracks_manual(None, Some(50), Some(offset))
                .await?
        };
        let tracks = page
            .items
            .iter()
            .filter_map(|saved| track_view(&saved.track))
            .collect();
        self.emit(Ev::Liked {
            tracks,
            total: page.total,
            offset,
        });
        Ok(())
    }

    async fn load_queue(&mut self) -> Result<()> {
        let queue = {
            let spotify = self.client()?;
            spotify.current_user_queue().await?
        };
        let current = match &queue.currently_playing {
            Some(PlayableItem::Track(track)) => track_view(track),
            _ => None,
        };
        let upcoming = queue
            .queue
            .iter()
            .filter_map(|item| match item {
                PlayableItem::Track(track) => track_view(track),
                _ => None,
            })
            .collect();
        self.emit(Ev::Queue { current, upcoming });
        Ok(())
    }

    async fn search(&mut self, query: String) -> Result<()> {
        let query = query.trim().to_string();
        if query.is_empty() {
            return Ok(());
        }
        let (tracks, albums, artists) = {
            let spotify = self.client()?;
            tokio::join!(
                spotify.search(&query, SearchType::Track, None, None, Some(30), None),
                spotify.search(&query, SearchType::Album, None, None, Some(12), None),
                spotify.search(&query, SearchType::Artist, None, None, Some(8), None),
            )
        };

        if albums.is_err()
            && artists.is_err()
            && let Err(err) = &tracks
        {
            bail!("Spotify search unavailable: {err}");
        }
        let mut results = SearchResults::default();
        if let Ok(rspotify::model::SearchResult::Tracks(page)) = tracks {
            results.tracks = page.items.iter().filter_map(track_view).collect();
        }
        if let Ok(rspotify::model::SearchResult::Albums(page)) = albums {
            results.albums = page
                .items
                .iter()
                .map(|album| AlbumView {
                    uri: album.id.as_ref().map(|id| id.uri()).unwrap_or_default(),
                    name: album.name.clone(),
                    artists: join_artists(&album.artists),
                })
                .collect();
        }
        if let Ok(rspotify::model::SearchResult::Artists(page)) = artists {
            results.artists = page
                .items
                .iter()
                .map(|artist| ArtistView {
                    uri: artist.id.uri(),
                    name: artist.name.clone(),
                })
                .collect();
        }
        self.emit(Ev::Search(results));
        Ok(())
    }

    // ----------------------------------------------------------------- player

    async fn play_uris(&mut self, uris: Vec<String>, offset_uri: Option<String>) -> Result<()> {
        let device = self.device_id.clone();
        {
            let spotify = self.client()?;
            let mut ids = Vec::new();
            for uri in &uris {
                if let Some(id) = uri.strip_prefix("spotify:track:") {
                    ids.push(PlayableId::Track(TrackId::from_id(id)?));
                }
            }
            if ids.is_empty() {
                bail!("No playable tracks here");
            }
            spotify
                .start_uris_playback(ids, device.as_deref(), offset_uri.map(Offset::Uri), None)
                .await?;
        }
        self.emit(Ev::Status("Playing".into()));
        let _ = self.refresh_playback().await;
        Ok(())
    }

    async fn play_context(&mut self, uri: String) -> Result<()> {
        let device = self.device_id.clone();
        {
            let spotify = self.client()?;
            let context = parse_context_uri(&uri)?;
            spotify
                .start_context_playback(context, device.as_deref(), None, None)
                .await?;
        }
        self.emit(Ev::Status("Playing".into()));
        let _ = self.refresh_playback().await;
        Ok(())
    }

    async fn resume(&mut self) -> Result<()> {
        let device = self.device_id.clone();
        {
            let spotify = self.client()?;
            spotify.resume_playback(device.as_deref(), None).await?;
        }
        let _ = self.refresh_playback().await;
        Ok(())
    }

    async fn pause(&mut self) -> Result<()> {
        let device = self.device_id.clone();
        {
            let spotify = self.client()?;
            spotify.pause_playback(device.as_deref()).await?;
        }
        let _ = self.refresh_playback().await;
        Ok(())
    }

    async fn next(&mut self) -> Result<()> {
        let device = self.device_id.clone();
        {
            let spotify = self.client()?;
            spotify.next_track(device.as_deref()).await?;
        }
        let _ = self.refresh_playback().await;
        Ok(())
    }

    async fn prev(&mut self) -> Result<()> {
        let device = self.device_id.clone();
        {
            let spotify = self.client()?;
            spotify.previous_track(device.as_deref()).await?;
        }
        let _ = self.refresh_playback().await;
        Ok(())
    }

    async fn set_volume(&mut self, volume: u8) -> Result<()> {
        let device = self.device_id.clone();
        let spotify = self.client()?;
        spotify.volume(volume, device.as_deref()).await?;
        Ok(())
    }

    async fn shuffle(&mut self, state: bool) -> Result<()> {
        let device = self.device_id.clone();
        {
            let spotify = self.client()?;
            spotify.shuffle(state, device.as_deref()).await?;
        }
        self.emit(Ev::Status(
            if state { "Shuffle on" } else { "Shuffle off" }.into(),
        ));
        let _ = self.refresh_playback().await;
        Ok(())
    }

    async fn repeat(&mut self, mode: RepeatMode) -> Result<()> {
        let device = self.device_id.clone();
        let state = match mode {
            RepeatMode::Off => RepeatState::Off,
            RepeatMode::Context => RepeatState::Context,
            RepeatMode::Track => RepeatState::Track,
        };
        {
            let spotify = self.client()?;
            spotify.repeat(state, device.as_deref()).await?;
        }
        self.emit(Ev::Status(format!("Repeat: {mode:?}")));
        let _ = self.refresh_playback().await;
        Ok(())
    }

    async fn seek(&mut self, position_ms: u32) -> Result<()> {
        let device = self.device_id.clone();
        let position = chrono::Duration::milliseconds(i64::from(position_ms));
        {
            let spotify = self.client()?;
            spotify
                .resume_playback(device.as_deref(), Some(position))
                .await?;
        }
        let _ = self.refresh_playback().await;
        Ok(())
    }

    async fn transfer(&mut self, device_id: String) -> Result<()> {
        {
            let spotify = self.client()?;
            spotify.transfer_playback(&device_id, Some(false)).await?;
        }
        self.device_id = Some(device_id);
        self.emit(Ev::Status("Playback device switched".into()));
        let _ = self.refresh_playback().await;
        Ok(())
    }

    async fn refresh_playback(&mut self) -> Result<()> {
        let playback = {
            let spotify = self.client()?;
            spotify
                .current_playback(None, None::<Vec<&AdditionalType>>)
                .await?
        };
        let view = playback.map(playback_view);
        self.emit(Ev::Playback(view));
        Ok(())
    }

    async fn load_devices(&mut self) -> Result<()> {
        let devices = {
            let spotify = self.client()?;
            spotify.device().await?
        };
        let views = devices
            .iter()
            .map(|device| DeviceView {
                id: device.id.clone(),
                name: device.name.clone(),
                is_active: device.is_active,
                volume: device.volume_percent.map(|v| v.min(100) as u8),
            })
            .collect();
        self.emit(Ev::Devices(views));
        Ok(())
    }
}

// ------------------------------------------------------------------ helpers

fn build_client(cfg: &AppConfig) -> AuthCodePkceSpotify {
    let creds = Credentials::new_pkce(&cfg.client_id);
    let oauth = OAuth {
        redirect_uri: cfg.redirect_uri.clone(),
        scopes: scopes!(
            "streaming",
            "user-read-email",
            "user-read-playback-state",
            "user-modify-playback-state",
            "user-library-read",
            "playlist-read-private",
            "playlist-read-collaborative",
            "user-read-private"
        ),
        ..Default::default()
    };
    let config = Config {
        cache_path: AppConfig::token_cache_path(),
        token_cached: true,
        token_refreshing: true,
        ..Default::default()
    };
    AuthCodePkceSpotify::with_config(creds, oauth, config)
}

fn display_name(user: &rspotify::model::PrivateUser) -> String {
    user.display_name
        .clone()
        .unwrap_or_else(|| user.id.id().to_string())
}

fn join_artists(artists: &[rspotify::model::SimplifiedArtist]) -> String {
    artists
        .iter()
        .map(|a| a.name.as_str())
        .collect::<Vec<_>>()
        .join(", ")
}

fn track_view(track: &rspotify::model::FullTrack) -> Option<TrackView> {
    let id = track.id.as_ref()?;
    Some(TrackView {
        uri: id.uri(),
        name: track.name.clone(),
        artists: join_artists(&track.artists),
        album: track.album.name.clone(),
        duration_ms: track.duration.num_milliseconds().max(0) as u32,
    })
}

fn playback_view(playback: rspotify::model::CurrentPlaybackContext) -> PlaybackView {
    let (track_name, artists, duration_ms) = match &playback.item {
        Some(PlayableItem::Track(track)) => (
            track.name.clone(),
            join_artists(&track.artists),
            track.duration.num_milliseconds().max(0) as u32,
        ),
        Some(PlayableItem::Episode(episode)) => (
            episode.name.clone(),
            "Podcast".to_string(),
            episode.duration.num_milliseconds().max(0) as u32,
        ),
        _ => ("Nothing playing".to_string(), String::new(), 0),
    };
    PlaybackView {
        is_playing: playback.is_playing,
        track_name,
        artists,
        progress_ms: playback
            .progress
            .map(|p| p.num_milliseconds().max(0) as u32)
            .unwrap_or(0),
        duration_ms,
        device_name: playback.device.name.clone(),
        device_id: playback.device.id.clone(),
        volume: playback.device.volume_percent.map(|v| v.min(100) as u8),
    }
}

fn parse_context_uri(uri: &str) -> Result<PlayContextId<'_>> {
    if let Some(id) = uri.strip_prefix("spotify:album:") {
        Ok(PlayContextId::Album(rspotify::model::AlbumId::from_id(id)?))
    } else if let Some(id) = uri.strip_prefix("spotify:artist:") {
        Ok(PlayContextId::Artist(rspotify::model::ArtistId::from_id(
            id,
        )?))
    } else if let Some(id) = uri.strip_prefix("spotify:playlist:") {
        Ok(PlayContextId::Playlist(PlaylistId::from_id(id)?))
    } else {
        bail!("Unsupported Spotify context: {uri}")
    }
}

// ------------------------------------------------------------- OAuth callback

fn spawn_callback_listener(
    redirect_uri: String,
    tx: oneshot::Sender<Result<(String, String), String>>,
) {
    std::thread::Builder::new()
        .name("oauth-callback".into())
        .spawn(move || {
            let _ = tx.send(listen_for_callback(&redirect_uri));
        })
        .ok();
}

fn listen_for_callback(redirect_uri: &str) -> Result<(String, String), String> {
    let url = Url::parse(redirect_uri).map_err(|e| format!("Invalid redirect URI: {e}"))?;
    let host = url.host_str().unwrap_or("127.0.0.1").to_string();
    let port = url.port_or_known_default().unwrap_or(8888);
    let listener = TcpListener::bind((host.as_str(), port))
        .map_err(|e| format!("Could not listen on {host}:{port}: {e}"))?;
    listener
        .set_nonblocking(true)
        .map_err(|e| format!("Could not configure login listener: {e}"))?;

    let deadline = Instant::now() + Duration::from_secs(300);
    loop {
        if Instant::now() > deadline {
            return Err("Login timed out".into());
        }
        match listener.accept() {
            Ok((mut stream, _)) => {
                let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
                if let Some(result) = handle_callback_request(&mut stream) {
                    return result;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(100));
            }
            Err(e) => return Err(format!("Login listener error: {e}")),
        }
    }
}

fn handle_callback_request(stream: &mut TcpStream) -> Option<Result<(String, String), String>> {
    let mut buf = [0u8; 8192];
    let read = stream.read(&mut buf).ok()?;
    if read == 0 {
        return None;
    }
    let request = String::from_utf8_lossy(&buf[..read]);
    let path = request
        .lines()
        .next()?
        .split_whitespace()
        .nth(1)?
        .to_string();
    let url = Url::parse(&format!("http://127.0.0.1{path}")).ok()?;
    let params: HashMap<String, String> = url
        .query_pairs()
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();

    if let Some(error) = params.get("error") {
        respond(
            stream,
            200,
            "Login failed",
            &format!(
                "<div class=\"badge\">✕</div><h1>Login failed</h1>\
                 <p>{}</p><p>Return to Spotify-rs and try again.</p>",
                html_escape(error)
            ),
            false,
        );
        return Some(Err(format!("Spotify authorization failed: {error}")));
    }
    if let Some(code) = params.get("code") {
        respond(
            stream,
            200,
            "Login complete",
            "<div class=\"badge\">✓</div><h1>You're logged in</h1>\
             <p>You can close this tab and return to Spotify-rs.</p>",
            true,
        );
        return Some(Ok((
            code.clone(),
            params.get("state").cloned().unwrap_or_default(),
        )));
    }

    respond(stream, 404, "Not found", "<h1>Not found</h1>", false);
    None
}

fn respond(stream: &mut TcpStream, status: u16, title: &str, body: &str, success: bool) {
    let reason = if status == 200 { "OK" } else { "Not Found" };
    let class = if success { "ok" } else { "fail" };
    let html = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\">\
         <meta name=\"viewport\" content=\"width=device-width,initial-scale=1\">\
         <title>{title}</title><style>\
         :root{{color-scheme:dark}}\
         body{{background:#121212;color:#fff;font-family:-apple-system,'Circular',\
         Helvetica,Arial,sans-serif;display:flex;align-items:center;justify-content:center;\
         min-height:100vh;margin:0}}\
         .card{{max-width:420px;padding:48px 32px;text-align:center}}\
         .badge{{width:72px;height:72px;border-radius:50%;display:flex;align-items:center;\
         justify-content:center;margin:0 auto 28px;font-size:36px;font-weight:700}}\
         .ok .badge{{background:#1DB954;color:#000}}\
         .fail .badge{{background:#e94c4c;color:#fff}}\
         h1{{font-size:26px;margin:0 0 10px;letter-spacing:-.02em}}\
         p{{color:#a7a7a7;font-size:14px;line-height:1.6;margin:0 0 6px}}\
         .logo{{margin-top:40px;font-weight:700;font-size:12px;letter-spacing:.12em;\
         color:#1DB954}}\
         </style></head><body><main class=\"card {class}\">{body}\
         <div class=\"logo\">SPOTIFY-RS</div></main></body></html>"
    );
    let _ = write!(
        stream,
        "HTTP/1.1 {status} {reason}\r\nContent-Type: text/html; charset=utf-8\r\n\
         Content-Length: {}\r\nConnection: close\r\n\r\n{html}",
        html.len()
    );
    let _ = stream.flush();
}

fn html_escape(text: &str) -> String {
    text.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

#[cfg(test)]
mod tests {
    use super::{html_escape, parse_context_uri};
    use rspotify::model::PlayContextId;

    #[test]
    fn escapes_html() {
        assert_eq!(html_escape("<script>\"&"), "&lt;script&gt;&quot;&amp;");
    }

    #[test]
    fn parses_context_uris() {
        let album = parse_context_uri("spotify:album:4aawyAB9vmqN3uQ7FjRGTy").unwrap();
        assert!(matches!(album, PlayContextId::Album(_)));

        let playlist = parse_context_uri("spotify:playlist:37i9dQZF1DXcBWIGoYBM5M").unwrap();
        assert!(matches!(playlist, PlayContextId::Playlist(_)));

        assert!(parse_context_uri("spotify:track:4uLU6hMCjMI75M1A2tKUQC").is_err());
        assert!(parse_context_uri("not-a-uri").is_err());
    }
}
