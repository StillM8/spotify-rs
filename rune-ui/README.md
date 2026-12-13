# Spotify-rs · Rune edition

A native Rust companion built on Anomaly's [Rune UI framework](https://github.com/anomalyco/rune).
The original egui build and the existing Spotify handoff remain available; Rune is a second entry point.
It shares the browser PKCE sign-in, cached session, Spotify Web API, optional Premium Connect
player, and desktop/browser link opener with the original app.

From the repository root, with Rust 1.100.1 or newer and your platform build tools:

```sh
cargo run --locked --manifest-path rune-ui/Cargo.toml
cargo run --locked --manifest-path rune-ui/Cargo.toml -- --demo
cargo test --locked --manifest-path rune-ui/Cargo.toml
```

On Debian/Ubuntu, install the OpenSSL and ALSA development headers and pkg-config. A supported
graphics driver is needed for the native window. On Linux, Rune supports Wayland and X11;
Headless snapshots need a compatible GPU adapter (software Vulkan also works when available).

- Use **Sign in with Spotify** to browse account data. The password goes only on Spotify's own page.
  For custom credentials, add the exact callback shown in **Connection settings** to your own Spotify app.
  If an older cached session cannot read Liked Songs, sign out and sign in again to grant the library scope.
- **Open in Spotify** opens a playlist or a track in the official client where possible. **Open Web Player**
  bypasses the desktop opener and opens the same last-selected item in the browser (or Spotify Home
  before a selection is made).
- **Enable Premium player** opts in to the existing built-in player. Spotify's account and API
  restrictions still apply. Free playback is handled by Spotify itself, not streamed inside Rune.
- `--demo` uses local example data and never signs in or launches Spotify. Run
  `-- --scene playlist --snap playlist.png` for a headless sample screenshot; available scenes
  are `login`, `home`, `playlist`, `search`, `liked`, and `queue`.

Rune is pre-release and is pinned to the same source revision used by the OpenCode Rune
manifest consulted for this port. The Git patches in Cargo.toml are Rune's pinned dependencies.
If you update its revision, check Rune's patch list and rerun both frontends' tests.
