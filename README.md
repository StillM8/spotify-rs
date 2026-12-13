# Spotify-rs

A native desktop music app built on [Anomaly Rune](https://github.com/anomalyco/rune).
Rune is the only frontend on this branch; the old egui app remains recoverable through Git.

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

- Enter your Spotify app's **Client ID** under **Connection settings**, or build with
  `SPOTIFY_CLIENT_ID=... cargo build --locked` to preconfigure it for your users. Add the exact
  callback `http://127.0.0.1:5588/login` to your Spotify app. Sign in on Spotify's own browser page.
  There is no password field in this app. Spotify's app registration, account and API restrictions apply.
- After authorization, browse playlists, Liked Songs, search and the current queue where your
  app registration permits. If you're migrating from the legacy shared registration, sign in with
  your own Client ID; a previous token cannot automatically grant access under a different registration.
- **Enable in-app playback** starts the native Connect player via [librespot](https://github.com/librespot-org/librespot).
  It requires Spotify Premium and Spotify must accept the account, registration and requested endpoint.
  Live service availability is separate from the account-free demo. Free Spotify catalog playback
  uses the Web Player in your browser; you do not have to install the official desktop app.
  Rune is not a full replacement for all Spotify products or a way around plan restrictions.

## Local audio

Choose **Local audio** to drop an MP3 or FLAC or paste its local path. No Spotify account is needed.
The player opens the file from disk and displays file size, average bitrate and sample rate. Local
playback does not stream or upload the file. A path in a cloud-sync folder may still cause your
sync provider to fetch that file. Playback works with your OS audio device and may be resampled
by the device's mixer; this does not claim bit-perfect output or Spotify Lossless support.

## Preview and developer checks

```sh
cargo run --locked -- --scene playlist --snap playlist.png
cargo run --locked -- --scene home --prefer reduce-motion --snap home.png
```

Snapshot scenes: `login`, `home`, `playlist`, `search`, `liked`, `queue`, `local`.
The shortcuts and controls do not override Rune's system Reduce Motion preference.
Headless rendering needs a compatible GPU adapter; Linux software Vulkan also works.
