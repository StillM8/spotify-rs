# Sillypee release goals

Sillypee stays free and shares one core across desktop and Android. Local and home-server playback must work without Spotify. A release check records what ran, the exact build or fixture revision, and whether it used synthetic data, a real server, an emulator, or a physical device. A green unit test never substitutes for a device run.

The [feature parity reference](feature-parity.md) holds the wider research backlog, upstream references and proposed test scenarios. Those are not all prerequisites for the next release. Use the [native visual QA sweep](visual-qa.md) for user-facing changes before release.

## 1. Home-server playback that starts promptly and stops cleanly

See the [design notes](progressive-audio-design.md) and [PCM and socket acceptance harness](../qa/streaming/README.md).

- [x] Add cancellation for pending server playback during Stop, track replacement and profile changes. A loopback fixture verified TCP closure and no old playback when switching back to a profile. The cancel button passed a narrow Sillypee UI test. Disconnect and source handoff use the same cancellation path; physical-device retesting stays open.
- [x] Build and test the experimental HTTP, FLAC and PCM-ring components together against a loopback response. This is decoder output, not device playback.
- [x] Desktop raw FLAC: play real PCM before response completion, then past 90 seconds while the socket is open. A native Linux UI run verified this with bounded buffers and early Stop; see [recorded QA](../qa/streaming/README.md#desktop-flac-evidence).
- [x] Desktop UI Cancel before any audio, frozen elapsed position while buffering, and manual Retry from start after a truncated response. Retry does not issue Range or timeOffset.
- [x] Verify **manual desktop raw FLAC seek** forward and backward with distinct decoded markers on the controlled fixture, Navidrome and gonic. Verify paused seek, Stop during a pending seek, changed stream rejection, and a read-only timeline when the FLAC cannot be identified.
- [ ] Verify automatic reconnect, accelerated Range seek, and seek for fresh or warmed transcodes separately. Before partial reuse, check 206/Content-Range and the representation. The approved raw FLAC implementation does not depend on server timeOffset or Range.
- [ ] Separately verify authorized downloads and cold-start offline playback. Test disabled downloads and server transcodes; call a file original only when its bytes match.
- [x] Browse and download an original FLAC from isolated Navidrome 0.65.0 and gonic 0.23.0. Sillypee saved byte-for-byte copies only to the local library. This is not a progressive playback test.
- [x] Play and stop native FLAC on isolated Navidrome 0.65.0 and gonic 0.23.0. Both served the fixture's original bytes. The before-EOF timing and TCP-close checks were made on the controlled throttled fixture, not on the unthrottled real servers.
- [ ] Verify desktop output beyond the tested Linux ALSA configuration. MP3, Android and desktop devices that reject the source sample rate are not covered by this FLAC gate.

## 2. Branded Android upgrade and screen-off playback

- [ ] Build a versioned **Sillypee** APK with the existing package ID and signing certificate. Check the launcher label and lock-screen/media notification title on the installed build.
- [ ] Upgrade over v0.1.5 without uninstalling and confirm saved profiles and imported music survive. The previously distributed APK retains its original name.

- [ ] Use the same APK that ships to verify app launch, sample import, play, Home/lock, background continuation, notification pause/resume/seek/stop, and output-route loss. Validate both successful operation and resource release after pause/stop.
- [ ] Verify a real ARM64 phone separately from the x86_64 emulator. Record idle, steady and crossfade-heavy energy traces before making battery claims. Never request a battery exemption just to pass.
- [x] Verify the delivered v0.1.5 ARM64 package digest, v2 signature and ELF alignment.

## 3. Shuffle that plays the whole queue

The [shared local queue](local-queue-integration.md) is in the playback worker. The code is shared by desktop and Android; native Linux testing does not replace an Android install and screen-off test.

- [x] Verify the standalone planner (seven tests), including A/B/A, deterministic restart and repeat-all boundaries.
- [x] One-tap Shuffle Play and a live repeat-off shuffle round played each eligible slot once, even with A/B/A duplicates. The actual queue advanced with Catalog open and the queue panel closed.
- [x] Verified that the idle toggle stays silent and a playing toggle preserves the active slot and continuous PCM. Worker tests separately exercise Previous, failed-file fallback, repeat, crossfade and stale plan invalidation.
- [x] Restore the second A, paused at the saved position, across profile isolation and a fresh relaunch. Play resumes from that occurrence. Home-server and Spotify queues are not imported into this local feature.
- [ ] Verify the actual shared-worker build on Android with screen off and a native media session, and qualify desktop output separately beyond Linux.

## 4. Gapless transitions for local FLAC

The shared playback worker must join compatible on-device FLAC pairs without a new device stream or overlapping audio. Gapless is a distinct per-profile mode; Crossfade retains its previous length and Standard retains ordinary playback. Unsupported or unready pairs should fall back to ordinary playback instead of withholding a playable track.

- [x] Native Linux: both 44.1 kHz joins matched the continuous mono and stereo reference without a frame offset. The exact 12,347 frames of authored silence survived. See the [native acceptance setup](../qa/streaming/README.md#native-local-gapless).
- [x] Native Linux: Standard showed measurable added gaps; mixed-rate FLAC kept playing through ordinary fallback. Stop before the first boundary emitted no samples from the staged next track. The earlier one-tap shuffle scenario still passed.
- [ ] Android and other output systems: verify the same shared worker on the actual platform. Test playback readiness, screen-off transitions and Stop before any APK release claim.

## 5. Local FLAC ReplayGain

Settings → Playback → Volume normalization offers Off, Track, and Album by profile. Read existing gain and peak tags only; do not rewrite files, silence invalid tags, or modify Spotify or OpenSubsonic playback.

- [x] Native Linux: Off preserved the input, Track matched two different levels, Album preserved the 4:1 contrast, and a reported peak limited boost. The incoming Gapless track used its own factor without a frame offset; Crossfade kept both normalized levels and overlapped the tones. See the [native acceptance setup](../qa/streaming/README.md#native-local-flac-replaygain).
- [x] Test narrow Settings layout and keyboard activation, legacy settings migration, persistence, and existing transition controls.
- [ ] Android and other outputs: verify a real signed build on each platform, particularly screen-off and a low-power path; do not infer runtime or battery behavior from shared source.

## 6. Playback bookmarks

Use the same shared player controls on desktop and Android. Save in one tap, display a timeline
notch and list named timestamps. Restrict the feature to seekable on-device MP3/FLAC. Keep bookmarks
private to the profile and exact file, and do not start paused playback when jumping.

- [x] Through the native Linux player, saved, renamed and reopened bookmarks. A jump in a paused FLAC or variable-rate MP3 kept playback paused, and the correct decoded markers followed explicit Play. See the [native acceptance gate](../qa/streaming/README.md#native-local-playback-bookmarks).
- [x] Verified separate same-title files, profile isolation for the same file, file replacement rejection, and the 390×844 native layout. Keyboard dismissal and removal confirmation were exercised separately.
- [ ] Verify the same behavior on a signed Android build and real phone.

## 7. Local sleep timer

Give on-device playback a 15/30/45/60 minute countdown and an option to stop at the end of the
current track. The worker quietly pauses and preserves transport state. Stop and source/profile
changes clear the timer. Do not claim an operating-system alarm or remote control.

- [x] Native Linux PCM verified that End of Track blocks the queued successor even with Gapless and Repeat All; native Cancel and short worker countdown expiry passed.
- [x] Inspected timer choices, countdown, Cancel, focus, hover and live resizing at 100% and 130% on native Linux.
- [ ] Verify Android screen-off behavior and normal release of audio-session resources on an actual device.

## 8. Official Spotify controls, independent of Sillypee's audio engine

Current behavior: the personal Spotify Library shelf uses Spotify sign-in and sends playback to Spotify. There is no App Remote control yet.

- [ ] Use a separate Spotify-only Android proof with the [official Android SDK](https://developer.spotify.com/personal/documentation/android/tutorials/getting-started). Register its own package, signing SHA-1 and redirect; request remote control only when the user elects to connect. Spotify retains audio, credentials and downloads.
- [ ] Check missing Spotify, denial, online consent and observed playback state. Verify that Spotify keeps playing while the companion disconnects in the background; no second media service or wake lock.
- [ ] With prior consent, test already-downloaded tracks in airplane mode on a physical device and test a non-downloaded negative. This verifies Spotify-controlled offline playback, not audio import or an index of Spotify downloads. See [Spotify's offline SDK notes](https://developer.spotify.com/blog/2019-11-27-offline-mobile-sdk).
- [ ] Keep the public app on official handoff until written scope and access are resolved. A separate tab is not permission to offer a combined player. [Access tiers](https://developer.spotify.com/business/documentation/web-api/concepts/access-tiers) and [Developer Policy](https://developer.spotify.com/policy) govern different parts of approval.

## 9. Pitch-preserving playback speed for local MP3 and FLAC

Use 0.75×, 1×, 1.25×, 1.5×, 1.75×, or 2× for the current item. Keep the media clock and
bookmark/seek timestamps in file time. Preserve pause and the sleep timer’s wall clock;
do not change saved transition preferences. Non-1× playback uses a Standard transition.
Server streams and Spotify are outside this feature.

- [x] Native Linux: captured actual FLAC and variable-rate MP3 PCM with 6.60 s cue spacing at 1× and 4.40 s at
  1.5×, with the same measured pitches. Verified paused selection, source-time seek,
  the next-track reset and End of Track sleep behavior.
- [x] Exercised keyboard, pointer, focus restoration and live native resize down to
  320×568 at 100% and 130% zoom, including the focus ring and the other Orbit panels.
- [ ] Verify Android audio, screen-off lifecycle and CPU/power on a physical device.

## Planned: Connect devices across locations

See the [Connected devices roadmap](feature-parity/connected-devices.md). Start with pairing and control without moving audio, add optional same-account remote access, then prove handoff, headless playback, Home Assistant and thin receivers separately. This is separate from the current playback release gates.

## Order

Fix server cancellation first and build the evidence harness alongside it. Keep separate acceptance checks for progressive stream, Android playback and shuffle. Keep true gapless and ReplayGain separate from crossfade. Verify each against actual playback before a release claim.
