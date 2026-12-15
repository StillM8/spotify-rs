//! Separate, read-only Spotify library preview. No playback, token cache, or cross-source export.
use reqwest::{Client, Response, StatusCode};
use serde::{Deserialize, de::DeserializeOwned};
use std::{
    net::{Ipv4Addr, TcpListener},
    sync::mpsc::{self, Receiver},
    time::Duration,
};
use tokio::sync::oneshot;
use url::Url;

const CLIENT_FILE: &str = "spotify-library-client-id";
pub const REDIRECT_TO_REGISTER: &str = "http://127.0.0.1:5588/spotify-library";
const ROUTE: &str = "/spotify-library";
const CLIENT: &str = match option_env!("RUNE_SPOTIFY_LIBRARY_CLIENT_ID") {
    Some(id) => id,
    None => "",
};
const DISPLAY_LIMIT: usize = 20;
const MAX_RESPONSE: usize = 512 * 1024;

#[derive(Clone, Debug)]
pub struct Item {
    pub title: String,
    pub subtitle: String,
    pub href: String,
}

#[derive(Default)]
pub struct Shelf {
    pub client_id: rune::TextEdit,
    pub snapshot: Option<Snapshot>,
    pub message: String,
    pending: Option<Pending>,
}

impl Shelf {
    pub fn initial() -> Self {
        Self {
            client_id: rune::TextEdit::new(CLIENT),
            ..Self::default()
        }
    }

    /// Only the public registration ID survives restart, never user data or tokens.
    pub fn restore_client(&mut self, root: &std::path::Path) {
        use std::io::Read;
        let path = root.join(CLIENT_FILE);
        if !std::fs::symlink_metadata(&path).is_ok_and(|m| m.is_file() && m.len() == 32) {
            return;
        }
        let Ok(file) = std::fs::File::open(path) else {
            return;
        };
        let mut data = String::new();
        if file.take(33).read_to_string(&mut data).is_ok() && valid_client(&data) {
            self.client_id = rune::TextEdit::new(data);
        }
    }

    pub fn remember_client(&self, root: &std::path::Path) -> std::io::Result<()> {
        use std::io::Write;
        let id = self.client_id.text.trim();
        if !valid_client(id) {
            return Err(std::io::Error::other("Invalid Spotify Client ID"));
        }
        std::fs::create_dir_all(root)?;
        let mut draft = tempfile::NamedTempFile::new_in(root)?;
        draft.write_all(id.as_bytes())?;
        draft.persist(root.join(CLIENT_FILE)).map_err(|e| e.error)?;
        Ok(())
    }

    pub fn pending(&self) -> bool {
        self.pending.is_some()
    }

    pub fn cancel(&mut self) {
        self.pending = None;
        self.snapshot = None;
        self.message.clear();
    }

    pub fn start(&mut self, wake: Option<rune::Waker>) -> Result<Url, String> {
        if self.pending() {
            return Err("A Spotify sign-in is already open.".into());
        }
        let id = self.client_id.text.trim().to_owned();
        if !valid_client(&id) {
            return Err(
                "Enter the Client ID from your own Spotify Developer Dashboard app.".into(),
            );
        }
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
            .map_err(|_| "Couldn’t open the local sign-in callback.")?;
        listener
            .set_nonblocking(true)
            .map_err(|_| "Couldn’t prepare the local sign-in callback.")?;
        let port = listener
            .local_addr()
            .map_err(|_| "Couldn’t get the callback address.")?
            .port();
        let redirect = format!("http://127.0.0.1:{port}{ROUTE}");
        let verifier = random_hex::<48>()?;
        let state = random_hex::<32>()?;
        let url = authorize(&id, &redirect, &state, &verifier);
        let (cancel, stop) = oneshot::channel();
        let (send, result) = mpsc::channel();
        std::thread::Builder::new().name("spotify-library-auth".into()).spawn(move || {
            let outcome = tokio::runtime::Builder::new_current_thread().enable_all().build()
                .map_err(|_| "Couldn’t start Spotify sign-in.".to_owned())
                .and_then(|runtime| runtime.block_on(async move {
                    tokio::select! {
                        _ = stop => Err("Spotify sign-in was cancelled.".into()),
                        result = async {
                            let code = tokio::time::timeout(Duration::from_secs(120),
                                crate::backend::listen_for_callback(listener, ROUTE.into(), &state))
                                .await.map_err(|_| "Spotify sign-in timed out. Try again.".to_owned())?
                                .map_err(|_| "Spotify sign-in was not completed.".to_owned())?;
                            load(&id, &redirect, &verifier, code).await
                        } => result
                    }
                }));
            if send.send(outcome).is_ok() && let Some(wake) = wake { wake(); }
        }).map_err(|_| "Couldn’t start the Spotify sign-in worker.".to_owned())?;
        self.pending = Some(Pending {
            _cancel: cancel,
            result,
        });
        self.snapshot = None;
        self.message = "Sign in on Spotify’s page, then return to Stillwave.".into();
        Ok(url)
    }

    pub fn poll(&mut self) -> bool {
        let Some(pending) = &self.pending else {
            return false;
        };
        let result = match pending.result.try_recv() {
            Ok(result) => result,
            Err(mpsc::TryRecvError::Empty) => return false,
            Err(mpsc::TryRecvError::Disconnected) => Err("Spotify sign-in stopped.".into()),
        };
        self.pending = None;
        match result {
            Ok(snapshot) => {
                self.snapshot = Some(snapshot);
                self.message.clear();
            }
            Err(error) => self.message = error,
        }
        true
    }
}

struct Pending {
    // Dropping it cancels callback / HTTPS requests for a closed view or old profile.
    _cancel: oneshot::Sender<()>,
    result: Receiver<Result<Snapshot, String>>,
}

pub struct Snapshot {
    pub playlists: Result<Vec<Item>, String>,
    pub albums: Result<Vec<Item>, String>,
    pub tracks: Result<Vec<Item>, String>,
}

fn valid_client(id: &str) -> bool {
    id.len() == 32
        && id.bytes().all(|b| b.is_ascii_hexdigit())
        && crate::config::usable_client_id(id)
}

fn random_hex<const N: usize>() -> Result<String, String> {
    let mut bytes = [0_u8; N];
    openssl::rand::rand_bytes(&mut bytes).map_err(|_| "Couldn’t secure the Spotify sign-in.")?;
    Ok(bytes.iter().map(|b| format!("{b:02x}")).collect())
}

fn challenge(verifier: &str) -> String {
    openssl::base64::encode_block(&openssl::sha::sha256(verifier.as_bytes()))
        .trim_end_matches('=')
        .replace('+', "-")
        .replace('/', "_")
}

fn authorize(id: &str, redirect: &str, state: &str, verifier: &str) -> Url {
    let mut url = Url::parse("https://accounts.spotify.com/authorize").expect("fixed endpoint");
    url.query_pairs_mut().extend_pairs([
        ("client_id", id),
        ("response_type", "code"),
        ("redirect_uri", redirect),
        ("state", state),
        ("code_challenge_method", "S256"),
        ("code_challenge", &challenge(verifier)),
        (
            "scope",
            "playlist-read-private playlist-read-collaborative user-library-read",
        ),
    ]);
    url
}

#[derive(Deserialize)]
struct Token {
    access_token: String,
}
#[derive(Deserialize)]
struct List<T> {
    items: Vec<T>,
}

#[derive(Deserialize)]
struct Core {
    id: Option<String>,
    name: String,
    #[serde(default)]
    artists: Vec<Artist>,
}
#[derive(Deserialize)]
struct Artist {
    name: String,
}
#[derive(Deserialize)]
struct Album {
    album: Option<Core>,
}
#[derive(Deserialize)]
struct Song {
    track: Option<Core>,
}

fn row(core: Core, kind: &str) -> Option<Item> {
    let id = core.id?;
    if id.len() != 22
        || !id.bytes().all(|b| b.is_ascii_alphanumeric())
        || core.name.trim().is_empty()
    {
        return None;
    }
    let url = format!("https://open.spotify.com/{kind}/{id}");
    let title = core
        .name
        .chars()
        .filter(|c| !c.is_control())
        .take(220)
        .collect();
    let subtitle = core
        .artists
        .into_iter()
        .take(4)
        .map(|p| {
            p.name
                .chars()
                .filter(|c| !c.is_control())
                .take(90)
                .collect::<String>()
        })
        .collect::<Vec<_>>()
        .join(", ");
    Some(Item {
        title,
        subtitle,
        href: url,
    })
}

async fn read<T: DeserializeOwned>(mut response: Response) -> Result<T, String> {
    match response.status() {
        StatusCode::OK => (),
        StatusCode::UNAUTHORIZED => return Err("Spotify rejected the connection. Sign in again.".into()),
        StatusCode::FORBIDDEN => return Err("Spotify denied access. For Personal access, check Premium and the app’s user allowlist.".into()),
        StatusCode::TOO_MANY_REQUESTS => return Err("Spotify asked Stillwave to slow down. Try again later.".into()),
        StatusCode::BAD_REQUEST => return Err("Spotify rejected the sign-in request. Check the Client ID and registered redirect URL.".into()),
        _ => return Err("Spotify didn’t return this library section.".into()),
    }
    if response
        .content_length()
        .is_some_and(|n| n > MAX_RESPONSE as u64)
    {
        return Err("Spotify’s response was too large.".into());
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|_| "Spotify’s response was interrupted.")?
    {
        if bytes.len() + chunk.len() > MAX_RESPONSE {
            return Err("Spotify’s response was too large.".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes)
        .map_err(|_| "Spotify returned a response Stillwave couldn’t read.".into())
}

async fn get<T: DeserializeOwned>(
    client: &Client,
    endpoint: &str,
    access: &str,
) -> Result<List<T>, String> {
    let result = client
        .get(format!("https://api.spotify.com/v1/me/{endpoint}"))
        .query(&[("limit", DISPLAY_LIMIT)])
        .bearer_auth(access)
        .send()
        .await
        .map_err(|_| "Couldn’t reach Spotify’s library.")?;
    read(result).await
}

async fn load(id: &str, redirect: &str, verifier: &str, code: String) -> Result<Snapshot, String> {
    let builder = Client::builder()
        .https_only(true)
        .no_proxy()
        .redirect(reqwest::redirect::Policy::none())
        .connect_timeout(Duration::from_secs(8))
        .timeout(Duration::from_secs(15));
    #[cfg(target_os = "android")]
    let builder = builder.use_rustls_tls();
    let client = builder
        .build()
        .map_err(|_| "Couldn’t open a secure connection to Spotify.")?;
    let response = client
        .post("https://accounts.spotify.com/api/token")
        .form(&[
            ("client_id", id),
            ("grant_type", "authorization_code"),
            ("code", &code),
            ("redirect_uri", redirect),
            ("code_verifier", verifier),
        ])
        .send()
        .await
        .map_err(|_| "Couldn’t reach Spotify’s sign-in service.")?;
    let token: Token = read(response).await?;
    if token.access_token.is_empty() || token.access_token.len() > 4096 {
        return Err("Spotify didn’t return a valid login.".into());
    }
    let (playlists, albums, tracks) = tokio::join!(
        get::<Option<Core>>(&client, "playlists", &token.access_token),
        get::<Album>(&client, "albums", &token.access_token),
        get::<Song>(&client, "tracks", &token.access_token)
    );
    let snapshot = Snapshot {
        playlists: playlists.map(|p| {
            p.items
                .into_iter()
                .flatten()
                .filter_map(|x| row(x, "playlist"))
                .take(DISPLAY_LIMIT)
                .collect()
        }),
        albums: albums.map(|p| {
            p.items
                .into_iter()
                .filter_map(|x| row(x.album?, "album"))
                .take(DISPLAY_LIMIT)
                .collect()
        }),
        tracks: tracks.map(|p| {
            p.items
                .into_iter()
                .filter_map(|x| row(x.track?, "track"))
                .take(DISPLAY_LIMIT)
                .collect()
        }),
    };
    if snapshot.albums.is_err() && snapshot.tracks.is_err() && snapshot.playlists.is_err() {
        return Err(snapshot.playlists.err().expect("checked error"));
    }
    Ok(snapshot)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pkce_and_scopes_are_read_only() {
        assert_eq!(
            challenge("dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk"),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        let url = authorize(
            "owned-client",
            REDIRECT_TO_REGISTER,
            "test-state",
            "test-verifier",
        );
        let p: std::collections::HashMap<_, _> = url.query_pairs().collect();
        assert_eq!(url.host_str(), Some("accounts.spotify.com"));
        assert_eq!(
            p["scope"],
            "playlist-read-private playlist-read-collaborative user-library-read"
        );
        assert_eq!(p["redirect_uri"], REDIRECT_TO_REGISTER);
        assert_eq!(p["state"], "test-state");
        assert!(!p.contains_key("client_secret"));
        assert!(!p.contains_key("code_verifier"));
        assert!(valid_client("82a409a728cd4e61a39bf78953b7a232"));
        assert!(!valid_client(crate::config::LEGACY_SHARED_CLIENT_ID));
    }

    #[test]
    #[ignore = "requires an isolated loopback listener"]
    fn native_callback_ignores_old_state_then_accepts_the_current_browser_return() {
        use std::io::{Read, Write};
        use std::net::TcpStream;
        let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0)).unwrap();
        let address = listener.local_addr().unwrap();
        listener.set_nonblocking(true).unwrap();
        let current = random_hex::<32>().unwrap();
        let send_state = current.clone();
        let browser = std::thread::spawn(move || {
            for (state, expected) in [("older-signin", "404"), (send_state.as_str(), "200")] {
                let mut socket = TcpStream::connect(address).unwrap();
                socket
                    .set_read_timeout(Some(Duration::from_secs(2)))
                    .unwrap();
                write!(
                    socket,
                    "GET {ROUTE}?state={state}&code=test-code HTTP/1.1\r\nHost: {address}\r\n\r\n"
                )
                .unwrap();
                let mut response = String::new();
                socket.read_to_string(&mut response).unwrap();
                assert!(response.starts_with(&format!("HTTP/1.1 {expected}")));
                assert!(!response.contains("test-code"));
            }
        });
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let code = runtime.block_on(async {
            tokio::time::timeout(
                Duration::from_secs(4),
                crate::backend::listen_for_callback(listener, ROUTE.into(), &current),
            )
            .await
            .unwrap()
            .unwrap()
        });
        browser.join().unwrap();
        assert_eq!(code, "test-code");
    }

    #[test]
    fn only_the_public_client_setting_is_persisted_per_profile() {
        let a = tempfile::tempdir().unwrap();
        let b = tempfile::tempdir().unwrap();
        let mut shelf = Shelf::initial();
        let id = "82a409a728cd4e61a39bf78953b7a232";
        shelf.client_id = rune::TextEdit::new(id);
        shelf.remember_client(a.path()).unwrap();
        assert_eq!(
            std::fs::read_to_string(a.path().join(CLIENT_FILE)).unwrap(),
            id
        );
        let mut clean = Shelf::initial();
        clean.restore_client(b.path());
        assert!(!b.path().join(CLIENT_FILE).exists());
        clean.restore_client(a.path());
        assert_eq!(clean.client_id.text, id);
        assert!(clean.snapshot.is_none());
    }

    #[test]
    fn official_track_and_album_wrappers_produce_only_safe_handoffs() {
        let saved: List<Song> = serde_json::from_str(r#"{"items":[{"track":{"id":"4uLU6hMCjMI75M1A2tKUQC","name":"Demo","artists":[{"name":"Artist"}],"external_urls":{"spotify":"https://example.invalid"}}},{"track":null}]}"#).unwrap();
        let mut rows = saved
            .items
            .into_iter()
            .filter_map(|x| row(x.track?, "track"));
        let first = rows.next().unwrap();
        assert_eq!(
            first.href,
            "https://open.spotify.com/track/4uLU6hMCjMI75M1A2tKUQC"
        );
        assert_eq!(first.subtitle, "Artist");
        assert!(rows.next().is_none());
        assert!(
            row(
                Core {
                    id: Some("../other".into()),
                    name: "Track".into(),
                    artists: vec![]
                },
                "track"
            )
            .is_none()
        );
    }
}
