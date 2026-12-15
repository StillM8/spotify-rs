# Progressive OpenSubsonic: implementation notes

The existing request downloads the full response to a private temporary file before starting Rune's decoder. The 90-second total deadline and 128 MiB track limit were designed for that path. Improving cancellation does not make it a streaming decoder. The explicit **Download** path stays separate from Play.

## First incremental playback milestone

1. Start with a raw FLAC response. Read a bounded header and verify the actual container. Don't select the decoder from the server's declared filename alone. Keep the existing buffered path honest until each supported codec passes the streaming gate.
2. Use a response owner that can independently signal cancellation and detect a stalled body. Feed bounded encoded blocks to a decoder worker, with backpressure. Distinguish connect, idle-body and playback-priming deadlines. An active healthy transfer should not fail solely because it has been running for 90 seconds.
3. Pass full decoded frames through a bounded PCM bridge. The device callback must never wait for HTTP, disk, decoding, a mutex held by a worker, or a channel write. On temporary underflow, output silence without crediting elapsed track time or listening time. When paused, allow only bounded buffering.
4. Move ownership of the cancellation signal into a playback session at the handoff from buffering to ready; ending the initial request is not proof that a live transfer was stopped. Attach a monotonically changing playback generation so old decoder frames and callbacks are rejected after stop, replacement, profile changes, or disconnect. Release buffers when workers finish.
5. Distinguish successful EOF from invalid/truncated input and a network stall. On a fresh stream, hide seek and report a real buffering state rather than moving the clock optimistically.

## Seek/reconnect is a separate milestone

Treat raw and transcoded URIs as separate representations. A server accepting or ignoring offset is not evidence of the position that was played. Require decoded markers in the resulting audio. Byte range reuse requires an exact valid Content-Range and stable representation; a full 200 restarts the response. Preserve Rune's current direct server connection model and do not introduce an internet relay.

## Verification

Run the [controlled fixture gate](../qa/streaming/README.md) first and pin real Navidrome/gonic checks separately. Record real TCP closure, not simply a dropped local reply. Tests of a standalone decoder demonstrate only that the fixture is sound. Schedule Android screen-off, audio focus, process lifecycle, weak-network and battery measurements after desktop playback passes; do not infer them from a responsive desktop layout.
