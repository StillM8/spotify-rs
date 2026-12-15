# Stillwave for Android (preview)

The Android app uses the same Rust state, views, local decoder, and OpenSubsonic client as desktop. Rune's native Android Activity hosts it directly, without Electron or a WebView.

- Package: `com.stillm8.runemusic.preview`. The phone build is ARM64 (Android 8.0 or newer). The x86_64 variant is for emulator testing.
- Local audio uses Android's document picker for MP3/FLAC, copies only the selected file into the active profile, and plays the copy. Deleting a library entry does not delete the source file. Imported audio is app-private and doesn't survive uninstall.
- OpenSubsonic connections require HTTPS (HTTP is available for loopback fixtures). The preview uses the existing buffered server playback and does not claim progressive streaming.
- Spotify playback opens the official service. The separate Spotify Library shelf can sign in for personal testing, but does not play Spotify audio. Background audio, lock-screen controls, and physical phone coverage are not release-tested.
- Android owns system bars, document picker, and its keyboard. The Stillwave UI respects their insets. The preview does not need broad filesystem permissions.

## Building

Use `android/build-preview.sh arm64-v8a` with the signing environment variables it names. Use Rust with `aarch64-linux-android` and/or `x86_64-linux-android`, Android SDK API 36 and Build Tools 36, NDK r28c, JDK, and Kotlin compiler. Use the exact Rune upstream revision pinned in the workspace Cargo.toml for the Kotlin sources; do not mix Kotlin from one revision with the Rust host from another.

`cargo build --locked -p spotify-rune --lib --target aarch64-linux-android`: set Cargo's target linker and cc-rs's CC to the NDK API-26 clang for the chosen target, AR to LLVM ar, and ANDROID_NDK_HOME to the NDK directory for vendored OpenSSL. For a preview, Rune's development renderer can be built with its dev-package debug assertions and overflow checks disabled if needed.

Compile `android/RuneMusicApplication.kt` with the pinned toolkit's `crates/rune/android/src/main/java/dev/rune/*.kt` against `android.jar`. Run D8 with the Kotlin standard library and `--min-api 26`. Package its dex and `lib/<ABI>/libspotify_rune.so` using `android/AndroidManifest.xml` and `android/res`, align, and sign with the preview certificate. Verify signatures, ABI, 16 KiB ELF load alignment, and the JNI exports before installing. Never commit signing keys, passwords, audio files or build outputs.

### Background playback (0.1.2)

Start an MP3 or FLAC in Stillwave, then go Home or lock the phone. Stillwave keeps the Rust audio worker running through an Android media-playback foreground service. The system player exposes play, pause, seek, and stop. Tune the queue before leaving Rune; automatic local playback uses the staged order, including repeat. Spotify still hands off to Spotify, and a home-server track still has to finish its existing download-to-buffer step before Rune can play it.

The app asks for audio focus on explicit playback, pauses on focus loss or a noisy route change, and does not automatically start after a reboot or force-stop. Playback uses the shared device output, takes a CPU-only wake lock only while playing, and does not request a Wi-Fi lock, a screen lock, or battery-optimization exemptions. Pause suspends the device audio callbacks; the notification offers resume for up to 30 seconds without a CPU wake lock. Stop/end removes it. Stillwave's Android view cancels display frames when paused; the control worker slows to roughly one check a second far from a known track end when hidden. Decoder and mixer code are optimized in the APK.

Battery savings in percentage points or mAh require physical-device A/B testing; emulator timing and battery statistics do not establish power consumption.

### Phone navigation (0.1.3)

On narrow screens, the leftmost header button toggles Library; search and Profile stay in the header, and Settings is in Profile. Home, Explore, and Catalog sit in the bottom navigation, with Orbit immediately above it during playback. Profile management and the optional share card expand on demand. The desktop Library dock and keyboard shortcuts are unchanged.

Home shows the active profile's on-device track count and private, opt-in listening counts. Explore has an On device tab for imported or saved audio and a My server tab for a bounded sample of tracks returned by the connected OpenSubsonic server. A refresh or an explicit server search is available; browsing does not copy audio to the catalog. Catalog remains a separate metadata index.

### Real offline samples (0.1.4)

**Explore → On device → Try two Bach recordings** adds the included C-major
Prelude and Fugue (BWV 846), performed by Kimiko Ishizaka. The preview ships
verified CC BY 3.0 MP3 transcodes (5.8 MB total); importing needs no internet or
account and only adds copies to the active profile after a tap. The tracks
then appear alongside local files, not in the metadata catalog. See
`android/OPEN-MUSIC-NOTICES.txt` for attribution, license and source links.
The Android build verifies the pinned downloads; set `RUNE_PACK_OPEN_MUSIC=0`
when building intentionally without media. Spotify Premium offline downloads
are not transferable files and do not appear in Stillwave.

### Read-only Spotify library (0.1.5 personal preview)

Open **Home → Spotify Library** (also under Profile). Stillwave uses Spotify's official
Authorization Code with PKCE and opens the Spotify Accounts page in a browser.
Use a Spotify Developer Dashboard app you control, register
`http://127.0.0.1:5588/spotify-library`, and enter its public Client ID.
Personal apps are subject to Spotify's Premium and allowlist rules. A public
integration needs the Spotify access and approval appropriate to the project.
See [Spotify access tiers](https://developer.spotify.com/business/documentation/web-api/concepts/access-tiers)
and [redirect rules](https://developer.spotify.com/personal/documentation/web-api/concepts/redirect_uri).

- The shelf reads up to 20 playlists, 20 saved albums, and 20 saved tracks returned by
  Spotify. Sections unavailable for the account show a status instead of invented data.
  Individual items open Spotify; there is no in-app Spotify audio or local-cache access.
- Only the public Client ID is remembered per device profile. OAuth tokens are used
  for the requests and not saved. Visible results stay in memory for this session and
  are discarded on Disconnect, profile change, or exit. Stillwave does not upload account
  data to a Stillwave service or include it in Explore, Catalog, listening insights, shares,
  or the Playlist Bridge. No email, subscription details, write scopes, or playback
  privileges are requested. Use Spotify's account Apps page to revoke the underlying
  permission granted to your Spotify developer app.
- Spotify's white icon is sourced from its
  [official design assets](https://developer.spotify.com/documentation/design)
  and used only for Spotify attribution. No endorsement is implied.
