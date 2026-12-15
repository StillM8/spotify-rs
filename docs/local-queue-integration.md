# Sillypee local queue: shared playback and release gates

The same Rust queue model, profile-scoped store, playback worker and UI are used on desktop and Android. Platform code owns audio output and system media controls, not shuffle order. Desktop validation is not evidence of an installable Android build, physical screen-off playback or Android lock-screen Next/Previous.

## What the player does

- Open **Local audio** and choose a local collection or an on-device playlist. **Play** starts in list order; **Shuffle Play** explicitly starts a shuffled run in one tap. The ordinary Shuffle toggle does not start, restart or seek the current track. It preserves the traversed part of the round and changes only the remaining playback order.
- Create a named on-device playlist in Local audio. In the library row menu, add the track to the selected playlist. Each add is a separate slot, so A/B/A is preserved. Removing a playlist slot does not remove the file or the library bookmark. Local playlists are separate from portable catalog manifests and any provider playlists.
- **Queue** shows the current slot and upcoming order. Desktop opens a side panel; compact layouts open a bottom panel. Repeat Off stops at the end of the round. Repeat All generates another round and avoids an immediate same-slot repeat when other playable slots exist. Repeat One is an explicit exception. Invalid or missing files are skipped with bounded fallback rather than retried forever.
- Reopening a profile restores the last acknowledged local queue, cursor, and recent position paused. No automatic playback on launch or profile switch. Playback for a different profile, Spotify, or a server does not reuse this queue. This is private device-local state, not cross-device sync.

## Ownership and storage

`queue_order.rs` plans over occurrence indices and playback cycles without changing the cursor. `queue_session.rs` binds those indices to a bounded ordered list of local paths. A playback generation in `local_audio.rs` commits only the occurrence actually opened by the worker and invalidates stale preparation after replacement or settings changes. The worker owns automatic Next and Repeat. The UI submits queue policy and displays acknowledged progress; it does not need to stay visible for queue advancement.

`local-queue.json` and local playlists are scoped to the active on-device profile. Only existing library bookmarks are accepted on restore; a missing audio file may still occupy its known slot. Queue saves are coalesced off the UI and include the selected occurrence, current cycle, upcoming order and a checkpointed playback position. Previous-cycle navigation history is not persisted. Removing a playlist entry never deletes audio. Normal local file, EQ, crossfade and provider paths remain separate.

## Verification targets

Use generated audio and distinguish decoded output from clock motion. Check selected A/B/A slot, forward and reverse, current position during shuffle toggle, worker-driven progression without opening the queue UI, and then fresh process restore with no autoplay. Also exercise corrupt/missing files, stale prepared fades, Repeat All boundaries, Stop, profile switching, and ordinary local playback. Qualify Android separately on an installed build, with locked-screen media controls, actual audio output and device power measurements.

```sh
for case in toggle cycle restore; do
  python3 qa/streaming/queue-acceptance.py "$case" --app target/debug/spotify-rune || break
done
```

Native Linux evidence for binary SHA-256
`1e72966b8654bfe6f83fd8a92006f41b6f2a01f0caa9949c566319e8c3583568`:

- One tap started Shuffle Play. With Catalog open and the queue panel closed,
  native ALSA decoded both 440 Hz A occurrences and the 880 Hz B occurrence.
  This run recorded slots 3, 2, 1 and stopped at the end without a repeat.
- The stopped toggle emitted no audio. Toggling while playing retained slot
  3 and continuous PCM while the clock advanced; it did not restart the track.
- The second A restored paused across profile selection and process relaunch
  near 2.99 seconds. Explicit Play produced the continuation's 1320 Hz marker,
  not the 440 Hz marker at the beginning of A.
- 136 default Rust tests passed with 19 opt-in tests excluded. Also ran two
  opt-in tests with real generated FLAC through the device path: duplicate
  restore/Previous/automatic transition without UI plans, and one committed
  crossfade with old plans invalidated after mode changes.
