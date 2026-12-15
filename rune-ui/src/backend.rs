//! Spotify backend running on its own tokio runtime.
//!
//! The UI sends [`Cmd`]s over a channel and receives [`Ev`]s. All network
//! calls, OAuth handling and token caching happen here, never on the UI thread.

use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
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
        config::{AudioFormat, Bitrate, PlayerConfig},
        mixer::{self, MixerConfig},
        player::Player,
    },
};
use rspotify::{
    AuthCodePkceSpotify, CallbackError, Config, Credentials, OAuth, Token, TokenCallback,
    model::{
        AdditionalType, Id, Offset, PlayContextId, PlayableId, PlayableItem, PlaylistId,
        RepeatState, SearchType, TrackId,
    },
    prelude::*,
    scopes,
};
use tokio::sync::{mpsc, oneshot};
use url::Url;

use crate::config::{AppConfig, SpotifyQuality, usable_client_id};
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
    Quality(SpotifyQuality),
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
    SearchDone {
        query: String,
        results: SearchResults,
    },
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
    stop: Option<oneshot::Sender<()>>,
}

impl Backend {
    /// One active worker, using only the selected profile's app registration and saved session.
    pub fn spawn_for_profile(
        profile_dir: Option<PathBuf>,
        quality: SpotifyQuality,
        wake: impl Fn() + Send + Sync + 'static,
    ) -> Self {
        let wake: Wake = Arc::new(wake);
        let (tx, mut cmd_rx) = mpsc::unbounded_channel();
        let (ev_tx, ev_rx) = mpsc::unbounded_channel();
        let (stop, stopped) = oneshot::channel();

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
                    let cache_path = AppConfig::token_cache_path_for(profile_dir.as_deref());
                    let mut worker = Worker {
                        spotify: None,
                        device_id: None,
                        player: None,
                        profile_dir,
                        cache_path,
                        quality,
                        evs: ev_tx,
                        wake: worker_wake,
                    };
                    tokio::select! {
                        biased;
                        _ = stopped => {}
                        _ = async {
                            worker.restore_session().await;
                            while let Some(cmd) = cmd_rx.recv().await {
                                worker.handle(cmd).await;
                            }
                        } => {}
                    }
                    worker.stop_player().await;
                });
            })
            .expect("failed to spawn backend thread");

        Self {
            tx,
            rx: ev_rx,
            events,
            wake,
            stop: Some(stop),
        }
    }

    pub fn send(&self, cmd: Cmd) {
        let _ = self.tx.send(cmd);
    }
    pub fn open_spotify_web(&self, uri: &str) {
        let (uri, events, wake) = (uri.to_owned(), self.events.clone(), self.wake.clone());
        std::thread::spawn(move || {
            if crate::spotify_link::open_web(&uri).is_err() {
                let _ = events.send(Ev::Error(
                    "Couldn't open the Spotify Web Player in your browser.".into(),
                ));
                wake();
            }
        });
    }
}

impl Drop for Backend {
    fn drop(&mut self) {
        if let Some(stop) = self.stop.take() {
            let _ = stop.send(());
        }
    }
}

struct Worker {
    spotify: Option<AuthCodePkceSpotify>,
    device_id: Option<String>,
    player: Option<PlayerHandle>,
    profile_dir: Option<PathBuf>,
    cache_path: PathBuf,
    quality: SpotifyQuality,
    evs: mpsc::UnboundedSender<Ev>,
    wake: Wake,
}

/// The in-app Spotify Connect device powered by librespot.
struct PlayerHandle {
    spirc: Spirc,
    task: tokio::task::JoinHandle<()>,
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
        // Spotify may omit a replacement refresh token. The file retains the previous one;
        // keep the rspotify client's in-memory copy usable for its next refresh too.
        if let Some(client) = &self.spotify {
            let mut guard = client.token.lock().await.unwrap();
            if let Some(token) = guard.as_mut()
                && token.refresh_token.is_none()
                && let Ok(Some(cached)) = AppConfig::load_spotify_token(
                    &self.cache_path,
                    &client.creds.id,
                    self.profile_dir.is_none(),
                )
            {
                token.refresh_token = cached.refresh_token;
            }
        }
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
                    "Spotify didn't allow in-app playback. You can use the Web Player without installing Spotify.".into(),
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
            Cmd::Quality(quality) => {
                // librespots reads bitrate when its native player is constructed.
                self.quality = quality;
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
        let cfg = AppConfig::load_for(self.profile_dir.as_deref());
        if !usable_client_id(&cfg.client_id) {
            return;
        }
        let Ok(Some(token)) = AppConfig::load_spotify_token(
            &self.cache_path,
            &cfg.client_id,
            self.profile_dir.is_none(),
        ) else {
            return;
        };
        let (spotify, _) = build_client(&cfg, &self.cache_path, token.refresh_token.clone(), true);
        if !spotify.oauth.scopes.is_subset(&token.scopes) {
            return;
        }
        *spotify.token.lock().await.unwrap() = Some(token);

        match spotify.me().await {
            Ok(user) => {
                self.spotify = Some(spotify);
                self.emit(Ev::LoggedIn(display_name(&user)));
                if let Err(err) = self.load_playlists().await {
                    self.emit(Ev::Error(format!("{err:#}")));
                }
            }
            Err(err) => self.emit(Ev::Error(format!("Could not restore session: {err}"))),
        }
    }

    async fn login(&mut self, client_id: String, redirect_uri: String) -> Result<()> {
        let client_id = client_id.trim().to_string();
        if !usable_client_id(&client_id) {
            bail!("Enter the client ID for your own Spotify app");
        }
        let cfg = AppConfig {
            client_id,
            redirect_uri: redirect_uri.trim().to_string(),
        };

        let (mut spotify, allow_persist) = build_client(&cfg, &self.cache_path, None, false);
        let mut url = Url::parse(&spotify.get_authorize_url(None)?)?;
        url.query_pairs_mut().append_pair("show_dialog", "true");
        let url: String = url.into();
        // Acquire the listener first. This future owns it, so switching profiles drops it even
        // while the official browser login is open.
        let (listener, callback_path) = bind_callback(&cfg.redirect_uri)?;
        self.emit(Ev::AuthUrl(url.clone()));
        let opened = tokio::task::spawn_blocking(move || webbrowser::open(&url).is_ok())
            .await
            .unwrap_or(false);
        if !opened {
            self.emit(Ev::Status(
                "Couldn't open a browser automatically - use the link shown".into(),
            ));
        }
        self.emit(Ev::Status(
            "Waiting for authorization in the browser…".into(),
        ));

        let code = tokio::time::timeout(
            Duration::from_secs(300),
            listen_for_callback(listener, callback_path, &spotify.oauth.state),
        )
        .await
        .map_err(|_| anyhow!("Login timed out after 5 minutes"))??;

        spotify.request_token(&code).await?;
        let user = spotify.me().await?;
        {
            let token = spotify.token.lock().await.unwrap();
            let token = token
                .as_ref()
                .ok_or_else(|| anyhow!("Spotify didn't return a token"))?;
            cfg.save_for(self.profile_dir.as_deref())?;
            AppConfig::save_spotify_token(&self.cache_path, &cfg.client_id, token)?;
        }
        allow_persist.store(true, Ordering::Relaxed);
        self.stop_player().await;
        self.spotify = Some(spotify);
        self.emit(Ev::LoggedIn(display_name(&user)));
        self.emit(Ev::Status("Logged in to Spotify".into()));

        self.load_playlists().await?;
        Ok(())
    }

    async fn stop_player(&mut self) {
        if let Some(PlayerHandle { spirc, mut task }) = self.player.take() {
            let _ = spirc.shutdown();
            if tokio::time::timeout(Duration::from_millis(750), &mut task)
                .await
                .is_err()
            {
                task.abort();
            }
        }
        self.device_id = None;
    }

    async fn logout(&mut self) -> Result<()> {
        self.stop_player().await;
        match std::fs::remove_file(&self.cache_path) {
            Ok(()) => {}
            Err(err) if err.kind() == std::io::ErrorKind::NotFound => {}
            Err(_) => bail!("Couldn't remove this profile's saved Spotify sign-in"),
        }
        self.spotify = None;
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
        let device_id = session.device_id().to_owned();
        let credentials = ConnectCredentials::with_access_token(token);

        let mixer_fn = mixer::find(None).ok_or_else(|| anyhow!("No audio mixer available"))?;
        let mixer =
            mixer_fn(MixerConfig::default()).map_err(|e| anyhow!("Audio mixer failed: {e}"))?;

        let backend =
            audio_backend::find(None).ok_or_else(|| anyhow!("No audio backend available"))?;
        let audio_format = AudioFormat::default();
        let player = Player::new(
            PlayerConfig {
                bitrate: match self.quality {
                    SpotifyQuality::Low96 => Bitrate::Bitrate96,
                    SpotifyQuality::Standard160 => Bitrate::Bitrate160,
                    SpotifyQuality::High320 => Bitrate::Bitrate320,
                },
                ..PlayerConfig::default()
            },
            session.clone(),
            mixer.get_soft_volume(),
            move || backend(None, audio_format),
        );

        let connect_config = ConnectConfig {
            name: "Stillwave".to_string(),
            device_type: DeviceType::Computer,
            ..Default::default()
        };

        let connect = Spirc::new(connect_config, session, credentials, player, mixer);
        let (spirc, task) = tokio::time::timeout(Duration::from_secs(30), connect)
            .await
            .map_err(|_| anyhow!("Timed out starting the in-app player"))?
            .map_err(|e| anyhow!("Could not start in-app player: {e}"))?;
        let task = tokio::spawn(task);
        self.player = Some(PlayerHandle { spirc, task });
        self.device_id = Some(device_id);
        self.emit(Ev::Status(
            "Stillwave is now the selected playback device. Choose a track to play.".into(),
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
        let term = query.trim();
        if term.is_empty() {
            return Ok(());
        }
        let (tracks, albums, artists) = {
            let spotify = self.client()?;
            tokio::join!(
                spotify.search(term, SearchType::Track, None, None, Some(30), None),
                spotify.search(term, SearchType::Album, None, None, Some(12), None),
                spotify.search(term, SearchType::Artist, None, None, Some(8), None),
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
        self.emit(Ev::SearchDone { query, results });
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
            spotify.seek_track(position, device.as_deref()).await?;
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

fn build_client(
    cfg: &AppConfig,
    cache_path: &Path,
    initial_refresh: Option<String>,
    persist: bool,
) -> (AuthCodePkceSpotify, Arc<AtomicBool>) {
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
    let allow_persist = Arc::new(AtomicBool::new(persist));
    let save = Arc::clone(&allow_persist);
    let cache_path = cache_path.to_owned();
    let client_id = cfg.client_id.clone();
    let previous_refresh = Mutex::new(initial_refresh);
    let config = Config {
        // The library's default writer creates files with the process umask. Use an atomic,
        // owner-only writer, also on refresh.
        token_cached: false,
        token_refreshing: true,
        token_callback_fn: Arc::new(Some(TokenCallback(Box::new(move |mut token: Token| {
            let error = || {
                CallbackError::CustomizedError(
                    "Could not save the profile's Spotify sign-in".into(),
                )
            };
            let mut previous = previous_refresh.lock().map_err(|_| error())?;
            if token.refresh_token.is_none() {
                token.refresh_token.clone_from(&previous);
            }
            if save.load(Ordering::Relaxed) {
                AppConfig::save_spotify_token(&cache_path, &client_id, &token)
                    .map_err(|_| error())?;
            }
            *previous = token.refresh_token;
            Ok(())
        })))),
        ..Default::default()
    };
    (
        AuthCodePkceSpotify::with_config(creds, oauth, config),
        allow_persist,
    )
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

fn callback_destination(redirect_uri: &str) -> Result<(SocketAddr, String)> {
    let url = Url::parse(redirect_uri).map_err(|_| anyhow!("Invalid Spotify callback URL"))?;
    let ip: std::net::IpAddr = match url.host() {
        Some(url::Host::Ipv4(ip)) => ip.into(),
        Some(url::Host::Ipv6(ip)) => ip.into(),
        _ => bail!("Use an explicit loopback address for the Spotify callback"),
    };
    let Some(port) = url.port().filter(|p| *p > 0) else {
        bail!("Set a nonzero port in the Spotify callback URL");
    };
    if url.scheme() != "http"
        || !ip.is_loopback()
        || !url.username().is_empty()
        || url.password().is_some()
        || url.query().is_some()
        || url.fragment().is_some()
    {
        bail!("Use a local HTTP callback such as http://127.0.0.1:5588/login");
    }
    Ok((SocketAddr::new(ip, port), url.path().to_owned()))
}

fn bind_callback(redirect_uri: &str) -> Result<(TcpListener, String)> {
    let (address, path) = callback_destination(redirect_uri)?;
    let listener = TcpListener::bind(address)
        .map_err(|e| anyhow!("Could not listen on the Spotify callback port: {e}"))?;
    listener.set_nonblocking(true)?;
    Ok((listener, path))
}

pub(crate) async fn listen_for_callback(
    listener: TcpListener,
    callback_path: String,
    expected_state: &str,
) -> Result<String> {
    loop {
        match listener.accept() {
            Ok((mut stream, peer)) if peer.ip().is_loopback() => {
                stream.set_nonblocking(true)?;
                let mut bytes = Vec::new();
                let deadline = Instant::now() + Duration::from_secs(1);
                let mut chunk = [0_u8; 1024];
                while bytes.len() < 8192 && Instant::now() < deadline {
                    match stream.read(&mut chunk) {
                        Ok(0) => break,
                        Ok(n) => {
                            bytes.extend_from_slice(&chunk[..n]);
                            if bytes.windows(4).any(|end| end == b"\r\n\r\n") {
                                break;
                            }
                        }
                        Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                            tokio::time::sleep(Duration::from_millis(20)).await;
                        }
                        Err(_) => break,
                    }
                }
                if let Some(result) =
                    handle_callback_request(&mut stream, &bytes, &callback_path, expected_state)
                {
                    return result;
                }
            }
            Ok(_) => {}
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                tokio::time::sleep(Duration::from_millis(30)).await;
            }
            Err(err) => return Err(anyhow!("Spotify callback listener stopped: {err}")),
        }
    }
}

fn callback_params(
    request: &[u8],
    callback_path: &str,
    expected_state: &str,
) -> Option<HashMap<String, String>> {
    let request = std::str::from_utf8(request).ok()?;
    if !request.contains("\r\n\r\n") {
        return None;
    }
    let mut line = request.lines().next()?.split_whitespace();
    if line.next()? != "GET" {
        return None;
    }
    let target = line.next()?;
    if !target.starts_with('/') || target.starts_with("//") {
        return None;
    }
    let url = Url::parse(&format!("http://127.0.0.1{target}")).ok()?;
    if url.path() != callback_path || url.fragment().is_some() {
        return None;
    }
    let mut params = HashMap::new();
    for (key, value) in url.query_pairs() {
        if params
            .insert(key.into_owned(), value.into_owned())
            .is_some()
        {
            return None;
        }
    }
    (params.get("state")?.as_str() == expected_state).then_some(params)
}

fn handle_callback_request(
    stream: &mut TcpStream,
    request: &[u8],
    callback_path: &str,
    expected_state: &str,
) -> Option<Result<String>> {
    // An old profile's browser tab or any unrelated browser request must not end this login.
    let Some(params) = callback_params(request, callback_path, expected_state) else {
        respond(
            stream,
            404,
            "Sign-in no longer active",
            "<h1>This sign-in is no longer active.</h1><p>Return to Stillwave to open the current link.</p>",
            false,
        );
        return None;
    };

    if params.contains_key("error") {
        respond(
            stream,
            200,
            "Login failed",
            "<div class=\"badge\">✕</div><h1>Authorization was not completed</h1>\
             <p>Return to Stillwave and try again.</p>",
            false,
        );
        return Some(Err(anyhow!("Spotify authorization was not completed")));
    }
    if let Some(code) = params.get("code").filter(|code| !code.is_empty()) {
        respond(
            stream,
            200,
            "Authorization received",
            "<div class=\"badge\">✓</div><h1>Authorization received</h1>\
             <p>You can close this tab and check your sign-in in Stillwave.</p>",
            true,
        );
        return Some(Ok(code.clone()));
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
         Content-Length: {}\r\nCache-Control: no-store\r\nReferrer-Policy: no-referrer\r\nConnection: close\r\n\r\n{html}",
        html.len()
    );
    let _ = stream.flush();
}

#[cfg(test)]
mod tests {
    use super::{callback_destination, callback_params, parse_context_uri};
    use rspotify::model::PlayContextId;

    #[test]
    fn callback_is_loopback_only_and_ignores_old_profile_state() {
        assert!(callback_destination("http://127.0.0.1:5588/login").is_ok());
        assert!(callback_destination("http://[::1]:5588/login").is_ok());
        assert!(callback_destination("http://0.0.0.0:5588/login").is_err());
        assert!(callback_destination("http://localhost:5588/login").is_err());
        let request = |target| format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1:5588\r\n\r\n");
        let parse =
            |target| callback_params(request(target).as_bytes(), "/login", "new-profile-state");
        assert!(parse("/login?code=old&state=old-profile-state").is_none());
        assert!(parse("/login?error=access_denied&state=old-profile-state").is_none());
        assert!(parse("/wrong?code=fake&state=new-profile-state").is_none());
        assert!(parse("/login?code=fake&state=new-profile-state&state=other").is_none());
        assert_eq!(
            parse("/login?code=good&state=new-profile-state")
                .unwrap()
                .get("code")
                .map(String::as_str),
            Some("good")
        );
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
