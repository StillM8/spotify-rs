# Sillypee progressive home-server release gate (Linux desktop)

This is a reproducible **acceptance test**, not a claim that the feature passes.
The supplied loopback OpenSubsonic fixture has generated sine tones, no customer data,
and disposable credentials. It supports both legacy Server Search and current
Explore → My server. This gate measures output PCM, not a UI progress slider.

Requirements: Python 3.9+ (3.12 exercised), FFmpeg with FLAC/lavfi, ALSA, and a
working renderer for the actual Sillypee binary under test. Native UI cases use
Rune’s wall-clock headless renderer and stdin inspector; Linux Mesa lavapipe
works without X11. No Spotify login.
Do not use a demo scene; the harness creates a private temporary Sillypee profile.
Do not point the test at a real account/server. A test started with `--rune`
stops its own Sillypee process when finished.

```sh
for case in cancel-headers cancel-first-byte stop retry steady; do
  python3 qa/streaming/ui-acceptance.py "$case" --app target/debug/spotify-rune || break
done
```

These cases open the real app, connect to a disposable OpenSubsonic fixture through
the UI, navigate to Explore → My server, and use actual Cancel, Stop and Retry
buttons. They require real 440 Hz PCM before HTTP completion, a frozen elapsed
clock while buffering, early TCP closure, no old PCM after Stop, and a manual
retry whose first PCM returns to 440 Hz after the first attempt reached 880 Hz.
The steady case verifies playable output after 92 seconds. Use `--snaps` with
an empty directory to collect actual app screenshots. Run inside a trusted Linux
test account with a usable Vulkan loader and normal renderer environment.

The lower-level measurement harness can also be driven manually:

```sh
python3 qa/streaming/measure.py --self-test
python3 qa/streaming/measure.py --self-test-long
python3 qa/streaming/measure.py --case steady --rune /path/to/spotify-rune
python3 qa/streaming/measure.py --case stall --rune /path/to/spotify-rune
python3 qa/streaming/measure.py --case replace --rune /path/to/spotify-rune
```

The harness prints the fixture URL. In Sillypee, enter that exact URL and a disposable
username/password (e.g. `fixture` / `fixture-pass`), connect, then select the printed
track. For **replace**, wait for the prompt and click **Replacement track** while the
original HTTP response is stalled; don't stop first. Follow the printed controls
rather than entering test secrets into your normal Sillypee profile.

- **Steady**: 135 seconds of FLAC musical time sent over ~114 wall seconds.
  Prove first 440 Hz decoded samples within 12 seconds and before the server writes
  its full response, then 1320 Hz PCM at or after 92 wall seconds with the response
  still open. Issue the authenticated Sillypee Stop action. The server must observe
  the peer socket close during the following 3 seconds, with bytes remaining.
- **Stall**: send a decodable prefix then stall the live connection. Verify first
  samples and Stop before the stall ends, with the same actual socket close gate.
- **Replace**: while the stalled track is decoding, the replacement must close
  the old socket, emit 1760 Hz PCM before its own EOF, and stop emitting old markers.
- **State**: the initial progressive release must not advertise unverified seek.
  Once seeking is supported, replace that negative check with specific decoded
  forward/backward markers across raw, fresh transcode, and warmed transcode.
- **PCM**: capture via a private, paced silent ALSA FIFO. It tests actual decoded
  output and stop timing, not subjective sound quality or Android output.
- **Self-tests**: FFmpeg is only a reference decoder to calibrate the harness.
  Even a long self-test passing does not mark Sillypee, Navidrome, gonic, or Android as
  verified. Real Navidrome/gonic, profile switching, malformed/failed network
  responses, explicit download/offline, and seek/reconnect are separate gates.

Record tested branch/commit, binary hash, fixture case, first marker latency and
body counts, late marker timestamp, and peer-close delay in release evidence.

## Real server browse and byte-for-byte download

These tests exercise Sillypee against a newly created loopback server with a
generated FLAC and a temporary database. They verify browsing, separation
from the metadata catalog, and an explicit download matching the original bytes
with server-side auto-transcode disabled. They do not verify playback or seek.

To separately test real playback (not just browse/download), use the isolated
server runner with the same native inspector and ALSA measurements:

```sh
python3 qa/streaming/check-real-playback.py gonic /path/to/gonic --app target/debug/spotify-rune
python3 qa/streaming/check-real-playback.py navidrome /path/to/navidrome --app target/debug/spotify-rune
```

## Desktop FLAC evidence

Linux desktop, native Sillypee executable SHA-256
`cf79b45fbe1559a493d34103958e25ec417f685a062143b06aa528ec724de488`.
Rune wall-clock renderer + CPAL/ALSA FIFO; these were actual output frames,
not a listening session or physical headphone/speaker test.

- Throttled fixture: first 440 Hz PCM 0.123 s after headers at 15,062 of
  1,732,106 bytes. The middle marker was present; 1320 Hz at 93.442 s while
  the response was incomplete. Max marker gap 1.142 s. Native **Stop** closed
  the peer in 0.004 s at 1,415,828 bytes, with no stale PCM past the grace window.
- **Cancel** before the response and before the first byte closed both TCP
  connections before any audio. A separate stall froze the UI clock at 0:02
  while PCM was quiet. Stop closed the partial response.
- Deliberate truncation after the 880 Hz marker showed **Stream interrupted**.
  No automatic request was made in the wait window. **Retry from start** issued
  one new request without a range/offset and 440 Hz was the first retried PCM.
- gonic 0.23.0 and Navidrome 0.65.0 both returned byte-identical raw FLAC and
  reached native **Streaming**, expected PCM and **Stop**. Those tests did not
  throttle the real providers or assert first audio before their HTTP EOF.
- The Rust regression suite passed 124 tests, with 16 opt-in tests excluded
  from the default run. No Android APK, Windows/macOS device coverage, MP3
  progressive playback, or automatic reconnect is implied. Subsequent seek
  work has its own evidence below.

## Desktop raw FLAC seek evidence

```sh
for case in markers paused pending changed unsupported; do
  python3 qa/streaming/seek-acceptance.py "$case" --app target/debug/spotify-rune || break
done
python3 qa/streaming/check-real-seek.py gonic /path/to/gonic --app target/debug/spotify-rune
python3 qa/streaming/check-real-seek.py navidrome /path/to/navidrome --app target/debug/spotify-rune
```

Linux native candidate SHA-256
`4966dbbfbf57e8c26a105af121f60277c8ff7ab4374a614ade4c9a4fdf17fe69`.
The inspector released the actual slider. Native ALSA output confirmed 1320 Hz
near 42 s, 880 Hz near 25 s, and 1760 Hz near 6 s. The opening marker was
440 Hz, so accidentally replaying from the start cannot pass the backward test.
All three jumps passed both pinned servers (gonic 0.23.0 and Navidrome 0.65.0)
and the authenticated controlled fixture. Controlled requests start at byte
zero in raw FLAC, without Range or timeOffset; the decoder discards the prefix.

- A seek while paused queued the target and emitted no PCM marker until **Play**.
- The **Stop** button closed a pending seek socket before any body bytes and
  no stale or automatic restart audio was observed.
- Changed STREAMINFO failed before any replacement audio or false elapsed
  position. **Restart track** remained a manual choice. A playable FLAC without
  a nonzero checksum retained a read-only timeline.
- 130 Rust regression tests passed; 17 opt-in tests were excluded from that
  default run. No Android, MP3 seek, byte-range seek, or reconnect claims.
- The original streaming gate also passed on this candidate: 1320 Hz at
  94.088 s before response completion, then native Stop closed the actual
  TCP connection in 0.027 s.

Build the Rust test executable using `cargo test --locked -p spotify-rune --lib
--no-run` and use the reported executable path. Supply the pinned Linux binary
from [Navidrome 0.65.0](https://github.com/navidrome/navidrome/releases/tag/v0.65.0)
or [gonic 0.23.0](https://github.com/sentriz/gonic/releases/tag/v0.23.0).
Check the publisher's asset digest. Do not reuse a real music directory or account.

```sh
python3 qa/streaming/check-server.py navidrome /path/to/navidrome /path/to/rune-test-binary
python3 qa/streaming/check-server.py gonic /path/to/gonic /path/to/rune-test-binary
```

## Native local gapless

With a built desktop executable, run the exact-sample gate through the native Settings and local playlist UI. It requires Python 3, FFmpeg, ALSA and a renderer (software Vulkan is sufficient). No credentials, real music, or network fixture are needed.

```sh
python3 qa/streaming/gapless-acceptance.py gapless --app target/debug/spotify-rune
python3 qa/streaming/gapless-acceptance.py gapless --stereo --app target/debug/spotify-rune
python3 qa/streaming/gapless-acceptance.py standard --app target/debug/spotify-rune
python3 qa/streaming/gapless-acceptance.py fallback --app target/debug/spotify-rune
python3 qa/streaming/gapless-acceptance.py cancel --app target/debug/spotify-rune
```

The mono reference spans 229,733 frames at 44.1 kHz, including 12,347 authored silent frames. The stereo check excludes a fixed initial device startup window, then checks independent channel samples through both joins. The Standard case is an intentional negative control. The mixed 44.1/48/44.1 kHz case verifies playable fallback, not seamless rate switching. ALSA FIFO capture is software output evidence, not proof for a DAC, Android, Bluetooth, or speaker synchronization.

Native Linux executable SHA-256: `a6f0a47639fe255f08a96b8db221c3c974de60a5552d5d3e00b959aa7b549c44`. In this build, the mono capture matched all 229,733 frames exactly; stereo matched 227,685 frames after the fixed 2,048-frame startup exclusion. Both splice offsets were zero.

Standard intentionally added 4,397 and 3,153 frames at these two fixture boundaries. Mixed-rate fallback played the 880 Hz marker and continued to C. Stop during A suppressed every B sample and did not restart past A’s natural boundary. The standard Rust test suite passed 141 tests (19 optional tests ignored). The shared Android worker was type-checked with stubs only, not built as an APK or exercised on a phone.

## Native local FLAC ReplayGain

On Linux, enable the Rune inspector build and use Python 3, FFmpeg, and ALSA. The harness writes isolated FLAC and profile fixtures, selects the real **Volume normalization** controls, and checks the actual PCM stream with Flat EQ and default volume:

```sh
for case in off track album gapless crossfade; do
  python3 qa/streaming/replaygain-acceptance.py "$case" --app target/debug/spotify-rune || break
done
```

The fixtures test unchanged output with Off and absent tags; Track equalizes two different original levels, while Album preserves their 4:1 ratio using shared tags. The negative controls cover missing peak metadata, peak-limited gain, and album gain without a usable album peak. The Gapless case checks exact positions and independently normalized samples at a same-format boundary; Crossfade tests actual simultaneous two-tone overlap. These are software-output checks, not perceptual listening, external-DAC, or physical Android tests. The [FLAC format](https://www.rfc-editor.org/rfc/rfc9639.html#section-8.6) defines Vorbis comment framing; [Xiph’s ReplayGain options](https://www.xiph.org/flac/documentation_tools_flac.html) explain peak-based adjustment. Sillypee's +12 dB boost cap is a player policy, not a FLAC-format limit.

Native Linux executable SHA-256: `f4c31300533948df45d31abf9e8b71145ca1ce6b36085410849fc2f1fc6d69e7`. Off matched 394,016 authored samples. Track mode matched fixture peaks of 4,000 and 16,000 to 8,000 and 8,001. Album retained their 4:1 contrast. Untagged and positive-without-peak fixtures stayed unchanged; a file with a reported 0.90 peak limited a boost to ×1.111. The Gapless splice added or removed zero frames and all 112,491 adjusted samples matched within 1 LSB. Crossfade had 45 simultaneous-tone windows. The default Rust suite passed 153 tests (20 optional cases ignored). Android worker branches type-checked with stubs; no APK, device, or battery test.

## Native local playback bookmarks

This Linux gate uses generated FLAC and VBR MP3 with different audible markers before and after
the bookmark, including a second file with the same basename but different audio. No personal
recording, real account or server is used. Use a desktop build with the Rune inspector, FFmpeg and
ALSA. The app reads isolated profile data and writes only disposable fixture bookmarks:

```sh
python3 qa/streaming/bookmark-acceptance.py --app target/debug/spotify-rune --codec flac
python3 qa/streaming/bookmark-acceptance.py --app target/debug/spotify-rune --codec mp3
python3 qa/streaming/bookmark-acceptance.py --app target/debug/spotify-rune --codec flac --size 390x844
```

The gate uses the actual Bookmark here and Saved moments controls, renames a bookmark, restarts
the app, and checks profile isolation using the same file in different profiles. It checks that
a jump in paused state does not start audio, and then listens in 50 ms PCM analysis windows for
the expected resumed markers after explicit Play. The marker-derived seek tolerance is 250 ms,
not a claim of sample-exact MP3 seeking. The narrow desktop window checks the phone layout, not
Android runtime, hardware audio, or screen-off playback.

Native executable SHA-256: `577c686706e289a3a2613f38e80dc9946d483df654e47718b08010411c4da0de`.
The estimated resume positions were 29 ms from the FLAC desktop bookmark, 22 ms from the VBR
MP3 desktop bookmark (tone correlation), and 28 ms from the FLAC bookmark at 390×844. These
estimates use 50 ms analysis windows. The second recording with the same basename never supplied the
resumed marker, and playback did not produce a fixture tone before explicit Play. Separately,
the real native UI retained the row on Cancel, deleted it on Confirm, restored focus after Escape,
and accepted a drag through a timeline notch at both widths. The Rust suite passed 159 tests
(21 optional tests ignored); the previous ReplayGain + Gapless PCM regression also passed.
Android worker branches type-checked with stubs, not on a real Android build or device.

## Native local sleep timer

Use a native Linux build with the Rune inspector, Python 3, FFmpeg and ALSA:

```sh
for case in countdown end control; do
  python3 qa/streaming/sleep-timer-acceptance.py --app target/debug/spotify-rune --case "$case" || break
done
python3 qa/streaming/sleep-timer-acceptance.py --app target/debug/spotify-rune --case visual --zoom 130 --keyboard Enter --after-queue
```

The countdown case observes a live tick and confirms Cancel leaves playing or paused transport
unchanged. The End case verifies the current FLAC finishes without playing its successor,
even with Gapless and Repeat All enabled; the untimed control verifies that the same queue
normally continues. A short worker test covers timed expiry without waiting out a native preset.
The visual case resizes one live window and exercises keyboard focus and dismissal.

Native executable SHA-256: `2f17c9fd3f1f8e04603d46fbc59308ec62f85505cff7b696c91813c0c146bc61`.
162 Rust tests passed (23 optional tests ignored). No APK, physical Android screen-off, or
battery tests were run.

## Native local playback speed

With the native Linux inspector, Python 3, FFmpeg, and ALSA, generate and play isolated fixtures:

```sh
python3 qa/streaming/playback-rate-acceptance.py --app target/debug/spotify-rune --case rate
python3 qa/streaming/playback-rate-acceptance.py --app target/debug/spotify-rune --case rate --codec mp3
python3 qa/streaming/playback-rate-acceptance.py --app target/debug/spotify-rune --case seek
python3 qa/streaming/playback-rate-acceptance.py --app target/debug/spotify-rune --case visual --zoom 130
```

The rate case independently measures the spacing of known cues and the pitch of steady tones
in decoded PCM, not the speed badge or system clock. Selecting 1.5× on a paused recording
must produce no cue audio until explicit Play. After the accelerated track, the next occurrence
must emit at 1× without a crossfaded or gapless handoff at the nondefault rate. The seek case uses
file time even when output time runs faster. The `baseline` case checks the measurement fixture
itself without using the feature. The visual case resizes one live native window and tests focus
and pointer access; it is not evidence of real Android hardware or battery use.

Final native Linux executable SHA-256:
`b2a4960587b95ef94b411ef53fd93e9e921f959fc0a7b571419e2d4a73aeae56`.
Both the FLAC and variable-rate MP3 fixtures produced 6.60 s between markers at 1× and 4.40 s at 1.5×. Steady tones
measured approximately 440, 1320 and 1760 Hz at both rates. Position remained in file time
after a native paused seek, and explicit Play emitted the expected marker. An isolated live
change preserved the current cue and did not restart the recording. At 1.5×, an armed
End of Track slept at the true end without emitting the next item. 170 Rust tests passed;
24 optional tests were ignored in the standard suite. Android worker branches were checked
with host stubs and media-session argument order verified in source; no APK or phone test.
