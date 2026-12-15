# Sillypee

A native music player for desktop and Android, built on [Anomaly Rune](https://github.com/anomalyco/rune).
Sillypee is the app; Rune is the UI toolkit. The old egui app remains recoverable through Git.
Existing build commands, settings paths, and Android package IDs are unchanged.
See the [release goals and test gates](docs/release-goals.md) for what is verified and what is still in progress.
For future work, see the [GitHub research and feature parity backlog](docs/feature-parity.md).

```sh
cargo run --locked                         # Open the native app
cargo run --locked -- --demo               # Explore sample data without signing in
cargo run --locked -- --local-file song.flac  # Play locally without signing in
cargo test --locked
```

Build with Rust 1.100.1 or newer and the platform's normal Rust build tools. On Debian/Ubuntu,
install pkg-config, ALSA headers, OpenSSL headers and a graphics driver. The experimental Rune
framework and its patches are pinned. For memory-constrained Linux builds, try `cargo build --locked -j 1`
and move build caches off memory-backed temporary storage.

## Spotify

- Enter your Spotify app's **Client ID** under **Settings** on the welcome screen, or build with
  `SPOTIFY_CLIENT_ID=... cargo build --locked` to preconfigure it for your users. Add the exact
  callback `http://127.0.0.1:5588/login` to your Spotify app. Sign in on Spotify's own browser page.
  There is no password field in this app. Spotify's app registration, account and API restrictions apply.
- After authorization, browse playlists, Liked Songs, search and the current queue where your
  app registration permits. If you're migrating from the legacy shared registration, sign in with
  your own Client ID; a previous token cannot automatically grant access under a different registration.
- **Play in Sillypee · Premium** starts the native Connect player via [librespot](https://github.com/librespot-org/librespot).
  It requires Spotify Premium and Spotify must accept the account, registration and requested endpoint.
  Live service availability is separate from the account-free demo. Free Spotify catalog playback
  uses the Web Player in your browser; you do not have to install the official desktop app.
  Sillypee is not a full replacement for all Spotify products or a way around plan restrictions.

## Local audio

Choose **Local audio** to drop an MP3 or FLAC or paste its local path. No Spotify account is needed.
The player opens the file from disk and displays file size, average bitrate and sample rate. Local
playback does not stream or upload the file. A path in a cloud-sync folder may still cause your
sync provider to fetch that file. Playback works with your OS audio device and may be resampled
by the device's mixer; this does not claim bit-perfect output or Spotify Lossless support.

## Profiles, global search, and settings

Use the top bar to switch listeners, search local/catalog/Spotify music, or change Settings.
Each profile keeps its own library, listening data, preferences, and Spotify session.
The Your Library drawer has filters, search, per-profile pins, and sorting. It opens over the page instead of taking up permanent space. See
[profiles and settings](docs/profiles-and-settings.md) for scope, sound options, and
how to preview and exchange a public profile card.

## Orbit player and shortcuts

Start playing a track to reveal **Orbit**. Click the title or chevron to expand the floating glass
player for seeking, shuffle, repeat and (for Spotify) volume and playback devices. Reduce Motion
and Reduce Transparency are respected. Local next/previous and shuffle use your saved MP3/FLAC
library. In **Settings → Playback → Track transitions**, choose **Gapless** for compatible local
FLAC pairs, **Crossfade** for an adjustable blend, or **Standard** for ordinary transitions.
**Volume normalization** in the same Playback tab can use existing ReplayGain tags on local FLACs.
**Bookmark here** saves a timestamp in a seekable local MP3 or FLAC. **Saved moments** opens,
renames, or removes bookmarks for the current track and profile. A jump does not resume a paused track.
The player’s **Sleep timer** can pause local playback after a preset time or at the end of the current track. For local speech or music, the **1×** control in Orbit changes the current track’s speed without intentionally changing its pitch.
Buffered server tracks can be played, paused and seeked, but do not have a server queue.

Use **Ctrl** on Windows/Linux and **Command** on macOS:

| Keys | Action |
| --- | --- |
| Ctrl/⌘ + Space | Play / pause |
| Ctrl/⌘ + Left / Right | Previous / next |
| Ctrl/⌘ + Shift + Left / Right | Seek five seconds |
| Ctrl/⌘ + Shift + S / R | Shuffle / cycle repeat |
| Ctrl/⌘ + Shift + P | Expand or collapse Orbit |
| Ctrl/⌘ + Shift + K | Show shortcuts |
| Ctrl/⌘ + K | Focus global search |

Shortcuts don't intercept typing in text fields. Supported hardware media keys work when Sillypee
receives them; this is not a global system-wide hotkey service.

Build separate integrations with the [local playback API and Home Assistant example](docs/control-api.md).
It is off by default and only listens on loopback when explicitly enabled with a private token file.

## Metadata catalog and sharing

**Catalog** works without a Spotify account. Browse the [illustrated starter catalog](catalog/)
by recording, album, or artist, including audiobook records and credited contributors. The bundled
records are fictional; compatible metadata-only JSON files can be loaded from **Catalog file**.
The catalog does not contain or distribute music, audiobook media, or stream URLs.

If a recording is already on your device, play that MP3 or FLAC, then choose the record and **Link current file**.
The association is private and manual; an unambiguous title-and-artist match is only a suggestion.
**Find on my server** searches your separately configured OpenSubsonic provider. Sillypee never
assumes a match grants playback rights. On-device `cover.jpg`, `cover.jpeg`, `cover.png`,
`folder.jpg`, or `folder.png` beside a chosen file can be shown as artwork. Illustrated
sleeves are the fallback, not official release artwork.

**For you** can [count local listens and recommend records](docs/listening-insights.md) after
you opt in. It keeps data on this device and does not log Spotify listening. **Share list** saves
a [playlist file](docs/playlist-sharing.md) with catalog references, not links to private files.
Friends can exchange those files in existing groups. A group label is not a permission system;
there are no hosted group accounts, uploads, or synchronized lists.

## Preview and developer checks

```sh
cargo run --locked -- --scene playlist --snap playlist.png
cargo run --locked -- --scene home --prefer reduce-motion --snap home.png
```

Snapshot scenes: `login`, `home`, `playlist`, `search`, `liked`, `queue`, `local`, `sources`,
`orbit`, `orbit-mini`, `shortcuts`, `catalog`, `catalog-albums`, `catalog-detail`,
`catalog-listening`, `catalog-sharing`, `profiles`, `settings`, `settings-es`, `settings-zoom`, `settings-crossfade`, `settings-gapless`, `settings-replaygain-track`, `settings-replaygain-album`, and `library-drawer`.
The abstract playlist sleeves are drawn locally and are not official Spotify artwork.
Page transitions, cover entrances, and press/hover feedback respect the system Reduce Motion preference.
Headless rendering needs a compatible GPU adapter; Linux software Vulkan also works.

### Saved library and self-hosted servers

- In **Local audio**, drop MP3/FLAC files or paste a path and choose **Add to library**. The
  library remembers paths. It does not copy local files, and **Remove from list** never deletes audio.
- **Shuffle Play** starts an on-device collection or local playlist. The ordinary Shuffle
  toggle only changes upcoming entries. Playlist duplicates count as individual slots, and
  the profile’s local queue restores paused on relaunch. See the [shared queue notes](docs/local-queue-integration.md).
- In **Music sources**, enter your own [OpenSubsonic](https://opensubsonic.github.io/) server's
  HTTPS URL, such as a Navidrome instance. Use a server account or a revocable OpenSubsonic API
  key if your server supports its API-key extension. Passwords and keys are session-only.
  Only plain HTTP on loopback IPs is accepted for local testing. The client never follows redirects.
- Search for songs, then choose **Play** or **Download**. Compatible desktop raw FLAC can
  start before the full file arrives. MP3 and the Android preview still buffer before playing.
  Desktop streaming shows Starting, Streaming, Buffering, or Stream interrupted; Stop
  cancels the request, and Retry from start starts a new one. For compatible desktop FLAC
  the timeline can seek: the marker previews the target and the clock updates only after
  the new position is ready. Seeking re-reads raw FLAC within a bounded scan; sources that
  cannot do this stay read-only. There is no automatic reconnect. **Download** stores the server-provided
  copy separately in your offline library; the server determines whether it is the original.
  The file-size limit is 128 MiB. The server is never modified.
- [Spotify offline downloads](https://support.spotify.com/us/article/listen-offline/) are separate:
  they stay in Spotify's official app. Sillypee does not export or sync Spotify tracks to a server.
