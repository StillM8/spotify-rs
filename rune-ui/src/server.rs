//! A read-only OpenSubsonic source for user-owned files. No Spotify data passes through it.
use openssl::{
    hash::{Hasher, MessageDigest},
    rand::rand_bytes,
};
use reqwest::{Client, Response};
use rune::{SecretInput, SecretString, TextEdit};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    net::IpAddr,
    path::{Path, PathBuf},
    sync::{Arc, mpsc},
    time::Duration,
};
use tempfile::NamedTempFile;
use url::Url;

const MAX_TRACK: u64 = 128 * 1024 * 1024;
const MAX_REPLY: u64 = 1024 * 1024;

pub struct Source {
    pub address: TextEdit,
    pub username: TextEdit,
    pub password: SecretInput,
    pub api_key_mode: bool,
    pub query: TextEdit,
    pub tracks: Vec<Track>,
    pub browse_tracks: Vec<Track>,
    pub browse_status: Option<String>,
    browse_attempted: bool,
    browsing: bool,
    pub current_track: Option<String>,
    pub status: String,
    pub busy: bool,
    pub connected: bool,
    settings_file: Option<PathBuf>,
    downloads_dir: Option<PathBuf>,
    proxy: Option<Url>,
    connection: Option<Arc<Connection>>,
    replies: Option<PendingRequest>,
}

struct PendingRequest {
    results: mpsc::Receiver<Result<Reply, String>>,
    // Dropping this handle cancels the HTTP future, not just delivery of its result.
    _cancel: tokio::sync::oneshot::Sender<()>,
    playback: bool,
}

impl Default for Source {
    fn default() -> Self {
        Self {
            address: TextEdit::new(""),
            username: TextEdit::new(""),
            password: SecretInput::new(""),
            api_key_mode: false,
            query: TextEdit::new(""),
            tracks: Vec::new(),
            browse_tracks: Vec::new(),
            browse_status: None,
            browse_attempted: false,
            browsing: false,
            current_track: None,
            status: String::new(),
            busy: false,
            connected: false,
            settings_file: None,
            downloads_dir: None,
            proxy: None,
            connection: None,
            replies: None,
        }
    }
}

#[derive(Clone, Deserialize)]
pub struct Track {
    id: String,
    pub title: String,
    #[serde(default)]
    pub artist: String,
    #[serde(default)]
    pub suffix: String,
}

impl Track {
    pub fn id(&self) -> &str {
        &self.id
    }
    /// The FLAC-only progressive path is a desktop feature until Android's
    /// independent audio output and service lifecycle pass verification.
    pub fn can_stream(&self) -> bool {
        cfg!(not(target_os = "android")) && self.ext() == Some("flac")
    }

    fn ext(&self) -> Option<&'static str> {
        if self.suffix.eq_ignore_ascii_case("flac") {
            Some("flac")
        } else if self.suffix.eq_ignore_ascii_case("mp3") {
            Some("mp3")
        } else {
            None
        }
    }
}

pub enum Reply {
    Connected,
    Tracks(Vec<Track>),
    Browse(Vec<Track>),
    Audio(NamedTempFile, bool, Track),
    #[cfg(not(target_os = "android"))]
    Stream(crate::progressive_http::StreamSource, Track),
}

enum Action {
    Connect,
    Search(String),
    Browse,
    Audio(Track, bool, Option<PathBuf>),
    #[cfg(not(target_os = "android"))]
    Seek(Track, crate::progressive_decode::StreamSeek),
}

impl Action {
    #[cfg(not(target_os = "android"))]
    fn stream_spec(&self) -> Option<(&Track, Option<crate::progressive_decode::StreamSeek>)> {
        match self {
            Self::Audio(track, false, _) if track.can_stream() => Some((track, None)),
            Self::Seek(track, seek) => Some((track, Some(*seek))),
            _ => None,
        }
    }

    fn is_playback(&self) -> bool {
        #[cfg(not(target_os = "android"))]
        if self.stream_spec().is_some() {
            return true;
        }
        matches!(self, Self::Audio(_, false, _))
    }
}

struct Connection {
    base: Url,
    auth: Auth,
    proxy: Option<Url>,
}

enum Auth {
    Salted { user: String, secret: SecretString },
    ApiKey(SecretString),
}

impl Source {
    /// A non-default profile can never fall back to the original global paths.
    pub fn scope(&mut self, profile_root: Option<&Path>, legacy: bool) {
        self.settings_file = if legacy {
            settings_path()
        } else {
            profile_root.map(|root| root.join("music-source.json"))
        };
        self.downloads_dir = if legacy {
            dirs::data_dir().map(|root| root.join("spotify-rs/downloads"))
        } else {
            profile_root.map(|root| root.join("downloads"))
        };
    }

    pub fn set_https_proxy(&mut self, value: Option<&str>) {
        let proxy = value
            .and_then(|value| Url::parse(value).ok())
            .filter(|url| {
                url.scheme() == "https"
                    && url.host_str().is_some()
                    && url.username().is_empty()
                    && url.password().is_none()
                    && url.query().is_none()
                    && url.fragment().is_none()
                    && (url.path().is_empty() || url.path() == "/")
            });
        if self.proxy != proxy {
            self.proxy = proxy;
            if self.connected || self.busy {
                self.disconnect();
                self.status =
                    "Proxy setting changed. Reconnect your music server to use it.".into();
            }
        }
    }

    pub fn downloads_bytes(&self) -> u64 {
        self.downloads_dir
            .as_ref()
            .and_then(|dir| fs::read_dir(dir).ok())
            .into_iter()
            .flatten()
            .flatten()
            .take(10_000)
            .filter_map(|entry| {
                if !entry.file_type().ok()?.is_file() {
                    return None;
                }
                Some(entry.metadata().ok()?.len())
            })
            .fold(0u64, u64::saturating_add)
    }

    pub fn load_settings(&mut self) {
        let Some(path) = self.settings_file.as_ref() else {
            return;
        };
        if !fs::metadata(&path).is_ok_and(|m| m.is_file() && m.len() <= 16 * 1024) {
            return;
        }
        let Ok(raw) = fs::read(path) else {
            return;
        };
        let Ok(config) = serde_json::from_slice::<SavedSource>(&raw) else {
            return;
        };
        if let Ok(url) = validate_base(&config.address) {
            self.address = TextEdit::new(url.to_string());
            self.username = TextEdit::new(config.username);
            self.api_key_mode = config.api_key_mode;
        }
    }

    pub fn remember_settings(&self) -> std::io::Result<()> {
        let path = self
            .settings_file
            .as_ref()
            .ok_or_else(|| std::io::Error::other("No app settings directory"))?;
        let dir = path
            .parent()
            .ok_or_else(|| std::io::Error::other("No parent settings directory"))?;
        fs::create_dir_all(dir)?;
        let Some(connection) = &self.connection else {
            return Ok(());
        };
        let mut out = NamedTempFile::new_in(dir)?;
        serde_json::to_writer(
            &mut out,
            &SavedSource {
                address: connection.base.to_string(),
                username: match &connection.auth {
                    Auth::Salted { user, .. } => user.clone(),
                    Auth::ApiKey(_) => String::new(),
                },
                api_key_mode: matches!(&connection.auth, Auth::ApiKey(_)),
            },
        )?;
        out.as_file().sync_all()?;
        out.persist(path).map_err(|e| e.error)?;
        Ok(())
    }

    pub fn connect(&mut self) {
        if self.busy {
            return;
        }
        let base = match validate_base(&self.address.text) {
            Ok(base) => base,
            Err(error) => {
                self.status = error;
                return;
            }
        };
        let user = self.username.text.trim().to_owned();
        if (!self.api_key_mode && user.is_empty()) || self.password.expose_secret(|p| p.is_empty())
        {
            self.status = if self.api_key_mode {
                "Enter a server API key."
            } else {
                "Enter a server username and password."
            }
            .into();
            return;
        }
        let secret = std::mem::replace(&mut self.password, SecretInput::new(""))
            .expose_secret(|password| SecretString::new(password.to_owned()));
        self.connected = false;
        self.tracks.clear();
        self.clear_browse();
        self.current_track = None;
        let auth = if self.api_key_mode {
            Auth::ApiKey(secret)
        } else {
            Auth::Salted { user, secret }
        };
        let proxy = if base.scheme() == "https" {
            self.proxy.clone()
        } else {
            None
        };
        self.connection = Some(Arc::new(Connection { base, auth, proxy }));
        self.dispatch(Action::Connect, "Checking your server…");
    }

    pub fn disconnect(&mut self) {
        self.replies = None;
        self.connection = None;
        self.connected = false;
        self.busy = false;
        self.password = SecretInput::new("");
        self.tracks.clear();
        self.clear_browse();
        self.current_track = None;
        self.status = "Disconnected.".into();
    }

    fn clear_browse(&mut self) {
        self.browse_tracks.clear();
        self.browse_status = None;
        self.browse_attempted = false;
        self.browsing = false;
    }

    pub fn browse(&mut self, refresh: bool) {
        if !self.connected || self.busy || (!refresh && self.browse_attempted) {
            return;
        }
        self.browse_attempted = true;
        self.browsing = true;
        self.browse_status = Some("Loading tracks from your server…".into());
        self.dispatch(Action::Browse, "Loading tracks from your server…");
        if !self.busy {
            self.report_error(self.status.clone());
        }
    }

    pub fn finish_browse(&mut self, tracks: Vec<Track>) {
        self.browsing = false;
        self.browse_status = tracks.is_empty().then(|| "No MP3 or FLAC tracks were returned.".into());
        self.browse_tracks = tracks;
        self.status.clear();
    }

    pub fn report_error(&mut self, error: String) {
        if self.browsing {
            self.browsing = false;
            self.browse_status = Some(error.clone());
        }
        self.status = error;
    }

    pub fn search(&mut self) {
        let query = self.query.text.trim().to_owned();
        if self.connected && !query.is_empty() {
            self.dispatch(Action::Search(query), "Searching your server…");
        }
    }

    pub fn request(&mut self, track: Track, save: bool) {
        if !self.connected || track.ext().is_none() {
            return;
        }
        if !save {
            self.cancel_playback();
        }
        let dir = if save {
            match self.downloads_dir.clone() {
                Some(root) => Some(root),
                None => {
                    self.status = "Couldn’t locate your app data folder.".into();
                    return;
                }
            }
        } else {
            None
        };
        let status = if save {
            "Downloading to this device…"
        } else if track.can_stream() {
            "Starting FLAC stream…"
        } else {
            "Buffering the full track from your server…"
        };
        self.dispatch(Action::Audio(track, save, dir), status);
    }

    /// Start a fresh authenticated raw representation for the current
    /// authorized track. This is initiated only by an explicit user seek.
    #[cfg(not(target_os = "android"))]
    pub(crate) fn request_seek(
        &mut self,
        track: Track,
        target_ms: u32,
        identity: crate::progressive_decode::FlacIdentity,
    ) -> Result<(), String> {
        if !self.connected || self.connection.is_none() {
            return Err("Reconnect to your server before seeking.".into());
        }
        if !track.can_stream() {
            return Err("This server track does not support progressive seeking.".into());
        }
        let seek = identity.seek(target_ms).map_err(|error| error.to_string())?;
        if self.busy && !self.is_buffering() {
            return Err("The server is busy. Try seeking again when the current request finishes.".into());
        }
        self.cancel_playback();
        self.dispatch(Action::Seek(track, seek), "Seeking in the FLAC stream…");
        if self.is_buffering() {
            Ok(())
        } else {
            Err(self.status.clone())
        }
    }

    pub fn is_buffering(&self) -> bool {
        self.replies.as_ref().is_some_and(|request| request.playback)
    }

    pub fn cancel_playback(&mut self) -> bool {
        if !self.is_buffering() {
            return false;
        }
        self.replies = None;
        self.busy = false;
        self.status.clear();
        true
    }

    fn dispatch(&mut self, action: Action, status: &str) {
        if self.busy {
            return;
        }
        let Some(connection) = self.connection.clone() else {
            return;
        };
        let (send, receive) = mpsc::channel();
        let playback = action.is_playback();
        let (cancel, mut cancelled) = tokio::sync::oneshot::channel();
        self.replies = Some(PendingRequest {
            results: receive,
            _cancel: cancel,
            playback,
        });
        self.busy = true;
        self.status = status.into();
        if std::thread::Builder::new()
            .name("self-hosted-music".into())
            .spawn(move || {
                let runtime = match tokio::runtime::Builder::new_current_thread()
                    .enable_all()
                    .build()
                {
                    Ok(runtime) => runtime,
                    Err(_) => {
                        let _ = send.send(Err("Couldn’t start the network worker.".into()));
                        return;
                    }
                };
                runtime.block_on(async {
                    #[cfg(not(target_os = "android"))]
                    if let Some((track, seek)) = action.stream_spec() {
                        let request = connection.client(true).and_then(|client| {
                            connection.request(
                                &client,
                                "stream",
                                &[("id", track.id()), ("format", "raw")],
                            )
                        });
                        match request {
                            Ok(request) => {
                                let track = track.clone();
                                crate::progressive_http::run(request, cancelled, seek, move |outcome| {
                                    let _ =
                                        send.send(outcome.map(|stream| Reply::Stream(stream, track)));
                                })
                                .await;
                            }
                            Err(error) => {
                                let _ = send.send(Err(error));
                            }
                        }
                        return;
                    }
                    let result = tokio::select! {
                        biased;
                        _ = &mut cancelled => Err("Request cancelled.".into()),
                        reply = connection.execute(action) => reply,
                    };
                    let _ = send.send(result);
                });
            })
            .is_err()
        {
            self.replies = None;
            self.busy = false;
            self.status = "Couldn’t start the network worker.".into();
        }
    }

    pub fn poll(&mut self) -> Option<Result<Reply, String>> {
        let reply = match self.replies.as_ref()?.results.try_recv() {
            Ok(value) => value,
            Err(mpsc::TryRecvError::Disconnected) => Err("The server request stopped.".into()),
            Err(mpsc::TryRecvError::Empty) => return None,
        };
        self.replies = None;
        self.busy = false;
        if !self.connected && reply.is_err() {
            self.connection = None;
        }
        Some(reply)
    }
}

#[derive(Deserialize, Serialize)]
struct SavedSource {
    address: String,
    username: String,
    #[serde(default)]
    api_key_mode: bool,
}

fn settings_path() -> Option<PathBuf> {
    dirs::config_dir().map(|root| root.join("spotify-rs").join("music-source.json"))
}

fn validate_base(input: &str) -> Result<Url, String> {
    let mut base = Url::parse(input.trim())
        .map_err(|_| "Enter a full server URL, such as https://music.example.net.".to_string())?;
    let local = base
        .host_str()
        .map(|s| s.trim_matches(['[', ']']))
        .is_some_and(|host| host.parse::<IpAddr>().is_ok_and(|ip| ip.is_loopback()));
    if !(base.scheme() == "https" || base.scheme() == "http" && local)
        || base.host_str().is_none()
        || !base.username().is_empty()
        || base.password().is_some()
        || base.query().is_some()
        || base.fragment().is_some()
    {
        return Err("Use HTTPS without embedded credentials, query, or fragment. HTTP is allowed only on loopback IPs.".into());
    }
    if !base.path().ends_with('/') {
        base.path_segments_mut()
            .map_err(|_| "Invalid server address.".to_string())?
            .push("");
    }
    Ok(base)
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn token(secret: &str, salt: &str) -> Result<String, String> {
    let mut hasher = Hasher::new(MessageDigest::md5())
        .map_err(|_| "Subsonic token generation is unavailable.".to_string())?;
    hasher
        .update(secret.as_bytes())
        .and_then(|_| hasher.update(salt.as_bytes()))
        .and_then(|_| hasher.finish())
        .map(|digest| hex(digest.as_ref()))
        .map_err(|_| "Couldn’t prepare Subsonic authentication.".to_string())
}

impl Connection {
    fn client(&self, progressive: bool) -> Result<Client, String> {
        let mut builder = Client::builder()
            .redirect(reqwest::redirect::Policy::none())
            .no_proxy()
            .connect_timeout(Duration::from_secs(8));
        builder = if progressive {
            // Active streams have no total-duration deadline; enforce an idle
            // read deadline instead. Startup also has an absolute deadline.
            builder.read_timeout(Duration::from_secs(12))
        } else {
            builder.timeout(Duration::from_secs(90))
        };
        #[cfg(target_os = "android")]
        { builder = builder.use_rustls_tls(); }
        if let Some(proxy) = &self.proxy {
            let proxy = reqwest::Proxy::https(proxy.as_str())
                .map_err(|_| "The HTTPS proxy setting is invalid.".to_string())?;
            builder = builder.proxy(proxy);
        }
        builder
            .build()
            .map_err(|_| "Couldn’t initialize the HTTPS client.".to_string())
    }

    async fn execute(&self, action: Action) -> Result<Reply, String> {
        let client = self.client(false)?;
        match action {
            #[cfg(not(target_os = "android"))]
            Action::Seek(_, _) => Err("Seeking requires an active progressive stream.".into()),
            Action::Connect => {
                let response = self.get(&client, "ping", &[]).await?;
                envelope(response).await?;
                Ok(Reply::Connected)
            }
            Action::Browse => {
                let response = self.get(&client, "getRandomSongs", &[("size", "32")]).await?;
                let body = envelope(response).await?;
                let mut seen = std::collections::HashSet::new();
                Ok(Reply::Browse(
                    body.random_songs.unwrap_or_default().song.into_iter()
                        .filter(|item| item.ext().is_some() && seen.insert(item.id.clone()))
                        .take(32).collect(),
                ))
            }
            Action::Search(query) => {
                let response = self
                    .get(
                        &client,
                        "search3",
                        &[
                            ("query", &query),
                            ("songCount", "50"),
                            ("albumCount", "0"),
                            ("artistCount", "0"),
                        ],
                    )
                    .await?;
                let body = envelope(response).await?;
                Ok(Reply::Tracks(
                    body.search_result
                        .unwrap_or_default()
                        .song
                        .into_iter()
                        .filter(|item| item.ext().is_some())
                        .take(50)
                        .collect(),
                ))
            }
            Action::Audio(track, save, dir) => {
                let ext = track
                    .ext()
                    .ok_or_else(|| "Only MP3 and FLAC are supported.".to_string())?;
                let mut response = if save {
                    self.get(&client, "download", &[("id", &track.id)]).await?
                } else {
                    self.get(&client, "stream", &[("id", &track.id), ("format", "raw")])
                        .await?
                };
                if response.content_length().is_some_and(|n| n > MAX_TRACK) {
                    return Err("This file exceeds the 128 MiB per-track limit.".into());
                }
                let safe_name: String = track
                    .title
                    .chars()
                    .map(|ch| {
                        if ch.is_ascii_alphanumeric() || ch == '-' || ch == '_' {
                            ch
                        } else {
                            '_'
                        }
                    })
                    .take(48)
                    .collect();
                let prefix = format!(
                    "{}-",
                    if safe_name.is_empty() {
                        "Track"
                    } else {
                        &safe_name
                    }
                );
                let suffix = format!(".{ext}");
                let mut builder = tempfile::Builder::new();
                builder.prefix(&prefix).suffix(&suffix);
                let mut file = if let Some(dir) = dir {
                    fs::create_dir_all(&dir)
                        .map_err(|_| "Couldn’t create the download folder.".to_string())?;
                    builder.tempfile_in(dir)
                } else {
                    #[cfg(target_os = "android")]
                    {
                        let cache = rune::android::cache_dir()
                            .ok_or_else(|| "Private audio cache is unavailable.".to_string())?;
                        builder.tempfile_in(cache)
                    }
                    #[cfg(not(target_os = "android"))]
                    builder.tempfile()
                }
                .map_err(|_| "Couldn’t create the audio file.".to_string())?;
                let mut prefix = Vec::with_capacity(16);
                let mut size = 0u64;
                while let Some(bytes) = response
                    .chunk()
                    .await
                    .map_err(|_| "The server audio transfer failed.".to_string())?
                {
                    if prefix.len() < 16 {
                        prefix.extend_from_slice(&bytes[..bytes.len().min(16 - prefix.len())]);
                    }
                    size += bytes.len() as u64;
                    if size > MAX_TRACK {
                        return Err("This file exceeds the 128 MiB per-track limit.".into());
                    }
                    file.write_all(&bytes)
                        .map_err(|_| "Couldn’t write the audio file.".to_string())?;
                }
                if !valid_audio(ext, &prefix) {
                    return Err("The server did not return a valid MP3 or FLAC file.".into());
                }
                file.flush()
                    .map_err(|_| "Couldn’t finish writing the audio file.".to_string())?;
                Ok(Reply::Audio(file, save, track))
            }
        }
    }

    fn request(
        &self,
        client: &Client,
        endpoint: &str,
        args: &[(&str, &str)],
    ) -> Result<reqwest::RequestBuilder, String> {
        let url = self
            .base
            .join(&format!("rest/{endpoint}.view"))
            .map_err(|_| "Invalid server URL.".to_string())?;
        let common = [("f", "json"), ("v", "1.16.1"), ("c", "Spotify-rs-Rune")];
        Ok(match &self.auth {
            Auth::Salted { user, secret } => {
                let mut randomness = [0; 16];
                rand_bytes(&mut randomness)
                    .map_err(|_| "Couldn’t generate a server challenge.".to_string())?;
                let salt = hex(&randomness);
                let hash = secret.expose_secret(|password| token(password, &salt))?;
                client
                    .get(url)
                    .query(&common)
                    .query(&[("u", user.as_str()), ("t", &hash), ("s", &salt)])
                    .query(args)
            }
            Auth::ApiKey(secret) => {
                // Avoid putting a long-lived key in URLs, where access logs may retain it.
                secret.expose_secret(|api_key| {
                    let mut params = common.to_vec();
                    params.push(("apiKey", api_key));
                    params.extend_from_slice(args);
                    client.post(url).form(&params)
                })
            }
        })
    }

    async fn get(
        &self,
        client: &Client,
        endpoint: &str,
        args: &[(&str, &str)],
    ) -> Result<Response, String> {
        let response = self.request(client, endpoint, args)?.send().await.map_err(|_| {
            "Couldn’t reach the server. Check the URL, TLS, and connection.".to_string()
        })?;
        if !response.status().is_success() {
            return Err(format!(
                "The server rejected the request (HTTP {}).",
                response.status().as_u16()
            ));
        }
        Ok(response)
    }
}

fn valid_audio(ext: &str, bytes: &[u8]) -> bool {
    match ext {
        "flac" => bytes.starts_with(b"fLaC"),
        "mp3" => {
            bytes.starts_with(b"ID3")
                || bytes.first() == Some(&0xff) && bytes.get(1).is_some_and(|b| b & 0xe0 == 0xe0)
        }
        _ => false,
    }
}

#[derive(Deserialize)]
struct Envelope {
    #[serde(rename = "subsonic-response")]
    body: Body,
}

#[derive(Deserialize)]
struct Body {
    status: String,
    #[serde(rename = "searchResult3")]
    search_result: Option<SearchResult>,
    #[serde(rename = "randomSongs")]
    random_songs: Option<SearchResult>,
}

#[derive(Default, Deserialize)]
struct SearchResult {
    #[serde(default)]
    song: Vec<Track>,
}

async fn envelope(mut response: Response) -> Result<Body, String> {
    let mut content = Vec::new();
    while let Some(bytes) = response
        .chunk()
        .await
        .map_err(|_| "Couldn’t read the server response.".to_string())?
    {
        if (content.len() + bytes.len()) as u64 > MAX_REPLY {
            return Err("The server response was too large.".into());
        }
        content.extend_from_slice(&bytes);
    }
    let wrapped: Envelope = serde_json::from_slice(&content)
        .map_err(|_| "This URL didn’t return an OpenSubsonic response.".to_string())?;
    if wrapped.body.status != "ok" {
        return Err(
            "The server rejected the OpenSubsonic request. Check your credentials and permissions."
                .into(),
        );
    }
    Ok(wrapped.body)
}

pub fn keep_download(file: NamedTempFile) -> Result<PathBuf, String> {
    file.keep()
        .map(|(_, path)| path)
        .map_err(|_| "Couldn’t keep the downloaded file.".into())
}

#[cfg(test)]
mod tests {
    #[test]
    #[ignore = "requires the isolated OpenSubsonic audio fixture"]
    fn explore_browses_a_real_fixture_and_preserves_catalog_separation() {
        let address = std::env::var("RUNE_BROWSE_FIXTURE").unwrap();
        let expected = std::env::var("RUNE_BROWSE_TITLE").unwrap();
        let mut state = crate::state::State::new();
        state.source.address = TextEdit::new(&address);
        state.source.username = TextEdit::new("admin");
        state.source.password = SecretInput::new("admin");
        state.source.connect();
        let settle = |state: &mut crate::state::State| {
            let until = std::time::Instant::now() + Duration::from_secs(10);
            while state.source.busy {
                assert!(std::time::Instant::now() < until, "fixture timed out");
                state.poll_source();
                std::thread::sleep(Duration::from_millis(12));
            }
        };
        settle(&mut state);
        assert!(state.source.connected, "{}", state.source.status);
        state.explore_server = true;
        state.navigate(crate::state::Page::Explore);
        settle(&mut state);
        assert!(state.source.browse_tracks.iter().any(|track| track.title == expected),
            "{:?}", state.source.browse_status);
        assert!(state.source.tracks.is_empty(), "browsing must not alter server search results");
        assert!(!state.discovery.catalog.entries().iter().any(|record| record.title == expected));
        state.source.disconnect();
        assert!(state.source.browse_tracks.is_empty());
    }

    use super::*;

    #[test]
    #[ignore = "requires an isolated OpenSubsonic fixture with verified original downloads"]
    fn explicit_download_matches_fixture_and_enters_only_the_local_library() {
        let address = std::env::var("RUNE_BROWSE_FIXTURE").unwrap();
        let expected = std::env::var("RUNE_BROWSE_TITLE").unwrap();
        let original = std::env::var_os("RUNE_BROWSE_ORIGINAL").unwrap();
        let dir = tempfile::tempdir().unwrap();
        let mut state = crate::state::State::new();
        state.source.scope(Some(dir.path()), false);
        state.source.address = TextEdit::new(address);
        state.source.username = TextEdit::new("admin");
        state.source.password = SecretInput::new("admin");
        state.source.connect();
        let settle = |state: &mut crate::state::State| {
            let until = std::time::Instant::now() + Duration::from_secs(10);
            while state.source.busy {
                assert!(std::time::Instant::now() < until, "fixture timed out");
                state.poll_source();
                std::thread::sleep(Duration::from_millis(12));
            }
        };
        settle(&mut state);
        assert!(state.source.connected, "{}", state.source.status);
        state.source.query = TextEdit::new(&expected);
        state.source.search();
        settle(&mut state);
        let track = state.source.tracks.iter().find(|track| track.title == expected)
            .expect("fixture recording was not found").clone();
        state.source.request(track, true);
        settle(&mut state);
        let entries = state.library.entries();
        assert_eq!(entries.len(), 1, "{}", state.source.status);
        assert!(entries[0].path.starts_with(dir.path().join("downloads")));
        assert_eq!(fs::read(&entries[0].path).unwrap(), fs::read(original).unwrap());
        assert!(state.local_audio.snapshot().path.is_none());
        assert!(!state.discovery.catalog.entries().iter().any(|record| record.title == expected));
    }

    #[test]
    #[ignore = "requires a local TCP socket"]
    fn playback_changes_close_pending_audio_connections() {
        use std::io::{Read, Write};
        use std::net::TcpListener;

        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let address = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let (ready, requests) = mpsc::channel();
        let (closed, connections) = mpsc::channel();
        let fixture = std::thread::spawn(move || {
            for expected_id in ["old", "next", "profile"] {
                let deadline = std::time::Instant::now() + Duration::from_secs(10);
                let mut peer = loop {
                    match listener.accept() {
                        Ok((peer, _)) => break peer,
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            assert!(std::time::Instant::now() < deadline, "request never arrived");
                            std::thread::sleep(Duration::from_millis(10));
                        }
                        Err(error) => panic!("accept failed: {error}"),
                    }
                };
                peer.set_nonblocking(false).unwrap();
                peer.set_read_timeout(Some(Duration::from_secs(3))).unwrap();
                peer.set_write_timeout(Some(Duration::from_secs(3))).unwrap();
                let mut request = Vec::new();
                while !request.ends_with(b"\r\n\r\n") {
                    assert!(request.len() < 8192);
                    let mut byte = [0];
                    peer.read_exact(&mut byte).unwrap();
                    request.push(byte[0]);
                }
                let line = std::str::from_utf8(&request).unwrap().lines().next().unwrap();
                assert!(line.starts_with("GET /rest/stream.view?"));
                assert!(line.split(['?', '&', ' ']).any(|item| item == format!("id={expected_id}")));
                // Keep an incomplete valid FLAC response open until Rune closes the peer.
                peer.write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 4096\r\nContent-Type: audio/flac\r\n\r\nfLaC").unwrap();
                ready.send(expected_id).unwrap();
                assert_eq!(peer.read(&mut [0]).unwrap(), 0, "client left the request open");
                closed.send(expected_id).unwrap();
            }
        });

        let mut state = crate::state::State::new();
        state.source = Source {
            connected: true,
            connection: Some(Arc::new(Connection {
                base: Url::parse(&format!("http://{address}/")).unwrap(),
                auth: Auth::Salted {
                    user: "fixture".into(),
                    secret: SecretString::new("loopback-test-only"),
                },
                proxy: None,
            })),
            ..Source::default()
        };
        let track = |id: &str| Track {
            id: id.into(),
            title: id.into(),
            suffix: "flac".into(),
            artist: String::new(),
        };
        let wait = Duration::from_secs(8);
        state.source.request(track("old"), false);
        assert_eq!(requests.recv_timeout(wait).unwrap(), "old");
        assert!(state.source.is_buffering());

        state.source.request(track("next"), false);
        assert_eq!(connections.recv_timeout(wait).unwrap(), "old");
        assert_eq!(requests.recv_timeout(wait).unwrap(), "next");

        assert!(state.apply_transport(crate::transport::Action::Stop));
        assert_eq!(connections.recv_timeout(wait).unwrap(), "next");
        assert!(!state.source.busy);
        assert!(!state.poll_source());
        assert!(state.source.current_track.is_none());

        state.local_only = true;
        let original_profile = state.profiles.active().id.clone();
        let other_profile = state.profiles.create("Another listener").unwrap();
        state.source.request(track("profile"), false);
        assert_eq!(requests.recv_timeout(wait).unwrap(), "profile");
        state.activate_profile(&other_profile);
        assert_eq!(connections.recv_timeout(wait).unwrap(), "profile");
        state.activate_profile(&original_profile);
        assert!(state.source.connected);
        assert!(!state.source.busy);
        assert!(!state.poll_source(), "a parked profile resurrected an old request");
        assert!(state.source.current_track.is_none());
        fixture.join().unwrap();
    }

    #[test]
    fn phone_sources_cancel_button_clears_buffering() {
        use crate::state::{Page, State};
        use rune::{Env, Runtime};

        let (_sender, results) = mpsc::channel();
        let (cancel, mut cancelled) = tokio::sync::oneshot::channel();
        let mut state = State::new();
        state.local_only = true;
        state.source = Source {
            connected: true,
            busy: true,
            replies: Some(PendingRequest {
                results,
                _cancel: cancel,
                playback: true,
            }),
            ..Source::default()
        };
        state.navigate(Page::Sources);
        let mut runtime = Runtime::new(state, crate::view::render, (390., 844.), Env::new(true, 1.));
        runtime.frame(0.);
        crate::navigation_tests::click(&mut runtime, "source-cancel-play");
        assert!(!runtime.state.source.is_buffering());
        assert!(runtime.find("source-cancel-play").is_none());
        assert!(matches!(cancelled.try_recv(), Err(tokio::sync::oneshot::error::TryRecvError::Closed)));
    }

    #[test]
    fn cancel_playback_does_not_cancel_a_pending_download() {
        let (_sender, results) = mpsc::channel();
        let (cancel, mut cancelled) = tokio::sync::oneshot::channel();
        let mut source = Source {
            busy: true,
            replies: Some(PendingRequest { results, _cancel: cancel, playback: false }),
            ..Source::default()
        };
        assert!(!source.cancel_playback());
        assert!(source.busy);
        assert!(matches!(cancelled.try_recv(), Err(tokio::sync::oneshot::error::TryRecvError::Empty)));
        source.disconnect();
        assert!(matches!(cancelled.try_recv(), Err(tokio::sync::oneshot::error::TryRecvError::Closed)));
    }

    #[test]
    fn preserves_prefix_and_rejects_insecure_servers() {
        assert_eq!(
            validate_base("https://example.test/music")
                .unwrap()
                .join("rest/ping.view")
                .unwrap()
                .as_str(),
            "https://example.test/music/rest/ping.view"
        );
        assert!(validate_base("http://[::1]:4533").is_ok());
        assert!(validate_base("http://127.0.0.1:4533").is_ok());
        for url in [
            "http://example.test",
            "https://u:p@example.test",
            "https://example.test/?p=secret",
            "file:///tmp",
        ] {
            assert!(validate_base(url).is_err(), "{url}");
        }
    }
    #[test]
    fn authenticates_using_reference_vector_and_rejects_non_audio() {
        assert_eq!(
            token("sesame", "c19b2d").unwrap(),
            "26719a1196d2a940705a59634eb18eab"
        );
        assert!(valid_audio("mp3", b"ID3"));
        assert!(valid_audio("flac", b"fLaC"));
        assert!(!valid_audio("flac", b"{\"status\":\"failed\"}"));
    }
}
