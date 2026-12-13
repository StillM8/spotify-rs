# Spotify-rs

A native Spotify desktop client written in Rust: [rspotify](https://crates.io/crates/rspotify)
for the Web API, [librespot](https://crates.io/crates/librespot) for real in-app audio
playback, and [egui/eframe](https://crates.io/crates/eframe) for the GUI.

Spotify-rs opens tracks, albums and playlists in the official Spotify app by default.
Spotify handles sign-in and playback there, including normal Free-account restrictions.
You can still enable the built-in Spotify Connect player if you have Premium.

## Features

- OAuth login with PKCE (no client secret) and a local callback listener
- Token caching and automatic refresh, so you stay logged in between launches
- Built-in Spotify Connect playback device powered by librespot (Spotify Premium required)
- Search tracks, albums and artists
- Your playlists in the sidebar, with paginated track lists and playback
- Liked Songs collection, paginated
- Queue view (now playing + next up)
- Player bar: play/pause, next/previous, seek, volume, shuffle, repeat, device switching
- Spotify-inspired dark GUI with green accents
- Keyboard shortcuts: `Space` play/pause, `←`/`→` previous/next

## Setup

**Nothing to configure.** That's the whole point:

```sh
cargo run --release
```

Press **Log in with Spotify**. Your browser opens Spotify's own sign-in page;
approve the permissions and come back. The app remembers you next time.

The app uses the public librespot OAuth client, so you don't need a Spotify
developer account, a Client ID, or a redirect URI. If you *want* your own
Spotify app instead (for example to control quotas), register one with the
redirect URI `http://127.0.0.1:5588/login` and build with:

```sh
SPOTIFY_CLIENT_ID=<your app's client id> cargo build --release
```

Use **Open in Spotify** to hand playback to the official app, with the web player
as a fallback. **Open Spotify without signing in here** on the welcome screen
doesn't require Spotify-rs authorization. The separate Rust app login is for API
browsing and is subject to Spotify's app-access rules.

## Usage notes

- If you have Premium and want in-app playback, choose **Enable in-app playback
  (Premium)** from the sidebar after logging in.
- Playback runs on the machine where the app runs, through the system audio
  (PipeWire/PulseAudio/ALSA via rodio).
- Album art is currently replaced with generated color placeholders.

## Where things live

| What               | Path                              |
| ------------------ | --------------------------------- |
| Settings           | `~/.config/spotify-rs/config.json` |
| Cached OAuth token | `~/.cache/spotify-rs/token.json`   |

Delete the token file (or use "Log out") to sign out.

## Project layout

```
src/
├── main.rs     eframe entry point
├── app.rs      egui UI: login, sidebar, views, player bar
├── backend.rs  tokio worker: Spotify client, OAuth, librespot player, commands/events
├── config.rs   persisted settings and cache paths
├── model.rs    plain view models shared by UI and backend
└── theme.rs    Spotify-inspired dark theme
```

## Rune desktop edition

The native Rune frontend lives in [rune-ui](rune-ui/README.md). Start it from this directory with
`cargo run --locked --manifest-path rune-ui/Cargo.toml`, or add `-- --demo` for an account-free preview.
The original `cargo run --locked` still opens the egui version.
