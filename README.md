# Spotify-rs

A native Spotify desktop client written in Rust: [rspotify](https://crates.io/crates/rspotify)
for the Web API, [librespot](https://crates.io/crates/librespot) for real in-app audio
playback, and [egui/eframe](https://crates.io/crates/eframe) for the GUI.

Unlike a remote-control-only client, Spotify-rs registers itself as a Spotify Connect
device ("Spotify-rs") on your machine, so music can play through it directly while the
same window browses and controls Spotify.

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

### If the app ships with a Client ID (seamless)

When the binary is built with `SPOTIFY_CLIENT_ID` baked in, login is one click:
press **Log in with Spotify**, sign in on spotify.com in the browser that opens,
and come back. No dashboard setup, no pasting.

Maintainers build it that way with:

```sh
SPOTIFY_CLIENT_ID=<your app's client id> cargo build --release
```

The Spotify app used must have this redirect URI registered:
`http://127.0.0.1:8888/callback`.

### If it doesn't (manual)

1. Create an app at [developer.spotify.com/dashboard](https://developer.spotify.com/dashboard).
2. In the app settings, add the redirect URI `http://127.0.0.1:8888/callback`.
3. Run the app, paste your **Client ID** on the login screen (behind
   "Use a different Spotify app" once one is configured) and press
   "Log in with Spotify".

Either way, no client secret is needed: the app uses the Authorization Code
flow with PKCE. A Spotify Premium account is required for playback (Spotify's
rule, not ours).

## Usage notes

- After login, "Spotify-rs" appears as a playback device; the device picker in the
  player bar can move playback to and from it.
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
