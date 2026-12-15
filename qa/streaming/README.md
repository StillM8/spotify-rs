# Stillwave progressive home-server release gate (Linux desktop)

This is a reproducible **acceptance test**, not a claim that the feature passes.
The supplied loopback OpenSubsonic fixture has generated sine tones, no customer data,
and disposable credentials. It supports both legacy Server Search and current
Explore → My server. This gate measures output PCM, not a UI progress slider.

Requirements: Python 3.9+ (3.12 exercised), FFmpeg with FLAC/lavfi, ALSA, and a
working display/renderer for the actual Stillwave binary under test. No Spotify login.
Do not use a demo scene; the harness creates a private temporary Stillwave profile.
Do not point the test at a real account/server. A test started with `--rune`
stops its own Stillwave process when finished.

```sh
python3 qa/streaming/measure.py --self-test
python3 qa/streaming/measure.py --self-test-long
python3 qa/streaming/measure.py --case steady --rune /path/to/spotify-rune
python3 qa/streaming/measure.py --case stall --rune /path/to/spotify-rune
python3 qa/streaming/measure.py --case replace --rune /path/to/spotify-rune
```

The harness prints the fixture URL. In Stillwave, enter that exact URL and a disposable
username/password (e.g. `fixture` / `fixture-pass`), connect, then select the printed
track. For **replace**, wait for the prompt and click **Replacement track** while the
original HTTP response is stalled; don't stop first. Follow the printed controls
rather than entering test secrets into your normal Stillwave profile.

- **Steady**: 135 seconds of FLAC musical time sent over ~114 wall seconds.
  Prove first 440 Hz decoded samples within 12 seconds and before the server writes
  its full response, then 1320 Hz PCM at or after 92 wall seconds with the response
  still open. Issue the authenticated Stillwave Stop action. The server must observe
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
  Even a long self-test passing does not mark Stillwave, Navidrome, gonic, or Android as
  verified. Real Navidrome/gonic, profile switching, malformed/failed network
  responses, explicit download/offline, and seek/reconnect are separate gates.

Record tested branch/commit, binary hash, fixture case, first marker latency and
body counts, late marker timestamp, and peer-close delay in release evidence.

## Real server browse and byte-for-byte download

These tests exercise Stillwave against a newly created loopback server with a
generated FLAC and a temporary database. They verify browsing, separation
from the metadata catalog, and an explicit download matching the original bytes
with server-side auto-transcode disabled. They do not verify playback or seek.

Build the Rust test executable using `cargo test --locked -p spotify-rune --lib
--no-run` and use the reported executable path. Supply the pinned Linux binary
from [Navidrome 0.65.0](https://github.com/navidrome/navidrome/releases/tag/v0.65.0)
or [gonic 0.23.0](https://github.com/sentriz/gonic/releases/tag/v0.23.0).
Check the publisher's asset digest. Do not reuse a real music directory or account.

```sh
python3 qa/streaming/check-server.py navidrome /path/to/navidrome /path/to/rune-test-binary
python3 qa/streaming/check-server.py gonic /path/to/gonic /path/to/rune-test-binary
```
