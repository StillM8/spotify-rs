# Progressive OpenSubsonic: implementation notes

The desktop FLAC path requests raw FLAC and feeds decoded frames to CPAL without waiting for the full response. MP3 and Android still use the private buffered-file path and its 90-second total deadline. The explicit **Download** path is separate from Play and does not share its cancellation guard.

## First incremental playback milestone

1. Start with a raw FLAC response. Read a bounded header and verify the actual container. Don't select the decoder from the server's declared filename alone. Keep the existing buffered path honest until each supported codec passes the streaming gate.
2. Use a response owner that can independently signal cancellation and detect a stalled body. Feed bounded encoded blocks to a decoder worker, with backpressure. Distinguish connect, idle-body and playback-priming deadlines. An active healthy transfer should not fail solely because it has been running for 90 seconds.
3. Pass full decoded frames through a bounded PCM bridge. The device callback must never wait for HTTP, disk, decoding, a mutex held by a worker, or a channel write. On temporary underflow, output silence without crediting elapsed track time or listening time. When paused, allow only bounded buffering.
4. Move ownership of the cancellation signal into a playback session at the handoff from buffering to ready; ending the initial request is not proof that a live transfer was stopped. Attach a monotonically changing playback generation so old decoder frames and callbacks are rejected after stop, replacement, profile changes, or disconnect. Release buffers when workers finish.
5. Distinguish successful EOF from invalid/truncated input and a network stall. On a fresh stream, hide seek and report a real buffering state rather than moving the clock optimistically.

## Seek/reconnect is a separate milestone

Treat raw and transcoded URIs as separate representations. A server accepting or ignoring offset is not evidence of the position that was played. Require decoded markers in the resulting audio. Byte range reuse requires an exact valid Content-Range and stable representation; a full 200 restarts the response. Preserve Sillypee's current direct server connection model and do not introduce an internet relay.

## Verification

Run the [controlled fixture gate](../qa/streaming/README.md) first and pin real Navidrome/gonic checks separately. Record real TCP closure, not simply a dropped local reply. Tests of a standalone decoder demonstrate only that the fixture is sound. Schedule Android screen-off, audio focus, process lifecycle, weak-network and battery measurements after desktop playback passes; do not infer them from a responsive desktop layout.

## Network and decoder fixture checks

The decoder integration test sends a partial FLAC response through the HTTP,
decoder and PCM-ring components and detects a known tone before response
completion. Separate tests distinguish a body stall from EOF and verify
cancellation on a live HTTP/1.1 socket. These checks do not exercise the device.

```sh
ffmpeg -nostdin -f lavfi -i 'sine=f=440:r=44100:d=25' -c:a flac /tmp/rune-marker.flac
RUNE_PROGRESSIVE_FLAC=/tmp/rune-marker.flac cargo test --locked -p spotify-rune --lib progressive -- --include-ignored --skip decoder_receives_late_marker_without_a_total_request_deadline
```

The desktop deck counts consumer frames, outputs silence on underrun without
advancing the track clock, and distinguishes a terminal failure from a pause or
temporary buffer stall. It requires mono/stereo FLAC and an output device that
accepts the file's rate; it does not advertise bit-perfect or local crossfade/EQ
processing for streamed audio. Stop invalidates the current callback and
HTTP owner; a host may still have its last already-submitted audio buffer.
Seek, automatic resume and MP3 progressive decode are separate work.

The opt-in long test runs the Rust decoder against the synthetic throttled
loopback source. It checks 440 Hz early and 1320 Hz after 92 actual seconds,
then checks the server saw the socket close without serving the full body.
It does not measure continuous device output, listening position or volume.

```sh
cargo test --locked -p spotify-rune --lib --no-run
python3 qa/streaming/rust-decoder-gate.py /path/to/reported/test-executable
```
