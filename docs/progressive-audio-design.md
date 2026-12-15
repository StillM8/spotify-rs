# Progressive OpenSubsonic: implementation notes

The existing request downloads the full response to a private temporary file before starting Stillwave's decoder. The 90-second total deadline and 128 MiB track limit were designed for that path. Improving cancellation does not make it a streaming decoder. The explicit **Download** path stays separate from Play.

## First incremental playback milestone

1. Start with a raw FLAC response. Read a bounded header and verify the actual container. Don't select the decoder from the server's declared filename alone. Keep the existing buffered path honest until each supported codec passes the streaming gate.
2. Use a response owner that can independently signal cancellation and detect a stalled body. Feed bounded encoded blocks to a decoder worker, with backpressure. Distinguish connect, idle-body and playback-priming deadlines. An active healthy transfer should not fail solely because it has been running for 90 seconds.
3. Pass full decoded frames through a bounded PCM bridge. The device callback must never wait for HTTP, disk, decoding, a mutex held by a worker, or a channel write. On temporary underflow, output silence without crediting elapsed track time or listening time. When paused, allow only bounded buffering.
4. Move ownership of the cancellation signal into a playback session at the handoff from buffering to ready; ending the initial request is not proof that a live transfer was stopped. Attach a monotonically changing playback generation so old decoder frames and callbacks are rejected after stop, replacement, profile changes, or disconnect. Release buffers when workers finish.
5. Distinguish successful EOF from invalid/truncated input and a network stall. On a fresh stream, hide seek and report a real buffering state rather than moving the clock optimistically.

## Seek/reconnect is a separate milestone

Treat raw and transcoded URIs as separate representations. A server accepting or ignoring offset is not evidence of the position that was played. Require decoded markers in the resulting audio. Byte range reuse requires an exact valid Content-Range and stable representation; a full 200 restarts the response. Preserve Stillwave's current direct server connection model and do not introduce an internet relay.

## Verification

Run the [controlled fixture gate](../qa/streaming/README.md) first and pin real Navidrome/gonic checks separately. Record real TCP closure, not simply a dropped local reply. Tests of a standalone decoder demonstrate only that the fixture is sound. Schedule Android screen-off, audio focus, process lifecycle, weak-network and battery measurements after desktop playback passes; do not infer them from a responsive desktop layout.

## Experimental foundation (not part of the player)

The test build includes a bounded encoded HTTP pipe, a raw FLAC decoder worker entry
point, and a safe single-producer/single-consumer PCM ring. These components are
not connected to the user interface or device playback. The loopback integration
test makes the server send a partial FLAC response, decodes it through these
components, and detects the expected tone in the PCM ring before the server could
complete the response. The separate tests distinguish a body stall from EOF and
verify cancellation while an HTTP/1.1 connection is still open.

```sh
ffmpeg -nostdin -f lavfi -i 'sine=f=440:r=44100:d=25' -c:a flac /tmp/rune-marker.flac
RUNE_PROGRESSIVE_FLAC=/tmp/rune-marker.flac cargo test --locked -p spotify-rune --lib progressive -- --include-ignored --skip decoder_receives_late_marker_without_a_total_request_deadline
```

The next gate is a Linux output callback that drains real, device-format frames
without network or decoder waits. No audio device interaction occurs in the test
above. For the streaming deck, count consumed whole frames instead of Rodio Sink
position, output silence on underflow without advancing the clock, and expose
buffering independently from seekability. End only after verified completion and
drain. A unique playback generation owns the encoded request, decoder and output;
stop/replacement must invalidate immediately and release off the callback. Leave
local crossfade, all downloads, and Android’s existing device path unchanged
until their own integration tests pass.

The opt-in long test runs the Rust decoder against the synthetic throttled
loopback source. It checks 440 Hz early and 1320 Hz after 92 actual seconds,
then checks the server saw the socket close without serving the full body.
It does not measure continuous device output, listening position or volume.

```sh
cargo test --locked -p spotify-rune --lib --no-run
python3 qa/streaming/rust-decoder-gate.py /path/to/reported/test-executable
```
